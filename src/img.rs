//! Картинки: хранятся сжатыми, распаковываются по требованию (WIC).
use std::sync::atomic::{AtomicU64, Ordering};
use windows::core::*;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;

#[derive(Debug)]
pub struct Img { pub id: u64, pub bytes: Vec<u8>, pub w: u32, pub h: u32 }
pub struct Pixels { pub w: u32, pub h: u32, pub data: Vec<u8> }

const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 64_000_000;

fn wic() -> Result<IWICImagingFactory> {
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
/// Допускаем только известные форматы: WIC умеет подключать сторонние кодеки, это лишняя поверхность атаки.
pub fn sniff(b: &[u8]) -> bool {
    b.starts_with(b"\x89PNG\r\n") || b.starts_with(b"\xff\xd8\xff") || b.starts_with(b"GIF8") || (b.len() > 12 && &b[..4] == b"RIFF" && &b[8..12] == b"WEBP") || b.starts_with(b"BM") || b.starts_with(b"\0\0\x01\0") || (b.len() > 12 && &b[4..8] == b"ftyp" && matches!(&b[8..12], b"avif" | b"avis"))
}
impl Img {
    pub fn new(bytes: Vec<u8>) -> Option<Img> {
        static ID: AtomicU64 = AtomicU64::new(1);
        if !sniff(&bytes) { return None; }
        let (mut w, mut h) = (0, 0);
        unsafe { frame(&wic().ok()?, &bytes).ok()?.GetSize(&mut w, &mut h).ok()?; }
        if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || w as u64 * h as u64 > MAX_PIXELS { return None; }
        Some(Img { id: ID.fetch_add(1, Ordering::Relaxed), bytes, w, h })
    }
    /// Распаковка сразу в нужном размере: большая фотография не занимает лишнюю память.
    pub fn decode(&self, tw: u32, th: u32) -> Option<Pixels> {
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
}
