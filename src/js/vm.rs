//! Виртуальная машина JavaScript: значения, объекты, сборка мусора, исполнение байткода.
//! Объекты лежат в массиве и адресуются номерами, поэтому ошибка движка не превращается в порчу памяти.
use super::{compile::*, parse, str::*};
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Gc(pub u32);
#[derive(Clone, Debug)]
pub enum Value { Undef, Null, Bool(bool), Num(f64), Str(JStr), Sym(u32), Big(Rc<super::big::B>), Obj(Gc), /// неинициализированная переменная или дыра в массиве
    Hole }
use Value::*;
pub type R<T = Value> = Result<T, Value>;
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, PartialOrd, Ord)]
pub enum Key { I(u32), A(Atom), S(u32) }
pub const W: u8 = 1; pub const EN: u8 = 2; pub const C: u8 = 4; pub const ACC: u8 = 8; pub const ALL: u8 = 7; pub const HID: u8 = 5;
#[derive(Clone, Debug)]
pub struct Slot { pub k: Key, pub f: u8, pub v: Value }
#[derive(Default)]
pub struct Props { pub v: Vec<Slot>, m: Option<Box<Map<Key, u32>>> }
impl Props {
    pub fn find(&self, k: Key) -> Option<usize> { match &self.m { Some(m) => m.get(&k).map(|&i| i as usize), None => self.v.iter().position(|s| s.k == k) } }
    pub fn add(&mut self, k: Key, f: u8, v: Value) { self.v.push(Slot { k, f, v }); let n = self.v.len(); match &mut self.m { Some(m) => { m.insert(k, n as u32 - 1); } None if n > 10 => self.m = Some(Box::new(self.v.iter().enumerate().map(|(i, s)| (s.k, i as u32)).collect())), None => {} } }
    pub fn del(&mut self, i: usize) { let last = i + 1 == self.v.len(); let k = self.v.remove(i).k; if let Some(m) = &mut self.m { if last { m.remove(&k); } else { *m = Box::new(self.v.iter().enumerate().map(|(i, s)| (s.k, i as u32)).collect()); } } }
}
pub type NFn = fn(&mut Vm, &Value, Args) -> R;
#[derive(Clone, Copy)]
pub struct Args { pub at: usize, pub n: usize }
pub struct Clos { pub p: Rc<Proto>, pub env: Value, pub home: Value, pub fields: Vec<Field>, pub lazy: bool, pub derived: bool, pub class: bool }
#[derive(Clone)]
pub struct Field { pub key: Value, pub f: Value, pub kind: u8, pub st: bool }
pub struct Nat { pub f: NFn, pub data: Vec<Value>, pub ctor: bool }
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum HKey { U, N, B(bool), D(u64), S(JStr), Y(u32), G(Rc<super::big::B>), O(Gc) }
#[derive(Default)]
pub struct MapData { pub e: Vec<Option<(Value, Value)>>, seq: Vec<u32>, next: u32, pub m: Map<HKey, u32> }
impl MapData {
    pub fn get(&self, k: &HKey) -> Option<&Value> { self.m.get(k).and_then(|&i| self.e[i as usize].as_ref()).map(|e| &e.1) }
    pub fn set(&mut self, k: Value, v: Value) { let h = k.hkey(); if let Some(&i) = self.m.get(&h) { if let Some(e) = &mut self.e[i as usize] { e.1 = v; } return; } if self.e.len() > 64 && self.m.len() * 4 < self.e.len() { self.pack(); } self.m.insert(h, self.e.len() as u32); self.e.push(Some((k, v))); self.seq.push(self.next); self.next += 1; }
    pub fn del(&mut self, k: &HKey) -> bool { match self.m.remove(k) { Some(i) => { self.e[i as usize] = None; true } None => false } }
    pub fn clear(&mut self) { self.e.clear(); self.seq.clear(); self.m.clear(); }
    /// Выбрасывает удалённые записи; обходчики помнят сквозной номер, а не место
    pub fn pack(&mut self) { let e = std::mem::take(&mut self.e); let q = std::mem::take(&mut self.seq); for (x, n) in e.into_iter().zip(q) { if let Some(x) = x { self.m.insert(x.0.hkey(), self.e.len() as u32); self.e.push(Some(x)); self.seq.push(n); } } }
    pub fn after(&self, from: u32) -> Option<(u32, Value, Value)> { let mut i = self.seq.partition_point(|&s| s < from); while i < self.e.len() { if let Some(e) = &self.e[i] { return Some((self.seq[i] + 1, e.0.clone(), e.1.clone())); } i += 1; } None }
}
#[derive(Default)]
pub struct Prom { pub st: u8, pub v: Option<Value>, pub re: Vec<React>, pub handled: bool }
#[derive(Clone)]
pub enum React { Js { ok: Value, bad: Value, res: Value, rej: Value }, Gen(Gc) }
pub enum Job { React(React, bool, Value), Then(Gc, Value, Value), Call(Value, Vec<Value>) }
pub struct Gen { fr: Option<Fr>, stack: Vec<Value>, pub state: u8, prom: Option<Gc>, asy: bool, q: VecDeque<(u8, Value, Gc)> }
pub struct IterRec { pub it: Value, pub next: Value, pub done: bool, pub arr: bool, pub i: u32, pub keys: bool, pub asy: bool }
pub struct Typed { pub buf: Gc, pub off: usize, pub len: usize, pub ty: u8 }
pub struct ReObj { pub src: JStr, pub flags: JStr, pub re: Rc<super::regex::Regex> }
pub enum Kind { Obj, Array(Vec<Value>), Fn(Box<Clos>), Native(Box<Nat>), Bound(Box<(Value, Value, Vec<Value>)>), Err, Prim(Value), Date(f64), Re(Box<ReObj>), Map(Box<MapData>), Set(Box<MapData>), Weak(Box<MapData>), Promise(Box<Prom>), Proxy(Box<(Value, Value)>), Gen(Box<Gen>), Buf(Vec<u8>), Typed(Box<Typed>), Scope(Box<(Vec<Value>, Value)>), Iter(Box<IterRec>), Acc(Box<(Value, Value)>), Node(u32), List(Box<super::bind::List>), /// обход массива, строки, Map и Set: источник, позиция, что выдавать
    It(Box<(Value, u32, u8)>) }
pub struct Obj { pub proto: Option<Gc>, pub p: Props, pub k: Kind, pub ext: bool, frozen: bool, /// длина массива закрыта от записи
    lock: bool }
pub struct Fr { code: Rc<Code>, base: usize, pc: usize, tries: Vec<(u32, u32, Value)>, }
enum Flow { Ret(Value), Yield(Value), Star(Value), Await(Value), Start }
const H: usize = 5;
/// Меньше стольких объектов мусор не собирается
const GC_MIN: usize = 50_000;

