//! The HD shader family (library/HD-*.shader): property tests on synthetic frames, Metal
//! self-reference images, and a preview renderer for tuning.

mod common;

use common::*;
use shaders::{Pipeline, ShaderChoice, ShaderPackage};

/// The ScaleFX-based presets: the same 24 programs, different settings.
const PRESETS: [&str; 4] = ["HD-Smooth", "HD-Sharp", "HD-Vivid", "HD-2D"];
/// Every HD preset, with HD-Vector (depixelization, 13 programs) and HD-Pixel (MMPX, 4).
const ALL: [&str; 6] = ["HD-Smooth", "HD-Sharp", "HD-Vivid", "HD-2D", "HD-Vector", "HD-Pixel"];

fn programs(name: &str) -> usize {
    match name {
        "HD-Vector" => 13,
        "HD-Pixel" => 4,
        _ => 24,
    }
}

/// Render `frame` (w x h, pitch w) through `name` `frames` times into a `ow` x `oh` target.
fn render(m: &Metal, name: &str, frame: &[u32], w: u32, h: u32, ow: i32, oh: i32, frames: u32) -> Vec<[u8; 3]> {
    render_with(m, name, &[], frame, w, h, ow, oh, frames)
}

/// `render` with manifest settings replaced (`(name, value)`; the setting must exist).
#[allow(clippy::too_many_arguments)]
fn render_with(m: &Metal, name: &str, settings: &[(&str, &str)], frame: &[u32], w: u32, h: u32, ow: i32, oh: i32, frames: u32) -> Vec<[u8; 3]> {
    let mut package = ShaderPackage::builtin(name).unwrap();
    for (key, value) in settings {
        let slot = package.manifest.settings.iter_mut().find(|(n, _)| n == key).unwrap_or_else(|| panic!("{name}: no setting {key}"));
        slot.1 = value.to_string();
    }
    let target = Target::new(m, ow, oh, [0, 0, 0, 255]);
    let mut p = Pipeline::new(&m.device, ShaderChoice::Package(package)).unwrap();
    for _ in 0..frames {
        m.run(|cmd| p.render(cmd, &target.texture, frame, w, h, w, (0, 0, ow, oh), (ow as u32, oh as u32)));
    }
    assert_eq!(p.pass_sizes().len(), programs(name), "{name}: every program loaded");
    target.read().iter().map(|p| [p[0], p[1], p[2]]).collect()
}

/// Stone-like texture: every pixel one of 27 nearby blue-grey shades (each channel 0, 2 or 4
/// SNES steps above a base), no two neighbours related.
fn noise(x: u32, y: u32) -> u32 {
    let mut v = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca6b) ^ 0x1234_5678;
    v ^= v >> 15;
    v = v.wrapping_mul(0x2c1b_3c6d);
    v ^= v >> 12;
    level(12 + 2 * (v % 3)) << 16 | level(13 + 2 * (v / 3 % 3)) << 8 | level(15 + 2 * (v / 9 % 3))
}

/// Sub-pixel rows where each column of `px` (`ow` wide, light above, dark below) crosses half
/// brightness, as (x, y), and the worst distance from their least-squares line with its slope.
fn edge_line(px: &[[u8; 3]], ow: usize, oh: usize, columns: std::ops::Range<usize>) -> (f64, f64) {
    let edge: Vec<(f64, f64)> = columns
        .map(|x| {
            let lum = |y: usize| px[y * ow + x][1] as f64;
            let y = (1..oh - 1).find(|&y| lum(y) < 128.0).unwrap();
            let (a, b) = (lum(y - 1), lum(y));
            (x as f64, (y - 1) as f64 + (a - 128.0) / (a - b))
        })
        .collect();
    let n = edge.len() as f64;
    let (sx, sy) = edge.iter().fold((0.0, 0.0), |(sx, sy), (x, y)| (sx + x, sy + y));
    let (mx, my) = (sx / n, sy / n);
    let slope = edge.iter().map(|(x, y)| (x - mx) * (y - my)).sum::<f64>() / edge.iter().map(|(x, _)| (x - mx).powi(2)).sum::<f64>();
    let worst = edge.iter().map(|(x, y)| (y - (my + slope * (x - mx))).abs()).fold(0.0, f64::max);
    (slope, worst)
}

fn frame_of(w: u32, h: u32, f: impl Fn(u32, u32) -> u32) -> Vec<u32> {
    (0..h).flat_map(|y| (0..w).map(move |x| (x, y))).map(|(x, y)| f(x, y)).collect()
}

fn gray(v: u32) -> u32 {
    v << 16 | v << 8 | v
}

/// SNES 5-bit level -> 8-bit, as the emulator's default palette does.
fn level(l: u32) -> u32 {
    l << 3 | l >> 2
}

