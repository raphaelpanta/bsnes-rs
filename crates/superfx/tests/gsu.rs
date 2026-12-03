//! GSU / SuperFX unit tests with a mock host. Programs are hand-assembled and
//! started through the CPU-side registers exactly like a game does.
//! ALU cases mirror krom's (Peter Lemon) GSUTest ROMs in
//! testdata/peterlemon/CHIP/GSU/GSUTest (expected result + SFR low byte).

use superfx::{SuperFx, SuperFxHost};

#[derive(Default)]
struct Host {
    irq: bool,
    irq_raised: u32,
}

impl SuperFxHost for Host {
    fn set_cpu_irq(&mut self, line: bool) {
        if line && !self.irq {
            self.irq_raised += 1;
        }
        self.irq = line;
    }
}

const CPU_HZ: u32 = 21_477_272;

// ---------------- tiny assembler ----------------
mod op {
    pub const STOP: u8 = 0x00;
    pub const NOP: u8 = 0x01;
    pub const CACHE: u8 = 0x02;
    pub const LSR: u8 = 0x03;
    pub const ROL: u8 = 0x04;
    pub const BRA: u8 = 0x05;
    pub const BNE: u8 = 0x08;
    pub const BEQ: u8 = 0x09;
    pub const BCS: u8 = 0x0d;
    pub const LOOP: u8 = 0x3c;
    pub const ALT1: u8 = 0x3d;
    pub const ALT2: u8 = 0x3e;
    pub const ALT3: u8 = 0x3f;
    pub const PLOT: u8 = 0x4c;
    pub const SWAP: u8 = 0x4d;
    pub const COLOR: u8 = 0x4e;
    pub const NOT: u8 = 0x4f;
    pub const MERGE: u8 = 0x70;
    pub const SBK: u8 = 0x90;
    pub const SEX: u8 = 0x95;
    pub const ASR: u8 = 0x96;
    pub const ROR: u8 = 0x97;
    pub const LOB: u8 = 0x9e;
    pub const FMULT: u8 = 0x9f;
    pub const HIB: u8 = 0xc0;
    pub const GETC: u8 = 0xdf;
    pub const GETB: u8 = 0xef;
    pub fn to(n: u8) -> u8 { 0x10 | n }
    pub fn with(n: u8) -> u8 { 0x20 | n }
    pub fn stw(n: u8) -> u8 { 0x30 | n }
    pub fn ldw(n: u8) -> u8 { 0x40 | n }
    pub fn add(n: u8) -> u8 { 0x50 | n }
    pub fn sub(n: u8) -> u8 { 0x60 | n }
    pub fn and(n: u8) -> u8 { 0x70 | n }
    pub fn mult(n: u8) -> u8 { 0x80 | n }
    pub fn link(n: u8) -> u8 { 0x90 | n }
    pub fn jmp(n: u8) -> u8 { 0x90 | n } // n = 8..13
    pub fn ibt(n: u8) -> u8 { 0xa0 | n }
    pub fn from(n: u8) -> u8 { 0xb0 | n }
    pub fn or(n: u8) -> u8 { 0xc0 | n }
    pub fn inc(n: u8) -> u8 { 0xd0 | n }
    pub fn dec(n: u8) -> u8 { 0xe0 | n }
    pub fn iwt(n: u8) -> u8 { 0xf0 | n }
}

#[derive(Default)]
struct Asm(Vec<u8>);
impl Asm {
    fn b(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.extend_from_slice(bytes);
        self
    }
    fn iwt(&mut self, r: u8, v: u16) -> &mut Self {
        self.b(&[op::iwt(r), v as u8, (v >> 8) as u8])
    }
    fn ibt(&mut self, r: u8, v: i8) -> &mut Self {
        self.b(&[op::ibt(r), v as u8])
    }
    fn stop(&mut self) -> &mut Self {
        self.b(&[op::STOP, op::NOP])
    }
    fn pc(&self) -> u16 {
        0x8000 + self.0.len() as u16
    }
}

