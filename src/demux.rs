//! Разбор видео- и звуковых файлов: MP4 (целиком и по частям), WebM, MP3, AAC, WAV. Данные чужие, поэтому работает только в закрытом процессе.
use crate::mf::{Codec, Setup};
use std::collections::HashMap;
use std::sync::Arc;

/// Сжатый кадр или порция звука. Время в секундах
#[derive(Clone, Debug)]
pub struct Pkt { pub track: u32, pub dts: f64, pub pts: f64, pub dur: f64, pub key: bool, pub set: Arc<Setup>, pub data: Arc<[u8]> }
/// То же, но данные ещё в файле
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Smp { pub off: u64, pub len: u32, pub dts: f64, pub pts: f64, pub dur: f64, pub key: bool }
#[derive(Clone, Debug)]
pub struct Track { pub id: u32, pub set: Arc<Setup>, pub smp: Vec<Smp> }
/// Не больше стольких кадров: файл может солгать о своих размерах
const MANY: usize = 4_000_000;
const BIG: usize = 64 << 20;

// ---------- Чтение чисел ----------
fn be(b: &[u8], i: usize, n: usize) -> Option<u64> { Some(b.get(i..i.checked_add(n)?)?.iter().fold(0, |a, x| a << 8 | *x as u64)) }
fn le(b: &[u8], i: usize, n: usize) -> Option<u64> { Some(b.get(i..i.checked_add(n)?)?.iter().rev().fold(0, |a, x| a << 8 | *x as u64)) }

// ---------- MP4 ----------
/// Заголовок блока: имя, длина заголовка, полная длина (0 — до конца файла). None — не хватает байт
pub fn head(b: &[u8]) -> Option<([u8; 4], usize, u64)> { let n = be(b, 0, 4)?; let t = b.get(4..8)?.try_into().ok()?; if n == 1 { Some((t, 16, be(b, 8, 8)?.max(16))) } else { Some((t, 8, if n == 0 { 0 } else { n.max(8) })) } }
fn boxes(b: &[u8]) -> impl Iterator<Item = ([u8; 4], &[u8])> { let mut i = 0; std::iter::from_fn(move || { let (t, h, n) = head(b.get(i..)?)?; let n = if n == 0 { b.len() - i } else { n as usize }; let s = b.get(i + h..i.checked_add(n)?)?; i += n; Some((t, s)) }) }
fn find<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> { let mut b = b; for p in path { b = boxes(b).find(|x| x.0 == **p)?.1; } Some(b) }

/// Дорожка из moov: масштаб времени, сдвиг начала и значения по умолчанию для частей
#[derive(Clone, Debug)]
struct Trk { id: u32, scale: f64, shift: f64, set: Arc<Setup>, def: [u32; 3] }
#[derive(Clone, Debug, Default)]
pub struct Mp4 { trks: Vec<Trk>, pub dur: Option<f64>, /// зашифрованный файл
    pub locked: bool }

