//! Cartridge loading and base memory. Port of bsnes `sfc/cartridge/*` and `emulator/game.hpp`.

pub mod load;

use crate::bml::{self, Node};
use crate::handler::Handler;
use crate::platform::{PathId, Platform};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Region {
    Ntsc,
    Pal,
}

/// Port of `Emulator::Game::Memory`.
#[derive(Clone, Debug, Default)]
pub struct GameMemory {
    pub ty: String,
    pub size: u64,
    pub content: String,
    pub manufacturer: String,
    pub architecture: String,
    pub identifier: String,
    pub non_volatile: bool,
}

impl GameMemory {
    pub fn from_node(node: &Node) -> GameMemory {
        GameMemory {
            ty: node.at("type"),
            size: node.nat("size"),
            content: node.at("content"),
            manufacturer: node.at("manufacturer"),
            architecture: node.at("architecture"),
            identifier: node.at("identifier"),
            non_volatile: node.get("volatile").is_none(),
        }
    }

    pub fn name(&self) -> String {
        if !self.architecture.is_empty() {
            format!("{}.{}.{}", self.architecture, self.content, self.ty).to_lowercase()
        } else {
            format!("{}.{}", self.content, self.ty).to_lowercase()
        }
    }
}

/// Port of `Emulator::Game`.
#[derive(Clone, Debug, Default)]
pub struct Game {
    pub document: Node,
    pub sha256: String,
    pub label: String,
    pub name: String,
    pub title: String,
    pub region: String,
    pub revision: String,
    pub board: String,
    pub memory_list: Vec<GameMemory>,
    pub oscillator_list: Vec<u64>,
}

impl Game {
    pub fn load(text: &str) -> Game {
        let document = bml::unserialize(text);
        let mut g = Game {
            sha256: document.at("game/sha256"),
            label: document.at("game/label"),
            name: document.at("game/name"),
            title: document.at("game/title"),
            region: document.at("game/region"),
            revision: document.at("game/revision"),
            board: document.at("game/board"),
            ..Default::default()
        };
        for node in document.find("game/board/memory") {
            g.memory_list.push(GameMemory::from_node(node));
        }
        for node in document.find("game/board/oscillator") {
            g.oscillator_list.push(node.nat("frequency"));
        }
        g.document = document;
        g
    }

    /// Find the game memory description matching the board node's attributes.
    pub fn memory(&self, node: Option<&Node>) -> Option<GameMemory> {
        let node = node?;
        let ty = node.at("type");
        let size = node.nat("size");
        let content = node.at("content");
        let manufacturer = node.at("manufacturer");
        let architecture = node.at("architecture");
        let identifier = node.at("identifier");
        for m in &self.memory_list {
            if !ty.is_empty() && ty != m.ty {
                continue;
            }
            if size != 0 && size != m.size {
                continue;
            }
            if !content.is_empty() && content != m.content {
                continue;
            }
            if !manufacturer.is_empty() && manufacturer != m.manufacturer {
                continue;
            }
            if !architecture.is_empty() && architecture != m.architecture {
                continue;
            }
            if !identifier.is_empty() && identifier != m.identifier {
                continue;
            }
            return Some(m.clone());
        }
        None
    }

    pub fn oscillator(&self) -> Option<u64> {
        self.oscillator_list.first().copied()
    }
}

#[derive(Clone, Copy, Default, Debug)]
pub struct Has {
    pub icd: bool,
    pub mcc: bool,
    pub dip: bool,
    pub event: bool,
    pub sa1: bool,
    pub superfx: bool,
    pub armdsp: bool,
    pub hitachidsp: bool,
    pub necdsp: bool,
    pub epsonrtc: bool,
    pub sharprtc: bool,
    pub spc7110: bool,
    pub sdd1: bool,
    pub obc1: bool,
    pub msu1: bool,
    pub cx4: bool,
    pub dsp1: bool,
    pub dsp2: bool,
    pub dsp4: bool,
    pub st0010: bool,
    pub game_boy_slot: bool,
    pub bs_memory_slot: bool,
    pub sufami_turbo_slot_a: bool,
    pub sufami_turbo_slot_b: bool,
}

/// A bus mapping requested by the cartridge board (applied at power-on).
#[derive(Clone, Debug)]
pub struct CartMap {
    pub handler: Handler,
    pub address: String,
    pub size: u32,
    pub base: u32,
    pub mask: u32,
}

pub struct Cartridge {
    pub game: Game,
    pub board: Node,
    pub region: Region,
    pub has: Has,
    pub rom: Vec<u8>,
    pub ram: Vec<u8>,
    pub maps: Vec<CartMap>,
    pub sha256: String,
    pub slot_bs_memory: Game,
    pub slot_sufami_turbo_a: Game,
    pub slot_sufami_turbo_b: Game,
    pub chips: crate::coprocessor::Chips,
}

