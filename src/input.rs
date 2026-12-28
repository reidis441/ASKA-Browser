//! Мышь, клавиатура, меню, выделение, поиск по странице.
use crate::app::*;
use crate::draw::STRIP;
use aska::{engine::{Cmd, Key, Mouse}, paint::*, store::*, ui::*, url::*};
use std::time::Instant;
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::System::{DataExchange::*, Memory::*};
use windows::Win32::UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*};

pub fn clip_set(h: HWND, s: &str) { unsafe { if OpenClipboard(h).is_err() { return; } let _ = EmptyClipboard(); let v: Vec<u16> = s.replace("\r\n", "\n").replace('\n', "\r\n").encode_utf16().chain([0]).collect(); if let Ok(m) = GlobalAlloc(GMEM_MOVEABLE, v.len() * 2) { let p = GlobalLock(m) as *mut u16; if !p.is_null() { std::ptr::copy_nonoverlapping(v.as_ptr(), p, v.len()); let _ = GlobalUnlock(m); let _ = SetClipboardData(13, HANDLE(m.0)); } } let _ = CloseClipboard(); } }
/// То же для пароля: журнал буфера обмена и облако Windows его не запоминают. Возвращает номер содержимого.
pub fn clip_secret(h: HWND, s: &str) -> u32 {
    clip_set(h, s);
    unsafe { if OpenClipboard(h).is_ok() { for n in [w!("ExcludeClipboardContentFromMonitorProcessing"), w!("CanIncludeInClipboardHistory"), w!("CanUploadToCloudClipboard")] { let f = RegisterClipboardFormatW(n); if let Ok(m) = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4) { let _ = SetClipboardData(f, HANDLE(m.0)); } } let _ = CloseClipboard(); } GetClipboardSequenceNumber() }
}
/// Стирает пароль, если пользователь не успел скопировать что-то другое
pub fn clip_wipe(h: HWND, n: u32) { unsafe { if GetClipboardSequenceNumber() == n && OpenClipboard(h).is_ok() { let _ = EmptyClipboard(); let _ = CloseClipboard(); } } }
pub fn clip_get(h: HWND) -> String { unsafe { if OpenClipboard(h).is_err() { return String::new(); } let mut o = String::new(); if let Ok(m) = GetClipboardData(13) { let g = HGLOBAL(m.0); let p = GlobalLock(g) as *const u16; if !p.is_null() { let n = GlobalSize(g) / 2; let s = std::slice::from_raw_parts(p, n.min(4 << 20)); o = String::from_utf16_lossy(&s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]); let _ = GlobalUnlock(g); } } let _ = CloseClipboard(); o } }

impl App {
    fn pick(&self, x: f32, y: f32) -> Hot { self.hots.iter().rev().find(|h| h.1.has(x, y)).map(|h| h.0).unwrap_or(Hot::None) }
    pub fn nc_hit(&mut self, x: i32, y: i32) -> u32 {
        let (x, y) = (x as f32 / self.g.scale, y as f32 / self.g.scale);
        if self.menu.is_some() || self.dlg.is_some() { return HTCLIENT; }
        if y < STRIP && !self.full && self.bar > 0.5 { match self.pick(x, y) { Hot::None => return HTCAPTION, Hot::Max => return HTMAXBUTTON, _ => {} } }
        HTCLIENT
    }
    pub fn cursor(&self) -> PCWSTR {
        match self.hover {
            Hot::Addr | Hot::Search | Hot::Find | Hot::DlgField => IDC_IBEAM,
            Hot::Page => match (&self.drag, self.phit, &self.tab().list) { (Drag::Select, ..) => IDC_IBEAM, (_, Some(i), Some(l)) => match l.hits.get(i) { Some(h) if h.edit || h.kind == HitKind::Text => IDC_IBEAM, Some(h) if matches!(h.kind, HitKind::Frame(false) | HitKind::Cover) => IDC_ARROW, Some(_) => IDC_HAND, None => IDC_ARROW }, _ => IDC_ARROW },
            Hot::None | Hot::Shade | Hot::Bar | Hot::Dlg => IDC_ARROW, _ => IDC_ARROW,
        }
    }
    /// Точка окна → координаты страницы (без прокрутки)
    fn local(&self, p: (f32, f32)) -> (f32, f32) { let z = self.tab().zoom; (p.0 / z, (p.1 - self.top()) / z) }
    pub fn hover_page(&mut self, p: (f32, f32)) {
        self.under(p);
        let on = self.hover == Hot::Page && self.menu.is_none() || self.held; let k = if on { Mouse::Move } else { Mouse::Leave };
        if (on || self.inside) && self.tab().list.as_ref().is_some_and(|l| l.moves || l.js && self.held) { self.inside = on; let m = if self.held { 16 } else { 0 }; self.sent.get_or_insert(std::time::Instant::now()); self.tell(k, p, 0, m, 1); }
    }
    /// Что под курсором, без сообщения странице
    pub fn under(&mut self, p: (f32, f32)) {
        let old = self.phit;
        self.phit = None;
        let (x, y) = self.local(p); let t = self.tab();
        if self.hover == Hot::Page && !t.stale { if let Some(l) = &t.list { self.phit = l.hits.iter().rposition(|h| { let q = y + l.off(h.layer, t.sy); h.r.has(x, q) && l.clips.get(h.clip as usize).is_none_or(|c| c.0.has(x, q)) }); } }
        if self.phit != old { self.dirty = true; }
    }
    /// Событие мыши для страницы со скриптами
    fn tell(&self, k: Mouse, p: (f32, f32), b: u8, m: u8, n: u32) { let (x, y) = self.local(p); if let (Some(e), true) = (&self.tab().eng, self.held || self.tab().scripted || matches!(k, Mouse::Move | Mouse::Leave)) { e.send(Cmd::Mouse(k, x, y, b, m, n)); } }
    pub fn mouse_move(&mut self, x: i32, y: i32) {
        let p = (x as f32 / self.g.scale, y as f32 / self.g.scale);
        if p == self.mouse { return; }
        // Долетит ли курсор до верхнего края за десятую долю секунды: тогда панель выезжает ему навстречу
        let dt = self.moved.elapsed().as_secs_f32().max(0.001); self.moved = std::time::Instant::now(); let vy = (p.1 - self.mouse.1) / dt; self.rush = dt < 0.1 && vy < -300.0 && p.1 + vy * 0.1 < 4.0;
        self.mouse = p;
        let h = self.pick(p.0, p.1);
        if h != self.hover { self.since.get_or_insert(std::time::Instant::now()); }
        if h != self.hover { self.hover = h; self.dirty = true; if let (Hot::Sugg(i), true) = (h, self.menu.is_none()) { self.spick = Some(i); } if let (Hot::Item(_), Some(m)) = (h, &mut self.menu) { m.key = usize::MAX; } }
        if self.cfg.hide && self.bar_want() != (self.bar > 0.5) { self.dirty = true; }
        // Свет под курсором живёт только на кнопках
        if !matches!(h, Hot::None | Hot::Page | Hot::Shade | Hot::Bar) { self.dirty = true; }
        self.hover_page(p);
        match self.drag {
            Drag::Bar(off) => { let v = self.view(); let t = self.tabm(); if let Some(l) = &t.list { let (track, thumb) = crate::draw::bar(v, l.h * t.zoom); let max = (l.h - v.h / t.zoom).max(0.0); t.to = ((p.1 - off - track.y) / (track.h - thumb).max(1.0) * max).clamp(0.0, max); t.sy = t.to; self.dirty = true; } }
            Drag::Select => { if let Some(s) = self.spot(p) { let t = self.tabm(); if let Some(q) = &mut t.sel { q.1 = s; } self.dirty = true; } let v = self.view(); if p.1 > v.y + v.h - 20.0 { self.scroll(24.0); } else if p.1 < v.y + 10.0 { self.scroll(-24.0); } }
            Drag::Tab(id, off, moved) => {
                let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
                let w = self.tab_w(); let nx = p.0 - off;
                if !moved && (nx - (crate::draw::TABX + i as f32 * w)).abs() > 6.0 { self.drag = Drag::Tab(id, off, true); }
                if let Drag::Tab(_, _, true) = self.drag { let j = (((nx - crate::draw::TABX) / w).round().max(0.0) as usize).min(self.tabs.len() - 1); if j != i { let cur = self.tab().id; let t = self.tabs.remove(i); self.tabs.insert(j, t); self.cur = self.tabs.iter().position(|t| t.id == cur).unwrap_or(0); } self.dirty = true; }
            }
            Drag::Edit(f) => { let c = self.edit_at(f, p.0); self.ed[f as usize].caret = c; self.dirty = true; }
            Drag::None => {}
        }
    }
    fn edit_at(&mut self, f: Field, x: f32) -> usize { let r = self.field_rect(f); let k = self.field_font(f); self.ed[f as usize].at(&mut self.g, &k, r, x) }
    pub fn drop_drag(&mut self) { self.drag = Drag::None; self.dirty = true; }
    pub fn set_focus(&mut self, f: Field) {
        if self.focus != Some(f) { let t = self.tabm(); if t.focus { if let Some(e) = &t.eng { e.send(Cmd::Blur); } } self.sugg.clear(); self.spick = None; }
        if f == Field::Addr && self.focus != Some(Field::Addr) { let s = self.addr_text(); self.ed[0].set(&s); self.ed[0].all(); }
        self.focus = Some(f); self.blink = Instant::now(); self.dirty = true;
    }
    pub fn unfocus(&mut self) { self.focus = None; self.sugg.clear(); self.spick = None; self.dirty = true; }
    pub fn addr_text(&self) -> String { let x = self.tab().shown(); if x.scheme == "aska" { if x.host == "start" { String::new() } else { format!("aska://{}", x.host) } } else if x.scheme == "http" || x.host.contains("xn--") { x.to_string() } else { let s = x.to_string(); percent_nice(&s) } }

