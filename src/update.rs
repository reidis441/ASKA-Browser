//! Обновления через GitHub Releases. Версия, размер, SHA-256 и список изменений лежат в репозитории в updates/latest.txt
//! и подписаны ключом, которого нет ни на GitHub, ни в репозитории: взлом учётной записи не даст подсунуть чужую программу.
use crate::net::{self, Req};
use crate::url::Url;
use std::io::Write;
use std::path::{Path, PathBuf};
use windows::Win32::Security::Cryptography::*;

pub const REPO: &str = "reidis441/ASKA-Browser";
pub const ASSET: &str = "aska.exe";

// ---------- JSON ----------
#[derive(Debug, Clone, PartialEq)]
pub enum J { Null, Bool(bool), Num(f64), Str(String), Arr(Vec<J>), Obj(Vec<(String, J)>) }
impl J {
    pub fn get(&self, k: &str) -> &J { if let J::Obj(v) = self { if let Some(x) = v.iter().find(|x| x.0 == k) { return &x.1; } } &J::Null }
    pub fn str(&self) -> &str { if let J::Str(s) = self { s } else { "" } }
    pub fn num(&self) -> f64 { if let J::Num(n) = self { *n } else { 0.0 } }
    pub fn arr(&self) -> &[J] { if let J::Arr(a) = self { a } else { &[] } }
    pub fn parse(s: &str) -> Option<J> { let b = s.as_bytes(); let mut i = 0; let v = val(b, &mut i, 0)?; ws(b, &mut i); (i == b.len()).then_some(v) }
}
fn ws(b: &[u8], i: &mut usize) { while *i < b.len() && b[*i].is_ascii_whitespace() { *i += 1; } }
fn val(b: &[u8], i: &mut usize, d: u32) -> Option<J> {
    if d > 64 { return None; }
    ws(b, i);
    match *b.get(*i)? {
        b'{' => { *i += 1; let mut o = vec![]; ws(b, i); if b.get(*i) == Some(&b'}') { *i += 1; return Some(J::Obj(o)); } loop { ws(b, i); let k = string(b, i)?; ws(b, i); if *b.get(*i)? != b':' { return None; } *i += 1; o.push((k, val(b, i, d + 1)?)); ws(b, i); match *b.get(*i)? { b',' => *i += 1, b'}' => { *i += 1; return Some(J::Obj(o)); } _ => return None } } }
        b'[' => { *i += 1; let mut o = vec![]; ws(b, i); if b.get(*i) == Some(&b']') { *i += 1; return Some(J::Arr(o)); } loop { o.push(val(b, i, d + 1)?); ws(b, i); match *b.get(*i)? { b',' => *i += 1, b']' => { *i += 1; return Some(J::Arr(o)); } _ => return None } } }
        b'"' => string(b, i).map(J::Str),
        b't' if b[*i..].starts_with(b"true") => { *i += 4; Some(J::Bool(true)) }
        b'f' if b[*i..].starts_with(b"false") => { *i += 5; Some(J::Bool(false)) }
        b'n' if b[*i..].starts_with(b"null") => { *i += 4; Some(J::Null) }
        _ => { let s = *i; while *i < b.len() && matches!(b[*i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') { *i += 1; } std::str::from_utf8(&b[s..*i]).ok()?.parse().ok().map(J::Num) }
    }
}
fn string(b: &[u8], i: &mut usize) -> Option<String> {
    if *b.get(*i)? != b'"' { return None; }
    *i += 1;
    let mut o: Vec<u8> = vec![];
    let hex = |i: &mut usize| -> Option<u32> { let v = u32::from_str_radix(std::str::from_utf8(b.get(*i..*i + 4)?).ok()?, 16).ok()?; *i += 4; Some(v) };
    loop {
        let c = *b.get(*i)?; *i += 1;
        match c {
            b'"' => return String::from_utf8(o).ok(),
            b'\\' => { let e = *b.get(*i)?; *i += 1; let ch = match e { b'n' => '\n', b't' => '\t', b'r' => '\r', b'b' => '\u{8}', b'f' => '\u{c}', b'u' => { let mut v = hex(i)?; if (0xd800..0xdc00).contains(&v) && b.get(*i..*i + 2) == Some(b"\\u") { *i += 2; let l = hex(i)?; if (0xdc00..0xe000).contains(&l) { v = 0x10000 + ((v - 0xd800) << 10) + (l - 0xdc00); } } char::from_u32(v).unwrap_or('\u{fffd}') } c => c as char }; o.extend(ch.encode_utf8(&mut [0; 4]).as_bytes()); }
            _ => o.push(c),
        }
    }
}

// ---------- Список изменений ----------
#[derive(Debug, Clone, PartialEq)]
pub struct Note { pub version: String, pub date: String, pub title: String, pub items: Vec<String> }
pub const LOG: &str = include_str!("../docs/CHANGELOG.md");
/// Разбирает «## 0.6.0 · 28.12.2026 — Название» и пункты под ним
pub fn notes(s: &str) -> Vec<Note> {
    let mut o: Vec<Note> = vec![];
    for l in s.lines() {
        if let Some(h) = l.strip_prefix("## ") { let (a, title) = h.split_once(" — ").unwrap_or((h, "")); let (v, d) = a.split_once(" · ").unwrap_or((a, "")); o.push(Note { version: v.trim().into(), date: d.trim().into(), title: title.trim().into(), items: vec![] }); }
        else if let (Some(i), Some(n)) = (l.strip_prefix("- "), o.last_mut()) { n.items.push(i.trim().into()); }
    }
    o
}

// ---------- Версии и выпуск ----------
#[derive(Debug, Clone)]
pub struct Release { pub version: String, pub notes: Vec<Note>, pub url: Url, pub size: u64, pub sha: String }

pub fn newer(a: &str, b: &str) -> bool {
    let p = |s: &str| -> Vec<u32> { s.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next().unwrap_or("").split('.').map(|x| x.parse().unwrap_or(0)).collect() };
    let (mut a, mut b) = (p(a), p(b)); let n = a.len().max(b.len()); a.resize(n, 0); b.resize(n, 0); a > b
}
/// Открытая половина ключа. Закрытая хранится только у автора, см. examples/sign.rs
const KEY: &str = include_str!("../assets/update.pub");
/// Первая строка файла — подпись всего, что идёт после неё. Непонятное и неподписанное отбрасывается целиком.
pub fn read(s: &str, key: &str) -> std::result::Result<Release, String> {
    let s = s.replace('\r', ""); let (sig, text) = s.split_once('\n').unwrap_or(("", ""));
    if !sig.strip_prefix("signature ").is_some_and(|x| sign::check(key, text, x)) { return Err("Подпись обновления не сошлась, оно отклонено".into()); }
    let (h, log) = text.split_once("\n\n").unwrap_or((text, "")); let get = |k: &str| h.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(' ')).unwrap_or("");
    let (version, sha, size) = (get("version"), get("sha256"), get("size").parse().unwrap_or(0));
    if get("aska-update") != "1" || version.is_empty() || !version.bytes().all(|c| c.is_ascii_digit() || c == b'.') || sha.len() != 64 || size == 0 { return Err("Непонятное описание обновления".into()); }
    let url = Url::parse(&format!("https://github.com/{REPO}/releases/download/v{version}/{ASSET}")).ok_or("Непонятный адрес обновления")?;
    Ok(Release { version: version.into(), notes: notes(log), url, size, sha: sha.to_ascii_lowercase() })
}
/// Только для проверки на локальном сервере: ASKA_MOCK="адрес|размер|sha256". В выпускаемой сборке этого кода нет.
#[cfg(feature = "mock")]
pub fn latest() -> std::result::Result<Release, String> { let v = std::env::var("ASKA_MOCK").map_err(|_| "нет ASKA_MOCK")?; let p: Vec<&str> = v.split('|').collect(); Ok(Release { version: "9.9.0".into(), notes: notes("## 9.9.0 · 01.02.2027 — Проверка\n- Первое изменение\n- Второе\n## 9.8.0 · 01.01.2027 — Ещё одна\n- Пропущенная версия"), url: Url::parse(p[0]).unwrap(), size: p[1].parse().unwrap(), sha: p[2].into() }) }
/// Последний выпуск. Err — человекочитаемая причина.
#[cfg(not(feature = "mock"))]
pub fn latest() -> std::result::Result<Release, String> {
    let url = Url::parse(&format!("https://raw.githubusercontent.com/{REPO}/main/updates/latest.txt")).unwrap();
    let mut r = net::open(&Req { url, accept: "text/plain", ..Default::default() }).map_err(|e| e.to_string())?;
    match r.status { 200 => {} 404 => return Err("Описание обновления пока не опубликовано".into()), 403 | 429 => return Err("GitHub временно ограничил число запросов, попробуйте позже".into()), s => return Err(format!("GitHub ответил кодом {s}")) }
    let b = r.read_all(1 << 20).map_err(|e| e.to_string())?;
    read(&String::from_utf8_lossy(&b), KEY.trim())
}

/// Подпись ECDSA P-256 средствами Windows. Ключи и подпись записаны шестнадцатеричными цифрами.
pub mod sign {
    use super::*;
    use windows::core::{Result, PCWSTR};
    fn hex(b: &[u8]) -> String { b.iter().map(|b| format!("{b:02x}")).collect() }
    fn bytes(s: &str) -> Option<Vec<u8>> { let s = s.trim().as_bytes(); if s.len() % 2 != 0 { return None; } s.chunks(2).map(|c| u8::from_str_radix(std::str::from_utf8(c).ok()?, 16).ok()).collect() }
    fn digest(s: &str) -> Vec<u8> { let mut h = Sha::new(); h.add(s.as_bytes()); bytes(&h.hex()).unwrap_or_default() }
    struct Key(BCRYPT_KEY_HANDLE);
    impl Drop for Key { fn drop(&mut self) { unsafe { let _ = BCryptDestroyKey(self.0); } } }
    fn load(kind: PCWSTR, b: &[u8]) -> Option<Key> { let mut k = BCRYPT_KEY_HANDLE::default(); unsafe { BCryptImportKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, None, kind, &mut k, b, 0) }.ok().ok()?; Some(Key(k)) }
    fn dump(k: &Key, kind: PCWSTR) -> Result<String> { let (mut b, mut n) = ([0u8; 256], 0); unsafe { BCryptExportKey(k.0, None, kind, Some(&mut b), &mut n, 0) }.ok()?; Ok(hex(&b[..n as usize])) }
    pub fn check(key: &str, text: &str, sig: &str) -> bool {
        let (Some(k), Some(s)) = (bytes(key), bytes(sig)) else { return false }; if s.len() != 64 { return false; }
        load(BCRYPT_ECCPUBLIC_BLOB, &k).is_some_and(|k| unsafe { BCryptVerifySignature(k.0, None, &digest(text), &s, BCRYPT_FLAGS(0)) }.is_ok())
    }
    /// Новая пара: закрытый и открытый ключ
    pub fn pair() -> Result<(String, String)> { unsafe { let mut k = BCRYPT_KEY_HANDLE::default(); BCryptGenerateKeyPair(BCRYPT_ECDSA_P256_ALG_HANDLE, &mut k, 256, 0).ok()?; let k = Key(k); BCryptFinalizeKeyPair(k.0, 0).ok()?; Ok((dump(&k, BCRYPT_ECCPRIVATE_BLOB)?, dump(&k, BCRYPT_ECCPUBLIC_BLOB)?)) } }
    pub fn make(key: &str, text: &str) -> Option<String> { let k = load(BCRYPT_ECCPRIVATE_BLOB, &bytes(key)?)?; let (mut o, mut n) = ([0u8; 64], 0); unsafe { BCryptSignHash(k.0, None, &digest(text), Some(&mut o), &mut n, BCRYPT_FLAGS(0)) }.ok().ok()?; (n == 64).then(|| hex(&o)) }
}

pub struct Sha(BCRYPT_HASH_HANDLE);
impl Sha {
    pub fn new() -> Sha { let mut h = BCRYPT_HASH_HANDLE::default(); unsafe { let _ = BCryptCreateHash(BCRYPT_SHA256_ALG_HANDLE, &mut h, None, None, 0); } Sha(h) }
    pub fn add(&mut self, b: &[u8]) { unsafe { let _ = BCryptHashData(self.0, b, 0); } }
    pub fn hex(self) -> String { let mut o = [0u8; 32]; unsafe { if BCryptFinishHash(self.0, &mut o, 0).is_err() { return String::new(); } } o.iter().map(|b| format!("{b:02x}")).collect() }
}
impl Default for Sha { fn default() -> Self { Self::new() } }
impl Drop for Sha { fn drop(&mut self) { unsafe { let _ = BCryptDestroyHash(self.0); } } }

/// Скачивает выпуск в файл, докачивая после обрывов, и сверяет контрольную сумму.
pub fn fetch(r: &Release, to: &Path, progress: impl Fn(u64, u64)) -> std::result::Result<(), String> {
    let part = crate::download::suffix(to, ".part");
    let mut f = std::fs::File::create(&part).map_err(|e| format!("Не удалось создать файл: {e}"))?;
    let (mut got, mut fails, mut sha) = (0u64, 0u32, Sha::new());
    let mut buf = vec![0u8; 128 << 10];
    let done = |f: std::fs::File, e: String| { drop(f); let _ = std::fs::remove_file(&part); Err(e) };
    while got < r.size || r.size == 0 {
        let q = Req { url: r.url.clone(), accept: "application/octet-stream", dl: true, range: (got > 0).then_some(got), ..Default::default() };
        let err = match net::open(&q) {
            Ok(mut s) if s.status == 200 || s.status == 206 => {
                if got > 0 && s.status == 200 { let mut skip = got; while skip > 0 { let n = buf.len().min(skip as usize); match s.read(&mut buf[..n]) { Ok(0) | Err(_) => break, Ok(n) => skip -= n as u64 } } }
                loop { match s.read(&mut buf) { Ok(0) => break "соединение закрыто".to_string(), Ok(n) => { if f.write_all(&buf[..n]).is_err() { return done(f, "Не хватает места на диске".into()); } sha.add(&buf[..n]); got += n as u64; fails = 0; progress(got, r.size); if got > r.size.max(1) + (1 << 20) { return done(f, "Файл больше заявленного".into()); } } Err(e) => break e.to_string() } }
            }
            Ok(s) => format!("сервер ответил кодом {}", s.status),
            Err(e) => e.to_string(),
        };
        if got >= r.size { break; }
        fails += 1;
        if fails > 40 { return done(f, format!("Не удалось скачать: {err}")); }
        std::thread::sleep(std::time::Duration::from_millis((300 * fails as u64).min(3000)));
    }
    if f.sync_all().is_err() { return done(f, "Ошибка записи на диск".into()); }
    if sha.hex() != r.sha { return done(f, "Контрольная сумма не совпала, файл отброшен".into()); }
    drop(f);
    if std::fs::read(&part).map(|b| !b.starts_with(b"MZ")).unwrap_or(true) { let _ = std::fs::remove_file(&part); return Err("Это не программа Windows".into()); }
    let _ = std::fs::remove_file(to);
    std::fs::rename(&part, to).map_err(|e| e.to_string())
}
pub fn exe() -> PathBuf { std::env::current_exe().unwrap_or_default() }
/// Подменяет работающую программу: старая переименовывается и удаляется при следующем запуске.
pub fn swap(new: &Path) -> std::result::Result<(), String> {
    let e = exe(); let old = e.with_file_name("aska.old.exe");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&e, &old).map_err(|_| "Нет прав на замену программы".to_string())?;
    if let Err(x) = std::fs::rename(new, &e) { let _ = std::fs::rename(&old, &e); return Err(x.to_string()); }
    Ok(())
}
/// Прежняя копия ещё пару секунд может быть занята завершающимся процессом
pub fn cleanup() { let p = exe().with_file_name("aska.old.exe"); if p.exists() { std::thread::spawn(move || for _ in 0..40 { if std::fs::remove_file(&p).is_ok() || !p.exists() { break; } std::thread::sleep(std::time::Duration::from_millis(500)); }); } }

