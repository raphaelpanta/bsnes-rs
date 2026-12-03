//! Port of SameBoy `rumble.c`.

use crate::apu::{GB_NOISE, GB_SQUARE_1};
use crate::gb::*;
use crate::mbc::MbcType;

impl Gameboy {
    pub fn set_rumble_mode(&mut self, mode: u8) {
        self.rumble_mode = mode;
        if self.has_cb(cb::RUMBLE) {
            self.cb_rumble(0.0);
        }
    }

    /// GB_handle_rumble
    pub(crate) fn handle_rumble(&mut self) {
        if !self.has_cb(cb::RUMBLE) {
            return;
        }
        if self.rumble_mode == GB_RUMBLE_DISABLED {
            return;
        }
        if self.cartridge_type.has_rumble
            && (self.cartridge_type.mbc_type != MbcType::Tpp1 || (self.rom[0x153] & 1) != 0)
        {
            if self.rumble_on_cycles + self.rumble_off_cycles != 0 {
                let v = self.rumble_on_cycles as f64 / (self.rumble_on_cycles + self.rumble_off_cycles) as f64;
                self.cb_rumble(v);
                self.rumble_on_cycles = 0;
                self.rumble_off_cycles = 0;
            }
        } else if self.rumble_mode == GB_RUMBLE_ALL_GAMES {
            let nr50 = self.io_registers[io::NR50] as u32;
            let nr51 = self.io_registers[io::NR51];
            let nr43 = self.io_registers[io::NR43] as u32;
            let nr10 = self.io_registers[io::NR10] as u32;
            let volume = (nr50 & 7) + 1 + ((nr50 >> 4) & 7) + 1;
            let ch4_volume = volume * ((nr51 & 8 != 0) as u32 + (nr51 & 0x80 != 0) as u32);
            let ch1_volume = volume * ((nr51 & 1 != 0) as u32 + (nr51 & 0x10 != 0) as u32);
            let mut ch4_divisor = (nr43 & 0x07) << 1;
            if ch4_divisor == 0 {
                ch4_divisor = 1;
            }
            let ch4_sample_length = (ch4_divisor << (nr43 >> 4)).wrapping_sub(1);

            let cv = self.apu.noise_channel.current_volume as i32;
            let len = (ch4_sample_length.wrapping_mul(if self.apu.noise_channel.narrow { 8 } else { 1 })).min(4096);
            let mut ch4_rumble =
                (len as f64 * ((cv * cv * ch4_volume as i32) as f64 / 32.0 - 50.0) - 2048.0) / 2048.0;
            ch4_rumble = ch4_rumble.min(1.0).max(0.0);

            let mut ch1_rumble = 0.0;
            if (nr10 & 0x7) != 0 && (nr10 & 0x70) != 0 {
                let sweep_speed = (nr10 & 7) as f64 / ((nr10 >> 4) & 7) as f64;
                ch1_rumble = self.apu.square_channels[GB_SQUARE_1].current_volume as f64 * ch1_volume as f64 / 32.0
                    * sweep_speed
                    / 8.0
                    - 0.5;
                ch1_rumble = ch1_rumble.min(1.0).max(0.0);
            }

            if !self.apu.is_active[GB_NOISE] {
                ch4_rumble = 0.0;
            }
            if !self.apu.is_active[GB_SQUARE_1] {
                ch1_rumble = 0.0;
            }

            self.cb_rumble((ch1_rumble / 2.0 + ch4_rumble).max(0.0).min(1.0));
        }
    }
}