    pub fn mouse_down(&mut self, x: i32, y: i32, n: u32, m: Mods) {
        self.mouse = (-1.0, -1.0); self.mouse_move(x, y);
        let (p, h) = (self.mouse, self.hover);
        self.press = h; self.dirty = true;
        if self.menu.is_some() && !matches!(h, Hot::Item(_)) { let o = self.menu.as_ref().unwrap().owner; self.menu = None; self.press = Hot::None; self.hover = self.pick_under(p); if self.hover != o { self.press = self.hover; } else { return; } if self.press == Hot::Page { return; } }
        if self.dlg.is_some() && h == Hot::Shade { self.dlg = None; self.unfocus(); return; }
        let h = self.press;
        if !matches!(h, Hot::Addr | Hot::Search | Hot::Find | Hot::DlgField | Hot::Sugg(_) | Hot::Dlg | Hot::DlgOk | Hot::Go | Hot::Hint(_) | Hot::FindNext | Hot::FindPrev | Hot::Item(_)) { self.unfocus(); }
        let f = match h { Hot::Addr => Some(Field::Addr), Hot::Search => Some(Field::Home), Hot::Find => Some(Field::Find), Hot::DlgField => Some(Field::Dlg), _ => None };
        if let Some(f) = f {
            let had = self.focus == Some(f); self.set_focus(f);
            if had || f != Field::Addr { let c = self.edit_at(f, p.0); let e = &mut self.ed[f as usize]; if n == 2 { e.pick_word(c); } else { e.caret = c; if !m.shift { e.sel = c; } self.drag = Drag::Edit(f); self.acts.push(WinAct::Capture(true)); } }
            return;
        }
        match h {
            Hot::Tab(id) => { if let Some(i) = self.tabs.iter().position(|t| t.id == id) { if i != self.cur { self.switch(i); } self.press = h; let r = self.hots.iter().find(|q| q.0 == h).map(|q| q.1.x).unwrap_or(p.0); self.drag = Drag::Tab(id, p.0 - r, false); self.acts.push(WinAct::Capture(true)); } }
            Hot::Bar => { let v = self.view(); let t = self.tabm(); if let Some(l) = &t.list { let (track, thumb) = crate::draw::bar(v, l.h * t.zoom); let max = (l.h - v.h / t.zoom).max(1.0); let ty = track.y + t.sy / max * (track.h - thumb); let off = if p.1 >= ty && p.1 <= ty + thumb { p.1 - ty } else { thumb / 2.0 }; self.drag = Drag::Bar(off); self.acts.push(WinAct::Capture(true)); self.mouse = (-1.0, -1.0); self.mouse_move(x, y); } }
            Hot::Page => {
                let live = self.tab().scripted; if live || self.framed() { self.held = true; self.tell(Mouse::Down, p, 0, bits(m), n); }
                let on = self.phit.and_then(|i| self.tab().list.as_ref().and_then(|l| l.hits.get(i).cloned()));
                let t = self.tabm(); if t.focus && !live && !matches!(&on, Some(h) if matches!(h.kind, HitKind::Node(_))) { if let Some(e) = &t.eng { e.send(Cmd::Blur); } }
                if matches!(&on, Some(h) if !matches!(h.kind, HitKind::Text | HitKind::Cover)) { return; }
                let s = self.spot(p); let t = self.tabm();
                if m.shift && t.sel.is_some() { if let (Some(q), Some(s)) = (&mut t.sel, s) { q.1 = s; } }
                else if n == 2 { let w = s.and_then(|s| self.word(s)); self.tabm().sel = w; return; }
                else { t.sel = s.map(|s| (s, s)); }
                self.drag = Drag::Select; self.acts.push(WinAct::Capture(true));
            }
            _ => {}
        }
    }
    fn pick_under(&self, p: (f32, f32)) -> Hot { let i = self.hots.iter().position(|h| h.0 == Hot::Shade).unwrap_or(self.hots.len()); self.hots[..i].iter().rev().find(|h| h.1.has(p.0, p.1)).map(|h| h.0).unwrap_or(Hot::None) }
    pub fn mouse_up(&mut self, x: i32, y: i32, m: Mods) {
        self.mouse_move(x, y);
        let d = std::mem::replace(&mut self.drag, Drag::None);
        if !matches!(d, Drag::None) { self.acts.push(WinAct::Capture(false)); }
        let h = std::mem::replace(&mut self.press, Hot::None);
        if self.held { let p = self.mouse; self.tell(Mouse::Up, p, 0, bits(m), 1); self.held = false; if let Drag::None = d { self.dirty = true; return; } }
        self.dirty = true;
        if let Drag::Select = d { let t = self.tabm(); if t.sel.is_some_and(|s| s.0 == s.1) { t.sel = None; } return; }
        if h != self.hover || h == Hot::None { return; }
        self.click(h, m);
    }
    pub fn click(&mut self, h: Hot, m: Mods) {
        let r = self.hots.iter().rev().find(|q| q.0 == h).map(|q| q.1).unwrap_or_default();
        match h {
            Hot::TabX(id) => self.close(id), Hot::NewTab => self.run(Do::New), Hot::Ver => self.news(), Hot::Gear => self.page("settings"),
            Hot::Theme => { self.cfg.dark = !self.cfg.dark; self.applied("dark"); self.say(if self.cfg.dark { "Тёмная тема" } else { "Светлая тема" }); }
            Hot::Min => self.acts.push(WinAct::Min), Hot::Max => self.acts.push(WinAct::Max), Hot::Close => self.acts.push(WinAct::Close),
            Hot::Back => self.hist_step(-1), Hot::Fwd => self.hist_step(1), Hot::Reload => self.reload(), Hot::Home => { let i = self.cur; self.internal(i, Url::parse("aska://start").unwrap(), Nav::New); }
            Hot::Star => self.run(Do::Mark), Hot::Dl => self.page("downloads"), Hot::Marks | Hot::MarksB => self.page("bookmarks"), Hot::Hist => self.page("history"), Hot::NotesB => self.page("notes"),
            Hot::Shield => self.shield_menu(r),
            Hot::Menu => self.main_menu(r), Hot::Tune => { let f = |t: &str, k: &'static str, on| Mi { on: Some(on), ..mi(t, "", Do::Flag(k)) }; let v = vec![f("Анимация", "art", self.cfg.art), f("Часы", "clock", self.cfg.clock), f("Плитки сайтов", "tiles", self.cfg.tiles), Mi { sep: true, ..mi("Все настройки", "", Do::Page("settings")) }]; self.open_menu(v, r.x + r.w, r.y - 8.0, true, h); if let Some(m) = &mut self.menu { m.up = true; } }
            Hot::Engine => { let v = ENGINES.iter().enumerate().map(|(i, e)| Mi { on: Some(i == self.cfg.engine), ..mi(e.0, "", Do::Engine(i)) }).collect(); self.open_menu(v, r.x, r.y + r.h + 8.0, false, h); }
            Hot::Go => { let s = self.ed[1].text(); self.enter(&s, m.ctrl); }
            Hot::Tile(i) => if let Some(x) = self.st.tiles.get(i).and_then(|t| Url::parse(&t.url)) { if m.ctrl { self.open_bg(x) } else { let c = self.cur; self.go(c, x, None, None, false, Nav::New) } },
            Hot::TileAdd => { self.dlg = Some(Instant::now()); self.ed[3].set(""); self.set_focus(Field::Dlg); }
            Hot::DlgOk => self.add_tile(),
            Hot::Key => self.key_menu(r), Hot::Bugs => { let x = self.tab().shown().clone(); self.from = x.is_web().then_some(x); self.page("bugs") }
            Hot::Hint(k) => { match self.hints().get(k).map(|l| l.id) { Some(l) => { let c = self.cur; self.login(c, l, true); } None => { self.tabm().shut = true; self.page("passwords"); } } }
            Hot::AskYes | Hot::AskNo | Hot::AskNever => self.answer(h),
            Hot::Pause => { self.cfg.art = !self.cfg.art; self.cfg.save(); }
            Hot::Sugg(i) => self.take(i, m.ctrl),
            Hot::Item(i) => { if let Some(mn) = self.menu.take() { if let Some(it) = mn.items.into_iter().nth(i) { self.run(it.a); } } }
            Hot::FindNext => self.step_find(1), Hot::FindPrev => self.step_find(-1), Hot::FindX => { self.find = false; self.fhits.clear(); }
            Hot::Page => { let Some(k) = self.phit.and_then(|i| self.tab().list.as_ref().and_then(|l| l.hits.get(i)).map(|h| h.kind.clone())) else { return }; match k {
                HitKind::Link(s) => if let Some(x) = Url::parse(&s) { if m.ctrl { self.open_bg(x); } else { let i = self.cur; self.follow(i, x, None); } },
                HitKind::Node(n) => { if let Some(e) = &self.tab().eng { e.send(Cmd::Click(n)); } } HitKind::Text | HitKind::Frame(_) | HitKind::Cover => {} } }
            _ => {}
        }
    }
    pub fn add_tile(&mut self) { let s = self.ed[3].text(); let Some(x) = from_user_input(&s).filter(|x| x.is_web()) else { self.say("Введите адрес сайта, например aska.ru"); return }; let h = x.display_host(); let h = h.trim_start_matches("www."); let mut n: String = h.split('.').next().unwrap_or(h).to_string(); if let Some(c) = n.get(..1) { n = c.to_uppercase() + &n[1..]; } self.st.tiles.push(Rec { url: x.to_string(), title: n, time: 0 }); self.st.save_tiles(); self.dlg = None; self.unfocus(); }
    fn take(&mut self, i: usize, new: bool) { if i == 0 { let s = self.typed.clone(); self.enter(&s, new); } else if let Some(s) = self.sugg.get(i - 1).map(|s| s.0.clone()) { self.enter(&s, new); } }
    pub fn middle(&mut self, x: i32, y: i32) {
        self.mouse_move(x, y);
        match self.hover { Hot::Tab(id) | Hot::TabX(id) => self.close(id), Hot::Tile(i) => { if let Some(x) = self.st.tiles.get(i).and_then(|t| Url::parse(&t.url)) { self.open_bg(x); } } Hot::Page => { if let Some(x) = self.link() { self.open_bg(x); } else if self.framed() { let p = self.mouse; self.held = true; self.tell(Mouse::Down, p, 1, 0, 1); self.tell(Mouse::Up, p, 1, 0, 1); self.held = false; } } Hot::Home => self.run(Do::New), _ => {} }
    }
    fn framed(&self) -> bool { self.phit.and_then(|i| self.tab().list.as_ref()?.hits.get(i)).is_some_and(|h| matches!(h.kind, HitKind::Frame(_))) }
    pub fn link(&self) -> Option<Url> { let l = self.tab().list.as_ref()?; match &l.hits.get(self.phit?)?.kind { HitKind::Link(s) => Url::parse(s), _ => None } }

    // ---------- Меню ----------
    pub fn open_menu(&mut self, items: Vec<Mi>, x: f32, y: f32, right: bool, owner: Hot) { if items.is_empty() { return; } let k = self.field_font(Field::Addr); let any = items.iter().any(|i| i.on.is_some()); let w = items.iter().map(|i| self.g.measure(&i.t, &k).0 + if i.k.is_empty() { 0.0 } else { self.g.measure(i.k, &k).0 + 30.0 } + if any { 26.0 } else { 0.0 }).fold(0.0, f32::max) + 40.0; self.menu = Some(Menu { items, x, y, w: w.clamp(170.0, 420.0), right, up: false, skip: 0, t: Instant::now(), owner, key: usize::MAX }); self.sugg.clear(); self.dirty = true; }
    fn main_menu(&mut self, r: R) {
        let s = |m: Mi| Mi { sep: true, ..m };
        let z = format!("Масштаб: {:.0}%", self.tab().zoom * 100.0);
        let mut v = vec![mi("Новая вкладка", "Ctrl+T", Do::New), mi("Вернуть закрытую вкладку", "Ctrl+Shift+T", Do::Reopen), s(mi("Загрузки", "Ctrl+J", Do::Page("downloads"))), mi("История", "Ctrl+H", Do::Page("history")), mi("Закладки", "Ctrl+Shift+O", Do::Page("bookmarks")), mi("Заметки", "", Do::Page("notes")), mi("Пароли", "", Do::Page("passwords")), s(mi("Найти на странице", "Ctrl+F", Do::Find)), mi("Крупнее", "Ctrl +", Do::Zoom(1)), mi("Мельче", "Ctrl −", Do::Zoom(-1)), mi(&z, "Ctrl+0", Do::Zoom(0)), s(mi("Центр обновлений", "", Do::Update)), mi("Настройки", "", Do::Page("settings")), mi("Сообщить об ошибке", "", Do::Bugs), s(mi("Закрыть ASKA", "Alt+F4", Do::Quit))];
        if self.closed.is_empty() { v.remove(1); }
        self.open_menu(v, r.x + r.w, r.y + r.h + 6.0, true, Hot::Menu);
    }
    /// Щит: что заблокировано, выключатель и данные открытого сайта
    fn shield_menu(&mut self, r: R) {
        let (n, web, on) = (self.tab().blocked, self.tab().url.is_web(), self.cfg.block);
        let t = if !on { "Реклама и трекеры не блокируются".into() } else if !web { "Блокирует рекламу и слежку на сайтах".into() } else if n == 0 { "На этой странице блокировать нечего".into() } else { format!("Заблокировано на странице: {n}") };
        let mut v = vec![mi(&t, "", Do::None), Mi { sep: true, on: Some(on), ..mi("Блокировать рекламу и трекеры", "", Do::Flag("block")) }];
        if self.on_tube() { v.push(Mi { sep: true, ..mi(&format!("Видео в ряд: {}", if self.cfg.row == 0 { "авто".into() } else { self.cfg.row.to_string() }), "", Do::Rows) }); }
        if web { v.push(Mi { sep: true, ..mi("Стереть данные этого сайта", "", Do::ClearSite) }); }
        self.open_menu(v, r.x + r.w, r.y + r.h + 6.0, true, Hot::Shield);
    }
    fn on_tube(&self) -> bool { let u = &self.tab().url; u.is_web() && (u.host == "youtube.com" || u.host == "www.youtube.com") }
    fn rows_menu(&mut self) { let Some(r) = self.hots.iter().rev().find(|q| q.0 == Hot::Shield).map(|q| q.1) else { return }; let k = self.cfg.row; let f = |t: &str, n: u8| Mi { on: Some(k == n), ..mi(t, "", Do::Row(n)) }; let mut v = vec![f("Как решит YouTube", 0)]; for n in aska::store::ROWS { v.push(f(&format!("{n} в ряд"), n)); } self.open_menu(v, r.x + r.w, r.y + r.h + 6.0, true, Hot::Shield); }
    /// Ключ в адресной строке: входы и правила открытого сайта
    fn key_menu(&mut self, r: R) {
        let Some(s) = self.pw_site(self.cur) else { return }; let u = self.vault.rule(&s); let sep = |m: Mi| Mi { sep: true, ..m };
        let mut v: Vec<Mi> = self.vault.of(&s).into_iter().take(8).map(|l| mi(&format!("Войти: {}", if l.user.is_empty() { "без имени" } else { &l.user }), "", Do::Login(l.id))).collect();
        let on = |t: &str, k: &'static str, on| Mi { on: Some(on), ..mi(t, "", Do::Rule(k)) };
        v.push(sep(on("Предлагать сохранить пароль", "save", u.save))); v.push(on("Подсказывать под полем входа", "hint", u.hint)); if aska::pass::safe(&s) { v.push(on("Подставлять сразу при открытии", "auto", u.auto)); }
        v.push(sep(mi("Придумать и скопировать пароль", "", Do::Invent))); v.push(mi("Все пароли", "", Do::Page("passwords"))); v[0].sep = false;
        self.open_menu(v, r.x + r.w, r.y + r.h + 8.0, true, Hot::Key);
    }
    pub fn context(&mut self, x: i32, y: i32) {
        self.menu = None; self.mouse_move(x, y); let p = self.mouse;
        let sep = |m: Mi| Mi { sep: true, ..m };
        let v = match self.hover {
            Hot::Tab(id) | Hot::TabX(id) => vec![mi("Новая вкладка", "Ctrl+T", Do::New), mi("Дублировать", "", Do::Dup(id)), sep(mi("Закрыть", "Ctrl+W", Do::CloseTab(id))), mi("Закрыть остальные", "", Do::CloseOthers(id))],
            Hot::Tile(i) => vec![mi("Убрать плитку", "", Do::DelTile(i))],
            Hot::Addr | Hot::Search | Hot::Find | Hot::DlgField => { let f = match self.hover { Hot::Addr => Field::Addr, Hot::Search => Field::Home, Hot::Find => Field::Find, _ => Field::Dlg }; self.set_focus(f); vec![mi("Вырезать", "Ctrl+X", Do::Cut), mi("Копировать", "Ctrl+C", Do::SelCopy), mi("Вставить", "Ctrl+V", Do::Paste), sep(mi("Выделить всё", "Ctrl+A", Do::All))] }
            Hot::Page => {
                let edit = self.phit.and_then(|i| self.tab().list.as_ref().and_then(|l| l.hits.get(i).map(|h| (h.edit, h.kind.clone()))));
                if let Some((true, HitKind::Node(n))) = edit { if !self.tab().focus { if let Some(e) = &self.tab().eng { e.send(Cmd::Click(n)); } } vec![mi("Вырезать всё", "Ctrl+X", Do::Cut), mi("Копировать всё", "Ctrl+C", Do::SelCopy), mi("Вставить", "Ctrl+V", Do::Paste)] }
                else if let Some(l) = self.link().filter(|l| l.is_web()) { vec![mi("Открыть в новой вкладке", "", Do::Bg(l.clone())), sep(mi("Копировать адрес ссылки", "", Do::Copy(l.to_string()))), mi("Сохранить по ссылке", "", Do::Save(l))] }
                else if self.tab().sel.is_some() { let s = self.selected(); let q: String = s.split_whitespace().collect::<Vec<_>>().join(" "); let short: String = q.chars().take(24).collect(); vec![mi("Копировать", "Ctrl+C", Do::SelCopy), mi(&format!("Искать «{short}{}»", if q.chars().count() > 24 { "…" } else { "" }), "", Do::SearchFor(q))] }
                else { let mut v = vec![mi("Назад", "Alt+←", Do::Step(-1)), mi("Вперёд", "Alt+→", Do::Step(1)), mi("Обновить", "F5", Do::Reload)]; if self.tab().url.is_web() { v.push(sep(mi(if self.st.marked(&self.tab().url) { "Убрать из закладок" } else { "В закладки" }, "Ctrl+D", Do::Mark))); v.push(mi("Копировать адрес страницы", "", Do::Copy(self.tab().url.to_string()))); v.push(mi("Найти на странице", "Ctrl+F", Do::Find)); } v }
            }
            _ => return,
        };
        self.open_menu(v, p.0, p.1, false, Hot::None);
    }
    pub fn run(&mut self, d: Do) {
        let home = Url::parse("aska://start").unwrap();
        match d {
            Do::None => {} Do::New => { self.add(home, false); } Do::Reopen => self.reopen(), Do::Page(p) => self.page(p), Do::Find => if !self.tab().start() { self.find = true; self.ffrom = self.tab().sy; self.set_focus(Field::Find); self.ed[2].all(); self.search(false); },
            Do::Zoom(z) => { let t = self.tabm(); let s = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0]; let i = s.iter().position(|v| (v - t.zoom).abs() < 0.01).unwrap_or(5) as i32; let n = if z == 0 { 1.0 } else { s[(i + z).clamp(0, 12) as usize] }; let k = t.zoom / n; t.zoom = n; let _ = k; self.fit(); let s = format!("Масштаб {:.0}%", n * 100.0); if !self.tab().start() { self.say(s); } }
            Do::Rows => self.rows_menu(), Do::Row(n) => self.row(n),
            Do::Quit => self.acts.push(WinAct::Close), Do::Flag(k) => { if let Some(b) = self.cfg.flag(k) { *b = !*b; } self.applied(k); } Do::Engine(i) => { self.cfg.engine = i; self.cfg.save(); self.refresh("settings"); }
            Do::Choose(n, i) => { let t = self.tabm(); t.typed = true; if let Some(e) = &t.eng { e.send(Cmd::Choose(n, i)); } } Do::Bg(x) => self.open_bg(x), Do::Copy(s) => { clip_set(self.h, &s); self.say("Скопировано"); }
            Do::Save(x) => { let r = self.tab().url.clone(); self.save(x, None, r.is_web().then_some(r)); } Do::Step(n) => self.hist_step(n), Do::Reload => self.reload(),
            Do::Mark => { let (x, t) = (self.tab().url.clone(), self.tab().title.clone()); if x.is_web() { let on = self.st.toggle_mark(&x, &t); self.say(if on { "Добавлено в закладки" } else { "Убрано из закладок" }); } }
            Do::SelCopy => { self.copy(false); } Do::Cut => { self.copy(true); } Do::Paste => self.paste(), Do::All => { if let Some(f) = self.focus { self.ed[f as usize].all(); } }
            Do::CloseTab(id) => self.close(id), Do::CloseOthers(id) => { let v: Vec<u64> = self.tabs.iter().map(|t| t.id).filter(|&t| t != id).collect(); for x in v { self.close(x); } }
            Do::Dup(id) => if let Some(t) = self.tabs.iter().find(|t| t.id == id) { let x = t.hist[t.at].url.clone(); let i = self.add(home, false); if x.host != "start" { self.go(i, x, None, None, false, Nav::New); } },
            Do::Login(l) => { let c = self.cur; self.login(c, l, false); } Do::Rule(k) => if let Some(s) = self.pw_site(self.cur) { let mut u = self.vault.rule(&s); if let Some(b) = u.flag(k) { *b = !*b; } let ok = self.vault.set_rule(&s, u); self.kept(ok); if ok { self.say(match k { "save" => "Предложение сохранить: настройка этого сайта изменена", "hint" => "Подсказка: настройка этого сайта изменена", _ => "Подстановка: настройка этого сайта изменена" }); } },
            Do::ClearSite => self.clear_site(),
            Do::Bugs => self.click(Hot::Bugs, Mods::default()),
            Do::Invent => { let p = aska::pass::invent(18); self.copy_secret(&p); }
            Do::Update => self.news(), Do::DelTile(i) => if i < self.st.tiles.len() { self.st.tiles.remove(i); self.st.save_tiles(); }, Do::SearchFor(q) => { let x = self.cfg.search(&q); let i = self.add(home, false); self.go(i, x, None, None, false, Nav::New); }
        }
        self.dirty = true;
    }

