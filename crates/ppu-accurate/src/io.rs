//! Port of bsnes sfc/ppu/io.cpp.

use crate::{mode, CpuView, Ppu};

impl Ppu {
    /// Latch counters at explicit positions (light guns).
    pub fn latch_counters_at(&mut self, hcounter: u32, vcounter: u32) {
        self.io.hcounter = hcounter as u16;
        self.io.vcounter = vcounter as u16;
        self.latch.counters = true;
    }

    /// bsnes `PPU::latchCounters()`: synchronize, then latch the PPU's own hdot/vcounter.
    pub fn latch_counters(&mut self, _cpu: &CpuView) {
        self.run(); // cpu.synchronizePPU()
        self.io.hcounter = self.counter.hdot() as u16;
        self.io.vcounter = self.counter.vcounter() as u16;
        self.latch.counters = true;
    }

    #[inline]
    fn address_vram(&self) -> u16 {
        let address = self.io.vram_address;
        match self.io.vram_mapping & 3 {
            0 => address,
            1 => address & 0xff00 | address << 3 & 0x00f8 | address >> 5 & 7,
            2 => address & 0xfe00 | address << 3 & 0x01f8 | address >> 6 & 7,
            _ => address & 0xfc00 | address << 3 & 0x03f8 | address >> 7 & 7,
        }
    }

    #[inline]
    fn rendering(&self) -> bool {
        !self.io.display_disable && self.vcounter() < self.vdisp()
    }

    fn read_vram(&self) -> u16 {
        if self.rendering() {
            return 0x0000;
        }
        self.vram_at(self.address_vram() as u32)
    }

    fn write_vram(&mut self, byte: bool, data: u8) {
        if self.rendering() {
            return;
        }
        let address = (self.address_vram() & self.vram_mask) as usize;
        let w = &mut self.vram[address];
        if !byte {
            *w = *w & 0xff00 | data as u16;
        } else {
            *w = *w & 0x00ff | (data as u16) << 8;
        }
    }

    fn read_oam(&self, mut addr: u16) -> u8 {
        if self.rendering() {
            addr = self.latch.oam_address;
        }
        self.obj.oam_read(addr & 0x3ff)
    }

    fn write_oam(&mut self, mut addr: u16, data: u8) {
        if self.rendering() {
            addr = self.latch.oam_address;
        }
        self.obj.oam_write(addr & 0x3ff, data);
    }

    #[inline]
    fn cgram_busy(&self) -> bool {
        let v = self.vcounter();
        let h = self.hcounter();
        !self.io.display_disable && v > 0 && v < self.vdisp() && (88..1096).contains(&h)
    }

    fn read_cgram(&self, byte: bool, mut addr: u8) -> u8 {
        if self.cgram_busy() {
            addr = self.latch.cgram_address;
        }
        (self.screen.cgram[addr as usize] >> if byte { 8 } else { 0 }) as u8
    }

    fn write_cgram(&mut self, mut addr: u8, data: u16) {
        if self.cgram_busy() {
            addr = self.latch.cgram_address;
        }
        self.screen.cgram[addr as usize] = data & 0x7fff;
    }

    #[inline]
    fn mpy(&self) -> u32 {
        ((self.io.m7a as i16 as i32) * ((self.io.m7b >> 8) as i8 as i32)) as u32 & 0xff_ffff
    }

