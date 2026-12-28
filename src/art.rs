//! Живая картинка стартовой страницы. Рисунок один, движение считает шейдер на видеокарте:
//! волосы, дыхание, моргание, поворот за курсором. Поверх кружат лепестки.
use crate::gfx::*;
use crate::img::Img;
use crate::paint::R;
use crate::svg::mul;
use std::f32::consts::TAU;
use std::sync::Arc;
use windows::core::*;
use windows::Win32::Graphics::Direct2D::Common as D2;
use windows::Win32::Graphics::{Direct2D::*, Direct3D::*, Direct3D11::*, Dxgi::Common::*, Dxgi::*};

/// Размер исходного рисунка
pub const W: f32 = 470.0;
pub const H: f32 = 414.0;
/// Знак ASKA в координатах 900x900
pub const LOGO: &str = "M450 32L900 830L457 314L331 242ZM315 271L425 334L0 830ZM431 358L301 591L177 692L414 550L327 712L13 846ZM469 358L599 591L723 692L486 550L573 712L887 846Z";
static PIC: &[u8] = include_bytes!("../assets/girl.jpg");
static VS: &[u8] = include_bytes!("../assets/wall_vs.cso");
static PS: &[u8] = include_bytes!("../assets/wall_ps.cso");

fn hash(n: u32) -> f32 { let mut x = n.wrapping_mul(0x9E3779B1); x ^= x >> 15; x = x.wrapping_mul(0x85EBCA77); x ^= x >> 13; x = x.wrapping_mul(0xC2B2AE3D); x ^= x >> 16; (x & 0xffffff) as f32 / 16777215.0 }
fn smooth(t: f32) -> f32 { let t = t.clamp(0.0, 1.0); t * t * (3.0 - 2.0 * t) }

struct Gpu { cx: ID3D11DeviceContext, vs: ID3D11VertexShader, ps: ID3D11PixelShader, cb: ID3D11Buffer, sm: ID3D11SamplerState, pic: ID3D11ShaderResourceView, out: Option<(u32, u32, ID3D11RenderTargetView, ID2D1Bitmap1)> }
pub struct Art { pub t: f32, look: (f32, f32), blink: f32, next: f32, gpu: Option<Gpu>, /// своя картинка пользователя; None внутри — файл не открылся
    pic: Option<Option<Arc<Img>>> }
impl Default for Art { fn default() -> Self { Self::new() } }

impl Gpu {
    fn new(g: &Gfx) -> Result<Gpu> {
        unsafe {
            let d = &g.dev;
            let (mut vs, mut ps, mut cb, mut sm, mut tx, mut pic) = (None, None, None, None, None, None);
            d.CreateVertexShader(VS, None, Some(&mut vs))?;
            d.CreatePixelShader(PS, None, Some(&mut ps))?;
            d.CreateBuffer(&D3D11_BUFFER_DESC { ByteWidth: 64, Usage: D3D11_USAGE_DEFAULT, BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32, ..Default::default() }, None, Some(&mut cb))?;
            d.CreateSamplerState(&D3D11_SAMPLER_DESC { Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR, AddressU: D3D11_TEXTURE_ADDRESS_CLAMP, AddressV: D3D11_TEXTURE_ADDRESS_CLAMP, AddressW: D3D11_TEXTURE_ADDRESS_CLAMP, ComparisonFunc: D3D11_COMPARISON_NEVER, MaxLOD: 0.0, ..Default::default() }, Some(&mut sm))?;
            // Рисунок чёрно-белый: в видеопамяти хватает одного канала
            let i = Img::new(PIC.to_vec()).ok_or(Error::from(windows::Win32::Foundation::E_FAIL))?;
            let p = i.decode(i.w, i.h).ok_or(Error::from(windows::Win32::Foundation::E_FAIL))?;
            let gray: Vec<u8> = p.data.chunks_exact(4).map(|c| c[1]).collect();
            d.CreateTexture2D(&D3D11_TEXTURE2D_DESC { Width: p.w, Height: p.h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_R8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_IMMUTABLE, BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32, ..Default::default() }, Some(&D3D11_SUBRESOURCE_DATA { pSysMem: gray.as_ptr() as _, SysMemPitch: p.w, SysMemSlicePitch: 0 }), Some(&mut tx))?;
            d.CreateShaderResourceView(&tx.unwrap(), None, Some(&mut pic))?;
            Ok(Gpu { cx: d.GetImmediateContext()?, vs: vs.unwrap(), ps: ps.unwrap(), cb: cb.unwrap(), sm: sm.unwrap(), pic: pic.unwrap(), out: None })
        }
    }
    fn target(&mut self, g: &Gfx, w: u32, h: u32) -> Result<()> {
        if self.out.as_ref().map(|o| (o.0, o.1)) == Some((w, h)) { return Ok(()); }
        self.out = None;
        unsafe {
            let (mut t, mut v) = (None, None);
            g.dev.CreateTexture2D(&D3D11_TEXTURE2D_DESC { Width: w, Height: h, MipLevels: 1, ArraySize: 1, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, Usage: D3D11_USAGE_DEFAULT, BindFlags: (D3D11_BIND_SHADER_RESOURCE.0 | D3D11_BIND_RENDER_TARGET.0) as u32, ..Default::default() }, None, Some(&mut t))?;
            let t: ID3D11Texture2D = t.unwrap();
            g.dev.CreateRenderTargetView(&t, None, Some(&mut v))?;
            let p = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2::D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2::D2D1_ALPHA_MODE_IGNORE }, dpiX: 96.0, dpiY: 96.0, ..Default::default() };
            let b = g.dc.CreateBitmapFromDxgiSurface(&t.cast::<IDXGISurface>()?, Some(&p))?;
            self.out = Some((w, h, v.unwrap(), b));
        }
        Ok(())
    }
}

