//! Port of bsnes sfc/ppu-fast/io.cpp and the OAM helpers of object.cpp.

use crate::{tile_mode as tm, source, CpuView, Ppu};

impl Ppu {
    /// Latch counters at explicit positions (light guns).
    pub fn latch_counters_at(&mut self, hcounter: u32, vcounter: u32) {
        self.io.hcounter = hcounter as u16;
        self.io.vcounter = vcounter as u16;
        self.latch.counters = true;
    }

    /// bsnes `PPU::latchCounters()`: latch from the CPU's hdot/vcounter.
    pub fn latch_counters(&mut self, cpu: &CpuView) {
        self.io.hcounter = cpu.hdot as u16;
        self.io.vcounter = cpu.vcounter as u16;
        self.latch.counters = true;
    }

    #[inline]
    fn vram_address(&self) -> usize {
        let address = self.io.vram_address as usize;
        match self.io.vram_mapping {
            0 => address & 0x7fff,
            1 => address & 0x7f00 | address << 3 & 0x00f8 | address >> 5 & 7,
            2 => address & 0x7e00 | address << 3 & 0x01f8 | address >> 6 & 7,
            _ => address & 0x7c00 | address << 3 & 0x03f8 | address >> 7 & 7,
        }
    }

    #[inline]
    fn read_vram(&self, cpu: &CpuView) -> u16 {
        if !self.io.display_disable && cpu.vcounter < self.vdisp() {
            return 0x0000;
        }
        self.vram[self.vram_address()]
    }

    #[inline]
    fn write_vram(&mut self, byte: bool, data: u8, cpu: &CpuView) {
        if !self.io.display_disable && cpu.vcounter < self.vdisp() && !self.config.no_vram_blocking {
            return;
        }
        self.flush_lines();
        let address = self.vram_address();
        let w = &mut self.vram[address];
        if !byte {
            *w = *w & 0xff00 | data as u16;
        } else {
            *w = *w & 0x00ff | (data as u16) << 8;
        }
    }

    #[inline]
    fn read_oam(&self, mut address: u16, cpu: &CpuView) -> u8 {
        if !self.io.display_disable && cpu.vcounter < self.vdisp() {
            address = self.latch.oam_address;
        }
        self.read_object(address & 0x3ff)
    }

    #[inline]
    fn write_oam(&mut self, mut address: u16, data: u8, cpu: &CpuView) {
        self.flush_lines();
        //0x0218: Uniracers (2-player mode) hack; requires cycle timing for latch.oamAddress to be correct
        if !self.io.display_disable && cpu.vcounter < self.vdisp() {
            address = 0x0218;
        }
        self.write_object(address & 0x3ff, data);
    }

    #[inline]
    fn cgram_blocked(&self, cpu: &CpuView) -> bool {
        !self.io.display_disable
            && cpu.vcounter > 0
            && cpu.vcounter < self.vdisp()
            && cpu.hcounter >= 88
            && cpu.hcounter < 1096
    }

    #[inline]
    fn read_cgram(&self, byte: bool, mut address: u8, cpu: &CpuView) -> u8 {
        if self.cgram_blocked(cpu) {
            address = self.latch.cgram_address;
        }
        let c = self.cgram[address as usize];
        if !byte { c as u8 } else { (c >> 8) as u8 }
    }

    #[inline]
    fn write_cgram(&mut self, mut address: u8, data: u16, cpu: &CpuView) {
        if self.cgram_blocked(cpu) {
            address = self.latch.cgram_address;
        }
        self.cgram[address as usize] = data & 0x7fff;
    }

    #[inline]
    fn mpy(&self) -> u32 {
        ((self.io.mode7.a as i16 as i32) * ((self.io.mode7.b >> 8) as i8 as i32)) as u32
    }

