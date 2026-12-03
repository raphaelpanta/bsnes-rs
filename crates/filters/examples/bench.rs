//! `cargo run --release -p filters --example bench` — per-frame timings for every filter.
use filters::{render_with, Filter, FilterState};
use std::time::Instant;

fn main() {
    let palette: Vec<u32> = (0..32768u32)
        .map(|i| {
            let (r, g, b) = (i & 31, (i >> 5) & 31, (i >> 10) & 31);
            (r << 19 | r << 14) & 0xff0000 | (g << 11 | g << 6) & 0xff00 | (b << 3 | b >> 2)
        })
        .collect();
    let mut seed = 0x1234_5678u32;
    let input: Vec<u16> = (0..512 * 480)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            (seed & 0x7fff) as u16
        })
        .collect();
    let mut state = FilterState::new();
    let t = Instant::now();
    state.prepare(Filter::NtscComposite);
    println!("NTSC table init: {:.2} ms", t.elapsed().as_secs_f64() * 1e3);
    for f in Filter::ALL {
        state.prepare(f);
        for (w, h) in [(256u32, 224u32), (512, 448)] {
            let (ow, oh) = f.size(w, h);
            let mut out = vec![0u32; (ow * oh) as usize];
            let iters = 200;
            let t = Instant::now();
            for _ in 0..iters {
                render_with(&mut state, f, &palette, &mut out, ow as usize, &input, 512, w, h);
            }
            let ms = t.elapsed().as_secs_f64() * 1e3 / iters as f64;
            let note = if f.select(w, h, 1) == f { "" } else { "  (frontend would fall back to None)" };
            println!("{:18} {w}x{h} -> {ow}x{oh}: {ms:.3} ms{note}", f.name());
        }
    }
}
