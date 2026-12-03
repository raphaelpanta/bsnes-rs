//! Port of bsnes sfc/ppu/screen.cpp.

use crate::Ppu;

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct ScreenIo {
    pub blend_mode: bool,
    pub direct_color: bool,
    pub color_mode: bool,
    pub color_halve: bool,
    /// colorEnable for bg1, bg2, bg3, bg4, obj, back
    pub color_enable: [bool; 6],
    /// uint5
    pub color_blue: u8,
    pub color_green: u8,
    pub color_red: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct MathScreen {
    /// uint15
    pub color: u16,
    pub color_enable: bool,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Math {
    pub above: MathScreen,
    pub below: MathScreen,
    pub transparent: bool,
    pub blend_mode: bool,
    pub color_halve: bool,
}

#[derive(savestate::Serializable, Clone, Debug)]
pub struct Screen {
    /// offsets of lineA / lineB into the render buffer
    pub line_a: usize,
    pub line_b: usize,
    /// uint15
    pub cgram: [u16; 256],
    pub io: ScreenIo,
    pub math: Math,
}

impl Default for Screen {
    fn default() -> Self {
        Screen { line_a: 0, line_b: 0, cgram: [0; 256], io: ScreenIo::default(), math: Math::default() }
    }
}

impl Screen {
    pub(crate) fn power(&mut self, randomize: &mut dyn FnMut(&mut [u8]), r: &mut dyn FnMut() -> u64) {
        let mut bytes = [0u8; 512];
        randomize(&mut bytes);
        for (i, w) in self.cgram.iter_mut().enumerate() {
            *w = u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]) & 0x7fff;
        }

        self.io.blend_mode = r() & 1 != 0;
        self.io.direct_color = r() & 1 != 0;
        self.io.color_mode = r() & 1 != 0;
        self.io.color_halve = r() & 1 != 0;
        for e in self.io.color_enable.iter_mut() {
            *e = r() & 1 != 0;
        }
        self.io.color_blue = r() as u8 & 31;
        self.io.color_green = r() as u8 & 31;
        self.io.color_red = r() as u8 & 31;
    }

    #[inline(always)]
    fn blend(&self, x: u32, y: u32) -> u16 {
        let r = if !self.io.color_mode {
            //add
            if !self.math.color_halve {
                let sum = x.wrapping_add(y);
                let carry = sum.wrapping_sub((x ^ y) & 0x0421) & 0x8420;
                sum.wrapping_sub(carry) | carry.wrapping_sub(carry >> 5)
            } else {
                x.wrapping_add(y).wrapping_sub((x ^ y) & 0x0421) >> 1
            }
        } else {
            //sub
            let diff = x.wrapping_sub(y).wrapping_add(0x8420);
            let borrow = diff.wrapping_sub((x ^ y) & 0x8420) & 0x8420;
            if !self.math.color_halve {
                diff.wrapping_sub(borrow) & borrow.wrapping_sub(borrow >> 5)
            } else {
                ((diff.wrapping_sub(borrow) & borrow.wrapping_sub(borrow >> 5)) & 0x7bde) >> 1
            }
        };
        (r & 0x7fff) as u16
    }

    #[inline(always)]
    fn fixed_color(&self) -> u16 {
        (self.io.color_blue as u16) << 10 | (self.io.color_green as u16) << 5 | self.io.color_red as u16
    }
}

#[inline(always)]
fn direct_color(palette: u8, palette_group: u8) -> u16 {
    //palette = -------- BBGGGRRR
    //group   = -------- -----bgr
    //output  = 0BBb00GG Gg0RRRr0
    let p = palette as u16;
    let g = palette_group as u16;
    (p << 7 & 0x6000) + (g << 10 & 0x1000) + (p << 4 & 0x0380) + (g << 5 & 0x0040) + (p << 2 & 0x001c) + (g << 1 & 0x0002)
}

impl Ppu {
    #[inline(always)]
    fn palette_color(&mut self, palette: u8) -> u16 {
        self.latch.cgram_address = palette;
        self.screen.cgram[palette as usize]
    }

    pub(crate) fn screen_scanline(&mut self) {
        let y = self.vcounter() as usize + if !self.display.overscan { 7 } else { 0 };

        let s = &mut self.screen;
        s.line_a = y * 1024;
        s.line_b = s.line_a + if self.display.interlace { 0 } else { 512 };
        if self.display.interlace && self.counter.field() {
            s.line_a += 512;
            s.line_b += 512;
        }

        //the first hires pixel of each scanline is transparent
        //note: exact value initializations are not confirmed on hardware
        let c = self.palette_color(0);
        let m = &mut self.screen.math;
        m.above.color = c;
        m.below.color = c;

        m.above.color_enable = false;
        m.below.color_enable = false;

        m.transparent = true;
        m.blend_mode = false;
        m.color_halve = self.screen.io.color_halve && !self.screen.io.blend_mode && m.above.color_enable;
    }

