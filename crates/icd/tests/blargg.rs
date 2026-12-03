//! Blargg GB test ROMs (from https://github.com/retrio/gb-test-roms), run on the SameBoy port
//! as an SGB (NO_SFC) with the Super Game Boy boot ROM; results are read from the serial port.
//! ROMs are expected in `testdata/gb-test-roms/` and the boot ROMs (`sgb1.boot.rom`,
//! `sgb2.boot.rom`, which are not part of the repository) in `testdata/firmware/`; both folders
//! are gitignored and the tests skip if a file is missing.

use gb::{cb, Callbacks, Gameboy};
use std::path::PathBuf;

struct Serial {
    sb: u8,
    text: String,
}

impl Callbacks for Serial {
    fn mask(&self) -> u32 {
        cb::WRITE_MEMORY
    }
    fn write_memory(&mut self, _gb: &mut Gameboy, addr: u16, data: u8) -> bool {
        if addr == 0xFF01 {
            self.sb = data;
        }
        if addr == 0xFF02 && data == 0x81 {
            self.text.push(self.sb as char);
        }
        true
    }
}

fn rom_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/gb-test-roms")
}

/// Returns None if the ROM or the boot ROM is missing.
fn run_rom(file: &str, model: u32, max_seconds: u64) -> Option<String> {
    let path = rom_dir().join(file);
    let rom = std::fs::read(&path).ok()?;
    let boot_rom = if model == gb::model::SGB2_NO_SFC { "sgb2.boot.rom" } else { "sgb1.boot.rom" };
    let boot_rom = std::fs::read(rom_dir().join("../firmware").join(boot_rom)).ok()?;
    let mut gb = Gameboy::new(model);
    gb.load_boot_rom(&boot_rom);
    gb.load_rom(&rom);
    gb.reset();
    let mut serial = Serial { sb: 0, text: String::new() };
    let budget: u64 = max_seconds * 8_388_608; // 8 MHz units
    let mut elapsed: u64 = 0;
    while elapsed < budget {
        elapsed += gb.run_with(&mut serial) as u64;
        // Newer Blargg ROMs: $A000 = status (0x80 while running), $A001-3 = DE B0 61, text at $A004.
        let m = &gb.mbc_ram;
        if m.len() > 4 && m[1] == 0xDE && m[2] == 0xB0 && m[3] == 0x61 && m[0] != 0x80 && m[0] != 0xFF {
            let text: String = m[4..].iter().take_while(|&&c| c != 0).map(|&c| c as char).collect();
            return Some(format!("{text}\n(status {})", m[0]));
        }
        if serial.text.contains("Passed") || serial.text.contains("Failed") {
            // let the final line print
            if serial.text.ends_with('\n') && (serial.text.matches("Passed").count() > 0 || serial.text.contains("Failed")) {
                break;
            }
        }
    }
    // Screen-only ROMs (e.g. halt_bug): append the BG tile map ($9800) decoded as ASCII.
    let map: String = gb.vram[0x1800..0x1C00]
        .chunks(32)
        .map(|row| row[..20].iter().map(|&c| if (0x20..0x7F).contains(&c) { c as char } else { ' ' }).collect::<String>().trim_end().to_string() + "\n")
        .collect();
    Some(serial.text + &map)
}

fn check(file: &str, model: u32, secs: u64) {
    match run_rom(file, model, secs) {
        None => eprintln!("skipping {file}: it or the boot ROM was not found in testdata/gb-test-roms, testdata/firmware"),
        Some(text) => {
            println!("=== {file} ===\n{text}");
            assert!(text.contains("Passed") && !text.contains("Failed"), "{file} failed:\n{text}");
        }
    }
}

#[test]
fn cpu_instrs() {
    check("cpu_instrs_cpu_instrs.gb", gb::model::SGB_NO_SFC, 120);
}

#[test]
fn instr_timing() {
    check("instr_timing_instr_timing.gb", gb::model::SGB_NO_SFC, 30);
}

#[test]
fn mem_timing() {
    check("mem_timing_mem_timing.gb", gb::model::SGB_NO_SFC, 30);
}

#[test]
fn mem_timing_2() {
    check("mem_timing-2_mem_timing.gb", gb::model::SGB2_NO_SFC, 30);
}

#[test]
fn halt_bug() {
    check("halt_bug.gb", gb::model::SGB_NO_SFC, 30);
}

#[test]
fn dmg_sound() {
    check("dmg_sound_dmg_sound.gb", gb::model::SGB_NO_SFC, 60);
}

#[test]
fn oam_bug() {
    check("oam_bug_oam_bug.gb", gb::model::SGB_NO_SFC, 60);
}
