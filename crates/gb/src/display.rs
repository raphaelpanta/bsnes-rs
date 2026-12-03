//! Port of SameBoy `display.c` / `display.h`.
//!
//! Omissions (unreachable or unused by bsnes):
//! * SGB HLE rendering (`render_line_sgb`, `gb->sgb->screen_buffer` writes, `GB_sgb_render`):
//!   `gb->sgb` is always NULL in this port (NO_SFC models).
//! * Border drawing in `GB_display_vblank` for `GB_BORDER_ALWAYS` (needs `GB_borrow_sgb_border`
//!   and the border graphics, not ported).  Screen offsets for bordered output are kept.
//! * Debug APIs `GB_draw_tileset`, `GB_draw_tilemap`, `GB_get_oam_info`.
//! * Writes to the pixel output are skipped when `screen` is None (C would dereference NULL).
//!
//! CGB code paths are kept (they are cheap) even though bsnes only uses SGB models.
//!
//! The `GB_display_run` coroutine keeps SameBoy's state numbering (1..43, the values stored in
//! `display_state`), so `display_state`/`display_cycles` round-trip exactly like in C.  Internal
//! (non-resumable) jump targets use numbers >= 100 and are never stored.

use crate::gb::*;

pub const GB_OBJECT_PRIORITY_X: u8 = 0;
pub const GB_OBJECT_PRIORITY_INDEX: u8 = 1;
pub const GB_FIFO_LENGTH: usize = 8;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VblankType {
    NormalFrame,
    LcdOff,
    Artificial,
    Repeat,
    SkippedFrame,
}

/// GB_fifo_item_t
#[derive(Clone, Copy, Default, Debug)]
pub struct FifoItem {
    pub pixel: u8,
    pub palette: u8,
    pub priority: u8,
    pub bg_priority: bool,
}

/// GB_fifo_t
#[derive(Clone, Copy, Default, Debug)]
pub struct Fifo {
    pub fifo: [FifoItem; GB_FIFO_LENGTH],
    pub read_end: u8,
    pub size: u8,
}

impl Fifo {
    #[inline]
    fn clear(&mut self) {
        self.read_end = 0;
        self.size = 0;
    }

    #[inline]
    fn pop(&mut self) -> FifoItem {
        debug_assert!(self.size != 0 && self.size <= 8);
        let ret = self.fifo[self.read_end as usize];
        self.read_end = (self.read_end + 1) & (GB_FIFO_LENGTH as u8 - 1);
        self.size -= 1;
        ret
    }

    fn push_bg_row(&mut self, mut lower: u8, mut upper: u8, palette: u8, bg_priority: bool, flip_x: bool) {
        debug_assert!(self.size == 0);
        self.size = 8;
        if !flip_x {
            for i in 0..8 {
                self.fifo[i] = FifoItem { pixel: (lower >> 7) | ((upper >> 7) << 1), palette, priority: 0, bg_priority };
                lower <<= 1;
                upper <<= 1;
            }
        } else {
            for i in 0..8 {
                self.fifo[i] = FifoItem { pixel: (lower & 1) | ((upper & 1) << 1), palette, priority: 0, bg_priority };
                lower >>= 1;
                upper >>= 1;
            }
        }
    }

    fn overlay_object_row(&mut self, mut lower: u8, mut upper: u8, palette: u8, bg_priority: bool, priority: u8, flip_x: bool) {
        while (self.size as usize) < GB_FIFO_LENGTH {
            self.fifo[(self.read_end as usize + self.size as usize) & (GB_FIFO_LENGTH - 1)] = FifoItem::default();
            self.size += 1;
        }
        let flip_xor: usize = if flip_x { 0 } else { 7 };
        for i in (0..8usize).rev() {
            let pixel = (lower >> 7) | ((upper >> 7) << 1);
            let target = &mut self.fifo[(self.read_end as usize + (i ^ flip_xor)) & (GB_FIFO_LENGTH - 1)];
            if pixel != 0 && (target.pixel == 0 || target.priority > priority) {
                target.pixel = pixel;
                target.palette = palette;
                target.bg_priority = bg_priority;
                target.priority = priority;
            }
            lower <<= 1;
            upper <<= 1;
        }
    }
}

/// GB_palette_t
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Palette {
    pub colors: [[u8; 3]; 5],
}

pub const GB_PALETTE_GREY: Palette = Palette { colors: [[0x00, 0x00, 0x00], [0x55, 0x55, 0x55], [0xAA, 0xAA, 0xAA], [0xFF, 0xFF, 0xFF], [0xFF, 0xFF, 0xFF]] };
pub const GB_PALETTE_DMG: Palette = Palette { colors: [[0x08, 0x18, 0x10], [0x39, 0x61, 0x39], [0x84, 0xA5, 0x63], [0xC6, 0xDE, 0x8C], [0xD2, 0xE6, 0xA6]] };
pub const GB_PALETTE_MGB: Palette = Palette { colors: [[0x07, 0x10, 0x0E], [0x3A, 0x4C, 0x3A], [0x81, 0x8D, 0x66], [0xC2, 0xCE, 0x93], [0xCF, 0xDA, 0xAC]] };
pub const GB_PALETTE_GBL: Palette = Palette { colors: [[0x0A, 0x1C, 0x15], [0x35, 0x78, 0x62], [0x56, 0xB4, 0x95], [0x7F, 0xE2, 0xC3], [0x91, 0xEA, 0xD0]] };

// GB_color_correction_mode_t
pub const GB_COLOR_CORRECTION_CORRECT_CURVES: u8 = 1;
pub const GB_COLOR_CORRECTION_MODERN_BALANCED: u8 = 2;
pub const GB_COLOR_CORRECTION_MODERN_BOOST_CONTRAST: u8 = 3;
pub const GB_COLOR_CORRECTION_REDUCE_CONTRAST: u8 = 4;
pub const GB_COLOR_CORRECTION_LOW_CONTRAST: u8 = 5;
pub const GB_COLOR_CORRECTION_MODERN_ACCURATE: u8 = 6;

const MODE2_LENGTH: u16 = 80;
const LINE_LENGTH: u32 = 456;
const LINES: u8 = 144;
const WIDTH: usize = 160;
const BORDERED_WIDTH: usize = 256;
const BORDERED_HEIGHT: usize = 224;
const VIRTUAL_LINES: u8 = (LCDC_PERIOD / LINE_LENGTH) as u8; // = 154

// fetcher_step_t
const GB_FETCHER_GET_TILE_T1: u8 = 0;
const GB_FETCHER_GET_TILE_T2: u8 = 1;
const GB_FETCHER_GET_TILE_DATA_LOWER_T1: u8 = 2;
const GB_FETCHER_GET_TILE_DATA_LOWER_T2: u8 = 3;
const GB_FETCHER_GET_TILE_DATA_HIGH_T1: u8 = 4;
const GB_FETCHER_GET_TILE_DATA_HIGH_T2: u8 = 5;
const GB_FETCHER_PUSH: u8 = 6;

// Internal (non-resumable) jump targets of the display coroutine.
const PC_START: i32 = 100;
const PC_LCD_OFF_LOOP: i32 = 101;
const PC_LINE_HEAD: i32 = 102;
const PC_OAM_HEAD: i32 = 103;
const PC_OAM_DONE: i32 = 104;
const PC_MODE3_LOOP: i32 = 105;
const PC_MODE3_AFTER_WINDOW: i32 = 106;
const PC_OBJ_WHILE: i32 = 107;
const PC_FETCH_WHILE: i32 = 108;
const PC_OBJ_FETCH: i32 = 109;
const PC_ABORT_FETCHING: i32 = 110;
const PC_SKIP_SLOW_MODE_3: i32 = 111;
const PC_VBL_HEAD: i32 = 112;
const PC_LINE_153: i32 = 113;
const PC_MODE3_BATCH: i32 = 114;

#[derive(Clone, Copy, Default)]
struct ObjPixel {
    pixel: u8,
    priority: u8,
    palette: u8,
    bg_priority: bool,
}

#[inline]
fn scale_channel(x: u8) -> u8 {
    (x << 3) | (x >> 2)
}

const CURVE: [u8; 32] = [0, 6, 12, 20, 28, 36, 45, 56, 66, 76, 88, 100, 113, 125, 137, 149, 161, 172, 182, 192, 202, 210, 218, 225, 232, 238, 243, 247, 250, 252, 254, 255];
const CURVE_AGB: [u8; 32] = [0, 3, 8, 14, 20, 26, 33, 40, 47, 54, 62, 70, 78, 86, 94, 103, 112, 120, 129, 138, 147, 157, 166, 176, 185, 195, 205, 215, 225, 235, 245, 255];
const CURVE_SGB: [u8; 32] = [0, 2, 5, 9, 15, 20, 27, 34, 42, 50, 58, 67, 76, 85, 94, 104, 114, 123, 133, 143, 153, 163, 173, 182, 192, 202, 211, 220, 229, 238, 247, 255];

fn temperature_tint(temperature: f64) -> (f64, f64, f64) {
    if temperature >= 0.0 {
        let r = 1.0;
        let g = (1.0 - temperature).powf(0.375);
        let b = if temperature >= 0.75 { 0.0 } else { (0.75 - temperature).sqrt() / 0.75f64.sqrt() };
        (r, g, b)
    } else {
        let b = 1.0;
        let squared = temperature.powi(2);
        let g = 0.125 * squared + 0.3 * temperature + 1.0;
        let r = 0.21875 * squared + 0.5 * temperature + 1.0;
        (r, g, b)
    }
}

#[inline]
fn flip(mut x: u8) -> u8 {
    x = (x & 0xF0) >> 4 | (x & 0x0F) << 4;
    x = (x & 0xCC) >> 2 | (x & 0x33) << 2;
    x = (x & 0xAA) >> 1 | (x & 0x55) << 1;
    x
}

impl Gameboy {
    /// GB_update_dmg_palette
    pub(crate) fn update_dmg_palette(&mut self) {
        let palette = self.dmg_palette.unwrap_or(GB_PALETTE_GREY);
        if self.has_cb(cb::RGB_ENCODE) && !self.is_cgb() {
            let c = palette.colors;
            let v = self.cb_rgb_encode(c[3][0], c[3][1], c[3][2]);
            self.object_palettes_rgb[4] = v;
            self.object_palettes_rgb[0] = v;
            self.background_palettes_rgb[0] = v;
            let v = self.cb_rgb_encode(c[2][0], c[2][1], c[2][2]);
            self.object_palettes_rgb[5] = v;
            self.object_palettes_rgb[1] = v;
            self.background_palettes_rgb[1] = v;
            let v = self.cb_rgb_encode(c[1][0], c[1][1], c[1][2]);
            self.object_palettes_rgb[6] = v;
            self.object_palettes_rgb[2] = v;
            self.background_palettes_rgb[2] = v;
            let v = self.cb_rgb_encode(c[0][0], c[0][1], c[0][2]);
            self.object_palettes_rgb[7] = v;
            self.object_palettes_rgb[3] = v;
            self.background_palettes_rgb[3] = v;
            // LCD off color
            self.background_palettes_rgb[4] = self.cb_rgb_encode(c[4][0], c[4][1], c[4][2]);
        }
    }

    /// GB_set_palette
    pub fn set_palette(&mut self, palette: Option<Palette>) {
        self.dmg_palette = palette;
        self.update_dmg_palette();
    }

    /// GB_get_palette
    pub fn get_palette(&self) -> Option<Palette> {
        self.dmg_palette
    }

