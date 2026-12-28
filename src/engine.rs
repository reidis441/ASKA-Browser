//! Поток движка: по одному на вкладку. Получает команды, отдаёт готовый display list.
use crate::css::{Env, Sheet};
use crate::js::{bind::Out, page::{Ask, Got, Page as Script}};
use crate::dom::*;
use crate::img::Img;
use crate::layout::ImgInfo;
use crate::net::{self, NetErr, Req};
use crate::pass::Sign;
use crate::paint::*;
use crate::style::Styler;
use crate::text::Fonts;
use crate::url::Url;
use crate::view::{absolutize, View};
#[path = "frame.rs"]
pub mod frame;
use frame::{Frame, Kid, Post};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::*;
use std::sync::{atomic::{AtomicU32, AtomicU8, Ordering::{Relaxed, SeqCst}}, Arc};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Opts { pub dark: bool, pub block: bool, pub images: bool, pub js: bool, /// видео в ряду на YouTube
    pub row: u8 }
#[derive(Clone, Debug)]
pub enum Key { Char(String), Back, Delete, Left, Right, Up, Down, Home, End, Enter, Tab, SelectAll, Escape, Paste(String), /// true — вырезать
    Copy(bool) }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mouse { Down, Up, Move, Leave }
pub enum Cmd {
    Load { url: Url, post: Option<(String, Vec<u8>)>, referrer: Option<Url>, allow_http: bool },
    /// Встроенная страница: HTML сгенерирован самим браузером
    Html { url: Url, html: String },
    /// Сообщение от фонового скрипта
    Work(u64, u32, String), /// файл страницы не загрузился, сети нет: не отдаст ли его Service Worker
    Miss(u64, Url, &'static str, Sender<Option<crate::js::work::Spare>>),
    /// Новости проигрывателя: документ, узел
    Media(u64, Id, crate::player::Tell), /// окно развёрнуто на весь экран или вернулось обратно
    Full(bool), /// вход, выбранный пользователем: адрес, которому он принадлежит, поле с курсором (без него — первое поле пароля)
    Fill { site: String, node: Option<Id>, user: String, pass: String },
    /// Новости WebSocket: документ, номер соединения
    Sock(u64, u32, crate::ws::Say),
    Resize(f32, f32), Opts(Opts), Click(Id), Choose(Id, usize), Key(Key), Blur, Stop, Quit,
    /// Мышь на странице со скриптами: координаты окна страницы, кнопка, клавиши (1 ctrl, 2 shift, 4 alt, 16 — кнопка нажата), число щелчков
    Mouse(Mouse, f32, f32, u8, u8, u32),
    /// Нажатие для страницы со скриптами; act — что сделать в поле ввода, если страница не против
    Press { vk: u16, key: String, code: String, m: u8, rep: bool, act: Option<Key> }, Release { vk: u16, key: String, code: String, m: u8 },
    Scroll(f32), Show(bool), /// колесо над прокручиваемым блоком
    Wheel(Id, f32, f32), /// то же для страницы, которая слушает колесо: место, сдвиг, клавиши
    Roll(f32, f32, f32, f32, u8), /// переход по истории внутри страницы
    Pop(Url, u32), Hash(Url), /// готовая страница, загруженная главным процессом; значок сайта, который нужно распаковать
    Given { referrer: Option<Url>, page: Page }, Icon(Url), /// вопрос к странице из examples/shot.rs; по каналу в закрытый процесс не передаётся
    Eval(String),
    /// сообщение встроенной страницы, сообщение от другого окна, страница далеко за краем экрана, документ из srcdoc
    Kid(u64, u32, Box<Ev>), Post(Post), Far(bool), Inner { url: Url, base: Url, html: String, csp: Vec<String> },
    Main(u64, std::result::Result<Page, NetErr>), Css(u64, String, std::result::Result<net::Body, NetErr>), Pic(u64, String, Option<Pic>), Font(u64, String, Option<Vec<u8>>), Net(u64, u32, Got), /// сработал точный будильник
    Beat,
}
pub enum Pic { Raster(Img), Svg(String) }
pub enum Page { Doc { url: Url, status: u32, ctype: String, csp: Vec<String>, body: Vec<u8> }, Download { url: Url, name: Option<String>, size: Option<u64> } }
pub enum Ev {
    Loading(Url), Commit { url: Url, title: String }, List(Arc<List>), Done, Failed { url: Url, err: NetErr }, Download { url: Url, name: Option<String>, size: Option<u64>, referrer: Option<Url> },
    Navigate { url: Url, post: Option<(String, Vec<u8>)>, replace: bool }, Menu { node: Id, items: Vec<String>, sel: usize }, Focus(bool), /// страница забрала нажатие себе; колесо, от которого она отказалась
    Held, Roll(f32, f32), Blocked(u32), Copy(String), Crashed,
    /// Просьбы скриптов. Unkey — страница не обработала клавишу, действует обычное поведение
    Title(String), Hist { url: Url, replace: bool, idx: u32 }, Go(i32), Scroll(f32, bool), Open(Url, bool), Say(String), Unkey(u16, u8), /// сообщение другому окну; переход всей вкладки из встроенной страницы
    Post(Post), Top(Url, Option<(String, Vec<u8>)>), /// значок сайта; пиксели картинки из списка рисования
    Icon(String, Option<crate::img::Pixels>), Pix(u64, Option<crate::img::Pixels>), /// кадр видео; страница просит весь экран или возвращает его
    Film(u64, Arc<crate::mf::Pic>), Full(bool), /// вход на сайт: для менеджера паролей
    Sign(crate::pass::Sign), /// событие чужой встроенной страницы, содержание которого этой странице знать не положено: вид и номер, под которым оно лежит у главного процесса
    Seal(u8, u32),
}

pub struct Engine { pub tx: Sender<Cmd>, stop: Arc<AtomicU8>, /// сколько просьб открыть страницу ещё в очереди
    pages: Arc<AtomicU32>, /// вкладка, страницы которой живут в закрытых процессах
    far: Option<crate::host::Host>, /// встроенная страница чужого сайта: работает в своём процессе, здесь только её номер
    kid: Option<u32> }
impl Engine {
    pub fn start(o: Opts, w: f32, h: f32, ev: impl Fn(Ev) + Send + Sync + 'static) -> Engine { Engine::make(o, w, h, None, ev) }
    /// То же, но каждая страница работает в закрытом процессе; exe — программа, которая умеет им быть
    pub fn closed(o: Opts, w: f32, h: f32, ev: impl Fn(Ev) + Send + Sync + 'static) -> Engine { Engine { tx: channel().0, stop: Default::default(), pages: Default::default(), far: Some(crate::host::Host::new(o, w, h, Arc::new(ev))), kid: None } }
    /// Номер закрытого процесса текущей страницы
    pub fn pid(&self) -> Option<u32> { self.far.as_ref()?.pid() }
    /// Движок закрытого процесса: главная страница вкладки или чужая встроенная
    pub fn inner(o: Opts, w: f32, h: f32, frame: Option<Frame>, ev: impl Fn(Ev) + Send + Sync + 'static) -> Engine { Engine::make(o, w, h, frame, ev) }
    pub(crate) fn away(id: u32) -> Engine { Engine { tx: channel().0, stop: Default::default(), pages: Default::default(), far: None, kid: Some(id) } }
    fn make(o: Opts, w: f32, h: f32, frame: Option<Frame>, ev: impl Fn(Ev) + Send + Sync + 'static) -> Engine {
        let (tx, rx) = channel();
        let t2 = tx.clone(); let stop = Arc::new(AtomicU8::new(0)); let s2 = stop.clone(); let pages = Arc::new(AtomicU32::new(0)); let p2 = pages.clone();
        let ev = Arc::new(ev);
        // Большой стек только резервируется; память выделяется по мере использования.
        let _ = std::thread::Builder::new().name("engine".into()).stack_size(64 << 20).spawn(move || {
            let e2 = ev.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || { if let Ok(f) = Fonts::new() { let view = Rc::new(RefCell::new(View::new(f, Env { vw: w, vh: h, dark: o.dark, js: false }))); Run { tx: t2, ev: e2, view, o, vw: w, vh: h, gen: 0, night: u64::MAX, id: 0, doc: None, blocked: 0, referrer: None, hidden: false, stop: s2, pages: p2, eaten: false, mods: 0, thumb: None, moved: None, sized: None, stir: Instant::now(), more: false, clicks: 1, frame, key: None, grab: None, over: None, menu: None, at: (-1.0, -1.0), veil: false, far: false, tidy: None, sign: Default::default() }.run(rx); } }));
            if r.is_err() { ev(Ev::Crashed); }
        });
        Engine { tx, stop, pages, far: None, kid: None }
    }
    /// Уход со страницы не ждёт зациклившийся скрипт
    pub fn send(&self, c: Cmd) { if let Some(k) = self.kid { if let Some(g) = crate::guest::get() { g.to_kid(k, c); } return; } if let Some(r) = &self.far { return r.send(c); } if crate::guest::is_page(&c) { self.pages.fetch_add(1, SeqCst); let _ = self.stop.compare_exchange(0, 1, SeqCst, SeqCst); } let _ = self.tx.send(c); }
}
impl Drop for Engine { fn drop(&mut self) { if let (Some(k), Some(g)) = (self.kid, crate::guest::get()) { g.end_kid(k); } self.stop.store(2, Relaxed); let _ = self.tx.send(Cmd::Quit); } }

struct Doc {
    id: u64, url: Url, base: Url, dom: Dom, page: Option<Box<Script>>, dead: bool, born: Instant, deadline: Instant, shown: bool, dirty: bool, seen: u64, asap: bool, last: Instant, cost: Duration, frame: Instant, wait_img: usize,
    focus: Option<Focus>, active: Option<Id>, before: String, title: String, scroll: f32, scrolled: bool, done: bool, /// нарисована после выполнения всех скриптов разметки
    calm: bool, later: Vec<(String, f32)>, /// плавная прокрутка вложенного блока
    glide: Option<(Id, f32, f32)>, rolled: Vec<Id>, /// встроенные страницы, версия документа, для которой они собраны, и те, до которых уже докрутили
    /// идут анимации: 1 — только бесконечные, 2 — есть переходы
    anim: u8, workers: HashMap<u32, crate::js::work::Worker>, lone: Option<Option<crate::js::work::Lone>>, socks: HashMap<u32, crate::ws::Sock>, kids: Vec<Kid>, fver: u64, near: std::collections::HashSet<Id>, list: Option<Arc<List>>, policy: crate::js::bind::Csp, csp: Vec<String>,
}

struct Run<F: Fn(Ev) + Send + Sync + 'static> { tx: Sender<Cmd>, ev: Arc<F>, view: Rc<RefCell<View>>, o: Opts, vw: f32, vh: f32, gen: u64, /// номер загрузки, которую вместо сети отдал Service Worker
    night: u64, id: u64, doc: Option<Doc>, blocked: u32, referrer: Option<Url>, hidden: bool, stop: Arc<AtomicU8>, pages: Arc<AtomicU32>, eaten: bool, /// Ctrl, Shift и Alt при последнем нажатии
    mods: u8, /// ползунок range, который сейчас тащат, и его значение до нажатия
    thumb: Option<(Id, String)>, moved: Option<(Mouse, f32, f32, u8)>, sized: Option<(f32, f32)>, /// когда в последний раз что-то делал человек
    stir: Instant, more: bool, clicks: u32, frame: Option<Frame>, /// встроенная страница с клавиатурой, с нажатой кнопкой мыши, под курсором, с открытым списком
    key: Option<u32>, grab: Option<u32>, over: Option<u32>, menu: Option<u32>, at: (f32, f32), veil: bool, far: bool, /// когда убрать за затихшей страницей
    tidy: Option<Instant>, /// что уже рассказано о входе: поле с курсором, видно ли поле пароля, отправленное
    sign: (Option<Id>, Option<bool>, Option<(String, String)>) }

impl<F: Fn(Ev) + Send + Sync + 'static> Run<F> {
    fn run(&mut self, rx: Receiver<Cmd>) {
        // Обычное ожидание в Windows идёт шагами по 15,6 мс, и анимации теряли каждый второй кадр. Точно умеет спать только отдельный поток; он появляется с первой анимацией
        let mut bell: Option<std::sync::mpsc::Sender<Instant>> = None; let mut rung: Option<Instant> = None;
        loop {
            let mut wait = self.wait();
            if !wait.is_zero() && wait < Duration::from_millis(25) && !self.hidden {
                let now = Instant::now(); let at = now + wait; if rung.is_none_or(|r| r > at || r <= now) { let b = bell.get_or_insert_with(|| { let (b, q) = std::sync::mpsc::channel::<Instant>(); let tx = self.tx.clone(); let _ = std::thread::Builder::new().stack_size(64 << 10).spawn(move || while let Ok(at) = q.recv() { std::thread::sleep(at.saturating_duration_since(Instant::now())); if tx.send(Cmd::Beat).is_err() { break; } }); b }); if b.send(at).is_ok() { rung = Some(at); } } wait += Duration::from_millis(20);
            }
            let c = if wait.is_zero() { match rx.try_recv() { Ok(c) => Some(c), Err(TryRecvError::Empty) => None, Err(_) => return } } else { match rx.recv_timeout(wait) { Ok(c) => Some(c), Err(RecvTimeoutError::Timeout) => None, Err(_) => return } };
            // Очередь разбирается не дольше десятка миллисекунд подряд: иначе под потоком событий до рисования дело не дойдёт
            if matches!(c, Some(Cmd::Beat)) { rung = None; }
            if let Some(c) = c { let t = Instant::now(); if matches!(c, Cmd::Mouse(..) | Cmd::Scroll(_) | Cmd::Wheel { .. } | Cmd::Resize(..) | Cmd::Press { .. }) { self.stir = t; } if !self.cmd(c) { return; } while t.elapsed() < Duration::from_millis(10) { let Ok(c) = rx.try_recv() else { break }; if !self.cmd(c) { return; } } }
            self.work();
        }
    }
    /// Когда рисовать: None — нечего
    fn due(&self) -> Option<Instant> {
        let d = self.doc.as_ref()?; let now = Instant::now();
        if !d.shown { return Some(if self.view.borrow().css.pending() > 0 { d.deadline } else if d.page.as_ref().is_some_and(|p| p.stage == 0) { d.deadline.min(d.born + Duration::from_millis(700)) } else { now }); }
        if (d.glide.is_some() || self.sliding()) && !self.hidden { return Some(d.last + Duration::from_millis(12).max(d.cost)); }
        if self.hidden { return (d.anim == 2).then(|| d.last + Duration::from_secs(1)); }
        let anim = (d.anim > 0).then(|| d.last + if d.anim == 2 { Duration::from_millis(14).max(d.cost * 2) } else { /* бесконечное украшение не должно занимать процессор */ Duration::from_millis(32).max((d.cost * 8).min(Duration::from_millis(120))) }); if !d.dirty { return anim; }
        Some(if d.asap { now } else { let t = d.last + if d.page.is_some() { /* под мышью и клавишами ответ нужен к ближайшему кадру экрана */ (d.cost * 2).max(Duration::from_millis(if self.stir.elapsed() < Duration::from_millis(120) { 6 } else { 16 })) } else { (d.cost * 4).max(Duration::from_millis(60)) }; anim.map_or(t, |a| a.min(t)) })
    }
    fn wait(&self) -> Duration {
        if self.more || self.moved.is_some() || self.sized.is_some() || self.doc.as_ref().is_some_and(|d| !d.rolled.is_empty() && d.page.is_some()) { return Duration::ZERO; }
        let now = Instant::now(); let mut t = self.tidy.unwrap_or(now + Duration::from_secs(3600)); if let Some(x) = self.due() { t = t.min(x); }
        if let Some(d) = &self.doc { if let Some(p) = &d.page { if let Some(x) = p.next_timer() { t = t.min(if self.hidden { x.max(d.frame + Duration::from_secs(1)) } else { x }); } if d.shown && !self.hidden && !p.vm.host.raf.is_empty() { t = t.min(d.frame + Duration::from_millis(16)); } if p.stage < 3 { t = t.min(now + Duration::from_millis(250)); } } if self.waiting() { t = t.min(now + Duration::from_millis(500)); } }
        t.saturating_duration_since(now)
    }
    fn work(&mut self) {
        self.more = false; self.fit(); self.moves(); self.css();
        if self.doc.as_ref().is_some_and(|d| d.page.is_some()) {
            let t0 = Instant::now();
            loop { let (css, rest) = { let Some(d) = &self.doc else { break }; let c = self.view.borrow().css.pending() == 0 || Instant::now() >= d.deadline; (c, c && d.wait_img == 0 && d.shown && (!d.dirty || self.hidden || d.calm)) }; let _p = crate::perf("шаг"); if self.js(|p| p.step(css, rest)) != Some(true) { break; } self.css(); if t0.elapsed() > Duration::from_millis(12) { self.more = true; break; } }
            let now = Instant::now(); let hidden = self.hidden; let slow = hidden && self.doc.as_ref().is_some_and(|d| now < d.frame + Duration::from_secs(1));
            if !slow && self.doc.as_ref().and_then(|d| d.page.as_ref()).and_then(|p| p.next_timer()).is_some_and(|t| t <= now) { { let _p = crate::perf("таймеры"); self.js(|p| p.timers(now)); } if hidden { if let Some(d) = &mut self.doc { d.frame = now; } } }
            if !hidden && self.doc.as_ref().is_some_and(|d| d.shown && now >= d.frame + Duration::from_millis(16) && d.page.as_ref().is_some_and(|p| !p.vm.host.raf.is_empty())) { if let Some(d) = &mut self.doc { d.frame = now; } { let _p = crate::perf("кадр скрипта"); self.js(|p| p.frame()); } }
            if self.doc.as_mut().is_some_and(|d| std::mem::take(&mut d.scrolled)) { self.js(|p| { p.fire_up(0, "scroll"); p.js("watchers", &[]); }); }
            let l = self.doc.as_mut().map(|d| std::mem::take(&mut d.rolled)).unwrap_or_default(); if !l.is_empty() { self.js(|p| { for n in l { p.fire(n, "scroll"); } p.js("watchers", &[]); }); }
            self.css();
        }
        if self.due().is_some_and(|t| Instant::now() >= t) { if self.hidden && self.doc.as_ref().is_some_and(|d| d.shown) { if let Some(d) = &mut self.doc { let mut v = self.view.borrow_mut(); v.tick(&d.dom); d.anim = v.busy(&d.dom, d.scroll); d.last = Instant::now(); } self.moved_events(); } else { self.render(); } }
        if self.doc.as_ref().is_some_and(|d| d.shown) { self.frames(); self.patience(); }
        if !self.more && self.tidy.is_none() && self.stir.elapsed() > Duration::from_millis(400) && self.doc.as_ref().is_some_and(|d| d.shown && d.done && !d.dirty && d.page.as_ref().is_some_and(|p| p.vm.ripe() && p.next_timer().is_none_or(|t| t > Instant::now() + Duration::from_millis(60)) && (self.hidden || p.vm.host.raf.is_empty()))) { { let _p = crate::perf("уборка"); self.js(|p| p.vm.gc()); } }
        if !self.more && self.tidy.is_some_and(|t| Instant::now() >= t) { if self.stir.elapsed() < Duration::from_millis(400) { self.tidy = Some(Instant::now() + Duration::from_millis(400)); } else { self.tidy = None; let _p = crate::perf("уборка2"); self.js(|p| p.vm.tidy()); } }
        if let Some(d) = &mut self.doc { if d.shown && (!d.dirty || self.hidden || d.calm) && d.wait_img == 0 && !d.done && self.view.borrow().css.pending() == 0 && d.page.as_ref().is_none_or(|p| p.stage == 3) { d.done = true; self.tidy = Some(Instant::now() + Duration::from_secs(1)); (self.ev)(Ev::Done); self.signs(); } }
    }
    fn cmd(&mut self, c: Cmd) -> bool {
        let Some(c) = self.pass(c) else { return true };
        // Пока окно тянут за край, размеры приходят чаще, чем страница успевает перестроиться: нужен только последний
        // Ждать его незачем только вводу; ответы сети, картинки и встроенные страницы подождут
        if match &c { Cmd::Mouse(k, ..) => matches!(k, Mouse::Down | Mouse::Up), Cmd::Eval(s) => !s.is_empty(), Cmd::Press { .. } | Cmd::Release { .. } | Cmd::Key(_) | Cmd::Click(_) | Cmd::Choose(..) | Cmd::Wheel(..) | Cmd::Roll(..) | Cmd::Pop(..) | Cmd::Hash(_) | Cmd::Fill { .. } | Cmd::Full(_) | Cmd::Show(_) => true, _ => false } { self.fit(); }
        match c {
            Cmd::Kid(g, id, e) => if self.doc.as_ref().is_some_and(|d| d.id == g) { self.kid(id, *e); }, Cmd::Post(p) => self.route(p),
            Cmd::Inner { url, base, html, csp } => { self.gen += 1; (self.ev)(Ev::Loading(url.clone())); let html = if base != url { format!("<base href=\"{}\">{html}", esc(&base.to_string())) } else { html }; self.start(url, html, csp); }
            Cmd::Quit => return false,
            Cmd::Eval(s) => { let r = self.js(|p| { let mut o = String::new(); p.enter(|vm| { o = match vm.eval(&s, "eval").and_then(|v| vm.string(&v)) { Ok(s) => s, Err(e) => vm.describe(&e) }; }); o }); (self.ev)(Ev::Say(r.unwrap_or_default())); self.now(); }
            Cmd::Given { referrer, page } => { self.gen += 1; self.calm(); self.referrer = referrer; return self.cmd(Cmd::Main(self.gen, Ok(page))); }
            Cmd::Icon(u) => { let ev = self.ev.clone(); net::spawn(move || { let i = u.join("/favicon.ico").and_then(|f| net::sub(&Req { url: f, referrer: Some(u.clone()), top: Some(u.clone()), accept: "image/*", ..Default::default() }, 512 << 10).ok()).filter(|b| b.2.len() > 60).and_then(|b| Img::new(b.2.clone())).and_then(|i| i.decode(64, 64)).filter(|p| p.w <= 256 && p.h <= 256); ev(Ev::Icon(u.host, i)); }); }
            Cmd::Load { url, post, referrer, allow_http } => {
                self.gen += 1; self.calm();
                let (g, tx) = (self.gen, self.tx.clone());
                (self.ev)(Ev::Loading(url.clone()));
                self.referrer = referrer.clone(); let anc = self.frame.as_ref().map(|f| f.anc.clone()).unwrap_or_default(); let (top, outer) = (anc.first().cloned(), anc.last().cloned());
                net::spawn(move || { let r = load(anc, Req { url, post, referrer, top, outer, accept: "text/html,application/xhtml+xml,image/avif,image/webp,*/*;q=0.8", allow_http, ..Default::default() }); let _ = tx.send(Cmd::Main(g, r)); });
            }
            Cmd::Html { url, html } => {
                self.calm();
                // Обновление той же встроенной страницы (например, прогресс загрузок) не теряет фокус ввода
                let keep = self.doc.as_ref().filter(|d| d.url.without_fragment() == url.without_fragment()).and_then(|d| d.focus.as_ref()).is_some();
                if keep { return true; }
                self.gen += 1; self.start(url, html, vec![]);
            }
            Cmd::Stop => { self.gen += 1; self.calm(); if let Some(d) = &mut self.doc { for f in self.view.borrow_mut().css.files.values_mut() { if f.is_none() { *f = Some(None); } } d.wait_img = 0; d.dirty = true; if let Some(p) = &mut d.page { p.halt(); } } (self.ev)(Ev::Done); }
            Cmd::Main(g, Ok(Page::Doc { url, status: 0, .. })) if g == self.gen => {
                self.night = g; let (tx, block) = (self.tx.clone(), self.o.block); net::spawn(move || { let r = crate::js::work::Lone::new(&url, block).and_then(|l| l.ask(&url, "document").recv_timeout(Duration::from_secs(20)).ok().flatten()); let get = |h: &[(String, String)], n: &str| h.iter().filter(|x| x.0 == n).map(|x| x.1.clone()).collect::<Vec<_>>();
                    let _ = tx.send(Cmd::Main(g, r.map(|(_, h, body)| Page::Doc { url, status: 200, ctype: get(&h, "content-type").pop().unwrap_or_default(), csp: get(&h, "content-security-policy"), body }).ok_or(NetErr::Offline))); });
            }
            Cmd::Main(g, r) if g == self.gen => match r {
                Ok(Page::Doc { url, ctype, body, csp, .. }) => {
                    let main = ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase(); let mut page = false;
                    let html = if main.starts_with("image/") && main != "image/svg+xml" { format!("<title>{}</title><body style='margin:0;background:#0b0c10;height:100vh;display:flex;align-items:center;justify-content:center'><img src='{}' style='max-width:100%;max-height:100vh'>", esc(&url.path), esc(&url.to_string())) }
                        else { let t = decode(&body, &ctype); if matches!(main.as_str(), "text/html" | "application/xhtml+xml" | "" | "image/svg+xml") || (main != "text/plain" && t.trim_start().starts_with("<!")) { page = matches!(main.as_str(), "text/html" | "application/xhtml+xml"); t } else { format!("<title>{}</title><pre style='white-space:pre-wrap;overflow-wrap:break-word;margin:16px'>{}</pre>", esc(&url.path), esc(&t)) } };
                    let csp = if page { csp } else { vec!["script-src 'none'".into()] }; self.start(url, html, csp);
                }
                Ok(Page::Download { url, name, size }) => { let r = self.referrer.clone(); (self.ev)(Ev::Download { url, name, size, referrer: r }); (self.ev)(Ev::Done); }
                Err(e) => { let url = Url::default(); (self.ev)(Ev::Failed { url, err: e }); }
            },
            Cmd::Css(g, u, r) => if let Some(d) = self.doc.as_mut().filter(|d| d.id == g) {
                let s = r.ok().and_then(|b| { let ct = b.1.iter().find(|h| h.0 == "content-type").map(|h| h.1.as_str()).unwrap_or(""); (ct.is_empty() || ct.contains("css") || ct.contains("plain")).then(|| { let mut s = Sheet::parse(&absolutize(&decode(&b.2, ct), &b.0)); s.imports = s.imports.iter().filter_map(|i| b.0.join(i)).map(|u| u.to_string()).collect(); Rc::new(s) }) });
                { let c = &mut self.view.borrow_mut().css; c.files.insert(u, Some(s)); c.again = true; } d.dirty = true;
            },
            Cmd::Pic(g, u, p) => if let Some(d) = self.doc.as_mut().filter(|d| d.id == g) {
                d.wait_img = d.wait_img.saturating_sub(1); let mut v = self.view.borrow_mut();
                let info = match p {
                    Some(Pic::Raster(i)) => { let r = ImgInfo { w: i.w as f32, h: i.h as f32, svg: None }; v.data.insert(u.clone(), Arc::new(i)); Some(r) }
                    Some(Pic::Svg(s)) => {
                        let dom = crate::html::parse(&s);
                        dom.find_tag(0, "svg").map(|n| {
                            let mut st = Styler::new(Env { vw: 300.0, vh: 150.0, dark: self.o.dark, js: false });
                            for x in dom.descendants(n) { if dom.tag(x) == "style" { st.add(&Sheet::parse(&dom.text_of(x)), 1); } }
                            let f = &v.fonts;
                            let ss = st.compute(&dom, &|l| f.resolve(l));
                            let v = crate::svg::from_dom(&dom, n, &ss);
                            let r = v.ratio();
                            let (w, h) = match (v.w, v.h, v.vb) { (Some(w), Some(h), _) => (w, h), (Some(w), None, _) => (w, w / r), (None, Some(h), _) => (h * r, h), (_, _, Some(b)) => (b[2], b[3]), _ => (300.0, 150.0) };
                            ImgInfo { w, h, svg: Some(Rc::new(v)) }
                        })
                    }
                    None => None,
                };
                if let Some(p) = &mut d.page { p.pics.insert(u.clone(), info.is_some()); }
                v.images.insert(u, info); v.relay();
                d.dirty = true;
            },
            Cmd::Beat => {}
            Cmd::Font(g, u, f) => if let Some(d) = self.doc.as_mut().filter(|d| d.id == g) { d.wait_img = d.wait_img.saturating_sub(1); if self.view.borrow_mut().font(&u, f) { d.dirty = true; } },
            Cmd::Miss(g, u, dest, tx) => if let Some(d) = self.doc.as_mut().filter(|d| d.id == g) { let third = self.frame.as_ref().is_some_and(|f| f.third(&d.url)); let block = self.o.block; if let Some(l) = d.lone.get_or_insert_with(|| if third { None } else { crate::js::work::Lone::new(&d.url, block) }) { let rx = l.ask(&u, dest); net::spawn(move || { let _ = tx.send(rx.recv_timeout(Duration::from_secs(15)).ok().flatten()); }); } },
            Cmd::Work(g, n, s) => if let Some(d) = self.doc.as_mut().filter(|d| d.id == g) { if s == "X" { d.workers.remove(&n); self.js(|p| p.told(n, &s)); } else if d.workers.contains_key(&n) || s.starts_with('E') { self.js(|p| p.told(n, &s)); } },
            Cmd::Media(g, n, t) => self.told(g, n, t), Cmd::Full(on) => if !on { self.js(|p| p.js("unfull", &[])); self.tell(|| Cmd::Full(false)); self.now(); },
            Cmd::Sock(g, n, s) => if let Some(d) = self.doc.as_mut().filter(|d| d.id == g) { if let crate::ws::Say::Close(..) = s { d.socks.remove(&n); } else if let Some(k) = d.socks.get(&n) { k.took(&s); } else { return true; } self.js(|p| p.sock(n, s)); },
            Cmd::Net(g, n, r) => if self.doc.as_ref().is_some_and(|d| d.id == g) { { let _p = crate::perf("ответ сети"); self.js(|p| p.answer(n, r)); } },
            Cmd::Resize(w, h) => self.sized = Some((w, h)),
            Cmd::Opts(o) => { if o != self.o { self.tell(|| Cmd::Opts(o.clone())); self.o = o; self.env(); self.now(); } }
            Cmd::Fill { site, node, user, pass } => self.fill(&site, node, &user, &pass),
            Cmd::Click(n) => { if self.doc.as_ref().is_some_and(|d| (n as usize) < d.dom.nodes.len() && !editable(&d.dom, n)) { self.sent(); } self.click(n); self.changed(); }
            Cmd::Choose(n, i) => { if self.doc.as_ref().is_none_or(|d| n as usize >= d.dom.nodes.len()) { return true; } self.js(|p| { let t = p.node(Some(n)); p.js("keep", &[t]); }); if let Some(d) = &mut self.doc { if n as usize >= d.dom.nodes.len() { return true; } let ops: Vec<Id> = d.dom.descendants(n).into_iter().filter(|&o| d.dom.tag(o) == "option").collect(); for (k, o) in ops.iter().enumerate() { d.dom.set_attr(*o, "selected", (k == i).then_some("")); } self.js(|p| { p.fire_up(n, "input"); p.fire_up(n, "change"); }); self.now(); } },
            Cmd::Key(k) => { if let (Key::Char(_), true) = (&k, self.eaten) { return true; } if let Key::Enter = k { self.sent(); } self.key(k); }
            Cmd::Press { vk, key, code, m, rep, act } => { self.mods = m; self.moves(); if let Some(Key::Enter) = act { self.sent(); } let ok = self.js(|p| p.key("keydown", &key, &code, vk as u32, m, rep)).unwrap_or(true); self.eaten = !ok; if ok { let edit = self.doc.as_ref().is_some_and(|d| d.focus.is_some()); match act { Some(a) if edit => self.key(a), _ if !edit => (self.ev)(Ev::Unkey(vk, m)), _ => {} } } self.now(); }
            Cmd::Release { vk, key, code, m } => { self.js(|p| p.key("keyup", &key, &code, vk as u32, m, false)); self.changed(); }
            Cmd::Mouse(k @ (Mouse::Move | Mouse::Leave), x, y, _, m, _) => self.moved = Some((k, x, y, m)),
            Cmd::Mouse(k, x, y, b, m, n) => { self.moves(); if k == Mouse::Up && b == 0 { self.sent(); } if self.mouse(k, x, y, b, m, n) { return true; } if self.frame.is_some() && k == Mouse::Up && self.doc.as_ref().is_some_and(|d| d.page.is_none()) { self.plain(x, y, b, m); return true; } if k == Mouse::Down { self.clicks = n; let h = self.doc.as_ref().and_then(|d| d.dom.chain[0].first().copied()); self.turn(1, h); } else { self.turn(1, None); } let dbl = k == Mouse::Up && self.clicks == 2; let ok = self.js(|p| { let r = p.mouse(if k == Mouse::Down { "down" } else { "up" }, x, y, b, m); if dbl { p.mouse("dbl", x, y, b, m); } r }); if k == Mouse::Down && ok == Some(false) { (self.ev)(Ev::Held); } if b == 0 { self.pull(k, x, ok != Some(false), y); } self.now(); }
            Cmd::Scroll(y) => if let Some(d) = &mut self.doc { if d.scroll != y { d.scroll = y; d.anim = self.view.borrow_mut().busy(&d.dom, y); d.scrolled = d.page.as_ref().is_some_and(|p| p.hears(&["scroll"]) || p.watching()); } if d.later.iter().any(|x| x.1 < y + self.vh * 3.0) { let v = self.lazy(vec![]); for u in v { self.picture(u); } } self.near(); self.films(); },
            Cmd::Wheel(n, dx, dy) => if !self.wheel(n, dx, dy) { if let Some(d) = &mut self.doc { if let Some(s) = ((n as usize) < d.dom.nodes.len()).then(|| self.view.borrow_mut().scroller(&d.dom, n)).flatten() { let (x, y) = match d.glide { Some((m, x, y)) if m == n => (x, y), _ => (s[0], s[1]) }; d.glide = Some((n, (x + dx).clamp(0.0, s[2]), (y + dy).clamp(0.0, s[3]))); } } },
            Cmd::Roll(x, y, dx, dy, m) => { self.moves(); let l = self.doc.as_ref().and_then(|d| d.list.clone().map(|l| (l, d.scroll))); let block = l.as_ref().is_some_and(|l| l.0.grabbed(x, y, l.1)); let ok = self.js(|p| p.wheel(x, y, dx, dy, m)).unwrap_or(true);
                if block && ok { match l.and_then(|(l, sy)| l.area(x, y, sy, dx, dy).map(|a| a.node)) { Some(n) => { let _ = self.tx.send(Cmd::Wheel(n, dx, dy)); (self.ev)(Ev::Roll(0.0, 0.0)) } None => (self.ev)(Ev::Roll(dx, dy)) } } else if block { (self.ev)(Ev::Roll(0.0, 0.0)) } self.now(); }
            Cmd::Far(f) => { self.far = f; self.hidden = f || self.veil; self.films(); if f { self.tidy = Some(Instant::now() + Duration::from_secs(3)); } if !f { self.now(); } }
            Cmd::Show(on) => { if self.veil == on { self.veil = !on; self.hidden = self.veil || self.far; if !on { self.tidy = Some(Instant::now() + Duration::from_secs(3)); } self.films(); self.tell(|| Cmd::Show(on)); self.js(|p| { p.js("show", &[crate::js::vm::Value::Bool(on)]); }); if on { self.now(); } } }
            Cmd::Pop(u, i) => { if let Some(d) = &mut self.doc { let old = std::mem::replace(&mut d.url, u.clone()); self.js(|p| { p.vm.host.url = u.clone(); p.js("pop", &[crate::js::vm::Value::Num(i as f64), crate::js::vm::Value::s(&old.to_string()), crate::js::vm::Value::s(&u.to_string())]); }); } self.now(); }
            Cmd::Hash(u) => { if let (Some(d), Some(f)) = (&mut self.doc, u.fragment.as_ref().map(|f| crate::url::percent_decode(f))) { if let Some(n) = d.dom.descendants(0).into_iter().find(|&n| d.dom.attr(n, "id") == Some(&f)) { d.rolled.extend(self.view.borrow_mut().reveal(&d.dom, n, 0.0)); } } self.js(|p| { p.js("hash", &[crate::js::vm::Value::s(&u.to_string())]); }); self.now(); }
            Cmd::Blur => { if self.blur() { (self.ev)(Ev::Focus(false)); self.now(); } }
            _ => {}
        }
        true
    }
    fn now(&mut self) { if let Some(d) = &mut self.doc { d.dirty = true; d.asap = true; } }
    fn changed(&mut self) { if self.doc.as_ref().is_some_and(|d| d.dirty) { self.now(); } }
    /// Последний из накопившихся размеров окна
    fn fit(&mut self) { if let Some((w, h)) = self.sized.take() { if (w, h) != (self.vw, self.vh) { self.vw = w; self.vh = h; self.env(); self.js(|p| { { let _p = crate::perf("resize"); p.js("fire", &[crate::js::vm::Value::Null, crate::js::vm::Value::s("resize")]); } let _p = crate::perf("наблюдатели"); p.js("watchers", &[]); }); self.now(); } } }
    /// Последнее из накопившихся движений мыши
    fn moves(&mut self) { if let Some((k, x, y, m)) = self.moved.take() { let _p = crate::perf("мышь"); self.mouse(k, x, y, 0, m, 1); self.over(k == Mouse::Move, x, y); self.js(|p| { p.mouse(if k == Mouse::Move { "move" } else { "leave" }, x, y, 0, m); }); if k == Mouse::Move { self.pull(k, x, true, y); } } }
    /// Ползунок range: нажатие ставит его под курсор, движение тащит
    fn pull(&mut self, k: Mouse, x: f32, free: bool, y: f32) {
        let Some(d) = &mut self.doc else { return };
        if k == Mouse::Up { if let Some((n, old)) = self.thumb.take() { if value(&d.dom, n) != old { self.js(|p| { p.fire_up(n, "change"); }); } } return; }
        if k == Mouse::Down { self.thumb = d.dom.chain[0].first().copied().filter(|&n| free && d.dom.tag(n) == "input" && d.dom.attr(n, "type").is_some_and(|t| t.eq_ignore_ascii_case("range")) && d.dom.attr(n, "disabled").is_none()).map(|n| (n, value(&d.dom, n))); }
        let Some(n) = self.thumb.as_ref().map(|t| t.0) else { return }; let Some((r, fixed)) = self.view.borrow_mut().rect(&d.dom, n) else { return };
        let (a, z, st, was) = d.dom.range(n); let up = r.h > r.w * 1.5; let len = if up { r.h } else { r.w }; let s = 16f32.min(len); let at = if up { r.y + r.h - y - if fixed { 0.0 } else { d.scroll } } else { x - r.x };
        let p = ((at - s / 2.0) / (len - s).max(1.0)).clamp(0.0, 1.0); let mut v = a + (z - a) * p; if st > 0.0 { v = a + ((v - a) / st).round() * st; if v > z + st * 0.001 { v -= st; } } let v = (v as f64 * 1e5).round() / 1e5;
        if (v as f32 - was).abs() < 1e-5 && d.dom.attr(n, "value").is_some() { return; } let v = v.to_string(); d.dom.set_attr(n, "value", Some(&v)); self.js(|p| { p.input(n, None, "insertReplacementText"); });
    }
    /// :hover — узел под курсором и его предки
    fn over(&mut self, on: bool, x: f32, y: f32) { let Some(d) = &mut self.doc else { return }; let mut v = self.view.borrow_mut(); let n = if on { v.hit(&d.dom, x, y + d.scroll, 0.0, d.scroll) } else { None };
        // Курсор перешёл на другой узел, но на вид страницы это не повлияло: рисовать нечего
        let (ver, laid) = (d.dom.ver, v.laid); if v.turn(&mut d.dom, 0, n) { v.layout(&d.dom); if v.laid == laid && !d.dirty && d.seen == ver { d.seen = d.dom.ver; } else { d.dirty = true; d.asap = true; } } }
    fn turn(&mut self, k: usize, n: Option<Id>) { if let Some(d) = &mut self.doc { if self.view.borrow_mut().turn(&mut d.dom, k, n) { d.dirty = true; } } }
    fn blur(&mut self) -> bool { let Some(d) = &mut self.doc else { return false }; let (had, old) = (d.focus.take().is_some(), d.active.take()); let typed = std::mem::take(&mut d.before); if let Some(n) = old { let v = value(&d.dom, n); self.js(|p| { if had && v != typed { p.fire_up(n, "change"); } p.focus_from(None, Some(n)); }); } had }
    fn env(&mut self) { let Some(d) = &mut self.doc else { return }; self.view.borrow_mut().css.row = self.o.row; self.view.borrow_mut().set_env(Env { vw: self.vw, vh: self.vh, dark: self.o.dark, js: d.page.is_some() || d.dead }, self.o.images); self.view.borrow_mut().css.again = true; d.dirty = true; }

