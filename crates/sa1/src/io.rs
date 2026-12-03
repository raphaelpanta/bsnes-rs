//! bsnes sa1/io.cpp.

use crate::{Sa1, Sa1Host};

impl Sa1 {
    /// `SA1::readIOCPU` (S-CPU side, $2200-$23ff).
    pub fn read_io_cpu<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) -> u8 {
        self.run(host); // cpu.synchronizeCoprocessors()

        let m = &self.mmio;
        match 0x2200 | address & 0x1ff {
            // (SFR) S-CPU flag read
            0x2300 => {
                (m.cpu_irqfl as u8) << 7
                    | (m.cpu_ivsw as u8) << 6
                    | (m.chdma_irqfl as u8) << 5
                    | (m.cpu_nvsw as u8) << 4
                    | m.cmeg
            }
            // (VC) version code register: does not actually exist on real hardware ...
            // always returns open bus
            _ => data,
        }
    }

    /// `SA1::readIOSA1` (SA-1 side).
    pub(crate) fn read_io_sa1<H: Sa1Host>(&mut self, host: &mut H, address: u32, _data: u8) -> u8 {
        // synchronizeCPU(): no-op

        match 0x2200 | address & 0x1ff {
            // (CFR) SA-1 flag read
            0x2301 => {
                let m = &self.mmio;
                (m.sa1_irqfl as u8) << 7
                    | (m.timer_irqfl as u8) << 6
                    | (m.dma_irqfl as u8) << 5
                    | (m.sa1_nmifl as u8) << 4
                    | m.smeg
            }
            // (HCR) hcounter read
            0x2302 => {
                // latch counters
                self.mmio.hcr = self.status.hcounter >> 2;
                self.mmio.vcr = self.status.vcounter;
                self.mmio.hcr as u8
            }
            0x2303 => (self.mmio.hcr >> 8) as u8,
            // (VCR) vcounter read
            0x2304 => self.mmio.vcr as u8,
            0x2305 => (self.mmio.vcr >> 8) as u8,
            // (MR) arithmetic result
            0x2306 => self.mmio.mr as u8,
            0x2307 => (self.mmio.mr >> 8) as u8,
            0x2308 => (self.mmio.mr >> 16) as u8,
            0x2309 => (self.mmio.mr >> 24) as u8,
            0x230a => (self.mmio.mr >> 32) as u8,
            // (OF) arithmetic overflow flag
            0x230b => (self.mmio.overflow as u8) << 7,
            // (VDPL) variable-length data read port low
            0x230c => {
                let data = self.read_vbr24(host) >> self.mmio.vbit;
                data as u8
            }
            // (VDPH) variable-length data read port high
            0x230d => {
                let data = self.read_vbr24(host) >> self.mmio.vbit;
                if self.mmio.hl {
                    // auto-increment mode
                    self.mmio.vbit += self.mmio.vb;
                    self.mmio.va = self.mmio.va.wrapping_add((self.mmio.vbit >> 3) as u32);
                    self.mmio.vbit &= 7;
                }
                (data >> 8) as u8
            }
            _ => 0xff,
        }
    }

    /// uint24 assembled from readVBR(va+0..2).
    fn read_vbr24<H: Sa1Host>(&mut self, host: &mut H) -> u32 {
        let va = self.mmio.va;
        let b0 = self.read_vbr(host, va, 0) as u32;
        let b1 = self.read_vbr(host, va.wrapping_add(1), 0) as u32;
        let b2 = self.read_vbr(host, va.wrapping_add(2), 0) as u32;
        b0 | b1 << 8 | b2 << 16
    }

    /// `SA1::writeIOCPU` (S-CPU side, $2200-$23ff).
    pub fn write_io_cpu<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) {
        self.run(host); // cpu.synchronizeCoprocessors()

        match 0x2200 | address & 0x1ff {
            // (CCNT) SA-1 control
            0x2200 => {
                if self.mmio.sa1_resb && data & 0x20 == 0 {
                    // reset SA-1 CPU (PC bank and data bank set to 0x00, clear STP status)
                    self.r.pc = self.mmio.crv as u32;
                    self.r.b = 0x00;
                    self.r.stp = false;
                    // todo: probably needs a SA-1 CPU reset
                    // reset r.s, r.e, r.wai ...

                    // reset io status
                    // todo: reset timing is unknown, CIWP is set to 0 at reset
                    self.mmio.ciwp = 0x00;
                }

                let m = &mut self.mmio;
                m.sa1_irq = data & 0x80 != 0;
                m.sa1_rdyb = data & 0x40 != 0;
                m.sa1_resb = data & 0x20 != 0;
                m.sa1_nmi = data & 0x10 != 0;
                m.smeg = data & 0x0f;

                if m.sa1_irq {
                    m.sa1_irqfl = true;
                    if m.sa1_irqen {
                        m.sa1_irqcl = false;
                    }
                }

                if m.sa1_nmi {
                    m.sa1_nmifl = true;
                    if m.sa1_nmien {
                        m.sa1_nmicl = false;
                    }
                }
            }

            // (SIE) S-CPU interrupt enable
            0x2201 => {
                if !self.mmio.cpu_irqen && data & 0x80 != 0 && self.mmio.cpu_irqfl {
                    self.mmio.cpu_irqcl = false;
                    if self.y_live() { host.set_cpu_irq(true); }
                }

                if !self.mmio.chdma_irqen && data & 0x20 != 0 && self.mmio.chdma_irqfl {
                    self.mmio.chdma_irqcl = false;
                    if self.y_live() { host.set_cpu_irq(true); }
                }

                self.mmio.cpu_irqen = data & 0x80 != 0;
                self.mmio.chdma_irqen = data & 0x20 != 0;
            }

            // (SIC) S-CPU interrupt clear
            0x2202 => {
                let m = &mut self.mmio;
                m.cpu_irqcl = data & 0x80 != 0;
                m.chdma_irqcl = data & 0x20 != 0;

                if m.cpu_irqcl {
                    m.cpu_irqfl = false;
                }
                if m.chdma_irqcl {
                    m.chdma_irqfl = false;
                }

                if !m.cpu_irqfl && !m.chdma_irqfl {
                    if self.y_live() { host.set_cpu_irq(false); }
                }
            }

            // (CRV) SA-1 reset vector
            0x2203 => self.mmio.crv = (self.mmio.crv & 0xff00) | data as u16,
            0x2204 => self.mmio.crv = (data as u16) << 8 | (self.mmio.crv & 0xff),

            // (CNV) SA-1 NMI vector
            0x2205 => self.mmio.cnv = (self.mmio.cnv & 0xff00) | data as u16,
            0x2206 => self.mmio.cnv = (data as u16) << 8 | (self.mmio.cnv & 0xff),

            // (CIV) SA-1 IRQ vector
            0x2207 => self.mmio.civ = (self.mmio.civ & 0xff00) | data as u16,
            0x2208 => self.mmio.civ = (data as u16) << 8 | (self.mmio.civ & 0xff),

            // (CXB) Super MMC bank C
            0x2220 => {
                self.mmio.cbmode = data & 0x80 != 0;
                self.mmio.cb = (data & 0x07) as u32;
            }
            // (DXB) Super MMC bank D
            0x2221 => {
                self.mmio.dbmode = data & 0x80 != 0;
                self.mmio.db = (data & 0x07) as u32;
            }
            // (EXB) Super MMC bank E
            0x2222 => {
                self.mmio.ebmode = data & 0x80 != 0;
                self.mmio.eb = (data & 0x07) as u32;
            }
            // (FXB) Super MMC bank F
            0x2223 => {
                self.mmio.fbmode = data & 0x80 != 0;
                self.mmio.fb = (data & 0x07) as u32;
            }

            // (BMAPS) S-CPU BW-RAM address mapping
            0x2224 => self.mmio.sbm = data & 0x1f,
            // (SWBE) S-CPU BW-RAM write enable
            0x2226 => self.mmio.swen = data & 0x80 != 0,
            // (BWPA) BW-RAM write-protected area
            0x2228 => self.mmio.bwp = data & 0x0f,
            // (SIWP) S-CPU I-RAM write protection
            0x2229 => self.mmio.siwp = data,

            0x2231..=0x2237 => self.write_io_shared(host, address, data),

            _ => {}
        }
    }

    /// `SA1::writeIOSA1` (SA-1 side).
    pub(crate) fn write_io_sa1<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) {
        // synchronizeCPU(): no-op

        match 0x2200 | address & 0x1ff {
            // (SCNT) S-CPU control
            0x2209 => {
                let m = &mut self.mmio;
                m.cpu_irq = data & 0x80 != 0;
                m.cpu_ivsw = data & 0x40 != 0;
                m.cpu_nvsw = data & 0x10 != 0;
                m.cmeg = data & 0x0f;

                if m.cpu_irq {
                    m.cpu_irqfl = true;
                    if m.cpu_irqen {
                        m.cpu_irqcl = false;
                        if self.y_live() { host.set_cpu_irq(true); }
                    }
                }
            }

            // (CIE) SA-1 interrupt enable
            0x220a => {
                let m = &mut self.mmio;
                if !m.sa1_irqen && data & 0x80 != 0 && m.sa1_irqfl {
                    m.sa1_irqcl = false;
                }
                if !m.timer_irqen && data & 0x40 != 0 && m.timer_irqfl {
                    m.timer_irqcl = false;
                }
                if !m.dma_irqen && data & 0x20 != 0 && m.dma_irqfl {
                    m.dma_irqcl = false;
                }
                if !m.sa1_nmien && data & 0x10 != 0 && m.sa1_nmifl {
                    m.sa1_nmicl = false;
                }

                m.sa1_irqen = data & 0x80 != 0;
                m.timer_irqen = data & 0x40 != 0;
                m.dma_irqen = data & 0x20 != 0;
                m.sa1_nmien = data & 0x10 != 0;
            }

            // (CIC) SA-1 interrupt clear
            0x220b => {
                let m = &mut self.mmio;
                m.sa1_irqcl = data & 0x80 != 0;
                m.timer_irqcl = data & 0x40 != 0;
                m.dma_irqcl = data & 0x20 != 0;
                m.sa1_nmicl = data & 0x10 != 0;

                if m.sa1_irqcl {
                    m.sa1_irqfl = false;
                }
                if m.timer_irqcl {
                    m.timer_irqfl = false;
                }
                if m.dma_irqcl {
                    m.dma_irqfl = false;
                }
                if m.sa1_nmicl {
                    m.sa1_nmifl = false;
                }
            }

            // (SNV) S-CPU NMI vector
            0x220c => self.mmio.snv = (self.mmio.snv & 0xff00) | data as u16,
            0x220d => self.mmio.snv = (data as u16) << 8 | (self.mmio.snv & 0xff),

            // (SIV) S-CPU IRQ vector
            0x220e => self.mmio.siv = (self.mmio.siv & 0xff00) | data as u16,
            0x220f => self.mmio.siv = (data as u16) << 8 | (self.mmio.siv & 0xff),

            // (TMC) H/V timer control
            0x2210 => {
                self.mmio.hvselb = data & 0x80 != 0;
                self.mmio.ven = data & 0x02 != 0;
                self.mmio.hen = data & 0x01 != 0;
            }

            // (CTR) SA-1 timer restart
            0x2211 => {
                self.status.vcounter = 0;
                self.status.hcounter = 0;
            }

            // (HCNT) H-count
            0x2212 => self.mmio.hcnt = (self.mmio.hcnt & 0xff00) | data as u16,
            0x2213 => self.mmio.hcnt = (self.mmio.hcnt & 0x00ff) | (data as u16) << 8,

            // (VCNT) V-count
            0x2214 => self.mmio.vcnt = (self.mmio.vcnt & 0xff00) | data as u16,
            0x2215 => self.mmio.vcnt = (self.mmio.vcnt & 0x00ff) | (data as u16) << 8,

            // (BMAP) SA-1 BW-RAM address mapping
            0x2225 => {
                self.mmio.sw46 = data & 0x80 != 0;
                self.mmio.cbm = data & 0x7f;
            }

            // (CWBE) SA-1 BW-RAM write enable
            0x2227 => self.mmio.cwen = data & 0x80 != 0,

            // (CIWP) SA-1 I-RAM write protection
            0x222a => self.mmio.ciwp = data,

            // (DCNT) DMA control
            0x2230 => {
                let m = &mut self.mmio;
                m.dmaen = data & 0x80 != 0;
                m.dprio = data & 0x40 != 0;
                m.cden = data & 0x20 != 0;
                m.cdsel = data & 0x10 != 0;
                m.dd = data & 0x04 != 0;
                m.sd = data & 0x03;

                if !m.dmaen {
                    self.dma_line = 0;
                }
            }

            0x2231..=0x2237 => self.write_io_shared(host, address, data),

            // (DTC) DMA terminal counter
            0x2238 => self.mmio.dtc = (self.mmio.dtc & 0xff00) | data as u16,
            0x2239 => self.mmio.dtc = (self.mmio.dtc & 0x00ff) | (data as u16) << 8,

            // (BBF) BW-RAM bitmap format
            0x223f => self.mmio.bbf = data & 0x80 != 0,

            // (BRF) bitmap register files
            n @ 0x2240..=0x224f => {
                let index = (n - 0x2240) as usize;
                self.mmio.brf[index] = data;
                if (index == 7 || index == 15)
                    && self.mmio.dmaen
                    && self.mmio.cden
                    && !self.mmio.cdsel
                {
                    self.dma_cc2();
                }
            }

            // (MCNT) arithmetic control
            0x2250 => {
                self.mmio.acm = data & 0x02 != 0;
                self.mmio.md = data & 0x01 != 0;
                if self.mmio.acm {
                    self.mmio.mr = 0;
                }
            }

            // (MAL) multiplicand / dividend low
            0x2251 => self.mmio.ma = self.mmio.ma & !0x00ff | data as u16,
            // (MAH) multiplicand / dividend high
            0x2252 => self.mmio.ma = self.mmio.ma & !0xff00 | (data as u16) << 8,
            // (MBL) multiplier / divisor low
            0x2253 => self.mmio.mb = self.mmio.mb & !0x00ff | data as u16,

            // (MBH) multiplier / divisor high
            // multiplication / cumulative sum only resets MB
            // division resets both MA and MB
            0x2254 => {
                let m = &mut self.mmio;
                m.mb = m.mb & !0xff00 | (data as u16) << 8;

                if !m.acm {
                    if !m.md {
                        // signed multiplication
                        m.mr = ((m.ma as i16 as i32) * (m.mb as i16 as i32)) as u32 as u64;
                        m.mb = 0;
                    } else {
                        // signed division
                        if m.mb == 0 {
                            m.mr = 0;
                        } else {
                            let dividend = m.ma as i16;
                            let divisor = m.mb;
                            // sa1 division rounds toward negative infinity, but C division
                            // rounds toward zero; adding divisor*65536 ensures it rounds down
                            let dividend_ext: u32 =
                                (dividend as i32 as u32).wrapping_add((divisor as u32) * 65536);
                            let remainder = (dividend_ext % divisor as u32) as u16;
                            let quotient = (dividend_ext / divisor as u32).wrapping_sub(65536) as u16;
                            // C++: `remainder << 16 | quotient` is an int, then sign-extended
                            // when assigned to the uint64 register.
                            let v = ((remainder as u32) << 16 | quotient as u32) as i32;
                            m.mr = v as i64 as u64;
                        }
                        m.ma = 0;
                        m.mb = 0;
                    }
                } else {
                    // sigma (accumulative multiplication)
                    let product = (m.ma as i16 as i32) * (m.mb as i16 as i32);
                    m.mr = m.mr.wrapping_add(product as i64 as u64);
                    m.overflow = (m.mr >> 40) != 0;
                    m.mr &= (1u64 << 40) - 1;
                    m.mb = 0;
                }
            }

            // (VBD) variable-length bit processing
            0x2258 => {
                let m = &mut self.mmio;
                m.hl = data & 0x80 != 0;
                m.vb = data & 0x0f;
                if m.vb == 0 {
                    m.vb = 16;
                }

                if !m.hl {
                    // fixed mode
                    m.vbit += m.vb;
                    m.va = m.va.wrapping_add((m.vbit >> 3) as u32);
                    m.vbit &= 7;
                }
            }

            // (VDA) variable-length bit game pak ROM start address
            0x2259 => self.mmio.va = (self.mmio.va & 0xffff00) | data as u32,
            0x225a => self.mmio.va = (self.mmio.va & 0xff00ff) | (data as u32) << 8,
            0x225b => {
                self.mmio.va = (self.mmio.va & 0x00ffff) | (data as u32) << 16;
                self.mmio.vbit = 0;
            }

            _ => {}
        }
    }

    /// `SA1::writeIOShared`.
    pub(crate) fn write_io_shared<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) {
        match 0x2200 | address & 0x1ff {
            // (CDMA) character conversion DMA parameters
            0x2231 => {
                let m = &mut self.mmio;
                m.chdend = data & 0x80 != 0;
                m.dmasize = (data >> 2) & 7;
                m.dmacb = data & 0x03;

                if m.chdend {
                    self.bwram_dma = false;
                }
                if m.dmasize > 5 {
                    m.dmasize = 5;
                }
                if m.dmacb > 2 {
                    m.dmacb = 2;
                }
            }

            // (SDA) DMA source device start address
            0x2232 => self.mmio.dsa = (self.mmio.dsa & 0xffff00) | data as u32,
            0x2233 => self.mmio.dsa = (self.mmio.dsa & 0xff00ff) | (data as u32) << 8,
            0x2234 => self.mmio.dsa = (self.mmio.dsa & 0x00ffff) | (data as u32) << 16,

            // (DDA) DMA destination start address
            0x2235 => self.mmio.dda = (self.mmio.dda & 0xffff00) | data as u32,
            0x2236 => {
                self.mmio.dda = (self.mmio.dda & 0xff00ff) | (data as u32) << 8;
                if self.mmio.dmaen {
                    if !self.mmio.cden && !self.mmio.dd {
                        self.dma_normal(host);
                    } else if self.mmio.cden && self.mmio.cdsel {
                        self.dma_cc1(host);
                    }
                }
            }
            0x2237 => {
                self.mmio.dda = (self.mmio.dda & 0x00ffff) | (data as u32) << 16;
                if self.mmio.dmaen && !self.mmio.cden && self.mmio.dd {
                    self.dma_normal(host);
                }
            }

            _ => {}
        }
    }
}