    /// The palette refresh part of GB_set_rgb_encode_callback: call (with callbacks installed)
    /// after changing the rgb_encode behaviour.
    pub fn refresh_rgb_palettes(&mut self) {
        self.update_dmg_palette();
        for i in 0..32u8 {
            self.palette_changed(true, i * 2);
            self.palette_changed(false, i * 2);
        }
    }

    /// GB_convert_rgb15
    pub fn convert_rgb15(&mut self, color: u16, for_border: bool) -> u32 {
        let mut r = (color & 0x1F) as u8;
        let mut g = ((color >> 5) & 0x1F) as u8;
        let mut b = ((color >> 10) & 0x1F) as u8;

        if self.color_correction_mode == GB_COLOR_CORRECTION_DISABLED || (for_border && !self.has_sgb_border) {
            r = scale_channel(r);
            g = scale_channel(g);
            b = scale_channel(b);
        } else if self.is_sgb() || for_border {
            r = CURVE_SGB[r as usize];
            g = CURVE_SGB[g as usize];
            b = CURVE_SGB[b as usize];
        } else {
            let agb = self.model > model::CGB_E;
            r = if agb { CURVE_AGB[r as usize] } else { CURVE[r as usize] };
            g = if agb { CURVE_AGB[g as usize] } else { CURVE[g as usize] };
            b = if agb { CURVE_AGB[b as usize] } else { CURVE[b as usize] };

            if self.color_correction_mode != GB_COLOR_CORRECTION_CORRECT_CURVES {
                let mut new_r: u8;
                let mut new_g: u8;
                let mut new_b: u8;
                if g != b {
                    let mut gamma = 2.2;
                    if self.color_correction_mode < GB_COLOR_CORRECTION_REDUCE_CONTRAST {
                        gamma = 1.6;
                    }
                    let gf = (g as f64 / 255.0).powf(gamma);
                    let bf = (b as f64 / 255.0).powf(gamma);
                    new_g = if agb {
                        (((gf * 5.0 + bf) / 6.0).powf(1.0 / gamma) * 255.0).round() as u8
                    } else {
                        (((gf * 3.0 + bf) / 4.0).powf(1.0 / gamma) * 255.0).round() as u8
                    };
                } else {
                    new_g = g;
                }
                new_r = r;
                new_b = b;
                if self.color_correction_mode == GB_COLOR_CORRECTION_REDUCE_CONTRAST
                    || self.color_correction_mode == GB_COLOR_CORRECTION_LOW_CONTRAST
                {
                    r = new_r;
                    g = new_g;
                    b = new_b;
                    let (ri, gi, bi) = (r as u32, g as u32, b as u32);
                    let mut nr = new_r as u32 * 15 / 16 + (gi + bi) / 32;
                    let mut ng = new_g as u32 * 15 / 16 + (ri + bi) / 32;
                    let mut nb = new_b as u32 * 15 / 16 + (ri + gi) / 32;
                    // C stores these into uint8_t between steps
                    nr &= 0xFF;
                    ng &= 0xFF;
                    nb &= 0xFF;
                    if self.color_correction_mode == GB_COLOR_CORRECTION_REDUCE_CONTRAST {
                        if agb {
                            nr = nr * (224 - 20) / 255 + 20;
                            ng = ng * (220 - 18) / 255 + 18;
                            nb = nb * (216 - 16) / 255 + 16;
                        } else {
                            nr = nr * (220 - 40) / 255 + 40;
                            ng = ng * (224 - 36) / 255 + 36;
                            nb = nb * (216 - 32) / 255 + 32;
                        }
                    } else if agb {
                        nr = nr * (167 - 27) / 255 + 27;
                        ng = ng * (165 - 24) / 255 + 24;
                        nb = nb * (157 - 22) / 255 + 22;
                    } else {
                        nr = nr * (162 - 45) / 255 + 45;
                        ng = ng * (167 - 41) / 255 + 41;
                        nb = nb * (157 - 38) / 255 + 38;
                    }
                    new_r = nr as u8;
                    new_g = ng as u8;
                    new_b = nb as u8;
                } else if self.color_correction_mode == GB_COLOR_CORRECTION_MODERN_BOOST_CONTRAST {
                    let old_max = r.max(g.max(b)) as u32;
                    let new_max = new_r.max(new_g.max(new_b)) as u32;
                    if new_max != 0 {
                        new_r = (new_r as u32 * old_max / new_max) as u8;
                        new_g = (new_g as u32 * old_max / new_max) as u8;
                        new_b = (new_b as u32 * old_max / new_max) as u8;
                    }
                    let old_min = r.min(g.min(b)) as u32;
                    let new_min = new_r.min(new_g.min(new_b)) as u32;
                    if new_min != 0xFF {
                        new_r = (0xFF - (0xFF - new_r as u32) * (0xFF - old_min) / (0xFF - new_min)) as u8;
                        new_g = (0xFF - (0xFF - new_g as u32) * (0xFF - old_min) / (0xFF - new_min)) as u8;
                        new_b = (0xFF - (0xFF - new_b as u32) * (0xFF - old_min) / (0xFF - new_min)) as u8;
                    }
                }
                r = new_r;
                g = new_g;
                b = new_b;
            }
        }

        if self.light_temperature != 0.0 {
            let (lr, lg, lb) = temperature_tint(self.light_temperature);
            r = (lr * r as f64).round() as u8;
            g = (lg * g as f64).round() as u8;
            b = (lb * b as f64).round() as u8;
        }

        self.cb_rgb_encode(r, g, b)
    }

    /// GB_palette_changed
    pub(crate) fn palette_changed(&mut self, background_palette: bool, index: u8) {
        if !self.has_cb(cb::RGB_ENCODE) || !self.is_cgb() {
            return;
        }
        let data = if background_palette { &self.background_palettes_data } else { &self.object_palettes_data };
        let color = data[(index & !1) as usize] as u16 | ((data[(index | 1) as usize] as u16) << 8);
        let v = self.convert_rgb15(color, false);
        if background_palette {
            self.background_palettes_rgb[(index / 2) as usize] = v;
        } else {
            self.object_palettes_rgb[(index / 2) as usize] = v;
        }
    }

    pub fn set_color_correction_mode(&mut self, mode: u8) {
        self.color_correction_mode = mode;
        if self.is_cgb() {
            for i in 0..32u8 {
                self.palette_changed(false, i * 2);
                self.palette_changed(true, i * 2);
            }
        }
    }

    pub fn set_light_temperature(&mut self, temperature: f64) {
        self.light_temperature = temperature;
        if self.is_cgb() {
            for i in 0..32u8 {
                self.palette_changed(false, i * 2);
                self.palette_changed(true, i * 2);
            }
        }
    }

    /// GB_display_sync
    pub(crate) fn display_sync(&mut self) {
        self.display_run(0, true)
    }

    /// GB_display_vblank
    pub(crate) fn display_vblank(&mut self, ty: VblankType) {
        self.vblank_just_occured = true;
        self.cycles_since_vblank_callback = 0;
        self.lcd_disabled_outside_of_vblank = false;

        // GB_is_hle_sgb → GB_sgb_render: SGB HLE not ported.

        if self.turbo {
            if self.timing_sync_turbo() {
                if self.enable_skipped_frame_vblank_callbacks {
                    self.cb_vblank(VblankType::SkippedFrame);
                }
                return;
            }
        }

        if self.is_cgb()
            && ty == VblankType::NormalFrame
            && self.frame_repeat_countdown > 0
            && self.frame_skip_state == GB_FRAMESKIP_LCD_TURNED_ON
        {
            self.handle_rumble();
            self.cb_vblank(VblankType::Repeat);
            self.timing_sync();
            return;
        }

        let lcdc_on = self.io_registers[io::LCDC] & GB_LCDC_ENABLE != 0;
        let is_ppu_stopped = !self.is_cgb() && self.stopped && lcdc_on;

        if !self.disable_rendering && ((!lcdc_on || is_ppu_stopped) || self.frame_skip_state == GB_FRAMESKIP_LCD_TURNED_ON) {
            /* LCD is off, set screen to white or black (if LCD is on in stop mode) */
            if !self.is_sgb() {
                let color = if self.is_cgb() {
                    self.convert_rgb15(0x7FFF, false)
                } else if is_ppu_stopped {
                    self.background_palettes_rgb[0]
                } else {
                    self.background_palettes_rgb[4]
                };
                let bordered = self.border_mode == GB_BORDER_ALWAYS;
                if let Some(screen) = self.screen.as_mut() {
                    if bordered {
                        for y in 0..LINES as usize {
                            for x in 0..WIDTH {
                                screen[x + y * BORDERED_WIDTH + (BORDERED_WIDTH - WIDTH) / 2
                                    + (BORDERED_HEIGHT - LINES as usize) / 2 * BORDERED_WIDTH] = color;
                            }
                        }
                    } else {
                        for p in screen.iter_mut().take(WIDTH * LINES as usize) {
                            *p = color;
                        }
                    }
                }
            }
        }

        // Border drawing for GB_BORDER_ALWAYS on non-SGB models: not ported (see module docs).

        self.handle_rumble();
        self.cb_vblank(ty);
        self.timing_sync();
    }

    fn wy_check(&mut self) {
        if self.io_registers[io::LCDC] & GB_LCDC_ENABLE == 0 {
            return;
        }
        let mut comparison = self.current_line;
        if (!self.is_cgb() || self.cgb_double_speed) && self.ly_for_comparison != 0xFF {
            comparison = self.ly_for_comparison as u8;
        }
        if (self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE) != 0 && self.io_registers[io::WY] == comparison {
            self.wy_triggered = true;
        }
    }

    /// GB_STAT_update
    pub(crate) fn stat_update(&mut self) {
        if self.io_registers[io::LCDC] & GB_LCDC_ENABLE == 0 {
            return;
        }
        if self.is_dma_active() && (self.io_registers[io::STAT] & 3) == 2 {
            self.io_registers[io::STAT] &= !3;
        }

        let previous_interrupt_line = self.stat_interrupt_line;
        /* Set LY=LYC bit */
        if self.ly_for_comparison != 0xFFFF || (self.model <= model::CGB_C && !self.cgb_double_speed) {
            if self.ly_for_comparison == self.io_registers[io::LYC] as u16 {
                self.lyc_interrupt_line = true;
                self.io_registers[io::STAT] |= 4;
            } else {
                if self.ly_for_comparison != 0xFFFF {
                    self.lyc_interrupt_line = false;
                }
                self.io_registers[io::STAT] &= !4;
            }
        }

        self.stat_interrupt_line = match self.mode_for_interrupt {
            0 => self.io_registers[io::STAT] & 8 != 0,
            1 => self.io_registers[io::STAT] & 0x10 != 0,
            2 => self.io_registers[io::STAT] & 0x20 != 0,
            _ => false,
        };

        /* User requested a LY=LYC interrupt and the LY=LYC bit is on */
        if (self.io_registers[io::STAT] & 0x40) != 0 && self.lyc_interrupt_line {
            self.stat_interrupt_line = true;
        }

        if self.stat_interrupt_line && !previous_interrupt_line {
            self.io_registers[io::IF] |= 2;
        }
    }

    /// GB_lcd_off
    pub(crate) fn lcd_off(&mut self) {
        self.cycles_for_line = 0;
        self.display_state = 0;
        self.display_cycles = 0;
        /* When the LCD is disabled, state is constant */

        if self.hdma_on_hblank && (self.io_registers[io::STAT] & 3) != 0 {
            self.hdma_on = true;
        }

        /* When the LCD is off, LY is 0 and STAT mode is 0.  */
        self.io_registers[io::LY] = 0;
        self.io_registers[io::STAT] &= !3;

        self.oam_read_blocked = false;
        self.vram_read_blocked = false;
        self.oam_write_blocked = false;
        self.vram_write_blocked = false;
        self.cgb_palettes_blocked = false;

        self.current_line = 0;
        self.ly_for_comparison = 0;

        self.accessed_oam_row = 0xFF;
        self.wy_triggered = false;

        self.cb_lcd_line(0);
    }

