//! Проигрыватель одного <video> или <audio>: качает файл частями или принимает куски от скрипта (MSE), декодирует и выдаёт кадры и звук по часам.
//! На паузе поток спит и процессор не занимает.
use crate::demux::*;
use crate::mf::{Codec, Decoder, Out, Pic, Setup, RATE};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{atomic::{AtomicBool, AtomicU32, Ordering::Relaxed}, mpsc::*, Arc, Mutex};
use std::time::{Duration, Instant};

/// Кусок файла из сети: откуда, полный размер, данные; сервер без Range отдаёт файл целиком
pub struct Piece { pub from: u64, pub total: Option<u64>, pub data: Vec<u8>, pub whole: bool, /// ответ пришёл с чужого адреса (перенаправление)
    pub away: bool }
pub type Fetch = Arc<dyn Fn(u64, u32) -> Option<Piece> + Send + Sync>;
pub enum Do { Open(Fetch), Mse, Play, Pause, Seek(f64), Rate, Sound, Show, Chunk(u64, Option<Piece>), /// буфер MSE: добавить, данные (сдвиг, окно), удалить, забыть начатое, убрать
    Add(u32), Append(u32, Vec<u8>, f64, (f64, f64), bool), Remove(u32, f64, f64), Abort(u32), Drop(u32), End(bool), Dur(f64) }
