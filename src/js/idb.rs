//! IndexedDB: упорядоченные таблицы «ключ → значение» по источникам.
//! На диске — по зашифрованному файлу на источник; читается, когда сайт впервые спросит, и выгружается из памяти, когда сайт давно не нужен.
use super::bind::dom_err;
use super::vm::*;
use crate::wire::Ans;
use Value::*;
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound::*;
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Mutex, OnceLock};
use std::time::{Duration, Instant};

const QUOTA: usize = 100 << 20;
#[derive(Default)]
struct Db { ver: f64, meta: String, recs: HashMap<u32, BTreeMap<String, String>> }
#[derive(Default)]
struct Home { dbs: BTreeMap<String, Db>, size: usize, /// есть несохранённое; когда меняли и когда спрашивали последний раз
    fresh: bool, wrote: Option<Instant>, used: Option<Instant> }
fn all() -> &'static Mutex<HashMap<String, Home>> { static S: OnceLock<Mutex<HashMap<String, Home>>> = OnceLock::new(); S.get_or_init(Default::default) }
pub fn clear() { let _g = DISK.lock().unwrap(); all().lock().unwrap().clear(); let mut s = shelves().lock().unwrap(); s.0.clear(); s.1.clear(); wipe(); }
pub fn clear_site(site: &str) {
    let _g = DISK.lock().unwrap(); let mine = |o: &str| crate::url::Url::parse(o).is_some_and(|u| u.site() == site); all().lock().unwrap().retain(|o, _| !mine(o)); { let mut s = shelves().lock().unwrap(); s.0.retain(|(o, _), _| !mine(o)); s.1.retain(|o, _| !mine(o)); }
    let dir = crate::store::dir(); for f in files() { if f.ends_with(".db") && load(&f).is_none_or(|(o, _)| mine(&o)) { let _ = std::fs::remove_file(dir.join(&f)); } }
    // Ответы, чьи базы стёрты, больше никому не нужны
    for f in files() { if f.ends_with(".d") && !dir.join(format!("{f}b")).exists() { let _ = std::fs::remove_dir_all(dir.join(&f)); } }
}

