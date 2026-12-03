//! HG51B core tests: hand-assembled programs started through the I/O registers
//! the way a game does (cache base/program bank/page/PC writes).

use hitachidsp::{HitachiDsp, HitachiHost};

#[derive(Default)]
struct Host {
    irq: bool,
    events: Vec<bool>,
}

impl HitachiHost for Host {
    fn set_cpu_irq(&mut self, line: bool) {
        self.irq = line;
        self.events.push(line);
    }
}

const CPU_HZ: u32 = 21_477_272;

// --- tiny assembler (encodings per processor/hg51b/instruction.cpp) ---
const fn ld_a_imm(i: u8) -> u16 { 0x6400 | i as u16 }
const fn ld_a_reg(r: u8) -> u16 { 0x6000 | r as u16 }
const fn ld_mar_reg(r: u8) -> u16 { 0x6200 | r as u16 }
const fn ld_mdr_imm(i: u8) -> u16 { 0x6500 | i as u16 }
const fn st_a(r: u8) -> u16 { 0xe000 | r as u16 }
const fn st_mdr(r: u8) -> u16 { 0xe100 | r as u16 }
const fn add_imm(s: u16, i: u8) -> u16 { 0x8400 | s << 8 | i as u16 }
const fn add_reg(s: u16, r: u8) -> u16 { 0x8000 | s << 8 | r as u16 }
const fn sub_imm(i: u8) -> u16 { 0x9400 | i as u16 }
const fn subr_imm(i: u8) -> u16 { 0x8c00 | i as u16 }
const fn cmp_imm(i: u8) -> u16 { 0x5400 | i as u16 }
const fn mul_imm(i: u8) -> u16 { 0x9c00 | i as u16 }
const fn mul_reg(r: u8) -> u16 { 0x9800 | r as u16 }
const fn and_imm(i: u8) -> u16 { 0xb400 | i as u16 }
const fn or_imm(i: u8) -> u16 { 0xbc00 | i as u16 }
const fn xor_imm(i: u8) -> u16 { 0xac00 | i as u16 }
const fn xnor_imm(i: u8) -> u16 { 0xa400 | i as u16 }
const fn shl(i: u8) -> u16 { 0xdc00 | i as u16 }
const fn shr(i: u8) -> u16 { 0xc400 | i as u16 }
const fn asr(i: u8) -> u16 { 0xcc00 | i as u16 }
const fn ror(i: u8) -> u16 { 0xd400 | i as u16 }
const SXB: u16 = 0x5900;
const SXW: u16 = 0x5a00;
const fn jmp(pc: u8) -> u16 { 0x0800 | pc as u16 }
const fn jmp_eq(pc: u8) -> u16 { 0x0c00 | pc as u16 }
const fn jsr(pc: u8) -> u16 { 0x2800 | pc as u16 }
const RTS: u16 = 0x3c00;
const fn skip_z(take: bool) -> u16 { 0x2600 | take as u16 }
const fn wrram_imm(b: u16, i: u8) -> u16 { 0xec00 | b << 8 | i as u16 }
const fn rdram_a(b: u16) -> u16 { 0x6800 | b << 8 }
const fn rdrom_imm(i: u16) -> u16 { 0x7400 | i }
const fn swap(r: u8) -> u16 { 0xf000 | r as u16 }
const WAIT: u16 = 0x1c00;
const INC_MAR: u16 = 0x4000;
const CLEAR: u16 = 0xf800;
const HALT: u16 = 0xfc00;
const R0: u8 = 0x60;
const R1: u8 = 0x61;
const R2: u8 = 0x62;
const R3: u8 = 0x63;
const R4: u8 = 0x64;
const R5: u8 = 0x65;
const MDR: u8 = 0x03;
const ROMBUF: u8 = 0x08;
const RAMBUF: u8 = 0x0c;
const DPR: u8 = 0x1c;
const MULHI: u8 = 0x01;
const MULLO: u8 = 0x02;

fn make(program: &[u16]) -> (HitachiDsp, Host) {
    let mut dsp = HitachiDsp::new();
    dsp.load_setup(1, 0, None);
    let mut rom = vec![0u8; 0x8000];
    for (i, w) in program.iter().enumerate() {
        rom[i * 2] = *w as u8;
        rom[i * 2 + 1] = (*w >> 8) as u8;
    }
    for i in 0..0x100 {
        rom[0x200 + i] = (i as u8).wrapping_mul(7).wrapping_add(3);
    }
    dsp.rom = rom;
    dsp.ram = vec![0; 0x2000];
    dsp.power(CPU_HZ);
    (dsp, Host::default())
}

