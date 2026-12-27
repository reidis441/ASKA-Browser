//! Встроенные страницы aska://. Команды идут через aska://do/<ключ>/...; ключ случайный для каждого запуска, сайты его не знают.
use crate::download::{Dl, State};
use crate::engine::esc;
use crate::net::{NetErr, VERSION};
use crate::store::*;
use crate::url::{form_encode, Url};
use std::fmt::Write;
use std::sync::{atomic::Ordering::Relaxed, Arc};

const CSS: &str = "
html{background:#0a0b0f;color:#eceef4;font:15px/1.5 'Segoe UI',sans-serif}body{margin:0 auto;max-width:860px;padding:44px 28px 80px}
h1{font-size:30px;font-weight:600;margin:0 0 6px}h2{font-size:14px;font-weight:600;color:#9096a5;margin:34px 0 10px}
p{margin:6px 0}.dim{color:#9096a5}.sm{font-size:13px}a{color:#eceef4;text-decoration:none}
.row{display:flex;align-items:center;gap:14px;padding:13px 18px;background:#12141a;border:1px solid #1d2029;border-radius:14px;margin:8px 0}
.g{flex:1;min-width:0}.t{overflow:hidden;white-space:nowrap;text-overflow:ellipsis}
.b{display:inline-block;padding:7px 15px;border-radius:99px;background:#1f222c;border:1px solid #2a2e3a;font-size:13px;white-space:nowrap}
.w{background:#fff;color:#0a0b0f;border-color:#fff;font-weight:600}.x{color:#9096a5;padding:4px 8px}
.bar{height:5px;border-radius:9px;background:#23262f;margin-top:9px;overflow:hidden}.bar div{height:5px;border-radius:9px;background:#fff}
.e{text-align:center;color:#5c6170;padding:70px 0}form{margin:0}label{display:flex;align-items:center;gap:14px;flex:1}
input[type=checkbox],input[type=radio]{width:19px;height:19px;margin:0;flex:none}
textarea{width:100%;height:380px;box-sizing:border-box;background:#12141a;color:#eceef4;border:1px solid #2a2e3a;border-radius:16px;padding:16px;font:15px/1.6 'Segoe UI'}
button{padding:9px 20px;border-radius:99px;background:#fff;color:#0a0b0f;border:0;font:600 14px 'Segoe UI'}
.h{display:flex;align-items:flex-end;gap:12px;margin-bottom:22px}.tm{width:44px;color:#5c6170;font-size:13px;flex:none}";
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
    let _ = write!(o, "<form action='aska://history'><input name=q value='{}' placeholder='Поиск в истории' style='width:100%;box-sizing:border-box;background:#12141a;color:#eceef4;border:1px solid #2a2e3a;border-radius:99px;padding:10px 18px;font-size:15px'></form>", esc(q));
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
    let mut o = head("Закладки", "Добавить открытую страницу: звёздочка в адресной строке или Ctrl+D", "");
    if s.marks.is_empty() { o += "<div class=e>Закладок пока нет</div>"; }
    for r in s.marks.iter().rev() { let _ = write!(o, "<div class=row><a class='g t' href='{0}'>{1}<div class='dim sm t'>{2}</div></a><a class=x href='aska://do/{key}/unmark?u={3}'>✕</a></div>", esc(&r.url), esc(&r.title), esc(&Url::parse(&r.url).map(|u| u.display()).unwrap_or_default()), form_encode(&r.url)); }
    page("Закладки", &o)
}
pub fn notes(s: &Store, key: &str, saved: bool) -> String {
    page("Заметки", &(head("Заметки", if saved { "Сохранено" } else { "Видны только вам, хранятся на этом компьютере зашифрованными" }, "") + &format!("<form method=post action='aska://do/{key}/notes'><textarea name=t placeholder='Запишите что-нибудь'>{}</textarea><p style='margin-top:14px'><button>Сохранить</button></p></form>", esc(&s.notes))))
}
pub fn settings(c: &Cfg, key: &str, upd: &str) -> String {
    let (mut c, folder) = (c.clone(), esc(&c.dir.display().to_string()));
    let mut o = head("Настройки", "", "") + "<h2>Поиск</h2>";
    for (i, e) in ENGINES.iter().enumerate() { let _ = write!(o, "<a class=row href='aska://do/{key}/engine?v={i}'><span style='width:17px;height:17px;border-radius:99px;border:{}'></span><span class=g>{}<div class='dim sm'>{}</div></span></a>", if i == c.engine { "6px solid #fff;width:7px;height:7px" } else { "1px solid #5c6170" }, e.0, e.2); }
    let mut sec = |o: &mut String, t: &str, l: &[(&str, &str, &str)]| {
        let _ = write!(o, "<h2>{t}</h2>");
        for (k, n, d) in l { let on = *c.flag(k).unwrap(); let _ = write!(o, "<form action='aska://do/{key}/set'><input type=hidden name=k value={k}><div class=row><label><span class=g>{n}<div class='dim sm'>{d}</div></span><input type=checkbox name=v{}></label></div></form>", if on { " checked" } else { "" }); }
    };
    sec(&mut o, "Безопасность и приватность", &[("block", "Блокировать трекеры и рекламу", "Сторонние счётчики не загружаются вовсе: страницы открываются быстрее"), ("history", "Сохранять историю", "Нужна для подсказок в адресной строке"), ("session", "Открывать прошлые вкладки при запуске", "Адреса хранятся зашифрованными")]);
    let _ = write!(o, "<div class=row><span class=g>Данные сайтов<div class='dim sm'>Cookie живут только в памяти и исчезают при закрытии браузера</div></span><a class=b href='aska://do/{key}/clear-data'>Очистить сейчас</a></div>");
    sec(&mut o, "Страницы", &[("dark", "Просить у сайтов тёмное оформление", "Сработает там, где сайт это поддерживает"), ("images", "Показывать картинки", "Выключите, чтобы сэкономить трафик"), ("js", "Выполнять JavaScript", "Без него страницы открываются быстрее, но часть сайтов не работает. Действует после обновления страницы")]);
    sec(&mut o, "Стартовая страница", &[("art", "Анимация", "Останавливается сама, когда окно не активно"), ("clock", "Часы", "Время и дата в углу"), ("tiles", "Плитки сайтов", "Быстрый доступ под строкой поиска")]);
    let _ = write!(o, "<h2>Загрузки</h2><div class=row><span class=g>Папка<div class='dim sm t'>{}</div></span><a class=b href='aska://do/{key}/pick-dir'>Изменить</a></div>", folder);
    sec(&mut o, "О программе", &[("updates", "Проверять обновления", "Раз в 6 часов на GitHub, больше никуда")]);
    let _ = write!(o, "<div class=row><span class=g>ASKA {VERSION}<div class='dim sm'>{}</div></span><a class=b href='aska://do/{key}/update'>Проверить</a></div>", esc(upd));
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
