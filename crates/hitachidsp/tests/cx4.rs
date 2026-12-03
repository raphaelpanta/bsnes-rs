//! Cx4 HLE tests: expected values computed from the C++ formulas in
//! sfc/coprocessor/cx4/{cx4,opcodes}.cpp.

use hitachidsp::{Cx4, Cx4Host};

struct Host {
    mdr: u8,
    reads: Vec<u32>,
}

impl Cx4Host for Host {
    fn bus_read(&mut self, addr: u32) -> u8 {
        self.reads.push(addr);
        (addr as u8) ^ 0x5a
    }
    fn cpu_mdr(&self) -> u8 {
        self.mdr
    }
}

fn host() -> Host {
    Host { mdr: 0xa5, reads: vec![] }
}

fn set_r(cx: &mut Cx4, h: &mut Host, r: u16, v: u32) {
    for i in 0..3 {
        cx.write(h, 0x1f80 + r as u32 * 3 + i, (v >> (8 * i)) as u8);
    }
}

fn get_r(cx: &mut Cx4, h: &mut Host, r: u16) -> u32 {
    (0..3).map(|i| (cx.read(h, 0x1f80 + r as u32 * 3 + i, 0) as u32) << (8 * i)).sum()
}

fn setw(cx: &mut Cx4, h: &mut Host, a: u32, v: u16) {
    cx.write(h, a, v as u8);
    cx.write(h, a + 1, (v >> 8) as u8);
}

fn getw(cx: &mut Cx4, h: &mut Host, a: u32) -> u16 {
    cx.read(h, a, 0) as u16 | (cx.read(h, a + 1, 0) as u16) << 8
}

fn cmd(cx: &mut Cx4, h: &mut Host, c: u8) {
    cx.write(h, 0x1f4f, c);
}

#[test]
fn memory_map_and_open_bus() {
    let (mut cx, mut h) = (Cx4::new(), host());
    cx.power();
    cx.write(&mut h, 0x6123, 0x44);
    assert_eq!(cx.ram[0x123], 0x44);
    assert_eq!(cx.read(&mut h, 0x0123, 0), 0x44);
    assert_eq!(cx.read(&mut h, 0x1000, 0), 0xa5); // unmapped -> cpu.r.mdr
    cx.write(&mut h, 0x1f20, 0x77);
    assert_eq!(cx.reg[0x20], 0x77);
}

#[test]
fn multiply_and_square() {
    let (mut cx, mut h) = (Cx4::new(), host());
    set_r(&mut cx, &mut h, 0, 0xfffffe); // -2
    set_r(&mut cx, &mut h, 1, 0x000010); // 16
    cmd(&mut cx, &mut h, 0x25);
    assert_eq!(get_r(&mut cx, &mut h, 0), 0xffffe0);
    assert_eq!(get_r(&mut cx, &mut h, 1), 0xffffff);

    set_r(&mut cx, &mut h, 0, 0x001000);
    cmd(&mut cx, &mut h, 0x54);
    assert_eq!(get_r(&mut cx, &mut h, 1), 0x000000);
    assert_eq!(get_r(&mut cx, &mut h, 2), 0x000001);
}

