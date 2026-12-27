//! WebSocket поверх WinHTTP. На соединение два потока: один подключается и читает, второй отправляет и закрывает.
use crate::net::{self, Own, Req};
use crate::url::Url;
use std::ffi::c_void;
use std::sync::{atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::*}, mpsc, Arc};
use std::time::Duration;
use windows::Win32::Networking::WinHttp::*;

/// Самое большое сообщение и сколько непрочитанного копить, пока страница занята
const MAX: usize = 64 << 20;
const AHEAD: usize = 16 << 20;
pub const PER_PAGE: usize = 60;

pub enum Say { Open(String), Text(String), Bin(Vec<u8>), Close(u16, String, bool) }
impl Say { fn size(&self) -> usize { match self { Say::Text(s) => s.len(), Say::Bin(b) => b.len(), _ => 0 } } }
/// Что скрипт просит сделать с соединением; bool — двоичное сообщение
pub enum Op { Open { url: Url, protocols: Vec<String>, origin: String, left: Arc<AtomicUsize> }, Send(Vec<u8>, bool), Close(u16, String) }

struct Ws(*mut c_void, AtomicBool);
unsafe impl Send for Ws {}
unsafe impl Sync for Ws {}
impl Ws { fn close(&self) { if !self.1.swap(true, AcqRel) { unsafe { let _ = WinHttpCloseHandle(self.0); } } } }
impl Drop for Ws { fn drop(&mut self) { self.close(); } }
/// Соединение; когда выброшено, закрывается
pub struct Sock { far: Option<u32>, tx: Option<mpsc::Sender<Op>>, dead: Arc<AtomicBool>, wait: Arc<AtomicUsize> }
impl Sock {
    pub fn send(&self, o: Op) { if let (Some(n), Some(g)) = (self.far, crate::guest::get()) { return g.sock_op(n, o); } if let Some(t) = &self.tx { let _ = t.send(o); } }
    /// Страница получила сообщение
    pub fn took(&self, s: &Say) { let n = s.size(); if let (Some(k), Some(g)) = (self.far, crate::guest::get()) { return g.took(k, n); } self.got(n); }
    pub fn got(&self, n: usize) { let _ = self.wait.fetch_update(Relaxed, Relaxed, |x| Some(x.saturating_sub(n))); }
    pub fn open(url: Url, protocols: Vec<String>, origin: String, left: Arc<AtomicUsize>, top: Url, outer: Option<Url>, say: impl Fn(Say) -> bool + Send + Sync + 'static) -> Sock {
        if let Some(g) = crate::guest::get() { return Sock { far: Some(g.sock(url, protocols, origin, left, top, outer, Box::new(say))), tx: None, dead: Default::default(), wait: Default::default() }; }
        Sock::real(url, protocols, origin, move |n| { left.fetch_sub(n, Relaxed); }, top, outer, say)
    }
    /// Настоящее соединение; sent — сколько байт ушло в сеть
    pub fn real(url: Url, protocols: Vec<String>, origin: String, sent: impl Fn(usize) + Send + 'static, top: Url, outer: Option<Url>, say: impl Fn(Say) -> bool + Send + 'static) -> Sock {
        let (tx, rx) = mpsc::channel(); let (dead, wait) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0))); let (d, w) = (dead.clone(), wait.clone());
        let fail = |s: &dyn Fn(Say) -> bool| { s(Say::Close(1006, String::new(), false)); };
        let _ = std::thread::Builder::new().name("ws".into()).stack_size(256 << 10).spawn(move || {
            let Some((h, proto)) = connect(url, &protocols, origin, top, outer) else { return fail(&say) };
            let (h, code, (ended, end)) = (Arc::new(h), Arc::new(AtomicU32::new(0)), mpsc::channel::<()>()); let (h2, c2) = (h.clone(), code.clone()); if d.load(Acquire) || !say(Say::Open(proto)) { return; }
            let d2 = d.clone(); if std::thread::Builder::new().name("ws-out".into()).stack_size(128 << 10).spawn(move || { sender(&h2, rx, &sent, &c2, end); d2.store(true, Release); h2.close(); }).is_err() { return fail(&say); }
            let r = reader(&h, &d, &w, &code, &say); let _ = ended.send(()); say(r);
        });
        Sock { far: None, tx: Some(tx), dead, wait }
    }
}
impl Drop for Sock { fn drop(&mut self) { if let (Some(n), Some(g)) = (self.far, crate::guest::get()) { g.sock_end(n); } self.tx = None; self.dead.store(true, Release); } }