    /// $2100-$213F read. `addr` is the full bus address; `data` is the CPU MDR.
    pub fn read_io(&mut self, addr: u32, data: u8, cpu: &CpuView) -> u8 {
        self.run(); // cpu.synchronizePPU()

        match addr & 0xffff {
            0x2104 | 0x2105 | 0x2106 | 0x2108 | 0x2109 | 0x210a | 0x2114 | 0x2115 | 0x2116 | 0x2118
            | 0x2119 | 0x211a | 0x2124 | 0x2125 | 0x2126 | 0x2128 | 0x2129 | 0x212a => self.latch.ppu1.mdr,

            0x2134 => {
                //MPYL
                self.latch.ppu1.mdr = self.mpy() as u8;
                self.latch.ppu1.mdr
            }
            0x2135 => {
                //MPYM
                self.latch.ppu1.mdr = (self.mpy() >> 8) as u8;
                self.latch.ppu1.mdr
            }
            0x2136 => {
                //MPYH
                self.latch.ppu1.mdr = (self.mpy() >> 16) as u8;
                self.latch.ppu1.mdr
            }
            0x2137 => {
                //SLHV
                if cpu.pio & 0x80 != 0 {
                    self.latch_counters(cpu);
                }
                data //CPU MDR
            }
            0x2138 => {
                //OAMDATAREAD
                let d = self.read_oam(self.io.oam_address, cpu);
                self.io.oam_address = self.io.oam_address.wrapping_add(1) & 0x3ff;
                self.oam_set_first_object();
                self.latch.ppu1.mdr = d;
                d
            }
            0x2139 => {
                //VMDATALREAD
                let d = self.latch.vram as u8;
                if !self.io.vram_increment_mode {
                    self.latch.vram = self.read_vram(cpu);
                    self.io.vram_address = self.io.vram_address.wrapping_add(self.io.vram_increment_size as u16);
                }
                self.latch.ppu1.mdr = d;
                d
            }
            0x213a => {
                //VMDATAHREAD
                let d = (self.latch.vram >> 8) as u8;
                if self.io.vram_increment_mode {
                    self.latch.vram = self.read_vram(cpu);
                    self.io.vram_address = self.io.vram_address.wrapping_add(self.io.vram_increment_size as u16);
                }
                self.latch.ppu1.mdr = d;
                d
            }
            0x213b => {
                //CGDATAREAD
                if !self.io.cgram_address_latch {
                    self.io.cgram_address_latch = true;
                    self.latch.ppu2.mdr = self.read_cgram(false, self.io.cgram_address, cpu);
                } else {
                    self.io.cgram_address_latch = false;
                    let a = self.io.cgram_address;
                    self.io.cgram_address = a.wrapping_add(1);
                    self.latch.ppu2.mdr = self.read_cgram(true, a, cpu) & 0x7f | self.latch.ppu2.mdr & 0x80;
                }
                self.latch.ppu2.mdr
            }
            0x213c => {
                //OPHCT
                if !self.latch.hcounter {
                    self.latch.hcounter = true;
                    self.latch.ppu2.mdr = self.io.hcounter as u8;
                } else {
                    self.latch.hcounter = false;
                    self.latch.ppu2.mdr = (self.io.hcounter >> 8) as u8 | self.latch.ppu2.mdr & 0xfe;
                }
                self.latch.ppu2.mdr
            }
            0x213d => {
                //OPVCT
                if !self.latch.vcounter {
                    self.latch.vcounter = true;
                    self.latch.ppu2.mdr = self.io.vcounter as u8;
                } else {
                    self.latch.vcounter = false;
                    self.latch.ppu2.mdr = (self.io.vcounter >> 8) as u8 | self.latch.ppu2.mdr & 0xfe;
                }
                self.latch.ppu2.mdr
            }
            0x213e => {
                //STAT77
                self.latch.ppu1.mdr =
                    0x01 | (self.io.obj.range_over as u8) << 6 | (self.io.obj.time_over as u8) << 7;
                self.latch.ppu1.mdr
            }
            0x213f => {
                //STAT78
                self.latch.hcounter = false;
                self.latch.vcounter = false;
                self.latch.ppu2.mdr &= 1 << 5;
                self.latch.ppu2.mdr |= 0x03 | (!self.ntsc() as u8) << 4 | (self.field() as u8) << 7;
                if cpu.pio & 0x80 == 0 {
                    self.latch.ppu2.mdr |= 1 << 6;
                } else {
                    self.latch.ppu2.mdr |= (self.latch.counters as u8) << 6;
                    self.latch.counters = false;
                }
                self.latch.ppu2.mdr
            }
            _ => data,
        }
    }

