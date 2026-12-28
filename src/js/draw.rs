//! Операции холста для скриптов: цвета, шрифты, картинки и пиксели. Сам рисунок — в canvas.rs.
use super::bind::{dom_err, nid, node, num, st};
use super::lib::{bytes, m, typed, u8a};
use super::vm::{Value::{self, *}, *};
use crate::canvas::{Canvas, Ink, MODES};
use crate::css::{tokenize, Env};
use crate::dom::Id;
use crate::layout::{canvas_size, image_src};
use crate::paint::R as Rect;
use crate::style::{color, Color, Cx, Style};
use crate::text::{FontKey, Fonts};
use std::rc::Rc;

fn cx() -> Cx { Cx { fs: 10.0, root: 16.0, env: Env { vw: 1280.0, vh: 720.0, dark: false, js: true } } }
fn parse(s: &str) -> Option<Color> { let t = tokenize(s.trim()); if t.len() != 1 { return None; } color(&t[0], 0xff, &cx()) }
fn shown(c: Color) -> String { if c & 255 == 255 { format!("#{:06x}", c >> 8) } else { crate::view::css_color(c) } }
/// Холст узла; размер всегда соответствует атрибутам
pub fn on<T>(vm: &mut Vm, n: Id, f: impl FnOnce(&mut Canvas, &mut Fonts) -> T) -> Option<T> {
    let (w, h) = canvas_size(&vm.host.dom, n); let v = vm.host.view.clone()?; let mut v = v.borrow_mut(); let v = &mut *v; let c = v.canvas.entry(n).or_insert_with(|| Canvas::new(w, h)); if (c.w, c.h) != (w, h) { if c.gl.is_some() { (c.w, c.h) = (w, h); c.refit(); } else { *c = Canvas::new(w, h); } } let r = f(c, &mut v.fonts); if c.changed() { vm.host.paint = true; } Some(r)
}
fn nums(vm: &mut Vm, a: Args, i: usize) -> R<Vec<f32>> { (i..a.n as usize).map(|k| { let v = vm.arg(a, k); vm.to_num(&v).map(|x| x as f32) }).collect() }
/// Источник рисунка: ключ картинки, размер, чужой ли он
pub enum Src { Pic(std::sync::Arc<crate::img::Img>, bool), Canvas(Id), /// кадр видео
    Film(std::sync::Arc<crate::mf::Pic>, bool), Wait }