    /// Вход в скрипты страницы. На это время дерево документа принадлежит машине.
    fn js<T>(&mut self, f: impl FnOnce(&mut Script) -> T) -> Option<T> {
        let d = self.doc.as_mut()?; let mut p = d.page.take()?;
        std::mem::swap(&mut d.dom, &mut p.vm.host.dom); p.vm.host.focus = d.active; p.vm.host.scroll = (0.0, d.scroll); p.vm.host.dark = self.o.dark;
        let r = f(&mut p); std::mem::swap(&mut d.dom, &mut p.vm.host.dom);
        let (out, asks) = (std::mem::take(&mut p.vm.host.out), std::mem::take(&mut p.asks)); if d.dom.ver != d.seen { d.dirty = true; }
        if std::mem::take(&mut p.vm.host.paint) && !d.dirty { d.dirty = self.view.borrow().canvas.iter().any(|(n, c)| c.changed() && d.dom.live(*n)); }
        if p.vm.killed { d.dead = true; let why = p.vm.why; drop(p); (self.ev)(Ev::Say(why.into())); (self.ev)(Ev::Done); d.done = true; d.dirty = true; return Some(r); }
        d.page = Some(p); for (n, a) in asks { self.ask(n, a); } for o in out { self.out(o); } Some(r)
    }
    /// Очередная страница взята в работу. Если за ней уже просят следующую, её скрипты долго не проработают: просьбу остановиться стирать нельзя
    fn calm(&self) { let _ = self.pages.fetch_update(SeqCst, SeqCst, |n| n.checked_sub(1)); self.ease(); }
    fn ease(&self) { let _ = self.stop.compare_exchange(1, 0, SeqCst, SeqCst); if self.pages.load(SeqCst) > 0 { let _ = self.stop.compare_exchange(0, 1, SeqCst, SeqCst); } }
    fn work_job(&mut self, n: u32, j: crate::js::work::Job) {
        use crate::js::work::*; let ok = match &j { Job::Start(b) => b.code.is_some() || self.allowed(&b.url), _ => true }; let (top, outer) = self.site(); let (block, frame) = (self.o.block, self.frame.clone()); let Some(d) = &mut self.doc else { return };
        let b = match j { Job::Start(b) => b, Job::Post(s) => { if let Some(w) = d.workers.get(&n) { w.post(s); } return; } Job::Stop => { d.workers.remove(&n); return; } };
        let (g, tx) = (d.id, self.tx.clone()); let csp = d.page.as_ref().map(|p| p.vm.host.csp.clone()).unwrap_or_default(); if !ok || d.workers.len() >= PER_PAGE || !csp.worker(&b.url, &d.url) { let _ = tx.send(Cmd::Work(g, n, "E[\"Worker is blocked\",\"\",0]".into())); return; }
        d.workers.insert(n, start(b, Home { page: d.url.clone(), top, outer, csp, frame, block }, move |s| tx.send(Cmd::Work(g, n, s)).is_ok()));
    }
    /// Проигрыватели для скриптов страницы: как завести и откуда брать файл
    fn player(&mut self) {
        let (page, outer) = self.site(); let block = self.o.block; let nofull = self.frame.as_ref().is_some_and(|f| f.nofull); let Some(d) = &mut self.doc else { return }; let (g, tx, ev, site) = (d.id, self.tx.clone(), self.ev.clone(), d.url.site()); let Some(p) = &mut d.page else { return };
        p.vm.host.nofull = nofull; p.vm.host.mk = Some(Rc::new(move |n| { let (tx, ev) = (tx.clone(), ev.clone()); let my = crate::sound::key(0, 0); crate::player::Media::new(move |id, t| { use crate::player::Tell; let far = crate::guest::get(); match t {
            Tell::Film(p) => match far { Some(g) => g.film(id, p), None => ev(Ev::Film(my | id as u64, p)) }, Tell::Sound(b) => match far { Some(g) => g.sound(id, b), None => crate::sound::push(my | id as u64, &b) }, Tell::Hush => match far { Some(g) => g.hush(id), None => crate::sound::hush(my | id as u64) }, t => { let _ = tx.send(Cmd::Media(g, n, t)); } } }) }));
        p.vm.host.get = Some(Rc::new(move |u, cors| { if block && crate::filter::blocked(&u.host, &site) { return None; } let q = Req { url: u.clone(), referrer: Some(page.clone()), top: Some(page.clone()), outer: outer.clone(), ..Default::default() }; Some(Arc::new(move |from, len| match net::part(&q, from, len, cors) { Ok(p) => Some(p), Err(NetErr::Offline | NetErr::Dns | NetErr::Connect | NetErr::Timeout | NetErr::Cancelled) => None, Err(NetErr::Other(s)) if !s.starts_with("HTTP 4") => None, Err(_) => Some(crate::player::Piece { from: 0, total: None, data: vec![], whole: true, away: false }) })) }));
    }
    fn told(&mut self, g: u64, n: Id, t: crate::player::Tell) {
        use crate::{js::vm::Value, player::Tell}; let Some(d) = self.doc.as_mut().filter(|d| d.id == g) else { return };
        match t {
            Tell::Buf(k, bad) => { self.js(|p| { let x = p.node(Some(n)); if !matches!(x, crate::js::vm::Value::Null) { p.js("avBuf", &[x, Value::Num(k as f64), Value::Bool(bad)]); } }); }
            Tell::Ev(e) => {
                let mut v = self.view.borrow_mut(); let Some(m) = v.media.get_mut(&n) else { return }; match e { "playing" => m.started = true, "pause" => m.play = false, "error" => { m.play = false; m.started = true; } _ => {} }
                let panel = d.dom.attr(n, "controls").is_some() || m.full || matches!(e, "loadeddata" | "playing" | "error"); if e == "resize" { let s = m.core.st.lock().unwrap(); let z = (s.w as f32, s.h as f32); drop(s); if d.dom.film.insert(n, z) != Some(z) { v.relay(); d.dirty = true; } } drop(v); if panel { d.dirty = true; }
                self.js(|p| { let x = p.node(Some(n)); if !matches!(x, crate::js::vm::Value::Null) { p.js("avEv", &[x, Value::s(e)]); } });
            }
            _ => {}
        }
    }
    /// Кадры нужны только тем видео, которые сейчас на экране
    fn films(&mut self) {
        let vh = self.vh; let off = self.hidden || self.veil; let Some(d) = &mut self.doc else { return }; let mut v = self.view.borrow_mut(); if v.media.is_empty() { return; } let mut on: Vec<u64> = vec![]; if let (Some(l), false) = (&d.list, off) { for i in &l.items { if let Item::Video { r, id, .. } = &i.it { let y = r.y - l.off(i.layer, d.scroll); if y < vh + 100.0 && y + r.h > -100.0 && r.w > 1.0 { on.push(*id); } } } }
        let mut gone = vec![]; for (n, m) in v.media.iter_mut() { let see = on.contains(&(m.core.id as u64)); if m.core.seen.swap(see, Relaxed) != see && see { m.m.send(crate::player::Do::Show); } let live = d.dom.live(*n); if std::mem::replace(&mut m.live, live) && !live && m.play { gone.push(*n); } }
        drop(v); for n in gone { self.js(|p| { let x = p.node(Some(n)); if !matches!(x, crate::js::vm::Value::Null) { p.js("avGone", &[x]); } }); }
    }
    fn sock(&mut self, n: u32, o: crate::ws::Op) {
        use crate::ws::*; let ok = match &o { Op::Open { url, .. } => self.allowed(url), _ => true }; let (top, outer) = self.site(); let Some(d) = &mut self.doc else { return };
        let Op::Open { url, protocols, origin, left } = o else { if let Some(s) = d.socks.get(&n) { s.send(o); } return; };
        let (g, tx) = (d.id, self.tx.clone()); if !ok || d.socks.len() >= PER_PAGE || !d.page.as_ref().is_some_and(|p| p.vm.host.csp.socket(&url, &d.url)) { let _ = tx.send(Cmd::Sock(g, n, Say::Close(1006, String::new(), false))); return; }
        d.socks.insert(n, Sock::open(url, protocols, origin, left, top, outer, move |s| tx.send(Cmd::Sock(g, n, s)).is_ok()));
    }
    fn ask(&mut self, n: u32, a: Ask) { let night = self.night == self.gen;
        let u = match &a { Ask::Script { url, .. } | Ask::Module(url) => url.clone(), Ask::Fetch(r) => r.url.clone() }; let ok = self.allowed(&u); let Some(d) = &self.doc else { return }; let (g, tx) = (d.id, self.tx.clone()); let own = d.url.clone(); let (top, outer) = self.site();
        match a {
            Ask::Fetch(r) => { let ok = ok && d.page.as_ref().is_some_and(|p| p.vm.host.csp.connect(&r.url, &own)); let f = net::Fetch { url: r.url, method: r.method, headers: r.headers, body: r.body, mode: r.mode, creds: r.creds, redirect: r.redirect, page: top, outer }; if !ok { let _ = tx.send(Cmd::Net(g, n, Got::Data(None))); return; } net::spawn(move || { let r = net::fetch(&f, 64 << 20).ok(); let _ = tx.send(Cmd::Net(g, n, Got::Data(r))); }); }
            a => { if !ok { let _ = tx.send(Cmd::Net(g, n, Got::Text(Err(())))); return; } net::urgent(move || { let module = matches!(a, Ask::Module(_)); let r = sub(&tx, g, night, "script", &Req { url: u.clone(), referrer: Some(top.clone()), top: Some(top.clone()), outer, ..Default::default() }, 32 << 20).ok().and_then(|b| { let get = |n: &str| b.1.iter().find(|h| h.0 == n).map(|h| h.1.to_ascii_lowercase()).unwrap_or_default(); let ct = get("content-type"); let mime = ct.split(';').next().unwrap_or("").trim().to_string(); let good = mime.contains("javascript") || mime.contains("ecmascript"); if !good && (module || get("x-content-type-options").contains("nosniff") || mime.starts_with("image/") || mime.starts_with("audio/") || mime.starts_with("video/") || mime == "text/csv") { return None; } if let Ask::Script { integrity, cors, .. } = &a { if !integrity.trim().is_empty() && ((u.host != top.host && !cors) || !sri(integrity, &b.2)) { return None; } } Some(if ct.contains("charset") { decode(&b.2, &ct) } else { String::from_utf8_lossy(b.2.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b.2)).into_owned() }) }); let _ = tx.send(Cmd::Net(g, n, Got::Text(r.ok_or(())))); }); }
        }
    }
    fn out(&mut self, o: Out) {
        match o {
            Out::Pic(u) => { if !self.view.borrow().images.contains_key(&u) { self.picture(u); } }
            Out::Nav(url, replace) => (self.ev)(Ev::Navigate { url, post: None, replace }), Out::Hist { url, replace, idx } => { if let Some(d) = &mut self.doc { d.url = url.clone(); } (self.ev)(Ev::Hist { url, replace, idx }) }
            Out::Go(n) => (self.ev)(Ev::Go(n)), Out::Scroll(_, y, smooth) => { if let Some(d) = &mut self.doc { if !smooth { d.scroll = y; } d.scrolled = true; } (self.ev)(Ev::Scroll(y, smooth)) }
            Out::Tell(n, j) => self.work_job(n, j), Out::Sock(n, o) => self.sock(n, o), Out::Post(p) => self.route(p), Out::Goto(p, u) => self.goto(&p, u), Out::Named(n, u) => { self.named(&n, &u, None); }
            Out::Top(u) => match &self.frame { None => (self.ev)(Ev::Navigate { url: u, post: None, replace: false }), Some(f) => if f.deny & frame::TOP == 0 { (self.ev)(Ev::Top(u, None)); } },
            Out::Open(..) if self.denies(frame::POPUPS) => {} Out::Say(_) if self.denies(frame::MODALS) => {}
            Out::Open(u, bg) => (self.ev)(Ev::Open(u, bg)), Out::Copy(s) => (self.ev)(Ev::Copy(s)), Out::Say(s) => { let h = self.doc.as_ref().map(|d| d.url.display_host()).unwrap_or_default(); (self.ev)(Ev::Say(format!("{h}: {s}"))); }
            Out::Act(n) => self.click(n), Out::Submit(f, b) => self.submit(if b == NONE { f } else { b }, Some(f)), Out::Title => self.title(), Out::Redraw => if let Some(d) = &mut self.doc { d.dirty = true; }, Out::Full(on) => (self.ev)(Ev::Full(on)), Out::Rolled(n) => if let Some(d) = &mut self.doc { d.glide = None; d.rolled.push(n); d.dirty = true; },
            Out::Focus(n) => { let Some(d) = &mut self.doc else { return }; let had = d.focus.is_some(); d.active = n; let text = n.filter(|&n| editable(&d.dom, n) || d.dom.host(n) == Some(n)); d.focus = text.map(|n| { let v = value(&d.dom, n); let c = v.chars().count(); d.before = v; Focus { node: n, caret: c, all: false } }); if had != text.is_some() { (self.ev)(Ev::Focus(text.is_some())); } d.dirty = true; }
            Out::Net(_) | Out::Abort(_) | Out::Script(_) => {}
        }
    }
    fn denies(&self, b: u8) -> bool { self.frame.as_ref().is_some_and(|f| f.deny & b != 0) }
    fn title(&mut self) { let Some(d) = &mut self.doc else { return }; let t = title_of(&d.dom); if t != d.title && !t.is_empty() { d.title = t.clone(); (self.ev)(Ev::Title(t)); } }

    fn start(&mut self, url: Url, html: String, csp: Vec<String>) {
        if self.doc.as_ref().is_some_and(|d| d.page.is_some()) { self.js(|p| p.js("leave", &[])); }
        self.doc = None; self.ease(); self.moved = None; self.eaten = false; self.key = None; self.grab = None; self.over = None; self.menu = None; self.sign = Default::default();
        let mut js = self.o.js && !self.denies(frame::SCRIPTS) && url.is_web() && !csp.iter().any(|c| c == "script-src 'none'"); let mut dom = crate::html::parse_js(&html, js);
        // Скриптов нет — машина не нужна, а содержимое <noscript> пригодится
        if js && !crate::js::page::needed(&dom) { js = false; dom = crate::html::parse(&html); }
        drop(html); dom.declare();
        let title = title_of(&dom);
        let base = dom.descendants(0).into_iter().take(400).find(|&n| dom.tag(n) == "base").and_then(|n| dom.attr(n, "href")).and_then(|h| url.join(h)).filter(|b| b.is_web()).unwrap_or(url.clone());
        let mut refresh = None; let mut csp = csp; let mut policy = crate::js::bind::Csp::default(); for c in &csp { policy.add(c); }
        for n in dom.descendants(0) {
            if dom.tag(n) != "meta" { continue; } let Some(h) = dom.attr(n, "http-equiv") else { continue }; let c = dom.attr(n, "content").unwrap_or("");
            if h.eq_ignore_ascii_case("content-security-policy") { policy.add(c); csp.push(c.to_string()); }
            if h.eq_ignore_ascii_case("refresh") { if let Some((t, u)) = c.split_once([';', ',']) { if t.trim().parse::<f32>().unwrap_or(99.0) <= 3.0 { let u = u.trim(); let u = if u.len() > 4 && u.get(..4).is_some_and(|x| x.eq_ignore_ascii_case("url=")) { &u[4..] } else { u }; refresh = base.join(u.trim_matches(|c| c == '"' || c == '\'')).filter(|x| x.is_web() && x.without_fragment() != url.without_fragment()); } } }
        }
        (self.ev)(Ev::Commit { url: url.clone(), title: title.clone() });
        self.blocked = 0; self.id += 1; let now = Instant::now(); self.view.borrow_mut().reset(base.clone());
        self.tidy = Some(now + Duration::from_secs(10));
        self.doc = Some(Doc { id: self.id, url: url.clone(), base: base.clone(), dom, page: None, lone: None, dead: false, born: now, deadline: now + Duration::from_millis(3500), shown: false, dirty: true, seen: 0, asap: false, last: now, cost: Duration::ZERO, frame: now, wait_img: 0, focus: None, active: None, before: String::new(), title, scroll: 0.0, scrolled: false, done: false, calm: false, later: vec![], glide: None, rolled: vec![], anim: 0, workers: HashMap::new(), socks: HashMap::new(), kids: vec![], fver: u64::MAX, near: Default::default(), list: None, policy: policy.clone(), csp });
        if js { let r = self.referrer.as_ref().filter(|r| r.is_web()).map(|r| if r.host == url.host { r.without_fragment().to_string() } else { format!("{}://{}/", r.scheme, r.host) }).unwrap_or_default(); let d = self.doc.as_mut().unwrap(); let dom = std::mem::take(&mut d.dom); let mut p = Script::new(dom, self.view.clone(), url, base, policy, self.frame.clone(), r, self.stop.clone()); std::mem::swap(&mut d.dom, &mut p.vm.host.dom); d.page = Some(Box::new(p)); if self.veil { self.js(|p| p.js("show", &[crate::js::vm::Value::Bool(false)])); } }
        self.player(); self.env(); self.css(); self.js(|p| p.begin());
        if let Some(u) = refresh { (self.ev)(Ev::Navigate { url: u, post: None, replace: true }); }
    }
    /// Разрешён ли сторонний запрос со страницы.
    fn allowed(&mut self, u: &Url) -> bool {
        let Some(d) = &self.doc else { return false };
        if !u.is_web() { return false; }
        if self.o.block && crate::filter::blocked(&u.host, &d.url.site()) { self.blocked += 1; self.total(); return false; }
        true
    }
    /// Обновляет таблицы стилей и запрашивает недостающие файлы
    fn css(&mut self) {
        let Some(d) = &mut self.doc else { return }; if d.dead { return; }
        let (need, fire) = { let mut v = self.view.borrow_mut(); let none = (HashMap::new(), vec![], HashMap::new()); let (x, a, s) = d.page.as_ref().map(|p| (&p.vm.host.extra, &p.vm.host.adopted, &p.vm.host.roots)).unwrap_or((&none.0, &none.1, &none.2)); if v.gather(&d.dom, x, a, s, d.page.is_some()) { d.dirty = true; } if v.css.need.is_empty() && v.css.fire.is_empty() { return; } (std::mem::take(&mut v.css.need), std::mem::take(&mut v.css.fire)) };
        if let Some(p) = &mut d.page { p.loads.extend(fire); }
        let g = d.id; let (top, outer) = self.site();
        for u in need { let k = u.to_string(); { let c = &mut self.view.borrow_mut().css; if c.files.contains_key(&k) { continue; } c.count += 1; if c.count > 200 { continue; } }
            let ok = self.allowed(&u); { let c = &mut self.view.borrow_mut().css; c.files.insert(k.clone(), if ok { None } else { c.again = true; Some(None) }); } if !ok { continue; }
            let night = self.night == self.gen; let (tx, top, outer) = (self.tx.clone(), top.clone(), outer.clone()); net::urgent(move || { let r = sub(&tx, g, night, "style", &Req { url: u, referrer: Some(top.clone()), top: Some(top), outer, accept: "text/css,*/*;q=0.1", ..Default::default() }, 8 << 20); let _ = tx.send(Cmd::Css(g, k, r)); }); }
    }

    fn render(&mut self) {
        let _p = crate::perf("кадр"); let t0 = Instant::now(); self.pictures(); let typing = self.keys();
        let Some(d) = &mut self.doc else { return };
        if let Some((n, x, y)) = d.glide { let mut v = self.view.borrow_mut(); let s = v.scroller(&d.dom, n).unwrap_or([x, y, 0.0, 0.0]); let k = 1.0 - (-(d.last.elapsed().as_secs_f32().min(0.05)) * 17.0).exp(); let (a, b) = (s[0] + (x - s[0]) * k, s[1] + (y - s[1]) * k); let end = (a - x).abs() < 0.5 && (b - y).abs() < 0.5; let ok = v.scroll(&d.dom, n, if end { x } else { a }, if end { y } else { b }); if end || !ok { d.glide = None; } if ok && d.page.is_some() { d.rolled.push(n); } }
        d.dirty = false; d.shown = true; d.asap = false; d.seen = d.dom.ver; d.calm = d.page.as_ref().is_some_and(|p| p.stage >= 2);
        let mut v = self.view.borrow_mut(); v.tick(&d.dom); let mut list = { let h = v.hovers(); if v.turn(&mut d.dom, 2, d.active) { d.seen = d.dom.ver; } let mut l = v.paint(&d.dom, d.focus.as_ref(), d.page.is_some() || h || !d.kids.is_empty()); l.moves = h || !d.kids.is_empty(); l.keys = typing; l }; d.anim = v.busy(&d.dom, d.scroll);
        if let Some(p) = &d.page { list.js = true; list.moves |= d.dom.edits || p.hears(&["mousemove", "mouseover", "mouseout", "mouseenter", "mouseleave", "pointermove", "pointerover", "pointerout", "pointerenter", "pointerleave"]); list.wheel = if p.hears(&["wheel!"]) { 2 } else { p.hears(&["wheel"]) as u8 }; if list.wheel == 1 && !p.vm.host.grabs.is_empty() { list.grabs = v.under(&d.dom, &p.vm.host.grabs); } list.keys |= p.hears(&["keydown", "keyup", "keypress"]) || d.active.is_some(); }
        let w: Vec<String> = std::mem::take(&mut v.want).into_iter().filter(|u| !v.images.contains_key(u)).collect(); drop(v);
        let t = d.page.is_some(); let faces = self.view.borrow_mut().faces(&d.dom); d.cost = t0.elapsed();
        d.last = Instant::now();
        let list = Arc::new(list); d.list = Some(list.clone()); (self.ev)(Ev::List(list)); self.near(); self.films(); self.signs();
        for u in faces { self.font(u); } self.moved_events();
        let late = self.lazy(w); for u in late { self.picture(u); }
        if t { self.title(); if self.doc.as_ref().and_then(|d| d.page.as_ref()).is_some_and(|p| p.watching()) { self.js(|p| p.js("watchers", &[])); } }
    }
    /// transitionend, animationend и другие
    fn moved_events(&mut self) {
        let l = std::mem::take(&mut self.view.borrow_mut().motions.fired); if l.is_empty() { return; } self.js(|p| for f in l { if f.js == 0 && !p.hears(&[f.kind]) { continue; } let n = p.node(Some(f.key.0)); /* элемент уже удалён и забыт */ if matches!(n, crate::js::vm::Value::Null) { continue; } p.js("moved", &[n, crate::js::vm::Value::s(f.kind), crate::js::vm::Value::s(&f.name), crate::js::vm::Value::Num(f.time as f64), crate::js::vm::Value::Num(f.key.1 as f64), crate::js::vm::Value::Num(f.js as f64)]); });
    }
    /// Картинки с loading=lazy грузятся, только когда до них осталось около двух экранов
    fn lazy(&mut self, w: Vec<String>) -> Vec<String> {
        let Some(d) = &mut self.doc else { return vec![] }; let mut all: Vec<String> = std::mem::take(&mut d.later).into_iter().map(|x| x.0).collect(); all.extend(w); all.sort(); all.dedup();
        let mut v = self.view.borrow_mut(); all.retain(|u| !v.images.contains_key(u)); if all.is_empty() { return all; } let edge = d.scroll + self.vh * 3.0; let mut at: HashMap<String, f32> = HashMap::new();
        for n in d.dom.descendants(0) { if d.dom.tag(n) != "img" { continue; } let Some(u) = d.dom.attr(n, "src").and_then(|s| d.base.join(s)) else { continue }; let y = if d.dom.attr(n, "loading").is_some_and(|l| l.eq_ignore_ascii_case("lazy")) { v.rect(&d.dom, n).map(|r| if r.1 { 0.0 } else { r.0.y }).unwrap_or(0.0) } else { 0.0 }; at.entry(u.to_string()).and_modify(|o| *o = o.min(y)).or_insert(y); }
        let (now, later): (Vec<String>, Vec<String>) = all.into_iter().partition(|u| at.get(u).is_none_or(|y| *y < edge)); d.later = later.into_iter().map(|u| { let y = at[&u]; (u, y) }).collect(); now.into_iter().take(600).collect()
    }
    /// Файл веб-шрифта: с чужого сайта — только с его разрешения (CORS)
    fn font(&mut self, u: String) {
        let ok = u.starts_with("data:") || Url::parse(&u).is_some_and(|p| self.allowed(&p)); let (page, outer) = self.site(); let Some(d) = &mut self.doc else { return }; d.wait_img += 1; let (g, tx) = (d.id, self.tx.clone()); if !ok { let _ = tx.send(Cmd::Font(g, u, None)); return; }
        net::spawn(move || { let b = if u.starts_with("data:") { data_url(&u).map(|x| x.0) } else { Url::parse(&u).and_then(|url| net::fetch(&net::Fetch { url, method: "GET".into(), headers: vec![("accept".into(), "font/woff2,font/woff,*/*;q=0.1".into())], body: None, mode: 0, creds: 0, redirect: 0, page, outer }, 24 << 20).ok()).filter(|r| r.status / 100 == 2).map(|r| r.body) }; let _ = tx.send(Cmd::Font(g, u, b.and_then(|b| crate::webfont::unpack(&b)))); });
    }
    fn picture(&mut self, u: String) {
        if self.doc.is_none() { return; } self.view.borrow_mut().images.insert(u.clone(), None);
        if !u.starts_with("data:") && !u.starts_with("blob:") { match Url::parse(&u) { Some(p) if self.allowed(&p) => {} _ => { if let Some(p) = self.doc.as_mut().and_then(|d| d.page.as_mut()) { p.pics.insert(u, false); } return } } }
        let d = self.doc.as_mut().unwrap();
        d.wait_img += 1; let cors = self.view.borrow().cors.contains(&u);
        let (g, tx) = (d.id, self.tx.clone()); let (top, outer) = self.site(); let night = self.night == self.gen;
        net::lazy(move || {
            let r = (|| {
                let (b, ct) = if u.starts_with("data:") || u.starts_with("blob:") { data_url(&u)? }
                    else if cors { let r = net::fetch(&net::Fetch { url: Url::parse(&u)?, method: "GET".into(), headers: vec![("accept".into(), "image/avif,image/webp,image/svg+xml,image/*,*/*;q=0.8".into())], body: None, mode: 0, creds: 0, redirect: 0, page: top, outer }, 24 << 20).ok().filter(|r| r.status / 100 == 2)?; let ct = r.headers.iter().find(|h| h.0 == "content-type").map(|h| h.1.clone()).unwrap_or_default(); (r.body, ct) }
                    else { let b = sub(&tx, g, night, "image", &Req { url: Url::parse(&u)?, referrer: Some(top.clone()), top: Some(top), outer, accept: "image/avif,image/webp,image/svg+xml,image/*,*/*;q=0.8", ..Default::default() }, 24 << 20).ok()?; let ct = b.1.iter().find(|h| h.0 == "content-type").map(|h| h.1.clone()).unwrap_or_default(); (b.2.clone(), ct) };
                if ct.contains("svg") || b.trim_ascii_start().starts_with(b"<svg") || b.trim_ascii_start().starts_with(b"<?xml") { return Some(Pic::Svg(String::from_utf8_lossy(&b).into_owned())); }
                Img::new(b).map(Pic::Raster)
            })();
            let _ = tx.send(Cmd::Pic(g, u, r));
        });
    }

    // ---------- Формы ----------

    fn click(&mut self, n: Id) {
        let Some(d) = &mut self.doc else { return };
        let mut n = n;
        if n as usize >= d.dom.nodes.len() { return; }
        if d.dom.tag(n) == "label" { let t = d.dom.attr(n, "for").and_then(|f| d.dom.descendants(0).into_iter().find(|&x| d.dom.attr(x, "id") == Some(f))).or_else(|| d.dom.descendants(n).into_iter().find(|&x| matches!(d.dom.tag(x), "input" | "select" | "textarea"))); match t { Some(t) => n = t, None => return } }
        if d.dom.attr(n, "disabled").is_some() { return; }
        let ty = d.dom.attr(n, "type").unwrap_or("").to_ascii_lowercase();
        match (d.dom.tag(n), ty.as_str()) {
            ("input", "checkbox") => { let on = d.dom.attr(n, "checked").is_some(); d.dom.set_attr(n, "checked", (!on).then_some("")); if d.url.scheme == "aska" && d.dom.ancestor(n, |d, x| d.tag(x) == "form").is_some_and(|f| d.dom.attr(f, "method").is_none()) { self.submit(n, None); } }
            ("input", "radio") => { let name = d.dom.attr(n, "name").unwrap_or("").to_string(); for x in d.dom.descendants(0) { if d.dom.tag(x) == "input" && d.dom.attr(x, "type") == Some("radio") && d.dom.attr(x, "name") == Some(&name) { d.dom.set_attr(x, "checked", None); } } d.dom.set_attr(n, "checked", Some("")); if d.url.scheme == "aska" { self.submit(n, None); } }
            ("input", "submit" | "image") => { self.submit(n, None); return; }
            ("button", t) if t != "button" && t != "reset" => { self.submit(n, None); return; }
            ("summary", _) => { if let Some(p) = d.dom.parent(n) { let o = d.dom.attr(p, "open").is_some(); d.dom.set_attr(p, "open", (!o).then_some("")); } }
            ("select", _) => {
                let ops: Vec<Id> = d.dom.descendants(n).into_iter().filter(|&o| d.dom.tag(o) == "option").collect();
                let sel = ops.iter().position(|&o| d.dom.attr(o, "selected").is_some()).unwrap_or(0);
                (self.ev)(Ev::Menu { node: n, items: ops.iter().map(|&o| d.dom.text_of(o).trim().to_string()).collect(), sel });
                return;
            }
            ("input", "button" | "reset" | "file" | "range" | "color") | ("button", _) => return,
            ("input" | "textarea", _) => { let len = value(&d.dom, n).chars().count(); let old = d.active.replace(n); d.before = value(&d.dom, n); d.focus = Some(Focus { node: n, caret: len, all: len > 0 && d.dom.tag(n) == "input" }); (self.ev)(Ev::Focus(true)); if old != Some(n) { self.js(|p| p.focus_from(Some(n), old)); } }
            _ => return,
        }
        self.now();
    }
    fn key(&mut self, k: Key) {
        // Правка прямо на странице: всё делает edit.js, чтобы сайт видел те же события, что и в других браузерах
        if let Some(d) = &self.doc { if d.focus.as_ref().is_some_and(|f| !editable(&d.dom, f.node)) {
            let (op, s) = match &k { Key::Char(s) if s.is_empty() => return, Key::Char(s) => ("insert", &**s), Key::Paste(s) => ("paste", &**s), Key::Back => ("back", ""), Key::Delete => ("delete", ""), Key::Left => ("left", ""), Key::Right => ("right", ""), Key::Up => ("up", ""), Key::Down => ("down", ""), Key::Home => ("home", ""), Key::End => ("end", ""), Key::Enter => ("enter", ""), Key::SelectAll => ("all", ""), Key::Copy(c) => (if *c { "cut" } else { "copy" }, ""), Key::Tab | Key::Escape => return };
            let m = self.mods; if let Some(Some(s)) = self.js(|p| p.edit(op, s, m)) { (self.ev)(Ev::Copy(s)); } self.now(); return;
        } }
        let k = match k { Key::Paste(s) => { let Some(n) = self.doc.as_ref().and_then(|d| d.focus.as_ref()).map(|f| f.node) else { return }; if self.js(|p| p.paste(n, &s)) == Some(false) { self.now(); return; } Key::Char(s) } k => k };
        let Some(d) = &mut self.doc else { return };
        let Some(mut f) = d.focus.take() else { return };
        let area = d.dom.tag(f.node) == "textarea";
        let mut v: Vec<char> = value(&d.dom, f.node).chars().collect();
        f.caret = f.caret.min(v.len());
        let all = std::mem::replace(&mut f.all, false); let page = d.page.is_some();
        let mut changed = false; let was = f.node; let ty = match &k { Key::Char(s) => ("insertText", Some(s.clone())), Key::Back => ("deleteContentBackward", None), Key::Delete => ("deleteContentForward", None), Key::Copy(_) => ("deleteByCut", None), _ => ("insertLineBreak", None) };
        if d.dom.attr(f.node, "readonly").is_some() && matches!(k, Key::Char(_) | Key::Back | Key::Delete | Key::Copy(true)) { d.focus = Some(f); return; }
        match k {
            Key::Char(s) => { if all { v.clear(); f.caret = 0; } let s: Vec<char> = s.chars().filter(|c| !c.is_control() || (area && *c == '\n')).collect(); if v.len() + s.len() < 1_000_000 { let n = s.len(); v.splice(f.caret..f.caret, s); f.caret += n; changed = true; } }
            Key::Back => { if all { v.clear(); f.caret = 0; } else if f.caret > 0 { f.caret -= 1; v.remove(f.caret); } changed = true; }
            Key::Delete => { if all { v.clear(); f.caret = 0; } else if f.caret < v.len() { v.remove(f.caret); } changed = true; }
            Key::Left => f.caret = f.caret.saturating_sub(1), Key::Right => f.caret = (f.caret + 1).min(v.len()),
            Key::Home | Key::Up => f.caret = 0, Key::End | Key::Down => f.caret = v.len(),
            Key::Copy(cut) => { if all { if d.dom.attr(f.node, "type").map(|t| t.eq_ignore_ascii_case("password")) != Some(true) { (self.ev)(Ev::Copy(v.iter().collect())); if cut { v.clear(); f.caret = 0; changed = true; } } f.all = !cut; } }
            Key::SelectAll => f.all = !v.is_empty(),
            Key::Enter if area => { v.insert(f.caret, '\n'); f.caret += 1; changed = true; }
            Key::Enter => { let n = f.node; d.focus = Some(f); if page { let v = value(&d.dom, n); let ch = v != std::mem::replace(&mut d.before, v.clone()); self.js(|p| { if ch { p.fire_up(n, "change"); } let t = p.node(Some(n)); p.js("enter", &[t]); }); } else { self.submit(n, None); } return; }
            Key::Tab => {
                let c: Vec<Id> = d.dom.descendants(0).into_iter().filter(|&x| x == f.node || (matches!(d.dom.tag(x), "input" | "textarea") && !matches!(d.dom.attr(x, "type"), Some("hidden" | "submit" | "button" | "checkbox" | "radio" | "image" | "file")))).collect();
                let i = c.iter().position(|&x| x == f.node).unwrap_or(0);
                f.node = c[(i + 1) % c.len()]; f.caret = value(&d.dom, f.node).chars().count(); f.all = f.caret > 0;
            }
            Key::Paste(_) => {}
            Key::Escape => { d.focus = Some(f); self.blur(); (self.ev)(Ev::Focus(false)); self.now(); return; }
        }
        if changed {
            let s: String = v.into_iter().collect();
            if area { for c in d.dom.children(f.node).to_vec() { d.dom.remove(c); } let t = d.dom.create(Data::Text(s)); d.dom.append(f.node, t); } else { d.dom.set_attr(f.node, "value", Some(&s)); }
        }
        let n = f.node; if n != was { let v = value(&d.dom, was); let ch = v != std::mem::replace(&mut d.before, value(&d.dom, n)); d.active = Some(n); d.focus = Some(f); self.js(|p| { if ch { p.fire_up(was, "change"); } p.focus_from(Some(n), Some(was)); }); } else { d.focus = Some(f); }
        if changed { self.js(|p| p.input(n, ty.1.as_deref(), ty.0)); }
        self.now();
    }
    // ---------- Вход на сайт ----------
    /// Только сама страница: встроенным чужим страницам пароли не предлагаются
    fn signs(&mut self) {
        if self.frame.is_some() { return; } let Some(d) = &self.doc else { return }; if !d.url.is_web() { return; } let Some(l) = &d.list else { return };
        let field = d.focus.as_ref().map(|f| f.node).filter(|&n| editable(&d.dom, n) && !crate::pass::fresh(&d.dom, n) && crate::pass::fields(&d.dom, n).is_some());
        let here = l.hits.iter().any(|h| h.edit && matches!(h.kind, HitKind::Node(n) if crate::pass::secretive(&d.dom, n)));
        if self.sign.0 != field { self.sign.0 = field; (self.ev)(Ev::Sign(Sign::Field(field))); }
        if d.done && self.sign.1 != Some(here) { self.sign.1 = Some(here); (self.ev)(Ev::Sign(Sign::Here(here))); }
    }
    /// Нажата кнопка или Enter: заполненный вход, возможно, отправлен
    fn sent(&mut self) {
        if self.frame.is_some() { return; } let Some(d) = &self.doc else { return }; if !d.url.is_web() { return; }
        let v = crate::pass::filled(&d.dom); if v.is_some() && v != self.sign.2 { self.sign.2 = v.clone(); let (u, p) = v.unwrap(); (self.ev)(Ev::Sign(Sign::Sent(u, p))); }
    }
    fn fill(&mut self, site: &str, node: Option<Id>, user: &str, pass: &str) {
        if self.frame.is_some() { return; } let Some(d) = &self.doc else { return }; if crate::pass::site(&d.url).as_deref() != Some(site) { return; }
        let ok = |n: Id| (n as usize) < d.dom.nodes.len() && !crate::pass::fresh(&d.dom, n);
        let Some(n) = node.filter(|&n| ok(n)).or_else(|| d.list.as_ref()?.hits.iter().find_map(|h| match h.kind { HitKind::Node(n) if h.edit && ok(n) && crate::pass::secretive(&d.dom, n) => Some(n), _ => None })) else { return };
        let Some((u, p)) = crate::pass::fields(&d.dom, n) else { return };
        for (n, v) in [(u.filter(|_| !user.is_empty()), user), (p, pass)] { let (Some(n), Some(d)) = (n, &mut self.doc) else { continue };
            if value(&d.dom, n) == v { continue; } d.dom.set_attr(n, "value", Some(v)); if let Some(f) = d.focus.as_mut().filter(|f| f.node == n) { f.caret = v.chars().count(); f.all = false; d.before = v.into(); }
            self.js(|q| { q.input(n, Some(v), "insertText"); q.fire_up(n, "change"); }); }
        self.now();
    }
    fn submit(&mut self, n: Id, form: Option<Id>) {
        let Some(d) = &mut self.doc else { return };
        let Some(form) = form.or_else(|| d.dom.ancestor(n, |d, x| d.tag(x) == "form").or_else(|| d.dom.attr(n, "form").and_then(|f| d.dom.descendants(0).into_iter().find(|&x| d.dom.attr(x, "id") == Some(f))))) else { return };
        let mut q: Vec<(String, String)> = vec![];
        for x in d.dom.descendants(form) {
            let (t, ty) = (d.dom.tag(x), d.dom.attr(x, "type").unwrap_or("").to_ascii_lowercase());
            let Some(name) = d.dom.attr(x, "name").filter(|n| !n.is_empty()) else { continue };
            if d.dom.attr(x, "disabled").is_some() { continue; }
            let v = match t {
                "input" if matches!(ty.as_str(), "submit" | "button" | "image" | "reset") => if x == n { d.dom.attr(x, "value").unwrap_or("").to_string() } else { continue },
                "input" if ty == "file" => continue,
                "input" if ty == "checkbox" || ty == "radio" => if d.dom.attr(x, "checked").is_some() { d.dom.attr(x, "value").unwrap_or("on").to_string() } else { continue },
                "input" | "textarea" => value(&d.dom, x),
                "button" => if x == n { d.dom.attr(x, "value").unwrap_or("").to_string() } else { continue },
                "select" => { let ops: Vec<Id> = d.dom.descendants(x).into_iter().filter(|&o| d.dom.tag(o) == "option").collect(); match ops.iter().find(|&&o| d.dom.attr(o, "selected").is_some()).or(ops.first()) { Some(&o) => d.dom.attr(o, "value").map(Into::into).unwrap_or_else(|| d.dom.text_of(o).trim().to_string()), None => continue } }
                _ => continue,
            };
            q.push((name.into(), v));
        }
        let enc = q.iter().map(|(k, v)| format!("{}={}", crate::url::form_encode(k), crate::url::form_encode(v))).collect::<Vec<_>>().join("&");
        let act = d.dom.attr(n, "formaction").or(d.dom.attr(form, "action")).unwrap_or("");
        let Some(mut u) = (if act.is_empty() { Some(d.url.clone()) } else { d.base.join(act) }) else { return };
        u.fragment = None;
        let post = d.dom.attr(form, "method").map(|m| m.eq_ignore_ascii_case("post")).unwrap_or(false);
        let to = d.dom.attr(n, "formtarget").or(d.dom.attr(form, "target")).unwrap_or("").to_string(); if self.denies(frame::FORMS) { return; }
        let post = if post { Some(("application/x-www-form-urlencoded".to_string(), enc.into_bytes())) } else { u.query = Some(enc); None }; if self.named(&to, &u, post.clone()) { return; }
        if self.frame.is_some() && (to.eq_ignore_ascii_case("_top") || to.eq_ignore_ascii_case("_parent")) { if !self.denies(frame::TOP) { (self.ev)(Ev::Top(u, post)); } return; } if self.frame.is_some() && post.is_none() && to.eq_ignore_ascii_case("_blank") { self.out(Out::Open(u, false)); return; }
        (self.ev)(Ev::Navigate { url: u, post, replace: false });
    }
}

