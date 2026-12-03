//! Platform interface (port of the parts of bsnes `Emulator::Platform` the core uses)
//! and a default ROM-file based implementation (port of target-bsnes `program/game*.cpp`).

use crate::bml;
use crate::heuristics::{self, SuperFamicom};
use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PathId {
    System = 0,
    SuperFamicom = 1,
    GameBoy = 2,
    BsMemory = 3,
    SufamiTurboA = 4,
    SufamiTurboB = 5,
}

/// A readable/writable/seekable file handle (used for MSU-1 streaming).
pub trait VFile: Send {
    fn size(&self) -> u64;
    fn seek(&mut self, pos: u64);
    fn offset(&self) -> u64;
    fn read(&mut self) -> u8;
    fn end(&self) -> bool {
        self.offset() >= self.size()
    }
}

pub struct FsFile {
    file: fs::File,
    size: u64,
    offset: u64,
    buffer: Vec<u8>,
    buffer_offset: u64,
}

impl FsFile {
    pub fn open(path: &Path) -> Option<FsFile> {
        let file = fs::File::open(path).ok()?;
        let size = file.metadata().ok()?.len();
        Some(FsFile { file, size, offset: 0, buffer: Vec::new(), buffer_offset: u64::MAX })
    }
}

impl VFile for FsFile {
    fn size(&self) -> u64 {
        self.size
    }
    fn seek(&mut self, pos: u64) {
        self.offset = pos;
    }
    fn offset(&self) -> u64 {
        self.offset
    }
    fn read(&mut self) -> u8 {
        if self.offset >= self.size {
            return 0xff;
        }
        const BLOCK: u64 = 4096;
        let block = self.offset & !(BLOCK - 1);
        if block != self.buffer_offset {
            self.buffer.resize(BLOCK as usize, 0);
            let _ = self.file.seek(SeekFrom::Start(block));
            let n = self.file.read(&mut self.buffer).unwrap_or(0);
            self.buffer.truncate(n);
            self.buffer_offset = block;
        }
        let v = self.buffer.get((self.offset - block) as usize).copied().unwrap_or(0xff);
        self.offset += 1;
        v
    }
}

/// What the emulation core asks of its host.
pub trait Platform: Send {
    /// Read a whole named file for the given slot (e.g. "save.ram", "upd7725.program.rom").
    fn read(&mut self, id: PathId, name: &str) -> Option<Vec<u8>>;
    /// Write a whole named file (save RAM, RTC).
    fn write(&mut self, id: PathId, name: &str, data: &[u8]);
    /// Open a streaming file (MSU-1 data / audio tracks).
    fn open_stream(&mut self, id: PathId, name: &str) -> Option<Box<dyn VFile>>;
    /// DIP switch settings for event cartridges.
    fn dip_settings(&mut self, _node: &bml::Node) -> u32 {
        0
    }
}

/// A loaded game, ready to be handed to `Cartridge::load` (bsnes `Program::superFamicom`).
#[derive(Default, Clone)]
pub struct GameSlot {
    pub location: String,
    pub manifest: String,
    pub title: String,
    pub region: String,
    pub verified: bool,
    pub patched: bool,
    /// game pak folder (bsnes "location ends with /"): saves and other files live inside it
    pub pak: bool,
    pub program: Vec<u8>,
    pub data: Vec<u8>,
    pub expansion: Vec<u8>,
    pub firmware: Vec<u8>,
}

pub const SUPER_FAMICOM_DATABASE: &str = include_str!("../resources/super-famicom.bml");

/// Port of target-bsnes `Program::loadSuperFamicom` for a single ROM file image.
pub fn load_super_famicom(location: &str, rom: Vec<u8>, database: Option<&bml::Node>) -> Option<GameSlot> {
    // an optional manifest next to the ROM ("game.bml")
    let side = fs::read_to_string(PathBuf::from(location).with_extension("bml")).unwrap_or_default();
    load_super_famicom_image(location, rom, side, false, database)
}

