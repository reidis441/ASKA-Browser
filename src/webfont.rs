//! Веб-шрифты: разбор @font-face, выбор нужных файлов и сборка семейств DirectWrite в памяти.
//! Распаковку WOFF/WOFF2 и разбор контуров выполняет сама система.
use crate::css::{parse_decls, Tok};
use crate::text::{factory, FontKey};
use crate::wire::Part;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};
use windows::core::*;
use windows::Win32::Graphics::DirectWrite::*;

/// Правило @font-face
#[derive(Clone, Debug, PartialEq)]
pub struct Rule { pub family: String, pub urls: Vec<String>, pub local: Vec<String>, pub weight: (u16, u16), pub italic: bool, pub range: Vec<(u32, u32)> }

fn weight(t: &Tok) -> Option<u16> { match t { Tok::Num(n) => Some(n.clamp(1.0, 1000.0) as u16), Tok::Ident(i) => match i.to_ascii_lowercase().as_str() { "normal" => Some(400), "bold" => Some(700), _ => None }, _ => None } }
pub fn ranges(s: &str) -> Vec<(u32, u32)> {
    s.split(',').filter_map(|p| { let p = p.trim(); let p = p.strip_prefix("U+").or(p.strip_prefix("u+"))?; let hex = |x: &str| u32::from_str_radix(x.trim(), 16).ok().filter(|x| *x <= 0x10ffff);
        if p.contains('?') { return Some((hex(&p.replace('?', "0"))?, hex(&p.replace('?', "F"))?)); } let (a, b) = p.split_once('-').unwrap_or((p, p)); let (a, b) = (hex(a)?, hex(b)?); (a <= b).then_some((a, b)) }).collect()
}
pub fn rule(body: &str) -> Option<Rule> {
    let mut r = Rule { family: String::new(), urls: vec![], local: vec![], weight: (400, 400), italic: false, range: vec![] };
    for d in parse_decls(body) {
        match &*d.name {
            "font-family" => r.family = d.val.iter().filter_map(|t| match t { Tok::Str(s) | Tok::Ident(s) => Some(s.to_string()), _ => None }).collect::<Vec<_>>().join(" ").to_lowercase(),
            "font-weight" => { let w: Vec<u16> = d.val.iter().filter_map(weight).collect(); if let (Some(&a), Some(&b)) = (w.first(), w.last()) { r.weight = (a.min(b), a.max(b)); } }
            "font-style" => r.italic = d.val.iter().any(|t| matches!(t, Tok::Ident(i) if i.eq_ignore_ascii_case("italic") || i.eq_ignore_ascii_case("oblique"))),
            // Последнее объявление src важнее; понятные системе форматы — TTF, OTF, WOFF и WOFF2
            "src" => { let (mut u, mut l) = (vec![], vec![]);
                for p in d.val.split(|t| *t == Tok::Comma) {
                    let bad = p.iter().any(|t| matches!(t, Tok::Func(f, a) if &**f == "format" && a.iter().any(|x| matches!(x, Tok::Str(s) | Tok::Ident(s) if matches!(s.to_ascii_lowercase().as_str(), "embedded-opentype" | "svg")))));
                    for t in p { match t { Tok::Url(x) if !bad && !x.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase().ends_with(".eot") => u.push(x.to_string()), Tok::Func(f, a) if &**f == "local" => l.push(a.iter().filter_map(|t| match t { Tok::Str(s) | Tok::Ident(s) => Some(s.to_string()), _ => None }).collect::<Vec<_>>().join(" ")), _ => {} } }
                }
                if !u.is_empty() || !l.is_empty() { r.urls = u; r.local = l; } }
            _ => {}
        }
    }
    let low = body.to_ascii_lowercase(); if let Some(i) = low.rfind("unicode-range") { if let Some((_, x)) = body[i..].split_once(':') { r.range = ranges(x.split([';', '}']).next().unwrap_or("")); } }
    (!r.family.is_empty() && !(r.urls.is_empty() && r.local.is_empty())).then_some(r)
}

/// Собранное семейство; живёт в общем реестре, потому что рисует его поток окна
#[derive(Clone)]
pub struct Fam { pub coll: IDWriteFontCollection, pub base: String, pub fall: Option<IDWriteFontFallback> }
fn registry() -> &'static Mutex<HashMap<String, Fam>> { static M: OnceLock<Mutex<HashMap<String, Fam>>> = OnceLock::new(); M.get_or_init(Default::default) }
fn next() -> u64 { static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1); N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) }
/// Имя веб-шрифта внутри браузера: \u{1}номер сборки\u{1}имя\u{1}запасной системный шрифт
pub fn split(f: &str) -> Option<(&str, &str)> { let r = f.strip_prefix('\u{1}')?; let (key, sys) = r.rsplit_once('\u{1}')?; Some((key, sys)) }
pub fn shown(f: &str) -> &str { split(f).and_then(|x| x.0.split_once('\u{1}')).map(|x| x.1).unwrap_or(f) }
pub fn find(key: &str) -> Option<Fam> { registry().lock().ok()?.get(key).cloned() }

