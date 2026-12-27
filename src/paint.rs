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

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct R { pub x: f32, pub y: f32, pub w: f32, pub h: f32 }
impl R {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> R { R { x, y, w, h } }
    pub fn has(&self, x: f32, y: f32) -> bool { x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h }
    pub fn intersect(&self, o: &R) -> R { let (x, y) = (self.x.max(o.x), self.y.max(o.y)); R { x, y, w: ((self.x + self.w).min(o.x + o.w) - x).max(0.0), h: ((self.y + self.h).min(o.y + o.h) - y).max(0.0) } }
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
    Caret { r: R, c: Color },
}
#[derive(Clone, Debug)]
pub struct DItem { pub y0: f32, pub y1: f32, pub clip: u32, pub fixed: bool, pub alpha: f32, pub it: Item }
#[derive(Clone, Debug, PartialEq)]
pub enum HitKind { Link(Arc<str>), Node(Id), Text }
#[derive(Clone, Debug)]
pub struct Hit { pub r: R, pub clip: u32, pub fixed: bool, pub kind: HitKind, pub edit: bool }
#[derive(Default, Debug)]
pub struct List { /// скриптам нужны события мыши, движение мыши, клавиши
    pub js: bool, pub moves: bool, pub keys: bool, /// рамки узлов для поиска элемента под курсором
    pub boxes: Vec<(R, u32, bool, Id)>, pub items: Vec<DItem>, pub clips: Vec<(R, f32)>, pub hits: Vec<Hit>, pub w: f32, pub h: f32, pub bg: Color, pub anchors: HashMap<String, f32> }

pub struct Focus { pub node: Id, pub caret: usize, pub all: bool }

pub struct Painter<'a> {
    pub dom: &'a Dom, pub fonts: &'a mut Fonts, pub env: Env, pub images: &'a HashMap<String, Option<ImgInfo>>, pub data: &'a HashMap<String, Arc<Img>>,
    pub resolve: &'a dyn Fn(&str) -> Option<String>, pub focus: Option<&'a Focus>, pub list: List, pub nodes: bool,
    links: HashMap<Id, Option<Arc<str>>>, keys: HashMap<*const Style, Arc<FontKey>>, skip_bg: Id,
}
#[derive(Clone, Copy)]
struct Pc { clip: u32, alpha: f32, fixed: bool, /// клип ближайшего содержащего блока для absolute
    aclip: u32 }
struct Def<'b> { z: i32, node: Id, b: &'b LBox, x: f32, y: f32, pc: Pc }

