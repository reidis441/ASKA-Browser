//! IndexedDB: упорядоченные таблицы «ключ → значение» по источникам. Только в памяти, как cookies и localStorage.
use super::bind::dom_err;
use super::vm::*;
use Value::*;
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound::*;
use std::sync::{Mutex, OnceLock};

const QUOTA: usize = 100 << 20;
#[derive(Default)]
struct Db { ver: f64, meta: String, recs: HashMap<u32, BTreeMap<String, String>> }
#[derive(Default)]
struct Home { dbs: BTreeMap<String, Db>, size: usize }
fn all() -> &'static Mutex<HashMap<String, Home>> { static S: OnceLock<Mutex<HashMap<String, Home>>> = OnceLock::new(); S.get_or_init(Default::default) }
pub fn clear() { all().lock().unwrap().clear(); }

/// Действие, база, таблица и его данные. 0 — список баз, 1 — описание базы, 2 — записать описание, 3 — удалить базу, 4 — взять, 5 — положить (вернёт прежнее), 6 — убрать, 7 — промежуток [с, до), 8 — сколько в нём, 9 — удалить таблицу
pub fn call(vm: &mut Vm, a: Args) -> R {
    let mut s = |i: usize| -> std::result::Result<String, Value> { let v = vm.arg(a, i); if let Undef | Null = v { Ok(String::new()) } else { vm.string(&v) } }; let (op, name, id, k, v) = (s(0)?, s(1)?, s(2)?.parse::<u32>().unwrap_or(0), s(3)?, s(4)?);
    if vm.host.third() { return dom_err(vm, "InvalidStateError", "IndexedDB is not available in third-party frames"); }
    let (o, back, top) = (vm.host.origin(), vm.arg(a, 5).truthy(), vm.arg(a, 6)); let top = if let Num(n) = top { n.max(0.0) as usize } else { usize::MAX };
    let mut m = all().lock().unwrap(); let h = m.entry(o).or_default(); let str = |s: Option<String>| s.map(|s| Value::s(&s)).unwrap_or(Null);
    let r = match op.as_str() {
        "0" => { let l: Vec<(String, f64)> = h.dbs.iter().map(|(n, d)| (n.clone(), d.ver)).collect(); drop(m); let mut o = vec![]; let k = vm.keep.len(); for (n, v) in l { let p = vm.array(vec![Value::s(&n), Num(v)]); vm.keep.push(p.clone()); o.push(p); } let r = vm.array(o); vm.keep.truncate(k); return Ok(r); }
        "1" => str(h.dbs.get(&name).map(|d| d.meta.clone())),
        "2" => { let d = h.dbs.entry(name).or_default(); d.ver = k.parse().unwrap_or(1.0); d.meta = v; Undef }
        "3" => { if let Some(d) = h.dbs.remove(&name) { h.size = h.size.saturating_sub(d.recs.values().flatten().map(|(k, v)| k.len() + v.len()).sum()); } Undef }
        "9" => { if let Some(t) = h.dbs.get_mut(&name).and_then(|d| d.recs.remove(&id)) { h.size = h.size.saturating_sub(t.iter().map(|(k, v)| k.len() + v.len()).sum()); } Undef }
        "4" => str(h.dbs.get(&name).and_then(|d| d.recs.get(&id)).and_then(|t| t.get(&k)).cloned()),
        "5" => { let n = k.len() + v.len(); if h.size + n > QUOTA { drop(m); return dom_err(vm, "QuotaExceededError", "The quota has been exceeded."); } h.size += n; let l = k.len(); let old = h.dbs.entry(name).or_default().recs.entry(id).or_default().insert(k, v); if let Some(o) = &old { h.size = h.size.saturating_sub(l + o.len()); } str(old) }
        "6" => { let old = h.dbs.get_mut(&name).and_then(|d| d.recs.get_mut(&id)).and_then(|t| t.remove(&k)); if let Some(o) = &old { h.size = h.size.saturating_sub(k.len() + o.len()); } str(old) }
        "7" | "8" => { let Some(t) = h.dbs.get(&name).and_then(|d| d.recs.get(&id)).filter(|_| k < v) else { drop(m); return Ok(if op == "8" { Num(0.0) } else { vm.array(vec![]) }) }; let r = t.range::<str, _>((Included(k.as_str()), Excluded(v.as_str())));
            if op == "8" { Num(r.count() as f64) } else { let f = |(k, v): (&String, &String)| [Value::s(k), Value::s(v)]; let l: Vec<Value> = if back { r.rev().take(top).flat_map(f).collect() } else { r.take(top).flat_map(f).collect() }; drop(m); return Ok(vm.array(l)); } }
        _ => Undef,
    }; Ok(r)
}
