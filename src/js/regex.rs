//! Регулярные выражения ECMAScript: компиляция в байткод и поиск с возвратами без рекурсии.
//! Число шагов ограничено, поэтому «катастрофический» шаблон не вешает вкладку.
use super::str::{Flat, JStr};
use std::rc::Rc;

type R<T> = Result<T, String>;
#[derive(Clone, Default, Debug)]
pub struct Set { r: Vec<(u32, u32)>, p: Vec<(Prop, bool)>, neg: bool, low: [u64; 4] }
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prop { Never, Ctrl, Any, Ascii, Letter, Upper, Lower, Mark, Num, Digit, Punct, Symbol, Space, Alpha, Emoji, Ident, Cyr, Lat, Han, Hira, Kata, Greek, Arab, Heb, Hang, Thai, Deva, /// точный перечень из стандарта
    In(&'static [(u32, u32)]) }
#[derive(Debug)]
enum N { Empty, Ch(u32, bool), Set(Rc<Set>, bool), Any(bool), Seq(Vec<N>), Alt(Vec<N>), Cap(Box<N>, usize), Rep(Box<N>, u32, u32, bool, usize, usize), Bol(bool), Eol(bool), Wb(bool), Look(Box<N>, bool, bool), Back(Vec<usize>, bool) }
#[derive(Debug)]
enum I { Ch(u32), ChI(u32), Set(Rc<Set>, bool), Any(bool), Split(usize, usize), Jmp(usize), Save(usize), Reg(usize), Loop { c: usize, min: u32, max: u32, greedy: bool, end: usize, g0: usize, g1: usize }, Run { min: u32, max: u32, greedy: bool }, Check(usize, u32), Bol(bool), Eol(bool), Wb(bool), Look(bool, usize), Back(Vec<usize>, bool), Back_(bool), Match }
#[derive(Debug)]
pub struct Regex { code: Vec<I>, pub ncap: usize, nreg: usize, pub names: Vec<(String, usize)>, uni: bool, first: Option<u16> }
pub const NOPE: usize = usize::MAX;

fn canon(c: u32, uni: bool) -> u32 {
    if c < 128 { return if (97..123).contains(&c) { c - 32 } else { c }; }
    let Some(ch) = char::from_u32(c) else { return c }; let mut u = ch.to_uppercase(); let (Some(x), None) = (u.next(), u.next()) else { return c };
    if !uni && (x as u32) < 128 { c } else { x as u32 }
}
pub fn is_word(c: u32) -> bool { c < 128 && (c as u8 as char).is_ascii_alphanumeric() || c == 95 }
fn has_prop(p: Prop, c: u32) -> bool {
    use Prop::*; let Some(ch) = char::from_u32(c) else { return p == Any };
    match p {
        In(l) => l.iter().any(|x| x.0 <= c && c <= x.1), Any => true, Ascii => c < 128, Never => false, Ctrl => ch.is_control() || matches!(c, 0xad | 0x600..=0x605 | 0x200b..=0x200f | 0x202a..=0x202e | 0x2060..=0x206f | 0xfeff | 0xe000..=0xf8ff | 0xe0001..=0xe007f), Letter => ch.is_alphabetic() && !ch.is_numeric() && !mark(c), Upper => ch.is_uppercase(), Lower => ch.is_lowercase(), Mark => mark(c), Num => ch.is_numeric(), Digit => ch.is_numeric() && ch.to_digit(10).is_some() || matches!(c, 0x660..=0x669 | 0x6f0..=0x6f9 | 0x966..=0x96f | 0xff10..=0xff19), Alpha => ch.is_alphabetic(), Space => ch.is_whitespace() || c == 0xfeff, Ident => ch.is_alphanumeric() || c == 95,
        Punct => if c < 128 { ch.is_ascii_punctuation() && !"$+<=>^`|~".contains(ch) } else { matches!(c, 0xa1 | 0xa7 | 0xab | 0xb6 | 0xb7 | 0xbb | 0xbf | 0x2010..=0x2027 | 0x2030..=0x205e | 0x3001..=0x3003 | 0x3008..=0x3011 | 0xff01..=0xff0f) },
        Symbol => if c < 128 { "$+<=>^`|~".contains(ch) } else { matches!(c, 0xa2..=0xa6 | 0xa8 | 0xa9 | 0xac | 0xae..=0xb1 | 0xb4 | 0xd7 | 0xf7 | 0x20a0..=0x20cf | 0x2100..=0x214f | 0x2190..=0x2bff | 0x1f000..=0x1faff) },
        Emoji => matches!(c, 0x23 | 0x2a | 0x30..=0x39 | 0xa9 | 0xae | 0x203c | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21aa | 0x231a..=0x23ff | 0x25aa..=0x27bf | 0x2934..=0x2b55 | 0x3030 | 0x303d | 0x3297 | 0x3299 | 0x1f000..=0x1faff),
        Cyr => matches!(c, 0x400..=0x52f | 0x1c80..=0x1c8f | 0x2de0..=0x2dff | 0xa640..=0xa69f), Lat => ch.is_alphabetic() && matches!(c, 0x41..=0x24f | 0x1e00..=0x1eff | 0xff21..=0xff5a), Han => matches!(c, 0x2e80..=0x2fd5 | 0x3005 | 0x3007 | 0x3400..=0x4dbf | 0x4e00..=0x9fff | 0xf900..=0xfaff | 0x20000..=0x3ffff), Hira => matches!(c, 0x3041..=0x309f), Kata => matches!(c, 0x30a1..=0x30ff | 0x31f0..=0x31ff | 0xff66..=0xff9d), Greek => matches!(c, 0x370..=0x3ff | 0x1f00..=0x1fff), Arab => matches!(c, 0x600..=0x6ff | 0x750..=0x77f | 0x8a0..=0x8ff | 0xfb50..=0xfdff | 0xfe70..=0xfeff), Heb => matches!(c, 0x591..=0x5f4), Hang => matches!(c, 0x1100..=0x11ff | 0x3130..=0x318f | 0xac00..=0xd7af), Thai => matches!(c, 0xe01..=0xe5b), Deva => matches!(c, 0x900..=0x97f),
    }
}
fn mark(c: u32) -> bool { matches!(c, 0x300..=0x36f | 0x483..=0x489 | 0x591..=0x5bd | 0x610..=0x61a | 0x64b..=0x65f | 0x1ab0..=0x1aff | 0x1dc0..=0x1dff | 0x20d0..=0x20ff | 0xfe00..=0xfe0f | 0xfe20..=0xfe2f) }
fn prop(s: &str) -> Option<Prop> {
    use Prop::*; let v = s.rsplit('=').next()?;
    Some(match v { "Any" => Any, "C" | "Cc" | "Cf" | "Co" | "Cn" | "Cs" | "Other" | "Control" | "Format" => Ctrl, "ASCII" => Ascii, "L" | "Letter" | "Lo" | "Lm" | "Lt" | "LC" | "Other_Letter" | "Modifier_Letter" => Letter, "Lu" | "Uppercase_Letter" | "Uppercase" => Upper, "Ll" | "Lowercase_Letter" | "Lowercase" => Lower, "M" | "Mark" | "Mn" | "Mc" | "Me" | "Spacing_Mark" | "Enclosing_Mark" | "Nonspacing_Mark" | "Combining_Mark" => Mark, "N" | "Number" | "Nl" | "No" => Num, "Nd" | "Decimal_Number" | "digit" => Digit, "P" | "Pc" | "Pd" | "Ps" | "Pe" | "Pi" | "Pf" | "Po" | "Punctuation" | "punct" => Punct, "S" | "Symbol" | "Sc" | "Sk" | "Sm" | "So" | "Currency_Symbol" | "Math_Symbol" | "Math" => Symbol, "Z" | "Zs" | "Zl" | "Zp" | "White_Space" | "Separator" | "Space_Separator" => Space, "Alphabetic" | "Alpha" => Alpha,
        "Pattern_Syntax" | "Pat_Syn" => In(&[(0x21, 0x2f), (0x3a, 0x40), (0x5b, 0x5e), (0x60, 0x60), (0x7b, 0x7e), (0xa1, 0xa7), (0xa9, 0xa9), (0xab, 0xac), (0xae, 0xae), (0xb0, 0xb1), (0xb6, 0xb6), (0xbb, 0xbb), (0xbf, 0xbf), (0xd7, 0xd7), (0xf7, 0xf7), (0x2010, 0x2027), (0x2030, 0x203e), (0x2041, 0x2053), (0x2055, 0x205e), (0x2190, 0x245f), (0x2500, 0x2775), (0x2794, 0x2bff), (0x2e00, 0x2e7f), (0x3001, 0x3003), (0x3008, 0x3020), (0x3030, 0x3030), (0xfd3e, 0xfd3f), (0xfe45, 0xfe46)]),
        "Pattern_White_Space" | "Pat_WS" => In(&[(9, 13), (32, 32), (0x85, 0x85), (0x200e, 0x200f), (0x2028, 0x2029)]), "ASCII_Hex_Digit" | "AHex" => In(&[(48, 57), (65, 70), (97, 102)]), "Hex_Digit" | "Hex" => In(&[(48, 57), (65, 70), (97, 102), (0xff10, 0xff19), (0xff21, 0xff26), (0xff41, 0xff46)]),
        "Regional_Indicator" | "RI" => In(&[(0x1f1e6, 0x1f1ff)]), "Emoji_Modifier" | "EMod" => In(&[(0x1f3fb, 0x1f3ff)]), "Join_Control" | "Join_C" => In(&[(0x200c, 0x200d)]), "Bidi_Control" | "Bidi_C" => In(&[(0x61c, 0x61c), (0x200e, 0x200f), (0x202a, 0x202e), (0x2066, 0x2069)]), "Variation_Selector" | "VS" => In(&[(0x180b, 0x180d), (0x180f, 0x180f), (0xfe00, 0xfe0f), (0xe0100, 0xe01ef)]), "Ideographic" | "Ideo" | "Unified_Ideograph" | "UIdeo" => Han, "Emoji" | "Emoji_Component" | "Emoji_Modifier_Base" | "EBase" | "EComp" | "EPres" | "ExtPict" | "Emoji_Presentation" | "Extended_Pictographic" | "RGI_Emoji" => Emoji, "ID_Start" | "ID_Continue" | "XID_Start" | "XID_Continue" => Ident, "Cyrillic" | "Cyrl" => Cyr, "Latin" | "Latn" => Lat, "Han" | "Hani" => Han, "Hiragana" | "Hira" => Hira, "Katakana" | "Kana" => Kata, "Greek" | "Grek" => Greek, "Arabic" | "Arab" => Arab, "Hebrew" | "Hebr" => Heb, "Hangul" | "Hang" => Hang, "Thai" => Thai, "Devanagari" | "Deva" => Deva, _ if s.contains('=') && s.starts_with("sc") | s.starts_with("Script") => Never, _ => return None })
}
impl Set {
    fn raw(&self, c: u32) -> bool { if c < 256 { return self.low[c as usize >> 6] >> (c & 63) & 1 == 1; } self.slow(c) }
    fn slow(&self, c: u32) -> bool { let i = self.r.partition_point(|x| x.1 < c); self.r.get(i).is_some_and(|x| x.0 <= c) || self.p.iter().any(|&(p, n)| has_prop(p, c) != n) }
    fn done(mut self) -> Set { self.r.sort(); let mut o: Vec<(u32, u32)> = vec![]; for (a, b) in self.r { match o.last_mut() { Some(l) if a <= l.1.saturating_add(1) => l.1 = l.1.max(b), _ => o.push((a, b)) } } self.r = o; self.low = [0; 4]; for c in 0..256u32 { if self.slow(c) { self.low[c as usize >> 6] |= 1 << (c & 63); } } self }
    #[inline] fn has(&self, c: u32, i: bool) -> bool { (self.raw(c) || i && { let u = canon(c, true); (u != c && self.raw(u)) || char::from_u32(c).is_some_and(|x| { let l = x.to_lowercase().next().unwrap() as u32; (l != c && self.raw(l)) || (u != l && char::from_u32(u).and_then(|y| y.to_lowercase().next()).is_some_and(|y| self.raw(y as u32))) }) }) != self.neg }
    fn add(&mut self, o: &Set) { if o.neg { // дополнение
            let mut a = 0u32; for &(x, y) in &o.r { if x > a { self.r.push((a, x - 1)); } a = y + 1; } if a <= 0x10ffff { self.r.push((a, 0x10ffff)); } for &(p, n) in &o.p { self.p.push((p, !n)); } } else { self.r.extend(&o.r); self.p.extend(&o.p); } }
}
fn esc_set(c: u32) -> Option<Set> { let mut s = Set::default(); match char::from_u32(c)?.to_ascii_lowercase() { 'd' => s.r = vec![(48, 57)], 'w' => s.r = vec![(48, 57), (65, 90), (95, 95), (97, 122)], 's' => s.r = vec![(9, 13), (32, 32), (0xa0, 0xa0), (0x1680, 0x1680), (0x2000, 0x200a), (0x2028, 0x2029), (0x202f, 0x202f), (0x205f, 0x205f), (0x3000, 0x3000), (0xfeff, 0xfeff)], _ => return None } s.neg = c < 97; Some(s.done()) }

struct P { s: Vec<u32>, i: usize, u: bool, v: bool, ic: bool, ml: bool, da: bool, n: usize, names: Vec<(String, usize)>, total: usize, named: bool, depth: u32, back: Vec<String> }
impl P {
    fn pk(&self) -> Option<char> { self.s.get(self.i).and_then(|&c| char::from_u32(c)) }
    fn at(&self, k: usize) -> Option<char> { self.s.get(self.i + k).and_then(|&c| char::from_u32(c)) }
    fn eat(&mut self, c: char) -> bool { if self.s.get(self.i) == Some(&(c as u32)) { self.i += 1; true } else { false } }
    fn alt(&mut self) -> R<N> {
        self.depth += 1; if self.depth > 200 { return Err("Regular expression too large".into()); } let mut v = vec![self.seq()?]; while self.eat('|') { v.push(self.seq()?); } self.depth -= 1; Ok(if v.len() == 1 { v.pop().unwrap() } else { N::Alt(v) })
    }
    fn seq(&mut self) -> R<N> { let mut v = vec![]; while self.i < self.s.len() && !matches!(self.pk(), Some('|' | ')')) { v.push(self.term()?); } Ok(match v.len() { 0 => N::Empty, 1 => v.pop().unwrap(), _ => N::Seq(v) }) }
    fn num(&mut self) -> Option<u32> { let s = self.i; let mut n = 0u32; while let Some(d) = self.pk().and_then(|c| c.to_digit(10)) { n = n.saturating_mul(10).saturating_add(d); self.i += 1; } (self.i > s).then_some(n) }
    fn braces(&mut self) -> Option<(u32, u32)> { let s = self.i; self.i += 1; let r = (|| { let a = self.num()?; if self.eat('}') { return Some((a, a)); } if !self.eat(',') { return None; } if self.eat('}') { return Some((a, u32::MAX)); } let b = self.num()?; if self.eat('}') { Some((a, b)) } else { None } })(); if r.is_none() { self.i = s; } r }
    fn term(&mut self) -> R<N> {
        let g0 = self.n; let c = self.s[self.i]; let ch = char::from_u32(c).unwrap_or('\u{fffd}'); let mut can = true;
        let a = match ch {
            '^' => { self.i += 1; can = false; N::Bol(self.ml) } '$' => { self.i += 1; can = false; N::Eol(self.ml) } '.' => { self.i += 1; N::Any(self.da) }
            '(' => { self.i += 1; self.group(&mut can)? } '[' => { self.i += 1; let s = self.class()?; N::Set(Rc::new(s), self.ic) } '\\' => { self.i += 1; self.escape(&mut can)? }
            '*' | '+' | '?' => return Err("Nothing to repeat".into()), '{' if self.u || { let s = self.i; let r = self.braces().is_some(); self.i = s; r } => return Err("Nothing to repeat".into()), '}' | ']' if self.u => return Err("Lone quantifier brackets".into()),
            _ => { self.i += 1; N::Ch(c, self.ic) }
        };
        let (mn, mx) = match self.pk() { Some('*') => { self.i += 1; (0, u32::MAX) } Some('+') => { self.i += 1; (1, u32::MAX) } Some('?') => { self.i += 1; (0, 1) } Some('{') => match self.braces() { Some(r) => r, None if self.u => return Err("Incomplete quantifier".into()), None => return Ok(a) }, _ => return Ok(a) };
        if !can && (self.u || !matches!(a, N::Look(_, _, false))) { return Err("Nothing to repeat".into()); } if mn > mx { return Err("numbers out of order in {} quantifier".into()); }
        let greedy = !self.eat('?'); Ok(N::Rep(Box::new(a), mn, mx, greedy, g0 + 1, self.n + 1))
    }
    fn name(&mut self) -> R<String> { let mut s = String::new(); while let Some(c) = self.pk() { self.i += 1; if c == '>' { if s.is_empty() { break; } return Ok(s); } if !(c.is_alphanumeric() || c == '_' || c == '$') { break; } s.push(c); } Err("Invalid capture group name".into()) }
    fn group(&mut self, can: &mut bool) -> R<N> {
        let fl = (self.ic, self.ml, self.da); let end = |p: &mut P| if p.eat(')') { Ok(()) } else { Err("Unterminated group".to_string()) };
        if self.eat('?') {
            match self.pk() {
                Some(':') => { self.i += 1; let a = self.alt()?; end(self)?; return Ok(a); }
                Some(c @ ('=' | '!')) => { self.i += 1; *can = false; let a = self.alt()?; end(self)?; return Ok(N::Look(Box::new(a), c == '!', false)); }
                Some('<') if matches!(self.at(1), Some('=' | '!')) => { let neg = self.at(1) == Some('!'); self.i += 2; *can = false; let a = self.alt()?; end(self)?; return Ok(N::Look(Box::new(a), neg, true)); }
                Some('<') => { self.i += 1; let n = self.name()?; self.n += 1; let k = self.n; self.names.push((n, k)); let a = self.alt()?; end(self)?; return Ok(N::Cap(Box::new(a), k)); }
                Some('i' | 'm' | 's' | '-') => { let mut on = true; loop { match self.pk() { Some('-') => on = false, Some('i') => self.ic = on, Some('m') => self.ml = on, Some('s') => self.da = on, Some(':') => { self.i += 1; break; } _ => return Err("Invalid group".into()) } self.i += 1; } let a = self.alt()?; end(self)?; (self.ic, self.ml, self.da) = fl; return Ok(a); }
                _ => return Err("Invalid group".into()),
            }
        }
        self.n += 1; let k = self.n; let a = self.alt()?; end(self)?; Ok(N::Cap(Box::new(a), k))
    }
    fn hex(&mut self, n: usize) -> Option<u32> { let mut v = 0; for k in 0..n { v = v * 16 + self.at(k)?.to_digit(16)?; } self.i += n; Some(v) }
    /// Символ после обратной черты
    fn ch_esc(&mut self) -> R<u32> {
        let Some(&c) = self.s.get(self.i) else { return Err("\\ at end of pattern".into()) }; self.i += 1; let ch = char::from_u32(c).unwrap_or('\u{fffd}');
        Ok(match ch {
            'n' => 10, 't' => 9, 'r' => 13, 'v' => 11, 'f' => 12, '0' if !self.pk().is_some_and(|c| c.is_ascii_digit()) => 0,
            'c' => match self.pk() { Some(l) if l.is_ascii_alphabetic() => { self.i += 1; l as u32 % 32 } _ => { if self.u { return Err("Invalid unicode escape".into()); } self.i -= 1; 92 } },
            'x' => match self.hex(2) { Some(v) => v, None if self.u => return Err("Invalid escape".into()), None => c },
            'u' => {
                if self.u && self.eat('{') { let mut v = 0u32; while let Some(d) = self.pk().and_then(|c| c.to_digit(16)) { v = v * 16 + d; self.i += 1; if v > 0x10ffff { return Err("Invalid Unicode escape".into()); } } if !self.eat('}') { return Err("Invalid Unicode escape".into()); } return Ok(v); }
                match self.hex(4) { Some(h) => { if self.u && (0xd800..0xdc00).contains(&h) && self.pk() == Some('\\') && self.at(1) == Some('u') { let s = self.i; self.i += 2; if let Some(l) = self.hex(4) { if (0xdc00..0xe000).contains(&l) { return Ok(0x10000 + ((h - 0xd800) << 10) + (l - 0xdc00)); } } self.i = s; } h } None if self.u => return Err("Invalid Unicode escape".into()), None => c }
            }
            '0'..='7' if !self.u => { let mut v = c - 48; while v < 32 { match self.pk() { Some(d @ '0'..='7') => { v = v * 8 + d as u32 - 48; self.i += 1; } _ => break } } v }
            _ => { if self.u && !"^$\\.*+?()[]{}|/-&!#%,:;<=>@`~".contains(ch) { return Err("Invalid escape".into()); } c }
        })
    }
    fn uprop(&mut self) -> R<Option<Set>> { let Some(c @ ('p' | 'P')) = self.pk() else { return Ok(None) }; if !self.u { return Ok(None); } self.i += 1; if !self.eat('{') { return Err("Invalid property name".into()); } let mut s = String::new(); loop { match self.pk() { Some('}') => { self.i += 1; break; } Some(c) => { s.push(c); self.i += 1; } None => return Err("Invalid property name".into()) } } let Some(p) = prop(&s) else { return Err("Invalid property name".into()) }; Ok(Some(Set { p: vec![(p, c == 'P')], ..Default::default() }.done())) }
    fn escape(&mut self, can: &mut bool) -> R<N> {
        let Some(c) = self.pk() else { return Err("\\ at end of pattern".into()) };
        match c {
            'b' | 'B' => { self.i += 1; *can = false; return Ok(N::Wb(c == 'B')); }
            'k' if self.u || self.named => { self.i += 1; if !self.eat('<') { return Err("Invalid named reference".into()); } let n = self.name()?; self.back.push(n); return Ok(N::Back(vec![usize::MAX - self.back.len()], self.ic)); }
            '1'..='9' => { let s = self.i; let n = self.num().unwrap() as usize; if n <= self.total { return Ok(N::Back(vec![n], self.ic)); } if self.u { return Err("Invalid escape".into()); } self.i = s; if c > '7' { self.i += 1; return Ok(N::Ch(c as u32, self.ic)); } }
            _ => {}
        }
        if let Some(s) = esc_set(c as u32) { self.i += 1; return Ok(N::Set(Rc::new(s), self.ic && c == 'W')); } if let Some(s) = self.uprop()? { return Ok(N::Set(Rc::new(s), self.ic)); } Ok(N::Ch(self.ch_esc()?, self.ic))
    }
    fn class(&mut self) -> R<Set> {
        self.depth += 1; if self.depth > 200 { return Err("Regular expression too large".into()); }
        let mut s = Set { neg: self.eat('^'), ..Default::default() };
        loop {
            let Some(&c) = self.s.get(self.i) else { return Err("Unterminated character class".into()) }; if c == 93 { self.i += 1; break; }
            if self.v && c == 91 { self.i += 1; let x = self.class()?; s.add(&x); continue; }
            if self.v && (self.pk(), self.at(1)) == (Some('-'), Some('-')) && !s.r.is_empty() | !s.p.is_empty() { return Err("Set difference is not supported".into()); }
            let a = match self.atom()? { Ok(a) => a, Err(x) => { s.add(&x); continue; } };
            if self.pk() == Some('-') && self.at(1).is_some_and(|c| c != ']') { self.i += 1; match self.atom()? { Ok(b) => { if a > b { return Err("Range out of order in character class".into()); } s.r.push((a, b)); } Err(x) => { if self.u { return Err("Invalid character class".into()); } s.r.push((a, a)); s.r.push((45, 45)); s.add(&x); } } } else { s.r.push((a, a)); }
        }
        self.depth -= 1; Ok(s.done())
    }
    fn atom(&mut self) -> R<Result<u32, Set>> { let c = self.s[self.i]; self.i += 1; if c != 92 { return Ok(Ok(c)); } let Some(n) = self.pk() else { return Err("\\ at end of pattern".into()) }; if n == 'b' { self.i += 1; return Ok(Ok(8)); } if n == '-' { self.i += 1; return Ok(Ok(45)); } if let Some(s) = esc_set(n as u32) { self.i += 1; return Ok(Err(s)); } if let Some(s) = self.uprop()? { return Ok(Err(s)); } Ok(Ok(self.ch_esc()?)) }
}
struct G { c: Vec<I>, nreg: usize, uni: bool }
impl G {
    fn single(&self, n: &N) -> bool { matches!(n, N::Ch(..) | N::Set(..) | N::Any(_)) && !self.uni }
    fn g(&mut self, n: &N, bk: bool) -> R<()> {
        if self.c.len() > 200_000 { return Err("Regular expression too large".into()); }
        match n {
            N::Empty => {} N::Ch(c, i) => { if bk { self.c.push(I::Back_(true)); } let k = canon(*c, self.uni); self.c.push(if *i && (k != *c || char::from_u32(*c).is_some_and(|x| x.is_alphabetic())) { I::ChI(k) } else { I::Ch(*c) }); if bk { self.c.push(I::Back_(false)); } }
            N::Set(s, i) => { if bk { self.c.push(I::Back_(true)); } self.c.push(I::Set(s.clone(), *i)); if bk { self.c.push(I::Back_(false)); } } N::Any(d) => { if bk { self.c.push(I::Back_(true)); } self.c.push(I::Any(*d)); if bk { self.c.push(I::Back_(false)); } }
            N::Seq(v) => if bk { for x in v.iter().rev() { self.g(x, bk)?; } } else { for x in v { self.g(x, bk)?; } },
            N::Alt(v) => { let mut js = vec![]; for (i, x) in v.iter().enumerate() { if i + 1 < v.len() { let s = self.c.len(); self.c.push(I::Match); self.g(x, bk)?; js.push(self.c.len()); self.c.push(I::Match); self.c[s] = I::Split(s + 1, self.c.len()); } else { self.g(x, bk)?; } } let e = self.c.len(); for j in js { self.c[j] = I::Jmp(e); } }
            N::Cap(x, k) => { let (a, b) = if bk { (1, 0) } else { (0, 1) }; self.c.push(I::Save(k * 2 + a)); self.g(x, bk)?; self.c.push(I::Save(k * 2 + b)); }
            N::Rep(x, 0, 1, gr, _, _) => { let s = self.c.len(); self.c.push(I::Match); self.g(x, bk)?; let e = self.c.len(); self.c[s] = if *gr { I::Split(s + 1, e) } else { I::Split(e, s + 1) }; }
            N::Rep(x, min, max, greedy, _, _) if !bk && self.single(x) => { self.c.push(I::Run { min: *min, max: *max, greedy: *greedy }); self.g(x, false)?; }
            N::Rep(x, min, max, greedy, g0, g1) => { let c = self.nreg; self.nreg += 2; self.c.push(I::Reg(c)); let s = self.c.len(); self.c.push(I::Match); self.g(x, bk)?; self.c.push(I::Check(c, *min)); self.c.push(I::Jmp(s)); let e = self.c.len(); self.c[s] = I::Loop { c, min: *min, max: *max, greedy: *greedy, end: e, g0: *g0, g1: *g1 }; }
            N::Bol(m) => self.c.push(I::Bol(*m)), N::Eol(m) => self.c.push(I::Eol(*m)), N::Wb(n) => self.c.push(I::Wb(*n)),
            N::Look(x, neg, behind) => { let s = self.c.len(); self.c.push(I::Match); self.g(x, *behind)?; self.c.push(I::Match); self.c[s] = I::Look(*neg, self.c.len()); }
            N::Back(v, i) => self.c.push(I::Back(v.iter().map(|k| k * 2 + bk as usize).collect(), *i)),
        }
        Ok(())
    }
}
pub trait Inp { fn len(&self) -> usize; fn at(&self, i: usize) -> u32; fn find(&self, c: u16, from: usize) -> Option<usize>; }
impl Inp for [u8] { #[inline] fn len(&self) -> usize { self.len() } #[inline] fn at(&self, i: usize) -> u32 { self[i] as u32 } fn find(&self, c: u16, from: usize) -> Option<usize> { if c > 255 { return None; } self[from..].iter().position(|&x| x == c as u8).map(|i| i + from) } }
impl Inp for [u16] { #[inline] fn len(&self) -> usize { self.len() } #[inline] fn at(&self, i: usize) -> u32 { self[i] as u32 } fn find(&self, c: u16, from: usize) -> Option<usize> { self[from..].iter().position(|&x| x == c).map(|i| i + from) } }
enum B { Pos(usize, usize), Slot(usize, usize), Greedy(usize, usize, usize), Lazy(usize, usize, u32) }
struct M<'a, S: Inp + ?Sized> { r: &'a Regex, s: &'a S, slots: Vec<usize>, steps: u32 }
pub struct TooLong;

impl Regex {
    pub fn new(src: &JStr, flags: &JStr) -> R<Regex> {
        let f = flags.s(); for (i, c) in f.char_indices() { if !"dgimsuvy".contains(c) || f[i + 1..].contains(c) { return Err(format!("Invalid flags supplied to RegExp constructor '{f}'")); } }
        let v = f.contains('v'); let uni = f.contains('u') || v; let w = src.to16(); let s: Vec<u32> = if uni { char::decode_utf16(w.iter().copied()).map(|c| match c { Ok(c) => c as u32, Err(e) => e.unpaired_surrogate() as u32 }).collect() } else { w.iter().map(|&c| c as u32).collect() };
        // Предварительный подсчёт групп: ссылка \3 до самой группы допустима
        let (mut total, mut named, mut cls, mut i) = (0, false, false, 0); while i < s.len() { match s[i] { 92 => i += 1, 91 => cls = true, 93 => cls = false, 40 if !cls => if s.get(i + 1) != Some(&63) { total += 1; } else if s.get(i + 2) == Some(&60) && !matches!(s.get(i + 3), Some(61 | 33)) { total += 1; named = true; }, _ => {} } i += 1; }
        let mut p = P { s, i: 0, u: uni, v, ic: f.contains('i'), ml: f.contains('m'), da: f.contains('s'), n: 0, names: vec![], total, named, depth: 0, back: vec![] };
        let mut n = p.alt()?; if p.i < p.s.len() { return Err("Unmatched ')'".into()); }
        fn fix(n: &mut N, p: &P) -> R<()> { match n { N::Back(v, _) if v[0] > usize::MAX / 2 => { let nm = &p.back[usize::MAX - v[0] - 1]; *v = p.names.iter().filter(|x| x.0 == *nm).map(|x| x.1).collect(); if v.is_empty() { return Err("Invalid named capture referenced".into()); } } N::Seq(v) | N::Alt(v) => for x in v { fix(x, p)?; }, N::Cap(x, _) | N::Rep(x, ..) | N::Look(x, ..) => fix(x, p)?, _ => {} } Ok(()) }
        if !p.back.is_empty() { fix(&mut n, &p)?; }
        let mut g = G { c: vec![], nreg: 0, uni }; g.g(&n, false)?; g.c.push(I::Match);
        let first = match g.c.iter().find(|i| !matches!(i, I::Save(_))) { Some(I::Ch(c)) if *c < 65536 => Some(*c as u16), _ => None };
        Ok(Regex { code: g.c, ncap: p.n + 1, nreg: g.nreg, names: p.names, uni, first })
    }
    /// Поиск с позиции from. Возвращает границы групп, NOPE — группа не участвовала
    pub fn exec(&self, s: &JStr, from: usize, sticky: bool) -> Result<Option<Vec<usize>>, TooLong> { match s.f() { Flat::L(b) => self.go(&b[..], from, sticky), Flat::W(w) => self.go(&w[..], from, sticky) } }
    fn go<S: Inp + ?Sized>(&self, s: &S, from: usize, sticky: bool) -> Result<Option<Vec<usize>>, TooLong> {
        let mut m = M { r: self, s, slots: vec![NOPE; self.ncap * 2 + self.nreg], steps: 0 }; let mut i = from;
        while i <= s.len() {
            if let (Some(c), false) = (self.first, sticky) { match s.find(c, i) { Some(k) => i = k, None => return Ok(None) } }
            if let Some(e) = m.run(0, i)? { m.slots[0] = i; m.slots[1] = e; m.slots.truncate(self.ncap * 2); return Ok(Some(m.slots)); }
            if sticky { return Ok(None); } m.slots.fill(NOPE); i += 1;
        }
        Ok(None)
    }
}
impl<S: Inp + ?Sized> M<'_, S> {
    #[inline] fn cp(&self, i: usize) -> Option<(u32, usize)> { if i >= self.s.len() { return None; } let c = self.s.at(i); if self.r.uni && (0xd800..0xdc00).contains(&c) && i + 1 < self.s.len() { let d = self.s.at(i + 1); if (0xdc00..0xe000).contains(&d) { return Some((0x10000 + ((c - 0xd800) << 10) + (d - 0xdc00), i + 2)); } } Some((c, i + 1)) }
    #[inline] fn one(&self, op: &I, p: usize) -> Option<usize> { let (c, n) = self.cp(p)?; let ok = match op { I::Ch(x) => c == *x, I::ChI(x) => canon(c, self.r.uni) == *x, I::Set(s, i) => s.has(c, *i), I::Any(d) => *d || !matches!(c, 10 | 13 | 0x2028 | 0x2029), _ => false }; ok.then_some(n) }
    fn run(&mut self, mut pc: usize, mut p: usize) -> Result<Option<usize>, TooLong> {
        let r = self.r; let mut st: Vec<B> = vec![]; let regs = r.ncap * 2;
        macro_rules! set { ($i:expr, $v:expr) => {{ let i = $i; let o = std::mem::replace(&mut self.slots[i], $v); if !st.is_empty() { st.push(B::Slot(i, o)); } }} }
        loop {
            self.steps += 1; if self.steps > 30_000_000 || st.len() > 6_000_000 { return Err(TooLong); }
            let ok = match &r.code[pc] {
                op @ (I::Ch(_) | I::ChI(_) | I::Set(..) | I::Any(_)) => match self.one(op, p) { Some(n) => { p = n; pc += 1; true } None => false },
                // В просмотре назад символ читается левее позиции: шаг назад до и после проверки
                I::Back_(pre) => if *pre { if p == 0 { false } else { p -= 1; if r.uni && p > 0 && (0xdc00..0xe000).contains(&self.s.at(p)) && (0xd800..0xdc00).contains(&self.s.at(p - 1)) { p -= 1; } pc += 1; true } } else { let k = p - 1; p = if r.uni && k > 0 && (0xdc00..0xe000).contains(&self.s.at(k)) && (0xd800..0xdc00).contains(&self.s.at(k - 1)) { k - 1 } else { k }; pc += 1; true },
                I::Split(a, b) => { st.push(B::Pos(*b, p)); pc = *a; true } I::Jmp(t) => { pc = *t; true }
                I::Save(i) => { set!(*i, p); pc += 1; true } I::Reg(c) => { set!(regs + c, 0); set!(regs + c + 1, NOPE); pc += 1; true }
                I::Loop { c, min, max, greedy, end, g0, g1 } => {
                    let n = self.slots[regs + c] as u32; let mut body = true; if n >= *max { body = false; } else if n >= *min { if *greedy { st.push(B::Pos(*end, p)); } else { st.push(B::Lazy(pc, p, u32::MAX)); body = false; } }
                    if body { set!(regs + c, n as usize + 1); set!(regs + c + 1, p); for k in g0 * 2..g1 * 2 { if self.slots[k] != NOPE { set!(k, NOPE); } } pc += 1; } else { pc = *end; } true
                }
                I::Check(c, min) => if self.slots[regs + c + 1] == p && self.slots[regs + c] as u32 > *min { false } else { pc += 1; true },
                I::Run { min, max, greedy } => {
                    let op = &r.code[pc + 1]; let mut q = p; let mut n = 0; let lim = if *greedy { *max } else { *min }; while n < lim { match self.one(op, q) { Some(k) => { q = k; n += 1; } None => break } } self.steps += n / 8;
                    if n < *min { false } else { if *greedy { if n > *min { st.push(B::Greedy(pc + 2, q - 1, p + *min as usize)); } } else if n < *max { st.push(B::Lazy(pc, q, n)); } p = q; pc += 2; true }
                }
                I::Bol(m) => { let k = p == 0 || *m && matches!(self.s.at(p - 1), 10 | 13 | 0x2028 | 0x2029); pc += 1; k } I::Eol(m) => { let k = p == self.s.len() || *m && matches!(self.s.at(p), 10 | 13 | 0x2028 | 0x2029); pc += 1; k }
                I::Wb(neg) => { let a = p > 0 && is_word(self.s.at(p - 1)); let b = p < self.s.len() && is_word(self.s.at(p)); pc += 1; (a != b) != *neg }
                I::Look(neg, end) => { let old = self.slots.clone(); let m = self.run(pc + 1, p)?.is_some(); if m && !*neg { for (i, o) in old.iter().enumerate() { if self.slots[i] != *o { st.push(B::Slot(i, *o)); } } } else { self.slots = old; } pc = *end; m != *neg }
                I::Back(v, i) => { let bk = v[0] & 1 == 1; let mut k = true; for g in v { let g = g & !1; let (a, b) = (self.slots[g], self.slots[g + 1]); if a == NOPE || b == NOPE { continue; } let l = b - a; if bk { if p < l || !self.eq(a, p - l, l, *i) { k = false; } else { p -= l; } } else if p + l > self.s.len() || !self.eq(a, p, l, *i) { k = false; } else { p += l; } break; } pc += 1; k }
                I::Match => return Ok(Some(p)),
            };
            if ok { continue; }
            loop {
                match st.pop() {
                    None => return Ok(None), Some(B::Slot(i, o)) => { self.slots[i] = o; continue; } Some(B::Pos(c, q)) => { pc = c; p = q; }
                    Some(B::Greedy(c, q, lo)) => { pc = c; p = q; if q > lo { st.push(B::Greedy(c, q - 1, lo)); } }
                    Some(B::Lazy(c, q, u32::MAX)) => { let I::Loop { c: rg, g0, g1, .. } = &r.code[c] else { continue }; p = q; let n = self.slots[regs + rg]; set!(regs + rg, n + 1); set!(regs + rg + 1, p); for k in g0 * 2..g1 * 2 { if self.slots[k] != NOPE { set!(k, NOPE); } } pc = c + 1; }
                    Some(B::Lazy(c, q, n)) => { let I::Run { max, .. } = &r.code[c] else { continue }; match self.one(&r.code[c + 1], q) { Some(k) => { if n + 1 < *max { st.push(B::Lazy(c, k, n + 1)); } p = k; pc = c + 2; } None => continue } }
                }
                break;
            }
        }
    }
    fn eq(&self, a: usize, b: usize, l: usize, i: bool) -> bool { (0..l).all(|k| { let (x, y) = (self.s.at(a + k), self.s.at(b + k)); x == y || i && canon(x, self.r.uni) == canon(y, self.r.uni) }) }
}
