use cartchips::{NullHost, Spc7110};

const CPU: u32 = 21_477_272;

/// Advance the chip by `n` of its own clocks (= n * cpu_frequency thread units).
fn tick(s: &mut Spc7110, n: i64) {
    s.clock -= n * CPU as i64;
    s.run(&mut NullHost);
}

fn w(s: &mut Spc7110, a: u32, d: u8) {
    s.write(&mut NullHost, a, d);
}
fn r(s: &mut Spc7110, a: u32) -> u8 {
    s.read(&mut NullHost, a, 0)
}

// --------------------------------------------------------------------------
// Test-side arithmetic *encoder* mirroring the decoder model, so we can craft
// compressed streams whose decompressed tiles are known independently.
// --------------------------------------------------------------------------

static EVO: [(u8, [u8; 2]); 53] = [
    (0x5a, [1, 1]), (0x25, [2, 6]), (0x11, [3, 8]), (0x08, [4, 10]), (0x03, [5, 12]), (0x01, [5, 15]),
    (0x5a, [7, 7]), (0x3f, [8, 19]), (0x2c, [9, 21]), (0x20, [10, 22]), (0x17, [11, 23]), (0x11, [12, 25]),
    (0x0c, [13, 26]), (0x09, [14, 28]), (0x07, [15, 29]), (0x05, [16, 31]), (0x04, [17, 32]), (0x03, [18, 34]),
    (0x02, [5, 35]),
    (0x5a, [20, 20]), (0x48, [21, 39]), (0x3a, [22, 40]), (0x2e, [23, 42]), (0x26, [24, 44]), (0x1f, [25, 45]),
    (0x19, [26, 46]), (0x15, [27, 25]), (0x11, [28, 26]), (0x0e, [29, 26]), (0x0b, [30, 27]), (0x09, [31, 28]),
    (0x08, [32, 29]), (0x07, [33, 30]), (0x05, [34, 31]), (0x04, [35, 33]), (0x04, [36, 33]), (0x03, [37, 34]),
    (0x02, [38, 35]), (0x02, [5, 36]),
    (0x58, [40, 39]), (0x4d, [41, 47]), (0x43, [42, 48]), (0x3b, [43, 49]), (0x34, [44, 50]), (0x2e, [45, 51]),
    (0x29, [46, 44]), (0x25, [24, 45]),
    (0x56, [48, 47]), (0x4f, [49, 47]), (0x47, [50, 48]), (0x41, [51, 49]), (0x3c, [52, 50]), (0x37, [43, 51]),
];

fn mtf(list: u64, nibble: u64) -> u64 {
    let mut n = 0;
    let mut mask: u64 = !15;
    while n < 64 {
        if (list >> n & 15) == nibble {
            return (list & mask).wrapping_add(list << 4 & !mask).wrapping_add(nibble);
        }
        n += 4;
        mask <<= 4;
    }
    list
}

struct Enc {
    ctx: [[(u8, u8); 15]; 5],
    range: u32,
    low: u32,
    out: Vec<u8>, // bits
    pixels: u64,
    colormap: u64,
    output: u8,
    bpp: u32,
    rng: u64,
}