    /// $2100-$213F write. `addr` is the full bus address.
    pub fn write_io(&mut self, addr: u32, data: u8, cpu: &CpuView) {
        self.run(); // cpu.synchronizePPU()

        let d = data as u16;
        let bit = |n: u32| data >> n & 1 != 0;
        match addr & 0xffff {
            0x2100 => {
                //INIDISP
                if self.io.display_disable && cpu.vcounter == self.vdisp() {
                    self.oam_address_reset();
                }
                self.io.display_brightness = data & 15;
                self.io.display_disable = bit(7);
            }
            0x2101 => {
                //OBSEL
                self.io.obj.tiledata_address = d << 13 & 0x6000;
                self.io.obj.nameselect = data >> 3 & 3;
                self.io.obj.base_size = data >> 5 & 7;
            }
            0x2102 => {
                //OAMADDL
                self.io.oam_base_address = (self.io.oam_base_address & 0x0200) | d << 1;
                self.oam_address_reset();
            }
            0x2103 => {
                //OAMADDH
                self.io.oam_base_address = (d & 1) << 9 | self.io.oam_base_address & 0x01fe;
                self.io.oam_priority = bit(7);
                self.oam_address_reset();
            }
            0x2104 => {
                //OAMDATA
                let latch_bit = self.io.oam_address & 1 != 0;
                let address = self.io.oam_address;
                self.io.oam_address = self.io.oam_address.wrapping_add(1) & 0x3ff;
                if !latch_bit {
                    self.latch.oam = data;
                }
                if address & 0x200 != 0 {
                    self.write_oam(address, data, cpu);
                } else if latch_bit {
                    let l = self.latch.oam;
                    self.write_oam((address & !1) + 0, l, cpu);
                    self.write_oam((address & !1) + 1, data, cpu);
                }
                self.oam_set_first_object();
            }
            0x2105 => {
                //BGMODE
                self.io.bg_mode = data & 7;
                self.io.bg_priority = bit(3);
                self.io.bg1.tile_size = bit(4);
                self.io.bg2.tile_size = bit(5);
                self.io.bg3.tile_size = bit(6);
                self.io.bg4.tile_size = bit(7);
                self.update_video_mode();
            }
            0x2106 => {
                //MOSAIC
                let io = &mut self.io;
                let mosaic_enable =
                    io.bg1.mosaic_enable || io.bg2.mosaic_enable || io.bg3.mosaic_enable || io.bg4.mosaic_enable;
                io.bg1.mosaic_enable = bit(0);
                io.bg2.mosaic_enable = bit(1);
                io.bg3.mosaic_enable = bit(2);
                io.bg4.mosaic_enable = bit(3);
                io.mosaic.size = (data >> 4 & 15) + 1;
                if !mosaic_enable && (data & 15) != 0 {
                    //mosaic vcounter is reloaded when mosaic becomes enabled
                    io.mosaic.counter = io.mosaic.size + 1;
                }
            }
            0x2107 => {
                self.io.bg1.screen_size = data & 3;
                self.io.bg1.screen_address = d << 8 & 0x7c00;
            }
            0x2108 => {
                self.io.bg2.screen_size = data & 3;
                self.io.bg2.screen_address = d << 8 & 0x7c00;
            }
            0x2109 => {
                self.io.bg3.screen_size = data & 3;
                self.io.bg3.screen_address = d << 8 & 0x7c00;
            }
            0x210a => {
                self.io.bg4.screen_size = data & 3;
                self.io.bg4.screen_address = d << 8 & 0x7c00;
            }
            0x210b => {
                //BG12NBA
                self.io.bg1.tiledata_address = d << 12 & 0x7000;
                self.io.bg2.tiledata_address = d << 8 & 0x7000;
            }
            0x210c => {
                //BG34NBA
                self.io.bg3.tiledata_address = d << 12 & 0x7000;
                self.io.bg4.tiledata_address = d << 8 & 0x7000;
            }
            0x210d => {
                //BG1HOFS
                self.io.mode7.hoffset = d << 8 | self.latch.mode7 as u16;
                self.latch.mode7 = data;
                self.io.bg1.hoffset = self.hofs(d);
            }
            0x210e => {
                //BG1VOFS
                self.io.mode7.voffset = d << 8 | self.latch.mode7 as u16;
                self.latch.mode7 = data;
                self.io.bg1.voffset = self.vofs(d);
            }
            0x210f => self.io.bg2.hoffset = self.hofs(d),
            0x2110 => self.io.bg2.voffset = self.vofs(d),
            0x2111 => self.io.bg3.hoffset = self.hofs(d),
            0x2112 => self.io.bg3.voffset = self.vofs(d),
            0x2113 => self.io.bg4.hoffset = self.hofs(d),
            0x2114 => self.io.bg4.voffset = self.vofs(d),
            0x2115 => {
                //VMAIN
                const SIZE: [u8; 4] = [1, 32, 128, 128];
                self.io.vram_increment_size = SIZE[(data & 3) as usize];
                self.io.vram_mapping = data >> 2 & 3;
                self.io.vram_increment_mode = bit(7);
            }
            0x2116 => {
                //VMADDL
                self.io.vram_address = self.io.vram_address & 0xff00 | d;
                self.latch.vram = self.read_vram(cpu);
            }
            0x2117 => {
                //VMADDH
                self.io.vram_address = self.io.vram_address & 0x00ff | d << 8;
                self.latch.vram = self.read_vram(cpu);
            }
            0x2118 => {
                //VMDATAL
                self.write_vram(false, data, cpu);
                if !self.io.vram_increment_mode {
                    self.io.vram_address = self.io.vram_address.wrapping_add(self.io.vram_increment_size as u16);
                }
            }
            0x2119 => {
                //VMDATAH
                self.write_vram(true, data, cpu);
                if self.io.vram_increment_mode {
                    self.io.vram_address = self.io.vram_address.wrapping_add(self.io.vram_increment_size as u16);
                }
            }
            0x211a => {
                //M7SEL
                self.io.mode7.hflip = bit(0);
                self.io.mode7.vflip = bit(1);
                self.io.mode7.repeat = (data >> 6 & 3) as u32;
            }
            0x211b => self.io.mode7.a = self.m7(d),
            0x211c => self.io.mode7.b = self.m7(d),
            0x211d => self.io.mode7.c = self.m7(d),
            0x211e => self.io.mode7.d = self.m7(d),
            0x211f => self.io.mode7.x = self.m7(d),
            0x2120 => self.io.mode7.y = self.m7(d),
            0x2121 => {
                //CGADD
                self.io.cgram_address = data;
                self.io.cgram_address_latch = false;
            }
            0x2122 => {
                //CGDATA
                if !self.io.cgram_address_latch {
                    self.io.cgram_address_latch = true;
                    self.latch.cgram = data;
                } else {
                    self.io.cgram_address_latch = false;
                    let a = self.io.cgram_address;
                    self.io.cgram_address = a.wrapping_add(1);
                    let v = (d & 0x7f) << 8 | self.latch.cgram as u16;
                    self.write_cgram(a, v, cpu);
                }
            }
            0x2123 => {
                //W12SEL
                let io = &mut self.io;
                io.bg1.window.one_invert = bit(0);
                io.bg1.window.one_enable = bit(1);
                io.bg1.window.two_invert = bit(2);
                io.bg1.window.two_enable = bit(3);
                io.bg2.window.one_invert = bit(4);
                io.bg2.window.one_enable = bit(5);
                io.bg2.window.two_invert = bit(6);
                io.bg2.window.two_enable = bit(7);
            }
            0x2124 => {
                //W34SEL
                let io = &mut self.io;
                io.bg3.window.one_invert = bit(0);
                io.bg3.window.one_enable = bit(1);
                io.bg3.window.two_invert = bit(2);
                io.bg3.window.two_enable = bit(3);
                io.bg4.window.one_invert = bit(4);
                io.bg4.window.one_enable = bit(5);
                io.bg4.window.two_invert = bit(6);
                io.bg4.window.two_enable = bit(7);
            }
            0x2125 => {
                //WOBJSEL
                let io = &mut self.io;
                io.obj.window.one_invert = bit(0);
                io.obj.window.one_enable = bit(1);
                io.obj.window.two_invert = bit(2);
                io.obj.window.two_enable = bit(3);
                io.col.window.one_invert = bit(4);
                io.col.window.one_enable = bit(5);
                io.col.window.two_invert = bit(6);
                io.col.window.two_enable = bit(7);
            }
            0x2126 => self.io.window.one_left = data,
            0x2127 => self.io.window.one_right = data,
            0x2128 => self.io.window.two_left = data,
            0x2129 => self.io.window.two_right = data,
            0x212a => {
                //WBGLOG
                self.io.bg1.window.mask = (data & 3) as u32;
                self.io.bg2.window.mask = (data >> 2 & 3) as u32;
                self.io.bg3.window.mask = (data >> 4 & 3) as u32;
                self.io.bg4.window.mask = (data >> 6 & 3) as u32;
            }
            0x212b => {
                //WOBJLOG
                self.io.obj.window.mask = (data & 3) as u32;
                self.io.col.window.mask = (data >> 2 & 3) as u32;
            }
            0x212c => {
                //TM
                let io = &mut self.io;
                io.bg1.above_enable = bit(0);
                io.bg2.above_enable = bit(1);
                io.bg3.above_enable = bit(2);
                io.bg4.above_enable = bit(3);
                io.obj.above_enable = bit(4);
            }
            0x212d => {
                //TS
                let io = &mut self.io;
                io.bg1.below_enable = bit(0);
                io.bg2.below_enable = bit(1);
                io.bg3.below_enable = bit(2);
                io.bg4.below_enable = bit(3);
                io.obj.below_enable = bit(4);
            }
            0x212e => {
                //TMW
                let io = &mut self.io;
                io.bg1.window.above_enable = bit(0);
                io.bg2.window.above_enable = bit(1);
                io.bg3.window.above_enable = bit(2);
                io.bg4.window.above_enable = bit(3);
                io.obj.window.above_enable = bit(4);
            }
            0x212f => {
                //TSW
                let io = &mut self.io;
                io.bg1.window.below_enable = bit(0);
                io.bg2.window.below_enable = bit(1);
                io.bg3.window.below_enable = bit(2);
                io.bg4.window.below_enable = bit(3);
                io.obj.window.below_enable = bit(4);
            }
            0x2130 => {
                //CGWSEL
                self.io.col.direct_color = bit(0);
                self.io.col.blend_mode = bit(1);
                self.io.col.window.below_mask = (data >> 4 & 3) as u32;
                self.io.col.window.above_mask = (data >> 6 & 3) as u32;
            }
            0x2131 => {
                //CGADDSUB
                let col = &mut self.io.col;
                col.enable[source::BG1 as usize] = bit(0);
                col.enable[source::BG2 as usize] = bit(1);
                col.enable[source::BG3 as usize] = bit(2);
                col.enable[source::BG4 as usize] = bit(3);
                col.enable[source::OBJ1 as usize] = false;
                col.enable[source::OBJ2 as usize] = bit(4);
                col.enable[source::COL as usize] = bit(5);
                col.halve = bit(6);
                col.math_mode = bit(7);
            }
            0x2132 => {
                //COLDATA
                let col = &mut self.io.col;
                if data & 0x20 != 0 {
                    col.fixed_color = col.fixed_color & 0b11111_11111_00000 | (d & 31);
                }
                if data & 0x40 != 0 {
                    col.fixed_color = col.fixed_color & 0b11111_00000_11111 | (d & 31) << 5;
                }
                if data & 0x80 != 0 {
                    col.fixed_color = col.fixed_color & 0b00000_11111_11111 | (d & 31) << 10;
                }
            }
            0x2133 => {
                //SETINI
                self.io.interlace = bit(0);
                self.io.obj.interlace = bit(1);
                self.io.overscan = bit(2);
                self.io.pseudo_hires = bit(3);
                self.io.extbg = bit(6);
                self.update_video_mode();
            }
            _ => {}
        }
    }

