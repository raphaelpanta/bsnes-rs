//! Metal rendering tests (headless: system default device, offscreen BGRA8 targets).

mod common;

use common::*;
use shaders::{Pipeline, ShaderChoice, ShaderPackage};

fn rgb(c: u32) -> [u8; 3] {
    [(c >> 16) as u8, (c >> 8) as u8, c as u8]
}

fn choice(name: &str) -> ShaderChoice {
    match name {
        "None" => ShaderChoice::None,
        "Blur" => ShaderChoice::Blur,
        n => ShaderChoice::Package(ShaderPackage::builtin(n).unwrap()),
    }
}

/// Difference statistics between two RGB images.
struct Diff {
    max: u8,
    mean: f64,
    /// fraction of channels differing by more than 2
    over2: f64,
    /// fraction of channels differing by more than 8
    over8: f64,
}

fn diff(a: &[u8], b: &[u8]) -> Diff {
    assert_eq!(a.len(), b.len());
    let mut max = 0u8;
    let mut sum = 0u64;
    let (mut over2, mut over8) = (0usize, 0usize);
    for (x, y) in a.iter().zip(b) {
        let d = x.abs_diff(*y);
        max = max.max(d);
        sum += d as u64;
        over2 += (d > 2) as usize;
        over8 += (d > 8) as usize;
    }
    let n = a.len() as f64;
    Diff { max, mean: sum as f64 / n, over2: over2 as f64 / n, over8: over8 as f64 / n }
}

/// Per-case tolerance against the OpenGL references (see the table printed by the test):
/// (largest per-channel difference, mean difference, fraction of channels off by more than 8).
fn tolerance(name: &str) -> (u8, f64, f64) {
    match name {
        // pure texture sampling: bit-exact
        "None" | "None-centered" | "Blur" | "Blur-centered" => (0, 0.0, 0.0),
        // Super-xBR makes discrete edge decisions; on frame 0 the checkerboard is perfectly
        // symmetric and a few comparisons tie, so float rounding flips ~0.15% of the pixels in
        // the checker area (frames 1-3 are exact). Not an orientation/uniform/filter issue.
        "xBR-mode7-960p" => (255, 0.1, 0.002),
        _ => (4, 0.05, 0.0),
    }
}

#[test]
fn matches_opengl_references() {
    let Some(m) = metal_or_skip("matches_opengl_references") else { return };
    // the bsnes packages (16 of its 18 are bundled); the HD and CRT-Guest presets have no OpenGL
    // originals (tests/hd.rs and tests/crt.rs cover them)
    let names: Vec<_> = ShaderPackage::builtin_names().into_iter().filter(|n| !n.starts_with("HD-") && !n.starts_with("CRT-Guest")).collect();
    assert_eq!(names.len(), 16, "{names:?}");
    let mut failures = Vec::new();
    eprintln!("{:24} {:>5} {:>4} {:>8} {:>8} {:>8}", "case", "frame", "max", "mean", ">2", ">8");
    for case in cases(&names) {
        let (ow, oh) = case.output;
        let target = Target::new(&m, ow as i32, oh as i32, [51, 102, 153, 255]);
        let mut p = match Pipeline::new(&m.device, choice(case.choice)) {
            Ok(p) => p,
            Err(e) => {
                failures.push(format!("{}: {e}", case.choice));
                continue;
            }
        };
        let last = *case.saved.iter().max().unwrap();
        let label = format!("{}{}", case.choice, case.tag);
        let (tol_max, tol_mean, tol_over8) = tolerance(&label);
        for k in 0..=last {
            let frame = test_frame_k(FRAME_W, FRAME_H, FRAME_PITCH, k);
            m.run(|cmd| p.render(cmd, &target.texture, &frame, FRAME_W, FRAME_H, FRAME_PITCH, (0, 0, ow as i32, oh as i32), case.image));
            if !case.saved.contains(&k) {
                continue;
            }
            let px = target.read();
            assert!(px.iter().all(|p| p[3] == 255), "{label}: alpha not opaque");
            let got: Vec<u8> = px.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            let path = reference_path(&case, k);
            let (rw, rh, want) = read_png(&path);
            assert_eq!((rw, rh), (ow, oh));
            let d = diff(&got, &want);
            eprintln!("{label:24} {k:>5} {:>4} {:>8.4} {:>7.3}% {:>7.3}%", d.max, d.mean, d.over2 * 100.0, d.over8 * 100.0);
            if d.max > tol_max || d.mean > tol_mean || d.over8 > tol_over8 {
                failures.push(format!(
                    "{label} frame {k}: max {} mean {:.4} >8 {:.4}% (tolerance {tol_max} / {tol_mean} / {}%)",
                    d.max,
                    d.mean,
                    d.over8 * 100.0,
                    tol_over8 * 100.0
                ));
                if let Ok(dir) = std::env::var("SHADERS_DUMP_DIR") {
                    write_png(&std::path::Path::new(&dir).join(format!("{label}-f{k}.png")), ow, oh, &got);
                }
            }
        }
    }
    assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
}

