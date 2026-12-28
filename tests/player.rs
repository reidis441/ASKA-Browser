//! Проигрыватель целиком: файл с «сервера» с обрывами связи, перемотка, конец, повтор, куски от скрипта (MSE).
use aska::player::*;
use std::sync::{atomic::{AtomicU32, Ordering::Relaxed}, Arc, Mutex};
use std::time::{Duration, Instant};

fn file(n: &str) -> Vec<u8> { std::fs::read(format!("{}/tests/media/{n}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
#[derive(Default)]
struct Log { ev: Vec<&'static str>, film: Vec<(Instant, u8, f64)>, pcm: Vec<u8>, bufs: Vec<(u32, bool)>, hush: u32 }
struct T { m: Media, l: Arc<Mutex<Log>> }
impl T {
    fn new() -> T { let l: Arc<Mutex<Log>> = Default::default(); let k = l.clone(); let m = Media::new(move |_, t| { let mut l = k.lock().unwrap(); match t { Tell::Ev(e) => l.ev.push(e), Tell::Film(p) => l.film.push((Instant::now(), p.data[90 * p.w as usize + 15], 0.0)), Tell::Sound(b) => l.pcm.extend(b), Tell::Buf(n, b) => l.bufs.push((n, b)), Tell::Hush => l.hush += 1 } }); m.core.seen.store(true, Relaxed); T { m, l } }
    fn wait(&self, what: &str, secs: f32, f: impl Fn(&Log, &State) -> bool) { let t = Instant::now(); loop { { let s = self.m.state(|s| s.clone()); let l = self.l.lock().unwrap(); if f(&l, &s) { return; } if t.elapsed().as_secs_f32() > secs { panic!("не дождались: {what}; события {:?}, кадров {}, {:?} {:?} готов {} ошибка {}", l.ev, l.film.len(), s.now(), s.ranges, s.ready, s.err); } } std::thread::sleep(Duration::from_millis(5)); } }
    fn frame(&self) -> i32 { self.l.lock().unwrap().film.last().map(|f| (((f.1 as f32 - 16.0) * 255.0 / 219.0) - 16.0).round() as i32).unwrap_or(-1) }
}
/// Сервер с Range; каждый k-й запрос обрывается
fn server(d: Vec<u8>, k: u32, whole: bool) -> Fetch { let n = AtomicU32::new(0); Arc::new(move |from, len| { std::thread::sleep(Duration::from_millis(5)); if k > 0 && n.fetch_add(1, Relaxed) % k == k - 1 { return None; } if whole { return Some(Piece { from: 0, total: None, data: d.clone(), whole: true, away: false }); } let a = (from as usize).min(d.len()); let b = (a + len as usize).min(d.len()); Some(Piece { from, total: Some(d.len() as u64), data: d[a..b].to_vec(), whole: false, away: false }) }) }

fn full(n: &str, video: bool, audio: bool, whole: bool) {
    let t = T::new(); t.m.send(Do::Open(server(file(n), if whole { 0 } else { 3 }, whole))); t.wait("canplaythrough", 8.0, |l, _| l.ev.contains(&"canplaythrough"));
    { let l = t.l.lock().unwrap(); let at = |e: &str| l.ev.iter().position(|x| *x == e).unwrap_or(999); assert!(at("loadstart") < at("loadedmetadata") && at("loadedmetadata") < at("loadeddata") && at("loadeddata") < at("canplay"), "{n}: {:?}", l.ev); if video { assert_eq!(l.film.len(), 1, "{n}: на паузе один кадр"); } }
    if video { assert!(t.frame().abs() <= 4, "{n}: первый кадр {}", t.frame()); } let want = if n == "f.wav" { 1.0 } else { 6.0 }; let d = t.m.state(|s| s.dur); assert!((d - want).abs() < 1.2, "{n}: длина {d}");
    let t0 = Instant::now(); t.m.send(Do::Play); t.wait("ended", 12.0, |l, _| l.ev.contains(&"ended")); let took = t0.elapsed().as_secs_f64(); assert!((took - want).abs() < 0.8, "{n}: длилось {took}");
    let l = t.l.lock().unwrap(); if video { assert!(l.film.len() > 160, "{n}: кадров {}", l.film.len()); let gap = l.film[2..].windows(2).map(|w| w[1].0 - w[0].0).max().unwrap(); assert!(gap.as_millis() < 150, "{n}: рывок {gap:?}"); }
    if audio { let s = l.pcm.len() as f64 / 192_000.0; assert!((s - want).abs() < 0.25, "{n}: звука {s} с"); } assert!(!l.ev.contains(&"waiting") && !l.ev.contains(&"error"), "{n}: {:?}", l.ev);
}
#[test] fn mp4() { full("a.mp4", true, true, false); }
#[test] fn mp4_tail() { full("b.mp4", true, true, false); }
#[test] fn webm() { full("c.webm", true, true, false); }
#[test] fn vp8_no_ranges() { full("d.webm", true, false, true); }
#[test] fn fragments() { full("v.mp4", true, false, false); }
#[test] fn mp3() { full("e.mp3", false, true, false); }
#[test] fn wave() { full("f.wav", false, true, true); }
#[test]
fn seeking() {
    for n in ["a.mp4", "c.webm"] { let t = T::new(); t.m.send(Do::Open(server(file(n), 0, false))); t.wait("canplay", 8.0, |l, _| l.ev.contains(&"canplay"));
        for at in [4.0, 1.0, 5.5, 0.0, 3.21] { t.l.lock().unwrap().ev.clear(); t.m.send(Do::Seek(at)); t.wait("seeked", 5.0, |l, _| l.ev.contains(&"seeked")); let f = t.frame(); let want = (at * 30.0) as i32; assert!((f - want).abs() <= 5, "{n}: перемотка на {at}: кадр {f}, а надо {want}"); assert!((t.m.state(|s| s.now()) - at).abs() < 0.01); }
        // С места перемотки — до паузы; часы стоят
        t.m.send(Do::Play); t.wait("playing", 3.0, |l, _| l.ev.contains(&"playing")); std::thread::sleep(Duration::from_millis(700)); t.m.send(Do::Pause); std::thread::sleep(Duration::from_millis(100)); let a = t.m.state(|s| s.now()); assert!((3.6..4.3).contains(&a), "{a}"); std::thread::sleep(Duration::from_millis(200)); assert_eq!(a, t.m.state(|s| s.now()));
        let f = t.frame(); assert!((f as f64 - a * 30.0).abs() < 7.0, "{n}: кадр {f} в {a}");
        // Перемотка на ходу, повтор по кругу
        t.m.state(|s| s.cycle = true); t.m.send(Do::Seek(5.6)); t.m.send(Do::Play); std::thread::sleep(Duration::from_millis(1500)); let a = t.m.state(|s| s.now()); assert!((0.2..1.6).contains(&a), "{n}: по кругу {a}"); }
}
#[test]
fn speed() { let t = T::new(); t.m.state(|s| s.rate = 2.0); t.m.send(Do::Open(server(file("a.mp4"), 0, false))); t.m.send(Do::Play); t.wait("playing", 5.0, |l, _| l.ev.contains(&"playing")); let t0 = Instant::now(); t.wait("ended", 6.0, |l, _| l.ev.contains(&"ended")); let s = t0.elapsed().as_secs_f32(); assert!((2.7..3.6).contains(&s), "{s}"); let z = t.l.lock().unwrap().pcm.len() as f32 / 192_000.0; assert!((z - 3.0).abs() < 0.3, "{z}"); }
#[test]
fn sources() {
    let t = T::new(); let (v, a) = (file("v.mp4"), file("s.mp4")); t.m.send(Do::Mse); t.m.send(Do::Dur(6.0)); t.m.send(Do::Add(1)); t.m.send(Do::Add(2)); let all = (0.0, f64::INFINITY); let half = v.len() / 2;
    t.m.send(Do::Append(1, v[..half].into(), 0.0, all, false)); t.m.send(Do::Append(2, a.clone(), 0.0, all, false)); t.wait("два куска", 5.0, |l, _| l.bufs.len() == 2 && l.bufs.iter().all(|b| !b.1)); t.wait("метаданные", 3.0, |l, s| l.ev.contains(&"loadedmetadata") && s.w == 320);
    t.m.send(Do::Play); t.wait("ждёт данных", 8.0, |l, _| l.ev.contains(&"waiting")); let at = t.m.state(|s| s.now()); assert!((1.5..4.5).contains(&at), "{at}"); t.l.lock().unwrap().ev.clear();
    t.m.send(Do::Append(1, v[half..].into(), 0.0, all, false)); t.wait("продолжает", 3.0, |l, _| l.ev.contains(&"playing")); t.m.send(Do::End(true)); t.wait("ended", 8.0, |l, _| l.ev.contains(&"ended"));
    let s = t.m.state(|s| s.clone()); let r = &s.bufs[&1].ranges; assert!(r.len() == 1 && r[0].0 < 0.1 && (r[0].1 - 6.0).abs() < 0.1, "{r:?}");
    // Удаление, повторная вставка со сдвигом, мусор
    t.m.send(Do::Remove(1, 0.0, 100.0)); t.wait("удалено", 3.0, |_, s| s.bufs[&1].ranges.is_empty()); t.m.send(Do::Append(1, v.clone(), 10.0, all, false)); t.wait("сдвиг", 3.0, |_, s| s.bufs[&1].ranges.first().is_some_and(|r| (r.0 - 10.0).abs() < 0.1));
    t.l.lock().unwrap().bufs.clear(); t.m.send(Do::Add(3)); t.m.send(Do::Append(3, b"<html>not a video, really not a video</html>".to_vec(), 0.0, all, false)); t.wait("ошибка", 3.0, |l, _| l.bufs == [(3, true)]);
}
#[test]
fn bad_file() { let t = T::new(); t.m.send(Do::Open(server(b"<!doctype html><p>404 not found and more text here</p>".to_vec(), 0, true))); t.wait("error", 5.0, |l, s| l.ev.contains(&"error") && s.err == 4); let t = T::new(); t.m.send(Do::Open(Arc::new(|_, _| None))); t.wait("нет сети", 9.0, |l, s| l.ev.contains(&"error") && s.err == 4); }
