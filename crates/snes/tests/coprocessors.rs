//! End-to-end coprocessor tests: tiny hand-assembled SNES programs whose headers make the
//! normal loader (heuristics → boards.bml → Cartridge) select each chip's board. The 65816
//! drives the chip through the real bus, and results are stored to WRAM for checking.

mod common;

use snes::platform::{self, RomPlatform};
use snes::{Configuration, System};

struct Header {
    at: usize, // 0x7fb0 (LoROM) or 0xffb0 (HiROM)
    map_mode: u8,
    cart_type: u8,
    ram_size: u8,
    subtype: u8,
    title: &'static str,
}

fn build(size: usize, h: Header, code_at: usize, code: &[u8], extra: &[(usize, &[u8])]) -> Vec<u8> {
    let mut rom = vec![0u8; size];
    rom[code_at..code_at + code.len()].copy_from_slice(code);
    for (off, bytes) in extra {
        rom[*off..*off + bytes.len()].copy_from_slice(bytes);
    }
    let a = h.at;
    rom[a + 0x0f] = h.subtype;
    let mut title = [b' '; 21];
    title[..h.title.len()].copy_from_slice(h.title.as_bytes());
    rom[a + 0x10..a + 0x25].copy_from_slice(&title);
    rom[a + 0x25] = h.map_mode;
    rom[a + 0x26] = h.cart_type;
    rom[a + 0x27] = 0x0b;
    rom[a + 0x28] = h.ram_size;
    rom[a + 0x29] = 0x01; // USA (NTSC)
    rom[a + 0x4c] = 0x00; // reset vector $8000
    rom[a + 0x4d] = 0x80;
    let sum: u32 = rom.iter().map(|&b| b as u32).sum::<u32>() + 0x1fe;
    let checksum = sum as u16;
    rom[a + 0x2c..a + 0x2e].copy_from_slice(&(!checksum).to_le_bytes());
    rom[a + 0x2e..a + 0x30].copy_from_slice(&checksum.to_le_bytes());
    rom
}

/// None (the test is skipped) when the boot ROM is not in `testdata/firmware`.
fn run(name: &str, rom: Vec<u8>, frames: u32, config: Configuration) -> Option<System> {
    run_with(name, rom, frames, config, &[], |_, _| {})
}

#[rustfmt::skip]
const START: [u8; 3] = [0x78, 0x18, 0xFB]; // sei; clc; xce

fn prog(parts: &[&[u8]]) -> Vec<u8> {
    let mut v = START.to_vec();
    for p in parts {
        v.extend_from_slice(p);
    }
    v.extend_from_slice(&[0x80, 0xFE]); // bra $
    v
}

#[test]
fn sa1_runs_program_and_shares_iram() {
    #[rustfmt::skip]
    let cpu = [
        0x78, 0x18, 0xFB,
        0xA9, 0x00, 0x8D, 0x03, 0x22,   // CRV low  = $00
        0xA9, 0x90, 0x8D, 0x04, 0x22,   // CRV high = $90  (SA-1 reset vector $9000)
        0xA9, 0x00, 0x8D, 0x00, 0x22,   // CCNT = 0: release the SA-1 from reset
        0xAD, 0x00, 0x30,               // loop: lda $3000 (I-RAM)
        0x8D, 0x10, 0x00,               // sta $0010
        0x80, 0xF8,                     // bra loop
    ];
    #[rustfmt::skip]
    let sa1 = [
        0xA9, 0xFF, 0x8D, 0x2A, 0x22,   // CIWP = $ff (I-RAM writable)
        0xA9, 0x42, 0x8D, 0x00, 0x30,   // sta $3000 = $42
        0x80, 0xFE,
    ];
    let rom = build(
        0x10000,
        Header { at: 0x7fb0, map_mode: 0x23, cart_type: 0x35, ram_size: 0x03, subtype: 0, title: "SA1 TEST" },
        0,
        &cpu,
        &[(0x1000, &sa1)],
    );
    let Some(sys) = run("sa1", rom, 5, Configuration::default()) else { return };
    assert!(sys.cart.has.sa1);
    assert_eq!(sys.cpu.wram[0x10], 0x42, "S-CPU did not see the SA-1's I-RAM write");
}

