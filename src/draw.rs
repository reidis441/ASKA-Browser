//! Отрисовка окна. Кадр строится целиком и только тогда, когда что-то изменилось или движется.
use crate::app::*;
use aska::{download::State, gfx::*, net, paint::*, store::*, text::FontKey, pass::Rule, ui::*, url::*};
use std::sync::{atomic::Ordering::Relaxed, OnceLock};
use std::time::Instant;

pub const STRIP: f32 = 44.0;
pub const TOP: f32 = 94.0;
pub const TABX: f32 = 52.0;
pub const ROWS: usize = 16;
struct Fonts { ui: FontKey, small: FontKey, bold: FontKey, addr: FontKey, search: FontKey, clock: FontKey, date: FontKey, tile: FontKey, big: FontKey }
fn f() -> &'static Fonts { static F: OnceLock<Fonts> = OnceLock::new(); F.get_or_init(|| { let k = |s, w| FontKey::new("Segoe UI", s, w); Fonts { ui: k(13.0, 400), small: k(12.0, 400), bold: k(13.0, 600), addr: k(14.0, 400), search: k(16.0, 400), clock: FontKey::new("Segoe UI Light", 46.0, 300), date: k(14.0, 400), tile: k(12.5, 400), big: k(20.0, 600) } }) }
/// Дорожка и длина ползунка прокрутки
pub fn bar(v: R, content: f32) -> (R, f32) { let t = R::new(v.x + v.w - 14.0, v.y + 3.0, 14.0, v.h - 6.0); (t, (t.h * v.h / content.max(1.0)).clamp(36.0, t.h)) }
fn ease(t: f32) -> f32 { 1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3) }

struct Home { art: R, cx: f32, cw: f32, y: f32, mark: f32, search: R }

impl App {
    pub fn tab_w(&self) -> f32 { ((self.w - TABX - 44.0 - self.right_w()) / self.tabs.len() as f32).clamp(44.0, 226.0) }
    fn right_w(&self) -> f32 { 138.0 + 110.0 + 150.0 }
    fn addr_box(&self) -> R { let l = 168.0; R::new(l, STRIP + 6.0, (self.w - l - 212.0).max(120.0), 37.0) }
    fn home(&self) -> Home {
        let v = self.view();
        let wide = v.w >= 780.0;
        let aw = if wide { (v.w * 0.54).min(v.h * 1.25) } else { v.w };
        let (x0, w) = if wide { (aw * 0.96, v.w - aw * 0.96) } else { (0.0, v.w) };
        let cw = (w - 56.0).clamp(260.0, 600.0); let cx = x0 + w / 2.0 - if wide { 10.0 } else { 0.0 };
        let mark = (cw * 0.145).clamp(40.0, 84.0);
        let total = mark + 44.0 + 56.0 + if self.cfg.tiles { 30.0 + 92.0 } else { 0.0 };
        let y = v.y + ((v.h - total) / 2.0).max(24.0);
        let up = if self.cfg.glass > 0 || self.cfg.hide { v.y } else { 0.0 }; let (aw, cx) = if self.cfg.wall == 2 { (v.w, v.w / 2.0) } else { (aw, cx) };
        Home { art: R::new(0.0, v.y - up, aw, v.h + up), cx, cw, y, mark, search: R::new(cx - cw / 2.0, y + mark + 44.0, cw, 56.0) }
    }
    fn find_box(&self) -> R { let w = 380f32.min(self.w - 40.0); R::new(self.w - w - 24.0, self.low() + 12.0, w, 46.0) }
    fn dlg_box(&self) -> R { let w = 420f32.min(self.w - 40.0); R::new((self.w - w) / 2.0, (self.hh - 196.0) / 2.0, w, 196.0) }
    pub fn field_font(&self, x: Field) -> FontKey { if x == Field::Home { f().search.clone() } else { f().addr.clone() } }
    pub fn field_rect(&self, x: Field) -> R {
        match x {
            Field::Addr => { let a = self.addr_box(); R::new(a.x + 42.0, a.y, a.w - 116.0, a.h) }
            Field::Home => { let s = self.home().search; R::new(s.x + 82.0, s.y, s.w - 82.0 - 62.0, s.h) }
            Field::Find => { let b = self.find_box(); R::new(b.x + 18.0, b.y, b.w - 200.0, b.h) }
            Field::Dlg => { let b = self.dlg_box(); R::new(b.x + 40.0, b.y + 74.0, b.w - 80.0, 42.0) }
        }
    }
    fn hot(&mut self, h: Hot, r: R) { self.hots.push((h, R { y: r.y + self.slide, ..r })); }
    /// Нижний край видимой части верхней панели
    fn low(&self) -> f32 { if self.full { 0.0 } else if self.cfg.hide { TOP * self.bar } else { TOP } }
    /// Нужна ли сейчас спрятанная панель: курсор рядом с верхним краем или быстро летит к нему, набирают адрес, открыто меню или тащат вкладку
    pub fn bar_want(&self) -> bool {
        let (x, y) = self.mouse; let zone = if self.bar > 0.01 { TOP + 10.0 } else if self.held { 4.0 } else if self.rush { 90.0 } else { 28.0 };
        !self.cfg.hide || (x >= -1.0 && y >= -1.0 && y < zone) || self.focus == Some(Field::Addr) || (self.menu.is_some() && self.bar > 0.5) || matches!(self.drag, Drag::Tab(..))
    }
    fn bar_step(&mut self, dt: f32, now: Instant) {
        if !self.cfg.hide { self.bar = 1.0; return; }
        let want = self.bar_want(); if want { self.peek = self.peek.max(now + std::time::Duration::from_millis(280)); }
        let to = (want || now < self.peek) as u8 as f32; if to == 1.0 && !want { self.ui.moving = true; }
        self.bar += (to - self.bar) * (1.0 - (-dt * 17.0).exp()); if (self.bar - to).abs() < 0.004 { self.bar = to; } else { self.ui.moving = true; }
    }
    fn caret(&self) -> bool { let e = self.blink.elapsed().as_millis(); self.active && (e >= 14_000 || e % 1060 < 530) }

