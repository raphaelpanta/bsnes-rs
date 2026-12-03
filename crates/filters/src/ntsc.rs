// This file is a Rust translation of blargg's snes_ntsc 0.2.2 (http://www.slack.net/~ant/),
// as shipped in bsnes (filter/snes_ntsc/snes_ntsc.c, snes_ntsc_impl.h, snes_ntsc.h).
//
// The original is licensed under the GNU Lesser General Public License, version 2.1 or (at
// your option) any later version. As section 3 of that licence permits, this copy is under
// the GNU General Public License, version 3 or later, like the rest of bsnes-rs (LICENSE,
// NOTICE.md). The author's notice follows, with its references to the licence changed
// accordingly and nothing else:
//
//   Copyright (C) 2006-2007 Shay Green. This module is free software; you
//   can redistribute it and/or modify it under the terms of the GNU
//   General Public License as published by the Free Software Foundation; either
//   version 3 of the License, or (at your option) any later version. This
//   module is distributed in the hope that it will be useful, but WITHOUT ANY
//   WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
//   FOR A PARTICULAR PURPOSE. See the GNU General Public License for more
//   details. You should have received a copy of the GNU General Public
//   License along with this module; if not, write to the Free Software Foundation,
//   Inc., 51 Franklin Street, Fifth Floor, Boston, MA 02110-1301 USA

//! NTSC (RF / Composite / S-Video / RGB): blargg's snes_ntsc 0.2.2 as configured by bsnes
//! (BGR15 input, 32-bit output routed back through the bsnes colortable).
//!
//! Floating point notes: the table generation is single-precision. The reference C++ build
//! (clang, Apple Silicon, default `-ffp-contract=on`) fuses every `a*b + c` that appears within a
//! single expression into an FMA; this port reproduces exactly those fusions with
//! `f32::mul_add` (verified against the LLVM IR of the original). `cos`/`sin`/`pow`/`exp` are
//! the single-precision libm functions (the C++ calls resolve to the `float` overloads).
//! `snes_ntsc_rgb_t` is `unsigned long` (64-bit on macOS); only the low 29 bits of any value
//! ever reach the output, so 32-bit wrapping arithmetic is equivalent.
use std::ops::Range;


/// `3.14159265358979323846f`
const PI: f32 = std::f32::consts::PI;

#[derive(Clone, Copy)]
pub(crate) struct Setup {
    hue: f64,
    saturation: f64,
    contrast: f64,
    brightness: f64,
    sharpness: f64,
    gamma: f64,
    resolution: f64,
    artifacts: f64,
    fringing: f64,
    bleed: f64,
    merge_fields: bool,
}

#[allow(clippy::too_many_arguments)]
const fn setup(
    hue: f64,
    saturation: f64,
    contrast: f64,
    brightness: f64,
    sharpness: f64,
    gamma: f64,
    resolution: f64,
    artifacts: f64,
    fringing: f64,
    bleed: f64,
    merge_fields: bool,
) -> Setup {
    Setup {
        hue,
        saturation,
        contrast,
        brightness,
        sharpness,
        gamma,
        resolution,
        artifacts,
        fringing,
        bleed,
        merge_fields,
    }
}

const COMPOSITE: Setup = setup(0., 0., 0., 0., 0., 0., 0., 0., 0., 0., true);
const SVIDEO: Setup = setup(0., 0., 0., 0., 0.2, 0., 0.2, -1., -1., 0., true);
const RGB: Setup = setup(0., 0., 0., 0., 0.2, 0., 0.7, -1., -1., -1., true);

/// bsnes: RF = composite with merge_fields = 0; Composite / S-Video / RGB with merge_fields = 1.
pub(crate) const PRESETS: [Setup; 4] = [
    Setup { merge_fields: false, ..COMPOSITE },
    COMPOSITE,
    SVIDEO,
    RGB,
];

const IN_CHUNK: u32 = 3;
const OUT_CHUNK: u32 = 7;
/// SNES_NTSC_OUT_WIDTH(256)
pub(crate) const OUT_WIDTH_256: u32 = ((256 - 1) / IN_CHUNK + 1) * OUT_CHUNK;

