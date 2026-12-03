//! HQ2x (bsnes/filter/hq2x.cpp).

const DIFF_OFFSET: u32 = (0x440 << 21) + (0x207 << 11) + 0x407;
const DIFF_MASK: u32 = (0x380 << 21) + (0x1f0 << 11) + 0x3f0;

#[rustfmt::skip]
static HQ_TABLE: [u8; 256] = [
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 15, 12, 5,  3, 17, 13,
  4, 4, 6, 18, 4, 4, 6, 18, 5,  3, 12, 12, 5,  3,  1, 12,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 17, 13, 5,  3, 16, 14,
  4, 4, 6, 18, 4, 4, 6, 18, 5,  3, 16, 12, 5,  3,  1, 14,
  4, 4, 6,  2, 4, 4, 6,  2, 5, 19, 12, 12, 5, 19, 16, 12,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 16, 12, 5,  3, 16, 12,
  4, 4, 6,  2, 4, 4, 6,  2, 5, 19,  1, 12, 5, 19,  1, 14,
  4, 4, 6,  2, 4, 4, 6, 18, 5,  3, 16, 12, 5, 19,  1, 14,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 15, 12, 5,  3, 17, 13,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 16, 12, 5,  3, 16, 12,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 17, 13, 5,  3, 16, 14,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 16, 13, 5,  3,  1, 14,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 16, 12, 5,  3, 16, 13,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 16, 12, 5,  3,  1, 12,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3, 16, 12, 5,  3,  1, 14,
  4, 4, 6,  2, 4, 4, 6,  2, 5,  3,  1, 12, 5,  3,  1, 14,
];

const fn make_yuv() -> [u32; 32768] {
    let mut t = [0u32; 32768];
    // float constants evaluated in single precision, then promoted (as in the C++)
    let ky = (0.25f32 * (63.5f32 / 48.0f32)) as f64;
    let ku = (7.5f32 / 7.0f32) as f64;
    let kv = (7.5f32 / 6.0f32) as f64;
    let mut i = 0;
    while i < 32768 {
        let rr = (i & 31) as u32;
        let gg = ((i >> 5) & 31) as u32;
        let bb = ((i >> 10) & 31) as u32;
        let r = ((rr << 3) | (rr >> 2)) as f64;
        let g = ((gg << 3) | (gg >> 2)) as f64;
        let b = ((bb << 3) | (bb >> 2)) as f64;
        let y = (r + g + b) * ky;
        let u = ((r - b) * 0.25 + 128.0) * ku;
        let v = ((g * 2.0 - r - b) * 0.125 + 128.0) * kv;
        t[i] = ((y as u32) << 21).wrapping_add((u as u32) << 11).wrapping_add(v as u32);
        i += 1;
    }
    t
}

static YUV: [u32; 32768] = make_yuv();

const fn make_rotate() -> [u8; 256] {
    let mut t = [0u8; 256];
    let mut n = 0usize;
    while n < 256 {
        t[n] = (((n >> 2) & 0x11)
            | ((n << 2) & 0x88)
            | ((n & 0x01) << 5)
            | ((n & 0x08) << 3)
            | ((n & 0x10) >> 3)
            | ((n & 0x80) >> 5)) as u8;
        n += 1;
    }
    t
}

static ROTATE: [u8; 256] = make_rotate();

#[inline(always)]
fn yuv(c: u16) -> u32 {
    YUV[(c & 0x7fff) as usize]
}

#[inline(always)]
fn same(x: u16, y: u16) -> bool {
    (yuv(x).wrapping_sub(yuv(y)).wrapping_add(DIFF_OFFSET) & DIFF_MASK) == 0
}

#[inline(always)]
fn diff(x: u32, y: u16) -> u8 {
    (x.wrapping_sub(yuv(y)) & DIFF_MASK != 0) as u8
}

#[inline(always)]
fn grow(n: u32) -> u32 {
    (n | (n << 16)) & 0x03e07c1f
}

#[inline(always)]
fn pack(n: u32) -> u16 {
    let n = n & 0x03e07c1f;
    (n | (n >> 16)) as u16
}