/// Таблица объектов. Адреса под неё только зарезервированы, память берётся блоками по 256 ячеек: при росте ничего не копируется, опустевшие блоки возвращаются системе
struct Heap { at: *mut Option<Obj>, on: Vec<bool> }
const BLOCK: usize = 256;
const CELL: usize = std::mem::size_of::<Option<Obj>>();
const CELLS: usize = 24 << 20;
// Блок занимает целое число страниц памяти
const _: () = assert!(BLOCK * CELL % 4096 == 0 && std::mem::align_of::<Option<Obj>>() <= 4096);
impl Heap {
    fn new() -> Heap { use windows::Win32::System::Memory::*; let at = unsafe { VirtualAlloc(None, CELLS * CELL, MEM_RESERVE, PAGE_READWRITE) } as *mut Option<Obj>; if at.is_null() { std::alloc::handle_alloc_error(std::alloc::Layout::new::<Obj>()); } Heap { at, on: vec![] } }
    fn take(&mut self, b: usize) {
        use windows::Win32::System::Memory::*; assert!(b < CELLS / BLOCK, "js heap"); if b == self.on.len() { self.on.push(false); } if self.on[b] { return; }
        // Ячейки взятого блока сразу заполняются пустыми значениями
        unsafe { let p = self.at.add(b * BLOCK); if VirtualAlloc(Some(p as _), BLOCK * CELL, MEM_COMMIT, PAGE_READWRITE).is_null() { std::alloc::handle_alloc_error(std::alloc::Layout::new::<[Obj; BLOCK]>()); } for i in 0..BLOCK { p.add(i).write(None); } } self.on[b] = true;
    }
    /// Блок пуст: все его ячейки None, поэтому терять нечего
    fn give(&mut self, b: usize) { use windows::Win32::System::Memory::*; if self.on[b] { unsafe { let _ = VirtualFree(self.at.add(b * BLOCK) as _, BLOCK * CELL, MEM_DECOMMIT); } self.on[b] = false; } }
    fn block(&mut self, b: usize) -> Option<&mut [Option<Obj>]> { self.on[b].then(|| unsafe { std::slice::from_raw_parts_mut(self.at.add(b * BLOCK), BLOCK) }) }
}
impl std::ops::Index<usize> for Heap { type Output = Option<Obj>; #[inline] fn index(&self, i: usize) -> &Option<Obj> { assert!(i < self.on.len() * BLOCK, "js heap"); unsafe { &*self.at.add(i) } } }
impl std::ops::IndexMut<usize> for Heap { #[inline] fn index_mut(&mut self, i: usize) -> &mut Option<Obj> { assert!(i < self.on.len() * BLOCK, "js heap"); unsafe { &mut *self.at.add(i) } } }
impl Drop for Heap { fn drop(&mut self) { for b in 0..self.on.len() { if let Some(s) = self.block(b) { for o in s { *o = None; } } } unsafe { let _ = windows::Win32::System::Memory::VirtualFree(self.at as _, 0, windows::Win32::System::Memory::MEM_RELEASE); } } }

#[derive(Default, Clone)]
pub struct Protos { /// async, генератор, async-генератор
    pub kinds: [Option<Gc>; 3], pub obj: Option<Gc>, pub fun: Option<Gc>, pub arr: Option<Gc>, pub str: Option<Gc>, pub num: Option<Gc>, pub boo: Option<Gc>, pub sym: Option<Gc>, pub big: Option<Gc>, pub err: Option<Gc>, pub errs: HashMap<&'static str, Gc>, pub gen: Option<Gc>, pub agen: Option<Gc>, pub iter: Option<Gc>, pub prom: Option<Gc>, pub re: Option<Gc>, pub date: Option<Gc>, pub map: Option<Gc>, pub set: Option<Gc>, pub weak: Option<Gc>, pub buf: Option<Gc>, pub typed: Vec<Gc>, pub it: Option<Gc>, pub view: Option<Gc> }
pub struct Vm {
    objs: Heap, free: Vec<u32>, live: usize, kept: usize, next_gc: usize, str_gc: usize, pub stack: Vec<Value>, temps: Vec<Gc>, nat: u32, depth: u32,
    pub global: Gc, pub lex: Map<Atom, (Value, bool)>, pub pr: Protos, pub syms: Vec<(Option<JStr>, bool)>, pub symreg: HashMap<JStr, u32>, pub jobs: VecDeque<Job>, pub keep: Vec<Value>, tpls: HashMap<usize, (Rc<Tplt>, Value)>,
    pub deadline: Option<Instant>, /// 1 — поторопить, 2 — остановить
    pub stop: Option<std::sync::Arc<std::sync::atomic::AtomicU8>>, begun: Option<Instant>, fuel: u32, pub killed: bool, /// причина остановки скриптов
    pub last: Option<(JStr, [usize; 20])>, pub why: &'static str, pub nt: Value, pub me: Gc, pub frames: Vec<(Rc<Proto>, u32)>, pub unhandled: Vec<Gc>, pub host: super::bind::Host, pub mods: super::Mods, pub wasm: super::wasm::Store, pub a: Names,
}
macro_rules! names { ($($n:ident $s:literal),*) => { pub struct Names { $(pub $n: Atom),* } impl Names { fn new() -> Names { Names { $($n: atom($s)),* } } } } }
names!(length "length", prototype "prototype", constructor "constructor", name "name", message "message", value "value", done "done", next "next", ret "return", throw "throw", then "then", get "get", set "set", to_string "toString", value_of "valueOf", index "index", input "input", groups "groups", last_index "lastIndex", raw "raw", callee "callee", stack "stack", cause "cause", empty "", pvalues "%values");
/// Известные символы: номера фиксированы
pub const S_ITER: u32 = 0; pub const S_AITER: u32 = 1; pub const S_HAS: u32 = 2; pub const S_PRIM: u32 = 3; pub const S_TAG: u32 = 4; pub const S_SPECIES: u32 = 5;
pub const SYMS: [&str; 13] = ["iterator", "asyncIterator", "hasInstance", "toPrimitive", "toStringTag", "species", "isConcatSpreadable", "unscopables", "match", "matchAll", "replace", "search", "split"];

impl Value {
    pub fn s(s: &str) -> Value { Str(JStr::new(s)) }
    pub fn obj(&self) -> Option<Gc> { if let Obj(g) = self { Some(*g) } else { None } }
    pub fn nullish(&self) -> bool { matches!(self, Undef | Null) }
    pub fn truthy(&self) -> bool { match self { Undef | Null | Hole => false, Bool(b) => *b, Num(n) => *n != 0.0 && !n.is_nan(), Str(s) => !s.is_empty(), Big(b) => !b.zero(), _ => true } }
    pub fn hkey(&self) -> HKey { match self { Undef | Hole => HKey::U, Null => HKey::N, Bool(b) => HKey::B(*b), Num(n) => HKey::D(if *n == 0.0 { 0 } else if n.is_nan() { 1 } else { n.to_bits() }), Str(s) => HKey::S(s.clone()), Sym(s) => HKey::Y(*s), Big(b) => HKey::G(b.clone()), Obj(g) => HKey::O(*g) } }
}
impl Hash for Value { fn hash<X: Hasher>(&self, h: &mut X) { self.hkey().hash(h) } }
pub fn strict_eq(a: &Value, b: &Value) -> bool { match (a, b) { (Num(a), Num(b)) => a == b, (Str(a), Str(b)) => a == b, (Obj(a), Obj(b)) => a == b, (Undef, Undef) | (Null, Null) => true, (Bool(a), Bool(b)) => a == b, (Sym(a), Sym(b)) => a == b, (Big(a), Big(b)) => a == b, _ => false } }
pub fn same_zero(a: &Value, b: &Value) -> bool { if let (Num(a), Num(b)) = (a, b) { return a == b || a.is_nan() && b.is_nan(); } strict_eq(a, b) }
pub fn same(a: &Value, b: &Value) -> bool { if let (Num(a), Num(b)) = (a, b) { return a.to_bits() == b.to_bits() || a.is_nan() && b.is_nan(); } strict_eq(a, b) }
pub fn num_str(n: f64) -> String {
    if n.is_nan() { return "NaN".into(); } if n.is_infinite() { return if n > 0.0 { "Infinity" } else { "-Infinity" }.into(); } if n == 0.0 { return "0".into(); }
    if n == n.trunc() && n.abs() < 1e15 { let mut b = [0u8; 20]; let mut i = 20; let mut x = n.abs() as u64; while x > 0 { i -= 1; b[i] = b'0' + (x % 10) as u8; x /= 10; } if n < 0.0 { i -= 1; b[i] = b'-'; } return b[i..].iter().map(|&c| c as char).collect(); }
    let s = format!("{:e}", n.abs()); let (m, e) = s.split_once('e').unwrap(); let d: String = m.chars().filter(|c| *c != '.').collect(); let e: i32 = e.parse().unwrap(); let k = d.len() as i32; let p = e + 1;
    let r = if k <= p && p <= 21 { format!("{d}{}", "0".repeat((p - k) as usize)) } else if 0 < p && p <= 21 { format!("{}.{}", &d[..p as usize], &d[p as usize..]) } else if -6 < p && p <= 0 { format!("0.{}{d}", "0".repeat((-p) as usize)) } else { let x = p - 1; format!("{}{}{}e{}{}", &d[..1], if k > 1 { "." } else { "" }, &d[1..], if x < 0 { '-' } else { '+' }, x.abs()) };
    if n < 0.0 { format!("-{r}") } else { r }
}
pub fn is_ws(c: u16) -> bool { matches!(c, 9..=13 | 32 | 0xa0 | 0xfeff | 0x2028 | 0x2029 | 0x1680 | 0x2000..=0x200a | 0x202f | 0x205f | 0x3000) }
pub fn str_num(s: &JStr) -> f64 {
    let v = s.s(); let t = v.trim_matches(|c: char| (c as u32) < 65536 && is_ws(c as u16)); if t.is_empty() { return 0.0; }
    if t.len() > 2 && t.as_bytes()[0] == b'0' { let r = match t.as_bytes()[1] { b'x' | b'X' => 16, b'o' | b'O' => 8, b'b' | b'B' => 2, _ => 0 }; if r > 0 { let mut n = 0f64; for c in t[2..].chars() { match c.to_digit(r) { Some(d) => n = n * r as f64 + d as f64, None => return f64::NAN } } return n; } }
    match t { "Infinity" | "+Infinity" => return f64::INFINITY, "-Infinity" => return f64::NEG_INFINITY, _ => {} } if !t.bytes().all(|c| c.is_ascii_digit() || matches!(c, b'.' | b'e' | b'E' | b'+' | b'-')) { return f64::NAN; } t.parse().unwrap_or(f64::NAN)
}
pub fn to_i32(n: f64) -> i32 { if n.abs() < 2147483648.0 { return n as i32; } if !n.is_finite() { return 0; } let m = n.trunc() % 4294967296.0; (if m < 0.0 { m + 4294967296.0 } else { m }) as u32 as i32 }

impl Vm {
    pub fn new(host: super::bind::Host) -> Vm {
        let mut v = Vm { objs: Heap::new(), free: vec![], live: 0, kept: 0, next_gc: GC_MIN, str_gc: 32 << 20, stack: Vec::with_capacity(1024), temps: vec![], nat: 1, depth: 0, global: Gc(0), lex: Map::default(), pr: Protos::default(), syms: SYMS.iter().map(|s| (Some(JStr::new(&format!("Symbol.{s}"))), false)).collect(), symreg: HashMap::new(), jobs: VecDeque::new(), keep: vec![], tpls: HashMap::new(), deadline: None, stop: None, last: None, begun: None, fuel: 0, killed: false, wasm: Default::default(), why: "Скрипты страницы остановлены: они работали слишком долго", nt: Undef, me: Gc(0), frames: vec![], unhandled: vec![], host, mods: Default::default(), a: Names::new() };
        super::lib::install(&mut v); super::bind::install(&mut v); v.nat = 0; v.temps.clear(); v
    }
    // ---------- Куча ----------
    pub fn alloc(&mut self, k: Kind, proto: Option<Gc>) -> Gc {
        let o = Obj { proto, p: Props::default(), k, ext: true, frozen: false, lock: false }; self.live += 1;
        let i = match self.free.pop() { Some(i) => i, None => { let n = self.objs.on.len() * BLOCK; self.free.extend((n as u32 + 1..(n + BLOCK) as u32).rev()); n as u32 } }; if !self.objs.on.get(i as usize / BLOCK).copied().unwrap_or(false) { self.objs.take(i as usize / BLOCK); } self.objs[i as usize] = Some(o); let g = Gc(i);
        if self.nat > 0 { self.temps.push(g); } g
    }
    #[inline] pub fn o(&self, g: Gc) -> &Obj { self.objs[g.0 as usize].as_ref().expect("js heap") }
    #[inline] pub fn om(&mut self, g: Gc) -> &mut Obj { self.objs[g.0 as usize].as_mut().expect("js heap") }
    pub fn objs_mut(&mut self, g: Gc) -> &mut Obj { self.om(g) }
    pub fn object(&mut self) -> Gc { let p = self.pr.obj; self.alloc(Kind::Obj, p) }
    pub fn array(&mut self, v: Vec<Value>) -> Value { let p = self.pr.arr; Obj(self.alloc(Kind::Array(v), p)) }
    /// Удерживает объект до возврата из текущей встроенной функции
    pub fn hold(&mut self, v: &Value) { if let (Obj(g), true) = (v, self.nat > 0) { self.temps.push(*g); } }
    /// Страница затихла: убрать мусор и деревья функций, которые так и не позвали
    pub fn tidy(&mut self) { if self.nat == 0 && self.depth == 0 { parse::flush(0); self.stack.shrink_to(4096); self.gc(); for b in 0..self.objs.on.len() { for o in self.objs.block(b).into_iter().flatten().flatten() { if o.p.v.capacity() > o.p.v.len() { o.p.v.shrink_to_fit(); } if let Kind::Array(a) = &mut o.k { if a.capacity() > a.len() + 4 { a.shrink_to_fit(); } } } } } }
    /// Мусора накопилось больше половины запаса: в тишине его лучше убрать заранее, чем потом посреди работы
    pub fn ripe(&self) -> bool { self.live > 100_000 && self.live > self.kept + (self.next_gc - self.kept) / 2 && self.nat == 0 && self.depth == 0 }
    pub fn gc(&mut self) {
        let mut w: Vec<Gc> = vec![self.global, self.me]; let mut strs = 0usize;
        fn v(w: &mut Vec<Gc>, x: &Value) { if let Obj(g) = x { w.push(*g); } }
        let pr = &self.pr; w.extend([pr.obj, pr.fun, pr.arr, pr.str, pr.num, pr.boo, pr.sym, pr.big, pr.err, pr.gen, pr.agen, pr.iter, pr.prom, pr.re, pr.date, pr.map, pr.set, pr.weak, pr.buf, pr.it, pr.view].iter().flatten()); w.extend(pr.kinds.iter().flatten()); w.extend(pr.errs.values()); w.extend(&pr.typed);
        w.extend(&self.temps); w.extend(&self.unhandled); for x in self.stack.iter().chain(&self.keep).chain(self.lex.values().map(|x| &x.0)).chain(self.tpls.values().map(|x| &x.1)) { v(&mut w, x); } v(&mut w, &self.nt); self.mods.trace(&mut |x| v(&mut w, x)); self.wasm.trace(&mut |x| v(&mut w, x)); self.host.trace(&mut |x| v(&mut w, x));
        fn react(w: &mut Vec<Gc>, r: &React) { match r { React::Js { ok, bad, res, rej } => for x in [ok, bad, res, rej] { v(w, x); }, React::Gen(g) => w.push(*g) } }
        for j in &self.jobs { match j { Job::React(r, _, x) => { react(&mut w, r); v(&mut w, x); } Job::Then(p, a, b) => { w.push(*p); v(&mut w, a); v(&mut w, b); } Job::Call(f, a) => { v(&mut w, f); for x in a { v(&mut w, x); } } } }
        for n in self.host.pins() { self.host.reach(n, &mut w); }
        let mut weak: Vec<Gc> = vec![];
        // Отметки лежат отдельно и плотно: живые объекты в памяти разбросаны, и половина времени уходила на ожидание их строк кэша.
        // Поэтому объект сначала заказывается у памяти, а разбирается через несколько шагов, когда уже приехал
        let mut seen = vec![0u64; self.objs.on.len() * BLOCK / 64]; let mut ring = [u32::MAX; 8]; let mut at = 0usize; let heap = self.objs.at;
        loop {
        loop {
            let g = match w.pop() {
                Some(g) => { let i = g.0 as usize; let Some(b) = seen.get_mut(i / 64) else { continue }; if *b >> (i % 64) & 1 == 1 { continue; } *b |= 1 << (i % 64); unsafe { use std::arch::x86_64::*; let p = heap.add(i) as *const i8; _mm_prefetch(p, _MM_HINT_T0); _mm_prefetch(p.add(64), _MM_HINT_T0); } at = (at + 1) % ring.len(); let old = std::mem::replace(&mut ring[at], g.0); if old == u32::MAX { continue; } Gc(old) }
                None => { let Some(x) = ring.iter_mut().find(|x| **x != u32::MAX) else { break }; Gc(std::mem::replace(x, u32::MAX)) }
            };
            // Пустая ячейка: ссылка пережила объект
            let Some(o) = self.objs[g.0 as usize].as_ref() else { seen[g.0 as usize / 64] &= !(1 << (g.0 % 64)); continue }; w.extend(o.proto); for s in &o.p.v { v(&mut w, &s.v); } strs += o.p.v.len() * 32;
            match &o.k {
                Kind::Obj | Kind::Err | Kind::Date(_) | Kind::Re(_) => {} Kind::Node(n) => { let n = *n; self.host.reach(n, &mut w); } Kind::List(l) => for n in &l.v { self.host.reach(*n, &mut w); }, Kind::It(i) => v(&mut w, &i.0), Kind::Weak(_) => weak.push(g), Kind::Buf(b) => strs += b.len(), Kind::Array(a) => { strs += a.len() * 16; for x in a { v(&mut w, x); } }
                Kind::Fn(c) => { v(&mut w, &c.env); v(&mut w, &c.home); for f in &c.fields { v(&mut w, &f.key); v(&mut w, &f.f); } } Kind::Native(n) => for x in &n.data { v(&mut w, x); }, Kind::Bound(b) => { v(&mut w, &b.0); v(&mut w, &b.1); for x in &b.2 { v(&mut w, x); } }
                Kind::Prim(x) => v(&mut w, x), Kind::Map(m) | Kind::Set(m) => { strs += m.e.len() * 64; for (a, b) in m.e.iter().flatten() { v(&mut w, a); v(&mut w, b); } }
                Kind::Promise(p) => { if let Some(x) = &p.v { v(&mut w, x); } for r in &p.re { react(&mut w, r); } } Kind::Proxy(p) | Kind::Acc(p) => { v(&mut w, &p.0); v(&mut w, &p.1); }
                Kind::Gen(g) => { for x in &g.stack { v(&mut w, x); } w.extend(g.prom); for q in &g.q { v(&mut w, &q.1); w.push(q.2); } if let Some(f) = &g.fr { for t in &f.tries { v(&mut w, &t.2); } } }
                Kind::Typed(t) => w.push(t.buf), Kind::Scope(s) => { strs += s.0.len() * 16; for x in &s.0 { v(&mut w, x); } v(&mut w, &s.1); } Kind::Iter(i) => { v(&mut w, &i.it); v(&mut w, &i.next); }
            }
        }
        // Слабые таблицы: значение живо, только пока жив ключ
        let hot = |s: &[u64], x: &Value| match x { Obj(g) => s[g.0 as usize / 64] >> (g.0 % 64) & 1 == 1, _ => true };
        for g in &weak { if let Some(Kind::Weak(m)) = self.objs[g.0 as usize].as_ref().map(|o| &o.k) { for (a, b) in m.e.iter().flatten() { if hot(&seen, a) && !hot(&seen, b) { v(&mut w, b); } } } }
        if w.is_empty() { for g in &weak { let dead: Vec<HKey> = match self.objs[g.0 as usize].as_ref().map(|o| &o.k) { Some(Kind::Weak(m)) => m.e.iter().flatten().filter(|e| !hot(&seen, &e.0)).map(|e| e.0.hkey()).collect(), _ => vec![] }; if let Some(Kind::Weak(m)) = self.objs[g.0 as usize].as_mut().map(|o| &mut o.k) { for k in dead { m.del(&k); } if m.m.len() * 2 < m.e.len() { m.pack(); } } } break; }
        }
        if self.host.page { let o = &seen; self.host.sweep(&|g| o[g.0 as usize / 64] >> (g.0 % 64) & 1 == 1); }
        let mut live = 0; let mut left = vec![0u16; self.objs.on.len()];
        for b in 0..left.len() { if let Some(l) = self.objs.block(b) { for (i, s) in l.iter_mut().enumerate() { let i = b * BLOCK + i; if seen[i / 64] >> (i % 64) & 1 == 1 { left[b] += 1; } else if s.is_some() { *s = None; } } } live += left[b] as usize; }
        // Опустевшие блоки отдаются системе, кроме небольшого запаса; новые объекты занимают сначала младшие ячейки уже взятых блоков
        self.free.clear(); let mut spare = 32; for b in 0..left.len() { if left[b] == 0 && self.objs.on[b] { if spare > 0 { spare -= 1; } else { self.objs.give(b); } } }
        for full in [false, true] { for b in (0..left.len()).rev().filter(|&b| self.objs.on[b] == full) { for i in (0..BLOCK).rev().map(|i| b * BLOCK + i) { if !full || self.objs[i].is_none() { self.free.push(i as u32); } } } }
        self.free.shrink_to(self.free.len() * 2); self.live = live; self.next_gc = (live + live.min(200_000).max(live / 2)).max(GC_MIN); self.kept = live; let held = STR_BYTES.with(|b| b.get()); self.str_gc = (held * 2).max(32 << 20);
        // Предел памяти страницы: 1 ГБ
        if live * 100 + strs + held > 1 << 30 { self.killed = true; }
    }
    /// Не пора ли остановиться: зовёт WebAssembly из своих циклов
    pub fn pause(&mut self) -> R<()> { self.fuel |= 1023; let n = self.next_gc; self.next_gc = usize::MAX; let r = self.safepoint(); self.next_gc = n; r }
    /// Вызывается в точках, где все живые значения лежат на стеке
    fn safepoint(&mut self) -> R<()> {
        self.fuel += 1;
        if self.fuel & 1023 == 0 { if let Some(s) = &self.stop { match s.load(std::sync::atomic::Ordering::Relaxed) { 0 => {} 1 => if self.begun.is_some_and(|t| t.elapsed().as_millis() > 500) { self.killed = true; }, _ => self.killed = true } } if self.deadline.is_some_and(|d| Instant::now() > d) { self.killed = true; } if self.fuel & 0xffff == 0 && memory() > 2 << 30 { self.why = "Скрипты страницы остановлены: они заняли слишком много памяти"; self.killed = true; } if STR_BYTES.with(|b| b.get()) > self.str_gc { self.gc(); } }
        if self.live > self.next_gc { self.gc(); }
        if self.killed { return Err(Undef); } Ok(())
    }
    pub fn limit(&mut self, ms: u64) { self.begun = Some(Instant::now()); self.deadline = Some(Instant::now() + Duration::from_millis(ms)); }

    // ---------- Ошибки ----------
    pub fn error(&mut self, ty: &'static str, m: &str) -> Value {
        let p = self.pr.errs.get(ty).copied(); let g = self.alloc(Kind::Err, p); let a = self.a.message; self.def(g, Key::A(a), Value::s(m)); let st = format!("{ty}: {m}{}", self.trace()); let a = self.a.stack; self.def(g, Key::A(a), Value::s(&st)); Obj(g)
    }
    pub fn trace(&self) -> String { let mut s = String::new(); for (p, pc) in self.frames.iter().rev().filter(|f| !f.0.native).take(10) { let c = p.code(); let i = c.lines.partition_point(|l| l.0 <= *pc); let l = if i > 0 { c.lines[i - 1].1 } else { p.f.line }; s += &format!("\n    at {} ({}:{l}:1)", p.f.name.map(|n| n.s()).filter(|n| !n.starts_with('%')).unwrap_or("<anonymous>".into()), p.file); } s }
    pub fn terr<T>(&mut self, m: &str) -> R<T> { Err(self.error("TypeError", m)) }
    pub fn rerr<T>(&mut self, m: &str) -> R<T> { Err(self.error("RangeError", m)) }
    /// Текст исключения для консоли
    pub fn describe(&mut self, e: &Value) -> String { if self.killed { return "Скрипт остановлен: превышен лимит времени или памяти".into(); } if let Some(g) = e.obj() { if let Ok(Str(s)) = { let a = self.a.stack; self.get(&Obj(g), Key::A(a)) } { return s.s(); } } self.to_str(e).map(|s| s.s()).unwrap_or("исключение".into()) }