const ENTRY_SIZE: usize = 128;
const PALETTE_SIZE: usize = 0x2000;
const BURST_COUNT: usize = 3;
const BURST_SIZE: usize = ENTRY_SIZE / BURST_COUNT; // 42
const ALIGNMENT_COUNT: usize = 3;
const RESCALE_IN: i32 = 8;
const RESCALE_OUT: i32 = 7;
const RGB_UNIT: i32 = 1 << 7;
const RGB_OFFSET: f32 = (RGB_UNIT * 2) as f32 + 0.5;
const KERNEL_HALF: i32 = 16;
const KERNEL_SIZE: usize = (KERNEL_HALF * 2 + 1) as usize; // 33
const RGB_KERNEL_SIZE: usize = BURST_SIZE / ALIGNMENT_COUNT; // 14
const GAMMA_SIZE: usize = 32;

const RGB_BUILDER: u32 = (1 << 21) | (1 << 11) | (1 << 1);
const CLAMP_MASK: u32 = RGB_BUILDER * 3 / 2;
const CLAMP_ADD: u32 = RGB_BUILDER * 0x101;
const RGB_BIAS: u32 = (RGB_UNIT as u32) * 2 * RGB_BUILDER;

struct Init {
    to_rgb: [f32; BURST_COUNT * 6],
    to_float: [f32; GAMMA_SIZE],
    contrast: f32,
    brightness: f32,
    artifacts: f32,
    fringing: f32,
    kernel: [f32; RESCALE_OUT as usize * KERNEL_SIZE * 2],
}

struct PixelInfo {
    offset: usize,
    negate: f32,
    kernel: [f32; 4],
}

const fn pixel_offset(ntsc: i32, scaled: i32) -> (usize, f32) {
    // PIXEL_OFFSET(ntsc, scaled) with rescale_in > 1 (C integer division truncates toward 0)
    let n = ntsc - scaled / RESCALE_OUT * RESCALE_IN;
    let s = (scaled + RESCALE_OUT * 10) % RESCALE_OUT;
    let off = KERNEL_SIZE as i32 / 2
        + n
        + (s != 0) as i32
        + (RESCALE_OUT - s) % RESCALE_OUT
        + KERNEL_SIZE as i32 * 2 * s;
    (off as usize, 1.0 - ((ntsc + 100) & 2) as f32)
}

const fn pixel(ntsc: i32, scaled: i32, kernel: [f32; 4]) -> PixelInfo {
    let (offset, negate) = pixel_offset(ntsc, scaled);
    PixelInfo { offset, negate, kernel }
}

static PIXELS: [PixelInfo; ALIGNMENT_COUNT] = [
    pixel(-4, -9, [1.0, 1.0, 0.6667, 0.0]),
    pixel(-2, -7, [0.3333, 1.0, 1.0, 0.3333]),
    pixel(0, -5, [0.0, 0.6667, 1.0, 1.0]),
];

static DEFAULT_DECODER: [f32; 6] = [0.956, 0.621, -0.272, -0.647, -1.105, 1.702];