impl Art {
    pub fn new() -> Art { Art { t: 0.0, look: (0.0, 0.0), blink: -9.0, next: 2.5, gpu: None, pic: None } }
    /// target — направление взгляда, -1..1
    pub fn step(&mut self, dt: f32, target: (f32, f32)) {
        self.t += dt;
        let k = 1.0 - (-dt * 3.0).exp();
        self.look.0 += (target.0.clamp(-1.0, 1.0) - self.look.0) * k;
        self.look.1 += (target.1.clamp(-1.0, 1.0) - self.look.1) * k;
        if self.t > self.next { self.blink = self.t; let r = hash((self.t * 10.0) as u32); self.next = self.t + if r < 0.15 { 0.42 } else { 2.8 + r * 4.0 }; }
    }
    /// Фиксированный момент времени (для снимков); shut — веки закрыты
    pub fn at(&mut self, t: f32, shut: bool) { self.t = t; self.blink = if shut { t - 0.11 } else { -9.0 }; }
    /// Освобождает видеопамять, когда стартовая страница не видна
    pub fn free(&mut self) { self.gpu = None; self.pic = None; }
    /// Своя картинка: читается, когда понадобилась; false — её нет или файл испорчен
    pub fn own(&mut self, p: &std::path::Path) -> bool { if self.pic.is_none() { self.pic = Some(std::fs::read(p).ok().and_then(Img::new).map(Arc::new)); } self.has() }
    pub fn has(&self) -> bool { matches!(self.pic, Some(Some(_))) }
    pub fn draw_own(&self, g: &mut Gfx, r: R, full: bool, bg: u32) {
        let Some(Some(i)) = &self.pic else { return };
        // Картинка чуть больше места под неё: медленно дышит и отходит вслед за курсором
        let k = (r.w / i.w as f32).max(r.h / i.h as f32) * 1.045; let (w, h) = (i.w as f32 * k, i.h as f32 * k); let z = 1.0 + 0.010 * (self.t * 0.35).sin(); let (w, h) = (w * z, h * z);
        let (x, y) = (r.x + (r.w - w) / 2.0 - self.look.0 * r.w * 0.014, r.y + (r.h - h) / 2.0 - self.look.1 * r.h * 0.014);
        g.clip(r); g.image(i, R::new(x, y, w, h), 0.0); let c = bg & 0xffffff00;
        if full { g.fill(r, 0.0, bg, 0.24); if let Some(b) = g.radial((r.x + r.w / 2.0, r.y + r.h * 0.5), (r.w * 0.42, r.h * 0.46), &[(0.0, bg), (1.0, c)], 0.45) { g.fill_with(r, 0.0, &b.into()); } }
        else if let Some(b) = g.linear((r.x + r.w * 0.55, 0.0), (r.x + r.w, 0.0), &[(0.0, c), (0.55, c | 0x8c), (1.0, bg)], 1.0) { g.fill_with(r, 0.0, &b.into()); }
        g.unclip(); self.petals(g, r);
    }

