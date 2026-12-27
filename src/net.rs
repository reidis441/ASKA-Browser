//! HTTP-клиент поверх WinHTTP: TLS, прокси и HTTP/2 берёт ОС, политика безопасности — наша.
use crate::url::Url;
use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use windows::core::*;
use windows::Win32::Networking::WinHttp::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const UA: &str = concat!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) ASKA/", env!("CARGO_PKG_VERSION"));

struct H(*mut c_void);
unsafe impl Send for H {}
unsafe impl Sync for H {}
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

#[derive(Debug, Clone, PartialEq)]
pub enum NetErr { Offline, Dns, Connect, Timeout, Cert(&'static str), Redirects, Insecure(String), Blocked, TooBig, Cancelled, Other(String) }
impl std::fmt::Display for NetErr {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            NetErr::Offline => "Нет подключения к интернету", NetErr::Dns => "Не удалось найти сервер", NetErr::Connect => "Сервер не отвечает", NetErr::Timeout => "Сервер отвечает слишком долго",
            NetErr::Cert(s) => s, NetErr::Redirects => "Сайт зациклил перенаправления", NetErr::Insecure(_) => "Сайт не поддерживает защищённое соединение", NetErr::Blocked => "Запрос заблокирован", NetErr::TooBig => "Ответ слишком большой", NetErr::Cancelled => "Отменено",
            NetErr::Other(s) => return write!(f, "Ошибка сети: {s}"),
        })
    }
}

fn session(dl: bool) -> &'static H {
    static A: OnceLock<H> = OnceLock::new();
    static B: OnceLock<H> = OnceLock::new();
    (if dl { &B } else { &A }).get_or_init(|| unsafe {
        let h = WinHttpOpen(&HSTRING::from(UA), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None, None, 0);
        let set = |o: u32, v: u32| { let _ = WinHttpSetOption(Some(h), o, Some(&v.to_ne_bytes())); };
        // Только TLS 1.2 и 1.3
        let p = WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_2 | WINHTTP_FLAG_SECURE_PROTOCOL_TLS1_3;
        set(WINHTTP_OPTION_SECURE_PROTOCOLS, p);
        let _ = WinHttpSetTimeouts(h, 10_000, 10_000, 20_000, 20_000);
        if dl {
            // Загрузчик: независимые TCP-соединения, поэтому HTTP/1.1, и без распаковки
            set(WINHTTP_OPTION_MAX_CONNS_PER_SERVER, 32);
        } else {
            set(WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, WINHTTP_PROTOCOL_FLAG_HTTP2);
            set(WINHTTP_OPTION_DECOMPRESSION, WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE);
            set(WINHTTP_OPTION_MAX_CONNS_PER_SERVER, 8);
        }
        H(h)
    })
}

#[derive(Clone, Default, Debug)]
pub struct Req { pub url: Url, pub post: Option<(String, Vec<u8>)>, pub referrer: Option<Url>, /// адрес страницы верхнего уровня; None — это сама страница
    pub top: Option<Url>, pub accept: &'static str, pub range: Option<u64>, pub if_range: Option<String>, pub dl: bool, pub allow_http: bool }

pub struct Resp { pub url: Url, pub status: u32, pub headers: Vec<(String, String)>, req: H, _con: H }
impl Resp {
    pub fn header(&self, n: &str) -> Option<&str> { self.headers.iter().find(|h| h.0 == n).map(|h| h.1.as_str()) }
    pub fn read(&mut self, buf: &mut [u8]) -> std::result::Result<usize, NetErr> {
        let mut n = 0u32;
        unsafe { WinHttpReadData(self.req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n).map_err(neterr)?; }
        Ok(n as usize)
    }
    pub fn read_all(&mut self, max: usize) -> std::result::Result<Vec<u8>, NetErr> {
        let mut v = Vec::with_capacity(self.header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0usize).min(max).min(8 << 20));
        let mut buf = vec![0u8; 64 << 10];
        loop { let n = self.read(&mut buf)?; if n == 0 { return Ok(v); } if v.len() + n > max { return Err(NetErr::TooBig); } v.extend_from_slice(&buf[..n]); }
    }
}

