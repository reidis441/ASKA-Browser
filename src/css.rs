//! CSS: токены, селекторы, таблицы стилей, медиазапросы.
use crate::dom::*;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Ident(Rc<str>),
    Func(Rc<str>, Rc<[Tok]>),
    /// Скобки без имени: '(' или '['
    Block(char, Rc<[Tok]>),
    Num(f32),
    Pct(f32),
    Dim(f32, Unit),
    Hash(Rc<str>),
    Str(Rc<str>),
    Url(Rc<str>),
    Comma,
    Delim(char),
    Ws,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Unit { Px, Em, Rem, Ex, Ch, Vw, Vh, Vmin, Vmax, Fr, Deg, S, Dppx, Other }

fn unit(u: &str) -> (Unit, f32) {
    match u.to_ascii_lowercase().as_str() {
        "px" => (Unit::Px, 1.0), "em" => (Unit::Em, 1.0), "rem" => (Unit::Rem, 1.0), "ex" => (Unit::Ex, 1.0), "ch" => (Unit::Ch, 1.0),
        "vw" | "svw" | "dvw" | "lvw" | "vi" | "cqw" | "cqi" => (Unit::Vw, 1.0), "vh" | "svh" | "dvh" | "lvh" | "vb" | "cqh" => (Unit::Vh, 1.0),
        "vmin" => (Unit::Vmin, 1.0), "vmax" => (Unit::Vmax, 1.0),
        "pt" => (Unit::Px, 4.0 / 3.0), "pc" => (Unit::Px, 16.0), "in" => (Unit::Px, 96.0), "cm" => (Unit::Px, 96.0 / 2.54), "mm" => (Unit::Px, 9.6 / 2.54), "q" => (Unit::Px, 2.4 / 2.54),
        "fr" => (Unit::Fr, 1.0), "deg" => (Unit::Deg, 1.0), "rad" => (Unit::Deg, 57.29578), "turn" => (Unit::Deg, 360.0), "grad" => (Unit::Deg, 0.9),
        "s" => (Unit::S, 1.0), "ms" => (Unit::S, 0.001), "dppx" | "x" => (Unit::Dppx, 1.0), "dpi" => (Unit::Dppx, 1.0 / 96.0), _ => (Unit::Other, 1.0),
    }
}

struct Lexer<'a> { s: &'a [u8], src: &'a str, i: usize, depth: usize }
fn name_start(b: u8) -> bool { b.is_ascii_alphabetic() || b == b'_' || b >= 0x80 || b == b'\\' }
fn name_char(b: u8) -> bool { name_start(b) || b.is_ascii_digit() || b == b'-' }

impl<'a> Lexer<'a> {
    fn peek(&self, k: usize) -> u8 { self.s.get(self.i + k).copied().unwrap_or(0) }
    fn name(&mut self) -> String {
        let st = self.i;
        while self.i < self.s.len() && name_char(self.s[self.i]) && self.s[self.i] != b'\\' { self.i += 1; }
        if self.peek(0) != b'\\' { return self.src[st..self.i].to_string(); }
        let mut o = self.src[st..self.i].to_string();
        while self.i < self.s.len() && name_char(self.s[self.i]) {
            if self.s[self.i] == b'\\' { self.i += 1; self.escape(&mut o); }
            else { let c = self.src[self.i..].chars().next().unwrap(); o.push(c); self.i += c.len_utf8(); }
        }
        o
    }
    fn escape(&mut self, o: &mut String) {
        let st = self.i;
        while self.i < self.s.len() && self.i - st < 6 && self.s[self.i].is_ascii_hexdigit() { self.i += 1; }
        if self.i > st {
            o.push(u32::from_str_radix(&self.src[st..self.i], 16).ok().and_then(char::from_u32).filter(|c| *c != '\0').unwrap_or('\u{fffd}'));
            if self.peek(0).is_ascii_whitespace() && self.i < self.s.len() { self.i += 1; }
        } else if let Some(c) = self.src.get(self.i..).and_then(|x| x.chars().next()) { if c != '\n' { o.push(c); } self.i += c.len_utf8(); }
    }
    fn string(&mut self, q: u8) -> String {
        let mut o = String::new();
        while self.i < self.s.len() {
            let c = self.src[self.i..].chars().next().unwrap();
            self.i += c.len_utf8();
            if c as u32 == q as u32 || c == '\n' { break; }
            if c == '\\' { self.escape(&mut o); } else { o.push(c); }
        }
        o
    }
    fn tokens(&mut self, end: u8) -> Vec<Tok> {
        let mut v = vec![];
        while self.i < self.s.len() {
            let b = self.s[self.i];
            if b == end && end != 0 { self.i += 1; break; }
            match b {
                _ if b.is_ascii_whitespace() => { while self.peek(0).is_ascii_whitespace() && self.i < self.s.len() { self.i += 1; } if !matches!(v.last(), Some(Tok::Ws) | None) { v.push(Tok::Ws); } }
                b'"' | b'\'' => { self.i += 1; let s = self.string(b); v.push(Tok::Str(s.into())); }
                b',' => { self.i += 1; if v.last() == Some(&Tok::Ws) { v.pop(); } v.push(Tok::Comma); while self.peek(0).is_ascii_whitespace() && self.i < self.s.len() { self.i += 1; } }
                b'#' => { self.i += 1; let n = self.name(); v.push(Tok::Hash(n.into())); }
                b'(' | b'[' | b'{' => {
                    self.i += 1;
                    let e = match b { b'(' => b')', b'[' => b']', _ => b'}' };
                    let inner = self.nested(e);
                    v.push(Tok::Block(b as char, inner.into()));
                }
                _ if b.is_ascii_digit() || (b == b'.' && self.peek(1).is_ascii_digit()) || ((b == b'-' || b == b'+') && (self.peek(1).is_ascii_digit() || (self.peek(1) == b'.' && self.peek(2).is_ascii_digit()))) => {
                    let st = self.i;
                    self.i += 1;
                    let mut dot = b == b'.';
                    loop {
                        let c = self.peek(0);
                        if c.is_ascii_digit() { self.i += 1; }
                        else if c == b'.' && !dot && self.peek(1).is_ascii_digit() { dot = true; self.i += 1; }
                        else if (c == b'e' || c == b'E') && (self.peek(1).is_ascii_digit() || (matches!(self.peek(1), b'-' | b'+') && self.peek(2).is_ascii_digit())) { self.i += 2; dot = true; }
                        else { break; }
                    }
                    let n: f32 = self.src[st..self.i].parse().unwrap_or(0.0);
                    if self.peek(0) == b'%' { self.i += 1; v.push(Tok::Pct(n)); }
                    else if self.i < self.s.len() && (name_start(self.peek(0))) { let u = self.name(); let (u, k) = unit(&u); v.push(Tok::Dim(n * k, u)); }
                    else { v.push(Tok::Num(n)); }
                }
                _ if name_start(b) || (b == b'-' && (name_start(self.peek(1)) || self.peek(1) == b'-')) => {
                    let n = self.name();
                    if n.is_empty() { self.i += 1; continue; }
                    if self.peek(0) == b'(' {
                        self.i += 1;
                        if n.eq_ignore_ascii_case("url") {
                            while self.peek(0).is_ascii_whitespace() && self.i < self.s.len() { self.i += 1; }
                            if !matches!(self.peek(0), b'"' | b'\'') {
                                let e = self.src[self.i..].find(')').map(|k| self.i + k).unwrap_or(self.s.len());
                                v.push(Tok::Url(self.src[self.i..e].trim().replace('\\', "").into()));
                                self.i = (e + 1).min(self.s.len());
                                continue;
                            }
                            let q = self.peek(0);
                            self.i += 1;
                            let s = self.string(q);
                            self.nested(b')');
                            v.push(Tok::Url(s.into()));
                            continue;
                        }
                        let a = self.nested(b')');
                        v.push(Tok::Func(n.to_ascii_lowercase().into(), a.into()));
                    } else { v.push(Tok::Ident(n.into())); }
                }
                _ => { let c = self.src[self.i..].chars().next().unwrap(); self.i += c.len_utf8(); v.push(Tok::Delim(c)); }
            }
        }
        if v.last() == Some(&Tok::Ws) { v.pop(); }
        v
    }
    fn nested(&mut self, e: u8) -> Vec<Tok> {
        if self.depth > 32 { self.i = self.s.len(); return vec![]; }
        self.depth += 1;
        let v = self.tokens(e);
        self.depth -= 1;
        v
    }
}

