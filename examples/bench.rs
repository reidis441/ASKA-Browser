//! Замер отзывчивости страницы без окна: bench <url> [секунд до начала]. Наводит курсор и меняет размер окна, печатает задержки до готового кадра.
//! ASKA_PERF=1 — время каждого этапа внутри движка
use aska::{engine::*, url::Url};
use std::{sync::mpsc::*, time::*};
fn main() {
    let a: Vec<String> = std::env::args().collect(); let (tx, rx) = channel(); let tx = std::sync::Mutex::new(tx);
    if std::env::var_os("ASKA_DATA").is_some() { aska::net::load_cookies(); }
    let (w, h) = (1600.0f32, 900.0f32);
    let e = Engine::start(Opts { dark: true, block: true, images: true, js: true, row: std::env::var("ASKA_ROW").ok().and_then(|v| v.parse().ok()).unwrap_or(0) }, w, h, Box::new(move |v| { let _ = tx.lock().unwrap().send((Instant::now(), v)); }));
    let load = |u: Url| e.send(Cmd::Load { url: u, post: None, referrer: None, allow_http: false });
    load(Url::parse(&a[1]).unwrap()); let t0 = Instant::now(); let wait = a.get(2).and_then(|v| v.parse().ok()).unwrap_or(15);
    while t0.elapsed() < Duration::from_secs(wait) { if let Ok((_, Ev::Navigate { url, .. })) = rx.recv_timeout(Duration::from_millis(50)) { load(url); } }
    // Сколько прошло от команды до первого кадра и до ответа на пустую команду после неё
    let run = |name: &str, l: Vec<Cmd>, gap: u64| {
        println!("— {name}"); let (mut a, mut b) = (vec![], vec![]);
        for c in l { while rx.try_recv().is_ok() {} let t = Instant::now(); e.send(c); e.send(Cmd::Eval("'ok'".into())); let (mut f, mut s) = (None, None); let end = t + Duration::from_millis(gap);
            while Instant::now() < end || s.is_none() && t.elapsed() < Duration::from_secs(20) { match rx.recv_timeout(Duration::from_millis(5)) { Ok((x, Ev::List(_))) => { f.get_or_insert(x - t); } Ok((x, Ev::Say(_))) => { s.get_or_insert(x - t); } _ => {} } }
            a.extend(f); b.extend(s); }
        for (n, v) in [("до кадра", &mut a), ("движок занят", &mut b)] { v.sort(); if v.is_empty() { println!("{name}, {n}: нет"); continue; } println!("{name}, {n}: середина {:.1} мс, худшее {:.1} мс, всего {}", v[v.len() / 2].as_secs_f32() * 1e3, v[v.len() - 1].as_secs_f32() * 1e3, v.len()); }
    };
    let m = |x: f32, y: f32| Cmd::Mouse(Mouse::Move, x, y, 0, 0, 1);
    run("наведение", (0..30).map(|i| m(300.0 + 1200.0 * ((i * 7 % 30) as f32 / 30.0), 300.0 + (i % 5) as f32 * 60.0)).collect(), 80);
    // Поток событий с частотой мыши: сколько каждое ждёт, пока страница освободится
    let flow = |name: &str, n: usize, every: usize, f: &dyn Fn(f32) -> Cmd| { println!("— {name}, поток"); while rx.try_recv().is_ok() {} let t = Instant::now(); let (mut l, mut sent, mut wait) = (0, std::collections::VecDeque::new(), vec![]);
        for i in 0..n { e.send(f(i as f32 * 0.008)); if i % every == 0 { e.send(Cmd::Eval("'ok'".into())); sent.push_back(Instant::now()); } let end = t + Duration::from_millis(8 * (i as u64 + 1));
            loop { let w = end.saturating_duration_since(Instant::now()); if w.is_zero() { break; } match rx.recv_timeout(w) { Ok((_, Ev::List(_))) => l += 1, Ok((x, Ev::Say(_))) => if let Some(s) = sent.pop_front() { wait.push((x - s).as_secs_f32() * 1e3); }, _ => {} } } }
        while !sent.is_empty() { match rx.recv_timeout(Duration::from_secs(5)) { Ok((x, Ev::Say(_))) => wait.push((x - sent.pop_front().unwrap()).as_secs_f32() * 1e3), Ok(_) => {} Err(_) => break } }
        wait.sort_by(f32::total_cmp); let q = |k: usize| wait[(wait.len() * k / 100).min(wait.len() - 1)]; println!("{name}, поток: кадров {l}, ожидание середина {:.0} мс, 75% {:.0}, 90% {:.0}, 99% {:.0}, худшее {:.0} мс", q(50), q(75), q(90), q(99), q(100)); };
    let wave = |t: f32, k: f32| (1.0 - (t * k).cos()) / 2.0;
    flow("наведение", 500, 1, &|t| m(250.0 + 1250.0 * wave(t, 9.0), 420.0 + 30.0 * t));
    flow("размер", 400, 16, &|t| Cmd::Resize(1600.0 - 600.0 * wave(t, 2.5), 900.0));
    // Прокрутка: насколько быстро сценарии страницы успевают за ней; щелчок по пустому месту; набор в первом поле ввода
    flow("прокрутка", 300, 4, &|t| Cmd::Scroll(2500.0 * wave(t, 2.6)));
    e.send(Cmd::Scroll(0.0)); run("щелчок", (0..24).map(|i| Cmd::Mouse(if i % 2 == 0 { Mouse::Down } else { Mouse::Up }, 4.0, 420.0, 0, 0, 1)).collect(), 60);
    e.send(Cmd::Eval("(()=>{const e=[...document.querySelectorAll('input,textarea')].find(e=>/^(search|text|)$/.test(e.getAttribute('type')||'')&&e.getBoundingClientRect().width>40);e&&e.focus();return e?'поле есть':'поля нет'})()".into()));
    if let Ok((_, Ev::Say(s))) = { let end = Instant::now() + Duration::from_secs(3); loop { match rx.recv_timeout(Duration::from_millis(100)) { Ok((t, Ev::Say(s))) if s.contains("пол") => break Ok((t, Ev::Say(s))), _ if Instant::now() > end => break Err(()), _ => {} } } } { println!("{s}"); }
    run("набор", "berlin haus garten".chars().map(|c| Cmd::Press { vk: c.to_ascii_uppercase() as u16, key: c.to_string(), code: String::new(), m: 0, rep: false, act: Some(Key::Char(c.to_string())) }).collect(), 70);
    run("размер", (0..8).map(|i| Cmd::Resize(1600.0 - 90.0 * (i % 4 + 1) as f32 - 7.0 * i as f32, 900.0 - 11.0 * i as f32)).collect(), 700);
}