#[inline(always)]
fn blend1(a: u16, b: u16) -> u16 {
    let (a, b) = (grow(a as u32), grow(b as u32));
    pack(a.wrapping_mul(3).wrapping_add(b) >> 2)
}
#[inline(always)]
fn blend2(a: u16, b: u16, c: u16) -> u16 {
    let (a, b, c) = (grow(a as u32), grow(b as u32), grow(c as u32));
    pack(a.wrapping_mul(2).wrapping_add(b).wrapping_add(c) >> 2)
}
#[inline(always)]
fn blend3(a: u16, b: u16, c: u16) -> u16 {
    let (a, b, c) = (grow(a as u32), grow(b as u32), grow(c as u32));
    pack(a.wrapping_mul(5).wrapping_add(b.wrapping_mul(2)).wrapping_add(c) >> 3)
}
#[inline(always)]
fn blend4(a: u16, b: u16, c: u16) -> u16 {
    let (a, b, c) = (grow(a as u32), grow(b as u32), grow(c as u32));
    pack(a.wrapping_mul(6).wrapping_add(b).wrapping_add(c) >> 3)
}
#[inline(always)]
fn blend5(a: u16, b: u16, c: u16) -> u16 {
    let (a, b, c) = (grow(a as u32), grow(b as u32), grow(c as u32));
    pack(a.wrapping_mul(2).wrapping_add(b.wrapping_add(c).wrapping_mul(3)) >> 3)
}
#[inline(always)]
fn blend6(a: u16, b: u16, c: u16) -> u16 {
    let (a, b, c) = (grow(a as u32), grow(b as u32), grow(c as u32));
    pack(a.wrapping_mul(14).wrapping_add(b).wrapping_add(c) >> 4)
}

#[inline(always)]
fn blend(rule: u8, e: u16, a: u16, b: u16, d: u16, f: u16, h: u16) -> u16 {
    match rule {
        1 => blend1(e, a),
        2 => blend1(e, d),
        3 => blend1(e, b),
        4 => blend2(e, d, b),
        5 => blend2(e, a, b),
        6 => blend2(e, a, d),
        7 => blend3(e, b, d),
        8 => blend3(e, d, b),
        9 => blend4(e, d, b),
        10 => blend5(e, d, b),
        11 => blend6(e, d, b),
        12 => if same(b, d) { blend2(e, d, b) } else { e },
        13 => if same(b, d) { blend5(e, d, b) } else { e },
        14 => if same(b, d) { blend6(e, d, b) } else { e },
        15 => if same(b, d) { blend2(e, d, b) } else { blend1(e, a) },
        16 => if same(b, d) { blend4(e, d, b) } else { blend1(e, a) },
        17 => if same(b, d) { blend5(e, d, b) } else { blend1(e, a) },
        18 => if same(b, f) { blend3(e, b, d) } else { blend1(e, d) },
        19 => if same(d, h) { blend3(e, d, b) } else { blend1(e, b) },
        _ => e,
    }
}

#[inline(always)]
fn pal(palette: &[u32; 32768], c: u16) -> u32 {
    palette[(c & 0x7fff) as usize]
}

pub(crate) fn render(
    palette: &[u32; 32768],
    output: &mut [u32],
    outpitch: usize,
    input: &[u16],
    pitch: usize,
    w: usize,
    h: usize,
    ys: std::ops::Range<usize>,
) {
    assert!(outpitch >= 2 * w);
    for y in ys.clone() {
        let row = y * pitch;
        let prev = if y == 0 { row } else { row - pitch };
        let next = if y == h - 1 { row } else { row + pitch };
        let up = &input[prev..prev + w];
        let cur = &input[row..row + w];
        let down = &input[next..next + w];
        let a0 = (y - ys.start) * outpitch * 2;
        let (lo, hi) = output.split_at_mut(a0 + outpitch);
        let o0 = &mut lo[a0..a0 + 2 * w];
        let o1 = &mut hi[..2 * w];

        o0[0] = 0;
        o0[1] = 0;
        o1[0] = 0;
        o1[1] = 0;

        for x in 1..w.saturating_sub(1) {
            let a = up[x - 1];
            let b = up[x];
            let c = up[x + 1];
            let d = cur[x - 1];
            let e = cur[x];
            let f = cur[x + 1];
            let g = down[x - 1];
            let hh = down[x];
            let i = down[x + 1];
            let ee = yuv(e).wrapping_add(DIFF_OFFSET);

            let mut pattern = diff(ee, a)
                | diff(ee, b) << 1
                | diff(ee, c) << 2
                | diff(ee, d) << 3
                | diff(ee, f) << 4
                | diff(ee, g) << 5
                | diff(ee, hh) << 6
                | diff(ee, i) << 7;

            o0[2 * x] = pal(palette, blend(HQ_TABLE[pattern as usize], e, a, b, d, f, hh));
            pattern = ROTATE[pattern as usize];
            o0[2 * x + 1] = pal(palette, blend(HQ_TABLE[pattern as usize], e, c, f, b, hh, d));
            pattern = ROTATE[pattern as usize];
            o1[2 * x + 1] = pal(palette, blend(HQ_TABLE[pattern as usize], e, i, hh, f, d, b));
            pattern = ROTATE[pattern as usize];
            o1[2 * x] = pal(palette, blend(HQ_TABLE[pattern as usize], e, g, d, hh, b, f));
        }

        // right border: the C++ writes zeros at the position following the last processed pixel
        let last = 2 * w.saturating_sub(1).max(1);
        for o in [&mut *o0, &mut *o1] {
            if let Some(s) = o.get_mut(last..last + 2) {
                s.fill(0);
            }
        }
    }
}