#[test]
fn shared_files_are_identical() {
    let base = ShaderPackage::builtin("HD-Smooth").unwrap();
    for name in &PRESETS[1..] {
        let p = ShaderPackage::builtin(name).unwrap();
        let mut a: Vec<_> = base.files.keys().filter(|k| *k != "manifest.bml").collect();
        let mut b: Vec<_> = p.files.keys().filter(|k| *k != "manifest.bml").collect();
        a.sort();
        b.sort();
        assert_eq!(a, b, "{name}: same file set as HD-Smooth");
        for k in a {
            assert!(base.files[k] == p.files[k], "{name}/{k} differs from HD-Smooth/{k}");
        }
        // manifests differ only in their settings
        let strip = |m: &[u8]| String::from_utf8_lossy(m).split("\ninput").nth(1).unwrap().to_string();
        assert_eq!(strip(&base.files["manifest.bml"]), strip(&p.files["manifest.bml"]), "{name}: pass list");
    }
    // HD-Pixel starts with the same two passes
    let pixel = ShaderPackage::builtin("HD-Pixel").unwrap();
    for k in ["dedither.fs", "deband.fs"] {
        assert!(base.files[k] == pixel.files[k], "HD-Pixel/{k} differs from HD-Smooth/{k}");
    }
}

#[test]
fn flat_colour_stays_flat() {
    let Some(m) = metal_or_skip("flat_colour_stays_flat") else { return };
    let c = 0x406080;
    let frame = frame_of(64, 56, |_, _| c);
    for name in ALL {
        let px = render(&m, name, &frame, 64, 56, 256, 224, 1);
        let first = px[0];
        let spread = px.iter().map(|p| (0..3).map(|i| p[i].abs_diff(first[i])).max().unwrap()).max().unwrap();
        assert!(spread <= 1, "{name}: flat input gave a {spread}-level spread");
        if name == "HD-Smooth" || name == "HD-Sharp" || name == "HD-Pixel" {
            let want = [0x40u8, 0x60, 0x80];
            let off = (0..3).map(|i| first[i].abs_diff(want[i])).max().unwrap();
            assert!(off <= 1, "{name}: colour changed to {first:?}");
        }
    }
}

#[test]
fn hard_edges_stay_sharp() {
    let Some(m) = metal_or_skip("hard_edges_stay_sharp") else { return };
    let (lo, hi) = (0x20u32, 0xe0u32);
    let frame = frame_of(64, 56, |x, _| if x < 32 { gray(lo) } else { gray(hi) });
    for name in ALL {
        let px = render(&m, name, &frame, 64, 56, 256, 224, 1);
        // a row away from the top/bottom (tilt-shift blurs those)
        let row = &px[112 * 256..113 * 256];
        let l = row[60][0] as f32;
        let r = row[196][0] as f32;
        let between = row.iter().filter(|p| {
            let t = (p[0] as f32 - l) / (r - l);
            t > 0.15 && t < 0.85
        });
        let n = between.count();
        let limit = if name == "HD-2D" || name == "HD-Vivid" { 4 } else { 2 };
        assert!(n <= limit, "{name}: edge transition is {n} px wide at 4x (row {:?})", &row[120..136]);
    }
}

#[test]
fn gradients_lose_their_bands() {
    let Some(m) = metal_or_skip("gradients_lose_their_bands") else { return };
    // 16 one-step bands, 4 px each (sky-like HDMA ramp)
    let frame = frame_of(64, 56, |x, _| gray(level(8 + x / 4)));
    for name in ["HD-Smooth", "HD-Vivid", "HD-Vector"] {
        let px = render(&m, name, &frame, 64, 56, 256, 224, 1);
        let row: Vec<i32> = px[112 * 256..113 * 256].iter().map(|p| p[1] as i32).collect();
        // input: an 8-level jump every 16 output pixels; smoothed: monotonic, small steps
        let inner = &row[24..232];
        let max_step = inner.windows(2).map(|w| w[1] - w[0]).max().unwrap();
        let min_step = inner.windows(2).map(|w| w[1] - w[0]).min().unwrap();
        assert!(min_step >= -1, "{name}: gradient not monotonic ({min_step})");
        assert!(max_step <= 3, "{name}: band step of {max_step} levels remains: {:?}", &inner[..48]);
    }
}

#[test]
fn faint_dots_survive_debanding() {
    let Some(m) = metal_or_skip("faint_dots_survive_debanding") else { return };
    // a star one SNES step above the background: within the deband cut-off, but detail
    let (bg, star) = (gray(level(4)), gray(level(6)));
    let frame = frame_of(64, 56, |x, y| if (x, y) == (32, 28) { star } else { bg });
    for name in ["HD-Smooth", "HD-Sharp", "HD-Vector"] {
        let px = render(&m, name, &frame, 64, 56, 256, 224, 1);
        let peak = (108..116).flat_map(|y| (124..132).map(move |x| (x, y))).map(|(x, y)| px[y * 256 + x][1]).max().unwrap();
        let want = level(6) as u8;
        assert!(peak + 2 >= want, "{name}: star dimmed to {peak} (was {want})");
    }
}

#[test]
fn checkerboard_dither_blends() {
    let Some(m) = metal_or_skip("checkerboard_dither_blends") else { return };
    // a black/white 1-px checkerboard inside a mid-grey frame, and 1-px column stripes
    let checker = frame_of(64, 56, |x, y| {
        if (8..56).contains(&x) && (8..48).contains(&y) {
            if (x + y) % 2 == 0 { 0x000000 } else { 0xffffff }
        } else {
            0x808080
        }
    });
    let stripes = frame_of(64, 56, |x, y| {
        if (8..56).contains(&x) && (8..48).contains(&y) {
            if x % 2 == 0 { 0x2040a0 } else { 0xa0c020 }
        } else {
            0x808080
        }
    });
    for (label, frame) in [("checker", &checker), ("stripes", &stripes)] {
        for name in ["HD-Smooth", "HD-Sharp", "HD-Vector"] {
            let px = render(&m, name, frame, 64, 56, 256, 224, 1);
            // the inner part of the patterned area (away from its border)
            let mut lo = [255u8; 3];
            let mut hi = [0u8; 3];
            for y in 60..132 {
                for x in 60..196 {
                    let p = px[y * 256 + x];
                    for i in 0..3 {
                        lo[i] = lo[i].min(p[i]);
                        hi[i] = hi[i].max(p[i]);
                    }
                }
            }
            let spread = (0..3).map(|i| hi[i] - lo[i]).max().unwrap();
            assert!(spread <= 4, "{name}/{label}: dither not blended ({lo:?}..{hi:?})");
        }
    }
}