    pub fn frame(&mut self) {
        if self.iconic || self.w < 2.0 || self.hh < 2.0 { return; }
        let now = Instant::now(); let dt = (now - self.last).as_secs_f32().min(0.05); self.last = now; self.dirty = false;
        let _p = aska::perf("окно"); self.ui.start(dt, self.mouse); self.bar_step(dt, now);
        // Плавная прокрутка
        // Первый кадр после покоя не прыгает, а пока страница едет, рисуем с частотой монитора
        { let sd = if self.anim { dt } else { dt.min(0.010) }; let go = self.tabs[self.cur].sy != self.tabs[self.cur].to; self.g.interval = if go { 1 } else { (self.hz / 100.0).floor().clamp(1.0, 4.0) as u32 };
          let t = &mut self.tabs[self.cur]; if t.sy != t.to { t.sy += (t.to - t.sy) * (1.0 - (-sd * 17.0).exp()); if (t.sy - t.to).abs() < 0.4 { t.sy = t.to; } else { self.ui.moving = true; } } if (t.sent - t.sy).abs() >= 1.0 || t.sy == t.to && t.sent != t.sy { t.sent = t.sy; if let Some(e) = &t.eng { e.send(aska::engine::Cmd::Scroll(t.sy)); } let end = t.sy == t.to; let m = self.mouse; if end { self.hover_page(m); } else { self.under(m); } } }
        let v = self.view(); let start = self.tab().start();
        if start {
            if self.cfg.art && self.active { let (mx, my) = self.mouse; let look = if mx < -100.0 { (0.0, 0.0) } else { ((mx / self.w - 0.27) * 1.7, (my / self.hh - 0.45) * 1.8) }; self.art.step(dt, look); }
            let own = self.cfg.wall > 0 && self.art.own(&wall());
            if !own { let r = self.home().art; self.art.render(&self.g, r, bg()); }
        }
        self.g.begin(); self.g.clear(bg());
        self.hots.clear();
        self.hot(Hot::Page, v);
        if start { self.draw_home(); } else { self.draw_page(v); }
        if !self.full { self.draw_top(); }
        if self.find { self.draw_find(); }
        if !self.full { self.draw_hint(); self.draw_ask(); }
        self.draw_status(v); self.draw_sugg(); self.draw_menu(); self.draw_dlg(); self.draw_toast();
        // Появление окна
        let a = self.born.elapsed().as_secs_f32() / 0.28; if a < 1.0 { let r = R::new(0.0, 0.0, self.w, self.hh); self.g.fill(r, 0.0, bg(), 1.0 - ease(a)); self.ui.moving = true; }
        let ok = self.g.end(true).is_ok(); if !ok { self.revive(); } if let Some(t) = self.since.take() { aska::meter("окно", t.elapsed().as_secs_f32() * 1e3); }
        self.anim = self.ui.moving;
        for (i, w, h) in std::mem::take(&mut self.g.want) { if let Some(f) = &i.far { (f.0)(w, h); continue; } net::spawn(move || { let p = i.decode(w, h); post(Msg::Pix(i.id, p)); }); }
        // После перестройки под курсором могла оказаться другая кнопка
        let m = self.mouse; if let Some(h) = self.hots.iter().rev().find(|h| h.1.has(m.0, m.1)).map(|h| h.0).or(Some(Hot::None)) { if h != self.hover && matches!(self.drag, Drag::None) { self.hover = h; self.dirty = true; self.hover_page(m); } }
        let n = self.tab().name(); let n = if n.is_empty() || start { "ASKA".to_string() } else { format!("{n} — ASKA") }; if n != self.title { self.title = n.clone(); self.acts.push(WinAct::Title(n)); }
    }

    /// Круглая кнопка-иконка; подсветку рисует группа
    fn btn(&mut self, h: Hot, r: R, i: Ic, on: bool, size: f32) {
        self.hot(h, r);
        let e = self.ui.on((h, "h"), on && self.hover == h); let p = self.ui.to((h, "p"), (on && self.press == h && self.hover == h) as u8 as f32, 26.0);
        let c = if !on { faint() } else { dim() };
        let s = size * (1.0 + 0.07 * e - 0.15 * p);
        let (dx, rot) = match h { Hot::Back => (-2.0 * e, 0.0), Hot::Fwd => (2.0 * e, 0.0), Hot::Reload => (0.0, 0.7 * e), Hot::Gear => (0.0, 0.6 * e), Hot::NewTab => (0.0, std::f32::consts::FRAC_PI_2 * e), _ => (0.0, 0.0) };
        let (cx, cy) = (r.x + r.w / 2.0 + dx, r.y + r.h / 2.0);
        icon_rot(&mut self.g, i, cx, cy, s, 1.6, c, if on { 1.0 } else { 0.55 }, rot);
        if e > 0.0 { icon_rot(&mut self.g, i, cx, cy, s, 1.6, if h == Hot::Close { 0xffffffff } else { ink() }, e, rot); }
    }
    fn glide(&mut self, group: &'static str, l: &[(Hot, R)], rad: f32, al: f32) {
        let t = if self.menu.is_none() || matches!(self.hover, Hot::Item(_)) { l.iter().find(|x| x.0 == self.hover) } else { self.menu.as_ref().and_then(|m| l.iter().find(|x| x.0 == m.owner)) };
        let p = t.is_some_and(|t| t.0 == self.press); self.ui.glide(&self.g, group, t.map(|t| t.1), rad, p, ink(), al);
    }

