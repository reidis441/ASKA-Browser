//! Декодеры Windows (Media Foundation): H.264, VP8, VP9, AAC, MP3, Opus. Работают в закрытом процессе вкладки.
use windows::core::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::Com::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec { H264, Vp8, Vp9, Aac, Mp3, Opus, /// несжатый звук: байт на отсчёт; с плавающей точкой
    Pcm(u8, bool) }
/// Как устроена дорожка: extra — настройки декодера (avcC, AudioSpecificConfig, OpusHead)
#[derive(Clone, Debug, PartialEq)]
pub struct Setup { pub codec: Codec, pub w: u32, pub h: u32, pub rate: u32, pub ch: u32, pub extra: Vec<u8> }
impl Setup { pub fn video(&self) -> bool { matches!(self.codec, Codec::H264 | Codec::Vp8 | Codec::Vp9) } }
/// Кадр NV12 без полей: w*h яркости, затем вдвое меньшие пары цвета
#[derive(Clone, Debug)]
pub struct Pic { pub w: u32, pub h: u32, pub data: Vec<u8>, pub hd: bool, pub full: bool }
impl Pic { pub fn good(&self) -> bool { self.w > 0 && self.h > 0 && self.w <= 8192 && self.h <= 8192 && self.w % 2 == 0 && self.h % 2 == 0 && self.data.len() as u64 == self.w as u64 * self.h as u64 * 3 / 2 } }
impl Pic {
    /// Кадр для холста: цвета RGB, размер не больше нужного — огромный кадр ради маленькой картинки не разворачивается
    pub fn pixels(&self, tw: f32, th: f32) -> crate::img::Pixels {
        let k = (self.w as f32 / tw.max(1.0)).min(self.h as f32 / th.max(1.0)).floor().clamp(1.0, 64.0) as usize; let (sw, sh) = (self.w as usize, self.h as usize); let (w, h) = (sw.div_ceil(k), sh.div_ceil(k)); let uv = &self.data[sw * sh..];
        let (kr, kb) = if self.hd { (0.2126f32, 0.0722f32) } else { (0.299, 0.114) }; let kg = 1.0 - kr - kb; let (sy, sc, o) = if self.full { (1.0, 1.0, 0) } else { (255.0 / 219.0, 255.0 / 224.0, 16) }; let f = |x: f32| (x * 65536.0) as i32;
        let (cy, rv, bu) = (f(sy), f(2.0 * (1.0 - kr) * sc), f(2.0 * (1.0 - kb) * sc)); let (gu, gv) = (f(-2.0 * (1.0 - kb) * sc * kb / kg), f(-2.0 * (1.0 - kr) * sc * kr / kg)); let mut out = vec![255u8; w * h * 4]; let n = k.min(4);
        for (j, row) in out.chunks_exact_mut(w * 4).enumerate() { for (i, p) in row.chunks_exact_mut(4).enumerate() {
            let (x, y) = (i * k, j * k); let l = if k == 1 { self.data[y * sw + x] as i32 } else { let mut s = 0; for b in 0..n { let yy = (y + b * k / n).min(sh - 1) * sw; for a in 0..n { s += self.data[yy + (x + a * k / n).min(sw - 1)] as i32; } } s / (n * n) as i32 };
            let c = ((y + k / 2).min(sh - 1) / 2) * sw + ((x + k / 2).min(sw - 1) / 2) * 2; let (l, u, v) = ((l - o) * cy + 32768, uv[c] as i32 - 128, uv[c + 1] as i32 - 128); let g = |x: i32| (x >> 16).clamp(0, 255) as u8;
            p[0] = g(l + bu * u); p[1] = g(l + gu * u + gv * v); p[2] = g(l + rv * v);
        } }
        crate::img::Pixels { w: w as u32, h: h as u32, data: out }
    }
}
pub enum Out { Pic(f64, Pic), /// время и звук 48 кГц стерео
    Sound(f64, Vec<[f32; 2]>) }

/// Частота, в которую приводится весь звук
pub const RATE: u32 = 48000;
const TICK: f64 = 1e7;

