//! Пароли: хранилище в главном процессе, зашифрованное Windows, и правила для каждого сайта.
//! Странице достаётся только пароль её собственного адреса и только после выбора пользователя.
use crate::dom::{Dom, Id};
use crate::store::{keep, now, secret};
use crate::url::{percent_decode, Url};
use windows::Win32::Security::Cryptography::*;

/// Что страница рассказывает о входе: курсор в поле входа, на странице видно поле пароля, данные отправлены
#[derive(Clone, Debug, PartialEq)]
pub enum Sign { Field(Option<Id>), Here(bool), Sent(String, String) }

#[derive(Clone, Debug, PartialEq)]
pub struct Login { pub id: u64, pub site: String, pub user: String, pub pass: String, pub time: u64 }
/// Правила сайта: предлагать сохранить, показывать подсказку под полем, подставлять сразу
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rule { pub save: bool, pub hint: bool, pub auto: bool }
impl Default for Rule { fn default() -> Self { Rule { save: true, hint: true, auto: false } } }
impl Rule { pub fn flag(&mut self, k: &str) -> Option<&mut bool> { Some(match k { "save" => &mut self.save, "hint" => &mut self.hint, "auto" => &mut self.auto, _ => return None }) } }

/// Адрес, которому принадлежит пароль: протокол, имя и порт целиком. Похожий сайт и поддомен — уже другой адрес.
pub fn site(u: &Url) -> Option<String> { u.is_web().then(|| crate::js::bind::origin(u)) }
pub(crate) fn esc(s: &str) -> String { let mut o = String::new(); for c in s.chars() { if matches!(c, '%' | '\t' | '\n' | '\r') { o += &format!("%{:02X}", c as u32); } else { o.push(c); } } o }

#[derive(Default)]
pub struct Vault { pub logins: Vec<Login>, pub rules: Vec<(String, Rule)>, /// файл есть, но не читается: перезаписывать его нельзя
    pub broken: bool, mute: bool }
impl Vault {
    pub fn load() -> Vault {
        let p = crate::store::dir().join("passwords.dat"); let s = secret("passwords.dat"); let mut v = Vault::read(&s); v.broken = s.is_empty() && std::fs::metadata(p).is_ok_and(|m| m.len() > 0); v
    }
    /// Хранилище только в памяти: для проверок
    pub fn mute() -> Vault { Vault { mute: true, ..Default::default() } }
    pub fn read(s: &str) -> Vault {
        let mut v = Vault::default();
        for l in s.lines() {
            let p: Vec<String> = l.split('\t').map(percent_decode).collect();
            match p.iter().map(|s| s.as_str()).collect::<Vec<_>>()[..] {
                ["p", id, t, site, user, pass] => if let (Ok(id), Ok(time)) = (id.parse(), t.parse()) { v.logins.push(Login { id, site: site.into(), user: user.into(), pass: pass.into(), time }); },
                ["r", site, f] if f.len() == 3 => { let b = |i: usize| f.as_bytes()[i] == b'1'; v.rules.push((site.into(), Rule { save: b(0), hint: b(1), auto: b(2) })); }
                _ => {}
            }
        }
        v
    }
    pub fn write(&self) -> String {
        let mut o = String::new();
        for l in &self.logins { o += &format!("p\t{}\t{}\t{}\t{}\t{}\n", l.id, l.time, esc(&l.site), esc(&l.user), esc(&l.pass)); }
        for (s, r) in &self.rules { o += &format!("r\t{}\t{}{}{}\n", esc(s), r.save as u8, r.hint as u8, r.auto as u8); }
        o
    }
    fn save(&self) -> bool { self.mute || !self.broken && keep("passwords.dat", &self.write()) }
    pub fn of(&self, site: &str) -> Vec<&Login> { let mut v: Vec<&Login> = self.logins.iter().filter(|l| l.site == site).collect(); v.sort_by_key(|l| std::cmp::Reverse(l.time)); v }
    pub fn get(&self, id: u64) -> Option<&Login> { self.logins.iter().find(|l| l.id == id) }
    /// Вход, который подставляется сам: только если это включено для сайта и соединение защищено
    pub fn auto(&self, site: &str) -> Option<u64> { if safe(site) && self.rule(site).auto { self.of(site).first().map(|l| l.id) } else { None } }
    pub fn rule(&self, site: &str) -> Rule { self.rules.iter().find(|r| r.0 == site).map(|r| r.1).unwrap_or_default() }
    pub fn set_rule(&mut self, site: &str, r: Rule) -> bool { self.rules.retain(|x| x.0 != site); if r != Rule::default() { self.rules.push((site.into(), r)); } self.save() }
    /// Новый вход или новый пароль того же входа. false — записать на диск не удалось.
    pub fn put(&mut self, site: &str, user: &str, pass: &str) -> bool {
        let time = now();
        match self.logins.iter_mut().find(|l| l.site == site && l.user == user) { Some(l) => { l.pass = pass.into(); l.time = time; } None => { let id = self.logins.iter().map(|l| l.id).max().unwrap_or(0) + 1; self.logins.push(Login { id, site: site.into(), user: user.into(), pass: pass.into(), time }); } }
        self.save()
    }
    /// Входы из файла. Уже сохранённые не меняются. Сколько добавлено и сколько уже было; None — записать не удалось
    pub fn take(&mut self, l: Vec<(String, String, String)>) -> Option<(usize, usize)> { let (n, all) = (self.logins.len(), l.len()); let mut id = self.logins.iter().map(|l| l.id).max().unwrap_or(0); let time = now(); let mut had: std::collections::HashSet<(String, String)> = self.logins.iter().map(|l| (l.site.clone(), l.user.clone())).collect(); for (site, user, pass) in l { if had.insert((site.clone(), user.clone())) { id += 1; self.logins.push(Login { id, site, user, pass, time }); } } let add = self.logins.len() - n; if add > 0 && !self.save() { self.logins.truncate(n); return None; } Some((add, all - add)) }
    /// Правка записи; одинаковых имён на одном сайте не остаётся
    pub fn edit(&mut self, id: u64, user: &str, pass: &str) -> bool { let Some(s) = self.get(id).map(|l| l.site.clone()) else { return false }; self.logins.retain(|l| l.id == id || l.site != s || l.user != user); if let Some(l) = self.logins.iter_mut().find(|l| l.id == id) { l.user = user.into(); l.pass = pass.into(); l.time = now(); } self.save() }
    pub fn remove(&mut self, id: u64) -> bool { self.logins.retain(|l| l.id != id); self.save() }
    /// Чем отличается отправленный вход: None — уже сохранён такой же, Some(true) — меняется пароль
    pub fn news(&self, site: &str, user: &str, pass: &str) -> Option<bool> { match self.logins.iter().find(|l| l.site == site && l.user == user) { Some(l) if l.pass == pass => None, Some(_) => Some(true), None => Some(false) } }
}

