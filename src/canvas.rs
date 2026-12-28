//! Холст <canvas>: рисует Direct2D в обычную память, без видеокарты. Состояние, контур и отсечения хранятся здесь, скрипты только вызывают операции.
use crate::gfx::{col, mat, pt, Pb, Pen};
use crate::img::{Img, Pixels};
use crate::paint::R;
use crate::style::Color;
use crate::svg::{mul, M};
use crate::text::{make_layout, FontKey, Fonts};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use windows::core::*;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Graphics::Direct2D::{Common::*, *};
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::Graphics::Imaging::*;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg { M(f32, f32), L(f32, f32), C([f32; 6]), Z }
#[derive(Clone, Default)]
pub struct Path { pub v: Vec<Seg>, at: (f32, f32), start: (f32, f32), open: bool }
/// Дуга эллипса кривыми Безье: центр, радиусы, поворот, начальный угол и размах
fn arc(cx: f32, cy: f32, rx: f32, ry: f32, rot: f32, a0: f32, sweep: f32, mut f: impl FnMut([f32; 6])) {
    let n = (sweep.abs() / std::f32::consts::FRAC_PI_2 - 1e-4).ceil().max(1.0); let d = sweep / n; let k = 4.0 / 3.0 * (d / 4.0).tan(); let (sr, cr) = rot.sin_cos();
    let p = |x: f32, y: f32| (cx + x * rx * cr - y * ry * sr, cy + x * rx * sr + y * ry * cr);
    for i in 0..n as i32 { let (s0, c0) = (a0 + d * i as f32).sin_cos(); let (s1, c1) = (a0 + d * (i + 1) as f32).sin_cos(); let (a, b, e) = (p(c0 - k * s0, s0 + k * c0), p(c1 + k * s1, s1 - k * c1), p(c1, s1)); f([a.0, a.1, b.0, b.1, e.0, e.1]); }
}
fn tp(m: M, x: f32, y: f32) -> (f32, f32) { (m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]) }
fn inv(m: M) -> Option<M> { let d = m[0] * m[3] - m[1] * m[2]; if !d.is_finite() || d.abs() < 1e-9 { return None; } Some([m[3] / d, -m[1] / d, -m[2] / d, m[0] / d, (m[2] * m[5] - m[3] * m[4]) / d, (m[1] * m[4] - m[0] * m[5]) / d]) }
impl Path {
    fn end(&self) -> Option<(f32, f32)> { (!self.v.is_empty()).then_some(self.at) }
    fn go(&mut self, x: f32, y: f32) { self.v.push(Seg::M(x, y)); self.at = (x, y); self.start = self.at; self.open = true; }
    fn to(&mut self, x: f32, y: f32) { if self.v.is_empty() { self.go(x, y); return; } if !self.open { let s = self.start; self.go(s.0, s.1); } self.v.push(Seg::L(x, y)); self.at = (x, y); }
    fn curve(&mut self, c: [f32; 6]) { if self.v.is_empty() { self.go(c[0], c[1]); } else if !self.open { let s = self.start; self.go(s.0, s.1); } self.v.push(Seg::C(c)); self.at = (c[4], c[5]); }
    fn close(&mut self) { if self.open { self.v.push(Seg::Z); self.at = self.start; self.open = false; } }
    fn map(&self, m: M) -> Vec<Seg> { self.v.iter().map(|s| match *s { Seg::M(x, y) => { let p = tp(m, x, y); Seg::M(p.0, p.1) } Seg::L(x, y) => { let p = tp(m, x, y); Seg::L(p.0, p.1) } Seg::C(c) => { let (a, b, d) = (tp(m, c[0], c[1]), tp(m, c[2], c[3]), tp(m, c[4], c[5])); Seg::C([a.0, a.1, b.0, b.1, d.0, d.1]) } Seg::Z => Seg::Z }).collect() }
}
impl Pen for Path {
    fn opened(&self) -> bool { self.open }
    fn mv(&mut self, x: f32, y: f32) { self.go(x, y); } fn ln(&mut self, x: f32, y: f32) { self.to(x, y); }
    fn cb(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) { self.curve([a, b, c, d, x, y]); }
    fn qd(&mut self, a: f32, b: f32, x: f32, y: f32) { let p = self.end().unwrap_or((a, b)); self.curve([p.0 + (a - p.0) * 2.0 / 3.0, p.1 + (b - p.1) * 2.0 / 3.0, x + (a - x) * 2.0 / 3.0, y + (b - y) * 2.0 / 3.0, x, y]); }
    /// Дуга SVG задана концами, а не центром
    fn arc(&mut self, rx: f32, ry: f32, rot: f32, large: bool, cw: bool, x: f32, y: f32) {
        let p = self.end().unwrap_or((x, y)); let (mut rx, mut ry) = (rx.abs(), ry.abs()); let (s, c) = rot.to_radians().sin_cos(); let (dx, dy) = ((p.0 - x) / 2.0, (p.1 - y) / 2.0); let (u, v) = (c * dx + s * dy, -s * dx + c * dy);
        let l = u * u / (rx * rx) + v * v / (ry * ry); if l > 1.0 { rx *= l.sqrt(); ry *= l.sqrt(); }
        let q = ((rx * rx * ry * ry - rx * rx * v * v - ry * ry * u * u) / (rx * rx * v * v + ry * ry * u * u)).max(0.0).sqrt() * if large == cw { -1.0 } else { 1.0 }; if !q.is_finite() { self.to(x, y); return; }
        let (a, b) = (q * rx * v / ry, -q * ry * u / rx); let (cx, cy) = (c * a - s * b + (p.0 + x) / 2.0, s * a + c * b + (p.1 + y) / 2.0); let a0 = ((v - b) / ry).atan2((u - a) / rx); let a1 = ((-v - b) / ry).atan2((-u - a) / rx); let mut w = a1 - a0;
        let t = std::f32::consts::TAU; if cw && w < 0.0 { w += t; } if !cw && w > 0.0 { w -= t; } let mut o = vec![]; arc(cx, cy, rx, ry, rot.to_radians(), a0, w, |c| o.push(c)); for c in o { self.curve(c); }
    }
    fn fin(&mut self, close: bool) { if close { self.close(); } }
}

