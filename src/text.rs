//! Шрифты и измерение текста через DirectWrite.
use crate::style::Style;
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use crate::webfont::{self, Web};
use windows::core::*;
use windows::Win32::Foundation::BOOL;
use windows::Win32::Graphics::DirectWrite::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontKey { pub family: Arc<str>, pub size: u32, pub weight: u16, pub italic: bool }
impl FontKey {
    pub fn of(s: &Style) -> FontKey { FontKey { family: s.family.clone(), size: (s.fs.max(0.5) * 64.0).round() as u32, weight: s.weight, italic: s.italic } }
    pub fn new(family: &str, size: f32, weight: u16) -> FontKey { FontKey { family: family.into(), size: (size * 64.0).round() as u32, weight, italic: false } }
    pub fn px(&self) -> f32 { self.size as f32 / 64.0 }
}

/// Одна на процесс: в ней зарегистрирован загрузчик шрифтов из памяти
pub fn factory() -> Result<IDWriteFactory> { static F: OnceLock<Result<IDWriteFactory>> = OnceLock::new(); F.get_or_init(|| unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }).clone() }

pub fn make_format(dw: &IDWriteFactory, k: &FontKey) -> Result<IDWriteTextFormat> {
    unsafe {
        let (w, s) = (DWRITE_FONT_WEIGHT(k.weight as i32), if k.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL });
        let f = match webfont::format(dw, k, w, s) { Some(f) => f, None => dw.CreateTextFormat(&HSTRING::from(&*webfont::system(&k.family)), None, w, s, DWRITE_FONT_STRETCH_NORMAL, k.px(), w!("ru-ru"))? };
        f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        Ok(f)
    }
}
pub fn make_layout(dw: &IDWriteFactory, f: &IDWriteTextFormat, text: &str, ls: f32) -> Result<IDWriteTextLayout> {
    unsafe {
        let w: Vec<u16> = text.encode_utf16().collect();
        let l = dw.CreateTextLayout(&w, f, 1e6, 1e4)?;
        if ls != 0.0 { l.cast::<IDWriteTextLayout1>()?.SetCharacterSpacing(0.0, ls, 0.0, DWRITE_TEXT_RANGE { startPosition: 0, length: w.len() as u32 })?; }
        Ok(l)
    }
}

pub struct FontData { pub format: IDWriteTextFormat, pub asc: f32, pub desc: f32, pub gap: f32, pub xh: f32, pub space: f32, widths: HashMap<Box<str>, f32> }

pub struct Fonts {
    pub dw: IDWriteFactory,
    coll: IDWriteFontCollection,
    ids: HashMap<FontKey, usize>,
    list: Vec<FontData>,
    known: RefCell<HashMap<String, Option<Arc<str>>>>,
    pub web: Web,
}

