//! uPD7725/uPD96050 core tests with hand-assembled programs (encodings per the bsnes
//! instruction decoder: OP=00, RT=01, JP=10, LD=11 in bits 23-22).

use necdsp::{NecDsp, Revision};

const CPU_HZ: u32 = 21_477_272;

fn ld(id: u16, dst: u32) -> u32 {
    3 << 22 | (id as u32) << 6 | dst
}

#[allow(clippy::too_many_arguments)]
fn op(pselect: u32, alu: u32, asl: u32, dpl: u32, dphm: u32, rpdcr: u32, src: u32, dst: u32) -> u32 {
    pselect << 20 | alu << 16 | asl << 15 | dpl << 13 | dphm << 9 | rpdcr << 8 | src << 4 | dst
}

fn jp(brch: u32, na: u32) -> u32 {
    2 << 22 | brch << 13 | na << 2
}

const JRQM: u32 = 0x0be;
const LJMP: u32 = 0x100;
const LCALL: u32 = 0x140;

fn dsp_with(program: &[u32]) -> NecDsp {
    let mut dsp = NecDsp::new();
    dsp.revision = Revision::Upd7725;
    dsp.set_frequency(NecDsp::UPD7725_DEFAULT_FREQUENCY);
    for (i, w) in program.iter().enumerate() {
        dsp.program_rom[i] = *w;
    }
    dsp.power(CPU_HZ);
    dsp
}

/// Give the DSP exactly `n` instruction slots of time and run.
fn steps(dsp: &mut NecDsp, n: i64) {
    dsp.clock -= n * CPU_HZ as i64;
    dsp.run();
}

#[test]
fn alu_add_overflow_and_sub_zero_flags() {
    let mut dsp = dsp_with(&[
        ld(0x7fff, 1),                 // A = 0x7fff
        ld(0x0001, 3),                 // TR = 1
        op(1, 5, 0, 0, 0, 0, 3, 0),    // ADD A, idb(TR)
        ld(0x8000, 2),                 // B = 0x8000
        op(1, 4, 1, 0, 0, 0, 2, 0),    // SUB B, idb(B)
        jp(LJMP, 5),                   // halt
    ]);
    steps(&mut dsp, 3);
    assert_eq!(dsp.regs.a as u16, 0x8000);
    let fa = dsp.flags.a;
    assert!(fa.ov0 && fa.ov1 && fa.s0 && fa.s1 && !fa.z && !fa.c, "{fa:?}");

    steps(&mut dsp, 2);
    assert_eq!(dsp.regs.b, 0);
    let fb = dsp.flags.b;
    assert!(fb.z && !fb.c && !fb.ov0 && !fb.ov1 && !fb.s0 && !fb.s1, "{fb:?}");

    // halted at 5
    steps(&mut dsp, 10);
    assert_eq!(dsp.regs.pc, 5);
}

#[test]
fn alu_carry_shift_and_multiplier() {
    let mut dsp = dsp_with(&[
        ld(0xffff, 1),              // A = 0xffff
        op(1, 9, 0, 0, 0, 0, 0, 0), // INC A -> 0, carry
        ld(0x8001, 2),              // B = 0x8001
        op(0, 12, 1, 0, 0, 0, 0, 0), // SHL1 B (ROL with carry-in = A.c = 1)
        ld(0x4000, 10),             // K = 0x4000
        ld(0x2000, 13),             // L = 0x2000  -> M/N updated after exec
        op(0, 15, 0, 0, 0, 0, 0, 0), // XCHG A
        jp(LJMP, 7),
    ]);
    steps(&mut dsp, 2);
    assert_eq!(dsp.regs.a, 0);
    assert!(dsp.flags.a.c && dsp.flags.a.z);
    steps(&mut dsp, 2);
    assert_eq!(dsp.regs.b as u16, 0x0003);
    assert!(dsp.flags.b.c); // old bit 15
    steps(&mut dsp, 2);
    // 0x4000 * 0x2000 = 0x08000000: M = >>15 = 0x1000, N = <<1 truncated = 0
    assert_eq!(dsp.regs.m, 0x1000);
    assert_eq!(dsp.regs.n, 0);
}

