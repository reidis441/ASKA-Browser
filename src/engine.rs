//! Поток движка: по одному на вкладку. Получает команды, отдаёт готовый display list.
use crate::css::{Env, Sheet};
use crate::dom::*;
use crate::img::Img;
use crate::layout::{Ctx, ImgInfo};
use crate::net::{self, NetErr, Req};
use crate::paint::*;
use crate::style::Styler;
use crate::text::Fonts;
use crate::url::Url;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::mpsc::*;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Opts { pub dark: bool, pub block: bool, pub images: bool }
#[derive(Clone, Debug)]
pub enum Key { Char(String), Back, Delete, Left, Right, Up, Down, Home, End, Enter, Tab, SelectAll, Escape, /// true — вырезать
    Copy(bool) }
pub enum Cmd {
    Load { url: Url, post: Option<(String, Vec<u8>)>, referrer: Option<Url>, allow_http: bool },
    /// Встроенная страница: HTML сгенерирован самим браузером
    Html { url: Url, html: String },
    Resize(f32, f32), Opts(Opts), Click(Id), Choose(Id, usize), Key(Key), Blur, Stop, Quit,
    Main(u64, std::result::Result<Page, NetErr>), Css(u64, usize, std::result::Result<net::Body, NetErr>), Pic(u64, String, Option<Pic>),
}
pub enum Pic { Raster(Img), Svg(String) }
pub enum Page { Doc { url: Url, status: u32, ctype: String, body: Vec<u8> }, Download { url: Url, name: Option<String>, size: Option<u64> } }
pub enum Ev {
    Loading(Url), Commit { url: Url, title: String }, List(Arc<List>), Done, Failed { url: Url, err: NetErr }, Download { url: Url, name: Option<String>, size: Option<u64>, referrer: Option<Url> },
    Navigate { url: Url, post: Option<(String, Vec<u8>)> }, Menu { node: Id, items: Vec<String>, sel: usize }, Focus(bool), Blocked(u32), Copy(String), Crashed,
}

pub struct Engine { pub tx: Sender<Cmd> }
impl Engine {
    pub fn start(o: Opts, w: f32, h: f32, ev: impl Fn(Ev) + Send + Sync + 'static) -> Engine {
        let (tx, rx) = channel();
        let t2 = tx.clone();
        let ev = Arc::new(ev);
        // Большой стек только резервируется; память выделяется по мере использования.
        let _ = std::thread::Builder::new().name("engine".into()).stack_size(64 << 20).spawn(move || {
            let e2 = ev.clone();
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || { if let Ok(f) = Fonts::new() { Run { tx: t2, ev: e2, fonts: f, o, vw: w, vh: h, gen: 0, doc: None, blocked: 0, referrer: None }.run(rx); } }));
            if r.is_err() { ev(Ev::Crashed); }
        });
        Engine { tx }
    }
    pub fn send(&self, c: Cmd) { let _ = self.tx.send(c); }
}
impl Drop for Engine { fn drop(&mut self) { let _ = self.tx.send(Cmd::Quit); } }

struct Doc { url: Url, base: Url, dom: Dom, sheets: Vec<Option<Rc<Sheet>>>, pending: usize, imports: usize, deadline: Instant, shown: bool, dirty: bool, last: Instant, cost: Duration, images: HashMap<String, Option<ImgInfo>>, data: HashMap<String, Arc<Img>>, wait_img: usize, focus: Option<Focus>, title: String, done: bool }

struct Run<F: Fn(Ev) + Send + Sync + 'static> { tx: Sender<Cmd>, ev: Arc<F>, fonts: Fonts, o: Opts, vw: f32, vh: f32, gen: u64, doc: Option<Doc>, blocked: u32, referrer: Option<Url> }

