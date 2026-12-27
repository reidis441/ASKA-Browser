//! Онлайн-установщик ASKA: скачивает последний выпуск с GitHub, сверяет SHA-256 и ставит для текущего пользователя,
//! без прав администратора. Удаление (aska-browser.exe --uninstall) — то же окно, но внутри самого браузера.
use crate::{art::Art, gfx::*, net, paint::R, text::FontKey, ui::*, update};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Dwm::*, Gdi::*};
use windows::Win32::System::{Com::*, LibraryLoader::*, Registry::*, Threading::*};
use windows::Win32::UI::{HiDpi::*, Shell::*, WindowsAndMessaging::*};

/// Проверочная сборка живёт под другим именем и не задевает настоящую установку
const NAME: &str = if cfg!(feature = "mock") { "ASKA-Test" } else { "ASKA" };
const CLASS: PCWSTR = if cfg!(feature = "mock") { w!("AskaSetupTest") } else { w!("AskaSetup") };
/// Имя установленной программы. Не aska.exe: по пути ASKA\aska.exe Discord узнаёт одноимённую игру из Steam.
pub const EXE: &str = "aska-browser.exe";
/// Файлы прежних версий
const OLD: [&str; 6] = ["aska.exe", "ASKA-Setup.exe", "aska.old.exe", "aska.new.exe", "aska.new.exe.part", "aska-browser.old.exe"];
type Res<T> = std::result::Result<T, String>;

#[derive(Clone, PartialEq)]
enum St { Ready, Load(u64, u64), Done(String), Fail(String), AskDel, Deleting, Deleted }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Hot { None, Go, Exit, Dir, Check, Min, Close }

