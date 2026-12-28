//! Формат сообщений между главным процессом и закрытыми процессами вкладок.
//! Разбор ничему не верит: длины сверяются с остатком сообщения, номера — с таблицами, иначе сообщение отвергается.
use crate::engine::{frame::{Frame, Post}, *};
use crate::img::{Img, Pixels};
use crate::net::{self, NetErr};
use crate::paint::*;
use crate::style::BStyle;
use crate::text::FontKey;
use crate::url::Url;
use crate::ws::Say;
use std::collections::HashMap;
use std::sync::Arc;

pub struct Rd<'a> { b: &'a [u8], i: usize }
impl<'a> Rd<'a> {
    pub fn new(b: &'a [u8]) -> Rd<'a> { Rd { b, i: 0 } }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> { let e = self.i.checked_add(n)?; let r = self.b.get(self.i..e)?; self.i = e; Some(r) }
    fn left(&self) -> usize { self.b.len() - self.i }
}
pub trait Wire: Sized {
    fn put(&self, o: &mut Vec<u8>);
    fn get(r: &mut Rd) -> Option<Self>;
    fn put_all(v: &[Self], o: &mut Vec<u8>) { for x in v { x.put(o); } }
    fn get_all(n: usize, r: &mut Rd) -> Option<Vec<Self>> { let mut v = Vec::with_capacity(n.min(1024)); for _ in 0..n { v.push(Self::get(r)?); } Some(v) }
}
/// Разбирает сообщение целиком: лишнего в хвосте быть не должно
pub fn read<T: Wire>(b: &[u8]) -> Option<T> { let mut r = Rd::new(b); let v = T::get(&mut r)?; (r.left() == 0).then_some(v) }

macro_rules! num { ($($t:ty),*) => { $(impl Wire for $t { fn put(&self, o: &mut Vec<u8>) { o.extend_from_slice(&self.to_le_bytes()); } fn get(r: &mut Rd) -> Option<Self> { Some(<$t>::from_le_bytes(r.take(std::mem::size_of::<$t>())?.try_into().ok()?)) } })* } }
num!(u16, u32, u64, i32, i64);
impl Wire for u8 {
    fn put(&self, o: &mut Vec<u8>) { o.push(*self); } fn get(r: &mut Rd) -> Option<Self> { r.take(1).map(|b| b[0]) }
    fn put_all(v: &[u8], o: &mut Vec<u8>) { o.extend_from_slice(v); } fn get_all(n: usize, r: &mut Rd) -> Option<Vec<u8>> { r.take(n).map(|b| b.to_vec()) }
}
// NaN из чужого процесса превращается в ноль: дальше с числами считает рисование
impl Wire for f32 { fn put(&self, o: &mut Vec<u8>) { self.to_bits().put(o); } fn get(r: &mut Rd) -> Option<f32> { let x = f32::from_bits(u32::get(r)?); Some(if x.is_nan() { 0.0 } else { x }) } }
impl Wire for f64 { fn put(&self, o: &mut Vec<u8>) { self.to_bits().put(o); } fn get(r: &mut Rd) -> Option<f64> { Some(f64::from_bits(u64::get(r)?)) } }
impl Wire for bool { fn put(&self, o: &mut Vec<u8>) { o.push(*self as u8); } fn get(r: &mut Rd) -> Option<bool> { match u8::get(r)? { 0 => Some(false), 1 => Some(true), _ => None } } }
impl Wire for usize { fn put(&self, o: &mut Vec<u8>) { (*self as u64).put(o); } fn get(r: &mut Rd) -> Option<usize> { u64::get(r)?.try_into().ok() } }
impl Wire for () { fn put(&self, _: &mut Vec<u8>) {} fn get(_: &mut Rd) -> Option<()> { Some(()) } }
impl<T: Wire> Wire for Vec<T> { fn put(&self, o: &mut Vec<u8>) { (self.len() as u32).put(o); T::put_all(self, o); } fn get(r: &mut Rd) -> Option<Vec<T>> { let n = u32::get(r)? as usize; if n > r.left() { return None; } T::get_all(n, r) } }
fn put_str(s: &str, o: &mut Vec<u8>) { (s.len() as u32).put(o); o.extend_from_slice(s.as_bytes()); }
fn get_str<'a>(r: &mut Rd<'a>) -> Option<&'a str> { let n = u32::get(r)? as usize; std::str::from_utf8(r.take(n)?).ok() }
impl Wire for String { fn put(&self, o: &mut Vec<u8>) { put_str(self, o); } fn get(r: &mut Rd) -> Option<String> { get_str(r).map(|s| s.to_string()) } }
impl Wire for Arc<str> { fn put(&self, o: &mut Vec<u8>) { put_str(self, o); } fn get(r: &mut Rd) -> Option<Arc<str>> { get_str(r).map(|s| s.into()) } }
impl Wire for Arc<crate::mf::Pic> { fn put(&self, o: &mut Vec<u8>) { (**self).put(o); } fn get(r: &mut Rd) -> Option<Self> { Some(Arc::new(Wire::get(r)?)) } }
impl<T: Wire> Wire for Option<T> { fn put(&self, o: &mut Vec<u8>) { match self { None => o.push(0), Some(x) => { o.push(1); x.put(o); } } } fn get(r: &mut Rd) -> Option<Option<T>> { match u8::get(r)? { 0 => Some(None), 1 => Some(Some(T::get(r)?)), _ => None } } }
impl<T: Wire, E: Wire> Wire for Result<T, E> { fn put(&self, o: &mut Vec<u8>) { match self { Ok(x) => { o.push(1); x.put(o); } Err(e) => { o.push(0); e.put(o); } } } fn get(r: &mut Rd) -> Option<Self> { match u8::get(r)? { 1 => Some(Ok(T::get(r)?)), 0 => Some(Err(E::get(r)?)), _ => None } } }
impl<T: Wire + Copy + Default, const N: usize> Wire for [T; N] { fn put(&self, o: &mut Vec<u8>) { for x in self { x.put(o); } } fn get(r: &mut Rd) -> Option<Self> { let mut a = [T::default(); N]; for x in &mut a { *x = T::get(r)?; } Some(a) } }
macro_rules! tup { ($($n:ident)*) => { #[allow(non_snake_case)] impl<$($n: Wire),*> Wire for ($($n,)*) { fn put(&self, o: &mut Vec<u8>) { let ($($n,)*) = self; $($n.put(o);)* } fn get(r: &mut Rd) -> Option<Self> { Some(($($n::get(r)?,)*)) } } } }
tup!(A B); tup!(A B C); tup!(A B C D);

#[macro_export]
macro_rules! rec { ($($t:path { $($f:ident),* })*) => { $(impl $crate::wire::Wire for $t { fn put(&self, o: &mut Vec<u8>) { $($crate::wire::Wire::put(&self.$f, o);)* } fn get(r: &mut $crate::wire::Rd) -> Option<Self> { Some(Self { $($f: $crate::wire::Wire::get(r)?),* }) } })* } }
/// Варианты с номерами. Не перечисленное по каналу не ходит: пишется номер 255, который читатель отвергает.
#[macro_export]
macro_rules! cases { ($t:path { $($n:literal $v:ident $(($($a:ident),*))? $({$($f:ident),*})?;)* }) => { impl $crate::wire::Wire for $t {
    fn put(&self, o: &mut Vec<u8>) { #[allow(unreachable_patterns)] match self { $(Self::$v $(($($a),*))? $({$($f),*})? => { o.push($n); $($($crate::wire::Wire::put($a, o);)*)? $($($crate::wire::Wire::put($f, o);)*)? })* _ => o.push(255) } }
    fn get(r: &mut $crate::wire::Rd) -> Option<Self> { Some(match <u8 as $crate::wire::Wire>::get(r)? { $($n => Self::$v $(($({ let $a = $crate::wire::Wire::get(r)?; $a }),*))? $({$($f: $crate::wire::Wire::get(r)?),*})?,)* _ => return None }) }
} } }

rec! { Url { scheme, host, port, path, query, fragment } Opts { dark, block, images, js, row } R { x, y, w, h } Stick { y, h, top, bottom, down, up } Area { r, clip, layer, node, at, max } Hit { r, clip, layer, kind, edit } Post { to, from, data, origin, want } Frame { path, anc, opaque, nofull, deny, name } }
cases! { Key { 0 Char(a); 1 Back; 2 Delete; 3 Left; 4 Right; 5 Up; 6 Down; 7 Home; 8 End; 9 Enter; 10 Tab; 11 SelectAll; 12 Escape; 13 Copy(a); 14 Paste(a); } }
cases! { Mouse { 0 Down; 1 Up; 2 Move; 3 Leave; } }
cases! { BStyle { 0 None; 1 Solid; 2 Dashed; 3 Dotted; 4 Double; } }
cases! { HitKind { 0 Link(a); 1 Node(a); 2 Text; 3 Frame(a); 4 Cover; } }
cases! { Page { 0 Doc { url, status, ctype, csp, body }; 1 Download { url, name, size }; } }
cases! { Say { 0 Open(a); 1 Text(a); 2 Bin(a); 3 Close(a, b, c); } }
// Команды окна вкладке. Load ходит только наверх, от страницы к её встроенной: загружает всегда главный процесс и отдаёт готовое.
cases! { Cmd { 0 Html { url, html }; 1 Given { referrer, page }; 2 Resize(a, b); 3 Opts(a); 4 Click(a); 5 Choose(a, b); 6 Key(a); 7 Blur; 8 Stop; 9 Mouse(a, b, c, d, e, f); 10 Press { vk, key, code, m, rep, act }; 11 Release { vk, key, code, m }; 12 Scroll(a); 13 Show(a); 14 Wheel(a, b, c); 15 Roll(a, b, c, d, e); 16 Pop(a, b); 17 Hash(a); 18 Icon(a); 19 Full(a); 20 Fill { site, node, user, pass }; 21 Post(a); 22 Far(a); 23 Load { url, post, referrer, allow_http }; } }
// События вкладки окну. Список рисования ходит отдельно, Load и ошибки загрузки главный процесс знает сам.
cases! { Ev { 0 Commit { url, title }; 1 Done; 2 Download { url, name, size, referrer }; 3 Navigate { url, post, replace }; 4 Menu { node, items, sel }; 5 Focus(a); 6 Held; 7 Roll(a, b); 8 Blocked(a); 9 Copy(a); 10 Crashed; 11 Title(a); 12 Hist { url, replace, idx }; 13 Go(a); 14 Scroll(a, b); 15 Open(a, b); 16 Say(a); 17 Unkey(a, b); 18 Icon(a, b); 19 Loading(a); 20 Full(a); 21 Sign(a); 22 Post(a); 23 Top(a, b); 24 Failed { url, err }; 25 Seal(a, b); } }
cases! { crate::pass::Sign { 0 Field(a); 1 Here(a); 2 Sent(a, b); } }
impl Wire for NetErr {
    fn put(&self, o: &mut Vec<u8>) { match self { NetErr::Offline => o.push(0), NetErr::Dns => o.push(1), NetErr::Connect => o.push(2), NetErr::Timeout => o.push(3), NetErr::Redirects => o.push(4), NetErr::Insecure(s) => { o.push(5); s.put(o); } NetErr::Blocked => o.push(6), NetErr::TooBig => o.push(7), NetErr::Cancelled => o.push(8), NetErr::Cert(s) => { o.push(9); put_str(s, o); } NetErr::Other(s) => { o.push(9); s.put(o); } NetErr::Foreign(n) => { o.push(10); n.put(o); } } }
    fn get(r: &mut Rd) -> Option<NetErr> { Some(match u8::get(r)? { 0 => NetErr::Offline, 1 => NetErr::Dns, 2 => NetErr::Connect, 3 => NetErr::Timeout, 4 => NetErr::Redirects, 5 => NetErr::Insecure(String::get(r)?), 6 => NetErr::Blocked, 7 => NetErr::TooBig, 8 => NetErr::Cancelled, 9 => NetErr::Other(String::get(r)?), 10 => NetErr::Foreign(u32::get(r)?), _ => return None }) }
}
impl Wire for net::Body { fn put(&self, o: &mut Vec<u8>) { self.0.put(o); self.1.put(o); self.2.put(o); } fn get(r: &mut Rd) -> Option<net::Body> { Some(Arc::new((Wire::get(r)?, Wire::get(r)?, Wire::get(r)?))) } }
impl Wire for Pixels { fn put(&self, o: &mut Vec<u8>) { self.w.put(o); self.h.put(o); self.data.put(o); } fn get(r: &mut Rd) -> Option<Pixels> { let p = Pixels { w: u32::get(r)?, h: u32::get(r)?, data: Wire::get(r)? }; (p.w > 0 && p.h > 0 && p.w <= 16_384 && p.h <= 16_384 && p.data.len() as u64 == p.w as u64 * p.h as u64 * 4).then_some(p) } }

/// Просьбы закрытого процесса, на которые нужен ответ
pub enum Call {
    Sub { url: Url, referrer: Option<Url>, top: Url, outer: Option<Url>, accept: String, max: usize },
    Fetch { url: Url, method: String, headers: Vec<(String, String)>, body: Option<Vec<u8>>, mode: u8, creds: u8, redirect: u8, page: Url, outer: Option<Url>, max: usize },
    /// страница для <iframe>; anc — в какие страницы она вложена
    Frame { url: Url, post: Option<(String, Vec<u8>)>, referrer: Option<Url>, anc: Vec<Url> },
    /// кусок видео или звука
    Part { url: Url, referrer: Option<Url>, top: Url, outer: Option<Url>, from: u64, len: u32, cors: bool },
    Cookies(Url), Store(String), Idb { origin: String, op: String, name: String, id: u32, k: String, v: String, back: bool, top: usize }, /// ответы, отложенные сайтом впрок
    Shelf { origin: String, op: u8, id: String, body: Vec<u8> },
}
cases! { Call { 0 Sub { url, referrer, top, outer, accept, max }; 1 Fetch { url, method, headers, body, mode, creds, redirect, page, outer, max }; 2 Frame { url, post, referrer, anc }; 3 Cookies(a); 4 Store(a); 5 Idb { origin, op, name, id, k, v, back, top }; 6 Part { url, referrer, top, outer, from, len, cors }; 7 Shelf { origin, op, id, body }; } }
rec! { crate::player::Piece { from, total, data, whole, away } }
impl Wire for crate::mf::Pic { fn put(&self, o: &mut Vec<u8>) { self.w.put(o); self.h.put(o); self.hd.put(o); self.full.put(o); self.data.put(o); } fn get(r: &mut Rd) -> Option<Self> { let p = crate::mf::Pic { w: u32::get(r)?, h: u32::get(r)?, hd: bool::get(r)?, full: bool::get(r)?, data: Wire::get(r)? }; (p.good()).then_some(p) } }
/// Часть веб-шрифта: номер файла, переменный ли он, насыщенность, курсив, какие буквы
#[derive(Clone)]
pub struct Part { pub file: u32, pub var: bool, pub weight: (u16, u16), pub italic: bool, pub range: Vec<(u32, u32)> }
rec! { net::Fetched { status, url, headers, body, opaque } }
rec! { Part { file, var, weight, italic, range } }
/// Всё, что закрытый процесс говорит главному
pub enum Up {
    Ev(Ev), Call(u32, Call), SetCookie(Url, String), /// запись в localStorage: источник, действие, ключ, значение
    Write(String, u8, String, String), Sock { n: u32, url: Url, protocols: Vec<String>, origin: String, top: Url, outer: Option<Url> }, Send(u32, Vec<u8>, bool), Took(u32, usize), Close(u32, Option<(u16, String)>),
    File(u32, Vec<u8>), NoFile(u32), Font(String, Vec<Part>), NoFont(String), Pix(u64, Option<Pixels>), /// видео: готовый кадр, звук, тишина
    Film(u32, Arc<crate::mf::Pic>), Sound(u32, Vec<u8>), Hush(u32), /// встроенная страница чужого сайта: команда ей, просьба завести для неё процесс, она больше не нужна
    Kid(u32, Cmd), KidNew { id: u32, ticket: u32, frame: Frame, w: f32, h: f32, opts: Opts, csp: Vec<String> }, KidEnd(u32),
}
cases! { Up { 0 Ev(a); 1 Call(a, b); 2 SetCookie(a, b); 3 Write(a, b, c, d); 4 Sock { n, url, protocols, origin, top, outer }; 5 Send(a, b, c); 6 Took(a, b); 7 Close(a, b); 8 File(a, b); 9 NoFile(a); 10 Font(a, b); 11 NoFont(a); 12 Pix(a, b); 13 Film(a, b); 14 Sound(a, b); 15 Hush(a); 16 Kid(a, b); 17 KidNew { id, ticket, frame, w, h, opts, csp }; 18 KidEnd(a); } }
/// Первый байт сообщения со списком рисования: он разбирается с таблицами картинок и вложенных страниц
pub const LIST: u8 = 200;
/// Первый байт сообщения с кадром видео
pub const FILM: u8 = 13;
/// Ответ IndexedDB
pub enum Ans { Undef, Null, Quota, Str(String), Num(f64), List(Vec<String>), Dbs(Vec<(String, f64)>) }
cases! { Ans { 0 Undef; 1 Null; 2 Quota; 3 Str(a); 4 Num(a); 5 List(a); 6 Dbs(a); } }
/// Всё, что главный процесс говорит закрытому
pub enum Down { Init(Opts, f32, f32, Option<Frame>), Cmd(Cmd), Reply(u32, Vec<u8>), Sock(u32, Say), Sent(u32, usize), /// распаковать картинку к такому размеру
    Decode(u64, u32, u32), /// localStorage этого источника изменила другая вкладка; пусто — стёрто всё
    Stale(String), /// событие чужой встроенной страницы и пустой список с её размерами: сам рисунок странице не показывают
    Kid(u32, Ev), KidList(u32, Vec<u8>) }
cases! { Down { 0 Init(a, b, c, d); 1 Cmd(a); 2 Reply(a, b); 3 Sock(a, b); 4 Sent(a, b); 5 Decode(a, b, c); 6 Stale(a); 7 Kid(a, b); 8 KidList(a, b); } }

/// Сообщение с длиной впереди
pub fn pack(m: &impl Wire) -> Vec<u8> { let mut o = vec![0u8; 4]; m.put(&mut o); seal(o) }
pub fn seal(mut o: Vec<u8>) -> Vec<u8> { let n = (o.len() - 4) as u32; o[..4].copy_from_slice(&n.to_le_bytes()); o }
/// Длиннее сообщения не бывает
pub const MAX: usize = 512 << 20;

// ---------- Список рисования ----------
// Картинки и вложенные страницы повторяются от кадра к кадру, поэтому передаются один раз. Обе стороны помнят ровно то,
// что было в последнем списке, и потому не спрашивают друг друга, что ещё нужно.

const DEEP: u32 = 24;
/// Пишущая сторона: картинка и её версия, вложенный список и его номер
#[derive(Default)]
pub struct Enc { imgs: HashMap<u64, (Arc<Img>, u64)>, lists: HashMap<usize, (Arc<List>, u32)>, next: u32, prev: HashMap<u64, Arc<Img>> }
#[derive(Default)]
struct Fonts { m: HashMap<Arc<FontKey>, u32>, v: Vec<Arc<FontKey>> }
impl Enc {
    pub fn list(&mut self, l: &Arc<List>) -> Vec<u8> {
        let (mut im, mut ls) = (HashMap::new(), HashMap::new()); let mut o = vec![0, 0, 0, 0, LIST]; self.write(l, &mut o, &mut im, &mut ls, 0);
        self.prev = std::mem::take(&mut self.imgs).into_iter().map(|(k, v)| (k, v.0)).collect(); self.imgs = im; self.lists = ls; seal(o)
    }
    /// Картинка из последних двух списков: просьба о распаковке могла разминуться с новым кадром
    pub fn find(&self, id: u64) -> Option<Arc<Img>> { self.imgs.get(&id).map(|x| x.0.clone()).or_else(|| self.prev.get(&id).cloned()) }
    fn write(&mut self, l: &Arc<List>, out: &mut Vec<u8>, im: &mut HashMap<u64, (Arc<Img>, u64)>, ls: &mut HashMap<usize, (Arc<List>, u32)>, deep: u32) {
        let mut f = Fonts::default(); let mut b = Vec::with_capacity(l.items.len() * 64 + 256); let o = &mut b;
        let List { far, js, clear, frames, moves, keys, wheel, grabs, boxes, sticks, areas, vh, items, clips, bends, hits, w, h, bg, anchors } = &**l;
        far.put(o); js.put(o); clear.put(o); frames.put(o); moves.put(o); keys.put(o); wheel.put(o); grabs.put(o); boxes.put(o); sticks.put(o); areas.put(o); vh.put(o); clips.put(o); bends.put(o); hits.put(o); w.put(o); h.put(o); bg.put(o);
        (anchors.len() as u32).put(o); for (k, v) in anchors { k.put(o); v.put(o); }
        (items.len() as u32).put(o);
        for i in items {
            i.y0.put(o); i.y1.put(o); i.clip.put(o); i.layer.put(o); i.tf.put(o); i.alpha.put(o);
            match &i.it {
                Item::Rect { r, c, rad } => { o.push(0); r.put(o); c.put(o); rad.put(o); } Item::Shadow { r, cut, c, rad, blur } => { o.push(1); r.put(o); cut.put(o); c.put(o); rad.put(o); blur.put(o); }
                Item::Border { r, w, c, s, rad } => { o.push(2); r.put(o); w.put(o); c.put(o); for x in s { x.put(o); } rad.put(o); } Item::Gradient { r, rad, angle, stops } => { o.push(3); r.put(o); rad.put(o); angle.put(o); stops.put(o); }
                Item::Text { r, text, font, ls, c, deco, dc } => { let k = match f.m.get(font) { Some(k) => *k, None => { let k = f.v.len() as u32; f.v.push(font.clone()); f.m.insert(font.clone(), k); k } }; o.push(4); r.put(o); text.put(o); k.put(o); ls.put(o); c.put(o); deco.put(o); dc.put(o); }
                Item::Image { r, dest, img, rad, tile } => {
                    o.push(5); r.put(o); dest.put(o); rad.put(o); tile.put(o); img.id.put(o);
                    if im.get(&img.id).or_else(|| self.imgs.get(&img.id)).is_some_and(|x| x.1 == img.ver) { o.push(0); } else { o.push(1); img.w.put(o); img.h.put(o); img.raw.put(o); }
                    im.insert(img.id, (img.clone(), img.ver)); }
                Item::Path { d, m, fill, stroke, sw, evenodd } => { o.push(6); d.put(o); m.put(o); fill.put(o); stroke.put(o); sw.put(o); evenodd.put(o); } Item::Caret { r, c } => { o.push(7); r.put(o); c.put(o); } Item::Video { r, dest, id, rad } => { o.push(9); r.put(o); dest.put(o); (*id as u32).put(o); rad.put(o); } Item::Frost { r, blur, rad } => { o.push(10); r.put(o); blur.put(o); rad.put(o); }
                Item::Frame { r, list, sy } => {
                    o.push(8); r.put(o); sy.put(o); let p = Arc::as_ptr(list) as usize;
                    if deep >= DEEP { o.push(2); } else if let Some(n) = ls.get(&p).map(|x| x.1) { o.push(0); n.put(o); }
                    // Уже переданный список остаётся у читателя вместе со своими картинками
                    else if let Some((l, n)) = self.lists.get(&p).cloned() { self.keep(&l, im, ls); o.push(0); n.put(o); ls.insert(p, (l, n)); }
                    else { self.next += 1; let n = self.next; o.push(1); n.put(o); self.write(list, o, im, ls, deep + 1); ls.insert(p, (list.clone(), n)); } }
            }
        }
        (f.v.len() as u32).put(out); for k in &f.v { k.family.put(out); k.size.put(out); k.weight.put(out); k.italic.put(out); } out.extend_from_slice(&b);
    }
    fn keep(&self, l: &Arc<List>, im: &mut HashMap<u64, (Arc<Img>, u64)>, ls: &mut HashMap<usize, (Arc<List>, u32)>) {
        for i in &l.items { match &i.it { Item::Image { img, .. } => if let Some(x) = self.imgs.get(&img.id) { im.entry(img.id).or_insert_with(|| x.clone()); }, Item::Frame { list, .. } => { let p = Arc::as_ptr(list) as usize; if let (Some(x), false) = (self.lists.get(&p), ls.contains_key(&p)) { ls.insert(p, x.clone()); self.keep(list, im, ls); } } _ => {} } }
    }
}

/// Читающая сторона. make создаёт у себя картинку по чужому номеру, размеру и готовым пикселям.
#[derive(Default)]
pub struct Dec { imgs: HashMap<u64, Arc<Img>>, lists: Lists, /// контуры: одинаковая строка остаётся тем же объектом, иначе окно строило бы их заново в каждом кадре
    paths: HashMap<Arc<str>, u32>, turn: u32 }
/// Список и номера картинок и списков, на которые он ссылается
type Lists = HashMap<u32, (Arc<List>, Arc<(Vec<u64>, Vec<u32>)>)>;
pub struct Make<'a> { /// чей это список: номера проигрывателей разных процессов не должны пересечься
    pub own: u64, pub img: &'a dyn Fn(u64, u32, u32, Option<Pixels>, Option<&Arc<Img>>) -> Img, pub font: &'a dyn Fn(Arc<str>) -> Arc<str>, /// рисунок чужой встроенной страницы по её номеру
    pub kid: &'a dyn Fn(u32) -> Option<Arc<List>> }
impl Dec {
    pub fn list(&mut self, b: &[u8], mk: &Make) -> Option<Arc<List>> {
        self.turn = self.turn.wrapping_add(1); let t = self.turn; if self.paths.len() > 2000 { self.paths.retain(|_, x| t.wrapping_sub(*x) < 8); }
        let (mut im, mut ls) = (HashMap::new(), HashMap::new()); let mut r = Rd::new(b); let l = self.read(&mut r, mk, &mut im, &mut ls, 0)?.0; if r.left() != 0 { return None; } self.imgs = im; self.lists = ls; Some(l)
    }
    pub fn find(&self, id: u64) -> Option<&Arc<Img>> { self.imgs.get(&id) }
    fn read(&mut self, r: &mut Rd, mk: &Make, im: &mut HashMap<u64, Arc<Img>>, ls: &mut Lists, deep: u32) -> Option<(Arc<List>, Arc<(Vec<u64>, Vec<u32>)>)> {
        if deep > DEEP { return None; } let (mut own, mut kids) = (vec![], vec![]);
        let n = u32::get(r)? as usize; if n > r.left() { return None; } let mut fonts = Vec::with_capacity(n.min(256));
        for _ in 0..n { let k = FontKey { family: (mk.font)(Wire::get(r)?), size: u32::get(r)?.clamp(1, 64 * 4000), weight: u16::get(r)?.clamp(1, 999), italic: Wire::get(r)? }; fonts.push(Arc::new(k)); }
        let far = u32::get(r)?; let (js, clear, frames, moves, keys, wheel, grabs) = (Wire::get(r)?, Wire::get(r)?, Vec::<(u32, R, u32, u16)>::get(r)?, Wire::get(r)?, Wire::get(r)?, Wire::get(r)?, Vec::<(R, u16)>::get(r)?);
        let (boxes, sticks, areas, vh, clips, bends, hits) = (Vec::<(R, u32, u16, u32)>::get(r)?, Vec::<Stick>::get(r)?, Vec::<Area>::get(r)?, f32::get(r)?, Vec::<(R, f32)>::get(r)?, Vec::<crate::svg::M>::get(r)?, Vec::<Hit>::get(r)?); let (w, h, bg) = (Wire::get(r)?, Wire::get(r)?, Wire::get(r)?);
        let k = clips.len() as u32; if k == 0 || frames.iter().any(|x| x.2 >= k) || boxes.iter().any(|x| x.1 >= k) || areas.iter().any(|x| x.clip >= k) || hits.iter().any(|x| x.clip >= k) { return None; }
        // Границы сдвига липких блоков попадают в clamp, который не прощает перепутанных концов
        if sticks.iter().any(|s| -s.up > s.down) { return None; }
        let n = u32::get(r)? as usize; if n > r.left() { return None; } let mut anchors = HashMap::with_capacity(n.min(1024)); for _ in 0..n { anchors.insert(Wire::get(r)?, Wire::get(r)?); }
        let n = u32::get(r)? as usize; if n > r.left() { return None; } let mut items = Vec::with_capacity(n.min(r.left() / 24 + 1));
        for _ in 0..n {
            let (y0, y1, clip, layer, tf, alpha) = (f32::get(r)?, f32::get(r)?, u32::get(r)?, u16::get(r)?, u16::get(r)?, f32::get(r)?); if clip >= k || tf > 0 && tf as usize >= bends.len() { return None; }
            let it = match u8::get(r)? {
                0 => Item::Rect { r: Wire::get(r)?, c: Wire::get(r)?, rad: Wire::get(r)? }, 1 => Item::Shadow { r: Wire::get(r)?, cut: Wire::get(r)?, c: Wire::get(r)?, rad: Wire::get(r)?, blur: Wire::get(r)? },
                2 => Item::Border { r: Wire::get(r)?, w: Wire::get(r)?, c: Wire::get(r)?, s: [Wire::get(r)?, Wire::get(r)?, Wire::get(r)?, Wire::get(r)?], rad: Wire::get(r)? }, 3 => Item::Gradient { r: Wire::get(r)?, rad: Wire::get(r)?, angle: Wire::get(r)?, stops: Wire::get(r)? },
                4 => { let (q, text, f) = (Wire::get(r)?, Wire::get(r)?, u32::get(r)?); Item::Text { r: q, text, font: fonts.get(f as usize)?.clone(), ls: Wire::get(r)?, c: Wire::get(r)?, deco: Wire::get(r)?, dc: Wire::get(r)? } }
                5 => {
                    let (q, dest, rad, tile, id) = (Wire::get(r)?, Wire::get(r)?, Wire::get(r)?, Wire::get(r)?, u64::get(r)?);
                    let img = if bool::get(r)? { let (w, h) = (u32::get(r)?, u32::get(r)?); let raw = Option::<Pixels>::get(r)?; if w == 0 || h == 0 || w > 16_384 || h > 16_384 || raw.as_ref().is_some_and(|p| (p.w, p.h) != (w, h)) { return None; } Arc::new((mk.img)(id, w, h, raw, im.get(&id).or_else(|| self.imgs.get(&id)))) } else { im.get(&id).or_else(|| self.imgs.get(&id))?.clone() };
                    own.push(id); im.insert(id, img.clone()); Item::Image { r: q, dest, img, rad, tile }
                }
                6 => Item::Path { d: { let s = get_str(r)?; let d = match self.paths.get_key_value(s) { Some(x) => x.0.clone(), None => s.into() }; self.paths.insert(d.clone(), self.turn); d }, m: Wire::get(r)?, fill: Wire::get(r)?, stroke: Wire::get(r)?, sw: Wire::get(r)?, evenodd: Wire::get(r)? }, 7 => Item::Caret { r: Wire::get(r)?, c: Wire::get(r)? }, 9 => Item::Video { r: Wire::get(r)?, dest: Wire::get(r)?, id: crate::sound::key(mk.own, u32::get(r)?), rad: Wire::get(r)? },
                10 => Item::Frost { r: Wire::get(r)?, blur: f32::get(r)?.clamp(0.0, 200.0), rad: Wire::get(r)? },
                8 => {
                    let (q, sy) = (Wire::get(r)?, Wire::get(r)?);
                    let list = match u8::get(r)? { 0 => { let n = u32::get(r)?; kids.push(n); match ls.get(&n) { Some(l) => l.0.clone(), None => { let l = self.lists.get(&n)?.clone(); self.keep(&l.1, im, ls); ls.insert(n, l.clone()); l.0 } } } 1 => { let n = u32::get(r)?; kids.push(n); let l = self.read(r, mk, im, ls, deep + 1)?; ls.insert(n, l.clone()); l.0 } _ => continue };
                    let list = if list.far != 0 { (mk.kid)(list.far).unwrap_or(list) } else { list }; Item::Frame { r: q, list, sy }
                }
                _ => return None,
            };
            items.push(DItem { y0, y1, clip, layer, tf, alpha, it });
        }
        Some((Arc::new(List { far, js, clear, frames, moves, keys, wheel, grabs, boxes, sticks, areas, vh, items, clips, bends, hits, w, h, bg, anchors }), Arc::new((own, kids))))
    }
    /// То же множество, что и у пишущей стороны: всё, на что ссылается оставленный список
    fn keep(&self, l: &(Vec<u64>, Vec<u32>), im: &mut HashMap<u64, Arc<Img>>, ls: &mut Lists) {
        for k in &l.0 { if let Some(x) = self.imgs.get(k) { im.entry(*k).or_insert_with(|| x.clone()); } }
        for k in &l.1 { if let (Some(x), false) = (self.lists.get(k), ls.contains_key(k)) { ls.insert(*k, x.clone()); self.keep(&x.1, im, ls); } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> (Arc<List>, Arc<List>, Arc<Img>) {
        let f = Arc::new(FontKey::new("Segoe UI", 16.0, 400)); let img = Arc::new(Img::raw(77, Pixels { w: 2, h: 1, data: vec![1, 2, 3, 4, 5, 6, 7, 8] })); let r = R::new(1.0, 2.0, 3.0, 4.0);
        let it = |it| DItem { y0: 0.0, y1: 9.0, clip: 0, layer: 0, tf: 0, alpha: 1.0, it }; let pic = || it(Item::Image { r, dest: r, img: img.clone(), rad: [0.0; 4], tile: (false, true) });
        let kid = Arc::new(List { clips: vec![(r, 0.0)], items: vec![pic(), it(Item::Text { r, text: "внутри".into(), font: f.clone(), ls: 0.5, c: 1, deco: 0, dc: 2 })], ..Default::default() });
        let top = Arc::new(List { clips: vec![(r, 0.0)], anchors: HashMap::from([("a".to_string(), 5.0)]), hits: vec![Hit { r, clip: 0, layer: 0, kind: HitKind::Link("https://a.de/".into()), edit: true }], items: vec![it(Item::Border { r, w: [1.0; 4], c: [2; 4], s: [BStyle::Dashed; 4], rad: [0.0; 4] }), it(Item::Text { r, text: "Привет".into(), font: f, ls: 0.0, c: 1, deco: 0, dc: 2 }), pic(), it(Item::Frame { r, list: kid.clone(), sy: 7.0 })], ..Default::default() });
        (top, kid, img)
    }
    fn dec(d: &mut Dec, b: &[u8]) -> Option<Arc<List>> { d.list(b.get(5..)?, &Make { own: 1, img: &|id, w, h, raw, _| Img { id: id + 1000, bytes: vec![], w, h, raw, ver: 1, far: None }, font: &|f| f, kid: &|_| None }) }
    #[test] fn lists_travel_once() {
        let (top, _, _) = sample(); let (mut e, mut d) = (Enc::default(), Dec::default()); let a = e.list(&top); let x = dec(&mut d, &a).unwrap(); assert_eq!(x.items.len(), 4); assert_eq!(x.anchors["a"], 5.0); assert_eq!(x.hits[0].kind, HitKind::Link("https://a.de/".into()));
        // Второй раз картинка и вложенная страница не передаются, но остаются теми же
        let b = e.list(&top); assert!(b.len() < a.len()); let y = dec(&mut d, &b).unwrap(); let (Item::Frame { list: p, .. }, Item::Frame { list: q, .. }) = (&x.items[3].it, &y.items[3].it) else { panic!() }; assert!(Arc::ptr_eq(p, q));
        // Список без них забывает их на обеих сторонах, следующий передаёт заново
        let empty = Arc::new(List { clips: top.clips.clone(), ..Default::default() }); let c = e.list(&empty); dec(&mut d, &c).unwrap(); assert!(d.imgs.is_empty() && d.lists.is_empty()); let z = e.list(&top); assert_eq!(z.len(), a.len()); assert!(dec(&mut d, &z).is_some());
    }
    #[test] fn garbage_is_refused() {
        let (top, _, _) = sample(); let a = Enc::default().list(&top); let mut s = 12345u32; let mut rnd = move || { s ^= s << 13; s ^= s >> 17; s ^= s << 5; s };
        for n in 0..a.len() { assert!(dec(&mut Dec::default(), &a[..n]).is_none(), "обрезанное на {n} принято"); }
        // Испорченное сообщение либо отвергается, либо даёт список, у которого все номера на месте
        for _ in 0..20_000 { let mut b = a.clone(); for _ in 0..1 + rnd() % 4 { let i = 5 + rnd() as usize % (b.len() - 5); b[i] = rnd() as u8; } if let Some(l) = dec(&mut Dec::default(), &b) { assert!(l.items.iter().all(|i| (i.clip as usize) < l.clips.len())); l.off(2, 10.0); l.area(1.0, 2.0, 3.0, 4.0, 5.0); } let _ = read::<Up>(&b[5..]); let _ = read::<Down>(&b[4..]); }
        assert!(read::<Down>(&[1, 255]).is_none()); assert!(read::<Vec<u32>>(&[255, 255, 255, 255, 1]).is_none());
    }
    #[test] fn messages() {
        let u = Url::parse("https://a.de:8443/x?q=1#f").unwrap();
        let m = Up::Ev(Ev::Navigate { url: u.clone(), post: Some(("t".into(), vec![1, 2])), replace: true }); let Some(Up::Ev(Ev::Navigate { url, post, replace })) = read::<Up>(&pack(&m)[4..]) else { panic!() }; assert_eq!((url, post, replace), (u, Some(("t".to_string(), vec![1u8, 2])), true));
        let Some(Down::Cmd(Cmd::Press { vk, key, act, .. })) = read::<Down>(&pack(&Down::Cmd(Cmd::Press { vk: 65, key: "ф".into(), code: "KeyA".into(), m: 1, rep: false, act: Some(Key::Char("ф".into())) }))[4..]) else { panic!() }; assert_eq!((vk, key.as_str()), (65, "ф")); assert!(matches!(act, Some(Key::Char(c)) if c == "ф"));
        assert!(read::<Up>(&pack(&Up::Ev(Ev::Pix(1, None)))[4..]).is_none());
    }
}
