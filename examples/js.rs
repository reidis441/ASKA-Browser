//! Запуск скриптов без окна: проверка и замеры движка JavaScript.
use aska::js::{bind::Host, lib::m, vm::*};
fn main() {
    let r = std::thread::Builder::new().stack_size(64 << 20).spawn(|| {
        let mut bad = 0;
        // Файлы выполняются в одной среде: 00-lang.js заводит общие функции проверки
        let mut vm = Vm::new(Host::default()); let g = vm.global;
        m(&mut vm, g, "print", 1, |vm, _, a| { let mut o = vec![]; for v in vm.argv(a) { o.push(vm.string(&v)?); } println!("{}", o.join(" ")); Ok(Value::Undef) });
        m(&mut vm, g, "gc", 0, |vm, _, _| { vm.gc(); Ok(Value::Undef) });
        for f in std::env::args().skip(1) {
            let s = std::fs::read_to_string(&f).unwrap(); let t = std::time::Instant::now(); vm.limit(60000);
            let r = if f.ends_with(".mjs") { let u = "https://t.local/m.js"; vm.mods.base = u.into(); let p = aska::js::import_url(&mut vm, u); vm.keep.push(Value::Obj(p)); aska::js::loaded(&mut vm, u, Ok(s)); Ok(Value::Undef) } else { vm.eval(&s, &f) };
            if let Err(e) = r { println!("ИСКЛЮЧЕНИЕ {}", vm.describe(&e)); bad += 1; }
            for e in vm.run_jobs() { println!("НЕОБРАБОТАНО {}", vm.describe(&e)); bad += 1; }
            eprintln!("{f}: {:?}", t.elapsed());
        }
        bad
    }).unwrap().join(); std::process::exit(match r { Ok(0) => 0, _ => 1 });
}
