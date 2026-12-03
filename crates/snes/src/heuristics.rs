//! ROM header heuristics. Port of bsnes `heuristics/*`.

use sha2::{Digest, Sha256};

pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    digest.iter().map(|b| format!("{:02x}", b)).collect()
}

#[derive(Default)]
struct MemoryText<'a> {
    ty: &'a str,
    size: usize,
    content: &'a str,
    manufacturer: &'a str,
    architecture: &'a str,
    identifier: &'a str,
    volatile: bool,
}

impl MemoryText<'_> {
    fn text(&self) -> String {
        let mut o = String::new();
        o += "    memory\n";
        o += &format!("      type: {}\n", self.ty);
        o += &format!("      size: 0x{:x}\n", self.size);
        o += &format!("      content: {}\n", self.content);
        if !self.manufacturer.is_empty() {
            o += &format!("      manufacturer: {}\n", self.manufacturer);
        }
        if !self.architecture.is_empty() {
            o += &format!("      architecture: {}\n", self.architecture);
        }
        if !self.identifier.is_empty() {
            o += &format!("      identifier: {}\n", self.identifier);
        }
        if self.volatile {
            o += "      volatile\n";
        }
        o
    }
}

fn mem(ty: &str, size: usize, content: &str) -> String {
    MemoryText { ty, size, content, ..Default::default() }.text()
}

fn mem_chip(ty: &str, size: usize, content: &str, manufacturer: &str, architecture: &str, identifier: &str, volatile: bool) -> String {
    MemoryText { ty, size, content, manufacturer, architecture, identifier, volatile }.text()
}

fn oscillator(frequency: u32) -> String {
    format!("    oscillator\n      frequency: {}\n", frequency)
}

pub struct SuperFamicom<'a> {
    data: &'a [u8],
    location: String,
    header_address: usize,
}

/// Strip a 512-byte copier header if present.
pub fn strip_copier_header(data: &mut Vec<u8>) {
    if (data.len() & 0x7fff) == 512 {
        data.drain(0..512);
    }
}

impl<'a> SuperFamicom<'a> {
    /// `data` must already have any copier header removed.
    pub fn new(data: &'a [u8], location: &str) -> Self {
        let mut h = SuperFamicom { data, location: location.to_string(), header_address: 0 };
        if data.len() < 0x8000 {
            return h;
        }
        let lorom = h.score_header(0x7fb0);
        let hirom = h.score_header(0xffb0);
        let mut exlorom = h.score_header(0x407fb0);
        let mut exhirom = h.score_header(0x40ffb0);
        if exlorom > 0 {
            exlorom += 4;
        }
        if exhirom > 0 {
            exhirom += 4;
        }
        h.header_address = if lorom >= hirom && lorom >= exlorom && lorom >= exhirom {
            0x7fb0
        } else if hirom >= exlorom && hirom >= exhirom {
            0xffb0
        } else if exlorom >= exhirom {
            0x407fb0
        } else {
            0x40ffb0
        };
        h
    }

    pub fn valid(&self) -> bool {
        self.header_address != 0
    }

    fn size(&self) -> usize {
        self.data.len()
    }

    fn d(&self, offset: usize) -> u8 {
        self.data.get(self.header_address + offset).copied().unwrap_or(0)
    }

