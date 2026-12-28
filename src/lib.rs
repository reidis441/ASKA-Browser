pub mod url;
pub mod dom;
pub mod html;
pub mod css;
pub mod style;
pub mod text;
pub mod webfont;
pub mod svg;
pub mod layout;
pub mod paint;
pub mod img;
pub mod filter;
pub mod mf;
pub mod demux;
pub mod player;
pub mod sound;
pub mod net;
pub mod cache;
pub mod ws;
pub mod download;
pub mod view;
pub mod engine;
pub mod js;
pub mod gfx;
pub mod canvas;
pub mod glsl;
pub mod gl;
pub mod anim;
pub mod art;
pub mod ui;
pub mod update;
pub mod install;
pub mod store;
pub mod pass;
pub mod moves;
pub mod pages;
pub mod jail;
pub mod wire;
pub mod guest;
pub mod host;
/// Замер этапа: ASKA_PERF=1 печатает всё, что длилось дольше половины миллисекунды
pub struct Perf(&'static str, std::time::Instant);
pub fn perf(n: &'static str) -> Option<Perf> { static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); ON.get_or_init(|| std::env::var_os("ASKA_PERF").is_some()).then(|| Perf(n, std::time::Instant::now())) }
impl Drop for Perf { fn drop(&mut self) { let t = self.1.elapsed().as_secs_f32() * 1e3; if t > 0.5 { let _g = std::io::stdout().lock(); println!("  {:<12}{t:.1}", self.0); } } }
/// Подробный вывод для разработчика: ошибки страниц и WebGL в консоль
pub fn app_log() -> bool { static L: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *L.get_or_init(|| std::env::var_os("ASKA_JS_LOG").is_some()) }
