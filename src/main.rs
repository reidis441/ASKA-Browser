//! ASKA: окно, вкладки, ввод. Движок каждой вкладки живёт в своём потоке, сюда приходят только готовые кадры.
#![windows_subsystem = "windows"]
mod app;
mod draw;
mod input;
mod who;
use app::*;
use std::cell::RefCell;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::{Dwm::*, Gdi::*};
use windows::Win32::System::{Com::*, DataExchange::COPYDATASTRUCT, LibraryLoader::*, Threading::*};
use windows::Win32::UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });
/// Доступ к состоянию. Во время вложенных сообщений (перетаскивание окна, диалоги) возвращает None.
fn with<T>(f: impl FnOnce(&mut App) -> T) -> Option<T> {
    let r = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)));
    // Действия с окном выполняются, когда состояние уже свободно: они сами порождают сообщения
    loop { let v = APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(|a| std::mem::take(&mut a.acts)))).unwrap_or_default(); if v.is_empty() { break; } for x in v { act(x); } }
    r
}
/// Проверка в автоматическом режиме: окно не забирает фокус и может стоять за краем экрана
fn test() -> bool { static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var_os("ASKA_TEST").is_some()) }
fn hwnd() -> HWND { HWND(HW.load(std::sync::atomic::Ordering::Relaxed) as _) }
fn act(a: WinAct) {
    let h = hwnd();
    unsafe {
        match a {
            WinAct::Min => { let _ = ShowWindow(h, SW_MINIMIZE); }
            WinAct::Max => { let _ = ShowWindow(h, if IsZoomed(h).as_bool() { SW_RESTORE } else { SW_MAXIMIZE }); }
            WinAct::Close => { let _ = PostMessageW(h, WM_CLOSE, WPARAM(0), LPARAM(0)); }
            WinAct::Theme(dark) => frame(h, dark),
            WinAct::Full(on) => full(h, on),
            WinAct::Capture(true) => { SetCapture(h); }
            WinAct::Capture(false) => { let _ = ReleaseCapture(); }
            WinAct::Title(t) => { let _ = SetWindowTextW(h, &HSTRING::from(t)); }
            WinAct::PickDir => { if let Some(d) = pick_dir(h) { with(|a| a.set_dir(d)); } }
            WinAct::File(k, save) => { if let Some(p) = pick_file(h, k, save) { with(|a| a.file(k, save, &p)); } }
            WinAct::Restart => { let _ = std::process::Command::new(aska::update::exe()).args(["--wait", "--restore"]).spawn(); let _ = DestroyWindow(h); }
        }
    }
}
unsafe fn pick_dir(h: HWND) -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Shell::*;
    let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
    d.SetOptions(FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST).ok()?;
    let _ = d.SetTitle(w!("Папка для загрузок"));
    d.Show(h).ok()?;
    let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s.map(Into::into)
}
/// Выбор файла для переноса: k — «marks» (закладки, HTML), «pass» (пароли, CSV) или «wall» (картинка стартовой)
unsafe fn pick_file(h: HWND, k: &str, save: bool) -> Option<std::path::PathBuf> {
    use windows::Win32::UI::Shell::{Common::COMDLG_FILTERSPEC, *};
    // При проверках системных окон не показываем: файл лежит в папке данных
    #[cfg(lab)] if test() { return Some(aska::store::dir().join(if k == "marks" { "move.html" } else if k.starts_with("wall") { "wall.png" } else { "move.csv" })); }
    let d: IFileDialog = if save { CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?.cast().ok()? } else { CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?.cast().ok()? };
    d.SetOptions(FOS_FORCEFILESYSTEM | FOS_PATHMUSTEXIST | if save { FOS_OVERWRITEPROMPT } else { FOS_FILEMUSTEXIST }).ok()?;
    let (n, f, ext, name) = if k == "marks" { (w!("Закладки (HTML)"), w!("*.html;*.htm"), w!("html"), w!("Закладки ASKA.html")) } else if k.starts_with("wall") { (w!("Картинки"), w!("*.jpg;*.jpeg;*.png;*.webp;*.bmp;*.gif"), w!("jpg"), w!("")) } else { (w!("Пароли (CSV)"), w!("*.csv"), w!("csv"), w!("Пароли ASKA.csv")) };
    let _ = d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: n, pszSpec: f }, COMDLG_FILTERSPEC { pszName: w!("Все файлы"), pszSpec: w!("*.*") }]); let _ = d.SetDefaultExtension(ext); if save { let _ = d.SetFileName(name); }
    d.Show(h).ok()?;
    let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
    let s = p.to_string().ok(); CoTaskMemFree(Some(p.0 as _)); s.map(Into::into)
}
/// Окно на весь монитор и обратно
unsafe fn full(h: HWND, on: bool) {
    thread_local!(static OLD: std::cell::Cell<Option<(isize, WINDOWPLACEMENT)>> = const { std::cell::Cell::new(None) });
    let f = SWP_FRAMECHANGED | SWP_NOOWNERZORDER | if test() { SWP_NOACTIVATE } else { SET_WINDOW_POS_FLAGS(0) };
    if on {
        let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() }; let _ = GetWindowPlacement(h, &mut p); let s = GetWindowLongPtrW(h, GWL_STYLE); OLD.set(Some((s, p)));
        let mut mi = MONITORINFO { cbSize: 40, ..Default::default() }; let _ = GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi); let r = mi.rcMonitor;
        SetWindowLongPtrW(h, GWL_STYLE, s & !((WS_THICKFRAME | WS_CAPTION | WS_MAXIMIZE).0 as isize)); let _ = SetWindowPos(h, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, f);
    } else if let Some((s, p)) = OLD.take() { SetWindowLongPtrW(h, GWL_STYLE, s); let _ = SetWindowPlacement(h, &p); let _ = SetWindowPos(h, None, 0, 0, 0, 0, f | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER); }
}
fn pos(l: LPARAM) -> (i32, i32) { (l.0 as i16 as i32, (l.0 >> 16) as i16 as i32) }

unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let down = |k: VIRTUAL_KEY| GetKeyState(k.0 as i32) < 0;
    let mods = || Mods { ctrl: down(VK_CONTROL), shift: down(VK_SHIFT), alt: down(VK_MENU) };
    let screen = |l: LPARAM| { let (x, y) = pos(l); let mut p = POINT { x, y }; let _ = ScreenToClient(h, &mut p); (p.x, p.y) };
    match m {
        WM_NCCALCSIZE if w.0 == 1 => {
            if IsZoomed(h).as_bool() {
                let p = &mut *(l.0 as *mut NCCALCSIZE_PARAMS);
                let mut mi = MONITORINFO { cbSize: 40, ..Default::default() };
                if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi).as_bool() { p.rgrc[0] = mi.rcWork; if mi.rcWork == mi.rcMonitor { p.rgrc[0].bottom -= 1; } }
            }
            return LRESULT(0);
        }
        WM_NCHITTEST => {
            let (x, y) = screen(l);
            let mut r = RECT::default(); let _ = GetClientRect(h, &mut r);
            if !IsZoomed(h).as_bool() && !with(|a| a.full).unwrap_or(false) {
                let b = (6 * GetDpiForWindow(h) / 96) as i32;
                // Над вкладками и кнопками полоса изменения размера тоньше, чтобы она не съедала их верх
                let t = if with(|a| a.nc_hit(x, y)).is_some_and(|c| c != HTCAPTION) { b / 2 } else { b };
                let (lf, rt, tp, bt) = (x < b, x >= r.right - b, y < t, y >= r.bottom - b);
                let c = match (lf, rt, tp, bt) { (true, _, true, _) => HTTOPLEFT, (_, true, true, _) => HTTOPRIGHT, (true, _, _, true) => HTBOTTOMLEFT, (_, true, _, true) => HTBOTTOMRIGHT, (true, ..) => HTLEFT, (_, true, ..) => HTRIGHT, (_, _, true, _) => HTTOP, (_, _, _, true) => HTBOTTOM, _ => HTCLIENT };
                if c != HTCLIENT { return LRESULT(c as isize); }
            }
            return LRESULT(with(|a| a.nc_hit(x, y)).unwrap_or(HTCLIENT) as isize);
        }
        WM_NCACTIVATE => return LRESULT(1),
        WM_NCPAINT => return LRESULT(0),
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => { let _ = ValidateRect(h, None); with(|a| a.dirty = true); return LRESULT(0); }
        WM_SIZE => {
            let (x, y) = pos(l);
            with(|a| { a.iconic = w.0 == SIZE_MINIMIZED as usize; a.zoomed = w.0 == SIZE_MAXIMIZED as usize; if a.iconic { a.trim(); } else { a.resize(x as u32, y as u32); a.frame(); } });
            return LRESULT(0);
        }
        WM_DPICHANGED => { let r = &*(l.0 as *const RECT); with(|a| a.set_scale((w.0 & 0xffff) as f32 / 96.0)); let _ = SetWindowPos(h, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE); return LRESULT(0); }
        WM_GETMINMAXINFO => { let i = &mut *(l.0 as *mut MINMAXINFO); let d = GetDpiForWindow(h) as i32; i.ptMinTrackSize = POINT { x: 520 * d / 96, y: 420 * d / 96 }; return LRESULT(0); }
        WM_ACTIVATE if !test() => { with(|a| a.activate(w.0 & 0xffff != 0)); }
        WM_MOUSEMOVE | WM_NCMOUSEMOVE => {
            let mut t = TRACKMOUSEEVENT { cbSize: 24, dwFlags: if m == WM_MOUSEMOVE { TME_LEAVE } else { TME_LEAVE | TME_NONCLIENT }, hwndTrack: h, dwHoverTime: 0 }; let _ = TrackMouseEvent(&mut t);
            let p = if m == WM_MOUSEMOVE { pos(l) } else { screen(l) };
            with(|a| a.mouse_move(p.0, p.1));
            if m == WM_MOUSEMOVE { return LRESULT(0); }
        }
        0x02A3 | 0x02A2 if !test() => { // WM_MOUSELEAVE, WM_NCMOUSELEAVE
            let mut p = POINT::default(); let _ = GetCursorPos(&mut p); let mut r = RECT::default(); let _ = GetWindowRect(h, &mut r); if !PtInRect(&r, p).as_bool() || WindowFromPoint(p) != h { with(|a| a.mouse_move(-9000, -9000)); } }
        // Кнопка «развернуть» — системная зона, чтобы Windows 11 показывала макеты привязки
        WM_NCLBUTTONDOWN if w.0 as u32 == HTMAXBUTTON => { let p = screen(l); with(|a| a.mouse_down(p.0, p.1, 1, mods())); return LRESULT(0); }
        WM_NCLBUTTONUP if w.0 as u32 == HTMAXBUTTON => { let p = screen(l); with(|a| a.mouse_up(p.0, p.1, mods())); return LRESULT(0); }
        WM_NCRBUTTONUP | WM_NCRBUTTONDOWN => return LRESULT(0),
        WM_NCMBUTTONUP => return LRESULT(0),
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => { let p = pos(l); with(|a| a.mouse_down(p.0, p.1, if m == WM_LBUTTONDBLCLK { 2 } else { 1 }, mods())); return LRESULT(0); }
        WM_LBUTTONUP => { let p = pos(l); with(|a| a.mouse_up(p.0, p.1, mods())); return LRESULT(0); }
        WM_CAPTURECHANGED => { with(|a| a.drop_drag()); return LRESULT(0); }
        WM_MBUTTONDOWN => return LRESULT(0),
        WM_MBUTTONUP => { let p = pos(l); with(|a| a.middle(p.0, p.1)); return LRESULT(0); }
        WM_RBUTTONUP => { let p = pos(l); with(|a| a.context(p.0, p.1)); return LRESULT(0); }
        WM_XBUTTONUP => { let b = (w.0 >> 16) as u16; with(|a| a.hist_step(if b == 1 { -1 } else { 1 })); return LRESULT(1); }
        WM_MOUSEWHEEL | WM_MOUSEHWHEEL => { let d = (w.0 >> 16) as i16 as f32 / 120.0; if m == WM_MOUSEHWHEEL { with(|a| a.roll(d * 120.0, 0.0)); } else if down(VK_SHIFT) { with(|a| a.roll(-d * 120.0, 0.0)); } else { with(|a| a.wheel(d, down(VK_CONTROL))); } return LRESULT(0); }
        WM_SETCURSOR if (l.0 & 0xffff) as u32 == HTCLIENT => { let c = with(|a| a.cursor()).unwrap_or(IDC_ARROW); SetCursor(LoadCursorW(None, c).unwrap_or_default()); return LRESULT(1); }
        WM_KEYDOWN | WM_SYSKEYDOWN => { let k = VIRTUAL_KEY(w.0 as u16); if with(|a| { a.rep = l.0 >> 30 & 1 == 1; a.key(k, mods()) }).unwrap_or(false) { return LRESULT(0); } }
        WM_KEYUP => { with(|a| a.key_up(VIRTUAL_KEY(w.0 as u16), mods())); return LRESULT(0); }
        WM_CHAR => { with(|a| a.char(w.0 as u16)); return LRESULT(0); }
        WM_SYSCHAR => return LRESULT(0),
        WM_COPYDATA => {
            let c = &*(l.0 as *const COPYDATASTRUCT);
            if c.dwData == 0xA5CA && c.cbData < 65536 && !c.lpData.is_null() { let s = String::from_utf8_lossy(std::slice::from_raw_parts(c.lpData as *const u8, c.cbData as usize)).into_owned(); with(|a| a.open_external(&s)); }
            if IsIconic(h).as_bool() { let _ = ShowWindow(h, SW_RESTORE); }
            if !test() { let _ = SetForegroundWindow(h); }
            return LRESULT(1);
        }
        WM_APP => { with(|a| a.drain()); return LRESULT(0); }
        WM_CLOSE => {
            with(|a| a.full.then(|| a.set_full(false, false))); full(h, false);
            // Недокачанное не теряется: загрузки продолжатся при следующем запуске
            let mut p = WINDOWPLACEMENT { length: std::mem::size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() }; let _ = GetWindowPlacement(h, &mut p);
            let r = p.rcNormalPosition; with(|a| a.closing((r.left, r.top, r.right - r.left, r.bottom - r.top, IsZoomed(h).as_bool())));
            let _ = DestroyWindow(h); return LRESULT(0);
        }
        WM_ENDSESSION if w.0 != 0 => { with(|a| a.save_all()); return LRESULT(0); }
        WM_DESTROY => { with(|a| a.save_all()); PostQuitMessage(0); return LRESULT(0); }
        _ => {}
    }
    DefWindowProcW(h, m, w, l)
}

