//! Главная сторона вкладки: открывает страницы, держит для них закрытые процессы и выполняет их просьбы.
//! Процесс считается враждебным: он получает cookies и данные только своего сайта, а адреса и номера от него проверяются.
//! Страницу верхнего уровня всегда загружает главный процесс, поэтому адрес в строке не может быть подделан.
use crate::engine::{self, Cmd, Engine, Ev, Opts, Page};
use crate::guest::next;
use crate::img::{next_id, Far, Img, Pixels};
use crate::jail::{self, Hd, Jail};
use crate::js::{bind, idb};
use crate::net::{self, Fetch, NetErr, Req};
use crate::paint::List;
use crate::url::Url;
use crate::webfont;
use crate::wire::*;
use crate::ws::{Op, Sock, PER_PAGE};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{mpsc::*, Arc, Mutex, Weak};
use windows::Win32::Graphics::DirectWrite::IDWriteFontFile;

type Out = Box<dyn Fn(Ev) + Send + Sync>;
/// Кому принадлежит процесс: схема и сайт
fn key(u: &Url) -> String { format!("{}://{}", u.scheme, u.site()) }

/// Веб-шрифты одного процесса; исчезают вместе с последним, кто ими рисует
struct Fonts { pre: String, files: Mutex<(HashMap<u32, IDWriteFontFile>, usize)>, keys: Mutex<HashSet<String>> }
impl Drop for Fonts { fn drop(&mut self) { for k in self.keys.lock().unwrap().drain() { webfont::forget(&k); } } }
const FONTS: usize = 256 << 20;

struct Proc {
    id: u64, jail: Option<Jail>, tx: Sender<Vec<u8>>, site: String, given: Mutex<Url>, fonts: Arc<Fonts>, socks: Mutex<HashMap<u32, Sock>>, dec: Mutex<Dec>, busy: AtomicU32, gone: AtomicBool,
}
impl Proc { fn kill(&self) { self.gone.store(true, Relaxed); if let Some(j) = &self.jail { j.kill(); } crate::sound::quiet(self.id); self.socks.lock().unwrap().clear(); } }
/// Работающие процессы: им сообщают об изменениях localStorage
static ALL: Mutex<Vec<Weak<Proc>>> = Mutex::new(Vec::new());
fn stale(origin: &str, but: u64) {
    let k = Url::parse(origin).map(|u| key(&u)); ALL.lock().unwrap().retain(|p| { let Some(p) = p.upgrade() else { return false }; if p.id != but && (origin.is_empty() || k.as_ref() == Some(&p.site)) { p.say(&Down::Stale(origin.into())); } true });
}
/// Пользователь стёр данные сайтов
pub fn cleared() { stale("", 0); }
pub fn cleared_at(o: &str) { stale(o, 0); }

/// Процесс, который запущен, но ещё ничей
struct Fresh { jail: Jail, tx: Sender<Vec<u8>>, rx: Hd }
fn fresh(o: Opts, w: f32, h: f32) -> Option<Fresh> {
    let (jail, to, rx) = jail::spawn(&format!("--page={}", net::VERSION))?; let (tx, q) = channel::<Vec<u8>>();
    std::thread::Builder::new().name("to-page".into()).stack_size(128 << 10).spawn(move || { while let Ok(b) = q.recv() { if !to.write(&b) { break; } } }).ok()?;
    let _ = tx.send(pack(&Down::Init(o, w, h))); Some(Fresh { jail, tx, rx })
}
impl Proc {
    fn new(jail: Option<Jail>, tx: Sender<Vec<u8>>, u: &Url) -> Arc<Proc> {
        let id = next_id(); let p = Arc::new(Proc { id, jail, tx, site: key(u), given: Mutex::new(u.clone()), fonts: Arc::new(Fonts { pre: format!("P{id}-"), files: Default::default(), keys: Default::default() }), socks: Default::default(), dec: Default::default(), busy: AtomicU32::new(0), gone: AtomicBool::new(false) });
        ALL.lock().unwrap().push(Arc::downgrade(&p)); p
    }
    fn say(&self, d: &Down) -> bool { self.tx.send(pack(d)).is_ok() }
    fn at(&self) -> Url { self.given.lock().unwrap().clone() }
    fn own(&self, u: &Url) -> bool { u.is_web() && key(u) == self.site }
    fn own_origin(&self, o: &str) -> bool { Url::parse(o).is_some_and(|u| self.own(&u) && bind::origin(&u) == o) }

