use sa1::{Sa1, Sa1Host};

const CPU_FREQ: u32 = 21_477_272;

#[derive(Default)]
struct Host {
    irq: bool,
    irq_log: Vec<bool>,
}

impl Sa1Host for Host {
    fn cpu_mar(&self) -> u32 {
        0
    }
    fn cpu_refresh(&self) -> bool {
        false
    }
    fn set_cpu_irq(&mut self, line: bool) {
        self.irq = line;
        self.irq_log.push(line);
    }
}

/// Tiny 65816 assembler (emulation mode, 8-bit A).
#[derive(Default)]
struct Asm(Vec<u8>);
impl Asm {
    fn lda_imm(&mut self, v: u8) -> &mut Self {
        self.0.extend_from_slice(&[0xa9, v]);
        self
    }
    fn sta(&mut self, addr: u16) -> &mut Self {
        self.0.extend_from_slice(&[0x8d, addr as u8, (addr >> 8) as u8]);
        self
    }
    fn lda(&mut self, addr: u16) -> &mut Self {
        self.0.extend_from_slice(&[0xad, addr as u8, (addr >> 8) as u8]);
        self
    }
    fn st(&mut self, v: u8, addr: u16) -> &mut Self {
        self.lda_imm(v).sta(addr)
    }
    fn op(&mut self, b: &[u8]) -> &mut Self {
        self.0.extend_from_slice(b);
        self
    }
    /// BRA * (spin forever)
    fn spin(&mut self) -> &mut Self {
        self.op(&[0x80, 0xfe])
    }
}

fn setup(program: &[u8]) -> (Sa1, Host) {
    let mut sa1 = Sa1::new();
    sa1.rom = vec![0xff; 0x10000];
    sa1.rom[..program.len()].copy_from_slice(program);
    for i in 0..0x100 {
        sa1.rom[0x100 + i] = (i as u8).wrapping_mul(7).wrapping_add(3);
    }
    sa1.bwram = vec![0xff; 0x10000];
    sa1.iram = vec![0xff; 0x800];
    sa1.power(CPU_FREQ, 100);
    let mut host = Host::default();
    // SA-1 reset vector = $00:8000 (ROM offset 0), release reset
    sa1.write_io_cpu(&mut host, 0x2203, 0x00);
    sa1.write_io_cpu(&mut host, 0x2204, 0x80);
    sa1.write_io_cpu(&mut host, 0x2200, 0x00);
    (sa1, host)
}

/// Advance the S-CPU by `clocks` master clocks and catch the SA-1 up.
fn advance(sa1: &mut Sa1, host: &mut Host, clocks: u64) {
    sa1.clock -= clocks as i64 * sa1.frequency() as i64;
    sa1.run(host);
    assert!(sa1.clock >= 0);
}

#[test]
fn power_state() {
    let (sa1, _) = setup(&[]);
    assert_eq!(sa1.frequency(), CPU_FREQ);
    assert_eq!(sa1.r.pc, 0x8000);
    assert!(sa1.iram.iter().all(|&b| b == 0));
    let mut s = Sa1::new();
    s.power(CPU_FREQ, 250);
    assert_eq!(s.frequency(), (CPU_FREQ as f64 * 2.5) as u32);
    s.power(CPU_FREQ, 900);
    assert_eq!(s.frequency(), CPU_FREQ * 4);
    s.power(CPU_FREQ, 10);
    assert_eq!(s.frequency(), CPU_FREQ);
}

#[test]
fn asleep_until_reset_released() {
    let mut sa1 = Sa1::new();
    sa1.rom = vec![0xff; 0x8000];
    sa1.iram = vec![0; 0x800];
    sa1.power(CPU_FREQ, 100);
    let mut host = Host::default();
    advance(&mut sa1, &mut host, 1000);
    assert!(sa1.mmio.sa1_resb);
    // asleep: each main() is exactly one step of 2 clocks -> clock lands exactly on 0
    assert_eq!(sa1.clock, 0);
}