// ---------- Установка ----------
fn known(id: &GUID) -> Option<PathBuf> { unsafe { let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s.map(Into::into) } }
fn default_dir() -> PathBuf { known(&FOLDERID_UserProgramFiles).or_else(|| std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Programs"))).unwrap_or_else(|| "C:\\".into()).join(NAME) }
fn reg(path: &str, name: Option<&str>, v: &str) -> Res<()> { let w: Vec<u16> = v.encode_utf16().chain([0]).collect(); let n = name.map(HSTRING::from); unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(path), n.as_ref().map(|n| PCWSTR(n.as_ptr())).unwrap_or(PCWSTR::null()), REG_SZ.0, Some(w.as_ptr() as _), w.len() as u32 * 2) }.ok().map_err(|e| e.message()) }
fn reg_num(path: &str, name: &str, v: u32) { unsafe { let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(path), &HSTRING::from(name), REG_DWORD.0, Some(&v as *const _ as _), 4); } }
/// Номер сборки Windows
pub fn windows() -> String { let mut b = [0u16; 64]; let mut n = 128u32; unsafe { if RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"), w!("CurrentBuild"), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)).is_err() { return "?".into(); } } String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)]) }
fn reg_get(path: &str, name: &str) -> Option<String> { let mut b = [0u16; 1024]; let mut n = 2048u32; unsafe { RegGetValueW(HKEY_CURRENT_USER, &HSTRING::from(path), &HSTRING::from(name), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr() as _), Some(&mut n)) }.ok().ok()?; Some(String::from_utf16_lossy(&b[..(n as usize / 2).saturating_sub(1)])) }
fn un_key() -> String { format!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{NAME}") }
fn links() -> [Option<PathBuf>; 2] { [known(&FOLDERID_Programs), known(&FOLDERID_Desktop)].map(|p| p.map(|p| p.join(format!("{NAME}.lnk")))) }
unsafe fn shortcut(to: &Path, at: &Path) -> Result<()> {
    let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    l.SetPath(&HSTRING::from(to.as_os_str()))?; l.SetDescription(w!("Браузер ASKA"))?;
    if let Some(d) = to.parent() { l.SetWorkingDirectory(&HSTRING::from(d.as_os_str()))?; }
    l.cast::<IPersistFile>()?.Save(&HSTRING::from(at.as_os_str()), true)
}
fn install(dir: &Path, desk: bool, st: &Mutex<St>) -> Res<String> {
    let rel = update::latest()?;
    *st.lock().unwrap() = St::Load(0, rel.size);
    std::fs::create_dir_all(dir).map_err(|e| format!("Не удалось создать папку: {e}"))?;
    let (exe, new, old) = (dir.join(EXE), dir.join("aska.new.exe"), dir.join("aska.old.exe"));
    update::fetch(&rel, &new, |a, b| *st.lock().unwrap() = St::Load(a, b))?;
    // Работающую программу Windows не даёт удалить, но даёт переименовать
    let _ = std::fs::remove_file(&old);
    let had = exe.exists(); if had { std::fs::rename(&exe, &old).map_err(|e| format!("Не удалось заменить прежнюю версию: {e}"))?; }
    if let Err(e) = std::fs::rename(&new, &exe) { if had { let _ = std::fs::rename(&old, &exe); } return Err(format!("Не удалось записать программу: {e}")); }
    let _ = std::fs::remove_file(&old);
    register(dir, &rel.version, rel.size, Some(desk))?;
    // Установка поверх 0.1.0: прежняя программа под старым именем больше не нужна
    for f in &OLD[..2] { let p = dir.join(f); if p != update::exe() { let _ = std::fs::remove_file(p); } }
    Ok(rel.version)
}
/// Ярлыки, запись в списке программ и регистрация браузера. desk: None — обновить ярлык на рабочем столе, только если он есть.
fn register(dir: &Path, version: &str, size: u64, desk: Option<bool>) -> Res<()> {
    let exe = dir.join(EXE);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        for (i, l) in links().into_iter().enumerate() { if let Some(l) = l.filter(|p| i == 0 || desk.unwrap_or_else(|| p.exists())) { let _ = shortcut(&exe, &l); } }
    }
    let (e, k) = (exe.display().to_string(), un_key());
    for (n, v) in [("DisplayName", NAME.to_string()), ("DisplayVersion", version.to_string()), ("DisplayIcon", e.clone()), ("Publisher", "ASKA".into()), ("InstallLocation", dir.display().to_string()), ("URLInfoAbout", format!("https://github.com/{}", update::REPO)), ("UninstallString", format!("\"{e}\" --uninstall"))] { reg(&k, Some(n), &v)?; }
    reg_num(&k, "NoModify", 1); reg_num(&k, "NoRepair", 1); reg_num(&k, "EstimatedSize", (size / 1024) as u32);
    // Чтобы ASKA можно было выбрать браузером по умолчанию. Сам выбор остаётся за пользователем.
    let c = format!(r"Software\Classes\{NAME}.Url"); let s = format!(r"Software\Clients\StartMenuInternet\{NAME}"); let cap = format!(r"{s}\Capabilities"); let run = format!("\"{e}\" \"%1\"");
    let r = [(c.clone(), None, "Ссылка ASKA"), (c.clone(), Some("URL Protocol"), ""), (format!(r"{c}\DefaultIcon"), None, e.as_str()), (format!(r"{c}\shell\open\command"), None, run.as_str()), (s.clone(), None, NAME), (format!(r"{s}\DefaultIcon"), None, e.as_str()), (format!(r"{s}\shell\open\command"), None, &format!("\"{e}\"")), (cap.clone(), Some("ApplicationName"), NAME), (cap.clone(), Some("ApplicationDescription"), "Лёгкий браузер с собственным движком"), (format!(r"{cap}\URLAssociations"), Some("http"), &format!("{NAME}.Url")), (format!(r"{cap}\URLAssociations"), Some("https"), &format!("{NAME}.Url")), (r"Software\RegisteredApplications".into(), Some(NAME), cap.as_str())].map(|x| reg(&x.0, x.1, x.2));
    let _ = r; unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None); }
    Ok(())
}
/// Переезд с имени aska.exe на aska-browser.exe после обновления с 0.1.0. true — новая копия запущена, эту пора закрыть.
pub fn migrate(args: &[String]) -> bool {
    let me = update::exe(); let Some(dir) = me.parent() else { return false };
    if !me.file_name().is_some_and(|n| n.eq_ignore_ascii_case("aska.exe")) { return false; }
    // Только настоящая установка: переносную копию не трогаем
    if !reg_get(&un_key(), "InstallLocation").is_some_and(|p| Path::new(&p) == dir) { return false; }
    let new = dir.join(EXE); let size = std::fs::metadata(&me).map(|m| m.len()).unwrap_or(0);
    let _ = std::fs::remove_file(&new);
    if std::fs::rename(&me, &new).is_err() { return false; }
    if register(dir, net::VERSION, size, None).is_err() || std::process::Command::new(&new).args(args).arg("--wait").spawn().is_err() { let _ = std::fs::rename(&new, &me); return false; }
    let _ = std::fs::remove_file(dir.join("ASKA-Setup.exe"));
    true
}
/// Удаляются только файлы, которые создал установщик; чужое в той же папке остаётся на месте.
fn uninstall(dir: &Path, data: bool) -> Res<()> {
    unsafe {
        if !cfg!(feature = "mock") { if let Ok(h) = FindWindowW(w!("AskaWindow"), None) { let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0)); } }
        let exe = dir.join(EXE); let mut e = std::fs::remove_file(&exe);
        for _ in 0..60 { if e.is_ok() || !exe.exists() { break; } Sleep(100); e = std::fs::remove_file(&exe); }
        if exe.exists() { return Err("ASKA ещё работает. Закройте браузер и повторите.".into()); }
        for f in OLD { let p = dir.join(f); for _ in 0..20 { if std::fs::remove_file(&p).is_ok() || !p.exists() { break; } Sleep(100); } }
        let _ = std::fs::remove_dir(dir);
        for l in links().into_iter().flatten() { let _ = std::fs::remove_file(l); }
        for k in [un_key(), format!(r"Software\Classes\{NAME}.Url"), format!(r"Software\Clients\StartMenuInternet\{NAME}")] { let _ = RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(k)); }
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, w!(r"Software\RegisteredApplications"), &HSTRING::from(NAME));
        SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None);
        if !cfg!(feature = "mock") { crate::jail::forget(); }
    }
    if data { let d = crate::store::dir(); if d.exists() { std::fs::remove_dir_all(&d).map_err(|e| format!("Программа удалена, но данные стереть не удалось: {e}"))?; } }
    Ok(())
}

