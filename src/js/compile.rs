//! Компилятор AST в байткод стековой машины. Функции компилируются при первом вызове.
use super::{parse::*, str::*};
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Bin { Add, Sub, Mul, Div, Mod, Exp, Shl, Shr, Ushr, And, Or, Xor, Lt, Gt, Le, Ge, Eq, Ne, Seq, Sne, In, Inst }
#[derive(Clone, Copy, Debug)]
pub enum Op {
    Num(u32), Int(i32), Str(u32), Big(u32), Undef, Null, True, False, Hole, Pop, Dup, Dup2, Swap, /// a b c -> c a b
    Rot3, /// a b c d -> d a b c
    Rot4,
    Loc(u32), LocC(u32), SetLoc(u32), InitLoc(u32), ChkSet(u32), Tdz(u32), Env(u16, u32), EnvC(u16, u32), SetEnv(u16, u32), InitEnv(u16, u32), Hdr(u32),
    WHas(Atom), ToObj, Glob(Atom), GlobT(Atom), SetGlob(Atom), DeclVar(Atom), DeclLex(Atom), InitLex(Atom, bool), ConstErr(Atom),
    Get(Atom), GetM(Atom), Put(Atom), GetI, GetIM, PutI, Del(Atom), DelI, SGet(Atom), SGetI, SPutI, PGet, PGetM, PPut, PIn, NewPriv(Atom),
    Obj, Init(Atom), InitI, InitGet, InitSet, SetProto, Copy, CopyRest(u32), Arr, Push, PushHole, PushAll,
    Call(u32), CallV, New(u32), NewV, NewNt(u32), NewNtV, ProtoOf, RunFields,
    Bin(Bin), Neg, Plus, Not, BitNot, Typeof, Inc(i8), ToNum, ToStr, ToKey, Cat(u32), Tpl(u32), Regex(u32, u32),
    Jmp(u32), Loop(u32), Jt(u32), Jf(u32), JtK(u32), JfK(u32), JnnK(u32), Jnull(u32), Jnull2(u32), Jdef(u32),
    Fn(u32), Class(u32, bool), Mem(u8, bool), Field(u8, bool), Statics,
    PushEnv(u32), PopEnv, CopyEnv, Try(u32), PopTry, Throw, Ret, RetNew,
    Iter(bool), Next(u32), NextA, Unpack(u32), Step, Rest, Close, IterThrow, ForIn, NeedObj,
    Start, Yield(u32), Star(u32), Await, Import, Meta, SyntaxErr(u32),
    // Слитые пары: их создаёт fuse()
    BinI(Bin, i32), BinL(Bin, u32), BinJf(Bin, u32), IncL(i8, u32),
}
pub struct Tplt { pub cooked: Vec<Option<JStr>>, pub raw: Vec<JStr> }
#[derive(Default)]
pub struct Code { pub ops: Vec<Op>, pub nums: Vec<f64>, pub bigs: Vec<Rc<super::big::B>>, pub strs: Vec<JStr>, pub fns: Vec<Rc<Proto>>, pub tpls: Vec<Rc<Tplt>>, pub nloc: u32, pub env: u32, pub lines: Vec<(u32, u32)>, pub args: bool }
/// Функция до привязки к окружению
pub struct Proto { pub f: Rc<Func>, cs: Option<Rc<Cs>>, code: OnceCell<Rc<Code>>, pub src: Rc<str>, pub file: Rc<str>, pub native: bool, pub class_src: Option<(u32, u32)>, pub module: bool }
impl Proto {
    pub fn code(&self) -> Rc<Code> { self.code.get_or_init(|| { let c = Rc::new(function(self)); if self.f.redo > 0 || self.cs.is_none() { self.f.drop_ast(); } c }).clone() }
    pub fn body(&self) -> Rc<Body> { self.f.body(&self.src) }
    pub fn simple(&self) -> bool { !self.f.gen && !self.f.asy }
}
#[derive(Clone, Copy, Debug)]
enum Loc { Local(u32), Env(u32), Global }
struct V { loc: Loc, kind: DK }
/// Область видимости времени компиляции; живёт, пока есть нескомпилированные вложенные функции
struct Cs { v: HashMap<Atom, V>, up: Option<Rc<Cs>>, heap: bool, func: bool, /// 2 — область with, 1 — with есть снаружи
    with: u8 }
enum Ctl<'a> { Loop { labels: Vec<Atom>, brk: Vec<usize>, cont: Vec<usize>, is_loop: bool }, Env, Try, Iter, Val, Fin(&'a St) }
struct C<'a> { c: Code, cs: Rc<Cs>, ctl: Vec<Ctl<'a>>, chain: Vec<Vec<(usize, bool)>>, p: &'a Proto, labels: Vec<Atom>, res: Option<u32>, line: u32, sm: HashMap<JStr, u32> }

pub fn script(pr: Program, file: &str, module: bool, native: bool) -> Rc<Proto> { Rc::new(Proto { f: Rc::new(pr.f), cs: None, code: OnceCell::new(), src: pr.src, file: file.into(), native, class_src: None, module }) }
/// Имена верхнего уровня модуля в порядке ячеек его окружения
pub fn module_names(p: &Proto) -> Vec<Atom> { p.body().scope.d.iter().map(|d| d.name).collect() }