/// Start like a game: cache base 00:8000, program bank 0, page 0 (preload), PC.
fn start(dsp: &mut HitachiDsp, host: &mut Host, pc: u8) {
    for (a, d) in [(0x7f49, 0x00), (0x7f4a, 0x80), (0x7f4b, 0x00), (0x7f4d, 0), (0x7f4e, 0), (0x7f48, 0), (0x7f4f, pc)] {
        dsp.write_io(host, a, d);
    }
}

fn run_until_halt(dsp: &mut HitachiDsp, host: &mut Host) {
    for _ in 0..1000 {
        dsp.clock -= 100 * dsp.frequency() as i64;
        dsp.run(host);
        if !dsp.running() {
            return;
        }
    }
    panic!("program did not halt");
}

fn gpr_via_io(dsp: &mut HitachiDsp, host: &mut Host, n: u32) -> u32 {
    let b = 0x7f80 + n * 3;
    dsp.read_io(host, b, 0) as u32 | (dsp.read_io(host, b + 1, 0) as u32) << 8 | (dsp.read_io(host, b + 2, 0) as u32) << 16
}

#[test]
fn alu_and_flags() {
    let (mut dsp, mut host) = make(&[
        ld_a_imm(0x12),
        add_imm(2, 0x34), // A = 0x12<<8 + 0x34
        st_a(R0),
        shl(8), // 0x123400
        st_a(R1),
        ld_a_imm(0xff),
        SXB, // 0xffffff
        st_a(R2),
        add_imm(0, 1), // 0 with carry
        HALT,
    ]);
    start(&mut dsp, &mut host, 0);
    assert!(dsp.running());
    run_until_halt(&mut dsp, &mut host);
    assert_eq!(gpr_via_io(&mut dsp, &mut host, 0), 0x1234);
    assert_eq!(gpr_via_io(&mut dsp, &mut host, 1), 0x123400);
    assert_eq!(gpr_via_io(&mut dsp, &mut host, 2), 0xffffff);
    let r = dsp.core.r;
    assert_eq!(r.a, 0);
    assert!(r.z && r.c && !r.n);
}

#[test]
fn logic_shifts_sub() {
    let (mut dsp, mut host) = make(&[
        ld_a_imm(0x80),
        shl(16),       // 0x800000
        asr(4),        // 0xf80000
        st_a(R0),
        shr(20),       // 0xf
        st_a(R1),
        ror(4),        // 0xf00000
        st_a(R2),
        ld_a_imm(0x0f),
        and_imm(0x3c), // 0x0c
        or_imm(0x30),  // 0x3c
        xor_imm(0xff), // 0xc3
        st_a(R3),
        xnor_imm(0x00), // ~0xc3 = 0xffff3c
        st_a(R4),
        ld_a_imm(5),
        sub_imm(7),    // -2 = 0xfffffe, c=0, n=1
        st_a(R5),
        HALT,
    ]);
    start(&mut dsp, &mut host, 0);
    run_until_halt(&mut dsp, &mut host);
    let g = dsp.core.r.gpr;
    assert_eq!(g[0], 0xf80000);
    assert_eq!(g[1], 0xf);
    assert_eq!(g[2], 0xf00000);
    assert_eq!(g[3], 0xc3);
    assert_eq!(g[4], 0xffff3c);
    assert_eq!(g[5], 0xfffffe);
    assert!(!dsp.core.r.c && dsp.core.r.n);

    // SUBR / SXW
    let (mut dsp, mut host) = make(&[ld_a_imm(3), subr_imm(10), st_a(R0), ld_a_imm(0x80), shl(8), SXW, st_a(R1), HALT]);
    start(&mut dsp, &mut host, 0);
    run_until_halt(&mut dsp, &mut host);
    assert_eq!(dsp.core.r.gpr[0], 7);
    assert_eq!(dsp.core.r.gpr[1], 0xff8000);
}

