//! Вид документа: стили, вёрстка и геометрия. Кэшируется и служит как отрисовке, так и скриптам.
use crate::anim::{Book, Motions};
use crate::css::{Env, Sheet, Tok};
use crate::dom::*;
use crate::img::Img;
use crate::layout::*;
use crate::paint::*;
use crate::style::*;
use crate::text::Fonts;
use crate::url::Url;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;
mod edit;
pub use edit::{Align, Pick};

/// Файл стилей: None — ещё грузится, Some(None) — не загрузился
type File = Option<Option<Rc<Sheet>>>;
/// Таблицы стилей документа: файлы, <style>, добавленное скриптами
/// Меняет стили в готовой раскладке. true — что-то сдвинулось
fn repaint<'a>(b: &mut LBox, m: &impl Fn(*const Style, Id) -> Option<&'a Rc<Style>>) -> bool {
    let mut moved = false; if let Some(s) = m(Rc::as_ptr(&b.st), b.node) { let at = |s: &Style| s.tr.as_ref().map(|t| (t.0.or0(b.w), t.1.or0(b.h))).unwrap_or((0.0, 0.0)); let (p, q) = (at(&b.st), at(s)); moved = p != q || b.st.tr.is_some() != s.tr.is_some() || b.st.tr.as_ref().map(|t| t.2) != s.tr.as_ref().map(|t| t.2); b.x += q.0 - p.0; b.y += q.1 - p.1; b.st = s.clone(); }
    for f in &mut b.frags { let (Frag::Text { st, node, .. } | Frag::Bg { st, node, .. }) = f; if let Some(s) = m(Rc::as_ptr(st), *node) { *st = s.clone(); } } for c in &mut b.ch { moved |= repaint(c, m); } moved
}
/// Чьи стили среди old
fn dye(b: &LBox, old: &HashSet<*const Style>, o: &mut HashSet<Id>) {
    if old.contains(&Rc::as_ptr(&b.st)) { o.insert(b.node); } for f in &b.frags { let (Frag::Text { st, node, .. } | Frag::Bg { st, node, .. }) = f; if old.contains(&Rc::as_ptr(st)) { o.insert(*node); } } for c in &b.ch { dye(c, old, o); }
}
/// Чем заменить стили в готовой раскладке; None — разница видна не только краской, нужна новая раскладка
fn paints(d: &Dom, old: &Styles, new: &Styles) -> Option<HashMap<(*const Style, Id), Rc<Style>>> {
    let mut o = HashMap::new(); if old.node.len() != new.node.len() { return None; }
    for (n, (a, b)) in old.node.iter().zip(&new.node).enumerate() { match (a, b) { (Some(a), Some(b)) => if !Rc::ptr_eq(a, b) { let n = n as Id; if !painted(a, b) { return None; }
        // Рисунки svg и поля ввода запоминают цвета при раскладке
        if matches!(d.tag(n), "input" | "textarea" | "select" | "button" | "progress" | "meter") || d.line(Some(n)).iter().any(|&x| d.tag(x) == "svg") { return None; } o.insert((Rc::as_ptr(a), n), b.clone()); }, (None, None) => {} _ => return None } if o.len() > 3000 { return None; } }
    for (a, b) in [(&old.before, &new.before), (&old.after, &new.after)] { if a.len() != b.len() { return None; } for (n, x) in a { let y = b.get(n)?; if !Rc::ptr_eq(x, y) { if !painted(x, y) { return None; } o.insert((Rc::as_ptr(x), *n), y.clone()); } } }
    if old.hint.len() != new.hint.len() || old.hint.iter().any(|(n, x)| new.hint.get(n).is_none_or(|y| !Rc::ptr_eq(x, y))) { return None; } Some(o)
}
#[derive(Default)]
pub struct Css { pub files: HashMap<String, File>, pub again: bool, pub need: Vec<Url>, pub fire: Vec<(Id, bool)>, pub count: usize, own: HashMap<Id, (String, Rc<Sheet>)>, seen: u64, fired: HashSet<(Id, String)>, adopted: Vec<(String, Rc<Sheet>)>, /// видео в ряду на YouTube
    pub row: u8, /// таблицы теневых деревьев по тексту: у сотен одинаковых компонентов она одна
    texts: HashMap<Rc<str>, Rc<Sheet>> }
impl Css {
    pub fn pending(&self) -> usize { self.files.values().filter(|f| f.is_none()).count() }
    fn put(&mut self, s: &Rc<Sheet>, l: &mut Vec<Rc<Sheet>>, deep: u32) { if deep < 6 { for u in &s.imports { match self.files.get(u) { Some(Some(Some(x))) => { let x = x.clone(); self.put(&x, l, deep + 1); } Some(_) => {} None => self.need.extend(Url::parse(u)) } } } l.push(s.clone()); }
}
/// Проигрыватели страницы и то, что нужно их панелям управления
pub struct Show { pub core: Arc<crate::player::Core>, pub m: crate::player::Media, pub play: bool, pub started: bool, pub hover: bool, pub full: bool, /// был в документе при прошлом кадре
    pub live: bool }
