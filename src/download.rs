//! Менеджер загрузок: параллельные сегменты, докачка, бесконечные повторы при сбоях сети.
use crate::net::{self, NetErr, Req, Resp};
use crate::url::Url;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::windows::fs::FileExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering::*};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_CONN: usize = 8;
/// Меньше этого остатка сегмент не делим: накладные расходы съедят выигрыш.
const MIN_SPLIT: u64 = 2 << 20;
const BUF: usize = 256 << 10;

#[derive(Clone, Debug, PartialEq)]
pub enum State { Active, /// Сети нет, ждём и пробуем снова
    Waiting, Paused, Done, Failed(String) }

#[derive(Debug)]
struct Seg { pos: AtomicU64, end: AtomicU64, busy: AtomicBool }

pub struct Dl {
    pub id: u64, pub url: Url, pub referrer: Option<Url>, pub path: PathBuf,
    pub state: Mutex<State>, pub total: AtomicU64, /// 0 — размер неизвестен
    pub conns: AtomicUsize, pub speed: AtomicU64, pub retries: AtomicU64,
    segs: Mutex<Vec<Arc<Seg>>>, ranges: AtomicBool, tag: Mutex<Option<String>>, stop: AtomicBool, epoch: AtomicU64, conn_cap: AtomicUsize, running: AtomicBool,
}

impl Dl {
    pub fn part(&self) -> PathBuf { suffix(&self.path, ".part") }
    fn meta(&self) -> PathBuf { suffix(&self.path, ".aska") }
    pub fn state(&self) -> State { self.state.lock().unwrap().clone() }
    pub fn name(&self) -> String { self.path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default() }
    pub fn got(&self) -> u64 {
        let t = self.total.load(Relaxed);
        let s = self.segs.lock().unwrap();
        if t == 0 { s.iter().map(|s| s.pos.load(Relaxed)).sum() } else { t.saturating_sub(s.iter().map(|s| s.end.load(Relaxed).saturating_sub(s.pos.load(Relaxed))).sum()) }
    }
    pub fn active(&self) -> bool { matches!(self.state(), State::Active | State::Waiting) }
    pub fn pause(&self) { self.stop.store(true, SeqCst); let mut s = self.state.lock().unwrap(); if matches!(*s, State::Active | State::Waiting) { *s = State::Paused; } }
    fn save(&self) {
        // Сначала данные на диск, потом позиции: после сбоя питания докачка не оставит дыр.
        let pos: Vec<(u64, u64)> = self.segs.lock().unwrap().iter().map(|s| (s.pos.load(SeqCst), s.end.load(SeqCst))).collect();
        if let Ok(f) = OpenOptions::new().write(true).open(self.part()) { let _ = f.sync_data(); }
        let mut o = format!("aska1\n{}\n{}\n{}\n{}\n{}\n", self.url, self.referrer.as_ref().map(|r| r.to_string()).unwrap_or_default(), self.total.load(SeqCst), self.ranges.load(SeqCst) as u8, self.tag.lock().unwrap().clone().unwrap_or_default());
        for (a, b) in pos { o += &format!("{a} {b}\n"); }
        let tmp = suffix(&self.path, ".aska~");
        if std::fs::write(&tmp, o).is_ok() { let _ = std::fs::rename(&tmp, self.meta()); }
    }
    fn restore(path: &Path) -> Option<(Url, Option<Url>, u64, bool, Option<String>, Vec<Arc<Seg>>)> {
        let s = std::fs::read_to_string(suffix(path, ".aska")).ok()?;
        if !suffix(path, ".part").exists() { return None; }
        let mut l = s.lines();
        if l.next()? != "aska1" { return None; }
        let url = Url::parse(l.next()?)?;
        let rf = Url::parse(l.next()?);
        let total: u64 = l.next()?.parse().ok()?;
        let ranges = l.next()? == "1";
        let tag = Some(l.next()?.to_string()).filter(|t| !t.is_empty());
        let segs: Vec<Arc<Seg>> = l.filter_map(|x| { let (a, b) = x.split_once(' ')?; let (a, b): (u64, u64) = (a.parse().ok()?, b.parse().ok()?); (a <= b && b <= total).then(|| Arc::new(Seg { pos: a.into(), end: b.into(), busy: false.into() })) }).collect();
        Some((url, rf, total, ranges, tag, segs))
    }
}
pub fn suffix(p: &Path, s: &str) -> PathBuf { let mut o = p.as_os_str().to_owned(); o.push(s); o.into() }

