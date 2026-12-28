//! Кэш файлов сайтов: недавние в памяти, остальные на диске. На диске всё зашифровано ключом, который хранит Windows, а имена файлов — отпечатки с тем же ключом: по кэшу нельзя узнать, где вы были.
use crate::{net::Body, store, url::Url};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;
use windows::Win32::Security::Cryptography::*;

/// Файл из кэша: время последней проверки, сек; сколько ещё он свежий
#[derive(Clone)]
pub struct Kept { pub body: Body, pub at: u64, pub life: u64 }
struct Mem { m: HashMap<String, (Kept, Instant)>, size: usize }
const MEM: usize = 16 << 20;
/// Больше этого кэш на диске не держит; при уборке остаётся три четверти
const DISK: u64 = 256 << 20;
/// Файл крупнее на диск не пишется
const ONE: usize = 24 << 20;
static ON: AtomicBool = AtomicBool::new(false);
static WROTE: AtomicUsize = AtomicUsize::new(0);
fn mem() -> &'static Mutex<Mem> { static C: OnceLock<Mutex<Mem>> = OnceLock::new(); C.get_or_init(|| Mutex::new(Mem { m: HashMap::new(), size: 0 })) }
fn root() -> PathBuf { store::dir().join("cache") }

/// Хранить ли файлы между запусками. Выключение стирает всё, что было на диске
pub fn disk(on: bool) { if ON.swap(on, Relaxed) == on { return; } if on { let _ = std::thread::Builder::new().name("cache".into()).stack_size(256 << 10).spawn(|| { std::thread::sleep(std::time::Duration::from_secs(20)); sweep(DISK); }); } else { wipe(); } }
fn wipe() { let _ = std::fs::remove_dir_all(root()); }
pub fn clear() { { let mut c = mem().lock().unwrap(); c.m.clear(); c.size = 0; } wipe(); }
/// Стирает файлы, загруженные на страницах одного сайта
pub fn clear_site(site: &str) {
    { let mut c = mem().lock().unwrap(); c.m.retain(|k, _| k.split(' ').next() != Some(site)); c.size = c.m.values().map(|x| x.0.body.2.len()).sum(); }
    if let Some(k) = secret() { let _ = std::fs::remove_dir_all(root().join(&name(&k, site)[..16])); }
}