pub fn tokenize(s: &str) -> Vec<Tok> { Lexer { s: s.as_bytes(), src: s, i: 0, depth: 0 }.tokens(0) }

// ---------- Селекторы ----------

thread_local!(/// Элемент, от которого ищет querySelector (:scope)
    pub static SCOPE: std::cell::Cell<Id> = const { std::cell::Cell::new(NONE) });
#[derive(Clone, Debug)]
pub enum Pseudo {
    /// a, b, с конца, по типу
    Nth(i32, i32, bool, bool),
    OnlyChild(bool),
    Root, Empty, Link, Checked, Disabled, Enabled, PlaceholderShown,
    Never, Defined, Scope, /// :hover, :active, :focus-within (номер цепочки); true — только сам элемент
    State(u8, bool), FocusText, Attr(&'static str, bool),
    Not(Vec<Selector>), Is(Vec<Selector>), Has(Vec<(Comb, Selector)>),
    Lang(String), /// :dir(rtl), :dir(ltr)
    Dir(bool), /// :host, :host(…), :host-context(…)
    Host(Vec<Selector>, bool),
}
#[derive(Clone, Debug)]
pub struct AttrSel { name: Box<str>, op: u8, val: Box<str>, ci: bool }
#[derive(Clone, Debug, Default)]
pub struct Compound { pub tag: Option<Box<str>>, pub id: Option<Box<str>>, pub classes: Vec<Box<str>>, pub attrs: Vec<AttrSel>, pub pseudo: Vec<Pseudo> }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Comb { Desc, Child, Next, Sibling, /// ::slotted() и ::part(): слева — <slot> или хозяин теневого дерева
    Slot, Part }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
/// Other — известные другим браузерам части (::backdrop, ::selection…): правило верное, но рисовать нечего
pub enum PseudoEl { None, Before, After, Marker, Placeholder, Other }
/// Части хранятся справа налево: parts[0] — сам элемент.
#[derive(Clone, Debug)]
pub struct Selector { pub parts: Rc<[(Comb, Compound)]>, pub spec: u32, pub pe: PseudoEl }

pub fn parse_selector_list(s: &str) -> Option<Vec<Selector>> { split_top(s, ',').iter().map(|p| parse_selector(p)).collect() }

fn split_top(s: &str, sep: char) -> Vec<&str> {
    let (mut d, mut st, mut q) = (0i32, 0, None);
    let mut o = vec![];
    let mut esc = false;
    for (i, c) in s.char_indices() {
        if esc { esc = false; continue; }
        match (q, c) {
            (_, '\\') => esc = true,
            (Some(x), c) if x == c => q = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => q = Some(c),
            (None, '(' | '[') => d += 1,
            (None, ')' | ']') => d -= 1,
            (None, c) if c == sep && d == 0 => { o.push(&s[st..i]); st = i + c.len_utf8(); }
            _ => {}
        }
    }
    o.push(&s[st..]);
    o
}

fn parse_selector(s: &str) -> Option<Selector> {
    let s = s.trim();
    if s.is_empty() || s.len() > 4000 { return None; }
    let mut lx = Lexer { s: s.as_bytes(), src: s, i: 0, depth: 0 };
    let mut parts: Vec<(Comb, Compound)> = vec![];
    let mut cur = Compound::default();
    let mut comb = Comb::Desc;
    let (mut a, mut b, mut c) = (0u32, 0u32, 0u32);
    let mut pe = PseudoEl::None;
    let mut any = false;
    while lx.i < s.len() {
        let ch = lx.peek(0);
        match ch {
            _ if ch.is_ascii_whitespace() || matches!(ch, b'>' | b'+' | b'~') => {
                let mut nc = Comb::Desc;
                while lx.i < s.len() && (lx.peek(0).is_ascii_whitespace() || matches!(lx.peek(0), b'>' | b'+' | b'~')) {
                    match lx.peek(0) { b'>' => nc = Comb::Child, b'+' => nc = Comb::Next, b'~' => nc = Comb::Sibling, _ => {} }
                    lx.i += 1;
                }
                if !any { return None; }
                parts.push((comb, std::mem::take(&mut cur)));
                comb = nc;
                any = false;
            }
            b'*' => { lx.i += 1; if lx.peek(0) == b'|' { lx.i += 1; } any = true; }
            b'#' => { lx.i += 1; cur.id = Some(lx.name().into()); a += 1; any = true; }
            b'.' => { lx.i += 1; let n = lx.name(); if n.is_empty() { return None; } cur.classes.push(n.into()); b += 1; any = true; }
            b'[' => {
                lx.i += 1;
                while lx.peek(0) == b' ' { lx.i += 1; }
                let name = lx.name().to_ascii_lowercase();
                while lx.peek(0) == b' ' { lx.i += 1; }
                let mut at = AttrSel { name: name.into(), op: 0, val: "".into(), ci: false };
                if lx.peek(0) != b']' {
                    at.op = lx.peek(0);
                    lx.i += if at.op == b'=' { 1 } else { 2 };
                    if lx.i >= s.len() || !s.is_char_boundary(lx.i) { return None; }
                    while lx.peek(0) == b' ' { lx.i += 1; }
                    let q = lx.peek(0);
                    at.val = if q == b'"' || q == b'\'' { lx.i += 1; lx.string(q) } else { let st = lx.i; while lx.i < s.len() && !matches!(lx.peek(0), b']' | b' ') { lx.i += 1; } s[st..lx.i].to_string() }.into();
                    while lx.i < s.len() && lx.peek(0) != b']' { if matches!(lx.peek(0), b'i' | b'I') { at.ci = true; } lx.i += 1; }
                }
                if lx.i >= s.len() { return None; }
                lx.i += 1;
                cur.attrs.push(at); b += 1; any = true;
            }
            b':' => {
                lx.i += 1;
                let el = lx.peek(0) == b':';
                if el { lx.i += 1; }
                let n = lx.name().to_ascii_lowercase();
                let mut arg = "";
                if lx.peek(0) == b'(' {
                    let st = lx.i + 1;
                    let mut d = 0;
                    while lx.i < s.len() { match lx.peek(0) { b'(' => d += 1, b')' => { d -= 1; if d == 0 { break; } } _ => {} } lx.i += 1; }
                    arg = &s[st.min(lx.i)..lx.i];
                    lx.i = (lx.i + 1).min(s.len());
                }
                any = true;
                if el && n == "slotted" { let i = parse_selector(arg)?; if i.parts.len() != 1 { return None; } if cur.id.is_none() && cur.classes.is_empty() && cur.attrs.is_empty() && cur.pseudo.is_empty() { cur.tag = Some("slot".into()); } b += (i.spec >> 8) & 255; c += (i.spec & 255) + 1; parts.push((comb, std::mem::replace(&mut cur, i.parts.first()?.1.clone()))); comb = Comb::Slot; continue; }
                if el && n == "part" { parts.push((comb, std::mem::take(&mut cur))); for w in arg.split_ascii_whitespace() { cur.attrs.push(AttrSel { name: "part".into(), op: b'~', val: w.into(), ci: false }); } c += 1; comb = Comb::Part; continue; }
                if n.starts_with("-webkit-") && el { pe = if n == "-webkit-input-placeholder" { PseudoEl::Placeholder } else { PseudoEl::Other }; c += 1; continue; }
                if el || matches!(n.as_str(), "before" | "after" | "first-line" | "first-letter") {
                    pe = match n.as_str() { "before" => PseudoEl::Before, "after" => PseudoEl::After, "marker" => PseudoEl::Marker, "placeholder" => PseudoEl::Placeholder, "backdrop" | "selection" | "first-line" | "first-letter" | "cue" | "file-selector-button" | "highlight" | "target-text" | "spelling-error" | "grammar-error" | "view-transition" | "view-transition-group" | "view-transition-image-pair" | "view-transition-old" | "view-transition-new" | "details-content" | "scroll-marker" | "scroll-marker-group" | "scroll-button" | "column" | "checkmark" | "picker" | "picker-icon" | "search-text" => PseudoEl::Other, _ => return None };
                    c += 1;
                    continue;
                }
                let maxspec = |v: &[Selector]| v.iter().map(|s| s.spec).max().unwrap_or(0);
                let forgiving = |x: &str| -> Vec<Selector> { split_top(x, ',').iter().filter_map(|p| parse_selector(p)).collect() };
                let p = match n.as_str() {
                    "first-child" => Pseudo::Nth(0, 1, false, false), "last-child" => Pseudo::Nth(0, 1, true, false),
                    "first-of-type" => Pseudo::Nth(0, 1, false, true), "last-of-type" => Pseudo::Nth(0, 1, true, true),
                    "only-child" => Pseudo::OnlyChild(false), "only-of-type" => Pseudo::OnlyChild(true),
                    "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => {
                        let x = arg.split(" of ").next().unwrap_or("");
                        let (p, q) = parse_anb(x)?;
                        Pseudo::Nth(p, q, n.contains("last"), n.contains("type"))
                    }
                    "host" | "host-context" => { let v = if arg.trim().is_empty() { vec![] } else { parse_selector_list(arg)? }; b += (maxspec(&v) >> 8) & 255; Pseudo::Host(v, n == "host-context") }
                    "root" => Pseudo::Root, "defined" => Pseudo::Defined, "scope" => Pseudo::Scope, "empty" => Pseudo::Empty, "link" | "any-link" => Pseudo::Link,
                    "checked" => Pseudo::Checked, "disabled" => Pseudo::Disabled, "enabled" => Pseudo::Enabled, "placeholder-shown" => Pseudo::PlaceholderShown,
                    "dir" => match arg.trim() { x if x.eq_ignore_ascii_case("rtl") => Pseudo::Dir(true), x if x.eq_ignore_ascii_case("ltr") => Pseudo::Dir(false), _ => Pseudo::Never },
                    "lang" => Pseudo::Lang(arg.trim_matches(|c| c == '"' || c == '\'' || c == ' ').to_ascii_lowercase()),
                    "not" => { let v = parse_selector_list(arg)?; let m = maxspec(&v); a += m >> 16; b += (m >> 8) & 255; c += m & 255; cur.pseudo.push(Pseudo::Not(v)); continue; }
                    "is" | "matches" | "-webkit-any" | "-moz-any" => { let v = forgiving(arg); let m = maxspec(&v); a += m >> 16; b += (m >> 8) & 255; c += m & 255; cur.pseudo.push(Pseudo::Is(v)); continue; }
                    "where" => { cur.pseudo.push(Pseudo::Is(forgiving(arg))); continue; }
                    "has" => {
                        let mut v = vec![];
                        for p in split_top(arg, ',') {
                            let p = p.trim();
                            let (cb, r) = match p.as_bytes().first()? { b'>' => (Comb::Child, &p[1..]), b'+' => (Comb::Next, &p[1..]), b'~' => (Comb::Sibling, &p[1..]), _ => (Comb::Desc, p) };
                            v.push((cb, parse_selector(r)?));
                        }
                        Pseudo::Has(v)
                    }
                    "hover" => Pseudo::State(0, false), "active" => Pseudo::State(1, false), "focus-within" => Pseudo::State(2, false), "focus" => Pseudo::State(2, true), "focus-visible" => Pseudo::FocusText,
                    "required" => Pseudo::Attr("required", true), "optional" => Pseudo::Attr("required", false), "open" => Pseudo::Attr("open", true), "popover-open" => Pseudo::Attr("popover-open", true), "modal" => Pseudo::Attr("modal-open", true), "fullscreen" | "-webkit-full-screen" => Pseudo::Attr("full-open", true), "read-only" => Pseudo::Attr("readonly", true),
                    "visited" | "target" | "invalid" | "valid" | "indeterminate" | "autofill" | "-webkit-autofill" | "user-invalid" | "user-valid" | "in-range" | "target-within" | "local-link" | "blank" | "current" | "past" | "future" | "playing" | "paused" | "seeking" | "buffering" | "stalled" | "muted" | "volume-locked" | "picture-in-picture" | "state" | "default" | "out-of-range" | "target-current" | "target-before" | "target-after" | "active-view-transition" | "active-view-transition-type" | "has-slotted" | "xr-overlay" => Pseudo::Never,
                    // Части полосы прокрутки; без неё это ошибка — на неё рассчитывает jQuery со своими :first и :button
                    "horizontal" | "vertical" | "corner-present" | "increment" | "decrement" | "start" | "end" | "double-button" | "single-button" | "no-button" | "window-inactive" if pe == PseudoEl::Other => Pseudo::Never,
                    _ => return None,
                };
                cur.pseudo.push(p);
                b += 1;
            }
            _ => { let n = lx.name(); if n.is_empty() { return None; } cur.tag = Some(n.to_ascii_lowercase().into()); c += 1; any = true; }
        }
    }
    if !any { return None; }
    parts.push((comb, cur));
    // Сейчас comb у части i связывает её с i-1; разворачиваем справа налево.
    let mut out: Vec<(Comb, Compound)> = Vec::with_capacity(parts.len());
    let n = parts.len();
    let combs: Vec<Comb> = parts.iter().map(|p| p.0).collect();
    for (i, (_, cp)) in parts.into_iter().enumerate().rev() { out.push((if i + 1 < n { combs[i + 1] } else { Comb::Desc }, cp)); }
    Some(Selector { parts: out.into(), spec: (a.min(255) << 16) | (b.min(255) << 8) | c.min(255), pe })
}

