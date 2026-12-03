//! Port of SameBoy `timing.c`.
//!
//! bsnes builds with timekeeping enabled, but every bsnes model sets `turbo = true` with a zero
//! turbo cap, so `GB_timing_sync` never sleeps; `GB_timing_sync_turbo` (frame skipping in turbo)
//! is ported exactly (it uses the host clock).

use crate::gb::*;
use crate::mbc::MbcType;

const TAC_TRIGGER_BITS: [u16; 4] = [512, 8, 32, 128];

/// time(NULL)
pub(crate) fn time_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn get_nanoseconds() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0)
}

const IR_DECAY: i32 = 31500;
const IR_WARMUP: i32 = 19900;
const IR_THRESHOLD: i32 = 240;
const IR_MAX: i32 = IR_THRESHOLD * 2 + IR_DECAY + 268;

impl Gameboy {
    /// GB_timing_sync_turbo: returns true if the frame should be skipped.
    pub(crate) fn timing_sync_turbo(&mut self) -> bool {
        if !self.turbo_dont_skip {
            let nanoseconds = get_nanoseconds();
            if nanoseconds <= self.last_render as i64 + 1_000_000_000 / 60 {
                return true;
            }
            self.last_render = nanoseconds as u64;
        }
        false
    }

    /// GB_timing_sync
    pub(crate) fn timing_sync(&mut self) {
        /* Prevent syncing if not enough time has passed.*/
        if self.cycles_since_last_sync < (LCDC_PERIOD / 3) as u64 {
            return;
        }

        let target_clock_rate: u32;
        if self.turbo {
            if self.turbo_cap_multiplier != 0.0 {
                target_clock_rate = (self.get_clock_rate() as f64 * self.turbo_cap_multiplier) as u32;
            } else {
                self.cycles_since_last_sync = 0;
                self.cb_update_input_hint();
                return;
            }
        } else {
            target_clock_rate = self.get_clock_rate();
        }

        let target_nanoseconds = self.cycles_since_last_sync * 1_000_000_000 / 2 / target_clock_rate as u64;
        let nanoseconds = get_nanoseconds();
        let time_to_sleep = target_nanoseconds as i64 + self.last_sync as i64 - nanoseconds;
        let limit = LCDC_PERIOD as i64 * 1_200_000_000 / target_clock_rate as i64;
        if time_to_sleep > 0 && time_to_sleep < limit {
            std::thread::sleep(std::time::Duration::from_nanos(time_to_sleep as u64));
            self.last_sync = self.last_sync.wrapping_add(target_nanoseconds);
        } else {
            if time_to_sleep < 0 && -time_to_sleep < limit {
                return;
            }
            self.last_sync = nanoseconds as u64;
        }

        self.cycles_since_last_sync = 0;
        self.cb_update_input_hint();
    }

    fn ir_run(&mut self, cycles: u32) {
        let mbc = self.cartridge_type.mbc_type;
        if (self.model > model::CGB_E || !self.cgb_mode) && mbc != MbcType::Huc1 && mbc != MbcType::Huc3 {
            return;
        }
        let is_sensing = (self.io_registers[io::RP] & 0xC0) == 0xC0
            || (mbc == MbcType::Huc1 && self.huc1.ir_mode)
            || (mbc == MbcType::Huc3 && self.huc3.mode == 0xE);
        if is_sensing && (self.infrared_input || self.cart_ir || (self.io_registers[io::RP] & 1) != 0) {
            self.ir_sensor += cycles as i32;
            if self.ir_sensor > IR_MAX {
                self.ir_sensor = IR_MAX;
            }
            self.effective_ir_input = self.ir_sensor >= IR_WARMUP + IR_THRESHOLD
                && self.ir_sensor <= IR_WARMUP + IR_THRESHOLD + IR_DECAY;
        } else {
            let target: i32 = if is_sensing { IR_WARMUP } else { 0 };
            let cycles = cycles as i32;
            if self.ir_sensor < target {
                self.ir_sensor += cycles;
            } else if self.ir_sensor <= target + cycles {
                self.ir_sensor = target;
            } else {
                self.ir_sensor -= cycles;
            }
            self.effective_ir_input = false;
        }
    }

    fn advance_tima_state_machine(&mut self) {
        if self.tima_reload_state == GB_TIMA_RELOADED {
            self.tima_reload_state = GB_TIMA_RUNNING;
        } else if self.tima_reload_state == GB_TIMA_RELOADING {
            self.io_registers[io::IF] |= 4;
            self.tima_reload_state = GB_TIMA_RELOADED;
        }
    }