impl Enc {
    fn new(bpp: u32) -> Self {
        Enc { ctx: [[(0, 0); 15]; 5], range: 256, low: 0, out: vec![], pixels: 0, colormap: 0xfedcba9876543210, output: 0, bpp, rng: 12345 }
    }
    fn rand(&mut self) -> u32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng >> 20) as u32
    }
    fn carry(&mut self) {
        let mut i = self.out.len();
        loop {
            i -= 1;
            if self.out[i] == 1 {
                self.out[i] = 0;
            } else {
                self.out[i] = 1;
                break;
            }
        }
    }
    fn encode(&mut self, si: usize, ci: usize, symbol: u32) {
        let (pred, _) = self.ctx[si][ci];
        let (prob, next) = EVO[pred as usize];
        let lps = (self.range - prob as u32) & 0xff;
        if symbol == 0 {
            self.range = lps;
        } else {
            self.range -= lps;
            self.low += lps << 8;
            if self.low >= 0x10000 {
                self.carry();
                self.low -= 0x10000;
            }
        }
        while self.range <= 127 {
            self.ctx[si][ci].0 = next[symbol as usize];
            self.range <<= 1;
            self.out.push((self.low >> 15 & 1) as u8);
            self.low = (self.low << 1) & 0xffff;
        }
        if symbol == 1 && prob > 0x55 {
            self.ctx[si][ci].1 ^= 1;
        }
    }
    /// Encodes one row (8 pixels) with random indices; returns pixel values.
    fn row(&mut self) -> [u8; 8] {
        let bpp = self.bpp;
        let mut vals = [0u8; 8];
        for pixel in 0..8u32 {
            let mut map = self.colormap;
            let mut diff = 0u32;
            if bpp > 1 {
                let pa = if bpp == 2 { self.pixels >> 2 & 3 } else { self.pixels & 15 };
                let pb = if bpp == 2 { self.pixels >> 14 & 3 } else { self.pixels >> 28 & 15 };
                let pc = if bpp == 2 { self.pixels >> 16 & 3 } else { self.pixels >> 32 & 15 };
                if pa != pb || pb != pc {
                    let m = pa ^ pb ^ pc;
                    diff = 4;
                    if m ^ pc == 0 { diff = 3; }
                    if m ^ pb == 0 { diff = 2; }
                    if m ^ pa == 0 { diff = 1; }
                }
                self.colormap = mtf(self.colormap, pa);
                map = mtf(map, pc);
                map = mtf(map, pb);
                map = mtf(map, pa);
            }
            let idx = self.rand() & ((1 << bpp) - 1);
            for plane in 0..bpp {
                let bit = if bpp > 1 { 1 << plane } else { 1 << (pixel & 3) };
                let history = (bit - 1) & self.output as u32;
                let mut set = 0;
                if bpp == 1 { set = (pixel >= 4) as u32; }
                if bpp == 2 { set = diff; }
                if plane >= 2 && history <= 1 { set = diff; }
                let ci = (bit + history - 1) as usize;
                let want = if bpp == 1 { idx ^ (self.pixels >> 15 & 1) as u32 } else { idx >> (bpp - 1 - plane) & 1 };
                let symbol = want ^ self.ctx[set as usize][ci].1 as u32;
                self.encode(set as usize, ci, symbol);
                self.output = self.output << 1 | want as u8;
            }
            let mut index = self.output as u32 & ((1 << bpp) - 1);
            if bpp == 1 { index ^= (self.pixels >> 15 & 1) as u32; }
            assert_eq!(index, idx);
            let v = map >> (4 * index) & 15;
            vals[pixel as usize] = v as u8;
            self.pixels = self.pixels << bpp | v;
        }
        vals
    }
    fn finish(mut self) -> Vec<u8> {
        for _ in 0..16 {
            self.out.push((self.low >> 15 & 1) as u8);
            self.low = (self.low << 1) & 0xffff;
        }
        while self.out.len() % 8 != 0 { self.out.push(0); }
        let mut bytes: Vec<u8> = self.out.chunks(8).map(|c| c.iter().fold(0u8, |a, &b| a << 1 | b)).collect();
        bytes.extend_from_slice(&[0; 8]);
        bytes
    }
}

fn plane_byte(row: &[u8; 8], plane: u32) -> u8 {
    row.iter().fold(0u8, |a, &p| a << 1 | (p >> plane & 1))
}

fn decompress_roundtrip(mode: u32, tiles: usize, seed: u64) {
    let bpp = 1u32 << mode;
    let mut enc = Enc::new(bpp);
    enc.rng = seed;
    let rows: Vec<[u8; 8]> = (0..tiles * 8 + 1).map(|_| enc.row()).collect();
    let stream = enc.finish();

    // expected tile bytes in SNES planar format
    let mut expected = vec![];
    for t in 0..tiles {
        let mut tile = vec![0u8; 8 * bpp as usize];
        for row in 0..8 {
            let rw = &rows[t * 8 + row];
            match bpp {
                1 => tile[row] = plane_byte(rw, 0),
                // the decoder's pixel values are bit-reversed w.r.t. SNES planes
                // (deinterleave puts the value MSB in the first plane byte)
                2 => {
                    tile[row * 2] = plane_byte(rw, 1);
                    tile[row * 2 + 1] = plane_byte(rw, 0);
                }
                _ => {
                    tile[row * 2] = plane_byte(rw, 3);
                    tile[row * 2 + 1] = plane_byte(rw, 2);
                    tile[row * 2 + 16] = plane_byte(rw, 1);
                    tile[row * 2 + 17] = plane_byte(rw, 0);
                }
            }
        }
        expected.extend(tile);
    }

    // data ROM: directory at $001000 (entry 3), stream at $012345
    let mut drom = vec![0u8; 0x20000];
    let origin = 0x012345usize;
    drom[origin..origin + stream.len()].copy_from_slice(&stream);
    let entry = 0x1000 + 3 * 4;
    drom[entry] = mode as u8;
    drom[entry + 1] = (origin >> 16) as u8;
    drom[entry + 2] = (origin >> 8) as u8;
    drom[entry + 3] = origin as u8;

    let mut s = Spc7110::new();
    s.drom = drom;
    s.power(CPU);
    w(&mut s, 0x4801, 0x00);
    w(&mut s, 0x4802, 0x10);
    w(&mut s, 0x4803, 0x00);
    w(&mut s, 0x4804, 3);
    w(&mut s, 0x480b, 0);
    w(&mut s, 0x4805, 0);
    w(&mut s, 0x4806, 0);
    // transfer not started yet (clock not advanced)
    assert_eq!(r(&mut s, 0x480c) & 0x80, 0);
    tick(&mut s, 10);
    assert_eq!(r(&mut s, 0x480c) & 0x80, 0, "still within 20-clock latency");
    tick(&mut s, 15);
    assert_eq!(r(&mut s, 0x480c) & 0x80, 0x80);

    let got: Vec<u8> = (0..expected.len()).map(|_| r(&mut s, 0x4800)).collect();
    assert_eq!(got, expected, "mode {mode}");
    // also readable via $50:xxxx alias
    let mut s2 = s.clone();
    let _ = s2.read(&mut NullHost, 0x501234, 0);
}