    /// От чьего имени запрос. Если процесс не назвал среди страниц свою главную, она добавляется:
    /// тогда запрос считается сторонним и уходит без cookies.
    fn who(&self, top: &Url, outer: Option<Url>) -> Option<Option<Url>> {
        let main = self.at(); if main.scheme == "https" && (top.scheme == "http" || outer.as_ref().is_some_and(|o| o.scheme == "http")) { return None; }
        if net::is_private(&top.host) && !net::is_private(&main.host) { return None; }
        Some(if key(top) == self.site || outer.as_ref().is_some_and(|o| key(o) == self.site) { outer } else { Some(main) })
    }
    fn call(&self, c: Call) -> Vec<u8> {
        fn b(x: impl Wire) -> Vec<u8> { let mut o = vec![]; x.put(&mut o); o }
        match c {
            Call::Sub { url, referrer, top, outer, accept, max } => { let r: Result<net::Body, NetErr> = match self.who(&top, outer) { Some(outer) => net::sub(&Req { url, referrer, top: Some(top), outer, accept: known(&accept), ..Default::default() }, max.min(64 << 20)), None => Err(NetErr::Blocked) }; b(r) }
            Call::Fetch { url, method, headers, body, mode, creds, redirect, page, outer, max } => { let r: Result<net::Fetched, NetErr> = match self.who(&page, outer) { Some(outer) => net::fetch(&Fetch { url, method, headers, body, mode, creds, redirect, page, outer }, max.min(64 << 20)), None => Err(NetErr::Blocked) }; b(r) }
            Call::Frame { url, post, referrer, anc } => { let ok = anc.last().is_some_and(|a| self.own(a)) && anc.first().is_some_and(|t| self.who(t, None).is_some()); let r: Result<Page, NetErr> = if ok { let (top, outer) = (anc.first().cloned(), anc.last().cloned()); engine::load(anc, Req { url, post, referrer, top, outer, accept: HTML, ..Default::default() }) } else { Err(NetErr::Blocked) }; b(r) }
            Call::Part { url, referrer, top, outer, from, len } => { let r: Result<crate::player::Piece, NetErr> = match self.who(&top, outer) { Some(outer) => net::part(&Req { url, referrer, top: Some(top), outer, ..Default::default() }, from, len), None => Err(NetErr::Blocked) }; b(r) }
            Call::Cookies(u) => b(if self.own(&u) { net::doc_cookies(&u) } else { String::new() }),
            Call::Store(o) => b(if self.own_origin(&o) { bind::stored(&o) } else { vec![] }),
            Call::Idb { origin, op, name, id, k, v, back, top } => b(if self.own_origin(&origin) { idb::exec(origin, &op, name, id, k, v, back, top) } else { Ans::Undef }),
        }
    }
    /// Одно сообщение из закрытого процесса; None — такого честный процесс не пришлёт
    fn hear(self: &Arc<Proc>, m: Vec<u8>, ev: &dyn Fn(Ev)) -> Option<()> {
        if m.first() == Some(&LIST) { let _p = crate::perf("разбор кадра"); let l = self.list(&m[1..])?; ev(Ev::List(l)); return Some(()); }
        match read::<Up>(&m)? {
            Up::Ev(e) => if let Some(e) = self.check(e) { ev(e); },
            Up::Call(n, c) => {
                // Быстрое — сразу, сеть — в отдельном потоке
                if matches!(c, Call::Cookies(_) | Call::Store(_) | Call::Idb { .. }) { let r = self.call(c); self.say(&Down::Reply(n, r)); return Some(()); }
                if self.busy.fetch_add(1, Relaxed) > 5000 { return None; } let p = self.clone(); net::spawn(move || { let r = if p.gone.load(Relaxed) { vec![] } else { p.call(c) }; p.say(&Down::Reply(n, r)); p.busy.fetch_sub(1, Relaxed); });
            }
            Up::SetCookie(u, s) => if self.own(&u) { net::set_doc_cookie(&u, &s); },
            Up::Write(o, op, k, v) => if self.own_origin(&o) { bind::write(&o, op, &k, &v); stale(&o, self.id); },
            Up::Sock { n, url, protocols, origin, top, outer } => {
                let mut m = self.socks.lock().unwrap(); let good = protocols.iter().all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_graphic() && !b"(),/:;<=>?@[\\]{}\"".contains(&c)));
                match self.who(&top, outer).filter(|_| good && m.len() < PER_PAGE * 5 && !m.contains_key(&n)) {
                    None => { self.say(&Down::Sock(n, crate::ws::Say::Close(1006, String::new(), false))); }
                    Some(outer) => { let origin = if origin == "null" { origin } else { bind::origin(&top) }; let (a, b) = (self.tx.clone(), self.tx.clone()); m.insert(n, Sock::real(url, protocols, origin, move |k| { let _ = a.send(pack(&Down::Sent(n, k))); }, top, outer, move |s| b.send(pack(&Down::Sock(n, s))).is_ok())); }
                }
            }
            Up::Send(n, b, bin) => if let Some(s) = self.socks.lock().unwrap().get(&n) { s.send(Op::Send(b, bin)); },
            Up::Took(n, k) => if let Some(s) = self.socks.lock().unwrap().get(&n) { s.got(k); },
            Up::Close(n, Some((c, w))) => if let Some(s) = self.socks.lock().unwrap().get(&n) { s.send(Op::Close(c, w.chars().take(120).collect())); },
            Up::Close(n, None) => { self.socks.lock().unwrap().remove(&n); }
            Up::File(n, d) => { let mut f = self.fonts.files.lock().unwrap(); f.1 += d.len(); if f.1 <= FONTS && f.0.len() < 1000 { if let Some(x) = webfont::memory(&d) { f.0.insert(n, x); } } }
            Up::NoFile(n) => { self.fonts.files.lock().unwrap().0.remove(&n); }
            Up::Font(k, l) => { let f = self.fonts.files.lock().unwrap(); let l: Vec<(&IDWriteFontFile, &Part)> = l.iter().take(400).filter_map(|p| Some((f.0.get(&p.file)?, p))).collect(); let mut keys = self.fonts.keys.lock().unwrap(); if !l.is_empty() && keys.len() < 2000 && l.iter().all(|p| p.1.weight.0 <= p.1.weight.1 && p.1.weight.1 <= 1000) { let k = format!("{}{k}", self.fonts.pre); webfont::put(k.clone(), &l); keys.insert(k); } }
            Up::NoFont(k) => { let k = format!("{}{k}", self.fonts.pre); if self.fonts.keys.lock().unwrap().remove(&k) { webfont::forget(&k); } }
            Up::Film(n, p) => ev(Ev::Film(crate::sound::key(self.id, n), p)), Up::Sound(n, b) => if !self.gone.load(Relaxed) { crate::sound::push(crate::sound::key(self.id, n), &b); }, Up::Hush(n) => crate::sound::hush(crate::sound::key(self.id, n)),
            Up::Pix(n, p) => { let i = self.dec.lock().unwrap().find(n).cloned(); if let Some(i) = i { ev(Ev::Pix(i.id, p.filter(|p| p.w <= i.w && p.h <= i.h))); } }
        }
        Some(())
    }
    fn list(&self, b: &[u8]) -> Option<Arc<List>> {
        let pre = &self.fonts.pre; let tx = &self.tx;
        // Своя картинка для каждой чужой: номера процессов не должны пересечься. Холст сохраняет номер и меняет версию.
        let img = |id: u64, w: u32, h: u32, raw: Option<Pixels>, old: Option<&Arc<Img>>| { let tx = tx.clone(); Img { id: old.map(|i| i.id).unwrap_or_else(next_id), bytes: vec![], w, h, raw, ver: next_id(), far: Some(Far(Arc::new(move |a, b| { let _ = tx.send(pack(&Down::Decode(id, a, b))); }))) } };
        let font = |f: Arc<str>| -> Arc<str> { match f.strip_prefix('\u{1}') { Some(r) => format!("\u{1}{pre}{r}").into(), None => f } };
        self.dec.lock().unwrap().list(b, &Make { own: self.id, img: &img, font: &font })
    }
    /// Что из рассказанного процессом можно показать окну
    fn check(&self, e: Ev) -> Option<Ev> {
        let at = self.at(); let short = |s: String, n: usize| if s.len() > n { s.chars().take(n).collect() } else { s }; let away = |u: &Url| u.scheme != "aska";
        Some(match e {
            Ev::Commit { url, title } => { if url.without_fragment() != at.without_fragment() { return None; } Ev::Commit { url, title: short(title, 1000) } }
            Ev::Hist { url, replace, idx } => { if bind::origin(&url) != bind::origin(&at) || url.scheme != at.scheme { return None; } Ev::Hist { url, replace, idx } }
            Ev::Title(s) => Ev::Title(short(s, 1000)), Ev::Say(s) => Ev::Say(short(s, 1000)),
            Ev::Navigate { url, post, replace } => { if !away(&url) { return None; } Ev::Navigate { url, post, replace } }
            Ev::Open(u, b) => { if !u.is_web() { return None; } Ev::Open(u, b) }
            Ev::Download { url, name, size, .. } => { if !url.is_web() { return None; } Ev::Download { url, name: name.map(|n| short(n, 300)), size, referrer: Some(at) } }
            Ev::Sign(crate::pass::Sign::Sent(u, p)) if u.len() > 2000 || p.len() > 2000 => return None,
            Ev::Menu { node, mut items, sel } => { items.truncate(5000); Ev::Menu { node, items: items.into_iter().map(|s| short(s, 500)).collect(), sel } }
            Ev::Icon(h, p) => { if h != at.host { return None; } Ev::Icon(h, p.filter(|p| p.w <= 256 && p.h <= 256)) }
            // О загрузке главный процесс рассказывает сам, картинки идут своим сообщением
            Ev::Loading(_) | Ev::Failed { .. } | Ev::List(_) | Ev::Pix(..) | Ev::Film(..) | Ev::Post(_) | Ev::Top(..) => return None,
            e => e,
        })
    }
}
pub const HTML: &str = "text/html,application/xhtml+xml,image/avif,image/webp,*/*;q=0.8";
/// Заголовок Accept — только из тех, что посылает сам движок
fn known(s: &str) -> &'static str { ["image/avif,image/webp,image/svg+xml,image/*,*/*;q=0.8", "text/css,*/*;q=0.1", "image/*"].into_iter().find(|x| *x == s).unwrap_or("") }