#[test]
fn pythagorean_distance_vector_length() {
    let (mut cx, mut h) = (Cx4::new(), host());
    setw(&mut cx, &mut h, 0x1f80, 3);
    setw(&mut cx, &mut h, 0x1f83, 4);
    cmd(&mut cx, &mut h, 0x15);
    assert_eq!(getw(&mut cx, &mut h, 0x1f80), 5);

    // op1f: atan(1)/(2pi)*512 = 64
    setw(&mut cx, &mut h, 0x1f80, 100);
    setw(&mut cx, &mut h, 0x1f83, 100);
    cmd(&mut cx, &mut h, 0x1f);
    assert_eq!(getw(&mut cx, &mut h, 0x1f86), 0x40);
    // x<0: +0x100 ; y/x = 1 -> 64 + 256
    setw(&mut cx, &mut h, 0x1f80, (-100i16) as u16);
    setw(&mut cx, &mut h, 0x1f83, (-100i16) as u16);
    cmd(&mut cx, &mut h, 0x1f);
    assert_eq!(getw(&mut cx, &mut h, 0x1f86), 0x140);
    // x == 0, y <= 0 -> 0x180
    setw(&mut cx, &mut h, 0x1f80, 0);
    setw(&mut cx, &mut h, 0x1f83, 0);
    cmd(&mut cx, &mut h, 0x1f);
    assert_eq!(getw(&mut cx, &mut h, 0x1f86), 0x180);

    // op0d: len(3,4)=5, dist 10 -> tan 2 -> y=(int16)(8*0.99)=7, x=(int16)(6*0.98)=5
    setw(&mut cx, &mut h, 0x1f80, 3);
    setw(&mut cx, &mut h, 0x1f83, 4);
    setw(&mut cx, &mut h, 0x1f86, 10);
    cmd(&mut cx, &mut h, 0x0d);
    assert_eq!(getw(&mut cx, &mut h, 0x1f89), 5);
    assert_eq!(getw(&mut cx, &mut h, 0x1f8c), 7);
}

#[test]
fn propulsion_and_transform_coords() {
    let (mut cx, mut h) = (Cx4::new(), host());
    // op05: (0x10000 / readw(0x1f83)) * readw(0x1f81) >> 8
    cx.write(&mut h, 0x1f81, 0x10);
    cx.write(&mut h, 0x1f82, 0x00);
    setw(&mut cx, &mut h, 0x1f83, 2);
    cmd(&mut cx, &mut h, 0x05);
    assert_eq!(getw(&mut cx, &mut h, 0x1f80), 0x800);

    // op2d with no rotation: x,y scaled by scale/256
    let mut cx = Cx4::new();
    setw(&mut cx, &mut h, 0x1f81, 100);
    setw(&mut cx, &mut h, 0x1f84, (-50i16) as u16);
    setw(&mut cx, &mut h, 0x1f87, 7);
    cx.write(&mut h, 0x1f89, 0);
    cx.write(&mut h, 0x1f8a, 0);
    cx.write(&mut h, 0x1f8b, 0);
    setw(&mut cx, &mut h, 0x1f90, 0x200);
    cmd(&mut cx, &mut h, 0x2d);
    assert_eq!(getw(&mut cx, &mut h, 0x1f80) as i16, 200);
    assert_eq!(getw(&mut cx, &mut h, 0x1f83) as i16, -100);
}

#[test]
fn triangle_uses_sin_table() {
    let (mut cx, mut h) = (Cx4::new(), host());
    // op13 with angle 0: cos(0) -> sin(0x80): r0=0x80 -> ^0xff = 0x7f -> sin_table[0x7f]
    set_r(&mut cx, &mut h, 0, 0);
    set_r(&mut cx, &mut h, 1, 0x000100);
    cmd(&mut cx, &mut h, 0x13);
    let c = hitachidsp::tables::SIN_TABLE[0x7f] as i64 * 0x100;
    let (rl, rh) = ((c & 0xffffff) as u32, ((c >> 24) & 0xffffff) as u32);
    let r5 = (rl >> 8) & 0xffff;
    assert_eq!(get_r(&mut cx, &mut h, 2), ((rh << 16) + r5) & 0xffffff);
    // sin(0) = 0 -> r3 = 0, r5 = 0 ; r0 is clobbered by sin(): r0 = 0
    assert_eq!(get_r(&mut cx, &mut h, 3), 0);
    assert_eq!(get_r(&mut cx, &mut h, 0), 0);
    assert_eq!(get_r(&mut cx, &mut h, 4), 0);
}