pub enum Tell { Ev(&'static str), /// буфер MSE закончил работу; true — данные не разобрать
    Buf(u32, bool), Film(Arc<Pic>), Sound(Vec<u8>), Hush }
#[derive(Clone, Default, Debug)]
pub struct BufSt { pub ranges: Vec<(f64, f64)>, pub bytes: usize, pub offset: f64 }
/// То, что видит скрипт
#[derive(Clone, Debug)]
pub struct State { pub dur: f64, pub w: u32, pub h: u32, pub ready: u8, pub base: f64, pub at: Option<Instant>, pub rate: f64, pub play: bool, pub ended: bool, pub seeking: bool, pub err: u8, pub vol: f32, pub mute: bool, pub cycle: bool, pub ranges: Vec<(f64, f64)>, pub bufs: BTreeMap<u32, BufSt>, pub film: Option<Arc<Pic>>, /// куда попросили перемотать: проигрыватель ещё не дошёл до этой просьбы
    pub goal: Option<f64>, /// уже показывался кадр: заставка больше не нужна
    pub begun: bool, pub audio: bool, pub total: u32, pub lost: u32, /// видео с чужого сайта: скрипт не должен читать его пиксели
    pub far: bool }
impl Default for State { fn default() -> State { State { dur: f64::NAN, w: 0, h: 0, ready: 0, base: 0.0, at: None, rate: 1.0, play: false, ended: false, seeking: false, err: 0, vol: 1.0, mute: false, cycle: false, ranges: vec![], bufs: BTreeMap::new(), film: None, goal: None, begun: false, audio: false, total: 0, lost: 0, far: false } } }
impl State { pub fn now(&self) -> f64 { if let Some(g) = self.goal { return g; } let t = self.base + self.at.map(|a| Instant::now().saturating_duration_since(a).as_secs_f64() * self.rate).unwrap_or(0.0); if self.dur.is_finite() { t.min(self.dur) } else { t } } }
pub struct Core { pub id: u32, pub st: Mutex<State>, /// видно ли на экране: невидимому кадры не отправляются
    pub seen: AtomicBool }
/// Ручка проигрывателя. Когда её выбрасывают, поток заканчивает работу
pub struct Media { tx: Sender<Do>, pub core: Arc<Core> }
/// Сколько кадров ждёт отправки в окно
pub static QUEUE: AtomicU32 = AtomicU32::new(0);
/// Проигрывателей на страницу
pub const MANY: usize = 32;
const LAG: f64 = 0.07;
const CHUNK: u64 = 256 << 10;

impl Media {
    pub fn new(say: impl Fn(u32, Tell) + Send + Sync + 'static) -> Media {
        static ID: AtomicU32 = AtomicU32::new(1); let core = Arc::new(Core { id: ID.fetch_add(1, Relaxed), st: Default::default(), seen: AtomicBool::new(false) }); let (tx, rx) = channel(); let (c, t) = (core.clone(), tx.clone()); let back = Arc::new(Mutex::new(Some(t)));
        // Поток держит отправителя слабо: иначе он не узнал бы, что ручку выбросили
        let weak = Arc::downgrade(&back); let _ = std::thread::Builder::new().name("media".into()).stack_size(1 << 20).spawn(move || { crate::mf::com(); let mut p = Player { say: { let id = c.id; Box::new(move |t| say(id, t)) }, core: c, rx, tx: back, feed: Feed::None, lanes: [Lane::new(), Lane::new()], meta: false, prime: false, loaded: false, sent: 0.0, tick: Instant::now(), more: false, late: 0 }; p.run(); drop(weak); });
        Media { tx, core }
    }
    pub fn send(&self, d: Do) { let _ = self.tx.send(d); }
    pub fn state<T>(&self, f: impl FnOnce(&mut State) -> T) -> T { f(&mut self.core.st.lock().unwrap()) }
}
impl Drop for Media { fn drop(&mut self) { let _ = self.tx.send(Do::Mse); let _ = self.tx.send(Do::End(true)); let _ = self.tx.send(Do::Drop(u32::MAX)); } }

// ---------- Файл из сети ----------
struct Source { get: Fetch, tx: Sender<Do>, total: Option<u64>, parts: BTreeMap<u64, Arc<[u8]>>, busy: HashSet<u64>, /// играет ли видео: на паузе вперёд почти не качаем
    eager: bool, tries: u32, again: Option<Instant>, dead: bool }
impl Source {
    fn want(&mut self, i: u64) {
        if self.parts.contains_key(&i) || self.busy.contains(&i) || self.busy.len() >= 3 || self.total.is_some_and(|t| i * CHUNK >= t) || self.again.is_some_and(|a| Instant::now() < a) || self.total.is_none() && !self.busy.is_empty() { return; }
        self.busy.insert(i); let (g, tx) = (self.get.clone(), self.tx.clone()); crate::net::spawn(move || { let p = g(i * CHUNK, CHUNK as u32); let _ = tx.send(Do::Chunk(i, p)); });
    }
    fn took(&mut self, i: u64, p: Option<Piece>) {
        self.busy.remove(&i);
        match p {
            // Сервер ответил отказом: повторять незачем
            Some(p) if p.whole && p.data.is_empty() => { if self.parts.is_empty() { self.dead = true; } self.again = Some(Instant::now() + Duration::from_secs(3)); }
            Some(p) if p.whole || p.from == i * CHUNK => { self.tries = 0; self.again = None; self.total = if p.whole { Some(p.data.len() as u64) } else { p.total.or(self.total).or((p.data.len() < CHUNK as usize).then_some(p.from + p.data.len() as u64)) }; let first = p.from / CHUNK; for (k, c) in p.data.chunks(CHUNK as usize).enumerate() { self.parts.insert(first + k as u64, c.into()); } if !p.whole { while self.parts.len() > 160 { let far = *self.parts.keys().max_by_key(|k| k.abs_diff(i)).unwrap(); self.parts.remove(&far); } } }
            // Сеть пропала: пробуем снова, пока не вернётся
            _ => { self.tries += 1; if self.tries > 3 && self.parts.is_empty() { self.dead = true; } self.again = Some(Instant::now() + Duration::from_millis(300 << self.tries.min(6))); }
        }
    }
    fn read(&mut self, off: u64, len: usize) -> Option<Vec<u8>> {
        let end = off.checked_add(len as u64)?; if len > 96 << 20 { self.dead = true; return None; } let mut o = Vec::with_capacity(len); let mut ok = true;
        for i in off / CHUNK..=(end.max(1) - 1) / CHUNK { match self.parts.get(&i) { Some(p) if ok => { let a = off.saturating_sub(i * CHUNK) as usize; let b = ((end - i * CHUNK) as usize).min(p.len()); o.extend_from_slice(p.get(a..b)?); } Some(_) => {} None => { ok = false; self.want(i); } } } (ok && o.len() == len).then_some(o)
    }
    fn ahead(&mut self, off: u64, n: u64) { for i in off / CHUNK..off / CHUNK + n { self.want(i); } }
    fn over(&self, off: u64) -> bool { self.total.is_some_and(|t| off >= t) }
}

// ---------- Сжатые кадры в памяти ----------
fn us(t: f64) -> i64 { (t * 1e6).round() as i64 }
/// Промежутки без дыр. Кадры лежат в порядке декодирования: опорный может стоять намного раньше своего места в показе, поэтому сначала — по времени показа
fn merge(mut l: Vec<(f64, f64)>) -> Vec<(f64, f64)> { l.sort_by(|a, b| a.0.total_cmp(&b.0)); let mut o: Vec<(f64, f64)> = vec![]; for (a, e) in l { match o.last_mut() { Some(r) if a <= r.1 + 0.12 => r.1 = r.1.max(e), _ => o.push((a, e)) } } o }
#[derive(Default)]
struct Shelf { m: BTreeMap<i64, Pkt>, bytes: usize, ranges: Vec<(f64, f64)> }
impl Shelf {
    fn cut(&mut self, k: i64) { if let Some(p) = self.m.remove(&k) { self.bytes -= p.data.len(); } }
    /// Новые кадры вытесняют прежние на том же месте
    fn put(&mut self, l: Vec<Pkt>) {
        let Some(last) = l.last() else { return }; let (end, set) = (us(last.dts + last.dur.max(0.001)), last.set.clone());
        for p in l { let k = us(p.dts); let old: Vec<i64> = self.m.range(k..(k + us(p.dur) - 500).max(k + 1)).map(|x| *x.0).collect(); for o in old { self.cut(o); } self.bytes += p.data.len(); self.m.insert(k, p); }
        // Остаток прежней группы без своего ключевого кадра не раскодировать
        let rest: Vec<i64> = self.m.range(end - 500..).take_while(|x| !x.1.key && x.1.set != set).map(|x| *x.0).collect(); for o in rest { self.cut(o); } self.count();
    }
    fn count(&mut self) { self.ranges = merge(self.m.values().map(|p| (p.pts, p.pts + p.dur)).collect()); }
    fn remove(&mut self, a: f64, b: f64) { let l: Vec<i64> = self.m.iter().filter(|x| x.1.pts >= a && x.1.pts < b).map(|x| *x.0).collect(); let Some(&z) = l.last() else { return }; for k in l { self.cut(k); } let rest: Vec<i64> = self.m.range(z..).take_while(|x| !x.1.key).map(|x| *x.0).collect(); for k in rest { self.cut(k); } self.count(); }
    /// Забыть давно показанное
    fn evict(&mut self, t: f64, room: usize) { if self.bytes <= room { return; } let Some(k) = self.m.range(..us(t - 10.0)).rev().find(|x| x.1.key).map(|x| *x.0) else { return }; let l: Vec<i64> = self.m.range(..k).map(|x| *x.0).collect(); for k in l { self.cut(k); } self.count(); }
    /// Ключевой кадр, с которого надо начать, чтобы показать t
    fn find(&self, t: f64) -> Option<i64> {
        if let Some((k, _)) = self.m.range(..=us(t + 0.01)).rev().find(|x| x.1.key && x.1.pts <= t + 0.01) { let p = &self.m[k]; if self.ranges.iter().any(|r| r.0 <= p.pts + 0.01 && r.1 > t) { return Some(*k); } }
        self.m.range(us(t)..).next().filter(|x| x.1.key && x.1.pts <= t + 0.6).map(|x| *x.0)
    }
}
#[allow(clippy::large_enum_variant)]
enum Feed { None, File(Source, Kind), Mse(BTreeMap<u32, Buf>, bool) }
#[allow(clippy::large_enum_variant)]
enum Kind { Probe, /// таблица кадров: видео, звук
    Table([Option<Track>; 2]), Seq(Stream, [Shelf; 2]) }
struct Buf { s: Stream, shelf: [Shelf; 2], has: [bool; 2], seq: f64 }
enum Got { Pkt(Pkt, i64), Wait, End }
fn usable(l: &[(u32, Arc<Setup>)], video: bool) -> Option<u32> { l.iter().find(|t| t.1.video() == video && crate::mf::can(t.1.codec)).map(|t| t.0) }
fn part(l: Vec<Pkt>, ids: [Option<u32>; 2]) -> [Vec<Pkt>; 2] { let mut o = [vec![], vec![]]; for p in l { for (k, id) in ids.iter().enumerate() { if *id == Some(p.track) { o[k].push(p.clone()); } } } o }

impl Feed {
    fn has(&self, k: usize) -> bool { match self { Feed::File(_, Kind::Table(t)) => t[k].is_some(), Feed::File(_, Kind::Seq(s, _)) => usable(&s.tracks, k == 0).is_some(), Feed::Mse(b, _) => b.values().any(|b| b.has[k]), _ => false } }
    fn shelf(&self, k: usize) -> Option<&Shelf> { match self { Feed::File(_, Kind::Seq(_, s)) => Some(&s[k]), Feed::Mse(b, _) => b.values().find(|b| b.has[k]).map(|b| &b.shelf[k]), _ => None } }
    /// Узнаёт, что за файл. Some(false) — не поддерживается
    fn open(&mut self) -> Option<bool> {
        match self {
            Feed::None => None, Feed::Mse(b, _) => (!b.is_empty() && b.values().all(|b| b.s.fresh)).then_some(true),
            Feed::File(s, k) => {
                if s.dead { return Some(false); }
                if let Kind::Seq(st, sh) = k {
                    // Поток: читаем, пока не узнаем дорожки
                    while st.tracks.is_empty() && !st.bad { let at = st.pos(); if s.over(at) { return Some(false); } let n = (CHUNK - at % CHUNK).min(s.total.unwrap_or(u64::MAX) - at); let d = s.read(at, n as usize)?; let mut o = vec![]; st.feed(&d, s.total, &mut o); let ids = [usable(&st.tracks, true), usable(&st.tracks, false)]; for (k, l) in part(o, ids).into_iter().enumerate() { sh[k].put(l); } }
                    return Some(!st.bad && (usable(&st.tracks, true).is_some() || usable(&st.tracks, false).is_some()));
                }
                s.want(0); let first = s.parts.get(&0)?.clone(); let total = s.total;
                if let Some(t) = wav(&first, total) { *k = Kind::Table([None, Some(t)]); return Some(true); }
                if first.len() < 12 { return Some(false); }
                let mut at = 0; if matches!(&first[4..8], b"ftyp" | b"moov" | b"free" | b"mdat" | b"wide" | b"skip") { loop {
                    if s.over(at) { break; } let n = 16.min(total.unwrap_or(u64::MAX) - at) as usize; let h = s.read(at, n)?; let Some((t, hl, z)) = head(&h) else { break }; if &t == b"moof" { break; }
                    if &t == b"moov" { let b = s.read(at + hl as u64, (z - hl as u64) as usize); if s.dead { return Some(false); } let Some((m, l)) = Mp4::moov(&b?) else { return Some(false) }; if l.iter().all(|t| t.smp.is_empty()) && !m.locked { break; } let mut o = [None, None]; for t in l { let k = !t.set.video() as usize; if o[k].is_none() && !t.smp.is_empty() && crate::mf::can(t.set.codec) { o[k] = Some(t); } } let ok = o.iter().any(|t| t.is_some()); *k = Kind::Table(o); return Some(ok); }
                    if z == 0 { return Some(false); } at = at.saturating_add(z);
                } }
                *k = Kind::Seq(Stream::new(), Default::default()); self.open()
            }
        }
    }
    fn dur(&self) -> f64 { match self { Feed::File(_, Kind::Table(t)) => t.iter().flatten().filter_map(|t| t.smp.last()).fold(0.0, |a, s| s.pts.max(s.dts).max(a - s.dur) + s.dur), Feed::File(_, Kind::Seq(s, _)) => s.dur.or_else(|| self.tail()).unwrap_or(f64::INFINITY), Feed::Mse(b, _) => b.values().filter_map(|b| b.s.dur).fold(f64::NAN, f64::max), _ => f64::NAN } }
    fn find(&mut self, k: usize, t: f64) -> Option<i64> {
        if let Feed::File(_, Kind::Table(l)) = self { let s = &l[k].as_ref()?.smp; let mut i = s.partition_point(|s| s.dts <= t + 0.001).min(s.len()); while i < s.len() && s[i].pts <= t { i += 1; } let i = s[..i].iter().rposition(|s| s.key && s.pts <= t + 0.001).unwrap_or(0); return Some(i as i64); } self.shelf(k)?.find(t)
    }
    fn get(&mut self, k: usize, at: i64) -> Got {
        match self {
            Feed::File(s, Kind::Table(l)) => { let Some(t) = &l[k] else { return Got::End }; let Some(m) = t.smp.get(at as usize) else { return Got::End }; if m.len == 0 { return Got::Pkt(Pkt { track: t.id, dts: m.dts, pts: m.pts, dur: m.dur, key: false, set: t.set.clone(), data: [].into() }, at + 1); } s.ahead(m.off, if s.eager { 10 } else { 1 }); if s.over(m.off + m.len as u64 - 1) { return Got::End; } match s.read(m.off, m.len as usize) { Some(d) => Got::Pkt(Pkt { track: t.id, dts: m.dts, pts: m.pts, dur: m.dur, key: m.key, set: t.set.clone(), data: d.into() }, at + 1), None => Got::Wait } }
            f => { let end = match f { Feed::Mse(_, e) => *e, Feed::File(s, Kind::Seq(st, _)) => s.over(st.pos()) || st.bad, _ => false }; let Some(s) = f.shelf(k) else { return if end { Got::End } else { Got::Wait } }; let before = s.m.range(..at).next_back().map(|x| x.1.pts + x.1.dur); match s.m.range(at..).next() { Some((i, p)) if before.is_none_or(|b| p.pts - b < 0.6) => Got::Pkt(p.clone(), i + 1), Some(_) => Got::Wait, None => if end { Got::End } else { Got::Wait } } }
        }
    }
    /// Поток читается вперёд не дальше, чем нужно
    fn pump(&mut self, t: f64, far: f64) -> bool {
        let Feed::File(s, Kind::Seq(st, sh)) = self else { return false }; if st.bad { return false; } let ids = [usable(&st.tracks, true), usable(&st.tracks, false)]; let ok = |sh: &[Shelf; 2]| (0..2).all(|k| ids[k].is_none() || sh[k].ranges.last().is_some_and(|r| r.1 > t + far)); let mut any = false;
        for _ in 0..8 { let at = st.pos(); if ok(sh) || s.over(at) { break; } s.ahead(at, if s.eager { 6 } else { 1 }); let n = (CHUNK - at % CHUNK).min(s.total.unwrap_or(u64::MAX) - at); let Some(d) = s.read(at, n as usize) else { break }; let mut o = vec![]; st.feed(&d, s.total, &mut o); any = true; for (k, l) in part(o, ids).into_iter().enumerate() { sh[k].put(l); sh[k].evict(t, 40 << 20); } } any
    }
    /// Длина потока без заголовка с длиной становится известна, когда он дочитан
    fn tail(&self) -> Option<f64> { let Feed::File(s, Kind::Seq(st, sh)) = self else { return None }; if !s.over(st.pos()) { return None; } sh.iter().filter_map(|s| s.ranges.last()).map(|r| r.1).reduce(f64::max) }
    /// Перемотка за пределы прочитанного
    fn leap(&mut self, t: f64) { let Feed::File(s, Kind::Seq(st, sh)) = self else { return }; let k = if usable(&st.tracks, true).is_some() { 0 } else { 1 }; if sh[k].ranges.iter().any(|r| r.0 <= t + 0.05 && r.1 > t) { return; } if let Some((off, at)) = st.place(t, s.total) { if sh[k].ranges.last().is_none_or(|r| at < r.0 || at > r.1 + 5.0) { st.jump(off, at); *sh = Default::default(); return; } } if sh[k].ranges.first().is_some_and(|r| t < r.0) { st.jump(0, 0.0); *sh = Default::default(); } }
    fn ranges(&self, t: f64) -> Vec<(f64, f64)> {
        match self {
            Feed::File(s, Kind::Table(l)) => { let Some(tr) = l[0].as_ref().or(l[1].as_ref()) else { return vec![] }; let m = &tr.smp; let i = m.partition_point(|s| s.dts <= t).max(1) - 1; let have = |x: &Smp| s.parts.contains_key(&(x.off / CHUNK)) && s.parts.contains_key(&((x.off + x.len.max(1) as u64 - 1) / CHUNK)); if !m.get(i).is_some_and(have) { return vec![]; } let mut a = i; while a > 0 && i - a < 20_000 && have(&m[a - 1]) { a -= 1; } let mut b = i; while b + 1 < m.len() && b - i < 20_000 && have(&m[b + 1]) { b += 1; } vec![(m[a].pts.max(0.0), m[b].pts + m[b].dur)] }
            f => { let l: Vec<&Shelf> = (0..2).filter(|k| f.has(*k)).filter_map(|k| f.shelf(k)).collect(); let end = matches!(f, Feed::Mse(_, true)); let Some(mut r) = l.first().map(|s| s.ranges.clone()) else { return vec![] }; for s in &l[1..] { let mut q = s.ranges.clone(); if end { let z = r.last().map(|x| x.1).unwrap_or(0.0).max(q.last().map(|x| x.1).unwrap_or(0.0)); for v in [&mut r, &mut q] { if let Some(x) = v.last_mut() { x.1 = z; } } } r = r.iter().flat_map(|a| q.iter().map(|b| (a.0.max(b.0), a.1.min(b.1))).collect::<Vec<_>>()).filter(|x| x.1 > x.0).collect(); } r }
        }
    }
}

// ---------- Воспроизведение ----------
struct Lane { dec: Option<Decoder>, set: Option<Arc<Setup>>, at: Option<i64>, end: f64, eof: bool, pics: VecDeque<(f64, f64, Arc<Pic>)>, /// звук и время его первого отсчёта
    pcm: VecDeque<[f32; 2]>, head: f64, dry: bool }
impl Lane {
    fn new() -> Lane { Lane { dec: None, set: None, at: None, end: 0.0, eof: false, pics: VecDeque::new(), pcm: VecDeque::new(), head: 0.0, dry: false } }
    fn clear(&mut self) { if let Some(d) = &mut self.dec { d.flush(); } self.at = None; self.eof = false; self.pics.clear(); self.pcm.clear(); self.dry = false; }
    fn secs(&self) -> f64 { self.pcm.len() as f64 / RATE as f64 }
}
struct Player { core: Arc<Core>, say: Box<dyn Fn(Tell) + Send + Sync>, rx: Receiver<Do>, tx: Arc<Mutex<Option<Sender<Do>>>>, feed: Feed, lanes: [Lane; 2], meta: bool, /// после перемотки ещё не показан первый кадр
    prime: bool, loaded: bool, /// до какого времени звук уже отдан
    sent: f64, tick: Instant, more: bool, late: u32 }
impl Player {
    fn st<T>(&self, f: impl FnOnce(&mut State) -> T) -> T { f(&mut self.core.st.lock().unwrap()) }
    fn ev(&self, s: &'static str) { (self.say)(Tell::Ev(s)); }
    fn run(&mut self) {
        let mut wait: Option<Duration> = None;
        loop {
            let c = match wait { None => match self.rx.recv() { Ok(c) => Some(c), Err(_) => return }, Some(d) if d < Duration::from_millis(20) => { if !d.is_zero() { std::thread::sleep(d); } self.rx.try_recv().ok() } Some(d) => self.rx.recv_timeout(d).ok() };
            let mut c = c; while let Some(x) = c { if matches!(x, Do::Drop(u32::MAX)) { (self.say)(Tell::Hush); return; } self.hear(x); c = self.rx.try_recv().ok(); }
            wait = self.step();
        }
    }
    fn hear(&mut self, d: Do) {
        match d {
            Do::Open(get) => { let Some(tx) = self.tx.lock().unwrap().clone() else { return }; self.reset(); self.feed = Feed::File(Source { get, tx, total: None, parts: BTreeMap::new(), busy: HashSet::new(), eager: false, tries: 0, again: None, dead: false }, Kind::Probe); self.ev("loadstart"); }
            Do::Mse => { self.reset(); self.feed = Feed::Mse(BTreeMap::new(), false); self.ev("loadstart"); }
            Do::Play => { let e = self.st(|s| { let e = s.ended; s.ended = false; s.play = true; e }); if e { self.seek(0.0, true); } }
            Do::Pause => { self.stop(); self.st(|s| s.play = false); }
            Do::Seek(t) => self.seek(t, true), Do::Rate => { let t = self.st(|s| s.base); self.sent = t; let l = &mut self.lanes[1]; l.clear(); if self.st(|s| s.at.is_some()) { (self.say)(Tell::Hush); } }
            // Звук включили посреди показа: догоняем часы
            Do::Sound => { let (m, t) = self.st(|s| (s.mute || s.vol <= 0.0, s.now())); if m { (self.say)(Tell::Hush); self.lanes[1].clear(); } else if self.lanes[1].at.is_none() { self.lanes[1].clear(); self.sent = t + 0.12; } }
            Do::Show => if let Some(p) = self.st(|s| s.film.clone()) { self.film(p); },
            Do::Chunk(i, p) => { if p.as_ref().is_some_and(|p| p.away) { self.st(|s| s.far = true); } if let Feed::File(s, _) = &mut self.feed { s.took(i, p); } }
            Do::Add(n) => if let Feed::Mse(b, _) = &mut self.feed { b.insert(n, Buf { s: Stream::new(), shelf: Default::default(), has: [false; 2], seq: 0.0 }); self.meta = false; },
            Do::Append(n, d, off, win, seq) => { let bad = self.append(n, &d, off, win, seq); self.wake(); (self.say)(Tell::Buf(n, bad)); }
            Do::Remove(n, a, b) => { if let Feed::Mse(l, _) = &mut self.feed { if let Some(x) = l.get_mut(&n) { for s in &mut x.shelf { s.remove(a, b); } } } self.count(); (self.say)(Tell::Buf(n, false)); }
            Do::Abort(n) => if let Feed::Mse(l, _) = &mut self.feed { if let Some(x) = l.get_mut(&n) { let mut s = Stream::new(); s.tracks = std::mem::take(&mut x.s.tracks); s.fresh = x.s.fresh; x.s.jump(0, 0.0); x.s.tracks = s.tracks; } },
            Do::Drop(n) => { if let Feed::Mse(l, _) = &mut self.feed { l.remove(&n); } self.st(|s| { s.bufs.remove(&n); }); self.count(); }
            Do::End(on) => { if let Feed::Mse(b, e) = &mut self.feed { *e = on; if on { let z = b.values().flat_map(|b| b.shelf.iter()).filter_map(|s| s.ranges.last()).fold(0.0, |a: f64, r| a.max(r.1)); if z > 0.0 { self.length(z); } } } self.count(); self.wake(); }
            Do::Dur(d) => self.length(d),
        }
    }
    fn length(&self, d: f64) { if self.st(|s| { let c = s.dur != d && !(s.dur.is_nan() && d.is_nan()); s.dur = d; c }) { self.ev("durationchange"); } }
    /// Пришли данные: дорожки, упёршиеся в конец, пробуют снова
    fn wake(&mut self) { for l in &mut self.lanes { l.eof = false; } }
    fn reset(&mut self) { self.stop(); self.lanes = [Lane::new(), Lane::new()]; self.feed = Feed::None; self.meta = false; self.loaded = false; self.prime = false; self.sent = 0.0; self.st(|s| { *s = State { rate: s.rate, vol: s.vol, mute: s.mute, cycle: s.cycle, play: s.play, /* чужой файл остаётся чужим */ far: s.far, ..Default::default() } }); }
    fn stop(&mut self) { if self.st(|s| { let t = s.now(); s.base = t; s.at.take().is_some() }) { (self.say)(Tell::Hush); let t = self.st(|s| s.base); if self.lanes[1].head > t + 0.02 || self.sent > t { self.lanes[1].clear(); } self.sent = t; } }
    fn seek(&mut self, t: f64, tell: bool) {
        self.st(|s| s.goal = s.goal.filter(|g| *g != t));
        if !self.meta { self.st(|s| s.base = t.max(0.0)); return; } self.stop(); let d = self.st(|s| s.dur); let t = if d.is_finite() { t.clamp(0.0, d) } else { t.max(0.0) }; self.st(|s| { s.base = t; s.seeking = true; s.ended = false; s.ready = s.ready.min(1); }); if tell { self.ev("seeking"); }
        for l in &mut self.lanes { l.clear(); } self.sent = t; self.prime = true; self.feed.leap(t);
    }
    fn append(&mut self, n: u32, d: &[u8], off: f64, win: (f64, f64), seq: bool) -> bool {
        let t = self.st(|s| s.now()); let Feed::Mse(l, end) = &mut self.feed else { return true }; let Some(b) = l.get_mut(&n) else { return true }; *end = false; let mut o = vec![]; let known = b.s.tracks.clone(); b.s.feed(d, None, &mut o); if b.s.bad { return true; }
        let ids = [usable(&b.s.tracks, true), usable(&b.s.tracks, false)]; if known != b.s.tracks { if ids == [None, None] { return true; } for (h, i) in b.has.iter_mut().zip(ids) { *h |= i.is_some(); } }
        let mut off = off; if seq { if let Some(p) = o.first() { off = b.seq - p.pts; } } for p in &mut o { p.pts += off; p.dts += off; b.seq = b.seq.max(p.pts + p.dur); } o.retain(|p| p.pts + 0.001 >= win.0 && p.pts < win.1);
        for (k, l) in part(o, ids).into_iter().enumerate() { b.shelf[k].put(l); b.shelf[k].evict(t, if k == 0 { 48 << 20 } else { 6 << 20 }); }
        if seq { let q = b.seq; self.st(|s| s.bufs.entry(n).or_default().offset = q); } self.count(); false
    }
    /// Обновить то, что скрипт видит в buffered
    fn count(&mut self) { let r = self.feed.ranges(self.st(|s| s.now())); let l: Vec<(u32, Vec<(f64, f64)>, usize)> = if let Feed::Mse(b, _) = &self.feed { b.iter().map(|(n, b)| { let k = if b.has[0] { 0 } else { 1 }; (*n, b.shelf[k].ranges.clone(), b.shelf[0].bytes + b.shelf[1].bytes) }).collect() } else { vec![] }; self.st(|s| { s.ranges = r; for (n, r, z) in l { let e = s.bufs.entry(n).or_default(); e.ranges = r; e.bytes = z; } }); }
    fn film(&self, p: Arc<Pic>) { if self.core.seen.load(Relaxed) && QUEUE.load(Relaxed) < 3 { (self.say)(Tell::Film(p)); } }
    fn show(&mut self) { let Some((_, _, p)) = self.lanes[0].pics.front() else { return }; let p = p.clone(); let size = self.st(|s| { s.film = Some(p.clone()); s.begun = true; s.total += 1; let c = (s.w, s.h) != (p.w, p.h); s.w = p.w; s.h = p.h; c }); if size { self.ev("resize"); } self.film(p); }
    fn fail(&mut self, code: u8) { self.stop(); self.st(|s| { s.err = code; s.play = false; }); self.feed = Feed::None; self.ev("error"); }
    /// Декодирует следующую порцию дорожки. false — пока нечего
    fn feed(&mut self, k: usize, t: f64) -> bool {
        let run = self.st(|s| s.at.is_some()); let l = &mut self.lanes[k]; if l.eof { return false; } l.dry = false;
        let at = match l.at { Some(a) => a, None => match self.feed.find(k, t) { Some(a) => { l.head = f64::NAN; a } None => { l.dry = true; return false; } } };
        let mut o = vec![]; let want = |x: f64| !run || x > t - 0.04; let first = !run;
        match self.feed.get(k, at) {
            Got::Wait => { l.at = Some(at); l.dry = true; return false; }
            Got::End => { if let Some(d) = &mut l.dec { d.drain(&want, &mut o); } l.eof = true; }
            Got::Pkt(p, next) => {
                l.at = Some(next); if p.data.is_empty() { return true; }
                if l.set.as_ref().is_none_or(|s| *s != p.set) { if let Some(d) = &mut l.dec { d.drain(&want, &mut o); } if !p.key { return true; } match Decoder::new(&p.set) { Ok(d) => { l.dec = Some(d); l.set = Some(p.set.clone()); } Err(_) => { self.fail(3); return false; } } }
                l.end = p.pts + p.dur; if !l.dec.as_mut().unwrap().push(&p.data, p.pts, p.dur, &want, &mut o) { self.fail(3); return false; }
            }
        }
        let dur = |l: &Lane| l.set.as_ref().map(|_| 1.0 / 24.0).unwrap_or(0.04);
        for x in o { match x {
            Out::Pic(at, p) => { let d = dur(l); if let Some(b) = l.pics.back_mut() { b.1 = (at - b.0).clamp(0.001, 1.0); } let old = first && l.pics.len() == 1 && l.pics[0].0 <= t && at <= t; if old { l.pics.clear(); } l.pics.push_back((at, d, Arc::new(p))); }
            Out::Sound(at, v) => { if l.head.is_nan() { l.head = at; } let e = l.head + l.pcm.len() as f64 / RATE as f64; if at > e + 0.05 && at < e + 5.0 { let n = ((at - e) * RATE as f64) as usize; l.pcm.extend(std::iter::repeat_n([0.0; 2], n)); } else if at > e + 0.05 { l.pcm.clear(); l.head = at; } l.pcm.extend(v); let cut = (((t - 0.001 - l.head) * RATE as f64).max(0.0) as usize).min(l.pcm.len()); if !run && cut > 0 { l.pcm.drain(..cut); l.head += cut as f64 / RATE as f64; } }
        } }
        true
    }
    /// Делает всё, что пора, и говорит, когда позвать снова
    fn step(&mut self) -> Option<Duration> {
        let retry = |f: &Feed| if let Feed::File(s, _) = f { s.again.map(|a| a.saturating_duration_since(Instant::now()) + Duration::from_millis(5)) } else { None };
        if !self.meta {
            match self.feed.open() { None => return retry(&self.feed), Some(false) => { self.fail(4); return None; } Some(true) => {} }
            self.meta = true; let first = self.st(|s| s.ready == 0); let (v, a) = (self.feed.has(0), self.feed.has(1)); let mut size = None; match &self.feed { Feed::File(_, Kind::Table(t)) => size = t[0].as_ref().map(|t| t.set.clone()), Feed::File(_, Kind::Seq(s, _)) => size = s.tracks.iter().find(|t| t.1.video()).map(|t| t.1.clone()), Feed::Mse(b, _) => size = b.values().flat_map(|b| b.s.tracks.iter()).find(|t| t.1.video()).map(|t| t.1.clone()), _ => {} }
            let d = self.feed.dur(); let from = self.st(|s| { s.audio = a; if v { if let Some(z) = &size { s.w = z.w; s.h = z.h; } } s.ready = s.ready.max(1); s.base });
            if first { if self.st(|s| s.dur.is_nan()) || !matches!(self.feed, Feed::Mse(..)) { self.length(if d.is_nan() { f64::INFINITY } else { d }); } if v { self.ev("resize"); } self.ev("loadedmetadata"); self.prime = true; self.sent = from; if from > 0.0 { self.seek(from, true); } }
        }
        let (play, run, mut t, mute, ready) = self.st(|s| (s.play, s.at.is_some(), s.now(), s.mute || s.vol <= 0.0 || s.rate > 4.0, s.ready)); let v = self.feed.has(0); let a = self.feed.has(1) && !mute;
        if self.st(|s| s.ended) || matches!(self.feed, Feed::None) { return None; }
        if self.feed.pump(t, if play || run { 20.0 } else { 1.0 }) { self.count(); self.wake(); if let Some(z) = self.feed.tail() { if self.st(|s| s.dur.is_infinite()) { self.length(z); } } }
        if let Feed::File(s, _) = &mut self.feed { s.eager = play || run; }
        // Декодируем с небольшим запасом, но не дольше одного кадра подряд
        let t0 = Instant::now(); self.more = false;
        if v { while !self.lanes[0].eof && (self.lanes[0].pics.len() < if run || play { 4 } else { 1 } || !run && self.lanes[0].pics.len() < 2 && self.lanes[0].pics.back().is_none_or(|p| p.0 <= t)) { if !self.feed(0, t) { break; } if t0.elapsed().as_millis() > 25 { self.more = true; break; } } }
        if a { let need = if run { 0.45 } else { 0.35 }; while !self.lanes[1].eof && self.lanes[1].secs() < need { let at = if run { self.sent } else { t }; if !self.feed(1, at) { break; } if t0.elapsed().as_millis() > 45 { self.more = true; break; } } }
        if matches!(self.feed, Feed::None) { return None; } let now = Instant::now();
        // Безнадёжно отстали — прыгаем к ближайшему ключевому кадру
        if run && v && self.lanes[0].pics.is_empty() && self.lanes[0].end < t - 0.7 && !self.lanes[0].eof { if let (Some(c), Some(k)) = (self.lanes[0].at, self.feed.find(0, t)) { if k > c { self.lanes[0].clear(); self.lanes[0].at = Some(k); self.st(|s| s.lost += 1); self.late += 1; } } }
        let lv = &self.lanes[0]; let have_v = !v || lv.eof || lv.pics.back().is_some_and(|b| b.0 > t || lv.pics.len() > 1 || lv.dry && b.0 + b.1.max(0.1) > t); let la = &self.lanes[1]; let have_a = !a || la.secs() >= 0.2 || la.eof;
        if !run {
            if self.prime && have_v && !self.more { while self.lanes[0].pics.len() > 1 && self.lanes[0].pics[1].0 <= t { self.lanes[0].pics.pop_front(); } self.show(); self.prime = false; if self.st(|s| std::mem::take(&mut s.seeking)) { self.count(); self.st(|s| s.ready = 2); self.ev("timeupdate"); self.ev("seeked"); } }
            if have_v && have_a && !self.prime { if ready < 4 { self.count(); self.st(|s| s.ready = 4); if !std::mem::replace(&mut self.loaded, true) { self.ev("loadeddata"); } self.ev("canplay"); self.ev("canplaythrough"); }
                if play { if self.over(t) { return self.finish(); } self.sent = t; self.st(|s| { s.base = t; s.at = Some(Instant::now() + Duration::from_secs_f64(LAG)); }); self.tick = now; self.ev("playing"); } else { return self.more.then_some(Duration::ZERO); } }
            else { return if self.more { Some(Duration::ZERO) } else { retry(&self.feed) }; }
        }
        // Часы идут
        t = self.st(|s| s.now()); let rate = self.st(|s| s.rate); let mut new = false; let l = &mut self.lanes[0]; while l.pics.len() > 1 && l.pics[1].0 <= t { l.pics.pop_front(); new = true; } if l.pics.front().is_some_and(|p| p.0 <= t + 0.002) && (new || self.st(|s| s.film.as_ref().is_none_or(|f| !Arc::ptr_eq(f, &self.lanes[0].pics[0].2)))) { self.show(); }
        if a { self.sound(t, rate); }
        let (lv, la) = (&self.lanes[0], &self.lanes[1]); let dry = v && lv.dry && !lv.eof && lv.pics.len() <= 1 && lv.pics.front().is_none_or(|p| p.0 + p.1 <= t) || a && la.dry && !la.eof && la.pcm.is_empty() && self.sent <= t;
        if dry { self.stop(); self.st(|s| s.ready = 2); self.ev("waiting"); self.count(); return retry(&self.feed); }
        if self.over(t) { return self.finish(); }
        if now.duration_since(self.tick) >= Duration::from_millis(250) { self.tick = now; self.count(); self.ev("timeupdate"); self.ev("progress"); }
        if self.more { return Some(Duration::ZERO); } let lv = &self.lanes[0]; let next = lv.pics.get(1).map(|p| ((p.0 - t) / rate).max(0.001)).unwrap_or(0.05); let hid = !self.core.seen.load(Relaxed); Some(Duration::from_secs_f64(if a { next.min(0.08) } else { next.min(0.25) }.max(if hid { 0.02 } else { 0.0 })))
    }
    fn over(&self, t: f64) -> bool { let (lv, la) = (&self.lanes[0], &self.lanes[1]); let (d, mute) = self.st(|s| (s.dur, s.mute || s.vol <= 0.0 || s.rate > 4.0)); let v = self.feed.has(0); let a = self.feed.has(1) && !mute; (!v || lv.eof && lv.pics.len() <= 1 && lv.pics.front().is_none_or(|p| p.0 + p.1 <= t + 0.02)) && (!a || la.eof && la.pcm.is_empty() && self.sent <= t + 0.02) && (v || a || d.is_finite() && t >= d - 0.01) }
    fn finish(&mut self) -> Option<Duration> { if self.st(|s| s.cycle) { self.seek(0.0, true); return Some(Duration::ZERO); } self.stop(); self.st(|s| { if s.dur.is_finite() { s.base = s.dur; } else { s.dur = s.base; } s.ended = true; s.play = false; }); self.ev("timeupdate"); self.ev("pause"); self.ev("ended"); None }
    /// Отдаёт звук на четверть секунды вперёд, подгоняя его к часам
    fn sound(&mut self, t: f64, rate: f64) {
        let vol = self.st(|s| s.vol * s.vol); let l = &mut self.lanes[1]; if l.head.is_nan() { return; } let r = RATE as f64; let mut o: Vec<[f32; 2]> = vec![];
        if self.sent < t - 0.05 { self.sent = t; }
        while self.sent < t + 0.25 * rate && !l.pcm.is_empty() {
            let gap = l.head - self.sent; if gap < -0.004 { let n = ((-gap * r) as usize).min(l.pcm.len()); l.pcm.drain(..n); l.head += n as f64 / r; if l.pcm.is_empty() { break; } continue; }
            if gap > 0.004 { let g = gap.min(0.25 * rate + t - self.sent).max(0.004); o.extend(std::iter::repeat_n([0.0; 2], (g * r / rate) as usize)); self.sent += g; continue; }
            let n = ((0.04 * r * rate) as usize).clamp(1, l.pcm.len()); if rate == 1.0 { o.extend(l.pcm.drain(..n)); } else { let m = (n as f64 / rate) as usize; for i in 0..m { let p = i as f64 * rate; let (j, f) = (p as usize, p.fract() as f32); let (x, y) = (l.pcm[j.min(n - 1)], l.pcm[(j + 1).min(n - 1)]); o.push([x[0] + (y[0] - x[0]) * f, x[1] + (y[1] - x[1]) * f]); } l.pcm.drain(..n); } l.head += n as f64 / r; self.sent = l.head;
        }
        if !o.is_empty() { let mut b = Vec::with_capacity(o.len() * 4); for s in o { for c in s { b.extend(((c * vol).clamp(-1.0, 1.0) * 32767.0).round_ties_even().to_int().to_le_bytes()); } } (self.say)(Tell::Sound(b)); }
    }
}
trait ToInt { fn to_int(self) -> i16; } impl ToInt for f32 { fn to_int(self) -> i16 { self as i16 } }
/// Файл, который уже в памяти
pub fn whole(b: Vec<u8>) -> Fetch { Arc::new(move |_, _| Some(Piece { from: 0, total: None, data: b.clone(), whole: true, away: false })) }
/// Ответ canPlayType и MediaSource.isTypeSupported: 0 — нет, 1 — возможно, 2 — точно
pub fn plays(mime: &str) -> u8 {
    let m = mime.to_ascii_lowercase(); let (kind, rest) = m.split_once(';').unwrap_or((&m, "")); let kind = kind.trim(); if !matches!(kind, "video/mp4" | "audio/mp4" | "audio/x-m4a" | "video/webm" | "audio/webm" | "audio/mpeg" | "audio/mp3" | "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/aac" | "audio/aacp") { return 0; }
    let Some(c) = rest.split_once("codecs").map(|c| c.1.trim_start_matches([' ', '=']).split(';').next().unwrap_or("").trim_matches(|c| c == '"' || c == '\'' || c == ' ').to_string()) else { return 1 };
    let ok = |c: &str| { let c = c.trim(); let k = if c.starts_with("avc1") || c.starts_with("avc3") { // Декодер Windows понимает 4:2:0 по 8 бит
            if c.get(5..7).is_some_and(|p| matches!(p, "6e" | "7a" | "f4")) { return false; } Codec::H264 } else if let Some(r) = c.strip_prefix("vp09") { if !r.is_empty() && !r.starts_with(".00") { return false; } Codec::Vp9 } else { match c { "vp9" | "vp9.0" => Codec::Vp9, "vp8" | "vp8.0" => Codec::Vp8, "opus" => Codec::Opus, "mp3" | "mp4a.69" | "mp4a.6b" => Codec::Mp3, "mp4a.40.2" | "mp4a.40.5" | "mp4a.40.29" | "mp4a.67" | "mp4a.40.02" | "mp4a.40.05" => Codec::Aac, "1" => return kind.contains("wav"), _ => return false } }; crate::mf::can(k) };
    if c.split(',').all(ok) { 2 } else { 0 }
}
#[cfg(test)]
mod order {
    #[test] fn far_reference_frames_leave_no_holes() {
        // Опорный кадр через каждые 16, остальные после него; настоящая дыра в секунду остаётся дырой
        let f = |n: i32| (n as f64 / 24.0, (n + 1) as f64 / 24.0); let mut l = vec![f(0)]; for g in 0..9 { l.push(f(g * 16 + 16)); l.extend((1..16).map(|k| f(g * 16 + k))); } let end = l.len() as f64 / 24.0;
        let r = super::merge(l.clone()); assert!(r.len() == 1 && r[0].0 == 0.0 && (r[0].1 - end).abs() < 1e-9, "{r:?}"); l.push((end + 1.0, end + 2.0)); assert_eq!(super::merge(l).len(), 2); assert!(super::merge(vec![]).is_empty());
    }
}
