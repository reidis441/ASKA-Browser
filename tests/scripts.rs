//! Проверки JavaScript: язык и библиотека (tests/js/*.js), страница целиком (dom.html) и защита от зависаний.
use aska::engine::Key;
use aska::{engine::*, js::{bind::Host, lib::m, vm::*}, url::Url};
use std::{sync::{mpsc::*, Mutex}, time::*};

/// Эти же проверки tests/sandbox.rs повторяет в закрытом процессе
fn open(w: f32, h: f32, f: impl Fn(Ev) + Send + Sync + 'static) -> Engine { let o = Opts { dark: true, block: true, images: true, js: true, row: 0 }; if closed() { aska::jail::set_exe(env!("CARGO_BIN_EXE_aska").into()); Engine::closed(o, w, h, f) } else { Engine::start(o, w, h, f) } }
fn closed() -> bool { module_path!().starts_with("sandbox") }
fn html(url: Url, html: String) -> Cmd { if closed() { Cmd::Given { referrer: None, page: Page::Doc { url, status: 200, ctype: "text/html; charset=utf-8".into(), csp: vec![], body: html.into_bytes() } } } else { Cmd::Html { url, html } } }
fn deep<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T { std::thread::Builder::new().stack_size(64 << 20).spawn(f).unwrap().join().unwrap() }
#[test]
fn language() { run_language(false); }
/// То же, но дерево каждой функции выбрасывается и разбирается заново при первом вызове
#[test]
fn language_reparsed() { run_language(true); }
fn run_language(eager: bool) {
    deep(move || {
        aska::js::parse::eager(eager);
        let mut vm = Vm::new(Host::default()); let g = vm.global; m(&mut vm, g, "print", 1, |_, _, _| Ok(Value::Undef)); m(&mut vm, g, "gc", 0, |vm, _, _| { vm.gc(); Ok(Value::Undef) });
        for f in ["00-lang.js", "01-lib.js", "02-async.js"] { let s = std::fs::read_to_string(format!("{}/tests/js/{f}", env!("CARGO_MANIFEST_DIR"))).unwrap(); vm.limit(60_000); if let Err(e) = vm.eval(&s, f) { panic!("{f}: {}", vm.describe(&e)); } let bad = vm.run_jobs(); if let Some(e) = bad.first() { panic!("{f}: {}", vm.describe(e)); } }
    });
}
/// Открывает страницу и ждёт нужное событие
fn page(s: &str, sec: u64, mut stop: impl FnMut(&Engine, &Ev) -> bool) -> Vec<String> {
    let (tx, rx) = channel(); let tx = Mutex::new(tx); let e = open(1000.0, 700.0, move |v| { let _ = tx.lock().unwrap().send(v); });
    e.send(html(Url::parse("https://test.local/").unwrap(), s.into())); let t0 = Instant::now(); let mut log = vec![];
    while t0.elapsed() < Duration::from_secs(sec) { if let Ok(v) = rx.recv_timeout(Duration::from_millis(100)) { match &v { Ev::Title(t) => log.push(format!("title {t}")), Ev::Say(t) => log.push(format!("say {t}")), Ev::Crashed => panic!("поток движка упал"), Ev::Navigate { url, .. } => log.push(format!("nav {url}")), _ => {} } if stop(&e, &v) { return log; } } }
    panic!("не дождались; было: {log:?}");
}
fn titled(html: &str, want: &str) { titled_in(html, want, 15) }
fn titled_in(html: &str, want: &str, sec: u64) { let mut last = String::new(); let l = page(html, sec, |_, v| if let Ev::Title(t) = v { last = t.clone(); true } else { false }); assert!(last.starts_with(want), "{l:?}"); }
/// Страница проверяется с обоими видами переводов строк: сайты отдают и те и другие
#[test]
fn document() {
    let s = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/js/dom.html")).unwrap().replace("\r\n", "\n");
    titled(&s, "ГОТОВО"); titled(&s.replace('\n', "\r\n"), "ГОТОВО");
}
/// Версия 0.4: анимации, теневое дерево, холст, рамки, IndexedDB, фоновые скрипты, WebAssembly
#[test]
fn features() { let s = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/js/web.html")).unwrap(); titled_in(&s, "ГОТОВО", 50); }
#[test]
fn hover_restyles() {
    let mut sent = false; let l = page("<style>a{display:block;width:100px;height:50px}a:hover{width:300px}</style><body style='margin:0'><a id=a>x</a><script>setInterval(()=>{if(a.offsetWidth===300)document.title='наведено'},20)</script>", 10, |e, v| { match v { Ev::List(_) if !sent => { sent = true; e.send(Cmd::Mouse(Mouse::Move, 20.0, 15.0, 0, 0, 0)); } Ev::Title(_) => return true, _ => {} } false }); assert_eq!(l.last().unwrap(), "title наведено");
}
/// Карты: страница забирает себе нажатие и колесо, а от чего отказалась — прокручивает браузер
#[test]
fn page_takes_drag_and_wheel() {
    let mut step = 0; let mut seen = vec![]; page("<style>body{margin:0}</style><div id=m style='height:200px'></div><div style='height:3000px'></div><script>m.addEventListener('mousedown',e=>e.preventDefault());m.addEventListener('wheel',e=>{e.preventDefault();document.title='w'+e.deltaY})</script>", 10, |e, v| { match v {
        Ev::List(l) if step == 0 && l.grabbed(20.0, 15.0, 0.0) && !l.grabbed(20.0, 400.0, 0.0) => { step = 1; e.send(Cmd::Mouse(Mouse::Down, 20.0, 15.0, 0, 0, 1)); } Ev::Held => { seen.push("взято".into()); e.send(Cmd::Roll(20.0, 15.0, 0.0, 120.0, 0)); e.send(Cmd::Roll(20.0, 400.0, 0.0, 60.0, 0)); } Ev::Title(t) => seen.push(t.clone()), Ev::Roll(_, y) => { seen.push(format!("прокрутка {y}")); return seen.len() >= 3; } _ => {} } false });
    seen.sort(); assert_eq!(seen, ["w120", "взято", "прокрутка 0"]);
}
/// Страница ушла — её фоновые скрипты тоже; испорченный или бесконечный модуль не роняет вкладку
#[test]
fn endless_wasm_is_stopped() { let l = page("<script>const b=new Uint8Array([0,97,115,109,1,0,0,0,1,4,1,0x60,0,0,3,2,1,0,7,5,1,1,97,0,0,10,9,1,7,0,3,0x40,12,0,11,11]);new WebAssembly.Instance(new WebAssembly.Module(b)).exports.a()</script>", 25, |_, v| matches!(v, Ev::Say(_))); assert!(l[0].contains("слишком долго"), "{l:?}"); }
#[test]
fn endless_loop_is_stopped() { let l = page("<p>текст<script>while(true){}</script>", 25, |_, v| matches!(v, Ev::Say(_))); assert!(l[0].contains("слишком долго"), "{l:?}"); }
#[test]
fn leaving_does_not_wait_for_a_loop() {
    let t0 = Instant::now(); let mut sent = false; let two = "<title>два</title><script>document.title='готово'</script>".to_string();
    let (tx, rx) = channel(); let tx = Mutex::new(tx); let e = open(800.0, 600.0, move |v| { let _ = tx.lock().unwrap().send(v); });
    let u = Url::parse("https://test.local/").unwrap(); e.send(html(u.clone(), "<script>while(true){}</script>".into())); let mut ok = false;
    while t0.elapsed() < Duration::from_secs(8) { match rx.recv_timeout(Duration::from_millis(50)) { Ok(Ev::Title(t)) if t == "готово" => { ok = true; break; } _ => if !sent && t0.elapsed() > Duration::from_millis(300) { sent = true; e.send(html(u.clone(), two.clone())); } } }
    assert!(ok && t0.elapsed() < Duration::from_secs(3), "{:?}", t0.elapsed());
}
/// Уход в тот самый миг, когда страница только берётся в работу: просьба остановиться не теряется
#[test]
fn leaving_at_once_is_not_lost() {
    let (tx, rx) = channel(); let tx = Mutex::new(tx); let e = open(800.0, 600.0, move |v| { let _ = tx.lock().unwrap().send(v); }); let u = Url::parse("https://test.local/").unwrap();
    // Скрипту по правилам дают доработать до 500 мс, поэтому предел — на каждый переход, а не на все сразу
    for i in 0..12u64 { let t0 = Instant::now(); let mut ok = false; e.send(html(u.clone(), "<script>while(true){}</script>".into())); std::thread::sleep(Duration::from_micros(i * 700)); e.send(html(u.clone(), format!("<title>x</title><script>document.title='готово {i}'</script>"))); let want = format!("готово {i}"); while t0.elapsed() < Duration::from_secs(4) { if let Ok(Ev::Title(t)) = rx.recv_timeout(Duration::from_millis(50)) { if t == want { ok = true; break; } } } assert!(ok, "переход {i}: {:?}", t0.elapsed()); }
}
#[test]
fn bombs_do_not_crash() {
    titled("<script>let r=[];const t=f=>{try{f();r.push('нет')}catch(e){r.push(e.name)}};t(()=>{(function f(){f()})()});t(()=>{let s='x';while(1)s+=s});t(()=>{new Array(1e9).fill(0)});t(()=>{JSON.parse('['.repeat(1e6))});t(()=>{let a=[];a[0]=a;JSON.stringify(a)});t(()=>{let e=document.body;for(let i=0;i<3000;i++)e=e.appendChild(document.createElement('div'))});document.title=r.join()</script>", "RangeError,RangeError,RangeError,");
}
#[test]
fn policy_and_isolation() {
    titled("<meta http-equiv=content-security-policy content=\"script-src 'nonce-a'\"><script>document.title='плохо'</script><script nonce=a>let r='';try{eval('1')}catch(e){r=e.name}document.body.innerHTML='<img src=x onerror=\"document.title=1\"><script>document.title=2<\\/script>';setTimeout(()=>{document.title='хорошо '+r+' '+typeof require+typeof process},200)</script>", "хорошо EvalError undefinedundefined");
}
#[test]
fn input_reaches_the_page() {
    let mut step = 0; let text = "<body style='margin:0'><input id=i style='display:block;width:200px;height:30px'><a id=a href='/next' style='display:block;height:40px'>ссылка</a><script>let l=[];i.addEventListener('input',e=>{l.push('i:'+i.value+':'+e.data);document.title=l.join(' ')});i.onchange=()=>l.push('c');addEventListener('keydown',e=>{if(e.key==='x'){e.preventDefault();l.push('x!')}});a.onclick=()=>l.push('click')</script>";
    let l = page(text, 10, |e, v| { let press = |k: &str, vk: u16| { e.send(Cmd::Press { vk, key: k.into(), code: String::new(), m: 0, rep: false, act: None }); e.send(Cmd::Key(Key::Char(k.into()))); e.send(Cmd::Release { vk, key: k.into(), code: String::new(), m: 0 }); };
        match v { Ev::List(_) if step == 0 => { step = 1; e.send(Cmd::Mouse(Mouse::Down, 20.0, 15.0, 0, 0, 1)); e.send(Cmd::Mouse(Mouse::Up, 20.0, 15.0, 0, 0, 1)); } Ev::Focus(true) if step == 1 => { step = 2; press("x", 0x58); press("й", 0x51); } Ev::Title(_) if step == 2 => { step = 3; e.send(Cmd::Mouse(Mouse::Down, 20.0, 50.0, 0, 0, 1)); e.send(Cmd::Mouse(Mouse::Up, 20.0, 50.0, 0, 0, 1)); } Ev::Navigate { .. } => return true, _ => {} } false });
    assert_eq!(l, ["title x! i:й:й", "nav https://test.local/next"]);
}

/// Прокрутка колесом доходит до window: её слушают ленивые списки и липкие шапки
#[test]
fn wheel_scroll_reaches_window() {
    let mut sent = false; let text = "<body><div style='height:5000px'></div><script>addEventListener('scroll',()=>{document.title='y'+scrollY})</script>";
    let l = page(text, 10, |e, v| { match v { Ev::List(_) if !sent => { sent = true; e.send(Cmd::Scroll(700.0)); } Ev::Title(_) => return true, _ => {} } false });
    assert_eq!(l.last().map(|s| s.as_str()), Some("title y700"));
}

/// Видео с пометкой muted и со сценарием muted = true не издаёт ни звука, а играет
#[test]
fn muted_video_is_silent() {
    if !aska::mf::can(aska::mf::Codec::Vp9) || !aska::mf::can(aska::mf::Codec::Vp8) || !aska::mf::can(aska::mf::Codec::Opus) { println!("в этой Windows нет декодеров WebM, проверка пропущена"); return; }
    std::env::set_var("ASKA_TEST", "1"); let d = aska::js::bind::b64(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/media/c.webm")).unwrap());
    let s = format!("<video id=a muted autoplay></video><video id=b></video><script>const s='data:video/webm;base64,{d}';a.src=s;b.src=s;b.muted=true;b.play();b.volume=.5;let n=0;b.ontimeupdate=()=>{{if(b.currentTime>1&&a.currentTime>.5&&!n++)document.title='играет '+a.videoWidth+b.muted+b.volume+a.paused}}</script>");
    let h = || aska::sound::HEARD.load(std::sync::atomic::Ordering::Relaxed); let was = h(); titled(&s, "играет 320true0.5false"); assert_eq!(h(), was);
}

/// Кадр видео попадает на холст, и скрипт видит, как он меняется
#[test]
fn video_on_canvas() {
    if !aska::mf::can(aska::mf::Codec::Vp9) || !aska::mf::can(aska::mf::Codec::Opus) { println!("в этой Windows нет декодеров WebM, проверка пропущена"); return; }
    std::env::set_var("ASKA_TEST", "1"); let d = aska::js::bind::b64(&std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/media/c.webm")).unwrap());
    titled(&format!("<video id=a muted autoplay></video><canvas id=c width=80 height=60></canvas><script>const x=c.getContext('2d'),l=[];x.drawImage(a,0,0);const none=x.getImageData(5,5,1,1).data[3];a.src='data:video/webm;base64,{d}';const f=(t,m)=>{{x.drawImage(a,0,0,80,60);const p=x.getImageData(5,5,1,1).data;l.push(p[0]);if(a.currentTime>1){{x.clearRect(0,0,80,60);x.drawImage(a,0,0,a.videoWidth,a.videoHeight,40,0,40,60);const q=x.getImageData(0,0,80,1).data;document.title='кадры '+[none,p[3],l.at(-1)>l[0]+10,q[3*39],q[3+4*60],m.width]}}else a.requestVideoFrameCallback(f)}};a.requestVideoFrameCallback(f)</script>"), "кадры 0,255,true,0,255,320");
}

/// Менеджер паролей: страница получает только вход своего адреса, а отправленный вход замечается
#[test]
fn passwords_reach_only_their_site() {
    use aska::pass::Sign; let form = "<body><input id=q><form id=f><input id=u name=user><input id=p type=password><button id=b style='display:block;width:90px;height:30px'>ок</button></form><script>const w=()=>document.title=q.value+'/'+u.value+'/'+p.value;for(const x of [q,u,p])x.addEventListener('change',w);f.onsubmit=e=>{e.preventDefault();f.remove()}</script>";
    let fill = |s: &str, p: &str| Cmd::Fill { site: s.into(), node: None, user: "аня".into(), pass: p.into() };
    let (mut hit, mut shown) = (None, false);
    let l = page(form, 15, |e, v| { match v {
        Ev::List(l) => hit = l.hits.iter().find(|h| matches!(h.kind, aska::paint::HitKind::Node(_)) && !h.edit).map(|h| (h.r.x + 5.0, h.r.y + 5.0)),
        Ev::Sign(Sign::Here(true)) if !shown => { shown = true; for s in ["https://evil.test", "http://test.local", "https://test.local:444", "https://a.test.local"] { e.send(fill(s, "чужой")); } e.send(fill("https://test.local", "тайна")); }
        Ev::Title(t) if t.ends_with("тайна") => { let (x, y) = hit.unwrap(); e.send(Cmd::Mouse(Mouse::Down, x, y, 0, 0, 1)); e.send(Cmd::Mouse(Mouse::Up, x, y, 0, 0, 1)); }
        Ev::Sign(Sign::Sent(u, p)) => assert_eq!((u.as_str(), p.as_str()), ("аня", "тайна")),
        Ev::Sign(Sign::Here(false)) => return true, _ => {} } false });
    assert!(!l.iter().any(|s| s.contains("чужой")) && l.iter().any(|s| s == "title /аня/тайна"), "{l:?}"); assert!(shown);
}
/// Обработчик, добавленный во время события, ждёт следующего; тело запроса переживает копирование
#[test]
fn listeners_and_request_bodies() {
    titled("<script>(async()=>{let l=[];const t=new EventTarget();t.addEventListener('a',()=>{l.push(1);t.addEventListener('a',()=>l.push(2))},{once:true});t.dispatchEvent(new Event('a'));l.push('|');t.dispatchEvent(new Event('a'));const q=new Request('/x',{method:'POST',body:'тело'}),c=q.clone(),d=new Request(c);l.push(c.bodyUsed,q.bodyUsed,await d.text(),await q.text());const s=new Request('/x',{method:'POST',duplex:'half',body:new Blob(['поток']).stream()}),e=s.clone();l.push(await s.text(),await e.text());try{s.clone()}catch(x){l.push(x.name)}document.title=l.join()})()</script>", "1,|,2,true,false,тело,тело,поток,поток,TypeError");
}
/// Колонка с max-height сжимает прокручиваемое содержимое; картинка без адреса держит свои размеры; текст кнопки посередине
#[test]
fn flex_and_images_keep_size() {
    titled("<body style=margin:0><div id=d style='display:flex;flex-direction:column;max-height:200px;width:100px'><div style='height:20px;flex:none'></div><div id=c style='overflow:auto'><p style='height:500px;margin:0'></p></div></div><img id=i style='width:50px;height:40px'><img id=j><button id=b style='height:90px;padding:0;border:0'><i id=t>к</i></button><script>const r=t.getBoundingClientRect(),q=b.getBoundingClientRect();document.title=[d.offsetHeight,c.offsetHeight,c.scrollHeight,i.offsetWidth,i.offsetHeight,j.offsetWidth,Math.abs(r.y+r.height/2-q.y-45)<4].join()</script>", "200,180,500,50,40,0,true");
}

/// Раскладка, на которой спотыкались YouTube, eBay, Tagesschau и heise
#[test]
fn layout_of_real_sites() {
    titled("<style>body{margin:0;font:16px Arial}*{box-sizing:border-box}</style><div style='display:inline-flex'><i id=a style='width:12px;height:12px;display:flex'><b id=b style='width:24px;display:block'><svg viewBox='0 0 24 24' style='width:100%;height:100%;display:block'></svg></b></i>x</div><div style='width:150px'><svg id=c viewBox='0 0 300 60' style='display:block'></svg></div><div style='width:200px;line-height:10px'><span style='display:inline-block;height:20px;width:50px'></span><p id=d style='float:left;width:100%;margin:0'>z</p></div><div style='display:flex;clear:both'><div style='flex:1;height:44px'><input id=e style='height:100%'></div></div><div style='width:10px'><button id=f style='display:flex;padding:0;border:0;white-space:nowrap'>Длинная кнопка</button></div><div id=g></div><script>g.style.width='calc(100px - 2px';g.style.height='9px';const y=d.getBoundingClientRect().top-d.parentNode.getBoundingClientRect().top;document.title=[b.offsetWidth,c.getBoundingClientRect().width,c.getBoundingClientRect().height,y,e.offsetHeight,f.offsetWidth>60,g.offsetWidth,g.offsetHeight].join()</script>", "12,150,30,20,44,true,98,9");
}
/// Анимация удалённого элемента заканчивается уже после того, как он забыт: новые элементы от этого не страдают
#[test]
fn removed_elements_do_not_spoil_new_ones() {
    titled("<style>i{display:block;width:9px;height:9px;transition:opacity 50ms}</style><body><div id=p></div><script>const p=document.getElementById('p');p.innerHTML='<i></i>'.repeat(20);let once=0;p.addEventListener('transitionend',()=>{if(once++)return;p.textContent='';for(let i=0,a;i<200000;i++)a={i};setTimeout(()=>{let ok=0;for(let i=0;i<60;i++){const d=document.createElement('div');if(d.style&&d.setAttribute&&d instanceof HTMLDivElement)ok++}document.title='целых '+ok},50)});setTimeout(()=>{for(const x of p.children)x.style.opacity=0},100)</script>", "целых 60");
}
/// Поля, которые страница дописала поверх объекта Request, не меняют сам запрос
#[test]
fn small_web_apis() {
    titled("<script>(async()=>{const q=new Request('data:text/plain,свой');Object.defineProperty(q,'url',{get:()=>'https://nowhere.invalid/'});Object.defineProperty(q,'method',{get:()=>'POST'});const t=await (await fetch(q)).text();const d=new Date(2020,1,2);d.setYear(99);const n=document.body.animate([{opacity:0},{opacity:1}],1000);n.startTime=5;document.title=[t,q.url,d.getFullYear(),n.startTime,'track' in document.createElement('track')&&!!document.createElement('track').track,URL.canParse('https://a/'),URL.canParse('x'),URL.canParse.length].join()})()</script><body>", "свой,https://nowhere.invalid/,1999,5,true,true,false,1");
}

/// На странице без скриптов нажимается и сама надпись на кнопке, а не только её края
#[test]
fn button_text_is_the_button() {
    let mut sent = false; let l = page("<form action='/go'><input type=hidden name=a value=1><p><button style='padding:20px'><b>Отправить</b></button></form>", 10, |e, v| match v {
        Ev::List(l) if !sent => { sent = true; let i = l.items.iter().find_map(|i| match &i.it { aska::paint::Item::Text { r, .. } => Some((r.x + r.w / 2.0, r.y + r.h / 2.0)), _ => None }).unwrap(); match l.hits.iter().rev().find(|h| h.r.has(i.0, i.1)).unwrap().kind { aska::paint::HitKind::Node(n) => e.send(Cmd::Click(n)), ref k => panic!("{k:?}") } false }
        Ev::Navigate { .. } => true, _ => false });
    assert_eq!(l, ["nav https://test.local/go?a=1"]);
}

/// transform: масштаб, поворот, точка опоры, сдвиг абсолютного блока без left; очередь реакций своих элементов
#[test]
fn transforms_and_reactions() {
    titled(r#"<body style="margin:0"><style>div{position:absolute;width:100px;height:40px}p{margin:0;position:relative;width:300px;height:50px}</style><div style="left:20px;top:10px;transform:scaleX(.25);transform-origin:left"></div><div style="left:20px;top:60px;transform:scale(.5)"></div><div style="left:300px;top:60px;transform:rotate(90deg) scaleY(2);transform-origin:0 0"></div><div style="left:20px;top:200px;transform:translate(50%,10px) scale(2) translateX(10px)"></div><div style="left:300px;top:200px;transform:matrix(1,0,.5,1,0,0)"></div><p><div id=q style="position:absolute;transform:translateX(50px)"></div></p><script>
    const o = [...document.querySelectorAll('div')].map(e => { const r = e.getBoundingClientRect(); return [r.x, r.y, r.width, r.height].map(Math.round).join(); }); document.title = o.join(' ');</script>"#, "20,10,25,40 45,70,50,20 220,60,80,100 40,190,200,80 290,200,120,40 50,50,100,40");
    titled(r#"<body><script>const log = []; customElements.define('x-c', class extends HTMLElement { connectedCallback() { log.push('+'); } disconnectedCallback() { log.push('-'); } });
    customElements.define('x-p', class extends HTMLElement { connectedCallback() { log.push('P'); const f = document.createElement('div'); f.append(this.firstChild); this.append(f); } });
    const p = document.createElement('x-p'); p.append(document.createElement('x-c')); document.body.append(p); document.title = log.join('');</script>"#, "P+-+");
}
/// Надпись на <input type=submit> нажимает кнопку и на странице без скриптов
#[test]
fn input_label_is_the_button() {
    use aska::paint::HitKind; let mut sent = false; page("<form action=/ok><input type=submit value='Отклонить всё' style='width:200px;height:60px'></form>", 15, |e, v| match v { Ev::List(l) => { if !sent { let h = l.hits.iter().rev().find(|h| h.r.has(108.0, 38.0)).map(|h| h.kind.clone()); if let Some(HitKind::Node(n)) = h { sent = true; e.send(Cmd::Click(n)); } else { panic!("под курсором {h:?}"); } } false } Ev::Navigate { url, .. } => url.path == "/ok", _ => false });
}
/// Встроенные функции обязаны проходить проверки core-js: иначе сайты подменяют их своими, медленными
#[test]
fn builtins_are_standard() { titled(&format!("<body><script>{}</script>", include_str!("builtins.js")), "ВСЁ ВЕРНО"); }
/// MutationObserver: виды записей, вложенность, фильтр, прежнее значение, отписка
#[test]
fn observers() {
    titled(r#"<body><div id=a><p id=b x=1>т</p></div><div id=c></div><script>
    const o = [], see = n => l => o.push(n + ':' + l.map(r => r.type[0] + (r.attributeName ?? '') + (r.oldValue ?? '')).join()); const M = (n, t, q) => { const m = new MutationObserver(see(n)); m.observe(t, q); return m; };
    M(1, a, { childList: true }); M(2, a, { attributes: true, subtree: true, attributeFilter: ['x'], attributeOldValue: true }); M(3, a, { attributes: true, subtree: true }); M(4, c, { childList: true, subtree: true }); const d = M(5, document, { subtree: true, childList: true }); const e = M(6, a, { characterData: true, subtree: true });
    b.setAttribute('x', 2); b.setAttribute('y', 1); b.firstChild.data = 'q'; b.append('w'); a.append('z'); d.disconnect(); const t = e.takeRecords().length;
    setTimeout(() => { document.title = o.join(' ') + ' ' + t; }, 20);</script>"#, "1:c 2:ax1 3:ax,ay 1");
}
/// XML сохраняет регистр имён, пространства имён и сообщает об ошибке разбора; атрибуты — настоящие узлы
#[test]
fn xml_and_attributes() {
    titled(r#"<body><p id=q data-k=v>т</p><script>const D = new DOMParser(), x = D.parseFromString('<Root a="1"><m:Item xmlns:m="urn:m">т</m:Item></Root>', 'text/xml'), i = x.documentElement.firstChild, k = q.attributes[1];
    const has = (C, n) => !!Object.getOwnPropertyDescriptor(C.prototype, n)?.get;
    document.title = [x.documentElement.tagName, i.localName, i.prefix, i.namespaceURI, x.getElementsByTagName('m:Item').length, x.getElementsByTagName('m:item').length, D.parseFromString('<a><b></a>', 'text/xml').getElementsByTagName('parsererror').length > 0, k instanceof Attr, k.name, k.ownerElement === q, has(XMLHttpRequest, 'status'), has(Response, 'ok'), 'ontouchstart' in window].join(' ');</script>"#, "Root Item m urn:m 1 0 true true data-k true true true false");
}
/// Правила таблицы стилей: список живой и не пересоздаётся
#[test]
fn css_rules_are_live() {
    titled(r#"<style id=s>p{color:red}</style><p id=q>т</p><script>const t = s.sheet, l = t.cssRules, r = l[0]; t.insertRule('p{color:rgb(1,2,3)}', l.length); const c = getComputedStyle(q).color; t.deleteRule(1); document.title = [l === t.cssRules, l.length, l[0] === r, c].join(' ');</script>"#, "true 1 true rgb(1, 2, 3)");
}
/// Слои с равным z-index — в порядке документа, даже если узел создан раньше; область под курсором свежая сразу после правки
#[test]
fn layers_follow_the_document() {
    titled(r#"<body style="margin:0"><style>div{position:absolute;left:0;top:0;width:100px;height:100px}</style><script>const a = document.createElement('div'), b = document.createElement('div'); a.id = 'a'; b.id = 'b'; document.body.append(b, a);
    const at = () => document.elementFromPoint(50, 50).id; const x = at(); a.style.display = 'none'; const y = at(); b.style.pointerEvents = 'none'; document.title = [x, y, document.elementFromPoint(50, 50)?.localName].join(' ');</script>"#, "a b html");
}
/// all: unset вместе с display: revert не выпускает <head> и <script> на страницу
#[test]
fn revert_is_the_browser_sheet() {
    titled(r#"<style>*:where(:not(html)){all:unset;display:revert}h1{margin:0;margin-top:revert}</style><h1>т</h1><script>const d = e => getComputedStyle(e).display; document.title = [d(document.head), d(document.querySelector('script')), d(document.querySelector('h1')), parseFloat(getComputedStyle(document.querySelector('h1')).marginTop) > 5].join(' ');</script>"#, "none none block true");
}
/// Обещание import() переживает сборку мусора, пока модуль загружается
#[test]
fn import_survives_the_collector() {
    titled(r#"<body><script>import('https://127.0.0.1:1/no.js').then(() => document.title = 'загрузился', e => document.title = 'отказ ' + (e instanceof TypeError)); let q; for (let i = 0; i < 400000; i++) q = { i, a: [i] };</script>"#, "отказ true");
}
/// position:absolute внутри строчного position:relative отсчитывается от него, а не от всей страницы
#[test]
fn inline_is_a_containing_block() {
    titled(r#"<!doctype html><body style="margin:0;font:16px Arial"><style>.r{position:relative}.r::after{content:"";position:absolute;inset:0}</style><div style="position:relative;height:200px"><p style="margin:50px 0 0 40px">текст <span class=r id=s>ссылка</span> <span class=r id=t>a<b style="position:absolute;left:5px;top:100%" id=b>низ</b></span></p></div><script>const q = e => e.getBoundingClientRect(), a = q(s), c = q(t), d = q(b);
    document.title = [a.x > 60, a.width < 70, a.height < 30, d.x === c.x + 5, Math.abs(d.y - c.bottom) < 1, document.elementFromPoint(300, 150).localName].join(' ');</script>"#, "true true true true true div");
}

/// WebGL 1 и 2: глубина, трафарет, смешивание, текстуры, рисование в текстуру, шейдеры
#[test]
fn webgl() { titled_in(&std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/js/gl.html")).unwrap(), "ГОТОВО", 40); }
/// Правка прямо на странице: диапазоны, выделение, ввод, абзацы
#[test]
fn editing() { titled(include_str!("js/edit.html"), "ГОТОВО"); }
/// То же руками: щелчок, печать, клавиши, вставка, копирование. Ссылка под накрывшим её меню не нажимается
#[test]
fn typing_on_the_page() {
    let h = r#"<!doctype html><title>-</title><style>body{margin:0;font:20px Arial}p{margin:0}#e{position:absolute;left:20px;top:20px;width:400px;height:100px;white-space:pre-wrap}</style><div id=e contenteditable><p>раз два</p></div><a href="/no" style="position:absolute;left:20px;top:200px;width:200px;height:40px">ссылка</a><div style="position:absolute;left:10px;top:190px;width:300px;height:60px;background:#fff"></div>
<script>const e=document.getElementById('e');e.addEventListener('paste',x=>{if(x.clipboardData.getData('text/plain')==='стоп')x.preventDefault()});e.addEventListener('input',()=>document.title=e.innerHTML)</script>"#;
    let mut step = 0; let mut under = None; let key = |k: Key, vk: u16, n: &str, m: u8| Cmd::Press { vk, key: n.into(), code: n.into(), m, rep: false, act: Some(k) };
    page(h, 20, |e, v| match v {
        Ev::List(l) if step == 0 => { under = l.hits.iter().rev().find(|h| h.r.has(60.0, 220.0)).map(|h| matches!(h.kind, aska::paint::HitKind::Cover)); step = 1; for k in [Mouse::Down, Mouse::Up] { e.send(Cmd::Mouse(k, 300.0, 30.0, 0, 0, 1)); } e.send(Cmd::Key(Key::Char("!".into()))); false }
        Ev::Title(t) if step == 1 && t == "<p>раз два!</p>" => { step = 2; e.send(key(Key::Enter, 13, "Enter", 0)); e.send(Cmd::Key(Key::Char("я".into()))); false }
        Ev::Title(t) if step == 2 && t == "<p>раз два!</p><p>я</p>" => { step = 3; e.send(key(Key::Up, 38, "ArrowUp", 0)); e.send(key(Key::Home, 36, "Home", 0)); e.send(key(Key::Right, 39, "ArrowRight", 3)); e.send(Cmd::Key(Key::Copy(true))); false }
        Ev::Copy(s) if step == 3 => { assert_eq!(s, "раз "); step = 4; e.send(Cmd::Key(Key::Paste("стоп".into()))); e.send(Cmd::Key(Key::Paste("а\nб".into()))); false }
        Ev::Title(t) if step == 4 && t == "<p>а</p><p>бдва!</p><p>я</p>" => true, _ => false });
    assert_eq!(under, Some(true));
}
/// Вид страницы: правила с ::backdrop, пропорции в строке, фон с отрицательным z-index, :dir()
#[test]
fn looks_right() { titled(include_str!("js/look.html"), "ГОТОВО"); }
