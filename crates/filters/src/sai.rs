//! 2xSaI, Super 2xSaI and Super Eagle (bsnes/filter/sai/sai.cpp, 32-bit variants, plus the
//! wrappers in 2xsai.cpp / super-2xsai.cpp / super-eagle.cpp).
//!
//! The C++ wrappers convert the frame through the palette into a static `temp[512 * 480]`
//! buffer packed with stride `width`, and the cores read one row above and two rows below the
//! frame (and one pixel left/right of each row, which wraps into the neighbouring rows). Rows
//! below the frame therefore contain stale data from earlier (larger) frames; this port keeps the
//! same persistent buffer per filter. The row above the buffer is memory before the C++ array
//! (undefined); this port reads zeros there.

#[derive(Clone, Copy)]
pub(crate) enum Kind {
    Sai2x,
    Super2xSai,
    SuperEagle,
}

const COLOR_MASK: u32 = 0xFEFEFE;
const LOW_PIXEL_MASK: u32 = 0x010101;
const QCOLOR_MASK: u32 = 0xFCFCFC;
const QLOW_PIXEL_MASK: u32 = 0x030303;

#[inline(always)]
fn interpolate(a: u32, b: u32) -> u32 {
    if a != b {
        ((a & COLOR_MASK) >> 1)
            .wrapping_add((b & COLOR_MASK) >> 1)
            .wrapping_add(a & b & LOW_PIXEL_MASK)
    } else {
        a
    }
}

#[inline(always)]
fn q_interpolate(a: u32, b: u32, c: u32, d: u32) -> u32 {
    let x = ((a & QCOLOR_MASK) >> 2)
        .wrapping_add((b & QCOLOR_MASK) >> 2)
        .wrapping_add((c & QCOLOR_MASK) >> 2)
        .wrapping_add((d & QCOLOR_MASK) >> 2);
    let y = (a & QLOW_PIXEL_MASK)
        .wrapping_add(b & QLOW_PIXEL_MASK)
        .wrapping_add(c & QLOW_PIXEL_MASK)
        .wrapping_add(d & QLOW_PIXEL_MASK);
    x.wrapping_add((y >> 2) & QLOW_PIXEL_MASK)
}

#[inline(always)]
fn xy(a: u32, b: u32, c: u32, d: u32) -> (i32, i32) {
    let (mut x, mut y) = (0, 0);
    if a == c {
        x += 1;
    } else if b == c {
        y += 1;
    }
    if a == d {
        x += 1;
    } else if b == d {
        y += 1;
    }
    (x, y)
}

/// GetResult / GetResult1 (identical bodies).
#[inline(always)]
fn get_result(a: u32, b: u32, c: u32, d: u32) -> i32 {
    let (x, y) = xy(a, b, c, d);
    let mut r = 0;
    if x <= 1 {
        r += 1;
    }
    if y <= 1 {
        r -= 1;
    }
    r
}

#[inline(always)]
fn get_result2(a: u32, b: u32, c: u32, d: u32) -> i32 {
    let (x, y) = xy(a, b, c, d);
    let mut r = 0;
    if x <= 1 {
        r -= 1;
    }
    if y <= 1 {
        r += 1;
    }
    r
}

use std::ops::Range;

const GUARD_MIN: usize = 1024;

#[derive(Default)]
pub(crate) struct SaiTemp {
    buf: Vec<u32>,
    guard: usize,
}