fn function(p: &Proto) -> Code {
    let f: &Func = &p.f; let a = p.body(); let a: &Body = &a; let top = p.cs.is_none();
    let mut c = C { c: Code::default(), cs: Rc::new(Cs { v: HashMap::new(), up: p.cs.clone(), heap: false, func: true, with: 0 }), ctl: vec![], chain: vec![], p, labels: vec![], res: None, line: 0, sm: HashMap::new() };
    c.c.nloc = a.params.len() as u32;
    let mut own: HashMap<Atom, u32> = HashMap::new(); for (i, x) in a.params.iter().enumerate() { if let Pat::Id(n) = x { own.insert(*n, i as u32); } }
    let glob = top && !p.module;
    c.scope(&a.scope, true, glob, &own); c.c.env = 0;
    if glob { let r = c.tmp(); c.res = Some(r); }
    if glob { for d in &a.scope.d { match d.kind { DK::Special => {} DK::Let | DK::Const => c.e(Op::DeclLex(d.name)), _ => c.e(Op::DeclVar(d.name)) } } }
    for d in &a.scope.d {
        if d.kind != DK::Special { continue; }
        if d.name == atom("this") { c.e(Op::Hdr(2)); } else if d.name == atom("%fn") || Some(d.name) == f.name && !special(d.name) { c.e(Op::Hdr(1)); } else if d.name == atom("new.target") { c.e(Op::Hdr(3)); } else { c.c.args = true; c.e(Op::Hdr(4)); }
        c.init(d.name);
    }
    for (i, x) in a.params.iter().enumerate() { if let Pat::Id(n) = x { if own.get(n) == Some(&(i as u32)) { match c.cs.v.get(n).map(|v| v.loc) { Some(Loc::Local(l)) if l == i as u32 => continue, _ => {} } } } c.e(Op::Loc(i as u32)); c.pat(x, Some(DK::Param)); }
    if let Some(r) = &a.rest { c.c.args = true; c.e(Op::Hdr(4)); c.e(Op::Int(a.params.len() as i32)); c.e(Op::CopyRest(u32::MAX)); c.pat(r, Some(DK::Param)); }
    if f.gen { c.e(Op::Start); }
    c.hoist(&a.body); if p.module { c.e(Op::Start); } for s in &a.body { c.st(s); }
    match c.res { Some(r) => c.e(Op::Loc(r)), None => c.e(Op::Undef) }
    c.leave_fn(); fuse(&mut c.c); c.c
}
fn target(o: &mut Op) -> Option<&mut u32> { use Op::*; match o { Jmp(t) | Loop(t) | Jt(t) | Jf(t) | JtK(t) | JfK(t) | JnnK(t) | Jnull(t) | Jnull2(t) | Jdef(t) | Try(t) | Next(t) | Unpack(t) | Yield(t) | Star(t) | BinJf(_, t) => Some(t), _ => None } }
/// Сливает частые последовательности в одну операцию. Внутрь последовательности не должны вести переходы.
fn fuse(c: &mut Code) {
    let n = c.ops.len(); let mut hot = vec![false; n + 1]; for o in &mut c.ops { if let Some(t) = target(o) { if let Some(h) = hot.get_mut(*t as usize) { *h = true; } } }
    let mut out = Vec::with_capacity(n); let mut map = vec![0u32; n + 1]; let mut i = 0;
    while i < n {
        use Op::*; let w = &c.ops[i..]; let clean = |k: usize| !hot[i + 1..i + k].iter().any(|x| *x); let set = |o: &Op, l: u32| matches!(o, ChkSet(x) | SetLoc(x) if *x == l);
        let (o, k) = match w {
            [Loc(l) | LocC(l), ToNum, Dup, Inc(d), Dup, s, Pop, Pop, ..] if set(s, *l) && clean(8) => (IncL(*d, *l), 8), [Loc(l) | LocC(l), ToNum, Inc(d), Dup, s, Pop, ..] if set(s, *l) && clean(6) => (IncL(*d, *l), 6),
            [Dup, s @ (ChkSet(_) | SetLoc(_) | SetEnv(..)), Pop, ..] if clean(3) => (*s, 3),
            [Bin(b), Jf(t), ..] if clean(2) => (BinJf(*b, *t), 2), [Int(x), Bin(b), ..] if clean(2) && !matches!(w.get(2), Some(Jf(_))) => (BinI(*b, *x), 2), [Loc(l), Bin(b), ..] if clean(2) && !matches!(w.get(2), Some(Jf(_))) => (BinL(*b, *l), 2),
            [o, ..] => (*o, 1), [] => break,
        };
        for q in i..i + k { map[q] = out.len() as u32; } out.push(o); i += k;
    }
    map[n] = out.len() as u32; for o in &mut out { if let Some(t) = target(o) { *t = map[(*t as usize).min(n)]; } } for l in &mut c.lines { l.0 = map[(l.0 as usize).min(n)]; } out.shrink_to_fit(); c.ops = out;
}
fn binop(s: &str) -> Bin { match s { "+" => Bin::Add, "-" => Bin::Sub, "*" => Bin::Mul, "/" => Bin::Div, "%" => Bin::Mod, "**" => Bin::Exp, "<<" => Bin::Shl, ">>" => Bin::Shr, ">>>" => Bin::Ushr, "&" => Bin::And, "|" => Bin::Or, "^" => Bin::Xor, "<" => Bin::Lt, ">" => Bin::Gt, "<=" => Bin::Le, ">=" => Bin::Ge, "==" => Bin::Eq, "!=" => Bin::Ne, "===" => Bin::Seq, "!==" => Bin::Sne, "in" => Bin::In, _ => Bin::Inst } }

impl<'a> C<'a> {
    fn e(&mut self, o: Op) { self.c.ops.push(o); }
    fn here(&self) -> u32 { self.c.ops.len() as u32 }
    fn j(&mut self, o: Op) -> usize { self.e(o); self.c.ops.len() - 1 }
    fn fix(&mut self, i: usize) { let h = self.here(); self.fix_to(i, h); }
    fn fix_to(&mut self, i: usize, h: u32) { use Op::*; match &mut self.c.ops[i] { Jmp(t) | Loop(t) | Jt(t) | Jf(t) | JtK(t) | JfK(t) | JnnK(t) | Jnull(t) | Jnull2(t) | Jdef(t) | Try(t) | Next(t) | Unpack(t) | Yield(t) | Star(t) => *t = h, _ => {} } }
    fn tmp(&mut self) -> u32 { self.c.nloc += 1; self.c.nloc - 1 }
    fn str(&mut self, s: &JStr) -> u32 { if let Some(&i) = self.sm.get(s) { return i; } self.c.strs.push(s.clone()); let i = self.c.strs.len() as u32 - 1; self.sm.insert(s.clone(), i); i }
    fn num(&mut self, n: f64) { if n == n.trunc() && n.abs() < 1e9 && !(n == 0.0 && n.is_sign_negative()) { self.e(Op::Int(n as i32)); } else { self.c.nums.push(n); let i = self.c.nums.len() as u32 - 1; self.e(Op::Num(i)); } }
    fn serr(&mut self, s: &str) { let i = self.str(&JStr::new(s)); self.e(Op::SyntaxErr(i)); }

