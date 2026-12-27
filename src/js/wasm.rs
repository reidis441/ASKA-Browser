//! WebAssembly: разбор модуля, перевод в команды с регистрами и их выполнение. Без генерации машинного кода.
//! Память модуля — обычный ArrayBuffer страницы; на время работы она забирается у него и возвращается перед вызовом JavaScript.
use super::lib::{buffer, m, rd, wr};
use super::vm::*;
use std::{cell::OnceCell, collections::HashMap, rc::Rc};
use Value::*;

const PAGE: usize = 65536;
/// Больше 1 ГБ памяти странице не нужно
const MAX_PAGES: u32 = 16384;
const STACK: usize = 1 << 20;
const DEPTH: usize = 20_000;
type Bad<T> = Result<T, String>;
type Ty = Rc<(Vec<u8>, Vec<u8>)>;
const I32: u8 = 0x7f; const I64: u8 = 0x7e; const F32: u8 = 0x7d; const F64: u8 = 0x7c; const FUNC: u8 = 0x70; const EXT: u8 = 0x6f;

trait Slot { fn g(x: u64) -> Self; fn p(self) -> u64; }
impl Slot for u32 { #[inline(always)] fn g(x: u64) -> u32 { x as u32 } #[inline(always)] fn p(self) -> u64 { self as u64 } }
impl Slot for i32 { #[inline(always)] fn g(x: u64) -> i32 { x as i32 } #[inline(always)] fn p(self) -> u64 { self as u32 as u64 } }
impl Slot for u64 { #[inline(always)] fn g(x: u64) -> u64 { x } #[inline(always)] fn p(self) -> u64 { self } }
impl Slot for i64 { #[inline(always)] fn g(x: u64) -> i64 { x as i64 } #[inline(always)] fn p(self) -> u64 { self as u64 } }
impl Slot for f32 { #[inline(always)] fn g(x: u64) -> f32 { f32::from_bits(x as u32) } #[inline(always)] fn p(self) -> u64 { self.to_bits() as u64 } }
impl Slot for f64 { #[inline(always)] fn g(x: u64) -> f64 { f64::from_bits(x) } #[inline(always)] fn p(self) -> u64 { self.to_bits() } }
impl Slot for bool { #[inline(always)] fn g(x: u64) -> bool { x != 0 } #[inline(always)] fn p(self) -> u64 { self as u64 } }

fn min<T: PartialOrd + Copy + std::ops::Add<Output = T>>(a: T, b: T, neg: impl Fn(T) -> bool) -> T { if a != a || b != b { a + b } else if a < b { a } else if b < a { b } else if neg(a) { a } else { b } }
fn max<T: PartialOrd + Copy + std::ops::Add<Output = T>>(a: T, b: T, neg: impl Fn(T) -> bool) -> T { if a != a || b != b { a + b } else if a > b { a } else if b > a { b } else if neg(a) { b } else { a } }
const ZERO: &str = "divide by zero"; const OVER: &str = "divide result unrepresentable"; const NOINT: &str = "float unrepresentable in integer range";
fn cut(x: f64, lo: f64, hi: f64) -> Result<f64, &'static str> { let t = x.trunc(); if t > lo && t < hi { Ok(t) } else { Err(NOINT) } }

/// Команды: обычные двухместные; 32-битные с вариантом «число справа»; сравнения с вариантом «сравнить и перейти»; одноместные; с возможной ошибкой; чтение и запись памяти
macro_rules! table { ($go:ident) => { $go! {
  cmp { 0x46 Eq Eqi Eqb Eqj Ne u32 |a, b| a == b; 0x47 Ne Nei Neb Nej Eq u32 |a, b| a != b; 0x48 Lts Ltsi Ltsb Ltsj Ges i32 |a, b| a < b; 0x49 Ltu Ltui Ltub Ltuj Geu u32 |a, b| a < b; 0x4a Gts Gtsi Gtsb Gtsj Les i32 |a, b| a > b; 0x4b Gtu Gtui Gtub Gtuj Leu u32 |a, b| a > b; 0x4c Les Lesi Lesb Lesj Gts i32 |a, b| a <= b; 0x4d Leu Leui Leub Leuj Gtu u32 |a, b| a <= b; 0x4e Ges Gesi Gesb Gesj Lts i32 |a, b| a >= b; 0x4f Geu Geui Geub Geuj Ltu u32 |a, b| a >= b; }
  imm { 0x6a Add Addi u32 |a, b| a.wrapping_add(b); 0x6b Sub Subi u32 |a, b| a.wrapping_sub(b); 0x6c Mul Muli u32 |a, b| a.wrapping_mul(b); 0x71 And Andi u32 |a, b| a & b; 0x72 Or Ori u32 |a, b| a | b; 0x73 Xor Xori u32 |a, b| a ^ b; 0x74 Shl Shli u32 |a, b| a.wrapping_shl(b); 0x75 Shrs Shrsi i32 |a, b| a.wrapping_shr(b as u32); 0x76 Shru Shrui u32 |a, b| a.wrapping_shr(b); 0x77 Rotl Rotli u32 |a, b| a.rotate_left(b & 31); 0x78 Rotr Rotri u32 |a, b| a.rotate_right(b & 31); }
  bin { 0x51 Eq6 u64 bool |a, b| a == b; 0x52 Ne6 u64 bool |a, b| a != b; 0x53 Lts6 i64 bool |a, b| a < b; 0x54 Ltu6 u64 bool |a, b| a < b; 0x55 Gts6 i64 bool |a, b| a > b; 0x56 Gtu6 u64 bool |a, b| a > b; 0x57 Les6 i64 bool |a, b| a <= b; 0x58 Leu6 u64 bool |a, b| a <= b; 0x59 Ges6 i64 bool |a, b| a >= b; 0x5a Geu6 u64 bool |a, b| a >= b;
    0x5b Eqf f32 bool |a, b| a == b; 0x5c Nef f32 bool |a, b| a != b; 0x5d Ltf f32 bool |a, b| a < b; 0x5e Gtf f32 bool |a, b| a > b; 0x5f Lef f32 bool |a, b| a <= b; 0x60 Gef f32 bool |a, b| a >= b; 0x61 Eqd f64 bool |a, b| a == b; 0x62 Ned f64 bool |a, b| a != b; 0x63 Ltd f64 bool |a, b| a < b; 0x64 Gtd f64 bool |a, b| a > b; 0x65 Led f64 bool |a, b| a <= b; 0x66 Ged f64 bool |a, b| a >= b;
    0x7c Add6 u64 u64 |a, b| a.wrapping_add(b); 0x7d Sub6 u64 u64 |a, b| a.wrapping_sub(b); 0x7e Mul6 u64 u64 |a, b| a.wrapping_mul(b); 0x83 And6 u64 u64 |a, b| a & b; 0x84 Or6 u64 u64 |a, b| a | b; 0x85 Xor6 u64 u64 |a, b| a ^ b; 0x86 Shl6 u64 u64 |a, b| a.wrapping_shl(b as u32); 0x87 Shrs6 i64 i64 |a, b| a.wrapping_shr(b as u32); 0x88 Shru6 u64 u64 |a, b| a.wrapping_shr(b as u32); 0x89 Rotl6 u64 u64 |a, b| a.rotate_left((b & 63) as u32); 0x8a Rotr6 u64 u64 |a, b| a.rotate_right((b & 63) as u32);
    0x92 Addf f32 f32 |a, b| a + b; 0x93 Subf f32 f32 |a, b| a - b; 0x94 Mulf f32 f32 |a, b| a * b; 0x95 Divf f32 f32 |a, b| a / b; 0x96 Minf f32 f32 |a, b| min(a, b, |x: f32| x.is_sign_negative()); 0x97 Maxf f32 f32 |a, b| max(a, b, |x: f32| x.is_sign_negative()); 0x98 Signf f32 f32 |a, b| a.copysign(b);
    0xa0 Addd f64 f64 |a, b| a + b; 0xa1 Subd f64 f64 |a, b| a - b; 0xa2 Muld f64 f64 |a, b| a * b; 0xa3 Divd f64 f64 |a, b| a / b; 0xa4 Mind f64 f64 |a, b| min(a, b, |x: f64| x.is_sign_negative()); 0xa5 Maxd f64 f64 |a, b| max(a, b, |x: f64| x.is_sign_negative()); 0xa6 Signd f64 f64 |a, b| a.copysign(b); }
  un { 0x45 Eqz u32 bool |a| a == 0; 0x50 Eqz6 u64 bool |a| a == 0; 0x67 Clz u32 u32 |a| a.leading_zeros(); 0x68 Ctz u32 u32 |a| a.trailing_zeros(); 0x69 Pop u32 u32 |a| a.count_ones(); 0x79 Clz6 u64 u64 |a| a.leading_zeros() as u64; 0x7a Ctz6 u64 u64 |a| a.trailing_zeros() as u64; 0x7b Pop6 u64 u64 |a| a.count_ones() as u64;
    0x8b Absf f32 f32 |a| a.abs(); 0x8c Negf f32 f32 |a| -a; 0x8d Ceilf f32 f32 |a| a.ceil(); 0x8e Floorf f32 f32 |a| a.floor(); 0x8f Truncf f32 f32 |a| a.trunc(); 0x90 Nearf f32 f32 |a| a.round_ties_even(); 0x91 Sqrtf f32 f32 |a| a.sqrt(); 0x99 Absd f64 f64 |a| a.abs(); 0x9a Negd f64 f64 |a| -a; 0x9b Ceild f64 f64 |a| a.ceil(); 0x9c Floord f64 f64 |a| a.floor(); 0x9d Truncd f64 f64 |a| a.trunc(); 0x9e Neard f64 f64 |a| a.round_ties_even(); 0x9f Sqrtd f64 f64 |a| a.sqrt();
    0xa7 Wrap u64 u32 |a| a as u32; 0xac Exts i32 i64 |a| a as i64; 0xad Extu u32 u64 |a| a as u64; 0xb2 Fi i32 f32 |a| a as f32; 0xb3 Fu u32 f32 |a| a as f32; 0xb4 Fi6 i64 f32 |a| a as f32; 0xb5 Fu6 u64 f32 |a| a as f32; 0xb6 Fd f64 f32 |a| a as f32; 0xb7 Di i32 f64 |a| a as f64; 0xb8 Du u32 f64 |a| a as f64; 0xb9 Di6 i64 f64 |a| a as f64; 0xba Du6 u64 f64 |a| a as f64; 0xbb Df f32 f64 |a| a as f64;
    0xbc Ri f32 u32 |a| a.to_bits(); 0xbd Rl f64 u64 |a| a.to_bits(); 0xbe Rf u32 f32 |a| f32::from_bits(a); 0xbf Rd u64 f64 |a| f64::from_bits(a); 0xc0 S8 i32 i32 |a| a as i8 as i32; 0xc1 S16 i32 i32 |a| a as i16 as i32; 0xc2 S86 i64 i64 |a| a as i8 as i64; 0xc3 S166 i64 i64 |a| a as i16 as i64; 0xc4 S326 i64 i64 |a| a as i32 as i64;
    0x100 Tfi f32 i32 |a| a as i32; 0x101 Tfu f32 u32 |a| a as u32; 0x102 Tdi f64 i32 |a| a as i32; 0x103 Tdu f64 u32 |a| a as u32; 0x104 Tfi6 f32 i64 |a| a as i64; 0x105 Tfu6 f32 u64 |a| a as u64; 0x106 Tdi6 f64 i64 |a| a as i64; 0x107 Tdu6 f64 u64 |a| a as u64; }
  tbin { 0x6d Divs i32 i32 |a, b| if b == 0 { Err(ZERO) } else { a.checked_div(b).ok_or(OVER) }; 0x6e Divu u32 u32 |a, b| a.checked_div(b).ok_or(ZERO); 0x6f Rems i32 i32 |a, b| if b == 0 { Err(ZERO) } else { Ok(a.wrapping_rem(b)) }; 0x70 Remu u32 u32 |a, b| a.checked_rem(b).ok_or(ZERO); 0x7f Divs6 i64 i64 |a, b| if b == 0 { Err(ZERO) } else { a.checked_div(b).ok_or(OVER) }; 0x80 Divu6 u64 u64 |a, b| a.checked_div(b).ok_or(ZERO); 0x81 Rems6 i64 i64 |a, b| if b == 0 { Err(ZERO) } else { Ok(a.wrapping_rem(b)) }; 0x82 Remu6 u64 u64 |a, b| a.checked_rem(b).ok_or(ZERO); }
  tun { 0xa8 Cfi f32 i32 |a| cut(a as f64, -2147483649.0, 2147483648.0).map(|x| x as i32); 0xa9 Cfu f32 u32 |a| cut(a as f64, -1.0, 4294967296.0).map(|x| x as u32); 0xaa Cdi f64 i32 |a| cut(a, -2147483649.0, 2147483648.0).map(|x| x as i32); 0xab Cdu f64 u32 |a| cut(a, -1.0, 4294967296.0).map(|x| x as u32); 0xae Cfi6 f32 i64 |a| cut(a as f64, -9223372036854777856.0, 9223372036854775808.0).map(|x| x as i64); 0xaf Cfu6 f32 u64 |a| cut(a as f64, -1.0, 18446744073709551616.0).map(|x| x as u64); 0xb0 Cdi6 f64 i64 |a| cut(a, -9223372036854777856.0, 9223372036854775808.0).map(|x| x as i64); 0xb1 Cdu6 f64 u64 |a| cut(a, -1.0, 18446744073709551616.0).map(|x| x as u64); }
  load { 0x28 L32 u32 u32; 0x29 L64 u64 u64; 0x2a Lf u32 u32; 0x2b Ld u64 u64; 0x2c L8s i8 i32; 0x2d L8u u8 u32; 0x2e L16s i16 i32; 0x2f L16u u16 u32; 0x30 L8s6 i8 i64; 0x31 L8u6 u8 u64; 0x32 L16s6 i16 i64; 0x33 L16u6 u16 u64; 0x34 L32s6 i32 i64; 0x35 L32u6 u32 u64; }
  store { 0x36 W32 u32; 0x37 W64 u64; 0x38 Wf u32; 0x39 Wd u64; 0x3a W8 u8; 0x3b W16 u16; 0x3c W86 u8; 0x3d W166 u16; 0x3e W326 u32; }
} } }

macro_rules! make { (cmp { $($co:literal $c:ident $ci:ident $cb:ident $cj:ident $cn:ident $ct:ident |$ca:ident, $cz:ident| $ce:expr;)* } imm { $($io:literal $i:ident $ii:ident $it:ident |$ia:ident, $iz:ident| $ie:expr;)* } bin { $($bo:literal $b:ident $bt:ident $br:ident |$ba:ident, $bz:ident| $be:expr;)* } un { $($uo:literal $u:ident $ut:ident $ur:ident |$ua:ident| $ue:expr;)* } tbin { $($to:literal $t:ident $tt:ident $tr:ident |$ta:ident, $tz:ident| $te:expr;)* } tun { $($vo:literal $v:ident $vt:ident $vr:ident |$va:ident| $ve:expr;)* } load { $($lo:literal $l:ident $lt:ident $lr:ident;)* } store { $($so:literal $s:ident $st:ident;)* }) => {
    /// Команда. Первое поле — куда писать; j-варианты сравнений — с маленьким числом справа и переходом
    #[derive(Clone, Copy, Debug)]
    enum I { $($c(u16, u16, u16), $ci(u16, u16, i32), $cb(u16, u16, u32), $cj(u16, i16, u32),)* $($i(u16, u16, u16), $ii(u16, u16, i32),)* $($b(u16, u16, u16),)* $($u(u16, u16),)* $($t(u16, u16, u16),)* $($v(u16, u16),)* $($l(u16, u16, u32),)* $($s(u16, u16, u32),)*
        Mov(u16, u16), Const(u16, i32), Wide(u16, u32), Sel(u16, u16, u16, u16), GGet(u16, u32), GSet(u16, u32), Br(u32), If(u16, u32), Not(u16, u32), Table(u16, u32), Tick, Ret(u16, u16), Call(u32, u16), Ind(u16, u16, u32, u16), Trap, MSize(u16), MGrow(u16, u16), MFill(u16), MCopy(u16), MInit(u16, u32), DDrop(u32), TGet(u16, u16, u16), TSet(u16, u16, u16), TSize(u16, u16), TGrow(u16, u16), TFill(u16, u16), TCopy(u16, u16, u16), TInit(u16, u16, u32), EDrop(u32), Fun(u16, u32) }
    impl I {
        /// Куда команда кладёт результат — чтобы сразу писать в локальную переменную
        fn dest(&mut self) -> Option<&mut u16> { match self { $(I::$c(d, ..) | I::$ci(d, ..) => Some(d),)* $(I::$i(d, ..) | I::$ii(d, ..) => Some(d),)* $(I::$b(d, ..) => Some(d),)* $(I::$u(d, ..) => Some(d),)* $(I::$t(d, ..) => Some(d),)* $(I::$v(d, ..) => Some(d),)* $(I::$l(d, ..) => Some(d),)* I::Mov(d, _) | I::Const(d, _) | I::Wide(d, _) | I::Sel(d, ..) | I::GGet(d, _) | I::MSize(d) | I::Fun(d, _) => Some(d), _ => None } }
        fn two(op: u32, d: u16, a: u16, b: u16) -> Option<I> { Some(match op { $($co => I::$c(d, a, b),)* $($io => I::$i(d, a, b),)* $($bo => I::$b(d, a, b),)* $($to => I::$t(d, a, b),)* _ => return None }) }
        fn num(op: u32, d: u16, a: u16, b: i32) -> Option<I> { Some(match op { $($co => I::$ci(d, a, b),)* $($io => I::$ii(d, a, b),)* _ => return None }) }
        fn one(op: u32, d: u16, a: u16) -> Option<I> { Some(match op { $($uo => I::$u(d, a),)* $($vo => I::$v(d, a),)* _ => return None }) }
        fn load(op: u32, d: u16, a: u16, o: u32) -> Option<I> { Some(match op { $($lo => I::$l(d, a, o),)* _ => return None }) }
        fn store(op: u32, a: u16, v: u16, o: u32) -> Option<I> { Some(match op { $($so => I::$s(a, v, o),)* _ => return None }) }
        /// Сравнение превращается в переход; no — перейти, если неверно
        fn jump(self, no: bool) -> Option<I> { Some(match (self, no) { $((I::$c(_, a, b), false) => I::$cb(a, b, 0), (I::$ci(_, a, b), false) if b as i16 as i32 == b => I::$cj(a, b as i16, 0), (I::$c(_, a, b), true) => I::$cn(0, a, b).jump(false)?, (I::$ci(_, a, b), true) if b as i16 as i32 == b => I::num(I::$cn(0, 0, 0).code()?, 0, a, b)?.jump(false)?,)* (I::Eqz(_, a), true) => I::If(a, 0), (I::Eqz(_, a), false) => I::Not(a, 0), _ => return None }) }
        fn code(self) -> Option<u32> { match self { $(I::$c(..) => Some($co),)* _ => None } }
        fn aim(&mut self, to: u32) { match self { $(I::$cb(_, _, t) | I::$cj(_, _, t) => *t = to,)* I::Br(t) | I::If(_, t) | I::Not(_, t) => *t = to, _ => {} } }
    }
    /// Простые команды; true — переход
    macro_rules! step { ($op:expr, $r:ident, $mem:ident, $pc:ident, $trap:ident, $o:ident, $rest:expr) => { match $op {
        $(I::$c(d, a, b) => { let f = |$ca: $ct, $cz: $ct| -> bool { $ce }; let x = f(Slot::g($r[a as usize]), Slot::g($r[b as usize])); $r[d as usize] = x as u64; } I::$ci(d, a, b) => { let f = |$ca: $ct, $cz: $ct| -> bool { $ce }; let x = f(Slot::g($r[a as usize]), b as $ct); $r[d as usize] = x as u64; }
          I::$cb(a, b, t) => { let f = |$ca: $ct, $cz: $ct| -> bool { $ce }; if f(Slot::g($r[a as usize]), Slot::g($r[b as usize])) { $pc = t as usize; } } I::$cj(a, b, t) => { let f = |$ca: $ct, $cz: $ct| -> bool { $ce }; if f(Slot::g($r[a as usize]), b as i32 as $ct) { $pc = t as usize; } })*
        $(I::$i(d, a, b) => { let f = |$ia: $it, $iz: $it| -> $it { $ie }; let x = f(Slot::g($r[a as usize]), Slot::g($r[b as usize])); $r[d as usize] = x.p(); } I::$ii(d, a, b) => { let f = |$ia: $it, $iz: $it| -> $it { $ie }; let x = f(Slot::g($r[a as usize]), b as $it); $r[d as usize] = x.p(); })*
        $(I::$b(d, a, b) => { let f = |$ba: $bt, $bz: $bt| -> $br { $be }; let x = f(Slot::g($r[a as usize]), Slot::g($r[b as usize])); $r[d as usize] = x.p(); })* $(I::$u(d, a) => { let f = |$ua: $ut| -> $ur { $ue }; let x = f(Slot::g($r[a as usize])); $r[d as usize] = x.p(); })*
        $(I::$t(d, a, b) => { let f = |$ta: $tt, $tz: $tt| -> Result<$tr, &'static str> { $te }; match f(Slot::g($r[a as usize]), Slot::g($r[b as usize])) { Ok(x) => $r[d as usize] = x.p(), Err(e) => $trap!(e) } })* $(I::$v(d, a) => { let f = |$va: $vt| -> Result<$vr, &'static str> { $ve }; match f(Slot::g($r[a as usize])) { Ok(x) => $r[d as usize] = x.p(), Err(e) => $trap!(e) } })*
        $(I::$l(d, a, o) => { const N: usize = std::mem::size_of::<$lt>(); let i = $r[a as usize] as u32 as usize + o as usize; match $mem.get(i..i + N) { Some(b) => $r[d as usize] = (<$lt>::from_le_bytes(b.try_into().unwrap()) as $lr).p(), None => $trap!("memory access out of bounds") } })*
        $(I::$s(a, v, o) => { const N: usize = std::mem::size_of::<$st>(); let i = $r[a as usize] as u32 as usize + o as usize; let x = $r[v as usize] as $st; match $mem.get_mut(i..i + N) { Some(b) => b.copy_from_slice(&x.to_le_bytes()), None => $trap!("memory access out of bounds") } })*
        I::Mov(d, a) => $r[d as usize] = $r[a as usize], I::Const(d, x) => $r[d as usize] = x as u32 as u64, I::Sel(d, a, b, c) => $r[d as usize] = if $r[c as usize] as u32 != 0 { $r[a as usize] } else { $r[b as usize] }, I::Br(t) => $pc = t as usize, I::If(a, t) => if $r[a as usize] as u32 != 0 { $pc = t as usize; }, I::Not(a, t) => if $r[a as usize] as u32 == 0 { $pc = t as usize; }, $o => $rest
    } } }
} }
table!(make);

// ---------- Разбор модуля ----------
struct Rd<'a> { b: &'a [u8], i: usize }
impl Rd<'_> {
    fn u8(&mut self) -> Bad<u8> { let x = *self.b.get(self.i).ok_or("unexpected end")?; self.i += 1; Ok(x) }
    fn u32(&mut self) -> Bad<u32> { let (mut r, mut s) = (0u64, 0); loop { let b = self.u8()?; r |= ((b & 127) as u64) << s; if b < 128 { return u32::try_from(r).map_err(|_| "invalid LEB".into()); } s += 7; if s > 28 { return Err("invalid LEB".into()); } } }
    fn int(&mut self, bits: u32) -> Bad<i64> { let (mut r, mut s) = (0i64, 0u32); loop { let b = self.u8()?; r |= ((b & 127) as i64) << s; s += 7; if b < 128 { if s < 64 && b & 64 != 0 { r |= -1i64 << s; } return Ok(r); } if s >= bits { return Err("invalid LEB".into()); } } }
    fn take(&mut self, n: usize) -> Bad<&[u8]> { let e = self.i.checked_add(n).filter(|e| *e <= self.b.len()).ok_or("unexpected end")?; let r = &self.b[self.i..e]; self.i = e; Ok(r) }
    fn name(&mut self) -> Bad<String> { let n = self.u32()? as usize; String::from_utf8(self.take(n)?.to_vec()).map_err(|_| "invalid UTF-8 name".into()) }
    fn many<T>(&mut self, mut f: impl FnMut(&mut Self) -> Bad<T>) -> Bad<Vec<T>> { let n = self.u32()?; if n > 1_000_000 { return Err("too many items".into()); } let mut v = vec![]; for _ in 0..n { v.push(f(self)?); } Ok(v) }
    fn val(&mut self) -> Bad<u8> { let t = self.u8()?; if matches!(t, I32 | I64 | F32 | F64 | FUNC | EXT) { Ok(t) } else { Err(format!("invalid value type 0x{t:x}")) } }
    fn lim(&mut self) -> Bad<(u32, Option<u32>)> { let f = self.u8()?; if f > 1 { return Err("shared or 64-bit memory is not supported".into()); } let a = self.u32()?; let b = if f == 1 { Some(self.u32()?) } else { None }; if b.is_some_and(|b| b < a) { return Err("maximum is smaller than minimum".into()); } Ok((a, b)) }
    /// Постоянное выражение: оставляем байты, считаем при создании экземпляра
    fn expr(&mut self) -> Bad<(usize, usize)> { let s = self.i; loop { match self.u8()? { 0x0b => return Ok((s, self.i)), 0x41 => { self.int(32)?; } 0x42 => { self.int(64)?; } 0x43 => { self.take(4)?; } 0x44 => { self.take(8)?; } 0x23 | 0xd2 => { self.u32()?; } 0xd0 => { self.u8()?; } 0x6a..=0x6c | 0x7c..=0x7e => {} x => return Err(format!("invalid constant expression 0x{x:x}")) } } }
}
type Lim = (u32, Option<u32>);
#[derive(Clone)]
enum Imp { Func(u32), Table(u8, Lim), Mem(Lim), Global(u8, bool) }
struct Elem { mode: u8, table: u32, at: (usize, usize), funcs: Vec<u32>, exprs: Vec<(usize, usize)> }
struct Data { mode: u8, at: (usize, usize), b: (usize, usize) }
struct Module { b: Rc<[u8]>, types: Vec<Ty>, imports: Vec<(String, String, Imp)>, /// всё вместе с импортом
    funcs: Vec<u32>, tables: Vec<(u8, Lim)>, mems: Vec<Lim>, globals: Vec<(u8, bool)>, inits: Vec<(usize, usize)>, exports: Vec<(String, u8, u32)>, start: Option<u32>, elems: Vec<Elem>, datas: Vec<Data>, bodies: Vec<(usize, usize)>, code: Vec<OnceCell<Result<Rc<Code>, String>>>, nimp: [u32; 4], custom: Vec<(String, (usize, usize))> }
struct Code { ops: Vec<I>, frame: usize, params: usize, locals: usize, wide: Vec<u64>, tables: Vec<Vec<u32>> }

fn parse(b: Rc<[u8]>) -> Bad<Module> {
    let mut m = Module { b: b.clone(), types: vec![], imports: vec![], funcs: vec![], tables: vec![], mems: vec![], globals: vec![], inits: vec![], exports: vec![], start: None, elems: vec![], datas: vec![], bodies: vec![], code: vec![], nimp: [0; 4], custom: vec![] };
    let mut r = Rd { b: &b, i: 0 }; if r.take(4)? != b"\0asm" { return Err("expected magic word 00 61 73 6d".into()); } if r.take(4)? != [1, 0, 0, 0] { return Err("expected version 01 00 00 00".into()); } let mut last = 0;
    while r.i < b.len() {
        let id = r.u8()?; let n = r.u32()? as usize; let end = r.i + n; if end > b.len() { return Err("section out of bounds".into()); } if id == 0 { let s = r.name()?; m.custom.push((s, (r.i.min(end), end))); r.i = end; continue; } let ord = match id { 12 => 95, x if x < 13 => x * 10, _ => return Err(format!("unknown section code #0x{id:02x}")) }; if ord <= last { return Err("unexpected section".into()); } last = ord;
        match id {
            1 => m.types = r.many(|r| { if r.u8()? != 0x60 { return Err("invalid function type".into()); } Ok(Rc::new((r.many(Rd::val)?, r.many(Rd::val)?))) })?,
            2 => { m.imports = r.many(|r| { let (a, b) = (r.name()?, r.name()?); Ok((a, b, match r.u8()? { 0 => Imp::Func(r.u32()?), 1 => Imp::Table(r.val()?, r.lim()?), 2 => Imp::Mem(r.lim()?), 3 => Imp::Global(r.val()?, r.u8()? == 1), _ => return Err("invalid import kind".into()) })) })?; for x in &m.imports { match &x.2 { Imp::Func(t) => { m.funcs.push(*t); m.nimp[0] += 1; } Imp::Table(t, l) => { m.tables.push((*t, *l)); m.nimp[1] += 1; } Imp::Mem(l) => { m.mems.push(*l); m.nimp[2] += 1; } Imp::Global(t, x) => { m.globals.push((*t, *x)); m.nimp[3] += 1; } } } }
            3 => m.funcs.extend(r.many(Rd::u32)?), 4 => m.tables.extend(r.many(|r| Ok((r.val()?, r.lim()?)))?), 5 => m.mems.extend(r.many(Rd::lim)?),
            6 => for (g, e) in r.many(|r| Ok(((r.val()?, r.u8()? == 1), r.expr()?)))? { m.globals.push(g); m.inits.push(e); },
            7 => m.exports = r.many(|r| Ok((r.name()?, r.u8()?, r.u32()?)))?, 8 => m.start = Some(r.u32()?),
            9 => m.elems = r.many(|r| { let f = r.u32()?; if f > 7 { return Err("invalid element segment".into()); } let mode = if f & 1 == 0 { 0 } else if f & 2 != 0 { 2 } else { 1 }; let table = if f & 3 == 2 { r.u32()? } else { 0 }; let at = if mode == 0 { r.expr()? } else { (0, 0) }; if f & 3 != 0 { if f & 4 != 0 { r.val()?; } else if r.u8()? != 0 { return Err("invalid element kind".into()); } } let (mut funcs, mut exprs) = (vec![], vec![]); if f & 4 != 0 { exprs = r.many(Rd::expr)?; } else { funcs = r.many(Rd::u32)?; } Ok(Elem { mode, table, at, funcs, exprs }) })?,
            10 => m.bodies = r.many(|r| { let n = r.u32()? as usize; let s = r.i; r.take(n)?; Ok((s, s + n)) })?,
            11 => m.datas = r.many(|r| { let f = r.u32()?; if f > 2 { return Err("invalid data segment".into()); } if f == 2 && r.u32()? != 0 { return Err("invalid memory index".into()); } let at = if f != 1 { r.expr()? } else { (0, 0) }; let n = r.u32()? as usize; let s = r.i; r.take(n)?; Ok(Data { mode: (f == 1) as u8, at, b: (s, s + n) }) })?, _ => { r.u32()?; }
        }
        if r.i != end { return Err("section size mismatch".into()); }
    }
    if m.funcs.len() - m.nimp[0] as usize != m.bodies.len() { return Err("function and code section have inconsistent lengths".into()); } if m.funcs.iter().any(|t| *t as usize >= m.types.len()) { return Err("type index out of bounds".into()); } if m.mems.len() > 1 { return Err("multiple memories are not supported".into()); } if m.mems.iter().any(|l| l.0 > 65536 || l.1.is_some_and(|x| x > 65536)) { return Err("memory size must be at most 65536 pages".into()); }
    let mut seen = std::collections::HashSet::new(); for (n, k, i) in &m.exports { let l = match k { 0 => m.funcs.len(), 1 => m.tables.len(), 2 => m.mems.len(), 3 => m.globals.len(), _ => return Err("invalid export kind".into()) }; if *i as usize >= l { return Err("export index out of bounds".into()); } if !seen.insert(n) { return Err(format!("Duplicate export name '{n}'")); } }
    if let Some(s) = m.start { if m.funcs.get(s as usize).is_none_or(|t| *m.types[*t as usize] != (vec![], vec![])) { return Err("invalid start function".into()); } } for e in &m.elems { if e.mode == 0 && e.table as usize >= m.tables.len() || e.funcs.iter().any(|f| *f as usize >= m.funcs.len()) { return Err("element segment out of bounds".into()); } } if m.mems.is_empty() && m.datas.iter().any(|d| d.mode == 0) { return Err("data segment without memory".into()); }
    m.code = (0..m.bodies.len()).map(|_| OnceCell::new()).collect(); if b.len() < 64 << 10 { for i in 0..m.bodies.len() { m.code(i)?; } } Ok(m)
}
impl Module { fn code(&self, i: usize) -> Bad<Rc<Code>> { self.code[i].get_or_init(|| compile(self, i).map(Rc::new).map_err(|e| format!("Compiling function #{} failed: {e}", i + self.nimp[0] as usize))).clone() } fn ty(&self, f: u32) -> &Ty { &self.types[self.funcs[f as usize] as usize] } }

// ---------- Перевод функции ----------
/// Что лежит на воображаемом стеке: значение в своей ячейке, локальная переменная или число
#[derive(Clone, Copy, PartialEq)]
enum V { Slot, Local(u16), Num(u64, bool) }
enum Fix { Op(usize), Tab(usize, usize) }
struct Ctl { kind: u8, h: usize, params: usize, results: usize, pc: u32, fix: Vec<Fix>, skip: Option<usize>, dead: bool }
struct Cx<'a> { m: &'a Module, ops: Vec<I>, st: Vec<V>, nl: usize, max: usize, ctl: Vec<Ctl>, dead: bool, fence: usize, wide: Vec<u64>, tables: Vec<Vec<u32>> }
impl Cx<'_> {
    fn slot(&self, i: usize) -> u16 { (self.nl + i) as u16 }
    fn emit(&mut self, i: I) { if !self.dead { self.ops.push(i); } }
    fn push(&mut self, v: V) -> Bad<u16> { self.st.push(v); let n = self.nl + self.st.len(); if n > 60_000 { return Err("function is too large".into()); } self.max = self.max.max(n); Ok(n as u16 - 1) }
    fn num(&mut self, d: u16, x: u64, is32: bool) { if is32 { self.emit(I::Const(d, x as u32 as i32)); } else { let i = self.wide.iter().take(64).position(|y| *y == x).unwrap_or_else(|| { self.wide.push(x); self.wide.len() - 1 }); self.emit(I::Wide(d, i as u32)); } }
    fn floor(&self) -> usize { self.ctl.last().map(|c| c.h).unwrap_or(0) }
    fn pop(&mut self) -> Bad<(V, usize)> { if self.st.len() <= self.floor() { if self.dead { return Ok((V::Num(0, true), self.st.len())); } return Err("not enough arguments on the stack".into()); } let v = self.st.pop().unwrap(); Ok((v, self.st.len())) }
    /// Ячейка, где лежит значение; число кладётся на своё место
    fn at(&mut self, (v, i): (V, usize)) -> u16 { match v { V::Slot => self.slot(i), V::Local(l) => l, V::Num(x, w) => { let d = self.slot(i); self.max = self.max.max(d as usize + 1); self.num(d, x, w); d } } }
    fn arg(&mut self) -> Bad<u16> { let v = self.pop()?; Ok(self.at(v)) }
    /// Верхние n значений — на свои места
    fn settle(&mut self, n: usize) { let l = self.st.len(); for i in l.saturating_sub(n)..l { let d = self.slot(i); match self.st[i] { V::Slot => {} V::Local(a) => self.emit(I::Mov(d, a)), V::Num(x, w) => self.num(d, x, w) } self.st[i] = V::Slot; } }
    fn all(&mut self) { let n = self.st.len(); self.settle(n); }
    /// В переменную сейчас запишут: кто на неё ссылался, получает копию
    fn save(&mut self, l: u16) { for i in 0..self.st.len() { if self.st[i] == V::Local(l) { let d = self.slot(i); self.emit(I::Mov(d, l)); self.st[i] = V::Slot; } } }
    fn label(&self, n: u32) -> Bad<(usize, usize)> { let i = self.ctl.len().checked_sub(1 + n as usize).ok_or("invalid branch depth")?; let c = &self.ctl[i]; Ok((i, if c.kind == 3 { c.params } else { c.results })) }
    /// Верхние n значений переезжают туда, где их ждёт метка
    fn carry(&mut self, i: usize, n: usize) { let (h, l) = (self.ctl[i].h, self.st.len()); if l < n { return; } if l - n != h { for k in 0..n { let (a, b) = (self.slot(l - n + k), self.slot(h + k)); self.emit(I::Mov(b, a)); } } }
    fn goto(&mut self, i: usize, op: I) { if self.dead { return; } let at = self.ops.len(); self.ops.push(op); if self.ctl[i].kind == 3 { let pc = self.ctl[i].pc; self.ops[at].aim(pc); } else { self.ctl[i].fix.push(Fix::Op(at)); } }
    /// Переход по условию; сравнение прямо перед ним сливается с переходом
    fn cond(&mut self, c: (V, usize), no: bool) -> I { if c.0 == V::Slot && self.ops.len() > self.fence && !self.dead { let d = self.slot(c.1); let mut l = *self.ops.last().unwrap(); if l.dest().copied() == Some(d) { if let Some(j) = l.jump(no) { self.ops.pop(); return j; } } } let a = self.at(c); if no { I::Not(a, 0) } else { I::If(a, 0) } }
    fn land(&mut self, f: Vec<Fix>) { let pc = self.ops.len() as u32; self.fence = self.ops.len(); for x in f { match x { Fix::Op(i) => self.ops[i].aim(pc), Fix::Tab(t, k) => self.tables[t][k] = pc } } }
    fn kill(&mut self) { let h = self.floor(); self.st.truncate(h); self.dead = true; }
    fn call(&mut self, t: &Ty) -> Bad<u16> { let (p, r) = (t.0.len(), t.1.len()); if self.st.len() < self.floor() + p { if !self.dead { return Err("not enough arguments on the stack for call".into()); } let h = self.floor(); self.st.truncate(h); for _ in 0..r { self.push(V::Slot)?; } return Ok(0); } self.settle(p); let n = self.st.len() - p; self.st.truncate(n); for _ in 0..r { self.push(V::Slot)?; } Ok(self.slot(n)) }
}
fn compile(m: &Module, idx: usize) -> Bad<Code> {
    let ty = m.ty(idx as u32 + m.nimp[0]).clone(); let (s, e) = m.bodies[idx]; let mut r = Rd { b: &m.b[..e], i: s }; let mut nl = ty.0.len(); for (n, _) in r.many(|r| Ok((r.u32()?, r.val()?)))? { nl = nl.checked_add(n as usize).filter(|n| *n <= 50_000).ok_or("local count too large")?; }
    let mut c = Cx { m, ops: vec![], st: vec![], nl, max: nl + ty.1.len(), ctl: vec![Ctl { kind: 2, h: 0, params: 0, results: ty.1.len(), pc: 0, fix: vec![], skip: None, dead: false }], dead: false, fence: 0, wide: vec![], tables: vec![] };
    let mem = |m: &Module| if m.mems.is_empty() { Err("memory index 0 exceeds number of declared memories".to_string()) } else { Ok(()) };
    let block = |r: &mut Rd| -> Bad<(usize, usize)> { let x = r.int(33)?; if x >= 0 { let t = m.types.get(x as usize).ok_or("block type index out of bounds")?; Ok((t.0.len(), t.1.len())) } else { match (x & 127) as u8 { 0x40 => Ok((0, 0)), I32 | I64 | F32 | F64 | FUNC | EXT => Ok((0, 1)), _ => Err("invalid block type".into()) } } };
    while !c.ctl.is_empty() {
        if c.ops.len() > 8_000_000 { return Err("function is too large".into()); } let op = r.u8()? as u32;
        match op {
            0x00 => { c.emit(I::Trap); c.kill(); } 0x01 => {}
            0x02 | 0x03 | 0x04 => { let (p, n) = block(&mut r)?; let j = if op == 4 { let v = c.pop()?; Some(v) } else { None };
                // Сначала условие: значения на местах не должны разорвать пару «сравнение — переход»
                let j = match j { Some(v) if v.0 == V::Slot && c.st.iter().all(|x| *x == V::Slot) => Some(c.cond(v, true)), Some(v) => { let a = c.at(v); c.all(); Some(I::Not(a, 0)) } None => { c.all(); None } };
                if c.st.len() < c.floor() + p { if c.dead { let h = c.floor(); c.st.truncate(h); for _ in 0..p { c.push(V::Slot)?; } } else { return Err("not enough arguments on the stack for block".into()); } } let h = c.st.len() - p; let skip = j.filter(|_| !c.dead).map(|j| { c.ops.push(j); c.ops.len() - 1 }); if op == 3 { c.fence = c.ops.len(); c.emit(I::Tick); }
                let pc = c.ops.len() as u32 - (op == 3 && !c.dead) as u32; let dead = c.dead; c.ctl.push(Ctl { kind: op as u8, h, params: p, results: n, pc, fix: vec![], skip, dead }); c.fence = c.ops.len(); }
            0x05 => { let i = c.ctl.len() - 1; if c.ctl[i].kind != 4 { return Err("else does not match an if".into()); } let n = c.ctl[i].results; if !c.dead { if c.st.len() != c.ctl[i].h + n { return Err("expected elements on the stack for fallthru".into()); } c.settle(n); c.goto(i, I::Br(0)); } let k = &mut c.ctl[i]; k.kind = 5; let (h, p, skip) = (k.h, k.params, k.skip.take()); c.dead = c.ctl[i].dead; c.st.truncate(h); for _ in 0..p { c.push(V::Slot)?; } if let Some(s) = skip { c.land(vec![Fix::Op(s)]); } }
            0x0b => { let i = c.ctl.len() - 1; let (h, n) = (c.ctl[i].h, c.ctl[i].results); if !c.dead { if c.st.len() != h + n { return Err("expected elements on the stack for fallthru".into()); } c.settle(n); } let k = c.ctl.pop().unwrap(); if k.kind == 4 && k.params != k.results { return Err("type error in fallthru: if without else".into()); }
                let live = !c.dead || !k.fix.is_empty() || k.skip.is_some(); let mut f = k.fix; f.extend(k.skip.map(Fix::Op)); c.land(f); c.dead = k.dead || !live; c.st.truncate(h); for _ in 0..n { c.push(V::Slot)?; } if c.ctl.is_empty() { c.dead = false; let a = c.slot(0); c.emit(I::Ret(a, n as u16)); } }
            0x0c => { let d = r.u32()?; let (i, n) = c.label(d)?; need(&c, n)?; c.settle(n); c.carry(i, n); c.goto(i, I::Br(0)); c.kill(); }
            0x0d => { let d = r.u32()?; let (i, n) = c.label(d)?; let v = c.pop()?; need(&c, n)?; if n == 0 { let j = c.cond(v, false); c.goto(i, j); } else { let a = c.at(v); c.settle(n); if c.dead || c.st.len() - n == c.ctl[i].h { c.goto(i, I::If(a, 0)); } else { let at = c.ops.len(); c.emit(I::Not(a, 0)); c.carry(i, n); c.goto(i, I::Br(0)); c.land(vec![Fix::Op(at)]); } } }
            0x0e => { let l = r.many(Rd::u32)?; let d = r.u32()?; let a = c.arg()?; let t = c.tables.len(); let (_, n) = c.label(d)?; need(&c, n)?; c.settle(n); if !c.dead { c.tables.push(vec![0; l.len() + 1]); c.ops.push(I::Table(a, t as u32)); }
                for (k, x) in l.into_iter().chain([d]).enumerate() { let (i, m) = c.label(x)?; if m != n { return Err("br_table: label arity inconsistent".into()); } if c.dead { continue; } if n > 0 && c.st.len() - n != c.ctl[i].h { let pc = c.ops.len() as u32; c.tables[t][k] = pc; c.carry(i, n); c.goto(i, I::Br(0)); } else if c.ctl[i].kind == 3 { c.tables[t][k] = c.ctl[i].pc; } else { c.ctl[i].fix.push(Fix::Tab(t, k)); } } c.kill(); }
            0x0f => { let n = ty.1.len(); need(&c, n)?; c.settle(n); let a = c.slot(c.st.len().saturating_sub(n)); c.emit(I::Ret(a, n as u16)); c.kill(); }
            0x10 => { let f = r.u32()?; if f as usize >= m.funcs.len() { return Err("function index out of bounds".into()); } let t = m.ty(f).clone(); let b = c.call(&t)?; c.emit(I::Call(f, b)); c.fence = c.ops.len(); }
            0x11 => { let t = r.u32()?; let tb = r.u32()?; if tb as usize >= m.tables.len() { return Err("table index out of bounds".into()); } let ty = m.types.get(t as usize).ok_or("type index out of bounds")?.clone(); let v = c.pop()?; let a = c.at(v); let b = c.call(&ty)?; c.emit(I::Ind(tb as u16, a, t, b)); c.fence = c.ops.len(); }
            0x1a => { c.pop()?; } 0x1b | 0x1c => { if op == 0x1c { r.many(Rd::val)?; } let (z, b, a) = (c.arg()?, c.arg()?, c.arg()?); let d = c.push(V::Slot)?; c.emit(I::Sel(d, a, b, z)); }
            0x20..=0x22 => { let l = r.u32()?; if l as usize >= nl { return Err("invalid local index".into()); } let l = l as u16; if op == 0x20 { c.push(V::Local(l))?; continue; } let v = c.pop()?; if v.0 != V::Local(l) { let n = c.ops.len(); c.save(l); let mut done = false; if v.0 == V::Slot && !c.dead && c.ops.len() == n && n > c.fence { let s = c.slot(v.1); if let Some(d) = c.ops[n - 1].dest() { if *d == s { *d = l; done = true; } } } if !done { match v.0 { V::Num(x, w) => c.num(l, x, w), v0 => { let a = c.at((v0, v.1)); c.emit(I::Mov(l, a)); } } } } if op == 0x22 { c.push(V::Local(l))?; } }
            0x23 | 0x24 => { let g = r.u32()?; let t = m.globals.get(g as usize).ok_or("invalid global index")?; if op == 0x23 { let d = c.push(V::Slot)?; c.emit(I::GGet(d, g)); } else { if !t.1 { return Err("immutable global cannot be assigned".into()); } let a = c.arg()?; c.emit(I::GSet(a, g)); } }
            0x25 | 0x26 => { let t = r.u32()?; tab(m, t)?; if op == 0x25 { let a = c.arg()?; let d = c.push(V::Slot)?; c.emit(I::TGet(d, a, t as u16)); } else { let (v, a) = (c.arg()?, c.arg()?); c.emit(I::TSet(a, v, t as u16)); } }
            0x28..=0x35 => { mem(m)?; r.u32()?; let o = r.u32()?; let a = c.arg()?; let d = c.push(V::Slot)?; c.emit(I::load(op, d, a, o).unwrap()); }
            0x36..=0x3e => { mem(m)?; r.u32()?; let o = r.u32()?; let (v, a) = (c.arg()?, c.arg()?); c.emit(I::store(op, a, v, o).unwrap()); }
            0x3f => { mem(m)?; r.u8()?; let d = c.push(V::Slot)?; c.emit(I::MSize(d)); } 0x40 => { mem(m)?; r.u8()?; let a = c.arg()?; let d = c.push(V::Slot)?; c.emit(I::MGrow(d, a)); }
            0x41 => { let x = r.int(32)?; c.push(V::Num(x as u32 as u64, true))?; } 0x42 => { let x = r.int(64)?; c.push(V::Num(x as u64, false))?; } 0x43 => { let x = u32::from_le_bytes(r.take(4)?.try_into().unwrap()); c.push(V::Num(x as u64, true))?; } 0x44 => { let x = u64::from_le_bytes(r.take(8)?.try_into().unwrap()); c.push(V::Num(x, false))?; }
            0xd0 => { r.val()?; c.push(V::Num(0, true))?; } 0xd1 => { let a = c.arg()?; let d = c.push(V::Slot)?; c.emit(I::Eqz6(d, a)); } 0xd2 => { let f = r.u32()?; if f as usize >= m.funcs.len() { return Err("function index out of bounds".into()); } let d = c.push(V::Slot)?; c.emit(I::Fun(d, f)); }
            0xfc => { let s = r.u32()?; match s {
                0..=7 => { let a = c.arg()?; let d = c.push(V::Slot)?; c.emit(I::one(0x100 + s, d, a).unwrap()); }
                8 => { mem(m)?; let i = r.u32()?; r.u8()?; if i as usize >= m.datas.len() { return Err("invalid data segment index".into()); } let b = three(&mut c)?; c.emit(I::MInit(b, i)); } 9 => { let i = r.u32()?; if i as usize >= m.datas.len() { return Err("invalid data segment index".into()); } c.emit(I::DDrop(i)); } 10 => { mem(m)?; r.u8()?; r.u8()?; let b = three(&mut c)?; c.emit(I::MCopy(b)); } 11 => { mem(m)?; r.u8()?; let b = three(&mut c)?; c.emit(I::MFill(b)); }
                12 => { let i = r.u32()?; let t = r.u32()?; tab(m, t)?; if i as usize >= m.elems.len() { return Err("invalid element segment index".into()); } let b = three(&mut c)?; c.emit(I::TInit(b, t as u16, i)); } 13 => { let i = r.u32()?; if i as usize >= m.elems.len() { return Err("invalid element segment index".into()); } c.emit(I::EDrop(i)); } 14 => { let (a, b) = (r.u32()?, r.u32()?); tab(m, a)?; tab(m, b)?; let s = three(&mut c)?; c.emit(I::TCopy(s, a as u16, b as u16)); }
                15 => { let t = r.u32()?; tab(m, t)?; if !c.dead && c.st.len() < c.floor() + 2 { return Err("not enough arguments on the stack".into()); } c.settle(2); c.pop()?; c.pop()?; let d = c.push(V::Slot)?; c.emit(I::TGrow(d, t as u16)); } 16 => { let t = r.u32()?; tab(m, t)?; let d = c.push(V::Slot)?; c.emit(I::TSize(d, t as u16)); } 17 => { let t = r.u32()?; tab(m, t)?; let b = three(&mut c)?; c.emit(I::TFill(b, t as u16)); }
                _ => return Err(format!("invalid numeric opcode 0xfc{s:02x}")) } }
            _ => { if I::one(op, 0, 0).is_some() { let a = c.arg()?; let d = c.push(V::Slot)?; c.emit(I::one(op, d, a).unwrap()); }
                else if I::two(op, 0, 0, 0).is_some() { let b = c.pop()?; let n = if let V::Num(x, true) = b.0 { I::num(op, 0, 0, x as u32 as i32) } else { None }; if n.is_some() { let V::Num(x, _) = b.0 else { unreachable!() }; let a = c.arg()?; let d = c.push(V::Slot)?; c.emit(I::num(op, d, a, x as u32 as i32).unwrap()); } else { let b = c.at(b); let a = c.arg()?; let d = c.push(V::Slot)?; c.emit(I::two(op, d, a, b).unwrap()); } }
                else { return Err(format!("invalid opcode 0x{op:x}")); } }
        }
    }
    if r.i != e { return Err("function body must end with \"end\" opcode".into()); } c.ops.shrink_to_fit(); Ok(Code { ops: c.ops, frame: c.max + 1, params: ty.0.len(), locals: nl, wide: c.wide, tables: c.tables })
}
fn need(c: &Cx, n: usize) -> Bad<()> { if !c.dead && c.st.len() < c.floor() + n { Err("expected elements on the stack for branch".into()) } else { Ok(()) } }
fn tab(m: &Module, t: u32) -> Bad<()> { if (t as usize) < m.tables.len() { Ok(()) } else { Err("table index out of bounds".into()) } }
fn three(c: &mut Cx) -> Bad<u16> { if !c.dead && c.st.len() < c.floor() + 3 { return Err("not enough arguments on the stack".into()); } c.settle(3); for _ in 0..3 { c.pop()?; } let l = c.st.len(); Ok(c.slot(l)) }

// ---------- Выполнение ----------
#[derive(Clone)]
enum Func { Own { inst: u32, code: u32, ty: Ty }, Host { f: Value, ty: Ty } }
struct Inst { m: Rc<Module>, funcs: Vec<u32>, tables: Vec<u32>, mem: Option<u32>, globals: Vec<u32>, elems: Vec<Option<Vec<u64>>>, datas: Vec<bool> }
struct Mem { buf: Gc, max: Option<u32>, out: bool }
struct Tab { v: Vec<u64>, max: Option<u32>, ty: u8 }
struct Glob { v: u64, ty: u8, set: bool }
#[derive(Default)]
pub struct Store { mods: Vec<Rc<Module>>, insts: Vec<Rc<std::cell::RefCell<Inst>>>, funcs: Vec<(Func, Option<Value>)>, mems: Vec<Mem>, tabs: Vec<Tab>, globs: Vec<Glob>, ext: Vec<Value>, extk: HashMap<HKey, usize>, stack: Vec<u64>, deep: usize, pages: usize }
impl Store { pub fn trace(&self, f: &mut dyn FnMut(&Value)) { for x in &self.funcs { if let Func::Host { f: h, .. } = &x.0 { f(h); } if let Some(v) = &x.1 { f(v); } } for x in &self.mems { f(&Obj(x.buf)); } for x in &self.ext { f(x); } } }
struct Frame { inst: u32, code: Rc<Code>, pc: usize, base: usize }

fn trap<T>(vm: &mut Vm, s: &str) -> R<T> { let d = vm.host.dollar.unwrap(); let f = vm.get_s(&Obj(d), "trap")?; let e = vm.call(&f, Undef, &[Value::s(s)])?; Err(e) }
fn lift(vm: &mut Vm, m: u32) -> Vec<u8> { let x = &mut vm.wasm.mems[m as usize]; if x.out { return vec![]; } x.out = true; let g = x.buf; if let Kind::Buf(b) = &mut vm.om(g).k { std::mem::take(b) } else { vec![] } }
fn lower(vm: &mut Vm, m: Option<u32>, b: &mut Vec<u8>) { let Some(m) = m else { return }; let x = &mut vm.wasm.mems[m as usize]; if !x.out { return; } x.out = false; let g = x.buf; if let Kind::Buf(d) = &mut vm.om(g).k { *d = std::mem::take(b); } }
/// Память растёт: у страницы появляется новый ArrayBuffer, старый пустеет
fn grow(vm: &mut Vm, m: u32, b: &mut Vec<u8>, n: u32) -> i32 { let old = (b.len() / PAGE) as u32; let max = vm.wasm.mems[m as usize].max.unwrap_or(65536).min(MAX_PAGES); let Some(to) = old.checked_add(n).filter(|t| *t <= max) else { return -1 }; if vm.wasm.pages + n as usize > MAX_PAGES as usize || b.try_reserve_exact(n as usize * PAGE).is_err() { return -1; } vm.wasm.pages += n as usize; b.resize(to as usize * PAGE, 0); let g = buffer(vm, vec![]); vm.wasm.mems[m as usize].buf = g; old as i32 }
fn to_slot(vm: &mut Vm, v: &Value, t: u8) -> R<u64> { Ok(match t { I32 => { let (b, _) = wr(vm, v, 5)?; u32::from_le_bytes(b[..4].try_into().unwrap()) as u64 } I64 => { let v = if let Big(_) = v { v.clone() } else { let d = vm.host.dollar.unwrap(); let f = vm.get_s(&Obj(d), "big")?; vm.call(&f, Undef, &[v.clone()])? }; u64::from_le_bytes(wr(vm, &v, 9)?.0) } F32 => (vm.to_num(v)? as f32).to_bits() as u64, F64 => vm.to_num(v)?.to_bits(),
    FUNC => match v { Null => 0, v => match own(vm, v) { Some(i) => i as u64 + 1, None => return vm.terr("function-typed object expected") } }, _ => match v { Null => 0, v => { let k = v.hkey(); if let Some(i) = vm.wasm.extk.get(&k) { return Ok(*i as u64 + 1); } let i = vm.wasm.ext.len(); vm.wasm.ext.push(v.clone()); vm.wasm.extk.insert(k, i); i as u64 + 1 } } }) }
fn from_slot(vm: &mut Vm, x: u64, t: u8) -> Value { match t { I32 => Num(x as u32 as i32 as f64), I64 => rd(&x.to_le_bytes(), 9), F32 => Num(f32::from_bits(x as u32) as f64), F64 => Num(f64::from_bits(x)), FUNC => if x == 0 || x as usize > vm.wasm.funcs.len() { Null } else { func(vm, x as u32 - 1) }, _ => if x == 0 { Null } else { vm.wasm.ext.get(x as usize - 1).cloned().unwrap_or(Undef) } } }
/// Функция модуля, отданная странице: одна и та же для одного номера
fn func(vm: &mut Vm, i: u32) -> Value { if let Some(v) = &vm.wasm.funcs[i as usize].1 { return v.clone(); } let n = match &vm.wasm.funcs[i as usize].0 { Func::Own { ty, .. } | Func::Host { ty, .. } => ty.0.len() }; let name = match &vm.wasm.funcs[i as usize].0 { Func::Own { inst, code, .. } => vm.wasm.insts[*inst as usize].borrow().m.nimp[0] + code, _ => 0 }; let g = vm.native(&name.to_string(), n as u32, |vm, _, a| { let Num(i) = vm.data(0) else { return Ok(Undef) }; let v: Vec<Value> = (0..a.n).map(|k| vm.arg(a, k)).collect(); invoke(vm, i as u32, &v) }, false); if let Kind::Native(n) = &mut vm.om(g).k { n.data = vec![Num(i as f64), Str("wasm".into())]; } vm.wasm.funcs[i as usize].1 = Some(Obj(g)); Obj(g) }
fn own(vm: &Vm, v: &Value) -> Option<u32> { if let Kind::Native(n) = &vm.o(v.obj()?).k { if let [Num(i), Str(s)] = &n.data[..] { if s.s() == "wasm" { return Some(*i as u32); } } } None }
fn invoke(vm: &mut Vm, f: u32, a: &[Value]) -> R {
    let ty = match &vm.wasm.funcs[f as usize].0 { Func::Own { ty, .. } | Func::Host { ty, .. } => ty.clone() }; let mut s = Vec::with_capacity(ty.0.len()); for (i, t) in ty.0.iter().enumerate() { let v = a.get(i).cloned().unwrap_or(Undef); s.push(to_slot(vm, &v, *t)?); }
    let r = run(vm, f, s)?; let k = vm.keep.len(); let mut o = vec![]; for (x, t) in r.into_iter().zip(&ty.1) { let v = from_slot(vm, x, *t); vm.keep.push(v.clone()); o.push(v); } let r = match o.len() { 0 => Undef, 1 => o.pop().unwrap(), _ => vm.array(o) }; vm.keep.truncate(k); Ok(r)
}
fn host(vm: &mut Vm, f: &Value, ty: &Ty, args: &[u64]) -> R<Vec<u64>> {
    let k = vm.keep.len(); let mut v = vec![]; for (x, t) in args.iter().zip(&ty.0) { let x = from_slot(vm, *x, *t); vm.keep.push(x.clone()); v.push(x); } let r = vm.call(f, Undef, &v); vm.keep.truncate(k); let r = r?;
    match ty.1.len() { 0 => Ok(vec![]), 1 => Ok(vec![to_slot(vm, &r, ty.1[0])?]), n => { let l = vm.list(&r)?; if l.len() != n { return vm.terr("multi-return length mismatch"); } let mut o = vec![]; for (x, t) in l.iter().zip(&ty.1) { o.push(to_slot(vm, x, *t)?); } Ok(o) } }
}
fn run(vm: &mut Vm, f: u32, args: Vec<u64>) -> R<Vec<u64>> {
    if let Func::Host { f, ty } = vm.wasm.funcs[f as usize].0.clone() { return host(vm, &f, &ty, &args); }
    if vm.wasm.deep > 200 { return vm.rerr("Maximum call stack size exceeded"); } vm.wasm.deep += 1; let mut st = std::mem::take(&mut vm.wasm.stack); let mut fr: Vec<Frame> = vec![]; let mut mem: Vec<u8> = vec![]; let mut have: Option<u32> = None;
    let r = exec(vm, f, args, &mut st, &mut fr, &mut mem, &mut have); lower(vm, have, &mut mem); if st.len() > 1 << 16 { st.truncate(1 << 16); st.shrink_to_fit(); } vm.wasm.stack = st; vm.wasm.deep -= 1; r
}
#[allow(clippy::too_many_arguments)]
fn exec(vm: &mut Vm, first: u32, args: Vec<u64>, st: &mut Vec<u64>, fr: &mut Vec<Frame>, mem: &mut Vec<u8>, have: &mut Option<u32>) -> R<Vec<u64>> {
    if st.len() < args.len() + 1 { st.resize(1024.max(args.len() + 1), 0); } st[..args.len()].copy_from_slice(&args); let mut next = Some((first, 0usize)); let mut fuel = 0u32; let mut last = 0usize;
    'call: loop {
        if let Some((f, base)) = next.take() {
            match vm.wasm.funcs[f as usize].0.clone() {
                Func::Own { inst, code, .. } => {
                    fuel += 1; if fuel & 0x3fff == 0 { vm.pause()?; } if fr.len() >= DEPTH { return vm.rerr("Maximum call stack size exceeded"); } let i = vm.wasm.insts[inst as usize].clone(); let c = match i.borrow().m.code(code as usize) { Ok(c) => c, Err(e) => { return trap(vm, &e); } };
                    if st.len() < base + c.frame { if base + c.frame > STACK { return vm.rerr("Maximum call stack size exceeded"); } st.resize((base + c.frame).max(st.len() * 2).min(STACK), 0); } st[base + c.params..base + c.locals].fill(0); fr.push(Frame { inst, code: c, pc: 0, base });
                }
                Func::Host { f, ty } => { let a = st[base..base + ty.0.len()].to_vec(); lower(vm, have.take(), mem); let r = host(vm, &f, &ty, &a)?; if st.len() < base + r.len() { st.resize(base + r.len(), 0); } st[base..base + r.len()].copy_from_slice(&r); if fr.is_empty() { last = base; } }
            }
        }
        let Some(cur) = fr.last_mut() else { let n = match &vm.wasm.funcs[first as usize].0 { Func::Own { ty, .. } | Func::Host { ty, .. } => ty.1.len() }; return Ok(st[last..last + n].to_vec()); };
        let (code, base, inst, mut pc) = (cur.code.clone(), cur.base, cur.inst, cur.pc); let ii = vm.wasm.insts[inst as usize].clone(); let im = ii.borrow().mem; if *have != im { lower(vm, have.take(), mem); if let Some(m) = im { *mem = lift(vm, m); *have = Some(m); } } let ops = &code.ops[..]; let r = &mut st[base..base + code.frame];
        macro_rules! bad { ($s:expr) => { return trap(vm, $s) } }
        loop {
            let op = ops[pc]; pc += 1;
            step!(op, r, mem, pc, bad, other, match other {
                I::Wide(d, i) => r[d as usize] = code.wide[i as usize],
                I::Tick => { fuel += 1; if fuel & 0x3fff == 0 { vm.pause()?; } }
                I::GGet(d, g) => { let g = ii.borrow().globals[g as usize]; r[d as usize] = vm.wasm.globs[g as usize].v; } I::GSet(a, g) => { let g = ii.borrow().globals[g as usize]; vm.wasm.globs[g as usize].v = r[a as usize]; }
                I::Table(a, t) => { let t = &code.tables[t as usize]; let i = (r[a as usize] as u32 as usize).min(t.len() - 1); pc = t[i] as usize; }
                I::Ret(a, n) => { for k in 0..n as usize { r[k] = r[a as usize + k]; } fr.pop(); last = base; continue 'call; }
                I::Call(f, b) => { let f = ii.borrow().funcs[f as usize]; fr.last_mut().unwrap().pc = pc; next = Some((f, base + b as usize)); continue 'call; }
                I::Ind(t, a, ty, b) => { let i = ii.borrow(); let want = &i.m.types[ty as usize]; let x = match vm.wasm.tabs[i.tables[t as usize] as usize].v.get(r[a as usize] as u32 as usize) { None => { drop(i); bad!("table index is out of bounds") } Some(0) => { drop(i); bad!("null function or function signature mismatch") } Some(x) => (*x as u32).wrapping_sub(1) }; if x as usize >= vm.wasm.funcs.len() { drop(i); bad!("null function or function signature mismatch") } let same = match &vm.wasm.funcs[x as usize].0 { Func::Own { ty, .. } | Func::Host { ty, .. } => Rc::ptr_eq(ty, want) || ty == want }; drop(i); if !same { bad!("null function or function signature mismatch"); } fr.last_mut().unwrap().pc = pc; next = Some((x, base + b as usize)); continue 'call; }
                I::Trap => bad!("unreachable"), I::Fun(d, f) => r[d as usize] = ii.borrow().funcs[f as usize] as u64 + 1,
                I::MSize(d) => r[d as usize] = (mem.len() / PAGE) as u64, I::MGrow(d, a) => { let n = r[a as usize] as u32; r[d as usize] = grow(vm, have.unwrap(), mem, n) as u32 as u64; }
                I::MFill(b) => { let b = b as usize; let (d, v, n) = (r[b] as u32 as usize, r[b + 1] as u8, r[b + 2] as u32 as usize); match mem.get_mut(d..d + n) { Some(x) => x.fill(v), None => bad!("memory access out of bounds") } }
                I::MCopy(b) => { let b = b as usize; let (d, s, n) = (r[b] as u32 as usize, r[b + 1] as u32 as usize, r[b + 2] as u32 as usize); if d + n > mem.len() || s + n > mem.len() { bad!("memory access out of bounds"); } mem.copy_within(s..s + n, d); }
                I::MInit(b, i) => { let b = b as usize; let (d, s, n) = (r[b] as u32 as usize, r[b + 1] as u32 as usize, r[b + 2] as u32 as usize); let k = ii.borrow(); let (p, q) = if k.datas[i as usize] { (0, 0) } else { k.m.datas[i as usize].b }; let src = &k.m.b[p..q]; if s + n > src.len() || d + n > mem.len() { drop(k); bad!("memory access out of bounds"); } mem[d..d + n].copy_from_slice(&src[s..s + n]); } I::DDrop(i) => ii.borrow_mut().datas[i as usize] = true, I::EDrop(i) => ii.borrow_mut().elems[i as usize] = None,
                I::TGet(d, a, t) => { let t = ii.borrow().tables[t as usize]; match vm.wasm.tabs[t as usize].v.get(r[a as usize] as u32 as usize) { Some(x) => r[d as usize] = *x, None => bad!("table index is out of bounds") } } I::TSet(a, v, t) => { let t = ii.borrow().tables[t as usize]; match vm.wasm.tabs[t as usize].v.get_mut(r[a as usize] as u32 as usize) { Some(x) => *x = r[v as usize], None => bad!("table index is out of bounds") } }
                I::TSize(d, t) => { let t = ii.borrow().tables[t as usize]; r[d as usize] = vm.wasm.tabs[t as usize].v.len() as u64; } I::TGrow(d, t) => { let t = ii.borrow().tables[t as usize]; let (v, n) = (r[d as usize], r[d as usize + 1] as u32); r[d as usize] = tgrow(vm, t, n, v) as u32 as u64; }
                I::TFill(b, t) => { let b = b as usize; let t = ii.borrow().tables[t as usize]; let (d, v, n) = (r[b] as u32 as usize, r[b + 1], r[b + 2] as u32 as usize); match vm.wasm.tabs[t as usize].v.get_mut(d..d + n) { Some(x) => x.fill(v), None => bad!("table index is out of bounds") } }
                I::TCopy(b, x, y) => { let b = b as usize; let (x, y) = { let i = ii.borrow(); (i.tables[x as usize] as usize, i.tables[y as usize] as usize) }; let (d, s, n) = (r[b] as u32 as usize, r[b + 1] as u32 as usize, r[b + 2] as u32 as usize); let l = vm.wasm.tabs[y].v.get(s..s + n).map(|v| v.to_vec()); match (l, vm.wasm.tabs[x].v.get_mut(d..d + n)) { (Some(l), Some(v)) => v.copy_from_slice(&l), _ => bad!("table index is out of bounds") } }
                I::TInit(b, t, e) => { let b = b as usize; let (d, s, n) = (r[b] as u32 as usize, r[b + 1] as u32 as usize, r[b + 2] as u32 as usize); let i = ii.borrow(); let l = i.elems[e as usize].as_deref().unwrap_or(&[]).get(s..s + n).map(|v| v.to_vec()); let t = i.tables[t as usize] as usize; drop(i); match (l, vm.wasm.tabs[t].v.get_mut(d..d + n)) { (Some(l), Some(v)) => v.copy_from_slice(&l), _ => bad!("table index is out of bounds") } }
                _ => unreachable!(),
            });
        }
    }
}
fn tgrow(vm: &mut Vm, t: u32, n: u32, v: u64) -> i32 { let t = &mut vm.wasm.tabs[t as usize]; let old = t.v.len() as u32; let Some(to) = old.checked_add(n).filter(|x| *x <= t.max.unwrap_or(10_000_000).min(10_000_000)) else { return -1 }; t.v.resize(to as usize, v); old as i32 }

// ---------- Для JavaScript ----------
fn init(vm: &Vm, m: &Module, funcs: &[u32], globs: &[u32], e: (usize, usize)) -> u64 {
    let mut r = Rd { b: &m.b[..e.1], i: e.0 }; let mut s: Vec<u64> = vec![]; while let Ok(op) = r.u8() { match op { 0x41 => s.push(r.int(32).unwrap_or(0) as u32 as u64), 0x42 => s.push(r.int(64).unwrap_or(0) as u64), 0x43 => s.push(u32::from_le_bytes(r.take(4).unwrap().try_into().unwrap()) as u64), 0x44 => s.push(u64::from_le_bytes(r.take(8).unwrap().try_into().unwrap())), 0x23 => s.push(globs.get(r.u32().unwrap_or(0) as usize).map(|g| vm.wasm.globs[*g as usize].v).unwrap_or(0)), 0xd2 => s.push(funcs.get(r.u32().unwrap_or(0) as usize).map(|f| *f as u64 + 1).unwrap_or(0)), 0xd0 => { let _ = r.u8(); s.push(0); }
        0x6a..=0x6c | 0x7c..=0x7e => { let (b, a) = (s.pop().unwrap_or(0), s.pop().unwrap_or(0)); let x = match op { 0x6a | 0x7c => a.wrapping_add(b), 0x6b | 0x7d => a.wrapping_sub(b), _ => a.wrapping_mul(b) }; s.push(if op < 0x7c { x as u32 as u64 } else { x }); } _ => break } } s.pop().unwrap_or(0)
}
fn tname(t: u8) -> &'static str { match t { I32 => "i32", I64 => "i64", F32 => "f32", F64 => "f64", FUNC => "funcref", _ => "externref" } }
fn tcode(s: &str) -> Option<u8> { Some(match s { "i32" => I32, "i64" => I64, "f32" => F32, "f64" => F64, "anyfunc" | "funcref" => FUNC, "externref" => EXT, _ => return None }) }
fn new_mem(vm: &mut Vm, min: u32, max: Option<u32>) -> R<u32> { if min > MAX_PAGES || vm.wasm.pages + min as usize > MAX_PAGES as usize { return vm.rerr("WebAssembly.Memory(): could not allocate memory"); } vm.wasm.pages += min as usize; let buf = buffer(vm, vec![0; min as usize * PAGE]); vm.wasm.mems.push(Mem { buf, max, out: false }); Ok(vm.wasm.mems.len() as u32 - 1) }
const LINK: &str = "LinkError: ";
/// Ошибка связывания: JS превратит её в WebAssembly.LinkError
fn link<T>(vm: &mut Vm, s: String) -> R<T> { Err(vm.error("TypeError", &format!("{LINK}{s}"))) }
/// l — по одному значению на импорт: функция или номер памяти, таблицы, глобальной переменной
fn instantiate(vm: &mut Vm, mi: usize, l: &[Value]) -> R {
    let m = vm.wasm.mods[mi].clone(); if vm.wasm.insts.len() > 5000 { return vm.rerr("Too many WebAssembly instances"); } let (mut funcs, mut tables, mut mems, mut globals) = (vec![], vec![], vec![], vec![]);
    for (x, v) in m.imports.iter().zip(l) { let who = format!("Import \"{}\" \"{}\": ", x.0, x.1); let i = if let Num(n) = v { *n as usize } else { usize::MAX }; match &x.2 {
        Imp::Func(t) => { let ty = m.types[*t as usize].clone(); if !vm.callable(v) { return link(vm, who + "function import requires a callable"); } if let Some(i) = own(vm, v) { let same = match &vm.wasm.funcs[i as usize].0 { Func::Own { ty: t, .. } | Func::Host { ty: t, .. } => *t == ty }; if !same { return link(vm, who + "imported function does not match the expected type"); } funcs.push(i); } else { funcs.push(vm.wasm.funcs.len() as u32); vm.wasm.funcs.push((Func::Host { f: v.clone(), ty }, None)); } }
        Imp::Table(t, lim) => match vm.wasm.tabs.get(i) { Some(x) if x.ty == *t && x.v.len() >= lim.0 as usize && lim.1.is_none_or(|m| x.max.is_some_and(|y| y <= m)) => tables.push(i as u32), _ => return link(vm, who + "table import requires a compatible WebAssembly.Table") },
        Imp::Mem(lim) => { let ok = vm.wasm.mems.get(i).is_some_and(|x| { let n = if let Kind::Buf(b) = &vm.o(x.buf).k { b.len() / PAGE } else { 0 }; n >= lim.0 as usize && lim.1.is_none_or(|m| x.max.is_some_and(|y| y <= m)) }); if !ok { return link(vm, who + "memory import requires a compatible WebAssembly.Memory"); } mems.push(i as u32) }
        Imp::Global(t, s) => { if *t != I64 && !*s && matches!(v, Num(_)) && i < vm.wasm.globs.len() && vm.wasm.globs[i].ty == *t && vm.wasm.globs[i].set == *s || i < vm.wasm.globs.len() && vm.wasm.globs[i].ty == *t && vm.wasm.globs[i].set == *s { globals.push(i as u32); } else { return link(vm, who + "global import requires a compatible value"); } } } }
    let inst = vm.wasm.insts.len() as u32; for (c, t) in m.funcs[m.nimp[0] as usize..].iter().enumerate() { funcs.push(vm.wasm.funcs.len() as u32); vm.wasm.funcs.push((Func::Own { inst, code: c as u32, ty: m.types[*t as usize].clone() }, None)); }
    for (t, lim) in &m.tables[m.nimp[1] as usize..] { if lim.0 > 10_000_000 { return vm.rerr("table size too large"); } tables.push(vm.wasm.tabs.len() as u32); vm.wasm.tabs.push(Tab { v: vec![0; lim.0 as usize], max: lim.1, ty: *t }); } for lim in &m.mems[m.nimp[2] as usize..] { mems.push(new_mem(vm, lim.0, lim.1)?); }
    for ((t, s), e) in m.globals[m.nimp[3] as usize..].iter().zip(&m.inits) { let v = init(vm, &m, &funcs, &globals, *e); globals.push(vm.wasm.globs.len() as u32); vm.wasm.globs.push(Glob { v, ty: *t, set: *s }); }
    let elems: Vec<Vec<u64>> = m.elems.iter().map(|e| if e.exprs.is_empty() { e.funcs.iter().map(|f| funcs[*f as usize] as u64 + 1).collect() } else { e.exprs.iter().map(|x| init(vm, &m, &funcs, &globals, *x)).collect() }).collect(); let places: Vec<u64> = m.elems.iter().map(|e| if e.mode == 0 { init(vm, &m, &funcs, &globals, e.at) } else { 0 }).collect(); let spots: Vec<u64> = m.datas.iter().map(|d| if d.mode == 0 { init(vm, &m, &funcs, &globals, d.at) } else { 0 }).collect();
    vm.wasm.insts.push(Rc::new(std::cell::RefCell::new(Inst { m: m.clone(), funcs: funcs.clone(), tables: tables.clone(), mem: mems.first().copied(), globals: globals.clone(), elems: m.elems.iter().zip(&elems).map(|(e, l)| (e.mode == 1).then(|| l.clone())).collect(), datas: m.datas.iter().map(|d| d.mode == 0).collect() })));
    for ((e, l), at) in m.elems.iter().zip(&elems).zip(places) { if e.mode == 0 { let at = at as u32 as usize; match vm.wasm.tabs[tables[e.table as usize] as usize].v.get_mut(at..at + l.len()) { Some(x) => x.copy_from_slice(l), None => return trap(vm, "table initializer is out of bounds") } } }
    for (d, at) in m.datas.iter().zip(spots) { if d.mode == 0 { let (at, src) = (at as u32 as usize, &m.b[d.b.0..d.b.1]); let g = vm.wasm.mems[mems[0] as usize].buf; let ok = if let Kind::Buf(b) = &mut vm.om(g).k { b.get_mut(at..at + src.len()).map(|x| x.copy_from_slice(src)).is_some() } else { false }; if !ok { return trap(vm, "data segment is out of bounds"); } } }
    if let Some(s) = m.start { run(vm, funcs[s as usize], vec![])?; }
    let k = vm.keep.len(); let mut o = vec![]; for (n, kind, i) in &m.exports { let i = *i as usize; let v = match kind { 0 => func(vm, funcs[i]), 1 => Num(tables[i] as f64), 2 => Num(mems[i] as f64), _ => Num(globals[i] as f64) }; let e = vm.array(vec![Value::s(n), Num(*kind as f64), v]); vm.keep.push(e.clone()); o.push(e); } let r = vm.array(o); vm.keep.truncate(k); Ok(r)
}
pub fn install(vm: &mut Vm, d: Gc) {
    m(vm, d, "wasm", 1, |vm, _, a| {
        let n = |vm: &mut Vm, i: usize| -> R<f64> { let v = vm.arg(a, i); if v.nullish() { Ok(-1.0) } else { vm.to_num(&v) } }; let op = n(vm, 0)? as u32; let i = if op == 0 || op == 4 && false { 0 } else { n(vm, 1)?.max(0.0) as usize };
        Ok(match op {
            // Разобрать модуль: номер или текст ошибки
            0 => { let v = vm.arg(a, 1); let Some(b) = super::lib::bytes(vm, &v) else { return vm.terr("Argument 0 must be a buffer source") }; match parse(b.into()) { Ok(m) => { vm.wasm.mods.push(Rc::new(m)); Num(vm.wasm.mods.len() as f64 - 1.0) } Err(e) => Value::s(&e) } }
            // Что модулю нужно, что он отдаёт, свои разделы
            1 | 2 => { let m = vm.wasm.mods[i].clone(); let k = vm.keep.len(); let l: Vec<Vec<Value>> = if op == 1 { m.imports.iter().map(|x| vec![Value::s(&x.0), Value::s(&x.1), Num(match x.2 { Imp::Func(_) => 0.0, Imp::Table(..) => 1.0, Imp::Mem(_) => 2.0, Imp::Global(..) => 3.0 }), if let Imp::Global(t, _) = x.2 { Value::s(tname(t)) } else { Undef }]).collect() } else { m.exports.iter().map(|x| vec![Value::s(&x.0), Num(x.1 as f64)]).collect() }; let mut o = vec![]; for x in l { let x = vm.array(x); vm.keep.push(x.clone()); o.push(x); } let r = vm.array(o); vm.keep.truncate(k); r }
            3 => { let v = vm.arg(a, 2); let s = vm.string(&v)?; let m = vm.wasm.mods[i].clone(); let k = vm.keep.len(); let mut o = vec![]; for (_, (p, q)) in m.custom.iter().filter(|c| c.0 == s) { let b = Obj(buffer(vm, m.b[*p..*q].to_vec())); vm.keep.push(b.clone()); o.push(b); } let r = vm.array(o); vm.keep.truncate(k); r }
            4 => { let v = vm.arg(a, 2); let l = vm.list(&v)?; instantiate(vm, i, &l)? }
            // Память: создать, её ArrayBuffer, увеличить
            5 => { let mx = n(vm, 2)?; Num(new_mem(vm, i as u32, (mx >= 0.0).then_some(mx as u32))? as f64) } 6 => Obj(vm.wasm.mems[i].buf), 7 => { let k = n(vm, 2)?; if vm.wasm.mems[i].out { return vm.rerr("memory is in use"); } let mut b = lift(vm, i as u32); let r = if (0.0..65537.0).contains(&k) { grow(vm, i as u32, &mut b, k as u32) } else { -1 }; lower(vm, Some(i as u32), &mut b); if r < 0 { return vm.rerr("WebAssembly.Memory.grow(): Unable to grow instance memory"); } Num(r as f64) }
            // Таблица: создать, длина, взять, положить, увеличить
            8 => { let mx = n(vm, 2)?; let t = vm.arg(a, 3); let t = vm.string(&t)?; let Some(ty) = tcode(&t) else { return vm.terr("Descriptor property 'element' must be a WebAssembly reference type") }; if i > 10_000_000 { return vm.rerr("table size too large"); } vm.wasm.tabs.push(Tab { v: vec![0; i], max: (mx >= 0.0).then_some(mx as u32), ty }); Num(vm.wasm.tabs.len() as f64 - 1.0) } 9 => Num(vm.wasm.tabs[i].v.len() as f64),
            10 => { let k = n(vm, 2)?; let ty = vm.wasm.tabs[i].ty; match vm.wasm.tabs[i].v.get(if k >= 0.0 { k as usize } else { usize::MAX }).copied() { Some(x) => from_slot(vm, x, ty), None => return vm.rerr("invalid address in table") } } 11 => { let k = n(vm, 2)?; let ty = vm.wasm.tabs[i].ty; let v = vm.arg(a, 3); let v = if let (Undef, FUNC) = (&v, ty) { Null } else { v }; let x = to_slot(vm, &v, ty)?; match vm.wasm.tabs[i].v.get_mut(if k >= 0.0 { k as usize } else { usize::MAX }) { Some(p) => *p = x, None => return vm.rerr("invalid address in table") } Undef } 12 => { let k = n(vm, 2)?; let ty = vm.wasm.tabs[i].ty; let v = vm.arg(a, 3); let x = if let Undef = v { 0 } else { to_slot(vm, &v, ty)? }; let r = if k >= 0.0 { tgrow(vm, i as u32, k as u32, x) } else { -1 }; if r < 0 { return vm.rerr("failed to grow table"); } Num(r as f64) }
            // Глобальная переменная: создать, взять, положить
            13 => { let t = vm.arg(a, 1); let t = vm.string(&t)?; let Some(ty) = tcode(&t) else { return vm.terr("Descriptor property 'value' must be a WebAssembly type") }; let set = vm.arg(a, 2).truthy(); let v = vm.arg(a, 3); let v = if let Undef = v { 0 } else { to_slot(vm, &v, ty)? }; vm.wasm.globs.push(Glob { v, ty, set }); Num(vm.wasm.globs.len() as f64 - 1.0) }
            14 => { let (v, t) = (vm.wasm.globs[i].v, vm.wasm.globs[i].ty); from_slot(vm, v, t) } 15 => { if !vm.wasm.globs[i].set { return vm.terr("Can't set the value of an immutable global."); } let v = vm.arg(a, 2); let t = vm.wasm.globs[i].ty; vm.wasm.globs[i].v = to_slot(vm, &v, t)?; Undef }
            _ => Bool(vm.host.csp.wasm()),
        })
    });
}
