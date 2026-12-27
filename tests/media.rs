//! Видео и звук: ролик tests/media, где яркость левой полосы равна номеру кадра, а слева и справа звучат 440 и 880 Гц.
use aska::{demux::*, mf::*};

fn file(n: &str) -> Vec<u8> { std::fs::read(format!("{}/tests/media/{n}", env!("CARGO_MANIFEST_DIR"))).unwrap() }
/// Разбор потоком кусками по step байт
fn feed(d: &[u8], step: usize) -> (Stream, Vec<Pkt>) { let mut s = Stream::new(); let mut o = vec![]; for c in d.chunks(step) { s.feed(c, Some(d.len() as u64), &mut o); } assert!(!s.bad); (s, o) }
/// Обычный MP4: таблица кадров из moov
fn whole(d: &[u8]) -> (Mp4, Vec<Pkt>) {
    let mut i = 0; let (m, t) = loop { let (t, h, n) = head(&d[i..]).unwrap(); if &t == b"moov" { break Mp4::moov(&d[i + h..i + n as usize]).unwrap(); } i += n as usize; };
    let mut o = vec![]; for t in t { for s in t.smp { o.push(Pkt { track: t.id, dts: s.dts, pts: s.pts, dur: s.dur, key: s.key, set: t.set.clone(), data: d[s.off as usize..][..s.len as usize].into() }); } } (m, o)
}
/// Декодирует и сверяет: все 180 кадров по порядку, верный тон и длина звука
fn check(name: &str, l: &[Pkt], video: bool, audio: bool) {
    com(); let mut seen = [false; 2];
    let mut ids: Vec<u32> = l.iter().map(|p| p.track).collect(); ids.sort(); ids.dedup();
    for id in ids {
        let l: Vec<&Pkt> = l.iter().filter(|p| p.track == id).collect(); let s = &l[0].set; let mut d = Decoder::new(s).unwrap(); let mut o = vec![]; assert!(l[0].key); for p in &l { assert!(d.push(&p.data, p.pts, p.dur, &|_| true, &mut o), "{name}"); } d.drain(&|_| true, &mut o);
        if s.video() {
            seen[0] = true; let v: Vec<(f64, u32, u32, u8)> = o.iter().filter_map(|x| if let Out::Pic(t, p) = x { assert_eq!(p.data.len(), 320 * 180 * 3 / 2); Some((*t, p.w, p.h, p.data[90 * 320 + 15])) } else { None }).collect(); assert_eq!(v.len(), 180, "{name}");
            for (i, (t, w, h, y)) in v.iter().enumerate() { let want = 16.0 + (16 + i) as f32 * 219.0 / 255.0; assert!((w, h) == (&320, &180) && (t - i as f64 / 30.0).abs() < 0.002 && (*y as f32 - want).abs() < 6.0, "{name}: кадр {i} в {t}, яркость {y}, а надо {want}"); }
            if let Out::Pic(_, p) = &o[0] { let c = 320 * 180 + 45 * 320 + 200; assert!(p.data[c + 1] > 170 && p.data[c] < 128, "{name}: первый кадр красный"); }
        } else {
            seen[1] = true; let v: Vec<[f32; 2]> = o.iter().filter_map(|x| if let Out::Sound(_, v) = x { Some(v.clone()) } else { None }).flatten().collect(); let sec = v.len() as f32 / RATE as f32; let want = if name == "f.wav" { 1.0 } else { 6.0 }; assert!((sec - want).abs() < 0.15, "{name}: {sec} с");
            let hz = |c: usize| { let m = &v[v.len() / 4..v.len() * 3 / 4]; m.windows(2).filter(|w| w[0][c] < 0.0 && w[1][c] >= 0.0).count() as f32 / (m.len() as f32 / RATE as f32) }; let peak = v.iter().fold(0f32, |a, x| a.max(x[0].abs())); assert!((0.15..0.5).contains(&peak), "{name}: громкость {peak}");
            if name != "f.wav" { assert!((hz(0) - 440.0).abs() < 4.0 && (hz(1) - 880.0).abs() < 6.0, "{name}: {} и {} Гц", hz(0), hz(1)); }
        }
    }
    assert_eq!(seen, [video, audio], "{name}");
}
#[test]
fn plain_mp4() { for n in ["a.mp4", "b.mp4"] { let d = file(n); let (m, l) = whole(&d); assert!((m.dur.unwrap() - 6.0).abs() < 0.1); check(n, &l, true, true); } }
#[test]
fn pieces() {
    for (n, v, a) in [("v.mp4", true, false), ("s.mp4", false, true), ("c.webm", true, true), ("d.webm", true, false), ("e.mp3", false, true), ("g.aac", false, true)] {
        let d = file(n); let (s, l) = feed(&d, d.len()); check(n, &l, v, a); assert!(s.fresh && s.tracks.len() == v as usize + a as usize);
        for step in [777, 40_000] { let (_, k) = feed(&d, step); assert_eq!(k.len(), l.len(), "{n} по {step}"); assert!(k.iter().zip(&l).all(|(a, b)| a.data == b.data && a.pts == b.pts && a.key == b.key && a.track == b.track), "{n}"); }
        if !n.ends_with("mp4") { assert!((s.dur.unwrap() - 6.0).abs() < 1.2, "{n} {:?}", s.dur); }
    }
}
#[test]
fn plain_wav() { let d = file("f.wav"); let t = wav(&d[..200], Some(d.len() as u64)).unwrap(); let l: Vec<Pkt> = t.smp.iter().map(|s| Pkt { track: 1, dts: s.dts, pts: s.pts, dur: s.dur, key: true, set: t.set.clone(), data: d[s.off as usize..][..s.len as usize].into() }).collect(); check("f.wav", &l, false, true); }
/// Испорченные файлы не роняют и не вешают разбор
#[test]
fn broken_files_do_no_harm() {
    let mut r = 1u32; let mut rnd = move || { r ^= r << 13; r ^= r >> 17; r ^= r << 5; r as usize }; let t = std::time::Instant::now();
    for n in ["a.mp4", "v.mp4", "s.mp4", "c.webm", "e.mp3", "g.aac", "f.wav"] { let good = file(n); for _ in 0..150 {
        let mut d = good[..good.len().min(30_000)].to_vec(); for _ in 0..1 + rnd() % 12 { let z = if rnd() % 2 == 0 { 2000 } else { d.len() }; let i = rnd() % z.min(d.len()); d[i] = [0, 255, 127, 128, rnd() as u8][rnd() % 5]; } let z = 1 + rnd() % 9000;
        let mut s = Stream::new(); let mut o = vec![]; for c in d.chunks(z) { s.feed(c, Some(d.len() as u64), &mut o); } let mut i = 0; while let Some((_, h, k)) = d.get(i..).and_then(head) { if let Some(b) = d.get(i + h..i.saturating_add(k as usize)) { let _ = Mp4::moov(b); } if k == 0 { break; } i = i.saturating_add(k as usize); } let _ = wav(&d, Some(d.len() as u64));
    } }
    assert!(t.elapsed().as_secs() < 60);
}
