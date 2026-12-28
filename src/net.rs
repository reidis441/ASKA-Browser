//! HTTP-клиент поверх WinHTTP: TLS, прокси и HTTP/2 берёт ОС, политика безопасности — наша.
use crate::{cache::{self, Kept}, url::Url};
use std::collections::VecDeque;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};
use windows::core::*;
use windows::Win32::Networking::WinHttp::*;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const UA: &str = concat!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) ASKA/", env!("CARGO_PKG_VERSION"));

struct H(*mut c_void);
unsafe impl Send for H {}
unsafe impl Sync for H {}
impl Drop for H { fn drop(&mut self) { if !self.0.is_null() { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }

#[derive(Debug, Clone, PartialEq)]
pub enum NetErr { Offline, Dns, Connect, Timeout, Cert(&'static str), Redirects, Insecure(String), Blocked, TooBig, Cancelled, Other(String), /// страница для <iframe> принадлежит другому сайту: главный процесс придержал её под этим номером
    Foreign(u32) }
impl NetErr { /// до сервера не достучаться: повод спросить Service Worker. Ошибка сертификата сюда не входит
    pub fn lost(&self) -> bool { matches!(self, NetErr::Offline | NetErr::Dns | NetErr::Connect | NetErr::Timeout) } }
impl std::fmt::Display for NetErr {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            NetErr::Foreign(_) => "Страница открывается отдельно", NetErr::Offline => "Нет подключения к интернету", NetErr::Dns => "Не удалось найти сервер", NetErr::Connect => "Сервер не отвечает", NetErr::Timeout => "Сервер отвечает слишком долго",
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
    pub top: Option<Url>, /// чужая страница, внутри которой открыта эта (iframe)
    pub outer: Option<Url>, pub accept: &'static str, pub range: Option<u64>, /// последний нужный байт
    pub until: Option<u64>, pub if_range: Option<String>, pub dl: bool, pub allow_http: bool, /// запрос скрипта: свой метод и заголовки
    pub x: Option<Box<Own>>, /// файл уже есть в кэше: прислать, только если изменился
    pub ask: Option<(&'static str, String)> }
#[derive(Clone, Default, Debug)]
pub struct Own { pub method: String, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub origin: Option<String>, pub cookies: bool, /// переход на WebSocket
    pub ws: bool }

pub struct Resp { pub url: Url, pub status: u32, pub headers: Vec<(String, String)>, req: H, _con: H }
impl Resp {
    pub fn header(&self, n: &str) -> Option<&str> { self.headers.iter().find(|h| h.0 == n).map(|h| h.1.as_str()) }
    /// Ответ 101: дальше по соединению идёт WebSocket
    pub fn upgrade(self) -> *mut c_void { unsafe { WinHttpWebSocketCompleteUpgrade(self.req.0, 0) } }
    pub fn read(&mut self, buf: &mut [u8]) -> std::result::Result<usize, NetErr> {
        let mut n = 0u32;
        unsafe { WinHttpReadData(self.req.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n).map_err(neterr)?; }
        Ok(n as usize)
    }
    pub fn read_all(&mut self, max: usize) -> std::result::Result<Vec<u8>, NetErr> {
        let mut v = Vec::with_capacity(self.header("content-length").and_then(|l| l.parse().ok()).unwrap_or(0usize).min(max).min(8 << 20));
        let mut buf = vec![0u8; 64 << 10];
        let t = tick(); loop { let n = self.read(&mut buf)?; if n == 0 { if tick() - t > 40 && crate::perf("").is_some() { println!("ТЕЛО {} мс {} {} {}", tick() - t, tick(), v.len(), self.url.path.chars().rev().take(30).collect::<String>().chars().rev().collect::<String>()); } return Ok(v); } if v.len() + n > max { return Err(NetErr::TooBig); } v.extend_from_slice(&buf[..n]); }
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

pub fn is_private(h: &str) -> bool {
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
        let allow = rq.allow_http || same_http(rq, &url);
        if was_http && !allow { url.scheme = "https".into(); if url.port == Some(80) { url.port = None; } }
        if let Some(t) = &rq.top { if is_private(&url.host) && !is_private(&t.host) { return Err(NetErr::Blocked); } }
        let r = match once(rq, &url, &post) {
            Err(e) if was_http && !allow && !matches!(e, NetErr::Offline | NetErr::Dns | NetErr::Cancelled) => { url.scheme = "http".into(); return Err(NetErr::Insecure(url.to_string())); }
            r => r?,
        };
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) && !rq.x.as_ref().is_some_and(|x| x.ws) {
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

/// Страница, открытая по HTTP с согласия пользователя, берёт свои файлы так же
fn same_http(rq: &Req, u: &Url) -> bool { rq.top.as_ref().is_some_and(|t| t.scheme == "http" && t.host == u.host) }

/// Время с запуска, мс — для разбора загрузки (ASKA_PERF)
pub fn tick() -> u128 { static T: OnceLock<Instant> = OnceLock::new(); T.get_or_init(Instant::now).elapsed().as_millis() }
fn once(rq: &Req, u: &Url, post: &Option<(String, Vec<u8>)>) -> std::result::Result<Resp, NetErr> {
    let t = tick(); let r = ask(rq, u, post);
    if crate::perf("").is_some() { println!("СЕТЬ {t} {} {} {}{}", tick(), r.as_ref().map_or(0, |r| r.status), u.host, u.path_query().chars().take(70).collect::<String>()); } r
}
fn ask(rq: &Req, u: &Url, post: &Option<(String, Vec<u8>)>) -> std::result::Result<Resp, NetErr> {
    unsafe {
        let s = session(rq.dl);
        let last = || neterr(Error::from_win32());
        let con = H(WinHttpConnect(s.0, &HSTRING::from(u.host.trim_matches(|c| c == '[' || c == ']')), u.port_or_default(), 0));
        if con.0.is_null() { return Err(last()); }
        let fl = if u.scheme == "https" { WINHTTP_FLAG_SECURE } else { WINHTTP_OPEN_REQUEST_FLAGS(0) };
        let r = H(WinHttpOpenRequest(con.0, &HSTRING::from(match &rq.x { Some(x) => x.method.as_str(), None if post.is_some() => "POST", None => "GET" }), &HSTRING::from(u.path_query()), None, None, std::ptr::null(), WINHTTP_OPEN_REQUEST_FLAGS(fl.0 | WINHTTP_FLAG_ESCAPE_DISABLE.0)));
        if r.0.is_null() { return Err(last()); }
        // Cookies и перенаправления ведём сами; автоматическая отправка учётных данных Windows запрещена.
        let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_DISABLE_FEATURE, Some(&(WINHTTP_DISABLE_COOKIES | WINHTTP_DISABLE_REDIRECTS | WINHTTP_DISABLE_AUTHENTICATION).to_ne_bytes()));
        // WebSocket живёт на HTTP/1.1; ждать сообщения можно сколько угодно
        if rq.x.as_ref().is_some_and(|x| x.ws) { let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, Some(&0u32.to_ne_bytes())); WinHttpSetOption(Some(r.0), WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, None).map_err(neterr)?; }
        let mut h = format!("Accept: {}\r\nAccept-Language: ru-RU,ru;q=0.9,en;q=0.7\r\nSec-GPC: 1\r\n", if rq.accept.is_empty() { "*/*" } else { rq.accept });
        if rq.top.is_none() && !rq.dl { h += "Upgrade-Insecure-Requests: 1\r\n"; }
        if let Some(rf) = &rq.referrer { if rf.is_web() && !(rf.scheme == "https" && u.scheme == "http") { h += &if rf.host == u.host { format!("Referer: {}\r\n", rf.without_fragment()) } else { format!("Referer: {}://{}/\r\n", rf.scheme, rf.host) }; } }
        let cross = rq.referrer.as_ref().map(|r| r.is_web() && r.site() != u.site()).unwrap_or(false);
        let third = [&rq.top, &rq.outer].into_iter().flatten().any(|t| t.site() != u.site());
        // Сторонние cookies не отправляются; межсайтовый POST идёт без cookies (защита от CSRF).
        let use_cookies = !third && !(post.is_some() && cross) && rq.x.as_ref().map(|x| x.cookies).unwrap_or(true);
        if use_cookies { let c = cookies(u); if !c.is_empty() { h += &format!("Cookie: {c}\r\n"); } }
        if let Some((k, v)) = rq.ask.as_ref().filter(|a| !a.1.contains(['\r', '\n'])) { h += &format!("{k}: {v}\r\n"); }
        if let Some(p) = rq.range { h += &format!("Range: bytes={p}-{}\r\n", rq.until.map(|u| u.to_string()).unwrap_or_default()); if let Some(e) = &rq.if_range { h += &format!("If-Range: {e}\r\n"); } }
        if let Some((t, _)) = post { h += &format!("Content-Type: {t}\r\n"); if let Some(rf) = &rq.referrer { if rf.is_web() { h += &format!("Origin: {}://{}\r\n", rf.scheme, rf.host); } } }
        if let Some(x) = &rq.x { if let Some(o) = &x.origin { h += &format!("Origin: {o}\r\n"); } for (k, v) in &x.headers { if k == "accept" { let i = h.find("\r\n").unwrap(); h.replace_range(..i, &format!("Accept: {v}")); } else { h += &format!("{k}: {v}\r\n"); } } let _ = WinHttpSetTimeouts(r.0, 10_000, 10_000, 30_000, 60_000); }
        let hw: Vec<u16> = h.encode_utf16().collect();
        let body = rq.x.as_ref().map(|x| x.body.as_slice()).or(post.as_ref().map(|p| p.1.as_slice())).unwrap_or(&[]);
        WinHttpSendRequest(r.0, Some(&hw), if body.is_empty() { None } else { Some(body.as_ptr() as *const c_void) }, body.len() as u32, body.len() as u32, 0).map_err(neterr)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut()).map_err(neterr)?;
        if rq.x.as_ref().is_some_and(|x| x.ws) { let _ = WinHttpSetOption(Some(r.0), WINHTTP_OPTION_RECEIVE_TIMEOUT, Some(&u32::MAX.to_ne_bytes())); }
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

// ---------- Cookies: сеансовые живут до закрытия браузера, остальные хранятся зашифрованными ----------

struct Cookie { name: String, val: String, domain: String, host_only: bool, path: String, secure: bool, http: bool, exp: Option<SystemTime> }
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
static FRESH: AtomicBool = AtomicBool::new(false);
fn jar() -> &'static Mutex<Vec<Cookie>> { static J: Mutex<Vec<Cookie>> = Mutex::new(Vec::new()); &J }
pub fn clear_cookies() { jar().lock().unwrap().clear(); FRESH.store(true, Relaxed); }
/// Стирает cookies сайта вместе с поддоменами
pub fn clear_site(site: &str) { jar().lock().unwrap().retain(|c| crate::url::site_of(&c.domain) != site); FRESH.store(true, Relaxed); }
const JAR: &str = "cookies.dat";
/// Сохранить, если что-то изменилось; on = false — не хранить и стереть прежнее
pub fn save_cookies(on: bool) {
    if !on { FRESH.store(true, Relaxed); let _ = std::fs::remove_file(crate::store::dir().join(JAR)); return; } if !FRESH.swap(false, Relaxed) { return; }
    let s = dump(&jar().lock().unwrap()); if !crate::store::keep(JAR, &s) { FRESH.store(true, Relaxed); }
}
pub fn load_cookies() { *jar().lock().unwrap() = undump(&crate::store::secret(JAR)); }
fn dump(j: &[Cookie]) -> String {
    use crate::pass::esc; j.iter().filter_map(|c| { let e = c.exp?.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs(); Some(format!("{}\t{}\t{}\t{}\t{}{}{}\t{e}\n", esc(&c.name), esc(&c.val), esc(&c.domain), esc(&c.path), c.host_only as u8, c.secure as u8, c.http as u8)) }).collect()
}
fn undump(s: &str) -> Vec<Cookie> {
    let now = SystemTime::now(); s.lines().filter_map(|l| {
        let p: Vec<String> = l.split('\t').map(crate::url::percent_decode).collect(); if p.len() != 6 || p.iter().any(|x| x.contains(['\r', '\n', '\0'])) { return None; }
        let f = p[4].clone().into_bytes(); let (3, Ok(e)) = (f.len(), p[5].parse::<u64>()) else { return None }; let exp = SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(e)).filter(|e| *e > now)?;
        let mut p = p.into_iter(); Some(Cookie { name: p.next()?, val: p.next()?, domain: p.next()?, path: p.next()?, host_only: f[0] == b'1', secure: f[1] == b'1', http: f[2] == b'1', exp: Some(exp) })
    }).take(3000).collect()
}
fn cookies(u: &Url) -> String { cookie_list(u, false) }
/// document.cookie не видит cookies с пометкой HttpOnly
pub fn doc_cookies(u: &Url) -> String { if let Some(g) = crate::guest::get() { return g.cookies(u); } if u.is_web() { cookie_list(u, true) } else { String::new() } }
pub fn set_doc_cookie(u: &Url, s: &str) { if let Some(g) = crate::guest::get() { return g.set_cookie(u, s); } if u.is_web() && s.len() < 8192 && !s.contains(['\r', '\n', '\0']) { put_cookie(u, s, true); } }
fn cookie_list(u: &Url, doc: bool) -> String {
    let now = SystemTime::now();
    let mut j = jar().lock().unwrap();
    j.retain(|c| c.exp.map(|e| e > now).unwrap_or(true));
    let mut v: Vec<&Cookie> = j.iter().filter(|c| !(doc && c.http) && (c.domain == u.host || (!c.host_only && u.host.ends_with(&format!(".{}", c.domain)))) && (u.path == c.path || (u.path.starts_with(&c.path) && (c.path.ends_with('/') || u.path.as_bytes().get(c.path.len()) == Some(&b'/')))) && (!c.secure || u.scheme == "https")).collect();
    v.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
    v.iter().map(|c| format!("{}={}", c.name, c.val)).collect::<Vec<_>>().join("; ")
}
fn set_cookie(u: &Url, s: &str) { put_cookie(u, s, false) }
fn put_cookie(u: &Url, s: &str, doc: bool) {
    let mut p = s.split(';');
    let Some((n, v)) = p.next().and_then(|x| x.split_once('=')) else { return };
    let mut c = Cookie { name: n.trim().into(), val: v.trim().into(), domain: u.host.clone(), host_only: true, path: u.path[..u.path.rfind('/').unwrap_or(0).max(1).min(u.path.len())].into(), secure: false, http: false, exp: None };
    let mut maxage = false;
    for a in p {
        let (k, v) = a.split_once('=').unwrap_or((a, ""));
        let v = v.trim();
        match k.trim().to_ascii_lowercase().as_str() {
            "domain" => { let d = v.trim_start_matches('.').to_ascii_lowercase(); if d.is_empty() { continue; } let ok = (u.host == d || u.host.ends_with(&format!(".{d}"))) && d.len() >= u.site().len() && d.contains('.'); if !ok { return; } c.domain = d; c.host_only = false; }
            "path" if v.starts_with('/') => c.path = v.into(),
            "secure" => c.secure = true, "httponly" => { if doc { return; } c.http = true; }
            "max-age" => { maxage = true; let s = v.parse::<i64>().unwrap_or(0); c.exp = Some(if s <= 0 { SystemTime::UNIX_EPOCH } else { SystemTime::now() + Duration::from_secs((s as u64).min(400 * 86400)) }); }
            "expires" if !maxage => if let Some(t) = http_date(v) { c.exp = Some(t) },
            _ => {}
        }
    }
    if c.secure && u.scheme != "https" { return; }
    if c.name.starts_with("__Secure-") && !c.secure { return; }
    if c.name.starts_with("__Host-") && (!c.secure || !c.host_only || c.path != "/") { return; }
    let mut j = jar().lock().unwrap(); if c.exp.is_some() { FRESH.store(true, Relaxed); }
    let old = |x: &Cookie| x.name == c.name && x.domain == c.domain && x.path == c.path; if doc && j.iter().any(|x| x.http && old(x)) { return; }
    j.retain(|x| !(x.name == c.name && x.domain == c.domain && x.path == c.path));
    if c.val.len() < 8192 && c.exp.map(|e| e > SystemTime::now()).unwrap_or(true) { j.push(c); if j.len() > 3000 { j.remove(0); } }
}
pub fn http_date(s: &str) -> Option<SystemTime> {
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

// ---------- Файлы страниц ----------

pub type Body = std::sync::Arc<(Url, Vec<(String, String)>, Vec<u8>)>;

/// Подресурс страницы: CSS или картинка.
/// Кусок видео или звука. Сервер без Range отдаёт файл целиком — до 64 МБ
/// cors — страница хочет читать содержимое (crossorigin): чужой сервер должен разрешить, cookies ему не шлют
pub fn part(rq: &Req, from: u64, len: u32, cors: bool) -> std::result::Result<crate::player::Piece, NetErr> {
    if let Some(g) = crate::guest::get() { return g.part(rq, from, len, cors); } let len = len.clamp(1, 4 << 20); let mut q = rq.clone(); q.range = Some(from); q.until = Some(from.saturating_add(len as u64 - 1)); let home = rq.top.as_ref().map(origin).unwrap_or_default(); let far = cors && origin(&rq.url) != home; if far { q.x = Some(Box::new(Own { method: "GET".into(), headers: vec![], body: vec![], origin: Some(home.clone()), cookies: false, ws: false })); }
    let mut r = open(&q)?; let away = origin(&r.url) != origin(&rq.url); if cors && (far || away) && !granted(&r.headers, &home, false) { return Err(NetErr::Other("HTTP 403".into())); } let away = away && !cors;
    let of = r.header("content-range").and_then(|h| { let (a, t) = h.trim().strip_prefix("bytes")?.trim().split_once('/')?; Some((a.split('-').next().and_then(|a| a.trim().parse::<u64>().ok()), t.trim().parse::<u64>().ok())) });
    Ok(match r.status { 206 => { let (a, total) = of.unwrap_or((None, None)); if a.is_some_and(|a| a != from) { return Err(NetErr::Other("не тот кусок".into())); } crate::player::Piece { from, total, data: r.read_all(len as usize)?, whole: false, away } }
        416 => crate::player::Piece { from, total: Some(of.and_then(|o| o.1).unwrap_or(from)), data: vec![], whole: false, away }, s if s >= 400 => return Err(NetErr::Other(format!("HTTP {s}"))), _ => crate::player::Piece { from: 0, total: None, data: r.read_all(64 << 20)?, whole: true, away } })
}
pub fn sub(rq: &Req, max: usize) -> std::result::Result<Body, NetErr> {
    if let Some(g) = crate::guest::get() { return g.sub(rq, max); }
    let key = key(rq, ""); let hit = cache::get(&key); if let Some(k) = hit.as_ref().filter(|k| k.fresh()) { return Ok(k.body.clone()); }
    let mut r = open(&Req { ask: hit.as_ref().and_then(|k| cache::ask(&k.body.1)), ..rq.clone() })?;
    if let (304, Some(k)) = (r.status, &hit) { return Ok(cache::renew(key, k, &r.headers).body); }
    if r.status >= 400 { return Err(NetErr::Other(format!("HTTP {}", r.status))); }
    let b = r.read_all(max)?; let life = if r.status == 200 { cache::life(&r.headers) } else { None };
    let v: Body = std::sync::Arc::new((r.url.clone(), std::mem::take(&mut r.headers), b));
    if let Some(life) = life { cache::put(key, Kept { body: v.clone(), at: crate::store::now(), life }); }
    Ok(v)
}
/// Имя файла в кэше: сайт вкладки, сайт страницы, условия запроса, адрес
fn key(rq: &Req, how: &str) -> String { let s = |u: &Option<Url>| u.as_ref().map(|t| t.site()).unwrap_or_default(); format!("{} {} {how} {}", if rq.outer.is_some() { s(&rq.outer) } else { s(&rq.top) }, s(&rq.top), rq.url.without_fragment()) }

// ---------- Запросы скриптов ----------

pub struct Fetch { pub url: Url, pub method: String, pub headers: Vec<(String, String)>, pub body: Option<Vec<u8>>, /// 0 — cors, 1 — no-cors, 2 — same-origin
    pub mode: u8, /// 0 — только свой источник, 1 — всегда, 2 — никогда
    pub creds: u8, /// 0 — следовать, 1 — ошибка, 2 — вернуть как есть
    pub redirect: u8, pub page: Url, pub outer: Option<Url> }
pub struct Fetched { pub status: u32, pub url: Url, pub headers: Vec<(String, String)>, pub body: Vec<u8>, pub opaque: bool }
fn origin(u: &Url) -> String { format!("{}://{}{}", u.scheme, u.host, u.port.map(|p| format!(":{p}")).unwrap_or_default()) }
fn token(s: &str) -> bool { !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b)) }
/// Заголовки, которые страница не вправе задавать сама
fn forbidden(k: &str) -> bool { k.starts_with("sec-") || k.starts_with("proxy-") || k.starts_with("access-control-") || matches!(k, "accept-charset" | "accept-encoding" | "connection" | "content-length" | "cookie" | "cookie2" | "date" | "dnt" | "expect" | "host" | "keep-alive" | "origin" | "referer" | "set-cookie" | "te" | "trailer" | "transfer-encoding" | "upgrade" | "user-agent" | "via" | "range") }
fn simple(k: &str, v: &str) -> bool { v.len() <= 128 && match k { "accept" => !v.contains(['"', '(', ')', ':', '<', '>', '?', '@', '[', ']', '{', '}']), "accept-language" | "content-language" => true, "content-type" => matches!(v.split(';').next().unwrap_or("").trim().to_ascii_lowercase().as_str(), "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"), _ => false } }
fn granted(h: &[(String, String)], o: &str, creds: bool) -> bool { let get = |n: &str| h.iter().find(|x| x.0 == n).map(|x| x.1.trim()); let a = get("access-control-allow-origin"); (a == Some(o) && (!creds || get("access-control-allow-credentials") == Some("true"))) || (!creds && a == Some("*")) }
/// fetch() и XMLHttpRequest: правила CORS проверяются на каждом шаге, включая перенаправления.
pub fn fetch(f: &Fetch, max: usize) -> std::result::Result<Fetched, NetErr> {
    if let Some(g) = crate::guest::get() { return g.fetch(f, max); }
    let mut method = f.method.clone(); if !token(&method) || matches!(method.as_str(), "CONNECT" | "TRACE" | "TRACK") { return Err(NetErr::Blocked); }
    let home = origin(&f.page); let mut from = home.clone(); let mut url = f.url.clone(); let mut body = f.body.clone().unwrap_or_default(); let mut far = false;
    let mut head: Vec<(String, String)> = f.headers.iter().filter(|(k, v)| token(k) && !forbidden(k) && !v.contains(['\r', '\n', '\0'])).cloned().collect();
    if f.mode == 1 { if !matches!(method.as_str(), "GET" | "HEAD" | "POST") { return Err(NetErr::Blocked); } head.retain(|(k, v)| simple(k, v)); }
    for _ in 0..20 {
        if !url.is_web() { return Err(NetErr::Blocked); }
        if url.scheme == "http" && !url.is_loopback() && !(f.page.scheme == "http" && f.page.host == url.host) { url.scheme = "https".into(); if url.port == Some(80) { url.port = None; } }
        if is_private(&url.host) && !is_private(&f.page.host) { return Err(NetErr::Blocked); }
        let cross = far || origin(&url) != home; if cross && f.mode == 2 { return Err(NetErr::Blocked); }
        far |= cross; let cors = cross && f.mode == 0; let creds = f.creds == 1 || f.creds == 0 && !cross;
        let mut rq = Req { url: url.clone(), referrer: Some(f.page.clone()), top: Some(f.page.clone()), outer: f.outer.clone(), ..Default::default() };
        if cors { preflight(&rq, &method, &head, &from, creds)?; }
        rq.x = Some(Box::new(Own { method: method.clone(), headers: head.clone(), body: body.clone(), origin: (cors || !matches!(method.as_str(), "GET" | "HEAD")).then(|| from.clone()), cookies: creds, ws: false }));
        // Шрифты и картинки, которые сам браузер берёт для страницы, живут в кэше
        let key = (method == "GET" && body.is_empty() && f.mode == 0 && head.len() == 1 && head[0].0 == "accept" && (head[0].1.starts_with("image/") || head[0].1.starts_with("font/"))).then(|| key(&rq, &format!("cors:{creds}:{from}")));
        let hit = key.as_deref().and_then(cache::get); let good = |k: &Kept| !cors || granted(&k.body.1, &from, creds); let ready = |k: Kept| Fetched { status: 200, url: url.clone(), headers: k.body.1.iter().filter(|x| x.0 == "content-type").cloned().collect(), body: k.body.2.clone(), opaque: false };
        if let Some(k) = hit.as_ref().filter(|k| k.fresh() && good(k)) { return Ok(ready(k.clone())); }
        rq.ask = hit.as_ref().and_then(|k| cache::ask(&k.body.1)); let mut r = once(&rq, &url, &None)?;
        if let (304, Some(k), Some(key)) = (r.status, &hit, &key) { let k = cache::renew(key.clone(), k, &r.headers); return if good(&k) { Ok(ready(k)) } else { Err(NetErr::Blocked) }; }
        if cors && !granted(&r.headers, &from, creds) { return Err(NetErr::Blocked); }
        if matches!(r.status, 301 | 302 | 303 | 307 | 308) { if let Some(n) = r.header("location").and_then(|l| url.join(l)) {
            match f.redirect { 1 => return Err(NetErr::Blocked), 2 => return Ok(Fetched { status: 0, url: f.url.clone(), headers: vec![], body: vec![], opaque: true }), _ => {} }
            if (r.status == 303 && !matches!(method.as_str(), "GET" | "HEAD")) || (matches!(r.status, 301 | 302) && method == "POST") { method = "GET".into(); body.clear(); head.retain(|h| !h.0.starts_with("content-")); }
            if origin(&n) != origin(&url) { head.retain(|h| h.0 != "authorization"); if cross { from = "null".into(); } } url = n; continue;
        } }
        if cross && f.mode == 1 { return Ok(Fetched { status: 0, url, headers: vec![], body: vec![], opaque: true }); }
        let b = r.read_all(max)?; let mut h = std::mem::take(&mut r.headers); if let (200, Some(key), Some(life)) = (r.status, key, cache::life(&h)) { cache::put(key, Kept { body: std::sync::Arc::new((url.clone(), h.clone(), b.clone())), at: crate::store::now(), life }); } let expose: Vec<String> = h.iter().filter(|x| x.0 == "access-control-expose-headers").flat_map(|x| x.1.split(',').map(|s| s.trim().to_ascii_lowercase()).collect::<Vec<_>>()).collect(); let star = !creds && expose.iter().any(|x| x == "*");
        h.retain(|(k, _)| k != "set-cookie" && k != "set-cookie2" && (!cors || star || matches!(k.as_str(), "cache-control" | "content-language" | "content-length" | "content-type" | "expires" | "last-modified" | "pragma") || expose.contains(k)));
        return Ok(Fetched { status: r.status, url, headers: h, body: b, opaque: false });
    }
    Err(NetErr::Redirects)
}
/// Предварительный запрос: разрешает ли чужой сервер такой метод и заголовки
fn preflight(rq: &Req, method: &str, head: &[(String, String)], from: &str, creds: bool) -> std::result::Result<(), NetErr> {
    let mut names: Vec<&str> = head.iter().filter(|(k, v)| !simple(k, v)).map(|x| x.0.as_str()).collect(); names.sort(); names.dedup(); if matches!(method, "GET" | "HEAD" | "POST") && names.is_empty() { return Ok(()); }
    static OKS: Mutex<Vec<(String, Instant)>> = Mutex::new(vec![]); let key = format!("{} {} {} {method} {} {from} {creds}", rq.outer.as_ref().map(|t| t.site()).unwrap_or_default(), rq.top.as_ref().map(|t| t.site()).unwrap_or_default(), rq.url.without_fragment(), names.join(",")); { let mut o = OKS.lock().unwrap(); o.retain(|x| x.1 > Instant::now()); if o.iter().any(|x| x.0 == key) { return Ok(()); } }
    let mut q = rq.clone(); let mut h = vec![("access-control-request-method".to_string(), method.to_string())]; if !names.is_empty() { h.push(("access-control-request-headers".into(), names.join(","))); } q.x = Some(Box::new(Own { ws: false, method: "OPTIONS".into(), headers: h, body: vec![], origin: Some(from.into()), cookies: false }));
    let r = once(&q, &q.url, &None)?; if !(200..300).contains(&r.status) || !granted(&r.headers, from, creds) { return Err(NetErr::Blocked); }
    let list = |n: &str| -> Vec<String> { r.headers.iter().filter(|x| x.0 == n).flat_map(|x| x.1.split(',').map(|s| s.trim().to_string()).collect::<Vec<_>>()).collect() }; let (ms, hs) = (list("access-control-allow-methods"), list("access-control-allow-headers"));
    if !(matches!(method, "GET" | "HEAD" | "POST") || ms.iter().any(|m| m == method || m == "*" && !creds)) { return Err(NetErr::Blocked); } if !names.iter().all(|n| hs.iter().any(|h| h.eq_ignore_ascii_case(n) || h == "*" && !creds && *n != "authorization")) { return Err(NetErr::Blocked); }
    let age = r.header("access-control-max-age").and_then(|a| a.parse::<u64>().ok()).unwrap_or(5).min(600); let mut o = OKS.lock().unwrap(); if o.len() > 500 { o.clear(); } o.push((key, Instant::now() + Duration::from_secs(age))); Ok(())
}

// ---------- Пул потоков ----------

type Job = Box<dyn FnOnce() + Send>;
/// Потоков столько, сколько запросов ждут ответа: они почти всё время спят. Будится ровно столько, сколько есть дел, а лишние сверх SPARE исчезают через 2 секунды:
/// общий звонок сбрасывал им всем срок, и набранные за одну загрузку потоки не уходили никогда
const MOST: usize = 96;
const SPARE: usize = 6;
/// Картинок сразу: пока едут скрипты и стили — немного, чтобы не отнимать у них канал
const FEW: usize = 6;
const MANY: usize = 40;
#[derive(Default)]
struct Pool { q: VecDeque<(bool, Job)>, low: VecDeque<Job>, idle: usize, total: usize, hot: usize, pics: usize }
impl Pool {
    fn room(&self) -> usize { (if self.hot > 0 { FEW } else { MANY }).saturating_sub(self.pics).min(self.low.len()) }
    fn grow(&mut self) { let want = self.q.len() + self.room(); let mut n = want.saturating_sub(self.idle).min(MOST - self.total); while n > 0 { n -= 1; if std::thread::Builder::new().name("net".into()).stack_size(512 << 10).spawn(work).is_err() { break; } self.total += 1; } for _ in 0..want.min(self.idle) { BELL.notify_one(); } }
}
static POOL: OnceLock<Mutex<Pool>> = OnceLock::new();
static BELL: std::sync::Condvar = std::sync::Condvar::new();
fn pool() -> std::sync::MutexGuard<'static, Pool> { POOL.get_or_init(Default::default).lock().unwrap() }
fn work() {
    let mut p = pool(); loop {
        let (kind, j) = if let Some((hot, j)) = p.q.pop_front() { (hot as u8, j) } else if p.room() > 0 { p.pics += 1; (2, p.low.pop_front().unwrap()) } else {
            p.idle += 1; let (g, t) = { let s = if p.idle > SPARE { 2 } else { 20 }; BELL.wait_timeout(p, Duration::from_secs(s)).unwrap() }; p = g; p.idle -= 1; if t.timed_out() && p.q.is_empty() && p.room() == 0 && p.total > 4 { p.total -= 1; return; } continue; };
        drop(p); let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(j)); p = pool();
        match kind { 1 => { p.hot -= 1; if p.hot == 0 { p.grow(); } } 2 => p.pics -= 1, _ => {} }
    }
}
/// Работа в стороне: запрос к серверу, разбор картинки
pub fn spawn(f: impl FnOnce() + Send + 'static) { let mut p = pool(); p.q.push_back((false, Box::new(f))); p.grow(); }
/// Скрипты и стили: без них страницу не показать
pub fn urgent(f: impl FnOnce() + Send + 'static) { let mut p = pool(); p.hot += 1; p.q.push_back((true, Box::new(f))); p.grow(); }
/// Картинки: уступают дорогу остальному
pub fn lazy(f: impl FnOnce() + Send + 'static) { let mut p = pool(); p.low.push_back(Box::new(f)); p.grow(); }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn queue_keeps_order_of_need() {
        use std::sync::{atomic::AtomicUsize, mpsc::channel, Arc}; let (go, wait) = channel::<()>(); let (tx, rx) = channel(); let up = Arc::new(AtomicUsize::new(0)); let open = Arc::new(AtomicBool::new(false));
        let hold = |o: &Arc<AtomicBool>| { let o = o.clone(); move || while !o.load(Relaxed) { std::thread::sleep(Duration::from_millis(5)); } }; let soon = |f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() { assert!(t.elapsed() < Duration::from_secs(20)); std::thread::sleep(Duration::from_millis(5)); } };
        urgent(move || { let _ = wait.recv(); }); for _ in 0..30 { let (u, h) = (up.clone(), hold(&open)); lazy(move || { u.fetch_add(1, Relaxed); h(); u.fetch_add(100, Relaxed); }); }
        std::thread::sleep(Duration::from_millis(100)); assert!(up.load(Relaxed) <= FEW);
        // Сорок занятых потоков не задерживают новый запрос; скрипт загружен — картинки идут все сразу
        for _ in 0..40 { spawn(hold(&open)); } spawn(move || { let _ = tx.send(1); }); assert_eq!(rx.recv_timeout(Duration::from_secs(20)), Ok(1));
        go.send(()).unwrap(); soon(&|| up.load(Relaxed) > 2 * FEW); open.store(true, Relaxed); soon(&|| up.load(Relaxed) == 3030);
    }
    /// Редкие запросы фоновых вкладок не удерживают потоки, набранные за загрузку большой страницы
    #[test] fn idle_threads_leave() {
        use std::sync::{atomic::AtomicUsize, Arc}; let (open, n) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0))); let soon = |f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() { assert!(t.elapsed() < Duration::from_secs(20)); std::thread::sleep(Duration::from_millis(5)); } };
        for _ in 0..60 { let (o, n) = (open.clone(), n.clone()); spawn(move || { n.fetch_add(1, Relaxed); while !o.load(Relaxed) { std::thread::sleep(Duration::from_millis(5)); } }); }
        soon(&|| n.load(Relaxed) == 60); assert!(pool().total >= 60); open.store(true, Relaxed);
        soon(&|| { let n = n.clone(); spawn(move || { n.fetch_add(1, Relaxed); }); std::thread::sleep(Duration::from_millis(150)); pool().total <= 24 });
    }
    #[test] fn cached_files_are_asked_again() {
        use std::io::{Read, Write}; let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); let port = l.local_addr().unwrap().port(); let seen = std::sync::Arc::new(Mutex::new(Vec::<String>::new())); let log = seen.clone();
        std::thread::spawn(move || for s in l.incoming() { let Ok(mut s) = s else { return }; let mut b = vec![]; let mut c = [0u8; 1024]; while !b.windows(4).any(|w| w == b"\r\n\r\n") { match s.read(&mut c) { Ok(n) if n > 0 => b.extend(&c[..n]), _ => break } }
            let t = String::from_utf8_lossy(&b).to_string(); let path = t.split(' ').nth(1).unwrap_or("").to_string(); let same = t.to_ascii_lowercase().contains("if-none-match: \"v1\""); log.lock().unwrap().push(format!("{path}{}", if same { " прежний?" } else { "" }));
            let head = match path.as_str() { "/long" => "Cache-Control: max-age=900\r\n", "/never" => "Cache-Control: no-store\r\n", _ => "Cache-Control: no-cache\r\nETag: \"v1\"\r\n" };
            let _ = s.write_all(if same { format!("HTTP/1.1 304 Not Modified\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n") } else { format!("HTTP/1.1 200 OK\r\nContent-Type: text/css\r\n{head}Content-Length: 4\r\nConnection: close\r\n\r\nфя") }.as_bytes()); });
        let at = |p: &str| Url::parse(&format!("http://127.0.0.1:{port}{p}")).unwrap(); let get = |p: &str, top: &str| sub(&Req { url: at(p), top: Some(Url::parse(top).unwrap()), ..Default::default() }, 100).unwrap().2.clone();
        let home = at("/").to_string(); for p in ["/long", "/long", "/never", "/never", "/check"] { assert_eq!(get(p, &home), "фя".as_bytes()); }
        // Пять секунд прошло: сервер отвечает «не изменился», содержимое берётся из кэша. Другой сайт чужого кэша не видит
        let k = key(&Req { url: at("/check"), top: Some(at("/")), ..Default::default() }, ""); let mut old = cache::get(&k).unwrap(); old.at -= 60; cache::put(k, old); assert_eq!(get("/check", &home), "фя".as_bytes()); get("/long", "http://localhost/");
        assert_eq!(*seen.lock().unwrap(), ["/long", "/never", "/never", "/check", "/check прежний?", "/long"]);
    }
    #[test] fn cookie_rules() {
        let u = Url::parse("https://a.shop.com/x/y").unwrap();
        set_cookie(&u, "s=1; Path=/; Secure"); set_cookie(&u, "t=2; Domain=shop.com; Path=/"); set_cookie(&u, "evil=1; Domain=com"); set_cookie(&u, "o=1; Domain=other.com"); set_cookie(&u, "__Host-z=1; Domain=shop.com; Path=/; Secure");
        assert_eq!(cookies(&u), "s=1; t=2");
        assert_eq!(cookies(&Url::parse("https://b.shop.com/").unwrap()), "t=2");
        assert_eq!(cookies(&Url::parse("https://shop.com.evil.net/").unwrap()), "");
        set_cookie(&u, "t=; Domain=shop.com; Path=/; Expires=Thu, 01 Jan 1970 00:00:00 GMT");
        assert_eq!(cookies(&u), "s=1");
    }
    #[test] fn cookies_survive_restart() {
        let u = Url::parse("https://keep.example.net/").unwrap(); set_cookie(&u, "id=a%09;b"); set_cookie(&u, "k=v%25\u{44f}; Max-Age=1000; Secure; HttpOnly; Path=/"); set_cookie(&u, "d=1; Domain=example.net; Max-Age=1000; Path=/");
        let mine = |c: &Cookie| c.domain.ends_with("example.net"); let v: Vec<Cookie> = undump(&dump(&jar().lock().unwrap())).into_iter().filter(mine).collect();
        // Сеансовая не сохраняется, пометки и значение остаются прежними
        assert_eq!(v.len(), 2); let k = v.iter().find(|c| c.name == "k").unwrap(); assert_eq!((k.val.as_str(), k.host_only, k.secure, k.http), ("v%25\u{44f}", true, true, true)); assert!(!v.iter().find(|c| c.name == "d").unwrap().host_only);
        assert!(undump("a\tb\n\nx\ty\tz\t/\t111\t1\nx\ty\tz\t/\t1\t99999999999\nx\ty%0D%0AX: 1\tz\t/\t111\t99999999999").is_empty()); undump("x\ty\tz\t/\t111\t18446744073709551615");
        clear_site("example.net"); assert!(!jar().lock().unwrap().iter().any(mine));
    }
    #[test] fn script_cookies() {
        let u = Url::parse("https://js.cookies.org/").unwrap(); set_cookie(&u, "sid=1; HttpOnly; Path=/"); set_doc_cookie(&u, "a=2; path=/"); set_doc_cookie(&u, "sid=9; path=/"); set_doc_cookie(&u, "x=1; HttpOnly");
        assert_eq!(doc_cookies(&u), "a=2"); assert!(cookies(&u).contains("sid=1"));
    }
    #[test] fn cors() {
        let h = |v: &[(&str, &str)]| v.iter().map(|x| (x.0.to_string(), x.1.to_string())).collect::<Vec<_>>();
        assert!(granted(&h(&[("access-control-allow-origin", "*")]), "https://a.b", false)); assert!(!granted(&h(&[("access-control-allow-origin", "*")]), "https://a.b", true)); assert!(!granted(&h(&[]), "https://a.b", false));
        assert!(granted(&h(&[("access-control-allow-origin", "https://a.b"), ("access-control-allow-credentials", "true")]), "https://a.b", true)); assert!(!granted(&h(&[("access-control-allow-origin", "https://a.b")]), "https://a.b", true));
        assert!(forbidden("cookie") && forbidden("sec-fetch-site") && !forbidden("x-requested-with")); assert!(simple("content-type", "text/plain") && !simple("content-type", "application/json"));
    }
    #[test] fn dates() { assert_eq!(http_date("Wed, 21 Oct 2015 07:28:00 GMT").unwrap().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs(), 1445412480); }
}