pub type Media = HashMap<Id, Show>;
/// Полоса времени на панели: начало и длина
pub fn bar(r: R, video: bool) -> (f32, f32) { let a = if r.w >= 220.0 { 150.0 } else { 48.0 }; (r.x + a, (r.w - a - if video { 88.0 } else { 52.0 }).max(10.0)) }
pub struct View {
    pub fonts: Fonts, pub env: Env, pub show: bool, pub base: Url, pub images: HashMap<String, Option<ImgInfo>>, pub data: HashMap<String, Arc<Img>>,
    /// Адреса картинок, которые понадобились вёрстке
    pub want: Vec<String>, pub css: Css, sheets: Vec<Rc<Sheet>>, ver: u64, sver: u64, /// растёт, когда размеры или места блоков могли измениться (прокрутка не в счёт)
    pub laid: u64, /// версия документа, на которой вид страницы менялся в последний раз
    shift: u64, /// размер окна сменился: переключившиеся правила каждого набора
    fit: Vec<Vec<Index>>, styler: Option<Vec<Styler>>, styles: Option<((u64, u64), Styles)>, boxes: Option<((u64, u64), Option<LBox>, f32)>, /// прошлая вёрстка, если сама она уже не годится, и стили, по которым она сделана
    prev: Option<LBox>, last: Option<Styles>, /// узлы, перекрашенные с тех пор прямо в готовой вёрстке
    dyed: HashSet<Id>, /// таблицы, появившиеся и пропавшие с прошлого пересчёта стилей
    swap: Vec<Rc<Sheet>>, rects: HashMap<Id, R>, sizes: HashMap<Id, [f32; 4]>, fixed: std::collections::HashSet<Id>,
    /// Прямоугольники узлов в порядке отрисовки — для поиска элемента под курсором
    pub hits: Vec<(R, R, u16, Id)>, /// версия страницы, для которой собраны hits
    hver: (u64, u64), sticks: Vec<Stick>,
    /// Прокрутка вложенных блоков
    pub motions: Motions, anew: bool, /// таблицы теневых деревьев и какой набор у какого корня
    sets: Vec<Vec<Rc<Sheet>>>, of: HashMap<Id, usize>, pub scrolls: HashMap<Id, (f32, f32)>, pub canvas: HashMap<Id, crate::canvas::Canvas>, pub frames: HashMap<Id, (Arc<List>, f32, f32)>, pub media: Media, /// чужие картинки, взятые по правилам CORS: их пиксели скрипту можно читать
    pub cors: HashSet<String>, /// выделение, заданное скриптом или правкой текста: начало и конец
    pub chosen: Option<((Id, u32), (Id, u32))>,
}
/// Узлы, внутри которых с прошлой вёрстки не менялись ни стили, ни содержимое
fn untouched(d: &Dom, a: &Styles, b: &Styles, wet: &std::collections::HashSet<Id>) -> Vec<bool> {
    let same = |x: Option<&Rc<Style>>, y: Option<&Rc<Style>>| match (x, y) { (Some(x), Some(y)) => Rc::ptr_eq(x, y), (None, None) => true, _ => false };
    let mut l: Vec<Id> = (0..b.node.len()).filter(|&i| !same(a.node.get(i).and_then(|x| x.as_ref()), b.node[i].as_ref())).map(|i| i as Id).collect(); l.extend(wet);
    for (x, y) in [(&a.before, &b.before), (&a.after, &b.after), (&a.hint, &b.hint)] { l.extend(x.keys().chain(y.keys()).filter(|k| !same(x.get(k), y.get(k)))); }
    let mut ok = vec![true; d.nodes.len()]; for n in l { let mut x = Some(n); while let Some(i) = x { let Some(o) = ok.get_mut(i as usize) else { break }; if !std::mem::replace(o, false) { break; } x = d.up(i); } } ok
}
impl View {
    pub fn new(fonts: Fonts, env: Env) -> View { View { chosen: None, fonts, env, show: true, base: Url::default(), cors: HashSet::new(), images: HashMap::new(), data: HashMap::new(), want: vec![], css: Css::default(), sheets: vec![], ver: 1, sver: 1, laid: 1, shift: 0, fit: vec![], styler: None, styles: None, boxes: None, prev: None, last: None, dyed: HashSet::new(), swap: vec![], rects: HashMap::new(), sizes: HashMap::new(), fixed: Default::default(), hits: vec![], hver: (0, 0), sticks: vec![], motions: Motions::default(), anew: true, sets: vec![], of: HashMap::new(), scrolls: HashMap::new(), canvas: HashMap::new(), frames: HashMap::new(), media: HashMap::new() } }
    pub fn reset(&mut self, base: Url) { self.base = base; self.shift = 0; self.images.clear(); self.data.clear(); self.scrolls.clear(); self.chosen = None; self.canvas.clear(); self.media.clear(); self.cors.clear(); self.frames.clear(); self.want.clear(); self.sheets.clear(); self.motions.clear(); self.sets.clear(); self.of.clear(); self.fonts.web = Default::default(); self.fonts.renew(); self.css = Css { again: true, ..Default::default() }; self.styler = None; self.touch(); }
    /// Изменились картинки или размеры — вёрстка устарела
    pub fn touch(&mut self) { self.sver += 1; self.styles = None; self.fit.clear(); self.swap.clear(); self.relay(); }
    /// Стили прежние, вёрстка — новая
    pub fn relay(&mut self) { self.ver += 1; self.boxes = None; self.prev = None; self.last = None; self.hits.clear(); }
    pub fn set_env(&mut self, e: Env, show: bool) { if e != self.env || show != self.show {
        // Изменился только размер: разобранные правила годятся, пересчитать надо лишь то, что от него зависит
        if e.dark == self.env.dark && e.js == self.env.js && show == self.show { if let Some(l) = &mut self.styler { self.env = e; let f: Option<Vec<Index>> = l.iter_mut().map(|s| s.resize(e)).collect(); match f { Some(f) => { self.fit.push(f); self.relay(); if self.fit.len() > 8 { self.touch(); } return; } None => {} } } }
        self.env = e; self.show = show; self.styler = None; self.touch(); } }
    pub fn set_sheets(&mut self, s: Vec<Rc<Sheet>>) { self.sheets = s; self.styler = None; self.touch(); let f: Vec<_> = self.sheets.iter().chain(self.sets.iter().flatten()).flat_map(|s| s.faces.iter().cloned()).collect(); self.fonts.web.set(f); self.fonts.renew(); }
    /// То же, но если таблиц добавилось или убыло немного, прежние стили и вёрстка остаются в деле
    fn trade(&mut self, new: Vec<Rc<Sheet>>) {
        let (mut i, mut diff, mut tail) = (0, vec![], true); for (k, s) in new.iter().enumerate() { match self.sheets[i..].iter().position(|x| Rc::ptr_eq(x, s)) { Some(j) => { tail &= j == 0; diff.extend_from_slice(&self.sheets[i..i + j]); i += j + 1; } None => { tail &= k >= self.sheets.len(); diff.push(s.clone()); } } } tail &= i == self.sheets.len(); diff.extend_from_slice(&self.sheets[i..]);
        if self.styler.is_none() && self.swap.is_empty() || self.styles.is_none() || !self.fit.is_empty() || diff.len() > 40 || !diff.iter().all(|s| simple(s)) { return self.set_sheets(new); }
        match &mut self.styler { Some(l) if tail => for s in &new[self.sheets.len()..] { l[0].add(s, 1); }, _ => self.styler = None }
        self.anew = true; self.sheets = new; self.swap.extend(diff); self.ver += 1; if let Some((_, Some(r), _)) = self.boxes.take() { self.prev = Some(r); } self.hits.clear();
    }
    /// Файлы веб-шрифтов, нужные буквам страницы
    pub fn faces(&mut self, d: &Dom) -> Vec<String> {
        if !self.show || !self.fonts.web.idle() { return vec![]; }
        let mut set: Option<Vec<u64>> = None; let st = self.styles.as_ref();
        let mut has = |r: &[(u32, u32)]| { let m = set.get_or_insert_with(|| { let mut m = vec![0u64; 0x110000 / 64]; let mut add = |s: &str| for c in s.chars() { let c = c as usize; m[c >> 6] |= 1 << (c & 63); }; for n in &d.nodes { if let Data::Text(t) = &n.data { add(t); } } if let Some((_, s)) = st { for p in s.before.values().chain(s.after.values()) { for t in p.content.iter().flat_map(|c| c.iter()) { if let Tok::Str(x) = t { add(x); } } } } m }); r.iter().any(|&(a, b)| (a as usize >> 6..=b as usize >> 6).any(|w| { let lo = if w == a as usize >> 6 { !0u64 << (a & 63) } else { !0 }; let hi = if w == b as usize >> 6 { !0u64 >> (63 - (b & 63)) } else { !0 }; m[w] & lo & hi != 0 })) };
        self.fonts.web.want(&mut has)
    }
    pub fn font(&mut self, u: &str, data: Option<Vec<u8>>) -> bool { let ok = data.is_some(); if self.fonts.web.got(u, data) { if ok { self.fonts.renew(); self.touch(); } return true; } false }
    /// Собирает таблицы стилей в порядке документа. true — набор изменился
    pub fn gather(&mut self, d: &Dom, extra: &HashMap<Id, Vec<String>>, adopted: &[String], roots: &HashMap<Id, Vec<Rc<str>>>, page: bool) -> bool {
        if d.css == self.css.seen && !self.css.again { return false; }
        let mut c = std::mem::take(&mut self.css); c.seen = d.css; c.again = false; let (env, base) = (self.env, self.base.clone());
        let fits = |m: &str| { let m = m.trim().to_ascii_lowercase(); m.is_empty() || crate::css::media_matches(&m, &env) };
        let (mut list, mut own) = (vec![], HashMap::new()); let none = vec![];
        let mut under: Vec<Id> = d.hosts.keys().copied().filter(|&r| d.live(r)).collect(); under.sort(); under.insert(0, 0); let (mut lists, mut texts) = (vec![], std::mem::take(&mut c.texts));
        for root in under { for n in d.descendants(root) {
            match d.tag(n) {
                "style" => { if !fits(d.attr(n, "media").unwrap_or("")) { continue; } let mut t = d.text_of(n); for x in extra.get(&n).unwrap_or(&none) { t.push('\n'); t.push_str(x); }
                    let s = match c.own.remove(&n) { Some((o, s)) if o == t => s, _ if root != 0 && texts.contains_key(t.as_str()) => texts[t.as_str()].clone(), _ => { let mut s = Sheet::parse(&absolutize(&t, &base)); s.imports = s.imports.iter().filter_map(|i| base.join(i)).map(|u| u.to_string()).collect(); let s = Rc::new(s); if root != 0 { texts.insert(t.as_str().into(), s.clone()); } s } }; c.put(&s, &mut list, 0); own.insert(n, (t, s)); }
                "link" => {
                    let rel = d.attr(n, "rel").unwrap_or("").to_ascii_lowercase(); let late = d.attr(n, "onload").is_some();
                    let sheet = rel.split_whitespace().any(|r| r == "stylesheet") && !rel.contains("alternate");
                    // Приём «preload, затем onload»: такой файл — обычная таблица стилей
                    let pre = rel == "preload" && d.attr(n, "as") == Some("style") && late;
                    if !(sheet || pre) || d.attr(n, "disabled").is_some() { continue; }
                    let Some(u) = d.attr(n, "href").and_then(|h| base.join(h)) else { continue }; let m = d.attr(n, "media").unwrap_or(""); let ok = fits(m) || m.eq_ignore_ascii_case("print") && late; let k = u.to_string();
                    match c.files.get(&k).cloned() { None => if ok || page { c.need.push(u); }, Some(None) => {} Some(Some(f)) => { if c.fired.insert((n, k)) { c.fire.push((n, f.is_some())); } if let (Some(f), true) = (f, ok) { c.put(&f, &mut list, 0); for x in extra.get(&n).unwrap_or(&none) { list.push(Rc::new(Sheet::parse(x))); } } } }
                }
                _ => {}
            }
        }
            for t in roots.get(&root).unwrap_or(&vec![]) { let s = texts.entry(t.clone()).or_insert_with(|| Rc::new(Sheet::parse(&absolutize(t, &base)))); list.push(s.clone()); } lists.push((root, std::mem::take(&mut list)));
        }
        let mut list = lists.remove(0).1; let same = |a: &[Rc<Sheet>], b: &[Rc<Sheet>]| a.len() == b.len() && a.iter().zip(b).all(|(a, b)| Rc::ptr_eq(a, b));
        let (mut sets, mut of): (Vec<Vec<Rc<Sheet>>>, HashMap<Id, usize>) = (vec![], HashMap::new()); let mut known: HashMap<Vec<*const Sheet>, usize> = HashMap::new(); for (r, l) in lists { let k = l.iter().map(Rc::as_ptr).collect(); let i = *known.entry(k).or_insert_with(|| { if sets.len() < 4000 { sets.push(l); } sets.len() }); of.insert(r, i); } texts.retain(|_, s| Rc::strong_count(s) > 1); c.texts = texts;
        let old = std::mem::take(&mut c.adopted); for t in adopted { let s = old.iter().find(|x| x.0 == *t).map(|x| x.1.clone()).unwrap_or_else(|| Rc::new(Sheet::parse(&absolutize(t, &base)))); list.push(s.clone()); c.adopted.push((t.clone(), s)); }
        if c.row > 0 && page && matches!(self.base.host.as_str(), "www.youtube.com" | "youtube.com") { let t = format!("ytd-rich-grid-renderer{{--ytd-rich-grid-items-per-row:{}!important}}", c.row); let s = old.iter().find(|x| x.0 == t).map(|x| x.1.clone()).unwrap_or_else(|| Rc::new(Sheet::parse(&t))); list.push(s.clone()); c.adopted.push((t, s)); }
        c.own = own; self.css = c; if same(&list, &self.sheets) && sets.len() == self.sets.len() && sets.iter().zip(&self.sets).all(|(a, b)| same(a, b)) { let new = of != self.of; self.of = of; if new { self.touch(); } return new; } if of == self.of && sets.len() == self.sets.len() && sets.iter().zip(&self.sets).all(|(a, b)| same(a, b)) { self.trade(list); return true; } self.sets = sets; self.of = of; self.set_sheets(list); true
    }
    fn styler(&mut self) -> &[Styler] { if self.styler.is_none() { let _p = crate::perf("правила"); self.anew = true; let v = std::iter::once(&self.sheets).chain(&self.sets).map(|l| { let mut st = Styler::new(self.env); for s in l { st.add(s, 1); } st }).collect(); self.styler = Some(v); } self.styler.as_ref().unwrap() }
    /// Курсор (0), нажатие (1) или фокус (2) перешли на другой узел
    pub fn turn(&mut self, d: &mut Dom, k: usize, n: Option<Id>) -> bool { let l = d.line(n); if d.chain[k] == l { return false; } turn(self.styler(), d, k, l) }
    pub fn hovers(&mut self) -> bool { self.styler().iter().any(|s| s.hovers()) }
    fn styles(&mut self, d: &Dom) -> &Styles {
        let v = (d.ver, self.sver);
        if self.styles.as_ref().map(|s| s.0) != Some(v) || !self.fit.is_empty() || !self.swap.is_empty() {
            self.styler(); let _p = crate::perf("стили");
            // Что изменилось в документе, спрашиваем до смены имён в правилах: записи делались по прежним
            let swap = std::mem::take(&mut self.swap); let since = self.styles.as_ref().filter(|s| (!self.anew || !swap.is_empty()) && s.0.1 == v.1).and_then(|s| d.since(s.0.0));
            let all = self.styler.as_ref().unwrap(); if self.anew { let mut s = Sens::default(); for a in all { let b = &a.sens; s.seen.extend(&b.seen); s.far.extend(&b.far); for (k, v) in &b.deep { s.deep.entry(*k).or_default().extend(v); } s.has.extend(&b.has); s.empty |= b.empty; s.rules.extend(b.rules.iter().cloned()); } s.loose = s.rules.iter().any(|r| r.loose); d.resens(s); }
            let fit = std::mem::take(&mut self.fit); let f = &self.fonts; let fam = |l: &[String]| f.resolve(l); let part = self.styles.as_ref().and_then(|s| Some((s, { let mut l = since?; if !swap.is_empty() { l.extend(touched(&swap, self.env, d, &s.1)); } if !fit.is_empty() { l.extend(sized(all, &self.of, d, &s.1, &fit)); } l }))).and_then(|(s, r)| patch(all, &self.of, d, &fam, self.motions.plain(&s.1), r));
            // Ничего не поменялось на вид: прежняя раскладка годится
            let state = self.styles.as_ref().is_some_and(|s| d.only_state(s.0.0)); let calm = state && part.as_ref().is_some_and(|p| !p.1); if !state { self.shift = d.ver; }
            let mut s = part.map(|p| p.0).unwrap_or_else(|| { let _p = crate::perf("стили целиком"); compute(all, &self.of, d, &fam) });
           
            // Правила только что сменились (догрузились стили) — это не повод для переходов
            let anew = std::mem::take(&mut self.anew); let old = self.styles.take().filter(|_| !anew && fit.is_empty()); let now = Instant::now(); self.moves(|m, b| { m.begin(d, old.as_ref().map(|o| &o.1), &s, b, now); m.step(d, &mut s, b, now); });
            // Сменились только цвета и тому подобное: готовая раскладка перекрашивается на месте
            if state && !calm { let swap = old.as_ref().filter(|_| self.boxes.as_ref().is_some_and(|b| b.0.1 == self.ver && b.0.0 >= self.shift)).and_then(|o| paints(d, &o.1, &s)); match (swap, &mut self.boxes) { (Some(m), Some((_, Some(r), _))) => { self.dyed.extend(m.keys().map(|k| k.1)); if repaint(r, &|p, n| m.get(&(p, n))) { self.rects.clear(); self.sizes.clear(); self.fixed.clear(); } self.laid += 1; self.hver = (0, 0); } _ => self.shift = d.ver } }
            self.styles = Some((v, s));
        }
        &self.styles.as_ref().unwrap().1
    }
    fn moves<T>(&mut self, go: impl FnOnce(&mut Motions, &Book) -> T) -> T { let (st, f, env) = (self.styler.as_ref().unwrap(), &self.fonts, self.env); go(&mut self.motions, &Book { find: &|n| st.iter().find_map(|s| s.frames.get(n).cloned()), build: &|b, l| frame(b, l, 16.0, env, &|l| f.resolve(l)) }) }
    /// Следующий кадр переходов и анимаций
    pub fn tick(&mut self, d: &Dom) {
        if self.motions.idle() { return; } self.styles(d); let Some((v, mut s)) = self.styles.take() else { return }; let (swap, lay) = self.moves(|m, b| m.step(d, &mut s, b, Instant::now())); self.styles = Some((v, s)); if swap.is_empty() { return; }
        // Цвет, прозрачность и сдвиг меняются прямо в готовой раскладке
        let moved = if lay { if let Some((_, Some(r), _)) = self.boxes.take() { self.prev = Some(r); } true } else if let Some((_, Some(r), _)) = &mut self.boxes { let old: HashSet<*const Style> = swap.keys().copied().collect(); dye(r, &old, &mut self.dyed); repaint(r, &|p, _| swap.get(&p)) } else { false }; if moved { self.laid += 1; self.rects.clear(); self.sizes.clear(); self.fixed.clear(); }
    }
    /// Нужен ли следующий кадр: 1 — крутится только бесконечная анимация на экране, 2 — идёт переход
    pub fn busy(&mut self, d: &Dom, y: f32) -> u8 { if self.motions.idle() { return 0; } let m = std::mem::take(&mut self.motions); let vh = self.env.vh; let r = m.busy(|n| self.rect(d, n).is_none_or(|(r, f)| f || r.y < y + vh && r.y + r.h > y)); self.motions = m; r }
    pub fn layout(&mut self, d: &Dom) {
        let v = (d.ver, self.ver);
        if self.boxes.as_ref().map(|b| b.0) == Some(v) { return; }
        self.styles(d); if let Some(b) = &mut self.boxes { if b.0.1 == v.1 && b.0.0 >= self.shift { if self.hver == b.0 { self.hver = v; } b.0 = v; return; } } let _p = crate::perf("вёрстка");
        let dyed = std::mem::take(&mut self.dyed); let old = match (self.boxes.take().and_then(|b| b.1).or(self.prev.take()), &self.last, d.wet.replace(Some(Default::default()))) { (Some(r), Some(l), Some(mut w)) => { w.extend(dyed); crate::layout::harvest(r, &untouched(d, l, &self.styles.as_ref().unwrap().1, &w)) } _ => HashMap::new() };
        let want: std::cell::RefCell<Vec<String>> = Default::default();
        let (base, known) = (&self.base, &self.images);
        let res = |u: &str| -> Option<String> {
            if u.starts_with("data:") || u.starts_with("blob:") { let s = u.to_string(); if !known.contains_key(&s) { want.borrow_mut().push(s.clone()); } return Some(s); }
            let u = base.join(u)?;
            if !u.is_web() { return None; }
            let s = u.to_string();
            if !known.contains_key(&s) { want.borrow_mut().push(s.clone()); }
            Some(s)
        };
        let styles = &self.styles.as_ref().unwrap().1;
        let mut cx = Ctx { dom: d, styles, fonts: &mut self.fonts, env: self.env, images: known, resolve: &res, show_images: self.show, old };
        let (root, h) = match cx.build_root() { Some(mut r) => { let h = cx.run(&mut r); (Some(r), h) } None => (None, 0.0) };
        // Фоновые картинки известны только из стилей
        if self.show { for s in styles.node.iter().flatten().chain(styles.before.values()).chain(styles.after.values()) { for i in &s.bgi { if let BgImg::Url(u) = i { res(u); } } if let Some(m) = &s.mask { res(m); } } }
        let mut w = want.into_inner(); self.want.append(&mut w); self.want.sort(); self.want.dedup();
        self.rects.clear(); self.sizes.clear(); self.fixed.clear(); self.laid += 1;
        self.boxes = Some((v, root, h)); self.last = Some(styles.clone());
    }
    fn measure(&mut self, d: &Dom) {
        self.layout(d); if !self.rects.is_empty() { return; } let _p = crate::perf("рамки");
        fn add(m: &mut HashMap<Id, R>, n: Id, r: R) { m.entry(n).and_modify(|o| { let (x, y) = (o.x.min(r.x), o.y.min(r.y)); *o = R { x, y, w: (o.x + o.w).max(r.x + r.w) - x, h: (o.y + o.h).max(r.y + r.h) - y }; }).or_insert(r); }
        #[allow(clippy::too_many_arguments)]
        fn walk(dm: &Dom, b: &LBox, x: f32, y: f32, fx: bool, m: &mut HashMap<Id, R>, z: &mut HashMap<Id, [f32; 4]>, fs: &mut std::collections::HashSet<Id>, sc: &HashMap<Id, (f32, f32)>, mut off: (f32, f32), mut aoff: (f32, f32), tm: Option<crate::svg::M>) {
            let tm = match (tm, bend(b, x, y)) { (Some(a), Some(b)) => Some(crate::svg::mul(a, b)), (a, b) => a.or(b) }; let see = |r: R| match tm { Some(m) => r.bent(m), None => r };
            let fx = fx || b.st.pos == Position::Fixed;
            if b.node != NONE && !b.anon { add(m, b.node, see(R::new(x, y, b.w, b.h))); z.entry(b.node).or_insert(b.b); if fx { fs.insert(b.node); } }
            let (mut x, mut y) = (x, y); if b.node != NONE && !b.anon { if let Some(p) = sc.get(&b.node) { x -= p.0; y -= p.1; off = (off.0 + p.0, off.1 + p.1); } }
            if b.st.positioned() || b.st.tr.is_some() { aoff = off; }
            for f in &b.frags { match f { Frag::Text { x: a, y: c, w, h, node, .. } | Frag::Bg { x: a, y: c, w, h, node, .. } => { let node = if *node != NONE && !dm.is_element(*node) { dm.parent(*node).unwrap_or(*node) } else { *node }; if node != NONE && node != b.node { add(m, node, see(R::new(x + a, y + c, *w, *h))); if fx { fs.insert(node); } } } } }
            for c in &b.ch { let (d, o) = match c.st.pos { Position::Absolute => ((off.0 - aoff.0, off.1 - aoff.1), aoff), Position::Fixed => (off, (0.0, 0.0)), _ => ((0.0, 0.0), off) }; walk(dm, c, x + c.x + d.0, y + c.y + d.1, fx, m, z, fs, sc, o, aoff, tm); }
        }
        if let Some((_, Some(r), _)) = &self.boxes { walk(d, r, r.x, r.y, false, &mut self.rects, &mut self.sizes, &mut self.fixed, &self.scrolls, (0.0, 0.0), (0.0, 0.0), None); }
    }
    /// Рамка элемента в координатах документа; true — элемент закреплён в окне
    pub fn rect(&mut self, d: &Dom, n: Id) -> Option<(R, bool)> {
        self.measure(d);
        let n = if d.is_element(n) { n } else { d.parent(n)? };
        if let Some(r) = self.rects.get(&n) { return Some((*r, self.fixed.contains(&n))); }
        // Строчный элемент без собственной рамки: объединение содержимого
        let st = self.styles.as_ref()?.1.node.get(n as usize)?.as_ref()?; if st.display == Display::None { return None; }
        let mut o: Option<(R, bool)> = None;
        for &c in d.kids(n).iter() { if d.is_element(c) { if let Some((r, f)) = self.rect(d, c) { o = Some(match o { None => (r, f), Some((p, g)) => { let (x, y) = (p.x.min(r.x), p.y.min(r.y)); (R { x, y, w: (p.x + p.w).max(r.x + r.w) - x, h: (p.y + p.h).max(r.y + r.h) - y }, f || g) } }); } } }
        o
    }
    fn find<'b>(b: &'b LBox, n: Id) -> Option<&'b LBox> { if b.node == n && !b.anon { return Some(b); } b.ch.iter().find_map(|c| Self::find(c, n)) }
    /// Прокрутка блока: (x, y, предел x, предел y); None — блок не прокручивается
    pub fn scroller(&mut self, d: &Dom, n: Id) -> Option<[f32; 4]> {
        self.layout(d); let b = Self::find(self.boxes.as_ref()?.1.as_ref()?, n)?; let e = extent(b); let s = &b.st; let v = Overflow::Visible;
        let m = (if s.ofx == v { 0.0 } else { (e.0 - (b.w - b.b[1])).max(0.0) }, if s.ofy == v { 0.0 } else { (e.1 - (b.h - b.b[2])).max(0.0) });
        let p = self.scrolls.get(&n).copied().unwrap_or((0.0, 0.0)); Some([p.0.min(m.0), p.1.min(m.1), m.0, m.1])
    }
    /// true — положение изменилось
    pub fn scroll(&mut self, d: &Dom, n: Id, x: f32, y: f32) -> bool {
        let Some(s) = self.scroller(d, n) else { return false }; let p = (x.clamp(0.0, s[2]), y.clamp(0.0, s[3])); if (p.0 - s[0]).abs() < 0.01 && (p.1 - s[1]).abs() < 0.01 { return false; }
        if p == (0.0, 0.0) { self.scrolls.remove(&n); } else { self.scrolls.insert(n, p); } self.rects.clear(); self.sizes.clear(); self.fixed.clear(); true
    }
    /// Прокручивает вложенные блоки так, чтобы узел стал виден; возвращает изменённые. at: 0 — к верху, 0.5 — к середине, 1 — к низу, меньше нуля — только если не виден
    pub fn reveal(&mut self, d: &Dom, n: Id, at: f32) -> Vec<Id> {
        let mut o = vec![]; let mut x = d.up(n);
        while let Some(p) = x { x = d.up(p); if d.tag(p) == "body" || d.tag(p) == "html" { break; }
            let Some(s) = self.scroller(d, p) else { continue }; if s[3] < 0.5 && s[2] < 0.5 { continue; } let (Some((r, _)), Some((q, _))) = (self.rect(d, n), self.rect(d, p)) else { continue };
            let move_to = |a: f32, l: f32, b: f32, m: f32, at: f32| if at >= 0.0 { a - b - (m - l) * at } else if a < b { a - b } else if a + l > b + m { (a + l - b - m).min(a - b) } else { 0.0 };
            if self.scroll(d, p, s[0] + move_to(r.x, r.w, q.x, q.w, -1.0), s[1] + move_to(r.y, r.h, q.y, q.h, at)) { o.push(p); } }
        o
    }
    pub fn borders(&mut self, d: &Dom, n: Id) -> [f32; 4] { self.measure(d); self.sizes.get(&n).copied().unwrap_or([0.0; 4]) }
    pub fn height(&mut self, d: &Dom) -> f32 { self.layout(d); self.boxes.as_ref().map(|b| b.2).unwrap_or(0.0) }
    pub fn paint(&mut self, d: &Dom, focus: Option<&Focus>, nodes: bool) -> List {
        self.layout(d);
        let (base, h) = (&self.base, self.boxes.as_ref().unwrap().2);
        let res = |u: &str| if u.starts_with("data:") || u.starts_with("blob:") { Some(u.to_string()) } else { base.join(u).map(|u| u.to_string()) };
        let pick = self.pick(d, focus.map(|f| f.node));
        let mut l = match &self.boxes.as_ref().unwrap().1 {
            Some(root) => { let mut p = Painter::new(d, &mut self.fonts, self.env, &self.images, &self.data, &res, focus, &self.scrolls); p.pick = pick; p.nodes = nodes; self.canvas.retain(|n, _| (*n as usize) < d.nodes.len() && d.tag(*n) == "canvas"); p.canvas = self.canvas.iter_mut().filter(|c| d.live(*c.0)).filter_map(|(n, c)| Some((*n, c.image()?))).collect(); p.frames = std::mem::take(&mut self.frames); p.media = Some(&self.media); p.run(root, h) }
            None => List { bg: 0xffffffff, clips: vec![(R::new(-1e6, -1e6, 4e6, 1e8), 0.0)], ..Default::default() },
        };
        self.hits = std::mem::take(&mut l.boxes).into_iter().map(|(r, c, f, n)| (r, l.clips[c as usize].0, f, n)).collect(); self.sticks = l.sticks.clone(); self.hver = (d.ver, self.ver);
        l
    }
    /// Рамки узлов из набора и их потомков, вылезающих наружу
    pub fn under(&self, d: &Dom, set: &std::collections::HashSet<Id>) -> Vec<(R, u16)> {
        let mut memo: HashMap<Id, bool> = HashMap::new(); let mut o: Vec<(R, u16)> = vec![];
        for (r, c, l, n) in &self.hits {
            let (mut p, mut way, mut yes) = (Some(*n), vec![], false);
            while let Some(x) = p { if let Some(k) = memo.get(&x) { yes = *k; break; } way.push(x); if set.contains(&x) { yes = true; break; } p = d.up(x); }
            for x in way { memo.insert(x, yes); }
            let q = r.intersect(c); if yes && q.w > 0.0 && q.h > 0.0 && o.len() < 5000 && !o.last().is_some_and(|(b, m)| m == l && b.intersect(&q) == q) { o.push((q, *l)); }
        } o
    }
    /// Страница изменилась после отрисовки: собирает области заново, ничего не рисуя
    pub fn aim(&mut self, d: &Dom) {
        self.layout(d); if self.hver == (d.ver, self.ver) { return; } let res = |_: &str| None;
        let Some(b) = &self.boxes else { return }; let Some(root) = &b.1 else { return }; let mut p = Painter::new(d, &mut self.fonts, self.env, &self.images, &self.data, &res, None, &self.scrolls); p.nodes = true; let mut l = p.run(root, b.2);
        self.hits = std::mem::take(&mut l.boxes).into_iter().map(|(r, c, f, n)| (r, l.clips[c as usize].0, f, n)).collect(); self.sticks = std::mem::take(&mut l.sticks); self.hver = (d.ver, self.ver);
    }
    /// Узел под точкой (x, y) документа при прокрутке (sx, sy)
    pub fn hit(&mut self, d: &Dom, x: f32, y: f32, sx: f32, sy: f32) -> Option<Id> {
        self.stack(d, x, y, sx, sy).next()
    }
    /// Все узлы под точкой, верхний первым
    pub fn stack<'a>(&'a self, d: &'a Dom, x: f32, y: f32, sx: f32, sy: f32) -> impl Iterator<Item = Id> + 'a {
        self.hits.iter().rev().filter(move |(r, c, f, n)| { let (x, y) = (x - sx, y - sy + off(&self.sticks, self.env.vh, *f, sy)); r.has(x, y) && c.has(x, y) && (*n as usize) < d.nodes.len() && d.is_element(*n) && d.live(*n) }).map(|h| h.3)
    }
    /// getComputedStyle
    pub fn computed(&mut self, d: &Dom, n: Id, name: &str, pseudo: u8) -> String {
        if let Some(r) = matches!(name, "width" | "height" | "top" | "left").then(|| self.rect(d, n)).flatten() {
            if pseudo == 0 { let b = self.borders(d, n); let s = self.styles.as_ref().unwrap().1.node[n as usize].clone(); if let Some(s) = s { let g = |v: &L| v.px(Some(r.0.w)).unwrap_or(0.0); match name { "width" if s.display != Display::Inline => return px(if s.border_box { r.0.w } else { r.0.w - b[1] - b[3] - g(&s.p[1]) - g(&s.p[3]) }), "height" if s.display != Display::Inline => return px(if s.border_box { r.0.h } else { r.0.h - b[0] - b[2] - g(&s.p[0]) - g(&s.p[2]) }), _ => {} } } }
        }
        let st = self.styles(d);
        let Some(s) = (match pseudo { 1 => st.before.get(&n), 2 => st.after.get(&n), _ => st.node.get(n as usize).and_then(|s| s.as_ref()) }).cloned() else { return String::new() };
        // Сдвиг в процентах — от размеров самого элемента
        if let ("transform", 0, Some((x, y, k))) = (name, pseudo, &s.tr) { if matches!(x, L::Px(_)) && matches!(y, L::Px(_)) { return style_text(&s, name).unwrap_or_default(); } let r = self.rect(d, n).map(|r| r.0).unwrap_or(R::new(0.0, 0.0, 0.0, 0.0)); let mut s = (*s).clone(); let k = *k; s.tr = Some((L::Px(x.px(Some(r.w)).unwrap_or(0.0)), L::Px(y.px(Some(r.h)).unwrap_or(0.0)), k)); return style_text(&s, name).unwrap_or_default(); }
        style_text(&s, name).unwrap_or_default()
    }
}
fn trim(v: f32) -> String { let v = (v as f64 * 1000.0).round() / 1000.0; format!("{v}") }
fn px(v: f32) -> String { format!("{}px", trim(v)) }
pub fn css_color(c: Color) -> String { let (r, g, b, a) = (c >> 24, c >> 16 & 255, c >> 8 & 255, c & 255); if a == 255 { format!("rgb({r}, {g}, {b})") } else { format!("rgba({r}, {g}, {b}, {})", trim(a as f32 / 255.0)) } }
fn len(l: &L) -> String { match l { L::Auto => "auto".into(), L::Px(p) => px(*p), L::Pct(p) => format!("{}%", trim(*p)), L::Calc(_) => "auto".into(), L::MinC => "min-content".into(), L::MaxC => "max-content".into(), L::FitC => "fit-content".into() } }
fn al(a: Al) -> &'static str { match a { Al::Auto => "auto", Al::Normal => "normal", Al::Start => "flex-start", Al::End => "flex-end", Al::Center => "center", Al::Stretch => "stretch", Al::Baseline => "baseline", Al::Between => "space-between", Al::Around => "space-around", Al::Evenly => "space-evenly", Al::Left => "left", Al::Right => "right" } }
fn style_text(s: &Style, name: &str) -> Option<String> {
    if name.starts_with("--") { return Some(s.vars.get(name).map(|t| toks(t).trim().to_string()).unwrap_or_default()); }
    let side = |p: &str, q: &str| -> Option<usize> { let r = name.strip_prefix(p)?.strip_suffix(q)?; ["top", "right", "bottom", "left"].iter().position(|x| *x == r) };
    if let Some(i) = side("margin-", "") { return Some(len(&s.m[i])); }
    if let Some(i) = side("padding-", "") { return Some(len(&s.p[i])); }
    if let Some(i) = side("border-", "-width") { return Some(px(s.border(i))); }
    if let Some(i) = side("border-", "-style") { return Some(bs(s.bs[i]).into()); }
    if let Some(i) = side("border-", "-color") { return Some(css_color(s.bc[i].unwrap_or(s.color))); }
    if let Some(i) = side("", "") { return Some(len(&s.inset[i])); }
    let ov = |o: Overflow| match o { Overflow::Visible => "visible", Overflow::Hidden => "hidden", Overflow::Scroll => "auto" };
    Some(match name {
        "display" => match s.display { Display::None => "none", Display::Block => "block", Display::Inline => "inline", Display::InlineBlock => "inline-block", Display::Flex => "flex", Display::InlineFlex => "inline-flex", Display::Grid => "grid", Display::InlineGrid => "inline-grid", Display::Table => "table", Display::InlineTable => "inline-table", Display::Row => "table-row", Display::RowGroup => "table-row-group", Display::HeadGroup => "table-header-group", Display::FootGroup => "table-footer-group", Display::Cell => "table-cell", Display::Caption => "table-caption", Display::Col => "table-column", Display::ListItem => "list-item", Display::Contents => "contents", Display::FlowRoot => "flow-root" }.into(),
        "position" => match s.pos { Position::Static => "static", Position::Relative => "relative", Position::Absolute => "absolute", Position::Fixed => "fixed", Position::Sticky => "sticky" }.into(),
        "float" => match s.float { Side::Left => "left", Side::Right => "right", _ => "none" }.into(),
        "clear" => match s.clear { Side::Left => "left", Side::Right => "right", Side::Both => "both", _ => "none" }.into(),
        "visibility" => if s.visible { "visible" } else { "hidden" }.into(), "opacity" => trim(s.opacity), "z-index" => s.z.map(|z| z.to_string()).unwrap_or("auto".into()),
        "color" => css_color(s.color), "background-color" => css_color(s.bg), "background-image" => s.bgi.iter().map(|b| match b { BgImg::Url(u) => format!("url(\"{u}\")"), _ => "linear-gradient()".into() }).reduce(|a, b| a + ", " + &b).unwrap_or("none".into()),
        "font-size" => px(s.fs), "font-weight" => s.weight.to_string(), "font-family" => format!("\"{}\"", crate::webfont::shown(&s.family)), "font-style" => if s.italic { "italic" } else { "normal" }.into(),
        "line-height" => s.line_height().map(px).unwrap_or("normal".into()), "letter-spacing" => if s.ls == 0.0 { "normal".into() } else { px(s.ls) },
        "text-align" => match s.align { TextAlign::Start => "start", TextAlign::Left => "left", TextAlign::Right => "right", TextAlign::Center => "center", TextAlign::Justify => "justify" }.into(),
        "text-transform" => ["none", "uppercase", "lowercase", "capitalize"][s.transform.min(3) as usize].into(), "white-space" => match s.ws { Ws::Normal => "normal", Ws::Nowrap => "nowrap", Ws::Pre => "pre", Ws::PreWrap => "pre-wrap", Ws::PreLine => "pre-line" }.into(),
        "width" => len(&s.w), "height" => len(&s.h), "min-width" => len(&s.minw), "min-height" => len(&s.minh), "max-width" => if s.maxw.is_auto() { "none".into() } else { len(&s.maxw) }, "max-height" => if s.maxh.is_auto() { "none".into() } else { len(&s.maxh) },
        "margin" => s.m.iter().map(len).collect::<Vec<_>>().join(" "), "padding" => s.p.iter().map(len).collect::<Vec<_>>().join(" "),
        "overflow" => ov(s.ofx).into(), "overflow-x" => ov(s.ofx).into(), "overflow-y" => ov(s.ofy).into(), "box-sizing" => if s.border_box { "border-box" } else { "content-box" }.into(),
        "flex-direction" => match (s.fdir_col, s.frev) { (false, false) => "row", (false, true) => "row-reverse", (true, false) => "column", _ => "column-reverse" }.into(), "flex-wrap" => if s.fwrap { "wrap" } else { "nowrap" }.into(), "flex-grow" => trim(s.grow), "flex-shrink" => trim(s.shrink), "flex-basis" => len(&s.basis), "order" => s.order.to_string(),
        "justify-content" => al(s.jc).into(), "align-items" => al(s.ai).into(), "align-self" => al(s.aself).into(), "align-content" => al(s.ac).into(), "column-gap" => len(&s.gap.1), "row-gap" => len(&s.gap.0), "gap" => format!("{} {}", len(&s.gap.0), len(&s.gap.1)),
        "user-select" | "-webkit-user-select" => if s.nosel { "none" } else { "auto" }.into(), "pointer-events" => if s.noev { "none" } else { "auto" }.into(), "transform" => match &s.tr { Some((x, y, k)) => { let m = k.mat(); format!("matrix({}, {}, {}, {}, {}, {})", trim(m[0]), trim(m[1]), trim(m[2]), trim(m[3]), trim(x.px(Some(0.0)).unwrap_or(0.0)), trim(y.px(Some(0.0)).unwrap_or(0.0))) } None => "none".into() },
        "border-radius" | "border-top-left-radius" => len(&s.radius[0]), "content" => s.content.as_ref().map(|t| toks(t)).unwrap_or("none".into()), "object-fit" => match s.fit { Fit::Fill => "fill", Fit::Contain => "contain", Fit::Cover => "cover", Fit::None => "none", Fit::ScaleDown => "scale-down" }.into(),
        "text-decoration" | "text-decoration-line" => if s.deco & 1 > 0 { "underline" } else if s.deco & 2 > 0 { "line-through" } else { "none" }.into(), "direction" => "ltr".into(), "cursor" => if s.pointer == Some(true) { "pointer" } else { "auto" }.into(),
        n if n.starts_with("transition-") || n.starts_with("animation-") => s.motion.as_ref().map(|m| m.text(n)).unwrap_or_else(|| crate::anim::Motion::default().text(n))?,
        "transition-duration" | "animation-duration" | "transition-delay" | "animation-delay" => "0s".into(), "animation-name" | "transition" | "animation" | "filter" | "box-shadow" | "clip-path" | "will-change" => "none".into(), "transition-property" => "all".into(),
        _ => return None,
    })
}
fn bs(b: BStyle) -> &'static str { match b { BStyle::None => "none", BStyle::Solid => "solid", BStyle::Dashed => "dashed", BStyle::Dotted => "dotted", BStyle::Double => "double" } }
fn toks(t: &[Tok]) -> String { t.iter().map(|t| match t { Tok::Ident(i) => i.to_string(), Tok::Str(s) => format!("\"{s}\""), Tok::Num(n) => trim(*n), Tok::Pct(n) => format!("{}%", trim(*n)), Tok::Hash(h) => format!("#{h}"), Tok::Ws => " ".into(), Tok::Comma => ",".into(), Tok::Delim(c) => c.to_string(), Tok::Url(u) => format!("url(\"{u}\")"), Tok::Func(n, a) => format!("{n}({})", toks(a)), Tok::Dim(n, u) => format!("{}{}", trim(*n), format!("{u:?}").to_lowercase()), #[allow(unreachable_patterns)] _ => String::new() }).collect() }

/// url(...) в CSS — относительно файла стилей, а не страницы.
pub fn absolutize(s: &str, base: &Url) -> String {
    let mut o = String::with_capacity(s.len());
    let mut r = s;
    while let Some(i) = r.find("url(") {
        o.push_str(&r[..i + 4]);
        r = &r[i + 4..];
        let t = r.trim_start();
        let q = t.chars().next().filter(|c| *c == '"' || *c == '\'');
        let body = if q.is_some() { &t[1..] } else { t };
        let e = match q { Some(q) => body.find(q), None => body.find(')') };
        let Some(e) = e else { continue };
        let u = body[..e].trim();
        if u.starts_with("data:") || u.starts_with('#') || u.is_empty() { continue; }
        if let Some(a) = base.join(u) { o.push('"'); o.push_str(&a.to_string()); o.push('"'); r = &body[e + if q.is_some() { 1 } else { 0 }..]; }
    }
    o.push_str(r);
    o
}

#[cfg(test)]
mod tests {
    use super::*;
    fn html(d: &Dom, n: Id) -> String { match &d.node(n).data { crate::dom::Data::Text(t) => format!("{t:?}"), crate::dom::Data::Element { tag, attrs, .. } => format!("<{tag}#{n} {}>{}</{tag}>", attrs.iter().map(|a| format!("{}={:?}", a.0, a.1)).collect::<Vec<_>>().join(" "), d.children(n).iter().map(|&c| html(d, c)).collect::<String>()), _ => String::new() } }
    /// прогонов на поток
    const T: usize = 60;
    const CSS: &str = "body{margin:8px;width:auto}.f{display:flex;gap:4px}.fc{display:flex;flex-direction:column}.fw{display:flex;flex-wrap:wrap}.g{display:grid;grid-template-columns:1fr 2fr auto;gap:3px}.ib{display:inline-block}.in{display:inline}.l{float:left;width:80px}.r{float:right;width:30%}.cl{clear:both}.ab{position:absolute;right:5px;top:10%}.ab2{position:absolute;bottom:0;left:0;right:0}.ab3{position:absolute}.fx{position:fixed;top:3px;right:3px}.rel{position:relative}.tr{transform:translate(5px,10%)}.h1{height:120px}.hp{height:50%}.w1{width:60%}.w2{width:140px;margin:0 auto}.p{padding:7px}.m{margin:11px 3px 17px}.mn{margin:-6px}.o{overflow:hidden}.t{display:table}.row{display:table-row}.c{display:table-cell;vertical-align:middle}.no{display:none}.ct{display:contents}.li{display:list-item;margin-left:20px}.gr{flex:1}.st{align-self:stretch}.ce{align-items:center;justify-content:center}.b{border:2px solid red}.big{font-size:27px}.up{text-transform:uppercase}.cen{text-align:center}.nw{white-space:nowrap}.pre{white-space:pre}.bf::before{content:'zz ';color:red}.af::after{content:'';display:block;clear:both;height:4px}.mh{min-height:90px}.mx{max-width:200px}.clamp{display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}.ra{aspect-ratio:2;width:90px}.sk{position:sticky;top:0}.va{vertical-align:middle}.n .b{margin-left:9px}.rt{direction:rtl}.s2{grid-column:span 2}.hf{height:100%}";
    fn cmp(a: &LBox, b: &LBox, way: &mut Vec<u32>) -> Result<(), String> {
        way.push(a.node); if a.st.color != b.st.color || a.st.fs != b.st.fs { return Err(format!("вид {way:?}")); } let e = |s: String| Err(s); if a.node != b.node || a.anon != b.anon || a.ch.len() != b.ch.len() || a.frags.len() != b.frags.len() || a.disp != b.disp { return e(format!("другое дерево {way:?}: {} {:?} {} {} / {} {:?} {} {}", a.node, a.disp, a.ch.len(), a.frags.len(), b.node, b.disp, b.ch.len(), b.frags.len())); }
        let (p, q) = ([a.x, a.y, a.w, a.h, a.p[0], a.b[0]], [b.x, b.y, b.w, b.h, b.p[0], b.b[0]]); if p.iter().zip(&q).any(|(x, y)| (x - y).abs() > 0.02) { return e(format!("место {way:?}: {p:?} / {q:?}")); }
        for (x, y) in a.frags.iter().zip(&b.frags) { let g = |f: &Frag| match f { Frag::Text { x, y, w, h, text, node, .. } => (*x, *y, *w, *h, text.to_string(), *node), Frag::Bg { x, y, w, h, node, .. } => (*x, *y, *w, *h, String::new(), *node) }; let (x, y) = (g(x), g(y)); if x.4 != y.4 || x.5 != y.5 || [x.0 - y.0, x.1 - y.1, x.2 - y.2, x.3 - y.3].iter().any(|d| d.abs() > 0.02) { return e(format!("текст {way:?}: {x:?} / {y:?}")); } }
        for (x, y) in a.ch.iter().zip(&b.ch) { cmp(x, y, way)?; } way.pop(); Ok(())
    }
    /// Строчное содержимое display:table складывается в одну ячейку, а не в столбцы
    #[test] fn table_of_text() {
        let mut v = View::new(Fonts::new().unwrap(), Env { vw: 300.0, vh: 500.0, dark: false, js: true }); v.set_sheets(vec![Rc::new(Sheet::parse("body{margin:0}p{display:table;margin:0}span{display:inline-block}"))]);
        let d = crate::html::parse("<body><p>one two three four five <span id=a>six seven</span> eight nine ten eleven <a href=x>twelve</a> thirteen fourteen</p></body>"); v.layout(&d);
        fn cells(b: &LBox) -> usize { (b.disp == Display::Cell) as usize + b.ch.iter().map(cells).sum::<usize>() } let r = v.boxes.as_ref().unwrap().1.as_ref().unwrap(); assert_eq!(cells(r), 1); fn wide(b: &LBox) -> f32 { b.ch.iter().map(wide).fold(b.w, f32::max) } assert!(wide(r) <= 300.0);
    }
    /// Вёрстка с переносом нетронутых блоков обязана совпадать с вёрсткой с нуля
    #[test] fn partial_like_full() {
        let cls: Vec<&str> = CSS.split('}').filter_map(|r| r.split('{').next()?.strip_prefix('.')).map(|c| c.split([':', ' ']).next().unwrap()).collect();
        let fails: Vec<String> = std::thread::scope(|sc| (1..=16u32).map(|k| { let cls = &cls; sc.spawn(move || {
            let mut seed = k * 7919; let mut rnd = move |n: usize| { seed ^= seed << 13; seed ^= seed >> 17; seed ^= seed << 5; seed as usize % n };
            let env = Env { vw: 700.0, vh: 500.0, dark: false, js: true }; let mk = || { let mut v = View::new(Fonts::new().unwrap(), env); v.set_sheets(vec![Rc::new(Sheet::parse(CSS))]); v }; let mut out = vec![];
            for _ in 0..T {
                let pool: Vec<Rc<Sheet>> = [".p{color:blue;margin:3px}", "b,span{padding:2px}", ".f>*{width:30px}", "div .m~*{font-size:19px}", ".rel::before{content:'k'}", ".g:has(b){height:70px}", "@media (min-width:600px){li{border:3px solid}}", "p{display:inline-block!important}", "*{--q:1px}", ".no{display:block}"].iter().map(|s| Rc::new(Sheet::parse(s))).collect();
                let (mut v, mut w) = (mk(), mk()); let mut d = crate::html::parse("<html><body><div class='rel p'><p>one two</p><span>three</span></div><div class=f><div>a</div><div class=gr>b c d</div></div></body></html>"); v.layout(&d); let body = d.find_tag(0, "body").unwrap();
                for step in 0..60 {
                    let mut did = vec![]; for _ in 0..1 + rnd(2) {
                        let l: Vec<Id> = d.descendants(body).into_iter().filter(|&n| d.is_element(n)).collect(); let n = if l.is_empty() || rnd(12) == 0 { body } else { l[rnd(l.len())] };
                        let name = |rnd: &mut dyn FnMut(usize) -> usize| (0..rnd(4)).map(|_| cls[rnd(cls.len())]).collect::<Vec<_>>().join(" ");
                        match rnd(10) {
                            0..=2 if n != body => { let c = name(&mut rnd); did.push(format!("{n} class={c}")); d.set_attr(n, "class", Some(&c)); }
                            3..=5 if l.len() < 45 => { let t = ["div", "p", "span", "b", "button", "li", "section", "input", "td"][rnd(9)]; let c = name(&mut rnd); let e = d.element(t, vec![("class".into(), c.into())]); let x = d.create(crate::dom::Data::Text(["x", "hello big world", "lorem ipsum dolor sit amet consectetur adipiscing elit sed do", " "][rnd(4)].into())); if t != "input" { d.append(e, x); } let n = if d.tag(n) == "input" { body } else { n }; did.push(format!("+{t} {e} в {n}")); match d.children(n).first().copied() { Some(f) if rnd(2) == 0 => d.insert_before(n, e, f), _ => d.append(n, e) } }
                            6 if n != body => { did.push(format!("-{n}")); d.remove(n); }
                            7 => { let v = ["width:77px", "height:33px", "color:red", "margin-top:21px", "display:none", ""][rnd(6)]; did.push(format!("{n} style={v}")); d.set_attr(n, "style", Some(v)); }
                            _ => { let t: Vec<Id> = d.descendants(body).into_iter().filter(|&n| matches!(d.node(n).data, crate::dom::Data::Text(_))).collect(); if !t.is_empty() { let n = t[rnd(t.len())]; did.push(format!("текст {n}")); d.set_text(n, ["q", "a longer line of text that wraps somewhere", "", "mid size"][rnd(4)].into()); } }
                        }
                    }
                    if rnd(3) == 0 { let mut l = v.sheets.clone(); if l.len() > 1 && rnd(2) == 0 { let i = rnd(l.len()); l.remove(i); } else { let i = if rnd(2) == 0 { l.len() } else { rnd(l.len() + 1) }; l.insert(i, pool[rnd(pool.len())].clone()); } did.push(format!("таблиц {}", l.len())); w.set_sheets(l.clone()); v.trade(l); }
                    v.layout(&d); w.touch(); w.layout(&d.clone()); let (a, b) = (v.boxes.as_ref().unwrap(), w.boxes.as_ref().unwrap());
                    let show = |s: &Rc<Style>| { let mut v: Vec<_> = s.vars.iter().map(|x| format!("{x:?}")).collect(); v.sort(); let mut s = (**s).clone(); s.vars = Default::default(); format!("{v:?}{s:?}") }; if step % 8 == 0 { let (x, y) = (&v.styles.as_ref().unwrap().1, &w.styles.as_ref().unwrap().1); for i in 0..y.node.len() { if x.node[i].as_ref().map(show) != y.node[i].as_ref().map(show) { out.push(format!("поток {k}, шаг {step} {did:?}: стиль узла {i}\n{}", html(&d, body))); break; } } }
                    let r = match (&a.1, &b.1) { (Some(x), Some(y)) => cmp(x, y, &mut vec![]), (None, None) => Ok(()), _ => Err("нет корня".into()) }; if let Err(e) = r { out.push(format!("поток {k}, шаг {step} {did:?}: {e}\n{}", html(&d, body))); break; }
                }
            } out }) }).collect::<Vec<_>>().into_iter().flat_map(|h| h.join().unwrap()).collect());
        assert!(fails.is_empty(), "расхождений {} \n{}", fails.len(), { let mut f = fails.clone(); f.sort_by_key(|s| s.len()); f.into_iter().take(4).collect::<Vec<_>>().join("\n\n") });
    }
}