/// HD-Vector: a 3:1 pixel staircase becomes a straight edge, not a row of steps.
#[test]
fn staircases_become_straight_lines() {
    let Some(m) = metal_or_skip("staircases_become_straight_lines") else { return };
    // light above y = 12 + x / 3, dark below
    let frame = frame_of(64, 56, |x, y| if y < 12 + x / 3 { gray(0xe0) } else { gray(0x20) });
    let px = render(&m, "HD-Vector", &frame, 64, 56, 256, 224, 1);
    let (slope, worst) = edge_line(&px, 256, 224, 40..216);
    // nearest-neighbour steps are 4 output pixels tall (+-2 from the fitted line)
    assert!((slope - 1.0 / 3.0).abs() < 0.02, "slope {slope}");
    assert!(worst < 0.75, "edge strays {worst:.2} px from a straight line");
}

/// The ScaleFX presets run ScaleFX twice: at 7x a 3:1 staircase is a straight, anti-aliased
/// edge rather than 3x-sized steps.
#[test]
fn outlines_are_smooth_at_retina_scale() {
    let Some(m) = metal_or_skip("outlines_are_smooth_at_retina_scale") else { return };
    let frame = frame_of(64, 56, |x, y| if y < 12 + x / 3 { gray(0xe0) } else { gray(0x20) });
    for name in ["HD-Smooth", "HD-Sharp"] {
        let px = render(&m, name, &frame, 64, 56, 448, 392, 1);
        let (slope, worst) = edge_line(&px, 448, 392, 70..378);
        eprintln!("{name}: slope {slope:.4}, worst {worst:.2} px");
        // nearest-neighbour steps are 7 output pixels tall (+-3.5 from the fitted line)
        assert!((slope - 1.0 / 3.0).abs() < 0.02, "{name}: slope {slope}");
        assert!(worst < 1.0, "{name}: edge strays {worst:.2} px from a straight line");
    }
}

/// Share of horizontally adjacent pixel pairs with the same colour inside `px`.
fn flat_share(px: &[[u8; 3]], ow: usize, oh: usize) -> f64 {
    let mut same = 0usize;
    let mut total = 0usize;
    for y in oh / 8..oh * 7 / 8 {
        for x in ow / 8..ow * 7 / 8 {
            total += 1;
            same += (px[y * ow + x] == px[y * ow + x + 1]) as usize;
        }
    }
    same as f64 / total as f64
}

/// Noise-like texture (a Mode 7 floor, a pre-rendered background) is interpolated, not
/// flattened into single-colour regions.
#[test]
fn texture_is_not_posterised() {
    let Some(m) = metal_or_skip("texture_is_not_posterised") else { return };
    let frame = frame_of(64, 56, noise);
    for name in PRESETS {
        let natural = render(&m, name, &frame, 64, 56, 512, 448, 1);
        let regions = render_with(&m, name, &[("textures", "0.0")], &frame, 64, 56, 512, 448, 1);
        let (a, b) = (flat_share(&natural, 512, 448), flat_share(&regions, 512, 448));
        eprintln!("{name}: flat share {a:.3} with texture detection, {b:.3} without");
        assert!(b > 0.12, "{name}: without texture detection the noise should be flat regions ({b:.3})");
        assert!(a < 0.03, "{name}: texture posterised ({a:.3} of adjacent pixels identical)");
    }
}

/// The interpolated texture sits exactly on the source pixels (the Super-xBR passes shift
/// by half a texel and back).
#[test]
fn texture_stays_aligned() {
    let Some(m) = metal_or_skip("texture_stays_aligned") else { return };
    let frame = frame_of(64, 56, noise);
    let (ow, oh) = (256usize, 224usize);
    let px = render(&m, "HD-Smooth", &frame, 64, 56, ow as i32, oh as i32, 1);
    let at = |x: usize, y: usize| frame[(y / 4) * 64 + x / 4] >> 8 & 0xff;
    let mut best = (f64::MAX, 0, 0);
    for dy in -3i32..=3 {
        for dx in -3i32..=3 {
            let mut sum = 0.0;
            for y in 32..oh - 32 {
                for x in 32..ow - 32 {
                    let p = px[(y as i32 + dy) as usize * ow + (x as i32 + dx) as usize][1] as f64;
                    sum += (p - at(x, y) as f64).abs();
                }
            }
            if sum < best.0 {
                best = (sum, dx, dy);
            }
        }
    }
    assert_eq!((best.1, best.2), (0, 0), "texture shifted by {:?} output pixels", (best.1, best.2));
}