    /// Готовит кадр на видеокарте. Вызывать до Gfx::begin.
    pub fn render(&mut self, g: &Gfx, r: R, bg: u32) {
        let (w, h) = ((r.w * g.scale).round().max(1.0) as u32, (r.h * g.scale).round().max(1.0) as u32);
        if self.gpu.is_none() { self.gpu = Gpu::new(g).ok(); }
        let d = self.t - self.blink;
        let shut = if !(0.0..0.30).contains(&d) { 0.0 } else if d < 0.09 { smooth(d / 0.09) } else if d < 0.13 { 1.0 } else { 1.0 - smooth((d - 0.13) / 0.17) };
        let k = (r.w / W).max(r.h / H);
        let (cw, ch) = (r.w / k, r.h / k);
        let c = |s: u32| ((bg >> s) & 255) as f32 / 255.0;
        let data: [f32; 16] = [(W - cw) * 0.55, (H - ch) * 0.15, cw, ch, self.t, self.look.0, self.look.1, shut, c(24), c(16), c(8), 1.0, 0.52, 0.0, 0.0, 0.0];
        let Some(p) = &mut self.gpu else { return };
        if p.target(g, w, h).is_err() { self.gpu = None; return; }
        unsafe {
            let cx = &p.cx;
            cx.UpdateSubresource(&p.cb, 0, None, data.as_ptr() as _, 0, 0);
            cx.ClearState();
            cx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            cx.VSSetShader(&p.vs, None);
            cx.PSSetShader(&p.ps, None);
            cx.PSSetConstantBuffers(0, Some(&[Some(p.cb.clone())]));
            cx.PSSetSamplers(0, Some(&[Some(p.sm.clone())]));
            cx.PSSetShaderResources(0, Some(&[Some(p.pic.clone())]));
            cx.RSSetViewports(Some(&[D3D11_VIEWPORT { Width: w as f32, Height: h as f32, MaxDepth: 1.0, ..Default::default() }]));
            cx.OMSetRenderTargets(Some(&[Some(p.out.as_ref().unwrap().2.clone())]), None);
            cx.Draw(3, 0);
            cx.ClearState();
        }
    }
    pub fn draw(&self, g: &mut Gfx, r: R) {
        let Some(o) = self.gpu.as_ref().and_then(|p| p.out.as_ref()) else { return };
        let q = D2::D2D_RECT_F { left: r.x, top: r.y, right: r.x + r.w, bottom: r.y + r.h };
        unsafe { g.dc.DrawBitmap(&o.3, Some(&q), 1.0, D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, None, None); }
        self.petals(g, r);
    }
    /// Лепестки: тёмные на светлом фоне, светлый контур держит их на тёмном
    fn petals(&self, g: &mut Gfx, r: R) {
        let (root, t) = (g.base, self.t);
        let shape: std::sync::Arc<str> = { static S: std::sync::OnceLock<std::sync::Arc<str>> = std::sync::OnceLock::new(); S.get_or_init(|| "M0 -17C8 -12 12 -3 8 6C6 12 3 15 1 12L-1 14C-6 12 -11 5 -9 -3C-7 -10 -4 -14 0 -17Z".into()).clone() };
        let Some(p) = g.geom(&shape, false) else { return };
        g.clip(r);
        for i in 0..17u32 {
            let h = |k: u32| hash(i * 9 + k + 4000);
            let z = 0.45 + h(1) * 0.95;
            let sp = r.h * (0.028 + 0.030 * h(2)) * z;
            let y = (h(3) * (r.h + 80.0) + t * sp) % (r.h + 80.0) - 40.0;
            let x = (h(4) * r.w * 1.1 + t * sp * 0.55 + (t * (0.5 + h(5) * 0.5) + h(6) * TAU).sin() * 26.0 * z).rem_euclid(r.w * 1.1 + 40.0) - 20.0;
            let (s, c) = (t * (0.35 + h(7) * 0.6) + h(8) * TAU).sin_cos();
            let flip = 0.25 + 0.75 * (t * (0.8 + h(5)) + h(2) * TAU).sin().abs();
            let a = (1.0 - (x / r.w - 0.45).max(0.0) * 1.6).clamp(0.0, 1.0) * (0.5 + 0.5 * h(6));
            g.set(mul(root, mul([c * z, s * z, -s * z, c * z, r.x + x, r.y + y], [flip, 0.0, 0.0, 1.0, 0.0, 0.0])));
            g.fill_path(&p, 0x15151aff, a);
            g.stroke_path(&p, 0.8, 0xffffffff, a * 0.28);
        }
        g.set(root);
        g.unclip();
    }
}
