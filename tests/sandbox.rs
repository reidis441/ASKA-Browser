//! Закрытый процесс вкладки: чего он не может и что обязан уметь. Запускается настоящий aska.exe.
use aska::jail;
#[path = "scripts.rs"]
#[allow(clippy::duplicate_mod)]
mod scripts;
use aska::{engine::*, host, url::Url};
use std::{io::*, net::TcpListener, sync::{mpsc::*, Mutex}, time::*};


fn exe() { jail::set_exe(env!("CARGO_BIN_EXE_aska").into()); }

#[test]
fn jail_is_closed() {
    exe();
    let dir = std::env::temp_dir().join(format!("aska-jail-{}", std::process::id())); std::fs::create_dir_all(&dir).unwrap(); let file = dir.join("secret.txt"); std::fs::write(&file, "тайна").unwrap();
    let net = std::net::TcpListener::bind("127.0.0.1:0").unwrap(); let port = net.local_addr().unwrap().port();
    let (_j, tx, rx) = jail::spawn("--probe").expect("закрытый процесс не запустился");
    let q = format!("{}\n{}\n{port}", file.display(), std::process::id()); assert!(tx.write(&(q.len() as u32).to_le_bytes()) && tx.write(q.as_bytes()));
    let mut n = [0u8; 4]; assert!(rx.read(&mut n), "процесс не ответил"); let mut b = vec![0u8; u32::from_le_bytes(n) as usize]; assert!(rx.read(&mut b));
    let s = String::from_utf8(b).unwrap(); let left = dir.join("aska-probe.txt").exists(); let _ = std::fs::remove_dir_all(&dir); println!("{s}");
    // Декодеры есть не в каждой Windows (в серверной нет VP8 и VP9): в клетке должно работать то же, что и снаружи
    use aska::mf::{can, Codec::*}; let want = |n: &str| match n { "+видео" => can(H264), "+звук" => can(Aac) && can(Mp3), "+vp8" => can(Vp8), "+vp9" => can(Vp9), "+opus" => can(Opus), _ => n.starts_with('+') };
    let bad: Vec<&str> = s.lines().filter(|l| { let (n, v) = l.rsplit_once(' ').unwrap(); want(n) != (v == "true") }).collect();
    assert!(bad.is_empty() && !left, "{bad:?}"); assert_eq!(s.lines().count(), 17);
}

/// Маленький сервер: путь → страница; /echo возвращает присланные cookies
fn serve(pages: &'static [(&'static str, &'static str)]) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap(); let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || for s in l.incoming().flatten() { if OFF.lock().unwrap().contains(&port) { return; } std::thread::spawn(move || {
        let mut s = s; let mut b = vec![]; let mut t = [0u8; 4096]; while !b.windows(4).any(|w| w == b"\r\n\r\n") { match s.read(&mut t) { Ok(n) if n > 0 => b.extend_from_slice(&t[..n]), _ => return } }
        let q = String::from_utf8_lossy(&b).into_owned(); let path = q.split(' ').nth(1).unwrap_or("/"); let cookie = q.lines().find_map(|l| l.strip_prefix("Cookie: ")).unwrap_or("нет");
        let body = if path == "/echo" { cookie.to_string() } else { pages.iter().find(|p| p.0 == path).map(|p| p.1.replace("PORT", &port.to_string())).unwrap_or_default() };
        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {}; charset=utf-8\r\nSet-Cookie: http=1; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", if path.ends_with(".js") { "text/javascript" } else if path.ends_with(".css") { "text/css" } else { "text/html" }, body.len()).as_bytes());
    }); }); port
}
/// Серверы, которых больше нет
static OFF: Mutex<Vec<u16>> = Mutex::new(vec![]);
fn off(port: u16) { OFF.lock().unwrap().push(port); let _ = std::net::TcpStream::connect(("127.0.0.1", port)); std::thread::sleep(Duration::from_millis(100)); }
struct Tab { e: Engine, rx: Receiver<Ev> }
fn tab() -> Tab { exe(); let (tx, rx) = channel(); let tx = Mutex::new(tx); Tab { e: Engine::closed(Opts { dark: false, block: true, images: true, js: true, row: 0 }, 800.0, 600.0, move |v| { let _ = tx.lock().unwrap().send(v); }), rx } }
impl Tab {
    fn go(&self, u: &str) { self.e.send(Cmd::Load { url: Url::parse(u).unwrap(), post: None, referrer: None, allow_http: false }); }
    fn wait<T>(&self, what: &str, mut f: impl FnMut(Ev) -> Option<T>) -> T { let t = Instant::now(); while t.elapsed() < Duration::from_secs(20) { if let Ok(e) = self.rx.recv_timeout(Duration::from_millis(100)) { if let Some(x) = f(e) { return x; } } } panic!("не дождались: {what}") }
    fn title(&self, want: &str) { let mut l = vec![]; let t = Instant::now(); while t.elapsed() < Duration::from_secs(20) { if let Ok(Ev::Title(s)) = self.rx.recv_timeout(Duration::from_millis(100)) { if s == want { return; } l.push(s); } } panic!("ждали «{want}», было {l:?}"); }
}