/// Cartoon art (flat fills, outlines, two-tone text) is not treated as texture.
#[test]
fn cartoon_art_keeps_scalefx() {
    let Some(m) = metal_or_skip("cartoon_art_keeps_scalefx") else { return };
    // an outlined, shaded disc and a block of 1-px text-like strokes on a flat background
    let frame = frame_of(64, 56, |x, y| {
        let (dx, dy) = (x as i32 - 20, y as i32 - 28);
        let r2 = dx * dx + dy * dy;
        if (40..60).contains(&x) && (16..40).contains(&y) {
            if (x % 4 < 2 && y % 6 < 4) || y % 6 == 0 { 0xf8f8f8 } else { 0x203060 }
        } else if r2 < 144 {
            if dx + dy < -6 { 0xf8d040 } else { 0xd09020 }
        } else if r2 < 196 {
            0x181818
        } else {
            0x203060
        }
    });
    for name in ["HD-Smooth", "HD-Sharp"] {
        let a = render(&m, name, &frame, 64, 56, 512, 448, 1);
        let b = render_with(&m, name, &[("textures", "0.0")], &frame, 64, 56, 512, 448, 1);
        let changed = a.iter().zip(&b).filter(|(p, q)| (0..3).any(|i| p[i].abs_diff(q[i]) > 2)).count();
        assert!(changed == 0, "{name}: {changed} pixels of cartoon art went through the texture path");
    }
}

/// High-resolution (512x448) and HD Mode 7 (4x) frames still give the picture, in place and
/// the right way up (the passes too large for the output are skipped; `gpu_cost` shows that).
#[test]
fn large_frames_render() {
    let Some(m) = metal_or_skip("large_frames_render") else { return };
    let (ow, oh) = (1024usize, 896usize);
    for (w, h) in [(512u32, 448u32), (1024, 896)] {
        // flat and stone-like tiles; neither a flip nor a shift by a tile maps the pattern onto itself
        let frame = frame_of(w, h, |x, y| if (x / 32 + y / 32) % 2 == 0 { 0xc0a060 } else { noise(x, y) });
        for name in PRESETS {
            let px = render(&m, name, &frame, w, h, ow as i32, oh as i32, 1);
            let mean = px.iter().map(|p| p[1] as f64).sum::<f64>() / px.len() as f64;
            let want = frame.iter().map(|p| (p >> 8 & 0xff) as f64).sum::<f64>() / frame.len() as f64;
            assert!((mean - want).abs() < 12.0, "{name} {w}x{h}: mean green {mean:.1}, input {want:.1}");
            // tile interiors in the middle of the picture (HD-2D blurs the top and bottom)
            let (mut flat, mut flat_n, mut stone, mut stone_n) = (0.0, 0, 0.0, 0);
            for y in oh / 4..oh * 3 / 4 {
                for x in ow / 8..ow * 7 / 8 {
                    let (sx, sy) = (x as u32 * w / ow as u32, y as u32 * h / oh as u32);
                    if sx % 32 < 8 || sx % 32 >= 24 || sy % 32 < 8 || sy % 32 >= 24 {
                        continue;
                    }
                    let g = px[y * ow + x][1] as f64;
                    if (sx / 32 + sy / 32) % 2 == 0 {
                        flat += (g - 160.0).abs();
                        flat_n += 1;
                    } else {
                        stone += g;
                        stone_n += 1;
                    }
                }
            }
            let (flat, stone) = (flat / flat_n as f64, stone / stone_n as f64);
            assert!(flat < 10.0, "{name} {w}x{h}: flat tiles are off by {flat:.1} levels of green");
            assert!(stone < 145.0, "{name} {w}x{h}: stone tiles average green {stone:.1} (input 107-140)");
        }
    }
}

/// MMPX (McGuire & Gagiu 2021) on an image with clamped borders: the rules of mmpx.fs with
/// exact colour equality. Returns the 2x image.
fn mmpx(src: &[u32], w: usize, h: usize) -> Vec<u32> {
    mmpx_without(src, w, h, usize::MAX)
}

/// The constructs `mmpx_without` can leave out, to show that a test image depends on each.
const MMPX_PARTS: [&str; 27] = [
    "1:1 J", "1:1 K", "1:1 L", "1:1 M", "1:1 J guard", "1:1 K guard", "1:1 L guard", "1:1 M guard",
    "intersection F", "intersection D", "intersection H", "intersection B", "intersection far taps",
    "tip B", "tip H", "tip F", "tip D",
    "2:1 L=M", "2:1 M=L", "2:1 J=K", "2:1 K=J", "2:1 J=L", "2:1 L=J", "2:1 K=M", "2:1 M=K",
    "2:1 H!=B", "2:1 F!=D",
];

