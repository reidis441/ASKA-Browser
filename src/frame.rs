//! Встроенные страницы <iframe>. У каждой свой движок: поток, документ и скрипты. Родитель видит только готовый рисунок и сообщения postMessage.
use super::*;

/// Что запрещено песочнице
pub const SCRIPTS: u8 = 1; pub const POPUPS: u8 = 2; pub const TOP: u8 = 4; pub const FILES: u8 = 8; pub const FORMS: u8 = 16; pub const MODALS: u8 = 32;
const MAX: usize = 12; const DEEP: usize = 4;
/// Место страницы среди окон вкладки
#[derive(Clone, Debug, Default)]
pub struct Frame { /// путь от главной страницы: "/3/7"
    pub path: String, /// страницы, в которые она вложена, от ближайшей к главной
    pub anc: Vec<Url>, /// песочница без своего источника
    pub opaque: bool, /// не разрешён полный экран
    pub nofull: bool, pub deny: u8, pub name: String }
impl Frame {
    pub fn top(&self) -> Option<&Url> { self.anc.last() }
    /// Чужая для главной страницы: её cookies и хранилище отделены
    pub fn third(&self, u: &Url) -> bool { self.opaque || self.anc.iter().any(|a| a.site() != u.site()) }
}
/// Сообщение между окнами
#[derive(Clone, Debug)]
pub struct Post { pub to: String, pub from: String, pub data: String, pub origin: String, pub want: String }

static ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
pub fn next_id() -> u32 { ID.fetch_add(1, Relaxed) }

pub struct Kid { pub node: Id, pub id: u32, eng: Engine, frame: Frame, /// страница работает в другом процессе
    away: bool, src: String, pub url: Url, pub list: Option<Arc<List>>, pub sy: f32, goal: Option<f32>, size: (f32, f32), far: bool, /// страница ждёт её для события load
    counted: bool, loading: bool, pub blocked: u32, born: Instant, touch: Option<Instant>, still: bool, last: Instant }
impl Kid { fn max(&self) -> f32 { if self.still { 0.0 } else { self.list.as_ref().map(|l| (l.h - self.size.1).max(0.0)).unwrap_or(0.0) } } }

fn spawn(o: Opts, w: f32, h: f32, f: Frame, g: u64, id: u32, tx: Sender<Cmd>) -> Engine { Engine::make(o, w, h, Some(f), move |e| { let _ = tx.send(Cmd::Kid(g, id, Box::new(e))); }) }
fn denied(s: &str) -> (u8, bool) {
    let has = |k: &str| s.split_ascii_whitespace().any(|x| x.eq_ignore_ascii_case(k)); let mut d = 0;
    for (k, b) in [("allow-scripts", SCRIPTS), ("allow-popups", POPUPS), ("allow-downloads", FILES), ("allow-forms", FORMS), ("allow-modals", MODALS)] { if !has(k) { d |= b; } } if !has("allow-top-navigation") && !has("allow-top-navigation-by-user-activation") { d |= TOP; } (d, !has("allow-same-origin"))
}
/// Разрешил ли сайт встраивать свою страницу
pub fn embeddable(url: &Url, headers: &[(String, String)], anc: &[Url]) -> bool {
    let get = |n: &str| headers.iter().filter(|h| h.0 == n).map(|h| h.1.clone()).collect::<Vec<_>>();
    if let Some(ok) = crate::js::bind::Csp::ancestors(&get("content-security-policy"), url, anc) { return ok; }
    let x: Vec<String> = get("x-frame-options").iter().flat_map(|v| v.split(',').map(|s| s.trim().to_ascii_lowercase()).collect::<Vec<_>>()).collect();
    if x.iter().any(|v| v == "deny") { return false; } if x.iter().any(|v| v == "sameorigin") { return anc.iter().all(|a| crate::js::bind::origin(a) == crate::js::bind::origin(url)); } true
}