    /// $2100-$213F read. `addr` is the full bus address; `data` is the CPU MDR.
    pub fn read_io(&mut self, addr: u32, data: u8, cpu: &CpuView) -> u8 {
        self.run(); // cpu.synchronizePPU()

        match addr & 0xffff {
            0x2104 | 0x2105 | 0x2106 | 0x2108 | 0x2109 | 0x210a | 0x2114 | 0x2115 | 0x2116 | 0x2118
            | 0x2119 | 0x211a | 0x2124 | 0x2125 | 0x2126 | 0x2128 | 0x2129 | 0x212a => self.ppu1.mdr,

            //MPYL
            0x2134 => {
                self.ppu1.mdr = self.mpy() as u8;
                self.ppu1.mdr
            }
            //MPYM
            0x2135 => {
                self.ppu1.mdr = (self.mpy() >> 8) as u8;
                self.ppu1.mdr
            }
            //MPYH
            0x2136 => {
                self.ppu1.mdr = (self.mpy() >> 16) as u8;
                self.ppu1.mdr
            }
            //SLHV
            0x2137 => {
                if cpu.pio & 0x80 != 0 {
                    self.latch_counters(cpu);
                }
                data //CPU MDR
            }
            //OAMDATAREAD
            0x2138 => {
                let a = self.io.oam_address;
                self.io.oam_address = a.wrapping_add(1) & 0x3ff;
                self.ppu1.mdr = self.read_oam(a);
                self.obj_set_first_sprite();
                self.ppu1.mdr
            }
            //VMDATALREAD
            0x2139 => {
                self.ppu1.mdr = self.latch.vram as u8;
                if !self.io.vram_increment_mode {
                    self.latch.vram = self.read_vram();
                    self.io.vram_address = self.io.vram_address.wrapping_add(self.io.vram_increment_size);
                }
                self.ppu1.mdr
            }
            //VMDATAHREAD
            0x213a => {
                self.ppu1.mdr = (self.latch.vram >> 8) as u8;
                if self.io.vram_increment_mode {
                    self.latch.vram = self.read_vram();
                    self.io.vram_address = self.io.vram_address.wrapping_add(self.io.vram_increment_size);
                }
                self.ppu1.mdr
            }
            //CGDATAREAD
            0x213b => {
                let l = self.io.cgram_address_latch;
                self.io.cgram_address_latch = !l;
                if !l {
                    self.ppu2.mdr = self.read_cgram(false, self.io.cgram_address);
                } else {
                    let a = self.io.cgram_address;
                    self.io.cgram_address = a.wrapping_add(1);
                    self.ppu2.mdr &= 0x80;
                    self.ppu2.mdr |= self.read_cgram(true, a) & 0x7f;
                }
                self.ppu2.mdr
            }
            //OPHCT
            0x213c => {
                let l = self.latch.hcounter;
                self.latch.hcounter = !l;
                if !l {
                    self.ppu2.mdr = self.io.hcounter as u8;
                } else {
                    self.ppu2.mdr &= 0xfe;
                    self.ppu2.mdr |= (self.io.hcounter >> 8 & 1) as u8;
                }
                self.ppu2.mdr
            }
            //OPVCT
            0x213d => {
                let l = self.latch.vcounter;
                self.latch.vcounter = !l;
                if !l {
                    self.ppu2.mdr = self.io.vcounter as u8;
                } else {
                    self.ppu2.mdr &= 0xfe;
                    self.ppu2.mdr |= (self.io.vcounter >> 8 & 1) as u8;
                }
                self.ppu2.mdr
            }
            //STAT77
            0x213e => {
                self.ppu1.mdr &= 1 << 4;
                self.ppu1.mdr |= self.ppu1.version;
                self.ppu1.mdr |= (self.obj.io.range_over as u8) << 6;
                self.ppu1.mdr |= (self.obj.io.time_over as u8) << 7;
                self.ppu1.mdr
            }
            //STAT78
            0x213f => {
                self.latch.hcounter = false;
                self.latch.vcounter = false;
                self.ppu2.mdr &= 1 << 5;
                self.ppu2.mdr |= self.ppu2.version;
                self.ppu2.mdr |= (!self.ntsc() as u8) << 4; //0 = NTSC, 1 = PAL
                if cpu.pio & 0x80 == 0 {
                    self.ppu2.mdr |= 1 << 6;
                } else {
                    self.ppu2.mdr |= (self.latch.counters as u8) << 6;
                    self.latch.counters = false;
                }
                self.ppu2.mdr |= (self.field() as u8) << 7;
                self.ppu2.mdr
            }
            _ => data,
        }
    }

