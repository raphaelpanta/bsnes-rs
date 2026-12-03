//! Cheat codes. Port of bsnes `emulator/cheat.hpp`, `Interface::cheats` and
//! target-bsnes `CheatEditor::decodeSNES` (Game Genie / Pro Action Replay).

use crate::system::System;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Code {
    pub address: u32,
    pub data: u8,
    pub compare: Option<u8>,
    pub enable: bool,
    pub restore: u8,
}

/// Decode a Game Genie ("dd62-6dad"), Pro Action Replay ("7e0dbf63") or
/// higan ("7e0dbf=63", "addr=cmp?data") code into bsnes "address=data" form.
pub fn decode_snes(code: &str) -> Option<String> {
    let code = code.trim().to_lowercase();
    let is_hex = |s: &str| s.chars().all(|c| c.is_ascii_hexdigit());
    //Game Genie
    if code.len() == 9 && code.as_bytes()[4] == b'-' {
        let s: String = format!("{}{}", &code[0..4], &code[5..9]);
        if !is_hex(&s) {
            return None;
        }
        let from = "df4709156bc8a23e";
        let to = "0123456789abcdef";
        let t: String = s.chars().map(|c| to.as_bytes()[from.find(c).unwrap()] as char).collect();
        let r = u32::from_str_radix(&t, 16).ok()?;
        let b = |m: u32, s: u32| ((r & m != 0) as u32) << s;
        let address = b(0x002000, 23) | b(0x001000, 22) | b(0x000800, 21) | b(0x000400, 20)
            | b(0x000020, 19) | b(0x000010, 18) | b(0x000008, 17) | b(0x000004, 16)
            | b(0x800000, 15) | b(0x400000, 14) | b(0x200000, 13) | b(0x100000, 12)
            | b(0x000002, 11) | b(0x000001, 10) | b(0x008000, 9) | b(0x004000, 8)
            | b(0x080000, 7) | b(0x040000, 6) | b(0x020000, 5) | b(0x010000, 4)
            | b(0x000200, 3) | b(0x000100, 2) | b(0x000080, 1) | b(0x000040, 0);
        let data = r >> 24;
        return Some(format!("{:06x}={:02x}", address, data));
    }
    //Pro Action Replay
    if code.len() == 8 && is_hex(&code) {
        let r = u32::from_str_radix(&code, 16).ok()?;
        return Some(format!("{:06x}={:02x}", r >> 8, r & 0xff));
    }
    //higan: address=data
    if code.len() == 9 && code.as_bytes()[6] == b'=' && is_hex(&code[0..6]) && is_hex(&code[7..9]) {
        return Some(code);
    }
    //higan: address=compare?data
    if code.len() == 12 && code.as_bytes()[6] == b'=' && code.as_bytes()[9] == b'?' && is_hex(&code[0..6]) && is_hex(&code[7..9]) && is_hex(&code[10..12]) {
        return Some(code);
    }
    None
}

/// Cheat::assign: parse "addr=data" / "addr=compare?data" entries, '+'-separated.
pub fn parse(list: &[String]) -> Vec<Code> {
    let mut codes = Vec::new();
    for entry in list {
        for code in entry.split('+') {
            let part: Vec<&str> = code.split(['=', '?']).collect();
            let hex = |s: &str| u32::from_str_radix(s.trim(), 16).unwrap_or(0);
            match part.len() {
                2 => codes.push(Code { address: hex(part[0]) & 0xffffff, data: hex(part[1]) as u8, compare: None, enable: false, restore: 0 }),
                3 => codes.push(Code { address: hex(part[0]) & 0xffffff, data: hex(part[2]) as u8, compare: Some(hex(part[1]) as u8), enable: false, restore: 0 }),
                _ => {}
            }
        }
    }
    codes
}

impl System {
    /// Interface::cheats: replace the active cheat list (codes in decoded "addr=data" form).
    pub fn set_cheats(&mut self, list: &[String]) {
        //make all ROM data writable temporarily
        self.global_write_enable = true;
        let old = std::mem::take(&mut self.cheats);
        let mut new = parse(list);
        let same = |a: &Code, b: &Code| a.address == b.address && a.data == b.data && a.compare == b.compare;

        //remove old cheats that are no longer present
        for o in &old {
            if !new.iter().any(|n| same(n, o)) && o.enable {
                self.bus_write(o.address, o.restore);
            }
        }
        //create new cheats
        for n in new.iter_mut() {
            if let Some(o) = old.iter().find(|o| same(n, o)) {
                n.enable = o.enable;
                n.restore = o.restore;
                continue;
            }
            n.restore = self.bus_read(n.address, 0);
            if n.compare.is_none() || n.compare == Some(n.restore) {
                n.enable = true;
                self.bus_write(n.address, n.data);
            } else {
                n.enable = false;
            }
        }
        self.cheats = new;
        //restore ROM write protection
        self.global_write_enable = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn decode() {
        assert_eq!(decode_snes("7E0DBF63").as_deref(), Some("7e0dbf=63"));
        assert_eq!(decode_snes("7e0dbf=63").as_deref(), Some("7e0dbf=63"));
        assert!(decode_snes("zzzz-zzzz").is_none());
        // Game Genie round trip sanity: decodes to a 24-bit address
        assert!(decode_snes("dd62-6dad").is_some());
    }
}
