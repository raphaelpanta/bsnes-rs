//! Color conversion helpers.
//!
//! The fast PPU's `output()` holds 15-bit colors *after* its light table, which
//! swaps the channel order relative to CGRAM: bits 10-14 = red, 5-9 = green,
//! 0-4 = blue (bsnes's frontend palette decodes it as `r = c >> 10`).

use std::sync::OnceLock;

/// nall `image::normalize`
fn normalize(mut color: u64, mut source_depth: u32, target_depth: u32) -> u64 {
    if source_depth == 0 || target_depth == 0 {
        return 0;
    }
    while source_depth < target_depth {
        color = (color << source_depth) | color;
        source_depth += source_depth;
    }
    if target_depth < source_depth {
        color >>= source_depth - target_depth;
    }
    color
}

/// Port of bsnes `Interface::color()` for a 19-bit SNES color
/// (bits 0-4 red, 5-9 green, 10-14 blue, 15-18 luma), returning 0x00RRGGBB.
pub fn color(n: u32, color_emulation: bool) -> u32 {
    let r = (n & 31) as u64;
    let g = (n >> 5 & 31) as u64;
    let b = (n >> 10 & 31) as u64;
    let l = (n >> 15 & 15) as u64;

    //luma=0 is not 100% black; but it's much darker than normal linear scaling
    let ll = (1.0 + l as f64) / 16.0 * if l != 0 { 1.0 } else { 0.25 };
    let (mut rr, mut gg, mut bb) = (
        (ll * normalize(r, 5, 16) as f64) as u64,
        (ll * normalize(g, 5, 16) as f64) as u64,
        (ll * normalize(b, 5, 16) as f64) as u64,
    );

    if color_emulation {
        const GAMMA_RAMP: [u8; 32] = [
            0x00, 0x01, 0x03, 0x06, 0x0a, 0x0f, 0x15, 0x1c, 0x24, 0x2d, 0x37, 0x42, 0x4e, 0x5b, 0x69, 0x78,
            0x88, 0x90, 0x98, 0xa0, 0xa8, 0xb0, 0xb8, 0xc0, 0xc8, 0xd0, 0xd8, 0xe0, 0xe8, 0xf0, 0xf8, 0xff,
        ];
        rr = (ll * (GAMMA_RAMP[r as usize] as u32 * 0x0101) as f64) as u64;
        gg = (ll * (GAMMA_RAMP[g as usize] as u32 * 0x0101) as f64) as u64;
        bb = (ll * (GAMMA_RAMP[b as usize] as u32 * 0x0101) as f64) as u64;
    }

    ((rr >> 8) << 16 | (gg >> 8) << 8 | (bb >> 8)) as u32
}

/// Port of bsnes `Program::updateVideoPalette()` (24-bit depth) for the fast PPU
/// output format. `luminance`, `saturation`, `gamma` are percentages
/// (bsnes defaults: 100, 100, 150). Returns 32768 entries of 0x00RRGGBB.
pub fn video_palette(luminance: u32, saturation: u32, gamma: u32) -> Vec<u32> {
    let luminance = luminance as f64 / 100.0;
    let saturation = saturation as f64 / 100.0;
    let gamma = gamma as f64 / 100.0;
    let clamp16 = |v: f64| -> u32 { v.clamp(0.0, 65535.0) as u32 };

    (0..32768u32)
        .map(|color| {
            let mut r = color >> 10 & 31;
            let mut g = color >> 5 & 31;
            let mut b = color & 31;

            r = r << 3 | r >> 2;
            r = (r << 8 | r) & 0xffff;
            g = g << 3 | g >> 2;
            g = (g << 8 | g) & 0xffff;
            b = b << 3 | b >> 2;
            b = (b << 8 | b) & 0xffff;

            if saturation != 1.0 {
                let grayscale = clamp16(((r + g + b) / 3) as f64) as f64;
                let inverse = (1.0 - saturation).max(0.0);
                r = clamp16(r as f64 * saturation + grayscale * inverse);
                g = clamp16(g as f64 * saturation + grayscale * inverse);
                b = clamp16(b as f64 * saturation + grayscale * inverse);
            }

            if gamma != 1.0 {
                let reciprocal = 1.0 / 32767.0;
                let f = |v: u32| if v > 32767 { v } else { ((32767.0 * (v as f64 * reciprocal).powf(gamma)) as u32) & 0xffff };
                r = f(r);
                g = f(g);
                b = f(b);
            }

            if luminance != 1.0 {
                r = clamp16(r as f64 * luminance);
                g = clamp16(g as f64 * luminance);
                b = clamp16(b as f64 * luminance);
            }

            (r >> 8) << 16 | (g >> 8) << 8 | (b >> 8)
        })
        .collect()
}

static DEFAULT_PALETTE: OnceLock<Vec<u32>> = OnceLock::new();

/// Convert one `output()` pixel to 0xAARRGGBB (alpha = 0xFF) using bsnes's default
/// frontend palette (luminance 100%, saturation 100%, gamma 150%).
/// For bulk conversion prefer building a table once with [`video_palette`].
pub fn bgr555_to_rgba8888(color: u16) -> u32 {
    let pal = DEFAULT_PALETTE.get_or_init(|| video_palette(100, 100, 150));
    0xff00_0000 | pal[(color & 0x7fff) as usize]
}
