//! Рисование через Direct2D: примитивы, текст, контуры, display list страниц.
use crate::img::{Img, Pixels};
use crate::mf::Pic;
use crate::paint::*;
use crate::style::{BStyle, Color};
use crate::svg::M;
use crate::text::*;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use windows::core::*;
use windows::Foundation::Numerics::Matrix3x2;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Direct2D::Common::*, Direct2D::*, Direct3D::*, Direct3D11::*, DirectWrite::*, Dxgi::Common::*, Dxgi::*};

pub fn col(c: Color, a: f32) -> D2D1_COLOR_F { D2D1_COLOR_F { r: (c >> 24) as f32 / 255.0, g: ((c >> 16) & 255) as f32 / 255.0, b: ((c >> 8) & 255) as f32 / 255.0, a: (c & 255) as f32 / 255.0 * a } }
pub fn pt(x: f32, y: f32) -> D2D_POINT_2F { D2D_POINT_2F { x, y } }
fn rf(r: R) -> D2D_RECT_F { D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h } }
fn rr(r: R, a: f32) -> D2D1_ROUNDED_RECT { D2D1_ROUNDED_RECT { rect: rf(r), radiusX: a, radiusY: a } }
pub fn mat(m: M) -> Matrix3x2 { Matrix3x2 { M11: m[0], M12: m[1], M21: m[2], M22: m[3], M31: m[4], M32: m[5] } }

#[derive(Clone, Copy, PartialEq)]
pub enum Al { L, C, R }

/// Меньше этого видеокарта на картинку не тратит, даже если в ней один значок
const SMALL: usize = 64 << 10;
struct Bmp { b: ID2D1Bitmap1, size: usize, used: u64, w: u32, ver: u64, /// чья это карта: картинки больше нет — не нужна и она
    of: std::sync::Weak<Img> }

/// Готовая тень: углы и по точке от каждой стороны, остальное растягивается. fill — есть ли что рисовать в середине
struct Shade { b: ID2D1Bitmap1, w: f32, h: f32, used: u64, fill: bool }
/// Расстояние до края скруглённого прямоугольника: внутри отрицательное
fn edge(x: f32, y: f32, r: R, z: f32) -> f32 { let (w, h) = (r.w / 2.0, r.h / 2.0); let (a, b) = ((x - r.x - w).abs() - w + z, (y - r.y - h).abs() - h + z); a.max(0.0).hypot(b.max(0.0)) + a.max(b).min(0.0) - z }

/// Последний кадр видео: яркость и цвет лежат в видеопамяти отдельно, в RGB их переводит видеокарта
struct Film { pic: Arc<Pic>, fresh: bool, y: Option<ID2D1Bitmap1>, c: Option<ID2D1Bitmap1>, used: std::time::Instant }
pub struct Gfx {
    pub dc: ID2D1DeviceContext, pub d2: ID2D1Factory1, pub dw: IDWriteFactory, pub dev: ID3D11Device, swap: Option<IDXGISwapChain1>, /// показ прошлого кадра закончен, можно рисовать следующий
    pub ready: Option<HANDLE>, pub free: bool, target: Option<ID2D1Bitmap1>,
    pub brush: ID2D1SolidColorBrush, round: ID2D1StrokeStyle, dash: ID2D1StrokeStyle, dot: ID2D1StrokeStyle,
    formats: HashMap<FontKey, IDWriteTextFormat>, texts: HashMap<u64, (IDWriteTextLayout, u64)>, geoms: HashMap<(usize, bool), (Arc<str>, ID2D1PathGeometry, u64)>, bmps: HashMap<u64, Bmp>, shades: std::cell::RefCell<HashMap<[i32; 12], Shade>>, films: HashMap<u64, Film>, yuv: Option<ID2D1Effect>, back: Option<(ID2D1Bitmap1, u32, u32)>, soft: Option<ID2D1Effect>,
    pub want: Vec<(Arc<Img>, u32, u32)>, asked: HashMap<u64, u32>, pub frame: u64, pub scale: f32, nest: u32, /// сколько байт картинок держать готовыми
    pub most: usize, /// насколько выше своей области рисуется страница: она видна под прозрачной панелью
    pub lift: f32, pub base: M, /// кадр на каждое N-е обновление экрана
    pub interval: u32,
}

/// Перо: строит контур по командам
pub trait Pen {
    fn opened(&self) -> bool; fn mv(&mut self, x: f32, y: f32); fn ln(&mut self, x: f32, y: f32); fn cb(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32); fn qd(&mut self, a: f32, b: f32, x: f32, y: f32); fn arc(&mut self, rx: f32, ry: f32, rot: f32, large: bool, cw: bool, x: f32, y: f32); fn fin(&mut self, close: bool);
    /// Синтаксис атрибута d из SVG
    fn svg(&mut self, d: &str) {
        let b = d.as_bytes();
        let mut i = 0;
        let (mut x, mut y, mut sx, mut sy) = (0.0f32, 0.0, 0.0, 0.0);
        let (mut cx, mut cy) = (0.0f32, 0.0f32);
        let mut cmd = b'M';
        let mut prev = b' ';
        fn num(b: &[u8], i: &mut usize) -> Option<f32> {
            while *i < b.len() && (b[*i].is_ascii_whitespace() || b[*i] == b',') { *i += 1; }
            let s = *i; let mut dot = false; let mut dig = false;
            if *i < b.len() && matches!(b[*i], b'-' | b'+') { *i += 1; }
            while *i < b.len() { match b[*i] { b'0'..=b'9' => { dig = true; *i += 1; } b'.' if !dot => { dot = true; *i += 1; } b'e' | b'E' if dig => { *i += 1; if *i < b.len() && matches!(b[*i], b'-' | b'+') { *i += 1; } dot = true; } _ => break } }
            if !dig { *i = s; return None; }
            std::str::from_utf8(&b[s..*i]).ok()?.parse().ok().filter(|v: &f32| v.is_finite())
        }
        fn flag(b: &[u8], i: &mut usize) -> Option<bool> { while *i < b.len() && (b[*i].is_ascii_whitespace() || b[*i] == b',') { *i += 1; } let c = *b.get(*i)?; *i += 1; Some(c == b'1') }
        loop {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b',') { i += 1; }
            if i >= b.len() { break; }
            if b[i].is_ascii_alphabetic() { cmd = b[i]; i += 1; } else if matches!(cmd, b'z' | b'Z') { break; }
            let rel = cmd.is_ascii_lowercase();
            let (ox, oy) = if rel { (x, y) } else { (0.0, 0.0) };
            let c = cmd.to_ascii_uppercase();
            if c != b'M' && c != b'Z' && !self.opened() { self.mv(x, y); }
            let ok: Option<()> = (|| {
                macro_rules! n { () => { num(b, &mut i)? } }
                match c {
                    b'M' => { x = ox + n!(); y = oy + n!(); self.mv(x, y); sx = x; sy = y; cmd = if rel { b'l' } else { b'L' }; }
                    b'L' => { x = ox + n!(); y = oy + n!(); self.ln(x, y); }
                    b'H' => { x = ox + n!(); self.ln(x, y); }
                    b'V' => { y = oy + n!(); self.ln(x, y); }
                    b'C' => { let (a, d) = (ox + n!(), oy + n!()); cx = ox + n!(); cy = oy + n!(); x = ox + n!(); y = oy + n!(); self.cb(a, d, cx, cy, x, y); }
                    b'S' => { let (a, d) = if matches!(prev, b'C' | b'S') { (2.0 * x - cx, 2.0 * y - cy) } else { (x, y) }; cx = ox + n!(); cy = oy + n!(); x = ox + n!(); y = oy + n!(); self.cb(a, d, cx, cy, x, y); }
                    b'Q' => { cx = ox + n!(); cy = oy + n!(); x = ox + n!(); y = oy + n!(); self.qd(cx, cy, x, y); }
                    b'T' => { if matches!(prev, b'Q' | b'T') { cx = 2.0 * x - cx; cy = 2.0 * y - cy; } else { cx = x; cy = y; } x = ox + n!(); y = oy + n!(); self.qd(cx, cy, x, y); }
                    b'A' => { let (rx, ry, r) = (n!(), n!(), n!()); let (l, s) = (flag(b, &mut i)?, flag(b, &mut i)?); x = ox + n!(); y = oy + n!(); if rx == 0.0 || ry == 0.0 { self.ln(x, y) } else { self.arc(rx, ry, r, l, s, x, y) } }
                    b'Z' => { self.fin(true); x = sx; y = sy; }
                    _ => return None,
                }
                Some(())
            })();
            prev = c;
            if ok.is_none() { break; }
        }
        self.fin(false);
    }
}
/// Построитель контура
pub struct Pb { pub s: ID2D1GeometrySink, open: bool }
impl Pb {
    pub fn new(s: ID2D1GeometrySink) -> Pb { Pb { s, open: false } }
    pub fn rrect(&mut self, r: R, z: f32) { let (x1, y1) = (r.x + r.w, r.y + r.h); self.mv(r.x + z, r.y); self.ln(x1 - z, r.y); if z > 0.0 { self.arc(z, z, 0.0, false, true, x1, r.y + z); } self.ln(x1, y1 - z); if z > 0.0 { self.arc(z, z, 0.0, false, true, x1 - z, y1); } self.ln(r.x + z, y1); if z > 0.0 { self.arc(z, z, 0.0, false, true, r.x, y1 - z); } self.ln(r.x, r.y + z); if z > 0.0 { self.arc(z, z, 0.0, false, true, r.x + z, r.y); } self.fin(true); }
}
impl Pen for Pb {
    fn opened(&self) -> bool { self.open }
    fn mv(&mut self, x: f32, y: f32) { self.fin(false); unsafe { self.s.BeginFigure(pt(x, y), D2D1_FIGURE_BEGIN_FILLED); } self.open = true; }
    fn ln(&mut self, x: f32, y: f32) { unsafe { self.s.AddLine(pt(x, y)); } }
    fn cb(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) { unsafe { self.s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(a, b), point2: pt(c, d), point3: pt(x, y) }); } }
    fn qd(&mut self, a: f32, b: f32, x: f32, y: f32) { unsafe { self.s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt(a, b), point2: pt(x, y) }); } }
    fn arc(&mut self, rx: f32, ry: f32, rot: f32, large: bool, cw: bool, x: f32, y: f32) { unsafe { self.s.AddArc(&D2D1_ARC_SEGMENT { point: pt(x, y), size: D2D_SIZE_F { width: rx.abs(), height: ry.abs() }, rotationAngle: rot, sweepDirection: if cw { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE }, arcSize: if large { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL } }); } }
    fn fin(&mut self, close: bool) { if self.open { unsafe { self.s.EndFigure(if close { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN }); } self.open = false; } }
}