/// ROM 1MB, RAM 64KB zeroed. Program at $00:8000 (ROM offset 0).
fn chip(prog: &[u8]) -> (SuperFx, Host) {
    let mut fx = SuperFx::new();
    fx.rom = vec![0xff; 0x100000];
    fx.rom[..prog.len()].copy_from_slice(prog);
    fx.ram = vec![0x00; 0x10000];
    fx.set_frequency(21_440_000);
    fx.power(CPU_HZ, 100);
    (fx, Host::default())
}

fn setup(fx: &mut SuperFx, h: &mut Host, cfgr: u8, scmr: u8) {
    fx.write_io(h, 0x3039, 0x01); // CLSR 21MHz
    fx.write_io(h, 0x3037, cfgr); // CFGR
    fx.write_io(h, 0x3038, 0x00); // SCBR
    fx.write_io(h, 0x3034, 0x00); // PBR
    fx.write_io(h, 0x303a, scmr); // SCMR
}

fn start(fx: &mut SuperFx, h: &mut Host, pc: u16) {
    fx.write_io(h, 0x301e, pc as u8);
    fx.write_io(h, 0x301f, (pc >> 8) as u8);
}

/// Advance the S-CPU in 8-clock slices, polling SFR like GSUWait().
fn wait(fx: &mut SuperFx, h: &mut Host) {
    for _ in 0..1_000_000 {
        fx.clock -= 8 * fx.frequency() as i64;
        if fx.read_io(h, 0x3030, 0) & 0x20 == 0 {
            return;
        }
    }
    panic!("GSU did not stop");
}

fn reg(fx: &mut SuperFx, h: &mut Host, n: u32) -> u16 {
    let lo = fx.read_io(h, 0x3000 + n * 2, 0) as u16;
    let hi = fx.read_io(h, 0x3001 + n * 2, 0) as u16;
    hi << 8 | lo
}

/// Restart at R15 (`ldx GSU_R15; stx GSU_R15`) like the test ROMs.
fn restart(fx: &mut SuperFx, h: &mut Host) {
    let pc = reg(fx, h, 15);
    start(fx, h, pc);
}

/// Each case: code (ends with stop/nop), result register, expected value,
/// expected SFR low byte. Cases run sequentially on one chip (flags carry over,
/// like the ROM tests).
fn run_cases(name: &str, cases: &[(Vec<u8>, u32, u16, u8)]) {
    let mut prog = Vec::new();
    for c in cases {
        prog.extend_from_slice(&c.0);
    }
    let (mut fx, mut h) = chip(&prog);
    setup(&mut fx, &mut h, 0x80, 0x18 | 0x20); // IRQ masked, RON|RAN|H192|2bpp
    start(&mut fx, &mut h, 0x8000);
    for (i, c) in cases.iter().enumerate() {
        if i > 0 {
            restart(&mut fx, &mut h);
        }
        wait(&mut fx, &mut h);
        let v = reg(&mut fx, &mut h, c.1);
        let sfr = fx.read_io(&mut h, 0x3030, 0);
        assert_eq!((v, sfr), (c.2, c.3), "{name} case {i}: got result ${v:04X} sfr ${sfr:02X}, expected ${:04X} ${:02X}", c.2, c.3);
    }
}

fn code(f: impl FnOnce(&mut Asm)) -> Vec<u8> {
    let mut a = Asm::default();
    f(&mut a);
    a.stop();
    a.0
}

// Flag bits in SFR low byte
const Z: u8 = 0x02;
const CY: u8 = 0x04;
const S: u8 = 0x08;
const OV: u8 = 0x10;

#[test]
fn adc_like_gsutest() {
    run_cases(
        "ADC",
        &[
            (code(|a| { a.iwt(1, 0x7fff).iwt(0, 0x8001).b(&[op::with(1), op::ALT1, op::add(0)]); }), 1, 0x0000, Z | CY),
            (code(|a| { a.iwt(1, 0x7fff).iwt(0, 0x7fff).b(&[op::with(1), op::ALT1, op::add(0)]); }), 1, 0xffff, S | OV),
            (code(|a| { a.iwt(0, 0xffff).b(&[op::ALT3, op::add(1)]); }), 0, 0x0000, Z | CY), // adc #1
            (code(|a| { a.iwt(0, 0x7ffe).b(&[op::ALT3, op::add(1)]); }), 0, 0x8000, S | OV), // carry in
        ],
    );
}

