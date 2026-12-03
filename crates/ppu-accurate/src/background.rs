//! Port of bsnes sfc/ppu/background.cpp and mode7.cpp.

use crate::{mode, Ppu};

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct BgIo {
    pub tiledata_address: u16,
    pub screen_address: u16,
    /// uint2
    pub screen_size: u8,
    pub tile_size: bool,
    pub mode: u8,
    pub priority: [u8; 2],
    pub above_enable: bool,
    pub below_enable: bool,
    pub hoffset: u16,
    pub voffset: u16,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Pixel {
    /// 0 = none (transparent)
    pub priority: u8,
    pub palette: u8,
    /// uint3
    pub palette_group: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct BgOutput {
    pub above: Pixel,
    pub below: Pixel,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct BgMosaic {
    pub enable: bool,
    pub hcounter: u16,
    pub hoffset: u16,
    pub pixel: Pixel,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Opt {
    pub hoffset: u16,
    pub voffset: u16,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct BgTile {
    pub address: u16,
    /// uint10
    pub character: u16,
    pub palette: u8,
    pub palette_group: u8,
    pub priority: u8,
    pub hmirror: bool,
    pub vmirror: bool,
    pub data: [u16; 4],
}

#[derive(savestate::Serializable, Clone, Debug)]
pub struct Background {
    pub id: usize,
    pub io: BgIo,
    pub output: BgOutput,
    pub mosaic: BgMosaic,
    pub opt: Opt,
    /// bsnes has 66 entries; 128 here so a 7-bit index can never go out of bounds.
    pub tiles: [BgTile; 128],
    /// uint7
    pub rendering_index: u8,
    /// uint3
    pub pixel_counter: u8,
}

impl Background {
    pub(crate) fn new(id: usize) -> Self {
        Background {
            id,
            io: BgIo::default(),
            output: BgOutput::default(),
            mosaic: BgMosaic::default(),
            opt: Opt::default(),
            tiles: [BgTile::default(); 128],
            rendering_index: 0,
            pixel_counter: 0,
        }
    }

    pub(crate) fn power(&mut self, r: &mut dyn FnMut() -> u64) {
        self.io = BgIo::default();
        self.io.tiledata_address = ((r() & 0x0f) << 12) as u16;
        self.io.screen_address = ((r() & 0xfc) << 8) as u16;
        self.io.screen_size = r() as u8 & 3;
        self.io.tile_size = r() & 1 != 0;
        self.io.above_enable = r() & 1 != 0;
        self.io.below_enable = r() & 1 != 0;
        self.io.hoffset = r() as u16;
        self.io.voffset = r() as u16;

        self.output = BgOutput::default();

        self.mosaic = BgMosaic::default();
        self.mosaic.enable = r() & 1 != 0;
    }
}

/// 13-bit sign extend: --s---nnnnnnnnnn -> ssssssnnnnnnnnnn
#[inline(always)]
fn clip(n: i32) -> i32 {
    if n & 0x2000 != 0 { n | !1023 } else { n & 1023 }
}

#[inline(always)]
fn int13(v: u16) -> i32 {
    ((v as i32) << 19) >> 19
}

impl Ppu {
    #[inline(always)]
    fn bg_hires(&self) -> bool {
        self.io.bg_mode == 5 || self.io.bg_mode == 6
    }

    //H = 0
    pub(crate) fn bg_scanline(&mut self, id: usize) {
        let hires = self.bg_hires() as u32;
        let size = self.mosaic.size as u16;
        let bg = &mut self.bg[id];
        bg.mosaic.hcounter = size;
        bg.mosaic.hoffset = 0;
        bg.rendering_index = 0;
        bg.pixel_counter = (((bg.io.hoffset & 7) as u32) << hires) as u8 & 7;
        bg.opt.hoffset = 0;
        bg.opt.voffset = 0;
    }

    //H = 56
    pub(crate) fn bg_begin(&mut self, id: usize) {
        //remove partial tile columns that have been scrolled offscreen
        let bg = &mut self.bg[id];
        let shift = (bg.pixel_counter as u32) << 1;
        for d in bg.tiles[0].data.iter_mut() {
            *d = ((*d as u32) >> shift) as u16;
        }
    }

    pub(crate) fn bg_fetch_name_table(&mut self, id: usize) {
        let v = self.vcounter();
        if v == 0 {
            return;
        }
        let hires = self.bg_hires();
        let h = self.hcounter();
        let hi = hires as u32;

        let mut name_table_index = ((h >> 5) << hi) as usize;
        let x = (h & !31) >> 2;

        let bgio = self.bg[id].io;
        let mosaic_enable = self.bg[id].mosaic.enable;
        let mut hpixel = x << hi;
        let mut vpixel = v;
        let mut hscroll = bgio.hoffset as u32;
        let vscroll = bgio.voffset as u32;

        if hires {
            hscroll <<= 1;
            if self.io.interlace {
                vpixel = vpixel << 1 | (self.field() && !mosaic_enable) as u32;
            }
        }
        if mosaic_enable {
            vpixel = vpixel.wrapping_sub(self.mosaic_voffset() << (hires && self.io.interlace) as u32);
        }

        let bg_mode = self.io.bg_mode;
        let opt = self.bg[2].opt;
        let tmode = bgio.mode as u32;
        let character_mask = (self.vram_mask as u32) >> (3 + tmode);
        let character_index = (bgio.tiledata_address as u32) >> (3 + tmode);
        let palette_offset = if bg_mode == 0 { (id as u32) << 5 } else { 0 };
        let palette_size = 2u32 << tmode;

        let mut repeated = false;
        loop {
            let mut hoffset = hpixel.wrapping_add(hscroll);
            let mut voffset = vpixel.wrapping_add(vscroll);

            if bg_mode == 2 || bg_mode == 4 || bg_mode == 6 {
                let hlookup = opt.hoffset as u32;
                let vlookup = opt.voffset as u32;
                let valid = 1u32 << (13 + id);

                if bg_mode == 4 {
                    if hlookup & valid != 0 {
                        if hlookup & 0x8000 == 0 {
                            hoffset = hpixel.wrapping_add(hlookup & !7).wrapping_add(hscroll & 7);
                        } else {
                            voffset = vpixel.wrapping_add(hlookup);
                        }
                    }
                } else {
                    if hlookup & valid != 0 {
                        hoffset = hpixel.wrapping_add(hlookup & !7).wrapping_add(hscroll & 7);
                    }
                    if vlookup & valid != 0 {
                        voffset = vpixel.wrapping_add(vlookup);
                    }
                }
            }

            let width = 256u32 << hi;
            let ss0 = (bgio.screen_size & 1) as u32;
            let ss1 = (bgio.screen_size >> 1 & 1) as u32;
            let hsize = (width << (bgio.tile_size as u32)) << ss0;
            let vsize = (width << (bgio.tile_size as u32)) << ss1;

            hoffset &= hsize - 1;
            voffset &= vsize - 1;

            let vtiles = 3 + bgio.tile_size as u32;
            let htiles = if !hires { vtiles } else { 4 };

            let htile = hoffset >> htiles;
            let vtile = voffset >> vtiles;

            let hscreen = if ss0 != 0 { 32u32 << 5 } else { 0 };
            let vscreen = if ss1 != 0 { 32u32 << (5 + ss0) } else { 0 };

            let mut offset = ((htile & 31) | (vtile & 31) << 5) as u16;
            if htile & 0x20 != 0 {
                offset = offset.wrapping_add(hscreen as u16);
            }
            if vtile & 0x20 != 0 {
                offset = offset.wrapping_add(vscreen as u16);
            }

            let address = bgio.screen_address.wrapping_add(offset);
            let attributes = self.vram_at(address as u32);

            let tile = &mut self.bg[id].tiles[name_table_index & 127];
            tile.character = attributes & 0x03ff;
            tile.palette_group = (attributes >> 10 & 7) as u8;
            tile.priority = bgio.priority[(attributes >> 13 & 1) as usize];
            tile.hmirror = attributes & 0x4000 != 0;
            tile.vmirror = attributes & 0x8000 != 0;

            if htiles == 4 && (hoffset & 8 != 0) != tile.hmirror {
                tile.character = (tile.character + 1) & 0x3ff;
            }
            if vtiles == 4 && (voffset & 8 != 0) != tile.vmirror {
                tile.character = (tile.character + 16) & 0x3ff;
            }

            let origin = ((tile.character as u32 + character_index) & character_mask) as u16;

            if tile.vmirror {
                voffset ^= 7;
            }
            tile.address = ((origin as u32) << (3 + tmode)).wrapping_add(voffset & 7) as u16;

            tile.palette = palette_offset.wrapping_add((tile.palette_group as u32) << palette_size) as u8;

            name_table_index += 1;
            if hires && !repeated {
                repeated = true;
                hpixel += 8;
                continue;
            }
            break;
        }
    }

    pub(crate) fn bg_fetch_offset(&mut self, id: usize, y: u32) {
        if self.vcounter() == 0 {
            return;
        }
        let hires = self.bg_hires();
        let character_index = self.hcounter() >> 5;
        let x = character_index << 3;
        let bgio = self.bg[id].io;

        let hoffset = x.wrapping_add(bgio.hoffset as u32 & !7);
        let voffset = y.wrapping_add(bgio.voffset as u32);

        let vtiles = 3 + bgio.tile_size as u32;
        let htiles = if !hires { vtiles } else { 3 };

        let htile = hoffset >> htiles;
        let vtile = voffset >> vtiles;

        let ss0 = (bgio.screen_size & 1) as u32;
        let ss1 = (bgio.screen_size >> 1 & 1) as u32;
        let hscreen = if ss0 != 0 { 32u32 << 5 } else { 0 };
        let vscreen = if ss1 != 0 { 32u32 << (5 + ss0) } else { 0 };

        let mut offset = ((htile & 31) | (vtile & 31) << 5) as u16;
        if htile & 0x20 != 0 {
            offset = offset.wrapping_add(hscreen as u16);
        }
        if vtile & 0x20 != 0 {
            offset = offset.wrapping_add(vscreen as u16);
        }

        let address = bgio.screen_address.wrapping_add(offset);
        let data = self.vram_at(address as u32);
        if y == 0 {
            self.bg[id].opt.hoffset = data;
        }
        if y == 8 {
            self.bg[id].opt.voffset = data;
        }
    }

    pub(crate) fn bg_fetch_character(&mut self, id: usize, index: usize, half: bool) {
        if self.vcounter() == 0 {
            return;
        }
        let hires = self.bg_hires() as u32;
        let character_index = (((self.hcounter() >> 5) << hires) + half as u32) as usize;

        let tile = self.bg[id].tiles[character_index & 127];
        let mut data = self.vram_at(tile.address as u32 + ((index as u32) << 3));

        //reverse bits so that the lowest bit is the left-most pixel
        if !tile.hmirror {
            data = data >> 4 & 0x0f0f | data << 4 & 0xf0f0;
            data = data >> 2 & 0x3333 | data << 2 & 0xcccc;
            data = data >> 1 & 0x5555 | data << 1 & 0xaaaa;
        }

        //interleave two bitplanes for faster planar decoding later
        let lo = (data & 0xff) as u64;
        let hi = (data >> 8) as u64;
        let a = ((lo.wrapping_mul(0x0101010101010101) & 0x8040201008040201).wrapping_mul(0x0102040810204081) >> 49) & 0x5555;
        let b = ((hi.wrapping_mul(0x0101010101010101) & 0x8040201008040201).wrapping_mul(0x0102040810204081) >> 48) & 0xaaaa;
        self.bg[id].tiles[character_index & 127].data[index] = (a | b) as u16;
    }

    /// `run(screen)`: `below` = Screen::Below (1), otherwise Screen::Above (0).
    #[inline(always)]
    pub(crate) fn bg_run(&mut self, id: usize, below: bool) {
        if self.vcounter() == 0 {
            return;
        }
        let hires = self.bg_hires();

        if below {
            let bg = &mut self.bg[id];
            bg.output.above.priority = 0;
            bg.output.below.priority = 0;
            if !hires {
                return;
            }
        }

        if self.bg[id].io.mode == mode::MODE7 {
            return self.bg_run_mode7(id);
        }

        let x = (self.hcounter() - 56) >> 2;
        let mosaic_size = self.mosaic.size as u16;
        let bg = &mut self.bg[id];
        let m = bg.io.mode;
        let tile = &mut bg.tiles[bg.rendering_index as usize & 127];
        let mut color: u8 = 0;
        if m >= mode::BPP2 {
            color |= (tile.data[0] & 3) as u8;
        }
        tile.data[0] >>= 2;
        if m >= mode::BPP4 {
            color |= ((tile.data[1] & 3) as u8) << 2;
        }
        tile.data[1] >>= 2;
        if m >= mode::BPP8 {
            color |= ((tile.data[2] & 3) as u8) << 4;
        }
        tile.data[2] >>= 2;
        if m >= mode::BPP8 {
            color |= ((tile.data[3] & 3) as u8) << 6;
        }
        tile.data[3] >>= 2;

        let mut pixel = Pixel {
            priority: tile.priority,
            palette: if color != 0 { tile.palette.wrapping_add(color) } else { 0 },
            palette_group: tile.palette_group,
        };
        bg.pixel_counter = (bg.pixel_counter + 1) & 7;
        if bg.pixel_counter == 0 {
            bg.rendering_index = (bg.rendering_index + 1) & 127;
        }

        let primary = !hires || below;
        if x == 0 && primary {
            bg.mosaic.hcounter = mosaic_size;
            bg.mosaic.pixel = pixel;
        } else if primary && {
            bg.mosaic.hcounter = bg.mosaic.hcounter.wrapping_sub(1);
            bg.mosaic.hcounter == 0
        } {
            bg.mosaic.hcounter = mosaic_size;
            bg.mosaic.pixel = pixel;
        } else if bg.mosaic.enable {
            pixel = bg.mosaic.pixel;
        }
        if pixel.palette == 0 {
            return;
        }

        if (!hires || !below) && bg.io.above_enable {
            bg.output.above = pixel;
        }
        if (!hires || below) && bg.io.below_enable {
            bg.output.below = pixel;
        }
    }

    fn bg_run_mode7(&mut self, id: usize) {
        let io = &self.io;
        let a = io.m7a as i16 as i32;
        let b = io.m7b as i16 as i32;
        let c = io.m7c as i16 as i32;
        let d = io.m7d as i16 as i32;

        let hcenter = int13(io.m7x);
        let vcenter = int13(io.m7y);
        let hoffset = int13(io.hoffset_mode7);
        let voffset = int13(io.voffset_mode7);
        let hflip = io.hflip_mode7;
        let vflip = io.vflip_mode7;
        let repeat = io.repeat_mode7;

        let mut y = self.vcounter();
        if self.bg[0].mosaic.enable {
            //BG2 vertical mosaic uses BG1 mosaic enable
            y = y.wrapping_sub(self.mosaic_voffset());
        }
        let mosaic_size = self.mosaic.size as u16;

        let bg = &mut self.bg[id];
        let mut x = bg.mosaic.hoffset as u32;
        if !bg.mosaic.enable {
            bg.mosaic.hoffset = bg.mosaic.hoffset.wrapping_add(1);
        } else {
            bg.mosaic.hcounter = bg.mosaic.hcounter.wrapping_sub(1);
            if bg.mosaic.hcounter == 0 {
                bg.mosaic.hcounter = mosaic_size;
                bg.mosaic.hoffset = bg.mosaic.hoffset.wrapping_add(mosaic_size);
            }
        }

        if hflip {
            x = 255u32.wrapping_sub(x);
        }
        if vflip {
            y = 255u32.wrapping_sub(y);
        }

        let ch = clip(hoffset - hcenter);
        let cv = clip(voffset - vcenter);
        //note: `b * y` and `a * x` are int * uint (unsigned) in bsnes; the
        //final `>> 8` is therefore a logical shift.
        let origin_x = ((a.wrapping_mul(ch) & !63) as u32)
            .wrapping_add((b.wrapping_mul(cv) & !63) as u32)
            .wrapping_add((b as u32).wrapping_mul(y) & !63)
            .wrapping_add((hcenter << 8) as u32);
        let origin_y = ((c.wrapping_mul(ch) & !63) as u32)
            .wrapping_add((d.wrapping_mul(cv) & !63) as u32)
            .wrapping_add((d as u32).wrapping_mul(y) & !63)
            .wrapping_add((vcenter << 8) as u32);

        let pixel_x = origin_x.wrapping_add((a as u32).wrapping_mul(x)) >> 8;
        let pixel_y = origin_y.wrapping_add((c as u32).wrapping_mul(x)) >> 8;
        let palette_address = ((pixel_y & 7) << 3 | (pixel_x & 7)) as u32;

        let tile_x = (pixel_x >> 3) & 127;
        let tile_y = (pixel_y >> 3) & 127;
        let tile_address = tile_y << 7 | tile_x;

        let out_of_bounds = (pixel_x | pixel_y) & !1023 != 0;

        let tile = if repeat == 3 && out_of_bounds { 0 } else { self.vram_at(tile_address) as u8 as u32 };
        let mut palette = if repeat == 2 && out_of_bounds {
            0u8
        } else {
            (self.vram_at(tile << 6 | palette_address) >> 8) as u8
        };

        let bg = &mut self.bg[id];
        let priority = if id == 0 {
            bg.io.priority[0]
        } else {
            let p = bg.io.priority[(palette >> 7) as usize];
            palette &= 0x7f;
            p
        };

        if palette == 0 {
            return;
        }

        if bg.io.above_enable {
            bg.output.above = Pixel { priority, palette, palette_group: 0 };
        }
        if bg.io.below_enable {
            bg.output.below = Pixel { priority, palette, palette_group: 0 };
        }
    }
}