/// Сколько секунд ответ можно брать без вопросов к серверу; None — хранить нельзя
pub fn life(h: &[(String, String)]) -> Option<u64> {
    let get = |n: &str| h.iter().find(|x| x.0 == n).map(|x| x.1.as_str()); let secs = |s: &str| crate::net::http_date(s).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs());
    let cc = h.iter().filter(|x| x.0 == "cache-control").map(|x| x.1.to_ascii_lowercase()).collect::<Vec<_>>().join(","); let mut age = None; let mut check = false;
    for d in cc.split(',').map(str::trim) { match d.split_once('=').map_or((d, ""), |(a, b)| (a.trim(), b.trim().trim_matches('"'))) { ("no-store", _) => return None, ("no-cache", _) => check = true, ("max-age", n) => age = Some(n.parse::<u64>().unwrap_or(0)), _ => {} } }
    // Ответ зависит от того, кто спрашивает: каждый раз уточняем
    if check || h.iter().filter(|x| x.0 == "vary").flat_map(|x| x.1.split(',')).any(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "*" | "cookie" | "authorization")) { return Some(0); }
    let old = get("age").and_then(|a| a.trim().parse::<u64>().ok()).unwrap_or(0); let date = get("date").and_then(secs).unwrap_or_else(store::now);
    if let Some(a) = age { return Some(a.min(31_536_000).saturating_sub(old)); }
    if let Some(e) = get("expires") { return Some(secs(e).unwrap_or(0).saturating_sub(date).min(31_536_000)); }
    // Срок не указан: десятая часть возраста файла, но не больше суток
    Some(get("last-modified").and_then(secs).map_or(0, |m| (date.saturating_sub(m) / 10).min(86_400)))
}
/// Чем спросить сервер, изменился ли файл
pub fn ask(h: &[(String, String)]) -> Option<(&'static str, String)> { let get = |n: &str| h.iter().find(|x| x.0 == n).map(|x| x.1.clone()); get("etag").map(|e| ("If-None-Match", e)).or_else(|| get("last-modified").map(|e| ("If-Modified-Since", e))) }

impl Kept {
    /// Только что полученный файл пять секунд не перепрашивают: одна страница просит его несколько раз
    pub fn fresh(&self) -> bool { let n = store::now(); n >= self.at && n - self.at < self.life.max(5) }
    fn pack(&self, key: &str) -> Vec<u8> {
        let b = &self.body; let line = |s: &str| s.replace(['\n', '\r'], " "); let mut o = format!("{}\n{}\n{} {} {}\n", line(key), line(&b.0.to_string()), self.at, self.life, b.2.len());
        for (k, v) in b.1.iter().filter(|x| !x.0.starts_with("set-cookie")) { o += &format!("{}:{}\n", line(k), line(v)); } o.push('\n'); let mut o = o.into_bytes(); o.extend_from_slice(&b.2); o
    }
    fn unpack(b: &[u8], key: &str) -> Option<Kept> {
        let end = b.windows(2).position(|w| w == b"\n\n")?; let mut l = std::str::from_utf8(&b[..end]).ok()?.split('\n'); if l.next()? != key { return None; } let url = Url::parse(l.next()?)?;
        let n: Vec<u64> = l.next()?.split(' ').filter_map(|x| x.parse().ok()).collect(); let body = &b[end + 2..]; if n.len() != 3 || n[2] != body.len() as u64 { return None; }
        Some(Kept { body: Arc::new((url, l.filter_map(|x| x.split_once(':')).map(|(k, v)| (k.into(), v.into())).collect(), body.to_vec())), at: n[0], life: n[1] })
    }
}

/// Сервер ответил, что файл прежний: новые сроки, старое содержимое
pub fn renew(key: String, k: &Kept, h: &[(String, String)]) -> Kept {
    let mut l = k.body.1.clone(); for (n, _) in h { if !n.starts_with("content-") && !n.starts_with("set-cookie") { l.retain(|x| x.0 != *n); } } l.extend(h.iter().filter(|x| !x.0.starts_with("content-") && !x.0.starts_with("set-cookie")).cloned());
    let life = life(&l); let k = Kept { body: Arc::new((k.body.0.clone(), l, k.body.2.clone())), at: store::now(), life: life.unwrap_or(0) }; if life.is_some() { put(key, k.clone()); } k
}
/// Ключ начинается с сайта вкладки и сайта страницы: иначе по кэшу один сайт узнал бы о посещении другого
pub fn get(key: &str) -> Option<Kept> {
    if let Some((k, t)) = mem().lock().unwrap().m.get_mut(key) { *t = Instant::now(); return Some(k.clone()); }
    if !ON.load(Relaxed) { return None; } let p = path(&secret()?, key); let f = std::fs::read(&p).ok()?;
    let Some(k) = open(&f).and_then(|b| Kept::unpack(&b, key)) else { let _ = std::fs::remove_file(&p); return None }; drop(f);
    // Уборка начинает с тех файлов, которые дольше не нужны
    let day = std::time::Duration::from_secs(86_400); if let Ok(f) = std::fs::File::options().write(true).open(&p) { if f.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|e| e > day) { let _ = f.set_modified(std::time::SystemTime::now()); } }
    remember(key, &k); Some(k)
}
fn remember(key: &str, k: &Kept) {
    let n = k.body.2.len(); if n >= MEM / 4 { return; } let mut c = mem().lock().unwrap(); if let Some(x) = c.m.insert(key.into(), (k.clone(), Instant::now())) { c.size -= x.0.body.2.len(); } c.size += n;
    while c.size > MEM { let Some(k) = c.m.iter().min_by_key(|x| x.1 .1).map(|k| k.0.clone()) else { break }; if let Some(x) = c.m.remove(&k) { c.size -= x.0.body.2.len(); } }
}
pub fn put(key: String, k: Kept) {
    remember(&key, &k); let n = k.body.2.len(); if !ON.load(Relaxed) || n == 0 || n > ONE || (k.life < 60 && ask(&k.body.1).is_none()) { return; }
    crate::net::spawn(move || { let Some(s) = secret() else { return }; let Some(b) = seal(&k.pack(&key)) else { return }; let p = path(&s, &key);
        if let Some(d) = p.parent() { let _ = std::fs::create_dir_all(d); } static N: AtomicUsize = AtomicUsize::new(0); let t = p.with_extension(format!("{}~", N.fetch_add(1, Relaxed))); if std::fs::write(&t, &b).is_err() || std::fs::rename(&t, &p).is_err() { let _ = std::fs::remove_file(&t); }
        if WROTE.fetch_add(b.len(), Relaxed) + b.len() > 64 << 20 { WROTE.store(0, Relaxed); sweep(DISK); } });
}