#[test]
fn writes_iram_and_bwram() {
    let mut a = Asm::default();
    a.st(0xff, 0x222a) // CIWP: allow SA-1 I-RAM writes
        .st(0x42, 0x3000) // I-RAM $000
        .st(0x43, 0x0010) // I-RAM $010 (00:0000-07ff)
        .st(0x80, 0x2227) // CWEN
        .st(0x55, 0x6000) // BW-RAM via BMAP (cbm=0) -> $0000
        .st(0x01, 0x2225) // BMAP cbm=1
        .st(0x66, 0x6001) // BW-RAM $2001
        .spin();
    let (mut sa1, mut host) = setup(&a.0);
    advance(&mut sa1, &mut host, 2000);
    assert_eq!(sa1.iram[0x000], 0x42);
    assert_eq!(sa1.iram[0x010], 0x43);
    assert_eq!(sa1.bwram[0x0000], 0x55);
    assert_eq!(sa1.bwram[0x2001], 0x66);

    // S-CPU side: I-RAM reads, BW-RAM reads through BMAPS
    assert_eq!(sa1.iram_read_cpu(&mut host, 0x000, 0), 0x42);
    assert_eq!(sa1.bwram_read_cpu(&mut host, 0x0000, 0), 0x55);
    sa1.write_io_cpu(&mut host, 0x2224, 0x01);
    assert_eq!(sa1.bwram_read_cpu(&mut host, 0x0001, 0), 0x66);
    // S-CPU I-RAM write protected by SIWP=0
    sa1.iram_write_cpu(&mut host, 0x005, 0x99);
    assert_eq!(sa1.iram[5], 0);
    sa1.write_io_cpu(&mut host, 0x2229, 0x01);
    sa1.iram_write_cpu(&mut host, 0x005, 0x99);
    assert_eq!(sa1.iram[5], 0x99);
    // S-CPU BW-RAM write protected (SWEN=0, CWEN is set by SA-1 so writes allowed)
    sa1.bwram_write_cpu(&mut host, 0x0003, 0x12);
    assert_eq!(sa1.bwram[0x2003], 0x12);
}

#[test]
fn bwram_protection_and_bitmap() {
    let mut a = Asm::default();
    a.st(0x11, 0x6000) // protected (SWEN=CWEN=0, BWPA=$0f): dropped
        .st(0x80, 0x2227)
        // bitmap 4bpp: $60:0000 -> nibble 0 of byte 0, $60:0001 -> nibble 1
        .op(&[0xa9, 0x0a, 0x8f, 0x00, 0x00, 0x60]) // LDA #$0a; STA $600000
        .op(&[0xa9, 0x0b, 0x8f, 0x01, 0x00, 0x60]) // LDA #$0b; STA $600001
        .op(&[0xaf, 0x01, 0x00, 0x60]) // LDA $600001
        .sta(0x3000)
        .st(0xff, 0x222a)
        .op(&[0xaf, 0x01, 0x00, 0x60])
        .sta(0x3000)
        .spin();
    let (mut sa1, mut host) = setup(&a.0);
    sa1.bwram[0] = 0xff;
    advance(&mut sa1, &mut host, 4000);
    assert_eq!(sa1.bwram[0], 0xba);
    assert_eq!(sa1.iram[0], 0x0b);
}