fn connect(url: Url, protocols: &[String], origin: String, top: Url, outer: Option<Url>) -> Option<(Ws, String)> {
    let mut headers = vec![]; if !protocols.is_empty() { headers.push(("Sec-WebSocket-Protocol".to_string(), protocols.join(", "))); }
    let rq = Req { url, top: Some(top), outer, x: Some(Box::new(Own { method: "GET".into(), headers, body: vec![], origin: Some(origin), cookies: true, ws: true })), ..Default::default() };
    let r = net::open(&rq).ok()?; if r.status != 101 { return None; }
    // Сервер вправе выбрать только то, что ему предложили
    let proto = r.header("sec-websocket-protocol").unwrap_or("").to_string(); if !proto.is_empty() && !protocols.contains(&proto) { return None; }
    let h = r.upgrade(); (!h.is_null()).then(|| (Ws(h, AtomicBool::new(false)), proto))
}

fn sender(h: &Ws, rx: mpsc::Receiver<Op>, sent: &dyn Fn(usize), code: &AtomicU32, end: mpsc::Receiver<()>) {
    let (mut c, mut why) = (1001u16, String::new());
    while let Ok(o) = rx.recv() { match o {
        Op::Send(b, bin) => { let t = if bin { WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE } else { WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE }; let e = unsafe { WinHttpWebSocketSend(h.0, t, if b.is_empty() { None } else { Some(&b) }) }; if e != 0 { return; } sent(b.len()); }
        Op::Close(x, w) => { c = x; why = w; break; } _ => {}
    } }
    let back = code.load(Acquire); if back != 0 { c = back as u16; }
    // 1006 и подобные по сети не передаются
    if matches!(c, 1004 | 1006 | 1015) { c = 1000; }
    let w = if c == 1005 { "" } else { &why }; unsafe { WinHttpWebSocketShutdown(h.0, c, if w.is_empty() { None } else { Some(w.as_ptr() as *const c_void) }, w.len() as u32); }
    let _ = end.recv_timeout(Duration::from_secs(5));
}

fn reader(h: &Ws, dead: &AtomicBool, wait: &AtomicUsize, code: &AtomicU32, say: &dyn Fn(Say) -> bool) -> Say {
    let lost = || Say::Close(1006, String::new(), false); let mut msg: Vec<u8> = vec![]; let mut buf = vec![0u8; 16 << 10];
    loop {
        while wait.load(Relaxed) > AHEAD { if dead.load(Acquire) { return lost(); } std::thread::sleep(Duration::from_millis(20)); }
        let (mut n, mut t) = (0u32, WINHTTP_WEB_SOCKET_BUFFER_TYPE(0)); let e = unsafe { WinHttpWebSocketReceive(h.0, buf.as_mut_ptr() as *mut c_void, buf.len() as u32, &mut n, &mut t) }; if e != 0 { return lost(); }
        if t == WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE {
            let (mut c, mut l, mut w) = (0u16, 0u32, [0u8; 124]); let e = unsafe { WinHttpWebSocketQueryCloseStatus(h.0, &mut c, Some(w.as_mut_ptr() as *mut c_void), w.len() as u32, &mut l) }; if e != 0 || c == 0 { c = 1005; l = 0; }
            code.store(c as u32, Release); return Say::Close(c, String::from_utf8_lossy(&w[..(l as usize).min(w.len())]).into_owned(), true);
        }
        if msg.len() + n as usize > MAX { return lost(); } msg.extend_from_slice(&buf[..n as usize]);
        let text = t == WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE; if !text && t != WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE { continue; }
        let b = std::mem::take(&mut msg); let s = if text { match String::from_utf8(b) { Ok(s) => Say::Text(s), Err(_) => return lost() } } else { Say::Bin(b) };
        if dead.load(Acquire) { continue; } wait.fetch_add(s.size(), Relaxed); if !say(s) { return lost(); }
    }
}
