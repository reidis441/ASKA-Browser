//! Перевод шейдеров WebGL (GLSL ES 1.00 и 3.00) в HLSL для Direct3D 11. Один проход: разбор, проверка типов и вывод текста сразу.
//! Матрицы хранятся строками, и строка HLSL — это столбец GLSL, поэтому множители в mul() переставлены.
use std::collections::{BTreeSet, HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Sc { F, I, U, B }
/// Вид текстуры: 0 — 2D, 1 — 3D, 2 — куб, 3 — массив 2D
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Samp { pub dim: u8, pub sc: Sc, pub shadow: bool }
#[derive(PartialEq, Debug)]
pub struct Struct { pub hl: String, pub gl: String, pub f: Vec<(String, Ty)> }
#[derive(Clone, PartialEq, Debug)]
pub enum Ty { Void, V(Sc, u8), /// столбцы, строки
    M(u8, u8), S(Samp), St(Rc<Struct>), A(Rc<Ty>, u32) }
const F1: Ty = Ty::V(Sc::F, 1); const I1: Ty = Ty::V(Sc::I, 1); const B1: Ty = Ty::V(Sc::B, 1);
type Res<T> = Result<T, String>;

impl Ty {
    pub fn hl(&self) -> String {
        let s = |s: Sc| match s { Sc::F => "float", Sc::I => "int", Sc::U => "uint", Sc::B => "bool" };
        match self { Ty::Void => "void".into(), Ty::V(k, 1) => s(*k).into(), Ty::V(k, n) => format!("{}{n}", s(*k)), Ty::M(c, r) => format!("float{c}x{r}"), Ty::St(x) => x.hl.clone(), Ty::A(t, _) => t.hl(),
            Ty::S(x) => format!("{}<{}4>", ["Texture2D", "Texture3D", "TextureCube", "Texture2DArray"][x.dim as usize], s(x.sc)) }
    }
    fn dims(&self) -> String { match self { Ty::A(t, n) => format!("[{n}]{}", t.dims()), _ => String::new() } }
    pub fn decl(&self, name: &str) -> String { format!("{} {name}{}", self.hl(), self.dims()) }
    fn zero(&self) -> String { format!("({}{})0", self.hl(), self.dims()) }
    pub fn sampler(&self) -> Option<Samp> { match self { Ty::S(s) => Some(*s), Ty::A(t, _) => t.sampler(), _ => None } }
    fn has_sampler(&self) -> bool { match self { Ty::S(_) => true, Ty::A(t, _) => t.has_sampler(), Ty::St(s) => s.f.iter().any(|f| f.1.has_sampler()), _ => false } }
    /// Выравнивание и размер по правилам std140
    pub fn std(&self) -> (u32, u32) {
        match self { Ty::V(_, 1) => (4, 4), Ty::V(_, 2) => (8, 8), Ty::V(_, n) => (16, *n as u32 * 4), Ty::M(c, _) => (16, *c as u32 * 16), Ty::A(t, n) => (16, t.stride() * n),
            Ty::St(s) => { let mut o = 0; for (_, t) in &s.f { let (a, z) = t.std(); o = up(o, a) + z; } (16, up(o, 16)) } _ => (4, 0) }
    }
    pub fn stride(&self) -> u32 { up(self.std().1, 16) }
    /// Сколько регистров занимает между шейдерами
    pub fn regs(&self) -> u32 { match self { Ty::M(c, _) => *c as u32, Ty::A(t, n) => t.regs() * n, _ => 1 } }
    fn n(&self) -> u8 { match self { Ty::V(_, n) => *n, Ty::M(c, r) => c * r, _ => 0 } }
    fn flat(&self) -> bool { match self { Ty::V(k, _) => *k != Sc::F, Ty::A(t, _) => t.flat(), _ => false } }
    /// Константа WebGL для типа
    pub fn gl(&self) -> u32 {
        match self { Ty::V(k, n) => { let n = *n as u32; match (k, n) { (Sc::F, 1) => 0x1406, (Sc::F, _) => 0x8B50 + n - 2, (Sc::I, 1) => 0x1404, (Sc::I, _) => 0x8B53 + n - 2, (Sc::U, 1) => 0x1405, (Sc::U, _) => 0x8DC6 + n - 2, (Sc::B, 1) => 0x8B56, _ => 0x8B57 + n - 2 } }
            Ty::M(2, 2) => 0x8B5A, Ty::M(3, 3) => 0x8B5B, Ty::M(4, 4) => 0x8B5C, Ty::M(2, 3) => 0x8B65, Ty::M(2, _) => 0x8B66, Ty::M(3, 2) => 0x8B67, Ty::M(3, _) => 0x8B68, Ty::M(4, 2) => 0x8B69, Ty::M(..) => 0x8B6A,
            Ty::S(s) => match (s.sc, s.dim, s.shadow) { (Sc::F, 0, false) => 0x8B5E, (Sc::F, 1, _) => 0x8B5F, (Sc::F, 2, false) => 0x8B60, (Sc::F, 0, true) => 0x8B62, (Sc::F, 3, false) => 0x8DC1, (Sc::F, 3, true) => 0x8DC4, (Sc::F, _, true) => 0x8DC5, (Sc::I, 0, _) => 0x8DCA, (Sc::I, 1, _) => 0x8DCB, (Sc::I, 2, _) => 0x8DCC, (Sc::I, ..) => 0x8DCF, (_, 0, _) => 0x8DD2, (_, 1, _) => 0x8DD3, (_, 2, _) => 0x8DD4, _ => 0x8DD7 },
            Ty::A(t, _) => t.gl(), _ => 0 }
    }
}
pub fn up(x: u32, a: u32) -> u32 { x.div_ceil(a) * a }

// ---------- Препроцессор ----------
#[derive(Clone, Copy, PartialEq, Debug)]
enum K { Id, Int, Uint, Float, P }
#[derive(Clone, Debug)]
struct Tok { k: K, s: Rc<str>, line: u32 }
fn lex(s: &str, line: u32, out: &mut Vec<Tok>) -> Res<()> {
    let b = s.as_bytes(); let mut i = 0;
    while i < b.len() {
        let c = b[i]; if c.is_ascii_whitespace() { i += 1; continue; } let a = i; let k;
        if c.is_ascii_alphabetic() || c == b'_' { while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') { i += 1; } k = K::Id; }
        else if c.is_ascii_digit() || c == b'.' && b.get(i + 1).is_some_and(|c| c.is_ascii_digit()) {
            let hex = c == b'0' && matches!(b.get(i + 1), Some(b'x' | b'X')); if hex { i += 2; while i < b.len() && b[i].is_ascii_hexdigit() { i += 1; } if matches!(b.get(i), Some(b'u' | b'U')) { i += 1; k = K::Uint; } else { k = K::Int; } }
            else { let mut f = false; while i < b.len() { match b[i] { b'0'..=b'9' => {} b'.' => f = true, b'e' | b'E' => { f = true; if matches!(b.get(i + 1), Some(b'+' | b'-')) { i += 1; } } _ => break } i += 1; }
                let e = i; k = match b.get(i) { Some(b'f' | b'F') => { i += 1; K::Float } Some(b'u' | b'U') => { i += 1; K::Uint } _ if f => K::Float, _ => K::Int }; if k == K::Float { out.push(Tok { k, s: s[a..e].into(), line }); continue; } }
        } else { if c >= 128 { return Err(format!("ERROR: 0:{line}: invalid character")); } let n = if matches!(s.get(i..i + 3), Some("<<=" | ">>=")) { 3 } else if matches!(s.get(i..i + 2), Some("++" | "--" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "==" | "!=" | "<=" | ">=" | "&&" | "||" | "^^" | "<<" | ">>")) { 2 } else { 1 }; i += n; k = K::P; }
        out.push(Tok { k, s: s[a..i].into(), line });
    }
    Ok(())
}
#[derive(Clone)]
struct Mac { args: Option<Vec<Rc<str>>>, body: Vec<Tok> }
struct Pre { m: HashMap<Rc<str>, Mac>, work: usize }
impl Pre {
    fn expand(&mut self, t: &[Tok], hide: &mut Vec<Rc<str>>, out: &mut Vec<Tok>) -> Res<()> {
        let mut i = 0;
        while i < t.len() {
            self.work += 1; if self.work > 4_000_000 { return Err("ERROR: 0:1: macro expansion is too large".into()); } let x = &t[i]; i += 1;
            if x.k == K::Id { if &*x.s == "__LINE__" { out.push(Tok { k: K::Int, s: x.line.to_string().into(), line: x.line }); continue; }
                if let Some(m) = self.m.get(&x.s).filter(|_| !hide.contains(&x.s)).cloned() {
                    let body = if let Some(p) = &m.args {
                        if t.get(i).is_none_or(|t| &*t.s != "(") { out.push(x.clone()); continue; } let mut d = 0; let mut a: Vec<Vec<Tok>> = vec![vec![]]; let mut end = false;
                        while i < t.len() { let y = &t[i]; i += 1; match &*y.s { "(" => { d += 1; if d == 1 { continue; } } ")" => { d -= 1; if d == 0 { end = true; break; } } "," if d == 1 => { a.push(vec![]); continue; } _ => {} } a.last_mut().unwrap().push(y.clone()); }
                        if !end { return Err(format!("ERROR: 0:{}: unterminated macro call '{}'", x.line, x.s)); } if a.len() != p.len() && !(p.is_empty() && a[0].is_empty()) { return Err(format!("ERROR: 0:{}: '{}' : wrong number of macro arguments", x.line, x.s)); }
                        let mut e = vec![]; for v in &a { let mut o = vec![]; self.expand(v, hide, &mut o)?; e.push(o); }
                        let mut b = vec![]; for y in &m.body { match p.iter().position(|q| y.k == K::Id && *q == y.s) { Some(k) => b.extend(e[k].iter().cloned()), None => b.push(y.clone()) } } b
                    } else { m.body.clone() };
                    let mut body = body; for y in &mut body { y.line = x.line; } hide.push(x.s.clone()); if hide.len() > 100 { return Err("ERROR: 0:1: macros nested too deep".into()); }
                    // Имя макроса с параметрами может собраться из результата и того, что стоит дальше
                    let mut o = vec![]; self.expand(&body, hide, &mut o)?; hide.pop();
                    if let (Some(l), true) = (o.last().cloned(), t.get(i).is_some_and(|t| &*t.s == "(")) { if l.k == K::Id && self.m.get(&l.s).is_some_and(|m| m.args.is_some()) && !hide.contains(&l.s) { o.pop(); out.extend(o); let mut r = vec![l]; r.extend_from_slice(&t[i..]); return self.expand(&r, hide, out); } }
                    out.extend(o); continue;
                }
            }
            out.push(x.clone());
        }
        Ok(())
    }
    fn cond(&mut self, s: &str, line: u32) -> Res<bool> {
        let mut t = vec![]; lex(s, line, &mut t)?; let mut u = vec![]; let mut i = 0;
        while i < t.len() { if &*t[i].s == "defined" { let p = t.get(i + 1).is_some_and(|x| &*x.s == "("); let n = t.get(i + 1 + p as usize).map(|x| x.s.clone()).unwrap_or("".into()); u.push(Tok { k: K::Int, s: if self.m.contains_key(&n) { "1" } else { "0" }.into(), line }); i += if p { 4 } else { 2 }; } else { u.push(t[i].clone()); i += 1; } }
        let mut o = vec![]; self.expand(&u, &mut vec![], &mut o)?; let mut p = 0; let v = calc(&o, &mut p, 0).ok_or_else(|| format!("ERROR: 0:{line}: bad expression in #if"))?; Ok(v != 0)
    }
}
fn int(s: &str) -> Option<i64> { let s = s.trim_end_matches(['u', 'U']); if let Some(h) = s.strip_prefix("0x").or(s.strip_prefix("0X")) { i64::from_str_radix(h, 16).ok() } else if s.len() > 1 && s.starts_with('0') { i64::from_str_radix(s, 8).ok() } else { s.parse().ok() } }
fn prec(s: &str) -> u8 { match s { "*" | "/" | "%" => 10, "+" | "-" => 9, "<<" | ">>" => 8, "<" | ">" | "<=" | ">=" => 7, "==" | "!=" => 6, "&" => 5, "^" => 4, "|" => 3, "&&" => 2, "^^" => 1, "||" => 0, _ => 255 } }
fn fold(op: &str, a: f64, b: f64, int: bool) -> Option<f64> {
    let (i, j) = (a as i64, b as i64); let t = |x: bool| x as u8 as f64;
    Some(match op { "*" => a * b, "/" if int => if j == 0 { return None } else { (i / j) as f64 }, "/" => a / b, "%" => if j == 0 { return None } else { (i % j) as f64 }, "+" => a + b, "-" => a - b, "<<" => i.checked_shl(j as u32)? as f64, ">>" => i.checked_shr(j as u32)? as f64, "<" => t(a < b), ">" => t(a > b), "<=" => t(a <= b), ">=" => t(a >= b), "==" => t(a == b), "!=" => t(a != b), "&" => (i & j) as f64, "^" => (i ^ j) as f64, "|" => (i | j) as f64, "&&" => t(a != 0.0 && b != 0.0), "||" => t(a != 0.0 || b != 0.0), "^^" => t((a != 0.0) != (b != 0.0)), _ => return None })
}
fn calc(t: &[Tok], p: &mut usize, min: u8) -> Option<i64> {
    let x = t.get(*p)?.clone(); *p += 1;
    let mut a = match &*x.s { "(" => { let v = calc(t, p, 0)?; if &*t.get(*p)?.s != ")" { return None; } *p += 1; v } "!" => (calc(t, p, 11)? == 0) as i64, "-" => -calc(t, p, 11)?, "+" => calc(t, p, 11)?, "~" => !calc(t, p, 11)?, _ if x.k == K::Id => 0, s => int(s)? };
    while let Some(o) = t.get(*p) { let q = prec(&o.s); if q == 255 || q < min { break; } *p += 1; let b = calc(t, p, q + 1)?; a = fold(&o.s, a as f64, b as f64, true)? as i64; } Some(a)
}
/// Текст → лексемы; второе — версия языка 3.00
fn preprocess(src: &str, vs: bool, two: bool) -> Res<(Vec<Tok>, bool)> {
    // Комментарии: перевод строки внутри них сохраняется
    let mut s = String::with_capacity(src.len()); let b: Vec<char> = src.replace("\r\n", "\n").replace("\\\n", " ").chars().collect(); let mut i = 0;
    while i < b.len() { if b[i] == '/' && b.get(i + 1) == Some(&'/') { while i < b.len() && b[i] != '\n' { i += 1; } } else if b[i] == '/' && b.get(i + 1) == Some(&'*') { i += 2; s.push(' '); while i < b.len() && !(b[i] == '*' && b.get(i + 1) == Some(&'/')) { if b[i] == '\n' { s.push('\n'); } i += 1; } i += 2; } else { s.push(b[i]); i += 1; } }
    let es3 = s.trim_start().strip_prefix("#version").is_some_and(|r| r.trim_start().starts_with("300")); if es3 && !two { return Err("ERROR: 0:1: '300 es' : version is not supported".into()); }
    let mut p = Pre { m: HashMap::new(), work: 0 }; let one = |v: &str| Mac { args: None, body: vec![Tok { k: K::Int, s: v.into(), line: 0 }] };
    for (n, v) in [("GL_ES", "1"), ("__VERSION__", if es3 { "300" } else { "100" }), ("GL_FRAGMENT_PRECISION_HIGH", "1")] { p.m.insert(n.into(), one(v)); }
    if !es3 { for n in ["GL_OES_standard_derivatives", "GL_EXT_frag_depth", "GL_EXT_draw_buffers", "GL_EXT_shader_texture_lod"] { p.m.insert(n.into(), one("1")); } } let _ = vs;
    let mut out: Vec<Tok> = vec![]; let mut hold: Vec<Tok> = vec![]; let mut st: Vec<(bool, bool, bool)> = vec![]; let mut line = 0u32;
    for l in s.split('\n') {
        line += 1; let on = st.iter().all(|s| s.0); let t = l.trim_start();
        let Some(d) = t.strip_prefix('#') else { if on { lex(l, line, &mut hold)?; } continue };
        if on && !hold.is_empty() { p.expand(&std::mem::take(&mut hold), &mut vec![], &mut out)?; }
        let d = d.trim_start(); let w = d.find(|c: char| !c.is_ascii_alphanumeric() && c != '_').unwrap_or(d.len()); let (w, r) = d.split_at(w); let r = r.trim(); let name = |r: &str| -> Rc<str> { r.split(|c: char| !c.is_ascii_alphanumeric() && c != '_').next().unwrap_or("").into() };
        match w {
            "ifdef" => { let c = on && p.m.contains_key(&name(r)); st.push((c, c, on)); } "ifndef" => { let c = on && !p.m.contains_key(&name(r)); st.push((c, c, on)); }
            "if" => { let c = on && p.cond(r, line)?; st.push((c, c, on)); }
            "elif" => { let Some((_, did, up)) = st.pop() else { return Err(format!("ERROR: 0:{line}: unexpected #elif")) }; let c = up && !did && p.cond(r, line)?; st.push((c, did || c, up)); }
            "else" => { let Some((_, did, up)) = st.pop() else { return Err(format!("ERROR: 0:{line}: unexpected #else")) }; st.push((up && !did, true, up)); }
            "endif" => if st.pop().is_none() { return Err(format!("ERROR: 0:{line}: unexpected #endif")); },
            _ if !on => {} "define" => { let n = name(r); let rest = &r[n.len()..]; let (args, body) = if let Some(q) = rest.strip_prefix('(') { let (a, b) = q.split_once(')').ok_or_else(|| format!("ERROR: 0:{line}: bad #define"))?; (Some(a.split(',').map(|x| x.trim().into()).filter(|x: &Rc<str>| !x.is_empty()).collect()), b) } else { (None, rest) }; let mut t = vec![]; lex(body, line, &mut t)?; p.m.insert(n, Mac { args, body: t }); }
            "undef" => { p.m.remove(&name(r)); } "error" => return Err(format!("ERROR: 0:{line}: '#error' : {r}")),
            "extension" => { let n = name(r); let must = r.split(':').nth(1).is_some_and(|x| x.trim() == "require"); const KNOWN: &[&str] = &["GL_OES_standard_derivatives", "GL_EXT_frag_depth", "GL_EXT_draw_buffers", "GL_EXT_shader_texture_lod", "all"]; if must && (es3 || !KNOWN.contains(&&*n)) { return Err(format!("ERROR: 0:{line}: '{n}' : extension is not supported")); } }
            _ => {}
        }
    }
    if !st.is_empty() { return Err(format!("ERROR: 0:{line}: missing #endif")); } p.expand(&hold, &mut vec![], &mut out)?; Ok((out, es3))
}

// ---------- Разбор ----------
#[derive(Clone)]
struct Sym { hl: String, ty: Ty, c: Option<f64>, k: bool, /// можно ли писать
    w: bool, uni: Option<usize>, flat: Option<Rc<HashMap<String, Sym>>>, vary: Option<usize> }
#[derive(Clone)]
struct E { s: String, ty: Ty, c: Option<f64>, k: bool, l: bool, /// имя сэмплера к текстуре
    smp: Option<String>, flat: Option<Rc<HashMap<String, Sym>>>, /// переменная из буфера констант: выход за границу безопасен
    cb: bool, list: bool, /// запись по вычисляемому номеру: вектор или матрица, номер, размер
    dy: Option<Rc<(String, String, u8)>> }
impl E { fn new(s: String, ty: Ty) -> E { E { s, ty, c: None, k: false, l: false, smp: None, flat: None, cb: false, list: false, dy: None } } }
#[derive(Clone)]
struct Fun { hl: String, ret: Ty, p: Vec<(Ty, u8)> }
#[derive(Clone, Debug)]
pub struct Var { pub gl: String, pub hl: String, pub ty: Ty, pub loc: Option<u32>, pub used: bool, pub flat: bool }
#[derive(Clone, Debug)]
pub struct Block { pub gl: String, pub f: Vec<Var>, pub used: bool, pub inst: bool }
/// Переведённый шейдер: части текста и всё, что нужно для сборки программы
#[derive(Default, Clone)]
pub struct Shader { pub vs: bool, pub es3: bool, pub types: String, pub body: String, pub init: String, pub uni: Vec<Var>, pub attr: Vec<Var>, pub vary: Vec<Var>, pub outs: Vec<Var>, pub blocks: Vec<Block>, pub help: BTreeSet<(u8, String)>, pub gl: HashSet<&'static str> }
struct P { t: Vec<Tok>, i: usize, o: Shader, sc: Vec<HashMap<String, Sym>>, st: HashMap<String, Rc<Struct>>, fun: HashMap<String, Vec<Fun>>, n: u32, ret: Ty, depth: u32, looped: u32 }
const QUAL: &[&str] = &["const", "in", "out", "inout", "uniform", "attribute", "varying", "centroid", "flat", "smooth", "invariant", "highp", "mediump", "lowp", "layout"];

/// Встроенные переменные: имя, тип, можно ли писать
fn builtin(n: &str, vs: bool, es3: bool) -> Option<(&'static str, Ty, bool)> {
    let v4 = Ty::V(Sc::F, 4);
    Some(match (n, vs) { ("gl_Position", true) => ("gl_Position", v4, true), ("gl_PointSize", true) => ("gl_PointSize", F1, true), ("gl_VertexID", true) if es3 => ("gl_VertexID", I1, false), ("gl_InstanceID", true) if es3 => ("gl_InstanceID", I1, false),
        ("gl_FragCoord", false) => ("gl_FragCoord", v4, false), ("gl_FrontFacing", false) => ("gl_FrontFacing", B1, false), ("gl_PointCoord", false) => ("gl_PointCoord", Ty::V(Sc::F, 2), false), ("gl_FragColor", false) if !es3 => ("gl_FragColor", v4, true), ("gl_FragData", false) if !es3 => ("gl_FragData", Ty::A(Rc::new(v4), 8), true),
        ("gl_FragDepth", false) if es3 => ("gl_FragDepth", F1, true), ("gl_FragDepthEXT", false) if !es3 => ("gl_FragDepth", F1, true), _ => return None })
}
fn limit(n: &str) -> Option<f64> { Some(match n { "gl_MaxVertexAttribs" | "gl_MaxTextureImageUnits" | "gl_MaxVertexTextureImageUnits" => 16.0, "gl_MaxVertexUniformVectors" | "gl_MaxFragmentUniformVectors" => 1024.0, "gl_MaxVaryingVectors" => 15.0, "gl_MaxCombinedTextureImageUnits" => 32.0, "gl_MaxDrawBuffers" => 8.0, "gl_MaxVertexOutputVectors" => 16.0, "gl_MaxFragmentInputVectors" => 15.0, "gl_MinProgramTexelOffset" => -8.0, "gl_MaxProgramTexelOffset" => 7.0, _ => return None }) }
fn flt(v: f64) -> String { let v = v as f32; let v = if v.is_finite() { v } else { f32::MAX.copysign(v) }; let s = format!("{v:?}"); if v < 0.0 { format!("({s})") } else { s } }
fn wrap(s: &str) -> String { if s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') || s.starts_with('(') && { let mut d = 0; let n = s.len(); s.bytes().enumerate().all(|(i, c)| { if c == b'(' { d += 1; } if c == b')' { d -= 1; } d > 0 || i == n - 1 }) } { s.into() } else { format!("({s})") } }

impl P {
    fn at(&self) -> &str { self.t.get(self.i).map(|t| &*t.s).unwrap_or("") }
    fn at2(&self, k: usize) -> &str { self.t.get(self.i + k).map(|t| &*t.s).unwrap_or("") }
    fn kind(&self) -> Option<K> { self.t.get(self.i).map(|t| t.k) }
    fn bad<T>(&self, m: impl std::fmt::Display) -> Res<T> { let t = self.t.get(self.i.min(self.t.len().saturating_sub(1))); Err(format!("ERROR: 0:{}: '{}' : {m}", t.map(|t| t.line).unwrap_or(1), t.map(|t| &*t.s).unwrap_or(""))) }
    fn eat(&mut self, s: &str) -> bool { if self.at() == s { self.i += 1; true } else { false } }
    fn need(&mut self, s: &str) -> Res<()> { if self.eat(s) { Ok(()) } else { self.bad(format!("syntax error, expected '{s}'")) } }
    fn ident(&mut self) -> Res<String> { if self.kind() != Some(K::Id) { return self.bad("syntax error, expected a name"); } let s = self.at().to_string(); self.i += 1; Ok(s) }
    fn find(&self, n: &str) -> Option<&Sym> { self.sc.iter().rev().find_map(|m| m.get(n)) }
    fn put(&mut self, n: &str, s: Sym) { self.sc.last_mut().unwrap().insert(n.into(), s); }
    fn helper(&mut self, k: u8, s: String) { self.o.help.insert((k, s)); }

    fn base(&self, n: &str) -> Option<Ty> {
        let v = |s: &str, k| s.parse::<u8>().ok().filter(|n| (2..=4).contains(n)).map(|n| Ty::V(k, n));
        match n { "void" => return Some(Ty::Void), "float" => return Some(F1), "int" => return Some(I1), "uint" if self.o.es3 => return Some(Ty::V(Sc::U, 1)), "bool" => return Some(B1), _ => {} }
        if let Some(x) = n.strip_prefix("vec") { return v(x, Sc::F); } if let Some(x) = n.strip_prefix("ivec") { return v(x, Sc::I); } if let Some(x) = n.strip_prefix("bvec") { return v(x, Sc::B); } if let (Some(x), true) = (n.strip_prefix("uvec"), self.o.es3) { return v(x, Sc::U); }
        if let Some(x) = n.strip_prefix("mat") { let (a, b) = x.split_once('x').unwrap_or((x, x)); let f = |s: &str| s.parse::<u8>().ok().filter(|n| (2..=4).contains(n)); return Some(Ty::M(f(a)?, f(b)?)); }
        let (r, sc) = if let Some(r) = n.strip_prefix('i') { (r, Sc::I) } else if let Some(r) = n.strip_prefix('u') { (r, Sc::U) } else { (n, Sc::F) };
        if let Some(r) = r.strip_prefix("sampler") { let (r, shadow) = r.strip_suffix("Shadow").map(|r| (r, true)).unwrap_or((r, false)); return Some(Ty::S(Samp { dim: match r { "2D" => 0, "3D" => 1, "Cube" => 2, "2DArray" => 3, _ => return None }, sc, shadow })); }
        self.st.get(n).map(|s| Ty::St(s.clone()))
    }
    fn is_type(&self) -> bool { let n = self.at(); self.kind() == Some(K::Id) && (n == "struct" || self.base(n).is_some() && self.sc.iter().rev().find_map(|m| m.get(n)).is_none()) }
    fn num(&mut self) -> Res<u32> { let e = self.cond()?; match e.c { Some(v) if v >= 1.0 && v <= 65536.0 => Ok(v as u32), _ => self.bad("array size must be a constant positive integer") } }
    fn arr(&mut self, t: Ty) -> Res<Ty> { let mut d = vec![]; while self.at() == "[" && self.at2(1) != "]" { self.i += 1; d.push(self.num()?); self.need("]")?; } if d.iter().map(|x| *x as u64).product::<u64>() > 65536 { return self.bad("array is too large"); } Ok(d.into_iter().rev().fold(t, |t, n| Ty::A(Rc::new(t), n))) }
    fn ty(&mut self) -> Res<Ty> {
        while matches!(self.at(), "highp" | "mediump" | "lowp") { self.i += 1; }
        if self.at() == "struct" { return self.structure(); } let n = self.at().to_string(); let Some(t) = self.base(&n) else { return self.bad("undeclared type") }; self.i += 1; self.arr(t)
    }
    fn structure(&mut self) -> Res<Ty> {
        self.need("struct")?; self.n += 1; let gl = if self.at() != "{" { self.ident()? } else { String::new() }; let hl = format!("S{}_{gl}", self.n); self.need("{")?; let mut f = vec![];
        while !self.eat("}") { let t = self.ty()?; loop { let n = self.ident()?; let t = self.arr(t.clone())?; f.push((n, t)); if !self.eat(",") { break; } } self.need(";")?; }
        let s = Rc::new(Struct { hl: hl.clone(), gl: gl.clone(), f }); let t = Ty::St(s.clone());
        if !t.has_sampler() { // Поля добиваются до std140: одна раскладка и для обычных переменных, и для блоков
            let (mut at, mut o, mut pads) = (0u32, String::new(), 0); for (n, t) in &s.f { let (a, z) = t.std(); let to = up(at, a); while at < to { o += &format!("float pad{pads};"); pads += 1; at += 4; } o += &format!("{};", t.decl(&format!("_{n}"))); at = to + tail(t, z); } while !at.is_multiple_of(16) { o += &format!("float pad{pads};"); pads += 1; at += 4; }
            let a: Vec<String> = s.f.iter().enumerate().map(|(i, (_, t))| t.decl(&format!("a{i}"))).collect(); let b: String = s.f.iter().enumerate().map(|(i, (n, _))| format!("s._{n}=a{i};")).collect();
            self.o.types += &format!("struct {hl}{{{o}}};\n{hl} mk_{hl}({}){{{hl} s=({hl})0;{b}return s;}}\n", a.join(","));
        }
        if !gl.is_empty() { self.st.insert(gl, s); } Ok(t)
    }

    // ---------- Выражения ----------
    fn expr(&mut self) -> Res<E> { let mut a = self.assign()?; while self.eat(",") { let b = self.assign()?; a = E::new(format!("({},{})", a.s, b.s), b.ty); } Ok(a) }
    fn assign(&mut self) -> Res<E> {
        self.depth += 1; if self.depth > 200 { return self.bad("expression is too deep"); } let r = self.assign1(); self.depth -= 1; r
    }
    fn assign1(&mut self) -> Res<E> {
        let a = self.cond()?; let op = self.at().to_string(); if !matches!(&*op, "=" | "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=") { return Ok(a); } if !a.l { return self.bad("l-value required (can't modify)"); } self.i += 1; let b = self.assign()?;
        if let Some(d) = a.dy.clone() { let v = if op == "=" { b } else { self.bin(&op[..op.len() - 1], a.clone(), b)? }; if v.ty != a.ty { return self.bad("cannot convert types in assignment"); } let (h, n) = (a.ty.hl(), d.2); let k = a.ty.n(); if k == 1 { let t = Ty::V(if let Ty::V(k, _) = a.ty { k } else { Sc::F }, n).hl(); let l = &"0,1,2,3"[..n as usize * 2 - 1]; self.helper(1, format!("{h} vset(inout {t} v,int i,{h} x){{v=(int{n}({l})==i)?({t})x:v;return x;}}")); } else { let b: String = (0..n).map(|j| format!("if(i=={j})m[{j}]=x;")).collect(); self.helper(1, format!("{h} mset(inout float{n}x{k} m,int i,{h} x){{{b}return x;}}")); }
            return Ok(E::new(format!("{}({},{},{})", if k == 1 { "vset" } else { "mset" }, d.0, d.1, v.s), a.ty)); }
        if op == "=" { if a.ty != b.ty { return self.bad(format!("cannot convert from '{}' to '{}'", b.ty.hl(), a.ty.hl())); } if b.list { return self.bad("array constructor is not supported here"); } return Ok(E::new(format!("({}={})", a.s, b.s), a.ty)); }
        let o = &op[..op.len() - 1]; if o == "*" && (matches!(a.ty, Ty::M(..)) && matches!(b.ty, Ty::M(..)) || matches!(b.ty, Ty::M(..))) { let r = self.bin("*", a.clone(), b)?; return Ok(E::new(format!("({}={})", a.s, r.s), a.ty)); }
        let r = self.bin(o, a.clone(), b.clone())?; if r.ty != a.ty { return self.bad("operand types do not match"); } Ok(E::new(format!("({}{op}{})", a.s, b.s), a.ty))
    }
    fn cond(&mut self) -> Res<E> {
        let a = self.binary(0)?; if !self.eat("?") { return Ok(a); } if a.ty != B1 { return self.bad("boolean expression expected"); } let b = self.assign()?; self.need(":")?; let c = self.assign()?; if b.ty != c.ty { return self.bad("mismatching ternary operand types"); }
        if matches!(b.ty, Ty::A(..) | Ty::S(_)) { return self.bad("ternary operator is not supported for this type"); }
        let mut e = if matches!(b.ty, Ty::St(_)) { let h = b.ty.hl(); self.helper(1, format!("{h} pick(bool c,{h} a,{h} b){{if(c)return a;return b;}}")); E::new(format!("pick({},{},{})", a.s, b.s, c.s), b.ty.clone()) } else { E::new(format!("({}?{}:{})", a.s, b.s, c.s), b.ty.clone()) }; e.k = a.k && b.k && c.k; if let (Some(x), Some(y), Some(z)) = (a.c, b.c, c.c) { e.c = Some(if x != 0.0 { y } else { z }); } Ok(e)
    }
    fn binary(&mut self, min: u8) -> Res<E> { let mut a = self.unary()?; loop { let o = self.at().to_string(); if self.kind() != Some(K::P) { return Ok(a); } let q = prec(&o); if q == 255 || q < min { return Ok(a); } self.i += 1; let b = self.binary(q + 1)?; a = self.bin(&o, a, b)?; } }
    fn bin(&mut self, o: &str, a: E, b: E) -> Res<E> {
        let (s, ty) = match (o, &a.ty, &b.ty) {
            ("*", Ty::M(c, r), Ty::V(Sc::F, n)) if *n > 1 => { if n != c { return self.bad("wrong operand types for '*'"); } (format!("mul({},{})", b.s, a.s), Ty::V(Sc::F, *r)) }
            ("*", Ty::V(Sc::F, n), Ty::M(c, r)) if *n > 1 => { if n != r { return self.bad("wrong operand types for '*'"); } (format!("mul({},{})", b.s, a.s), Ty::V(Sc::F, *c)) }
            ("*", Ty::M(c, r), Ty::M(c2, r2)) => { if c != r2 { return self.bad("wrong operand types for '*'"); } (format!("mul({},{})", b.s, a.s), Ty::M(*c2, *r)) }
            ("&&" | "||" | "^^", x, y) => { if *x != B1 || *y != B1 { return self.bad("boolean expression expected"); } (format!("({}{}{})", a.s, if o == "^^" { "!=" } else { o }, b.s), B1) }
            ("==" | "!=", x, y) => { if x != y { return self.bad(format!("wrong operand types: '{}' and '{}'", x.hl(), y.hl())); } let q = self.equal(&a.s, &b.s, x)?; (if o == "==" { q } else { format!("(!{q})") }, B1) }
            ("<" | ">" | "<=" | ">=", x, y) => { if x != y || !matches!(x, Ty::V(k, 1) if *k != Sc::B) { return self.bad("wrong operand types"); } (format!("({}{o}{})", a.s, b.s), B1) }
            ("+" | "-" | "*" | "/" | "%" | "&" | "|" | "^" | "<<" | ">>", x, y) => {
                let ok = match (x, y) { (Ty::V(p, n), Ty::V(q, m)) => (p == q || matches!(o, "<<" | ">>") && *p != Sc::F && *q != Sc::F) && *p != Sc::B && (n == m || *n == 1 || *m == 1) && (*p != Sc::F || matches!(o, "+" | "-" | "*" | "/")), (Ty::M(..), Ty::M(..)) => x == y, (Ty::M(..), Ty::V(Sc::F, 1)) | (Ty::V(Sc::F, 1), Ty::M(..)) => true, _ => false }; if !ok || matches!(x, Ty::M(..)) && !matches!(o, "+" | "-" | "*" | "/") { return self.bad(format!("no operation '{o}' for '{}' and '{}'", x.hl(), y.hl())); }
                if matches!(o, "/" | "%") && b.c == Some(0.0) && matches!(y, Ty::V(Sc::I | Sc::U, _)) { return self.bad("divide by zero"); }
                (format!("({}{o}{})", a.s, b.s), if x.n() >= y.n() { x.clone() } else { y.clone() }) }
            _ => return self.bad("wrong operand types"),
        };
        let mut e = E::new(s, ty); e.k = a.k && b.k; if let (Some(x), Some(y)) = (a.c, b.c) { if e.ty.n() == 1 { e.c = fold(o, x, y, matches!(a.ty, Ty::V(Sc::I | Sc::U, _))); } } Ok(e)
    }
    fn equal(&self, a: &str, b: &str, t: &Ty) -> Res<String> { Ok(match t { Ty::V(_, 1) => format!("({a}=={b})"), Ty::V(..) | Ty::M(..) => format!("all({a}=={b})"), Ty::St(s) => { let l: Res<Vec<String>> = s.f.iter().map(|(n, t)| self.equal(&format!("{}._{n}", wrap(a)), &format!("{}._{n}", wrap(b)), t)).collect(); format!("({})", l?.join("&&")) } Ty::A(t, n) if *n <= 64 => { let l: Res<Vec<String>> = (0..*n).map(|i| self.equal(&format!("{a}[{i}]"), &format!("{b}[{i}]"), t)).collect(); format!("({})", l?.join("&&")) } _ => return self.bad("cannot compare this type") }) }
    fn unary(&mut self) -> Res<E> {
        let o = self.at().to_string(); if self.kind() == Some(K::P) && matches!(&*o, "-" | "+" | "!" | "~" | "++" | "--") {
            self.i += 1; self.depth += 1; if self.depth > 200 { return self.bad("expression is too deep"); } let a = self.unary()?; self.depth -= 1;
            let ok = match &*o { "!" => a.ty == B1, "~" => matches!(a.ty, Ty::V(Sc::I | Sc::U, _)), "++" | "--" => a.l && !matches!(a.ty, Ty::V(Sc::B, _)), _ => matches!(a.ty, Ty::V(k, _) if k != Sc::B) || matches!(a.ty, Ty::M(..)) }; if !ok { return self.bad(format!("wrong operand type for '{o}'")); } if o == "+" { return Ok(a); }
            let mut e = E::new(format!("({o}{})", a.s), a.ty.clone()); if o.len() == 1 { e.k = a.k; e.c = a.c.map(|v| match &*o { "-" => -v, "!" => (v == 0.0) as u8 as f64, _ => !(v as i64) as f64 }); } return Ok(e);
        }
        self.postfix()
    }
    fn postfix(&mut self) -> Res<E> {
        let mut e = self.primary()?;
        loop {
            if self.eat("[") {
                let i = self.expr()?; self.need("]")?; if !matches!(i.ty, Ty::V(Sc::I | Sc::U, 1)) { return self.bad("integer expression required"); }
                let (t, n) = match &e.ty { Ty::A(t, n) => ((**t).clone(), *n), Ty::V(k, n) if *n > 1 => (Ty::V(*k, 1), *n as u32), Ty::M(c, r) => (Ty::V(Sc::F, *r), *c as u32), _ => return self.bad("left of '[' is not an array, vector or matrix") };
                if i.c.is_some_and(|v| v < 0.0 || v >= n as f64) { return self.bad("index is out of range"); }
                let x = if i.c.is_some() || e.ty.has_sampler() || e.cb && matches!(e.ty, Ty::A(..)) { i.s.clone() } else { format!("clamp({},0,{})", if i.ty == I1 { i.s.clone() } else { format!("(int){}", wrap(&i.s)) }, n - 1) };
                let smp = e.smp.as_ref().map(|s| format!("{s}[{x}]")); let dy = (e.l && i.c.is_none() && !matches!(e.ty, Ty::A(..))).then(|| Rc::new((e.s.clone(), x.clone(), n as u8))); e = E { s: format!("{}[{x}]", if e.l || e.cb { e.s } else { wrap(&e.s) }), ty: t, c: None, k: e.k && i.k, l: e.l, smp, flat: None, cb: e.cb, list: false, dy };
            } else if self.eat(".") {
                let n = self.ident()?;
                if let Some(f) = &e.flat { let Some(s) = f.get(&n).cloned() else { return self.bad("no such field") }; e = self.sym(&s); continue; }
                match &e.ty {
                    Ty::St(s) => { let Some(t) = s.f.iter().find(|f| f.0 == n).map(|f| f.1.clone()) else { return self.bad(format!("no such field '{n}' in structure")) }; e = E { s: format!("{}._{n}", wrap(&e.s)), ty: t, c: None, k: e.k, l: e.l, smp: None, flat: None, cb: e.cb, list: false, dy: None }; }
                    Ty::V(k, m) if *m > 1 => { let mut o = String::new(); for c in n.chars() { let Some(p) = ["xyzw", "rgba", "stpq"].iter().find_map(|s| s.find(c)).filter(|p| *p < *m as usize) else { return self.bad("illegal vector field selection") }; o.push(b"xyzw"[p] as char); } if o.is_empty() || o.len() > 4 { return self.bad("illegal vector field selection"); } let l = e.l && (0..o.len()).all(|i| !o[i + 1..].contains(&o[i..i + 1])); e = E { s: format!("{}.{o}", wrap(&e.s)), ty: Ty::V(*k, o.len() as u8), c: None, k: e.k, l, smp: None, flat: None, cb: e.cb, list: false, dy: None }; }
                    Ty::A(_, m) if n == "length" => { let m = *m; self.need("(")?; self.need(")")?; e = E::new(m.to_string(), I1); e.c = Some(m as f64); e.k = true; }
                    _ => return self.bad("field selection requires a structure or vector"),
                }
            } else if matches!(self.at(), "++" | "--") { if !e.l { return self.bad("l-value required"); } let o = self.at().to_string(); self.i += 1; e = E::new(format!("({}{o})", e.s), e.ty); } else { return Ok(e); }
        }
    }
    fn sym(&mut self, s: &Sym) -> E { if let Some(i) = s.uni { if i >= 1 << 16 { self.o.blocks[(i >> 16) - 1].used = true; } else { self.o.uni[i].used = true; } } if let Some(i) = s.vary { if self.o.vs { self.o.attr[i].used = true; } else { self.o.vary[i].used = true; } } E { s: s.hl.clone(), ty: s.ty.clone(), c: s.c, k: s.k, l: s.w, smp: s.ty.has_sampler().then(|| format!("{}_s", s.hl)), flat: s.flat.clone(), cb: s.uni.is_some(), list: false, dy: None } }
    fn primary(&mut self) -> Res<E> {
        let Some(t) = self.t.get(self.i).cloned() else { return self.bad("syntax error, unexpected end") };
        let lit = |s: String, ty: Ty, c: f64| { let mut e = E::new(s, ty); e.c = Some(c); e.k = true; e };
        match t.k {
            K::Int => { self.i += 1; let Some(v) = int(&t.s) else { return self.bad("bad integer") }; let v = v as u32 as i32; return Ok(lit(if v == i32::MIN { "((int)0x80000000)".into() } else if v < 0 { format!("({v})") } else { v.to_string() }, I1, v as f64)); }
            K::Uint => { self.i += 1; let Some(v) = int(&t.s) else { return self.bad("bad integer") }; let v = v as u32; return Ok(lit(format!("{v}u"), Ty::V(Sc::U, 1), v as f64)); }
            K::Float => { self.i += 1; let v: f64 = t.s.parse().unwrap_or(0.0); return Ok(lit(flt(v), F1, v)); }
            K::P => { if self.eat("(") { let e = self.expr()?; self.need(")")?; return Ok(e); } return self.bad("syntax error"); } K::Id => {}
        }
        if &*t.s == "true" || &*t.s == "false" { self.i += 1; return Ok(lit(t.s.to_string(), B1, (&*t.s == "true") as u8 as f64)); }
        if self.is_type() { let mut ty = self.ty()?; if self.at() == "[" && self.at2(1) == "]" { self.i += 2; self.need("(")?; let a = self.args()?; ty = Ty::A(Rc::new(ty), a.len() as u32); return self.make(ty, a); } self.need("(")?; let a = self.args()?; return self.make(ty, a); }
        self.i += 1; if self.at() == "(" { self.i += 1; let a = self.args()?; return self.call(&t.s, a); }
        if let Some(s) = self.find(&t.s).cloned() { return Ok(self.sym(&s)); }
        if let Some((n, ty, w)) = builtin(&t.s, self.o.vs, self.o.es3) { self.o.gl.insert(n); let mut e = E::new(n.into(), ty); e.l = w; return Ok(e); } if let Some(v) = limit(&t.s) { return Ok(lit(format!("({v})"), I1, v)); }
        if &*t.s == "gl_DepthRange" && self.eat(".") { let f = self.ident()?; let v = if f == "near" { 0.0 } else { 1.0 }; return Ok(lit(flt(v), F1, v)); }
        self.i -= 1; self.bad("undeclared identifier")
    }
    fn args(&mut self) -> Res<Vec<E>> { let mut v = vec![]; if self.eat(")") { return Ok(v); } if self.at() == "void" && self.at2(1) == ")" { self.i += 2; return Ok(v); } loop { v.push(self.assign()?); if v.len() > 4096 { return self.bad("too many arguments"); } if self.eat(")") { return Ok(v); } self.need(",")?; } }
    fn make(&mut self, ty: Ty, a: Vec<E>) -> Res<E> {
        let k = a.iter().all(|x| x.k); let j = |a: &[E]| a.iter().map(|x| x.s.as_str()).collect::<Vec<_>>().join(",");
        let mut e = match &ty {
            Ty::V(sc, n) => {
                let Some(f) = a.first() else { return self.bad("constructor does not have any arguments") }; if a.iter().any(|x| x.ty.n() == 0) { return self.bad("cannot convert the constructor argument"); } let h = ty.hl();
                let c = a[0].c.map(|c| match sc { Sc::I => c.trunc() as i64 as i32 as f64, Sc::U => c.trunc() as i64 as u32 as f64, Sc::B => (c != 0.0) as u8 as f64, Sc::F => c });
                if a.len() == 1 && f.ty.n() == 1 { let mut e = E::new(match (c, *n) { (Some(c), 1) if *sc == Sc::F => flt(c), (Some(c), 1) if *sc == Sc::I => if c < 0.0 { format!("({c})") } else { c.to_string() }, _ => format!("(({h}){})", wrap(&f.s)) }, ty.clone()); if *n == 1 { e.c = c; } e }
                else if a.len() == 1 && matches!(f.ty, Ty::V(..)) { let m = f.ty.n(); if m < *n { return self.bad("not enough data provided for construction"); } if m == *n && f.ty == ty { f.clone() } else { E::new(format!("(({h}){}.{})", wrap(&f.s), &"xyzw"[..*n as usize]), ty.clone()) } }
                else { let mut l = vec![]; let mut at = 0; for x in &a { if at >= *n { return self.bad("too many arguments"); } let m = x.ty.n(); match x.ty { Ty::M(c, r) => for i in 0..c { for q in 0..r { if at < *n { l.push(format!("{}[{i}][{q}]", wrap(&x.s))); at += 1; } } }, _ if at + m > *n => { l.push(format!("{}.{}", wrap(&x.s), &"xyzw"[..(*n - at) as usize])); at = *n; } _ => { l.push(x.s.clone()); at += m; } } } if at < *n { return self.bad("not enough data provided for construction"); } if *n == 1 { E::new(format!("(({h}){})", l[0]), ty.clone()) } else { E::new(format!("{h}({})", l.join(",")), ty.clone()) } }
            }
            Ty::M(c, r) => {
                if a.is_empty() || a.iter().any(|x| x.ty.n() == 0) { return self.bad("cannot construct a matrix from these arguments"); } let h = ty.hl();
                if a.len() == 1 && a[0].ty.n() == 1 { let l: Vec<String> = (0..*c).flat_map(|i| (0..*r).map(move |j| if i == j { "x" } else { "0" }.to_string())).collect(); self.helper(0, format!("{h} md{c}{r}(float x){{return {h}({});}}", l.join(","))); E::new(format!("md{c}{r}({})", a[0].s), ty.clone()) }
                else if let (1, Ty::M(c2, r2)) = (a.len(), &a[0].ty) { let l: Vec<String> = (0..*c).flat_map(|i| (0..*r).map(move |j| if i < *c2 && j < *r2 { format!("m[{i}][{j}]") } else if i == j { "1".into() } else { "0".into() })).collect(); self.helper(0, format!("{h} mm{c}{r}({} m){{return {h}({});}}", a[0].ty.hl(), l.join(","))); E::new(format!("mm{c}{r}({})", a[0].s), ty.clone()) }
                else { let s: u32 = a.iter().map(|x| x.ty.n() as u32).sum(); if s < (*c * *r) as u32 { return self.bad("not enough data provided for construction"); } if s > (*c * *r) as u32 { return self.bad("too many arguments"); } E::new(format!("{h}({})", j(&a)), ty.clone()) }
            }
            Ty::St(s) => { if a.len() != s.f.len() || a.iter().zip(&s.f).any(|(a, f)| a.ty != f.1) { return self.bad("structure constructor arguments do not match structure fields"); } if ty.has_sampler() { return self.bad("structure with samplers cannot be constructed"); } E::new(format!("mk_{}({})", s.hl, j(&a)), ty.clone()) }
            Ty::A(t, n) => { if a.len() as u32 != *n || a.iter().any(|x| x.ty != **t) { return self.bad("array constructor arguments do not match"); } let mut e = E::new(format!("{{{}}}", j(&a)), ty.clone()); e.list = true; e }
            _ => return self.bad("cannot construct this type"),
        };
        e.k = k; e.l = false; e.cb = false; Ok(e)
    }
    fn call(&mut self, name: &str, a: Vec<E>) -> Res<E> {
        if let Some(l) = self.fun.get(name) {
            if let Some(f) = l.iter().find(|f| f.p.len() == a.len() && f.p.iter().zip(&a).all(|(p, a)| p.0 == a.ty)).cloned() {
                let mut s = vec![]; for (x, p) in a.iter().zip(&f.p) { if p.1 > 0 && !x.l { return self.bad(format!("'{name}' : argument for an 'out' parameter must be an l-value")); } if x.list { return self.bad("array constructor is not supported here"); } s.push(x.s.clone()); if let Some(m) = &x.smp { s.push(m.clone()); } }
                return Ok(E::new(format!("{}({})", f.hl, s.join(",")), f.ret));
            }
        }
        if let Some(e) = self.texture(name, &a)? { return Ok(e); }
        let wide = a.iter().map(|x| &x.ty).max_by_key(|t| t.n()).cloned().unwrap_or(Ty::Void); let x = |i: usize| a.get(i).map(|e| e.s.as_str()).unwrap_or("0"); let n0 = a.first().map(|e| e.ty.n()).unwrap_or(0); let float = matches!(wide, Ty::V(Sc::F, _)); let h = wide.hl(); let (es3, na) = (self.o.es3, a.len());
        let same = |k: usize| na == k && float && a.iter().all(|e| matches!(e.ty, Ty::V(Sc::F, n) if n == wide.n() || n == 1)); let bools = |n: u8| Ty::V(Sc::B, n);
        let r: Option<(String, Ty)> = match name {
            "radians" | "degrees" | "sin" | "cos" | "tan" | "asin" | "acos" | "exp" | "log" | "exp2" | "log2" | "sqrt" | "floor" | "ceil" if same(1) => Some((format!("{name}({})", x(0)), wide)), "sinh" | "cosh" | "tanh" | "trunc" | "round" if es3 && same(1) => Some((format!("{name}({})", x(0)), wide)), "roundEven" if es3 && same(1) => Some((format!("round({})", x(0)), wide)),
            "atan" if same(1) => Some((format!("atan({})", x(0)), wide)), "atan" if same(2) => { self.helper(1, format!("{h} atan_{n0}({h} y,{h} x){{{h} z=({h})(x==0&&y==0);return atan2(y,x+z);}}")); Some((format!("atan_{n0}({},{})", x(0), x(1)), wide)) }
            "asinh" if es3 && same(1) => { self.helper(1, format!("{h} asinh_({h} x){{return sign(x)*log(abs(x)+sqrt(x*x+1));}}")); Some((format!("asinh_({})", x(0)), wide)) } "acosh" if es3 && same(1) => { self.helper(1, format!("{h} acosh_({h} x){{return log(x+sqrt(x*x-1));}}")); Some((format!("acosh_({})", x(0)), wide)) } "atanh" if es3 && same(1) => { self.helper(1, format!("{h} atanh_({h} x){{return .5*log((1+x)/(1-x));}}")); Some((format!("atanh_({})", x(0)), wide)) }
            "pow" | "step" if same(2) => Some((format!("{name}({},{})", x(0), x(1)), wide)), "inversesqrt" if same(1) => Some((format!("rsqrt({})", x(0)), wide)), "fract" if same(1) => Some((format!("frac({})", x(0)), wide)),
            "abs" if na == 1 && (float || es3 && matches!(wide, Ty::V(Sc::I, _))) => Some((format!("abs({})", x(0)), wide)), "sign" if na == 1 && (float || es3 && matches!(wide, Ty::V(Sc::I, _))) => Some((format!("(({h})sign({}))", x(0)), wide)),
            "min" | "max" if na == 2 && (same(2) || es3 && matches!((&a[0].ty, &a[1].ty), (Ty::V(p, _), Ty::V(q, m)) if p == q && *p != Sc::B && (*m == 1 || a[0].ty == a[1].ty))) => Some((format!("{name}({},{})", x(0), x(1)), wide)), "clamp" if na == 3 && (same(3) || es3 && matches!((&a[0].ty, &a[1].ty, &a[2].ty), (Ty::V(p, _), Ty::V(q, _), Ty::V(r, _)) if p == q && q == r && *p != Sc::B)) => Some((format!("clamp({},{},{})", x(0), x(1), x(2)), wide)),
            "mod" if same(2) => { self.helper(1, format!("{h} mod_{}({h} x,{h} y){{return x-y*floor(x/y);}}", wide.n())); Some((format!("mod_{}({},{})", wide.n(), x(0), x(1)), wide)) }
            "mix" if same(3) => Some((format!("lerp({},{},{})", x(0), x(1), x(2)), wide)), "mix" if es3 && na == 3 && a[0].ty == a[1].ty && a[2].ty == bools(n0) => Some((format!("({}?{}:{})", x(2), x(1), x(0)), a[0].ty.clone())),
            "smoothstep" if same(3) => Some((format!("smoothstep({},{},{})", x(0), x(1), x(2)), wide)),
            "length" if same(1) => Some((if n0 == 1 { format!("abs({})", x(0)) } else { format!("length({})", x(0)) }, F1)), "distance" if same(2) => Some((if n0 == 1 { format!("abs({}-{})", x(0), x(1)) } else { format!("distance({},{})", x(0), x(1)) }, F1)), "dot" if same(2) => Some((if n0 == 1 { format!("({}*{})", x(0), x(1)) } else { format!("dot({},{})", x(0), x(1)) }, F1)), "normalize" if same(1) => Some((if n0 == 1 { format!("((float)sign({}))", x(0)) } else { format!("normalize({})", x(0)) }, wide)),
            "cross" if same(2) && n0 == 3 => Some((format!("cross({},{})", x(0), x(1)), wide)), "faceforward" if same(3) && n0 > 1 => Some((format!("faceforward({},{},{})", x(0), x(1), x(2)), wide)), "reflect" if same(2) => Some((format!("reflect({},{})", x(0), x(1)), wide)), "refract" if same(3) => Some((format!("refract({},{},{})", x(0), x(1), x(2)), wide)),
            "matrixCompMult" if na == 2 && a[0].ty == a[1].ty => Some((format!("({}*{})", x(0), x(1)), a[0].ty.clone())),
            "transpose" if es3 => match &wide { Ty::M(c, r) => Some((format!("transpose({})", x(0)), Ty::M(*r, *c))), _ => None }, "determinant" if es3 && matches!(wide, Ty::M(..)) => Some((format!("determinant({})", x(0)), F1)),
            "outerProduct" if es3 && na == 2 => match (&a[0].ty, &a[1].ty) { (Ty::V(Sc::F, r), Ty::V(Sc::F, c)) => { let (r, c) = (*r, *c); let l: Vec<String> = (0..c).map(|i| format!("a*b[{i}]")).collect(); self.helper(0, format!("float{c}x{r} outer_(float{r} a,float{c} b){{return float{c}x{r}({});}}", l.join(","))); Some((format!("outer_({},{})", x(0), x(1)), Ty::M(c, r))) } _ => None },
            "inverse" if es3 => match &wide { Ty::M(n, m) if n == m => { self.helper(0, inverse(*n)); Some((format!("inverse_({})", x(0)), wide)) } _ => None },
            "lessThan" | "lessThanEqual" | "greaterThan" | "greaterThanEqual" | "equal" | "notEqual" if na == 2 && a[0].ty == a[1].ty && n0 > 1 => { let o = match name { "lessThan" => "<", "lessThanEqual" => "<=", "greaterThan" => ">", "greaterThanEqual" => ">=", "equal" => "==", _ => "!=" }; Some((format!("({}{o}{})", x(0), x(1)), bools(n0))) }
            "any" | "all" if na == 1 && matches!(wide, Ty::V(Sc::B, _)) => Some((format!("{name}({})", x(0)), B1)), "not" if na == 1 && matches!(wide, Ty::V(Sc::B, _)) => Some((format!("(!{})", x(0)), wide)),
            "isnan" | "isinf" if es3 && same(1) => Some((format!("{name}({})", x(0)), bools(n0))), "dFdx" | "dFdy" | "fwidth" if same(1) && !self.o.vs => Some((format!("{}({})", match name { "dFdx" => "ddx", "dFdy" => "ddy", _ => "fwidth" }, x(0)), wide)),
            "floatBitsToInt" if es3 && same(1) => Some((format!("asint({})", x(0)), Ty::V(Sc::I, n0))), "floatBitsToUint" if es3 && same(1) => Some((format!("asuint({})", x(0)), Ty::V(Sc::U, n0))), "intBitsToFloat" | "uintBitsToFloat" if es3 && na == 1 => Some((format!("asfloat({})", x(0)), Ty::V(Sc::F, n0))),
            "modf" if es3 && na == 2 && a[1].l => Some((format!("modf({},{})", x(0), x(1)), wide)),
            "packHalf2x16" if es3 && na == 1 => { self.helper(0, "uint packHalf_(float2 v){return f32tof16(v.x)|f32tof16(v.y)<<16;}".into()); Some((format!("packHalf_({})", x(0)), Ty::V(Sc::U, 1))) } "unpackHalf2x16" if es3 && na == 1 => { self.helper(0, "float2 unpackHalf_(uint v){return float2(f16tof32(v&0xffff),f16tof32(v>>16));}".into()); Some((format!("unpackHalf_({})", x(0)), Ty::V(Sc::F, 2))) }
            "packUnorm2x16" if es3 && na == 1 => { self.helper(0, "uint packUn_(float2 v){uint2 u=(uint2)round(saturate(v)*65535.0);return u.x|u.y<<16;}".into()); Some((format!("packUn_({})", x(0)), Ty::V(Sc::U, 1))) } "unpackUnorm2x16" if es3 && na == 1 => { self.helper(0, "float2 unpackUn_(uint v){return float2(v&0xffff,v>>16)/65535.0;}".into()); Some((format!("unpackUn_({})", x(0)), Ty::V(Sc::F, 2))) }
            "packSnorm2x16" if es3 && na == 1 => { self.helper(0, "uint packSn_(float2 v){int2 u=(int2)round(clamp(v,-1.0,1.0)*32767.0);return (uint)(u.x&0xffff)|(uint)u.y<<16;}".into()); Some((format!("packSn_({})", x(0)), Ty::V(Sc::U, 1))) } "unpackSnorm2x16" if es3 && na == 1 => { self.helper(0, "float2 unpackSn_(uint v){int2 s=int2((int)(v<<16)>>16,(int)v>>16);return clamp(s/32767.0,-1.0,1.0);}".into()); Some((format!("unpackSn_({})", x(0)), Ty::V(Sc::F, 2))) }
            _ => None,
        };
        let Some((s, ty)) = r else { let l: Vec<String> = a.iter().map(|a| a.ty.hl()).collect(); return self.bad(format!("'{name}({})' : no matching overloaded function found", l.join(", "))) }; let mut e = E::new(s, ty); e.k = a.iter().all(|x| x.k); Ok(e)
    }
    fn texture(&mut self, name: &str, a: &[E]) -> Res<Option<E>> {
        let Some(Ty::S(k)) = a.first().map(|a| &a.ty) else { return Ok(None) }; let k = *k; let t = a[0].s.clone(); let s = a[0].smp.clone().unwrap_or_default(); let vs = self.o.vs;
        let n = name.strip_suffix("EXT").unwrap_or(name); let base = ["texture2D", "textureCube", "texture3D", "texture"].iter().find_map(|b| n.strip_prefix(b)); let nc = if k.dim == 0 { 2 } else { 3 }; let vec = Ty::V(k.sc, 4); let x = |i: usize| a.get(i).map(|e| e.s.clone()).unwrap_or("0".into()); let c = |i: usize| a.get(i).map(|e| e.ty.n()).unwrap_or(0);
        if n == "textureSize" { let (d, o) = match k.dim { 0 | 2 => ("w,h", "int2"), _ => ("w,h,d", "int3") }; self.helper(1, format!("{o} tsize({} t,int l){{uint {d},n;t.GetDimensions(l,{d},n);return {o}({d});}}", a[0].ty.hl())); return Ok(Some(E::new(format!("tsize({t},{})", x(1)), Ty::V(Sc::I, if o == "int2" { 2 } else { 3 })))); }
        if let Some(r) = n.strip_prefix("texelFetch") { let p = if r == "Offset" { format!("({}+{})", x(1), x(3)) } else { x(1) }; if a.len() < 3 { return self.bad("no matching overloaded function found"); } return Ok(Some(E::new(format!("{t}.Load(int{}({p},{}))", nc + 1, x(2)), vec))); }
        let Some(r) = base else { return Ok(None) }; let (proj, r) = r.strip_prefix("Proj").map(|r| (true, r)).unwrap_or((false, r)); let (lod, r) = r.strip_prefix("Lod").map(|r| (1, r)).or(r.strip_prefix("Grad").map(|r| (2, r))).unwrap_or((0, r)); let off = r == "Offset"; if !r.is_empty() && !off { return Ok(None); }
        if a.len() < 2 || c(1) < if k.dim == 0 { 2 } else { 3 } { return self.bad("no matching overloaded function found"); }
        let p = wrap(&x(1)); let xy = &"xyzw"[..nc]; let full = c(1); let crd = if proj { format!("{p}.{xy}/{p}.{}", if full == 4 { "w" } else { "z" }) } else if full as usize > nc { format!("{p}.{xy}") } else { x(1) }; let mut i = 2; let mut ex = String::new();
        if k.shadow { let z = if proj { format!("{p}.z/{p}.w") } else { format!("{p}.{}", if nc == 2 { "z" } else { "w" }) }; return Ok(Some(E::new(format!("{t}.SampleCmpLevelZero({s},{crd},saturate({z}))"), F1))); }
        if k.sc != Sc::F { if k.dim != 0 { return self.bad("integer sampler of this kind is not supported here"); } let h = a[0].ty.hl(); let v = vec.hl(); self.helper(1, format!("{v} tint({h} t,float2 p){{uint w,h;t.GetDimensions(w,h);return t.Load(int3(int2(floor(frac(p)*float2(w,h))),0));}}")); return Ok(Some(E::new(format!("tint({t},{crd})"), vec))); }
        let need = match lod { 1 => 1, 2 => 2, _ => 0 }; for _ in 0..need { ex += &format!(",{}", x(i)); i += 1; } if off { ex += &format!(",{}", x(i)); i += 1; }
        let f = match lod { 1 => "SampleLevel", 2 => "SampleGrad", _ if vs => { ex = format!(",0{ex}"); "SampleLevel" } _ if a.len() > i => { let b = x(i); ex = format!(",{b}{ex}"); if self.looped > 0 { return Ok(Some(E::new(format!("SMB({t},{s},{crd},{b})"), vec))); } "SampleBias" } _ if self.looped > 0 && !off => return Ok(Some(E::new(format!("SMP({t},{s},{crd})"), vec))), _ => "Sample" };
        Ok(Some(E::new(format!("{t}.{f}({s},{crd}{ex})"), vec)))
    }

    // ---------- Операторы ----------
    fn local(&mut self, n: &str, ty: Ty) -> String { self.n += 1; let hl = format!("_{n}_{}", self.n); self.put(n, Sym { hl: hl.clone(), ty, c: None, k: false, w: true, uni: None, flat: None, vary: None }); hl }
    fn decls(&mut self) -> Res<String> {
        let mut o = String::new(); let mut cst = false; loop { match self.at() { "const" => { cst = true; self.i += 1; } "highp" | "mediump" | "lowp" => self.i += 1, _ => break } }
        let base = self.ty()?; if self.at() == ";" { self.i += 1; return Ok(o); } let un = self.at() == "["; if un { self.need("[")?; self.need("]")?; }
        loop {
            let n = self.ident()?; let open = un || self.at() == "[" && self.at2(1) == "]"; if open && !un { self.i += 2; } let mut ty = self.arr(base.clone())?; if ty.has_sampler() || ty == Ty::Void { return self.bad("illegal type of a variable"); }
            if self.eat("=") { let e = self.assign()?; if open { ty = e.ty.clone(); } if e.ty != ty { return self.bad(format!("'=' : cannot convert from '{}' to '{}'", e.ty.hl(), ty.hl())); } let hl = self.local(&n, ty.clone()); o += &format!("{}={};", ty.decl(&hl), e.s); let s = self.sc.last_mut().unwrap().get_mut(&n).unwrap(); if cst { s.w = false; s.k = e.k; s.c = e.c; } }
            else { if cst { return self.bad("variables with qualifier 'const' must be initialized"); } let hl = self.local(&n, ty.clone()); o += &format!("{}={};", ty.decl(&hl), ty.zero()); }
            if self.eat(";") { return Ok(o); } self.need(",")?;
        }
    }
    fn block(&mut self) -> Res<String> { let mut o = String::from("{"); while !self.eat("}") { if self.i >= self.t.len() { return self.bad("syntax error, unexpected end"); } o += &self.stmt()?; } o.push('}'); Ok(o) }
    fn scoped(&mut self) -> Res<String> { self.sc.push(HashMap::new()); let r = if self.eat("{") { self.block() } else { self.stmt().map(|s| format!("{{{s}}}")) }; self.sc.pop(); r }
    fn stmt(&mut self) -> Res<String> { self.depth += 1; if self.depth > 200 { return self.bad("statements are nested too deep"); } let r = self.stmt1(); self.depth -= 1; r }
    fn stmt1(&mut self) -> Res<String> {
        match self.at() {
            ";" => { self.i += 1; return Ok(";".into()); } "{" => return self.scoped(),
            "if" => { self.i += 1; self.need("(")?; let c = self.expr()?; if c.ty != B1 { return self.bad("boolean expression expected"); } self.need(")")?; let a = self.scoped()?; let b = if self.eat("else") { format!("else{}", self.scoped()?) } else { String::new() }; return Ok(format!("if({}){a}{b}\n", c.s)); }
            "for" => {
                self.i += 1; self.need("(")?; self.sc.push(HashMap::new()); let init = if self.eat(";") { String::new() } else if self.is_decl() { self.decls()? } else { let e = self.expr()?; self.need(";")?; format!("{};", e.s) };
                self.looped += 1; let c = if self.at() == ";" { "true".into() } else { let e = self.expr()?; if e.ty != B1 { return self.bad("boolean expression expected"); } e.s }; self.need(";")?; let inc = if self.at() == ")" { String::new() } else { self.expr()?.s }; self.need(")")?; let b = self.scoped()?; self.looped -= 1; self.sc.pop(); return Ok(format!("{{{init}for(;{c};{inc}){b}}}\n"));
            }
            "while" => { self.i += 1; self.need("(")?; self.looped += 1; let c = self.expr()?; if c.ty != B1 { return self.bad("boolean expression expected"); } self.need(")")?; let b = self.scoped()?; self.looped -= 1; return Ok(format!("while({}){b}\n", c.s)); }
            "do" => { self.i += 1; self.looped += 1; let b = self.scoped()?; self.need("while")?; self.need("(")?; let c = self.expr()?; self.need(")")?; self.need(";")?; self.looped -= 1; return Ok(format!("do{b}while({});\n", c.s)); }
            "switch" if self.o.es3 => return self.switch(),
            "break" | "continue" | "discard" => { let s = format!("{};", self.at()); if s == "discard;" && self.o.vs { return self.bad("discard is not allowed here"); } self.i += 1; self.need(";")?; return Ok(s); }
            "return" => { self.i += 1; if self.eat(";") { if self.ret != Ty::Void { return self.bad("function must return a value"); } return Ok("return;".into()); } let e = self.expr()?; self.need(";")?; if e.ty != self.ret { return self.bad("function return type does not match"); } if e.list { return self.bad("array constructor is not supported here"); } return Ok(format!("return {};\n", e.s)); }
            "precision" => { while !self.eat(";") { if self.i >= self.t.len() { return self.bad("syntax error"); } self.i += 1; } return Ok(String::new()); } _ => {}
        }
        if self.is_decl() { return Ok(self.decls()? + "\n"); } let e = self.expr()?; self.need(";")?; Ok(format!("{};\n", e.s))
    }
    /// HLSL не умеет проваливаться в следующий case: каждый вход превращается в условие, а выход — в break из цикла в один оборот
    fn switch(&mut self) -> Res<String> {
        self.i += 1; self.need("(")?; let v = self.expr()?; self.need(")")?; self.need("{")?; self.n += 1; let (x, on) = (format!("sw{}", self.n), format!("on{}", self.n)); let mut parts: Vec<(Vec<String>, bool, String)> = vec![]; self.sc.push(HashMap::new());
        while !self.eat("}") {
            if self.at() == "case" || self.at() == "default" { if parts.last().is_none_or(|p| !p.2.is_empty()) { parts.push((vec![], false, String::new())); } let p = parts.len() - 1; if self.eat("default") { parts[p].1 = true; } else { self.i += 1; let e = self.cond()?; parts[p].0.push(e.s); } self.need(":")?; continue; }
            if parts.is_empty() || self.i >= self.t.len() { return self.bad("syntax error in switch"); } let s = self.stmt()?; parts.last_mut().unwrap().2 += &s;
        }
        self.sc.pop(); let all: Vec<String> = parts.iter().flat_map(|p| p.0.iter().map(|c| format!("{x}=={c}"))).collect(); let none = if all.is_empty() { "true".into() } else { format!("!({})", all.join("||")) };
        // Объявления внутри switch видны и в следующих ветвях, поэтому тела идут подряд одним блоком условий
        let mut o = format!("{{{} {x}={};bool {on}=false;do{{", v.ty.hl(), v.s); for (c, d, b) in &parts { let mut l: Vec<String> = c.iter().map(|c| format!("{x}=={c}")).collect(); if *d { l.push(none.clone()); } o += &format!("if({on}||{}){{{on}=true;{b}}}\n", l.join("||")); } Ok(o + "}while(false);}\n")
    }
    fn is_decl(&self) -> bool { matches!(self.at(), "const" | "highp" | "mediump" | "lowp" | "struct") || self.is_type() && !matches!(self.at2(1), "(" | ".") && !(self.at2(1) == "[" && { let mut i = self.i + 1; let mut d = 0; while i < self.t.len() { match &*self.t[i].s { "[" => d += 1, "]" => { d -= 1; if d == 0 && self.t.get(i + 1).is_none_or(|t| &*t.s != "[") { break; } } _ => {} } i += 1; } self.t.get(i + 1).is_some_and(|t| &*t.s == "(") }) }

    // ---------- Верхний уровень ----------
    fn unit(&mut self) -> Res<()> {
        while self.i < self.t.len() {
            if self.eat(";") { continue; } if self.at() == "precision" { self.stmt()?; continue; }
            let mut q: Vec<String> = vec![]; let mut loc = None; while QUAL.contains(&self.at()) { let s = self.at().to_string(); self.i += 1; if s == "layout" { self.need("(")?; while !self.eat(")") { if self.i >= self.t.len() { return self.bad("syntax error"); } if self.eat("location") { self.need("=")?; loc = self.cond()?.c.map(|v| v as u32); } else { self.i += 1; } } } q.push(s); } let has = |s: &str| q.iter().any(|x| x == s);
            if has("invariant") && !self.is_type() { while !self.eat(";") { if self.i >= self.t.len() { return self.bad("syntax error"); } self.i += 1; } continue; }
            if self.at() == ";" { continue; }
            if has("uniform") && self.kind() == Some(K::Id) && self.at2(1) == "{" && self.at() != "struct" { self.ublock()?; continue; }
            let base = self.ty()?; if self.eat(";") { continue; } let un = self.at() == "[" && self.at2(1) == "]"; if un { self.i += 2; } let n = self.ident()?;
            if self.at() == "(" { self.function(base, n)?; continue; }
            let mut name = n; loop { let open = un || self.at() == "[" && self.at2(1) == "]"; if open && !un { self.i += 2; } let ty = self.arr(base.clone())?; self.global(&q, loc, &name, ty, open)?; if self.eat(";") { break; } self.need(",")?; name = self.ident()?; }
        }
        Ok(())
    }
    fn ublock(&mut self) -> Res<()> {
        let gl = self.ident()?; self.need("{")?; let mut f = vec![]; let id = self.o.blocks.len() + 1; while self.o.blocks.len() < id { self.o.blocks.push(Block { gl: String::new(), f: vec![], used: false, inst: false }); }
        while !self.eat("}") { while QUAL.contains(&self.at()) { if self.at() == "layout" { while !self.eat(")") { if self.i >= self.t.len() { return self.bad("syntax error"); } self.i += 1; } } else { self.i += 1; } } let t = self.ty()?; loop { let n = self.ident()?; let t = self.arr(t.clone())?; if t.has_sampler() { return self.bad("samplers are not allowed in blocks"); } f.push(Var { hl: format!("b{id}_{n}"), gl: n, ty: t, loc: None, used: true, flat: false }); if !self.eat(",") { break; } } self.need(";")?; }
        let sym = |v: &Var| Sym { hl: v.hl.clone(), ty: v.ty.clone(), c: None, k: false, w: false, uni: Some(id << 16), flat: None, vary: None }; let inst = self.at() != ";";
        if inst { let n = self.ident()?; if self.at() == "[" { return self.bad("arrays of uniform blocks are not supported"); } let m = f.iter().map(|v| (v.gl.clone(), sym(v))).collect(); self.put(&n, Sym { hl: String::new(), ty: Ty::Void, c: None, k: false, w: false, uni: None, flat: Some(Rc::new(m)), vary: None }); } else { for v in &f { let s = sym(v); self.put(&v.gl.clone(), s); } }
        self.o.blocks[id - 1] = Block { gl, f, used: false, inst }; self.need(";")
    }
    fn global(&mut self, q: &[String], loc: Option<u32>, n: &str, mut ty: Ty, open: bool) -> Res<()> {
        let has = |s: &str| q.iter().any(|x| x == s); let hl = format!("_{n}"); let sym = |w: bool| Sym { hl: hl.clone(), ty: ty.clone(), c: None, k: false, w, uni: None, flat: None, vary: None }; let var = Var { gl: n.into(), hl: hl.clone(), ty: ty.clone(), loc, used: false, flat: has("flat") || ty.flat() };
        if has("uniform") {
            if let (Ty::St(s), true) = (&ty, ty.has_sampler()) { let mut m = HashMap::new(); for (f, t) in &s.f { if matches!(t, Ty::St(_)) && t.has_sampler() { return self.bad("nested structures with samplers are not supported"); } let hl = format!("_{n}__{f}"); m.insert(f.clone(), Sym { hl: hl.clone(), ty: t.clone(), c: None, k: false, w: false, uni: Some(self.o.uni.len()), flat: None, vary: None }); self.o.uni.push(Var { gl: format!("{n}.{f}"), hl, ty: t.clone(), loc: None, used: false, flat: false }); } self.put(n, Sym { hl, ty: Ty::Void, c: None, k: false, w: false, uni: None, flat: Some(Rc::new(m)), vary: None }); return Ok(()); }
            if !matches!(ty, Ty::S(_)) && ty.has_sampler() && ty.sampler().is_none() { return self.bad("arrays of structures with samplers are not supported"); }
            let mut s = sym(false); s.uni = Some(self.o.uni.len()); self.o.uni.push(var); self.put(n, s); return Ok(());
        }
        if ty.has_sampler() { return self.bad("samplers must be uniform"); }
        let vs = self.o.vs; let input = has("attribute") || has("in") || has("varying") && !vs; let output = has("out") || has("varying") && vs;
        if input || output { if matches!(ty, Ty::St(_)) { return self.bad("structures cannot be passed between shaders"); } let mut s = sym(output); let l = match (vs, input) { (true, true) => &mut self.o.attr, (false, false) => &mut self.o.outs, _ => &mut self.o.vary }; if input { s.vary = Some(l.len()); } l.push(var); self.put(n, s); return Ok(()); }
        if self.eat("=") {
            let e = self.assign()?; if open { ty = e.ty.clone(); } if e.ty != ty { return self.bad(format!("'=' : cannot convert from '{}' to '{}'", e.ty.hl(), ty.hl())); } let c = has("const"); if c && !e.k { return self.bad("assigning non-constant to a constant"); }
            if e.k { self.o.body += &format!("static {}{}={};\n", if c { "const " } else { "" }, ty.decl(&hl), e.s); } else { self.o.body += &format!("static {}={};\n", ty.decl(&hl), ty.zero()); self.o.init += &format!("{hl}={};\n", e.s); }
            self.put(n, Sym { hl, ty, c: if c { e.c } else { None }, k: c, w: !c, uni: None, flat: None, vary: None });
        } else { if has("const") { return self.bad("variables with qualifier 'const' must be initialized"); } self.o.body += &format!("static {}={};\n", ty.decl(&hl), ty.zero()); let s = sym(true); self.put(n, s); }
        Ok(())
    }
    fn function(&mut self, ret: Ty, name: String) -> Res<()> {
        self.need("(")?; self.sc.push(HashMap::new()); let (mut p, mut d, mut pre) = (vec![], vec![], String::new()); if self.at() == "void" && self.at2(1) == ")" { self.i += 1; }
        while !self.eat(")") {
            let mut m = 0; while QUAL.contains(&self.at()) { match self.at() { "out" => m = 1, "inout" => m = 2, _ => {} } self.i += 1; } let t = self.ty()?; self.n += 1; let n = if self.kind() == Some(K::Id) { self.ident()? } else { format!("p{}", self.n) }; let t = self.arr(t)?; if t == Ty::Void { return self.bad("illegal parameter type"); }
            let hl = self.local(&n, t.clone()); if m == 1 { pre += &format!("{hl}={};", t.zero()); } d.push(format!("{}{}", ["", "out ", "inout "][m as usize], t.decl(&hl))); if let Some(s) = t.sampler() { d.push(format!("{} {hl}_s{}", if s.shadow { "SamplerComparisonState" } else { "SamplerState" }, t.dims())); } else if t.has_sampler() { return self.bad("structures with samplers cannot be parameters"); } p.push((t, m)); if self.at() != ")" { self.need(",")?; }
        }
        let l = self.fun.entry(name.clone()).or_default(); let f = match l.iter().find(|f| f.p.iter().map(|x| &x.0).eq(p.iter().map(|x| &x.0))) { Some(f) => f.clone(), None => { let hl = if name == "main" { "gl_main".into() } else { self.n += 1; format!("f{}_{name}", self.n) }; let f = Fun { hl, ret: ret.clone(), p }; l.push(f.clone()); f } };
        let head = if matches!(ret, Ty::A(..)) { return self.bad("functions returning arrays are not supported") } else { format!("{} {}({})", ret.hl(), f.hl, d.join(",")) };
        if self.eat(";") { self.o.body += &format!("{head};\n"); self.sc.pop(); return Ok(()); } self.need("{")?; self.ret = ret.clone(); let old = std::mem::replace(&mut self.looped, 0); if name != "main" { self.looped = 1; } let b = self.block()?; self.looped = old; self.sc.pop();
        let end = if ret == Ty::Void { String::new() } else { format!("return {};", ret.zero()) }; self.o.body += &format!("{head}{{{pre}{b}{end}}}\n"); Ok(())
    }
}
/// Сколько байт поле занимает в HLSL: последний ряд массива и матрицы не дополняется до 16
fn tail(t: &Ty, z: u32) -> u32 { match t { Ty::M(c, r) => (*c as u32 - 1) * 16 + *r as u32 * 4, Ty::A(t, n) => t.stride() * (n - 1) + tail(t, t.std().1), _ => z } }
fn inverse(n: u8) -> String {
    match n { 2 => "float2x2 inverse_(float2x2 m){return float2x2(m[1][1],-m[0][1],-m[1][0],m[0][0])/determinant(m);}".into(),
        3 => "float3x3 inverse_(float3x3 m){float3 a=cross(m[1],m[2]),b=cross(m[2],m[0]),c=cross(m[0],m[1]);return transpose(float3x3(a,b,c))/dot(m[0],a);}".into(),
        _ => "float4x4 inverse_(float4x4 m){float2 s0=m[0].xx*m[1].yz-m[0].yz*m[1].xx;float s2=m[0].x*m[1].w-m[0].w*m[1].x,s3=m[0].y*m[1].z-m[0].z*m[1].y,s4=m[0].y*m[1].w-m[0].w*m[1].y,s5=m[0].z*m[1].w-m[0].w*m[1].z;float s0x=s0.x,s1=s0.y;float c5=m[2].z*m[3].w-m[2].w*m[3].z,c4=m[2].y*m[3].w-m[2].w*m[3].y,c3=m[2].y*m[3].z-m[2].z*m[3].y,c2=m[2].x*m[3].w-m[2].w*m[3].x,c1=m[2].x*m[3].z-m[2].z*m[3].x,c0=m[2].x*m[3].y-m[2].y*m[3].x;float d=1/(s0x*c5-s1*c4+s2*c3+s3*c2-s4*c1+s5*c0);return float4x4(m[1].y*c5-m[1].z*c4+m[1].w*c3,-m[0].y*c5+m[0].z*c4-m[0].w*c3,m[3].y*s5-m[3].z*s4+m[3].w*s3,-m[2].y*s5+m[2].z*s4-m[2].w*s3,-m[1].x*c5+m[1].z*c2-m[1].w*c1,m[0].x*c5-m[0].z*c2+m[0].w*c1,-m[3].x*s5+m[3].z*s2-m[3].w*s1,m[2].x*s5-m[2].z*s2+m[2].w*s1,m[1].x*c4-m[1].y*c2+m[1].w*c0,-m[0].x*c4+m[0].y*c2-m[0].w*c0,m[3].x*s4-m[3].y*s2+m[3].w*s0x,-m[2].x*s4+m[2].y*s2-m[2].w*s0x,-m[1].x*c3+m[1].y*c1-m[1].z*c0,m[0].x*c3-m[0].y*c1+m[0].z*c0,-m[3].x*s3+m[3].y*s1-m[3].z*s0x,m[2].x*s3-m[2].y*s1+m[2].z*s0x)*d;}".into() }
}

pub fn translate(src: &str, vs: bool, two: bool) -> Res<Shader> {
    let (t, es3) = preprocess(src, vs, two)?; let mut p = P { t, i: 0, o: Shader { vs, es3, ..Default::default() }, sc: vec![HashMap::new()], st: HashMap::new(), fun: HashMap::new(), n: 0, ret: Ty::Void, depth: 0, looped: 0 }; p.unit()?;
    if !p.o.body.contains("gl_main(){") { return Err("ERROR: 0:1: 'main' : function is not defined".into()); } Ok(p.o)
}

// ---------- Сборка программы ----------
/// Место обычной переменной в общем буфере констант; у текстур — номер первого места
#[derive(Clone, Debug)]
pub struct Uni { pub gl: String, pub ty: Ty, pub off: u32 }
pub struct Linked { pub vs: String, pub ps: String, pub gs: String, pub uni: Vec<Uni>, pub size: u32, pub attr: Vec<(String, Ty, u32)>, pub blocks: Vec<(String, Vec<Uni>, u32)>, pub outs: u32, pub psize: bool }
pub const SLOTS: u32 = 16;

fn at(o: u32) -> String { format!("packoffset(c{}{})", o / 16, ["", ".y", ".z", ".w"][(o / 4 % 4) as usize]) }
pub fn link(v: &Shader, f: &Shader, bind: &HashMap<String, u32>) -> Res<Linked> {
    if v.es3 != f.es3 { return Err("Versions of linked shaders have to match.".into()); }
    let mut uni: Vec<Uni> = vec![]; let (mut off, mut slot) = (0u32, 0u32);
    for x in v.uni.iter().chain(&f.uni).filter(|x| x.used) {
        if let Some(o) = uni.iter().find(|o| o.gl == x.gl) { if !same(&o.ty, &x.ty) { return Err(format!("Types of uniform '{}' differ between VERTEX and FRAGMENT shaders.", x.gl)); } continue; }
        if x.ty.sampler().is_some() { let n = match &x.ty { Ty::A(_, n) => *n, _ => 1 }; uni.push(Uni { gl: x.gl.clone(), ty: x.ty.clone(), off: slot }); slot += n; } else { let (a, z) = x.ty.std(); let o = up(off, a); off = o + z; uni.push(Uni { gl: x.gl.clone(), ty: x.ty.clone(), off: o }); }
    }
    if slot > SLOTS { return Err(format!("Too many samplers: {slot}, the maximum is {SLOTS}.")); } if off > 65536 { return Err("Too many uniforms.".into()); }
    let mut blocks: Vec<(String, Vec<Uni>, u32)> = vec![];
    for b in v.blocks.iter().chain(&f.blocks).filter(|b| b.used) { if blocks.iter().any(|x| x.0 == b.gl) { continue; } let mut o = 0; let mut l = vec![]; for x in &b.f { let (a, z) = x.ty.std(); o = up(o, a); l.push(Uni { gl: if b.inst { format!("{}.{}", b.gl, x.gl) } else { x.gl.clone() }, ty: x.ty.clone(), off: o }); o += z; } blocks.push((b.gl.clone(), l, up(o, 16))); } if blocks.len() > 11 { return Err("Too many uniform blocks.".into()); }
    let common = |s: &Shader| -> String {
        let mut o = String::from("#pragma pack_matrix(row_major)\n#ifdef LOD0\n#define SMP(t,s,p) t.SampleLevel(s,p,0)\n#define SMB(t,s,p,b) t.SampleLevel(s,p,b)\n#else\n#define SMP(t,s,p) t.Sample(s,p)\n#define SMB(t,s,p,b) t.SampleBias(s,p,b)\n#endif\n"); o += &s.types; o += "cbuffer U0:register(b0){";
        for x in s.uni.iter().filter(|x| x.used && x.ty.sampler().is_none()) { let u = uni.iter().find(|u| u.gl == x.gl).unwrap(); o += &format!("{}:{};", x.ty.decl(&x.hl), at(u.off)); } o += "}\ncbuffer U1:register(b1){float4 dx;}\n";
        for x in s.uni.iter().filter(|x| x.used) { if let Some(k) = x.ty.sampler() { let u = uni.iter().find(|u| u.gl == x.gl).unwrap(); o += &format!("{}:register(t{});{} {}_s{}:register(s{});\n", x.ty.decl(&x.hl), u.off, if k.shadow { "SamplerComparisonState" } else { "SamplerState" }, x.hl, x.ty.dims(), u.off); } }
        for b in s.blocks.iter().filter(|b| b.used) { let i = blocks.iter().position(|x| x.0 == b.gl).unwrap(); o += &format!("cbuffer B{i}:register(b{}){{", i + 2); for (x, u) in b.f.iter().zip(&blocks[i].1) { o += &format!("{}:{};", x.ty.decl(&x.hl), at(u.off)); } o += "}\n"; }
        for x in s.attr.iter().chain(&s.vary).chain(&s.outs) { o += &format!("static {}={};\n", x.ty.decl(&x.hl), x.ty.zero()); }
        for g in &s.gl { let (_, t, _) = builtin(if *g == "gl_FragDepth" && !s.es3 { "gl_FragDepthEXT" } else { g }, s.vs, s.es3).unwrap(); o += &format!("static {}={};\n", t.decl(g), t.zero()); } if s.vs && !s.gl.contains("gl_Position") { o += "static float4 gl_Position=(float4)0;\n"; }
        for h in &s.help { o += &h.1; o.push('\n'); } o + &s.body
    };
    // Переменные между шейдерами
    let pc = f.gl.contains("gl_PointCoord"); let psize = v.gl.contains("gl_PointSize"); let (mut st, mut vo, mut pi, mut reg) = (String::from("float4 p:SV_Position;"), String::new(), String::new(), 0);
    for x in f.vary.iter().filter(|x| x.used) { let Some(y) = v.vary.iter().find(|y| y.gl == x.gl) else { return Err(format!("FRAGMENT varying '{}' does not match any VERTEX varying", x.gl)) }; if y.ty != x.ty { return Err(format!("Types of varying '{}' differ between VERTEX and FRAGMENT shaders.", x.gl)); } st += &format!("{}{}:V{reg};", if x.flat || y.flat { "nointerpolation " } else { "" }, x.ty.decl(&format!("v{reg}"))); vo += &format!("o.v{reg}={};", y.hl); pi += &format!("{}=i.v{reg};", x.hl); reg += x.ty.regs(); }
    if reg > 30 { return Err("Too many varyings.".into()); } if pc { st += "float2 pc:PCOORD;"; }
    // Входы вершин: сначала с заданными местами, остальные — на свободные
    let mut attr: Vec<(String, Ty, u32)> = vec![]; let mut used = 0u32; let act: Vec<&Var> = v.attr.iter().filter(|a| a.used).collect();
    for fixed in [true, false] { for a in &act { let n = a.ty.regs(); let want = a.loc.or(bind.get(&a.gl).copied()); if want.is_some() != fixed { continue; } let m = (1u32 << n.min(16)) - 1; let l = match want { Some(l) => l, None => match (0..16u32).find(|l| l + n <= 16 && used & m << l == 0) { Some(l) => l, None => return Err("Too many attributes.".into()) } }; if l + n > 16 { return Err(format!("Attribute '{}' does not fit.", a.gl)); } used |= m << l; attr.push((a.gl.clone(), a.ty.clone(), l)); } }
    let vi: String = act.iter().map(|a| { let l = attr.iter().find(|x| x.0 == a.gl).unwrap().2; format!("{}:A{l};", a.ty.decl(&format!("a{l}"))) }).collect(); let vin: String = act.iter().map(|a| format!("{}=i.a{};", a.hl, attr.iter().find(|x| x.0 == a.gl).unwrap().2)).collect();
    let ids = (if v.gl.contains("gl_VertexID") { "gl_VertexID=(int)i.vid+(int)dx.x;" } else { "" }).to_string() + if v.gl.contains("gl_InstanceID") { "gl_InstanceID=(int)i.iid;" } else { "" };
    let vs = format!("{}struct VO{{{st}float ps:PSZ;}};struct VI{{{vi}uint vid:SV_VertexID;uint iid:SV_InstanceID;}};\nVO main(VI i){{{vin}{ids}{}gl_main();VO o=(VO)0;o.p=gl_Position;o.p.y=-o.p.y;o.p.z=(o.p.z+o.p.w)*.5;{vo}{}return o;}}\n", common(v), v.init, if psize { "o.ps=gl_PointSize;" } else { "o.ps=1;" });
    let gs = format!("cbuffer U1:register(b1){{float4 dx;}}struct VO{{{st}float ps:PSZ;}};\n[maxvertexcount(4)]void main(point VO i[1],inout TriangleStream<VO> s){{float2 h=min(max(i[0].ps,1),1024)*i[0].p.w/dx.yz;for(int k=0;k<4;k++){{VO o=i[0];float2 c=float2(k&1,k>>1);o.p.xy+=(c*2-1)*h;{}s.Append(o);}}}}\n", if pc { "o.pc=c;" } else { "" });
    let (mut ot, mut ow, mut outs) = (String::new(), String::new(), 0u32);
    if f.es3 { let mut free = 0; for x in &f.outs { let l = x.loc.unwrap_or(free); let n = match &x.ty { Ty::A(_, n) => *n, _ => 1 }; if l + n > 8 { return Err("Output location is out of range.".into()); } free = l + n; for i in 0..n { outs |= 1 << (l + i); let (t, s) = match &x.ty { Ty::A(t, _) => ((**t).clone(), format!("{}[{i}]", x.hl)), t => (t.clone(), x.hl.clone()) }; let Ty::V(k, m) = t else { return Err("Wrong type of a fragment output.".into()) }; let w = Ty::V(k, 4).hl(); ot += &format!("{w} c{0}:SV_Target{0};", l + i); ow += &format!("o.c{}={};", l + i, if m == 4 { s } else { format!("{w}({s}{})", ",0".repeat(4 - m as usize)) }); } } }
    else if f.gl.contains("gl_FragData") { let n = (0..8).rev().find(|i| f.body.contains(&format!("gl_FragData[{i}]"))).unwrap_or(0) + 1; for i in 0..n { outs |= 1 << i; ot += &format!("float4 c{i}:SV_Target{i};"); ow += &format!("o.c{i}=gl_FragData[{i}];"); } } else { outs = 1; ot += "float4 c0:SV_Target0;"; if f.gl.contains("gl_FragColor") { ow += "o.c0=gl_FragColor;"; } }
    if f.gl.contains("gl_FragDepth") { ot += "float d:SV_Depth;"; ow += "o.d=gl_FragDepth;"; } if ot.is_empty() { ot += "float4 c0:SV_Target0;"; }
    let face = f.gl.contains("gl_FrontFacing"); let mut pre = String::new(); if f.gl.contains("gl_FragCoord") { pre += "gl_FragCoord=float4(i.p.xyz,1/i.p.w);"; } if face { pre += "gl_FrontFacing=i.ff;"; } if pc { pre += "gl_PointCoord=i.pc;"; }
    let ps = format!("{}struct PI{{{st}{}}};struct PO{{{ot}}};\nPO main(PI i){{{pre}{pi}{}gl_main();PO o=(PO)0;{ow}return o;}}\n", common(f), if face { "bool ff:SV_IsFrontFace;" } else { "" }, f.init);
    Ok(Linked { vs, ps, gs, uni, size: up(off, 16), attr, blocks, outs, psize })
}
/// Одинаковы ли типы: у структур разных шейдеров имена в HLSL разные
fn same(a: &Ty, b: &Ty) -> bool { match (a, b) { (Ty::St(a), Ty::St(b)) => a.f.len() == b.f.len() && a.f.iter().zip(&b.f).all(|(x, y)| x.0 == y.0 && same(&x.1, &y.1)), (Ty::A(a, n), Ty::A(b, m)) => n == m && same(a, b), _ => a == b } }

#[cfg(test)]
mod tests {
    use super::*;
    fn build(v: &str, f: &str) -> Linked { let v = translate(v, true, true).unwrap_or_else(|e| panic!("{e}\n{v}")); let f = translate(f, false, true).unwrap_or_else(|e| panic!("{e}\n{f}")); let l = link(&v, &f, &HashMap::new()).unwrap(); for (s, t) in [(&l.vs, "vs_5_0"), (&l.ps, "ps_5_0"), (&l.gs, "gs_5_0")] { if let Err(e) = crate::gl::compile(s, t, false) { panic!("{t}: {e}\n{s}"); } } l }
    const V: &str = "attribute vec3 position;uniform mat4 m;varying vec2 uv;void main(){uv=position.xy;gl_PointSize=2.;gl_Position=m*vec4(position,1.);}";
    #[test]
    fn webgl1() {
        let l = build(V, r#"#extension GL_OES_standard_derivatives : enable
            precision highp float; varying vec2 uv; uniform sampler2D map, maps[3]; uniform samplerCube env; uniform vec3 c[2]; uniform float unused;
            #define N 3
            #define SQ(x) ((x)*(x))
            #if N > 2 && defined(N)
            struct Light { vec3 pos; float k; mat3 m; vec2 z; float w[2]; }; uniform Light lights[N];
            #endif
            struct Mat { sampler2D tex; float s; }; uniform Mat mat;
            const float PI = 3.14159; float seed = uv.x;
            float rnd(vec2 p){ return fract(sin(dot(p, vec2(12.9898,78.233)))*43758.5453); }
            vec3 look(sampler2D t, vec2 p){ return texture2D(t, p).rgb; } void two(out vec3 a, inout float b){ a = vec3(1); b += 1.; }
            void main(){ vec3 s = vec3(0.); for(int i=0;i<N;i++){ if(i==1) continue; s += lights[i].pos*lights[i].k*lights[i].w[1] + texture2D(map, uv+float(i)).xyz; s *= lights[i].m; }
              mat3 r = mat3(1.); r[1][2] = 2.; r *= mat3(uv.x); s = r*s; s.xy = s.yx; vec3 q; float b = 1.; two(q, b); s += q*b + look(maps[1], uv) + mod(s, 2.) + mix(s, c[1], .5) + textureCube(env, s).xyz + texture2D(mat.tex, uv).xyz*mat.s;
              float a = atan(uv.y, uv.x) * SQ(PI) + dFdx(uv.x) + rnd(uv) + seed + length(gl_PointCoord - .5) + step(.5, uv.x); if (a < 0. || any(lessThan(s, vec3(.1)))) discard; int k = int(a); while (k > 3) { k--; } ivec2 iv = ivec2(k, 2); s[k > 1 ? 0 : 1] = float(iv.x); r[k] = s; s[k] *= 2.; mat4 inv = mat4(r); inv[k-1] += s.xyzz;
              gl_FragColor = vec4(s, a > .5 ? 1. : gl_FragCoord.x); }"#);
        assert_eq!(l.uni.iter().map(|u| u.gl.as_str()).collect::<Vec<_>>(), ["m", "map", "maps", "env", "c", "lights", "mat.tex", "mat.s"]); assert_eq!(l.uni[1].off, 0); assert_eq!(l.uni[2].off, 1); assert_eq!(l.uni[3].off, 4); assert_eq!(l.attr, [("position".to_string(), Ty::V(Sc::F, 3), 0)]);
    }
    #[test]
    fn webgl2() {
        let l = build("#version 300 es\nlayout(location=3) in vec2 p; in uint id; uniform Cam { mat4 vp; vec3 eye; float t; vec2 a; vec3 b; }; flat out int kind; out vec4 col[2]; void main(){ const vec2 q[3] = vec2[3](vec2(0,1), vec2(1,0), vec2(-1,-1)); vec2 z[] = vec2[](p, p); kind = gl_InstanceID + int(id) + z.length(); col[0] = vec4(eye*t, a.x); col[1] = inverse(vp)*vec4(b, 1); gl_Position = vp*vec4(q[gl_VertexID%3]+z[1], 0, 1); }", r#"#version 300 es
            precision highp float; precision highp sampler2DArray; flat in int kind; in vec4 col[2]; uniform sampler2DArray arr; uniform highp usampler2D ids; uniform sampler2DShadow sh; uniform sampler3D vol; layout(location=0) out vec4 a; layout(location=1) out uvec4 b; layout(std140) uniform Mtl { vec4 tint; float k[4]; } mtl;
            vec4 pick(int i){ switch(i){ case 0: return vec4(1); case 1: case 2: { a = vec4(2); break; } default: a = vec4(3); } return a; }
            void main(){ ivec3 s = textureSize(arr, 0); uvec4 t = texelFetch(ids, ivec2(gl_FragCoord.xy), 0); a = pick(kind) + texture(arr, vec3(col[0].xy, 1)) * mtl.tint * mtl.k[kind & 3] + textureLod(vol, col[1].xyz, 0.) + texture(sh, col[0].xyz); a.x += float(s.x) + float(t.x >> 2u) + float(t.y ^ 3u); a = mix(a, vec4(0), isnan(a)); b = uvec4(floatBitsToUint(a.x)); mat3x2 m = mat3x2(1.); a.xy += m * vec3(1); a.zw += transpose(m)[0].xy * outerProduct(vec2(1), vec2(2)); }"#);
        assert_eq!(l.blocks.len(), 2); assert_eq!(l.blocks[0].1.iter().map(|u| u.off).collect::<Vec<_>>(), [0, 64, 76, 80, 96]); assert_eq!(l.blocks[1].1[1].gl, "Mtl.k"); assert_eq!(l.outs, 3); assert!(l.attr.contains(&("p".into(), Ty::V(Sc::F, 2), 3)));
    }
    #[test]
    fn errors_are_reported() {
        for (s, w) in [("void main(){gl_FragColor=vec3(1);}", "convert"), ("void main(){float a=1;}", "convert"), ("void main(){x=1.;}", "undeclared"), ("void main(){", "end"), ("void f(){}", "main"), ("#if 1\nvoid main(){}", "endif"), ("#define a b(a a\nvoid main(){a}", "ERROR"), ("void main(){float a[2];a[3]=1.;}", "range"), ("void main(){int i=1/0;}", "zero"), ("float é;", "character"), ("uniform sampler2D s;void main(){sampler2D t=s;}", "illegal"), ("struct A{A a;};void main(){}", "type")] { let e = translate(s, false, false).err().unwrap_or_else(|| panic!("прошло: {s}")); assert!(e.contains(w), "{s}: {e}"); }
        let deep = format!("void main(){{float a={}1.{};}}", "(".repeat(5000), ")".repeat(5000)); assert!(translate(&deep, false, false).is_err()); let _ = translate(&"-".repeat(100_000), false, false); let _ = translate(&format!("void main(){{{}", "{".repeat(100_000)), false, false);
        let bomb: String = (1..60).map(|i| format!("#define a{i} a{} a{}\n", i - 1, i - 1)).collect::<String>() + "void main(){a59}"; assert!(translate(&bomb, false, false).is_err());
    }
}
