//! Readable HLE checks with values derived by hand from the bsnes C/C++ math.

use necdsp::{Dsp1, Dsp2, Dsp4, St0010};

fn dsp1_cmd(d: &mut Dsp1, cmd: u8, input: &[i16], outputs: usize) -> Vec<i16> {
    d.write(0, cmd);
    for &w in input {
        d.write(0, w as u8);
        d.write(0, (w as u16 >> 8) as u8);
    }
    (0..outputs)
        .map(|_| {
            let lo = d.read(0, 0) as u16;
            let hi = d.read(0, 0) as u16;
            (lo | hi << 8) as i16
        })
        .collect()
}

#[test]
fn dsp1_multiply() {
    let mut d = Dsp1::new();
    // Product = Multiplicand * Multiplier >> 15
    assert_eq!(dsp1_cmd(&mut d, 0x00, &[0x4000, 0x4000], 1), [0x2000]);
    assert_eq!(dsp1_cmd(&mut d, 0x00, &[-0x8000, 0x7fff], 1), [-0x7fff]);
    assert_eq!(dsp1_cmd(&mut d, 0x00, &[0x1234, -0x2000], 1), [((0x1234 * -0x2000) >> 15) as i16]);
    // 0x20: +1
    assert_eq!(dsp1_cmd(&mut d, 0x20, &[0x4000, 0x4000], 1), [0x2001]);
    // after completion DR reads the "valid command completion" 0x80 (8-bit mode)
    assert_eq!(d.read(0, 0), 0x80);
}

#[test]
fn dsp1_inverse() {
    let mut d = Dsp1::new();
    // Coefficient 0x4000 (=0.5), exponent 0 -> special case 0x7fff * 2^1
    assert_eq!(dsp1_cmd(&mut d, 0x10, &[0x4000, 0], 2), [0x7fff, 1]);
    // Negative special case: -0x4000 -> -0x4000, exponent 1 - (0 - 1) = 2
    assert_eq!(dsp1_cmd(&mut d, 0x10, &[-0x4000, 0], 2), [-0x4000, 2]);
    // division by zero
    assert_eq!(dsp1_cmd(&mut d, 0x10, &[0, 5], 2), [0x7fff, 0x2f]);
    // 0x2000 normalizes to 0x4000 with exponent -1 -> 0x7fff * 2^2
    assert_eq!(dsp1_cmd(&mut d, 0x10, &[0x2000, 0], 2), [0x7fff, 2]);
}

#[test]
fn dsp1_triangle_sin_cos() {
    let mut d = Dsp1::new();
    // angle 0x4000 (90 deg): sin = SinTable[0x40] = 0x7fff, cos = SinTable[0x80] = 0
    assert_eq!(dsp1_cmd(&mut d, 0x04, &[0x4000, 0x7fff], 2), [0x7ffe, 0]);
    // angle 0: sin 0, cos 0x7fff
    assert_eq!(dsp1_cmd(&mut d, 0x04, &[0, 0x4000], 2), [0, 0x3fff]);
    // angle 0x2000 (45 deg): sin = cos = 0x5a82 -> 0x5a82 * 0x4000 >> 15 = 0x2d41
    assert_eq!(dsp1_cmd(&mut d, 0x04, &[0x2000, 0x4000], 2), [0x2d41, 0x2d41]);
    // angle -0x4000: sin = -0x7fff, cos = SinTable[0x80] = 0
    assert_eq!(dsp1_cmd(&mut d, 0x04, &[-0x4000, 0x7fff], 2), [-0x7fff, 0]);
}

#[test]
fn dsp1_radius_and_status() {
    let mut d = Dsp1::new();
    // (X^2+Y^2+Z^2) << 1, low/high
    let r: i32 = (300 * 300 + 400 * 400 + 1200 * 1200) << 1;
    assert_eq!(dsp1_cmd(&mut d, 0x08, &[300, 400, 1200], 2), [r as i16, (r >> 16) as i16]);
    // SR: every other read returns 0, otherwise RQM|DRC (8-bit idle)
    assert_eq!(d.read(1, 0), 0x00);
    assert_eq!(d.read(1, 0), 0x84);
}