#[test]
fn multiply() {
    let (mut dsp, mut host) = make(&[
        ld_a_imm(0xff),
        SXB,          // A = -1
        mul_imm(5),   // -5
        ld_a_reg(MULLO),
        st_a(R0),
        ld_a_reg(MULHI),
        st_a(R1),
        ld_a_imm(100),
        st_a(R3),
        ld_a_imm(200),
        mul_reg(R3),  // 20000
        ld_a_reg(MULLO),
        st_a(R2),
        HALT,
    ]);
    start(&mut dsp, &mut host, 0);
    run_until_halt(&mut dsp, &mut host);
    assert_eq!(dsp.core.r.gpr[0], 0xfffffb);
    assert_eq!(dsp.core.r.gpr[1], 0xffffff);
    assert_eq!(dsp.core.r.gpr[2], 20000);
    assert_eq!(dsp.core.r.mul, 20000);
}

#[test]
fn data_ram_and_rom() {
    let (mut dsp, mut host) = make(&[
        ld_a_imm(0x10),
        st_a(DPR),
        ld_a_imm(0xab),
        st_a(RAMBUF),
        wrram_imm(0, 5), // dataRAM[0x15] = 0xab
        ld_a_imm(2),
        shl(8),          // A = 0x200
        rdram_a(1),      // ram.byte1 = dataRAM[0x200]
        ld_a_reg(RAMBUF),
        st_a(R0),
        rdrom_imm(1),
        ld_a_reg(ROMBUF),
        st_a(R1),
        HALT,
    ]);
    dsp.load_static_data_rom();
    dsp.write_dram(&mut host, 0x200, 0x77);
    start(&mut dsp, &mut host, 0);
    run_until_halt(&mut dsp, &mut host);
    assert_eq!(dsp.data_ram[0x15], 0xab);
    assert_eq!(dsp.read_dram(&mut host, 0x15, 0), 0xab);
    assert_eq!(dsp.core.r.gpr[0], 0x77ab);
    assert_eq!(dsp.core.r.gpr[1], 0x800000);
    assert_eq!(dsp.data_rom[0], 0xffffff);
    let fw = dsp.firmware();
    assert_eq!(fw.len(), 3072);
    assert_eq!(&fw[..], &hitachidsp::tables::STATIC_DATA_ROM[..]);
}

#[test]
fn branches_and_subroutines() {
    let (mut dsp, mut host) = make(&[
        /*0*/ ld_a_imm(0),
        /*1*/ add_imm(0, 1),
        /*2*/ cmp_imm(10),
        /*3*/ jmp_eq(5),
        /*4*/ jmp(1),
        /*5*/ st_a(R0),
        /*6*/ jsr(12),
        /*7*/ st_a(R1),
        /*8*/ skip_z(false), // z=0 after sub -> skip next
        /*9*/ ld_a_imm(0xee),
        /*10*/ st_a(R2),
        /*11*/ HALT,
        /*12*/ add_reg(0, R0), // A = 20
        /*13*/ RTS,
    ]);
    start(&mut dsp, &mut host, 0);
    run_until_halt(&mut dsp, &mut host);
    assert_eq!(dsp.core.r.gpr[0], 10);
    assert_eq!(dsp.core.r.gpr[1], 20);
    assert_eq!(dsp.core.r.gpr[2], 20);
}

#[test]
fn swap_clear_and_bus_access() {
    let (mut dsp, mut host) = make(&[
        ld_a_imm(0x70),
        shl(16),
        add_imm(0, 5), // 0x700005 (save RAM)
        st_a(R0),
        ld_mar_reg(R0),
        ld_mdr_imm(0x5a),
        st_mdr(0x2f), // bus write
        WAIT,
        INC_MAR,
        ld_mdr_imm(0x00),
        ld_a_reg(0x2f), // bus read of 0x700006
        WAIT,
        ld_a_reg(MDR),
        st_a(R1),
        ld_a_imm(0x42),
        swap(4),
        CLEAR,
        HALT,
    ]);
    dsp.ram[6] = 0x99;
    dsp.core.r.gpr[4] = 0x123456;
    start(&mut dsp, &mut host, 0);
    dsp.core.r.gpr[4] = 0x123456;
    run_until_halt(&mut dsp, &mut host);
    assert_eq!(dsp.ram[5], 0x5a);
    assert_eq!(dsp.core.r.gpr[1], 0x99);
    assert_eq!(dsp.core.r.gpr[4], 0x42);
    assert_eq!(dsp.core.r.a, 0); // CLEAR after swap(A=0x123456)
    assert_eq!(dsp.core.r.mar, 0x700006);
}

