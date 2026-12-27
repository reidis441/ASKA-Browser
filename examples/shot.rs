//! Снимок страницы в PNG без окна: shot <url|file> <out.png> [ширина] [высота] [прокрутка] [light]
use aska::{engine::*, gfx::Gfx, paint::*, url::Url};
use std::{sync::{mpsc::*, Arc}, time::*};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let g = |i: usize, d: f32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    let (w, h, sy) = (g(3, 1280.0), g(4, 1600.0), g(5, 0.0));
    let (tx, rx) = channel::<Ev>();
    let tx = std::sync::Mutex::new(tx);
    let t0 = Instant::now();
    let e = Engine::start(Opts { dark: !a.iter().any(|x| x == "light"), block: true, images: true, js: !a.iter().any(|x| x == "nojs") }, w, h, move |v| { let _ = tx.lock().unwrap().send(v); });
    if std::path::Path::new(&a[1]).exists() { e.send(Cmd::Html { url: Url::parse(&std::env::var("ASKA_BASE").unwrap_or("https://test.local/".into())).unwrap(), html: std::fs::read_to_string(&a[1]).unwrap() }); }
    else { e.send(Cmd::Load { url: Url::parse(&a[1]).unwrap(), post: None, referrer: None, allow_http: false }); }
    let mut last: Option<Arc<List>> = None;
    let (mut first, mut n) = (None, 0);
    let mut end: Option<Instant> = None; let linger: u64 = std::env::var("ASKA_LINGER").ok().and_then(|v| v.parse().ok()).unwrap_or(300);
    while t0.elapsed() < Duration::from_millis(20_000 + linger) && end.is_none_or(|e| Instant::now() < e) {
        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Ev::List(l)) => { n += 1; first.get_or_insert(t0.elapsed()); last = Some(l); }
            Ok(Ev::Done) => { end.get_or_insert(Instant::now() + Duration::from_millis(linger)); } // последние рисунки встроенных страниц
            Ok(Ev::Commit { url, title }) => println!("commit {url} «{title}» {:?}", t0.elapsed()),
            Ok(Ev::Failed { err, .. }) => { println!("FAILED {err}"); return; }
            Ok(Ev::Navigate { url, .. }) => { println!("redirect {url}"); e.send(Cmd::Load { url, post: None, referrer: None, allow_http: false }); }
            Ok(Ev::Crashed) => { println!("CRASHED"); std::process::exit(2); }
            Ok(Ev::Title(t)) => println!("title «{t}» {:?}", t0.elapsed()), Ok(Ev::Say(t)) => println!("say {t}"), Ok(Ev::Hist { url, .. }) => println!("hist {url}"),
            Ok(Ev::Download { url, .. }) => { println!("download {url}"); return; }
            _ => {}
        }
    }
    println!("память {} МБ", aska::js::vm::memory() >> 20);
    let Some(l) = last else { println!("no list"); return };
    println!("первый кадр {:?}, всего {:?}, перерисовок {n}, элементов {}, высота {}", first.unwrap(), t0.elapsed(), l.items.len(), l.h);
    let mut g = Gfx::new(None, w as u32, h as u32, 1.0).unwrap();
    for _ in 0..2 { g.begin(); g.list(&l, R::new(0.0, 0.0, w, h), sy, false); g.end(false).unwrap(); for (i, tw, th) in std::mem::take(&mut g.want) { if let Some(p) = i.decode(tw, th) { g.upload(i.id, &p); } } }
    g.save_png(&a[2]).unwrap();
}