/// Содержимое и тип адреса data:
/// Содержимое адресов blob: — картинкам и фоновым скриптам
pub fn blobs() -> &'static std::sync::Mutex<HashMap<String, (Vec<u8>, String)>> { static S: std::sync::OnceLock<std::sync::Mutex<HashMap<String, (Vec<u8>, String)>>> = std::sync::OnceLock::new(); S.get_or_init(Default::default) }
pub fn data_url(u: &str) -> Option<(Vec<u8>, String)> { if u.starts_with("blob:") { return blobs().lock().ok()?.get(u).cloned(); } let (h, b) = u.strip_prefix("data:")?.split_once(',')?; Some((if h.contains("base64") { base64(&crate::url::percent_decode(b))? } else { crate::url::percent_decode_bytes(b) }, h.to_string())) }
fn editable(d: &Dom, n: Id) -> bool { d.tag(n) == "textarea" || d.tag(n) == "input" && !matches!(d.attr(n, "type").map(|t| t.to_ascii_lowercase()).as_deref(), Some("hidden" | "submit" | "button" | "checkbox" | "radio" | "image" | "file" | "reset" | "range" | "color")) }
fn title_of(d: &Dom) -> String { let mut n = d.next(0, 0); while let Some(x) = n { if d.tag(x) == "title" && d.parent(x).is_none_or(|p| d.tag(p) != "svg") { return d.text_of(x).split_whitespace().collect::<Vec<_>>().join(" "); } n = d.next(x, 0); } String::new() }
/// Subresource Integrity: файл скрипта должен совпасть с объявленным хешем
fn sri(want: &str, b: &[u8]) -> bool {
    use windows::Win32::Security::Cryptography::*; let mut best = (0, false);
    for t in want.split_whitespace() { let Some((a, h)) = t.split_once('-') else { continue }; let (rank, alg, n) = match a { "sha256" => (1, BCRYPT_SHA256_ALG_HANDLE, 32), "sha384" => (2, BCRYPT_SHA384_ALG_HANDLE, 48), "sha512" => (3, BCRYPT_SHA512_ALG_HANDLE, 64), _ => continue }; if rank < best.0 { continue; } let mut o = vec![0u8; n]; let ok = unsafe { BCryptHash(alg, None, b, &mut o) }.is_ok() && base64(h.split('?').next().unwrap_or("")) == Some(o); best = if rank > best.0 { (rank, ok) } else { (rank, best.1 || ok) }; }
    best.0 == 0 || best.1
}
fn value(d: &Dom, n: Id) -> String { if d.tag(n) == "textarea" { d.text_of(n) } else { d.attr(n, "value").unwrap_or("").into() } }
pub fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;") }