    // ---------- Верх окна ----------
    fn draw_top(&mut self) {
        if self.bar <= 0.0 { return; }
        // На стекле кнопки подстраиваются под страницу: на светлой они тёмные, на тёмной светлые
        let old = light(); let lv = self.cfg.glass as usize;
        if lv > 0 && !self.tab().start() { if let Some(l) = &self.tab().list { set_light((l.bg >> 24) + (l.bg >> 16 & 255) + (l.bg >> 8 & 255) >= 380); } }
        let root = self.g.base; let r = R::new(0.0, 0.0, self.w, TOP); self.slide = -TOP * (1.0 - self.bar);
        self.g.set(aska::svg::mul(root, [1.0, 0.0, 0.0, 1.0, 0.0, self.slide]));
        self.hot(Hot::None, r);
        let ok = lv > 0 && self.g.glass(r, [0.0, 26.0, 16.0, 7.0][lv], bg(), [1.0, 0.78, 0.48, 0.20][lv]); if !ok { self.g.fill(r, 0.0, bg(), 1.0); }
        if self.cfg.hide { if let Some(b) = self.g.linear((0.0, TOP), (0.0, TOP + 16.0), &[(0.0, 0x00000048), (1.0, 0x00000000)], 1.0) { self.g.fill_with(R::new(0.0, TOP, self.w, 16.0), 0.0, &b.into()); } }
        self.clear = ok; self.draw_bar(); self.draw_strip(); self.clear = false;
        self.slide = 0.0; self.g.set(root); set_light(old);
    }
    fn draw_strip(&mut self) {
        let w = self.w;
        logo(&mut self.g, 26.0, STRIP / 2.0 + 1.0, 19.0, ink(), if self.active { 1.0 } else { 0.6 });
        let tw = self.tab_w(); let n = self.tabs.len();
        let (mut act, mut hov) = (R::default(), None);
        let mut rects = vec![];
        for i in 0..n {
            let id = self.tabs[i].id;
            let ww = self.ui.pos(("tw", id), tw); let mut x = self.ui.pos(("tx", id), TABX + i as f32 * tw);
            if let Drag::Tab(d, off, true) = self.drag { if d == id { x = (self.mouse.0 - off).clamp(TABX, TABX + tw * n as f32); self.ui.set(("tx", id), x); } }
            let r = R::new(x, 6.0, (ww - 4.0).max(2.0), STRIP - 11.0); rects.push(r);
            if i == self.cur { act = r; } else if matches!(self.hover, Hot::Tab(t) | Hot::TabX(t) if t == id) { hov = Some(r); }
        }
        self.ui.glide(&self.g, "tabs", hov, 12.0, false, ink(), 0.055);
        let g = &self.g; let al = if self.clear { 0.55 } else { 1.0 }; if matches!(self.drag, Drag::Tab(_, _, true)) { g.fill(act, 12.0, active(), al); } else { self.ui.glide(g, "act", Some(act), 12.0, false, active(), al); }
        g.stroke(act, 12.0, 1.0, ink(), 0.07); if self.clear { g.gloss(act, 12.0, 0.55); }
        let cur = self.cur;
        for i in (0..n).filter(|&i| i != cur).chain([cur]) {
            let r = rects[i]; let t = &self.tabs[i]; let (id, name, load, x) = (t.id, t.name(), t.loading, t.shown().clone()); let cur = i == cur;
            // Вкладка нажимается до самой кромки окна: курсор, упёртый в край экрана, должен попадать в неё
            self.hot(Hot::Tab(id), R::new(r.x, 0.0, r.w + 4.0, STRIP - 5.0));
            let over = matches!(self.hover, Hot::Tab(t) | Hot::TabX(t) if t == id); let e = self.ui.on(("te", id), over || cur);
            self.g.clip(r);
            let (cx, cy) = (if r.w < 60.0 { r.x + r.w / 2.0 } else { r.x + 19.0 }, r.y + r.h / 2.0);
            if load { let t = self.tabs[i].t0.elapsed().as_secs_f32().min(LONG); self.spinner(cx, cy, 7.0, t); } else { self.site_icon(&x, cx, cy, 16.0, 0.6 + 0.4 * e); }
            let wide = r.w >= 84.0;
            if r.w >= 60.0 { let q = R::new(r.x + 35.0, r.y, r.w - 35.0 - if wide { 32.0 } else { 6.0 }, r.h); self.g.label(&name, q, &f().ui, if cur { fg() } else { dim() }, 0.7 + 0.3 * e, Al::L); }
            self.g.unclip();
            if wide && (e > 0.01) { let c = R::new(r.x + r.w - 28.0, r.y + (r.h - 22.0) / 2.0, 22.0, 22.0); self.hot(Hot::TabX(id), c); let h = self.ui.on(("tc", id), self.hover == Hot::TabX(id)); self.g.fill(c, 11.0, ink(), 0.13 * h); icon_rot(&mut self.g, Ic::Cross, c.x + 11.0, c.y + 11.0, 15.0, 1.5, fg(), e * (0.55 + 0.45 * h), std::f32::consts::FRAC_PI_2 * h); }
        }
        let end = self.ui.pos("plus", TABX + tw * n as f32 + 2.0);
        // Правый край: версия, значки, кнопки окна
        let bx = w - 138.0;
        let z = [(Hot::Min, Ic::Min), (Hot::Max, if self.zoomed { Ic::Restore } else { Ic::Max }), (Hot::Close, Ic::Cross)].iter().enumerate().map(|(i, b)| (b.0, R::new(bx + i as f32 * 46.0, 0.0, 46.0, STRIP - 8.0), b.1)).collect::<Vec<_>>();
        let small = [(Hot::Bugs, R::new(bx - 108.0, 6.0, 32.0, 32.0)), (Hot::Theme, R::new(bx - 74.0, 6.0, 32.0, 32.0)), (Hot::Gear, R::new(bx - 40.0, 6.0, 32.0, 32.0))];
        let plus = (Hot::NewTab, R::new(end, 6.0, 33.0, 33.0));
        let red = self.ui.on("red", self.hover == Hot::Close);
        self.glide("top", &[plus, small[0], small[1], small[2]], 11.0, 0.09);
        self.glide("win", &[(z[0].0, z[0].1), (z[1].0, z[1].1)], 8.0, 0.09);
        self.g.fill(z[2].1, 0.0, 0xe0394aff, red);
        for (h, r) in [plus].iter().chain(&small) { self.hot(*h, R::new(r.x, 0.0, r.w, r.y + r.h)); }
        self.btn(plus.0, plus.1, Ic::Plus, true, 18.0);
        let ic = if self.cfg.dark { Ic::Moon } else { Ic::Sun }; self.btn(small[0].0, small[0].1, Ic::Bug, true, 18.0); self.btn(small[1].0, small[1].1, ic, true, 17.0); self.btn(small[2].0, small[2].1, Ic::Gear, true, 17.0);
        for b in &z { self.btn(b.0, b.1, b.2, true, 17.0); }
        let (txt, hot) = match &self.up { UpSt::Found(r) => (format!("Обновить до {}", r.version), true), UpSt::Loading(a, b) => (format!("{}%", a * 100 / (*b).max(1)), false), UpSt::Ready(_) => ("Перезапустить".into(), true), _ => (net::VERSION.to_string(), false) };
        let k = if hot { &f().bold } else { &f().small }; let pw = self.g.measure(&txt, k).0 + 36.0; let pw = self.ui.pos("verw", pw);
        let r = R::new(bx - 118.0 - pw, 10.0, pw, 25.0);
        if r.x > end + 40.0 {
            self.hot(Hot::Ver, r); let h = self.ui.on("ver", self.hover == Hot::Ver); let q = self.ui.to("verh", hot as u8 as f32, 8.0);
            self.g.fill(r, 12.5, ink(), 0.05 + 0.06 * h + 0.86 * q); self.g.stroke(r, 12.5, 1.0, ink(), 0.10 + 0.12 * h);
            let c = if hot { bg() } else { dim() }; icon_rot(&mut self.g, Ic::Spark, r.x + 15.0, r.y + 12.5, 13.0, 1.3, c, 1.0, h * 1.57); self.g.label(&txt, R::new(r.x + 25.0, r.y, r.w, r.h), k, c, 1.0, Al::L);
        }
    }
    fn spinner(&mut self, x: f32, y: f32, r: f32, t: f32) { let a = t * 6.0; let (s, c) = a.sin_cos(); let (s2, c2) = (a + 4.2).sin_cos(); if let Some(p) = self.g.path(false, |p| { p.mv(x + c * r, y + s * r); p.arc(r, r, 0.0, true, true, x + c2 * r, y + s2 * r); }) { self.g.stroke_path(&p, 1.8, fg(), 0.9); } }
    fn site_icon(&mut self, x: &Url, cx: f32, cy: f32, s: f32, a: f32) {
        if x.scheme == "aska" { let i = match x.host.as_str() { "downloads" => Ic::Down, "history" => Ic::Clock, "bookmarks" => Ic::Book, "notes" => Ic::Note, "settings" => Ic::Gear, "passwords" => Ic::Key, "bugs" => Ic::Bug, _ => Ic::Spark }; icon(&mut self.g, i, cx, cy, s, 1.4, fg(), a); return; }
        if let Some(Some(i)) = self.favs.get(&x.host).cloned() { self.g.image(&i, R::new(cx - s / 2.0, cy - s / 2.0, s, s), s * 0.18); return; }
        let h = x.display_host(); let c = h.trim_start_matches("www.").chars().next().unwrap_or('•').to_uppercase().to_string();
        self.g.circle(cx, cy, s / 2.0 + 0.5, ink(), 0.13 * a); let k = FontKey::new("Segoe UI", s * 0.62, 600); self.g.label(&c, R::new(cx - s, cy - s, s * 2.0, s * 2.0), &k, fg(), a, Al::C);
    }
    fn draw_bar(&mut self) {
        let w = self.w; let y = STRIP + 6.0;
        let t = self.tab(); let (back, fwd, load, web, blocked, zoom) = (t.at > 0, t.at + 1 < t.hist.len(), t.loading, t.url.is_web(), t.blocked, t.zoom); let shown = t.shown().clone(); let bad = t.err.is_some(); let starred = web && self.st.marked(&t.url);
        let b = |x: f32| R::new(x, y, 37.0, 37.0);
        let l = [(Hot::Back, b(10.0)), (Hot::Fwd, b(48.0)), (Hot::Reload, b(86.0)), (Hot::Home, b(124.0))];
        let rx = w - 208.0;
        let r = [(Hot::Shield, b(rx + 4.0)), (Hot::Dl, b(rx + 42.0)), (Hot::Marks, b(rx + 90.0)), (Hot::Hist, b(rx + 128.0)), (Hot::Menu, b(rx + 166.0))];
        // Недоступные стрелки не подсвечиваются
        let lit: Vec<_> = l.iter().copied().filter(|x| match x.0 { Hot::Back => back, Hot::Fwd => fwd, _ => true }).collect();
        self.glide("nav", &lit, 12.0, 0.085); self.glide("tools", &r, 12.0, 0.085);
        self.btn(l[0].0, l[0].1, Ic::Back, back, 20.0); self.btn(l[1].0, l[1].1, Ic::Fwd, fwd, 20.0); self.btn(l[2].0, l[2].1, if load { Ic::Stop } else { Ic::Reload }, true, 19.0); self.btn(l[3].0, l[3].1, Ic::Home, true, 20.0);
        self.btn(r[0].0, r[0].1, Ic::Shield, true, 20.0);
        let c = (r[0].1.x + 18.5, r[0].1.y + 18.5);
        if !self.cfg.block { self.g.line(c.0 - 8.0, c.1 + 8.0, c.0 + 8.0, c.1 - 8.0, 1.8, dim(), 1.0); } else if blocked == 0 { icon(&mut self.g, Ic::Check, c.0, c.1, 20.0, 1.6, dim(), 1.0); }
        if blocked > 0 && self.cfg.block { let s = if blocked > 99 { "99+".into() } else { blocked.to_string() }; let k = FontKey::new("Segoe UI", 10.0, 600); let bw = self.g.measure(&s, &k).0 + 9.0; let q = R::new(c.0 + 1.0, c.1 - 15.0, bw.max(15.0), 15.0); self.g.fill(q.inset(-1.5), 9.0, bg(), 1.0); self.g.fill(q, 7.5, ink(), 1.0); self.g.label(&s, q, &k, bg(), 1.0, Al::C); }
        // Загрузки: кольцо прогресса вокруг стрелки
        self.btn(r[1].0, r[1].1, Ic::Down, true, 19.0);
        let (mut got, mut tot, mut n) = (0u64, 0u64, 0); for d in self.dl.list.lock().unwrap().iter() { if matches!(d.state(), State::Active | State::Waiting) { n += 1; got += d.got(); tot += d.total.load(Relaxed); } }
        if n > 0 { let (x, y) = (r[1].1.x + 18.5, r[1].1.y + 18.5); let p = self.ui.to("dlp", if tot > 0 { got as f32 / tot as f32 } else { 0.25 }, 5.0).clamp(0.02, 0.999); if let Some(q) = self.g.path(false, |q| { let a = p * std::f32::consts::TAU; q.mv(x, y - 16.0); q.arc(16.0, 16.0, 0.0, p > 0.5, true, x + a.sin() * 16.0, y - a.cos() * 16.0); }) { self.g.circle(x, y, 0.0, ink(), 0.0); self.g.stroke_path(&q, 2.0, ink(), 0.95); } }
        self.g.line(rx + 84.5, y + 9.0, rx + 84.5, y + 28.0, 1.0, ink(), 0.10);
        self.btn(r[2].0, r[2].1, Ic::Book, true, 19.0); self.btn(r[3].0, r[3].1, Ic::Clock, true, 19.0); self.btn(r[4].0, r[4].1, Ic::Menu, true, 20.0);
        // Адресная строка
        let a = self.addr_box(); let foc = self.focus == Some(Field::Addr);
        self.hot(Hot::Addr, a);
        let e = self.ui.on("addr", foc); let h = self.ui.on("addrh", self.hover == Hot::Addr || foc);
        self.g.fill(a, 18.5, field(), if self.clear && !foc { 0.50 } else { 1.0 }); if self.clear { self.g.gloss(a, 18.5, 0.55); } self.g.fill(a, 18.5, ink(), 0.025 * h); self.g.stroke(a, 18.5, 1.0, ink(), 0.06 + 0.08 * h);
        if e > 0.0 { self.g.stroke(a.inset(-3.0), 21.5, 3.0, ink(), 0.10 * e); self.g.stroke(a, 18.5, 1.2, ink(), 0.55 * e); }
        let ic = if shown.scheme == "aska" || foc { Ic::Globe } else if shown.scheme == "http" || bad { Ic::Unlock } else { Ic::Lock };
        icon(&mut self.g, ic, a.x + 22.0, a.y + 18.5, 17.0, 1.5, dim(), 1.0);
        let q = self.field_rect(Field::Addr); let cr = self.caret();
        if foc { let k = f().addr.clone(); self.ed[0].draw(&mut self.g, &k, q, "Поиск или адрес сайта", true, cr, 1.0); }
        else { let s = self.addr_text(); if s.is_empty() { self.g.label("Поиск или адрес сайта", q, &f().addr, faint(), 1.0, Al::L); } else if shown.is_web() {
            // Имя сайта ярче остального: так заметнее подделка
            let host = shown.display_host(); let site = shown.site(); let site = Url::parse(&format!("https://{site}/")).map(|u| u.display_host()).unwrap_or(site); let pre = host.strip_suffix(&site).unwrap_or("").to_string(); let site = if pre.is_empty() { host.clone() } else { site };
            let plain = s.split_once("://").map(|p| p.1).unwrap_or(&s); let tail = plain.find('/').map(|i| plain[i..].trim_end_matches('/').to_string()).unwrap_or_default(); let port = shown.port.map(|p| format!(":{p}")).unwrap_or_default();
            let mut x = q.x; let k = &f().addr;
            if shown.scheme == "http" { x += self.g.label("Не защищено  ", q, k, warn(), 1.0, Al::L); }
            for (t, c) in [(pre, dim()), (site, fg()), (port + &tail, dim())] { if t.is_empty() { continue; } x += self.g.label(&t, R::new(x, q.y, (q.x + q.w - x).max(0.0), q.h), k, c, 1.0, Al::L); }
        } else { self.g.label(&s, q, &f().addr, dim(), 1.0, Al::L); } }
        if (zoom - 1.0).abs() > 0.01 && !foc { let s = format!("{:.0}%", zoom * 100.0); self.g.label(&s, R::new(a.x + a.w - 114.0, a.y, 42.0, a.h), &f().small, dim(), 1.0, Al::R); }
        if web { let s = R::new(a.x + a.w - 36.0, a.y + 4.0, 29.0, 29.0); self.hot(Hot::Star, s); let h = self.ui.on("star", self.hover == Hot::Star); let on = self.ui.to("staron", starred as u8 as f32, 12.0); self.g.fill(s, 14.5, ink(), 0.09 * h); let (x, y) = (s.x + 14.5, s.y + 14.5); let z = 17.0 * (1.0 + 0.10 * h + 0.35 * on * (1.0 - on)); if on > 0.0 { icon_fill(&mut self.g, Ic::Star, x, y, z, ink(), on); } icon(&mut self.g, Ic::Star, x, y, z, 1.4, if starred { ink() } else { dim() }, 1.0); }
        let pw = self.pw_site(self.cur).filter(|_| web && self.cfg.passwords && !foc);
        if let Some(s) = pw { let n = self.vault.of(&s).len(); if n > 0 || self.tab().here || self.vault.rule(&s) != Rule::default() { let q = R::new(a.x + a.w - 68.0, a.y + 4.0, 29.0, 29.0); self.hot(Hot::Key, q); let h = self.ui.on("key", self.hover == Hot::Key); self.g.fill(q, 14.5, ink(), 0.09 * h); icon(&mut self.g, Ic::Key, q.x + 14.5, q.y + 14.5, 17.0, 1.5, if n > 0 { fg() } else { dim() }, 1.0); } }
        self.g.line(0.0, TOP - 0.5, w, TOP - 0.5, 1.0, ink(), 0.055);
        // Полоса загрузки: бежит и замедляется к концу
        let la = self.ui.to("load", load as u8 as f32, if load { 14.0 } else { 5.0 });
        if la > 0.0 { let p = if load { 1.0 - (-self.tab().t0.elapsed().as_secs_f32() * 0.55).exp() * 0.92 } else { 1.0 }; let p = self.ui.from("loadp", 0.0, p.min(0.96 + 0.04 * !load as u8 as f32), 7.0); let x = w * p; if let Some(b) = self.g.linear((0.0, 0.0), (x, 0.0), &[(0.0, ink() & 0xffffff00 | 0x10), (0.7, ink() & 0xffffff00 | 0xa0), (1.0, ink())], la) { self.g.fill_with(R::new(0.0, TOP - 2.0, x, 2.0), 0.0, &b.into()); } }
    }