/// Имя из Content-Disposition.
pub fn disposition(h: &str) -> Option<String> {
    let l = h.to_ascii_lowercase();
    if let Some(i) = l.find("filename*=") { let v = h[i + 10..].split(';').next()?.trim().trim_matches('"'); if let Some(e) = v.splitn(3, '\'').nth(2) { return Some(crate::url::percent_decode(e)); } }
    let i = l.find("filename=")?;
    let v = h[i + 9..].trim();
    let n = if let Some(r) = v.strip_prefix('"') { r.split('"').next()? } else { v.split(';').next()?.trim() };
    Some(crate::url::percent_decode(n))
}
/// Безопасное имя файла: без путей, управляющих и bidi-символов, зарезервированных имён.
pub fn safe_name(n: &str) -> String {
    let n = n.rsplit(['/', '\\']).next().unwrap_or("");
    let mut o: String = n.chars().map(|c| if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { '_' } else { c }).collect();
    o = o.trim_matches(|c| c == ' ' || c == '.').to_string();
    if o.chars().count() > 150 { let ext = o.rsplit_once('.').map(|e| e.1.to_string()).filter(|e| e.len() < 10); let b: String = o.chars().take(130).collect(); o = match ext { Some(e) => format!("{b}.{e}"), None => b }; }
    let stem = o.split('.').next().unwrap_or("").to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") || (stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT"))) { o.insert(0, '_'); }
    if o.is_empty() { "download".into() } else { o }
}
fn unique(dir: &Path, name: &str) -> PathBuf {
    let (b, e) = match name.rsplit_once('.') { Some((b, e)) if !b.is_empty() => (b.to_string(), format!(".{e}")), _ => (name.to_string(), String::new()) };
    for i in 0.. { let p = dir.join(if i == 0 { name.to_string() } else { format!("{b} ({i}){e}") }); if !p.exists() && !suffix(&p, ".part").exists() { return p; } }
    unreachable!()
}

pub struct Manager { pub list: Mutex<Vec<Arc<Dl>>>, next: AtomicU64, notify: Box<dyn Fn() + Send + Sync> }

