//! Картинки: хранятся сжатыми, распаковываются по требованию (WIC).
use std::sync::atomic::{AtomicU64, Ordering};
use windows::core::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

#[derive(Debug)]
pub struct Img { pub id: u64, pub bytes: Vec<u8>, pub w: u32, pub h: u32, /// готовые пиксели холста и их версия
    pub raw: Option<Pixels>, pub ver: u64, /// картинка закрытого процесса: распаковать её может только он
    pub far: Option<Far> }
/// Просит владельца распаковать картинку к размеру; пиксели придут событием
#[derive(Clone)]
pub struct Far(pub std::sync::Arc<dyn Fn(u32, u32) + Send + Sync>);
impl std::fmt::Debug for Far { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str("Far") } }
#[derive(Debug, Clone)]
pub struct Pixels { pub w: u32, pub h: u32, pub data: Vec<u8> }

const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 64_000_000;

pub fn next_id() -> u64 { static ID: AtomicU64 = AtomicU64::new(1); ID.fetch_add(1, Ordering::Relaxed) }
pub fn wic() -> Result<IWICImagingFactory> {
    thread_local!(static F: std::cell::RefCell<Option<IWICImagingFactory>> = const { std::cell::RefCell::new(None) });
    F.with(|f| {
        if let Some(x) = &*f.borrow() { return Ok(x.clone()); }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let x: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            *f.borrow_mut() = Some(x.clone());
            Ok(x)
        }
    })
}
unsafe fn frame(f: &IWICImagingFactory, b: &[u8]) -> Result<IWICBitmapFrameDecode> {
    let s = f.CreateStream()?;
    s.InitializeFromMemory(b)?;
    f.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)
}
/// Сжатие в PNG: toDataURL и toBlob
pub fn png(p: &Pixels) -> Option<Vec<u8>> {
    unsafe {
        let f = wic().ok()?; let s = windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal(None, true).ok()?; let e = f.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null()).ok()?; e.Initialize(&s, WICBitmapEncoderNoCache).ok()?;
        let (mut fr, mut bag) = (None, None); e.CreateNewFrame(&mut fr, &mut bag).ok()?; let fr = fr?; fr.Initialize(None).ok()?; fr.SetSize(p.w, p.h).ok()?; let mut pf = GUID_WICPixelFormat32bppBGRA; fr.SetPixelFormat(&mut pf).ok()?;
        let mut d = p.data.clone(); for q in d.chunks_exact_mut(4) { let a = q[3] as u32; if a != 0 && a != 255 { for c in &mut q[..3] { *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8; } } } fr.WritePixels(p.h, p.w * 4, &d).ok()?; fr.Commit().ok()?; e.Commit().ok()?;
        let mut n = 0u64; s.Seek(0, STREAM_SEEK_CUR, Some(&mut n)).ok()?; s.Seek(0, STREAM_SEEK_SET, None).ok()?; let mut o = vec![0u8; n as usize]; let mut got = 0; s.Read(o.as_mut_ptr() as *mut _, n as u32, Some(&mut got)).ok().ok()?; o.truncate(got as usize); Some(o)
    }
}
/// Допускаем только известные форматы: WIC умеет подключать сторонние кодеки, это лишняя поверхность атаки.
pub fn sniff(b: &[u8]) -> bool {
    b.starts_with(b"\x89PNG\r\n") || b.starts_with(b"\xff\xd8\xff") || b.starts_with(b"GIF8") || (b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP") || b.starts_with(b"BM") || b.starts_with(b"\0\0\x01\0") || (b.len() > 12 && &b[4..8] == b"ftyp" && matches!(&b[8..12], b"avif" | b"avis"))
}
impl Img {
    pub fn new(bytes: Vec<u8>) -> Option<Img> {
        if !sniff(&bytes) { return None; }
        let (mut w, mut h) = (0, 0);
        unsafe { frame(&wic().ok()?, &bytes).ok()?.GetSize(&mut w, &mut h).ok()?; }
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w as u64 * h as u64 > MAX_PIXELS { return None; }
        Some(Img { id: next_id(), bytes, w, h, raw: None, ver: 0, far: None })
    }
    pub fn raw(id: u64, p: Pixels) -> Img { Img { id, bytes: vec![], w: p.w, h: p.h, raw: Some(p), ver: next_id(), far: None } }
    /// Распаковка сразу в нужном размере: большая фотография не занимает лишнюю память.
    pub fn decode(&self, tw: u32, th: u32) -> Option<Pixels> {
        if let Some(p) = &self.raw { return Some(p.clone()); }
        unsafe {
            let f = wic().ok()?;
            let fr = frame(&f, &self.bytes).ok()?;
            let k = (tw as f32 / self.w as f32).max(th as f32 / self.h as f32);
            let (w, h) = if k < 0.75 { (((self.w as f32 * k).ceil() as u32).max(1), ((self.h as f32 * k).ceil() as u32).max(1)) } else { (self.w, self.h) };
            let conv = f.CreateFormatConverter().ok()?;
            conv.Initialize(&fr, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            let mut data = vec![0u8; (w * h * 4) as usize];
            if (w, h) != (self.w, self.h) {
                let s = f.CreateBitmapScaler().ok()?;
                s.Initialize(&conv, w, h, WICBitmapInterpolationModeFant).ok()?;
                s.CopyPixels(std::ptr::null(), w * 4, &mut data).ok()?;
            } else { conv.CopyPixels(std::ptr::null(), w * 4, &mut data).ok()?; }
            Some(Pixels { w, h, data })
        }
    }
    /// Все точки как есть: RGBA, цвет не умножен на прозрачность
    pub fn rgba(&self) -> Option<Pixels> { unsafe { let f = wic().ok()?; let fr = frame(&f, &self.bytes).ok()?; let c = f.CreateFormatConverter().ok()?; c.Initialize(&fr, &GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?; let mut data = vec![0u8; (self.w * self.h * 4) as usize]; c.CopyPixels(std::ptr::null(), self.w * 4, &mut data).ok()?; Some(Pixels { w: self.w, h: self.h, data }) } }
}