    pub fn manifest(&self) -> String {
        if !self.valid() {
            return String::new();
        }
        let prefix = location_prefix(&self.location);
        let mut output = String::new();
        output += "game\n";
        output += &format!("  sha256:   {}\n", sha256_hex(self.data));
        output += &format!("  label:    {}\n", prefix);
        output += &format!("  name:     {}\n", prefix);
        output += &format!("  title:    {}\n", self.title());
        output += &format!("  region:   {}\n", self.region());
        output += &format!("  revision: {}\n", self.revision());
        output += &format!("  board:    {}\n", self.board());

        let board_full = self.board();
        let board_trim = board_full.strip_suffix("#A").unwrap_or(&board_full).to_string();
        let board: Vec<&str> = board_trim.split('-').collect();
        let b0 = board.first().copied().unwrap_or("");
        let b1 = board.get(1).copied().unwrap_or("");
        let right = board.last().copied().unwrap_or("");

        let size = self.rom_size();
        if size > 0 {
            if b0 == "SPC7110" && size > 0x100000 {
                output += &mem("ROM", 0x100000, "Program");
                output += &mem("ROM", size - 0x100000, "Data");
            } else if b0 == "EXSPC7110" && size == 0x700000 {
                output += &mem("ROM", 0x100000, "Program");
                output += &mem("ROM", 0x500000, "Data");
                output += &mem("ROM", 0x100000, "Expansion");
            } else {
                output += &mem("ROM", size, "Program");
            }
        }

        let ram = self.ram_size();
        if ram > 0 {
            output += &mem("RAM", ram, "Save");
        }
        let exram = self.expansion_ram_size();
        if exram > 0 {
            output += &mem("RAM", exram, "Save");
        }

        if b0 == "ARM" {
            let id = self.firmware_arm();
            output += &mem_chip("ROM", 0x20000, "Program", "SETA", "ARM6", id, false);
            output += &mem_chip("ROM", 0x8000, "Data", "SETA", "ARM6", id, false);
            output += &mem_chip("RAM", 0x4000, "Data", "SETA", "ARM6", id, true);
            output += &oscillator(21_440_000);
        } else if b0 == "BS" && b1 == "MCC" {
            output += &mem("RAM", 0x80000, "Download");
        } else if b0 == "EXNEC" {
            let id = self.firmware_exnec();
            output += &mem_chip("ROM", 0xc000, "Program", "NEC", "uPD96050", id, false);
            output += &mem_chip("ROM", 0x1000, "Data", "NEC", "uPD96050", id, false);
            output += &mem_chip("RAM", 0x1000, "Data", "NEC", "uPD96050", id, false);
            output += &oscillator(if id == "ST010" { 11_000_000 } else { 15_000_000 });
        } else if b0 == "GB" {
            let id = self.firmware_gb();
            output += &mem_chip("ROM", 0x100, "Boot", "Nintendo", "LR35902", id, false);
            if id == "SGB2" {
                output += &oscillator(20_971_520);
            }
        } else if b0 == "GSU" {
            output += &oscillator(21_440_000);
        } else if b0 == "HITACHI" {
            let id = self.firmware_hitachi();
            output += &mem_chip("ROM", 0xc00, "Data", "Hitachi", "HG51BS169", id, false);
            output += &mem_chip("RAM", 0xc00, "Data", "Hitachi", "HG51BS169", id, true);
            output += &oscillator(20_000_000);
        } else if b0 == "NEC" {
            let id = self.firmware_nec();
            output += &mem_chip("ROM", 0x1800, "Program", "NEC", "uPD7725", id, false);
            output += &mem_chip("ROM", 0x800, "Data", "NEC", "uPD7725", id, false);
            output += &mem_chip("RAM", 0x200, "Data", "NEC", "uPD7725", id, true);
            output += &oscillator(7_600_000);
        } else if b0 == "SA1" || b1 == "SA1" {
            output += &MemoryText { ty: "RAM", size: 0x800, content: "Internal", volatile: true, ..Default::default() }.text();
        }

        if right == "EPSONRTC" {
            output += &mem_chip("RTC", 0x10, "Time", "Epson", "", "", false);
        } else if right == "SHARPRTC" {
            output += &mem_chip("RTC", 0x10, "Time", "Sharp", "", "", false);
        }

        output
    }

    pub fn region(&self) -> String {
        //Unlicensed software often changes the standard region code; bsnes returns the video region.
        self.video_region().to_string()
    }