impl Fonts {
    pub fn new() -> Result<Fonts> {
        let dw = factory()?;
        let mut c = None;
        unsafe { dw.GetSystemFontCollection(&mut c, false)?; }
        Ok(Fonts { dw, coll: c.ok_or(Error::empty())?, ids: HashMap::new(), list: vec![], known: Default::default(), web: Web::default() })
    }
    fn exists(&self, n: &str) -> bool { unsafe { let (mut i, mut e) = (0u32, BOOL(0)); self.coll.FindFamilyName(&HSTRING::from(n), &mut i, &mut e).is_ok() && e.as_bool() } }
    /// Первое доступное в системе семейство из списка CSS.
    pub fn resolve(&self, l: &[String]) -> Arc<str> {
        for (i, n) in l.iter().enumerate() {
            let n = n.trim();
            let low = n.to_ascii_lowercase();
            if self.web.has(&low) {
                // Правило из одних local() — просто другое имя системного шрифта
                let al = self.web.local(&low); if !al.is_empty() { if let Some(n) = al.iter().find(|n| self.exists(n)) { return n.as_str().into(); } continue; }
                let sys = webfont::system(&self.resolve(&l[i + 1..])); let none = format!("0\u{1}{low}"); return format!("\u{1}{}\u{1}{sys}", self.web.key(&low).unwrap_or(&none)).into();
            }
            let mapped = match low.as_str() {
                "sans-serif" | "system-ui" | "ui-sans-serif" | "-apple-system" | "blinkmacsystemfont" | "emoji" => "Segoe UI", "serif" | "ui-serif" | "times" => "Times New Roman", "monospace" | "ui-monospace" | "menlo" | "monaco" | "sfmono-regular" => "Consolas",
                "helvetica" | "helvetica neue" => "Arial", "cursive" => "Comic Sans MS", "fantasy" => "Impact", "" => continue, _ => n,
            };
            if let Some(r) = self.known.borrow().get(mapped) { if let Some(a) = r { return a.clone(); } continue; }
            let r: Option<Arc<str>> = self.exists(mapped).then(|| mapped.into());
            self.known.borrow_mut().insert(mapped.to_string(), r.clone());
            if let Some(a) = r { return a; }
        }
        "Segoe UI".into()
    }
    pub fn id(&mut self, s: &Style) -> usize { self.id_key(FontKey::of(s)) }
    pub fn id_key(&mut self, k: FontKey) -> usize {
        if let Some(&i) = self.ids.get(&k) { return i; }
        let mut coll = self.coll.clone(); let mut name = k.family.to_string();
        if let Some((key, sys)) = webfont::split(&k.family) { self.web.used.insert((webfont::shown(&k.family).to_string(), k.weight, k.italic)); if let Some(f) = webfont::find(key) { coll = f.coll; name = f.base; } else { name = sys.to_string(); } }
        let format = make_format(&self.dw, &k).or_else(|_| make_format(&self.dw, &FontKey { family: "Segoe UI".into(), ..k.clone() })).expect("системный шрифт недоступен");
        let (mut asc, mut desc, mut gap, mut xh) = (1.079, 0.251, 0.0, 0.5);
        unsafe {
            let (mut i, mut e) = (0u32, BOOL(0));
            if coll.FindFamilyName(&HSTRING::from(&*name), &mut i, &mut e).is_ok() && e.as_bool() {
                if let Ok(f) = coll.GetFontFamily(i).and_then(|f| f.GetFirstMatchingFont(DWRITE_FONT_WEIGHT(k.weight as i32), DWRITE_FONT_STRETCH_NORMAL, if k.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL })) {
                    let mut m = DWRITE_FONT_METRICS::default();
                    f.GetMetrics(&mut m);
                    let u = m.designUnitsPerEm.max(1) as f32;
                    asc = m.ascent as f32 / u; desc = m.descent as f32 / u; gap = m.lineGap as f32 / u; xh = m.xHeight as f32 / u;
                }
            }
        }
        let z = k.px();
        self.list.push(FontData { format, asc: asc * z, desc: desc * z, gap: gap * z, xh: xh * z, space: 0.0, widths: HashMap::new() });
        let i = self.list.len() - 1;
        self.ids.insert(k, i);
        self.list[i].space = self.measure(i, "\u{a0}");
        i
    }
    /// Веб-шрифты изменились: прежние замеры не годятся
    pub fn renew(&mut self) { self.ids.clear(); self.list.clear(); self.web.used.clear(); }
    pub fn get(&self, i: usize) -> &FontData { &self.list[i] }
    pub fn width(&mut self, i: usize, t: &str, ls: f32) -> f32 {
        if t.is_empty() { return 0.0; }
        let w = if t == " " { self.list[i].space } else if let Some(&w) = self.list[i].widths.get(t) { w } else {
            let w = self.measure(i, t);
            let c = &mut self.list[i].widths;
            if c.len() > 20_000 { c.clear(); }
            c.insert(t.into(), w);
            w
        };
        if ls != 0.0 { w + ls * t.chars().count() as f32 } else { w }
    }
    fn measure(&self, i: usize, t: &str) -> f32 {
        make_layout(&self.dw, &self.list[i].format, t, 0.0).ok().map(|l| unsafe { let mut m = DWRITE_TEXT_METRICS::default(); let _ = l.GetMetrics(&mut m); m.widthIncludingTrailingWhitespace }).unwrap_or(0.0)
    }
}
