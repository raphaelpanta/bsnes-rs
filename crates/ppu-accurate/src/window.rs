//! Port of bsnes sfc/ppu/window.cpp.

use crate::Ppu;

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct WindowLayer {
    pub one_enable: bool,
    pub one_invert: bool,
    pub two_enable: bool,
    pub two_invert: bool,
    /// uint2
    pub mask: u8,
    pub above_enable: bool,
    pub below_enable: bool,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct WindowColor {
    pub one_enable: bool,
    pub one_invert: bool,
    pub two_enable: bool,
    pub two_invert: bool,
    /// uint2
    pub mask: u8,
    /// uint2
    pub above_mask: u8,
    /// uint2
    pub below_mask: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct WindowIo {
    /// bg1, bg2, bg3, bg4, obj
    pub layer: [WindowLayer; 5],
    pub col: WindowColor,
    pub one_left: u8,
    pub one_right: u8,
    pub two_left: u8,
    pub two_right: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Window {
    pub io: WindowIo,
    /// output.above.colorEnable
    pub output_above_color_enable: bool,
    /// output.below.colorEnable
    pub output_below_color_enable: bool,
    pub x: u32,
}

#[inline(always)]
fn test(one_enable: bool, one: bool, two_enable: bool, two: bool, mask: u8) -> bool {
    if !one_enable {
        return two && two_enable;
    }
    if !two_enable {
        return one;
    }
    match mask {
        0 => one | two,
        1 => one & two,
        //(one ^ two) == 3 - mask
        m => (one ^ two) as u8 == 3 - m,
    }
}

impl Window {
    pub(crate) fn scanline(&mut self) {
        self.x = 0;
    }

    pub(crate) fn power(&mut self, r: &mut dyn FnMut() -> u64) {
        for l in self.io.layer.iter_mut() {
            l.one_enable = r() != 0;
            l.one_invert = r() != 0;
            l.two_enable = r() != 0;
            l.two_invert = r() != 0;
            l.mask = r() as u8 & 3;
            l.above_enable = r() != 0;
            l.below_enable = r() != 0;
        }
        let c = &mut self.io.col;
        c.one_enable = r() != 0;
        c.one_invert = r() != 0;
        c.two_enable = r() != 0;
        c.two_invert = r() != 0;
        c.mask = r() as u8 & 3;
        c.above_mask = r() as u8 & 3;
        c.below_mask = r() as u8 & 3;

        self.io.one_left = r() as u8;
        self.io.one_right = r() as u8;
        self.io.two_left = r() as u8;
        self.io.two_right = r() as u8;

        self.output_above_color_enable = false;
        self.output_below_color_enable = false;
        self.x = 0;
    }
}

impl Ppu {
    #[inline(always)]
    pub(crate) fn window_run(&mut self) {
        let w = &mut self.window;
        let x = w.x;
        let io = &w.io;
        let one = x >= io.one_left as u32 && x <= io.one_right as u32;
        let two = x >= io.two_left as u32 && x <= io.two_right as u32;
        w.x += 1;

        for (i, l) in io.layer.iter().enumerate() {
            if test(l.one_enable, one ^ l.one_invert, l.two_enable, two ^ l.two_invert, l.mask) {
                if i < 4 {
                    let out = &mut self.bg[i].output;
                    if l.above_enable {
                        out.above.priority = 0;
                    }
                    if l.below_enable {
                        out.below.priority = 0;
                    }
                } else {
                    let out = &mut self.obj.output;
                    if l.above_enable {
                        out.above.priority = 0;
                    }
                    if l.below_enable {
                        out.below.priority = 0;
                    }
                }
            }
        }

        let c = &io.col;
        let value = test(c.one_enable, one ^ c.one_invert, c.two_enable, two ^ c.two_invert, c.mask);
        let array = [true, value, !value, false];
        w.output_above_color_enable = array[c.above_mask as usize & 3];
        w.output_below_color_enable = array[c.below_mask as usize & 3];
    }
}
