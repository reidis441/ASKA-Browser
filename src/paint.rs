//! Построение display list из дерева боксов. Результат передаётся UI-потоку и не ссылается на DOM.
use crate::css::Env;
use crate::dom::*;
use crate::img::Img;
use crate::layout::*;
use crate::style::*;
use crate::svg::{self, M};
use crate::text::{FontKey, Fonts};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Поворот и масштаб блока, стоящего в точке (x, y); сдвиг уже учтён в раскладке
pub fn bend(b: &LBox, x: f32, y: f32) -> Option<M> { let t = b.st.tr.as_ref()?.2; if t == SAME { return None; } let [p, q, r, s] = t.mat(); let (ox, oy) = b.st.origin.as_ref().map(|o| (o.0.or0(b.w), o.1.or0(b.h))).unwrap_or((b.w / 2.0, b.h / 2.0)); let (ox, oy) = (x + ox, y + oy); Some([p, q, r, s, ox - p * ox - r * oy, oy - q * ox - s * oy]) }
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct R { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R { R { x, y, w, h } }
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
    pub fn intersect(&self, o: &R) -> R { let (x, y) = (self.x.max(o.x), self.y.max(o.y)); R { x, y, w: ((self.x + self.w).min(o.x + o.w) - x).max(0.0), h: ((self.y + self.h).min(o.y + o.h) - y).max(0.0) } }
    /// Рамка, в которую поместится повёрнутый или растянутый прямоугольник
    pub fn bent(&self, m: M) -> R { let (x, y) = (self.x + self.w / 2.0, self.y + self.h / 2.0); let (w, h) = (m[0].abs() * self.w + m[2].abs() * self.h, m[1].abs() * self.w + m[3].abs() * self.h); R { x: m[0] * x + m[2] * y + m[4] - w / 2.0, y: m[1] * x + m[3] * y + m[5] - h / 2.0, w, h } }
    pub fn inset(&self, d: f32) -> R { R { x: self.x + d, y: self.y + d, w: self.w - 2.0 * d, h: self.h - 2.0 * d } }
}

#[derive(Clone, Debug)]
pub enum Item {
    Rect { r: R, c: Color, rad: [f32; 4] },
    Shadow { r: R, cut: R, c: Color, rad: f32, blur: f32 },
    Border { r: R, w: [f32; 4], c: [Color; 4], s: [BStyle; 4], rad: [f32; 4] },
    Gradient { r: R, rad: [f32; 4], angle: Option<f32>, stops: Vec<(f32, Color)> },
    Text { r: R, text: Arc<str>, font: Arc<FontKey>, ls: f32, c: Color, deco: u8, dc: Color },
    Image { r: R, dest: R, img: Arc<Img>, rad: [f32; 4], tile: (bool, bool) },
    Path { d: Arc<str>, m: M, fill: Option<Color>, stroke: Option<Color>, sw: f32, evenodd: bool },
    Caret { r: R, c: Color }, /// встроенная страница и её прокрутка
    Frame { r: R, list: Arc<List>, sy: f32 }, /// видео: кадры приходят отдельно
    Video { r: R, dest: R, id: u64, rad: [f32; 4] }, /// backdrop-filter: размыть уже нарисованное под блоком
    Frost { r: R, blur: f32, rad: [f32; 4] },
}
#[derive(Clone, Debug)]
pub struct DItem { pub y0: f32, pub y1: f32, pub clip: u32, /// 0 — едет со страницей, 1 — закреплён в окне, дальше — «липкие» блоки List::sticks
    pub layer: u16, /// поворот и масштаб: номер в List::bends, 0 — нет
    pub tf: u16, pub alpha: f32, pub it: Item }
#[derive(Clone, Debug, PartialEq)]
pub enum HitKind { Link(Arc<str>), Node(Id), Text, /// встроенная страница; true — под курсором ссылка или кнопка
    Frame(bool), /// блок поверх страницы (меню, окно, затемнение): закрывает собой ссылки и кнопки под ним
    Cover }
#[derive(Clone, Debug)]
pub struct Hit { pub r: R, pub clip: u32, pub layer: u16, pub kind: HitKind, pub edit: bool }
/// position: sticky у прокрутки страницы: насколько блок может сдвинуться вниз или вверх от своего места
#[derive(Clone, Copy, Debug)]
pub struct Stick { pub y: f32, pub h: f32, pub top: Option<f32>, pub bottom: Option<f32>, pub down: f32, pub up: f32 }
/// Блок с собственной прокруткой: положение и предел по обеим осям
#[derive(Clone, Copy, Debug)]
pub struct Area { pub r: R, pub clip: u32, pub layer: u16, pub node: Id, pub at: (f32, f32), pub max: (f32, f32) }
#[derive(Default, Debug)]
pub struct List { /// вместо этого списка главный процесс подставит рисунок чужой встроенной страницы с таким номером
    pub far: u32, /// скриптам нужны события мыши, движение мыши, клавиши
    pub js: bool, /// у страницы нет своего фона
    pub clear: bool, /// места встроенных страниц: узел, рамка, клип, слой
    pub frames: Vec<(Id, R, u32, u16)>, pub moves: bool, pub keys: bool, /// колесо: 1 — страница слушает, 2 — и может отменить прокрутку
    pub wheel: u8, /// места блоков, которые могут отменить прокрутку: рамка в окне прокрутки и слой
    pub grabs: Vec<(R, u16)>, /// рамки узлов для поиска элемента под курсором
    pub boxes: Vec<(R, u32, u16, Id)>, pub sticks: Vec<Stick>, pub areas: Vec<Area>, pub vh: f32, pub items: Vec<DItem>, pub clips: Vec<(R, f32)>, pub bends: Vec<M>, pub hits: Vec<Hit>, pub w: f32, pub h: f32, pub bg: Color, pub anchors: HashMap<String, f32> }

pub fn off(sticks: &[Stick], vh: f32, layer: u16, sy: f32) -> f32 {
    match layer { 0 => sy, 1 => 0.0, k => { let Some(s) = sticks.get(k as usize - 2) else { return sy }; let mut d = 0f32; if let Some(b) = s.bottom { d = d.min(sy + vh - b - s.h - s.y); } if let Some(t) = s.top { d = d.max(sy + t - s.y); } sy - d.clamp(-s.up, s.down) } }
}
impl List {
    /// Надо ли спросить страницу, прежде чем крутить колесом в этой точке
    pub fn grabbed(&self, x: f32, y: f32, sy: f32) -> bool { self.wheel == 2 || self.wheel > 0 && self.grabs.iter().any(|(r, l)| r.has(x, y + self.off(*l, sy))) }
    /// Прокрутка, с которой рисуется слой
    pub fn off(&self, layer: u16, sy: f32) -> f32 { off(&self.sticks, self.vh, layer, sy) }
    /// Самый верхний прокручиваемый блок под точкой, которому есть куда ехать
    pub fn area(&self, x: f32, y: f32, sy: f32, dx: f32, dy: f32) -> Option<&Area> { self.areas.iter().rev().find(|a| { let q = y + self.off(a.layer, sy); a.r.has(x, q) && self.clips[a.clip as usize].0.has(x, q) && (dy < 0.0 && a.at.1 > 0.5 || dy > 0.0 && a.at.1 < a.max.1 - 0.5 || dx < 0.0 && a.at.0 > 0.5 || dx > 0.0 && a.at.0 < a.max.0 - 0.5) }) }
}

pub struct Focus { pub node: Id, pub caret: usize, pub all: bool }

