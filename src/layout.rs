//! Вёрстка: дерево боксов и алгоритмы block / inline / float / flex / grid / table / absolute.
use crate::css::{Env, Tok};
use crate::dom::*;
use crate::style::*;
use crate::svg::Svg;
use crate::text::Fonts;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

#[derive(Clone, Debug)]
pub enum Ctl { Text { value: String, tint: Color, placeholder: bool, password: bool, cols: f32, rows: f32 }, Check(bool), Radio(bool), /// ползунок: доля от 0 до 1, доступен ли
    Range(f32, bool), Select(String, f32) }
#[derive(Clone, Debug)]
pub enum Kind { Box, Image { url: Rc<str>, iw: f32, ih: f32, alt: Option<Arc<str>> }, Svg(Rc<Svg>), Ctl(Ctl), /// встроенная страница
    Frame }
#[derive(Clone, Debug)]
pub enum Inl { Text(Arc<str>, Rc<Style>, Id), Open(Rc<Style>, Id), Close, Box(usize), Br(Rc<Style>), Wbr }
#[derive(Clone, Debug)]
pub enum Frag {
    Text { x: f32, y: f32, w: f32, h: f32, text: Arc<str>, st: Rc<Style>, node: Id },
    /// Фон и рамка строчного элемента
    Bg { x: f32, y: f32, w: f32, h: f32, st: Rc<Style>, node: Id, first: bool, last: bool },
}

#[derive(Clone, Debug)]
pub struct LBox {
    pub node: Id, pub st: Rc<Style>, pub disp: Display, pub kind: Kind, pub ch: Vec<LBox>, pub inl: Vec<Inl>, pub frags: Vec<Frag>,
    pub x: f32, pub y: f32, pub w: f32, pub h: f32, pub m: [f32; 4], pub p: [f32; 4], pub b: [f32; 4],
    pub base: f32, pub marker: Option<Arc<str>>, pub span: (usize, usize), pub anon: bool,
    bfc: bool, mb: f32, mm: Option<(f32, f32)>, key: Option<[u32; 5]>, natural_h: f32,
    /// высота до растяжения родителем; внутри есть вынутые из потока блоки; они (1) или закреплённые (2) отсчитываются от чего-то снаружи
    h0: f32, abs: bool, loose: u8, /// блок целого элемента можно перенести в следующую вёрстку; его вид до того, как вмешался родитель
    whole: bool, d0: Display, /// содержимое, спрятанное line-clamp: понадобится, если блок верстают ещё раз
    hid: Option<Box<(Vec<LBox>, Vec<Frag>)>>, /// float обычного блока и самая верхняя точка, на которую чужие могли повлиять, от его угла
    fl: Vec<(bool, f32, f32, f32, f32)>, low: f32,
}

pub struct ImgInfo { pub w: f32, pub h: f32, pub svg: Option<Rc<Svg>> }

pub struct Ctx<'a> { pub dom: &'a Dom, pub styles: &'a Styles, pub fonts: &'a mut Fonts, pub env: Env, pub images: &'a HashMap<String, Option<ImgInfo>>, pub resolve: &'a dyn Fn(&str) -> Option<String>, pub show_images: bool, /// нетронутые блоки прошлой вёрстки
    pub old: HashMap<Id, LBox> }

#[derive(Default)]
struct Bfc { f: Vec<(bool, f32, f32, f32, f32)>, /// самая верхняя точка, где о float спрашивали
    low: std::cell::Cell<f32> }
impl Bfc {
    fn ask(&self, y: f32) { if y < self.low.get() { self.low.set(y); } }
    fn band(&self, y: f32, h: f32, lo: f32, hi: f32) -> (f32, f32) {
        self.ask(y);
        let (mut l, mut r) = (lo, hi);
        for &(left, x0, x1, y0, y1) in &self.f { if y1 > y + 0.01 && y0 < y + h.max(0.01) { if left { l = l.max(x1) } else { r = r.min(x0) } } }
        (l, r)
    }
    fn next_edge(&self, y: f32) -> Option<f32> { self.f.iter().map(|f| f.4).filter(|&b| b > y + 0.01).reduce(f32::min) }
    fn clear(&self, s: Side) -> f32 { self.f.iter().filter(|f| s == Side::Both || (s == Side::Left) == f.0).map(|f| f.4).fold(f32::MIN, f32::max) }
    fn place(&mut self, left: bool, w: f32, h: f32, mut y: f32, lo: f32, hi: f32) -> (f32, f32) {
        for f in &self.f { y = y.max(f.3); }
        loop {
            let (l, r) = self.band(y, h, lo, hi);
            if r - l >= w - 0.01 || (l <= lo && r >= hi) { let x = if left { l } else { (r - w).max(lo.min(r - w)) }; self.f.push((left, x, x + w, y, y + h)); return (x, y); }
            match self.next_edge(y) { Some(n) => y = n, None => { let x = if left { lo } else { hi - w }; self.f.push((left, x, x + w, y, y + h)); return (x, y); } }
        }
    }
    fn bottom(&self) -> f32 { self.f.iter().map(|f| f.4).fold(0.0, f32::max) }
}

fn collapse(a: f32, b: f32) -> f32 { if a >= 0.0 && b >= 0.0 { a.max(b) } else if a < 0.0 && b < 0.0 { a.min(b) } else { a + b } }
fn is_inline(d: Display) -> bool { matches!(d, Display::Inline | Display::InlineBlock | Display::InlineFlex | Display::InlineGrid | Display::InlineTable) }
fn blockify(d: Display) -> Display { match d { Display::Inline | Display::InlineBlock => Display::Block, Display::InlineFlex => Display::Flex, Display::InlineGrid => Display::Grid, Display::InlineTable => Display::Table, d => d } }
fn is_tablish(d: Display) -> bool { matches!(d, Display::Row | Display::RowGroup | Display::HeadGroup | Display::FootGroup | Display::Cell | Display::Caption | Display::Col) }

impl LBox {
    fn hide(&mut self) { (self.x, self.y, self.w, self.h, self.key) = (0.0, 0.0, 0.0, 0.0, None); (self.p, self.b) = ([0.0; 4], [0.0; 4]); if self.hid.is_none() { self.hid = Some(Box::new((std::mem::take(&mut self.ch), std::mem::take(&mut self.frags)))); } }
    fn unhide(&mut self) { if let Some(h) = self.hid.take() { (self.ch, self.frags) = *h; } }
    fn new(node: Id, st: Rc<Style>, disp: Display) -> LBox {
        LBox { node, st, disp, kind: Kind::Box, ch: vec![], inl: vec![], frags: vec![], x: 0.0, y: 0.0, w: 0.0, h: 0.0, m: [0.0; 4], p: [0.0; 4], b: [0.0; 4], base: 0.0, marker: None, span: (1, 1), anon: false, bfc: false, mb: 0.0, mm: None, key: None, natural_h: 0.0, h0: 0.0, abs: false, loose: 0, whole: false, d0: disp, hid: None, fl: vec![], low: 0.0 }
    }
    fn anon(st: &Rc<Style>, disp: Display) -> LBox {
        let mut s = Style::inherit(st);
        s.display = disp;
        let mut b = LBox::new(NONE, Rc::new(s), disp);
        b.anon = true;
        b
    }
    pub fn replaced(&self) -> bool { !matches!(self.kind, Kind::Box) }
    fn hedge(&self) -> f32 { self.p[1] + self.p[3] + self.b[1] + self.b[3] }
    fn vedge(&self) -> f32 { self.p[0] + self.p[2] + self.b[0] + self.b[2] }
    fn ol(&self) -> f32 { self.p[3] + self.b[3] }
    fn ot(&self) -> f32 { self.p[0] + self.b[0] }
}

// ---------- Построение дерева ----------

enum Flow { I(Inl), B(LBox), Atom(LBox) }

pub fn roman(mut n: i32) -> String {
    let mut o = String::new();
    for (v, s) in [(1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"), (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i")] { while n >= v { o += s; n -= v; } }
    o
}
fn alpha(mut n: i32) -> String { let mut o = String::new(); while n > 0 { n -= 1; o.insert(0, (b'a' + (n % 26) as u8) as char); n /= 26; } o }

impl<'a> Ctx<'a> {
    fn style(&self, n: Id) -> Option<&Rc<Style>> { self.styles.node[n as usize].as_ref() }

    pub fn build_root(&mut self) -> Option<LBox> {
        let html = *self.dom.children(0).iter().find(|&&c| self.dom.is_element(c))?;
        let st = self.style(html)?.clone();
        if st.display == Display::None { return None; }
        let d = blockify(st.display);
        let mut b = LBox::new(html, st, if is_tablish(d) { Display::Block } else { d });
        self.fill(&mut b, html);
        b.bfc = true;
        Some(b)
    }

    fn transform(s: &str, st: &Style) -> String {
        let s = if s.contains(['\u{ad}', '\u{feff}', '\u{200e}', '\u{200f}']) { s.replace(['\u{ad}', '\u{feff}', '\u{200e}', '\u{200f}'], "") } else { s.to_string() };
        match st.transform {
            1 => s.to_uppercase(), 2 => s.to_lowercase(),
            3 => { let mut p = true; s.chars().flat_map(|c| { let u = p && c.is_alphabetic(); p = !(c.is_alphanumeric() || c == '\''); if u { c.to_uppercase().collect::<Vec<_>>() } else { vec![c] } }).collect() }
            _ => s,
        }
    }
    fn content_text(&self, n: Id, st: &Style) -> Option<(String, Option<Rc<str>>)> {
        let mut o = String::new();
        let mut img = None;
        for t in st.content.as_ref()?.iter() { match t { Tok::Str(s) => o.push_str(s), Tok::Func(f, a) if &**f == "attr" => if let Some(Tok::Ident(i)) = a.first() { o.push_str(self.dom.attr(n, i).unwrap_or("")) }, Tok::Url(u) => img = Some(u.clone()), Tok::Ident(i) if &**i == "open-quote" => o.push('«'), Tok::Ident(i) if &**i == "close-quote" => o.push('»'), Tok::Delim('/') => break, _ => {} } }
        // Символы из частной области — это иконочные веб-шрифты, их у нас нет: лучше пусто, чем квадратик.
        if crate::webfont::split(&st.family).is_none_or(|x| crate::webfont::find(x.0).is_none()) { o.retain(|c| !('\u{e000}'..='\u{f8ff}').contains(&c)); }
        Some((o, img))
    }
    /// Цвет подсказки в пустом поле
    fn tint(&self, n: Id, st: &Style) -> Color { let pale = |c: Color| c & 0xffffff00 | 0x80; let Some(h) = self.styles.hint.get(&n) else { return pale(st.color) }; if !h.visible { return 0; } let c = if h.color == st.color { pale(h.color) } else { h.color }; c & 0xffffff00 | ((c & 255) as f32 * h.opacity) as u32 }
    fn pseudo(&mut self, n: Id, st: Rc<Style>, out: &mut Vec<Flow>) {
        // Шрифт запрашивается, даже если до его загрузки рисовать нечего
        if crate::webfont::split(&st.family).is_some() { self.fonts.id(&st); }
        let Some((t, img)) = self.content_text(n, &st) else { return };
        let inline = st.display == Display::Inline && !st.out_of_flow() && st.float == Side::None;
        let image = img.and_then(|u| self.image(&u, None));
        if inline && image.is_none() {
            if t.is_empty() && st.p.iter().all(|p| *p == L::Px(0.0)) { return; }
            out.push(Flow::I(Inl::Open(st.clone(), n)));
            if !t.is_empty() { out.push(Flow::I(Inl::Text(Self::transform(&t, &st).into(), st, n))); }
            out.push(Flow::I(Inl::Close));
            return;
        }
        let mut b = LBox::new(n, st.clone(), if inline { Display::InlineBlock } else { st.display });
        if let Some(k) = image { b.kind = k; } else if !t.is_empty() { b.inl.push(Inl::Text(Self::transform(&t, &st).into(), st.clone(), n)); }
        self.push(b, out);
    }
    fn push(&self, mut b: LBox, out: &mut Vec<Flow>) {
        let st = &b.st;
        b.bfc = st.float != Side::None || st.out_of_flow() || st.clips() || !matches!(b.disp, Display::Block | Display::ListItem) || b.replaced();
        if st.out_of_flow() || st.float != Side::None { b.disp = blockify(b.disp); out.push(Flow::Atom(b)); return; }
        if is_inline(b.disp) { out.push(Flow::Atom(b)) } else { out.push(Flow::B(b)) }
    }
    fn image(&self, u: &str, alt: Option<&str>) -> Option<Kind> {
        let url: Rc<str> = (self.resolve)(u)?.into();
        Some(match self.images.get(&*url) {
            Some(Some(i)) => match &i.svg { Some(s) => Kind::Svg(s.clone()), None => Kind::Image { url, iw: i.w, ih: i.h, alt: None } },
            _ => Kind::Image { url, iw: 0.0, ih: 0.0, alt: alt.filter(|a| !a.is_empty()).map(|a| a.into()) },
        })
    }