    pub fn video_region(&self) -> &'static str {
        match self.d(0x29) {
            0x00 | 0x01 | 0x0b | 0x0d | 0x0f | 0x10 => "NTSC",
            _ => "PAL",
        }
    }

    fn code_valid(&self) -> bool {
        let valid = |n: u8| n.is_ascii_digit() || n.is_ascii_uppercase();
        self.d(0x2a) == 0x33 && valid(self.d(0x02)) && valid(self.d(0x03)) && valid(self.d(0x04)) && valid(self.d(0x05))
    }

    pub fn revision(&self) -> String {
        let f = self.d(0x2b);
        if self.code_valid() {
            let code: String = [self.d(0x02), self.d(0x03), self.d(0x04), self.d(0x05)].iter().map(|&c| c as char).collect();
            let prefix = match self.d(0x05) {
                b'B' | b'E' | b'N' => Some("SNS-"),
                b'C' | b'K' => Some("SNSN-"),
                b'D' | b'F' | b'H' | b'I' | b'P' | b'S' | b'U' | b'X' => Some("SNSP-"),
                b'J' => Some("SHVC-"),
                _ => None,
            };
            if let Some(p) = prefix {
                return format!("{}{}-{}", p, code, f);
            }
        }
        format!("1.{}", f)
    }

    //format: [slot]-[coprocessor]-[mapper]-[ram]-[rtc]
    pub fn board(&self) -> String {
        let mut board = String::new();
        let map_mode = self.d(0x25);
        let type_lo = self.d(0x26) & 15;
        let type_hi = self.d(0x26) >> 4;
        let sub_type = self.d(0x0f);

        let mut mode = match map_mode {
            0x20 | 0x30 => "LOROM-",
            0x21 | 0x31 => "HIROM-",
            0x22 | 0x32 => "SDD1-",
            0x23 | 0x33 => "SA1-",
            0x25 | 0x35 => "EXHIROM-",
            0x2a | 0x3a => "SPC7110-",
            _ => "",
        };
        if mode.is_empty() {
            mode = match self.header_address {
                0x7fb0 => "LOROM-",
                0xffb0 => "HIROM-",
                0x407fb0 => "EXLOROM-",
                0x40ffb0 => "EXHIROM-",
                _ => "",
            };
        }

        if self.data.starts_with(b"BANDAI SFC-ADX") {
            board += "ST-";
            board += mode;
        }

        if self.title() == "YUYU NO QUIZ DE GO!GO" {
            mode = "LOROM-";
        }
        if mode == "LOROM-" && self.header_address == 0x407fb0 {
            mode = "EXLOROM-";
        }

        let mut epson_rtc = false;
        let mut sharp_rtc = false;
        let serial = self.serial();

        if serial == "ZBSJ" {
            board += "BS-MCC-";
        } else if serial == "042J" {
            board += "GB-";
            board += mode;
        } else if serial.len() == 4 && serial.starts_with('Z') && serial.ends_with('J') {
            board += "BS-";
            board += mode;
        } else if type_lo >= 0x3 {
            if type_hi == 0x0 {
                board += "NEC-";
                board += mode;
            }
            if type_hi == 0x1 {
                board += "GSU-";
            }
            if type_hi == 0x2 {
                board += "OBC1-";
                board += mode;
            }
            if type_hi == 0x3 {
                board += "SA1-";
            }
            if type_hi == 0x4 {
                board += "SDD1-";
            }
            if type_hi == 0x5 {
                board += mode;
                sharp_rtc = true;
            }
            if type_hi == 0xe && type_lo == 0x3 {
                board += "GB-";
                board += mode;
            }
            if type_hi == 0xf && type_lo == 0x5 && sub_type == 0x00 {
                board += "SPC7110-";
            }
            if type_hi == 0xf && type_lo == 0x9 && sub_type == 0x00 {
                board += "SPC7110-";
                epson_rtc = true;
            }
            if type_hi == 0xf && sub_type == 0x01 {
                board += "EXNEC-";
                board += mode;
            }
            if type_hi == 0xf && sub_type == 0x02 {
                board += "ARM-";
                board += mode;
            }
            if type_hi == 0xf && sub_type == 0x10 {
                board += "HITACHI-";
                board += mode;
            }
        }
        if board.is_empty() {
            board += mode;
        }

        if self.ram_size() > 0 || self.expansion_ram_size() > 0 {
            board += "RAM-";
        }
        if epson_rtc {
            board += "EPSONRTC-";
        }
        if sharp_rtc {
            board += "SHARPRTC-";
        }

        if board.ends_with('-') {
            board.pop();
        }

        if board.starts_with("LOROM-RAM") && self.rom_size() <= 0x200000 {
            board += "#A";
        }
        if board.starts_with("NEC-LOROM-RAM") && self.rom_size() <= 0x100000 {
            board += "#A";
        }

        //Tengai Makyou Zero (fan translation)
        if board.starts_with("SPC7110-") && self.data.len() == 0x700000 {
            board.insert_str(0, "EX");
        }

        board
    }

    pub fn title(&self) -> String {
        let mut label = String::new();
        let mut n = 0usize;
        while n < 0x15 {
            let x = self.d(0x10 + n);
            let y = if n == 0x14 { 0 } else { self.d(0x11 + n) };
            let dak = y == 0xde;
            let han = y == 0xdf;
            let s: &str = match x {
                0x00 | 0xff => "",
                0x20..=0x7e => {
                    label.push(x as char);
                    ""
                }
                0xa1 => "。", 0xa2 => "「", 0xa3 => "」", 0xa4 => "、", 0xa5 => "・", 0xa6 => "ヲ",
                0xa7 => "ァ", 0xa8 => "ィ", 0xa9 => "ゥ", 0xaa => "ェ", 0xab => "ォ", 0xac => "ャ",
                0xad => "ュ", 0xae => "ョ", 0xaf => "ッ", 0xb0 => "ー",
                0xb1 => "ア", 0xb2 => "イ", 0xb3 => if dak { "ヴ" } else { "ウ" }, 0xb4 => "エ", 0xb5 => "オ",
                0xb6 => if dak { "ガ" } else { "カ" },
                0xb7 => if dak { "ギ" } else { "キ" },
                0xb8 => if dak { "グ" } else { "ク" },
                0xb9 => if dak { "ゲ" } else { "ケ" },
                0xba => if dak { "ゴ" } else { "コ" },
                0xbb => if dak { "ザ" } else { "サ" },
                0xbc => if dak { "ジ" } else { "シ" },
                0xbd => if dak { "ズ" } else { "ス" },
                0xbe => if dak { "ゼ" } else { "セ" },
                0xbf => if dak { "ゾ" } else { "ソ" },
                0xc0 => if dak { "ダ" } else { "タ" },
                0xc1 => if dak { "ヂ" } else { "チ" },
                0xc2 => if dak { "ヅ" } else { "ツ" },
                0xc3 => if dak { "デ" } else { "テ" },
                0xc4 => if dak { "ド" } else { "ト" },
                0xc5 => "ナ", 0xc6 => "ニ", 0xc7 => "ヌ", 0xc8 => "ネ", 0xc9 => "ノ",
                0xca => if han { "パ" } else if dak { "バ" } else { "ハ" },
                0xcb => if han { "ピ" } else if dak { "ビ" } else { "ヒ" },
                0xcc => if han { "プ" } else if dak { "ブ" } else { "フ" },
                0xcd => if han { "ペ" } else if dak { "ベ" } else { "ヘ" },
                0xce => if han { "ポ" } else if dak { "ボ" } else { "ホ" },
                0xcf => "マ", 0xd0 => "ミ", 0xd1 => "ム", 0xd2 => "メ", 0xd3 => "モ",
                0xd4 => "ヤ", 0xd5 => "ユ", 0xd6 => "ヨ",
                0xd7 => "ラ", 0xd8 => "リ", 0xd9 => "ル", 0xda => "レ", 0xdb => "ロ",
                0xdc => "ワ", 0xdd => "ン",
                0xde => "\u{ff9e}",
                0xdf => "\u{ff9f}",
                _ => "?",
            };
            label.push_str(s);
            //(han)dakuten skip
            if y == 0xde && x == 0xb3 {
                n += 1;
            }
            if y == 0xde && (0xb6..=0xc4).contains(&x) {
                n += 1;
            }
            if y == 0xde && (0xca..=0xce).contains(&x) {
                n += 1;
            }
            //note: bsnes has `y <= 0xce` here (a typo); preserved for identical behavior
            if y == 0xdf && x >= 0xca && y <= 0xce {
                n += 1;
            }
            n += 1;
        }
        label.trim().to_string()
    }

    pub fn serial(&self) -> String {
        if self.code_valid() {
            return [self.d(0x02), self.d(0x03), self.d(0x04), self.d(0x05)].iter().map(|&c| c as char).collect();
        }
        String::new()
    }

    pub fn rom_size(&self) -> usize {
        self.size() - self.firmware_rom_size()
    }

    pub fn program_rom_size(&self) -> usize {
        let b = self.board();
        if b.starts_with("SPC7110-") || b.starts_with("EXSPC7110-") {
            return 0x100000;
        }
        self.rom_size()
    }

    pub fn data_rom_size(&self) -> usize {
        let b = self.board();
        if b.starts_with("SPC7110-") {
            return self.rom_size() - 0x100000;
        }
        if b.starts_with("EXSPC7110-") {
            return 0x500000;
        }
        0
    }

    pub fn expansion_rom_size(&self) -> usize {
        if self.board().starts_with("EXSPC7110-") {
            return 0x100000;
        }
        0
    }

    pub fn firmware_rom_size(&self) -> usize {
        let type_lo = self.d(0x26) & 15;
        let type_hi = self.d(0x26) >> 4;
        let sub_type = self.d(0x0f);
        let size = self.size();

        if self.serial() == "042J" || (type_lo == 0x3 && type_hi == 0xe) {
            if (size & 0x7fff) == 0x100 {
                return 0x100;
            }
        }
        if type_lo >= 0x3 && type_hi == 0xf && sub_type == 0x10 && (size & 0x7fff) == 0xc00 {
            return 0xc00;
        }
        if type_lo >= 0x3 && type_hi == 0x0 && (size & 0x7fff) == 0x2000 {
            return 0x2000;
        }
        if type_lo >= 0x3 && type_hi == 0xf && sub_type == 0x01 && (size & 0xffff) == 0xd000 {
            return 0xd000;
        }
        if type_lo >= 0x3 && type_hi == 0xf && sub_type == 0x02 && (size & 0x3ffff) == 0x28000 {
            return 0x28000;
        }
        0
    }

    pub fn ram_size(&self) -> usize {
        let mut r = self.d(0x28) & 15;
        if r > 8 {
            r = 8;
        }
        if r > 0 {
            return 1024 << r;
        }
        0
    }

    pub fn expansion_ram_size(&self) -> usize {
        if self.d(0x2a) == 0x33 {
            let mut r = self.d(0x0d) & 15;
            if r > 8 {
                r = 8;
            }
            if r > 0 {
                return 1024 << r;
            }
        }
        if (self.d(0x26) >> 4) == 1 {
            //GSU: Starfox / Starwing lacks an extended header; but still has expansion RAM
            return 0x8000;
        }
        0
    }

    pub fn non_volatile(&self) -> bool {
        let lo = self.d(0x26) & 15;
        lo == 0x2 || lo == 0x5 || lo == 0x6
    }

    fn score_header(&self, address: usize) -> u32 {
        let data = self.data;
        let mut score: i32 = 0;
        if self.size() < address + 0x50 {
            return 0;
        }
        let map_mode = data[address + 0x25] & !0x10;
        let complement = u16::from_le_bytes([data[address + 0x2c], data[address + 0x2d]]);
        let checksum = u16::from_le_bytes([data[address + 0x2e], data[address + 0x2f]]);
        let reset_vector = u16::from_le_bytes([data[address + 0x4c], data[address + 0x4d]]);
        if reset_vector < 0x8000 {
            return 0;
        }
        let opcode = data[(address & !0x7fff) | (reset_vector as usize & 0x7fff)];

        if matches!(opcode, 0x78 | 0x18 | 0x38 | 0x9c | 0x4c | 0x5c) {
            score += 8;
        }
        if matches!(opcode, 0xc2 | 0xe2 | 0xad | 0xae | 0xac | 0xaf | 0xa9 | 0xa2 | 0xa0 | 0x20 | 0x22) {
            score += 4;
        }
        if matches!(opcode, 0x40 | 0x60 | 0x6b | 0xcd | 0xec | 0xcc) {
            score -= 4;
        }
        if matches!(opcode, 0x00 | 0x02 | 0xdb | 0x42 | 0xff) {
            score -= 8;
        }
        if checksum as u32 + complement as u32 == 0xffff {
            score += 4;
        }
        if address == 0x7fb0 && map_mode == 0x20 {
            score += 2;
        }
        if address == 0xffb0 && map_mode == 0x21 {
            score += 2;
        }
        score.max(0) as u32
    }

    fn firmware_arm(&self) -> &'static str {
        "ST018"
    }

    fn firmware_exnec(&self) -> &'static str {
        match self.title().as_str() {
            "EXHAUST HEAT2" | "F1 ROC II" => "ST010",
            "2DAN MORITA SHOUGI" => "ST011",
            _ => "ST010",
        }
    }

    fn firmware_gb(&self) -> &'static str {
        match self.title().as_str() {
            "Super GAMEBOY" => "SGB1",
            "Super GAMEBOY2" => "SGB2",
            _ => "SGB1",
        }
    }

    fn firmware_hitachi(&self) -> &'static str {
        "Cx4"
    }

    fn firmware_nec(&self) -> &'static str {
        match self.title().as_str() {
            "PILOTWINGS" => "DSP1",
            "DUNGEON MASTER" => "DSP2",
            "SDガンダムGX" => "DSP3",
            "PLANETS CHAMP TG3000" | "TOP GEAR 3000" => "DSP4",
            _ => "DSP1B",
        }
    }
}