/// Правый нижний край содержимого блока в его координатах, с внутренним отступом
pub fn extent(b: &LBox) -> (f32, f32) {
    fn walk(b: &LBox, x: f32, y: f32, d: u32, o: &mut (f32, f32)) {
        for f in &b.frags { if let Frag::Text { x: a, y: c, w, h, .. } = f { o.0 = o.0.max(x + a + w); o.1 = o.1.max(y + c + h); } }
        for c in &b.ch { if c.st.pos == Position::Fixed { continue; } let (cx, cy) = (x + c.x, y + c.y); o.0 = o.0.max(cx + c.w); o.1 = o.1.max(cy + c.h + if c.st.out_of_flow() { 0.0 } else { c.m[2].max(0.0) }); if d < 200 && !(c.st.ofx != Overflow::Visible && c.st.ofy != Overflow::Visible) { walk(c, cx, cy, d + 1, o); } }
    }
    let mut o = (0.0, 0.0); walk(b, 0.0, 0.0, 0, &mut o); if o.1 > 0.0 { o.1 += b.p[2]; } o
}

pub struct Painter<'a> {
    pub dom: &'a Dom, pub fonts: &'a mut Fonts, pub env: Env, pub images: &'a HashMap<String, Option<ImgInfo>>, pub data: &'a HashMap<String, Arc<Img>>,
    pub resolve: &'a dyn Fn(&str) -> Option<String>, pub focus: Option<&'a Focus>, pub list: List, pub nodes: bool,
    pub pick: Option<crate::view::Pick>, pub scrolls: &'a HashMap<Id, (f32, f32)>, pub canvas: HashMap<Id, Arc<Img>>, pub media: Option<&'a crate::view::Media>, pub frames: HashMap<Id, (Arc<List>, f32, f32)>, bars: Vec<DItem>, body: Id, links: HashMap<Id, Option<Arc<str>>>, keys: HashMap<*const Style, Arc<FontKey>>, skip_bg: Id, /// место узлов в документе; считается, когда впервые понадобится
    ord: Vec<u32>,
}
#[derive(Clone, Copy)]
struct Pc { clip: u32, alpha: f32, layer: u16, /// внутри блока, обрезающего содержимое
    inner: bool, /// накопленная прокрутка и она же у содержащего блока для absolute
    off: (f32, f32), aoff: (f32, f32), /// клип ближайшего содержащего блока для absolute
    aclip: u32 }
struct Def<'b> { z: i32, node: Id, b: &'b LBox, x: f32, y: f32, pc: Pc }

