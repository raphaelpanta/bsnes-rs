//! Port of SameBoy `camera.c`.
//!
//! The C version keeps `noise_seed` in a file-level static; here it is thread-local.

use crate::gb::*;
use std::cell::Cell;

pub const GB_CAMERA_SHOOT_AND_1D_FLAGS: usize = 0;
pub const GB_CAMERA_GAIN_AND_EDGE_ENHACEMENT_FLAGS: usize = 1;
pub const GB_CAMERA_EXPOSURE_HIGH: usize = 2;
pub const GB_CAMERA_EXPOSURE_LOW: usize = 3;
pub const GB_CAMERA_EDGE_ENHANCEMENT_INVERT_AND_VOLTAGE: usize = 4;
pub const GB_CAMERA_DITHERING_PATTERN_START: usize = 6;
pub const GB_CAMERA_DITHERING_PATTERN_END: usize = 0x35;

thread_local! {
    static NOISE_SEED: Cell<u32> = const { Cell::new(0) };
}

fn generate_noise(x: u8, y: u8) -> u8 {
    let mut value: u32 = ((x as u32) * 151 + (y as u32) * 149) ^ NOISE_SEED.with(|s| s.get());
    let mut hash: u32 = 0;
    while value != 0 {
        hash <<= 1;
        if hash & 0x100 != 0 {
            hash ^= 0x101;
        }
        if value & 0x8000_0000 != 0 {
            hash ^= 0xA1;
        }
        value <<= 1;
    }
    hash as u8
}

const GAIN_VALUES: [f64; 32] = [
    0.8809390, 0.9149149, 0.9457498, 0.9739758, 1.0000000, 1.0241412, 1.0466537, 1.0677433, 1.0875793, 1.1240310,
    1.1568911, 1.1868043, 1.2142561, 1.2396208, 1.2743837, 1.3157323, 1.3525190, 1.3856512, 1.4157897, 1.4434309,
    1.4689574, 1.4926697, 1.5148087, 1.5355703, 1.5551159, 1.5735801, 1.5910762, 1.6077008, 1.6235366, 1.6386550,
    1.6531183, 1.6669808,
];

const EDGE_ENHANCEMENT_RATIOS: [f64; 8] = [0.5, 0.75, 1.0, 1.25, 2.0, 3.0, 4.0, 5.0];

impl Gameboy {
    fn get_processed_color(&mut self, mut x: u8, mut y: u8) -> i64 {
        if x == 128 {
            x = 127;
        } else if x > 128 {
            x = 0;
        }
        if y == 112 {
            y = 111;
        } else if y >= 112 {
            y = 0;
        }

        let mut color: i64 = if self.has_cb(cb::CAMERA_GET_PIXEL) {
            self.cb_camera_get_pixel(x, y) as i64
        } else {
            generate_noise(x, y) as i64
        };

        /* Multiply color by gain value */
        color = (color as f64
            * GAIN_VALUES[(self.camera_registers[GB_CAMERA_GAIN_AND_EDGE_ENHACEMENT_FLAGS] & 0x1F) as usize])
            as i64;

        /* Color is multiplied by the exposure register to simulate exposure. */
        let exposure = ((self.camera_registers[GB_CAMERA_EXPOSURE_HIGH] as i64) << 8)
            + self.camera_registers[GB_CAMERA_EXPOSURE_LOW] as i64;
        color = color * exposure / 0x1000;

        color
    }