/// Port of target-bsnes `Program::loadSuperFamicom` for a game pak folder
/// (`manifest.bml`, `program.rom`, `data.rom`, `expansion.rom`, `*.boot.rom`, `*.program.rom`, `*.data.rom`).
pub fn load_super_famicom_pak(dir: &Path, database: Option<&bml::Node>) -> Option<GameSlot> {
    let manifest = fs::read_to_string(dir.join("manifest.bml")).unwrap_or_default();
    let mut rom = Vec::new();
    for name in ["program.rom", "data.rom", "expansion.rom"] {
        if let Ok(d) = fs::read(dir.join(name)) {
            rom.extend_from_slice(&d);
        }
    }
    for suffix in [".boot.rom", ".program.rom", ".data.rom"] {
        let mut files: Vec<PathBuf> = fs::read_dir(dir)
            .ok()?
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                let n = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                n.ends_with(suffix) && n != "program.rom" && n != "data.rom"
            })
            .collect();
        files.sort();
        for f in files {
            if let Ok(d) = fs::read(&f) {
                rom.extend_from_slice(&d);
            }
        }
    }
    let location = format!("{}/", dir.display().to_string().trim_end_matches('/'));
    load_super_famicom_image(&location, rom, manifest, true, database)
}

fn load_super_famicom_image(location: &str, mut rom: Vec<u8>, mut manifest: String, pak: bool, database: Option<&bml::Node>) -> Option<GameSlot> {
    if rom.len() < 0x8000 {
        return None;
    }
    heuristics::strip_copier_header(&mut rom);
    let patched = apply_patches(location, &mut rom);
    let h = SuperFamicom::new(&rom, location.trim_end_matches('/'));
    let sha256 = heuristics::sha256_hex(&rom);
    let mut slot = GameSlot { location: location.to_string(), title: h.title(), region: h.video_region().to_string(), patched, pak, ..Default::default() };

    let owned_db;
    let db = match database {
        Some(d) => d,
        None => {
            owned_db = bml::unserialize(SUPER_FAMICOM_DATABASE);
            &owned_db
        }
    };
    if let Some(game) = db.get(&format!("game(sha256={})", sha256)) {
        let mut root = bml::Node::default();
        root.children.push(game.clone());
        manifest = root.serialize();
        //the internal ROM header title is not present in the database, but is needed for internal core overrides
        manifest += &format!("  title: {}\n", slot.title);
        slot.verified = true;
    }
    slot.manifest = if !manifest.is_empty() { manifest } else { h.manifest() };

    let mut offset = 0;
    let take = |offset: &mut usize, size: usize| -> Vec<u8> {
        let end = (*offset + size).min(rom.len());
        let v = rom[(*offset).min(end)..end].to_vec();
        *offset += size;
        v
    };
    let s = h.program_rom_size();
    if s > 0 {
        slot.program = take(&mut offset, s);
    }
    let s = h.data_rom_size();
    if s > 0 {
        slot.data = take(&mut offset, s);
    }
    let s = h.expansion_rom_size();
    if s > 0 {
        slot.expansion = take(&mut offset, s);
    }
    let s = h.firmware_rom_size();
    if s > 0 {
        slot.firmware = take(&mut offset, s);
    }
    Some(slot)
}

/// Called when the core needs a slot cartridge that was not supplied up front
/// (bsnes `Platform::load` for BS Memory / Sufami Turbo / Game Boy).
pub type SlotLoader = Box<dyn FnMut(PathId) -> Option<GameSlot> + Send>;

