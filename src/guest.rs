//! Закрытый процесс вкладки. Здесь работают разбор страницы, стили, скрипты и распаковка картинок.
//! Своей сети, файлов и cookies у него нет: всё это он просит по каналу у главного процесса.
use crate::engine::{frame::Frame, Cmd, Engine, Ev, Opts, Page};
use crate::jail::{self, Hd};
use crate::net::{self, Body, Fetch, Fetched, NetErr, Req};
use crate::url::Url;
use crate::wire::*;
use crate::ws::{Op, Say};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering::Relaxed};
use std::sync::{mpsc::*, Arc, Mutex, OnceLock};

type Pairs = Vec<(String, String)>;
type Line = Arc<(Box<dyn Fn(Say) -> bool + Send + Sync>, Arc<AtomicUsize>)>;
pub struct Guest { tx: Mutex<Sender<Vec<u8>>>, next: AtomicU32, wait: Mutex<HashMap<u32, Sender<Vec<u8>>>>, socks: Mutex<HashMap<u32, Line>>, /// копия localStorage открытых источников
    store: Mutex<HashMap<String, Pairs>>, enc: Mutex<Enc>, /// чужие встроенные страницы: кому отдавать их события
    kids: Mutex<HashMap<u32, Arc<Told>>> }
type Told = dyn Fn(Ev) + Send + Sync;
static G: OnceLock<Guest> = OnceLock::new();
/// Есть только внутри закрытого процесса
pub fn get() -> Option<&'static Guest> { G.get() }

