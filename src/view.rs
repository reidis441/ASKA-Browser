//! Вид документа: стили, вёрстка и геометрия. Кэшируется и служит как отрисовке, так и скриптам.
use crate::css::{Env, Sheet, Tok};
use crate::dom::*;
use crate::img::Img;
use crate::layout::*;
use crate::paint::*;
use crate::style::*;
use crate::text::Fonts;
use crate::url::Url;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

/// Файл стилей: None — ещё грузится, Some(None) — не загрузился
type File = Option<Option<Rc<Sheet>>>;
/// Таблицы стилей документа: файлы, <style>, добавленное скриптами
#[derive(Default)]
pub struct Css { pub files: HashMap<String, File>, pub again: bool, pub need: Vec<Url>, pub fire: Vec<(Id, bool)>, pub count: usize, own: HashMap<Id, (String, Rc<Sheet>)>, seen: u64, fired: HashSet<(Id, String)>, adopted: Vec<(String, Rc<Sheet>)> }
impl Css {
    pub fn pending(&self) -> usize { self.files.values().filter(|f| f.is_none()).count() }
    fn put(&mut self, s: &Rc<Sheet>, l: &mut Vec<Rc<Sheet>>, deep: u32) { if deep < 6 { for u in &s.imports { match self.files.get(u) { Some(Some(Some(x))) => { let x = x.clone(); self.put(&x, l, deep + 1); } Some(_) => {} None => self.need.extend(Url::parse(u)) } } } l.push(s.clone()); }
}
pub struct View {
    pub fonts: Fonts, pub env: Env, pub show: bool, pub base: Url, pub images: HashMap<String, Option<ImgInfo>>, pub data: HashMap<String, Arc<Img>>,
    /// Адреса картинок, которые понадобились вёрстке
    pub want: Vec<String>, pub css: Css, sheets: Vec<Rc<Sheet>>, ver: u64, styler: Option<Styler>, styles: Option<((u64, u64), Styles)>, boxes: Option<((u64, u64), Option<LBox>, f32)>, rects: HashMap<Id, R>, sizes: HashMap<Id, [f32; 4]>, fixed: std::collections::HashSet<Id>,
    /// Прямоугольники узлов в порядке отрисовки — для поиска элемента под курсором
    pub hits: Vec<(R, R, bool, Id)>,
}
impl View {
    pub fn new(fonts: Fonts, env: Env) -> View { View { fonts, env, show: true, base: Url::default(), images: HashMap::new(), data: HashMap::new(), want: vec![], css: Css::default(), sheets: vec![], ver: 1, styler: None, styles: None, boxes: None, rects: HashMap::new(), sizes: HashMap::new(), fixed: Default::default(), hits: vec![] } }
    pub fn reset(&mut self, base: Url) { self.base = base; self.images.clear(); self.data.clear(); self.want.clear(); self.sheets.clear(); self.css = Css { again: true, ..Default::default() }; self.styler = None; self.touch(); }
    /// Изменились картинки или размеры — вёрстка устарела
    pub fn touch(&mut self) { self.ver += 1; self.styles = None; self.boxes = None; self.hits.clear(); }
    pub fn set_env(&mut self, e: Env, show: bool) { if e != self.env || show != self.show { self.env = e; self.show = show; self.styler = None; self.touch(); } }
    pub fn set_sheets(&mut self, s: Vec<Rc<Sheet>>) { self.sheets = s; self.styler = None; self.touch(); }
    /// Собирает таблицы стилей в порядке документа. true — набор изменился
    pub fn gather(&mut self, d: &Dom, extra: &HashMap<Id, Vec<String>>, adopted: &[String], page: bool) -> bool {
        if d.css == self.css.seen && !self.css.again { return false; }
        let mut c = std::mem::take(&mut self.css); c.seen = d.css; c.again = false; let (env, base) = (self.env, self.base.clone());
        let fits = |m: &str| { let m = m.trim().to_ascii_lowercase(); m.is_empty() || crate::css::media_matches(&m, &env) };
        let (mut list, mut own) = (vec![], HashMap::new()); let none = vec![];
        for n in d.descendants(0) {
            match d.tag(n) {
                "style" => { if !fits(d.attr(n, "media").unwrap_or("")) { continue; } let mut t = d.text_of(n); for x in extra.get(&n).unwrap_or(&none) { t.push('\n'); t.push_str(x); }
                    let s = match c.own.remove(&n) { Some((o, s)) if o == t => s, _ => { let mut s = Sheet::parse(&absolutize(&t, &base)); s.imports = s.imports.iter().filter_map(|i| base.join(i)).map(|u| u.to_string()).collect(); Rc::new(s) } }; c.put(&s, &mut list, 0); own.insert(n, (t, s)); }
                "link" => {
                    let rel = d.attr(n, "rel").unwrap_or("").to_ascii_lowercase(); let late = d.attr(n, "onload").is_some();
                    let sheet = rel.split_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate");
                    // Приём «preload, затем onload»: такой файл — обычная таблица стилей
                    let pre = rel == "preload" && d.attr(n, "as") == Some("style") && late;
                    if !(sheet || pre) || d.attr(n, "disabled").is_some() { continue; }
                    let Some(u) = d.attr(n, "href").and_then(|h| base.join(h)) else { continue }; let m = d.attr(n, "media").unwrap_or(""); let ok = fits(m) || m.eq_ignore_ascii_case("print") && late; let k = u.to_string();
                    match c.files.get(&k).cloned() { None => if ok || page { c.need.push(u); }, Some(None) => {} Some(Some(f)) => { if c.fired.insert((n, k)) { c.fire.push((n, f.is_some())); } if let (Some(f), true) = (f, ok) { c.put(&f, &mut list, 0); for x in extra.get(&n).unwrap_or(&none) { list.push(Rc::new(Sheet::parse(x))); } } } }
                }
                _ => {}
            }
        }
        let old = std::mem::take(&mut c.adopted); for t in adopted { let s = old.iter().find(|x| x.0 == *t).map(|x| x.1.clone()).unwrap_or_else(|| Rc::new(Sheet::parse(&absolutize(t, &base)))); list.push(s.clone()); c.adopted.push((t.clone(), s)); }
        c.own = own; self.css = c; if list.len() == self.sheets.len() && list.iter().zip(&self.sheets).all(|(a, b)| Rc::ptr_eq(a, b)) { return false; } self.set_sheets(list); true
    }
    pub fn styles(&mut self, d: &Dom) -> &Styles {
        let v = (d.ver, self.ver);
        if self.styles.as_ref().map(|s| s.0) != Some(v) {
            if self.styler.is_none() { let mut st = Styler::new(self.env); for s in &self.sheets { st.add(s, 1); } self.styler = Some(st); }
            let f = &self.fonts; let s = self.styler.as_ref().unwrap().compute(d, &|l| f.resolve(l)); self.styles = Some((v, s));
        }
        &self.styles.as_ref().unwrap().1
    }
    pub fn layout(&mut self, d: &Dom) {
        let v = (d.ver, self.ver);
        if self.boxes.as_ref().map(|b| b.0) == Some(v) { return; }
        self.styles(d);
        let want: std::cell::RefCell<Vec<String>> = Default::default();
        let (base, known) = (&self.base, &self.images);
        let res = |u: &str| -> Option<String> {
            if u.starts_with("data:") { let s = u.to_string(); if !known.contains_key(&s) { want.borrow_mut().push(s.clone()); } return Some(s); }
            let u = base.join(u)?;
            if !u.is_web() { return None; }
            let s = u.to_string();
            if !known.contains_key(&s) { want.borrow_mut().push(s.clone()); }
            Some(s)
        };
        let styles = &self.styles.as_ref().unwrap().1;
        let mut cx = Ctx { dom: d, styles, fonts: &mut self.fonts, env: self.env, images: known, resolve: &res, show_images: self.show };
        let (root, h) = match cx.build_root() { Some(mut r) => { let h = cx.run(&mut r); (Some(r), h) } None => (None, 0.0) };
        // Фоновые картинки известны только из стилей
        if self.show { for s in styles.node.iter().flatten().chain(styles.before.values()).chain(styles.after.values()) { for i in &s.bgi { if let BgImg::Url(u) = i { res(u); } } if let Some(m) = &s.mask { res(m); } } }
        let mut w = want.into_inner(); self.want.append(&mut w); self.want.sort(); self.want.dedup();
        self.rects.clear(); self.sizes.clear(); self.fixed.clear();
        self.boxes = Some((v, root, h));
    }
    fn measure(&mut self, d: &Dom) {
        self.layout(d); if !self.rects.is_empty() { return; }
        fn add(m: &mut HashMap<Id, R>, n: Id, r: R) { m.entry(n).and_modify(|o| { let (x, y) = (o.x.min(r.x), o.y.min(r.y)); *o = R { x, y, w: (o.x + o.w).max(r.x + r.w) - x, h: (o.y + o.h).max(r.y + r.h) - y }; }).or_insert(r); }
        fn walk(b: &LBox, x: f32, y: f32, fx: bool, m: &mut HashMap<Id, R>, z: &mut HashMap<Id, [f32; 4]>, fs: &mut std::collections::HashSet<Id>) {
            let fx = fx || b.st.pos == Position::Fixed;
            if b.node != NONE && !b.anon { add(m, b.node, R::new(x, y, b.w, b.h)); z.entry(b.node).or_insert(b.b); if fx { fs.insert(b.node); } }
            for f in &b.frags { match f { Frag::Text { x: a, y: c, w, h, node, .. } | Frag::Bg { x: a, y: c, w, h, node, .. } => if *node != NONE && *node != b.node { add(m, *node, R::new(x + a, y + c, *w, *h)); if fx { fs.insert(*node); } } } }
            for c in &b.ch { walk(c, x + c.x, y + c.y, fx, m, z, fs); }
        }
        if let Some((_, Some(r), _)) = &self.boxes { walk(r, r.x, r.y, false, &mut self.rects, &mut self.sizes, &mut self.fixed); }
    }
    /// Рамка элемента в координатах документа; true — элемент закреплён в окне
    pub fn rect(&mut self, d: &Dom, n: Id) -> Option<(R, bool)> {
        self.measure(d);
        let n = if d.is_element(n) { n } else { d.parent(n)? };
        if let Some(r) = self.rects.get(&n) { return Some((*r, self.fixed.contains(&n))); }
        // Строчный элемент без собственной рамки: объединение содержимого
        let st = self.styles.as_ref()?.1.node.get(n as usize)?.as_ref()?; if st.display == Display::None { return None; }
        let mut o: Option<(R, bool)> = None;
        for &c in d.children(n) { if d.is_element(c) { if let Some((r, f)) = self.rect(d, c) { o = Some(match o { None => (r, f), Some((p, g)) => { let (x, y) = (p.x.min(r.x), p.y.min(r.y)); (R { x, y, w: (p.x + p.w).max(r.x + r.w) - x, h: (p.y + p.h).max(r.y + r.h) - y }, f || g) } }); } } }
        o
    }
    pub fn borders(&mut self, d: &Dom, n: Id) -> [f32; 4] { self.measure(d); self.sizes.get(&n).copied().unwrap_or([0.0; 4]) }
    pub fn height(&mut self, d: &Dom) -> f32 { self.layout(d); self.boxes.as_ref().map(|b| b.2).unwrap_or(0.0) }
    pub fn paint(&mut self, d: &Dom, focus: Option<&Focus>, nodes: bool) -> List {
        self.layout(d);
        let (base, h) = (&self.base, self.boxes.as_ref().unwrap().2);
        let res = |u: &str| if u.starts_with("data:") { Some(u.to_string()) } else { base.join(u).map(|u| u.to_string()) };
        let mut l = match &self.boxes.as_ref().unwrap().1 {
            Some(root) => { let mut p = Painter::new(d, &mut self.fonts, self.env, &self.images, &self.data, &res, focus); p.nodes = nodes; p.run(root, h) }
            None => List { bg: 0xffffffff, clips: vec![(R::new(-1e6, -1e6, 4e6, 1e8), 0.0)], ..Default::default() },
        };
        self.hits = std::mem::take(&mut l.boxes).into_iter().map(|(r, c, f, n)| (r, l.clips[c as usize].0, f, n)).collect();
        l
    }
    /// Узел под точкой (x, y) документа при прокрутке (sx, sy)
    pub fn hit(&mut self, d: &Dom, x: f32, y: f32, sx: f32, sy: f32) -> Option<Id> {
        self.hits.iter().rev().find(|(r, c, f, n)| { let (x, y) = if *f { (x - sx, y - sy) } else { (x, y) }; r.has(x, y) && c.has(x, y) && (*n as usize) < d.nodes.len() && d.is_element(*n) && d.root_of(*n) == 0 }).map(|h| h.3)
    }
    /// getComputedStyle
    pub fn computed(&mut self, d: &Dom, n: Id, name: &str, pseudo: u8) -> String {
        if let Some(r) = matches!(name, "width" | "height" | "top" | "left").then(|| self.rect(d, n)).flatten() {
            if pseudo == 0 { let b = self.borders(d, n); let s = self.styles.as_ref().unwrap().1.node[n as usize].clone(); if let Some(s) = s { let g = |v: &L| v.px(Some(r.0.w)).unwrap_or(0.0); match name { "width" if s.display != Display::Inline => return px(if s.border_box { r.0.w } else { r.0.w - b[1] - b[3] - g(&s.p[1]) - g(&s.p[3]) }), "height" if s.display != Display::Inline => return px(if s.border_box { r.0.h } else { r.0.h - b[0] - b[2] - g(&s.p[0]) - g(&s.p[2]) }), _ => {} } } }
        }
        let st = self.styles(d);
        let Some(s) = (match pseudo { 1 => st.before.get(&n), 2 => st.after.get(&n), _ => st.node.get(n as usize).and_then(|s| s.as_ref()) }).cloned() else { return String::new() };
        style_text(&s, name).unwrap_or_default()
    }
}
fn trim(v: f32) -> String { let v = (v as f64 * 1000.0).round() / 1000.0; format!("{v}") }
fn px(v: f32) -> String { format!("{}px", trim(v)) }
pub fn css_color(c: Color) -> String { let (r, g, b, a) = (c >> 24, c >> 16 & 255, c >> 8 & 255, c & 255); if a == 255 { format!("rgb({r}, {g}, {b})") } else { format!("rgba({r}, {g}, {b}, {})", trim(a as f32 / 255.0)) } }
fn len(l: &L) -> String { match l { L::Auto => "auto".into(), L::Px(p) => px(*p), L::Pct(p) => format!("{}%", trim(*p)), L::Calc(_) => "auto".into(), L::MinC => "min-content".into(), L::MaxC => "max-content".into(), L::FitC => "fit-content".into() } }
fn al(a: Al) -> &'static str { match a { Al::Auto => "auto", Al::Normal => "normal", Al::Start => "flex-start", Al::End => "flex-end", Al::Center => "center", Al::Stretch => "stretch", Al::Baseline => "baseline", Al::Between => "space-between", Al::Around => "space-around", Al::Evenly => "space-evenly", Al::Left => "left", Al::Right => "right" } }
fn style_text(s: &Style, name: &str) -> Option<String> {
    if name.starts_with("--") { return Some(s.vars.get(name).map(|t| toks(t).trim().to_string()).unwrap_or_default()); }
    let side = |p: &str, q: &str| -> Option<usize> { let r = name.strip_prefix(p)?.strip_suffix(q)?; ["top", "right", "bottom", "left"].iter().position(|x| *x == r) };
    if let Some(i) = side("margin-", "") { return Some(len(&s.m[i])); }
    if let Some(i) = side("padding-", "") { return Some(len(&s.p[i])); }
    if let Some(i) = side("border-", "-width") { return Some(px(s.border(i))); }
    if let Some(i) = side("border-", "-style") { return Some(bs(s.bs[i]).into()); }
    if let Some(i) = side("border-", "-color") { return Some(css_color(s.bc[i].unwrap_or(s.color))); }
    if let Some(i) = side("", "") { return Some(len(&s.inset[i])); }
    let ov = |o: Overflow| match o { Overflow::Visible => "visible", Overflow::Hidden => "hidden", Overflow::Scroll => "auto" };
    Some(match name {
        "display" => match s.display { Display::None => "none", Display::Block => "block", Display::Inline => "inline", Display::InlineBlock => "inline-block", Display::Flex => "flex", Display::InlineFlex => "inline-flex", Display::Grid => "grid", Display::InlineGrid => "inline-grid", Display::Table => "table", Display::InlineTable => "inline-table", Display::Row => "table-row", Display::RowGroup => "table-row-group", Display::HeadGroup => "table-header-group", Display::FootGroup => "table-footer-group", Display::Cell => "table-cell", Display::Caption => "table-caption", Display::Col => "table-column", Display::ListItem => "list-item", Display::Contents => "contents", Display::FlowRoot => "flow-root" }.into(),
        "position" => match s.pos { Position::Static => "static", Position::Relative => "relative", Position::Absolute => "absolute", Position::Fixed => "fixed", Position::Sticky => "sticky" }.into(),
        "float" => match s.float { Side::Left => "left", Side::Right => "right", _ => "none" }.into(),
        "clear" => match s.clear { Side::Left => "left", Side::Right => "right", Side::Both => "both", _ => "none" }.into(),
        "visibility" => if s.visible { "visible" } else { "hidden" }.into(), "opacity" => trim(s.opacity), "z-index" => s.z.map(|z| z.to_string()).unwrap_or("auto".into()),
        "color" => css_color(s.color), "background-color" => css_color(s.bg), "background-image" => s.bgi.iter().map(|b| match b { BgImg::Url(u) => format!("url(\"{u}\")"), _ => "linear-gradient()".into() }).reduce(|a, b| a + ", " + &b).unwrap_or("none".into()),
        "font-size" => px(s.fs), "font-weight" => s.weight.to_string(), "font-family" => format!("\"{}\"", s.family), "font-style" => if s.italic { "italic" } else { "normal" }.into(),
        "line-height" => s.line_height().map(px).unwrap_or("normal".into()), "letter-spacing" => if s.ls == 0.0 { "normal".into() } else { px(s.ls) },
        "text-align" => match s.align { TextAlign::Start => "start", TextAlign::Left => "left", TextAlign::Right => "right", TextAlign::Center => "center", TextAlign::Justify => "justify" }.into(),
        "text-transform" => ["none", "uppercase", "lowercase", "capitalize"][s.transform.min(3) as usize].into(), "white-space" => match s.ws { Ws::Normal => "normal", Ws::Nowrap => "nowrap", Ws::Pre => "pre", Ws::PreWrap => "pre-wrap", Ws::PreLine => "pre-line" }.into(),
        "width" => len(&s.w), "height" => len(&s.h), "min-width" => len(&s.minw), "min-height" => len(&s.minh), "max-width" => if s.maxw.is_auto() { "none".into() } else { len(&s.maxw) }, "max-height" => if s.maxh.is_auto() { "none".into() } else { len(&s.maxh) },
        "margin" => s.m.iter().map(len).collect::<Vec<_>>().join(" "), "padding" => s.p.iter().map(len).collect::<Vec<_>>().join(" "),
        "overflow" => ov(s.ofx).into(), "overflow-x" => ov(s.ofx).into(), "overflow-y" => ov(s.ofy).into(), "box-sizing" => if s.border_box { "border-box" } else { "content-box" }.into(),
        "flex-direction" => match (s.fdir_col, s.frev) { (false, false) => "row", (false, true) => "row-reverse", (true, false) => "column", _ => "column-reverse" }.into(), "flex-wrap" => if s.fwrap { "wrap" } else { "nowrap" }.into(), "flex-grow" => trim(s.grow), "flex-shrink" => trim(s.shrink), "flex-basis" => len(&s.basis), "order" => s.order.to_string(),
        "justify-content" => al(s.jc).into(), "align-items" => al(s.ai).into(), "align-self" => al(s.aself).into(), "align-content" => al(s.ac).into(), "column-gap" => len(&s.gap.1), "row-gap" => len(&s.gap.0), "gap" => format!("{} {}", len(&s.gap.0), len(&s.gap.1)),
        "pointer-events" => if s.noev { "none" } else { "auto" }.into(), "transform" => match &s.tr { Some((x, y, k)) => format!("matrix({}, 0, 0, {}, {}, {})", trim(*k), trim(*k), trim(x.px(Some(0.0)).unwrap_or(0.0)), trim(y.px(Some(0.0)).unwrap_or(0.0))), None => "none".into() },
        "border-radius" | "border-top-left-radius" => len(&s.radius[0]), "content" => s.content.as_ref().map(|t| toks(t)).unwrap_or("none".into()), "object-fit" => match s.fit { Fit::Fill => "fill", Fit::Contain => "contain", Fit::Cover => "cover", Fit::None => "none", Fit::ScaleDown => "scale-down" }.into(),
        "text-decoration" | "text-decoration-line" => if s.deco & 1 > 0 { "underline" } else if s.deco & 2 > 0 { "line-through" } else { "none" }.into(), "direction" => "ltr".into(), "cursor" => if s.pointer == Some(true) { "pointer" } else { "auto" }.into(),
        "transition-duration" | "animation-duration" | "transition-delay" | "animation-delay" => "0s".into(), "animation-name" | "transition" | "animation" | "filter" | "box-shadow" | "clip-path" | "will-change" => "none".into(), "transition-property" => "all".into(),
        _ => return None,
    })
}
fn bs(b: BStyle) -> &'static str { match b { BStyle::None => "none", BStyle::Solid => "solid", BStyle::Dashed => "dashed", BStyle::Dotted => "dotted", BStyle::Double => "double" } }
fn toks(t: &[Tok]) -> String { t.iter().map(|t| match t { Tok::Ident(i) => i.to_string(), Tok::Str(s) => format!("\"{s}\""), Tok::Num(n) => trim(*n), Tok::Pct(n) => format!("{}%", trim(*n)), Tok::Hash(h) => format!("#{h}"), Tok::Ws => " ".into(), Tok::Comma => ",".into(), Tok::Delim(c) => c.to_string(), Tok::Url(u) => format!("url(\"{u}\")"), Tok::Func(n, a) => format!("{n}({})", toks(a)), Tok::Dim(n, u) => format!("{}{}", trim(*n), format!("{u:?}").to_lowercase()), #[allow(unreachable_patterns)] _ => String::new() }).collect() }

/// url(...) в CSS — относительно файла стилей, а не страницы.
pub fn absolutize(s: &str, base: &Url) -> String {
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