fn init_filters(imp: &mut Init, setup: &Setup) {
    let mut kernels = [0f32; KERNEL_SIZE * 2];

    // luma (y) filter: sinc with rolloff (dsf)
    {
        let rolloff = (setup.sharpness as f32).mul_add(0.032f64 as f32, 1.0);
        let maxh = 32f32;
        let pow_a_n = rolloff.powf(maxh);
        let mut to_angle = setup.resolution as f32 + 1.0;
        to_angle = (PI / maxh * (0.20f64 as f32)) * to_angle.mul_add(to_angle, 1.0);

        kernels[KERNEL_SIZE * 3 / 2] = maxh;
        for i in 0..(KERNEL_HALF * 2 + 1) {
            let x = i - KERNEL_HALF;
            let angle = x as f32 * to_angle;
            if x != 0 || pow_a_n > 1.056f64 as f32 || pow_a_n < 0.981f64 as f32 {
                let rolloff_cos_a = rolloff * angle.cos();
                let num = (-pow_a_n).mul_add((maxh * angle).cos(), 1.0 - rolloff_cos_a);
                let num = (pow_a_n * rolloff).mul_add(((maxh - 1.0) * angle).cos(), num);
                let den = rolloff.mul_add(rolloff, 1.0 - rolloff_cos_a - rolloff_cos_a);
                let dsf = num / den;
                kernels[KERNEL_SIZE * 3 / 2 - KERNEL_HALF as usize + i as usize] = dsf - 0.5;
            }
        }

        // blackman window, sum
        let mut sum = 0f32;
        for i in 0..(KERNEL_HALF * 2 + 1) as usize {
            let x = PI * 2.0 / (KERNEL_HALF * 2) as f32 * i as f32;
            let blackman = 0.08f32.mul_add((x * 2.0).cos(), (-0.5f32).mul_add(x.cos(), 0.42));
            let k = &mut kernels[KERNEL_SIZE * 3 / 2 - KERNEL_HALF as usize + i];
            *k *= blackman;
            sum += *k;
        }

        sum = 1.0 / sum;
        for i in 0..(KERNEL_HALF * 2 + 1) as usize {
            kernels[KERNEL_SIZE * 3 / 2 - KERNEL_HALF as usize + i] *= sum;
        }
    }

    // chroma (iq) filter: gaussian
    {
        let cutoff_factor = -0.03125f32;
        let mut cutoff = setup.bleed as f32;
        if cutoff < 0.0 {
            cutoff *= cutoff;
            cutoff *= cutoff;
            cutoff *= cutoff;
            cutoff *= -30.0f32 / 0.65f32;
        }
        cutoff = (-(0.65f32 * cutoff_factor)).mul_add(cutoff, cutoff_factor);

        for i in -KERNEL_HALF..=KERNEL_HALF {
            kernels[(KERNEL_SIZE as i32 / 2 + i) as usize] = ((i * i) as f32 * cutoff).exp();
        }

        for i in 0..2 {
            let mut sum = 0f32;
            let mut x = i;
            while x < KERNEL_SIZE {
                sum += kernels[x];
                x += 2;
            }
            sum = 1.0 / sum;
            let mut x = i;
            while x < KERNEL_SIZE {
                kernels[x] *= sum;
                x += 2;
            }
        }
    }

    // linear rescale kernels
    {
        let mut weight = 1.0f32;
        let mut out = 0;
        for _ in 0..RESCALE_OUT {
            let mut remain = 0f32;
            weight -= 1.0 / RESCALE_IN as f32;
            for &cur in kernels.iter() {
                let m = cur * weight;
                imp.kernel[out] = m + remain;
                out += 1;
                remain = cur - m;
            }
        }
    }
}

fn init(setup: &Setup) -> Init {
    let mut imp = Init {
        to_rgb: [0.0; BURST_COUNT * 6],
        to_float: [0.0; GAMMA_SIZE],
        contrast: 0.0,
        brightness: 0.0,
        artifacts: 0.0,
        fringing: 0.0,
        kernel: [0.0; RESCALE_OUT as usize * KERNEL_SIZE * 2],
    };
    imp.brightness = (setup.brightness as f32).mul_add(0.5 * RGB_UNIT as f32, RGB_OFFSET);
    imp.contrast = (setup.contrast as f32).mul_add(0.5 * RGB_UNIT as f32, RGB_UNIT as f32);

    const ARTIFACTS_MID: f32 = 1.0;
    const ARTIFACTS_MAX: f32 = ARTIFACTS_MID * 1.5;
    const FRINGING_MID: f32 = 1.0;
    const FRINGING_MAX: f32 = FRINGING_MID * 2.0;

    imp.artifacts = setup.artifacts as f32;
    if imp.artifacts > 0.0 {
        imp.artifacts *= ARTIFACTS_MAX - ARTIFACTS_MID;
    }
    imp.artifacts = imp.artifacts.mul_add(ARTIFACTS_MID, ARTIFACTS_MID);

    imp.fringing = setup.fringing as f32;
    if imp.fringing > 0.0 {
        imp.fringing *= FRINGING_MAX - FRINGING_MID;
    }
    imp.fringing = imp.fringing.mul_add(FRINGING_MID, FRINGING_MID);

    init_filters(&mut imp, setup);

    // gamma table
    {
        let to_float = 1.0f32 / (GAMMA_SIZE - 1) as f32;
        let gamma = (-(setup.gamma as f32)).mul_add(0.5, 1.1333);
        for i in 0..GAMMA_SIZE {
            imp.to_float[i] = (i as f32 * to_float)
                .powf(gamma)
                .mul_add(imp.contrast, imp.brightness);
        }
    }

    // decoder matrices
    {
        const STD_DECODER_HUE: i32 = 0;
        const EXT_DECODER_HUE: i32 = STD_DECODER_HUE + 15;
        let mut hue = (setup.hue as f32).mul_add(PI, PI / 180.0 * EXT_DECODER_HUE as f32);
        let sat = setup.saturation as f32 + 1.0;
        // default decoder; STD_HUE_CONDITION is 1. Constant product: not fused.
        hue += PI / 180.0 * (STD_DECODER_HUE - EXT_DECODER_HUE) as f32;

        let mut s = hue.sin() * sat;
        let mut c = hue.cos() * sat;
        let mut out = 0;
        for _ in 0..BURST_COUNT {
            for n in 0..3 {
                let i = DEFAULT_DECODER[2 * n];
                let q = DEFAULT_DECODER[2 * n + 1];
                imp.to_rgb[out] = i.mul_add(c, -(q * s));
                imp.to_rgb[out + 1] = i.mul_add(s, q * c);
                out += 2;
            }
            // ROTATE_IQ(s, c, 0.866025f, -0.5f)
            let t = s.mul_add(-0.5, -(c * 0.866025));
            c = s.mul_add(0.866025, c * -0.5);
            s = t;
        }
    }
    imp
}

