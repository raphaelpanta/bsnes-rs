//! Address bus mapping. Port of bsnes `sfc/memory/memory.cpp` (`Bus`).
//!
//! bsnes keeps two 16M-entry tables (handler id + precomputed target offset).
//! Here the 24-bit address space is split in 64K pages of 256 bytes. A page that is
//! fully owned by one mapping stores that mapping's id directly (and, when the mapping
//! is page-linear, a precomputed target base so the hot path is a table lookup + add).
//! Pages shared by several mappings fall back to a per-byte id table. The results are
//! identical to bsnes's per-address tables.

use crate::handler::Handler;

#[derive(Clone, Debug)]
pub struct Mapping {
    pub handler: Handler,
    pub size: u32,
    pub base: u32,
    pub mask: u32,
}

const FINE: u16 = 0x8000;
const NO_TARGET: u32 = u32::MAX;

#[derive(Clone)]
pub struct Bus {
    /// per page: mapping id (0 = unmapped) or FINE|index into `fine`
    page: Vec<u16>,
    /// per page: precomputed target for byte 0 of the page, or NO_TARGET (slow path)
    page_target: Vec<u32>,
    fine: Vec<[u8; 256]>,
    pub maps: Vec<Mapping>,
}

impl Default for Bus {
    fn default() -> Self {
        Self::new()
    }
}

#[inline(always)]
pub fn mirror(mut addr: u32, mut size: u32) -> u32 {
    if size == 0 {
        return 0;
    }
    let mut base = 0;
    let mut mask: u32 = 1 << 23;
    while addr >= size {
        while addr & mask == 0 {
            mask >>= 1;
        }
        addr -= mask;
        if size > mask {
            size -= mask;
            base += mask;
        }
        mask >>= 1;
    }
    base + addr
}

#[inline(always)]
pub fn reduce(mut addr: u32, mut mask: u32) -> u32 {
    while mask != 0 {
        let bits = (mask & mask.wrapping_neg()) - 1;
        addr = ((addr >> 1) & !bits) | (addr & bits);
        mask = (mask & (mask - 1)) >> 1;
    }
    addr
}

/// Parse a bsnes address string such as "00-3f,80-bf:8000-ffff" into (bank range, addr range) pairs.
pub fn parse_address(addr: &str) -> Vec<((u32, u32), (u32, u32))> {
    let mut out = Vec::new();
    let (banks, addrs) = match addr.split_once(':') {
        Some(x) => x,
        None => return out,
    };
    let range = |s: &str| -> (u32, u32) {
        match s.split_once('-') {
            Some((a, b)) => (crate::bml::hex(a) as u32, crate::bml::hex(b) as u32),
            None => {
                let v = crate::bml::hex(s) as u32;
                (v, v)
            }
        }
    };
    for bank in banks.split(',') {
        for a in addrs.split(',') {
            out.push((range(bank), range(a)));
        }
    }
    out
}

impl Bus {
    pub fn new() -> Self {
        let mut b = Bus { page: Vec::new(), page_target: Vec::new(), fine: Vec::new(), maps: Vec::new() };
        b.reset();
        b
    }

    pub fn reset(&mut self) {
        self.page = vec![0; 0x10000];
        self.page_target = vec![0; 0x10000];
        self.fine.clear();
        self.maps.clear();
        // id 0 = unmapped
        self.maps.push(Mapping { handler: Handler::Unmapped, size: 0, base: 0, mask: 0 });
    }

    #[inline(always)]
    fn compute_target(m: &Mapping, addr: u32) -> u32 {
        let mut offset = reduce(addr, m.mask);
        if m.size != 0 {
            let base = mirror(m.base, m.size);
            offset = base + mirror(offset, m.size - base);
        }
        offset
    }

    /// Look up the handler and target offset for a 24-bit address.
    #[inline(always)]
    pub fn lookup(&self, addr: u32) -> (Handler, u32) {
        let addr = addr & 0xff_ffff;
        let p = (addr >> 8) as usize;
        let e = self.page[p];
        let id = if e & FINE != 0 { self.fine[(e & !FINE) as usize][(addr & 0xff) as usize] as usize } else { e as usize };
        let m = &self.maps[id];
        let t = self.page_target[p];
        if t != NO_TARGET && e & FINE == 0 {
            return (m.handler, t + (addr & 0xff));
        }
        (m.handler, Self::compute_target(m, addr))
    }