/// Cookies, хранилища и сеть работают через главный процесс; рамка чужого сайта чужих cookies не видит
#[test]
fn data_goes_through_the_main_process() {
    let port = serve(&[("/", "<script>document.cookie='a=1';localStorage.k='v1';(async()=>{const r=await(await fetch('/echo')).text();const q=indexedDB.open('d',1);q.onupgradeneeded=()=>q.result.createObjectStore('s');q.onsuccess=()=>{const t=q.result.transaction('s','readwrite').objectStore('s');t.put('из базы',1);const g=t.get(1);g.onsuccess=()=>{const f=document.createElement('iframe');f.src='http://127.0.0.1:PORT/frame';onmessage=e=>document.title=[document.cookie,r,g.result,e.data].join('|');document.body.append(f)}}})()</script>"),
        ("/frame", "<script>fetch('/echo').then(r=>r.text()).then(t=>parent.postMessage('рамка '+(document.cookie||'пусто')+' '+t,'*'))</script>"),
        ("/two", "<script>document.title=localStorage.k;addEventListener('click',()=>document.title='снова '+localStorage.k)</script>"), ("/three", "<script>localStorage.k='v2';document.title='записано'</script>")]);
    let a = tab(); a.go(&format!("http://localhost:{port}/")); a.title("a=1|http=1; a=1|из базы|рамка пусто нет");
    // Вторая вкладка — другой процесс, а данные те же; изменение из третьей видно сразу
    let b = tab(); b.go(&format!("http://localhost:{port}/two")); b.title("v1"); let c = tab(); c.go(&format!("http://localhost:{port}/three")); c.title("записано"); std::thread::sleep(Duration::from_millis(200));
    b.e.send(Cmd::Mouse(Mouse::Down, 9.0, 9.0, 0, 0, 1)); b.e.send(Cmd::Mouse(Mouse::Up, 9.0, 9.0, 0, 0, 1)); b.title("снова v2");
}
/// Другой сайт — другой процесс; упавший процесс не уносит с собой браузер, вкладка открывается снова
#[test]
fn site_change_and_crash() {
    let port = serve(&[("/", "<title>один</title><p>раз"), ("/b", "<title>два</title><p>два"), ("/self", "<title>сам</title><p>x")]);
    let t = tab(); let (one, two) = (format!("http://localhost:{port}"), format!("http://127.0.0.1:{port}")); let shown = |w: &str| t.wait(w, |e| if let Ev::Commit { title, .. } = e { (title == w).then_some(()) } else { None });
    t.go(&one); shown("один"); let a = t.e.pid().unwrap(); t.go(&format!("{one}/b")); shown("два"); assert_eq!(t.e.pid(), Some(a), "тот же сайт — тот же процесс");
    t.go(&format!("{two}/self")); shown("сам"); let b = t.e.pid().unwrap(); assert_ne!(a, b); assert!(host::pids().contains(&b)); let dead = |p: u32| (0..50).any(|_| { std::thread::sleep(Duration::from_millis(40)); !alive(p) }); assert!(dead(a), "прежний процесс остался");
    kill(b); t.wait("сбой", |e| matches!(e, Ev::Crashed).then_some(())); assert_eq!(t.e.pid(), None);
    t.go(&format!("{one}/")); shown("один"); let c = t.e.pid().unwrap(); drop(t); assert!(dead(c), "закрытая вкладка оставила процесс");
}
fn open(p: u32, a: windows::Win32::System::Threading::PROCESS_ACCESS_RIGHTS) -> Option<jail::Hd> { unsafe { windows::Win32::System::Threading::OpenProcess(a, false, p).ok().map(jail::Hd) } }
fn alive(p: u32) -> bool { use windows::Win32::System::Threading::*; open(p, PROCESS_SYNCHRONIZE).is_some_and(|h| unsafe { WaitForSingleObject(h.0, 0) } == windows::Win32::Foundation::WAIT_TIMEOUT) }
fn kill(p: u32) { use windows::Win32::System::Threading::*; let h = open(p, PROCESS_TERMINATE).unwrap(); unsafe { TerminateProcess(h.0, 9).unwrap(); } }