/// `mmpx` with one of `MMPX_PARTS` removed (a rule dropped, a guard forced true, or the
/// intersection rules' taps at distance 3 moved to distance 2).
fn mmpx_without(src: &[u32], w: usize, h: usize, off: usize) -> Vec<u32> {
    let on = |part: usize| part != off;
    let far = if on(12) { 3 } else { 2 };
    let at = |x: i32, y: i32| src[y.clamp(0, h as i32 - 1) as usize * w + x.clamp(0, w as i32 - 1) as usize];
    let luma = |c: u32| 2126 * (c >> 16 & 0xff) + 7152 * (c >> 8 & 0xff) + 722 * (c & 0xff);
    let all_eq = |b: u32, a: &[u32]| a.iter().all(|x| *x == b);
    let any_eq = |b: u32, a: &[u32]| a.iter().any(|x| *x == b);
    let none_eq = |b: u32, a: &[u32]| a.iter().all(|x| *x != b);
    let mut out = vec![0u32; w * h * 4];
    for y in 0..h as i32 {
        for x in 0..w as i32 {
            let s = |dx: i32, dy: i32| at(x + dx, y + dy);
            let e = s(0, 0);
            let (a, b, c, d, f, g, hh, i) = (s(-1, -1), s(0, -1), s(1, -1), s(-1, 0), s(1, 0), s(-1, 1), s(0, 1), s(1, 1));
            let (mut j, mut k, mut l, mut m) = (e, e, e, e);
            if !all_eq(e, &[a, b, c, d, f, g, hh, i]) {
                let (p, ss, q, r) = (s(0, -2), s(0, 2), s(-2, 0), s(2, 0));
                let (bl, dl, el, fl, hl) = (luma(b), luma(d), luma(e), luma(f), luma(hh));
                // 1:1 slopes
                if d == b && d != hh && d != f && (el >= dl || e == a) && any_eq(e, &[a, c, g]) && (!on(4) || el < dl || a != d || e != p || e != q) && on(0) {
                    j = d;
                }
                if b == f && b != d && b != hh && (el >= bl || e == c) && any_eq(e, &[a, c, i]) && (!on(5) || el < bl || c != b || e != p || e != r) && on(1) {
                    k = b;
                }
                if hh == d && hh != f && hh != b && (el >= hl || e == g) && any_eq(e, &[a, g, i]) && (!on(6) || el < hl || g != hh || e != ss || e != q) && on(2) {
                    l = hh;
                }
                if f == hh && f != b && f != d && (el >= fl || e == i) && any_eq(e, &[c, g, i]) && (!on(7) || el < fl || i != hh || e != r || e != ss) && on(3) {
                    m = f;
                }
                // intersections
                if e != f && all_eq(e, &[c, i, d, q]) && all_eq(f, &[b, hh]) && f != s(far, 0) && on(8) {
                    k = f;
                    m = f;
                }
                if e != d && all_eq(e, &[a, g, f, r]) && all_eq(d, &[b, hh]) && d != s(-far, 0) && on(9) {
                    j = d;
                    l = d;
                }
                if e != hh && all_eq(e, &[g, i, b, p]) && all_eq(hh, &[d, f]) && hh != s(0, far) && on(10) {
                    l = hh;
                    m = hh;
                }
                if e != b && all_eq(e, &[a, c, hh, ss]) && all_eq(b, &[d, f]) && b != s(0, -far) && on(11) {
                    j = b;
                    k = b;
                }
                if bl < el && all_eq(e, &[g, hh, i, ss]) && none_eq(e, &[a, d, c, f]) && on(13) {
                    j = b;
                    k = b;
                }
                if hl < el && all_eq(e, &[a, b, c, p]) && none_eq(e, &[d, g, i, f]) && on(14) {
                    l = hh;
                    m = hh;
                }
                if fl < el && all_eq(e, &[a, d, g, q]) && none_eq(e, &[b, c, i, hh]) && on(15) {
                    k = f;
                    m = f;
                }
                if dl < el && all_eq(e, &[c, f, i, r]) && none_eq(e, &[b, a, g, hh]) && on(16) {
                    j = d;
                    l = d;
                }
                // 2:1 slopes
                if hh != b || !on(25) {
                    if hh != a && hh != e && hh != c {
                        if all_eq(hh, &[g, f, r]) && none_eq(hh, &[d, s(2, -1)]) && on(17) {
                            l = m;
                        }
                        if all_eq(hh, &[i, d, q]) && none_eq(hh, &[f, s(-2, -1)]) && on(18) {
                            m = l;
                        }
                    }
                    if b != i && b != g && b != e {
                        if all_eq(b, &[a, f, r]) && none_eq(b, &[d, s(2, 1)]) && on(19) {
                            j = k;
                        }
                        if all_eq(b, &[c, d, q]) && none_eq(b, &[f, s(-2, 1)]) && on(20) {
                            k = j;
                        }
                    }
                }
                if f != d || !on(26) {
                    if d != i && d != e && d != c {
                        if all_eq(d, &[a, hh, ss]) && none_eq(d, &[b, s(1, 2)]) && on(21) {
                            j = l;
                        }
                        if all_eq(d, &[g, b, p]) && none_eq(d, &[hh, s(1, -2)]) && on(22) {
                            l = j;
                        }
                    }
                    if f != e && f != a && f != g {
                        if all_eq(f, &[c, hh, ss]) && none_eq(f, &[b, s(-1, 2)]) && on(23) {
                            k = m;
                        }
                        if all_eq(f, &[i, b, p]) && none_eq(f, &[hh, s(-1, -2)]) && on(24) {
                            m = k;
                        }
                    }
                }
            }
            let o = (y as usize * 2) * (w * 2) + x as usize * 2;
            out[o] = j;
            out[o + 1] = k;
            out[o + w * 2] = l;
            out[o + w * 2 + 1] = m;
        }
    }
    out
}