fn asc(x: &[u8]) -> Option<(u32, u32)> {
    // AudioSpecificConfig: вид, частота, каналы; для SBR настоящая частота вдвое выше, её скажет сам декодер
    let bit = |i: usize| x.get(i / 8).map(|b| (b >> (7 - i % 8) & 1) as u32); let get = |i: usize, n: usize| (i..i + n).try_fold(0u32, |a, k| Some(a << 1 | bit(k)?)); let mut i = 5; if get(0, 5)? == 31 { i = 11; }
    let f = get(i, 4)?; i += 4; let rate = if f == 15 { i += 24; get(i - 24, 24)? } else { *RATES.get(f as usize)? }; let c = get(i, 4)?; Some((rate, match c { 0 => 2, 7 => 8, c => c }))
}
const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
fn esds(b: &[u8]) -> Option<(u8, Vec<u8>)> {
    let mut i = 4; let (mut kind, mut extra) = (0, vec![]);
    while i < b.len() { let t = b[i]; i += 1; let mut n = 0usize; for _ in 0..4 { let c = *b.get(i)?; i += 1; n = n << 7 | (c & 127) as usize; if c & 128 == 0 { break; } } match t { 3 => { let f = *b.get(i + 2)?; i += 3; if f & 128 != 0 { i += 2; } if f & 64 != 0 { i += 1 + *b.get(i)? as usize; } if f & 32 != 0 { i += 2; } } 4 => { kind = *b.get(i)?; i += 13; } 5 => { extra = b.get(i..i + n)?.to_vec(); break; } _ => i += n } }
    Some((kind, extra))
}
fn entry(t: &[u8; 4], b: &[u8]) -> Option<Setup> {
    let sub = |from: usize, k: &[u8; 4]| boxes(b.get(from..).unwrap_or(&[])).find(|x| x.0 == *k).map(|x| x.1);
    Some(match t {
        b"avc1" | b"avc3" | b"vp08" | b"vp09" => { let (w, h) = (be(b, 24, 2)? as u32, be(b, 26, 2)? as u32); let (codec, extra) = match t { b"vp08" => (Codec::Vp8, vec![]), b"vp09" => (Codec::Vp9, vec![]), _ => (Codec::H264, sub(78, b"avcC")?.to_vec()) }; Setup { codec, w, h, rate: 0, ch: 0, extra } }
        b"mp4a" | b".mp3" | b"Opus" | b"sowt" | b"twos" => {
            let (ver, mut ch, bits, mut rate) = (be(b, 8, 2)?, be(b, 16, 2)? as u32, be(b, 18, 2)? as u8, be(b, 24, 2)? as u32); let at = 28 + match ver { 1 => 16, 2 => 36, _ => 0 }; let mut extra = vec![];
            let codec = match t {
                b"Opus" => { let d = sub(at, b"dOps")?; ch = *d.get(1)? as u32; rate = 48000; extra = b"OpusHead\x01".to_vec(); extra.push(d[1]); for (i, n) in [(2, 2), (4, 4), (8, 2)] { extra.extend(d.get(i..i + n)?.iter().rev()); } extra.extend(d.get(10..)?); Codec::Opus }
                b".mp3" => Codec::Mp3, b"sowt" => Codec::Pcm(bits / 8, false), b"twos" => return None,
                _ => { let e = sub(at, b"esds").or_else(|| sub(at, b"wave").and_then(|w| find(w, &[b"esds"])))?; let (k, x) = esds(e)?; if matches!(k, 0x69 | 0x6b) { Codec::Mp3 } else if matches!(k, 0x40 | 0x66..=0x68) { let (r, c) = asc(&x)?; rate = r; ch = c; extra = x; Codec::Aac } else { return None } }
            };
            Setup { codec, w: 0, h: 0, rate, ch, extra }
        }
        _ => return None,
    })
}
impl Mp4 {
    /// Разбирает moov; второе — таблица кадров, если файл не разбит на части
    pub fn moov(b: &[u8]) -> Option<(Mp4, Vec<Track>)> {
        let mv = find(b, &[b"mvhd"])?; let time = |b: &[u8]| -> Option<(f64, f64)> { let (s, d) = if *b.first()? == 1 { (be(b, 20, 4)?, be(b, 24, 8)?) } else { (be(b, 12, 4)?, be(b, 16, 4)?) }; Some((s.max(1) as f64, if d == u32::MAX as u64 || d == u64::MAX { 0.0 } else { d as f64 })) };
        let (ms, md) = time(mv)?; let mut dur = md / ms; let ex = find(b, &[b"mvex"]); if let Some(e) = ex { if let Some(h) = find(e, &[b"mehd"]) { dur = be(h, 4, if h.first() == Some(&1) { 8 } else { 4 })? as f64 / ms; } }
        let mut o = Mp4 { dur: (dur > 0.0).then_some(dur), ..Default::default() }; let mut out = vec![];
        for (_, t) in boxes(b).filter(|x| x.0 == *b"trak") {
            let Some(r) = (|| {
                let th = find(t, &[b"tkhd"])?; let id = be(th, if th.first()? == &1 { 20 } else { 12 }, 4)? as u32; let md = find(t, &[b"mdia"])?; let (scale, _) = time(find(md, &[b"mdhd"])?)?; let st = find(md, &[b"minf", b"stbl"])?;
                let sd = find(st, &[b"stsd"])?; let (k, e) = boxes(sd.get(8..)?).next()?; if &k == b"encv" || &k == b"enca" { o.locked = true; } let set = Arc::new(entry(&k, e)?);
                // Список правок: пустое начало сдвигает дорожку вперёд, media_time — назад
                let mut shift = 0.0; if let Some(e) = find(t, &[b"edts", b"elst"]) { let v = *e.first()? as usize; let z = if v == 1 { 8 } else { 4 }; let mut i = 8; for _ in 0..be(e, 4, 4)?.min(4) { let d = be(e, i, z)?; let m = be(e, i + z, z)?; if m == if v == 1 { u64::MAX } else { u32::MAX as u64 } { shift += d as f64 / ms; } else { shift -= m as f64 / scale; break; } i += z * 2 + 4; } }
                let mut def = [0; 3]; if let Some(x) = ex { for (_, x) in boxes(x).filter(|x| x.0 == *b"trex") { if be(x, 4, 4)? as u32 == id { def = [be(x, 12, 4)? as u32, be(x, 16, 4)? as u32, be(x, 20, 4)? as u32]; } } }
                let trk = Trk { id, scale, shift, set, def }; let smp = table(st, &trk).unwrap_or_default(); Some((trk, smp))
            })() else { continue };
            out.push(Track { id: r.0.id, set: r.0.set.clone(), smp: r.1 }); o.trks.push(r.0);
        }
        Some((o, out))
    }
    /// Кадры одной части; at — место moof в файле
    fn moof(&self, b: &[u8], at: u64, last: &mut HashMap<u32, f64>) -> Option<Vec<(u32, Smp)>> {
        let mut o = vec![];
        for (_, f) in boxes(b).filter(|x| x.0 == *b"traf") {
            let h = find(f, &[b"tfhd"])?; let fl = be(h, 1, 3)?; let id = be(h, 4, 4)? as u32; let Some(t) = self.trks.iter().find(|t| t.id == id) else { continue }; let mut i = 8; let mut base = at; let mut d = t.def;
            if fl & 1 != 0 { base = be(h, i, 8)?; i += 8; } if fl & 2 != 0 { i += 4; } for (k, m) in [8, 16, 32].iter().enumerate() { if fl & m != 0 { d[k] = be(h, i, 4)? as u32; i += 4; } }
            let mut dt = match find(f, &[b"tfdt"]) { Some(x) => be(x, 4, if x[0] == 1 { 8 } else { 4 })? as f64, None => last.get(&id).copied().unwrap_or(0.0) }; let mut pos = base;
            for (_, r) in boxes(f).filter(|x| x.0 == *b"trun") {
                let fl = be(r, 1, 3)?; let n = be(r, 4, 4)? as usize; let mut i = 8; if fl & 1 != 0 { pos = base.checked_add_signed(be(r, i, 4)? as u32 as i32 as i64)?; i += 4; } let first = if fl & 4 != 0 { i += 4; Some(be(r, i - 4, 4)? as u32) } else { None };
                for k in 0..n {
                    if o.len() >= MANY { return None; } let mut take = |m: u64, z: u32| -> Option<u32> { if fl & m != 0 { i += 4; Some(be(r, i - 4, 4)? as u32) } else { Some(z) } };
                    let du = take(0x100, d[0])?; let sz = take(0x200, d[1])?; let mut f = take(0x400, d[2])?; if let (0, Some(x)) = (k, first) { f = x; } let ct = take(0x800, 0)? as i32;
                    let s = 1.0 / t.scale; o.push((id, Smp { off: pos, len: sz, dts: dt * s + t.shift, pts: (dt + ct as f64) * s + t.shift, dur: du as f64 * s, key: f & 0x10000 == 0 || !t.set.video() })); pos += sz as u64; dt += du as f64;
                }
            }
            last.insert(id, dt);
        }
        o.sort_by_key(|x| x.1.off); Some(o)
    }
}
/// Таблица кадров обычного MP4
fn table(st: &[u8], t: &Trk) -> Option<Vec<Smp>> {
    let g = |k: &[u8; 4]| find(st, &[k]); let z = g(b"stsz")?; let (same, n) = (be(z, 4, 4)? as u32, be(z, 8, 4)? as usize); if n > MANY || n == 0 || same == 0 && z.len() < 12 + n * 4 { return None; }
    let (co, w) = match g(b"stco") { Some(c) => (c, 4), None => (g(b"co64")?, 8) }; let nc = be(co, 4, 4)? as usize; let sc = g(b"stsc")?; let ns = be(sc, 4, 4)? as usize; let mut o: Vec<Smp> = Vec::with_capacity(n);
    'a: for k in 0..ns { let first = be(sc, 8 + k * 12, 4)? as usize; let per = be(sc, 12 + k * 12, 4)? as usize; let end = if k + 1 < ns { be(sc, 20 + k * 12, 4)? as usize } else { nc + 1 }; for c in first.max(1)..end { let Some(mut p) = be(co, 8 + (c - 1) * w, w) else { break 'a }; for _ in 0..per { if o.len() >= n { break 'a; } let len = if same > 0 { same } else { be(z, 12 + o.len() * 4, 4)? as u32 }; o.push(Smp { off: p, len, dts: 0.0, pts: 0.0, dur: 0.0, key: true }); p = p.checked_add(len as u64)?; } } }
    let ts = g(b"stts")?; let (mut i, mut dt) = (0, 0u64); for k in 0..be(ts, 4, 4)? as usize { let (c, d) = (be(ts, 8 + k * 8, 4)?, be(ts, 12 + k * 8, 4)?); for _ in 0..c { let Some(s) = o.get_mut(i) else { break }; s.dts = dt as f64 / t.scale + t.shift; s.pts = s.dts; s.dur = d as f64 / t.scale; dt += d; i += 1; } if i >= o.len() { break; } }
    if let Some(c) = g(b"ctts") { let mut i = 0; for k in 0..be(c, 4, 4)? as usize { let (n, d) = (be(c, 8 + k * 8, 4)?, be(c, 12 + k * 8, 4)? as u32 as i32); for _ in 0..n { let Some(s) = o.get_mut(i) else { break }; s.pts += d as f64 / t.scale; i += 1; } if i >= o.len() { break; } } }
    if let Some(s) = g(b"stss") { for x in &mut o { x.key = false; } for k in 0..be(s, 4, 4)? as usize { if let Some(x) = be(s, 8 + k * 4, 4).and_then(|i| o.get_mut((i as usize).wrapping_sub(1))) { x.key = true; } } if let Some(x) = o.first_mut() { x.key = true; } }
    Some(o)
}

// ---------- Поток: данные приходят кусками ----------
#[derive(Clone, Copy, PartialEq, Debug)]
enum Fmt { Mp4, Webm, Mp3, Adts, Unknown }
pub struct Stream { fmt: Fmt, buf: Vec<u8>, /// место начала buf в файле; следующий блок
    base: u64, at: u64, wait: Vec<(u32, Smp)>, last: HashMap<u32, f64>, mp4: Mp4, web: Webm, sound: Option<(f64, Arc<Setup>)>, pub tracks: Vec<(u32, Arc<Setup>)>, pub dur: Option<f64>, /// настройки пришли заново
    pub fresh: bool, pub bad: bool, pub locked: bool }
#[derive(Default)]
struct Webm { scale: f64, time: f64, sets: HashMap<u32, (Arc<Setup>, f64)>, last: HashMap<u32, (f64, f64)>, seg: u64, cues: Vec<(f64, u64)> }

impl Stream {
    pub fn new() -> Stream { Stream { fmt: Fmt::Unknown, buf: vec![], base: 0, at: 0, wait: vec![], last: HashMap::new(), mp4: Mp4::default(), web: Webm { scale: 1e-3, ..Default::default() }, sound: None, tracks: vec![], dur: None, fresh: false, bad: false, locked: false } }
    /// Начать с другого места того же файла (перемотка) или забыть недосказанное (SourceBuffer.abort)
    pub fn jump(&mut self, off: u64, t: f64) { self.buf.clear(); self.base = off; self.at = off; self.wait.clear(); if let Some(s) = &mut self.sound { s.0 = t; } }
    pub fn pos(&self) -> u64 { self.base + self.buf.len() as u64 }
    /// Место в файле, с которого можно начать разбор, чтобы попасть в t
    pub fn place(&self, t: f64, total: Option<u64>) -> Option<(u64, f64)> {
        match self.fmt { Fmt::Webm => { let i = self.web.cues.partition_point(|c| c.0 <= t); let c = self.web.cues.get(i.max(1) - 1)?; Some((c.1, c.0)) } Fmt::Mp3 | Fmt::Adts => { let (n, d) = (total? as f64, self.dur?); let t = t.clamp(0.0, d); Some(((n * t / d) as u64, t)) } _ => None }
    }
    pub fn seekable(&self) -> bool { match self.fmt { Fmt::Webm => !self.web.cues.is_empty(), Fmt::Mp3 | Fmt::Adts => self.dur.is_some(), _ => false } }
    pub fn feed(&mut self, d: &[u8], total: Option<u64>, o: &mut Vec<Pkt>) {
        if self.bad { return; } self.buf.extend_from_slice(d);
        if self.fmt == Fmt::Unknown { if self.buf.len() < 12 { return; } self.fmt = sniff(&self.buf); if self.fmt == Fmt::Unknown { self.bad = true; return; } }
        match self.fmt { Fmt::Mp4 => self.mp4(o), Fmt::Webm => self.webm(o), _ => self.frames(total, o) }
    }
    /// Уже полученные байты с этого места файла
    fn have(&self, at: u64) -> &[u8] { at.checked_sub(self.base).and_then(|i| self.buf.get(i as usize..)).unwrap_or(&[]) }
    fn trim(&mut self, to: u64) { let n = (to.saturating_sub(self.base) as usize).min(self.buf.len()); if n == self.buf.len() { self.buf.clear(); } else if n > 1 << 16 || n > self.buf.len() / 2 { self.buf.drain(..n); } else { return; } self.base += n as u64; }
    fn mp4(&mut self, o: &mut Vec<Pkt>) {
        loop {
            let mut n = 0; for (id, s) in &self.wait { let Some(d) = self.have(s.off).get(..s.len as usize).filter(|_| s.off >= self.base) else { if s.off < self.base { n += 1; continue; } break }; let set = &self.mp4.trks.iter().find(|t| t.id == *id).unwrap().set; o.push(Pkt { track: *id, dts: s.dts, pts: s.pts, dur: s.dur, key: s.key, set: set.clone(), data: d.into() }); n += 1; } self.wait.drain(..n);
            let b = self.have(self.at); let Some((t, h, z)) = head(b) else { break }; let z = if z == 0 { b.len() as u64 } else { z };
            if matches!(&t, b"moov" | b"moof" | b"sidx") {
                if z > BIG as u64 { self.bad = true; return; } if (b.len() as u64) < z { break; } let body = b[h..z as usize].to_vec();
                if &t == b"moov" { let Some((m, _)) = Mp4::moov(&body) else { self.bad = true; return }; self.locked |= m.locked; self.tracks = m.trks.iter().map(|t| (t.id, t.set.clone())).collect(); self.dur = m.dur; self.mp4 = m; self.fresh = true; }
                else if &t == b"moof" { let mut l = std::mem::take(&mut self.last); let w = self.mp4.moof(&body, self.at, &mut l); self.last = l; if let Some(w) = w { self.wait.extend(w); } }
            } else if !t.iter().all(|c| (32..127).contains(c) || *c == 0xa9) { self.bad = true; return; }
            self.at += z;
        }
        // Дальше нужны только недополученные кадры и ещё не разобранные блоки
        let to = self.wait.first().map(|w| w.1.off).unwrap_or(u64::MAX).min(self.at); self.trim(to); if self.buf.len() > BIG * 2 { self.bad = true; }
    }
    fn webm(&mut self, o: &mut Vec<Pkt>) {
        loop {
            let b = self.have(self.at); let Some((id, h, z)) = ebml(b) else { break };
            // В сегмент и кластер входим, не дожидаясь их конца
            match id { 0x18538067 => { self.at += h as u64; self.web.seg = self.at; continue; } 0x1F43B675 => { self.at += h as u64; continue; } _ => {} }
            let Some(z) = z else { self.bad = true; return }; if matches!(id, 0x1A45DFA3 | 0x1549A966 | 0x1654AE6B | 0x1C53BB6B | 0xE7 | 0xA3 | 0xA0) {
                if z > BIG as u64 { self.bad = true; return; } let Some(x) = b.get(h..h + z as usize) else { break }; let x = x.to_vec(); if self.element(id, &x, o).is_none() && id == 0x1654AE6B { self.bad = true; return; }
            }
            self.at += h as u64 + z;
        }
        self.trim(self.at); if self.buf.len() > BIG * 2 { self.bad = true; }
    }
    fn element(&mut self, id: u32, x: &[u8], o: &mut Vec<Pkt>) -> Option<()> {
        let w = &mut self.web; let num = |b: &[u8]| be(b, 0, b.len().min(8)); let float = |b: &[u8]| match b.len() { 4 => Some(f32::from_be_bytes(b.try_into().unwrap()) as f64), 8 => Some(f64::from_be_bytes(b.try_into().unwrap())), _ => None };
        match id {
            0x1549A966 => { let mut d = None; for (i, b) in items(x) { match i { 0x2AD7B1 => w.scale = num(b)?.max(1) as f64 / 1e9, 0x4489 => d = float(b), _ => {} } } self.dur = d.map(|d| d * w.scale).filter(|d| d.is_finite() && *d > 0.0); }
            0x1654AE6B => {
                let mut l = vec![];
                for (_, t) in items(x).filter(|x| x.0 == 0xAE) {
                    let mut s = Setup { codec: Codec::Vp9, w: 0, h: 0, rate: 48000, ch: 1, extra: vec![] }; let (mut n, mut name, mut du) = (0, "", 0.0);
                    for (i, b) in items(t) { match i { 0xD7 => n = num(b)? as u32, 0x86 => name = std::str::from_utf8(b).ok()?.trim_end_matches('\0'), 0x63A2 => s.extra = b.to_vec(), 0x23E383 => du = num(b)? as f64 / 1e9, 0xE0 => for (i, b) in items(b) { match i { 0xB0 => s.w = num(b)? as u32, 0xBA => s.h = num(b)? as u32, _ => {} } }, 0xE1 => for (i, b) in items(b) { match i { 0xB5 => s.rate = float(b)? as u32, 0x9F => s.ch = num(b)? as u32, _ => {} } }, 0x6D80 => self.locked = true, _ => {} } }
                    s.codec = match name { "V_VP8" => { s.extra.clear(); Codec::Vp8 } "V_VP9" => { s.extra.clear(); Codec::Vp9 } "V_MPEG4/ISO/AVC" => Codec::H264, "A_OPUS" => { s.rate = 48000; Codec::Opus } "A_MPEG/L3" => Codec::Mp3, n if n.starts_with("A_AAC") => { let (r, c) = asc(&s.extra)?; s.rate = r; s.ch = c; Codec::Aac } _ => continue };
                    let s = Arc::new(s); l.push((n, s.clone())); w.sets.insert(n, (s, du));
                }
                self.tracks = l; self.fresh = true;
            }
            0x1C53BB6B => { w.cues = items(x).filter(|x| x.0 == 0xBB).filter_map(|(_, c)| { let t = num(items(c).find(|x| x.0 == 0xB3)?.1)?; let p = items(items(c).find(|x| x.0 == 0xB7)?.1).find(|x| x.0 == 0xF1)?.1; Some((t as f64 * w.scale, w.seg + num(p)?)) }).collect(); w.cues.sort_by(|a, b| a.0.total_cmp(&b.0)); }
            0xE7 => w.time = num(x)? as f64 * w.scale,
            0xA3 | 0xA0 => {
                let (b, key, own) = if id == 0xA3 { (x, None, None) } else { (items(x).find(|x| x.0 == 0xA1)?.1, Some(!items(x).any(|x| x.0 == 0xFB)), items(x).find(|x| x.0 == 0x9B).and_then(|x| num(x.1))) };
                let (n, k) = vint(b, true)?; let (s, du) = w.sets.get(&(n as u32))?.clone(); let t = be(b, k, 2)? as u16 as i16; let f = *b.get(k + 2)?; if f & 6 != 0 { return None; } let d = &b[k + 3..]; if d.is_empty() { return None; }
                let pts = w.time + t as f64 * w.scale; let e = w.last.entry(n as u32).or_insert((pts, if du > 0.0 { du } else if s.video() { 1.0 / 30.0 } else { 0.02 })); if pts > e.0 && pts - e.0 < 1.0 { e.1 = if du > 0.0 { du } else { pts - e.0 }; } e.0 = pts; let dur = own.map(|d| d as f64 * w.scale).unwrap_or(e.1);
                o.push(Pkt { track: n as u32, dts: pts, pts, dur, key: key.unwrap_or(f & 128 != 0) || !s.video(), set: s, data: d.into() });
            }
            _ => {}
        }
        Some(())
    }
    /// MP3 и AAC без упаковки: кадры идут подряд
    fn frames(&mut self, total: Option<u64>, o: &mut Vec<Pkt>) {
        loop {
            let b = self.have(self.at); if b.len() < 10 { break; }
            if b.starts_with(b"ID3") { let n = b[6..10].iter().fold(0u64, |a, x| a << 7 | (x & 127) as u64) + 10; self.at += n; self.trim(self.at); if self.pos() < self.at { break; } continue; }
            let Some((len, n, set, hl)) = (if self.fmt == Fmt::Mp3 { mp3(b) } else { adts(b) }) else { self.at += 1; continue }; if b.len() < len + 4 && total.is_none_or(|t| self.at + (b.len() as u64) < t) { break; } let Some(d) = b.get(..len).map(|d| d.to_vec()) else { break };
            // Настоящий кадр — тот, за которым идёт следующий
            if b.len() >= len + 4 && !(b[len] == 0xff && b[len + 1] & 0xe0 == 0xe0) && !b[len..].starts_with(b"TAG") && !b[len..].starts_with(b"ID3") && self.sound.as_ref().is_none_or(|s| s.1 != Arc::new(set.clone())) { self.at += 1; continue; }
            let dur = n as f64 / set.rate as f64;
            if self.sound.is_none() {
                let set = Arc::new(set.clone()); self.tracks = vec![(1, set.clone())]; self.fresh = true;
                // Заголовок Xing: точное число кадров; иначе по размеру файла
                let x = (0..len.saturating_sub(16)).find(|&i| d[i..].starts_with(b"Xing") || d[i..].starts_with(b"Info")); let exact = x.and_then(|i| (be(&d, i + 4, 4)? & 1 != 0).then(|| be(&d, i + 8, 4))?).map(|f| f as f64 * dur); self.dur = exact.or_else(|| Some((total?.saturating_sub(self.at)) as f64 / len as f64 * dur)).filter(|d| *d > 0.0);
                self.sound = Some((0.0, set)); if x.is_some() { self.at += len as u64; continue; }
            }
            let d: Arc<[u8]> = d[hl..].into(); let s = self.sound.as_mut().unwrap(); if *s.1 != set { s.1 = Arc::new(set); } o.push(Pkt { track: 1, dts: s.0, pts: s.0, dur, key: true, set: s.1.clone(), data: d }); s.0 += dur; self.at += len as u64;
        }
        self.trim(self.at);
    }
}
fn sniff(b: &[u8]) -> Fmt {
    if b.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) || b.starts_with(&[0x1F, 0x43, 0xB6, 0x75]) { return Fmt::Webm; } if matches!(b.get(4..8), Some(b"ftyp" | b"styp" | b"moov" | b"moof" | b"sidx" | b"free" | b"emsg" | b"mdat" | b"skip" | b"wide")) { return Fmt::Mp4; }
    if b.starts_with(b"ID3") { return Fmt::Mp3; } if b[0] == 0xff && b[1] & 0xf6 == 0xf0 { return Fmt::Adts; } if b[0] == 0xff && b[1] & 0xe0 == 0xe0 && mp3(b).is_some() { return Fmt::Mp3; } Fmt::Unknown
}
/// Число переменной длины; keep — убрать метку длины
fn vint(b: &[u8], strip: bool) -> Option<(u64, usize)> { let f = *b.first()?; let n = f.leading_zeros() as usize + 1; if n > 8 { return None; } let v = be(b, 0, n)?; Some((if strip { v & !(1 << (7 * n)) } else { v }, n)) }
fn ebml(b: &[u8]) -> Option<(u32, usize, Option<u64>)> { let (id, i) = vint(b, false)?; let (z, k) = vint(b.get(i..)?, true)?; Some((id as u32, i + k, (z != (1 << (7 * k)) - 1).then_some(z))) }
fn items(b: &[u8]) -> impl Iterator<Item = (u32, &[u8])> { let mut i = 0; std::iter::from_fn(move || { let (id, h, z) = ebml(b.get(i..)?)?; let s = b.get(i + h..(i + h).checked_add(z? as usize)?)?; i += h + s.len(); Some((id, s)) }) }
/// Кадр MP3: длина, отсчётов, устройство, длина заголовка (0 — декодеру нужен весь кадр)
fn mp3(b: &[u8]) -> Option<(usize, u32, Setup, usize)> {
    let h = be(b, 0, 4)? as u32; if h >> 21 != 0x7ff { return None; } let (v, l, br, sr) = (h >> 19 & 3, h >> 17 & 3, (h >> 12 & 15) as usize, (h >> 10 & 3) as usize); if v == 1 || l != 1 || br == 0 || br == 15 || sr == 3 { return None; }
    let kb = if v == 3 { [0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320] } else { [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160] }[br]; let rate = [44100, 48000, 32000][sr] >> match v { 3 => 0, 2 => 1, _ => 2 }; let n = if v == 3 { 1152 } else { 576 };
    Some(((n / 8 * kb * 1000 / rate + (h >> 9 & 1)) as usize, n, Setup { codec: Codec::Mp3, w: 0, h: 0, rate, ch: if h >> 6 & 3 == 3 { 1 } else { 2 }, extra: vec![] }, 0))
}
fn adts(b: &[u8]) -> Option<(usize, u32, Setup, usize)> {
    if b.len() < 7 || b[0] != 0xff || b[1] & 0xf6 != 0xf0 { return None; } let len = ((b[3] as usize & 3) << 11) | (b[4] as usize) << 3 | b[5] as usize >> 5; let hl = if b[1] & 1 == 1 { 7 } else { 9 }; let (ob, sr, ch) = ((b[2] >> 6) + 1, b[2] >> 2 & 15, (b[2] & 1) << 2 | b[3] >> 6); if len <= hl { return None; }
    let x = vec![ob << 3 | sr >> 1, sr << 7 | ch << 3]; let (rate, c) = asc(&x)?; Some((len, 1024, Setup { codec: Codec::Aac, w: 0, h: 0, rate, ch: c, extra: x }, hl))
}

