//! Вычисленные стили: разбор значений, наследование, каскад.
use crate::css::*;
use crate::dom::*;
use std::collections::HashMap;
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

/// Цвет 0xRRGGBBAA.
pub type Color = u32;
pub const BLACK: Color = 0x000000ff;
pub const CLEAR: Color = 0;

#[derive(Clone, Debug, PartialEq)]
pub enum C { Lin(f32, f32), Min(Vec<C>), Max(Vec<C>), Add(Box<C>, Box<C>), Mul(Box<C>, f32) }
impl C {
    fn eval(&self, b: Option<f32>) -> Option<f32> {
        Some(match self {
            C::Lin(px, pc) => if *pc == 0.0 { *px } else { px + b? * pc / 100.0 },
            C::Min(v) => v.iter().filter_map(|c| c.eval(b)).reduce(f32::min)?,
            C::Max(v) => v.iter().filter_map(|c| c.eval(b)).reduce(f32::max)?,
            C::Add(x, y) => x.eval(b)? + y.eval(b)?,
            C::Mul(x, k) => x.eval(b)? * k,
        })
    }
}
#[derive(Clone, Debug, PartialEq)]
pub enum L { Auto, Px(f32), Pct(f32), Calc(Rc<C>), MinC, MaxC, FitC }
/// Поворот, наклон и масштаб из transform. Хранятся отдельно, чтобы анимация от 0 до 360 градусов действительно вращала
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lin { pub rot: f32, pub skew: f32, pub x: f32, pub y: f32 }
pub const SAME: Lin = Lin { rot: 0.0, skew: 0.0, x: 1.0, y: 1.0 };
impl Lin {
    /// Столбцы матрицы: a, b, c, d
    pub fn mat(&self) -> [f32; 4] { let (s, c) = self.rot.sin_cos(); [c * self.x, s * self.x, (c * self.skew - s) * self.y, (s * self.skew + c) * self.y] }
    fn of([a, b, c, d]: [f32; 4]) -> Lin {
        let x = a.hypot(b); if x < 1e-6 { return Lin { rot: (-c).atan2(d), skew: 0.0, x: 0.0, y: c.hypot(d) }; }
        let y = (a * d - b * c) / x; Lin { rot: b.atan2(a), skew: if y.abs() < 1e-6 { 0.0 } else { (a * c + b * d) / x / y }, x, y }
    }
    pub fn then(self, o: Lin) -> Lin {
        if o == SAME { return self; } if self == SAME { return o; } if o.rot == 0.0 && o.skew == 0.0 { return Lin { x: self.x * o.x, y: self.y * o.y, ..self }; }
        if self.skew == 0.0 && self.x == self.y { return Lin { rot: self.rot + o.rot, skew: o.skew, x: self.x * o.x, y: self.y * o.y }; }
        let (p, q) = (self.mat(), o.mat()); Lin::of([p[0] * q[0] + p[2] * q[1], p[1] * q[0] + p[3] * q[1], p[0] * q[2] + p[2] * q[3], p[1] * q[2] + p[3] * q[3]])
    }
}
/// Угол в радианах
fn angle(t: &Tok, cx: &Cx) -> Option<f32> { match t { Tok::Dim(n, u) => { let u = format!("{u:?}").to_ascii_lowercase(); Some(if u.contains("grad") { n * std::f32::consts::PI / 200.0 } else if u.contains("rad") { *n } else if u.contains("turn") { n * std::f32::consts::TAU } else { n.to_radians() }) } _ => num(t, cx).map(|n| if n == 0.0 { 0.0 } else { n.to_radians() }) } }
fn sum(a: &L, k: f32, b: &L, j: f32) -> L {
    let c = |l: &L| match l { L::Px(p) => C::Lin(*p, 0.0), L::Pct(p) => C::Lin(0.0, *p), L::Calc(c) => (**c).clone(), _ => C::Lin(0.0, 0.0) };
    match (a, b) { _ if j == 0.0 && k == 1.0 => a.clone(), (L::Px(x), L::Px(y)) => L::Px(x * k + y * j), (L::Px(x), _) if *x == 0.0 && j == 1.0 => b.clone(), (L::Pct(x), L::Pct(y)) => L::Pct(x * k + y * j), _ => L::Calc(Rc::new(C::Add(Box::new(C::Mul(Box::new(c(a)), k)), Box::new(C::Mul(Box::new(c(b)), j))))) }
}
impl L {
    /// Длина в пикселях; None — auto или процент от неизвестного.
    pub fn px(&self, base: Option<f32>) -> Option<f32> {
        match self { L::Px(p) => Some(*p), L::Pct(p) => base.map(|b| b * p / 100.0), L::Calc(c) => c.eval(base), _ => None }
    }
    pub fn or0(&self, base: f32) -> f32 { self.px(Some(base)).unwrap_or(0.0) }
    pub fn is_auto(&self) -> bool { matches!(self, L::Auto) }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Display { None, Block, Inline, InlineBlock, Flex, InlineFlex, Grid, InlineGrid, Table, InlineTable, Row, RowGroup, HeadGroup, FootGroup, Cell, Caption, Col, ListItem, Contents, FlowRoot }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Position { Static, Relative, Absolute, Fixed, Sticky }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side { None, Left, Right, Both }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign { Start, Left, Right, Center, Justify }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ws { Normal, Nowrap, Pre, PreWrap, PreLine }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum VAlign { Baseline, Top, Middle, Bottom, Sub, Super, TextTop, TextBottom, Px(f32) }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Al { Auto, Normal, Start, End, Center, Stretch, Baseline, Between, Around, Evenly, Left, Right }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow { Visible, Hidden, Scroll }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BStyle { None, Solid, Dashed, Dotted, Double }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListType { None, Disc, Circle, Square, Decimal, LowerAlpha, UpperAlpha, LowerRoman, UpperRoman }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit { Fill, Contain, Cover, None, ScaleDown }
#[derive(Clone, Debug, PartialEq)]
pub enum BgImg { Url(Rc<str>), Linear(f32, Vec<(Color, Option<L>)>), Radial(Vec<(Color, Option<L>)>) }
#[derive(Clone, Debug, PartialEq)]
pub enum BgSize { Auto, Cover, Contain, Len(L, L) }
#[derive(Clone, Debug, PartialEq)]
pub enum Track { Len(L), Fr(f32), Auto, MinC, MaxC, MinMax(Box<Track>, Box<Track>), Fit(L) }
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Template { pub tracks: Vec<Track>, pub auto_rep: Option<(usize, Vec<Track>, bool)>, pub names: Vec<(Rc<str>, usize)> }
#[derive(Clone, Debug, PartialEq)]
pub enum GLine { Auto, Line(i32), Span(u32), Name(Rc<str>) }
#[derive(Clone, Debug, PartialEq)]
pub struct Shadow { pub x: f32, pub y: f32, pub blur: f32, pub spread: f32, pub color: Color, pub inset: bool }

#[derive(Clone, Debug, PartialEq)]
pub struct Style {
    // Наследуемые
    pub color: Color, pub family: Arc<str>, pub fs: f32, pub weight: u16, pub italic: bool, pub lh: Option<f32>, pub lh_mul: Option<f32>,
    pub ls: f32, pub align: TextAlign, pub transform: u8, pub indent: L, pub ws: Ws, pub break_word: bool, /// перенос внутри слова учитывается и в наименьшей ширине
    pub any: bool, pub break_all: bool,
    pub list: ListType, pub list_inside: bool, pub visible: bool, pub collapse: bool, pub bspacing: f32, pub pointer: Option<bool>, pub noev: bool, /// user-select: none
    pub nosel: bool,
    pub fill: Option<Color>, pub stroke: Option<Color>, pub stroke_w: f32, pub vars: Rc<HashMap<Rc<str>, Rc<[Tok]>>>,
    /// Подчёркивание переносим на потомков (1 — underline, 2 — line-through, 4 — overline)
    pub deco: u8, pub deco_color: Option<Color>,
    // Ненаследуемые
    pub display: Display, pub pos: Position, pub float: Side, pub clear: Side, pub w: L, pub h: L, pub minw: L, pub minh: L, pub maxw: L, pub maxh: L,
    pub m: [L; 4], pub p: [L; 4], pub bw: [f32; 4], pub bs: [BStyle; 4], pub bc: [Option<Color>; 4], pub radius: [L; 4], pub border_box: bool,
    pub bg: Color, pub bgi: Vec<BgImg>, pub bg_size: BgSize, pub bg_pos: (L, L), pub bg_rep: (bool, bool), pub mask: Option<Rc<str>>,
    pub valign: VAlign, pub ofx: Overflow, pub ofy: Overflow, pub ellipsis: bool, pub clamp: u32, pub opacity: f32, pub z: Option<i32>, pub inset: [L; 4],
    pub fdir_col: bool, pub frev: bool, pub fwrap: bool, pub grow: f32, pub shrink: f32, pub basis: L, pub order: i32,
    pub jc: Al, pub ai: Al, pub aself: Al, pub ac: Al, pub ji: Al, pub jself: Al, pub gap: (L, L),
    pub cols: Rc<Template>, pub rows: Rc<Template>, pub areas: Rc<Vec<Vec<Rc<str>>>>, pub acols: Vec<Track>, pub arows: Vec<Track>, pub gflow_col: bool, pub dense: bool,
    pub gc: (GLine, GLine), pub gr: (GLine, GLine), pub tr: Option<(L, L, Lin)>, /// transform-origin; None — середина
    pub origin: Option<(L, L)>, pub shadow: Vec<Shadow>, pub content: Option<Rc<[Tok]>>, pub fit: Fit,
    pub ratio: Option<f32>, /// aspect-ratio без auto: важнее собственных пропорций картинки
    pub hard: bool, /// filter: opacity()
    pub dim: f32, pub fixed_table: bool, /// scrollbar-width: none
    pub nobar: bool, pub hidden_clip: bool, /// clip-path: inset(…) — отступы и скругление
    pub cut: Option<Box<([L; 4], f32)>>, pub columns: u32, /// filter: blur()
    pub blur: f32, pub frost: f32, pub deco_own: bool, /// переходы и анимации
    pub motion: Option<Rc<crate::anim::Motion>>, /// есть inherit: смотрит и на ненаследуемое у родителя
    pub leans: bool, /// зависит от размера окна: единицы vw, vh
    pub vp: bool,
}

impl Style {
    pub fn initial() -> Style {
        Style {
            color: BLACK, family: "Segoe UI".into(), fs: 16.0, weight: 400, italic: false, lh: None, lh_mul: None, ls: 0.0, align: TextAlign::Start, transform: 0, indent: L::Px(0.0), ws: Ws::Normal,
            break_word: false, any: false, break_all: false, list: ListType::Disc, list_inside: false, visible: true, collapse: false, bspacing: 0.0, pointer: None, noev: false, nosel: false, fill: Some(BLACK), stroke: None, stroke_w: 1.0,
            vars: Rc::new(HashMap::new()), deco: 0, deco_color: None,
            display: Display::Inline, pos: Position::Static, float: Side::None, clear: Side::None, w: L::Auto, h: L::Auto, minw: L::Auto, minh: L::Auto, maxw: L::Auto, maxh: L::Auto,
            m: [L::Px(0.0), L::Px(0.0), L::Px(0.0), L::Px(0.0)], p: [L::Px(0.0), L::Px(0.0), L::Px(0.0), L::Px(0.0)], bw: [3.0; 4], bs: [BStyle::None; 4], bc: [None; 4],
            radius: [L::Px(0.0), L::Px(0.0), L::Px(0.0), L::Px(0.0)], border_box: false, bg: CLEAR, bgi: vec![], bg_size: BgSize::Auto, bg_pos: (L::Pct(0.0), L::Pct(0.0)), bg_rep: (true, true), mask: None,
            valign: VAlign::Baseline, ofx: Overflow::Visible, ofy: Overflow::Visible, ellipsis: false, clamp: 0, opacity: 1.0, z: None, inset: [L::Auto, L::Auto, L::Auto, L::Auto],
            fdir_col: false, frev: false, fwrap: false, grow: 0.0, shrink: 1.0, basis: L::Auto, order: 0, jc: Al::Normal, ai: Al::Normal, aself: Al::Auto, ac: Al::Normal, ji: Al::Normal, jself: Al::Auto, gap: (L::Px(0.0), L::Px(0.0)),
            cols: Default::default(), rows: Default::default(), areas: Default::default(), acols: vec![], arows: vec![], gflow_col: false, dense: false,
            gc: (GLine::Auto, GLine::Auto), gr: (GLine::Auto, GLine::Auto), tr: None, origin: None, shadow: vec![], content: None, fit: Fit::Fill, ratio: None, hard: false, dim: 1.0, fixed_table: false, nobar: false, hidden_clip: false, cut: None, columns: 0, blur: 0.0, frost: 0.0, deco_own: false, motion: None, leans: false, vp: false,
        }
    }
    /// Стиль потомка до применения правил: наследуемое от родителя, остальное начальное.
    pub fn inherit(p: &Style) -> Style {
        let i = Style::initial();
        Style { color: p.color, family: p.family.clone(), fs: p.fs, weight: p.weight, italic: p.italic, lh: p.lh, lh_mul: p.lh_mul, ls: p.ls, align: p.align, transform: p.transform, indent: p.indent.clone(), ws: p.ws,
            break_word: p.break_word, any: p.any, break_all: p.break_all, list: p.list, list_inside: p.list_inside, visible: p.visible, collapse: p.collapse, bspacing: p.bspacing, pointer: p.pointer, noev: p.noev, nosel: p.nosel, fill: p.fill, stroke: p.stroke, stroke_w: p.stroke_w,
            vars: p.vars.clone(), deco: p.deco, deco_color: p.deco_color, ..i }
    }
    pub fn line_height(&self) -> Option<f32> { self.lh.or(self.lh_mul.map(|m| m * self.fs)) }
    pub fn border(&self, i: usize) -> f32 { if self.bs[i] == BStyle::None { 0.0 } else { self.bw[i] } }
    pub fn positioned(&self) -> bool { self.pos != Position::Static }
    pub fn out_of_flow(&self) -> bool { matches!(self.pos, Position::Absolute | Position::Fixed) }
    pub fn clips(&self) -> bool { self.ofx != Overflow::Visible || self.ofy != Overflow::Visible }
}

pub struct Cx { pub fs: f32, pub root: f32, pub env: Env }

fn parts(t: &[Tok]) -> Vec<&Tok> { t.iter().filter(|t| **t != Tok::Ws).collect() }
fn layers(t: &[Tok]) -> Vec<&[Tok]> { t.split(|t| *t == Tok::Comma).collect() }
fn ident(t: &Tok) -> Option<String> { match t { Tok::Ident(i) => Some(i.to_ascii_lowercase()), _ => None } }

thread_local!(static VP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) });
fn dim(n: f32, u: Unit, cx: &Cx) -> Option<f32> {
    if matches!(u, Unit::Vw | Unit::Vh | Unit::Vmin | Unit::Vmax) { VP.set(true); }
    Some(match u {
        Unit::Px => n, Unit::Em => n * cx.fs, Unit::Rem => n * cx.root, Unit::Ex | Unit::Ch => n * cx.fs * 0.52,
        Unit::Vw => n * cx.env.vw / 100.0, Unit::Vh => n * cx.env.vh / 100.0, Unit::Vmin => n * cx.env.vw.min(cx.env.vh) / 100.0, Unit::Vmax => n * cx.env.vw.max(cx.env.vh) / 100.0,
        _ => return None,
    })
}
enum V { N(f32), C(C) }
fn calc(t: &[&Tok], cx: &Cx, depth: usize) -> Option<V> {
    if depth > 16 { return None; }
    let mut i = 0;
    let mut acc: Option<V> = None;
    let mut sign = 1.0;
    while i < t.len() {
        let mut term = atom(t[i], cx, depth)?;
        i += 1;
        while i + 1 < t.len() && matches!(t[i], Tok::Delim('*' | '/')) {
            let r = atom(t[i + 1], cx, depth)?;
            term = match (t[i], term, r) {
                (Tok::Delim('*'), V::N(a), V::N(b)) => V::N(a * b), (Tok::Delim('*'), V::C(c), V::N(k)) | (Tok::Delim('*'), V::N(k), V::C(c)) => V::C(mul(c, k)),
                (_, V::N(a), V::N(b)) => V::N(if b == 0.0 { 0.0 } else { a / b }), (Tok::Delim('/'), V::C(c), V::N(k)) => V::C(mul(c, if k == 0.0 { 0.0 } else { 1.0 / k })), _ => return None,
            };
            i += 2;
        }
        acc = Some(match (acc, term) {
            (None, V::N(a)) => V::N(a * sign), (None, V::C(c)) => V::C(if sign < 0.0 { mul(c, -1.0) } else { c }),
            (Some(V::N(a)), V::N(b)) => V::N(a + b * sign), (Some(V::C(a)), V::C(b)) => V::C(add(a, if sign < 0.0 { mul(b, -1.0) } else { b })),
            (Some(V::C(a)), V::N(b)) if b == 0.0 => V::C(a), (Some(V::N(a)), V::C(b)) if a == 0.0 => V::C(mul(b, sign)), _ => return None,
        });
        if i < t.len() {
            match t[i] { Tok::Delim('+') => { sign = 1.0; i += 1; } Tok::Delim('-') => { sign = -1.0; i += 1; } Tok::Dim(..) | Tok::Num(_) | Tok::Pct(_) => sign = 1.0, _ => return None }
        }
    }
    acc
}
fn mul(c: C, k: f32) -> C { match c { C::Lin(a, b) => C::Lin(a * k, b * k), c => C::Mul(Box::new(c), k) } }
fn add(a: C, b: C) -> C { match (a, b) { (C::Lin(a, b), C::Lin(c, d)) => C::Lin(a + c, b + d), (a, b) => C::Add(Box::new(a), Box::new(b)) } }
fn atom(t: &Tok, cx: &Cx, d: usize) -> Option<V> {
    Some(match t {
        Tok::Num(n) => V::N(*n), Tok::Pct(p) => V::C(C::Lin(0.0, *p)), Tok::Dim(n, u) => V::C(C::Lin(dim(*n, *u, cx)?, 0.0)),
        Tok::Block('(', a) => calc(&parts(a), cx, d + 1)?,
        Tok::Ident(i) if &**i == "infinity" => V::N(1e7),
        Tok::Func(f, a) => {
            let args = || layers(a).into_iter().map(|x| calc(&parts(x), cx, d + 1)).collect::<Option<Vec<V>>>();
            match &**f {
                "calc" | "-webkit-calc" | "-moz-calc" => calc(&parts(a), cx, d + 1)?,
                "min" | "max" | "clamp" => {
                    let v = args()?;
                    if v.iter().all(|x| matches!(x, V::N(_))) {
                        let n: Vec<f32> = v.iter().map(|x| if let V::N(n) = x { *n } else { 0.0 }).collect();
                        return Some(V::N(match &**f { "min" => n.into_iter().reduce(f32::min)?, "max" => n.into_iter().reduce(f32::max)?, _ => n.first()?.max(n.get(1)?.min(*n.get(2)?)) }));
                    }
                    let mut c: Vec<C> = v.into_iter().map(|x| match x { V::C(c) => c, V::N(n) => C::Lin(n, 0.0) }).collect();
                    let r = match &**f { "min" => C::Min(c), "max" => C::Max(c), _ => { if c.len() != 3 { return None; } let hi = c.pop()?; let mid = c.pop()?; let lo = c.pop()?; C::Max(vec![lo, C::Min(vec![mid, hi])]) } };
                    // Сворачиваем, если процентов нет
                    V::C(match r.eval(None) { Some(p) if !uses_pct(&r) => C::Lin(p, 0.0), _ => r })
                }
                _ => return None,
            }
        }
        _ => return None,
    })
}
fn uses_pct(c: &C) -> bool { match c { C::Lin(_, p) => *p != 0.0, C::Min(v) | C::Max(v) => v.iter().any(uses_pct), C::Add(a, b) => uses_pct(a) || uses_pct(b), C::Mul(a, _) => uses_pct(a) } }