#[test]
fn add_sub_cmp() {
    run_cases(
        "ADD/SUB/CMP",
        &[
            (code(|a| { a.iwt(0, 0x7fff).iwt(1, 0x0001).b(&[op::add(1)]); }), 0, 0x8000, S | OV),
            (code(|a| { a.iwt(0, 0xffff).b(&[op::ALT2, op::add(2)]); }), 0, 0x0001, CY), // add #2
            (code(|a| { a.iwt(0, 0x0000).iwt(1, 0x0001).b(&[op::sub(1)]); }), 0, 0xffff, S),
            (code(|a| { a.iwt(0, 0x8000).b(&[op::ALT2, op::sub(1)]); }), 0, 0x7fff, CY | OV), // sub #1
            (code(|a| { a.iwt(0, 0x1234).iwt(3, 0x1234).b(&[op::ALT3, op::sub(3)]); }), 0, 0x1234, Z | CY), // cmp r3
        ],
    );
}

#[test]
fn sbc_like_gsutest() {
    run_cases(
        "SBC",
        &[
            (code(|a| { a.iwt(1, 0x7fff).iwt(0, 0x7ffe).b(&[op::with(1), op::ALT1, op::sub(0)]); }), 1, 0x0000, Z | CY),
            (code(|a| { a.iwt(1, 0x7fff).iwt(0, 0x8000).b(&[op::with(1), op::ALT1, op::sub(0)]); }), 1, 0xffff, S | OV),
        ],
    );
}

#[test]
fn div2_asr_like_gsutest() {
    run_cases(
        "DIV2",
        &[
            (code(|a| { a.iwt(0, 0xffff).b(&[op::ALT1, op::ASR]); }), 0, 0x0000, Z | CY),
            (code(|a| { a.iwt(0, 0xfffe).b(&[op::ALT1, op::ASR]); }), 0, 0xffff, S),
            (code(|a| { a.iwt(1, 0xffff).b(&[op::with(1), op::ASR]); }), 1, 0xffff, S | CY), // asr
            (code(|a| { a.iwt(0, 0x8002).b(&[op::ASR]); }), 0, 0xc001, S),
        ],
    );
}

#[test]
fn mult_family() {
    run_cases(
        "MULT",
        &[
            // FMULT (GSUTest)
            (code(|a| { a.iwt(0, 0xffff).iwt(6, 0x0000).b(&[op::FMULT]); }), 0, 0x0000, Z),
            (code(|a| { a.iwt(0, 0xffff).iwt(6, 0x0800).b(&[op::FMULT]); }), 0, 0xffff, S | CY),
            (code(|a| { a.iwt(0, 0x4000).iwt(6, 0x4000).b(&[op::FMULT]); }), 0, 0x1000, 0),
            // LMULT: R4 low word
            (code(|a| { a.iwt(0, 0xffff).iwt(6, 0x0800).b(&[op::ALT1, op::FMULT]); }), 4, 0xf800, S | CY),
            (code(|a| { a.iwt(1, 0x1234).iwt(6, 0x5678).b(&[op::with(1), op::ALT1, op::FMULT]); }), 1, 0x0626, 0),
            // MULT signed 8x8
            (code(|a| { a.iwt(0, 0x00ff).iwt(2, 0x0002).b(&[op::mult(2)]); }), 0, 0xfffe, S),
            // UMULT
            (code(|a| { a.iwt(0, 0x00ff).iwt(2, 0x00ff).b(&[op::ALT1, op::mult(2)]); }), 0, 0xfe01, S),
            // MULT #3
            (code(|a| { a.iwt(0, 0x0005).b(&[op::ALT2, op::mult(3)]); }), 0, 0x000f, 0),
            // UMULT #0
            (code(|a| { a.iwt(0, 0x0005).b(&[op::ALT3, op::mult(0)]); }), 0, 0x0000, Z),
        ],
    );
    // 0x1234*0x5678 = 0x06260060 -> R4 = 0x0060
}

