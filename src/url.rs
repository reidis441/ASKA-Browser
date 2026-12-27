//! Разбор и разрешение URL (подмножество WHATWG URL), punycode и защита от омографов.

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Url {
    pub scheme: String,
    /// ASCII-хост (IDN уже переведён в punycode).
    pub host: String,
    pub port: Option<u16>,
    pub path: String,
    pub query: Option<String>,
    pub fragment: Option<String>,
}

fn default_port(s: &str) -> Option<u16> {
    match s { "http" => Some(80), "https" => Some(443), _ => None }
}

fn enc(s: &str, keep: fn(u8) -> bool) -> String {
    let mut o = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if b > 0x20 && b < 0x7f && keep(b) { o.push(b as char) } else { o.push_str(&format!("%{:02X}", b)) }
    }
    o
}

/// Кодирование значения для application/x-www-form-urlencoded.
pub fn form_encode(s: &str) -> String {
    let mut o = String::new();
    for &b in s.as_bytes() {
        match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'*' => o.push(b as char),
            b' ' => o.push('+'),
            _ => o.push_str(&format!("%{:02X}", b)),
        }
    }
    o
}

pub fn percent_decode_bytes(s: &str) -> Vec<u8> {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h = (b[i + 1] as char).to_digit(16).zip((b[i + 2] as char).to_digit(16));
            if let Some((h, l)) = h { o.push((h * 16 + l) as u8); i += 3; continue; }
        }
        o.push(b[i]);
        i += 1;
    }
    o
}

pub fn percent_decode(s: &str) -> String {
    let v = percent_decode_bytes(s);
    String::from_utf8(v).unwrap_or_else(|_| s.to_string())
}