/// Где сейчас открыта страница: в закрытом процессе или прямо здесь (служебные страницы самого браузера)
enum Cur { None, Far(Arc<Proc>), Near(Engine, Arc<AtomicBool>, bool) }
struct St { o: Opts, w: f32, h: f32, shown: bool, cur: Cur, /// шрифты прежней страницы: она остаётся на экране, пока новая не нарисована
    old: Option<Arc<Fonts>>, warned: bool }
struct Tab { ev: Out, st: Mutex<St>, gen: AtomicU64 }
pub struct Host(Arc<Tab>);
impl Drop for Host { fn drop(&mut self) { self.0.gen.fetch_add(1, Relaxed); let mut s = self.0.st.lock().unwrap(); self.0.leave(&mut s); s.old = None; } }

impl Host {
    pub fn new(o: Opts, w: f32, h: f32, ev: Out) -> Host { Host(Arc::new(Tab { ev, st: Mutex::new(St { o, w, h, shown: true, cur: Cur::None, old: None, warned: false }), gen: AtomicU64::new(0) })) }
    pub fn pid(&self) -> Option<u32> { if let Cur::Far(p) = &self.0.st.lock().unwrap().cur { p.jail.as_ref().map(|j| j.pid) } else { None } }
    pub fn send(&self, c: Cmd) {
        let t = &self.0; let mut s = t.st.lock().unwrap();
        match c {
            Cmd::Load { url, post, referrer, allow_http } => {
                let g = t.gen.fetch_add(1, Relaxed) + 1; let known = matches!(&s.cur, Cur::Far(p) if p.site == key(&url)); let (o, w, h) = (s.o.clone(), s.w, s.h); drop(s); (t.ev)(Ev::Loading(url.clone()));
                // Процесс запускается, пока идёт запрос: к ответу он уже готов
                let (tx, rx) = channel(); if !known { let o = o.clone(); net::spawn(move || { let _ = tx.send(fresh(o, w, h)); }); }
                let t = t.clone(); net::spawn(move || { let r = engine::load(vec![], Req { url, post, referrer: referrer.clone(), accept: HTML, allow_http, ..Default::default() }); if t.gen.load(Relaxed) == g { t.arrived(g, referrer, r, rx); } });
            }
            // Готовая страница без загрузки: для проверок
            Cmd::Given { referrer, page } => { let g = t.gen.fetch_add(1, Relaxed) + 1; drop(s); let t = t.clone(); let none = channel().1; net::spawn(move || t.arrived(g, referrer, Ok(page), none)); }
            Cmd::Html { url, html } => { t.gen.fetch_add(1, Relaxed); if !matches!(s.cur, Cur::Near(_, _, true)) { t.leave(&mut s); s.cur = t.near(&s, true); } if let Cur::Near(e, ..) = &s.cur { e.send(Cmd::Html { url, html }); } }
            Cmd::Stop => { t.gen.fetch_add(1, Relaxed); if let Cur::None = s.cur { drop(s); (t.ev)(Ev::Done); } else { t.pass(&s, Cmd::Stop); } }
            Cmd::Resize(w, h) => { s.w = w; s.h = h; t.pass(&s, Cmd::Resize(w, h)); }
            Cmd::Opts(o) => { s.o = o.clone(); t.pass(&s, Cmd::Opts(o)); }
            Cmd::Show(on) => { s.shown = on; t.pass(&s, Cmd::Show(on)); }
            // Пароль уходит только тому адресу, для которого выбран: пока пользователь выбирал, страница могла смениться
            Cmd::Fill { ref site, .. } => if let Cur::Far(p) = &s.cur { if bind::origin(&p.at()) == *site { t.pass(&s, c); } },
            // Адрес меняется вместе с историей, но сайт остаётся тем же
            c => t.pass(&s, c),
        }
    }
}
impl Tab {
    fn pass(&self, s: &St, c: Cmd) { match &s.cur { Cur::Far(p) => { p.say(&Down::Cmd(c)); } Cur::Near(e, ..) => e.send(c), Cur::None => {} } }
    fn leave(&self, s: &mut St) { match std::mem::replace(&mut s.cur, Cur::None) { Cur::Far(p) => { s.old = Some(p.fonts.clone()); p.kill(); } Cur::Near(_, live, _) => live.store(false, Relaxed), Cur::None => {} } }
    fn near(self: &Arc<Tab>, s: &St, own: bool) -> Cur { let live = Arc::new(AtomicBool::new(true)); let (l, t) = (live.clone(), Arc::downgrade(self)); let e = Engine::start(s.o.clone(), s.w, s.h, move |e| if let (true, Some(t)) = (l.load(Relaxed), t.upgrade()) { (t.ev)(e); }); if !s.shown { e.send(Cmd::Show(false)); } Cur::Near(e, live, own) }
    /// Страница загружена: решает, какому процессу она достанется
    fn arrived(self: &Arc<Tab>, g: u64, referrer: Option<Url>, r: Result<Page, NetErr>, spare: Receiver<Option<Fresh>>) {
        let page = match r {
            Err(err) => return (self.ev)(Ev::Failed { url: Url::default(), err }),
            Ok(Page::Download { url, name, size }) => { (self.ev)(Ev::Download { url, name, size, referrer }); return (self.ev)(Ev::Done); }
            Ok(p) => p,
        };
        let Page::Doc { url, .. } = &page else { return }; let url = url.clone(); let k = key(&url);
        let same = matches!(&self.st.lock().unwrap().cur, Cur::Far(p) if p.site == k);
        let f = if same { None } else { spare.recv().ok().flatten().or_else(|| { let (o, w, h) = { let s = self.st.lock().unwrap(); (s.o.clone(), s.w, s.h) }; fresh(o, w, h) }) };
        let mut s = self.st.lock().unwrap(); if self.gen.load(Relaxed) != g { return; }
        if let Cur::Far(p) = &s.cur { if p.site == k { *p.given.lock().unwrap() = url; p.say(&Down::Cmd(Cmd::Given { referrer, page })); return; } }
        self.leave(&mut s);
        match f {
            Some(Fresh { jail, tx, rx }) => {
                let p = Proc::new(Some(jail), tx, &url); p.say(&Down::Cmd(Cmd::Opts(s.o.clone()))); p.say(&Down::Cmd(Cmd::Resize(s.w, s.h))); if !s.shown { p.say(&Down::Cmd(Cmd::Show(false))); } p.say(&Down::Cmd(Cmd::Given { referrer, page }));
                let t = Arc::downgrade(self); s.cur = Cur::Far(p.clone());
                let _ = std::thread::Builder::new().name("from-page".into()).stack_size(1 << 20).spawn(move || Tab::listen(t, p, rx));
            }
            None => { let warn = !std::mem::replace(&mut s.warned, true); s.cur = self.near(&s, false); self.pass(&s, Cmd::Given { referrer, page }); drop(s); if warn { (self.ev)(Ev::Say("Песочница не запустилась: страница открыта без неё".into())); } }
        }
    }
    fn listen(t: Weak<Tab>, p: Arc<Proc>, rx: Hd) {
        let mine = |t: &Tab| matches!(&t.st.lock().unwrap().cur, Cur::Far(c) if c.id == p.id);
        while let Some(m) = next(&rx) {
            let Some(t) = t.upgrade() else { break };
            let ok = p.hear(m, &|e| { if let Ev::Crashed = e { return p.kill(); } if !mine(&t) { return; } if let Ev::List(_) = e { t.st.lock().unwrap().old = None; } (t.ev)(e); }); if ok.is_none() || p.gone.load(Relaxed) { break; }
        }
        p.kill();
        // Процесс этой вкладки умер сам: показываем страницу о сбое
        if let Some(t) = t.upgrade() { let mut s = t.st.lock().unwrap(); if matches!(&s.cur, Cur::Far(c) if c.id == p.id) { t.leave(&mut s); drop(s); (t.ev)(Ev::Crashed); } }
    }
}
/// Номера работающих закрытых процессов, для проверок
pub fn pids() -> Vec<u32> { ALL.lock().unwrap().iter().filter_map(|p| p.upgrade()).filter_map(|p| p.jail.as_ref().map(|j| j.pid)).collect() }