    /// $2100-$213F write.
    pub fn write_io(&mut self, addr: u32, data: u8, _cpu: &CpuView) {
        self.run(); // cpu.synchronizePPU()

        let bit = |n: u32| data >> n & 1 != 0;
        match addr & 0xffff {
            //INIDISP
            0x2100 => {
                if self.io.display_disable && self.vcounter() == self.vdisp() {
                    self.obj_address_reset();
                }
                self.io.display_brightness = data & 15;
                self.io.display_disable = bit(7);
            }
            //OBSEL
            0x2101 => {
                self.obj.io.tiledata_address = ((data & 7) as u16) << 13;
                self.obj.io.nameselect = data >> 3 & 3;
                self.obj.io.base_size = data >> 5 & 7;
            }
            //OAMADDL
            0x2102 => {
                self.io.oam_base_address = (self.io.oam_base_address & 0x0200) | (data as u16) << 1;
                self.obj_address_reset();
            }
            //OAMADDH
            0x2103 => {
                self.io.oam_base_address = ((data & 1) as u16) << 9 | (self.io.oam_base_address & 0x01fe);
                self.io.oam_priority = data & 0x80 != 0;
                self.obj_address_reset();
            }
            //OAMDATA
            0x2104 => {
                let latch_bit = self.io.oam_address & 1 != 0;
                let address = self.io.oam_address;
                self.io.oam_address = address.wrapping_add(1) & 0x3ff;
                if !latch_bit {
                    self.latch.oam = data;
                }
                if address & 0x200 != 0 {
                    self.write_oam(address, data);
                } else if latch_bit {
                    self.write_oam(address & !1, self.latch.oam);
                    self.write_oam((address & !1) + 1, data);
                }
                self.obj_set_first_sprite();
            }
            //BGMODE
            0x2105 => {
                self.io.bg_mode = data & 7;
                self.io.bg_priority = bit(3);
                self.bg[0].io.tile_size = bit(4);
                self.bg[1].io.tile_size = bit(5);
                self.bg[2].io.tile_size = bit(6);
                self.bg[3].io.tile_size = bit(7);
                self.update_video_mode();
            }
            //MOSAIC
            0x2106 => {
                let mosaic_enable = self.mosaic_enable();
                for i in 0..4 {
                    self.bg[i].mosaic.enable = bit(i as u32);
                }
                self.mosaic.size = (data >> 4 & 15) + 1;
                if !mosaic_enable && self.mosaic_enable() {
                    //mosaic vcounter is reloaded when mosaic becomes enabled
                    self.mosaic.vcounter = (self.mosaic.size + 1) & 31;
                }
            }
            //BG1SC..BG4SC
            0x2107..=0x210a => {
                let bg = &mut self.bg[(addr & 0xffff) as usize - 0x2107];
                bg.io.screen_size = data & 3;
                bg.io.screen_address = ((data >> 2) as u16) << 10;
            }
            //BG12NBA
            0x210b => {
                self.bg[0].io.tiledata_address = ((data & 15) as u16) << 12;
                self.bg[1].io.tiledata_address = ((data >> 4) as u16) << 12;
            }
            //BG34NBA
            0x210c => {
                self.bg[2].io.tiledata_address = ((data & 15) as u16) << 12;
                self.bg[3].io.tiledata_address = ((data >> 4) as u16) << 12;
            }
            //BG1HOFS
            0x210d => {
                self.io.hoffset_mode7 = (data as u16) << 8 | self.latch.mode7 as u16;
                self.latch.mode7 = data;
                self.write_hofs(0, data);
            }
            //BG1VOFS
            0x210e => {
                self.io.voffset_mode7 = (data as u16) << 8 | self.latch.mode7 as u16;
                self.latch.mode7 = data;
                self.write_vofs(0, data);
            }
            0x210f => self.write_hofs(1, data),
            0x2110 => self.write_vofs(1, data),
            0x2111 => self.write_hofs(2, data),
            0x2112 => self.write_vofs(2, data),
            0x2113 => self.write_hofs(3, data),
            0x2114 => self.write_vofs(3, data),
            //VMAIN
            0x2115 => {
                const SIZE: [u16; 4] = [1, 32, 128, 128];
                self.io.vram_increment_size = SIZE[(data & 3) as usize];
                self.io.vram_mapping = data >> 2 & 3;
                self.io.vram_increment_mode = bit(7);
            }
            //VMADDL
            0x2116 => {
                self.io.vram_address = self.io.vram_address & 0xff00 | data as u16;
                self.latch.vram = self.read_vram();
            }
            //VMADDH
            0x2117 => {
                self.io.vram_address = self.io.vram_address & 0x00ff | (data as u16) << 8;
                self.latch.vram = self.read_vram();
            }
            //VMDATAL
            0x2118 => {
                self.write_vram(false, data);
                if !self.io.vram_increment_mode {
                    self.io.vram_address = self.io.vram_address.wrapping_add(self.io.vram_increment_size);
                }
            }
            //VMDATAH
            0x2119 => {
                self.write_vram(true, data);
                if self.io.vram_increment_mode {
                    self.io.vram_address = self.io.vram_address.wrapping_add(self.io.vram_increment_size);
                }
            }
            //M7SEL
            0x211a => {
                self.io.hflip_mode7 = bit(0);
                self.io.vflip_mode7 = bit(1);
                self.io.repeat_mode7 = data >> 6 & 3;
            }
            //M7A..M7Y
            0x211b..=0x2120 => {
                let v = (data as u16) << 8 | self.latch.mode7 as u16;
                self.latch.mode7 = data;
                match addr & 0xffff {
                    0x211b => self.io.m7a = v,
                    0x211c => self.io.m7b = v,
                    0x211d => self.io.m7c = v,
                    0x211e => self.io.m7d = v,
                    0x211f => self.io.m7x = v,
                    _ => self.io.m7y = v,
                }
            }
            //CGADD
            0x2121 => {
                self.io.cgram_address = data;
                self.io.cgram_address_latch = false;
            }
            //CGDATA
            0x2122 => {
                let l = self.io.cgram_address_latch;
                self.io.cgram_address_latch = !l;
                if !l {
                    self.latch.cgram = data;
                } else {
                    let a = self.io.cgram_address;
                    self.io.cgram_address = a.wrapping_add(1);
                    self.write_cgram(a, ((data & 0x7f) as u16) << 8 | self.latch.cgram as u16);
                }
            }
            //W12SEL, W34SEL, WOBJSEL
            0x2123..=0x2125 => {
                let base = ((addr & 0xffff) - 0x2123) as usize * 2;
                for k in 0..2 {
                    let d = data >> (k * 4);
                    let (one_invert, one_enable, two_invert, two_enable) =
                        (d & 1 != 0, d >> 1 & 1 != 0, d >> 2 & 1 != 0, d >> 3 & 1 != 0);
                    if base + k < 5 {
                        let l = &mut self.window.io.layer[base + k];
                        l.one_invert = one_invert;
                        l.one_enable = one_enable;
                        l.two_invert = two_invert;
                        l.two_enable = two_enable;
                    } else {
                        let c = &mut self.window.io.col;
                        c.one_invert = one_invert;
                        c.one_enable = one_enable;
                        c.two_invert = two_invert;
                        c.two_enable = two_enable;
                    }
                }
            }
            //WH0..WH3
            0x2126 => self.window.io.one_left = data,
            0x2127 => self.window.io.one_right = data,
            0x2128 => self.window.io.two_left = data,
            0x2129 => self.window.io.two_right = data,
            //WBGLOG
            0x212a => {
                for i in 0..4 {
                    self.window.io.layer[i].mask = data >> (i * 2) & 3;
                }
            }
            //WOBJLOG
            0x212b => {
                self.window.io.layer[4].mask = data & 3;
                self.window.io.col.mask = data >> 2 & 3;
            }
            //TM
            0x212c => {
                for i in 0..4 {
                    self.bg[i].io.above_enable = bit(i as u32);
                }
                self.obj.io.above_enable = bit(4);
            }
            //TS
            0x212d => {
                for i in 0..4 {
                    self.bg[i].io.below_enable = bit(i as u32);
                }
                self.obj.io.below_enable = bit(4);
            }
            //TMW
            0x212e => {
                for i in 0..5 {
                    self.window.io.layer[i].above_enable = bit(i as u32);
                }
            }
            //TSW
            0x212f => {
                for i in 0..5 {
                    self.window.io.layer[i].below_enable = bit(i as u32);
                }
            }
            //CGWSEL
            0x2130 => {
                self.screen.io.direct_color = bit(0);
                self.screen.io.blend_mode = bit(1);
                self.window.io.col.below_mask = data >> 4 & 3;
                self.window.io.col.above_mask = data >> 6 & 3;
            }
            //CGADDSUB
            0x2131 => {
                for i in 0..6 {
                    self.screen.io.color_enable[i] = bit(i as u32);
                }
                self.screen.io.color_halve = bit(6);
                self.screen.io.color_mode = bit(7);
            }
            //COLDATA
            0x2132 => {
                if data & 0x20 != 0 {
                    self.screen.io.color_red = data & 0x1f;
                }
                if data & 0x40 != 0 {
                    self.screen.io.color_green = data & 0x1f;
                }
                if data & 0x80 != 0 {
                    self.screen.io.color_blue = data & 0x1f;
                }
            }
            //SETINI
            0x2133 => {
                self.io.interlace = bit(0);
                self.obj.io.interlace = bit(1);
                self.io.overscan = bit(2);
                self.io.pseudo_hires = bit(3);
                self.io.extbg = bit(6);
                self.update_video_mode();
            }
            _ => {}
        }
    }