fn parse_anb(s: &str) -> Option<(i32, i32)> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    match s.as_str() { "odd" => return Some((2, 1)), "even" => return Some((2, 0)), _ => {} }
    if let Some(i) = s.find('n') {
        let a = match &s[..i] { "" | "+" => 1, "-" => -1, x => x.parse().ok()? };
        let b = if s[i + 1..].is_empty() { 0 } else { s[i + 1..].parse().ok()? };
        Some((a, b))
    } else { Some((0, s.parse().ok()?)) }
}

fn elem_index(d: &Dom, n: Id, last: bool, of_type: bool) -> i32 {
    let Some(p) = d.parent(n) else { return 1 };
    let t = d.tag(n);
    let mut k = 0;
    let f = |c: &Id, k: &mut i32| -> bool { if d.is_element(*c) && (!of_type || d.tag(*c) == t) { *k += 1; } *c == n };
    if last { for c in d.children(p).iter().rev() { if f(c, &mut k) { break; } } } else { for c in d.children(p) { if f(c, &mut k) { break; } } }
    k
}
/// Родитель; из теневого дерева наружу видит только :host
fn over(d: &Dom, n: Id, cp: &Compound) -> Option<Id> { let p = d.parent(n)?; Some(if cp.host() { d.hosts.get(&p).copied().unwrap_or(p) } else { p }) }
fn prev_el(d: &Dom, n: Id) -> Option<Id> {
    let p = d.parent(n)?;
    let ch = d.children(p);
    let i = ch.iter().position(|&c| c == n)?;
    ch[..i].iter().rev().copied().find(|&c| d.is_element(c))
}