/// Случайный пароль без похожих друг на друга знаков; каждый вид знаков встречается хотя бы раз
pub fn invent(n: usize) -> String {
    const S: [&[u8]; 4] = [b"abcdefghijkmnpqrstuvwxyz", b"ABCDEFGHJKLMNPQRSTUVWXYZ", b"23456789", b"-_.!*+="]; let all: Vec<u8> = S.concat();
    // Остаток от деления сделал бы часть знаков вероятнее других: лишние значения отбрасываются
    let pick = |s: &[u8]| loop { let mut b = [0u8; 1]; if unsafe { BCryptGenRandom(None, &mut b, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_err() { std::process::abort(); } let max = 256 / s.len() * s.len(); if (b[0] as usize) < max { break s[b[0] as usize % s.len()]; } };
    loop { let v: Vec<u8> = (0..n.max(8)).map(|_| pick(&all)).collect(); if S.iter().all(|s| v.iter().any(|c| s.contains(c))) { break String::from_utf8(v).unwrap(); } }
}

// ---------- Поля входа на странице ----------
fn low(d: &Dom, n: Id, k: &str) -> String { d.attr(n, k).unwrap_or("").to_ascii_lowercase() }
pub fn secretive(d: &Dom, n: Id) -> bool { d.tag(n) == "input" && low(d, n, "type") == "password" }
fn plain(d: &Dom, n: Id) -> bool { d.tag(n) == "input" && matches!(low(d, n, "type").as_str(), "" | "text" | "email" | "tel") && d.attr(n, "readonly").is_none() }
/// Поле похоже на имя пользователя само по себе, без пароля рядом: вход в два шага
fn named(d: &Dom, n: Id) -> bool { let a = low(d, n, "autocomplete"); if a.split_whitespace().any(|w| w == "username") { return true; } let s = low(d, n, "name") + " " + &low(d, n, "id"); ["username", "userid", "user_id", "loginname", "login_field", "identifier", "loginid"].iter().any(|w| s.contains(w)) }
/// Поля, к которым относится n: имя и пароль. Область — форма или вся страница, если формы нет.
pub fn fields(d: &Dom, n: Id) -> Option<(Option<Id>, Option<Id>)> {
    if !secretive(d, n) && !plain(d, n) { return None; }
    let form = |x: Id| d.ancestor(x, |d, x| d.tag(x) == "form"); let f = form(n);
    let l: Vec<Id> = d.descendants(f.unwrap_or(0)).into_iter().filter(|&x| (secretive(d, x) || plain(d, x)) && form(x) == f).collect();
    let pass = if secretive(d, n) { Some(n) } else { let i = l.iter().position(|&x| x == n)?; l[i..].iter().copied().find(|&x| secretive(d, x)) };
    let Some(p) = pass else { return named(d, n).then_some((Some(n), None)) };
    let i = l.iter().position(|&x| x == p)?; let before = &l[..i];
    let user = before.iter().copied().find(|&x| plain(d, x) && low(d, x, "autocomplete").contains("username")).or_else(|| before.iter().rev().copied().find(|&x| plain(d, x)));
    // Поле, стоящее раньше имени (поиск в шапке, фамилия в анкете), к входу не относится
    if plain(d, n) && user != Some(n) { return None; }
    Some((user, Some(p)))
}
/// Поле для нового пароля: старый туда не подставляется
pub fn fresh(d: &Dom, n: Id) -> bool { low(d, n, "autocomplete").contains("new-password") }
/// Заполненный вход на странице: имя и пароль. Пароля нет — это первый шаг входа в два шага.
pub fn filled(d: &Dom) -> Option<(String, String)> {
    let v = |n: Id| d.attr(n, "value").unwrap_or("").to_string(); let all = d.descendants(0);
    if let Some(p) = all.iter().copied().filter(|&n| secretive(d, n) && !v(n).is_empty()).max_by_key(|&n| fresh(d, n)) { let u = fields(d, p).and_then(|f| f.0).map(v).unwrap_or_default(); return Some((u, v(p))); }
    all.into_iter().find(|&n| plain(d, n) && named(d, n) && !v(n).is_empty()).map(|n| (v(n), String::new()))
}

/// По незащищённому соединению пароль сам не подставляется: страницу мог подменить кто угодно в сети
pub fn safe(site: &str) -> bool { site.starts_with("https:") }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vault_keeps_everything() {
        let mut v = Vault::mute(); let s = "https://сайт.example:8443"; assert!(v.put(s, "имя\tс%табом", "па\nроль\t%41"));
        v.put(s, "второй", "x"); v.put("https://other.example", "", "y"); v.set_rule("https://never.example", Rule { save: false, hint: true, auto: false });
        let w = Vault::read(&v.write()); assert_eq!((&w.logins, &w.rules), (&v.logins, &v.rules)); assert_eq!(w.rule("https://never.example").save, false); assert_eq!(w.rule(s), Rule::default());
        assert_eq!((v.news(s, "второй", "x"), v.news(s, "второй", "z"), v.news(s, "третий", "x")), (None, Some(true), Some(false)));
        v.put(s, "второй", "z"); assert_eq!(v.of(s).len(), 2); let id = v.of(s).iter().find(|l| l.user == "второй").unwrap().id; v.edit(id, "имя\tс%табом", "q"); assert_eq!((v.of(s).len(), v.of(s)[0].pass.as_str()), (1, "q")); v.remove(id); assert!(v.of(s).is_empty() && v.logins.len() == 1);
        assert!(Vault::read("p\tx\ty\nмусор\nr\tz\t9").logins.is_empty());
    }
    #[test]
    fn auto_needs_rule_and_https() {
        let mut v = Vault::mute(); let on = Rule { auto: true, ..Rule::default() };
        for s in ["https://a.example", "http://a.example"] { v.put(s, "аня", "x"); assert_eq!(v.auto(s), None); v.set_rule(s, on); }
        assert_eq!(v.auto("https://a.example"), Some(v.of("https://a.example")[0].id)); assert_eq!((v.auto("http://a.example"), v.auto("https://b.example")), (None, None));
    }
    #[test]
    fn sites_are_exact() { let s = |x: &str| site(&Url::parse(x).unwrap()); assert_eq!(s("https://a.example/login?x#y").unwrap(), "https://a.example"); assert!(s("http://a.example") != s("https://a.example") && s("https://a.example") != s("https://b.a.example") && s("https://a.example:444") != s("https://a.example")); assert_eq!(s("aska://passwords"), None); }
    #[test]
    fn finds_login_fields() {
        let d = |h: &str| crate::html::parse(h); let id = |d: &Dom, s: &str| d.descendants(0).into_iter().find(|&n| d.attr(n, "id") == Some(s)).unwrap();
        let x = d("<input id=q><form><input id=u value=имя><input type=checkbox><input type=password id=p value=тайна></form>"); let (q, u, p) = (id(&x, "q"), id(&x, "u"), id(&x, "p"));
        assert_eq!((fields(&x, q), fields(&x, u), fields(&x, p)), (None, Some((Some(u), Some(p))), Some((Some(u), Some(p))))); assert_eq!(filled(&x), Some(("имя".into(), "тайна".into())));
        let x = d("<form><input id=q name=q></form><div><input id=u autocomplete=username value=я></div>"); assert_eq!((fields(&x, id(&x, "q")), fields(&x, id(&x, "u"))), (None, Some((Some(id(&x, "u")), None)))); assert_eq!(filled(&x), Some(("я".into(), String::new())));
        // Смена пароля: запоминается новый
        let x = d("<form><input id=u value=я><input type=password value=старый><input type=password autocomplete=new-password value=новый></form>"); assert_eq!(filled(&x).unwrap(), ("я".to_string(), "новый".to_string()));
        assert_eq!(filled(&d("<input name=q value=поиск><input type=password>")), None);
    }
    #[test]
    fn invented_differ() { let (a, b) = (invent(20), invent(20)); assert!(a != b && a.len() == 20 && a.bytes().any(|c| c.is_ascii_digit())); }
}