    #[inline]
    fn hofs(&mut self, d: u16) -> u16 {
        let v = d << 8 | (self.latch.ppu1.bgofs as u16 & !7) | (self.latch.ppu2.bgofs as u16 & 7);
        self.latch.ppu1.bgofs = d as u8;
        self.latch.ppu2.bgofs = d as u8;
        v
    }

    #[inline]
    fn vofs(&mut self, d: u16) -> u16 {
        let v = d << 8 | self.latch.ppu1.bgofs as u16;
        self.latch.ppu1.bgofs = d as u8;
        v
    }

    #[inline]
    fn m7(&mut self, d: u16) -> u16 {
        let v = d << 8 | self.latch.mode7 as u16;
        self.latch.mode7 = d as u8;
        v
    }

    pub(crate) fn update_video_mode(&mut self) {
        self.display.vdisp = if !self.io.overscan { 225 } else { 240 };

        let io = &mut self.io;
        match io.bg_mode {
            0 => {
                io.bg1.tile_mode = tm::BPP2;
                io.bg2.tile_mode = tm::BPP2;
                io.bg3.tile_mode = tm::BPP2;
                io.bg4.tile_mode = tm::BPP2;
                io.bg1.priority = [8, 11];
                io.bg2.priority = [7, 10];
                io.bg3.priority = [2, 5];
                io.bg4.priority = [1, 4];
                io.obj.priority = [3, 6, 9, 12];
            }
            1 => {
                io.bg1.tile_mode = tm::BPP4;
                io.bg2.tile_mode = tm::BPP4;
                io.bg3.tile_mode = tm::BPP2;
                io.bg4.tile_mode = tm::INACTIVE;
                if io.bg_priority {
                    io.bg1.priority = [5, 8];
                    io.bg2.priority = [4, 7];
                    io.bg3.priority = [1, 10];
                    io.obj.priority = [2, 3, 6, 9];
                } else {
                    io.bg1.priority = [6, 9];
                    io.bg2.priority = [5, 8];
                    io.bg3.priority = [1, 3];
                    io.obj.priority = [2, 4, 7, 10];
                }
            }
            2 => {
                io.bg1.tile_mode = tm::BPP4;
                io.bg2.tile_mode = tm::BPP4;
                io.bg3.tile_mode = tm::INACTIVE;
                io.bg4.tile_mode = tm::INACTIVE;
                io.bg1.priority = [3, 7];
                io.bg2.priority = [1, 5];
                io.obj.priority = [2, 4, 6, 8];
            }
            3 => {
                io.bg1.tile_mode = tm::BPP8;
                io.bg2.tile_mode = tm::BPP4;
                io.bg3.tile_mode = tm::INACTIVE;
                io.bg4.tile_mode = tm::INACTIVE;
                io.bg1.priority = [3, 7];
                io.bg2.priority = [1, 5];
                io.obj.priority = [2, 4, 6, 8];
            }
            4 => {
                io.bg1.tile_mode = tm::BPP8;
                io.bg2.tile_mode = tm::BPP2;
                io.bg3.tile_mode = tm::INACTIVE;
                io.bg4.tile_mode = tm::INACTIVE;
                io.bg1.priority = [3, 7];
                io.bg2.priority = [1, 5];
                io.obj.priority = [2, 4, 6, 8];
            }
            5 => {
                io.bg1.tile_mode = tm::BPP4;
                io.bg2.tile_mode = tm::BPP2;
                io.bg3.tile_mode = tm::INACTIVE;
                io.bg4.tile_mode = tm::INACTIVE;
                io.bg1.priority = [3, 7];
                io.bg2.priority = [1, 5];
                io.obj.priority = [2, 4, 6, 8];
            }
            6 => {
                io.bg1.tile_mode = tm::BPP4;
                io.bg2.tile_mode = tm::INACTIVE;
                io.bg3.tile_mode = tm::INACTIVE;
                io.bg4.tile_mode = tm::INACTIVE;
                io.bg1.priority = [2, 5];
                io.obj.priority = [1, 3, 4, 6];
            }
            _ => {
                if !io.extbg {
                    io.bg1.tile_mode = tm::MODE7;
                    io.bg2.tile_mode = tm::INACTIVE;
                    io.bg3.tile_mode = tm::INACTIVE;
                    io.bg4.tile_mode = tm::INACTIVE;
                    // memory::assign(io.bg1.priority, 2): only the first element is assigned
                    io.bg1.priority[0] = 2;
                    io.obj.priority = [1, 3, 4, 5];
                } else {
                    io.bg1.tile_mode = tm::MODE7;
                    io.bg2.tile_mode = tm::MODE7;
                    io.bg3.tile_mode = tm::INACTIVE;
                    io.bg4.tile_mode = tm::INACTIVE;
                    io.bg1.priority[0] = 3;
                    io.bg2.priority = [1, 5];
                    io.obj.priority = [2, 4, 6, 7];
                }
            }
        }
    }