    // ---------- Клавиатура ----------
    fn copy(&mut self, cut: bool) {
        if let Some(f) = self.focus { let s = self.ed[f as usize].selected(); if !s.is_empty() { clip_set(self.h, &s); if cut { self.ed[f as usize].insert(""); self.edited(f); } } return; }
        if self.tab().focus { if let Some(e) = &self.tab().eng { e.send(Cmd::Key(Key::Copy(cut))); } return; }
        let s = self.selected(); if !s.is_empty() { clip_set(self.h, &s); }
    }
    fn paste(&mut self) { let s = clip_get(self.h); if let Some(f) = self.focus { let s = s.trim_end_matches(['\r', '\n']).replace(['\r', '\n'], " "); self.ed[f as usize].insert(&s); self.edited(f); } else if self.tab().focus { let t = self.tabm(); t.typed = true; if let Some(e) = &t.eng { e.send(Cmd::Key(Key::Paste(s.replace("\r\n", "\n")))); } } }
    fn edited(&mut self, f: Field) {
        self.blink = Instant::now(); self.dirty = true;
        match f { Field::Addr | Field::Home => { self.typed = self.ed[f as usize].text(); self.sugg = self.st.suggest(&self.typed); self.spick = None; } Field::Find => self.search(true), Field::Dlg => {} }
    }
    pub fn char(&mut self, c: u16) {
        // Символы вне BMP приходят двумя половинками
        thread_local!(static HI: std::cell::Cell<u16> = const { std::cell::Cell::new(0) });
        if (0xd800..0xdc00).contains(&c) { HI.set(c); return; }
        let s = if (0xdc00..0xe000).contains(&c) { String::from_utf16_lossy(&[HI.take(), c]) } else { char::from_u32(c as u32).map(String::from).unwrap_or_default() };
        if c < 32 || c == 127 || self.menu.is_some() { return; }
        self.blink = Instant::now();
        if let Some(f) = self.focus { self.ed[f as usize].insert(&s); self.edited(f); return; }
        if self.tab().focus { let t = self.tabm(); t.typed = true; t.shut = true; if let Some(e) = &t.eng { e.send(Cmd::Key(Key::Char(s))); } return; }
        // На стартовой странице можно сразу печатать запрос
        if self.tab().start() { if c == 32 { return; } self.set_focus(Field::Home); self.ed[1].edge(true, false); self.ed[1].insert(&s); self.edited(Field::Home); }
        else if c == 32 && self.tab().list.as_ref().is_some_and(|l| l.js && l.keys) {}
        else if c == 32 { let h = self.view().h * 0.85; let k = if unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0 { -h } else { h }; self.scroll(k); }
    }
    /// true — клавиша обработана
    pub fn key_up(&mut self, k: VIRTUAL_KEY, m: Mods) { if self.focus.is_some() || self.menu.is_some() || !self.tab().list.as_ref().is_some_and(|l| l.js && l.keys) { return; } let (key, code) = names(k); if let Some(e) = &self.tab().eng { e.send(Cmd::Release { vk: k.0, key, code, m: bits(m) }); } }
    pub fn key(&mut self, k: VIRTUAL_KEY, m: Mods) -> bool {
        self.dirty = true;
        if let Some(mn) = &mut self.menu {
            let n = mn.items.len();
            match k { VK_ESCAPE => self.menu = None, VK_DOWN => mn.key = if mn.key >= n - 1 { 0 } else { mn.key + 1 }, VK_UP => mn.key = if mn.key == 0 || mn.key >= n { n - 1 } else { mn.key - 1 }, VK_RETURN if mn.key < n => { let i = mn.key; let a = self.menu.take().unwrap().items.into_iter().nth(i).unwrap().a; self.run(a); } _ => { if k == VK_F4 && m.alt { return false; } } }
            if let Some(mn) = &mut self.menu { if mn.key < n { mn.skip = mn.skip.min(mn.key).max((mn.key + 1).saturating_sub(crate::draw::ROWS)); } }
            return true;
        }
        if m.alt && !m.ctrl { return match k { VK_LEFT => { self.hist_step(-1); true } VK_RIGHT => { self.hist_step(1); true } VK_HOME => { self.click(Hot::Home, m); true } _ => false }; }
        if m.ctrl && !m.alt {
            match k {
                VK_T => { if m.shift { self.reopen() } else { self.run(Do::New) } return true; } VK_W | VK_F4 => { let id = self.tab().id; self.close(id); return true; }
                VK_L => { self.set_focus(Field::Addr); self.ed[0].all(); return true; } VK_R => { self.reload(); return true; } VK_J => { self.page("downloads"); return true; } VK_H => { self.page("history"); return true; }
                VK_O if m.shift => { self.page("bookmarks"); return true; } VK_D => { self.run(Do::Mark); return true; } VK_F => { self.run(Do::Find); return true; } VK_N => { self.run(Do::New); return true; }
                VK_TAB | VK_NEXT | VK_PRIOR => { let n = self.tabs.len(); let b = m.shift || k == VK_PRIOR; let i = (self.cur + if b { n - 1 } else { 1 }) % n; self.switch(i); return true; }
                VK_OEM_PLUS | VK_ADD => { self.run(Do::Zoom(1)); return true; } VK_OEM_MINUS | VK_SUBTRACT => { self.run(Do::Zoom(-1)); return true; } VK_0 | VK_NUMPAD0 => { self.run(Do::Zoom(0)); return true; }
                VK_C | VK_INSERT => { self.copy(false); return true; } VK_X => { self.copy(true); return true; } VK_V => { self.paste(); return true; }
                VK_A => { if let Some(f) = self.focus { self.ed[f as usize].all(); } else if self.tab().focus { if let Some(e) = &self.tab().eng { e.send(Cmd::Key(Key::SelectAll)); } } else { self.select_all(); } return true; }
                VK_Z => { if let Some(f) = self.focus { self.ed[f as usize].undo(); self.edited(f); } return true; }
                VK_G => { self.step_find(if m.shift { -1 } else { 1 }); return true; }
                _ if (VK_1.0..=VK_9.0).contains(&k.0) => { let n = (k.0 - VK_1.0) as usize; let i = if n == 8 { self.tabs.len() - 1 } else { n }; self.switch(i); return true; }
                _ => {}
            }
        }
        if k == VK_ESCAPE && self.fpage { self.set_full(false, false); return true; }
        match k { VK_F11 => { let on = !self.full; self.set_full(on, false); return true; } VK_F5 => { self.reload(); return true; } VK_F3 => { if self.find { self.step_find(if m.shift { -1 } else { 1 }); } else { self.run(Do::Find); } return true; } VK_F6 => { self.set_focus(Field::Addr); return true; } VK_INSERT if m.shift => { self.paste(); return true; } _ => {} }
        if let Some(f) = self.focus {
            self.blink = Instant::now(); let e = &mut self.ed[f as usize];
            match k {
                VK_LEFT => e.mv(false, m.ctrl, m.shift), VK_RIGHT => e.mv(true, m.ctrl, m.shift), VK_HOME => e.edge(false, m.shift), VK_END => e.edge(true, m.shift),
                VK_BACK => { e.del(false, m.ctrl); self.edited(f); } VK_DELETE => { e.del(true, m.ctrl); self.edited(f); }
                VK_ESCAPE => match f { Field::Find => { self.find = false; self.fhits.clear(); self.unfocus(); } Field::Dlg => { self.dlg = None; self.unfocus(); } _ => if !self.sugg.is_empty() { self.sugg.clear(); } else { self.unfocus(); } },
                VK_DOWN | VK_UP if !self.sugg.is_empty() && f != Field::Find => { let n = self.sugg.len() + 1; let c = self.spick.unwrap_or(0); let c = if k == VK_DOWN { (c + 1) % n } else { (c + n - 1) % n }; self.spick = Some(c); let s = if c == 0 { self.typed.clone() } else { self.sugg[c - 1].0.clone() }; self.ed[f as usize].set(&s); }
                VK_RETURN => match f { Field::Find => self.step_find(if m.shift { -1 } else { 1 }), Field::Dlg => self.add_tile(), _ => { let s = self.ed[f as usize].text(); if f == Field::Home { self.ed[1].set(""); } self.enter(&s, m.alt || m.ctrl); } },
                VK_TAB => { self.unfocus(); }
                _ => return false,
            }
            return true;
        }
        // Подсказка с паролями: стрелки выбирают, Enter подставляет, Esc закрывает
        let n = self.hints().len();
        if n > 0 { let p = self.tab().pick; match k {
            VK_DOWN => { self.tabm().pick = Some(p.map_or(0, |p| (p + 1) % n)); return true; } VK_UP => { self.tabm().pick = Some(p.map_or(n - 1, |p| (p + n - 1) % n)); return true; }
            VK_RETURN if p.is_some() => { self.click(Hot::Hint(p.unwrap()), m); return true; } VK_ESCAPE => { self.tabm().shut = true; return true; } _ => {} } }
        let live = self.tab().list.as_ref().is_some_and(|l| l.js && l.keys);
        if self.tab().focus || live {
            self.blink = Instant::now();
            let q = match k { VK_LEFT => Key::Left, VK_RIGHT => Key::Right, VK_UP => Key::Up, VK_DOWN => Key::Down, VK_HOME => Key::Home, VK_END => Key::End, VK_BACK => Key::Back, VK_DELETE => Key::Delete, VK_RETURN => Key::Enter, VK_TAB => Key::Tab, VK_ESCAPE => Key::Escape, _ if live => Key::Char(String::new()), _ => return false };
            // Сначала клавишу получает страница; не нужна ей — действует обычное поведение (Ev::Unkey)
            if live { let (key, code) = names(k); let act = if matches!(q, Key::Char(_)) { None } else { Some(q) }; let rep = self.rep; let t = self.tabm(); t.typed |= t.focus && k == VK_BACK; if let Some(e) = &t.eng { e.send(Cmd::Press { vk: k.0, key, code, m: bits(m), rep, act }); } return true; }
            let t = self.tabm(); if matches!(q, Key::Back | Key::Delete) { t.typed = true; } if let Some(e) = &t.eng { e.send(Cmd::Key(q)); }
            return true;
        }
        self.plain(k, bits(m))
    }
    /// Клавиши, действующие на саму страницу: прокрутка и отмена
    pub fn plain(&mut self, k: VIRTUAL_KEY, m: u8) -> bool {
        let page = self.view().h * 0.85; if m & 5 != 0 { return false; }
        match k {
            VK_SPACE if self.tab().scripted => self.scroll(if m & 2 != 0 { -page } else { page }),
            VK_DOWN => self.scroll(70.0), VK_UP => self.scroll(-70.0), VK_NEXT => self.scroll(page), VK_PRIOR => self.scroll(-page), VK_HOME => self.scroll(-1e9), VK_END => self.scroll(1e9),
            VK_ESCAPE => { if self.find { self.find = false; self.fhits.clear(); } else if self.tab().loading { self.reload(); } else { self.tabm().sel = None; } }
            _ => return false,
        }
        true
    }
    pub fn scroll(&mut self, d: f32) { let v = self.view(); let t = self.tabm(); if let Some(l) = &t.list { let max = (l.h - v.h / t.zoom).max(0.0); t.to = (t.to + d / t.zoom).clamp(0.0, max); self.dirty = true; } }
    pub fn wheel(&mut self, d: f32, ctrl: bool) {
        if let Some(m) = &mut self.menu { let n = m.items.len().saturating_sub(crate::draw::ROWS); m.skip = (m.skip as i32 - d.signum() as i32 * 2).clamp(0, n as i32) as usize; self.dirty = true; return; }
        if ctrl { self.run(Do::Zoom(if d > 0.0 { 1 } else { -1 })); return; }
        if self.mouse.1 < STRIP && !self.full && self.bar > 0.5 && self.tabs.len() > 1 { return; }
        self.roll(0.0, -d * 120.0);
    }
    /// Прокрутка колесом: блок под курсором, а если ему некуда ехать — вся страница
    pub fn roll(&mut self, dx: f32, dy: f32) {
        let (x, y) = self.local(self.mouse); let t = self.tab(); let z = t.zoom;
        if self.hover == Hot::Page && !t.stale { if let (Some(l), Some(e)) = (&t.list, &t.eng) { if l.wheel > 0 { e.send(Cmd::Roll(x, y, dx / z, dy / z, 0)); if l.grabbed(x, y, t.sy) { let own = l.area(x, y, t.sy, dx, dy).is_some(); let t = self.tabm(); if t.rolls.len() < 1000 { t.rolls.push_back((Instant::now(), if own { 0.0 } else { dy }, false)); } return; } } if let Some(a) = l.area(x, y, t.sy, dx, dy) { e.send(Cmd::Wheel(a.node, dx / z, dy / z)); return; } } }
        if dy != 0.0 { self.scroll(dy); }
    }