/// Встроенная страница чужого сайта живёт в своём процессе: видна, отвечает на щелчки и клавиши, переходит по ссылкам, говорит со страницей вокруг,
/// вкладывает в себя другие, а её сбой не трогает остальных
#[test]
fn foreign_frames_have_their_own_process() {
    let port = serve(&[
        ("/", "<body style='margin:0'><title>вокруг</title><iframe id=f src='http://127.0.0.1:PORT/in?тайна' style='width:300px;height:200px;border:0'></iframe><script>const l=[];let n=0;onload=()=>l.push('загружено');onmessage=e=>{l.push(e.data+(e.origin.includes('127.0.0.1')?'':' '+e.origin)+(e.source===f.contentWindow));document.title=l.join('|');if(e.data==='готов')f.contentWindow.postMessage('привет','http://127.0.0.1:PORT');if(e.data==='готов')f.contentWindow.postMessage('чужому','https://bank.example')}</script>"),
        ("/in?%D1%82%D0%B0%D0%B9%D0%BD%D0%B0", "<body style='margin:0;height:900px'><input id=i style='position:absolute;left:0;top:0;width:100px;height:30px;border:0;padding:0'><a href=/next style='position:absolute;left:0;top:50px;width:100px;height:30px;background:#123456'>дальше</a><script>const say=t=>parent.postMessage(t,'*');onmessage=e=>say('получил '+e.data+' от '+e.origin.replace(/:\\d+$/,''));i.oninput=()=>say('ввод '+i.value);onscroll=()=>say('прокрутка');say('готов');say(document.referrer.replace(/:\\d+/,'')+' '+location.ancestorOrigins?.length)</script>"),
        ("/next", "<body style='margin:0;background:#654321'><iframe src='http://localhost:PORT/deep' style='width:100px;height:100px;border:0'></iframe><script>onmessage=e=>parent.postMessage('через '+e.data,'*')</script>"),
        ("/deep", "<body style='background:#00ff00'><script>parent.postMessage('глубина','*');top.postMessage('сразу вверх','*')</script>")]);
    let t = tab(); t.go(&format!("http://localhost:{port}/")); let seen = std::cell::RefCell::new(vec![]); let list = std::cell::RefCell::new(None);
    let has = |what: &str| t.wait(what, |e| { match e { Ev::Title(s) => seen.borrow_mut().push(s), Ev::List(l) => *list.borrow_mut() = Some(l), _ => {} } seen.borrow().last().is_some_and(|s| s.contains(what)).then_some(()) });
    has("готовtrue"); has("получил привет от http://localhosttrue"); has("http://localhost/ "); let main = t.e.pid().unwrap(); assert!(!seen.borrow().iter().any(|s| s.contains("чужому")));
    // Рисунок рамки приходит в общем списке, хотя страница вокруг его не видела
    fn paints(l: &aska::paint::List, c: u32) -> bool { l.items.iter().any(|i| match &i.it { aska::paint::Item::Rect { c: x, .. } => *x >> 8 == c, aska::paint::Item::Frame { list, .. } => list.bg >> 8 == c || paints(list, c), _ => false }) }
    let drawn = |c: u32| { if list.borrow().as_ref().is_some_and(|l| paints(l, c)) { return; } t.wait("рисунок", |e| { match e { Ev::Title(s) => seen.borrow_mut().push(s), Ev::List(l) => { let y = paints(&l, c); *list.borrow_mut() = Some(l); if y { return Some(()); } } _ => {} } None }) };
    drawn(0x123456); let click = |x, y| { t.e.send(Cmd::Mouse(Mouse::Down, x, y, 0, 0, 1)); t.e.send(Cmd::Mouse(Mouse::Up, x, y, 0, 0, 1)); };
    click(20.0, 10.0); t.wait("поле с курсором", |e| matches!(e, Ev::Focus(true)).then_some(())); for c in "да".chars() { t.e.send(Cmd::Key(Key::Char(c.into()))); } has("ввод даtrue");
    let n = list.borrow().as_ref().unwrap().frames[0].0; t.e.send(Cmd::Mouse(Mouse::Move, 150.0, 150.0, 0, 0, 0)); t.e.send(Cmd::Wheel(n, 0.0, 200.0)); has("прокрутка"); t.e.send(Cmd::Wheel(n, 0.0, -400.0)); std::thread::sleep(Duration::from_millis(700));
    click(20.0, 60.0); has("через глубина"); has("сразу вверх http://localhost"); drawn(0x654321); drawn(0x00ff00);
    let mine: Vec<u32> = kids_of(&host::pids(), main); assert!(mine.len() >= 2, "процессов рамок {mine:?}");
    // Сбой рамки — пустое место на странице, а не сбой вкладки
    kill(mine[0]); let s = Instant::now(); while s.elapsed() < Duration::from_millis(700) { if let Ok(Ev::Crashed) = t.rx.recv_timeout(Duration::from_millis(50)) { panic!("сбой рамки уронил вкладку"); } } assert_eq!(t.e.pid(), Some(main)); assert!(alive(main)); drop(t); assert!((0..50).any(|_| { std::thread::sleep(Duration::from_millis(40)); mine.iter().all(|p| !alive(*p)) }), "рамки пережили вкладку");
}
/// Процессы, запущенные вслед за главным этой вкладки: тесты идут рядом, и чужие вкладки в счёт не берутся
fn kids_of(all: &[u32], main: u32) -> Vec<u32> { let i = all.iter().position(|p| *p == main).unwrap(); let own = host::family(main); all[i + 1..].iter().copied().filter(|p| own.contains(p)).collect() }
/// Service Worker: установка, запросы страницы через него, хранилище ответов, сообщения, обновление со следующим открытием и страница без сети
#[test]
fn service_worker() {
    let port = serve(&[
        ("/", "<body><script>const l=[];const add=s=>{l.push(s)};addEventListener('unhandledrejection',e=>document.title='сбой: '+e.reason);(async()=>{
            const S=navigator.serviceWorker;add('контроль '+(S.controller===null));const won=new Promise(f=>S.addEventListener('controllerchange',f,{once:true}));const r=await S.register('/sw.js');add(r.scope===location.origin+'/');add(await S.ready===r);await won;add(S.controller===r.active&&r.active.scriptURL.endsWith('/sw.js'));
            const a=await fetch('/api?x=1',{method:'POST',body:'тело',headers:{'x-a':'б'.length+''}});add(await a.text()+a.status+a.headers.get('x-sw'));add(await(await fetch('/pass')).text());add(await fetch('/fail').catch(e=>e.name));
            const x=new XMLHttpRequest;x.open('GET','/api');await new Promise(f=>{x.onload=f;x.send()});add(x.responseText);
            const c=new MessageChannel,p=new Promise(f=>c.port1.onmessage=e=>f(e.data));S.controller.postMessage({hi:1},[c.port2]);add(await p);const q=new Promise(f=>S.onmessage=e=>f(e.data+(e.source===S.controller)));S.controller.postMessage('клиенты');add(await q);
            const k=await caches.open('мой');await k.put('/a?1',new Response('один',{headers:{'x-b':'2',vary:'accept'}}));await k.put('/a?2',new Response(new Uint8Array([1,2,255])));add((await k.keys()).map(r=>r.url.slice(location.origin.length)).join());const m=await k.match('/a?1');add(await m.text()+m.headers.get('x-b'));add([...new Uint8Array(await(await caches.match('/a?2')).arrayBuffer())].join());add(await k.match('/a')===undefined);add((await k.matchAll('/a',{ignoreSearch:true})).length);add(await k.delete('/a?1'));add((await k.keys()).length);add((await caches.keys()).join());add(await caches.delete('мой'));add(await caches.has('мой'));add(await k.put('/a',new Response(null,{status:206})).catch(e=>e.name));add(await S.register('https://example.com/sw.js').catch(e=>e.name));add(await S.register('/x/sw.js',{scope:'/'}).catch(e=>e.name));add(await S.register('/pass').catch(e=>e.name));add((await indexedDB.databases()).length);
            document.title=l.join('|')})()</script>"),
        ("/sw.js", "importScripts('/lib.js');addEventListener('install',e=>{skipWaiting();e.waitUntil(caches.open('v1').then(c=>c.addAll(['/off','/off.js','/off.css'])))});addEventListener('activate',e=>e.waitUntil(clients.claim()));onmessage=e=>{if(e.data==='клиенты')e.waitUntil(clients.matchAll().then(l=>l[0].postMessage('всего '+l.length+l[0].type)));else e.ports[0].postMessage('ответ '+e.data.hi+LIB+(typeof window)+(typeof XMLHttpRequest)+(self instanceof ServiceWorkerGlobalScope))};
            addEventListener('fetch',e=>{const u=new URL(e.request.url);if(u.pathname==='/api')e.respondWith((async()=>new Response(e.request.method+(await e.request.text())+u.search+(e.request.headers.get('x-a')??''),{status:201,headers:{'x-sw':'да'}}))());else if(u.pathname==='/fail')e.respondWith(Promise.reject(new Error('нет')));else if(e.request.mode==='navigate')e.respondWith(fetch(e.request).catch(()=>caches.match('/off')));else if(/off/.test(u.pathname))e.respondWith(caches.match(e.request))})"),
        ("/lib.js", "self.LIB=' lib '"), ("/pass", "мимо"), ("/x/sw.js", ""), ("/off", "<link rel=stylesheet href=/off.css><body><p id=p>x</p><script src=/off.js></script>"), ("/off.css", "#p{width:123px}"), ("/off.js", "onload=()=>document.title='без сети '+location.pathname+' '+p.offsetWidth+' '+!!navigator.serviceWorker.controller")]);
    let t = tab(); t.go(&format!("http://127.0.0.1:{port}/")); t.title("контроль true|true|true|true|POSTтело?x=11201да|мимо|TypeError|GET|ответ 1 lib undefinedundefinedtrue|всего 1windowtrue|/a?1,/a?2|один2|1,2,255|true|2|true|1|v1,мой|true|false|TypeError|SecurityError|SecurityError|SecurityError|0");
    // Та же вкладка и новая: сервера больше нет, страницу отдаёт скрипт сайта
    off(port); t.go(&format!("http://127.0.0.1:{port}/глубже/")); t.title("без сети /%D0%B3%D0%BB%D1%83%D0%B1%D0%B6%D0%B5/ 123 true"); let n = tab(); n.go(&format!("http://127.0.0.1:{port}/новая")); n.title("без сети /%D0%BD%D0%BE%D0%B2%D0%B0%D1%8F 123 true");
    // У другого источника такого скрипта нет, и ошибка остаётся ошибкой
    n.go(&format!("http://localhost:{port}/")); n.wait("ошибка сети", |e| matches!(e, Ev::Failed { .. }).then_some(()));
}
/// Чужое видео показать можно, а прочитать с холста — только с разрешения его сервера
#[test]
fn foreign_video_stays_unreadable() {
    let serve = || { let l = TcpListener::bind("127.0.0.1:0").unwrap(); let port = l.local_addr().unwrap().port(); std::thread::spawn(move || for mut s in l.incoming().flatten() { std::thread::spawn(move || {
        let mut b = vec![]; let mut t = [0u8; 4096]; while !b.windows(4).any(|w| w == b"\r\n\r\n") { match s.read(&mut t) { Ok(n) if n > 0 => b.extend_from_slice(&t[..n]), _ => return } } let q = String::from_utf8_lossy(&b).into_owned(); let path = q.split(' ').nth(1).unwrap_or("/");
        let film = path.starts_with("/a.mp4"); let body: Vec<u8> = if film { std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/media/a.mp4")).unwrap() } else { PAGE.replace("OTHER", path.trim_start_matches('/')).into_bytes() };
        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: {}\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n", if film { "video/mp4" } else { "text/html; charset=utf-8" }, if path.ends_with("?ok") { "Access-Control-Allow-Origin: *\r\n" } else { "" }, body.len()).as_bytes()); let _ = s.write_all(&body);
    }); }); port };
    const PAGE: &str = "<body><script>const go=(u,x)=>new Promise(f=>{const v=document.createElement('video');v.muted=true;if(x)v.crossOrigin='anonymous';let n=0;const look=()=>{const c=document.createElement('canvas'),g=c.getContext('2d');g.drawImage(v,0,0);try{const a=g.getImageData(9,9,1,1).data[3];if(a||n++>40)f(a+'');else setTimeout(look,200)}catch(e){f(e.name)}};v.onloadeddata=()=>setTimeout(look,300);v.onerror=()=>f('ошибка');v.src=u;document.body.append(v)});(async()=>{const o='http://127.0.0.1:OTHER/a.mp4';document.title=(await Promise.all([go('/a.mp4'),go(o),go(o,1),go(o+'?ok',1),go(o+'?ok')])).join('|')})()</script>";
    let (a, b) = (serve(), serve()); let t = tab(); t.go(&format!("http://localhost:{a}/{b}")); t.title("255|SecurityError|ошибка|255|SecurityError");
}