#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Url { Url::parse(s).unwrap() }
    /// Захваченный процесс сайта evil.example пытается выдать себя за другой сайт
    #[test] fn hostile_process_gets_nothing() {
        let (tx, _rx) = channel(); let p = Proc::new(None, tx, &u("https://www.evil.example/page?x=1")); let bank = u("https://bank.example/"); let none = |_: Ev| panic!("событие прошло");
        net::set_doc_cookie(&bank, "secret=1"); bind::write("https://bank.example", 1, "k", "тайна"); idb::exec("https://bank.example".into(), "2", "db".into(), 0, "1".into(), "meta".into(), false, 0);
        assert_eq!(read::<String>(&p.call(Call::Cookies(bank.clone()))).unwrap(), ""); assert!(read::<Vec<(String, String)>>(&p.call(Call::Store("https://bank.example".into()))).unwrap().is_empty());
        assert!(matches!(read::<Ans>(&p.call(Call::Idb { origin: "https://bank.example".into(), op: "1".into(), name: "db".into(), id: 0, k: String::new(), v: String::new(), back: false, top: 0 })), Some(Ans::Undef)));
        p.hear(pack(&Up::SetCookie(bank.clone(), "secret=2".into()))[4..].to_vec(), &none).unwrap(); p.hear(pack(&Up::Write("https://bank.example".into(), 1, "k".into(), "x".into()))[4..].to_vec(), &none).unwrap();
        assert_eq!(net::doc_cookies(&bank), "secret=1"); assert_eq!(bind::stored("https://bank.example")[0].1, "тайна");
        // Чужая страница в запросе всегда рядом с настоящей главной, а с чужим сайтом cookies не отправляются
        for o in [None, Some(bank.clone())] { assert_eq!(p.who(&bank, o).unwrap().unwrap().host, "www.evil.example"); } assert!(p.who(&u("https://cdn.evil.example/"), None).unwrap().is_none());
        // Выход в домашнюю сеть и понижение до http
        assert!(p.who(&u("http://localhost/"), None).is_none() && p.who(&u("https://192.168.1.1/"), None).is_none() && p.who(&u("http://www.evil.example/"), None).is_none());
        assert!(matches!(read::<Result<Page, NetErr>>(&p.call(Call::Frame { url: bank.clone(), post: None, referrer: None, anc: vec![bank.clone()] })), Some(Err(NetErr::Blocked)))); assert!(matches!(read::<Result<Page, NetErr>>(&p.call(Call::Frame { url: bank.clone(), post: None, referrer: None, anc: vec![] })), Some(Err(NetErr::Blocked))));
        // Адресная строка, история, служебные адреса, чужой значок
        for e in [Ev::Commit { url: bank.clone(), title: String::new() }, Ev::Commit { url: u("https://www.evil.example/other"), title: String::new() }, Ev::Hist { url: bank.clone(), replace: true, idx: 0 }, Ev::Navigate { url: u("aska://do/x/clear-data"), post: None, replace: false }, Ev::Open(u("aska://settings"), false), Ev::Icon("bank.example".into(), None), Ev::Loading(bank.clone())] { assert!(p.check(e).is_none()); }
        assert!(p.check(Ev::Commit { url: u("https://www.evil.example/page?x=1#a"), title: String::new() }).is_some() && p.check(Ev::Hist { url: u("https://www.evil.example/two"), replace: false, idx: 1 }).is_some());
        // Мусор вместо сообщения и картинка, которой не было
        assert!(p.hear(vec![], &none).is_none() && p.hear(vec![LIST, 1, 2, 3], &none).is_none() && p.hear(vec![77, 0], &none).is_none()); p.hear(pack(&Up::Pix(5, None))[4..].to_vec(), &none).unwrap(); p.hear(pack(&Up::File(1, b"junk".to_vec()))[4..].to_vec(), &none).unwrap(); assert!(p.fonts.files.lock().unwrap().0.is_empty());
    }
}