#[derive(Clone)]
enum State { Idle, Loading, Ready(Arc<Loaded>), Bad }
/// Загруженный файл; у закрытого процесса — и его номер у главного
struct Loaded { file: IDWriteFontFile, var: bool, id: u32 }
impl Drop for Loaded { fn drop(&mut self) { if let Some(g) = crate::guest::get() { g.no_file(self.id); } } }
struct Face { rule: Rule, at: usize, state: State, /// повторы после сбоя сети
    tries: u8 }
/// Веб-шрифты одного документа
#[derive(Default)]
pub struct Web { faces: HashMap<String, Vec<Face>>, keys: HashMap<String, String>, pub used: HashSet<(String, u16, bool)>, old: Vec<String> }
impl Drop for Web { fn drop(&mut self) { self.old.extend(self.keys.drain().map(|k| k.1)); self.sweep(); } }

impl Web {
    fn sweep(&mut self) { if let Ok(mut m) = registry().lock() { for k in self.old.drain(..) { if let Some(g) = crate::guest::get() { g.no_font(&k); } m.remove(&k); } } }
    pub fn has(&self, low: &str) -> bool { self.faces.contains_key(low) }
    pub fn key(&self, low: &str) -> Option<&String> { self.keys.get(low) }
    /// Правила, у которых есть только local(): другое имя системного шрифта
    pub fn local(&self, low: &str) -> Vec<String> { self.faces.get(low).filter(|f| f.iter().all(|f| f.rule.urls.is_empty())).map(|f| f.iter().flat_map(|f| f.rule.local.clone()).collect()).unwrap_or_default() }
    /// Новый набор правил; уже загруженные файлы сохраняются
    pub fn set(&mut self, rules: Vec<Rule>) {
        let mut old: HashMap<String, Vec<Face>> = std::mem::take(&mut self.faces); let mut n = 0;
        for r in rules { n += 1; if n > 4000 { break; } let prev = old.get_mut(&r.family).and_then(|v| v.iter().position(|f| f.rule == r).map(|i| v.swap_remove(i))); let l = self.faces.entry(r.family.clone()).or_default(); if l.iter().all(|f| f.rule != r) { l.push(prev.unwrap_or(Face { rule: r, at: 0, state: State::Idle, tries: 0 })); } }
        self.old.extend(self.keys.drain().map(|k| k.1)); let names: Vec<String> = self.faces.keys().cloned().collect(); for f in names { self.build(&f); }
        self.used.clear();
    }
    /// Адреса файлов, без которых не обойтись: используемое начертание и нужные буквы
    pub fn want(&mut self, has: &mut dyn FnMut(&[(u32, u32)]) -> bool) -> Vec<String> {
        let mut o = vec![];
        for (name, w, it) in &self.used {
            let Some(l) = self.faces.get_mut(name) else { continue };
            // Ближайшее начертание по правилам CSS
            let dist = |r: &Rule| -> i32 { let (a, b, w) = (r.weight.0 as i32, r.weight.1 as i32, *w as i32); let d = if w >= a && w <= b { 0 } else if w < a { a - w + if w <= 500 && a > 500 { 1000 } else { 0 } } else { w - b + if w > 500 { 1000 } else { 0 } }; d + if r.italic != *it { 5000 } else { 0 } };
            // Незагрузившееся прямое начертание не подменяется курсивом
            let own = l.iter().any(|f| f.rule.italic == *it && !f.rule.urls.is_empty());
            let Some(best) = l.iter().filter(|f| !matches!(f.state, State::Bad) && (!own || f.rule.italic == *it)).map(|f| dist(&f.rule)).min() else { continue };
            for f in l.iter_mut().filter(|f| matches!(f.state, State::Idle)) { if dist(&f.rule) != best || f.rule.urls.is_empty() { continue; } if f.rule.range.is_empty() || has(&f.rule.range) { f.state = State::Loading; o.push(f.rule.urls[f.at].clone()); } }
        }
        o.sort(); o.dedup(); o
    }
    pub fn idle(&self) -> bool { self.used.iter().any(|u| self.faces.get(&u.0).is_some_and(|l| l.iter().any(|f| matches!(f.state, State::Idle)))) }
    /// Файл загружен (или нет): true — семейство пересобрано
    pub fn got(&mut self, url: &str, data: Option<Vec<u8>>) -> bool {
        let lost = data.is_none(); let file = data.and_then(|d| { let var = tables(&d).any(|t| t == *b"fvar"); memory(&d).map(|file| State::Ready(Arc::new(Loaded { file, var, id: crate::guest::get().map_or(0, |g| g.file(&d)) }))) }).unwrap_or(State::Bad); let bad = matches!(file, State::Bad);
        let mut hit = HashSet::new();
        for (n, l) in &mut self.faces { for f in l { if matches!(f.state, State::Loading) && f.rule.urls.get(f.at).is_some_and(|u| u == url) { if bad && f.at + 1 < f.rule.urls.len() { f.at += 1; f.state = State::Idle; } else if bad && lost && f.tries < 2 { f.tries += 1; f.state = State::Idle; } else { f.state = file.clone(); } hit.insert(n.clone()); } } }
        let any = !hit.is_empty(); if !bad { for n in hit { self.build(&n); } } any
    }
    fn build(&mut self, name: &str) {
        let Some(l) = self.faces.get(name) else { return };
        let plain = l.iter().any(|f| !f.rule.italic && !f.rule.urls.is_empty()) && !l.iter().any(|f| !f.rule.italic && matches!(f.state, State::Ready(_)));
        let l: Vec<(Arc<Loaded>, Part)> = l.iter().filter(|f| !(plain && f.rule.italic)).filter_map(|f| if let State::Ready(x) = &f.state { Some((x.clone(), Part { file: x.id, var: x.var, weight: f.rule.weight, italic: f.rule.italic, range: f.rule.range.clone() })) } else { None }).collect(); let parts: Vec<_> = l.iter().map(|x| (&x.0.file, &x.1)).collect();
        if let Ok(Some(f)) = family(&parts) { let k = format!("{}\u{1}{name}", next()); if let Some(g) = crate::guest::get() { g.font(&k, l.iter().map(|x| x.1.clone()).collect()); } if let Ok(mut m) = registry().lock() { m.insert(k.clone(), f); } if let Some(o) = self.keys.insert(name.to_string(), k) { self.old.push(o); } if self.old.len() > 60 { let n = self.old.len() - 30; let mut v = std::mem::take(&mut self.old); let rest = v.split_off(n); self.old = v; self.sweep(); self.old = rest; } }
    }
}
fn tables(d: &[u8]) -> impl Iterator<Item = [u8; 4]> + '_ { let n = if d.len() > 12 { u16::from_be_bytes([d[4], d[5]]) as usize } else { 0 }; (0..n).filter_map(move |i| d.get(12 + i * 16..16 + i * 16)?.try_into().ok()) }