/// Default platform that mirrors bsnes's handling of plain ROM files
/// (`Program::openRomSuperFamicom`): saves go next to the ROM (or into `saves_dir`),
/// firmware is taken from the end of the ROM image or from the firmware folders
/// ([`RomPlatform::firmware_dirs`]), which also hold the console boot ROMs.
pub struct RomPlatform {
    pub super_famicom: GameSlot,
    pub bs_memory: Option<GameSlot>,
    pub game_boy: Option<GameSlot>,
    pub sufami_turbo_a: Option<GameSlot>,
    pub sufami_turbo_b: Option<GameSlot>,
    pub saves_dir: Option<PathBuf>,
    /// Firmware folder given explicitly (`--firmware`): searched first.
    pub firmware_dir: Option<PathBuf>,
    /// The user's firmware folder (bsnes: `Firmware/` in its settings folder): searched last.
    pub user_firmware_dir: Option<PathBuf>,
    /// asked for slot cartridges the board needs but that were not supplied
    pub slot_loader: Option<SlotLoader>,
    slots_requested: [bool; 6],
    document: bml::Node,
}

impl RomPlatform {
    pub fn new(slot: GameSlot) -> Self {
        let document = bml::unserialize(&slot.manifest);
        RomPlatform { super_famicom: slot, bs_memory: None, game_boy: None, sufami_turbo_a: None, sufami_turbo_b: None, saves_dir: None, firmware_dir: None, user_firmware_dir: None, slot_loader: None, slots_requested: [false; 6], document }
    }

    fn save_path(&self, location: &str, suffix: &str) -> PathBuf {
        if location.ends_with('/') {
            // game pak: bsnes keeps saves inside the folder under their manifest names
            let name = match suffix {
                ".srm" => "save.ram",
                ".psr" => "download.ram",
                ".rtc" => "time.rtc",
                ".sav" => "save.ram",
                s => return PathBuf::from(location).join(format!("state{}", s)),
            };
            return PathBuf::from(location).join(name);
        }
        let p = PathBuf::from(location);
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        match &self.saves_dir {
            Some(d) => d.join(format!("{}{}", stem, suffix)),
            None => p.with_file_name(format!("{}{}", stem, suffix)),
        }
    }

    /// Quick save state slot file for the main game (slot 1-9 -> `<rom>.bs1` .. `<rom>.bs9`),
    /// next to the ROM or in `saves_dir`, like save RAM.
    pub fn state_path(&self, slot: u32) -> PathBuf {
        self.save_path(&self.super_famicom.location, &format!(".bs{}", slot.clamp(1, 9)))
    }

    /// Folders searched, in this order, for the files the user supplies (coprocessor firmware
    /// and the console boot ROMs): the explicit folder, the game's folder, `Firmware` next to
    /// the game, the user's firmware folder.
    pub fn firmware_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(d) = &self.firmware_dir {
            dirs.push(d.clone());
        }
        let loc = PathBuf::from(&self.super_famicom.location);
        if let Some(dir) = loc.parent() {
            dirs.push(dir.to_path_buf());
            dirs.push(dir.join("Firmware"));
        }
        if let Some(d) = &self.user_firmware_dir {
            dirs.push(d.clone());
        }
        dirs
    }

    fn firmware_file(&self, query: &str, suffix: &str) -> Option<Vec<u8>> {
        let memory = self.document.get(query)?;
        let id = memory.at("identifier").to_lowercase();
        let name = format!("{}{}", id, suffix);
        self.firmware_dirs().iter().find_map(|d| fs::read(d.join(&name)).ok())
    }

    /// A console boot ROM (`PathId::System`), under bsnes's name for it or a common alias.
    fn boot_rom_file(&self, name: &str) -> Option<Vec<u8>> {
        let rom = crate::firmware::ALL.iter().find(|r| r.name == name)?;
        self.firmware_dirs().iter().find_map(|d| std::iter::once(&rom.name).chain(rom.aliases).find_map(|n| fs::read(d.join(n)).ok()))
    }

    fn slice_firmware(&self, size: usize, start: usize, len: usize) -> Option<Vec<u8>> {
        let fw = &self.super_famicom.firmware;
        if fw.len() == size {
            return Some(fw[start..start + len].to_vec());
        }
        None
    }

    fn msu_base(&self) -> PathBuf {
        if self.super_famicom.pak {
            return PathBuf::from(&self.super_famicom.location).join("msu1");
        }
        PathBuf::from(&self.super_famicom.location).with_extension("")
    }

    /// Ask the frontend once for a slot cartridge the board needs (bsnes `platform->load`).
    fn request_slot(&mut self, id: PathId) {
        let present = match id {
            PathId::GameBoy => self.game_boy.is_some(),
            PathId::BsMemory => self.bs_memory.is_some(),
            PathId::SufamiTurboA => self.sufami_turbo_a.is_some(),
            PathId::SufamiTurboB => self.sufami_turbo_b.is_some(),
            _ => return,
        };
        if present || self.slots_requested[id as usize] {
            return;
        }
        self.slots_requested[id as usize] = true;
        let Some(loader) = self.slot_loader.as_mut() else { return };
        let slot = loader(id);
        match id {
            PathId::GameBoy => self.game_boy = slot,
            PathId::BsMemory => self.bs_memory = slot,
            PathId::SufamiTurboA => self.sufami_turbo_a = slot,
            PathId::SufamiTurboB => self.sufami_turbo_b = slot,
            _ => {}
        }
    }

    fn pak_file(location: &str, name: &str) -> Option<Vec<u8>> {
        if location.ends_with('/') {
            return fs::read(PathBuf::from(location).join(name)).ok();
        }
        None
    }
}