fn neterr(e: Error) -> NetErr {
    let c = (e.code().0 as u32) & 0xffff;
    match c {
        12007 => if online() { NetErr::Dns } else { NetErr::Offline }, 12029 | 12030 | 12152 => if online() { NetErr::Connect } else { NetErr::Offline }, 12002 => NetErr::Timeout,
        12175 | 12157 => NetErr::Cert("Не удалось установить защищённое соединение: сертификат сайта не прошёл проверку"), 12037 => NetErr::Cert("Сертификат сайта просрочен"), 12038 => NetErr::Cert("Сертификат выдан другому сайту"), 12045 => NetErr::Cert("Сертификат выдан неизвестным центром"), 12170 => NetErr::Cert("Сертификат сайта отозван"),
        12017 => NetErr::Cancelled, c => NetErr::Other(format!("код {c}")),
    }
}
#[link(name = "wininet")]
extern "system" { fn InternetGetConnectedState(flags: *mut u32, r: u32) -> i32; }
pub fn online() -> bool { let mut f = 0; unsafe { InternetGetConnectedState(&mut f, 0) != 0 } }

fn is_private(h: &str) -> bool {
    let p: Vec<u8> = h.split('.').filter_map(|x| x.parse().ok()).collect();
    h == "localhost" || h.ends_with(".local") || h.starts_with("[f") || h == "[::1]" || (p.len() == 4 && h.split('.').count() == 4 && (matches!(p[0], 10 | 127 | 0) || (p[0] == 192 && p[1] == 168) || (p[0] == 172 && (16..32).contains(&p[1])) || (p[0] == 169 && p[1] == 254)))
}

/// Открывает ответ, самостоятельно проходя перенаправления.
pub fn open(rq: &Req) -> std::result::Result<Resp, NetErr> {
    let mut url = rq.url.clone();
    let mut post = rq.post.clone();
    for _ in 0..20 {
        if !url.is_web() { return Err(NetErr::Blocked); }
        // HTTPS по умолчанию. Обычный HTTP — только с явного разрешения.
        let was_http = url.scheme == "http" && !url.is_loopback();
        if was_http && !rq.allow_http { url.scheme = "https".into(); if url.port == Some(80) { url.port = None; } }
        if let Some(t) = &rq.top { if is_private(&url.host) && !is_private(&t.host) { return Err(NetErr::Blocked); } }
        let r = match once(rq, &url, &post) {
            Err(e) if was_http && !rq.allow_http && !matches!(e, NetErr::Offline | NetErr::Dns | NetErr::Cancelled) => { url.scheme = "http".into(); return Err(NetErr::Insecure(url.to_string())); }
            r => r?,
        };
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) {
            if let Some(n) = r.header("location").and_then(|l| url.join(l)) {
                if r.status == 303 || (post.is_some() && matches!(r.status, 301 | 302)) { post = None; }
                let frag = url.fragment.clone();
                url = n;
                if url.fragment.is_none() { url.fragment = frag; }
                continue;
            }
        }
        return Ok(r);
    }
    Err(NetErr::Redirects)
}