/// Таблицы файла лежат внутри него и названы обычными буквами
fn sound(d: &[u8]) -> bool {
    let n = |i: usize| d.get(i..i + 4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize); let k = if d.len() > 12 { u16::from_be_bytes([d[4], d[5]]) as usize } else { return false };
    matches!(&d[..4], b"OTTO" | b"true" | [0, 1, 0, 0]) && k > 0 && k < 100 && (0..k).all(|i| { let p = 12 + i * 16; d.get(p..p + 4).is_some_and(|t| t.iter().all(|c| (32..127).contains(c))) && matches!((n(p + 8), n(p + 12)), (Some(a), Some(l)) if a.checked_add(l).is_some_and(|e| e <= d.len())) })
}
pub fn memory(d: &[u8]) -> Option<IDWriteFontFile> {
    if !d.starts_with(b"ttcf") && !sound(d) { return None; }
    static L: OnceLock<Option<IDWriteInMemoryFontFileLoader>> = OnceLock::new();
    unsafe {
        let dw = factory().ok()?;
        let l = L.get_or_init(|| { let l = dw.cast::<IDWriteFactory5>().ok()?.CreateInMemoryFontFileLoader().ok()?; dw.RegisterFontFileLoader(&l).ok()?; Some(l) }).as_ref()?;
        // Без объекта-владельца система копирует данные себе
        let f = l.CreateInMemoryFontFileReference(&dw, d.as_ptr() as *const _, d.len() as u32, None).ok()?;
        let (mut ok, mut ft, mut fc, mut n) = (windows::Win32::Foundation::BOOL(0), DWRITE_FONT_FILE_TYPE_UNKNOWN, DWRITE_FONT_FACE_TYPE_UNKNOWN, 0);
        f.Analyze(&mut ok, &mut ft, Some(&mut fc), &mut n).ok()?; (ok.as_bool() && n > 0).then_some(f)
    }
}
/// Содержимое файла шрифта в виде обычного TTF/OTF. Работает в сетевом потоке.
pub fn unpack(b: &[u8]) -> Option<Vec<u8>> {
    let c = match b.get(..4)? { b"wOF2" => DWRITE_CONTAINER_TYPE_WOFF2, b"wOFF" => DWRITE_CONTAINER_TYPE_WOFF, b"OTTO" | b"true" | b"ttcf" | [0, 1, 0, 0] => return Some(b.to_vec()), _ => return None };
    // Заявленный размер проверяется до распаковки
    if u32::from_be_bytes(b.get(16..20)?.try_into().ok()?) > 64 << 20 { return None; }
    unsafe {
        let s = factory().ok()?.cast::<IDWriteFactory5>().ok()?.UnpackFontFile(c, b.as_ptr() as *const _, b.len() as u32).ok()?; let n = s.GetFileSize().ok()?; if n == 0 || n > 64 << 20 { return None; }
        let (mut p, mut x) = (std::ptr::null_mut(), std::ptr::null_mut()); s.ReadFileFragment(&mut p, 0, n, &mut x).ok()?; let v = std::slice::from_raw_parts(p as *const u8, n as usize).to_vec(); s.ReleaseFileFragment(x); Some(v)
    }
}
/// Семейство, описанное закрытым процессом, под своим именем в реестре
pub fn put(key: String, l: &[(&IDWriteFontFile, &Part)]) { if let (Ok(Some(f)), Ok(mut m)) = (family(l), registry().lock()) { m.insert(key, f); } }
pub fn forget(key: &str) { if let Ok(mut m) = registry().lock() { m.remove(key); } }
fn family(l: &[(&IDWriteFontFile, &Part)]) -> Result<Option<Fam>> {
    unsafe {
        let dw = factory()?; let f3: IDWriteFactory3 = dw.cast()?; let f6 = dw.cast::<IDWriteFactory6>().ok(); let set = f3.CreateFontSetBuilder()?;
        // Части шрифта с разными unicode-range — отдельные семейства, их связывает подстановка
        let mut parts: Vec<Vec<(u32, u32)>> = vec![]; let mut some = false; let loc: Vec<u16> = "en-us\0".encode_utf16().collect();
        for (file, f) in l {
            let (file, var) = (*file, &f.var);
            let k = match parts.iter().position(|p| *p == f.range) { Some(k) => k, None => { parts.push(f.range.clone()); parts.len() - 1 } };
            let (a, b) = f.weight; let mut ws: Vec<u16> = vec![a]; if *var && b > a { ws.extend((a / 100 + 1..=b / 100).map(|x| x * 100)); if ws.last() != Some(&b) { ws.push(b); } }
            for w in ws {
                let r: IDWriteFontFaceReference = match (&f6, var) { (Some(f6), true) => f6.CreateFontFaceReference(file, 0, DWRITE_FONT_SIMULATIONS_NONE, &[DWRITE_FONT_AXIS_VALUE { axisTag: DWRITE_FONT_AXIS_TAG_WEIGHT, value: w as f32 }])?.cast()?, _ => f3.CreateFontFaceReference(file, 0, DWRITE_FONT_SIMULATIONS_NONE)? };
                let z = |s: String| -> Vec<u16> { s.encode_utf16().chain([0]).collect() };
                let v = [(DWRITE_FONT_PROPERTY_ID_WEIGHT_STRETCH_STYLE_FAMILY_NAME, z(format!("w{k}"))), (DWRITE_FONT_PROPERTY_ID_TYPOGRAPHIC_FAMILY_NAME, z(format!("w{k}"))), (DWRITE_FONT_PROPERTY_ID_WEIGHT_STRETCH_STYLE_FACE_NAME, z(format!("f{w}{}", f.italic as u8))), (DWRITE_FONT_PROPERTY_ID_FULL_NAME, z(format!("w{k} {w} {}", f.italic as u8))), (DWRITE_FONT_PROPERTY_ID_WEIGHT, z(w.to_string())), (DWRITE_FONT_PROPERTY_ID_STRETCH, z("5".into())), (DWRITE_FONT_PROPERTY_ID_STYLE, z(if f.italic { "2" } else { "0" }.into()))];
                let p: Vec<DWRITE_FONT_PROPERTY> = v.iter().map(|(i, s)| DWRITE_FONT_PROPERTY { propertyId: *i, propertyValue: PCWSTR(s.as_ptr()), localeName: PCWSTR(loc.as_ptr()) }).collect();
                if set.AddFontFaceReference(&r, &p).is_ok() { some = true; }
            }
        }
        if !some { return Ok(None); }
        let coll: IDWriteFontCollection = f3.CreateFontCollectionFromFontSet(&set.CreateFontSet()?)?.cast()?;
        let base = parts.iter().position(|p| p.is_empty() || p.iter().any(|r| r.0 <= 0x61 && r.1 >= 0x61)).unwrap_or(0);
        let mut fall = None;
        if parts.len() > 1 {
            let f2: IDWriteFactory2 = dw.cast()?; let b = f2.CreateFontFallbackBuilder()?;
            for (k, p) in parts.iter().enumerate() { if k == base { continue; } let n: Vec<u16> = format!("w{k}\0").encode_utf16().collect(); let r: Vec<DWRITE_UNICODE_RANGE> = if p.is_empty() { vec![DWRITE_UNICODE_RANGE { first: 0, last: 0x10ffff }] } else { p.iter().map(|r| DWRITE_UNICODE_RANGE { first: r.0, last: r.1 }).collect() }; let _ = b.AddMapping(&r, &[n.as_ptr()], &coll, None, None, 1.0); }
            b.AddMappings(&f2.GetSystemFontFallback()?)?; fall = Some(b.CreateFontFallback()?);
        }
        Ok(Some(Fam { coll, base: format!("w{base}"), fall }))
    }
}
/// Формат текста для веб-шрифта; None — файл ещё не загружен
pub fn format(dw: &IDWriteFactory, k: &FontKey, w: DWRITE_FONT_WEIGHT, s: DWRITE_FONT_STYLE) -> Option<IDWriteTextFormat> {
    let f = find(split(&k.family)?.0)?;
    unsafe { let t = dw.CreateTextFormat(&HSTRING::from(&f.base), &f.coll, w, s, DWRITE_FONT_STRETCH_NORMAL, k.px(), w!("ru-ru")).ok()?; if let Some(b) = &f.fall { let _ = t.cast::<IDWriteTextFormat1>().ok()?.SetFontFallback(b); } Some(t) }
}
pub fn system(f: &Arc<str>) -> Arc<str> { split(f).map(|x| x.1.into()).unwrap_or(f.clone()) }