    // ---------- Области видимости ----------
    fn scope(&mut self, s: &Scope, func: bool, glob: bool, own: &HashMap<Atom, u32>) -> bool {
        let mut v = HashMap::new(); let mut n = 0;
        for d in &s.d { let loc = if glob && d.kind != DK::Special { Loc::Global } else if d.cap { n += 1; Loc::Env(n - 1) } else if let Some(&i) = own.get(&d.name) { Loc::Local(i) } else { Loc::Local(self.tmp()) }; v.insert(d.name, V { loc, kind: d.kind }); }
        let up = if func { self.cs.up.clone() } else { Some(self.cs.clone()) };
        // Окружение модуля создаётся заранее, при связывании
        if n > 0 && !(func && self.p.module) { self.e(Op::PushEnv(n)); }
        // Ячейки let/const помечаются неинициализированными при каждом входе в блок
        for d in &s.d { if let (DK::Let | DK::Const, Some(V { loc: Loc::Local(l), .. })) = (d.kind, v.get(&d.name)) { let l = *l; self.e(Op::Tdz(l)); } }
        for d in &s.d { if let (DK::Var | DK::Fn | DK::Param, Some(V { loc: Loc::Env(i), .. })) = (d.kind, v.get(&d.name)) { let i = *i; self.e(Op::Undef); self.e(Op::InitEnv(0, i)); } }
        let with = if s.d.first().is_some_and(|d| d.name == atom("%with")) { 2 } else { up.as_ref().map_or(0, |u| u.with.min(1)) }; self.cs = Rc::new(Cs { v, up, heap: n > 0, func, with }); n > 0
    }
    fn enter(&mut self, s: &Scope) -> bool { let h = self.scope(s, false, false, &HashMap::new()); if h { self.ctl.push(Ctl::Env); } h }
    fn leave(&mut self, h: bool) { let up = self.cs.up.clone().unwrap(); self.cs = up; if h { self.ctl.pop(); self.e(Op::PopEnv); } }
    fn find(&self, a: Atom) -> Option<(Loc, u16, DK)> { let mut c = Some(&self.cs); let mut d = 0; while let Some(s) = c { if let Some(v) = s.v.get(&a) { return Some((v.loc, d, v.kind)); } if s.heap { d += 1; } c = s.up.as_ref(); } None }
    /// Глубины объектов with, которые могут перекрыть имя
    fn withs(&self, a: Atom) -> Vec<u16> {
        let mut o = vec![]; if self.cs.with == 0 || super::parse::special(a) || a.s().starts_with(['%', '#']) { return o; }
        let mut c = Some(&self.cs); let mut d = 0; while let Some(s) = c { if s.with == 0 || s.v.contains_key(&a) { break; } if s.with == 2 { o.push(d); } if s.heap { d += 1; } c = s.up.as_ref(); } o
    }
    /// Сначала ищет имя в объектах with, затем обычным путём. На стеке перед f лежит найденный объект
    fn within(&mut self, a: Atom, f: impl Fn(&mut Self), rest: impl FnOnce(&mut Self)) {
        let mut end = vec![]; for d in self.withs(a) { self.e(Op::Env(d, 0)); self.e(Op::WHas(a)); let j = self.j(Op::Jf(0)); f(self); end.push(self.j(Op::Jmp(0))); self.fix(j); self.e(Op::Pop); }
        rest(self); for j in end { self.fix(j); }
    }
    fn load(&mut self, a: Atom) { self.within(a, |c| c.e(Op::Get(a)), |c| c.load0(a)); }
    fn load0(&mut self, a: Atom) { match self.find(a) { Some((Loc::Local(l), _, k)) => self.e(if matches!(k, DK::Let | DK::Const) || k == DK::Special && a == atom("this") { Op::LocC(l) } else { Op::Loc(l) }), Some((Loc::Env(i), d, _)) => self.e(Op::EnvC(d, i)), _ if a == atom("undefined") => self.e(Op::Undef), _ => self.e(Op::Glob(a)) } }
    /// Значение на вершине стека снимается
    fn store(&mut self, a: Atom) { self.within(a, |c| { c.e(Op::Swap); c.e(Op::Put(a)); c.e(Op::Pop); }, |c| c.store0(a)); }
    fn store0(&mut self, a: Atom) {
        match self.find(a) {
            Some((_, _, DK::Const)) => { self.load0(a); self.e(Op::Pop); self.e(Op::ConstErr(a)); }
            Some((_, _, DK::Special)) => self.e(Op::Pop),
            Some((Loc::Local(l), _, k)) => { if k == DK::Let { self.e(Op::ChkSet(l)); } else { self.e(Op::SetLoc(l)); } }
            Some((Loc::Env(i), d, _)) => self.e(Op::SetEnv(d, i)),
            _ => self.e(Op::SetGlob(a)),
        }
    }
    fn init(&mut self, a: Atom) { match self.find(a) { Some((Loc::Local(l), _, _)) => self.e(Op::InitLoc(l)), Some((Loc::Env(i), d, _)) => self.e(Op::InitEnv(d, i)), Some((Loc::Global, _, k)) if matches!(k, DK::Let | DK::Const) => self.e(Op::InitLex(a, k == DK::Const)), _ => self.e(Op::SetGlob(a)) } }
    fn proto(&mut self, f: &Rc<Func>, class: Option<(u32, u32)>) -> u32 { hold(f); self.c.fns.push(Rc::new(Proto { f: f.clone(), cs: Some(self.cs.clone()), code: OnceCell::new(), src: self.p.src.clone(), file: self.p.file.clone(), native: self.p.native, class_src: class, module: false })); self.c.fns.len() as u32 - 1 }
    fn closure(&mut self, f: &Rc<Func>) { let i = self.proto(f, None); self.e(Op::Fn(i)); }
    /// Объявления функций поднимаются в начало блока
    fn hoist(&mut self, v: &'a [St]) { for s in v { match s { St::Fn(f) => { self.closure(f); self.init(f.name.unwrap()); } St::Label(a, b) if *a == atom("%export") => if let St::Block(_, v) = &**b { self.hoist(v); }, _ => {} } } }

    // ---------- Инструкции ----------
    fn body(&mut self, v: &'a [St]) { self.hoist(v); for s in v { self.st(s); } }
    fn unwind(&mut self, from: usize) {
        // Код finally встраивается в каждый выход из блока
        let mut i = self.ctl.len();
        while i > from { i -= 1; match &self.ctl[i] { Ctl::Env => self.e(Op::PopEnv), Ctl::Try => self.e(Op::PopTry), Ctl::Iter => self.e(Op::Close), Ctl::Val => self.e(Op::Pop), Ctl::Loop { .. } => {} Ctl::Fin(f) => { let f: &'a St = f; self.e(Op::PopTry); let rest = self.ctl.split_off(i); let cs = self.cs.clone(); if self.c.ops.len() < 4_000_000 { self.fin(f, &rest); } self.cs = cs; self.ctl.extend(rest); } } }
    }
    /// finally выполняется в области видимости, где записан, а не там, откуда выходим
    fn fin(&mut self, f: &'a St, rest: &[Ctl]) { let mut n = rest.iter().filter(|c| matches!(c, Ctl::Env)).count(); let mut cs = self.cs.clone(); while n > 0 { if cs.heap { n -= 1; } cs = cs.up.clone().unwrap(); } self.cs = cs; self.st(f); }
    fn ret(&mut self) { if self.ctl.iter().any(|c| matches!(c, Ctl::Iter | Ctl::Fin(_))) { let t = self.tmp(); self.e(Op::SetLoc(t)); self.unwind(0); self.e(Op::Loc(t)); } self.leave_fn(); }
    fn leave_fn(&mut self) { if self.p.f.ctor == 2 { match self.find(atom("this")) { Some((Loc::Local(l), _, _)) => self.e(Op::Loc(l)), Some((Loc::Env(i), d, _)) => self.e(Op::Env(d, i)), _ => {} } self.e(Op::RetNew); } else { self.e(Op::Ret); } }
    fn begin(&mut self, is_loop: bool) { let labels = std::mem::take(&mut self.labels); self.ctl.push(Ctl::Loop { labels, brk: vec![], cont: vec![], is_loop }); }
    fn conts(&mut self) { let h = self.here(); let v = self.ctl.iter_mut().rev().find_map(|c| if let Ctl::Loop { cont, is_loop: true, .. } = c { Some(std::mem::take(cont)) } else { None }).unwrap_or_default(); for i in v { self.fix_to(i, h); } }
    fn end(&mut self) { if let Some(Ctl::Loop { brk, .. }) = self.ctl.pop() { for i in brk { self.fix(i); } } }
    fn jump(&mut self, l: Option<Atom>, cont: bool) {
        let t = self.ctl.iter().rposition(|c| if let Ctl::Loop { labels, is_loop, .. } = c { match l { Some(l) => labels.contains(&l) && (!cont || *is_loop), None => *is_loop || (!cont && labels.is_empty()) } } else { false });
        let Some(t) = t else { return self.serr("Illegal break or continue statement") };
        self.unwind(t + 1); let j = self.j(Op::Jmp(0)); if let Ctl::Loop { brk, cont: c, .. } = &mut self.ctl[t] { if cont { c.push(j) } else { brk.push(j) } }
    }
    fn st(&mut self, s: &'a St) {
        match s {
            St::Line(l) => { if *l != self.line { self.line = *l; let h = self.here(); self.c.lines.push((h, *l)); } }
            St::Expr(x) => { self.ex(x); match self.res { Some(r) => self.e(Op::SetLoc(r)), None => self.e(Op::Pop) } }
            St::Empty | St::Import(..) | St::ExportFrom(..) | St::ExportAll(_) | St::Export(_) => {}
            St::Var(k, v) => for (p, i) in v { match i { Some(i) => { self.ex(i); self.pat(p, Some(*k)); } None if *k != DK::Var => { self.e(Op::Undef); self.pat(p, Some(*k)); } None => {} } },
            St::Fn(f) => { let n = f.name.unwrap(); if !self.cs.func { let mut c = Some(self.cs.clone()); let mut d = 0; while let Some(s) = c { if s.func { if let Some(v) = s.v.get(&n) { let l = v.loc; if matches!(v.kind, DK::Var) { self.load(n); match l { Loc::Local(l) => self.e(Op::SetLoc(l)), Loc::Env(i) => self.e(Op::SetEnv(d, i)), Loc::Global => self.e(Op::SetGlob(n)) } } } break; } if s.heap { d += 1; } c = s.up.clone(); } } }
            St::Class(c) => { self.class(c); self.init(c.name.unwrap()); }
            St::If(c, a, b) => { self.ex(c); let j = self.j(Op::Jf(0)); self.st(a); if let Some(b) = b { let k = self.j(Op::Jmp(0)); self.fix(j); self.st(b); self.fix(k); } else { self.fix(j); } }
            St::With(o, sc, b) => { self.ex(o); self.e(Op::ToObj); let h = self.enter(sc); self.e(Op::InitEnv(0, 0)); self.st(b); self.leave(h); }
            St::Block(sc, v) => { let h = self.enter(sc); self.body(v); self.leave(h); }
            St::While(c, b) => { self.begin(true); let h = self.here(); self.ex(c); let j = self.j(Op::Jf(0)); self.st(b); self.conts(); self.e(Op::Loop(h)); self.fix(j); self.end(); }
            St::Do(b, c) => { self.begin(true); let h = self.here(); self.st(b); self.conts(); self.ex(c); let j = self.j(Op::Jf(0)); self.e(Op::Loop(h)); self.fix(j); self.end(); }
            St::For(sc, i, c, u, b) => {
                let lb = std::mem::take(&mut self.labels); let h = self.enter(sc); if let Some(i) = i { match &**i { St::Expr(x) => { self.ex(x); self.e(Op::Pop); } s => self.st(s) } }
                self.labels = lb; self.begin(true); let t = self.here(); let j = c.as_ref().map(|c| { self.ex(c); self.j(Op::Jf(0)) }); self.st(b); self.conts(); if h { self.e(Op::CopyEnv); }
                if let Some(u) = u { self.ex(u); self.e(Op::Pop); } self.e(Op::Loop(t)); if let Some(j) = j { self.fix(j); } self.end(); self.leave(h);
            }
            St::ForIn(sc, k, p, x, b) => { let lb = std::mem::take(&mut self.labels); let h = self.enter(sc); self.ex(x); self.leave(h); self.e(Op::ForIn); self.labels = lb; self.each(sc, *k, p, b, false); }
            St::ForOf(sc, k, p, x, b, aw) => { let lb = std::mem::take(&mut self.labels); let h = self.enter(sc); self.ex(x); self.leave(h); self.e(Op::Iter(*aw)); self.labels = lb; self.each(sc, *k, p, b, *aw); }
            St::Ret(x) => { match x { Some(x) => self.ex(x), None => self.e(Op::Undef) } if self.p.f.asy && self.p.f.gen { self.e(Op::Await); } self.ret(); }
            St::Break(l) => self.jump(*l, false), St::Cont(l) => self.jump(*l, true),
            St::Throw(x) => { self.ex(x); self.e(Op::Throw); }
            St::Try(b, c, f) => {
                let fj = f.as_ref().map(|f| { let j = self.j(Op::Try(0)); self.ctl.push(Ctl::Fin(f)); j });
                if let Some((sc, p, v)) = c {
                    let j = self.j(Op::Try(0)); self.ctl.push(Ctl::Try); self.st(b); self.ctl.pop(); self.e(Op::PopTry); let k = self.j(Op::Jmp(0)); self.fix(j);
                    self.ctl.push(Ctl::Val); let h = self.scope(sc, false, false, &HashMap::new()); self.ctl.pop(); if h { self.ctl.push(Ctl::Env); }
                    match p { Some(p) => self.pat(p, Some(DK::Let)), None => self.e(Op::Pop) } self.body(v); self.leave(h); self.fix(k);
                } else { self.st(b); }
                if let (Some(j), Some(f)) = (fj, f) { self.ctl.pop(); self.e(Op::PopTry); self.st(f); let k = self.j(Op::Jmp(0)); self.fix(j); self.ctl.push(Ctl::Val); self.st(f); self.ctl.pop(); self.e(Op::Throw); self.fix(k); }
            }
            St::Switch(d, sc, v) => {
                self.ex(d); let t = self.tmp(); self.e(Op::SetLoc(t)); let labels = std::mem::take(&mut self.labels); self.ctl.push(Ctl::Loop { labels: vec![], brk: vec![], cont: vec![], is_loop: false }); if !labels.is_empty() { self.ctl.insert(self.ctl.len() - 1, Ctl::Loop { labels: labels.clone(), brk: vec![], cont: vec![], is_loop: false }); }
                let h = self.enter(sc); for c in v { self.hoist(&c.1); }
                let mut js = vec![]; for (x, _) in v { if let Some(x) = x { self.e(Op::Loc(t)); self.ex(x); self.e(Op::Bin(Bin::Seq)); js.push(self.j(Op::Jt(0))); } else { js.push(usize::MAX); } }
                let dj = self.j(Op::Jmp(0)); let mut has = false; for (i, (_, b)) in v.iter().enumerate() { if js[i] == usize::MAX { self.fix(dj); has = true; } else { self.fix(js[i]); } for s in b { self.st(s); } } if !has { self.fix(dj); }
                // break ведёт сразу за блок: окружение он снимает сам
                self.leave(h); self.end(); if !labels.is_empty() { self.end(); }
            }
            St::Label(a, b) if *a == atom("%export") => { if let St::Block(_, v) = &**b { for s in v { self.st(s); } } }
            St::Label(a, b) => { self.labels.push(*a); let mut x = &**b; while let St::Label(_, y) = x { x = y; } if matches!(x, St::For(..) | St::ForIn(..) | St::ForOf(..) | St::While(..) | St::Do(..) | St::Switch(..)) || matches!(**b, St::Label(..)) { self.st(b); self.labels.clear(); } else { let labels = std::mem::take(&mut self.labels); self.ctl.push(Ctl::Loop { labels, brk: vec![], cont: vec![], is_loop: false }); self.st(b); self.end(); } }
        }
    }
    /// Общая часть for-in и for-of; итератор на стеке
    fn each(&mut self, sc: &'a Scope, k: Option<DK>, p: &'a Pat, b: &'a St, aw: bool) {
        self.begin(true); let outer = self.ctl.pop().unwrap(); 
        // break снимает итератор, continue — нет: цикл лежит под итератором, а метка continue разрешается внутри
        self.ctl.push(outer); let base = self.ctl.len() - 1;
        self.ctl.push(Ctl::Iter); let tj = self.j(Op::Try(0)); self.ctl.push(Ctl::Try);
        let labels = if let Ctl::Loop { labels, .. } = &self.ctl[base] { labels.clone() } else { vec![] };
        let top = self.here(); let nj = if aw { self.e(Op::NextA); self.e(Op::Await); self.j(Op::Unpack(0)) } else { self.j(Op::Next(0)) };
        // Внутренняя «петля» принимает только continue
        self.ctl.push(Ctl::Loop { labels, brk: vec![], cont: vec![], is_loop: true });
        let inner = self.ctl.len() - 1; let h = self.enter(sc); self.pat(p, k); self.st(b); self.leave(h);
        let (bk, ct) = if let Ctl::Loop { brk, cont, .. } = &mut self.ctl[inner] { (std::mem::take(brk), std::mem::take(cont)) } else { (vec![], vec![]) };
        for i in ct { self.fix(i); } self.e(Op::Loop(top)); self.ctl.pop();
        if !bk.is_empty() { for i in bk { self.fix(i); } self.e(Op::PopTry); self.e(Op::Close); let j = self.j(Op::Jmp(0)); if let Ctl::Loop { brk, .. } = &mut self.ctl[base] { brk.push(j); } }
        self.ctl.pop(); self.ctl.pop(); self.fix(nj); self.e(Op::PopTry); self.e(Op::Pop); let j = self.j(Op::Jmp(0)); self.fix(tj); self.e(Op::IterThrow); self.fix(j); self.end();
    }

    // ---------- Шаблоны ----------
    /// Снимает значение со стека и раскладывает его. k: None — присваивание
    fn pat(&mut self, p: &'a Pat, k: Option<DK>) {
        match p {
            Pat::Id(a) => match k { Some(DK::Var) | None => self.store_fn(*a, k), Some(_) => self.init(*a) },
            Pat::Mem(x) => self.put(x),
            Pat::Def(p, d) => { let j = self.j(Op::Jdef(0)); self.ex(d); self.fix(j); self.pat(p, k); }
            Pat::Arr(v, r) => { self.e(Op::Iter(false)); for x in v { self.e(Op::Step); match x { Some(p) => self.pat(p, k), None => self.e(Op::Pop) } } if let Some(r) = r { self.e(Op::Rest); self.pat(r, k); } self.e(Op::Close); }
            Pat::Obj(v, r) => {
                self.e(Op::NeedObj); let mut keys = 0;
                if r.is_some() { let t = self.tmp(); self.e(Op::SetLoc(t)); for (pk, p) in v { self.key(pk); self.e(Op::ToKey); self.e(Op::Dup); self.e(Op::Loc(t)); self.e(Op::Swap); self.e(Op::GetI); self.pat(p, k); keys += 1; } self.e(Op::Loc(t)); self.e(Op::CopyRest(keys)); self.pat(r.as_ref().unwrap(), k); }
                else { for (pk, p) in v { self.e(Op::Dup); match pk { Pk::N(a) => self.e(Op::Get(*a)), pk => { self.key(pk); self.e(Op::GetI); } } self.pat(p, k); } self.e(Op::Pop); }
            }
        }
    }
    /// var x = ... внутри catch(x) и подобных: пишем туда, куда указывает имя
    fn store_fn(&mut self, a: Atom, _k: Option<DK>) { self.store(a) }
    fn key(&mut self, k: &'a Pk) { match k { Pk::N(a) => { let i = self.str(&a.j()); self.e(Op::Str(i)); } Pk::C(x) => self.ex(x), Pk::Num(n) => self.num(*n), Pk::Priv(a) => self.load(*a) } }
    /// [значение] -> [] запись в обращение к свойству
    fn put(&mut self, x: &'a E) {
        match x {
            E::Paren(x) => self.put(x), E::Id(a) => self.store(*a),
            E::Dot(o, a, _) => { self.ex(o); self.e(Op::Swap); self.e(Op::Put(*a)); self.e(Op::Pop); }
            E::Idx(o, k, _) => { self.ex(o); self.e(Op::Swap); self.ex(k); self.e(Op::Swap); self.e(Op::PutI); self.e(Op::Pop); }
            E::PDot(o, a, _) => { self.ex(o); self.e(Op::Swap); self.load(*a); self.e(Op::Swap); self.e(Op::PPut); self.e(Op::Pop); }
            E::SDot(a) => { let i = self.str(&a.j()); self.e(Op::Str(i)); self.e(Op::Swap); self.sput(); self.e(Op::Pop); }
            E::SIdx(k) => { self.ex(k); self.e(Op::Swap); self.sput(); self.e(Op::Pop); }
            _ => self.serr("Invalid assignment target"),
        }
    }
    /// [ключ значение] -> [значение]; this и %fn добавляются
    fn sput(&mut self) { self.load(atom("this")); self.load(atom("%fn")); self.e(Op::SPutI); }

    // ---------- Выражения ----------
    fn ex(&mut self, x: &'a E) {
        match x {
            E::Num(n) => self.num(*n), E::Big(n) => { self.c.bigs.push(n.clone()); let i = self.c.bigs.len() as u32 - 1; self.e(Op::Big(i)); }
            E::Str(s) => { let i = self.str(s); self.e(Op::Str(i)); } E::Bool(b) => self.e(if *b { Op::True } else { Op::False }), E::Null => self.e(Op::Null), E::Id(a) => self.load(*a), E::Paren(x) => self.ex(x),
            E::Tpl(q, v) => { let n = q.len() + v.len(); for (i, s) in q.iter().enumerate() { let k = self.str(s); self.e(Op::Str(k)); if let Some(x) = v.get(i) { self.ex(x); self.e(Op::ToStr); } } if n > 1 { self.e(Op::Cat(n as u32)); } }
            E::Tag(f, q, v) => { self.callee(f); self.c.tpls.push(Rc::new(Tplt { cooked: q.iter().map(|x| x.0.clone()).collect(), raw: q.iter().map(|x| x.1.clone()).collect() })); let i = self.c.tpls.len() as u32 - 1; self.e(Op::Tpl(i)); for x in v { self.ex(x); } self.e(Op::Call(v.len() as u32 + 1)); }
            E::Re(b, f) => { let (b, f) = (self.str(b), self.str(f)); self.e(Op::Regex(b, f)); }
            E::Arr(v) => { self.e(Op::Arr); for x in v { match x { None => self.e(Op::PushHole), Some(E::Spread(x)) => { self.ex(x); self.e(Op::PushAll); } Some(x) => { self.ex(x); self.e(Op::Push); } } } }
            E::Obj(v) => {
                self.e(Op::Obj);
                for p in v { match p {
                    Prop::Spread(x) => { self.ex(x); self.e(Op::Copy); }
                    Prop::Kv(Pk::N(a), x) if *a == atom("__proto__") && !matches!(x, E::Fn(f) if f.method) && !matches!(x, E::Id(b) if b == a) => { self.ex(x); self.e(Op::SetProto); }
                    Prop::Kv(Pk::N(a), x) => { self.ex(x); self.e(Op::Init(*a)); }
                    Prop::Kv(k, x) => { self.key(k); self.e(Op::ToKey); self.ex(x); self.e(Op::InitI); }
                    Prop::Get(k, f) => { self.key(k); self.e(Op::ToKey); self.closure(f); self.e(Op::InitGet); } Prop::Set(k, f) => { self.key(k); self.e(Op::ToKey); self.closure(f); self.e(Op::InitSet); }
                } }
            }
            E::Fn(f) => self.closure(f), E::Class(c) => self.class(c),
            E::Un(op, x) => match *op {
                "typeof" => { let mut y = &**x; while let E::Paren(z) = y { y = z; } if let E::Id(a) = y { if self.find(*a).is_none_or(|f| matches!(f.0, Loc::Global)) { let a = *a; self.within(a, |c| c.e(Op::Get(a)), |c| c.e(Op::GlobT(a))); self.e(Op::Typeof); return; } } self.ex(x); self.e(Op::Typeof); }
                "void" => { self.ex(x); self.e(Op::Pop); self.e(Op::Undef); }
                "delete" => { let mut y = &**x; while let E::Paren(z) = y { y = z; } self.del(y); }
                "!" => { self.ex(x); self.e(Op::Not); } "-" => { self.ex(x); self.e(Op::Neg); } "+" => { self.ex(x); self.e(Op::Plus); } _ => { self.ex(x); self.e(Op::BitNot); }
            },
            E::Bin(op, a, b) => { self.ex(a); self.ex(b); self.e(Op::Bin(binop(op))); }
            E::Logic(op, a, b) => { self.ex(a); let j = self.j(match *op { "&&" => Op::JfK(0), "||" => Op::JtK(0), _ => Op::JnnK(0) }); self.ex(b); self.fix(j); }
            E::Cond(c, a, b) => { self.ex(c); let j = self.j(Op::Jf(0)); self.ex(a); let k = self.j(Op::Jmp(0)); self.fix(j); self.ex(b); self.fix(k); }
            E::Seq(v) => { for (i, x) in v.iter().enumerate() { self.ex(x); if i + 1 < v.len() { self.e(Op::Pop); } } }
            E::Set(p, v) => match &**p {
                Pat::Id(a) => { self.ex(v); self.e(Op::Dup); self.store(*a); }
                Pat::Mem(E::Dot(o, a, _)) => { self.ex(o); self.ex(v); self.e(Op::Put(*a)); }
                Pat::Mem(E::Idx(o, k, _)) => { self.ex(o); self.ex(k); self.ex(v); self.e(Op::PutI); }
                Pat::Mem(E::PDot(o, a, _)) => { self.ex(o); self.load(*a); self.ex(v); self.e(Op::PPut); }
                p => { self.ex(v); self.e(Op::Dup); self.pat(p, None); }
            },
            E::OpSet(op, t, v) => {
                let logic = matches!(*op, "&&" | "||" | "??"); let n = self.refer(t);
                if logic { let j = self.j(match *op { "&&" => Op::JfK(0), "||" => Op::JtK(0), _ => Op::JnnK(0) }); self.ex(v); self.assign_ref(t); let k = self.j(Op::Jmp(0)); self.fix(j); for _ in 0..n { self.e(Op::Swap); self.e(Op::Pop); } self.fix(k); }
                else { self.ex(v); self.e(Op::Bin(binop(op))); self.assign_ref(t); }
            }
            E::Upd(pre, d, t) => {
                let n = self.refer(t); self.e(Op::ToNum); if *pre { self.e(Op::Inc(*d as i8)); self.assign_ref(t); }
                else { match n { 0 => self.e(Op::Dup), 1 => { self.e(Op::Dup); self.e(Op::Rot3); } _ => { self.e(Op::Dup); self.e(Op::Rot4); } } self.e(Op::Inc(*d as i8)); self.assign_ref(t); self.e(Op::Pop); }
            }
            E::Dot(o, a, opt) => { self.ex(o); self.opt(*opt); self.e(Op::Get(*a)); }
            E::Idx(o, k, opt) => { self.ex(o); self.opt(*opt); self.ex(k); self.e(Op::GetI); }
            E::PDot(o, a, opt) => { self.ex(o); self.opt(*opt); self.load(*a); self.e(Op::PGet); }
            E::PIn(a, x) => { self.load(*a); self.ex(x); self.e(Op::PIn); }
            E::SDot(a) => { self.load(atom("this")); self.load(atom("%fn")); self.e(Op::SGet(*a)); }
            E::SIdx(k) => { self.load(atom("this")); self.load(atom("%fn")); self.ex(k); self.e(Op::SGetI); }
            E::Chain(x) => { self.chain.push(vec![]); self.ex(x); let v = self.chain.pop().unwrap(); let j = self.j(Op::Jmp(0)); for (i, _) in v { self.fix(i); } self.e(Op::Undef); self.fix(j); }
            E::Call(f, a, opt) => { self.callee(f); if *opt { let j = self.j(Op::Jnull2(0)); if let Some(c) = self.chain.last_mut() { c.push((j, true)); } } if self.args(a) { self.e(Op::Call(a.len() as u32)); } else { self.e(Op::CallV); } }
            E::New(f, a) => { self.ex(f); if self.args(a) { self.e(Op::New(a.len() as u32)); } else { self.e(Op::NewV); } }
            E::SCall(a) => { let nt = atom("new.target"); self.load(atom("%fn")); self.e(Op::ProtoOf); let s = self.args(a); self.load(nt); self.e(if s { Op::NewNt(a.len() as u32) } else { Op::NewNtV }); self.e(Op::Dup); self.init(atom("this")); self.e(Op::Dup); self.load(atom("%fn")); self.e(Op::RunFields); }
            E::Yield(x, star) => {
                match x { Some(x) => self.ex(x), None => self.e(Op::Undef) } let asy = self.p.f.asy;
                if *star && asy { // yield* в асинхронном генераторе: пересылка значений по одному
                    self.e(Op::Iter(true)); let top = self.here(); self.e(Op::NextA); self.e(Op::Await); let u = self.j(Op::Unpack(0)); let y = self.j(Op::Yield(0)); self.e(Op::Pop); self.e(Op::Loop(top)); self.fix(y); self.ctl.push(Ctl::Iter); self.ret(); self.ctl.pop(); self.fix(u); self.e(Op::Pop); self.e(Op::Undef);
                } else { let y = if *star { self.e(Op::Iter(false)); self.e(Op::Undef); self.j(Op::Star(0)) } else { if asy { self.e(Op::Await); } self.j(Op::Yield(0)) }; let k = self.j(Op::Jmp(0)); self.fix(y); if asy { self.e(Op::Await); } self.ret(); self.fix(k); }
            }
            E::Await(x) => { self.ex(x); self.e(Op::Await); }
            E::Import(x) => { self.ex(x); self.e(Op::Import); } E::Meta => self.e(Op::Meta),
            E::Spread(_) | E::Cover(..) => self.serr("Invalid shorthand property initializer"),
        }
    }
    fn opt(&mut self, o: bool) { if o { let j = self.j(Op::Jnull(0)); if let Some(c) = self.chain.last_mut() { c.push((j, false)); } } }
    fn del(&mut self, x: &'a E) { match x { E::Dot(o, a, opt) => { self.ex(o); self.opt(*opt); self.e(Op::Del(*a)); } E::Idx(o, k, opt) => { self.ex(o); self.opt(*opt); self.ex(k); self.e(Op::DelI); } E::Chain(x) => { self.chain.push(vec![]); self.del(x); let v = self.chain.pop().unwrap(); let j = self.j(Op::Jmp(0)); for (i, _) in v { self.fix(i); } self.e(Op::True); self.fix(j); } E::Id(a) if self.find(*a).is_none() => { self.e(Op::Glob(atom("globalThis"))); self.e(Op::Del(*a)); } E::Id(_) => self.e(Op::False), x => { self.ex(x); self.e(Op::Pop); self.e(Op::True); } } }
    /// [] -> [this функция]
    fn callee(&mut self, f: &'a E) {
        match f {
            E::Dot(o, a, opt) => { self.ex(o); self.opt(*opt); self.e(Op::GetM(*a)); }
            E::Idx(o, k, opt) => { self.ex(o); self.opt(*opt); self.ex(k); self.e(Op::GetIM); }
            E::PDot(o, a, opt) => { self.ex(o); self.opt(*opt); self.load(*a); self.e(Op::PGetM); }
            E::SDot(_) | E::SIdx(_) => { self.load(atom("this")); self.ex(f); }
            E::Paren(x) if matches!(**x, E::Dot(..) | E::Idx(..)) => self.callee(x),
            E::Paren(x) if matches!(**x, E::Chain(_)) => self.callee(x),
            E::Chain(x) if matches!(**x, E::Dot(..) | E::Idx(..) | E::PDot(..)) => { self.chain.push(vec![]); self.callee(x); let v = self.chain.pop().unwrap(); let j = self.j(Op::Jmp(0)); for (i, _) in v { self.fix(i); } self.e(Op::Undef); self.e(Op::Undef); self.fix(j); }
            E::Id(a) if self.cs.with > 0 => { let a = *a; self.within(a, |c| c.e(Op::GetM(a)), |c| { c.e(Op::Undef); c.load0(a); }); }
            f => { self.e(Op::Undef); self.ex(f); }
        }
    }
    /// true — аргументы на стеке по одному, false — собраны в массив
    fn args(&mut self, a: &'a [E]) -> bool { if a.iter().any(|x| matches!(x, E::Spread(_))) { self.e(Op::Arr); for x in a { if let E::Spread(x) = x { self.ex(x); self.e(Op::PushAll); } else { self.ex(x); self.e(Op::Push); } } false } else { for x in a { self.ex(x); } true } }
    /// Кладёт составляющие ссылки (0, 1 или 2 значения) и её текущее значение
    fn refer(&mut self, t: &'a E) -> usize {
        match t {
            E::Paren(x) => self.refer(x), E::Id(a) => { self.load(*a); 0 }
            E::Dot(o, a, _) => { self.ex(o); self.e(Op::Dup); self.e(Op::Get(*a)); 1 }
            E::Idx(o, k, _) => { self.ex(o); self.ex(k); self.e(Op::ToKey); self.e(Op::Dup2); self.e(Op::GetI); 2 }
            E::PDot(o, a, _) => { self.ex(o); self.load(*a); self.e(Op::Dup2); self.e(Op::PGet); 2 }
            E::SDot(a) => { let i = self.str(&a.j()); self.e(Op::Str(i)); self.ex(t); 1 }
            E::SIdx(k) => { self.ex(k); self.e(Op::ToKey); let tmp = self.tmp(); self.e(Op::Dup); self.e(Op::SetLoc(tmp)); self.load(atom("this")); self.load(atom("%fn")); self.e(Op::Loc(tmp)); self.e(Op::SGetI); 1 }
            _ => { self.serr("Invalid assignment target"); 0 }
        }
    }
    /// [ссылка значение] -> [значение]
    fn assign_ref(&mut self, t: &'a E) { match t { E::Paren(x) => self.assign_ref(x), E::Id(a) => { self.e(Op::Dup); self.store(*a); } E::Dot(_, a, _) => self.e(Op::Put(*a)), E::Idx(..) => self.e(Op::PutI), E::PDot(..) => self.e(Op::PPut), _ => self.sput() } }
    fn class(&mut self, c: &'a Class) {
        let h = self.enter(&c.scope);
        for d in &c.scope.d { if d.name.j().at(0) == Some(35) { self.e(Op::NewPriv(d.name)); self.init(d.name); } }
        match &c.sup { Some(x) => self.ex(x), None => self.e(Op::Undef) }
        // Без явного конструктора подставляется пустой; для наследников он передаёт аргументы дальше
        let f = c.ctor.clone().unwrap_or_else(|| Rc::new(Func { name: c.name, strict: true, method: true, ctor: if c.sup.is_some() { 3 } else { 1 }, ..Default::default() }));
        let f = if f.name == c.name { f } else { c.ctor.clone().unwrap_or(f) }; let i = self.proto(&f, Some(c.src)); self.e(Op::Class(i, c.sup.is_some()));
        if let Some(n) = c.name { let i = self.str(&n.j()); self.e(Op::Str(i)); self.e(Op::Field(9, true)); }
        for m in &c.mem {
            let (k, f, st, kind) = match m { Mem::Method(k, f, s) => (Some(k), Some(f), *s, 0), Mem::Get(k, f, s) => (Some(k), Some(f), *s, 1), Mem::Set(k, f, s) => (Some(k), Some(f), *s, 2), Mem::Field(k, f, s) => (Some(k), f.as_ref(), *s, 3), Mem::Static(f) => (None, Some(f), true, 4) };
            match k { Some(k) => { self.key(k); self.e(Op::ToKey); } None => self.e(Op::Undef) } match f { Some(f) => self.closure(f), None => self.e(Op::Undef) }
            let private = matches!(k, Some(Pk::Priv(_))); self.e(if kind >= 3 || private { Op::Field(kind, st) } else { Op::Mem(kind, st) });
        }
        self.e(Op::Pop);
        if let Some(n) = c.name { if c.scope.d.iter().any(|d| d.name == n) { self.e(Op::Dup); self.init(n); } }
        self.e(Op::Statics); self.leave(h);
    }
}
#[allow(dead_code)]
type Unused = RefCell<()>;