#[inline(always)]
fn yiq_to_rgb(y: f32, i: f32, q: f32, to_rgb: &[f32]) -> (i32, i32, i32) {
    let r = to_rgb[1].mul_add(q, to_rgb[0].mul_add(i, y)) as i32;
    let g = to_rgb[3].mul_add(q, to_rgb[2].mul_add(i, y)) as i32;
    let b = to_rgb[5].mul_add(q, to_rgb[4].mul_add(i, y)) as i32;
    (r, g, b)
}

#[inline(always)]
fn pack_rgb(r: i32, g: i32, b: i32) -> u32 {
    ((r as u32) << 21) | ((g as u32) << 11) | ((b as u32) << 1)
}

fn gen_kernel(imp: &Init, y: f32, i: f32, q: f32, out: &mut [u32]) {
    let mut y = y;
    let (mut i, mut q) = (i, q);
    let mut o = 0;
    y -= RGB_OFFSET;
    for burst in 0..BURST_COUNT {
        let to_rgb = &imp.to_rgb[burst * 6..burst * 6 + 6];
        for pixel in PIXELS.iter() {
            let yy = y * imp.fringing * pixel.negate;
            let ic0 = (i + yy) * pixel.kernel[0];
            let qc1 = (q + yy) * pixel.kernel[1];
            let ic2 = (i - yy) * pixel.kernel[2];
            let qc3 = (q - yy) * pixel.kernel[3];

            let factor = imp.artifacts * pixel.negate;
            let ii = i * factor;
            let yc0 = (y + ii) * pixel.kernel[0];
            let yc2 = (y - ii) * pixel.kernel[2];

            let qq = q * factor;
            let yc1 = (y + qq) * pixel.kernel[1];
            let yc3 = (y - qq) * pixel.kernel[3];

            let mut k = pixel.offset;
            for _ in 0..RGB_KERNEL_SIZE {
                let kk = &imp.kernel;
                let fi = kk[k].mul_add(ic0, kk[k + 2] * ic2);
                let fq = kk[k + 1].mul_add(qc1, kk[k + 3] * qc3);
                let ks = KERNEL_SIZE;
                let fy = kk[k + ks].mul_add(yc0, kk[k + ks + 1] * yc1);
                let fy = kk[k + ks + 2].mul_add(yc2, fy);
                let fy = kk[k + ks + 3].mul_add(yc3, fy);
                let fy = fy + RGB_OFFSET;
                if k < KERNEL_SIZE * 2 * (RESCALE_OUT as usize - 1) {
                    k += KERNEL_SIZE * 2 - 1;
                } else {
                    k -= KERNEL_SIZE * 2 * (RESCALE_OUT as usize - 1) + 2;
                }
                let (r, g, b) = yiq_to_rgb(fy, fi, fq, to_rgb);
                out[o] = pack_rgb(r, g, b).wrapping_sub(RGB_BIAS);
                o += 1;
            }
        }
        // ROTATE_IQ(i, q, -0.866025f, -0.5f)
        let t = i.mul_add(-0.5, -(q * -0.866025));
        q = i.mul_add(-0.866025, q * -0.5);
        i = t;
    }
}

