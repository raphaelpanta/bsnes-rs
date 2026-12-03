//! Video. Port of target-bsnes `program/video.cpp` (palette), `program/viewport.cpp`
//! (frame assembly, overscan, filters, dimming, snow, viewport size) and `program/filter.cpp`.

use crate::settings::{Output, Settings};
use crate::snow::{SNOW_DATA, SNOW_VEL_DIST};

pub struct Palette {
    pub colors: Vec<u32>,
    pub dimmed: Vec<u32>,
}

impl Palette {
    /// Program::updateVideoPalette (luminance/saturation/gamma in percent)
    pub fn new(luminance: u32, saturation: u32, gamma: u32) -> Palette {
        let luminance = luminance as f64 / 100.0;
        let saturation = saturation as f64 / 100.0;
        let gamma = gamma as f64 / 100.0;
        let uclamp = |v: f64| -> u32 { v.clamp(0.0, 65535.0) as u32 };
        let mut colors = vec![0u32; 32768];
        let mut dimmed = vec![0u32; 32768];
        for color in 0..32768usize {
            let mut r = ((color >> 10) & 31) as u32;
            let mut g = ((color >> 5) & 31) as u32;
            let mut b = (color & 31) as u32;
            r = r << 3 | r >> 2;
            r = r << 8 | r;
            g = g << 3 | g >> 2;
            g = g << 8 | g;
            b = b << 3 | b >> 2;
            b = b << 8 | b;
            if saturation != 1.0 {
                let grayscale = uclamp(((r + g + b) / 3) as f64) as f64;
                let inverse = (1.0 - saturation).max(0.0);
                r = uclamp(r as f64 * saturation + grayscale * inverse);
                g = uclamp(g as f64 * saturation + grayscale * inverse);
                b = uclamp(b as f64 * saturation + grayscale * inverse);
            }
            if gamma != 1.0 {
                let reciprocal = 1.0 / 32767.0;
                let f = |v: u32| if v > 32767 { v } else { (32767.0 * (v as f64 * reciprocal).powf(gamma)) as u32 };
                r = f(r);
                g = f(g);
                b = f(b);
            }
            if luminance != 1.0 {
                r = uclamp(r as f64 * luminance);
                g = uclamp(g as f64 * luminance);
                b = uclamp(b as f64 * luminance);
            }
            colors[color] = (r >> 8) << 16 | (g >> 8) << 8 | (b >> 8);
            r >>= 1;
            g >>= 1;
            b >>= 1;
            dimmed[color] = (r >> 8) << 16 | (g >> 8) << 8 | (b >> 8);
        }
        Palette { colors, dimmed }
    }
}

/// A frame ready for presentation (0x00RRGGBB pixels).
#[derive(Default)]
pub struct VideoFrame {
    pub pixels: Vec<u32>,
    pub width: u32,
    pub height: u32,
}

pub struct Video {
    pub palette: Palette,
    palette_key: (u32, u32, u32),
    pub frame: VideoFrame,
    filter_state: filters::FilterState,
    snow_data: [u16; 800],
    snow_vel: [u8; 800],
    snow_mover: u32,
    snow_timer: u32,
    num_snow: u32,
}

impl Video {
    pub fn new(settings: &Settings) -> Video {
        let v = &settings.video;
        Video {
            palette: Palette::new(v.luminance, v.saturation, v.gamma),
            palette_key: (v.luminance, v.saturation, v.gamma),
            frame: VideoFrame::default(),
            filter_state: filters::FilterState::default(),
            snow_data: SNOW_DATA,
            snow_vel: SNOW_VEL_DIST,
            snow_mover: 0,
            snow_timer: 18,
            num_snow: 0,
        }
    }

    pub fn update_palette(&mut self, settings: &Settings) {
        let v = &settings.video;
        let key = (v.luminance, v.saturation, v.gamma);
        if key != self.palette_key {
            self.palette = Palette::new(v.luminance, v.saturation, v.gamma);
            self.palette_key = key;
        }
    }