// ---------- Диск ----------
const DIR: &str = "sites";
/// Больше этого на диск не пишем: такая база живёт до закрытия браузера
const MOST: usize = 64 << 20;
/// Кто держит замок, тот работает с файлами: стёртое не должно вернуться из идущей записи
static DISK: Mutex<()> = Mutex::new(());
static KEEP: AtomicBool = AtomicBool::new(false);
type Table = Vec<(u32, Vec<(String, String)>)>;
type Page = (u32, String, Vec<(String, f64, String, Table)>);
fn wipe() { let _ = std::fs::remove_dir_all(crate::store::dir().join(DIR)); }
fn files() -> Vec<String> { std::fs::read_dir(crate::store::dir().join(DIR)).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).map(|n| format!("{DIR}/{n}")).collect() }
fn place(o: &str) -> String { use windows::Win32::Security::Cryptography::*; let mut h = [0u8; 32]; let _ = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, o.as_bytes(), &mut h) }; format!("{DIR}/{}.db", h[..16].iter().map(|b| format!("{b:02x}")).collect::<String>()) }
/// Хранить ли базы на диске; выключение стирает сохранённое
pub fn keep(on: bool) { if KEEP.swap(on, Relaxed) && !on { let _g = DISK.lock().unwrap(); wipe(); for h in all().lock().unwrap().values_mut() { h.fresh = true; } } else if !on { wipe(); } }
fn load(f: &str) -> Option<(String, Home)> {
    let (v, o, l) = crate::wire::read::<Page>(&crate::store::unseal(f)?)?; if v != 1 { return None; } let mut h = Home::default();
    for (n, ver, meta, t) in l { let mut d = Db { ver, meta, recs: HashMap::new() }; for (id, r) in t { h.size += r.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>(); d.recs.insert(id, r.into_iter().collect()); } h.dbs.insert(n, d); } Some((o, h))
}
fn dump(o: &str, h: &Home) -> Vec<u8> { let mut b = vec![]; let p: Page = (1, o.into(), h.dbs.iter().map(|(n, d)| (n.clone(), d.ver, d.meta.clone(), d.recs.iter().filter(|r| !r.1.is_empty()).map(|(i, t)| (*i, t.iter().map(|(k, v)| (k.clone(), v.clone())).collect())).collect())).collect()); crate::wire::Wire::put(&p, &mut b); b }
/// Пишет изменившиеся базы. Сайт, который пишет прямо сейчас, подождёт: на диск не должна попасть половина транзакции
pub fn save(end: bool) {
    if !KEEP.load(Relaxed) { return; } let _g = DISK.lock().unwrap(); let quiet = Duration::from_millis(if end { 250 } else { 2000 }); let idle = Duration::from_secs(300);
    let list: Vec<String> = all().lock().unwrap().iter().filter(|(_, h)| h.fresh && h.wrote.is_none_or(|t| t.elapsed() > quiet)).map(|x| x.0.clone()).collect();
    for o in list {
        let b = { let mut m = all().lock().unwrap(); let Some(h) = m.get_mut(&o) else { continue }; h.fresh = false; if h.dbs.is_empty() { None } else if h.size > MOST { continue } else { Some(dump(&o, h)) } };
        let ok = match b { Some(b) => crate::store::seal(&place(&o), &b), None => { let p = crate::store::dir().join(place(&o)); !p.exists() || std::fs::remove_file(p).is_ok() } };
        if !ok { if let Some(h) = all().lock().unwrap().get_mut(&o) { h.fresh = true; } }
    }
    all().lock().unwrap().retain(|_, h| h.fresh || h.size > MOST || h.used.is_some_and(|t| t.elapsed() < idle));
}
/// То же в стороне от окна
pub fn save_soon() { static BUSY: AtomicBool = AtomicBool::new(false); if KEEP.load(Relaxed) && !all().lock().unwrap().is_empty() && !BUSY.swap(true, Relaxed) { std::thread::spawn(|| { save(false); BUSY.store(false, Relaxed); }); } }