#[derive(Clone)]
pub enum Ink { Color(Color), Linear([f32; 4], Vec<(f32, Color)>), Radial([f32; 6], Vec<(f32, Color)>), Pattern(Rc<Pixels>, bool, bool) }
#[derive(Clone)]
struct St { m: M, ink: [Ink; 2], lw: f32, cap: u8, join: u8, miter: f32, dash: Vec<f32>, doff: f32, alpha: f32, mode: u8, shadow: (Color, f32, f32, f32), font: FontKey, align: u8, base: u8, smooth: bool, clips: Vec<(Rc<Vec<Seg>>, bool, Option<R>)> }
pub struct Canvas { pub w: u32, pub h: u32, id: u64, pub tainted: bool, /// холст рисует WebGL
    pub gl: Option<u32>, fresh: bool, rt: Option<ID2D1RenderTarget>, bmp: Option<IWICBitmap>, on: bool, tmp: Option<(IWICBitmap, ID2D1RenderTarget)>, st: St, stack: Vec<St>, pub path: Path, spare: Vec<Path>, imgs: HashMap<u64, ID2D1Bitmap>, snap: Option<Arc<Img>> }

fn d2() -> Result<ID2D1Factory> { thread_local!(static F: std::cell::OnceCell<ID2D1Factory> = const { std::cell::OnceCell::new() }); F.with(|f| { if let Some(x) = f.get() { return Ok(x.clone()); } let x: ID2D1Factory = unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? }; let _ = f.set(x.clone()); Ok(x) }) }
fn target(w: u32, h: u32) -> Result<(IWICBitmap, ID2D1RenderTarget)> {
    unsafe {
        let b = crate::img::wic()?.CreateBitmap(w, h, &GUID_WICPixelFormat32bppPBGRA, WICBitmapCacheOnLoad)?;
        let p = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: PF, dpiX: 96.0, dpiY: 96.0, usage: D2D1_RENDER_TARGET_USAGE_NONE, minLevel: D2D1_FEATURE_LEVEL_DEFAULT };
        let r = d2()?.CreateWicBitmapRenderTarget(&b, &p)?; r.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE); Ok((b, r))
    }
}
const PF: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
const ID: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
fn rf(r: R) -> D2D_RECT_F { D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h } }
fn geometry(v: &[Seg], evenodd: bool) -> Result<ID2D1Geometry> {
    unsafe {
        let g = d2()?.CreatePathGeometry()?; let s = g.Open()?; s.SetFillMode(if evenodd { D2D1_FILL_MODE_ALTERNATE } else { D2D1_FILL_MODE_WINDING }); let mut p = Pb::new(s);
        for x in v { match *x { Seg::M(x, y) => p.mv(x, y), Seg::L(x, y) => p.ln(x, y), Seg::C(c) => p.cb(c[0], c[1], c[2], c[3], c[4], c[5]), Seg::Z => p.fin(true) } }
        p.fin(false); p.s.Close()?; g.cast()
    }
}
/// Прямоугольник без поворота
fn as_rect(v: &[Seg]) -> Option<R> { let (Seg::M(a, b), Seg::L(c, d), Seg::L(e, f), Seg::L(g, h), Seg::Z) = (*v.first()?, *v.get(1)?, *v.get(2)?, *v.get(3)?, *v.get(4)?) else { return None }; (v.len() == 5 && b == d && c == e && f == h && g == a).then(|| R::new(a.min(c), b.min(f), (c - a).abs(), (f - b).abs())) }
fn bounds(v: &[Seg]) -> R { let (mut a, mut b, mut c, mut d) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN); let mut p = |x: f32, y: f32| { a = a.min(x); b = b.min(y); c = c.max(x); d = d.max(y); }; for s in v { match *s { Seg::M(x, y) | Seg::L(x, y) => p(x, y), Seg::C(q) => { p(q[0], q[1]); p(q[2], q[3]); p(q[4], q[5]); } Seg::Z => {} } } if c < a { R::default() } else { R::new(a, b, c - a, d - b) } }