    // ---------- Свойства ----------
    pub fn key(&mut self, v: &Value) -> R<Key> {
        Ok(match v { Num(n) => { let i = *n as u32; if i as f64 == *n && i != u32::MAX && !(*n == 0.0 && n.is_sign_negative()) { Key::I(i) } else if *n == 0.0 { Key::I(0) } else { Key::A(atom(&num_str(*n))) } } Str(s) => skey(s), Sym(s) => Key::S(*s), Obj(_) => { let p = self.to_prim(v, 1)?; return self.key(&p); } _ => { let s = self.to_str(v)?; skey(&s) } })
    }
    pub fn key_val(&self, k: Key) -> Value { match k { Key::I(i) => Value::s(&i.to_string()), Key::A(a) => Str(a.j()), Key::S(s) => Sym(s) } }
    pub fn def(&mut self, g: Gc, k: Key, v: Value) { self.def_f(g, k, v, HID) }
    pub fn def_f(&mut self, g: Gc, k: Key, v: Value, f: u8) {
        self.unlazy(g, k); let o = self.om(g);
        if let (Kind::Array(a), Key::I(i)) = (&mut o.k, k) { if f == ALL { let i = i as usize; if i < a.len() { a[i] = v; return; } if i == a.len() { a.push(v); return; } if i < a.len() + 100_000 { a.resize(i, Hole); a.push(v); return; } } else if (i as usize) < a.len() { a[i as usize] = Hole; } }
        match o.p.find(k) { Some(i) => { let s = &mut o.p.v[i]; s.v = v; s.f = f; } None => o.p.add(k, f, v) }
    }
    pub fn accessor(&mut self, g: Gc, k: Key, get: Option<Value>, set: Option<Value>, f: u8) {
        self.unlazy(g, k); let old = self.o(g).p.find(k).map(|i| self.o(g).p.v[i].clone()).filter(|s| s.f & ACC != 0).and_then(|s| s.v.obj());
        if let Some(a) = old { if let Kind::Acc(p) = &mut self.om(a).k { if let Some(x) = get { p.0 = x; } if let Some(x) = set { p.1 = x; } } if let Some(i) = self.o(g).p.find(k) { self.om(g).p.v[i].f = f & !W | ACC; } return; }
        let a = self.alloc(Kind::Acc(Box::new((get.unwrap_or(Undef), set.unwrap_or(Undef)))), None); self.def_f(g, k, Obj(a), f & !W | ACC);
    }
    /// name, length и prototype функций создаются при первом обращении
    fn unlazy(&mut self, g: Gc, k: Key) { if let Kind::Fn(c) = &self.o(g).k { if c.lazy && (matches!(k, Key::A(a) if a == self.a.prototype || a == self.a.name || a == self.a.length)) { self.unlazy_all(g); } } }
    fn unlazy_all(&mut self, g: Gc) {
        let Kind::Fn(c) = &mut self.om(g).k else { return }; if !c.lazy { return; } c.lazy = false; let p = c.p.clone(); let cl = c.class; let f = &p.f;
        let n = f.name.map(|n| n.j()).unwrap_or(JStr::latin(vec![])); let n = if n.at(0) == Some(37) { JStr::new("default") } else { n };
        let (l, nm, pt) = (self.a.length, self.a.name, self.a.prototype); self.def_f(g, Key::A(l), Num(f.len as f64), C); self.def_f(g, Key::A(nm), Str(n), C);
        if f.gen { let pp = if f.asy { self.pr.agen } else { self.pr.gen }; let o = self.alloc(Kind::Obj, pp); self.def_f(g, Key::A(pt), Obj(o), W); }
        else if !f.arrow && !f.asy && !f.method && !cl { let o = self.object(); let c = self.a.constructor; self.def(o, Key::A(c), Obj(g)); self.def_f(g, Key::A(pt), Obj(o), W); }
    }
    pub fn own(&mut self, g: Gc, k: Key) -> R<Option<Slot>> {
        self.unlazy(g, k); let o = self.o(g);
        match (&o.k, k) {
            (Kind::Array(a), Key::I(i)) => if let Some(v) = a.get(i as usize) { if !matches!(v, Hole) { return Ok(Some(Slot { k, f: if o.frozen { EN } else { ALL }, v: v.clone() })); } },
            (Kind::Array(a), Key::A(n)) if n == self.a.length => return Ok(Some(Slot { k, f: if o.frozen || o.lock { 0 } else { W }, v: Num(a.len() as f64) })),
            (Kind::Prim(Str(s)), Key::I(i)) => if let Some(c) = s.at(i as usize) { return Ok(Some(Slot { k, f: EN, v: Str(JStr::unit(c)) })); },
            (Kind::Prim(Str(s)), Key::A(n)) if n == self.a.length => return Ok(Some(Slot { k, f: 0, v: Num(s.len() as f64) })),
            (Kind::Typed(_), Key::I(i)) => return Ok(super::lib::typed_get(self, g, i as usize).map(|v| Slot { k, f: ALL, v })),
            (Kind::List(_), Key::I(i)) => return Ok(super::bind::item(self, g, i as usize).map(|v| Slot { k, f: EN | C, v })),
            (Kind::List(_), Key::A(a)) if a != self.a.length => { if let Some(v) = super::bind::item_named(self, g, a) { return Ok(Some(Slot { k, f: C, v })); } return Ok(self.o(g).p.find(k).map(|i| self.o(g).p.v[i].clone())); }
            (Kind::Proxy(p), _) if !matches!(k, Key::S(s) if self.syms[s as usize].1) => { let (t, h) = (p.0.clone(), p.1.clone()); let f = self.trap(&h, "getOwnPropertyDescriptor")?; let tg = t.obj().unwrap(); if f.nullish() { return self.own(tg, k); } let kv = self.key_val(k); let d = self.call(&f, h, &[t, kv])?; let Some(d) = d.obj() else { return Ok(None) }; let (f, v, gt, st) = super::lib::read_desc(self, d)?; let fl = f.0; if gt.is_some() || st.is_some() { let a = self.alloc(Kind::Acc(Box::new((gt.unwrap_or(Undef), st.unwrap_or(Undef)))), None); return Ok(Some(Slot { k, f: fl & !W | ACC, v: Obj(a) })); } return Ok(Some(Slot { k, f: fl, v: v.unwrap_or(Undef) })); }
            _ => {}
        }
        Ok(o.p.find(k).map(|i| o.p.v[i].clone()))
    }
    pub fn trap(&mut self, h: &Value, n: &str) -> R { if h.nullish() { return self.terr(&format!("Cannot perform '{n}' on a proxy that has been revoked")); } self.get(h, Key::A(atom(n))) }
    pub fn proto_of(&mut self, g: Gc) -> R<Option<Gc>> { if let Kind::Proxy(p) = &self.o(g).k { let (t, h) = (p.0.clone(), p.1.clone()); let f = self.trap(&h, "getPrototypeOf")?; if f.nullish() { return self.proto_of(t.obj().unwrap()); } return Ok(self.call(&f, h, &[t])?.obj()); } Ok(self.o(g).proto) }
    fn base_proto(&mut self, v: &Value) -> Option<Gc> { match v { Str(_) => self.pr.str, Num(_) => self.pr.num, Bool(_) => self.pr.boo, Sym(_) => self.pr.sym, Big(_) => self.pr.big, _ => None } }
    #[inline] pub fn get(&mut self, v: &Value, k: Key) -> R { let r = self.get0(v, k)?; if self.nat > 0 { if let Obj(g) = r { self.temps.push(g); } } Ok(r) }
    fn get0(&mut self, v: &Value, k: Key) -> R {
        let mut g = match v {
            Obj(g) => *g,
            Str(s) => { match k { Key::I(i) => return Ok(s.at(i as usize).map(|c| Str(JStr::unit(c))).unwrap_or(Undef)), Key::A(a) if a == self.a.length => return Ok(Num(s.len() as f64)), _ => {} } self.pr.str.unwrap() }
            Undef | Null | Hole => { let n = if let Null = v { "null" } else { "undefined" }; let ks = match k { Key::S(s) => self.syms[s as usize].0.clone().map(|s| s.s()).unwrap_or_default(), k => { let v = self.key_val(k); self.to_str(&v)?.s() } }; return self.terr(&format!("Cannot read properties of {n} (reading '{ks}')")); }
            v => match self.base_proto(v) { Some(g) => g, None => return Ok(Undef) },
        };
        let mut guard = 0;
        loop {
            let o = self.o(g);
            match &o.k {
                Kind::Obj | Kind::Node(_) | Kind::Native(_) => {}
                Kind::Array(a) => match k { Key::I(i) => if let Some(x) = a.get(i as usize) { if !matches!(x, Hole) { return Ok(x.clone()); } }, Key::A(n) if n == self.a.length => return Ok(Num(a.len() as f64)), _ => {} },
                Kind::Proxy(p) => { let (t, h) = (p.0.clone(), p.1.clone()); if matches!(k, Key::S(s) if self.syms[s as usize].1) { return Ok(Undef); } let f = self.trap(&h, "get")?; if f.nullish() { let Obj(tg) = t else { return Ok(Undef) }; if let Some(s) = self.own(tg, k)? { return self.slot_get(&s, v); } match self.proto_of(tg)? { Some(p) => { g = p; continue; } None => return Ok(Undef) } } let kv = self.key_val(k); return self.call(&f, h, &[t, kv, v.clone()]); }
                _ => { if let Some(s) = self.own(g, k)? { return self.slot_get(&s, v); } if let (Kind::Typed(_), Key::I(_)) = (&self.o(g).k, k) { return Ok(Undef); } match self.o(g).proto { Some(p) => { g = p; continue; } None => return Ok(Undef) } }
            }
            if let Some(i) = o.p.find(k) { let s = &o.p.v[i]; if s.f & ACC == 0 { return Ok(s.v.clone()); } let s = s.clone(); return self.slot_get(&s, v); }
            match o.proto { Some(p) => g = p, None => { if let (Obj(f), Key::A(a)) = (v, k) { if let Kind::Node(n) = self.o(*f).k { return super::bind::field(self, n, a); } } return Ok(Undef); } } guard += 1; if guard > 100_000 { return self.rerr("Prototype chain too long"); }
        }
    }
    pub fn slot_get(&mut self, s: &Slot, this: &Value) -> R { if s.f & ACC == 0 { return Ok(s.v.clone()); } let Kind::Acc(p) = &self.o(s.v.obj().unwrap()).k else { return Ok(Undef) }; let f = p.0.clone(); if let Undef = f { return Ok(Undef); } self.call(&f, this.clone(), &[]) }
    pub fn get_s(&mut self, v: &Value, n: &str) -> R { self.get(v, Key::A(atom(n))) }
    pub fn has(&mut self, g: Gc, k: Key) -> R<bool> { let mut g = g; loop { if let Kind::Proxy(p) = &self.o(g).k { let (t, h) = (p.0.clone(), p.1.clone()); let f = self.trap(&h, "has")?; if f.nullish() { g = t.obj().unwrap(); continue; } let kv = self.key_val(k); return Ok(self.call(&f, h, &[t, kv])?.truthy()); } if self.own(g, k)?.is_some() { return Ok(true); } match self.o(g).proto { Some(p) => g = p, None => return Ok(false) } } }
    pub fn put(&mut self, t: &Value, k: Key, v: Value) -> R<bool> { let r = t.clone(); self.put_r(t, k, v, &r) }
    /// Присваивание с учётом сеттеров и прототипов. false — свойство защищено от записи
    pub fn put_r(&mut self, t: &Value, k: Key, v: Value, recv: &Value) -> R<bool> {
        let g0 = match t { Obj(g) => *g, Undef | Null | Hole => { let n = if let Null = t { "null" } else { "undefined" }; let kv = self.key_val(k); let s = if let Sym(_) = kv { "symbol".into() } else { self.to_str(&kv)?.s() }; return self.terr(&format!("Cannot set properties of {n} (setting '{s}')")); } v => match self.base_proto(v) { Some(g) => g, None => return Ok(false) } };
        let mut g = g0; let direct = recv.obj() == Some(g0);
        loop {
            // Быстрый путь: обычное собственное свойство
            if g == g0 && direct { let len = self.a.length; let o = self.om(g); if !o.frozen { if let (Kind::Array(a), Key::I(i)) = (&mut o.k, k) { if let Some(x) = a.get_mut(i as usize) { if !matches!(x, Hole) { *x = v; return Ok(true); } } } if !matches!(o.k, Kind::Proxy(_) | Kind::Typed(_)) && !matches!((&o.k, k), (Kind::Array(_), Key::A(a)) if a == len) { if let Some(i) = o.p.find(k) { let s = &mut o.p.v[i]; if s.f & (ACC | W) == W { s.v = v; return Ok(true); } } } } }
            if let Kind::Proxy(p) = &self.o(g).k { let (pt, h) = (p.0.clone(), p.1.clone()); let f = self.trap(&h, "set")?; if f.nullish() { let r = if recv.obj() == Some(g) { pt.clone() } else { recv.clone() }; return self.put_r(&pt, k, v, &r); } let kv = self.key_val(k); return Ok(self.call(&f, h, &[pt, kv, v, recv.clone()])?.truthy()); }
            if let (Kind::Typed(_), Key::I(i)) = (&self.o(g).k, k) { super::lib::typed_put(self, g, i as usize, &v)?; return Ok(true); }
            if let Some(s) = self.own(g, k)? {
                if s.f & ACC != 0 { let Kind::Acc(p) = &self.o(s.v.obj().unwrap()).k else { return Ok(false) }; let f = p.1.clone(); if let Undef = f { return Ok(false); } self.call(&f, recv.clone(), &[v])?; return Ok(true); }
                if s.f & W == 0 { return Ok(false); } if g == g0 && direct { if let (Kind::Array(_), Key::A(a)) = (&self.o(g).k, k) { if a == self.a.length { let n = self.to_num(&v)?; if n < 0.0 || n != n.trunc() || n > 4294967295.0 { return self.rerr("Invalid array length"); } return self.set_len(g, n as usize); } } self.def_f(g, k, v, s.f); return Ok(true); } break;
            }
            match self.o(g).proto { Some(p) => g = p, None => break }
        }
        let Some(r) = recv.obj() else { return Ok(false) };
        // Получатель — прокси (Reflect.set внутри ловушки set): свойство определяется у его цели
        if let Kind::Proxy(_) = self.o(r).k { let old = self.own(r, k)?; if old.as_ref().is_some_and(|s| s.f & ACC != 0 || s.f & W == 0) { return Ok(false); } let d = self.object(); let n = self.keep.len(); self.keep.push(Obj(d)); self.keep.push(v.clone()); self.set_s(d, "value", v); if old.is_none() { for n in ["writable", "enumerable", "configurable"] { self.set_s(d, n, Bool(true)); } } let x = super::lib::define(self, r, k, d); self.keep.truncate(n); return x; }
        if !direct { if let Some(s) = self.own(r, k)? { if s.f & ACC != 0 || s.f & W == 0 { return Ok(false); } self.def_f(r, k, v, s.f); return Ok(true); } }
        if !self.o(r).ext { return Ok(false); } self.def_f(r, k, v, ALL); Ok(true)
    }
    pub fn set_len(&mut self, g: Gc, n: usize) -> R<bool> { if n > 50_000_000 { return self.rerr("Invalid array length"); } if let Kind::Array(a) = &mut self.om(g).k { a.resize(n, Hole); } Ok(true) }
    /// Запись, как в строгом режиме
    pub fn set(&mut self, t: &Value, k: Key, v: Value) -> R<()> { if !self.put(t, k, v)? && t.obj().is_some() { let kv = self.key_val(k); let s = if let Sym(_) = kv { "symbol".into() } else { self.to_str(&kv)?.s() }; return self.terr(&format!("Cannot assign to read only property '{s}' of object")); } Ok(()) }
    pub fn set_s(&mut self, t: Gc, n: &str, v: Value) { self.def_f(t, skey(&JStr::new(n)), v, ALL) }
    pub fn delete(&mut self, g: Gc, k: Key) -> R<bool> {
        if let Kind::Proxy(p) = &self.o(g).k { let (t, h) = (p.0.clone(), p.1.clone()); let f = self.trap(&h, "deleteProperty")?; if f.nullish() { return self.delete(t.obj().unwrap(), k); } let kv = self.key_val(k); return Ok(self.call(&f, h, &[t, kv])?.truthy()); }
        let Some(s) = self.own(g, k)? else { return Ok(true) }; if s.f & C == 0 { return Ok(false); }
        let o = self.om(g); if let (Kind::Array(a), Key::I(i)) = (&mut o.k, k) { if let Some(x) = a.get_mut(i as usize) { *x = Hole; } } if let Some(i) = o.p.find(k) { o.p.del(i); } Ok(true)
    }
    /// Собственные ключи: сначала индексы по возрастанию, затем строки, затем символы
    pub fn keys(&mut self, g: Gc) -> R<Vec<Key>> {
        self.unlazy_all(g); let mut v: Vec<Key> = vec![]; if let Kind::List(_) = self.o(g).k { v.extend((0..super::bind::items(self, g) as u32).map(Key::I)); } let o = self.o(g);
        match &o.k { Kind::Array(a) => { v.extend(a.iter().enumerate().filter(|x| !matches!(x.1, Hole)).map(|x| Key::I(x.0 as u32))); } Kind::Prim(Str(s)) => v.extend((0..s.len() as u32).map(Key::I)), Kind::Typed(t) => v.extend((0..t.len as u32).map(Key::I)), Kind::Proxy(p) => { let (t, h) = (p.0.clone(), p.1.clone()); let f = self.trap(&h, "ownKeys")?; if f.nullish() { return self.keys(t.obj().unwrap()); } let r = self.call(&f, h, &[t])?; let l = self.list(&r)?; let mut o = vec![]; for x in l { o.push(self.key(&x)?); } return Ok(o); } _ => {} }
        let n = v.len(); v.extend(o.p.v.iter().filter(|s| matches!(s.k, Key::I(_))).map(|s| s.k)); if v.len() > n { v.sort(); } if matches!(o.k, Kind::Array(_) | Kind::Prim(Str(_))) { v.push(Key::A(self.a.length)); }
        v.extend(o.p.v.iter().filter(|s| matches!(s.k, Key::A(_))).map(|s| s.k)); v.extend(o.p.v.iter().filter(|s| matches!(s.k, Key::S(y) if !self.syms[y as usize].1)).map(|s| s.k)); Ok(v)
    }
    pub fn freeze(&mut self, g: Gc, hard: bool) { self.unlazy_all(g); let o = self.om(g); o.ext = false; if hard && matches!(o.k, Kind::Array(_)) { o.frozen = true; } for s in &mut o.p.v { s.f &= !C; if hard && s.f & ACC == 0 { s.f &= !W; } } }
    pub fn freeze_len(&mut self, g: Gc) { let o = self.om(g); o.ext = false; o.lock = true; }
    pub fn is_frozen_arr(&self, g: Gc) -> bool { self.o(g).frozen }