#[test]
fn irq_on_halt_and_acknowledge() {
    let (mut dsp, mut host) = make(&[ld_a_imm(1), HALT]);
    start(&mut dsp, &mut host, 0);
    assert!(!host.irq);
    run_until_halt(&mut dsp, &mut host);
    assert!(host.irq);
    assert_eq!(dsp.read_io(&mut host, 0x7f5e, 0) & 0x02, 0x02); // r.i
    assert_eq!(dsp.read_io(&mut host, 0x7f5e, 0) & 0xc0, 0x00); // idle
    dsp.write_io(&mut host, 0x7f51, 1); // disable -> deassert
    assert!(!host.irq);
    assert_eq!(dsp.read_io(&mut host, 0x7f5e, 0) & 0x02, 0);
    assert_eq!(host.events, vec![true, false]);

    // with IRQ disabled, halting raises nothing
    start(&mut dsp, &mut host, 0);
    run_until_halt(&mut dsp, &mut host);
    assert_eq!(host.events, vec![true, false]);

    // re-enable; halted chip still consumes time so run() returns
    dsp.write_io(&mut host, 0x7f51, 0);
    dsp.clock -= 1000;
    dsp.run(&mut host);
    assert!(dsp.clock >= 0);
}

#[test]
fn dma_rom_to_data_ram() {
    let (mut dsp, mut host) = make(&[HALT]);
    // source 00:8200 (rom linear 0x200), target 00:6000 (data RAM), length 16
    for (a, d) in [(0x7f40, 0x00), (0x7f41, 0x82), (0x7f42, 0x00), (0x7f43, 16), (0x7f44, 0), (0x7f45, 0x00), (0x7f46, 0x60)] {
        dsp.write_io(&mut host, a, d);
    }
    assert!(!dsp.busy());
    dsp.write_io(&mut host, 0x7f47, 0x00); // starts DMA (chip halted)
    assert!(dsp.busy());
    // while busy, CPU reads of 00:ffc0+ (lorom offset 0x7fc0) return IO registers
    assert_eq!(dsp.read_rom(&mut host, 0x7fc1, 0), 0x82);
    assert_eq!(dsp.read_io(&mut host, 0x7f5e, 0) & 0xc0, 0xc0);
    dsp.clock -= 10 * dsp.frequency() as i64;
    dsp.run(&mut host);
    assert!(!dsp.busy());
    assert_eq!(&dsp.data_ram[..16], &dsp.rom[0x200..0x210]);
    // not busy: ROM reads go to ROM
    assert_eq!(dsp.read_rom(&mut host, 0x0001, 0), dsp.rom[1]);
    // DMA timing: 16 * (1+3 rom wait + 1+0 for dram)
    assert!(dsp.clock >= 0);
}

#[test]
fn cpu_register_window_and_vectors() {
    let (mut dsp, mut host) = make(&[HALT]);
    dsp.write_io(&mut host, 0x7f83, 0x11);
    dsp.write_io(&mut host, 0x7f84, 0x22);
    dsp.write_io(&mut host, 0x7f85, 0x33);
    assert_eq!(dsp.core.r.gpr[1], 0x332211);
    assert_eq!(dsp.read_io(&mut host, 0x7fc4, 0), 0x22);
    dsp.write_io(&mut host, 0x7f6a, 0x5c);
    assert_eq!(dsp.read_io(&mut host, 0x7f6a, 0), 0x5c);
    dsp.write_io(&mut host, 0x7f50, 0x52);
    assert_eq!(dsp.read_io(&mut host, 0x7f50, 0), 0x52);
}

#[test]
fn timing_step_accounting() {
    // Cache load of 256 words from ROM: 512 * (1+3) steps of cpu_frequency each.
    let (mut dsp, mut host) = make(&[HALT]);
    start(&mut dsp, &mut host, 0);
    dsp.clock = -1;
    dsp.run(&mut host);
    assert_eq!(dsp.clock, -1 + 512 * 4 * CPU_HZ as i64);
}