    #[inline]
    fn oam_read_ppu(&mut self, addr: u8) -> u8 {
        if self.oam_ppu_blocked {
            return 0xFF;
        }
        if self.dma_current_dest <= 0xA0 && self.dma_current_dest > 0 {
            // TODO: what happens in the last and first M cycles?
            if self.hdma_in_progress {
                let a = ((self.hdma_current_src & !1) | (addr as u16 & 1)) as u8;
                return self.read_oam(a);
            }
            if self.dma_current_dest != 0xA0 {
                return self.oam[((self.dma_current_dest & !1) | (addr & 1)) as usize];
            }
        }
        self.oam[addr as usize]
    }

    fn add_object_from_index(&mut self, index: u8) {
        if !self.is_dma_active() || self.halted || self.stopped {
            self.mode2_y_bus = self.oam_read_ppu(index.wrapping_mul(4));
            self.mode2_x_bus = self.oam_read_ppu(index.wrapping_mul(4).wrapping_add(1));
        }

        if self.n_visible_objs == 10 {
            return;
        }

        /* TODO: It appears that DMA blocks PPU access to OAM, but it needs verification. */
        if self.is_dma_active() && (self.halted || self.stopped) {
            if self.model < model::CGB_E {
                return;
            }
        }

        if self.oam_ppu_blocked {
            return;
        }

        let height_16 = (self.io_registers[io::LCDC] & GB_LCDC_OBJ_SIZE) != 0;
        let y = self.mode2_y_bus as i32 - 16;
        let cl = self.current_line as i32;
        /* This reverse sorts the visible objects by location and priority */
        if y <= cl && y + (if height_16 { 16 } else { 8 }) > cl {
            let n = self.n_visible_objs as usize;
            let mut j = 0usize;
            while j < n {
                if self.objects_x[j] <= self.mode2_x_bus {
                    break;
                }
                j += 1;
            }
            self.visible_objs.copy_within(j..n, j + 1);
            self.objects_x.copy_within(j..n, j + 1);
            self.objects_y.copy_within(j..n, j + 1);
            self.visible_objs[j] = index;
            self.objects_x[j] = self.mode2_x_bus;
            self.objects_y[j] = self.mode2_y_bus;
            self.n_visible_objs += 1;
        }
    }

    #[inline]
    fn screen_index(&self) -> usize {
        if self.border_mode != GB_BORDER_ALWAYS {
            self.lcd_x as usize + self.current_line as usize * WIDTH
        } else {
            self.lcd_x as usize
                + self.current_line as usize * BORDERED_WIDTH
                + (BORDERED_WIDTH - WIDTH) / 2
                + (BORDERED_HEIGHT - LINES as usize) / 2 * BORDERED_WIDTH
        }
    }

    #[inline]
    fn screen_write(&mut self, index: usize, value: u32) {
        if let Some(s) = self.screen.as_mut() {
            if let Some(p) = s.get_mut(index) {
                *p = value;
            }
        }
    }

    fn render_pixel_if_possible(&mut self) {
        let mut oam_fifo_item = FifoItem::default();
        let mut draw_oam = false;
        let mut bg_enabled = true;

        // Rendering (including scrolling adjustment) does not occur as long as an object at x=0 is pending
        if self.n_visible_objs != 0
            && ((self.io_registers[io::LCDC] & GB_LCDC_OBJ_EN) != 0 || self.is_cgb())
            && self.objects_x[self.n_visible_objs as usize - 1] == 0
        {
            return;
        }

        if self.bg_fifo.size == 0 {
            return;
        }

        let mut fifo_item = if self.insert_bg_pixel {
            self.insert_bg_pixel = false;
            FifoItem::default()
        } else {
            self.bg_fifo.pop()
        };
        let mut bg_priority = fifo_item.bg_priority;

        if self.oam_fifo.size != 0 {
            oam_fifo_item = self.oam_fifo.pop();
            if oam_fifo_item.pixel != 0 && (self.io_registers[io::LCDC] & GB_LCDC_OBJ_EN) != 0 && !self.objects_disabled {
                draw_oam = true;
                bg_priority |= oam_fifo_item.bg_priority;
            }
        }

        // (gb->position_in_line + 16 < 8) is (gb->position_in_line < -8) in unsigned logic
        if self.position_in_line.wrapping_add(16) < 8 {
            if self.position_in_line == (-17i8) as u8 {
                self.position_in_line = (-16i8) as u8;
            } else if (self.position_in_line & 7) == (self.io_registers[io::SCX] & 7) {
                self.position_in_line = (-8i8) as u8;
            } else if self.window_is_being_fetched && (self.position_in_line & 7) == 6 && (self.io_registers[io::SCX] & 7) == 7 {
                // TODO: Why does this happen?
                self.position_in_line = (-8i8) as u8;
            } else if self.position_in_line == (-9i8) as u8 {
                self.position_in_line = (-16i8) as u8;
                return;
            } else {
                self.line_has_fractional_scrolling = true;
            }
        }

        self.window_is_being_fetched = false;

        /* Drop pixels for scrollings */
        if self.position_in_line >= 160 || (self.disable_rendering && !self.has_sgb()) {
            self.position_in_line = self.position_in_line.wrapping_add(1);
            return;
        }

        /* Mixing */
        if (self.io_registers[io::LCDC] & GB_LCDC_BG_EN) == 0 {
            if self.cgb_mode {
                bg_priority = false;
            } else {
                bg_enabled = false;
            }
        }

        if self.background_disabled {
            bg_enabled = false;
            fifo_item = FifoItem::default();
        }

        let no_sfc = self.model & model::NO_SFC_BIT != 0;
        let icd_cb = self.has_cb(cb::ICD_PIXEL);
        let mut icd_pixel: u8 = 0;
        let dest = self.screen_index(); // !gb->sgb always true in this port

        {
            let mut pixel = if bg_enabled { fifo_item.pixel } else { 0 };
            if pixel != 0 && bg_priority {
                draw_oam = false;
            }
            if !self.cgb_mode {
                pixel = (self.io_registers[io::BGP] >> (pixel << 1)) & 3;
            }
            if no_sfc {
                if icd_cb {
                    icd_pixel = pixel;
                }
            } else if self.cgb_palettes_ppu_blocked {
                let v = self.cb_rgb_encode(0, 0, 0);
                self.screen_write(dest, v);
            } else {
                let v = self.background_palettes_rgb[(fifo_item.palette as usize * 4 + pixel as usize) & 0x1F];
                self.screen_write(dest, v);
            }
        }

        if draw_oam {
            let mut pixel = oam_fifo_item.pixel;
            if !self.cgb_mode {
                /* Todo: Verify access timings */
                let reg = if oam_fifo_item.palette != 0 { io::OBP1 } else { io::OBP0 };
                pixel = (self.io_registers[reg] >> (pixel << 1)) & 3;
            }
            if no_sfc {
                if icd_cb {
                    icd_pixel = pixel;
                }
            } else if self.cgb_palettes_ppu_blocked {
                let v = self.cb_rgb_encode(0, 0, 0);
                self.screen_write(dest, v);
            } else {
                let v = self.object_palettes_rgb[(oam_fifo_item.palette as usize * 4 + pixel as usize) & 0x1F];
                self.screen_write(dest, v);
            }
        }

        if no_sfc && icd_cb {
            self.cb_icd_pixel(icd_pixel);
        }

        self.position_in_line = self.position_in_line.wrapping_add(1);
        self.lcd_x = self.lcd_x.wrapping_add(1);
    }

    #[inline]
    fn dma_sync(&mut self, cycles: &mut u32) {
        if self.is_dma_active() {
            let mut offset = cycles.wrapping_sub(self.display_cycles as u32); // Time passed in 8MHz ticks
            if offset != 0 {
                *cycles = self.display_cycles as u32;
                if !self.cgb_double_speed {
                    offset >>= 1; // Convert to T-cycles
                }
                let old = self.dma_cycles;
                self.dma_cycles = offset as u16;
                self.dma_run();
                self.dma_cycles = old.wrapping_sub(offset as u16);
            }
        }
    }

    #[inline]
    fn fetcher_y(&self) -> u8 {
        if self.wx_triggered {
            self.window_y
        } else {
            self.current_line.wrapping_add(self.io_registers[io::SCY])
        }
    }

    #[inline]
    fn vram_read_ppu(&mut self, mut addr: u16) -> u8 {
        if self.vram_ppu_blocked {
            return 0xFF;
        }
        if self.hdma_in_progress {
            self.addr_for_hdma_conflict = addr;
            return 0;
        } else if self.dma_current_dest <= 0xA0 && self.dma_current_dest > 0 && (self.dma_current_src & 0xE000) == 0x8000 {
            // DMAing from VRAM!
            let offset: u16 = 1 - (self.halted || self.stopped) as u16;
            if self.is_cgb() {
                if self.dma_ppu_vram_conflict {
                    addr = (self.dma_ppu_vram_conflict_addr & 0x1FFF) | (addr & 0x2000);
                } else if self.dma_cycles_modulo != 0 && !self.halted && !self.stopped {
                    addr &= 0x2000;
                    addr |= self.dma_current_src.wrapping_sub(offset) & 0x1FFF;
                } else {
                    addr &= 0x2000 | (self.dma_current_src.wrapping_sub(offset) & 0x1FFF);
                    self.dma_ppu_vram_conflict_addr = addr;
                    self.dma_ppu_vram_conflict = !self.halted && !self.stopped;
                }
            } else {
                addr |= self.dma_current_src.wrapping_sub(offset) & 0x1FFF;
            }
            let v = self.vram[((addr & 0x1FFF) | if self.cgb_vram_bank { 0x2000 } else { 0 }) as usize % self.vram.len()];
            let idx = (self.dma_current_dest as u16).wrapping_sub(offset) as usize;
            if idx < self.oam.len() {
                self.oam[idx] = v;
            } else {
                // oam[0xA0] overflows into the next struct member in C
                self.background_palettes_data[idx - self.oam.len()] = v;
            }
        }
        self.vram[addr as usize % self.vram.len()]
    }

    fn data_for_tile_sel_glitch(&mut self, should_use: &mut bool, cgb_d_glitch: &mut bool) -> u8 {
        *should_use = true;
        *cgb_d_glitch = false;

        if self.last_tileset {
            if self.model != model::CGB_D {
                *should_use = self.current_tile & 0x80 == 0;
                return self.current_tile;
            }
            *cgb_d_glitch = true;
            *should_use = false;
            self.last_tile_data_address &= !0x1000;
            if self.fetcher_state == GB_FETCHER_GET_TILE_DATA_LOWER_T2 {
                *cgb_d_glitch = true;
                return 0;
            }
            return 0;
        }
        self.data_for_sel_glitch
    }

    /// GB_update_wx_glitch
    pub(crate) fn update_wx_glitch(&mut self) {
        if !self.is_cgb() {
            return;
        }
        if (self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE) == 0 || !self.wy_triggered {
            self.cgb_wx_glitch = false;
            return;
        }
        if self.io_registers[io::WX] == 0 {
            self.cgb_wx_glitch = self.position_in_line.wrapping_add(16) <= 8
                || (self.position_in_line == (-7i8) as u8 && self.line_has_fractional_scrolling);
            return;
        }
        self.cgb_wx_glitch = self
            .position_in_line
            .wrapping_add(7)
            .wrapping_add(self.window_is_being_fetched as u8)
            == self.io_registers[io::WX];
    }

