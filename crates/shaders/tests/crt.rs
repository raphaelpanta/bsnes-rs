//! The CRT-Guest presets (library/CRT-Guest*.shader, a port of crt-guest-advanced): property
//! tests on synthetic frames and Metal self-reference images.

mod common;

use common::*;
use shaders::{Pipeline, ShaderChoice, ShaderPackage};

/// Slot mask (TV-like) and aperture grille: the same 7 programs, different settings.
const PRESETS: [&str; 2] = ["CRT-Guest", "CRT-Guest-Aperture"];

fn package(name: &str, settings: &[(&str, &str)]) -> ShaderPackage {
    let mut package = ShaderPackage::builtin(name).unwrap();
    for (key, value) in settings {
        let slot = package.manifest.settings.iter_mut().find(|(n, _)| n == key).unwrap_or_else(|| panic!("{name}: no setting {key}"));
        slot.1 = value.to_string();
    }
    package
}

/// Render `frame` (w x h) through `name` into a `ow` x `oh` target; rows of [r, g, b].
#[allow(clippy::too_many_arguments)]
fn render(m: &Metal, name: &str, settings: &[(&str, &str)], frame: &[u32], w: u32, h: u32, ow: i32, oh: i32) -> Vec<[u8; 3]> {
    let target = Target::new(m, ow, oh, [0, 0, 0, 255]);
    let mut p = Pipeline::new(&m.device, ShaderChoice::Package(package(name, settings))).unwrap();
    m.run(|cmd| p.render(cmd, &target.texture, frame, w, h, w, (0, 0, ow, oh), (ow as u32, oh as u32)));
    assert_eq!(p.pass_sizes().len(), 7, "{name}: every program loaded");
    target.read().iter().map(|p| [p[0], p[1], p[2]]).collect()
}

fn flat(w: u32, h: u32, c: u32) -> Vec<u32> {
    vec![c; (w * h) as usize]
}

fn luma(p: &[u8; 3]) -> f64 {
    0.2126 * p[0] as f64 + 0.7152 * p[1] as f64 + 0.0722 * p[2] as f64
}

/// Mean luminance of each row over the middle half of the picture.
fn row_profile(px: &[[u8; 3]], ow: usize, oh: usize) -> Vec<f64> {
    (0..oh).map(|y| (ow / 4..ow * 3 / 4).map(|x| luma(&px[y * ow + x])).sum::<f64>() / (ow / 2) as f64).collect()
}

/// Mean colour of each column over the middle half of the picture.
fn column_profile(px: &[[u8; 3]], ow: usize, oh: usize) -> Vec<[f64; 3]> {
    (0..ow)
        .map(|x| {
            let mut sum = [0.0; 3];
            for y in oh / 4..oh * 3 / 4 {
                for i in 0..3 {
                    sum[i] += px[y * ow + x][i] as f64;
                }
            }
            sum.map(|s| s / (oh / 2) as f64)
        })
        .collect()
}

/// Smallest shift (1..=max) under which `columns` repeats, away from the picture's borders.
fn period(columns: &[[f64; 3]], max: usize) -> Option<usize> {
    let inner = &columns[columns.len() / 4..columns.len() * 3 / 4];
    (1..=max).find(|&p| inner.windows(p + 1).all(|w| (0..3).all(|i| (w[0][i] - w[p][i]).abs() < 1.5)))
}

#[test]
fn shared_files_are_identical() {
    let base = ShaderPackage::builtin(PRESETS[0]).unwrap();
    let other = ShaderPackage::builtin(PRESETS[1]).unwrap();
    let mut a: Vec<_> = base.files.keys().filter(|k| *k != "manifest.bml").collect();
    let mut b: Vec<_> = other.files.keys().filter(|k| *k != "manifest.bml").collect();
    a.sort();
    b.sort();
    assert_eq!(a, b);
    for k in a {
        assert!(base.files[k] == other.files[k], "{k} differs between the presets");
    }
    let passes = |m: &[u8]| String::from_utf8_lossy(m).split("\ninput").nth(1).unwrap().to_string();
    assert_eq!(passes(&base.files["manifest.bml"]), passes(&other.files["manifest.bml"]));
}

#[test]
fn pass_sizes_follow_upstream() {
    for name in PRESETS {
        let m = &ShaderPackage::builtin(name).unwrap().manifest;
        let (sizes, _) = m.pass_sizes((256, 224), (2048, 1792), (2048, 1792));
        assert_eq!(sizes, vec![(256, 224), (800, 224), (800, 600), (800, 600), (800, 600), (2048, 1792), (2048, 1792)], "{name}");
    }
}