#[test]
fn logic_and_shifts() {
    run_cases(
        "LOGIC",
        &[
            (code(|a| { a.iwt(0, 0xff0f).iwt(1, 0x0ff0).b(&[op::and(1)]); }), 0, 0x0f00, 0),
            (code(|a| { a.iwt(0, 0xffff).iwt(1, 0x0ff0).b(&[op::ALT1, op::and(1)]); }), 0, 0xf00f, S), // bic
            (code(|a| { a.iwt(0, 0x00f3).b(&[op::ALT2, op::and(3)]); }), 0, 0x0003, 0), // and #3
            (code(|a| { a.iwt(0, 0x8000).iwt(1, 0x0001).b(&[op::or(1)]); }), 0, 0x8001, S),
            (code(|a| { a.iwt(0, 0xffff).iwt(1, 0xffff).b(&[op::ALT1, op::or(1)]); }), 0, 0x0000, Z), // xor
            (code(|a| { a.iwt(0, 0x00f0).b(&[op::ALT3, op::or(15)]); }), 0, 0x00ff, 0), // xor #15
            (code(|a| { a.iwt(0, 0x00ff).b(&[op::NOT]); }), 0, 0xff00, S),
            (code(|a| { a.iwt(0, 0x1280).b(&[op::SWAP]); }), 0, 0x8012, S),
            (code(|a| { a.iwt(0, 0x1280).b(&[op::SEX]); }), 0, 0xff80, S),
            (code(|a| { a.iwt(0, 0x1280).b(&[op::LOB]); }), 0, 0x0080, S),
            (code(|a| { a.iwt(0, 0x8012).b(&[op::HIB]); }), 0, 0x0080, S),
            (code(|a| { a.iwt(0, 0x0001).b(&[op::LSR]); }), 0, 0x0000, Z | CY),
            (code(|a| { a.iwt(0, 0x4000).b(&[op::ROL]); }), 0, 0x8001, S), // carry in from LSR
            (code(|a| { a.iwt(0, 0x0002).b(&[op::ROR]); }), 0, 0x0001, 0),
            (code(|a| { a.iwt(5, 0xffff).b(&[op::inc(5)]); }), 5, 0x0000, Z),
            (code(|a| { a.iwt(5, 0x0000).b(&[op::dec(5)]); }), 5, 0xffff, S),
            (code(|a| { a.ibt(3, -2); }), 3, 0xfffe, S), // flags untouched (from DEC)
            (code(|a| { a.iwt(7, 0xc0ff).iwt(8, 0x30ff).b(&[op::MERGE]); }), 0, 0xc030, OV | S | CY | Z),
            (code(|a| { a.iwt(7, 0x00ff).iwt(8, 0x00ff).b(&[op::MERGE]); }), 0, 0x0000, 0),
            // MOVE r9, r3 (with r3; to r9)
            (code(|a| { a.iwt(3, 0xbeef).b(&[op::with(3), op::to(9)]); }), 9, 0xbeef, 0),
            // MOVES r9, r3 (with r9; from r3) — sets flags; ov = bit 7
            (code(|a| { a.iwt(3, 0x0080).b(&[op::with(9), op::from(3)]); }), 9, 0x0080, OV),
            // FROM r3 / TO r10 / ADD r3  => r10 = r3 + r3
            (code(|a| { a.iwt(3, 0x0101).b(&[op::from(3), op::to(10), op::add(3)]); }), 10, 0x0202, 0),
        ],
    );
}