impl SaiTemp {
    /// Convert the frame through the palette into the persistent buffer (the C++ `temp`);
    /// returns the buffer and the offset of the first pixel. Rows are then rendered with
    /// [`render_rows`], which only reads the buffer, so disjoint row bands may run in parallel.
    pub(crate) fn prepare(
        &mut self,
        palette: &[u32; 32768],
        input: &[u16],
        pitch: usize,
        w: usize,
        h: usize,
    ) -> (&[u32], usize) {
        if self.buf.is_empty() || self.guard < w + 1 {
            self.guard = GUARD_MIN.max(w + 1);
            self.buf = vec![0; self.guard + 512 * 480];
        }
        let need = self.guard + (h + 2) * w + 2;
        if self.buf.len() < need {
            self.buf.resize(need, 0);
        }
        let g = self.guard;
        for y in 0..h {
            let src = &input[y * pitch..y * pitch + w];
            let dst = &mut self.buf[g + y * w..g + y * w + w];
            for (d, &s) in dst.iter_mut().zip(src) {
                *d = palette[(s & 0x7fff) as usize];
            }
        }
        (&self.buf[..], g)
    }
}

/// Render input rows `ys`; `output` starts at output row `2 * ys.start`.
pub(crate) fn render_rows(
    kind: Kind,
    src: &[u32],
    base: usize,
    output: &mut [u32],
    outpitch: usize,
    w: usize,
    ys: Range<usize>,
) {
    assert!(outpitch >= 2 * w);
    match kind {
        Kind::Sai2x => sai2x(src, base, output, outpitch, w, ys),
        Kind::Super2xSai => super2xsai(src, base, output, outpitch, w, ys),
        Kind::SuperEagle => super_eagle(src, base, output, outpitch, w, ys),
    }
}

#[inline(always)]
fn put4(output: &mut [u32], d: usize, outpitch: usize, p: [u32; 4]) {
    output[d] = p[0];
    output[d + 1] = p[1];
    output[d + outpitch] = p[2];
    output[d + outpitch + 1] = p[3];
}

fn super2xsai(s: &[u32], base: usize, output: &mut [u32], outpitch: usize, w: usize, ys: Range<usize>) {
    let nl = w;
    for y in ys.clone() {
        for x in 0..w {
            let b = base + y * w + x;
            let color_b0 = s[b - nl - 1];
            let color_b1 = s[b - nl];
            let color_b2 = s[b - nl + 1];
            let color_b3 = s[b - nl + 2];
            let color4 = s[b - 1];
            let color5 = s[b];
            let color6 = s[b + 1];
            let color_s2 = s[b + 2];
            let color1 = s[b + nl - 1];
            let color2 = s[b + nl];
            let color3 = s[b + nl + 1];
            let color_s1 = s[b + nl + 2];
            let color_a0 = s[b + 2 * nl - 1];
            let color_a1 = s[b + 2 * nl];
            let color_a2 = s[b + 2 * nl + 1];
            let color_a3 = s[b + 2 * nl + 2];

            let (product1a, product1b, product2a, product2b);

            if color2 == color6 && color5 != color3 {
                product1b = color2;
                product2b = color2;
            } else if color5 == color3 && color2 != color6 {
                product1b = color5;
                product2b = color5;
            } else if color5 == color3 && color2 == color6 {
                let mut r = 0;
                r += get_result(color6, color5, color1, color_a1);
                r += get_result(color6, color5, color4, color_b1);
                r += get_result(color6, color5, color_a2, color_s1);
                r += get_result(color6, color5, color_b2, color_s2);
                let p = if r > 0 {
                    color6
                } else if r < 0 {
                    color5
                } else {
                    interpolate(color5, color6)
                };
                product1b = p;
                product2b = p;
            } else {
                product2b = if color6 == color3
                    && color3 == color_a1
                    && color2 != color_a2
                    && color3 != color_a0
                {
                    q_interpolate(color3, color3, color3, color2)
                } else if color5 == color2
                    && color2 == color_a2
                    && color_a1 != color3
                    && color2 != color_a3
                {
                    q_interpolate(color2, color2, color2, color3)
                } else {
                    interpolate(color2, color3)
                };

                product1b = if color6 == color3
                    && color6 == color_b1
                    && color5 != color_b2
                    && color6 != color_b0
                {
                    q_interpolate(color6, color6, color6, color5)
                } else if color5 == color2
                    && color5 == color_b2
                    && color_b1 != color6
                    && color5 != color_b3
                {
                    q_interpolate(color6, color5, color5, color5)
                } else {
                    interpolate(color5, color6)
                };
            }

            product2a = if (color5 == color3
                && color2 != color6
                && color4 == color5
                && color5 != color_a2)
                || (color5 == color1
                    && color6 == color5
                    && color4 != color2
                    && color5 != color_a0)
            {
                interpolate(color2, color5)
            } else {
                color2
            };

            product1a = if (color2 == color6
                && color5 != color3
                && color1 == color2
                && color2 != color_b2)
                || (color4 == color2
                    && color3 == color2
                    && color1 != color5
                    && color2 != color_b0)
            {
                interpolate(color2, color5)
            } else {
                color5
            };

            put4(
                output,
                (y - ys.start) * 2 * outpitch + 2 * x,
                outpitch,
                [product1a, product1b, product2a, product2b],
            );
        }
    }
}