    fn flow_children(&mut self, n: Id, st: &Rc<Style>, out: &mut Vec<Flow>) {
        if let Some(s) = self.styles.before.get(&n) { self.pseudo(n, s.clone(), out); }
        let dom = self.dom;
        for &c in dom.kids(n).iter() { self.flow_node(c, st, out); }
        if let Some(s) = self.styles.after.get(&n) { self.pseudo(n, s.clone(), out); }
    }
    fn flow_node(&mut self, c: Id, pst: &Rc<Style>, out: &mut Vec<Flow>) {
        let dom = self.dom;
        match &dom.node(c).data {
            Data::Text(t) => { let t = Self::transform(t, pst); if !t.is_empty() { out.push(Flow::I(Inl::Text(t.into(), pst.clone(), c))); } }
            Data::Element { tag, .. } => {
                let Some(st) = self.style(c).cloned() else { return };
                if st.display == Display::None || st.hidden_clip { return; }
                if st.display == Display::Contents { self.flow_children(c, &st, out); return; }
                if let Some(mut b) = self.old.remove(&c) { b.disp = b.d0; self.push(b, out); return; }
                let mut kind = None;
                match &**tag {
                    "br" => { out.push(Flow::I(Inl::Br(st))); return; }
                    "wbr" => { out.push(Flow::I(Inl::Wbr)); return; }
                    "img" => {
                        if !self.show_images { if let Some(a) = dom.attr(c, "alt").filter(|a| !a.is_empty()) { out.push(Flow::I(Inl::Text(a.into(), st, c))); } return; }
                        let src = image_src(dom, c);
                        match src.and_then(|s| self.image(&s, dom.attr(c, "alt"))) { Some(k) => kind = Some(k), None => { if let Some(a) = dom.attr(c, "alt").filter(|a| !a.is_empty()) { out.push(Flow::I(Inl::Text(a.into(), st, c))); return; } kind = Some(Kind::Image { url: "".into(), iw: 0.0, ih: 0.0, alt: None }); } }
                    }
                    "svg" => kind = Some(Kind::Svg(Rc::new(crate::svg::from_dom(dom, c, self.styles)))),
                    "video" => { let (iw, ih) = match dom.film.get(&c) { Some(z) => *z, None => match dom.attr(c, "poster").and_then(|p| self.image(p, None)) { Some(Kind::Image { iw, ih, .. }) if iw > 0.0 => (iw, ih), _ => (300.0, 150.0) } }; kind = Some(Kind::Image { url: "".into(), iw, ih, alt: None }); }
                    "audio" => { if dom.attr(c, "controls").is_none() { return; } kind = Some(Kind::Image { url: "".into(), iw: 300.0, ih: 54.0, alt: None }); }
                    "canvas" => { let (w, h) = canvas_size(dom, c); kind = Some(Kind::Image { url: "".into(), iw: w as f32, ih: h as f32, alt: None }); }
                    "iframe" => kind = Some(Kind::Frame),
                    "object" | "embed" => { if &**tag == "object" { self.flow_children(c, &st, out); } return; }
                    "input" => {
                        let ty = dom.attr(c, "type").unwrap_or("text").to_ascii_lowercase();
                        match ty.as_str() {
                            "hidden" => return,
                            "submit" | "button" | "reset" | "file" => {
                                let v = dom.attr(c, "value").unwrap_or(match ty.as_str() { "submit" => "Отправить", "reset" => "Сбросить", "file" => "Выбрать файл", _ => "" });
                                let mut b = LBox::new(c, st.clone(), if st.display == Display::Inline { Display::InlineBlock } else { st.display });
                                b.inl.push(Inl::Text(v.into(), st, c));
                                self.push(b, out);
                                return;
                            }
                            "image" => match dom.attr(c, "src").and_then(|s| self.image(s, dom.attr(c, "alt"))) { Some(k) => kind = Some(k), None => return },
                            "checkbox" => kind = Some(Kind::Ctl(Ctl::Check(dom.attr(c, "checked").is_some()))),
                            "radio" => kind = Some(Kind::Ctl(Ctl::Radio(dom.attr(c, "checked").is_some()))),
                            "range" => { let (a, z, _, v) = dom.range(c); kind = Some(Kind::Ctl(Ctl::Range(if z > a { (v - a) / (z - a) } else { 0.0 }, dom.attr(c, "disabled").is_none()))); }
                            "color" => return,
                            _ => {
                                let v = dom.attr(c, "value").unwrap_or("");
                                let ph = v.is_empty();
                                kind = Some(Kind::Ctl(Ctl::Text { value: if ph { dom.attr(c, "placeholder").unwrap_or("") } else { v }.into(), placeholder: ph, tint: self.tint(c, &st), password: ty == "password", cols: dom.attr(c, "size").and_then(|s| s.parse().ok()).unwrap_or(20.0f32).clamp(1.0, 200.0), rows: 1.0 }));
                            }
                        }
                    }
                    "textarea" => {
                        let v = dom.text_of(c);
                        let ph = v.is_empty();
                        let g = |k: &str, d: f32| dom.attr(c, k).and_then(|s| s.parse().ok()).unwrap_or(d).clamp(1.0, 300.0);
                        kind = Some(Kind::Ctl(Ctl::Text { value: if ph { dom.attr(c, "placeholder").unwrap_or("").into() } else { v }, placeholder: ph, tint: self.tint(c, &st), password: false, cols: g("cols", 20.0), rows: g("rows", 2.0) }));
                    }
                    "select" => {
                        let ops: Vec<Id> = dom.descendants(c).into_iter().filter(|&o| dom.tag(o) == "option").collect();
                        let sel = ops.iter().find(|&&o| dom.attr(o, "selected").is_some()).or(ops.first()).map(|&o| dom.text_of(o).trim().to_string()).unwrap_or_default();
                        let f = self.fonts.id(&st);
                        let w = ops.iter().take(200).map(|&o| { let t = dom.text_of(o); self.fonts.width(f, t.trim(), 0.0) }).fold(20.0, f32::max);
                        kind = Some(Kind::Ctl(Ctl::Select(sel, w)));
                    }
                    _ => {}
                }
                if let Some(k) = kind {
                    let mut b = LBox::new(c, st.clone(), if st.display == Display::Inline { Display::InlineBlock } else { st.display });
                    b.kind = k; b.whole = true; b.d0 = b.disp;
                    self.push(b, out);
                    return;
                }
                if st.display == Display::Inline && !st.out_of_flow() && st.float == Side::None {
                    out.push(Flow::I(Inl::Open(st.clone(), c)));
                    self.flow_children(c, &st, out);
                    out.push(Flow::I(Inl::Close));
                    return;
                }
                let disp = if st.clamp > 0 && st.display == Display::Flex { Display::Block } else if &**tag == "button" && st.display == Display::Inline { Display::InlineBlock } else { st.display };
                let mut b = LBox::new(c, st.clone(), disp);
                if out_like(disp) { b.disp = blockify(disp); }
                let g = |k: &str| dom.attr(c, k).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(1).clamp(1, 1000);
                b.span = (g("colspan"), g("rowspan"));
                if disp == Display::ListItem && st.list != ListType::None {
                    let idx = || { let p = dom.parent(c).unwrap_or(0); if let Some(v) = dom.attr(c, "value").and_then(|v| v.parse().ok()) { return v; } let st = dom.attr(p, "start").and_then(|v| v.parse::<i32>().ok()).unwrap_or(1); st + dom.children(p).iter().take_while(|&&x| x != c).filter(|&&x| dom.tag(x) == "li").count() as i32 };
                    b.marker = Some(match st.list { ListType::Disc => "•".into(), ListType::Circle => "◦".into(), ListType::Square => "▪".into(), ListType::Decimal => format!("{}.", idx()).into(), ListType::LowerAlpha => format!("{}.", alpha(idx())).into(), ListType::UpperAlpha => format!("{}.", alpha(idx()).to_uppercase()).into(), ListType::LowerRoman => format!("{}.", roman(idx())).into(), ListType::UpperRoman => format!("{}.", roman(idx()).to_uppercase()).into(), ListType::None => "".into() });
                }
                self.fill(&mut b, c); b.whole = b.marker.is_none() && !is_tablish(b.disp); b.d0 = b.disp;
                self.push(b, out);
            }
            _ => {}
        }
    }
    fn fill(&mut self, b: &mut LBox, n: Id) {
        let st = b.st.clone();
        let mut fl = vec![];
        self.flow_children(n, &st, &mut fl);
        match b.disp {
            Display::Flex | Display::Grid | Display::InlineFlex | Display::InlineGrid => self.items(b, fl),
            Display::Table | Display::InlineTable => self.table_box(b, fl),
            Display::RowGroup | Display::HeadGroup | Display::FootGroup | Display::Row => {
                // Содержимое соберёт table_box родителя
                for f in self.gather(&st, fl) { if let Flow::B(c) | Flow::Atom(c) = f { b.ch.push(c); } }
            }
            _ => self.blocks(b, fl),
        }
    }
    /// Блочный контейнер: либо только строчное содержимое, либо блоки + анонимные блоки.
    fn blocks(&mut self, b: &mut LBox, fl: Vec<Flow>) {
        // «Осиротевшие» части таблиц оборачиваем в таблицу
        let fl = if fl.iter().any(|f| matches!(f, Flow::B(c) if is_tablish(c.disp))) {
            let mut o = vec![]; let mut run: Vec<Flow> = vec![];
            let st = b.st.clone();
            for f in fl { match f { Flow::B(c) if is_tablish(c.disp) => run.push(Flow::B(c)), Flow::I(Inl::Text(t, ..)) if !run.is_empty() && t.trim().is_empty() => {}, f => { if !run.is_empty() { let mut t = LBox::anon(&st, Display::Table); self.table_box(&mut t, std::mem::take(&mut run)); t.bfc = true; o.push(Flow::B(t)); } o.push(f); } } }
            if !run.is_empty() { let mut t = LBox::anon(&st, Display::Table); self.table_box(&mut t, run); t.bfc = true; o.push(Flow::B(t)); }
            o
        } else { fl };
        if !fl.iter().any(|f| matches!(f, Flow::B(_))) { Self::inline_into(b, fl); return; }
        let mut open: Vec<Inl> = vec![];
        let mut run: Vec<Flow> = vec![];
        let st = b.st.clone();
        let flush = |run: &mut Vec<Flow>, open: &[Inl], b: &mut LBox| {
            let blank = run.iter().all(|f| match f { Flow::I(Inl::Text(t, s, _)) => t.bytes().all(|c| c.is_ascii_whitespace()) && !matches!(s.ws, Ws::Pre | Ws::PreWrap), Flow::I(Inl::Open(..) | Inl::Close | Inl::Wbr) => true, Flow::Atom(c) => c.st.out_of_flow(), _ => false });
            if blank { for f in run.drain(..) { if let Flow::Atom(c) = f { b.ch.push(c); } } }
            else {
                let mut a = LBox::anon(&st, Display::Block);
                let mut r = std::mem::take(run);
                for _ in open { r.push(Flow::I(Inl::Close)); }
                Self::inline_into(&mut a, r);
                b.ch.push(a);
            }
            for o in open { run.push(Flow::I(o.clone())); }
        };
        for f in fl {
            match f {
                Flow::B(c) => { flush(&mut run, &open, b); b.ch.push(c); }
                Flow::I(i) => { match &i { Inl::Open(..) => open.push(i.clone()), Inl::Close => { open.pop(); } _ => {} } run.push(Flow::I(i)); }
                f => run.push(f),
            }
        }
        flush(&mut run, &[], b);
    }
    fn inline_into(b: &mut LBox, fl: Vec<Flow>) { for f in fl { match f { Flow::I(i) => b.inl.push(i), Flow::B(c) | Flow::Atom(c) => { b.inl.push(Inl::Box(b.ch.len())); b.ch.push(c); } } } }
    fn items(&mut self, b: &mut LBox, fl: Vec<Flow>) {
        let mut run: Vec<Inl> = vec![];
        let mut depth = 0;
        let st = b.st.clone();
        // Элемент верхнего уровня (в том числе строчный) становится блочным
        let mut cur: Option<(LBox, Vec<Flow>)> = None;
        let flush = |run: &mut Vec<Inl>, b: &mut LBox| { if run.iter().any(|i| matches!(i, Inl::Text(t, ..) if !t.trim().is_empty())) { let mut a = LBox::anon(&st, Display::Block); a.bfc = true; a.inl = std::mem::take(run); b.ch.push(a); } run.clear(); };
        for f in fl {
            if let Some((_, v)) = &mut cur {
                match &f { Flow::I(Inl::Open(..)) => depth += 1, Flow::I(Inl::Close) => depth -= 1, _ => {} }
                if depth == 0 { let (mut c, v) = cur.take().unwrap(); self.blocks(&mut c, v); b.ch.push(c); } else { v.push(f); }
                continue;
            }
            match f {
                Flow::I(Inl::Open(s, n)) => { flush(&mut run, b); let mut c = LBox::new(n, s, Display::Block); c.bfc = true; depth = 1; cur = Some((c, vec![])); }
                Flow::I(i) => run.push(i),
                Flow::B(mut c) | Flow::Atom(mut c) => { flush(&mut run, b); c.disp = blockify(c.disp); c.bfc = true; b.ch.push(c); }
            }
        }
        flush(&mut run, b);
    }
    /// Подряд идущее содержимое таблицы, не относящееся к её строению, попадает в одну безымянную ячейку
    fn gather(&mut self, st: &Rc<Style>, fl: Vec<Flow>) -> Vec<Flow> {
        let (mut o, mut run, mut depth): (Vec<Flow>, Vec<Flow>, usize) = (vec![], vec![], 0);
        let close = |cx: &mut Self, run: &mut Vec<Flow>, o: &mut Vec<Flow>| {
            let run = std::mem::take(run); let solid = run.iter().any(|f| match f { Flow::I(Inl::Text(t, ..)) => !t.trim().is_empty(), Flow::I(_) => false, Flow::B(c) | Flow::Atom(c) => !c.st.out_of_flow() });
            if solid { let mut a = LBox::anon(st, Display::Cell); cx.blocks(&mut a, run); a.bfc = true; o.push(Flow::B(a)); } else { o.extend(run.into_iter().filter(|f| !matches!(f, Flow::I(_)))); }
        };
        for f in fl {
            match &f { Flow::I(Inl::Open(..)) => depth += 1, Flow::I(Inl::Close) => depth = depth.saturating_sub(1), Flow::B(c) | Flow::Atom(c) if depth == 0 && is_tablish(c.disp) => { close(self, &mut run, &mut o); o.push(f); continue; } _ => {} }
            run.push(f);
        }
        close(self, &mut run, &mut o); o
    }
    fn table_box(&mut self, b: &mut LBox, fl: Vec<Flow>) {
        let st = b.st.clone(); let fl = self.gather(&st, fl);
        let mut heads = vec![]; let mut body = vec![]; let mut foot = vec![]; let mut caps = vec![];
        let mut loose: Vec<LBox> = vec![];
        let row_of = |cells: Vec<LBox>, st: &Rc<Style>| { let mut r = LBox::anon(st, Display::Row); r.ch = cells; r };
        let fix_row = |mut r: LBox| -> LBox { let s = r.st.clone(); let ch = std::mem::take(&mut r.ch); for mut c in ch { if c.disp != Display::Cell { if c.st.out_of_flow() { continue; } let mut a = LBox::anon(&s, Display::Cell); c.disp = blockify(c.disp); a.ch.push(c); a.bfc = true; r.ch.push(a); } else { c.bfc = true; r.ch.push(c); } } r };
        for f in fl {
            let c = match f { Flow::B(c) | Flow::Atom(c) => c, _ => continue };
            if c.disp != Display::Cell && !loose.is_empty() && is_tablish(c.disp) { body.push(row_of(std::mem::take(&mut loose), &st)); }
            match c.disp {
                Display::Caption => { let mut c = c; c.disp = Display::Block; c.bfc = true; caps.push(c) }
                Display::Col => {}
                Display::Row => body.push(fix_row(c)),
                Display::HeadGroup | Display::RowGroup | Display::FootGroup => {
                    let v = match c.disp { Display::HeadGroup => &mut heads, Display::FootGroup => &mut foot, _ => &mut body };
                    let gs = c.st.clone();
                    let mut cells = vec![];
                    for r in c.ch { if r.disp == Display::Row { if !cells.is_empty() { v.push(row_of(std::mem::take(&mut cells), &gs)); }
                        // Фон группы переносим на строки без собственного фона
                        let mut r = fix_row(r); if r.st.bg == CLEAR && gs.bg != CLEAR { let mut s = (*r.st).clone(); s.bg = gs.bg; r.st = Rc::new(s); } v.push(r) } else if r.disp == Display::Cell { cells.push(r) } }
                    if !cells.is_empty() { v.push(row_of(cells, &gs)); }
                }
                Display::Cell => { let mut c = c; c.bfc = true; loose.push(c) }
                _ => { if c.st.out_of_flow() { continue; } let mut c = c; c.disp = blockify(c.disp); let mut a = LBox::anon(&st, Display::Cell); a.bfc = true; a.ch.push(c); loose.push(a); }
            }
        }
        if !loose.is_empty() { body.push(row_of(loose, &st)); }
        b.ch = caps;
        b.ch.extend(heads.into_iter().chain(body).chain(foot));
    }

    // ---------- Внутренние размеры ----------

    fn edges(&self, b: &mut LBox, cw: f32) {
        for i in 0..4 { b.m[i] = b.st.m[i].or0(cw); b.p[i] = b.st.p[i].or0(cw).max(0.0); b.b[i] = b.st.border(i); }
        if b.disp == Display::Row { b.p = [0.0; 4]; b.b = [0.0; 4]; b.m = [0.0; 4]; }
        if b.disp == Display::Cell { b.m = [0.0; 4]; }
        if matches!(b.disp, Display::Table) && b.st.collapse { b.p = [0.0; 4]; }
    }
    fn to_border(&self, b: &LBox, v: f32) -> f32 { if b.st.border_box { v.max(b.hedge()) } else { v + b.hedge() } }
    fn to_border_h(&self, b: &LBox, v: f32) -> f32 { if b.st.border_box { v.max(b.vedge()) } else { v + b.vedge() } }