impl Manager {
    pub fn new(notify: impl Fn() + Send + Sync + 'static) -> Arc<Manager> { Arc::new(Manager { list: Mutex::new(vec![]), next: AtomicU64::new(1), notify: Box::new(notify) }) }
    fn make(&self, url: Url, referrer: Option<Url>, path: PathBuf) -> Dl {
        Dl { id: self.next.fetch_add(1, Relaxed), url, referrer, path, state: Mutex::new(State::Active), total: 0.into(), conns: 0.into(), speed: 0.into(), retries: 0.into(), segs: Mutex::new(vec![]), ranges: false.into(), tag: Mutex::new(None), stop: false.into(), epoch: 0.into(), conn_cap: MAX_CONN.into(), running: false.into() }
    }
    pub fn add(self: &Arc<Self>, url: Url, name: Option<String>, referrer: Option<Url>, dir: &Path) -> Arc<Dl> {
        let from_url = crate::url::percent_decode(url.path.rsplit('/').next().unwrap_or(""));
        let name = safe_name(&name.unwrap_or(from_url));
        let _ = std::fs::create_dir_all(dir);
        let mut l = self.list.lock().unwrap();
        let mut path = unique(dir, &name);
        while l.iter().any(|d| d.path == path && !matches!(d.state(), State::Done | State::Failed(_))) { path = unique(dir, &format!("{}_{}", self.next.load(Relaxed), name)); }
        let d = Arc::new(self.make(url, referrer, path));
        l.insert(0, d.clone());
        drop(l);
        self.start(&d);
        d
    }
    /// Незавершённые загрузки прошлых запусков.
    pub fn restore(self: &Arc<Self>, dir: &Path, auto: bool) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let p = e.path();
            let Some(s) = p.to_str().and_then(|s| s.strip_suffix(".aska")) else { continue };
            let path = PathBuf::from(s);
            let Some((url, rf, total, ranges, tag, segs)) = Dl::restore(&path) else { continue };
            let d = self.make(url, rf, path);
            d.total.store(total, Relaxed); d.ranges.store(ranges, Relaxed); *d.tag.lock().unwrap() = tag; *d.segs.lock().unwrap() = segs; *d.state.lock().unwrap() = State::Paused;
            let d = Arc::new(d);
            self.list.lock().unwrap().push(d.clone());
            if auto { self.start(&d); }
        }
    }
    pub fn start(self: &Arc<Self>, d: &Arc<Dl>) {
        if d.running.swap(true, SeqCst) { return; }
        d.stop.store(false, SeqCst);
        *d.state.lock().unwrap() = State::Active;
        let (m, d) = (self.clone(), d.clone());
        std::thread::spawn(move || {
            let r = run(&m, &d);
            d.speed.store(0, Relaxed);
            let st = match r {
                Ok(true) => match finish(&d) { Ok(()) => State::Done, Err(e) => State::Failed(e) },
                Ok(false) => { d.save(); State::Paused }
                Err(e) => { d.save(); State::Failed(e) }
            };
            *d.state.lock().unwrap() = st;
            d.running.store(false, SeqCst);
            (m.notify)();
        });
        (self.notify)();
    }
    /// Убирает из списка; у незавершённых удаляет временные файлы, готовый файл не трогает.
    pub fn remove(self: &Arc<Self>, id: u64) {
        let mut l = self.list.lock().unwrap();
        let Some(i) = l.iter().position(|d| d.id == id) else { return };
        let d = l.remove(i);
        drop(l);
        d.stop.store(true, SeqCst);
        std::thread::spawn(move || { while d.running.load(SeqCst) { std::thread::sleep(Duration::from_millis(50)); } if d.state() != State::Done { let _ = std::fs::remove_file(d.part()); let _ = std::fs::remove_file(d.meta()); } });
        (self.notify)();
    }
    pub fn get(&self, id: u64) -> Option<Arc<Dl>> { self.list.lock().unwrap().iter().find(|d| d.id == id).cloned() }
    pub fn pause_all(&self) {
        let l: Vec<_> = self.list.lock().unwrap().clone();
        for d in &l { d.stop.store(true, SeqCst); }
        let t = Instant::now();
        for d in l.iter().filter(|d| d.running.load(SeqCst)) { d.save(); }
        while l.iter().any(|d| d.running.load(SeqCst)) && t.elapsed() < Duration::from_millis(800) { std::thread::sleep(Duration::from_millis(20)); }
    }
}

fn request(d: &Dl, pos: u64) -> Result<Resp, NetErr> {
    let tag = d.tag.lock().unwrap().clone();
    net::open(&Req { url: d.url.clone(), referrer: d.referrer.clone(), range: Some(pos), if_range: if pos > 0 { tag } else { None }, dl: true, accept: "*/*", allow_http: d.url.scheme == "http" && d.referrer.as_ref().map(|r| r.scheme != "https").unwrap_or(true), ..Default::default() })
}
fn fatal(s: u32) -> bool { matches!(s, 400 | 401 | 402 | 404 | 405 | 407 | 410 | 451) }
fn content_total(r: &Resp) -> Option<u64> { if r.status == 206 { r.header("content-range")?.rsplit('/').next()?.parse().ok() } else { r.header("content-length")?.parse().ok() } }
fn etag(r: &Resp) -> Option<String> { r.header("etag").filter(|e| !e.starts_with("W/")).or(r.header("last-modified")).map(Into::into) }

enum End { Ok, Stop, Net, Changed, Refused, Fatal(String) }