impl Url {
    pub fn parse(input: &str) -> Option<Url> {
        let s: String = input.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
        let colon = s.find(':')?;
        let scheme = s[..colon].to_ascii_lowercase();
        if scheme.is_empty() || !scheme.as_bytes()[0].is_ascii_alphabetic()
            || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) { return None; }
        let mut rest = &s[colon + 1..];
        let mut u = Url { scheme, ..Default::default() };
        if let Some(i) = rest.find('#') { u.fragment = Some(enc(&rest[i + 1..], |b| b != b'"' && b != b'<' && b != b'>' && b != b'`')); rest = &rest[..i]; }
        if !matches!(u.scheme.as_str(), "http" | "https" | "aska") {
            u.path = rest.to_string();
            return Some(u);
        }
        if let Some(i) = rest.find('?') { u.query = Some(enc(&rest[i + 1..], |b| !matches!(b, b'"' | b'<' | b'>' | b'\''))); rest = &rest[..i]; }
        let rest = rest.replace('\\', "/");
        let rest = rest.trim_start_matches('/');
        let (auth, path) = match rest.find('/') { Some(i) => (&rest[..i], &rest[i..]), None => (rest, "/") };
        // user:pass@ отбрасываем: это любимый приём фишинга (https://bank.com@evil.com).
        let hostport = auth.rsplit('@').next().unwrap_or("");
        let (host, port) = if hostport.starts_with('[') {
            let e = hostport.find(']')?;
            (&hostport[..=e], hostport[e + 1..].strip_prefix(':'))
        } else {
            match hostport.rfind(':') { Some(i) => (&hostport[..i], Some(&hostport[i + 1..])), None => (hostport, None) }
        };
        if let Some(p) = port.filter(|p| !p.is_empty()) {
            let p: u16 = p.parse().ok()?;
            if default_port(&u.scheme) != Some(p) { u.port = Some(p); }
        }
        u.host = host_to_ascii(&percent_decode(host))?;
        if u.host.is_empty() { return None; }
        u.path = normalize_path(path);
        Some(u)
    }

    pub fn join(&self, rel: &str) -> Option<Url> {
        let r = rel.trim_matches(|c: char| c <= ' ');
        if let Some(c) = r.find(':') {
            let sch = &r[..c];
            if !sch.is_empty() && sch.as_bytes()[0].is_ascii_alphabetic()
                && sch.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
                return Url::parse(r);
            }
        }
        if r.starts_with("//") { return Url::parse(&format!("{}:{}", self.scheme, r)); }
        let mut u = self.clone();
        let (body, frag) = match r.find('#') { Some(i) => (&r[..i], Some(&r[i + 1..])), None => (r, None) };
        u.fragment = frag.map(|f| f.to_string());
        if body.is_empty() { return Some(u); }
        let (p, q) = match body.find('?') { Some(i) => (&body[..i], Some(&body[i + 1..])), None => (body, None) };
        u.query = q.map(|q| enc(q, |b| !matches!(b, b'"' | b'<' | b'>' | b'\'')));
        if p.is_empty() { return Some(u); }
        let p = p.replace('\\', "/");
        u.path = if p.starts_with('/') { normalize_path(&p) } else {
            let base = &self.path[..self.path.rfind('/').map(|i| i + 1).unwrap_or(0)];
            normalize_path(&format!("{}{}", base, p))
        };
        Some(u)
    }

    pub fn port_or_default(&self) -> u16 { self.port.or(default_port(&self.scheme)).unwrap_or(0) }
    pub fn path_query(&self) -> String {
        match &self.query { Some(q) => format!("{}?{}", self.path, q), None => self.path.clone() }
    }
    pub fn is_web(&self) -> bool { self.scheme == "http" || self.scheme == "https" }
    pub fn is_loopback(&self) -> bool {
        self.host == "localhost" || self.host.ends_with(".localhost") || self.host == "127.0.0.1" || self.host == "[::1]"
    }
    pub fn without_fragment(&self) -> Url { let mut u = self.clone(); u.fragment = None; u }

    /// Хост для показа пользователю: Unicode, если это не похоже на подделку.
    pub fn display_host(&self) -> String { host_to_display(&self.host) }
    /// Регистрируемый домен (упрощённо): последние две метки, три для известных двойных зон.
    pub fn site(&self) -> String { site_of(&self.host) }

    pub fn display(&self) -> String {
        let mut s = String::new();
        if self.scheme != "https" { s.push_str(&self.scheme); s.push_str("://"); }
        s.push_str(&self.display_host());
        if let Some(p) = self.port { s.push_str(&format!(":{p}")); }
        let pq = percent_decode(&self.path_query());
        // Не показываем управляющие и bidi-символы, которыми можно подделать адрес.
        let clean = !pq.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'));
        let pq = if clean { pq } else { self.path_query() };
        if pq != "/" { s.push_str(&pq); }
        if let Some(f) = &self.fragment { s.push('#'); s.push_str(&percent_decode(f)); }
        s
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if matches!(self.scheme.as_str(), "http" | "https" | "aska") {
            write!(f, "{}://{}", self.scheme, self.host)?;
            if let Some(p) = self.port { write!(f, ":{p}")?; }
        } else { write!(f, "{}:", self.scheme)?; }
        write!(f, "{}", self.path)?;
        if let Some(q) = &self.query { write!(f, "?{q}")?; }
        if let Some(x) = &self.fragment { write!(f, "#{x}")?; }
        Ok(())
    }
}

pub fn site_of(host: &str) -> String {
    if host.starts_with('[') || host.bytes().all(|b| b.is_ascii_digit() || b == b'.') { return host.into(); }
    let l: Vec<&str> = host.split('.').collect();
    let n = l.len();
    if n <= 2 { return host.into(); }
    let double = l[n - 1].len() == 2 && matches!(l[n - 2], "co" | "com" | "org" | "net" | "gov" | "edu" | "ac" | "msk" | "spb");
    let shared = matches!(format!("{}.{}", l[n - 2], l[n - 1]).as_str(), "github.io" | "gitlab.io" | "pages.dev" | "workers.dev" | "netlify.app" | "vercel.app" | "herokuapp.com" | "blogspot.com" | "web.app" | "azurewebsites.net");
    l[n - if double || shared { 3 } else { 2 }..].join(".")
}

