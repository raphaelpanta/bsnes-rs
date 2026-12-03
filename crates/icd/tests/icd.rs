//! ICD2 integration test: a hand-assembled Game Boy program is run through the ICD exactly as
//! the SGB BIOS would drive it ($6003 reset release, $6000 LY/bank polling, $6001 bank select,
//! $7800 VRAM port, $6002/$7000 command packets, $6004 joypad), with the S-CPU as master.

use icd::Icd;

const CPU_FREQUENCY: u32 = 21_477_272;
const LINE_CLOCKS: u64 = 1364; // S-CPU master clocks per SNES scanline

/// Tile 0 rows: (low plane, high plane) -> colours 0,1,2,3,0,1,2,3.
const TILE_ROWS: [(u8, u8); 8] = [(0x00, 0x00), (0xFF, 0x00), (0x00, 0xFF), (0xFF, 0xFF), (0x00, 0x00), (0xFF, 0x00), (0x00, 0xFF), (0xFF, 0xFF)];

fn build_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    // Entry point: nop; jp $0150
    rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
    rom[0x134..0x13B].copy_from_slice(b"ICDTEST");
    rom[0x146] = 0x03; // SGB flag
    rom[0x147] = 0x00; // ROM only
    rom[0x14B] = 0x33; // new licensee (required for SGB functions)
    let mut chk: u8 = 0;
    for a in 0x134..=0x14C {
        chk = chk.wrapping_sub(rom[a]).wrapping_sub(1);
    }
    rom[0x14D] = chk;

    #[rustfmt::skip]
    let code: Vec<u8> = vec![
        0xF3,                   // di
        0x31, 0xFE, 0xFF,       // ld sp,$FFFE
        // wait for LY == $90, then LCD off
        0xF0, 0x44,             // ldh a,($44)
        0xFE, 0x90,             // cp $90
        0x20, 0xFA,             // jr nz,-6
        0xAF,                   // xor a
        0xE0, 0x40,             // ldh ($40),a
        // copy 16 bytes of tile data from $0200 to $8000
        0x21, 0x00, 0x80,       // ld hl,$8000
        0x11, 0x00, 0x02,       // ld de,$0200
        0x0E, 0x10,             // ld c,16
        0x1A,                   // ld a,(de)
        0x22,                   // ld (hl+),a
        0x13,                   // inc de
        0x0D,                   // dec c
        0x20, 0xFA,             // jr nz,-6
        // clear BG map $9800-$9BFF to tile 0
        0x21, 0x00, 0x98,       // ld hl,$9800
        0x01, 0x00, 0x04,       // ld bc,$0400
        0xAF,                   // xor a
        0x22,                   // ld (hl+),a
        0x0B,                   // dec bc
        0x78,                   // ld a,b
        0xB1,                   // or c
        0x20, 0xF9,             // jr nz,-7
        0xAF, 0xE0, 0x42,       // SCY = 0
        0xE0, 0x43,             // SCX = 0
        0x3E, 0xE4, 0xE0, 0x47, // BGP = $E4 (identity)
        // sound: channel 1 square, 512 Hz, full volume, both outputs
        0x3E, 0x80, 0xE0, 0x26, // NR52
        0x3E, 0x77, 0xE0, 0x24, // NR50
        0x3E, 0xFF, 0xE0, 0x25, // NR51
        0x3E, 0x80, 0xE0, 0x11, // NR11 (50% duty)
        0x3E, 0xF0, 0xE0, 0x12, // NR12 (vol 15, no envelope)
        0x3E, 0x00, 0xE0, 0x13, // NR13
        0x3E, 0x87, 0xE0, 0x14, // NR14 (trigger, freq $700)
        0x3E, 0x91, 0xE0, 0x40, // LCDC: on, BG tiles $8000, BG on
        // loop: select d-pad, read JOYP into $FF80
        0x3E, 0x20,             // ld a,$20
        0xE0, 0x00,             // ldh ($00),a
        0xF0, 0x00,             // ldh a,($00)
        0xE0, 0x80,             // ldh ($80),a
        0x18, 0xF6,             // jr -10
    ];
    rom[0x150..0x150 + code.len()].copy_from_slice(&code);
    for (r, &(lo, hi)) in TILE_ROWS.iter().enumerate() {
        rom[0x200 + r * 2] = lo;
        rom[0x200 + r * 2 + 1] = hi;
    }
    rom
}

