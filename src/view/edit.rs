//! Курсор и выделение в тексте страницы: где стоит позиция узла и какая позиция под точкой.
//! Смещения — в единицах UTF-16, как в JavaScript.
use super::*;

/// Сопоставляет нарисованные куски текста с исходным текстом узла: пробелы в вёрстке схлопнуты
pub struct Align { t: Vec<char>, i: usize, u: u32 }
impl Align {
    pub fn new(s: &str) -> Align { Align { t: s.chars().collect(), i: 0, u: 0 } }
    fn eat(&mut self) { if let Some(c) = self.t.get(self.i) { self.u += c.len_utf16() as u32; self.i += 1; } }
    /// Смещения границ каждого символа куска: на одно больше, чем символов
    pub fn take(&mut self, s: &str) -> Vec<u32> {
        let ws = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{c}'); let mut o = Vec::with_capacity(s.len() + 1);
        for c in s.chars() {
            if c == ' ' { o.push(self.u); if self.t.get(self.i).is_some_and(|&x| ws(x)) { self.eat(); } continue; }
            while self.t.get(self.i).is_some_and(|&x| ws(x)) { self.eat(); }
            // Невидимые знаки в вёрстку не попадают
            if self.t.get(self.i).is_some_and(|&x| x != c && x.is_control() || matches!(x, '\u{200b}' | '\u{feff}' | '\u{ad}') && x != c) { self.eat(); }
            o.push(self.u); self.eat();
        }
        o.push(self.u); o
    }
}
/// Номер символа, перед которым стоит смещение
fn index(b: &[u32], off: u32) -> usize { b.partition_point(|&x| x <= off).saturating_sub(1).min(b.len() - 1) }

/// Что рисовать: закрашенные части текстовых узлов и курсор
#[derive(Default)]
pub struct Pick { pub part: HashMap<Id, (u32, u32)>, pub caret: Option<(Id, u32)>, pub at: HashMap<Id, Align>, pub item: Option<(usize, crate::paint::DItem)> }
impl Pick {
    pub fn wants(&self, n: Id) -> bool { self.part.contains_key(&n) || self.caret.is_some_and(|c| c.0 == n) }
}
struct Run { node: Id, r: R, fx: bool, b: Vec<u32>, text: Arc<str>, st: Rc<Style> }