#[test]
fn branches_loop_link_jmp() {
    let mut a = Asm::default();
    // r0 = 0; r12 = 10; r13 = loop; loop: inc r0 ; loop ; nop
    a.iwt(0, 0).iwt(12, 10);
    let lp_set = a.pc();
    a.iwt(13, lp_set + 3); // address of `inc r0`
    a.b(&[op::inc(0), op::LOOP, op::NOP]);
    // BEQ not taken (z=1 after loop exit! loop leaves z=1) -> take branch over a bad iwt
    a.b(&[op::BEQ, 4, op::NOP]); // target = delay slot + 4: skips the iwt
    a.iwt(0, 0xdead);
    // BNE not taken (z still 1): falls through
    a.b(&[op::BNE, 4, op::NOP]);
    a.iwt(1, 0x1111);
    // LINK #4 ; IWT r15, sub  -> subroutine; return via JMP r11
    let link_at = a.pc();
    a.b(&[op::link(4)]); // r11 = r15 + 4 -> after the 3-byte iwt r15 + its delay byte
    let sub_target_pos = a.0.len();
    a.iwt(15, 0); // patched
    a.b(&[op::NOP]); // delay slot
    a.iwt(2, 0x2222); // return lands here
    a.b(&[op::BRA, 0, op::NOP]); // bra +0 -> next
    a.stop();
    let sub = a.pc();
    a.iwt(3, 0x3333);
    a.b(&[op::jmp(11), op::NOP]);
    let s = sub;
    a.0[sub_target_pos + 1] = s as u8;
    a.0[sub_target_pos + 2] = (s >> 8) as u8;
    let _ = link_at;

    let (mut fx, mut h) = chip(&a.0);
    setup(&mut fx, &mut h, 0x80, 0x18);
    start(&mut fx, &mut h, 0x8000);
    wait(&mut fx, &mut h);
    assert_eq!(reg(&mut fx, &mut h, 0), 10);
    assert_eq!(reg(&mut fx, &mut h, 12), 0);
    assert_eq!(reg(&mut fx, &mut h, 1), 0x1111);
    assert_eq!(reg(&mut fx, &mut h, 2), 0x2222);
    assert_eq!(reg(&mut fx, &mut h, 3), 0x3333);
    let _ = op::BCS;
}

#[test]
fn ram_load_store() {
    let mut a = Asm::default();
    a.iwt(1, 0xa1b2).b(&[op::ALT2, op::iwt(1), 0x00, 0x10]); // sm ($1000), r1
    a.b(&[op::ALT1, op::iwt(2), 0x00, 0x10]); // lm r2, ($1000)
    a.iwt(3, 0x2000).iwt(0, 0x5566).b(&[op::stw(3)]); // stw (r3)
    a.iwt(0, 0x77).iwt(3, 0x2003).b(&[op::ALT1, op::stw(3)]); // stb (r3)
    a.iwt(3, 0x2000).b(&[op::to(4), op::ldw(3)]); // ldw r4, (r3)
    a.iwt(3, 0x2003).b(&[op::to(5), op::ALT1, op::ldw(3)]); // ldb r5,(r3)
    a.iwt(6, 0xcafe).b(&[op::ALT2, op::ibt(6), 0x10]); // sms ($20), r6
    a.b(&[op::ALT1, op::ibt(7), 0x10]); // lms r7, ($20)
    a.iwt(0, 0x9988).b(&[op::SBK]); // sbk -> last ramaddr ($20)
    a.b(&[op::ALT1, op::ibt(8), 0x10]); // lms r8, ($20)
    a.stop();
    let (mut fx, mut h) = chip(&a.0);
    setup(&mut fx, &mut h, 0x80, 0x18);
    start(&mut fx, &mut h, 0x8000);
    wait(&mut fx, &mut h);
    assert_eq!(&fx.ram[0x1000..0x1002], &[0xb2, 0xa1]);
    assert_eq!(reg(&mut fx, &mut h, 2), 0xa1b2);
    assert_eq!(&fx.ram[0x2000..0x2004], &[0x66, 0x55, 0x00, 0x77]);
    assert_eq!(reg(&mut fx, &mut h, 4), 0x5566);
    assert_eq!(reg(&mut fx, &mut h, 5), 0x0077);
    assert_eq!(reg(&mut fx, &mut h, 7), 0xcafe);
    assert_eq!(reg(&mut fx, &mut h, 8), 0x9988);
    assert_eq!(&fx.ram[0x20..0x22], &[0x88, 0x99]);
    // S-CPU side RAM access
    assert_eq!(fx.cpuram_read(&mut h, 0x2003, 0), 0x77);
    fx.cpuram_write(&mut h, 0x10, 0x42);
    assert_eq!(fx.ram[0x10], 0x42);
}

