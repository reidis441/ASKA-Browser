//! Встроенные страницы aska://. Команды идут через aska://do/<ключ>/...; ключ случайный для каждого запуска, сайты его не знают.
use crate::download::{Dl, State};
use crate::engine::esc;
use crate::net::{NetErr, VERSION};
use crate::pass::Vault;
use crate::update::{newer, notes as log, Note, Release, LOG};
use crate::store::*;
use crate::url::{form_encode, Url};
use std::fmt::Write;
use std::sync::{atomic::Ordering::Relaxed, Arc};

const CSS: &str = ":root{--b:#0a0b0f;--f:#eceef4;--d:#9096a5;--c:#12141a;--l:#1d2029;--k:#1f222c;--e:#2a2e3a;--t:#23262f;--a:#5c6170;--w:#fff}
@media(prefers-color-scheme:light){:root{--b:#f4f5f8;--f:#1b1d24;--d:#5d6372;--c:#fff;--l:#e2e4ea;--k:#eef0f4;--e:#d3d6de;--t:#dfe2e8;--a:#8c92a0;--w:#0e1015}}
html{background:var(--b);color:var(--f);font:15px/1.5 'Segoe UI',sans-serif}body{margin:0 auto;max-width:860px;padding:44px 28px 80px}
h1{font-size:30px;font-weight:600;margin:0 0 6px}h2{font-size:14px;font-weight:600;color:var(--d);margin:34px 0 10px}
p{margin:6px 0}.dim{color:var(--d)}.sm{font-size:13px}a{color:var(--f);text-decoration:none}
.row{display:flex;align-items:center;gap:14px;padding:13px 18px;background:var(--c);border:1px solid var(--l);border-radius:14px;margin:8px 0}
.g{flex:1;min-width:0}.t{overflow:hidden;white-space:nowrap;text-overflow:ellipsis}
.b{display:inline-block;padding:7px 15px;border-radius:99px;background:var(--k);border:1px solid var(--e);font-size:13px;white-space:nowrap}
.w{background:var(--w);color:var(--b);border-color:var(--w);font-weight:600}.x{color:var(--d);padding:4px 8px}
.bar{height:5px;border-radius:9px;background:var(--t);margin-top:9px;overflow:hidden}.bar div{height:5px;border-radius:9px;background:var(--w)}
.e{text-align:center;color:var(--a);padding:70px 0}form{margin:0}label{display:flex;align-items:center;gap:14px;flex:1}
input[type=checkbox],input[type=radio]{width:19px;height:19px;margin:0;flex:none}
textarea{width:100%;height:380px;box-sizing:border-box;background:var(--c);color:var(--f);border:1px solid var(--e);border-radius:16px;padding:16px;font:15px/1.6 'Segoe UI'}
button{padding:9px 20px;border-radius:99px;background:var(--w);color:var(--b);border:0;font:600 14px 'Segoe UI'}
.h{display:flex;align-items:flex-end;gap:12px;margin-bottom:22px}.tm{width:44px;color:var(--a);font-size:13px;flex:none}
.i{width:100%;box-sizing:border-box;background:var(--c);color:var(--f);border:1px solid var(--e);border-radius:99px;padding:10px 18px;font:15px 'Segoe UI'}.f{display:flex;gap:10px;align-items:center;margin:10px 0}.f .i{flex:1;min-width:0}
.s{background:var(--c);border:1px solid var(--l);border-radius:18px;padding:16px 18px;margin:12px 0}.s .f{margin:12px 0 0}.n{font-weight:600}.u{margin:10px 0 2px;padding-left:20px}.u li{margin:5px 0}.r{border-top:1px solid var(--l);margin-top:14px;padding-top:4px}.r label{padding:9px 0}pre{white-space:pre-wrap;background:var(--c);border:1px solid var(--l);border-radius:14px;padding:14px 18px;font:13px/1.5 'Segoe UI';color:var(--d)}";
fn page(title: &str, body: &str) -> String { format!("<!doctype html><title>{0}</title><style>{CSS}</style><body>{body}", esc(title)) }
fn head(t: &str, sub: &str, act: &str) -> String { format!("<div class=h><div class=g><h1>{t}</h1><p class=dim>{sub}</p></div>{act}</div>") }

pub fn size(b: u64) -> String { let f = b as f64; if b < 1024 { format!("{b} Б") } else if b < 1 << 20 { format!("{:.0} КБ", f / 1024.0) } else if b < 1 << 30 { format!("{:.1} МБ", f / 1048576.0).replace('.', ",") } else { format!("{:.2} ГБ", f / 1073741824.0).replace('.', ",") } }
fn left(s: u64) -> String { if s < 60 { format!("{} с", s.max(1)) } else if s < 3600 { format!("{} мин", s.div_ceil(60)) } else { format!("{} ч {} мин", s / 3600, s % 3600 / 60) } }
fn plural(n: usize, a: &str, b: &str, c: &str) -> String { let (x, y) = (n % 10, n % 100); format!("{n} {}", if x == 1 && y != 11 { a } else if (2..5).contains(&x) && !(12..15).contains(&y) { b } else { c }) }

pub fn downloads(l: &[Arc<Dl>], key: &str, dir: &str) -> String {
    let mut o = head("Загрузки", &format!("Папка: {}", esc(dir)), &format!("<a class=b href='aska://do/{key}/dl-dir'>Открыть папку</a>{}", if l.iter().any(|d| !d.active()) { format!("<a class=b href='aska://do/{key}/dl-clear'>Убрать готовые</a>") } else { String::new() }));
    if l.is_empty() { o += "<div class=e>Здесь появятся файлы, которые вы скачаете.<br>Если сеть пропадёт, загрузка подождёт и продолжится с того же места.</div>"; }
    for d in l {
        let (got, tot, sp) = (d.got(), d.total.load(Relaxed), d.speed.load(Relaxed));
        let st = d.state();
        let vol = if tot > 0 { format!("{} из {}", size(got), size(tot)) } else { size(got) };
        let (info, acts): (String, Vec<(&str, &str, bool)>) = match &st {
            State::Active => (format!("{vol} · {}/с{}", size(sp), if tot > got && sp > 0 { format!(" · осталось {}", left((tot - got) / sp)) } else { String::new() }) + &{ let c = d.conns.load(Relaxed); if c > 1 { format!(" · {}", plural(c, "поток", "потока", "потоков")) } else { String::new() } }, vec![("dl-pause", "Пауза", false), ("dl-del", "Отменить", false)]),
            State::Waiting => (format!("{vol} · нет сети, продолжу сам"), vec![("dl-pause", "Пауза", false), ("dl-del", "Отменить", false)]),
            State::Paused => (format!("{vol} · на паузе"), vec![("dl-go", "Продолжить", true), ("dl-del", "Удалить", false)]),
            State::Done => (size(tot.max(got)), vec![("dl-open", "Открыть", true), ("dl-show", "В папке", false), ("dl-del", "Убрать", false)]),
            State::Failed(e) => (format!("Ошибка: {}", esc(e)), vec![("dl-go", "Повторить", true), ("dl-del", "Удалить", false)]),
        };
        let bar = if st != State::Done && tot > 0 { format!("<div class=bar><div style='width:{:.1}%{}'></div></div>", got as f64 * 100.0 / tot as f64, if st == State::Active { "" } else { ";background:#6b7080" }) } else { String::new() };
        let _ = write!(o, "<div class=row><div class=g><div class=t>{}</div><div class='dim sm t'>{info} · {}</div>{bar}</div>", esc(&d.name()), esc(&d.url.display_host()));
        for (c, t, w) in acts { let _ = write!(o, "<a class='b{}' href='aska://do/{key}/{c}?id={}'>{t}</a>", if w { " w" } else { "" }, d.id); }
        o += "</div>";
    }
    page("Загрузки", &o)
}
pub fn history(s: &Store, key: &str, q: &str) -> String {
    let mut o = head("История", "Хранится только на этом компьютере в зашифрованном виде", &if s.hist.is_empty() { String::new() } else { format!("<a class=b href='aska://do/{key}/clear-history'>Очистить</a>") });
    let _ = write!(o, "<form action='aska://history'><input name=q value='{}' placeholder='Поиск в истории' class=i></form>", esc(q));
    let ql = q.to_lowercase();
    let (mut day, mut n) = (String::new(), 0);
    for r in s.hist.iter().rev().filter(|r| ql.is_empty() || r.url.to_lowercase().contains(&ql) || r.title.to_lowercase().contains(&ql)).take(400) {
        let d = date(r.time); if d != day { let _ = write!(o, "<h2>{d}</h2>"); day = d; }
        let l = local_time(r.time); n += 1;
        let host = Url::parse(&r.url).map(|u| u.display_host()).unwrap_or_default();
        let _ = write!(o, "<div class=row style='padding:9px 16px'><span class=tm>{:02}:{:02}</span><a class='g t' href='{}'>{} <span class='dim sm'>{}</span></a><a class=x href='aska://do/{key}/forget?t={}&u={}'>✕</a></div>", l.4, l.5, esc(&r.url), esc(if r.title.is_empty() { &r.url } else { &r.title }), esc(&host), r.time, form_encode(&r.url));
    }
    if n == 0 { o += "<div class=e>Пусто</div>"; }
    page("История", &o)
}
pub fn bookmarks(s: &Store, key: &str) -> String {
    let mut o = head("Закладки", "Добавить открытую страницу: звёздочка в адресной строке или Ctrl+D", &format!("<a class=b href='aska://do/{key}/marks-in'>Импорт</a><a class=b href='aska://do/{key}/marks-out'>Экспорт</a>"));
    if s.marks.is_empty() { o += "<div class=e>Закладок пока нет</div>"; }
    for r in s.marks.iter().rev() { let _ = write!(o, "<div class=row><a class='g t' href='{0}'>{1}<div class='dim sm t'>{2}</div></a><a class=x href='aska://do/{key}/unmark?u={3}'>✕</a></div>", esc(&r.url), esc(&r.title), esc(&Url::parse(&r.url).map(|u| u.display()).unwrap_or_default()), form_encode(&r.url)); }
    page("Закладки", &o)
}
pub fn notes(s: &Store, key: &str, saved: bool) -> String {
    page("Заметки", &(head("Заметки", if saved { "Сохранено" } else { "Видны только вам, хранятся на этом компьютере зашифрованными" }, "") + &format!("<form method=post action='aska://do/{key}/notes'><textarea name=t placeholder='Запишите что-нибудь'>{}</textarea><p style='margin-top:14px'><button>Сохранить</button></p></form>", esc(&s.notes))))
}
pub fn settings(c: &Cfg, key: &str, upd: &str) -> String {
    let (row, glass, wall, mut c, folder) = (c.row, c.glass, c.wall, c.clone(), esc(&c.dir.display().to_string()));
    let mut o = head("Настройки", "", "") + "<h2>Поиск</h2>";
    for (i, e) in ENGINES.iter().enumerate() { let _ = write!(o, "<a class=row href='aska://do/{key}/engine?v={i}'><span style='width:17px;height:17px;border-radius:99px;border:{}'></span><span class=g>{}<div class='dim sm'>{}</div></span></a>", if i == c.engine { "6px solid var(--w);width:7px;height:7px" } else { "1px solid var(--a)" }, e.0, e.2); }
    let mut sec = |o: &mut String, t: &str, l: &[(&str, &str, &str)]| {
        if !t.is_empty() { let _ = write!(o, "<h2>{t}</h2>"); }
        for (k, n, d) in l { let on = *c.flag(k).unwrap(); let _ = write!(o, "<form action='aska://do/{key}/set'><input type=hidden name=k value={k}><div class=row><label><span class=g>{n}<div class='dim sm'>{d}</div></span><input type=checkbox name=v{}></label></div></form>", if on { " checked" } else { "" }); }
    };
    sec(&mut o, "Оформление", &[("dark", "Тёмная тема", "Для браузера и сайтов, которые её поддерживают. Выключите — всё станет светлым")]);
    let pick = |o: &mut String, name: &str, hint: &str, cmd: &str, l: &[(&str, &str)], cur: &str| { let _ = write!(o, "<div class=row><span class=g>{name}<div class='dim sm'>{hint}</div></span>"); for (v, t) in l { let _ = write!(o, "<a class='b{}' style='padding-left:12px;padding-right:12px;margin-left:4px' href='aska://do/{key}/{cmd}?v={v}'>{t}</a>", if *v == cur { " w" } else { "" }); } *o += "</div>"; };
    pick(&mut o, "Вкладки и адресная строка", "Жидкое стекло: страница просвечивает сквозь панель", "glass", &[("0", "Сплошные"), ("1", "Матовые"), ("2", "Стекло"), ("3", "Прозрачные")], &glass.to_string());
    sec(&mut o, "", &[("hide", "Скрывать панель", "Вкладки и адресная строка выезжают, когда курсор приближается к верхнему краю окна")]);
    pick(&mut o, "Картинка стартовой страницы", "Своя картинка копируется в папку браузера и никуда не отправляется", "wall", &[("0", "ASKA"), ("1", "Своя слева"), ("2", "Своя на весь экран")], &wall.to_string());
    if crate::store::wall().exists() { let _ = write!(o, "<div class=row><span class=g>Своя картинка<div class='dim sm'>JPG, PNG, WebP или BMP до 32 МБ</div></span><a class=b href='aska://do/{key}/wall?v={}&new=1'>Выбрать другую</a></div>", wall.max(1)); }
    sec(&mut o, "Безопасность и приватность", &[("block", "Блокировать трекеры и рекламу", "Сторонние счётчики не загружаются вовсе: страницы открываются быстрее"), ("history", "Сохранять историю", "Нужна для подсказок в адресной строке"), ("passwords", "Менеджер паролей", "Предлагает сохранить пароль и подставить его при входе. Хранятся зашифрованными на этом компьютере"), ("hello", "Подтверждать показ паролей", "Перед показом и копированием пароля Windows попросит PIN, отпечаток или лицо, если они настроены"), ("sites", "Не выходить из аккаунтов", "Данные сайтов хранятся зашифрованными на этом компьютере. Если выключить, они исчезнут при закрытии браузера"), ("session", "Открывать прошлые вкладки при запуске", "Адреса хранятся зашифрованными")]);
    let _ = write!(o, "<div class=row><span class=g>Данные сайтов<div class='dim sm'>Входы на сайты, их настройки, cookie и сохранённые файлы. Данные одного сайта стираются в меню щита</div></span><a class=b href='aska://do/{key}/clear-data'>Очистить сейчас</a></div>");
    let _ = write!(o, "<div class=row><span class=g>Пароли<div class='dim sm'>Сохранённые входы и отдельные правила для каждого сайта</div></span><a class=b href='aska://passwords'>Открыть</a></div>");
    sec(&mut o, "Страницы", &[("images", "Показывать картинки", "Выключите, чтобы сэкономить трафик"), ("js", "Выполнять JavaScript", "Без него страницы открываются быстрее, но часть сайтов не работает. Действует после обновления страницы")]);
    let _ = write!(o, "<div class=row><span class=g>Видео в ряд на YouTube<div class='dim sm'>Сетка главной и подписок; масштаб страницы не меняется. Есть и в меню щита</div></span>"); for n in std::iter::once(0).chain(ROWS) { let t = if n == 0 { "Авто".into() } else { n.to_string() }; let _ = write!(o, "<a class='b{}' style='padding-left:12px;padding-right:12px;margin-left:4px' href='aska://do/{key}/row?v={n}'>{t}</a>", if n == row { " w" } else { "" }); } o += "</div>";
    sec(&mut o, "Плитки и часы", &[("art", "Анимация", "Останавливается сама, когда окно не активно"), ("clock", "Часы", "Время и дата в углу"), ("tiles", "Плитки сайтов", "Быстрый доступ под строкой поиска")]);
    let _ = write!(o, "<h2>Загрузки</h2><div class=row><span class=g>Папка<div class='dim sm t'>{}</div></span><a class=b href='aska://do/{key}/pick-dir'>Изменить</a></div>", folder);
    sec(&mut o, "О программе", &[("updates", "Проверять обновления", "Раз в 6 часов на GitHub, больше никуда")]);
    let _ = write!(o, "<div class=row><span class=g>ASKA {VERSION}<div class='dim sm'>{}</div></span><a class=b href='aska://updates'>Центр обновлений</a></div>", esc(upd));
    page("Настройки", &o)
}
pub fn error(target: &Url, e: &NetErr, key: &str) -> String {
    let host = esc(&target.display_host());
    let (t, d, extra) = match e {
        NetErr::Offline => ("Нет подключения к интернету", "Проверьте кабель или Wi-Fi. Как только сеть появится, страница откроется сама.".to_string(), String::new()),
        NetErr::Dns => ("Сайт не найден", format!("Адрес {host} не существует, или в нём опечатка."), String::new()),
        NetErr::Cert(_) => ("Соединение не защищено", format!("{}. Кто-то может выдавать себя за {host}, поэтому ASKA не открыла страницу. Обойти эту защиту нельзя.", esc(&e.to_string())), String::new()),
        NetErr::Insecure(u) => ("Сайт не поддерживает защищённое соединение", format!("Всё, что вы увидите и введёте на {host}, смогут прочитать другие в этой сети. Не вводите там пароли."), format!("<a class=b href='aska://do/{key}/http?u={}'>Всё равно открыть</a>", form_encode(u))),
        _ => ("Страница не открылась", format!("{host}: {}.", esc(&e.to_string()).to_lowercase()), String::new()),
    };
    page(&target.display_host(), &format!("<div style='text-align:center;padding-top:16vh'><h1>{t}</h1><p class=dim style='max-width:520px;margin:14px auto 28px'>{d}</p><p><a class='b w' href='aska://do/{key}/retry'>Повторить</a> {extra}</p></div>"))
}
pub fn crashed(key: &str) -> String { page("Сбой страницы", &format!("<div style='text-align:center;padding-top:16vh'><h1>Страница сломалась</h1><p class=dim style='margin:14px auto 28px'>Движок не справился с этой страницей. Остальные вкладки работают.</p><p><a class='b w' href='aska://do/{key}/retry'>Попробовать ещё раз</a></p></div>")) }

#[cfg(test)]
mod tests { use super::*;
    #[test] fn texts() { assert_eq!(size(1536), "2 КБ"); assert_eq!(size(5 << 20), "5,0 МБ"); assert_eq!(plural(21, "поток", "потока", "потоков"), "21 поток"); assert_eq!(plural(12, "а", "б", "в"), "12 в"); }
    #[test] fn no_injection() { let u = Url::parse("https://a.com/").unwrap(); let mut s = Store::load_empty(); s.hist = vec![Rec { url: u.to_string(), title: "<script>x</script>'\"".into(), time: 1 }]; let h = history(&s, "k", "'><b>"); assert!(!h.contains("<script>") && !h.contains("'><b>")); }
}

// ---------- Пароли ----------
/// Центр обновлений. up — состояние словами, new — найденная версия, load — сколько скачано, ready — осталось перезапустить
pub fn updates(key: &str, up: &str, new: Option<&Release>, load: Option<(u64, u64)>, ready: bool) -> String {
    let card = |n: &Note, tag: &str| format!("<div class=s><div class=f style='margin:0'><span class=g><span class=n>ASKA {}</span>{}</span><span class='dim sm'>{}</span></div><p class='dim sm'>{}</p><ul class=u>{}</ul></div>", esc(&n.version), if n.title.is_empty() { String::new() } else { format!(" — {}", esc(&n.title)) }, tag, esc(&n.date), n.items.iter().map(|i| format!("<li>{}</li>", esc(i))).collect::<String>());
    let btn = |c: &str, t: &str, w: &str| format!("<a class='b{w}' href='aska://do/{key}/{c}'>{t}</a>");
    let mut o = head("Центр обновлений", &format!("У вас ASKA {VERSION}"), "");
    let (act, bar) = match (load, ready) { (Some((a, b)), _) => (String::new(), format!("<div class=bar><div style='width:{}%'></div></div><div class='dim sm' style='margin-top:6px'>{} из {}</div>", a * 100 / b.max(1), size(a), size(b))), (_, true) => (btn("upgrade", "Перезапустить", " w"), String::new()), _ if new.is_some() => (btn("upgrade", "Обновить", " w"), String::new()), _ => (btn("update", "Проверить", ""), String::new()) };
    let _ = write!(o, "<div class=row><span class=g>{}{bar}<div class='dim sm'>{}</div></span>{act}</div>", esc(up), if ready { "Открытые вкладки вернутся на место" } else { "Каждое обновление подписано. Файл с неверной подписью ASKA не установит" });
    let mine = log(LOG);
    if let Some(r) = new { let l: Vec<&Note> = r.notes.iter().filter(|n| newer(&n.version, VERSION) && !newer(&n.version, &r.version)).collect(); let _ = write!(o, "<h2>Что даст обновление</h2>"); for n in &l { o += &card(n, "Новая"); } if l.is_empty() { let _ = write!(o, "<div class=s>ASKA {}</div>", esc(&r.version)); } }
    o += "<h2>Сейчас у вас</h2>"; for n in mine.iter().filter(|n| n.version == VERSION) { o += &card(n, "Установлена"); }
    o += "<h2>Прошлые версии</h2>"; for n in mine.iter().filter(|n| newer(VERSION, &n.version)) { o += &card(n, ""); }
    page("Центр обновлений", &o)
}
fn input(name: &str, val: &str, hint: &str) -> String { format!("<input class=i name={name} value='{}' placeholder='{hint}' autocomplete=off spellcheck=false>", esc(val)) }
/// q — параметры адреса: q — поиск, show — показанная запись, edit — правка, new — добавление, set — открытые правила сайта
pub fn passwords(v: &Vault, key: &str, q: &dyn Fn(&str) -> String, on: bool) -> String {
    let (find, set) = (q("q"), q("set")); let num = |k: &str| q(k).parse::<u64>().ok(); let (show, edit) = (num("show"), num("edit"));
    let mut o = head("Пароли", "Зашифрованы вашей учётной записью Windows и никуда не отправляются", "<a class=b href='aska://passwords?move=1'>Перенос</a><a class='b w' href='aska://passwords?new=1'>Добавить</a>");
    if q("move") == "1" { let _ = write!(o, "<div class=s><div class=n>Перенос паролей</div><p class='dim sm'>Импорт берёт файл CSV, который сохраняют Chrome, Edge, Firefox и менеджеры паролей. Уже сохранённые входы не меняются.</p><p class='dim sm'>Экспорт записывает такой же файл. Он не зашифрован: любой, кто его откроет, увидит все пароли. Удалите его сразу после переноса.</p><div class=f><a class='b w' href='aska://do/{key}/pw-in'>Импорт из файла</a><a class=b href='aska://do/{key}/pw-out'>Экспорт в файл</a><a class=b href='aska://passwords'>Закрыть</a></div></div>"); }
    if !on { let _ = write!(o, "<div class=row><span class=g>Менеджер паролей выключен<div class='dim sm'>Сохранённое на месте, но на сайтах пароли не предлагаются</div></span><a class=b href='aska://settings'>Настройки</a></div>"); }
    if v.broken { o += "<div class=row><span class=g>Файл паролей не читается<div class='dim sm'>Он зашифрован другой учётной записью Windows. ASKA его не изменяет, новые пароли пока не сохраняются</div></span></div>"; }
    if q("new") == "1" { let _ = write!(o, "<form class=s method=post action='aska://do/{key}/pw-add'><div class=n>Новый пароль</div><div class=f>{}</div><div class=f>{}</div><div class=f>{}</div><p class='dim sm'>Пароль уже придуман: случайный и надёжный. Можно вписать свой</p><div class=f><button>Сохранить</button><a class=b href='aska://passwords'>Отмена</a></div></form>", input("s", &q("s"), "Адрес сайта"), input("n", "", "Имя, почта или телефон"), input("p", &crate::pass::invent(18), "Пароль")); }
    if !v.logins.is_empty() { let _ = write!(o, "<form action='aska://passwords'>{}</form>", input("q", &find, "Найти сайт или имя")); }
    let low = find.to_lowercase(); let name = |s: &str| Url::parse(s).map(|u| if u.scheme == "https" && u.port.is_none() { u.display_host() } else { format!("{}://{}{}", u.scheme, u.display_host(), u.port.map(|p| format!(":{p}")).unwrap_or_default()) }).unwrap_or_default();
    let mut sites: Vec<(String, &str)> = v.logins.iter().map(|l| l.site.as_str()).chain(v.rules.iter().map(|r| r.0.as_str())).filter(|s| low.is_empty() || name(s).to_lowercase().contains(&low) || v.of(s).iter().any(|l| l.user.to_lowercase().contains(&low))).map(|s| (name(s).trim_start_matches("www.").to_lowercase(), s)).collect(); sites.sort(); sites.dedup();
    for (_, s) in &sites {
        let l = v.of(s); let open = set == **s; let u = form_encode(s); let rule = v.rule(s);
        let _ = write!(o, "<div class=s><div class=f style='margin:0'><span class='g t n'>{}</span><a class='b' href='aska://passwords{}'>Настройки сайта</a></div>", esc(&name(s)), if open { String::new() } else { format!("?set={u}") });
        if l.is_empty() { o += if rule.save { "<p class='dim sm'>Сохранённых паролей нет</p>" } else { "<p class='dim sm'>Сохранять пароль не предлагается</p>" }; }
        for p in l {
            let id = p.id; if edit == Some(id) { let _ = write!(o, "<form method=post action='aska://do/{key}/pw-edit'><input type=hidden name=id value={id}><div class=f>{}{}</div><div class=f><button>Сохранить</button><a class=b href='aska://passwords'>Отмена</a><span class=g></span><a class=b href='aska://do/{key}/pw-del?id={id}'>Удалить</a></div></form>", input("n", &p.user, "Имя"), input("p", &p.pass, "Пароль")); continue; }
            let seen = show == Some(id); let user = if p.user.is_empty() { "Без имени" } else { &p.user };
            let _ = write!(o, "<div class=f><a class='g t' href='aska://do/{key}/pw-name?id={id}'>{}<div class='dim sm t'>{}</div></a><a class=b href='{}'>{}</a><a class=b href='aska://do/{key}/pw-copy?id={id}'>Копировать</a><a class=b href='aska://do/{key}/pw-see?id={id}&k=edit'>Изменить</a><a class=b href='aska://do/{key}/pw-open?id={id}'>Открыть сайт</a></div>", esc(user), if seen { esc(&p.pass) } else { "••••••••".into() }, if seen { "aska://passwords".into() } else { format!("aska://do/{key}/pw-see?id={id}&k=show") }, if seen { "Скрыть" } else { "Показать" });
        }
        if open { o += "<div class=r>"; for (k, n, d, on) in [("save", "Предлагать сохранить пароль", "Вопрос появляется после входа", rule.save), ("hint", "Подсказывать под полем входа", "Пароль попадёт на страницу, только когда вы его выберете", rule.hint), ("auto", "Подставлять сразу при открытии", "Быстрее, но пароль получит любая страница этого сайта с полем входа", rule.auto)] { if k == "auto" && !crate::pass::safe(s) { continue; } let _ = write!(o, "<form action='aska://do/{key}/pw-rule'><input type=hidden name=s value='{}'><input type=hidden name=k value={k}><label><span class=g>{n}<div class='dim sm'>{d}</div></span><input type=checkbox name=v{}></label></form>", esc(s), if on { " checked" } else { "" }); } o += "</div>"; }
        o += "</div>";
    }
    if sites.is_empty() { o += if low.is_empty() { "<div class=e>Паролей пока нет. Войдите на любой сайт, и ASKA предложит сохранить вход</div>" } else { "<div class=e>Ничего не нашлось</div>" }; }
    page("Пароли", &o)
}

// ---------- Отчёт об ошибке ----------
pub const MAIL: &str = "net.nightstudio@outlook.com";
/// Ссылка на готовое письмо. Почтовые программы обрезают длинные ссылки: такой отчёт идёт через буфер обмена (false).
pub fn letter(head: &str, text: &str) -> (String, bool) {
    let e = |s: &str| s.replace('\n', "\r\n").bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>();
    let l = |t: &str| format!("mailto:{MAIL}?subject={}&body={}", e(&format!("ASKA {VERSION}: {head}")), e(t)); let s = l(text); if s.len() < 2000 { (s, true) } else { (l("Вставьте сюда отчёт: он уже скопирован (Ctrl+V)"), false) }
}
pub fn bugs(key: &str, from: Option<&Url>, done: bool, about: &str) -> String {
    if done { return page("Bugs", &(head("Письмо готово", "Проверьте его в почтовой программе и нажмите «Отправить»", "") + &format!("<p>Не открылось? Скопируйте отчёт и отправьте его на {MAIL} любым удобным способом.</p><div class=f><a class='b w' href='aska://do/{key}/bug-copy'>Скопировать отчёт</a><a class=b href='aska://do/{key}/bug-addr'>Скопировать адрес</a><a class=b href='aska://bugs'>Новый отчёт</a></div>"))); }
    let site = from.map(|u| format!("<label style='margin:14px 0'><input type=checkbox name=u><span class=g>Приложить адрес страницы<div class='dim sm t'>{}</div></span></label>", esc(&u.display()))).unwrap_or_default();
    page("Bugs", &(head("Bugs", "Что-то сломалось или выглядит не так? Расскажите", "") + &format!("<form method=post action='aska://do/{key}/bug'><textarea name=t style='height:220px' placeholder='Что вы делали, что ожидали и что произошло'></textarea>{site}<p class='dim sm'>К отчёту добавится только эта строка:</p><pre>{}</pre><p style='margin-top:14px'><button>Подготовить письмо</button></p><p class='dim sm'>Откроется ваша почтовая программа с готовым письмом на {MAIL}. Сама ASKA ничего не отправляет: вы увидите весь текст и решите сами</p></form>", esc(about))))
}

#[cfg(test)]
mod secrets {
    use super::*;
    #[test]
    fn letters_are_safe() { let (l, ok) = letter("a&bcc=x@y", "строка\nвторая&cc=z?"); assert!(ok && l.starts_with("mailto:net.nightstudio@outlook.com?subject=") && l.matches('&').count() == 1 && l.contains("%0D%0A") && l.is_ascii()); let (l, ok) = letter("x", &"ж".repeat(3000)); assert!(!ok && l.len() < 2000); }
    #[test]
    fn passwords_page_hides_secrets() {
        let mut v = Vault::mute(); v.put("https://a.example", "<b>я", "та'й<на"); let id = v.logins[0].id; let g = |a: &'static str, b: String| move |k: &str| if k == a { b.clone() } else { String::new() };
        let p = passwords(&v, "k", &g("", String::new()), true); assert!(!p.contains("та&#39;й") && !p.contains("<b>я") && p.contains("&lt;b&gt;я")); assert!(passwords(&v, "k", &g("show", id.to_string()), true).contains("та&#39;й&lt;на"));
    }
}