fn normalize_path(p: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let segs: Vec<&str> = p.split('/').collect();
    let last = segs.len() - 1;
    for (i, s) in segs.iter().enumerate() {
        if i == 0 && s.is_empty() { continue; }
        match *s {
            "." => if i == last { out.push("") },
            ".." => { out.pop(); if i == last { out.push("") } }
            s => out.push(s),
        }
    }
    let j = out.join("/");
    format!("/{}", enc(&j, |b| !matches!(b, b'"' | b'<' | b'>' | b'`' | b'{' | b'}' | b'?' | b'#')))
}

fn host_to_ascii(h: &str) -> Option<String> {
    let h = h.to_lowercase();
    if h.starts_with('[') { return Some(h); }
    let mut parts = Vec::new();
    for l in h.trim_end_matches('.').split(['.', '。']) {
        if l.is_ascii() {
            if l.bytes().any(|b| b <= b' ' || matches!(b, b'#' | b'%' | b'/' | b':' | b'<' | b'>' | b'?' | b'@' | b'[' | b'\\' | b']' | b'^' | b'|' | 0x7f)) { return None; }
            parts.push(l.to_string());
        } else { parts.push(format!("xn--{}", puny_encode(l)?)); }
    }
    Some(parts.join("."))
}

fn host_to_display(h: &str) -> String {
    h.split('.').map(|l| match l.strip_prefix("xn--").and_then(puny_decode) {
        Some(d) if !looks_spoofed(&d, h) => d,
        _ => l.to_string(),
    }).collect::<Vec<_>>().join(".")
}

fn looks_spoofed(l: &str, host: &str) -> bool {
    let cyr = l.chars().any(|c| ('\u{400}'..='\u{52f}').contains(&c));
    let lat = l.chars().any(|c| c.is_ascii_alphabetic());
    let other = l.chars().any(|c| !c.is_ascii() && !('\u{400}'..='\u{52f}').contains(&c));
    // Кириллическая метка из одних «латиноподобных» букв вне кириллических зон: apple -> аррӏе.
    let lookalike = cyr && l.chars().all(|c| !c.is_alphabetic() || "асеорхуіјѕӏԛԝһкмтвн".contains(c));
    let cyr_zone = host.rsplit('.').next().map(|t| t.starts_with("xn--")).unwrap_or(false) || host.ends_with(".ru") || host.ends_with(".su");
    (cyr && lat) || (cyr && other) || (other && lat && l.chars().any(|c| !c.is_alphanumeric() && c != '-')) || (lookalike && !cyr_zone)
}

fn adapt(mut d: u32, n: u32, first: bool) -> u32 {
    d = if first { d / 700 } else { d / 2 };
    d += d / n;
    let mut k = 0;
    while d > 455 { d /= 35; k += 36; }
    k + 36 * d / (d + 38)
}

fn puny_encode(s: &str) -> Option<String> {
    let cs: Vec<u32> = s.chars().map(|c| c as u32).collect();
    let mut o: String = s.chars().filter(|c| c.is_ascii()).collect();
    let b = o.len() as u32;
    let mut h = b;
    if b > 0 { o.push('-'); }
    let (mut n, mut delta, mut bias) = (128u32, 0u32, 72u32);
    while (h as usize) < cs.len() {
        let m = *cs.iter().filter(|&&c| c >= n).min()?;
        delta = delta.checked_add((m - n).checked_mul(h + 1)?)?;
        n = m;
        for &c in &cs {
            if c < n { delta += 1; }
            if c == n {
                let mut q = delta;
                let mut k = 36;
                loop {
                    let t = if k <= bias { 1 } else if k >= bias + 26 { 26 } else { k - bias };
                    if q < t { break; }
                    let d = t + (q - t) % (36 - t);
                    o.push(if d < 26 { (b'a' + d as u8) as char } else { (b'0' + (d - 26) as u8) as char });
                    q = (q - t) / (36 - t);
                    k += 36;
                }
                o.push(if q < 26 { (b'a' + q as u8) as char } else { (b'0' + (q - 26) as u8) as char });
                bias = adapt(delta, h + 1, h == b);
                delta = 0;
                h += 1;
            }
        }
        delta += 1;
        n += 1;
    }
    Some(o)
}

