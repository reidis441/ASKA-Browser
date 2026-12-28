//! Вшивает в .exe значок, манифест и сведения о версии через rc.exe из Windows SDK.
use std::path::{Path, PathBuf};
fn main() {
    println!("cargo:rerun-if-changed=assets"); println!("cargo:rerun-if-changed=build.rs"); println!("cargo:rerun-if-env-changed=CARGO_PKG_VERSION");
    // Проверочная сборка (профиль fast): только в ней действуют обходы для автоматических проверок
    println!("cargo:rustc-check-cfg=cfg(lab)"); if std::env::var("OUT_DIR").unwrap().split(['\\', '/']).any(|p| p == "fast") { println!("cargo:rustc-cfg=lab"); }
    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()); let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let ver = std::env::var("CARGO_PKG_VERSION").unwrap(); let n = format!("{},0", ver.split('-').next().unwrap().replace('.', ","));
    // Media Foundation загружается только там, где играет видео: главный процесс остаётся лёгким, а Windows без неё (выпуск N) всё равно запускает браузер
    for k in ["bin=aska", "examples", "tests"] { println!("cargo:rustc-link-arg-{k}=/DELAYLOAD:mfplat.dll"); println!("cargo:rustc-link-arg-{k}=delayimp.lib"); }
    let Some(rc) = find() else { println!("cargo:warning=rc.exe не найден: сборка без значка"); return };
    let esc = |p: &Path| p.display().to_string().replace('\\', "\\\\");
    for (bin, name, file) in [("aska", "ASKA", "aska.exe"), ("aska-setup", "Установка ASKA", "ASKA-Setup.exe")] {
        let mf = out.join(format!("{bin}.manifest"));
        std::fs::write(&mf, r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0"><trustInfo xmlns="urn:schemas-microsoft-com:asm.v3"><security><requestedPrivileges><requestedExecutionLevel level="asInvoker" uiAccess="false"/></requestedPrivileges></security></trustInfo><compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1"><application><supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/></application></compatibility><application xmlns="urn:schemas-microsoft-com:asm.v3"><windowsSettings><dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness><longPathAware xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">true</longPathAware><heapType xmlns="http://schemas.microsoft.com/SMI/2020/WindowsSettings">SegmentHeap</heapType></windowsSettings></application><dependency><dependentAssembly><assemblyIdentity type="win32" name="Microsoft.Windows.Common-Controls" version="6.0.0.0" processorArchitecture="*" publicKeyToken="6595b64144ccf1df" language="*"/></dependentAssembly></dependency></assembly>"#).unwrap();
        let s = format!("#pragma code_page(65001)\n1 ICON \"{}\"\n1 24 \"{}\"\n1 VERSIONINFO\nFILEVERSION {n}\nPRODUCTVERSION {n}\nBEGIN\nBLOCK \"StringFileInfo\"\nBEGIN\nBLOCK \"041904B0\"\nBEGIN\nVALUE \"FileDescription\", \"{name}\"\nVALUE \"ProductName\", \"ASKA\"\nVALUE \"CompanyName\", \"ASKA\"\nVALUE \"FileVersion\", \"{ver}\"\nVALUE \"ProductVersion\", \"{ver}\"\nVALUE \"OriginalFilename\", \"{file}\"\nEND\nEND\nBLOCK \"VarFileInfo\"\nBEGIN\nVALUE \"Translation\", 0x419, 1200\nEND\nEND\n", esc(&root.join("assets/aska.ico")), esc(&mf));
        let (rcf, res) = (out.join(format!("{bin}.rc")), out.join(format!("{bin}.res")));
        std::fs::write(&rcf, s).unwrap();
        let o = std::process::Command::new(&rc).args(["/nologo", "/fo"]).arg(&res).arg(&rcf).output().unwrap();
        if o.status.success() { println!("cargo:rustc-link-arg-bin={bin}={}", res.display()); if bin == "aska" { println!("cargo:rustc-link-arg-examples={}", res.display()); } } else { println!("cargo:warning=rc: {}", String::from_utf8_lossy(&o.stdout).replace('\n', " ")); }
    }
}
fn find() -> Option<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(PathBuf::from(std::env::var_os("ProgramFiles(x86)")?).join(r"Windows Kits\10\bin")).ok()?.flatten().map(|e| e.path().join(r"x64\rc.exe")).filter(|p| p.exists()).collect();
    v.sort(); v.pop()
}