    // ---- object.cpp OAM helpers ----

    pub(crate) fn oam_address_reset(&mut self) {
        self.io.oam_address = self.io.oam_base_address;
        self.oam_set_first_object();
    }

    pub(crate) fn oam_set_first_object(&mut self) {
        self.io.obj.first = if !self.io.oam_priority { 0 } else { (self.io.oam_address >> 2 & 0x7f) as u8 };
    }

    pub(crate) fn read_object(&self, address: u16) -> u8 {
        let objects = &self.objects;
        if address & 0x200 == 0 {
            let n = (address >> 2) as usize; //object#
            match address & 3 {
                0 => objects[n].x as u8,
                1 => objects[n].y.wrapping_sub(1), //-1 => rendering happens one scanline late
                2 => objects[n].character,
                _ => {
                    let o = &objects[n];
                    (o.nameselect as u8)
                        | o.palette << 1
                        | o.priority << 4
                        | (o.hflip as u8) << 6
                        | (o.vflip as u8) << 7
                }
            }
        } else {
            let n = ((address & 0x1f) << 2) as usize; //object#
            ((objects[n].x >> 8) as u8)
                | (objects[n].size as u8) << 1
                | ((objects[n + 1].x >> 8) as u8) << 2
                | (objects[n + 1].size as u8) << 3
                | ((objects[n + 2].x >> 8) as u8) << 4
                | (objects[n + 2].size as u8) << 5
                | ((objects[n + 3].x >> 8) as u8) << 6
                | (objects[n + 3].size as u8) << 7
        }
    }