#[test]
fn arithmetic_unit() {
    let mut a = Asm::default();
    a.st(0xff, 0x222a);
    // multiply: -3 * 1000
    a.st(0x00, 0x2250).st(0xfd, 0x2251).st(0xff, 0x2252).st(0xe8, 0x2253).st(0x03, 0x2254);
    for i in 0..5u16 {
        a.lda(0x2306 + i).sta(0x3000 + i);
    }
    // divide: -7 / 2
    a.st(0x01, 0x2250).st(0xf9, 0x2251).st(0xff, 0x2252).st(0x02, 0x2253).st(0x00, 0x2254);
    for i in 0..5u16 {
        a.lda(0x2306 + i).sta(0x3010 + i);
    }
    // cumulative sum: 2*3 + (-1)*4 + 300*400
    a.st(0x02, 0x2250);
    a.st(0x02, 0x2251).st(0x00, 0x2252).st(0x03, 0x2253).st(0x00, 0x2254);
    a.st(0xff, 0x2251).st(0xff, 0x2252).st(0x04, 0x2253).st(0x00, 0x2254);
    a.st(0x2c, 0x2251).st(0x01, 0x2252).st(0x90, 0x2253).st(0x01, 0x2254);
    for i in 0..6u16 {
        a.lda(0x2306 + i).sta(0x3020 + i);
    }
    a.spin();
    let (mut sa1, mut host) = setup(&a.0);
    advance(&mut sa1, &mut host, 20000);

    let mul = (-3000i32) as u32;
    assert_eq!(&sa1.iram[0..5], &[mul as u8, (mul >> 8) as u8, (mul >> 16) as u8, (mul >> 24) as u8, 0]);
    // quotient -4 (0xfffc), remainder 1
    assert_eq!(&sa1.iram[0x10..0x15], &[0xfc, 0xff, 0x01, 0x00, 0x00]);
    let sum: u64 = 6 - 4 + 120000;
    assert_eq!(sa1.mmio.mr, sum);
    assert_eq!(
        &sa1.iram[0x20..0x26],
        &[sum as u8, (sum >> 8) as u8, (sum >> 16) as u8, 0, 0, 0]
    );
    assert!(!sa1.mmio.overflow);
}

#[test]
fn sa1_to_cpu_irq_and_message() {
    let mut a = Asm::default();
    a.st(0x85, 0x2209).spin(); // SCNT: CPU IRQ, CMEG=5
    let (mut sa1, mut host) = setup(&a.0);
    sa1.write_io_cpu(&mut host, 0x2201, 0x80); // SIE: CPU IRQ enable
    advance(&mut sa1, &mut host, 200);
    assert!(host.irq);
    assert_eq!(sa1.read_io_cpu(&mut host, 0x2300, 0), 0x85);
    sa1.write_io_cpu(&mut host, 0x2202, 0x80); // SIC: clear
    assert!(!host.irq);
    assert_eq!(sa1.read_io_cpu(&mut host, 0x2300, 0), 0x05);
    // unmapped CPU reads return open bus
    assert_eq!(sa1.read_io_cpu(&mut host, 0x230e, 0x5a), 0x5a);
}

#[test]
fn cpu_to_sa1_irq_resumes_wai() {
    // main at $8000, IRQ handler at $8040
    let mut a = Asm::default();
    a.st(0xff, 0x222a).st(0x80, 0x220a); // CIE: SA-1 IRQ enable
    a.op(&[0x58]); // CLI
    a.op(&[0xcb]); // WAI
    a.st(0x01, 0x3001).spin();
    let mut prog = a.0.clone();
    prog.resize(0x40, 0xea);
    let mut h = Asm::default();
    h.st(0x77, 0x3002).st(0x80, 0x220b).op(&[0x40]); // CIC clear; RTI
    prog.extend_from_slice(&h.0);

    let (mut sa1, mut host) = setup(&prog);
    sa1.write_io_cpu(&mut host, 0x2207, 0x40);
    sa1.write_io_cpu(&mut host, 0x2208, 0x80);
    for _ in 0..50 {
        advance(&mut sa1, &mut host, 100);
    }
    assert!(sa1.r.wai, "SA-1 should be waiting");
    assert_eq!(sa1.iram[1], 0);
    // S-CPU raises the SA-1 IRQ (keep SA-1 running: RESB=0)
    sa1.write_io_cpu(&mut host, 0x2200, 0x80);
    advance(&mut sa1, &mut host, 2000);
    assert!(!sa1.r.wai);
    assert_eq!(sa1.iram[2], 0x77);
    assert_eq!(sa1.iram[1], 0x01);
}

#[test]
fn stp_yields() {
    let mut a = Asm::default();
    a.st(0xff, 0x222a).st(0x33, 0x3000).op(&[0xdb]); // STP
    let (mut sa1, mut host) = setup(&a.0);
    for _ in 0..10 {
        advance(&mut sa1, &mut host, 1000);
    }
    assert!(sa1.r.stp);
    assert_eq!(sa1.iram[0], 0x33);
    // reset via CCNT clears STP
    sa1.write_io_cpu(&mut host, 0x2200, 0x20);
    sa1.write_io_cpu(&mut host, 0x2200, 0x00);
    assert!(!sa1.r.stp);
}