/// true — скачано полностью, false — остановлено пользователем.
fn run(m: &Arc<Manager>, d: &Arc<Dl>) -> Result<bool, String> {
    let mut wait = 0u32;
    let open_file = |fresh: bool| OpenOptions::new().create(true).write(true).truncate(fresh).open(d.part()).map_err(|e| format!("Не удалось создать файл: {e}"));
    'restart: loop {
        if d.stop.load(SeqCst) { return Ok(false); }
        let resume = d.ranges.load(SeqCst) && d.total.load(SeqCst) > 0 && !d.segs.lock().unwrap().is_empty();
        let mut first: Option<Resp> = None;
        let file;
        if !resume {
            // Первый ответ сразу же становится первым соединением: время на разведку не тратится.
            let r = match request(d, 0) {
                Ok(r) if r.status == 200 || r.status == 206 => r,
                Ok(r) if r.status == 416 => { d.total.store(0, SeqCst); open_file(true)?; return Ok(true); }
                Ok(r) if fatal(r.status) || r.status == 403 => return Err(http(r.status)),
                Err(NetErr::Cert(e)) => return Err(e.into()),
                Err(NetErr::Insecure(_)) => return Err("Сервер не поддерживает защищённое соединение".into()),
                Err(NetErr::Blocked) => return Err("Адрес заблокирован".into()),
                _ => { backoff(m, d, &mut wait); continue 'restart; }
            };
            let total = content_total(&r).unwrap_or(0);
            d.ranges.store(r.status == 206 && total > 0, SeqCst);
            d.total.store(total, SeqCst);
            *d.tag.lock().unwrap() = etag(&r);
            *d.segs.lock().unwrap() = vec![Arc::new(Seg { pos: 0.into(), end: if total > 0 { total } else { u64::MAX }.into(), busy: false.into() })];
            file = open_file(true)?;
            if total > 0 { sparse(&file); file.set_len(total).map_err(|e| if e.raw_os_error() == Some(112) { "Недостаточно места на диске".to_string() } else { e.to_string() })?; }
            first = Some(r);
        } else { file = open_file(false)?; }
        for s in d.segs.lock().unwrap().iter() { s.busy.store(false, SeqCst); }
        let file = Arc::new(file);
        let epoch = d.epoch.fetch_add(1, SeqCst) + 1;
        let ev: Arc<Mutex<Vec<End>>> = Default::default();
        let mut last = (Instant::now(), d.got());
        let mut saved = Instant::now();
        let mut samples: std::collections::VecDeque<f64> = Default::default();
        let mut errs = 0u32;
        let mut hold = Instant::now();
        let mut ramp = Instant::now();
        let mut refused = 0;
        loop {
            // Новые соединения
            let live = d.conns.load(SeqCst);
            if !d.stop.load(SeqCst) && Instant::now() >= hold && live < d.conn_cap.load(SeqCst) && (live == 0 || Instant::now() >= ramp) {
                if let Some(s) = take(d, live) {
                    d.conns.fetch_add(1, SeqCst);
                    ramp = Instant::now() + Duration::from_millis(120);
                    let (d2, f, ev, r) = (d.clone(), file.clone(), ev.clone(), first.take());
                    std::thread::spawn(move || {
                        let e = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| fetch(&d2, &s, &f, r, epoch))).unwrap_or(End::Net);
                        s.busy.store(false, SeqCst);
                        ev.lock().unwrap().push(e);
                        d2.conns.fetch_sub(1, SeqCst);
                    });
                }
            }
            std::thread::sleep(Duration::from_millis(40));
            for e in std::mem::take(&mut *ev.lock().unwrap()) {
                match e {
                    End::Ok => { errs = 0; }
                    End::Stop => {}
                    End::Net => { errs += 1; d.retries.fetch_add(1, SeqCst); hold = Instant::now() + Duration::from_millis((150u64 << errs.min(5)).min(4000)); if !d.ranges.load(SeqCst) { drain(d); d.segs.lock().unwrap().clear(); backoff(m, d, &mut wait); continue 'restart; } }
                    End::Refused => { refused += 1; let c = d.conns.load(SeqCst).max(1); d.conn_cap.store(c, SeqCst); hold = Instant::now() + Duration::from_millis(400 * refused.min(10)); if refused > 60 { drain(d); return Err("Сервер отказывает в скачивании".into()); } }
                    End::Changed => { drain(d); d.segs.lock().unwrap().clear(); d.ranges.store(false, SeqCst); continue 'restart; }
                    End::Fatal(s) => { d.epoch.fetch_add(1, SeqCst); drain(d); return Err(s); }
                }
            }
            if d.stop.load(SeqCst) { drain(d); return Ok(false); }
            let left: u64 = d.segs.lock().unwrap().iter().map(|s| s.end.load(SeqCst).saturating_sub(s.pos.load(SeqCst))).sum();
            if left == 0 && d.conns.load(SeqCst) == 0 { if d.total.load(SeqCst) == 0 { let n = d.got(); d.total.store(n, SeqCst); for s in d.segs.lock().unwrap().iter() { s.end.store(s.pos.load(SeqCst), SeqCst); } } let _ = file.sync_data(); return Ok(true); }
            let dt = last.0.elapsed();
            if dt >= Duration::from_millis(500) {
                let g = d.got();
                samples.push_back(g.saturating_sub(last.1) as f64 / dt.as_secs_f64());
                if samples.len() > 6 { samples.pop_front(); }
                let moving = g > last.1;
                last = (Instant::now(), g);
                d.speed.store((samples.iter().sum::<f64>() / samples.len() as f64) as u64, Relaxed);
                if moving { errs = 0; wait = 0; }
                let st = if moving || errs < 3 { State::Active } else { State::Waiting };
                { let mut s = d.state.lock().unwrap(); if matches!(*s, State::Active | State::Waiting) { *s = st; } }
                (m.notify)();
            }
            if saved.elapsed() > Duration::from_secs(3) && d.ranges.load(SeqCst) { d.save(); saved = Instant::now(); }
        }
    }
}
fn drain(d: &Dl) { d.epoch.fetch_add(1, SeqCst); let t = Instant::now(); while d.conns.load(SeqCst) > 0 && t.elapsed() < Duration::from_secs(25) { std::thread::sleep(Duration::from_millis(20)); } }
fn backoff(m: &Manager, d: &Dl, wait: &mut u32) {
    *wait += 1;
    d.retries.fetch_add(1, SeqCst);
    if *wait > 1 { let mut s = d.state.lock().unwrap(); if *s == State::Active { *s = State::Waiting; } }
    (m.notify)();
    let end = Instant::now() + Duration::from_millis((250u64 << (*wait).min(5)).min(5000));
    while Instant::now() < end && !d.stop.load(SeqCst) { std::thread::sleep(Duration::from_millis(50)); }
}
fn http(s: u32) -> String { match s { 404 | 410 => "Файл не найден на сервере".into(), 401 | 403 => "Сервер запретил доступ к файлу".into(), s => format!("Сервер ответил ошибкой {s}") } }

/// Свободный сегмент либо половина самого большого из занятых.
fn take(d: &Dl, live: usize) -> Option<Arc<Seg>> {
    let mut v = d.segs.lock().unwrap();
    let left = |s: &Seg| s.end.load(SeqCst).saturating_sub(s.pos.load(SeqCst));
    v.retain(|s| s.busy.load(SeqCst) || left(s) > 0 || s.end.load(SeqCst) == u64::MAX);
    if let Some(s) = v.iter().filter(|s| !s.busy.load(SeqCst)).max_by_key(|s| left(s)) { s.busy.store(true, SeqCst); return Some(s.clone()); }
    if !d.ranges.load(SeqCst) || live == 0 { return None; }
    let s = v.iter().max_by_key(|s| left(s))?.clone();
    let l = left(&s);
    if l < MIN_SPLIT { return None; }
    let end = s.end.load(SeqCst);
    let mid = end - l / 2;
    s.end.store(mid, SeqCst);
    let n = Arc::new(Seg { pos: mid.into(), end: end.into(), busy: true.into() });
    v.push(n.clone());
    Some(n)
}

fn fetch(d: &Dl, s: &Seg, f: &File, first: Option<Resp>, epoch: u64) -> End {
    let start = s.pos.load(SeqCst);
    let dead = || d.stop.load(SeqCst) || d.epoch.load(SeqCst) != epoch;
    if dead() { return End::Stop; }
    let mut r = match first {
        Some(r) => r,
        None => match request(d, start) {
            Ok(r) => match r.status {
                206 => { if content_total(&r) != Some(d.total.load(SeqCst)) { return End::Changed; } let t = d.tag.lock().unwrap().clone(); if t.is_some() && etag(&r).is_some() && etag(&r) != t { return End::Changed; }
                    // Сервер обязан начать ровно с запрошенного байта
                    if r.header("content-range").and_then(|c| c.trim_start_matches("bytes").trim().split('-').next()?.parse::<u64>().ok()) != Some(start) { return End::Refused; } r }
                200 if start == 0 && !d.ranges.load(SeqCst) => r,
                200 => return End::Changed,
                416 => return End::Changed,
                s if fatal(s) => return End::Fatal(http(s)),
                403 | 429 | 503 | 509 => return End::Refused,
                _ => return End::Net,
            },
            Err(NetErr::Cert(e)) => return End::Fatal(e.into()),
            Err(_) => return End::Net,
        },
    };
    let mut buf = vec![0u8; BUF];
    loop {
        if dead() { return End::Stop; }
        let n = match r.read(&mut buf) { Ok(n) => n, Err(_) => return End::Net };
        let pos = s.pos.load(SeqCst);
        if n == 0 {
            let end = s.end.load(SeqCst);
            if end == u64::MAX { s.end.store(pos, SeqCst); return End::Ok; }
            return if pos >= end { End::Ok } else { End::Net };
        }
        // Конец мог сдвинуться, если половину сегмента забрало другое соединение
        let end = s.end.load(SeqCst);
        let k = (n as u64).min(end.saturating_sub(pos)) as usize;
        let mut w = 0;
        while w < k { match f.seek_write(&buf[w..k], pos + w as u64) { Ok(0) => return End::Fatal("Не удалось записать на диск".into()), Ok(x) => w += x, Err(e) => return End::Fatal(if e.raw_os_error() == Some(112) { "Недостаточно места на диске".into() } else { format!("Ошибка записи: {e}") }) } }
        s.pos.store(pos + k as u64, SeqCst);
        if pos + k as u64 >= s.end.load(SeqCst) { return End::Ok; }
    }
}

/// Разреженный файл: запись в хвост не заставляет NTFS заполнять нулями всё начало.
fn sparse(f: &File) {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{Foundation::HANDLE, System::{Ioctl::FSCTL_SET_SPARSE, IO::DeviceIoControl}};
    unsafe { let mut n = 0; let _ = DeviceIoControl(HANDLE(f.as_raw_handle()), FSCTL_SET_SPARSE, None, 0, None, 0, Some(&mut n), None); }
}
fn finish(d: &Dl) -> Result<(), String> {
    let part = d.part();
    let len = std::fs::metadata(&part).map_err(|e| e.to_string())?.len();
    let t = d.total.load(SeqCst);
    if len != t { return Err(format!("Размер файла не совпал: {len} вместо {t}")); }
    // Метка «из интернета»: Windows проверит файл через SmartScreen перед запуском.
    let ads = suffix(&part, ":Zone.Identifier");
    if let Ok(mut f) = File::create(ads) { let _ = write!(f, "[ZoneTransfer]\r\nZoneId=3\r\nHostUrl={}://{}/\r\n", d.url.scheme, d.url.host); }
    let mut err = String::new();
    // Антивирус может на мгновение удерживать файл
    for _ in 0..20 { match std::fs::rename(&part, &d.path) { Ok(()) => { let _ = std::fs::remove_file(d.meta()); return Ok(()); } Err(e) => { err = e.to_string(); std::thread::sleep(Duration::from_millis(150)); } } }
    Err(format!("Не удалось сохранить файл: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;
    fn data(n: usize) -> Vec<u8> { let mut x = 1u32; (0..n).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); (x >> 24) as u8 }).collect() }
    /// Сервер: cut — рвать соединение после стольких байт, ranges — поддержка докачки, down — «сеть пропала» на это время.
    fn serve(body: Arc<Vec<u8>>, ranges: bool, cut: usize, down: Option<(Duration, Duration)>) -> (Url, Arc<AtomicUsize>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let u = Url::parse(&format!("http://127.0.0.1:{}/dir/file%20one.bin?x=1", l.local_addr().unwrap().port())).unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let h2 = hits.clone();
        let t0 = Instant::now();
        std::thread::spawn(move || for c in l.incoming() {
            let Ok(mut c) = c else { continue };
            let (body, h) = (body.clone(), h2.clone());
            std::thread::spawn(move || {
                let off = |t: Instant| down.map(|(a, b)| { let e = t.duration_since(t0); e > a && e < b }).unwrap_or(false);
                if off(Instant::now()) { return; }
                let mut q = vec![]; let mut b = [0u8; 2048];
                while !q.windows(4).any(|w| w == b"\r\n\r\n") { match c.read(&mut b) { Ok(n) if n > 0 => q.extend(&b[..n]), _ => return } }
                let q = String::from_utf8_lossy(&q).to_ascii_lowercase();
                let k = h.fetch_add(1, SeqCst);
                let st = q.split("range: bytes=").nth(1).and_then(|r| r.split('-').next()?.parse::<usize>().ok()).unwrap_or(0);
                let (st, hd) = if ranges { (st, format!("HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {}-{}/{}\r\nETag: \"v1\"\r\n", st, body.len() - 1, body.len())) } else { (0, "HTTP/1.1 200 OK\r\n".into()) };
                let _ = write!(c, "{hd}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len() - st);
                let mut sent = 0;
                let lim = if cut > 0 && (ranges || k < 2) { cut + k * 7919 % cut } else { usize::MAX };
                for ch in body[st..].chunks(32 << 10) { if sent >= lim || off(Instant::now()) { return; } if c.write_all(ch).is_err() { return; } sent += ch.len(); if down.is_some() || cut > 0 { std::thread::sleep(Duration::from_millis(1)); } }
            });
        });
        (u, hits)
    }
    fn dir(n: &str) -> PathBuf { let p = std::env::temp_dir().join(format!("aska-test-{}-{n}", std::process::id())); let _ = std::fs::remove_dir_all(&p); p }
    fn wait(d: &Dl) { let t = Instant::now(); while !matches!(d.state(), State::Done | State::Failed(_)) { assert!(t.elapsed() < Duration::from_secs(40), "зависло: {:?} {}", d.state(), d.got()); std::thread::sleep(Duration::from_millis(20)); } }
    fn check(n: &str, size: usize, ranges: bool, cut: usize, down: Option<(Duration, Duration)>) -> (u64, usize) {
        let b = Arc::new(data(size));
        let (u, h) = serve(b.clone(), ranges, cut, down);
        let p = dir(n);
        let m = Manager::new(|| {});
        let d = m.add(u, None, None, &p);
        wait(&d);
        assert_eq!(d.state(), State::Done);
        assert_eq!(d.name(), "file one.bin");
        assert!(std::fs::read(&d.path).unwrap() == *b, "содержимое повреждено");
        assert!(std::fs::read_to_string(suffix(&d.path, ":Zone.Identifier")).unwrap().contains("ZoneId=3"));
        assert_eq!(std::fs::read_dir(&p).unwrap().count(), 1, "остались временные файлы");
        let _ = std::fs::remove_dir_all(&p);
        (d.retries.load(SeqCst), h.load(SeqCst))
    }
    #[test] fn parallel() { let (_, h) = check("par", 64 << 20, true, 0, None); assert!(h >= 1); }
    #[test] fn survives_constant_disconnects() { let (r, _) = check("cut", 24 << 20, true, 1 << 20, None); assert!(r > 5, "обрывов было {r}"); }
    #[test] fn survives_outage() { check("down", 40 << 20, true, 0, Some((Duration::from_millis(150), Duration::from_millis(2500)))); }
    #[test] fn no_range_support() { check("nor", 3 << 20, false, 1 << 20, None); }
    #[test] fn empty_and_tiny() { check("tiny", 1, true, 0, None); }
    #[test] fn pause_and_resume_after_restart() {
        let b = Arc::new(data(48 << 20));
        let (u, _) = serve(b.clone(), true, 0, Some((Duration::from_secs(900), Duration::from_secs(901))));
        let p = dir("res");
        let m = Manager::new(|| {});
        let d = m.add(u, None, None, &p);
        while d.got() < 4 << 20 { std::thread::sleep(Duration::from_millis(5)); }
        m.pause_all();
        let got = d.got();
        assert!(got < 48 << 20);
        let m2 = Manager::new(|| {});
        m2.restore(&p, true);
        let d = m2.list.lock().unwrap()[0].clone();
        assert!(d.got() >= 4 << 20, "докачка начала заново");
        wait(&d);
        assert!(std::fs::read(&d.path).unwrap() == *b);
        let _ = std::fs::remove_dir_all(&p);
    }
    #[test] fn names() {
        assert_eq!(safe_name("../../evil\u{202e}gpj.exe"), "evil_gpj.exe");
        assert_eq!(safe_name("CON.txt"), "_CON.txt");
        assert_eq!(disposition("attachment; filename=\"a.zip\"; filename*=UTF-8''%D0%B0.zip").unwrap(), "а.zip");
    }
}