#[test]
fn rom_buffer_getb_romb() {
    let mut a = Asm::default();
    a.iwt(14, 0x9000); // ROM $00:9000 -> offset $1000
    a.b(&[op::to(1), op::GETB]);
    a.iwt(2, 0x00aa).b(&[op::with(2), op::ALT1, op::GETB]); // getbh
    a.iwt(3, 0xbb00).b(&[op::with(3), op::ALT2, op::GETB]); // getbl
    a.b(&[op::to(4), op::ALT3, op::GETB]); // getbs
    // romb: bank $01 -> r14 $8000 maps offset $8000
    a.iwt(0, 0x0001).b(&[op::ALT3, op::GETC]); // romb
    a.iwt(14, 0x8000).b(&[op::to(5), op::GETB]);
    // getc -> COLR, then read via plot? check with color reg using rpix later; just ensure no crash
    a.b(&[op::GETC]);
    a.stop();
    let (mut fx, mut h) = chip(&a.0);
    fx.rom[0x1000] = 0x85;
    fx.rom[0x8000] = 0x3c;
    setup(&mut fx, &mut h, 0x80, 0x18);
    start(&mut fx, &mut h, 0x8000);
    wait(&mut fx, &mut h);
    assert_eq!(reg(&mut fx, &mut h, 1), 0x0085);
    assert_eq!(reg(&mut fx, &mut h, 2), 0x85aa);
    assert_eq!(reg(&mut fx, &mut h, 3), 0xbb85);
    assert_eq!(reg(&mut fx, &mut h, 4), 0xff85);
    assert_eq!(fx.read_io(&mut h, 0x3036, 0), 0x01);
    assert_eq!(reg(&mut fx, &mut h, 5), 0x003c);
    assert_eq!(fx.gsu.regs.colr, 0x3c);
}

/// plot helper program: CMODE por, then a list of (x, y, color) plots, then
/// RPIX of the first pixel into r9 (also flushes the pixel caches).
fn plot_prog(por: u8, pixels: &[(u8, u8, u8)]) -> Vec<u8> {
    let mut a = Asm::default();
    a.iwt(0, por as u16).b(&[op::ALT1, op::COLOR]); // cmode
    for &(x, y, c) in pixels {
        a.iwt(0, c as u16).b(&[op::COLOR]);
        a.iwt(1, x as u16).iwt(2, y as u16).b(&[op::PLOT]);
    }
    let (x, y, _) = pixels[0];
    a.iwt(1, x as u16).iwt(2, y as u16).b(&[op::to(9), op::ALT1, op::PLOT]); // rpix
    a.stop();
    a.0
}

fn run_plot(scmr: u8, por: u8, pixels: &[(u8, u8, u8)]) -> (SuperFx, Host) {
    let (mut fx, mut h) = chip(&plot_prog(por, pixels));
    setup(&mut fx, &mut h, 0x80, 0x18 | scmr);
    start(&mut fx, &mut h, 0x8000);
    wait(&mut fx, &mut h);
    (fx, h)
}

#[test]
fn plot_2bpp() {
    // full row of 8 pixels in tile 0 row 0 (flushed when complete), color 1;
    // then pixel (0,1) color 3.
    let mut px: Vec<(u8, u8, u8)> = (0..8).map(|x| (x, 0, 1)).collect();
    px.push((0, 1, 3));
    px.push((9, 0, 2)); // tile cn = 16 (x=8..15, ht=0): addr 16*16 = 256, bit 6
    let (mut fx, mut h) = run_plot(0x00, 0x00, &px);
    assert_eq!(fx.ram[0], 0xff);
    assert_eq!(fx.ram[1], 0x00);
    assert_eq!(fx.ram[2], 0x80);
    assert_eq!(fx.ram[3], 0x80);
    assert_eq!(fx.ram[256], 0x00);
    assert_eq!(fx.ram[257], 0x40);
    assert_eq!(reg(&mut fx, &mut h, 9), 1); // rpix (0,0)
}