#[test]
fn dsp1_hle_multiply() {
    // no firmware available -> bsnes falls back to the DSP-1 HLE
    let sta = |v: u8| [0xA9, v, 0x8F, 0x00, 0x80, 0x30]; // lda #v; sta $30:8000 (DR)
    let code = prog(&[
        &sta(0x00), // command $00: multiply
        &sta(0x00),
        &sta(0x40), // K = $4000
        &sta(0x00),
        &sta(0x40), // I = $4000
        &[0xAF, 0x00, 0x80, 0x30, 0x8D, 0x10, 0x00], // lda $30:8000; sta $10
        &[0xAF, 0x00, 0x80, 0x30, 0x8D, 0x11, 0x00], // lda $30:8000; sta $11
    ]);
    let rom = build(0x10000, Header { at: 0x7fb0, map_mode: 0x20, cart_type: 0x03, ram_size: 0, subtype: 0, title: "PILOTWINGS" }, 0, &code, &[]);
    let Some(sys) = run("dsp1", rom, 3, Configuration::default()) else { return };
    assert!(sys.cart.has.dsp1, "expected the DSP-1 HLE");
    // $4000 * $4000 >> 15 = $2000
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11]), (0x00, 0x20));
}

#[test]
fn obc1_object_registers() {
    let code = prog(&[
        &[0xA9, 0x00, 0x8D, 0xF5, 0x7F], // $7ff5 = 0: base $1c00
        &[0xA9, 0x03, 0x8D, 0xF6, 0x7F], // $7ff6 = 3: object 3
        &[0xA9, 0x55, 0x8D, 0xF0, 0x7F], // $7ff0 = $55
        &[0xAD, 0xF0, 0x7F, 0x8D, 0x10, 0x00],
        &[0xAD, 0x0C, 0x7C, 0x8D, 0x11, 0x00], // raw RAM at $1c00 + 3*4
    ]);
    let rom = build(0x10000, Header { at: 0x7fb0, map_mode: 0x20, cart_type: 0x25, ram_size: 0x03, subtype: 0, title: "OBC1 TEST" }, 0, &code, &[]);
    let Some(sys) = run("obc1", rom, 3, Configuration::default()) else { return };
    assert!(sys.cart.has.obc1);
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11]), (0x55, 0x55));
}

#[test]
fn sdd1_bank_switching() {
    let code = prog(&[
        &[0xA9, 0x00, 0x8D, 0x05, 0x48],             // $4805 = 0: $d0-df -> 1MB bank 0
        &[0xAF, 0x00, 0x00, 0xD0, 0x8D, 0x10, 0x00], // lda $d0:0000
        &[0xA9, 0x01, 0x8D, 0x05, 0x48],             // $4805 = 1
        &[0xAF, 0x00, 0x00, 0xD0, 0x8D, 0x11, 0x00],
    ]);
    let rom = build(0x200000, Header { at: 0x7fb0, map_mode: 0x22, cart_type: 0x43, ram_size: 0, subtype: 0, title: "SDD1 TEST" }, 0, &code, &[(0x100000, &[0xAB])]);
    let Some(sys) = run("sdd1", rom, 3, Configuration::default()) else { return };
    assert!(sys.cart.has.sdd1);
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11]), (0x78, 0xAB));
}

#[test]
fn spc7110_alu_multiply() {
    let code = prog(&[
        &[0xA9, 0x00, 0x8D, 0x2E, 0x48], // unsigned
        &[0xA9, 0x34, 0x8D, 0x20, 0x48],
        &[0xA9, 0x12, 0x8D, 0x21, 0x48], // multiplicand $1234
        &[0xA9, 0x10, 0x8D, 0x24, 0x48],
        &[0xA9, 0x00, 0x8D, 0x25, 0x48], // multiplier $0010 (starts the multiply)
        &[0xEA; 16],                     // wait for the ALU latency
        &[0xAD, 0x28, 0x48, 0x8D, 0x10, 0x00],
        &[0xAD, 0x29, 0x48, 0x8D, 0x11, 0x00],
        &[0xAD, 0x2A, 0x48, 0x8D, 0x12, 0x00],
    ]);
    let rom = build(0x200000, Header { at: 0xffb0, map_mode: 0x3a, cart_type: 0xf5, ram_size: 0x01, subtype: 0x00, title: "SPC7110 TEST" }, 0x8000, &code, &[]);
    let Some(sys) = run("spc7110", rom, 3, Configuration::default()) else { return };
    assert!(sys.cart.has.spc7110);
    // $1234 * $10 = $012340
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11], sys.cpu.wram[0x12]), (0x40, 0x23, 0x01));
}