pub struct Decoder { t: Option<IMFTransform>, s: Setup, w: u32, h: u32, crop: (u32, u32, u32, u32), stride: u32, hd: bool, full: bool, rate: u32, ch: u32, float: bool, pre: Vec<u8>, nal: usize, first: bool, res: Resample, buf: Option<IMFSample>, room: u32, fails: u32 }
// Каждый декодер живёт в одном потоке
fn startup() -> bool { use std::sync::OnceLock; static S: OnceLock<bool> = OnceLock::new(); *S.get_or_init(|| unsafe { windows::Win32::System::LibraryLoader::LoadLibraryW(windows::core::w!("mfplat.dll")).is_ok() && MFStartup(MF_VERSION, MFSTARTUP_LITE).is_ok() }) }
/// Умеет ли эта Windows такой формат
pub fn can(c: Codec) -> bool {
    use std::{collections::HashMap, sync::Mutex}; static M: Mutex<Option<HashMap<u8, bool>>> = Mutex::new(None); let k = match c { Codec::H264 => 0, Codec::Vp8 => 1, Codec::Vp9 => 2, Codec::Aac => 3, Codec::Mp3 => 4, Codec::Opus => 5, Codec::Pcm(..) => return true };
    if let Some(v) = M.lock().unwrap().get_or_insert_with(HashMap::new).get(&k) { return *v; }
    // Проверка в отдельном потоке: состояние COM вызвавшего не меняется
    let v = std::thread::spawn(move || { com(); Decoder::new(&sample(c)).is_ok() }).join().unwrap_or(false); M.lock().unwrap().as_mut().unwrap().insert(k, v); v
}
fn sample(c: Codec) -> Setup { let v = matches!(c, Codec::H264 | Codec::Vp8 | Codec::Vp9); Setup { codec: c, w: if v { 640 } else { 0 }, h: if v { 360 } else { 0 }, rate: 48000, ch: 2, extra: if c == Codec::Aac { vec![0x11, 0x90] } else { vec![] } } }
pub fn com() { unsafe { let _ = CoInitializeEx(None, COINIT_MULTITHREADED); } }