    fn tile_address_for_current(&self) -> u16 {
        let mut tile_address: u16 = if self.last_tileset {
            self.current_tile as u16 * 0x10
        } else {
            ((self.current_tile as i8 as i32) * 0x10 + 0x1000) as u16
        };
        if self.current_tile_attributes & 8 != 0 {
            tile_address = tile_address.wrapping_add(0x2000);
        }
        tile_address
    }

    fn advance_fetcher_state_machine(&mut self, cycles: &mut u32) {
        match self.fetcher_state {
            GB_FETCHER_GET_TILE_T1 => {
                self.update_wx_glitch();
                let mut map: u16 = 0x1800;
                if self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE == 0 {
                    self.wx_triggered = false;
                }
                if (self.io_registers[io::LCDC] & GB_LCDC_BG_MAP) != 0 && !self.wx_triggered {
                    map = 0x1C00;
                } else if (self.io_registers[io::LCDC] & GB_LCDC_WIN_MAP) != 0 && self.wx_triggered {
                    map = 0x1C00;
                }
                let y = self.fetcher_y();
                let x: u8 = if self.wx_triggered {
                    self.window_tile_x
                } else if self.position_in_line.wrapping_add(16) < 8 {
                    self.io_registers[io::SCX] >> 3
                } else {
                    let v = (self.io_registers[io::SCX] as u32 + self.position_in_line as u32 + 8)
                        .wrapping_sub((self.is_cgb() && !self.during_object_fetch) as u32);
                    ((v / 8) & 0x1F) as u8
                };
                if self.model > model::CGB_C {
                    /* This value is cached on the CGB-D and newer, so it cannot be used to mix tiles together */
                    self.fetcher_y = y;
                }
                self.last_tile_index_address = map + x as u16 + (y / 8) as u16 * 32;
                self.fetcher_state += 1;
            }
            GB_FETCHER_GET_TILE_T2 => {
                if self.cgb_wx_glitch {
                    self.fetcher_state += 1;
                    return;
                }
                self.dma_sync(cycles);
                self.current_tile = self.vram_read_ppu(self.last_tile_index_address);
                if self.is_cgb() {
                    self.current_tile_attributes = self.vram_read_ppu(self.last_tile_index_address + 0x2000);
                }
                self.fetcher_state += 1;
            }
            GB_FETCHER_GET_TILE_DATA_LOWER_T1 => {
                self.update_wx_glitch();
                let mut y_flip = 0u8;
                let y = if self.model > model::CGB_C { self.fetcher_y } else { self.fetcher_y() };
                self.last_tileset = self.io_registers[io::LCDC] & GB_LCDC_TILE_SEL != 0;
                let tile_address = self.tile_address_for_current();
                if self.current_tile_attributes & 0x40 != 0 {
                    y_flip = 0x7;
                }
                self.last_tile_data_address = tile_address.wrapping_add((((y & 7) ^ y_flip) as u16) * 2);
                self.fetcher_state += 1;
            }
            GB_FETCHER_GET_TILE_DATA_LOWER_T2 => {
                if self.cgb_wx_glitch {
                    self.current_tile_data[0] = self.current_tile_data[1];
                    self.fetcher_state += 1;
                    return;
                }
                self.dma_sync(cycles);
                let mut use_glitched = false;
                let mut cgb_d_glitch = false;
                if self.tile_sel_glitch {
                    self.current_tile_data[0] = self.data_for_tile_sel_glitch(&mut use_glitched, &mut cgb_d_glitch);
                }
                if !use_glitched {
                    self.current_tile_data[0] = self.vram_read_ppu(self.last_tile_data_address);
                }
                if self.last_tileset && self.tile_sel_glitch {
                    self.data_for_sel_glitch = self.vram_read_ppu(self.last_tile_data_address);
                } else if cgb_d_glitch {
                    self.data_for_sel_glitch = self.vram_read_ppu(self.last_tile_data_address & !0x1000);
                }
                self.fetcher_state += 1;
            }
            GB_FETCHER_GET_TILE_DATA_HIGH_T1 => {
                self.update_wx_glitch();
                let y = if self.model > model::CGB_C { self.fetcher_y } else { self.fetcher_y() };
                self.last_tileset = self.io_registers[io::LCDC] & GB_LCDC_TILE_SEL != 0;
                let tile_address = self.tile_address_for_current();
                let mut y_flip = 0u8;
                if self.current_tile_attributes & 0x40 != 0 {
                    y_flip = 0x7;
                }
                self.last_tile_data_address = tile_address.wrapping_add((((y & 7) ^ y_flip) as u16) * 2 + 1);
                self.fetcher_state += 1;
            }
            _ => {
                if self.fetcher_state == GB_FETCHER_GET_TILE_DATA_HIGH_T2 {
                    if self.cgb_wx_glitch {
                        self.current_tile_data[1] = self.current_tile_data[0];
                        self.fetcher_state += 1;
                        if self.wx_triggered {
                            self.window_tile_x = (self.window_tile_x + 1) & 0x1F;
                        }
                        return;
                    }
                    self.dma_sync(cycles);
                    let mut use_glitched = false;
                    let mut cgb_d_glitch = false;
                    if self.tile_sel_glitch {
                        self.current_tile_data[1] = self.data_for_tile_sel_glitch(&mut use_glitched, &mut cgb_d_glitch);
                        if cgb_d_glitch {
                            self.last_tile_data_address = self.last_tile_data_address.wrapping_sub(1);
                        }
                    }
                    if !use_glitched {
                        let v = self.vram_read_ppu(self.last_tile_data_address);
                        self.current_tile_data[1] = v;
                        self.data_for_sel_glitch = v;
                    }
                    if self.last_tileset && self.tile_sel_glitch {
                        self.data_for_sel_glitch = self.vram_read_ppu(self.last_tile_data_address);
                    } else if cgb_d_glitch {
                        // Faithful to SameBoy (uses the bool tile_sel_glitch as an address)
                        self.data_for_sel_glitch = self.vram_read_ppu(((self.tile_sel_glitch as u16) & !0x1000) + 1);
                    }
                    if self.wx_triggered {
                        self.window_tile_x = (self.window_tile_x + 1) & 0x1F;
                    }
                }
                // fallthrough / default / GB_FETCHER_PUSH
                self.fetcher_state = GB_FETCHER_PUSH;
                if self.bg_fifo.size > 0 {
                    return;
                }

                if self.wy_triggered
                    && (self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE) == 0
                    && !self.is_cgb()
                    && !self.disable_window_pixel_insertion_glitch
                {
                    /* See https://github.com/LIJI32/SameBoy/issues/278 for documentation */
                    let mut logical_position = self.position_in_line.wrapping_add(7);
                    if logical_position > 167 {
                        logical_position = 0;
                    }
                    if self.io_registers[io::WX] == logical_position {
                        self.bg_fifo.read_end = self.bg_fifo.read_end.wrapping_sub(1) & (GB_FIFO_LENGTH as u8 - 1);
                        self.bg_fifo.fifo[self.bg_fifo.read_end as usize] = FifoItem::default();
                        self.bg_fifo.size = 1;
                        return;
                    }
                }

                let attrs = self.current_tile_attributes;
                self.bg_fifo.push_bg_row(
                    self.current_tile_data[0],
                    self.current_tile_data[1],
                    attrs & 7,
                    attrs & 0x80 != 0,
                    attrs & 0x20 != 0,
                );
                self.fetcher_state = GB_FETCHER_GET_TILE_T1;
            }
        }
    }

    fn get_object_line_address(&self, y: u8, tile: u8, flags: u8) -> u16 {
        let height_16 = (self.io_registers[io::LCDC] & GB_LCDC_OBJ_SIZE) != 0; /* Todo: Which T-cycle actually reads this? */
        let mut tile_y = self.current_line.wrapping_sub(y) & if height_16 { 0xF } else { 7 };
        if flags & 0x40 != 0 {
            /* Flip Y */
            tile_y ^= if height_16 { 0xF } else { 7 };
        }
        let mut line_address = (if height_16 { tile & 0xFE } else { tile }) as u16 * 0x10 + tile_y as u16 * 2;
        if self.cgb_mode && (flags & 0x8) != 0 {
            /* Use VRAM bank 2 */
            line_address += 0x2000;
        }
        line_address
    }

    /// get_tile_data: returns (attributes, data0, data1)
    fn get_tile_data(&self, tile_x: u8, y: u8, map: u16) -> (u8, u8, u8) {
        let vlen = self.vram.len();
        let idx = map as usize + (tile_x & 0x1F) as usize + (y / 8) as usize * 32;
        let current_tile = self.vram[idx % vlen];
        let attributes = if self.is_cgb() { self.vram[(0x2000 + idx) % vlen] } else { 0 };
        let mut tile_address: u16 = if self.io_registers[io::LCDC] & GB_LCDC_TILE_SEL != 0 {
            current_tile as u16 * 0x10
        } else {
            ((current_tile as i8 as i32) * 0x10 + 0x1000) as u16
        };
        if attributes & 8 != 0 {
            tile_address += 0x2000;
        }
        let y_flip = if attributes & 0x40 != 0 { 7 } else { 0 };
        let a = tile_address as usize + (((y & 7) ^ y_flip) as usize) * 2;
        let mut data0 = self.vram[a % vlen];
        let mut data1 = self.vram[(a + 1) % vlen];
        if attributes & 0x20 != 0 {
            data0 = flip(data0);
            data1 = flip(data1);
        }
        (attributes, data0, data1)
    }