    fn increase_tima(&mut self) {
        self.io_registers[io::TIMA] = self.io_registers[io::TIMA].wrapping_add(1);
        if self.io_registers[io::TIMA] == 0 {
            self.io_registers[io::TIMA] = self.io_registers[io::TMA];
            self.tima_reload_state = GB_TIMA_RELOADING;
        }
    }

    /// GB_serial_master_edge (printer branch omitted: printer never connected in bsnes).
    pub(crate) fn serial_master_edge(&mut self) {
        self.serial_master_clock ^= true;

        if !self.serial_master_clock && (self.io_registers[io::SC] & 0x81) == 0x81 {
            self.serial_count += 1;
            if self.serial_count == 8 {
                self.serial_count = 0;
                self.io_registers[io::SC] &= !0x80;
                self.io_registers[io::IF] |= 8;
            }

            self.io_registers[io::SB] <<= 1;

            if self.has_cb(cb::SERIAL_BIT_END) {
                let bit = self.cb_serial_bit_end();
                self.io_registers[io::SB] |= bit as u8;
            } else {
                self.io_registers[io::SB] |= 1;
            }

            if self.serial_count != 0 {
                /* Still more bits to send */
                let bit = self.io_registers[io::SB] & 0x80 != 0;
                self.cb_serial_bit_start(bit);
            }
        }
    }

    /// GB_set_internal_div_counter
    pub(crate) fn set_internal_div_counter(&mut self, value: u16) {
        /* TIMA increases when a specific high-bit becomes a low-bit. */
        let triggers = self.div_counter & !value;
        if (self.io_registers[io::TAC] & 4) != 0
            && (triggers & TAC_TRIGGER_BITS[(self.io_registers[io::TAC] & 3) as usize]) != 0
        {
            self.increase_tima();
        }

        if triggers & self.serial_mask as u16 != 0 {
            self.serial_master_edge();
        }

        /* TODO: Can switching to double speed mode trigger an event? */
        let apu_bit: u16 = if self.cgb_double_speed { 0x2000 } else { 0x1000 };
        if triggers & apu_bit != 0 {
            self.apu_div_event();
        } else {
            let secondary_triggers = !self.div_counter & value;
            if secondary_triggers & apu_bit != 0 {
                self.apu_div_secondary_event();
            }
        }
        self.div_counter = value;
    }

    fn timers_run(&mut self, cycles: u8) {
        if self.stopped {
            if self.is_cgb() {
                self.apu.apu_cycles = self.apu.apu_cycles.wrapping_add(1 << (!self.cgb_double_speed) as u32);
            }
            self.apu_output.sample_cycles = self
                .apu_output
                .sample_cycles
                .wrapping_add((self.apu_output.sample_rate << (!self.cgb_double_speed) as u32) << 1);
            return;
        }

        // GB_STATE_MACHINE(gb, div, cycles, 1)
        self.div_cycles += cycles as i32;
        if self.div_cycles <= 0 {
            return;
        }
        let mut state = self.div_state;
        loop {
            match state {
                1 | 2 => {
                    // loop body (resumed after GB_SLEEP(div, 1, 3) or GB_SLEEP(div, 2, 4))
                    self.advance_tima_state_machine();
                    let v = self.div_counter.wrapping_add(4);
                    self.set_internal_div_counter(v);
                    self.apu.apu_cycles = self.apu.apu_cycles.wrapping_add(1 << (!self.cgb_double_speed) as u32);
                    self.apu_output.sample_cycles = self
                        .apu_output
                        .sample_cycles
                        .wrapping_add((self.apu_output.sample_rate << (!self.cgb_double_speed) as u32) << 1);
                    // GB_SLEEP(gb, div, 2, 4)
                    self.div_cycles -= 4;
                    if self.div_cycles <= 0 {
                        self.div_state = 2;
                        return;
                    }
                    state = 2;
                }
                _ => {
                    // GB_SLEEP(gb, div, 1, 3)
                    self.div_cycles -= 3;
                    if self.div_cycles <= 0 {
                        self.div_state = 1;
                        return;
                    }
                    state = 1;
                }
            }
        }
    }

    pub fn set_rtc_mode(&mut self, mode: u8) {
        if self.rtc_mode != mode {
            self.rtc_mode = mode;
            self.rtc_cycles = 0;
            self.last_rtc_second = time_now();
        }
    }

    pub fn set_rtc_multiplier(&mut self, multiplier: f64) {
        if multiplier == 1.0 {
            self.rtc_second_length = 0;
            return;
        }
        self.rtc_second_length = (self.get_unmultiplied_clock_rate() as f64 * 2.0 * multiplier) as u32;
    }