    /// (min-content, max-content) по border-box
    fn intrinsic(&mut self, b: &mut LBox) -> (f32, f32) {
        if let Some(m) = b.mm { return m; } b.unhide();
        self.edges(b, 0.0);
        let e = b.hedge();
        let (mut mn, mut mx) = self.intrinsic_content(b);
        mn += e; mx += e;
        if let (Some(w), false) = (b.st.w.px(None), b.disp == Display::Cell || b.disp == Display::Table) { let w = self.to_border(b, w); mn = w; mx = w; }
        else if let Some(w) = b.st.w.px(None) { let w = self.to_border(b, w); mx = w.max(mn); if b.disp == Display::Table { mn = mn.max(w); } }
        else if let (Some(r), Some(h), L::Auto, false) = (b.st.ratio, b.st.h.px(None), &b.st.w, b.replaced()) { let v = b.vedge(); let h = self.to_border_h(b, h); mx = if b.st.border_box { h * r } else { (h - v) * r + e }; mn = mn.min(mx); }
        if b.replaced() && matches!(b.st.w, L::Pct(_)) { mn = e; }
        if b.replaced() && matches!(b.st.maxw, L::Pct(_)) { mn = e; }
        if let Some(w) = b.st.maxw.px(None) { let w = self.to_border(b, w); mx = mx.min(w); mn = mn.min(w); }
        if let Some(w) = b.st.minw.px(None) { let w = self.to_border(b, w); mx = mx.max(w); mn = mn.max(w); }
        mx = mx.max(mn);
        b.mm = Some((mn, mx));
        (mn, mx)
    }
    /// Ширина, которую задаёт известная высота: у блока с aspect-ratio, картинки, значка SVG. up — блок растягивается на высоту строки ih
    fn tied(&mut self, c: &LBox, ih: Option<f32>, up: bool) -> Option<f32> {
        let cs = &c.st; if !cs.w.is_auto() || !(cs.ratio.is_some() || matches!(c.kind, Kind::Svg(_) | Kind::Image { .. })) { return None; } let (he, ve) = (c.hedge(), c.vedge());
        let h = cs.h.px(ih).map(|h| self.to_border_h(c, h)).or_else(|| if cs.h.is_auto() && !c.replaced() && up && !cs.m[0].is_auto() && !cs.m[2].is_auto() { ih.map(|h| (h - c.m[0] - c.m[2]).max(0.0)) } else { None })?;
        Some(if c.replaced() { self.natural(c, None, Some((h - ve).max(0.0))).0 + he } else { let r = cs.ratio.unwrap_or(1.0); if cs.border_box { (h * r).max(he) } else { (h - ve) * r + he } })
    }
    fn outer_mm(&mut self, c: &mut LBox) -> (f32, f32) { let (a, b) = self.intrinsic(c); let m = c.st.m[1].px(None).unwrap_or(0.0) + c.st.m[3].px(None).unwrap_or(0.0); ((a + m).max(0.0), (b + m).max(0.0)) }
    fn intrinsic_content(&mut self, b: &mut LBox) -> (f32, f32) {
        if b.replaced() { let (w, _) = self.natural(b, None, None); return (w, w); }
        match b.disp {
            Display::Flex | Display::InlineFlex => {
                let gap = b.st.gap.1.px(None).unwrap_or(0.0);
                let (mut mn, mut mx, mut k) = (0.0f32, 0.0f32, 0);
                let col = b.st.fdir_col; let wrap = b.st.fwrap; let ih = if col { None } else { b.st.h.px(None).map(|h| self.to_border_h(b, h) - b.vedge()) }; let ai = b.st.ai;
                for c in b.ch.iter_mut().filter(|c| !c.st.out_of_flow()) {
                    let (mut a, mut z) = self.outer_mm(c); if ih.is_some() { let up = !wrap && matches!(if c.st.aself == Al::Auto { ai } else { c.st.aself }, Al::Normal | Al::Stretch); if let Some(t) = self.tied(c, ih, up) { let m = c.st.m[1].px(None).unwrap_or(0.0) + c.st.m[3].px(None).unwrap_or(0.0); (a, z) = (t + m, t + m); } }
                    if col { mn = mn.max(a); mx = mx.max(z); } else { if wrap { mn = mn.max(a) } else { mn += a } mx += z; k += 1; }
                }
                if !col && k > 1 { mx += gap * (k - 1) as f32; if !wrap { mn += gap * (k - 1) as f32; } }
                (mn, mx)
            }
            Display::Grid | Display::InlineGrid => {
                // Колонки, которых нет в шаблоне, добавляет grid-auto-flow: column
                if b.st.gflow_col && b.st.cols.tracks.is_empty() && b.st.cols.auto_rep.is_none() {
                    let rows = b.st.rows.tracks.len().max(b.st.areas.len()).max(1); let gap = b.st.gap.1.px(None).unwrap_or(0.0); let (mut mn, mut mx, mut k, mut at) = (0.0, 0.0, 0, 0); let mut col = (0.0f32, 0.0f32);
                    for c in b.ch.iter_mut().filter(|c| !c.st.out_of_flow()) { let (a, z) = self.outer_mm(c); let full = matches!(c.st.gr, (GLine::Line(1), GLine::Span(s)) if s as usize >= rows) || matches!(c.st.gr, (GLine::Line(1), GLine::Line(-1))) || matches!(c.st.gr.1, GLine::Span(s) if s as usize >= rows); if at > 0 && (full || at >= rows) { mn += col.0; mx += col.1; k += 1; at = 0; col = (0.0, 0.0); } col = (col.0.max(a), col.1.max(z)); at += if full { rows } else { 1 }; }
                    if at > 0 { mn += col.0; mx += col.1; k += 1; } let g = gap * (k.max(1) - 1) as f32; return (mn + g, mx + g);
                }
                let n = b.st.cols.tracks.len().max(1);
                let gap = b.st.gap.1.px(None).unwrap_or(0.0);
                if n == 1 && b.st.cols.auto_rep.is_none() { let (mut mn, mut mx) = (0.0f32, 0.0f32); for c in b.ch.iter_mut().filter(|c| !c.st.out_of_flow()) { let (a, z) = self.outer_mm(c); mn = mn.max(a); mx = mx.max(z); } return (mn, mx); }
                let mut cols = vec![(0.0f32, 0.0f32); n];
                for (i, c) in b.ch.iter_mut().filter(|c| !c.st.out_of_flow()).enumerate() { let (a, z) = self.outer_mm(c); let j = match c.st.gc.0 { GLine::Line(l) if l > 0 => (l as usize - 1).min(n - 1), _ => i % n }; if matches!(c.st.gc.1, GLine::Span(s) if s > 1) || matches!(c.st.gc.0, GLine::Span(s) if s > 1) || matches!((&c.st.gc.0, &c.st.gc.1), (GLine::Line(1), GLine::Line(-1))) { continue; } cols[j].0 = cols[j].0.max(a); cols[j].1 = cols[j].1.max(z); }
                for (j, t) in b.st.cols.tracks.iter().enumerate() { if let Track::Len(l) = t { if let Some(p) = l.px(None) { cols[j] = (p, p); } } }
                let g = gap * (n - 1) as f32;
                (cols.iter().map(|c| c.0).sum::<f32>() + g, cols.iter().map(|c| c.1).sum::<f32>() + g)
            }
            Display::Table | Display::InlineTable => { let c = self.table_cols(b, None); let g = self.table_gap(b) * (c.len() + 1) as f32; (c.iter().map(|c| c.0).sum::<f32>() + g, c.iter().map(|c| c.1).sum::<f32>() + g) }
            _ => {
                if !b.inl.is_empty() { return self.intrinsic_inline(b); }
                let (mut mn, mut mx, mut fl) = (0.0f32, 0.0f32, 0.0f32);
                for c in b.ch.iter_mut().filter(|c| !c.st.out_of_flow()) { let (a, z) = self.outer_mm(c); mn = mn.max(a); if c.st.float != Side::None { fl += z; mx = mx.max(fl); } else { if c.st.clear != Side::None { fl = 0.0; } mx = mx.max(z); } }
                (mn, mx)
            }
        }
    }
    fn intrinsic_inline(&mut self, b: &mut LBox) -> (f32, f32) {
        let (mut mn, mut mx, mut line, mut word) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        let mut sp = 0.0; // висящий пробел
        let mut stack: Vec<f32> = vec![];
        let inl = std::mem::take(&mut b.inl);
        for i in &inl {
            match i {
                Inl::Text(t, s, _) => {
                    let f = self.fonts.id(s);
                    let nowrap = matches!(s.ws, Ws::Nowrap | Ws::Pre);
                    let pre = matches!(s.ws, Ws::Pre | Ws::PreWrap | Ws::PreLine);
                    for (k, ln) in t.split('\n').enumerate() {
                        if k > 0 { if pre { mx = mx.max(line); mn = mn.max(word); line = 0.0; word = 0.0; sp = 0.0; } else { if line > 0.0 { sp = self.fonts.get(f).space; } if !nowrap { mn = mn.max(word); word = 0.0; } } }
                        if s.ws == Ws::PreWrap && !(s.any || s.break_all) {
                            // Пробелы сохраняются, но перенос по ним разрешён
                            for w in ln.replace('\t', "        ").split_inclusive(' ') { let ww = self.fonts.width(f, w, s.ls); line += ww; if w.contains(is_cjk) { mn = mn.max(word); word = s.fs; } else { word += self.fonts.width(f, w.trim_end_matches(' '), s.ls); } if w.ends_with(' ') { mn = mn.max(word); word = 0.0; } }
                            continue;
                        }
                        if s.ws == Ws::PreWrap { line += self.fonts.width(f, &ln.replace('\t', "        "), s.ls); word = word.max(s.fs); continue; }
                        if s.ws == Ws::Pre { let w = self.fonts.width(f, &ln.replace('\t', "        "), s.ls); line += w; word += w; continue; }
                        let mut first = true;
                        for w in ln.split([' ', '\t', '\r', '\u{c}']) {
                            if !first { if line > 0.0 { sp = self.fonts.get(f).space + s.ls; } if !nowrap { mn = mn.max(word); word = 0.0; } }
                            first = false;
                            if w.is_empty() { continue; }
                            line += sp; if nowrap { word += sp; } sp = 0.0;
                            let ww = self.fonts.width(f, w, s.ls);
                            line += ww;
                            if s.any || s.break_all { word = word.max(s.fs); } else if w.contains(is_cjk) { mn = mn.max(word); word = s.fs; } else { word += ww; }
                        }
                    }
                }
                Inl::Open(s, _) => { let g = |i: usize| s.m[i].px(None).unwrap_or(0.0) + s.p[i].px(None).unwrap_or(0.0) + s.border(i); line += g(3); word += g(3); stack.push(g(1)); }
                Inl::Close => { let v = stack.pop().unwrap_or(0.0); line += v; word += v; }
                Inl::Box(k) => { let c = &mut b.ch[*k]; if c.st.out_of_flow() { continue; } let fl = c.st.float != Side::None; let nw = b.st.ws == Ws::Nowrap; let (a, z) = self.outer_mm(c); mn = mn.max(a); line += sp + z; sp = 0.0; if fl { continue; } if nw { word += z } else { mn = mn.max(word); word = 0.0; } }
                Inl::Br(_) => { mx = mx.max(line); mn = mn.max(word); line = 0.0; word = 0.0; sp = 0.0; }
                Inl::Wbr => { mn = mn.max(word); word = 0.0; }
            }
        }
        b.inl = inl;
        // Запас от накопления ошибок округления
        (mn.max(word).ceil(), (mx.max(line) + 0.5).ceil())
    }
    /// Собственный размер содержимого замещаемого элемента с учётом заданных width/height.
    fn natural(&mut self, b: &LBox, w: Option<f32>, h: Option<f32>) -> (f32, f32) {
        let st = &b.st;
        let (iw, ih, mut ratio) = match &b.kind {
            Kind::Image { iw, ih, alt, .. } => if *iw > 0.0 { (*iw, *ih, Some(iw / ih.max(0.01))) } else { let t = alt.as_ref().map(|a| { let f = self.fonts.id(st); (self.fonts.width(f, a, 0.0).min(300.0), st.fs * 1.4) }).unwrap_or((0.0, 0.0)); (t.0, t.1, None) },
            Kind::Svg(s) => (s.w.unwrap_or(if s.h.is_some() { s.h.unwrap() * s.ratio() } else { 300.0 }), s.h.unwrap_or(s.w.unwrap_or(300.0) / s.ratio()), Some(s.ratio())),
            Kind::Ctl(c) => {
                let f = self.fonts.id(st);
                let lh = st.line_height().unwrap_or(self.fonts.get(f).asc + self.fonts.get(f).desc);
                match c { Ctl::Text { cols, rows, .. } => ((cols * st.fs * 0.55).round(), (rows * lh).round(), None), Ctl::Check(_) | Ctl::Radio(_) => (11.0, 11.0, None), Ctl::Range(..) => (129.0, 16.0, None), Ctl::Select(_, tw) => (*tw, lh.round(), None) }
            }
            Kind::Frame => (300.0, 150.0, None),
            Kind::Box => (0.0, 0.0, None),
        };
        if ratio.is_none() || st.ratio.is_some() && (iw == 0.0 || st.hard) { ratio = st.ratio.or(ratio); }
        match (w, h) { (Some(w), Some(h)) => (w, h), (Some(w), None) => (w, ratio.map(|r| w / r).unwrap_or(ih)), (None, Some(h)) => (ratio.map(|r| h * r).unwrap_or(iw), h), _ => (iw, ih) }
    }

    // ---------- Основная функция ----------

    /// cw/ch — размер содержащего блока; fw/fh — принудительный border-box размер от flex/grid/table.
    fn layout(&mut self, b: &mut LBox, cw: f32, ch: Option<f32>, fw: Option<f32>, fh: Option<f32>, bfc: Option<(&mut Bfc, f32, f32)>) {
        let own = b.bfc || bfc.is_none(); b.unhide();
        let bits = |v: Option<f32>| v.map(|v| v.to_bits()).unwrap_or(u32::MAX);
        // Обычный блок зависит от окружения только через float: если все прежние кончились выше него, результат тоже можно запомнить
        let (mut pure, had) = (false, bfc.as_ref().map(|f| f.0.f.iter().map(|x| x.4 - f.2).fold(f32::MIN, f32::max)).unwrap_or(0.0));
        let key = [cw.to_bits(), bits(ch), bits(fw), bits(fh), b.disp as u32 | (own as u32) << 8];
        if !own && b.key == Some(key) && had <= b.low + 0.01 { let (f, ox, oy) = bfc.unwrap(); f.ask(oy + b.low); f.f.extend(b.fl.iter().map(|x| (x.0, x.1 + ox, x.2 + ox, x.3 + oy, x.4 + oy))); b.h = b.h0; self.edges(b, cw); return; }
        if own && b.key == Some(key) { b.h = b.h0; self.edges(b, cw); return; }
        if own {
            // Растяжение по высоте обычного блока не меняет его содержимое
            if let (Some(k), Some(h), Display::Block, false) = (b.key, fh, b.disp, b.replaced() || b.node != NONE && self.dom.tag(b.node) == "button") { if k[0] == key[0] && k[1] == key[1] && k[2] == key[2] && k[4] == key[4] && k[3] == u32::MAX && h >= b.natural_h && !has_abs(b) && !pct_high(b) { b.h = h; return; } }
        }
        self.edges(b, cw); b.fl.clear(); b.low = 0.0;
        let st = b.st.clone();
        let (he, ve) = (b.hedge(), b.vedge());
        // Ширина
        let avail = (cw - b.m[1] - b.m[3]).max(0.0);
        let shrink = is_inline(b.disp) || st.float != Side::None || st.out_of_flow() || matches!(b.disp, Display::Table | Display::InlineTable) || b.node != NONE && !matches!(b.disp, Display::Cell) && self.dom.tag(b.node) == "button";
        let lim = |s: &Self, b: &mut LBox, w: f32| -> f32 {
            let mut w = w;
            match st.maxw { L::Auto => {} L::MinC => { let m = s_int(s, b).0; w = w.min(m) } L::MaxC | L::FitC => { let m = s_int(s, b).1; w = w.min(m) } ref l => if let Some(m) = l.px(Some(cw)) { w = w.min(if st.border_box { m.max(he) } else { m + he }) } }
            match st.minw { L::Auto => {} L::MinC => { let m = s_int(s, b).0; w = w.max(m) } L::MaxC | L::FitC => { let m = s_int(s, b).1; w = w.max(m) } ref l => if let Some(m) = l.px(Some(cw)) { w = w.max(if st.border_box { m.max(he) } else { m + he }) } }
            w.max(he)
        };
        fn s_int(_: &Ctx, b: &LBox) -> (f32, f32) { b.mm.unwrap_or((0.0, 1e6)) }
        if matches!(st.maxw, L::MinC | L::MaxC | L::FitC) || matches!(st.minw, L::MinC | L::MaxC | L::FitC) { self.intrinsic(b); self.edges(b, cw); }
        let hpx = st.h.px(ch).map(|h| self.to_border_h(b, h));
        let limh = |h: f32| { let c = |v: f32| if st.border_box { v.max(ve) } else { v + ve }; let mut h = h; if let Some(m) = st.maxh.px(ch) { h = h.min(c(m)); } if let Some(m) = st.minh.px(ch) { h = h.max(c(m)); } h.max(ve) };

        if b.replaced() {
            let w0 = fw.or(st.w.px(Some(cw)).map(|w| self.to_border(b, w)));
            let h0 = fh.or(hpx);
            // У рисунка SVG с одним viewBox своего размера нет: он занимает всю ширину
            let w0 = w0.or_else(|| matches!(&b.kind, Kind::Svg(s) if s.w.is_none() && s.h.is_none() && s.vb.is_some() && h0.is_none() && fh.is_none()).then(|| (cw - b.m[1] - b.m[3]).max(he)));
            let (nw, nh) = self.natural(b, w0.map(|w| w - he), h0.map(|h| h - ve));
            let mut w = w0.unwrap_or(nw + he); let mut h = h0.unwrap_or(nh + ve);
            if fw.is_none() { let l = lim(self, b, w); if l != w { if h0.is_none() && !matches!(b.kind, Kind::Ctl(_)) && w > he { h = (l - he) * (h - ve) / (w - he) + ve; } w = l; } }
            if fh.is_none() { let l = limh(h); if l != h { if w0.is_none() && h > ve && !matches!(b.kind, Kind::Ctl(_)) { w = (w - he) * (l - ve) / (h - ve) + he; } h = l; } }
            b.w = w; b.h = h; b.base = h;
            if let Kind::Ctl(c) = &b.kind { let f = self.fonts.id(&st); let fd = self.fonts.get(f); b.base = if matches!(c, Ctl::Check(_) | Ctl::Radio(_) | Ctl::Range(..)) { h - 1.0 } else { b.ot() + ((h - ve) - fd.asc - fd.desc).max(0.0) / 2.0 + fd.asc }; }
            b.mb = b.m[2]; b.key = Some(key); b.natural_h = h; b.h0 = h;
            return;
        }
        let mut w = match fw { Some(w) => w, None => {
            let v = match &st.w {
                L::Auto => None, L::MinC => Some(self.intrinsic(b).0), L::MaxC => Some(self.intrinsic(b).1), L::FitC => { let (a, z) = self.intrinsic(b); Some(z.min(avail).max(a)) }
                l => l.px(Some(cw)).map(|w| self.to_border(b, w)),
            };
            let v = v.unwrap_or_else(|| { if let (Some(r), Some(h)) = (st.ratio, fh.or(hpx)) { (h - ve) * r + he } else if shrink { let (a, z) = self.intrinsic(b); z.min(avail).max(a) } else { avail } });
            self.edges(b, cw);
            lim(self, b, v)
        } };
        if matches!(b.disp, Display::Table | Display::InlineTable) { let mn = self.intrinsic(b).0; self.edges(b, cw); w = w.max(mn); }
        b.w = w;
        let iw = (w - he).max(0.0);
        let defh = fh.or(hpx.map(limh)).or(st.ratio.filter(|_| st.h.is_auto()).map(|r| limh(iw / r + ve)));
        let ih = defh.map(|h| (h - ve).max(0.0));
        let minh = st.minh.px(ch).map(|m| if st.border_box { (m - ve).max(0.0) } else { m }).unwrap_or(0.0);
        for c in &mut b.ch { if c.st.out_of_flow() { c.x = b.p[3] + b.b[3]; c.y = b.p[0] + b.b[0]; } }
        b.mb = b.m[2];
        let content = match b.disp {
            Display::Flex | Display::InlineFlex => { let maxh = st.maxh.px(ch).map(|m| if st.border_box { (m - ve).max(0.0) } else { m }).unwrap_or(f32::INFINITY); self.flex(b, iw, ih, minh, maxh.max(minh)) }
            Display::Grid | Display::InlineGrid => self.grid(b, iw, ih),
            Display::Table | Display::InlineTable => self.table(b, iw, ih),
            _ => {
                let (ol, ot) = (b.ol(), b.ot());
                if own {
                    let mut f = Bfc::default();
                    let h = if b.inl.is_empty() { self.flow(b, iw, ih, &mut f, ol, ot, true) } else { self.inline(b, iw, ih, &mut f, ol, ot) };
                    h.max(f.bottom() - ot)
                } else {
                    let (f, ox, oy) = bfc.unwrap();
                    let (n, was) = (f.f.len(), f.low.replace(f32::INFINITY));
                    let h = if b.inl.is_empty() { self.flow(b, iw, ih, f, ox + ol, oy + ot, false) } else { self.inline(b, iw, ih, f, ox + ol, oy + ot) }; b.low = (f.low.get() - oy).min(0.0); f.ask(was); pure = had <= b.low + 0.01; if pure { b.fl = f.f[n..].iter().map(|x| (x.0, x.1 - ox, x.2 - ox, x.3 - oy, x.4 - oy)).collect(); } h
                }
            }
        };
        b.natural_h = limh(content + ve);
        b.h = defh.unwrap_or(b.natural_h);
        // aspect-ratio не должен обрезать содержимое
        if fh.is_none() && hpx.is_none() && st.ratio.is_some() { b.h = b.h.max(b.natural_h); }
        if matches!(b.disp, Display::Block | Display::InlineBlock) && b.node != NONE && matches!(self.dom.tag(b.node), "button" | "input") { let extra = b.h - (content + ve); if extra > 0.5 { shift(b, extra / 2.0); } }
        b.h0 = b.h; b.abs = abs_in(b) || st.clamp > 0 && !b.ch.is_empty(); b.loose = leak(b); b.key = (own || pure && b.loose == 0).then_some(key);
        if st.positioned() || st.tr.is_some() { let (x, y, w, h) = (b.b[3], b.b[0], b.w - b.b[1] - b.b[3], b.h - b.b[0] - b.b[2]); self.place_abs(b, x, y, w, h, false); }
    }

