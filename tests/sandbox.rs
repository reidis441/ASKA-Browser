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
    std::thread::spawn(move || for s in l.incoming().flatten() { std::thread::spawn(move || {
        let mut s = s; let mut b = vec![]; let mut t = [0u8; 4096]; while !b.windows(4).any(|w| w == b"\r\n\r\n") { match s.read(&mut t) { Ok(n) if n > 0 => b.extend_from_slice(&t[..n]), _ => return } }
        let q = String::from_utf8_lossy(&b).into_owned(); let path = q.split(' ').nth(1).unwrap_or("/"); let cookie = q.lines().find_map(|l| l.strip_prefix("Cookie: ")).unwrap_or("нет");
        let body = if path == "/echo" { cookie.to_string() } else { pages.iter().find(|p| p.0 == path).map(|p| p.1.replace("PORT", &port.to_string())).unwrap_or_default() };
        let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nSet-Cookie: http=1; HttpOnly\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes());
    }); }); port
}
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