#[cfg(test)]
mod tests {
    use super::*;
    #[test] fn face() {
        let r = rule("font-family:'My Font';src:url(a.eot);src:url('a.eot?#iefix') format('embedded-opentype'),url(\"b.woff2\") format(\"woff2\"),url(b.ttf);font-weight:100 900;font-style:italic;unicode-range:U+0000-00FF, U+4??").unwrap();
        assert_eq!((r.family.as_str(), r.weight, r.italic), ("my font", (100, 900), true)); assert_eq!(r.urls, ["b.woff2", "b.ttf"]); assert_eq!(r.range, [(0, 255), (0x400, 0x4ff)]);
        assert!(rule("font-family:x").is_none()); assert!(unpack(b"wOF2junkjunkjunk\0\0\0\x10zzzz").is_none()); assert!(unpack(b"<html>").is_none());
    }
    #[test] fn load_only_needed() {
        let f = |w: &str, r: &str| rule(&format!("font-family:a;src:url({w}{r}.woff2);font-weight:{w};unicode-range:{r}")).unwrap();
        let mut w = Web::default(); w.set(vec![f("400", "U+0-ff"), f("400", "U+400-4ff"), f("700", "U+0-ff")]); w.used.insert(("a".into(), 600, false));
        assert_eq!(w.want(&mut |r| r.iter().any(|r| r.0 == 0)), ["700U+0-ff.woff2"]); w.used.insert(("a".into(), 400, false)); assert_eq!(w.want(&mut |_| true).len(), 2); assert!(w.want(&mut |_| true).is_empty());
    }
    #[test] fn real_file() {
        let d = std::fs::read(r"C:\Windows\Fonts\arial.ttf").unwrap(); let mut w = Web::default(); w.set(vec![rule("font-family:zz;src:url(http://a/z.ttf)").unwrap()]); w.used.insert(("zz".into(), 400, false)); w.want(&mut |_| true);
        assert!(w.got("http://a/z.ttf", unpack(&d))); let k = w.key("zz").unwrap().clone(); assert!(find(&k).is_some()); drop(w); assert!(find(&k).is_none());
    }
}