    /// GB_rtc_set_time
    pub(crate) fn rtc_set_time(&mut self, current_time: u64) {
        if self.cartridge_type.mbc_type == MbcType::Huc3 {
            while self.last_rtc_second / 60 < current_time / 60 {
                self.last_rtc_second += 60;
                self.huc3.minutes = self.huc3.minutes.wrapping_add(1);
                if self.huc3.minutes == 60 * 24 {
                    self.huc3.days = self.huc3.days.wrapping_add(1);
                    self.huc3.minutes = 0;
                }
            }
            return;
        }

        let running = if self.cartridge_type.mbc_type == MbcType::Tpp1 {
            self.tpp1_mr4 & 0x4 != 0
        } else {
            (self.rtc_real.high() & 0x40) == 0
        };
        if !running {
            return;
        }
        let tpp1 = self.cartridge_type.mbc_type == MbcType::Tpp1;

        while self.last_rtc_second + 60 * 60 * 24 < current_time {
            self.last_rtc_second += 60 * 60 * 24;
            if tpp1 {
                // if (++weekday == 7) { weekday = 0; if (++weeks == 0) mr4 |= 8; }
                self.tpp1_inc_weekday();
            } else {
                let d = self.rtc_real.days().wrapping_add(1);
                self.rtc_real.set_days(d);
                if d == 0 {
                    if self.rtc_real.high() & 1 != 0 {
                        /* Bit 8 of days*/
                        let h = self.rtc_real.high() | 0x80; /* Overflow bit */
                        self.rtc_real.set_high(h);
                    }
                    let h = self.rtc_real.high() ^ 1;
                    self.rtc_real.set_high(h);
                }
            }
        }

        while self.last_rtc_second < current_time {
            self.last_rtc_second += 1;
            let s = self.rtc_real.seconds().wrapping_add(1);
            self.rtc_real.set_seconds(s);
            if s != 60 {
                continue;
            }
            self.rtc_real.set_seconds(0);

            let m = self.rtc_real.minutes().wrapping_add(1);
            self.rtc_real.set_minutes(m);
            if m != 60 {
                continue;
            }
            self.rtc_real.set_minutes(0);

            if tpp1 {
                let h = (self.rtc_real.tpp1_hours() + 1) & 0x1F;
                self.rtc_real.set_tpp1_hours(h);
                if h != 24 {
                    continue;
                }
                self.rtc_real.set_tpp1_hours(0);
                if self.tpp1_inc_weekday() {
                    continue;
                }
            } else {
                let h = self.rtc_real.hours().wrapping_add(1);
                self.rtc_real.set_hours(h);
                if h != 24 {
                    continue;
                }
                self.rtc_real.set_hours(0);

                let d = self.rtc_real.days().wrapping_add(1);
                self.rtc_real.set_days(d);
                if d != 0 {
                    continue;
                }

                if self.rtc_real.high() & 1 != 0 {
                    let h = self.rtc_real.high() | 0x80;
                    self.rtc_real.set_high(h);
                }
                let h = self.rtc_real.high() ^ 1;
                self.rtc_real.set_high(h);
            }
        }
    }

    /// `if (++weekday != 7) continue; weekday = 0; if (++weeks == 0) mr4 |= 8;`
    /// Returns true when the caller should `continue` (weekday did not reach 7).
    fn tpp1_inc_weekday(&mut self) -> bool {
        let wd = (self.rtc_real.tpp1_weekday() + 1) & 7;
        self.rtc_real.set_tpp1_weekday(wd);
        if wd != 7 {
            return true;
        }
        self.rtc_real.set_tpp1_weekday(0);
        let w = self.rtc_real.tpp1_weeks().wrapping_add(1);
        self.rtc_real.set_tpp1_weeks(w);
        if w == 0 {
            self.tpp1_mr4 |= 8; /* Overflow bit */
        }
        false
    }

    fn rtc_run(&mut self, cycles: u8) {
        if self.cartridge_type.mbc_type != MbcType::Huc3 && !self.cartridge_type.has_rtc {
            return;
        }
        self.rtc_cycles = self.rtc_cycles.wrapping_add(cycles as u32);
        let current_time: u64;
        let rtc_second_length = if self.rtc_second_length != 0 {
            self.rtc_second_length
        } else {
            self.get_unmultiplied_clock_rate() * 2
        };

        match self.rtc_mode {
            GB_RTC_MODE_SYNC_TO_HOST => {
                // Sync in a 1/32s resolution
                if self.rtc_cycles < self.get_unmultiplied_clock_rate() / 16 {
                    return;
                }
                self.rtc_cycles -= self.get_unmultiplied_clock_rate() / 16;
                current_time = time_now();
            }
            _ => {
                if self.cartridge_type.mbc_type != MbcType::Huc3 && (self.rtc_real.high() & 0x40) != 0 {
                    self.rtc_cycles = self.rtc_cycles.wrapping_sub(cycles as u32);
                    return;
                }
                if self.rtc_cycles < rtc_second_length {
                    return;
                }
                self.rtc_cycles -= rtc_second_length;
                current_time = self.last_rtc_second + 1;
            }
        }

        self.rtc_set_time(current_time);
    }