impl<'a> Painter<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(dom: &'a Dom, fonts: &'a mut Fonts, env: Env, images: &'a HashMap<String, Option<ImgInfo>>, data: &'a HashMap<String, Arc<Img>>, resolve: &'a dyn Fn(&str) -> Option<String>, focus: Option<&'a Focus>, scrolls: &'a HashMap<Id, (f32, f32)>) -> Self {
        Painter { pick: None, media: None, dom, fonts, env, images, data, resolve, focus, list: List { clips: vec![(R::new(-1e6, -1e6, 4e6, 1e8), 0.0)], ..Default::default() }, nodes: false, scrolls, canvas: HashMap::new(), frames: HashMap::new(), bars: vec![], body: NONE, links: HashMap::new(), keys: HashMap::new(), skip_bg: NONE, ord: vec![] }
    }
    /// Слои с равным z-index идут в порядке документа, а не в порядке создания узлов
    fn order(&mut self, n: usize) { if n < 2 || !self.ord.is_empty() { return; } self.ord = vec![u32::MAX; self.dom.nodes.len()]; let (mut i, mut st) = (0, vec![0]); while let Some(n) = st.pop() { if self.ord[n as usize] != u32::MAX { continue; } self.ord[n as usize] = i; i += 1; st.extend(self.dom.kids(n).iter().rev()); } }
    fn place(&self, n: Id) -> u32 { self.ord.get(n as usize).copied().unwrap_or(n) }
    pub fn run(mut self, root: &LBox, height: f32) -> List {
        // Фон холста: от <html>, иначе от <body>
        let mut bg = root.st.bg;
        let mut src = root;
        if bg == CLEAR && root.st.bgi.is_empty() { if let Some(b) = root.ch.iter().find(|b| b.node != NONE && self.dom.tag(b.node) == "body") { bg = b.st.bg; src = b; self.skip_bg = b.node; } } else { self.skip_bg = root.node; }
        self.list.clear = bg & 255 == 0 && src.st.bgi.is_empty() && !(self.env.dark && root.st.color == 0xe8e8e8ff);
        self.list.bg = if bg & 255 == 255 { bg } else { blend(if self.env.dark && root.st.color == 0xe8e8e8ff { 0x121212ff } else { 0xffffffff }, bg) };
        self.list.w = self.env.vw; self.list.vh = self.env.vh;
        // overflow у <body> относится к окну, если у <html> он не задан
        if !root.st.clips() { if let Some(b) = root.ch.iter().find(|b| b.node != NONE && self.dom.tag(b.node) == "body") { self.body = b.node; } }
        let pc = Pc { clip: 0, alpha: 1.0, layer: 0, inner: false, off: (0.0, 0.0), aoff: (0.0, 0.0), aclip: 0 };
        if !src.st.bgi.is_empty() { let h = height.max(self.env.vh); self.bg_images(&src.st, R::new(0.0, 0.0, self.env.vw, h), [0.0; 4], pc); }
        self.stack(root, root.x, root.y, pc);
        if let Some((i, it)) = self.pick.take().and_then(|p| p.item) { self.list.items.insert((i + 1).min(self.list.items.len()), it); }
        let mut h = height;
        for i in &self.list.items { if i.layer == 0 && i.clip == 0 { h = h.max(i.y1); } }
        // Приложение во весь экран: страница целиком не прокручивается
        let hide = |s: &Style| s.ofy == Overflow::Hidden; if height <= self.env.vh + 1.0 && (hide(&root.st) || root.ch.iter().any(|b| b.node == self.body && self.body != NONE && hide(&b.st))) { h = self.env.vh; }
        let bars = std::mem::take(&mut self.bars); self.list.items.extend(bars);
        self.list.h = h;
        self.list
    }
    fn push(&mut self, y0: f32, y1: f32, pc: Pc, it: Item) { if pc.alpha > 0.003 { self.list.items.push(DItem { y0, y1, clip: pc.clip, layer: pc.layer, tf: 0, alpha: pc.alpha, it }); } }
    fn stack(&mut self, b: &LBox, x: f32, y: f32, pc: Pc) {
        let Some(m) = bend(b, x, y).filter(|_| self.list.bends.len() < 60_000) else { return self.flat(b, x, y, pc) };
        // Внутри повёрнутого блока всё рисуется в его собственных координатах, а потом переносится на страницу
        let l = &mut self.list; let at = (l.items.len(), l.clips.len(), l.hits.len(), l.boxes.len(), l.areas.len(), l.frames.len(), self.bars.len()); l.clips.push((R::new(-1e6, -1e6, 4e6, 1e8), 0.0));
        self.flat(b, x, y, Pc { clip: at.1 as u32, ..pc });
        let l = &mut self.list; let port = l.clips[pc.clip as usize].0; let k = (m[0] * m[3] - m[1] * m[2]).abs().sqrt();
        l.clips[at.1].0 = port; for c in &mut l.clips[at.1 + 1..] { c.0 = c.0.bent(m).intersect(&port); c.1 *= k; }
        for h in &mut l.hits[at.2..] { h.r = h.r.bent(m); } for h in &mut l.boxes[at.3..] { h.0 = h.0.bent(m); } for a in &mut l.areas[at.4..] { a.r = a.r.bent(m); } for f in &mut l.frames[at.5..] { f.1 = f.1.bent(m); }
        if l.bends.is_empty() { l.bends.push(svg::ID); } let first = l.bends.len(); let mut new: HashMap<u16, u16> = HashMap::new(); let tilt = m[1] != 0.0 || m[2] != 0.0;
        for i in l.items[at.0..].iter_mut().chain(&mut self.bars[at.6..]) {
            let q = R::new(if tilt { x - b.w } else { x }, i.y0, if tilt { b.w * 3.0 } else { b.w }, i.y1 - i.y0).bent(m); (i.y0, i.y1) = (q.y, q.y + q.h);
            i.tf = *new.entry(i.tf).or_insert_with(|| { let o = l.bends[i.tf as usize]; l.bends.push(svg::mul(m, o)); (l.bends.len() - 1) as u16 });
        }
        debug_assert!(first <= l.bends.len());
    }
    fn flat(&mut self, b: &LBox, x: f32, y: f32, pc: Pc) {
        let mut defs: Vec<Def> = vec![];
        let start = self.list.items.len();
        self.decor(b, x, y, pc);
        let mut mark = (self.list.items.len().max(start), self.list.boxes.len(), self.list.hits.len());
        self.content(b, x, y, pc, &mut defs);
        let (neg, mut rest): (Vec<Def>, Vec<Def>) = defs.into_iter().partition(|d| d.z < 0);
        self.under(neg, &mut mark); let mut late = vec![];
        while !rest.is_empty() {
            self.order(rest.len()); let i = (0..rest.len()).min_by_key(|&i| (rest[i].z, self.place(rest[i].node))).unwrap();
            let d = rest.swap_remove(i);
            let own = d.b.st.z.is_some() || d.b.st.opacity < 1.0 || d.b.st.dim < 1.0 || d.b.st.tr.is_some() || matches!(d.b.st.pos, Position::Fixed | Position::Sticky);
            if own { self.stack(d.b, d.x, d.y, d.pc); } else { self.decor(d.b, d.x, d.y, d.pc); let mut new = vec![]; self.content(d.b, d.x, d.y, d.pc, &mut new); for n in new { if n.z < 0 { late.push(n); } else { rest.push(n); } } }
        }
        self.under(late, &mut mark);
    }
    /// Блоки с отрицательным z-index: рисуются последними, но переносятся под содержимое, начинающееся с mark
    fn under(&mut self, mut neg: Vec<Def>, mark: &mut (usize, usize, usize)) {
        if neg.is_empty() { return; } self.order(neg.len()); neg.sort_by_key(|d| (d.z, self.place(d.node))); let l = &self.list; let at = (l.items.len(), l.boxes.len(), l.hits.len());
        for d in neg { self.stack(d.b, d.x, d.y, d.pc); }
        let l = &mut self.list; let n = (l.items.len() - at.0, l.boxes.len() - at.1, l.hits.len() - at.2);
        l.items[mark.0..].rotate_right(n.0); l.boxes[mark.1..].rotate_right(n.1); l.hits[mark.2..].rotate_right(n.2);
        if let Some((i, _)) = self.pick.as_mut().and_then(|p| p.item.as_mut()) { if *i >= at.0 { *i -= at.0 - mark.0; } else if *i >= mark.0 { *i += n.0; } }
        *mark = (mark.0 + n.0, mark.1 + n.1, mark.2 + n.2);
    }
    /// Полоса прокрутки поверх содержимого блока
    fn bar(&mut self, st: &Style, r: R, at: (f32, f32), max: (f32, f32), pc: Pc) {
        if st.nobar { return; } let c = if (st.color >> 24) + (st.color >> 16 & 255) + (st.color >> 8 & 255) > 380 { 0xffffff50 } else { 0x00000050 };
        let mut add = |q: R| self.bars.push(DItem { y0: q.y, y1: q.y + q.h, clip: pc.clip, layer: pc.layer, tf: 0, alpha: pc.alpha, it: Item::Rect { r: q, c, rad: [3.0; 4] } });
        if max.1 > 1.0 && st.ofy == Overflow::Scroll && r.h > 30.0 { let l = (r.h * r.h / (r.h + max.1)).max(24.0); add(R::new(r.x + r.w - 8.0, r.y + 2.0 + (r.h - l - 4.0) * at.1 / max.1, 6.0, l)); }
        if max.0 > 1.0 && st.ofx == Overflow::Scroll && r.w > 30.0 && r.h > 60.0 { let l = (r.w * r.w / (r.w + max.0)).max(24.0); add(R::new(r.x + 2.0 + (r.w - l - 4.0) * at.0 / max.0, r.y + r.h - 8.0, l, 6.0)); }
    }
    fn content<'b>(&mut self, b: &'b LBox, mut x: f32, mut y: f32, mut pc: Pc, defs: &mut Vec<Def<'b>>) {
        let st = &b.st; let (bx, by) = (x, y);
        if st.clips() && b.node != self.body && b.node != self.skip_bg && b.disp != Display::Row && self.dom.tag(if b.node == NONE { 0 } else { b.node }) != "html" {
            let r = R::new(x + b.b[3], y + b.b[0], b.w - b.b[1] - b.b[3], b.h - b.b[0] - b.b[2]);
            // overflow только по одной оси
            let r = R { x: if st.ofx == Overflow::Visible { -1e6 } else { r.x }, w: if st.ofx == Overflow::Visible { 4e6 } else { r.w }, y: if st.ofy == Overflow::Visible { -1e6 } else { r.y }, h: if st.ofy == Overflow::Visible { 1e8 } else { r.h } };
            let c = self.list.clips[pc.clip as usize].0.intersect(&r);
            self.list.clips.push((c, self.radii(st, b.w, b.h)[0]));
            let out = pc.clip; pc.clip = self.list.clips.len() as u32 - 1; pc.inner = true;
            if b.node != NONE && !b.anon && b.kind_is_box() {
                let max = extent(b); let max = ((max.0 - (b.w - b.b[1])).max(0.0), (max.1 - (b.h - b.b[2])).max(0.0));
                let max = (if st.ofx == Overflow::Visible { 0.0 } else { max.0 }, if st.ofy == Overflow::Visible { 0.0 } else { max.1 });
                if max.0 > 0.5 || max.1 > 0.5 {
                    let at = self.scrolls.get(&b.node).map(|p| (p.0.clamp(0.0, max.0), p.1.clamp(0.0, max.1))).unwrap_or((0.0, 0.0));
                    let r = R::new(bx + b.b[3], by + b.b[0], b.w - b.b[1] - b.b[3], b.h - b.b[0] - b.b[2]); let wheel = |o: Overflow, m: f32| if o == Overflow::Scroll { m } else { 0.0 };
                    let free = (wheel(st.ofx, max.0), wheel(st.ofy, max.1)); if free.0 > 0.5 || free.1 > 0.5 { self.list.areas.push(Area { r, clip: out, layer: pc.layer, node: b.node, at, max: free }); self.bar(st, r, at, free, pc); }
                    x -= at.0; y -= at.1; pc.off = (pc.off.0 + at.0, pc.off.1 + at.1);
                }
            }
        }
        if st.positioned() || st.tr.is_some() { pc.aclip = pc.clip; pc.aoff = pc.off; }
        if b.kind_is_box() {
            if let Some(m) = &b.marker { if st.visible { self.marker(b, m, x, y, pc); } }
            for f in &b.frags { self.frag(f, x, y, pc); }
        } else if st.visible { self.replaced(b, x, y, pc); }
        for fl in [false, true] {
            for c in &b.ch {
                if (c.st.float != Side::None) != fl { continue; }
                let (mut cx, mut cy) = (x + c.x, y + c.y);
                let mut p = pc;
                p.alpha *= c.st.opacity * c.st.dim;
                if c.st.positioned() || c.st.opacity < 1.0 || c.st.dim < 1.0 || c.st.tr.is_some() || c.st.cut.is_some() {
                    if c.st.pos == Position::Absolute { p.clip = pc.aclip; cx += pc.off.0 - pc.aoff.0; cy += pc.off.1 - pc.aoff.1; p.off = pc.aoff; }
                    if c.st.pos == Position::Fixed { p.clip = 0; p.aclip = 0; p.layer = 1; cx += pc.off.0; cy += pc.off.1; p.off = (0.0, 0.0); p.aoff = p.off; }
                    if c.st.pos == Position::Sticky { self.sticky(b, c, (x, y), &mut cx, &mut cy, &mut p); }
                    if let Some(k) = &c.st.cut { let e = |i: usize| k.0[i].px(Some(if i % 2 == 0 { c.h } else { c.w })).unwrap_or(0.0); let r = R::new(cx + e(3), cy + e(0), (c.w - e(1) - e(3)).max(0.0), (c.h - e(0) - e(2)).max(0.0));
                        for own in [true, false] { let at = if own { p.clip } else { p.aclip }; let q = self.list.clips[at as usize].0.intersect(&r); self.list.clips.push((q, k.1)); let n = self.list.clips.len() as u32 - 1; if own { p.clip = n } else { p.aclip = n } } }
                    let z = if c.st.pos == Position::Static { 0 } else { c.st.z.unwrap_or(0) };
                    defs.push(Def { z, node: c.node, b: c, x: cx, y: cy, pc: p });
                } else { self.decor(c, cx, cy, p); self.content(c, cx, cy, p, defs); }
            }
        }
    }
    /// «Липкий» блок: внутри своей прокрутки место известно сразу, у прокрутки страницы его каждый кадр находит окно
    fn sticky(&mut self, b: &LBox, c: &LBox, o: (f32, f32), cx: &mut f32, cy: &mut f32, p: &mut Pc) {
        let (top, bottom) = (c.st.inset[0].px(Some(self.env.vh)), c.st.inset[2].px(Some(self.env.vh))); if top.is_none() && bottom.is_none() && c.st.inset[3].is_auto() { return; }
        let down = (o.1 + b.h - b.b[2] - b.p[2] - c.h - c.m[2].max(0.0) - *cy).max(0.0); let up = (*cy - o.1 - b.b[0] - b.p[0]).max(0.0);
        if !p.inner { if p.layer == 0 && self.list.sticks.len() < 60_000 { self.list.sticks.push(Stick { y: *cy, h: c.h, top, bottom, down, up }); p.layer = self.list.sticks.len() as u16 + 1; } return; }
        let port = self.list.clips[p.clip as usize].0; if port.h > 1e6 { return; }
        let mut d = 0f32; if let Some(t) = bottom { d = d.min(port.y + port.h - t - c.h - *cy); } if let Some(t) = top { d = d.max(port.y + t - *cy); } *cy += d.clamp(-up, down);
        if let (Some(l), true) = (c.st.inset[3].px(Some(port.w)), port.w < 1e5) { let right = (o.0 + b.w - b.b[1] - b.p[1] - c.w - *cx).max(0.0); *cx += (port.x + l - *cx).clamp(0.0, right); }
    }
    fn radii(&self, s: &Style, w: f32, h: f32) -> [f32; 4] {
        let m = w.min(h);
        let mut r = [0.0; 4];
        for i in 0..4 { r[i] = s.radius[i].px(Some(m)).unwrap_or(0.0).clamp(0.0, (m / 2.0).max(0.0)); }
        r
    }
    fn decor(&mut self, b: &LBox, x: f32, y: f32, pc: Pc) {
        let st = b.st.clone();
        if b.node != NONE && !b.anon { if let Data::Element { id, .. } = &self.dom.node(b.node).data { if !id.is_empty() { self.list.anchors.entry(id.to_string()).or_insert(y); } } if let Some(n) = self.dom.attr(b.node, "name") { if self.dom.tag(b.node) == "a" { self.list.anchors.entry(n.to_string()).or_insert(y); } } }
        if !st.visible || b.w <= 0.0 { return; }
        let r = R::new(x, y, b.w, b.h);
        let rad = self.radii(&st, b.w, b.h);
        if self.nodes && b.node != NONE && !st.noev { self.list.boxes.push((r, pc.clip, pc.layer, b.node)); }
        if b.node != self.skip_bg { self.bg(&st, r, rad, pc); }
        self.border(&st, r, [b.b[0], b.b[1], b.b[2], b.b[3]], rad, pc);
        if b.node != NONE && !b.anon && !st.noev && matches!(st.pos, Position::Absolute | Position::Fixed) && self.link(b.node).is_none() && self.press(b.node) == HitKind::Text { self.hit(r, pc, HitKind::Cover, false); }
        // Кликабельность блока целиком (ссылка-карточка)
        if b.node != NONE && !b.anon {
            let t = self.dom.tag(b.node);
            if t == "a" || b.replaced() { if let Some(l) = self.link(b.node) { self.hit(r, pc, HitKind::Link(l), false); } }
            if self.dom.edits && self.dom.attr(b.node, "contenteditable").is_some_and(|v| v != "false") { if let Some(h) = self.dom.host(b.node) { self.hit(r, pc, HitKind::Node(h), true); } }
            // Курсор в пустой строке
            if self.pick.as_ref().is_some_and(|p| p.caret.is_some_and(|c| c.0 == b.node)) { let f = self.fonts.id(&st); let h = st.line_height().unwrap_or(self.fonts.get(f).asc + self.fonts.get(f).desc); let p = |i: usize| st.p[i].px(Some(b.w)).unwrap_or(0.0); let end = self.pick.as_ref().and_then(|p| p.caret).is_some_and(|c| c.1 > 0) && b.h > h * 1.9; let c = R::new(x + b.b[3] + p(3), if end { y + b.h - b.b[2] - p(2) - h } else { y + b.b[0] + p(0) }, 1.3, h); self.stand(c, st.color, pc); }
            if matches!(t, "button" | "summary" | "label" | "input" | "select" | "textarea") { let edit = matches!(&b.kind, Kind::Ctl(Ctl::Text { .. })); self.hit(r, pc, HitKind::Node(b.node), edit); }
        }
    }
    fn near(&mut self, n: Id, st: &Style, r: R, pc: Pc) { if self.nodes && n != NONE && !st.noev { let n = if self.dom.is_element(n) { n } else { self.dom.parent(n).unwrap_or(0) }; self.list.boxes.push((r, pc.clip, pc.layer, n)); } }
    fn hit(&mut self, r: R, pc: Pc, kind: HitKind, edit: bool) { self.list.hits.push(Hit { r, clip: pc.clip, layer: pc.layer, kind, edit }); }
    /// Надпись на кнопке — часть кнопки: щелчок по ней нажимает кнопку, а не выделяет текст
    fn press(&self, n: Id) -> HitKind { if n == NONE { return HitKind::Text; } self.dom.ancestor(n, |d, x| matches!(d.tag(x), "button" | "summary" | "label" | "input")).map(HitKind::Node).unwrap_or(HitKind::Text) }
    fn link(&mut self, n: Id) -> Option<Arc<str>> {
        if n == NONE { return None; }
        if let Some(l) = self.links.get(&n) { return l.clone(); }
        let l = if matches!(self.dom.tag(n), "a" | "area") && self.dom.attr(n, "href").is_some() { (self.resolve)(self.dom.attr(n, "href").unwrap()).map(|s| s.into()) } else { self.dom.up(n).and_then(|p| self.link(p)) };
        self.links.insert(n, l.clone());
        l
    }
    fn bg(&mut self, st: &Style, r: R, rad: [f32; 4], pc: Pc) {
        for s in st.shadow.iter().rev().filter(|s| !s.inset && s.color & 255 > 0) {
            let q = R::new(r.x + s.x - s.spread, r.y + s.y - s.spread, r.w + 2.0 * s.spread, r.h + 2.0 * s.spread);
            self.push(q.y - s.blur, q.y + q.h + s.blur, pc, Item::Shadow { r: q, cut: r, c: s.color, rad: rad[0] + s.spread.max(0.0), blur: s.blur });
        }
        if st.frost > 0.0 { self.push(r.y, r.y + r.h, pc, Item::Frost { r, blur: st.frost, rad }); }
        if let Some(m) = &st.mask {
            if m.is_empty() { return; } // тонкая рамка через вычитание масок
            // Иконка через mask-image: рисуем контур цветом фона
            if let Some(u) = (self.resolve)(m) { if let Some(Some(ImgInfo { svg: Some(s), .. })) = self.images.get(&u) { let s = s.clone(); let c = st.bg; let (w, h) = self.bg_dest(&BgSize::Contain, r, s.w.unwrap_or(r.w), s.h.unwrap_or(r.h), s.ratio()); self.svg(&s, R::new(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h), Some(c), pc); } }
            return;
        }
        // Размытое пятно рисуется так же, как тень
        if st.blur > 0.0 && st.bg & 255 > 0 { let blur = st.blur * 2.0; self.push(r.y - blur, r.y + r.h + blur, pc, Item::Shadow { r, cut: R::new(r.x, r.y, 0.0, 0.0), c: st.bg, rad: rad[0], blur }); return; }
        if st.bg & 255 > 0 { self.push(r.y, r.y + r.h, pc, Item::Rect { r, c: st.bg, rad }); }
        if !st.bgi.is_empty() { self.bg_images(st, r, rad, pc); }
    }
    fn bg_dest(&self, z: &BgSize, r: R, iw: f32, ih: f32, ratio: f32) -> (f32, f32) {
        match z {
            BgSize::Auto => (iw, ih),
            BgSize::Cover => { let k = (r.w / iw).max(r.h / ih); (iw * k, ih * k) }
            BgSize::Contain => { let k = (r.w / iw).min(r.h / ih); (iw * k, ih * k) }
            BgSize::Len(a, b) => match (a.px(Some(r.w)), b.px(Some(r.h))) { (Some(w), Some(h)) => (w, h), (Some(w), None) => (w, w / ratio), (None, Some(h)) => (h * ratio, h), _ => (iw, ih) },
        }
    }
    fn bg_images(&mut self, st: &Style, r: R, rad: [f32; 4], pc: Pc) {
        for i in st.bgi.iter().rev() {
            match i {
                BgImg::Url(u) => {
                    let Some(u) = (self.resolve)(u) else { continue };
                    let Some(Some(info)) = self.images.get(&u) else { continue };
                    let ratio = info.svg.as_ref().map(|s| s.ratio()).unwrap_or(info.w / info.h.max(1.0));
                    let (mut iw, mut ih) = (info.w.max(1.0), info.h.max(1.0));
                    // У рисунка SVG без своего размера есть только пропорции: он вписывается в блок
                    if info.svg.as_ref().is_some_and(|s| s.w.is_none() && s.h.is_none() && s.vb.is_some()) && ratio > 0.0 { (iw, ih) = if r.w / r.h.max(0.01) > ratio { (r.h * ratio, r.h) } else { (r.w, r.w / ratio) }; }
                    let (w, h) = self.bg_dest(&st.bg_size, r, iw.max(0.01), ih.max(0.01), ratio);
                    if w < 0.5 || h < 0.5 { continue; }
                    let p = |l: &L, free: f32| match l { L::Pct(p) => free * p / 100.0, l => l.px(Some(free)).unwrap_or(0.0) };
                    let d = R::new(r.x + p(&st.bg_pos.0, r.w - w), r.y + p(&st.bg_pos.1, r.h - h), w, h);
                    if let Some(s) = info.svg.clone() {
                        let c = self.list.clips[pc.clip as usize].0.intersect(&r);
                        self.list.clips.push((c, rad[0]));
                        let q = Pc { clip: self.list.clips.len() as u32 - 1, ..pc };
                        self.svg(&s, d, None, q);
                    } else if let Some(img) = self.data.get(&u) { self.push(r.y, r.y + r.h, pc, Item::Image { r, dest: d, img: img.clone(), rad, tile: st.bg_rep }); }
                }
                BgImg::Linear(a, s) => { let len = { let t = a.to_radians(); (r.w * t.sin()).abs() + (r.h * t.cos()).abs() }; let stops = stops(s, len); self.push(r.y, r.y + r.h, pc, Item::Gradient { r, rad, angle: Some(*a), stops }); }
                BgImg::Radial(s) => { let stops = stops(s, (r.w * r.w + r.h * r.h).sqrt() / 2.0); self.push(r.y, r.y + r.h, pc, Item::Gradient { r, rad, angle: None, stops }); }
            }
        }
    }
    /// Курсор рисуется там же, где его строка, но поверх неё
    fn stand(&mut self, r: R, c: Color, pc: Pc) { let at = self.list.items.len(); if let Some(p) = &mut self.pick { p.item = Some((at, DItem { y0: r.y, y1: r.y + r.h, clip: pc.clip, layer: pc.layer, tf: 0, alpha: pc.alpha, it: Item::Caret { r, c } })); } }
    /// Выделение и курсор в куске текста
    fn chosen(&mut self, n: Id, text: &str, st: &Rc<Style>, r: R, pc: Pc) {
        let Some(p) = &mut self.pick else { return }; let dom = self.dom; let Data::Text(src) = &dom.node(n).data else { return }; let b = p.at.entry(n).or_insert_with(|| crate::view::Align::new(src)).take(text); let (part, caret) = (p.part.get(&n).copied(), p.caret.filter(|c| c.0 == n)); let f = self.fonts.id(st); let last = b.len() - 1;
        let fonts = &mut *self.fonts; let sp = fonts.get(f).space; let mut at = |off: u32| { let k = b.partition_point(|&x| x <= off).saturating_sub(1); if k >= last { r.w } else { let s: String = text.chars().take(k).collect(); fonts.width(f, &s, st.ls) } };
        let part = part.filter(|&(x, y)| y > b[0] && x < b[last].max(b[0] + 1)).map(|(x, y)| (at(x.max(b[0])), at(y))); let stand = caret.filter(|c| c.1 >= b[0]).map(|c| (c.1, at(c.1)));
        if let Some((p, q)) = part { if q > p { self.push(r.y, r.y + r.h, pc, Item::Rect { r: R::new(r.x + p, r.y, q - p, r.h), c: 0x3b82f680, rad: [0.0; 4] }); } }
        if let Some((off, x)) = stand { let (mut x, mut y) = (r.x + x, r.y); if off > b[last] { for c in src.encode_utf16().skip(b[last] as usize).take((off - b[last]) as usize) { if c == 10 { y += st.line_height().unwrap_or(r.h); x = r.x; } else { x += sp; } } } self.stand(R::new(x, y, 1.3, r.h), st.color, pc); }
    }
    fn border(&mut self, st: &Style, r: R, w: [f32; 4], rad: [f32; 4], pc: Pc) {
        if w.iter().all(|w| *w == 0.0) { return; }
        let c = [0, 1, 2, 3].map(|i| st.bc[i].unwrap_or(st.color));
        if (0..4).all(|i| w[i] == 0.0 || c[i] & 255 == 0) { return; }
        self.push(r.y, r.y + r.h, pc, Item::Border { r, w, c, s: st.bs, rad });
    }
    fn key(&mut self, st: &Rc<Style>) -> Arc<FontKey> { self.keys.entry(Rc::as_ptr(st)).or_insert_with(|| Arc::new(FontKey::of(st))).clone() }
    fn frag(&mut self, f: &Frag, x: f32, y: f32, pc: Pc) {
        match f {
            Frag::Text { x: fx, y: fy, w, h, text, st, node } => {
                if !st.visible || st.fs < 1.0 { return; }
                let r = R::new(x + fx, y + fy, *w, *h); self.near(*node, st, r, pc);
                let font = self.key(st); if self.pick.as_ref().is_some_and(|p| p.wants(*node)) { self.chosen(*node, text, st, r, pc); }
                self.push(r.y, r.y + r.h, pc, Item::Text { r, text: text.clone(), font, ls: st.ls, c: st.color, deco: st.deco, dc: st.deco_color.unwrap_or(st.color) });
                if let Some(h) = self.dom.host(*node) { self.hit(r, pc, HitKind::Node(h), true); } else { match self.link(*node) { Some(l) => self.hit(r, pc, HitKind::Link(l), false), None => { let c = self.press(*node); self.hit(r, pc, c, false) } } }
                let mut n = if self.dom.is_element(*node) { *node } else { self.dom.parent(*node).unwrap_or(*node) };
                for _ in 0..3 { if let Data::Element { id, .. } = &self.dom.node(n).data { if !id.is_empty() { self.list.anchors.entry(id.to_string()).or_insert(r.y); } } match self.dom.parent(n) { Some(p) => n = p, None => break } }
            }
            Frag::Bg { x: fx, y: fy, w, h, st, first, last, node, .. } => {
                if !st.visible { return; }
                let r = R::new(x + fx, y + fy, *w, *h); self.near(*node, st, r, pc);
                let mut rad = self.radii(st, *w, *h);
                if !first { rad[0] = 0.0; rad[3] = 0.0; }
                if !last { rad[1] = 0.0; rad[2] = 0.0; }
                self.bg(st, r, rad, pc);
                self.border(st, r, [st.border(0), if *last { st.border(1) } else { 0.0 }, st.border(2), if *first { st.border(3) } else { 0.0 }], rad, pc);
            }
        }
    }
    fn text(&mut self, st: &Rc<Style>, t: &str, x: f32, y: f32, c: Color, pc: Pc) {
        let f = self.fonts.id(st);
        let w = self.fonts.width(f, t, 0.0);
        let h = self.fonts.get(f).asc + self.fonts.get(f).desc;
        let font = self.key(st);
        self.push(y, y + h, pc, Item::Text { r: R::new(x, y, w, h), text: t.into(), font, ls: 0.0, c, deco: 0, dc: c });
    }
    fn marker(&mut self, b: &LBox, m: &str, x: f32, y: f32, pc: Pc) {
        // Базовая линия первой строки, где бы внутри она ни находилась
        fn first(b: &LBox, y: f32) -> Option<(f32, f32)> { if let Some(Frag::Text { y: fy, h, .. }) = b.frags.iter().find(|f| matches!(f, Frag::Text { .. })) { return Some((y + fy, *h)); } b.ch.iter().filter(|c| !c.st.out_of_flow()).find_map(|c| first(c, y + c.y)) }
        let f = self.fonts.id(&b.st);
        let h = self.fonts.get(f).asc + self.fonts.get(f).desc;
        let ty = first(b, y).map(|(t, fh)| t + fh - h).unwrap_or(y + b.ot_pub());
        let w = self.fonts.width(f, m, 0.0);
        let c = b.st.color;
        self.text(&b.st.clone(), m, x + b.b[3] + if b.st.list_inside { 0.0 } else { -w - b.st.fs * 0.45 }, ty, c, pc);
    }
    fn svg(&mut self, s: &svg::Svg, r: R, over: Option<Color>, pc: Pc) {
        let m = s.fit(r.x, r.y, r.w, r.h);
        for p in &s.shapes {
            let fill = p.fill.map(|c| over.unwrap_or(c)).filter(|c| c & 255 > 0);
            let stroke = p.stroke.map(|c| over.unwrap_or(c)).filter(|c| c & 255 > 0);
            if fill.is_none() && stroke.is_none() { continue; }
            let q = Pc { alpha: pc.alpha * p.alpha, ..pc };
            self.push(r.y, r.y + r.h, q, Item::Path { d: p.d.clone(), m: svg::mul(m, p.m), fill, stroke, sw: p.sw, evenodd: p.evenodd });
        }
    }
    /// Готовый рисунок встроенной страницы; её кликабельные места и прокрутка видны окну
    fn embed(&mut self, n: Id, st: &Style, r: R, pc: Pc, live: bool) {
        let Some((l, sy, max)) = self.frames.get(&n).cloned() else { return }; if r.w < 1.0 || r.h < 1.0 || pc.alpha < 0.02 { return; } self.push(r.y, r.y + r.h, pc, Item::Frame { r, list: l.clone(), sy }); if !live { return; }
        let c = self.list.clips[pc.clip as usize].0.intersect(&r); self.list.clips.push((c, 0.0)); let mut q = pc; q.clip = self.list.clips.len() as u32 - 1; let at = |a: &R, layer: u16| { let y = r.y + a.y - l.off(layer, sy); R::new(r.x + a.x, y, a.w, a.h) };
        for h in &l.hits { let a = at(&h.r, h.layer); if a.y > r.y + r.h || a.y + a.h < r.y { continue; } self.hit(a, q, HitKind::Frame(matches!(h.kind, HitKind::Link(_) | HitKind::Node(_) | HitKind::Frame(true))), h.edit || h.kind == HitKind::Text); }
        if max > 0.5 { self.list.areas.push(Area { r, clip: q.clip, layer: pc.layer, node: n, at: (0.0, sy), max: (0.0, max) }); let mut s = st.clone(); s.ofy = Overflow::Scroll; self.bar(&s, r, (0.0, sy), (0.0, max), q); }
        for a in &l.areas { self.list.areas.push(Area { r: at(&a.r, a.layer).intersect(&r), clip: q.clip, layer: pc.layer, node: n, at: a.at, max: a.max }); }
    }
    /// Место кадра внутри блока по object-fit
    fn fit(f: Fit, r: R, iw: f32, ih: f32) -> R { let k = match f { Fit::Fill => return r, Fit::Contain => (r.w / iw).min(r.h / ih), Fit::Cover => (r.w / iw).max(r.h / ih), Fit::None => 1.0, Fit::ScaleDown => (r.w / iw).min(r.h / ih).min(1.0) }; R::new(r.x + (r.w - iw * k) / 2.0, r.y + (r.h - ih * k) / 2.0, iw * k, ih * k) }
    /// <video> и <audio>: заставка или кадр, поверх — своя панель управления
    fn media(&mut self, n: Id, st: &Style, r: R, (iw, ih): (f32, f32), rad: [f32; 4], pc: Pc) {
        let Some(m) = self.media else { return }; let c = m.get(&n); let s = c.map(|c| c.core.st.lock().unwrap().clone()); let y = (r.y, r.y + r.h); let video = self.dom.tag(n) == "video";
        if video {
            let poster = self.dom.attr(n, "poster").and_then(|p| (self.resolve)(p)).and_then(|u| self.data.get(&u)).filter(|_| s.as_ref().is_none_or(|s| !s.begun || s.base == 0.0 && !s.play && !s.ended && c.is_some_and(|c| !c.started)));
            if let Some(img) = poster { let dest = Self::fit(st.fit, r, img.w.max(1) as f32, img.h.max(1) as f32); self.push(y.0, y.1, pc, Item::Image { r, dest, img: img.clone(), rad, tile: (false, false) }); }
            else if let Some(c) = c { self.push(y.0, y.1, pc, Item::Video { r, dest: Self::fit(st.fit, r, iw.max(1.0), ih.max(1.0)), id: c.core.id as u64, rad }); }
        }
        if self.dom.attr(n, "controls").is_some() || c.is_some_and(|c| c.full) { self.panel(r, video, c, &s.unwrap_or_default(), st, pc); }
    }
    /// Панель управления. Те же размеры знает dom.js, который ловит нажатия
    fn panel(&mut self, r: R, video: bool, c: Option<&crate::view::Show>, s: &crate::player::State, st: &Style, pc: Pc) {
        const W: Color = 0xffffffff; let tri = |x: f32, y: f32, z: f32| format!("M{} {}L{} {}L{} {}Z", x - z * 0.38, y - z * 0.5, x + z * 0.52, y, x - z * 0.38, y + z * 0.5); let play = c.is_some_and(|c| c.play) && !s.ended; let started = c.is_some_and(|c| c.started); let hover = c.is_some_and(|c| c.hover); let id = |o: &mut Self, d: String, col: Color, stroke: bool| { o.push(r.y, r.y + r.h, pc, Item::Path { d: d.into(), m: crate::svg::ID, fill: (!stroke).then_some(col), stroke: stroke.then_some(col), sw: 1.8, evenodd: false }); };
        let rect = |o: &mut Self, q: R, col: Color, rad: f32| { if q.w > 0.0 { o.push(q.y, q.y + q.h, pc, Item::Rect { r: q, c: col, rad: [rad; 4] }); } }; if r.w < 60.0 || r.h < 30.0 { return; } let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        if video && s.err > 0 { let t = "Это видео не воспроизводится"; let mut q = st.clone(); q.color = W; q.fs = 15.0; let q = Rc::new(q); let f = self.fonts.id(&q); let w = self.fonts.width(f, t, 0.0); rect(self, r, 0x000000c0, 0.0); self.text(&q, t, cx - w / 2.0, cy - 10.0, W, pc); return; }
        if video && !started { rect(self, R::new(cx - 32.0, cy - 32.0, 64.0, 64.0), if hover { 0x000000d0 } else { 0x00000099 }, 32.0); id(self, tri(cx, cy, 25.0), W, false); return; }
        if video && play && !hover && s.ready >= 3 { return; }
        let b = if video { R::new(r.x, r.y + r.h - 44.0, r.w, 44.0) } else { r }; if video { self.push(b.y - 20.0, b.y + b.h, pc, Item::Gradient { r: R::new(b.x, b.y - 20.0, b.w, b.h + 20.0), rad: [0.0; 4], angle: Some(180.0), stops: vec![(0.0, 0), (1.0, 0x000000cc)] }); } else { rect(self, b, 0x23262fff, b.h / 2.0); }
        let y = b.y + b.h / 2.0; let x = b.x + 24.0; if play { rect(self, R::new(x - 5.5, y - 7.5, 4.0, 15.0), W, 1.0); rect(self, R::new(x + 2.0, y - 7.5, 4.0, 15.0), W, 1.0); } else { id(self, tri(x, y, 16.0), W, false); }
        let t = s.now(); let hms = |t: f64| { let t = if t.is_finite() { t as u64 } else { 0 }; if t >= 3600 { format!("{}:{:02}:{:02}", t / 3600, t / 60 % 60, t % 60) } else { format!("{}:{:02}", t / 60, t % 60) } }; let label = if s.dur.is_finite() { format!("{} / {}", hms(t), hms(s.dur)) } else { hms(t) };
        let mut q = st.clone(); q.color = W; q.fs = 13.0; let q = Rc::new(q); if r.w >= 220.0 { self.text(&q, &label, b.x + 44.0, y - 8.5, W, pc); }
        let z = crate::view::bar(r, video); let line = R::new(z.0, y - 2.0, z.1, 4.0); rect(self, line, 0xffffff40, 2.0); let at = |t: f64| if s.dur.is_finite() && s.dur > 0.0 { (t / s.dur).clamp(0.0, 1.0) as f32 * z.1 } else { 0.0 };
        for (a, e) in &s.ranges { rect(self, R::new(z.0 + at(*a), y - 2.0, at(*e) - at(*a), 4.0), 0xffffff50, 2.0); } rect(self, R::new(z.0, y - 2.0, at(t), 4.0), W, 2.0); rect(self, R::new(z.0 + at(t) - 6.0, y - 6.0, 12.0, 12.0), W, 6.0);
        let v = z.0 + z.1 + 26.0; id(self, format!("M{} {}h4l5 -5v14l-5 -5h-4Z", v - 9.0, y - 2.0), W, false); if s.mute || s.vol <= 0.0 { id(self, format!("M{} {}l6 6m0 -6l-6 6", v + 4.0, y - 3.0), W, true); } else { id(self, format!("M{} {}q3.5 3.5 0 7", v + 4.0, y - 3.5), W, true); if s.vol > 0.5 { id(self, format!("M{} {}q6 6.5 0 13", v + 7.0, y - 6.5), W, true); } }
        if video { let f = v + 36.0; id(self, format!("M{} {}h-5v5m0 4v5h5m6 0h5v-5m0 -4v-5h-5", f - 3.0, y - 7.0), W, true); }
    }
    fn replaced(&mut self, b: &LBox, x: f32, y: f32, pc: Pc) {
        let st = b.st.clone();
        let r = R::new(x + b.b[3] + b.p[3], y + b.b[0] + b.p[0], b.w - b.b[1] - b.b[3] - b.p[1] - b.p[3], b.h - b.b[0] - b.b[2] - b.p[0] - b.p[2]);
        match &b.kind {
            Kind::Image { iw, ih, .. } if matches!(self.dom.tag(b.node), "video" | "audio") => self.media(b.node, &st, r, (*iw, *ih), self.radii(&st, b.w, b.h), pc),
            Kind::Image { url, iw, ih, alt } => {
                if let Some(img) = if self.dom.tag(b.node) == "canvas" { self.canvas.get(&b.node) } else { self.data.get(&**url) } {
                    let (iw, ih) = (iw.max(1.0), ih.max(1.0));
                    let k = match st.fit { Fit::Fill => None, Fit::Contain => Some((r.w / iw).min(r.h / ih)), Fit::Cover => Some((r.w / iw).max(r.h / ih)), Fit::None => Some(1.0), Fit::ScaleDown => Some((r.w / iw).min(r.h / ih).min(1.0)) };
                    let dest = match k { None => r, Some(k) => R::new(r.x + (r.w - iw * k) / 2.0, r.y + (r.h - ih * k) / 2.0, iw * k, ih * k) };
                    let rad = self.radii(&st, b.w, b.h);
                    self.push(r.y, r.y + r.h, pc, Item::Image { r, dest, img: img.clone(), rad, tile: (false, false) });
                } else if let Some(a) = alt { let c = st.color; self.text(&st, a, r.x, r.y, c, pc); }
            }
            Kind::Frame => {
                self.list.frames.push((b.node, r, pc.clip, pc.layer)); if st.noev { self.embed(b.node, &st, r, pc, false); return; } self.hit(r, pc, HitKind::Frame(false), false); self.embed(b.node, &st, r, pc, true);
            }
            Kind::Svg(s) => { let s = s.clone(); self.svg(&s, r, None, pc) }
            Kind::Ctl(c) => {
                let f = self.fonts.id(&st);
                let (asc, desc) = (self.fonts.get(f).asc, self.fonts.get(f).desc);
                match c {
                    Ctl::Text { value, tint, placeholder, password, rows, .. } => {
                        let focus = self.focus.filter(|f| f.node == b.node).map(|f| (f.caret, f.all));
                        let clip = self.list.clips[pc.clip as usize].0.intersect(&r.inset(-1.0));
                        self.list.clips.push((clip, 0.0));
                        let q = Pc { clip: self.list.clips.len() as u32 - 1, ..pc };
                        let shown = if *password && !*placeholder { "•".repeat(value.chars().count()) } else { value.clone() };
                        let col = if *placeholder { *tint } else { st.color };
                        let lh = asc + desc;
                        let multi = *rows > 1.0 || self.dom.tag(b.node) == "textarea";
                        let y0 = if multi { r.y } else { r.y + (r.h - lh) / 2.0 };
                        let mut sx = 0.0;
                        let mut caret = None;
                        if let Some((c, all)) = focus {
                            let pre: String = if *placeholder { String::new() } else { shown.chars().take(c).collect() };
                            let line = pre.matches('\n').count() as f32;
                            let last = pre.rsplit('\n').next().unwrap_or("");
                            let cx = self.fonts.width(f, &last.replace(' ', "\u{a0}"), 0.0);
                            if cx > r.w - 2.0 { sx = cx - r.w + 2.0; }
                            if all && !*placeholder { let w = self.fonts.width(f, &shown.replace(' ', "\u{a0}"), 0.0).min(r.w); self.push(y0, y0 + lh, q, Item::Rect { r: R::new(r.x, y0, w, lh), c: 0x3b82f680, rad: [0.0; 4] }); }
                            caret = Some(R::new(r.x + cx - sx, y0 + line * lh, 1.3, lh));
                        }
                        for (i, l) in shown.split('\n').enumerate() { if !l.is_empty() { self.text(&st, l.trim_end_matches('\r'), r.x - sx, y0 + i as f32 * lh, col, q); } if !multi { break; } }
                        if let Some(c) = caret { self.push(c.y, c.y + c.h, q, Item::Caret { r: c, c: st.color }); }
                    }
                    Ctl::Check(on) | Ctl::Radio(on) => if *on {
                        let radio = matches!(c, Ctl::Radio(_));
                        let bx = R::new(x, y, b.w, b.h);
                        let rad = if radio { b.w / 2.0 } else { 3.0 };
                        self.push(bx.y, bx.y + bx.h, pc, Item::Rect { r: bx, c: 0x2f6fedff, rad: [rad; 4] });
                        if radio { let i = bx.inset(b.w * 0.3); self.push(i.y, i.y + i.h, pc, Item::Rect { r: i, c: 0xffffffff, rad: [i.w / 2.0; 4] }); }
                        else { let k = b.w / 13.0; self.push(bx.y, bx.y + bx.h, pc, Item::Path { d: "M3 6.5L5.5 9L10 4".into(), m: [k, 0.0, 0.0, k, bx.x, bx.y], fill: None, stroke: Some(0xffffffff), sw: 1.8, evenodd: false }); }
                    },
                    Ctl::Range(p, on) => {
                        // Высокий и узкий ползунок стоит вертикально, внизу наименьшее
                        let up = b.h > b.w * 1.5; let (len, wide) = if up { (b.h, b.w) } else { (b.w, b.h) }; let d = 16f32.min(len); let at = d / 2.0 + (len - d) * p; let mid = wide / 2.0; let c = if *on { 0x2f6fedff } else { 0x9a9a9aff };
                        let part = |a: f32, z: f32, t: f32| if up { R::new(x + mid - t / 2.0, y + len - z, t, z - a) } else { R::new(x + a, y + mid - t / 2.0, z - a, t) };
                        if st.bg & 255 == 0 && st.bgi.is_empty() { for (q, c) in [(part(0.0, len, 4.0), 0x8f8f8f66), (part(0.0, at, 4.0), c)] { self.push(q.y, q.y + q.h, pc, Item::Rect { r: q, c, rad: [2.0; 4] }); } }
                        let q = part(at - d / 2.0, at + d / 2.0, d); self.push(q.y, q.y + q.h, pc, Item::Rect { r: q, c, rad: [d / 2.0; 4] });
                    }
                    Ctl::Select(t, _) => {
                        let c = st.color;
                        self.text(&st, t, r.x, r.y + (r.h - asc - desc) / 2.0, c, pc);
                        let ax = x + b.w - 16.0;
                        self.push(y, y + b.h, pc, Item::Path { d: "M0 0L4 4L8 0".into(), m: [1.0, 0.0, 0.0, 1.0, ax, y + b.h / 2.0 - 2.0], fill: None, stroke: Some(c), sw: 1.4, evenodd: false });
                    }
                }
            }
            Kind::Box => {}
        }
    }
}
impl LBox { fn kind_is_box(&self) -> bool { matches!(self.kind, Kind::Box) } fn ot_pub(&self) -> f32 { self.p[0] + self.b[0] } }