#[test]
fn all_builtin_packages_compile_and_render() {
    let Some(m) = metal_or_skip("all_builtin_packages_compile_and_render") else { return };
    let (w, h, pitch) = (256u32, 224u32, 320u32);
    let frame = test_frame(w, h, pitch);
    let mut failures = Vec::new();
    for name in ShaderPackage::builtin_names() {
        let target = Target::new(&m, 1024, 896, [51, 102, 153, 255]);
        let mut pipeline = match Pipeline::new(&m.device, choice(name)) {
            Ok(p) => p,
            Err(e) => {
                failures.push(format!("{name}: {e}"));
                continue;
            }
        };
        m.run(|cmd| {
            for _ in 0..3 {
                pipeline.render(cmd, &target.texture, &frame, w, h, pitch, (0, 0, 1024, 896), (1024, 896));
            }
        });
        let px = target.read();
        let distinct: std::collections::HashSet<[u8; 3]> = px.iter().map(|p| [p[0], p[1], p[2]]).collect();
        let lit = px.iter().filter(|p| p[0] as u32 + p[1] as u32 + p[2] as u32 > 30).count();
        eprintln!(
            "{name:20} passes={:2} sizes={:?} distinct_colors={} lit={:.1}%",
            pipeline.pass_sizes().len(),
            pipeline.pass_sizes(),
            distinct.len(),
            lit as f64 * 100.0 / px.len() as f64
        );
        if distinct.len() < 8 || lit < px.len() / 10 {
            failures.push(format!("{name}: trivial output ({} colors, {lit} lit pixels)", distinct.len()));
        }
        assert!(px.iter().all(|p| p[3] == 255), "{name}: alpha written");
    }
    assert!(failures.is_empty(), "failures:\n{}", failures.join("\n"));
}

#[test]
fn none_is_pixel_exact_at_2x() {
    let Some(m) = metal_or_skip("none_is_pixel_exact_at_2x") else { return };
    let (w, h, pitch) = (16u32, 12u32, 20u32);
    let mut frame = vec![0u32; (pitch * h) as usize];
    for y in 0..h {
        for x in 0..w {
            frame[(y * pitch + x) as usize] = (x * 16) << 16 | (y * 20) << 8 | (((x ^ y) & 1) * 0xff);
        }
    }
    // draw into a sub-rectangle of a bigger target (top-left origin)
    let target = Target::new(&m, 64, 40, [51, 102, 153, 7]);
    let (vx, vy) = (5, 7);
    let mut pipeline = Pipeline::new(&m.device, ShaderChoice::None).unwrap();
    let out = (vx, vy, 2 * w as i32, 2 * h as i32);
    m.run(|cmd| pipeline.render(cmd, &target.texture, &frame, w, h, pitch, out, (out.2 as u32, out.3 as u32)));
    let px = target.read();
    for y in 0..target.height {
        for x in 0..target.width {
            let p = px[(y * target.width + x) as usize];
            let inside = x >= vx && x < vx + 2 * w as i32 && y >= vy && y < vy + 2 * h as i32;
            if inside {
                let sx = ((x - vx) / 2) as u32;
                let sy = ((y - vy) / 2) as u32;
                let expect = rgb(frame[(sy * pitch + sx) as usize]);
                assert_eq!([p[0], p[1], p[2]], expect, "pixel ({x},{y}) src ({sx},{sy})");
                assert_eq!(p[3], 255);
            } else {
                // outside the output area: untouched
                assert_eq!(p, [51, 102, 153, 7], "outside pixel ({x},{y}) modified");
            }
        }
    }
}

#[test]
fn output_area_partly_outside_target() {
    let Some(m) = metal_or_skip("output_area_partly_outside_target") else { return };
    let frame = vec![0x00ff00u32; 4 * 4];
    let target = Target::new(&m, 8, 8, [1, 2, 3, 4]);
    let mut pipeline = Pipeline::new(&m.device, ShaderChoice::None).unwrap();
    // 8x8 output area starting at (-4, 4): only the target's bottom-left quadrant is inside
    m.run(|cmd| pipeline.render(cmd, &target.texture, &frame, 4, 4, 4, (-4, 4, 8, 8), (8, 8)));
    let px = target.read();
    for y in 0..8 {
        for x in 0..8 {
            let p = px[y * 8 + x];
            if x < 4 && y >= 4 {
                assert_eq!(p, [0, 255, 0, 255], "({x},{y})");
            } else {
                assert_eq!(p, [1, 2, 3, 4], "({x},{y})");
            }
        }
    }
}