impl Compound {
    pub fn matches(&self, d: &Dom, n: Id) -> bool {
        let Data::Element { tag, attrs, id, classes } = &d.node(n).data else { return false };
        if let Some(t) = &self.tag { if t != tag && (d.xml.is_empty() || !t.eq_ignore_ascii_case(tag)) { return false; } }
        if let Some(i) = &self.id { if i != id { return false; } }
        if !self.classes.iter().all(|c| classes.contains(c)) { return false; }
        for a in &self.attrs {
            let Some((_, v)) = attrs.iter().find(|x| x.0 == a.name) else { return false };
            let (v, w): (std::borrow::Cow<str>, std::borrow::Cow<str>) = if a.ci { (v.to_ascii_lowercase().into(), a.val.to_ascii_lowercase().into()) } else { ((&**v).into(), (&*a.val).into()) };
            let ok = match a.op {
                0 => true, b'=' => v == w,
                b'~' => v.split_ascii_whitespace().any(|x| x == w),
                b'|' => v == w || v.strip_prefix(&*w).map(|r| r.starts_with('-')).unwrap_or(false),
                b'^' => !w.is_empty() && v.starts_with(&*w), b'$' => !w.is_empty() && v.ends_with(&*w), b'*' => !w.is_empty() && v.contains(&*w),
                _ => false,
            };
            if !ok { return false; }
        }
        self.pseudo.iter().all(|p| match p {
            Pseudo::Nth(a, b, last, ty) => { let i = elem_index(d, n, *last, *ty); if *a == 0 { i == *b } else { let k = i - b; k % a == 0 && k / a >= 0 } }
            Pseudo::OnlyChild(ty) => elem_index(d, n, false, *ty) == 1 && elem_index(d, n, true, *ty) == 1,
            Pseudo::Root => d.parent(n) == Some(0),
            Pseudo::Empty => d.children(n).iter().all(|&c| matches!(&d.node(c).data, Data::Text(t) if t.is_empty())),
            Pseudo::Link => matches!(&**tag, "a" | "area") && d.attr(n, "href").is_some(),
            Pseudo::Checked => d.attr(n, "checked").is_some() || d.attr(n, "selected").is_some(),
            Pseudo::Disabled => d.attr(n, "disabled").is_some(),
            Pseudo::Enabled => matches!(&**tag, "input" | "button" | "select" | "textarea") && d.attr(n, "disabled").is_none(),
            Pseudo::PlaceholderShown => d.attr(n, "placeholder").is_some() && d.attr(n, "value").unwrap_or("").is_empty(),
            Pseudo::State(k, own) => { let c = &d.chain[*k as usize]; if *own { c.first() == Some(&n) } else { c.contains(&n) } }
            Pseudo::FocusText => d.chain[2].first() == Some(&n) && matches!(&**tag, "input" | "textarea" | "select"),
            Pseudo::Attr(a, on) => d.attr(n, a).is_some() == *on && (*on || matches!(&**tag, "input" | "select" | "textarea")),
            Pseudo::Host(v, far) => d.shadow.contains_key(&n) && (v.is_empty() || v.iter().any(|s| s.matches(d, n)) || *far && { let mut x = d.up(n); let mut hit = false; while let Some(p) = x { if v.iter().any(|s| s.matches(d, p)) { hit = true; break; } x = d.up(p); } hit }),
            Pseudo::Never => false, Pseudo::Defined => { let t = d.tag(n); !t.contains('-') || d.defined.contains(t) } Pseudo::Scope => { let s = SCOPE.with(|s| s.get()); if s == NONE || s == 0 { d.parent(n) == Some(0) } else { s == n } }
            Pseudo::Not(v) => !v.iter().any(|s| s.matches(d, n)),
            Pseudo::Is(v) => v.iter().any(|s| s.matches(d, n)),
            Pseudo::Has(v) => v.iter().any(|(c, s)| match c { Comb::Slot | Comb::Part => false,
                Comb::Desc => d.descendants(n).iter().any(|&x| s.matches(d, x)),
                Comb::Child => d.children(n).iter().any(|&x| s.matches(d, x)),
                Comb::Next | Comb::Sibling => {
                    let Some(p) = d.parent(n) else { return false };
                    let mut it = d.children(p).iter().skip_while(|&&x| x != n).skip(1).filter(|&&x| d.is_element(x));
                    if *c == Comb::Next { it.next().map(|&x| s.matches(d, x)).unwrap_or(false) } else { it.any(|&x| s.matches(d, x)) }
                }
            }),
            Pseudo::Dir(r) => { let mut x = Some(n); *r == loop { match x { Some(i) => { match d.attr(i, "dir") { Some(v) if v.eq_ignore_ascii_case("rtl") => break true, Some(v) if v.eq_ignore_ascii_case("ltr") => break false, _ => {} } x = d.parent(i); } None => break false } } }
            Pseudo::Lang(l) => { let mut x = Some(n); loop { match x { Some(i) => { if let Some(v) = d.attr(i, "lang") { break v.to_ascii_lowercase().starts_with(l.as_str()); } x = d.parent(i); } None => break false } } }
        })
    }
}

