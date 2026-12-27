//! Фоновые скрипты (Web Workers): свой поток и своя машина, без документа. Со страницей — только упакованные сообщения.
use super::bind::{self, Csp, Out};
use super::page::{Ask, Got, Page};
use super::vm::*;
use crate::net::{self, Req};
use crate::url::Url;
use crate::ws::{Op, Say, Sock};
use std::collections::HashMap;
use std::sync::{atomic::{AtomicU8, Ordering::*}, mpsc::*, Arc};
use std::time::{Duration, Instant};

pub const PER_PAGE: usize = 20;
/// Что нужно, чтобы начать: код (из blob: или data:) или адрес, по которому его взять
pub struct Boot { pub url: Url, pub code: Option<String>, pub module: bool, pub name: String }
pub enum Job { Start(Boot), Post(String), Stop }
/// Окружение страницы-владельца
pub struct Home { pub page: Url, pub top: Url, pub outer: Option<Url>, pub csp: Csp, pub frame: Option<crate::engine::frame::Frame>, pub block: bool }
enum Cmd { Post(String), Net(u32, Got), Sock(u32, Say), Quit }
pub struct Worker { tx: Sender<Cmd>, stop: Arc<AtomicU8> }
impl Worker { pub fn post(&self, s: String) { let _ = self.tx.send(Cmd::Post(s)); } }
impl Drop for Worker { fn drop(&mut self) { self.stop.store(2, Relaxed); let _ = self.tx.send(Cmd::Quit); } }