impl Platform for RomPlatform {
    fn read(&mut self, id: PathId, name: &str) -> Option<Vec<u8>> {
        if id != PathId::SuperFamicom && name == "manifest.bml" || id == PathId::GameBoy && name == "program.rom" {
            self.request_slot(id);
        }
        match id {
            PathId::SuperFamicom => {}
            PathId::GameBoy => {
                let s = self.game_boy.as_ref()?;
                return match name {
                    "program.rom" => Some(s.program.clone()),
                    "save.ram" => fs::read(self.save_path(&s.location, ".sav")).ok(),
                    _ => None,
                };
            }
            PathId::BsMemory => {
                let s = self.bs_memory.as_ref()?;
                return match name {
                    "manifest.bml" => Some(s.manifest.clone().into_bytes()),
                    "program.rom" | "program.flash" => Some(s.program.clone()),
                    _ => None,
                };
            }
            PathId::SufamiTurboA | PathId::SufamiTurboB => {
                let s = if id == PathId::SufamiTurboA { self.sufami_turbo_a.as_ref()? } else { self.sufami_turbo_b.as_ref()? };
                return match name {
                    "manifest.bml" => Some(s.manifest.clone().into_bytes()),
                    "program.rom" => Some(s.program.clone()),
                    "save.ram" => fs::read(self.save_path(&s.location, ".srm")).ok(),
                    _ => None,
                };
            }
            PathId::System => return self.boot_rom_file(name),
        }
        let sf = &self.super_famicom;
        if sf.pak && name.ends_with(".data.ram") {
            //game pak: coprocessor data RAM is its own file (bsnes opens `location + name`)
            return Self::pak_file(&sf.location, name);
        }
        match name {
            "manifest.bml" => Some(sf.manifest.clone().into_bytes()),
            "program.rom" => Some(sf.program.clone()),
            "data.rom" => Some(sf.data.clone()),
            "expansion.rom" => Some(sf.expansion.clone()),
            "arm6.program.rom" => self
                .slice_firmware(0x28000, 0, 0x20000)
                .or_else(|| self.firmware_file("game/board/memory(type=ROM,content=Program,architecture=ARM6)", ".program.rom")),
            "arm6.data.rom" => self
                .slice_firmware(0x28000, 0x20000, 0x8000)
                .or_else(|| self.firmware_file("game/board/memory(type=ROM,content=Data,architecture=ARM6)", ".data.rom")),
            "hg51bs169.data.rom" => self
                .slice_firmware(0xc00, 0, 0xc00)
                .or_else(|| self.firmware_file("game/board/memory(type=ROM,content=Data,architecture=HG51BS169)", ".data.rom")),
            "lr35902.boot.rom" => self
                .slice_firmware(0x100, 0, 0x100)
                .or_else(|| self.firmware_file("game/board/memory(type=ROM,content=Boot,architecture=LR35902)", ".boot.rom")),
            "upd7725.program.rom" => self
                .slice_firmware(0x2000, 0, 0x1800)
                .or_else(|| self.firmware_file("game/board/memory(type=ROM,content=Program,architecture=uPD7725)", ".program.rom")),
            "upd7725.data.rom" => self
                .slice_firmware(0x2000, 0x1800, 0x800)
                .or_else(|| self.firmware_file("game/board/memory(type=ROM,content=Data,architecture=uPD7725)", ".data.rom")),
            "upd96050.program.rom" => self
                .slice_firmware(0xd000, 0, 0xc000)
                .or_else(|| self.firmware_file("game/board/memory(type=ROM,content=Program,architecture=uPD96050)", ".program.rom")),
            "upd96050.data.rom" => self
                .slice_firmware(0xd000, 0xc000, 0x1000)
                .or_else(|| self.firmware_file("game/board/memory(type=ROM,content=Data,architecture=uPD96050)", ".data.rom")),
            "save.ram" | "arm6.data.ram" | "hg51bs169.data.ram" | "upd7725.data.ram" | "upd96050.data.ram" => {
                fs::read(self.save_path(&sf.location, ".srm")).ok()
            }
            "download.ram" => fs::read(self.save_path(&sf.location, ".psr")).ok(),
            "time.rtc" => fs::read(self.save_path(&sf.location, ".rtc")).ok(),
            "msu1/data.rom" if !sf.pak => fs::read(self.msu_base().with_extension("msu")).ok(),
            _ => None,
        }
        // game pak: anything else (saves, firmware, msu1/...) is a file inside the folder
        .or_else(|| Self::pak_file(&self.super_famicom.location, name))
    }