    // ---------- Преобразования ----------
    pub fn to_prim(&mut self, v: &Value, hint: u8) -> R {
        let Obj(_) = v else { return Ok(v.clone()) }; self.hold_stack(v)?;
        let r = (|| { let f = self.get(v, Key::S(S_PRIM))?; if !f.nullish() { let h = Value::s(["default", "string", "number"][hint as usize]); let r = self.call(&f, v.clone(), &[h])?; if r.obj().is_none() { return Ok(r); } return self.terr("Cannot convert object to primitive value"); }
            let (a, b) = (self.a.to_string, self.a.value_of); for n in if hint == 1 { [a, b] } else { [b, a] } { let f = self.get(v, Key::A(n))?; if self.callable(&f) { let r = self.call(&f, v.clone(), &[])?; if r.obj().is_none() { return Ok(r); } } } self.terr("Cannot convert object to primitive value") })();
        self.stack.pop(); r
    }
    fn hold_stack(&mut self, v: &Value) -> R<()> { self.stack.push(v.clone()); Ok(()) }
    pub fn to_num(&mut self, v: &Value) -> R<f64> { Ok(match v { Num(n) => *n, Undef | Hole => f64::NAN, Null => 0.0, Bool(b) => *b as u8 as f64, Str(s) => str_num(s), Sym(_) => return self.terr("Cannot convert a Symbol value to a number"), Big(_) => return self.terr("Cannot convert a BigInt value to a number"), Obj(_) => { let p = self.to_prim(v, 2)?; return self.to_num(&p); } }) }
    pub fn to_int(&mut self, v: &Value) -> R<f64> { let n = self.to_num(v)?; Ok(if n.is_nan() { 0.0 } else { n.trunc() + 0.0 }) }
    pub fn to_str(&mut self, v: &Value) -> R<JStr> { Ok(match v { Str(s) => s.clone(), Num(n) => { let i = *n as i32; if i as f64 == *n && (0..10).contains(&i) { JStr::unit(48 + i as u16) } else { JStr::new(&num_str(*n)) } } Undef | Hole => "undefined".into(), Null => "null".into(), Bool(b) => if *b { "true" } else { "false" }.into(), Big(b) => b.to_string().into(), Sym(_) => return self.terr("Cannot convert a Symbol value to a string"), Obj(_) => { let p = self.to_prim(v, 1)?; return self.to_str(&p); } }) }
    pub fn string(&mut self, v: &Value) -> R<String> { Ok(self.to_str(v)?.s()) }
    pub fn to_obj(&mut self, v: &Value) -> R<Gc> { Ok(match v { Obj(g) => *g, Undef | Null | Hole => return self.terr("Cannot convert undefined or null to object"), v => { let p = self.base_proto(v); self.alloc(Kind::Prim(v.clone()), p) } }) }
    pub fn callable(&self, v: &Value) -> bool { match v { Obj(g) => match &self.o(*g).k { Kind::Fn(_) | Kind::Native(_) | Kind::Bound(_) => true, Kind::Proxy(p) => self.callable(&p.0), _ => false }, _ => false } }
    pub fn is_ctor(&self, v: &Value) -> bool { match v { Obj(g) => match &self.o(*g).k { Kind::Fn(c) => c.class || !(c.p.f.arrow || c.p.f.method || c.p.f.asy || c.p.f.gen), Kind::Native(n) => n.ctor, Kind::Bound(b) => self.is_ctor(&b.0), Kind::Proxy(p) => self.is_ctor(&p.0), _ => false }, _ => false } }
    pub fn type_of(&self, v: &Value) -> &'static str { match v { Undef | Hole => "undefined", Null => "object", Bool(_) => "boolean", Num(_) => "number", Str(_) => "string", Sym(_) => "symbol", Big(_) => "bigint", Obj(_) => if self.callable(v) { "function" } else { "object" } } }
    pub fn is_array(&self, v: &Value) -> bool { match v { Obj(g) => match &self.o(*g).k { Kind::Array(_) => true, Kind::Proxy(p) => self.is_array(&p.0), _ => false }, _ => false } }
    pub fn len_of(&mut self, v: &Value) -> R<usize> { if let Obj(g) = v { if let Kind::Array(a) = &self.o(*g).k { return Ok(a.len()); } } let a = self.a.length; let n = self.get(v, Key::A(a))?; let n = self.to_int(&n)?; Ok(n.clamp(0.0, 9007199254740991.0) as usize) }
    /// Элементы любого итерируемого объекта
    pub fn list(&mut self, v: &Value) -> R<Vec<Value>> {
        if let Obj(g) = v { if let Kind::Array(a) = &self.o(*g).k { if self.plain_iter() { return Ok(a.iter().map(|x| if let Hole = x { Undef } else { x.clone() }).collect()); } } }
        let it = self.iter(v, false)?; let mut o = vec![]; while let Some(x) = self.step(it)? { if self.nat > 0 { self.hold(&x); } o.push(x); if o.len() > 20_000_000 { return self.rerr("Too many elements"); } } Ok(o)
    }
    pub fn eq(&mut self, a: &Value, b: &Value) -> R<bool> {
        Ok(match (a, b) { (Undef | Null, Undef | Null) => true, (Undef | Null, _) | (_, Undef | Null) => false, (Num(_), Str(s)) => strict_eq(a, &Num(str_num(s))), (Str(s), Num(_)) => strict_eq(&Num(str_num(s)), b), (Bool(x), _) if !matches!(b, Bool(_)) => return self.eq(&Num(*x as u8 as f64), b), (_, Bool(x)) if !matches!(a, Bool(_)) => return self.eq(a, &Num(*x as u8 as f64)), (Obj(_), Obj(_)) => strict_eq(a, b), (Obj(_), _) => { let p = self.to_prim(a, 0)?; return self.eq(&p, b); } (_, Obj(_)) => { let p = self.to_prim(b, 0)?; return self.eq(a, &p); } (Big(x), Num(n)) | (Num(n), Big(x)) => x.to_f() == *n, (Big(x), Str(s)) | (Str(s), Big(x)) => super::big::B::parse(&s.s()).is_some_and(|y| y == **x), _ => strict_eq(a, b) })
    }
    pub fn instance_of(&mut self, v: &Value, c: &Value) -> R<bool> {
        if c.obj().is_none() { return self.terr("Right-hand side of 'instanceof' is not an object"); } let h = self.get(c, Key::S(S_HAS))?; if !h.nullish() { return Ok(self.call(&h, c.clone(), &[v.clone()])?.truthy()); } self.has_instance(v, c)
    }
    pub fn has_instance(&mut self, v: &Value, c: &Value) -> R<bool> {
        if !self.callable(c) { return self.terr("Right-hand side of 'instanceof' is not callable"); } if let Kind::Bound(b) = &self.o(c.obj().unwrap()).k { let f = b.0.clone(); return self.instance_of(v, &f); } let Obj(mut g) = *v else { return Ok(false) };
        let a = self.a.prototype; let Obj(p) = self.get(c, Key::A(a))? else { return self.terr("Function has non-object prototype in instanceof check") }; while let Some(x) = self.proto_of(g)? { if x == p { return Ok(true); } g = x; } Ok(false)
    }

    // ---------- Вызовы ----------
    pub fn arg(&self, a: Args, i: usize) -> Value { if i < a.n { self.stack[a.at + i].clone() } else { Undef } }
    pub fn argv(&self, a: Args) -> Vec<Value> { self.stack[a.at..a.at + a.n].to_vec() }
    pub fn native(&mut self, name: &str, len: u32, f: NFn, ctor: bool) -> Gc { let p = self.pr.fun; let g = self.alloc(Kind::Native(Box::new(Nat { f, data: vec![], ctor })), p); let (l, n) = (self.a.length, self.a.name); self.def_f(g, Key::A(l), Num(len as f64), C); self.def_f(g, Key::A(n), Value::s(name), C); g }
    pub fn bound(&mut self, f: NFn, data: Vec<Value>) -> Value { let g = self.native("", 1, f, false); if let Kind::Native(n) = &mut self.om(g).k { n.data = data; } Obj(g) }
    pub fn data(&self, i: usize) -> Value { if let Kind::Native(n) = &self.o(self.me).k { n.data.get(i).cloned().unwrap_or(Undef) } else { Undef } }
    pub fn set_data(&mut self, i: usize, v: Value) { let m = self.me; if let Kind::Native(n) = &mut self.om(m).k { n.data[i] = v; } }
    pub fn call(&mut self, f: &Value, this: Value, args: &[Value]) -> R { let at = self.stack.len(); self.stack.push(this); self.stack.push(f.clone()); self.stack.extend_from_slice(args); let r = self.invoke(at, args.len(), Undef)?; self.hold(&r); Ok(r) }
    pub fn construct(&mut self, f: &Value, args: &[Value], nt: Option<Value>) -> R { let at = self.stack.len(); self.stack.push(Undef); self.stack.push(f.clone()); self.stack.extend_from_slice(args); let r = self.invoke_new(at, args.len(), nt.unwrap_or(f.clone()))?; self.hold(&r); Ok(r) }
    pub fn method(&mut self, o: &Value, n: &str, args: &[Value]) -> R { let f = self.get_s(o, n)?; if !self.callable(&f) { return self.terr(&format!("{n} is not a function")); } self.call(&f, o.clone(), args) }
    /// Стек: [at]=this, [at+1]=функция, дальше n аргументов. После вызова стек укорочен до at
    fn invoke(&mut self, at: usize, n: usize, nt: Value) -> R { let r = self.invoke0(at, n, nt); self.stack.truncate(at); r }
    fn invoke0(&mut self, at: usize, n: usize, nt: Value) -> R {
        let Obj(g) = self.stack[at + 1] else { return self.not_fn(at) };
        self.safepoint()?; if self.depth > 2500 { return self.rerr("Maximum call stack size exceeded"); }
        match &self.o(g).k {
            Kind::Fn(c) => { if c.class && matches!(nt, Undef) { let nm = c.p.f.name.map(|n| n.s()).unwrap_or_default(); return self.terr(&format!("Class constructor {nm} cannot be invoked without 'new'")); } let (p, env) = (c.p.clone(), c.env.clone()); self.enter(p, env, at, n, nt) }
            Kind::Native(nf) => { let f = nf.f; let this = self.stack[at].clone(); let (me, ont, tl) = (self.me, std::mem::replace(&mut self.nt, nt), self.temps.len()); self.temps.push(me); self.me = g; self.nat += 1; self.depth += 1; let ns = std::mem::replace(&mut self.nat, 1); let r = f(self, &this, Args { at: at + 2, n }); self.nat = ns - 1; self.depth -= 1; self.me = me; self.nt = ont; self.temps.truncate(tl); r }
            Kind::Bound(b) => { let (f, t, a) = (b.0.clone(), b.1.clone(), b.2.clone()); self.stack[at + 1] = f; self.stack[at] = t; let m = a.len(); self.stack.splice(at + 2..at + 2, a); self.depth += 1; let r = self.invoke0(at, n + m, nt); self.depth -= 1; r }
            Kind::Proxy(p) => { let (t, h) = (p.0.clone(), p.1.clone()); let f = self.trap(&h, "apply")?; if f.nullish() { self.stack[at + 1] = t; return self.invoke0(at, n, nt); } let a = self.argv(Args { at: at + 2, n }); let a = self.array(a); let this = self.stack[at].clone(); self.stack.push(a.clone()); self.call(&f, h, &[t, this, a]) }
            _ => self.not_fn(at),
        }
    }
    fn not_fn(&mut self, at: usize) -> R {
        // Имя вызываемого берётся из байткода перед вызовом
        let mut nm = String::new(); if let Some((p, pc)) = self.frames.last() { let c = p.code(); let (mut i, mut d) = (*pc as usize, 0); while i > 0 && d < 60 { i -= 1; d += 1; if let Op::GetM(a) | Op::Glob(a) = c.ops[i] { nm = a.s(); break; } } }
        let v = self.stack[at + 1].clone(); let what = if nm.is_empty() { self.type_of(&v).to_string() } else { nm }; self.terr(&format!("{what} is not a function"))
    }
    fn invoke_new(&mut self, at: usize, n: usize, nt: Value) -> R { let r = self.new0(at, n, nt); self.stack.truncate(at); r }
    fn new0(&mut self, at: usize, n: usize, nt: Value) -> R {
        let f = self.stack[at + 1].clone(); if !self.is_ctor(&f) { let v = self.type_of(&f); let nm = if let Obj(_) = f { let a = self.a.name; self.get(&f, Key::A(a))? } else { Undef }; let nm = if let Str(s) = nm { s.s() } else { v.into() }; return self.terr(&format!("{nm} is not a constructor")); }
        let g = f.obj().unwrap();
        match &self.o(g).k {
            Kind::Bound(b) => { let (f2, a) = (b.0.clone(), b.2.clone()); self.stack[at + 1] = f2.clone(); let m = a.len(); self.stack.splice(at + 2..at + 2, a); let nt = if strict_eq(&nt, &f) { f2 } else { nt }; self.new0(at, n + m, nt) }
            Kind::Proxy(p) => { let (t, h) = (p.0.clone(), p.1.clone()); let tr = self.trap(&h, "construct")?; if tr.nullish() { self.stack[at + 1] = t.clone(); let nt = if strict_eq(&nt, &f) { t } else { nt }; return self.new0(at, n, nt); } let a = self.argv(Args { at: at + 2, n }); let a = self.array(a); self.stack.push(a.clone()); self.call(&tr, h, &[t, a, nt]) }
            Kind::Fn(c) if c.derived => { self.stack[at] = Hole; let r = self.invoke0(at, n, nt)?; Ok(r) }
            Kind::Fn(c) => { let has = !c.fields.is_empty(); let a = self.a.prototype; let p = self.get(&nt, Key::A(a))?.obj().or(self.pr.obj); let o = Obj(self.alloc(Kind::Obj, p)); self.stack[at] = o.clone(); if has { self.run_fields(&o, g)?; } let r = self.invoke0(at, n, nt)?; Ok(if r.obj().is_some() { r } else { self.stack[at].clone() }) }
            _ => self.invoke0(at, n, nt),
        }
    }
    /// Прототип для объекта, который создаёт встроенный конструктор: учитывает наследование через class
    pub fn nt_proto(&mut self, d: Option<Gc>) -> R<Option<Gc>> { let nt = self.nt.clone(); if nt.obj().is_none() || nt.obj() == Some(self.me) { return Ok(d); } let a = self.a.prototype; Ok(self.get(&nt, Key::A(a))?.obj().or(d)) }
    fn run_fields(&mut self, this: &Value, g: Gc) -> R<()> {
        let Kind::Fn(c) = &self.o(g).k else { return Ok(()) }; let v: Vec<Field> = c.fields.iter().filter(|f| !f.st).cloned().collect();
        for pass in 0..2 { for f in &v { if (f.kind < 3) != (pass == 0) { continue; } self.field(this, f)?; } } Ok(())
    }
    fn field(&mut self, this: &Value, f: &Field) -> R<()> {
        let g = this.obj().unwrap(); if f.kind == 4 { self.call(&f.f, this.clone(), &[])?; return Ok(()); }
        let k = self.key(&f.key)?; match f.kind { 0 => { let x = f.f.clone(); self.def_f(g, k, x, 0); } 1 => self.accessor(g, k, Some(f.f.clone()), None, C), 2 => self.accessor(g, k, None, Some(f.f.clone()), C), _ => { let v = if let Undef = f.f { Undef } else { self.call(&f.f, this.clone(), &[])? }; if let Kind::Proxy(_) = self.o(g).k { self.put(this, k, v)?; } else { self.def_f(g, k, v, ALL); } } } Ok(())
    }
    fn enter(&mut self, p: Rc<Proto>, env: Value, at: usize, n: usize, nt: Value) -> R {
        let code = p.code(); let base = self.stack.len(); let mut this = self.stack[at].clone();
        if p.f.ctor == 3 { // подразумеваемый конструктор наследника: super(...args)
            let f = self.stack[at + 1].clone(); let sup = self.proto_of(f.obj().unwrap())?.map(Obj).unwrap_or(Undef); let a = self.argv(Args { at: at + 2, n }); let r = self.construct(&sup, &a, Some(nt))?; self.stack.push(r.clone()); self.run_fields(&r, f.obj().unwrap())?; return Ok(r); }
        if !p.f.strict && !p.f.arrow { this = match this { Undef | Null => Obj(self.global), t @ (Obj(_) | Hole) => t, t => Obj(self.to_obj(&t)?) }; }
        self.stack.reserve(H + code.nloc as usize + 8); let f = self.stack[at + 1].clone(); self.stack.push(env); self.stack.push(f); self.stack.push(this); self.stack.push(nt); self.stack.push(Undef);
        if code.args { let a = self.argv(Args { at: at + 2, n }); let v = self.array(a); self.stack[base + 4] = v; }
        let np = p.f.np as usize; for i in 0..np { if i >= n { self.stack.push(Undef); continue; } match &self.stack[at + 2 + i] { Num(x) => { let x = *x; self.stack.push(Num(x)); } Obj(x) => { let x = *x; self.stack.push(Obj(x)); } v => { let v = v.clone(); self.stack.push(v); } } } self.stack.resize(base + H + code.nloc as usize, Undef);
        let mut fr = Fr { code, base, pc: 0, tries: vec![] };
        if p.simple() { let r = self.exec(p, &mut fr); return match r? { Flow::Ret(v) => Ok(v), _ => Ok(Undef) }; }
        // Генераторы и асинхронные функции: кадр переезжает в кучу
        let pp = if p.f.gen { let f = self.stack[base + 1].clone(); let a = self.a.prototype; self.get(&f, Key::A(a))?.obj().or(if p.f.asy { self.pr.agen } else { self.pr.gen }) } else { None };
        let prom = if p.f.asy && !p.f.gen { Some(self.promise()) } else { None }; if let Some(g) = prom { self.stack.insert(at, Obj(g)); fr.base += 1; }
        if p.f.gen || p.module { match self.exec(p.clone(), &mut fr)? { Flow::Start => {} _ => return Ok(Undef) } }
        let stack = self.stack.split_off(fr.base); let g = self.alloc(Kind::Gen(Box::new(Gen { fr: Some(fr), stack, state: 0, prom, asy: p.f.asy, q: VecDeque::new() })), pp); self.stack.push(Obj(g));
        if let (Some(pr), false) = (prom, p.module) { self.resume(g, 0, Undef); return Ok(Obj(pr)); } Ok(Obj(g))
    }
    /// Один шаг сопрограммы. mode: 0 — next, 1 — throw, 2 — return
    fn step_gen(&mut self, g: Gc, mode: u8, v: Value) -> R<Flow> {
        let Kind::Gen(x) = &mut self.om(g).k else { return self.terr("not a generator") }; let first = x.state == 0; let Some(mut fr) = x.fr.take() else { return self.terr("Generator is already running") }; x.state = 1; let st = std::mem::take(&mut x.stack);
        let fg = st[1].clone(); let at = self.stack.len(); self.stack.push(Obj(g)); fr.base = self.stack.len(); self.stack.extend(st); let Kind::Fn(c) = &self.o(fg.obj().unwrap_or(g)).k else { return self.terr("bad generator") }; let p = c.p.clone();
        if first && mode > 0 { self.stack.truncate(at); if let Kind::Gen(x) = &mut self.om(g).k { x.state = 2; } return if mode == 1 { Err(v) } else { Ok(Flow::Ret(v)) }; }
        let mut err = None;
        if !first { let op = fr.code.ops[fr.pc - 1]; match op { Op::Star(_) => { self.stack.push(v); self.stack.push(Num(mode as f64)); fr.pc -= 1; } Op::Yield(r) if mode == 2 => { self.stack.push(v); fr.pc = r as usize; } _ => if mode == 1 { err = Some(v); } else { self.stack.push(v); } } } else if p.f.gen { self.stack.push(Undef); self.stack.pop(); }
        let r = if let Some(e) = err { match self.catch(&mut fr, &e) { true => { self.stack.push(e); self.exec(p, &mut fr) } false => Err(e) } } else { self.exec(p, &mut fr) };
        let fin = matches!(r, Err(_) | Ok(Flow::Ret(_))); let st = self.stack.split_off(fr.base.min(self.stack.len())); self.stack.truncate(at); if let Kind::Gen(x) = &mut self.om(g).k { if fin { x.state = 2; } else { x.stack = st; x.fr = Some(fr); } } r
    }
    pub fn iter_result(&mut self, v: Value, done: bool) -> Value { let o = self.object(); let (a, b) = (self.a.value, self.a.done); self.def_f(o, Key::A(a), v, ALL); self.def_f(o, Key::A(b), Bool(done), ALL); Obj(o) }
    /// Обещание завершения модуля
    pub fn gen_promise(&self, g: Gc) -> Option<Gc> { if let Kind::Gen(x) = &self.o(g).k { x.prom } else { None } }
    pub fn gen_next(&mut self, g: Gc, mode: u8, v: Value) -> R {
        let Kind::Gen(x) = &self.o(g).k else { return self.terr("next method called on incompatible receiver") };
        if x.asy { return self.agen_push(g, mode, v); }
        if x.state == 2 { return match mode { 1 => Err(v), 2 => Ok(self.iter_result(v, true)), _ => Ok(self.iter_result(Undef, true)) }; }
        match self.step_gen(g, mode, v)? { Flow::Ret(v) => Ok(self.iter_result(v, true)), Flow::Yield(v) => { self.hold(&v); Ok(self.iter_result(v, false)) } Flow::Star(v) => Ok(v), _ => self.terr("await in generator") }
    }
    fn agen_push(&mut self, g: Gc, mode: u8, v: Value) -> R { let p = self.promise(); let Kind::Gen(x) = &mut self.om(g).k else { return Ok(Undef) }; x.q.push_back((mode, v, p)); if x.q.len() == 1 { self.agen_run(g); } Ok(Obj(p)) }
    fn agen_run(&mut self, g: Gc) { loop { let Kind::Gen(x) = &mut self.om(g).k else { return }; let Some((m, v, p)) = x.q.front().cloned() else { return }; if x.state == 2 { x.q.pop_front(); match m { 1 => self.reject(p, v), 2 => { let r = self.iter_result(v, true); self.resolve(p, r); } _ => { let r = self.iter_result(Undef, true); self.resolve(p, r); } } continue; } self.resume(g, m, v); return; } }
    /// Продолжает асинхронную функцию до следующего await
    pub fn resume(&mut self, g: Gc, mode: u8, v: Value) {
        self.nat += 1; let tl = self.temps.len(); self.temps.push(g); let r = self.step_gen(g, mode, v);
        let (prom, q) = if let Kind::Gen(x) = &mut self.om(g).k { (x.prom, if matches!(r, Ok(Flow::Await(_))) { None } else { x.q.pop_front().map(|q| q.2) }) } else { (None, None) };
        match r {
            Ok(Flow::Await(v)) => { match self.promise_of(&v) { Ok(p) => self.react(p, React::Gen(g)), Err(e) => self.jobs.push_back(Job::React(React::Gen(g), false, e)) } }
            Ok(Flow::Yield(v) | Flow::Star(v)) => { if let Some(q) = q { let r = self.iter_result(v, false); self.resolve(q, r); } self.agen_run(g); }
            Ok(Flow::Ret(v)) => { if let Some(p) = prom { self.resolve(p, v); } else if let Some(q) = q { let r = self.iter_result(v, true); self.resolve(q, r); self.agen_run(g); } }
            Err(e) => { if let Some(p) = prom.or(q) { self.reject(p, e); } if prom.is_none() { self.agen_run(g); } } _ => {}
        }
        self.nat -= 1; self.temps.truncate(tl);
    }