/// Allocate a memory block filled with 0xff (bsnes `Memory::allocate`).
pub fn allocate(size: usize) -> Vec<u8> {
    vec![0xff; size]
}

impl Cartridge {
    pub fn empty() -> Cartridge {
        Cartridge {
            game: Game::default(),
            board: Node::default(),
            region: Region::Ntsc,
            has: Has::default(),
            rom: Vec::new(),
            ram: Vec::new(),
            maps: Vec::new(),
            sha256: String::new(),
            slot_bs_memory: Game::default(),
            slot_sufami_turbo_a: Game::default(),
            slot_sufami_turbo_b: Game::default(),
            chips: crate::coprocessor::Chips::default(),
        }
    }

    pub fn header_title(&self) -> &str {
        &self.game.title
    }

    pub fn title(&self) -> String {
        let h = &self.has;
        if !self.slot_bs_memory.label.is_empty() {
            if h.mcc {
                return self.slot_bs_memory.label.clone();
            }
            return format!("{} + {}", self.game.label, self.slot_bs_memory.label);
        }
        let a = &self.slot_sufami_turbo_a.label;
        let b = &self.slot_sufami_turbo_b.label;
        if !a.is_empty() && !b.is_empty() {
            return format!("{} + {}", a, b);
        }
        if !a.is_empty() {
            return a.clone();
        }
        if !b.is_empty() {
            return b.clone();
        }
        if h.cx4 || h.dsp1 || h.dsp2 || h.dsp4 || h.st0010 {
            return format!("[HLE] {}", self.game.label);
        }
        self.game.label.clone()
    }

    pub fn manifest(&self) -> String {
        let mut s = self.game.document.serialize();
        s.push('\n');
        let mut root = Node::default();
        root.children.push(self.board.clone());
        s += &root.serialize();
        s
    }

    /// Port of `Cartridge::loadMemory`: allocate and (optionally) fill from the platform.
    pub fn load_memory(&self, platform: &mut dyn Platform, node: Option<&Node>, required: bool) -> Result<Vec<u8>, String> {
        self.load_memory_id(platform, PathId::SuperFamicom, node, required)
    }

    pub fn load_memory_id(&self, platform: &mut dyn Platform, id: PathId, node: Option<&Node>, required: bool) -> Result<Vec<u8>, String> {
        let Some(memory) = self.game.memory(node) else { return Ok(Vec::new()) };
        let mut ram = allocate(memory.size as usize);
        if memory.ty == "RAM" && !memory.non_volatile {
            return Ok(ram);
        }
        if memory.ty == "RTC" && !memory.non_volatile {
            return Ok(ram);
        }
        match platform.read(id, &memory.name()) {
            Some(data) => {
                let n = data.len().min(ram.len());
                ram[..n].copy_from_slice(&data[..n]);
            }
            None => {
                if required {
                    return Err(format!("missing required data: {}", memory.name()));
                }
            }
        }
        Ok(ram)
    }

    /// Port of `Cartridge::saveMemory`.
    pub fn save_memory(&self, platform: &mut dyn Platform, data: &[u8], node: Option<&Node>) {
        if let Some(memory) = self.game.memory(node) {
            if memory.ty == "RAM" && !memory.non_volatile {
                return;
            }
            if memory.ty == "RTC" && !memory.non_volatile {
                return;
            }
            platform.write(PathId::SuperFamicom, &memory.name(), data);
        }
    }

    /// Record a bus mapping from a board `map` node (bsnes `loadMap`).
    /// `memory_size` is Some(size) for memory-backed maps (bsnes `loadMap<T>(map, memory)`, where a
    /// missing size defaults to the memory's size), None for I/O handlers.
    pub fn add_map(&mut self, map: &Node, handler: Handler, memory_size: Option<usize>) {
        let address = map.at("address");
        let mut size = map.nat("size") as u32;
        let base = map.nat("base") as u32;
        let mask = map.nat("mask") as u32;
        if let Some(ms) = memory_size {
            if size == 0 {
                size = ms as u32;
            }
            if size == 0 {
                eprintln!("loadMap(): size=0");
                return;
            }
        }
        self.maps.push(CartMap { handler, address, size, base, mask });
    }

    pub fn add_map_raw(&mut self, handler: Handler, address: &str, size: u32, base: u32, mask: u32) {
        self.maps.push(CartMap { handler, address: address.to_string(), size, base, mask });
    }
}
