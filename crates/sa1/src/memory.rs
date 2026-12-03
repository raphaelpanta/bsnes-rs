//! bsnes sa1/memory.cpp, rom.cpp, bwram.cpp, iram.cpp.

use crate::{bus_mirror, Sa1, Sa1Host};

impl Sa1 {
    // ------------------------------------------------------------------------------------
    // conflicts (rom.cpp / bwram.cpp / iram.cpp)
    // ------------------------------------------------------------------------------------

    #[inline]
    pub(crate) fn rom_conflict<H: Sa1Host>(&self, host: &H) -> bool {
        if self.delayed_sync {
            return false;
        }
        let mar = host.cpu_mar();
        if mar & 0x408000 == 0x008000 {
            return true; // 00-3f,80-bf:8000-ffff
        }
        if mar & 0xc00000 == 0xc00000 {
            return true; // c0-ff:0000-ffff
        }
        false
    }

    #[inline]
    pub(crate) fn bwram_conflict<H: Sa1Host>(&self, host: &H) -> bool {
        if self.delayed_sync {
            return false;
        }
        let mar = host.cpu_mar();
        if mar & 0x40e000 == 0x006000 {
            return true; // 00-3f,80-bf:6000-7fff
        }
        if mar & 0xf00000 == 0x400000 {
            return true; // 40-4f:0000-ffff
        }
        false
    }

    #[inline]
    pub(crate) fn iram_conflict<H: Sa1Host>(&self, host: &H) -> bool {
        if self.delayed_sync {
            return false;
        }
        if host.cpu_mar() & 0x40f800 == 0x003000 {
            return !host.cpu_refresh(); // 00-3f,80-bf:3000-37ff
        }
        false
    }

    // ------------------------------------------------------------------------------------
    // raw memories (ROM::read, BWRAM::read/write, IRAM::read/write)
    // ------------------------------------------------------------------------------------

    /// `SA1::ROM::read` (writes are ignored).
    #[inline]
    pub(crate) fn rom_read(&self, address: u32, data: u8) -> u8 {
        // bsnes would dereference a null pointer for an empty ROM; return `data` instead.
        if self.rom.is_empty() {
            return data;
        }
        self.rom[bus_mirror(address, self.rom.len() as u32) as usize]
    }

    /// `SA1::BWRAM::read`.
    #[inline]
    pub(crate) fn bwram_read(&self, address: u32, data: u8) -> u8 {
        if self.bwram.is_empty() {
            return data;
        }
        self.bwram[bus_mirror(address, self.bwram.len() as u32) as usize]
    }

    /// `SA1::BWRAM::write`.
    #[inline]
    pub(crate) fn bwram_write(&mut self, address: u32, data: u8) {
        if self.bwram.is_empty() {
            return;
        }
        let a = bus_mirror(address, self.bwram.len() as u32) as usize;
        self.bwram[a] = data;
    }

    /// `SA1::IRAM::read`.
    #[inline]
    pub(crate) fn iram_read(&self, address: u32, data: u8) -> u8 {
        if self.iram.is_empty() {
            return data;
        }
        self.iram[bus_mirror(address, self.iram.len() as u32) as usize]
    }

    /// `SA1::IRAM::write`.
    #[inline]
    pub(crate) fn iram_write(&mut self, address: u32, data: u8) {
        if self.iram.is_empty() {
            return;
        }
        let a = bus_mirror(address, self.iram.len() as u32) as usize;
        self.iram[a] = data;
    }

    // ------------------------------------------------------------------------------------
    // rom.cpp
    // ------------------------------------------------------------------------------------