    /// Map a handler into an address range; returns the mapping id.
    pub fn map(&mut self, handler: Handler, address: &str, size: u32, base: u32, mask: u32) -> usize {
        let id = self.maps.len();
        assert!(id < 256, "SFC error: bus map exhausted");
        let m = Mapping { handler, size, base, mask };
        // page-linear iff the reduce mask leaves the low 8 bits intact and mirroring is 256-aligned
        let linear = {
            let b = if size != 0 { mirror(base, size) } else { 0 };
            (mask & 0xff) == 0 && (size == 0 || ((size - b) & 0xff == 0 && b & 0xff == 0))
        };
        self.maps.push(m.clone());

        for ((blo, bhi), (alo, ahi)) in parse_address(address) {
            for bank in blo..=bhi {
                let mut a = alo;
                while a <= ahi {
                    let full = bank << 16 | a;
                    let p = (full >> 8) as usize;
                    let page_lo = a & 0xff;
                    let page_end = (a | 0xff).min(ahi);
                    if page_lo == 0 && page_end == (a | 0xff) {
                        // whole page owned by this mapping
                        self.page[p] = id as u16;
                        self.page_target[p] = if linear { Self::compute_target(&m, full) } else { NO_TARGET };
                    } else {
                        // partial page: convert to fine table
                        let e = self.page[p];
                        let fi = if e & FINE != 0 {
                            (e & !FINE) as usize
                        } else {
                            self.fine.push([e as u8; 256]);
                            let fi = self.fine.len() - 1;
                            self.page[p] = FINE | fi as u16;
                            self.page_target[p] = NO_TARGET;
                            fi
                        };
                        for x in page_lo..=(page_end & 0xff) {
                            self.fine[fi][x as usize] = id as u8;
                        }
                    }
                    if page_end >= 0xffff {
                        break;
                    }
                    a = page_end + 1;
                }
            }
        }
        id
    }

    pub fn unmap(&mut self, address: &str) {
        for ((blo, bhi), (alo, ahi)) in parse_address(address) {
            for bank in blo..=bhi {
                for a in alo..=ahi {
                    let full = bank << 16 | a;
                    let p = (full >> 8) as usize;
                    let e = self.page[p];
                    let fi = if e & FINE != 0 {
                        (e & !FINE) as usize
                    } else {
                        self.fine.push([e as u8; 256]);
                        let fi = self.fine.len() - 1;
                        self.page[p] = FINE | fi as u16;
                        self.page_target[p] = NO_TARGET;
                        fi
                    };
                    self.fine[fi][(a & 0xff) as usize] = 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(mask: u32, size: u32, base: u32, addr: u32) -> u32 {
        let mut offset = reduce(addr, mask);
        let mut b = base;
        if size != 0 {
            b = mirror(b, size);
            offset = b + mirror(offset, size - b);
        }
        offset
    }

    #[test]
    fn lorom_targets() {
        let mut bus = Bus::new();
        bus.map(Handler::Rom, "00-7d,80-ff:8000-ffff", 0x180000, 0, 0x8000);
        for &addr in &[0x008000u32, 0x00ffff, 0x018000, 0x7d8123, 0x808000, 0xc01234 | 0x8000, 0x3fffff] {
            let (h, t) = bus.lookup(addr);
            assert_eq!(h, Handler::Rom);
            assert_eq!(t, reference(0x8000, 0x180000, 0, addr), "addr {:06x}", addr);
        }
        assert_eq!(bus.lookup(0x000000).0, Handler::Unmapped);
    }

    #[test]
    fn fine_pages() {
        let mut bus = Bus::new();
        bus.map(Handler::Rom, "00-3f:2000-20ff", 0, 0, 0);
        bus.map(Handler::Ram, "00-3f:2000-2007", 0, 0, 0);
        assert_eq!(bus.lookup(0x002003).0, Handler::Ram);
        assert_eq!(bus.lookup(0x002008).0, Handler::Rom);
        assert_eq!(bus.lookup(0x002008).1, 0x002008);
    }
}
