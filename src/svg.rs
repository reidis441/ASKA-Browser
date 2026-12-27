//! SVG: преобразование в набор контуров.
use crate::dom::*;
use crate::style::*;
use std::sync::Arc;

pub type M = [f32; 6];
pub const ID: M = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
pub fn mul(a: M, b: M) -> M { [a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1], a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3], a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5]] }

#[derive(Clone, Debug)]
pub struct Shape { pub d: Arc<str>, pub m: M, pub fill: Option<Color>, pub stroke: Option<Color>, pub sw: f32, pub evenodd: bool, pub alpha: f32 }
#[derive(Clone, Debug, Default)]
pub struct Svg { pub w: Option<f32>, pub h: Option<f32>, pub vb: Option<[f32; 4]>, pub shapes: Vec<Shape> }
impl Svg {
    pub fn ratio(&self) -> f32 { match (self.w, self.h, self.vb) { (Some(w), Some(h), _) if h > 0.0 && w > 0.0 => w / h, (_, _, Some(v)) if v[3] > 0.0 && v[2] > 0.0 => v[2] / v[3], _ => 2.0 } }
    /// Матрица вписывания в прямоугольник (preserveAspectRatio: xMidYMid meet)
    pub fn fit(&self, x: f32, y: f32, w: f32, h: f32) -> M {
        let v = self.vb.unwrap_or([0.0, 0.0, self.w.unwrap_or(w), self.h.unwrap_or(h)]);
        if v[2] <= 0.0 || v[3] <= 0.0 { return ID; }
        let k = (w / v[2]).min(h / v[3]);
        [k, 0.0, 0.0, k, x + (w - v[2] * k) / 2.0 - v[0] * k, y + (h - v[3] * k) / 2.0 - v[1] * k]
    }
}

pub fn numbers(s: &str) -> Vec<f32> {
    let b = s.as_bytes();
    let mut v = vec![]; let mut i = 0;
    while i < b.len() {
        let st = i;
        if matches!(b[i], b'-' | b'+') { i += 1; }
        let mut dot = false; let ds = i;
        while i < b.len() { match b[i] { b'0'..=b'9' => i += 1, b'.' if !dot => { dot = true; i += 1; } b'e' | b'E' if i > ds && (b.get(i + 1).map(|c| c.is_ascii_digit()).unwrap_or(false) || (matches!(b.get(i + 1), Some(b'-' | b'+')) && b.get(i + 2).map(|c| c.is_ascii_digit()).unwrap_or(false))) => { i += 2; dot = true; } _ => break } }
        if i > ds { if let Ok(n) = s[st..i].parse::<f32>() { v.push(n); } } else { i = st + 1; }
    }
    v
}
pub fn transform(s: &str) -> M {
    let mut m = ID;
    for p in s.split(')') {
        let Some((n, a)) = p.split_once('(') else { continue };
        let v = numbers(a);
        let g = |i: usize, d: f32| v.get(i).copied().unwrap_or(d);
        let t = match n.trim_matches(|c: char| c == ',' || c.is_whitespace()) {
            "translate" => [1.0, 0.0, 0.0, 1.0, g(0, 0.0), g(1, 0.0)], "scale" => [g(0, 1.0), 0.0, 0.0, g(1, g(0, 1.0)), 0.0, 0.0],
            "rotate" => { let (s, c) = g(0, 0.0).to_radians().sin_cos(); mul(mul([1.0, 0.0, 0.0, 1.0, g(1, 0.0), g(2, 0.0)], [c, s, -s, c, 0.0, 0.0]), [1.0, 0.0, 0.0, 1.0, -g(1, 0.0), -g(2, 0.0)]) }
            "matrix" if v.len() == 6 => [v[0], v[1], v[2], v[3], v[4], v[5]], "skewX" => [1.0, 0.0, g(0, 0.0).to_radians().tan(), 1.0, 0.0, 0.0], "skewY" => [1.0, g(0, 0.0).to_radians().tan(), 0.0, 1.0, 0.0, 0.0], _ => ID,
        };
        m = mul(m, t);
    }
    m
}

pub fn from_dom(d: &Dom, n: Id, st: &Styles) -> Svg {
    let px = |k: &str| d.attr(n, k).filter(|v| !v.contains('%')).and_then(|v| numbers(v).first().map(|x| x * if v.ends_with("em") { 16.0 } else { 1.0 }));
    let vb = d.attr(n, "viewbox").map(numbers).filter(|v| v.len() == 4).map(|v| [v[0], v[1], v[2], v[3]]);
    let mut s = Svg { w: px("width"), h: px("height"), vb, shapes: vec![] };
    let mut budget = 20_000;
    for &c in d.children(n) { walk(d, c, st, ID, 1.0, None, &mut s.shapes, 0, &mut budget); }
    s
}