fn text(d: &Dom, n: Id) -> Option<&str> { if let Data::Text(s) = &d.node(n).data { Some(s) } else { None } }
fn units(s: &str) -> u32 { s.chars().map(|c| c.len_utf16() as u32).sum() }
/// Позиция внутри текста, если рядом с точкой (элемент, номер ребёнка) он есть; иначе — сам элемент
pub fn settle(d: &Dom, mut n: Id, mut off: u32) -> (Id, u32) {
    for _ in 0..512 {
        if text(d, n).is_some() || !d.is_element(n) { return (n, off); }
        let k = d.kids(n); let solid = |c: Id| text(d, c).is_some() || d.is_element(c) && !matches!(d.tag(c), "br" | "img" | "svg" | "input" | "canvas" | "video") && d.attr(c, "contenteditable") != Some("false");
        if let Some(&c) = k.get(off as usize).filter(|&&c| solid(c)) { n = c; off = 0; continue; }
        if let Some(&c) = (off as usize).checked_sub(1).and_then(|i| k.get(i)).filter(|&&c| solid(c)) { off = match text(d, c) { Some(t) => units(t), None => d.kids(c).len() as u32 }; n = c; continue; }
        return (n, off);
    }
    (n, off)
}
impl View {
    /// Куски текста внутри узла с их местом в документе
    fn runs(&mut self, d: &Dom, root: Id) -> Vec<Run> {
        self.layout(d); let mut at: HashMap<Id, Align> = d.descendants(root).into_iter().chain([root]).filter_map(|n| Some((n, Align::new(text(d, n)?)))).collect(); let mut o = vec![]; if at.is_empty() { return o; }
        #[allow(clippy::too_many_arguments)]
        fn walk(b: &LBox, x: f32, y: f32, fx: bool, at: &mut HashMap<Id, Align>, o: &mut Vec<Run>, sc: &HashMap<Id, (f32, f32)>, mut off: (f32, f32), mut aoff: (f32, f32), tm: Option<crate::svg::M>) {
            let tm = match (tm, bend(b, x, y)) { (Some(a), Some(b)) => Some(crate::svg::mul(a, b)), (a, b) => a.or(b) }; let fx = fx || b.st.pos == Position::Fixed; let (mut x, mut y) = (x, y);
            if b.node != NONE && !b.anon { if let Some(p) = sc.get(&b.node) { x -= p.0; y -= p.1; off = (off.0 + p.0, off.1 + p.1); } }
            if b.st.positioned() || b.st.tr.is_some() { aoff = off; }
            for f in &b.frags { if let Frag::Text { x: a, y: c, w, h, text, st, node } = f { if let Some(al) = at.get_mut(node) { let r = R::new(x + a, y + c, *w, *h); o.push(Run { node: *node, r: match tm { Some(m) => r.bent(m), None => r }, fx, b: al.take(text), text: text.clone(), st: st.clone() }); } } }
            for c in &b.ch { let (d, p) = match c.st.pos { Position::Absolute => ((off.0 - aoff.0, off.1 - aoff.1), aoff), Position::Fixed => (off, (0.0, 0.0)), _ => ((0.0, 0.0), off) }; walk(c, x + c.x + d.0, y + c.y + d.1, fx, at, o, sc, p, aoff, tm); }
        }
        if let Some((_, Some(r), _)) = &self.boxes { walk(r, r.x, r.y, false, &mut at, &mut o, &self.scrolls, (0.0, 0.0), (0.0, 0.0), None); }
        o
    }
    /// Место в строке: сдвиг от начала куска
    fn along(&mut self, r: &Run, k: usize) -> f32 { if k == 0 { return 0.0; } let s: String = r.text.chars().take(k).collect(); if k + 1 >= r.b.len() { return r.r.w; } let f = self.fonts.id(&r.st); self.fonts.width(f, &s, r.st.ls) }
    /// Начало содержимого пустого элемента
    fn blank(&mut self, d: &Dom, n: Id) -> Option<(R, bool)> {
        let mut e = if d.is_element(n) { n } else { d.parent(n)? };
        loop { if let Some((r, fx)) = self.rect(d, e) { let b = self.borders(d, e); let s = self.styles.as_ref()?.1.node.get(e as usize)?.clone()?; let p = |i: usize| s.p[i].px(Some(r.w)).unwrap_or(0.0); let f = self.fonts.id(&s); let h = s.line_height().unwrap_or_else(|| { let m = self.fonts.get(f); m.asc + m.desc }); return Some((R::new(r.x + b[3] + p(3), r.y + b[0] + p(0), 0.0, h), fx)); } e = d.parent(e)?; }
    }
    /// Курсор в позиции узла: координаты документа; true — блок закреплён в окне
    pub fn caret(&mut self, d: &Dom, n: Id, off: u32) -> Option<(R, bool)> {
        let (n, off) = settle(d, n, off); let l = if text(d, n).is_some() { self.runs(d, n) } else { vec![] };
        let Some(r) = l.iter().rev().find(|r| r.b[0] <= off).or(l.first()) else {
            let (mut r, fx) = self.blank(d, n)?; if let Some(t) = text(d, n) { let s = self.styles.as_ref()?.1.node.get(d.parent(n)? as usize)?.clone()?; let f = self.fonts.id(&s); r.x += self.fonts.get(f).space * t.chars().take(off as usize).filter(|c| matches!(c, ' ' | '\u{a0}')).count() as f32; } return Some((r, fx)); };
        let k = index(&r.b, off); let mut x = r.r.x + self.along(r, k); let mut y = r.r.y; let end = *r.b.last().unwrap();
        // Пробелы и переводы строк в конце текста кусков не имеют
        if off > end { let t: Vec<u16> = text(d, n).unwrap_or("").encode_utf16().collect(); let f = self.fonts.id(&r.st); let sp = self.fonts.get(f).space; for c in t.get(end as usize..(off as usize).min(t.len())).unwrap_or(&[]) { if *c == 10 { y += r.st.line_height().unwrap_or(r.r.h); x = l[0].r.x; } else { x += sp; } } }
        Some((R::new(x, y, 0.0, r.r.h), r.fx))
    }
    /// Позиция, ближайшая к точке окна
    pub fn caret_at(&mut self, d: &Dom, root: Id, x: f32, y: f32, sc: (f32, f32)) -> Option<(Id, u32)> {
        let far = |v: f32, a: f32, l: f32| if v < a { a - v } else if v > a + l { v - a - l } else { 0.0 }; let see = |fx: bool| if fx { (x, y) } else { (x + sc.0, y + sc.1) };
        let l = self.runs(d, root); let mut best: Option<((f32, f32), Result<usize, Id>)> = None; let mut put = |k: (f32, f32), v| if best.as_ref().is_none_or(|b| k.0 < b.0.0 - 0.01 || (k.0 - b.0.0).abs() <= 0.01 && k.1 < b.0.1) { best = Some((k, v)); };
        for (i, r) in l.iter().enumerate() { let p = see(r.fx); put((far(p.1, r.r.y, r.r.h), far(p.0, r.r.x, r.r.w)), Ok(i)); }
        for n in d.descendants(root).into_iter().chain([root]) { if d.is_element(n) && d.tag(n) != "br" && d.kids(n).iter().all(|&c| d.tag(c) == "br" || matches!(&d.node(c).data, Data::Comment(_)) || text(d, c) == Some("")) && !d.host_free(n) { if let Some((r, fx)) = self.rect(d, n) { if r.h > 0.0 && !matches!(d.tag(n), "img" | "svg" | "input" | "canvas" | "video" | "button") { let p = see(fx); put((far(p.1, r.y, r.h), far(p.0, r.x, r.w)), Err(n)); } } } }
        Some(match best?.1 { Err(n) => (n, 0), Ok(i) => { let r = &l[i]; let px = see(r.fx).0 - r.r.x; let mut k = 0; let mut was = 0.0; while k + 1 < r.b.len() { let w = self.along(r, k + 1); if px < (was + w) / 2.0 { break; } was = w; k += 1; } (r.node, r.b[k]) } })
    }
    /// Рамки текста между двумя позициями
    pub fn spans(&mut self, d: &Dom, root: Id, a: (Id, u32), b: (Id, u32)) -> Vec<(R, bool)> {
        let part = parts(d, root, a, b); let l = self.runs(d, root); let mut o = vec![];
        for r in &l { if let Some(&(x, y)) = part.get(&r.node) { let (i, j) = (index(&r.b, x.max(r.b[0])), index(&r.b, y)); if y <= r.b[0] || j <= i { continue; } let (p, q) = (self.along(r, i), self.along(r, j)); o.push((R::new(r.r.x + p, r.r.y, q - p, r.r.h), r.fx)); } }
        o
    }
    /// Готовит выделение к рисованию; edit — поле, в котором сейчас стоит курсор
    pub(super) fn pick(&self, d: &Dom, edit: Option<Id>) -> Option<Pick> {
        let (a, b) = self.chosen?; let ok = |n: Id| (n as usize) < d.nodes.len() && d.live(n); if !ok(a.0) || !ok(b.0) { return None; } let mut p = Pick::default();
        if a == b { let h = edit?; if d.host(a.0) != Some(h) { return None; } p.caret = Some(settle(d, a.0, a.1)); } else { let mut up = Some(a.0); while let Some(u) = up { if u == b.0 || d.within(b.0, u) { break; } up = d.parent(u); } p.part = parts(d, up?, a, b); }
        Some(p)
    }
}
/// Части текстовых узлов между двумя позициями, в любом порядке
fn parts(d: &Dom, root: Id, a: (Id, u32), b: (Id, u32)) -> HashMap<Id, (u32, u32)> {
    // Порядок в документе: номер узла в обходе; у элемента граница — перед его ребёнком
    let l: Vec<Id> = [root].into_iter().chain(d.descendants(root)).collect(); let at: HashMap<Id, usize> = l.iter().enumerate().map(|(i, n)| (*n, i)).collect();
    let place = |(n, off): (Id, u32)| -> Option<(usize, u32)> { if text(d, n).is_some() { return Some((*at.get(&n)?, off)); } match d.kids(n).get(off as usize) { Some(c) => Some((*at.get(c)?, 0)), None => { let i = *at.get(&n)?; Some((i + 1 + d.descendants(n).len(), 0)) } } };
    let (Some(mut x), Some(mut y)) = (place(a), place(b)) else { return HashMap::new() }; if x > y { std::mem::swap(&mut x, &mut y); }
    l.iter().enumerate().skip(x.0).take_while(|(i, _)| *i <= y.0).filter_map(|(i, n)| { text(d, *n)?; let r = (if i == x.0 { x.1 } else { 0 }, if i == y.0 { y.1 } else { u32::MAX }); (r.1 > r.0).then_some((*n, r)) }).collect()
}
#[cfg(test)]
mod tests {
    use super::Align;
    #[test] fn offsets_survive_collapsed_spaces() {
        let mut a = Align::new("  раз \n два😀 x "); assert_eq!(a.take("раз два😀"), [2, 3, 4, 5, 8, 9, 10, 11, 13]); assert_eq!(a.take("x"), [14, 15]);
    }
}