    fn eff_mt(&self, b: &LBox, cw: f32) -> f32 {
        let own = b.st.m[0].or0(cw);
        if b.bfc || !b.inl.is_empty() || b.replaced() || b.st.border(0) > 0.0 || b.st.p[0].or0(cw) > 0.0 || b.marker.is_some() { return own; }
        match b.ch.iter().find(|c| !c.st.out_of_flow() && c.st.float == Side::None) { Some(c) if c.st.clear == Side::None => collapse(own, self.eff_mt(c, cw)), _ => own }
    }

    fn flow(&mut self, b: &mut LBox, iw: f32, ih: Option<f32>, bfc: &mut Bfc, ox: f32, oy: f32, own: bool) -> f32 {
        let (ol, ot) = (b.ol(), b.ot());
        let top_open = !own && b.p[0] == 0.0 && b.b[0] == 0.0 && b.marker.is_none();
        let (mut y, mut pend, mut first) = (0.0f32, 0.0f32, true);
        let mut ch = std::mem::take(&mut b.ch);
        for c in &mut ch {
            if c.st.out_of_flow() { c.x = ol; c.y = ot + y + if first && top_open { 0.0 } else { pend }; continue; }
            if c.st.float != Side::None {
                self.layout(c, iw, ih, None, None, None);
                let mut fy = y + if first && top_open { 0.0 } else { pend }; bfc.ask(oy + fy);
                if c.st.clear != Side::None { fy = fy.max(bfc.clear(c.st.clear) - oy); }
                let (x, fy) = bfc.place(c.st.float == Side::Left, c.w + c.m[1] + c.m[3], c.h + c.m[0] + c.m[2], oy + fy, ox, ox + iw);
                c.x = x - ox + ol + c.m[3]; c.y = fy - oy + ot + c.m[0];
                continue;
            }
            let mt = self.eff_mt(c, iw);
            let gap = if first && top_open { 0.0 } else { collapse(pend, mt) };
            let mut cy = y + gap; bfc.ask(oy + cy);
            if c.st.clear != Side::None { cy = cy.max(bfc.clear(c.st.clear) - oy); }
            let mut cx = 0.0;
            if c.bfc && !bfc.f.is_empty() {
                // Новый контекст форматирования не пересекается с float
                self.edges(c, iw);
                let need = match c.st.w.px(Some(iw)) { Some(w) => self.to_border(c, w), None => { let m = self.intrinsic(c).0; self.edges(c, iw); m } };
                loop {
                    let (l, r) = bfc.band(oy + cy, 1.0, ox, ox + iw);
                    if r - l >= need.min(iw) || (l <= ox && r >= ox + iw) { cx = l - ox; let all = l <= ox && r >= ox + iw; self.layout(c, if all { iw } else { r - l }, ih, None, None, None); if c.st.w.px(Some(iw)).is_some() || (r - l) < iw && matches!(c.st.w, L::Pct(_)) { self.layout(c, iw, ih, None, None, None); } break; }
                    match bfc.next_edge(oy + cy) { Some(n) => cy = n - oy, None => { self.layout(c, iw, ih, None, None, None); break; } }
                }
            } else if c.bfc { self.layout(c, iw, ih, None, None, None); }
            else {
                self.edges(c, iw);
                // Позицию по x внутри BFC нужно знать до вёрстки (центрирование через auto)
                let x = self.auto_x(c, iw, None);
                self.layout(c, iw, ih, None, None, Some((bfc, ox + x, oy + cy)));
            }
            let x = self.auto_x(c, iw - cx, Some(c.w));
            c.x = ol + cx + x;
            c.y = ot + cy;
            let empty = c.h == 0.0 && !c.bfc && c.inl.is_empty() && !c.replaced();
            if empty { pend = collapse(collapse(pend, mt), c.mb); if first && top_open { first = false; } continue; }
            y = cy + c.h;
            pend = c.mb;
            first = false;
        }
        for c in &mut ch { self.relative(c, iw, ih); }
        b.ch = ch;
        let bottom_open = !own && b.p[2] == 0.0 && b.b[2] == 0.0 && ih.is_none() && b.st.minh.px(None).unwrap_or(0.0) == 0.0;
        b.base = b.ch.iter().rev().find(|c| !c.st.out_of_flow() && c.st.float == Side::None).map(|c| c.y + c.base).unwrap_or(ot + y);
        if bottom_open { b.mb = collapse(b.m[2], pend); y } else { y + pend.max(0.0) }
    }
    fn relative(&self, c: &mut LBox, iw: f32, ih: Option<f32>) {
        if c.st.pos == Position::Relative {
            c.x += c.st.inset[3].px(Some(iw)).or(c.st.inset[1].px(Some(iw)).map(|v| -v)).unwrap_or(0.0);
            c.y += c.st.inset[0].px(ih).or(c.st.inset[2].px(ih).map(|v| -v)).unwrap_or(0.0);
        }
        // Абсолютный блок сдвинет place_abs: здесь он пока только узнаёт своё место в потоке
        if let (Some((x, y, _)), false) = (&c.st.tr, matches!(c.st.pos, Position::Absolute | Position::Fixed)) { c.x += x.or0(c.w); c.y += y.or0(c.h); }
    }
    /// Смещение по x с учётом margin:auto
    fn auto_x(&self, c: &LBox, iw: f32, w: Option<f32>) -> f32 {
        let w = w.or_else(|| { let w = c.st.w.px(Some(iw)).map(|w| self.to_border(c, w)); let m = c.st.maxw.px(Some(iw)).map(|w| self.to_border(c, w)); match (w, m) { (Some(a), Some(b)) => Some(a.min(b)), (None, Some(b)) => Some(b.min(iw - c.m[1] - c.m[3])), (a, _) => a } });
        let Some(w) = w else { return c.m[3] };
        let free = iw - w - c.m[1] - c.m[3];
        match (c.st.m[3].is_auto(), c.st.m[1].is_auto()) { (true, true) => (free / 2.0).max(0.0), (true, false) => free.max(0.0), _ => c.m[3] }
    }

    fn place_abs(&mut self, b: &mut LBox, cx: f32, cy: f32, cw: f32, ch: f32, fixed: bool) {
        // Позиционированный строчный элемент — содержащий блок для absolute внутри него
        let mut own: HashMap<usize, (f32, f32, f32, f32)> = HashMap::new(); if !fixed && b.inl.iter().any(|i| matches!(i, Inl::Open(s, _) if s.positioned())) {
            let mut open: Vec<Option<(f32, f32, f32, f32)>> = vec![]; for i in &b.inl { match i {
                Inl::Open(s, n) => { let up = open.last().copied().flatten(); open.push(if s.positioned() { b.frags.iter().filter_map(|f| match f { Frag::Bg { x, y, w, h, node, .. } if node == n => Some((*x, *y, *x + *w, *y + *h)), _ => None }).reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))).map(|(x, y, r, d)| (x + s.border(3), y + s.border(0), (r - x - s.border(1) - s.border(3)).max(0.0), (d - y - s.border(0) - s.border(2)).max(0.0))).or(up) } else { up }); }
                Inl::Close => { open.pop(); } Inl::Box(k) => if let Some(Some(q)) = open.last() { own.insert(*k, *q); }, _ => {} } }
        }
        let mut v = std::mem::take(&mut b.ch);
        for (k, c) in v.iter_mut().enumerate() {
            let (cx, cy, cw, ch) = own.get(&k).copied().unwrap_or((cx, cy, cw, ch));
            let target = if fixed { c.st.pos == Position::Fixed } else { c.st.pos == Position::Absolute };
            if target {
                let i: Vec<Option<f32>> = (0..4).map(|k| c.st.inset[k].px(Some(if k % 2 == 0 { ch } else { cw }))).collect();
                self.edges(c, cw);
                let fw = match (i[3], i[1], c.st.w.is_auto() && !c.replaced()) { (Some(l), Some(r), true) => { let mut w = (cw - l - r - c.m[1] - c.m[3]).max(0.0); if let Some(m) = c.st.maxw.px(Some(cw)) { w = w.min(self.to_border(c, m)); } if let Some(m) = c.st.minw.px(Some(cw)) { w = w.max(self.to_border(c, m)); } Some(w) } _ => None };
                let fh = match (i[0], i[2], c.st.h.is_auto() && !c.replaced()) { (Some(t), Some(bt), true) => Some((ch - t - bt - c.m[0] - c.m[2]).max(0.0)), _ => None };
                let av = cw - i[3].unwrap_or(0.0) - i[1].unwrap_or(0.0);
                if fw.is_none() && c.st.w.is_auto() { self.layout(c, av.max(0.0), Some(ch), None, fh, None); } else { self.layout(c, cw, Some(ch), fw, fh, None); }
                match (i[3], i[1]) {
                    (Some(l), Some(r)) => { let free = cw - l - r - c.w - c.m[1] - c.m[3]; c.x = cx + l + c.m[3] + match (c.st.m[3].is_auto(), c.st.m[1].is_auto()) { (true, true) => free / 2.0, (true, false) => free, _ => 0.0 }; }
                    (Some(l), None) => c.x = cx + l + c.m[3], (None, Some(r)) => c.x = cx + cw - r - c.w - c.m[1], _ => c.x += c.m[3],
                }
                match (i[0], i[2]) {
                    (Some(t), Some(bt)) => { let free = ch - t - bt - c.h - c.m[0] - c.m[2]; c.y = cy + t + c.m[0] + if c.st.m[0].is_auto() && c.st.m[2].is_auto() { free / 2.0 } else { 0.0 }; }
                    (Some(t), None) => c.y = cy + t + c.m[0], (None, Some(bt)) => c.y = cy + ch - bt - c.h - c.m[2], _ => c.y += c.m[0],
                }
                if let Some((x, y, _)) = &c.st.tr { c.x += x.or0(c.w); c.y += y.or0(c.h); }
                // Закреплённое внутри закреплённого тоже отсчитывается от окна
                if fixed { let (x, y) = (cx - c.x, cy - c.y); self.place_abs(c, x, y, cw, ch, true); }
            } else if (fixed || !(c.st.positioned() || c.st.tr.is_some())) && (c.abs || rowish(c)) { let (x, y) = (cx - c.x, cy - c.y); self.place_abs(c, x, y, cw, ch, fixed); }
        }
        b.ch = v;
    }

    /// Вёрстка всего документа; возвращает высоту.
    pub fn run(&mut self, b: &mut LBox) -> f32 {
        let (vw, vh) = (self.env.vw, self.env.vh);
        self.layout(b, vw, Some(vh), None, None, None);
        b.x = b.m[3]; b.y = b.m[0];
        if b.st.m[3].is_auto() { b.x = self.auto_x(b, vw, Some(b.w)); }
        if !b.st.positioned() { let h = b.h.max(vh); self.place_abs(b, -b.x, -b.y, vw, h, false); }
        self.place_abs(b, -b.x, -b.y, vw, vh, true);
        b.h + b.m[0] + b.m[2]
    }
}
fn out_like(d: Display) -> bool { matches!(d, Display::Contents) }
/// Есть ли дети, чья высота зависит от высоты этого блока
fn pct_high(b: &LBox) -> bool { let p = |l: &L| matches!(l, L::Pct(_) | L::Calc(_)); b.ch.iter().any(|c| p(&c.st.h) || p(&c.st.minh) || p(&c.st.maxh) || (c.node == NONE && pct_high(c))) }
fn rowish(b: &LBox) -> bool { matches!(b.disp, Display::Row | Display::RowGroup | Display::HeadGroup | Display::FootGroup) }
/// То же, что считает note, но по готовым ответам детей
fn leak(b: &LBox) -> u8 { fn kids(b: &LBox) -> u8 { b.ch.iter().fold(0, |l, c| l | if rowish(c) { kids(c) } else { c.loose } | match c.st.pos { Position::Fixed => 2, Position::Absolute => 1, _ => 0 }) } let mut l = if b.abs { kids(b) } else { 0 }; if b.st.positioned() || b.st.tr.is_some() { l &= 2; } if b.st.clamp > 0 { l |= 2; } l }
fn abs_in(b: &LBox) -> bool { b.ch.iter().any(|c| c.st.out_of_flow() || c.abs || rowish(c) && abs_in(c)) }
/// Отмечает блоки, чьё содержимое отсчитывается от чего-то снаружи: у них место внутренних блоков уже подменено окончательным
fn note(b: &mut LBox) -> u8 {
    b.loose = 0; if !b.abs && !rowish(b) { return 0; } let mut l = 0; for c in &mut b.ch { l |= note(c) | match c.st.pos { Position::Fixed => 2, Position::Absolute => 1, _ => 0 }; }
    if b.st.positioned() || b.st.tr.is_some() { l &= 2; } if b.st.clamp > 0 { l |= 2; } b.loose = l; l
}
fn purge(b: &mut LBox) { if !b.abs && !rowish(b) { return; } if b.loose > 0 { b.key = None; } for c in &mut b.ch { purge(c); } }
/// Разбирает прошлую вёрстку на блоки, которые можно взять как есть: clean — узлы, внутри которых ничего не менялось
pub fn harvest(mut root: LBox, clean: &[bool]) -> HashMap<Id, LBox> {
    fn go(mut b: LBox, clean: &[bool], o: &mut HashMap<Id, LBox>) { if b.whole && b.loose == 0 && clean.get(b.node as usize) == Some(&true) { purge(&mut b); o.insert(b.node, b); } else { for c in std::mem::take(&mut b.ch) { go(c, clean, o); } } }
    note(&mut root); let mut o = HashMap::new(); go(root, clean, &mut o); o
}
fn has_abs(b: &LBox) -> bool { b.ch.iter().any(|c| c.st.out_of_flow() || has_abs(c)) }
fn shift(b: &mut LBox, d: f32) {
    for f in &mut b.frags { match f { Frag::Text { y, .. } | Frag::Bg { y, .. } => *y += d } }
    for c in &mut b.ch { if !c.st.out_of_flow() { c.y += d; } }
    b.base += d;
}

