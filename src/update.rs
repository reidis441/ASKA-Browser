//! Обновления через GitHub Releases. Файл принимается, только если совпал SHA-256 из ответа GitHub.
use crate::net::{self, Req};
use crate::url::Url;
use std::io::Write;
use std::path::{Path, PathBuf};
use windows::core::*;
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

// ---------- Версии и выпуск ----------
#[derive(Debug, Clone)]
pub struct Release { pub version: String, pub notes: String, pub url: Url, pub size: u64, pub sha: String }

pub fn newer(a: &str, b: &str) -> bool {
    let p = |s: &str| -> Vec<u32> { s.trim().trim_start_matches(['v', 'V']).split(['-', '+']).next().unwrap_or("").split('.').map(|x| x.parse().unwrap_or(0)).collect() };
    let (mut a, mut b) = (p(a), p(b)); let n = a.len().max(b.len()); a.resize(n, 0); b.resize(n, 0); a > b
}
fn release(j: &J) -> Option<Release> {
    let a = j.get("assets").arr().iter().find(|a| a.get("name").str().eq_ignore_ascii_case(ASSET))?;
    let url = Url::parse(a.get("browser_download_url").str())?;
    // Файл берём только из своего репозитория и только по HTTPS
    if url.scheme != "https" || url.host != "github.com" || !url.path.to_ascii_lowercase().starts_with(&format!("/{}/releases/download/", REPO.to_ascii_lowercase())) { return None; }
    let sha = a.get("digest").str().strip_prefix("sha256:")?.to_ascii_lowercase();
    if sha.len() != 64 { return None; }
    Some(Release { version: j.get("tag_name").str().trim_start_matches(['v', 'V']).to_string(), notes: j.get("body").str().to_string(), url, size: a.get("size").num() as u64, sha })
}
/// Только для проверки на локальном сервере: ASKA_MOCK="адрес|размер|sha256". В выпускаемой сборке этого кода нет.
#[cfg(feature = "mock")]
pub fn latest() -> std::result::Result<Release, String> { let v = std::env::var("ASKA_MOCK").map_err(|_| "нет ASKA_MOCK")?; let p: Vec<&str> = v.split('|').collect(); Ok(Release { version: "0.9.0".into(), notes: String::new(), url: Url::parse(p[0]).unwrap(), size: p[1].parse().unwrap(), sha: p[2].into() }) }
/// Последний выпуск. Err — человекочитаемая причина.
#[cfg(not(feature = "mock"))]
pub fn latest() -> std::result::Result<Release, String> {
    let url = Url::parse(&format!("https://api.github.com/repos/{REPO}/releases/latest")).unwrap();
    let mut r = net::open(&Req { url, accept: "application/vnd.github+json", ..Default::default() }).map_err(|e| e.to_string())?;
    match r.status { 200 => {} 404 => return Err("На GitHub пока нет опубликованных выпусков".into()), 403 | 429 => return Err("GitHub временно ограничил число запросов, попробуйте позже".into()), s => return Err(format!("GitHub ответил кодом {s}")) }
    let b = r.read_all(4 << 20).map_err(|e| e.to_string())?;
    let j = J::parse(&String::from_utf8_lossy(&b)).ok_or("Непонятный ответ GitHub")?;
    release(&j).ok_or_else(|| format!("В выпуске нет файла {ASSET} с контрольной суммой"))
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
    fn js(url: &str, dg: &str) -> String { format!(r#"{{"tag_name":"v0.2.0","body":"Привет\n\u041c\ud83d\ude00","assets":[{{"name":"other.zip"}},{{"name":"aska.exe","size":12,"digest":"{dg}","browser_download_url":"{url}"}}]}}"#) }
    #[test] fn json() { let j = J::parse(&js("x", "y")).unwrap(); assert_eq!(j.get("body").str(), "Привет\nМ😀"); assert!(J::parse("[1,2").is_none()); assert!(J::parse(&"[".repeat(9999)).is_none()); assert_eq!(J::parse("[1,-2.5e1]").unwrap().arr()[1].num(), -25.0); }
    #[test] fn versions() { assert!(newer("v0.2.0", "0.1.9")); assert!(newer("0.10", "0.9.9")); assert!(!newer("0.1.0", "0.1")); assert!(!newer("junk", "0.1.0")); }
    #[test] fn only_own_repo() {
        let d = format!("sha256:{}", "a".repeat(64));
        let r = |u: &str, d: &str| release(&J::parse(&js(u, d)).unwrap());
        assert_eq!(r("https://github.com/reidis441/ASKA-Browser/releases/download/v0.2.0/aska.exe", &d).unwrap().version, "0.2.0");
        assert!(r("https://github.com/evil/ASKA-Browser/releases/download/v0.2.0/aska.exe", &d).is_none());
        assert!(r("http://github.com/reidis441/ASKA-Browser/releases/download/v0.2.0/aska.exe", &d).is_none());
        assert!(r("https://github.com.evil.com/reidis441/ASKA-Browser/releases/download/v0.2.0/aska.exe", &d).is_none());
        assert!(r("https://github.com/reidis441/ASKA-Browser/releases/download/v0.2.0/aska.exe", "").is_none());
    }
    #[test] fn sha256() { let mut s = Sha::new(); s.add(b"abc"); assert_eq!(s.hex(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"); }
}