// ---------- Окно ----------
struct App { g: Gfx, ui: Ui, art: Art, w: f32, h: f32, scale: f32, hots: Vec<(Hot, R)>, hover: Hot, press: Hot, mouse: (f32, f32), last: Instant, born: Instant, st: Arc<Mutex<St>>, dir: PathBuf, check: bool, dirty: bool, close: bool, pick: bool }
const BAR_H: f32 = 44.0;
impl App {
    fn stage(&self) -> St { self.st.lock().unwrap().clone() }
    fn at(&self, x: f32, y: f32) -> Hot { self.hots.iter().rev().find(|h| h.1.has(x, y)).map(|h| h.0).unwrap_or(Hot::None) }
    fn go(&mut self) {
        let st = self.st.clone(); let (dir, check) = (self.dir.clone(), self.check);
        match self.stage() {
            St::Ready | St::Fail(_) => { *st.lock().unwrap() = St::Load(0, 0); std::thread::spawn(move || { let r = install(&dir, check, &st); *st.lock().unwrap() = match r { Ok(v) => St::Done(v), Err(e) => St::Fail(e) }; }); }
            St::AskDel => { *st.lock().unwrap() = St::Deleting; std::thread::spawn(move || { let r = uninstall(&dir, check); *st.lock().unwrap() = match r { Ok(()) => St::Deleted, Err(e) => St::Fail(e) }; }); }
            St::Done(_) => { let _ = std::process::Command::new(self.dir.join(EXE)).current_dir(&self.dir).spawn(); self.close = true; }
            St::Deleted => self.close = true,
            _ => {}
        }
        self.dirty = true;
    }
    fn click(&mut self, h: Hot) { match h { Hot::Go => self.go(), Hot::Exit | Hot::Close => self.close = true, Hot::Check => { self.check = !self.check; self.dirty = true; } Hot::Dir => self.pick = true, _ => {} } }
    fn frame(&mut self) {
        let now = Instant::now(); let dt = (now - self.last).as_secs_f32().min(0.05); self.last = now; self.dirty = false;
        let k = |s: f32, w: u32| FontKey::new("Segoe UI", s, w as _);
        let st = self.stage(); let (w, h) = (self.w, self.h); let del = matches!(st, St::AskDel | St::Deleting | St::Deleted);
        self.ui.start(dt, self.mouse); self.hots.clear();
        let art = R::new(0.0, BAR_H, w * 0.49, h - BAR_H);
        let (mx, my) = self.mouse; self.art.step(dt, if mx < -100.0 { (0.0, 0.0) } else { ((mx / w - 0.3) * 1.5, (my / h - 0.45) * 1.6) });
        self.art.render(&self.g, art, bg());
        let up = 14.0 * (1.0 - self.ui.from("in", 0.0, 1.0, 6.0)); let a = self.ui.from("in", 0.0, 1.0, 6.0);
        let g = &mut self.g; g.begin(); g.clear(bg());
        self.art.draw(g, art);
        if let Some(b) = g.linear((0.0, h - 150.0), (0.0, h), &[(0.0, 0x0a0b0f00), (1.0, 0x0a0b0fff)], 0.85) { g.fill_with(R::new(0.0, h - 150.0, art.w, 150.0), 0.0, &b.into()); }
        wordmark(g, 30.0, h - 66.0, 34.0, ink(), a);
        // Заголовок
        g.fill(R::new(0.0, 0.0, w, BAR_H), 0.0, bg(), 1.0); g.line(0.0, BAR_H - 0.5, w, BAR_H - 0.5, 1.0, ink(), 0.055);
        logo(g, 26.0, BAR_H / 2.0 + 1.0, 17.0, ink(), 1.0);
        let q = g.label("ASKA", R::new(46.0, 0.0, 200.0, BAR_H), &k(13.0, 600), fg(), 1.0, Al::L); g.label(&format!("•  {} {} / Windows", if del { "Удаление" } else { "Установка" }, net::VERSION), R::new(54.0 + q, 0.0, 300.0, BAR_H), &k(12.5, 400), dim(), 1.0, Al::L);
        let (mi, cl) = (R::new(w - 92.0, 0.0, 46.0, 36.0), R::new(w - 46.0, 0.0, 46.0, 36.0));
        self.hots.push((Hot::Min, mi)); self.hots.push((Hot::Close, cl));
        self.ui.glide(g, "win", (self.hover == Hot::Min).then_some(mi), 8.0, self.press == Hot::Min, ink(), 0.09);
        let red = self.ui.on("red", self.hover == Hot::Close); g.fill(cl, 0.0, 0xe0394aff, red);
        for (i, r, o) in [(Ic::Min, mi, self.hover == Hot::Min), (Ic::Cross, cl, self.hover == Hot::Close)] { icon(g, i, r.x + 23.0, 18.0, 17.0, 1.6, if o { ink() } else { dim() }, 1.0); }
        // Правая часть
        let (x, cw) = (w * 0.53, w * 0.47 - 44.0); let mut y = BAR_H + 62.0 + up;
        g.label("ASKA", R::new(x, y, 80.0, 22.0), &k(13.0, 600), fg(), a, Al::L); g.line(x + 46.0, y + 5.0, x + 46.0, y + 18.0, 1.0, ink(), 0.2 * a); g.label(&format!("Windows x64  /  {}", net::VERSION), R::new(x + 58.0, y, cw, 22.0), &k(12.5, 400), dim(), a, Al::L);
        y += 48.0;
        let (head, text, btn) = match &st {
            St::Ready => ("Установка".to_string(), "Лёгкий браузер с собственным движком. Последняя версия скачается с GitHub, права администратора не нужны.".to_string(), "Установить"),
            St::Load(_, 0) => ("Подключаюсь".into(), "Узнаю последнюю версию на GitHub…".into(), ""),
            St::Load(n, t) if n >= t => ("Проверяю".into(), "Сверяю контрольную сумму и раскладываю файлы…".into(), ""),
            St::Load(..) => ("Скачиваю".into(), "Если связь оборвётся, загрузка продолжится с того же места.".into(), ""),
            St::Done(v) => ("Всё готово".into(), format!("ASKA {v} установлен. Можно запускать браузер."), "Запустить"),
            St::Fail(e) => ("Не получилось".into(), e.clone(), "Повторить"),
            St::AskDel => ("Удалить ASKA?".into(), "Программа, ярлыки и записи в системе будут удалены. Скачанные файлы останутся.".into(), "Удалить"),
            St::Deleting => ("Удаляю".into(), "Это займёт пару секунд.".into(), ""),
            St::Deleted => ("ASKA удалён".into(), "Спасибо, что попробовали.".into(), "Закрыть"),
        };
        g.label(&head, R::new(x, y, cw, 48.0), &k(34.0, 600), fg(), a, Al::L); y += 60.0;
        let mut line = String::new(); let f = k(14.0, 400); let mut rows = vec![];
        for t in text.split(' ') { let n = if line.is_empty() { t.to_string() } else { format!("{line} {t}") }; if g.measure(&n, &f).0 > cw && !line.is_empty() { rows.push(std::mem::replace(&mut line, t.to_string())); } else { line = n; } } rows.push(line);
        for r in rows.iter().take(5) { g.label(r, R::new(x, y, cw + 8.0, 22.0), &f, dim(), a, Al::L); y += 22.0; }
        y = y.max(BAR_H + 62.0 + 48.0 + 60.0 + 44.0 + up) + 22.0;
        match &st {
            St::Load(n, t) => {
                let p = self.ui.to("p", if *t > 0 { *n as f32 / *t as f32 } else { 0.0 }, 9.0);
                let b = R::new(x, y + 6.0, cw, 6.0); g.fill(b, 3.0, ink(), 0.10);
                if *t == 0 { let s = (self.born.elapsed().as_secs_f32() * 1.1).sin() * 0.5 + 0.5; g.fill(R::new(x + s * cw * 0.7, b.y, cw * 0.3, 6.0), 3.0, ink(), 0.8); } else { g.fill(R::new(x, b.y, (cw * p).max(6.0), 6.0), 3.0, ink(), 1.0); g.label(&format!("{:.0}%", p * 100.0), R::new(x, y + 20.0, 80.0, 22.0), &k(13.0, 600), fg(), 1.0, Al::L); g.label(&format!("{:.1} из {:.1} МБ", *n as f32 / 1048576.0, *t as f32 / 1048576.0).replace('.', ","), R::new(x, y + 20.0, cw, 22.0), &k(12.5, 400), dim(), 1.0, Al::R); }
            }
            St::Ready | St::Done(_) | St::Fail(_) if !del => {
                let r = R::new(x, y, cw, 46.0); let can = !matches!(st, St::Done(_)); if can { self.hots.push((Hot::Dir, r)); }
                let e = self.ui.on("dir", self.hover == Hot::Dir); g.fill(r, 14.0, field(), a); g.fill(r, 14.0, ink(), 0.03 * e); g.stroke(r, 14.0, 1.0, ink(), (0.08 + 0.14 * e) * a);
                icon(g, Ic::Folder, r.x + 24.0, r.y + 23.0, 18.0, 1.5, dim(), a); let s = self.dir.display().to_string(); g.clip(R::new(r.x + 44.0, r.y, r.w - 44.0 - if can { 88.0 } else { 14.0 }, r.h)); g.label(&s, R::new(r.x + 44.0, r.y, 2000.0, r.h), &k(13.0, 400), fg(), a, Al::L); g.unclip();
                if can { g.label("Изменить", R::new(r.x, r.y, r.w - 16.0, r.h), &k(12.5, 400), if e > 0.5 { fg() } else { dim() }, a, Al::R); }
            }
            _ => {}
        }
        if matches!(st, St::Ready | St::AskDel) {
            let cy = if del { y } else { y + 60.0 }; let r = R::new(x - 6.0, cy, cw, 34.0); self.hots.push((Hot::Check, r)); let e = self.ui.on("chk", self.hover == Hot::Check); let on = self.ui.on("chkon", self.check);
            let b = R::new(x, cy + 7.0, 20.0, 20.0); g.stroke(b, 6.0, 1.4, ink(), (0.25 + 0.3 * e) * a); g.fill(b, 6.0, ink(), on * a); if on > 0.05 { icon(g, Ic::Check, b.x + 10.0, b.y + 10.0, 19.0 * on, 2.0, bg(), on); }
            g.label(if del { "Стереть также историю, закладки и настройки" } else { "Ярлык на рабочем столе" }, R::new(x + 32.0, cy, cw, 34.0), &k(13.5, 400), if e > 0.5 { fg() } else { dim() }, a, Al::L);
        }
        if !btn.is_empty() {
            let r = R::new(x, h - 140.0 + up, cw, 52.0); self.hots.push((Hot::Go, r)); let e = self.ui.on("go", self.hover == Hot::Go); let p = self.ui.to("gop", (self.press == Hot::Go) as u8 as f32, 26.0); let z = r.inset(2.0 * p - 1.5 * e);
            g.stroke(r.inset(-5.0 * e), 22.0, 4.0, ink(), 0.13 * e * a); g.fill(z, 17.0, ink(), a); g.label(btn, z, &k(15.0, 600), bg(), a, Al::C);
            if e > 0.0 { icon(g, Ic::Go, z.x + z.w - 30.0 + 5.0 * e, z.y + z.h / 2.0, 19.0, 1.9, bg(), e * a); }
        }
        if st != St::Deleted { let r = R::new(x + cw / 2.0 - 60.0, h - 74.0 + up, 120.0, 32.0); self.hots.push((Hot::Exit, r)); self.ui.glide(g, "exit", (self.hover == Hot::Exit).then_some(r), 16.0, self.press == Hot::Exit, ink(), 0.08); g.label(if matches!(st, St::Load(..)) { "Отменить" } else { "Закрыть" }, r, &k(13.5, 400), if self.hover == Hot::Exit { fg() } else { dim() }, a, Al::C); }
        if g.end(true).is_err() { if let Ok(mut n) = Gfx::new(Some(hwnd()), (w * self.scale) as u32, (h * self.scale) as u32, self.scale) { n.interval = self.g.interval; self.g = n; self.art.free(); } }
        let m = self.mouse; self.hover = self.at(m.0, m.1);
    }
}
thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });
fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> { APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f))) }
static HW: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
fn hwnd() -> HWND { HWND(HW.load(std::sync::atomic::Ordering::Relaxed) as _) }
unsafe fn pick_dir(h: HWND) -> Option<PathBuf> {
    let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
    d.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST).ok()?; let _ = d.SetTitle(w!("Куда установить ASKA"));
    d.Show(h).ok()?; let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?; let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _));
    // Всегда отдельная папка: программа не смешивается с чужими файлами
    s.map(PathBuf::from).map(|p| if p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(NAME)) { p } else { p.join(NAME) })
}
unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let pos = |l: LPARAM| (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32);
    let mv = |x: i32, y: i32| { with(|a| { a.mouse = (x as f32 / a.scale, y as f32 / a.scale); a.hover = a.at(a.mouse.0, a.mouse.1); a.dirty = true; }); };
    match m {
        WM_NCCALCSIZE if w.0 == 1 => return LRESULT(0),
        WM_NCHITTEST => { let (x, y) = pos(l); let mut p = POINT { x, y }; let _ = ScreenToClient(h, &mut p); let c = with(|a| { let (x, y) = (p.x as f32 / a.scale, p.y as f32 / a.scale); y < BAR_H && a.at(x, y) == Hot::None }).unwrap_or(false); return LRESULT(if c { HTCAPTION } else { HTCLIENT } as isize); }
        WM_NCACTIVATE => return LRESULT(1),
        WM_NCPAINT => return LRESULT(0),
        WM_ERASEBKGND => return LRESULT(1),
        WM_NCLBUTTONDBLCLK => return LRESULT(0),
        WM_PAINT => { let _ = ValidateRect(h, None); with(|a| a.dirty = true); return LRESULT(0); }
        WM_DPICHANGED => { let r = &*(l.0 as *const RECT); let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); with(|a| { a.scale = (w.0 & 0xffff) as f32 / 96.0; a.g.scale = a.scale; let _ = a.g.resize((r.right - r.left) as u32, (r.bottom - r.top) as u32); }); return LRESULT(0); }
        WM_MOUSEMOVE => { let mut t = windows::Win32::UI::Input::KeyboardAndMouse::TRACKMOUSEEVENT { cbSize: 24, dwFlags: windows::Win32::UI::Input::KeyboardAndMouse::TME_LEAVE, hwndTrack: h, dwHoverTime: 0 }; if !test() { let _ = windows::Win32::UI::Input::KeyboardAndMouse::TrackMouseEvent(&mut t); } let p = pos(l); mv(p.0, p.1); return LRESULT(0); }
        0x02A3 => { mv(-9000, -9000); return LRESULT(0); } // WM_MOUSELEAVE
        WM_LBUTTONDOWN => { let p = pos(l); mv(p.0, p.1); with(|a| a.press = a.hover); return LRESULT(0); }
        WM_LBUTTONUP => {
            let p = pos(l); mv(p.0, p.1);
            let c = with(|a| { let q = std::mem::replace(&mut a.press, Hot::None); if q == a.hover { a.click(q); q } else { Hot::None } }).unwrap_or(Hot::None);
            if c == Hot::Min { let _ = ShowWindow(h, SW_MINIMIZE); }
            if with(|a| std::mem::take(&mut a.pick)).unwrap_or(false) { if let Some(d) = pick_dir(h) { with(|a| a.dir = d); } }
            if with(|a| a.close).unwrap_or(false) { let _ = DestroyWindow(h); }
            return LRESULT(0);
        }
        WM_KEYDOWN if w.0 == 0x0D => { with(|a| a.go()); if with(|a| a.close).unwrap_or(false) { let _ = DestroyWindow(h); } return LRESULT(0); }
        WM_KEYDOWN if w.0 == 0x1B => { let _ = DestroyWindow(h); return LRESULT(0); }
        WM_SETCURSOR if (l.0 & 0xffff) as u32 == HTCLIENT => { SetCursor(LoadCursorW(None, if with(|a| a.hover).unwrap_or(Hot::None) == Hot::None { IDC_ARROW } else { IDC_HAND }).unwrap_or_default()); return LRESULT(1); }
        WM_DESTROY => { PostQuitMessage(0); return LRESULT(0); }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}