// ---------- Диск ----------

fn secret() -> Option<[u8; 32]> {
    if cfg!(test) { return Some([7; 32]); } static K: OnceLock<Option<[u8; 32]>> = OnceLock::new(); *K.get_or_init(|| {
        if let Some(k) = store::unseal("cache.key").and_then(|b| b.try_into().ok()) { return Some(k); }
        let mut k = [0u8; 32]; unsafe { BCryptGenRandom(None, &mut k, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().ok()?; wipe(); store::seal("cache.key", &k).then_some(k)
    })
}
fn name(k: &[u8], s: &str) -> String { let mut h = crate::update::Sha::new(); h.add(k); h.add(s.as_bytes()); h.hex() }
fn path(k: &[u8], key: &str) -> PathBuf { root().join(&name(k, key.split(' ').next().unwrap_or(""))[..16]).join(&name(k, key)[..40]) }
struct Aes(BCRYPT_KEY_HANDLE);
impl Drop for Aes { fn drop(&mut self) { unsafe { let _ = BCryptDestroyKey(self.0); } } }
/// AES-256-GCM: 12 байт случайного числа, 16 байт печати, данные
fn crypt(b: &[u8], nonce: &mut [u8; 12], tag: &mut [u8; 16], enc: bool) -> Option<Vec<u8>> {
    unsafe {
        let mut k = BCRYPT_KEY_HANDLE::default(); BCryptGenerateSymmetricKey(BCRYPT_AES_GCM_ALG_HANDLE, &mut k, None, &secret()?, 0).ok().ok()?; let k = Aes(k);
        let i = BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO { cbSize: std::mem::size_of::<BCRYPT_AUTHENTICATED_CIPHER_MODE_INFO>() as u32, dwInfoVersion: 1, pbNonce: nonce.as_mut_ptr(), cbNonce: 12, pbTag: tag.as_mut_ptr(), cbTag: 16, ..Default::default() };
        let mut o = vec![0u8; b.len()]; let mut n = 0; let i = Some(&i as *const _ as *const std::ffi::c_void);
        if enc { BCryptEncrypt(k.0, Some(b), i, None, Some(&mut o), &mut n, BCRYPT_FLAGS(0)) } else { BCryptDecrypt(k.0, Some(b), i, None, Some(&mut o), &mut n, BCRYPT_FLAGS(0)) }.ok().ok()?; Some(o)
    }
}
fn seal(b: &[u8]) -> Option<Vec<u8>> { let (mut n, mut t) = ([0u8; 12], [0u8; 16]); unsafe { BCryptGenRandom(None, &mut n, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.ok().ok()?; let c = crypt(b, &mut n, &mut t, true)?; Some([&n[..], &t[..], &c[..]].concat()) }
fn open(b: &[u8]) -> Option<Vec<u8>> { if b.len() < 28 { return None; } crypt(&b[28..], &mut b[..12].try_into().ok()?, &mut b[12..28].try_into().ok()?, false) }
fn sweep(max: u64) {
    static ONE: Mutex<()> = Mutex::new(()); let Ok(_g) = ONE.try_lock() else { return }; let mut v = vec![]; for d in std::fs::read_dir(root()).into_iter().flatten().flatten() { let mut any = false; for f in std::fs::read_dir(d.path()).into_iter().flatten().flatten() { any = true; if let Ok(m) = f.metadata() { v.push((m.modified().ok(), m.len(), f.path())); } } if !any { let _ = std::fs::remove_dir(d.path()); } }
    let mut all: u64 = v.iter().map(|x| x.1).sum(); if all <= max { return; } v.sort(); for (_, n, p) in v { if all <= max / 4 * 3 { break; } if std::fs::remove_file(p).is_ok() { all -= n; } }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn h(l: &[(&str, &str)]) -> Vec<(String, String)> { l.iter().map(|x| (x.0.into(), x.1.into())).collect() }
    #[test] fn how_long_files_live() {
        assert_eq!(life(&h(&[("cache-control", "public, max-age=600"), ("age", "100")])), Some(500)); assert_eq!(life(&h(&[("cache-control", "No-Store")])), None); assert_eq!(life(&h(&[("cache-control", "max-age=9, no-cache")])), Some(0));
        assert_eq!(life(&h(&[("cache-control", "max-age=9"), ("vary", "Accept-Encoding, Cookie")])), Some(0)); assert_eq!(life(&h(&[("cache-control", "max-age=9"), ("vary", "Accept-Encoding")])), Some(9)); assert_eq!(life(&[]), Some(0));
        let d = ("date", "Tue, 01 Dec 2026 00:00:00 GMT"); assert_eq!(life(&h(&[d, ("expires", "Tue, 01 Dec 2026 01:00:00 GMT")])), Some(3600)); assert_eq!(life(&h(&[d, ("expires", "0")])), Some(0)); assert_eq!(life(&h(&[d, ("last-modified", "Mon, 30 Nov 2026 23:00:00 GMT")])), Some(360));
        assert_eq!(ask(&h(&[("last-modified", "x"), ("etag", "\"a\"")])), Some(("If-None-Match", "\"a\"".into())));
    }
    #[test] fn files_survive_and_stay_secret() {
        let Some(s) = secret() else { panic!("нет ключа") }; let k = Kept { body: Arc::new((Url::parse("https://cdn.example/a.js").unwrap(), h(&[("etag", "\"1\""), ("set-cookie", "id=5"), ("x", "a\nb")]), b"var\n\n\0x".to_vec())), at: 7, life: 9 };
        let key = "shop.example shop.example https://cdn.example/a.js"; let mut b = seal(&k.pack(key)).unwrap(); assert!(!b.windows(3).any(|w| w == b"cdn")); let r = Kept::unpack(&open(&b).unwrap(), key).unwrap();
        assert_eq!((r.at, r.life, r.body.2.as_slice(), r.body.0.to_string()), (7, 9, &b"var\n\n\0x"[..], "https://cdn.example/a.js".to_string())); assert_eq!(r.body.1, h(&[("etag", "\"1\""), ("x", "a b")]));
        // Чужой ключ и подправленный файл не принимаются
        assert!(Kept::unpack(&open(&b).unwrap(), "другой").is_none()); let n = b.len(); b[n - 1] ^= 1; assert!(open(&b).is_none()); assert!(open(&b[..20]).is_none());
        assert_eq!(path(&s, key).parent(), path(&s, "shop.example x https://b.example/").parent()); assert!(!k.fresh());
    }
}