/// Контур прямоугольника с разными скруглениями углов
fn corners(p: &mut Pb, r: R, rad: &[f32; 4]) { let [a, b, c, d] = *rad; p.mv(r.x + a, r.y); p.ln(r.x + r.w - b, r.y); if b > 0.0 { p.arc(b, b, 0.0, false, true, r.x + r.w, r.y + b); } p.ln(r.x + r.w, r.y + r.h - c); if c > 0.0 { p.arc(c, c, 0.0, false, true, r.x + r.w - c, r.y + r.h); } p.ln(r.x + d, r.y + r.h); if d > 0.0 { p.arc(d, d, 0.0, false, true, r.x, r.y + r.h - d); } p.ln(r.x, r.y + a); if a > 0.0 { p.arc(a, a, 0.0, false, true, r.x + a, r.y); } p.fin(true); }
impl Drop for Gfx { fn drop(&mut self) { if let Some(h) = self.ready { unsafe { let _ = CloseHandle(h); } } } }
impl Gfx {
    pub fn new(hwnd: Option<HWND>, w: u32, h: u32, scale: f32) -> Result<Gfx> {
        unsafe {
            let mut dev = None;
            let fl = D3D11_CREATE_DEVICE_BGRA_SUPPORT | D3D11_CREATE_DEVICE_SINGLETHREADED | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS;
            for t in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] { if D3D11CreateDevice(None, t, HMODULE::default(), fl, None, D3D11_SDK_VERSION, Some(&mut dev), None, None).is_ok() { break; } }
            let dev: ID3D11Device = dev.ok_or(Error::from(E_FAIL))?;
            let dxgi: IDXGIDevice1 = dev.cast()?;
            let _ = dxgi.SetMaximumFrameLatency(1);
            let d2: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let dd = d2.CreateDevice(&dxgi)?;
            dd.SetMaximumTextureMemory(48 << 20);
            let dc = dd.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
            let swap = match hwnd {
                Some(hw) => {
                    let f: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
                    let d = DXGI_SWAP_CHAIN_DESC1 { Width: w.max(1), Height: h.max(1), Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_NONE, Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT.0 as u32, SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD, AlphaMode: DXGI_ALPHA_MODE_IGNORE, ..Default::default() };
                    let s = f.CreateSwapChainForHwnd(&dev, hw, &d, None, None)?;
                    let _ = f.MakeWindowAssociation(hw, DXGI_MWA_NO_ALT_ENTER);
                    Some(s)
                }
                None => None,
            };
            // Кадр начинаем, когда прошлый уже ушёл на экран: в нём окажется самое свежее положение мыши
            let ready = swap.as_ref().and_then(|s: &IDXGISwapChain1| s.cast::<IDXGISwapChain2>().ok()).and_then(|s| { s.SetMaximumFrameLatency(1).ok()?; let h = s.GetFrameLatencyWaitableObject(); (!h.is_invalid()).then_some(h) });
            let brush = dc.CreateSolidColorBrush(&col(0xffffffff, 1.0), None)?;
            let ss = |cap, ds| d2.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES1 { startCap: cap, endCap: cap, dashCap: cap, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 4.0, dashStyle: ds, dashOffset: 0.0, transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL }, None).and_then(|s| s.cast::<ID2D1StrokeStyle>());
            let mut g = Gfx { nest: 0, most: 96 << 20, lift: 0.0, round: ss(D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_SOLID)?, dash: ss(D2D1_CAP_STYLE_FLAT, D2D1_DASH_STYLE_DASH)?, dot: ss(D2D1_CAP_STYLE_ROUND, D2D1_DASH_STYLE_DOT)?, dc, d2, dw: crate::text::factory()?, dev, swap, ready, free: false, target: None, brush, formats: HashMap::new(), texts: HashMap::new(), geoms: HashMap::new(), bmps: HashMap::new(), shades: Default::default(), films: HashMap::new(), yuv: None, back: None, soft: None, want: vec![], asked: HashMap::new(), frame: 0, scale, interval: 1, base: crate::svg::ID };
            if g.swap.is_some() { g.bind()?; } else {
                let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: PF, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, ..Default::default() };
                let b = g.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &p)?;
                g.dc.SetTarget(&b);
                g.target = Some(b);
            }
            Ok(g)
        }
    }
    unsafe fn bind(&mut self) -> Result<()> {
        let s: IDXGISurface = self.swap.as_ref().unwrap().GetBuffer(0)?;
        let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default() };
        let b = self.dc.CreateBitmapFromDxgiSurface(&s, Some(&p))?;
        self.dc.SetTarget(&b);
        self.target = Some(b);
        Ok(())
    }
    pub fn resize(&mut self, w: u32, h: u32) -> Result<()> {
        unsafe { self.dc.SetTarget(None); self.target = None; if let Some(s) = &self.swap { s.ResizeBuffers(0, w.max(1), h.max(1), DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT)?; } self.bind() }
    }
    /// Можно ли рисовать, не упираясь в очередь кадров
    pub fn can(&mut self) -> bool { if !self.free { self.free = self.ready.is_none_or(|h| unsafe { windows::Win32::System::Threading::WaitForSingleObject(h, 0) == WAIT_OBJECT_0 }); } self.free }
    pub fn begin(&mut self) { self.frame += 1; self.base = [self.scale, 0.0, 0.0, self.scale, 0.0, 0.0]; unsafe { self.dc.BeginDraw(); self.dc.SetTransform(&mat(self.base)); } }
    pub fn end(&mut self, vsync: bool) -> Result<()> {
        { let _p = crate::perf("D2D"); unsafe { self.dc.EndDraw(None, None)?; } } self.free = false; let _p = crate::perf("показ");
        unsafe { if let Some(s) = &self.swap { s.Present(if vsync { self.interval } else { 0 }, DXGI_PRESENT(0)).ok()?; } }
        // Чистка кэшей: всё, что не рисовалось последние кадры
        if self.frame % 64 == 0 { let f = self.frame; if self.texts.len() > 1200 { self.texts.retain(|_, v| f - v.1 < 32); } let s = self.shades.get_mut(); if s.len() > 200 { s.retain(|_, v| f - v.used < 32); } if self.geoms.len() > 600 { self.geoms.retain(|_, v| f - v.2 < 32); } }
        // Картинки ушедшей страницы ждать переполнения не должны; ещё ни разу не нарисованным даётся время
        if self.frame % 64 == 0 { let f = self.frame; let asked = &mut self.asked; self.bmps.retain(|k, b| { let live = b.of.strong_count() > 0 || f - b.used < 600; if !live { asked.remove(k); } live }); }
        let mut tot: usize = self.bmps.values().map(|b| b.size).sum();
        while tot > self.most { let Some((&k, b)) = self.bmps.iter().min_by_key(|b| b.1.used) else { break }; if b.used == self.frame { break; } tot -= b.size; self.bmps.remove(&k); self.asked.remove(&k); }
        Ok(())
    }
    /// Сколько чего накоплено — для поиска утечек (ASKA_PERF)
    pub fn sizes(&self) -> String { format!("ЗАПАС текстов {} контуров {} картинок {} на {} МБ видео {} запрошено {}", self.texts.len(), self.geoms.len(), self.bmps.len(), self.bmps.values().map(|b| b.size).sum::<usize>() >> 20, self.films.len(), self.asked.len()) }
    /// Время от времени убирает то, что осталось от закрытых страниц. Шрифты сайта при каждом заходе регистрируются под новым именем:
    /// пока жив хоть один их формат или набранный ими текст, в памяти лежат и сам шрифт, и все нарисованные им буквы
    pub fn sweep(&mut self) {
        let n = self.frame; self.texts.retain(|_, v| n - v.1 < 32); self.geoms.retain(|_, v| n - v.2 < 32); self.formats.retain(|k, _| !k.family.starts_with('\u{1}')); self.films.retain(|_, f| f.used.elapsed().as_secs() < 10); self.shades.get_mut().retain(|_, v| n - v.used < 32);
        unsafe { if let Ok(d) = self.dc.GetDevice() { d.ClearResources(2000); } }
    }
    /// Закрыта вкладка: видеокарта отдаёт и заготовки
    pub fn tidy(&mut self) { self.sweep(); unsafe { if let Ok(d) = self.dev.cast::<IDXGIDevice3>() { d.Trim(); } } }
    /// Освобождает всё, что можно пересоздать (окно свёрнуто).
    pub fn trim(&mut self) { self.texts.clear(); self.geoms.clear(); self.bmps.clear(); self.shades.get_mut().clear(); for f in self.films.values_mut() { f.y = None; f.c = None; } self.asked.clear(); unsafe { if let Ok(d) = self.dev.cast::<IDXGIDevice3>() { d.Trim(); } } }
    pub fn set(&mut self, m: M) { self.base = m; unsafe { self.dc.SetTransform(&mat(m)); } }
    pub fn color(&self, c: Color, a: f32) -> &ID2D1SolidColorBrush { unsafe { self.brush.SetColor(&col(c, a)); } &self.brush }
    pub fn clear(&self, c: Color) { unsafe { self.dc.Clear(Some(&col(c, 1.0))); } }
    pub fn fill(&self, r: R, rad: f32, c: Color, a: f32) { unsafe { let b = self.color(c, a); if rad <= 0.0 { self.dc.FillRectangle(&rf(r), b) } else { self.dc.FillRoundedRectangle(&rr(r, rad), b) } } }
    pub fn stroke(&self, r: R, rad: f32, w: f32, c: Color, a: f32) { unsafe { self.dc.DrawRoundedRectangle(&rr(r.inset(w / 2.0), (rad - w / 2.0).max(0.0)), self.color(c, a), w, None); } }
    /// Тень из готовой картинки. Раньше она складывалась из десятка больших сглаженных контуров в каждом кадре: когда видеокарта занята
    /// (игра, запись экрана), буферы под них кончались, и окно ждало её по 30 мс на кадр — тем дольше, чем дольше работал браузер.
    /// long — тень окон самого браузера: длинный плавный спад наружу
    pub fn shade(&self, r: R, cut: Option<R>, rad: f32, blur: f32, long: bool, c: Color, a: f32) {
        let m0 = self.base; let mut s = m0[0].hypot(m0[1]); if s <= 0.0 || !s.is_finite() || r.w < 0.0 || r.h < 0.0 || c & 255 == 0 || a <= 0.0 { return; }
        // Очень широкое размытие считается мельче: деталей в нём нет
        if blur * s > 128.0 { s = 128.0 / blur; }
        let b = (blur * s).max(1.0); let e = (if long { b } else { b / 2.0 }).ceil() + 1.0; let (w, h) = (r.w * s, r.h * s); let z = (rad * s).clamp(0.0, w.min(h) / 2.0);
        // Вырез относительно тени; всё дальше m от краёв по горизонтали и вертикали не меняется
        let hole = cut.map(|q| R::new((q.x - r.x) * s, (q.y - r.y) * s, q.w * s, q.h * s)); let hz = hole.map_or(0.0, |q| (rad * s).clamp(0.0, q.w.min(q.h) / 2.0));
        let far = hole.map_or(0.0, |q| [q.x, q.y, w - q.x - q.w, h - q.y - q.h].into_iter().fold(0.0, f32::max).max(0.0) + hz); let m = (z + if long { 0.0 } else { b / 2.0 }).max(far + 1.0).ceil();
        let k = |v: f32| (v - (2.0 * m + 3.0)).floor().max(0.0); let (kx, ky) = (k(w), k(h)); let (w, h) = (w - kx, h - ky); let (bw, bh) = ((w + 2.0 * e).ceil(), (h + 2.0 * e).ceil()); if bw * bh > 6e6 { return; }
        let hole = hole.map(|q| R::new(q.x, q.y, q.w - kx, q.h - ky)); let o = hole.unwrap_or(R::new(0.0, 0.0, -1.0, -1.0)); let i = |v: f32| (v * 8.0).round() as i32;
        let key = [i(w), i(h), i(z), i(b), i(o.x), i(o.y), i(o.w), i(o.h), i(hz), c as i32, long as i32, i(e)];
        let mut all = self.shades.borrow_mut(); if !all.contains_key(&key) {
            let (n, l) = (bw as usize, bh as usize); let mut px = vec![0u8; n * l * 4]; let al = (c & 255) as f32; let rgb = [(c >> 8 & 255) as f32, (c >> 16 & 255) as f32, (c >> 24) as f32]; let own = R::new(0.0, 0.0, w, h);
            for y in 0..l { for x in 0..n { let (p, q) = (x as f32 + 0.5 - e, y as f32 + 0.5 - e); let d = edge(p, q, own, z);
                let mut v = if long { let t = (1.0 - d / b).clamp(0.0, 1.0); t * t } else { (0.5 - d / b).clamp(0.0, 1.0) }; if let Some(h) = hole.filter(|h| v > 0.0 && h.w > 0.0 && h.h > 0.0) { v *= (0.5 + edge(p, q, h, hz)).clamp(0.0, 1.0); }
                if v > 0.0 { let at = (y * n + x) * 4; let v = v * al / 255.0; for j in 0..3 { px[at + j] = (rgb[j] * v + 0.5) as u8; } px[at + 3] = (255.0 * v + 0.5) as u8; } } }
            let mid = ((e + m) as usize + 1).min(l - 1) * n + ((e + m) as usize + 1).min(n - 1); let fill = px[mid * 4 + 3] > 0; let pr = D2D1_BITMAP_PROPERTIES1 { pixelFormat: PF, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let Ok(b) = (unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: n as u32, height: l as u32 }, Some(px.as_ptr() as *const _), n as u32 * 4, &pr) }) else { return }; all.insert(key, Shade { b, w: bw, h: bh, used: 0, fill });
        }
        let t = all.get_mut(&key).unwrap(); t.used = self.frame; let mid = e + m + 1.0; let cuts = |k: f32, n: f32| if k > 0.0 { vec![(0.0, mid, 0.0, mid), (mid, mid + 1.0, mid, mid + 1.0 + k), (mid + 1.0, n, mid + 1.0 + k, n + k)] } else { vec![(0.0, n, 0.0, n)] };
        let (cx, cy) = (cuts(kx, t.w), cuts(ky, t.h)); let (x, y) = (r.x - e / s, r.y - e / s);
        // Без сглаживания краёв: иначе между частями видны швы
        unsafe { let old = self.dc.GetAntialiasMode(); self.dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            for (j, v) in cy.iter().enumerate() { for (i, u) in cx.iter().enumerate() { if !t.fill && cx.len() == 3 && cy.len() == 3 && i == 1 && j == 1 { continue; }
                self.dc.DrawBitmap(&t.b, Some(&D2D_RECT_F { left: x + u.2 / s, top: y + v.2 / s, right: x + u.3 / s, bottom: y + v.3 / s }), a, D2D1_INTERPOLATION_MODE_LINEAR, Some(&D2D_RECT_F { left: u.0, top: v.0, right: u.1, bottom: v.1 }), None); } }
            self.dc.SetAntialiasMode(old); }
    }
    pub fn circle(&self, x: f32, y: f32, r: f32, c: Color, a: f32) { unsafe { self.dc.FillEllipse(&D2D1_ELLIPSE { point: pt(x, y), radiusX: r, radiusY: r }, self.color(c, a)); } }
    pub fn line(&self, x0: f32, y0: f32, x1: f32, y1: f32, w: f32, c: Color, a: f32) { unsafe { self.dc.DrawLine(pt(x0, y0), pt(x1, y1), self.color(c, a), w, &self.round); } }
    pub fn clip(&self, r: R) { unsafe { self.dc.PushAxisAlignedClip(&rf(r), D2D1_ANTIALIAS_MODE_ALIASED); } }
    /// Маска произвольной формы (для редких мелких деталей: слой дороже прямоугольного клипа)
    pub fn mask(&self, g: &ID2D1PathGeometry) { unsafe { let g: ID2D1Geometry = g.cast().unwrap(); let p = D2D1_LAYER_PARAMETERS1 { contentBounds: D2D_RECT_F { left: -1e6, top: -1e6, right: 1e6, bottom: 1e6 }, geometricMask: std::mem::ManuallyDrop::new(Some(g)), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2::identity(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE }; self.dc.PushLayer(&p, None); drop(std::mem::ManuallyDrop::into_inner(p.geometricMask)); } }
    pub fn unmask(&self) { unsafe { self.dc.PopLayer(); } }
    pub fn unclip(&self) { unsafe { self.dc.PopAxisAlignedClip(); } }
    pub fn path(&self, evenodd: bool, f: impl FnOnce(&mut Pb)) -> Option<ID2D1PathGeometry> {
        unsafe { let g: ID2D1PathGeometry = self.d2.CreatePathGeometry().ok()?.cast().ok()?; let s = g.Open().ok()?; s.SetFillMode(if evenodd { D2D1_FILL_MODE_ALTERNATE } else { D2D1_FILL_MODE_WINDING }); let mut p = Pb { s, open: false }; f(&mut p); p.fin(false); p.s.Close().ok()?; Some(g) }
    }
    pub fn fill_path(&self, g: &ID2D1PathGeometry, c: Color, a: f32) { unsafe { self.dc.FillGeometry(g, self.color(c, a), None); } }
    pub fn stroke_path(&self, g: &ID2D1PathGeometry, w: f32, c: Color, a: f32) { unsafe { self.dc.DrawGeometry(g, self.color(c, a), w, &self.round); } }
    /// Контур из строки SVG с кэшированием
    pub fn geom(&mut self, d: &Arc<str>, eo: bool) -> Option<ID2D1PathGeometry> {
        let k = (Arc::as_ptr(d) as *const u8 as usize, eo);
        let f = self.frame;
        if let Some(g) = self.geoms.get_mut(&k) { g.2 = f; return Some(g.1.clone()); }
        let g = self.path(eo, |p| p.svg(d))?;
        self.geoms.insert(k, (d.clone(), g.clone(), f));
        Some(g)
    }
    pub fn linear(&self, a: (f32, f32), b: (f32, f32), stops: &[(f32, Color)], al: f32) -> Option<ID2D1LinearGradientBrush> {
        unsafe { let s: Vec<_> = stops.iter().map(|s| D2D1_GRADIENT_STOP { position: s.0, color: col(s.1, al) }).collect(); let c: ID2D1GradientStopCollection = self.dc.cast::<ID2D1RenderTarget>().ok()?.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?; self.dc.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: pt(a.0, a.1), endPoint: pt(b.0, b.1) }, None, &c).ok() }
    }
    pub fn radial(&self, c: (f32, f32), r: (f32, f32), stops: &[(f32, Color)], al: f32) -> Option<ID2D1RadialGradientBrush> {
        unsafe { let s: Vec<_> = stops.iter().map(|s| D2D1_GRADIENT_STOP { position: s.0, color: col(s.1, al) }).collect(); let k: ID2D1GradientStopCollection = self.dc.cast::<ID2D1RenderTarget>().ok()?.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?; self.dc.CreateRadialGradientBrush(&D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: pt(c.0, c.1), gradientOriginOffset: pt(0.0, 0.0), radiusX: r.0.max(0.01), radiusY: r.1.max(0.01) }, None, &k).ok() }
    }
    pub fn fill_with(&self, r: R, rad: f32, b: &ID2D1Brush) { unsafe { if rad > 0.0 { self.dc.FillRoundedRectangle(&rr(r, rad), b) } else { self.dc.FillRectangle(&rf(r), b) } } }

    pub fn stroke_with(&self, r: R, rad: f32, w: f32, b: &ID2D1Brush) { unsafe { self.dc.DrawRoundedRectangle(&rr(r.inset(w / 2.0), (rad - w / 2.0).max(0.0)), b, w, None); } }

    // ---------- Текст ----------

    pub fn layout(&mut self, t: &str, k: &FontKey, ls: f32) -> Option<IDWriteTextLayout> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        (t, k, ls.to_bits()).hash(&mut h);
        let h = h.finish();
        let f = self.frame;
        if let Some(l) = self.texts.get_mut(&h) { l.1 = f; return Some(l.0.clone()); }
        if !self.formats.contains_key(k) { let m = make_format(&self.dw, k).ok()?; if self.formats.len() > 300 { self.formats.clear(); } self.formats.insert(k.clone(), m); }
        let l = make_layout(&self.dw, &self.formats[k], t, ls).ok()?;
        self.texts.insert(h, (l.clone(), f));
        Some(l)
    }
    pub fn measure(&mut self, t: &str, k: &FontKey) -> (f32, f32) { self.layout(t, k, 0.0).map(|l| unsafe { let mut m = DWRITE_TEXT_METRICS::default(); let _ = l.GetMetrics(&mut m); (m.widthIncludingTrailingWhitespace, m.height) }).unwrap_or((0.0, 0.0)) }
    pub fn draw_layout(&self, l: &IDWriteTextLayout, x: f32, y: f32, c: Color, a: f32) { unsafe { self.dc.DrawTextLayout(pt(x, y), l, self.color(c, a), D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT); } }
    /// Однострочная надпись, по вертикали центрированная в прямоугольнике; лишнее скрывается плавным затуханием справа.
    pub fn label(&mut self, t: &str, r: R, k: &FontKey, c: Color, a: f32, al: Al) -> f32 {
        let (w, h) = self.measure(t, k);
        let Some(l) = self.layout(t, k, 0.0) else { return 0.0 };
        let y = r.y + (r.h - h) / 2.0;
        if w <= r.w + 0.5 { let x = match al { Al::L => r.x, Al::C => r.x + (r.w - w) / 2.0, Al::R => r.x + r.w - w }; self.draw_layout(&l, x, y, c, a); return w; }
        if r.w < 2.0 { return 0.0; }
        let f = 22f32.min(r.w * 0.5);
        if let Some(b) = self.linear((r.x + r.w - f, 0.0), (r.x + r.w, 0.0), &[(0.0, c), (1.0, c & 0xffffff00)], a) { self.clip(R::new(r.x, r.y - 4.0, r.w, r.h + 8.0)); unsafe { self.dc.DrawTextLayout(pt(r.x, y), &l, &b, D2D1_DRAW_TEXT_OPTIONS_NONE); } self.unclip(); }
        r.w
    }
    /// Смещение символа по x внутри строки
    pub fn caret_x(&mut self, t: &str, k: &FontKey, at: usize) -> f32 { let s: String = t.chars().take(at).collect(); if s.is_empty() { 0.0 } else { self.measure(&s, k).0 } }
    pub fn hit_text(&mut self, t: &str, k: &FontKey, ls: f32, x: f32) -> usize {
        let Some(l) = self.layout(t, k, ls) else { return 0 };
        unsafe { let (mut tr, mut ins) = (BOOL(0), BOOL(0)); let mut m = DWRITE_HIT_TEST_METRICS::default(); if l.HitTestPoint(x, 2.0, &mut tr, &mut ins, &mut m).is_err() { return 0; } let u = m.textPosition as usize + if tr.as_bool() { m.length as usize } else { 0 }; let mut n = 0; for (i, c) in t.chars().enumerate() { if n >= u { return i; } n += c.len_utf16(); } t.chars().count() }
    }

    // ---------- Картинки ----------

    pub fn upload(&mut self, id: u64, p: &Pixels) {
        unsafe { let pr = D2D1_BITMAP_PROPERTIES1 { pixelFormat: PF, dpiX: 96.0, dpiY: 96.0, ..Default::default() }; if let Ok(b) = self.dc.CreateBitmap(D2D_SIZE_U { width: p.w, height: p.h }, Some(p.data.as_ptr() as *const _), p.w * 4, &pr) { self.bmps.insert(id, Bmp { b, size: p.data.len().max(SMALL), used: self.frame, w: p.w, ver: 0, of: Default::default() }); } }
    }
    fn bitmap(&mut self, i: &Arc<Img>, w: f32, h: f32) -> Option<ID2D1Bitmap1> {
        let (tw, th) = ((w * self.scale).ceil().max(1.0) as u32, (h * self.scale).ceil().max(1.0) as u32);
        let f = self.frame;
        // Холст: готовые пиксели, прежняя карта того же размера обновляется на месте
        if let Some(p) = &i.raw { if let Some(b) = self.bmps.get_mut(&i.id) { let z = unsafe { b.b.GetPixelSize() }; if (z.width, z.height) == (p.w, p.h) { b.used = f; b.of = Arc::downgrade(i); if b.ver != i.ver { b.ver = i.ver; unsafe { let _ = b.b.CopyFromMemory(None, p.data.as_ptr() as *const _, p.w * 4); } } return Some(b.b.clone()); } } self.upload(i.id, p); let b = self.bmps.get_mut(&i.id)?; b.ver = i.ver; b.of = Arc::downgrade(i); return Some(b.b.clone()); }
        let have = self.bmps.get_mut(&i.id).map(|b| { b.used = f; if b.of.strong_count() == 0 { b.of = Arc::downgrade(i); } (b.b.clone(), b.w) });
        let need = match &have { None => true, Some((_, bw)) => *bw < i.w && tw > bw + bw / 4 };
        if need && self.asked.get(&i.id).copied().unwrap_or(0) < tw { self.asked.insert(i.id, tw); self.want.push((i.clone(), tw, th)); }
        have.map(|h| h.0)
    }

    /// Матовое стекло: снимок уже нарисованного под блоком…
    fn snap(&mut self, r: R) -> Option<()> {
        let (t, [x, y, w, h]) = self.pane(r)?;
        unsafe {
            if self.back.as_ref().is_none_or(|b| (b.1, b.2) != (w, h)) { let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: t.GetPixelFormat(), dpiX: 96.0, dpiY: 96.0, ..Default::default() }; self.back = Some((self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, None, 0, &p).ok()?, w, h)); }
            self.back.as_ref()?.0.CopyFromRenderTarget(None, &self.dc, Some(&D2D_RECT_U { left: x, top: y, right: x + w, bottom: y + h })).ok()
        }
    }
    /// Место блока в точках экрана
    fn pane(&self, r: R) -> Option<(ID2D1Bitmap1, [u32; 4])> {
        let m = self.base; let t = self.target.clone()?; let z = unsafe { t.GetPixelSize() }; if m[1] != 0.0 || m[2] != 0.0 { return None; }
        let (x0, y0) = ((m[4] + r.x * m[0]).floor().max(0.0), (m[5] + r.y * m[3]).floor().max(0.0)); let (x1, y1) = ((m[4] + (r.x + r.w) * m[0]).ceil().min(z.width as f32), (m[5] + (r.y + r.h) * m[3]).ceil().min(z.height as f32));
        if x1 - x0 < 1.0 || y1 - y0 < 1.0 { return None; } Some((t, [x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32]))
    }
    /// …размытый видеокартой
    fn frost(&mut self, r: R, blur: f32, rad: &[f32; 4]) -> Option<()> {
        let m = self.base; let (_, [x0, y0, ..]) = self.pane(r)?;
        unsafe {
            let b = self.back.as_ref()?.0.clone();
            if self.soft.is_none() { self.soft = self.dc.CreateEffect(&CLSID_D2D1GaussianBlur).ok(); } let e = self.soft.clone()?; e.SetInput(0, &b, true);
            e.SetValue(D2D1_GAUSSIANBLUR_PROP_STANDARD_DEVIATION.0 as u32, D2D1_PROPERTY_TYPE_FLOAT, &(blur * m[0]).clamp(0.0, 100.0).to_ne_bytes()).ok()?; e.SetValue(D2D1_GAUSSIANBLUR_PROP_BORDER_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_BORDER_MODE_HARD.0.to_ne_bytes()).ok()?;
            let img: ID2D1Image = e.GetOutput().ok()?; self.clip(r); let g = if rad.iter().any(|x| *x > 0.0) { self.round(r, rad) } else { None }; if let Some(g) = &g { self.mask(g); }
            self.set(crate::svg::ID); self.dc.DrawImage(&img, Some(&pt(x0 as f32, y0 as f32)), None, D2D1_INTERPOLATION_MODE_LINEAR, D2D1_COMPOSITE_MODE_SOURCE_OVER); self.set(m);
            if g.is_some() { self.dc.PopLayer(); } self.unclip();
        } Some(())
    }
    /// Панель «жидкое стекло»: размытая страница под ней, у нижнего края изображение преломляется, как в толще линзы
    pub fn glass(&mut self, r: R, blur: f32, tint: Color, a: f32) -> bool {
        let low = R::new(r.x, r.y, r.w, r.h + 18.0); if self.snap(low).is_none() || self.frost(R::new(r.x, r.y, r.w, r.h), blur, &[0.0; 4]).is_none() { return false; }
        let (Some((_, [x0, y0, w, h])), Some(b)) = (self.pane(low), self.back.as_ref().map(|b| b.0.clone())) else { return false };
        self.fill(r, 0.0, tint, a);
        let m = self.base; let (w, h) = (w as f32, h as f32); let edge = 18.0 * m[3]; let band = (11.0 * m[3]).round(); let top = y0 as f32 + h - edge - band; if h < edge + band { return true; }
        self.set(crate::svg::ID);
        for i in 0..band as u32 {
            // Чем ближе к кромке, тем дальше за неё заглядывает луч
            let i = i as f32; let t = (i + 1.0) / band; let y = h - edge - band + i + edge * 0.92 * t * t;
            let (d, s) = (D2D_RECT_F { left: x0 as f32, top: top + i, right: x0 as f32 + w, bottom: top + i + 1.0 }, D2D_RECT_F { left: 0.0, top: y, right: w, bottom: y + 1.0 });
            unsafe { self.dc.DrawBitmap(&b, Some(&d), (1.0 - a) * 0.85 * t * t, D2D1_INTERPOLATION_MODE_LINEAR, Some(&s), None); }
        }
        self.set(m); true
    }
    /// Блик по контуру стеклянной детали: ярче сверху, слабее снизу
    pub fn gloss(&self, r: R, rad: f32, a: f32) { if let Some(b) = self.linear((r.x, r.y), (r.x, r.y + r.h), &[(0.0, 0xffffffff), (0.35, 0xffffff28), (0.75, 0xffffff10), (1.0, 0xffffff90)], a) { self.stroke_with(r, rad, 1.0, &b.into()); } }
    /// Новый кадр видео
    pub fn film(&mut self, id: u64, pic: Arc<Pic>) {
        let now = std::time::Instant::now(); if self.films.len() > 3 { self.films.retain(|k, f| *k == id || f.used.elapsed().as_secs() < 10); }
        match self.films.get_mut(&id) { Some(f) => { if (f.pic.w, f.pic.h) != (pic.w, pic.h) { f.y = None; f.c = None; } f.pic = pic; f.fresh = true; } None => { if self.films.len() < 64 { self.films.insert(id, Film { pic, fresh: true, y: None, c: None, used: now }); } } }
    }
    unsafe fn draw_film(&mut self, id: u64, dest: R) -> Option<()> {
        let f = self.films.get_mut(&id)?; f.used = std::time::Instant::now(); let p = f.pic.clone(); let (w, h) = (p.w, p.h); let n = (w * h) as usize;
        if f.fresh || f.y.is_none() {
            let mk = |w, h, fmt, d: &[u8], z: u32| self.dc.CreateBitmap(D2D_SIZE_U { width: w, height: h }, Some(d.as_ptr() as *const _), z, &D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: fmt, alphaMode: D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0, ..Default::default() }).ok();
            match (&f.y, &f.c) { (Some(y), Some(c)) => { let _ = y.CopyFromMemory(None, p.data.as_ptr() as *const _, w); let _ = c.CopyFromMemory(None, p.data[n..].as_ptr() as *const _, w); } _ => { f.y = mk(w, h, DXGI_FORMAT_R8_UNORM, &p.data, w); f.c = mk(w / 2, h / 2, DXGI_FORMAT_R8G8_UNORM, &p.data[n..], w); } } f.fresh = false;
        }
        let (y, c) = (f.y.clone()?, f.c.clone()?); if self.yuv.is_none() { self.yuv = self.dc.CreateEffect(&CLSID_D2D1YCbCr).ok(); } let e = self.yuv.clone()?; e.SetInput(0, &y, true); e.SetInput(1, &c, true);
        // Эффект переводит цвет как в JPEG (BT.601, полный диапазон); вторая матрица исправляет результат под стандарт самого видео
        let (kr, kb) = if p.hd { (0.2126f32, 0.0722f32) } else { (0.299, 0.114) }; let kg = 1.0 - kr - kb; let (sy, sc, o) = if p.full { (1.0, 1.0, 0.0) } else { (255.0 / 219.0, 255.0 / 224.0, 16.0 / 255.0) }; let (rv, bu) = (2.0 * (1.0 - kr) * sc, 2.0 * (1.0 - kb) * sc); let (gu, gv) = (-bu * kb / kg, -rv * kr / kg);
        let inv = |r: [f32; 3]| -> [f32; 3] { let (a, b, c) = (r[0], r[1], r[2]); [a * 0.299 + b * -0.168736 + c * 0.5, a * 0.587 + b * -0.331264 + c * -0.418688, a * 0.114 + b * 0.5 + c * -0.081312] };
        let (rr, gg, bb) = (inv([sy, 0.0, rv]), inv([sy, gu, gv]), inv([sy, bu, 0.0])); let off = -o * sy; let m = [rr[0], gg[0], bb[0], 0.0, rr[1], gg[1], bb[1], 0.0, rr[2], gg[2], bb[2], 0.0, 0.0, 0.0, 0.0, 1.0, off, off, off, 0.0f32];
        e.SetValue(D2D1_YCBCR_PROP_INTERPOLATION_MODE.0 as u32, D2D1_PROPERTY_TYPE_ENUM, &D2D1_YCBCR_INTERPOLATION_MODE_LINEAR.0.to_ne_bytes()).ok()?;
        let cm = self.dc.CreateEffect(&CLSID_D2D1ColorMatrix).ok()?; cm.SetInput(0, &e.GetOutput().ok()?, true); cm.SetValue(D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32, D2D1_PROPERTY_TYPE_MATRIX_5X4, std::slice::from_raw_parts(m.as_ptr() as *const u8, 80)).ok()?; cm.SetValue(D2D1_COLORMATRIX_PROP_CLAMP_OUTPUT.0 as u32, D2D1_PROPERTY_TYPE_BOOL, &1i32.to_ne_bytes()).ok()?;
        let old = self.base; self.set(crate::svg::mul(old, [dest.w / w as f32, 0.0, 0.0, dest.h / h as f32, dest.x, dest.y])); let img: ID2D1Image = cm.GetOutput().ok()?; let shrink = dest.w * self.scale * 1.5 < w as f32; self.dc.DrawImage(&img, None, None, if shrink { D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC } else { D2D1_INTERPOLATION_MODE_LINEAR }, D2D1_COMPOSITE_MODE_SOURCE_OVER); self.set(old); Some(())
    }

    pub fn image(&mut self, i: &Arc<Img>, r: R, rad: f32) { self.item(&Item::Image { r, dest: r, img: i.clone(), rad: [rad; 4], tile: (false, false) }, 1.0, false); }

    // ---------- Страница ----------

    /// Рисует видимую часть display list. view — область окна, sy — прокрутка.
    pub fn list(&mut self, l: &List, view: R, sy: f32, caret: bool) {
        let root = self.base;
        let tr = |m: M, x: f32, y: f32| crate::svg::mul(m, [1.0, 0.0, 0.0, 1.0, x, y]);
        let up = if self.nest == 0 { self.lift } else { 0.0 }; let wide = R::new(view.x, view.y - up, view.w, view.h + up);
        self.clip(wide);
        if self.nest == 0 || !l.clear { self.fill(wide, 0.0, l.bg, 1.0); }
        let scroll = tr(root, view.x, view.y - sy);
        let mut cur: (u32, u16, u8) = (0, 0, 0); // клип, слой, вид (0 нет, 1 прямоугольник, 2 слой)
        self.set(scroll);
        for it in &l.items {
            let o = l.off(it.layer, sy); let (a, b) = (o - up, o + view.h);
            if it.y1 < a || it.y0 > b { continue; }
            let cr = l.clips[it.clip as usize];
            if cr.0.w <= 0.0 || cr.0.h <= 0.0 { continue; }
            if (it.clip, it.layer) != (cur.0, cur.1) {
                match cur.2 { 1 => self.unclip(), 2 => unsafe { self.dc.PopLayer() }, _ => {} }
                cur = (it.clip, it.layer, 0);
                self.set(tr(root, view.x, view.y - o));
                if it.clip != 0 {
                    if cr.1 > 3.0 && cr.0.w < 1e5 && cr.0.h < 1e6 {
                        unsafe { if let Ok(g) = self.d2.CreateRoundedRectangleGeometry(&rr(cr.0, cr.1)) { let g: ID2D1Geometry = g.cast().unwrap(); let p = D2D1_LAYER_PARAMETERS1 { contentBounds: rf(cr.0), geometricMask: std::mem::ManuallyDrop::new(Some(g)), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: Matrix3x2::identity(), opacity: 1.0, opacityBrush: std::mem::ManuallyDrop::new(None), layerOptions: D2D1_LAYER_OPTIONS1_NONE }; self.dc.PushLayer(&p, None); drop(std::mem::ManuallyDrop::into_inner(p.geometricMask)); cur.2 = 2; } }
                    }
                    if cur.2 == 0 { self.clip(cr.0); cur.2 = 1; }
                }
            }
            let bend = l.bends.get(it.tf as usize).filter(|_| it.tf > 0); let at = |m: M| if let Some(b) = bend { crate::svg::mul(m, *b) } else { m };
            if let Item::Frame { r, list, sy } = &it.it { let b = at(tr(root, view.x, view.y - o)); let old = std::mem::replace(&mut self.base, b); self.nest += 1; if self.nest < 8 { self.list(list, *r, *sy, caret); } self.nest -= 1; self.base = old; self.set(tr(root, view.x, view.y - o)); continue; }
            // Снимок уже нарисованного Direct2D делает только без обрезки: снимаем её и возвращаем со следующим элементом
            if let Item::Frost { r, blur, rad } = &it.it { if self.nest == 0 { match cur.2 { 1 => self.unclip(), 2 => unsafe { self.dc.PopLayer() }, _ => {} } self.unclip(); let m = tr(root, view.x, view.y - o); self.set(m); let ok = self.snap(*r).is_some(); self.set(root); self.clip(wide); self.set(m); self.clip(cr.0); if ok { self.frost(*r, *blur, rad); } self.unclip(); cur = (u32::MAX, 0, 0); } continue; }
            if bend.is_some() { let m = tr(root, view.x, view.y - o); self.set(at(m)); self.item(&it.it, it.alpha, caret); self.set(m); } else { self.item(&it.it, it.alpha, caret); }
        }
        match cur.2 { 1 => self.unclip(), 2 => unsafe { self.dc.PopLayer() }, _ => {} }
        self.set(root);
        self.unclip();
    }
    fn round(&self, r: R, rad: &[f32; 4]) -> Option<ID2D1PathGeometry> {
        self.path(false, |p| corners(p, r, rad))
    }
    fn item(&mut self, i: &Item, a: f32, caret: bool) {
        match i {
            Item::Frame { .. } => {}
            Item::Rect { r, c, rad } => if rad.iter().all(|x| x == &rad[0]) { self.fill(*r, rad[0], *c, a) } else if let Some(g) = self.round(*r, rad) { self.fill_path(&g, *c, a) },
            Item::Shadow { r, cut, c, rad, blur } => {
                // По спецификации тень не видна под самим блоком
                self.shade(*r, Some(*cut).filter(|c| c.w > 0.0 && c.h > 0.0), *rad, *blur, false, *c, a);
            }
            Item::Border { r, w, c, s, rad } => {
                let same = w.iter().all(|x| x == &w[0]) && c.iter().all(|x| x == &c[0]) && s.iter().all(|x| x == &s[0]);
                if same && (rad.iter().all(|x| x == &rad[0])) {
                    let st = match s[0] { BStyle::Dashed => Some(self.dash.clone()), BStyle::Dotted => Some(self.dot.clone()), _ => None };
                    let q = r.inset(w[0] / 2.0);
                    unsafe { let b = self.color(c[0], a); if rad[0] > 0.0 { self.dc.DrawRoundedRectangle(&rr(q, (rad[0] - w[0] / 2.0).max(0.0)), b, w[0], st.as_ref()) } else { self.dc.DrawRectangle(&rf(q), b, w[0], st.as_ref()) } }
                    return;
                }
                // Скругление без одной из сторон или с разной толщиной: кольцо между двумя контурами
                let on = (0..4).find(|&j| w[j] > 0.0 && c[j] & 255 > 0).unwrap_or(0);
                if rad.iter().any(|x| *x > 0.0) && (0..4).all(|j| w[j] == 0.0 || c[j] == c[on] && !matches!(s[j], BStyle::None | BStyle::Dashed | BStyle::Dotted)) {
                    let n = R::new(r.x + w[3], r.y + w[0], (r.w - w[1] - w[3]).max(0.0), (r.h - w[0] - w[2]).max(0.0)); let k = |i: usize, a: usize, b: usize| (rad[i] - w[a].max(w[b])).max(0.0);
                    if let Some(g) = self.path(true, |p| { corners(p, *r, rad); if n.w > 0.0 && n.h > 0.0 { corners(p, n, &[k(0, 0, 3), k(1, 0, 1), k(2, 2, 1), k(3, 2, 3)]); } }) { self.fill_path(&g, c[on], a); }
                    return;
                }
                // Разные стороны: трапеции, чтобы работали «треугольники на рамках»
                let (x0, y0, x1, y1) = (r.x, r.y, r.x + r.w, r.y + r.h);
                let (ix0, iy0, ix1, iy1) = (x0 + w[3], y0 + w[0], x1 - w[1], y1 - w[2]);
                let q = [[(x0, y0), (x1, y0), (ix1, iy0), (ix0, iy0)], [(x1, y0), (x1, y1), (ix1, iy1), (ix1, iy0)], [(x1, y1), (x0, y1), (ix0, iy1), (ix1, iy1)], [(x0, y1), (x0, y0), (ix0, iy0), (ix0, iy1)]];
                for k in 0..4 {
                    if w[k] <= 0.0 || c[k] & 255 == 0 || s[k] == BStyle::None { continue; }
                    let one = (0..4).filter(|&j| w[j] > 0.0).count() == 1;
                    if one || (w[k] <= 1.5) { let z = match k { 0 => R::new(x0, y0, r.w, w[0]), 1 => R::new(ix1, y0, w[1], r.h), 2 => R::new(x0, iy1, r.w, w[2]), _ => R::new(x0, y0, w[3], r.h) }; if matches!(s[k], BStyle::Dashed | BStyle::Dotted) { unsafe { let (p, e) = if k % 2 == 0 { (pt(z.x, z.y + z.h / 2.0), pt(z.x + z.w, z.y + z.h / 2.0)) } else { (pt(z.x + z.w / 2.0, z.y), pt(z.x + z.w / 2.0, z.y + z.h)) }; self.dc.DrawLine(p, e, self.color(c[k], a), w[k], if s[k] == BStyle::Dashed { &self.dash } else { &self.dot }); } } else { self.fill(z, 0.0, c[k], a); } continue; }
                    if let Some(g) = self.path(false, |p| { p.mv(q[k][0].0, q[k][0].1); for v in &q[k][1..] { p.ln(v.0, v.1); } p.fin(true); }) { self.fill_path(&g, c[k], a); }
                }
            }
            Item::Gradient { r, rad, angle, stops } => {
                let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                let b: Option<ID2D1Brush> = match angle {
                    Some(an) => { let t = an.to_radians(); let l = ((r.w * t.sin()).abs() + (r.h * t.cos()).abs()) / 2.0; let (dx, dy) = (t.sin() * l, -t.cos() * l); self.linear((cx - dx, cy - dy), (cx + dx, cy + dy), stops, a).and_then(|b| b.cast().ok()) }
                    None => self.radial((cx, cy), (r.w * std::f32::consts::FRAC_1_SQRT_2, r.h * std::f32::consts::FRAC_1_SQRT_2), stops, a).and_then(|b| b.cast().ok()),
                };
                if let Some(b) = b { if rad.iter().all(|x| x == &rad[0]) { self.fill_with(*r, rad[0], &b) } else if let Some(g) = self.round(*r, rad) { unsafe { self.dc.FillGeometry(&g, &b, None) } } }
            }
            Item::Text { r, text, font, ls, c, deco, dc } => {
                if let Some(l) = self.layout(text, font, *ls) { self.draw_layout(&l, r.x, r.y, *c, a); }
                if *deco != 0 { let z = font.px(); let t = (z / 15.0).max(1.0).round(); let base = r.y + r.h * 0.8; for (bit, y) in [(1, base + z * 0.12), (2, base - z * 0.27), (4, r.y)] { if deco & bit != 0 { self.fill(R::new(r.x, y.round(), r.w, t), 0.0, *dc, a); } } }
            }
            Item::Image { r, dest, img, rad, tile } => {
                let Some(b) = self.bitmap(img, dest.w, dest.h) else { return };
                let s = unsafe { b.GetSize() };
                let whole = (dest.w - r.w).abs() < 0.6 && (dest.h - r.h).abs() < 0.6;
                if rad[0] <= 0.0 && !tile.0 && !tile.1 {
                    unsafe { if !whole { self.clip(*r); } self.dc.DrawBitmap(&b, Some(&rf(*dest)), a, D2D1_INTERPOLATION_MODE_LINEAR, None, None); if !whole { self.unclip(); } }
                } else {
                    unsafe {
                        let e = |t: bool| if t { D2D1_EXTEND_MODE_WRAP } else { D2D1_EXTEND_MODE_CLAMP };
                        let m = Matrix3x2 { M11: dest.w / s.width, M12: 0.0, M21: 0.0, M22: dest.h / s.height, M31: dest.x, M32: dest.y };
                        let area = R { x: if tile.0 { r.x } else { r.x.max(dest.x) }, y: if tile.1 { r.y } else { r.y.max(dest.y) }, w: if tile.0 { r.w } else { (r.x + r.w).min(dest.x + dest.w) - r.x.max(dest.x) }, h: if tile.1 { r.h } else { (r.y + r.h).min(dest.y + dest.h) - r.y.max(dest.y) } };
                        if area.w <= 0.0 || area.h <= 0.0 { return; }
                        if let Ok(br) = self.dc.CreateBitmapBrush(&b, Some(&D2D1_BITMAP_BRUSH_PROPERTIES1 { extendModeX: e(tile.0), extendModeY: e(tile.1), interpolationMode: D2D1_INTERPOLATION_MODE_LINEAR }), Some(&D2D1_BRUSH_PROPERTIES { opacity: a, transform: m })) { self.fill_with(area, rad[0], &br.cast().unwrap()); }
                    }
                }
            }
            Item::Path { d, m, fill, stroke, sw, evenodd } => {
                let Some(g) = self.geom(d, *evenodd) else { return };
                let b = self.base;
                self.set(crate::svg::mul(b, *m));
                if let Some(c) = fill { self.fill_path(&g, *c, a); }
                if let Some(c) = stroke { if *sw > 0.0 { self.stroke_path(&g, *sw, *c, a); } }
                self.set(b);
            }
            Item::Video { r, dest, id, rad } => {
                self.clip(*r); let g = if rad.iter().any(|x| *x > 0.0) { self.round(*r, rad) } else { None };
                if let Some(g) = &g { self.mask(g); } unsafe { self.draw_film(*id, *dest); if g.is_some() { self.dc.PopLayer(); } }
                self.unclip();
            }
            Item::Frost { .. } => {}
            Item::Caret { r, c } => if caret { self.fill(*r, 0.0, *c, a) },
        }
    }

    /// Снимок цели рисования в PNG (для тестов).
    pub fn save_png(&mut self, path: &str) -> Result<()> {
        use windows::Win32::{Graphics::Imaging::*, System::Com::*};
        unsafe {
            let sz = self.target.as_ref().unwrap().GetPixelSize();
            let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: PF, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..Default::default() };
            let b = self.dc.CreateBitmap(sz, None, 0, &p)?;
            b.CopyFromBitmap(None, self.target.as_ref().unwrap(), None)?;
            let m = b.Map(D2D1_MAP_OPTIONS_READ)?;
            let mut px = vec![0u8; (sz.width * sz.height * 4) as usize];
            for y in 0..sz.height as usize { let s = std::slice::from_raw_parts(m.bits.add(y * m.pitch as usize), sz.width as usize * 4); px[y * sz.width as usize * 4..][..s.len()].copy_from_slice(s); }
            b.Unmap()?;
            for p in px.chunks_exact_mut(4) { p[3] = 255; }
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let s = f.CreateStream()?;
            s.InitializeFromFilename(&HSTRING::from(path), GENERIC_WRITE.0)?;
            let e = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            e.Initialize(&s, WICBitmapEncoderNoCache)?;
            let mut fr = None; let mut bag = None;
            e.CreateNewFrame(&mut fr, &mut bag)?;
            let fr = fr.unwrap();
            fr.Initialize(None)?;
            fr.SetSize(sz.width, sz.height)?;
            let mut pf = GUID_WICPixelFormat32bppBGRA;
            fr.SetPixelFormat(&mut pf)?;
            fr.WritePixels(sz.height, sz.width * 4, &px)?;
            fr.Commit()?; e.Commit()?;
            Ok(())
        }
    }
}
const PF: D2D1_PIXEL_FORMAT = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };

