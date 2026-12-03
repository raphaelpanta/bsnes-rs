//! `.shader` package manifest model (ruby/video/opengl: main.hpp `setShader`, program.hpp `bind`,
//! utility.hpp `glr*` helpers). Pure data: no GL calls here, so it is unit-testable.

use crate::bml;

/// GL enum values (kept as raw `u32` so they can be handed straight to `glow`).
pub mod gl {
    pub const NEAREST: u32 = 0x2600;
    pub const LINEAR: u32 = 0x2601;
    pub const CLAMP_TO_BORDER: u32 = 0x812D;
    pub const CLAMP_TO_EDGE: u32 = 0x812F;
    pub const REPEAT: u32 = 0x2901;
    pub const R32I: u32 = 0x8235;
    pub const R32UI: u32 = 0x8236;
    pub const RGBA8: u32 = 0x8058;
    pub const RGB10_A2: u32 = 0x8059;
    pub const RGBA12: u32 = 0x805A;
    pub const RGBA16: u32 = 0x805B;
    pub const RGBA16F: u32 = 0x881A;
    pub const RGBA32F: u32 = 0x8814;
}

/// `glrFormat`: unknown names (e.g. CRT-Glow's `srgb8`) fall back to `GL_RGBA8`, exactly as ruby.
pub fn glr_format(format: &str) -> u32 {
    match format {
        "r32i" => gl::R32I,
        "r32ui" => gl::R32UI,
        "rgba8" => gl::RGBA8,
        "rgb10a2" => gl::RGB10_A2,
        "rgba12" => gl::RGBA12,
        "rgba16" => gl::RGBA16,
        "rgba16f" => gl::RGBA16F,
        "rgba32f" => gl::RGBA32F,
        _ => gl::RGBA8,
    }
}

/// `glrFilter`: default `GL_LINEAR`.
pub fn glr_filter(filter: &str) -> u32 {
    match filter {
        "nearest" => gl::NEAREST,
        _ => gl::LINEAR,
    }
}

/// `glrWrap`: default `GL_CLAMP_TO_BORDER`.
pub fn glr_wrap(wrap: &str) -> u32 {
    match wrap {
        "edge" => gl::CLAMP_TO_EDGE,
        "repeat" => gl::REPEAT,
        _ => gl::CLAMP_TO_BORDER,
    }
}

/// `glrModulo`: 0 -> 300 (divisible by 2, 3, 4, 5, 6, 10, 12, 15, 20, 25, 30, 50, 60, 100, 150).
pub fn glr_modulo(modulo: u32) -> u32 {
    if modulo != 0 {
        modulo
    } else {
        300
    }
}

/// nall `toNatural`: 0b/0o/0x/%/$ prefixes, stops at the first invalid digit ("320 px" -> 320).
pub fn natural(s: &str) -> u64 {
    let b = s.as_bytes();
    let (digits, radix) = match b {
        [b'0', b'b' | b'B', ..] => (&s[2..], 2),
        [b'0', b'o' | b'O', ..] => (&s[2..], 8),
        [b'0', b'x' | b'X', ..] => (&s[2..], 16),
        [b'%', ..] => (&s[1..], 2),
        [b'$', ..] => (&s[1..], 16),
        _ => (s, 10),
    };
    let mut value: u64 = 0;
    for c in digits.chars() {
        if c == '\'' {
            continue;
        }
        match c.to_digit(radix) {
            Some(d) => value = value.wrapping_mul(radix as u64).wrapping_add(d as u64),
            None => break,
        }
    }
    value
}

/// nall `toInteger` ("270.0" -> 270).
pub fn integer(s: &str) -> i64 {
    if let Some(r) = s.strip_prefix('+') {
        natural(r) as i64
    } else if let Some(r) = s.strip_prefix('-') {
        (natural(r) as i64).wrapping_neg()
    } else {
        natural(s) as i64
    }
}