/// nall Location::prefix: file name without directory and extension.
pub fn location_prefix(location: &str) -> String {
    let name = location.rsplit('/').next().unwrap_or(location);
    match name.rfind('.') {
        Some(p) if p > 0 => name[..p].to_string(),
        _ => name.to_string(),
    }
}

pub fn bs_memory_manifest(data: &[u8], location: &str) -> String {
    if data.len() < 0x8000 {
        return String::new();
    }
    let prefix = location_prefix(location);
    let mut o = String::new();
    o += "game\n";
    o += &format!("  sha256: {}\n", sha256_hex(data));
    o += &format!("  label:  {}\n", prefix);
    o += &format!("  name:   {}\n", prefix);
    o += "  board\n";
    o += &mem("Flash", data.len(), "Program");
    o
}

pub fn sufami_turbo_manifest(data: &[u8], location: &str) -> String {
    if data.len() < 0x20000 {
        return String::new();
    }
    let ram_size = data[0x37] as usize * 0x800;
    let prefix = location_prefix(location);
    let mut o = String::new();
    o += "game\n";
    o += &format!("  sha256: {}\n", sha256_hex(data));
    o += &format!("  label:  {}\n", prefix);
    o += &format!("  name:   {}\n", prefix);
    o += "  board\n";
    o += &mem("ROM", data.len(), "Program");
    if ram_size > 0 {
        o += &mem("RAM", ram_size, "Save");
    }
    o
}