#[cfg(test)]
mod tests {
    use super::*;
    fn js(url: &str, dg: &str) -> String { format!(r#"{{"body":"Привет\n\u041c\ud83d\ude00","assets":[{{"name":"other.zip"}},{{"name":"aska.exe","size":12,"digest":"{dg}","browser_download_url":"{url}"}}]}}"#) }
    #[test] fn json() { let j = J::parse(&js("x", "y")).unwrap(); assert_eq!(j.get("body").str(), "Привет\nМ😀"); assert!(J::parse("[1,2").is_none()); assert!(J::parse(&"[".repeat(9999)).is_none()); assert_eq!(J::parse("[1,-2.5e1]").unwrap().arr()[1].num(), -25.0); }
    #[test] fn versions() { assert!(newer("v0.2.0", "0.1.9")); assert!(newer("0.10", "0.9.9")); assert!(!newer("0.1.0", "0.1")); assert!(!newer("junk", "0.1.0")); }
    #[test] fn only_signed_updates() {
        let (sec, open) = sign::pair().unwrap(); let (_, other) = sign::pair().unwrap();
        let text = |v: &str| format!("aska-update 1\nversion {v}\nsize 12\nsha256 {}\n\n## 0.7.0 · 1.1.2027 — Имя\n- Раз\n- Два\n", "a".repeat(64)); let file = |t: &str| format!("signature {}\n{t}", sign::make(&sec, t).unwrap());
        let good = file(&text("0.7.0")); let r = read(&good, &open).unwrap();
        assert_eq!((r.version.as_str(), r.size, r.url.to_string().as_str()), ("0.7.0", 12, "https://github.com/reidis441/ASKA-Browser/releases/download/v0.7.0/aska.exe")); assert_eq!(r.notes, [Note { version: "0.7.0".into(), date: "1.1.2027".into(), title: "Имя".into(), items: vec!["Раз".into(), "Два".into()] }]);
        assert!(read(&good.replace('\n', "\r\n"), &open).is_ok(), "переводы строк Windows");
        for bad in [good.replace("0.7.0", "0.8.0"), good.replace("size 12", "size 13"), good.replace("Раз", "Рас"), format!("{good} "), text("0.7.0"), String::new(), "signature \n".into(), format!("signature {}\n{}", "0".repeat(128), text("0.7.0"))] { assert!(read(&bad, &open).is_err(), "{bad}"); }
        assert!(read(&good, &other).is_err()); assert!(read(&good, KEY.trim()).is_err());
        for v in ["../../../evil/x", "0.7.0/../../..", ""] { assert!(read(&file(&text(v)), &open).is_err(), "{v}"); }
    }
    #[test] fn changelog_covers_this_version() { let n = notes(LOG); assert_eq!(n[0].version, env!("CARGO_PKG_VERSION")); assert!(n.iter().all(|n| !n.items.is_empty() && !n.date.is_empty() && !n.title.is_empty())); assert!(n.windows(2).all(|w| newer(&w[0].version, &w[1].version))); }
    /// Описание в репозитории подписано ключом, который вшит в браузер
    #[test] fn published_file_is_signed() { if let Ok(s) = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/updates/latest.txt")) { read(&s, KEY.trim()).unwrap(); } }
    #[test] fn sha256() { let mut s = Sha::new(); s.add(b"abc"); assert_eq!(s.hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"); }
}