fn stops(s: &[(Color, Option<L>)], len: f32) -> Vec<(f32, Color)> {
    let mut p: Vec<Option<f32>> = s.iter().map(|x| x.1.as_ref().and_then(|l| l.px(Some(len))).map(|v| v / len.max(0.001))).collect();
    let n = p.len();
    if p[0].is_none() { p[0] = Some(0.0); }
    if p[n - 1].is_none() { p[n - 1] = Some(1.0); }
    let mut i = 0;
    while i < n { if p[i].is_none() { let j = (i..n).find(|&j| p[j].is_some()).unwrap(); let (a, b) = (p[i - 1].unwrap(), p[j].unwrap()); let k = (j - i + 1) as f32; for q in i..j { p[q] = Some(a + (b - a) * (q - i + 1) as f32 / k); } i = j; } i += 1; }
    let mut last = f32::MIN;
    let v: Vec<(f32, Color)> = p.iter().zip(s).map(|(p, s)| { last = last.max(p.unwrap()); (last, s.0) }).collect(); if v.iter().all(|x| x.1 & 255 != 0) { return v; }
    // Прозрачная точка берёт цвет соседей, иначе переход выходит серым
    let mut o = vec![]; for (i, x) in v.iter().enumerate() { if x.1 & 255 != 0 { o.push(*x); continue; } let n = o.len(); if i > 0 { o.push((x.0, v[i - 1].1 & !255)); } if let Some(q) = v.get(i + 1) { if o.len() == n || q.1 & !255 != o[n].1 { o.push((x.0, q.1 & !255)); } } } o
}
pub fn blend(a: Color, b: Color) -> Color {
    let k = (b & 255) as f32 / 255.0;
    let f = |s: u32| (((a >> s) & 255) as f32 * (1.0 - k) + ((b >> s) & 255) as f32 * k).round() as u32;
    f(24) << 24 | f(16) << 16 | f(8) << 8 | 255
}