impl<F: Fn(Ev) + Send + Sync + 'static> Run<F> {
    fn run(&mut self, rx: Receiver<Cmd>) {
        loop {
            let wait = match &self.doc {
                Some(d) if !d.shown => d.deadline.saturating_duration_since(Instant::now()),
                Some(d) if d.dirty => (d.last + (d.cost * 4).max(Duration::from_millis(60))).saturating_duration_since(Instant::now()),
                _ => Duration::from_secs(3600),
            };
            let c = match rx.recv_timeout(wait) { Ok(c) => Some(c), Err(RecvTimeoutError::Timeout) => None, Err(_) => return };
            if let Some(c) = c { if !self.cmd(c) { return; } while let Ok(c) = rx.try_recv() { if !self.cmd(c) { return; } } }
            let now = Instant::now();
            let render = match &self.doc { Some(d) => (!d.shown && (d.pending == 0 || now >= d.deadline)) || (d.shown && d.dirty && now >= d.last + (d.cost * 4).max(Duration::from_millis(60))), None => false };
            if render { self.render(); }
            if let Some(d) = &mut self.doc { if d.shown && !d.dirty && d.pending == 0 && d.wait_img == 0 && !d.done { d.done = true; (self.ev)(Ev::Done); } }
        }
    }
    fn cmd(&mut self, c: Cmd) -> bool {
        match c {
            Cmd::Quit => return false,
            Cmd::Load { url, post, referrer, allow_http } => {
                self.gen += 1;
                let (g, tx) = (self.gen, self.tx.clone());
                (self.ev)(Ev::Loading(url.clone()));
                self.referrer = referrer.clone();
                net::spawn(move || { let r = load(Req { url, post, referrer, accept: "text/html,application/xhtml+xml,image/avif,image/webp,*/*;q=0.8", allow_http, ..Default::default() }); let _ = tx.send(Cmd::Main(g, r)); });
            }
            Cmd::Html { url, html } => {
                // Обновление той же встроенной страницы (например, прогресс загрузок) не теряет фокус ввода
                let keep = self.doc.as_ref().filter(|d| d.url.path == url.path && d.url.host == url.host && d.url.scheme == url.scheme).and_then(|d| d.focus.as_ref()).is_some();
                if keep { return true; }
                self.gen += 1; self.start(url, html);
            }
            Cmd::Stop => { self.gen += 1; if let Some(d) = &mut self.doc { d.pending = 0; d.wait_img = 0; d.dirty = true; } (self.ev)(Ev::Done); }
            Cmd::Main(g, r) if g == self.gen => match r {
                Ok(Page::Doc { url, ctype, body, .. }) => {
                    let main = ctype.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
                    let html = if main.starts_with("image/") && main != "image/svg+xml" { format!("<title>{}</title><body style='margin:0;background:#0b0c10;height:100vh;display:flex;align-items:center;justify-content:center'><img src='{}' style='max-width:100%;max-height:100vh'>", esc(&url.path), esc(&url.to_string())) }
                        else { let t = decode(&body, &ctype); if matches!(main.as_str(), "text/html" | "application/xhtml+xml" | "" | "image/svg+xml") || (main != "text/plain" && t.trim_start().starts_with("<!")) { t } else { format!("<title>{}</title><pre style='white-space:pre-wrap;overflow-wrap:break-word;margin:16px'>{}</pre>", esc(&url.path), esc(&t)) } };
                    self.start(url, html);
                }
                Ok(Page::Download { url, name, size }) => { let r = self.referrer.clone(); (self.ev)(Ev::Download { url, name, size, referrer: r }); (self.ev)(Ev::Done); }
                Err(e) => { let url = Url::default(); (self.ev)(Ev::Failed { url, err: e }); }
            },
            Cmd::Css(g, i, r) if g == self.gen => {
                let mut more = vec![];
                if let Some(d) = &mut self.doc {
                    d.pending = d.pending.saturating_sub(1);
                    if let Ok(b) = r {
                        let ct = b.1.iter().find(|h| h.0 == "content-type").map(|h| h.1.as_str()).unwrap_or("");
                        if ct.is_empty() || ct.contains("css") || ct.contains("plain") {
                            let s = Sheet::parse(&absolutize(&decode(&b.2, ct), &b.0));
                            if d.imports < 24 { for im in &s.imports { if let Some(u) = b.0.join(im) { more.push(u); d.imports += 1; } } }
                            d.sheets[i] = Some(Rc::new(s));
                        }
                    }
                    d.dirty = true;
                }
                for u in more { self.css(u, None); }
            }
            Cmd::Pic(g, u, p) if g == self.gen => if let Some(d) = &mut self.doc {
                d.wait_img = d.wait_img.saturating_sub(1);
                let info = match p {
                    Some(Pic::Raster(i)) => { let r = ImgInfo { w: i.w as f32, h: i.h as f32, svg: None }; d.data.insert(u.clone(), Arc::new(i)); Some(r) }
                    Some(Pic::Svg(s)) => {
                        let dom = crate::html::parse(&s);
                        dom.find_tag(0, "svg").map(|n| {
                            let mut st = Styler::new(Env { vw: 300.0, vh: 150.0, dark: self.o.dark });
                            for x in dom.descendants(n) { if dom.tag(x) == "style" { st.add(&Sheet::parse(&dom.text_of(x)), 1); } }
                            let f = &self.fonts;
                            let ss = st.compute(&dom, &|l| f.resolve(l));
                            let v = crate::svg::from_dom(&dom, n, &ss);
                            let r = v.ratio();
                            let (w, h) = match (v.w, v.h, v.vb) { (Some(w), Some(h), _) => (w, h), (Some(w), None, _) => (w, w / r), (None, Some(h), _) => (h * r, h), (_, _, Some(b)) => (b[2], b[3]), _ => (300.0, 150.0) };
                            ImgInfo { w, h, svg: Some(Rc::new(v)) }
                        })
                    }
                    None => None,
                };
                d.images.insert(u, info);
                d.dirty = true;
            },
            Cmd::Resize(w, h) => { if (w, h) != (self.vw, self.vh) { self.vw = w; self.vh = h; self.now(); } }
            Cmd::Opts(o) => { if o != self.o { self.o = o; self.now(); } }
            Cmd::Click(n) => self.click(n),
            Cmd::Choose(n, i) => if let Some(d) = &mut self.doc { let ops: Vec<Id> = d.dom.descendants(n).into_iter().filter(|&o| d.dom.tag(o) == "option").collect(); for (k, o) in ops.iter().enumerate() { d.dom.set_attr(*o, "selected", (k == i).then_some("")); } self.now(); },
            Cmd::Key(k) => self.key(k),
            Cmd::Blur => { let had = self.doc.as_mut().map(|d| d.focus.take().is_some()).unwrap_or(false); if had { (self.ev)(Ev::Focus(false)); self.now(); } }
            _ => {}
        }
        true
    }
    fn now(&mut self) { if let Some(d) = &mut self.doc { d.dirty = true; if d.shown { d.last = Instant::now() - Duration::from_secs(60); } } }

    fn start(&mut self, url: Url, html: String) {
        let dom = crate::html::parse(&html);
        drop(html);
        let title = dom.find_tag(0, "title").map(|t| dom.text_of(t).split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
        let base = dom.descendants(0).into_iter().take(400).find(|&n| dom.tag(n) == "base").and_then(|n| dom.attr(n, "href")).and_then(|h| url.join(h)).filter(|b| b.is_web()).unwrap_or(url.clone());
        let mut css: Vec<(Option<Url>, Option<String>, String)> = vec![];
        let mut refresh = None;
        for n in dom.descendants(0) {
            match dom.tag(n) {
                "style" => css.push((None, Some(dom.text_of(n)), dom.attr(n, "media").unwrap_or("").into())),
                "link" => {
                    let rel = dom.attr(n, "rel").unwrap_or("").to_ascii_lowercase();
                    let sheet = rel.split_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate");
                    // Приём «preload, затем onload»: без скриптов такой файл — обычная таблица стилей
                    let pre = rel == "preload" && dom.attr(n, "as") == Some("style") && dom.attr(n, "onload").is_some();
                    if sheet || pre { if let Some(u) = dom.attr(n, "href").and_then(|h| base.join(h)) { let m = dom.attr(n, "media").unwrap_or(""); let m = if m == "print" && dom.attr(n, "onload").is_some() { "" } else { m }; css.push((Some(u), None, m.into())); } }
                }
                "meta" if dom.attr(n, "http-equiv").map(|h| h.eq_ignore_ascii_case("refresh")).unwrap_or(false) => { if let Some((t, u)) = dom.attr(n, "content").and_then(|c| c.split_once([';', ','])) { if t.trim().parse::<f32>().unwrap_or(99.0) <= 3.0 { let u = u.trim(); let u = if u.len() > 4 && u[..4].eq_ignore_ascii_case("url=") { &u[4..] } else { u }; refresh = base.join(u.trim_matches(|c| c == '"' || c == '\'')).filter(|x| x.is_web() && x.without_fragment() != url.without_fragment()); } } }
                _ => {}
            }
        }
        (self.ev)(Ev::Commit { url: url.clone(), title: title.clone() });
        self.blocked = 0;
        self.doc = Some(Doc { url, base: base.clone(), dom, sheets: vec![], pending: 0, imports: 0, deadline: Instant::now() + Duration::from_millis(3500), shown: false, dirty: true, last: Instant::now(), cost: Duration::ZERO, images: HashMap::new(), data: HashMap::new(), wait_img: 0, focus: None, title, done: false });
        for (u, t, m) in css {
            let bad = !m.is_empty() && !m.contains("screen") && !m.contains("all") && !m.contains('(');
            if bad { continue; }
            if let Some(t) = t { let t = absolutize(&t, &base); let src = if m.contains('(') { format!("@media {m}{{{t}}}") } else { t }; let s = Sheet::parse(&src); let im: Vec<Url> = s.imports.iter().filter_map(|i| base.join(i)).collect(); for u in im { self.css(u, None); } self.doc.as_mut().unwrap().sheets.push(Some(Rc::new(s))); }
            else if let Some(u) = u { self.css(u, Some(m)); }
        }
        if let Some(u) = refresh { (self.ev)(Ev::Navigate { url: u, post: None }); }
    }
    /// Разрешён ли сторонний запрос со страницы.
    fn allowed(&mut self, u: &Url) -> bool {
        let Some(d) = &self.doc else { return false };
        if !u.is_web() { return false; }
        if self.o.block && crate::filter::blocked(&u.host, &d.url.site()) { self.blocked += 1; (self.ev)(Ev::Blocked(self.blocked)); return false; }
        true
    }
    fn css(&mut self, u: Url, _media: Option<String>) {
        if !self.allowed(&u) { return; }
        let d = self.doc.as_mut().unwrap();
        let i = d.sheets.len();
        d.sheets.push(None);
        d.pending += 1;
        let (g, tx, top) = (self.gen, self.tx.clone(), d.url.clone());
        net::spawn(move || { let r = net::sub(&Req { url: u, referrer: Some(top.clone()), top: Some(top), accept: "text/css,*/*;q=0.1", ..Default::default() }, 8 << 20); let _ = tx.send(Cmd::Css(g, i, r)); });
    }

    fn render(&mut self) {
        let t0 = Instant::now();
        let Some(d) = &mut self.doc else { return };
        d.dirty = false; d.shown = true;
        let env = Env { vw: self.vw, vh: self.vh, dark: self.o.dark || d.url.scheme == "aska" };
        let mut st = Styler::new(env);
        for s in d.sheets.iter().flatten() { st.add(s, 1); }
        let f = &self.fonts;
        let styles = st.compute(&d.dom, &|l| f.resolve(l));
        let want: std::cell::RefCell<Vec<String>> = Default::default();
        let base = d.base.clone();
        let show = self.o.images;
        let known = &d.images;
        let res = |u: &str| -> Option<String> {
            if u.starts_with("data:") { let s = u.to_string(); if !known.contains_key(&s) { want.borrow_mut().push(s.clone()); } return Some(s); }
            let u = base.join(u)?;
            if !u.is_web() { return None; }
            let s = u.to_string();
            if !known.contains_key(&s) { want.borrow_mut().push(s.clone()); }
            Some(s)
        };
        let mut cx = Ctx { dom: &d.dom, styles: &styles, fonts: &mut self.fonts, env, images: &d.images, resolve: &res, show_images: show };
        let list = match cx.build_root() {
            Some(mut root) => { let h = cx.run(&mut root); let lres = |u: &str| base.join(u).map(|u| u.to_string()); let pres = |u: &str| if u.starts_with('#') || u.starts_with("javascript:") { lres(u) } else { res_or_link(u, &res, &base) }; let _ = &lres; Painter::new(&d.dom, &mut self.fonts, env, &d.images, &d.data, &pres, d.focus.as_ref()).run(&root, h) }
            None => List { bg: 0xffffffff, clips: vec![(R::new(-1e6, -1e6, 4e6, 1e8), 0.0)], ..Default::default() },
        };
        // Фоновые картинки известны только из стилей
        if show { for s in styles.node.iter().flatten().chain(styles.before.values()).chain(styles.after.values()) { for i in &s.bgi { if let crate::style::BgImg::Url(u) = i { res(u); } } if let Some(m) = &s.mask { res(m); } } }
        let mut w = want.into_inner();
        w.sort(); w.dedup();
        d.cost = t0.elapsed();
        d.last = Instant::now();
        (self.ev)(Ev::List(Arc::new(list)));
        for u in w.into_iter().take(600) { self.picture(u); }
    }
    fn picture(&mut self, u: String) {
        let Some(d) = &mut self.doc else { return };
        d.images.insert(u.clone(), None);
        if !u.starts_with("data:") { match Url::parse(&u) { Some(p) if self.allowed(&p) => {} _ => return } }
        let d = self.doc.as_mut().unwrap();
        d.wait_img += 1;
        let (g, tx, top) = (self.gen, self.tx.clone(), d.url.clone());
        net::spawn(move || {
            let r = (|| {
                let (b, ct) = if let Some(r) = u.strip_prefix("data:") { let (h, b) = r.split_once(',')?; (if h.contains("base64") { base64(&crate::url::percent_decode(b))? } else { crate::url::percent_decode_bytes(b) }, h.to_string()) }
                    else { let b = net::sub(&Req { url: Url::parse(&u)?, referrer: Some(top.clone()), top: Some(top), accept: "image/avif,image/webp,image/svg+xml,image/*,*/*;q=0.8", ..Default::default() }, 24 << 20).ok()?; let ct = b.1.iter().find(|h| h.0 == "content-type").map(|h| h.1.clone()).unwrap_or_default(); (b.2.clone(), ct) };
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
            ("input", "checkbox") => { let on = d.dom.attr(n, "checked").is_some(); d.dom.set_attr(n, "checked", (!on).then_some("")); if d.url.scheme == "aska" { self.submit(n); } }
            ("input", "radio") => { let name = d.dom.attr(n, "name").unwrap_or("").to_string(); for x in d.dom.descendants(0) { if d.dom.tag(x) == "input" && d.dom.attr(x, "type") == Some("radio") && d.dom.attr(x, "name") == Some(&name) { d.dom.set_attr(x, "checked", None); } } d.dom.set_attr(n, "checked", Some("")); if d.url.scheme == "aska" { self.submit(n); } }
            ("input", "submit" | "image") => { self.submit(n); return; }
            ("button", t) if t != "button" && t != "reset" => { self.submit(n); return; }
            ("summary", _) => { if let Some(p) = d.dom.parent(n) { let o = d.dom.attr(p, "open").is_some(); d.dom.set_attr(p, "open", (!o).then_some("")); } }
            ("select", _) => {
                let ops: Vec<Id> = d.dom.descendants(n).into_iter().filter(|&o| d.dom.tag(o) == "option").collect();
                let sel = ops.iter().position(|&o| d.dom.attr(o, "selected").is_some()).unwrap_or(0);
                (self.ev)(Ev::Menu { node: n, items: ops.iter().map(|&o| d.dom.text_of(o).trim().to_string()).collect(), sel });
                return;
            }
            ("input", "button" | "reset" | "file" | "range" | "color") | ("button", _) => return,
            ("input" | "textarea", _) => { let len = value(&d.dom, n).chars().count(); d.focus = Some(Focus { node: n, caret: len, all: len > 0 && d.dom.tag(n) == "input" }); (self.ev)(Ev::Focus(true)); }
            _ => return,
        }
        self.now();
    }
    fn key(&mut self, k: Key) {
        let Some(d) = &mut self.doc else { return };
        let Some(mut f) = d.focus.take() else { return };
        let area = d.dom.tag(f.node) == "textarea";
        let mut v: Vec<char> = value(&d.dom, f.node).chars().collect();
        f.caret = f.caret.min(v.len());
        let all = std::mem::replace(&mut f.all, false);
        let mut changed = false;
        match k {
            Key::Char(s) => { if all { v.clear(); f.caret = 0; } let s: Vec<char> = s.chars().filter(|c| !c.is_control() || (area && *c == '\n')).collect(); if v.len() + s.len() < 1_000_000 { let n = s.len(); v.splice(f.caret..f.caret, s); f.caret += n; changed = true; } }
            Key::Back => { if all { v.clear(); f.caret = 0; } else if f.caret > 0 { f.caret -= 1; v.remove(f.caret); } changed = true; }
            Key::Delete => { if all { v.clear(); f.caret = 0; } else if f.caret < v.len() { v.remove(f.caret); } changed = true; }
            Key::Left => f.caret = f.caret.saturating_sub(1), Key::Right => f.caret = (f.caret + 1).min(v.len()),
            Key::Home | Key::Up => f.caret = 0, Key::End | Key::Down => f.caret = v.len(),
            Key::Copy(cut) => { if all { if d.dom.attr(f.node, "type").map(|t| t.eq_ignore_ascii_case("password")) != Some(true) { (self.ev)(Ev::Copy(v.iter().collect())); if cut { v.clear(); f.caret = 0; changed = true; } } f.all = !cut; } }
            Key::SelectAll => f.all = !v.is_empty(),
            Key::Enter if area => { v.insert(f.caret, '\n'); f.caret += 1; changed = true; }
            Key::Enter => { let n = f.node; d.focus = Some(f); self.submit(n); return; }
            Key::Tab => {
                let c: Vec<Id> = d.dom.descendants(0).into_iter().filter(|&x| x == f.node || (matches!(d.dom.tag(x), "input" | "textarea") && !matches!(d.dom.attr(x, "type"), Some("hidden" | "submit" | "button" | "checkbox" | "radio" | "image" | "file")))).collect();
                let i = c.iter().position(|&x| x == f.node).unwrap_or(0);
                f.node = c[(i + 1) % c.len()]; f.caret = value(&d.dom, f.node).chars().count(); f.all = f.caret > 0;
            }
            Key::Escape => { (self.ev)(Ev::Focus(false)); self.now(); return; }
        }
        if changed {
            let s: String = v.into_iter().collect();
            if area { d.dom.nodes[f.node as usize].children.clear(); let t = d.dom.create(Data::Text(s)); d.dom.append(f.node, t); } else { d.dom.set_attr(f.node, "value", Some(&s)); }
        }
        d.focus = Some(f);
        self.now();
    }
    fn submit(&mut self, n: Id) {
        let Some(d) = &mut self.doc else { return };
        let Some(form) = d.dom.ancestor(n, |d, x| d.tag(x) == "form").or_else(|| d.dom.attr(n, "form").and_then(|f| d.dom.descendants(0).into_iter().find(|&x| d.dom.attr(x, "id") == Some(f)))) else { return };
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
        if post { (self.ev)(Ev::Navigate { url: u, post: Some(("application/x-www-form-urlencoded".into(), enc.into_bytes())) }); }
        else { u.query = Some(enc); (self.ev)(Ev::Navigate { url: u, post: None }); }
    }
    #[allow(dead_code)]
    fn title(&self) -> &str { self.doc.as_ref().map(|d| d.title.as_str()).unwrap_or("") }
}

/// Для href нужен просто адрес, для фоновых картинок — ещё и заявка на загрузку; к моменту отрисовки все картинки уже заявлены вёрсткой.
fn res_or_link(u: &str, _res: &dyn Fn(&str) -> Option<String>, base: &Url) -> Option<String> { if u.starts_with("data:") { return Some(u.into()); } base.join(u).map(|u| u.to_string()) }
fn value(d: &Dom, n: Id) -> String { if d.tag(n) == "textarea" { d.text_of(n) } else { d.attr(n, "value").unwrap_or("").into() } }
pub fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;") }

fn load(rq: Req) -> std::result::Result<Page, NetErr> {
    let mut r = net::open(&rq)?;
    let ct = r.header("content-type").unwrap_or("text/html").to_string();
    let main = ct.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let cd = r.header("content-disposition").unwrap_or("").to_string();
    let view = main.starts_with("text/") && main != "text/csv" || matches!(main.as_str(), "" | "application/xhtml+xml" | "application/json" | "application/xml" | "application/javascript" | "application/ld+json") || main.starts_with("image/");
    let size = r.header("content-length").and_then(|l| l.parse().ok());
    if cd.to_ascii_lowercase().starts_with("attachment") || !view { return Ok(Page::Download { url: r.url.clone(), name: crate::download::disposition(&cd), size }); }
    let body = r.read_all(48 << 20)?;
    Ok(Page::Doc { url: r.url.clone(), status: r.status, ctype: ct, body })
}

/// url(...) в CSS — относительно файла стилей, а не страницы.
fn absolutize(s: &str, base: &Url) -> String {
    let mut o = String::with_capacity(s.len());
    let mut r = s;
    while let Some(i) = r.find("url(") {
        o.push_str(&r[..i + 4]);
        r = &r[i + 4..];
        let t = r.trim_start();
        let q = t.chars().next().filter(|c| *c == '"' || *c == '\'');
        let body = if q.is_some() { &t[1..] } else { t };
        let e = match q { Some(q) => body.find(q), None => body.find(')') };
        let Some(e) = e else { continue };
        let u = body[..e].trim();
        if u.starts_with("data:") || u.starts_with('#') || u.is_empty() { continue; }
        if let Some(a) = base.join(u) { o.push('"'); o.push_str(&a.to_string()); o.push('"'); r = &body[e + if q.is_some() { 1 } else { 0 }..]; }
    }
    o.push_str(r);
    o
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
        let e = Engine::start(Opts { dark: false, block: true, images: false }, 400.0, 10.0, move |v| { let _ = tx.lock().unwrap().send(v); });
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