impl Compound {
    /// Составные селекторы, зависящие от наведения (0), нажатия (1) или фокуса (2)
    /// Относится к хозяину теневого дерева
    pub fn host(&self) -> bool { self.pseudo.iter().any(|p| matches!(p, Pseudo::Host(..))) }
    /// Имена составного селектора: zone 1 — слева от + и ~, 2 — внутри :has
    fn names(&self, zone: u8, deep: bool, s: &mut Sens) {
        let mut l: Vec<u32> = self.id.iter().map(|x| mark(1, x)).chain(self.classes.iter().map(|x| mark(2, x))).chain(self.attrs.iter().map(|x| mark(3, &x.name))).collect(); let mut own = !l.is_empty();
        if zone == 2 { if let Some(t) = &self.tag { l.push(mark(0, t)); own = true; } }
        for p in &self.pseudo {
            match p {
                Pseudo::Checked => l.extend([mark(3, "checked"), mark(3, "selected")]), Pseudo::Disabled | Pseudo::Enabled => l.push(mark(3, "disabled")), Pseudo::Link => l.push(mark(3, "href")),
                Pseudo::PlaceholderShown => l.extend([mark(3, "placeholder"), mark(3, "value")]), Pseudo::Attr(a, _) => l.push(mark(3, a)), Pseudo::Lang(_) => l.push(mark(3, "lang")), Pseudo::Dir(_) => l.push(mark(3, "dir")), Pseudo::Defined => l.push(mark(4, "defined")),
                Pseudo::State(..) | Pseudo::FocusText => l.push(mark(4, "state")),
                Pseudo::Nth(..) | Pseudo::OnlyChild(_) => { s.loose |= zone == 2; continue; } Pseudo::Empty => { s.loose |= zone == 2; s.empty |= zone == 1; continue; }
                Pseudo::Not(v) | Pseudo::Is(v) | Pseudo::Host(v, _) => {
                    let k = s.rules.len(); for x in v { x.names(zone, deep || matches!(p, Pseudo::Host(_, true)), s); }
                    // .a:not(:has(…)) — :has стоит на том же элементе .a
                    if !matches!(p, Pseudo::Host(..)) { for h in s.rules[k..].iter_mut().filter(|h| h.own) { let c = &mut h.host; c.classes.extend(self.classes.iter().cloned()); c.attrs.extend(self.attrs.iter().cloned()); c.tag = c.tag.take().or(self.tag.clone()); c.id = c.id.take().or(self.id.clone()); } } continue;
                }
                Pseudo::Has(v) => { let mut t = Sens { aim: s.aim, ..Default::default() }; for (_, x) in v { x.names(2, false, &mut t); } let mut host = self.clone(); let plain = |v: &Vec<Selector>| { let mut t = Sens::default(); for x in v { x.names(2, false, &mut t); } !t.loose && t.rules.is_empty() };
                    host.pseudo.retain(|p| match p { Pseudo::Is(v) | Pseudo::Not(v) => plain(v), Pseudo::Has(_) | Pseudo::Nth(..) | Pseudo::OnlyChild(_) | Pseudo::Empty | Pseudo::Scope => false, _ => true }); s.seen.extend(&t.seen); s.has.extend(&t.has); s.rules.extend(t.rules.into_iter().map(|mut h| { h.own = false; h })); s.rules.push(HasRule { own: true, test: Compound { pseudo: vec![p.clone()], ..Default::default() }, far: zone == 1, deep, aim: s.aim, host, side: v.iter().any(|x| matches!(x.0, Comb::Next | Comb::Sibling)), loose: t.loose, names: t.has }); continue; }
                Pseudo::Root | Pseudo::Scope | Pseudo::Never => continue,
            }
            own = true;
        }
        s.loose |= zone == 2 && !own; s.seen.extend(&l); if deep { let a = s.aim; for x in &l { let v = s.deep.entry(*x).or_default(); if v.first() == Some(&0) || v.contains(&a) { continue; } if a == 0 || v.len() > 60 { v.clear(); v.push(0); } else { v.push(a); } } } if zone == 1 { s.far.extend(&l); } if zone == 2 { s.has.extend(&l); }
    }
    /// Чего требует селектор от предков (отпечаток имён)
    fn above(&self, m: &mut Bloom) { if self.host() { return; } for x in self.tag.iter().map(|t| mark(0, t)).chain(self.id.iter().map(|x| mark(1, x))).chain(self.classes.iter().map(|x| mark(2, x))) { put(m, x); } }
    /// Имя, без которого элементу не подойти; 0 — подойдёт любой
    pub fn aim(&self) -> u32 { if self.host() { 0 } else if let Some(x) = &self.id { mark(1, x) } else if let Some(x) = self.classes.first() { mark(2, x) } else if let Some(x) = &self.tag { mark(0, x) } else if let Some(x) = self.needs() { mark(3, x) } else { 0 } }
    pub fn needs(&self) -> Option<&str> { self.attrs.first().map(|a| &*a.name) }
    /// at: 1 — за ним следят соседи, 2 — потомки
    pub fn live(&self, k: u8, at: u8, o: &mut Vec<(Compound, u8)>) {
        let own = self.pseudo.iter().any(|p| matches!(p, Pseudo::State(x, _) if *x == k) || k == 2 && matches!(p, Pseudo::FocusText));
        let bare = || { let mut c = self.clone(); c.pseudo.retain(|p| !matches!(p, Pseudo::Not(_) | Pseudo::Is(_) | Pseudo::Has(_))); c };
        if own { o.push((bare(), at)); }
        for p in &self.pseudo { match p {
            // .a:not(:hover): смотреть надо на .a, а не на любой узел под курсором
            Pseudo::Not(v) | Pseudo::Is(v) => for s in v { let n = o.len(); s.live(k, at, o); if s.parts.len() == 1 && o.len() > n { o.truncate(n); o.push((bare(), at)); } },
            Pseudo::Host(v, _) => for s in v { s.live(k, if matches!(p, Pseudo::Host(_, true)) { at | 2 } else { at }, o); }, Pseudo::Has(v) => for (_, s) in v { s.live(k, 0, o); }, _ => {} } }
    }
}

/// Отпечаток набора имён: «точно нет» или «может быть»
pub type Bloom = [u64; 4];
fn put(m: &mut Bloom, x: u32) { let b = (x ^ x >> 15) & 255; m[b as usize >> 6] |= 1 << (b & 63); }
/// Добавляет имена элемента
pub fn stamp(d: &Dom, n: Id, m: &mut Bloom) { if let Data::Element { tag, id, classes, .. } = &d.node(n).data { put(m, mark(0, tag)); if !id.is_empty() { put(m, mark(1, id)); } for c in classes { put(m, mark(2, c)); } } }
impl Selector {
    pub fn names(&self, zone: u8, deep: bool, s: &mut Sens) { let mut deep = deep; for (i, (k, c)) in self.parts.iter().enumerate() { let side = i > 0 && matches!(k, Comb::Next | Comb::Sibling); s.loose |= side && zone == 2; deep |= i > 0 && !side; let n = s.rules.len(); c.names(zone.max(side as u8), deep, s); if i > 0 { for h in &mut s.rules[n..] { h.own = false; } } } }
    pub fn above(&self) -> Bloom { let mut m = [0; 4]; for (k, c) in self.parts.iter().skip(1) { if matches!(k, Comb::Desc | Comb::Child) { c.above(&mut m); } } m }
    pub fn live(&self, k: u8, at: u8, o: &mut Vec<(Compound, u8)>) { let mut at = at; for (i, (c, x)) in self.parts.iter().enumerate() { let side = i > 0 && matches!(c, Comb::Next | Comb::Sibling); if i > 0 && !side { at |= 2; } x.live(k, at & !1 | side as u8 | at & 1 & (i == 0) as u8, o); } }
    pub fn matches(&self, d: &Dom, n: Id) -> bool { self.parts[0].1.matches(d, n) && self.rest(d, n, 0) }
    fn rest(&self, d: &Dom, n: Id, i: usize) -> bool {
        if i + 1 >= self.parts.len() { return true; }
        // parts[i+1].0 — комбинатор между parts[i+1] и parts[i]
        let (comb, cp) = &self.parts[i + 1];
        match comb {
            Comb::Child => over(d, n, cp).map(|p| cp.matches(d, p) && self.rest(d, p, i + 1)).unwrap_or(false),
            Comb::Next => prev_el(d, n).map(|p| cp.matches(d, p) && self.rest(d, p, i + 1)).unwrap_or(false),
            Comb::Slot => d.slot_of(n).is_some_and(|s| cp.matches(d, s) && self.rest(d, s, i + 1)),
            Comb::Part => d.hosts.get(&d.root_of(n)).is_some_and(|&h| cp.matches(d, h) && self.rest(d, h, i + 1)),
            Comb::Desc => { let mut x = over(d, n, cp); while let Some(p) = x { if cp.matches(d, p) && self.rest(d, p, i + 1) { return true; } x = over(d, p, cp); } false }
            Comb::Sibling => { let mut x = prev_el(d, n); while let Some(p) = x { if cp.matches(d, p) && self.rest(d, p, i + 1) { return true; } x = prev_el(d, p); } false }
        }
    }
}