#[test]
fn cx4_hle_multiply() {
    let st = |a: u16, v: u8| [0xA9, v, 0x8D, a as u8, (a >> 8) as u8];
    let ld = |a: u16, w: u8| [0xAD, a as u8, (a >> 8) as u8, 0x8D, w, 0x00];
    let code = prog(&[
        &st(0x7f80, 0xfe),
        &st(0x7f81, 0xff),
        &st(0x7f82, 0xff), // r0 = -2
        &st(0x7f83, 0x10),
        &st(0x7f84, 0x00),
        &st(0x7f85, 0x00), // r1 = 16
        &st(0x7f4f, 0x25), // command $25: multiply
        &ld(0x7f80, 0x10),
        &ld(0x7f81, 0x11),
        &ld(0x7f82, 0x12),
    ]);
    let rom = build(0x10000, Header { at: 0x7fb0, map_mode: 0x20, cart_type: 0xf3, ram_size: 0, subtype: 0x10, title: "CX4 TEST" }, 0, &code, &[]);
    let config = Configuration { coprocessor_prefer_hle: true, ..Configuration::default() };
    let Some(sys) = run("cx4", rom, 3, config) else { return };
    assert!(sys.cart.has.cx4, "expected the Cx4 HLE");
    // -2 * 16 = -32 = $ffffe0
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11], sys.cpu.wram[0x12]), (0xe0, 0xff, 0xff));
}

/// Days-since-epoch to civil year (Howard Hinnant's algorithm).
fn current_year() -> i64 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64 + snes_utc_offset();
    let z = secs.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    yoe + era * 400 + (m <= 2) as i64
}

fn snes_utc_offset() -> i64 {
    0 // the year only changes at New Year; good enough outside that minute
}

#[test]
fn sharp_rtc_readout() {
    let mut parts: Vec<Vec<u8>> = vec![vec![0xA9, 0x0d, 0x8D, 0x01, 0x28]]; // $2801 = $0d: start read
    for i in 0..15u8 {
        parts.push(vec![0xAD, 0x00, 0x28, 0x8D, 0x10 + i, 0x00]); // lda $2800; sta $10+i
    }
    let refs: Vec<&[u8]> = parts.iter().map(|p| p.as_slice()).collect();
    let code = prog(&refs);
    // ExHiROM board with the S-RTC: code lives at $40:8000 (mapped at $00:8000 via base=0x400000)
    let rom = build(0x410000, Header { at: 0x40ffb0, map_mode: 0x25, cart_type: 0x55, ram_size: 0x03, subtype: 0, title: "SRTC TEST" }, 0x408000, &code, &[]);
    let Some(mut sys) = run("srtc", rom, 3, Configuration::default()) else { return };
    assert!(sys.cart.has.sharprtc);
    // bsnes: a fresh S-RTC (no .rtc file) starts at all zeros until the game sets it
    assert_eq!(&sys.cpu.wram[0x10..0x1f], &[15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 15]);
    // Interface::synchronize(): set to wall-clock time, then reset so the program reads it again
    sys.synchronize_rtc(None);
    sys.cpu.wram[0x10..0x1f].fill(0xee);
    sys.reset();
    for _ in 0..3 {
        sys.run_frame();
    }
    let out = &sys.cpu.wram[0x10..0x1f];
    assert_eq!(out[0], 15, "start marker: {:?}", out);
    assert_eq!(out[14], 15, "end marker: {:?}", out);
    for &d in &out[1..9] {
        assert!(d <= 10, "digit out of range: {:?}", out);
    }
    let (sec, min, hour) = (out[1] + out[2] * 10, out[3] + out[4] * 10, out[5] + out[6] * 10);
    assert!(sec < 60 && min < 60 && hour < 24, "{:?}", out);
    let month = out[9];
    assert!((1..=12).contains(&month), "{:?}", out);
    // year = 900 + tm_year, e.g. 1026 for 2026
    let year = out[10] as i64 + out[11] as i64 * 10 + out[12] as i64 * 100;
    assert_eq!(year + 1000, current_year(), "{:?}", out);
}