    fn write_hofs(&mut self, id: usize, data: u8) {
        self.bg[id].io.hoffset =
            (data as u16) << 8 | (self.latch.bgofs_ppu1 & !7) as u16 | (self.latch.bgofs_ppu2 & 7) as u16;
        self.latch.bgofs_ppu1 = data;
        self.latch.bgofs_ppu2 = data & 7;
    }

    fn write_vofs(&mut self, id: usize, data: u8) {
        self.bg[id].io.voffset = (data as u16) << 8 | self.latch.bgofs_ppu1 as u16;
        self.latch.bgofs_ppu1 = data;
    }

    pub(crate) fn update_video_mode(&mut self) {
        use mode::*;
        self.display.vdisp = if !self.io.overscan { 225 } else { 240 };

        fn set(bg: &mut crate::Background, m: u8, p: &[u8]) {
            bg.io.mode = m;
            for (i, &v) in p.iter().enumerate() {
                bg.io.priority[i] = v;
            }
        }
        let obj = |s: &mut Self, p: [u8; 4]| s.obj.io.priority = p;

        match self.io.bg_mode {
            0 => {
                set(&mut self.bg[0], BPP2, &[8, 11]);
                set(&mut self.bg[1], BPP2, &[7, 10]);
                set(&mut self.bg[2], BPP2, &[2, 5]);
                set(&mut self.bg[3], BPP2, &[1, 4]);
                obj(self, [3, 6, 9, 12]);
            }
            1 => {
                set(&mut self.bg[0], BPP4, &[]);
                set(&mut self.bg[1], BPP4, &[]);
                set(&mut self.bg[2], BPP2, &[]);
                set(&mut self.bg[3], INACTIVE, &[]);
                if self.io.bg_priority {
                    set(&mut self.bg[0], BPP4, &[5, 8]);
                    set(&mut self.bg[1], BPP4, &[4, 7]);
                    set(&mut self.bg[2], BPP2, &[1, 10]);
                    obj(self, [2, 3, 6, 9]);
                } else {
                    set(&mut self.bg[0], BPP4, &[6, 9]);
                    set(&mut self.bg[1], BPP4, &[5, 8]);
                    set(&mut self.bg[2], BPP2, &[1, 3]);
                    obj(self, [2, 4, 7, 10]);
                }
            }
            2 => {
                set(&mut self.bg[0], BPP4, &[3, 7]);
                set(&mut self.bg[1], BPP4, &[1, 5]);
                set(&mut self.bg[2], INACTIVE, &[]);
                set(&mut self.bg[3], INACTIVE, &[]);
                obj(self, [2, 4, 6, 8]);
            }
            3 => {
                set(&mut self.bg[0], BPP8, &[3, 7]);
                set(&mut self.bg[1], BPP4, &[1, 5]);
                set(&mut self.bg[2], INACTIVE, &[]);
                set(&mut self.bg[3], INACTIVE, &[]);
                obj(self, [2, 4, 6, 8]);
            }
            4 => {
                set(&mut self.bg[0], BPP8, &[3, 7]);
                set(&mut self.bg[1], BPP2, &[1, 5]);
                set(&mut self.bg[2], INACTIVE, &[]);
                set(&mut self.bg[3], INACTIVE, &[]);
                obj(self, [2, 4, 6, 8]);
            }
            5 => {
                set(&mut self.bg[0], BPP4, &[3, 7]);
                set(&mut self.bg[1], BPP2, &[1, 5]);
                set(&mut self.bg[2], INACTIVE, &[]);
                set(&mut self.bg[3], INACTIVE, &[]);
                obj(self, [2, 4, 6, 8]);
            }
            6 => {
                set(&mut self.bg[0], BPP4, &[2, 5]);
                set(&mut self.bg[1], INACTIVE, &[]);
                set(&mut self.bg[2], INACTIVE, &[]);
                set(&mut self.bg[3], INACTIVE, &[]);
                obj(self, [1, 3, 4, 6]);
            }
            _ => {
                if !self.io.extbg {
                    set(&mut self.bg[0], MODE7, &[2]);
                    set(&mut self.bg[1], INACTIVE, &[]);
                    set(&mut self.bg[2], INACTIVE, &[]);
                    set(&mut self.bg[3], INACTIVE, &[]);
                    obj(self, [1, 3, 4, 5]);
                } else {
                    set(&mut self.bg[0], MODE7, &[3]);
                    set(&mut self.bg[1], MODE7, &[1, 5]);
                    set(&mut self.bg[2], INACTIVE, &[]);
                    set(&mut self.bg[3], INACTIVE, &[]);
                    obj(self, [2, 4, 6, 7]);
                }
            }
        }
    }
}