/// Чужой код не попадёт в процесс через крючки и сетевые DLL.
unsafe fn harden() {
    let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    let f: u32 = 1; let _ = SetProcessMitigationPolicy(ProcessExtensionPointDisablePolicy, &f as *const _ as _, 4);
    let f: u32 = 0b111; let _ = SetProcessMitigationPolicy(ProcessImageLoadPolicy, &f as *const _ as _, 4);
}

fn probe(a: &str, b: &str) -> Result<()> {
    let Some((rx, tx)) = aska::jail::inherited(a, b) else { return Ok(()) }; let mut n = [0u8; 4]; if !rx.read(&mut n) { return Ok(()); } let mut q = vec![0u8; u32::from_le_bytes(n).min(4096) as usize]; rx.read(&mut q);
    let q = String::from_utf8_lossy(&q).into_owned(); let l: Vec<&str> = q.lines().collect(); let [f, pid, port] = l[..] else { return Ok(()) };
    let s: Vec<String> = aska::jail::probe(f, pid.parse().unwrap_or(0), port.parse().unwrap_or(0)).iter().map(|x| format!("{} {}", x.0, x.1)).collect(); let s = s.join("\n"); tx.write(&(s.len() as u32).to_le_bytes()); tx.write(s.as_bytes()); Ok(())
}
fn main() -> Result<()> {
    unsafe {
        harden();
        let args: Vec<String> = std::env::args().skip(1).collect();
        let flag = |s: &str| args.iter().any(|a| a == s);
        let link = args.iter().find(|a| !a.starts_with("--")).cloned().unwrap_or_default();
        // Закрытый процесс: окна и настроек у него нет, только каналы к главному
        if let [k, a, b] = &args[..] { if k == "--probe" { return probe(a, b); } if let Some(v) = k.strip_prefix("--page=") { if v == aska::net::VERSION { aska::guest::run(a, b); } return Ok(()); } }
        aska::jail::init();
        if flag("--uninstall") { return aska::install::run(true); }
        let own = std::env::var_os("ASKA_DATA").is_some();
        let class = if own { w!("AskaTestWindow") } else { w!("AskaWindow") };
        for _ in 0..if flag("--wait") { 60 } else { 0 } { if FindWindowW(class, None).is_err() { break; } Sleep(100); }
        let _mutex = CreateMutexW(None, false, if own { w!("Local\\ASKA-Test") } else { w!("Local\\ASKA-Browser") })?;
        if GetLastError() == ERROR_ALREADY_EXISTS && !flag("--wait") {
            for _ in 0..30 { if let Ok(h) = FindWindowW(class, None) { let c = COPYDATASTRUCT { dwData: 0xA5CA, cbData: link.len() as u32, lpData: link.as_ptr() as _ }; let mut pid = 0; GetWindowThreadProcessId(h, Some(&mut pid)); let _ = AllowSetForegroundWindow(pid); SendMessageW(h, WM_COPYDATA, WPARAM(0), LPARAM(&c as *const _ as isize)); return Ok(()); } Sleep(100); }
            return Ok(());
        }
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
        aska::update::cleanup();
        if (!own || cfg!(feature = "mock")) && aska::install::migrate(&args) { return Ok(()); }
        let inst = GetModuleHandleW(None)?;
        let ic = LoadIconW(inst, PCWSTR(1 as _)).unwrap_or_default();
        RegisterClassExW(&WNDCLASSEXW { cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32, style: CS_DBLCLKS, lpfnWndProc: Some(wndproc), hInstance: inst.into(), hIcon: ic, hIconSm: ic, hCursor: LoadCursorW(None, IDC_ARROW)?, hbrBackground: CreateSolidBrush(COLORREF(0x0f0b0a)), lpszClassName: class, ..Default::default() });
        let cfg = aska::store::Cfg::load();
        let dpi = GetDpiForSystem() as i32;
        let mut wa = RECT::default(); let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as _), Default::default());
        let (mut ww, mut hh) = (1320 * dpi / 96, 840 * dpi / 96); ww = ww.min((wa.right - wa.left) * 94 / 100); hh = hh.min((wa.bottom - wa.top) * 94 / 100);
        let (mut x, mut y, mut max) = (wa.left + (wa.right - wa.left - ww) / 2, wa.top + (wa.bottom - wa.top - hh) / 2, false);
        if let Some(p) = cfg.win { let r = RECT { left: p.0, top: p.1, right: p.0 + p.2, bottom: p.1 + p.3 }; if test() || !MonitorFromRect(&r, MONITOR_DEFAULTTONULL).is_invalid() { (x, y, ww, hh, max) = p; } }
        let h = CreateWindowExW(WS_EX_NOREDIRECTIONBITMAP, class, w!("ASKA"), WS_OVERLAPPEDWINDOW, x, y, ww, hh, None, None, inst, None)?;
        HW.store(h.0 as isize, std::sync::atomic::Ordering::Relaxed);
        let c = DWMWCP_ROUND; let _ = DwmSetWindowAttribute(h, DWMWA_WINDOW_CORNER_PREFERENCE, &c as *const _ as _, 4);
        frame(h, true);
        let _ = DwmExtendFrameIntoClientArea(h, &windows::Win32::UI::Controls::MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: 1 });
        let _ = SetWindowPos(h, None, 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        let mut r = RECT::default(); GetClientRect(h, &mut r)?;
        let a = App::new(h, r.right as u32, r.bottom as u32, GetDpiForWindow(h) as f32 / 96.0, cfg, &link, flag("--restore"))?;
        APP.with(|s| *s.borrow_mut() = Some(a));
        with(|a| a.frame());
        let _ = ShowWindow(h, if test() { SW_SHOWNOACTIVATE } else if max { SW_SHOWMAXIMIZED } else { SW_SHOW });
        // Обычный сон Windows округляет до 15,6 мс: для плавных кадров нужен точный таймер
        let tick = CreateWaitableTimerExW(None, None, CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, TIMER_ALL_ACCESS.0).ok();
        let mut m = MSG::default();
        loop {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() { if m.message == WM_QUIT { APP.with(|s| *s.borrow_mut() = None); return Ok(()); } let _ = TranslateMessage(&m); DispatchMessageW(&m); }
            let w = with(|a| a.pump()).unwrap_or(50_000);
            if w == app::SWAP { if let Some(h) = with(|a| a.g.ready).flatten() { if MsgWaitForMultipleObjectsEx(Some(&[h]), 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE) == WAIT_OBJECT_0 { with(|a| a.g.free = true); } } continue; }
            if let (Some(t), 1..=30_000) = (tick, w) { let at = -(w as i64 * 10); if SetWaitableTimer(t, &at, 0, None, None, false).is_ok() { MsgWaitForMultipleObjectsEx(Some(&[t]), 100, QS_ALLINPUT, MWMO_INPUTAVAILABLE); continue; } }
            if w > 0 { MsgWaitForMultipleObjectsEx(None, w.div_ceil(1000).min(u32::MAX as u64 - 1) as u32, QS_ALLINPUT, MWMO_INPUTAVAILABLE); }
        }
    }
}

/// Рамка окна под цвет темы
fn frame(h: HWND, dark: bool) { unsafe { let on: i32 = dark as i32; let _ = DwmSetWindowAttribute(h, DWMWA_USE_IMMERSIVE_DARK_MODE, &on as *const _ as _, 4); let bc: u32 = if dark { 0x00302a26 } else { 0x00d6cec9 }; let _ = DwmSetWindowAttribute(h, DWMWA_BORDER_COLOR, &bc as *const _ as _, 4); } }
