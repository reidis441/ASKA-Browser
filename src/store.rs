//! Данные пользователя в %LOCALAPPDATA%\ASKA. История, закладки, заметки и сессия шифруются DPAPI (ключ — учётная запись Windows).
use crate::url::Url;
use std::path::PathBuf;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Security::Cryptography::*;
use windows::Win32::UI::Shell::*;

pub fn now() -> u64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0) }
pub fn known(f: &GUID) -> PathBuf { unsafe { SHGetKnownFolderPath(f, KF_FLAG_DEFAULT, HANDLE::default()).ok().and_then(|p| { let s = p.to_string().ok(); windows::Win32::System::Com::CoTaskMemFree(Some(p.0 as _)); s }).map(PathBuf::from).unwrap_or_default() } }
pub fn dir() -> PathBuf { match std::env::var_os("ASKA_DATA") { Some(d) => d.into(), None => known(&FOLDERID_LocalAppData).join("ASKA") } }
/// Своя картинка стартовой страницы
pub fn wall() -> PathBuf { dir().join("wall.img") }

fn crypt(b: &[u8], enc: bool) -> Option<Vec<u8>> {
    unsafe {
        let i = CRYPT_INTEGER_BLOB { cbData: b.len() as u32, pbData: b.as_ptr() as *mut u8 };
        let mut o = CRYPT_INTEGER_BLOB::default();
        if enc { CryptProtectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o).ok()? } else { CryptUnprotectData(&i, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut o).ok()? }
        let v = std::slice::from_raw_parts(o.pbData, o.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(o.pbData as _));
        Some(v)
    }
}
/// Шифрованный файл с любым содержимым
pub fn seal(name: &str, b: &[u8]) -> bool { if let Some(p) = std::path::Path::new(name).parent() { let _ = std::fs::create_dir_all(dir().join(p)); } crypt(b, true).is_some_and(|b| write(name, &b)) }
pub fn unseal(name: &str) -> Option<Vec<u8>> { crypt(&std::fs::read(dir().join(name)).ok()?, false) }
fn write(name: &str, b: &[u8]) -> bool { let d = dir(); let _ = std::fs::create_dir_all(&d); let t = d.join(format!("{name}~")); std::fs::write(&t, b).is_ok() && std::fs::rename(&t, d.join(name)).is_ok() }
pub fn secret(name: &str) -> String { std::fs::read(dir().join(name)).ok().and_then(|b| crypt(&b, false)).and_then(|b| String::from_utf8(b).ok()).unwrap_or_default() }
pub fn keep(name: &str, s: &str) -> bool { crypt(s.as_bytes(), true).is_some_and(|b| write(name, &b)) }
fn flat(s: &str) -> String { s.replace(['\t', '\n', '\r'], " ") }