    // ---------- Выделение и поиск ----------
    /// Ближайший символ страницы к точке окна
    fn spot(&mut self, p: (f32, f32)) -> Option<Spot> {
        let (x, y) = self.local(p); let t = &self.tabs[self.cur]; let l = t.list.clone()?; let sy = t.sy;
        let mut best: Option<(f32, usize)> = None;
        for (i, it) in l.items.iter().enumerate() { let Item::Text { r, .. } = &it.it else { continue }; let q = y + l.off(it.layer, sy); let dy = (r.y - q).max(q - r.y - r.h).max(0.0); if dy > 400.0 { continue; } let dx = (r.x - x).max(x - r.x - r.w).max(0.0); let d = dy * 6.0 + dx; if best.is_none_or(|b| d < b.0) { best = Some((d, i)); } }
        let i = best?.1; let Item::Text { r, text, font, ls, .. } = &l.items[i].it else { return None };
        Some((i, self.g.hit_text(text, font, *ls, x - r.x)))
    }
    fn word(&self, s: Spot) -> Option<(Spot, Spot)> { let l = self.tab().list.as_ref()?; let Item::Text { text, .. } = &l.items[s.0].it else { return None }; let c: Vec<char> = text.chars().collect(); let (mut a, mut b) = (s.1.min(c.len()), s.1.min(c.len())); while a > 0 && c[a - 1].is_alphanumeric() { a -= 1; } while b < c.len() && c[b].is_alphanumeric() { b += 1; } (a < b).then_some(((s.0, a), (s.0, b))) }
    fn select_all(&mut self) { let t = self.tabm(); if let Some(l) = &t.list { let v: Vec<usize> = l.items.iter().enumerate().filter(|i| matches!(i.1.it, Item::Text { .. })).map(|i| i.0).collect(); if let (Some(&a), Some(&b)) = (v.first(), v.last()) { t.sel = Some(((a, 0), (b, usize::MAX))); } } }
    pub fn selected(&self) -> String {
        let t = self.tab(); let (Some(l), Some((a, b))) = (&t.list, t.sel) else { return String::new() }; let (a, b) = if a <= b { (a, b) } else { (b, a) };
        let mut o = String::new(); let mut prev: Option<R> = None;
        for i in a.0..=b.0.min(l.items.len().saturating_sub(1)) { let Item::Text { r, text, .. } = &l.items[i].it else { continue }; if let Some(p) = prev { if (r.y - p.y).abs() > p.h.min(r.h) * 0.6 { o.push('\n'); } else if r.x - p.x - p.w > 1.0 && !o.ends_with(' ') { o.push(' '); } } let n = text.chars().count(); let s = if i == a.0 { a.1.min(n) } else { 0 }; let e = if i == b.0 { b.1.min(n) } else { n }; o.extend(text.chars().skip(s).take(e.saturating_sub(s))); prev = Some(*r); }
        o
    }
    pub fn search(&mut self, jump: bool) {
        self.fhits.clear(); let q: Vec<char> = self.ed[2].text().to_lowercase().chars().collect();
        let Some(l) = self.tab().list.clone() else { return }; if q.is_empty() { self.dirty = true; return; }
        let mut s: Vec<(char, Spot)> = vec![]; let mut prev: Option<R> = None;
        for (i, it) in l.items.iter().enumerate() { let Item::Text { r, text, .. } = &it.it else { continue }; if let Some(p) = prev { if (r.y - p.y).abs() > 2.0 || r.x - p.x - p.w > 1.0 { s.push((' ', (i, 0))); } } for (k, c) in text.chars().enumerate() { s.push((c.to_lowercase().next().unwrap_or(c), (i, k))); } prev = Some(*r); }
        let mut i = 0; while i + q.len() <= s.len() && self.fhits.len() < 10_000 { if (0..q.len()).all(|k| s[i + k].0 == q[k]) { let e = s[i + q.len() - 1].1; self.fhits.push((s[i].1, (e.0, e.1 + 1))); i += q.len(); } else { i += 1; } }
        // Подвал и плавающие блоки рисуются не по порядку, а искать нужно сверху вниз
        self.fhits.sort_by(|a, b| l.items[a.0 .0].y0.total_cmp(&l.items[b.0 .0].y0));
        self.fcur = self.fcur.min(self.fhits.len().saturating_sub(1));
        if jump { let y = self.ffrom; self.fcur = self.fhits.iter().position(|h| l.items[h.0 .0].y0 >= y).unwrap_or(0); self.show_find(); }
        self.dirty = true;
    }
    pub fn step_find(&mut self, d: i32) { let n = self.fhits.len() as i32; if n > 0 { self.fcur = (self.fcur as i32 + d).rem_euclid(n) as usize; if let Some(l) = &self.tab().list { self.ffrom = l.items.get(self.fhits[self.fcur].0 .0).map(|i| i.y0).unwrap_or(0.0); } self.show_find(); } }
    fn show_find(&mut self) { let v = self.view(); if let (Some(h), Some(l)) = (self.fhits.get(self.fcur).copied(), self.tab().list.clone()) { if let Some(it) = l.items.get(h.0 .0) { let t = self.tabm(); let vh = v.h / t.zoom; if it.layer == 0 && (it.y0 < t.to + 20.0 || it.y1 > t.to + vh - 40.0) { t.to = (it.y0 - vh * 0.35).clamp(0.0, (l.h - vh).max(0.0)); } } } self.dirty = true; }
}
/// Клавиши-модификаторы, как их ждёт движок
fn bits(m: Mods) -> u8 { m.ctrl as u8 | (m.shift as u8) << 1 | (m.alt as u8) << 2 }
/// KeyboardEvent.key и code для клавиши Windows
fn names(k: VIRTUAL_KEY) -> (String, String) {
    let n = match k { VK_RETURN => "Enter", VK_ESCAPE => "Escape", VK_TAB => "Tab", VK_BACK => "Backspace", VK_DELETE => "Delete", VK_INSERT => "Insert", VK_LEFT => "ArrowLeft", VK_RIGHT => "ArrowRight", VK_UP => "ArrowUp", VK_DOWN => "ArrowDown", VK_HOME => "Home", VK_END => "End", VK_PRIOR => "PageUp", VK_NEXT => "PageDown", VK_SHIFT => "Shift", VK_CONTROL => "Control", VK_MENU => "Alt", VK_LWIN | VK_RWIN => "Meta", VK_CAPITAL => "CapsLock", VK_NUMLOCK => "NumLock", VK_PAUSE => "Pause", VK_APPS => "ContextMenu", _ => "" };
    let f = if (VK_F1.0..=VK_F24.0).contains(&k.0) { format!("F{}", k.0 - VK_F1.0 + 1) } else { String::new() };
    let code = match k.0 { 0x41..=0x5a => format!("Key{}", k.0 as u8 as char), 0x30..=0x39 => format!("Digit{}", k.0 as u8 as char), 0x60..=0x69 => format!("Numpad{}", k.0 - 0x60), 0x20 => "Space".into(), 0xba => "Semicolon".into(), 0xbb => "Equal".into(), 0xbc => "Comma".into(), 0xbd => "Minus".into(), 0xbe => "Period".into(), 0xbf => "Slash".into(), 0xc0 => "Backquote".into(), 0xdb => "BracketLeft".into(), 0xdc => "Backslash".into(), 0xdd => "BracketRight".into(), 0xde => "Quote".into(), 0x6a => "NumpadMultiply".into(), 0x6b => "NumpadAdd".into(), 0x6d => "NumpadSubtract".into(), 0x6e => "NumpadDecimal".into(), 0x6f => "NumpadDivide".into(), 0x10 => "ShiftLeft".into(), 0x11 => "ControlLeft".into(), 0x12 => "AltLeft".into(), _ if !f.is_empty() => f.clone(), _ => n.to_string() };
    if !n.is_empty() { return (n.into(), code); } if !f.is_empty() { return (f.clone(), code); }
    // Символ текущей раскладки. Ctrl не учитывается: иначе вместо буквы получится управляющий код
    let mut st = [0u8; 256]; let mut b = [0u16; 8]; let c = unsafe { let _ = GetKeyboardState(&mut st); if st[VK_MENU.0 as usize] & 128 == 0 { for i in [VK_CONTROL, VK_LCONTROL, VK_RCONTROL] { st[i.0 as usize] = 0; } } ToUnicode(k.0 as u32, MapVirtualKeyW(k.0 as u32, MAPVK_VK_TO_VSC), Some(&st), &mut b, 4) };
    (if c > 0 { String::from_utf16_lossy(&b[..c as usize]) } else { "Unidentified".into() }, code)
}
/// Кириллица в адресе показывается буквами, остальное остаётся закодированным
fn percent_nice(s: &str) -> String { let d = percent_decode(s); if d.chars().any(|c| c.is_whitespace() || c.is_control() || c == '\u{fffd}' || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) || Url::parse(&d).map(|u| u.to_string()) != Url::parse(s).map(|u| u.to_string()) { s.into() } else { d } }
#[allow(dead_code)] fn _k(_: Edit) {}