/// Размер холста в точках рисунка
pub fn canvas_size(d: &Dom, n: Id) -> (u32, u32) { let g = |k: &str, z: u32| d.attr(n, k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| *v >= 0.0).map(|v| v as u32).unwrap_or(z); (g("width", 300), g("height", 150)) }
pub fn image_src(dom: &Dom, n: Id) -> Option<String> {
    let pick = |s: &str| -> Option<String> {
        // Берём из srcset вариант, ближайший к 1x, но не мельче
        let mut best: Option<(f32, String)> = None;
        for c in s.split(", ").flat_map(|x| x.split(",\n")) {
            let mut it = c.trim().trim_end_matches(',').split_whitespace();
            let u = it.next()?;
            let d = it.next().map(|d| if let Some(w) = d.strip_suffix('w') { w.parse::<f32>().unwrap_or(800.0) / 800.0 } else { d.trim_end_matches('x').parse().unwrap_or(1.0) }).unwrap_or(1.0);
            let score = if d >= 1.0 { d } else { 10.0 - d };
            if best.as_ref().map(|b| score < b.0).unwrap_or(true) { best = Some((score, u.to_string())); }
        }
        best.map(|b| b.1)
    };
    let src = dom.attr(n, "src").filter(|s| !s.is_empty());
    // Ленивая загрузка через скрипты: настоящий адрес лежит в data-атрибутах
    if src.map(|s| s.starts_with("data:") && s.len() < 400).unwrap_or(true) {
        for k in ["data-src", "data-lazy-src", "data-original", "data-lazy"] { if let Some(s) = dom.attr(n, k).filter(|s| !s.is_empty()) { return Some(s.into()); } }
        for k in ["srcset", "data-srcset"] { if let Some(s) = dom.attr(n, k).filter(|s| !s.is_empty()) { return pick(s); } }
    }
    src.map(Into::into)
}

/// Есть ли внутри строка, на которую можно выровнять; у пустого блока на строке стоит нижний край
fn lined(b: &LBox) -> bool { b.replaced() || !matches!(b.disp, Display::Block | Display::InlineBlock | Display::ListItem) || if b.inl.is_empty() { b.ch.iter().any(|c| !c.st.out_of_flow() && c.st.float == Side::None && lined(c)) } else { b.base != b.ot() } }
pub fn is_cjk(c: char) -> bool { matches!(c as u32, 0x2e80..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0xff00..=0xffef | 0x20000..=0x3ffff) }

// ---------- Строки ----------

enum PK { Word(Arc<str>, Rc<Style>, Id), Space(Rc<Style>, Id), Tab, Open(Rc<Style>, Id), Close(usize), Atom(usize), Strut }
struct Piece { k: PK, x: f32, w: f32, asc: f32, desc: f32, shift: f32, va: VAlign }

struct Line<'l> { p: Vec<Piece>, x: f32, brk: Option<usize>, y: f32, lo: f32, hi: f32, first: bool, frags: &'l mut Vec<Frag>, carry: Vec<(Rc<Style>, Id)>, count: u32, base: f32, any: bool }

