//! Кирпичики интерфейса: пружины, «перетекающая» подсветка кнопок, иконки, поле ввода.
use crate::gfx::*;
use crate::paint::R;
use crate::style::Color;
use crate::svg::mul;
use crate::text::FontKey;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc, OnceLock};

/// Цвета двух тем: тёмной и светлой. ink — краска для знаков и полупрозрачных плашек.
static LIGHT: AtomicBool = AtomicBool::new(false);
pub fn set_light(on: bool) { LIGHT.store(on, Relaxed); }
pub fn light() -> bool { LIGHT.load(Relaxed) }
macro_rules! theme { ($($n:ident $d:literal $l:literal;)*) => { $(pub fn $n() -> Color { if light() { $l } else { $d } })* } }
theme! { bg 0x0a0b0fff 0xf4f5f8ff; field 0x171920ff 0xffffffff; pop 0x14161cff 0xffffffff; fg 0xeceef4ff 0x1b1d24ff; dim 0x9096a5ff 0x5d6372ff; faint 0x5c6170ff 0x8c92a0ff; ink 0xffffffff 0x0e1015ff; active 0x1d2029ff 0xffffffff; card 0x15171eff 0xffffffff; tile 0x1a1d25ff 0xffffffff; warn 0xff9d8aff 0xb3321cff; }

fn id(k: &impl Hash) -> u64 { let mut h = std::collections::hash_map::DefaultHasher::new(); k.hash(&mut h); h.finish() }
struct An { x: f32, v: f32, used: u64 }
struct Glide { r: [An; 4], a: f32, used: u64 }

/// Состояние анимаций. moving показывает, нужен ли следующий кадр: в покое кадры не рисуются.
pub struct Ui { an: HashMap<u64, An>, gl: HashMap<u64, Glide>, pub dt: f32, pub moving: bool, pub mouse: (f32, f32), n: u64 }
impl Default for Ui { fn default() -> Self { Self::new() } }
impl Ui {
    pub fn new() -> Ui { Ui { an: HashMap::new(), gl: HashMap::new(), dt: 0.0, moving: false, mouse: (-9e3, -9e3), n: 0 } }
    pub fn start(&mut self, dt: f32, mouse: (f32, f32)) {
        self.dt = dt.min(0.034); self.mouse = mouse; self.moving = false; self.n += 1;
        if self.n % 512 == 0 { let n = self.n; self.an.retain(|_, a| n - a.used < 256); self.gl.retain(|_, a| n - a.used < 256); }
    }
    /// Плавное приближение от from к target; speed — в обратных секундах
    pub fn from(&mut self, k: impl Hash, from: f32, target: f32, speed: f32) -> f32 {
        let (dt, n) = (self.dt, self.n);
        let a = self.an.entry(id(&k)).or_insert(An { x: from, v: 0.0, used: n });
        if n - a.used > 2 { a.x = from; }
        a.used = n;
        a.x += (target - a.x) * (1.0 - (-dt * speed).exp());
        if (a.x - target).abs() < 0.004 { a.x = target; } else { self.moving = true; }
        a.x
    }
    pub fn to(&mut self, k: impl Hash, target: f32, speed: f32) -> f32 { self.from(k, 0.0, target, speed) }
    pub fn on(&mut self, k: impl Hash, on: bool) -> f32 { self.to(k, on as u8 as f32, if on { 16.0 } else { 9.0 }) }
    fn spring(a: &mut An, to: f32, k: f32, c: f32, dt: f32) -> bool {
        for _ in 0..4 { let h = dt / 4.0; a.v += ((to - a.x) * k - a.v * c) * h; a.x += a.v * h; }
        if (a.x - to).abs() < 0.05 && a.v.abs() < 2.0 { a.x = to; a.v = 0.0; false } else { true }
    }
    /// Положение на пружине; первый раз сразу встаёт на место
    pub fn pos(&mut self, k: impl Hash, to: f32) -> f32 {
        let (dt, n) = (self.dt, self.n);
        let a = self.an.entry(id(&k)).or_insert(An { x: to, v: 0.0, used: n });
        if n - a.used > 2 { a.x = to; a.v = 0.0; }
        a.used = n;
        if Self::spring(a, to, 520.0, 40.0, dt) { self.moving = true; }
        a.x
    }
    pub fn set(&mut self, k: impl Hash, v: f32) { let n = self.n; self.an.insert(id(&k), An { x: v, v: 0.0, used: n }); }

