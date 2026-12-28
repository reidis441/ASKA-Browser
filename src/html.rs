//! HTML: токенизатор и построитель дерева, терпимый к битой разметке.
use crate::dom::*;

/// Предел вложенности: защита от страниц, пытающихся исчерпать стек рекурсией.
const MAX_DEPTH: usize = 400;
const MAX_NODES: usize = 1_500_000;

fn is_void(t: &str) -> bool { matches!(t, "area" | "base" | "br" | "col" | "embed" | "hr" | "img" | "input" | "link" | "meta" | "param" | "source" | "track" | "wbr" | "basefont" | "bgsound" | "frame" | "keygen") }
fn is_raw(t: &str) -> bool { matches!(t, "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes") }
fn is_formatting(t: &str) -> bool { matches!(t, "a" | "b" | "big" | "code" | "em" | "font" | "i" | "nobr" | "s" | "small" | "strike" | "strong" | "tt" | "u") }
fn closes_p(t: &str) -> bool { matches!(t, "address" | "article" | "aside" | "blockquote" | "center" | "details" | "dialog" | "dir" | "div" | "dl" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hgroup" | "hr" | "main" | "menu" | "nav" | "ol" | "p" | "pre" | "search" | "section" | "summary" | "table" | "ul" | "li" | "dd" | "dt" | "plaintext" | "listing") }
fn head_tag(t: &str) -> bool { matches!(t, "base" | "link" | "meta" | "title" | "style" | "script" | "template" | "noscript") }
fn scope_boundary(t: &str) -> bool { matches!(t, "html" | "table" | "td" | "th" | "caption" | "template" | "button" | "object" | "marquee" | "applet" | "foreignobject") }

struct Builder { /// скрипты включены: их текст, комментарии нужны, а noscript — нет
    js: bool, dom: Dom, stack: Vec<Id>, fmt: Vec<Id>, html: Id, head: Id, body: Id }

impl Builder {
    fn cur(&self) -> Id { *self.stack.last().unwrap() }
    fn in_stack(&self, t: &str) -> bool { self.stack.iter().any(|&n| self.dom.tag(n) == t) }
    fn in_scope(&self, t: &str) -> bool {
        for &n in self.stack.iter().rev() { let g = self.dom.tag(n); if g == t { return true; } if scope_boundary(g) { return false; } }
        false
    }
    fn pop_to(&mut self, t: &str) {
        while let Some(&n) = self.stack.last() {
            if n == self.body || n == self.html { break; }
            self.stack.pop();
            if self.dom.tag(n) == t { break; }
        }
    }
    fn pop_until(&mut self, ts: &[&str]) {
        while let Some(&n) = self.stack.last() { if n == self.body || n == self.html || ts.contains(&self.dom.tag(n)) { break; } self.stack.pop(); }
    }
    fn ensure_body(&mut self) {
        if self.body == NONE {
            self.body = self.dom.element("body", vec![]);
            self.dom.append(self.html, self.body);
            self.stack = vec![self.html, self.body];
        }
    }
    /// Восстановление форматирующих элементов: `<b><p>a</b>b</p>` и подобное.
    fn reconstruct(&mut self) {
        let mut i = self.fmt.len();
        while i > 0 && !self.stack.contains(&self.fmt[i - 1]) { i -= 1; }
        while i < self.fmt.len() {
            if self.stack.len() >= MAX_DEPTH { return; }
            let d = self.dom.node(self.fmt[i]).data.clone();
            let n = self.dom.create(d);
            let p = self.cur();
            self.dom.append(p, n);
            self.stack.push(n);
            self.fmt[i] = n;
            i += 1;
        }
    }
    fn insert(&mut self, n: Id) {
        let p = self.cur();
        if matches!(self.dom.tag(p), "table" | "tbody" | "thead" | "tfoot" | "tr") {
            let t = self.dom.tag(n);
            let ok = matches!(t, "caption" | "colgroup" | "col" | "tbody" | "thead" | "tfoot" | "tr" | "td" | "th" | "style" | "script" | "template" | "form") || (t == "input" && self.dom.attr(n, "type") == Some("hidden"));
            if !ok {
                // foster parenting: чужое содержимое таблицы выносится перед ней
                if let Some(&tb) = self.stack.iter().rev().find(|&&x| self.dom.tag(x) == "table") {
                    if let Some(pp) = self.dom.parent(tb) { self.dom.insert_before(pp, n, tb); return; }
                }
            }
        }
        self.dom.append(p, n);
    }
    fn text(&mut self, s: &str) {
        if s.is_empty() { return; }
        let ws = s.bytes().all(|b| b.is_ascii_whitespace());
        if self.body == NONE {
            if matches!(self.dom.tag(self.cur()), "title" | "style" | "script" | "noscript" | "textarea" | "xmp" | "template") { let n = self.dom.create(Data::Text(s.into())); let p = self.cur(); self.dom.append(p, n); return; }
            if ws { return; }
            self.ensure_body();
        }
        let p = self.cur();
        let tblish = matches!(self.dom.tag(p), "table" | "tbody" | "thead" | "tfoot" | "tr" | "colgroup");
        if ws && tblish { return; }
        if !ws { self.reconstruct(); }
        let p = self.cur();
        if !tblish {
            if let Some(&l) = self.dom.children(p).last() { if let Data::Text(t) = &mut self.dom.nodes[l as usize].data { t.push_str(s); *self.dom.wet.get_mut() = None; return; } }
        }
        let n = self.dom.create(Data::Text(s.into()));
        self.insert(n);
    }
    fn start(&mut self, tag: &str, attrs: Vec<(Box<str>, Box<str>)>, self_close: bool) {
        if self.dom.nodes.len() > MAX_NODES { return; }
        match tag {
            "html" | "body" | "head" => {
                if tag == "body" { self.ensure_body(); }
                let t = match tag { "html" => self.html, "body" => self.body, _ => self.head };
                *self.dom.wet.get_mut() = None; for (k, v) in attrs { if self.dom.attr(t, &k).is_none() {
                    if let Data::Element { attrs, id, classes, .. } = &mut self.dom.nodes[t as usize].data {
                        if &*k == "id" { *id = v.clone(); }
                        if &*k == "class" { *classes = v.split_ascii_whitespace().map(Into::into).collect(); }
                        attrs.push((k, v));
                    }
                } }
                return;
            }
            _ => {}
        }
        if self.body == NONE {
            if head_tag(tag) {
                let n = self.dom.element(tag, attrs);
                let p = self.cur();
                self.dom.append(p, n);
                if !is_void(tag) { self.stack.push(n); }
                return;
            }
            self.ensure_body();
        }
        let svg = self.stack.iter().any(|&n| self.dom.tag(n) == "svg");
        if !svg {
            if closes_p(tag) && self.in_scope("p") { self.pop_to("p"); }
            match tag {
                "li" => { for i in (0..self.stack.len()).rev() { let t = self.dom.tag(self.stack[i]); if t == "li" { self.stack.truncate(i); break; } if matches!(t, "ul" | "ol" | "menu") || scope_boundary(t) || self.stack[i] == self.body { break; } } }
                "dd" | "dt" => { for i in (0..self.stack.len()).rev() { let t = self.dom.tag(self.stack[i]); if matches!(t, "dd" | "dt") { self.stack.truncate(i); break; } if t == "dl" || scope_boundary(t) || self.stack[i] == self.body { break; } } }
                "option" => if self.dom.tag(self.cur()) == "option" { self.stack.pop(); },
                "optgroup" => self.pop_until(&["select"]),
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => if matches!(self.dom.tag(self.cur()), "h1" | "h2" | "h3" | "h4" | "h5" | "h6") { self.stack.pop(); },
                "a" => if self.in_scope("a") { self.end("a"); } else { let d = &self.dom; self.fmt.retain(|&n| d.tag(n) != "a"); },
                "button" => if self.in_stack("button") { self.pop_to("button"); },
                "tr" => if self.in_stack("table") { self.pop_until(&["tbody", "thead", "tfoot", "table"]); if self.dom.tag(self.cur()) == "table" { self.push_new("tbody"); } },
                "td" | "th" => if self.in_stack("table") {
                    self.pop_until(&["tr", "tbody", "thead", "tfoot", "table"]);
                    if self.dom.tag(self.cur()) == "table" { self.push_new("tbody"); }
                    if self.dom.tag(self.cur()) != "tr" { self.push_new("tr"); }
                },
                "tbody" | "thead" | "tfoot" | "caption" | "colgroup" => if self.in_stack("table") { self.pop_until(&["table"]); },
                "col" => if self.in_stack("table") { self.pop_until(&["colgroup", "table"]); },
                _ => {}
            }
            if matches!(tag, "td" | "th" | "caption") { self.fmt.clear(); }
        }
        if !closes_p(tag) && !matches!(tag, "tr" | "td" | "th" | "tbody" | "thead" | "tfoot" | "caption" | "colgroup" | "col" | "script" | "style" | "option" | "source") && !svg { self.reconstruct(); }
        let n = self.dom.element(tag, attrs);
        self.insert(n);
        if is_void(tag) || (self_close && (svg || tag == "svg")) || self.stack.len() >= MAX_DEPTH { return; }
        self.stack.push(n);
        if is_formatting(tag) && !svg { self.fmt.push(n); if self.fmt.len() > 24 { self.fmt.remove(0); } }
    }
    fn push_new(&mut self, t: &str) { let n = self.dom.element(t, vec![]); let p = self.cur(); self.dom.append(p, n); self.stack.push(n); }
    fn end(&mut self, tag: &str) {
        match tag {
            "body" | "html" | "head" => return,
            "br" => { self.start("br", vec![], false); return; }
            "p" => { if !self.in_scope("p") { if self.body == NONE { return; } self.start("p", vec![], false); } self.pop_to("p"); return; }
            _ => {}
        }
        if is_formatting(tag) {
            if let Some(i) = self.fmt.iter().rposition(|&n| self.dom.tag(n) == tag) {
                let n = self.fmt.remove(i);
                if let Some(pos) = self.stack.iter().rposition(|&x| x == n) {
                    // Закрываем только если между ними нет блочных элементов: иначе они остаются открытыми.
                    let block = self.stack[pos + 1..].iter().any(|&x| { let t = self.dom.tag(x); closes_p(t) || matches!(t, "td" | "th") });
                    if block {
                        self.stack.remove(pos);
                        // Перенос «потерянного» блока: содержимое остаётся внутри, стиль унаследуется по дереву.
                        return;
                    }
                    self.stack.truncate(pos);
                }
                return;
            }
        }
        for i in (0..self.stack.len()).rev() {
            let n = self.stack[i];
            if n == self.body || n == self.html || n == self.head { return; }
            let t = self.dom.tag(n);
            if t == tag { self.stack.truncate(i); return; }
            if matches!(t, "td" | "th" | "table" | "caption") && !matches!(tag, "table" | "tr" | "tbody" | "thead" | "tfoot" | "td" | "th" | "caption") { return; }
            if t == "table" && tag != "table" { return; }
        }
    }
}

pub fn parse(src: &str) -> Dom { parse_js(src, false) }
pub fn parse_js(src: &str, js: bool) -> Dom { let mut d = Dom::new(); document(&mut d, 0, src, js); d }
/// Переводы строк \r\n и \r по стандарту превращаются в \n до разбора
fn lines(s: &str) -> std::borrow::Cow<'_, str> { if s.contains('\r') { s.replace("\r\n", "\n").replace('\r', "\n").into() } else { s.into() } }
/// Строит документ внутри корня root
pub fn document(d: &mut Dom, root: Id, src: &str, js: bool) {
    let src = &*lines(src);
    let mut dom = std::mem::take(d);
    let html = dom.element("html", vec![]);
    dom.append(root, html);
    let head = dom.element("head", vec![]);
    dom.append(html, head);
    let mut b = Builder { js, dom, stack: vec![html, head], fmt: vec![], html, head, body: NONE };
    let doctype = build(&mut b, src);
    b.ensure_body();
    if root == 0 { b.dom.quirks = !doctype; }
    *d = b.dom;
}
/// Разбор XML: регистр имён сохраняется, ошибка разметки даёт документ с <parsererror>. Имена SVG и XHTML — строчные, как и везде в движке
pub fn xml(d: &mut Dom, root: Id, src: &str) -> bool {
    d.xml.insert(root);
    let Err(e) = xml_in(d, root, &lines(src.trim_start_matches('\u{feff}'))) else { return true };
    for c in std::mem::take(&mut d.nodes[root as usize].children) { d.nodes[c as usize].parent = NONE; d.release(c); }
    let p = d.element("parsererror", vec![]); let t = d.create(Data::Text(format!("Ошибка разбора XML: {e}"))); d.append(p, t); d.append(root, p); false
}
fn xml_in(d: &mut Dom, root: Id, src: &str) -> Result<(), String> {
    let s = src.as_bytes(); let (mut i, mut done) = (0, false);
    // узел, имя как написано, строчные ли имена внутри
    let mut open: Vec<(Id, &str, bool)> = vec![];
    let end = |c: u8| c.is_ascii_whitespace() || matches!(c, b'>' | b'/' | b'=' | b'<' | b'"' | b'\'');
    let until = |from: usize, z: &str| src[from..].find(z).map(|k| from + k).ok_or(format!("нет закрывающего {z}"));
    while i < s.len() {
        let cur = open.last().map(|x| x.0).unwrap_or(root);
        if s[i] != b'<' {
            let e = memchr(b'<', &s[i..]).map(|k| i + k).unwrap_or(s.len()); let t = &src[i..e]; i = e;
            if open.is_empty() { if !t.trim().is_empty() { return Err("текст вне корневого элемента".into()); } } else { let n = d.create(Data::Text(decode_entities(t, false))); d.append(cur, n); }
            continue;
        }
        let r = &src[i..];
        if r.starts_with("<!--") { let e = until(i + 4, "-->")?; let n = d.create(Data::Comment(src[i + 4..e].into())); d.append(cur, n); i = e + 3; continue; }
        if r.starts_with("<![CDATA[") { let e = until(i + 9, "]]>")?; if open.is_empty() { return Err("текст вне корневого элемента".into()); } if e > i + 9 { let n = d.create(Data::Text(src[i + 9..e].into())); d.append(cur, n); } i = e + 3; continue; }
        if r.starts_with("<?") { i = until(i + 2, "?>")? + 2; continue; }
        if r.starts_with("<!") { let mut e = until(i, ">")?; if src[i..e].contains('[') { e = until(until(i, "]")?, ">")?; } i = e + 1; continue; }
        if r.starts_with("</") {
            let e = until(i, ">")?; let Some((_, name, _)) = open.pop() else { return Err("лишний закрывающий тег".into()) };
            if src[i + 2..e].trim_end() != name { return Err(format!("закрыт </{}>, а открыт <{name}>", src[i + 2..e].trim_end())); }
            i = e + 1; continue;
        }
        if open.is_empty() && done { return Err("два корневых элемента".into()); }
        let mut j = i + 1; while j < s.len() && !end(s[j]) { j += 1; }
        let name = &src[i + 1..j]; if name.is_empty() || name.as_bytes()[0].is_ascii_digit() { return Err("неверное имя тега".into()); }
        let mut at: Vec<(Box<str>, Box<str>)> = vec![];
        let shut = loop {
            let gap = j; while j < s.len() && s[j].is_ascii_whitespace() { j += 1; }
            match s.get(j) { None => return Err(format!("не закончен тег <{name}>")), Some(b'>') => { j += 1; break false; } Some(b'/') if s.get(j + 1) == Some(&b'>') => { j += 2; break true; } _ => {} }
            let k = j; while j < s.len() && !end(s[j]) { j += 1; } let key = &src[k..j]; if key.is_empty() || k == gap { return Err(format!("неверный атрибут в <{name}>")); }
            while j < s.len() && s[j].is_ascii_whitespace() { j += 1; } if s.get(j) != Some(&b'=') { return Err(format!("у атрибута {key} нет значения")); }
            j += 1; while j < s.len() && s[j].is_ascii_whitespace() { j += 1; }
            let Some(&q @ (b'"' | b'\'')) = s.get(j) else { return Err(format!("значение {key} без кавычек")) };
            let e = memchr(q, &s[j + 1..]).map(|k| j + 1 + k).ok_or("не закрыта кавычка")?;
            if at.iter().any(|a| &*a.0 == key) { return Err(format!("атрибут {key} повторён")); }
            at.push((key.into(), decode_entities(&src[j + 1..e], true).into())); j = e + 1;
        };
        i = j;
        let low = match at.iter().find(|a| &*a.0 == "xmlns") { Some(a) => matches!(&*a.1, "http://www.w3.org/2000/svg" | "http://www.w3.org/1999/xhtml"), None => open.last().is_some_and(|x| x.2) };
        let low_tag = low && !name.contains(':'); if low_tag { for a in &mut at { if a.0.bytes().any(|b| b.is_ascii_uppercase()) { a.0 = a.0.to_ascii_lowercase().into(); } } }
        let n = if low_tag { d.element(&name.to_ascii_lowercase(), at) } else { d.element(name, at) };
        d.append(cur, n); done = true; if !shut { if open.len() > 2000 { return Err("слишком глубокая вложенность".into()); } open.push((n, name, low)); }
    }
    match open.last() { Some(x) => Err(format!("не закрыт <{}>", x.1)), None if !done => Err("нет корневого элемента".into()), _ => Ok(()) }
}
/// innerHTML: разбирает кусок разметки в контексте элемента ctx и возвращает фрагмент
pub fn fragment(d: &mut Dom, src: &str, ctx: &str) -> Id {
    let src = &*lines(src);
    let mut dom = std::mem::take(d);
    let html = dom.create(Data::Fragment);
    let root = dom.element(ctx, vec![]);
    let mut b = Builder { js: true, dom, stack: vec![html, root], fmt: vec![], html, head: NONE, body: root };
    build(&mut b, src);
    *d = b.dom;
    let ch = std::mem::take(&mut d.nodes[root as usize].children);
    for &c in &ch { d.nodes[c as usize].parent = html; }
    d.nodes[html as usize].children = ch;
    d.release(root);
    html
}
fn build(b: &mut Builder, src: &str) -> bool {
    let s = src.as_bytes();
    let mut i = 0;
    let mut text = 0;
    let mut doctype = false;
    while i < s.len() {
        if s[i] != b'<' { i += memchr(b'<', &s[i..]).unwrap_or(s.len() - i); continue; }
        let nx = s.get(i + 1).copied().unwrap_or(0);
        if !(nx.is_ascii_alphabetic() || nx == b'/' || nx == b'!' || nx == b'?') { i += 1; continue; }
        if text < i { b.text(&decode_entities(&src[text..i], false)); }
        if src[i..].starts_with("<!--") {
            let r = &src[i + 4..];
            if b.js { let e = r.find("-->").unwrap_or(r.len()); let n = b.dom.create(Data::Comment(if r.starts_with('>') || r.starts_with("->") { String::new() } else { r[..e].to_string() })); let p = b.cur(); b.dom.append(p, n); }
            i = if r.starts_with('>') { i + 5 } else if r.starts_with("->") { i + 6 } else { r.find("-->").map(|k| i + 4 + k + 3).unwrap_or(s.len()) };
            text = i;
            continue;
        }
        if src[i..].starts_with("<![CDATA[") {
            let e = src[i..].find("]]>").map(|k| i + k).unwrap_or(s.len());
            b.text(&src[(i + 9).min(e)..e]);
            i = (e + 3).min(s.len());
            text = i;
            continue;
        }
        if nx == b'!' || nx == b'?' {
            let e = memchr(b'>', &s[i..]).map(|k| i + k + 1).unwrap_or(s.len());
            if src[i..e].len() > 9 && src.is_char_boundary(i + 9) && src[i + 2..i + 9].eq_ignore_ascii_case("doctype") { doctype = true; }
            i = e; text = i; continue;
        }
        let close = nx == b'/';
        let mut j = i + if close { 2 } else { 1 };
        if close && !s.get(j).map(|c| c.is_ascii_alphabetic()).unwrap_or(false) {
            i = memchr(b'>', &s[i..]).map(|k| i + k + 1).unwrap_or(s.len()); text = i; continue;
        }
        let st = j;
        while j < s.len() && !s[j].is_ascii_whitespace() && s[j] != b'>' && s[j] != b'/' { j += 1; }
        let tag = src[st..j].to_ascii_lowercase();
        let mut attrs = vec![];
        let mut self_close = false;
        loop {
            while j < s.len() && (s[j].is_ascii_whitespace() || s[j] == b'/') { self_close = s[j] == b'/'; j += 1; }
            if j >= s.len() { break; }
            if s[j] == b'>' { j += 1; break; }
            self_close = false;
            let ns = j;
            j += 1;
            while j < s.len() && !s[j].is_ascii_whitespace() && !matches!(s[j], b'=' | b'>' | b'/') { j += 1; }
            let name = src[ns..j].to_ascii_lowercase();
            while j < s.len() && s[j].is_ascii_whitespace() { j += 1; }
            let mut val = String::new();
            if j < s.len() && s[j] == b'=' {
                j += 1;
                while j < s.len() && s[j].is_ascii_whitespace() { j += 1; }
                if j < s.len() && (s[j] == b'"' || s[j] == b'\'') {
                    let q = s[j];
                    let e = memchr(q, &s[j + 1..]).map(|k| j + 1 + k).unwrap_or(s.len());
                    val = decode_entities(&src[j + 1..e], true);
                    j = (e + 1).min(s.len());
                } else {
                    let vs = j;
                    while j < s.len() && !s[j].is_ascii_whitespace() && s[j] != b'>' { j += 1; }
                    val = decode_entities(&src[vs..j], true);
                }
            }
            if !close && attrs.len() < 256 { attrs.push((name.into_boxed_str(), val.into_boxed_str())); }
        }
        i = j;
        text = i;
        if close { b.end(&tag); continue; }
        let in_svg = b.in_stack("svg");
        b.start(&tag, attrs, self_close);
        let rcdata = matches!(tag.as_str(), "title" | "textarea") && !in_svg;
        if (is_raw(&tag) || rcdata || b.js && tag == "noscript") && !(self_close && in_svg) {
            let e = find_close(s, i, tag.as_bytes()).unwrap_or(s.len());
            let body = &src[i..e];
            let body = if tag == "textarea" { body.strip_prefix("\r\n").or(body.strip_prefix('\n')).unwrap_or(body) } else { body };
            if (b.js || tag != "script") && !body.is_empty() {
                let t = if rcdata { decode_entities(body, false) } else { body.to_string() };
                let n = b.dom.create(Data::Text(t));
                let p = b.cur();
                b.dom.append(p, n);
            }
            i = memchr(b'>', &s[e..]).map(|k| e + k + 1).unwrap_or(s.len());
            text = i;
            b.end(&tag);
        }
    }
    if text < s.len() { b.text(&decode_entities(&src[text..], false)); }
    doctype
}

pub fn memchr(c: u8, s: &[u8]) -> Option<usize> { s.iter().position(|&b| b == c) }

fn find_close(s: &[u8], mut i: usize, tag: &[u8]) -> Option<usize> {
    while i + 2 + tag.len() <= s.len() {
        if s[i] == b'<' && s[i + 1] == b'/' && s[i + 2..i + 2 + tag.len()].eq_ignore_ascii_case(tag)
            && s.get(i + 2 + tag.len()).map(|c| c.is_ascii_whitespace() || *c == b'>' || *c == b'/').unwrap_or(true) { return Some(i); }
        i += 1;
    }
    None
}

pub fn decode_entities(s: &str, attr: bool) -> String {
    if !s.contains('&') { return s.replace('\0', ""); }
    let mut o = String::with_capacity(s.len());
    let mut r = s;
    while let Some(i) = r.find('&') {
        o.push_str(&r[..i]);
        r = &r[i..];
        let b = r.as_bytes();
        if b.get(1) == Some(&b'#') {
            let hex = matches!(b.get(2), Some(b'x' | b'X'));
            let st = if hex { 3 } else { 2 };
            let mut e = st;
            while e < b.len() && if hex { b[e].is_ascii_hexdigit() } else { b[e].is_ascii_digit() } { e += 1; }
            if e > st {
                let n = u32::from_str_radix(&r[st..e], if hex { 16 } else { 10 }).unwrap_or(0xfffd);
                let n = if (0x80..0xa0).contains(&n) { CP1252[(n - 0x80) as usize] as u32 } else { n };
                o.push(char::from_u32(n).filter(|&c| c != '\0').unwrap_or('\u{fffd}'));
                r = &r[if b.get(e) == Some(&b';') { e + 1 } else { e }..];
                continue;
            }
        } else {
            let mut e = 1;
            while e < b.len() && e < 32 && b[e].is_ascii_alphanumeric() { e += 1; }
            let semi = b.get(e) == Some(&b';');
            if let Some(c) = entity(&r[1..e]) {
                let legacy = matches!(&r[1..e], "amp" | "lt" | "gt" | "quot" | "nbsp" | "copy" | "reg" | "laquo" | "raquo" | "middot" | "shy");
                if semi || (legacy && !(attr && b.get(e) == Some(&b'='))) { o.push_str(c); r = &r[if semi { e + 1 } else { e }..]; continue; }
            }
        }
        o.push('&');
        r = &r[1..];
    }
    o.push_str(r);
    o
}

pub const CP1252: [char; 32] = ['€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ'];

fn entity(n: &str) -> Option<&'static str> {
    Some(match n {
        "amp" | "AMP" => "&", "lt" | "LT" => "<", "gt" | "GT" => ">", "quot" | "QUOT" => "\"", "apos" => "'", "nbsp" => "\u{a0}",
        "iexcl" => "¡", "cent" => "¢", "pound" => "£", "curren" => "¤", "yen" => "¥", "brvbar" => "¦", "sect" => "§", "uml" => "¨",
        "copy" => "©", "ordf" => "ª", "laquo" => "«", "not" => "¬", "shy" => "\u{ad}", "reg" => "®", "macr" => "¯", "deg" => "°",
        "plusmn" => "±", "sup2" => "²", "sup3" => "³", "acute" => "´", "micro" => "µ", "para" => "¶", "middot" => "·", "cedil" => "¸",
        "sup1" => "¹", "ordm" => "º", "raquo" => "»", "frac14" => "¼", "frac12" => "½", "frac34" => "¾", "iquest" => "¿",
        "Agrave" => "À", "Aacute" => "Á", "Acirc" => "Â", "Atilde" => "Ã", "Auml" => "Ä", "Aring" => "Å", "AElig" => "Æ", "Ccedil" => "Ç",
        "Egrave" => "È", "Eacute" => "É", "Ecirc" => "Ê", "Euml" => "Ë", "Igrave" => "Ì", "Iacute" => "Í", "Icirc" => "Î", "Iuml" => "Ï",
        "ETH" => "Ð", "Ntilde" => "Ñ", "Ograve" => "Ò", "Oacute" => "Ó", "Ocirc" => "Ô", "Otilde" => "Õ", "Ouml" => "Ö", "times" => "×",
        "Oslash" => "Ø", "Ugrave" => "Ù", "Uacute" => "Ú", "Ucirc" => "Û", "Uuml" => "Ü", "Yacute" => "Ý", "THORN" => "Þ", "szlig" => "ß",
        "agrave" => "à", "aacute" => "á", "acirc" => "â", "atilde" => "ã", "auml" => "ä", "aring" => "å", "aelig" => "æ", "ccedil" => "ç",
        "egrave" => "è", "eacute" => "é", "ecirc" => "ê", "euml" => "ë", "igrave" => "ì", "iacute" => "í", "icirc" => "î", "iuml" => "ï",
        "eth" => "ð", "ntilde" => "ñ", "ograve" => "ò", "oacute" => "ó", "ocirc" => "ô", "otilde" => "õ", "ouml" => "ö", "divide" => "÷",
        "oslash" => "ø", "ugrave" => "ù", "uacute" => "ú", "ucirc" => "û", "uuml" => "ü", "yacute" => "ý", "thorn" => "þ", "yuml" => "ÿ",
        "OElig" => "Œ", "oelig" => "œ", "Scaron" => "Š", "scaron" => "š", "Yuml" => "Ÿ", "fnof" => "ƒ", "circ" => "ˆ", "tilde" => "˜",
        "Alpha" => "Α", "Beta" => "Β", "Gamma" => "Γ", "Delta" => "Δ", "Omega" => "Ω", "Sigma" => "Σ", "Pi" => "Π", "Phi" => "Φ", "Theta" => "Θ", "Lambda" => "Λ",
        "alpha" => "α", "beta" => "β", "gamma" => "γ", "delta" => "δ", "epsilon" => "ε", "zeta" => "ζ", "eta" => "η", "theta" => "θ", "iota" => "ι", "kappa" => "κ",
        "lambda" => "λ", "mu" => "μ", "nu" => "ν", "xi" => "ξ", "pi" => "π", "rho" => "ρ", "sigma" => "σ", "tau" => "τ", "phi" => "φ", "chi" => "χ", "psi" => "ψ", "omega" => "ω",
        "ensp" => "\u{2002}", "emsp" => "\u{2003}", "thinsp" => "\u{2009}", "hairsp" => "\u{200a}", "zwnj" => "\u{200c}", "zwj" => "\u{200d}", "lrm" => "\u{200e}", "rlm" => "\u{200f}",
        "ndash" => "–", "mdash" => "—", "lsquo" => "‘", "rsquo" => "’", "sbquo" => "‚", "ldquo" => "“", "rdquo" => "”", "bdquo" => "„", "dagger" => "†", "Dagger" => "‡",
        "bull" => "•", "hellip" => "…", "permil" => "‰", "prime" => "′", "Prime" => "″", "lsaquo" => "‹", "rsaquo" => "›", "oline" => "‾", "frasl" => "⁄", "euro" => "€",
        "trade" => "™", "larr" => "←", "uarr" => "↑", "rarr" => "→", "darr" => "↓", "harr" => "↔", "crarr" => "↵", "lArr" => "⇐", "rArr" => "⇒", "hArr" => "⇔",
        "forall" => "∀", "part" => "∂", "exist" => "∃", "empty" => "∅", "nabla" => "∇", "isin" => "∈", "notin" => "∉", "ni" => "∋", "prod" => "∏", "sum" => "∑", "minus" => "−",
        "lowast" => "∗", "radic" => "√", "prop" => "∝", "infin" => "∞", "ang" => "∠", "and" => "∧", "or" => "∨", "cap" => "∩", "cup" => "∪", "int" => "∫", "there4" => "∴",
        "sim" => "∼", "cong" => "≅", "asymp" => "≈", "ne" => "≠", "equiv" => "≡", "le" => "≤", "ge" => "≥", "sub" => "⊂", "sup" => "⊃", "oplus" => "⊕", "otimes" => "⊗", "perp" => "⊥", "sdot" => "⋅",
        "loz" => "◊", "spades" => "♠", "clubs" => "♣", "hearts" => "♥", "diams" => "♦", "check" => "✓", "star" => "☆", "starf" => "★", "numero" => "№", "num" => "#", "colon" => ":", "comma" => ",", "period" => ".", "lpar" => "(", "rpar" => ")", "lbrack" => "[", "rbrack" => "]", "lbrace" | "lcub" => "{", "rbrace" | "rcub" => "}", "sol" => "/", "bsol" => "\\", "vert" => "|", "lowbar" => "_", "commat" => "@", "excl" => "!", "quest" => "?", "percnt" => "%", "dollar" => "$", "equals" => "=", "plus" => "+", "semi" => ";", "NewLine" => "\n", "Tab" => "\t", "times;" => "×",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn dump(d: &Dom, n: Id) -> String {
        match &d.node(n).data {
            Data::Text(t) => t.clone(),
            _ => { let i: String = d.children(n).iter().map(|&c| dump(d, c)).collect(); let t = d.tag(n); if t.is_empty() { i } else { format!("<{t}>{i}</{t}>") } }
        }
    }
    fn body(s: &str) -> String { let d = parse(s); let b = d.find_tag(0, "body").unwrap(); dump(&d, b) }
    #[test] fn implied_ends() { assert_eq!(body("<p>a<p>b<ul><li>1<li>2</ul>"), "<body><p>a</p><p>b</p><ul><li>1</li><li>2</li></ul></body>"); }
    #[test] fn tables() { assert_eq!(body("<table><tr><td>1<td>2<tr><td>3</table>x"), "<body><table><tbody><tr><td>1</td><td>2</td></tr><tr><td>3</td></tr></tbody></table>x</body>"); }
    #[test] fn entities() { assert_eq!(body("a &amp; b &lt;i&gt; &#1078; &unknown; &copy"), "<body>a & b <i> ж &unknown; ©</body>"); }
    #[test] fn formatting() { assert_eq!(body("<b>a<i>b</b>c</i>d"), "<body><b>a<i>b</i></b><i>c</i>d</body>"); }
    #[test] fn script_text_is_dropped() { assert_eq!(body("x<script>if (a<b) '</div>'</script>y"), "<body>x<script></script>y</body>"); }
    #[test] fn garbage_never_panics() {
        let mut x = 12345u32;
        for _ in 0..3000 {
            let s: String = (0..60).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); ["<", ">", "/", "!", "--", "table", "td", "p", "b", "a", "\"", "=", " ", "&", "#", ";", "ж", "svg", "script", "</"][(x >> 16) as usize % 20] }).collect();
            parse(&s);
        }
    }
    #[test] fn deep_nesting_is_capped() { parse(&"<div>".repeat(100_000)); }
}
