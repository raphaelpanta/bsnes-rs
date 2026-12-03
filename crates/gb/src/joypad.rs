//! Port of SameBoy `joypad.c`.

use crate::gb::*;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Right = 0,
    Left = 1,
    Up = 2,
    Down = 3,
    A = 4,
    B = 5,
    Select = 6,
    Start = 7,
}

pub const GB_KEY_RIGHT: usize = 0;
pub const GB_KEY_LEFT: usize = 1;
pub const GB_KEY_UP: usize = 2;
pub const GB_KEY_DOWN: usize = 3;
pub const GB_KEY_A: usize = 4;
pub const GB_KEY_B: usize = 5;
pub const GB_KEY_SELECT: usize = 6;
pub const GB_KEY_START: usize = 7;

impl Gameboy {
    #[inline]
    fn should_bounce(&self) -> bool {
        !self.is_sgb() && !self.no_bouncing_emulation && (self.model & model::GBP_BIT) == 0
    }

    #[inline]
    fn bounce_for_key(&self, key: usize) -> u16 {
        if self.model > model::CGB_E {
            return 0xBFF;
        }
        if key == GB_KEY_START || key == GB_KEY_SELECT {
            return 0x1FFF;
        }
        0xFFF
    }

    fn get_input(&self, player: u8, key: usize) -> bool {
        let player = player as usize;
        if self.use_faux_analog[player] && key <= GB_KEY_DOWN {
            if self.keys[player][key] {
                return true;
            }
            let (fx, fy) = self.faux_analog_inputs[player];
            let pattern: u8;
            let index_in_pattern: u8;
            match key {
                GB_KEY_RIGHT => {
                    if fx <= 0 { return false; }
                    pattern = (fx - 1) as u8;
                    index_in_pattern = self.faux_analog_ticks;
                }
                GB_KEY_LEFT => {
                    if fx >= 0 { return false; }
                    pattern = (-fx - 1) as u8;
                    index_in_pattern = self.faux_analog_ticks;
                }
                GB_KEY_UP => {
                    if fy >= 0 { return false; }
                    pattern = (-fy - 1) as u8;
                    index_in_pattern = self.faux_analog_ticks.wrapping_add(2);
                }
                _ => {
                    if fy <= 0 { return false; }
                    pattern = (fy - 1) as u8;
                    index_in_pattern = self.faux_analog_ticks.wrapping_add(2);
                }
            }
            if pattern == 7 {
                return true;
            }
            const PATTERNS: [u8; 7] = [0x1, 0x11, 0x94, 0x55, 0x6d, 0x77, 0x7f];
            return PATTERNS[pattern as usize] & (1u8 << (index_in_pattern & 6)) != 0;
        }
        if player != 0 {
            return self.keys[player][key];
        }
        let mut ret = self.keys[player][key];

        if self.key_bounce_timing[key] == 0 {
            return ret;
        }
        if (self.key_bounce_timing[key] & 0x3FF) > 0x300 {
            return ret;
        }
        let a = (((key as u32) << 5).wrapping_add(self.div_counter as u32)).wrapping_mul(17);
        let b = (self.apu.apu_cycles as u32).wrapping_add(self.display_cycles as u32).wrapping_mul(13);
        let mut semi_random = (a ^ b) as u16;
        semi_random >>= 3;
        if semi_random < self.key_bounce_timing[key] {
            ret ^= true;
        }
        ret
    }

    /// GB_update_joyp
    pub(crate) fn update_joyp(&mut self) {
        if self.model & model::NO_SFC_BIT != 0 {
            return;
        }

        let previous_state = self.io_registers[io::JOYP] & 0xF;
        let key_selection = (self.io_registers[io::JOYP] >> 4) & 3;
        self.io_registers[io::JOYP] &= 0xF0;
        let current_player: u8 = 0; // gb->sgb is NULL in this port
        match key_selection {
            3 => {
                /* Nothing is wired, all up */
                self.io_registers[io::JOYP] |= 0x0F;
            }
            2 => {
                /* Direction keys */
                for i in 0..4 {
                    self.io_registers[io::JOYP] |= ((!self.get_input(current_player, i)) as u8) << i;
                }
                /* Forbid pressing two opposing keys, this breaks a lot of games; even if it's somewhat possible. */
                if !self.illegal_inputs_allowed {
                    if self.io_registers[io::JOYP] & 1 == 0 {
                        self.io_registers[io::JOYP] |= 2;
                    }
                    if self.io_registers[io::JOYP] & 4 == 0 {
                        self.io_registers[io::JOYP] |= 8;
                    }
                }
            }
            1 => {
                /* Other keys */
                for i in 0..4 {
                    self.io_registers[io::JOYP] |= ((!self.get_input(current_player, i + 4)) as u8) << i;
                }
            }
            _ => {
                for i in 0..4 {
                    let p = self.get_input(current_player, i) || self.get_input(current_player, i + 4);
                    self.io_registers[io::JOYP] |= ((!p) as u8) << i;
                }
            }
        }

        if previous_state & !(self.io_registers[io::JOYP] & 0xF) != 0 {
            if self.io_registers[io::IF] & 0x10 == 0 {
                self.joyp_accessed = true;
                self.io_registers[io::IF] |= 0x10;
            }
        }

        self.io_registers[io::JOYP] |= 0xC0;
    }

