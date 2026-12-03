//! Console boot ROMs.
//!
//! bsnes embeds three programs that the consoles hold in ROM: the 64-byte boot ROM of the
//! S-SMP (`ipl.rom`, which every game needs to start its sound program) and the 256-byte boot
//! ROMs of the Super Game Boy and Super Game Boy 2. They are the console maker's code and no
//! free licence covers them, so bsnes-rs does not include them. The core asks the platform
//! for them, like it does for coprocessor firmware, and the platform reads the user's own
//! copies from a firmware folder.

use crate::platform::{PathId, Platform};

/// A boot ROM the user supplies.
pub struct BootRom {
    /// File name the platform is asked for (bsnes's name for it).
    pub name: &'static str,
    /// Other file names the same dump commonly has.
    pub aliases: &'static [&'static str],
    pub size: usize,
    pub what: &'static str,
    /// SHA-256 of the dump bsnes uses, for the user to compare their copy with.
    pub sha256: &'static str,
}

pub const IPL_ROM: BootRom = BootRom {
    name: "ipl.rom",
    aliases: &["spc700.rom"],
    size: 64,
    what: "the boot ROM of the S-SMP sound processor",
    sha256: "c95f88b299030d5afa55b1031e2b5ef2dff650c4b4e6bb6f8b1359436521278f",
};

pub const SGB1_BOOT_ROM: BootRom = BootRom {
    name: "sgb1.boot.rom",
    aliases: &["sgb_boot.bin"],
    size: 256,
    what: "the boot ROM of the Super Game Boy",
    sha256: "0e4ddff32fc9d1eeaae812a157dd246459b00c9e14f2f61751f661f32361e360",
};

pub const SGB2_BOOT_ROM: BootRom = BootRom {
    name: "sgb2.boot.rom",
    aliases: &["sgb2_boot.bin"],
    size: 256,
    what: "the boot ROM of the Super Game Boy 2",
    sha256: "fd243c4fb27008986316ce3df29e9cfbcdc0cd52704970555a8bb76edbec3988",
};

pub const ALL: [&BootRom; 3] = [&IPL_ROM, &SGB1_BOOT_ROM, &SGB2_BOOT_ROM];

/// Start of the error returned when a boot ROM was not supplied (see [`is_missing`]).
const MISSING: &str = "Missing boot ROM: ";

fn missing(rom: &BootRom) -> String {
    format!("{MISSING}{} ({}, {} bytes). bsnes-rs does not include it: supply your own copy.", rom.name, rom.what, rom.size)
}

/// Whether a load error says that a boot ROM was not supplied. Frontends add where to put it.
pub fn is_missing(error: &str) -> bool {
    error.starts_with(MISSING)
}

fn checked(rom: &BootRom, data: Option<Vec<u8>>) -> Result<Vec<u8>, String> {
    match data {
        Some(d) if d.len() == rom.size => Ok(d),
        Some(d) => Err(format!("{} must be {} bytes, the file supplied has {}", rom.name, rom.size, d.len())),
        None => Err(missing(rom)),
    }
}

/// `SMP::load`: bsnes opens "ipl.rom" as a required system file.
pub fn ipl_rom(platform: &mut dyn Platform) -> Result<[u8; 64], String> {
    let data = checked(&IPL_ROM, platform.read(PathId::System, IPL_ROM.name))?;
    let mut rom = [0; 64];
    rom.copy_from_slice(&data);
    Ok(rom)
}

/// The boot ROM for the Super Game Boy model on the board. Like target-bsnes
/// (`Program::openRomSuperFamicom`, "lr35902.boot.rom") it is taken from the end of the ROM
/// image or from the firmware file the manifest names; failing that, by the model's name.
pub fn sgb_boot_rom(platform: &mut dyn Platform, sgb2: bool) -> Result<Vec<u8>, String> {
    let rom = if sgb2 { &SGB2_BOOT_ROM } else { &SGB1_BOOT_ROM };
    let data = platform.read(PathId::SuperFamicom, "lr35902.boot.rom").or_else(|| platform.read(PathId::System, rom.name));
    checked(rom, data)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Files(Vec<(PathId, &'static str, Vec<u8>)>);

    impl Platform for Files {
        fn read(&mut self, id: PathId, name: &str) -> Option<Vec<u8>> {
            self.0.iter().find(|(i, n, _)| *i == id && *n == name).map(|(_, _, d)| d.clone())
        }
        fn write(&mut self, _id: PathId, _name: &str, _data: &[u8]) {}
        fn open_stream(&mut self, _id: PathId, _name: &str) -> Option<Box<dyn crate::platform::VFile>> {
            None
        }
    }

    #[test]
    fn a_missing_boot_rom_is_reported_as_such() {
        let e = ipl_rom(&mut Files(vec![])).unwrap_err();
        assert!(is_missing(&e), "{e}");
        assert!(e.contains("ipl.rom") && e.contains("64 bytes"), "{e}");
        let e = sgb_boot_rom(&mut Files(vec![]), true).unwrap_err();
        assert!(is_missing(&e) && e.contains("sgb2.boot.rom"), "{e}");
        assert!(!is_missing("Game Boy ROM too small"));
    }

    #[test]
    fn a_boot_rom_of_the_wrong_size_is_refused() {
        let e = ipl_rom(&mut Files(vec![(PathId::System, "ipl.rom", vec![0; 63])])).unwrap_err();
        assert!(!is_missing(&e) && e.contains("must be 64 bytes"), "{e}");
        let e = sgb_boot_rom(&mut Files(vec![(PathId::System, "sgb1.boot.rom", vec![0; 2304])]), false).unwrap_err();
        assert!(e.contains("must be 256 bytes"), "{e}");
    }

    #[test]
    fn the_platform_supplies_the_boot_roms() {
        // Made-up contents: only the plumbing is checked here.
        let ipl: Vec<u8> = (0..64).collect();
        assert_eq!(ipl_rom(&mut Files(vec![(PathId::System, "ipl.rom", ipl.clone())])).unwrap().to_vec(), ipl);
        let by_model = Files(vec![(PathId::System, "sgb1.boot.rom", vec![1; 256]), (PathId::System, "sgb2.boot.rom", vec![2; 256])]);
        let mut p = by_model;
        assert_eq!(sgb_boot_rom(&mut p, false).unwrap(), vec![1; 256]);
        assert_eq!(sgb_boot_rom(&mut p, true).unwrap(), vec![2; 256]);
        // The file the game's manifest names (or the end of a combined ROM image) comes first.
        let mut p = Files(vec![(PathId::SuperFamicom, "lr35902.boot.rom", vec![3; 256]), (PathId::System, "sgb1.boot.rom", vec![1; 256])]);
        assert_eq!(sgb_boot_rom(&mut p, false).unwrap(), vec![3; 256]);
    }
}