    /// GB_camera_read_image
    pub(crate) fn camera_read_image(&mut self, addr: u16) -> u8 {
        let tile_x = (addr / 0x10 % 0x10) as u8;
        let tile_y = (addr / 0x10 / 0x10) as u8;

        let y = (((addr >> 1) & 0x7) as u8).wrapping_add(tile_y.wrapping_mul(8));
        let bit = (addr & 1) as u32;

        let mut ret: u8 = 0;

        let start = tile_x.wrapping_mul(8);
        let end = tile_x as u32 * 8 + 8;
        let mut x = start;
        while (x as u32) < end {
            let mut color = self.get_processed_color(x, y);

            let edge_enhancement_ratio = EDGE_ENHANCEMENT_RATIOS
                [((self.camera_registers[GB_CAMERA_EDGE_ENHANCEMENT_INVERT_AND_VOLTAGE] >> 4) & 0x7) as usize];
            if (self.camera_registers[GB_CAMERA_GAIN_AND_EDGE_ENHACEMENT_FLAGS] & 0xE0) == 0xE0 {
                color = (color as f64 + (color * 4) as f64 * edge_enhancement_ratio) as i64;
                let c = self.get_processed_color(x.wrapping_sub(1), y);
                color = (color as f64 - c as f64 * edge_enhancement_ratio) as i64;
                let c = self.get_processed_color(x.wrapping_add(1), y);
                color = (color as f64 - c as f64 * edge_enhancement_ratio) as i64;
                let c = self.get_processed_color(x, y.wrapping_sub(1));
                color = (color as f64 - c as f64 * edge_enhancement_ratio) as i64;
                let c = self.get_processed_color(x, y.wrapping_add(1));
                color = (color as f64 - c as f64 * edge_enhancement_ratio) as i64;
            }

            /* The camera's registers are used as a threshold pattern, which defines the dithering */
            let pattern_base = (((x & 3) + (y & 3) * 4) * 3) as usize + GB_CAMERA_DITHERING_PATTERN_START;

            if color < self.camera_registers[pattern_base] as i64 {
                color = 3;
            } else if color < self.camera_registers[pattern_base + 1] as i64 {
                color = 2;
            } else if color < self.camera_registers[pattern_base + 2] as i64 {
                color = 1;
            } else {
                color = 0;
            }

            ret <<= 1;
            ret |= ((color >> bit) & 1) as u8;
            x = x.wrapping_add(1);
        }

        ret
    }

    /// GB_set_camera_update_request_callback side effect: call when a camera update request
    /// callback becomes installed while the camera is processing.
    pub fn camera_update_request_callback_installed(&mut self) {
        if self.camera_countdown > 0 {
            self.log("Camera update request callback set while camera was proccessing, clearing camera countdown.\n");
            self.camera_countdown = 0;
            self.camera_updated();
        }
    }

    /// GB_camera_updated
    pub fn camera_updated(&mut self) {
        self.camera_registers[GB_CAMERA_SHOOT_AND_1D_FLAGS] &= !1;
    }

    /// GB_camera_write_register
    pub(crate) fn camera_write_register(&mut self, addr: u16, mut value: u8) {
        let addr = (addr & 0x7F) as usize;
        if addr == GB_CAMERA_SHOOT_AND_1D_FLAGS {
            value &= 0x7;
            let seed = crate::random::random() as u32;
            NOISE_SEED.with(|s| s.set(seed));
            if (value & 1) != 0 && (self.camera_registers[GB_CAMERA_SHOOT_AND_1D_FLAGS] & 1) == 0 {
                if self.has_cb(cb::CAMERA_UPDATE_REQUEST) {
                    self.cb_camera_update_request();
                } else {
                    /* If no callback is set, wait the amount of time the real camera would take before clearing the busy bit */
                    let exposure = ((self.camera_registers[GB_CAMERA_EXPOSURE_HIGH] as u16) << 8)
                        | self.camera_registers[GB_CAMERA_EXPOSURE_LOW] as u16;
                    self.camera_countdown = 129792
                        + (if self.camera_registers[GB_CAMERA_GAIN_AND_EDGE_ENHACEMENT_FLAGS] & 0x80 != 0 { 0 } else { 2048 })
                        + (exposure as i32 * 64)
                        + (self.camera_alignment & 4) as i32;
                }
            }

            if (value & 1) == 0 && (self.camera_registers[GB_CAMERA_SHOOT_AND_1D_FLAGS] & 1) != 0 {
                /* We don't support cancelling a camera shoot */
                self.log("ROM attempted to cancel camera shoot, which is currently not supported. The camera shoot will not be cancelled.\n");
                value |= 1;
            }

            self.camera_registers[GB_CAMERA_SHOOT_AND_1D_FLAGS] = value;
        } else {
            if addr >= 0x36 {
                let msg = format!("Wrote invalid camera register {:02x}: {:2x}\n", addr, value);
                self.log(&msg);
                return;
            }
            self.camera_registers[addr] = value;
        }
    }

    /// GB_camera_read_register
    pub(crate) fn camera_read_register(&mut self, addr: u16) -> u8 {
        if (addr & 0x7F) == 0 {
            return self.camera_registers[GB_CAMERA_SHOOT_AND_1D_FLAGS];
        }
        0
    }
}