// ---------- Таблицы стилей ----------

#[derive(Clone, Debug)]
pub struct Decl { pub name: Rc<str>, pub val: Rc<[Tok]>, pub important: bool, pub has_var: bool }
#[derive(Clone, Debug)]
pub struct Rule { pub sels: Vec<Selector>, pub decls: Rc<[Decl]>, pub media: Option<usize>, pub layer: u32 }
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Env { pub vw: f32, pub vh: f32, pub dark: bool, pub js: bool }

#[derive(Default)]
pub struct Sheet {
    pub rules: Vec<Rule>,
    /// Условие и родительское условие
    pub media: Vec<(String, Option<usize>)>,
    pub imports: Vec<String>, pub faces: Vec<crate::webfont::Rule>, /// @keyframes: имя, условие media, кадры
    pub frames: Vec<(Rc<str>, Option<usize>, Rc<crate::anim::Frames>)>,
    pub layers: Vec<String>, /// @scope, внутри которого идёт разбор: корни и нижняя граница
    scope: Option<(String, String)>,
}

fn has_var(t: &[Tok]) -> bool { t.iter().any(|t| match t { Tok::Func(n, a) => &**n == "var" || &**n == "env" || has_var(a), Tok::Block(_, a) => has_var(a), _ => false }) }

pub fn parse_decls(s: &str) -> Vec<Decl> {
    let mut out = vec![];
    for d in split_decls(s) { if let Some(x) = parse_decl(d) { out.push(x); } }
    out
}
fn parse_decl(d: &str) -> Option<Decl> {
    let c = d.find(':')?;
    let raw = d[..c].trim();
    if raw.is_empty() || raw.contains(|c: char| c.is_whitespace() || c == '{') { return None; }
    let name = if raw.starts_with("--") { raw.to_string() } else { raw.to_ascii_lowercase() };
    let mut v = tokenize(&d[c + 1..]);
    let mut important = false;
    let n = v.len();
    if n >= 2 { if let Tok::Ident(i) = &v[n - 1] { if i.eq_ignore_ascii_case("important") {
        let k = if v[n - 2] == Tok::Ws { n - 3 } else { n - 2 };
        if v.get(k) == Some(&Tok::Delim('!')) { v.truncate(k); important = true; if v.last() == Some(&Tok::Ws) { v.pop(); } }
    } } }
    if v.is_empty() && !name.starts_with("--") { return None; }
    Some(Decl { name: name.into(), has_var: has_var(&v), val: v.into(), important })
}
fn split_decls(s: &str) -> Vec<&str> { split_top(s, ';') }

pub fn strip_comments(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    let mut r = s;
    while let Some(i) = r.find("/*") { o.push_str(&r[..i]); match r[i + 2..].find("*/") { Some(e) => r = &r[i + 2 + e + 2..], None => { r = ""; } } }
    o.push_str(r);
    o.replace("<!--", "").replace("-->", "")
}

/// Конец блока: индекс парной '}'.
fn block_end(s: &[u8], mut i: usize) -> usize {
    let mut d = 1;
    while i < s.len() {
        match s[i] {
            b'\\' => i += 1,
            b'"' | b'\'' => { let q = s[i]; i += 1; while i < s.len() && s[i] != q && s[i] != b'\n' { if s[i] == b'\\' { i += 1; } i += 1; } }
            b'{' => d += 1,
            b'}' => { d -= 1; if d == 0 { return i; } }
            _ => {}
        }
        i += 1;
    }
    s.len()
}