#[test]
fn blur_differs_from_none_at_edges() {
    let Some(m) = metal_or_skip("blur_differs_from_none_at_edges") else { return };
    // left half black, right half white: a single vertical edge between x=3 and x=4
    let (w, h) = (8u32, 4u32);
    let frame: Vec<u32> = (0..w * h).map(|i| if i % w < 4 { 0 } else { 0xffffff }).collect();
    let render = |choice: ShaderChoice| {
        let target = Target::new(&m, 16, 8, [51, 102, 153, 255]);
        let mut p = Pipeline::new(&m.device, choice).unwrap();
        m.run(|cmd| p.render(cmd, &target.texture, &frame, w, h, w, (0, 0, 16, 8), (16, 8)));
        target.read()
    };
    let none = render(ShaderChoice::None);
    let blur = render(ShaderChoice::Blur);
    let row = 4 * 16; // middle row
    let n: Vec<u8> = (0..16).map(|x| none[row + x][0]).collect();
    let b: Vec<u8> = (0..16).map(|x| blur[row + x][0]).collect();
    eprintln!("none: {n:?}\nblur: {b:?}");
    assert_eq!(n, [0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 255, 255, 255, 255, 255]);
    // At 2x, output pixel centers sample at texel offsets +-0.25: the two pixels next to the edge
    // are 25% / 75% blends, everything else is the same as None.
    for x in 0..16 {
        if x == 7 || x == 8 || x == 15 {
            continue;
        }
        assert_eq!(b[x], n[x], "x={x}");
    }
    assert!((b[7] as i32 - 64).abs() <= 2, "x=7 blur {}", b[7]);
    assert!((b[8] as i32 - 191).abs() <= 2, "x=8 blur {}", b[8]);
    // CLAMP_TO_BORDER (transparent black border): the right edge darkens with linear filtering
    let right = blur[row + 15][0];
    assert!(right < 255, "border blend expected at the right edge, got {right}");
}

#[test]
fn multipass_sizes_follow_manifest() {
    let Some(m) = metal_or_skip("multipass_sizes_follow_manifest") else { return };
    let (w, h) = (256u32, 224u32);
    let frame = test_frame(w, h, w);
    let (ow, oh) = (1024i32, 896i32);

    let cases: [(&str, Vec<(u32, u32)>); 2] = [
        ("ScaleFX", vec![(256, 224), (256, 224), (256, 224), (256, 224), (768, 672), (1536, 1344)]),
        (
            "CRT-Royale",
            vec![
                (256, 224),  // 100% x 100%
                (256, 896),  // 100% x 400%
                (320, 240),  // 320 px x 240 px
                (320, 240),  // 100%
                (320, 240),  // 100%
                (64, 15),    // 64 px x 6.25% (240 * 0.0625 = 15)
                (1024, 896), // unsized -> output size
                (1024, 896), // 100%
                (1024, 896), // unsized
                (1024, 896), // unsized
                (1024, 896), // 100%
                (1024, 896), // unsized
            ],
        ),
    ];
    for (name, expected) in cases {
        let package = ShaderPackage::builtin(name).unwrap();
        let (computed, final_target) = package.manifest.pass_sizes((w, h), (ow as u32, oh as u32), (ow as u32, oh as u32));
        assert_eq!(computed, expected, "{name}: Manifest::pass_sizes");
        assert_eq!(final_target, (ow as u32, oh as u32));

        let target = Target::new(&m, ow, oh, [51, 102, 153, 255]);
        let mut pipeline = Pipeline::new(&m.device, ShaderChoice::Package(package)).unwrap();
        assert_eq!(pipeline.pass_sizes(), vec![(0, 0); expected.len()]);
        m.run(|cmd| pipeline.render(cmd, &target.texture, &frame, w, h, w, (0, 0, ow, oh), (ow as u32, oh as u32)));
        assert_eq!(pipeline.pass_sizes(), expected, "{name}: framebuffer sizes");

        // non-trivial: many distinct colors and the bars are distinguishable (left vs right half)
        let px = target.read();
        let distinct: std::collections::HashSet<[u8; 3]> = px.iter().map(|p| [p[0], p[1], p[2]]).collect();
        assert!(distinct.len() > 100, "{name}: only {} colors", distinct.len());
        let avg = |x0: i32, x1: i32, y0: i32, y1: i32| {
            let mut s = [0u64; 3];
            let mut n = 0;
            for y in y0..y1 {
                for x in x0..x1 {
                    let p = px[(y * ow + x) as usize];
                    for c in 0..3 {
                        s[c] += p[c] as u64;
                    }
                    n += 1;
                }
            }
            s.map(|v| v / n)
        };
        // top-left bar is white, the 8th bar (top-right) is black
        let white = avg(ow / 32, ow / 16 + ow / 32, oh / 8, oh / 4);
        let black = avg(ow - ow / 16 - ow / 32, ow - ow / 32, oh / 8, oh / 4);
        eprintln!("{name}: white bar avg {white:?}, black bar avg {black:?}");
        assert!(white.iter().sum::<u64>() > black.iter().sum::<u64>() + 150, "{name}");

        // resizing the input re-sizes the passes
        let small = test_frame(128, 112, 128);
        m.run(|cmd| pipeline.render(cmd, &target.texture, &small, 128, 112, 128, (0, 0, ow, oh), (ow as u32, oh as u32)));
        let package = ShaderPackage::builtin(name).unwrap();
        let (computed, _) = package.manifest.pass_sizes((128, 112), (ow as u32, oh as u32), (ow as u32, oh as u32));
        assert_eq!(pipeline.pass_sizes(), computed, "{name}: after input resize");
    }
}