/// Запись пикселей участка битовой карты
fn with<T>(b: &IWICBitmap, r: (i32, i32, i32, i32), f: impl FnOnce(&mut [u8], usize) -> T) -> Option<T> {
    unsafe { let k = b.Lock(&WICRect { X: r.0, Y: r.1, Width: r.2, Height: r.3 }, (WICBitmapLockRead.0 | WICBitmapLockWrite.0) as u32).ok()?; let s = k.GetStride().ok()? as usize; let (mut n, mut p) = (0u32, std::ptr::null_mut()); k.GetDataPointer(&mut n, &mut p).ok()?; Some(f(std::slice::from_raw_parts_mut(p, n as usize), s)) }
}
fn blend(mode: u8, s: [f32; 4], d: [f32; 4]) -> [f32; 4] {
    let (sa, da) = (s[3], d[3]); let mut o = [0f32; 4];
    for i in 0..4 { let (s, d) = (s[i], d[i]); let over = s * (1.0 - da) + d * (1.0 - sa); let (mul, scr) = (s * d, s + d - s * d);
        let hard = |s: f32, sa: f32, d: f32, da: f32| if 2.0 * s <= sa { 2.0 * s * d } else { sa * da - 2.0 * (da - d) * (sa - s) };
        o[i] = match mode { 0 => s + d * (1.0 - sa), 1 => s * da, 2 => s * (1.0 - da), 3 => s * da + d * (1.0 - sa), 4 => d + s * (1.0 - da), 5 => d * sa, 6 => d * (1.0 - sa), 7 => d * sa + s * (1.0 - da), 8 => s + d, 9 => s, 10 => over, _ if i == 3 => sa + da - sa * da,
            11 => mul + over, 12 => scr, 13 => hard(d, da, s, sa) + over, 14 => (s * da).min(d * sa) + over, 15 => (s * da).max(d * sa) + over, 16 => (if d <= 0.0 { 0.0 } else if s >= sa { sa * da } else { sa * da * (d * sa / (da * (sa - s))).min(1.0) }) + over, 17 => (if d >= da { sa * da } else if s <= 0.0 { 0.0 } else { sa * da * (1.0 - ((da - d) * sa / (da * s)).min(1.0)) }) + over,
            18 => hard(s, sa, d, da) + over, 19 => { let (cs, cd) = (if sa > 0.0 { s / sa } else { 0.0 }, if da > 0.0 { d / da } else { 0.0 }); let b = if cs <= 0.5 { cd - (1.0 - 2.0 * cs) * cd * (1.0 - cd) } else { let g = if cd <= 0.25 { ((16.0 * cd - 12.0) * cd + 4.0) * cd } else { cd.sqrt() }; cd + (2.0 * cs - 1.0) * (g - cd) }; b * sa * da + over }
            20 => s + d - 2.0 * (s * da).min(d * sa), 21 => s + d - 2.0 * mul, _ => s + d * (1.0 - sa) }.clamp(0.0, 1.0); }
    o
}
pub const MODES: [&str; 22] = ["source-over", "source-in", "source-out", "source-atop", "destination-over", "destination-in", "destination-out", "destination-atop", "lighter", "copy", "xor", "multiply", "screen", "overlay", "darken", "lighten", "color-dodge", "color-burn", "hard-light", "soft-light", "difference", "exclusion"];
/// Размытие прозрачности: три прохода скользящим окном близки к гауссову
fn blur(a: &mut Vec<u8>, w: usize, h: usize, sigma: f32) {
    let r = ((sigma * 1.88 - 1.0) / 2.0).round().clamp(1.0, 200.0) as usize; let mut o = vec![0u8; a.len()];
    for _ in 0..3 { for (n, m, s, t) in [(h, w, 1, w), (w, h, w, 1)] {
        for j in 0..n { let at = |i: usize| i * s + j * t; let mut sum: u32 = (0..r.min(m)).map(|i| a[at(i)] as u32).sum(); for i in 0..m { if i + r < m { sum += a[at(i + r)] as u32; } if i > r { sum -= a[at(i - r - 1)] as u32; } o[at(i)] = (sum / (2 * r as u32 + 1)) as u8; } }
        std::mem::swap(a, &mut o);
    } }
}

impl Drop for Canvas { fn drop(&mut self) { if let Some(g) = self.gl { crate::gl::close(g); } } }
impl Canvas {
    pub fn new(w: u32, h: u32) -> Canvas {
        let font = FontKey::new("Segoe UI", 10.0, 400);
        let st = St { m: ID, ink: [Ink::Color(0xff), Ink::Color(0xff)], lw: 1.0, cap: 0, join: 0, miter: 10.0, dash: vec![], doff: 0.0, alpha: 1.0, mode: 0, shadow: (0, 0.0, 0.0, 0.0), font, align: 0, base: 0, smooth: true, clips: vec![] };
        Canvas { w, h, id: crate::img::next_id(), tainted: false, gl: None, fresh: true, rt: None, bmp: None, on: false, tmp: None, st, stack: vec![], path: Path::default(), spare: vec![], imgs: HashMap::new(), snap: None }
    }
    pub fn changed(&self) -> bool { match self.gl { Some(g) => crate::gl::with(g, |g| g.fresh).unwrap_or(false), None => self.fresh } }
    /// Отдаёт холст под WebGL
    pub fn webgl(&mut self, two: bool, want: crate::gl::Want) -> Option<u32> { if self.gl.is_some() || self.w == 0 || self.h == 0 { return None; } let g = crate::gl::open(two, self.w, self.h, want)?; self.gl = Some(g); Some(g) }
    pub fn refit(&mut self) { let (w, h) = (self.w, self.h); if let Some(g) = self.gl { crate::gl::with(g, |g| g.resize(w, h)); } }
    fn ready(&mut self) -> Option<ID2D1RenderTarget> {
        if self.w == 0 || self.h == 0 || self.w > 16384 || self.h > 16384 || self.w as u64 * self.h as u64 > 40_000_000 { return None; }
        if self.rt.is_none() { let (b, r) = target(self.w, self.h).ok()?; self.bmp = Some(b); self.rt = Some(r); }
        let r = self.rt.clone()?; if !self.on { unsafe { r.BeginDraw(); } self.on = true; } self.fresh = true; Some(r)
    }
    fn rest(&mut self) { if std::mem::take(&mut self.on) { if let Some(r) = &self.rt { unsafe { if r.EndDraw(None, None).is_err() { self.rt = None; self.bmp = None; self.tmp = None; self.imgs.clear(); } } } } }
    /// Картинка для показа на странице
    pub fn image(&mut self) -> Option<Arc<Img>> { if let Some(g) = self.gl { if self.changed() || self.snap.is_none() { if let Some(p) = crate::gl::with(g, |g| { let p = g.frame(); g.shown(); p }).flatten() { self.snap = Some(Arc::new(Img::raw(self.id, p))); } } return self.snap.clone(); } if self.fresh || self.snap.is_none() { self.fresh = false; let p = self.pixels()?; self.snap = Some(Arc::new(Img::raw(self.id, p))); } self.snap.clone() }
    /// Все пиксели (BGRA, умноженные на прозрачность)
    pub fn pixels(&mut self) -> Option<Pixels> { if let Some(g) = self.gl { return crate::gl::with(g, |g| { let f = g.fresh; let p = g.frame(); g.fresh = f; p }).flatten(); } self.rest(); let b = self.bmp.clone()?; let mut data = vec![0u8; self.w as usize * self.h as usize * 4]; unsafe { b.CopyPixels(std::ptr::null(), self.w * 4, &mut data).ok()?; } Some(Pixels { w: self.w, h: self.h, data }) }