#[test]
fn decompress_1bpp() {
    decompress_roundtrip(0, 6, 1);
    decompress_roundtrip(0, 3, 99);
}

#[test]
fn decompress_2bpp() {
    decompress_roundtrip(1, 5, 7);
}

#[test]
fn decompress_4bpp() {
    decompress_roundtrip(2, 4, 42);
}

#[test]
fn decompress_counter_decrements() {
    let mut s = Spc7110::new();
    s.drom = vec![0; 0x1000];
    w(&mut s, 0x4809, 0x00);
    w(&mut s, 0x480a, 0x01);
    let _ = r(&mut s, 0x4800);
    assert_eq!(r(&mut s, 0x4809), 0xff);
    assert_eq!(r(&mut s, 0x480a), 0x00);
}

fn ramp_rom() -> Vec<u8> {
    (0..0x100000u32).map(|i| (i ^ (i >> 8) ^ (i >> 16)) as u8).collect()
}

#[test]
fn data_port_increments() {
    let rom = ramp_rom();
    let mut s = Spc7110::new();
    s.drom = rom.clone();
    s.power(CPU);

    // plain increment by 1
    w(&mut s, 0x4818, 0x00);
    w(&mut s, 0x4811, 0x34);
    w(&mut s, 0x4812, 0x12);
    w(&mut s, 0x4813, 0x05);
    for i in 0..5u32 {
        assert_eq!(r(&mut s, 0x4810), rom[0x051234 + i as usize]);
    }
    assert_eq!((r(&mut s, 0x4811), r(&mut s, 0x4812), r(&mut s, 0x4813)), (0x39, 0x12, 0x05));

    // stride increment (4818.0), signed stride (4818.2)
    w(&mut s, 0x4816, 0xfe);
    w(&mut s, 0x4817, 0xff); // -2
    w(&mut s, 0x4818, 0x05);
    let mut off = 0x051239usize;
    for _ in 0..4 {
        assert_eq!(r(&mut s, 0x4810), rom[off]);
        off -= 2;
    }

    // adjust read (4818.1) + increment adjust instead of offset (4818.4)
    w(&mut s, 0x4814, 0x10);
    w(&mut s, 0x4815, 0x00);
    w(&mut s, 0x4816, 0x03);
    w(&mut s, 0x4817, 0x00);
    w(&mut s, 0x4811, 0x00);
    w(&mut s, 0x4812, 0x00);
    w(&mut s, 0x4813, 0x02);
    w(&mut s, 0x4818, 0x13);
    assert_eq!(r(&mut s, 0x4810), rom[0x020010]);
    assert_eq!(r(&mut s, 0x4810), rom[0x020013]);
    assert_eq!(r(&mut s, 0x4814), 0x16);
    assert_eq!(r(&mut s, 0x4813), 0x02);

    // 481a read adds adjust to offset when 4818>>5 == 3
    w(&mut s, 0x4818, 0x60);
    w(&mut s, 0x4814, 0x00);
    w(&mut s, 0x4815, 0x01);
    assert_eq!(r(&mut s, 0x481a), 0);
    assert_eq!((r(&mut s, 0x4811), r(&mut s, 0x4812), r(&mut s, 0x4813)), (0x00, 0x01, 0x02));
    assert_eq!(r(&mut s, 0x4810), rom[0x020100]);

    // 4814 write adds adjust when 4818>>5 == 1 (signed adjust via bit 3)
    w(&mut s, 0x4818, 0x28);
    w(&mut s, 0x4815, 0xff);
    w(&mut s, 0x4814, 0xf0); // adjust = -16
    assert_eq!((r(&mut s, 0x4811), r(&mut s, 0x4812), r(&mut s, 0x4813)), (0xf1, 0x00, 0x02));
}