pub fn load(anc: Vec<Url>, rq: Req) -> std::result::Result<Page, NetErr> {
    if let Some(g) = crate::guest::get() { return g.frame(anc, rq); }
    let mut r = net::open(&rq)?; if !anc.is_empty() && !frame::embeddable(&r.url, &r.headers, &anc) { return Err(NetErr::Blocked); }
    let ct = r.header("content-type").unwrap_or("text/html").to_string();
    let main = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let cd = r.header("content-disposition").unwrap_or("").to_string();
    let view = main.starts_with("text/") && main != "text/csv" || matches!(main.as_str(), "" | "application/xhtml+xml" | "application/json" | "application/xml" | "application/javascript" | "application/ld+json") || main.starts_with("image/");
    let size = r.header("content-length").and_then(|l| l.parse().ok());
    if cd.to_ascii_lowercase().starts_with("attachment") || !view { return Ok(Page::Download { url: r.url.clone(), name: crate::download::disposition(&cd), size }); }
    let body = r.read_all(48 << 20)?; let csp = r.headers.iter().filter(|h| h.0 == "content-security-policy").map(|h| h.1.clone()).collect();
    Ok(Page::Doc { url: r.url.clone(), status: r.status, ctype: ct, csp, body })
}


/// Файл страницы; когда сети нет — из запасов Service Worker
fn sub(tx: &Sender<Cmd>, g: u64, night: bool, dest: &'static str, r: &Req, max: usize) -> Result<net::Body, NetErr> {
    let spare = || { let (t, rx) = channel(); let _ = tx.send(Cmd::Miss(g, r.url.clone(), dest, t)); rx.recv_timeout(Duration::from_secs(16)).ok().flatten().map(Arc::new) };
    // Страница сама пришла из запасов: её файлы искать там же, а не ждать отказа сети на каждом
    if night { if let Some(b) = spare() { return Ok(b); } } match net::sub(r, max) { Err(e) if e.lost() && !night => spare().ok_or(e), r => r }
}
pub fn base64(s: &str) -> Option<Vec<u8>> {
    let mut o = Vec::with_capacity(s.len() * 3 / 4);
    let (mut b, mut n) = (0u32, 0);
    for c in s.bytes() {
        let v = match c { b'A'..=b'Z' => c - b'A', b'a'..=b'z' => c - b'a' + 26, b'0'..=b'9' => c - b'0' + 52, b'+' | b'-' => 62, b'/' | b'_' => 63, b'=' => break, c if c.is_ascii_whitespace() => continue, _ => return None };
        b = b << 6 | v as u32; n += 6;
        if n >= 8 { n -= 8; o.push((b >> n) as u8); b &= (1 << n) - 1; }
    }
    Some(o)
}

