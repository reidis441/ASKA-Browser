//! Плавные переходы (transition) и анимации (@keyframes): значения свойств между кадрами.
use crate::css::{Decl, Tok, Unit};
use crate::dom::{Dom, Id};
use crate::style::*;
use std::{collections::HashMap, rc::Rc, time::Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease { Bez(f32, f32, f32, f32), Steps(f32, bool) }
pub const EASE: Ease = Ease::Bez(0.25, 0.1, 0.25, 1.0);
impl Ease {
    pub fn at(self, t: f32) -> f32 {
        match self {
            Ease::Steps(n, start) => ((t * n).floor() + if start { 1.0 } else { 0.0 }).min(n) / n,
            Ease::Bez(x1, y1, x2, y2) => {
                if t <= 0.0 || t >= 1.0 || (x1 == y1 && x2 == y2) { return t.clamp(0.0, 1.0); } let f = |a: f32, b: f32, s: f32| { let r = 1.0 - s; 3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s };
                let (mut lo, mut hi) = (0.0, 1.0); for _ in 0..18 { let m = (lo + hi) / 2.0; if f(x1, x2, m) < t { lo = m } else { hi = m } } f(y1, y2, (lo + hi) / 2.0)
            }
        }
    }
}
/// Значения transition-* и animation-*: списки, которые повторяются по кругу
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Motion { prop: Vec<u32>, names: Vec<Rc<str>>, dur: Vec<f32>, delay: Vec<f32>, ease: Vec<Ease>, an: Vec<Rc<str>>, adur: Vec<f32>, adelay: Vec<f32>, aease: Vec<Ease>, count: Vec<f32>, dir: Vec<u8>, fill: Vec<u8>, held: Vec<bool> }
fn nth<T: Clone>(v: &[T], i: usize, d: T) -> T { if v.is_empty() { d } else { v[i % v.len()].clone() } }
/// Одна анимация; dir: 1 — обратно, 2 — туда-обратно, 3 — обратно-туда; fill: 1 — оставить конец, 2 — показать начало заранее
#[derive(Clone, Debug, PartialEq)]
pub struct Spec { pub name: Rc<str>, pub dur: f32, pub delay: f32, pub ease: Ease, pub count: f32, pub dir: u8, pub fill: u8, pub held: bool }
impl Motion {
    fn trans(&self, bit: u32) -> Option<(f32, f32, Ease)> { let all = [u32::MAX]; let p: &[u32] = if self.prop.is_empty() { &all } else { &self.prop }; let i = p.iter().rposition(|m| m & (1 << bit) != 0)?; let (d, l) = (nth(&self.dur, i, 0.0), nth(&self.delay, i, 0.0)); (d.max(0.0) + l > 0.0).then(|| (d.max(0.0), l, nth(&self.ease, i, EASE))) }
    fn moves(&self) -> bool { self.dur.iter().any(|d| *d > 0.0) }
    fn specs(&self) -> Vec<Spec> { self.an.iter().enumerate().filter(|x| &**x.1 != "none").map(|(i, n)| Spec { name: n.clone(), dur: nth(&self.adur, i, 0.0).max(0.0), delay: nth(&self.adelay, i, 0.0), ease: nth(&self.aease, i, EASE), count: nth(&self.count, i, 1.0), dir: nth(&self.dir, i, 0), fill: nth(&self.fill, i, 0), held: nth(&self.held, i, false) }).collect() }
    /// Значение для getComputedStyle
    pub fn text(&self, n: &str) -> Option<String> {
        let t = |v: &[f32]| if v.is_empty() { "0s".into() } else { v.iter().map(|x| format!("{x}s")).collect::<Vec<_>>().join(", ") }; let j = |v: &[Rc<str>], d: &str| if v.is_empty() { d.to_string() } else { v.join(", ") };
        Some(match n { "transition-property" => j(&self.names, "all"), "transition-duration" => t(&self.dur), "transition-delay" => t(&self.delay), "animation-name" => j(&self.an, "none"), "animation-duration" => t(&self.adur), "animation-delay" => t(&self.adelay), _ => return None })
    }
}
fn time(t: &Tok) -> Option<f32> { if let Tok::Dim(n, Unit::S) = t { Some(*n) } else { None } }
pub fn ease(t: &Tok) -> Option<Ease> {
    match t {
        Tok::Ident(i) => Some(match i.to_ascii_lowercase().as_str() { "ease" => EASE, "linear" => Ease::Bez(0.0, 0.0, 1.0, 1.0), "ease-in" => Ease::Bez(0.42, 0.0, 1.0, 1.0), "ease-out" => Ease::Bez(0.0, 0.0, 0.58, 1.0), "ease-in-out" => Ease::Bez(0.42, 0.0, 0.58, 1.0), "step-start" => Ease::Steps(1.0, true), "step-end" => Ease::Steps(1.0, false), _ => return None }),
        Tok::Func(f, a) => { let n: Vec<f32> = a.iter().filter_map(|t| if let Tok::Num(n) = t { Some(*n) } else { None }).collect(); match &**f { "cubic-bezier" if n.len() == 4 => Some(Ease::Bez(n[0].clamp(0.0, 1.0), n[1], n[2].clamp(0.0, 1.0), n[3])), "steps" if !n.is_empty() => Some(Ease::Steps(n[0].max(1.0), a.iter().any(|t| matches!(t, Tok::Ident(i) if i.contains("start"))))), "linear" => Some(Ease::Bez(0.0, 0.0, 1.0, 1.0)), _ => None } } _ => None
    }
}
/// transition-*, animation-* из правила
pub fn apply(m: &mut Motion, name: &str, t: &[Tok]) -> Option<()> {
    let l: Vec<Vec<&Tok>> = t.split(|t| matches!(t, Tok::Comma)).map(|p| p.iter().filter(|t| !matches!(t, Tok::Ws)).collect()).collect(); let one = |p: &Vec<&Tok>| p.first().copied().cloned(); let id = |t: &Tok| if let Tok::Ident(i) = t { Some(i.to_ascii_lowercase()) } else { None };
    macro_rules! each { ($f:expr) => { l.iter().map(|p| one(p).as_ref().and_then($f)).collect::<Option<Vec<_>>>()? } }
    let dir = |t: &Tok| Some(match id(t)?.as_str() { "normal" => 0u8, "reverse" => 1, "alternate" => 2, "alternate-reverse" => 3, _ => return None }); let fill = |t: &Tok| Some(match id(t)?.as_str() { "none" => 0u8, "forwards" => 1, "backwards" => 2, "both" => 3, _ => return None });
    let count = |t: &Tok| match t { Tok::Num(n) => Some(n.max(0.0)), t => (id(t)? == "infinite").then_some(f32::INFINITY) }; let held = |t: &Tok| Some(match id(t)?.as_str() { "paused" => true, "running" => false, _ => return None }); let word = |t: &Tok| match t { Tok::Ident(i) => Some(i.clone()), Tok::Str(s) => Some(s.to_string().into()), _ => None };
    match name.strip_prefix("-webkit-").unwrap_or(name) {
        "transition-property" => { m.names = each!(word); m.prop = m.names.iter().map(|n| mask(n)).collect(); } "transition-duration" => m.dur = each!(time), "transition-delay" => m.delay = each!(time), "transition-timing-function" => m.ease = each!(ease),
        "transition" => { let mut n = Motion::default(); for p in &l { let (mut nm, mut d, mut e): (Rc<str>, Vec<f32>, Ease) = ("all".into(), vec![], EASE); for t in p { if let Some(x) = time(t) { d.push(x) } else if let Some(x) = ease(t) { e = x } else if let Some(x) = word(t) { if &*x != "allow-discrete" { nm = x } } } n.prop.push(mask(&nm)); n.names.push(nm); n.dur.push(d.first().copied().unwrap_or(0.0)); n.delay.push(d.get(1).copied().unwrap_or(0.0)); n.ease.push(e); } (m.prop, m.names, m.dur, m.delay, m.ease) = (n.prop, n.names, n.dur, n.delay, n.ease); }
        "animation-name" => m.an = each!(word), "animation-duration" => m.adur = each!(time), "animation-delay" => m.adelay = each!(time), "animation-timing-function" => m.aease = each!(ease), "animation-iteration-count" => m.count = each!(count), "animation-direction" => m.dir = each!(dir), "animation-fill-mode" => m.fill = each!(fill), "animation-play-state" => m.held = each!(held),
        "animation" => { let mut n = Motion::default(); for p in &l { let (mut nm, mut d, mut e, mut c, mut di, mut f, mut h): (Rc<str>, Vec<f32>, Ease, f32, u8, u8, bool) = ("none".into(), vec![], EASE, 1.0, 0, 0, false); for t in p { if let Some(x) = time(t) { d.push(x) } else if let Some(x) = ease(t) { e = x } else if let Some(x) = count(t) { c = x } else if let Some(x) = dir(t) { di = x } else if let Some(x) = fill(t) { if x > 0 { f = x } } else if let Some(x) = held(t) { h = x } else if let Some(x) = word(t) { nm = x } } n.an.push(nm); n.adur.push(d.first().copied().unwrap_or(0.0)); n.adelay.push(d.get(1).copied().unwrap_or(0.0)); n.aease.push(e); n.count.push(c); n.dir.push(di); n.fill.push(f); n.held.push(h); } (n.prop, n.names, n.dur, n.delay, n.ease) = (std::mem::take(&mut m.prop), std::mem::take(&mut m.names), std::mem::take(&mut m.dur), std::mem::take(&mut m.delay), std::mem::take(&mut m.ease)); *m = n; }
        _ => return None,
    } Some(())
}

// ---------- Свойства, которые умеют меняться плавно ----------
const PROPS: [&str; 27] = ["opacity", "color", "background-color", "border-color", "transform", "box-shadow", "visibility", "background-position", "width", "height", "min-width", "min-height", "max-width", "max-height", "margin", "padding", "inset", "border-radius", "border-width", "font-size", "letter-spacing", "fill", "stroke", "gap", "flex-grow", "flex-basis", "line-height"];
/// Без новой раскладки; 17 — скругление
const PAINT: u32 = 0x3f | 1 << 17;
/// Наследуются: вместе с узлом меняются потомки
const INHERIT: u32 = 1 << 1 | 1 << 6 | 1 << 20 | 1 << 21 | 1 << 22;
fn mask(n: &str) -> u32 {
    let n = n.to_ascii_lowercase(); let n = n.strip_prefix("-webkit-").unwrap_or(&n); let b = |x: &str| 1u32 << PROPS.iter().position(|p| *p == x).unwrap();
    match n { "all" => u32::MAX, "background" => b("background-color") | b("background-position"), "translate" | "scale" | "rotate" => b("transform"), "top" | "left" | "right" | "bottom" => b("inset"), "border" => b("border-color") | b("border-width"), "flex" => b("flex-grow") | b("flex-basis"), "font" => b("font-size") | b("line-height"), "row-gap" | "column-gap" => b("gap"),
        _ if n.starts_with("margin") => b("margin"), _ if n.starts_with("padding") => b("padding"), _ if n.starts_with("inset") => b("inset"), _ if n.starts_with("border") => if n.ends_with("radius") { b("border-radius") } else if n.ends_with("color") { b("border-color") } else if n.ends_with("width") { b("border-width") } else { b("border-color") | b("border-width") },
        _ => PROPS.iter().position(|p| *p == n).map(|i| 1 << i).unwrap_or(0) }
}
fn f(a: f32, b: f32, t: f32) -> f32 { a + (b - a) * t }
fn hue(a: Color, b: Color, t: f32) -> Color { if a == b { return b; } let c = |x: Color, i: u32| (x >> (24 - 8 * i) & 255) as f32; let (aa, ab) = (c(a, 3) / 255.0, c(b, 3) / 255.0); let al = f(aa, ab, t).clamp(0.0, 1.0); if al <= 0.0 { return CLEAR; } let mut o = 0u32; for i in 0..3 { o = o << 8 | (f(c(a, i) * aa, c(b, i) * ab, t) / al).round().clamp(0.0, 255.0) as u32; } o << 8 | (al * 255.0).round() as u32 }
fn len(a: &L, b: &L, t: f32) -> Option<L> { fn c(l: &L) -> Option<C> { Some(match l { L::Px(p) => C::Lin(*p, 0.0), L::Pct(p) => C::Lin(0.0, *p), L::Calc(c) => (**c).clone(), _ => return None }) } if a == b { return Some(b.clone()); } Some(match (a, b) { (L::Px(a), L::Px(b)) => L::Px(f(*a, *b, t)), (L::Pct(a), L::Pct(b)) => L::Pct(f(*a, *b, t)), (a, b) => match (c(a)?, c(b)?) { (C::Lin(a, x), C::Lin(b, y)) => L::Calc(Rc::new(C::Lin(f(a, b, t), f(x, y, t)))), (x, y) => L::Calc(Rc::new(C::Add(Box::new(C::Mul(Box::new(x), 1.0 - t)), Box::new(C::Mul(Box::new(y), t))))) } }) }
fn lens<const N: usize>(a: &[L; N], b: &[L; N], t: f32) -> Option<[L; N]> { let mut o = b.clone(); for i in 0..N { o[i] = len(&a[i], &b[i], t)?; } Some(o) }
fn two(a: &(L, L), b: &(L, L), t: f32) -> Option<(L, L)> { Some((len(&a.0, &b.0, t)?, len(&a.1, &b.1, t)?)) }
fn same(a: &Style, b: &Style, p: u32) -> bool {
    match p { 0 => a.opacity == b.opacity, 1 => a.color == b.color, 2 => a.bg == b.bg, 3 => (0..4).all(|i| a.bc[i].unwrap_or(a.color) == b.bc[i].unwrap_or(b.color)), 4 => a.tr == b.tr, 5 => a.shadow == b.shadow, 6 => a.visible == b.visible, 7 => a.bg_pos == b.bg_pos, 8 => a.w == b.w, 9 => a.h == b.h, 10 => a.minw == b.minw, 11 => a.minh == b.minh, 12 => a.maxw == b.maxw, 13 => a.maxh == b.maxh, 14 => a.m == b.m, 15 => a.p == b.p, 16 => a.inset == b.inset, 17 => a.radius == b.radius, 18 => (0..4).all(|i| a.border(i) == b.border(i)),
        19 => a.fs == b.fs, 20 => a.ls == b.ls, 21 => a.fill == b.fill, 22 => a.stroke == b.stroke && a.stroke_w == b.stroke_w, 23 => a.gap == b.gap, 24 => a.grow == b.grow, 25 => a.basis == b.basis, 26 => a.lh == b.lh && a.lh_mul == b.lh_mul, _ => true }
}
/// Кладёт в o значение свойства между a и b; None — плавно нельзя
fn mix(o: &mut Style, a: &Style, b: &Style, p: u32, t: f32) -> Option<()> {
    match p {
        0 => o.opacity = f(a.opacity, b.opacity, t).clamp(0.0, 1.0), 1 => o.color = hue(a.color, b.color, t), 2 => o.bg = hue(a.bg, b.bg, t), 3 => for i in 0..4 { o.bc[i] = Some(hue(a.bc[i].unwrap_or(a.color), b.bc[i].unwrap_or(b.color), t)); },
        4 => { let z = (L::Px(0.0), L::Px(0.0), SAME); let (x, y) = (a.tr.as_ref().unwrap_or(&z), b.tr.as_ref().unwrap_or(&z)); let (p, q) = (x.2, y.2); o.tr = Some((len(&x.0, &y.0, t)?, len(&x.1, &y.1, t)?, Lin { rot: f(p.rot, q.rot, t), skew: f(p.skew, q.skew, t), x: f(p.x, q.x, t), y: f(p.y, q.y, t) })); }
        5 => { let mut v = vec![]; for i in 0..a.shadow.len().max(b.shadow.len()) { let none = |s: &Shadow| Shadow { x: 0.0, y: 0.0, blur: 0.0, spread: 0.0, color: s.color & !255, inset: s.inset }; let (x, y) = match (a.shadow.get(i), b.shadow.get(i)) { (Some(x), Some(y)) => (x.clone(), y.clone()), (Some(x), _) => (x.clone(), none(x)), (_, Some(y)) => (none(y), y.clone()), _ => return None }; if x.inset != y.inset { return None; } v.push(Shadow { x: f(x.x, y.x, t), y: f(x.y, y.y, t), blur: f(x.blur, y.blur, t).max(0.0), spread: f(x.spread, y.spread, t), color: hue(x.color, y.color, t), inset: y.inset }); } o.shadow = v; }
        6 => o.visible = if t <= 0.0 { a.visible } else if t >= 1.0 { b.visible } else { a.visible || b.visible }, 7 => o.bg_pos = two(&a.bg_pos, &b.bg_pos, t)?, 8 => o.w = len(&a.w, &b.w, t)?, 9 => o.h = len(&a.h, &b.h, t)?, 10 => o.minw = len(&a.minw, &b.minw, t)?, 11 => o.minh = len(&a.minh, &b.minh, t)?, 12 => o.maxw = len(&a.maxw, &b.maxw, t)?, 13 => o.maxh = len(&a.maxh, &b.maxh, t)?,
        14 => o.m = lens(&a.m, &b.m, t)?, 15 => o.p = lens(&a.p, &b.p, t)?, 16 => o.inset = lens(&a.inset, &b.inset, t)?, 17 => o.radius = lens(&a.radius, &b.radius, t)?, 18 => for i in 0..4 { o.bw[i] = f(a.border(i), b.border(i), t).max(0.0); if o.bs[i] == BStyle::None { o.bs[i] = a.bs[i]; } }, 19 => o.fs = f(a.fs, b.fs, t).max(0.0), 20 => o.ls = f(a.ls, b.ls, t), 21 => o.fill = Some(hue(a.fill?, b.fill?, t)), 22 => { o.stroke = Some(hue(a.stroke?, b.stroke?, t)); o.stroke_w = f(a.stroke_w, b.stroke_w, t); }
        23 => o.gap = two(&a.gap, &b.gap, t)?, 24 => o.grow = f(a.grow, b.grow, t).max(0.0), 25 => o.basis = len(&a.basis, &b.basis, t)?, 26 => { if let (Some(x), Some(y)) = (a.lh_mul, b.lh_mul) { o.lh_mul = Some(f(x, y, t)); } else { o.lh = Some(f(a.line_height()?, b.line_height()?, t)); o.lh_mul = None; } } _ => return None,
    } Some(())
}

// ---------- Ход анимаций ----------
/// Узел и его часть: 0 — сам, 1 — ::before, 2 — ::after
pub type Key = (Id, u8);
struct Trans { bit: u32, name: Rc<str>, from: Rc<Style>, to: Rc<Style>, start: Instant, dur: f32, delay: f32, ease: Ease }
struct Act { spec: Spec, start: Instant, frames: Option<Vec<(f32, u32, Rc<Style>, Option<Ease>)>>, base: *const Style, began: bool, ended: bool, held: Option<f32>, js: u32, src: Option<Rc<Frames>> }
#[derive(Default)]
struct Run { tr: Vec<Trans>, an: Vec<Act>, target: Option<Rc<Style>> }
pub type Frames = Vec<(f32, Rc<[Decl]>)>;
/// Событие для страницы: узел, часть, вид, имя, прошедшее время, номер анимации из скрипта
pub struct Fired { pub key: Key, pub kind: &'static str, pub name: Rc<str>, pub time: f32, pub js: u32 }
#[derive(Default)]
pub struct Motions { runs: HashMap<Key, Run>, /// настоящие значения узлов, вместо которых сейчас показаны промежуточные
    over: HashMap<Key, Rc<Style>>, pub fired: Vec<Fired> }
/// Всё, что нужно, чтобы посчитать кадр @keyframes
pub struct Book<'a> { pub find: &'a dyn Fn(&str) -> Option<Rc<Frames>>, pub build: &'a dyn Fn(&Style, &[Decl]) -> Style }
fn slot(s: &Styles, k: Key) -> Option<&Rc<Style>> { match k.1 { 0 => s.node.get(k.0 as usize)?.as_ref(), 1 => s.before.get(&k.0), _ => s.after.get(&k.0) } }
fn put(s: &mut Styles, k: Key, v: Rc<Style>) { match k.1 { 0 => if let Some(x) = s.node.get_mut(k.0 as usize) { *x = Some(v); }, 1 => { s.before.insert(k.0, v); } _ => { s.after.insert(k.0, v); } } }
fn secs(a: Instant, b: Instant) -> f32 { b.saturating_duration_since(a).as_secs_f32() }
/// Скрипты и правила не должны занимать этим всю память
const MANY: usize = 4000;

impl Motions {
    /// Настоящие стили вместо промежуточных
    pub fn plain(&self, s: &Styles) -> Styles { let mut s = s.clone(); for (k, v) in &self.over { if slot(&s, *k).is_some() { put(&mut s, *k, v.clone()); } } s }
    pub fn idle(&self) -> bool { self.runs.is_empty() }
    pub fn clear(&mut self) { *self = Motions::default(); }
    fn target<'a>(&'a self, s: &'a Styles, k: Key) -> Option<&'a Rc<Style>> { self.over.get(&k).or_else(|| slot(s, k)) }
    /// Стили пересчитаны: найти, что поменялось, и запустить переходы. old — прежние стили (уже с промежуточными значениями)
    pub fn begin(&mut self, d: &Dom, old: Option<&Styles>, s: &Styles, book: &Book, now: Instant) {
        let keys: Vec<Key> = s.node.iter().enumerate().filter(|x| x.1.as_ref().is_some_and(|s| s.motion.is_some())).map(|x| (x.0 as Id, 0)).chain(s.before.iter().filter(|x| x.1.motion.is_some()).map(|x| (*x.0, 1))).chain(s.after.iter().filter(|x| x.1.motion.is_some()).map(|x| (*x.0, 2))).collect();
        for k in keys {
            let new = slot(s, k).unwrap().clone(); let m = new.motion.clone().unwrap(); let prev = old.and_then(|o| self.target(o, k)).cloned();
            if new.display == Display::None { self.runs.remove(&k); continue; }
            if m.moves() || self.runs.contains_key(&k) { if let Some(p) = prev.filter(|p| p.display != Display::None && !Rc::ptr_eq(p, &new)) { let shown = old.and_then(|o| slot(o, k)).cloned().unwrap_or(p.clone());
                for bit in 0..PROPS.len() as u32 { if same(&p, &new, bit) { continue; } let r = self.runs.entry(k).or_default(); if let Some(i) = r.tr.iter().position(|t| t.bit == bit) { let t = r.tr.remove(i); self.fired.push(Fired { key: k, kind: "transitioncancel", name: t.name, time: secs(t.start, now), js: 0 }); }
                    let Some((dur, delay, ease)) = m.trans(bit) else { continue }; if same(&shown, &new, bit) || mix(&mut (*new).clone(), &shown, &new, bit, 0.5).is_none() || self.fired.len() > MANY { continue; } let name: Rc<str> = PROPS[bit as usize].into(); self.fired.push(Fired { key: k, kind: "transitionrun", name: name.clone(), time: 0.0, js: 0 }); r.tr.push(Trans { bit, name, from: shown.clone(), to: new.clone(), start: now, dur, delay, ease }); } } }
            let want = m.specs(); if want.is_empty() && !self.runs.contains_key(&k) { continue; }
            let r = self.runs.entry(k).or_default(); let mut had = std::mem::take(&mut r.an); for w in want { match had.iter().position(|a| a.js == 0 && a.spec.name == w.name) { Some(i) => { let mut a = had.remove(i); a.spec = w; r.an.push(a); } None => { let Some(src) = (book.find)(&w.name) else { continue }; r.an.push(Act { spec: w, start: now, frames: None, base: std::ptr::null(), began: false, ended: false, held: None, js: 0, src: Some(src) }); } } } r.an.extend(had.into_iter().filter(|a| a.js != 0));
        }
        self.runs.retain(|k, r| { let Some(x) = slot(s, *k).filter(|s| s.display != Display::None) else { return false }; if x.motion.is_none() { r.an.retain(|a| a.js != 0); } (!r.tr.is_empty() || !r.an.is_empty()) && (k.1 > 0 || d.live(k.0)) });
        self.over.clear(); for (k, r) in &mut self.runs { r.target = slot(s, *k).cloned(); }
    }
    /// Анимация из скрипта (element.animate)
    pub fn start(&mut self, n: Id, id: u32, spec: Spec, frames: Frames, now: Instant) { if self.runs.len() < MANY { let r = self.runs.entry((n, 0)).or_default(); if r.an.len() < 100 { r.an.push(Act { spec, start: now, frames: None, base: std::ptr::null(), began: false, ended: false, held: None, js: id, src: Some(Rc::new(frames)) }); } } }
    /// 0 — снять, 1 — закончить, 2 — остановить, 3 — продолжить; false — такой уже нет
    pub fn control(&mut self, id: u32, op: u8) -> bool { for r in self.runs.values_mut() { if let Some(i) = r.an.iter().position(|a| a.js == id) { match op { 0 => { r.an.remove(i); } 1 => { let a = &mut r.an[i]; let all = a.spec.delay + a.spec.dur * a.spec.count.min(1e6); a.spec.held = false; a.held = None; if let Some(t) = Instant::now().checked_sub(std::time::Duration::from_secs_f32(all.max(0.0))) { a.start = t; } } 2 => r.an[i].spec.held = true, _ => r.an[i].spec.held = false } return true; } } false }
    /// Промежуточные стили на этот миг. Возвращает замены (прежний стиль → новый) и нужна ли новая раскладка
    pub fn step(&mut self, d: &Dom, s: &mut Styles, book: &Book, now: Instant) -> (HashMap<*const Style, Rc<Style>>, bool) {
        let (mut swap, mut lay) = (HashMap::new(), false); if self.runs.is_empty() && self.over.is_empty() { return (swap, lay); }
        let stale: Vec<Key> = self.over.keys().filter(|k| !self.runs.contains_key(k)).copied().collect(); let mut keys: Vec<Key> = self.runs.keys().copied().collect(); keys.sort(); let mut fresh: HashMap<Key, Rc<Style>> = HashMap::new();
        for k in &stale { fresh.insert(*k, self.over[k].clone()); }
        for k in keys {
            let r = self.runs.get_mut(&k).unwrap(); let Some(t) = r.target.clone().or_else(|| slot(s, k).cloned()) else { self.runs.remove(&k); continue }; r.target = Some(t.clone()); let mut o = (*t).clone(); let mut bits = 0u32;
            let fired = &mut self.fired; r.tr.retain(|x| { let e = secs(x.start, now) - x.delay; bits |= 1 << x.bit; if e >= x.dur { fired.push(Fired { key: k, kind: "transitionend", name: x.name.clone(), time: x.dur, js: 0 }); return false; } mix(&mut o, &x.from, &x.to, x.bit, if e <= 0.0 { 0.0 } else { x.ease.at(e / x.dur) }); true });
            for a in &mut r.an {
                if a.base != Rc::as_ptr(&t) { a.base = Rc::as_ptr(&t); a.frames = a.src.as_ref().map(|f| f.iter().map(|(p, l)| { let mut m = 0; for d in l.iter() { m |= mask(&d.name); } let st = (book.build)(&t, l); let e = l.iter().any(|d| d.name.ends_with("animation-timing-function")).then(|| st.motion.as_ref().and_then(|m| m.aease.first().copied())).flatten(); (*p, m, Rc::new(st), e) }).collect()); }
                let mut run = secs(a.start, now); if a.spec.held { run = *a.held.get_or_insert(run); } else if let Some(h) = a.held.take() { if let Some(t) = now.checked_sub(std::time::Duration::from_secs_f32(h)) { a.start = t; } run = h; }
                let e = run - a.spec.delay; let total = a.spec.dur * a.spec.count; if e < 0.0 && a.spec.fill & 2 == 0 { continue; } if e >= 0.0 && !a.began { a.began = true; self.fired.push(Fired { key: k, kind: "animationstart", name: a.spec.name.clone(), time: 0.0, js: a.js }); }
                let over = e >= total || a.spec.dur <= 0.0 && e >= 0.0; if over && !a.ended { a.ended = true; self.fired.push(Fired { key: k, kind: "animationend", name: a.spec.name.clone(), time: total, js: a.js }); } let fr = a.frames.as_ref(); if over && a.spec.fill & 1 == 0 { for x in fr.into_iter().flatten() { bits |= x.1; } continue; }
                let (n, mut p) = if e <= 0.0 { (0.0, 0.0) } else if over { let c = a.spec.count; if c.fract() == 0.0 && c > 0.0 { (c - 1.0, 1.0) } else { (c.floor(), c.fract()) } } else { let q = e / a.spec.dur; (q.floor(), q.fract()) }; let odd = n % 2.0 == 1.0; if match a.spec.dir { 1 => true, 2 => odd, 3 => !odd, _ => false } { p = 1.0 - p; }
                let Some(fr) = fr else { continue }; let mut all = 0; for x in fr { all |= x.1; } bits |= all; let base = Rc::new(o.clone());
                for bit in 0..PROPS.len() as u32 { if all & (1 << bit) == 0 { continue; } let (mut lo, mut hi) = ((0.0, &base, None), (1.0, &base, None)); for x in fr.iter().filter(|x| x.1 & (1 << bit) != 0) { if x.0 <= p { lo = (x.0, &x.2, x.3); } } for x in fr.iter().rev().filter(|x| x.1 & (1 << bit) != 0) { if x.0 > p || x.0 >= 1.0 && p >= 1.0 { hi = (x.0, &x.2, x.3); } }
                    let q = if hi.0 > lo.0 { (p - lo.0) / (hi.0 - lo.0) } else { 1.0 }; let q = lo.2.unwrap_or(a.spec.ease).at(q); if mix(&mut o, lo.1, hi.1, bit, q).is_none() { let from = if q < 0.5 { lo.1 } else { hi.1 }; mix(&mut o, from, from, bit, 1.0); } }
            }
            r.an.retain(|a| !(a.ended && a.spec.fill & 1 == 0 && a.js != 0)); lay |= bits & !PAINT != 0; if bits & INHERIT != 0 && k.1 == 0 { self.spread(d, s, k.0, &t, &o, bits & INHERIT, &mut fresh); }
            fresh.insert(k, Rc::new(o)); let r = &self.runs[&k]; if r.tr.is_empty() && r.an.is_empty() { self.runs.remove(&k); }
        }
        let gone: Vec<Key> = self.over.keys().filter(|k| !fresh.contains_key(k)).copied().collect(); for k in gone { fresh.insert(k, self.over[&k].clone()); }
        for (k, v) in fresh { let Some(cur) = slot(s, k).cloned() else { continue }; let t = self.over.get(&k).cloned().unwrap_or_else(|| cur.clone()); if self.runs.contains_key(&k) || !Rc::ptr_eq(&v, &t) { if self.over.insert(k, t).is_none() { lay = true; } } else { self.over.remove(&k); lay = true; } swap.insert(Rc::as_ptr(&cur), v.clone()); put(s, k, v); }
        (swap, lay)
    }
    /// Унаследованные цвет и видимость меняются и у потомков, пока те не заданы у них самих
    fn spread(&self, d: &Dom, s: &Styles, n: Id, t: &Style, o: &Style, bits: u32, fresh: &mut HashMap<Key, Rc<Style>>) {
        let mut st: Vec<(Id, u32)> = vec![(n, bits)]; let mut left = 20_000; while let Some((x, bits)) = st.pop() { let kids = d.kids(x); for k in kids.iter().map(|&c| (c, 0)).chain([(x, 1), (x, 2)]) {
            left -= 1; if left == 0 { return; } let Some(c) = self.target(s, k) else { continue }; let mut b = 0; for i in 0..32 { if bits & (1 << i) != 0 && same(c, t, i) && !self.runs.get(&k).is_some_and(|r| r.tr.iter().any(|t| t.bit == i)) { b |= 1 << i; } } if b == 0 { continue; }
            let mut v = fresh.get(&k).map(|f| (**f).clone()).unwrap_or_else(|| (**c).clone()); for i in 0..32 { if b & (1 << i) != 0 { mix(&mut v, o, o, i, 1.0); } } fresh.insert(k, Rc::new(v)); if k.1 == 0 { st.push((k.0, b)); } } }
    }
    /// Нужен ли следующий кадр: 0 — нет, 1 — только бесконечные анимации, 2 — есть конечные. seen — виден ли узел
    pub fn busy(&self, mut seen: impl FnMut(Id) -> bool) -> u8 { let mut r = 0; for (k, x) in &self.runs { if !x.tr.is_empty() { return 2; } for a in &x.an { if a.ended || a.spec.held && a.held.is_some() { continue; } if a.spec.count.is_finite() { return 2; } if r == 0 && seen(k.0) { r = 1; } } } r }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn eases() { assert!((EASE.at(0.5) - 0.8024).abs() < 0.002); assert_eq!(Ease::Steps(4.0, false).at(0.6), 0.5); assert_eq!(Ease::Bez(0.0, 0.0, 1.0, 1.0).at(0.3), 0.3); }
    #[test]
    fn reads_lists() { let mut m = Motion::default(); apply(&mut m, "transition", &crate::css::tokenize("opacity .3s ease-in 50ms, transform 200ms")).unwrap(); assert_eq!(m.trans(0), Some((0.3, 0.05, Ease::Bez(0.42, 0.0, 1.0, 1.0)))); assert_eq!(m.trans(4), Some((0.2, 0.0, EASE))); assert_eq!(m.trans(2), None); apply(&mut m, "animation", &crate::css::tokenize("spin 1s linear infinite alternate both")).unwrap(); let s = &m.specs()[0]; assert_eq!((&*s.name, s.count, s.dir, s.fill), ("spin", f32::INFINITY, 2, 3)); assert!(m.moves()); }
    #[test]
    fn mixes() { assert_eq!(hue(0x000000ff, 0xffffffff, 0.5), 0x808080ff); assert_eq!(hue(CLEAR, 0xff0000ff, 0.5), 0xff000080); assert_eq!(len(&L::Px(10.0), &L::Pct(50.0), 0.5).unwrap().px(Some(100.0)), Some(30.0)); assert!(len(&L::Auto, &L::Px(1.0), 0.5).is_none()); }
}