    // ---------- Обещания ----------
    pub fn promise(&mut self) -> Gc { let p = self.pr.prom; self.alloc(Kind::Promise(Default::default()), p) }
    pub fn settle(&mut self, p: Gc, ok: bool, v: Value) { let Kind::Promise(x) = &mut self.om(p).k else { return }; if x.st != 0 { return; } x.st = if ok { 1 } else { 2 }; x.v = Some(v.clone()); let r = std::mem::take(&mut x.re); let h = x.handled; if !ok && !h { self.unhandled.push(p); } for r in r { self.jobs.push_back(Job::React(r, ok, v.clone())); } }
    pub fn reject(&mut self, p: Gc, v: Value) { self.settle(p, false, v) }
    pub fn resolve(&mut self, p: Gc, v: Value) {
        if v.obj() == Some(p) { let e = self.error("TypeError", "Chaining cycle detected for promise"); return self.reject(p, e); }
        if v.obj().is_some() { let a = self.a.then; match self.get(&v, Key::A(a)) { Err(e) => return self.reject(p, e), Ok(t) if self.callable(&t) => { self.jobs.push_back(Job::Then(p, v, t)); return; } _ => {} } } self.settle(p, true, v)
    }
    pub fn promise_of(&mut self, v: &Value) -> R<Gc> { if let Obj(g) = v { if let Kind::Promise(_) = self.o(*g).k { return Ok(*g); } } let p = self.promise(); self.resolve(p, v.clone()); Ok(p) }
    pub fn react(&mut self, p: Gc, r: React) { let Kind::Promise(x) = &mut self.om(p).k else { return }; x.handled = true; match x.st { 0 => x.re.push(r), s => { let v = x.v.clone().unwrap(); self.unhandled.retain(|u| *u != p); self.jobs.push_back(Job::React(r, s == 1, v)); } } }
    pub fn resolvers(&mut self, p: Gc) -> (Value, Value) {
        let flag = Obj(self.alloc(Kind::Prim(Bool(false)), None)); fn go(vm: &mut Vm, a: Args, ok: bool) -> R { let (p, f) = (vm.data(0).obj().unwrap(), vm.data(1).obj().unwrap()); if let Kind::Prim(Bool(b)) = &mut vm.om(f).k { if std::mem::replace(b, true) { return Ok(Undef); } } let v = vm.arg(a, 0); if ok { vm.resolve(p, v) } else { vm.reject(p, v) } Ok(Undef) }
        (self.bound(|vm, _, a| go(vm, a, true), vec![Obj(p), flag.clone()]), self.bound(|vm, _, a| go(vm, a, false), vec![Obj(p), flag]))
    }
    /// Очередь микрозадач. Ошибки, которые некому обработать, возвращаются
    pub fn run_jobs(&mut self) -> Vec<Value> {
        while let Some(j) = self.jobs.pop_front() {
            if self.killed { self.jobs.clear(); break; } self.nat += 1; let tl = self.temps.len();
            match j {
                Job::Call(f, a) => { if let Err(e) = self.call(&f, Undef, &a) { let p = self.promise(); self.reject(p, e); } }
                Job::Then(p, v, t) => { self.temps.push(p); let (a, b) = self.resolvers(p); if let Err(e) = self.call(&t, v, &[a, b.clone()]) { let _ = self.call(&b, Undef, &[e]); } }
                Job::React(React::Gen(g), ok, v) => self.resume(g, !ok as u8, v),
                Job::React(React::Js { ok: f, bad, res, rej }, ok, v) => { for x in [&f, &bad, &res, &rej, &v] { self.hold(x); } let h = if ok { f } else { bad }; let r = if self.callable(&h) { self.call(&h, Undef, &[v]) } else if ok { Ok(v) } else { Err(v) }; if let (Obj(q), Undef) = (&res, &rej) { let q = *q; if let Kind::Promise(_) = self.o(q).k { match r { Ok(x) => self.resolve(q, x), Err(e) => self.reject(q, e) } self.nat -= 1; self.temps.truncate(tl); let _ = self.safepoint(); continue; } } let (t, x) = match r { Ok(x) => (res, x), Err(e) => (rej, e) }; if self.callable(&t) { let _ = self.call(&t, Undef, &[x]); } }
            }
            self.nat -= 1; self.temps.truncate(tl); let _ = self.safepoint();
        }
        let u = std::mem::take(&mut self.unhandled); u.into_iter().filter_map(|p| if let Kind::Promise(x) = &self.o(p).k { if x.handled { None } else { x.v.clone() } } else { None }).collect()
    }

    // ---------- Итераторы ----------
    fn plain_iter(&self) -> bool { let a = self.pr.arr.unwrap(); let n = self.a.pvalues; match (self.o(a).p.find(Key::S(S_ITER)), self.o(a).p.find(Key::A(n))) { (Some(i), Some(j)) => strict_eq(&self.o(a).p.v[i].v, &self.o(a).p.v[j].v), _ => false } }
    pub fn iter(&mut self, v: &Value, asy: bool) -> R<Gc> {
        let mk = |vm: &mut Vm, it, next, arr, asy| vm.alloc(Kind::Iter(Box::new(IterRec { it, next, done: false, arr, i: 0, keys: false, asy })), None);
        if !asy { if let Obj(g) = v { if let Kind::Array(_) = self.o(*g).k { if self.plain_iter() && self.o(*g).p.v.is_empty() { return Ok(mk(self, v.clone(), Undef, true, false)); } } } }
        let mut f = Undef; let mut real = false; if asy { f = if v.nullish() { Undef } else { self.get(v, Key::S(S_AITER))? }; real = !f.nullish(); } if f.nullish() { f = if v.nullish() { Undef } else { self.get(v, Key::S(S_ITER))? }; }
        if !self.callable(&f) { let t = match v { Undef => "undefined".to_string(), Null => "null".into(), Obj(_) => "object".into(), v => self.type_of(v).into() }; return self.terr(&format!("{t} is not iterable")); }
        let it = self.call(&f, v.clone(), &[])?; if it.obj().is_none() { return self.terr("Result of the Symbol.iterator method is not an object"); } self.stack.push(it.clone()); let a = self.a.next; let n = self.get(&it, Key::A(a)); self.stack.pop(); Ok(mk(self, it, n?, false, asy && real))
    }
    fn rec(&mut self, g: Gc) -> &mut IterRec { if let Kind::Iter(r) = &mut self.om(g).k { r } else { panic!("js iter") } }
    pub fn step(&mut self, g: Gc) -> R<Option<Value>> {
        let r = self.rec(g); if r.done { return Ok(None); } let (it, i) = (r.it.clone(), r.i);
        if r.keys { loop { let i = self.rec(g).i; self.rec(g).i += 1; let ks = self.rec(g).next.obj().unwrap(); let Kind::Array(a) = &self.o(ks).k else { return Ok(None) }; let Some(k) = a.get(i as usize).cloned() else { self.rec(g).done = true; return Ok(None) }; let Some(o) = it.obj() else { return Ok(Some(k)) }; let kk = self.key(&k)?; if self.has(o, kk)? { return Ok(Some(k)); } } }
        if r.arr { r.i += 1; if let Kind::Array(a) = &self.o(it.obj().unwrap()).k { if let Some(v) = a.get(i as usize) { return Ok(Some(if let Hole = v { Undef } else { v.clone() })); } } self.rec(g).done = true; return Ok(None); }
        let n = r.next.clone(); let x = self.call(&n, it, &[]).inspect_err(|_| self.rec(g).done = true)?; self.unpack(g, x)
    }
    fn unpack(&mut self, g: Gc, x: Value) -> R<Option<Value>> { if x.obj().is_none() { self.rec(g).done = true; return self.terr("Iterator result is not an object"); } self.stack.push(x.clone()); let (d, v) = (self.a.done, self.a.value); let r = (|| { if self.get(&x, Key::A(d))?.truthy() { self.rec(g).done = true; return Ok(None); } self.get(&x, Key::A(v)).map(Some) })().inspect_err(|_| self.rec(g).done = true); self.stack.pop(); r }
    pub fn close(&mut self, g: Gc) -> R<()> { let r = self.rec(g); if r.done || r.arr || r.keys { return Ok(()); } r.done = true; let it = r.it.clone(); let a = self.a.ret; let f = self.get(&it, Key::A(a))?; if !f.nullish() { self.call(&f, it, &[])?; } Ok(()) }
    fn for_in(&mut self, v: Value) -> R<Gc> {
        let mut out: Vec<Value> = vec![]; let mut seen = std::collections::HashSet::new(); let mut o = if v.nullish() { None } else { Some(self.to_obj(&v)?) }; let first = o;
        while let Some(g) = o { if !matches!(self.o(g).k, Kind::Proxy(_)) && self.o(g).p.v.iter().all(|s| s.f & EN == 0) && matches!(self.o(g).k, Kind::Obj | Kind::Native(_)) { o = self.o(g).proto; continue; } for k in self.keys(g)? { if let Key::S(_) = k { continue; } if !seen.insert(k) { continue; } if self.own(g, k)?.is_some_and(|s| s.f & EN != 0) { out.push(self.key_val(k)); } } o = self.proto_of(g)?; }
        let l = self.array(out); self.stack.push(l.clone()); let r = self.alloc(Kind::Iter(Box::new(IterRec { it: first.map(Obj).unwrap_or(Undef), next: l, done: false, arr: false, i: 0, keys: true, asy: false })), None); self.stack.pop(); Ok(r)
    }

    // ---------- Исполнение ----------
    /// Запускает скрипт или модуль целиком
    pub fn run(&mut self, p: &Rc<Proto>) -> R { self.run_env(p, Undef) }
    pub fn run_env(&mut self, p: &Rc<Proto>, env: Value) -> R { let f = self.closure(p.clone(), env); let g = self.global; let r = self.call(&Obj(f), if p.module { Undef } else { Obj(g) }, &[]); if r.is_err() && self.killed { return Err(Undef); } r }
    pub fn closure(&mut self, p: Rc<Proto>, env: Value) -> Gc { let pr = match (p.f.asy, p.f.gen) { (false, false) => None, (true, false) => self.pr.kinds[0], (false, true) => self.pr.kinds[1], _ => self.pr.kinds[2] }.or(self.pr.fun); self.alloc(Kind::Fn(Box::new(Clos { p, env, home: Undef, fields: vec![], lazy: true, derived: false, class: false })), pr) }
    fn catch(&mut self, fr: &mut Fr, _e: &Value) -> bool { if self.killed { return false; } let Some((pc, h, env)) = fr.tries.pop() else { return false }; self.stack.truncate(fr.base + h as usize); self.stack[fr.base] = env; fr.pc = pc as usize; true }
    fn exec(&mut self, p: Rc<Proto>, fr: &mut Fr) -> R<Flow> {
        self.depth += 1; self.frames.push((p, 0)); let nat = std::mem::replace(&mut self.nat, 0);
        let r = loop { match self.exec0(fr) { Err(e) => { if !self.catch(fr, &e) { break Err(e); } self.stack.push(e); } r => break r } };
        self.nat = nat; self.frames.pop(); self.depth -= 1; r
    }
    #[inline] fn pop(&mut self) -> Value { self.stack.pop().unwrap_or(Undef) }
    #[inline] fn top(&self, i: usize) -> &Value { &self.stack[self.stack.len() - 1 - i] }
    /// Заменяет n верхних значений одним
    #[inline] fn put_top(&mut self, n: usize, v: Value) { let l = self.stack.len() - n; self.stack.truncate(l); self.stack.push(v); }
    fn scope_at(&self, base: usize, d: u16) -> Gc { let mut g = self.stack[base].obj().unwrap(); for _ in 0..d { if let Kind::Scope(s) = &self.o(g).k { g = s.1.obj().unwrap(); } } g }
    fn tdz<T>(&mut self) -> R<T> { Err(self.error("ReferenceError", "Cannot access variable before initialization")) }
    pub fn glob(&mut self, a: Atom, must: bool) -> R { if let Some((v, _)) = self.lex.get(&a) { if let Hole = v { return self.tdz(); } return Ok(v.clone()); } let g = self.global; if let Some(i) = self.o(g).p.find(Key::A(a)) { let s = &self.o(g).p.v[i]; if s.f & ACC == 0 { return Ok(s.v.clone()); } let s = s.clone(); return self.slot_get(&s, &Obj(g)); } if self.has(g, Key::A(a))? { return self.get(&Obj(g), Key::A(a)); } if let Some(v) = super::bind::named(self, a) { return Ok(v); } if must { return Err(self.error("ReferenceError", &format!("{} is not defined", a.s()))); } Ok(Undef) }
    fn strict(&self) -> bool { self.frames.last().is_some_and(|f| f.0.f.strict) }
    fn put_chk(&mut self, t: &Value, k: Key, v: Value) -> R<()> { if !self.put(t, k, v)? && self.strict() { let kv = self.key_val(k); let s = if let Sym(_) = kv { "symbol".into() } else { self.to_str(&kv)?.s() }; return self.terr(&format!("Cannot assign to read only property '{s}' of object")); } Ok(()) }
    fn home(&mut self, f: &Value) -> R { let h = match f { Obj(g) => if let Kind::Fn(c) = &self.o(*g).k { c.home.clone() } else { Undef }, _ => Undef }; match h { Obj(g) => Ok(self.proto_of(g)?.map(Obj).unwrap_or(Undef)), _ => self.terr("'super' keyword unexpected here") } }
    fn get_r(&mut self, o: &Value, k: Key, this: &Value) -> R { let mut g = o.obj(); while let Some(x) = g { if let Some(s) = self.own(x, k)? { return self.slot_get(&s, this); } g = self.proto_of(x)?; } Ok(Undef) }