// ---------- Тела ответов Cache Storage ----------
/// Лежат отдельно от баз, по файлу на ответ: в памяти их не держат. Когда хранить на диске нельзя — в памяти, но немного
const SHELF: usize = 200 << 20; const SHELF_RAM: usize = 32 << 20;
#[allow(clippy::type_complexity)]
fn shelves() -> &'static Mutex<(HashMap<(String, String), Vec<u8>>, HashMap<String, usize>)> { static S: OnceLock<Mutex<(HashMap<(String, String), Vec<u8>>, HashMap<String, usize>)>> = OnceLock::new(); S.get_or_init(Default::default) }
/// 0 — положить (вернёт имя), 1 — взять, 2 — убрать перечисленные
pub fn shelf(o: &str, op: u8, id: &str, b: Vec<u8>) -> Option<Vec<u8>> {
    if let Some(g) = crate::guest::get() { return g.shelf(o.into(), op, id.into(), b); } let good = |s: &str| !s.is_empty() && s.len() <= 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
    let _g = DISK.lock().unwrap(); let keep = KEEP.load(Relaxed); let place = place(o); let dir = place.trim_end_matches('b'); let root = crate::store::dir(); let mut m = shelves().lock().unwrap();
    match op {
        0 => { static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0); let used = match m.1.get(o) { Some(n) => *n, None => std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().filter_map(|e| e.metadata().ok()).map(|x| x.len() as usize).sum() };
            if used + b.len() > if keep { SHELF } else { SHELF_RAM } { m.1.insert(o.into(), used); return None; } let id = format!("{:x}{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_micros()).unwrap_or(0), N.fetch_add(1, Relaxed) & 0xffff);
            m.1.insert(o.into(), used + b.len()); if keep { if !crate::store::seal(&format!("{dir}/{id}"), &b) { return None; } } else { m.0.insert((o.into(), id.clone()), b); } Some(id.into_bytes()) }
        1 if good(id) => m.0.get(&(o.into(), id.into())).cloned().or_else(|| crate::store::unseal(&format!("{dir}/{id}"))),
        2 => { for id in id.lines().filter(|s| good(s)) { let n = if let Some(b) = m.0.remove(&(o.into(), id.into())) { b.len() } else { let p = root.join(dir).join(id); let n = std::fs::metadata(&p).map(|x| x.len() as usize).unwrap_or(0); let _ = std::fs::remove_file(p); n }; if let Some(u) = m.1.get_mut(o) { *u = u.saturating_sub(n); } } Some(vec![]) }
        _ => None,
    }
}
/// Служебная база Service Worker: таблицы описаны в sw.js
pub const SW: &str = "\u{1}sw";
fn ask(o: &str, op: &str, id: u32, k: &str, v: &str) -> Ans { let (n, k, v) = (SW.to_string(), k.to_string(), v.to_string()); match crate::guest::get() { Some(g) => g.idb(o.into(), op.into(), n, id, k, v, false, usize::MAX), None => exec(o.into(), op, n, id, k, v, false, usize::MAX) } }
pub fn own(o: &str, id: u32, k: &str) -> Option<String> { if let Ans::Str(s) = ask(o, "4", id, k, "") { Some(s) } else { None } }
/// Область Service Worker, который отвечает на запросы страницы с этим адресом
pub fn scope(u: &crate::url::Url) -> Option<String> { if !u.is_web() { return None; } let at = u.without_fragment().to_string(); if let Ans::List(l) = ask(&super::bind::origin(u), "7", 4, "", "\u{10ffff}") { l.into_iter().step_by(2).filter(|s| at.starts_with(s.as_str())).max_by_key(|s| s.len()) } else { None } }