#[test]
fn plot_4bpp_transparency_dither() {
    // (9,10) color $A: cn = 16+1 = 17 -> addr 17*32 + 2*2 = 548, bit 6
    // (1,0) color 0 is transparent (not plotted), (2,0) color $10 low nibble 0 -> transparent
    let (mut fx, mut h) = run_plot(0x01, 0x00, &[(9, 10, 0x0a), (1, 0, 0x00), (2, 0, 0x10)]);
    assert_eq!([fx.ram[548], fx.ram[549], fx.ram[564], fx.ram[565]], [0x00, 0x40, 0x00, 0x40]);
    assert_eq!(fx.ram[0..32].iter().copied().max(), Some(0));
    assert_eq!(reg(&mut fx, &mut h, 9), 0x0a);
    assert_eq!(reg(&mut fx, &mut h, 1), 9); // rpix doesn't increment r1
    // opaque (POR bit0) + dither (bit1): (0,0) uses low nibble, (1,0) high nibble
    let (fx, _) = run_plot(0x01, 0x03, &[(0, 0, 0x5a), (1, 0, 0x5a)]);
    // pixel0 = $A (1010): planes 1,3 ; pixel1 = $5 (0101): planes 0,2
    assert_eq!([fx.ram[0], fx.ram[1], fx.ram[16], fx.ram[17]], [0x40, 0x80, 0x40, 0x80]);
}

#[test]
fn plot_8bpp_and_color_modes() {
    // H192 (ht=2): (3,2) cn=0 -> addr 4, bit 4; color $81 -> planes 0 and 7
    let (mut fx, mut h) = run_plot(0x23, 0x00, &[(3, 2, 0x81)]);
    let planes: Vec<u8> = [0, 1, 16, 17, 32, 33, 48, 49].iter().map(|o| fx.ram[4 + o]).collect();
    assert_eq!(planes, vec![0x10, 0, 0, 0, 0, 0, 0, 0x10]);
    assert_eq!(reg(&mut fx, &mut h, 9), 0x81);
    // (x=8, y=0) with ht=2: cn = 16 + 8 = 24 -> 24*64 = 1536
    let (fx, _) = run_plot(0x23, 0x00, &[(8, 0, 0xff)]);
    assert_eq!(fx.ram[1536], 0x80);
    assert_eq!(fx.ram[1536 + 49], 0x80);

    // COLOR with POR highnibble: colr = (colr & f0) | src >> 4
    let mut a = Asm::default();
    a.iwt(0, 0x00a0).b(&[op::COLOR]); // colr = a0
    a.iwt(0, 0x0004).b(&[op::ALT1, op::COLOR]); // cmode highnibble
    a.iwt(0, 0x0070).b(&[op::COLOR]); // colr = a7
    a.stop();
    let (mut fx, mut h) = chip(&a.0);
    setup(&mut fx, &mut h, 0x80, 0x18);
    start(&mut fx, &mut h, 0x8000);
    wait(&mut fx, &mut h);
    assert_eq!(fx.gsu.regs.colr, 0xa7);
    assert_eq!(fx.gsu.regs.por.value(), 0x04);
}

#[test]
fn instruction_cache_and_cache_inject() {
    // CACHE then a loop runs from the cache; CBR = pc & fff0
    let mut a = Asm::default();
    a.b(&[op::NOP, op::NOP, op::NOP]);
    let c = a.pc();
    a.b(&[op::CACHE]);
    a.iwt(0, 0).iwt(12, 4);
    let body = a.pc() + 3;
    a.iwt(13, body);
    a.b(&[op::inc(0), op::LOOP, op::NOP]);
    a.stop();
    let (mut fx, mut h) = chip(&a.0);
    setup(&mut fx, &mut h, 0x80, 0x18);
    start(&mut fx, &mut h, 0x8000);
    wait(&mut fx, &mut h);
    assert_eq!(reg(&mut fx, &mut h, 0), 4);
    let cbr = (fx.read_io(&mut h, 0x303f, 0) as u16) << 8 | fx.read_io(&mut h, 0x303e, 0) as u16;
    assert_eq!(cbr, (c + 1) & 0xfff0, "cbr");
    // cache readable from $3100 (relative to CBR); first line holds ROM bytes
    let off = (cbr - 0x8000) as usize;
    for i in 0..16 {
        assert_eq!(fx.read_io(&mut h, 0x3100 + i as u32, 0), a.0[off + i]);
    }

    // GSUCACHEINJECT: S-CPU uploads code into the cache with GO=0 and RON=0,
    // then runs from R15=$0000 entirely from cache.
    let mut prog = Vec::new();
    prog.extend(code(|a| { a.iwt(1, 0x7fff).iwt(0, 0x8001).b(&[op::with(1), op::ALT1, op::add(0)]); }));
    prog.extend(code(|a| { a.iwt(1, 0x7fff).iwt(0, 0x7fff).b(&[op::with(1), op::ALT1, op::add(0)]); }));
    prog.resize(32, 0x00);
    let (mut fx, mut h) = chip(&[]);
    fx.write_io(&mut h, 0x3030, 0x00);
    for (i, b) in prog.iter().enumerate() {
        fx.write_io(&mut h, 0x3100 + i as u32, *b);
    }
    fx.write_io(&mut h, 0x3039, 0x01);
    fx.write_io(&mut h, 0x3037, 0x80);
    start(&mut fx, &mut h, 0x0000);
    wait(&mut fx, &mut h);
    assert_eq!((reg(&mut fx, &mut h, 1), fx.read_io(&mut h, 0x3030, 0)), (0x0000, Z | CY));
    restart(&mut fx, &mut h);
    wait(&mut fx, &mut h);
    assert_eq!((reg(&mut fx, &mut h, 1), fx.read_io(&mut h, 0x3030, 0)), (0xffff, S | OV));
}

