//! Super Game Boy end-to-end: a tiny SNES program on a GB-LOROM board releases the ICD
//! from reset and polls the Game Boy's LCD line counter ($6000), with a minimal Game Boy ROM.

mod common;

use snes::platform::{self, GameSlot, RomPlatform};
use snes::{Configuration, System};

fn gb_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]); // nop; jp $0150
    rom[0x134..0x13B].copy_from_slice(b"SGBTEST");
    rom[0x146] = 0x03;
    rom[0x14B] = 0x33;
    let mut chk: u8 = 0;
    for a in 0x134..=0x14C {
        chk = chk.wrapping_sub(rom[a]).wrapping_sub(1);
    }
    rom[0x14D] = chk;
    // $0150: ld a,$91; ldh ($40),a (LCD on); loop: jr loop
    rom[0x150..0x156].copy_from_slice(&[0x3E, 0x91, 0xE0, 0x40, 0x18, 0xFE]);
    rom
}

fn snes_rom() -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    #[rustfmt::skip]
    let code = [
        0x78, 0x18, 0xFB,       // sei; clc; xce
        0xA9, 0x81,             // lda #$81
        0x8D, 0x03, 0x60,       // sta $6003 (release ICD reset)
        0xAD, 0x00, 0x60,       // loop: lda $6000 (LCD row counter)
        0x8D, 0x10, 0x00,       // sta $0010
        0x80, 0xF8,             // bra loop
    ];
    rom[..code.len()].copy_from_slice(&code);
    let h = 0x7fc0;
    rom[h..h + 21].copy_from_slice(b"SUPER GAMEBOY        ");
    rom[h + 0x15] = 0x20; // LoROM
    rom[h + 0x16] = 0xE3; // Game Boy coprocessor
    rom[h + 0x17] = 0x08;
    rom[h + 0x19] = 0x01;
    rom[0x7ffc] = 0x00;
    rom[0x7ffd] = 0x80;
    let sum: u32 = rom.iter().map(|&b| b as u32).sum::<u32>() + 0x1fe;
    let checksum = sum as u16;
    rom[h + 0x1c..h + 0x1e].copy_from_slice(&(!checksum).to_le_bytes());
    rom[h + 0x1e..h + 0x20].copy_from_slice(&checksum.to_le_bytes());
    rom
}

#[test]
fn super_game_boy_runs() {
    let Some(firmware) = common::firmware_with(&["sgb1.boot.rom"]) else { return };
    let dir = std::env::temp_dir().join(format!("sgbtest-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let loc = dir.join("sgb.sfc").to_string_lossy().to_string();
    let slot = platform::load_super_famicom(&loc, snes_rom(), None).unwrap();
    assert!(slot.manifest.contains("GB-LOROM"), "{}", slot.manifest);
    let mut plat = RomPlatform::new(slot);
    plat.user_firmware_dir = Some(firmware);
    // no Game Boy cartridge supplied up front: the core asks for it (bsnes Platform::load)
    let gb_location = dir.join("game.gb").to_string_lossy().to_string();
    let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = asked.clone();
    plat.slot_loader = Some(Box::new(move |id| {
        assert_eq!(id, snes::platform::PathId::GameBoy);
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(GameSlot { location: gb_location.clone(), program: gb_rom(), ..Default::default() })
    }));
    let mut sys = System::load(Box::new(plat), "Auto", Configuration::default()).expect("load");
    assert!(sys.cart.has.icd);
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "slot loader asked exactly once");

    let mut seen = std::collections::BTreeSet::new();
    for _ in 0..60 {
        sys.run_frame();
        seen.insert(sys.cpu.wram[0x10]);
    }
    assert!(seen.len() > 3, "ICD LCD row counter never advanced: {:?}", seen);

    // the Game Boy produces audio samples mixed into the system output
    let mut samples = Vec::new();
    sys.take_samples(&mut samples);
    assert!(!samples.is_empty());

    // save state round trip including the Game Boy
    let state = sys.serialize();
    let mut a = Vec::new();
    for _ in 0..10 {
        sys.run_frame();
        a.push(sys.cpu.wram[0x10]);
    }
    sys.unserialize(&state).expect("unserialize");
    let mut b = Vec::new();
    for _ in 0..10 {
        sys.run_frame();
        b.push(sys.cpu.wram[0x10]);
    }
    assert_eq!(a, b);
    let _ = std::fs::remove_dir_all(&dir);
}