#[test]
fn alu_multiply_divide() {
    let mut s = Spc7110::new();
    // unsigned multiply 0xfedc * 0x1234
    w(&mut s, 0x482e, 0);
    w(&mut s, 0x4820, 0xdc);
    w(&mut s, 0x4821, 0xfe);
    w(&mut s, 0x4824, 0x34);
    w(&mut s, 0x4825, 0x12);
    assert_eq!(r(&mut s, 0x482f), 0x81);
    tick(&mut s, 20);
    assert_eq!(r(&mut s, 0x482f) & 0x80, 0x80, "busy during 30 clocks");
    tick(&mut s, 15);
    assert_eq!(r(&mut s, 0x482f) & 0x80, 0);
    let p = u32::from_le_bytes([r(&mut s, 0x4828), r(&mut s, 0x4829), r(&mut s, 0x482a), r(&mut s, 0x482b)]);
    assert_eq!(p, 0xfedc * 0x1234);

    // signed multiply -300 * 7
    w(&mut s, 0x482e, 1);
    let a = (-300i16) as u16;
    w(&mut s, 0x4820, a as u8);
    w(&mut s, 0x4821, (a >> 8) as u8);
    w(&mut s, 0x4824, 7);
    w(&mut s, 0x4825, 0);
    tick(&mut s, 40);
    let p = i32::from_le_bytes([r(&mut s, 0x4828), r(&mut s, 0x4829), r(&mut s, 0x482a), r(&mut s, 0x482b)]);
    assert_eq!(p, -2100);

    // unsigned divide 1000000 / 7
    w(&mut s, 0x482e, 0);
    for (i, b) in 1_000_000u32.to_le_bytes().iter().enumerate() {
        w(&mut s, 0x4820 + i as u32, *b);
    }
    w(&mut s, 0x4826, 7);
    w(&mut s, 0x4827, 0);
    assert_eq!(r(&mut s, 0x482f), 0x80 | 0x01);
    tick(&mut s, 45);
    let q = u32::from_le_bytes([r(&mut s, 0x4828), r(&mut s, 0x4829), r(&mut s, 0x482a), r(&mut s, 0x482b)]);
    let rem = u16::from_le_bytes([r(&mut s, 0x482c), r(&mut s, 0x482d)]);
    assert_eq!((q, rem), (142857, 1));

    // signed divide -1000001 / -7
    w(&mut s, 0x482e, 1);
    for (i, b) in (-1_000_001i32).to_le_bytes().iter().enumerate() {
        w(&mut s, 0x4820 + i as u32, *b);
    }
    let d = (-7i16) as u16;
    w(&mut s, 0x4826, d as u8);
    w(&mut s, 0x4827, (d >> 8) as u8);
    tick(&mut s, 45);
    let q = i32::from_le_bytes([r(&mut s, 0x4828), r(&mut s, 0x4829), r(&mut s, 0x482a), r(&mut s, 0x482b)]);
    let rem = i16::from_le_bytes([r(&mut s, 0x482c), r(&mut s, 0x482d)]);
    assert_eq!((q, rem), (142857, -2));

    // divide by zero: quotient 0, remainder = dividend low 16
    w(&mut s, 0x482e, 0);
    for (i, b) in 0x12345678u32.to_le_bytes().iter().enumerate() {
        w(&mut s, 0x4820 + i as u32, *b);
    }
    w(&mut s, 0x4826, 0);
    w(&mut s, 0x4827, 0);
    tick(&mut s, 45);
    assert_eq!([r(&mut s, 0x4828), r(&mut s, 0x4829), r(&mut s, 0x482c), r(&mut s, 0x482d)], [0, 0, 0x78, 0x56]);
}

#[test]
fn mcu_mapping() {
    let mut s = Spc7110::new();
    s.prom = (0..0x100000u32).map(|i| (i >> 16) as u8 | 0x80).collect();
    s.drom = (0..0x400000u32).map(|i| (i >> 20) as u8).collect();
    s.ram = vec![0; 0x2000];
    s.power(CPU);
    let h = &mut NullHost;
    assert_eq!(s.mcurom_read(h, 0x050000, 0), 0x85);
    // bank $20-2f -> DROM MB r4832 (=1); r4834=0 (8mbit) masks to 1MB -> mirrors to MB 0
    w(&mut s, 0x4834, 3);
    assert_eq!(s.mcurom_read(h, 0x200000, 0), 1);
    assert_eq!(s.mcurom_read(h, 0x300000, 0), 2);
    w(&mut s, 0x4833, 3);
    assert_eq!(s.mcurom_read(h, 0x300000, 0), 3);
    // RAM disabled until 4830.7
    s.mcuram_write(h, 0x10, 0x55);
    assert_eq!(s.mcuram_read(h, 0x10, 0), 0);
    w(&mut s, 0x4830, 0x80);
    s.mcuram_write(h, 0x2010, 0x55);
    assert_eq!(s.mcuram_read(h, 0x10, 0), 0x55);
}