/// Advance the S-CPU by `clocks` master clocks, letting the ICD catch up (bsnes CPU::step).
fn cpu_step(icd: &mut Icd, clocks: u64) {
    icd.clock -= clocks as i64 * icd.frequency() as i64;
    icd.run();
}

/// The Super Game Boy boot ROMs are not part of the repository: the tests read the developer's
/// copies from `testdata/firmware` and are skipped when they are not there.
fn boot_roms() -> Option<icd::BootRoms> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/firmware");
    let read = |name: &str| std::fs::read(dir.join(name)).ok();
    match (read("sgb1.boot.rom"), read("sgb2.boot.rom")) {
        (Some(sgb1), Some(sgb2)) => Some(icd::BootRoms { sgb1: Some(sgb1), sgb2: Some(sgb2) }),
        _ => {
            eprintln!("skipping: sgb1.boot.rom and sgb2.boot.rom not found in {}", dir.display());
            None
        }
    }
}

/// An ICD that holds the boot ROMs, before `load_game_boy`.
fn blank_icd() -> Option<Icd> {
    let mut icd = Icd::new();
    icd.boot_roms = boot_roms()?;
    Some(icd)
}

fn new_icd() -> Option<Icd> {
    let mut icd = blank_icd()?;
    icd.load_game_boy(build_rom(), None).unwrap();
    icd.power(1, 0, CPU_FREQUENCY);
    Some(icd)
}

#[test]
fn icd_needs_the_boot_rom_of_its_model() {
    // no boot ROM is built in: without one the Game Boy is not created
    let mut icd = Icd::new();
    let e = icd.load_game_boy(build_rom(), None).unwrap_err();
    assert_eq!(e, "Super Game Boy boot ROM not supplied");
    // the other model's boot ROM does not do (made-up contents: only the selection is checked)
    icd.boot_roms.sgb1 = Some(vec![0; icd::BOOT_ROM_SIZE]);
    icd.configure(2, 20_971_520);
    assert_eq!(icd.load_game_boy(build_rom(), None).unwrap_err(), "Super Game Boy 2 boot ROM not supplied");
    icd.boot_roms.sgb2 = Some(vec![0; 2304]);
    assert_eq!(icd.load_game_boy(build_rom(), None).unwrap_err(), "Super Game Boy 2 boot ROM must be 256 bytes, not 2304");
    icd.boot_roms.sgb2 = Some(vec![0; icd::BOOT_ROM_SIZE]);
    icd.load_game_boy(build_rom(), None).unwrap();
    assert_eq!(icd.gameboy().get_model(), gb::model::SGB2_NO_SFC);
}

