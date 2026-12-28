//! Собственный движок JavaScript: разбор, компиляция в байткод, виртуальная машина, сборка мусора.
pub mod str;
pub mod big;
pub mod parse;
pub mod compile;
pub mod vm;
pub mod regex;
pub mod lib;
pub mod bind;
pub mod draw;
pub mod gl;
pub mod idb;
pub mod page;
pub mod work;
pub mod wasm;
use compile::{module_names, script, Proto};
use parse::{Scope, St};
use std::collections::HashMap;
use std::rc::Rc;
use str::*;
use vm::{Value::*, *};

// ---------- Модули ----------
/// Откуда берётся экспорт: своя переменная, чужой экспорт или весь чужой модуль
#[derive(Clone)]
enum Exp { Own(usize), From(String, Option<Atom>) }
struct Mod { p: Rc<Proto>, env: Gc, deps: Vec<String>, exp: HashMap<Atom, Exp>, star: Vec<String>, gen: Option<Gc>, linked: bool, ran: bool, ns: Option<Value>, err: Option<Value> }
#[derive(Default)]
pub struct Mods { m: HashMap<String, Option<Mod>>, wait: Vec<(String, Gc)>, /// адреса, которые движок страницы должен загрузить
    pub want: Vec<String>, pub base: String, pub map: Vec<(String, String)> }
