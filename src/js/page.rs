//! Жизнь страницы со скриптами: порядок выполнения <script>, модули, ответы сети, события, таймеры.
//! Всё выполняется в потоке движка вкладки; наружу уходят только заявки (`asks`, `Host::out`).
use super::{bind::{self, js, report, wrap, Out}, lib::u8a, vm::{Value::*, *}};
use crate::{dom::*, net::Fetched, url::Url, view::View};
use std::{cell::RefCell, collections::{HashMap, VecDeque}, rc::Rc, sync::{atomic::AtomicU8, Arc}, time::{Duration, Instant}};

struct Src { n: Id, kind: u8, url: Option<Url>, /// None — ещё грузится
    text: Option<Result<String, ()>>, parser: bool }
enum Want { Script(Id), Module(String), Fetch(u32) }
/// Что нужно загрузить
pub enum Ask { Script { url: Url, integrity: String, cors: bool }, Module(Url), Fetch(bind::NetReq) }
pub enum Got { Text(Result<String, ()>), Data(Option<Fetched>) }
pub struct Page {
    pub vm: Vm, /// 0 — выполняются обычные скрипты, 1 — отложенные, 2 — ждём картинки, 3 — загружена
    pub stage: u8, pub asks: Vec<(u32, Ask)>, sync: VecDeque<Src>, defer: VecDeque<Src>, late: Vec<Src>, mods: Vec<(Gc, Id, bool, Instant)>, want: HashMap<u32, Want>, seq: u32, pub born: Instant, pub loads: Vec<(Id, bool)>, pub pics: HashMap<String, bool>, pub scrolled: bool, pub t: Duration,
}
/// Текст из адреса data:
fn data(u: &str) -> Option<String> { let (h, b) = u.split_once(',')?; let b = b.split('#').next()?; if h.ends_with(";base64") { crate::engine::base64(&crate::url::percent_decode(b)).map(|b| String::from_utf8_lossy(&b).into_owned()) } else { Some(crate::url::percent_decode(b)) } }
/// Есть ли на странице что выполнять
pub fn needed(d: &Dom) -> bool { (1..d.nodes.len() as Id).any(|n| match &d.node(n).data { Data::Element { tag, attrs, .. } => matches!(&**tag, "video" | "audio") || (**tag == *"script" && matches!(bind::kind(d, n), 1 | 2)) || attrs.iter().any(|a| a.0.len() > 4 && a.0.starts_with("on")), _ => false }) }
impl Page {
    pub fn new(dom: Dom, view: Rc<RefCell<View>>, url: Url, base: Url, csp: bind::Csp, frame: Option<crate::engine::frame::Frame>, referrer: String, stop: Arc<AtomicU8>) -> Page {
        let mut h = bind::Host::default(); h.page = true; h.dom = dom; h.view = Some(view); h.url = url; h.base = base.clone(); h.csp = csp; h.frame = frame; h.log = std::env::var_os("ASKA_JS_LOG").is_some();
        let mut vm = Vm::new(h); vm.stop = Some(stop); vm.mods.base = base.to_string(); let d = vm.host.dollar.unwrap(); vm.set_s(d, "referrer", Value::s(&referrer));
        Page { vm, stage: 0, asks: vec![], sync: VecDeque::new(), defer: VecDeque::new(), late: vec![], mods: vec![], want: HashMap::new(), seq: 0, born: Instant::now(), loads: vec![], pics: HashMap::new(), scrolled: false, t: Duration::ZERO }
    }
    /// Фоновый скрипт: ни документа, ни раскладки
    pub fn worker(url: Url, csp: bind::Csp, frame: Option<crate::engine::frame::Frame>, stop: Arc<AtomicU8>) -> Page {
        let mut h = bind::Host::default(); h.page = true; h.worker = true; h.url = url.clone(); h.base = url.clone(); h.csp = csp; h.frame = frame; h.log = std::env::var_os("ASKA_JS_LOG").is_some(); let mut vm = Vm::new(h); vm.stop = Some(stop); vm.mods.base = url.to_string();
        Page { vm, stage: 3, asks: vec![], sync: VecDeque::new(), defer: VecDeque::new(), late: vec![], mods: vec![], want: HashMap::new(), seq: 0, born: Instant::now(), loads: vec![], pics: HashMap::new(), scrolled: false, t: Duration::ZERO }
    }
    /// Раскладывает скрипты разметки по очередям
    pub fn begin(&mut self) { let av: Vec<Id> = { let d = &self.vm.host.dom; d.descendants(0).into_iter().filter(|n| matches!(d.tag(*n), "video" | "audio")).collect() }; for n in av { let x = self.node(Some(n)); self.js("avIn", &[x]); } let mut n = Some(0); let mut v = vec![]; let d = &self.vm.host.dom; while let Some(x) = n { if d.tag(x) == "script" && bind::kind(d, x) > 0 { v.push(x); } n = d.next(x, 0); } // Карты импорта нужны до разбора первого модуля
        for &n in &v { if bind::kind(&self.vm.host.dom, n) == 3 && self.vm.host.dom.attr(n, "src").is_none() { self.vm.host.started.insert(n); let t = self.vm.host.dom.text_of(n); self.enter(|vm| bind::run_inline(vm, n, &t)); } } for n in v { if self.vm.host.started.insert(n) { self.queue(n, true); } } self.collect(); }
    fn queue(&mut self, n: Id, parser: bool) {
        let d = &self.vm.host.dom; let kind = bind::kind(d, n); let src = d.attr(n, "src").map(|s| s.trim().to_string()); let (asy, def) = (d.attr(n, "async").is_some(), d.attr(n, "defer").is_some()); let url = src.as_ref().and_then(|s| self.vm.host.base.join(s)); let bad = src.is_some() && (kind == 3 || url.as_ref().is_none_or(|u| !u.is_web() && u.scheme != "data"));
        let written = self.vm.host.written.contains(&n); let s = Src { n, kind, text: if bad { Some(Err(())) } else { None }, url: url.clone(), parser: parser || written };
        if let (Some(u), 1, false) = (url, kind, bad) { let nonce = d.attr(n, "nonce").unwrap_or("").to_string(); let (integrity, cors) = (d.attr(n, "integrity").unwrap_or("").to_string(), d.attr(n, "crossorigin").is_some()); if u.scheme == "data" { self.give(s, asy, def, parser, written); let t = data(&u.to_string()); let ok = self.vm.host.csp.script(&u, &nonce, &self.vm.host.url, !parser); self.arrive(n, t.filter(|_| ok).ok_or(())); return; }
            if self.vm.host.csp.script(&u, &nonce, &self.vm.host.url, !parser) { self.seq += 1; self.want.insert(self.seq, Want::Script(n)); self.asks.push((self.seq, Ask::Script { url: u, integrity, cors })); self.give(s, asy, def, parser, written); } else { bind::log(&self.vm, &format!("Скрипт {u} запрещён политикой сайта (CSP)")); self.give(s, asy, def, parser, written); self.arrive(n, Err(())); } return; }
        self.give(s, asy, def, parser, written);
    }
    /// Адрес модуля; встроенному придумывается свой
    fn name(&self, n: Id, u: &Option<Url>) -> String { match u { Some(u) => u.to_string(), None => format!("{}#{n}", self.vm.host.url.without_fragment()) } }
    /// Разрешён ли модуль политикой сайта
    fn permits(&self, n: Id, u: &Option<Url>, parser: bool) -> bool { let h = &self.vm.host; let nonce = h.dom.attr(n, "nonce").unwrap_or(""); match u { Some(u) => h.csp.script(u, nonce, &h.url, !parser), None => h.csp.inline(nonce, &h.dom.text_of(n), false) } }
    fn give(&mut self, s: Src, asy: bool, def: bool, parser: bool, written: bool) { let ext = s.url.is_some() || s.text.is_some(); if s.kind == 2 && !asy && parser || s.kind == 1 && def && ext && !asy && parser { if s.kind == 2 && s.text.is_none() && self.permits(s.n, &s.url, true) { let (u, n, inline) = (self.name(s.n, &s.url), s.n, s.url.is_none()); self.enter(|vm| if inline { let t = vm.host.dom.text_of(n); super::loaded(vm, &u, Ok(t)); } else { super::preload(vm, &u); }); } self.defer.push_back(s); } else if written && self.stage == 0 && !asy { self.sync.push_front(s); } else if parser && !(asy && ext) && s.kind != 2 { self.sync.push_back(s); } else { self.late.push(s); } }
    fn arrive(&mut self, n: Id, t: Result<String, ()>) { if let Some(s) = self.sync.iter_mut().chain(self.defer.iter_mut()).chain(self.late.iter_mut()).find(|s| s.n == n && s.text.is_none()) { s.text = Some(t); } }
    /// Ответ сети
    pub fn answer(&mut self, id: u32, g: Got) {
        match (self.want.remove(&id), g) {
            (Some(Want::Script(n)), Got::Text(t)) => { if t.is_err() { bind::log(&self.vm, "Скрипт не загрузился"); } self.arrive(n, t) }
            (Some(Want::Module(u)), Got::Text(t)) => { if t.is_err() { bind::log(&self.vm, &format!("Модуль {u} не загрузился")); } self.enter(|vm| super::loaded(vm, &u, t.map_err(|_| "нет ответа".into()))) }
            (Some(Want::Fetch(f)), Got::Data(r)) => self.enter(|vm| {
                let mut a = vec![Num(f as f64), Bool(r.is_none())]; let k = vm.keep.len(); if let Some(r) = r { a.push(Num(r.status as f64)); a.push(Value::s(&r.url.without_fragment().to_string())); let mut h = vec![]; for (n, v) in &r.headers { let p = vm.array(vec![Value::s(n), Value::s(v)]); vm.keep.push(p.clone()); h.push(p); } let h = vm.array(h); vm.keep.push(h.clone()); a.push(h); let b = u8a(vm, r.body); vm.keep.push(b.clone()); a.push(b); a.push(Bool(r.opaque)); }
                let r = js(vm, "net", &a); vm.keep.truncate(k); if let Err(e) = r { report(vm, e); }
            }), _ => {}
        }
    }
    /// Вход в JavaScript: лимит времени, затем микрозадачи и необработанные отказы
    pub fn enter<T>(&mut self, f: impl FnOnce(&mut Vm) -> T) -> T {
        let t0 = Instant::now(); self.vm.limit(if self.vm.host.worker { 3_600_000 } else { 10_000 }); let r = f(&mut self.vm); let bad = self.vm.run_jobs(); for e in bad { self.vm.keep.push(e.clone()); let ok = js(&mut self.vm, "rejected", &[e.clone()]); if let Ok(Bool(true)) = ok { let s = self.vm.describe(&e); bind::log(&self.vm, &format!("Необработанный отказ: {s}")); } self.vm.keep.pop(); } let _ = self.vm.run_jobs(); super::parse::flush(1 << 20); self.collect(); self.t += t0.elapsed(); r
    }
    pub fn js(&mut self, name: &str, a: &[Value]) -> Value { self.enter(|vm| match js(vm, name, a) { Ok(v) => v, Err(e) => { report(vm, e); Undef } }) }
    pub fn node(&mut self, n: Option<Id>) -> Value { match n { Some(n) => wrap(&mut self.vm, n), None => Null } }
    pub fn fire(&mut self, n: Id, ty: &str) { let t = self.node(Some(n)); if matches!(t, Null) { return; } self.js("fire", &[t, Value::s(ty)]); }
    pub fn fire_up(&mut self, n: Id, ty: &str) { let t = self.node(Some(n)); if matches!(t, Null) { return; } let o = self.vm.object(); self.vm.keep.push(Obj(o)); self.vm.set_s(o, "bubbles", Bool(true)); self.js("fire", &[t, Value::s(ty), Obj(o)]); self.vm.keep.pop(); }
    pub fn focus_from(&mut self, n: Option<Id>, old: Option<Id>) { let (a, b) = (self.node(n), self.node(old)); self.js("focusFrom", &[a, b]); }
    pub fn told(&mut self, n: u32, s: &str) { self.js("heard", &[Value::s(s), Num(n as f64)]); }
    pub fn sock(&mut self, n: u32, s: crate::ws::Say) {
        use crate::ws::Say; self.enter(|vm| { let k = vm.keep.len(); let a = match s { Say::Open(p) => vec![Num(0.0), Value::s(&p)], Say::Text(t) => vec![Num(1.0), Value::s(&t)], Say::Bin(b) => { let b = u8a(vm, b); vm.keep.push(b.clone()); vec![Num(2.0), b] } Say::Close(c, w, ok) => vec![Num(3.0), Num(c as f64), Value::s(&w), Bool(ok)] };
            let mut v = vec![Num(n as f64)]; v.extend(a); let r = js(vm, "socked", &v); vm.keep.truncate(k); if let Err(e) = r { report(vm, e); } });
    }
    /// Правка в contenteditable; для копирования возвращает текст
    pub fn edit(&mut self, op: &str, s: &str, m: u8) -> Option<String> { self.vm.host.active = Some(Instant::now()); let r = self.js("edit", &[Value::s(op), Value::s(s), Num(m as f64)]); match r { Str(s) => Some(s.s().to_string()), _ => None } }
    /// Событие paste у обычного поля: false — сайт вставит сам
    pub fn paste(&mut self, n: Id, s: &str) -> bool { let t = self.node(Some(n)); if matches!(t, Null) { return true; } !matches!(self.js("paste", &[t, Value::s(s)]), Bool(false)) }
    pub fn input(&mut self, n: Id, data: Option<&str>, ty: &str) { let t = self.node(Some(n)); if matches!(t, Null) { return; } self.js("input", &[t, data.map(Value::s).unwrap_or(Null), Value::s(ty)]); }
    /// Есть ли наблюдатели видимости и размеров
    pub fn watching(&self) -> bool { self.vm.host.eyes }
    /// Заявки, появившиеся за время работы скрипта
    fn collect(&mut self) {
        let mut rest = vec![]; for o in std::mem::take(&mut self.vm.host.out) { match o { Out::Script(n) => self.queue(n, false), Out::Net(r) => { self.seq += 1; self.want.insert(self.seq, Want::Fetch(r.id)); self.asks.push((self.seq, Ask::Fetch(r))); } Out::Abort(f) => { let k = self.want.iter().find(|(_, w)| matches!(w, Want::Fetch(x) if *x == f)).map(|x| *x.0); if let Some(k) = k { self.want.remove(&k); self.asks.retain(|a| a.0 != k); } } o => rest.push(o) } } self.vm.host.out = rest;
        for u in std::mem::take(&mut self.vm.mods.want) { self.seq += 1; let id = self.seq; match Url::parse(&u) { Some(p) if p.is_web() && self.vm.host.csp.script(&p, "", &self.vm.host.url, true) => { self.want.insert(id, Want::Module(u)); self.asks.push((id, Ask::Module(p))); } Some(p) if p.scheme == "data" && self.vm.host.csp.script(&p, "", &self.vm.host.url, true) => super::loaded(&mut self.vm, &u, data(&u).ok_or("неверный data:".into())),
            _ => super::loaded(&mut self.vm, &u, Err("адрес запрещён".into())) } }
    }
    /// Один шаг загрузки. css — таблицы стилей готовы, rest — картинки тоже. false — делать пока нечего
    pub fn step(&mut self, css: bool, rest: bool) -> bool {
        if !self.pics.is_empty() { self.pictures(); return true; }
        if let Some((n, ok)) = self.loads.pop() { self.fire(n, if ok { "load" } else { "error" }); return true; }
        if let Some(i) = self.mods.iter().position(|m| self.settled(m.0) != 0) { let (g, n, _, _) = self.mods.remove(i); let ok = self.settled(g) == 1; if !ok { let e = if let Kind::Promise(p) = &mut self.vm.om(g).k { p.handled = true; p.v.clone() } else { None }; self.vm.unhandled.retain(|x| *x != g); if let Some(e) = e { self.enter(|vm| report(vm, e)); } } self.vm.keep.retain(|v| !matches!(v, Obj(x) if *x == g)); self.fire(n, if ok { "load" } else { "error" }); return true; }
        let ready = |s: &Src| s.url.is_none() || s.text.is_some() || s.kind == 2;
        if let Some(i) = self.late.iter().position(ready) { let s = self.late.remove(i); self.run(s, false); return true; }
        match self.stage {
            0 => match self.sync.front() { Some(s) => if css && ready(s) { let s = self.sync.pop_front().unwrap(); self.run(s, false); return true; }, None => { self.stage = 1; self.vm.host.ready = 1; self.js("stage", &[Value::s("interactive")]); return true; } },
            1 => match self.defer.front() { Some(s) => if css && ready(s) && (s.kind != 2 || s.text.is_some() || !self.permits(s.n, &s.url, true) || super::complete(&self.vm, &self.name(s.n, &s.url))) { let s = self.defer.pop_front().unwrap(); self.run(s, true); return true; }, None => if !self.mods.iter().any(|m| m.2 && m.3.elapsed() < Duration::from_secs(4)) { self.stage = 2; self.js("stage", &[Value::s("loaded")]); return true; } },
            2 => { let busy = !self.late.is_empty() || !rest || self.want.values().any(|w| !matches!(w, Want::Fetch(_))); if !busy || self.born.elapsed() > Duration::from_secs(12) { self.stage = 3; self.vm.host.ready = 2; self.js("stage", &[Value::s("complete")]); return true; } }
            _ => {}
        }
        false
    }
    fn settled(&self, g: Gc) -> u8 { if let Kind::Promise(p) = &self.vm.o(g).k { p.st } else { 1 } }
    fn run(&mut self, s: Src, defer: bool) {
        let Src { n, kind, url, text, parser } = s;
        if kind == 2 { if matches!(text, Some(Err(_))) || !self.permits(n, &url, parser) { if url.is_some() { self.fire(n, "error"); } return; } let u = self.name(n, &url); let inline = (url.is_none() && !defer).then(|| self.vm.host.dom.text_of(n));
            let g = self.enter(|vm| { let g = super::import_url(vm, &u); vm.keep.push(Obj(g)); if let Some(t) = inline { vm.mods.want.retain(|x| *x != u); super::loaded(vm, &u, Ok(t)); } g }); self.mods.push((g, n, defer, Instant::now())); return; }
        match (&url, text) {
            (Some(u), Some(Ok(t))) => { let name = u.to_string(); self.enter(|vm| { let c = vm.host.cur.replace(n); if parser { bind::write_begin(vm); } let r = vm.eval(&t, &name); if let Err(e) = r { report(vm, e); } if parser { bind::write_end(vm, n); } vm.host.cur = c; }); self.fire(n, "load"); }
            (None, None) => { let t = self.vm.host.dom.text_of(n); if !t.trim().is_empty() { self.enter(|vm| { if parser { bind::write_begin(vm); } bind::run_inline(vm, n, &t); if parser { bind::write_end(vm, n); } }); } }
            _ => self.fire(n, "error"),
        }
    }
    /// События load/error для картинок разметки
    fn pictures(&mut self) {
        let p = std::mem::take(&mut self.pics); let mut by: HashMap<String, Vec<Id>> = HashMap::new(); { let h = &self.vm.host; let mut n = Some(0); while let Some(x) = n { if h.dom.tag(x) == "img" { if let Some(u) = h.dom.attr(x, "src").and_then(|s| if s.starts_with("data:") { Some(s.to_string()) } else { h.base.join(s).map(|u| u.to_string()) }) { if p.contains_key(&u) { by.entry(u).or_default().push(x); } } } n = h.dom.next(x, 0); } }
        self.enter(|vm| for (u, ok) in p { let l: Vec<Value> = by.remove(&u).unwrap_or_default().into_iter().map(|n| wrap(vm, n)).collect(); let l = vm.array(l); vm.keep.push(l.clone()); if let Err(e) = js(vm, "imgDone", &[Value::s(&u), Bool(ok), l]) { report(vm, e); } vm.keep.pop(); });
    }
    /// Наступившие таймеры; не дольше ~12 мс подряд, чтобы страница оставалась отзывчивой
    pub fn timers(&mut self, now: Instant) -> bool {
        let t0 = Instant::now(); let mut any = false; while let Some(t) = bind::due(&mut self.vm, now) { any = true; self.enter(|vm| { let k = vm.keep.len(); vm.keep.push(t.f.clone()); vm.keep.extend(t.a.iter().cloned()); let n = std::mem::replace(&mut vm.host.nest, t.nest); let g = Obj(vm.global); if let Err(e) = vm.call(&t.f, g, &t.a) { report(vm, e); } vm.host.nest = n; vm.keep.truncate(k); }); if self.vm.killed || t0.elapsed() > Duration::from_millis(12) { break; } } any
    }
    pub fn next_timer(&self) -> Option<Instant> { self.vm.host.timers.keys().next().map(|k| k.0) }
    pub fn frame(&mut self) { let l = std::mem::take(&mut self.vm.host.raf); let t = Num(self.vm.host.t0.map(|t| t.elapsed().as_micros() as f64 / 1000.0).unwrap_or(0.0)); let k = self.vm.keep.len(); self.vm.keep.extend(l.iter().map(|x| x.1.clone())); for (_, f) in l { self.enter(|vm| { if let Err(e) = vm.call(&f, Undef, &[t.clone()]) { report(vm, e); } }); if self.vm.killed { break; } } self.vm.keep.truncate(k); }
    /// false — страница обработала колесо сама
    pub fn wheel(&mut self, x: f32, y: f32, dx: f32, dy: f32, m: u8) -> bool { !matches!(self.js("wheel", &[Num(x as f64), Num(y as f64), Num(dx as f64), Num(dy as f64), Num(m as f64)]), Bool(false)) }
    /// false — страница отменила нажатие: ни выделения, ни перетаскивания
    pub fn mouse(&mut self, kind: &str, x: f32, y: f32, b: u8, m: u8) -> bool { if kind == "up" || kind == "down" { self.vm.host.active = Some(Instant::now()); self.vm.host.touched = true; } let r = self.js("mouse", &[Value::s(kind), Num(x as f64), Num(y as f64), Num(b as f64), Num(m as f64)]); !matches!(r, Bool(false)) }
    /// true — страница не отменила действие по умолчанию
    pub fn key(&mut self, ty: &str, key: &str, code: &str, vk: u32, m: u8, rep: bool) -> bool { self.vm.host.active = Some(Instant::now()); !matches!(self.js("key", &[Value::s(ty), Value::s(key), Value::s(code), Num(vk as f64), Num(m as f64), Bool(rep)]), Bool(false)) }
    pub fn hears(&self, l: &[&str]) -> bool { l.iter().any(|x| self.vm.host.listen.contains(*x)) }
    /// Пользователь остановил загрузку
    pub fn halt(&mut self) { self.asks.clear(); self.sync.clear(); self.defer.clear(); self.late.clear(); self.want.clear(); }
}
