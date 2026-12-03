//! bsnes sa1/dma.cpp.

use crate::{Sa1, Sa1Host};

// DMA::SD
const SOURCE_ROM: u8 = 0;
const SOURCE_BWRAM: u8 = 1;
const SOURCE_IRAM: u8 = 2;
// DMA::DD
const DEST_IRAM: bool = false;
const DEST_BWRAM: bool = true;

impl Sa1 {
    /// Direct data transfer (`SA1::dmaNormal`).
    pub(crate) fn dma_normal<H: Sa1Host>(&mut self, host: &mut H) {
        // while(mmio.dtc--)
        loop {
            let dtc = self.mmio.dtc;
            self.mmio.dtc = dtc.wrapping_sub(1);
            if dtc == 0 {
                break;
            }

            let mut data = self.r.mdr;
            let source = self.mmio.dsa & 0xffffff;
            self.mmio.dsa = self.mmio.dsa.wrapping_add(1);
            let target = self.mmio.dda & 0xffffff;
            self.mmio.dda = self.mmio.dda.wrapping_add(1);

            let (sd, dd) = (self.mmio.sd, self.mmio.dd);

            if sd == SOURCE_ROM && dd == DEST_BWRAM {
                self.step();
                self.step();
                if self.bwram_conflict(host) {
                    self.step();
                }
                if self.bwram_conflict(host) {
                    self.step();
                }
                data = match self.y_read() { Some(v) => v, None => { let v = self.rom_read_sa1(host, source, data); self.y_log(v) } };
                if self.y_live() { self.bwram_write(target, data); }
            }

            if sd == SOURCE_ROM && dd == DEST_IRAM {
                self.step();
                if self.iram_conflict(host) || self.rom_conflict(host) {
                    self.step();
                }
                if self.iram_conflict(host) {
                    self.step();
                }
                data = match self.y_read() { Some(v) => v, None => { let v = self.rom_read_sa1(host, source, data); self.y_log(v) } };
                if self.y_live() { self.iram_write(target, data); }
            }

            if sd == SOURCE_BWRAM && dd == DEST_IRAM {
                self.step();
                self.step();
                if self.bwram_conflict(host) || self.iram_conflict(host) {
                    self.step();
                }
                if self.bwram_conflict(host) {
                    self.step();
                }
                data = match self.y_read() { Some(v) => v, None => { let v = self.bwram_read(source, data); self.y_log(v) } };
                if self.y_live() { self.iram_write(target, data); }
            }

            if sd == SOURCE_IRAM && dd == DEST_BWRAM {
                self.step();
                self.step();
                if self.bwram_conflict(host) || self.iram_conflict(host) {
                    self.step();
                }
                if self.bwram_conflict(host) {
                    self.step();
                }
                data = match self.y_read() { Some(v) => v, None => { let v = self.iram_read(source, data); self.y_log(v) } };
                if self.y_live() { self.bwram_write(target, data); }
            }
        }

        self.mmio.dma_irqfl = true;
        if self.mmio.dma_irqen {
            self.mmio.dma_irqcl = false;
        }
    }

    /// Type-1 character conversion (`SA1::dmaCC1`).
    pub(crate) fn dma_cc1<H: Sa1Host>(&mut self, host: &mut H) {
        self.bwram_dma = true;
        self.mmio.chdma_irqfl = true;
        if self.mmio.chdma_irqen {
            self.mmio.chdma_irqcl = false;
            if self.y_live() {
                host.set_cpu_irq(true);
            }
        }
    }

    /// Type-1 character conversion read (`SA1::dmaCC1Read`).
    ///
    /// `((byte & 6) << 3) + (byte & 1)` transforms a byte index (0-7) into a planar index:
    /// {0, 1, 16, 17, 32, 33, 48, 49}; works for 2bpp, 4bpp and 8bpp modes.
    pub(crate) fn dma_cc1_read(&mut self, addr: u32) -> u8 {
        let dmacb = self.mmio.dmacb as u32;
        let dmasize = self.mmio.dmasize as u32;
        // 16 bytes/char (2bpp); 32 bytes/char (4bpp); 64 bytes/char (8bpp)
        let charmask = (1u32 << (6 - dmacb)) - 1;

        if addr & charmask == 0 {
            // buffer next character to I-RAM
            let bpp = 2u32 << (2 - dmacb);
            let bpl = (8u32 << dmasize) >> dmacb;
            let bwmask = (self.bwram.len() as u32).wrapping_sub(1);
            let tile = (addr.wrapping_sub(self.mmio.dsa) & bwmask) >> (6 - dmacb);
            let ty = tile >> dmasize;
            let tx = tile & ((1 << dmasize) - 1);
            let mut bwaddr = self
                .mmio
                .dsa
                .wrapping_add(ty.wrapping_mul(8).wrapping_mul(bpl))
                .wrapping_add(tx.wrapping_mul(bpp));

            for y in 0..8u32 {
                let mut data: u64 = 0;
                for byte in 0..bpp {
                    data |= (self.bwram_read(bwaddr.wrapping_add(byte) & bwmask, 0) as u64) << (byte << 3);
                }
                bwaddr = bwaddr.wrapping_add(bpl);

                let mut out = [0u8; 8];
                for x in 0..8u32 {
                    let mut bit = |out: &mut u8| {
                        *out |= ((data & 1) as u8) << (7 - x);
                        data >>= 1;
                    };
                    bit(&mut out[0]);
                    bit(&mut out[1]);
                    if dmacb == 2 {
                        continue;
                    }
                    bit(&mut out[2]);
                    bit(&mut out[3]);
                    if dmacb == 1 {
                        continue;
                    }
                    bit(&mut out[4]);
                    bit(&mut out[5]);
                    bit(&mut out[6]);
                    bit(&mut out[7]);
                }

                for byte in 0..bpp {
                    let p = self
                        .mmio
                        .dda
                        .wrapping_add(y << 1)
                        .wrapping_add((byte & 6) << 3)
                        .wrapping_add(byte & 1);
                    self.iram_write(p & 0x07ff, out[byte as usize]);
                }
            }
        }

        self.iram_read(self.mmio.dda.wrapping_add(addr & charmask) & 0x07ff, 0)
    }

    /// Type-2 character conversion (`SA1::dmaCC2`).
    pub(crate) fn dma_cc2(&mut self) {
        // select register file index (0-7 or 8-15)
        let base = ((self.dma_line & 1) << 3) as usize;
        let brf: [u8; 8] = self.mmio.brf[base..base + 8].try_into().unwrap();
        let dmacb = self.mmio.dmacb as u32;
        let bpp = 2u32 << (2 - dmacb);
        let mut addr = self.mmio.dda & 0x07ff;
        addr &= !((1u32 << (7 - dmacb)) - 1);
        addr += (self.dma_line & 8) * bpp;
        addr += (self.dma_line & 7) * 2;

        for byte in 0..bpp {
            let mut output = 0u8;
            for bit in 0..8u32 {
                output |= ((brf[bit as usize] >> byte) & 1) << (7 - bit);
            }
            if self.y_live() {
                self.iram_write(addr + ((byte & 6) << 3) + (byte & 1), output);
            }
        }

        self.dma_line = (self.dma_line + 1) & 15;
    }
}
