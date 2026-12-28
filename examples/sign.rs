//! Подпись обновлений. Ключ лежит вне репозитория: в папке .aska профиля пользователя.
//!   cargo run --profile fast --example sign -- new                    создать ключ (только если его ещё нет)
//!   cargo run --profile fast --example sign -- 0.6.0 путь\\aska.exe   подписать опубликованный выпуск
use aska::update::{newer, notes, read, sign, Sha, LOG};
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect(); let dir = std::path::PathBuf::from(std::env::var_os("USERPROFILE").expect("нет USERPROFILE")).join(".aska"); let file = dir.join("update.key");
    match a.iter().map(|s| s.as_str()).collect::<Vec<_>>()[..] {
        ["new"] => {
            use std::io::Write; std::fs::create_dir_all(&dir).unwrap(); let (s, p) = sign::pair().unwrap();
            std::fs::OpenOptions::new().write(true).create_new(true).open(&file).expect("ключ уже есть, новый не создан").write_all(s.as_bytes()).unwrap();
            std::fs::write("assets/update.pub", p + "\n").unwrap(); println!("Закрытый ключ: {}\nСделайте его копию: без него нельзя выпустить обновление", file.display());
        }
        [v, exe] => {
            let key = std::fs::read_to_string(&file).expect("нет закрытого ключа"); let b = std::fs::read(exe).unwrap(); assert!(b.starts_with(b"MZ"), "это не программа Windows"); let mut h = Sha::new(); h.add(&b);
            let log = LOG.replace('\r', ""); let n = notes(&log); assert_eq!(n[0].version, v, "в docs/CHANGELOG.md другая версия"); assert!(!n.iter().any(|x| newer(&x.version, v)));
            let t = format!("aska-update 1\nversion {v}\nsize {}\nsha256 {}\n\n{}", b.len(), h.hex(), &log[log.find("## ").unwrap()..]); let s = format!("signature {}\n{t}", sign::make(&key, &t).expect("ключ не подошёл"));
            read(&s, include_str!("../assets/update.pub").trim()).expect("закрытый ключ не от этого браузера"); std::fs::create_dir_all("updates").unwrap(); std::fs::write("updates/latest.txt", s).unwrap(); println!("Подписано: updates/latest.txt");
        }
        _ => println!("sign new | sign <версия> <aska.exe>"),
    }
}