#[test]
fn render_centers_image_like_ruby() {
    let Some(m) = metal_or_skip("render_centers_image_like_ruby") else { return };
    let (w, h) = (4u32, 4u32);
    let frame = vec![0xff0000u32; 16];
    let target = Target::new(&m, 20, 12, [51, 102, 153, 255]);
    let mut p = Pipeline::new(&m.device, ShaderChoice::None).unwrap();
    // output area = whole 20x12 target, image 8x8 centered -> x 6..14, y 2..10, rest black
    m.run(|cmd| p.render(cmd, &target.texture, &frame, w, h, w, (0, 0, 20, 12), (8, 8)));
    let px = target.read();
    for y in 0..12 {
        for x in 0..20 {
            let c = px[y * 20 + x];
            let inside = (6..14).contains(&x) && (2..10).contains(&y);
            let expect = if inside { [255, 0, 0] } else { [0, 0, 0] };
            assert_eq!([c[0], c[1], c[2]], expect, "({x},{y})");
        }
    }
}

#[test]
fn history_and_multiple_frames_per_command_buffer() {
    let Some(m) = metal_or_skip("history_and_multiple_frames_per_command_buffer") else { return };
    let mut p = Pipeline::new(&m.device, choice("LCD-cgwg")).unwrap();
    assert_eq!(p.history_len(), 8);
    // Frames encoded back to back in one command buffer must each see their own upload.
    let target = Target::new(&m, 32, 32, [0, 0, 0, 255]);
    let frames: Vec<Vec<u32>> = (0..10).map(|k| vec![if k % 2 == 0 { 0x123456 } else { 0x654321 }; 64]).collect();
    m.run(|cmd| {
        for f in &frames {
            p.render(cmd, &target.texture, f, 8, 8, 8, (0, 0, 32, 32), (32, 32));
        }
    });
    let a = target.read();
    // same 10 frames, one command buffer each
    let mut q = Pipeline::new(&m.device, choice("LCD-cgwg")).unwrap();
    let target2 = Target::new(&m, 32, 32, [0, 0, 0, 255]);
    for f in &frames {
        m.run(|cmd| q.render(cmd, &target2.texture, f, 8, 8, 8, (0, 0, 32, 32), (32, 32)));
    }
    assert_eq!(a, target2.read());
}

#[test]
fn pipeline_is_send() {
    fn assert_send<T: Send>() {}
    assert_send::<Pipeline>();
}

#[test]
fn bgra8_srgb_target_is_supported() {
    let Some(m) = metal_or_skip("bgra8_srgb_target_is_supported") else { return };
    let target = Target::with_format(&m, 8, 8, [0, 0, 0, 255], objc2_metal::MTLPixelFormat::BGRA8Unorm_sRGB);
    let mut p = Pipeline::new(&m.device, ShaderChoice::None).unwrap();
    let frame = vec![0xffffffu32; 16];
    m.run(|cmd| p.render(cmd, &target.texture, &frame, 4, 4, 4, (0, 0, 8, 8), (8, 8)));
    assert!(target.read().iter().all(|p| *p == [255, 255, 255, 255]));
}