pub fn len(t: &Tok, cx: &Cx) -> Option<L> {
    Some(match t {
        Tok::Num(n) => L::Px(*n), Tok::Pct(p) => L::Pct(*p), Tok::Dim(n, u) => L::Px(dim(*n, *u, cx)?),
        Tok::Ident(i) => match i.to_ascii_lowercase().as_str() { "auto" | "none" | "normal" => L::Auto, "min-content" | "-webkit-min-content" => L::MinC, "max-content" | "-webkit-max-content" | "intrinsic" => L::MaxC, "fit-content" | "-moz-fit-content" | "-webkit-fit-content" => L::FitC, "-webkit-fill-available" | "stretch" => L::Auto, _ => return None },
        Tok::Func(f, _) if &**f == "fit-content" => L::FitC,
        Tok::Func(..) => match atom(t, cx, 0)? { V::N(n) => L::Px(n), V::C(C::Lin(px, 0.0)) => L::Px(px), V::C(C::Lin(0.0, pc)) => L::Pct(pc), V::C(c) => L::Calc(Rc::new(c)) },
        _ => return None,
    })
}
fn num(t: &Tok, cx: &Cx) -> Option<f32> { match t { Tok::Num(n) => Some(*n), Tok::Func(..) => match atom(t, cx, 0)? { V::N(n) => Some(n), _ => None }, _ => None } }
fn pxlen(t: &Tok, cx: &Cx) -> Option<f32> { len(t, cx)?.px(Some(0.0)) }

pub fn rgba(r: f32, g: f32, b: f32, a: f32) -> Color {
    let f = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u32;
    f(r) << 24 | f(g) << 16 | f(b) << 8 | f(a)
}
fn hsl(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    let f = |n: f32| { let k = (n + h / 30.0).rem_euclid(12.0); let a = s * l.min(1.0 - l); l - a * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0) };
    (f(0.0), f(8.0), f(4.0))
}
fn oklab(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = (l + 0.3963378 * a + 0.2158038 * b).powi(3);
    let m = (l - 0.1055613 * a - 0.0638542 * b).powi(3);
    let s = (l - 0.0894842 * a - 1.2914855 * b).powi(3);
    let g = |x: f32| if x <= 0.0031308 { 12.92 * x } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 };
    (g(4.0767417 * l_ - 3.3077116 * m + 0.2309699 * s), g(-1.268438 * l_ + 2.6097574 * m - 0.3413194 * s), g(-0.0041961 * l_ - 0.7034186 * m + 1.7076147 * s))
}
pub fn color(t: &Tok, cur: Color, cx: &Cx) -> Option<Color> {
    match t {
        Tok::Hash(h) => {
            let v: Option<Vec<u32>> = h.chars().map(|c| c.to_digit(16)).collect();
            let v = v?;
            let d = |i: usize| v[i] * 17;
            let e = |i: usize| v[i] * 16 + v[i + 1];
            Some(match v.len() { 3 => d(0) << 24 | d(1) << 16 | d(2) << 8 | 255, 4 => d(0) << 24 | d(1) << 16 | d(2) << 8 | d(3), 6 => e(0) << 24 | e(2) << 16 | e(4) << 8 | 255, 8 => e(0) << 24 | e(2) << 16 | e(4) << 8 | e(6), _ => return None })
        }
        Tok::Ident(i) => match i.to_ascii_lowercase().as_str() { "transparent" => Some(CLEAR), "currentcolor" => Some(cur), n => named(n).map(|c| c << 8 | 255) },
        Tok::Func(f, a) => {
            match &**f {
                "light-dark" => { let l = layers(a); return color(parts(l.get(if cx.env.dark { 1 } else { 0 })?).first()?, cur, cx); }
                "color-mix" => {
                    let l = layers(a);
                    let one = |x: &[Tok]| -> Option<(Color, Option<f32>)> { let p = parts(x); let c = p.iter().find_map(|t| color(t, cur, cx))?; Some((c, p.iter().find_map(|t| if let Tok::Pct(n) = t { Some(n / 100.0) } else { None }))) };
                    let (c1, p1) = one(l.get(1)?)?;
                    let (c2, p2) = one(l.get(2)?)?;
                    let p = p1.or(p2.map(|p| 1.0 - p)).unwrap_or(0.5);
                    let ch = |c: u32, s: u32| ((c >> s) & 255) as f32 / 255.0;
                    let (a1, a2) = (ch(c1, 0) * p, ch(c2, 0) * (1.0 - p));
                    let al = a1 + a2;
                    if al <= 0.0 { return Some(CLEAR); }
                    let m = |s| (ch(c1, s) * a1 + ch(c2, s) * a2) / al;
                    return Some(rgba(m(24), m(16), m(8), al));
                }
                _ => {}
            }
            let v: Vec<&Tok> = a.iter().filter(|t| !matches!(t, Tok::Ws | Tok::Comma | Tok::Delim('/'))).collect();
            let v = if let Some(Tok::Ident(i)) = v.first() { if &**i == "srgb" { &v[1..] } else { &v[..] } } else { &v[..] };
            let g = |i: usize, scale: f32, pct: f32| -> Option<f32> { match v.get(i)? { Tok::Num(n) => Some(n / scale), Tok::Pct(p) => Some(p / 100.0 * pct), Tok::Dim(n, _) => Some(*n / scale), Tok::Ident(i) if &**i == "none" => Some(0.0), t @ Tok::Func(..) => match atom(t, cx, 0)? { V::N(n) => Some(n / scale), V::C(c) => c.eval(Some(1.0)) }, _ => None } };
            let al = if v.len() > 3 { g(3, 1.0, 1.0)? } else { 1.0 };
            let (r, gg, b) = match &**f {
                "rgb" | "rgba" => (g(0, 255.0, 1.0)?, g(1, 255.0, 1.0)?, g(2, 255.0, 1.0)?),
                "color" => (g(0, 1.0, 1.0)?, g(1, 1.0, 1.0)?, g(2, 1.0, 1.0)?),
                "hsl" | "hsla" => hsl(g(0, 1.0, 360.0)?, g(1, 100.0, 1.0)?, g(2, 100.0, 1.0)?),
                "oklab" => oklab(g(0, 1.0, 1.0)?, g(1, 1.0, 0.4)?, g(2, 1.0, 0.4)?),
                "oklch" => { let (l, c, h) = (g(0, 1.0, 1.0)?, g(1, 1.0, 0.4)?, g(2, 1.0, 360.0)?.to_radians()); oklab(l, c * h.cos(), c * h.sin()) }
                _ => return None,
            };
            Some(rgba(r, gg, b, al))
        }
        _ => None,
    }
}

pub fn subst(t: &[Tok], vars: &HashMap<Rc<str>, Rc<[Tok]>>, d: usize, budget: &mut usize) -> Option<Vec<Tok>> {
    if d > 24 { return None; }
    let mut o = Vec::with_capacity(t.len());
    for x in t {
        // Бюджет защищает от «миллиарда смешков» через вложенные var().
        *budget = budget.checked_sub(1)?;
        match x {
            Tok::Func(n, a) if &**n == "var" => {
                let name = a.iter().find_map(|t| if let Tok::Ident(i) = t { Some(i.clone()) } else { None })?;
                match vars.get(&name).and_then(|v| subst(v, vars, d + 1, budget)) {
                    Some(v) => o.extend(v),
                    None => { let c = a.iter().position(|t| *t == Tok::Comma)?; o.extend(subst(&a[c + 1..], vars, d + 1, budget)?); }
                }
            }
            Tok::Func(n, a) if &**n == "env" => { match a.iter().position(|t| *t == Tok::Comma) { Some(c) => o.extend(subst(&a[c + 1..], vars, d + 1, budget)?), None => o.push(Tok::Dim(0.0, Unit::Px)) } }
            Tok::Func(n, a) => o.push(Tok::Func(n.clone(), subst(a, vars, d + 1, budget)?.into())),
            Tok::Block(c, a) => o.push(Tok::Block(*c, subst(a, vars, d + 1, budget)?.into())),
            t => o.push(t.clone()),
        }
    }
    Some(o)
}