/// C `atof` (as used by nall `toReal`): parses the longest numeric prefix, 0.0 if none.
pub fn atof(s: &str) -> f64 {
    let s = s.trim_start();
    let b = s.as_bytes();
    let mut end = 0;
    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    let mut digits = 0;
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
        digits += 1;
    }
    if end < b.len() && b[end] == b'.' {
        end += 1;
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return 0.0;
    }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut e = end + 1;
        if e < b.len() && (b[e] == b'+' || b[e] == b'-') {
            e += 1;
        }
        let start = e;
        while e < b.len() && b[e].is_ascii_digit() {
            e += 1;
        }
        if e > start {
            end = e;
        }
    }
    s[..end].parse().unwrap_or(0.0)
}

/// One dimension of a pass/output size rule (`absoluteWidth`/`relativeWidth` in ruby).
///
/// ruby keeps both fields; `relative != 0` wins, else `absolute != 0`, else the output size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scale {
    pub absolute: u32,
    pub relative: f64,
}

impl Scale {
    /// Parse a manifest `width:`/`height:` value: `"N%"` is relative to the pass's source
    /// (`sources[0]`), anything else is `natural()` (absolute pixels; `"320 px"` -> 320, `""` -> 0).
    pub fn parse(text: &str) -> Scale {
        if let Some(t) = text.strip_suffix('%') {
            Scale { absolute: 0, relative: atof(t) / 100.0 }
        } else {
            Scale { absolute: natural(text) as u32, relative: 0.0 }
        }
    }

    /// `targetWidth = absolute ? absolute : outputWidth; if(relative) targetWidth = source * relative;`
    /// (double -> uint truncation, as in C++).
    pub fn resolve(&self, source: u32, output: u32) -> u32 {
        let mut target = if self.absolute != 0 { self.absolute } else { output };
        if self.relative != 0.0 {
            target = (source as f64 * self.relative) as u32;
        }
        target
    }
}

/// `pixmap: file` leaf of a program, with optional per-pixmap overrides.
#[derive(Clone, Debug, PartialEq)]
pub struct PixmapDesc {
    pub file: String,
    pub format: Option<u32>,
    pub filter: Option<u32>,
    pub wrap: Option<u32>,
}

/// A `program` node (one render pass).
#[derive(Clone, Debug, PartialEq)]
pub struct ProgramDesc {
    pub filter: u32,
    pub wrap: u32,
    pub modulo: u32,
    pub width: Scale,
    pub height: Scale,
    pub format: u32,
    /// File names as written in the manifest (empty string = not given -> built-in shader).
    pub vertex: String,
    pub geometry: String,
    pub fragment: String,
    pub pixmaps: Vec<PixmapDesc>,
}

impl ProgramDesc {
    fn bind(node: &bml::Node) -> ProgramDesc {
        ProgramDesc {
            filter: glr_filter(&node.at("filter")),
            wrap: glr_wrap(&node.at("wrap")),
            modulo: glr_modulo(integer(&node.at("modulo")) as u32),
            width: Scale::parse(&node.at("width")),
            height: Scale::parse(&node.at("height")),
            format: glr_format(&node.at("format")),
            vertex: node.at("vertex"),
            geometry: node.at("geometry"),
            fragment: node.at("fragment"),
            pixmaps: node
                .find("pixmap")
                .map(|leaf| PixmapDesc {
                    file: leaf.text(),
                    format: leaf.get("format").map(|n| glr_format(&n.text())),
                    filter: leaf.get("filter").map(|n| glr_filter(&n.text())),
                    wrap: leaf.get("wrap").map(|n| glr_wrap(&n.text())),
                })
                .collect(),
        }
    }
}

/// Parsed `manifest.bml`.
#[derive(Clone, Debug, PartialEq)]
pub struct Manifest {
    /// `settings` children, sorted by name with first-wins de-duplication (ruby uses `set<Setting>`).
    pub settings: Vec<(String, String)>,
    /// `input/history` (number of previous frames kept).
    pub history: u32,
    /// `input/format`, `input/filter`, `input/wrap` (defaults: rgba8 / linear / border).
    pub input_format: u32,
    pub input_filter: u32,
    pub input_wrap: u32,
    /// `output/width`, `output/height`. (`output/filter` is NOT read by ruby: the final pass
    /// samples with the last program's filter.)
    pub output_width: Scale,
    pub output_height: Scale,
    pub programs: Vec<ProgramDesc>,
}