    /// GB_icd_set_joyp
    pub fn icd_set_joyp(&mut self, value: u8) {
        let previous_state = self.io_registers[io::JOYP] & 0xF;
        self.io_registers[io::JOYP] &= 0xF0;
        self.io_registers[io::JOYP] |= value & 0xF;

        if previous_state & !(self.io_registers[io::JOYP] & 0xF) != 0 {
            if self.io_registers[io::IF] & 0x10 == 0 {
                self.joyp_accessed = true;
                self.io_registers[io::IF] |= 0x10;
            }
        }
        self.io_registers[io::JOYP] |= 0xC0;
    }

    pub fn set_key_state(&mut self, key: Key, pressed: bool) {
        self.set_key_state_for_player(key, 0, pressed);
    }

    pub fn set_key_state_for_player(&mut self, key: Key, player: usize, pressed: bool) {
        assert!(player < 4);
        let index = key as usize;
        if self.should_bounce() && pressed != self.keys[player][index] {
            self.joypad_is_stable = false;
            self.key_bounce_timing[index] = self.bounce_for_key(index);
        }
        self.keys[player][index] = pressed;
        self.update_joyp();
    }

    pub fn set_key_mask(&mut self, mask: u8) {
        self.set_key_mask_for_player(mask, 0);
    }

    pub fn set_key_mask_for_player(&mut self, mask: u8, player: usize) {
        for i in 0..GB_KEY_MAX {
            let pressed = mask & (1 << i) != 0;
            if self.should_bounce() && pressed != self.keys[player][i] {
                self.joypad_is_stable = false;
                self.key_bounce_timing[i] = self.bounce_for_key(i);
            }
            self.keys[player][i] = pressed;
        }
        self.update_joyp();
    }

    /// GB_joypad_run
    pub(crate) fn joypad_run(&mut self, cycles: u32) {
        if self.joypad_is_stable {
            return;
        }
        let mut should_update_joyp = self.use_faux_analog[0];
        self.joypad_is_stable = true;
        if self.joyp_switching_delay != 0 {
            self.joypad_is_stable = false;
            if self.joyp_switching_delay as u32 > cycles {
                self.joyp_switching_delay -= cycles as u8;
            } else {
                self.joyp_switching_delay = 0;
                self.io_registers[io::JOYP] = (self.joyp_switch_value & 0xF0) | (self.io_registers[io::JOYP] & 0x0F);
                should_update_joyp = true;
            }
        }

        for i in 0..GB_KEY_MAX {
            if self.key_bounce_timing[i] != 0 {
                self.joypad_is_stable = false;
                should_update_joyp = true;
                if self.key_bounce_timing[i] as u32 > cycles {
                    self.key_bounce_timing[i] -= cycles as u16;
                } else {
                    self.key_bounce_timing[i] = 0;
                }
            }
        }

        if should_update_joyp {
            self.update_joyp();
        }
    }

    pub fn get_joyp_accessed(&self) -> bool { self.joyp_accessed }
    pub fn clear_joyp_accessed(&mut self) { self.joyp_accessed = false; }
    pub fn set_allow_illegal_inputs(&mut self, allow: bool) { self.illegal_inputs_allowed = allow; }
    pub fn set_emulate_joypad_bouncing(&mut self, emulate: bool) { self.no_bouncing_emulation = !emulate; }

    pub fn set_use_faux_analog_inputs(&mut self, player: usize, use_: bool) {
        if self.use_faux_analog[player] == use_ {
            return;
        }
        self.use_faux_analog[player] = use_;
        for key in GB_KEY_RIGHT..=GB_KEY_DOWN {
            self.keys[player][key] = false;
        }
        self.update_joyp();
    }

    pub fn set_faux_analog_inputs(&mut self, player: usize, mut x: f64, mut y: f64) {
        x = x.clamp(-1.0, 1.0);
        y = y.clamp(-1.0, 1.0);
        let mut abs_x = x.abs();
        let mut abs_y = y.abs();
        if abs_x <= 0.1 {
            x = 0.0;
            abs_x = 0.0;
        }
        if abs_y <= 0.1 {
            y = 0.0;
            abs_y = 0.0;
        }
        if x == 0.0 && y == 0.0 {
            self.faux_analog_inputs[player] = (0, 0);
        } else {
            if x != 0.0 {
                abs_x = (abs_x - 0.1) / 0.9;
                x = if x > 0.0 { abs_x } else { -abs_x };
            }
            if y != 0.0 {
                abs_y = (abs_y - 0.1) / 0.9;
                y = if y > 0.0 { abs_y } else { -abs_y };
            }
            let distance = (x * x + y * y).sqrt().min(1.0);
            let multiplier = 8.0 * distance / abs_x.max(abs_y);
            self.faux_analog_inputs[player] = ((x * multiplier).round() as i8, (y * multiplier).round() as i8);
        }
        self.update_joyp();
    }

    /// GB_update_faux_analog
    pub(crate) fn update_faux_analog(&mut self) {
        self.faux_analog_ticks = self.faux_analog_ticks.wrapping_add(1);
        for i in 0..4 {
            if !self.use_faux_analog[i] {
                continue;
            }
            let (x, y) = self.faux_analog_inputs[i];
            if (x != 0 && x != 8 && x != -8) || (y != 0 && y != 8 && y != -8) {
                self.joypad_is_stable = false;
                return;
            }
        }
    }
}