impl Home {
    fn allowed(&self, u: &Url) -> bool { u.is_web() && !(self.block && crate::filter::blocked(&u.host, &self.page.site())) }
    fn text(&self, u: &Url, module: bool) -> Option<(String, Vec<String>)> {
        let r = net::sub(&Req { url: u.clone(), referrer: Some(self.page.clone()), top: Some(self.top.clone()), outer: self.outer.clone(), ..Default::default() }, 32 << 20).ok()?;
        let get = |n: &str| r.1.iter().find(|h| h.0 == n).map(|h| h.1.to_ascii_lowercase()).unwrap_or_default(); let ct = get("content-type"); if (module || get("x-content-type-options").contains("nosniff")) && !ct.contains("javascript") && !ct.contains("ecmascript") { return None; }
        Some((String::from_utf8_lossy(&r.2).into_owned(), r.1.iter().filter(|h| h.0 == "content-security-policy").map(|h| h.1.clone()).collect()))
    }
}
/// say: сообщение странице ('M…' — данные, 'P…' — в порт, 'E…' — ошибка, 'X' — закрылся); false — страницы больше нет
pub fn start(b: Boot, mut h: Home, say: impl Fn(String) -> bool + Send + 'static) -> Worker {
    let (tx, rx) = channel(); let stop = Arc::new(AtomicU8::new(0)); let (t2, s2) = (tx.clone(), stop.clone());
    let _ = std::thread::Builder::new().name("worker".into()).stack_size(16 << 20).spawn(move || {
        unsafe { let _ = windows::Win32::System::Threading::SetThreadPriority(windows::Win32::System::Threading::GetCurrentThread(), windows::Win32::System::Threading::THREAD_PRIORITY_BELOW_NORMAL); let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
        let fail = |s: &str| { say(format!("E[{:?},\"\",0]", s)); }; let own = b.code.is_some();
        // Код с сервера живёт по своей политике, код из страницы — по политике страницы
        let code = match b.code { Some(c) => c, None => match h.text(&b.url, b.module) { Some((c, p)) => { h.csp = Csp::default(); for x in p { h.csp.add(&x); } c } None => return fail("Failed to load worker script") } }; if s2.load(Relaxed) == 2 { return; }
        let url = if own { h.page.clone() } else { b.url.clone() }; let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(rx, t2, &h, url, code, b.module, &b.name, s2, &say))); if r.is_err() { fail("Worker crashed"); } say("X".into());
    });
    Worker { tx, stop }
}
#[allow(clippy::too_many_arguments)]
fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, h: &Home, url: Url, code: String, module: bool, name: &str, stop: Arc<AtomicU8>, say: &impl Fn(String) -> bool) {
    let mut p = Page::worker(url.clone(), h.csp.clone(), h.frame.clone(), stop); p.js("boot", &[Value::s(name)]); let mut socks: HashMap<u32, Sock> = HashMap::new(); let u = url.to_string();
    if module { p.enter(|vm| { let g = super::import_url(vm, &u); vm.keep.push(Value::Obj(g)); vm.mods.want.retain(|x| *x != u); super::loaded(vm, &u, Ok(code)); }); } else { p.enter(|vm| if let Err(e) = vm.eval(&code, &u) { bind::report(vm, e); }); }
    loop {
        for (n, a) in std::mem::take(&mut p.asks) { let tx = tx.clone(); let u = match &a { Ask::Script { url, .. } | Ask::Module(url) => url.clone(), Ask::Fetch(r) => r.url.clone() }; let ok = h.allowed(&u);
            match a { Ask::Fetch(r) => { let ok = ok && p.vm.host.csp.connect(&r.url, &url); if !ok { let _ = tx.send(Cmd::Net(n, Got::Data(None))); continue; } let f = net::Fetch { url: r.url, method: r.method, headers: r.headers, body: r.body, mode: r.mode, creds: r.creds, redirect: r.redirect, page: h.page.clone(), outer: h.outer.clone() }; net::spawn(move || { let r = net::fetch(&f, 64 << 20).ok(); let _ = tx.send(Cmd::Net(n, Got::Data(r))); }); }
                _ => { let t = if ok { h.text(&u, true).map(|x| x.0) } else { None }; let _ = tx.send(Cmd::Net(n, Got::Text(t.ok_or(())))); } } }
        for o in std::mem::take(&mut p.vm.host.out) { match o { Out::Tell(_, Job::Post(s)) => if !say(s) { return; }, Out::Tell(_, Job::Stop) => return, Out::Copy(_) => {}
            Out::Sock(n, Op::Open { url: u, protocols, origin, left }) => { let tx = tx.clone(); if !h.allowed(&u) || socks.len() >= crate::ws::PER_PAGE || !p.vm.host.csp.socket(&u, &url) { let _ = tx.send(Cmd::Sock(n, Say::Close(1006, String::new(), false))); } else { socks.insert(n, Sock::open(u, protocols, origin, left, h.top.clone(), h.outer.clone(), move |s| tx.send(Cmd::Sock(n, s)).is_ok())); } } Out::Sock(n, o) => if let Some(s) = socks.get(&n) { s.send(o); }, _ => {} } }
        if p.vm.killed { return; } if !p.asks.is_empty() { continue; }
        let now = Instant::now(); if p.next_timer().is_some_and(|t| t <= now) { p.timers(now); }
        let c = match p.next_timer() { _ if !p.asks.is_empty() || !p.vm.host.out.is_empty() => rx.try_recv().ok(), Some(t) => rx.recv_timeout(t.saturating_duration_since(Instant::now()).min(Duration::from_secs(3600))).ok(), None => match rx.recv() { Ok(c) => Some(c), Err(_) => return } };
        match c { None => {} Some(Cmd::Quit) => return, Some(Cmd::Post(s)) => { p.js("heard", &[Value::s(&s), Value::Num(0.0)]); } Some(Cmd::Net(n, g)) => p.answer(n, g), Some(Cmd::Sock(n, s)) => { if let Say::Close(..) = s { socks.remove(&n); } else if let Some(k) = socks.get(&n) { k.took(&s); } p.sock(n, s); } }
    }
}
/// importScripts: ждёт ответа прямо здесь
pub fn pull(vm: &mut Vm, u: &Url) -> Option<String> {
    let h = &vm.host; if !u.is_web() || !h.csp.script(u, "", &h.url, false) { return None; } let r = net::sub(&Req { url: u.clone(), referrer: Some(h.url.clone()), top: Some(h.url.clone()), ..Default::default() }, 32 << 20).ok()?; Some(String::from_utf8_lossy(&r.2).into_owned())
}