fn test() -> bool { cfg!(feature = "mock") }

pub fn run(un: bool) -> Result<()> {
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
        let args: Vec<String> = std::env::args().skip(1).collect();
        let me = update::exe();
        let mut dir = reg_get(&un_key(), "InstallLocation").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(default_dir);
        if un {
            // Удалить самого себя программа не может, поэтому работает из временной копии
            if let Some(d) = args.iter().position(|a| a == "--dir").and_then(|i| args.get(i + 1)) { dir = d.into(); }
            else if let Some(d) = me.parent().filter(|d| me.file_name().is_some_and(|n| n.eq_ignore_ascii_case(EXE)) && d.is_absolute()) {
                let t = std::env::temp_dir().join(format!("{NAME}-uninstall-{}.exe", std::process::id()));
                if std::fs::copy(&me, &t).is_ok() && std::process::Command::new(&t).args(["--uninstall", "--dir"]).arg(d).current_dir(std::env::temp_dir()).spawn().is_ok() { return Ok(()); }
            }
        }
        let _m = CreateMutexW(None, false, &HSTRING::from(format!("Local\\{NAME}-Setup{}", if un { "-un" } else { "" })))?;
        if GetLastError() == ERROR_ALREADY_EXISTS { if let Ok(h) = FindWindowW(CLASS, None) { let _ = SetForegroundWindow(h); } return Ok(()); }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        let inst = GetModuleHandleW(None)?; let ic = LoadIconW(inst, PCWSTR(1 as _)).unwrap_or_default();
        RegisterClassExW(&WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, lpfnWndProc: Some(wndproc), hInstance: inst.into(), hIcon: ic, hIconSm: ic, hCursor: LoadCursorW(None, IDC_ARROW)?, lpszClassName: CLASS, ..Default::default() });
        let scale = GetDpiForSystem() as f32 / 96.0; let (w, h) = (940.0, 600.0); let (pw, ph) = ((w * scale) as i32, (h * scale) as i32);
        let mut wa = RECT::default(); let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default());
        let x = if test() { -2600 } else { wa.left + (wa.right - wa.left - pw) / 2 };
        let hw = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, CLASS, w!("Установка ASKA"), WS_POPUP | WS_MINIMIZEBOX | WS_SYSMENU | WS_CAPTION, x, wa.top + (wa.bottom - wa.top - ph) / 2, pw, ph, None, None, inst, None)?;
        HW.store(hw.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let on: i32 = 1; let _ = DwmSetWindowAttribute(hw, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4); let c = DWMWCP_ROUND; let _ = DwmSetWindowAttribute(hw, DWMWA_WINDOW_CORNER_PREFERENCE, &c as *const _ as _, 4); let bc: u32 = 0x00302a26; let _ = DwmSetWindowAttribute(hw, DWMWA_BORDER_COLOR, &bc as *const _ as _, 4);
        let _ = SetWindowPos(hw, None, x, wa.top + (wa.bottom - wa.top - ph) / 2, pw, ph, SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE);
        let mut g = Gfx::new(Some(hw), pw as u32, ph as u32, scale)?;
        let dc = GetDC(None); let hz = GetDeviceCaps(dc, VREFRESH); ReleaseDC(None, dc); g.interval = ((hz as f32 / 60.0).round() as u32).clamp(1, 4);
        let st = if un { St::AskDel } else { St::Ready };
        let a = App { g, ui: Ui::new(), art: Art::new(), w, h, scale, hots: vec![], hover: Hot::None, press: Hot::None, mouse: (-9e3, -9e3), last: Instant::now(), born: Instant::now(), st: Arc::new(Mutex::new(st)), dir, check: !un, dirty: true, close: false, pick: false };
        APP.with(|s| *s.borrow_mut() = Some(a)); with(|a| a.frame());
        let _ = ShowWindow(hw, if test() { SW_SHOWNOACTIVATE } else { SW_SHOW });
        let mut m = MSG::default();
        loop {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { if m.message == WM_QUIT { APP.with(|s| *s.borrow_mut() = None); return Ok(()); } let _ = TranslateMessage(&m); DispatchMessageW(&m); }
            if IsIconic(hw).as_bool() { MsgWaitForMultipleObjectsEx(None, 200, QS_ALLINPUT, MWMO_INPUTAVAILABLE); } else { with(|a| a.frame()); }
        }
    }
}
