//! Кадр живой картинки: art <out.png> <время> [ширина] [высота] [blink]
use aska::{art::Art, gfx::Gfx, paint::R};
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let g = |i: usize, d: f32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(d);
    let (w, h) = (g(3, 1100.0), g(4, 1000.0));
    let mut x = Gfx::new(None, w as u32, h as u32, 1.0).unwrap();
    let mut art = Art::new();
    art.at(g(2, 1.0), a.iter().any(|v| v == "blink"));
    let r = R::new(0.0, 0.0, w, h);
    let t = std::time::Instant::now();
    for _ in 0..30 { art.render(&x, r, 0x0a0b0fff); x.begin(); x.clear(0x0a0b0fff); art.draw(&mut x, r); x.end(false).unwrap(); }
    println!("CPU на кадр: {:?}", t.elapsed() / 30);
    x.save_png(&a[1]).unwrap();
}
