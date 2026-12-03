//! Port of bsnes `sfc/cartridge/load.cpp` and `save.cpp`.

use super::{Cartridge, Game, Region};
use crate::bml::{self, Node};
use crate::handler::Handler;
use crate::platform::{PathId, Platform};

pub const BOARDS: &str = include_str!("../../resources/boards.bml");

/// Port of `Cartridge::loadBoard`.
pub fn load_board(board_id: &str) -> Option<Node> {
    let mut board = board_id.to_string();
    for prefix in ["SNSP-", "MAXI-", "MJSC-", "EA-", "WEI-"] {
        if let Some(rest) = board.strip_prefix(prefix) {
            board = format!("SHVC-{}", rest);
            break;
        }
    }
    let document = bml::unserialize(BOARDS);
    for leaf in document.find("board") {
        let id = leaf.text();
        let mut matched = id == board;
        if !matched && bml::glob_match(&id, "*(*)*") {
            // "BSC-1A7M-(01,10)" style revisions
            let transformed: String = id.chars().map(|c| if c == '(' || c == ')' { '|' } else { c }).collect();
            let part: Vec<&str> = transformed.split('|').collect();
            let p0 = part.first().copied().unwrap_or("");
            let p1 = part.get(1).copied().unwrap_or("");
            let p2 = part.get(2).copied().unwrap_or("");
            for revision in p1.split(',') {
                if format!("{}{}{}", p0, revision, p2) == board {
                    matched = true;
                }
            }
        }
        if matched {
            return Some(leaf.clone());
        }
    }
    None
}

impl Cartridge {
    /// Port of `Cartridge::load`. `region_option` is "Auto", "NTSC" or "PAL".
    pub fn load(platform: &mut dyn Platform, region_option: &str, prefer_hle: bool) -> Result<Cartridge, String> {
        let mut cart = Cartridge::empty();
        let manifest = platform.read(PathId::SuperFamicom, "manifest.bml").ok_or("missing manifest.bml")?;
        cart.game = Game::load(&String::from_utf8_lossy(&manifest));
        let region = match region_option {
            "NTSC" => Some(Region::Ntsc),
            "PAL" => Some(Region::Pal),
            _ => None,
        };
        cart.load_cartridge(platform, region, prefer_hle)?;
        cart.sha256 = cart.compute_sha256();
        Ok(cart)
    }

    fn compute_sha256(&self) -> String {
        use sha2::{Digest, Sha256};
        let mut sha = Sha256::new();
        sha.update(&self.rom);
        self.chips.hash_roms(&mut sha);
        sha.finalize().iter().map(|b| format!("{:02x}", b)).collect()
    }

    /// Port of `Cartridge::loadCartridge`.
    fn load_cartridge(&mut self, platform: &mut dyn Platform, region: Option<Region>, prefer_hle: bool) -> Result<(), String> {
        let doc = self.game.document.clone();
        self.board = match doc.get("board") {
            Some(b) => b.clone(),
            None => load_board(&self.game.board).ok_or_else(|| format!("unknown board: {}", self.game.board))?,
        };

        self.region = match region {
            Some(r) => r,
            None => {
                let r = &self.game.region;
                let ntsc = ["BRA", "CAN", "HKG", "JPN", "KOR", "LTN", "ROC", "USA"].iter().any(|s| r.ends_with(s))
                    || r.starts_with("SHVC-")
                    || r == "NTSC";
                if ntsc {
                    Region::Ntsc
                } else {
                    Region::Pal
                }
            }
        };

        let board = self.board.clone();
        if let Some(node) = board.get("memory(type=ROM,content=Program)") {
            self.load_rom(platform, node)?;
        }
        if let Some(node) = board.get("memory(type=ROM,content=Expansion)") {
            self.load_rom(platform, node)?; //todo: handle this better
        }
        if let Some(node) = board.get("memory(type=RAM,content=Save)") {
            self.load_ram(platform, node)?;
        }
        crate::coprocessor::load_chips(self, platform, &board, prefer_hle)?;

        if platform.read(PathId::SuperFamicom, "msu1/data.rom").is_some() || platform.open_stream(PathId::SuperFamicom, "msu1/data.rom").is_some() {
            self.load_msu1();
        }
        Ok(())
    }

    //memory(type=ROM,content=Program)
    fn load_rom(&mut self, platform: &mut dyn Platform, node: &Node) -> Result<(), String> {
        self.rom = self.load_memory(platform, Some(node), true)?;
        let size = self.rom.len();
        for leaf in node.find("map") {
            self.add_map(leaf, Handler::Rom, Some(size));
        }
        Ok(())
    }

    //memory(type=RAM,content=Save)
    fn load_ram(&mut self, platform: &mut dyn Platform, node: &Node) -> Result<(), String> {
        self.ram = self.load_memory(platform, Some(node), false)?;
        let size = self.ram.len();
        for leaf in node.find("map") {
            self.add_map(leaf, Handler::Ram, Some(size));
        }
        Ok(())
    }

    fn load_msu1(&mut self) {
        self.has.msu1 = true;
        crate::coprocessor::misc::load_msu1(self);
        self.add_map_raw(Handler::Msu1, "00-3f,80-bf:2000-2007", 0, 0, 0);
    }

    /// Port of `Cartridge::save` / `saveCartridge`.
    pub fn save(&mut self, platform: &mut dyn Platform) {
        let board = self.board.clone();
        if let Some(node) = board.get("memory(type=RAM,content=Save)") {
            let ram = std::mem::take(&mut self.ram);
            self.save_memory(platform, &ram, Some(node));
            self.ram = ram;
        }
        crate::coprocessor::save_chips(self, platform, &board);
    }
}