fn puny_decode(s: &str) -> Option<String> {
    let (mut out, ext): (Vec<char>, &str) = match s.rfind('-') { Some(i) => (s[..i].chars().collect(), &s[i + 1..]), None => (vec![], s) };
    let (mut n, mut i, mut bias) = (128u32, 0u32, 72u32);
    let mut it = ext.bytes();
    while it.len() > 0 {
        let old = i;
        let (mut w, mut k) = (1u32, 36u32);
        loop {
            let d = match it.next()? { c @ b'a'..=b'z' => c - b'a', c @ b'0'..=b'9' => c - b'0' + 26, _ => return None } as u32;
            i = i.checked_add(d.checked_mul(w)?)?;
            let t = if k <= bias { 1 } else if k >= bias + 26 { 26 } else { k - bias };
            if d < t { break; }
            w = w.checked_mul(36 - t)?;
            k += 36;
        }
        let len = out.len() as u32 + 1;
        bias = adapt(i - old, len, old == 0);
        n = n.checked_add(i / len)?;
        i %= len;
        out.insert(i as usize, char::from_u32(n)?);
        i += 1;
    }
    Some(out.into_iter().collect())
}

/// Превращает ввод адресной строки в адрес либо возвращает None (значит, это поисковый запрос).
pub fn from_user_input(s: &str) -> Option<Url> {
    let t = s.trim();
    if t.is_empty() { return None; }
    let low = t.to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") || low.starts_with("aska://") { return Url::parse(t); }
    if t.contains(char::is_whitespace) { return None; }
    let host = t.split(['/', '?', '#']).next().unwrap_or("");
    let bare = host.split(':').next().unwrap_or("");
    if bare == "localhost" || bare == "127.0.0.1" { return Url::parse(&format!("http://{t}")); }
    let tld = bare.rsplit('.').next().unwrap_or("");
    let ipv4 = bare.split('.').count() == 4 && bare.split('.').all(|p| p.parse::<u8>().is_ok());
    let ok = ipv4 || (bare.contains('.') && !bare.starts_with('.') && tld.chars().count() >= 2 && tld.chars().all(|c| c.is_alphabetic() || c == '-' || tld.starts_with("xn--")));
    if ok { Url::parse(&format!("https://{t}")) } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn j(b: &str, r: &str) -> String { Url::parse(b).unwrap().join(r).unwrap().to_string() }
    #[test] fn resolve() {
        assert_eq!(j("https://a.com/x/y?q#f", "../z"), "https://a.com/z");
        assert_eq!(j("https://a.com/x/y?q", "?n=1"), "https://a.com/x/y?n=1");
        assert_eq!(j("https://a.com/x/y", "//b.com"), "https://b.com/");
        assert_eq!(j("https://a.com/x/y", "#t"), "https://a.com/x/y#t");
        assert_eq!(j("https://a.com/x/", "./k/../m"), "https://a.com/x/m");
    }
    #[test] fn idn() {
        let u = Url::parse("https://пример.рф/путь").unwrap();
        assert_eq!(u.host, "xn--e1afmkfd.xn--p1ai");
        assert_eq!(u.display(), "пример.рф/путь");
        // Омограф apple.com показываем как punycode.
        assert!(Url::parse("https://аррӏе.com").unwrap().display_host().starts_with("xn--"));
    }
    #[test] fn userinfo_dropped() { assert_eq!(Url::parse("https://bank.com@evil.com/").unwrap().host, "evil.com"); }
    #[test] fn input() {
        assert!(from_user_input("ru.wikipedia.org").is_some());
        assert!(from_user_input("что такое rust").is_none());
        assert!(from_user_input("rust").is_none());
    }
    #[test] fn sites() { assert_eq!(site_of("a.b.example.co.uk"), "example.co.uk"); assert_eq!(site_of("ru.wikipedia.org"), "wikipedia.org"); }
}