    fn write(&mut self, id: PathId, name: &str, data: &[u8]) {
        let location = match id {
            PathId::SuperFamicom => self.super_famicom.location.clone(),
            PathId::GameBoy => match &self.game_boy {
                Some(s) if name == "save.ram" => {
                    let path = self.save_path(&s.location, ".sav");
                    if let Err(e) = fs::write(&path, data) {
                        eprintln!("failed to write {}: {}", path.display(), e);
                    }
                    return;
                }
                _ => return,
            },
            PathId::SufamiTurboA => match &self.sufami_turbo_a {
                Some(s) => s.location.clone(),
                None => return,
            },
            PathId::SufamiTurboB => match &self.sufami_turbo_b {
                Some(s) => s.location.clone(),
                None => return,
            },
            _ => return,
        };
        if id == PathId::SuperFamicom && self.super_famicom.pak && name.ends_with(".data.ram") {
            let path = PathBuf::from(&location).join(name);
            if let Err(e) = fs::write(&path, data) {
                eprintln!("failed to write {}: {}", path.display(), e);
            }
            return;
        }
        let suffix = match name {
            "save.ram" | "arm6.data.ram" | "hg51bs169.data.ram" | "upd7725.data.ram" | "upd96050.data.ram" => ".srm",
            "download.ram" => ".psr",
            "time.rtc" => ".rtc",
            _ => return,
        };
        let path = self.save_path(&location, suffix);
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Err(e) = fs::write(&path, data) {
            eprintln!("failed to write {}: {}", path.display(), e);
        }
    }

    fn open_stream(&mut self, id: PathId, name: &str) -> Option<Box<dyn VFile>> {
        if id != PathId::SuperFamicom {
            return None;
        }
        if self.super_famicom.pak {
            let p = PathBuf::from(&self.super_famicom.location).join(name);
            return FsFile::open(&p).map(|f| Box::new(f) as Box<dyn VFile>);
        }
        let base = self.msu_base();
        let path = if name == "msu1/data.rom" {
            base.with_extension("msu")
        } else if let Some(track) = name.strip_prefix("msu1/track") {
            // "msu1/track-N.pcm" -> "<rom>-N.pcm"
            PathBuf::from(format!("{}{}", base.display(), track))
        } else {
            return None;
        };
        FsFile::open(&path).map(|f| Box::new(f) as Box<dyn VFile>)
    }
}