fn merge_kernel_fields(io: &mut [u32]) {
    let merge = |a: u32, b: u32| -> u32 {
        (a.wrapping_add(b).wrapping_sub((a ^ b) & RGB_BUILDER) >> 1).wrapping_sub(RGB_BIAS)
    };
    for n in 0..BURST_SIZE {
        let p0 = io[n].wrapping_add(RGB_BIAS);
        let p1 = io[n + BURST_SIZE].wrapping_add(RGB_BIAS);
        let p2 = io[n + BURST_SIZE * 2].wrapping_add(RGB_BIAS);
        io[n] = merge(p0, p1);
        io[n + BURST_SIZE] = merge(p1, p2);
        io[n + BURST_SIZE * 2] = merge(p2, p0);
    }
}

fn correct_errors(color: u32, out: &mut [u32]) {
    for burst in 0..BURST_COUNT {
        let out = &mut out[burst * ALIGNMENT_COUNT * RGB_KERNEL_SIZE..];
        for i in 0..RGB_KERNEL_SIZE / 2 {
            let error = color
                .wrapping_sub(out[i])
                .wrapping_sub(out[(i + 12) % 14 + 14])
                .wrapping_sub(out[(i + 10) % 14 + 28])
                .wrapping_sub(out[i + 7])
                .wrapping_sub(out[i + 5 + 14])
                .wrapping_sub(out[i + 3 + 28]);
            // DISTRIBUTE_ERROR(i+3+28, i+5+14, i+7)
            let mut fourth = error.wrapping_add(2 * RGB_BUILDER) >> 2;
            fourth &= (RGB_BIAS >> 1).wrapping_sub(RGB_BUILDER);
            fourth = fourth.wrapping_sub(RGB_BIAS >> 2);
            out[i + 3 + 28] = out[i + 3 + 28].wrapping_add(fourth);
            out[i + 5 + 14] = out[i + 5 + 14].wrapping_add(fourth);
            out[i + 7] = out[i + 7].wrapping_add(fourth);
            out[i] = out[i].wrapping_add(error.wrapping_sub(fourth.wrapping_mul(3)));
        }
    }
}

/// `snes_ntsc_init`: returns the kernel table (PALETTE_SIZE entries of ENTRY_SIZE values; the
/// last two values of each entry are never written nor read).
fn build_table(setup: &Setup) -> Vec<u32> {
    let imp = init(setup);
    let mut merge_fields = setup.merge_fields;
    if setup.artifacts <= -1.0 && setup.fringing <= -1.0 {
        merge_fields = true;
    }
    let mut table = vec![0u32; PALETTE_SIZE * ENTRY_SIZE];
    for (entry, out) in table.chunks_exact_mut(ENTRY_SIZE).enumerate() {
        let ir = (entry >> 8) & 0x1E;
        let ig = (entry >> 4) & 0x1F;
        let ib = (entry << 1) & 0x1E;
        let rr = imp.to_float[ir];
        let gg = imp.to_float[ig];
        let bb = imp.to_float[ib];

        // RGB_TO_YIQ
        let y = bb.mul_add(0.114, rr.mul_add(0.299, gg * 0.587));
        let i = (-bb).mul_add(0.321, rr.mul_add(0.596, -(gg * 0.275)));
        let q = bb.mul_add(0.311, rr.mul_add(0.212, -(gg * 0.523)));

        let (r, g, b) = yiq_to_rgb(y, i, q, &imp.to_rgb[..6]);
        let rgb = pack_rgb(r, g, b);

        gen_kernel(&imp, y, i, q, out);
        if merge_fields {
            merge_kernel_fields(out);
        }
        correct_errors(rgb, out);
    }
    table
}

pub(crate) struct Ntsc {
    table: Vec<u32>,
    burst: usize,
    burst_toggle: usize,
}

type K = [u32; BURST_SIZE];

#[inline(always)]
fn clamp(raw: u32, shift: u32) -> u32 {
    let sub = (raw >> (9 - shift)) & CLAMP_MASK;
    let mut clamp = CLAMP_ADD.wrapping_sub(sub);
    let mut io = raw | clamp;
    clamp = clamp.wrapping_sub(sub);
    io &= clamp;
    io
}