fn bad() -> Error { Error::from(MF_E_INVALIDMEDIATYPE) }
fn pair(a: u32, b: u32) -> u64 { (a as u64) << 32 | b as u64 }
impl Decoder {
    pub fn new(s: &Setup) -> Result<Decoder> {
        let mut d = Decoder { t: None, s: s.clone(), w: s.w, h: s.h, crop: (0, 0, s.w, s.h), stride: s.w, hd: s.h >= 720, full: false, rate: s.rate, ch: s.ch, float: true, pre: vec![], nal: 4, first: true, res: Resample::default(), buf: None, room: 0, fails: 0 };
        if s.video() { if s.w > 8192 || s.h > 8192 { return Err(bad()); } } else if !(1..=8).contains(&s.ch) || !(4000..=192000).contains(&s.rate) { return Err(bad()); }
        if let Codec::Pcm(..) = s.codec { return Ok(d); }
        if !startup() { return Err(bad()); }
        unsafe {
            let id = match s.codec { Codec::H264 => CLSID_MSH264DecoderMFT, Codec::Vp8 | Codec::Vp9 => CLSID_MSVPxDecoder, Codec::Aac => CLSID_MSAACDecMFT, Codec::Mp3 => CLSID_MP3DecMediaObject, _ => CLSID_MSOpusDecoder };
            let t: IMFTransform = CoCreateInstance(&id, None, CLSCTX_INPROC_SERVER)?; let m = MFCreateMediaType()?;
            m.SetGUID(&MF_MT_MAJOR_TYPE, if s.video() { &MFMediaType_Video } else { &MFMediaType_Audio })?;
            m.SetGUID(&MF_MT_SUBTYPE, &match s.codec { Codec::H264 => MFVideoFormat_H264, Codec::Vp8 => MFVideoFormat_VP80, Codec::Vp9 => MFVideoFormat_VP90, Codec::Aac => MFAudioFormat_AAC, Codec::Mp3 => MFAudioFormat_MP3, _ => MFAudioFormat_Opus })?;
            if s.video() { m.SetUINT64(&MF_MT_FRAME_SIZE, pair(s.w.max(16), s.h.max(16)))?; m.SetUINT32(&MF_MT_INTERLACE_MODE, MFVideoInterlace_MixedInterlaceOrProgressive.0 as u32)?; }
            else {
                m.SetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND, s.rate)?; m.SetUINT32(&MF_MT_AUDIO_NUM_CHANNELS, s.ch)?;
                match s.codec {
                    Codec::Aac => { m.SetUINT32(&MF_MT_AAC_PAYLOAD_TYPE, 0)?; m.SetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE, 16)?; let mut u = vec![0u8, 0, 0xfe, 0, 0, 0, 0, 0, 0, 0, 0, 0]; u.extend(&s.extra); m.SetBlob(&MF_MT_USER_DATA, &u)?; }
                    Codec::Mp3 => { m.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16000)?; m.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 1)?; m.SetBlob(&MF_MT_USER_DATA, &[1, 0, 2, 0, 0, 0, 0x80, 4, 1, 0, 0x71, 5])?; }
                    _ => { m.SetUINT32(&MF_MT_AUDIO_AVG_BYTES_PER_SECOND, 16000)?; m.SetUINT32(&MF_MT_AUDIO_BLOCK_ALIGNMENT, 1)?; if !s.extra.is_empty() { m.SetBlob(&MF_MT_USER_DATA, &s.extra)?; } }
                }
            }
            t.SetInputType(0, &m, 0)?; d.t = Some(t); d.output()?; if s.codec == Codec::H264 { d.avcc(); }
            let _ = d.t.as_ref().unwrap().ProcessMessage(MFT_MESSAGE_NOTIFY_BEGIN_STREAMING, 0);
        }
        Ok(d)
    }
    /// Настройки H.264 (SPS и PPS) подаются декодеру перед первым кадром
    fn avcc(&mut self) {
        let x = &self.s.extra; if x.len() < 7 { self.nal = 0; return; } self.nal = (x[4] & 3) as usize + 1; let mut i = 6; let mut n = x[5] & 31; let mut o = vec![];
        for round in 0..2 { for _ in 0..n { let Some(l) = x.get(i..i + 2) else { break }; let l = u16::from_be_bytes([l[0], l[1]]) as usize; let Some(b) = x.get(i + 2..i + 2 + l) else { break }; o.extend([0, 0, 0, 1]); o.extend(b); i += 2 + l; } if round == 0 { n = x.get(i).copied().unwrap_or(0); i += 1; } } self.pre = o;
    }
    /// Выбирает вид готовых данных: NV12 либо звук
    unsafe fn output(&mut self) -> Result<()> {
        let t = self.t.as_ref().unwrap();
        for i in 0..40 {
            let m = t.GetOutputAvailableType(0, i)?; let g = m.GetGUID(&MF_MT_SUBTYPE)?;
            if self.s.video() { if g != MFVideoFormat_NV12 { continue; } } else if g != MFAudioFormat_Float && g != MFAudioFormat_PCM { continue; }
            if t.SetOutputType(0, &m, 0).is_err() { continue; } let m = t.GetOutputCurrentType(0).unwrap_or(m);
            if self.s.video() {
                let z = m.GetUINT64(&MF_MT_FRAME_SIZE)?; self.w = (z >> 32) as u32; self.h = z as u32; self.stride = m.GetUINT32(&MF_MT_DEFAULT_STRIDE).unwrap_or(self.w); if self.stride > 1 << 16 || self.stride < self.w { self.stride = self.w; }
                self.crop = (0, 0, self.w, self.h); let mut a = MFVideoArea::default(); let p = std::slice::from_raw_parts_mut(&mut a as *mut _ as *mut u8, std::mem::size_of::<MFVideoArea>());
                if m.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, p, None).is_ok() { let (x, y, w, h) = (a.OffsetX.value.max(0) as u32, a.OffsetY.value.max(0) as u32, a.Area.cx.max(0) as u32, a.Area.cy.max(0) as u32); if w > 0 && h > 0 && x + w <= self.w && y + h <= self.h { self.crop = (x, y, w, h); } }
                self.hd = match m.GetUINT32(&MF_MT_YUV_MATRIX) { Ok(x) if x == MFVideoTransferMatrix_BT601.0 as u32 => false, Ok(x) if x == MFVideoTransferMatrix_BT709.0 as u32 => true, _ => self.crop.3 >= 720 }; self.full = m.GetUINT32(&MF_MT_VIDEO_NOMINAL_RANGE).is_ok_and(|r| r == MFNominalRange_0_255.0 as u32);
            } else { self.rate = m.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?; self.ch = m.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)?; self.float = g == MFAudioFormat_Float; if !self.float && m.GetUINT32(&MF_MT_AUDIO_BITS_PER_SAMPLE).unwrap_or(16) != 16 { continue; } }
            self.room = t.GetOutputStreamInfo(0)?.cbSize.max(if self.s.video() { self.stride * self.h * 3 / 2 } else { 1 << 16 }).min(200 << 20); self.buf = None; return Ok(());
        }
        Err(bad())
    }
    /// Подаёт порцию сжатых данных. want — нужен ли кадр с таким временем: ненужные не копируются
    pub fn push(&mut self, data: &[u8], pts: f64, dur: f64, want: &dyn Fn(f64) -> bool, out: &mut Vec<Out>) -> bool {
        if let Codec::Pcm(n, float) = self.s.codec { let v = pcm(data, n, float, self.s.ch); let v = self.res.go(&v, self.s.ch, self.s.rate); out.push(Out::Sound(pts, v)); return true; }
        let mut own = vec![];
        let d = if self.s.codec == Codec::H264 && self.nal > 0 {
            if self.first { own.extend(&self.pre); } let mut i = 0; while let Some(l) = data.get(i..i + self.nal) { let n = l.iter().fold(0usize, |a, b| a << 8 | *b as usize); i += self.nal; let Some(b) = data.get(i..i.saturating_add(n)) else { break }; own.extend([0, 0, 0, 1]); own.extend(b); i += n; } &own[..]
        } else { data };
        if d.is_empty() { return true; } self.first = false;
        unsafe {
            let Ok(s) = pack(d, pts, dur) else { return false };
            for _ in 0..2 { match self.t.as_ref().unwrap().ProcessInput(0, &s, 0) { Ok(()) => { self.pull(want, out); self.fails = 0; return true; } Err(e) if e.code() == MF_E_NOTACCEPTING => self.pull(want, out), Err(_) => break } }
        }
        // Одиночный испорченный кадр не повод останавливаться
        self.fails += 1; self.fails < 60
    }
    unsafe fn pull(&mut self, want: &dyn Fn(f64) -> bool, out: &mut Vec<Out>) {
        for _ in 0..200 {
            let t = self.t.as_ref().unwrap(); let sample = match self.buf.take() { Some(s) => s, None => { let Ok(s) = blank(self.room) else { return }; s } }; if let Ok(b) = sample.GetBufferByIndex(0) { let _ = b.SetCurrentLength(0); }
            let mut o = [MFT_OUTPUT_DATA_BUFFER { dwStreamID: 0, pSample: std::mem::ManuallyDrop::new(Some(sample)), dwStatus: 0, pEvents: std::mem::ManuallyDrop::new(None) }]; let mut st = 0;
            let r = t.ProcessOutput(0, &mut o, &mut st); let [mut o] = o; let sample = std::mem::ManuallyDrop::take(&mut o.pSample); drop(std::mem::ManuallyDrop::take(&mut o.pEvents));
            match r {
                Ok(()) => { let Some(s) = sample else { return }; let at = s.GetSampleTime().unwrap_or(0) as f64 / TICK; if self.s.video() { if want(at) { if let Some(p) = self.picture(&s) { out.push(Out::Pic(at, p)); } } } else if let Some(v) = self.sound(&s) { out.push(Out::Sound(at, v)); } self.buf = Some(s); }
                Err(e) if e.code() == MF_E_TRANSFORM_STREAM_CHANGE => if self.output().is_err() { return; }, Err(_) => { self.buf = sample; return; }
            }
        }
    }
    unsafe fn picture(&self, s: &IMFSample) -> Option<Pic> {
        let b = s.ConvertToContiguousBuffer().ok()?; let (mut p, mut n) = (std::ptr::null_mut(), 0); b.Lock(&mut p, None, Some(&mut n)).ok()?; let d = std::slice::from_raw_parts(p, n as usize);
        let (x, y, w, h) = self.crop; let (w, h) = (w & !1, h & !1); let (x, y, z) = ((x & !1) as usize, (y & !1) as usize, self.stride as usize); let (wu, hu) = (w as usize, h as usize); let base = z * self.h as usize;
        let ok = w > 0 && h > 0 && d.len() >= base + (y / 2 + hu / 2 - 1) * z + x + wu;
        let r = ok.then(|| { let mut o = Vec::with_capacity(wu * hu * 3 / 2); for r in 0..hu { let i = (y + r) * z + x; o.extend_from_slice(&d[i..i + wu]); } for r in 0..hu / 2 { let i = base + (y / 2 + r) * z + x; o.extend_from_slice(&d[i..i + wu]); } Pic { w, h, data: o, hd: self.hd, full: self.full } }); let _ = b.Unlock(); r
    }
    unsafe fn sound(&mut self, s: &IMFSample) -> Option<Vec<[f32; 2]>> {
        let b = s.ConvertToContiguousBuffer().ok()?; let (mut p, mut n) = (std::ptr::null_mut(), 0); b.Lock(&mut p, None, Some(&mut n)).ok()?; let v = pcm(std::slice::from_raw_parts(p, n as usize), if self.float { 4 } else { 2 }, self.float, self.ch); let _ = b.Unlock(); (!v.is_empty()).then(|| self.res.go(&v, self.ch, self.rate))
    }
    /// Данных больше не будет: отдать оставшееся
    pub fn drain(&mut self, want: &dyn Fn(f64) -> bool, out: &mut Vec<Out>) { if let Some(t) = &self.t { unsafe { let _ = t.ProcessMessage(MFT_MESSAGE_COMMAND_DRAIN, 0); self.pull(want, out); } self.flush(); } }
    /// Перемотка: забыть всё начатое
    pub fn flush(&mut self) { if let Some(t) = &self.t { unsafe { let _ = t.ProcessMessage(MFT_MESSAGE_COMMAND_FLUSH, 0); } } self.first = true; self.res = Resample::default(); }
}
unsafe fn blank(n: u32) -> Result<IMFSample> { let s = MFCreateSample()?; s.AddBuffer(&MFCreateAlignedMemoryBuffer(n, 15)?)?; Ok(s) }
unsafe fn pack(d: &[u8], pts: f64, dur: f64) -> Result<IMFSample> { let b = MFCreateMemoryBuffer(d.len() as u32)?; let mut p = std::ptr::null_mut(); b.Lock(&mut p, None, None)?; std::ptr::copy_nonoverlapping(d.as_ptr(), p, d.len()); b.Unlock()?; b.SetCurrentLength(d.len() as u32)?; let s = MFCreateSample()?; s.AddBuffer(&b)?; s.SetSampleTime((pts * TICK) as i64)?; s.SetSampleDuration((dur * TICK) as i64)?; Ok(s) }

