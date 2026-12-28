//! Переезд между браузерами: закладки в HTML (формат Netscape, его понимают все) и пароли в CSV.
use crate::engine::esc;
use crate::pass::{site, Login};
use crate::store::Rec;
use crate::url::Url;

fn plain(s: &str) -> String { crate::html::decode_entities(s, false) }

/// Закладки из файла другого браузера: адрес, название, время. Папки не сохраняются.
pub fn marks_in(s: &str) -> Vec<Rec> {
    let low = s.to_ascii_lowercase(); let mut o = vec![]; let mut i = 0;
    while let Some(a) = low[i..].find("<a ").map(|x| x + i) {
        let Some(e) = low[a..].find('>').map(|x| x + a) else { break }; let Some(z) = low[e..].find("</a").map(|x| x + e) else { break }; i = z;
        let attr = |k: &str| { let p = low[a..e].find(&format!(" {k}=\""))? + a + k.len() + 3; let q = s[p..e].find('"')? + p; Some(plain(&s[p..q])) };
        let Some(u) = attr("href").as_deref().and_then(Url::parse).filter(|u| u.is_web()) else { continue };
        let t = plain(s[e + 1..z].trim()); let time = attr("add_date").and_then(|x| x.parse().ok()).unwrap_or(0);
        o.push(Rec { title: if t.is_empty() { u.display() } else { t.chars().take(300).collect() }, url: u.without_fragment().to_string(), time });
    }
    o
}
pub fn marks_out(l: &[Rec]) -> String {
    let mut o = String::from("<!DOCTYPE NETSCAPE-Bookmark-file-1>\n<META HTTP-EQUIV=\"Content-Type\" CONTENT=\"text/html; charset=UTF-8\">\n<TITLE>Bookmarks</TITLE>\n<H1>Bookmarks</H1>\n<DL><p>\n");
    for r in l { o += &format!("    <DT><A HREF=\"{}\" ADD_DATE=\"{}\">{}</A>\n", esc(&r.url), r.time, esc(&r.title)); }
    o + "</DL><p>\n"
}

/// Строки CSV; внутри кавычек допустимы запятые, переводы строк и удвоенные кавычки
fn csv(s: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut f, mut q) = (vec![], vec![], String::new(), false); let mut it = s.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '"' if q => if it.peek() == Some(&'"') { it.next(); f.push('"'); } else { q = false; },
            '"' if f.is_empty() => q = true,
            ',' if !q => row.push(std::mem::take(&mut f)),
            '\r' if !q && it.peek() == Some(&'\n') => {}
            '\n' if !q => { row.push(std::mem::take(&mut f)); rows.push(std::mem::take(&mut row)); }
            c => f.push(c),
        }
    }
    if !f.is_empty() || !row.is_empty() { row.push(f); rows.push(row); } rows
}
/// Входы из CSV Chrome, Edge, Firefox, Bitwarden и других: столбцы узнаются по названиям. None — это не список паролей.
/// Второе число — сколько строк не подошло (приложения Android, пустые пароли).
pub fn pass_in(s: &str) -> Option<(Vec<(String, String, String)>, usize)> {
    let rows = csv(s); let h: Vec<String> = rows.first()?.iter().map(|x| x.trim().to_ascii_lowercase()).collect(); let col = |k: &[&str]| k.iter().find_map(|k| h.iter().position(|x| x == k));
    let (u, n, p) = (col(&["url", "login_uri", "website", "web site"])?, col(&["username", "login_username", "user name", "login"]), col(&["password", "login_password"])?);
    let (mut o, mut bad) = (vec![], 0);
    for r in &rows[1..] {
        if r.iter().all(|x| x.is_empty()) { continue; } let g = |i: usize| r.get(i).cloned().unwrap_or_default();
        match Url::parse(g(u).trim()).as_ref().and_then(site) { Some(s) if !g(p).is_empty() => o.push((s, n.map(g).unwrap_or_default(), g(p))), _ => bad += 1 }
    }
    Some((o, bad))
}
pub fn pass_out(l: &[Login]) -> String {
    let c = |s: &str| if s.contains([',', '"', '\n', '\r']) || s.starts_with(' ') || s.ends_with(' ') { format!("\"{}\"", s.replace('"', "\"\"")) } else { s.to_string() };
    let mut o = String::from("name,url,username,password\n"); for x in l { let name = Url::parse(&x.site).map(|u| u.host.clone()).unwrap_or_default(); o += &format!("{},{},{},{}\n", c(&name), c(&x.site), c(&x.user), c(&x.pass)); } o
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn bookmarks_round_trip() {
        let l = vec![Rec { url: "https://a.de/?x=1&y=\"2\"".into(), title: "Том & «Джерри» <b>".into(), time: 5 }, Rec { url: "https://b.de/".into(), title: "B".into(), time: 6 }];
        let m = marks_in(&marks_out(&l)); assert_eq!(m.len(), 2); assert_eq!((m[0].title.as_str(), m[0].time), ("Том & «Джерри» <b>", 5)); assert!(m[0].url.starts_with("https://a.de/?x=1&y="));
        let c = marks_in("<DT><H3>Папка</H3><DL><DT><A HREF=\"https://c.de/x\" ADD_DATE=\"1\" ICON=\"data:image/png;base64,AA==\">Ц</A><DT><A HREF=\"javascript:alert(1)\">J</A><DT><a href=\"https://d.de\"></a>"); assert_eq!(c.iter().map(|r| r.url.as_str()).collect::<Vec<_>>(), ["https://c.de/x", "https://d.de/"]);
        for bad in ["<a ", "<a href=\"", "<a href=\"x\">", "İ<a href=\"https://e.de/\">İ</a>"] { marks_in(bad); }
    }
    #[test] fn passwords_round_trip() {
        let l = vec![Login { id: 1, site: "https://a.de".into(), user: "я, \"сам\"".into(), pass: "п,\"\n ".into(), time: 0 }]; let (v, bad) = pass_in(&pass_out(&l)).unwrap(); assert_eq!((v, bad), (vec![("https://a.de".into(), l[0].user.clone(), l[0].pass.clone())], 0));
        let (v, bad) = pass_in("\u{feff}\"url\",\"username\",\"password\",\"httpRealm\"\r\n\"https://b.de/login?x\",\"u\",\"p\",\"\"\r\nandroid://x@app/,u,p,\r\nhttps://c.de,u,,\r\n").unwrap(); assert_eq!((v, bad), (vec![("https://b.de".into(), "u".into(), "p".into())], 2));
        assert!(pass_in("просто текст").is_none() && pass_in("").is_none());
    }
}