/// SNES_NTSC_RGB_OUT_ for 32-bit output with the bsnes colortable hook.
#[inline(always)]
fn rgb_out(palette: &[u32; 32768], raw: u32, x: u32) -> u32 {
    let o = ((raw >> (5 - x)) & 0xFF0000) | ((raw >> (3 - x)) & 0xFF00) | ((raw >> (1 - x)) & 0xFF);
    let idx = ((o & 0xf80000) >> 19) | ((o & 0x00f800) >> 6) | ((o & 0x0000f8) << 7);
    palette[idx as usize & 0x7fff]
}

impl Ntsc {
    pub(crate) fn new(setup: Setup) -> Self {
        Ntsc {
            table: build_table(&setup),
            burst: 0,
            burst_toggle: if setup.merge_fields { 0 } else { 1 },
        }
    }

    /// SNES_NTSC_BGR15 entry lookup: kernel for input pixel `n` at burst offset `kt`.
    #[inline(always)]
    fn kernel(&self, kt: usize, n: u16) -> &K {
        let n = n as usize;
        let idx = ((n << 9) & 0x3C00) | (n & 0x03E0) | ((n >> 10) & 0x001E);
        let base = kt + idx * (ENTRY_SIZE / 2);
        self.table[base..base + BURST_SIZE].try_into().unwrap()
    }