impl Default for Manifest {
    /// The built-in "Blur" configuration (no programs, linear filtering).
    fn default() -> Self {
        Manifest {
            settings: Vec::new(),
            history: 0,
            input_format: gl::RGBA8,
            input_filter: gl::LINEAR,
            input_wrap: gl::CLAMP_TO_BORDER,
            output_width: Scale::default(),
            output_height: Scale::default(),
            programs: Vec::new(),
        }
    }
}

impl Manifest {
    /// Port of the manifest half of `OpenGL::setShader`.
    pub fn parse(text: &str) -> Manifest {
        let document = bml::unserialize(text);
        let mut m = Manifest::default();

        let mut settings: std::collections::BTreeMap<String, String> = Default::default();
        for section in document.find("settings") {
            for node in &section.children {
                settings.entry(node.name.clone()).or_insert_with(|| node.text());
            }
        }
        m.settings = settings.into_iter().collect();

        for section in document.find("input") {
            for node in &section.children {
                match node.name.as_str() {
                    "history" => m.history = natural(&node.text()) as u32,
                    "format" => m.input_format = glr_format(&node.text()),
                    "filter" => m.input_filter = glr_filter(&node.text()),
                    "wrap" => m.input_wrap = glr_wrap(&node.text()),
                    _ => {}
                }
            }
        }

        for section in document.find("output") {
            for node in &section.children {
                match node.name.as_str() {
                    "width" => m.output_width = Scale::parse(&node.text()),
                    "height" => m.output_height = Scale::parse(&node.text()),
                    _ => {}
                }
            }
        }

        m.programs = document.find("program").map(ProgramDesc::bind).collect();
        m
    }

    pub fn setting(&self, name: &str) -> Option<&str> {
        self.settings.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str())
    }

    /// `OpenGLProgram::parse`: apply manifest settings to `#in name` lines of a shader source.
    /// Defined settings become `#define name value`; undefined ones become an empty line.
    pub fn preprocess(&self, source: &str) -> String {
        let lines: Vec<String> = source
            .split('\n')
            .map(|line| {
                let mut s = line;
                if let Some(position) = s.find("//") {
                    s = &s[..position];
                }
                let s = bml::strip(s);
                if s.len() > 4 && s.starts_with("#in ") {
                    let name = bml::strip(&s[4..]);
                    match self.settings.iter().find(|(n, _)| n == name) {
                        Some((n, v)) => format!("#define {} {}", n, v),
                        None => String::new(),
                    }
                } else {
                    line.to_string()
                }
            })
            .collect();
        lines.join("\n")
    }

    /// Size of every pass's render target for a given input frame and output size, following
    /// `OpenGL::output()`: each pass resolves its `width`/`height` against the previous pass's
    /// size (`sources[0]`) and the output size. Returns `(passes, final_target)` where
    /// `final_target` is the final-pass `targetSize` given the frontend's requested `target`
    /// (cgl overwrites `absoluteWidth/Height` with it every frame; manifest `output` `%` rules
    /// still override).
    pub fn pass_sizes(
        &self,
        input: (u32, u32),
        output: (u32, u32),
        target: (u32, u32),
    ) -> (Vec<(u32, u32)>, (u32, u32)) {
        let mut source = input;
        let mut sizes = Vec::with_capacity(self.programs.len());
        for p in &self.programs {
            let size = (p.width.resolve(source.0, output.0), p.height.resolve(source.1, output.1));
            sizes.push(size);
            source = size;
        }
        let fw = Scale { absolute: target.0, relative: self.output_width.relative };
        let fh = Scale { absolute: target.1, relative: self.output_height.relative };
        (sizes, (fw.resolve(source.0, output.0), fh.resolve(source.1, output.1)))
    }
}