    // ---------- Страница ----------
    fn draw_page(&mut self, v: R) {
        let t = &self.tabs[self.cur]; let z = t.zoom; let (sy, sel, stale) = (t.sy, t.sel, t.stale); let Some(l) = t.list.clone() else { self.g.fill(v, 0.0, bg(), 1.0); return };
        let root = self.g.base; let vz = R::new(v.x / z, v.y / z, v.w / z, v.h / z);
        self.g.set(aska::svg::mul(root, [z, 0.0, 0.0, z, 0.0, 0.0]));
        let caret = t.focus && self.caret();
        self.g.lift = if self.cfg.glass > 0 && !self.cfg.hide && !self.full { TOP / z } else { 0.0 }; self.g.list(&l, vz, sy, caret); self.g.lift = 0.0;
        self.g.clip(vz);
        let dark = { let c = l.bg; ((c >> 24) + (c >> 16 & 255) + (c >> 8 & 255)) < 380 };
        let mut mark = |a: Spot, b: Spot, c: u32, al: f32| { let (a, b) = if a <= b { (a, b) } else { (b, a) }; for i in a.0..=b.0.min(l.items.len().saturating_sub(1)) { let it = &l.items[i]; let Item::Text { r, text, font, .. } = &it.it else { continue }; let y = vz.y + r.y - l.off(it.layer, sy); if y > vz.y + vz.h || y + r.h < vz.y { continue; } let x0 = if i == a.0 { self.g.caret_x(text, font, a.1) } else { 0.0 }; let x1 = if i == b.0 { self.g.caret_x(text, font, b.1) } else { r.w }; if x1 > x0 { self.g.fill(R::new(vz.x + r.x + x0, y, x1 - x0, r.h), 3.0, c, al); } } };
        if let Some((a, b)) = sel { mark(a, b, if dark { 0x9fb8ffff } else { 0x3b6cffff }, 0.32); }
        for (i, h) in self.fhits.iter().enumerate() { mark(h.0, h.1, if i == self.fcur { 0xff9a2eff } else { 0xffe14dff }, if i == self.fcur { 0.55 } else { 0.38 }); }
        // Подсветка ссылки под курсором перетекает так же, как у кнопок
        let mut lr = 7.0; let link = if stale || self.menu.is_some() || self.hover != Hot::Page { None } else { self.phit.and_then(|i| l.hits.get(i)).filter(|h| matches!(h.kind, HitKind::Link(_)) || (matches!(h.kind, HitKind::Node(_)) && !h.edit)).map(|h| l.hits.iter().find(|x| x.kind == h.kind && x.layer == h.layer && x.r.x <= h.r.x + 1.0 && x.r.y <= h.r.y + 1.0 && x.r.x + x.r.w >= h.r.x + h.r.w - 1.0 && x.r.y + x.r.h >= h.r.y + h.r.h - 1.0 && x.r.h < 160.0).unwrap_or(h)).filter(|h| {
            // Поверх меню и окон, которые частично закрыли ссылку, не светим
            let y = h.r.y - l.off(h.layer, sy); let from = l.hits.iter().position(|x| std::ptr::eq(x, *h)).unwrap_or(0); !l.hits[from + 1..].iter().any(|x| x.kind == HitKind::Cover && x.r.x < h.r.x + h.r.w && x.r.x + x.r.w > h.r.x && { let q = x.r.y - l.off(x.layer, sy); q < y + h.r.h && q + x.r.h > y } && l.clips.get(x.clip as usize).is_none_or(|c| c.0.w > 0.0 && c.0.h > 0.0))
        }).map(|h| {
            // У кнопки со своим фоном подсветка повторяет её форму
            let near = |r: &R| (r.x - h.r.x).abs() + (r.y - h.r.y).abs() + (r.w - h.r.w).abs() + (r.h - h.r.h).abs() < 2.0; let own = l.items.iter().find_map(|i| match &i.it { Item::Rect { r, rad, .. } | Item::Gradient { r, rad, .. } | Item::Border { r, rad, .. } if near(r) => Some(rad[0].min(r.w / 2.0).min(r.h / 2.0)), _ => None });
            let (a, b) = if own.is_some() { (0.0, 0.0) } else { (4.0, 2.0) }; lr = own.unwrap_or(7.0); let y = h.r.y - l.off(h.layer, sy); R::new(vz.x + h.r.x - a, vz.y + y - b, h.r.w + 2.0 * a, h.r.h + 2.0 * b) }) };
        self.ui.glide(&self.g, "links", link.filter(|r| r.h < 160.0), lr, self.press == Hot::Page, if dark { 0xffffffff } else { 0x2b4bffff }, 0.075);
        self.g.unclip(); self.g.set(root);
        // Полоса прокрутки
        let ch = l.h * z;
        if ch > v.h + 1.0 {
            let (tr, th) = bar(v, ch); self.hot(Hot::Bar, tr);
            let on = self.ui.on("bar", self.hover == Hot::Bar || matches!(self.drag, Drag::Bar(_)));
            let y = tr.y + sy / (l.h - vz.h).max(1.0) * (tr.h - th); let bw = 5.0 + 4.0 * on;
            self.g.fill(R::new(tr.x + tr.w - 3.0 - bw, y, bw, th), bw / 2.0, if dark { 0xffffffff } else { 0x000000ff }, 0.26 + 0.24 * on);
        }
    }
    fn draw_home(&mut self) {
        let h = self.home(); let v = self.view(); let t = self.art.t;
        let id = self.tab().id;
        // Звёзды на тёмной стороне
        for i in 0..if light() { 0 } else { 54u32 } { let q = |k: u32| { let mut x = (i * 7 + k + 11).wrapping_mul(0x9E3779B1); x ^= x >> 15; x = x.wrapping_mul(0x85EBCA77); x ^= x >> 13; (x & 0xffff) as f32 / 65535.0 }; let x = v.w * (0.44 + 0.56 * q(1)); let y = v.y + v.h * q(2); self.g.circle(x, y, 0.5 + q(3) * 0.9, ink(), (0.12 + 0.42 * (0.5 + 0.5 * (t * (0.4 + q(4)) + q(5) * 6.3).sin())) * ((x / v.w - 0.44) * 4.0).min(1.0)); }
        let c = t % 13.0; if t > 4.0 && c < 1.1 && !light() { let s = c / 1.1; let n = (t / 13.0) as u32 as f32; let x = v.w * (0.95 - 0.1 * (n % 3.0)) - s * 300.0; let y = v.y + 30.0 + (n % 4.0) * 26.0 + s * 130.0; if let Some(b) = self.g.linear((x, y), (x + 120.0, y - 52.0), &[(0.0, ink()), (1.0, 0xffffff00)], (s * std::f32::consts::PI).sin() * 0.8) { let b: windows::Win32::Graphics::Direct2D::ID2D1Brush = b.into(); unsafe { self.g.dc.DrawLine(pt(x, y), pt(x + 120.0, y - 52.0), &b, 1.6, None); } } }
        if self.cfg.wall > 0 && self.art.has() { self.art.draw_own(&mut self.g, h.art, self.cfg.wall == 2, bg()); } else { self.art.draw(&mut self.g, h.art); }
        if v.w < 780.0 { self.g.fill(v, 0.0, bg(), 0.62); }
        // Элементы появляются друг за другом
        let mut inn = |k: u32| self.ui.from(("in", id, k), 0.0, 1.0, 7.0 - k as f32 * 0.9);
        let (a0, a1, a2, a3) = (inn(0), inn(1), inn(2), inn(3));
        if self.cfg.clock { let l = local_time(now()); let r = R::new(v.w - 340.0, v.y + 18.0, 304.0, 56.0); self.g.label(&format!("{:02}:{:02}", l.4, l.5), r, &f().clock, fg(), a3, Al::R); self.g.label(&date(now()), R::new(r.x, r.y + 56.0, r.w, 22.0), &f().date, if self.cfg.wall == 2 { fg() } else { dim() }, a3, Al::R); }
        let mw = wordmark(&mut self.g, 0.0, 0.0, h.mark, ink(), 0.0); wordmark(&mut self.g, h.cx - mw / 2.0, h.y + 14.0 * (1.0 - a0), h.mark, ink(), a0);
        // Поиск
        let mut s = h.search; s.y += 14.0 * (1.0 - a1); let foc = self.focus == Some(Field::Home);
        self.hot(Hot::Search, s);
        let e = self.ui.on("hs", foc); let hv = self.ui.on("hsh", foc || matches!(self.hover, Hot::Search | Hot::Engine | Hot::Go));
        if e > 0.0 { self.g.stroke(s.inset(-4.0), 32.0, 4.0, ink(), 0.09 * e); }
        self.g.fill(s, 28.0, card(), 0.94 * a1); self.g.stroke(s, 28.0, 1.0, ink(), (0.13 + 0.12 * hv + 0.35 * e) * a1);
        let en = R::new(s.x + 8.0, s.y + 8.0, 62.0, 40.0); self.hot(Hot::Engine, en); self.glide("eng", &[(Hot::Engine, en)], 20.0, 0.08);
        icon(&mut self.g, Ic::Find, en.x + 22.0, en.y + 20.0, 20.0, 1.7, fg(), a1); let op = self.menu.as_ref().is_some_and(|m| m.owner == Hot::Engine); let ro = self.ui.to("engr", op as u8 as f32, 14.0); icon_rot(&mut self.g, Ic::Chevron, en.x + 46.0, en.y + 20.0, 15.0, 1.7, dim(), a1, ro * std::f32::consts::PI);
        let mut q = self.field_rect(Field::Home); q.y = s.y; let cr = self.caret(); let hint = format!("Искать в {} или ввести адрес", ["DuckDuckGo", "Brave Search", "Bing", "Википедии"][self.cfg.engine]); let k = f().search.clone(); self.ed[1].draw(&mut self.g, &k, q, &hint, foc, cr, a1);
        let go = R::new(s.x + s.w - 49.0, s.y + 7.0, 42.0, 42.0); self.hot(Hot::Go, go); let gh = self.ui.on("go", self.hover == Hot::Go); let gp = self.ui.to("gop", (self.press == Hot::Go) as u8 as f32, 26.0); let rr = 21.0 * (1.0 + 0.06 * gh - 0.10 * gp); self.g.circle(go.x + 21.0, go.y + 21.0, rr + 5.0 * gh, ink(), 0.14 * gh * a1); self.g.circle(go.x + 21.0, go.y + 21.0, rr, ink(), a1); icon(&mut self.g, Ic::Go, go.x + 21.0 + 2.0 * gh, go.y + 21.0, 20.0, 2.0, bg(), a1);
        // Плитки
        if self.cfg.tiles {
            let n = self.st.tiles.len() + 1; let per = ((h.cw / 92.0) as usize).max(3); let tw = (h.cw / (n.min(per).max(5)) as f32).min(118.0); let y0 = s.y + s.h + 30.0;
            let mut l = vec![];
            for i in 0..n { let (cx, row) = (i % per, i / per); let inrow = per.min(n - row * per); let y = y0 + row as f32 * 98.0; if y + 92.0 > v.y + v.h - 60.0 { break; } let r = R::new(h.cx - inrow as f32 * tw / 2.0 + cx as f32 * tw + 4.0, y + 14.0 * (1.0 - a2), tw - 8.0, 90.0); l.push((if i + 1 == n { Hot::TileAdd } else { Hot::Tile(i) }, r)); }
            self.glide("tiles", &l, 20.0, 0.075);
            for (hh, r) in l {
                self.hot(hh, r); let e = self.ui.on((hh, "t"), self.hover == hh); let p = self.ui.to((hh, "tp"), (self.press == hh) as u8 as f32, 26.0);
                let (cx, cy) = (r.x + r.w / 2.0, r.y + 34.0 - 3.0 * e); let z = 1.0 + 0.05 * e - 0.08 * p; let q = R::new(cx - 23.0 * z, cy - 23.0 * z, 46.0 * z, 46.0 * z);
                self.g.fill(q, 15.0, tile(), a2); self.g.stroke(q, 15.0, 1.0, ink(), (0.08 + 0.16 * e) * a2);
                let name = if let Hot::Tile(i) = hh { let t = self.st.tiles[i].clone(); let x = Url::parse(&t.url).unwrap_or_default(); let ic = match x.site().as_str() { "youtube.com" => Some(Ic::Tube), "telegram.org" => Some(Ic::Plane), "vk.com" => None, "github.com" => Some(Ic::Git), _ => None }; if let Some(i) = ic { icon(&mut self.g, i, cx, cy, 23.0 * z, 1.6, fg(), a2); } else if x.site() == "vk.com" { self.g.label("VK", q, &f().bold, fg(), a2, Al::C); } else { self.site_icon(&x, cx, cy, 24.0 * z, a2); } t.title } else { icon_rot(&mut self.g, Ic::Plus, cx, cy, 21.0 * z, 1.7, dim(), a2, e * 1.57); "Добавить".into() };
                self.g.label(&name, R::new(r.x + 3.0, r.y + 62.0, r.w - 6.0, 20.0), &f().tile, if e > 0.5 || self.cfg.wall == 2 { fg() } else { dim() }, a2, Al::C);
            }
        }
        // Нижний ряд
        let by = v.y + v.h - 58.0; let p = (Hot::Pause, R::new(22.0, by, 38.0, 38.0));
        let tw = 122.0; let tn = (Hot::Tune, R::new(v.w - 22.0 - tw, by, tw, 38.0)); let nt = (Hot::NotesB, R::new(tn.1.x - 46.0, by, 38.0, 38.0)); let mk = (Hot::MarksB, R::new(nt.1.x - 46.0, by, 38.0, 38.0));
        for r in [p.1, tn.1, nt.1, mk.1] { self.g.fill(r, 19.0, card(), 0.78 * a3); self.g.stroke(r, 19.0, 1.0, ink(), 0.10 * a3); }
        self.glide("pause", &[p], 19.0, 0.10); self.glide("low", &[mk, nt, tn], 19.0, 0.09);
        let pi = if self.cfg.art { Ic::Pause } else { Ic::Play }; self.btn(p.0, p.1, pi, true, 18.0); self.btn(mk.0, mk.1, Ic::Book, true, 18.0); self.btn(nt.0, nt.1, Ic::Note, true, 18.0);
        self.hot(tn.0, tn.1); let e = self.ui.on("tune", self.hover == Hot::Tune); icon(&mut self.g, Ic::Tune, tn.1.x + 23.0, tn.1.y + 19.0, 18.0, 1.6, if e > 0.5 { fg() } else { dim() }, a3); self.g.label("Настроить", R::new(tn.1.x + 38.0, tn.1.y, 80.0, 38.0), &f().ui, if e > 0.5 { fg() } else { dim() }, a3, Al::L);
    }