#[test]
fn normal_dma() {
    let mut a = Asm::default();
    a.st(0x80, 0x2227); // CWEN (DMA writes to BW-RAM bypass protection anyway)
    // ROM -> I-RAM: DCNT dmaen, SD=ROM, DD=I-RAM
    a.st(0x80, 0x2230)
        .st(0x00, 0x2232).st(0x81, 0x2233).st(0x00, 0x2234) // SDA = $008100 -> ROM $0100
        .st(0x10, 0x2238).st(0x00, 0x2239) // DTC = 16
        .st(0x00, 0x2235).st(0x01, 0x2236); // DDA = $0100, triggers
    // ROM -> BW-RAM
    a.st(0x84, 0x2230)
        .st(0x08, 0x2238).st(0x00, 0x2239)
        .st(0x00, 0x2235).st(0x05, 0x2236).st(0x00, 0x2237); // DDA = $000500, triggers
    // I-RAM -> BW-RAM
    a.st(0x86, 0x2230)
        .st(0x00, 0x2232).st(0x01, 0x2233).st(0x00, 0x2234) // I-RAM $0100
        .st(0x04, 0x2238).st(0x00, 0x2239)
        .st(0x00, 0x2235).st(0x06, 0x2236).st(0x00, 0x2237);
    a.spin();
    let (mut sa1, mut host) = setup(&a.0);
    advance(&mut sa1, &mut host, 20000);
    let src: Vec<u8> = sa1.rom[0x100..0x110].to_vec();
    assert_eq!(&sa1.iram[0x100..0x110], &src[..]);
    // SDA kept auto-incrementing from the first transfer: ROM $0110..
    assert_eq!(&sa1.bwram[0x500..0x508], &sa1.rom[0x110..0x118]);
    assert_eq!(&sa1.bwram[0x600..0x604], &src[..4]);
    assert!(sa1.mmio.dma_irqfl);
    assert_eq!(sa1.mmio.dtc, 0xffff); // while(dtc--) leaves it at -1
}

fn planar_2bpp(rows: &[[u8; 2]; 8]) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (y, row) in rows.iter().enumerate() {
        let data = u16::from_le_bytes(*row);
        for x in 0..8 {
            let px = (data >> (2 * x)) & 3;
            out[y * 2] |= ((px & 1) as u8) << (7 - x);
            out[y * 2 + 1] |= ((px >> 1) as u8) << (7 - x);
        }
    }
    out
}

#[test]
fn character_conversion_type1() {
    let mut a = Asm::default();
    a.st(0xb0, 0x2230).spin(); // DCNT: dmaen, CDEN, CDSEL=1 (type 1)
    let (mut sa1, mut host) = setup(&a.0);
    advance(&mut sa1, &mut host, 200);

    let mut rows = [[0u8; 2]; 8];
    for y in 0..8 {
        rows[y] = [(y as u8).wrapping_mul(37) ^ 0x5a, (y as u8).wrapping_mul(91) ^ 0xc3];
        sa1.bwram[0x2000 + y * 2] = rows[y][0];
        sa1.bwram[0x2000 + y * 2 + 1] = rows[y][1];
    }
    sa1.write_io_cpu(&mut host, 0x2201, 0x20); // SIE: char DMA IRQ enable
    sa1.write_io_cpu(&mut host, 0x2231, 0x02); // CDMA: 2bpp, 1 char wide
    sa1.write_io_cpu(&mut host, 0x2232, 0x00);
    sa1.write_io_cpu(&mut host, 0x2233, 0x20);
    sa1.write_io_cpu(&mut host, 0x2234, 0x00); // SDA = $002000
    sa1.write_io_cpu(&mut host, 0x2235, 0x00);
    sa1.write_io_cpu(&mut host, 0x2236, 0x02); // DDA = $0200 -> triggers CC1
    assert!(sa1.bwram_dma);
    assert!(host.irq);
    assert_eq!(sa1.read_io_cpu(&mut host, 0x2300, 0) & 0x20, 0x20);

    let expected = planar_2bpp(&rows);
    let got: Vec<u8> = (0..16).map(|i| sa1.bwram_read_cpu(&mut host, 0x2000 + i, 0)).collect();
    assert_eq!(&got[..], &expected[..]);
    assert_eq!(&sa1.iram[0x200..0x210], &expected[..]);

    sa1.write_io_cpu(&mut host, 0x2231, 0x80); // CHDEND
    assert!(!sa1.bwram_dma);
    assert_eq!(sa1.bwram_read_cpu(&mut host, 0x2000, 0), rows[0][0]);
}

