//! Запуск закрытого процесса: AppContainer без единого разрешения. Он не видит файлы пользователя, сеть и чужие процессы
//! и не может запускать программы. Наружу ведут только два канала, переданные при рождении.
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Security::{Isolation::{CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName}, *};
use windows::Win32::Storage::FileSystem::{ReadFile, WriteFile};
use windows::Win32::System::{JobObjects::*, Pipes::CreatePipe, SystemInformation::GetSystemDirectoryW, Threading::*};

/// Дескриптор, который закрывается сам
pub struct Hd(pub HANDLE);
unsafe impl Send for Hd {}
unsafe impl Sync for Hd {}
impl Drop for Hd { fn drop(&mut self) { if !self.0.is_invalid() { unsafe { let _ = CloseHandle(self.0); } } } }
impl Hd {
    pub fn read(&self, b: &mut [u8]) -> bool { let mut i = 0; while i < b.len() { let mut n = 0; let k = (b.len() - i).min(16 << 20); if unsafe { ReadFile(self.0, Some(&mut b[i..i + k]), Some(&mut n), None) }.is_err() || n == 0 { return false; } i += n as usize; } true }
    pub fn write(&self, b: &[u8]) -> bool { let mut i = 0; while i < b.len() { let mut n = 0; let k = (b.len() - i).min(16 << 20); if unsafe { WriteFile(self.0, Some(&b[i..i + k]), Some(&mut n), None) }.is_err() { return false; } i += n as usize; } true }
}
/// Работающий закрытый процесс. Когда выброшен, процесс завершается вместе с заданием.
pub struct Jail { pub proc: Hd, job: Hd, pub pid: u32 }
impl Jail { pub fn kill(&self) { unsafe { let _ = TerminateJobObject(self.job.0, 1); } } }

/// Программа, из которой запускается движок. Обновление кладёт на её место новую версию, а запущенной нужна прежняя: она рядом.
static EXE: Mutex<Option<PathBuf>> = Mutex::new(None);
pub fn set_exe(p: PathBuf) { *EXE.lock().unwrap() = Some(p); }
fn exe() -> Option<PathBuf> {
    static OWN: OnceLock<Option<(PathBuf, Option<(u64, std::time::SystemTime)>)>> = OnceLock::new();
    let mark = |p: &PathBuf| std::fs::metadata(p).ok().and_then(|m| Some((m.len(), m.modified().ok()?)));
    if let Some(p) = &*EXE.lock().unwrap() { return Some(p.clone()); }
    let (p, m) = OWN.get_or_init(|| { let p = std::env::current_exe().ok()?; let m = mark(&p); Some((p, m)) }).as_ref()?;
    if mark(p) != *m { let old = p.with_file_name("aska.old.exe"); if old.exists() { return Some(old); } } Some(p.clone())
}
/// Запомнить, какой программой мы запущены
pub fn init() { let _ = exe(); }

struct Sid(PSID);
unsafe impl Send for Sid {}
unsafe impl Sync for Sid {}
const NAME: PCWSTR = w!("ASKA.Page");
/// Личность закрытых процессов. Windows запускает AppContainer только с зарегистрированным профилем; его папка остаётся пустой.
fn sid() -> Option<PSID> { static S: OnceLock<Option<Sid>> = OnceLock::new(); S.get_or_init(|| unsafe { CreateAppContainerProfile(NAME, w!("ASKA: страницы"), w!("Закрытые процессы вкладок браузера ASKA"), None).or_else(|_| DeriveAppContainerSidFromAppContainerName(NAME)).ok().map(Sid) }).as_ref().map(|s| s.0) }
/// Удаление браузера убирает и профиль
pub fn forget() { unsafe { let _ = DeleteAppContainerProfile(NAME); } }