impl<'a> Painter<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(dom: &'a Dom, fonts: &'a mut Fonts, env: Env, images: &'a HashMap<String, Option<ImgInfo>>, data: &'a HashMap<String, Arc<Img>>, resolve: &'a dyn Fn(&str) -> Option<String>, focus: Option<&'a Focus>) -> Self {
        Painter { dom, fonts, env, images, data, resolve, focus, list: List { clips: vec![(R::new(-1e6, -1e6, 4e6, 1e8), 0.0)], ..Default::default() }, nodes: false, links: HashMap::new(), keys: HashMap::new(), skip_bg: NONE }
    }
    pub fn run(mut self, root: &LBox, height: f32) -> List {
        // Фон холста: от <html>, иначе от <body>
        let mut bg = root.st.bg;
        let mut src = root;
        if bg == CLEAR && root.st.bgi.is_empty() { if let Some(b) = root.ch.iter().find(|b| b.node != NONE && self.dom.tag(b.node) == "body") { bg = b.st.bg; src = b; self.skip_bg = b.node; } } else { self.skip_bg = root.node; }
        self.list.bg = if bg & 255 == 255 { bg } else { blend(if self.env.dark && root.st.color == 0xe8e8e8ff { 0x121212ff } else { 0xffffffff }, bg) };
        self.list.w = self.env.vw; 
        let pc = Pc { clip: 0, alpha: 1.0, fixed: false, aclip: 0 };
        if !src.st.bgi.is_empty() { let h = height.max(self.env.vh); self.bg_images(&src.st, R::new(0.0, 0.0, self.env.vw, h), [0.0; 4], pc); }
        self.stack(root, root.x, root.y, pc);
        let mut h = height;
        for i in &self.list.items { if !i.fixed && i.clip == 0 { h = h.max(i.y1); } }
        self.list.h = h;
        self.list
    }
    fn push(&mut self, y0: f32, y1: f32, pc: Pc, it: Item) { if pc.alpha > 0.003 { self.list.items.push(DItem { y0, y1, clip: pc.clip, fixed: pc.fixed, alpha: pc.alpha, it }); } }
    fn stack(&mut self, b: &LBox, x: f32, y: f32, pc: Pc) {
        let mut defs: Vec<Def> = vec![];
        let start = self.list.items.len();
        self.decor(b, x, y, pc);
        let mark = self.list.items.len().max(start);
        self.content(b, x, y, pc, &mut defs);
        let (mut neg, mut rest): (Vec<Def>, Vec<Def>) = defs.into_iter().partition(|d| d.z < 0);
        if !neg.is_empty() {
            let tail = self.list.items.split_off(mark);
            neg.sort_by_key(|d| (d.z, d.node));
            for d in neg { self.stack(d.b, d.x, d.y, d.pc); }
            self.list.items.extend(tail);
        }
        while !rest.is_empty() {
            let i = (0..rest.len()).min_by_key(|&i| (rest[i].z, rest[i].node)).unwrap();
            let d = rest.swap_remove(i);
            let own = d.b.st.z.is_some() || d.b.st.opacity < 1.0 || d.b.st.tr.is_some() || d.b.st.pos == Position::Fixed;
            if own { self.stack(d.b, d.x, d.y, d.pc); } else { self.decor(d.b, d.x, d.y, d.pc); self.content(d.b, d.x, d.y, d.pc, &mut rest); }
        }
    }
    fn content<'b>(&mut self, b: &'b LBox, x: f32, y: f32, mut pc: Pc, defs: &mut Vec<Def<'b>>) {
        let st = &b.st;
        if st.clips() && b.node != self.skip_bg && b.disp != Display::Row && self.dom.tag(if b.node == NONE { 0 } else { b.node }) != "html" {
            let r = R::new(x + b.b[3], y + b.b[0], b.w - b.b[1] - b.b[3], b.h - b.b[0] - b.b[2]);
            // overflow только по одной оси
            let r = R { x: if st.ofx == Overflow::Visible { -1e6 } else { r.x }, w: if st.ofx == Overflow::Visible { 4e6 } else { r.w }, y: if st.ofy == Overflow::Visible { -1e6 } else { r.y }, h: if st.ofy == Overflow::Visible { 1e8 } else { r.h } };
            let c = self.list.clips[pc.clip as usize].0.intersect(&r);
            self.list.clips.push((c, self.radii(st, b.w, b.h)[0]));
            pc.clip = self.list.clips.len() as u32 - 1;
        }
        if st.positioned() || st.tr.is_some() { pc.aclip = pc.clip; }
        if b.kind_is_box() {
            if let Some(m) = &b.marker { if st.visible { self.marker(b, m, x, y, pc); } }
            for f in &b.frags { self.frag(f, x, y, pc); }
        } else if st.visible { self.replaced(b, x, y, pc); }
        for fl in [false, true] {
            for c in &b.ch {
                if (c.st.float != Side::None) != fl { continue; }
                let (cx, cy) = (x + c.x, y + c.y);
                let mut p = pc;
                p.alpha *= c.st.opacity;
                if c.st.positioned() || c.st.opacity < 1.0 || c.st.tr.is_some() {
                    if c.st.pos == Position::Absolute { p.clip = pc.aclip; }
                    if c.st.pos == Position::Fixed { p.clip = 0; p.aclip = 0; p.fixed = true; }
                    let z = if c.st.pos == Position::Static { 0 } else { c.st.z.unwrap_or(0) };
                    defs.push(Def { z, node: c.node, b: c, x: cx, y: cy, pc: p });
                } else { self.decor(c, cx, cy, p); self.content(c, cx, cy, p, defs); }
            }
        }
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
        if self.nodes && b.node != NONE && !st.noev { self.list.boxes.push((r, pc.clip, pc.fixed, b.node)); }
        if b.node != self.skip_bg { self.bg(&st, r, rad, pc); }
        self.border(&st, r, [b.b[0], b.b[1], b.b[2], b.b[3]], rad, pc);
        // Кликабельность блока целиком (ссылка-карточка)
        if b.node != NONE && !b.anon {
            let t = self.dom.tag(b.node);
            if t == "a" || b.replaced() { if let Some(l) = self.link(b.node) { self.hit(r, pc, HitKind::Link(l), false); } }
            if matches!(t, "button" | "summary" | "label" | "input" | "select" | "textarea") { let edit = matches!(&b.kind, Kind::Ctl(Ctl::Text { .. })); self.hit(r, pc, HitKind::Node(b.node), edit); }
        }
    }
    fn near(&mut self, n: Id, st: &Style, r: R, pc: Pc) { if self.nodes && n != NONE && !st.noev { let n = if self.dom.is_element(n) { n } else { self.dom.parent(n).unwrap_or(0) }; self.list.boxes.push((r, pc.clip, pc.fixed, n)); } }
    fn hit(&mut self, r: R, pc: Pc, kind: HitKind, edit: bool) { self.list.hits.push(Hit { r, clip: pc.clip, fixed: pc.fixed, kind, edit }); }
    fn link(&mut self, n: Id) -> Option<Arc<str>> {
        if n == NONE { return None; }
        if let Some(l) = self.links.get(&n) { return l.clone(); }
        let l = if matches!(self.dom.tag(n), "a" | "area") && self.dom.attr(n, "href").is_some() { (self.resolve)(self.dom.attr(n, "href").unwrap()).map(|s| s.into()) } else { self.dom.parent(n).and_then(|p| self.link(p)) };
        self.links.insert(n, l.clone());
        l
    }
    fn bg(&mut self, st: &Style, r: R, rad: [f32; 4], pc: Pc) {
        for s in st.shadow.iter().rev().filter(|s| !s.inset && s.color & 255 > 0) {
            let q = R::new(r.x + s.x - s.spread, r.y + s.y - s.spread, r.w + 2.0 * s.spread, r.h + 2.0 * s.spread);
            self.push(q.y - s.blur, q.y + q.h + s.blur, pc, Item::Shadow { r: q, cut: r, c: s.color, rad: rad[0] + s.spread.max(0.0), blur: s.blur });
        }
        if let Some(m) = &st.mask {
            // Иконка через mask-image: рисуем контур цветом фона
            if let Some(u) = (self.resolve)(m) { if let Some(Some(ImgInfo { svg: Some(s), .. })) = self.images.get(&u) { let s = s.clone(); let c = st.bg; let (w, h) = self.bg_dest(&BgSize::Contain, r, s.w.unwrap_or(r.w), s.h.unwrap_or(r.h), s.ratio()); self.svg(&s, R::new(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h), Some(c), pc); } }
            return;
        }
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
                    let (w, h) = self.bg_dest(&st.bg_size, r, info.w.max(1.0), info.h.max(1.0), ratio);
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
                let font = self.key(st);
                self.push(r.y, r.y + r.h, pc, Item::Text { r, text: text.clone(), font, ls: st.ls, c: st.color, deco: st.deco, dc: st.deco_color.unwrap_or(st.color) });
                match self.link(*node) { Some(l) => self.hit(r, pc, HitKind::Link(l), false), None => self.hit(r, pc, HitKind::Text, false) }
                let mut n = *node;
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
    fn replaced(&mut self, b: &LBox, x: f32, y: f32, pc: Pc) {
        let st = b.st.clone();
        let r = R::new(x + b.b[3] + b.p[3], y + b.b[0] + b.p[0], b.w - b.b[1] - b.b[3] - b.p[1] - b.p[3], b.h - b.b[0] - b.b[2] - b.p[0] - b.p[2]);
        match &b.kind {
            Kind::Image { url, iw, ih, alt } => {
                if let Some(img) = self.data.get(&**url) {
                    let (iw, ih) = (iw.max(1.0), ih.max(1.0));
                    let k = match st.fit { Fit::Fill => None, Fit::Contain => Some((r.w / iw).min(r.h / ih)), Fit::Cover => Some((r.w / iw).max(r.h / ih)), Fit::None => Some(1.0), Fit::ScaleDown => Some((r.w / iw).min(r.h / ih).min(1.0)) };
                    let dest = match k { None => r, Some(k) => R::new(r.x + (r.w - iw * k) / 2.0, r.y + (r.h - ih * k) / 2.0, iw * k, ih * k) };
                    let rad = self.radii(&st, b.w, b.h);
                    self.push(r.y, r.y + r.h, pc, Item::Image { r, dest, img: img.clone(), rad, tile: (false, false) });
                } else if let Some(a) = alt { let c = st.color; self.text(&st, a, r.x, r.y, c, pc); }
            }
            Kind::Svg(s) => { let s = s.clone(); self.svg(&s, r, None, pc) }
            Kind::Ctl(c) => {
                let f = self.fonts.id(&st);
                let (asc, desc) = (self.fonts.get(f).asc, self.fonts.get(f).desc);
                match c {
                    Ctl::Text { value, placeholder, password, rows, .. } => {
                        let focus = self.focus.filter(|f| f.node == b.node).map(|f| (f.caret, f.all));
                        let clip = self.list.clips[pc.clip as usize].0.intersect(&r.inset(-1.0));
                        self.list.clips.push((clip, 0.0));
                        let q = Pc { clip: self.list.clips.len() as u32 - 1, ..pc };
                        let shown = if *password && !*placeholder { "•".repeat(value.chars().count()) } else { value.clone() };
                        let col = if *placeholder { st.color & 0xffffff00 | 0x80 } else { st.color };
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
    p.iter().zip(s).map(|(p, s)| { last = last.max(p.unwrap()); (last, s.0) }).collect()
}
pub fn blend(a: Color, b: Color) -> Color {
    let k = (b & 255) as f32 / 255.0;
    let f = |s: u32| (((a >> s) & 255) as f32 * (1.0 - k) + ((b >> s) & 255) as f32 * k).round() as u32;
    f(24) << 24 | f(16) << 16 | f(8) << 8 | 255
}