/// Отсчёты в числа с плавающей точкой, каналы подряд
fn pcm(d: &[u8], n: u8, float: bool, ch: u32) -> Vec<f32> {
    let mut v: Vec<f32> = match (n, float) { (4, true) => d.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).map(|x| if x.is_finite() { x } else { 0.0 }).collect(), (1, _) => d.iter().map(|b| (*b as f32 - 128.0) / 128.0).collect(), (2, _) => d.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect(), (3, _) => d.chunks_exact(3).map(|b| (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8388608.0).collect(), (4, _) => d.chunks_exact(4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2147483648.0).collect(), _ => vec![] };
    v.truncate(v.len() / ch.max(1) as usize * ch.max(1) as usize); v
}
/// Любое число каналов и любая частота → 48 кГц стерео. Между порциями помнит последние отсчёты, чтобы не щёлкало
#[derive(Default)]
struct Resample { tail: Vec<[f32; 2]>, at: f64 }
impl Resample {
    fn go(&mut self, v: &[f32], ch: u32, rate: u32) -> Vec<[f32; 2]> {
        let two = |c: &[f32]| match c.len() { 1 => [c[0], c[0]], 2 => [c[0], c[1]], n => { let mid = c[2] * 0.7; let (mut l, mut r) = (c[0] + mid, c[1] + mid); if n >= 6 { l += c[n - 2] * 0.7; r += c[n - 1] * 0.7; } else if n >= 4 { l += c[n - 2] * 0.5; r += c[n - 1] * 0.5; } [l * 0.6, r * 0.6] } };
        let s = v.chunks_exact(ch as usize).map(two); if rate == RATE { return s.collect(); }
        let mut a = std::mem::take(&mut self.tail); a.extend(s); let k = rate as f64 / RATE as f64; let mut o = Vec::with_capacity((a.len() as f64 / k) as usize + 2); let mut p = self.at;
        // Кубическая интерполяция по четырём соседям
        while (p as usize) + 3 < a.len() { let i = p as usize; let f = (p - i as f64) as f32; let q = |c: usize| { let (w, x, y, z) = (a[i][c], a[i + 1][c], a[i + 2][c], a[i + 3][c]); x + 0.5 * f * (y - w + f * (2.0 * w - 5.0 * x + 4.0 * y - z + f * (3.0 * (x - y) + z - w))) }; o.push([q(0), q(1)]); p += k; }
        let cut = (p as usize).min(a.len()); self.at = p - cut as f64; self.tail = a.split_off(cut); o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn resamples_smoothly() {
        let f = |n: usize| (n as f32 * 0.05).sin(); let all: Vec<f32> = (0..4410).flat_map(|n| [f(n), -f(n)]).collect(); let mut r = Resample::default(); let mut o = vec![]; for c in all.chunks(200) { o.extend(r.go(c, 2, 44100)); }
        assert!((o.len() as i32 - 4800).abs() < 6, "{}", o.len()); for (i, x) in o.iter().enumerate() { let w = ((1.0 + i as f64 * 44100.0 / 48000.0) * 0.05).sin() as f32; assert!((x[0] - w).abs() < 0.001 && (x[1] + w).abs() < 0.001, "{i}"); }
        assert_eq!(Resample::default().go(&pcm(&[0, 128, 0, 64], 2, false, 1), 1, 48000), [[-1.0, -1.0], [0.5, 0.5]]);
    }
}
