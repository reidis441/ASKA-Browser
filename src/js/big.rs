//! Целые произвольной длины (BigInt): знак и модуль по 32 бита.
use std::cmp::Ordering;
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct B { neg: bool, m: Vec<u32> }
/// Предел длины — миллион бит, дальше RangeError
pub const MAX: usize = 1 << 15;
fn trim(mut m: Vec<u32>) -> Vec<u32> { while m.last() == Some(&0) { m.pop(); } m }
fn cmpm(a: &[u32], b: &[u32]) -> Ordering { a.len().cmp(&b.len()).then_with(|| a.iter().rev().cmp(b.iter().rev())) }
fn addm(a: &[u32], b: &[u32]) -> Vec<u32> { let (a, b) = if a.len() < b.len() { (b, a) } else { (a, b) }; let mut o = Vec::with_capacity(a.len() + 1); let mut c = 0u64; for i in 0..a.len() { let s = a[i] as u64 + b.get(i).copied().unwrap_or(0) as u64 + c; o.push(s as u32); c = s >> 32; } if c > 0 { o.push(c as u32); } o }
/// a ≥ b
fn subm(a: &[u32], b: &[u32]) -> Vec<u32> { let mut o = Vec::with_capacity(a.len()); let mut c = 0i64; for i in 0..a.len() { let mut s = a[i] as i64 - b.get(i).copied().unwrap_or(0) as i64 - c; c = (s < 0) as i64; if s < 0 { s += 1 << 32; } o.push(s as u32); } trim(o) }
fn small(a: &mut Vec<u32>, d: u32) -> u32 { let mut r = 0u64; for x in a.iter_mut().rev() { let c = r << 32 | *x as u64; *x = (c / d as u64) as u32; r = c % d as u64; } while a.last() == Some(&0) { a.pop(); } r as u32 }
/// Деление столбиком (Кнут, алгоритм D)
fn divm(a: &[u32], b: &[u32]) -> (Vec<u32>, Vec<u32>) {
    if cmpm(a, b) == Ordering::Less { return (vec![], a.to_vec()); } if b.len() == 1 { let mut q = a.to_vec(); let r = small(&mut q, b[0]); return (q, trim(vec![r])); }
    let s = b[b.len() - 1].leading_zeros() as usize; let v = shlm(b, s); let mut u = shlm(a, s); u.resize(a.len() + 1, 0); let n = v.len(); let mut q = vec![0u32; u.len() - n];
    for j in (0..q.len()).rev() {
        let t = (u[j + n] as u64) << 32 | u[j + n - 1] as u64; let (mut h, mut r) = (t / v[n - 1] as u64, t % v[n - 1] as u64);
        while h >> 32 != 0 || h * v[n - 2] as u64 > (r << 32 | u[j + n - 2] as u64) { h -= 1; r += v[n - 1] as u64; if r >> 32 != 0 { break; } }
        let (mut c, mut k) = (0u64, 0i64); for i in 0..n { let p = h * v[i] as u64 + c; c = p >> 32; let x = u[i + j] as i64 - (p as u32) as i64 - k; u[i + j] = x as u32; k = (x < 0) as i64; }
        let x = u[j + n] as i64 - c as i64 - k; u[j + n] = x as u32;
        if x < 0 { h -= 1; let mut c = 0u64; for i in 0..n { let s = u[i + j] as u64 + v[i] as u64 + c; u[i + j] = s as u32; c = s >> 32; } u[j + n] = u[j + n].wrapping_add(c as u32); }
        q[j] = h as u32;
    }
    u.truncate(n); (trim(q), shrm(&trim(u), s))
}
fn shlm(a: &[u32], n: usize) -> Vec<u32> { if a.is_empty() { return vec![]; } let (w, b) = (n / 32, n % 32); let mut o = vec![0; w]; if b == 0 { o.extend(a); return o; } let mut c = 0; for x in a { o.push(x << b | c); c = x >> (32 - b); } if c > 0 { o.push(c); } o }
fn shrm(a: &[u32], n: usize) -> Vec<u32> { let (w, b) = (n / 32, n % 32); if w >= a.len() { return vec![]; } let a = &a[w..]; if b == 0 { return a.to_vec(); } trim((0..a.len()).map(|i| a[i] >> b | a.get(i + 1).map(|x| x << (32 - b)).unwrap_or(0)).collect()) }
impl B {
    fn new(neg: bool, m: Vec<u32>) -> B { let m = trim(m); B { neg: neg && !m.is_empty(), m } }
    pub fn zero(&self) -> bool { self.m.is_empty() }
    pub fn neg(&self) -> B { B::new(!self.neg, self.m.clone()) }
    pub fn is_neg(&self) -> bool { self.neg }
    pub fn from_f(x: f64) -> B { let (b, e) = (x.abs().to_bits(), (x.abs().to_bits() >> 52) as i32 - 1075); if x.abs() < 1.0 { return B::default(); } let m = b & ((1 << 52) - 1) | 1 << 52; let m = trim(vec![m as u32, (m >> 32) as u32]); B::new(x < 0.0, if e >= 0 { shlm(&m, e as usize) } else { shrm(&m, -e as usize) }) }
    fn bits(&self) -> usize { self.m.last().map(|x| self.m.len() * 32 - x.leading_zeros() as usize).unwrap_or(0) }
    pub fn to_f(&self) -> f64 { let n = self.bits(); if n > 1024 { return if self.neg { f64::NEG_INFINITY } else { f64::INFINITY }; } let s = n.saturating_sub(64); let t = shrm(&self.m, s); let mut v = t.first().copied().unwrap_or(0) as u64 | (t.get(1).copied().unwrap_or(0) as u64) << 32; if s > 0 && shlm(&t, s) != self.m { v |= 1; } let f = v as f64 * 2f64.powi(s as i32); if self.neg { -f } else { f } }
    pub fn low(&self) -> u64 { let v = self.m.first().copied().unwrap_or(0) as u64 | (self.m.get(1).copied().unwrap_or(0) as u64) << 32; if self.neg { v.wrapping_neg() } else { v } }
    /// Небольшое неотрицательное число
    pub fn small(&self) -> Option<usize> { if self.neg || self.m.len() > 1 { None } else { Some(self.m.first().copied().unwrap_or(0) as usize) } }
    pub fn parse(s: &str) -> Option<B> {
        let s = s.trim(); if s.is_empty() { return Some(B::default()); } let l = s.to_ascii_lowercase(); let (r, t, neg) = if let Some(t) = l.strip_prefix("0x") { (16, t, false) } else if let Some(t) = l.strip_prefix("0o") { (8, t, false) } else if let Some(t) = l.strip_prefix("0b") { (2, t, false) } else if let Some(t) = l.strip_prefix('-') { (10, t, true) } else { (10, l.strip_prefix('+').unwrap_or(&l), false) };
        if t.is_empty() || t.len() > MAX * 9 { return None; } let k = match r { 16 => 7, 8 => 10, 2 => 31, _ => 9 }; let mut m: Vec<u32> = vec![]; for c in t.as_bytes().chunks(k) { let c = std::str::from_utf8(c).ok()?; if !c.bytes().all(|b| (b as char).is_digit(r)) { return None; } let mut a = u32::from_str_radix(c, r).ok()? as u64; let f = (r as u64).pow(c.len() as u32); for x in m.iter_mut() { let v = *x as u64 * f + a; *x = v as u32; a = v >> 32; } if a > 0 { m.push(a as u32); } } Some(B::new(neg, m))
    }
    pub fn text(&self, r: u32) -> String { if self.zero() { return "0".into(); } let mut m = self.m.clone(); let (mut f, mut k) = (r, 1); while (f as u64) * (r as u64) < 1 << 32 { f *= r; k += 1; } let mut o = vec![]; while !m.is_empty() { let mut d = small(&mut m, f); for _ in 0..k { if d == 0 && m.is_empty() { break; } o.push(char::from_digit(d % r, r).unwrap()); d /= r; } } if self.neg { o.push('-'); } o.into_iter().rev().collect() }
    pub fn add(&self, b: &B) -> B { if self.neg == b.neg { B::new(self.neg, addm(&self.m, &b.m)) } else if cmpm(&self.m, &b.m) != Ordering::Less { B::new(self.neg, subm(&self.m, &b.m)) } else { B::new(b.neg, subm(&b.m, &self.m)) } }
    pub fn sub(&self, b: &B) -> B { self.add(&b.neg()) }
    pub fn mul(&self, b: &B) -> Option<B> { if self.m.len() + b.m.len() > MAX { return None; } let mut o = vec![0u32; self.m.len() + b.m.len()]; for (i, &x) in self.m.iter().enumerate() { let mut c = 0u64; for (j, &y) in b.m.iter().enumerate() { let v = x as u64 * y as u64 + o[i + j] as u64 + c; o[i + j] = v as u32; c = v >> 32; } o[i + b.m.len()] = c as u32; } Some(B::new(self.neg != b.neg, o)) }
    pub fn div(&self, b: &B) -> B { B::new(self.neg != b.neg, divm(&self.m, &b.m).0) }
    pub fn rem(&self, b: &B) -> B { B::new(self.neg, divm(&self.m, &b.m).1) }
    pub fn pow(&self, e: &B) -> Option<B> { let one = B::new(false, vec![1]); if e.zero() || *self == one { return Some(one); } if self.zero() { return Some(B::default()); } if self.m == [1] { return Some(if e.m[0] & 1 == 0 { one } else { self.clone() }); } let mut e = e.small()?; if self.bits().saturating_mul(e) > MAX * 40 { return None; } let (mut r, mut b) = (one, self.clone()); loop { if e & 1 == 1 { r = r.mul(&b)?; } e >>= 1; if e == 0 { return Some(r); } b = b.mul(&b)?; } }
    pub fn shl(&self, n: &B) -> Option<B> { if n.neg { return self.shr(&n.neg()); } if self.zero() { return Some(B::default()); } let n = n.small()?; if n > MAX * 32 { return None; } Some(B::new(self.neg, shlm(&self.m, n))) }
    pub fn shr(&self, n: &B) -> Option<B> { if n.neg { return self.shl(&n.neg()); } let r = match n.small() { Some(n) => { let r = shrm(&self.m, n); let lost = self.neg && shlm(&r, n) != self.m; B::new(self.neg, if lost { addm(&r, &[1]) } else { r }) } None => if self.neg { B::new(true, vec![1]) } else { B::default() } }; Some(r) }
    /// Дополнительный код из n слов
    fn twos(&self, n: usize) -> Vec<u32> { let mut m = self.m.clone(); m.resize(n, 0); if self.neg { let mut c = true; for x in m.iter_mut() { let (v, o) = (!*x).overflowing_add(c as u32); *x = v; c = o; } } m }
    fn from_twos(m: Vec<u32>) -> B { if m.last().is_some_and(|x| x >> 31 == 1) { let t = B { neg: true, m }; let n = t.m.len(); let m = t.twos(n); B::new(true, m) } else { B::new(false, m) } }
    pub fn bit(&self, b: &B, f: impl Fn(u32, u32) -> u32) -> B { let n = self.m.len().max(b.m.len()) + 1; B::from_twos(self.twos(n).into_iter().zip(b.twos(n)).map(|(x, y)| f(x, y)).collect()) }
    pub fn not(&self) -> B { self.neg().sub(&B::new(false, vec![1])) }
    /// Младшие n бит: asIntN и asUintN
    pub fn cut(&self, n: usize, sign: bool) -> B { if n == 0 { return B::default(); } if !self.neg && self.bits() < n { return self.clone(); } if n > MAX * 32 { return self.clone(); } let w = n.div_ceil(32); let mut m = self.twos(w.max(self.m.len() + 1)); m.truncate(w); if n % 32 > 0 { m[w - 1] &= (1 << (n % 32)) - 1; } let r = B::new(false, m); if sign && r.bits() == n { r.sub(&B::new(false, shlm(&[1], n))) } else { r } }
}
impl From<u64> for B { fn from(x: u64) -> B { B::new(false, vec![x as u32, (x >> 32) as u32]) } }
impl From<i64> for B { fn from(x: i64) -> B { let a = x.unsigned_abs(); B::new(x < 0, vec![a as u32, (a >> 32) as u32]) } }
impl Ord for B { fn cmp(&self, b: &B) -> Ordering { match (self.neg, b.neg) { (false, true) => Ordering::Greater, (true, false) => Ordering::Less, (false, false) => cmpm(&self.m, &b.m), _ => cmpm(&b.m, &self.m) } } }
impl PartialOrd for B { fn partial_cmp(&self, b: &B) -> Option<Ordering> { Some(self.cmp(b)) } }
impl std::fmt::Display for B { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { f.write_str(&self.text(10)) } }
