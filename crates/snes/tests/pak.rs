//! Game pak folders (bsnes "location ends with /"): ROM from program.rom, saves inside the folder.

mod common;

use snes::platform::{self, RomPlatform};
use snes::{Configuration, System};

#[test]
fn game_pak_saves_inside_folder() {
    let Some(firmware) = common::firmware() else { return };
    // LoROM + 8KB SRAM: sta $70:0000 = $42
    let mut rom = vec![0u8; 0x8000];
    let code = [0x78, 0x18, 0xFB, 0xA9, 0x42, 0x8F, 0x00, 0x00, 0x70, 0x80, 0xFE];
    rom[..code.len()].copy_from_slice(&code);
    rom[0x7fc0..0x7fd5].copy_from_slice(b"PAK SAVE TEST        ");
    rom[0x7fd5] = 0x20;
    rom[0x7fd6] = 0x02; // ROM + RAM + battery
    rom[0x7fd8] = 0x03; // 8KB
    rom[0x7fd9] = 0x01;
    rom[0x7ffd] = 0x80;

    let dir = std::env::temp_dir().join(format!("pak-test-{}.sfc", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("program.rom"), &rom).unwrap();

    let slot = platform::load_super_famicom_pak(&dir, None).expect("pak");
    assert!(slot.pak && slot.location.ends_with('/'));
    let mut plat = RomPlatform::new(slot);
    plat.user_firmware_dir = Some(firmware.clone());
    let state1 = plat.state_path(1);
    assert!(state1.starts_with(&dir), "states live in the pak: {}", state1.display());
    let mut sys = System::load(Box::new(plat), "Auto", Configuration::default()).unwrap();
    for _ in 0..3 {
        sys.run_frame();
    }
    sys.save();
    let save = std::fs::read(dir.join("save.ram")).expect("save.ram written inside the pak folder");
    assert_eq!(save.len(), 0x2000);
    assert_eq!(save[0], 0x42);

    // reloading the pak picks the save back up
    let slot = platform::load_super_famicom_pak(&dir, None).unwrap();
    let mut plat = RomPlatform::new(slot);
    plat.user_firmware_dir = Some(firmware);
    let sys = System::load(Box::new(plat), "Auto", Configuration::default()).unwrap();
    assert_eq!(sys.cart.ram[0], 0x42);
    let _ = std::fs::remove_dir_all(&dir);
}