#[cfg(test)]
mod tests {
    use super::*;
    /// Растянутая по частям тень совпадает с цельной, не лезет под блок и считается один раз
    #[test] fn shadow_in_parts() {
        let shot = |w: f32, h: f32| { let mut g = Gfx::new(None, 400, 300, 1.0).unwrap(); g.begin(); g.clear(0xffffffff); let r = R::new(60.0, 60.0, w, h);
            for _ in 0..3 { g.shade(R::new(r.x, r.y + 6.0, r.w, r.h), Some(r), 10.0, 20.0, false, 0x000000ff, 0.25); } assert_eq!(g.shades.borrow().len(), 1); g.end(false).unwrap();
            let p = std::env::temp_dir().join(format!("aska-shade-{}-{w}.png", std::process::id())); g.save_png(p.to_str().unwrap()).unwrap(); let i = Img::new(std::fs::read(&p).unwrap()).unwrap(); let _ = std::fs::remove_file(&p); i.decode(400, 300).unwrap() };
        let at = |p: &Pixels, x: usize, y: usize| p.data[(y * p.w as usize + x) * 4] as i32;
        let (big, small) = (shot(260.0, 160.0), shot(70.0, 60.0)); assert_eq!((at(&big, 190, 140), at(&big, 5, 5)), (255, 255)); assert!(at(&big, 190, 223) < 200);
        // Левый верхний угол одинаков, правый нижний — со сдвигом на разницу размеров; вдоль стороны тень ровная
        for y in 40..90 { for x in 40..90 { assert!((at(&big, x, y) - at(&small, x, y)).abs() <= 1, "{x} {y}"); } } for y in 100..140 { for x in 110..150 { assert!((at(&big, x + 190, y + 100) - at(&small, x, y)).abs() <= 1, "{x} {y}"); } }
        for x in 100..280 { assert_eq!(at(&big, x, 226), at(&big, 100, 226)); }
    }
}
