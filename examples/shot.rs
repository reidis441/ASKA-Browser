//! Снимок страницы в PNG без окна: shot <url|file> <out.png> [ширина] [высота] [прокрутка] [light]
use aska::{engine::*, gfx::Gfx, paint::*, url::Url};
use std::{sync::{mpsc::*, Arc}, time::*};
fn main() {
    if std::env::var_os("ASKA_CACHE").is_some() { aska::cache::disk(true); }
    let a: Vec<String> = std::env::args().collect();
    let g = |i: usize, d: f32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    let (w, h, sy) = (g(3, 1280.0), g(4, 1600.0), g(5, 0.0));
    let (tx, rx) = channel::<Ev>();
    let tx = std::sync::Mutex::new(tx);
    let t0 = Instant::now();
    // ASKA_JAIL=1 — страница в закрытом процессе, как в самом браузере
    if std::env::var_os("ASKA_DATA").is_some() { aska::net::load_cookies(); } // cookies тестового профиля
    let jail = std::env::var_os("ASKA_JAIL").is_some(); aska::jail::set_exe(std::env::current_exe().unwrap().parent().unwrap().parent().unwrap().join("aska.exe"));
    let start = |o, w, h, f: Box<dyn Fn(Ev) + Send + Sync>| if jail { Engine::closed(o, w, h, f) } else { Engine::start(o, w, h, f) };
    let e = start(Opts { dark: !a.iter().any(|x| x == "light"), block: true, images: true, js: !a.iter().any(|x| x == "nojs"), row: std::env::var("ASKA_ROW").ok().and_then(|v| v.parse().ok()).unwrap_or(0) }, w, h, Box::new(move |v| { let _ = tx.lock().unwrap().send(v); }));
    if std::path::Path::new(&a[1]).exists() { e.send(Cmd::Html { url: Url::parse(&std::env::var("ASKA_BASE").unwrap_or("https://test.local/".into())).unwrap(), html: std::fs::read_to_string(&a[1]).unwrap() }); }
    else { e.send(Cmd::Load { url: Url::parse(&a[1]).unwrap(), post: None, referrer: None, allow_http: false }); }
    let mut last: Option<Arc<List>> = None; let mut films = std::collections::HashMap::new(); let mut nf = 0;
    let (mut first, mut n) = (None, 0);
    let mut ask = std::env::var("ASKA_EVAL").ok().map(|f| (std::fs::read_to_string(f).unwrap(), Instant::now()));
    let mut end: Option<Instant> = None; let linger: u64 = std::env::var("ASKA_LINGER").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    let at = std::env::var("ASKA_AT").ok().and_then(|v| v.parse().ok()).unwrap_or(2); let mut click = std::env::var("ASKA_CLICK").ok().and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?))));
    // ASKA_GLIDE=8 — с этой секунды три секунды водит мышью по странице и печатает, через сколько меняется картинка
    let long: f32 = std::env::var("ASKA_LONG").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0); let mut glide: Option<f32> = std::env::var("ASKA_GLIDE").ok().and_then(|v| v.parse().ok()); let (mut step, mut sent) = (0u32, None::<Instant>); let mut lag: Vec<f32> = vec![];
    while t0.elapsed() < Duration::from_millis(if ask.is_some() { 90_000 } else { 20_000 + long as u64 * 1000 } + linger) && end.is_none_or(|e| Instant::now() < e) {
        if let Some((s, t)) = &mut ask { if t.elapsed() > Duration::from_secs(2) { *t = Instant::now(); let _ = e.tx.send(Cmd::Eval(s.clone())); } }
        // ASKA_CLICK=x,y — щелчок через две секунды после открытия или в момент ASKA_AT (секунды)
        if let (Some(p), true) = (&click, t0.elapsed() > Duration::from_secs(at)) { if let Some(l) = last.as_ref().filter(|l| !l.js) { let h = l.hits.iter().rev().find(|h| h.r.has(p.0, p.1)); println!("щелчок {:?}", h.map(|h| &h.kind)); if let Some(aska::paint::HitKind::Node(n)) = h.map(|h| &h.kind) { e.send(Cmd::Click(*n)); } } else { for k in [aska::engine::Mouse::Move, aska::engine::Mouse::Down, aska::engine::Mouse::Up] { e.send(Cmd::Mouse(k, p.0, p.1, 0, 0, 1)); } } click = None; }
        if let Some(g) = glide { let t = t0.elapsed().as_secs_f32() - g; if t >= 0.0 && step == 0 { println!("НАЧАЛО"); }
            if (0.0..3.0).contains(&t) && t * 125.0 >= step as f32 { step += 1; let k = (t * 1.3).fract(); let k = if k < 0.5 { k * 2.0 } else { 2.0 - k * 2.0 }; let _ = e.tx.send(Cmd::Mouse(Mouse::Move, w * (0.2 + 0.6 * (t / 3.0)), h * (0.1 + 0.8 * k), 0, 0, 0)); sent.get_or_insert(Instant::now()); }
            // ASKA_LONG=240 — повторять замер каждые 15 секунд столько времени: видно, замедляется ли страница
            if t >= 3.0 && step > 0 && t0.elapsed().as_secs_f32() < long { lag.sort_by(f32::total_cmp); if !lag.is_empty() { println!("РАУНД {:.0} с: кадров {}, середина {:.1} мс, 90% {:.1}, худший {:.1}", t0.elapsed().as_secs_f32(), lag.len(), lag[lag.len() / 2], lag[lag.len() * 9 / 10], lag[lag.len() - 1]); } lag.clear(); sent = None; step = 0; glide = Some(g + 15.0); let _ = e.tx.send(Cmd::Scroll((g * 40.0) % 3000.0)); continue; }
            if t >= 3.0 && step > 0 { step = 0; println!("КОНЕЦ"); lag.sort_by(f32::total_cmp); if !lag.is_empty() { println!("ответ на мышь: кадров {}, середина {:.1} мс, 90% {:.1}, худший {:.1}", lag.len(), lag[lag.len() / 2], lag[lag.len() * 9 / 10], lag[lag.len() - 1]); } end = Some(Instant::now()); } }
        let got = if glide.is_some() { rx.try_recv().map_err(|_| { std::thread::sleep(Duration::from_millis(1)); RecvTimeoutError::Timeout }) } else { rx.recv_timeout(Duration::from_millis(50)) };
        match got {
            Ok(Ev::List(l)) => { if let Some(t) = sent.take() { lag.push(t.elapsed().as_secs_f32() * 1e3); } n += 1; first.get_or_insert(t0.elapsed()); last = Some(l); }
            // ASKA_EVAL — файл со скриптом: спрашивает страницу каждые 2 секунды, пока не ответит, затем снимок
            Ok(Ev::Say(t)) if ask.is_some() => if t.len() > 40 { println!("{t}"); ask = None; end = Some(Instant::now() + Duration::from_millis(linger)); },
            Ok(Ev::Done) if ask.is_some() || glide.is_some() => {}
            Ok(Ev::Done) => { end.get_or_insert(Instant::now() + Duration::from_millis(linger)); } // последние рисунки встроенных страниц
            // ASKA_SOON — файл со скриптом, который выполняется сразу, до скриптов самой страницы, если они ещё не пришли
            Ok(Ev::Commit { url, title }) => { println!("commit {url} «{title}» {:?}", t0.elapsed()); if let Some(s) = std::env::var("ASKA_SOON").ok().and_then(|f| std::fs::read_to_string(f).ok()) { let _ = e.tx.send(Cmd::Eval(s)); } }
            Ok(Ev::Failed { err, .. }) => { println!("FAILED {err}"); return; }
            Ok(Ev::Navigate { url, .. }) => { println!("redirect {url}"); e.send(Cmd::Load { url, post: None, referrer: None, allow_http: false }); }
            Ok(Ev::Crashed) => { println!("CRASHED"); std::process::exit(2); }
            Ok(Ev::Title(t)) => println!("title «{t}» {:?}", t0.elapsed()), Ok(Ev::Say(t)) => println!("say {t}"), Ok(Ev::Hist { url, .. }) => println!("hist {url}"),
            Ok(Ev::Download { url, .. }) => { println!("download {url}"); return; }
            Ok(Ev::Film(i, p)) => { nf += 1; films.insert(i, p); }
            Ok(Ev::Full(on)) => println!("весь экран {on}"),
            _ => {}
        }
    }
    if nf > 0 { println!("кадров видео {nf}"); }
    println!("память {} МБ", aska::js::vm::memory() >> 20);
    let Some(l) = last else { println!("no list"); return };
    if std::env::var_os("ASKA_CACHE").is_some() { aska::net::save_cookies(true); }
    println!("первый кадр {:?}, всего {:?}, перерисовок {n}, элементов {}, высота {}", first.unwrap(), t0.elapsed(), l.items.len(), l.h);
    // ASKA_AT_POINT=x,y — что нарисовано в этой точке, снизу вверх
    if let Some((x, y)) = std::env::var("ASKA_AT_POINT").ok().and_then(|v| v.split_once(',').and_then(|(x, y)| Some((x.parse::<f32>().ok()?, y.parse::<f32>().ok()?)))) { for (i, it) in l.items.iter().enumerate() { let s = format!("{:?}", it.it); let r = match &it.it { Item::Rect { r, .. } | Item::Gradient { r, .. } | Item::Border { r, .. } | Item::Image { r, .. } | Item::Text { r, .. } | Item::Frost { r, .. } => *r, _ => R::new(0.0, it.y0, w, it.y1 - it.y0) }; if r.has(x, y + l.off(it.layer, sy)) { println!("{i} слой {} клип {} α {} {}", it.layer, it.clip, it.alpha, s.chars().take(260).collect::<String>()); } } }
    let mut g = Gfx::new(None, w as u32, h as u32, 1.0).unwrap(); for (i, p) in films { g.film(i, p); }
    for _ in 0..2 { g.begin(); g.list(&l, R::new(0.0, 0.0, w, h), sy, false); g.end(false).unwrap(); for (i, tw, th) in std::mem::take(&mut g.want) { if let Some(f) = &i.far { (f.0)(tw, th); let t = Instant::now(); while let Ok(v) = rx.recv_timeout(Duration::from_secs(5).saturating_sub(t.elapsed())) { if let Ev::Pix(id, p) = v { if let Some(p) = p { g.upload(id, &p); } if id == i.id { break; } } } continue; } if let Some(p) = i.decode(tw, th) { g.upload(i.id, &p); } } }
    g.save_png(&a[2]).unwrap();
}