#[test]
fn immediate_and_test_command_and_transfer() {
    let (mut cx, mut h) = (Cx4::new(), host());
    cmd(&mut cx, &mut h, 0x89);
    assert_eq!(get_r(&mut cx, &mut h, 0), 0x054336);
    assert_eq!(get_r(&mut cx, &mut h, 1), 0xffffff);

    // op5c: r0 = 0, write immediate_data[0..48] to ram[0..48], r0 = 48
    cmd(&mut cx, &mut h, 0x5c);
    assert_eq!(get_r(&mut cx, &mut h, 0), 48);
    assert_eq!(&cx.ram[..48], &hitachidsp::tables::IMMEDIATE_DATA[..]);

    // test command: reg[0x4d]==0x0e && !(data & 0xc3)
    cx.write(&mut h, 0x1f4d, 0x0e);
    cmd(&mut cx, &mut h, 0x24);
    assert_eq!(cx.reg[0x80], 0x09);
    cx.write(&mut h, 0x1f4d, 0x00);

    // sum
    cx.ram[..0x800].fill(0);
    cx.ram[0x10] = 200;
    cx.ram[0x7ff] = 100;
    cmd(&mut cx, &mut h, 0x40);
    assert_eq!(get_r(&mut cx, &mut h, 0), 300);

    // memory transfer: src 12:3400, count 8, dest 0x0100
    for (a, d) in [(0x1f40, 0x00), (0x1f41, 0x34), (0x1f42, 0x12), (0x1f43, 8), (0x1f44, 0), (0x1f45, 0x00), (0x1f46, 0x01)] {
        cx.write(&mut h, a, d);
    }
    h.reads.clear();
    cx.write(&mut h, 0x1f47, 0);
    assert_eq!(h.reads, (0x123400..0x123408).collect::<Vec<_>>());
    for i in 0..8 {
        assert_eq!(cx.ram[0x100 + i], (i as u8) ^ 0x5a);
    }
}

#[test]
fn trapezoid() {
    let (mut cx, mut h) = (Cx4::new(), host());
    // angles 0 -> Tan(0)=0 ; y = 0x1f83 - 0x1f89 = -2 -> first two rows (1,0)
    setw(&mut cx, &mut h, 0x1f8c, 0);
    setw(&mut cx, &mut h, 0x1f8f, 0);
    setw(&mut cx, &mut h, 0x1f83, 0);
    setw(&mut cx, &mut h, 0x1f89, 2);
    setw(&mut cx, &mut h, 0x1f80, 10);
    setw(&mut cx, &mut h, 0x1f86, 50);
    cx.write(&mut h, 0x1f93, 20);
    cx.write(&mut h, 0x1f94, 0);
    cmd(&mut cx, &mut h, 0x22);
    assert_eq!((cx.ram[0x800], cx.ram[0x900]), (1, 0));
    assert_eq!((cx.ram[0x801], cx.ram[0x901]), (1, 0));
    assert_eq!((cx.ram[0x802], cx.ram[0x902]), (40, 60));
    assert_eq!((cx.ram[0x800 + 224], cx.ram[0x900 + 224]), (40, 60));
}

/// Smoke test: drive every sprite/graphics function with pseudo-random state
/// (overflow checks are on in test builds) to make sure nothing panics.
#[test]
fn graphics_functions_do_not_panic() {
    let mut seed = 0x1234_5678u32;
    let mut rnd = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..40 {
        let (mut cx, mut h) = (Cx4::new(), host());
        for i in 0..0xc00 {
            cx.ram[i] = rnd() as u8;
        }
        for sub in [0x00u8, 0x03, 0x05, 0x07, 0x08, 0x0b, 0x0c] {
            for a in 0x1f80..0x1fa0u32 {
                cx.write(&mut h, a, rnd() as u8);
            }
            cx.write(&mut h, 0x1f4d, sub);
            cmd(&mut cx, &mut h, 0x00);
        }
        for c in [0x01u8, 0x05, 0x0d, 0x10, 0x13, 0x15, 0x1f, 0x22, 0x25, 0x2d, 0x40, 0x54, 0x5e, 0x7c] {
            for a in 0x1f80..0x1fa0u32 {
                cx.write(&mut h, a, rnd() as u8);
            }
            cmd(&mut cx, &mut h, c);
        }
    }
}