impl Guest {
    fn raw(&self, b: Vec<u8>) { let _ = self.tx.lock().unwrap().send(b); }
    fn send(&self, m: Up) { self.raw(pack(&m)); }
    /// Вопрос главному процессу; ждёт ответа прямо здесь
    fn ask<T: Wire>(&self, c: Call) -> Option<T> {
        let n = self.next.fetch_add(1, Relaxed); let (tx, rx) = channel(); self.wait.lock().unwrap().insert(n, tx); self.send(Up::Call(n, c)); read(&rx.recv().ok()?)
    }
    pub fn sub(&self, r: &Req, max: usize) -> Result<Body, NetErr> { let Some(top) = r.top.clone() else { return Err(NetErr::Blocked) }; self.ask(Call::Sub { url: r.url.clone(), referrer: r.referrer.clone(), top, outer: r.outer.clone(), accept: r.accept.into(), max }).unwrap_or(Err(NetErr::Cancelled)) }
    pub fn part(&self, r: &Req, from: u64, len: u32, cors: bool) -> Result<crate::player::Piece, NetErr> { let Some(top) = r.top.clone() else { return Err(NetErr::Blocked) }; self.ask(Call::Part { url: r.url.clone(), referrer: r.referrer.clone(), top, outer: r.outer.clone(), from, len, cors }).unwrap_or(Err(NetErr::Cancelled)) }
    /// Кадры и звук идут мимо движка: занятый скрипт им не мешает. Кадр, который ещё не ушёл, считается
    pub fn film(&self, id: u32, p: Arc<crate::mf::Pic>) { crate::player::QUEUE.fetch_add(1, Relaxed); self.send(Up::Film(id, p)); }
    pub fn sound(&self, id: u32, b: Vec<u8>) { self.send(Up::Sound(id, b)); }
    pub fn hush(&self, id: u32) { self.send(Up::Hush(id)); }
    pub fn fetch(&self, f: &Fetch, max: usize) -> Result<Fetched, NetErr> {
        let c = Call::Fetch { url: f.url.clone(), method: f.method.clone(), headers: f.headers.clone(), body: f.body.clone(), mode: f.mode, creds: f.creds, redirect: f.redirect, page: f.page.clone(), outer: f.outer.clone(), max }; self.ask(c).unwrap_or(Err(NetErr::Cancelled))
    }
    pub fn frame(&self, anc: Vec<Url>, r: Req) -> Result<Page, NetErr> { self.ask(Call::Frame { url: r.url, post: r.post, referrer: r.referrer, anc }).unwrap_or(Err(NetErr::Cancelled)) }
    pub fn cookies(&self, u: &Url) -> String { self.ask(Call::Cookies(u.clone())).unwrap_or_default() }
    pub fn set_cookie(&self, u: &Url, s: &str) { self.send(Up::SetCookie(u.clone(), s.into())); }
    /// Работа с копией localStorage; изменения уходят главному процессу
    pub fn store<T>(&self, o: &str, op: u8, k: &str, v: &str, f: impl FnOnce(&mut HashMap<String, Pairs>) -> Result<T, ()>) -> Result<T, ()> {
        // Ждать ответа с занятым замком нельзя: ответы приносит поток, которому нужен этот же замок
        if !self.store.lock().unwrap().contains_key(o) { let l = self.ask(Call::Store(o.into())).unwrap_or_default(); self.store.lock().unwrap().insert(o.into(), l); } let mut m = self.store.lock().unwrap();
        let r = f(&mut m); if r.is_ok() && matches!(op, 1..=3) { self.send(Up::Write(o.into(), op, k.into(), v.into())); } r
    }
    #[allow(clippy::too_many_arguments)]
    pub fn idb(&self, origin: String, op: String, name: String, id: u32, k: String, v: String, back: bool, top: usize) -> Ans { self.ask(Call::Idb { origin, op, name, id, k, v, back, top }).unwrap_or(Ans::Undef) }
    pub fn shelf(&self, origin: String, op: u8, id: String, body: Vec<u8>) -> Option<Vec<u8>> { self.ask(Call::Shelf { origin, op, id, body }).flatten() }
    #[allow(clippy::too_many_arguments)]
    pub fn sock(&self, url: Url, protocols: Vec<String>, origin: String, left: Arc<AtomicUsize>, top: Url, outer: Option<Url>, say: Box<dyn Fn(Say) -> bool + Send + Sync>) -> u32 {
        let n = self.next.fetch_add(1, Relaxed); self.socks.lock().unwrap().insert(n, Arc::new((say, left))); self.send(Up::Sock { n, url, protocols, origin, top, outer }); n
    }
    pub fn sock_op(&self, n: u32, o: Op) { match o { Op::Send(b, bin) => self.send(Up::Send(n, b, bin)), Op::Close(c, w) => self.send(Up::Close(n, Some((c, w)))), Op::Open { .. } => {} } }
    pub fn sock_end(&self, n: u32) { self.socks.lock().unwrap().remove(&n); self.send(Up::Close(n, None)); }
    pub fn took(&self, n: u32, k: usize) { if k > 0 { self.send(Up::Took(n, k)); } }
    /// Файл веб-шрифта: рисовать им будет окно
    pub fn file(&self, d: &[u8]) -> u32 { let n = self.next.fetch_add(1, Relaxed); self.send(Up::File(n, d.to_vec())); n }
    pub fn no_file(&self, n: u32) { self.send(Up::NoFile(n)); }
    pub fn font(&self, key: &str, l: Vec<Part>) { self.send(Up::Font(key.into(), l)); }
    pub fn no_font(&self, key: &str) { self.send(Up::NoFont(key.into())); }
    /// Страница оказалась чужой: дальше она живёт в своём процессе, а здесь остаётся только место для неё
    #[allow(clippy::too_many_arguments)]
    pub fn new_kid(&self, id: u32, ev: impl Fn(Ev) + Send + Sync + 'static, ticket: u32, frame: Frame, size: (f32, f32), opts: Opts, csp: Vec<String>) { self.kids.lock().unwrap().insert(id, Arc::new(ev)); self.send(Up::KidNew { id, ticket, frame, w: size.0, h: size.1, opts, csp }); }
    pub fn to_kid(&self, id: u32, c: Cmd) { self.send(Up::Kid(id, c)); }
    pub fn end_kid(&self, id: u32) { self.kids.lock().unwrap().remove(&id); self.send(Up::KidEnd(id)); }
    fn event(&self, e: Ev) { match e { Ev::List(l) => { let mut e = self.enc.lock().unwrap(); let b = e.list(&l); self.raw(b); } e => self.send(Up::Ev(e)) } }

    fn hear(&'static self, d: Down, eng: &Engine) {
        match d {
            Down::Init(..) => {}
            Down::Cmd(c) => eng.send(c),
            Down::Reply(n, b) => { if let Some(t) = self.wait.lock().unwrap().remove(&n) { let _ = t.send(b); } }
            Down::Sock(n, s) => { let l = self.socks.lock().unwrap().get(&n).cloned(); if let Some(l) = l { let end = matches!(s, Say::Close(..)); if !(l.0)(s) || end { self.socks.lock().unwrap().remove(&n); } } }
            Down::Sent(n, k) => if let Some(l) = self.socks.lock().unwrap().get(&n) { let _ = l.1.fetch_update(Relaxed, Relaxed, |x| Some(x.saturating_sub(k))); },
            Down::Decode(id, w, h) => { let i = self.enc.lock().unwrap().find(id); if let Some(i) = i { net::spawn(move || { let p = i.decode(w, h); self.send(Up::Pix(id, p)); }); } }
            Down::Kid(id, e) => { let f = self.kids.lock().unwrap().get(&id).cloned(); if let Some(f) = f { f(e); } }
            Down::KidList(id, b) => { let f = self.kids.lock().unwrap().get(&id).cloned(); let none = |_: u64, w: u32, h: u32, _: Option<crate::img::Pixels>, _: Option<&Arc<crate::img::Img>>| crate::img::Img { id: 0, bytes: vec![], w, h, raw: None, ver: 0, far: None }; if let (Some(f), Some(b)) = (f, b.get(5..)) { if let Some(l) = Dec::default().list(b, &Make { own: 0, img: &none, font: &|f| f, kid: &|_| None }) { f(Ev::List(l)); } } }
            Down::Stale(o) => { let mut m = self.store.lock().unwrap(); if o.is_empty() { m.clear(); } else { m.remove(&o); } }
        }
    }
}

/// Одно сообщение с длиной впереди
pub fn next(rx: &Hd) -> Option<Vec<u8>> { let mut n = [0u8; 4]; if !rx.read(&mut n) { return None; } let n = u32::from_le_bytes(n) as usize; if n > MAX { return None; } let mut b = vec![0u8; n]; rx.read(&mut b).then_some(b) }

/// Вся жизнь закрытого процесса: от первого сообщения до закрытия канала
pub fn run(a: &str, b: &str) {
    // Без клетки чужие страницы не открываем
    if !jail::inside() { return; } let Some((rx, tx)) = jail::inherited(a, b) else { return };
    let (out, q) = channel::<Vec<u8>>(); let _ = std::thread::Builder::new().name("out".into()).stack_size(128 << 10).spawn(move || { while let Ok(b) = q.recv() { if !tx.write(&b) { std::process::exit(0); } if b.get(4) == Some(&FILM) { crate::player::QUEUE.fetch_sub(1, Relaxed); } } });
    let Some(Down::Init(o, w, h, frame)) = next(&rx).and_then(|b| read(&b)) else { return };
    let g = G.get_or_init(|| Guest { tx: Mutex::new(out), next: AtomicU32::new(1), wait: Default::default(), socks: Default::default(), store: Default::default(), enc: Default::default(), kids: Default::default() });
    let eng = Engine::inner(o, w, h, frame, move |e| g.event(e));
    while let Some(b) = next(&rx) { let Some(d) = read::<Down>(&b) else { break }; g.hear(d, &eng); }
    // Главный процесс ушёл: доделывать нечего
    std::process::exit(0);
}
pub fn is_page(c: &Cmd) -> bool { matches!(c, Cmd::Load { .. } | Cmd::Html { .. } | Cmd::Given { .. } | Cmd::Stop) }