impl<'a> Ctx<'a> {
    fn text_metrics(&mut self, s: &Style) -> (usize, f32, f32) {
        let f = self.fonts.id(s);
        let d = self.fonts.get(f);
        let lh = s.line_height().unwrap_or(d.asc + d.desc + d.gap);
        let half = (lh - d.asc - d.desc) / 2.0;
        (f, d.asc + half, d.desc + half)
    }
    fn inline(&mut self, b: &mut LBox, iw: f32, ih: Option<f32>, bfc: &mut Bfc, ox: f32, oy: f32) -> f32 {
        let st = b.st.clone();
        let (ol, ot) = (b.ol(), b.ot());
        let mut frags = vec![];
        let inl = std::mem::take(&mut b.inl);
        let mut ch = std::mem::take(&mut b.ch);
        let (_, sa, sd) = self.text_metrics(&st);
        let strut = (sa, sd);
        let mut ln = Line { p: vec![], x: 0.0, brk: None, y: 0.0, lo: 0.0, hi: iw, first: true, frags: &mut frags, carry: vec![], count: 0, base: 0.0, any: false };
        let band = |bfc: &Bfc, ln: &mut Line| { let (l, r) = bfc.band(oy + ln.y, strut.0 + strut.1, ox, ox + iw); ln.lo = l - ox; ln.hi = r - ox; };
        band(bfc, &mut ln);
        ln.x = st.indent.or0(iw);
        let mut shifts: Vec<(f32, VAlign, f32)> = vec![(0.0, VAlign::Baseline, st.fs)];
        let mut opens: Vec<(Rc<Style>, Id)> = vec![];
        let mut space_pending = false; // последний символ был схлопываемым пробелом
        // Пока до блока не дошла очередь, он спрятан: строк может не хватить
        if st.clamp > 0 { for c in ch.iter_mut().filter(|c| !c.st.out_of_flow()) { c.hide(); } }
        let clamp = if st.clamp > 0 { st.clamp } else { u32::MAX };
        for i in &inl {
            match i {
                Inl::Text(t, s, node) => {
                    let (f, asc, desc) = self.text_metrics(s);
                    let &(shift, va, _) = shifts.last().unwrap();
                    let sp = self.fonts.get(f).space + s.ls;
                    let keep = matches!(s.ws, Ws::Pre | Ws::PreWrap);
                    let wrap = !matches!(s.ws, Ws::Pre | Ws::Nowrap);
                    let nl = keep || s.ws == Ws::PreLine;
                    let mut r: &str = t;
                    while !r.is_empty() {
                        let c = r.chars().next().unwrap();
                        if c == '\n' && nl { ln.p.push(Piece { k: PK::Strut, x: ln.x, w: 0.0, asc, desc, shift, va }); self.finish(b, &mut ln, &mut ch, usize::MAX, true, strut, bfc, oy, ol, ot, &opens); band(bfc, &mut ln); space_pending = false; r = &r[1..]; continue; }
                        if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
                            if keep {
                                let w = if c == '\t' { let tab = sp * 8.0; tab - (ln.x % tab) } else { sp };
                                let n = if c == ' ' { r.bytes().take_while(|&b| b == b' ').count() } else { 1 };
                                ln.p.push(Piece { k: if c == '\t' { PK::Tab } else { PK::Word("\u{a0}".repeat(n).into(), s.clone(), *node) }, x: ln.x, w: w * n as f32, asc, desc, shift, va });
                                ln.x += w * n as f32;
                                if wrap { ln.brk = Some(ln.p.len()); }
                                r = &r[n..];
                                continue;
                            }
                            r = r.trim_start_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\u{c}') || (c == '\n' && !nl));
                            // Схлопнутый пробел не виден, но переносить строку в этом месте можно
                            if space_pending && wrap { ln.brk = Some(ln.p.len()); }
                            if space_pending || !ln.any { continue; }
                            space_pending = true;
                            ln.p.push(Piece { k: PK::Space(s.clone(), *node), x: ln.x, w: sp, asc, desc, shift, va });
                            ln.x += sp;
                            if wrap { ln.brk = Some(ln.p.len()); }
                            continue;
                        }
                        // Слово: до пробела, после дефиса или вокруг иероглифа
                        let mut e = r.len();
                        let mut soft = false;
                        let mut prev = '\0';
                        for (k, c) in r.char_indices() {
                            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}') { e = k; break; }
                            if c == '\u{200b}' { e = k; soft = true; break; }
                            if k > 0 && ((matches!(prev, '-' | '–' | '—' | '/' | '?') && c.is_alphanumeric() && k > 1 && (prev != '-' && prev != '/' || c.is_alphabetic())) || is_cjk(c) || is_cjk(prev)) { e = k; soft = true; break; }
                            prev = c;
                        }
                        let word = &r[..e];
                        r = r[e..].trim_start_matches('\u{200b}');
                        if word.is_empty() { if wrap { ln.brk = Some(ln.p.len()); } continue; }
                        let mut rest = word;
                        loop {
                            let w = self.fonts.width(f, rest, s.ls);
                            if (wrap || ln.brk.is_some()) && ln.x + w > ln.hi - ln.lo + 0.05 {
                                if ln.brk.is_some() { let k = ln.brk.unwrap(); self.finish(b, &mut ln, &mut ch, k, false, strut, bfc, oy, ol, ot, &opens); band(bfc, &mut ln); continue; }
                                // Рядом float: опускаемся под него
                                if wrap && (ln.lo > 0.0 || ln.hi < iw) && !ln.any { if let Some(n) = bfc.next_edge(oy + ln.y) { ln.y = n - oy; band(bfc, &mut ln); continue; } }
                                if wrap && (s.break_word || s.break_all) {
                                    let room = ln.hi - ln.lo - ln.x;
                                    let mut cut = 0; let mut acc = 0.0;
                                    for (k, c) in rest.char_indices() { acc += self.fonts.width(f, c.encode_utf8(&mut [0; 4]), s.ls); if acc > room && k > 0 { break; } cut = k + c.len_utf8(); }
                                    if cut < rest.len() { let a = &rest[..cut]; let w = self.fonts.width(f, a, s.ls); ln.p.push(Piece { k: PK::Word(a.into(), s.clone(), *node), x: ln.x, w, asc, desc, shift, va }); ln.x += w; ln.any = true; self.finish(b, &mut ln, &mut ch, usize::MAX, false, strut, bfc, oy, ol, ot, &opens); band(bfc, &mut ln); rest = &rest[cut..]; continue; }
                                }
                            }
                            ln.p.push(Piece { k: PK::Word(rest.into(), s.clone(), *node), x: ln.x, w, asc, desc, shift, va });
                            ln.x += w;
                            break;
                        }
                        ln.any = true;
                        space_pending = false;
                        if soft && wrap { ln.brk = Some(ln.p.len()); }
                    }
                }
                Inl::Open(s, n) => {
                    let (_, asc, desc) = self.text_metrics(s);
                    let &(ps, pva, pfs) = shifts.last().unwrap();
                    let f = self.fonts.id(&st);
                    let xh = self.fonts.get(f).xh;
                    let (sh, va) = match s.valign { VAlign::Sub => (ps + pfs * 0.2, pva), VAlign::Super => (ps - pfs * 0.35, pva), VAlign::Px(p) => (ps - p, pva), VAlign::Middle => (ps - xh / 2.0 + (asc - desc) / 2.0, pva), VAlign::Top | VAlign::Bottom => (ps, s.valign), _ => (ps, pva) };
                    shifts.push((sh, va, s.fs));
                    opens.push((s.clone(), *n));
                    let g = s.m[3].or0(iw) + s.p[3].or0(iw) + s.border(3);
                    ln.p.push(Piece { k: PK::Open(s.clone(), *n), x: ln.x, w: g, asc: 0.0, desc: 0.0, shift: sh, va });
                    ln.x += g;
                }
                Inl::Close => {
                    let (s, _) = match opens.pop() { Some(o) => o, None => continue };
                    let g = s.m[1].or0(iw) + s.p[1].or0(iw) + s.border(1);
                    let (sh, va, _) = shifts.pop().unwrap();
                    ln.p.push(Piece { k: PK::Close(opens.len()), x: ln.x, w: g, asc: 0.0, desc: 0.0, shift: sh, va });
                    ln.x += g;
                }
                Inl::Wbr => ln.brk = Some(ln.p.len()),
                Inl::Br(s) => {
                    let (_, asc, desc) = self.text_metrics(s);
                    ln.p.push(Piece { k: PK::Strut, x: ln.x, w: 0.0, asc, desc, shift: 0.0, va: VAlign::Baseline });
                    self.finish(b, &mut ln, &mut ch, usize::MAX, true, strut, bfc, oy, ol, ot, &opens);
                    if s.clear != Side::None { ln.y = ln.y.max(bfc.clear(s.clear) - oy); }
                    band(bfc, &mut ln);
                    space_pending = false;
                }
                Inl::Box(k) => {
                    if ch[*k].st.out_of_flow() { ch[*k].x = ol + ln.lo + ln.x; ch[*k].y = ot + ln.y; if !matches!(ch[*k].st.display, Display::Inline | Display::InlineBlock | Display::InlineFlex) && ln.any { ch[*k].x = ol; ch[*k].y = ot + ln.y + strut.0 + strut.1; } continue; }
                    self.layout(&mut ch[*k], iw, ih, None, None, None);
                    let c = &mut ch[*k];
                    let (ow, oh) = (c.w + c.m[1] + c.m[3], c.h + c.m[0] + c.m[2]);
                    if c.st.float != Side::None {
                        let left = c.st.float == Side::Left;
                        let fits = ln.x + ow <= ln.hi - ln.lo || !ln.any;
                        let mut y = oy + ln.y + if fits { 0.0 } else { let (a, d) = ln.p.iter().filter(|p| !matches!(p.k, PK::Open(..) | PK::Close(_))).fold(strut, |s, p| (s.0.max(p.asc - p.shift), s.1.max(p.desc + p.shift))); a + d };
                        if c.st.clear != Side::None { y = y.max(bfc.clear(c.st.clear)); }
                        let (x, y) = bfc.place(left, ow, oh, y, ox, ox + iw);
                        c.x = x - ox + ol + c.m[3]; c.y = y - oy + ot + c.m[0];
                        band(bfc, &mut ln);
                        continue;
                    }
                    let nowrap = st.ws == Ws::Nowrap;
                    if !nowrap && ln.any { ln.brk = Some(ln.p.len()); }
                    while ln.x + ow > ln.hi - ln.lo + 0.05 {
                        if let (Some(k), true) = (ln.brk, ln.any) { self.finish(b, &mut ln, &mut ch, k, false, strut, bfc, oy, ol, ot, &opens); band(bfc, &mut ln); }
                        else if (ln.lo > 0.0 || ln.hi < iw) && !ln.any { match bfc.next_edge(oy + ln.y) { Some(n) => { ln.y = n - oy; band(bfc, &mut ln); } None => break } }
                        else { break; }
                    }
                    let c = &ch[*k];
                    let (sh, va) = match c.st.valign { VAlign::Baseline => { let s = shifts.last().unwrap(); (s.0, s.1) } v => (shifts.last().unwrap().0, v) };
                    let base = if c.replaced() && !matches!(c.kind, Kind::Ctl(_)) || c.st.clips() || !lined(c) { c.h + c.m[2] } else { c.base };
                    let f = self.fonts.id(&st);
                    let xh = self.fonts.get(f).xh;
                    let (mut asc, mut desc, mut shift) = (c.m[0] + base, oh - c.m[0] - base, sh);
                    match va { VAlign::Middle => { asc = oh / 2.0 + xh / 2.0; desc = oh / 2.0 - xh / 2.0; } VAlign::Px(p) => shift -= p, VAlign::Sub => shift += st.fs * 0.2, VAlign::Super => shift -= st.fs * 0.35, VAlign::TextTop => { asc = strut.0; desc = oh - strut.0; } VAlign::TextBottom => { desc = strut.1; asc = oh - strut.1; } _ => {} }
                    ln.p.push(Piece { k: PK::Atom(*k), x: ln.x, w: ow, asc, desc, shift, va });
                    ln.x += ow;
                    ln.any = true;
                    space_pending = false;
                    if !nowrap { ln.brk = Some(ln.p.len()); }
                }
            }
            if ln.count >= clamp { break; }
        }
        if ln.any || ln.p.iter().any(|p| match p.k { PK::Word(..) | PK::Atom(_) => true, PK::Open(..) | PK::Close(_) => p.w > 0.0, _ => false }) { self.finish(b, &mut ln, &mut ch, usize::MAX, true, strut, bfc, oy, ol, ot, &opens); }
        let h = ln.y;
        b.base = if ln.count > 0 { ln.base } else { ot };
        b.frags = frags;
        for c in &mut ch { if !c.st.out_of_flow() { self.relative(c, iw, None); } }
        b.inl = inl;
        b.ch = ch;
        h
    }

    #[allow(clippy::too_many_arguments)]
    fn finish(&mut self, b: &LBox, ln: &mut Line, ch: &mut [LBox], cut: usize, hard: bool, strut: (f32, f32), _bfc: &Bfc, _oy: f32, ol: f32, ot: f32, _opens: &[(Rc<Style>, Id)]) {
        let st = &b.st;
        let rest: Vec<Piece> = if cut < ln.p.len() { ln.p.split_off(cut) } else { vec![] };
        let mut ps = std::mem::take(&mut ln.p);
        let clamped = st.clamp > 0 && ln.count >= st.clamp;
        // Хвостовые пробелы не занимают места
        let mut i = ps.len();
        while i > 0 { match ps[i - 1].k { PK::Space(..) => { let w = ps[i - 1].w; for p in &mut ps[i..] { p.x -= w; } ps.remove(i - 1); i -= 1; } PK::Open(..) | PK::Close(_) => i -= 1, _ => break } }
        let mut width = ps.last().map(|p| p.x + p.w).unwrap_or(0.0);
        let room = ln.hi - ln.lo;
        let last_clamped = st.clamp > 0 && ln.count + 1 == st.clamp && !rest.is_empty();
        if (st.ellipsis && st.clips() && width > room + 0.5) || last_clamped {
            // Обрезаем справа и ставим многоточие
            let f = self.fonts.id(st);
            let ew = self.fonts.width(f, "…", 0.0);
            while let Some(p) = ps.last() { if p.x + ew <= room || ps.len() == 1 { break; } ps.pop(); }
            if let Some(p) = ps.last_mut() { if let PK::Word(t, s, _) = &mut p.k {
                let f = self.fonts.id(s);
                let mut keep = t.len();
                while keep > 0 && p.x + self.fonts.width(f, &t[..keep], s.ls) + ew > room { keep -= 1; while !t.is_char_boundary(keep) { keep -= 1; } }
                *t = format!("{}…", &t[..keep]).into();
                p.w = self.fonts.width(f, t, s.ls);
                width = p.x + p.w;
            } }
        }
        let (mut a, mut d) = strut;
        for p in &ps { if p.asc + p.desc > 0.0 && !matches!(p.va, VAlign::Top | VAlign::Bottom) { a = a.max(p.asc - p.shift); d = d.max(p.desc + p.shift); } }
        // В строке только из картинок не добавляем «воздух» под базовой линией в режиме quirks
        if self.dom.quirks && ps.iter().any(|p| matches!(p.k, PK::Atom(_))) && !ps.iter().any(|p| matches!(p.k, PK::Word(..) | PK::Strut)) { a = 0.0; d = 0.0; for p in &ps { if let PK::Atom(_) = p.k { a = a.max(p.asc - p.shift); d = d.max(p.desc + p.shift); } } }
        for p in &ps { if matches!(p.va, VAlign::Top | VAlign::Bottom) { let h = p.asc + p.desc; if h > a + d { if p.va == VAlign::Top { d = h - a } else { a = h - d } } } }
        let free = room - width;
        let mut extra = 0.0;
        let off = ln.lo + match st.align { TextAlign::Right => free, TextAlign::Center => (free / 2.0).max(if free < 0.0 { 0.0 } else { free / 2.0 }), TextAlign::Justify if !hard && free > 0.0 => { let n = ps.iter().filter(|p| matches!(p.k, PK::Space(..))).count(); if n > 0 && free < room * 0.4 { extra = free / n as f32; } 0.0 } _ => 0.0 };
        let base = ot + ln.y + a;
        if !clamped {
            // Открытые строчные элементы: (стиль, узел, x начала, первый ли фрагмент)
            let mut open: Vec<(Rc<Style>, Id, f32, bool, f32, usize)> = ln.carry.iter().map(|(s, n)| (s.clone(), *n, ol + off, false, 0.0, 0)).collect();
            let mut bgs: Vec<Frag> = vec![];
            let mut out: Vec<Frag> = vec![];
            let mut dx = 0.0;
            let mut buf = String::new();
            let mut run: Option<(f32, f32, f32, f32, Rc<Style>, Id)> = None;
            let mut spaces: Option<(f32, usize)> = None;
            fn flush(run: &mut Option<(f32, f32, f32, f32, Rc<Style>, Id)>, buf: &mut String, out: &mut Vec<Frag>) { if let Some((x, y, w, h, st, node)) = run.take() { out.push(Frag::Text { x, y, w, h, text: buf.as_str().into(), st, node }); } buf.clear(); }
            for p in &ps {
                let x = ol + off + p.x + dx;
                match &p.k {
                    PK::Word(t, s, n) => {
                        let f = self.fonts.id(s);
                        let (fa, fd) = { let d = self.fonts.get(f); (d.asc, d.desc) };
                        let y = match p.va { VAlign::Top => ot + ln.y + p.asc - fa, VAlign::Bottom => ot + ln.y + a + d - p.desc - fa, _ => base + p.shift - fa };
                        let same = matches!(&run, Some((_, ry, _, _, rs, rn)) if Rc::ptr_eq(rs, s) && rn == n && *ry == y);
                        if !same { flush(&mut run, &mut buf, &mut out); run = Some((x, y, 0.0, fa + fd, s.clone(), *n)); }
                        else if let Some((_, k)) = spaces { for _ in 0..k { buf.push(' '); } }
                        spaces = None;
                        buf.push_str(t);
                        if let Some(r) = &mut run { r.2 = x + p.w - r.0; }
                    }
                    PK::Space(s, _) => {
                        if extra > 0.0 { flush(&mut run, &mut buf, &mut out); dx += extra; }
                        else if s.deco != 0 && run.is_none() { }
                        else { spaces = Some((x, 1)); }
                    }
                    PK::Tab | PK::Strut => { flush(&mut run, &mut buf, &mut out); spaces = None; }
                    PK::Atom(k) => {
                        flush(&mut run, &mut buf, &mut out); spaces = None;
                        let c = &mut ch[*k];
                        c.x = x + c.m[3];
                        c.y = match p.va { VAlign::Top => ot + ln.y, VAlign::Bottom => ot + ln.y + a + d - p.asc - p.desc, _ => base + p.shift - p.asc } + c.m[0];
                    }
                    PK::Open(s, n) => { flush(&mut run, &mut buf, &mut out); spaces = None; open.push((s.clone(), *n, x + s.m[3].or0(0.0), true, p.shift, 0)); }
                    PK::Close(_) => {
                        // Пробел перед закрытием уже учтён в x
                        flush(&mut run, &mut buf, &mut out); spaces = None;
                        if let Some(o) = open.pop() { let e = x + p.w - o.0.m[1].or0(0.0); self.inline_bg(&mut bgs, &o, e, base, true); }
                    }
                }
            }
            flush(&mut run, &mut buf, &mut out);
            ln.carry = open.iter().map(|o| (o.0.clone(), o.1)).collect();
            // Элементы, продолжающиеся на следующей строке
            for o in open.iter().rev() { self.inline_bg(&mut bgs, o, ol + off + width + dx, base, false); }
            bgs.reverse();
            ln.frags.extend(bgs);
            ln.frags.extend(out);
            ln.base = base;
            ln.y += a + d;
        } else { for p in &ps { if let PK::Atom(k) = p.k { ch[k].hide(); } } }
        ln.count += 1;
        ln.first = false;
        ln.brk = None;
        ln.x = 0.0;
        ln.any = false;
        // Перенос остатка на новую строку
        let x0 = rest.first().map(|p| p.x).unwrap_or(0.0);
        for mut p in rest { p.x -= x0; ln.x = p.x + p.w; if matches!(p.k, PK::Word(..) | PK::Atom(_)) { ln.any = true; } ln.p.push(p); }
    }
    fn inline_bg(&mut self, out: &mut Vec<Frag>, o: &(Rc<Style>, Id, f32, bool, f32, usize), end: f32, base: f32, last: bool) {
        let s = &o.0;
        if s.bg == CLEAR && s.bgi.is_empty() && (0..4).all(|i| s.border(i) == 0.0) && s.mask.is_none() && !s.positioned() { return; }
        let f = self.fonts.id(s);
        let d = self.fonts.get(f);
        let (t, bt) = (s.p[0].or0(0.0) + s.border(0), s.p[2].or0(0.0) + s.border(2));
        if end < o.2 || end == o.2 && !s.positioned() { return; }
        out.push(Frag::Bg { x: o.2, y: base + o.4 - d.asc - t, w: end - o.2, h: d.asc + d.desc + t + bt, st: s.clone(), node: o.1, first: o.3, last });
    }

    // ---------- Flex ----------

    fn flex(&mut self, b: &mut LBox, iw: f32, ih: Option<f32>, minh: f32, maxh: f32) -> f32 {
        let st = b.st.clone();
        let (ol, ot) = (b.ol(), b.ot());
        let col = st.fdir_col;
        let (mgap, cgap) = { let (r, c) = (st.gap.0.px(ih).unwrap_or(0.0), st.gap.1.or0(iw)); if col { (r, c) } else { (c, r) } };
        let mut idx: Vec<usize> = (0..b.ch.len()).filter(|&i| !b.ch[i].st.out_of_flow()).collect();
        idx.sort_by_key(|&i| b.ch[i].st.order);
        struct It { i: usize, base: f32, main: f32, min: f32, max: f32, mm: f32, cross: f32, frozen: bool }
        let mut its: Vec<It> = vec![];
        let align = |c: &LBox| { let a = if c.st.aself == Al::Auto { st.ai } else { c.st.aself }; if a == Al::Normal { Al::Stretch } else { a } };
        for &i in &idx {
            let c = &mut b.ch[i];
            self.edges(c, iw);
            let cs = c.st.clone();
            let (he, ve) = (c.hedge(), c.vedge());
            let mm = if col { c.m[0] + c.m[2] } else { c.m[1] + c.m[3] };
            let cv = |s: &Self, c: &LBox, v: f32| if col { s.to_border_h(c, v) } else { s.to_border(c, v) };
            let avail = if col { ih } else { Some(iw) };
            let prop = if col { &cs.h } else { &cs.w };
            let basis = match &cs.basis { L::Auto => prop.clone(), l => l.clone() };
            let cross_w = |s: &mut Self, c: &mut LBox| -> f32 {
                // Ширина элемента в колонке
                let stretch = align(c) == Al::Stretch && !c.st.m[1].is_auto() && !c.st.m[3].is_auto();
                let av = (iw - c.m[1] - c.m[3]).max(0.0);
                let w = match c.st.w.px(Some(iw)) { Some(w) => s.to_border(c, w), None => if stretch && !c.replaced() { av } else { let (a, z) = s.intrinsic(c); s.edges(c, iw); if c.replaced() { z.min(av) } else { z.min(av).max(a) } } };
                let mut w = w;
                if let Some(m) = c.st.maxw.px(Some(iw)) { w = w.min(s.to_border(c, m)); }
                if let Some(m) = c.st.minw.px(Some(iw)) { w = w.max(s.to_border(c, m)); }
                w
            };
            // Ширина из высоты: у элемента с пропорциями и у картинки высота может быть известна от строки
            let tied = if col || !matches!(basis, L::Auto) { None } else { let up = align(c) == Al::Stretch && !st.fwrap; self.tied(c, ih, up) };
            let base = match basis.px(avail).map(|v| cv(self, c, v)).or(tied) {
                Some(v) => v,
                None => if col { let w = cross_w(self, c); let r = c.replaced(); self.layout(c, iw, ih, if r && c.st.w.is_auto() { None } else { Some(w) }, None, None); if c.st.h.px(ih).is_some() && matches!(cs.basis, L::Pct(_)) { c.natural_h } else { c.h } } else { let (a, z) = self.intrinsic(c); self.edges(c, iw); if matches!(basis, L::MinC) { a } else { z } },
            };
            let mn = if col { &cs.minh } else { &cs.minw };
            let min = match mn.px(avail) {
                Some(v) => cv(self, c, v),
                None => if cs.clips() { if col { ve } else { he } } else if col {
                    if basis.px(avail).is_some() { let w = cross_w(self, c); self.layout(c, iw, ih, Some(w), None, None); let nh = c.natural_h; match cs.h.px(ih) { Some(h) => nh.min(self.to_border_h(c, h)), None => nh } } else if c.replaced() { ve } else { base }
                } else { let m = if !c.replaced() && cs.w.px(None).is_some() && !matches!(c.disp, Display::Table | Display::InlineTable) { self.edges(c, 0.0); self.intrinsic_content(c).0 + c.hedge() } else { self.intrinsic(c).0 }; self.edges(c, iw); match cs.w.px(avail) { Some(w) => m.min(self.to_border(c, w)), None => tied.map_or(m, |t| m.min(t)) } },
            };
            let max = (if col { &cs.maxh } else { &cs.maxw }).px(avail).map(|v| cv(self, c, v)).unwrap_or(f32::INFINITY);
            let main = base.min(max).max(min);
            its.push(It { i, base, main, min, max, mm, cross: 0.0, frozen: false });
        }
        // Разбиение на строки
        let limit = if col { ih } else { Some(iw) };
        let mut lines: Vec<std::ops::Range<usize>> = vec![];
        if st.fwrap && limit.is_some() {
            let lim = limit.unwrap(); let mut s = 0; let mut acc = 0.0;
            for k in 0..its.len() { let w = its[k].main + its[k].mm; if k > s && acc + mgap + w > lim + 0.05 { lines.push(s..k); s = k; acc = w; } else { acc += w + if k > s { mgap } else { 0.0 }; } }
            if s < its.len() { lines.push(s..its.len()); }
        } else if !its.is_empty() { lines.push(0..its.len()); }
        let mut lc: Vec<f32> = vec![];
        let mut mains: Vec<f32> = vec![];
        for r in &lines {
            let v = &mut its[r.clone()];
            let gaps = mgap * (v.len() - 1) as f32;
            let sum: f32 = v.iter().map(|i| i.main + i.mm).sum::<f32>() + gaps;
            let target = match limit { Some(l) => l, None => if col { sum.max(minh).min(maxh) } else { sum } };
            // Распределение свободного места
            let hyp: f32 = sum;
            let grow = hyp < target;
            for i in v.iter_mut() { let k = if grow { b.ch[i.i].st.grow } else { b.ch[i.i].st.shrink }; i.frozen = k == 0.0 || (grow && i.base > i.main) || (!grow && i.base < i.main); if !i.frozen { i.main = i.base; } }
            for _ in 0..v.len() + 1 {
                if v.iter().all(|i| i.frozen) { break; }
                let used: f32 = v.iter().map(|i| if i.frozen { i.main } else { i.base } + i.mm).sum::<f32>() + gaps;
                let mut free = target - used;
                let tot: f32 = v.iter().filter(|i| !i.frozen).map(|i| if grow { b.ch[i.i].st.grow } else { b.ch[i.i].st.shrink * i.base }).sum();
                if grow && tot < 1.0 { free *= tot; }
                let mut viol = 0.0;
                let mut cl: Vec<(usize, f32)> = vec![];
                for (k, i) in v.iter_mut().enumerate().filter(|(_, i)| !i.frozen) {
                    let f = if grow { b.ch[i.i].st.grow } else { b.ch[i.i].st.shrink * i.base };
                    let t = if tot > 0.0 { i.base + free * f / tot } else { i.base };
                    let c = t.min(i.max).max(i.min).max(0.0);
                    viol += c - t; cl.push((k, c - t)); i.main = c;
                }
                for (k, d) in cl { if viol == 0.0 || (viol > 0.0 && d > 0.0) || (viol < 0.0 && d < 0.0) { v[k].frozen = true; } }
            }
            mains.push(target);
            // Поперечный размер
            let mut cr = 0.0f32;
            let mut base_a = 0.0f32; let mut base_d = 0.0f32;
            for i in v.iter_mut() {
                let c = &mut b.ch[i.i];
                if col {
                    let stretch = align(c) == Al::Stretch && !c.st.m[1].is_auto() && !c.st.m[3].is_auto();
                    let w = match c.st.w.px(Some(iw)) { Some(w) => self.to_border(c, w), None => { let av = (iw - c.m[1] - c.m[3]).max(0.0); if stretch && !c.replaced() { av } else { let (a, z) = self.intrinsic(c); self.edges(c, iw); if c.replaced() { z.min(av) } else { z.min(av).max(a) } } } };
                    let mut w = w; if let Some(m) = c.st.maxw.px(Some(iw)) { w = w.min(self.to_border(c, m)); } if let Some(m) = c.st.minw.px(Some(iw)) { w = w.max(self.to_border(c, m)); }
                    let fh = if (i.main - c.h).abs() < 0.01 && c.st.h.px(ih).is_none() && c.key.is_some() { None } else { Some(i.main) };
                    if fh.is_some() || c.w != w { self.layout(c, iw, ih, Some(w), Some(i.main), None); }
                    i.cross = c.w + c.m[1] + c.m[3];
                } else {
                    self.layout(c, iw, ih, Some(i.main), None, None);
                    i.cross = c.h + c.m[0] + c.m[2];
                    if align(c) == Al::Baseline { base_a = base_a.max(c.m[0] + c.base); base_d = base_d.max(c.h - c.base + c.m[2]); }
                }
                cr = cr.max(i.cross);
            }
            lc.push(cr.max(base_a + base_d));
        }
        let cross_def = if col { Some(iw) } else { ih };
        if lines.len() == 1 && !st.fwrap { if let Some(c) = cross_def { lc[0] = c; } else if !col { lc[0] = lc[0].max(minh).min(maxh); } }
        let used: f32 = lc.iter().sum::<f32>() + cgap * (lc.len().max(1) - 1) as f32;
        let (mut cy, mut cstep) = (0.0, 0.0);
        if let Some(c) = cross_def.or(if minh > used && !col { Some(minh) } else { None }) {
            let free = c - used; let n = lc.len() as f32;
            if st.fwrap && free > 0.0 && n > 0.0 { match st.ac { Al::Normal | Al::Stretch => for l in &mut lc { *l += free / n }, a => { let (s, g) = spread(a, free, lc.len()); cy = s; cstep = g; } } }
        }
        let mut total_main = 0.0f32;
        for (li, r) in lines.iter().enumerate() {
            let n = r.len();
            let used: f32 = its[r.clone()].iter().map(|i| i.main + i.mm).sum::<f32>() + mgap * (n - 1) as f32;
            let free = mains[li] - used;
            total_main = total_main.max(mains[li].max(used));
            let autos: usize = its[r.clone()].iter().map(|i| { let m = &b.ch[i.i].st.m; if col { m[0].is_auto() as usize + m[2].is_auto() as usize } else { m[1].is_auto() as usize + m[3].is_auto() as usize } }).sum();
            let auto = if autos > 0 && free > 0.0 { free / autos as f32 } else { 0.0 };
            let (mut pos, step) = if auto > 0.0 { (0.0, 0.0) } else { let jc = match st.jc { Al::Right => Al::End, Al::Left | Al::Normal | Al::Stretch => Al::Start, a => a }; let jc = if st.frev { match jc { Al::Start => Al::End, Al::End => Al::Start, a => a } } else { jc }; if free < 0.0 && matches!(jc, Al::Between | Al::Around | Al::Evenly) { (0.0, 0.0) } else { spread(jc, free, n) } };
            let order: Vec<usize> = if st.frev { r.clone().rev().collect() } else { r.clone().collect() };
            let ba = its[r.clone()].iter().filter(|i| !col && align(&b.ch[i.i]) == Al::Baseline).map(|i| b.ch[i.i].m[0] + b.ch[i.i].base).fold(0.0, f32::max);
            for k in order {
                let it = &its[k];
                let c = &mut b.ch[it.i];
                let (a0, a1) = if col { (c.st.m[0].is_auto(), c.st.m[2].is_auto()) } else { (c.st.m[3].is_auto(), c.st.m[1].is_auto()) };
                if a0 { pos += auto; }
                let al = align(c);
                let (x0, x1) = if col { (c.st.m[3].is_auto(), c.st.m[1].is_auto()) } else { (c.st.m[0].is_auto(), c.st.m[2].is_auto()) };
                if !col && al == Al::Stretch && c.st.h.is_auto() && !x0 && !x1 && !(c.replaced() && !matches!(c.kind, Kind::Ctl(_))) {
                    let mut h = (lc[li] - c.m[0] - c.m[2]).max(0.0);
                    if let Some(m) = c.st.maxh.px(ih) { h = h.min(self.to_border_h(c, m)); }
                    if let Some(m) = c.st.minh.px(ih) { h = h.max(self.to_border_h(c, m)); }
                    if (h - c.h).abs() > 0.01 { self.layout(c, iw, ih, Some(it.main), Some(h), None); }
                }
                let cs = if col { c.w + c.m[1] + c.m[3] } else { c.h + c.m[0] + c.m[2] };
                let fr = lc[li] - cs;
                let co = match (x0, x1) { (true, true) => fr / 2.0, (true, false) => fr, (false, true) => 0.0, _ => match al { Al::Center => fr / 2.0, Al::End => fr, Al::Baseline if !col => ba - c.m[0] - c.base, _ => 0.0 } };
                if col { c.x = ol + cy + co + c.m[3]; c.y = ot + pos + c.m[0]; } else { c.x = ol + pos + c.m[3]; c.y = ot + cy + co + c.m[0]; }
                pos += it.main + it.mm + mgap + step;
                if a1 { pos += auto; }
            }
            cy += lc[li] + cgap + cstep;
        }
        // Статическая позиция absolute-потомков
        let cross_total = lc.iter().sum::<f32>() + cgap * (lc.len().max(1) - 1) as f32;
        let h = if col { total_main } else { cross_total };
        for c in b.ch.iter_mut() {
            if c.st.out_of_flow() { if !col && matches!(st.ai, Al::Center) && c.st.inset[0].is_auto() && c.st.inset[2].is_auto() { self.layout(c, iw, ih, None, None, None); c.y = ot + (ih.unwrap_or(h) - c.h) / 2.0; } }
            else { self.relative(c, iw, ih); }
        }
        b.base = its.first().map(|i| b.ch[i.i].y + b.ch[i.i].base).unwrap_or(ot + h);
        h
    }

    // ---------- Grid ----------

    fn grid(&mut self, b: &mut LBox, iw: f32, ih: Option<f32>) -> f32 {
        let st = b.st.clone();
        let (ol, ot) = (b.ol(), b.ot());
        let (rg, cg) = (st.gap.0.px(ih).unwrap_or(0.0), st.gap.1.or0(iw));
        let expand = |t: &Template, size: Option<f32>, gap: f32| -> Vec<Track> {
            let mut v = t.tracks.clone();
            if let Some((at, rep, _)) = &t.auto_rep {
                let w = |t: &Track| -> f32 { match t { Track::Len(l) => l.px(size).unwrap_or(0.0), Track::MinMax(a, b) => match (&**a, &**b) { (Track::Len(l), _) => l.px(size).unwrap_or(0.0), (_, Track::Len(l)) => l.px(size).unwrap_or(0.0), _ => 0.0 }, _ => 0.0 } };
                let one: f32 = rep.iter().map(w).sum::<f32>() + gap * rep.len() as f32;
                let fixed: f32 = v.iter().map(w).sum::<f32>() + gap * v.len() as f32;
                let n = match size { Some(s) if one > gap => (((s + gap - fixed) / one).floor() as usize).clamp(1, 500), _ => 1 };
                let mut ins = vec![]; for _ in 0..n { ins.extend(rep.iter().cloned()); }
                v.splice(*at..*at, ins);
            }
            v
        };
        let mut cols = expand(&st.cols, Some(iw), cg);
        let mut rows = expand(&st.rows, ih, rg);
        let mut area: HashMap<Rc<str>, (usize, usize, usize, usize)> = HashMap::new();
        for (r, row) in st.areas.iter().enumerate() { for (c, n) in row.iter().enumerate() { if &**n == "." || n.starts_with("..") { continue; } let e = area.entry(n.clone()).or_insert((r, r + 1, c, c + 1)); e.0 = e.0.min(r); e.1 = e.1.max(r + 1); e.2 = e.2.min(c); e.3 = e.3.max(c + 1); } }
        let acol = st.acols.clone(); let arow = st.arows.clone();
        let auto_t = |v: &Vec<Track>, i: usize| if v.is_empty() { Track::Auto } else { v[i % v.len()].clone() };
        let ac = st.areas.first().map(|r| r.len()).unwrap_or(0);
        while cols.len() < ac.max(if st.gflow_col { 0 } else { 1 }) { let k = cols.len(); cols.push(auto_t(&acol, k)); }
        while rows.len() < st.areas.len() { let k = rows.len(); rows.push(auto_t(&arow, k)); }
        let (ec, er) = (cols.len(), rows.len());
        // Разрешение линий: (начало, протяжённость)
        let line = |g: &(GLine, GLine), n: usize, is_row: bool, names: &[(Rc<str>, usize)]| -> (Option<usize>, usize) {
            let res = |l: &GLine, end: bool| -> Option<i32> { match l {
                GLine::Line(k) => Some(if *k > 0 { k - 1 } else { (n as i32 + 1 + k).max(0) }),
                GLine::Name(s) => { if let Some(a) = area.get(s) { return Some(if is_row { if end { a.1 } else { a.0 } } else if end { a.3 } else { a.2 } as i32); } let suf = format!("{}-{}", s, if end { "end" } else { "start" }); names.iter().find(|x| x.0 == *s || *x.0 == *suf).or_else(|| s.strip_suffix("-start").or(s.strip_suffix("-end")).and_then(|b| names.iter().find(|x| &*x.0 == b))).map(|x| x.1 as i32) }
                _ => None } };
            let sp = |l: &GLine| if let GLine::Span(k) = l { Some(*k as usize) } else { None };
            match (res(&g.0, false), res(&g.1, true)) {
                (Some(a), Some(b)) => { let (a, b) = (a.min(b), a.max(b)); (Some(a as usize), (b - a).max(1) as usize) }
                (Some(a), None) => (Some(a as usize), sp(&g.1).unwrap_or(1)),
                (None, Some(b)) => { let s = sp(&g.0).unwrap_or(1); (Some((b as usize).saturating_sub(s)), s) }
                _ => (None, sp(&g.0).or(sp(&g.1)).unwrap_or(1)),
            }
        };
        let mut idx: Vec<usize> = (0..b.ch.len()).filter(|&i| !b.ch[i].st.out_of_flow()).collect();
        idx.sort_by_key(|&i| b.ch[i].st.order);
        let mut occ: std::collections::HashSet<(usize, usize)> = Default::default();
        let mut pl: Vec<(usize, usize, usize, usize, usize)> = vec![]; // i, r, c, rs, cs
        let spec: Vec<_> = idx.iter().map(|&i| (i, line(&b.ch[i].st.gr, er, true, &st.rows.names), line(&b.ch[i].st.gc, ec, false, &st.cols.names))).collect();
        let fill = |occ: &mut std::collections::HashSet<(usize, usize)>, r: usize, c: usize, rs: usize, cs: usize| for y in r..r + rs { for x in c..c + cs { occ.insert((y, x)); } };
        for (i, r, c) in &spec { if let ((Some(r), rs), (Some(c), cs)) = (r, c) { fill(&mut occ, *r, *c, *rs, *cs); pl.push((*i, *r, *c, *rs, *cs)); } }
        let nc = cols.len().max(spec.iter().map(|s| s.2 .0.unwrap_or(0) + s.2 .1).max().unwrap_or(1)).max(1);
        let nr = rows.len().max(1);
        let (mut cr, mut cc) = (0usize, 0usize);
        for (i, r, c) in &spec {
            let (rs, cs) = (r.1, c.1);
            if r.0.is_some() && c.0.is_some() { continue; }
            let free = |occ: &std::collections::HashSet<(usize, usize)>, y: usize, x: usize| (y..y + rs).all(|y| (x..x + cs).all(|x| !occ.contains(&(y, x))));
            if st.dense { cr = 0; cc = 0; }
            let (y, x) = if st.gflow_col {
                match (r.0, c.0) { (Some(r), None) => { let mut x = 0; while !free(&occ, r, x) { x += 1; } (r, x) } (None, Some(c)) => { let mut y = 0; while !free(&occ, y, c) { y += 1; } (y, c) }
                    _ => { loop { if cr + rs <= nr.max(rs) && free(&occ, cr, cc) { break; } cr += 1; if cr + rs > nr { cr = 0; cc += 1; } } (cr, cc) } }
            } else {
                match (r.0, c.0) { (Some(r), None) => { let mut x = 0; while !free(&occ, r, x) { x += 1; } (r, x) } (None, Some(c)) => { if c < cc { cr += 1; } while !free(&occ, cr, c) { cr += 1; } cc = c; (cr, c) }
                    _ => { loop { if cc + cs <= nc.max(cs) && free(&occ, cr, cc) { break; } cc += 1; if cc + cs > nc { cc = 0; cr += 1; } } (cr, cc) } }
            };
            fill(&mut occ, y, x, rs, cs);
            pl.push((*i, y, x, rs, cs));
            if !st.gflow_col { cc = x + cs; }
        }
        let nc = pl.iter().map(|p| p.2 + p.4).max().unwrap_or(0).max(cols.len());
        let nr = pl.iter().map(|p| p.1 + p.3).max().unwrap_or(0).max(rows.len());
        while cols.len() < nc { let k = cols.len() - ec.min(cols.len()); cols.push(auto_t(&acol, k)); }
        while rows.len() < nr { let k = rows.len() - er.min(rows.len()); rows.push(auto_t(&arow, k)); }
        // auto-fit: пустые дорожки схлопываются
        if let Some((at, rep, true)) = &st.cols.auto_rep { let used = pl.iter().map(|p| p.2 + p.4).max().unwrap_or(0); let _ = (at, rep); if used < cols.len() && used > 0 && st.cols.tracks.is_empty() { cols.truncate(used); } }
        let mut cm = vec![(0.0f32, 0.0f32); cols.len()];
        let mut spans = vec![];
        for p in &pl { let (a, z) = self.outer_mm(&mut b.ch[p.0]); if p.4 == 1 { if let Some(m) = cm.get_mut(p.2) { m.0 = m.0.max(a); m.1 = m.1.max(z); } } else { spans.push((p.2, p.4, a, z)); } }
        let cw = tracks(&cols, &mut cm, &spans, Some(iw), cg, matches!(st.jc, Al::Normal | Al::Stretch));
        let pos = |w: &[f32], g: f32| { let mut v = vec![0.0]; for x in w { v.push(v.last().unwrap() + x + g); } v };
        let size = |w: &[f32], s: usize, n: usize, g: f32| w[s.min(w.len())..(s + n).min(w.len())].iter().sum::<f32>() + g * (n - 1) as f32;
        let mut rm = vec![(0.0f32, 0.0f32); rows.len()];
        let mut rsp = vec![];
        let ji = |c: &LBox| { let a = if c.st.jself == Al::Auto { st.ji } else { c.st.jself }; if matches!(a, Al::Normal | Al::Auto) { Al::Stretch } else { a } };
        for p in &pl {
            let w = size(&cw, p.2, p.4, cg);
            let c = &mut b.ch[p.0];
            self.edges(c, w);
            let stretch = c.st.w.is_auto() && ji(c) == Al::Stretch && !c.replaced() && !c.st.m[1].is_auto() && !c.st.m[3].is_auto();
            let fw = if stretch { let mut x = (w - c.m[1] - c.m[3]).max(0.0); if let Some(m) = c.st.maxw.px(Some(w)) { x = x.min(self.to_border(c, m)); } if let Some(m) = c.st.minw.px(Some(w)) { x = x.max(self.to_border(c, m)); } Some(x) } else if c.st.w.is_auto() && !c.replaced() { let (a, z) = self.intrinsic(c); self.edges(c, w); let mut x = z.min((w - c.m[1] - c.m[3]).max(0.0)).max(a); if let Some(m) = c.st.maxw.px(Some(w)) { x = x.min(self.to_border(c, m)); } Some(x) } else { None };
            self.layout(c, w, None, fw, None, None);
            let h = c.h + c.m[0] + c.m[2];
            if p.3 == 1 { rm[p.1].0 = rm[p.1].0.max(h); rm[p.1].1 = rm[p.1].1.max(h); } else { rsp.push((p.1, p.3, h, h)); }
        }
        let rh = tracks(&rows, &mut rm, &rsp, ih, rg, matches!(st.ac, Al::Normal | Al::Stretch));
        let (mut cp, mut rp) = (pos(&cw, cg), pos(&rh, rg));
        let tw = cw.iter().sum::<f32>() + cg * (cw.len().max(1) - 1) as f32;
        let th = rh.iter().sum::<f32>() + rg * (rh.len().max(1) - 1) as f32;
        let adj = |v: &mut Vec<f32>, a: Al, free: f32, n: usize| { if free > 0.0 && !matches!(a, Al::Normal | Al::Stretch | Al::Start) { let (s, g) = spread(a, free, n); for (i, x) in v.iter_mut().enumerate() { *x += s + g * i as f32; } } };
        adj(&mut cp, st.jc, iw - tw, cw.len());
        if let Some(h) = ih { adj(&mut rp, st.ac, h - th, rh.len()); }
        for p in &pl {
            let (w, h) = (size(&cw, p.2, p.4, cg), size(&rh, p.1, p.3, rg));
            let c = &mut b.ch[p.0];
            let a = { let a = if c.st.aself == Al::Auto { st.ai } else { c.st.aself }; if matches!(a, Al::Normal | Al::Auto) { Al::Stretch } else { a } };
            if a == Al::Stretch && c.st.h.is_auto() && !c.replaced() && !c.st.m[0].is_auto() && !c.st.m[2].is_auto() { let t = (h - c.m[0] - c.m[2]).max(0.0); if (t - c.h).abs() > 0.01 { let cw = c.w; self.layout(c, w, Some(h), Some(cw), Some(t), None); } }
            let off = |free: f32, a: Al, m0: bool, m1: bool| match (m0, m1) { (true, true) => free / 2.0, (true, false) => free, _ => match a { Al::Center => free / 2.0, Al::End | Al::Right => free, _ => 0.0 } };
            c.x = ol + cp[p.2.min(cp.len() - 1)] + c.m[3] + off(w - c.w - c.m[1] - c.m[3], ji(c), c.st.m[3].is_auto(), c.st.m[1].is_auto());
            c.y = ot + rp[p.1] + c.m[0] + off(h - c.h - c.m[0] - c.m[2], a, c.st.m[0].is_auto(), c.st.m[2].is_auto());
            self.relative(c, w, Some(h));
        }
        b.base = pl.first().map(|p| b.ch[p.0].y + b.ch[p.0].base).unwrap_or(ot);
        th
    }

    // ---------- Таблицы ----------

    fn table_gap(&self, b: &LBox) -> f32 { if b.st.collapse { 0.0 } else { b.st.bspacing } }
    /// Матрица размещения: для каждой ячейки (строка, номер в строке, колонка)
    fn table_map(b: &LBox) -> (Vec<(usize, usize, usize)>, usize) {
        let mut busy: Vec<usize> = vec![];
        let mut out = vec![]; let mut n = 0;
        for (r, row) in b.ch.iter().enumerate().filter(|(_, r)| r.disp == Display::Row) {
            let mut c = 0;
            for (k, cell) in row.ch.iter().enumerate() {
                while busy.get(c).copied().unwrap_or(0) > 0 { c += 1; }
                out.push((r, k, c));
                for x in c..c + cell.span.0 { if busy.len() <= x { busy.resize(x + 1, 0); } busy[x] = busy[x].max(cell.span.1); }
                c += cell.span.0;
                n = n.max(c);
            }
            for x in &mut busy { *x = x.saturating_sub(1); }
        }
        (out, n)
    }
    fn table_cols(&mut self, b: &mut LBox, iw: Option<f32>) -> Vec<(f32, f32, Option<f32>)> {
        let (map, n) = Self::table_map(b);
        let gap = self.table_gap(b);
        let fixed = b.st.fixed_table && !b.st.w.is_auto();
        let mut cols = vec![(0.0f32, 0.0f32, None::<f32>); n];
        let mut spans = vec![];
        for (r, k, c) in map {
            let cell = &mut b.ch[r].ch[k];
            let (mut a, z) = self.intrinsic(cell);
            let pct = if let L::Pct(p) = cell.st.w { Some(p) } else { None };
            if fixed { a = 0.0; }
            if cell.span.0 == 1 {
                cols[c].0 = cols[c].0.max(a); cols[c].1 = cols[c].1.max(z);
                if let Some(p) = pct { cols[c].2 = Some(cols[c].2.unwrap_or(0.0).max(p)); }
            } else { spans.push((c, cell.span.0, a, z)); }
        }
        spans.sort_by_key(|s| s.1);
        for (c, s, a, z) in spans {
            let g = gap * (s - 1) as f32;
            let e = (c + s).min(n);
            let (sa, sz): (f32, f32) = cols[c..e].iter().fold((0.0, 0.0), |t, x| (t.0 + x.0, t.1 + x.1));
            if a > sa + g { let d = a - sa - g; for x in &mut cols[c..e] { x.0 += if sz > 0.0 { d * x.1 / sz } else { d / s as f32 }; } }
            if z > sz + g { let d = z - sz - g; for x in &mut cols[c..e] { x.1 += if sz > 0.0 { d * x.1 / sz } else { d / s as f32 }; } }
        }
        for c in &mut cols { c.1 = c.1.max(c.0); if fixed && iw.is_some() { c.0 = 0.0; } }
        cols
    }
    fn table(&mut self, b: &mut LBox, iw: f32, ih: Option<f32>) -> f32 {
        let (ol, ot) = (b.ol(), b.ot());
        let gap = self.table_gap(b);
        let collapse_b = b.st.collapse;
        let cols = self.table_cols(b, Some(iw));
        let n = cols.len();
        let avail = (iw - gap * (n + 1) as f32).max(0.0);
        // Распределение ширины: проценты, затем от min к max
        let mut w: Vec<f32> = cols.iter().map(|c| match c.2 { Some(p) => (avail * p / 100.0).max(c.0), None => c.0 }).collect();
        let sum: f32 = w.iter().sum();
        if sum > avail + 0.01 { let mn: f32 = cols.iter().map(|c| c.0).sum(); let k = if sum > mn { ((avail - mn) / (sum - mn)).clamp(0.0, 1.0) } else { 0.0 }; for (x, c) in w.iter_mut().zip(&cols) { *x = c.0 + (*x - c.0) * k; } }
        else {
            let mut left = avail - sum;
            let want: f32 = cols.iter().zip(&w).filter(|(c, _)| c.2.is_none()).map(|(c, w)| (c.1 - w).max(0.0)).sum();
            if want > 0.0 { let k = (left / want).min(1.0); for (x, c) in w.iter_mut().zip(&cols) { if c.2.is_none() { let d = (c.1 - *x).max(0.0) * k; *x += d; left -= d; } } }
            if left > 0.01 { let free: Vec<usize> = (0..n).filter(|&i| cols[i].2.is_none()).collect(); let t: Vec<usize> = if free.is_empty() { (0..n).collect() } else { free }; let s: f32 = t.iter().map(|&i| w[i].max(1.0)).sum(); for i in t { let b = w[i].max(1.0); w[i] += left * b / s; } }
        }
        let mut cx = vec![gap]; for x in &w { cx.push(cx.last().unwrap() + x + gap); }
        let (map, _) = Self::table_map(b);
        let mut y = 0.0;
        for c in b.ch.iter_mut().filter(|c| c.disp != Display::Row) { self.layout(c, iw, None, Some(iw), None, None); c.x = ol; c.y = ot + y; y += c.h + c.m[0] + c.m[2]; }
        let nrows = b.ch.len();
        let mut rh = vec![0.0f32; nrows];
        let mut base = vec![0.0f32; nrows];
        for (r, row) in b.ch.iter().enumerate() { if row.disp == Display::Row { if let Some(h) = row.st.h.px(None) { rh[r] = h; } } }
        let mut tall = vec![];
        for &(r, k, c) in &map {
            let cell = &mut b.ch[r].ch[k];
            let e = (c + cell.span.0).min(n);
            let cw = w[c..e].iter().sum::<f32>() + gap * (e - c).max(1).saturating_sub(1) as f32;
            if collapse_b && cell.anon == false { let s = cell.st.clone(); if s.border(3) > 0.0 && c > 0 || s.border(0) > 0.0 && r > 0 { let mut z = (*s).clone(); if c > 0 && z.bs[3] != BStyle::None { z.bw[3] = 0.0; } if r > 0 && b_row_above(&map, r, c) && z.bs[0] != BStyle::None { z.bw[0] = 0.0; } cell.st = Rc::new(z); cell.mm = None; } }
            self.layout(cell, cw, None, Some(cw), None, None);
            let h = cell.natural_h.max(cell.h);
            if cell.span.1 == 1 { rh[r] = rh[r].max(h); } else { tall.push((r, cell.span.1, h)); }
            if cell.st.valign == VAlign::Baseline { base[r] = base[r].max(cell.base); }
        }
        for (r, s, h) in tall { let e = (r + s).min(nrows); let have: f32 = rh[r..e].iter().sum::<f32>() + gap * (e - r - 1) as f32; if h > have { rh[e - 1] += h - have; } }
        if let Some(h) = ih { let used: f32 = y + rh.iter().sum::<f32>() + gap * (nrows + 1) as f32; if h > used { let rows: Vec<usize> = (0..nrows).filter(|&r| b.ch[r].disp == Display::Row).collect(); let d = (h - used) / rows.len().max(1) as f32; for r in rows { rh[r] += d; } } }
        let mut ry = vec![0.0f32; nrows];
        y += gap;
        for r in 0..nrows { if b.ch[r].disp != Display::Row { continue; } ry[r] = y; y += rh[r] + gap; }
        for &(r, k, c) in &map {
            let e = (r + b.ch[r].ch[k].span.1).min(nrows);
            let h = (ry[e - 1] + rh[e - 1] - ry[r]).max(rh[r]);
            let bl = base[r];
            let cell = &mut b.ch[r].ch[k];
            let nat = cell.natural_h;
            cell.h = h;
            cell.x = cx[c] - gap; cell.y = 0.0;
            let d = match cell.st.valign { VAlign::Middle => (h - nat) / 2.0, VAlign::Bottom => h - nat, VAlign::Baseline => (bl - cell.base).max(0.0), _ => 0.0 };
            if d > 0.0 { shift(cell, d); }
            cell.key = None;
        }
        for r in 0..nrows { let row = &mut b.ch[r]; if row.disp != Display::Row { continue; } row.x = ol + gap; row.y = ot + ry[r]; row.w = iw - gap * 2.0; row.h = rh[r]; row.key = None; self.relative(row, iw, None); if row.st.positioned() || row.st.tr.is_some() { let (w, h) = (row.w, row.h); self.place_abs(row, 0.0, 0.0, w, h, false); } }
        b.base = ot + if nrows > 0 { ry[0] + base[0] } else { 0.0 };
        y
    }
}
fn b_row_above(map: &[(usize, usize, usize)], r: usize, _c: usize) -> bool { map.iter().any(|m| m.0 < r) }