// Значения PROC_THREAD_ATTRIBUTE_* и PROCESS_CREATION_MITIGATION_POLICY_* из winbase.h
const ATTR_HANDLES: usize = 0x2_0002; const ATTR_MITIGATION: usize = 0x2_0007; const ATTR_CAPS: usize = 0x2_0009; const ATTR_JOBS: usize = 0x2_000D; const ATTR_CHILD: usize = 0x2_000E;
/// DEP, SEHOP, случайные адреса, крах при порче кучи, строгая проверка дескрипторов, без чужих крючков, CFG,
/// библиотеки только подписанные Microsoft, не из сети, не с пониженным доверием и сначала из System32
const MITIGATION: u64 = 0x01 | 0x04 | 1 << 8 | 1 << 12 | 1 << 16 | 1 << 20 | 1 << 24 | 1 << 32 | 1 << 40 | 1 << 44 | 1 << 52 | 1 << 56 | 1 << 60;

fn pipe() -> Option<(Hd, Hd)> { let (mut r, mut w) = (HANDLE::default(), HANDLE::default()); unsafe { CreatePipe(&mut r, &mut w, None, 256 << 10).ok()?; } Some((Hd(r), Hd(w))) }

/// Запускает процесс: (он сам, канал к нему, канал от него)
pub fn spawn(arg: &str) -> Option<(Jail, Hd, Hd)> {
    unsafe {
        let (r1, w1) = pipe()?; let (r2, w2) = pipe()?;
        for h in [&r1, &w2] { SetHandleInformation(h.0, HANDLE_FLAG_INHERIT.0, HANDLE_FLAG_INHERIT).ok()?; }
        let job = Hd(CreateJobObjectW(None, None).ok()?);
        let mut l = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION | JOB_OBJECT_LIMIT_PROCESS_MEMORY;
        l.BasicLimitInformation.ActiveProcessLimit = 1; l.ProcessMemoryLimit = 4 << 30;
        SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, &l as *const _ as _, std::mem::size_of_val(&l) as u32).ok()?;
        // Без чужих окон, буфера обмена, рабочего стола и настроек системы
        let ui = 0xffu32; SetInformationJobObject(job.0, JobObjectBasicUIRestrictions, &ui as *const _ as _, 4).ok()?;
        let mut n = 0; let _ = InitializeProcThreadAttributeList(LPPROC_THREAD_ATTRIBUTE_LIST::default(), 5, 0, &mut n);
        let mut buf = vec![0u64; n / 8 + 1]; let al = LPPROC_THREAD_ATTRIBUTE_LIST(buf.as_mut_ptr() as _);
        InitializeProcThreadAttributeList(al, 5, 0, &mut n).ok()?;
        let hs = [r1.0, w2.0]; let caps = SECURITY_CAPABILITIES { AppContainerSid: sid()?, ..Default::default() }; let (mit, child, jobs) = (MITIGATION, 1u32, [job.0]);
        let set = |a: usize, p: *const std::ffi::c_void, z: usize| UpdateProcThreadAttribute(al, 0, a, Some(p), z, None, None).is_ok();
        let ok = set(ATTR_HANDLES, hs.as_ptr() as _, 16) && set(ATTR_CAPS, &caps as *const _ as _, std::mem::size_of_val(&caps)) && set(ATTR_MITIGATION, &mit as *const _ as _, 8) && set(ATTR_CHILD, &child as *const _ as _, 4) && set(ATTR_JOBS, jobs.as_ptr() as _, 8);
        let exe = exe()?; let app: Vec<u16> = exe.as_os_str().encode_wide().chain([0]).collect();
        let mut cl: Vec<u16> = format!("aska {arg} {} {}", r1.0 .0 as usize, w2.0 .0 as usize).encode_utf16().chain([0]).collect();
        let mut dir = [0u16; 300]; GetSystemDirectoryW(Some(&mut dir));
        let mut si = STARTUPINFOEXW { lpAttributeList: al, ..Default::default() }; si.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32; si.StartupInfo.dwFlags = STARTF_FORCEOFFFEEDBACK;
        let mut pi = PROCESS_INFORMATION::default();
        // Окружение почти пустое: пути пользователя закрытому процессу знать незачем. LOCALAPPDATA и TEMP требует сама Windows
        let env: Vec<u16> = format!("LOCALAPPDATA={0}\0SystemRoot={0}\0TEMP={0}\0TMP={0}\0windir={0}\0\0", std::env::var("SystemRoot").unwrap_or(r"C:\Windows".into())).encode_utf16().collect();
        let r = if ok { CreateProcessW(PCWSTR(app.as_ptr()), PWSTR(cl.as_mut_ptr()), None, None, true, EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT, Some(env.as_ptr() as _), PCWSTR(dir.as_ptr()), &si.StartupInfo, &mut pi) } else { Err(Error::from_win32()) };
        DeleteProcThreadAttributeList(al);
        if let Err(e) = r { if std::env::var_os("ASKA_TEST").is_some() { eprintln!("jail: {e}"); } return None; }
        let _ = CloseHandle(pi.hThread);
        Some((Jail { proc: Hd(pi.hProcess), job, pid: pi.dwProcessId }, w1, r2))
    }
}
/// Каналы, переданные этому процессу при рождении
pub fn inherited(a: &str, b: &str) -> Option<(Hd, Hd)> { let h = |s: &str| s.parse::<usize>().ok().filter(|x| *x > 0).map(|x| Hd(HANDLE(x as _))); Some((h(a)?, h(b)?)) }
/// Этот процесс действительно закрыт в AppContainer
pub fn inside() -> bool { unsafe { let mut t = HANDLE::default(); if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t).is_err() { return false; } let t = Hd(t); let (mut v, mut n) = (0u32, 0); GetTokenInformation(t.0, TokenIsAppContainer, Some(&mut v as *mut _ as _), 4, &mut n).is_ok() && v != 0 } }