// ------------------------------------------------------------------ helpers for firmware / slots

fn run_with(name: &str, rom: Vec<u8>, frames: u32, config: Configuration, files: &[(&str, Vec<u8>)], setup: impl FnOnce(&mut RomPlatform, &std::path::Path)) -> Option<System> {
    let firmware = common::firmware()?;
    let dir = std::env::temp_dir().join(format!("coproc-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (f, data) in files {
        std::fs::write(dir.join(f), data).unwrap();
    }
    let loc = dir.join(format!("{}.sfc", name)).to_string_lossy().to_string();
    let slot = platform::load_super_famicom(&loc, rom, None).expect("valid ROM");
    let mut plat = RomPlatform::new(slot);
    // searched after the game's folder, where the tests put their own coprocessor programs
    plat.user_firmware_dir = Some(firmware);
    setup(&mut plat, &dir);
    let mut sys = System::load(Box::new(plat), "Auto", config).unwrap_or_else(|e| panic!("{}: {}", name, e));
    for _ in 0..frames {
        sys.run_frame();
    }
    let _ = std::fs::remove_dir_all(&dir);
    Some(sys)
}

const DELAY: [u8; 5] = [0xA2, 0xFF, 0xCA, 0xD0, 0xFD]; // ldx #$ff; -: dex; bne -

fn sta(addr: u16, v: u8) -> [u8; 5] {
    [0xA9, v, 0x8D, addr as u8, (addr >> 8) as u8]
}

fn lda_to(addr: u16, wram: u8) -> [u8; 6] {
    [0xAD, addr as u8, (addr >> 8) as u8, 0x8D, wram, 0x00]
}

#[test]
fn necdsp_runs_firmware_program() {
    // uPD7725 firmware (encodings per bsnes processor/upd96050): read a 16-bit word from the
    // S-CPU, increment it, hand it back.
    let ld = |id: u32, dst: u32| 3 << 22 | id << 6 | dst;
    let op = |alu: u32, src: u32, dst: u32| alu << 16 | src << 4 | dst;
    let jp = |brch: u32, na: u32| 2 << 22 | brch << 13 | na << 2;
    const JRQM: u32 = 0x0be;
    const LJMP: u32 = 0x100;
    let program = [
        op(0, 8, 0),  // 0: mov DR -> non (request input)
        jp(JRQM, 1),  // 1: wait for both bytes
        op(0, 9, 1),  // 2: A = DR
        op(9, 0, 0),  // 3: INC A
        op(0, 1, 6),  // 4: DR = A (RQM = 1)
        jp(JRQM, 5),  // 5: wait for the host to read
        jp(LJMP, 6),  // 6: halt
    ];
    let _ = ld;
    let mut prom = vec![0u8; 2048 * 3];
    for (i, w) in program.iter().enumerate() {
        prom[i * 3..i * 3 + 3].copy_from_slice(&w.to_le_bytes()[..3]);
    }
    let drom = vec![0u8; 1024 * 2];
    let wait = [0xAF, 0x00, 0xC0, 0x30, 0x10, 0xFA]; // -: lda $30:c000 (SR); bpl -
    let code = prog(&[
        &wait,
        &[0xA9, 0x78, 0x8F, 0x00, 0x80, 0x30], // DR = $78
        &[0xA9, 0x56, 0x8F, 0x00, 0x80, 0x30], // DR = $56
        &wait,
        &[0xAF, 0x00, 0x80, 0x30, 0x8D, 0x10, 0x00],
        &[0xAF, 0x00, 0x80, 0x30, 0x8D, 0x11, 0x00],
    ]);
    let rom = build(0x10000, Header { at: 0x7fb0, map_mode: 0x20, cart_type: 0x03, ram_size: 0, subtype: 0, title: "NEC TEST" }, 0, &code, &[]);
    let Some(sys) = run_with("necdsp", rom, 5, Configuration::default(), &[("dsp1b.program.rom", prom), ("dsp1b.data.rom", drom)], |_, _| {}) else { return };
    assert!(sys.cart.has.necdsp, "expected the uPD7725 to run firmware (LLE)");
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11]), (0x79, 0x56));
}