impl<F: Fn(Ev) + Send + Sync + 'static> Run<F> {
    pub(super) fn path(&self) -> &str { self.frame.as_ref().map(|f| f.path.as_str()).unwrap_or("") }
    /// Адрес страницы для сетевых запросов и адрес главной, если это встроенная страница
    pub(super) fn site(&self) -> (Url, Option<Url>) {
        let u = self.doc.as_ref().map(|d| d.url.clone()).unwrap_or_default(); let Some(f) = &self.frame else { return (u, None) };
        if f.opaque { let u = Url::parse("https://opaque.invalid/").unwrap(); return (u.clone(), Some(u)); } let far = f.anc.iter().find(|a| a.site() != u.site()).or(f.top()).cloned(); (u, far)
    }
    pub(super) fn total(&mut self) { let n = self.blocked + self.doc.as_ref().map(|d| d.kids.iter().map(|k| k.blocked).sum()).unwrap_or(0); (self.ev)(Ev::Blocked(n)); }
    fn at_node(&self, n: Id) -> Option<usize> { self.doc.as_ref()?.kids.iter().position(|k| k.node == n) }
    fn at_id(&self, id: u32) -> Option<usize> { self.doc.as_ref()?.kids.iter().position(|k| k.id == id) }

    /// Заводит, меняет и убирает встроенные страницы вслед за документом
    pub(super) fn frames(&mut self) {
        let Some(d) = &mut self.doc else { return }; if d.fver == d.dom.ver { return; } d.fver = d.dom.ver;
        let ids: Vec<Id> = (1..d.dom.nodes.len() as Id).filter(|&n| d.dom.tag(n) == "iframe" && d.dom.live(n)).collect(); if ids.is_empty() && d.kids.is_empty() { return; }
        let gone: Vec<Kid> = { let (a, b) = std::mem::take(&mut d.kids).into_iter().partition(|k| ids.contains(&k.node)); d.kids = a; b }; for k in &gone { if let Some(p) = &mut d.page { p.vm.host.kids.remove(&k.node); } if k.counted { d.wait_img = d.wait_img.saturating_sub(1); } d.dirty = true; } drop(gone);
        for n in ids {
            let d = self.doc.as_ref().unwrap(); let a = |k: &str| d.dom.attr(n, k);
            let src = if let Some(s) = a("srcdoc") { format!("\u{0}{s}") } else { let Some(u) = a("src").map(str::trim).filter(|s| !s.is_empty()).and_then(|s| d.base.join(s)).filter(|u| u.is_web()) else { continue }; u.to_string() };
            if let Some(k) = d.kids.iter().find(|k| k.node == n) { if k.src == src { continue; } } else if a("loading").is_some_and(|l| l.eq_ignore_ascii_case("lazy")) && !d.near.contains(&n) { continue; }
            self.open(n, src, None);
        }
    }
    /// Открывает адрес во встроенной странице; None — нельзя
    fn open(&mut self, n: Id, src: String, post: Option<(String, Vec<u8>)>) {
        let doc = src.strip_prefix('\u{0}').map(|s| s.to_string()); let url = if doc.is_some() { None } else { Url::parse(&src) };
        if let Some(u) = &url { if !self.may(u) { return; } } let (g, tx) = match &self.doc { Some(d) => (d.id, self.tx.clone()), None => return };
        let i = match self.at_node(n) { Some(i) => i, None => {
            let d = self.doc.as_ref().unwrap(); if d.kids.len() >= MAX { return; } let me = self.frame.clone().unwrap_or_default(); if me.anc.len() >= DEEP { return; }
            let id = d.page.as_ref().and_then(|p| p.vm.host.kids.get(&n).copied()).unwrap_or_else(next_id);
            let (deny, opaque) = d.dom.attr(n, "sandbox").map(denied).unwrap_or((0, false)); let mut anc = vec![if me.opaque { Url::parse("https://opaque.invalid/").unwrap() } else { d.url.clone() }]; anc.extend(me.anc.iter().cloned());
            let f = Frame { path: format!("{}/{id}", me.path), anc, opaque: opaque || me.opaque, nofull: me.nofull || d.dom.attr(n, "allowfullscreen").is_none() && !d.dom.attr(n, "allow").is_some_and(|a| a.contains("fullscreen")), deny: deny | me.deny, name: d.dom.attr(n, "name").unwrap_or("").into() }; let still = d.dom.attr(n, "scrolling").is_some_and(|s| s.eq_ignore_ascii_case("no"));
            let size = d.list.as_ref().and_then(|l| l.frames.iter().find(|x| x.0 == n)).map(|x| (x.1.w, x.1.h)).unwrap_or((300.0, 150.0)); let eng = spawn(self.o.clone(), size.0, size.1, f.clone(), g, id, tx.clone()); if self.veil { eng.send(Cmd::Show(false)); }
            let now = Instant::now(); let d = self.doc.as_mut().unwrap(); if let Some(p) = &mut d.page { p.vm.host.kids.insert(n, id); } d.kids.push(Kid { node: n, id, eng, frame: f, away: false, src: String::new(), url: Url::default(), list: None, sy: 0.0, goal: None, size, far: false, counted: false, loading: false, blocked: 0, born: now, touch: None, still, last: now }); d.kids.len() - 1
        } };
        let (o, veil) = (self.o.clone(), self.veil); let d = self.doc.as_mut().unwrap(); let k = &mut d.kids[i];
        // Содержимое srcdoc принадлежит этой странице: чужому процессу его не отдают
        if k.away && doc.is_some() { k.eng = spawn(o, k.size.0, k.size.1, k.frame.clone(), g, k.id, tx); k.away = false; if veil { k.eng.send(Cmd::Show(false)); } if k.far { k.eng.send(Cmd::Far(true)); } }
        k.src = src; k.loading = true; k.born = Instant::now(); if !k.counted && !d.done { k.counted = true; d.wait_img += 1; } d.dirty = true;
        match (url, doc) { (Some(url), _) => k.eng.send(Cmd::Load { url, post, referrer: Some(d.url.clone()), allow_http: false }), (_, Some(html)) => k.eng.send(Cmd::Inner { url: d.url.clone(), base: d.base.clone(), html, csp: d.csp.clone() }), _ => {} }
    }
    /// Фильтр трекеров, политика страницы и защита от вложения страницы в саму себя
    fn may(&mut self, u: &Url) -> bool {
        if !self.allowed(u) { return false; } let Some(d) = &self.doc else { return false }; let same = |a: &Url| a.without_fragment() == u.without_fragment();
        d.policy.frame(u, &d.url) && !same(&d.url) && !self.frame.as_ref().is_some_and(|f| f.anc.iter().any(same))
    }
    /// Ссылка или форма, нацеленная на встроенную страницу по имени
    pub(super) fn named(&mut self, name: &str, u: &Url, post: Option<(String, Vec<u8>)>) -> bool {
        if name.is_empty() || name.starts_with('_') { return false; } let Some(d) = &self.doc else { return false }; let Some(n) = d.dom.descendants(0).into_iter().find(|&n| d.dom.tag(n) == "iframe" && d.dom.attr(n, "name") == Some(name)) else { return false };
        self.open(n, u.to_string(), post); if let (Some(i), Some(d)) = (self.at_node(n), &mut self.doc) { let s = d.dom.attr(n, "src").and_then(|s| d.base.join(s)).map(|u| u.to_string()); if let Some(s) = s { d.kids[i].src = s; } } true
    }
    pub(super) fn goto(&mut self, path: &str, u: Url) { let me = self.path().to_string(); let Some(id) = path.strip_prefix(&me).and_then(|r| r.strip_prefix('/')).and_then(|r| r.parse().ok()) else { return }; if let Some(i) = self.at_id(id) { if self.may(&u) { let d = self.doc.as_mut().unwrap(); let r = d.url.clone(); let k = &mut d.kids[i]; k.loading = true; k.eng.send(Cmd::Load { url: u, post: None, referrer: Some(r), allow_http: false }); } } }

    /// Доставляет сообщение адресату: этой странице, вложенной или вверх
    pub(super) fn route(&mut self, p: Post) {
        use crate::js::vm::Value; let me = self.path().to_string();
        if p.to == me { let own = self.origin(); if p.want == "*" || p.want == own { self.js(|s| { s.js("posted", &[Value::s(&p.data), Value::s(&p.origin), Value::s(&p.from)]); }); } return; }
        match p.to.strip_prefix(&me).and_then(|r| r.strip_prefix('/')).and_then(|r| r.split('/').next()).and_then(|r| r.parse().ok()) { Some(id) => if let Some(i) = self.at_id(id) { self.doc.as_ref().unwrap().kids[i].eng.send(Cmd::Post(p)); }, None => if self.frame.is_some() { (self.ev)(Ev::Post(p)); } }
    }
    pub(super) fn origin(&self) -> String { if self.frame.as_ref().is_some_and(|f| f.opaque) { "null".into() } else { self.doc.as_ref().map(|d| crate::js::bind::origin(&d.url)).unwrap_or_default() } }

    pub(super) fn kid(&mut self, id: u32, ev: Ev) {
        let Some(i) = self.at_id(id) else { return }; let d = self.doc.as_mut().unwrap(); let k = &mut d.kids[i]; let touched = k.touch.is_some_and(|t| t.elapsed() < Duration::from_secs(10));
        match ev {
            Ev::List(l) => { k.list = Some(l); k.sy = k.sy.min(k.max()); if !k.far { d.dirty = true; } }
            Ev::Failed { err: NetErr::Foreign(t), .. } => { if let Some(gu) = crate::guest::get() { let (o, veil, g, tx) = (self.o.clone(), self.veil, d.id, self.tx.clone()); gu.new_kid(k.id, move |e| { let _ = tx.send(Cmd::Kid(g, id, Box::new(e))); }, t, k.frame.clone(), k.size, o, d.csp.clone()); k.eng = Engine::away(k.id); k.away = true; if veil { k.eng.send(Cmd::Show(false)); } if k.far { k.eng.send(Cmd::Far(true)); } } }
            Ev::Loading(_) if k.away => k.loading = true,
            Ev::Seal(what, _) => match what { 0 => { self.menu = Some(id); (self.ev)(ev); } 1 => if touched { (self.ev)(ev); }, 2 => { self.loaded(i); if touched { (self.ev)(ev); } } _ => (self.ev)(ev) },
            Ev::Commit { url, .. } => { k.url = url; k.sy = 0.0; k.goal = None; }
            Ev::Hist { url, .. } => k.url = url,
            Ev::Done => self.loaded(i), Ev::Failed { .. } => { k.list = None; d.dirty = true; self.loaded(i); }
            Ev::Navigate { url, post, .. } => {
                if post.is_none() && url.fragment.is_some() && url.without_fragment() == k.url.without_fragment() { let y = k.list.as_ref().and_then(|l| l.anchors.get(&crate::url::percent_decode(url.fragment.as_deref().unwrap_or("")))).copied(); if let Some(y) = y { self.slide(i, y); } return; }
                let r = k.url.clone(); if self.may(&url) { let k = &mut self.doc.as_mut().unwrap().kids[i]; k.loading = true; k.eng.send(Cmd::Load { url, post, referrer: Some(r), allow_http: false }); }
            }
            Ev::Scroll(y, smooth) => if smooth { let m = k.max(); k.goal = Some(y.clamp(0.0, m)); d.dirty = true; } else { self.slide(i, y); },
            Ev::Menu { node, items, sel } => { self.menu = Some(id); (self.ev)(Ev::Menu { node, items, sel }); }
            Ev::Sign(_) => {}
            Ev::Focus(on) => if self.key == Some(id) { (self.ev)(Ev::Focus(on)); },
            Ev::Held => if self.grab == Some(id) { (self.ev)(ev); },
            Ev::Roll(_, 0.0) => {}
            Ev::Roll(_, dy) => { let m = k.max(); if m > 0.0 { k.goal = Some((k.goal.unwrap_or(k.sy) + dy).clamp(0.0, m)); d.dirty = true; } else { (self.ev)(ev); } }
            Ev::Blocked(n) => { k.blocked = n; self.total(); }
            Ev::Download { url, name, size, referrer } => { self.loaded(i); if touched { (self.ev)(Ev::Download { url, name, size, referrer }); } }
            Ev::Open(..) | Ev::Copy(_) => if touched { (self.ev)(ev); }, Ev::Say(_) => (self.ev)(ev), Ev::Unkey(..) => if self.key == Some(id) { (self.ev)(ev); },
            Ev::Top(url, post) => if touched { if self.frame.is_some() { (self.ev)(Ev::Top(url, post)); } else { (self.ev)(Ev::Navigate { url, post, replace: false }); } },
            Ev::Post(p) => self.route(p),
            Ev::Crashed => { self.loaded(i); if let Some(d) = &mut self.doc { if i < d.kids.len() { d.kids[i].list = None; d.dirty = true; } } }
            Ev::Loading(_) | Ev::Title(_) | Ev::Go(_) | Ev::Icon(..) | Ev::Pix(..) => {} Ev::Film(..) => (self.ev)(ev),
            Ev::Full(on) => { let n = k.node; if on && !touched { k.eng.send(Cmd::Full(false)); return; } self.js(|p| { let x = p.node(Some(n)); p.js("kidFull", &[x, crate::js::vm::Value::Bool(on)]) }); self.now(); }
        }
    }
    fn loaded(&mut self, i: usize) { let d = self.doc.as_mut().unwrap(); let k = &mut d.kids[i]; let n = k.node; if std::mem::take(&mut k.counted) { d.wait_img = d.wait_img.saturating_sub(1); } if std::mem::take(&mut k.loading) { self.js(|p| p.fire(n, "load")); } }
    /// Слишком долгая встроенная страница не задерживает основную
    pub(super) fn patience(&mut self) { if let Some(d) = &mut self.doc { for k in &mut d.kids { if k.counted && k.born.elapsed() > Duration::from_secs(6) { k.counted = false; d.wait_img = d.wait_img.saturating_sub(1); } } } }
    pub(super) fn waiting(&self) -> bool { self.doc.as_ref().is_some_and(|d| d.kids.iter().any(|k| k.counted)) }
    fn slide(&mut self, i: usize, y: f32) { let d = self.doc.as_mut().unwrap(); let k = &mut d.kids[i]; let y = y.clamp(0.0, k.max()); k.goal = None; if y != k.sy { k.sy = y; k.eng.send(Cmd::Scroll(y)); d.dirty = true; d.asap = true; } }
    pub(super) fn sliding(&self) -> bool { self.doc.as_ref().is_some_and(|d| d.kids.iter().any(|k| k.goal.is_some())) }
    /// Шаг плавной прокрутки перед рисованием и сами рисунки
    pub(super) fn pictures(&mut self) {
        let Some(d) = &mut self.doc else { return }; let now = Instant::now(); let mut m = HashMap::new();
        for k in &mut d.kids { if let Some(y) = k.goal { let t = 1.0 - (-(k.last.elapsed().as_secs_f32().min(0.05)) * 17.0).exp(); let y = y.min(k.max()); let s = k.sy + (y - k.sy) * t; k.sy = if (s - y).abs() < 0.5 { k.goal = None; y } else { s }; k.eng.send(Cmd::Scroll(k.sy)); } k.last = now; if let Some(l) = &k.list { m.insert(k.node, (l.clone(), k.sy, k.max())); } }
        self.view.borrow_mut().frames = m;
    }
    /// Размеры, видимость и отложенная загрузка — по последнему рисунку страницы
    pub(super) fn near(&mut self) {
        let vh = self.vh; let Some(d) = &mut self.doc else { return }; let Some(l) = d.list.clone() else { return }; if l.frames.is_empty() && d.kids.is_empty() { return; } let mut more = false;
        for (n, r, _, layer) in &l.frames { let y = r.y - l.off(*layer, d.scroll); if d.kids.iter().all(|k| k.node != *n) && y < vh * 3.0 && d.near.insert(*n) { more = true; }
            if let Some(k) = d.kids.iter_mut().find(|k| k.node == *n) { let s = (r.w.max(0.0), r.h.max(0.0)); if s != k.size { k.size = s; k.eng.send(Cmd::Resize(s.0, s.1)); } } }
        for k in &mut d.kids { let on = l.frames.iter().any(|(n, r, _, layer)| { let y = r.y - l.off(*layer, d.scroll); *n == k.node && r.w > 1.0 && r.h > 1.0 && y < vh + 300.0 && y + r.h > -300.0 }); if on == k.far { k.far = !on; k.eng.send(Cmd::Far(!on)); d.dirty |= on; } }
        if more { d.fver = u64::MAX; self.frames(); }
    }
    pub(super) fn tell(&self, f: impl Fn() -> Cmd) { if let Some(d) = &self.doc { for k in &d.kids { k.eng.send(f()); } } }

    /// Точка окна в координатах встроенной страницы
    fn inside(&self, i: usize, x: f32, y: f32) -> (f32, f32) { let d = self.doc.as_ref().unwrap(); let Some(l) = &d.list else { return (x, y) }; l.frames.iter().find(|f| f.0 == d.kids[i].node).map(|f| (x - f.1.x, y + l.off(f.3, d.scroll) - f.1.y)).unwrap_or((-1.0, -1.0)) }
    fn under(&self, x: f32, y: f32) -> Option<usize> { let d = self.doc.as_ref()?; if d.kids.is_empty() { return None; } let n = self.view.borrow_mut().hit(&d.dom, x, y + d.scroll, 0.0, d.scroll)?; self.at_node(n) }
    /// Мышь над встроенной страницей. true — событие ушло ей
    pub(super) fn mouse(&mut self, k: Mouse, x: f32, y: f32, b: u8, m: u8, n: u32) -> bool {
        self.at = (x, y); let i = match self.grab.and_then(|g| self.at_id(g)) { Some(i) => Some(i), None if k == Mouse::Leave => None, None => self.under(x, y) }; let id = i.map(|i| self.doc.as_ref().unwrap().kids[i].id);
        if self.over != id { if let Some(j) = self.over.and_then(|o| self.at_id(o)) { self.doc.as_ref().unwrap().kids[j].eng.send(Cmd::Mouse(Mouse::Leave, -1.0, -1.0, 0, m, 1)); } self.over = id; }
        if k == Mouse::Down { self.grab = id; if self.key != id { if let Some(j) = self.key.and_then(|o| self.at_id(o)) { self.doc.as_ref().unwrap().kids[j].eng.send(Cmd::Blur); (self.ev)(Ev::Focus(false)); } self.key = id; if id.is_some() && self.blur() { (self.ev)(Ev::Focus(false)); self.now(); } } } else if k == Mouse::Up { self.grab = None; }
        let Some(i) = i else { return false }; let (lx, ly) = self.inside(i, x, y); let q = &mut self.doc.as_mut().unwrap().kids[i]; if matches!(k, Mouse::Down | Mouse::Up) { q.touch = Some(Instant::now()); } q.eng.send(Cmd::Mouse(k, lx, ly, b, m, n)); k != Mouse::Leave
    }
    /// Щелчок по странице без скриптов: то, что для обычной вкладки делает окно
    pub(super) fn plain(&mut self, x: f32, y: f32, b: u8, m: u8) {
        let Some(d) = &self.doc else { return }; let Some(l) = d.list.clone() else { return }; let sy = d.scroll; let Some(h) = l.hits.iter().rev().find(|h| { let q = y + l.off(h.layer, sy); h.r.has(x, q) && l.clips[h.clip as usize].0.has(x, q) }) else { return };
        match &h.kind { HitKind::Link(u) => if let Some(u) = Url::parse(u).filter(|u| u.is_web()) { let t = d.dom.descendants(0).into_iter().filter(|&n| d.dom.tag(n) == "a").find(|&n| d.dom.attr(n, "href").and_then(|h| d.base.join(h)).is_some_and(|x| x == u)).and_then(|n| d.dom.attr(n, "target")).unwrap_or("").to_ascii_lowercase(); if b == 1 || m & 1 != 0 || !matches!(t.as_str(), "" | "_self" | "_top" | "_parent") { self.out(Out::Open(u, b == 1 || m & 1 != 0)); } else if t == "_top" || t == "_parent" { self.out(Out::Top(u)); } else { (self.ev)(Ev::Navigate { url: u, post: None, replace: false }); } }, HitKind::Node(n) if b == 0 => { let n = *n; self.click(n); self.changed(); } _ => {} }
    }
    /// Клавиши и выбор в списке уходят странице, с которой работают
    pub(super) fn pass(&mut self, c: Cmd) -> Option<Cmd> {
        let id = match &c { Cmd::Key(_) | Cmd::Press { .. } | Cmd::Release { .. } | Cmd::Blur => self.key, Cmd::Choose(..) => self.menu.take(), _ => None }; if matches!(c, Cmd::Blur) { self.key = None; }
        let Some(i) = id.and_then(|i| self.at_id(i)) else { return Some(c) }; let k = &mut self.doc.as_mut().unwrap().kids[i]; k.touch = Some(Instant::now()); if matches!(c, Cmd::Blur) { (self.ev)(Ev::Focus(false)); } k.eng.send(c); None
    }
    pub(super) fn wheel(&mut self, n: Id, dx: f32, dy: f32) -> bool {
        let Some(i) = self.at_node(n) else { return false }; let (x, y) = self.inside(i, self.at.0, self.at.1); let d = self.doc.as_mut().unwrap(); let k = &mut d.kids[i];
        if let Some(l) = k.list.as_ref().filter(|l| l.wheel > 0) { let g = l.grabbed(x, y, k.sy); k.eng.send(Cmd::Roll(x, y, dx, dy, 0)); if g { return true; } }
        if let Some(a) = k.list.as_ref().and_then(|l| l.area(x, y, k.sy, dx, dy)) { k.eng.send(Cmd::Wheel(a.node, dx, dy)); } else { let m = k.max(); k.goal = Some((k.goal.unwrap_or(k.sy) + dy).clamp(0.0, m)); d.dirty = true; } true
    }
    pub(super) fn keys(&self) -> bool { self.key.and_then(|i| self.at_id(i)).is_some_and(|i| self.doc.as_ref().unwrap().kids[i].list.as_ref().is_some_and(|l| l.keys)) }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn u(s: &str) -> Url { Url::parse(s).unwrap() }
    #[test] fn embedding() {
        let h = |k: &str, v: &str| vec![(k.to_string(), v.to_string())]; let me = u("https://a.com/x"); let own = [u("https://a.com/")]; let far = [u("https://b.org/")];
        assert!(embeddable(&me, &[], &far)); assert!(!embeddable(&me, &h("x-frame-options", "DENY"), &own)); assert!(embeddable(&me, &h("x-frame-options", "SAMEORIGIN"), &own)); assert!(!embeddable(&me, &h("x-frame-options", "SAMEORIGIN"), &far));
        let c = h("content-security-policy", "frame-ancestors 'self' https://*.b.org https://b.org"); assert!(embeddable(&me, &c, &far)); assert!(embeddable(&me, &c, &own)); assert!(!embeddable(&me, &c, &[u("https://b.org/"), u("https://evil.net/")])); assert!(!embeddable(&me, &h("content-security-policy", "frame-ancestors 'none'"), &own));
    }
    #[test] fn sandbox() { assert_eq!(denied("allow-scripts allow-same-origin").0 & SCRIPTS, 0); assert!(!denied("allow-scripts allow-same-origin").1); let d = denied(""); assert!(d.1 && d.0 == SCRIPTS | POPUPS | TOP | FILES | FORMS | MODALS); }
    #[test] fn storage_split() { let f = Frame { anc: vec![u("https://news.de/")], ..Default::default() }; assert!(f.third(&u("https://ads.com/"))); assert!(!f.third(&u("https://x.news.de/"))); }
}