/// HD-Pixel at exactly 2x, with dedithering and debanding off, is MMPX: every output pixel is
/// the source colour the reference rules pick.
#[test]
fn pixel_preset_is_mmpx_at_2x() {
    let Some(m) = metal_or_skip("pixel_preset_is_mmpx_at_2x") else { return };
    let palette = [0x000000u32, level(31) << 16 | level(31) << 8 | level(31), level(28) << 16 | level(8) << 8, level(4) << 8 | level(20)];
    let (w, h) = (128u32, 112u32);
    let hash = |x: u32, y: u32| {
        let mut v = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca6b);
        v ^= v >> 13;
        v = v.wrapping_mul(0xc2b2_ae35);
        v ^ v >> 16
    };
    // left: coarse cells of four colours jittered per pixel, so edges wander (slopes, corners);
    // right: per-pixel noise of two or three colours at several densities (thin lines, lone
    // pixels and crossings, which the intersection and 2:1 rules need)
    let frame = frame_of(w, h, |x, y| {
        let j = hash(x, y);
        if x < 64 {
            palette[(hash((x + j % 2) / 3, (y + j / 2 % 2) / 3) % 4) as usize]
        } else {
            let band = y / 16;
            let dense = j % 100 < 15 + 10 * band;
            let third = band % 2 == 1 && j / 100 % 5 == 0;
            palette[if third { 2 } else if dense { 1 } else { 0 }]
        }
    });
    let want = mmpx(&frame, w as usize, h as usize);
    // every rule, guard and tap of the reference decides at least one pixel of this image, so
    // a shader matching it implements each of them
    let idle: Vec<&str> = (0..MMPX_PARTS.len()).filter(|part| mmpx_without(&frame, w as usize, h as usize, *part) == want).map(|part| MMPX_PARTS[part]).collect();
    assert!(idle.is_empty(), "the test image does not exercise: {idle:?}");
    let px = render_with(&m, "HD-Pixel", &[("dither", "0"), ("debandSteps", "0.01")], &frame, w, h, w as i32 * 2, h as i32 * 2, 1);
    let wrong = px.iter().zip(&want).filter(|(p, c)| p[0] as u32 != *c >> 16 & 0xff || p[1] as u32 != *c >> 8 & 0xff || p[2] as u32 != *c & 0xff).count();
    if std::env::var_os("HD_DEBUG").is_some() {
        let idx = |c: u32| palette.iter().position(|p| *p == c).map_or('?', |i| char::from(b'0' + i as u8));
        let mut shown = 0;
        for (i, (p, c)) in px.iter().zip(&want).enumerate() {
            let got = (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32;
            if got != *c && shown < 6 {
                shown += 1;
                let (ox, oy) = (i % (w as usize * 2), i / (w as usize * 2));
                let (sx, sy) = ((ox / 2) as i32, (oy / 2) as i32);
                eprintln!("out ({ox},{oy}) sub ({},{}) got {} {got:06x} want {} {c:06x}", ox % 2, oy % 2, idx(got), idx(*c));
                for dy in -3..=3 {
                    let row: String = (-3..=3).map(|dx| idx(frame[(sy + dy).clamp(0, h as i32 - 1) as usize * w as usize + (sx + dx).clamp(0, w as i32 - 1) as usize])).collect();
                    eprintln!("  {row}");
                }
            }
        }
    }
    assert_eq!(wrong, 0, "{wrong} of {} pixels differ from the MMPX reference", want.len());
}

/// HD-Pixel keeps the source palette at integer scales and never blurs across more than the
/// one anti-aliased pixel at non-integer scales.
#[test]
fn pixel_preset_keeps_pixels_hard() {
    let Some(m) = metal_or_skip("pixel_preset_keeps_pixels_hard") else { return };
    let (a, b) = (0x203060u32, 0xf8d040u32);
    let frame = frame_of(64, 56, |x, y| if (x / 8 + y / 8) % 2 == 0 { a } else { b });
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    // 4x: only the two source colours
    let px = render(&m, "HD-Pixel", &frame, 64, 56, 256, 224, 1);
    let other = px.iter().filter(|p| **p != rgb(a) && **p != rgb(b)).count();
    assert_eq!(other, 0, "{other} blended pixels at an integer scale");
    // 3.5x: blended pixels only along the tile borders (7 vertical borders, at most 1 px each)
    let px = render(&m, "HD-Pixel", &frame, 64, 56, 224, 196, 1);
    let row = &px[98 * 224..99 * 224];
    let blended = row.iter().filter(|p| **p != rgb(a) && **p != rgb(b)).count();
    assert!(blended <= 7, "{blended} blended pixels in one row at 3.5x");
    // an edge that falls inside an output pixel: that one pixel is the area-weighted mix of
    // the two colours in linear light, its neighbours are untouched
    let frame = frame_of(64, 56, |x, _| if x < 31 { a } else { b });
    // (output width, the pixel holding the edge, the share of `b` in it)
    for (ow, at, share) in [(224usize, 108usize, 0.5f64), (208, 100, 0.25)] {
        let oh = ow * 7 / 8;
        let px = render(&m, "HD-Pixel", &frame, 64, 56, ow as i32, oh as i32, 1);
        for y in [1, oh / 2, oh - 2] {
            let row = &px[y * ow..(y + 1) * ow];
            let mixed: Vec<usize> = (0..ow).filter(|x| row[*x] != rgb(a) && row[*x] != rgb(b)).collect();
            assert_eq!(mixed, [at], "{ow} wide, row {y}: blended pixels");
            assert!(row[at - 1] == rgb(a) && row[at + 1] == rgb(b), "{ow} wide, row {y}: neighbours of the edge pixel");
            for i in 0..3 {
                let lin = |c: u8| (c as f64 / 255.0).powf(2.2);
                let want = 255.0 * ((1.0 - share) * lin(rgb(a)[i]) + share * lin(rgb(b)[i])).powf(1.0 / 2.2);
                assert!((row[at][i] as f64 - want).abs() <= 1.5, "{ow} wide, row {y}, channel {i}: {} for {want:.1}", row[at][i]);
            }
        }
    }
}