#[test]
fn st0010_multiply_sort_and_angle() {
    let mut st = St0010::new();
    let ww = |st: &mut St0010, a: u32, v: u16| {
        st.write(a, v as u8);
        st.write(a + 1, (v >> 8) as u8);
    };
    let run = |st: &mut St0010, op: u8| {
        st.write(0x20, op);
        st.write(0x21, 0x80);
        assert_eq!(st.read(0x21, 0) & 0x80, 0);
    };

    // op 06: product = a * b << 1 (32-bit at 0x10)
    ww(&mut st, 0x0000, 0x1234);
    ww(&mut st, 0x0002, (-2i16) as u16);
    run(&mut st, 0x06);
    let p = u32::from_le_bytes([st.ram[0x10], st.ram[0x11], st.ram[0x12], st.ram[0x13]]);
    assert_eq!(p as i32, 0x1234 * -2 * 2);

    // op 02: sort places descending, drivers follow; also via the mirrored 0x7xxx window
    ww(&mut st, 0x7024, 3);
    for (i, (place, driver)) in [(1u16, 10u16), (3, 30), (2, 20)].iter().enumerate() {
        ww(&mut st, 0x40 + 2 * i as u32, *place);
        ww(&mut st, 0x80 + 2 * i as u32, *driver);
    }
    run(&mut st, 0x02);
    let rd = |st: &St0010, a: usize| u16::from_le_bytes([st.ram[a], st.ram[a + 1]]);
    assert_eq!([rd(&st, 0x40), rd(&st, 0x42), rd(&st, 0x44)], [3, 2, 1]);
    assert_eq!([rd(&st, 0x80), rd(&st, 0x82), rd(&st, 0x84)], [30, 20, 10]);

    // op 01: (1,0): quadrant 0 + 0x4000 (y1 == 0), theta = (arctan[0][1] << 8) ^ 0x4000 = 0xc000
    ww(&mut st, 0x0000, 1);
    ww(&mut st, 0x0002, 0);
    run(&mut st, 0x01);
    assert_eq!(rd(&st, 0x04), 0x4000);
    assert_eq!(rd(&st, 0x10), 0xc000);

    // op 04: vector length
    ww(&mut st, 0x0000, 3);
    ww(&mut st, 0x0002, 4);
    run(&mut st, 0x04);
    assert_eq!(rd(&st, 0x10), 5);
}

#[test]
fn dsp2_smoke() {
    let mut d = Dsp2::new();
    // op 09: 16x16 unsigned multiply
    for b in [0x09, 0x34, 0x12, 0x78, 0x56] {
        d.write(0, b);
    }
    let out: Vec<u8> = (0..4).map(|_| d.read(0, 0)).collect();
    assert_eq!(u32::from_le_bytes(out.try_into().unwrap()), 0x1234 * 0x5678);
    assert_eq!(d.read(0, 0), 0xff); // nothing pending
    assert_eq!(d.read(1, 0), 0x00); // SR

    // op 06: reverse bitmap (nibble-swapped, reversed order)
    for b in [0x06, 0x02, 0x12, 0x34] {
        d.write(0, b);
    }
    assert_eq!([d.read(0, 0), d.read(0, 0)], [0x43, 0x21]);

    // op 03 + op 05: transparency overlay with color 0
    for b in [0x03, 0x00, 0x05, 0x01, 0xab, 0x0c] {
        d.write(0, b);
    }
    assert_eq!(d.read(0, 0), 0xab & 0xf0 | 0x0c);
}

#[test]
fn dsp4_smoke() {
    let mut d = Dsp4::new();
    assert_eq!(d.read(1, 0), 0x80);
    let words = |d: &mut Dsp4, ws: &[u16]| {
        for &w in ws {
            d.write(0, w as u8);
            d.write(0, (w >> 8) as u8);
        }
    };
    // command 0x0000: multiply (multiplier, multiplicand) -> 32-bit product
    words(&mut d, &[0x0000, 0x0100, 0x0200]);
    let out: Vec<u8> = (0..4).map(|_| d.read(0, 0)).collect();
    assert_eq!(out, [0x00, 0x00, 0x02, 0x00]);
    words(&mut d, &[0x0000, (-3i16) as u16, 0x0100]);
    let out: Vec<u8> = (0..4).map(|_| d.read(0, 0)).collect();
    assert_eq!(i32::from_le_bytes(out.try_into().unwrap()), -0x300);

    // command 0x000a: OP0A lookup of nibbles of the second word
    words(&mut d, &[0x000a, 0, 0x1234, 0]);
    let out: Vec<u16> = (0..4)
        .map(|_| d.read(0, 0) as u16 | (d.read(0, 0) as u16) << 8)
        .collect();
    // out1a = V[2], out2a = V[1], out3a = V[4], out4a = V[3]
    assert_eq!(out, [0x0060, 0x0030, 0x00c0, 0x0090]);

    // OAM: 0x0005 clear, 0x000e row max 16, 0x000b set one 8x8 sprite at (10,20), 0x0006 transfer
    words(&mut d, &[0x0005, 0x000e, 0x000b, 10, 20, 0x1234]);
    let out: Vec<u8> = (0..6).map(|_| d.read(0, 0)).collect();
    assert_eq!(out, [1, 0, 10, 20, 0x34, 0x12]);
    words(&mut d, &[0x0006]);
    let out: Vec<u8> = (0..32).map(|_| d.read(0, 0)).collect();
    assert_eq!(out, [0u8; 32]); // on-screen, 8x8 -> both attribute bits 0
}
