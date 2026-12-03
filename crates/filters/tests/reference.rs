//! Bit-exactness against the original bsnes C++ filters.
//!
//! `fixtures/reference_hashes.txt` is the output of `harness/harness.cpp` (original bsnes filter
//! sources compiled with Apple clang, default flags, arm64). Each line: `filter frame WxH fnv64`.
//! The frames/palette/hash below mirror the harness exactly.

use filters::{render_with, Filter, FilterState};

const IN_PITCH: usize = 520;

struct Frame {
    w: u32,
    h: u32,
    gradient: bool,
    seed: u32,
}

const FRAMES: [Frame; 7] = [
    Frame { w: 256, h: 239, gradient: false, seed: 1 },
    Frame { w: 256, h: 224, gradient: false, seed: 2 },
    Frame { w: 256, h: 224, gradient: true, seed: 0 },
    Frame { w: 512, h: 224, gradient: false, seed: 3 },
    Frame { w: 256, h: 448, gradient: false, seed: 4 },
    Frame { w: 512, h: 448, gradient: false, seed: 5 },
    Frame { w: 512, h: 448, gradient: true, seed: 0 },
];

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
}

fn make_frame(f: &Frame) -> Vec<u16> {
    let (w, h) = (f.w as usize, f.h as usize);
    let mut v = vec![0u16; IN_PITCH * h];
    let mut rng = Rng(if f.seed != 0 { f.seed.wrapping_mul(0x9E3779B9) } else { 0x12345678 });
    let mut pal = [0u16; 8];
    for p in pal.iter_mut() {
        *p = (rng.next() & 0x7fff) as u16;
    }
    for y in 0..h {
        for x in 0..IN_PITCH {
            let r = rng.next();
            let c: u16 = if x >= w {
                (r & 0x7fff) as u16
            } else if f.gradient {
                let rr = x * 31 / (w - 1);
                let gg = y * 31 / (h - 1);
                let bb = (x + y) * 31 / (w + h - 2);
                let mut c = (rr | gg << 5 | bb << 10) as u16;
                if (r >> 20) % 16 == 0 {
                    c ^= 1 << ((r >> 8) % 15);
                }
                c
            } else {
                match (r >> 8) % 5 {
                    0 => (r & 0x7fff) as u16,
                    1 => if x > 0 { v[y * IN_PITCH + x - 1] } else { pal[((r >> 16) & 7) as usize] },
                    2 => if y > 0 { v[(y - 1) * IN_PITCH + x] } else { pal[((r >> 16) & 7) as usize] },
                    _ => pal[((r >> 16) & 7) as usize],
                }
            };
            v[y * IN_PITCH + x] = c;
        }
    }
    v
}

fn test_palette() -> Vec<u32> {
    (0..32768u32).map(|i| (i.wrapping_mul(2654435761) ^ (i << 7)) & 0xffffff).collect()
}

fn fnv(d: &[u32]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &v in d {
        for b in 0..4 {
            h ^= ((v >> (b * 8)) & 0xff) as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    }
    h
}

/// Renders every (filter, frame) pair in harness order and returns `(filter, frame, w, h, hash)`.
fn run_all() -> Vec<(usize, usize, u32, u32, u64)> {
    let palette = test_palette();
    let inputs: Vec<Vec<u16>> = FRAMES.iter().map(make_frame).collect();
    let mut state = FilterState::new();
    let mut res = vec![];
    for (fi, &filter) in Filter::ALL.iter().enumerate() {
        for (ni, fr) in FRAMES.iter().enumerate() {
            if filter.select(fr.w, fr.h, 1) != filter {
                continue;
            }
            let (ow, oh) = filter.size(fr.w, fr.h);
            let outpitch = ow as usize + 3;
            let mut out = vec![0xdeadbeefu32; outpitch * oh as usize];
            render_with(
                &mut state, filter, &palette, &mut out, outpitch, &inputs[ni], IN_PITCH, fr.w, fr.h,
            );
            if let Ok(dir) = std::env::var("FILTERS_DUMP_DIR") {
                let bytes: Vec<u8> = out.iter().flat_map(|v| v.to_le_bytes()).collect();
                std::fs::write(format!("{dir}/f{fi:02}_n{ni}.bin"), bytes).unwrap();
            }
            res.push((fi, ni, ow, oh, fnv(&out)));
        }
    }
    res
}

#[test]
fn bit_exact_against_bsnes_cpp() {
    let fixture = include_str!("fixtures/reference_hashes.txt");
    let expected: Vec<(usize, usize, String, u64)> = fixture
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let p: Vec<&str> = l.split_whitespace().collect();
            (p[0].parse().unwrap(), p[1].parse().unwrap(), p[2].to_string(), u64::from_str_radix(p[3], 16).unwrap())
        })
        .collect();
    let got = run_all();
    assert_eq!(got.len(), expected.len(), "different number of (filter, frame) cases");
    let mut failures = vec![];
    for ((fi, ni, ow, oh, h), (efi, eni, esize, eh)) in got.iter().zip(&expected) {
        assert_eq!((*fi, *ni), (*efi, *eni));
        assert_eq!(format!("{ow}x{oh}"), *esize, "size mismatch for {:?}", Filter::ALL[*fi]);
        if h != eh {
            failures.push(format!("{} frame {ni}: got {h:016x} expected {eh:016x}", Filter::ALL[*fi].name()));
        }
    }
    assert!(failures.is_empty(), "mismatches:\n{}", failures.join("\n"));
}