pub fn source(vm: &mut Vm, n: Id) -> Src {
    if vm.host.dom.tag(n) == "canvas" { return Src::Canvas(n); }
    if vm.host.dom.tag(n) == "video" { return vm.host.view.as_ref().and_then(|v| v.borrow().media.get(&n).and_then(|m| { let s = m.core.st.lock().unwrap(); s.film.clone().map(|p| Src::Film(p, s.far)) })).unwrap_or(Src::Wait); }
    let Some(u) = image_src(&vm.host.dom, n) else { return Src::Wait }; let (k, far) = if u.starts_with("data:") { (u, false) } else { let Some(u) = vm.host.base.join(&u) else { return Src::Wait }; let p = &vm.host.url; let far = vm.host.opaque() || (&u.scheme, &u.host, u.port) != (&p.scheme, &p.host, p.port); (u.to_string(), far) };
    let i = vm.host.view.as_ref().and_then(|v| v.borrow().data.get(&k).cloned()); match i { Some(i) => Src::Pic(i, far && !vm.host.view.as_ref().is_some_and(|v| v.borrow().cors.contains(&k))), None => Src::Wait }
}
pub fn install(vm: &mut Vm, d: Gc) {
    macro_rules! f { ($n:literal, $c:expr) => { m(vm, d, $n, 0, $c); } }
    f!("cv", |vm, _, a| { let n = node(vm, a, 0)?; let o = st(vm, a, 1)?; let l = nums(vm, a, 2)?; Ok(Num(on(vm, n, |c, _| c.op(&o, &l)).unwrap_or(0.0) as f64)) });
    f!("cvReset", |vm, _, a| { let n = node(vm, a, 0)?; if let Some(v) = vm.host.view.clone() { v.borrow_mut().canvas.remove(&n); } on(vm, n, |c, _| { c.op("clearRect", &[0.0; 4]); }); Ok(Undef) });
    f!("cvMode", |vm, _, a| { let n = node(vm, a, 0)?; let s = st(vm, a, 1)?; let Some(i) = MODES.iter().position(|m| *m == s) else { return Ok(Bool(false)) }; on(vm, n, |c, _| c.op("mode", &[i as f32])); Ok(Bool(true)) });
    // 0 — заливка, 1 — обводка, 2 — тень
    f!("cvInk", |vm, _, a| { let n = node(vm, a, 0)?; let k = num(vm, a, 1)? as usize; let s = st(vm, a, 2)?; let Some(c) = parse(&s) else { return Ok(Null) }; on(vm, n, |x, _| if k == 2 { x.shade(c) } else { x.ink(k, Ink::Color(c)) }); Ok(Value::s(&shown(c))) });
    f!("cvGrad", |vm, _, a| { let n = node(vm, a, 0)?; let k = num(vm, a, 1)? as usize; let kind = num(vm, a, 2)? as u8; let mut p = [0f32; 6]; for (i, x) in p.iter_mut().enumerate() { *x = num(vm, a, 3 + i)? as f32; } let mut s = vec![]; let mut i = 9; while i + 1 < a.n as usize { let o = num(vm, a, i)? as f32; let c = st(vm, a, i + 1)?; s.push((o, parse(&c).unwrap_or(0))); i += 2; } s.sort_by(|a, b| a.0.total_cmp(&b.0));
        on(vm, n, |x, _| x.ink(k, match kind { 0 => Ink::Linear([p[0], p[1], p[2], p[3]], s), 1 => Ink::Radial(p, s), _ => Ink::Color(s.first().map(|s| s.1).unwrap_or(0)) })); Ok(Undef) });
    f!("cvPat", |vm, _, a| { let n = node(vm, a, 0)?; let k = num(vm, a, 1)? as usize; let o = node(vm, a, 2)?; let r = st(vm, a, 3)?; let (px, far) = match source(vm, o) { Src::Pic(i, far) => (i.decode(i.w, i.h), far), Src::Canvas(o) => on(vm, o, |c, _| (c.pixels(), c.tainted)).unwrap_or((None, false)), Src::Film(p, far) => (Some(p.pixels(p.w as f32, p.h as f32)), far), Src::Wait => (None, false) }; let Some(px) = px else { return Ok(Undef) }; on(vm, n, |c, _| { c.tainted |= far; c.ink(k, Ink::Pattern(Rc::new(px), r != "repeat-y" && r != "no-repeat", r != "repeat-x" && r != "no-repeat")); }); Ok(Undef) });
    f!("cvFont", |vm, _, a| { let n = node(vm, a, 0)?; let s = st(vm, a, 1)?; let Some(v) = vm.host.view.clone() else { return Ok(Null) }; let k = { let v = v.borrow(); let mut x = Style::initial(); x.fs = 10.0; let t = tokenize(&s); let p = x.clone(); if crate::style::apply(&mut x, &p, "font", &t, &cx(), &|l| v.fonts.resolve(l)).is_none() { return Ok(Null); } FontKey::of(&x) }; on(vm, n, |c, _| c.font(k)); Ok(Bool(true)) });
    f!("cvText", |vm, _, a| { let n = node(vm, a, 0)?; let t = st(vm, a, 1)?; let (x, y) = (num(vm, a, 2)? as f32, num(vm, a, 3)? as f32); let mx = if let Undef = vm.arg(a, 4) { None } else { Some(num(vm, a, 4)? as f32) }; let s = vm.arg(a, 5).truthy(); on(vm, n, |c, f| c.text(f, &t, x, y, mx, s)); Ok(Undef) });
    f!("cvMeas", |vm, _, a| { let n = node(vm, a, 0)?; let t = st(vm, a, 1)?; let l = on(vm, n, |c, f| c.measure(f, &t)).unwrap_or([0.0; 7]); let l = l.iter().map(|x| Num(*x as f64)).collect(); Ok(vm.array(l)) });
    f!("cvSvg", |vm, _, a| { let n = node(vm, a, 0)?; let t = st(vm, a, 1)?; on(vm, n, |c, _| c.svg(&t)); Ok(Undef) });
    // Размер источника: [ширина, высота] или null, если он ещё не загружен
    f!("cvSrc", |vm, _, a| { let v = vm.arg(a, 0); let Some(o) = nid(vm, &v) else { return Ok(Null) }; let (w, h) = match source(vm, o) { Src::Pic(i, _) => (i.w, i.h), Src::Canvas(o) => canvas_size(&vm.host.dom, o), Src::Film(p, _) => (p.w, p.h), Src::Wait => return Ok(Null) }; Ok(vm.array(vec![Num(w as f64), Num(h as f64)])) });
    f!("cvImg", |vm, _, a| { let n = node(vm, a, 0)?; let o = node(vm, a, 1)?; let l = nums(vm, a, 2)?; if l.len() < 8 || l.iter().any(|x| !x.is_finite()) { return Ok(Undef); } let (s, d) = (Rect::new(l[0], l[1], l[2], l[3]), Rect { x: l[4], y: l[5], w: l[6], h: l[7] });
        match source(vm, o) { Src::Pic(i, far) => { on(vm, n, |c, _| { c.tainted |= far; c.picture(i.id, &mut || i.decode(i.w, i.h), s, d); }); } Src::Canvas(o) => { let Some((Some(p), t)) = on(vm, o, |c, _| (c.pixels(), c.tainted)) else { return Ok(Undef) }; let mut p = Some(p); on(vm, n, |c, _| { c.tainted |= t; c.picture(0, &mut || p.take(), s, d); }); }
            Src::Film(p, far) => { on(vm, n, |c, _| { c.tainted |= far; let z = c.zoom(); let (tw, th) = (p.w as f32 * d.w.abs() * z / s.w.max(1.0), p.h as f32 * d.h.abs() * z / s.h.max(1.0)); let q = p.pixels(tw, th); let (kx, ky) = (q.w as f32 / p.w as f32, q.h as f32 / p.h as f32); let mut q = Some(q); c.picture(0, &mut || q.take(), Rect::new(s.x * kx, s.y * ky, s.w * kx, s.h * ky), d); }); } Src::Wait => {} } Ok(Undef) });
    fn dirty(vm: &mut Vm, n: Id) -> R<()> { if on(vm, n, |c, _| c.tainted) == Some(true) { dom_err(vm, "SecurityError", "The canvas has been tainted by cross-origin data.") } else { Ok(()) } }
    f!("cvGet", |vm, _, a| { let n = node(vm, a, 0)?; dirty(vm, n)?; let (x, y, w, h) = (num(vm, a, 1)? as i32, num(vm, a, 2)? as i32, num(vm, a, 3)? as u32, num(vm, a, 4)? as u32); if w as u64 * h as u64 > 64_000_000 { return vm.rerr("Out of memory at ImageData creation"); } let b = on(vm, n, |c, _| c.get(x, y, w, h)).unwrap_or_default(); let l = b.len(); let g = super::lib::buffer(vm, b); Ok(Obj(typed(vm, 2, g, 0, l))) });
    f!("cvPut", |vm, _, a| { let n = node(vm, a, 0)?; let v = vm.arg(a, 1); let Some(b) = bytes(vm, &v) else { return Ok(Undef) }; let mut l = [0i32; 8]; for (i, x) in l.iter_mut().enumerate() { *x = num(vm, a, 2 + i)? as i32; } on(vm, n, |c, _| c.put(&b, l[0].max(0) as u32, l[1].max(0) as u32, l[2], l[3], (l[4], l[5], l[6], l[7]))); Ok(Undef) });
    f!("cvPng", |vm, _, a| { let n = node(vm, a, 0)?; dirty(vm, n)?; let p = on(vm, n, |c, _| { c.op("clearRect", &[0.0; 4]); c.pixels() }).flatten(); match p.and_then(|p| crate::img::png(&p)) { Some(b) => Ok(u8a(vm, b)), None => Ok(Null) } });
}