    /// Подсветка группы кнопок: одна плашка перетекает к кнопке под курсором, внутри за курсором идёт мягкий свет.
    pub fn glide(&mut self, g: &Gfx, group: impl Hash, to: Option<R>, rad: f32, press: bool, c: Color, al: f32) {
        let (dt, n, (mx, my)) = (self.dt, self.n, self.mouse);
        let e = self.gl.entry(id(&group)).or_insert_with(|| Glide { r: std::array::from_fn(|_| An { x: 0.0, v: 0.0, used: n }), a: 0.0, used: n });
        if n - e.used > 2 { e.a = 0.0; }
        e.used = n;
        if let Some(t) = to {
            let t = if press { t.inset(1.5) } else { t };
            let q = [t.x, t.y, t.x + t.w, t.y + t.h];
            if e.a < 0.02 { let z = t.inset(t.h.min(t.w) * 0.16); for (a, v) in e.r.iter_mut().zip([z.x, z.y, z.x + z.w, z.y + z.h]) { a.x = v; a.v = 0.0; } }
            // Передний край едет быстрее заднего: плашка вытягивается по ходу движения
            let dx = q[0] - e.r[0].x;
            for i in 0..4 { let lead = match i { 0 => dx < 0.0, 2 => dx > 0.0, _ => true }; let (k, c) = if lead { (1500.0, 72.0) } else { (850.0, 56.0) }; if Self::spring(&mut e.r[i], q[i], k, c, dt) { self.moving = true; } }
        }
        let ta = if to.is_some() { 1.0 } else { 0.0 };
        e.a += (ta - e.a) * (1.0 - (-dt * if to.is_some() { 34.0 } else { 14.0 }).exp());
        if (e.a - ta).abs() < 0.006 { e.a = ta } else { self.moving = true; }
        if e.a <= 0.0 { return; }
        let r = R::new(e.r[0].x, e.r[1].x, (e.r[2].x - e.r[0].x).max(1.0), (e.r[3].x - e.r[1].x).max(1.0));
        let rad = rad.min(r.h / 2.0).min(r.w / 2.0);
        g.fill(r, rad, c, al * e.a * if press { 1.5 } else { 1.0 });
        if al < 0.5 {
            let q = (mx.clamp(r.x, r.x + r.w), my.clamp(r.y, r.y + r.h));
            let z = r.h.max(r.w * 0.5).clamp(26.0, 110.0);
            if let Some(b) = g.radial(q, (z, z), &[(0.0, ink() & 0xffffff00 | if light() { 0x12 } else { 0x2c }), (1.0, ink() & 0xffffff00)], e.a) { g.fill_with(r, rad, &b.into()); }
            if let Some(b) = g.radial(q, (z * 1.25, z * 1.25), &[(0.0, ink() & 0xffffff00 | if light() { 0x38 } else { 0x70 }), (1.0, ink() & 0xffffff00 | 0x12)], e.a) { g.stroke_with(r, rad, 1.0, &b.into()); }
        }
    }
}

