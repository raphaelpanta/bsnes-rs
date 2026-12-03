//! The console boot ROMs come from the user's files (`snes::firmware`): where the platform
//! looks for them and what the core reports without them. The contents here are made up, so
//! these tests need nothing outside the repository.

use snes::platform::{self, GameSlot, PathId, Platform, RomPlatform};
use snes::{Configuration, System};
use std::path::{Path, PathBuf};

/// A LoROM image; `cart_type` 0xE3 selects the Super Game Boy board.
fn image(title: &[u8; 21], cart_type: u8) -> Vec<u8> {
    let mut rom = vec![0u8; 0x8000];
    rom[0x7fc0..0x7fd5].copy_from_slice(title);
    rom[0x7fd5] = 0x20;
    rom[0x7fd6] = cart_type;
    rom[0x7fd7] = 0x08;
    rom[0x7fd9] = 0x01;
    rom[0x7ffd] = 0x80;
    rom
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bsnes-rs-firmware-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn put(dir: &Path, name: &str, data: &[u8]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), data).unwrap();
}

/// A Game Boy cartridge for the Super Game Boy's slot.
fn game_boy(dir: &Path) -> GameSlot {
    let mut rom = vec![0u8; 0x8000];
    rom[0x134..0x13B].copy_from_slice(b"SGBTEST");
    GameSlot { location: dir.join("game.gb").to_string_lossy().to_string(), program: rom, ..Default::default() }
}

fn load_error(plat: RomPlatform) -> String {
    match System::load(Box::new(plat), "Auto", Configuration::default()) {
        Ok(_) => panic!("the system loaded"),
        Err(e) => e,
    }
}

#[test]
fn boot_roms_are_looked_up_in_the_firmware_folders() {
    let base = scratch("lookup");
    let (games, explicit, user) = (base.join("games"), base.join("explicit"), base.join("user"));
    let slot = |title: &[u8; 21], cart_type: u8| platform::load_super_famicom(&games.join("game.sfc").to_string_lossy(), image(title, cart_type), None).unwrap();
    let mut plat = RomPlatform::new(slot(b"FIRMWARE LOOKUP TEST ", 0));
    plat.firmware_dir = Some(explicit.clone());
    plat.user_firmware_dir = Some(user.clone());
    assert_eq!(plat.firmware_dirs(), [explicit.clone(), games.clone(), games.join("Firmware"), user.clone()]);
    assert_eq!(plat.read(PathId::System, "ipl.rom"), None);

    // each folder is searched before the ones after it
    for (n, dir) in [&user, &games.join("Firmware"), &games, &explicit].into_iter().enumerate() {
        put(dir, "ipl.rom", &[n as u8; 64]);
        assert_eq!(plat.read(PathId::System, "ipl.rom"), Some(vec![n as u8; 64]), "{}", dir.display());
    }

    // other names the same dumps commonly have are accepted, bsnes's name first
    put(&explicit, "spc700.rom", &[9; 64]);
    assert_eq!(plat.read(PathId::System, "ipl.rom"), Some(vec![3; 64]));
    std::fs::remove_file(explicit.join("ipl.rom")).unwrap();
    assert_eq!(plat.read(PathId::System, "ipl.rom"), Some(vec![9; 64]));
    put(&user, "sgb_boot.bin", &[1; 256]);
    put(&user, "sgb2_boot.bin", &[2; 256]);
    assert_eq!(plat.read(PathId::System, "sgb1.boot.rom"), Some(vec![1; 256]));
    assert_eq!(plat.read(PathId::System, "sgb2.boot.rom"), Some(vec![2; 256]));
    assert_eq!(snes::firmware::sgb_boot_rom(&mut plat, false), Ok(vec![1; 256]));
    assert_eq!(snes::firmware::sgb_boot_rom(&mut plat, true), Ok(vec![2; 256]));

    // nothing else is read from those folders as a system file
    put(&user, "settings.bml", b"x");
    assert_eq!(plat.read(PathId::System, "settings.bml"), None);
    assert_eq!(plat.read(PathId::System, "../user/settings.bml"), None);
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn no_system_loads_without_the_boot_rom() {
    let base = scratch("missing");
    let location = base.join("game.sfc").to_string_lossy().to_string();
    let slot = platform::load_super_famicom(&location, image(b"MISSING BOOT ROM TEST", 0), None).unwrap();
    let e = load_error(RomPlatform::new(slot.clone()));
    assert!(snes::firmware::is_missing(&e), "{e}");
    assert_eq!(e, "Missing boot ROM: ipl.rom (the boot ROM of the S-SMP sound processor, 64 bytes). bsnes-rs does not include it: supply your own copy.");

    // a file of another size is not the boot ROM
    put(&base, "ipl.rom", &[0; 2048]);
    let e = load_error(RomPlatform::new(slot.clone()));
    assert_eq!(e, "ipl.rom must be 64 bytes, the file supplied has 2048");
    assert!(!snes::firmware::is_missing(&e));

    // with one (made-up contents; nothing is run) the system loads
    put(&base, "ipl.rom", &[0; 64]);
    assert!(System::load(Box::new(RomPlatform::new(slot)), "Auto", Configuration::default()).is_ok());
    let _ = std::fs::remove_dir_all(base);
}

#[test]
fn a_super_game_boy_needs_the_boot_rom_of_its_model() {
    let base = scratch("sgb");
    put(&base, "ipl.rom", &[0; 64]); // made-up contents; nothing is run
    let location = base.join("sgb.sfc").to_string_lossy().to_string();
    let slot = platform::load_super_famicom(&location, image(b"SUPER GAMEBOY        ", 0xE3), None).unwrap();
    assert!(slot.manifest.contains("GB-LOROM"), "{}", slot.manifest);
    let platform_with_cartridge = || {
        let mut plat = RomPlatform::new(slot.clone());
        plat.game_boy = Some(game_boy(&base));
        plat
    };

    let e = load_error(platform_with_cartridge());
    assert!(snes::firmware::is_missing(&e), "{e}");
    assert!(e.starts_with("Missing boot ROM: sgb1.boot.rom (the boot ROM of the Super Game Boy, 256 bytes)."), "{e}");

    // the Super Game Boy 2's is another program: it does not stand in
    put(&base, "sgb2.boot.rom", &[0; 256]);
    assert!(load_error(platform_with_cartridge()).starts_with("Missing boot ROM: sgb1.boot.rom"));

    put(&base, "sgb1.boot.rom", &[0; 256]);
    let sys = System::load(Box::new(platform_with_cartridge()), "Auto", Configuration::default()).unwrap_or_else(|e| panic!("{e}"));
    assert!(sys.cart.has.icd);
    let _ = std::fs::remove_dir_all(base);

    // bsnes's combined format: the boot ROM at the end of the cartridge's ROM image
    let base = scratch("sgb-combined");
    put(&base, "ipl.rom", &[0; 64]);
    let mut combined = image(b"SUPER GAMEBOY        ", 0xE3);
    combined.extend_from_slice(&[0; 256]);
    let slot = platform::load_super_famicom(&base.join("sgb.sfc").to_string_lossy(), combined, None).unwrap();
    assert_eq!((slot.program.len(), slot.firmware.len()), (0x8000, 256));
    let mut plat = RomPlatform::new(slot);
    plat.game_boy = Some(game_boy(&base));
    assert!(System::load(Box::new(plat), "Auto", Configuration::default()).is_ok());
    let _ = std::fs::remove_dir_all(base);
}