    fn brush(&self, rt: &ID2D1RenderTarget, k: usize, over: Option<Color>, m: M) -> Option<ID2D1Brush> {
        let a = self.st.alpha; let m = &mat(m); let pr = D2D1_BRUSH_PROPERTIES { opacity: a, transform: *m };
        unsafe {
            if let Some(c) = over { return rt.CreateSolidColorBrush(&col(c, a), None).ok()?.cast().ok(); }
            let stops = |s: &[(f32, Color)]| { let v: Vec<D2D1_GRADIENT_STOP> = s.iter().map(|s| D2D1_GRADIENT_STOP { position: s.0, color: col(s.1, 1.0) }).collect(); rt.CreateGradientStopCollection(&v, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok() };
            match &self.st.ink[k] {
                Ink::Color(c) => rt.CreateSolidColorBrush(&col(*c, a), None).ok()?.cast().ok(),
                Ink::Linear(p, s) => { if s.is_empty() || p[0] == p[2] && p[1] == p[3] { return None; } rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(p[0], p[1]), endPoint: pt(p[2], p[3]) }, Some(&pr), &stops(s)?).ok()?.cast().ok() }
                Ink::Radial(p, s) => { if s.is_empty() { return None; } let (c0, r0, c1, r1, s) = if p[5] >= p[2] { ((p[0], p[1]), p[2], (p[3], p[4]), p[5], s.clone()) } else { ((p[3], p[4]), p[5], (p[0], p[1]), p[2], s.iter().rev().map(|x| (1.0 - x.0, x.1)).collect()) }; if r1 <= 0.0 { return None; }
                    let s: Vec<(f32, Color)> = s.iter().map(|x| ((r0 + x.0 * (r1 - r0)) / r1, x.1)).collect(); rt.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: pt(c1.0, c1.1), gradientOriginOffset: pt(c0.0 - c1.0, c0.1 - c1.1), radiusX: r1, radiusY: r1 }, Some(&pr), &stops(&s)?).ok()?.cast().ok() }
                Ink::Pattern(p, x, y) => { let b = bitmap(rt, p)?; let e = |t: bool| if t { D2D1_EXTEND_MODE_WRAP } else { D2D1_EXTEND_MODE_CLAMP }; rt.CreateBitmapBrush(&b, Some(&D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: e(*x), extendModeY: e(*y), interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR }), Some(&pr)).ok()?.cast().ok() }
            }
        }
    }
    fn clipped(&self, rt: &ID2D1RenderTarget, f: impl FnOnce(&ID2D1RenderTarget)) {
        unsafe {
            rt.SetTransform(&mat(ID)); let mut n = vec![];
            for (v, eo, r) in &self.st.clips { if let Some(r) = r { rt.PushAxisAlignedClip(&rf(*r), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); n.push(false); } else if let Ok(g) = geometry(v, *eo) {
                let mut p = D2D1_LAYER_PARAMETERS { contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 }, geometricMask: std::mem::ManuallyDrop::new(Some(g)), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2::identity(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS_NONE }; rt.PushLayer(&p, None); std::mem::ManuallyDrop::drop(&mut p.geometricMask); n.push(true); } }
            f(rt); rt.SetTransform(&mat(ID)); for l in n.iter().rev() { if *l { rt.PopLayer(); } else { rt.PopAxisAlignedClip(); } }
        }
    }
    /// Рисует фигуру f с учётом отсечения, тени и режима наложения. b — где она может оказаться
    fn draw(&mut self, b: R, f: &dyn Fn(&Canvas, &ID2D1RenderTarget, Option<Color>)) {
        let Some(rt) = self.ready() else { return }; let (c, blur_r, ox, oy) = self.st.shadow; let shade = c & 255 != 0 && (blur_r > 0.0 || ox != 0.0 || oy != 0.0);
        if shade { let z = blur_r * 1.5 + 2.0; let r = R::new(b.x + ox.min(0.0) - z, b.y + oy.min(0.0) - z, b.w + ox.abs() + 2.0 * z, b.h + oy.abs() + 2.0 * z); self.layer(r, Some((blur_r / 2.0, ox, oy)), &|s, t| f(s, t, Some(c))); }
        if self.st.mode == 0 { let Some(rt) = (if shade { self.ready() } else { Some(rt) }) else { return }; self.clipped(&rt, |t| f(self, t, None)); return; }
        // Эти режимы меняют и то, что вокруг фигуры
        let all = matches!(self.st.mode, 1 | 2 | 5 | 7 | 9); let r = if all { R::new(0.0, 0.0, self.w as f32, self.h as f32) } else { b }; self.layer(r, None, &|s, t| f(s, t, None));
    }
    fn layer(&mut self, r: R, sh: Option<(f32, f32, f32)>, f: &dyn Fn(&Canvas, &ID2D1RenderTarget)) {
        self.rest(); let Some(bmp) = self.bmp.clone() else { return }; if self.tmp.is_none() { self.tmp = target(self.w, self.h).ok(); } let Some((tb, tr)) = self.tmp.clone() else { return };
        let (x0, y0) = (r.x.floor().clamp(0.0, self.w as f32) as i32, r.y.floor().clamp(0.0, self.h as f32) as i32); let (x1, y1) = ((r.x + r.w).ceil().clamp(0.0, self.w as f32) as i32, (r.y + r.h).ceil().clamp(0.0, self.h as f32) as i32); let q = (x0, y0, x1 - x0, y1 - y0); if q.2 <= 0 || q.3 <= 0 { return; } let (w, h) = (q.2 as usize, q.3 as usize);
        unsafe { tr.BeginDraw(); tr.SetTransform(&mat(ID)); tr.Clear(None); if sh.is_some() { f(self, &tr); } else { self.clipped(&tr, |t| f(self, t)); } if tr.EndDraw(None, None).is_err() { self.tmp = None; return; } }
        let mut src = vec![0u8; w * h * 4]; with(&tb, q, |d, s| for y in 0..h { src[y * w * 4..][..w * 4].copy_from_slice(&d[y * s..][..w * 4]); });
        if let Some((sigma, ox, oy)) = sh { // Тень: силуэт сдвигается, размывается и красится
            let c = self.st.shadow.0; let mut a = vec![0u8; w * h]; let (dx, dy) = (ox.round() as i32, oy.round() as i32); for y in 0..h as i32 { for x in 0..w as i32 { let (u, v) = (x - dx, y - dy); if u >= 0 && v >= 0 && u < w as i32 && v < h as i32 { a[(y as usize) * w + x as usize] = src[(v as usize * w + u as usize) * 4 + 3]; } } } if sigma > 0.3 { blur(&mut a, w, h, sigma); }
            let k = [(c >> 8 & 255) as u32, (c >> 16 & 255) as u32, c >> 24, 255]; for (p, a) in src.chunks_exact_mut(4).zip(&a) { for i in 0..4 { p[i] = (k[i] * *a as u32 / 255) as u8; } }
        }
        let mask = (!self.st.clips.is_empty()).then(|| { unsafe { tr.BeginDraw(); tr.SetTransform(&mat(ID)); tr.Clear(None); } self.clipped(&tr, |t| unsafe { t.Clear(Some(&col(0xffffffff, 1.0))) }); unsafe { let _ = tr.EndDraw(None, None); } let mut m = vec![0u8; w * h]; with(&tb, q, |d, s| for y in 0..h { for x in 0..w { m[y * w + x] = d[y * s + x * 4 + 3]; } }); m });
        let mode = if sh.is_some() && self.st.mode == 9 { 0 } else { self.st.mode };
        with(&bmp, q, |d, s| for y in 0..h { for x in 0..w { let i = (y * w + x) * 4; let p = &mut d[y * s + x * 4..][..4]; let m = mask.as_ref().map(|m| m[y * w + x]).unwrap_or(255); if m == 0 || src[i + 3] == 0 && matches!(mode, 0 | 3 | 4 | 6 | 8 | 10..) { continue; }
            let g = |b: &[u8]| [b[0] as f32 / 255.0, b[1] as f32 / 255.0, b[2] as f32 / 255.0, b[3] as f32 / 255.0]; let old = g(p); let mut z = g(&src[i..i + 4]); if sh.is_some() && m < 255 { for v in &mut z { *v *= m as f32 / 255.0; } }
            let n = blend(mode, z, old); let k = if sh.is_some() { 1.0 } else { m as f32 / 255.0 }; for j in 0..4 { p[j] = ((old[j] + (n[j] - old[j]) * k) * 255.0 + 0.5) as u8; } } });
        self.fresh = true;
    }
    fn fill(&mut self, eo: bool) { let v = std::mem::take(&mut self.path.v); let b = bounds(&v); let m = self.st.m; if let Ok(g) = geometry(&v, eo) { self.draw(b, &|s, t, c| if let Some(b) = s.brush(t, 0, c, m) { unsafe { t.FillGeometry(&g, &b, None); } }); } self.path.v = v; }
    fn stroke(&mut self) {
        let m = self.st.m; let Some(i) = inv(m) else { return }; let v = self.path.map(i); let k = (m[0] * m[0] + m[1] * m[1]).max(m[2] * m[2] + m[3] * m[3]).sqrt(); let b = bounds(&self.path.v).inset(-(self.st.lw * k * if self.st.join == 0 { self.st.miter.min(10.0) } else { 1.0 } + 2.0)); let Ok(g) = geometry(&v, false) else { return };
        let cap = [D2D1_CAP_STYLE_FLAT, D2D1_CAP_STYLE_ROUND, D2D1_CAP_STYLE_SQUARE][self.st.cap as usize]; let lw = self.st.lw; let dash: Vec<f32> = self.st.dash.iter().map(|d| d / lw).collect();
        let sp = D2D1_STROKE_STYLE_PROPERTIES { startCap: cap, endCap: cap, dashCap: cap, lineJoin: [D2D1_LINE_JOIN_MITER_OR_BEVEL, D2D1_LINE_JOIN_ROUND, D2D1_LINE_JOIN_BEVEL][self.st.join as usize], miterLimit: self.st.miter, dashStyle: if dash.is_empty() { D2D1_DASH_STYLE_SOLID } else { D2D1_DASH_STYLE_CUSTOM }, dashOffset: self.st.doff / lw };
        let Some(ss) = d2().ok().and_then(|d| unsafe { d.CreateStrokeStyle(&sp, (!dash.is_empty()).then_some(&dash[..])).ok() }) else { return };
        self.draw(b, &|s, t, c| if let Some(b) = s.brush(t, 1, c, ID) { unsafe { t.SetTransform(&mat(m)); t.DrawGeometry(&g, &b, lw, &ss); } });
    }
    fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) -> Path { let m = self.st.m; let mut p = Path::default(); for (i, (a, b)) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)].into_iter().enumerate() { let q = tp(m, a, b); if i == 0 { p.go(q.0, q.1) } else { p.to(q.0, q.1) } } p.close(); p }
    fn only(&mut self, p: Path, f: impl FnOnce(&mut Canvas)) { let old = std::mem::replace(&mut self.path, p); f(self); self.path = old; }

    /// Числовые операции по именам методов контекста
    pub fn op(&mut self, name: &str, a: &[f32]) -> f32 { if self.gl.is_some() { return 0.0; }
        let g = |i: usize| a.get(i).copied().unwrap_or(0.0); if a.iter().any(|x| !x.is_finite()) { return 0.0; } let m = self.st.m; let p = |x: f32, y: f32| tp(m, x, y);
        match name {
            "save" => if self.stack.len() < 10_000 { self.stack.push(self.st.clone()); }, "restore" => if let Some(s) = self.stack.pop() { self.st = s; },
            "transform" => self.st.m = mul(m, [g(0), g(1), g(2), g(3), g(4), g(5)]), "setTransform" => self.st.m = [g(0), g(1), g(2), g(3), g(4), g(5)],
            "beginPath" => self.path = Path::default(), "closePath" => self.path.close(),
            "moveTo" => { let q = p(g(0), g(1)); self.path.go(q.0, q.1); } "lineTo" => { let q = p(g(0), g(1)); self.path.to(q.0, q.1); }
            "bezierCurveTo" => { let (a, b, c) = (p(g(0), g(1)), p(g(2), g(3)), p(g(4), g(5))); self.path.curve([a.0, a.1, b.0, b.1, c.0, c.1]); }
            "quadraticCurveTo" => { let (a, b) = (p(g(0), g(1)), p(g(2), g(3))); if self.path.v.is_empty() { self.path.go(a.0, a.1); } self.path.qd(a.0, a.1, b.0, b.1); }
            // x, y, rx, ry, поворот, начало, конец, против часовой
            "ellipse" => { let t = std::f32::consts::TAU; let (a0, a1) = (g(5), g(6)); let ccw = g(7) != 0.0; let mut w = if ccw { a0 - a1 } else { a1 - a0 }; if w >= t { w = t; } else { w = w.rem_euclid(t); } if ccw { w = -w; }
                let (s, c) = a0.sin_cos(); let (rs, rc) = g(4).sin_cos(); let q = p(g(0) + c * g(2) * rc - s * g(3) * rs, g(1) + c * g(2) * rs + s * g(3) * rc); if self.path.v.is_empty() { self.path.go(q.0, q.1); } else { self.path.to(q.0, q.1); }
                if w != 0.0 && (g(2) > 0.0 || g(3) > 0.0) { let mut o = vec![]; arc(g(0), g(1), g(2), g(3), g(4), a0, w, |c| { let (a, b, d) = (p(c[0], c[1]), p(c[2], c[3]), p(c[4], c[5])); o.push([a.0, a.1, b.0, b.1, d.0, d.1]); }); for c in o { self.path.curve(c); } } }
            "arcTo" => { let Some(i) = inv(m) else { return 0.0 }; let q = self.path.end().unwrap_or(p(g(0), g(1))); let p0 = tp(i, q.0, q.1); let (p1, p2, r) = ((g(0), g(1)), (g(2), g(3)), g(4)); if self.path.v.is_empty() { self.path.go(q.0, q.1); }
                let (u, v) = ((p0.0 - p1.0, p0.1 - p1.1), (p2.0 - p1.0, p2.1 - p1.1)); let (lu, lv) = (u.0.hypot(u.1), v.0.hypot(v.1)); let cr = u.0 * v.1 - u.1 * v.0; if lu < 1e-6 || lv < 1e-6 || r <= 0.0 || cr.abs() < 1e-6 { let z = p(p1.0, p1.1); self.path.to(z.0, z.1); return 0.0; }
                let (u, v) = ((u.0 / lu, u.1 / lu), (v.0 / lv, v.1 / lv)); let half = (u.0 * v.0 + u.1 * v.1).clamp(-1.0, 1.0).acos() / 2.0; let d = r / half.tan(); let t1 = (p1.0 + u.0 * d, p1.1 + u.1 * d); let (bx, by) = (u.0 + v.0, u.1 + v.1); let bl = bx.hypot(by); let e = r / half.sin(); let c = (p1.0 + bx / bl * e, p1.1 + by / bl * e); let t2 = (p1.0 + v.0 * d, p1.1 + v.1 * d);
                let (a0, a1) = ((t1.1 - c.1).atan2(t1.0 - c.0), (t2.1 - c.1).atan2(t2.0 - c.0)); self.op("ellipse", &[c.0, c.1, r, r, 0.0, a0, a1, (cr > 0.0) as u8 as f32]); }
            "rect" => { let r = self.rect(g(0), g(1), g(2), g(3)); self.path.v.extend(r.v); self.path.at = r.start; self.path.start = r.start; self.path.open = false; }
            "fillRect" => { let r = self.rect(g(0), g(1), g(2), g(3)); self.only(r, |s| s.fill(false)); } "strokeRect" => { let r = self.rect(g(0), g(1), g(2), g(3)); self.only(r, |s| s.stroke()); }
            "clearRect" => { let r = self.rect(g(0), g(1), g(2), g(3)); let Some(rt) = self.ready() else { return 0.0 }; if let Some(q) = as_rect(&r.v) { self.clipped(&rt, |t| unsafe { t.PushAxisAlignedClip(&rf(q), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE); t.Clear(None); t.PopAxisAlignedClip(); }); }
                else { let old = (self.st.mode, self.st.ink[0].clone(), self.st.alpha, self.st.shadow.0); self.st.mode = 6; self.st.ink[0] = Ink::Color(0xff); self.st.alpha = 1.0; self.st.shadow.0 = 0; self.only(r, |s| s.fill(false)); (self.st.mode, self.st.ink[0], self.st.alpha, self.st.shadow.0) = old; } }
            "fill" => self.fill(g(0) != 0.0), "stroke" => self.stroke(),
            "clip" => { let v = self.path.v.clone(); let r = as_rect(&v); if self.st.clips.len() < 500 { self.st.clips.push((Rc::new(v), g(0) != 0.0, r)); } }
            // Path2D рисуется отдельным контуром
            "push" => { let p = std::mem::take(&mut self.path); self.spare.push(p); } "pop" => if let Some(p) = self.spare.pop() { self.path = p; },
            "lineWidth" => if g(0) > 0.0 { self.st.lw = g(0); }, "miterLimit" => if g(0) > 0.0 { self.st.miter = g(0); }, "globalAlpha" => if (0.0..=1.0).contains(&g(0)) { self.st.alpha = g(0); }, "lineDashOffset" => self.st.doff = g(0),
            "lineCap" => self.st.cap = g(0) as u8 % 3, "lineJoin" => self.st.join = g(0) as u8 % 3, "textAlign" => self.st.align = g(0) as u8, "textBaseline" => self.st.base = g(0) as u8, "imageSmoothingEnabled" => self.st.smooth = g(0) != 0.0, "mode" => self.st.mode = g(0) as u8,
            "shadowBlur" => if g(0) >= 0.0 { self.st.shadow.1 = g(0).min(400.0); }, "shadowOffsetX" => self.st.shadow.2 = g(0), "shadowOffsetY" => self.st.shadow.3 = g(0),
            "setLineDash" => { let mut d = a.to_vec(); if d.len() % 2 == 1 { d.extend(a); } if d.iter().all(|x| *x >= 0.0) { self.st.dash = if d.iter().all(|x| *x == 0.0) { vec![] } else { d }; } }
            "inPath" => return self.inside(g(0), g(1), g(2) != 0.0, false), "inStroke" => return self.inside(g(0), g(1), false, true),
            _ => {}
        }
        0.0
    }
    fn inside(&self, x: f32, y: f32, eo: bool, stroke: bool) -> f32 { let Ok(g) = geometry(&self.path.v, eo) else { return 0.0 }; unsafe { (if stroke { let k = (self.st.m[0] * self.st.m[3] - self.st.m[1] * self.st.m[2]).abs().sqrt(); g.StrokeContainsPoint(pt(x, y), self.st.lw * k, None, None, 0.25) } else { g.FillContainsPoint(pt(x, y), None, 0.25) }).is_ok_and(|b| b.as_bool()) as u8 as f32 } }
    pub fn svg(&mut self, d: &str) { let mut p = Path::default(); p.svg(d); let v = p.map(self.st.m); self.path.v.extend(v); let q = tp(self.st.m, p.at.0, p.at.1); let s = tp(self.st.m, p.start.0, p.start.1); self.path.at = q; self.path.start = s; self.path.open = p.open; }
    pub fn ink(&mut self, k: usize, i: Ink) { self.st.ink[k & 1] = i; }
    pub fn shade(&mut self, c: Color) { self.st.shadow.0 = c; }
    pub fn font(&mut self, f: FontKey) { self.st.font = f; }

    fn text_box(&self, f: &mut Fonts, t: &str) -> Option<(IDWriteTextLayout, f32, f32, DWRITE_OVERHANG_METRICS, f32, f32)> {
        let t: String = t.chars().map(|c| if c.is_whitespace() { ' ' } else { c }).collect(); let i = f.id_key(self.st.font.clone()); let l = make_layout(&f.dw, &f.get(i).format, &t, 0.0).ok()?; let (asc, desc) = (f.get(i).asc, f.get(i).desc);
        unsafe { let mut m = DWRITE_TEXT_METRICS::default(); l.GetMetrics(&mut m).ok()?; let mut lm = [DWRITE_LINE_METRICS::default()]; let mut n = 0; let _ = l.GetLineMetrics(Some(&mut lm), &mut n); let o = l.GetOverhangMetrics().ok()?; Some((l, m.widthIncludingTrailingWhitespace, lm[0].baseline, o, asc, desc)) }
    }
    /// Ширина, левый, правый, верхний и нижний края букв от точки привязки, высоты шрифта
    pub fn measure(&self, f: &mut Fonts, t: &str) -> [f32; 7] {
        let Some((_, w, base, o, asc, desc)) = self.text_box(f, t) else { return [0.0; 7] }; let dx = self.shift(w); let dy = self.lower(asc, desc); if t.trim().is_empty() { return [w, 0.0, 0.0, 0.0, 0.0, asc, desc]; }
        [w, -(dx - o.left), dx + 1e6 + o.right, base + o.top - dy, 1e4 + o.bottom - base + dy, asc - dy, desc + dy]
    }
    fn shift(&self, w: f32) -> f32 { match self.st.align { 1 => -w / 2.0, 2 => -w, _ => 0.0 } }
    fn lower(&self, asc: f32, desc: f32) -> f32 { match self.st.base { 1 => asc, 2 => (asc - desc) / 2.0, 3 => -desc, 4 => asc * 0.8, _ => 0.0 } }
    pub fn text(&mut self, f: &mut Fonts, t: &str, x: f32, y: f32, max: Option<f32>, stroke: bool) {
        if !x.is_finite() || !y.is_finite() || t.len() > 100_000 { return; } let Some((l, w, base, _, asc, desc)) = self.text_box(f, t) else { return }; let k = max.filter(|m| *m < w).map(|m| (m / w).max(0.0)).unwrap_or(1.0); let y = y + self.lower(asc, desc);
        let m = mul(self.st.m, [k, 0.0, 0.0, 1.0, x + self.shift(w * k), y - base]); let z = self.st.font.px(); let mut c = Path::default(); for (i, (a, b)) in [(-z, -z), (w + z, -z), (w + z, base * 1.5 + z), (-z, base * 1.5 + z)].into_iter().enumerate() { let q = tp(m, a, b); if i == 0 { c.go(q.0, q.1) } else { c.to(q.0, q.1) } }
        let lw = self.st.lw / 2.0; let rim: Vec<(f32, f32)> = if stroke { (0..12).map(|i| { let (s, c) = (i as f32 * std::f32::consts::TAU / 12.0).sin_cos(); (c * lw, s * lw) }).collect() } else { vec![(0.0, 0.0)] }; let um = inv(m).map(|i| mul(i, self.st.m)).unwrap_or(ID);
        self.draw(bounds(&c.v).inset(-self.st.lw), &|s, t, c| if let Some(b) = s.brush(t, stroke as usize, c, um) { unsafe { t.SetTransform(&mat(m)); for r in &rim { t.DrawTextLayout(pt(r.0, r.1), &l, &b, if c.is_none() && !stroke { D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT } else { D2D1_DRAW_TEXT_OPTIONS_NONE }); } } });
    }
    /// Картинка или другой холст: участок s источника в прямоугольник d
    /// Во сколько раз рисунок сейчас увеличен преобразованием
    pub fn zoom(&self) -> f32 { let m = self.st.m; (m[0].hypot(m[1])).max(m[2].hypot(m[3])) }
    pub fn picture(&mut self, key: u64, px: &mut dyn FnMut() -> Option<Pixels>, s: R, d: R) {
        let Some(rt) = self.ready() else { return };
        let b = match self.imgs.get(&key) { Some(b) => b.clone(), None => { let Some(b) = px().and_then(|p| bitmap(&rt, &p)) else { return }; if key != 0 { if self.imgs.len() > 40 { self.imgs.clear(); } self.imgs.insert(key, b.clone()); } b } };
        let m = self.st.m; let c = self.rect(d.x, d.y, d.w, d.h); let mode = if self.st.smooth { D2D1_BITMAP_INTERPOLATION_MODE_LINEAR } else { D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR }; let a = self.st.alpha;
        // Отрицательные размеры отражают картинку
        let (fx, fy) = (if d.w < 0.0 { -1.0 } else { 1.0 }, if d.h < 0.0 { -1.0 } else { 1.0 }); let m = mul(m, [fx, 0.0, 0.0, fy, d.x, d.y]); let to = R::new(0.0, 0.0, d.w.abs(), d.h.abs());
        self.draw(bounds(&c.v).inset(-1.0), &|_, t, over| unsafe { t.SetTransform(&mat(m)); if let Some(c) = over { if let Ok(b2) = t.CreateSolidColorBrush(&col(c, a), None) { t.FillRectangle(&rf(to), &b2); } } else { t.DrawBitmap(&b, Some(&rf(to)), a, mode, Some(&rf(s))); } });
    }
    /// Пиксели участка в порядке RGBA без умножения на прозрачность
    pub fn get(&mut self, x: i32, y: i32, w: u32, h: u32) -> Vec<u8> {
        let mut o = vec![0u8; w as usize * h as usize * 4]; let Some(p) = self.pixels() else { return o };
        for j in 0..h as i32 { for i in 0..w as i32 { let (u, v) = (x.saturating_add(i), y.saturating_add(j)); if u < 0 || v < 0 || u >= p.w as i32 || v >= p.h as i32 { continue; } let s = &p.data[(v as usize * p.w as usize + u as usize) * 4..][..4]; let a = s[3] as u32; let d = &mut o[(j as usize * w as usize + i as usize) * 4..][..4]; let k = |c: u8| if a == 0 { 0 } else { ((c as u32 * 255 + a / 2) / a).min(255) as u8 }; d.copy_from_slice(&[k(s[2]), k(s[1]), k(s[0]), s[3]]); } }
        o
    }
    pub fn put(&mut self, b: &[u8], w: u32, h: u32, x: i32, y: i32, dirty: (i32, i32, i32, i32)) {
        if self.ready().is_none() || b.len() < w as usize * h as usize * 4 { return; } self.rest(); let Some(bmp) = self.bmp.clone() else { return }; let (cw, ch) = (self.w as i32, self.h as i32);
        with(&bmp, (0, 0, cw, ch), |d, s| for j in dirty.1.max(0)..dirty.3.min(h as i32) { for i in dirty.0.max(0)..dirty.2.min(w as i32) { let (u, v) = (x.saturating_add(i), y.saturating_add(j)); if u < 0 || v < 0 || u >= cw || v >= ch { continue; } let p = &b[(j as usize * w as usize + i as usize) * 4..][..4]; let a = p[3] as u32; let k = |c: u8| ((c as u32 * a + 127) / 255) as u8; d[v as usize * s + u as usize * 4..][..4].copy_from_slice(&[k(p[2]), k(p[1]), k(p[0]), p[3]]); } });
    }
}
fn bitmap(rt: &ID2D1RenderTarget, p: &Pixels) -> Option<ID2D1Bitmap> { unsafe { rt.CreateBitmap(D2D_SIZE_U { width: p.w, height: p.h }, Some(p.data.as_ptr() as *const _), p.w * 4, &D2D1_BITMAP_PROPERTIES { pixelFormat: PF, dpiX: 96.0, dpiY: 96.0 }).ok() } }

