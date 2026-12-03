//! Port of bsnes sfc/ppu/object.cpp and oam.cpp.
//! (`Object::fetch()` lives in lib.rs as part of the scanline state machine.)

use crate::Ppu;

/// `PPU::OAM::Object`
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct OamObject {
    /// uint9
    pub x: u16,
    pub y: u8,
    pub character: u8,
    pub nameselect: bool,
    pub vflip: bool,
    pub hflip: bool,
    /// uint2
    pub priority: u8,
    /// uint3
    pub palette: u8,
    pub size: bool,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct ObjIo {
    pub above_enable: bool,
    pub below_enable: bool,
    pub interlace: bool,
    /// uint3
    pub base_size: u8,
    /// uint2
    pub nameselect: u8,
    pub tiledata_address: u16,
    /// uint7
    pub first_sprite: u8,
    pub priority: [u8; 4],
    pub time_over: bool,
    pub range_over: bool,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Item {
    pub valid: bool,
    /// uint7
    pub index: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct ObjTile {
    pub valid: bool,
    /// uint9
    pub x: u16,
    /// uint2
    pub priority: u8,
    pub palette: u8,
    pub hflip: bool,
    pub data: u32,
}

#[derive(savestate::Serializable, Clone, Copy, Debug)]
pub struct State {
    pub x: u32,
    pub y: u32,
    pub item_count: u32,
    pub tile_count: u32,
    pub active: bool,
    pub item: [[Item; 32]; 2],
    pub tile: [[ObjTile; 34]; 2],
}

impl Default for State {
    fn default() -> Self {
        State {
            x: 0,
            y: 0,
            item_count: 0,
            tile_count: 0,
            active: false,
            item: [[Item::default(); 32]; 2],
            tile: [[ObjTile::default(); 34]; 2],
        }
    }
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct ObjPixel {
    /// 0 = none (transparent)
    pub priority: u8,
    pub palette: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct ObjOutput {
    pub above: ObjPixel,
    pub below: ObjPixel,
}

/// `PPU::Object`
#[derive(savestate::Serializable, Clone, Debug)]
pub struct Object {
    pub oam: [OamObject; 128],
    pub io: ObjIo,
    /// latch.firstSprite (uint7)
    pub latch_first_sprite: u8,
    pub t: State,
    pub output: ObjOutput,
}

impl Default for Object {
    fn default() -> Self {
        Object {
            oam: [OamObject::default(); 128],
            io: ObjIo::default(),
            latch_first_sprite: 0,
            t: State::default(),
            output: ObjOutput::default(),
        }
    }
}

impl Object {
    pub(crate) fn power(&mut self, r: &mut dyn FnMut() -> u64) {
        self.oam = [OamObject::default(); 128];
        self.t = State::default();

        self.io.above_enable = r() & 1 != 0;
        self.io.below_enable = r() & 1 != 0;
        self.io.interlace = r() & 1 != 0;

        self.io.base_size = r() as u8 & 7;
        self.io.nameselect = r() as u8 & 3;
        self.io.tiledata_address = ((r() & 7) << 13) as u16;
        self.io.first_sprite = 0;

        self.io.priority = [0; 4];

        self.io.time_over = false;
        self.io.range_over = false;

        self.latch_first_sprite = 0;
        self.output = ObjOutput::default();
    }

    /// `OAM::read`
    pub fn oam_read(&self, address: u16) -> u8 {
        let address = address & 0x3ff;
        if address & 0x200 == 0 {
            let o = &self.oam[(address >> 2) as usize];
            match address & 3 {
                0 => o.x as u8,
                1 => o.y,
                2 => o.character,
                _ => {
                    (o.nameselect as u8) | o.palette << 1 | o.priority << 4 | (o.hflip as u8) << 6 | (o.vflip as u8) << 7
                }
            }
        } else {
            let n = ((address & 0x1f) << 2) as usize;
            let o = &self.oam;
            ((o[n].x >> 8) as u8)
                | (o[n].size as u8) << 1
                | ((o[n + 1].x >> 8) as u8) << 2
                | (o[n + 1].size as u8) << 3
                | ((o[n + 2].x >> 8) as u8) << 4
                | (o[n + 2].size as u8) << 5
                | ((o[n + 3].x >> 8) as u8) << 6
                | (o[n + 3].size as u8) << 7
        }
    }

    /// `OAM::write`
    pub fn oam_write(&mut self, address: u16, data: u8) {
        let address = address & 0x3ff;
        if address & 0x200 == 0 {
            let o = &mut self.oam[(address >> 2) as usize];
            match address & 3 {
                0 => o.x = o.x & 0x100 | data as u16,
                1 => o.y = data,
                2 => o.character = data,
                _ => {
                    o.nameselect = data & 1 != 0;
                    o.palette = data >> 1 & 7;
                    o.priority = data >> 4 & 3;
                    o.hflip = data >> 6 & 1 != 0;
                    o.vflip = data >> 7 & 1 != 0;
                }
            }
        } else {
            let n = ((address & 0x1f) << 2) as usize;
            for k in 0..4 {
                let o = &mut self.oam[n + k];
                o.x = o.x & 0xff | (((data >> (k * 2)) & 1) as u16) << 8;
                o.size = data >> (k * 2 + 1) & 1 != 0;
            }
        }
    }
}

impl Ppu {
    pub(crate) fn obj_width(&self, o: &OamObject) -> u32 {
        const SMALL: [u32; 8] = [8, 8, 8, 16, 16, 32, 16, 16];
        const LARGE: [u32; 8] = [16, 32, 64, 32, 64, 64, 32, 32];
        let bs = self.obj.io.base_size as usize & 7;
        if !o.size { SMALL[bs] } else { LARGE[bs] }
    }

    pub(crate) fn obj_height(&self, o: &OamObject) -> u32 {
        const SMALL: [u32; 8] = [8, 8, 8, 16, 16, 32, 32, 32];
        const LARGE: [u32; 8] = [16, 32, 64, 32, 64, 64, 64, 32];
        let bs = self.obj.io.base_size as usize & 7;
        if !o.size {
            if self.obj.io.interlace && bs >= 6 {
                return 16; //hardware quirk
            }
            SMALL[bs]
        } else {
            LARGE[bs]
        }
    }

    pub(crate) fn obj_address_reset(&mut self) {
        self.io.oam_address = self.io.oam_base_address;
        self.obj_set_first_sprite();
    }

    pub(crate) fn obj_set_first_sprite(&mut self) {
        self.obj.io.first_sprite = if !self.io.oam_priority { 0 } else { (self.io.oam_address >> 2) as u8 & 127 };
    }

    pub(crate) fn obj_frame(&mut self) {
        self.obj.io.time_over = false;
        self.obj.io.range_over = false;
    }

    pub(crate) fn obj_scanline(&mut self) {
        self.obj.latch_first_sprite = self.obj.io.first_sprite;

        let t = &mut self.obj.t;
        t.x = 0;
        t.y = self.counter.vcounter();
        t.item_count = 0;
        t.tile_count = 0;

        t.active = !t.active;
        let a = t.active as usize;
        for item in t.item[a].iter_mut() {
            item.valid = false;
        }
        for tile in t.tile[a].iter_mut() {
            tile.valid = false;
        }

        if t.y == self.display.vdisp && !self.io.display_disable {
            self.obj_address_reset();
        }
    }

    pub(crate) fn obj_evaluate(&mut self, index: u8) {
        if self.io.display_disable {
            return;
        }
        if self.obj.t.item_count > 32 {
            return;
        }

        let sprite = (self.obj.latch_first_sprite.wrapping_add(index)) & 127;
        if !self.obj_on_scanline(&self.obj.oam[sprite as usize]) {
            return;
        }
        self.latch.oam_address = sprite as u16;

        let t = &mut self.obj.t;
        let c = t.item_count;
        t.item_count += 1;
        if c < 32 {
            t.item[t.active as usize][c as usize] = Item { valid: true, index: sprite };
        }
    }

    fn obj_on_scanline(&self, sprite: &OamObject) -> bool {
        let sx = sprite.x as u32;
        if sx > 256 && sx + self.obj_width(sprite) - 1 < 512 {
            return false;
        }
        let height = self.obj_height(sprite) >> self.obj.io.interlace as u32;
        let ty = self.obj.t.y;
        let sy = sprite.y as u32;
        if ty >= sy && ty < sy + height {
            return true;
        }
        if sy + height >= 256 && ty < ((sy + height) & 255) {
            return true;
        }
        false
    }

    #[inline(always)]
    pub(crate) fn obj_run(&mut self) {
        let obj = &mut self.obj;
        obj.output.above.priority = 0;
        obj.output.below.priority = 0;

        let x = obj.t.x;
        obj.t.x += 1;
        let tiles = &obj.t.tile[!obj.t.active as usize];

        for tile in tiles.iter() {
            if !tile.valid {
                break;
            }
            //int9 sign extension of tile.x
            let tx = ((tile.x as i32) << 23) >> 23;
            let px = x as i32 - tx;
            if px & !7 != 0 {
                continue;
            }
            let px = px as u32;

            let shift = if tile.hflip { px } else { 7 - px };
            let mut color = 0u32;
            color += tile.data >> shift & 1;
            color += tile.data >> (shift + 7) & 2;
            color += tile.data >> (shift + 14) & 4;
            color += tile.data >> (shift + 21) & 8;

            if color != 0 {
                let palette = tile.palette.wrapping_add(color as u8);
                let priority = obj.io.priority[tile.priority as usize & 3];
                if obj.io.above_enable {
                    obj.output.above.palette = palette;
                    obj.output.above.priority = priority;
                }
                if obj.io.below_enable {
                    obj.output.below.palette = palette;
                    obj.output.below.priority = priority;
                }
            }
        }
    }
}