#[test]
fn stop_raises_irq_unless_masked() {
    let prog = code(|a| { a.iwt(0, 1); });
    let (mut fx, mut h) = chip(&prog);
    setup(&mut fx, &mut h, 0x00, 0x18); // IRQ enabled
    start(&mut fx, &mut h, 0x8000);
    assert!(fx.running());
    wait(&mut fx, &mut h);
    assert!(h.irq);
    assert_eq!(h.irq_raised, 1);
    // SFR high byte has IRQ flag (bit 15); reading $3031 clears it and the line
    let hi = fx.read_io(&mut h, 0x3031, 0);
    assert_eq!(hi & 0x80, 0x80);
    assert!(!h.irq);
    assert_eq!(fx.read_io(&mut h, 0x3031, 0) & 0x80, 0);

    let (mut fx, mut h) = chip(&prog);
    setup(&mut fx, &mut h, 0x80, 0x18); // masked
    start(&mut fx, &mut h, 0x8000);
    wait(&mut fx, &mut h);
    assert!(!h.irq);
    assert_eq!(h.irq_raised, 0);
}

#[test]
fn timing_and_bus_behaviour() {
    let (mut fx, mut h) = chip(&code(|a| { a.iwt(0, 1); }));
    assert_eq!(fx.frequency(), 21_440_000);
    // idle chip still consumes time so run() terminates
    fx.clock = -1_000_000_000;
    fx.run(&mut h);
    assert!(fx.clock >= 0);
    // overclock: frequency scaled, clamped to 8x
    fx.power(CPU_HZ, 200);
    assert_eq!(fx.frequency(), 42_880_000);
    fx.power(CPU_HZ, 5000);
    assert_eq!(fx.frequency(), 21_440_000 * 8);
    fx.power(CPU_HZ, 50);
    assert_eq!(fx.frequency(), 21_440_000);
    // VCR
    assert_eq!(fx.read_io(&mut h, 0x303b, 0), 0x04);
    // CPUROM: normal reads when stopped; vector table while GSU runs with RON
    assert_eq!(fx.cpurom_read(&mut h, 0, 0), fx.rom[0]);
    // A long-running program: infinite loop (bra -2)
    let (mut fx, mut h) = chip(&[op::BRA, 0xfe, op::NOP]);
    setup(&mut fx, &mut h, 0x80, 0x18);
    start(&mut fx, &mut h, 0x8000);
    fx.clock -= 1000 * fx.frequency() as i64;
    fx.run(&mut h);
    assert!(fx.running());
    assert_eq!(fx.cpurom_read(&mut h, 0x7fea, 0), 0x08); // vector[0xa]
    assert_eq!(fx.cpurom_read(&mut h, 0x7fee, 0), 0x0c);
    assert_eq!(fx.cpuram_read(&mut h, 0, 0x5a), 0x5a); // RAN: open bus
    // writing GO=0 via SFR stops it and clears CBR
    fx.write_io(&mut h, 0x3030, 0x00);
    assert!(!fx.running());
    assert_eq!(fx.cpurom_read(&mut h, 0, 0), op::BRA);
}