fn al(t: &Tok) -> Option<Al> {
    Some(match ident(t)?.as_str() { "auto" => Al::Auto, "normal" => Al::Normal, "start" | "flex-start" | "self-start" => Al::Start, "end" | "flex-end" | "self-end" => Al::End, "center" => Al::Center, "stretch" => Al::Stretch, "baseline" | "first" | "last" => Al::Baseline, "space-between" => Al::Between, "space-around" => Al::Around, "space-evenly" => Al::Evenly, "left" => Al::Left, "right" => Al::Right, _ => return None })
}
fn track(t: &Tok, cx: &Cx) -> Option<Track> {
    Some(match t {
        Tok::Dim(n, Unit::Fr) => Track::Fr(*n),
        Tok::Func(f, a) if &**f == "minmax" => { let l = layers(a); Track::MinMax(Box::new(track(parts(l.first()?).first()?, cx)?), Box::new(track(parts(l.get(1)?).first()?, cx)?)) }
        Tok::Func(f, a) if &**f == "fit-content" => Track::Fit(len(parts(a).first()?, cx)?),
        t => match len(t, cx)? { L::Auto => Track::Auto, L::MinC => Track::MinC, L::MaxC => Track::MaxC, L::FitC => Track::Auto, l => Track::Len(l) },
    })
}
fn template(t: &[Tok], cx: &Cx) -> Option<Template> {
    let mut o = Template::default();
    let names = |o: &mut Template, a: &[Tok]| { let n = o.tracks.len(); for x in a { if let Tok::Ident(i) = x { o.names.push((i.clone(), n)); } } };
    for x in parts(t) {
        match x {
            Tok::Ident(i) if &**i == "none" || &**i == "subgrid" => return Some(o),
            Tok::Block('[', a) => names(&mut o, a),
            Tok::Func(f, a) if &**f == "repeat" => {
                let c = a.iter().position(|t| *t == Tok::Comma)?;
                let body = parts(&a[c + 1..]);
                match parts(&a[..c]).first()? {
                    Tok::Num(n) => for _ in 0..(*n as usize).min(1000) { for b in &body { match b { Tok::Block('[', a) => names(&mut o, a), b => o.tracks.push(track(b, cx)?) } } },
                    Tok::Ident(k) => { let v = body.iter().filter(|b| !matches!(b, Tok::Block(..))).map(|b| track(b, cx)).collect::<Option<Vec<_>>>()?; o.auto_rep = Some((o.tracks.len(), v, &**k == "auto-fit")); }
                    _ => return None,
                }
            }
            x => o.tracks.push(track(x, cx)?),
        }
    }
    Some(o)
}
fn gline(t: &[Tok]) -> Option<GLine> {
    let p = parts(t);
    if let Some(Tok::Ident(i)) = p.first() {
        if &**i == "span" { return Some(GLine::Span(p.iter().find_map(|t| if let Tok::Num(n) = t { Some(n.max(1.0) as u32) } else { None }).unwrap_or(1).min(1000))); }
        if &**i == "auto" { return Some(GLine::Auto); }
        return Some(GLine::Name(i.clone()));
    }
    match p.first()? { Tok::Num(n) if *n != 0.0 => Some(GLine::Line(n.clamp(-1000.0, 1000.0) as i32)), _ => None }
}
fn gpair(t: &[Tok]) -> Option<(GLine, GLine)> {
    let mut s = t.split(|t| *t == Tok::Delim('/'));
    let a = gline(s.next()?)?;
    let b = match s.next() { Some(x) => gline(x)?, None => if let GLine::Name(_) = a { a.clone() } else { GLine::Auto } };
    Some((a, b))
}
fn gradient(f: &str, a: &[Tok], cur: Color, cx: &Cx) -> Option<BgImg> {
    let l = layers(a);
    let mut st = 0;
    let mut ang = 180.0;
    let first = parts(l.first()?);
    if color(first.first()?, cur, cx).is_none() {
        st = 1;
        if let Tok::Dim(n, Unit::Deg) = first[0] { ang = *n; }
        else if ident(first[0]).as_deref() == Some("to") {
            let w: Vec<String> = first[1..].iter().filter_map(|t| ident(t)).collect();
            let h = |s: &str| w.iter().any(|x| x == s);
            ang = match (h("top"), h("right"), h("bottom"), h("left")) { (true, true, ..) => 45.0, (true, .., true) => 315.0, (_, true, true, _) => 135.0, (_, _, true, true) => 225.0, (true, ..) => 0.0, (_, true, ..) => 90.0, (.., true) => 270.0, _ => 180.0 };
        }
    }
    let mut stops = vec![];
    for s in &l[st..] {
        let p = parts(s);
        let Some(c) = p.iter().find_map(|t| color(t, cur, cx)) else { continue };
        let ls: Vec<L> = p.iter().filter(|t| matches!(t, Tok::Pct(_) | Tok::Dim(..) | Tok::Num(_)) || matches!(t, Tok::Func(f, _) if &**f == "calc")).filter_map(|t| len(t, cx)).collect();
        if ls.is_empty() { stops.push((c, None)); } else { for l in ls { stops.push((c, Some(l))); } }
    }
    if stops.is_empty() { return None; }
    if f.contains("radial") { Some(BgImg::Radial(stops)) } else if f.contains("linear") { Some(BgImg::Linear(ang, stops)) } else { None }
}
fn bg_image(t: &Tok, cur: Color, cx: &Cx) -> Option<BgImg> {
    match t {
        Tok::Url(u) if !u.is_empty() => Some(BgImg::Url(u.clone())),
        Tok::Func(f, a) if f.ends_with("gradient") => gradient(f, a, cur, cx),
        Tok::Func(f, a) if f.ends_with("image-set") => a.iter().find_map(|t| match t { Tok::Url(u) | Tok::Str(u) => Some(BgImg::Url(u.clone())), _ => None }),
        _ => None,
    }
}
fn bg_pos(p: &[&Tok], cx: &Cx) -> Option<(L, L)> {
    let mut x = None; let mut y = None;
    let mut i = 0;
    while i < p.len() {
        if let Some(k) = ident(p[i]) {
            let off = p.get(i + 1).and_then(|t| if matches!(t, Tok::Dim(..) | Tok::Pct(_)) && p.len() > 2 { len(t, cx) } else { None });
            let far = |o: Option<L>| match o { Some(L::Px(n)) => L::Calc(Rc::new(C::Lin(-n, 100.0))), Some(L::Pct(n)) => L::Pct(100.0 - n), _ => L::Pct(100.0) };
            match k.as_str() { "left" => x = Some(off.clone().unwrap_or(L::Pct(0.0))), "right" => x = Some(far(off.clone())), "top" => y = Some(off.clone().unwrap_or(L::Pct(0.0))), "bottom" => y = Some(far(off.clone())), "center" => { if x.is_none() && i == 0 { x = Some(L::Pct(50.0)) } else if y.is_none() { y = Some(L::Pct(50.0)) } else { x = Some(L::Pct(50.0)) } i += 1; continue; } _ => return None }
            i += if off.is_some() { 2 } else { 1 };
        } else { let l = len(p[i], cx)?; if x.is_none() { x = Some(l) } else { y = Some(l) } i += 1; }
    }
    Some((x.unwrap_or(L::Pct(50.0)), y.unwrap_or(L::Pct(50.0))))
}
fn bstyle(s: &str) -> Option<BStyle> { Some(match s { "none" | "hidden" => BStyle::None, "solid" | "inset" | "outset" | "groove" | "ridge" => BStyle::Solid, "dashed" => BStyle::Dashed, "dotted" => BStyle::Dotted, "double" => BStyle::Double, _ => return None }) }
fn bwidth(t: &Tok, cx: &Cx) -> Option<f32> { match ident(t).as_deref() { Some("thin") => Some(1.0), Some("medium") => Some(3.0), Some("thick") => Some(5.0), Some(_) => None, None => pxlen(t, cx).map(|w| if w > 0.0 && w < 1.0 { 1.0 } else { w.max(0.0) }) } }
fn four<T: Clone>(v: Vec<T>) -> Option<[T; 4]> { Some(match v.len() { 1 => [v[0].clone(), v[0].clone(), v[0].clone(), v[0].clone()], 2 => [v[0].clone(), v[1].clone(), v[0].clone(), v[1].clone()], 3 => [v[0].clone(), v[1].clone(), v[2].clone(), v[1].clone()], 4 => [v[0].clone(), v[1].clone(), v[2].clone(), v[3].clone()], _ => return None }) }
fn side(n: &str) -> Option<usize> { Some(match n { "top" | "block-start" => 0, "right" | "inline-end" => 1, "bottom" | "block-end" => 2, "left" | "inline-start" => 3, _ => return None }) }
fn overflow(t: &Tok) -> Option<Overflow> { Some(match ident(t)?.as_str() { "visible" => Overflow::Visible, "hidden" | "clip" => Overflow::Hidden, "auto" | "scroll" | "overlay" => Overflow::Scroll, _ => return None }) }

pub type FamilyResolver<'a> = &'a dyn Fn(&[String]) -> Arc<str>;

/// Копирует значение свойства из src (родитель или начальный стиль): inherit / initial / unset.
fn copy(s: &mut Style, src: &Style, n: &str) {
    macro_rules! c { ($($f:ident),*) => { { $( s.$f = src.$f.clone(); )* } } }
    match n {
        "all" => { let v = s.vars.clone(); *s = Style::inherit(src); s.vars = v; }
        "color" => c!(color), "font" => c!(family, fs, weight, italic, lh, lh_mul), "font-family" => c!(family), "font-size" => c!(fs), "font-weight" => c!(weight), "font-style" => c!(italic), "line-height" => c!(lh, lh_mul),
        "letter-spacing" => c!(ls), "text-align" => c!(align), "text-transform" => c!(transform), "white-space" => c!(ws), "list-style" | "list-style-type" => c!(list, list_inside), "visibility" => c!(visible), "user-select" | "-webkit-user-select" => c!(nosel),
        "text-decoration" | "text-decoration-line" => c!(deco), "display" => c!(display), "position" => c!(pos), "float" => c!(float), "width" => c!(w), "height" => c!(h), "min-width" => c!(minw), "min-height" => c!(minh), "max-width" => c!(maxw), "max-height" => c!(maxh),
        "margin" => c!(m), "padding" => c!(p), "border" => c!(bw, bs, bc), "border-width" => c!(bw), "border-style" => c!(bs), "border-color" => c!(bc), "border-radius" => c!(radius), "box-sizing" => c!(border_box),
        "background" => c!(bg, bgi, bg_size, bg_pos, bg_rep), "background-color" => c!(bg), "background-image" => c!(bgi), "vertical-align" => c!(valign), "overflow" => c!(ofx, ofy), "opacity" => c!(opacity), "z-index" => c!(z), "inset" => c!(inset),
        "flex" => c!(grow, shrink, basis), "align-self" => c!(aself), "align-items" => c!(ai), "justify-content" => c!(jc), "gap" => c!(gap), "transform" | "translate" | "scale" | "rotate" => c!(tr), "transform-origin" => c!(origin), "box-shadow" => c!(shadow), "transition" | "animation" => c!(motion), "content" => c!(content), "fill" => c!(fill), "stroke" => c!(stroke), "cursor" => c!(pointer), "pointer-events" => c!(noev), "text-overflow" => c!(ellipsis),
        _ => {
            if let Some(i) = n.strip_prefix("margin-").and_then(side) { s.m[i] = src.m[i].clone(); }
            else if let Some(i) = n.strip_prefix("padding-").and_then(side) { s.p[i] = src.p[i].clone(); }
            else if let Some(i) = side(n) { s.inset[i] = src.inset[i].clone(); }
            else if let Some(i) = n.strip_prefix("border-").and_then(|x| side(x.split('-').next().unwrap_or(""))) { s.bw[i] = src.bw[i]; s.bs[i] = src.bs[i]; s.bc[i] = src.bc[i]; }
        }
    }
}

