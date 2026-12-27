//! Звук всех вкладок: один поток смешивает их и отдаёт Windows. Через три секунды тишины он закрывается.
//! Закрытые процессы сюда только присылают готовые отсчёты (48 кГц, стерео, 16 бит).
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::{Foundation::*, Media::Audio::*, System::{Com::*, Threading::*}};

#[derive(Default)]
struct Mix { m: HashMap<u64, VecDeque<i16>>, on: bool }
static MIX: Mutex<Option<Mix>> = Mutex::new(None);
const RATE: usize = 48_000;
/// Источник звука: владелец (процесс вкладки) и номер проигрывателя
pub fn key(owner: u64, id: u32) -> u64 { owner << 32 | id as u64 }

/// Сколько байт звука пришло всего
pub static HEARD: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
pub fn push(k: u64, b: &[u8]) {
    HEARD.fetch_add(b.len() as u64, std::sync::atomic::Ordering::Relaxed);
    let mut g = MIX.lock().unwrap(); let x = g.get_or_insert_default(); let own = k >> 32; if !x.m.contains_key(&k) && x.m.keys().filter(|q| **q >> 32 == own).count() >= 8 { return; }
    let q = x.m.entry(k).or_default(); if q.len() > RATE * 4 { return; } q.extend(b.chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])));
    if !std::mem::replace(&mut x.on, true) { let ok = std::thread::Builder::new().name("sound".into()).stack_size(256 << 10).spawn(|| { while !run() { std::thread::sleep(Duration::from_millis(200)); } }).is_ok(); if !ok { x.on = false; } }
}
/// Пауза или перемотка: накопленное больше не нужно
pub fn hush(k: u64) { if let Some(x) = MIX.lock().unwrap().as_mut() { x.m.remove(&k); } }
/// Вкладка закрыта
pub fn quiet(owner: u64) { if let Some(x) = MIX.lock().unwrap().as_mut() { x.m.retain(|k, _| k >> 32 != owner); } }

/// Складывает n пар отсчётов; false — все источники молчат
fn mix(o: &mut [f32]) -> bool {
    o.fill(0.0); let mut g = MIX.lock().unwrap(); let Some(x) = g.as_mut() else { return false }; let mut any = false;
    for q in x.m.values_mut() { let n = q.len().min(o.len()) & !1; any |= n > 0; for (s, v) in o.iter_mut().zip(q.drain(..n)) { *s += v as f32 / 32768.0; } } x.m.retain(|_, q| !q.is_empty());
    // Сумма громких источников не должна хрипеть
    for s in o.iter_mut() { if s.abs() > 0.9 { *s = s.signum() * (0.9 + 0.1 * ((s.abs() - 0.9) * 10.0).tanh()); } } any
}
/// true — работа закончена, false — устройство сменилось или пропало, надо открыть снова
fn run() -> bool { let r = unsafe { play() }; if r.is_err() { let mut g = MIX.lock().unwrap(); if let Some(x) = g.as_mut() { // Без устройства звук просто пропадает, а не копится
            for q in x.m.values_mut() { let n = (RATE * 2 / 5).min(q.len()) & !1; q.drain(..n); } x.m.retain(|_, q| !q.is_empty()); if x.m.is_empty() { x.on = false; return true; } } return false; } true }
unsafe fn play() -> windows::core::Result<()> {
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED); let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?; let id = |d: &IMMDevice| d.GetId().map(|p| { let s = p.to_string().unwrap_or_default(); CoTaskMemFree(Some(p.0 as _)); s }).unwrap_or_default();
    let d = e.GetDefaultAudioEndpoint(eRender, eMultimedia)?; let name = id(&d); let c: IAudioClient = d.Activate(CLSCTX_ALL, None)?;
    let f = WAVEFORMATEX { wFormatTag: 3, nChannels: 2, nSamplesPerSec: RATE as u32, nAvgBytesPerSec: RATE as u32 * 8, nBlockAlign: 8, wBitsPerSample: 32, cbSize: 0 };
    c.Initialize(AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_EVENTCALLBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, 400_000, 0, &f, None)?;
    struct Ev(HANDLE); impl Drop for Ev { fn drop(&mut self) { unsafe { let _ = CloseHandle(self.0); } } } let ev = Ev(CreateEventW(None, false, false, None)?); c.SetEventHandle(ev.0)?;
    let size = c.GetBufferSize()?; let r: IAudioRenderClient = c.GetService()?; let mut idle = Instant::now(); let mut look = Instant::now(); let mut started = false; // Проверки не шумят
    let mute = std::env::var_os("ASKA_TEST").is_some();
    loop {
        let n = size - c.GetCurrentPadding()?; if n > 0 { let p = r.GetBuffer(n)?; let any = mix(std::slice::from_raw_parts_mut(p as *mut f32, n as usize * 2)); r.ReleaseBuffer(n, if mute { AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 } else { 0 })?; if any { idle = Instant::now(); } }
        if !started { c.Start()?; started = true; }
        if idle.elapsed() > Duration::from_secs(3) { let mut g = MIX.lock().unwrap(); if let Some(x) = g.as_mut() { if x.m.is_empty() { x.on = false; let _ = c.Stop(); return Ok(()); } } }
        // Подключили наушники — звук переходит на них
        if look.elapsed() > Duration::from_secs(1) { look = Instant::now(); if e.GetDefaultAudioEndpoint(eRender, eMultimedia).map(|d| id(&d)).is_ok_and(|n| n != name) { let _ = c.Stop(); return Err(windows::core::Error::from_hresult(AUDCLNT_E_DEVICE_INVALIDATED)); } }
        WaitForSingleObject(ev.0, 200);
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn mixes_and_limits() {
        let b: Vec<u8> = [20_000i16, -20_000].iter().flat_map(|x| x.to_le_bytes()).collect(); { let mut g = super::MIX.lock().unwrap(); g.get_or_insert_default().on = true; }
        for id in 0..12 { super::push(super::key(7, id), &b); } super::push(super::key(8, 1), &b); assert_eq!(super::MIX.lock().unwrap().as_ref().unwrap().m.len(), 9); super::quiet(8);
        let mut o = [0f32; 4]; assert!(super::mix(&mut o)); assert!(o[0] > 0.95 && o[0] <= 1.0 && o[1] < -0.95 && o[2] == 0.0); assert!(!super::mix(&mut o));
    }
}