#[test]
fn character_conversion_type2() {
    let brf = [0x01u8, 0x02, 0x03, 0x00, 0x03, 0x02, 0x01, 0x00];
    let mut a = Asm::default();
    a.st(0xa0, 0x2230) // DCNT: dmaen, CDEN, CDSEL=0 (type 2)
        .st(0x02, 0x2231) // 2bpp
        .st(0x00, 0x2235)
        .st(0x03, 0x2236); // DDA = $0300
    for (i, &v) in brf.iter().enumerate() {
        a.st(v, 0x2240 + i as u16);
    }
    a.spin();
    let (mut sa1, mut host) = setup(&a.0);
    advance(&mut sa1, &mut host, 4000);
    let mut lo = 0u8;
    let mut hi = 0u8;
    for (bit, &px) in brf.iter().enumerate() {
        lo |= (px & 1) << (7 - bit);
        hi |= ((px >> 1) & 1) << (7 - bit);
    }
    assert_eq!(sa1.iram[0x300], lo);
    assert_eq!(sa1.iram[0x301], hi);
    assert_eq!(sa1.dma_line, 1);
}

#[test]
fn rom_vector_override_and_mmc() {
    let mut a = Asm::default();
    a.st(0x34, 0x220e).st(0x12, 0x220f).st(0x50, 0x2209).spin(); // SIV=$1234, CPU_IVSW
    let (mut sa1, mut host) = setup(&a.0);
    sa1.rom = {
        let mut r = vec![0u8; 0x200000];
        r[..a.0.len()].copy_from_slice(&a.0);
        r[0x100000] = 0xd1;
        r
    };
    advance(&mut sa1, &mut host, 500);
    assert_eq!(sa1.rom_read_cpu(&mut host, 0x7fee, 0), 0x34);
    assert_eq!(sa1.rom_read_cpu(&mut host, 0x7fef, 0), 0x12);
    // CXB: bank C mapped to 1MB page 1 (cbmode needed for lo area)
    assert_eq!(sa1.rom_read_cpu(&mut host, 0x000000, 0), a.0[0]);
    sa1.write_io_cpu(&mut host, 0x2220, 0x81);
    assert_eq!(sa1.rom_read_cpu(&mut host, 0x000000, 0), 0xd1);
    assert_eq!(sa1.rom_read_cpu(&mut host, 0xc00000, 0), 0xd1);
}

#[test]
fn timer_irq() {
    // H-timer IRQ at hcnt=100 dots, handler writes I-RAM.
    let mut a = Asm::default();
    a.st(0xff, 0x222a)
        .st(100, 0x2212).st(0, 0x2213)
        .st(0x01, 0x2210) // TMC: HEN
        .st(0x40, 0x220a) // CIE: timer IRQ enable
        .op(&[0x58])
        .spin();
    let mut prog = a.0.clone();
    prog.resize(0x40, 0xea);
    let mut h = Asm::default();
    h.lda(0x3003).op(&[0x1a]).sta(0x3003).st(0x40, 0x220b).op(&[0x40]);
    prog.extend_from_slice(&h.0);
    let (mut sa1, mut host) = setup(&prog);
    sa1.write_io_cpu(&mut host, 0x2207, 0x40);
    sa1.write_io_cpu(&mut host, 0x2208, 0x80);
    // ~3 scanlines worth
    for _ in 0..41 {
        advance(&mut sa1, &mut host, 100);
    }
    assert!(sa1.iram[3] >= 2, "timer IRQ count {}", sa1.iram[3]);
}