pub fn apply(s: &mut Style, parent: &Style, name: &str, t: &[Tok], cx: &Cx, fam: FamilyResolver) -> Option<()> {
    if let [Tok::Ident(i)] = t {
        match i.to_ascii_lowercase().as_str() {
            "inherit" => { copy(s, parent, name); s.leans = true; return Some(()); }
            "initial" => { copy(s, &Style::initial(), name); return Some(()); }
            "unset" | "revert" | "revert-layer" => { copy(s, &Style::inherit(parent), name); return Some(()); }
            _ => {}
        }
    }
    if name.contains("transition") || name.contains("animation") { let mut m = s.motion.as_deref().cloned().unwrap_or_default(); crate::anim::apply(&mut m, name, t)?; s.motion = Some(Rc::new(m)); return Some(()); }
    let p = parts(t);
    let f0 = *p.first()?;
    let id = ident(f0);
    let idr = id.as_deref();
    let cur = s.color;
    macro_rules! set { ($f:ident, $v:expr) => { s.$f = $v } }
    match name {
        "color" => set!(color, color(f0, parent.color, cx)?),
        "font-size" => {
            s.fs = match idr {
                Some("medium") => 16.0, Some("small") => 13.0, Some("x-small") => 10.0, Some("xx-small") => 9.0, Some("large") => 18.0, Some("x-large") => 24.0, Some("xx-large") => 32.0, Some("xxx-large") => 48.0,
                Some("smaller") => parent.fs / 1.2, Some("larger") => parent.fs * 1.2, Some(_) => return None,
                None => len(f0, &Cx { fs: parent.fs, root: cx.root, env: cx.env })?.px(Some(parent.fs))?,
            }.clamp(0.0, 2000.0)
        }
        "font-weight" => s.weight = match idr { Some("normal") => 400, Some("bold") => 700, Some("bolder") => if parent.weight < 350 { 400 } else if parent.weight < 550 { 700 } else { 900 }, Some("lighter") => if parent.weight < 550 { 100 } else if parent.weight < 750 { 400 } else { 700 }, _ => num(f0, cx)?.clamp(1.0, 999.0) as u16 },
        "font-style" => set!(italic, matches!(idr?, "italic" | "oblique")),
        "font-family" => {
            let l: Vec<String> = layers(t).iter().map(|x| parts(x).iter().map(|t| match t { Tok::Ident(i) => i.to_string(), Tok::Str(s) => s.to_string(), _ => String::new() }).collect::<Vec<_>>().join(" ")).collect();
            s.family = fam(&l);
        }
        "font" => {
            let k = p.iter().position(|t| matches!(t, Tok::Dim(..) | Tok::Pct(_)) || matches!(ident(t).as_deref(), Some("small" | "medium" | "large" | "x-small" | "x-large" | "smaller" | "larger" | "xx-large")) || matches!(t, Tok::Func(..)))?;
            s.weight = 400; s.italic = false; s.lh = None; s.lh_mul = None;
            for x in &p[..k] { match ident(x).as_deref() { Some("italic" | "oblique") => s.italic = true, Some("bold") => s.weight = 700, None => if let Some(n) = num(x, cx) { s.weight = n as u16 }, _ => {} } }
            apply(s, parent, "font-size", std::slice::from_ref(p[k]), cx, fam)?;
            let mut r = k + 1;
            let cx2 = Cx { fs: s.fs, root: cx.root, env: cx.env };
            if p.get(r) == Some(&&Tok::Delim('/')) { apply(s, parent, "line-height", std::slice::from_ref(p.get(r + 1)?), &cx2, fam); r += 2; }
            let f: Vec<Tok> = p[r.min(p.len())..].iter().flat_map(|t| [(*t).clone(), Tok::Ws]).collect();
            apply(s, parent, "font-family", &f, cx, fam)?;
        }
        "line-height" => { s.lh = None; s.lh_mul = None; if idr != Some("normal") { if let Some(n) = num(f0, cx) { s.lh_mul = Some(n.max(0.0)) } else { s.lh = Some(len(f0, cx)?.px(Some(cx.fs))?.max(0.0)) } } }
        "letter-spacing" => set!(ls, if idr == Some("normal") { 0.0 } else { pxlen(f0, cx)? }),
        "text-align" => set!(align, match idr? { "left" | "-webkit-left" => TextAlign::Left, "right" | "end" | "-webkit-right" => TextAlign::Right, "center" | "-webkit-center" => TextAlign::Center, "justify" => TextAlign::Justify, "start" => TextAlign::Start, _ => return None }),
        "text-transform" => set!(transform, match idr? { "uppercase" => 1, "lowercase" => 2, "capitalize" => 3, _ => 0 }),
        "text-indent" => set!(indent, len(f0, cx)?),
        "text-decoration" | "text-decoration-line" => {
            let mut d = 0;
            for x in &p { match ident(x).as_deref() { Some("underline") => d |= 1, Some("line-through") => d |= 2, Some("overline") => d |= 4, _ => if let Some(c) = color(x, cur, cx) { s.deco_color = Some(c) } } }
            // none отменяет только собственное подчёркивание, но для ссылок (инлайн) это и нужно
            s.deco = d; s.deco_own = true;
        }
        "text-decoration-color" => set!(deco_color, color(f0, cur, cx)),
        "white-space" => set!(ws, match idr? { "normal" => Ws::Normal, "nowrap" => Ws::Nowrap, "pre" => Ws::Pre, "pre-wrap" | "break-spaces" => Ws::PreWrap, "pre-line" => Ws::PreLine, _ => return None }),
        "text-wrap" | "text-wrap-mode" => { if idr == Some("nowrap") { s.ws = Ws::Nowrap } else if s.ws == Ws::Nowrap { s.ws = Ws::Normal } }
        "word-break" => { s.break_all = idr == Some("break-all"); if idr == Some("break-word") { s.break_word = true; s.any = true; } }
        "backdrop-filter" | "-webkit-backdrop-filter" => s.frost = p.iter().find_map(|t| if let Tok::Func(f, a) = t { if &**f == "blur" { a.first().and_then(|t| pxlen(t, cx)) } else { None } } else { None }).unwrap_or(0.0).clamp(0.0, 200.0),
        "filter" | "-webkit-filter" => { s.dim = p.iter().map(|t| match t { Tok::Func(f, a) if f.eq_ignore_ascii_case("opacity") => match a.first() { Some(Tok::Pct(v)) => v / 100.0, Some(t) => num(t, cx).unwrap_or(1.0), None => 1.0 }.clamp(0.0, 1.0), _ => 1.0 }).product(); s.blur = p.iter().find_map(|t| if let Tok::Func(f, a) = t { if &**f == "blur" { a.first().and_then(|t| pxlen(t, cx)) } else { None } } else { None }).unwrap_or(0.0); }
        "overflow-wrap" | "word-wrap" => { s.break_word = matches!(idr?, "break-word" | "anywhere"); s.any = idr == Some("anywhere"); }
        "list-style" | "list-style-type" => for x in &p { match ident(x).as_deref() {
            Some("none") => s.list = ListType::None, Some("disc") => s.list = ListType::Disc, Some("circle") => s.list = ListType::Circle, Some("square") => s.list = ListType::Square, Some("decimal" | "decimal-leading-zero") => s.list = ListType::Decimal,
            Some("lower-alpha" | "lower-latin") => s.list = ListType::LowerAlpha, Some("upper-alpha" | "upper-latin") => s.list = ListType::UpperAlpha, Some("lower-roman") => s.list = ListType::LowerRoman, Some("upper-roman") => s.list = ListType::UpperRoman,
            Some("inside") => s.list_inside = true, Some("outside") => s.list_inside = false, _ => {} } },
        "list-style-position" => set!(list_inside, idr? == "inside"),
        "visibility" => set!(visible, idr? == "visible"),
        "border-collapse" => set!(collapse, idr? == "collapse"),
        "border-spacing" => set!(bspacing, pxlen(f0, cx)?),
        "user-select" | "-webkit-user-select" => set!(nosel, idr == Some("none")),
        "pointer-events" => set!(noev, idr == Some("none")),
        "cursor" => set!(pointer, match idr { Some("auto") => None, x => Some(x == Some("pointer")) }),
        "fill" => set!(fill, if idr == Some("none") { None } else { Some(color(f0, cur, cx)?) }),
        "stroke" => set!(stroke, if idr == Some("none") { None } else { Some(color(f0, cur, cx)?) }),
        "stroke-width" => set!(stroke_w, pxlen(f0, cx)?),
        "display" => s.display = match idr? {
            "none" => Display::None, "block" => Display::Block, "inline" => if p.len() > 1 { match ident(p[1]).as_deref() { Some("flex") => Display::InlineFlex, Some("grid") => Display::InlineGrid, _ => Display::InlineBlock } } else { Display::Inline }, "inline-block" => Display::InlineBlock, "flex" | "-webkit-flex" | "-webkit-box" => Display::Flex, "inline-flex" => Display::InlineFlex,
            "grid" => Display::Grid, "inline-grid" => Display::InlineGrid, "table" => Display::Table, "inline-table" => Display::InlineTable, "table-row" => Display::Row, "table-row-group" => Display::RowGroup, "table-header-group" => Display::HeadGroup, "table-footer-group" => Display::FootGroup,
            "table-cell" => Display::Cell, "table-caption" => Display::Caption, "table-column" | "table-column-group" => Display::Col, "list-item" => Display::ListItem, "contents" => Display::Contents, "flow-root" => Display::FlowRoot, _ => return None },
        "position" => set!(pos, match idr? { "static" => Position::Static, "relative" => Position::Relative, "absolute" => Position::Absolute, "fixed" => Position::Fixed, "sticky" | "-webkit-sticky" => Position::Sticky, _ => return None }),
        "float" => set!(float, match idr? { "left" | "inline-start" => Side::Left, "right" | "inline-end" => Side::Right, _ => Side::None }),
        "clear" => set!(clear, match idr? { "left" | "inline-start" => Side::Left, "right" | "inline-end" => Side::Right, "both" => Side::Both, _ => Side::None }),
        "width" | "inline-size" => set!(w, len(f0, cx)?), "height" | "block-size" => set!(h, len(f0, cx)?),
        "min-width" | "min-inline-size" => set!(minw, len(f0, cx)?), "min-height" | "min-block-size" => set!(minh, len(f0, cx)?),
        "max-width" | "max-inline-size" => set!(maxw, len(f0, cx)?), "max-height" | "max-block-size" => set!(maxh, len(f0, cx)?),
        "margin" => set!(m, four(p.iter().map(|t| len(t, cx)).collect::<Option<Vec<_>>>()?)?),
        "padding" => set!(p, four(p.iter().map(|t| len(t, cx)).collect::<Option<Vec<_>>>()?)?),
        "margin-inline" | "margin-block" | "padding-inline" | "padding-block" | "inset-inline" | "inset-block" => {
            let a = len(f0, cx)?; let b = match p.get(1) { Some(t) => len(t, cx)?, None => a.clone() };
            let (i, j) = if name.ends_with("inline") { (3, 1) } else { (0, 2) };
            let d = if name.starts_with('m') { &mut s.m } else if name.starts_with('p') { &mut s.p } else { &mut s.inset };
            d[i] = a; d[j] = b;
        }
        "inset" => set!(inset, four(p.iter().map(|t| len(t, cx)).collect::<Option<Vec<_>>>()?)?),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" | "border-inline-start" | "border-inline-end" | "border-block-start" | "border-block-end" | "border-inline" | "border-block" => {
            let (mut w, mut st, mut c) = (3.0, BStyle::None, None);
            for x in &p { if let Some(b) = ident(x).and_then(|i| bstyle(&i)) { st = b } else if let Some(v) = bwidth(x, cx) { w = v } else if let Some(v) = color(x, cur, cx) { c = Some(v) } }
            let ids: &[usize] = match &name[6..] { "" => &[0, 1, 2, 3], "-inline" => &[1, 3], "-block" => &[0, 2], x => &[side(&x[1..])?] };
            for &i in ids { s.bw[i] = w; s.bs[i] = st; s.bc[i] = c; }
        }
        "border-width" => set!(bw, four(p.iter().map(|t| bwidth(t, cx)).collect::<Option<Vec<_>>>()?)?),
        "border-style" => set!(bs, four(p.iter().map(|t| ident(t).and_then(|i| bstyle(&i))).collect::<Option<Vec<_>>>()?)?),
        "border-color" => set!(bc, four(p.iter().map(|t| color(t, cur, cx).map(Some)).collect::<Option<Vec<_>>>()?)?),
        "border-radius" => { let h = t.split(|t| *t == Tok::Delim('/')).next()?; set!(radius, four(parts(h).iter().map(|t| len(t, cx)).collect::<Option<Vec<_>>>()?)?) }
        "border-top-left-radius" | "border-start-start-radius" => s.radius[0] = len(f0, cx)?, "border-top-right-radius" | "border-start-end-radius" => s.radius[1] = len(f0, cx)?,
        "border-bottom-right-radius" | "border-end-end-radius" => s.radius[2] = len(f0, cx)?, "border-bottom-left-radius" | "border-end-start-radius" => s.radius[3] = len(f0, cx)?,
        "box-sizing" | "-moz-box-sizing" | "-webkit-box-sizing" => set!(border_box, idr? == "border-box"),
        "background" => {
            s.bg = CLEAR; s.bgi = vec![]; s.bg_size = BgSize::Auto; s.bg_pos = (L::Pct(0.0), L::Pct(0.0)); s.bg_rep = (true, true);
            for (k, l) in layers(t).iter().enumerate() {
                let mut sl = l.split(|t| *t == Tok::Delim('/'));
                let mut pos: Vec<&Tok> = vec![];
                for x in parts(sl.next()?) {
                    if let Some(i) = bg_image(x, cur, cx) { s.bgi.push(i); }
                    else if let Some(c) = color(x, cur, cx) { s.bg = c; }
                    else { match ident(x).as_deref() { Some("no-repeat") => if k == 0 { s.bg_rep = (false, false) }, Some("repeat-x") => if k == 0 { s.bg_rep = (true, false) }, Some("repeat-y") => if k == 0 { s.bg_rep = (false, true) }, Some("repeat" | "scroll" | "fixed" | "local" | "none" | "border-box" | "padding-box" | "content-box" | "text") => {}, _ => pos.push(x) } }
                }
                if k == 0 { if !pos.is_empty() { if let Some(p) = bg_pos(&pos, cx) { s.bg_pos = p; } }
                    if let Some(z) = sl.next() { let z = parts(z); let z: Vec<Tok> = z.iter().take(2).filter(|t| !matches!(ident(t).as_deref(), Some("no-repeat" | "repeat"))).map(|t| (*t).clone()).collect(); if z.is_empty() {} else { apply(s, parent, "background-size", &z.iter().flat_map(|t| [t.clone(), Tok::Ws]).collect::<Vec<_>>(), cx, fam); }
                        if l.iter().any(|t| matches!(t, Tok::Ident(i) if &**i == "no-repeat")) { s.bg_rep = (false, false); } } }
            }
        }
        "background-color" => set!(bg, color(f0, cur, cx)?),
        "background-image" => set!(bgi, layers(t).iter().filter_map(|l| bg_image(parts(l).first()?, cur, cx)).collect()),
        "background-size" => { let l = parts(layers(t)[0]); s.bg_size = match ident(l.first()?).as_deref() { Some("cover") => BgSize::Cover, Some("contain") => BgSize::Contain, _ => BgSize::Len(len(l[0], cx)?, l.get(1).and_then(|t| len(t, cx)).unwrap_or(L::Auto)) } }
        "background-position" => set!(bg_pos, bg_pos(&parts(layers(t)[0]), cx)?),
        "background-position-x" => s.bg_pos.0 = bg_pos(&[f0], cx)?.0, "background-position-y" => s.bg_pos.1 = match idr { Some("top") => L::Pct(0.0), Some("bottom") => L::Pct(100.0), Some("center") => L::Pct(50.0), _ => len(f0, cx)? },
        "background-repeat" => set!(bg_rep, match idr? { "no-repeat" => (false, false), "repeat-x" => (true, false), "repeat-y" => (false, true), _ => (true, true) }),
        "mask-image" | "-webkit-mask-image" | "mask" | "-webkit-mask" => s.mask = p.iter().find_map(|t| if let Tok::Url(u) = t { Some(u.clone()) } else { None }).or(if idr == Some("none") { None } else if p.iter().any(|t| matches!(t, Tok::Ident(i) if &**i == "content-box")) { Some("".into()) } else { s.mask.clone() }),
        "vertical-align" => set!(valign, match idr { Some("baseline") => VAlign::Baseline, Some("top") => VAlign::Top, Some("middle") => VAlign::Middle, Some("bottom") => VAlign::Bottom, Some("sub") => VAlign::Sub, Some("super") => VAlign::Super, Some("text-top") => VAlign::TextTop, Some("text-bottom") => VAlign::TextBottom, Some(_) => return None, None => VAlign::Px(len(f0, cx)?.px(Some(s.line_height().unwrap_or(cx.fs * 1.3)))?) }),
        "overflow" => { s.ofx = overflow(f0)?; s.ofy = p.get(1).and_then(|t| overflow(t)).unwrap_or(s.ofx); }
        "overflow-x" => set!(ofx, overflow(f0)?), "overflow-y" => set!(ofy, overflow(f0)?),
        "text-overflow" => set!(ellipsis, idr? == "ellipsis"),
        "-webkit-line-clamp" | "line-clamp" => set!(clamp, num(f0, cx).unwrap_or(0.0) as u32),
        "opacity" => set!(opacity, match f0 { Tok::Pct(p) => p / 100.0, t => num(t, cx)? }.clamp(0.0, 1.0)),
        "z-index" => set!(z, num(f0, cx).map(|n| n as i32)),
        "flex-direction" => { s.fdir_col = idr?.starts_with("column"); s.frev = idr?.ends_with("reverse"); }
        "flex-wrap" => set!(fwrap, idr? != "nowrap"),
        "flex-flow" => for x in &p { let i = ident(x)?; if i.contains("wrap") { s.fwrap = i != "nowrap" } else { s.fdir_col = i.starts_with("column"); s.frev = i.ends_with("reverse"); } },
        "flex-grow" => set!(grow, num(f0, cx)?.max(0.0)), "flex-shrink" => set!(shrink, num(f0, cx)?.max(0.0)), "flex-basis" => set!(basis, if idr == Some("content") { L::MaxC } else { len(f0, cx)? }), "order" => set!(order, num(f0, cx)? as i32),
        "flex" => match idr {
            Some("none") => { s.grow = 0.0; s.shrink = 0.0; s.basis = L::Auto; } Some("auto") if p.len() == 1 => { s.grow = 1.0; s.shrink = 1.0; s.basis = L::Auto; }
            _ => { let mut n = 0; s.grow = 1.0; s.shrink = 1.0; s.basis = L::Px(0.0); for x in &p { match x { Tok::Num(v) if n < 2 => { if n == 0 { s.grow = *v } else { s.shrink = *v } n += 1; } x => s.basis = len(x, cx)? } } if s.basis == L::Px(0.0) { s.basis = L::Pct(0.0); } }
        },
        "justify-content" => set!(jc, p.iter().rev().find_map(|t| al(t))?), "align-items" => set!(ai, p.iter().rev().find_map(|t| al(t))?), "align-self" => set!(aself, p.iter().rev().find_map(|t| al(t))?), "align-content" => set!(ac, al(f0)?), "justify-items" => set!(ji, p.iter().rev().find_map(|t| al(t))?), "justify-self" => set!(jself, al(f0)?),
        "place-items" => { s.ai = al(f0)?; s.ji = p.get(1).and_then(|t| al(t)).unwrap_or(s.ai); } "place-content" => { s.ac = al(f0)?; s.jc = p.get(1).and_then(|t| al(t)).unwrap_or(s.ac); } "place-self" => { s.aself = al(f0)?; s.jself = p.get(1).and_then(|t| al(t)).unwrap_or(s.aself); }
        "gap" | "grid-gap" => { let a = len(f0, cx)?; s.gap = (a.clone(), p.get(1).and_then(|t| len(t, cx)).unwrap_or(a)); }
        "row-gap" | "grid-row-gap" => s.gap.0 = len(f0, cx)?, "column-gap" | "grid-column-gap" => s.gap.1 = len(f0, cx)?,
        "grid-template-columns" => set!(cols, Rc::new(template(t, cx)?)), "grid-template-rows" => set!(rows, Rc::new(template(t, cx)?)),
        "grid-template-areas" => set!(areas, Rc::new(p.iter().filter_map(|t| if let Tok::Str(s) = t { Some(s.split_whitespace().map(Rc::from).collect()) } else { None }).collect())),
        "grid-template" | "grid" => {
            let mut h = t.split(|t| *t == Tok::Delim('/'));
            let (a, b) = (h.next()?, h.next());
            if a.iter().any(|t| matches!(t, Tok::Str(_))) {
                s.areas = Rc::new(a.iter().filter_map(|t| if let Tok::Str(s) = t { Some(s.split_whitespace().map(Rc::from).collect()) } else { None }).collect());
                let mut rows = Template::default();
                let mut seen = false;
                for x in parts(a) { match x { Tok::Str(_) => { if seen { rows.tracks.push(Track::Auto); } seen = true; } Tok::Block(..) => {} x => { if let Some(t) = track(x, cx) { rows.tracks.push(t); seen = false; } } } }
                s.rows = Rc::new(rows);
            } else if idr != Some("auto-flow") { s.rows = Rc::new(template(a, cx)?); }
            if let Some(b) = b { s.cols = Rc::new(template(b, cx)?); }
        }
        "grid-auto-flow" => for x in &p { match ident(x).as_deref() { Some("column") => s.gflow_col = true, Some("row") => s.gflow_col = false, Some("dense") => s.dense = true, _ => {} } },
        "grid-auto-columns" => set!(acols, p.iter().filter_map(|t| track(t, cx)).collect()), "grid-auto-rows" => set!(arows, p.iter().filter_map(|t| track(t, cx)).collect()),
        "grid-column" => set!(gc, gpair(t)?), "grid-row" => set!(gr, gpair(t)?),
        "grid-column-start" => s.gc.0 = gline(t)?, "grid-column-end" => s.gc.1 = gline(t)?, "grid-row-start" => s.gr.0 = gline(t)?, "grid-row-end" => s.gr.1 = gline(t)?,
        "grid-area" => {
            let v: Vec<GLine> = t.split(|t| *t == Tok::Delim('/')).map(gline).collect::<Option<_>>()?;
            let g = |i: usize, j: usize| v.get(i).cloned().unwrap_or(match v.get(j) { Some(GLine::Name(n)) => GLine::Name(n.clone()), _ => GLine::Auto });
            s.gr = (v[0].clone(), g(2, 0)); s.gc = (g(1, 0), if v.len() > 3 { v[3].clone() } else { g(1, 0) });
        }
        "transform" | "-webkit-transform" => {
            if idr == Some("none") { s.tr = None; return Some(()); }
            let (mut x, mut y, mut m) = (L::Px(0.0), L::Px(0.0), SAME); let mut any = false;
            for t in &p { if let Tok::Func(f, a) = t {
                let l = layers(a); let v: Vec<Tok> = l.iter().filter_map(|v| parts(v).first().map(|t| (*t).clone())).collect(); any = true;
                let g = |i: usize| v.get(i).and_then(|t| len(t, cx)); let n = |i: usize| v.get(i).and_then(|t| if let Tok::Pct(p) = t { Some(p / 100.0) } else { num(t, cx) }); let w = |i: usize| v.get(i).and_then(|t| angle(t, cx));
                let zero = || L::Px(0.0); let mut go = |tx: L, ty: L, m: &Lin| { let [a, b, c, d] = m.mat(); x = sum(&sum(&x, 1.0, &tx, a), 1.0, &ty, c); y = sum(&sum(&y, 1.0, &tx, b), 1.0, &ty, d); };
                m = m.then(match &*f.to_ascii_lowercase() {
                    "translate" | "translate3d" => { go(g(0)?, g(1).unwrap_or_else(zero), &m); SAME } "translatex" => { go(g(0)?, zero(), &m); SAME } "translatey" => { go(zero(), g(0)?, &m); SAME }
                    "scale" | "scale3d" => { let k = n(0)?; Lin { x: k, y: n(1).unwrap_or(k), ..SAME } } "scalex" => Lin { x: n(0)?, ..SAME }, "scaley" => Lin { y: n(0)?, ..SAME },
                    "rotate" | "rotatez" => Lin { rot: w(0)?, ..SAME }, "rotate3d" => { let (i, j, a) = (n(0)?, n(1)?, w(3)?); if i == 0.0 && j == 0.0 { Lin { rot: a * n(2)?.signum(), ..SAME } } else if i == 0.0 { Lin { x: a.cos(), ..SAME } } else if j == 0.0 { Lin { y: a.cos(), ..SAME } } else { SAME } }
                    "rotatex" => Lin { y: w(0)?.cos(), ..SAME }, "rotatey" => Lin { x: w(0)?.cos(), ..SAME }, "skewx" => Lin { skew: w(0)?.tan(), ..SAME }, "skewy" => Lin::of([1.0, w(0)?.tan(), 0.0, 1.0]), "skew" => Lin::of([1.0, w(1).unwrap_or(0.0).tan(), w(0)?.tan(), 1.0]),
                    "matrix" => { go(L::Px(n(4)?), L::Px(n(5)?), &m); Lin::of([n(0)?, n(1)?, n(2)?, n(3)?]) } "matrix3d" => { go(L::Px(n(12)?), L::Px(n(13)?), &m); Lin::of([n(0)?, n(1)?, n(4)?, n(5)?]) }
                    _ => SAME });
            } }
            if !any { return None; } s.tr = Some((x, y, m));
        }
        "translate" => { let (x, y) = if idr == Some("none") { (L::Px(0.0), L::Px(0.0)) } else { (len(f0, cx)?, p.get(1).and_then(|t| len(t, cx)).unwrap_or(L::Px(0.0))) }; if idr != Some("none") || s.tr.is_some() { s.tr = Some((x, y, s.tr.as_ref().map(|t| t.2).unwrap_or(SAME))); } }
        "scale" | "rotate" => {
            if idr == Some("none") && s.tr.is_none() { return Some(()); } let k = |i: usize| p.get(i).and_then(|t| if let Tok::Pct(p) = t { Some(p / 100.0) } else { num(t, cx) }); let old = s.tr.take().unwrap_or((L::Px(0.0), L::Px(0.0), SAME));
            s.tr = Some((old.0, old.1, if name == "rotate" { Lin { rot: if idr == Some("none") { 0.0 } else { angle(p.last()?, cx)? }, ..old.2 } } else { let x = if idr == Some("none") { 1.0 } else { k(0)? }; Lin { x, y: k(1).unwrap_or(x), ..old.2 } }));
        }
        "transform-origin" | "-webkit-transform-origin" => {
            let one = |t: &Tok| match t { Tok::Ident(i) => Some(match &**i { "left" | "top" => L::Pct(0.0), "right" | "bottom" => L::Pct(100.0), "center" => L::Pct(50.0), _ => return None }), t => len(t, cx) };
            let up = |t: &Tok| matches!(t, Tok::Ident(i) if matches!(&**i, "top" | "bottom")); let side = |t: &Tok| matches!(t, Tok::Ident(i) if matches!(&**i, "left" | "right"));
            let a = one(f0)?; s.origin = Some(match p.get(1) { None if up(f0) => (L::Pct(50.0), a), None => (a, L::Pct(50.0)), Some(t) if up(f0) || side(t) => (one(t)?, a), Some(t) => (a, one(t)?) });
        }
        "box-shadow" => {
            s.shadow = vec![];
            for l in layers(t) {
                let q = parts(l);
                let ls: Vec<f32> = q.iter().filter(|t| matches!(t, Tok::Num(_) | Tok::Dim(..))).filter_map(|t| pxlen(t, cx)).collect();
                if ls.len() < 2 { continue; }
                s.shadow.push(Shadow { x: ls[0], y: ls[1], blur: ls.get(2).copied().unwrap_or(0.0).max(0.0), spread: ls.get(3).copied().unwrap_or(0.0), color: q.iter().find_map(|t| color(t, cur, cx)).unwrap_or(cur), inset: q.iter().any(|t| ident(t).as_deref() == Some("inset")) });
            }
        }
        "content" => set!(content, if matches!(idr, Some("none" | "normal")) { None } else { Some(t.into()) }),
        "object-fit" => set!(fit, match idr? { "contain" => Fit::Contain, "cover" => Fit::Cover, "none" => Fit::None, "scale-down" => Fit::ScaleDown, _ => Fit::Fill }),
        "aspect-ratio" => { let n: Vec<f32> = p.iter().filter_map(|t| num(t, cx)).collect(); s.ratio = match n[..] { [a] if a > 0.0 => Some(a), [a, b] if a > 0.0 && b > 0.0 => Some(a / b), _ => None }; s.hard = s.ratio.is_some() && !p.iter().any(|t| matches!(t, Tok::Ident(i) if i.eq_ignore_ascii_case("auto"))); }
        "table-layout" => set!(fixed_table, idr? == "fixed"),
        "clip" => set!(hidden_clip, matches!(f0, Tok::Func(_, a) if a.iter().all(|t| matches!(t, Tok::Ws | Tok::Comma | Tok::Num(_) | Tok::Dim(..)) && !matches!(t, Tok::Num(n) | Tok::Dim(n, _) if *n > 1.0)))),
        "clip-path" => { s.cut = None; if let Tok::Func(f, a) = f0 { if &**f == "inset" {
            let v: Vec<&Tok> = a.iter().filter(|t| !matches!(t, Tok::Ws)).collect(); let at = v.iter().position(|t| ident(t).as_deref() == Some("round")).unwrap_or(v.len());
            if let Some(l) = v[..at].iter().map(|t| len(t, cx)).collect::<Option<Vec<_>>>().and_then(four) { s.cut = Some(Box::new((l, v.get(at + 1).and_then(|t| pxlen(t, cx)).unwrap_or(0.0)))); }
        } }
        set!(hidden_clip, match f0 { Tok::Func(f, a) if &**f == "inset" => matches!(a.first(), Some(Tok::Pct(p)) if *p >= 50.0), Tok::Func(f, a) if &**f == "polygon" => flat(a), Tok::Func(f, a) if &**f == "circle" => matches!(a.first(), Some(Tok::Num(v) | Tok::Dim(v, _) | Tok::Pct(v)) if *v == 0.0), _ => false }) }
        "scrollbar-width" => set!(nobar, idr == Some("none")),
        "color-scheme" => if cx.env.dark && p.iter().any(|t| ident(t).as_deref() == Some("dark")) && s.color == BLACK { s.color = 0xe8e8e8ff },
        "column-count" | "columns" => set!(columns, p.iter().find_map(|t| if let Tok::Num(n) = t { Some(*n as u32) } else { None }).unwrap_or(0)),
        _ => {
            if let Some(i) = side(name.strip_prefix("inset-").unwrap_or(name)) { s.inset[i] = len(f0, cx)?; }
            else if let Some(i) = name.strip_prefix("margin-").and_then(side) { s.m[i] = len(f0, cx)?; }
            else if let Some(i) = name.strip_prefix("padding-").and_then(side) { s.p[i] = len(f0, cx)?; }
            else if let Some(r) = name.strip_prefix("border-") {
                let (sd, what) = r.rsplit_once('-')?;
                let i = side(sd)?;
                match what { "width" => s.bw[i] = bwidth(f0, cx)?, "style" => s.bs[i] = bstyle(idr?)?, "color" => s.bc[i] = Some(color(f0, cur, cx)?), _ => return None }
            } else { return None; }
        }
    }
    Some(())
}