    // ---------- Всплывающее ----------
    fn draw_status(&mut self, v: R) {
        let s = if self.hover == Hot::Page && self.menu.is_none() { self.link().filter(|l| l.scheme != "aska").map(|l| l.display()) } else { None };
        let a = self.ui.on("status", s.is_some()); if let Some(s) = &s { self.typed_status(s); }
        if a > 0.0 { let s = self.status(); let w = (self.g.measure(&s, &f().small).0 + 26.0).min(v.w * 0.6); let r = R::new(10.0, v.y + v.h - 36.0 + 6.0 * (1.0 - a), w, 26.0); self.g.fill(r, 13.0, pop(), 0.96 * a); self.g.stroke(r, 13.0, 1.0, ink(), 0.10 * a); self.g.label(&s, R::new(r.x + 13.0, r.y, r.w - 24.0, r.h), &f().small, dim(), a, Al::L); }
    }
    fn typed_status(&mut self, s: &str) { STATUS.with(|x| if *x.borrow() != s { *x.borrow_mut() = s.to_string() }) }
    fn status(&self) -> String { STATUS.with(|x| x.borrow().clone()) }
    fn draw_sugg(&mut self) {
        let fl = match self.focus { Some(x @ (Field::Addr | Field::Home)) if !self.typed.trim().is_empty() && (!self.sugg.is_empty() || x == Field::Addr || x == Field::Home) && self.menu.is_none() && self.ed[x as usize].t.len() + self.sugg.len() > 0 => x, _ => return };
        if self.ed[fl as usize].text().is_empty() || (self.sugg.is_empty() && self.spick.is_none()) { return; }
        let a = if fl == Field::Addr { self.addr_box() } else { self.home().search };
        let n = self.sugg.len() + 1; let e = self.ui.from("sugg", 0.0, 1.0, 18.0);
        let r = R::new(a.x, a.y + a.h + 7.0 - 6.0 * (1.0 - e), a.w, n as f32 * 40.0 + 12.0);
        popup(&self.g, r, 20.0, e); self.hot(Hot::Shade, r);
        let row = |i: usize| R::new(r.x + 6.0, r.y + 6.0 + i as f32 * 40.0, r.w - 12.0, 40.0);
        let pk = self.spick.unwrap_or(0); self.ui.glide(&self.g, "sg", Some(row(pk)), 14.0, false, ink(), 0.08);
        for i in 0..n {
            let q = row(i); self.hot(Hot::Sugg(i), q); let cy = q.y + 20.0;
            if i == 0 { let s = self.typed.clone(); let web = from_user_input(&s).is_some(); icon(&mut self.g, if web { Ic::Globe } else { Ic::Find }, q.x + 21.0, cy, 17.0, 1.5, dim(), e); let w = self.g.label(&s, R::new(q.x + 42.0, q.y, q.w - 200.0, 40.0), &f().addr, fg(), e, Al::L); self.g.label(if web { "Открыть сайт" } else { ENGINES[self.cfg.engine].0 }, R::new(q.x + 54.0 + w, q.y, 140.0, 40.0), &f().small, faint(), e, Al::L); }
            else { let (x, t, mk) = self.sugg[i - 1].clone(); let x = Url::parse(&x).unwrap_or_default(); if mk { icon_fill(&mut self.g, Ic::Star, q.x + 21.0, cy, 16.0, dim(), e); } else { self.site_icon(&x, q.x + 21.0, cy, 16.0, e); } let d = x.display(); let t = if t.is_empty() { d.clone() } else { t }; let w = self.g.label(&t, R::new(q.x + 42.0, q.y, (q.w - 60.0) * 0.6, 40.0), &f().addr, fg(), e, Al::L); self.g.label(&d, R::new(q.x + 54.0 + w, q.y, (q.w - 72.0 - w).max(0.0), 40.0), &f().small, faint(), e, Al::L); }
        }
    }
    fn draw_menu(&mut self) {
        let Some(m) = &self.menu else { return };
        let vis = m.items.len().min(ROWS).min(((self.hh - 40.0) / 34.0) as usize).max(1); let skip = m.skip.min(m.items.len() - vis);
        let seps = m.items[skip..skip + vis].iter().skip(1).filter(|i| i.sep).count() as f32; let h = vis as f32 * 34.0 + seps * 9.0 + 12.0;
        let mut x = if m.right { m.x - m.w } else { m.x }; let mut y = if m.up { m.y - h } else { m.y };
        x = x.clamp(8.0, (self.w - m.w - 8.0).max(8.0)); if y + h > self.hh - 8.0 { y = (self.hh - h - 8.0).max(8.0); }
        let a = ease(m.t.elapsed().as_secs_f32() / 0.16); if a < 1.0 { self.ui.moving = true; }
        let r = R::new(x, y + if m.up { 8.0 } else { -8.0 } * (1.0 - a), m.w, h); let key = m.key;
        let rows: Vec<(String, &'static str, Option<bool>, bool)> = m.items[skip..skip + vis].iter().map(|i| (i.t.clone(), i.k, i.on, i.sep)).collect(); let (tot, w) = (m.items.len(), m.w);
        self.hot(Hot::Shade, R::new(-10.0, -10.0, self.w + 20.0, self.hh + 20.0));
        popup(&self.g, r, 16.0, a);
        let mut l = vec![]; let mut cy = r.y + 6.0;
        for (i, it) in rows.iter().enumerate() { if i > 0 && it.3 { self.g.line(r.x + 16.0, cy + 4.5, r.x + w - 16.0, cy + 4.5, 1.0, ink(), 0.08 * a); cy += 9.0; } l.push((Hot::Item(skip + i), R::new(r.x + 6.0, cy, w - 12.0, 34.0))); cy += 34.0; }
        for q in &l { self.hot(q.0, q.1); }
        let t = l.iter().find(|q| if key < tot { q.0 == Hot::Item(key) } else { q.0 == self.hover }).copied(); self.ui.glide(&self.g, "menu", t.map(|t| t.1), 11.0, t.is_some_and(|t| t.0 == self.press), ink(), 0.085);
        let any = rows.iter().any(|i| i.2.is_some());
        for (q, it) in l.iter().zip(&rows) { let on = t.is_some_and(|t| t.0 == q.0); let e = self.ui.on((q.0, "mi"), on); let ind = if any { 24.0 } else { 0.0 }; if it.2 == Some(true) { icon(&mut self.g, Ic::Check, q.1.x + 18.0, q.1.y + 17.0, 20.0, 1.8, fg(), a); } let tx = q.1.x + 14.0 + ind + 2.0 * e; self.g.label(&it.0, R::new(tx, q.1.y, q.1.w - 28.0 - ind, 34.0), &f().addr, fg(), (0.86 + 0.14 * e) * a, Al::L); if !it.1.is_empty() { self.g.label(it.1, R::new(q.1.x, q.1.y, q.1.w - 14.0, 34.0), &f().small, faint(), a, Al::R); } }
        if tot > vis { let th = (h - 24.0) * vis as f32 / tot as f32; self.g.fill(R::new(r.x + w - 5.0, r.y + 12.0 + (h - 24.0 - th) * skip as f32 / (tot - vis) as f32, 3.0, th), 1.5, ink(), 0.25 * a); }
    }
    fn draw_find(&mut self) {
        let e = self.ui.from("find", 0.0, 1.0, 16.0); let mut b = self.find_box(); b.y -= 12.0 * (1.0 - e);
        popup(&self.g, b, 23.0, e); self.hot(Hot::Dlg, b); self.hot(Hot::Find, R::new(b.x, b.y, b.w - 176.0, b.h));
        let q = self.field_rect(Field::Find); let cr = self.caret(); let foc = self.focus == Some(Field::Find); let k = f().addr.clone(); self.ed[2].draw(&mut self.g, &k, R { y: b.y, ..q }, "Найти на странице", foc, cr, e);
        let s = if self.ed[2].t.is_empty() { String::new() } else if self.fhits.is_empty() { "нет".into() } else { format!("{} из {}", self.fcur + 1, self.fhits.len()) }; self.g.label(&s, R::new(b.x + b.w - 200.0, b.y, 80.0, b.h), &f().small, dim(), e, Al::R);
        let l = [(Hot::FindPrev, R::new(b.x + b.w - 112.0, b.y + 7.0, 32.0, 32.0)), (Hot::FindNext, R::new(b.x + b.w - 78.0, b.y + 7.0, 32.0, 32.0)), (Hot::FindX, R::new(b.x + b.w - 42.0, b.y + 7.0, 32.0, 32.0))]; self.glide("fnd", &l, 16.0, 0.09);
        for (q, i) in l.iter().zip([Ic::ChevUp, Ic::Chevron, Ic::Cross]) { self.btn(q.0, q.1, i, true, 18.0); }
    }
    /// Сохранённые входы под полем с курсором
    fn draw_hint(&mut self) {
        let l = self.hints(); if l.is_empty() { return; } let v = self.view(); let t = self.tab(); let z = t.zoom;
        let Some(h) = t.list.as_ref().and_then(|p| p.hits.iter().rev().find(|h| h.edit && matches!(h.kind, HitKind::Node(n) if Some(n) == t.field)).map(|h| R::new(h.r.x * z, v.y + (h.r.y - p.off(h.layer, t.sy)) * z, h.r.w * z, h.r.h * z))) else { return };
        if h.y + h.h < v.y || h.y > v.y + v.h { return; } let pick = t.pick;
        let w = h.w.clamp(250.0, 420.0); let hh = l.len() as f32 * 46.0 + 48.0; let y = if h.y + h.h + hh + 12.0 > v.y + v.h && h.y - hh > v.y { h.y - hh - 6.0 } else { h.y + h.h + 6.0 };
        let e = self.ui.from("hint", 0.0, 1.0, 18.0); let r = R::new(h.x.clamp(8.0, (self.w - w - 8.0).max(8.0)), y - 6.0 * (1.0 - e), w, hh); popup(&self.g, r, 16.0, e); self.hot(Hot::AskBox, r);
        let mut q: Vec<(Hot, R)> = (0..l.len()).map(|i| (Hot::Hint(i), R::new(r.x + 6.0, r.y + 6.0 + i as f32 * 46.0, w - 12.0, 46.0))).collect(); q.push((Hot::Hint(usize::MAX), R::new(r.x + 6.0, r.y + hh - 38.0, w - 12.0, 32.0)));
        for x in &q { self.hot(x.0, x.1); } let on = pick.map(Hot::Hint).unwrap_or(self.hover); let to = q.iter().find(|x| x.0 == on).map(|x| x.1); self.ui.glide(&self.g, "hints", to, 11.0, false, ink(), 0.085);
        for (x, p) in q.iter().zip(&l) { let c = x.1; self.g.circle(c.x + 23.0, c.y + 23.0, 15.0, ink(), 0.08 * e); icon(&mut self.g, Ic::Key, c.x + 23.0, c.y + 23.0, 16.0, 1.5, fg(), e); let n = if p.user.is_empty() { "Без имени" } else { &p.user }; self.g.label(n, R::new(c.x + 48.0, c.y + 4.0, c.w - 58.0, 20.0), &f().addr, fg(), e, Al::L); self.g.label("••••••••", R::new(c.x + 48.0, c.y + 23.0, c.w - 58.0, 18.0), &f().small, dim(), e, Al::L); }
        self.g.line(r.x + 16.0, r.y + hh - 41.0, r.x + w - 16.0, r.y + hh - 41.0, 1.0, ink(), 0.08 * e); self.g.label("Все пароли", R::new(r.x + 20.0, r.y + hh - 38.0, w - 40.0, 32.0), &f().ui, dim(), e, Al::L);
    }
    /// Вопрос «сохранить пароль?»
    fn draw_ask(&mut self) {
        let Some(a) = self.tab().ask.clone() else { return }; let id = self.tab().id; let e = self.ui.from(("ask", id), 0.0, 1.0, 14.0);
        let w = 372f32.min(self.w - 24.0); let b = R::new(self.w - w - 14.0, self.low() + 10.0 - 12.0 * (1.0 - e), w, 176.0); popup(&self.g, b, 20.0, e); self.hot(Hot::AskBox, b);
        icon(&mut self.g, Ic::Key, b.x + 32.0, b.y + 32.0, 21.0, 1.6, fg(), e); self.g.label(if a.change { "Обновить пароль?" } else { "Сохранить пароль?" }, R::new(b.x + 54.0, b.y + 18.0, w - 100.0, 28.0), &FontKey::new("Segoe UI", 16.0, 600), fg(), e, Al::L);
        let host = Url::parse(&a.site).map(|u| u.display_host()).unwrap_or_default(); let q = R::new(b.x + 18.0, b.y + 56.0, w - 36.0, 52.0); self.g.fill(q, 13.0, field(), e);
        self.g.label(&host, R::new(q.x + 14.0, q.y + 6.0, q.w - 28.0, 20.0), &f().small, dim(), e, Al::L); self.g.label(&format!("{}   ••••••••", if a.user.is_empty() { "Без имени" } else { &a.user }), R::new(q.x + 14.0, q.y + 24.0, q.w - 28.0, 22.0), &f().addr, fg(), e, Al::L);
        let y = b.y + 122.0; let l = [(Hot::AskNever, R::new(b.x + 16.0, y, 86.0, 36.0), "Никогда"), (Hot::AskNo, R::new(b.x + w - 18.0 - 116.0 - 104.0, y, 96.0, 36.0), "Не сейчас"), (Hot::AskYes, R::new(b.x + w - 18.0 - 116.0, y, 116.0, 36.0), if a.change { "Обновить" } else { "Сохранить" })];
        self.glide("askb", &[(l[0].0, l[0].1), (l[1].0, l[1].1)], 18.0, 0.09); for (h, r, t) in l { self.hot(h, r); let o = self.ui.on((h, "ask"), self.hover == h); if h == Hot::AskYes { self.g.fill(r.inset(-3.0 * o), 21.0, ink(), 0.14 * o * e); self.g.fill(r, 18.0, ink(), e); self.g.label(t, r, &f().bold, bg(), e, Al::C); } else { self.g.label(t, r, &f().ui, if o > 0.5 { fg() } else { dim() }, e, Al::C); } }
    }
    fn draw_dlg(&mut self) {
        let Some(t) = self.dlg else { return }; let a = ease(t.elapsed().as_secs_f32() / 0.2); if a < 1.0 { self.ui.moving = true; }
        let all = R::new(0.0, 0.0, self.w, self.hh); self.g.fill(all, 0.0, 0x000000ff, 0.5 * a); self.hot(Hot::Shade, all);
        let mut b = self.dlg_box(); b.y += 10.0 * (1.0 - a); popup(&self.g, b, 24.0, a); self.hot(Hot::Dlg, b);
        self.g.label("Новая плитка", R::new(b.x + 26.0, b.y + 22.0, b.w, 30.0), &f().big, fg(), a, Al::L);
        let q = R::new(b.x + 24.0, b.y + 74.0, b.w - 48.0, 42.0); self.hot(Hot::DlgField, q); self.g.fill(q, 21.0, field(), a); self.g.stroke(q, 21.0, 1.0, ink(), 0.4 * a);
        let r = self.field_rect(Field::Dlg); let cr = self.caret(); let k = f().addr.clone(); let foc = self.focus == Some(Field::Dlg); self.ed[3].draw(&mut self.g, &k, R { y: q.y, ..r }, "Адрес сайта", foc, cr, a);
        let o = R::new(b.x + b.w - 24.0 - 118.0, b.y + 136.0, 118.0, 38.0); self.hot(Hot::DlgOk, o); let h = self.ui.on("dok", self.hover == Hot::DlgOk); self.g.fill(o.inset(-3.0 * h), 22.0, ink(), 0.14 * h * a); self.g.fill(o, 19.0, ink(), a); self.g.label("Добавить", o, &f().bold, bg(), a, Al::C);
    }
    fn draw_toast(&mut self) {
        let Some((s, t)) = self.toast.clone() else { return }; let e = t.elapsed().as_secs_f32();
        if e > 3.6 { self.toast = None; return; }
        let a = ease(e / 0.22) * (1.0 - ease((e - 3.3) / 0.3)); if e < 0.24 || e > 3.28 { self.ui.moving = true; }
        let w = (self.g.measure(&s, &f().addr).0 + 44.0).min(self.w - 40.0); let r = R::new((self.w - w) / 2.0, self.hh - 74.0 + 18.0 * (1.0 - a), w, 42.0);
        popup(&self.g, r, 21.0, a); self.g.label(&s, R::new(r.x + 22.0, r.y, r.w - 40.0, r.h), &f().addr, fg(), a, Al::L);
    }
}
thread_local!(static STATUS: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) });