impl Mods {
    pub fn trace(&self, f: &mut dyn FnMut(&Value)) { for w in &self.wait { f(&Obj(w.1)); } for m in self.m.values().flatten() { f(&Obj(m.env)); if let Some(g) = m.gen { f(&Obj(g)); } for v in [&m.ns, &m.err].into_iter().flatten() { f(v); } } for w in &self.wait { f(&Obj(w.1)); } }
    /// Имя модуля → адрес с учётом import map
    pub fn resolve(&self, spec: &str, from: &str) -> Option<String> {
        let base = || crate::url::Url::parse(&self.base); let look = |s: &str| self.map.iter().filter(|(k, _)| k == s || k.ends_with('/') && s.starts_with(k.as_str())).max_by_key(|x| x.0.len()).map(|(k, u)| if k.ends_with('/') { format!("{u}{}", &s[k.len()..]) } else { u.clone() });
        if let Some(u) = look(spec) { return base()?.join(&u).map(|u| u.to_string()); }
        if !(spec.starts_with('/') || spec.starts_with("./") || spec.starts_with("../") || spec.contains(':')) { return None; } let b = crate::url::Url::parse(from).filter(|u| u.is_web()).or_else(base)?; let u = b.join(spec)?.to_string();
        match look(&u) { Some(v) => base()?.join(&v).map(|u| u.to_string()), None => Some(u) }
    }
}
/// import(): обещание с пространством имён модуля
pub fn import(vm: &mut Vm, spec: &str, from: &str) -> Gc {
    let p = vm.promise(); let Some(u) = vm.mods.resolve(spec, from) else { let e = vm.error("TypeError", &format!("Failed to resolve module specifier '{spec}'")); vm.reject(p, e); return p; };
    request(vm, &u); vm.mods.wait.push((u, p)); ready(vm); p
}
fn request(vm: &mut Vm, u: &str) { if !vm.mods.m.contains_key(u) { vm.mods.m.insert(u.into(), None); vm.mods.want.push(u.into()); } }
/// Начинает загрузку модуля со всеми зависимостями, не выполняя его
pub fn preload(vm: &mut Vm, u: &str) { request(vm, u); }
/// Загружены ли модуль и всё, что ему нужно
pub fn complete(vm: &Vm, u: &str) -> bool { order(vm, u).is_some() }
pub fn import_url(vm: &mut Vm, u: &str) -> Gc { let p = vm.promise(); request(vm, u); vm.mods.wait.push((u.into(), p)); ready(vm); p }
/// Модуль загружен (или не загрузился)
pub fn loaded(vm: &mut Vm, u: &str, src: Result<String, String>) {
    match src { Ok(s) => if let Err(e) = add(vm, u, &s) { fail(vm, u, e); }, Err(e) => { let e = vm.error("TypeError", &format!("Failed to fetch dynamically imported module: {u} ({e})")); fail(vm, u, e); } } ready(vm);
}
fn fail(vm: &mut Vm, u: &str, e: Value) { let env = vm.alloc(Kind::Obj, None); let p = script(parse::parse("", true).unwrap(), u, true, false); vm.mods.m.insert(u.into(), Some(Mod { p, env, deps: vec![], exp: HashMap::new(), star: vec![], gen: None, linked: true, ran: true, ns: None, err: Some(e) })); }
fn walk<'a>(b: &'a [St], f: &mut dyn FnMut(&'a St)) { for s in b { f(s); if let St::Label(a, x) = s { if *a == atom("%export") { if let St::Block(_, v) = &**x { walk(v, f); } } } } }
pub fn add(vm: &mut Vm, u: &str, src: &str) -> R<()> {
    let pr = match parse::parse(src, true) { Ok(p) => p, Err(e) => return Err(vm.error("SyntaxError", &format!("{e} — {u}"))) }; let p = script(pr, u, true, false);
    let names = module_names(&p); let env = vm.alloc(Kind::Scope(Box::new((vec![Hole; names.len()], Undef))), None); let mut m = Mod { p: p.clone(), env, deps: vec![], exp: HashMap::new(), star: vec![], gen: None, linked: false, ran: false, ns: None, err: None };
    let mut bad = None; let res = |vm: &Vm, a: &Atom, bad: &mut Option<String>| { let s = a.s(); vm.mods.resolve(&s, u).unwrap_or_else(|| { *bad = Some(s); String::new() }) };
    let mut imp: HashMap<Atom, (String, Option<Atom>)> = HashMap::new(); let body = p.body(); walk(&body.body, &mut |s| if let St::Import(a, v) = s { let d = res(vm, a, &mut bad); for (n, l) in v { imp.insert(*l, (d.clone(), *n)); } m.deps.push(d); });
    walk(&body.body, &mut |s| match s {
        St::ExportFrom(a, v) => { let d = res(vm, a, &mut bad); for (n, l) in v { m.exp.insert(*l, Exp::From(d.clone(), *n)); } m.deps.push(d); } St::ExportAll(a) => { let d = res(vm, a, &mut bad); m.star.push(d.clone()); m.deps.push(d); }
        St::Export(v) => for (l, n) in v { if let Some((d, x)) = imp.get(l) { m.exp.insert(*n, Exp::From(d.clone(), *x)); } else if let Some(i) = names.iter().position(|x| x == l) { m.exp.insert(*n, Exp::Own(i)); } }, _ => {}
    });
    if let Some(b) = bad { return Err(vm.error("TypeError", &format!("Failed to resolve module specifier '{b}'"))); }
    for d in m.deps.clone() { request(vm, &d); } vm.mods.m.insert(u.into(), Some(m)); Ok(())
}
fn get<'a>(vm: &'a Vm, u: &str) -> Option<&'a Mod> { vm.mods.m.get(u).and_then(|m| m.as_ref()) }
fn getm<'a>(vm: &'a mut Vm, u: &str) -> Option<&'a mut Mod> { vm.mods.m.get_mut(u).and_then(|m| m.as_mut()) }
/// Все зависимости в порядке выполнения; None — что-то ещё грузится
fn order(vm: &Vm, u: &str) -> Option<Vec<String>> {
    let (mut out, mut seen, mut st) = (vec![], std::collections::HashSet::new(), vec![(u.to_string(), 0usize)]); seen.insert(u.to_string());
    while let Some((n, i)) = st.pop() { let m = get(vm, &n)?; if let Some(d) = m.deps.get(i) { let d = d.clone(); st.push((n, i + 1)); if seen.insert(d.clone()) { st.push((d, 0)); } } else { out.push(n); } } Some(out)
}
fn ready(vm: &mut Vm) {
    let w = std::mem::take(&mut vm.mods.wait); let held = vm.keep.len(); vm.keep.extend(w.iter().map(|x| Obj(x.1))); for (u, p) in w { match order(vm, &u) { None => vm.mods.wait.push((u, p)), Some(o) => { let l = vm.array(o.iter().map(|s| Value::s(s)).collect()); vm.keep.push(l.clone()); vm.keep.push(Obj(p)); let r = o.iter().find_map(|n| get(vm, n).and_then(|m| m.err.clone())).map(Err).unwrap_or(Ok(())).and_then(|_| { for n in &o { link(vm, n)?; } Ok(()) }); match r { Err(e) => vm.reject(p, e), Ok(()) => next(vm, l, 0, p) } vm.keep.pop(); vm.keep.pop(); } } } vm.keep.truncate(held);
}
enum Found { Cell(Gc, usize), Ns(Value) }
fn find(vm: &mut Vm, u: &str, n: Atom, depth: u32) -> Option<Found> {
    if depth > 200 { return None; } let m = get(vm, u)?; match m.exp.get(&n).cloned() { Some(Exp::Own(i)) => return Some(Found::Cell(m.env, i)), Some(Exp::From(d, Some(x))) => return find(vm, &d, x, depth + 1), Some(Exp::From(d, None)) => return Some(Found::Ns(namespace(vm, &d))), None => {} }
    if n == atom("default") { return None; } for s in m.star.clone() { if let Some(f) = find(vm, &s, n, depth + 1) { return Some(f); } } None
}
fn cell(vm: &mut Vm, f: Found) -> Value { let k = match f { Found::Cell(g, i) => Kind::Acc(Box::new((Obj(g), Num(i as f64)))), Found::Ns(v) => Kind::Acc(Box::new((Undef, v))) }; Obj(vm.alloc(k, None)) }
fn link(vm: &mut Vm, u: &str) -> R<()> {
    let Some(m) = getm(vm, u) else { return Ok(()) }; if m.linked { return Ok(()); } m.linked = true; let (p, env) = (m.p.clone(), m.env); let names = module_names(&p); let mut imp = vec![]; let body = p.body(); walk(&body.body, &mut |s| if let St::Import(a, v) = s { for (n, l) in v { imp.push((*a, *n, *l)); } });
    for (a, n, l) in imp { let Some(d) = vm.mods.resolve(&a.s(), u) else { continue }; let f = match n { None => Found::Ns(namespace(vm, &d)), Some(n) => match find(vm, &d, n, 0) { Some(f) => f, None => return Err(vm.error("SyntaxError", &format!("The requested module '{}' does not provide an export named '{}'", a.s(), n.s()))) } }; let c = cell(vm, f); if let (Some(i), Kind::Scope(s)) = (names.iter().position(|x| *x == l), &mut vm.om(env).k) { s.0[i] = c; } }
    let g = vm.run_env(&p, Obj(env))?; if let Some(m) = getm(vm, u) { m.gen = g.obj(); } Ok(())
}
fn collect(vm: &Vm, u: &str, o: &mut Vec<Atom>, seen: &mut Vec<String>) { if seen.iter().any(|s| s == u) { return; } seen.push(u.into()); if let Some(m) = get(vm, u) { o.extend(m.exp.keys().filter(|k| seen.len() == 1 || **k != atom("default"))); for s in &m.star { collect(vm, s, o, seen); } } }
pub fn namespace(vm: &mut Vm, u: &str) -> Value {
    match get(vm, u) { Some(m) => if let Some(n) = &m.ns { return n.clone(); }, None => return Undef } let g = vm.alloc(Kind::Obj, None); if let Some(m) = getm(vm, u) { m.ns = Some(Obj(g)); }
    let mut n = vec![]; collect(vm, u, &mut n, &mut vec![]); n.sort_by(|a, b| a.j().cmp(&b.j())); n.dedup();
    for a in n { if let Some(f) = find(vm, u, a, 0) { let c = cell(vm, f); let f = vm.bound(|vm, _, _| { let c = vm.data(0).obj().unwrap(); let Kind::Acc(p) = &vm.o(c).k else { return Ok(Undef) }; if let (Obj(s), Num(i)) = (&p.0, &p.1) { if let Kind::Scope(s) = &vm.o(*s).k { let v = s.0[*i as usize].clone(); if let Hole = v { return Err(vm.error("ReferenceError", "Cannot access variable before initialization")); } return Ok(v); } } Ok(p.1.clone()) }, vec![c]); vm.accessor(g, Key::A(a), Some(f), None, EN); } }
    vm.def_f(g, Key::S(S_TAG), Value::s("Module"), 0); vm.om(g).ext = false; Obj(g)
}
/// Выполняет модули по очереди, дожидаясь await верхнего уровня
fn next(vm: &mut Vm, l: Value, mut i: usize, p: Gc) {
    let Ok(o) = vm.list(&l) else { return };
    while i < o.len() {
        let u = if let Str(s) = &o[i] { s.s() } else { return }; let Some(m) = getm(vm, &u) else { return }; if let Some(e) = m.err.clone() { return vm.reject(p, e); } let g = m.gen; let first = !std::mem::replace(&mut m.ran, true); let Some(g) = g else { i += 1; continue }; if first { vm.resume(g, 0, Undef); }
        let Some(q) = vm.gen_promise(g) else { i += 1; continue }; let Kind::Promise(x) = &mut vm.om(q).k else { return }; match x.st { 1 => i += 1, 2 => { x.handled = true; let e = x.v.clone().unwrap_or(Undef); vm.unhandled.retain(|y| *y != q); return vm.reject(p, e); } _ => { let f = vm.bound(|vm, _, _| { let (l, i, p) = (vm.data(0), vm.data(1), vm.data(2)); let i = if let Num(i) = i { i as usize } else { 0 }; next(vm, l, i, p.obj().unwrap()); Ok(Undef) }, vec![l, Num(i as f64), Obj(p)]); return vm.react(q, React::Js { ok: f.clone(), bad: f, res: Undef, rej: Undef }); } }
    }
    if let Some(Str(s)) = o.last() { let n = namespace(vm, &s.s()); vm.resolve(p, n); }
}
#[allow(dead_code)] type _S = Scope;