fn once(rq: &Req, u: &Url, post: &Option<(String, Vec<u8>)>) -> std::result::Result<Resp, NetErr> {
    unsafe {
        let s = session(rq.dl);
        let last = || neterr(Error::from_win32());
        let con = H(WinHttpConnect(s.0, &HSTRING::from(u.host.trim_matches(|c| c == '[' || c == ']')), u.port_or_default(), 0));
        if con.0.is_null() { return Err(last()); }
        let fl = if u.scheme == "https" { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = H(WinHttpOpenRequest(con.0, if post.is_some() { w!("POST") } else { w!("GET") }, &HSTRING::from(u.path_query()), None, None, std::ptr::null(), WINHTTP_OPEN_REQUEST_FLAGS(fl.0 | WINHTTP_FLAG_ESCAPE_DISABLE.0)));
        if r.0.is_null() { return Err(last()); }
        // Cookies и перенаправления ведём сами; автоматическая отправка учётных данных Windows запрещена.
        let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&(WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION).to_ne_bytes()));
        let mut h = format!("Accept: {}\r\nAccept-Language: ru-RU,ru;q=0.9,en;q=0.7\r\nSec-GPC: 1\r\n", if rq.accept.is_empty() { "*/*" } else { rq.accept });
        if rq.top.is_none() && !rq.dl { h += "Upgrade-Insecure-Requests: 1\r\n"; }
        if let Some(rf) = &rq.referrer { if rf.is_web() && !(rf.scheme == "https" && u.scheme == "http") { h += &if rf.host == u.host { format!("Referer: {}\r\n", rf.without_fragment()) } else { format!("Referer: {}://{}/\r\n", rf.scheme, rf.host) }; } }
        let cross = rq.referrer.as_ref().map(|r| r.is_web() && r.site() != u.site()).unwrap_or(false);
        let third = rq.top.as_ref().map(|t| t.site() != u.site()).unwrap_or(false);
        // Сторонние cookies не отправляются; межсайтовый POST идёт без cookies (защита от CSRF).
        let use_cookies = !third && !(post.is_some() && cross);
        if use_cookies { let c = cookies(u); if !c.is_empty() { h += &format!("Cookie: {c}\r\n"); } }
        if let Some(p) = rq.range { h += &format!("Range: bytes={p}-\r\n"); if let Some(e) = &rq.if_range { h += &format!("If-Range: {e}\r\n"); } }
        if let Some((t, _)) = post { h += &format!("Content-Type: {t}\r\n"); if let Some(rf) = &rq.referrer { if rf.is_web() { h += &format!("Origin: {}://{}\r\n", rf.scheme, rf.host); } } }
        let hw: Vec<u16> = h.encode_utf16().collect();
        let body = post.as_ref().map(|p| p.1.as_slice()).unwrap_or(&[]);
        WinHttpSendRequest(r.0, Some(&hw), if body.is_empty() { None } else { Some(body.as_ptr() as *const c_void) }, body.len() as u32, body.len() as u32, 0).map_err(neterr)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(neterr)?;
        let mut n = 0u32;
        let _ = WinHttpQueryHeaders(r.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, None, None, &mut n, std::ptr::null_mut());
        let mut b = vec![0u16; n as usize / 2 + 1];
        WinHttpQueryHeaders(r.0, WINHTTP_QUERY_RAW_HEADERS_CRLF, None, Some(b.as_mut_ptr() as *mut c_void), &mut n, std::ptr::null_mut()).map_err(neterr)?;
        // Заголовки приходят байтами, расширенными до u16; восстанавливаем UTF-8
        let raw: Vec<u8> = b[..n as usize / 2].iter().map(|&c| c as u8).collect();
        let raw = String::from_utf8_lossy(&raw);
        let mut it = raw.split("\r\n");
        let status = it.next().and_then(|l| l.split(' ').nth(1)).and_then(|s| s.parse().ok()).unwrap_or(0);
        let headers: Vec<(String, String)> = it.filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string())).collect();
        if use_cookies { for (_, v) in headers.iter().filter(|h| h.0 == "set-cookie") { set_cookie(u, v); } }
        Ok(Resp { url: u.clone(), status, headers, req: r, _con: con })
    }
}

// ---------- Cookies: только в памяти, исчезают при закрытии ----------