    /// Обычное поле без геттеров и ловушек — своё или по цепочке прототипов
    #[inline] fn quick(&self, mut g: Gc, a: Atom) -> Option<&Value> {
        for _ in 0..32 {
            let o = self.o(g);
            match &o.k { Kind::Obj | Kind::Node(_) | Kind::Native(_) | Kind::Map(_) | Kind::Set(_) | Kind::Promise(_) | Kind::Err | Kind::Weak(_) => {} Kind::Fn(c) => if c.lazy && (a == self.a.prototype || a == self.a.name || a == self.a.length) { return None; }, Kind::Array(_) => if a == self.a.length { return None; }, _ => return None }
            if let Some(i) = o.p.find(Key::A(a)) { let s = &o.p.v[i]; return (s.f & ACC == 0).then_some(&s.v); }
            g = o.proto?;
        }
        None
    }
    /// Цикл команд: частые случаи разбираются на месте, остальное — в slow
    #[cold] #[inline(never)] fn grow(&mut self) { self.stack.reserve(256); }
    fn exec0(&mut self, fr: &mut Fr) -> R<Flow> {
        let code = fr.code.clone(); let ops = &code.ops[..]; let base = fr.base; let l0 = base + H; let mut pc = fr.pc;
        // Место на стеке готовится до того, как посчитано значение: иначе оно пишется в память по частям, тут же читается целиком, и процессор ждёт
        macro_rules! push { ($v:expr) => {{ if self.stack.len() == self.stack.capacity() { self.grow(); } let v = $v; let n = self.stack.len(); unsafe { self.stack.as_mut_ptr().add(n).write(v); self.stack.set_len(n + 1); } }} }
        // Снять число: освобождать нечего
        macro_rules! drop1 { () => {{ let n = self.stack.len() - 1; unsafe { self.stack.set_len(n); } }} }
        macro_rules! test { () => {{ match self.stack.last() { Some(Bool(b)) => { let b = *b; drop1!(); b } Some(Obj(_)) => { drop1!(); true } Some(Undef) => { drop1!(); false } _ => self.pop().truthy() } }} }
        macro_rules! copy { ($i:expr) => {{ let i = $i; match &self.stack[i] { Num(x) => { let x = *x; push!(Num(x)) } Obj(g) => { let g = *g; push!(Obj(g)) } v => { let v = v.clone(); push!(v) } } }} }
        macro_rules! store { ($i:expr) => {{ let i = $i; let n = self.stack.len() - 1; if let Num(x) = self.stack[n] { drop1!(); if let Num(y) = &mut self.stack[i] { *y = x; } else { self.stack[i] = Num(x); } } else if let Obj(x) = self.stack[n] { drop1!(); if let Obj(y) = &mut self.stack[i] { *y = x; } else { self.stack[i] = Obj(x); } } else { let v = self.pop(); self.stack[i] = v; } }} }
        macro_rules! at { () => { fr.pc = pc; if let Some(f) = self.frames.last_mut() { f.1 = pc as u32; } } }
        loop {
            let op = ops[pc]; pc += 1;
            match op {
                Op::Loc(i) => { copy!(l0 + i as usize); continue; }
                Op::LocC(i) => if !matches!(self.stack[l0 + i as usize], Hole) { copy!(l0 + i as usize); continue; },
                Op::SetLoc(i) | Op::InitLoc(i) => { store!(l0 + i as usize); continue; }
                Op::ChkSet(i) => if !matches!(self.stack[l0 + i as usize], Hole) { store!(l0 + i as usize); continue; },
                Op::Env(d, i) | Op::EnvC(d, i) => { let g = self.scope_at(base, d); if let Kind::Scope(s) = &self.o(g).k { let v = &s.0[i as usize]; let ok = match v { Hole => false, Obj(x) => !matches!(self.o(*x).k, Kind::Acc(_)), _ => true }; if ok { let v = v.clone(); push!(v); continue; } } }
                Op::Int(i) => { push!(Num(i as f64)); continue; } Op::Num(i) => { push!(Num(code.nums[i as usize])); continue; } Op::Str(i) => { push!(Str(code.strs[i as usize].clone())); continue; }
                Op::Undef => { push!(Undef); continue; } Op::Null => { push!(Null); continue; } Op::True => { push!(Bool(true)); continue; } Op::False => { push!(Bool(false)); continue; }
                Op::Pop => { match self.stack.last() { Some(Num(_) | Obj(_) | Undef | Bool(_)) => drop1!(), _ => { self.stack.pop(); } } continue; } Op::Dup => { copy!(self.stack.len() - 1); continue; }
                Op::Bin(b) => { let n = self.stack.len(); if let (Num(x), Num(y)) = (&self.stack[n - 2], &self.stack[n - 1]) { let (x, y) = (*x, *y); if let Some(r) = calc(b, x, y) { drop1!(); if let Num(z) = &mut self.stack[n - 2] { *z = r; } continue; } if let Some(r) = cmp(b, x, y) { drop1!(); drop1!(); push!(Bool(r)); continue; } } }
                Op::BinI(b, i) => { let n = self.stack.len(); if let Num(x) = &mut self.stack[n - 1] { if let Some(r) = calc(b, *x, i as f64) { *x = r; continue; } if let Some(r) = cmp(b, *x, i as f64) { drop1!(); push!(Bool(r)); continue; } } }
                Op::BinL(b, i) => { let n = self.stack.len(); if let (Num(x), Num(y)) = (&self.stack[n - 1], &self.stack[l0 + i as usize]) { let (x, y) = (*x, *y); if let Some(r) = calc(b, x, y) { if let Num(z) = &mut self.stack[n - 1] { *z = r; } continue; } if let Some(r) = cmp(b, x, y) { drop1!(); push!(Bool(r)); continue; } } }
                Op::BinJf(b, t) => { let n = self.stack.len(); let (x, y) = (&self.stack[n - 2], &self.stack[n - 1]); if let (Num(x), Num(y)) = (x, y) { let (x, y) = (*x, *y); let r = cmp(b, x, y).or_else(|| calc(b, x, y).map(|r| r != 0.0 && r == r)); if let Some(r) = r { drop1!(); drop1!(); if !r { pc = t as usize; } continue; } } else if matches!(b, Bin::Seq | Bin::Sne) { let r = strict_eq(x, y) == matches!(b, Bin::Seq); self.stack.truncate(n - 2); if !r { pc = t as usize; } continue; } }
                Op::IncL(d, i) => if let Num(n) = &mut self.stack[l0 + i as usize] { *n += d as f64; continue; },
                Op::Inc(d) => { let n = self.stack.len(); if let Num(x) = &mut self.stack[n - 1] { *x += d as f64; continue; } }
                Op::ToNum | Op::Plus => if let Num(_) = self.top(0) { continue; },
                Op::Not => { let v = !test!(); push!(Bool(v)); continue; }
                Op::Jmp(t) => { pc = t as usize; continue; } Op::Loop(t) => { pc = t as usize; self.fuel += 1; if self.fuel & 1023 == 0 || self.live > self.next_gc || self.killed { fr.pc = pc; self.fuel -= 1; self.safepoint()?; } continue; }
                Op::Jt(t) => { if test!() { pc = t as usize; } continue; } Op::Jf(t) => { if !test!() { pc = t as usize; } continue; }
                Op::JtK(t) => { if self.top(0).truthy() { pc = t as usize; } else { self.stack.pop(); } continue; } Op::JfK(t) => { if !self.top(0).truthy() { pc = t as usize; } else { self.stack.pop(); } continue; }
                Op::Get(a) | Op::GetM(a) => if let Obj(g) = self.top(0) { let g = *g; if let Some(v) = self.quick(g, a) { match v { Num(x) => { let x = *x; if let Op::Get(_) = op { drop1!(); } push!(Num(x)); } Obj(x) => { let x = *x; if let Op::Get(_) = op { drop1!(); } push!(Obj(x)); } v => { let v = v.clone(); if let Op::Get(_) = op { drop1!(); } push!(v); } } continue; } if let Kind::Array(x) = &self.o(g).k { if a == self.a.length { let v = Num(x.len() as f64); if let Op::Get(_) = op { self.put_top(1, v); } else { self.stack.push(v); } continue; } } },
                Op::Put(a) => if let Obj(g) = self.top(1) { let g = *g; let o = self.objs[g.0 as usize].as_mut().expect("js heap"); if !o.frozen && matches!(o.k, Kind::Obj | Kind::Node(_) | Kind::Map(_) | Kind::Set(_)) { if let Some(i) = o.p.find(Key::A(a)) { let s = &mut o.p.v[i]; if s.f & (ACC | W) == W { s.v = self.stack.last().cloned().unwrap_or(Undef); let v = self.pop(); self.put_top(1, v); continue; } } } },
                Op::GetI | Op::GetIM => if let (Obj(g), Num(n)) = (self.top(1), self.top(0)) { let i = *n as usize; if i as f64 == *n {
                    let v = match &self.o(*g).k { Kind::Array(a) => a.get(i).filter(|v| !matches!(v, Hole)).cloned(), Kind::Typed(_) => super::lib::typed_get(self, *g, i), _ => None };
                    if let Some(v) = v { drop1!(); if let Op::GetI = op { drop1!(); } match v { Num(x) => push!(Num(x)), v => push!(v) } continue; }
                } },
                Op::PutI => if let (Obj(g), Num(n)) = (self.top(2), self.top(1)) { let (g, n) = (*g, *n); let i = n as usize; if i as f64 == n { let v = match self.top(0) { Num(x) => Some(*x), _ => None }; let l = self.stack.len(); let o = self.objs[g.0 as usize].as_mut().expect("js heap"); match (&mut o.k, v) {
                    (Kind::Array(a), v) if !o.frozen && o.ext && i < a.len() && !matches!(a[i], Hole) => { if let Some(x) = v { if let Num(y) = &mut a[i] { *y = x; } else { a[i] = Num(x); } drop1!(); drop1!(); drop1!(); push!(Num(x)); } else { let v = self.stack[l - 1].clone(); a[i] = v; let v = self.pop(); self.put_top(2, v); } continue; }
                    (Kind::Typed(_), Some(x)) => { super::lib::typed_put(self, g, i, &Num(x))?; drop1!(); drop1!(); drop1!(); push!(Num(x)); continue; }
                    _ => {}
                } } },
                Op::Call(n) => { at!(); let n = n as usize; let at = self.stack.len() - n - 2; let r = self.invoke(at, n, Undef)?; self.stack.push(r); continue; }
                Op::Ret => { let v = self.pop(); return Ok(Flow::Ret(v)); }
                _ => {}
            }
            fr.pc = pc; if let Some(f) = self.slow(fr, &code, op)? { return Ok(f); } pc = fr.pc;
        }
    }
    /// Одна команда со всеми тонкостями: сюда попадает всё, с чем не справился быстрый путь
    #[inline(never)]
    fn slow(&mut self, fr: &mut Fr, code: &Rc<Code>, op: Op) -> R<Option<Flow>> {
        let ops = &code.ops[..]; let base = fr.base; let l0 = base + H;
        macro_rules! at { () => { if let Some(f) = self.frames.last_mut() { f.1 = fr.pc as u32; } } }
        macro_rules! push { ($v:expr) => {{ let v = $v; self.stack.push(v); }} }
            match op {
            Op::Num(i) => push!(Num(code.nums[i as usize])), Op::Int(i) => push!(Num(i as f64)), Op::Str(i) => push!(Str(code.strs[i as usize].clone())), Op::Big(i) => push!(Big(code.bigs[i as usize].clone())),
            Op::Undef => push!(Undef), Op::Null => push!(Null), Op::True => push!(Bool(true)), Op::False => push!(Bool(false)), Op::Hole => push!(Hole),
            Op::Pop => { self.stack.pop(); } Op::Dup => push!(self.top(0).clone()), Op::Dup2 => { let (a, b) = (self.top(1).clone(), self.top(0).clone()); push!(a); push!(b); }
            Op::Swap => { let n = self.stack.len(); self.stack.swap(n - 1, n - 2); } Op::Rot3 => { let n = self.stack.len(); self.stack[n - 3..].rotate_right(1); } Op::Rot4 => { let n = self.stack.len(); self.stack[n - 4..].rotate_right(1); }
            Op::Loc(i) => push!(self.stack[l0 + i as usize].clone()), Op::LocC(i) => { let v = self.stack[l0 + i as usize].clone(); if let Hole = v { at!(); return self.tdz(); } push!(v); }
            Op::SetLoc(i) => { let v = self.pop(); self.stack[l0 + i as usize] = v; } Op::InitLoc(i) => { let v = self.pop(); self.stack[l0 + i as usize] = v; } Op::ChkSet(i) => { let v = self.pop(); if let Hole = self.stack[l0 + i as usize] { at!(); return self.tdz(); } self.stack[l0 + i as usize] = v; } Op::Tdz(i) => self.stack[l0 + i as usize] = Hole,
            Op::Env(d, i) | Op::EnvC(d, i) => { let g = self.scope_at(base, d); let v = if let Kind::Scope(s) = &self.o(g).k { s.0[i as usize].clone() } else { Undef }; if let Hole = v { if let Op::Env(..) = op { push!(v); return Ok(None); } at!(); return self.tdz(); }
                // Привязка импорта: ячейка чужого модуля
                if let Obj(x) = v { if let Kind::Acc(p) = &self.o(x).k { let (s, i) = (p.0.obj(), if let Num(n) = p.1 { n as usize } else { usize::MAX }); let v = if i == usize::MAX { p.1.clone() } else { match s.map(|s| &self.o(s).k) { Some(Kind::Scope(s)) => s.0[i].clone(), _ => Undef } }; if let Hole = v { return self.tdz(); } push!(v); return Ok(None); } } push!(v); }
            Op::SetEnv(d, i) => { let v = self.pop(); let g = self.scope_at(base, d); if let Kind::Scope(s) = &mut self.om(g).k { let c = &mut s.0[i as usize]; if let Hole = c { at!(); return self.tdz(); } *c = v; } } Op::InitEnv(d, i) => { let v = self.pop(); let g = self.scope_at(base, d); if let Kind::Scope(s) = &mut self.om(g).k { s.0[i as usize] = v; } }
            Op::Hdr(i) => { let mut v = self.stack[base + i as usize].clone(); if i == 4 { if let Obj(g) = v { if self.o(g).proto == self.pr.arr && !matches!(ops[fr.pc], Op::Int(_)) { let (c, p) = (self.a.callee, self.pr.obj); let Kind::Array(a) = &self.o(g).k else { return Ok(None) }; let a = a.clone(); let n = self.alloc(Kind::Array(a), p); let vf = self.pr.arr.and_then(|x| self.o(x).p.find(Key::S(S_ITER)).map(|i| self.o(x).p.v[i].v.clone())); if let Some(vf) = vf { self.def(n, Key::S(S_ITER), vf); } self.def(n, Key::S(S_TAG), Value::s("Arguments")); if !self.strict() { let f = self.stack[base + 1].clone(); self.def(n, Key::A(c), f); } v = Obj(n); } } } push!(v); }
            Op::ToObj => { at!(); let v = self.top(0).clone(); let g = self.to_obj(&v)?; self.put_top(1, Obj(g)); }
            Op::WHas(a) => { at!(); let v = self.top(0).clone(); let g = v.obj().unwrap(); let mut h = self.has(g, Key::A(a))?; if h { let u = self.get(&v, Key::S(7))?; if u.obj().is_some() { h = !self.get(&u, Key::A(a))?.truthy(); } } push!(Bool(h)); }
            Op::Glob(a) => { at!(); let v = self.glob(a, true)?; push!(v); } Op::GlobT(a) => { at!(); let v = self.glob(a, false)?; push!(v); }
            Op::SetGlob(a) => { at!(); if let Some(c) = self.lex.get(&a) { if let Hole = c.0 { return self.tdz(); } if c.1 { let e = format!("Assignment to constant variable '{}'", a.s()); return self.terr(&e); } let v = self.pop(); self.lex.get_mut(&a).unwrap().0 = v; return Ok(None); } let g = self.global; if self.strict() && !self.has(g, Key::A(a))? { let e = format!("{} is not defined", a.s()); return Err(self.error("ReferenceError", &e)); } let v = self.top(0).clone(); self.put_chk(&Obj(g), Key::A(a), v)?; self.stack.pop(); }
            Op::DeclVar(a) => { let g = self.global; if self.o(g).p.find(Key::A(a)).is_none() { self.def_f(g, Key::A(a), Undef, W | EN); } } Op::DeclLex(a) => { if self.lex.contains_key(&a) { let e = format!("Identifier '{}' has already been declared", a.s()); return Err(self.error("SyntaxError", &e)); } self.lex.insert(a, (Hole, false)); } Op::InitLex(a, c) => { let v = self.pop(); self.lex.insert(a, (v, c)); }
            Op::ConstErr(a) => { at!(); let e = format!("Assignment to constant variable '{}'", a.s()); return self.terr(&e); }
            Op::Get(a) => { at!(); let v = self.top(0).clone(); let r = self.get(&v, Key::A(a))?; self.put_top(1, r); }
            Op::GetM(a) => { at!(); let v = self.top(0).clone(); let r = self.get(&v, Key::A(a))?; push!(r); }
            Op::GetI | Op::GetIM => { at!(); let (o, k) = (self.top(1).clone(), self.top(0).clone()); let r = 'r: { if let (Obj(g), Num(n)) = (&o, &k) { let i = *n as usize; if i as f64 == *n { if let Kind::Array(a) = &self.o(*g).k { if let Some(v) = a.get(i) { if !matches!(v, Hole) { break 'r v.clone(); } } } } } if o.nullish() && !matches!(k, Str(_) | Num(_)) { break 'r self.get(&o, Key::A(self.a.empty))?; } let k = self.key(&k)?; self.get(&o, k)? }; if let Op::GetI = op { self.put_top(2, r); } else { self.put_top(1, r); } }
            Op::Put(a) => { at!(); let (o, v) = (self.top(1).clone(), self.top(0).clone()); self.put_chk(&o, Key::A(a), v.clone())?; self.put_top(2, v); }
            Op::PutI => { at!(); let (o, k, v) = (self.top(2).clone(), self.top(1).clone(), self.top(0).clone()); 'd: { if let (Obj(g), Num(n)) = (&o, &k) { let i = *n as usize; if i as f64 == *n { let x = self.om(*g); if !x.frozen && x.ext { if let Kind::Array(a) = &mut x.k { if i < a.len() && !matches!(a[i], Hole) { a[i] = v.clone(); break 'd; } } } } } let k = self.key(&k)?; self.put_chk(&o, k, v.clone())?; } self.put_top(3, v); }
            Op::Del(a) => { at!(); let o = self.top(0).clone(); let g = self.to_obj(&o)?; let r = self.delete(g, Key::A(a))?; if !r && self.strict() { return self.terr("Cannot delete property"); } self.put_top(1, Bool(r)); } Op::DelI => { at!(); let (o, k) = (self.top(1).clone(), self.top(0).clone()); let g = self.to_obj(&o)?; let k = self.key(&k)?; let r = self.delete(g, k)?; if !r && self.strict() { return self.terr("Cannot delete property"); } self.put_top(2, Bool(r)); }
            Op::SGet(a) => { at!(); let (t, f) = (self.top(1).clone(), self.top(0).clone()); let h = self.home(&f)?; let r = self.get_r(&h, Key::A(a), &t)?; self.put_top(2, r); } Op::SGetI => { at!(); let (t, f, k) = (self.top(2).clone(), self.top(1).clone(), self.top(0).clone()); let k = self.key(&k)?; let h = self.home(&f)?; let r = self.get_r(&h, k, &t)?; self.put_top(3, r); }
            Op::SPutI => { at!(); let (k, v, t, f) = (self.top(3).clone(), self.top(2).clone(), self.top(1).clone(), self.top(0).clone()); let k = self.key(&k)?; let h = self.home(&f)?; self.put_r(&h, k, v.clone(), &t)?; self.put_top(4, v); }
            Op::PGet | Op::PGetM => { at!(); let (o, k) = (self.top(1).clone(), self.top(0).clone()); let (Obj(g), Sym(s)) = (&o, &k) else { return self.terr("Cannot read private member from an object whose class did not declare it") }; let Some(i) = self.o(*g).p.find(Key::S(*s)) else { let n = self.syms[*s as usize].0.clone().map(|s| s.s()).unwrap_or_default(); return self.terr(&format!("Cannot read private member {n} from an object whose class did not declare it")) }; let s = self.o(*g).p.v[i].clone(); let r = self.slot_get(&s, &o)?; if let Op::PGet = op { self.put_top(2, r); } else { self.put_top(1, r); } }
            Op::PPut => { at!(); let (o, k, v) = (self.top(2).clone(), self.top(1).clone(), self.top(0).clone()); let i = match (&o, &k) { (Obj(g), Sym(s)) => self.o(*g).p.find(Key::S(*s)), _ => None }; let Some(i) = i else { return self.terr("Cannot write private member to an object whose class did not declare it") }; let g = o.obj().unwrap(); let s = self.o(g).p.v[i].clone(); if s.f & ACC != 0 { let Kind::Acc(p) = &self.o(s.v.obj().unwrap()).k else { return Ok(None) }; let f = p.1.clone(); if let Undef = f { return self.terr("Private accessor was defined without a setter"); } self.call(&f, o, &[v.clone()])?; } else if s.f & W == 0 { return self.terr("Private method is not writable"); } else { self.om(g).p.v[i].v = v.clone(); } self.put_top(3, v); }
            Op::PIn => { let (k, o) = (self.top(1).clone(), self.top(0).clone()); let (Sym(s), Obj(g)) = (k, o) else { at!(); return self.terr("Cannot use 'in' operator to search for a private field in a non-object") }; let r = self.o(g).p.find(Key::S(s)).is_some(); self.put_top(2, Bool(r)); } Op::NewPriv(a) => { self.syms.push((Some(a.j()), true)); let i = self.syms.len() as u32 - 1; push!(Sym(i)); }
            Op::Obj => { let g = self.object(); push!(Obj(g)); } Op::Init(a) => { let v = self.pop(); if let (Obj(g), Obj(f)) = (self.top(0).clone(), &v) { self.set_home(*f, g); } let g = self.top(0).obj().unwrap(); self.def_f(g, Key::A(a), v, ALL); }
            Op::InitI => { let v = self.pop(); let k = self.pop(); let g = self.top(0).obj().unwrap(); if let Obj(f) = v { self.set_home(f, g); self.fname(f, &k, ""); } let k = self.key(&k)?; self.def_f(g, k, v, ALL); }
            Op::InitGet | Op::InitSet => { let f = self.pop(); let k = self.pop(); let g = self.top(0).obj().unwrap(); self.set_home(f.obj().unwrap(), g); let get = matches!(op, Op::InitGet); self.fname(f.obj().unwrap(), &k, if get { "get " } else { "set " }); let k = self.key(&k)?; self.stack.push(f.clone()); if get { self.accessor(g, k, Some(f), None, EN | C) } else { self.accessor(g, k, None, Some(f), EN | C) } self.stack.pop(); }
            Op::SetProto => { let v = self.pop(); let g = self.top(0).obj().unwrap(); match v { Obj(p) => self.om(g).proto = Some(p), Null => self.om(g).proto = None, _ => {} } }
            Op::Copy => { at!(); let (t, s) = (self.top(1).obj().unwrap(), self.top(0).clone()); self.copy_props(t, &s, &[])?; self.stack.pop(); }
            Op::CopyRest(u32::MAX) => { let n = if let Num(n) = self.pop() { n as usize } else { 0 }; let v = self.pop(); let a = if let Some(Kind::Array(a)) = v.obj().map(|g| &self.o(g).k) { a[n.min(a.len())..].to_vec() } else { vec![] }; let r = self.array(a); push!(r); }
            Op::CopyRest(n) => { at!(); let src = self.top(0).clone(); let l = self.stack.len(); let mut ex = vec![]; for i in l - 1 - n as usize..l - 1 { let k = self.stack[i].clone(); ex.push(self.key(&k)?); } let g = self.object(); push!(Obj(g)); self.copy_props(g, &src, &ex)?; self.put_top(n as usize + 2, Obj(g)); }
            Op::Arr => { let v = self.array(vec![]); push!(v); } Op::Push => { let v = self.pop(); let g = self.top(0).obj().unwrap(); if let Kind::Array(a) = &mut self.om(g).k { a.push(v); } } Op::PushHole => { let g = self.top(0).obj().unwrap(); if let Kind::Array(a) = &mut self.om(g).k { a.push(Hole); } }
            Op::PushAll => { at!(); let v = self.top(0).clone(); let g = self.top(1).obj().unwrap(); let it = self.iter(&v, false)?; push!(Obj(it)); while let Some(x) = self.step(it)? { if let Kind::Array(a) = &mut self.om(g).k { a.push(x); if a.len() > 20_000_000 { return self.rerr("Invalid array length"); } } } self.stack.pop(); self.stack.pop(); }
            Op::Call(n) => { at!(); let n = n as usize; let at = self.stack.len() - n - 2; let r = self.invoke(at, n, Undef)?; push!(r); }
            Op::CallV => { at!(); let v = self.pop(); let Some(Kind::Array(a)) = v.obj().map(|g| &self.o(g).k) else { return Ok(None) }; let a = a.clone(); let n = a.len(); if n > 500_000 { return self.rerr("Maximum call stack size exceeded"); } let at = self.stack.len() - 2; self.stack.extend(a); let r = self.invoke(at, n, Undef)?; push!(r); }
            Op::New(n) => { at!(); let n = n as usize; let at = self.stack.len() - n - 1; self.stack.insert(at, Undef); let f = self.stack[at + 1].clone(); let r = self.invoke_new(at, n, f)?; push!(r); }
            Op::NewV => { at!(); let v = self.pop(); let Some(Kind::Array(a)) = v.obj().map(|g| &self.o(g).k) else { return Ok(None) }; let a = a.clone(); let n = a.len(); let at = self.stack.len() - 1; self.stack.insert(at, Undef); self.stack.extend(a); let f = self.stack[at + 1].clone(); let r = self.invoke_new(at, n, f)?; push!(r); }
            Op::NewNt(n) => { at!(); let nt = self.pop(); let n = n as usize; let at = self.stack.len() - n - 1; self.stack.insert(at, Undef); let r = self.invoke_new(at, n, nt)?; push!(r); }
            Op::NewNtV => { at!(); let nt = self.pop(); let v = self.pop(); let Some(Kind::Array(a)) = v.obj().map(|g| &self.o(g).k) else { return Ok(None) }; let a = a.clone(); let n = a.len(); let at = self.stack.len() - 1; self.stack.insert(at, Undef); self.stack.extend(a); let r = self.invoke_new(at, n, nt)?; push!(r); }
            Op::ProtoOf => { let v = self.pop(); let r = match v { Obj(g) => self.proto_of(g)?.map(Obj).unwrap_or(Null), _ => Null }; push!(r); } Op::RunFields => { at!(); let (t, f) = (self.top(1).clone(), self.top(0).obj().unwrap()); self.run_fields(&t, f)?; self.put_top(2, Undef); self.stack.pop(); }
            Op::Bin(b) => { let n = self.stack.len(); if let (Num(x), Num(y)) = (&self.stack[n - 2], &self.stack[n - 1]) { let r = num_bin(b, *x, *y); if let Some(r) = r { self.stack.pop(); self.stack[n - 2] = r; return Ok(None); } } at!(); let (x, y) = (self.stack[n - 2].clone(), self.stack[n - 1].clone()); let r = self.bin(b, &x, &y)?; self.put_top(2, r); }
            Op::BinI(b, i) => { if let Num(x) = self.top(0) { if let Some(r) = num_bin(b, *x, i as f64) { let n = self.stack.len(); self.stack[n - 1] = r; return Ok(None); } } at!(); let x = self.top(0).clone(); let r = self.bin(b, &x, &Num(i as f64))?; self.put_top(1, r); }
            Op::BinL(b, i) => { if let (Num(x), Num(y)) = (self.top(0), &self.stack[l0 + i as usize]) { if let Some(r) = num_bin(b, *x, *y) { let n = self.stack.len(); self.stack[n - 1] = r; return Ok(None); } } at!(); let (x, y) = (self.top(0).clone(), self.stack[l0 + i as usize].clone()); let r = self.bin(b, &x, &y)?; self.put_top(1, r); }
            Op::BinJf(b, t) => { let n = self.stack.len(); let r = if let (Num(x), Num(y)) = (&self.stack[n - 2], &self.stack[n - 1]) { num_bin(b, *x, *y) } else { None }; let r = match r { Some(r) => r, None => { at!(); let (x, y) = (self.stack[n - 2].clone(), self.stack[n - 1].clone()); self.bin(b, &x, &y)? } }; self.stack.truncate(n - 2); if !r.truthy() { fr.pc = t as usize; } }
            Op::IncL(d, i) => { if let Num(n) = &mut self.stack[l0 + i as usize] { *n += d as f64; return Ok(None); } at!(); let v = self.stack[l0 + i as usize].clone(); if let Hole = v { return self.tdz(); } let v = match self.numeric(&v)? { Num(n) => Num(n + d as f64), Big(b) => Big(Rc::new(b.add(&(d as i64).into()))), v => v }; self.stack[l0 + i as usize] = v; }
            Op::Neg => { at!(); let v = self.top(0).clone(); let v = self.numeric(&v)?; let r = match v { Big(b) => Big(Rc::new(b.neg())), Num(n) => Num(-n), v => v }; self.put_top(1, r); } Op::Plus => { if let Num(_) = self.top(0) { return Ok(None); } at!(); let v = self.top(0).clone(); let n = self.to_num(&v)?; self.put_top(1, Num(n)); } Op::ToNum => { if let Num(_) = self.top(0) { return Ok(None); } at!(); let v = self.top(0).clone(); let v = self.numeric(&v)?; self.put_top(1, v); }
            Op::Not => { let v = !self.pop().truthy(); push!(Bool(v)); } Op::BitNot => { at!(); let v = self.top(0).clone(); let v = self.numeric(&v)?; let r = match v { Big(b) => Big(Rc::new(b.not())), Num(n) => Num(!to_i32(n) as f64), v => v }; self.put_top(1, r); }
            Op::Typeof => { let v = self.pop(); let s = self.type_of(&v); push!(Value::s(s)); } Op::Inc(d) => { let v = self.pop(); push!(match v { Num(n) => Num(n + d as f64), Big(b) => Big(Rc::new(b.add(&(d as i64).into()))), v => v }); }
            Op::ToStr => { if let Str(_) = self.top(0) { return Ok(None); } at!(); let v = self.top(0).clone(); let s = self.to_str(&v)?; self.put_top(1, Str(s)); } Op::ToKey => { if let Str(_) | Num(_) | Sym(_) = self.top(0) { return Ok(None); } at!(); let v = self.top(0).clone(); let k = self.key(&v)?; let v = self.key_val(k); self.put_top(1, v); }
            Op::Cat(n) => { let l = self.stack.len() - n as usize; let mut s = JStr::latin(vec![]); for v in &self.stack[l..] { if let Str(x) = v { s = s.cat(x); } } if s.len() > MAX { return self.rerr("Invalid string length"); } self.put_top(n as usize, Str(s)); }
            Op::Tpl(i) => { let t = code.tpls[i as usize].clone(); let id = Rc::as_ptr(&t) as usize; let v = if let Some(v) = self.tpls.get(&id) { v.1.clone() } else { let c = t.cooked.iter().map(|x| x.clone().map(Str).unwrap_or(Undef)).collect(); let c = self.array(c); push!(c.clone()); let r = t.raw.iter().map(|x| Str(x.clone())).collect(); let r = self.array(r); let a = self.a.raw; let g = c.obj().unwrap(); self.freeze(r.obj().unwrap(), true); self.def_f(g, Key::A(a), r, 0); self.freeze(g, true); self.stack.pop(); self.tpls.insert(id, (t, c.clone())); c }; push!(v); }
            Op::Regex(b, f) => { at!(); let v = super::lib::new_regex(self, code.strs[b as usize].clone(), code.strs[f as usize].clone())?; push!(v); }
            Op::Jmp(t) => fr.pc = t as usize, Op::Loop(t) => { fr.pc = t as usize; self.safepoint()?; } Op::Jt(t) => if self.pop().truthy() { fr.pc = t as usize; }, Op::Jf(t) => if !self.pop().truthy() { fr.pc = t as usize; },
            Op::JtK(t) => if self.top(0).truthy() { fr.pc = t as usize; } else { self.stack.pop(); }, Op::JfK(t) => if !self.top(0).truthy() { fr.pc = t as usize; } else { self.stack.pop(); }, Op::JnnK(t) => if !self.top(0).nullish() { fr.pc = t as usize; } else { self.stack.pop(); },
            Op::Jnull(t) => if self.top(0).nullish() { self.stack.pop(); fr.pc = t as usize; }, Op::Jnull2(t) => if self.top(0).nullish() { self.stack.pop(); self.stack.pop(); fr.pc = t as usize; }, Op::Jdef(t) => if let Undef = self.top(0) { self.stack.pop(); } else { fr.pc = t as usize; },
            Op::Fn(i) => { let env = self.stack[base].clone(); let g = self.closure(code.fns[i as usize].clone(), env); push!(Obj(g)); }
            Op::Class(i, has) => {
                at!(); let sup = self.top(0).clone(); let (mut pp, mut cp) = (self.pr.obj, self.pr.fun);
                if has { if let Null = sup { pp = None; } else { if !self.is_ctor(&sup) { return self.terr("Class extends value is not a constructor or null"); } let a = self.a.prototype; pp = match self.get(&sup, Key::A(a))? { Obj(g) => Some(g), Null => None, _ => return self.terr("Class extends value does not have valid prototype property") }; cp = sup.obj(); } }
                let proto = self.alloc(Kind::Obj, pp); push!(Obj(proto)); let env = self.stack[base].clone(); let c = self.closure(code.fns[i as usize].clone(), env); { let o = self.om(c); o.proto = cp; if let Kind::Fn(f) = &mut o.k { f.class = true; f.derived = has; f.home = Obj(proto); } } self.unlazy_all(c);
                let (a, k) = (self.a.prototype, self.a.constructor); self.def_f(c, Key::A(a), Obj(proto), 0); self.def(proto, Key::A(k), Obj(c)); self.put_top(2, Obj(c)); push!(Obj(proto));
            }
            Op::Mem(kind, st) => { let f = self.pop(); let k = self.pop(); let t = self.top(if st { 1 } else { 0 }).obj().unwrap(); self.set_home(f.obj().unwrap(), t); self.fname(f.obj().unwrap(), &k, ["", "get ", "set "][kind as usize]); let k = self.key(&k)?; self.stack.push(f.clone()); match kind { 0 => self.def(t, k, f), 1 => self.accessor(t, k, Some(f), None, C), _ => self.accessor(t, k, None, Some(f), C) } self.stack.pop(); }
            Op::Field(9, _) => { let n = self.pop(); let c = self.top(1).obj().unwrap(); let a = self.a.name; self.def_f(c, Key::A(a), n, C); }
            Op::Field(kind, st) => { let f = self.pop(); let key = self.pop(); let (c, p) = (self.top(1).obj().unwrap(), self.top(0).obj().unwrap()); if let Obj(g) = f { self.set_home(g, if st { c } else { p }); if kind < 3 { self.fname(g, &key, ""); } } if let Kind::Fn(x) = &mut self.om(c).k { x.fields.push(Field { key, f, kind, st }); } }
            Op::Statics => { at!(); let c = self.top(0).clone(); let Kind::Fn(x) = &mut self.om(c.obj().unwrap()).k else { return Ok(None) }; let v: Vec<Field> = x.fields.iter().filter(|f| f.st).cloned().collect(); if !v.is_empty() { let l = self.stack.len(); for f in &v { self.stack.push(f.f.clone()); self.stack.push(f.key.clone()); } for m in [true, false] { for f in &v { if (f.kind < 3) == m { self.field(&c, f)?; } } } self.stack.truncate(l); if let Kind::Fn(x) = &mut self.om(c.obj().unwrap()).k { x.fields.retain(|f| !f.st); } } }
            Op::PushEnv(n) => { let up = self.stack[base].clone(); let g = self.alloc(Kind::Scope(Box::new((vec![Hole; n as usize], up))), None); self.stack[base] = Obj(g); } Op::PopEnv => { let g = self.stack[base].obj().unwrap(); if let Kind::Scope(s) = &self.o(g).k { self.stack[base] = s.1.clone(); } }
            Op::CopyEnv => { let g = self.stack[base].obj().unwrap(); if let Kind::Scope(s) = &self.o(g).k { let s = Box::new((s.0.clone(), s.1.clone())); let n = self.alloc(Kind::Scope(s), None); self.stack[base] = Obj(n); } }
            Op::Try(t) => { let env = self.stack[base].clone(); fr.tries.push((t, (self.stack.len() - base) as u32, env)); } Op::PopTry => { fr.tries.pop(); } Op::Throw => { at!(); return Err(self.pop()); }
            Op::Ret => { let v = self.pop(); return Ok(Some(Flow::Ret(v))); }
            // Конструктор наследника возвращает this, созданный в super()
            Op::RetNew => { let t = self.pop(); let v = self.pop(); if v.obj().is_some() { return Ok(Some(Flow::Ret(v))); } if let Hole = t { at!(); return Err(self.error("ReferenceError", "Must call super constructor in derived class before accessing 'this' or returning from derived constructor")); } return Ok(Some(Flow::Ret(t))); }
            Op::Iter(asy) => { at!(); let v = self.top(0).clone(); let g = self.iter(&v, asy)?; self.put_top(1, Obj(g)); }
            Op::Next(t) => { at!(); let g = self.top(0).obj().unwrap(); match self.step(g)? { Some(v) => push!(v), None => fr.pc = t as usize } }
            Op::NextA => { at!(); let g = self.top(0).obj().unwrap(); let r = self.rec(g); let (it, n) = (r.it.clone(), r.next.clone()); let v = self.call(&n, it, &[])?; push!(v); if !self.rec(g).asy { // синхронный итератор: ждём сами значения
                    let x = self.top(0).clone(); let (d, vn) = (self.a.done, self.a.value); let d = self.get(&x, Key::A(d))?.truthy(); let v = self.get(&x, Key::A(vn))?; let p = self.promise_of(&v)?; push!(Obj(p)); let q = self.promise(); push!(Obj(q)); let f = self.bound(|vm, _, a| { let d = vm.data(0).truthy(); let v = vm.arg(a, 0); Ok(vm.iter_result(v, d)) }, vec![Bool(d)]); push!(f.clone()); let (a, b) = self.resolvers(q); self.react(p, React::Js { ok: f, bad: Undef, res: a, rej: b }); self.put_top(4, Obj(q)); } }
            Op::Unpack(t) => { at!(); let x = self.top(0).clone(); let g = self.top(1).obj().unwrap(); match self.unpack(g, x)? { Some(v) => self.put_top(1, v), None => { self.stack.pop(); fr.pc = t as usize; } } }
            Op::Step => { at!(); let g = self.top(0).obj().unwrap(); let v = self.step(g)?.unwrap_or(Undef); push!(v); } Op::Rest => { at!(); let g = self.top(0).obj().unwrap(); let a = self.array(vec![]); push!(a.clone()); while let Some(v) = self.step(g)? { if let Kind::Array(x) = &mut self.om(a.obj().unwrap()).k { x.push(v); } } }
            Op::Close => { at!(); while let Some(v) = self.stack.last() { if v.obj().is_some_and(|g| matches!(self.o(g).k, Kind::Iter(_))) { break; } self.stack.pop(); } let g = self.top(0).obj().unwrap(); self.close(g)?; self.stack.pop(); }
            Op::IterThrow => { let e = self.top(0).clone(); let g = self.top(1).obj().unwrap(); let _ = self.close(g); return Err(e); } Op::ForIn => { at!(); let v = self.top(0).clone(); let g = self.for_in(v)?; self.put_top(1, Obj(g)); }
            Op::NeedObj => if self.top(0).nullish() { at!(); let n = if let Null = self.top(0) { "null" } else { "undefined" }; return self.terr(&format!("Cannot destructure '{n}' as it is {n}")); },
            Op::Start => return Ok(Some(Flow::Start)), Op::Yield(_) => { let v = self.pop(); return Ok(Some(Flow::Yield(v))); } Op::Await => { let v = self.pop(); return Ok(Some(Flow::Await(v))); }
            Op::Star(ret) => {
                // [итератор полученное (режим)]: первый вход — без режима
                at!(); let mode = if self.top(1).obj().is_some_and(|g| matches!(self.o(g).k, Kind::Iter(_))) { 0 } else if let Num(n) = self.pop() { n as u8 } else { 0 }; let (g, v) = (self.top(1).obj().unwrap(), self.top(0).clone()); let r = self.rec(g); if r.arr { let x = self.step(g)?; match x { Some(x) if mode == 0 => { self.stack.pop(); return Ok(Some(Flow::Yield(x))); } _ => { if mode == 1 { return Err(v); } self.put_top(2, if mode == 2 { v } else { Undef }); if mode == 2 { fr.pc = ret as usize; } return Ok(None); } } }
                let (it, n) = (r.it.clone(), r.next.clone()); let f = match mode { 0 => n, 1 => { let a = self.a.throw; self.get(&it, Key::A(a))? } _ => { let a = self.a.ret; self.get(&it, Key::A(a))? } }; if f.nullish() { if mode == 2 { self.put_top(2, v); fr.pc = ret as usize; return Ok(None); } let _ = self.close(g); return self.terr("The iterator does not provide a 'throw' method"); }
                let r = self.call(&f, it, &[v])?; if r.obj().is_none() { return self.terr("Iterator result is not an object"); } let a = self.a.done; push!(r.clone()); let d = self.get(&r, Key::A(a))?.truthy(); if d { let a = self.a.value; let v = self.get(&r, Key::A(a))?; self.put_top(3, v); if mode == 2 { fr.pc = ret as usize; } return Ok(None); } self.stack.pop(); self.stack.pop(); return Ok(Some(Flow::Star(r)));
            }
            Op::Import => { at!(); let v = self.top(0).clone(); let s = self.to_str(&v)?; let from = self.frames.last().map(|f| f.0.file.clone()).unwrap_or("".into()); let p = super::import(self, &s.s(), &from); self.put_top(1, Obj(p)); } Op::Meta => { let u = self.frames.last().map(|f| f.0.file.to_string()).unwrap_or_default(); let g = self.object(); self.set_s(g, "url", Value::s(&u)); push!(Obj(g)); }
            Op::SyntaxErr(i) => { at!(); let m = code.strs[i as usize].s(); return Err(self.error("SyntaxError", &m)); }
        }
        Ok(None)
    }
    fn set_home(&mut self, f: Gc, h: Gc) { if let Kind::Fn(c) = &mut self.om(f).k { if c.p.f.method && matches!(c.home, Undef) { c.home = Obj(h); } } }
    /// Имя для методов с вычисляемым ключом и аксессоров
    fn fname(&mut self, f: Gc, k: &Value, pre: &str) { let Kind::Fn(c) = &self.o(f).k else { return }; if !pre.is_empty() || c.p.f.name.is_none() { let n = match k { Sym(s) => format!("[{}]", self.syms[*s as usize].0.clone().map(|s| s.s()).unwrap_or_default()), Str(s) => s.s(), Num(n) => num_str(*n), _ => return }; let a = self.a.name; self.def_f(f, Key::A(a), Value::s(&format!("{pre}{n}")), C); } }
    pub fn copy_props(&mut self, t: Gc, s: &Value, ex: &[Key]) -> R<()> { if s.nullish() { return Ok(()); } let g = self.to_obj(s)?; for k in self.keys(g)? { if ex.contains(&k) { continue; } if let Some(x) = self.own(g, k)? { if x.f & EN != 0 { let v = if x.f & ACC != 0 || matches!(self.o(g).k, Kind::Proxy(_)) { self.get(&Obj(g), k)? } else { x.v }; self.def_f(t, k, v, ALL); } } } Ok(()) }
    pub fn numeric(&mut self, v: &Value) -> R { let p = self.to_prim(v, 2)?; if let Big(_) = p { return Ok(p); } Ok(Num(self.to_num(&p)?)) }
    pub fn bin(&mut self, b: Bin, x: &Value, y: &Value) -> R {
        match b {
            Bin::Seq => return Ok(Bool(strict_eq(x, y))), Bin::Sne => return Ok(Bool(!strict_eq(x, y))), Bin::Eq => return Ok(Bool(self.eq(x, y)?)), Bin::Ne => return Ok(Bool(!self.eq(x, y)?)),
            Bin::In => { let Obj(g) = y else { return self.terr("Cannot use 'in' operator to search for a key in a non-object") }; let k = self.key(x)?; return Ok(Bool(self.has(*g, k)?)); } Bin::Inst => return Ok(Bool(self.instance_of(x, y)?)),
            Bin::Add => { if let (Str(a), Num(n)) = (x, y) { if a.len() < MAX - 32 && *n >= 0.0 && *n == n.trunc() && *n < 1e15 { let b = Num(*n); let b = self.to_str(&b)?; return Ok(Str(a.cat(&b))); } } if let (Str(a), Str(b)) = (x, y) { if a.len() + b.len() > MAX { return self.rerr("Invalid string length"); } return Ok(Str(a.cat(b))); } let (a, b) = (self.to_prim(x, 0)?, self.to_prim(y, 0)?); if matches!(a, Str(_)) || matches!(b, Str(_)) { let (a, b) = (self.to_str(&a)?, self.to_str(&b)?); if a.len() + b.len() > MAX { return self.rerr("Invalid string length"); } return Ok(Str(a.cat(&b))); } return self.arith(Bin::Add, &a, &b); }
            Bin::Lt | Bin::Gt | Bin::Le | Bin::Ge => { let (a, c) = (self.to_prim(x, 2)?, self.to_prim(y, 2)?); if let (Str(p), Str(q)) = (&a, &c) { let o = p.cmp(q); return Ok(Bool(match b { Bin::Lt => o.is_lt(), Bin::Gt => o.is_gt(), Bin::Le => o.is_le(), _ => o.is_ge() })); } if let (Big(p), Big(q)) = (&a, &c) { return Ok(Bool(match b { Bin::Lt => p < q, Bin::Gt => p > q, Bin::Le => p <= q, _ => p >= q })); } let f = |s: &mut Self, v: &Value| if let Big(b) = v { Ok(b.to_f()) } else { s.to_num(v) }; let (p, q) = (f(self, &a)?, f(self, &c)?); return Ok(num_bin(b, p, q).unwrap()); }
            _ => {}
        }
        let a = self.numeric(x)?; let c = self.numeric(y)?; self.arith(b, &a, &c)
    }
    fn arith(&mut self, op: Bin, a: &Value, b: &Value) -> R {
        match (a, b) {
            (Big(x), Big(y)) => { let r = match op { Bin::Add => Some(x.add(y)), Bin::Sub => Some(x.sub(y)), Bin::Mul => x.mul(y), Bin::Div | Bin::Mod if y.zero() => return self.rerr("Division by zero"), Bin::Div => Some(x.div(y)), Bin::Mod => Some(x.rem(y)), Bin::Exp => { if y.is_neg() { return self.rerr("Exponent must be non-negative"); } x.pow(y) } Bin::Shl => x.shl(y), Bin::Shr => x.shr(y), Bin::And => Some(x.bit(y, |a, b| a & b)), Bin::Or => Some(x.bit(y, |a, b| a | b)), Bin::Xor => Some(x.bit(y, |a, b| a ^ b)), _ => return self.terr("BigInts have no unsigned right shift, use >> instead") }; match r { Some(r) => Ok(Big(Rc::new(r))), None => self.rerr("Maximum BigInt size exceeded") } }
            (Big(_), _) | (_, Big(_)) => self.terr("Cannot mix BigInt and other types, use explicit conversions"),
            _ => { let (x, y) = (self.to_num(a)?, self.to_num(b)?); Ok(num_bin(op, x, y).unwrap_or(Undef)) }
        }
    }
    /// Разбор и запуск текста; name попадает в стек вызовов
    pub fn eval(&mut self, src: &str, name: &str) -> R { match parse::parse(src, false) { Ok(p) => { let p = script(p, name, false, false); self.run(&p) } Err(e) => Err(self.error("SyntaxError", &e)) } }
}
pub fn skey(s: &JStr) -> Key { match s.index() { Some(i) => Key::I(i), None => Key::A(atom_j(s)) } }
/// Память, занятая процессом
pub fn memory() -> usize { use windows::Win32::System::{ProcessStatus::*, Threading::GetCurrentProcess}; let mut c = PROCESS_MEMORY_COUNTERS::default(); unsafe { let _ = GetProcessMemoryInfo(GetCurrentProcess(), &mut c, std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32); } c.PagefileUsage }
#[inline(always)] fn cmp(b: Bin, x: f64, y: f64) -> Option<bool> { Some(match b { Bin::Lt => x < y, Bin::Gt => x > y, Bin::Le => x <= y, Bin::Ge => x >= y, Bin::Seq | Bin::Eq => x == y, Bin::Sne | Bin::Ne => x != y, _ => return None }) }
/// Действие над двумя числами
#[inline(always)] fn calc(b: Bin, x: f64, y: f64) -> Option<f64> {
    Some(match b {
        Bin::Add => x + y, Bin::Sub => x - y, Bin::Mul => x * y, Bin::Div => x / y, Bin::Mod => if x >= 0.0 && y > 0.0 && x < 9e15 && y < 9e15 && x == x.trunc() && y == y.trunc() { (x as u64 % y as u64) as f64 } else { x % y }, Bin::Exp => js_pow(x, y),
        Bin::And => (to_i32(x) & to_i32(y)) as f64, Bin::Or => (to_i32(x) | to_i32(y)) as f64, Bin::Xor => (to_i32(x) ^ to_i32(y)) as f64, Bin::Shl => to_i32(x).wrapping_shl(to_i32(y) as u32 & 31) as f64, Bin::Shr => (to_i32(x) >> (to_i32(y) as u32 & 31)) as f64, Bin::Ushr => (to_i32(x) as u32 >> (to_i32(y) as u32 & 31)) as f64, _ => return None,
    })
}
fn num_bin(b: Bin, x: f64, y: f64) -> Option<Value> { calc(b, x, y).map(Num).or_else(|| cmp(b, x, y).map(Bool)) }
pub fn js_pow(x: f64, y: f64) -> f64 { if y.is_nan() || (x.abs() == 1.0 && y.is_infinite()) { f64::NAN } else { x.powf(y) } }
