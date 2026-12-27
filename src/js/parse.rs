//! Лексер и парсер ECMAScript. Области видимости разрешаются по ходу разбора.
use super::str::*;
use std::collections::HashSet;
use std::rc::{Rc, Weak};
use std::cell::{Cell, RefCell};

#[derive(Clone, Debug, PartialEq)]
pub enum T { Eof, Id(Atom, bool), Kw(K), P(&'static str), Num(f64), Big(Rc<super::big::B>), Str(JStr), Tpl(Option<JStr>, JStr, bool), Priv(Atom) }
macro_rules! kws { ($($i:ident $s:literal),*) => { #[allow(non_camel_case_types)] #[derive(Clone, Copy, Debug, PartialEq)] pub enum K { $($i),* } fn kw(s: &str) -> Option<K> { Some(match s { $($s => K::$i,)* _ => return None }) } fn kw_s(k: K) -> &'static str { match k { $(K::$i => $s),* } } } }
kws!(Break "break", Case "case", Catch "catch", Class "class", Const "const", Continue "continue", Debugger "debugger", Default "default", Delete "delete", Do "do", Else "else", Export "export", Extends "extends", Finally "finally", For "for", Function "function", If "if", Import "import", In "in", Instanceof "instanceof", New "new", Return "return", Super "super", Switch "switch", This "this", Throw "throw", Try "try", Typeof "typeof", Var "var", Void "void", While "while", With "with", Null "null", True "true", False "false", Enum "enum");

#[derive(Debug)]
pub struct Decl { pub name: Atom, pub kind: DK, pub cap: bool }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DK { Var, Let, Const, Param, Fn, Special }
/// Готовая область видимости: порядок объявлений задаёт номера ячеек
#[derive(Debug, Default)]
pub struct Scope { pub d: Vec<Decl> }

#[derive(Debug)]
pub enum E {
    Num(f64), Big(Rc<super::big::B>), Str(JStr), Bool(bool), Null, Id(Atom), Tpl(Vec<JStr>, Vec<E>), Tag(Box<E>, Vec<(Option<JStr>, JStr)>, Vec<E>), Re(JStr, JStr),
    Arr(Vec<Option<E>>), Obj(Vec<Prop>), Fn(Rc<Func>), Class(Box<Class>), Un(&'static str, Box<E>), Upd(bool, f64, Box<E>), Bin(&'static str, Box<E>, Box<E>), Logic(&'static str, Box<E>, Box<E>),
    Set(Box<Pat>, Box<E>), OpSet(&'static str, Box<E>, Box<E>), Cond(Box<E>, Box<E>, Box<E>), Call(Box<E>, Vec<E>, bool), New(Box<E>, Vec<E>), Dot(Box<E>, Atom, bool), Idx(Box<E>, Box<E>, bool),
    PDot(Box<E>, Atom, bool), PIn(Atom, Box<E>), SDot(Atom), SIdx(Box<E>), SCall(Vec<E>), Chain(Box<E>), Seq(Vec<E>), Yield(Option<Box<E>>, bool), Await(Box<E>), Spread(Box<E>), Import(Box<E>), Meta, Paren(Box<E>), Cover(Atom, Box<E>),
}
#[derive(Debug)]
pub enum Pk { N(Atom), C(E), Num(f64), Priv(Atom) }
#[derive(Debug)]
pub enum Prop { Kv(Pk, E), Get(Pk, Rc<Func>), Set(Pk, Rc<Func>), Spread(E) }
#[derive(Debug)]
pub enum Pat { Id(Atom), Mem(E), Arr(Vec<Option<Pat>>, Option<Box<Pat>>), Obj(Vec<(Pk, Pat)>, Option<Box<Pat>>), Def(Box<Pat>, E) }
/// Разобранное содержимое функции
#[derive(Debug, Default)]
pub struct Body { pub params: Vec<Pat>, pub rest: Option<Pat>, pub body: Vec<St>, pub scope: Scope }
/// Заголовок функции живёт всегда, дерево — только до компиляции: понадобится снова, разбирается из текста.
/// redo: как разобрать заново — 0 никак, 1 function, 2 function внутри выражения, 3 метод, 4 стрелка
#[derive(Debug, Default)]
pub struct Func { pub name: Option<Atom>, pub(super) ast: RefCell<Option<Rc<Body>>>, pub np: u32, pub redo: u8, pub arrow: bool, pub asy: bool, pub gen: bool, pub strict: bool, pub method: bool, pub ctor: u8, pub src: (u32, u32), pub len: u32, pub line: u32 }
#[derive(Debug)]
pub enum Mem { Method(Pk, Rc<Func>, bool), Get(Pk, Rc<Func>, bool), Set(Pk, Rc<Func>, bool), Field(Pk, Option<Rc<Func>>, bool), Static(Rc<Func>) }
#[derive(Debug)]
pub struct Class { pub name: Option<Atom>, pub sup: Option<E>, pub ctor: Option<Rc<Func>>, pub mem: Vec<Mem>, pub scope: Scope, pub src: (u32, u32) }
#[derive(Debug)]
pub enum St {
    Expr(E), Var(DK, Vec<(Pat, Option<E>)>), Fn(Rc<Func>), Class(Class), If(E, Box<St>, Option<Box<St>>), For(Scope, Option<Box<St>>, Option<E>, Option<E>, Box<St>), ForIn(Scope, Option<DK>, Pat, E, Box<St>), ForOf(Scope, Option<DK>, Pat, E, Box<St>, bool),
    While(E, Box<St>), Do(Box<St>, E), Ret(Option<E>), Break(Option<Atom>), Cont(Option<Atom>), Throw(E), Try(Box<St>, Option<(Scope, Option<Pat>, Vec<St>)>, Option<Box<St>>), Switch(E, Scope, Vec<(Option<E>, Vec<St>)>), Block(Scope, Vec<St>), Label(Atom, Box<St>), With(E, Scope, Box<St>), Empty,
    Import(Atom, Vec<(Option<Atom>, Atom)>), ExportFrom(Atom, Vec<(Option<Atom>, Atom)>), ExportAll(Atom), Export(Vec<(Atom, Atom)>), Line(u32),
}
pub struct Program { pub f: Func, pub lex: Vec<Atom>, pub src: Rc<str> }

struct Sc { d: Vec<Decl>, refs: Vec<(Atom, bool)>, func: bool, arrow: bool }
pub struct P<'a> { s: &'a str, b: &'a [u8], i: usize, t: T, start: usize, end: usize, nl: bool, sc: Vec<Sc>, strict: bool, asy: bool, gen: bool, depth: u32, not_arrow: HashSet<usize>, module: bool, line_at: (usize, u32) }
type R<X> = Result<X, String>;
struct Save { i: usize, t: T, start: usize, end: usize, nl: bool, refs: usize, scs: usize, decls: usize }

fn id_start(c: char) -> bool { c.is_ascii_alphabetic() || c == '$' || c == '_' || (!c.is_ascii() && c.is_alphabetic()) }
fn id_part(c: char) -> bool { id_start(c) || c.is_ascii_digit() || c == '\u{200c}' || c == '\u{200d}' || (!c.is_ascii() && c.is_alphanumeric()) }
const PUNCT: [&str; 57] = [">>>=", "...", "===", "!==", "**=", "<<=", ">>=", ">>>", "&&=", "||=", "??=", "=>", "==", "!=", "<=", ">=", "&&", "||", "??", "?.", "++", "--", "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "<<", ">>", "**", "{", "}", "(", ")", "[", "]", ";", ",", "<", ">", "+", "-", "*", "/", "%", "&", "|", "^", "!", "~", "?", ":", "=", "."];

impl<'a> P<'a> {
    pub fn new(s: &'a str) -> P<'a> { P { s, b: s.as_bytes(), i: 0, t: T::Eof, start: 0, end: 0, nl: false, sc: vec![], strict: false, asy: false, gen: false, depth: 0, not_arrow: HashSet::new(), module: false, line_at: (0, 1) } }
    fn ch(&self) -> Option<char> { self.s.get(self.i..)?.chars().next() }
    fn line(&mut self, at: usize) -> u32 { if at < self.line_at.0 { self.line_at = (0, 1); } let n = self.b[self.line_at.0..at].iter().filter(|&&c| c == b'\n').count() as u32; self.line_at = (at, self.line_at.1 + n); self.line_at.1 }
    fn err<X>(&mut self, m: &str) -> R<X> { let at = self.start.min(self.b.len()); let l = self.line(at); Err(format!("{m} (строка {l})")) }
    fn unexpected<X>(&mut self) -> R<X> { let t = self.s.get(self.start..self.end).unwrap_or("").chars().take(30).collect::<String>(); if self.t == T::Eof { self.err("Unexpected end of input") } else { self.err(&format!("Unexpected token '{t}'")) } }

    // ---------- Лексер ----------
    fn next(&mut self) -> R<()> { self.end = self.i; self.nl = false; self.skip()?; self.start = self.i; self.t = self.lex()?; self.end = self.i; Ok(()) }
    fn skip(&mut self) -> R<()> {
        loop {
            match self.b.get(self.i) {
                Some(b' ' | b'\t' | 0x0b | 0x0c) => self.i += 1,
                Some(b'\n' | b'\r') => { self.nl = true; self.i += 1; }
                Some(b'/') if self.b.get(self.i + 1) == Some(&b'/') => while let Some(c) = self.ch() { if matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}') { break; } self.i += c.len_utf8(); },
                Some(b'/') if self.b.get(self.i + 1) == Some(&b'*') => { let e = self.s[self.i + 2..].find("*/").ok_or("Unterminated comment")? + self.i + 2; if self.b[self.i..e].contains(&b'\n') { self.nl = true; } self.i = e + 2; }
                Some(b'<') if !self.module && self.s[self.i..].starts_with("<!--") => while self.i < self.b.len() && self.b[self.i] != b'\n' { self.i += 1; },
                Some(b'-') if !self.module && (self.nl || self.i == 0) && self.s[self.i..].starts_with("-->") => while self.i < self.b.len() && self.b[self.i] != b'\n' { self.i += 1; },
                Some(b'#') if self.i == 0 && self.s.starts_with("#!") => while self.i < self.b.len() && self.b[self.i] != b'\n' { self.i += 1; },
                Some(c) if *c >= 0x80 => { let c = self.ch().unwrap_or('x'); if c == '\u{2028}' || c == '\u{2029}' { self.nl = true; } else if !(c.is_whitespace() || c == '\u{feff}') { return Ok(()); } self.i += c.len_utf8(); }
                _ => return Ok(()),
            }
        }
    }
    fn ident(&mut self) -> R<(Atom, bool)> {
        let s0 = self.i; while self.b.get(self.i).is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_' || c == b'$') { self.i += 1; }
        if !matches!(self.b.get(self.i), Some(b'\\' | 0x80..)) { return Ok((atom(&self.s[s0..self.i]), false)); }
        let mut o = self.s[s0..self.i].to_string(); let mut esc = false;
        while let Some(c) = self.ch() { if c == '\\' { self.i += 1; if self.b.get(self.i) != Some(&b'u') { return Err("Invalid Unicode escape".into()); } self.i += 1; let u = self.uesc()?; o.push(char::from_u32(u).ok_or("Invalid Unicode escape")?); esc = true; } else if id_part(c) { o.push(c); self.i += c.len_utf8(); } else { break; } }
        if o.is_empty() { return Err(format!("Invalid character '{}'", self.ch().unwrap_or(' '))); }
        Ok((atom(&o), esc))
    }
    /// После \u: XXXX или {X...}
    fn uesc(&mut self) -> R<u32> {
        let bad = || "Invalid Unicode escape sequence".to_string();
        if self.b.get(self.i) == Some(&b'{') { let e = self.s[self.i..].find('}').ok_or_else(bad)? + self.i; let v = u32::from_str_radix(&self.s[self.i + 1..e], 16).map_err(|_| bad())?; self.i = e + 1; if v > 0x10ffff { return Err(bad()); } return Ok(v); }
        let v = self.s.get(self.i..self.i + 4).filter(|s| s.bytes().all(|c| c.is_ascii_hexdigit())).and_then(|s| u32::from_str_radix(s, 16).ok()).ok_or_else(bad)?; self.i += 4; Ok(v)
    }
    fn lex(&mut self) -> R<T> {
        let Some(c) = self.ch() else { return Ok(T::Eof) };
        if id_start(c) || c == '\\' { let (a, e) = self.ident()?; if !e { if let Some(k) = kw(&self.s[self.start..self.i]) { return Ok(T::Kw(k)); } } return Ok(T::Id(a, e)); }
        if c.is_ascii_digit() || (c == '.' && self.b.get(self.i + 1).is_some_and(|c| c.is_ascii_digit())) { return self.number(); }
        match c {
            '"' | '\'' => { self.i += 1; return Ok(T::Str(self.string(c as u8)?)); }
            '`' => { self.i += 1; return self.tpl(); }
            '#' => { self.i += 1; let (a, _) = self.ident()?; return Ok(T::Priv(atom(&format!("#{}", a.s())))); }
            _ => {}
        }
        let r = &self.b[self.i..];
        for p in PUNCT { if r.starts_with(p.as_bytes()) { if p == "?." && r.get(2).is_some_and(|c| c.is_ascii_digit()) { continue; } self.i += p.len(); return Ok(T::P(p)); } }
        Err(format!("Invalid or unexpected token '{c}'"))
    }
    fn number(&mut self) -> R<T> {
        let s = self.i; let b = self.b;
        let radix = if b[s] == b'0' { match b.get(s + 1) { Some(b'x' | b'X') => 16, Some(b'o' | b'O') => 8, Some(b'b' | b'B') => 2, _ => 0 } } else { 0 };
        let r = if radix > 0 {
            self.i += 2; let d = self.i; while b.get(self.i).is_some_and(|c| c.is_ascii_alphanumeric() && (*c != b'n') || *c == b'_') { self.i += 1; }
            let t = self.s[d..self.i].replace('_', ""); if t.is_empty() { return Err("Invalid number".into()); }
            if b.get(self.i) == Some(&b'n') { self.i += 1; return super::big::B::parse(&format!("{}{t}", match radix { 16 => "0x", 8 => "0o", 2 => "0b", _ => "" })).map(|b| T::Big(Rc::new(b))).ok_or("BigInt too large".into()); }
            let mut v = 0f64; for c in t.chars() { v = v * radix as f64 + c.to_digit(radix).ok_or("Invalid number")? as f64; } v
        } else {
            let dig = |p: &mut Self| while b.get(p.i).is_some_and(|c| c.is_ascii_digit() || *c == b'_') { p.i += 1; };
            dig(self);
            if b.get(self.i) == Some(&b'n') { let v = super::big::B::parse(&self.s[s..self.i].replace('_', "")).map(Rc::new).ok_or("BigInt too large".to_string())?; self.i += 1; return Ok(T::Big(v)); }
            let t = &self.s[s..self.i];
            if t.len() > 1 && t.starts_with('0') && t.bytes().all(|c| (b'0'..b'8').contains(&c)) { i64::from_str_radix(t, 8).unwrap_or(0) as f64 }
            else {
                if b.get(self.i) == Some(&b'.') { self.i += 1; dig(self); }
                if matches!(b.get(self.i), Some(b'e' | b'E')) { let k = self.i; self.i += 1; if matches!(b.get(self.i), Some(b'+' | b'-')) { self.i += 1; } if b.get(self.i).is_some_and(|c| c.is_ascii_digit()) { dig(self); } else { self.i = k; } }
                self.s[s..self.i].replace('_', "").parse().map_err(|_| "Invalid number")?
            }
        };
        if self.ch().is_some_and(id_start) { return Err("Invalid or unexpected token".into()); }
        Ok(T::Num(r))
    }
    /// Экранированный символ после обратной черты. None — недопустимо в шаблоне
    fn escape(&mut self, o: &mut Vec<u16>, tpl: bool) -> R<bool> {
        let Some(c) = self.ch() else { return Err("Unterminated string".into()) }; self.i += c.len_utf8();
        match c {
            'n' => o.push(10), 't' => o.push(9), 'r' => o.push(13), 'b' => o.push(8), 'f' => o.push(12), 'v' => o.push(11), '\u{2028}' | '\u{2029}' | '\n' => {}
            '\r' => if self.b.get(self.i) == Some(&b'\n') { self.i += 1; },
            'x' => match self.s.get(self.i..self.i + 2).filter(|s| s.bytes().all(|c| c.is_ascii_hexdigit())).and_then(|s| u16::from_str_radix(s, 16).ok()) { Some(v) => { o.push(v); self.i += 2; } None if tpl => return Ok(false), None => return Err("Invalid hexadecimal escape sequence".into()) },
            'u' => match self.uesc() { Ok(v) => { if v < 0x10000 { o.push(v as u16) } else { let v = v - 0x10000; o.push(0xd800 + (v >> 10) as u16); o.push(0xdc00 + (v & 0x3ff) as u16); } } Err(_) if tpl => return Ok(false), Err(e) => return Err(e) },
            '0'..='7' => { let mut v = c as u16 - 48; let mut n = 1; while n < 3 && v < 32 { match self.b.get(self.i) { Some(&d @ b'0'..=b'7') => { v = v * 8 + (d - b'0') as u16; self.i += 1; n += 1; } _ => break } } if tpl && (n > 1 || v > 0) { return Ok(false); } o.push(v); }
            c => o.extend(c.encode_utf16(&mut [0; 2]).iter()),
        }
        Ok(true)
    }
    fn string(&mut self, q: u8) -> R<JStr> {
        let s = self.i; while self.b.get(self.i).is_some_and(|&c| c != q && c != b'\\' && c >= 32 && c < 128) { self.i += 1; }
        if self.b.get(self.i) == Some(&q) { self.i += 1; return Ok(JStr::latin(self.b[s..self.i - 1].to_vec())); }
        let mut o: Vec<u16> = self.b[s..self.i].iter().map(|&c| c as u16).collect();
        loop { let Some(c) = self.ch() else { return Err("Invalid or unexpected token: unterminated string".into()) }; self.i += c.len_utf8(); match c { '\\' => { self.escape(&mut o, false)?; } '\n' | '\r' => return Err("Invalid or unexpected token: unterminated string".into()), c if c as u32 == q as u32 => return Ok(JStr::from16(&o)), c => o.extend(c.encode_utf16(&mut [0; 2]).iter()) } }
    }
    fn tpl(&mut self) -> R<T> {
        let s = self.i; let mut o = vec![]; let mut ok = true;
        loop {
            let Some(c) = self.ch() else { return Err("Unterminated template literal".into()) }; self.i += c.len_utf8();
            let end = match c { '`' => 1, '$' if self.b.get(self.i) == Some(&b'{') => { self.i += 1; 2 } '\\' => { ok &= self.escape(&mut o, true)?; 0 } '\r' => { if self.b.get(self.i) == Some(&b'\n') { self.i += 1; } o.push(10); 0 } c => { o.extend(c.encode_utf16(&mut [0; 2]).iter()); 0 } };
            if end > 0 { return Ok(T::Tpl(ok.then(|| JStr::from16(&o)), JStr::new(&self.s[s..self.i - end].replace("\r\n", "\n")), end == 1)); }
        }
    }
    fn regex(&mut self) -> R<E> {
        let s = self.start + 1; self.i = s; let mut cls = false;
        loop { match self.ch() { None | Some('\n') => return self.err("Invalid regular expression: missing /"), Some('\\') => { self.i += 1; if let Some(c) = self.ch() { self.i += c.len_utf8(); } } Some('[') => { cls = true; self.i += 1; } Some(']') => { cls = false; self.i += 1; } Some('/') if !cls => break, Some(c) => self.i += c.len_utf8() } }
        let body = JStr::new(&self.s[s..self.i]); self.i += 1; let f = self.i; while self.ch().is_some_and(id_part) { self.i += 1; } let fl = JStr::new(&self.s[f..self.i]); self.next()?; Ok(E::Re(body, fl))
    }

    // ---------- Помощники ----------
    fn save(&self) -> Save { Save { i: self.i, t: self.t.clone(), start: self.start, end: self.end, nl: self.nl, refs: self.sc.last().map(|s| s.refs.len()).unwrap_or(0), scs: self.sc.len(), decls: self.sc.last().map(|s| s.d.len()).unwrap_or(0) } }
    fn load(&mut self, s: Save) { self.i = s.i; self.t = s.t; self.start = s.start; self.end = s.end; self.nl = s.nl; self.sc.truncate(s.scs); if let Some(l) = self.sc.last_mut() { l.refs.truncate(s.refs); l.d.truncate(s.decls); } }
    fn is(&self, p: &str) -> bool { matches!(&self.t, T::P(q) if *q == p) }
    fn eat(&mut self, p: &str) -> R<bool> { if self.is(p) { self.next()?; Ok(true) } else { Ok(false) } }
    fn want(&mut self, p: &str) -> R<()> { if self.eat(p)? { Ok(()) } else { self.unexpected() } }
    fn isk(&self, k: K) -> bool { self.t == T::Kw(k) }
    fn eatk(&mut self, k: K) -> R<bool> { if self.isk(k) { self.next()?; Ok(true) } else { Ok(false) } }
    fn wantk(&mut self, k: K) -> R<()> { if self.eatk(k)? { Ok(()) } else { self.unexpected() } }
    fn isid(&self, s: &str) -> bool { matches!(self.t, T::Id(a, false) if a == atom(s)) }
    fn semi(&mut self) -> R<()> { if self.eat(";")? || self.is("}") || self.nl || self.t == T::Eof { Ok(()) } else { self.unexpected() } }
    fn peek(&mut self) -> R<(T, bool)> { let s = self.save(); self.next()?; let r = (self.t.clone(), self.nl); self.load(s); Ok(r) }
    fn push(&mut self, func: bool, arrow: bool) { self.sc.push(Sc { d: vec![], refs: vec![], func, arrow }); }
    fn pop(&mut self) -> Scope {
        let mut s = self.sc.pop().unwrap();
        let mut idx: std::collections::HashMap<Atom, usize> = s.d.iter().enumerate().map(|(i, d)| (d.name, i)).collect();
        if s.func && !s.arrow { for (n, _) in &s.refs { if !idx.contains_key(n) && special(*n) { idx.insert(*n, s.d.len()); s.d.push(Decl { name: *n, kind: DK::Special, cap: false }); } } }
        let mut out: HashSet<(Atom, bool)> = HashSet::new();
        for (n, c) in s.refs { if let Some(&i) = idx.get(&n) { s.d[i].cap |= c; } else { out.insert((n, c || s.func)); } }
        if let Some(p) = self.sc.last_mut() { p.refs.extend(out); }
        Scope { d: s.d }
    }
    fn refer(&mut self, a: Atom) { if let Some(s) = self.sc.last_mut() { if s.refs.last() != Some(&(a, false)) { s.refs.push((a, false)); } } }
    fn declare(&mut self, a: Atom, k: DK) -> R<()> {
        let i = if k == DK::Var { self.sc.iter().rposition(|s| s.func).unwrap_or(0) } else { self.sc.len() - 1 };
        if k == DK::Var { for s in &self.sc[i + 1..] { if s.d.iter().any(|d| d.name == a && matches!(d.kind, DK::Let | DK::Const)) { return self.err(&format!("Identifier '{}' has already been declared", a.s())); } } }
        let s = &mut self.sc[i];
        if let Some(d) = s.d.iter_mut().find(|d| d.name == a) { let lex = |k| matches!(k, DK::Let | DK::Const); if lex(k) && d.kind != DK::Special || lex(d.kind) { return self.err(&format!("Identifier '{}' has already been declared", a.s())); } if k == DK::Fn { d.kind = DK::Fn; } return Ok(()); }
        s.d.push(Decl { name: a, kind: k, cap: false }); Ok(())
    }
    fn deeper(&mut self) -> R<()> { self.depth += 1; if self.depth > 1200 { return Err("Слишком глубокая вложенность".into()); } Ok(()) }

    // ---------- Программа и инструкции ----------
    pub fn program(mut self, module: bool) -> R<Program> {
        self.module = module; self.strict = module; self.asy = module; self.push(true, false); self.next()?; self.directives()?;
        let mut body = vec![]; while self.t != T::Eof { self.stmt_line(&mut body)?; }
        let strict = self.strict; let mut scope = self.pop(); let lex = scope.d.iter().filter(|d| matches!(d.kind, DK::Let | DK::Const)).map(|d| d.name).collect();
        if module { for d in &mut scope.d { d.cap = true; } }
        Ok(Program { f: Func { ast: Body { body, scope, ..Default::default() }.keep(), strict, asy: module, src: (0, self.b.len() as u32), ..Default::default() }, lex, src: self.s.into() })
    }
    /// Тело для new Function(...) и подобного: разбор обычной функции из текста
    fn directives(&mut self) -> R<()> { let s = self.save(); while let T::Str(_) = &self.t { let raw = &self.s[self.start + 1..self.end - 1]; let us = raw == "use strict"; self.next()?; if !(self.is(";") || self.is("}") || self.nl || self.t == T::Eof) { break; } if us { self.strict = true; } self.eat(";")?; } self.load(s); Ok(()) }
    fn stmt_line(&mut self, out: &mut Vec<St>) -> R<()> { let at = self.start; let l = self.line(at); out.push(St::Line(l)); let s = self.stmt(true)?; out.push(s); Ok(()) }
    fn block_body(&mut self) -> R<Vec<St>> { let mut v = vec![]; while !self.is("}") { if self.t == T::Eof { return self.unexpected(); } self.stmt_line(&mut v)?; } Ok(v) }
    fn block(&mut self) -> R<St> { self.want("{")?; self.push(false, false); let v = self.block_body()?; let s = self.pop(); self.next()?; Ok(St::Block(s, v)) }
    fn sub(&mut self) -> R<Box<St>> { if self.isk(K::Function) { self.push(false, false); let s = self.stmt(true)?; let sc = self.pop(); return Ok(Box::new(St::Block(sc, vec![s]))); } Ok(Box::new(self.stmt(false)?)) }
    fn stmt(&mut self, decl: bool) -> R<St> { self.deeper()?; let r = self.stmt0(decl); self.depth -= 1; r }
    fn stmt0(&mut self, decl: bool) -> R<St> {
        match self.t.clone() {
            T::P("{") => self.block(), T::P(";") => { self.next()?; Ok(St::Empty) }
            T::Kw(k) => match k {
                K::Var => { self.next()?; let s = self.vars(DK::Var, true)?; self.semi()?; Ok(s) }
                K::Const if decl => { self.next()?; let s = self.vars(DK::Const, true)?; self.semi()?; Ok(s) }
                K::Function => { let f = self.func(false, true)?; let n = f.name.unwrap(); let top = self.sc.last().unwrap().func; self.declare(n, if top { DK::Fn } else { DK::Let }).or_else(|e| if top { Err(e) } else { Ok(()) })?; if !top && !self.strict && !f.asy && !f.gen { let i = self.sc.iter().rposition(|s| s.func).unwrap(); if !self.sc[i..self.sc.len() - 1].iter().any(|s| s.d.iter().any(|d| d.name == n && matches!(d.kind, DK::Let | DK::Const))) { let _ = self.declare_hoist(i, n); } } Ok(St::Fn(f)) }
                K::Class if decl => { let c = self.class(true)?; self.declare(c.name.unwrap(), DK::Let)?; Ok(St::Class(c)) }
                K::If => { self.next()?; self.want("(")?; let c = self.expr()?; self.want(")")?; let a = self.sub()?; let b = if self.eatk(K::Else)? { Some(self.sub()?) } else { None }; Ok(St::If(c, a, b)) }
                K::For => self.for_(),
                K::While => { self.next()?; self.want("(")?; let c = self.expr()?; self.want(")")?; Ok(St::While(c, self.sub()?)) }
                K::Do => { self.next()?; let b = self.sub()?; self.wantk(K::While)?; self.want("(")?; let c = self.expr()?; self.want(")")?; self.eat(";")?; Ok(St::Do(b, c)) }
                K::Return => { if !self.sc.iter().any(|s| s.func && !s.d.is_empty() || s.func) || self.sc.iter().filter(|s| s.func).count() < 2 { return self.err("Illegal return statement"); } self.next()?; let e = if self.is(";") || self.is("}") || self.nl || self.t == T::Eof { None } else { Some(self.expr()?) }; self.semi()?; Ok(St::Ret(e)) }
                K::Break | K::Continue => { self.next()?; let l = if let (T::Id(a, _), false) = (self.t.clone(), self.nl) { self.next()?; Some(a) } else { None }; self.semi()?; Ok(if k == K::Break { St::Break(l) } else { St::Cont(l) }) }
                K::Throw => { self.next()?; if self.nl { return self.err("Illegal newline after throw"); } let e = self.expr()?; self.semi()?; Ok(St::Throw(e)) }
                K::Try => {
                    self.next()?; let b = Box::new(self.block()?); let mut c = None;
                    if self.eatk(K::Catch)? { self.push(false, false); let p = if self.eat("(")? { let p = self.bind(DK::Let)?; self.want(")")?; Some(p) } else { None }; self.want("{")?; let v = self.block_body()?; let s = self.pop(); self.next()?; c = Some((s, p, v)); }
                    let f = if self.eatk(K::Finally)? { Some(Box::new(self.block()?)) } else { None }; if c.is_none() && f.is_none() { return self.err("Missing catch or finally after try"); } Ok(St::Try(b, c, f))
                }
                K::Switch => {
                    self.next()?; self.want("(")?; let d = self.expr()?; self.want(")")?; self.want("{")?; self.push(false, false); let mut v = vec![];
                    while !self.is("}") { let t = if self.eatk(K::Default)? { None } else { self.wantk(K::Case)?; Some(self.expr()?) }; self.want(":")?; let mut b = vec![]; while !self.is("}") && !self.isk(K::Case) && !self.isk(K::Default) { self.stmt_line(&mut b)?; } v.push((t, b)); }
                    let s = self.pop(); self.next()?; Ok(St::Switch(d, s, v))
                }
                K::Debugger => { self.next()?; self.semi()?; Ok(St::Empty) }
                K::With => {
                    if self.strict || self.module { return self.err("Strict mode code may not include a with statement"); }
                    self.next()?; self.want("(")?; let o = self.expr()?; self.want(")")?; self.push(false, false); self.declare(atom("%with"), DK::Let)?; self.sc.last_mut().unwrap().d[0].cap = true; let b = self.sub()?; Ok(St::With(o, self.pop(), b))
                }
                K::Import if !matches!(self.peek()?.0, T::P("(") | T::P(".")) => self.import(),
                K::Export => self.export(),
                _ => self.expr_stmt(),
            },
            T::Id(a, esc) => {
                if decl && !esc && a == atom("let") { let p = self.peek()?.0; if matches!(p, T::Id(..) | T::P("[") | T::P("{")) { self.next()?; let s = self.vars(DK::Let, true)?; self.semi()?; return Ok(s); } }
                if !esc && a == atom("async") { let p = self.peek()?; if p.0 == T::Kw(K::Function) && !p.1 { let f = self.func(false, true)?; let top = self.sc.last().unwrap().func; self.declare(f.name.unwrap(), if top { DK::Fn } else { DK::Let })?; return Ok(St::Fn(f)); } }
                if self.peek()?.0 == T::P(":") { self.next()?; self.next()?; return Ok(St::Label(a, self.sub()?)); }
                self.expr_stmt()
            }
            _ => self.expr_stmt(),
        }
    }
    fn declare_hoist(&mut self, i: usize, n: Atom) -> R<()> { let s = &mut self.sc[i]; if !s.d.iter().any(|d| d.name == n) { s.d.push(Decl { name: n, kind: DK::Var, cap: false }); } Ok(()) }
    fn expr_stmt(&mut self) -> R<St> { let e = self.expr()?; self.semi()?; Ok(St::Expr(e)) }
    fn vars(&mut self, k: DK, in_: bool) -> R<St> { let mut v = vec![]; loop { let p = self.bind(k)?; let i = if self.eat("=")? { Some(name_fn(self.assign(in_)?, &p)) } else { None }; if in_ && i.is_none() && (k == DK::Const || !matches!(p, Pat::Id(_))) { return self.err("Missing initializer in declaration"); } v.push((p, i)); if !self.eat(",")? { break; } } Ok(St::Var(k, v)) }
    /// Шаблон привязки: имя, [..], {..}
    fn bind(&mut self, k: DK) -> R<Pat> {
        self.deeper()?;
        let r = if self.eat("[")? {
            let (mut v, mut rest) = (vec![], None);
            while !self.is("]") { if self.eat(",")? { v.push(None); continue; } if self.eat("...")? { rest = Some(Box::new(self.bind(k)?)); break; } v.push(Some(self.bind_def(k)?)); if !self.eat(",")? { break; } }
            self.want("]")?; Pat::Arr(v, rest)
        } else if self.eat("{")? {
            let (mut v, mut rest) = (vec![], None);
            while !self.is("}") {
                if self.eat("...")? { rest = Some(Box::new(self.bind(k)?)); break; }
                let id = if let T::Id(a, _) = self.t { Some(a) } else { None }; let key = self.pkey()?;
                if self.eat(":")? { v.push((key, self.bind_def(k)?)); } else { let Some(a) = id else { return self.unexpected() }; self.declare(a, k)?; self.refer(a); let p = Pat::Id(a); let p = if self.eat("=")? { let e = name_fn(self.assign(true)?, &p); Pat::Def(Box::new(p), e) } else { p }; v.push((key, p)); }
                if !self.eat(",")? { break; }
            }
            self.want("}")?; Pat::Obj(v, rest)
        } else if let T::Id(a, _) = self.t { self.next()?; self.declare(a, k)?; self.refer(a); Pat::Id(a) } else { return self.unexpected() };
        self.depth -= 1; Ok(r)
    }
    fn bind_def(&mut self, k: DK) -> R<Pat> { let p = self.bind(k)?; if self.eat("=")? { let e = name_fn(self.assign(true)?, &p); Ok(Pat::Def(Box::new(p), e)) } else { Ok(p) } }
    fn for_(&mut self) -> R<St> {
        self.next()?; let aw = if self.isid("await") { self.next()?; true } else { false }; self.want("(")?; self.push(false, false);
        let r = self.for_rest(aw)?; let s = self.pop();
        Ok(match r { St::For(_, a, b, c, d) => St::For(s, a, b, c, d), St::ForIn(_, k, p, e, b) => St::ForIn(s, k, p, e, b), St::ForOf(_, k, p, e, b, a) => St::ForOf(s, k, p, e, b, a), x => x })
    }
    fn for_rest(&mut self, aw: bool) -> R<St> {
        let kind = match self.t.clone() { T::Kw(K::Var) => Some(DK::Var), T::Kw(K::Const) => Some(DK::Const), T::Id(a, false) if a == atom("let") && matches!(self.peek()?.0, T::Id(..) | T::P("[") | T::P("{")) => Some(DK::Let), _ => None };
        let mut init = None;
        if let Some(k) = kind {
            self.next()?; let s = self.vars(k, false)?;
            if self.isk(K::In) || self.isid("of") { let of = !self.isk(K::In); let St::Var(_, mut v) = s else { unreachable!() }; if v.len() != 1 { return self.unexpected(); } self.next()?; let e = if of { self.assign(true)? } else { self.expr()? }; self.want(")")?; let b = self.sub()?; let p = v.pop().unwrap().0; return Ok(if of { St::ForOf(Scope::default(), Some(k), p, e, b, aw) } else { St::ForIn(Scope::default(), Some(k), p, e, b) }); }
            init = Some(Box::new(s));
        } else if !self.is(";") {
            let e = self.expr_in(false)?;
            if self.isk(K::In) || self.isid("of") { let of = !self.isk(K::In); self.next()?; let p = self.to_pat(e)?; let e = if of { self.assign(true)? } else { self.expr()? }; self.want(")")?; let b = self.sub()?; return Ok(if of { St::ForOf(Scope::default(), None, p, e, b, aw) } else { St::ForIn(Scope::default(), None, p, e, b) }); }
            init = Some(Box::new(St::Expr(e)));
        }
        self.want(";")?; let c = if self.is(";") { None } else { Some(self.expr()?) }; self.want(";")?; let u = if self.is(")") { None } else { Some(self.expr()?) }; self.want(")")?; let b = self.sub()?;
        Ok(St::For(Scope::default(), init, c, u, b))
    }
    fn mod_name(&mut self) -> R<Atom> { let r = match &self.t { T::Id(a, _) => *a, T::Kw(k) => atom(kw_s(*k)), T::Str(s) => atom_j(s), _ => return self.unexpected() }; self.next()?; Ok(r) }
    fn from(&mut self) -> R<Atom> { if !self.isid("from") { return self.unexpected(); } self.next()?; self.spec() }
    fn spec(&mut self) -> R<Atom> { let T::Str(s) = self.t.clone() else { return self.unexpected() }; self.next()?; if self.isk(K::With) { self.next()?; self.want("{")?; while !self.eat("}")? { self.next()?; if self.t == T::Eof { return self.unexpected(); } } } self.semi()?; Ok(atom_j(&s)) }
    fn import(&mut self) -> R<St> {
        if !self.module || self.sc.len() > 1 { return self.err("Cannot use import statement outside a module"); }
        self.next()?; if let T::Str(_) = self.t { return Ok(St::Import(self.spec()?, vec![])); }
        let mut v = vec![];
        if let T::Id(a, _) = self.t { self.next()?; self.declare(a, DK::Const)?; v.push((Some(atom("default")), a)); self.eat(",")?; }
        if self.eat("*")? { self.next()?; let a = self.mod_name()?; self.declare(a, DK::Const)?; v.push((None, a)); }
        else if self.eat("{")? { while !self.eat("}")? { let n = self.mod_name()?; let l = if self.isid("as") { self.next()?; self.mod_name()? } else { n }; self.declare(l, DK::Const)?; v.push((Some(n), l)); if !self.eat(",")? { self.want("}")?; break; } } }
        Ok(St::Import(self.from()?, v))
    }
    fn export(&mut self) -> R<St> {
        if !self.module || self.sc.len() > 1 { return self.err("Unexpected token 'export'"); }
        self.next()?; let df = atom("default"); let hid = atom("%default");
        if self.eat("*")? { if self.isid("as") { self.next()?; let n = self.mod_name()?; return Ok(St::ExportFrom(self.from()?, vec![(None, n)])); } return Ok(St::ExportAll(self.from()?)); }
        if self.eat("{")? { let mut v = vec![]; while !self.eat("}")? { let l = self.mod_name()?; let n = if self.isid("as") { self.next()?; self.mod_name()? } else { l }; v.push((l, n)); if !self.eat(",")? { self.want("}")?; break; } } if self.isid("from") { return Ok(St::ExportFrom(self.from()?, v.into_iter().map(|(l, n)| (Some(l), n)).collect())); } for x in &v { self.refer(x.0); } self.semi()?; return Ok(St::Export(v)); }
        if self.eatk(K::Default)? {
            let f = self.isk(K::Function) || (self.isid("async") && self.peek()? == (T::Kw(K::Function), false));
            if f || self.isk(K::Class) {
                let s = if f { let mut f = self.func(false, false)?; if f.name.is_none() { Rc::get_mut(&mut f).unwrap().name = Some(hid); } St::Fn(f) } else { let mut c = self.class(false)?; if c.name.is_none() { c.name = Some(hid); } St::Class(c) };
                let n = match &s { St::Fn(f) => { self.declare(f.name.unwrap(), DK::Fn)?; f.name.unwrap() } St::Class(c) => { self.declare(c.name.unwrap(), DK::Let)?; c.name.unwrap() } _ => unreachable!() };
                return Ok(St::Label(atom("%export"), Box::new(St::Block(Scope::default(), vec![s, St::Export(vec![(n, df)])]))));
            }
            let e = self.assign(true)?; self.semi()?; self.declare(hid, DK::Let)?; let p = Pat::Id(df); return Ok(St::Label(atom("%export"), Box::new(St::Block(Scope::default(), vec![St::Var(DK::Let, vec![(Pat::Id(hid), Some(name_fn(e, &p)))]), St::Export(vec![(hid, df)])]))));
        }
        let s = self.stmt(true)?; let mut n = vec![]; match &s { St::Var(_, v) => for x in v { names(&x.0, &mut n); }, St::Fn(f) => n.extend(f.name), St::Class(c) => n.extend(c.name), _ => return self.unexpected() }
        Ok(St::Label(atom("%export"), Box::new(St::Block(Scope::default(), vec![s, St::Export(n.into_iter().map(|a| (a, a)).collect())]))))
    }

    // ---------- Функции и классы ----------
    /// function, function*, async function
    fn func(&mut self, expr: bool, need: bool) -> R<Rc<Func>> {
        let s = self.start; let asy = self.isid("async"); if asy { self.next()?; } self.wantk(K::Function)?; let gen = self.eat("*")?;
        let name = if let T::Id(a, _) = self.t { self.next()?; Some(a) } else { None }; if need && name.is_none() { return self.unexpected(); }
        self.fn_rest(name, expr, asy, gen, false, 0, s)
    }
    #[allow(clippy::too_many_arguments)]
    fn fn_rest(&mut self, name: Option<Atom>, selfname: bool, asy: bool, gen: bool, method: bool, ctor: u8, s: usize) -> R<Rc<Func>> {
        let old = (self.strict, self.asy, self.gen); self.asy = asy; self.gen = gen; self.push(true, false); let at = s.min(self.b.len()); let line = self.line(at);
        if ctor == 2 { self.refer(atom("this")); } self.want("(")?; let (params, rest, len) = self.params()?; self.want("{")?; self.directives()?;
        let body = self.block_body()?;
        if let (Some(n), true) = (name, selfname) { if !self.sc.last().unwrap().d.iter().any(|d| d.name == n) { self.sc.last_mut().unwrap().d.push(Decl { name: n, kind: DK::Special, cap: false }); } }
        let strict = self.strict; let scope = self.pop(); (self.strict, self.asy, self.gen) = old; let end = self.i; self.next()?;
        Ok(Rc::new(Func { name, np: params.len() as u32, redo: if method { 3 } else if selfname { 2 } else { 1 }, ast: Body { params, rest, body, scope }.keep(), asy, gen, strict, method, ctor, src: (s as u32, end as u32), len, line, arrow: false }))
    }
    fn params(&mut self) -> R<(Vec<Pat>, Option<Pat>, u32)> {
        let (mut v, mut rest, mut len, mut open) = (vec![], None, 0, true);
        while !self.is(")") { if self.eat("...")? { rest = Some(self.bind(DK::Param)?); break; } let p = self.bind_def(DK::Param)?; if matches!(p, Pat::Def(..)) { open = false; } if open { len += 1; } v.push(p); if !self.eat(",")? { break; } }
        self.want(")")?; Ok((v, rest, len))
    }
    /// Стрелочная функция. None — это была обычная скобка
    fn arrow(&mut self) -> R<Option<E>> {
        let s = self.start; if self.not_arrow.contains(&s) { return Ok(None); }
        let sv = self.save(); let old = (self.strict, self.asy, self.gen); let depth = self.depth; let mut asy = false;
        if self.isid("async") { let p = self.peek()?; if !p.1 && matches!(p.0, T::P("(") | T::Id(..)) { asy = true; self.next()?; } }
        self.push(true, true); let line = { let at = s; self.line(at) };
        let head = (|| -> R<(Vec<Pat>, Option<Pat>, u32)> { if self.eat("(")? { if asy { self.asy = true; } let r = self.params()?; Ok(r) } else { Ok((vec![self.bind(DK::Param)?], None, 1)) } })();
        let ok = head.is_ok() && self.is("=>") && !self.nl;
        if !ok { self.not_arrow.insert(s); self.load(sv); (self.strict, self.asy, self.gen) = old; self.depth = depth; return Ok(None); }
        let (params, rest, len) = head?; self.asy = asy; self.gen = false; self.next()?;
        let (body, end) = if self.is("{") { self.next()?; self.directives()?; let b = self.block_body()?; (b, self.i) } else { let e = self.assign(true)?; (vec![St::Ret(Some(e))], 0) };
        let strict = self.strict; let scope = self.pop(); (self.strict, self.asy, self.gen) = old; if end > 0 { self.next()?; }
        let e = if end > 0 { end } else { self.prev_end() };
        Ok(Some(E::Fn(Rc::new(Func { np: params.len() as u32, redo: 4, ast: Body { params, rest, body, scope }.keep(), asy, strict, arrow: true, src: (s as u32, e as u32), len, line, ..Default::default() }))))
    }
    fn prev_end(&self) -> usize { self.s[..self.start].trim_end().len() }
    fn pkey(&mut self) -> R<Pk> {
        let k = match self.t.clone() { T::Id(a, _) => Pk::N(a), T::Kw(k) => Pk::N(atom(kw_s(k))), T::Str(s) => match s.index() { Some(i) => Pk::Num(i as f64), None => Pk::N(atom_j(&s)) }, T::Num(n) => Pk::Num(n), T::Big(n) => Pk::N(atom(&n.to_string())), T::Priv(a) => { self.refer(a); Pk::Priv(a) } T::P("[") => { self.next()?; let e = self.assign(true)?; self.want("]")?; return Ok(Pk::C(e)); } _ => return self.unexpected() };
        self.next()?; Ok(k)
    }
    /// Заголовок метода: async, *, get, set. Возвращает (async, generator, 'g'|'s'|0)
    fn mods(&mut self) -> R<(bool, bool, u8)> {
        let (mut a, mut g, mut k) = (false, false, 0);
        for w in ["async", "get", "set"] { if self.isid(w) { let p = self.peek()?; if !matches!(p.0, T::P("(" | "," | "}" | ":" | "=" | ";") | T::Eof) && !(p.1 && w == "async") && !(w != "async" && p.0 == T::P("*")) { match w { "async" => a = true, "get" => k = b'g', _ => k = b's' } self.next()?; break; } } }
        if self.eat("*")? { g = true; } Ok((a, g, k))
    }
    fn class(&mut self, need: bool) -> R<Class> {
        let s0 = self.start; self.next()?; let old = self.strict; self.strict = true;
        let name = if let T::Id(a, _) = self.t { self.next()?; Some(a) } else { None }; if need && name.is_none() { return self.unexpected(); }
        self.push(false, false); if let Some(n) = name { self.declare(n, DK::Const)?; }
        let sup = if self.eatk(K::Extends)? { Some(self.lhs()?) } else { None }; self.want("{")?;
        let (mut ctor, mut mem) = (None, vec![]);
        while !self.is("}") {
            if self.eat(";")? { continue; } if self.t == T::Eof { return self.unexpected(); }
            let mut st = false; if self.isid("static") && !matches!(self.peek()?.0, T::P("(" | "=" | ";" | "}")) { self.next()?; st = true; }
            let s = self.start;
            if st && self.is("{") { let f = self.thunk(|p| { p.next()?; let b = p.block_body()?; p.next()?; Ok(b) })?; mem.push(Mem::Static(f)); continue; }
            let (a, g, k) = self.mods()?; if let T::Priv(p) = self.t { if !self.sc.last().unwrap().d.iter().any(|d| d.name == p) { self.declare(p, DK::Const)?; } } let key = self.pkey()?;
            if self.is("(") {
                let is_c = !st && k == 0 && matches!(&key, Pk::N(n) if *n == atom("constructor")); let nm = if let Pk::N(n) | Pk::Priv(n) = &key { Some(*n) } else { None };
                let f = self.fn_rest(if is_c { name } else { nm }, false, a, g, true, if !is_c { 0 } else if sup.is_some() { 2 } else { 1 }, s)?;
                if is_c { ctor = Some(f); } else { mem.push(match k { b'g' => Mem::Get(key, f, st), b's' => Mem::Set(key, f, st), _ => Mem::Method(key, f, st) }); }
            } else { let v = if self.eat("=")? { let pn = if let Pk::N(n) | Pk::Priv(n) = &key { Some(Pat::Id(*n)) } else { None }; Some(self.thunk(|p| { let e = p.assign(true)?; Ok(vec![St::Ret(Some(match &pn { Some(n) => name_fn(e, n), None => e }))]) })?) } else { None }; self.semi()?; mem.push(Mem::Field(key, v, st)); }
        }
        let scope = self.pop(); let end = self.i; self.strict = old; self.next()?; Ok(Class { name, sup, ctor, mem, scope, src: (s0 as u32, end as u32) })
    }
    fn thunk(&mut self, f: impl FnOnce(&mut Self) -> R<Vec<St>>) -> R<Rc<Func>> { let old = (self.asy, self.gen); self.asy = false; self.gen = false; self.push(true, false); let body = f(self)?; let scope = self.pop(); (self.asy, self.gen) = old; Ok(Rc::new(Func { ast: Body { body, scope, ..Default::default() }.keep(), strict: true, method: true, ..Default::default() })) }

    // ---------- Выражения ----------
    fn expr(&mut self) -> R<E> { self.expr_in(true) }
    fn expr_in(&mut self, in_: bool) -> R<E> { let e = self.assign(in_)?; if !self.is(",") { return Ok(e); } let mut v = vec![e]; while self.eat(",")? { v.push(self.assign(in_)?); } Ok(E::Seq(v)) }
    fn assign(&mut self, in_: bool) -> R<E> { self.deeper()?; let r = self.assign0(in_); self.depth -= 1; r }
    fn assign0(&mut self, in_: bool) -> R<E> {
        if self.gen && self.isid("yield") { self.next()?; if self.nl || matches!(self.t, T::P(")" | "]" | "}" | "," | ";" | ":") | T::Eof | T::Kw(K::In)) { return Ok(E::Yield(None, false)); } let d = self.eat("*")?; return Ok(E::Yield(Some(Box::new(self.assign(in_)?)), d)); }
        if self.is("(") || matches!(self.t, T::Id(..)) { let try_ = self.is("(") || self.isid("async") || self.peek()?.0 == T::P("=>"); if try_ { if let Some(e) = self.arrow()? { return Ok(e); } } }
        let l = self.cond(in_)?;
        let T::P(op) = self.t else { return Ok(l) };
        match op {
            "=" => { let p = self.to_pat(l)?; self.next()?; let r = name_fn(self.assign(in_)?, &p); Ok(E::Set(Box::new(p), Box::new(r))) }
            "+=" | "-=" | "*=" | "/=" | "%=" | "**=" | "<<=" | ">>=" | ">>>=" | "&=" | "|=" | "^=" | "&&=" | "||=" | "??=" => { if !is_ref(&l) { return self.err("Invalid left-hand side in assignment"); } self.next()?; let mut r = self.assign(in_)?; if let E::Id(a) = &l { r = name_fn(r, &Pat::Id(*a)); } Ok(E::OpSet(&op[..op.len() - 1], Box::new(l), Box::new(r))) }
            _ => Ok(l),
        }
    }
    fn to_pat(&mut self, e: E) -> R<Pat> {
        Ok(match e {
            E::Id(a) => Pat::Id(a), E::Dot(_, _, false) | E::Idx(_, _, false) | E::PDot(_, _, false) | E::SDot(_) | E::SIdx(_) => Pat::Mem(e), E::Paren(e) if is_ref(&e) => self.to_pat(*e)?,
            E::Arr(v) => { let (mut o, mut rest) = (vec![], None); let n = v.len(); for (i, x) in v.into_iter().enumerate() { match x { None => o.push(None), Some(E::Spread(e)) if i + 1 == n => rest = Some(Box::new(self.to_pat(*e)?)), Some(e) => o.push(Some(self.to_pat(e)?)) } } Pat::Arr(o, rest) }
            E::Obj(v) => { let (mut o, mut rest) = (vec![], None); for x in v { match x { Prop::Kv(k, e) => { let p = self.to_pat(e)?; o.push((k, p)); } Prop::Spread(e) => rest = Some(Box::new(self.to_pat(e)?)), _ => return self.err("Invalid destructuring assignment target") } } Pat::Obj(o, rest) }
            E::Set(p, d) => Pat::Def(p, *d), E::Cover(a, d) => Pat::Def(Box::new(Pat::Id(a)), *d),
            _ => return self.err("Invalid left-hand side in assignment"),
        })
    }
    fn cond(&mut self, in_: bool) -> R<E> { let c = self.bin(0, in_)?; if !self.eat("?")? { return Ok(c); } let a = self.assign(true)?; self.want(":")?; let b = self.assign(in_)?; Ok(E::Cond(Box::new(c), Box::new(a), Box::new(b))) }
    fn prec(&self, in_: bool) -> Option<(&'static str, u8)> { Some(match self.t { T::P(p) => (p, match p { "??" => 1, "||" => 2, "&&" => 3, "|" => 4, "^" => 5, "&" => 6, "==" | "!=" | "===" | "!==" => 7, "<" | ">" | "<=" | ">=" => 8, "<<" | ">>" | ">>>" => 9, "+" | "-" => 10, "*" | "/" | "%" => 11, "**" => 12, _ => return None }), T::Kw(K::Instanceof) => ("instanceof", 8), T::Kw(K::In) if in_ => ("in", 8), _ => return None }) }
    fn bin(&mut self, min: u8, in_: bool) -> R<E> {
        let mut l = if let T::Priv(a) = self.t { self.next()?; self.refer(a); if !self.isk(K::In) { return self.unexpected(); } self.next()?; E::PIn(a, Box::new(self.bin(8, in_)?)) } else { self.unary()? };
        while let Some((op, p)) = self.prec(in_) { if p <= min { break; } self.next()?; let r = self.bin(if op == "**" { p - 1 } else { p }, in_)?; l = if matches!(op, "&&" | "||" | "??") { E::Logic(op, Box::new(l), Box::new(r)) } else { E::Bin(op, Box::new(l), Box::new(r)) }; }
        Ok(l)
    }
    fn unary(&mut self) -> R<E> { self.deeper()?; let r = self.unary0(); self.depth -= 1; r }
    fn unary0(&mut self) -> R<E> {
        let op = match self.t { T::P(p @ ("!" | "~" | "+" | "-")) => p, T::Kw(K::Typeof) => "typeof", T::Kw(K::Void) => "void", T::Kw(K::Delete) => "delete", T::P(p @ ("++" | "--")) => { self.next()?; let e = self.unary()?; if !is_ref(&e) { return self.err("Invalid left-hand side expression in prefix operation"); } return Ok(E::Upd(true, if p == "++" { 1.0 } else { -1.0 }, Box::new(e))); } _ => "" };
        if !op.is_empty() { self.next()?; let e = self.unary()?; if op == "-" { if let E::Num(n) = e { return Ok(E::Num(-n)); } } return Ok(E::Un(op, Box::new(e))); }
        if self.asy && self.isid("await") { self.next()?; return Ok(E::Await(Box::new(self.unary()?))); }
        let e = self.lhs()?;
        if let T::P(p @ ("++" | "--")) = self.t { if !self.nl { if !is_ref(&e) { return self.err("Invalid left-hand side expression in postfix operation"); } self.next()?; return Ok(E::Upd(false, if p == "++" { 1.0 } else { -1.0 }, Box::new(e))); } }
        Ok(e)
    }
    fn args(&mut self) -> R<Vec<E>> { let mut v = vec![]; self.want("(")?; while !self.is(")") { if self.eat("...")? { v.push(E::Spread(Box::new(self.assign(true)?))); } else { v.push(self.assign(true)?); } if !self.eat(",")? { break; } } self.want(")")?; Ok(v) }
    fn lhs(&mut self) -> R<E> {
        let mut e = if self.isk(K::New) { self.new_()? } else { self.primary()? }; let mut chain = false;
        loop {
            match self.t.clone() {
                T::P(".") => { self.next()?; e = self.dot(e, false)?; }
                T::P("?.") => { chain = true; self.next()?; e = match self.t { T::P("(") => E::Call(Box::new(e), self.args()?, true), T::P("[") => { self.next()?; let k = self.expr()?; self.want("]")?; E::Idx(Box::new(e), Box::new(k), true) } _ => self.dot(e, true)? }; }
                T::P("[") => { self.next()?; let k = self.expr()?; self.want("]")?; e = E::Idx(Box::new(e), Box::new(k), false); }
                T::P("(") => e = E::Call(Box::new(e), self.args()?, false),
                T::Tpl(..) => { let (q, x) = self.template()?; e = E::Tag(Box::new(e), q, x); }
                _ => break,
            }
        }
        Ok(if chain { E::Chain(Box::new(e)) } else { e })
    }
    fn dot(&mut self, e: E, opt: bool) -> R<E> { let e = Box::new(e); let r = match self.t { T::Id(a, _) => E::Dot(e, a, opt), T::Kw(k) => E::Dot(e, atom(kw_s(k)), opt), T::Priv(a) => { self.refer(a); E::PDot(e, a, opt) } _ => return self.unexpected() }; self.next()?; Ok(r) }
    fn new_(&mut self) -> R<E> {
        self.deeper()?; self.next()?; if self.eat(".")? { if !self.isid("target") { return self.unexpected(); } self.next()?; self.depth -= 1; let a = atom("new.target"); self.refer(a); return Ok(E::Id(a)); }
        let mut e = if self.isk(K::New) { self.new_()? } else { self.primary()? };
        loop { match self.t { T::P(".") => { self.next()?; e = self.dot(e, false)?; } T::P("[") => { self.next()?; let k = self.expr()?; self.want("]")?; e = E::Idx(Box::new(e), Box::new(k), false); } _ => break } }
        self.depth -= 1; let a = if self.is("(") { self.args()? } else { vec![] }; Ok(E::New(Box::new(e), a))
    }
    fn template(&mut self) -> R<(Vec<(Option<JStr>, JStr)>, Vec<E>)> {
        let (mut q, mut x) = (vec![], vec![]);
        loop { let T::Tpl(c, r, end) = self.t.clone() else { return self.unexpected() }; q.push((c, r)); if end { self.next()?; return Ok((q, x)); } self.next()?; x.push(self.expr()?); if !self.is("}") { return self.unexpected(); } self.start = self.i; self.t = self.tpl()?; self.end = self.i; }
    }
    fn primary(&mut self) -> R<E> {
        let t = self.t.clone();
        match t {
            T::Num(n) => { self.next()?; Ok(E::Num(n)) } T::Big(n) => { self.next()?; Ok(E::Big(n)) } T::Str(s) => { self.next()?; Ok(E::Str(s)) }
            T::Tpl(..) => { let (q, x) = self.template()?; let mut v = vec![]; for (c, _) in q { match c { Some(c) => v.push(c), None => return self.err("Invalid escape in template") } } Ok(E::Tpl(v, x)) }
            T::Id(a, esc) => { if !esc && a == atom("async") { let p = self.peek()?; if p.0 == T::Kw(K::Function) && !p.1 { return Ok(E::Fn(self.func(true, false)?)); } } self.next()?; self.refer(a); Ok(E::Id(a)) }
            T::P("(") => { self.next()?; let e = self.expr()?; self.want(")")?; Ok(E::Paren(Box::new(e))) }
            T::P("[") => { self.next()?; let mut v = vec![]; while !self.is("]") { if self.eat(",")? { v.push(None); continue; } v.push(Some(if self.eat("...")? { E::Spread(Box::new(self.assign(true)?)) } else { self.assign(true)? })); if !self.is("]") { self.want(",")?; } } self.next()?; Ok(E::Arr(v)) }
            T::P("{") => self.object(), T::P("/" | "/=") => self.regex(),
            T::Kw(k) => match k {
                K::This => { self.next()?; let a = atom("this"); self.refer(a); Ok(E::Id(a)) } K::Null => { self.next()?; Ok(E::Null) } K::True => { self.next()?; Ok(E::Bool(true)) } K::False => { self.next()?; Ok(E::Bool(false)) }
                K::Function => Ok(E::Fn(self.func(true, false)?)), K::Class => Ok(E::Class(Box::new(self.class(false)?))), K::New => self.new_(),
                K::Super => { self.next()?; self.refer(atom("this")); self.refer(atom("%fn")); if self.is("(") { self.refer(atom("new.target")); return Ok(E::SCall(self.args()?)); } if self.eat(".")? { let a = self.mod_name()?; return Ok(E::SDot(a)); } self.want("[")?; let e = self.expr()?; self.want("]")?; Ok(E::SIdx(Box::new(e))) }
                K::Import => { self.next()?; if self.eat(".")? { self.next()?; return Ok(E::Meta); } self.want("(")?; let e = self.assign(true)?; if self.eat(",")? && !self.is(")") { self.assign(true)?; self.eat(",")?; } self.want(")")?; Ok(E::Import(Box::new(e))) }
                _ => self.unexpected(),
            },
            _ => self.unexpected(),
        }
    }
    fn object(&mut self) -> R<E> {
        self.next()?; let mut v = vec![];
        while !self.is("}") {
            if self.eat("...")? { v.push(Prop::Spread(self.assign(true)?)); } else {
                let s = self.start; let (a, g, k) = self.mods()?; let id = if let T::Id(a, _) = self.t { Some(a) } else { None }; let key = self.pkey()?; let nm = if let Pk::N(n) = &key { Some(*n) } else { None };
                if self.is("(") { let f = self.fn_rest(nm, false, a, g, true, 0, s)?; v.push(match k { b'g' => Prop::Get(key, f), b's' => Prop::Set(key, f), _ => Prop::Kv(key, E::Fn(f)) }); }
                else if self.eat(":")? { let e = self.assign(true)?; let e = match nm { Some(n) => name_fn(e, &Pat::Id(n)), None => e }; v.push(Prop::Kv(key, e)); }
                else { let Some(a) = id else { return self.unexpected() }; self.refer(a); if self.eat("=")? { let e = self.assign(true)?; v.push(Prop::Kv(key, E::Cover(a, Box::new(name_fn(e, &Pat::Id(a)))))); } else { v.push(Prop::Kv(key, E::Id(a))); } }
            }
            if !self.is("}") { self.want(",")?; }
        }
        self.next()?; Ok(E::Obj(v))
    }
}
pub fn special(a: Atom) -> bool { a == atom("this") || a == atom("arguments") || a == atom("new.target") || a == atom("%fn") }
fn is_ref(e: &E) -> bool { matches!(e, E::Id(_) | E::Dot(_, _, false) | E::Idx(_, _, false) | E::PDot(_, _, false) | E::SDot(_) | E::SIdx(_)) || matches!(e, E::Paren(e) if is_ref(e)) }
/// Безымянная функция получает имя переменной
fn name_fn(e: E, p: &Pat) -> E { let Pat::Id(n) = p else { return e }; match e { E::Fn(mut f) if f.name.is_none() => { if let Some(f) = Rc::get_mut(&mut f) { f.name = Some(*n); } E::Fn(f) } E::Class(mut c) if c.name.is_none() => { c.name = Some(*n); E::Class(c) } e => e } }
pub fn names(p: &Pat, o: &mut Vec<Atom>) { match p { Pat::Id(a) => o.push(*a), Pat::Mem(_) => {} Pat::Arr(v, r) => { for p in v.iter().flatten() { names(p, o); } if let Some(r) = r { names(r, o); } } Pat::Obj(v, r) => { for p in v { names(&p.1, o); } if let Some(r) = r { names(r, o); } } Pat::Def(p, _) => names(p, o) } }
impl Body { fn keep(self) -> RefCell<Option<Rc<Body>>> { RefCell::new(Some(Rc::new(self))) } }
impl Func {
    /// Дерево функции; если его уже выбросили, текст разбирается ещё раз
    pub fn body(&self, src: &str) -> Rc<Body> {
        if let Some(b) = &*self.ast.borrow() { return b.clone(); } if self.redo == 0 { return Rc::default(); }
        let mut p = P::new(src); p.strict = self.strict; p.i = self.src.0 as usize; p.line_at = (p.i, self.line); p.push(true, false);
        let f = (|| -> R<Option<Rc<Func>>> { p.next()?; Ok(match self.redo { 1 | 2 => Some(p.func(self.redo == 2, false)?), 3 => { p.mods()?; p.pkey()?; Some(p.fn_rest(self.name, false, self.asy, self.gen, true, self.ctor, self.src.0 as usize)?) } _ => match p.arrow()? { Some(E::Fn(f)) => Some(f), _ => None } }) })();
        match f { Ok(Some(f)) if f.src == self.src => f.ast.borrow().clone().unwrap_or_default(), f => { debug_assert!(false, "повторный разбор: {:?}", f.err()); Rc::default() } }
    }
    pub fn drop_ast(&self) { self.ast.take(); }
}
thread_local! { static LIVE: RefCell<Vec<Weak<Func>>> = const { RefCell::new(vec![]) }; static HELD: Cell<usize> = const { Cell::new(0) }; static EAGER: Cell<bool> = const { Cell::new(false) }; }
/// Для проверок: выбрасывать каждое дерево сразу
pub fn eager(on: bool) { EAGER.with(|e| e.set(on)); }
/// Функция ждёт первого вызова: её дерево можно выбросить, когда их накопится много
pub fn hold(f: &Rc<Func>) { if f.redo > 0 && f.ast.borrow().is_some() { if EAGER.with(|e| e.get()) { return f.drop_ast(); } LIVE.with(|l| l.borrow_mut().push(Rc::downgrade(f))); HELD.with(|h| h.set(h.get() + (f.src.1 - f.src.0) as usize)); } }
/// Выбрасывает деревья ещё не вызванных функций, если текста под ними больше max байт
pub fn flush(max: usize) { if HELD.with(|h| h.get()) <= max { return; } HELD.with(|h| h.set(0)); for f in LIVE.with(|l| std::mem::take(&mut *l.borrow_mut())) { if let Some(f) = f.upgrade() { f.drop_ast(); } } }
pub fn parse(s: &str, module: bool) -> R<Program> { P::new(s).program(module) }
