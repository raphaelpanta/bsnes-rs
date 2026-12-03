//! Game loading. Port of target-bsnes `program/game.cpp` (`loadFile`, `loadSuperFamicom`,
//! `loadGameBoy`, `loadBSMemory`, `loadSufamiTurbo*`), `game-pak.cpp` and the `Program::load`
//! slot prompts: ROM files, .zip / .7z archives and game pak folders.

use snes::platform::{self, GameSlot, PathId};
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    SuperFamicom,
    BsMemory,
    SufamiTurbo,
    GameBoy,
}

impl Kind {
    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Kind::SuperFamicom => &["sfc", "smc"],
            Kind::BsMemory => &["bs"],
            Kind::SufamiTurbo => &["st"],
            Kind::GameBoy => &["gb", "gbc", "sgb"],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::SuperFamicom => "SNES",
            Kind::BsMemory => "BS Memory",
            Kind::SufamiTurbo => "Sufami Turbo",
            Kind::GameBoy => "Game Boy",
        }
    }

    pub fn from_path_id(id: PathId) -> Option<Kind> {
        match id {
            PathId::BsMemory => Some(Kind::BsMemory),
            PathId::SufamiTurboA | PathId::SufamiTurboB => Some(Kind::SufamiTurbo),
            PathId::GameBoy => Some(Kind::GameBoy),
            _ => None,
        }
    }

    fn matches(self, name: &str) -> bool {
        let n = name.to_lowercase();
        self.extensions().iter().any(|e| n.ends_with(&format!(".{}", e)))
    }
}

fn ext(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

/// Program::loadFile: read an image, extracting the first matching file from .zip / .7z archives.
pub fn read_image(path: &Path, kind: Kind) -> Result<Vec<u8>, String> {
    match ext(path).as_str() {
        "zip" => {
            let data = std::fs::read(path).map_err(|e| format!("{}: {}", path.display(), e))?;
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| format!("{}: {}", path.display(), e))?;
            for i in 0..archive.len() {
                let mut file = archive.by_index(i).map_err(|e| e.to_string())?;
                if file.name().is_ok_and(|name| kind.matches(&name)) {
                    let mut out = Vec::new();
                    file.read_to_end(&mut out).map_err(|e| e.to_string())?;
                    return Ok(out);
                }
            }
            Err(format!("{}: no {} image in archive", path.display(), kind.name()))
        }
        "7z" => {
            let mut found: Option<Vec<u8>> = None;
            sevenz_rust2::decompress_file_with_extract_fn(path, std::env::temp_dir(), |entry, reader, _| {
                if found.is_none() && !entry.is_directory() && kind.matches(entry.name()) {
                    let mut out = Vec::new();
                    reader.read_to_end(&mut out)?;
                    found = Some(out);
                } else {
                    // drain entries we don't need
                    std::io::copy(reader, &mut std::io::sink())?;
                }
                Ok(true)
            })
            .map_err(|e| format!("{}: {}", path.display(), e))?;
            found.ok_or_else(|| format!("{}: no {} image in archive", path.display(), kind.name()))
        }
        _ => std::fs::read(path).map_err(|e| format!("{}: {}", path.display(), e)),
    }
}

/// Load the main Super Famicom game: a ROM image, an archive, or a game pak folder.
pub fn load_super_famicom(path: &Path) -> Result<GameSlot, String> {
    if path.is_dir() {
        return platform::load_super_famicom_pak(path, None).ok_or_else(|| format!("{}: not a valid Super Famicom game pak", path.display()));
    }
    let rom = read_image(path, Kind::SuperFamicom)?;
    platform::load_super_famicom(&path.to_string_lossy(), rom, None).ok_or_else(|| format!("{}: not a valid SNES ROM image", path.display()))
}

/// Load a slot cartridge (BS Memory, Sufami Turbo, Game Boy for the Super Game Boy).
pub fn load_slot(path: &Path, kind: Kind) -> Result<GameSlot, String> {
    let (location, data) = if path.is_dir() {
        let loc = format!("{}/", path.display().to_string().trim_end_matches('/'));
        let mut data = std::fs::read(path.join("program.rom")).map_err(|e| format!("{}: {}", path.display(), e))?;
        if kind == Kind::BsMemory {
            if let Ok(flash) = std::fs::read(path.join("program.flash")) {
                data.extend_from_slice(&flash);
            }
        }
        (loc, data)
    } else {
        (path.to_string_lossy().to_string(), read_image(path, kind)?)
    };
    let slot = match kind {
        Kind::BsMemory => platform::load_bs_memory(&location, data),
        Kind::SufamiTurbo => platform::load_sufami_turbo(&location, data),
        Kind::GameBoy => {
            if data.len() < 0x4000 {
                None
            } else {
                Some(GameSlot { location: location.clone(), pak: location.ends_with('/'), program: data, ..Default::default() })
            }
        }
        Kind::SuperFamicom => platform::load_super_famicom(&location, data, None),
    };
    slot.ok_or_else(|| format!("{}: not a valid {} image", path.display(), kind.name()))
}