/// Сколько видео в ряду можно выбрать для YouTube
pub const ROWS: std::ops::RangeInclusive<u8> = 2..=8;
pub const ENGINES: [(&str, &str, &str); 4] = [
    ("DuckDuckGo", "https://html.duckduckgo.com/html/?q=", "Без слежки, работает быстрее всего"),
    ("Brave Search", "https://search.brave.com/search?q=", "Собственный независимый индекс"),
    ("Bing", "https://www.bing.com/search?q=", "Поиск Microsoft"),
    ("Википедия", "https://ru.wikipedia.org/w/index.php?search=", "Поиск по статьям"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct Cfg { pub engine: usize, /// сколько видео в ряду на YouTube; 0 — решает сам YouTube
    pub row: u8, /// прозрачность верхней панели: 0 — сплошная, 3 — почти прозрачная
    pub glass: u8, /// панель спрятана и выезжает по наведению на верхний край
    pub hide: bool, /// стартовая: 0 — рисунок ASKA, 1 — своя картинка слева, 2 — своя на всё окно
    pub wall: u8, pub dark: bool, pub block: bool, pub images: bool, pub js: bool, pub history: bool, pub session: bool, pub art: bool, pub clock: bool, pub tiles: bool, pub updates: bool, pub passwords: bool, pub hello: bool, pub sites: bool, pub dir: PathBuf, pub win: Option<(i32, i32, i32, i32, bool)> }
impl Default for Cfg { fn default() -> Self { Cfg { engine: 0, row: 0, glass: 0, hide: false, wall: 0, dark: true, block: true, images: true, js: true, history: true, session: false, art: true, clock: true, tiles: true, updates: true, passwords: true, hello: true, sites: true, dir: known(&FOLDERID_Downloads), win: None } } }
impl Cfg {
    pub fn load() -> Cfg {
        let mut c = Cfg::default();
        for l in std::fs::read_to_string(dir().join("settings.txt")).unwrap_or_default().lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            if k == "engine" { c.engine = v.parse().ok().filter(|&n: &usize| n < ENGINES.len()).unwrap_or(0); }
            else if k == "row" { c.row = v.parse().ok().filter(|n| ROWS.contains(n)).unwrap_or(0); }
            else if k == "glass" { c.glass = v.parse().ok().filter(|n| *n < 4).unwrap_or(0); }
            else if k == "wall" { c.wall = v.parse().ok().filter(|n| *n < 3).unwrap_or(0); }
            else if k == "dir" { let p = PathBuf::from(v); if p.is_absolute() { c.dir = p; } }
            else if k == "win" { let n: Vec<i32> = v.split(',').filter_map(|x| x.parse().ok()).collect(); if n.len() == 5 && n[2] > 200 && n[3] > 200 { c.win = Some((n[0], n[1], n[2], n[3], n[4] == 1)); } }
            else if let Some(b) = c.flag(k) { *b = v == "1"; }
        }
        c
    }
    pub fn flag(&mut self, k: &str) -> Option<&mut bool> { Some(match k { "hide" => &mut self.hide, "dark" => &mut self.dark, "block" => &mut self.block, "images" => &mut self.images, "js" => &mut self.js, "history" => &mut self.history, "session" => &mut self.session, "art" => &mut self.art, "clock" => &mut self.clock, "tiles" => &mut self.tiles, "passwords" => &mut self.passwords, "updates" => &mut self.updates, "sites" => &mut self.sites, "hello" => &mut self.hello, _ => return None }) }
    pub fn save(&self) {
        let mut c = self.clone();
        let mut o = format!("engine={}\nrow={}\nglass={}\nwall={}\ndir={}\n", self.engine, self.row, self.glass, self.wall, self.dir.display());
        for k in ["hide", "dark", "block", "images", "js", "history", "session", "art", "clock", "tiles", "updates", "passwords", "hello", "sites"] { o += &format!("{k}={}\n", *c.flag(k).unwrap() as u8); }
        if let Some(w) = self.win { o += &format!("win={},{},{},{},{}\n", w.0, w.1, w.2, w.3, w.4 as u8); }
        write("settings.txt", o.as_bytes());
    }
    pub fn search(&self, q: &str) -> Url { Url::parse(&format!("{}{}", ENGINES[self.engine].1, crate::url::form_encode(q))).unwrap_or_default() }
}

#[derive(Clone, Debug)]
pub struct Rec { pub url: String, pub title: String, pub time: u64 }
fn recs(s: &str) -> Vec<Rec> { s.lines().filter_map(|l| { let mut p = l.splitn(3, '\t'); let time = p.next()?.parse().ok()?; let url = p.next()?.to_string(); Url::parse(&url).filter(|u| u.is_web())?; Some(Rec { time, url, title: p.next()?.to_string() }) }).collect() }
fn dump(v: &[Rec]) -> String { v.iter().map(|r| format!("{}\t{}\t{}\n", r.time, flat(&r.url), flat(&r.title))).collect() }

/// Номер последней записи журнала и есть ли ещё не записанное
static HIST: std::sync::Mutex<(u64, bool)> = std::sync::Mutex::new((0, false));
pub struct Store { pub hist: Vec<Rec>, pub marks: Vec<Rec>, pub tiles: Vec<Rec>, pub notes: String, dirty: bool }
impl Store {
    pub fn load() -> Store {
        let t = secret("tiles.dat");
        let tiles = if t.is_empty() { [("YouTube", "https://www.youtube.com/"), ("Telegram", "https://web.telegram.org/"), ("VK", "https://vk.com/"), ("GitHub", "https://github.com/")].map(|(t, u)| Rec { url: u.into(), title: t.into(), time: 0 }).to_vec() } else { recs(&t) };
        Store { hist: recs(&secret("history.dat")), marks: recs(&secret("bookmarks.dat")), notes: secret("notes.dat"), tiles, dirty: false }
    }
    #[cfg(test)] pub fn load_empty() -> Store { Store { hist: vec![], marks: vec![], tiles: vec![], notes: String::new(), dirty: false } }
    pub fn visit(&mut self, url: &Url, title: &str) {
        let u = url.without_fragment().to_string();
        if u.len() > 2000 { return; }
        // Повтор той же страницы за последние полчаса не дублируется
        let t = now();
        if let Some(i) = self.hist.iter().rposition(|r| r.url == u).filter(|&i| t - self.hist[i].time < 1800) { self.hist.remove(i); }
        self.hist.push(Rec { url: u, title: title.to_string(), time: t });
        if self.hist.len() > 6000 { self.hist.drain(..500); }
        self.dirty = true;
    }
    /// Записать журнал сейчас же; flush_soon — в стороне от окна. Старая запись не ляжет поверх новой и не вернёт стёртое
    pub fn flush(&mut self) { let mut g = HIST.lock().unwrap(); g.0 += 1; if std::mem::take(&mut self.dirty) || g.1 { g.1 = !keep("history.dat", &dump(&self.hist)); } }
    pub fn flush_soon(&mut self) {
        if !std::mem::take(&mut self.dirty) { return; } let n = { let mut g = HIST.lock().unwrap(); g.0 += 1; g.1 = true; g.0 }; let s = dump(&self.hist);
        std::thread::spawn(move || { let Some(b) = crypt(s.as_bytes(), true) else { return }; let mut g = HIST.lock().unwrap(); if g.0 == n && write("history.dat", &b) { g.1 = false; } });
    }
    pub fn clear_history(&mut self) { self.hist.clear(); self.dirty = false; let mut g = HIST.lock().unwrap(); *g = (g.0 + 1, false); let _ = std::fs::remove_file(dir().join("history.dat")); }
    pub fn forget(&mut self, url: &str, time: u64) { self.hist.retain(|r| !(r.url == url && r.time == time)); self.dirty = true; }
    pub fn marked(&self, u: &Url) -> bool { let s = u.without_fragment().to_string(); self.marks.iter().any(|r| r.url == s) }
    /// true — добавлена, false — убрана
    pub fn toggle_mark(&mut self, u: &Url, title: &str) -> bool {
        let s = u.without_fragment().to_string();
        let had = self.marks.iter().any(|r| r.url == s);
        if had { self.marks.retain(|r| r.url != s); } else { self.marks.push(Rec { title: if title.is_empty() { u.display() } else { title.into() }, url: s, time: now() }); }
        keep("bookmarks.dat", &dump(&self.marks));
        !had
    }
    /// Закладки из файла: сколько добавлено, сколько уже было
    pub fn take_marks(&mut self, l: Vec<Rec>) -> (usize, usize) { let (n, all) = (self.marks.len(), l.len()); let mut had: std::collections::HashSet<String> = self.marks.iter().map(|r| r.url.clone()).collect(); for r in l { if had.insert(r.url.clone()) { self.marks.push(r); } } let add = self.marks.len() - n; if add > 0 { keep("bookmarks.dat", &dump(&self.marks)); } (add, all - add) }
    pub fn save_tiles(&self) { keep("tiles.dat", &if self.tiles.is_empty() { "\n".into() } else { dump(&self.tiles) }); }
    pub fn save_notes(&mut self, s: &str) { self.notes = s.into(); keep("notes.dat", s); }
    pub fn suggest(&self, q: &str) -> Vec<(String, String, bool)> {
        let q = q.trim().to_lowercase();
        if q.is_empty() { return vec![]; }
        let words: Vec<&str> = q.split_whitespace().collect();
        let mut o: Vec<(i64, String, String, bool)> = vec![];
        let t = now();
        let mut add = |r: &Rec, mark: bool| {
            let u = Url::parse(&r.url).map(|u| u.display()).unwrap_or_default();
            let (l, tl) = (u.to_lowercase(), r.title.to_lowercase());
            if !words.iter().all(|w| l.contains(w) || tl.contains(w)) { return; }
            let host = l.trim_start_matches("www.");
            let mut s = if host.starts_with(&q) { 600 - host.len().min(300) as i64 } else if tl.starts_with(&q) { 200 } else { 0 };
            s += if mark { 150 } else { 0 } + (100 - ((t - r.time.min(t)) / 86400).min(100) as i64);
            if let Some(x) = o.iter_mut().find(|x| x.1 == r.url) { x.0 = x.0.max(s) + 12; x.3 |= mark; } else { o.push((s, r.url.clone(), r.title.clone(), mark)); }
        };
        for r in &self.marks { add(r, true); }
        for r in self.hist.iter().rev().take(4000) { add(r, false); }
        o.sort_by(|a, b| b.0.cmp(&a.0));
        o.into_iter().take(6).map(|x| (x.1, x.2, x.3)).collect()
    }
}
pub fn save_session(v: &[String]) { if v.is_empty() { let _ = std::fs::remove_file(dir().join("session.dat")); } else { keep("session.dat", &v.join("\n")); } }
pub fn session() -> Vec<Url> { secret("session.dat").lines().filter_map(Url::parse).filter(|u| u.is_web()).take(60).collect() }
/// Адреса восстановленных загрузок и отметка «уже спрашивали» не хранятся: загрузчик помнит их сам в файлах .aska.
pub fn local_time(t: u64) -> (u32, u32, u32, u32, u32, u32) {
    use windows::Win32::System::{SystemInformation::*, Time::*};
    unsafe { let v = t * 10_000_000 + 116_444_736_000_000_000; let f = FILETIME { dwLowDateTime: v as u32, dwHighDateTime: (v >> 32) as u32 }; let mut u = SYSTEMTIME::default(); let mut l = SYSTEMTIME::default(); let _ = FileTimeToSystemTime(&f, &mut u); let _ = SystemTimeToTzSpecificLocalTime(None, &u, &mut l); let _ = GetLocalTime; (l.wYear as u32, l.wMonth as u32, l.wDay as u32, l.wDayOfWeek as u32, l.wHour as u32, l.wMinute as u32) }
}
pub fn date(t: u64) -> String { let l = local_time(t); let m = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"][(l.1.clamp(1, 12) - 1) as usize]; let d = ["Воскресенье", "Понедельник", "Вторник", "Среда", "Четверг", "Пятница", "Суббота"][(l.3 % 7) as usize]; format!("{d}, {} {m}", l.2) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn crypt_round() { let e = crypt("секрет".as_bytes(), true).unwrap(); assert!(!e.windows(4).any(|w| w == &"секрет".as_bytes()[..4])); assert_eq!(crypt(&e, false).unwrap(), "секрет".as_bytes()); }
    #[test] fn suggest_and_records() {
        let r = |u: &str, t: &str| Rec { url: u.into(), title: t.into(), time: now() };
        let v = vec![r("https://github.com/rust", "Rust\tна GitHub\n"), r("https://ru.wikipedia.org/", "Википедия")];
        let b = recs(&dump(&v)); assert_eq!(b.len(), 2); assert_eq!(b[0].title, "Rust на GitHub ");
        assert!(recs("1\tjavascript:alert(1)\tx\n1\taska://do/x\ty").is_empty());
        let s = Store { hist: b, marks: vec![], tiles: vec![], notes: String::new(), dirty: false };
        assert_eq!(s.suggest("git")[0].0, "https://github.com/rust"); assert_eq!(s.suggest("вики").len(), 1); assert!(s.suggest("нет такого").is_empty());
    }
}