/// WAV: место данных и дорожка с порциями по 1/20 секунды
pub fn wav(b: &[u8], total: Option<u64>) -> Option<Track> {
    if !b.starts_with(b"RIFF") || b.get(8..12)? != b"WAVE" { return None; } let mut i = 12; let mut set = None;
    loop {
        let (t, n) = (b.get(i..i + 4)?, le(b, i + 4, 4)?); i += 8;
        match t {
            b"fmt " => { let mut k = le(b, i, 2)?; let (ch, rate, bits) = (le(b, i + 2, 2)? as u32, le(b, i + 4, 4)? as u32, le(b, i + 14, 2)? as u8); if k == 0xfffe { k = le(b, i + 24, 2)?; } if !matches!((k, bits), (1, 8 | 16 | 24 | 32) | (3, 32)) || !(1..=8).contains(&ch) || !(4000..=192000).contains(&rate) { return None; } set = Some(Setup { codec: Codec::Pcm(bits / 8, k == 3), w: 0, h: 0, rate, ch, extra: vec![] }); }
            b"data" => {
                let s = set?; let Codec::Pcm(z, _) = s.codec else { return None }; let fr = z as u64 * s.ch as u64; let n = if n == 0 || n >= 0xfffffff0 { total? - i as u64 } else { n.min(total.unwrap_or(u64::MAX).saturating_sub(i as u64)) } / fr; let step = (s.rate / 20) as u64; if n / step > MANY as u64 { return None; } let r = s.rate as f64;
                let smp = (0..n.div_ceil(step)).map(|k| { let f = k * step; let c = step.min(n - f); Smp { off: i as u64 + f * fr, len: (c * fr) as u32, dts: f as f64 / r, pts: f as f64 / r, dur: c as f64 / r, key: true } }).collect(); return Some(Track { id: 1, set: Arc::new(s), smp });
            }
            _ => {}
        }
        i = i.checked_add(n as usize + (n as usize & 1))?;
    }
}
