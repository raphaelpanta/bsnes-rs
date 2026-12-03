//! `.shader` packages: a directory with `manifest.bml`, GLSL sources and optional PNG pixmaps.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::Path;

use crate::manifest::Manifest;

mod library {
    include!(concat!(env!("OUT_DIR"), "/library.rs"));
}

/// `(relative path, bytes)` of one bundled package file.
pub type LibraryFile = (&'static str, &'static [u8]);

/// The bundled shader packages (16 of bsnes's 18 plus the presets added by this port): `(package name without ".shader", [(relative path, bytes)])`.
pub fn builtin_library() -> &'static [(&'static str, &'static [LibraryFile])] {
    library::LIBRARY
}

/// A loaded shader package (manifest parsed, referenced files held in memory).
#[derive(Clone, Debug)]
pub struct ShaderPackage {
    /// Display name: the directory name without the `.shader` extension (e.g. "CRT-Royale").
    pub name: String,
    pub manifest: Manifest,
    /// Package files keyed by path relative to the package root ('/' separators).
    pub files: BTreeMap<String, Cow<'static, [u8]>>,
}

/// A decoded pixmap in nall `image` default layout (32-bit 0xAARRGGBB, top row first).
#[derive(Clone, Debug)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u32>,
}

impl ShaderPackage {
    /// Load a package from a directory (`Foo.shader/`) on disk. Reads `manifest.bml` and every
    /// file the manifest references (vertex/geometry/fragment sources, pixmaps). Referenced
    /// files that do not exist are skipped, as in ruby (built-in shader / no pixmap is used).
    pub fn load_dir(path: &Path) -> Result<ShaderPackage, String> {
        let manifest_path = path.join("manifest.bml");
        let text = std::fs::read(&manifest_path)
            .map_err(|e| format!("{}: {}", manifest_path.display(), e))?;
        let manifest = Manifest::parse(&String::from_utf8_lossy(&text));
        let mut files = BTreeMap::new();
        files.insert("manifest.bml".to_string(), Cow::Owned(text));
        for name in referenced_files(&manifest) {
            let file = path.join(&name);
            if file.is_file() {
                if let Ok(bytes) = std::fs::read(&file) {
                    files.insert(name, Cow::Owned(bytes));
                }
            }
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let name = name.strip_suffix(".shader").unwrap_or(&name).to_string();
        Ok(ShaderPackage { name, manifest, files })
    }

    /// One of the bundled packages, by name (with or without the `.shader` suffix).
    pub fn builtin(name: &str) -> Option<ShaderPackage> {
        let name = name.strip_suffix(".shader").unwrap_or(name);
        let (pkg_name, entries) = builtin_library().iter().find(|(n, _)| *n == name)?;
        let files: BTreeMap<String, Cow<'static, [u8]>> =
            entries.iter().map(|(p, b)| (p.to_string(), Cow::Borrowed(*b))).collect();
        let manifest = Manifest::parse(&String::from_utf8_lossy(files.get("manifest.bml")?));
        Some(ShaderPackage { name: pkg_name.to_string(), manifest, files })
    }

    /// Names of the bundled packages (sorted case-insensitively).
    pub fn builtin_names() -> Vec<&'static str> {
        builtin_library().iter().map(|(n, _)| *n).collect()
    }

    /// A package file's bytes (`file::exists({pathname, name})` + `file::read`). Empty names
    /// (attribute absent in the manifest) never exist.
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        if name.is_empty() {
            return None;
        }
        let key = name.trim_start_matches("./");
        self.files.get(key).map(|c| c.as_ref())
    }

    /// Shader source text for a manifest-referenced file, with `#in` settings applied.
    pub fn source(&self, name: &str) -> Option<String> {
        self.file(name).map(|b| self.manifest.preprocess(&String::from_utf8_lossy(b)))
    }

    /// Decode a pixmap file (PNG). Returns None if missing or undecodable (ruby: `if(!image) continue`).
    pub fn image(&self, name: &str) -> Option<Image> {
        decode_png(self.file(name)?)
    }
}

fn referenced_files(m: &Manifest) -> Vec<String> {
    let mut out = Vec::new();
    for p in &m.programs {
        for f in [&p.vertex, &p.geometry, &p.fragment] {
            if !f.is_empty() {
                out.push(f.clone());
            }
        }
        for px in &p.pixmaps {
            if !px.file.is_empty() {
                out.push(px.file.clone());
            }
        }
    }
    out
}

/// Decode a PNG into 0xAARRGGBB (nall `image::transform()` default format).
pub fn decode_png(bytes: &[u8]) -> Option<Image> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0u8; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    let (w, h) = (info.width, info.height);
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return None,
    };
    let mut pixels = Vec::with_capacity((w * h) as usize);
    for y in 0..h as usize {
        let row = &buf[y * info.line_size..];
        for x in 0..w as usize {
            let px = &row[x * channels..x * channels + channels];
            let (r, g, b, a) = match channels {
                1 => (px[0], px[0], px[0], 255),
                2 => (px[0], px[0], px[0], px[1]),
                3 => (px[0], px[1], px[2], 255),
                _ => (px[0], px[1], px[2], px[3]),
            };
            pixels.push((a as u32) << 24 | (r as u32) << 16 | (g as u32) << 8 | b as u32);
        }
    }
    Some(Image { width: w, height: h, pixels })
}