pub fn decode(b: &[u8], ctype: &str) -> String {
    use windows::Win32::Globalization::*;
    if b.starts_with(b"\xef\xbb\xbf") { return String::from_utf8_lossy(&b[3..]).into_owned(); }
    if b.starts_with(b"\xff\xfe") { return String::from_utf16_lossy(&b[2..].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>()); }
    let find = |s: &str| -> Option<String> { let l = s.to_ascii_lowercase(); let i = l.find("charset")?; let r = l[i + 7..].trim_start(); let r = r.strip_prefix('=')?.trim_start_matches(|c: char| c == '"' || c == '\'' || c == ' '); Some(r.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_')).next()?.to_string()) };
    let cs = find(ctype).or_else(|| find(&b[..b.len().min(4096)].iter().map(|&c| c as char).collect::<String>())).unwrap_or_default();
    let cp = match cs.as_str() {
        "windows-1251" | "cp1251" | "win-1251" => 1251, "koi8-r" => 20866, "koi8-u" => 21866, "ibm866" | "cp866" => 866, "iso-8859-5" => 28595, "windows-1252" | "iso-8859-1" | "latin1" => 1252, "windows-1250" => 1250, "windows-1254" | "iso-8859-9" => 1254, "windows-1253" => 1253, "windows-1255" => 1255, "windows-1256" => 1256, "iso-8859-2" => 28592, "iso-8859-15" => 28605,
        "shift_jis" | "shift-jis" | "sjis" => 932, "euc-jp" => 51932, "gb2312" | "gbk" | "gb18030" => 936, "big5" => 950, "euc-kr" => 949, _ => 65001,
    };
    if cp == 65001 { return String::from_utf8_lossy(b).into_owned(); }
    unsafe {
        let n = MultiByteToWideChar(cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, None);
        if n <= 0 { return String::from_utf8_lossy(b).into_owned(); }
        let mut w = vec![0u16; n as usize];
        MultiByteToWideChar(cp, MULTI_BYTE_TO_WIDE_CHAR_FLAGS(0), b, Some(&mut w));
        String::from_utf16_lossy(&w)
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;
    /// Прогоняет страницу через настоящий движок и возвращает правый и нижний край текста
    fn extent(html: &str) -> (f32, f32) {
        let (tx, rx) = std::sync::mpsc::channel(); let tx = std::sync::Mutex::new(tx);
        let e = Engine::start(Opts { dark: false, block: true, images: false, js: true, row: 0 }, 400.0, 10.0, move |v| { let _ = tx.lock().unwrap().send(v); });
        e.send(Cmd::Html { url: Url::parse("https://test.local/").unwrap(), html: html.into() });
        let mut o = (0.0f32, 0.0f32);
        while let Ok(v) = rx.recv_timeout(std::time::Duration::from_secs(5)) { match v { Ev::List(l) => { o = (0.0, 0.0); for i in &l.items { if let Item::Text { r, .. } = &i.it { o = (o.0.max(r.x + r.w), o.1.max(r.y + r.h)); } } } Ev::Done => break, _ => {} } }
        o
    }
    #[test]
    fn nowrap_items_wrap_between() {
        let (x, y) = extent(&format!("<!doctype html><style>body{{margin:0;font:16px Arial;width:200px}}ul{{margin:0;padding:0}}li{{display:inline;white-space:nowrap}}li::after{{content:' · '}}</style><ul>{}</ul>", "<li>кошка</li>\n".repeat(12)));
        assert!(x < 215.0 && y > 60.0, "{x} {y}");
    }
    #[test]
    fn nowrap_span_moves_to_next_line() {
        let (x, y) = extent("<!doctype html><body style='margin:0;font:16px Arial;width:145px'>На ярмарке в <i style='white-space:nowrap'>(на иллюстрации)</i>");
        assert!(x < 146.0 && y > 30.0, "{x} {y}");
    }
}