const UA: &str = include_str!("ua.css");

struct Entry { /// номер условия @media в Styler::on
    gate: u32, above: Bloom, sel: Selector, decls: Rc<[Decl]>, key: (u8, u32, u32, u32) }
#[derive(Default)]
pub struct Index { attr: HashMap<Box<str>, Vec<u32>>, id: HashMap<Box<str>, Vec<u32>>, class: HashMap<Box<str>, Vec<u32>>, tag: HashMap<Box<str>, Vec<u32>>, any: Vec<u32> }
impl Index {
    fn put(&mut self, c: &crate::css::Compound, i: u32) {
        if let Some(x) = &c.id { self.id.entry(x.clone()).or_default().push(i); }
        else if let Some(x) = c.classes.first() { self.class.entry(x.clone()).or_default().push(i); }
        else if let Some(x) = &c.tag { self.tag.entry(x.clone()).or_default().push(i); }
        else if let Some(x) = c.needs() { self.attr.entry(x.into()).or_default().push(i); }
        else { self.any.push(i); }
    }
    fn near(&self, d: &Dom, n: Id) -> Vec<u32> {
        let Data::Element { tag, id, classes, attrs } = &d.node(n).data else { return vec![] };
        let mut v: Vec<u32> = self.any.clone();
        if let Some(x) = self.id.get(id) { v.extend(x); }
        for c in classes { if let Some(x) = self.class.get(c) { v.extend(x); } }
        if let Some(x) = self.tag.get(tag) { v.extend(x); }
        if !self.attr.is_empty() { for (k, _) in attrs { if let Some(x) = self.attr.get(k) { v.extend(x); } } }
        v
    }
}

#[derive(Clone)]
pub struct Styles { pub node: Vec<Option<Rc<Style>>>, pub before: HashMap<Id, Rc<Style>>, pub after: HashMap<Id, Rc<Style>>, /// ::placeholder полей ввода
    pub hint: HashMap<Id, Rc<Style>> }

pub struct Styler { /// выполнены ли условия @media; первое — всегда
    on: Vec<bool>, conds: Vec<Vec<(String, Option<usize>)>>, /// все @keyframes с номером их условия
    films: Vec<(Rc<str>, u32, Rc<crate::anim::Frames>)>, entries: Vec<Entry>, ix: Index, pub env: Env, layers: Vec<String>, /// на что смотрят :hover, :active, :focus: элемент, кого касается, имя цели, номер правила (u32::MAX — особое)
    live: [Vec<(crate::css::Compound, u8, u32, u32)>; 3], pub sens: Sens, /// правила :host, ::slotted и ::part
    host: Vec<u32>, slotted: Vec<u32>, part: Vec<u32>, pub frames: HashMap<Rc<str>, Rc<crate::anim::Frames>> }