#[test]
fn icd_drives_game_boy() {
    let Some(mut icd) = new_icd() else { return };
    assert_eq!(icd.frequency(), CPU_FREQUENCY / 5);
    assert_eq!(icd.read_io(0x600f, 0), 0x21);

    // Game Boy held in reset: no progress, silence.
    for _ in 0..262 {
        cpu_step(&mut icd, LINE_CLOCKS);
    }
    assert_eq!(icd.read_io(0x6000, 0), 0);

    // Release reset (d7) at normal speed (divider 1 = /5), 1 player.
    icd.write_io(0x6003, 0x81);
    assert_eq!(icd.frequency(), CPU_FREQUENCY / 5);
    assert_eq!(icd.sample_rate(), ((CPU_FREQUENCY / 5) / 128) as f64);

    let mut seen_ly = std::collections::BTreeSet::new();
    let mut packets: Vec<[u8; 16]> = Vec::new();
    for _frame in 0..180 {
        for _line in 0..262 {
            cpu_step(&mut icd, LINE_CLOCKS);
            seen_ly.insert(icd.read_io(0x6000, 0));
            if icd.read_io(0x6002, 0) != 0 {
                let mut p = [0u8; 16];
                for (i, b) in p.iter_mut().enumerate() {
                    *b = icd.read_io(0x7000 + i as u32, 0);
                }
                packets.push(p);
            }
        }
    }

    // The LY counter port advances through all 18 visible 8-line groups (bank in bits 0-1).
    let groups: std::collections::BTreeSet<u8> = seen_ly.iter().map(|v| v & !7).collect();
    for g in (0..144).step_by(8) {
        assert!(groups.contains(&(g as u8)), "LY group {g} never observed: {seen_ly:?}");
    }
    let banks: std::collections::BTreeSet<u8> = seen_ly.iter().map(|v| v & 3).collect();
    assert_eq!(banks.len(), 4, "all 4 write banks used: {seen_ly:?}");

    // The SameBoy SGB boot ROM sends 6 header packets ($F1, $F3, ...) through JOYP.
    assert_eq!(packets.len(), 6, "packets: {packets:02x?}");
    for (i, p) in packets.iter().enumerate() {
        assert_eq!(p[0], 0xF1 + 2 * i as u8);
    }
    let rom = build_rom();
    assert_eq!(&packets[0][2..16], &rom[0x104..0x112]);

    // Wait for a fresh bank and read 320 bytes of the previous (completed) bank via $7800.
    // Like the SGB BIOS: poll $6000 until the write bank changes, then select the bank before it.
    let start = icd.read_io(0x6000, 0) & 3;
    let mut guard = 0;
    while icd.read_io(0x6000, 0) & 3 == start {
        cpu_step(&mut icd, 64);
        guard += 1;
        assert!(guard < 100_000);
    }
    let ly = icd.read_io(0x6000, 0);
    let bank = (ly & 3).wrapping_sub(1) & 3;
    icd.write_io(0x6001, bank);
    let mut row = [0u8; 512];
    for b in row.iter_mut() {
        *b = icd.read_io(0x7800, 0);
    }
    // 20 tiles x 8 lines x 2 bitplanes, SNES 2bpp layout.
    for t in 0..20 {
        for (y, &(lo, hi)) in TILE_ROWS.iter().enumerate() {
            assert_eq!(row[t * 16 + y * 2], lo, "tile {t} line {y} lo (LY port {ly:#x})");
            assert_eq!(row[t * 16 + y * 2 + 1], hi, "tile {t} line {y} hi");
        }
    }
    // Columns beyond 160 pixels are never written.
    assert!(row[320..].iter().all(|&b| b == 0xFF));
    // The read address wraps after 512 bytes.
    assert_eq!(icd.read_io(0x7800, 0), row[0]);

    // Joypad: the SNES side writes $6004; the GB program reads the d-pad nibble into $FF80.
    icd.write_io(0x6004, 0xFE); // Right pressed (active low)
    for _ in 0..10 {
        cpu_step(&mut icd, LINE_CLOCKS);
    }
    assert_eq!(icd.gameboy().hram[0] & 0x0F, 0x0E);
    icd.write_io(0x6004, 0xFF);
    for _ in 0..10 {
        cpu_step(&mut icd, LINE_CLOCKS);
    }
    assert_eq!(icd.gameboy().hram[0] & 0x0F, 0x0F);

    // Audio: one stereo sample per 128 GB clocks, square wave present.
    let mut samples = Vec::new();
    icd.take_samples(&mut samples);
    let mut samples = Vec::new();
    let frames = 60u64;
    for _ in 0..frames * 262 {
        cpu_step(&mut icd, LINE_CLOCKS);
    }
    icd.take_samples(&mut samples);
    let expected = (frames * 262 * LINE_CLOCKS) as f64 / 5.0 / 128.0;
    let got = (samples.len() / 2) as f64;
    assert!((got - expected).abs() < expected * 0.01, "got {got} stereo samples, expected ~{expected}");
    let max = samples.iter().map(|s| s.unsigned_abs()).max().unwrap();
    let min = samples.iter().copied().min().unwrap();
    assert!(max > 1000 && min < 0, "square wave expected (max |s| {max}, min {min})");

    // Battery: ROM-only cartridge has nothing to save.
    assert!(icd.save_ram().is_none());
}