/// Содержимое скобок верхнего уровня: «(.a) to (.b)» → [.a, .b]
fn tokenless(s: &str) -> Vec<String> {
    let (mut v, mut n, mut st) = (vec![], 0, 0);
    for (i, c) in s.char_indices() { match c { '(' => { if n == 0 { st = i + 1; } n += 1; } ')' => { n -= 1; if n == 0 { v.push(s[st..i].trim().to_string()); } if n < 0 { break; } } _ => {} } }
    v
}
impl Sheet {
    pub fn parse(src: &str) -> Sheet {
        let mut sh = Sheet::default();
        let s = strip_comments(src);
        sh.block(&s, None, 0, None, 0);
        sh
    }
    fn layer_id(&mut self, n: &str) -> u32 {
        if n.is_empty() { self.layers.push(String::new()); return self.layers.len() as u32; }
        if let Some(i) = self.layers.iter().position(|l| l == n) { return i as u32 + 1; }
        self.layers.push(n.to_string());
        self.layers.len() as u32
    }
    fn block(&mut self, s: &str, media: Option<usize>, layer: u32, parent: Option<&str>, depth: usize) {
        if depth > 24 { return; }
        let b = s.as_bytes();
        let mut i = 0;
        let mut own = String::new();
        while i < b.len() {
            while i < b.len() && (b[i].is_ascii_whitespace() || b[i] == b';' || b[i] == b'}') { i += 1; }
            if i >= b.len() { break; }
            let st = i;
            let mut par = 0i32;
            while i < b.len() {
                match b[i] {
                    b'\\' => { i += 1; }
                    b'"' | b'\'' => { let q = b[i]; i += 1; while i < b.len() && b[i] != q && b[i] != b'\n' { if b[i] == b'\\' { i += 1; } i += 1; } }
                    b'(' | b'[' => par += 1,
                    b')' | b']' => par -= 1,
                    b'{' if par <= 0 => break,
                    b';' if par <= 0 => break,
                    _ => {}
                }
                i += 1;
            }
            let i0 = i.min(b.len());
            let Some(prelude) = s.get(st..i0).map(str::trim) else { break };
            if i0 >= b.len() || b[i0] == b';' {
                i = i0 + 1;
                if let Some(r) = prelude.strip_prefix("@import") {
                    let t = tokenize(r);
                    if let Some(Tok::Url(u) | Tok::Str(u)) = t.first() { if !prelude.contains(" print") { self.imports.push(u.to_string()); } }
                } else if let Some(r) = prelude.strip_prefix("@layer") { for n in r.split(',') { self.layer_id(n.trim()); } }
                else if parent.is_some() && !prelude.starts_with('@') { own.push_str(prelude); own.push(';'); }
                continue;
            }
            let e = block_end(b, i0 + 1);
            let body = &s[i0 + 1..e.max(i0 + 1)];
            i = e + 1;
            if let Some(at) = prelude.strip_prefix('@') {
                let (name, rest) = at.split_at(at.find(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).unwrap_or(at.len()));
                match name {
                    "media" => {
                        self.media.push((rest.trim().to_ascii_lowercase(), media));
                        let m = self.media.len() - 1;
                        self.block(body, Some(m), layer, parent, depth + 1);
                    }
                    "supports" => { if supports(rest.trim()) { self.block(body, media, layer, parent, depth + 1); } }
                    "layer" => { let l = self.layer_id(rest.trim()); self.block(body, media, l, parent, depth + 1); }
                    "container" => {
                        self.media.push((rest.trim().split_once('(').map(|x| format!("({}", x.1)).unwrap_or_default().to_ascii_lowercase(), media));
                        let m = self.media.len() - 1;
                        self.block(body, Some(m), layer, parent, depth + 1);
                    }
                    "font-face" => { if self.faces.len() < 4000 { self.faces.extend(crate::webfont::rule(body)); } }
                    "keyframes" | "-webkit-keyframes" => { if self.frames.len() < 4000 { let n = rest.trim().trim_matches(['"', '\'']); let l = frames(body); if !(name.starts_with('-') && self.frames.iter().any(|f| &*f.0 == n)) { self.frames.push((n.into(), media, Rc::new(l))); } } }
                    "scope" => {
                        let l: Vec<String> = tokenless(rest); let Some(a) = l.first().filter(|a| !a.is_empty()) else { continue };
                        let old = self.scope.replace((a.clone(), l.get(1).cloned().unwrap_or_default())); self.block(body, media, layer, None, depth + 1); self.scope = old;
                    }
                    "starting-style" => {}
                    _ => {}
                }
                continue;
            }
            let sel = match parent {
                None => match &self.scope { None => prelude.to_string(), Some((a, z)) => split_top(prelude, ',').iter().map(|x| {
                    // Правило действует только внутри корня: на сам корень и его потомков, но не ниже границы
                    let x = x.trim().replace(":scope", &format!(":where({a})")).replace('&', &format!(":where({a})")); let x = if x.starts_with(['>', '+', '~']) { format!(":where({a}) {x}") } else { x };
                    let at = x.find("::").unwrap_or(x.len()); let low = if z.is_empty() { String::new() } else { format!(":not(:where({z}, :is({z}) *))") }; format!("{}:where({a}, :is({a}) *){low}{}", &x[..at], &x[at..]) }).collect::<Vec<_>>().join(",") },
                Some(p) => split_top(prelude, ',').iter().map(|x| { let x = x.trim(); if x.contains('&') { x.replace('&', &format!(":is({p})")) } else { format!(":is({p}) {x}") } }).collect::<Vec<_>>().join(","),
            };
            if body.contains('{') { self.block(body, media, layer, Some(&sel), depth + 1); }
            else { self.push(&sel, body, media, layer); }
        }
        if let (Some(p), false) = (parent, own.is_empty()) { self.push(p, &own, media, layer); }
    }
    fn push(&mut self, sel: &str, body: &str, media: Option<usize>, layer: u32) {
        let Some(sels) = parse_selector_list(sel) else { return };
        let decls = parse_decls(body);
        if !decls.is_empty() { self.rules.push(Rule { sels, decls: decls.into(), media, layer }); }
    }
    pub fn media_flags(&self, env: &Env) -> Vec<bool> { flags(&self.media, env) }
}
pub fn flags(media: &[(String, Option<usize>)], env: &Env) -> Vec<bool> {
        let mut v: Vec<bool> = Vec::with_capacity(media.len());
        for (q, p) in media { let ok = p.map(|p| v[p]).unwrap_or(true) && media_matches(q, env); v.push(ok); }
        v
}

/// Кадры @keyframes по порядку: доля и правила
fn frames(s: &str) -> crate::anim::Frames {
    let (b, mut i, mut o) = (s.as_bytes(), 0, vec![]); while let Some(k) = s[i..].find('{') { let e = block_end(b, i + k + 1); let l: Rc<[Decl]> = parse_decls(&s[i + k + 1..e.max(i + k + 1)]).into(); for p in s[i..i + k].split(',') { let p = p.trim(); let p = match p.to_ascii_lowercase().as_str() { "from" => 0.0, "to" => 1.0, p => match p.strip_suffix('%').and_then(|p| p.trim().parse::<f32>().ok()) { Some(p) if (0.0..=100.0).contains(&p) => p / 100.0, _ => continue } }; o.push((p, l.clone())); } i = (e + 1).min(s.len()); if !s.is_char_boundary(i) || o.len() > 1000 { break; } }
    o.sort_by(|a, b| a.0.total_cmp(&b.0)); o
}
/// «Показывать анимацию» выключено в настройках Windows
fn still() -> bool { static S: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *S.get_or_init(|| { let mut on = windows::Win32::Foundation::BOOL(1); unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(windows::Win32::UI::WindowsAndMessaging::SPI_GETCLIENTAREAANIMATION, 0, Some(&mut on as *mut _ as *mut _), Default::default()); } !on.as_bool() }) }
pub fn supports(q: &str) -> bool {
    let l = q.to_ascii_lowercase();
    if let Some(r) = l.strip_prefix("not ") { return !supports(r.trim()); }
    if l.contains(" and ") { return l.split(" and ").all(supports); }
    if l.contains(" or ") { return l.split(" or ").any(supports); }
    let x = l.trim_matches(|c: char| c == '(' || c == ')' || c.is_whitespace());
    let Some((p, v)) = x.split_once(':') else { return false };
    let (p, v) = (p.trim(), v.trim());
    if v.contains("subgrid") || v.contains("lab(") || v.contains("lch") || v.contains("color(") { return false; }
    matches!(p, "display" | "position" | "gap" | "width" | "height" | "min-width" | "max-width" | "color" | "background" | "background-color" | "margin" | "padding" | "object-fit" | "aspect-ratio" | "flex" | "grid" | "grid-template-columns" | "overflow" | "opacity" | "inset" | "box-shadow" | "backdrop-filter" | "-webkit-backdrop-filter") && !(p == "position" && v.contains("sticky"))
        || p.starts_with("--")
}