impl Styler {
    pub fn new(env: Env) -> Styler {
        thread_local!(static UA_SHEET: Rc<Sheet> = Rc::new(Sheet::parse(UA)));
        let mut s = Styler { on: vec![true], conds: vec![], films: vec![], entries: vec![], ix: Default::default(), env, layers: vec![], live: Default::default(), sens: Default::default(), host: vec![], slotted: vec![], part: vec![], frames: HashMap::new() };
        UA_SHEET.with(|u| s.add(u, 0));
        s
    }
    pub fn add(&mut self, sh: &Sheet, origin: u8) {
        let mf = sh.media_flags(&self.env); let base = self.on.len() as u32; if !mf.is_empty() { self.on.extend(&mf); self.conds.push(sh.media.clone()); }
        let map: Vec<u32> = sh.layers.iter().map(|n| { if !n.is_empty() { if let Some(i) = self.layers.iter().position(|l| l == n) { return i as u32; } } self.layers.push(n.clone()); self.layers.len() as u32 - 1 }).collect();
        for (n, m, l) in &sh.frames { self.films.push((n.clone(), m.map_or(0, |m| base + m as u32), l.clone())); if m.is_none_or(|m| mf[m]) { self.frames.insert(n.clone(), l.clone()); } }
        // Условие не про размер окна (печать, тема) при этом окружении уже не изменится: невыполненные правила не нужны вовсе
        let mut size: Vec<bool> = vec![]; for (q, p) in &sh.media { let q = q.to_ascii_lowercase(); size.push(["width", "height", "orientation", "aspect", "size"].iter().any(|x| q.contains(x)) || p.is_some_and(|p| size[p])); }
        for r in &sh.rules {
            if r.media.is_some_and(|m| !mf[m] && !size[m]) { continue; }
            let layer = if r.layer == 0 { u32::MAX } else { map[r.layer as usize - 1] };
            for sel in &r.sels {
                self.sens.aim = if sel.parts.iter().any(|p| matches!(p.0, Comb::Slot | Comb::Part)) { 0 } else { sel.parts[0].1.aim() }; for k in 0..3 { let mut l = vec![]; sel.live(k as u8, 0, &mut l); let a = self.sens.aim; let e = if sel.parts[0].1.host() || sel.parts.iter().any(|p| matches!(p.0, Comb::Slot | Comb::Part)) { u32::MAX } else { self.entries.len() as u32 }; self.live[k].extend(l.into_iter().map(|(c, f)| (c, f, a, e))); } sel.names(0, false, &mut self.sens);
                let i = self.entries.len() as u32;
                let c = &sel.parts[0].1;
                if c.host() { self.host.push(i); } else if sel.parts.get(1).is_some_and(|p| p.0 == crate::css::Comb::Slot) { self.slotted.push(i); } else if sel.parts.get(1).is_some_and(|p| p.0 == crate::css::Comb::Part) { self.part.push(i); }
                else { self.ix.put(c, i); }
                self.entries.push(Entry { gate: r.media.map_or(0, |m| base + m as u32), above: sel.above(), key: (origin, layer, sel.spec, i), sel: sel.clone(), decls: r.decls.clone() });
            }
        }
    }
    /// Другой размер окна. Возвращает правила, которые из-за @media включились или выключились; None — проще собрать всё заново
    pub fn resize(&mut self, env: Env) -> Option<Index> {
        let mut on = vec![true]; for c in &self.conds { on.extend(crate::css::flags(c, &env)); } self.env = env; let mut ix = Index::default(); if on == self.on { return Some(ix); }
        let flip: Vec<bool> = on.iter().zip(&self.on).map(|(a, b)| a != b).collect(); self.on = on; if self.films.iter().any(|f| flip[f.1 as usize]) { self.frames = self.films.iter().filter(|f| self.on[f.1 as usize]).map(|f| (f.0.clone(), f.2.clone())).collect(); } let odd: std::collections::HashSet<u32> = self.host.iter().chain(&self.slotted).chain(&self.part).copied().collect();
        for (i, e) in self.entries.iter().enumerate() { if flip[e.gate as usize] { if odd.contains(&(i as u32)) { return None; } ix.put(&e.sel.parts[0].1, i as u32); } } Some(ix)
    }
    pub fn hovers(&self) -> bool { !self.live[0].is_empty() }
    fn candidates(&self, d: &Dom, n: Id, up: &Bloom) -> Vec<u32> {
        let mut v = self.ix.near(d, n);
        v.retain(|&i| { let e = &self.entries[i as usize]; self.on[e.gate as usize] && (0..4).all(|k| e.above[k] & !up[k] == 0) && e.sel.matches(d, n) });
        v.sort_by_key(|&i| self.entries[i as usize].key);
        v.dedup();
        v
    }
    pub fn compute(&self, d: &Dom, fam: FamilyResolver) -> Styles { compute(std::slice::from_ref(self), &HashMap::new(), d, fam) }
    fn build(&self, all: &[Styler], ps: &Style, rules: &[u32], hints: &[Decl], inline: &[Decl], rootfs: f32, is_root: bool, fam: FamilyResolver) -> Style {
        let mut s = Style::inherit(ps); VP.set(false);
        // Порядок: UA, атрибуты, авторские, инлайн; затем то же для !important.
        let ua = rules.iter().take_while(|&&i| at(all, i).key.0 == 0).count();
        let mut ds: Vec<&Decl> = Vec::with_capacity(64);
        for imp in [false, true] {
            ds.extend(rules[..ua].iter().flat_map(|&i| at(all, i).decls.iter()).filter(|d| d.important == imp));
            ds.extend(hints.iter().filter(|d| d.important == imp));
            ds.extend(rules[ua..].iter().flat_map(|&i| at(all, i).decls.iter()).filter(|d| d.important == imp));
            ds.extend(inline.iter().filter(|d| d.important == imp));
        }
        // Из нескольких объявлений одной переменной действует только последнее
        let mut custom: Vec<&&Decl> = ds.iter().filter(|d| d.name.starts_with("--")).collect();
        if custom.len() > 1 && custom.iter().any(|d| d.has_var) { let mut seen: std::collections::HashSet<&str> = Default::default(); custom.reverse(); custom.retain(|d| seen.insert(&d.name)); custom.reverse(); }
        // Повторное объявление тех же значений (правила вида *{--x:…}) не создаёт новую таблицу
        let same = custom.iter().all(|d| !d.has_var && s.vars.get(&d.name).is_some_and(|v| Rc::ptr_eq(v, &d.val) || v == &d.val));
        let key = || (Rc::as_ptr(&s.vars) as usize, custom.iter().map(|d| (Rc::as_ptr(&d.name) as *const u8 as usize, Rc::as_ptr(&d.val) as *const u8 as usize)).collect::<Vec<_>>());
        if same {} else if let Some(v) = VARS.with(|m| m.borrow().get(&key()).map(|e| e.2.clone())) { s.vars = v; } else {
            let k = key(); let old = s.vars.clone(); let mut m = (*s.vars).clone();
            for d in &custom { m.insert(d.name.clone(), d.val.clone()); }
            let mut res = vec![];
            for d in custom.iter().filter(|d| d.has_var) { res.push((d.name.clone(), subst(&d.val, &m, 0, &mut 20_000))); }
            for (k, v) in res { match v { Some(v) => { m.insert(k, v.into()); } None => { m.remove(&k); } } }
            m.shrink_to_fit(); s.vars = Rc::new(m); VARS.with(|c| c.borrow_mut().insert(k, (old, custom.iter().map(|d| (d.name.clone(), d.val.clone())).collect(), s.vars.clone())));
        }
        let mut cx = Cx { fs: ps.fs, root: if is_root { 16.0 } else { rootfs }, env: self.env };
        let vars = s.vars.clone(); let mut plain: Option<Style> = None;
        for pass in 0..2 {
            for d in &ds {
                if d.name.starts_with("--") { continue; }
                let early = matches!(&*d.name, "color-scheme" | "font-size" | "font" | "font-style" | "color" | "font-weight" | "font-family" | "all");
                if early != (pass == 0) { continue; }
                // revert возвращает значение из таблицы браузера
                if matches!(&d.val[..], [Tok::Ident(i)] if i.eq_ignore_ascii_case("revert")) && rules[..ua].iter().all(|&i| !at(all, i).decls.iter().any(|x| std::ptr::eq(x, *d))) {
                    let src = plain.get_or_insert_with(|| { let mut t = Style::inherit(ps); for x in rules[..ua].iter().flat_map(|&i| at(all, i).decls.iter()) { if !x.has_var { apply(&mut t, ps, &x.name, &x.val, &cx, fam); } } t });
                    if &*d.name == "all" { let v = s.vars.clone(); s = src.clone(); s.vars = v; } else { copy(&mut s, src, &d.name); } continue;
                }
                if d.has_var { if let Some(v) = subst(&d.val, &vars, 0, &mut 20_000) { apply(&mut s, ps, &d.name, &v, &cx, fam); } }
                else { apply(&mut s, ps, &d.name, &d.val, &cx, fam); }
            }
            cx.fs = s.fs;
            if is_root { cx.root = s.fs; }
        }
        // Подчёркивание ссылки не переходит на вынесенные из строки блоки: значки, плашки
        if !s.deco_own && s.deco != 0 && (matches!(s.pos, Position::Absolute | Position::Fixed) || s.float != Side::None || matches!(s.display, Display::InlineBlock | Display::InlineFlex | Display::InlineGrid)) { s.deco = 0; }
        s.vp = VP.get(); s
    }
}

/// Стиль узла в кадре @keyframes
pub fn frame(base: &Style, l: &[Decl], root: f32, env: Env, fam: FamilyResolver) -> Style {
    let mut s = base.clone(); let mut cx = Cx { fs: base.fs, root, env }; for first in [true, false] { for d in l { if (&*d.name == "font-size") != first { continue; } if d.has_var { if let Some(v) = subst(&d.val, &base.vars, 0, &mut 20_000) { apply(&mut s, base, &d.name, &v, &cx, fam); } } else { apply(&mut s, base, &d.name, &d.val, &cx, fam); } } cx.fs = s.fs; } s
}
/// Меняет цепочку наведения, нажатия или фокуса; true — от неё зависит чей-то вид
pub fn turn(all: &[Styler], d: &mut Dom, k: usize, new: Vec<Id>) -> bool {
    if d.chain[k] == new { return false; }
    let old = std::mem::take(&mut d.chain[k]);
    let first = old.first() != new.first();
    let moved: Vec<Id> = old.iter().filter(|x| !new.contains(x)).chain(new.iter().filter(|x| !old.contains(x))).chain(if first { old.first() } else { None }).chain(if first { new.first() } else { None }).copied().filter(|&n| (n as usize) < d.nodes.len()).collect();
    // :focus проверяет первый узел цепочки, поэтому примеряем оба состояния. hit — правила, где на тронутом узле стоит :hover, и сами узлы
    let mut hit: Vec<(Id, u8, u32, usize, u32)> = vec![]; let mut odd: Vec<(Id, u8, Vec<u32>)> = vec![];
    for c in [&old, &new] { d.chain[k] = c.clone(); for &n in &moved { for (g, s) in all.iter().enumerate() { for (x, at, to, e) in &s.live[k] { if x.matches(d, n) { let h = (n, *at, *to, g, *e); if !hit.contains(&h) { hit.push(h); } } } } } }
    if hit.is_empty() { d.chain[k] = new; return false; }
    // Особые правила (:host, ::slotted, :has) — по старинке: вся ветка или нужные имена в ней
    hit.retain(|h| { if h.4 != u32::MAX { return true; } match odd.iter_mut().find(|o| o.0 == h.0) { Some(o) => { o.1 |= h.1; if h.1 & 2 != 0 { o.2.push(h.2); } } None => odd.push((h.0, h.1, if h.1 & 2 != 0 { vec![h.2] } else { vec![] })) } false });
    // Остальные проверяются точно: чей ответ правила стал другим
    let mut test: Vec<(usize, u32, u32)> = hit.iter().map(|h| (h.3, h.4, h.2)).collect(); test.sort_unstable(); test.dedup(); let mut sure: Vec<Id> = moved.clone(); let mut roots: Vec<Id> = vec![];
    for h in &hit { if h.1 & 1 != 0 { roots.push(d.parent(h.0).unwrap_or(h.0)); } else if h.1 & 2 != 0 { roots.push(h.0); } } roots.sort_unstable(); roots.dedup();
    let top: Vec<Id> = roots.iter().copied().filter(|&r| d.line(Some(r)).iter().skip(1).all(|p| roots.binary_search(p).is_err())).collect(); let mut names: Vec<u32> = test.iter().map(|t| t.2).collect(); names.sort_unstable(); names.dedup();
    for r in top { d.aimed(r, &names, &mut sure); } sure.sort_unstable(); sure.dedup();
    let look = |d: &Dom| -> Vec<bool> { sure.iter().flat_map(|&n| test.iter().map(move |t| (n, t))).map(|(n, t)| (t.2 == 0 || d.named(n, &[t.2])) && all[t.0].entries[t.1 as usize].sel.matches(d, n)).collect() };
    d.chain[k] = old; let was = look(d); d.chain[k] = new; let now = look(d); let w = test.len(); let l: Vec<Id> = sure.iter().enumerate().filter(|(i, _)| was[i * w..(i + 1) * w] != now[i * w..(i + 1) * w]).map(|x| *x.1).collect();
    let s = d.sens.borrow().clone(); let state = [mark(4, "state")]; let mut any = !l.is_empty(); for n in l { d.mark(n, STATE); }
    for (n, f, a) in &odd { any = true; d.alter_at(*n, &state, &s, f & 1 != 0, STATE, a); } if s.has.contains(&state[0]) { for n in moved { any = true; d.asked(n, &state, &s); } } any
}
type VarKey = (usize, Vec<(usize, usize)>); type VarVal = (Rc<HashMap<Rc<str>, Rc<[Tok]>>>, Vec<(Rc<str>, Rc<[Tok]>)>, Rc<HashMap<Rc<str>, Rc<[Tok]>>>);
thread_local! { /// Готовые таблицы переменных на время одного прохода: ключ — адреса, поэтому запись держит их владельцев
    static VARS: RefCell<HashMap<VarKey, VarVal>> = RefCell::new(HashMap::new()); }