/// Extended dynamic range: with headroom, the `hdr` presets lift highlights above SDR white
/// in a floating-point target; without headroom (or without `hdr`) the output is the SDR one.
#[test]
fn hdr_presets_use_the_headroom() {
    let Some(m) = metal_or_skip("hdr_presets_use_the_headroom") else { return };
    // small white lights on a dark background, and a mid-grey ramp
    let frame = frame_of(64, 56, |x, y| {
        if y >= 40 {
            gray(level(x / 2))
        } else if x % 16 < 3 && y % 16 < 3 {
            0xf8f8f8
        } else {
            0x101820
        }
    });
    let (ow, oh) = (256i32, 224i32);
    let render_float = |name: &str, headroom: f32| -> Vec<[f32; 4]> {
        let target = Target::float(&m, ow, oh);
        let mut p = Pipeline::new(&m.device, ShaderChoice::Package(ShaderPackage::builtin(name).unwrap())).unwrap();
        p.set_display(headroom);
        m.run(|cmd| p.render(cmd, &target.texture, &frame, 64, 56, 64, (0, 0, ow, oh), (ow as u32, oh as u32)));
        target.read_float()
    };
    for name in PRESETS {
        let sdr = render(&m, name, &frame, 64, 56, ow, oh, 1);
        // headroom 1.0: the float target holds the SDR image
        let flat = render_float(name, 1.0);
        let worst = flat.iter().zip(&sdr).map(|(f, s)| (0..3).map(|i| (f[i] * 255.0 - s[i] as f32).abs()).fold(0.0, f32::max)).fold(0.0, f32::max);
        assert!(worst <= 1.0, "{name}: float target differs from the SDR target by {worst:.2} levels at headroom 1");
        let top = flat.iter().map(|f| f[0].max(f[1]).max(f[2])).fold(0.0, f32::max);
        assert!(top <= 1.0, "{name}: {top} above SDR white without headroom");

        let lifted = render_float(name, 2.0);
        let top = lifted.iter().map(|f| f[0].max(f[1]).max(f[2])).fold(0.0, f32::max);
        let hdr = name == "HD-Vivid" || name == "HD-2D";
        if hdr {
            // hdr 0.5 of headroom 2.0: linear peak 1.5, gamma-encoded about 1.2
            assert!(top > 1.1 && top < 1.25, "{name}: brightest value {top} at headroom 2");
            // dark and mid tones are untouched
            let moved = lifted.iter().zip(&flat).filter(|(_, f)| f[1] < 0.5).map(|(l, f)| (l[1] - f[1]).abs()).fold(0.0, f32::max);
            assert!(moved < 0.02, "{name}: tones below mid-grey moved by {moved}");
        } else {
            assert!(top <= 1.0, "{name}: {top} above SDR white, but the preset has no hdr setting");
        }
    }
}

/// HD-Vector: a lone pixel stays at full brightness and becomes a rounded dot.
#[test]
fn single_pixels_become_round_dots() {
    let Some(m) = metal_or_skip("single_pixels_become_round_dots") else { return };
    let frame = frame_of(64, 56, |x, y| if (x, y) == (32, 28) { gray(0xf0) } else { gray(0x10) });
    let px = render(&m, "HD-Vector", &frame, 64, 56, 256, 224, 1);
    // the pixel covers output 128..132 x 112..116
    let at = |x: usize, y: usize| px[y * 256 + x][1];
    let centre = at(129, 113).max(at(130, 114));
    let corner = at(128, 112).max(at(131, 112)).max(at(128, 115)).max(at(131, 115));
    assert!(centre >= 0xe0, "dot dimmed to {centre}");
    assert!(corner + 0x40 < centre, "square corners kept ({corner} vs {centre})");
}

