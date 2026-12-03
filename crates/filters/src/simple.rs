//! None, Scanlines (light/dark/black), Pixellate2x, Scale2x and LQ2x.

const fn make_adjust(factor: f64) -> [u16; 32768] {
    let mut t = [0u16; 32768];
    let mut i = 0;
    while i < 32768 {
        // uint8_t r = ...; r *= 0.666;  (double multiply, truncating conversion)
        let r = ((((i >> 10) & 31) as f64) * factor) as u8 as u16;
        let g = ((((i >> 5) & 31) as f64) * factor) as u8 as u16;
        let b = ((((i) & 31) as f64) * factor) as u8 as u16;
        t[i] = (r << 10) + (g << 5) + b;
        i += 1;
    }
    t
}

pub(crate) static ADJUST_LIGHT: [u16; 32768] = make_adjust(0.666);
pub(crate) static ADJUST_DARK: [u16; 32768] = make_adjust(0.333);

#[inline(always)]
fn pal(palette: &[u32; 32768], c: u16) -> u32 {
    palette[(c & 0x7fff) as usize]
}

/// Mutable views of two output rows starting at `a` and `b` (`b >= a + len`).
#[inline(always)]
fn two_rows(output: &mut [u32], a: usize, b: usize, len: usize) -> (&mut [u32], &mut [u32]) {
    let (lo, hi) = output.split_at_mut(b);
    (&mut lo[a..a + len], &mut hi[..len])
}

pub(crate) fn none(
    palette: &[u32; 32768],
    output: &mut [u32],
    outpitch: usize,
    input: &[u16],
    pitch: usize,
    w: usize,
    h: usize,
) {
    for y in 0..h {
        let src = &input[y * pitch..y * pitch + w];
        let dst = &mut output[y * outpitch..y * outpitch + w];
        for (d, &s) in dst.iter_mut().zip(src) {
            *d = pal(palette, s);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn scanlines(
    palette: &[u32; 32768],
    output: &mut [u32],
    outpitch: usize,
    input: &[u16],
    pitch: usize,
    w: usize,
    h: usize,
    adjust: Option<&[u16; 32768]>,
) {
    assert!(outpitch >= w);
    for y in 0..h {
        let src = &input[y * pitch..y * pitch + w];
        let (o0, o1) = two_rows(output, y * outpitch * 2, y * outpitch * 2 + outpitch, w);
        for x in 0..w {
            let color = src[x];
            o0[x] = pal(palette, color);
            o1[x] = match adjust {
                Some(adj) => pal(palette, adj[(color & 0x7fff) as usize]),
                None => 0,
            };
        }
    }
}

pub(crate) fn pixellate2x(
    palette: &[u32; 32768],
    output: &mut [u32],
    outpitch: usize,
    input: &[u16],
    pitch: usize,
    w: usize,
    h: usize,
) {
    // Literal port of the C++ pointer walk (including its hard-coded 512-pixel row advance).
    let outpitch = outpitch as isize;
    let mut out0: isize = 0;
    let mut out1: isize = outpitch;
    let mut put = |pos: isize, p: u32| {
        if let Some(d) = usize::try_from(pos).ok().and_then(|i| output.get_mut(i)) {
            *d = p;
        }
    };
    let dbl_h = h <= 240;
    for y in 0..h {
        let src = &input[y * pitch..y * pitch + w];
        for &c in src {
            let p = pal(palette, c);
            put(out0, p);
            out0 += 1;
            if dbl_h {
                put(out1, p);
                out1 += 1;
            }
            if w > 256 {
                continue;
            }
            put(out0, p);
            out0 += 1;
            if dbl_h {
                put(out1, p);
                out1 += 1;
            }
        }
        if dbl_h {
            out0 += outpitch + outpitch - 512;
            out1 += outpitch + outpitch - 512;
        } else {
            out0 += outpitch - 512;
        }
    }
}

/// Scale2x, and LQ2x (`lq == true`, which blends instead of copying the matched neighbor).
#[allow(clippy::too_many_arguments)]
pub(crate) fn scale2x(
    palette: &[u32; 32768],
    output: &mut [u32],
    outpitch: usize,
    input: &[u16],
    pitch: usize,
    w: usize,
    h: usize,
    ys: std::ops::Range<usize>,
    lq: bool,
) {
    assert!(outpitch >= 2 * w);
    #[inline(always)]
    fn lq_blend(palette: &[u32; 32768], c: u16, a: u16) -> u32 {
        let (c, a) = (c as i32, a as i32);
        palette[(((c + a - ((c ^ a) & 0x0421)) >> 1) & 0x7fff) as usize]
    }
    for y in ys.clone() {
        let row = y * pitch;
        let prev = if y == 0 { row } else { row - pitch };
        let next = if y == h - 1 { row } else { row + pitch };
        let cur = &input[row..row + w];
        let up = &input[prev..prev + w];
        let down = &input[next..next + w];
        let a0 = (y - ys.start) * outpitch * 2;
        let (o0, o1) = two_rows(output, a0, a0 + outpitch, 2 * w);
        for x in 0..w {
            let a = up[x];
            let b = if x > 0 { cur[x - 1] } else { cur[x] };
            let c = cur[x];
            let d = if x < w - 1 { cur[x + 1] } else { cur[x] };
            let e = down[x];
            let cc = pal(palette, c);
            let (p0, p1, p2, p3);
            if a != e && b != d {
                if lq {
                    p0 = if a == b { lq_blend(palette, c, a) } else { cc };
                    p1 = if a == d { lq_blend(palette, c, a) } else { cc };
                    p2 = if e == b { lq_blend(palette, c, e) } else { cc };
                    p3 = if e == d { lq_blend(palette, c, e) } else { cc };
                } else {
                    p0 = if a == b { pal(palette, a) } else { cc };
                    p1 = if a == d { pal(palette, a) } else { cc };
                    p2 = if e == b { pal(palette, e) } else { cc };
                    p3 = if e == d { pal(palette, e) } else { cc };
                }
            } else {
                (p0, p1, p2, p3) = (cc, cc, cc, cc);
            }
            o0[2 * x] = p0;
            o0[2 * x + 1] = p1;
            o1[2 * x] = p2;
            o1[2 * x + 1] = p3;
        }
    }
}