#[test]
fn icd_clock_divider_and_halt() {
    let Some(mut icd) = new_icd() else { return };
    icd.write_io(0x6003, 0x80); // divider 0: /4
    assert_eq!(icd.frequency(), CPU_FREQUENCY / 4);
    icd.write_io(0x6003, 0x82);
    assert_eq!(icd.frequency(), CPU_FREQUENCY / 7);
    icd.write_io(0x6003, 0x83);
    assert_eq!(icd.frequency(), CPU_FREQUENCY / 9);
    assert_eq!(icd.sample_rate(), ((CPU_FREQUENCY / 9) / 128) as f64);
    // SGB2: dedicated oscillator.
    let Some(mut icd2) = blank_icd() else { return };
    icd2.configure(2, 20_971_520);
    icd2.load_game_boy(build_rom(), None).unwrap();
    icd2.power(2, 20_971_520, CPU_FREQUENCY);
    assert_eq!(icd2.frequency(), 20_971_520 / 5);
    assert_eq!(icd2.gameboy().get_model(), gb::model::SGB2_NO_SFC);

    // Halted DMG still produces (silent) samples at the stream rate.
    let Some(mut icd) = new_icd() else { return };
    for _ in 0..262 {
        cpu_step(&mut icd, LINE_CLOCKS);
    }
    let mut s = Vec::new();
    icd.take_samples(&mut s);
    assert!(!s.is_empty() && s.iter().all(|&x| x == 0));
}

#[test]
fn icd_save_state_round_trip() {
    let Some(mut icd) = new_icd() else { return };
    icd.write_io(0x6003, 0x81);
    for _ in 0..60 * 262 {
        cpu_step(&mut icd, LINE_CLOCKS);
    }
    let state = icd.serialize();

    let run = |icd: &mut Icd| -> (Vec<i16>, Vec<u8>) {
        let mut s = Vec::new();
        icd.take_samples(&mut s);
        s.clear();
        let mut ly = Vec::new();
        for _ in 0..30 * 262 {
            cpu_step(icd, LINE_CLOCKS);
            ly.push(icd.read_io(0x6000, 0));
        }
        icd.write_io(0x6001, 1);
        for _ in 0..512 {
            ly.push(icd.read_io(0x7800, 0));
        }
        icd.take_samples(&mut s);
        (s, ly)
    };
    let a = run(&mut icd);
    icd.unserialize(&state).unwrap();
    let b = run(&mut icd);
    assert_eq!(a.1, b.1);
    assert_eq!(a.0, b.0);

    // A fresh ICD with the same cartridge can load the state too.
    let Some(mut other) = new_icd() else { return };
    other.unserialize(&state).unwrap();
    let c = run(&mut other);
    assert_eq!(a.1, c.1);
    assert_eq!(a.0, c.0);
}

#[test]
fn icd_battery_save_ram() {
    // MBC1+RAM+BATTERY, 8 KiB RAM
    let mut rom = build_rom();
    rom[0x147] = 0x03;
    rom[0x149] = 0x02;
    let save: Vec<u8> = (0..0x2000).map(|i| (i * 7) as u8).collect();
    let Some(mut icd) = blank_icd() else { return };
    icd.load_game_boy(rom.clone(), Some(save.clone())).unwrap();
    icd.power(1, 0, CPU_FREQUENCY);
    assert_eq!(icd.save_ram().unwrap(), save);

    // MBC3+TIMER+RAM+BATTERY: RAM followed by the 48-byte VBA/BGB RTC block.
    rom[0x147] = 0x10;
    let Some(mut icd) = blank_icd() else { return };
    icd.load_game_boy(rom.clone(), Some(save.clone())).unwrap();
    icd.power(1, 0, CPU_FREQUENCY);
    let out = icd.save_ram().unwrap();
    assert_eq!(out.len(), 0x2000 + 48);
    assert_eq!(&out[..0x2000], &save[..]);
    // Reloading the produced save keeps the RTC block format.
    let Some(mut icd2) = blank_icd() else { return };
    icd2.load_game_boy(rom, Some(out.clone())).unwrap();
    assert_eq!(icd2.save_ram().unwrap()[..0x2000 + 40], out[..0x2000 + 40]);
}