    /// Program::videoFrame / viewportRefresh: build the presented frame from the PPU output.
    /// `dimmed`: idle dimming; `snow`: draw the idle snow effect.
    pub fn refresh(&mut self, session: Option<&crate::program::Session>, settings: &Settings, dimmed: bool, snow: bool) {
        self.update_palette(settings);
        static NULL: [u16; 512 * 240] = [0; 512 * 240];
        let (data, pitch, width, height, scale): (&[u16], usize, usize, usize, usize) = match session.and_then(|s| s.screenshot.as_ref().map(|x| (x, s.screenshot_scale))) {
            Some(((buf, pitch, w, h), scale)) => (&buf[..], *pitch, *w, *h, scale),
            None => (&NULL[..], 512, 256, 240, 1),
        };
        let mut offset = 0;
        let mut height = height;
        if !settings.video.overscan {
            let multiplier = (height / 240).max(1);
            offset = 8 * multiplier * pitch;
            height -= 16 * multiplier;
        }
        let input = &data[offset.min(data.len())..];

        let chosen = filters::Filter::from_name(&settings.video.filter).unwrap_or(filters::Filter::None);
        let filter = chosen.select(width as u32, height as u32, scale as u32);
        let (fw, fh) = filter.size(width as u32, height as u32);
        self.frame.width = fw;
        self.frame.height = fh;
        self.frame.pixels.resize((fw * fh) as usize, 0);
        let palette = if dimmed { &self.palette.dimmed } else { &self.palette.colors };
        if scale > 1 {
            // HD mode 7 frames are 0RGB-encoded 15-bit too; no software filter (bsnes filterSelect)
            let fw = fw as usize;
            for (y, row) in self.frame.pixels.chunks_exact_mut(fw).take(fh as usize).enumerate() {
                // a short input reads as colour 0, as before
                let start = (y * pitch).min(input.len());
                let src = &input[start..(start + fw).min(input.len())];
                for (o, &c) in row.iter_mut().zip(src) {
                    *o = palette[c as usize & 0x7fff];
                }
                for o in &mut row[src.len()..] {
                    *o = palette[0];
                }
            }
        } else {
            filters::render_with(&mut self.filter_state, filter, palette, &mut self.frame.pixels, fw as usize, input, pitch, width as u32, height as u32);
        }

        if snow {
            self.snow_mover += 1;
            let length = fw as usize;
            let sx = fw as f32 / 256.0;
            let sy = fh as f32 / 256.0;
            for i in 0..200 {
                let x = ((self.snow_data[i * 2] >> 8) as u8 as f32 * sx) as usize;
                let y = ((self.snow_data[i * 2 + 1] >> 8) as u8 as f32 * sy) as usize;
                if self.snow_vel[i * 2] & 8 != 0 && y != 0 && y < fh as usize && x < fw as usize {
                    let p = self.frame.pixels[y * length + x];
                    let a = self.snow_vel[i * 2] as f32 / 255.0;
                    let r = ((p >> 16 & 0xff) as f32 * a + 255.0 * (1.0 - a)) as u32;
                    let g = ((p >> 8 & 0xff) as f32 * a + 255.0 * (1.0 - a)) as u32;
                    let b = ((p & 0xff) as f32 * a + 255.0 * (1.0 - a)) as u32;
                    self.frame.pixels[y * length + x] = 0xff00_0000 | r << 16 | g << 8 | b;
                }
            }
            while self.snow_mover != 0 {
                self.snow_mover -= 1;
                self.snow_timer -= 1;
                if self.snow_timer == 0 {
                    if self.num_snow < 400 {
                        self.num_snow += 1;
                    }
                    self.snow_timer = 18;
                }
                for i in 0..self.num_snow as usize {
                    self.snow_data[i * 2] = self.snow_data[i * 2].wrapping_add(self.snow_vel[i * 2] as u16).wrapping_add(200);
                    self.snow_data[i * 2 + 1] = self.snow_data[i * 2 + 1].wrapping_add(self.snow_vel[i * 2 + 1] as u16).wrapping_add(256);
                    if self.snow_data[i * 2 + 1] <= 0x200 {
                        self.snow_vel[i * 2] |= 8;
                    }
                }
            }
        }
    }
}

/// Program::viewportSize: output rectangle size inside a viewport of the given size.
pub fn viewport_size(settings: &Settings, viewport_w: f32, viewport_h: f32) -> (f32, f32) {
    let video_w = (256.0 * if settings.video.aspect_correction { 8.0 / 7.0 } else { 1.0 }) as u32 as f32;
    let video_h = if settings.video.overscan { 240.0 } else { 224.0 };
    let mx = (viewport_w / video_w).floor();
    let my = (viewport_h / video_h).floor();
    let m = mx.min(my);
    let (mut w, mut h) = (video_w * m, video_h * m);
    if m == 0.0 || settings.output() == Output::Scale {
        let m = (viewport_w / video_w).min(viewport_h / video_h);
        w = (video_w * m).floor();
        h = (video_h * m).floor();
    }
    if settings.output() == Output::Stretch {
        w = viewport_w;
        h = viewport_h;
    }
    (w, h)
}

/// Presentation::resizeWindow: window content size for a size multiplier.
pub fn window_size(settings: &Settings) -> (f32, f32) {
    let w = (256.0 * if settings.video.aspect_correction { 8.0 / 7.0 } else { 1.0 }) as u32 as f32;
    let h = if settings.video.overscan { 240.0 } else { 224.0 };
    let m = settings.video.multiplier.max(1) as f32;
    (w * m, h * m)
}

pub fn write_png(path: &std::path::Path, w: usize, h: usize, rgb: &[u8]) -> Result<(), String> {
    let file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgb).map_err(|e| e.to_string())
}

/// Headless helper: the presented frame as RGB bytes (with the settings' filter, overscan cropped).
pub fn render_rgb(session: &crate::program::Session, settings: &Settings) -> (usize, usize, Vec<u8>) {
    let mut v = Video::new(settings);
    v.refresh(Some(session), settings, false, false);
    let mut rgb = Vec::with_capacity(v.frame.pixels.len() * 3);
    for p in &v.frame.pixels {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    (v.frame.width as usize, v.frame.height as usize, rgb)
}