/// Self-reference images (these shaders have no OpenGL originals): the shared test frame at
/// 2x, frames 0-1. Regenerate with `HD_WRITE_REFERENCE=1`.
#[test]
fn matches_metal_references() {
    let Some(m) = metal_or_skip("matches_metal_references") else { return };
    let write = std::env::var_os("HD_WRITE_REFERENCE").is_some();
    let (ow, oh) = (512u32, 448u32);
    let mut failures = Vec::new();
    for name in ALL {
        let target = Target::new(&m, ow as i32, oh as i32, [51, 102, 153, 255]);
        let mut p = Pipeline::new(&m.device, ShaderChoice::Package(ShaderPackage::builtin(name).unwrap())).unwrap();
        for k in 0..2 {
            let frame = test_frame_k(FRAME_W, FRAME_H, FRAME_PITCH, k);
            m.run(|cmd| p.render(cmd, &target.texture, &frame, FRAME_W, FRAME_H, FRAME_PITCH, (0, 0, ow as i32, oh as i32), (ow, oh)));
            let got: Vec<u8> = target.read().iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            let path = reference_dir().join(format!("{name}-f{k}.png"));
            if write {
                write_png(&path, ow, oh, &got);
                continue;
            }
            let (_, _, want) = read_png(&path);
            let max = got.iter().zip(&want).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            let mean = got.iter().zip(&want).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / got.len() as f64;
            eprintln!("{name}-f{k}: max {max} mean {mean:.4}");
            if max > 4 || mean > 0.05 {
                failures.push(format!("{name} frame {k}: max {max} mean {mean:.4}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Tuning aid: `HD_PREVIEW_IN=dir HD_PREVIEW_OUT=dir cargo test -p shaders --test hd preview -- --ignored`
/// renders every RGB PNG in the input directory through each preset (and ScaleFX), at 4x
/// unless `HD_PREVIEW_SIZE` says otherwise.
#[test]
#[ignore]
fn preview() {
    let (Some(input), Some(output)) = (std::env::var_os("HD_PREVIEW_IN"), std::env::var_os("HD_PREVIEW_OUT")) else {
        eprintln!("set HD_PREVIEW_IN and HD_PREVIEW_OUT");
        return;
    };
    let m = Metal::new().expect("Metal");
    let output = std::path::PathBuf::from(output);
    std::fs::create_dir_all(&output).unwrap();
    // HD_PREVIEW_SIZE=WxH (default 1024x896), HD_PREVIEW_ONLY=comma-separated package names
    let size = std::env::var("HD_PREVIEW_SIZE").ok();
    let (ow, oh) = size.as_deref().and_then(|s| s.split_once('x')).map_or((1024, 896), |(w, h)| (w.parse().unwrap(), h.parse().unwrap()));
    let only = std::env::var("HD_PREVIEW_ONLY").ok();
    // HD_PREVIEW_PACKAGE=path/Name.shader: a package directory to render as well
    let extra = std::env::var_os("HD_PREVIEW_PACKAGE");
    for entry in std::fs::read_dir(input).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "png") {
            continue;
        }
        let (w, h, rgb) = read_png(&path);
        let frame: Vec<u32> = rgb.chunks(3).map(|c| (c[0] as u32) << 16 | (c[1] as u32) << 8 | c[2] as u32).collect();
        let stem = path.file_stem().unwrap().to_string_lossy().to_string();
        // 4x of a 256-wide frame; hi-res (512) and interlaced (448) frames keep the 4:3 size
        for name in ["ScaleFX"].iter().chain(ALL.iter()).filter(|n| only.as_ref().is_none_or(|o| o.split(',').any(|x| x == **n))) {
            let px = render_any(&m, ShaderPackage::builtin(name).unwrap(), &frame, w, h, ow, oh);
            let out: Vec<u8> = px.iter().flat_map(|p| *p).collect();
            write_png(&output.join(format!("{stem}-{name}.png")), ow as u32, oh as u32, &out);
        }
        if let Some(dir) = &extra {
            let package = ShaderPackage::load_dir(std::path::Path::new(dir)).unwrap();
            let name = package.name.clone();
            let px = render_any(&m, package, &frame, w, h, ow, oh);
            let out: Vec<u8> = px.iter().flat_map(|p| *p).collect();
            write_png(&output.join(format!("{stem}-{name}.png")), ow as u32, oh as u32, &out);
        }
    }
}

fn render_any(m: &Metal, package: ShaderPackage, frame: &[u32], w: u32, h: u32, ow: i32, oh: i32) -> Vec<[u8; 3]> {
    let target = Target::new(m, ow, oh, [0, 0, 0, 255]);
    let mut p = Pipeline::new(&m.device, ShaderChoice::Package(package)).unwrap();
    m.run(|cmd| p.render(cmd, &target.texture, frame, w, h, w, (0, 0, ow, oh), (ow as u32, oh as u32)));
    target.read().iter().map(|p| [p[0], p[1], p[2]]).collect()
}

/// GPU cost per frame at a full-screen Retina size:
/// `cargo test --release -p shaders --test hd gpu_cost -- --ignored --nocapture`.
#[test]
#[ignore]
fn gpu_cost() {
    use objc2_metal::{MTLCommandBuffer, MTLCommandQueue};
    let m = Metal::new().expect("Metal");
    let (ow, oh) = (2560, 1600);
    let target = Target::new(&m, ow, oh, [0, 0, 0, 255]);
    // a normal frame and a high-resolution (512x448) one
    for (w, h) in [(FRAME_W, FRAME_H), (512, 448)] {
        for name in ["ScaleFX", "CRT-Royale", "CRT-Guest", "CRT-Guest-Aperture"].iter().chain(ALL.iter()) {
            let mut p = Pipeline::new(&m.device, ShaderChoice::Package(ShaderPackage::builtin(name).unwrap())).unwrap();
            let mut gpu = Vec::new();
            for k in 0..40 {
                let frame = test_frame_k(w, h, w, k);
                let cmd = m.queue.commandBuffer().unwrap();
                p.render(&cmd, &target.texture, &frame, w, h, w, (0, 0, ow, oh), (ow as u32, oh as u32));
                cmd.commit();
                cmd.waitUntilCompleted();
                if k >= 10 {
                    gpu.push((cmd.GPUEndTime() - cmd.GPUStartTime()) * 1000.0);
                }
            }
            gpu.sort_by(|a, b| a.partial_cmp(b).unwrap());
            eprintln!("{name:18} {w}x{h} -> {ow}x{oh}: median {:.2} ms, max {:.2} ms GPU per frame", gpu[gpu.len() / 2], gpu[gpu.len() - 1]);
        }
    }
}