/// Действие, база, таблица и его данные. 0 — список баз, 1 — описание базы, 2 — записать описание, 3 — удалить базу, 4 — взять, 5 — положить (вернёт прежнее), 6 — убрать, 7 — промежуток [с, до), 8 — сколько в нём, 9 — удалить таблицу
pub fn call(vm: &mut Vm, a: Args) -> R {
    let mut s = |i: usize| -> std::result::Result<String, Value> { let v = vm.arg(a, i); if let Undef | Null = v { Ok(String::new()) } else { vm.string(&v) } }; let (op, name, id, k, v) = (s(0)?, s(1)?, s(2)?.parse::<u32>().unwrap_or(0), s(3)?, s(4)?);
    if vm.host.third() { return dom_err(vm, "InvalidStateError", "IndexedDB is not available in third-party frames"); }
    let (o, back, top) = (vm.host.origin(), vm.arg(a, 5).truthy(), vm.arg(a, 6)); let top = if let Num(n) = top { n.max(0.0) as usize } else { usize::MAX };
    let r = match crate::guest::get() { Some(g) => g.idb(o, op, name, id, k, v, back, top), None => exec(o, &op, name, id, k, v, back, top) };
    Ok(match r {
        Ans::Undef => Undef, Ans::Null => Null, Ans::Str(s) => Value::s(&s), Ans::Num(n) => Num(n), Ans::Quota => return dom_err(vm, "QuotaExceededError", "The quota has been exceeded."), Ans::List(l) => { let l = l.iter().map(|s| Value::s(s)).collect(); vm.array(l) }
        Ans::Dbs(l) => { let mut o = vec![]; let k = vm.keep.len(); for (n, v) in l { let p = vm.array(vec![Value::s(&n), Num(v)]); vm.keep.push(p.clone()); o.push(p); } let r = vm.array(o); vm.keep.truncate(k); r }
    })
}
#[allow(clippy::too_many_arguments)]
pub fn exec(o: String, op: &str, name: String, id: u32, k: String, v: String, back: bool, top: usize) -> Ans {
    // Файл читается под замком диска, чтобы не встретиться со стиранием
    if KEEP.load(Relaxed) && !all().lock().unwrap().contains_key(&o) { let _g = DISK.lock().unwrap(); let h = load(&place(&o)).filter(|x| x.0 == o).map(|x| x.1).unwrap_or_default(); all().lock().unwrap().entry(o.clone()).or_insert(h); }
    let mut m = all().lock().unwrap(); let h = m.entry(o).or_default(); h.used = Some(Instant::now()); if matches!(op, "2" | "3" | "5" | "6" | "9") { h.fresh = true; h.wrote = h.used; } let str = |s: Option<String>| s.map(Ans::Str).unwrap_or(Ans::Null);
    match op {
        "0" => Ans::Dbs(h.dbs.iter().map(|(n, d)| (n.clone(), d.ver)).collect()),
        "1" => str(h.dbs.get(&name).map(|d| d.meta.clone())),
        "2" => { let d = h.dbs.entry(name).or_default(); d.ver = k.parse().unwrap_or(1.0); d.meta = v; Ans::Undef }
        "3" => { if let Some(d) = h.dbs.remove(&name) { h.size = h.size.saturating_sub(d.recs.values().flatten().map(|(k, v)| k.len() + v.len()).sum()); } Ans::Undef }
        "9" => { if let Some(t) = h.dbs.get_mut(&name).and_then(|d| d.recs.remove(&id)) { h.size = h.size.saturating_sub(t.iter().map(|(k, v)| k.len() + v.len()).sum()); } Ans::Undef }
        "4" => str(h.dbs.get(&name).and_then(|d| d.recs.get(&id)).and_then(|t| t.get(&k)).cloned()),
        "5" => { let n = k.len() + v.len(); if h.size + n > QUOTA { return Ans::Quota; } h.size += n; let l = k.len(); let old = h.dbs.entry(name).or_default().recs.entry(id).or_default().insert(k, v); if let Some(o) = &old { h.size = h.size.saturating_sub(l + o.len()); } str(old) }
        "6" => { let old = h.dbs.get_mut(&name).and_then(|d| d.recs.get_mut(&id)).and_then(|t| t.remove(&k)); if let Some(o) = &old { h.size = h.size.saturating_sub(k.len() + o.len()); } str(old) }
        "7" | "8" => { let Some(t) = h.dbs.get(&name).and_then(|d| d.recs.get(&id)).filter(|_| k < v) else { return if op == "8" { Ans::Num(0.0) } else { Ans::List(vec![]) } }; let r = t.range::<str, _>((Included(k.as_str()), Excluded(v.as_str())));
            if op == "8" { Ans::Num(r.count() as f64) } else { let f = |(k, v): (&String, &String)| [k.clone(), v.clone()]; Ans::List(if back { r.rev().take(top).flat_map(f).collect() } else { r.take(top).flat_map(f).collect() }) } }
        _ => Ans::Undef,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn a_file_brings_everything_back() {
        let mut h = Home::default(); let mut d = Db { ver: 3.0, meta: "{\"ver\":3}".into(), recs: HashMap::new() }; d.recs.insert(1, BTreeMap::from([("а\0б".to_string(), "значение\n\t".to_string()), ("k".to_string(), String::new())])); d.recs.insert(2, BTreeMap::new()); h.dbs.insert("база".into(), d);
        let b = dump("https://a.de", &h); let (v, o, l) = crate::wire::read::<Page>(&b).unwrap(); assert_eq!((v, o.as_str(), l.len()), (1, "https://a.de", 1)); assert_eq!((l[0].1, l[0].3.len(), l[0].3[0].1.len()), (3.0, 1, 2)); assert_eq!(l[0].3[0].1[1].1, "значение\n\t");
        for i in 0..b.len() { assert!(crate::wire::read::<Page>(&b[..i]).is_none()); } assert_ne!(place("https://a.de"), place("https://b.de")); assert_eq!(place("https://a.de").len(), DIR.len() + 36);
    }
}
