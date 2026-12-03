//! Deterministic SNES-like input frames and the reference-image cases shared by the
//! reference generator (run once against the old OpenGL pipeline) and the Metal tests.
#![allow(dead_code)]

use std::path::PathBuf;

/// SNES-like test frame: color bars + gradient + checker, 0x00RRGGBB, with row padding
/// (0xdeadbeef in the padding). `k` animates the frame (bars/gradient shift 2k px, checker k px).
pub fn test_frame_k(w: u32, h: u32, pitch: u32, k: u32) -> Vec<u32> {
    let bars = [0xffffff, 0xffff00, 0x00ffff, 0x00ff00, 0xff00ff, 0xff0000, 0x0000ff, 0x000000];
    let mut v = vec![0xdeadbeefu32; (pitch * h) as usize];
    for y in 0..h {
        for x in 0..w {
            let xs = (x + 2 * k) % w;
            let c = if y < h / 2 {
                bars[(xs * 8 / w) as usize]
            } else if y < h * 3 / 4 {
                let g = xs * 255 / w.max(1);
                g << 16 | g << 8 | g
            } else if ((x + k) / 4 + y / 4).is_multiple_of(2) {
                0xf0f0f0
            } else {
                0x101010
            };
            v[(y * pitch + x) as usize] = c;
        }
    }
    v
}

/// The original (k = 0) test frame.
pub fn test_frame(w: u32, h: u32, pitch: u32) -> Vec<u32> {
    test_frame_k(w, h, pitch, 0)
}

pub const FRAME_W: u32 = 256;
pub const FRAME_H: u32 = 224;
pub const FRAME_PITCH: u32 = 320;

/// One reference case: render frames 0..=max(saved) of `test_frame_k` through `choice`
/// into an output area of `output` (whole target) with the image `image` centered in it,
/// and save the frames listed in `saved`.
pub struct Case {
    /// "None", "Blur" or a bundled package name.
    pub choice: &'static str,
    pub output: (u32, u32),
    pub image: (u32, u32),
    pub saved: &'static [u32],
    pub tag: &'static str,
}

pub fn cases(package_names: &[&'static str]) -> Vec<Case> {
    let mut v = vec![
        Case { choice: "None", output: (512, 448), image: (512, 448), saved: &[0], tag: "" },
        Case { choice: "Blur", output: (512, 448), image: (512, 448), saved: &[0], tag: "" },
        // ruby centering: image smaller than (and odd offset inside) the output area
        Case { choice: "None", output: (601, 480), image: (512, 448), saved: &[0], tag: "-centered" },
        Case { choice: "Blur", output: (601, 480), image: (384, 336), saved: &[0], tag: "-centered" },
    ];
    for &name in package_names {
        // LCD-cgwg keeps 8 history frames: before frame 8 it samples never-uploaded (incomplete)
        // textures, whose result is driver-defined; compare once the history is full.
        let saved: &'static [u32] = if name == "LCD-cgwg" { &[8, 9, 10, 11] } else { &[0, 1, 2, 3] };
        v.push(Case { choice: name, output: (512, 448), image: (512, 448), saved, tag: "" });
    }
    v
}

pub fn reference_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("reference")
}

pub fn reference_path(case: &Case, frame: u32) -> PathBuf {
    reference_dir().join(format!("{}{}-f{}.png", case.choice, case.tag, frame))
}

/// Write top-down RGB rows as an 8-bit RGB PNG.
pub fn write_png(path: &std::path::Path, w: u32, h: u32, rgb: &[u8]) {
    let file = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::High);
    let mut writer = enc.write_header().unwrap();
    writer.write_image_data(rgb).unwrap();
}

/// Read an 8-bit RGB PNG written by `write_png`: (w, h, rgb rows top-down).
pub fn read_png(path: &std::path::Path) -> (u32, u32, Vec<u8>) {
    let bytes = std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let decoder = png::Decoder::new(std::io::Cursor::new(&bytes[..]));
    let mut reader = decoder.read_info().unwrap();
    let mut buf = vec![0u8; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut buf).unwrap();
    assert_eq!(info.color_type, png::ColorType::Rgb);
    buf.truncate((info.width * info.height * 3) as usize);
    (info.width, info.height, buf)
}