#[test]
fn cx4_runs_hg51b_program_from_rom() {
    // HG51B program at $01:8000 (ROM offset $8000): R0 = $1234; halt
    let program: [u16; 4] = [0x6412, 0x8634, 0xe060, 0xfc00];
    let mut bytes = Vec::new();
    for w in program {
        bytes.extend_from_slice(&w.to_le_bytes());
    }
    // While the HG51B owns the cartridge bus, S-CPU ROM reads return open bus (bsnes
    // HitachiDSP::readROM), so - like real Cx4 games - run the routine from WRAM.
    let mut routine = Vec::new();
    for part in [
        &sta(0x7f49, 0x00)[..],
        &sta(0x7f4a, 0x80),
        &sta(0x7f4b, 0x01), // program ROM base $01:8000
        &sta(0x7f4d, 0x00),
        &sta(0x7f4e, 0x00), // page 0
        &sta(0x7f48, 0x00), // cache preload
        &sta(0x7f4f, 0x00), // PC = 0: start
        &DELAY,
        &DELAY,
        &lda_to(0x7f80, 0x10),
        &lda_to(0x7f81, 0x11),
        &[0x80, 0xFE],
    ] {
        routine.extend_from_slice(part);
    }
    #[rustfmt::skip]
    let code = [
        0x78, 0x18, 0xFB,
        0xA2, 0x00,                 // ldx #0
        0xBD, 0x00, 0x81,           // -: lda $8100,x
        0x9D, 0x00, 0x01,           // sta $0100,x
        0xE8,                       // inx
        0xE0, routine.len() as u8,  // cpx #len
        0xD0, 0xF5,                 // bne -
        0x4C, 0x00, 0x01,           // jmp $0100 (WRAM)
    ];
    let rom = build(0x10000, Header { at: 0x7fb0, map_mode: 0x20, cart_type: 0xf3, ram_size: 0, subtype: 0x10, title: "CX4 LLE TEST" }, 0, &code, &[(0x100, &routine), (0x8000, &bytes)]);
    let Some(sys) = run("cx4lle", rom, 5, Configuration::default()) else { return };
    assert!(sys.cart.has.hitachidsp, "expected the HG51B (LLE)");
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11]), (0x34, 0x12));
}

#[test]
fn st018_runs_arm_program() {
    // ARM program: wait for a byte from the S-CPU, add one, send it back and raise the signal
    let arm: [u32; 9] = [
        0xE3A0_0101, 0xE5D0_1020, 0xE311_0008, 0x0AFF_FFFC, 0xE5D0_2010, 0xE282_2001, 0xE5C0_2000, 0xE5C0_2010, 0xEAFF_FFF7,
    ];
    let mut prom = vec![0u8; 128 * 1024];
    for (i, w) in arm.iter().enumerate() {
        prom[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    let code = prog(&[
        &[0xAD, 0x04, 0x38, 0x10, 0xFB], // -: lda $3804; bpl - (ARM ready)
        &sta(0x3802, 0x41),
        &[0xAD, 0x04, 0x38, 0x29, 0x01, 0xF0, 0xF9], // -: lda $3804; and #1; beq -
        &lda_to(0x3800, 0x10),
    ]);
    let rom = build(0x10000, Header { at: 0x7fb0, map_mode: 0x20, cart_type: 0xf5, ram_size: 0x03, subtype: 0x02, title: "ST018 TEST" }, 0, &code, &[]);
    let Some(sys) = run_with("st018", rom, 10, Configuration::default(), &[("st018.program.rom", prom), ("st018.data.rom", vec![0; 32 * 1024])], |_, _| {}) else { return };
    assert!(sys.cart.has.armdsp);
    assert_eq!(sys.cpu.wram[0x10], 0x42);
}

#[test]
fn st010_hle_multiply() {
    let st = |off: u16, v: u8| [0xA9, v, 0x8F, off as u8, (off >> 8) as u8, 0x68]; // sta $68:xxxx
    let ld = |off: u16, w: u8| [0xAF, off as u8, (off >> 8) as u8, 0x68, 0x8D, w, 0x00];
    let code = prog(&[
        &st(0x0000, 0x00),
        &st(0x0001, 0x01), // multiplicand $0100
        &st(0x0002, 0x03),
        &st(0x0003, 0x00), // multiplier $0003
        &st(0x0020, 0x06), // op 6: multiply
        &st(0x0021, 0x80), // execute
        &ld(0x0010, 0x10),
        &ld(0x0011, 0x11),
        &ld(0x0012, 0x12),
    ]);
    let rom = build(0x10000, Header { at: 0x7fb0, map_mode: 0x20, cart_type: 0xf5, ram_size: 0, subtype: 0x01, title: "F1 ROC II" }, 0, &code, &[]);
    let Some(sys) = run("st010", rom, 3, Configuration::default()) else { return };
    assert!(sys.cart.has.st0010, "expected the ST010 HLE");
    // ($0100 * $0003) << 1 = $000600
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11], sys.cpu.wram[0x12]), (0x00, 0x06, 0x00));
}