#[test]
fn data_ram_dp_modifiers_and_call_return() {
    let mut dsp = dsp_with(&[
        ld(0x00f0, 4),                  // 0: DP = 0xf0
        ld(0xabcd, 15),                 // 1: RAM[0xf0] = 0xabcd
        op(0, 0, 0, 1, 0, 0, 0, 0),     // 2: DPINC -> 0xf1
        op(0, 0, 0, 2, 0, 0, 0, 0),     // 3: DPDEC -> 0xf0
        op(0, 0, 0, 2, 0, 0, 0, 0),     // 4: DPDEC -> 0xff (low nibble wraps)
        op(0, 0, 0, 3, 0x3, 0, 0, 0),   // 5: DPCLR then XOR 0x30 -> 0xf0 ^ 0x30 = 0xc0
        jp(LCALL, 10),                  // 6: call 10
        jp(LJMP, 7),                    // 7: halt
        0,
        0,
        (1 << 22) | op(0, 0, 0, 0, 0, 0, 15, 1), // 10: RT, A = RAM[DP]
    ]);
    steps(&mut dsp, 3);
    assert_eq!(dsp.data_ram[0xf0], 0xabcd);
    assert_eq!(dsp.regs.dp, 0xf1);
    steps(&mut dsp, 2);
    assert_eq!(dsp.regs.dp, 0xff);
    steps(&mut dsp, 1);
    assert_eq!(dsp.regs.dp, 0xc0);
    steps(&mut dsp, 1);
    assert_eq!(dsp.regs.pc, 10);
    assert_eq!(dsp.regs.sp, 1);
    dsp.data_ram[0xc0] = 0x1357;
    steps(&mut dsp, 1);
    assert_eq!(dsp.regs.pc, 7);
    assert_eq!(dsp.regs.sp, 0);
    assert_eq!(dsp.regs.a, 0x1357);
}

#[test]
fn dr_sr_handshake_through_bus_interface() {
    let mut dsp = dsp_with(&[
        ld(0x1234, 6),                  // 0: DR = 0x1234, RQM = 1
        jp(JRQM, 1),                    // 1: wait until host read both bytes
        op(0, 0, 0, 0, 0, 0, 8, 0),     // 2: mov DR -> non (sets RQM: ready for input)
        jp(JRQM, 3),                    // 3: wait until host wrote both bytes
        op(0, 0, 0, 1, 0, 0, 9, 15),    // 4: RAM[DP] = DR ; DPINC
        op(0, 0, 0, 0, 0, 0, 9, 1),     // 5: A = DR
        op(0, 9, 0, 0, 0, 0, 0, 0),     // 6: INC A
        op(0, 0, 0, 0, 0, 0, 1, 6),     // 7: DR = A (RQM = 1)
        jp(JRQM, 8),                    // 8: wait for host read
        jp(LJMP, 9),                    // 9: halt
    ]);
    dsp.clock -= 100 * CPU_HZ as i64;
    // SR: RQM (bit 7 of the high byte) set, 16-bit mode (DRC=0)
    assert_eq!(dsp.read(1, 0) & 0x80, 0x80);
    assert_eq!(dsp.read(0, 0), 0x34);
    assert_eq!(dsp.read(1, 0) & 0x10, 0x10, "DRS set between bytes");
    assert_eq!(dsp.read(0, 0), 0x12);
    assert_eq!(dsp.read(1, 0) & 0x80, 0x00, "RQM cleared after second byte");

    dsp.clock -= 100 * CPU_HZ as i64;
    assert_eq!(dsp.read(1, 0) & 0x80, 0x80, "DSP requests input");
    dsp.write(0, 0x78);
    dsp.write(0, 0x56);
    dsp.clock -= 100 * CPU_HZ as i64;
    dsp.run();
    assert_eq!(dsp.data_ram[0], 0x5678);
    assert_eq!(dsp.read(0, 0), 0x79);
    assert_eq!(dsp.read(0, 0), 0x56);
    dsp.clock -= 100 * CPU_HZ as i64;
    dsp.run();
    assert_eq!(dsp.regs.pc, 9);
}