/// Program::applyPatchIPS / applyPatchBPS: look for "<rom>.bps" / "<rom>.ips" next to the ROM.
/// BPS is tried after IPS, like bsnes (only if IPS did not apply).
static PATCHES_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// Settings > Paths > Patches (bsnes `path("Patches", location, ".ips")`): None = next to the game.
pub fn set_patches_dir(dir: Option<PathBuf>) {
    *PATCHES_DIR.lock().unwrap() = dir;
}

pub fn apply_patches(location: &str, rom: &mut Vec<u8>) -> bool {
    let override_dir = PATCHES_DIR.lock().unwrap().clone();
    let (ips, bps) = if location.ends_with('/') {
        (PathBuf::from(location).join("patch.ips"), PathBuf::from(location).join("patch.bps"))
    } else if let Some(dir) = override_dir {
        let stem = PathBuf::from(location).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        (dir.join(format!("{}.ips", stem)), dir.join(format!("{}.bps", stem)))
    } else {
        (PathBuf::from(location).with_extension("ips"), PathBuf::from(location).with_extension("bps"))
    };
    if let Ok(patch) = fs::read(ips) {
        if crate::patch::apply_ips(rom, &patch, false) {
            eprintln!("applied IPS patch");
            return true;
        }
    }
    if let Ok(patch) = fs::read(bps) {
        match crate::patch::apply_bps(rom, &patch) {
            Ok(out) => {
                *rom = out;
                eprintln!("applied BPS patch");
                return true;
            }
            Err(e) => eprintln!("{}\nPlease ensure you are using the correct (headerless) ROM for this patch.", e),
        }
    }
    false
}

pub const BS_MEMORY_DATABASE: &str = include_str!("../resources/bs-memory.bml");
pub const SUFAMI_TURBO_DATABASE: &str = include_str!("../resources/sufami-turbo.bml");

fn database_manifest(database: &str, sha256: &str) -> Option<String> {
    let db = bml::unserialize(database);
    let game = db.get(&format!("game(sha256={})", sha256))?;
    let mut root = bml::Node::default();
    root.children.push(game.clone());
    Some(root.serialize())
}

/// Port of target-bsnes `Program::loadBSMemory` for a ROM file image.
pub fn load_bs_memory(location: &str, mut rom: Vec<u8>) -> Option<GameSlot> {
    if rom.len() < 0x8000 {
        return None;
    }
    let patched = apply_patches(location, &mut rom);
    let sha256 = heuristics::sha256_hex(&rom);
    let side = fs::read_to_string(PathBuf::from(location).with_extension("bml")).unwrap_or_default();
    let (manifest, verified) = match database_manifest(BS_MEMORY_DATABASE, &sha256) {
        Some(m) => (m, true),
        None if !side.is_empty() => (side, false),
        None => (heuristics::bs_memory_manifest(&rom, location), false),
    };
    Some(GameSlot { location: location.to_string(), manifest, verified, patched, program: rom, ..Default::default() })
}

/// Port of target-bsnes `Program::loadSufamiTurboA/B` for a ROM file image.
pub fn load_sufami_turbo(location: &str, mut rom: Vec<u8>) -> Option<GameSlot> {
    if rom.len() < 0x20000 {
        return None;
    }
    let patched = apply_patches(location, &mut rom);
    let sha256 = heuristics::sha256_hex(&rom);
    let side = fs::read_to_string(PathBuf::from(location).with_extension("bml")).unwrap_or_default();
    let (manifest, verified) = match database_manifest(SUFAMI_TURBO_DATABASE, &sha256) {
        Some(m) => (m, true),
        None if !side.is_empty() => (side, false),
        None => (heuristics::sufami_turbo_manifest(&rom, location), false),
    };
    Some(GameSlot { location: location.to_string(), manifest, verified, patched, program: rom, ..Default::default() })
}