struct Forget; impl Drop for Forget { fn drop(&mut self) { VARS.with(|m| *m.borrow_mut() = HashMap::new()); } }
/// Правило по общему номеру: старшие биты — набор таблиц, младшие — место в нём
const SET: u32 = 20;
fn at(all: &[Styler], i: u32) -> &Entry { &all[(i >> SET) as usize].entries[(i & ((1 << SET) - 1)) as usize] }
/// Стили всех узлов. all[0] — таблицы документа, остальные — теневых деревьев; of — какой набор у какого корня
pub fn compute(all: &[Styler], of: &HashMap<Id, usize>, d: &Dom, fam: FamilyResolver) -> Styles {
    let mut out = Styles { node: vec![None; d.nodes.len()], before: HashMap::new(), after: HashMap::new(), hint: HashMap::new() }; let root = Rc::new(Style::initial());
    run(all, of, d, fam, &mut out, d.children(0).iter().rev().map(|&c| (c, root.clone(), 0, [0; 4])).collect(), 16.0, false); out
}
/// Можно ли добавить или убрать таблицу, пересчитав лишь узлы под её правилами
pub fn simple(sh: &Sheet) -> bool { sh.layers.is_empty() && sh.faces.is_empty() && sh.rules.iter().flat_map(|r| &r.sels).all(|s| !s.parts[0].1.host() && s.parts.iter().all(|p| !matches!(p.0, Comb::Slot | Comb::Part))) }
/// Узлы документа, на которых стоит хоть одно правило из этих таблиц
pub fn touched(sheets: &[Rc<Sheet>], env: Env, d: &Dom, s: &Styles) -> Vec<(Id, u8)> {
    let _p = crate::perf("стили от таблиц"); let mut t = Styler { on: vec![true], conds: vec![], films: vec![], entries: vec![], ix: Default::default(), env, layers: vec![], live: Default::default(), sens: Default::default(), host: vec![], slotted: vec![], part: vec![], frames: HashMap::new() }; for x in sheets { t.add(x, 1); }
    let deep = !d.hosts.is_empty(); s.node.iter().enumerate().filter(|(n, x)| x.is_some() && *n < d.nodes.len()).map(|x| x.0 as Id).filter(|&n| d.is_element(n) && (!deep || d.root_of(n) == 0) && t.ix.near(d, n).iter().any(|&i| { let e = &t.entries[i as usize]; t.on[e.gate as usize] && e.sel.matches(d, n) })).map(|n| (n, OWN)).collect()
}
/// Узлы, вид которых зависит от размера окна: единицы vw и vh, переключившиеся @media
pub fn sized(all: &[Styler], of: &HashMap<Id, usize>, d: &Dom, s: &Styles, flips: &[Vec<Index>]) -> Vec<(Id, u8)> {
    let _p = crate::perf("стили от размера"); let vp = |m: &HashMap<Id, Rc<Style>>, n: &Id| m.get(n).is_some_and(|s| s.vp); let deep = !d.hosts.is_empty();
    s.node.iter().enumerate().filter_map(|(n, x)| Some((n as Id, x.as_ref()?))).filter(|(n, x)| x.vp || vp(&s.before, n) || vp(&s.after, n) || vp(&s.hint, n) || { let g = if deep { of.get(&d.root_of(*n)).copied().unwrap_or(0) } else { 0 }; flips.iter().any(|f| f.get(g).is_some_and(|ix| ix.near(d, *n).iter().any(|&i| all[g].entries[i as usize].sel.matches(d, *n)))) }).map(|x| (x.0, OWN)).collect()
}
/// Пересчитывает только изменившиеся ветки; None — проще заново всё
pub fn patch(all: &[Styler], of: &HashMap<Id, usize>, d: &Dom, fam: FamilyResolver, mut out: Styles, roots: Vec<(Id, u8)>) -> Option<(Styles, bool)> {
    if roots.len() > 2000 { return None; } let _p = crate::perf("стили частично"); let html = d.children(0).iter().copied().find(|&c| d.is_element(c))?; let fs = out.node.get(html as usize)?.as_ref()?.fs; out.node.resize(d.nodes.len(), None);
    // Сверху вниз: если у предка пересчитана вся ветка, до потомка очередь уже дошла
    let mut l: Vec<(Vec<Id>, u8)> = vec![]; for (r, k) in roots { if r == 0 { return None; } if !d.is_element(r) || !d.live(r) { continue; } l.push((d.line(Some(r)), k)); } l.sort_by_key(|x| x.0.len());
    let mut set: std::collections::HashSet<Id> = Default::default(); let (mut wide, mut any) = (false, false);
    for (l, k) in l { let r = l[0];
        if l.last() != Some(&html) { continue; } if l.len() < 2 && k == DEEP { return None; } if l[1..].iter().any(|x| set.contains(x)) { continue; }
        let ps = if l.len() < 2 { Rc::new(Style::initial()) } else { let Some(ps) = out.node[l[1] as usize].clone().filter(|s| s.display != Display::None) else { continue }; ps }; let mut b = [0; 4]; for &x in &l[1..] { stamp(d, x, &mut b); }
        let (down, new) = run(all, of, d, fam, &mut out, vec![(r, ps, if d.hosts.is_empty() { 0 } else { of.get(&d.root_of(r)).copied().unwrap_or(0) }, b)], fs, k != DEEP); any |= new; if down { if l.len() < 2 && out.node[r as usize].as_ref().is_none_or(|s| s.fs != fs) { return None; } set.insert(r); wide = true; }
    }
    if !wide { return Some((out, any)); }
    // Убираем стили пропавших и спрятанных узлов
    let mut seen = vec![false; d.nodes.len()]; let mut w = vec![html]; while let Some(n) = w.pop() { let Some(s) = &out.node[n as usize] else { continue }; seen[n as usize] = true; if s.display != Display::None { w.extend(d.kids(n).iter().copied().filter(|&c| d.is_element(c))); } }
    for (i, s) in out.node.iter_mut().enumerate() { if !seen[i] { *s = None; } } let ok = |n: &Id| seen.get(*n as usize) == Some(&true); out.before.retain(|n, _| ok(n)); out.after.retain(|n, _| ok(n)); out.hint.retain(|n, _| ok(n)); Some((out, true))
}
fn run(all: &[Styler], of: &HashMap<Id, usize>, d: &Dom, fam: FamilyResolver, out: &mut Styles, mut st: Vec<(Id, Rc<Style>, usize, Bloom)>, mut rootfs: f32, mut one: bool) -> (bool, bool) {
    let mut cache: HashMap<(usize, Vec<u32>), Rc<Style>> = HashMap::new(); let _vars = Forget;
    let set = |n: Id| of.get(&d.root_of(n)).copied().unwrap_or(0); let deep = !d.hosts.is_empty();
    while let Some((n, ps, g, up)) = st.pop() {
        if !d.is_element(n) { continue; }
        let was = if std::mem::take(&mut one) { out.node[n as usize].clone().map(|s| (s, out.before.get(&n).cloned(), out.after.get(&n).cloned(), out.hint.get(&n).cloned())) } else { None };
        let c = if deep { scoped(all, of, d, n, g, &up) } else { all[g].candidates(d, n, &up) }; out.before.remove(&n); out.after.remove(&n); out.hint.remove(&n);
        let (mut main, mut bef, mut aft, mut ph) = (vec![], vec![], vec![], vec![]);
        for i in c { match at(all, i).sel.pe { PseudoEl::None => main.push(i), PseudoEl::Before => bef.push(i), PseudoEl::After => aft.push(i), PseudoEl::Placeholder => ph.push(i), _ => {} } }
        let mut hints = presentational(d, n);
        let nh = hints.len();
        if let Some(s) = d.attr(n, "style") { hints.extend(parse_decls(s)); }
        let key = (Rc::as_ptr(&ps) as usize, main);
        let s = match cache.get(&key) {
            Some(s) if hints.is_empty() => s.clone(),
            _ => { let s = Rc::new(all[0].build(all, &ps, &key.1, &hints[..nh], &hints[nh..], rootfs, d.parent(n) == Some(0), fam)); if hints.is_empty() { cache.insert(key, s.clone()); } s }
        };
        if d.parent(n) == Some(0) { rootfs = s.fs; }
        if s.display != Display::None {
            if !ph.is_empty() && matches!(d.tag(n), "input" | "textarea") { out.hint.insert(n, Rc::new(all[0].build(all, &s, &ph, &[], &[], rootfs, false, fam))); }
            for (v, m) in [(bef, &mut out.before), (aft, &mut out.after)] {
                if v.is_empty() { continue; }
                let key = (Rc::as_ptr(&s) as usize, v);
                let ps = match cache.get(&key) { Some(s) => s.clone(), None => { let x = Rc::new(all[0].build(all, &s, &key.1, &[], &[], rootfs, false, fam)); cache.insert(key, x.clone()); x } };
                if ps.content.is_some() && ps.display != Display::None { m.insert(n, ps); }
            }
            // Менялся только сам узел: потомков трогаем, если до них дошло наследуемое
            if let Some((o, b, a, h)) = &was { if o.display != Display::None && heir(o, &s) && !d.kids(n).iter().any(|&c| out.node.get(c as usize).and_then(|x| x.as_ref()).is_some_and(|x| x.leans)) {
                let eq = |a: &Option<Rc<Style>>, b: Option<&Rc<Style>>| match (a, b) { (None, None) => true, (Some(a), Some(b)) => alike(a, b), _ => false }; let same = alike(o, &s) && eq(b, out.before.get(&n)) && eq(a, out.after.get(&n)) && eq(h, out.hint.get(&n));
                if same { for (m, x) in [(&mut out.before, b), (&mut out.after, a), (&mut out.hint, h)] { if let Some(x) = x { m.insert(n, x.clone()); } } } else { out.node[n as usize] = Some(s); } return (false, !same);
            } }
            let mut up = up; stamp(d, n, &mut up); for &c in d.kids(n).iter().rev() { let q = if !deep || d.parent(c) == Some(n) { g } else { set(c) }; st.push((c, s.clone(), q, up)); }
        }
        else if was.is_some_and(|w| w.0.display == Display::None) { out.node[n as usize] = Some(s); return (false, false); }
        out.node[n as usize] = Some(s);
    }
    (true, true)
}
fn alike(a: &Rc<Style>, b: &Rc<Style>) -> bool { if Rc::ptr_eq(a, b) { return true; } if !same_vars(a, b) { return false; } if Rc::ptr_eq(&a.vars, &b.vars) { return a == b; } let mut x = (**b).clone(); x.vars = a.vars.clone(); **a == x }
fn same_vars(a: &Style, b: &Style) -> bool { Rc::ptr_eq(&a.vars, &b.vars) || a.vars == b.vars }
/// Разница между a и b видна только краской: размеры и места те же
pub fn painted(a: &Style, b: &Style) -> bool {
    if a.tr.is_some() != b.tr.is_some() || matches!(a.display, Display::ListItem | Display::Row | Display::RowGroup | Display::HeadGroup | Display::FootGroup) { return false; }
    // У строчного элемента место под фон заводится при раскладке, только если фон есть
    if a.display == Display::Inline && ((a.bg == CLEAR) != (b.bg == CLEAR) || a.bc != b.bc) { return false; }
    let mut x = b.clone(); x.vars = a.vars.clone(); x.color = a.color; x.fill = a.fill; x.stroke = a.stroke; x.deco = a.deco; x.deco_color = a.deco_color; x.deco_own = a.deco_own; x.bg = a.bg; x.bc = a.bc; x.opacity = a.opacity; x.shadow = a.shadow.clone(); x.visible = a.visible; x.tr = a.tr.clone(); x.origin = a.origin.clone(); x.motion = a.motion.clone(); x.pointer = a.pointer; x.noev = a.noev; x.nosel = a.nosel; x.radius = a.radius.clone(); x.leans = a.leans; x.vp = a.vp; x == *a
}
/// Потомки не заметят разницы между a и b
fn heir(a: &Style, b: &Style) -> bool { same_vars(a, b) && { let mut y = Style::inherit(b); y.vars = a.vars.clone(); Style::inherit(a) == y } }
/// Правила узла, когда на странице есть теневые деревья: свои, :host и ::slotted изнутри (слабее внешних), ::part снаружи (сильнее внутренних)
fn scoped(all: &[Styler], of: &HashMap<Id, usize>, d: &Dom, n: Id, g: usize, up: &Bloom) -> Vec<u32> {
    let mut v: Vec<u32> = all[g].candidates(d, n, up).into_iter().map(|i| i | (g as u32) << SET).collect(); let set = |r: Id| of.get(&r).copied().unwrap_or(0);
    let pick = |g: usize, l: &[u32]| -> Vec<u32> { let mut o: Vec<u32> = l.iter().filter(|&&i| { let e = &all[g].entries[i as usize]; all[g].on[e.gate as usize] && e.sel.matches(d, n) }).map(|&i| i | (g as u32) << SET).collect(); o.sort_by_key(|&i| at(all, i).key); o };
    let mut low = vec![]; if let Some(&(r, _)) = d.shadow.get(&n) { let g = set(r); if g > 0 { low = pick(g, &all[g].host); } }
    if d.parent(n).is_some_and(|p| d.shadow.contains_key(&p)) { let g = set(d.shadow[&d.parent(n).unwrap()].0); if g > 0 && !all[g].slotted.is_empty() { low.extend(pick(g, &all[g].slotted)); } }
    if !low.is_empty() { let ua = v.iter().take_while(|&&i| at(all, i).key.0 == 0).count(); v.splice(ua..ua, low); }
    if d.attr(n, "part").is_some() { if let Some(&h) = d.hosts.get(&d.root_of(n)) { let g = set(d.root_of(h)); v.extend(pick(g, &all[g].part)); } } v
}

/// Устаревшие атрибуты оформления (bgcolor, width, align...).
fn presentational(d: &Dom, n: Id) -> Vec<Decl> {
    let mut o = String::new();
    let t = d.tag(n);
    let a = |k: &str| d.attr(n, k).map(str::trim).filter(|v| !v.is_empty() && !v.contains([';', ':', '{', '(']));
    let dim = |v: &str| -> Option<String> { let v = v.trim_end_matches("px"); if v.ends_with('%') { v[..v.len() - 1].trim().parse::<f32>().ok().map(|_| v.to_string()) } else { v.parse::<f32>().ok().map(|n| format!("{n}px")) } };
    let col = |v: &str| if v.len() == 6 && v.bytes().all(|b| b.is_ascii_hexdigit()) { format!("#{v}") } else { v.to_string() };
    if matches!(t, "img" | "table" | "td" | "th" | "iframe" | "video" | "canvas" | "object" | "embed" | "hr" | "col" | "svg") {
        if let Some(w) = a("width").and_then(dim) { o += &format!("width:{w};"); }
        if t != "table" { if let Some(h) = a("height").and_then(dim) { o += &format!("height:{h};"); } }
        if t == "img" { if let (Some(w), Some(h)) = (a("width").and_then(|v| v.parse::<f32>().ok()), a("height").and_then(|v| v.parse::<f32>().ok())) { if w > 0.0 && h > 0.0 { o += &format!("aspect-ratio:auto {w}/{h};"); } } }
    }
    if t == "iframe" && a("frameborder").is_some_and(|b| b == "0" || b.eq_ignore_ascii_case("no")) { o += "border:0;"; }
    if matches!(t, "body" | "table" | "tr" | "td" | "th" | "tbody" | "thead") { if let Some(c) = a("bgcolor") { o += &format!("background-color:{};", col(c)); } }
    if t == "body" { if let Some(c) = a("text") { o += &format!("color:{};", col(c)); } }
    if t == "font" { if let Some(c) = a("color") { o += &format!("color:{};", col(c)); } if let Some(f) = a("face") { o += &format!("font-family:{f};"); } if let Some(z) = a("size") { let k = z.trim_start_matches('+').parse::<i32>().unwrap_or(3); let k = if z.starts_with(['+', '-']) { 3 + k } else { k }; o += &format!("font-size:{}px;", [10, 13, 16, 18, 24, 32, 48][(k - 1).clamp(0, 6) as usize]); } }
    if let Some(v) = a("align") {
        let v = v.to_ascii_lowercase();
        match t { "img" | "table" | "iframe" if v == "left" || v == "right" => o += &format!("float:{v};"), "table" if v == "center" => o += "margin-left:auto;margin-right:auto;", "div" | "p" | "td" | "th" | "tr" | "h1" | "h2" | "h3" | "h4" | "tbody" | "thead" | "caption" => o += &format!("text-align:{v};"), _ => {} }
    }
    if matches!(t, "td" | "th" | "tr") {
        if let Some(v) = a("valign") { o += &format!("vertical-align:{v};"); }
        if d.attr(n, "nowrap").is_some() { o += "white-space:nowrap;"; }
        if t != "tr" { if let Some(tb) = d.ancestor(n, |d, x| d.tag(x) == "table") {
            if let Some(p) = d.attr(tb, "cellpadding").and_then(|v| v.parse::<f32>().ok()) { o += &format!("padding:{p}px;"); }
            if d.attr(tb, "border").map(|b| b != "0").unwrap_or(false) { o += "border:1px solid #888;"; }
        } }
    }
    if t == "table" {
        if let Some(v) = a("cellspacing").and_then(|v| v.parse::<f32>().ok()) { o += &format!("border-spacing:{v}px;"); }
        if a("border").map(|b| b != "0").unwrap_or(false) { o += "border:1px solid #888;"; }
    }
    if t == "table" {
        if d.quirks { o += "text-align:start;"; }
        if let Some(p) = d.parent(n) { if d.tag(p) == "center" || d.attr(p, "align").map(|a| a.eq_ignore_ascii_case("center")).unwrap_or(false) { o += "margin-left:auto;margin-right:auto;"; } }
    }
    if t == "ol" { if let Some(v) = d.attr(n, "type") { o += match v { "a" => "list-style-type:lower-alpha;", "A" => "list-style-type:upper-alpha;", "i" => "list-style-type:lower-roman;", "I" => "list-style-type:upper-roman;", _ => "" }; } }
    if d.attr(n, "hidden").is_some() { o += "display:none;"; }
    if matches!(t, "path" | "g" | "circle" | "rect" | "polygon" | "polyline" | "line" | "ellipse" | "svg" | "use") { for k in ["fill", "stroke", "stroke-width", "opacity", "display", "visibility"] { if let Some(v) = d.attr(n, k) { if !v.contains([';', '{']) { o += &format!("{k}:{v};"); } } } }
    if o.is_empty() { vec![] } else { parse_decls(&o) }
}