    /// Render input rows `ys` with the current burst phase; `output` starts at output row
    /// `ys.start`. Rows only read the kernel table, so disjoint bands may run in parallel.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn render_rows(
        &self,
        palette: &[u32; 32768],
        output: &mut [u32],
        outpitch: usize,
        input: &[u16],
        pitch: usize,
        w: usize,
        ys: Range<usize>,
    ) {
        if w <= 256 {
            self.blit(palette, output, outpitch, input, pitch, w, ys);
        } else {
            self.blit_hires(palette, output, outpitch, input, pitch, w, ys);
        }
    }

    /// End of frame: toggle the burst phase (NTSC (RF) only).
    pub(crate) fn end_frame(&mut self) {
        self.burst ^= self.burst_toggle;
    }

    #[allow(clippy::too_many_arguments)]
    fn blit(
        &self,
        palette: &[u32; 32768],
        output: &mut [u32],
        outpitch: usize,
        input: &[u16],
        pitch: usize,
        w: usize,
        ys: Range<usize>,
    ) {
        let chunk_count = (w - 1) / IN_CHUNK as usize;
        let out_len = (chunk_count + 1) * OUT_CHUNK as usize;
        let mut burst = (self.burst + ys.start) % BURST_COUNT;
        for row in ys.clone() {
            let line_in = &input[row * pitch..row * pitch + 1 + chunk_count * 3];
            let o = (row - ys.start) * outpitch;
            let line_out = &mut output[o..o + out_len];
            let kt = burst * BURST_SIZE;

            let mut k0 = self.kernel(kt, 0);
            let mut k1 = self.kernel(kt, 0);
            let mut k2 = self.kernel(kt, line_in[0]);
            let mut kx0;
            let mut kx1 = k0;
            let mut kx2 = k0;

            macro_rules! out {
                ($x:literal, $dst:expr) => {{
                    let raw = k0[$x]
                        .wrapping_add(k1[($x + 12) % 7 + 14])
                        .wrapping_add(k2[($x + 10) % 7 + 28])
                        .wrapping_add(kx0[($x + 7) % 14])
                        .wrapping_add(kx1[($x + 5) % 7 + 21])
                        .wrapping_add(kx2[($x + 3) % 7 + 35]);
                    $dst = rgb_out(palette, clamp(raw, 1), 1);
                }};
            }

            let chunks_in = line_in[1..].chunks_exact(3);
            let chunks_out = line_out.chunks_exact_mut(7);
            let mut chunks_out = chunks_out.into_iter();
            for (ci, co) in chunks_in.zip(&mut chunks_out) {
                kx0 = k0;
                k0 = self.kernel(kt, ci[0]);
                out!(0, co[0]);
                out!(1, co[1]);
                kx1 = k1;
                k1 = self.kernel(kt, ci[1]);
                out!(2, co[2]);
                out!(3, co[3]);
                kx2 = k2;
                k2 = self.kernel(kt, ci[2]);
                out!(4, co[4]);
                out!(5, co[5]);
                out!(6, co[6]);
            }
            // finish final pixels
            let co = chunks_out.next().unwrap();
            let black = self.kernel(kt, 0);
            kx0 = k0;
            k0 = black;
            out!(0, co[0]);
            out!(1, co[1]);
            kx1 = k1;
            k1 = black;
            out!(2, co[2]);
            out!(3, co[3]);
            kx2 = k2;
            k2 = black;
            out!(4, co[4]);
            out!(5, co[5]);
            out!(6, co[6]);
            let _ = (k0, k1, k2);

            burst = (burst + 1) % BURST_COUNT;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn blit_hires(
        &self,
        palette: &[u32; 32768],
        output: &mut [u32],
        outpitch: usize,
        input: &[u16],
        pitch: usize,
        w: usize,
        ys: Range<usize>,
    ) {
        let chunk_count = (w - 2) / (IN_CHUNK as usize * 2);
        let out_len = (chunk_count + 1) * OUT_CHUNK as usize;
        let mut burst = (self.burst + ys.start) % BURST_COUNT;
        for row in ys.clone() {
            let line_in = &input[row * pitch..row * pitch + 2 + chunk_count * 6];
            let o = (row - ys.start) * outpitch;
            let line_out = &mut output[o..o + out_len];
            let kt = burst * BURST_SIZE;
            let black = self.kernel(kt, 0);

            let mut k1 = black;
            let mut k2 = black;
            let mut k3 = black;
            let mut k4 = self.kernel(kt, line_in[0]);
            let mut k5 = self.kernel(kt, line_in[1]);
            let mut k0 = k1;
            let mut kx0;
            let mut kx1 = k1;
            let mut kx2 = k1;
            let mut kx3 = k1;
            let mut kx4 = k1;
            let mut kx5 = k1;

            macro_rules! out {
                ($x:literal, $dst:expr) => {{
                    let raw = k0[$x]
                        .wrapping_add(k2[($x + 5) % 7 + 14])
                        .wrapping_add(k4[($x + 3) % 7 + 28])
                        .wrapping_add(kx0[($x + 7) % 7 + 7])
                        .wrapping_add(kx2[($x + 5) % 7 + 21])
                        .wrapping_add(kx4[($x + 3) % 7 + 35])
                        .wrapping_add(k1[($x + 6) % 7])
                        .wrapping_add(k3[($x + 4) % 7 + 14])
                        .wrapping_add(k5[($x + 2) % 7 + 28])
                        .wrapping_add(kx1[($x + 6) % 7 + 7])
                        .wrapping_add(kx3[($x + 4) % 7 + 21])
                        .wrapping_add(kx5[($x + 2) % 7 + 35]);
                    $dst = rgb_out(palette, clamp(raw, 0), 0);
                }};
            }

            let chunks_in = line_in[2..].chunks_exact(6);
            let mut chunks_out = line_out.chunks_exact_mut(7);
            for (ci, co) in chunks_in.zip(&mut chunks_out) {
                kx0 = k0;
                k0 = self.kernel(kt, ci[0]);
                out!(0, co[0]);
                kx1 = k1;
                k1 = self.kernel(kt, ci[1]);
                out!(1, co[1]);
                kx2 = k2;
                k2 = self.kernel(kt, ci[2]);
                out!(2, co[2]);
                kx3 = k3;
                k3 = self.kernel(kt, ci[3]);
                out!(3, co[3]);
                kx4 = k4;
                k4 = self.kernel(kt, ci[4]);
                out!(4, co[4]);
                kx5 = k5;
                k5 = self.kernel(kt, ci[5]);
                out!(5, co[5]);
                out!(6, co[6]);
            }

            let co = chunks_out.next().unwrap();
            kx0 = k0;
            k0 = black;
            out!(0, co[0]);
            kx1 = k1;
            k1 = black;
            out!(1, co[1]);
            kx2 = k2;
            k2 = black;
            out!(2, co[2]);
            kx3 = k3;
            k3 = black;
            out!(3, co[3]);
            kx4 = k4;
            k4 = black;
            out!(4, co[4]);
            kx5 = k5;
            k5 = black;
            out!(5, co[5]);
            out!(6, co[6]);
            let _ = (k0, k1, k2, k3, k4, k5);

            burst = (burst + 1) % BURST_COUNT;
        }
    }
}