#[test]
fn epson_rtc_readout() {
    let nops = [0xEA; 24];
    let mut parts: Vec<Vec<u8>> = vec![sta(0x4840, 1).to_vec(), sta(0x4841, 0x0c).to_vec(), nops.to_vec(), sta(0x4841, 0x00).to_vec(), nops.to_vec()];
    for i in 0..13u8 {
        parts.push(lda_to(0x4841, 0x10 + i).to_vec());
        parts.push(nops.to_vec());
    }
    let refs: Vec<&[u8]> = parts.iter().map(|p| p.as_slice()).collect();
    let code = prog(&refs);
    // SPC7110 + Epson RTC board: HiROM header, code at $00:8000 = ROM offset $8000
    let rom = build(0x200000, Header { at: 0xffb0, map_mode: 0x3a, cart_type: 0xf9, ram_size: 0x01, subtype: 0x00, title: "EPSON TEST" }, 0x8000, &code, &[]);
    let Some(mut sys) = run("epson", rom, 2, Configuration::default()) else { return };
    assert!(sys.cart.has.epsonrtc && sys.cart.has.spc7110);
    sys.synchronize_rtc(None);
    sys.cpu.wram[0x10..0x1d].fill(0xee);
    sys.reset();
    for _ in 0..3 {
        sys.run_frame();
    }
    let out = &sys.cpu.wram[0x10..0x1d];
    assert!(out.iter().all(|&v| v != 0xee), "{:?}", out);
    let (sec, min) = (out[0] + (out[1] & 7) * 10, out[2] + (out[3] & 7) * 10);
    assert!(sec < 60 && min < 60, "{:?}", out);
    let year = out[10] as i64 + (out[11] & 0xf) as i64 * 10;
    assert_eq!(year, current_year() % 100, "{:?}", out);
}

#[test]
fn bs_memory_slot_reads_cassette() {
    let code = prog(&[
        &[0xAF, 0x34, 0x12, 0xC0, 0x8D, 0x10, 0x00], // lda $c0:1234 (BS Memory slot)
        &[0xAF, 0x34, 0x12, 0xC1, 0x8D, 0x11, 0x00], // lda $c1:1234
    ]);
    // serial "ZTEJ" marks a BS-X slotted cartridge -> board BS-LOROM-RAM
    let mut rom = build(0x10000, Header { at: 0x7fb0, map_mode: 0x20, cart_type: 0x02, ram_size: 0x03, subtype: 0, title: "BS SLOT TEST" }, 0, &code, &[]);
    rom[0x7fb2..0x7fb6].copy_from_slice(b"ZTEJ");
    rom[0x7fda] = 0x33;
    let mut pack = vec![0xffu8; 0x100000]; // flash packs are 1/2/4 MB (bsnes BSMemory::load)
    pack[0x1234] = 0x5a;
    pack[0x11234] = 0xa5;
    let Some(sys) = run_with("bsx", rom, 3, Configuration::default(), &[], |plat, dir| {
        let loc = dir.join("pack.bs").to_string_lossy().to_string();
        plat.bs_memory = Some(platform::load_bs_memory(&loc, pack).unwrap());
    }) else {
        return;
    };
    assert!(sys.cart.has.bs_memory_slot && sys.cart.chips.bsmemory.is_some());
    assert_eq!((sys.cpu.wram[0x10], sys.cpu.wram[0x11]), (0x5a, 0xa5));
}