    #[inline(always)]
    pub(crate) fn screen_run(&mut self) {
        let v = self.vcounter();
        if v == 0 {
            return;
        }

        let hires = self.io.pseudo_hires || self.io.bg_mode == 5 || self.io.bg_mode == 6;
        if hires && v < self.display.vdisp {
            self.frame_hires = true;
        }
        let below_color = self.screen_below(hires);
        let above_color = self.screen_above();

        let lb = (self.io.display_brightness as usize & 15) << 15;
        let first = self.light_table[lb + if hires { below_color } else { above_color } as usize];
        let second = self.light_table[lb + above_color as usize];
        let s = &mut self.screen;
        let (a, b) = (s.line_a, s.line_b);
        if a + 1 < self.buffer.len() && b + 1 < self.buffer.len() {
            self.buffer[a] = first;
            self.buffer[b] = first;
            self.buffer[a + 1] = second;
            self.buffer[b + 1] = second;
        }
        s.line_a += 2;
        s.line_b += 2;
    }

    fn screen_below(&mut self, hires: bool) -> u16 {
        if self.io.display_disable || (!self.io.overscan && self.vcounter() >= 225) {
            return 0;
        }

        let mut priority = 0u8;
        let b1 = self.bg[0].output.below;
        if b1.priority != 0 {
            priority = b1.priority;
            let m = self.io.bg_mode;
            self.screen.math.below.color = if self.screen.io.direct_color && (m == 3 || m == 4 || m == 7) {
                direct_color(b1.palette, b1.palette_group)
            } else {
                self.palette_color(b1.palette)
            };
        }
        for id in 1..4 {
            let p = self.bg[id].output.below;
            if p.priority > priority {
                priority = p.priority;
                self.screen.math.below.color = self.palette_color(p.palette);
            }
        }
        let o = self.obj.output.below;
        if o.priority > priority {
            priority = o.priority;
            self.screen.math.below.color = self.palette_color(o.palette);
        }
        self.screen.math.transparent = priority == 0;
        if self.screen.math.transparent {
            self.screen.math.below.color = self.palette_color(0);
        }

        if !hires {
            return 0;
        }
        let s = &self.screen;
        if !s.math.below.color_enable {
            return if s.math.above.color_enable { s.math.below.color } else { 0 };
        }

        s.blend(
            if s.math.above.color_enable { s.math.below.color as u32 } else { 0 },
            if s.math.blend_mode { s.math.above.color as u32 } else { s.fixed_color() as u32 },
        )
    }

    fn screen_above(&mut self) -> u16 {
        if self.io.display_disable || (!self.io.overscan && self.vcounter() >= 225) {
            return 0;
        }

        let mut priority = 0u8;
        let a1 = self.bg[0].output.above;
        if a1.priority != 0 {
            priority = a1.priority;
            let m = self.io.bg_mode;
            self.screen.math.above.color = if self.screen.io.direct_color && (m == 3 || m == 4 || m == 7) {
                direct_color(a1.palette, a1.palette_group)
            } else {
                self.palette_color(a1.palette)
            };
            self.screen.math.below.color_enable = self.screen.io.color_enable[0];
        }
        for id in 1..4 {
            let p = self.bg[id].output.above;
            if p.priority > priority {
                priority = p.priority;
                self.screen.math.above.color = self.palette_color(p.palette);
                self.screen.math.below.color_enable = self.screen.io.color_enable[id];
            }
        }
        let o = self.obj.output.above;
        if o.priority > priority {
            priority = o.priority;
            self.screen.math.above.color = self.palette_color(o.palette);
            self.screen.math.below.color_enable = self.screen.io.color_enable[4] && o.palette >= 192;
        }
        if priority == 0 {
            self.screen.math.above.color = self.palette_color(0);
            self.screen.math.below.color_enable = self.screen.io.color_enable[5];
        }

        if !self.window.output_below_color_enable {
            self.screen.math.below.color_enable = false;
        }
        self.screen.math.above.color_enable = self.window.output_above_color_enable;
        let s = &mut self.screen;
        if !s.math.below.color_enable {
            return if s.math.above.color_enable { s.math.above.color } else { 0 };
        }

        if s.io.blend_mode && s.math.transparent {
            s.math.blend_mode = false;
            s.math.color_halve = false;
        } else {
            s.math.blend_mode = s.io.blend_mode;
            s.math.color_halve = s.io.color_halve && s.math.above.color_enable;
        }

        s.blend(
            if s.math.above.color_enable { s.math.above.color as u32 } else { 0 },
            if s.math.blend_mode { s.math.below.color as u32 } else { s.fixed_color() as u32 },
        )
    }
}