    fn render_line(&mut self) {
        if self.disable_rendering {
            return;
        }
        if self.screen.is_none() {
            return;
        }
        if self.current_line > 144 {
            return; // Corrupt save state
        }

        let mut object_buffer = [ObjPixel::default(); 160 + 16];

        if self.n_visible_objs != 0 && !self.objects_disabled && (self.io_registers[io::LCDC] & GB_LCDC_OBJ_EN) != 0 {
            while self.n_visible_objs != 0 {
                let object_index = self.visible_objs[self.n_visible_objs as usize - 1] as usize;
                let priority: u8 = if self.object_priority == GB_OBJECT_PRIORITY_X { 0 } else { object_index as u8 };
                let oy = self.oam[object_index * 4];
                let ox = self.oam[object_index * 4 + 1];
                let otile = self.oam[object_index * 4 + 2];
                let oflags = self.oam[object_index * 4 + 3];
                self.n_visible_objs -= 1;

                let line_address = self.get_object_line_address(oy, otile, oflags) as usize;
                let vlen = self.vram.len();
                let mut data0 = self.vram[line_address % vlen];
                let mut data1 = self.vram[(line_address + 1) % vlen];
                if self.n_visible_objs == 0 {
                    self.data_for_sel_glitch = data1;
                }
                if oflags & 0x20 != 0 {
                    data0 = flip(data0);
                    data1 = flip(data1);
                }
                if ox >= 168 {
                    continue;
                }
                let mut p = ox as usize;
                for _ in 0..8 {
                    let pixel = (data0 >> 7) | ((data1 >> 7) << 1);
                    data0 <<= 1;
                    data1 <<= 1;
                    let e = &mut object_buffer[p];
                    if pixel != 0 && (e.pixel == 0 || priority < e.priority) {
                        e.pixel = pixel;
                        e.priority = priority & 0x3F;
                        e.palette = if self.cgb_mode { oflags & 0x7 } else { (oflags & 0x10) >> 4 };
                        e.bg_priority = oflags & 0x80 != 0;
                    }
                    p += 1;
                }
            }
        }

        let mut screen = self.screen.take().unwrap();
        let mut p: usize = if self.border_mode == GB_BORDER_ALWAYS {
            (BORDERED_WIDTH - WIDTH) / 2 + BORDERED_WIDTH * (BORDERED_HEIGHT - LINES as usize) / 2
                + BORDERED_WIDTH * self.current_line as usize
        } else {
            WIDTH * self.current_line as usize
        };
        let mut obp = 8usize;

        if self.background_disabled || (!self.cgb_mode && (self.io_registers[io::LCDC] & GB_LCDC_BG_EN) == 0) {
            let bg = self.background_palettes_rgb[if self.cgb_mode { 0 } else { (self.io_registers[io::BGP] & 3) as usize }];
            for _ in 0..160 {
                let o = object_buffer[obp];
                let v = if o.pixel != 0 {
                    let mut pixel = o.pixel;
                    if !self.cgb_mode {
                        pixel = (self.io_registers[io::OBP0 + o.palette as usize] >> (pixel << 1)) & 3;
                    }
                    self.object_palettes_rgb[pixel as usize + (o.palette & 7) as usize * 4]
                } else {
                    bg
                };
                if let Some(s) = screen.get_mut(p) {
                    *s = v;
                }
                p += 1;
                obp += 1;
            }
            self.screen = Some(screen);
            return;
        }

        let mut pixels: u32 = 0;
        let mut tile_x: u8 = self.io_registers[io::SCX] / 8;
        let fractional_scroll = (self.io_registers[io::SCX] & 7) as u32;
        let mut map: u16 = 0x1800;
        if self.io_registers[io::LCDC] & GB_LCDC_BG_MAP != 0 {
            map = 0x1C00;
        }
        let mut y: u8 = self.current_line.wrapping_add(self.io_registers[io::SCY]);
        let (mut attributes, mut data0, mut data1) = self.get_tile_data(tile_x, y, map);

        macro_rules! do_pixel {
            () => {{
                let mut pixel = (data0 >> 7) | ((data1 >> 7) << 1);
                data0 <<= 1;
                data1 <<= 1;
                let o = object_buffer[obp];
                let v = if o.pixel != 0
                    && (pixel == 0
                        || !(o.bg_priority || (attributes & 0x80) != 0)
                        || (self.io_registers[io::LCDC] & GB_LCDC_BG_EN) == 0)
                {
                    pixel = o.pixel;
                    if !self.cgb_mode {
                        pixel = (self.io_registers[io::OBP0 + o.palette as usize] >> (pixel << 1)) & 3;
                    }
                    self.object_palettes_rgb[pixel as usize + (o.palette & 7) as usize * 4]
                } else {
                    if !self.cgb_mode {
                        pixel = (self.io_registers[io::BGP] >> (pixel << 1)) & 3;
                    }
                    self.background_palettes_rgb[pixel as usize + (attributes & 7) as usize * 4]
                };
                if let Some(s) = screen.get_mut(p) {
                    *s = v;
                }
                p += 1;
                pixels += 1;
                obp += 1;
            }};
        }

        // First 1-8 pixels
        data0 = ((data0 as u32) << fractional_scroll) as u8;
        data1 = ((data1 as u32) << fractional_scroll) as u8;
        let mut check_window = self.wy_triggered && (self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE) != 0;
        let mut activate = false;
        let mut i = fractional_scroll;
        while i < 8 {
            if check_window && self.io_registers[io::WX] as u32 == pixels + 7 {
                activate = true;
                break;
            }
            do_pixel!();
            i += 1;
        }
        'outer: loop {
            if activate {
                // activate_window:
                check_window = false;
                map = if self.io_registers[io::LCDC] & GB_LCDC_WIN_MAP != 0 { 0x1C00 } else { 0x1800 };
                tile_x = 0xFF;
                self.window_y = self.window_y.wrapping_add(1);
                y = self.window_y;
            }
            tile_x = tile_x.wrapping_add(1);

            while pixels < 160 - 8 {
                let t = self.get_tile_data(tile_x, y, map);
                attributes = t.0;
                data0 = t.1;
                data1 = t.2;
                for _ in 0..8 {
                    if check_window && self.io_registers[io::WX] as u32 == pixels + 7 {
                        activate = true;
                        continue 'outer;
                    }
                    do_pixel!();
                }
                tile_x = tile_x.wrapping_add(1);
            }

            self.fetcher_state = ((160 - pixels) & 7) as u8;
            let t = self.get_tile_data(tile_x, y, map);
            attributes = t.0;
            data0 = t.1;
            data1 = t.2;
            while pixels < 160 {
                if check_window && self.io_registers[io::WX] as u32 == pixels + 7 {
                    activate = true;
                    continue 'outer;
                }
                do_pixel!();
            }
            tile_x = tile_x.wrapping_add(1);

            let t = self.get_tile_data(tile_x, y, map);
            self.current_tile_data[0] = t.1;
            self.current_tile_data[1] = t.2;
            // (attributes output of the last get_tile_data is discarded into a local in C)
            let _ = t.0;
            break;
        }
        let _ = attributes;
        self.screen = Some(screen);
    }

    #[inline]
    fn mode3_batching_length(&self) -> u16 {
        if self.position_in_line != (-16i8) as u8 {
            return 0;
        }
        if self.model & model::NO_SFC_BIT != 0 {
            return 0;
        }
        if self.hdma_on {
            return 0;
        }
        if self.stopped {
            return 0;
        }
        if self.is_dma_active() {
            return 0;
        }
        if self.wx_triggered {
            return 0;
        }
        if self.wy_triggered {
            if self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE != 0 {
                let wx = self.io_registers[io::WX];
                if wx < 7 || wx == 166 || wx == 167 {
                    return 0;
                }
            } else if self.io_registers[io::WX] < 167 && !self.is_cgb() {
                return 0;
            }
        }

        // No objects or window, timing is trivial
        if self.n_visible_objs == 0 && !(self.wy_triggered && (self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE) != 0) {
            return 167 + (self.io_registers[io::SCX] & 7) as u16;
        }

        if self.hdma_on_hblank {
            return 0;
        }

        // No HBlank interrupt
        if self.io_registers[io::STAT] & 0x8 == 0 {
            return 300;
        }
        // No STAT interrupt requested
        if self.interrupt_enable & 2 == 0 {
            return 300;
        }
        0
    }

    #[inline]
    fn x_for_object_match(&self) -> u8 {
        let ret = self.position_in_line.wrapping_add(8);
        if ret > (-16i8) as u8 {
            return 0;
        }
        ret
    }

    fn update_frame_parity(&mut self) {
        if self.model <= model::CGB_E {
            self.is_odd_frame ^= true;
        } else {
            while self.frame_parity_ticks > LCDC_PERIOD * 2 {
                self.frame_parity_ticks -= LCDC_PERIOD * 2;
                self.is_odd_frame ^= true;
            }
        }
    }

    /// GB_display_run
    pub(crate) fn display_run(&mut self, mut cycles: u32, mut force: bool) {
        if self.wy_triggered {
            self.wy_check_scheduled = false;
        } else if self.wy_check_scheduled {
            force = true;
            let m = self.wy_check_modulo as u32;
            let cycles_to_check: u32 = if self.cgb_double_speed {
                8 - ((m + 6) & 7)
            } else if self.is_cgb() {
                8 - (m & 7)
            } else {
                8 - ((m + 2) & 7)
            };
            if cycles >= cycles_to_check {
                self.wy_check_scheduled = false;
                self.display_run(cycles_to_check, true);
                self.wy_check();
                if self.display_state == 21 && self.is_cgb() && !self.cgb_double_speed {
                    self.wy_just_checked = true;
                }
                cycles -= cycles_to_check;
            }
        }

        if (self.io_registers[io::LCDC] & GB_LCDC_ENABLE) != 0
            && ((self.cycles_for_line as u32 * 2)
                .wrapping_add(cycles)
                .wrapping_add(self.display_cycles as u32) as i32)
                > (LINE_LENGTH * 2) as i32
        {
            let first_batch = (LINE_LENGTH * 2)
                .wrapping_sub(self.cycles_for_line as u32 * 2)
                .wrapping_add(self.display_cycles as u32);
            self.display_run(first_batch, force);
            cycles = cycles.wrapping_sub(first_batch);
            if self.display_state == 22 {
                self.io_registers[io::STAT] &= !3;
                self.mode_for_interrupt = 0;
                self.stat_update();
            }
            self.display_state = 9;
            self.display_cycles = 0;
        }
        if self.delayed_glitch_hblank_interrupt && cycles != 0 && self.current_line < LINES {
            self.delayed_glitch_hblank_interrupt = false;
            self.mode_for_interrupt = 0;
            self.stat_update();
            self.mode_for_interrupt = 3;
        }
        self.cycles_since_vblank_callback = self.cycles_since_vblank_callback.wrapping_add(cycles / 2);

        self.frame_parity_ticks = self.frame_parity_ticks.wrapping_add(cycles);
        self.wy_check_modulo = self.wy_check_modulo.wrapping_add(cycles as u8);

        if cycles < self.frame_repeat_countdown {
            self.frame_repeat_countdown -= cycles;
        } else {
            self.frame_repeat_countdown = 0;
        }

        /* The PPU does not advance while in STOP mode on the DMG */
        if self.stopped && !self.is_cgb() {
            if self.cycles_since_vblank_callback >= LCDC_PERIOD {
                self.display_vblank(VblankType::Artificial);
            }
            return;
        }

        self.display_state_machine(cycles, !force);
    }

    /// The GB_BATCHABLE_STATE_MACHINE(gb, display, cycles, 2, !force) body of GB_display_run.
    fn display_state_machine(&mut self, mut cycles: u32, allow_batching: bool) {
        self.display_cycles = self.display_cycles.wrapping_add(cycles as i32);
        if self.display_cycles <= 0 {
            return;
        }

        let mut pc: i32 = match self.display_state {
            1..=17 | 19..=24 | 26..=29 | 31..=43 => self.display_state,
            _ => PC_START,
        };

        // GB_SLEEP(gb, display, state, n)
        macro_rules! sleep {
            ($state:expr, $n:expr) => {{
                let d = (($n) as u32).wrapping_mul(2) as i32;
                self.display_cycles = self.display_cycles.wrapping_sub(d);
                if self.display_cycles <= 0 {
                    self.display_state = $state;
                    return;
                }
                pc = $state;
                continue;
            }};
        }
        // GB_BATCHPOINT(gb, display, state, n) (the label is placed before the check)
        macro_rules! batchpoint {
            ($state:expr, $n:expr) => {{
                if allow_batching && self.display_cycles < (($n) as i32) * 2 {
                    self.display_state = $state;
                    return;
                }
            }};
        }

        loop {
            match pc {
                PC_START => {
                    self.wy_check_modulo = cycles as u8;
                    self.wy_just_checked = false;

                    if self.io_registers[io::LCDC] & GB_LCDC_ENABLE == 0 {
                        pc = PC_LCD_OFF_LOOP;
                        continue;
                    }
                    if !self.is_cgb() {
                        sleep!(23, 1);
                    }
                    pc = 23;
                }
                PC_LCD_OFF_LOOP => {
                    if self.cycles_since_vblank_callback < LCDC_PERIOD {
                        sleep!(1, LCDC_PERIOD - self.cycles_since_vblank_callback);
                    }
                    pc = 1;
                }
                1 => {
                    self.update_frame_parity(); // TODO: test actual timing
                    self.display_vblank(VblankType::LcdOff);
                    pc = PC_LCD_OFF_LOOP;
                }
                23 => {
                    /* Handle mode 2 on the very first line 0 */
                    self.current_line = 0;
                    self.window_y = 0xFF;
                    self.wy_triggered = false;
                    self.position_in_line = (-16i8) as u8;
                    self.line_has_fractional_scrolling = false;

                    self.ly_for_comparison = 0;
                    self.io_registers[io::STAT] &= !3;
                    self.mode_for_interrupt = 0xFF;
                    self.oam_read_blocked = false;
                    self.vram_read_blocked = false;
                    self.oam_write_blocked = false;
                    self.vram_write_blocked = false;
                    self.cgb_palettes_blocked = false;
                    self.cycles_for_line = MODE2_LENGTH - 4;
                    self.stat_update();
                    sleep!(2, MODE2_LENGTH - 4);
                }
                2 => {
                    self.oam_write_blocked = true;
                    self.cycles_for_line += 2;
                    self.stat_update();
                    sleep!(34, 2);
                }
                34 => {
                    self.n_visible_objs = 0;
                    self.orig_n_visible_objs = 0;
                    self.cycles_for_line += 8; // Mode 0 is shorter on the first line 0, so we augment cycles_for_line by 8 extra cycles.

                    self.io_registers[io::STAT] &= !3;
                    self.io_registers[io::STAT] |= 3;
                    self.mode_for_interrupt = 3;

                    self.oam_write_blocked = true;
                    self.oam_read_blocked = true;
                    self.vram_read_blocked = self.cgb_double_speed;
                    self.vram_write_blocked = self.cgb_double_speed;
                    if !self.is_cgb() {
                        self.vram_read_blocked = true;
                        self.vram_write_blocked = true;
                    }
                    self.cycles_for_line += 2;
                    sleep!(37, 2);
                }
                37 => {
                    self.cgb_palettes_blocked = true;
                    self.cycles_for_line += 3;
                    sleep!(38, 3);
                }
                38 => {
                    self.vram_read_blocked = true;
                    self.vram_write_blocked = true;
                    self.wx_triggered = false;
                    pc = 32; // goto mode_3_start
                }
                9 => {
                    // Mode 3 abort, state 9
                    // TODO: Timing of things in this scenario is almost completely untested
                    if self.current_line < LINES && !self.is_sgb() && !self.disable_rendering {
                        let msg = format!(
                            "The ROM is preventing line {} from fully rendering, this could damage a real device's LCD display.\n",
                            self.current_line
                        );
                        self.log(&msg);
                        let mut dest = self.screen_index();
                        let color = if self.is_cgb() { self.convert_rgb15(0x7FFF, false) } else { self.background_palettes_rgb[4] };
                        while self.lcd_x < 160 {
                            self.screen_write(dest, color);
                            dest += 1;
                            self.lcd_x += 1;
                        }
                    }
                    self.n_visible_objs = self.orig_n_visible_objs;
                    self.current_line = self.current_line.wrapping_add(1);
                    self.wy_check();
                    self.cycles_for_line = 0;
                    if self.current_line != LINES {
                        self.cycles_for_line = 2;
                        sleep!(28, 2);
                    } else {
                        if self.position_in_line >= 156 && self.position_in_line < (-16i8) as u8 {
                            self.delayed_glitch_hblank_interrupt = true;
                        }
                        self.position_in_line = (-16i8) as u8;
                        self.line_has_fractional_scrolling = false;
                        pc = PC_LINE_HEAD;
                    }
                }
                28 => {
                    self.io_registers[io::LY] = self.current_line;
                    if self.position_in_line >= 156 && self.position_in_line < (-16i8) as u8 {
                        self.delayed_glitch_hblank_interrupt = true;
                    }
                    self.stat_update();
                    self.position_in_line = (-15i8) as u8;
                    pc = 32; // goto mode_3_start
                }

                /* Lines 0 - 143 */
                PC_LINE_HEAD => {
                    if self.current_line >= LINES {
                        pc = PC_VBL_HEAD;
                        continue;
                    }
                    self.wy_check();
                    let line = self.current_line;
                    self.cb_lcd_line(line);
                    self.oam_write_blocked = self.is_cgb() && !self.cgb_double_speed;
                    self.accessed_oam_row = 0;
                    sleep!(35, 2);
                }
                35 => {
                    self.oam_write_blocked = self.is_cgb();
                    sleep!(6, 1);
                }
                6 => {
                    self.io_registers[io::LY] = self.current_line;
                    self.oam_read_blocked = !self.cgb_double_speed || self.model >= model::CGB_D;
                    self.ly_for_comparison = if self.current_line != 0 { 0xFFFF } else { 0 };

                    /* The OAM STAT interrupt occurs 1 T-cycle before STAT actually changes, except on line 0.
                     PPU glitch? */
                    if self.current_line != 0 {
                        self.mode_for_interrupt = 2;
                        self.io_registers[io::STAT] &= !3;
                    } else if !self.is_cgb() {
                        self.io_registers[io::STAT] &= !3;
                    }
                    self.stat_update();
                    sleep!(7, 1);
                }
                7 => {
                    self.oam_read_blocked = true;
                    self.io_registers[io::STAT] &= !3;
                    self.io_registers[io::STAT] |= 2;
                    self.mode_for_interrupt = 2;
                    self.oam_write_blocked = true;
                    self.ly_for_comparison = self.current_line as u16;
                    self.wy_check();

                    self.stat_update();
                    self.mode_for_interrupt = 0xFF;
                    self.stat_update();
                    self.n_visible_objs = 0;
                    self.orig_n_visible_objs = 0;

                    if !self.is_dma_active() && !self.oam_ppu_blocked {
                        pc = 5;
                        continue;
                    }
                    self.oam_search_index = 0;
                    pc = PC_OAM_HEAD;
                }
                5 => {
                    batchpoint!(5, 80);
                    self.oam_search_index = 0;
                    pc = PC_OAM_HEAD;
                }
                PC_OAM_HEAD => {
                    if self.oam_search_index >= 40 {
                        pc = PC_OAM_DONE;
                        continue;
                    }
                    if self.is_cgb() {
                        let idx = self.oam_search_index;
                        self.add_object_from_index(idx);
                        /* The CGB does not care about the accessed OAM row as there's no OAM bug */
                    }
                    sleep!(8, 2);
                }
                8 => {
                    if !self.is_cgb() {
                        let idx = self.oam_search_index;
                        self.add_object_from_index(idx);
                        self.accessed_oam_row = (idx & !1).wrapping_mul(4).wrapping_add(8);
                    }
                    if self.oam_search_index == 37 {
                        self.vram_read_blocked = !self.is_cgb();
                        self.vram_write_blocked = false;
                        self.cgb_palettes_blocked = false;
                        self.oam_write_blocked = self.is_cgb();
                    }
                    self.oam_search_index = self.oam_search_index.wrapping_add(1);
                    pc = PC_OAM_HEAD;
                }
                PC_OAM_DONE => {
                    self.cycles_for_line = MODE2_LENGTH + 4;
                    self.orig_n_visible_objs = self.n_visible_objs;
                    self.accessed_oam_row = 0xFF;
                    self.io_registers[io::STAT] &= !3;
                    self.io_registers[io::STAT] |= 3;
                    self.mode_for_interrupt = 3;
                    self.vram_read_blocked = true;
                    self.vram_write_blocked = true;
                    self.cgb_palettes_blocked = false;
                    self.oam_write_blocked = true;
                    self.oam_read_blocked = true;

                    self.stat_update();

                    self.cycles_for_line += 3;
                    sleep!(10, 3);
                }
                10 => {
                    self.cgb_palettes_blocked = true;
                    self.cycles_for_line += 2;
                    sleep!(32, 2);
                }
                32 => {
                    // mode_3_start:
                    self.disable_window_pixel_insertion_glitch = false;

                    self.bg_fifo.clear();
                    self.oam_fifo.clear();
                    /* Fill the FIFO with 8 pixels of "junk", it's going to be dropped anyway. */
                    self.bg_fifo.push_bg_row(0, 0, 0, false, false);
                    self.lcd_x = 0;

                    /* The actual rendering cycle */
                    self.fetcher_state = GB_FETCHER_GET_TILE_T1;
                    self.mode3_batching_length = self.mode3_batching_length();
                    if self.mode3_batching_length != 0 {
                        pc = PC_MODE3_BATCH;
                        continue;
                    }
                    pc = PC_MODE3_LOOP;
                }
                3 | PC_MODE3_BATCH => {
                    let len = self.mode3_batching_length;
                    batchpoint!(3, len);
                    if self.display_cycles / 2 >= len as i32 {
                        // Successfully batched!
                        self.lcd_x = 160;
                        self.position_in_line = 160;
                        self.cycles_for_line += len;
                        // gb->sgb → render_line_sgb: not ported (sgb is NULL)
                        self.render_line();
                        sleep!(4, len);
                    }
                    pc = PC_MODE3_LOOP;
                }
                4 => {
                    pc = PC_SKIP_SLOW_MODE_3;
                }
                PC_MODE3_LOOP => {
                    /* Handle window */
                    self.wx_166_interrupt_glitch = false;
                    if self.wy_just_checked {
                        self.wy_just_checked = false;
                    } else if !self.wx_triggered && self.wy_triggered && (self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE) != 0 {
                        let mut should_activate_window = false;
                        let wx = self.io_registers[io::WX];
                        let pil = self.position_in_line;
                        if wx == 0 {
                            if pil == (-7i8) as u8 {
                                should_activate_window = true;
                            } else if pil == (-16i8) as u8 && (self.io_registers[io::SCX] & 7) != 0 {
                                should_activate_window = true;
                            } else if pil >= (-15i8) as u8 && pil <= (-8i8) as u8 {
                                should_activate_window = true;
                            }
                        } else if (wx as u32) < 166 + self.is_cgb() as u32 {
                            // TODO: 166 on the CGB behaves a bit weird
                            if wx == pil.wrapping_add(7) {
                                should_activate_window = true;
                            } else if !self.is_cgb() && wx == pil.wrapping_add(6) && !self.wx_just_changed {
                                should_activate_window = true;
                                /* LCD-PPU horizontal desync! It only appears to happen on DMGs, but not all of them.
                                   This doesn't seem to be CPU revision dependent, but most revisions */
                                if (self.model & model::FAMILY_MASK) == model::DMG_FAMILY && !self.is_sgb() {
                                    if self.lcd_x > 0 {
                                        self.lcd_x -= 1;
                                    }
                                }
                            }
                        }

                        if should_activate_window {
                            self.window_y = self.window_y.wrapping_add(1);
                            self.window_tile_x = 0;
                            self.bg_fifo.clear();
                            /* TODO: Verify fetcher access timings in this case */
                            if self.io_registers[io::WX] == 0 && (self.io_registers[io::SCX] & 7) != 0 && !self.is_cgb() {
                                self.cycles_for_line += 1;
                                sleep!(42, 1);
                            } else if self.io_registers[io::WX] == 166 {
                                self.wx_166_interrupt_glitch = true;
                            }
                            pc = 42;
                            continue;
                        } else if !self.is_cgb()
                            && self.io_registers[io::WX] == 166
                            && self.io_registers[io::WX] == self.position_in_line.wrapping_add(7)
                        {
                            self.window_y = self.window_y.wrapping_add(1);
                        }
                    }
                    pc = PC_MODE3_AFTER_WINDOW;
                }
                42 => {
                    self.wx_triggered = true;
                    self.fetcher_state = GB_FETCHER_GET_TILE_T1;
                    self.window_is_being_fetched = true;
                    pc = PC_MODE3_AFTER_WINDOW;
                }
                PC_MODE3_AFTER_WINDOW => {
                    if self.io_registers[io::WX] == self.position_in_line.wrapping_add(7)
                        && (!self.is_cgb() || self.io_registers[io::WX] == 0)
                        && self.wx_triggered
                        && !self.window_is_being_fetched
                        && self.fetcher_state == GB_FETCHER_GET_TILE_T1
                        && self.bg_fifo.size == 8
                    {
                        // Insert a pixel right at the FIFO's end
                        self.insert_bg_pixel = true;
                    }

                    /* Handle objects */
                    while self.n_visible_objs != 0
                        && self.objects_x[self.n_visible_objs as usize - 1] < self.x_for_object_match()
                    {
                        self.n_visible_objs -= 1;
                    }

                    self.during_object_fetch = true;
                    pc = PC_OBJ_WHILE;
                }
                PC_OBJ_WHILE => {
                    if self.n_visible_objs != 0
                        && ((self.io_registers[io::LCDC] & GB_LCDC_OBJ_EN) != 0 || self.is_cgb())
                        && self.objects_x[self.n_visible_objs as usize - 1] == self.x_for_object_match()
                    {
                        pc = PC_FETCH_WHILE;
                    } else {
                        pc = PC_ABORT_FETCHING;
                    }
                }
                PC_FETCH_WHILE => {
                    if self.fetcher_state < GB_FETCHER_GET_TILE_DATA_HIGH_T2 || self.bg_fifo.size == 0 {
                        self.advance_fetcher_state_machine(&mut cycles);
                        self.cycles_for_line += 1;
                        sleep!(27, 1);
                    }
                    pc = PC_OBJ_FETCH;
                }
                27 => {
                    if self.object_fetch_aborted {
                        pc = PC_ABORT_FETCHING;
                        continue;
                    }
                    pc = PC_FETCH_WHILE;
                }
                PC_OBJ_FETCH => {
                    /* TODO: Can this be deleted?  { */
                    self.advance_fetcher_state_machine(&mut cycles);
                    self.cycles_for_line += 1;
                    sleep!(41, 1);
                }
                41 => {
                    if self.object_fetch_aborted {
                        pc = PC_ABORT_FETCHING;
                        continue;
                    }
                    /* } */
                    self.advance_fetcher_state_machine(&mut cycles);
                    self.dma_sync(&mut cycles);
                    let obj = self.visible_objs[self.n_visible_objs as usize - 1];
                    self.mode2_y_bus = self.oam_read_ppu(obj.wrapping_mul(4).wrapping_add(2));
                    let f = self.oam_read_ppu(obj.wrapping_mul(4).wrapping_add(3));
                    self.set_object_flags(f);

                    self.cycles_for_line += 2;
                    sleep!(20, 2);
                }
                20 => {
                    if self.object_fetch_aborted {
                        pc = PC_ABORT_FETCHING;
                        continue;
                    }
                    /* TODO: timing not verified */
                    self.dma_sync(&mut cycles);
                    let n = self.n_visible_objs as usize - 1;
                    self.object_low_line_address =
                        self.get_object_line_address(self.objects_y[n], self.mode2_y_bus, self.object_flags());
                    self.object_tile_data[0] = self.vram_read_ppu(self.object_low_line_address);

                    self.cycles_for_line += 2;
                    sleep!(39, 2);
                }
                39 => {
                    if self.object_fetch_aborted {
                        pc = PC_ABORT_FETCHING;
                        continue;
                    }
                    self.during_object_fetch = false;
                    self.cycles_for_line += 1;
                    let n = self.n_visible_objs as usize - 1;
                    self.object_low_line_address =
                        self.get_object_line_address(self.objects_y[n], self.mode2_y_bus, self.object_flags());

                    self.dma_sync(&mut cycles);
                    self.object_tile_data[1] = self.vram_read_ppu(self.object_low_line_address.wrapping_add(1));
                    sleep!(40, 1);
                }
                40 => {
                    let flags = self.object_flags();
                    let mut palette = if flags & 0x10 != 0 { 1 } else { 0 };
                    if self.cgb_mode {
                        palette = flags & 0x7;
                    }
                    let priority = if self.object_priority == GB_OBJECT_PRIORITY_INDEX {
                        self.visible_objs[self.n_visible_objs as usize - 1]
                    } else {
                        0
                    };
                    let (d0, d1) = (self.object_tile_data[0], self.object_tile_data[1]);
                    self.oam_fifo.overlay_object_row(d0, d1, palette, flags & 0x80 != 0, priority, flags & 0x20 != 0);

                    self.data_for_sel_glitch = if self.vram_ppu_blocked {
                        0xFF
                    } else {
                        self.vram[(self.object_low_line_address as usize + 1) % self.vram.len()]
                    };
                    self.n_visible_objs -= 1;
                    pc = PC_OBJ_WHILE;
                }
                PC_ABORT_FETCHING => {
                    self.object_fetch_aborted = false;
                    self.during_object_fetch = false;

                    self.render_pixel_if_possible();
                    self.advance_fetcher_state_machine(&mut cycles);
                    if self.position_in_line == 160 {
                        pc = PC_SKIP_SLOW_MODE_3;
                        continue;
                    }

                    self.cycles_for_line += 1;
                    sleep!(21, 1);
                }
                21 => {
                    if self.wx_166_interrupt_glitch {
                        self.mode_for_interrupt = 0;
                        self.stat_update();
                    }
                    pc = PC_MODE3_LOOP;
                }
                PC_SKIP_SLOW_MODE_3 => {
                    self.position_in_line = (-16i8) as u8;
                    self.line_has_fractional_scrolling = false;

                    if self.fetcher_state == GB_FETCHER_GET_TILE_DATA_HIGH_T1
                        || self.fetcher_state == GB_FETCHER_GET_TILE_DATA_HIGH_T2
                    {
                        // Make sure current_tile_data[1] holds the last tile data byte read
                        self.current_tile_data[1] = self.current_tile_data[0];
                    }
                    while self.lcd_x != 160 && !self.disable_rendering && self.screen.is_some() && !self.has_sgb() {
                        /* Oh no! The PPU and LCD desynced! Fill the rest of the line with the last color. */
                        let dest = self.screen_index();
                        let v = if self.lcd_x == 0 {
                            self.background_palettes_rgb[0]
                        } else {
                            self.screen.as_ref().unwrap().get(dest.wrapping_sub(1)).copied().unwrap_or(0)
                        };
                        self.screen_write(dest, v);
                        self.lcd_x = self.lcd_x.wrapping_add(1);
                    }

                    /* TODO: Verify timing { */
                    if self.current_line == 143 {
                        self.window_y = 0xFF;
                    }
                    if !self.is_cgb()
                        && self.wy_triggered
                        && (self.io_registers[io::LCDC] & GB_LCDC_WIN_ENABLE) != 0
                        && self.io_registers[io::WX] == 166
                    {
                        self.wx_triggered = true;
                        self.window_tile_x = 1;
                        self.window_y = self.window_y.wrapping_add(1);
                    } else {
                        self.wx_triggered = false;
                    }
                    /* } */

                    if !self.cgb_double_speed {
                        self.io_registers[io::STAT] &= !3;
                        self.mode_for_interrupt = 0;
                        self.oam_read_blocked = self.model >= model::CGB_D;
                        self.vram_read_blocked = false;
                        self.oam_write_blocked = false;
                        self.vram_write_blocked = false;
                    }

                    self.cycles_for_line += 1;
                    sleep!(22, 1);
                }
                22 => {
                    self.io_registers[io::STAT] &= !3;
                    self.mode_for_interrupt = 0;
                    self.oam_read_blocked = false;
                    self.vram_read_blocked = false;
                    self.oam_write_blocked = false;
                    self.vram_write_blocked = false;
                    self.stat_update();

                    /* Todo: Measure this value */
                    self.cycles_for_line += 2;
                    sleep!(33, 2);
                }
                33 => {
                    self.cgb_palettes_blocked = !self.cgb_double_speed;
                    if self.hdma_on_hblank && !self.halted && !self.stopped {
                        self.hdma_on = true;
                    }
                    self.cycles_for_line += 2;
                    sleep!(36, 2);
                }
                36 => {
                    self.cgb_palettes_blocked = false;

                    if self.cycles_for_line as u32 > LINE_LENGTH - 2 {
                        self.cycles_for_line = 0;
                        sleep!(43, LINE_LENGTH - self.cycles_for_line as u32);
                    }
                    let cycles_for_line = self.cycles_for_line as i32;
                    self.cycles_for_line = 0;
                    sleep!(11, LINE_LENGTH as i32 - cycles_for_line - 2);
                }
                43 => {
                    pc = 9; // goto display9
                }
                11 => {
                    self.cycles_for_line = 0;
                    sleep!(31, 2);
                }
                31 => {
                    if self.current_line != LINES - 1 {
                        self.mode_for_interrupt = 2;
                    }
                    // Todo: unverified timing
                    self.current_lcd_line = self.current_lcd_line.wrapping_add(1);
                    if self.current_lcd_line == LINES && self.is_sgb() {
                        self.display_vblank(VblankType::NormalFrame);
                    }
                    self.cb_icd_hreset();
                    self.current_line = self.current_line.wrapping_add(1);
                    pc = PC_LINE_HEAD;
                }

                /* Lines 144 - 152 */
                PC_VBL_HEAD => {
                    if self.current_line >= VIRTUAL_LINES - 1 {
                        pc = PC_LINE_153;
                        continue;
                    }
                    self.ly_for_comparison = 0xFFFF;
                    let line = self.current_line;
                    self.cb_lcd_line(line);
                    self.stat_update();
                    sleep!(26, 2);
                }
                26 => {
                    self.io_registers[io::LY] = self.current_line;
                    if self.current_line == LINES && !self.stat_interrupt_line && (self.io_registers[io::STAT] & 0x20) != 0 {
                        self.io_registers[io::IF] |= 2;
                    }
                    sleep!(12, 2);
                }
                12 => {
                    if self.delayed_glitch_hblank_interrupt {
                        self.delayed_glitch_hblank_interrupt = false;
                        self.mode_for_interrupt = 0;
                    }
                    self.ly_for_comparison = self.current_line as u16;
                    self.stat_update();
                    sleep!(24, 1);
                }
                24 => {
                    if self.current_line == LINES {
                        /* Entering VBlank state triggers the OAM interrupt */
                        self.io_registers[io::STAT] &= !3;
                        self.io_registers[io::STAT] |= 1;
                        self.io_registers[io::IF] |= 1;
                        if !self.stat_interrupt_line && (self.io_registers[io::STAT] & 0x20) != 0 {
                            self.io_registers[io::IF] |= 2;
                        }
                        self.mode_for_interrupt = 1;
                        self.stat_update();

                        if self.frame_skip_state == GB_FRAMESKIP_LCD_TURNED_ON {
                            if self.is_cgb() {
                                self.display_vblank(VblankType::NormalFrame);
                                self.frame_skip_state = GB_FRAMESKIP_FIRST_FRAME_RENDERED;
                            } else {
                                if !self.is_sgb() || self.current_lcd_line < LINES {
                                    self.update_frame_parity(); // TODO: test actual timing
                                    self.display_vblank(VblankType::NormalFrame);
                                }
                                self.frame_skip_state = GB_FRAMESKIP_FIRST_FRAME_RENDERED;
                            }
                        } else if !self.is_sgb() || self.current_lcd_line < LINES {
                            self.update_frame_parity(); // TODO: test actual timing
                            self.display_vblank(VblankType::NormalFrame);
                        }
                    }

                    /* 3640 is just a few cycles less than 4 lines, no clue where the
                       AGB constant comes from (These are measured and confirmed)  */
                    self.frame_repeat_countdown = LINES as u32 * LINE_LENGTH * 2
                        + if self.model > model::CGB_E { 5982 } else { 3640 }; // 8MHz units
                    if (self.display_cycles as u32) < self.frame_repeat_countdown {
                        self.frame_repeat_countdown -= self.display_cycles as u32;
                    } else {
                        self.frame_repeat_countdown = 0;
                    }

                    sleep!(13, LINE_LENGTH - 5);
                }
                13 => {
                    self.current_line = self.current_line.wrapping_add(1);
                    pc = PC_VBL_HEAD;
                }

                /* Lines 153 */
                PC_LINE_153 => {
                    self.ly_for_comparison = 0xFFFF;
                    self.stat_update();
                    sleep!(19, 2);
                }
                19 => {
                    self.io_registers[io::LY] = 153;
                    sleep!(14, if self.model > model::CGB_C { 2 } else { 4 });
                }
                14 => {
                    if self.model <= model::CGB_C && !self.cgb_double_speed {
                        self.io_registers[io::LY] = 0;
                    }
                    self.ly_for_comparison = 153;
                    self.stat_update();
                    sleep!(15, if self.model > model::CGB_C { 4 } else { 2 });
                }
                15 => {
                    self.io_registers[io::LY] = 0;
                    self.ly_for_comparison =
                        if self.model > model::CGB_C || self.cgb_double_speed { 153 } else { 0xFFFF };
                    self.stat_update();
                    sleep!(16, 4);
                }
                16 => {
                    self.ly_for_comparison = 0;
                    self.stat_update();
                    sleep!(29, 12); /* Writing to LYC during this period on a CGB has side effects */
                }
                29 => {
                    sleep!(17, LINE_LENGTH - 24);
                }
                17 => {
                    self.current_line = 0;
                    self.wy_triggered = false;

                    // TODO: not the correct timing
                    self.current_lcd_line = 0;
                    self.cb_icd_vreset();
                    pc = PC_LINE_HEAD;
                }
                _ => unreachable!("invalid display pc {pc}"),
            }
        }
    }

    // ---------------- small public APIs ----------------

    pub fn is_odd_frame(&self) -> bool {
        self.is_odd_frame
    }
    pub fn set_object_rendering_disabled(&mut self, disabled: bool) {
        self.objects_disabled = disabled;
    }
    pub fn set_background_rendering_disabled(&mut self, disabled: bool) {
        self.background_disabled = disabled;
    }
    pub fn is_object_rendering_disabled(&self) -> bool {
        self.objects_disabled
    }
    pub fn is_background_rendering_disabled(&self) -> bool {
        self.background_disabled
    }
    pub fn get_screen_width(&self) -> u32 {
        match self.border_mode {
            GB_BORDER_NEVER => 160,
            GB_BORDER_ALWAYS => 256,
            _ => if self.is_hle_sgb() { 256 } else { 160 },
        }
    }
    pub fn get_screen_height(&self) -> u32 {
        match self.border_mode {
            GB_BORDER_NEVER => 144,
            GB_BORDER_ALWAYS => 224,
            _ => if self.is_hle_sgb() { 224 } else { 144 },
        }
    }
    pub fn get_usual_frame_rate(&self) -> f64 {
        self.get_clock_rate() as f64 / LCDC_PERIOD as f64
    }
    pub fn set_enable_skipped_frame_vblank_callbacks(&mut self, enable: bool) {
        self.enable_skipped_frame_vblank_callbacks = enable;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Rec {
        pixels: usize,
        hresets: usize,
        vresets: usize,
        vblanks: usize,
        // pixels counted per frame (between vresets)
        frame_pixels: Vec<usize>,
        frame_hresets: Vec<usize>,
        cur_pixels: usize,
        cur_hresets: usize,
        line_pixels: Vec<usize>,
        cur_line_pixels: usize,
        last_pixel_values: Vec<u8>,
    }
    impl Callbacks for Rec {
        fn mask(&self) -> u32 {
            cb::ICD_PIXEL | cb::ICD_HRESET | cb::ICD_VRESET | cb::VBLANK
        }
        fn icd_pixel(&mut self, _gb: &mut Gameboy, p: u8) {
            self.pixels += 1;
            self.cur_pixels += 1;
            self.cur_line_pixels += 1;
            self.last_pixel_values.push(p);
        }
        fn icd_hreset(&mut self, _gb: &mut Gameboy) {
            self.hresets += 1;
            self.cur_hresets += 1;
            self.line_pixels.push(self.cur_line_pixels);
            self.cur_line_pixels = 0;
        }
        fn icd_vreset(&mut self, _gb: &mut Gameboy) {
            self.vresets += 1;
            self.frame_pixels.push(self.cur_pixels);
            self.frame_hresets.push(self.cur_hresets);
            self.cur_pixels = 0;
            self.cur_hresets = 0;
        }
        fn vblank(&mut self, _gb: &mut Gameboy, _ty: VblankType) {
            self.vblanks += 1;
        }
    }

    fn new_gb() -> Gameboy {
        let mut gb = Gameboy::new(model::SGB_NO_SFC);
        gb.io_registers[io::LCDC] = 0x91;
        gb.io_registers[io::BGP] = 0xE4;
        // NO_SFC models run in turbo mode; without this, frames presented less than 1/60 s
        // apart (real time) are skipped by GB_timing_sync_turbo and the vblank callback is not
        // invoked (faithful SameBoy behaviour).
        gb.turbo_dont_skip = true;
        gb
    }

    #[test]
    fn ly_progression_and_frame_length() {
        let mut gb = new_gb();
        let mut rec = Rec::default();
        // Run one tick to enter the frame, then count 8MHz units until LY wraps.
        let mut lys = Vec::new();
        gb.with_callbacks(&mut rec, |gb| {
            for _ in 0..(LCDC_PERIOD as usize * 2 * 3 / 8) {
                gb.display_run(8, false);
                lys.push(gb.io_registers[io::LY]);
            }
        });
        // LY values span 0..=153
        assert_eq!(*lys.iter().max().unwrap(), 153);
        // Frames are 70224 T-cycles = 140448 8MHz units: vresets occur every frame
        assert!(rec.vresets >= 2, "vresets {}", rec.vresets);
        // Check LY changes every 456 dots (912 8MHz units = 114 steps of 8) during lines 1..143
        let mut changes = Vec::new();
        for i in 1..lys.len() {
            if lys[i] != lys[i - 1] {
                changes.push(i);
            }
        }
        let diffs: Vec<usize> = changes.windows(2).map(|w| w[1] - w[0]).collect();
        let n114 = diffs.iter().filter(|&&d| d == 114).count();
        assert!(n114 > 250, "line period mismatch: {:?}", &diffs[..20]);
    }

    #[test]
    fn icd_callbacks_per_frame() {
        let mut gb = new_gb();
        let mut rec = Rec::default();
        gb.with_callbacks(&mut rec, |gb| {
            for _ in 0..(LCDC_PERIOD as usize * 2 * 4 / 4) {
                gb.display_run(4, false);
            }
        });
        assert!(rec.frame_pixels.len() >= 3);
        // The first "frame" is partial (starts at LCD enable); later full frames are exact.
        for f in &rec.frame_pixels[1..] {
            assert_eq!(*f, 160 * 144);
        }
        for h in &rec.frame_hresets[1..] {
            assert_eq!(*h, 144);
        }
        for l in &rec.line_pixels[144..] {
            assert_eq!(*l, 160);
        }
        assert!(rec.vblanks >= 3);
    }

    #[test]
    fn stat_mode_sequence() {
        let mut gb = new_gb();
        let mut modes = Vec::new();
        for _ in 0..(LCDC_PERIOD as usize * 2 * 2 / 2) {
            gb.display_run(2, false);
            let m = gb.io_registers[io::STAT] & 3;
            if modes.last() != Some(&m) {
                modes.push(m);
            }
        }
        // Expect the canonical 2 -> 3 -> 0 sequence repeated, and mode 1 during vblank
        let s: String = modes.iter().map(|m| char::from(b'0' + m)).collect();
        assert!(s.contains("2302302301"), "{}", &s[..60.min(s.len())]);
        assert!(s.contains("10230"), "{}", s);
        // mode 3 lasts 172 dots without objects/scroll
        let mut gb = new_gb();
        let mut len3 = Vec::new();
        let mut run = 0;
        for _ in 0..(LCDC_PERIOD as usize * 2) {
            gb.display_run(2, false);
            if gb.io_registers[io::STAT] & 3 == 3 {
                run += 1;
            } else if run != 0 {
                len3.push(run);
                run = 0;
            }
        }
        // each step is one dot (2 8MHz units); mode 3 = 172 dots (+ STAT 4-cycle lateness quirks)
        assert!(len3[2..].iter().all(|&l| l == len3[2]), "{:?}", len3);
        assert!((170..=176).contains(&len3[2]), "{:?}", len3);
    }

    #[test]
    fn lyc_interrupt_and_vblank_if() {
        let mut gb = new_gb();
        gb.io_registers[io::LYC] = 10;
        gb.io_registers[io::STAT] = 0x40;
        let mut saw_lyc = false;
        let mut saw_vbl = false;
        for _ in 0..(LCDC_PERIOD as usize * 2 / 4) {
            gb.display_run(4, false);
            if gb.io_registers[io::IF] & 2 != 0 {
                assert_eq!(gb.io_registers[io::LY], 10);
                saw_lyc = true;
                gb.io_registers[io::IF] &= !2;
            }
            if gb.io_registers[io::IF] & 1 != 0 {
                assert_eq!(gb.io_registers[io::LY], 144);
                saw_vbl = true;
                gb.io_registers[io::IF] &= !1;
            }
        }
        assert!(saw_lyc && saw_vbl);
    }

    #[test]
    fn bg_pixels_reach_icd() {
        let mut gb = new_gb();
        // tile 0 (at 0x8000, TILE_SEL=1) row data: lower=0xFF upper=0x00 -> color 1 everywhere
        for r in 0..8 {
            gb.vram[r * 2] = 0xFF;
            gb.vram[r * 2 + 1] = 0x00;
        }
        // map 0x9800 already zero => tile 0
        let mut rec = Rec::default();
        gb.with_callbacks(&mut rec, |gb| {
            for _ in 0..(LCDC_PERIOD as usize * 2 * 2 / 4) {
                gb.display_run(4, false);
            }
        });
        // BGP=0xE4 maps color 1 -> 1
        let n = rec.last_pixel_values.len();
        assert!(n > 160 * 144);
        assert!(rec.last_pixel_values[n - 160 * 100..].iter().all(|&p| p == 1));
    }

    #[test]
    fn lcd_off_vblank() {
        let mut gb = new_gb();
        gb.io_registers[io::LCDC] = 0;
        gb.lcd_off();
        let mut rec = Rec::default();
        gb.with_callbacks(&mut rec, |gb| {
            for _ in 0..(LCDC_PERIOD as usize * 2 * 3 / 16) {
                gb.display_run(16, false);
            }
        });
        assert!(rec.vblanks >= 2 && rec.vblanks <= 3, "{}", rec.vblanks);
        assert_eq!(rec.pixels, 0);
        assert_eq!(gb.io_registers[io::LY], 0);
    }
}