pub fn media_matches(q: &str, env: &Env) -> bool { q.trim().is_empty() || split_top(q, ',').iter().any(|x| media_one(x.trim(), env)) }
fn media_one(q: &str, env: &Env) -> bool {
    let (neg, q) = match q.strip_prefix("not ") { Some(r) => (true, r.trim()), None => (false, q.strip_prefix("only ").unwrap_or(q).trim()) };
    let mut parts: Vec<&str> = vec![];
    let mut r = q;
    // Разрез по " and " на верхнем уровне скобок
    loop {
        let mut d = 0;
        let mut cut = None;
        for (i, c) in r.char_indices() { match c { '(' => d += 1, ')' => d -= 1, 'a' if d == 0 && r[i..].starts_with("and") && i > 0 && matches!(r.as_bytes()[i - 1], b' ' | b')') => { cut = Some(i); break; } _ => {} } }
        match cut { Some(i) => { parts.push(r[..i].trim()); r = &r[i + 3..]; } None => { parts.push(r.trim()); break; } }
    }
    let ok = parts.iter().all(|p| {
        if !p.starts_with('(') { return if let Some(r) = p.strip_prefix("not ") { !media_one(r, env) } else { matches!(*p, "all" | "screen") }; }
        if p.contains(" or ") { return p.trim_start_matches('(').trim_end_matches(')').split(" or ").any(|x| media_one(&format!("({})", x.trim().trim_matches(|c| c == '(' || c == ')')), env)); }
        let x = p[1..].strip_suffix(')').unwrap_or(&p[1..]).trim();
        if x.starts_with('(') || x.starts_with("not ") { return media_one(x, env); }
        feature(x, env)
    });
    ok != neg
}
fn mlen(v: &str) -> Option<f32> {
    match tokenize(v).first()? { Tok::Num(n) => Some(*n), Tok::Dim(n, Unit::Px) => Some(*n), Tok::Dim(n, Unit::Em | Unit::Rem) => Some(n * 16.0), Tok::Dim(n, _) => Some(*n), Tok::Func(..) => None, _ => None }
}
fn feature(x: &str, env: &Env) -> bool {
    if x.contains('<') || x.contains('>') {
        // (400px <= width < 900px), (width >= 600px)
        let mut toks: Vec<String> = vec![String::new()];
        let mut ops: Vec<String> = vec![];
        let mut it = x.chars().peekable();
        while let Some(c) = it.next() { if c == '<' || c == '>' { let mut o = c.to_string(); if it.peek() == Some(&'=') { it.next(); o.push('='); } ops.push(o); toks.push(String::new()); } else { toks.last_mut().unwrap().push(c); } }
        let val = |s: &str| match s.trim() { "width" | "inline-size" => Some(env.vw), "height" => Some(env.vh), t => mlen(t) };
        return ops.iter().enumerate().all(|(i, o)| match (val(&toks[i]), val(&toks[i + 1])) { (Some(a), Some(b)) => match o.as_str() { "<" => a < b, "<=" => a <= b, ">" => a > b, _ => a >= b }, _ => false });
    }
    let (n, v) = match x.split_once(':') { Some((a, b)) => (a.trim(), b.trim()), None => (x, "") };
    match n {
        "min-width" | "min-device-width" | "min-inline-size" => mlen(v).map(|l| env.vw >= l).unwrap_or(false),
        "max-width" | "max-device-width" | "max-inline-size" => mlen(v).map(|l| env.vw <= l).unwrap_or(false),
        "min-height" => mlen(v).map(|l| env.vh >= l).unwrap_or(false), "max-height" => mlen(v).map(|l| env.vh <= l).unwrap_or(false),
        "width" => v.is_empty() || mlen(v) == Some(env.vw),
        "orientation" => (v == "landscape") == (env.vw >= env.vh),
        "prefers-color-scheme" => v == if env.dark { "dark" } else { "light" },
        "prefers-reduced-motion" => (v != "no-preference") == still(), "prefers-contrast" => v == "no-preference", "prefers-reduced-transparency" => v == "no-preference",
        "hover" | "any-hover" => v != "none", "pointer" | "any-pointer" => v != "coarse" && v != "none",
        "color" | "grid" => n == "color", "scripting" => v == if env.js { "enabled" } else { "none" }, "update" => v == "fast", "forced-colors" => v == "none", "display-mode" => v == "browser",
        "min-resolution" | "-webkit-min-device-pixel-ratio" | "min--moz-device-pixel-ratio" => mlen(v).map(|l| l <= 1.0).unwrap_or(false),
        "max-resolution" | "-webkit-max-device-pixel-ratio" => mlen(v).map(|l| l >= 1.0).unwrap_or(false),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const E: Env = Env { vw: 1000.0, vh: 700.0, dark: true, js: false };
    #[test] fn media() {
        assert!(media_matches("screen and (min-width: 900px)", &E));
        assert!(!media_matches("print", &E));
        assert!(media_matches("print, (max-width:62.5em)", &E));
        assert!(media_matches("(400px <= width <= 1000px)", &E));
        assert!(!media_matches("not all and (min-width:10px)", &E));
        assert!(media_matches("(prefers-color-scheme: dark)", &E));
    }
    #[test] fn selectors() {
        let d = crate::html::parse("<div id=a class='x y'><p>1</p><p class=q>2</p><span><b>3</b></span></div>");
        let q = |s: &str| { let v = parse_selector_list(s).unwrap(); d.descendants(0).into_iter().filter(|&n| v.iter().any(|s| s.matches(&d, n))).count() };
        assert_eq!(q("#a.x.y > p"), 2);
        assert_eq!(q("p + p"), 1);
        assert_eq!(q("p ~ span b"), 1);
        assert_eq!(q("p:not(.q)"), 1);
        assert_eq!(q("div :nth-child(2n+1)"), 3);
        assert_eq!(q("div:has(> .q)"), 1);
        assert_eq!(q("[class~=y], b"), 2);
        assert_eq!(q(":is(p, b):last-child"), 1);
        assert_eq!(q("a:hover"), 0);
    }
    #[test] fn scopes() {
        let d = crate::html::parse("<div class=card><p class=t id=a>1</p><div class=in><p class=t id=b>2</p></div></div><p class=t id=c>3</p>"); let id = |s: &str| (0..d.nodes.len()).map(|n| n as u32).find(|&n| d.attr(n, "id") == Some(s)).unwrap();
        let hit = |css: &str, s: &str| Sheet::parse(css).rules.iter().any(|r| r.sels.iter().any(|x| x.matches(&d, id(s))));
        let q = "@scope (.card) to (.in) { .t { color: red } }"; assert!(hit(q, "a") && !hit(q, "b") && !hit(q, "c")); let q = "@scope (.card) { @media all { :scope > .t { color: red } } }"; assert!(hit(q, "a") && !hit(q, "b") && !hit(q, "c"));
    }
    #[test] fn specificity() { assert_eq!(parse_selector("#a .b[c] d::before").unwrap().spec, 0x010202); }
    #[test] fn nesting_and_layers() {
        let s = Sheet::parse("@layer a,b; @media (min-width:1px){.x{color:red;&:hover{color:blue} .y{top:0}}} @layer b{p{left:0}} /* } */ q{content:'}'}");
        assert_eq!(s.rules.len(), 5);
        assert_eq!(s.rules.iter().map(|r| r.layer).max(), Some(2));
    }
    #[test] fn garbage_never_panics() {
        let mut x = 7u32;
        for _ in 0..4000 {
            let s: String = (0..50).map(|_| { x = x.wrapping_mul(1664525).wrapping_add(1013904223); ["{", "}", "(", ")", "[", "]", ":", ";", "@media", "a", ".", "#", "\\", "\"", "'", ",", "ж", " ", "&", "@layer", "url(", "1e", "-", "%", "!important", ":not("][(x >> 16) as usize % 26] }).collect();
            Sheet::parse(&s);
        }
    }
}