fn super_eagle(s: &[u32], base: usize, output: &mut [u32], outpitch: usize, w: usize, ys: Range<usize>) {
    let nl = w;
    for y in ys.clone() {
        for x in 0..w {
            let b = base + y * w + x;
            let color_b1 = s[b - nl];
            let color_b2 = s[b - nl + 1];
            let color4 = s[b - 1];
            let color5 = s[b];
            let color6 = s[b + 1];
            let color_s2 = s[b + 2];
            let color1 = s[b + nl - 1];
            let color2 = s[b + nl];
            let color3 = s[b + nl + 1];
            let color_s1 = s[b + nl + 2];
            let color_a1 = s[b + 2 * nl];
            let color_a2 = s[b + 2 * nl + 1];

            let (mut product1a, mut product1b, mut product2a, mut product2b);

            if color2 == color6 && color5 != color3 {
                product1b = color2;
                product2a = color2;
                if color1 == color2 || color6 == color_b2 {
                    product1a = interpolate(color2, color5);
                    product1a = interpolate(color2, product1a);
                } else {
                    product1a = interpolate(color5, color6);
                }
                if color6 == color_s2 || color2 == color_a1 {
                    product2b = interpolate(color2, color3);
                    product2b = interpolate(color2, product2b);
                } else {
                    product2b = interpolate(color2, color3);
                }
            } else if color5 == color3 && color2 != color6 {
                product2b = color5;
                product1a = color5;
                if color_b1 == color5 || color3 == color_s1 {
                    product1b = interpolate(color5, color6);
                    product1b = interpolate(color5, product1b);
                } else {
                    product1b = interpolate(color5, color6);
                }
                if color3 == color_a2 || color4 == color5 {
                    product2a = interpolate(color5, color2);
                    product2a = interpolate(color5, product2a);
                } else {
                    product2a = interpolate(color2, color3);
                }
            } else if color5 == color3 && color2 == color6 {
                let mut r = 0;
                r += get_result(color6, color5, color1, color_a1);
                r += get_result(color6, color5, color4, color_b1);
                r += get_result(color6, color5, color_a2, color_s1);
                r += get_result(color6, color5, color_b2, color_s2);
                if r > 0 {
                    product1b = color2;
                    product2a = color2;
                    product1a = interpolate(color5, color6);
                    product2b = product1a;
                } else if r < 0 {
                    product2b = color5;
                    product1a = color5;
                    product1b = interpolate(color5, color6);
                    product2a = product1b;
                } else {
                    product2b = color5;
                    product1a = color5;
                    product1b = color2;
                    product2a = color2;
                }
            } else {
                product2b = interpolate(color2, color6);
                product1a = product2b;
                product2b = q_interpolate(color3, color3, color3, product2b);
                product1a = q_interpolate(color5, color5, color5, product1a);

                product2a = interpolate(color5, color3);
                product1b = product2a;
                product2a = q_interpolate(color2, color2, color2, product2a);
                product1b = q_interpolate(color6, color6, color6, product1b);
            }

            put4(
                output,
                (y - ys.start) * 2 * outpitch + 2 * x,
                outpitch,
                [product1a, product1b, product2a, product2b],
            );
        }
    }
}