/// Native open dialog for a game of `kind` (BrowserDialog in target-bsnes).
pub fn pick(kind: Kind, title: &str, start: Option<&Path>) -> Option<PathBuf> {
    let mut exts: Vec<&str> = kind.extensions().to_vec();
    exts.extend_from_slice(&["zip", "7z"]);
    let mut d = rfd::FileDialog::new().set_title(title).add_filter(format!("{} games", kind.name()), &exts).add_filter("All Files", &["*"]);
    if let Some(dir) = start {
        d = d.set_directory(dir);
    }
    let picked = d.pick_file();
    crate::dialog_test::PANEL_RETURNED.store(true, std::sync::atomic::Ordering::SeqCst);
    picked
}

/// Folder dialog for game paks.
pub fn pick_folder(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    let mut d = rfd::FileDialog::new().set_title(title);
    if let Some(dir) = start {
        d = d.set_directory(dir);
    }
    d.pick_folder()
}

/// Build the `Program::load` slot prompt used when the board has a slot that wasn't supplied.
pub fn slot_prompt(start: Option<PathBuf>) -> platform::SlotLoader {
    Box::new(move |id: PathId| {
        let kind = Kind::from_path_id(id)?;
        let title = match id {
            PathId::SufamiTurboA => "Load Sufami Turbo ROM - Slot A".to_string(),
            PathId::SufamiTurboB => "Load Sufami Turbo ROM - Slot B".to_string(),
            _ => format!("Load {} ROM", kind.name()),
        };
        let Some(path) = pick(kind, &title, start.as_deref()) else {
            eprintln!("{}: no file chosen", title);
            return None;
        };
        match load_slot(&path, kind) {
            Ok(s) => Some(s),
            Err(e) => {
                rfd::MessageDialog::new().set_title("bsnes").set_description(format!("Error: {}", e)).show();
                None
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rom() -> Vec<u8> {
        let mut rom = vec![0u8; 0x8000];
        rom[0] = 0x78;
        rom[0x7fc0..0x7fd5].copy_from_slice(b"LOADER TEST          ");
        rom[0x7fd5] = 0x20;
        rom[0x7fd9] = 0x01;
        rom[0x7ffd] = 0x80;
        rom
    }

    #[test]
    fn zip_and_pak_and_plain() {
        let dir = std::env::temp_dir().join(format!("bsnes-loader-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // plain file
        let plain = dir.join("game.sfc");
        std::fs::write(&plain, rom()).unwrap();
        let a = load_super_famicom(&plain).unwrap();
        assert_eq!(a.title, "LOADER TEST");
        assert!(!a.pak);

        // zip archive with a non-ROM entry first
        let zpath = dir.join("game.zip");
        {
            let f = std::fs::File::create(&zpath).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("readme.txt", opts).unwrap();
            std::io::Write::write_all(&mut z, b"hi").unwrap();
            z.start_file("Game.SFC", opts).unwrap();
            std::io::Write::write_all(&mut z, &rom()).unwrap();
            z.finish().unwrap();
        }
        let b = load_super_famicom(&zpath).unwrap();
        assert_eq!(b.program, a.program);

        // game pak folder
        let pak = dir.join("Pak Folder.sfc");
        std::fs::create_dir_all(&pak).unwrap();
        std::fs::write(pak.join("program.rom"), rom()).unwrap();
        let c = load_super_famicom(&pak).unwrap();
        assert!(c.pak && c.location.ends_with('/'));
        assert_eq!(c.program, a.program);

        // 7z archive
        let src = dir.join("seven");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("game.sfc"), rom()).unwrap();
        let spath = dir.join("game.7z");
        sevenz_rust2::compress_to_path(&src, &spath).unwrap();
        let d = load_super_famicom(&spath).unwrap();
        assert_eq!(d.program, a.program);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