#[test]
fn select_limits() {
    use Filter::*;
    for f in Filter::ALL {
        assert_eq!(f.select(256, 224, 2), None, "hd scale != 1 disables {f:?}");
        assert_eq!(f.select(256, 224, 1), f);
    }
    for f in [ScanlinesLight, ScanlinesDark, ScanlinesBlack] {
        assert_eq!(f.select(512, 240, 1), f);
        assert_eq!(f.select(512, 241, 1), None);
        assert_eq!(f.select(513, 240, 1), None);
        assert_eq!(f.select(256, 448, 1), None);
    }
    for f in [Pixellate2x, NtscRf, NtscComposite, NtscSvideo, NtscRgb] {
        assert_eq!(f.select(512, 480, 1), f);
        assert_eq!(f.select(512, 481, 1), None);
        assert_eq!(f.select(513, 224, 1), None);
    }
    for f in [Scale2x, Sai2x, Super2xSai, SuperEagle, Lq2x, Hq2x] {
        assert_eq!(f.select(256, 240, 1), f);
        assert_eq!(f.select(257, 240, 1), None);
        assert_eq!(f.select(256, 241, 1), None);
        assert_eq!(f.select(512, 224, 1), None);
    }
    assert_eq!(None.select(1024, 1024, 1), None);
    assert_eq!(None.select(256, 224, 4), None);
}

#[test]
fn sizes_and_names() {
    use Filter::*;
    assert_eq!(None.size(256, 224), (256, 224));
    assert_eq!(ScanlinesLight.size(256, 224), (256, 448));
    assert_eq!(ScanlinesBlack.size(512, 239), (512, 478));
    assert_eq!(Pixellate2x.size(256, 224), (512, 448));
    assert_eq!(Pixellate2x.size(512, 224), (512, 448));
    assert_eq!(Pixellate2x.size(256, 448), (512, 448));
    assert_eq!(Pixellate2x.size(512, 448), (512, 448));
    for f in [Scale2x, Sai2x, Super2xSai, SuperEagle, Lq2x, Hq2x] {
        assert_eq!(f.size(256, 224), (512, 448));
    }
    for f in [NtscRf, NtscComposite, NtscSvideo, NtscRgb] {
        assert_eq!(f.size(256, 224), (602, 224));
        assert_eq!(f.size(512, 448), (602, 448));
    }
    let names: Vec<&str> = Filter::ALL.iter().map(|f| f.name()).collect();
    assert_eq!(
        names,
        [
            "None", "Scanlines (66%)", "Scanlines (33%)", "Scanlines (0%)", "Pixellate2x", "Scale2x",
            "2xSaI", "Super 2xSaI", "Super Eagle", "LQ2x", "HQ2x", "NTSC (RF)", "NTSC (Composite)",
            "NTSC (S-Video)", "NTSC (RGB)"
        ]
    );
    for f in Filter::ALL {
        assert_eq!(Filter::from_name(f.name()), Some(f));
    }
}