fn spread(a: Al, free: f32, n: usize) -> (f32, f32) {
    let nf = n.max(1) as f32;
    match a { Al::Center => (free / 2.0, 0.0), Al::End | Al::Right => (free, 0.0), Al::Between => (0.0, if n > 1 { free / (nf - 1.0) } else { 0.0 }), Al::Around => (free / nf / 2.0, free / nf), Al::Evenly => (free / (nf + 1.0), free / (nf + 1.0)), _ => (0.0, 0.0) }
}

/// Размеры дорожек grid.
fn tracks(t: &[Track], mm: &mut [(f32, f32)], spans: &[(usize, usize, f32, f32)], size: Option<f32>, gap: f32, stretch: bool) -> Vec<f32> {
    let n = t.len();
    if n == 0 { return vec![]; }
    // Многоколоночные элементы: недостачу получают гибкие/auto дорожки
    for &(s, k, a, z) in spans {
        let e = (s + k).min(n);
        if s >= e { continue; }
        let g = gap * (e - s - 1) as f32;
        let flex: Vec<usize> = (s..e).filter(|&i| !matches!(t[i], Track::Len(_))).collect();
        if flex.is_empty() || flex.iter().any(|&i| matches!(t[i], Track::Fr(_))) { continue; }
        let fixed: f32 = (s..e).filter_map(|i| if let Track::Len(l) = &t[i] { l.px(size) } else { None }).sum();
        let (sa, sz): (f32, f32) = flex.iter().fold((0.0, 0.0), |x, &i| (x.0 + mm[i].0, x.1 + mm[i].1));
        let da = (a - g - fixed - sa).max(0.0) / flex.len() as f32; let dz = (z - g - fixed - sz).max(0.0) / flex.len() as f32;
        for i in flex { mm[i].0 += da; mm[i].1 += dz; }
    }
    let lo = |t: &Track, m: (f32, f32)| -> f32 { match t { Track::Len(l) => l.px(size).unwrap_or(m.1), Track::Auto | Track::MinC | Track::Fit(_) => m.0, Track::MaxC => m.1, Track::Fr(_) => 0.0, Track::MinMax(..) => 0.0 } };
    let mut base = vec![0.0f32; n]; let mut max = vec![0.0f32; n]; let mut fr = vec![0.0f32; n];
    for i in 0..n {
        match &t[i] {
            Track::Fr(f) => { fr[i] = *f; base[i] = mm[i].0; max[i] = if *f > 0.0 { f32::INFINITY } else { base[i] }; }
            Track::MinMax(a, b) => { base[i] = lo(a, mm[i]); match &**b { Track::Fr(f) => { fr[i] = *f; max[i] = if *f > 0.0 { f32::INFINITY } else { base[i] }; } Track::Auto | Track::MaxC => max[i] = mm[i].1.max(base[i]), b => max[i] = lo(b, mm[i]).max(base[i]) } }
            Track::Auto | Track::MaxC => { base[i] = lo(&t[i], mm[i]); max[i] = mm[i].1; }
            Track::Fit(l) => { base[i] = mm[i].0; max[i] = mm[i].1.min(l.px(size).unwrap_or(f32::INFINITY)).max(base[i]); }
            x => { base[i] = lo(x, mm[i]); max[i] = base[i]; }
        }
    }
    let gaps = gap * (n - 1) as f32;
    let Some(sz) = size else {
        // Неопределённый размер: fr по наибольшему содержимому
        let u = (0..n).filter(|&i| fr[i] > 0.0).map(|i| mm[i].1.max(base[i]) / fr[i].max(1.0)).fold(0.0, f32::max);
        return (0..n).map(|i| if fr[i] > 0.0 { (u * fr[i]).max(base[i]) } else { max[i].max(base[i]) }).collect();
    };
    let mut free = sz - gaps - base.iter().sum::<f32>();
    if free > 0.0 {
        // Растим до максимума
        for _ in 0..n {
            let g: Vec<usize> = (0..n).filter(|&i| fr[i] == 0.0 && base[i] < max[i] - 0.01).collect();
            if g.is_empty() || free <= 0.01 { break; }
            let d = free / g.len() as f32;
            for i in g { let k = d.min(max[i] - base[i]); base[i] += k; free -= k; }
        }
    }
    if fr.iter().any(|&f| f > 0.0) {
        let mut flex: Vec<usize> = (0..n).filter(|&i| fr[i] > 0.0).collect();
        loop {
            let fixed: f32 = (0..n).filter(|i| !flex.contains(i)).map(|i| base[i]).sum();
            let s: f32 = flex.iter().map(|&i| fr[i]).sum::<f32>().max(1.0);
            let u = ((sz - gaps - fixed) / s).max(0.0);
            let bad: Vec<usize> = flex.iter().copied().filter(|&i| base[i] > u * fr[i] + 0.01).collect();
            if bad.is_empty() { for &i in &flex { base[i] = u * fr[i]; } break; }
            flex.retain(|i| !bad.contains(i));
            if flex.is_empty() { break; }
        }
    } else if stretch && free > 0.0 {
        let a: Vec<usize> = (0..n).filter(|&i| matches!(t[i], Track::Auto) || matches!(&t[i], Track::MinMax(_, b) if **b == Track::Auto)).collect();
        for &i in &a { base[i] += free / a.len() as f32; }
    }
    base
}