fn paint(d: &Dom, v: Option<&str>, st: &Style, own: Option<Color>) -> Option<Color> {
    // fill="url(#grad)": берём средний цвет градиента
    let v = v?;
    let Some(i) = v.find("url(") else { return own };
    let id = v[i + 4..].split(')').next()?.trim_matches(|c| matches!(c, '#' | '"' | '\''));
    let g = d.descendants(0).into_iter().find(|&x| matches!(&d.node(x).data, Data::Element { id: i, .. } if &**i == id))?;
    let cs: Vec<Color> = d.descendants(g).into_iter().filter(|&x| d.tag(x) == "stop").filter_map(|x| {
        let get = |k: &str| d.attr(x, k).map(|s| s.to_string()).or_else(|| d.attr(x, "style").and_then(|s| s.split(&format!("{k}:")).nth(1)).map(|s| s.split(';').next().unwrap_or("").to_string()));
        let c = crate::css::tokenize(&get("stop-color")?); let c = crate::style::subst(&c, &st.vars, 0, &mut 2000)?; let o = get("stop-opacity").and_then(|o| o.trim().parse::<f32>().ok()).unwrap_or(1.0).clamp(0.0, 1.0);
        color(c.first()?, st.color, &Cx { fs: 16.0, root: 16.0, env: crate::css::Env { vw: 0.0, vh: 0.0, dark: false, js: false } }).map(|c| c & !255 | ((c & 255) as f32 * o) as u32)
    }).collect();
    cs.get(cs.len() / 2).copied().or(own)
}

#[allow(clippy::too_many_arguments)]
fn walk(d: &Dom, n: Id, st: &Styles, m: M, alpha: f32, over: Option<&Style>, out: &mut Vec<Shape>, depth: usize, budget: &mut i32) {
    *budget -= 1;
    if depth > 32 || *budget < 0 || !d.is_element(n) { return; }
    let Some(Some(s)) = st.node.get(n as usize) else { return };
    let t = d.tag(n);
    if matches!(t, "defs" | "symbol" | "clippath" | "mask" | "title" | "desc" | "style" | "lineargradient" | "radialgradient" | "pattern" | "filter" | "text" | "foreignobject" | "metadata") && depth < 100 && !(t == "symbol" && over.is_some()) { return; }
    if s.display == Display::None && t != "symbol" { return; }
    let m = match d.attr(n, "transform") { Some(t) => mul(m, transform(t)), None => m };
    let a = alpha * s.opacity;
    let f = |k: &str| d.attr(n, k).and_then(|v| numbers(v).first().copied()).unwrap_or(0.0);
    let path: Option<String> = match t {
        "path" => d.attr(n, "d").map(Into::into),
        "rect" => { let (x, y, w, h) = (f("x"), f("y"), f("width"), f("height")); let rx = if d.attr(n, "rx").is_some() { f("rx") } else { f("ry") }.min(w / 2.0); let ry = if d.attr(n, "ry").is_some() { f("ry") } else { rx }.min(h / 2.0);
            if w <= 0.0 || h <= 0.0 { None } else if rx > 0.0 { Some(format!("M{} {}h{}a{rx} {ry} 0 0 1 {rx} {ry}v{}a{rx} {ry} 0 0 1 -{rx} {ry}h{}a{rx} {ry} 0 0 1 -{rx} -{ry}v{}a{rx} {ry} 0 0 1 {rx} -{ry}z", x + rx, y, w - 2.0 * rx, h - 2.0 * ry, -(w - 2.0 * rx), -(h - 2.0 * ry))) } else { Some(format!("M{x} {y}h{w}v{h}h{}z", -w)) } }
        "circle" | "ellipse" => { let (x, y) = (f("cx"), f("cy")); let (rx, ry) = if t == "circle" { (f("r"), f("r")) } else { (f("rx"), f("ry")) }; if rx > 0.0 { Some(format!("M{} {y}a{rx} {ry} 0 1 0 {} 0a{rx} {ry} 0 1 0 {} 0z", x - rx, 2.0 * rx, -2.0 * rx)) } else { None } }
        "line" => Some(format!("M{} {}L{} {}", f("x1"), f("y1"), f("x2"), f("y2"))),
        "polygon" | "polyline" => d.attr(n, "points").map(|p| { let v = numbers(p); let mut o = String::new(); for (i, c) in v.chunks_exact(2).enumerate() { o += &format!("{}{} {}", if i == 0 { "M" } else { "L" }, c[0], c[1]); } if t == "polygon" { o.push('z'); } o }),
        "use" => {
            if let Some(id) = d.attr(n, "href").or(d.attr(n, "xlink:href")).and_then(|h| h.strip_prefix('#')) {
                if let Some(r) = d.descendants(0).into_iter().find(|&x| matches!(&d.node(x).data, Data::Element { id: i, .. } if &**i == id)) { let m = mul(m, [1.0, 0.0, 0.0, 1.0, f("x"), f("y")]); if d.tag(r) == "symbol" { for &c in d.children(r) { walk(d, c, st, m, a, Some(s), out, depth + 1, budget); } } else { walk(d, r, st, m, a, Some(s), out, depth + 1, budget); } }
            }
            return;
        }
        _ => { for &c in d.children(n) { walk(d, c, st, m, a, over, out, depth + 1, budget); } return; }
    };
    let Some(p) = path else { return };
    if p.is_empty() || p.len() > 2_000_000 { return; }
    let mut fill = paint(d, d.attr(n, "fill"), s, s.fill).or(s.fill);
    if let (Some(o), None) = (over, d.attr(n, "fill")) { if fill == Some(BLACK) { fill = o.fill; } }
    let stroke = paint(d, d.attr(n, "stroke"), s, s.stroke).or(s.stroke);
    let ev = d.attr(n, "fill-rule").map(|r| r == "evenodd").unwrap_or(false);
    out.push(Shape { d: p.into(), m, fill: if t == "line" { None } else { fill }, stroke, sw: s.stroke_w, evenodd: ev, alpha: a });
}