#[rustfmt::skip]
fn named(n: &str) -> Option<u32> {
    Some(match n {
        "black" => 0, "white" => 0xffffff, "red" => 0xff0000, "green" => 0x008000, "blue" => 0x0000ff, "yellow" => 0xffff00, "gray" | "grey" => 0x808080, "silver" => 0xc0c0c0, "maroon" => 0x800000, "purple" => 0x800080, "fuchsia" | "magenta" => 0xff00ff, "lime" => 0x00ff00, "olive" => 0x808000, "navy" => 0x000080, "teal" => 0x008080, "aqua" | "cyan" => 0x00ffff, "orange" => 0xffa500,
        "aliceblue" => 0xf0f8ff, "antiquewhite" => 0xfaebd7, "aquamarine" => 0x7fffd4, "azure" => 0xf0ffff, "beige" => 0xf5f5dc, "bisque" => 0xffe4c4, "blanchedalmond" => 0xffebcd, "blueviolet" => 0x8a2be2, "brown" => 0xa52a2a, "burlywood" => 0xdeb887, "cadetblue" => 0x5f9ea0, "chartreuse" => 0x7fff00, "chocolate" => 0xd2691e, "coral" => 0xff7f50, "cornflowerblue" => 0x6495ed, "cornsilk" => 0xfff8dc, "crimson" => 0xdc143c,
        "darkblue" => 0x00008b, "darkcyan" => 0x008b8b, "darkgoldenrod" => 0xb8860b, "darkgray" | "darkgrey" => 0xa9a9a9, "darkgreen" => 0x006400, "darkkhaki" => 0xbdb76b, "darkmagenta" => 0x8b008b, "darkolivegreen" => 0x556b2f, "darkorange" => 0xff8c00, "darkorchid" => 0x9932cc, "darkred" => 0x8b0000, "darksalmon" => 0xe9967a, "darkseagreen" => 0x8fbc8f, "darkslateblue" => 0x483d8b, "darkslategray" | "darkslategrey" => 0x2f4f4f, "darkturquoise" => 0x00ced1, "darkviolet" => 0x9400d3,
        "deeppink" => 0xff1493, "deepskyblue" => 0x00bfff, "dimgray" | "dimgrey" => 0x696969, "dodgerblue" => 0x1e90ff, "firebrick" => 0xb22222, "floralwhite" => 0xfffaf0, "forestgreen" => 0x228b22, "gainsboro" => 0xdcdcdc, "ghostwhite" => 0xf8f8ff, "gold" => 0xffd700, "goldenrod" => 0xdaa520, "greenyellow" => 0xadff2f, "honeydew" => 0xf0fff0, "hotpink" => 0xff69b4, "indianred" => 0xcd5c5c, "indigo" => 0x4b0082, "ivory" => 0xfffff0, "khaki" => 0xf0e68c,
        "lavender" => 0xe6e6fa, "lavenderblush" => 0xfff0f5, "lawngreen" => 0x7cfc00, "lemonchiffon" => 0xfffacd, "lightblue" => 0xadd8e6, "lightcoral" => 0xf08080, "lightcyan" => 0xe0ffff, "lightgoldenrodyellow" => 0xfafad2, "lightgray" | "lightgrey" => 0xd3d3d3, "lightgreen" => 0x90ee90, "lightpink" => 0xffb6c1, "lightsalmon" => 0xffa07a, "lightseagreen" => 0x20b2aa, "lightskyblue" => 0x87cefa, "lightslategray" | "lightslategrey" => 0x778899, "lightsteelblue" => 0xb0c4de, "lightyellow" => 0xffffe0, "limegreen" => 0x32cd32, "linen" => 0xfaf0e6,
        "mediumaquamarine" => 0x66cdaa, "mediumblue" => 0x0000cd, "mediumorchid" => 0xba55d3, "mediumpurple" => 0x9370db, "mediumseagreen" => 0x3cb371, "mediumslateblue" => 0x7b68ee, "mediumspringgreen" => 0x00fa9a, "mediumturquoise" => 0x48d1cc, "mediumvioletred" => 0xc71585, "midnightblue" => 0x191970, "mintcream" => 0xf5fffa, "mistyrose" => 0xffe4e1, "moccasin" => 0xffe4b5, "navajowhite" => 0xffdead, "oldlace" => 0xfdf5e6, "olivedrab" => 0x6b8e23, "orangered" => 0xff4500, "orchid" => 0xda70d6,
        "palegoldenrod" => 0xeee8aa, "palegreen" => 0x98fb98, "paleturquoise" => 0xafeeee, "palevioletred" => 0xdb7093, "papayawhip" => 0xffefd5, "peachpuff" => 0xffdab9, "peru" => 0xcd853f, "pink" => 0xffc0cb, "plum" => 0xdda0dd, "powderblue" => 0xb0e0e6, "rebeccapurple" => 0x663399, "rosybrown" => 0xbc8f8f, "royalblue" => 0x4169e1, "saddlebrown" => 0x8b4513, "salmon" => 0xfa8072, "sandybrown" => 0xf4a460, "seagreen" => 0x2e8b57, "seashell" => 0xfff5ee, "sienna" => 0xa0522d, "skyblue" => 0x87ceeb, "slateblue" => 0x6a5acd, "slategray" | "slategrey" => 0x708090, "snow" => 0xfffafa, "springgreen" => 0x00ff7f, "steelblue" => 0x4682b4, "tan" => 0xd2b48c, "thistle" => 0xd8bfd8, "tomato" => 0xff6347, "turquoise" => 0x40e0d0, "violet" => 0xee82ee, "wheat" => 0xf5deb3, "whitesmoke" => 0xf5f5f5, "yellowgreen" => 0x9acd32,
        "canvas" | "field" => 0xffffff, "canvastext" | "fieldtext" | "buttontext" => 0, "buttonface" => 0xefefef, "graytext" => 0x808080, "linktext" => 0x0000ee, "highlight" => 0x3367d1, "highlighttext" => 0xffffff,
        _ => return None,
    })
}

/// Многоугольник без площади: так прячут подписи для программ чтения с экрана
fn flat(a: &[Tok]) -> bool { let v: Vec<f32> = a.iter().filter_map(|t| match t { Tok::Num(v) | Tok::Dim(v, _) | Tok::Pct(v) => Some(*v), _ => None }).collect(); v.len() >= 4 && v.len() % 2 == 0 && (v.iter().step_by(2).all(|x| *x == v[0]) || v.iter().skip(1).step_by(2).all(|x| *x == v[1])) }

#[cfg(test)]
mod tests {
    use super::*;
    fn st(css: &str, html: &str, tag: &str) -> Rc<Style> {
        let d = crate::html::parse(html);
        let mut s = Styler::new(Env { vw: 1000.0, vh: 500.0, dark: false, js: false });
        s.add(&Sheet::parse(css), 1);
        let r = s.compute(&d, &|f| f[0].as_str().into());
        r.node[d.find_tag(0, tag).unwrap() as usize].clone().unwrap()
    }
    /// Точечный пересчёт обязан давать то же, что полный
    #[test] fn patches_like_full() {
        let css = ".a .b{color:red}.a+.b{color:blue}.c~i{margin:3px}.b:first-child{padding:1px}.d:last-child b{color:green}p:has(.x){color:lime}p:has(>.y:first-child) .b{margin:1px}.a:not(:has(b)) i{color:navy}:is(.c .d){border:1px solid red}i:empty+b{color:teal}.e:where(:has(+.x:empty)){color:gold}.a:has(~.y b)+i{color:plum}.b:has(+.d) i{margin:4px}[data-k] b{color:pink}[data-k=\"2\"]+*{padding:4px}.h{display:none}#q>i{color:cyan}b:nth-child(2n){margin:7px}.c::before{content:'z'}:root:has(.z) p{color:olive}.v{--k:5px}.a:hover{color:red}.b:hover>i{margin:2px}.c:hover+.d{padding:3px}.y:hover~.x b{color:blue}div:hover{opacity:.5}p:hover{width:9px}p>i{width:inherit}:is(.a:hover .z){margin:5px}:not(.e:hover)>.v{padding:6px}.d:hover::after{content:'q'}.h:hover{display:block}html:hover{--k:7px}i{width:var(--k)}@media (max-width:600px){.a b{color:tan}.x{display:none}#q{margin:1px}[data-k]{opacity:.3}i{font-size:9px}}@media (min-width:900px){.b::after{content:'w'}div .c{padding:8px}}@media (min-width:900px) and (max-width:1000px){p{color:peru}}.d{width:50vw}.e::before{content:'v';height:3vh}.v>*{margin:2vmin}";
        let mut st = Styler::new(Env { vw: 800.0, vh: 600.0, dark: false, js: true }); st.add(&Sheet::parse(css), 1); let mut all = [st]; let of = HashMap::new(); let fam = |_: &[String]| -> Arc<str> { "x".into() };
        let mut seed = 7u32; let mut rnd = move |n: usize| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed as usize % n }; let show = |s: &Style| { let mut v: Vec<_> = s.vars.iter().map(|x| format!("{x:?}")).collect(); v.sort(); let mut s = s.clone(); s.vars = Default::default(); format!("{v:?}{s:?}") };
        let mut d = crate::html::parse("<html><body><div class=a><p><i></i><b class=b>1</b></p></div><p class=c><i>2</i></p></body></html>"); *d.sens.borrow_mut() = all[0].sens.clone().into(); let mut old = compute(&all, &of, &d, &fam); let mut part = 0;
        for step in 0..6000 {
            let ver = d.ver; let mut fit = vec![]; if rnd(4) == 0 { let e = Env { vw: [500.0, 800.0, 950.0, 1200.0][rnd(4)], vh: 600.0, dark: false, js: true }; fit.push(vec![all[0].resize(e).unwrap()]); let mut st = Styler::new(e); st.add(&Sheet::parse(css), 1); let (a, b) = (compute(&all, &of, &d, &fam), compute(&[st], &of, &d, &fam)); for (x, y) in a.node.iter().zip(&b.node) { assert_eq!(x.as_ref().map(|s| show(s)), y.as_ref().map(|s| show(s))); } }
            for _ in 0..1 + rnd(3) {
                let l: Vec<Id> = d.descendants(d.find_tag(0, "body").unwrap()).into_iter().filter(|&n| d.is_element(n)).collect(); let body = d.find_tag(0, "body").unwrap(); let n = if l.is_empty() || rnd(9) == 0 { body } else { l[rnd(l.len())] };
                match rnd(10) {
                    7..=9 => { let l = d.line(Some(n)); turn(&all, &mut d, 0, l); }
                    0 | 1 => { let c = ["a", "b", "c", "d", "e", "h", "x", "y", "z", "v", "a b", "c d", ""][rnd(13)]; d.set_attr(n, "class", Some(c)); } 2 => { let v = ["1", "2"][rnd(2)]; d.set_attr(n, "data-k", (rnd(3) > 0).then_some(v)); } 3 => { let v = ["color:red", "display:none", "opacity:.5", ""][rnd(4)]; d.set_attr(n, "style", Some(v)); }
                    4 if l.len() < 60 => { let t = ["i", "b", "p", "div"][rnd(4)]; let c = ["a", "b", "x", "y", "d"][rnd(5)]; let e = d.element(t, vec![("class".into(), c.into())]); match d.children(n).first().copied() { Some(f) if rnd(2) == 0 => d.insert_before(n, e, f), _ => d.append(n, e) } } 5 if n != body => d.remove(n), 6 => { d.set_attr(n, "id", Some(["q", ""][rnd(2)])); } _ => { let t = d.create(Data::Text("t".into())); d.append(n, t); }
                }
            }
            let full = compute(&all, &of, &d, &fam); let new = match d.since(ver).and_then(|mut r| { r.extend(sized(&all, &of, &d, &old, &fit)); patch(&all, &of, &d, &fam, old, r) }) { Some((p, _)) => { part += 1; p } None => full.clone() };
            for i in 0..full.node.len() { assert_eq!(new.node[i].as_deref().map(show), full.node[i].as_deref().map(show), "шаг {step}, узел {i}"); } let mut k: Vec<_> = new.before.keys().collect(); k.sort(); let mut q: Vec<_> = full.before.keys().collect(); q.sort(); assert_eq!(k, q); old = new;
        }
        assert!(part > 700, "{part}");
    }
    #[test] fn cascade() {
        assert_eq!(st("p{color:red}.a{color:blue}#z{color:lime!important}", "<p class=a id=z style='color:black'>", "p").color, 0x00ff00ff);
        assert_eq!(st("@layer x{p{color:red}}p{color:blue}@layer x{#z{color:lime}}", "<p id=z>", "p").color, 0x0000ffff);
    }
    #[test] fn vars_and_calc() {
        let s = st(":root{--a:10px;--b:calc(var(--a)*2)}p{width:calc(100% - var(--b));margin:var(--none, 1em 2em);height:min(50vw,300px);font-size:20px}", "<p>", "p");
        assert_eq!(s.w.px(Some(200.0)), Some(180.0));
        assert_eq!(s.m[0], L::Px(20.0)); assert_eq!(s.m[1], L::Px(40.0));
        assert_eq!(s.h, L::Px(300.0));
    }
    #[test] fn var_cycle_is_safe() { st(":root{--a:var(--b);--b:var(--a) var(--a)}p{color:var(--a,red)}", "<p>", "p"); }
    #[test] fn colors() {
        assert_eq!(st("p{color:hsl(120 100% 50% / 50%)}", "<p>", "p").color, 0x00ff0080);
        assert_eq!(st("p{color:oklch(1 0 0)}", "<p>", "p").color, 0xffffffff);
    }
    #[test] fn inherit_kw() { assert_eq!(st("div{border:2px solid red;width:7px}p{width:inherit;border:0}", "<div><p>", "p").w, L::Px(7.0)); }
    #[test] fn flex_short() { let s = st("p{flex:1;font:italic 700 12px/1.5 Arial, serif}", "<p>", "p"); assert_eq!((s.grow, s.fs, s.weight, s.italic, s.line_height()), (1.0, 12.0, 700, true, Some(18.0))); }
}