/// One scanline per input line: the row profile of a flat grey frame repeats with the vertical
/// scale and is visibly modulated.
#[test]
fn scanlines_follow_the_input_lines() {
    let Some(m) = metal_or_skip("scanlines_follow_the_input_lines") else { return };
    let frame = flat(64, 56, 0x707070);
    for name in PRESETS {
        for scale in [4usize, 8] {
            let (ow, oh) = (384usize, 56 * scale);
            let px = render(&m, name, &[], &frame, 64, 56, ow as i32, oh as i32);
            let rows = row_profile(&px, ow, oh);
            let inner = &rows[oh / 4..oh * 3 / 4];
            let (lo, hi) = inner.iter().fold((f64::MAX, f64::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
            assert!(hi - lo > 20.0, "{name} at {scale}x: scanlines only modulate by {:.1} levels", hi - lo);
            // rows with the same position inside an input line look the same (the slot mask
            // repeats every few output rows, so compare means over whole mask periods)
            let worst = inner.windows(scale * 4 + 1).map(|w| (w[0] - w[scale * 4]).abs()).fold(0.0, f64::max);
            assert!(worst < 3.0, "{name} at {scale}x: rows {} apart differ by {worst:.1}", scale * 4);
            // the brightest row of each input line is its centre
            let phase = |v: &[f64]| (0..scale).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap();
            let first = phase(&rows[oh / 4 / scale * scale..]);
            assert!(first == scale / 2 || first == scale / 2 - 1, "{name} at {scale}x: beam centre at row {first} of {scale}");
        }
    }
}

/// The aperture grille is an RGB triad of `maskScale` output pixels per stripe; left automatic,
/// the stripe width follows the output height.
#[test]
fn mask_pitch_follows_the_output() {
    let Some(m) = metal_or_skip("mask_pitch_follows_the_output") else { return };
    let frame = flat(64, 56, 0xf8f8f8);
    let pitch = |settings: &[(&str, &str)], ow: usize, oh: usize| {
        let px = render(&m, "CRT-Guest-Aperture", settings, &frame, 64, 56, ow as i32, oh as i32);
        period(&column_profile(&px, ow, oh), 16)
    };
    assert_eq!(pitch(&[("maskScale", "1.0")], 512, 448), Some(3));
    assert_eq!(pitch(&[("maskScale", "2.0")], 512, 448), Some(6));
    // automatic: 1 below 1600 output lines, 2 from there
    assert_eq!(pitch(&[], 512, 448), Some(3));
    assert_eq!(pitch(&[], 480, 1600), Some(6));
    // the stripes are coloured: red leads, then green, then blue
    let px = render(&m, "CRT-Guest-Aperture", &[("maskScale", "1.0")], &frame, 64, 56, 512, 448);
    let c = column_profile(&px, 512, 448);
    for x in (255..264).step_by(3) {
        assert!(c[x][0] > c[x][1] && c[x][0] > c[x][2], "column {x} is not red: {:?}", c[x]);
        assert!(c[x + 1][1] > c[x + 1][0] && c[x + 1][1] > c[x + 1][2], "column {} is not green: {:?}", x + 1, c[x + 1]);
        assert!(c[x + 2][2] > c[x + 2][0] && c[x + 2][2] > c[x + 2][1], "column {} is not blue: {:?}", x + 2, c[x + 2]);
    }
}

/// The slot mask preset breaks the stripes up vertically; the aperture grille does not.
#[test]
fn slot_mask_has_vertical_structure() {
    let Some(m) = metal_or_skip("slot_mask_has_vertical_structure") else { return };
    // the beam centre of an input line falls between output rows 3 and 4 at 8x, so those two
    // rows get the same scanline weight and differ only by the mask
    let frame = flat(64, 56, 0xf8f8f8);
    let (ow, oh) = (512usize, 448usize);
    let spread = |name: &str| {
        let px = render(&m, name, &[("maskScale", "1.0")], &frame, 64, 56, ow as i32, oh as i32);
        (10..40usize)
            .flat_map(|line| (200..232usize).map(move |x| (line, x)))
            .map(|(line, x)| (luma(&px[(line * 8 + 3) * ow + x]) - luma(&px[(line * 8 + 4) * ow + x])).abs())
            .fold(0.0, f64::max)
    };
    let (slot, grille) = (spread("CRT-Guest"), spread("CRT-Guest-Aperture"));
    assert!(slot > 20.0, "slot mask varies by only {slot:.1} levels down a column");
    assert!(grille < 3.0, "aperture grille varies by {grille:.1} levels down a column");
}

/// The mask and scanlines cost brightness, but white must stay bright and neutral, and black black.
#[test]
fn white_stays_bright_and_neutral() {
    let Some(m) = metal_or_skip("white_stays_bright_and_neutral") else { return };
    for name in PRESETS {
        let (ow, oh) = (768usize, 672usize);
        let mean = |c: u32| {
            let px = render(&m, name, &[], &flat(64, 56, c), 64, 56, ow as i32, oh as i32);
            let inner: Vec<&[u8; 3]> = (oh / 4..oh * 3 / 4).flat_map(|y| (ow / 4..ow * 3 / 4).map(move |x| (x, y))).map(|(x, y)| &px[y * ow + x]).collect();
            let mut sum = [0.0; 3];
            for p in &inner {
                for i in 0..3 {
                    sum[i] += p[i] as f64;
                }
            }
            sum.map(|s| s / inner.len() as f64)
        };
        let white = mean(0xf8f8f8);
        let lowest = white.iter().fold(f64::MAX, |a, b| a.min(*b));
        let highest = white.iter().fold(f64::MIN, |a, b| a.max(*b));
        assert!(lowest > 110.0, "{name}: white averages {white:?}");
        assert!(highest - lowest < 12.0, "{name}: white is tinted: {white:?}");
        let black = mean(0);
        assert!(black.iter().all(|v| *v < 1.0), "{name}: black averages {black:?}");
    }
}

/// A picture keeps its place and orientation: a bright quadrant stays in its corner.
#[test]
fn geometry_is_preserved() {
    let Some(m) = metal_or_skip("geometry_is_preserved") else { return };
    let frame: Vec<u32> = (0..56u32).flat_map(|y| (0..64u32).map(move |x| if x < 32 && y < 28 { 0xf8f8f8 } else if x >= 32 && y >= 28 { 0xf80000 } else { 0 })).collect();
    for name in PRESETS {
        let (ow, oh) = (512usize, 448usize);
        let px = render(&m, name, &[], &frame, 64, 56, ow as i32, oh as i32);
        let mean = |x0: usize, y0: usize| {
            let mut sum = [0.0; 3];
            for y in y0..y0 + 96 {
                for x in x0..x0 + 96 {
                    for i in 0..3 {
                        sum[i] += px[y * ow + x][i] as f64;
                    }
                }
            }
            sum.map(|s| s / (96.0 * 96.0))
        };
        let (tl, tr, bl, br) = (mean(80, 64), mean(336, 64), mean(80, 288), mean(336, 288));
        assert!(tl[1] > 80.0, "{name}: top-left is not white: {tl:?}");
        assert!(tr[0] < 12.0 && bl[0] < 12.0, "{name}: dark quadrants lit: {tr:?} {bl:?}");
        assert!(br[0] > 60.0 && br[1] < 12.0, "{name}: bottom-right is not red: {br:?}");
        // the vertical edge sits at the middle column (means over three input lines and one
        // mask period, so scanlines and stripes cancel)
        let band = |x: usize| (100..124).flat_map(|y| (x..x + 6).map(move |i| (i, y))).map(|(i, y)| luma(&px[y * ow + i])).sum::<f64>() / 144.0;
        let white = band(128);
        let edge = (200..300).find(|&x| band(x) < white / 2.0).unwrap() + 3;
        assert!((252..=260).contains(&edge), "{name}: edge at column {edge}");
    }
}

/// Interlaced and hi-res frames (512 x 448) take upstream's interlace path: the two fields
/// alternate in brightness from frame to frame, and together leave no scanline gaps.
#[test]
fn interlaced_frames_render() {
    let Some(m) = metal_or_skip("interlaced_frames_render") else { return };
    let frame = flat(512, 448, 0x707070);
    let (ow, oh) = (1024usize, 1792usize);
    for name in PRESETS {
        let target = Target::new(&m, ow as i32, oh as i32, [0, 0, 0, 255]);
        let mut p = Pipeline::new(&m.device, ShaderChoice::Package(package(name, &[]))).unwrap();
        let fields: Vec<Vec<f64>> = (0..2)
            .map(|_| {
                m.run(|cmd| p.render(cmd, &target.texture, &frame, 512, 448, 512, (0, 0, ow as i32, oh as i32), (ow as u32, oh as u32)));
                let px: Vec<[u8; 3]> = target.read().iter().map(|p| [p[0], p[1], p[2]]).collect();
                row_profile(&px, ow, oh)
            })
            .collect();
        let swing = |rows: &[f64]| {
            // means over one slot-mask period (4 rows), so only the fields show
            let v: Vec<f64> = rows[448..1344].chunks(4).map(|c| c.iter().sum::<f64>() / 4.0).collect();
            (v.iter().sum::<f64>() / v.len() as f64, v.iter().fold(f64::MIN, |a, b| a.max(*b)) - v.iter().fold(f64::MAX, |a, b| a.min(*b)))
        };
        let (mean, one) = swing(&fields[0]);
        let both: Vec<f64> = fields[0].iter().zip(&fields[1]).map(|(a, b)| (a + b) / 2.0).collect();
        let (_, pair) = swing(&both);
        eprintln!("{name}: interlaced mean {mean:.1}, one field swings {one:.1}, both {pair:.1}");
        assert!(mean > 40.0, "{name}: 512x448 frame averages {mean:.1}");
        assert!(one > 4.0, "{name}: the fields do not alternate ({one:.1})");
        assert!(pair < 3.0, "{name}: two fields together still swing by {pair:.1}");
    }
}

/// `hdr` spends display headroom on brightness; without headroom the picture is the SDR one.
#[test]
fn headroom_offsets_the_mask_loss() {
    let Some(m) = metal_or_skip("headroom_offsets_the_mask_loss") else { return };
    let frame = flat(64, 56, 0xf8f8f8);
    let (ow, oh) = (512i32, 448i32);
    for name in PRESETS {
        let render_float = |headroom: f32, settings: &[(&str, &str)]| -> Vec<[f32; 4]> {
            let target = Target::float(&m, ow, oh);
            let mut p = Pipeline::new(&m.device, ShaderChoice::Package(package(name, settings))).unwrap();
            p.set_display(headroom);
            m.run(|cmd| p.render(cmd, &target.texture, &frame, 64, 56, 64, (0, 0, ow, oh), (ow as u32, oh as u32)));
            target.read_float()
        };
        let sdr = render(&m, name, &[], &frame, 64, 56, ow, oh);
        let base = render_float(1.0, &[]);
        let worst = base.iter().zip(&sdr).map(|(f, s)| (0..3).map(|i| (f[i] * 255.0 - s[i] as f32).abs()).fold(0.0, f32::max)).fold(0.0, f32::max);
        assert!(worst <= 1.0, "{name}: float target differs from the SDR target by {worst:.2} levels at headroom 1");
        let top = |px: &[[f32; 4]]| px.iter().map(|f| f[0].max(f[1]).max(f[2])).fold(0.0, f32::max);
        assert!(top(&base) <= 1.0, "{name}: {} above SDR white without headroom", top(&base));

        // headroom 2: twice the light, 2^(1/2.4) in encoded values
        let lifted = render_float(2.0, &[]);
        let gain = 2f32.powf(1.0 / 2.4);
        let off = lifted.iter().zip(&base).map(|(l, b)| (l[1] - b[1] * gain).abs()).fold(0.0, f32::max);
        assert!(off < 0.01, "{name}: headroom 2 is not a uniform {gain:.3}x gain (off by {off})");
        assert!(top(&lifted) > 1.2, "{name}: brightest value {} at headroom 2", top(&lifted));
        // the gain is capped at headroom 2
        let capped = render_float(8.0, &[]);
        assert!((top(&capped) - top(&lifted)).abs() < 0.01, "{name}: headroom 8 gives {}", top(&capped));
        // hdr 0 ignores the headroom
        let off = render_float(2.0, &[("hdr", "0.0")]);
        assert!(top(&off) <= 1.0, "{name}: hdr 0 still reaches {}", top(&off));
    }
}

/// Self-reference images (these shaders have no OpenGL originals): the shared test frame at
/// 4x, frames 0-1. Regenerate with `CRT_WRITE_REFERENCE=1`.
#[test]
fn matches_metal_references() {
    let Some(m) = metal_or_skip("matches_metal_references") else { return };
    let write = std::env::var_os("CRT_WRITE_REFERENCE").is_some();
    let (ow, oh) = (1024u32, 896u32);
    let mut failures = Vec::new();
    for name in PRESETS {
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