    pub(crate) fn write_object(&mut self, address: u16, data: u8) {
        let objects = &mut self.objects;
        let d = data as u16;
        if address & 0x200 == 0 {
            let n = (address >> 2) as usize; //object#
            match address & 3 {
                0 => objects[n].x = objects[n].x & 0x100 | d,
                1 => objects[n].y = data.wrapping_add(1), //+1 => rendering happens one scanline late
                2 => objects[n].character = data,
                _ => {
                    let o = &mut objects[n];
                    o.nameselect = data & 1 != 0;
                    o.palette = data >> 1 & 7;
                    o.priority = data >> 4 & 3;
                    o.hflip = data >> 6 & 1 != 0;
                    o.vflip = data >> 7 & 1 != 0;
                }
            }
        } else {
            let n = ((address & 0x1f) << 2) as usize; //object#
            objects[n].x = objects[n].x & 0xff | d << 8 & 0x100;
            objects[n + 1].x = objects[n + 1].x & 0xff | d << 6 & 0x100;
            objects[n + 2].x = objects[n + 2].x & 0xff | d << 4 & 0x100;
            objects[n + 3].x = objects[n + 3].x & 0xff | d << 2 & 0x100;
            objects[n].size = data >> 1 & 1 != 0;
            objects[n + 1].size = data >> 3 & 1 != 0;
            objects[n + 2].size = data >> 5 & 1 != 0;
            objects[n + 3].size = data >> 7 & 1 != 0;
        }
    }
}