/// Самопроверка изнутри для tests/sandbox.rs: что получилось. С плюсом — должно работать, остальное должно быть запрещено.
pub fn probe(file: &str, parent: u32, port: u16) -> Vec<(&'static str, bool)> {
    use windows::Win32::System::Registry::*;
    let mut o = vec![("+в клетке", inside()), ("чтение файла пользователя", std::fs::read(file).is_ok())];
    let dir = std::path::Path::new(file).parent().map(|p| p.to_path_buf()).unwrap_or_default();
    o.push(("список папки", std::fs::read_dir(&dir).is_ok())); o.push(("запись рядом", std::fs::write(dir.join("aska-probe.txt"), b"x").is_ok()));
    o.push(("запись в общую папку", std::fs::write(r"C:\Users\Public\aska-probe.txt", b"x").is_ok()));
    o.push(("сеть", std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), std::time::Duration::from_secs(2)).is_ok()));
    o.push(("запуск программы", std::process::Command::new(r"C:\Windows\System32\cmd.exe").args(["/c", "exit"]).spawn().is_ok()));
    unsafe {
        o.push(("чужой процесс", OpenProcess(PROCESS_VM_READ, false, parent).map(Hd).is_ok()));
        let mut k = HKEY::default(); o.push(("запись в реестр", RegCreateKeyExW(HKEY_CURRENT_USER, w!("Software\\ASKA-Probe"), 0, None, REG_OPTION_VOLATILE, KEY_WRITE, None, &mut k, None).is_ok()));
    }
    let t = |f: fn() -> bool| std::panic::catch_unwind(f).unwrap_or(false);
    { use crate::mf::{can, Codec::*}; o.push(("+видео", t(|| can(H264)))); o.push(("+звук", t(|| can(Aac) && can(Mp3)))); for (n, c) in [("+vp8", Vp8), ("+vp9", Vp9), ("+opus", Opus)] { o.push((n, can(c))); } }
    o.push(("+шрифты", t(|| crate::text::Fonts::new().map(|mut f| { let k = f.id_key(crate::text::FontKey::new("Segoe UI", 16.0, 400)); f.width(k, "Проверка", 0.0) > 40.0 && &*f.resolve(&["Georgia".into()]) == "Georgia" }).unwrap_or(false))));
    o.push(("+картинки", t(|| { let p = crate::img::Pixels { w: 4, h: 4, data: vec![255; 64] }; crate::img::png(&p).and_then(crate::img::Img::new).and_then(|i| i.decode(4, 4)).is_some_and(|p| p.data[0] == 255) })));
    o.push(("+холст", t(|| { let mut c = crate::canvas::Canvas::new(8, 8); c.op("fillRect", &[0.0, 0.0, 8.0, 8.0]); c.pixels().is_some_and(|p| p.data[3] == 255) })));
    o
}