    /// `SA1::ROM::readCPU`.
    ///
    /// note: addresses are translated prior to invoking this function:
    /// 00-3f,80-bf:8000-ffff mask=0x408000 => 00-3f:0000-ffff;
    /// c0-ff:0000-ffff => untranslated
    pub fn rom_read_cpu<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) -> u8 {
        // reset vector overrides
        if address & 0xffffe0 == 0x007fe0 {
            // 00:ffe0-ffef
            let m = &self.mmio;
            if address == 0x7fea && m.cpu_nvsw {
                return m.snv as u8;
            }
            if address == 0x7feb && m.cpu_nvsw {
                return (m.snv >> 8) as u8;
            }
            if address == 0x7fee && m.cpu_ivsw {
                return m.siv as u8;
            }
            if address == 0x7fef && m.cpu_ivsw {
                return (m.siv >> 8) as u8;
            }
        }

        let read = |sa1: &Sa1, host: &mut H, address: u32| -> u8 {
            if address & 0x400000 != 0 {
                if let Some(v) = host.bs_memory_read(address) {
                    return v;
                }
            }
            sa1.rom_read(address, 0)
        };

        let lo = address < 0x400000; // *bmode==0 only applies to 00-3f,80-bf:8000-ffff
        let address = address & 0x3fffff;
        let m = &self.mmio;

        if address < 0x100000 {
            // 00-1f,8000-ffff; c0-cf:0000-ffff
            if lo && !m.cbmode {
                return read(self, host, address);
            }
            return read(self, host, m.cb << 20 | address & 0x0fffff);
        }

        if address < 0x200000 {
            // 20-3f,8000-ffff; d0-df:0000-ffff
            if lo && !m.dbmode {
                return read(self, host, address);
            }
            return read(self, host, m.db << 20 | address & 0x0fffff);
        }

        if address < 0x300000 {
            // 80-9f,8000-ffff; e0-ef:0000-ffff
            if lo && !m.ebmode {
                return read(self, host, address);
            }
            return read(self, host, m.eb << 20 | address & 0x0fffff);
        }

        if address < 0x400000 {
            // a0-bf,8000-ffff; f0-ff:0000-ffff
            if lo && !m.fbmode {
                return read(self, host, address);
            }
            return read(self, host, m.fb << 20 | address & 0x0fffff);
        }

        data // unreachable
    }

    /// `SA1::ROM::writeCPU` (no effect).
    pub fn rom_write_cpu<H: Sa1Host>(&mut self, _host: &mut H, _address: u32, _data: u8) {}

    /// `SA1::ROM::readSA1`.
    pub(crate) fn rom_read_sa1<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) -> u8 {
        let mut address = address;
        if address & 0x408000 == 0x008000 {
            address = (address & 0x800000) >> 2 | (address & 0x3f0000) >> 1 | address & 0x007fff;
        }
        self.rom_read_cpu(host, address, data)
    }

    // ------------------------------------------------------------------------------------
    // bwram.cpp
    // ------------------------------------------------------------------------------------

    /// `SA1::BWRAM::readCPU`.
    ///
    /// note: addresses are translated prior to invoking this function:
    /// 00-3f,80-bf:6000-7fff size=0x2000 => 00:0000-1fff; 40-4f:0000-ffff => untranslated
    pub fn bwram_read_cpu<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) -> u8 {
        self.run(host); // cpu.synchronizeCoprocessors()

        let mut address = address;
        if address < 0x2000 {
            // $00-3f,80-bf:6000-7fff
            address = self.mmio.sbm as u32 * 0x2000 + (address & 0x1fff);
        }

        if self.bwram_dma {
            return self.dma_cc1_read(address);
        }
        self.bwram_read(address, data)
    }

    /// `SA1::BWRAM::writeCPU`.
    pub fn bwram_write_cpu<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) {
        self.run(host); // cpu.synchronizeCoprocessors()

        let mut address = address;
        if address < 0x2000 {
            // $00-3f,80-bf:6000-7fff
            address = self.mmio.sbm as u32 * 0x2000 + (address & 0x1fff);
        }

        // note: BW-RAM protection works only when both SWEN and CWEN are disabled.
        if !self.mmio.swen && !self.mmio.cwen && (address & 0x3ffff) < 0x100u32 << self.mmio.bwp {
            return;
        }
        self.bwram_write(address, data)
    }

    /// `SA1::BWRAM::readSA1`.
    pub(crate) fn bwram_read_sa1(&mut self, address: u32, data: u8) -> u8 {
        if !self.mmio.sw46 {
            // $40-43:0000-ffff x  32 projection
            let address = (self.mmio.cbm as u32 & 0x1f) * 0x2000 + (address & 0x1fff);
            self.bwram_read_linear(address, data)
        } else {
            // $60-6f:0000-ffff x 128 projection
            let address = self.mmio.cbm as u32 * 0x2000 + (address & 0x1fff);
            self.bwram_read_bitmap(address, data)
        }
    }

    /// `SA1::BWRAM::writeSA1`.
    pub(crate) fn bwram_write_sa1(&mut self, address: u32, data: u8) {
        if !self.mmio.sw46 {
            // $40-43:0000-ffff x  32 projection
            let address = (self.mmio.cbm as u32 & 0x1f) * 0x2000 + (address & 0x1fff);
            self.bwram_write_linear(address, data)
        } else {
            // $60-6f:0000-ffff x 128 projection
            let address = self.mmio.cbm as u32 * 0x2000 + (address & 0x1fff);
            self.bwram_write_bitmap(address, data)
        }
    }

    #[inline]
    pub(crate) fn bwram_read_linear(&self, address: u32, data: u8) -> u8 {
        self.bwram_read(address, data)
    }

    pub(crate) fn bwram_write_linear(&mut self, address: u32, data: u8) {
        // note: BW-RAM protection works only when both SWEN and CWEN are disabled.
        // this is required for Kirby's Dream Land 3 to work (see bsnes bwram.cpp).
        // note: BWPA also affects SA-1 protection
        if !self.mmio.swen && !self.mmio.cwen && (address & 0x3ffff) < 0x100u32 << self.mmio.bwp {
            return;
        }
        self.bwram_write(address, data)
    }

    /// `readBitmap(uint20 address, ...)`.
    pub(crate) fn bwram_read_bitmap(&self, address: u32, _data: u8) -> u8 {
        let address = address & 0xfffff;
        if !self.mmio.bbf {
            // 4bpp
            let shift = address & 1;
            let address = address >> 1;
            match shift {
                0 => self.bwram_read(address, 0) & 15,
                _ => self.bwram_read(address, 0) >> 4 & 15,
            }
        } else {
            // 2bpp
            let shift = address & 3;
            let address = address >> 2;
            self.bwram_read(address, 0) >> (shift * 2) & 3
        }
    }

    /// `writeBitmap(uint20 address, ...)`.
    pub(crate) fn bwram_write_bitmap(&mut self, address: u32, data: u8) {
        let address = address & 0xfffff;
        let (address, data) = if !self.mmio.bbf {
            // 4bpp
            let shift = address & 1;
            let address = address >> 1;
            let data = match shift {
                0 => self.bwram_read(address, 0) & 0xf0 | (data & 0x0f),
                _ => self.bwram_read(address, 0) & 0x0f | (data & 0x0f) << 4,
            };
            (address, data)
        } else {
            // 2bpp
            let shift = address & 3;
            let address = address >> 2;
            let s = shift * 2;
            let data = self.bwram_read(address, 0) & !(0x03u8 << s) | (data & 0x03) << s;
            (address, data)
        };
        self.bwram_write(address, data);
    }

    // ------------------------------------------------------------------------------------
    // iram.cpp
    // ------------------------------------------------------------------------------------

    /// `SA1::IRAM::readCPU`.
    pub fn iram_read_cpu<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) -> u8 {
        self.run(host); // cpu.synchronizeCoprocessors()
        self.iram_read(address, data)
    }

    /// `SA1::IRAM::writeCPU`.
    pub fn iram_write_cpu<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) {
        self.run(host); // cpu.synchronizeCoprocessors()
        if self.mmio.siwp & 1 << (address >> 8 & 7) == 0 {
            return;
        }
        self.iram_write(address, data)
    }

    #[inline]
    pub(crate) fn iram_read_sa1(&self, address: u32, data: u8) -> u8 {
        self.iram_read(address, data)
    }

    #[inline]
    pub(crate) fn iram_write_sa1(&mut self, address: u32, data: u8) {
        if self.mmio.ciwp & 1 << (address >> 8 & 7) == 0 {
            return;
        }
        self.iram_write(address, data)
    }

    // ------------------------------------------------------------------------------------
    // memory.cpp (SA-1 CPU bus)
    // ------------------------------------------------------------------------------------

    /// `SA1::idleJump` (RTx, JMx, JSx).
    #[inline]
    pub(crate) fn idle_jump<H: Sa1Host>(&mut self, host: &mut H) {
        // ROM access penalty cycle: does not apply to BWRAM or IRAM
        let pc = self.r.pc;
        if pc & 0x408000 == 0x008000 // 00-3f,80-bf:8000-ffff
            || pc & 0xc00000 == 0xc00000
        // c0-ff:0000-ffff
        {
            self.step();
            if self.rom_conflict(host) {
                self.step();
            }
        }
    }

    /// `SA1::read`.
    pub(crate) fn read<H: Sa1Host>(&mut self, host: &mut H, address: u32) -> u8 {
        self.r.mar = address;
        let data = self.r.mdr;

        if address & 0x40fe00 == 0x002200 {
            // 00-3f,80-bf:2200-23ff
            self.step();
            let v = match self.y_read() {
                Some(v) => v,
                None => {
                    let v = self.read_io_sa1(host, address, data);
                    self.y_log(v)
                }
            };
            self.r.mdr = v;
            return v;
        }

        if address & 0x408000 == 0x008000 // 00-3f,80-bf:8000-ffff
            || address & 0xc00000 == 0xc00000
        // c0-ff:0000-ffff
        {
            self.step();
            if self.rom_conflict(host) {
                self.step();
            }
            let v = match self.y_read() {
                Some(v) => v,
                None => {
                    let v = self.rom_read_sa1(host, address, data);
                    self.y_log(v)
                }
            };
            self.r.mdr = v;
            return v;
        }

        if address & 0x40e000 == 0x006000 // 00-3f,80-bf:6000-7fff
            || address & 0xe00000 == 0x400000 // 40-5f:0000-ffff
            || address & 0xf00000 == 0x600000
        // 60-6f:0000-ffff
        {
            self.step();
            self.step();
            if self.bwram_conflict(host) {
                self.step();
            }
            if self.bwram_conflict(host) {
                self.step();
            }
            let v = match self.y_read() {
                Some(v) => v,
                None => {
                    let v = if address & 1 << 22 != 0 && address & 1 << 21 != 0 {
                        self.bwram_read_bitmap(address, data)
                    } else if address & 1 << 22 != 0 {
                        self.bwram_read_linear(address, data)
                    } else {
                        self.bwram_read_sa1(address, data)
                    };
                    self.y_log(v)
                }
            };
            self.r.mdr = v;
            return v;
        }

        if address & 0x40f800 == 0x000000 // 00-3f,80-bf:0000-07ff
            || address & 0x40f800 == 0x003000
        // 00-3f,80-bf:3000-37ff
        {
            self.step();
            if self.iram_conflict(host) {
                self.step();
            }
            if self.iram_conflict(host) {
                self.step();
            }
            let v = match self.y_read() {
                Some(v) => v,
                None => {
                    let v = self.iram_read_sa1(address, data);
                    self.y_log(v)
                }
            };
            self.r.mdr = v;
            return v;
        }

        self.step();
        data
    }

    /// `SA1::write`.
    pub(crate) fn write<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) {
        self.r.mar = address;
        self.r.mdr = data;

        if address & 0x40fe00 == 0x002200 {
            // 00-3f,80-bf:2200-23ff
            self.step();
            //replayed too (its DMA's cycles), but without external effects
            if self.yld_ghost() {
                return;
            }
            return self.write_io_sa1(host, address, data);
        }

        if address & 0x408000 == 0x008000 // 00-3f,80-bf:8000-ffff
            || address & 0xc00000 == 0xc00000
        // c0-ff:0000-ffff
        {
            self.step();
            if self.rom_conflict(host) {
                self.step();
            }
            return; // rom.writeSA1: no effect
        }

        if address & 0x40e000 == 0x006000 // 00-3f,80-bf:6000-7fff
            || address & 0xe00000 == 0x400000 // 40-5f:0000-ffff
            || address & 0xf00000 == 0x600000
        // 60-6f:0000-ffff
        {
            self.step();
            self.step();
            if self.bwram_conflict(host) {
                self.step();
            }
            if self.bwram_conflict(host) {
                self.step();
            }
            if !self.y_live() {
                return;
            }
            if address & 1 << 22 != 0 && address & 1 << 21 != 0 {
                return self.bwram_write_bitmap(address, data);
            }
            if address & 1 << 22 != 0 {
                return self.bwram_write_linear(address, data);
            }
            return self.bwram_write_sa1(address, data);
        }

        if address & 0x40f800 == 0x000000 // 00-3f,80-bf:0000-07ff
            || address & 0x40f800 == 0x003000
        // 00-3f,80-bf:3000-37ff
        {
            self.step();
            if self.iram_conflict(host) {
                self.step();
            }
            if self.iram_conflict(host) {
                self.step();
            }
            if !self.y_live() {
                return;
            }
            return self.iram_write_sa1(address, data);
        }

        self.step();
    }

    /// `SA1::readVBR`: $230c (VDPL), $230d (VDPH) use this bus to read variable-length data.
    pub(crate) fn read_vbr<H: Sa1Host>(&mut self, host: &mut H, address: u32, data: u8) -> u8 {
        if address & 0x408000 == 0x008000 // 00-3f,80-bf:8000-ffff
            || address & 0xc00000 == 0xc00000
        // c0-ff:0000-ffff
        {
            return self.rom_read_sa1(host, address, data);
        }

        if address & 0x40e000 == 0x006000 // 00-3f,80-bf:6000-7fff
            || address & 0xf00000 == 0x400000
        // 40-4f:0000-ffff
        {
            return self.bwram_read(address, data);
        }

        if address & 0x40f800 == 0x000000 // 00-3f,80-bf:0000-07ff
            || address & 0x40f800 == 0x003000
        // 00-3f,80-bf:3000-37ff
        {
            return self.iram_read(address, data);
        }

        0xff
    }
}