#[test]
fn run_respects_clock_budget() {
    let mut dsp = dsp_with(&[jp(LJMP, 0)]);
    dsp.clock = -(CPU_HZ as i64) * 3 + 1; // 3 instructions worth of debt
    dsp.run();
    assert!(dsp.clock >= 0);
    assert_eq!(dsp.clock, 1);
    // host-style accounting: cpu clocks * dsp frequency
    dsp.clock -= 1000 * dsp.frequency() as i64;
    dsp.run();
    assert!(dsp.clock >= 0 && dsp.clock < CPU_HZ as i64);
}

#[test]
fn upd96050_ram_window_and_widths() {
    let mut dsp = NecDsp::new();
    dsp.revision = Revision::Upd96050;
    dsp.power(CPU_HZ);
    dsp.write_ram(0x0002, 0xcd);
    dsp.write_ram(0x0003, 0xab);
    assert_eq!(dsp.data_ram[1], 0xabcd);
    assert_eq!(dsp.read_ram(0x1002, 0), 0xcd); // 12-bit window mirrors
    assert_eq!(dsp.read_ram(0xfff, 0), (dsp.data_ram[2047] >> 8) as u8);
    // 11-bit DP on uPD96050
    dsp.program_rom[0] = ld(0x07ff, 4);
    dsp.program_rom[1] = ld(0x5555, 15);
    dsp.program_rom[2] = jp(LJMP, 2);
    steps(&mut dsp, 2);
    assert_eq!(dsp.regs.dp, 0x7ff);
    assert_eq!(dsp.data_ram[0x7ff], 0x5555);
}

#[test]
fn firmware_and_save_layout() {
    let mut dsp = NecDsp::new();
    let mut prog = vec![0u8; 2048 * 3];
    prog[0..3].copy_from_slice(&[0x56, 0x34, 0x12]);
    prog[6141..6144].copy_from_slice(&[0x01, 0x02, 0x03]);
    let mut data = vec![0u8; 1024 * 2];
    data[0..2].copy_from_slice(&[0xcd, 0xab]);
    dsp.load_program_rom(&prog);
    dsp.load_data_rom(&data);
    assert_eq!(dsp.program_rom[0], 0x123456);
    assert_eq!(dsp.program_rom[2047], 0x030201);
    assert_eq!(dsp.data_rom[0], 0xabcd);
    dsp.revision = Revision::Upd7725;
    let fw = dsp.firmware();
    assert_eq!(fw.len(), 2048 * 3 + 1024 * 2);
    assert_eq!(&fw[..6144], &prog[..]);
    assert_eq!(&fw[6144..], &data[..]);

    let mut ram = vec![0u8; 512];
    ram[2] = 0x11;
    ram[3] = 0x22;
    dsp.load_data_ram(&ram);
    assert_eq!(dsp.data_ram[1], 0x2211);
    assert_eq!(dsp.save_data_ram(), ram);
    dsp.revision = Revision::Upd96050;
    assert_eq!(dsp.save_data_ram().len(), 4096);
    assert_eq!(dsp.firmware().len(), 16384 * 3 + 2048 * 2);
}

#[test]
fn disassembler_smoke() {
    let dsp = dsp_with(&[ld(0x1234, 6), jp(LJMP, 5), op(1, 5, 0, 1, 0, 0, 3, 0)]);
    assert_eq!(dsp.disassemble(0), "0000  ld      $1234,dr");
    assert_eq!(dsp.disassemble(1), "0001  ljmp    $0005");
    assert!(dsp.disassemble(2).starts_with("0002  add     idb,a\n      mov     tr,non\n      dpinc"));
}
