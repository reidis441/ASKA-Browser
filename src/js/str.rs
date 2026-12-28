//! Строки JavaScript (UTF-16, компактно для Latin-1, склейка без копирования) и таблица имён.
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Быстрый хэш для таблиц скрипта. Стандартный защищён от подобранных ключей, но здесь страница может замедлить только саму себя
#[derive(Default, Clone, Copy)]
pub struct Quick(u64);
impl Quick { #[inline] fn put(&mut self, x: u64) { self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95); } }
impl Hasher for Quick {
    fn write(&mut self, b: &[u8]) { let mut c = b.chunks_exact(8); for x in &mut c { self.put(u64::from_le_bytes(x.try_into().unwrap())); } let mut l = [0u8; 8]; let r = c.remainder(); l[..r.len()].copy_from_slice(r); self.put(u64::from_le_bytes(l) ^ (b.len() as u64) << 56); }
    #[inline] fn write_u8(&mut self, x: u8) { self.put(x as u64) } #[inline] fn write_u16(&mut self, x: u16) { self.put(x as u64) } #[inline] fn write_u32(&mut self, x: u32) { self.put(x as u64) } #[inline] fn write_u64(&mut self, x: u64) { self.put(x) } #[inline] fn write_usize(&mut self, x: usize) { self.put(x as u64) } #[inline] fn write_isize(&mut self, x: isize) { self.put(x as u64) }
    #[inline] fn finish(&self) -> u64 { self.0 ^ self.0 >> 29 }
}
pub type Map<K, V> = HashMap<K, V, std::hash::BuildHasherDefault<Quick>>;

#[derive(Debug)]
pub enum Flat { L(Box<[u8]>), W(Box<[u16]>) }
#[derive(Debug)]
struct S { len: u32, depth: u16, flat: std::cell::OnceCell<Flat>, parts: RefCell<Option<(JStr, JStr)>>, atom: Cell<u32> }
#[derive(Clone, Debug)]
pub struct JStr(Rc<S>);
/// Длиннее строку не построить: RangeError вместо исчерпания памяти
pub const MAX: usize = 1 << 28;
thread_local!(pub static STR_BYTES: Cell<usize> = const { Cell::new(0) });
fn size(f: &Flat) -> usize { match f { Flat::L(b) => b.len(), Flat::W(w) => w.len() * 2 } }
impl Drop for S { fn drop(&mut self) { if let Some(f) = self.flat.get() { let n = size(f); let _ = STR_BYTES.try_with(|b| b.set(b.get().saturating_sub(n))); } } }
impl JStr {
    fn flat(f: Flat) -> JStr { let len = match &f { Flat::L(b) => b.len(), Flat::W(w) => w.len() } as u32; STR_BYTES.with(|b| b.set(b.get() + size(&f))); let c = std::cell::OnceCell::new(); let _ = c.set(f); JStr(Rc::new(S { len, depth: 0, flat: c, parts: RefCell::new(None), atom: Cell::new(u32::MAX) })) }
    pub fn new(s: &str) -> JStr { if s.is_ascii() { JStr::flat(Flat::L(s.as_bytes().into())) } else { JStr::from16(&s.encode_utf16().collect::<Vec<_>>()) } }
    pub fn from16(v: &[u16]) -> JStr { if v.iter().all(|&c| c < 256) { JStr::flat(Flat::L(v.iter().map(|&c| c as u8).collect())) } else { JStr::flat(Flat::W(v.into())) } }
    pub fn latin(v: Vec<u8>) -> JStr { JStr::flat(Flat::L(v.into())) }
    /// Строки из одного знака Latin-1 общие: их создают чаще всего
    pub fn unit(c: u16) -> JStr { thread_local!(static ONE: [JStr; 256] = std::array::from_fn(|c| JStr::flat(Flat::L(Box::new([c as u8]))))); if c < 256 { ONE.with(|o| o[c as usize].clone()) } else { JStr::flat(Flat::W(Box::new([c]))) } }
    pub fn len(&self) -> usize { self.0.len as usize }
    pub fn is_empty(&self) -> bool { self.0.len == 0 }
    pub fn f(&self) -> &Flat {
        self.0.flat.get_or_init(|| {
            // Обход дерева склеек без рекурсии
            let (mut st, mut l, mut w): (Vec<JStr>, Vec<u8>, Option<Vec<u16>>) = (vec![], Vec::with_capacity(self.len()), None);
            let (a, b) = self.0.parts.borrow_mut().take().unwrap(); st.push(b); st.push(a);
            while let Some(s) = st.pop() {
                if let Some(f) = s.0.flat.get() { match (f, &mut w) { (Flat::L(b), None) => l.extend_from_slice(b), (Flat::L(b), Some(w)) => w.extend(b.iter().map(|&c| c as u16)), (Flat::W(b), Some(w)) => w.extend_from_slice(b), (Flat::W(b), None) => { let mut v: Vec<u16> = Vec::with_capacity(self.len()); v.extend(l.iter().map(|&c| c as u16)); v.extend_from_slice(b); w = Some(v); } } }
                else if let Some((a, b)) = &*s.0.parts.borrow() { st.push(b.clone()); st.push(a.clone()); }
            }
            let f = match w { Some(w) => Flat::W(w.into()), None => Flat::L(l.into()) }; STR_BYTES.with(|b| b.set(b.get() + size(&f))); f
        })
    }
    pub fn cat(&self, o: &JStr) -> JStr {
        if self.is_empty() { return o.clone(); } if o.is_empty() { return self.clone(); }
        let n = self.len() + o.len();
        if n < 24 { return match (self.f(), o.f()) { (Flat::L(a), Flat::L(b)) => { let mut v = Vec::with_capacity(n); v.extend_from_slice(a); v.extend_from_slice(b); JStr::latin(v) } _ => { let mut v = self.to16(); v.extend(o.to16()); JStr::from16(&v) } }; }
        let d = |s: &JStr| if s.0.flat.get().is_some() { 0 } else { s.0.depth };
        let mut depth = d(self).max(d(o)) + 1; if depth > 1500 { self.f(); o.f(); depth = 1; }
        JStr(Rc::new(S { len: n as u32, depth, flat: Default::default(), parts: RefCell::new(Some((self.clone(), o.clone()))), atom: Cell::new(u32::MAX) }))
    }
    pub fn at(&self, i: usize) -> Option<u16> { match self.f() { Flat::L(b) => b.get(i).map(|&c| c as u16), Flat::W(w) => w.get(i).copied() } }
    pub fn to16(&self) -> Vec<u16> { match self.f() { Flat::L(b) => b.iter().map(|&c| c as u16).collect(), Flat::W(w) => w.to_vec() } }
    pub fn sub(&self, a: usize, b: usize) -> JStr { let b = b.min(self.len()); if a >= b { return JStr::latin(vec![]); } if a == 0 && b == self.len() { return self.clone(); } match self.f() { Flat::L(s) => JStr::latin(s[a..b].to_vec()), Flat::W(s) => JStr::from16(&s[a..b]) } }
    pub fn s(&self) -> String { match self.f() { Flat::L(b) => b.iter().map(|&c| c as char).collect(), Flat::W(w) => String::from_utf16_lossy(w) } }
    pub fn find(&self, n: &JStr, from: usize) -> Option<usize> {
        let (l, m) = (self.len(), n.len()); if m == 0 { return Some(from.min(l)); } if m > l || from > l - m { return None; }
        match (self.f(), n.f()) {
            (Flat::L(a), Flat::L(b)) => { let c = b[0]; let mut i = from; while i <= l - m { i += a[i..=l - m].iter().position(|&x| x == c)?; if a[i..i + m] == b[..] { return Some(i); } i += 1; } None }
            (Flat::L(_), Flat::W(_)) => None,
            // Длинную строку не копируем: сайты режут так целые страницы
            (Flat::W(a), f) => { let b: std::borrow::Cow<[u16]> = match f { Flat::W(b) => (&b[..]).into(), Flat::L(b) => b.iter().map(|&c| c as u16).collect::<Vec<_>>().into() }; let c = b[0]; let mut i = from; while i <= l - m { i += a[i..=l - m].iter().position(|&x| x == c)?; if a[i..i + m] == b[..] { return Some(i); } i += 1; } None }
        }
    }
    pub fn cmp(&self, o: &JStr) -> std::cmp::Ordering { match (self.f(), o.f()) { (Flat::L(a), Flat::L(b)) => a.cmp(b), (Flat::W(a), Flat::W(b)) => a.cmp(b), _ => self.to16().cmp(&o.to16()) } }
    /// Индекс массива: каноническая запись целого 0..2^32-2
    pub fn index(&self) -> Option<u32> { if self.len() == 0 || self.len() > 10 { return None; } let Flat::L(b) = self.f() else { return None }; if b[0] == b'0' && b.len() > 1 { return None; } let mut n = 0u64; for &c in b.iter() { if !c.is_ascii_digit() { return None; } n = n * 10 + (c - b'0') as u64; } (n < u32::MAX as u64).then_some(n as u32) }
}
impl PartialEq for JStr { fn eq(&self, o: &JStr) -> bool { if Rc::ptr_eq(&self.0, &o.0) { return true; } if self.len() != o.len() { return false; } match (self.f(), o.f()) { (Flat::L(a), Flat::L(b)) => a == b, (Flat::W(a), Flat::W(b)) => a == b, _ => false } } }
impl Eq for JStr {}
impl Hash for JStr { fn hash<H: Hasher>(&self, h: &mut H) { match self.f() { Flat::L(b) => b.hash(h), Flat::W(w) => w.hash(h) } } }
impl From<&str> for JStr { fn from(s: &str) -> JStr { JStr::new(s) } }
impl From<String> for JStr { fn from(s: String) -> JStr { JStr::new(&s) } }

/// Имя свойства или переменной: номер в таблице потока (движок одной вкладки живёт в одном потоке)
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub struct Atom(pub u32);
#[derive(Default)]
struct Tab { m: Map<JStr, u32>, v: Vec<JStr> }
thread_local!(static T: RefCell<Tab> = RefCell::default());
pub fn atom(s: &str) -> Atom { atom_j(&JStr::new(s)) }
pub fn atom_j(s: &JStr) -> Atom {
    if s.0.atom.get() != u32::MAX { return Atom(s.0.atom.get()); }
    let a = T.with(|t| { let mut t = t.borrow_mut(); if let Some(&a) = t.m.get(s) { return a; } let a = t.v.len() as u32; t.v.push(s.clone()); t.m.insert(s.clone(), a); a });
    s.0.atom.set(a); Atom(a)
}
pub fn atoms() -> usize { T.with(|t| t.borrow().v.len()) }
impl Atom { pub fn j(self) -> JStr { T.with(|t| t.borrow().v[self.0 as usize].clone()) } pub fn s(self) -> String { self.j().s() } }