    fn camera_run(&mut self, cycles: u8) {
        /* Do we have a camera? */
        if self.cartridge_type.mbc_type != MbcType::Camera {
            return;
        }
        /* PHI does not run in halt nor stop mode */
        if self.halted || self.stopped {
            return;
        }
        /* Only every other PHI is used (as the camera wants a 512KiHz clock) */
        self.camera_alignment = self.camera_alignment.wrapping_add(cycles);

        /* Is the camera processing an image? */
        if self.camera_countdown == 0 {
            return;
        }

        self.camera_countdown -= cycles as i32;
        if self.camera_countdown <= 0 {
            self.camera_countdown = 0;
            self.camera_updated();
        }
    }

    /// GB_advance_cycles
    pub(crate) fn advance_cycles(&mut self, mut cycles: u8) {
        if self.speed_switch_countdown != 0 {
            if self.speed_switch_countdown == cycles {
                self.cgb_double_speed ^= true;
                self.speed_switch_countdown = 0;
            } else if self.speed_switch_countdown > cycles {
                self.speed_switch_countdown -= cycles;
            } else {
                let old_cycles = self.speed_switch_countdown;
                cycles -= old_cycles;
                self.speed_switch_countdown = 0;
                self.advance_cycles(old_cycles);
                self.cgb_double_speed ^= true;
            }
        }
        self.apu.pcm_mask = [0xFF, 0xFF];
        // Affected by speed boost
        self.dma_cycles = cycles as u16;

        self.timers_run(cycles);
        self.camera_run(cycles);

        if self.speed_switch_halt_countdown != 0 {
            self.speed_switch_halt_countdown -= cycles as i32;
            if self.speed_switch_halt_countdown <= 0 {
                self.speed_switch_halt_countdown = 0;
                self.halted = false;
            }
        }

        if self.speed_switch_freeze != 0 {
            if self.speed_switch_freeze >= cycles {
                self.speed_switch_freeze -= cycles;
                return;
            }
            cycles -= self.speed_switch_freeze;
            self.speed_switch_freeze = 0;
        }

        if !self.cgb_double_speed {
            cycles <<= 1;
        }

        // Not affected by speed boost
        if self.io_registers[io::LCDC] & GB_LCDC_ENABLE != 0 {
            self.double_speed_alignment = self.double_speed_alignment.wrapping_add(cycles);
        }
        self.cycles_since_last_sync += cycles as u64;
        self.cycles_since_run = self.cycles_since_run.wrapping_add(cycles as u32);

        self.rumble_on_cycles = self.rumble_on_cycles.wrapping_add((self.rumble_strength & 3) as u32);
        self.rumble_off_cycles = self.rumble_off_cycles.wrapping_add(((self.rumble_strength & 3) ^ 3) as u32);

        if self.data_bus_decay_countdown != 0 {
            if self.data_bus_decay_countdown <= cycles as u32 {
                self.data_bus_decay_countdown = 0;
                self.data_bus = 0xFF;
            } else {
                self.data_bus_decay_countdown -= cycles as u32;
            }
        }

        self.joypad_run(cycles as u32);
        self.apu_run(false);
        self.display_run(cycles as u32, false);
        if !self.stopped {
            // TODO: Verify what happens in STOP mode
            self.dma_run();
        }
        self.ir_run(cycles as u32);
        self.rtc_run(cycles);
    }

    /// GB_emulate_timer_glitch
    pub(crate) fn emulate_timer_glitch(&mut self, old_tac: u8, new_tac: u8) {
        /* Glitch only happens when old_tac is enabled. */
        if old_tac & 4 == 0 {
            return;
        }
        let old_clocks = TAC_TRIGGER_BITS[(old_tac & 3) as usize];
        let new_clocks = TAC_TRIGGER_BITS[(new_tac & 3) as usize];

        /* The bit used for overflow testing must have been 1 */
        if self.div_counter & old_clocks != 0 {
            /* And now either the timer must be disabled, or the new bit used for overflow testing be 0. */
            if new_tac & 4 == 0 || self.div_counter & new_clocks == 0 {
                self.increase_tima();
            }
        }
    }
}
