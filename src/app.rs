//! Состояние браузера: вкладки, навигация, события движка, команды встроенных страниц.
use aska::{art::Art, download::*, engine::*, gfx::*, img::*, net::{self, NetErr}, pages, pass::*, paint::*, store::*, ui::*, update::{self, Release}, url::*};
use std::collections::HashMap;
use std::sync::{atomic::{AtomicBool, AtomicIsize, Ordering::*}, Arc, Mutex};
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;

pub static HW: AtomicIsize = AtomicIsize::new(0);
static Q: Mutex<Vec<Msg>> = Mutex::new(vec![]);
pub enum Up { Found(Release), Same(String), Progress(u64, u64), Ready(String), Fail(String) }
pub enum Msg { Ev(u64, u32, Ev), Pix(u64, Option<Pixels>), Dl, Up(Up), Who(crate::who::Who) }
/// Что ждёт подтверждения Windows: показать или править запись, скопировать пароль, выключить само подтверждение
#[derive(Clone, PartialEq)]
pub enum Sure { See(&'static str, u64), Copy(u64), Off, Export }
pub fn post(m: Msg) { let first = { let mut q = Q.lock().unwrap(); q.push(m); q.len() == 1 }; if first { unsafe { let _ = PostMessageW(HWND(HW.load(Relaxed) as _), WM_APP, WPARAM(0), LPARAM(0)); } } }

pub enum WinAct { Theme(bool), Min, Max, Close, Full(bool), Capture(bool), Title(String), PickDir, /// выбор файла: что переносится и сохраняем ли
    File(&'static str, bool), Restart }
#[derive(Clone, Copy, Default)]
pub struct Mods { pub ctrl: bool, pub shift: bool, pub alt: bool }
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Hot { None, Tab(u64), TabX(u64), NewTab, Ver, Theme, Gear, Min, Max, Close, Back, Fwd, Reload, Home, Addr, Star, Shield, Dl, Marks, Hist, Menu, Search, Engine, Go, Tile(usize), TileAdd, Pause, MarksB, NotesB, Tune, Item(usize), Sugg(usize), Bar, Page, Shade, Find, FindPrev, FindNext, FindX, Dlg, DlgField, DlgOk, Key, Hint(usize), AskYes, AskNo, AskNever, AskBox, Bugs }
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field { Addr, Home, Find, Dlg }
#[derive(Clone, Debug)]
pub enum Do { None, New, Reopen, Page(&'static str), Find, Zoom(i32), Quit, Flag(&'static str), Engine(usize), Choose(Id, usize), Bg(Url), Copy(String), Save(Url), Step(i32), Reload, Mark, SelCopy, Paste, Cut, All, CloseTab(u64), CloseOthers(u64), Dup(u64), Update, DelTile(usize), SearchFor(String), Login(u64), ClearSite, Rule(&'static str), Invent, Bugs, Rows, Row(u8) }
pub type Id = aska::dom::Id;
pub struct Mi { pub t: String, pub k: &'static str, pub a: Do, pub on: Option<bool>, pub sep: bool }
pub fn mi(t: &str, k: &'static str, a: Do) -> Mi { Mi { t: t.into(), k, a, on: None, sep: false } }
pub struct Menu { pub items: Vec<Mi>, pub x: f32, pub y: f32, pub w: f32, pub right: bool, pub up: bool, pub skip: usize, pub t: Instant, pub owner: Hot, pub key: usize }

#[derive(Clone)]
/// doc — номер документа: записи с одним номером созданы самой страницей, переход между ними не требует загрузки
pub struct Entry { pub url: Url, pub title: String, pub sy: f32, pub doc: u32, pub idx: u32 }
#[derive(Clone, Copy, PartialEq)]
pub enum Nav { New, Pos(usize), Refresh }
pub type Spot = (usize, usize);
pub struct Tab {
    pub id: u64, pub gen: u32, pub url: Url, pub title: String, pub target: Option<Url>, pub eng: Option<Engine>, pub list: Option<Arc<List>>, pub stale: bool, pub fresh: bool,
    pub hist: Vec<Entry>, pub at: usize, pub nav: Nav, pub sy: f32, pub to: f32, pub loading: bool, pub t0: Instant, pub blocked: u32, pub focus: bool, pub typed: bool, pub zoom: f32,
    pub sel: Option<(Spot, Spot)>, pub used: Instant, pub size: (f32, f32), pub err: Option<(Url, NetErr)>, pub asleep: bool,
    /// Нумерация документов вкладки, номер открытого, прокрутка, о которой знает страница, и выполняет ли она скрипты
    /// Щелчки колеса, о которых спросили страницу: когда, сколько крутить, если промолчит, и не прокручено ли уже
    pub rolls: std::collections::VecDeque<(Instant, f32, bool)>,
    pub docs: u32, pub live: u32, pub sent: f32, pub scripted: bool, pub seen: bool,
    /// Вход на сайт: поле с курсором, видно ли поле пароля, подсказка закрыта, выбранная в ней строка
    pub field: Option<Id>, pub here: bool, pub shut: bool, pub pick: Option<usize>, /// имя с первого шага входа; отправленный вход; вопрос «сохранить?»
    pub who: Option<(Url, String)>, pub pend: Option<(Ask, Instant)>, pub ask: Option<Ask>,
}
/// Вход, который можно сохранить; change — меняется пароль уже сохранённого
#[derive(Clone)]
pub struct Ask { pub site: String, pub user: String, pub pass: String, pub change: bool }
/// Сколько секунд крутится значок загрузки: бывают страницы, которые догружают что-нибудь без конца, и ради значка перерисовывалось бы всё окно
pub const LONG: f32 = 10.0;
impl Tab {
    pub fn spins(&self) -> bool { self.loading && self.t0.elapsed().as_secs_f32() < LONG }
    pub fn start(&self) -> bool { self.url.scheme == "aska" && self.url.host == "start" }
    pub fn internal(&self) -> bool { self.url.scheme == "aska" }
    pub fn name(&self) -> String { if self.start() && self.target.is_none() { "Новая вкладка".into() } else if !self.title.is_empty() { self.title.clone() } else { self.target.as_ref().unwrap_or(&self.url).display_host() } }
    pub fn shown(&self) -> &Url { self.target.as_ref().or(self.err.as_ref().map(|e| &e.0)).unwrap_or(&self.url) }
}
pub enum Drag { None, Bar(f32), Select, Tab(u64, f32, bool), Edit(Field) }
pub enum UpSt { Idle(String), Checking, Found(Release), Loading(u64, u64), Ready(String) }

pub struct App {
    pub h: HWND, pub g: Gfx, pub ui: Ui, pub w: f32, pub hh: f32, pub cfg: Cfg, pub st: Store, pub tabs: Vec<Tab>, pub cur: usize, pub ids: u64, pub closed: Vec<Entry>,
    pub acts: Vec<WinAct>, pub dirty: bool, pub iconic: bool, pub zoomed: bool, /// весь экран; его попросила страница
    pub full: bool, pub fpage: bool, pub active: bool, pub last: Instant, pub anim: bool,
    pub hots: Vec<(Hot, R)>, pub hover: Hot, pub press: Hot, pub mouse: (f32, f32), pub phit: Option<usize>, pub drag: Drag, /// кнопка нажата над страницей; курсор над ней; автоповтор клавиши
    pub held: bool, pub inside: bool, pub rep: bool,
    pub focus: Option<Field>, pub ed: [Edit; 4], pub blink: Instant, pub sugg: Vec<(String, String, bool)>, pub spick: Option<usize>, pub typed: String,
    pub menu: Option<Menu>, pub find: bool, pub fhits: Vec<(Spot, Spot)>, pub fcur: usize, pub ffrom: f32, pub toast: Option<(String, Instant)>, pub dlg: Option<Instant>,
    pub vault: Vault, /// когда убрать пароль из буфера обмена и номер его содержимого
    pub sure: Option<Instant>, pub asked: Option<Sure>, pub wipe: Option<(Instant, u32)>, /// страница, с которой открыли отчёт об ошибке
    pub from: Option<Url>, pub report: String, pub art: Art, /// верхняя панель: видимая доля, сдвиг при выезде, до какого времени показана, стеклянная ли
    pub bar: f32, pub slide: f32, pub peek: Instant, /// когда курсор двигался и летит ли он к верхнему краю
    pub since: Option<Instant>, pub sent: Option<Instant>, pub moved: Instant, pub rush: bool, pub clear: bool, pub dl: Arc<Manager>, pub up: UpSt, /// найденное обновление
    pub rel: Option<Release>, pub next_up: Instant, pub key: String, pub favs: HashMap<String, Option<Arc<Img>>>, pub tick: Instant, pub saved_note: bool, pub hz: f32, pub flush: Instant, pub born: Instant, pub title: String,
}
fn u(s: &str) -> Url { Url::parse(s).unwrap_or_default() }
fn random() -> String { use std::hash::{BuildHasher, Hasher}; (0..2).map(|_| format!("{:016x}", std::collections::hash_map::RandomState::new().build_hasher().finish())).collect() }

impl App {
    pub fn new(h: HWND, w: u32, hh: u32, scale: f32, cfg: Cfg, link: &str, restore: bool) -> Result<App> {
        let mut g = Gfx::new(Some(h), w, hh, scale)?;
        let hz = unsafe { use windows::Win32::Graphics::Gdi::*; let mut m = DEVMODEW { dmSize: std::mem::size_of::<DEVMODEW>() as u16, ..Default::default() }; if EnumDisplaySettingsW(None, ENUM_CURRENT_SETTINGS, &mut m).as_bool() && m.dmDisplayFrequency > 30 { m.dmDisplayFrequency as f32 } else { 60.0 } };
        // Больше ~100 кадров в секунду глазу для кнопок не нужно
        g.interval = (hz / 100.0).floor().clamp(1.0, 4.0) as u32;
        let dl = Manager::new(|| post(Msg::Dl));
        dl.restore(&cfg.dir, true);
        let now = Instant::now();
        aska::cache::disk(cfg.sites); if cfg.sites { net::load_cookies(); aska::js::bind::load_storage(); } aska::js::idb::keep(cfg.sites);
        let mut a = App { since: None, sent: None, h, g, ui: Ui::new(), w: w as f32 / scale, hh: hh as f32 / scale, st: Store::load(), tabs: vec![], cur: 0, ids: 0, closed: vec![], acts: vec![], dirty: true, iconic: false, zoomed: false, full: false, fpage: false, active: true, last: now, anim: false, hots: vec![], hover: Hot::None, press: Hot::None, mouse: (-9e3, -9e3), phit: None, drag: Drag::None, held: false, inside: false, rep: false, focus: None, ed: Default::default(), blink: now, sugg: vec![], spick: None, typed: String::new(), menu: None, find: false, fhits: vec![], fcur: 0, ffrom: 0.0, toast: None, dlg: None, vault: Vault::load(), sure: None, asked: None, wipe: None, from: None, report: String::new(), art: Art::new(), bar: 1.0, slide: 0.0, peek: now + Duration::from_secs(2), moved: now, rush: false, clear: false, dl, up: UpSt::Idle("Проверка ещё не проводилась".into()), rel: None, next_up: now + Duration::from_secs(6), key: random(), favs: HashMap::new(), tick: now, saved_note: false, hz, flush: now, born: now, title: String::new(), cfg };
        a.paint_theme();
        if a.cfg.session || restore { for x in session() { let i = a.add(u("aska://start"), true); a.tabs[i].hist = vec![Entry { url: x.clone(), title: String::new(), sy: 0.0, doc: 0, idx: 0 }]; a.tabs[i].url = x; a.tabs[i].asleep = true; } }
        if let Some(l) = Self::external(link) { let i = a.add(u("aska://start"), false); a.go(i, l, None, None, false, Nav::New); }
        else if a.tabs.is_empty() { a.add(u("aska://start"), false); }
        a.cur = a.tabs.len() - 1; a.wake();
        Ok(a)
    }
    /// Ссылки извне: только http(s)
    fn external(s: &str) -> Option<Url> { from_user_input(s).filter(|u| u.is_web()) }
    pub fn open_external(&mut self, s: &str) { if let Some(x) = Self::external(s) { let i = self.add(u("aska://start"), false); self.go(i, x, None, None, false, Nav::New); } }

    // ---------- Вкладки ----------
    pub fn tab(&self) -> &Tab { &self.tabs[self.cur] }
    pub fn tabm(&mut self) -> &mut Tab { &mut self.tabs[self.cur] }
    pub fn add(&mut self, url: Url, bg: bool) -> usize {
        self.ids += 1;
        let t = Tab { rolls: Default::default(), id: self.ids, gen: 0, hist: vec![Entry { url: url.clone(), title: String::new(), sy: 0.0, doc: 0, idx: 0 }], url, title: String::new(), target: None, eng: None, list: None, stale: false, fresh: false, at: 0, nav: Nav::New, sy: 0.0, to: 0.0, loading: false, t0: Instant::now(), blocked: 0, focus: false, typed: false, zoom: 1.0, sel: None, used: Instant::now(), size: (0.0, 0.0), err: None, asleep: false, docs: 1, live: 0, sent: 0.0, scripted: false, seen: true, field: None, here: false, shut: false, pick: None, who: None, pend: None, ask: None };
        self.ui.set(("tw", t.id), 0.0);
        let i = if self.tabs.is_empty() { 0 } else if bg { (self.cur + 1..self.tabs.len()).find(|&i| self.tabs[i].hist.len() > 1 || self.tabs[i].start()).unwrap_or(self.tabs.len()) } else { self.tabs.len() };
        self.tabs.insert(i, t);
        if !bg { self.switch(i); }
        self.dirty = true;
        i
    }
    pub fn switch(&mut self, i: usize) {
        if i >= self.tabs.len() { return; }
        if self.fpage && i != self.cur { self.set_full(false, false); }
        self.tabm_blur(); self.cur = i; self.menu = None; self.find = false; self.fhits.clear(); self.phit = None; self.drag = Drag::None;
        self.unfocus(); self.wake(); self.dirty = true; self.peek = Instant::now() + Duration::from_millis(1200);
        if !self.tab().start() { self.art.free(); }
    }
    fn tabm_blur(&mut self) { if self.cur < self.tabs.len() { let t = &mut self.tabs[self.cur]; t.used = Instant::now(); if t.focus { if let Some(e) = &t.eng { e.send(Cmd::Blur); } } } }
    fn wake(&mut self) { let i = self.cur; self.tabs[i].used = Instant::now(); if self.tabs[i].asleep { self.tabs[i].asleep = false; let (at, x) = (self.tabs[i].at, self.tabs[i].hist[self.tabs[i].at].url.clone()); self.go(i, x, None, None, false, Nav::Pos(at)); } }
    pub fn close(&mut self, id: u64) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else { return };
        if i == self.cur && self.fpage { self.set_full(false, false); }
        let t = self.tabs.remove(i);
        if t.url.is_web() { self.closed.push(Entry { url: t.url.clone(), title: t.title.clone(), sy: t.sy, doc: 0, idx: 0 }); if self.closed.len() > 30 { self.closed.remove(0); } }
        drop(t); self.room();
        if self.tabs.is_empty() { self.cur = 0; self.add(u("aska://start"), false); return; }
        if i < self.cur || self.cur >= self.tabs.len() { self.cur = self.cur.saturating_sub(1); }
        let c = self.cur; self.switch(c);
    }
    /// Запас готовых картинок — по числу открытых страниц; закрытая вкладка не оставляет свои в памяти
    fn room(&mut self) { self.quota(); self.g.tidy(); self.dirty = true; }
    fn quota(&mut self) { self.g.most = (24 * (1 + self.tabs.iter().filter(|t| t.eng.is_some() && t.url.is_web()).count())).min(96) << 20; }
    pub fn reopen(&mut self) { if let Some(e) = self.closed.pop() { let i = self.add(u("aska://start"), false); self.go(i, e.url, None, None, false, Nav::New); } }
    pub fn top(&self) -> f32 { if self.full || self.cfg.hide { 0.0 } else { crate::draw::TOP } }
    pub fn view(&self) -> R { R::new(0.0, self.top(), self.w, (self.hh - self.top()).max(1.0)) }
    /// Весь экран: page — по просьбе страницы, иначе клавишей F11
    pub fn set_full(&mut self, on: bool, page: bool) {
        if self.full != on { self.full = on; self.acts.push(WinAct::Full(on)); self.menu = None; self.dirty = true; if on { self.say(String::from(if page { "Чтобы выйти из полного экрана, нажмите Esc" } else { "Чтобы вернуть окно, нажмите F11" })); } }
        if !on && std::mem::take(&mut self.fpage) { if let Some(e) = &self.tab().eng { e.send(Cmd::Full(false)); } } if on { self.fpage = page; }
    }
    fn opts(&self) -> Opts { Opts { dark: self.cfg.dark, block: self.cfg.block, images: self.cfg.images, js: self.cfg.js, row: self.cfg.row } }
    fn engine(&mut self, i: usize) {
        let v = self.view(); let o = self.opts(); let t = &mut self.tabs[i];
        let size = (v.w / t.zoom, v.h / t.zoom);
        if t.eng.is_none() { t.gen += 1; let (id, gen) = (t.id, t.gen); t.eng = Some(Engine::closed(o, size.0, size.1, move |e| post(Msg::Ev(id, gen, e)))); t.size = size; t.seen = true; }
    }
    /// Сообщает движкам новый размер: сразу видимой вкладке, остальным при переключении
    pub fn fit(&mut self) { let v = self.view(); let t = self.tabm(); let s = (v.w / t.zoom, v.h / t.zoom); if t.size != s { t.size = s; if let Some(e) = &t.eng { e.send(Cmd::Resize(s.0, s.1)); } } }

    // ---------- Навигация ----------
    pub fn go(&mut self, i: usize, url: Url, post: Option<(String, Vec<u8>)>, referrer: Option<Url>, http: bool, nav: Nav) {
        if url.scheme == "aska" { self.internal(i, url, nav); return; }
        if !url.is_web() { self.say(format!("ASKA не открывает ссылки «{}:»", url.scheme.chars().take(20).collect::<String>())); return; }
        let t = &mut self.tabs[i];
        // Переход внутри страницы
        if post.is_none() && nav == Nav::New && url.fragment.is_some() && !t.internal() && t.list.is_some() && url.without_fragment() == t.url.without_fragment() {
            if let Some(e) = &t.eng { e.send(Cmd::Hash(url.clone())); } if t.scripted { return; }
            let y = Self::anchor(t, &url); t.hist[t.at].sy = t.sy; t.hist.truncate(t.at + 1); let doc = t.hist[t.at].doc; t.hist.push(Entry { url: url.clone(), title: t.title.clone(), sy: y, doc, idx: 0 }); t.at += 1; t.url = url; t.to = y; self.dirty = true; return;
        }
        t.hist[t.at].sy = t.sy; t.nav = nav; t.target = Some(url.clone()); t.loading = true; t.t0 = Instant::now(); t.asleep = false;
        self.engine(i);
        self.tabs[i].eng.as_ref().unwrap().send(Cmd::Load { url, post, referrer, allow_http: http });
        self.dirty = true;
    }
    fn anchor(t: &Tab, url: &Url) -> f32 { let Some(l) = &t.list else { return 0.0 }; url.fragment.as_ref().and_then(|f| l.anchors.get(f).or_else(|| l.anchors.get(&percent_decode(f)))).copied().unwrap_or(0.0) }
    /// Открыть по действию на странице i. Служебные адреса доступны только служебным страницам.
    pub fn follow(&mut self, i: usize, url: Url, post: Option<(String, Vec<u8>)>) {
        let own = self.tabs[i].internal();
        if url.scheme == "aska" {
            if !own { return; }
            if url.host == "do" { let p = url.path.trim_start_matches('/').to_string(); if let Some((k, c)) = p.split_once('/') { if k == self.key { let q = post.map(|p| String::from_utf8_lossy(&p.1).into_owned()).or(url.query).unwrap_or_default(); self.command(i, c, &q); } } return; }
        }
        let r = (!own).then(|| self.tabs[i].url.clone());
        self.go(i, url, post, r, false, Nav::New);
    }
    pub fn internal(&mut self, i: usize, url: Url, nav: Nav) {
        if url.host == "start" {
            let t = &mut self.tabs[i];
            t.eng = None; t.gen += 1; t.list = None; t.target = None; t.loading = false; t.err = None; t.title.clear(); t.focus = false; t.hist[t.at].sy = t.sy; t.nav = nav; t.sy = 0.0; t.to = 0.0; t.blocked = 0;
            self.commit(i, url, String::new()); return;
        }
        let Some(html) = self.html(&url, i) else { self.internal(i, u("aska://start"), nav); return };
        self.engine(i);
        let t = &mut self.tabs[i];
        if nav != Nav::Refresh { t.hist[t.at].sy = t.sy; t.err = None; }
        t.nav = nav; t.target = None;
        t.eng.as_ref().unwrap().send(Cmd::Html { url, html });
    }
    fn html(&self, url: &Url, i: usize) -> Option<String> {
        let q = |k: &str| param(url.query.as_deref().unwrap_or(""), k);
        Some(match url.host.as_str() {
            "downloads" => pages::downloads(&self.dl.list.lock().unwrap().clone(), &self.key, &self.cfg.dir.display().to_string()),
            "history" => pages::history(&self.st, &self.key, &q("q")), "bookmarks" => pages::bookmarks(&self.st, &self.key), "notes" => pages::notes(&self.st, &self.key, self.saved_note),
            "passwords" => { let ok = self.sure(); pages::passwords(&self.vault, &self.key, &|k| if !ok && matches!(k, "show" | "edit") { String::new() } else { q(k) }, self.cfg.passwords) },
            "bugs" => pages::bugs(&self.key, self.from.as_ref(), q("done") == "1", &about()),
            "updates" => pages::updates(&self.key, &self.up_text(), self.rel.as_ref(), if let UpSt::Loading(a, b) = self.up { Some((a, b)) } else { None }, matches!(self.up, UpSt::Ready(_))),
            "settings" => pages::settings(&self.cfg, &self.key, &self.up_text()),
            "error" => { let e = self.tabs[i].err.as_ref()?; pages::error(&e.0, &e.1, &self.key) } "crash" => pages::crashed(&self.key),
            _ => return None,
        })
    }
    pub fn refresh(&mut self, host: &str) { for i in 0..self.tabs.len() { if self.tabs[i].internal() && self.tabs[i].url.host == host && i == self.cur { let x = self.tabs[i].url.clone(); self.internal(i, x, Nav::Refresh); } } }
    /// Открыть служебную страницу: в текущей пустой вкладке или в новой
    pub fn page(&mut self, host: &str) {
        if let Some(i) = self.tabs.iter().position(|t| t.internal() && t.url.host == host) { self.switch(i); self.refresh(host); return; }
        let i = if self.tab().start() || self.tab().internal() { self.cur } else { self.add(u("aska://start"), false) };
        self.internal(i, u(&format!("aska://{host}")), Nav::New);
    }
    fn commit(&mut self, i: usize, mut url: Url, title: String) {
        let t = &mut self.tabs[i];
        if t.nav == Nav::Refresh && t.internal() { t.title = title; return; }
        let error = url.scheme == "aska" && url.host == "error";
        if url.fragment.is_none() { url.fragment = t.target.as_ref().and_then(|x| x.fragment.clone()); }
        let real = if error { t.err.as_ref().map(|e| e.0.clone()).unwrap_or(url.clone()) } else { url.clone() };
        let same = t.hist[t.at].url == real || (t.hist.len() == 1 && t.start() && t.hist[0].url.host == "start" && !real.is_web() && false);
        match t.nav { Nav::Pos(p) if p < t.hist.len() => { t.at = p; t.hist[p].url = real; t.hist[p].title = title.clone(); } _ if same => { t.hist[t.at].title = title.clone(); } _ => { t.hist.truncate(t.at + 1); t.hist.push(Entry { url: real, title: title.clone(), sy: 0.0, doc: 0, idx: 0 }); t.at += 1; if t.hist.len() > 200 { t.hist.remove(0); t.at -= 1; } } }
        if !error { t.err = None; }
        t.docs += 1; t.live = t.docs; t.hist[t.at].doc = t.docs; t.hist[t.at].idx = 0; t.sent = 0.0; t.scripted = false;
        t.nav = Nav::New; t.title = title.clone(); t.target = None; t.stale = true; t.fresh = true; t.sel = None; t.blocked = 0; t.focus = false; t.typed = false; t.field = None; t.here = false; t.shut = false; t.rolls.clear();
        let web = url.is_web(); t.url = url.clone();
        if web && self.cfg.history { self.st.visit(&url, &title); }
        if i == self.cur { self.phit = None; self.fhits.clear(); if self.focus == Some(Field::Home) || (self.focus == Some(Field::Addr) && !self.tab().start()) { self.unfocus(); } if !self.tab().start() { self.art.free(); } }
        // Ответ о новой версии мог прийти, пока страница открывалась
        if !web && url.host == "updates" { self.refresh("updates"); }
        self.dirty = true;
    }
    pub fn hist_step(&mut self, d: i32) { let t = self.tab(); let p = t.at as i32 + d; if p < 0 || p as usize >= t.hist.len() { return; } let (i, x) = (self.cur, t.hist[p as usize].url.clone());
        // Страница сама создала эту запись: ей и переключаться
        if t.live > 0 && t.hist[p as usize].doc == t.live && t.hist[t.at].doc == t.live && !t.loading { let idx = t.hist[p as usize].idx; let t = self.tabm(); t.hist[t.at].sy = t.sy; t.at = p as usize; t.url = x.clone(); t.to = t.hist[t.at].sy; if t.scripted { if let Some(e) = &t.eng { e.send(Cmd::Pop(x, idx)); } } self.dirty = true; return; }
        self.go(i, x, None, None, false, Nav::Pos(p as usize)); }
    pub fn reload(&mut self) { let i = self.cur; let t = self.tab(); if t.loading { if let Some(e) = &t.eng { e.send(Cmd::Stop); } let t = self.tabm(); t.loading = false; t.target = None; self.dirty = true; return; } let (p, x) = (t.at, t.hist[t.at].url.clone()); if x.host == "start" && !x.is_web() { return; } self.go(i, x, None, None, false, Nav::Pos(p)); }
    /// Ввод из адресной строки или поиска
    pub fn enter(&mut self, s: &str, new: bool) {
        if s.trim().is_empty() { return; }
        let x = from_user_input(s).unwrap_or_else(|| self.cfg.search(s.trim()));
        if x.scheme == "aska" && x.host == "do" { return; }
        let i = if new { self.add(u("aska://start"), false) } else { self.cur };
        self.unfocus(); self.go(i, x, None, None, false, Nav::New);
    }
    pub fn open_bg(&mut self, x: Url) { if !x.is_web() { return; } let c = self.cur; let r = (!self.tab().internal()).then(|| self.tab().url.clone()); let i = self.add(u("aska://start"), true); self.go(i, x, None, r, false, Nav::New); self.cur = c + (i <= c) as usize; }

    // ---------- События ----------
    pub fn drain(&mut self) { let _p = aska::perf("события");
        let v = std::mem::take(&mut *Q.lock().unwrap());
        for m in v { match m {
            Msg::Ev(id, gen, e) => if let Some(i) = self.tabs.iter().position(|t| t.id == id && t.gen == gen) { self.event(i, e); },
            Msg::Pix(id, p) => { if let Some(p) = p { self.g.upload(id, &p); self.dirty = true; } }
            Msg::Dl => { self.refresh("downloads"); self.dirty = true; }
            Msg::Up(x) => self.updated(x), Msg::Who(w) => self.known(w),
        } }
    }
    fn event(&mut self, i: usize, e: Ev) {
        match e {
            Ev::Loading(_) => {}
            Ev::Commit { url, title } => { if i == self.cur && self.fpage { self.fpage = false; self.set_full(false, false); } self.commit(i, url, title); self.quota(); }
            Ev::List(l) => { let _p = aska::perf("приём");
                let v = self.view(); let t = &mut self.tabs[i];
                t.scripted = l.js; t.list = Some(l); t.stale = false;
                let max = (t.list.as_ref().unwrap().h - v.h / t.zoom).max(0.0);
                if t.fresh { t.fresh = false; let mut y = t.hist[t.at].sy; if y == 0.0 { y = Self::anchor(t, &t.url); } t.hist[t.at].sy = y; t.sy = y.min(max); t.to = t.sy; }
                else if t.loading && t.sy == t.to && t.hist[t.at].sy > t.sy && t.sy < max && t.t0.elapsed() < Duration::from_secs(4) && t.sy > 0.0 { t.sy = t.hist[t.at].sy.min(max); t.to = t.sy; }
                t.to = t.to.min(max); t.sy = t.sy.min(max);
                if i == self.cur { if let Some(t) = self.sent.take() { aska::meter("страница", t.elapsed().as_secs_f32() * 1e3); } self.phit = None; self.dirty = true; if self.find { self.search(false); } let m = self.mouse; self.hover_page(m); }
            }
            Ev::Done => { let t = &mut self.tabs[i]; t.loading = false; if t.target.is_some() { t.target = None; } self.dirty = true; let x = t.url.clone(); if x.is_web() { self.favicon(i, &x); } }
            Ev::Failed { err, .. } => { let t = &mut self.tabs[i]; let x = t.target.clone().unwrap_or(t.url.clone()); let nav = t.nav; t.loading = false; if err == NetErr::Cancelled { t.target = None; return; } t.err = Some((x, err)); if let Some(html) = self.html(&u("aska://error"), i) { let t = &mut self.tabs[i]; t.nav = nav; t.eng.as_ref().unwrap().send(Cmd::Html { url: u("aska://error"), html }); } self.dirty = true; }
            Ev::Download { url, name, referrer, .. } => { let own = self.tabs[i].hist.len() == 1 && self.tabs[i].start() && self.tabs.len() > 1 && i != self.cur; let id = self.tabs[i].id; { let t = &mut self.tabs[i]; t.loading = false; t.target = None; } self.save(url, name, referrer); if own { self.close(id); } }
            Ev::Navigate { url, post, replace } => { if replace && self.tabs[i].hist.len() > 1 && url.is_web() && !self.tabs[i].internal() { let r = Some(self.tabs[i].url.clone()); let p = self.tabs[i].at; self.go(i, url, post, r, false, Nav::Pos(p)); } else { self.follow(i, url, post); } }
            Ev::Title(s) => { let t = &mut self.tabs[i]; t.title = s.clone(); let at = t.at; t.hist[at].title = s; self.dirty = true; }
            Ev::Hist { url, replace, idx } => { let t = &mut self.tabs[i]; let doc = t.live; let e = Entry { url: url.clone(), title: t.title.clone(), sy: t.sy, doc, idx }; if replace { let at = t.at; t.hist[at] = e; } else { let at = t.at; t.hist[at].sy = t.sy; t.hist.truncate(at + 1); t.hist.push(e); t.at += 1; if t.hist.len() > 200 { t.hist.remove(0); t.at -= 1; } } t.url = url.clone(); let s = t.title.clone(); if self.cfg.history && !replace && url.is_web() { self.st.visit(&url, &s); } self.dirty = true; }
            Ev::Go(n) => if n == 0 { let t = &self.tabs[i]; let (p, x) = (t.at, t.url.clone()); self.go(i, x, None, None, false, Nav::Pos(p)); } else if i == self.cur { self.hist_step(n); },
            Ev::Scroll(y, smooth) => { let v = self.view(); let t = &mut self.tabs[i]; let max = t.list.as_ref().map(|l| (l.h - v.h / t.zoom).max(0.0)).unwrap_or(f32::MAX); t.to = y.clamp(0.0, max.max(y.min(1e7))); if !smooth { t.sy = t.to; t.sent = t.sy; } self.dirty = true; }
            Ev::Open(x, bg) => if x.is_web() && i == self.cur { let r = Some(self.tabs[i].url.clone()); let c = self.cur; let n = self.add(u("aska://start"), bg); self.go(n, x, None, r, false, Nav::New); if bg { self.cur = c + (n <= c) as usize; } },
            Ev::Say(s) => if i == self.cur { let s: String = s.chars().take(160).collect(); self.say(s); },
            Ev::Held => if i == self.cur { if let Drag::Select = self.drag { self.drag = Drag::None; self.tabs[i].sel = None; self.dirty = true; } },
            Ev::Roll(_, dy) => { let late = self.tabs[i].rolls.pop_front().is_some_and(|r| r.2); if i == self.cur && !late && dy != 0.0 { let z = self.tab().zoom; self.scroll(dy * z); } }
            Ev::Unkey(k, m) => if i == self.cur && self.focus.is_none() { self.plain(windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(k), m); },
            Ev::Menu { node, items, sel } => if i == self.cur { let (x, y) = self.mouse; let v = items.into_iter().enumerate().map(|(k, t)| Mi { on: Some(k == sel), ..mi(&t, "", Do::Choose(node, k)) }).collect(); self.open_menu(v, x - 20.0, y + 10.0, false, Hot::Page); if let Some(m) = &mut self.menu { m.skip = sel.saturating_sub(5); } },
            Ev::Sign(s) => self.sign(i, s),
            Ev::Focus(on) => { self.tabs[i].focus = on; if !on { self.tabs[i].field = None; } self.blink = Instant::now(); if on && i == self.cur { self.focus = None; self.sugg.clear(); } self.dirty = true; }
            Ev::Blocked(n) => { self.tabs[i].blocked = n; self.dirty = true; }
            Ev::Post(_) | Ev::Seal(..) | Ev::Top(..) => {}
            Ev::Pix(id, p) => { if let Some(p) = p { self.g.upload(id, &p); self.dirty = true; } }
            Ev::Film(id, p) => { self.g.film(id, p); if i == self.cur { self.dirty = true; } }
            Ev::Full(on) => if i == self.cur && (on || self.fpage) { if !on { self.fpage = false; } self.set_full(on, on); } else if on { if let Some(e) = &self.tabs[i].eng { e.send(Cmd::Full(false)); } },
            Ev::Icon(h, p) => { self.favs.insert(h, p.map(|p| Arc::new(Img::raw(aska::img::next_id(), p)))); self.dirty = true; }
            Ev::Copy(s) => crate::input::clip_set(self.h, &s),
            Ev::Crashed => { let t = &mut self.tabs[i]; t.eng = None; t.loading = false; t.list = None; t.target = None; let nav = Nav::Pos(t.at); self.engine(i); if let Some(html) = self.html(&u("aska://crash"), i) { let t = &mut self.tabs[i]; t.nav = nav; let real = t.hist[t.at].url.clone(); t.err = Some((real, NetErr::Other("сбой".into()))); t.eng.as_ref().unwrap().send(Cmd::Html { url: u("aska://error"), html }); } }
        }
    }
    // ---------- Пароли ----------
    /// Адрес страницы, если на ней действует менеджер паролей
    pub fn pw_site(&self, i: usize) -> Option<String> { let t = &self.tabs[i]; if t.err.is_some() { return None; } site(&t.url) }
    fn sign(&mut self, i: usize, s: Sign) {
        self.dirty = true; let Some(site) = self.pw_site(i) else { return };
        match s {
            Sign::Field(n) => { let t = &mut self.tabs[i]; t.field = n; t.shut = false; t.pick = None; }
            Sign::Here(on) => {
                let t = &mut self.tabs[i]; let first = !std::mem::replace(&mut t.here, on);
                // Поле пароля исчезло — вход, видимо, удался. Осталось после перезагрузки — пароль не подошёл.
                if let Some((a, at)) = t.pend.take() { if !on && at.elapsed() < Duration::from_secs(120) { t.ask = Some(a); } }
                if on && first && self.cfg.passwords { if let Some(l) = self.vault.auto(&site) { self.login(i, l, false); } }
            }
            Sign::Sent(user, pass) => {
                let url = self.tabs[i].url.clone(); let t = &mut self.tabs[i];
                if pass.is_empty() { t.who = Some((url, user)); return; }
                let user = if user.is_empty() { t.who.as_ref().filter(|w| w.0.site() == url.site()).map(|w| w.1.clone()).unwrap_or_default() } else { user };
                if !self.cfg.passwords || !self.vault.rule(&site).save { return; }
                t.pend = self.vault.news(&site, &user, &pass).map(|change| (Ask { site, user, pass, change }, Instant::now()));
            }
        }
    }
    /// Отдать странице выбранный вход; field — в поле с курсором, иначе в первое поле пароля
    pub fn login(&mut self, i: usize, id: u64, field: bool) {
        let Some(site) = self.pw_site(i) else { return }; let Some(l) = self.vault.get(id).filter(|l| l.site == site).cloned() else { return };
        let t = &mut self.tabs[i]; t.shut = true; t.typed = true; if let Some(e) = &t.eng { e.send(Cmd::Fill { site, node: t.field.filter(|_| field), user: l.user, pass: l.pass }); } self.dirty = true;
    }
    /// Записи под полем входа; пусто — подсказка не нужна
    pub fn hints(&self) -> Vec<Login> { let t = self.tab(); if t.field.is_none() || t.shut || !t.focus || !self.cfg.passwords || self.menu.is_some() { return vec![]; } let Some(s) = self.pw_site(self.cur) else { return vec![] }; if !self.vault.rule(&s).hint { return vec![]; } self.vault.of(&s).into_iter().take(5).cloned().collect() }
    pub fn answer(&mut self, h: Hot) {
        let Some(a) = self.tabm().ask.take() else { return };
        let ok = match h { Hot::AskYes => { let ok = self.vault.put(&a.site, &a.user, &a.pass); if ok { self.say("Пароль сохранён"); } ok } Hot::AskNever => { let r = Rule { save: false, ..self.vault.rule(&a.site) }; let ok = self.vault.set_rule(&a.site, r); if ok { self.say("Для этого сайта больше не спрошу"); } ok } _ => true };
        self.kept(ok); self.refresh("passwords");
    }
    pub fn kept(&mut self, ok: bool) { if !ok { self.say(if self.vault.broken { "Файл паролей не читается: он зашифрован другой учётной записью Windows" } else { "Не удалось записать пароли на диск" }); } }
    /// Пароль в буфере обмена не попадает в журнал Windows и исчезает через минуту
    pub fn copy_secret(&mut self, s: &str) { let n = crate::input::clip_secret(self.h, s); self.wipe = Some((Instant::now() + Duration::from_secs(60), n)); self.say("Пароль скопирован, через минуту сотру его из буфера обмена"); }
    /// Значок загружает и распаковывает процесс самой страницы
    fn favicon(&mut self, i: usize, x: &Url) {
        if !self.cfg.images || self.favs.contains_key(&x.host) { return; }
        self.favs.insert(x.host.clone(), None);
        if let Some(e) = &self.tabs[i].eng { e.send(Cmd::Icon(x.clone())); }
    }
    pub fn say(&mut self, s: impl Into<String>) { self.toast = Some((s.into(), Instant::now())); self.dirty = true; }
    pub fn save(&mut self, url: Url, name: Option<String>, referrer: Option<Url>) { let d = self.dl.add(url, name, referrer, &self.cfg.dir.clone()); self.say(format!("Загружается: {}", d.name())); }

    // ---------- Подтверждение Windows ----------
    /// Подтверждение действует пять минут
    fn sure(&self) -> bool { !self.cfg.hello || self.sure.is_some_and(|t| t.elapsed() < Duration::from_secs(300)) }
    pub fn guard(&mut self, a: Sure) {
        if self.sure() { return self.allowed(a); } if self.asked.replace(a.clone()).is_some() { return; }
        let h = self.h.0 as isize; let why = match a { Sure::See(..) => "ASKA просит подтвердить, что это вы, чтобы показать сохранённый пароль", Sure::Copy(_) => "ASKA просит подтвердить, что это вы, чтобы скопировать сохранённый пароль", Sure::Export => "ASKA просит подтвердить, что это вы, чтобы записать все пароли в файл", Sure::Off => "ASKA просит подтвердить, что это вы, чтобы показывать пароли без подтверждения" };
        std::thread::spawn(move || post(Msg::Who(crate::who::ask(h, why))));
    }
    fn known(&mut self, w: crate::who::Who) {
        use crate::who::Who; let Some(a) = self.asked.take() else { return };
        if w == Who::No { self.refresh("settings"); self.say("Windows не подтвердила, что это вы"); return; }
        self.sure = Some(Instant::now()); self.allowed(a); if w == Who::Unset { self.say("В Windows не настроен PIN, поэтому пароль открыт без подтверждения"); }
    }
    fn allowed(&mut self, a: Sure) {
        match a {
            Sure::See(k, id) => { let i = self.cur; if self.tab().internal() && self.tab().url.host == "passwords" { self.internal(i, u(&format!("aska://passwords?{k}={id}")), Nav::New); } }
            Sure::Copy(id) => if let Some(l) = self.vault.get(id).cloned() { self.copy_secret(&l.pass); },
            Sure::Export => self.acts.push(WinAct::File("pass", true)),
            Sure::Off => { self.cfg.hello = false; self.applied("hello"); }
        }
    }
    // ---------- Перенос закладок и паролей ----------
    pub fn file(&mut self, k: &str, save: bool, p: &std::path::Path) {
        use aska::moves::*;
        if let Some(n) = k.strip_prefix("wall") {
            let b = match std::fs::metadata(p).and_then(|m| if m.len() > 32 << 20 { Err(std::io::Error::other("он больше 32 МБ")) } else { std::fs::read(p) }) { Ok(b) => b, Err(e) => return self.say(format!("Не удалось прочитать файл: {e}")) };
            // Проверяем, что файл открывается целиком, и держим свою копию: исходник можно удалить
            if Img::new(b.clone()).and_then(|i| i.decode(64, 64)).is_none() { return self.say("Не получилось открыть этот файл как картинку"); }
            if let Err(e) = std::fs::write(wall(), b) { return self.say(format!("Не удалось сохранить картинку: {e}")); }
            self.art.free(); self.cfg.wall = n.parse().unwrap_or(2); self.applied("wall"); return self.say("Картинка стоит на стартовой странице");
        }
        if save { let s = if k == "marks" { marks_out(&self.st.marks) } else { pass_out(&self.vault.logins) }; let r = std::fs::write(p, s); return self.say(match r { Err(e) => format!("Не удалось записать файл: {e}"), _ if k == "marks" => "Закладки сохранены в файл".into(), _ => "Пароли записаны в файл. Он не зашифрован, удалите его после переноса".to_string() }); }
        let s = match std::fs::metadata(p).and_then(|m| if m.len() > 32 << 20 { Err(std::io::Error::other("он слишком большой")) } else { std::fs::read(p) }) { Ok(b) => String::from_utf8_lossy(&b).into_owned(), Err(e) => return self.say(format!("Не удалось прочитать файл: {e}")) };
        let told = |a: usize, b: usize| format!("Добавлено: {a}{}", if b > 0 { format!(", уже были: {b}") } else { String::new() });
        if k == "marks" { let l = marks_in(&s); if l.is_empty() { return self.say("В этом файле нет закладок"); } let (a, b) = self.st.take_marks(l); self.say(told(a, b)); return self.refresh("bookmarks"); }
        let Some((l, bad)) = pass_in(&s) else { return self.say("Это не похоже на файл с паролями: нужны столбцы url, username и password") };
        match self.vault.take(l) { None => self.kept(false), Some((a, b)) => { self.say(told(a, b) + &if bad > 0 { format!(", не подошли: {bad}") } else { String::new() }); let i = self.cur; if self.tab().internal() && self.tab().url.host == "passwords" { self.internal(i, u("aska://passwords"), Nav::New); } } }
    }
    // ---------- Команды служебных страниц ----------
    fn command(&mut self, i: usize, c: &str, q: &str) {
        let id = param(q, "id").parse::<u64>().unwrap_or(0);
        match c {
            "retry" => { let t = &self.tabs[i]; if let Some((x, _)) = t.err.clone() { let p = t.at; self.go(i, x, None, None, false, Nav::Pos(p)); } }
            "http" => if let Some(x) = Url::parse(&param(q, "u")).filter(|x| x.is_web()) { let p = self.tabs[i].at; self.go(i, x, None, None, true, Nav::Pos(p)); },
            "dl-pause" => { if let Some(d) = self.dl.get(id) { d.pause(); } self.refresh("downloads"); }
            "dl-go" => { if let Some(d) = self.dl.get(id) { self.dl.start(&d); } }
            "dl-del" => { self.dl.remove(id); self.refresh("downloads"); }
            "dl-clear" => { let v: Vec<u64> = self.dl.list.lock().unwrap().iter().filter(|d| d.state() == State::Done).map(|d| d.id).collect(); for x in v { self.dl.remove(x); } self.refresh("downloads"); }
            "dl-open" => if let Some(d) = self.dl.get(id).filter(|d| d.state() == State::Done) { shell("open", &d.path.display().to_string(), ""); },
            "dl-show" => if let Some(d) = self.dl.get(id) { shell("open", "explorer.exe", &format!("/select,\"{}\"", d.path.display())); },
            "dl-dir" => shell("open", &self.cfg.dir.display().to_string(), ""),
            "clear-history" => { self.st.clear_history(); self.refresh("history"); }
            "forget" => { self.st.forget(&param(q, "u"), param(q, "t").parse().unwrap_or(0)); self.refresh("history"); }
            "unmark" => { if let Some(x) = Url::parse(&param(q, "u")) { if self.st.marked(&x) { self.st.toggle_mark(&x, ""); } } self.refresh("bookmarks"); }
            "notes" => { self.st.save_notes(&param(q, "t").replace("\r\n", "\n")); self.saved_note = true; if let Some(e) = &self.tabs[i].eng { e.send(Cmd::Blur); } self.refresh("notes"); self.saved_note = false; }
            "glass" => { self.cfg.glass = param(q, "v").parse().ok().filter(|n| *n < 4).unwrap_or(0); self.applied("glass"); }
            "wall" => { let n: u8 = param(q, "v").parse().ok().filter(|n| *n < 3).unwrap_or(0); if n > 0 && (!param(q, "new").is_empty() || !wall().exists()) { self.acts.push(WinAct::File(if n == 1 { "wall1" } else { "wall2" }, false)); } else { self.cfg.wall = n; self.applied("wall"); } }
            "row" => self.row(param(q, "v").parse().unwrap_or(0)),
            "engine" => { self.cfg.engine = param(q, "v").parse().ok().filter(|&n: &usize| n < ENGINES.len()).unwrap_or(0); self.cfg.save(); self.refresh("settings"); }
            "set" => { let on = !param(q, "v").is_empty(); let k = param(q, "k"); if k == "hello" && !on && self.cfg.hello { return self.guard(Sure::Off); } if let Some(b) = self.cfg.flag(&k) { *b = on; } self.applied(&k); }
            "clear-data" => { net::clear_cookies(); aska::cache::clear(); aska::js::bind::clear_storage(); aska::host::cleared(); self.save_sites(); self.say("Данные сайтов очищены"); }
            "pick-dir" => self.acts.push(WinAct::PickDir),
            "pw-add" => { let (s, n, p) = (param(q, "s"), param(q, "n"), param(q, "p")); match from_user_input(&s).as_ref().and_then(site).filter(|_| !p.is_empty()) { Some(s) => { let ok = self.vault.put(&s, &n, &p); self.kept(ok); if ok { self.say("Пароль сохранён"); } self.internal(i, u("aska://passwords"), Nav::New); } None => self.say("Нужны адрес сайта и пароль") } }
            "pw-edit" => { let p = param(q, "p"); if p.is_empty() { self.say("Пароль не может быть пустым"); } else { let ok = self.vault.edit(id, &param(q, "n"), &p); self.kept(ok); if ok { self.say("Сохранено"); } self.internal(i, u("aska://passwords"), Nav::New); } }
            "bug" => {
                let t = param(q, "t"); if t.trim().is_empty() { self.say("Опишите, что случилось"); return; }
                let mut s = t.replace("\r\n", "\n").trim().to_string(); if let Some(x) = self.from.as_ref().filter(|_| !param(q, "u").is_empty()) { s += &format!("\n\nСтраница: {x}"); } s += &format!("\n\n{}", about());
                self.report = s.clone(); let head = t.trim().lines().next().unwrap_or("").chars().take(60).collect::<String>();
                let (link, whole) = pages::letter(&head, &s); if !whole { crate::input::clip_set(self.h, &s); }
                if !mail(&link) { crate::input::clip_set(self.h, &s); self.say("Почтовая программа не найдена. Текст отчёта скопирован"); } else if !whole { self.say("Отчёт длинный: вставьте его в письмо через Ctrl+V"); }
                self.internal(i, u("aska://bugs?done=1"), Nav::New);
            }
            "bug-copy" => { crate::input::clip_set(self.h, &self.report.clone()); self.say("Текст отчёта скопирован"); }
            "bug-addr" => { crate::input::clip_set(self.h, pages::MAIL); self.say("Адрес скопирован"); }
            "pw-del" => { let ok = self.vault.remove(id); self.kept(ok); self.internal(i, u("aska://passwords"), Nav::Refresh); self.say("Пароль удалён"); }
            "pw-copy" => self.guard(Sure::Copy(id)), "pw-see" => self.guard(Sure::See(if param(q, "k") == "edit" { "edit" } else { "show" }, id)),
            "pw-name" => if let Some(l) = self.vault.get(id) { crate::input::clip_set(self.h, &l.user); self.say("Имя скопировано"); },
            "pw-open" => if let Some(x) = self.vault.get(id).and_then(|l| Url::parse(&l.site)) { let n = self.add(u("aska://start"), false); self.go(n, x, None, None, false, Nav::New); },
            "pw-rule" => { let s = param(q, "s"); let mut r = self.vault.rule(&s); if let Some(b) = r.flag(&param(q, "k")) { *b = !param(q, "v").is_empty(); } let ok = Url::parse(&s).as_ref().and_then(site).as_deref() != Some(&s) || self.vault.set_rule(&s, r); self.kept(ok); self.refresh("passwords"); }
            "update" => { self.check(); self.refresh("updates"); }
            "upgrade" => { self.upgrade(); self.refresh("updates"); }
            "marks-in" => self.acts.push(WinAct::File("marks", false)), "marks-out" => if self.st.marks.is_empty() { self.say("Закладок пока нет"); } else { self.acts.push(WinAct::File("marks", true)); },
            "pw-in" => self.acts.push(WinAct::File("pass", false)), "pw-out" => if self.vault.logins.is_empty() { self.say("Сохранённых паролей нет"); } else { self.guard(Sure::Export); },
            _ => {}
        }
        self.dirty = true;
    }
    pub fn applied(&mut self, k: &str) { self.cfg.save(); if k == "dark" { self.paint_theme(); } if k == "hide" { self.fit(); if self.cfg.hide { self.peek = Instant::now() + Duration::from_secs(2); self.say("Панель скрыта. Чтобы её показать, ведите курсор к верхнему краю окна"); } } if k == "sites" { self.save_sites(); } if k == "history" && !self.cfg.history { self.st.clear_history(); } let o = self.opts(); for t in &self.tabs { if let Some(e) = &t.eng { e.send(Cmd::Opts(o.clone())); } } self.refresh("settings"); self.dirty = true; }
    fn paint_theme(&mut self) { set_light(!self.cfg.dark); self.acts.push(WinAct::Theme(self.cfg.dark)); self.dirty = true; }
    pub fn set_dir(&mut self, d: std::path::PathBuf) { self.cfg.dir = d; self.cfg.save(); self.refresh("settings"); }

    // ---------- Обновления ----------
    pub fn up_text(&self) -> String { match &self.up { UpSt::Idle(s) => s.clone(), UpSt::Checking => "Проверяю…".into(), UpSt::Found(r) => format!("Доступна версия {}", r.version), UpSt::Loading(a, b) => format!("Скачиваю обновление: {}%", a * 100 / (*b).max(1)), UpSt::Ready(v) => format!("Версия {v} установится после перезапуска") } }
    pub fn check(&mut self) { if !matches!(self.up, UpSt::Idle(_)) { return; } self.up = UpSt::Checking; self.next_up = Instant::now() + Duration::from_secs(6 * 3600); net::spawn(|| post(Msg::Up(match update::latest() { Ok(r) if update::newer(&r.version, net::VERSION) => Up::Found(r), Ok(r) => Up::Same(r.version), Err(e) => Up::Fail(e) }))); }
    pub fn upgrade(&mut self) {
        match &self.up {
            UpSt::Found(r) => { let r = r.clone(); self.up = UpSt::Loading(0, r.size); std::thread::spawn(move || { let to = update::exe().with_file_name("aska.new.exe"); let last = std::cell::Cell::new(0); let x = update::fetch(&r, &to, |a, b| { let p = a * 100 / b.max(1); if p != last.get() { last.set(p); post(Msg::Up(Up::Progress(a, b))); } }).and_then(|_| update::swap(&to)); post(Msg::Up(match x { Ok(()) => Up::Ready(r.version), Err(e) => Up::Fail(e) })); }); }
            UpSt::Ready(_) => { self.save_tabs(true); self.save_all(); self.acts.push(WinAct::Restart); }
            UpSt::Idle(_) => { self.check(); self.say("Проверяю обновления…"); }
            _ => {}
        }
        self.dirty = true;
    }
    fn updated(&mut self, x: Up) {
        self.up = match x {
            Up::Found(r) => { self.say(format!("Вышла ASKA {}. Нажмите на версию вверху, чтобы посмотреть, что нового", r.version)); self.rel = Some(r.clone()); UpSt::Found(r) }
            Up::Same(_) => { if self.toast.as_ref().is_some_and(|t| t.0.starts_with("Проверяю")) { self.say("У вас последняя версия"); } self.rel = None; UpSt::Idle("У вас последняя версия".into()) }
            Up::Fail(e) => { if self.toast.as_ref().is_some_and(|t| t.0.starts_with("Проверяю")) || matches!(self.up, UpSt::Loading(..)) { self.say(e.clone()); } UpSt::Idle(e) }
            Up::Progress(a, b) => UpSt::Loading(a, b),
            Up::Ready(v) => { self.say("Обновление готово, осталось перезапустить"); UpSt::Ready(v) }
        };
        self.refresh("settings"); self.refresh("updates"); self.dirty = true;
    }
    /// Сколько видео в ряду показывает YouTube
    pub fn row(&mut self, n: u8) { self.cfg.row = if aska::store::ROWS.contains(&n) { n } else { 0 }; self.applied("row"); }
    /// Центр обновлений; заодно узнаёт, нет ли новой версии
    pub fn news(&mut self) { self.check(); self.page("updates"); }

    // ---------- Окно ----------
    pub fn resize(&mut self, w: u32, h: u32) { let _p = aska::perf("размер окна"); if w == 0 || h == 0 { return; } let s = self.g.scale; if (self.w * s).round() as u32 == w && (self.hh * s).round() as u32 == h { return; } self.w = w as f32 / s; self.hh = h as f32 / s; if self.g.resize(w, h).is_err() { self.revive(); } self.menu = None; self.fit(); self.dirty = true; }
    pub fn set_scale(&mut self, s: f32) { let k = self.g.scale / s; self.w *= k; self.hh *= k; self.g.scale = s; self.dirty = true; }
    /// Видеодрайвер перезапустился: создаём всё заново
    pub fn revive(&mut self) { self.art.free(); let s = self.g.scale; let i = self.g.interval; for _ in 0..5 { if let Ok(mut g) = Gfx::new(Some(self.h), (self.w * s).round() as u32, (self.hh * s).round() as u32, s) { g.interval = i; self.g = g; self.dirty = true; return; } std::thread::sleep(Duration::from_millis(200)); } }
    pub fn trim(&mut self) { self.g.trim(); self.art.free(); unsafe { let _ = windows::Win32::System::Threading::SetProcessWorkingSetSize(windows::Win32::System::Threading::GetCurrentProcess(), usize::MAX, usize::MAX); } }
    pub fn activate(&mut self, on: bool) { self.active = on; if !on { self.menu = None; self.press = Hot::None; } self.blink = Instant::now(); self.dirty = true; }
    fn save_tabs(&self, force: bool) { if self.cfg.session || force { save_session(&self.tabs.iter().filter(|t| t.url.is_web()).map(|t| t.url.to_string()).collect::<Vec<_>>()); } }
    pub fn closing(&mut self, r: (i32, i32, i32, i32, bool)) { self.cfg.win = Some(r); self.cfg.save(); self.save_tabs(false); if !self.cfg.session { save_session(&[]); } }
    pub fn save_all(&mut self) { if let Some((_, n)) = self.wipe.take() { crate::input::clip_wipe(self.h, n); } self.st.flush(); self.save_sites(); aska::js::idb::save(true); self.dl.pause_all(); }
    fn save_sites(&self) { SITES.store(self.cfg.sites, Relaxed); store_sites(); }
    /// То же в стороне от окна: чем больше сайты накопили, тем дольше шифруется и пишется, и окно на это время замирало
    fn save_soon(&self) { static BUSY: AtomicBool = AtomicBool::new(false); SITES.store(self.cfg.sites, Relaxed); if !BUSY.swap(true, Relaxed) && std::thread::Builder::new().name("save".into()).spawn(|| { store_sites(); BUSY.store(false, Relaxed); }).is_err() { BUSY.store(false, Relaxed); } }
    /// Стереть всё, что сайт открытой вкладки хранит на компьютере
    pub fn clear_site(&mut self) {
        let x = self.tab().url.clone(); if !x.is_web() { return; } let s = x.site(); net::clear_site(&s); aska::cache::clear_site(&s); for o in aska::js::bind::clear_site(&s) { aska::host::cleared_at(&o); } self.save_sites(); self.reload(); self.say("Данные сайта стёрты");
    }

    /// Один шаг: нужен ли кадр и сколько можно спать (мс). 0 — сразу следующий.
    /// Рисует, если пора; ответ — сколько микросекунд можно спать
    pub fn pump(&mut self) -> u64 {
        // Страницы невидимых вкладок не рисуются, их таймеры идут реже
        for (i, t) in self.tabs.iter_mut().enumerate() { let on = i == self.cur && !self.iconic; if t.seen != on { if let Some(e) = &t.eng { t.seen = on; e.send(Cmd::Show(on)); } } }
        let now = Instant::now();
        let mut wait = 60_000u128;
        if now >= self.next_up && self.cfg.updates { self.check(); }
        if now - self.flush > Duration::from_secs(30) { self.flush = now; { let _p = aska::perf("запись"); self.st.flush_soon(); self.save_soon(); } self.sleepers(); self.g.sweep(); if aska::perf("").is_some() { println!("{}", self.g.sizes()); } }
        let dl = self.dl.list.lock().unwrap().iter().any(|d| d.active());
        if dl { let e = (now - self.tick).as_millis(); if e >= 500 { self.tick = now; if !self.iconic && self.active { self.refresh("downloads"); self.dirty = true; } wait = 500; } else { wait = 500 - e; } }
        // Сеть вернулась: повторяем открытие страницы
        if self.tab().err.as_ref().is_some_and(|e| e.1 == NetErr::Offline) && !self.tab().loading { wait = wait.min(1500); if net::online() && self.tab().t0.elapsed() > Duration::from_secs(3) { let i = self.cur; self.command(i, "retry", ""); } }
        if self.cfg.updates { wait = wait.min((self.next_up.saturating_duration_since(now)).as_millis().max(50)); }
        if let Some((t, n)) = self.wipe { if now >= t { self.wipe = None; crate::input::clip_wipe(self.h, n); } else { wait = wait.min((t - now).as_millis() + 5); } }
        // Страница занята и не отвечает на колесо: крутим сами
        let mut due = 0.0; for r in self.tabs[self.cur].rolls.iter_mut().filter(|r| !r.2) { let e = r.0.elapsed().as_millis(); if e >= 150 { r.2 = true; due += r.1; } else { wait = wait.min(151 - e); } } if due != 0.0 { self.scroll(due); }
        if self.iconic { return wait as u64 * 1000; }
        let since = (now - self.last).as_millis();
        if let Some(t) = &self.toast { let e = t.1.elapsed().as_millis(); if e > 3600 { self.dirty = true; } else { wait = wait.min(3601 - e); } }
        let caret = (self.focus.is_some() || self.tab().focus) && self.active;
        if caret { let e = self.blink.elapsed().as_millis(); if e < 14_000 { let left = 530 - e % 530; wait = wait.min(left + 1); if since > e % 530 { self.dirty = true; } } }
        let art = self.tab().start() && self.cfg.art && self.active;
        if art || self.tabs.iter().any(|t| t.spins()) { if since >= 32 { self.dirty = true; } else { wait = wait.min(32 - since); } }
        else if self.tab().start() { let s = now_secs() % 60; wait = wait.min((60 - s as u128) * 1000 + 50); if s == 0 && since > 1500 { self.dirty = true; } }
        let min = (900e3 * self.g.interval as f32 / self.hz) as u64; let us = (now - self.last).as_micros() as u64;
        if self.dirty || self.anim { if us < min { return min - us; } if us < 100_000 && !self.g.can() { return SWAP; } self.frame(); return if self.anim || self.dirty { 0 } else { wait.min(32) as u64 * 1000 }; }
        wait.max(1) as u64 * 1000
    }
    /// Давно не открывавшиеся вкладки освобождают память; введённый текст не теряем
    fn sleepers(&mut self) { for i in 0..self.tabs.len() { let c = self.cur; let t = &mut self.tabs[i]; if i != c && t.eng.is_some() && t.url.is_web() && !t.loading && !t.typed && !t.focus && t.used.elapsed() > Duration::from_secs(900) { t.eng = None; t.gen += 1; t.list = None; t.asleep = true; t.hist[t.at].sy = t.sy; } } }
}
/// Хранить ли данные сайтов. Читается под замком записи: стёртое и запрещённое не вернётся из записи, начатой раньше
static SITES: AtomicBool = AtomicBool::new(false);
fn store_sites() { static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(()); let _g = ONE.lock().unwrap_or_else(|e| e.into_inner()); let on = SITES.load(Relaxed); aska::cache::disk(on); net::save_cookies(on); aska::js::bind::save_storage(on); aska::js::idb::keep(on); aska::js::idb::save_soon(); }
/// Ответ pump: ждать, пока экран не заберёт прошлый кадр
pub const SWAP: u64 = u64::MAX;
fn now_secs() -> u64 { now() }
pub fn param(q: &str, k: &str) -> String { q.split('&').filter_map(|p| p.split_once('=')).find(|p| p.0 == k).map(|p| percent_decode(&p.1.replace('+', " "))).unwrap_or_default() }
/// Что полезно знать разработчику: ни адресов, ни имени пользователя здесь нет
fn about() -> String { format!("ASKA {}, Windows {}", net::VERSION, aska::install::windows()) }
/// Открывает готовое письмо в почтовой программе; отправляет его сам пользователь
fn mail(link: &str) -> bool { if std::env::var_os("ASKA_TEST").is_some() { return std::fs::write(aska::store::dir().join("letter.txt"), link).is_ok(); } unsafe { windows::Win32::UI::Shell::ShellExecuteW(None, w!("open"), &HSTRING::from(link), None, None, SW_SHOWNORMAL).0 as usize > 32 } }
pub fn shell(verb: &str, file: &str, args: &str) { use windows::Win32::UI::Shell::ShellExecuteW; unsafe { ShellExecuteW(None, &HSTRING::from(verb), &HSTRING::from(file), &HSTRING::from(args), None, SW_SHOWNORMAL); } }