fn sai2x(s: &[u32], base: usize, output: &mut [u32], outpitch: usize, w: usize, ys: Range<usize>) {
    let nl = w;
    for y in ys.clone() {
        for x in 0..w {
            let b = base + y * w + x;
            let color_i = s[b - nl - 1];
            let color_e = s[b - nl];
            let color_f = s[b - nl + 1];
            let color_j = s[b - nl + 2];
            let color_g = s[b - 1];
            let color_a = s[b];
            let color_b = s[b + 1];
            let color_k = s[b + 2];
            let color_h = s[b + nl - 1];
            let color_c = s[b + nl];
            let color_d = s[b + nl + 1];
            let color_l = s[b + nl + 2];
            let color_m = s[b + 2 * nl - 1];
            let color_n = s[b + 2 * nl];
            let color_o = s[b + 2 * nl + 1];
            let _color_p = s[b + 2 * nl + 2]; // read but unused in the C++ too

            let (product, product1, product2);

            if color_a == color_d && color_b != color_c {
                product = if (color_a == color_e && color_b == color_l)
                    || (color_a == color_c
                        && color_a == color_f
                        && color_b != color_e
                        && color_b == color_j)
                {
                    color_a
                } else {
                    interpolate(color_a, color_b)
                };
                product1 = if (color_a == color_g && color_c == color_o)
                    || (color_a == color_b
                        && color_a == color_h
                        && color_g != color_c
                        && color_c == color_m)
                {
                    color_a
                } else {
                    interpolate(color_a, color_c)
                };
                product2 = color_a;
            } else if color_b == color_c && color_a != color_d {
                product = if (color_b == color_f && color_a == color_h)
                    || (color_b == color_e
                        && color_b == color_d
                        && color_a != color_f
                        && color_a == color_i)
                {
                    color_b
                } else {
                    interpolate(color_a, color_b)
                };
                product1 = if (color_c == color_h && color_a == color_f)
                    || (color_c == color_g
                        && color_c == color_d
                        && color_a != color_h
                        && color_a == color_i)
                {
                    color_c
                } else {
                    interpolate(color_a, color_c)
                };
                product2 = color_b;
            } else if color_a == color_d && color_b == color_c {
                if color_a == color_b {
                    product = color_a;
                    product1 = color_a;
                    product2 = color_a;
                } else {
                    product1 = interpolate(color_a, color_c);
                    product = interpolate(color_a, color_b);
                    let mut r = 0;
                    r += get_result(color_a, color_b, color_g, color_e);
                    r += get_result2(color_b, color_a, color_k, color_f);
                    r += get_result2(color_b, color_a, color_h, color_n);
                    r += get_result(color_a, color_b, color_l, color_o);
                    product2 = if r > 0 {
                        color_a
                    } else if r < 0 {
                        color_b
                    } else {
                        q_interpolate(color_a, color_b, color_c, color_d)
                    };
                }
            } else {
                product2 = q_interpolate(color_a, color_b, color_c, color_d);
                product = if color_a == color_c
                    && color_a == color_f
                    && color_b != color_e
                    && color_b == color_j
                {
                    color_a
                } else if color_b == color_e
                    && color_b == color_d
                    && color_a != color_f
                    && color_a == color_i
                {
                    color_b
                } else {
                    interpolate(color_a, color_b)
                };
                product1 = if color_a == color_b
                    && color_a == color_h
                    && color_g != color_c
                    && color_c == color_m
                {
                    color_a
                } else if color_c == color_g
                    && color_c == color_d
                    && color_a != color_h
                    && color_a == color_i
                {
                    color_c
                } else {
                    interpolate(color_a, color_c)
                };
            }

            put4(
                output,
                (y - ys.start) * 2 * outpitch + 2 * x,
                outpitch,
                [color_a, product, product1, product2],
            );
        }
    }
}