struct Cookie { name: String, val: String, domain: String, host_only: bool, path: String, secure: bool, exp: Option<SystemTime> }
fn jar() -> &'static Mutex<Vec<Cookie>> { static J: Mutex<Vec<Cookie>> = Mutex::new(Vec::new()); &J }
pub fn clear_cookies() { jar().lock().unwrap().clear(); }
fn cookies(u: &Url) -> String {
    let now = SystemTime::now();
    let mut j = jar().lock().unwrap();
    j.retain(|c| c.exp.map(|e| e > now).unwrap_or(true));
    let mut v: Vec<&Cookie> = j.iter().filter(|c| (c.domain == u.host || (!c.host_only && u.host.ends_with(&format!(".{}", c.domain)))) && (u.path == c.path || (u.path.starts_with(&c.path) && (c.path.ends_with('/') || u.path.as_bytes().get(c.path.len()) == Some(&b'/')))) && (!c.secure || u.scheme == "https")).collect();
    v.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    v.iter().map(|c| format!("{}={}", c.name, c.val)).collect::<Vec<_>>().join("; ")
}
fn set_cookie(u: &Url, s: &str) {
    let mut p = s.split(';');
    let Some((n, v)) = p.next().and_then(|x| x.split_once('=')) else { return };
    let mut c = Cookie { name: n.trim().into(), val: v.trim().into(), domain: u.host.clone(), host_only: true, path: u.path[..u.path.rfind('/').unwrap_or(0).max(1).min(u.path.len())].into(), secure: false, exp: None };
    let mut maxage = false;
    for a in p {
        let (k, v) = a.split_once('=').unwrap_or((a, ""));
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "domain" => { let d = v.trim_start_matches('.').to_ascii_lowercase(); if d.is_empty() { continue; } let ok = (u.host == d || u.host.ends_with(&format!(".{d}"))) && d.len() >= u.site().len() && d.contains('.'); if !ok { return; } c.domain = d; c.host_only = false; }
            "path" if v.starts_with('/') => c.path = v.into(),
            "secure" => c.secure = true,
            "max-age" => { maxage = true; let s = v.parse::<i64>().unwrap_or(0); c.exp = Some(if s <= 0 { SystemTime::UNIX_EPOCH } else { SystemTime::now() + Duration::from_secs((s as u64).min(400 * 86400)) }); }
            "expires" if !maxage => if let Some(t) = http_date(v) { c.exp = Some(t) },
            _ => {}
        }
    }
    if c.secure && u.scheme != "https" { return; }
    if c.name.starts_with("__Secure-") && !c.secure { return; }
    if c.name.starts_with("__Host-") && (!c.secure || !c.host_only || c.path != "/") { return; }
    let mut j = jar().lock().unwrap();
    j.retain(|x| !(x.name == c.name && x.domain == c.domain && x.path == c.path));
    if c.val.len() < 8192 && c.exp.map(|e| e > SystemTime::now()).unwrap_or(true) { j.push(c); if j.len() > 3000 { j.remove(0); } }
}
fn http_date(s: &str) -> Option<SystemTime> {
    let t: Vec<&str> = s.split([' ', '-', ',']).filter(|x| !x.is_empty()).collect();
    let d: i64 = t.get(1)?.parse().ok()?;
    let m = ["jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec"].iter().position(|m| t[2].to_ascii_lowercase().starts_with(m))? as i64 + 1;
    let mut y: i64 = t.get(3)?.parse().ok()?;
    if y < 100 { y += if y < 70 { 2000 } else { 1900 }; }
    let h: Vec<i64> = t.get(4)?.split(':').filter_map(|x| x.parse().ok()).collect();
    if h.len() < 3 { return None; }
    let (yy, mm) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = yy.div_euclid(400); let yoe = yy - era * 400;
    let days = era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * mm + 2) / 5 + d - 1 - 719468;
    let s = days * 86400 + h[0] * 3600 + h[1] * 60 + h[2];
    if s < 0 { Some(SystemTime::UNIX_EPOCH) } else { SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(s as u64)) }
}