// ---------- Иконки 24x24 ----------
macro_rules! icons { ($($n:ident = $d:expr;)*) => { #[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)] pub enum Ic { $($n),* } fn ic(i: Ic) -> &'static Arc<str> { static S: OnceLock<Vec<Arc<str>>> = OnceLock::new(); &S.get_or_init(|| vec![$($d.into()),*])[i as usize] } } }
icons! {
    Back = "M19 12H5M11 6L5 12L11 18"; Fwd = "M5 12H19M13 6L19 12L13 18";
    Reload = "M19.5 12a7.5 7.5 0 1 1 -2.3 -5.4M19.6 3.6V8H15.2"; Stop = "M6.5 6.5L17.5 17.5M17.5 6.5L6.5 17.5";
    Home = "M4 11L12 4L20 11M6.2 9.4V19.5H17.8V9.4M10 19.5V14H14V19.5";
    Globe = "M12 3.5a8.5 8.5 0 1 0 0 17a8.5 8.5 0 1 0 0 -17ZM3.5 12H20.5M12 3.5C9 6.5 8.4 9.4 8.4 12C8.4 14.6 9 17.5 12 20.5C15 17.5 15.6 14.6 15.6 12C15.6 9.4 15 6.5 12 3.5Z";
    Lock = "M6.5 11H17.5V19.5H6.5ZM8.6 11V8.2a3.4 3.4 0 0 1 6.8 0V11"; Unlock = "M6.5 11H17.5V19.5H6.5ZM8.6 11V7.6a3.4 3.4 0 0 1 6.6 -1.2";
    Star = "M12 4L14.5 9.1L20.1 9.9L16 13.8L17 19.4L12 16.7L7 19.4L8 13.8L3.9 9.9L9.5 9.1Z";
    Shield = "M12 3.5L19 6V11.5C19 16 16 19 12 20.6C8 19 5 16 5 11.5V6Z"; Check = "M8.6 11.8L11.2 14.4L15.6 9.6";
    Book = "M6.5 4.5H17.5V20L12 16L6.5 20Z"; Clock = "M12 4a8 8 0 1 0 0 16a8 8 0 1 0 0 -16ZM12 7.6V12L15 14";
    Menu = "M5 7.5H19M5 12H19M5 16.5H19"; Down = "M12 4.5V15M7.4 10.6L12 15.2L16.6 10.6M5.5 19.5H18.5";
    Plus = "M12 5.5V18.5M5.5 12H18.5"; Cross = "M7 7L17 17M17 7L7 17"; Min = "M6.5 12H17.5"; Max = "M7.5 7.5H16.5V16.5H7.5Z"; Restore = "M7 9.5H14.5V17H7ZM9.5 9.5V7H17V14.5H14.5";
    Find = "M10.5 4.5a6 6 0 1 0 0 12a6 6 0 1 0 0 -12ZM15 15L19.6 19.6"; Chevron = "M7.5 10L12 14.5L16.5 10"; ChevUp = "M7.5 14.5L12 10L16.5 14.5"; Go = "M5 12H18.5M13 6.5L18.5 12L13 17.5";
    Spark = "M12 4C12.6 9 15 11.4 20 12C15 12.6 12.6 15 12 20C11.4 15 9 12.6 4 12C9 11.4 11.4 9 12 4Z"; Moon = "M19 14.2A7.6 7.6 0 1 1 9.8 5A6.2 6.2 0 0 0 19 14.2Z"; Sun = "M12 8a4 4 0 1 0 0 8a4 4 0 1 0 0 -8ZM12 3.5V5M12 19V20.5M3.5 12H5M19 12H20.5M6 6L7 7M17 17L18 18M18 6L17 7M7 17L6 18";
    Pause = "M9 7V17M15 7V17"; Play = "M9 6.5L17.5 12L9 17.5Z"; Note = "M6 4.5H18V19.5H6ZM9 9H15M9 12.5H15M9 16H12.5"; Tune = "M5 8H13M17 8H19M15 5.8a2.2 2.2 0 1 0 0 4.4a2.2 2.2 0 1 0 0 -4.4ZM5 16H7M11 16H19M9 13.8a2.2 2.2 0 1 0 0 4.4a2.2 2.2 0 1 0 0 -4.4Z";
    Key = "M8 8.2a3.8 3.8 0 1 0 0 7.6a3.8 3.8 0 1 0 0 -7.6ZM11.8 12H20.5V15.2M16.6 12V14.4"; Bug = "M12 7.5C15 7.5 16.6 9.8 16.6 13C16.6 16.6 14.8 19.2 12 19.2C9.2 19.2 7.4 16.6 7.4 13C7.4 9.8 9 7.5 12 7.5ZM12 11.2V19M9.4 7.9A2.7 2.7 0 0 1 14.6 7.9M7.5 11.4L4.6 9.6M16.5 11.4L19.4 9.6M7.4 14.2H4M16.6 14.2H20M8.1 17L5.4 19M15.9 17L18.6 19";
    Gear = "M12 9a3 3 0 1 0 0 6a3 3 0 1 0 0 -6ZM12 3.8V6M12 18V20.2M3.8 12H6M18 12H20.2M6.2 6.2L7.8 7.8M16.2 16.2L17.8 17.8M17.8 6.2L16.2 7.8M7.8 16.2L6.2 17.8"; Copy = "M9 9H19V19H9ZM5 15V5H15"; Trash = "M5.5 7H18.5M9.5 7V4.8H14.5V7M7.2 7L8 19.5H16L16.8 7"; Folder = "M4 7V18.5H20V8.5H12L10 6H4Z";
    Tube = "M3.8 7.5C4 6.5 4.8 6 6 5.9C10 5.6 14 5.6 18 5.9C19.2 6 20 6.5 20.2 7.5C20.6 10.5 20.6 13.5 20.2 16.5C20 17.5 19.2 18 18 18.1C14 18.4 10 18.4 6 18.1C4.8 18 4 17.5 3.8 16.5C3.4 13.5 3.4 10.5 3.8 7.5ZM10 9L15 12L10 15Z"; Plane = "M20.5 4.5L3.5 11.2L9 13.3L11.2 19.5L14.2 15.6L18.2 18.4ZM9 13.3L16.5 8.2L11.2 14.2"; Git = "M9 19.5C5 20.7 5 17.5 3.5 17M15 21V17.6C15.1 16.6 14.7 15.9 14.2 15.4C17.2 15 20 14 20 9.6C20 8.4 19.6 7.3 18.8 6.5C19.1 5.6 19 4.6 18.6 3.6C18.6 3.6 17.5 3.3 15 5C13 4.5 11 4.5 9 5C6.5 3.3 5.4 3.6 5.4 3.6C5 4.6 4.9 5.6 5.2 6.5C4.4 7.3 4 8.4 4 9.6C4 14 6.8 15 9.8 15.4C9.3 15.9 8.9 16.6 9 17.6V21";
}
pub fn icon(g: &mut Gfx, i: Ic, cx: f32, cy: f32, size: f32, sw: f32, c: Color, a: f32) { icon_rot(g, i, cx, cy, size, sw, c, a, 0.0) }
pub fn icon_rot(g: &mut Gfx, i: Ic, cx: f32, cy: f32, size: f32, sw: f32, c: Color, a: f32, rot: f32) {
    let Some(p) = g.geom(ic(i), false) else { return };
    let (b, k) = (g.base, size / 24.0); let (s, q) = (rot.sin() * k, rot.cos() * k);
    g.set(mul(b, [q, s, -s, q, cx - 12.0 * q + 12.0 * s, cy - 12.0 * s - 12.0 * q]));
    g.stroke_path(&p, sw / k, c, a);
    g.set(b);
}
pub fn icon_fill(g: &mut Gfx, i: Ic, cx: f32, cy: f32, size: f32, c: Color, a: f32) {
    let Some(p) = g.geom(ic(i), false) else { return };
    let (b, k) = (g.base, size / 24.0); g.set(mul(b, [k, 0.0, 0.0, k, cx - 12.0 * k, cy - 12.0 * k])); g.fill_path(&p, c, a); g.set(b);
}
pub fn logo(g: &mut Gfx, cx: f32, cy: f32, h: f32, c: Color, a: f32) {
    static L: OnceLock<Arc<str>> = OnceLock::new();
    let Some(p) = g.geom(L.get_or_init(|| crate::art::LOGO.into()), false) else { return };
    let (b, k) = (g.base, h / 814.0); g.set(mul(b, [k, 0.0, 0.0, k, cx - 450.0 * k, cy - 439.0 * k])); g.fill_path(&p, c, a); g.set(b);
}
/// Название обычным текстом, h — высота прописных букв; возвращает ширину
pub fn wordmark(g: &mut Gfx, x: f32, y: f32, h: f32, c: Color, a: f32) -> f32 {
    let f = FontKey::new("Segoe UI", h / 0.7, 600); let mut px = x;
    for l in ["A", "S", "K", "A"] { let w = g.measure(l, &f).0; g.label(l, R::new(px, y - h, w + 1.0, h * 3.0), &f, c, a, Al::L); px += w + h * 0.16; }
    px - h * 0.16 - x
}
/// Мягкая тень под всплывающими элементами
pub fn shadow(g: &Gfx, r: R, rad: f32, a: f32) { for i in 1..15 { let d = i as f32 * 1.9; let k = 1.0 - i as f32 / 15.0; g.fill(R::new(r.x - d, r.y - d + 6.0, r.w + 2.0 * d, r.h + 2.0 * d), rad + d, 0x000000ff, if light() { 0.018 } else { 0.052 } * k * a); } }
pub fn popup(g: &Gfx, r: R, rad: f32, a: f32) { shadow(g, r, rad, a); g.fill(r, rad, pop(), a); g.stroke(r, rad, 1.0, ink(), 0.09 * a); }

// ---------- Поле ввода ----------
#[derive(Default, Clone)]
pub struct Edit { pub t: Vec<char>, pub caret: usize, pub sel: usize, sx: f32, undo: Vec<Vec<char>> }
impl Edit {
    pub fn text(&self) -> String { self.t.iter().collect() }
    pub fn set(&mut self, s: &str) { self.t = s.chars().collect(); self.caret = self.t.len(); self.sel = self.caret; self.sx = 0.0; self.undo.clear(); }
    pub fn all(&mut self) { self.sel = 0; self.caret = self.t.len(); }
    pub fn range(&self) -> (usize, usize) { (self.caret.min(self.sel), self.caret.max(self.sel)) }
    pub fn selected(&self) -> String { let (a, b) = self.range(); self.t[a..b].iter().collect() }
    fn keep(&mut self) { if self.undo.last() != Some(&self.t) { self.undo.push(self.t.clone()); if self.undo.len() > 60 { self.undo.remove(0); } } }
    pub fn insert(&mut self, s: &str) { self.keep(); let (a, b) = self.range(); let v: Vec<char> = s.chars().filter(|c| !c.is_control()).take(8192).collect(); let n = v.len(); self.t.splice(a..b, v); self.caret = a + n; self.sel = self.caret; }
    pub fn undo(&mut self) { if let Some(t) = self.undo.pop() { self.t = t; self.caret = self.t.len(); self.sel = self.caret; } }
    fn word(&self, mut i: usize, fwd: bool) -> usize { let w = |c: char| c.is_alphanumeric(); if fwd { while i < self.t.len() && !w(self.t[i]) { i += 1; } while i < self.t.len() && w(self.t[i]) { i += 1; } } else { while i > 0 && !w(self.t[i - 1]) { i -= 1; } while i > 0 && w(self.t[i - 1]) { i -= 1; } } i }
    pub fn mv(&mut self, fwd: bool, word: bool, shift: bool) {
        let (a, b) = self.range();
        if a != b && !shift { self.caret = if fwd { b } else { a }; } else { self.caret = if word { self.word(self.caret, fwd) } else if fwd { (self.caret + 1).min(self.t.len()) } else { self.caret.saturating_sub(1) }; }
        if !shift { self.sel = self.caret; }
    }
    pub fn edge(&mut self, end: bool, shift: bool) { self.caret = if end { self.t.len() } else { 0 }; if !shift { self.sel = self.caret; } }
    pub fn del(&mut self, fwd: bool, word: bool) { self.keep(); if self.caret == self.sel { self.caret = if word { self.word(self.caret, fwd) } else if fwd { (self.caret + 1).min(self.t.len()) } else { self.caret.saturating_sub(1) }; } let (a, b) = self.range(); self.t.drain(a..b); self.caret = a; self.sel = a; }
    pub fn pick_word(&mut self, i: usize) { let mut a = i.min(self.t.len()); let mut b = a; while a > 0 && self.t[a - 1].is_alphanumeric() { a -= 1; } while b < self.t.len() && self.t[b].is_alphanumeric() { b += 1; } self.sel = a; self.caret = b; }
    pub fn at(&self, g: &mut Gfx, k: &FontKey, r: R, x: f32) -> usize { g.hit_text(&self.text(), k, 0.0, x - r.x + self.sx) }
    pub fn draw(&mut self, g: &mut Gfx, k: &FontKey, r: R, hint: &str, focus: bool, caret: bool, a: f32) {
        let s = self.text();
        if s.is_empty() { g.label(hint, r, k, faint(), a, Al::L); }
        let cx = g.caret_x(&s, k, self.caret);
        if focus { if cx - self.sx > r.w - 2.0 { self.sx = cx - r.w + 2.0; } if cx < self.sx { self.sx = cx; } let w = g.measure(&s, k).0; self.sx = self.sx.min((w - r.w + 2.0).max(0.0)); } else { self.sx = 0.0; }
        g.clip(r);
        let (p, q) = self.range();
        if focus && p != q { let (x0, x1) = (g.caret_x(&s, k, p), g.caret_x(&s, k, q)); let h = k.px() * 1.5; g.fill(R::new(r.x + x0 - self.sx, r.y + (r.h - h) / 2.0, x1 - x0, h), 4.0, ink(), 0.22 * a); }
        if !s.is_empty() { let h = g.measure(&s, k).1; if let Some(l) = g.layout(&s, k, 0.0) { g.draw_layout(&l, r.x - self.sx, r.y + (r.h - h) / 2.0, fg(), a); } }
        if focus && caret { let h = k.px() * 1.3; g.fill(R::new((r.x + cx - self.sx).min(r.x + r.w - 1.5), r.y + (r.h - h) / 2.0, 1.5, h), 0.0, ink(), a); }
        g.unclip();
    }
}