#[cfg(test)]
mod tests {
    use super::*;
    fn px(c: &mut Canvas, x: i32, y: i32) -> [u8; 4] { c.get(x, y, 1, 1).try_into().unwrap() }
    #[test] fn draws() {
        let mut c = Canvas::new(40, 40); c.ink(0, Ink::Color(0xff0000ff)); c.op("fillRect", &[0.0, 0.0, 20.0, 20.0]); assert_eq!(px(&mut c, 5, 5), [255, 0, 0, 255]); assert_eq!(px(&mut c, 30, 5), [0; 4]);
        c.op("clearRect", &[0.0, 0.0, 10.0, 10.0]); assert_eq!(px(&mut c, 5, 5), [0; 4]); assert_eq!(px(&mut c, 15, 5), [255, 0, 0, 255]);
        c.op("save", &[]); c.op("transform", &[1.0, 0.0, 0.0, 1.0, 20.0, 20.0]); c.op("beginPath", &[]); c.op("ellipse", &[10.0, 10.0, 8.0, 8.0, 0.0, 0.0, 7.0, 0.0]); c.op("clip", &[0.0]); c.ink(0, Ink::Color(0x0000ffff)); c.op("fillRect", &[0.0, 0.0, 20.0, 20.0]); assert_eq!(px(&mut c, 30, 30), [0, 0, 255, 255]); assert_eq!(px(&mut c, 21, 21), [0; 4]); c.op("restore", &[]);
        c.op("mode", &[6.0]); c.op("fillRect", &[25.0, 25.0, 10.0, 10.0]); assert_eq!(px(&mut c, 30, 30), [0; 4]); c.op("mode", &[0.0]);
        c.op("beginPath", &[]); c.op("moveTo", &[0.0, 35.5]); c.op("lineTo", &[40.0, 35.5]); c.ink(1, Ink::Color(0x00ff00ff)); c.op("stroke", &[]); assert_eq!(px(&mut c, 3, 35), [0, 255, 0, 255]);
        c.op("beginPath", &[]); c.svg("M0 0h10v10h-10z"); assert_eq!(c.op("inPath", &[5.0, 5.0, 0.0]), 1.0); assert_eq!(c.op("inPath", &[15.0, 5.0, 0.0]), 0.0);
        let b = c.get(0, 0, 40, 40); c.put(&b, 40, 40, 0, 0, (0, 0, 40, 40)); assert_eq!(c.get(0, 0, 40, 40), b);
    }
    #[test] fn shadow_and_gradient() {
        let mut c = Canvas::new(60, 60); c.shade(0x000000ff); c.op("shadowBlur", &[8.0]); c.ink(0, Ink::Linear([20.0, 0.0, 40.0, 0.0], vec![(0.0, 0xff0000ff), (1.0, 0x0000ffff)])); c.op("fillRect", &[20.0, 20.0, 20.0, 20.0]);
        let a = px(&mut c, 21, 30); assert!(a[0] > 200 && a[2] < 60); let s = px(&mut c, 17, 30); assert!(s[3] > 20 && s[3] < 200 && s[0] == 0, "{s:?}"); assert_eq!(px(&mut c, 2, 2), [0; 4]);
    }
}