// ---------- Кэш подресурсов в памяти ----------

pub type Body = std::sync::Arc<(Url, Vec<(String, String)>, Vec<u8>)>;
struct Cache { m: HashMap<String, (Body, Instant)>, size: usize }
const CACHE: usize = 32 << 20;
fn cache() -> &'static Mutex<Cache> { static C: OnceLock<Mutex<Cache>> = OnceLock::new(); C.get_or_init(|| Mutex::new(Cache { m: HashMap::new(), size: 0 })) }
pub fn clear_cache() { let mut c = cache().lock().unwrap(); c.m.clear(); c.size = 0; }

/// Подресурс страницы: CSS или картинка.
pub fn sub(rq: &Req, max: usize) -> std::result::Result<Body, NetErr> {
    // Ключ включает сайт верхнего уровня: иначе по кэшу можно узнать, где вы были.
    let key = format!("{} {}", rq.top.as_ref().map(|t| t.site()).unwrap_or_default(), rq.url.without_fragment());
    if let Some((b, t)) = cache().lock().unwrap().m.get_mut(&key) { *t = Instant::now(); return Ok(b.clone()); }
    let mut r = open(rq)?;
    if r.status >= 400 { return Err(NetErr::Other(format!("HTTP {}", r.status))); }
    let b = r.read_all(max)?;
    let nostore = r.header("cache-control").map(|c| c.contains("no-store")).unwrap_or(false);
    let v: Body = std::sync::Arc::new((r.url.clone(), std::mem::take(&mut r.headers), b));
    if !nostore && v.2.len() < CACHE / 8 {
        let mut c = cache().lock().unwrap();
        c.size += v.2.len();
        c.m.insert(key, (v.clone(), Instant::now()));
        while c.size > CACHE { let k = match c.m.iter().min_by_key(|x| x.1 .1) { Some(k) => k.0.clone(), None => break }; if let Some(x) = c.m.remove(&k) { c.size = c.size.saturating_sub(x.0 .2.len()); } }
    }
    Ok(v)
}

// ---------- Пул потоков ----------

type Job = Box<dyn FnOnce() + Send>;
pub fn spawn(f: impl FnOnce() + Send + 'static) {
    use std::sync::mpsc::*;
    static P: OnceLock<Mutex<Sender<Job>>> = OnceLock::new();
    let tx = P.get_or_init(|| {
        let (tx, rx) = channel::<Job>();
        let rx = std::sync::Arc::new(Mutex::new(rx));
        for _ in 0..10 { let rx = rx.clone(); let _ = std::thread::Builder::new().name("net".into()).stack_size(512 << 10).spawn(move || loop { let j = { rx.lock().unwrap().recv() }; match j { Ok(j) => { let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(j)); } Err(_) => return } }); }
        Mutex::new(tx)
    });
    let _ = tx.lock().unwrap().send(Box::new(f));
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn cookie_rules() {
        let u = Url::parse("https://a.shop.com/x/y").unwrap();
        set_cookie(&u, "s=1; Path=/; Secure"); set_cookie(&u, "t=2; Domain=shop.com; Path=/"); set_cookie(&u, "evil=1; Domain=com"); set_cookie(&u, "o=1; Domain=other.com"); set_cookie(&u, "__Host-z=1; Domain=shop.com; Path=/; Secure");
        assert_eq!(cookies(&u), "s=1; t=2");
        assert_eq!(cookies(&Url::parse("https://b.shop.com/").unwrap()), "t=2");
        assert_eq!(cookies(&Url::parse("https://shop.com.evil.net/").unwrap()), "");
        set_cookie(&u, "t=; Domain=shop.com; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(cookies(&u), "s=1");
    }
    #[test] fn dates() { assert_eq!(http_date("Wed, 21 Oct 2015 07:28:00 GMT").unwrap().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs(), 1445412480); }
}
