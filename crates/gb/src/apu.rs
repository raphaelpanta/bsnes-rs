//! Port of SameBoy `apu.c` / `apu.h`.
//!
//! All model branches (DMG/MGB/SGB/SGB2/CGB/AGB) are ported.  Not ported: audio recording to a
//! file (`GB_start_audio_recording`/`GB_stop_audio_recording`) and the SGB HLE intro check in
//! `render()` (`gb->sgb` is always NULL in this port).  The interference generator uses a local
//! PRNG instead of libc `rand()` (only active with a non-zero interference volume, which bsnes
//! never sets).

use crate::gb::*;

pub const GB_BAND_LIMITED_WIDTH: usize = 64;
pub const GB_BAND_LIMITED_PHASES: usize = 256;
pub const GB_QUICK_MULTIPLY_COUNT: usize = 64;
pub const GB_BAND_LIMITED_ONE: i32 = 0x10000;
pub const DAC_DECAY_SPEED: u32 = 20000;
pub const DAC_ATTACK_SPEED: u32 = 20000;
pub const MAX_CH_AMP: u32 = 0xFF0;
pub const CH_STEP: u32 = MAX_CH_AMP / 0xF / 8;

pub const GB_SQUARE_1: usize = 0;
pub const GB_SQUARE_2: usize = 1;
pub const GB_WAVE: usize = 2;
pub const GB_NOISE: usize = 3;
pub const GB_N_CHANNELS: usize = 4;

// skip_div_event
pub const GB_SKIP_DIV_EVENT_INACTIVE: u8 = 0;
pub const GB_SKIP_DIV_EVENT_SKIPPED: u8 = 1;
pub const GB_SKIP_DIV_EVENT_SKIP: u8 = 2;

/// GB_sample_t
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Sample {
    pub left: i16,
    pub right: i16,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct DoubleSample {
    pub left: f64,
    pub right: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum HighpassMode {
    #[default]
    Off,
    Accurate,
    RemoveDcOffset,
}

/// GB_envelope_clock_t (bitfields locked:1, clock:1, should_lock:1)
#[derive(Clone, Copy, Default, Debug)]
pub struct EnvelopeClock {
    pub locked: bool,
    pub clock: bool,
    pub should_lock: bool,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct SquareChannel {
    pub pulse_length: u16,
    pub current_volume: u8,
    pub volume_countdown: u8,
    pub current_sample_index: u8,
    pub sample_surpressed: bool,
    pub sample_countdown: u16,
    pub sample_length: u16,
    pub length_enabled: bool,
    pub envelope_clock: EnvelopeClock,
    pub delay: u8,
    pub did_tick: bool,
    pub just_reloaded: bool,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct WaveChannel {
    pub enable: bool,
    pub pulse_length: u16,
    pub shift: u8,
    pub sample_length: u16,
    pub length_enabled: bool,
    pub sample_countdown: u16,
    pub current_sample_index: u8,
    pub current_sample_byte: u8,
    pub wave_form_just_read: bool,
    pub pulsed: bool,
    pub bugged_read_countdown: u8,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct NoiseChannel {
    pub pulse_length: u16,
    pub current_volume: u8,
    pub volume_countdown: u8,
    pub lfsr: u16,
    pub narrow: bool,
    pub counter_countdown: u8,
    pub counter: u16,
    pub length_enabled: bool,
    pub alignment: u8,
    pub current_lfsr_sample: bool,
    pub delta: i8,
    pub countdown_reloaded: bool,
    pub dmg_delayed_start: u8,
    pub envelope_clock: EnvelopeClock,
}

/// GB_apu_t (saved state)
#[derive(Clone, Copy, Default, Debug)]
pub struct Apu {
    pub global_enable: bool,
    pub apu_cycles: u16,
    pub samples: [u8; GB_N_CHANNELS],
    pub is_active: [bool; GB_N_CHANNELS],
    pub div_divider: u8,
    pub lf_div: u8,
    pub square_sweep_countdown: u8,
    pub square_sweep_calculate_countdown: u8,
    pub square_sweep_calculate_countdown_reload_timer: u8,
    pub sweep_length_addend: u16,
    pub shadow_sweep_sample_length: u16,
    pub unshifted_sweep: bool,
    pub square_sweep_instant_calculation_done: bool,
    pub channel_1_restart_hold: u8,
    pub channel1_completed_addend: u16,
    pub square_channels: [SquareChannel; 2],
    pub wave_channel: WaveChannel,
    pub noise_channel: NoiseChannel,
    pub skip_div_event: u8,
    pub pcm_mask: [u8; 2],
    pub apu_cycles_in_2mhz: bool,
}

#[derive(Clone, Copy, Default, Debug)]
pub struct BandLimitedFrame {
    pub left: i32,
    pub right: i32,
}

/// GB_band_limited_t
#[derive(Clone, Copy, Debug)]
pub struct BandLimited {
    pub buffer: [BandLimitedFrame; GB_BAND_LIMITED_WIDTH * 2],
    pub output: BandLimitedFrame,
    pub pos: u8,
    pub input: Sample,
}

impl Default for BandLimited {
    fn default() -> Self {
        BandLimited {
            buffer: [BandLimitedFrame::default(); GB_BAND_LIMITED_WIDTH * 2],
            output: BandLimitedFrame::default(),
            pos: 0,
            input: Sample::default(),
        }
    }
}

/// GB_apu_output_t (unsaved; audio recording to file is not ported)
#[derive(Clone, Debug)]
pub struct ApuOutput {
    pub sample_rate: u32,
    pub sample_cycles: u32,
    pub max_cycles_per_sample: u32,
    pub cycles_since_render: u32,
    pub sample_fraction: u32,
    pub quick_fraction_multiply_cache: [u32; GB_QUICK_MULTIPLY_COUNT],
    pub band_limited: [BandLimited; GB_N_CHANNELS],
    pub dac_discharge: [f64; GB_N_CHANNELS],
    pub channel_muted: [bool; GB_N_CHANNELS],
    pub edge_triggered: [bool; GB_N_CHANNELS],
    pub highpass_mode: HighpassMode,
    pub highpass_rate: f64,
    pub highpass_diff: DoubleSample,
    pub interference_volume: f64,
    pub interference_highpass: f64,
    pub square_sweep_disable_stepping: bool,
}

impl Default for ApuOutput {
    fn default() -> Self {
        ApuOutput {
            sample_rate: 0,
            sample_cycles: 0,
            max_cycles_per_sample: 0,
            cycles_since_render: 0,
            sample_fraction: 0,
            quick_fraction_multiply_cache: [0; GB_QUICK_MULTIPLY_COUNT],
            band_limited: [BandLimited::default(); GB_N_CHANNELS],
            dac_discharge: [0.0; GB_N_CHANNELS],
            channel_muted: [false; GB_N_CHANNELS],
            edge_triggered: [false; GB_N_CHANNELS],
            highpass_mode: HighpassMode::Off,
            highpass_rate: 0.0,
            highpass_diff: DoubleSample::default(),
            interference_volume: 0.0,
            interference_highpass: 0.0,
            square_sweep_disable_stepping: false,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Band limited synthesis (loosely based on http://www.slack.net/~ant/bl-synth/)
// ---------------------------------------------------------------------------------------------

static BAND_LIMITED_STEPS: std::sync::OnceLock<Box<[[i32; GB_BAND_LIMITED_WIDTH]; GB_BAND_LIMITED_PHASES]>> =
    std::sync::OnceLock::new();

fn band_limited_steps() -> &'static [[i32; GB_BAND_LIMITED_WIDTH]; GB_BAND_LIMITED_PHASES] {
    BAND_LIMITED_STEPS.get_or_init(band_limited_init)
}

fn band_limited_init() -> Box<[[i32; GB_BAND_LIMITED_WIDTH]; GB_BAND_LIMITED_PHASES]> {
    use std::f64::consts::PI;
    let master_size = GB_BAND_LIMITED_WIDTH * GB_BAND_LIMITED_PHASES;
    let mut master = vec![0f64; master_size];

    let lowpass = 15.0 / 16.0; // 1.0 means using Nyquist as the exact cutoff
    let to_angle = PI / GB_BAND_LIMITED_PHASES as f64 * lowpass;
    let mut sum = 0.0;
    for i in 0..master_size as i32 {
        // Exact Blackman window
        let a0 = 7938.0 / 18608.0;
        let a1 = 9240.0 / 18608.0;
        let a2 = 1430.0 / 18608.0;
        let window_angle = (2.0 * PI * i as f64) / (master_size as f64);
        let window = a0 - a1 * window_angle.cos() + a2 * (2.0 * window_angle).cos();

        let angle = (i - master_size as i32 / 2) as f64 * to_angle;
        let v = (if angle == 0.0 { 1.0 } else { angle.sin() / angle }) * window;
        master[i as usize] = v;
        sum += v;
    }

    for m in master.iter_mut() {
        *m /= sum;
    }

    let mut steps = Box::new([[0i32; GB_BAND_LIMITED_WIDTH]; GB_BAND_LIMITED_PHASES]);
    for phase in 0..GB_BAND_LIMITED_PHASES as i32 {
        let mut error: i32 = GB_BAND_LIMITED_ONE;
        for i in 0..GB_BAND_LIMITED_WIDTH as i32 {
            let mut sum = 0.0;
            for j in 0..GB_BAND_LIMITED_PHASES as i32 {
                let index = i * GB_BAND_LIMITED_PHASES as i32 - phase + j;
                if index >= 0 {
                    sum += master[index as usize];
                }
            }
            let cur = (sum * GB_BAND_LIMITED_ONE as f64) as i32;
            error = error.wrapping_sub(cur);
            steps[phase as usize][i as usize] = cur;
        }
        // Make sure the deltas sum to 1.0
        steps[phase as usize][GB_BAND_LIMITED_WIDTH / 2] =
            steps[phase as usize][GB_BAND_LIMITED_WIDTH / 2].wrapping_add(error);
    }
    steps
}

const BL_MASK: u32 = (GB_BAND_LIMITED_WIDTH * 2 - 1) as u32;

fn band_limited_update(bl: &mut BandLimited, input: &Sample, phase: u32) {
    if *input == bl.input {
        return;
    }
    let delay = phase / GB_BAND_LIMITED_PHASES as u32;
    let phase = (phase & (GB_BAND_LIMITED_PHASES as u32 - 1)) as usize;
    let dl = input.left as i32 - bl.input.left as i32;
    let dr = input.right as i32 - bl.input.right as i32;
    bl.input = *input;
    let steps = &band_limited_steps()[phase];
    for i in 0..GB_BAND_LIMITED_WIDTH as u32 {
        let offset = (i.wrapping_add(bl.pos as u32).wrapping_add(delay) & BL_MASK) as usize;
        bl.buffer[offset].left = bl.buffer[offset].left.wrapping_add(dl.wrapping_mul(steps[i as usize]));
        bl.buffer[offset].right = bl.buffer[offset].right.wrapping_add(dr.wrapping_mul(steps[i as usize]));
    }
}

fn band_limited_update_unfiltered(bl: &mut BandLimited, input: &Sample, delay: u32) {
    if *input == bl.input {
        return;
    }
    let dl = input.left as i32 - bl.input.left as i32;
    let dr = input.right as i32 - bl.input.right as i32;
    bl.input = *input;
    let offset = ((bl.pos as u32).wrapping_add(delay) & BL_MASK) as usize;
    bl.buffer[offset].left = bl.buffer[offset].left.wrapping_add(dl.wrapping_mul(GB_BAND_LIMITED_ONE));
    bl.buffer[offset].right = bl.buffer[offset].right.wrapping_add(dr.wrapping_mul(GB_BAND_LIMITED_ONE));
}

fn band_limited_read(bl: &mut BandLimited, multiplier: u32) -> Sample {
    let pos = bl.pos as usize;
    bl.output.left = bl.output.left.wrapping_add(bl.buffer[pos].left);
    bl.output.right = bl.output.right.wrapping_add(bl.buffer[pos].right);
    bl.buffer[pos] = BandLimitedFrame::default();
    bl.pos = ((bl.pos as u32 + 1) & BL_MASK) as u8;
    // int32 * uint32 is evaluated in unsigned 32-bit arithmetic in C
    Sample {
        left: ((bl.output.left as u32).wrapping_mul(multiplier) / GB_BAND_LIMITED_ONE as u32) as i16,
        right: ((bl.output.right as u32).wrapping_mul(multiplier) / GB_BAND_LIMITED_ONE as u32) as i16,
    }
}

const DUTIES: [u8; 32] = [
    0, 0, 0, 0, 0, 0, 0, 1, //
    1, 0, 0, 0, 0, 0, 0, 1, //
    1, 0, 0, 0, 0, 1, 1, 1, //
    0, 1, 1, 1, 1, 1, 1, 0,
];

fn smooth(x: f64) -> f64 {
    3.0 * x * x - 2.0 * x * x * x
}

/// Stand-in for libc rand() used by the interference generator.
fn host_rand() -> u32 {
    use std::cell::Cell;
    thread_local!(static S: Cell<u32> = const { Cell::new(1) });
    S.with(|s| {
        let n = s.get().wrapping_mul(1103515245).wrapping_add(12345);
        s.set(n);
        (n >> 16) & 0x7FFF
    })
}

#[inline]
fn set_envelope_clock(clock: &mut EnvelopeClock, value: bool, direction: bool, volume: u8) {
    if clock.clock == value {
        return;
    }
    if value {
        clock.clock = true;
        clock.should_lock = (volume == 0xF && direction) || (volume == 0x0 && !direction);
    } else {
        clock.clock = false;
        clock.locked |= clock.should_lock;
    }
}

fn nrx2_glitch_inner(volume: &mut u8, value: u8, old_value: u8, countdown: &mut u8, lock: &mut EnvelopeClock) {
    if lock.clock {
        *countdown = value & 7;
    }
    let mut should_tick = (value & 7) != 0 && (old_value & 7) == 0 && !lock.locked;
    let should_invert = ((value & 8) ^ (old_value & 8)) != 0;

    if (value & 0xF) == 8 && (old_value & 0xF) == 8 && !lock.locked {
        should_tick = true;
    }

    if should_invert {
        if value & 8 != 0 {
            if (old_value & 7) == 0 && !lock.locked {
                *volume ^= 0xF;
            } else {
                *volume = 0xEu8.wrapping_sub(*volume);
                *volume &= 0xF;
            }
            should_tick = false; // Somehow prevents ticking?
        } else {
            *volume = 0x10u8.wrapping_sub(*volume);
            *volume &= 0xF;
        }
    }
    if should_tick {
        if value & 8 != 0 {
            *volume = volume.wrapping_add(1);
        } else {
            *volume = volume.wrapping_sub(1);
        }
        *volume &= 0xF;
    } else if (value & 7) == 0 && lock.clock {
        set_envelope_clock(lock, false, false, 0);
    }
}

#[derive(Clone, Copy)]
enum Nrx2Target {
    Square(usize),
    Noise,
}

impl Gameboy {
    #[inline]
    fn sample_fraction_multiply(&self, multiplier: u32) -> u32 {
        if multiplier == 0 {
            return 0;
        }
        if multiplier < GB_QUICK_MULTIPLY_COUNT as u32 + 1 {
            return self.apu_output.quick_fraction_multiply_cache[(multiplier - 1) as usize];
        }
        self.apu_output.quick_fraction_multiply_cache[0].wrapping_mul(multiplier)
    }

    /// GB_apu_is_DAC_enabled
    pub fn is_dac_enabled(&self, index: usize) -> bool {
        if self.model > model::CGB_E {
            /* On the AGB, mixing is done digitally, so there are no per-channel DACs. */
            return true;
        }
        match index {
            GB_SQUARE_1 => self.io_registers[io::NR12] & 0xF8 != 0,
            GB_SQUARE_2 => self.io_registers[io::NR22] & 0xF8 != 0,
            GB_WAVE => self.apu.wave_channel.enable,
            GB_NOISE => self.io_registers[io::NR42] & 0xF8 != 0,
            _ => false,
        }
    }

    fn agb_bias_for_channel(&self, index: usize) -> u8 {
        if !self.apu.is_active[index] {
            return 0;
        }
        match index {
            GB_SQUARE_1 => self.apu.square_channels[GB_SQUARE_1].current_volume,
            GB_SQUARE_2 => self.apu.square_channels[GB_SQUARE_2].current_volume,
            GB_WAVE => 0,
            _ => self.apu.noise_channel.current_volume,
        }
    }

    #[inline]
    fn push_channel_output(&mut self, index: usize, output: &Sample, cycles_offset: u32) {
        if self.apu_output.max_cycles_per_sample == 1 {
            band_limited_update_unfiltered(&mut self.apu_output.band_limited[index], output, cycles_offset);
        } else {
            let phase = ((self
                .apu_output
                .sample_fraction
                .wrapping_add(self.sample_fraction_multiply(cycles_offset))
                >> 8)
                .wrapping_mul(GB_BAND_LIMITED_PHASES as u32))
                >> 20;
            band_limited_update(&mut self.apu_output.band_limited[index], output, phase);
        }
    }

    fn update_sample(&mut self, index: usize, mut value: i8, cycles_offset: u32) {
        if self.model > model::CGB_E {
            /* On the AGB, because no analog mixing is done, the behavior of NR51 is a bit different.
               A channel that is not connected to a terminal is idenitcal to a connected channel
               playing PCM sample 0. */
            self.apu.samples[index] = value as u8;

            if self.apu_output.sample_rate != 0 {
                let right_volume = (self.io_registers[io::NR50] & 7) as i32 + 1;
                let left_volume = ((self.io_registers[io::NR50] >> 4) & 7) as i32 + 1;
                let mut silence: i32 = 0;
                if index == GB_WAVE {
                    /* For some reason, channel 3 is inverted on the AGB, and has a different "silence" value */
                    value ^= 0xF;
                    silence = 7 * 2;
                }
                let bias = self.agb_bias_for_channel(index) as i32;
                let left = self.io_registers[io::NR51] & (0x10 << index) != 0;
                let right = self.io_registers[io::NR51] & (1 << index) != 0;
                let v = value as i32;
                let mut output = Sample {
                    left: ((0xF - if left { v * 2 + bias } else { silence }) * left_volume) as i16,
                    right: ((0xF - if right { v * 2 + bias } else { silence }) * right_volume) as i16,
                };
                if self.apu_output.channel_muted[index] {
                    output = Sample::default();
                }
                self.push_channel_output(index, &output, cycles_offset);
            }
            return;
        }

        if value == 0 && self.apu.samples[index] == 0 {
            return;
        }

        if !self.is_dac_enabled(index) {
            value = self.apu.samples[index] as i8;
        } else {
            self.apu.samples[index] = value as u8;
        }

        if self.apu_output.sample_rate != 0 {
            let mut right_volume: i32 = 0;
            if self.io_registers[io::NR51] & (1 << index) != 0 {
                right_volume = (self.io_registers[io::NR50] & 7) as i32 + 1;
            }
            let mut left_volume: i32 = 0;
            if self.io_registers[io::NR51] & (0x10 << index) != 0 {
                left_volume = ((self.io_registers[io::NR50] >> 4) & 7) as i32 + 1;
            }
            let mut output = Sample::default();
            if !self.apu_output.channel_muted[index] {
                let v = 0xF - value as i32 * 2;
                output = Sample { left: (v * left_volume) as i16, right: (v * right_volume) as i16 };
            }
            self.push_channel_output(index, &output, cycles_offset);
        }
    }

    fn interference(&self) -> i32 {
        /* These aren't scientifically measured, but based on ear based on several recordings */
        let mut ret: i32 = 0;
        let max = MAX_CH_AMP as i32;
        if self.halted {
            if self.model <= model::CGB_E {
                ret -= max / 5;
            } else {
                ret -= max / 12;
            }
        }
        if self.io_registers[io::LCDC] & GB_LCDC_ENABLE != 0 {
            ret += max / 7;
            if (self.io_registers[io::STAT] & 3) == 3 && self.model <= model::CGB_E {
                ret += max / 14;
            } else if (self.io_registers[io::STAT] & 3) == 1 {
                ret -= max / 7;
            }
        }
        if self.apu.global_enable {
            ret += max / 10;
        }
        if self.is_cgb() && self.model <= model::CGB_E && (self.io_registers[io::RP] & 1) != 0 {
            ret += max / 10;
        }
        if !self.is_cgb() {
            ret /= 4;
        }
        ret += (host_rand() % (MAX_CH_AMP / 12)) as i32;
        ret
    }

    fn render(&mut self) {
        let mut output = Sample::default();

        for i in 0..GB_N_CHANNELS {
            let mut multiplier: f64 = CH_STEP as f64;

            if self.model <= model::CGB_E {
                if !self.is_dac_enabled(i) {
                    self.apu_output.dac_discharge[i] -= DAC_DECAY_SPEED as f64 / self.apu_output.sample_rate as f64;
                    if self.apu_output.dac_discharge[i] < 0.0 {
                        multiplier = 0.0;
                        self.apu_output.dac_discharge[i] = 0.0;
                    } else {
                        multiplier *= smooth(self.apu_output.dac_discharge[i]);
                    }
                } else {
                    self.apu_output.dac_discharge[i] += DAC_ATTACK_SPEED as f64 / self.apu_output.sample_rate as f64;
                    if self.apu_output.dac_discharge[i] > 1.0 {
                        self.apu_output.dac_discharge[i] = 1.0;
                    } else {
                        multiplier *= smooth(self.apu_output.dac_discharge[i]);
                    }
                }
            }

            let channel_output = band_limited_read(&mut self.apu_output.band_limited[i], multiplier as u32);
            output.left = output.left.wrapping_add(channel_output.left);
            output.right = output.right.wrapping_add(channel_output.right);
        }
        self.apu_output.cycles_since_render = 0;
        if self.apu_output.sample_fraction < (1 << 28) {
            self.apu_output.sample_fraction = 0;
        } else {
            self.apu_output.sample_fraction -= 1 << 28;
        }

        // if (gb->sgb && gb->sgb->intro_animation < GB_SGB_INTRO_ANIMATION_LENGTH) return;
        // (gb->sgb is always NULL in this port)

        let mut filtered_output = if self.apu_output.highpass_mode != HighpassMode::Off {
            Sample {
                left: output.left.wrapping_sub(self.apu_output.highpass_diff.left as i32 as i16),
                right: output.right.wrapping_sub(self.apu_output.highpass_diff.right as i32 as i16),
            }
        } else {
            output
        };

        match self.apu_output.highpass_mode {
            HighpassMode::Off => {
                self.apu_output.highpass_diff = DoubleSample { left: 0.0, right: 0.0 };
            }
            HighpassMode::Accurate => {
                let rate = self.apu_output.highpass_rate;
                let d = self.apu_output.highpass_diff;
                self.apu_output.highpass_diff = DoubleSample {
                    left: output.left as f64 - (output.left as f64 - d.left) * rate,
                    right: output.right as f64 - (output.right as f64 - d.right) * rate,
                };
            }
            HighpassMode::RemoveDcOffset => {
                let mut mask = self.io_registers[io::NR51] as u32;
                let mut left_volume: u32 = 0;
                let mut right_volume: u32 = 0;
                for i in (0..GB_N_CHANNELS).rev() {
                    if self.is_dac_enabled(i) {
                        if mask & 1 != 0 {
                            left_volume += ((self.io_registers[io::NR50] as u32 & 7) + 1) * CH_STEP * 0xF;
                        }
                        if mask & 0x10 != 0 {
                            right_volume += (((self.io_registers[io::NR50] as u32 >> 4) & 7) + 1) * CH_STEP * 0xF;
                        }
                    }
                    mask >>= 1;
                }
                let rate = self.apu_output.highpass_rate;
                let d = self.apu_output.highpass_diff;
                self.apu_output.highpass_diff = DoubleSample {
                    left: left_volume as f64 * (1.0 - rate) + d.left * rate,
                    right: right_volume as f64 * (1.0 - rate) + d.right * rate,
                };
            }
        }

        if self.apu_output.interference_volume != 0.0 {
            let mut interference_bias = self.interference();
            let interference_sample =
                (interference_bias as f64 - self.apu_output.interference_highpass) as i32 as i16;
            let rate = self.apu_output.highpass_rate;
            self.apu_output.interference_highpass =
                self.apu_output.interference_highpass * rate + (1.0 - rate) * interference_sample as f64;
            interference_bias = (interference_bias as f64 * self.apu_output.interference_volume) as i32;

            filtered_output.left = (filtered_output.left as i32 + interference_bias).clamp(-0x8000, 0x7FFF) as i16;
            filtered_output.right = (filtered_output.right as i32 + interference_bias).clamp(-0x8000, 0x7FFF) as i16;
        }
        self.cb_sample(&mut filtered_output);
    }

    fn update_square_sample(&mut self, index: usize, cycles: u32) {
        if self.apu.square_channels[index].sample_surpressed {
            if self.model > model::CGB_E {
                let s = self.apu.samples[index] as i8;
                self.update_sample(index, s, 0);
            }
            return;
        }
        let duty = self.io_registers[if index == GB_SQUARE_1 { io::NR11 } else { io::NR21 }] >> 6;
        let ch = &self.apu.square_channels[index];
        let v = if DUTIES[ch.current_sample_index as usize + duty as usize * 8] != 0 {
            ch.current_volume as i8
        } else {
            0
        };
        self.update_sample(index, v, cycles);
    }

    #[inline]
    fn update_wave_sample(&mut self, cycles: u32) {
        let w = &self.apu.wave_channel;
        let v = if w.current_sample_index & 1 != 0 {
            (w.current_sample_byte & 0xF) >> w.shift
        } else {
            (w.current_sample_byte >> 4) >> w.shift
        };
        self.update_sample(GB_WAVE, v as i8, cycles);
    }

    fn nrx2_glitch(&mut self, target: Nrx2Target, value: u8, old_value: u8) {
        let (mut volume, mut countdown, mut lock) = match target {
            Nrx2Target::Square(i) => {
                let c = &self.apu.square_channels[i];
                (c.current_volume, c.volume_countdown, c.envelope_clock)
            }
            Nrx2Target::Noise => {
                let c = &self.apu.noise_channel;
                (c.current_volume, c.volume_countdown, c.envelope_clock)
            }
        };
        if self.model <= model::CGB_C {
            nrx2_glitch_inner(&mut volume, 0xFF, old_value, &mut countdown, &mut lock);
            nrx2_glitch_inner(&mut volume, value, 0xFF, &mut countdown, &mut lock);
        } else {
            nrx2_glitch_inner(&mut volume, value, old_value, &mut countdown, &mut lock);
        }
        match target {
            Nrx2Target::Square(i) => {
                let c = &mut self.apu.square_channels[i];
                c.current_volume = volume;
                c.volume_countdown = countdown;
                c.envelope_clock = lock;
            }
            Nrx2Target::Noise => {
                let c = &mut self.apu.noise_channel;
                c.current_volume = volume;
                c.volume_countdown = countdown;
                c.envelope_clock = lock;
            }
        }
    }

    fn tick_square_envelope(&mut self, index: usize) {
        set_envelope_clock(&mut self.apu.square_channels[index].envelope_clock, false, false, 0);
        if self.apu.square_channels[index].envelope_clock.locked {
            return;
        }
        let nrx2 = self.io_registers[if index == GB_SQUARE_1 { io::NR12 } else { io::NR22 }];

        if nrx2 & 7 == 0 {
            return;
        }
        if self.cgb_double_speed {
            if index == GB_SQUARE_1 {
                self.apu.pcm_mask[0] &= self.apu.square_channels[GB_SQUARE_1].current_volume | 0xF1;
            } else {
                self.apu.pcm_mask[0] &= (self.apu.square_channels[GB_SQUARE_2].current_volume << 2) | 0x1F;
            }
        }

        set_envelope_clock(&mut self.apu.square_channels[index].envelope_clock, false, false, 0);

        let ch = &mut self.apu.square_channels[index];
        if nrx2 & 8 != 0 {
            ch.current_volume = ch.current_volume.wrapping_add(1);
        } else {
            ch.current_volume = ch.current_volume.wrapping_sub(1);
        }

        if self.apu.is_active[index] {
            self.update_square_sample(index, 0);
        }
    }

    fn tick_noise_envelope(&mut self) {
        set_envelope_clock(&mut self.apu.noise_channel.envelope_clock, false, false, 0);
        if self.apu.noise_channel.envelope_clock.locked {
            return;
        }
        let nr42 = self.io_registers[io::NR42];
        if nr42 & 7 == 0 {
            return;
        }
        if self.cgb_double_speed {
            self.apu.pcm_mask[0] &= (self.apu.noise_channel.current_volume << 2) | 0x1F;
        }
        let ch = &mut self.apu.noise_channel;
        if nr42 & 8 != 0 {
            ch.current_volume = ch.current_volume.wrapping_add(1);
        } else {
            ch.current_volume = ch.current_volume.wrapping_sub(1);
        }
        if self.apu.is_active[GB_NOISE] {
            let v = if self.apu.noise_channel.lfsr & 1 != 0 { self.apu.noise_channel.current_volume as i8 } else { 0 };
            self.update_sample(GB_NOISE, v, 0);
        }
    }

    fn sweep_calculation_done(&mut self, cycles: u32) {
        /* APU bug: sweep frequency is checked after adding the sweep delta twice */
        if self.apu.channel_1_restart_hold == 0 {
            self.apu.shadow_sweep_sample_length = self.apu.square_channels[GB_SQUARE_1].sample_length;
        }
        if self.io_registers[io::NR10] & 8 != 0 {
            self.apu.sweep_length_addend ^= 0x7FF;
        }
        if self.apu.shadow_sweep_sample_length as u32 + self.apu.sweep_length_addend as u32 > 0x7FF
            && self.io_registers[io::NR10] & 8 == 0
        {
            self.apu.is_active[GB_SQUARE_1] = false;
            let off = (self.apu.square_sweep_calculate_countdown as u32 * 2).wrapping_sub(cycles);
            self.update_sample(GB_SQUARE_1, 0, off);
        }
        self.apu.channel1_completed_addend = self.apu.sweep_length_addend;
    }

    fn trigger_sweep_calculation(&mut self) {
        let nr10 = self.io_registers[io::NR10];
        if (nr10 & 0x70) != 0 && self.apu.square_sweep_countdown == 7 {
            if nr10 & 0x07 != 0 {
                let v = self
                    .apu
                    .sweep_length_addend
                    .wrapping_add(self.apu.shadow_sweep_sample_length)
                    .wrapping_add((nr10 & 0x8 != 0) as u16);
                self.apu.square_channels[GB_SQUARE_1].sample_length = v & 0x7FF;
            }
            if self.apu.channel_1_restart_hold == 0 {
                self.apu.sweep_length_addend = self.apu.square_channels[GB_SQUARE_1].sample_length;
                self.apu.sweep_length_addend >>= nr10 & 7;
            }

            /* Recalculation and overflow check only occurs after a delay */
            self.apu.square_sweep_calculate_countdown = nr10 & 0x7;
            // TODO: this is a hack because DIV write timing is inaccurate. Will probably break on odd mode.
            self.apu.square_sweep_calculate_countdown_reload_timer = 1 + self.apu.lf_div;
            if !self.cgb_double_speed && self.during_div_write {
                self.apu.square_sweep_calculate_countdown_reload_timer = 1;
            }
            self.apu.unshifted_sweep = nr10 & 0x7 == 0;
            self.apu.square_sweep_countdown = ((nr10 >> 4) & 7) ^ 7;
            if self.apu.square_sweep_calculate_countdown == 0 {
                self.apu.square_sweep_instant_calculation_done = true;
            }
        }
    }

    /// GB_apu_div_event
    pub(crate) fn apu_div_event(&mut self) {
        self.apu_run(true);
        if !self.apu.global_enable {
            return;
        }
        if self.apu.skip_div_event == GB_SKIP_DIV_EVENT_SKIP {
            self.apu.skip_div_event = GB_SKIP_DIV_EVENT_SKIPPED;
            return;
        }
        if self.apu.skip_div_event == GB_SKIP_DIV_EVENT_SKIPPED {
            self.apu.skip_div_event = GB_SKIP_DIV_EVENT_INACTIVE;
        } else {
            self.apu.div_divider = self.apu.div_divider.wrapping_add(1);
        }

        if (self.apu.div_divider & 7) == 7 {
            for i in (0..=GB_SQUARE_2).rev() {
                let ch = &mut self.apu.square_channels[i];
                if !ch.envelope_clock.clock {
                    ch.volume_countdown = ch.volume_countdown.wrapping_sub(1) & 7;
                }
            }
            let ch = &mut self.apu.noise_channel;
            if !ch.envelope_clock.clock {
                ch.volume_countdown = ch.volume_countdown.wrapping_sub(1) & 7;
            }
        }

        for i in (0..=GB_SQUARE_2).rev() {
            if self.apu.square_channels[i].envelope_clock.clock {
                self.tick_square_envelope(i);
            }
        }

        if self.apu.noise_channel.envelope_clock.clock {
            self.tick_noise_envelope();
        }

        if (self.apu.div_divider & 1) == 1 {
            for i in (0..=GB_SQUARE_2).rev() {
                if self.apu.square_channels[i].length_enabled && self.apu.square_channels[i].pulse_length != 0 {
                    self.apu.square_channels[i].pulse_length -= 1;
                    if self.apu.square_channels[i].pulse_length == 0 {
                        self.apu.is_active[i] = false;
                        self.update_sample(i, 0, 0);
                    }
                }
            }

            if self.apu.wave_channel.length_enabled && self.apu.wave_channel.pulse_length != 0 {
                self.apu.wave_channel.pulse_length -= 1;
                if self.apu.wave_channel.pulse_length == 0 {
                    if self.apu.is_active[GB_WAVE] && self.model > model::CGB_E {
                        if self.apu.wave_channel.sample_countdown == 0 {
                            self.apu.wave_channel.current_sample_byte = self.io_registers
                                [io::WAV_START + (((self.apu.wave_channel.current_sample_index as usize + 1) & 0xF) >> 1)];
                        } else if self.apu.wave_channel.sample_countdown == 9 {
                            // TODO: wtf?
                            self.apu.wave_channel.current_sample_byte = self.io_registers[io::WAV_START];
                        }
                    }
                    self.apu.is_active[GB_WAVE] = false;
                    self.update_sample(GB_WAVE, 0, 0);
                }
            }

            if self.apu.noise_channel.length_enabled && self.apu.noise_channel.pulse_length != 0 {
                self.apu.noise_channel.pulse_length -= 1;
                if self.apu.noise_channel.pulse_length == 0 {
                    self.apu.is_active[GB_NOISE] = false;
                    self.update_sample(GB_NOISE, 0, 0);
                }
            }
        }

        if (self.apu.div_divider & 3) == 3 {
            self.apu.square_sweep_countdown = self.apu.square_sweep_countdown.wrapping_add(1) & 7;
            self.trigger_sweep_calculation();
        }
    }

    /// GB_apu_div_secondary_event
    pub(crate) fn apu_div_secondary_event(&mut self) {
        self.apu_run(true);
        if !self.apu.global_enable {
            return;
        }
        for i in (0..=GB_SQUARE_2).rev() {
            let nrx2 = self.io_registers[if i == GB_SQUARE_1 { io::NR12 } else { io::NR22 }];
            if self.apu.is_active[i] && self.apu.square_channels[i].volume_countdown == 0 {
                let ch = &mut self.apu.square_channels[i];
                ch.volume_countdown = nrx2 & 7;
                let vol = ch.current_volume;
                set_envelope_clock(&mut ch.envelope_clock, nrx2 & 7 != 0, nrx2 & 8 != 0, vol);
            }
        }

        if self.apu.is_active[GB_NOISE] && self.apu.noise_channel.volume_countdown == 0 {
            let nr42 = self.io_registers[io::NR42];
            let ch = &mut self.apu.noise_channel;
            ch.volume_countdown = nr42 & 7;
            let vol = ch.current_volume;
            set_envelope_clock(&mut ch.envelope_clock, nr42 & 7 != 0, nr42 & 8 != 0, vol);
        }
    }

    fn step_lfsr(&mut self, cycles_offset: u32) {
        let high_bit_mask: u16 = if self.apu.noise_channel.narrow { 0x4040 } else { 0x4000 };
        let lfsr = self.apu.noise_channel.lfsr;
        let new_high_bit = (lfsr ^ (lfsr >> 1) ^ 1) & 1 != 0;
        let ch = &mut self.apu.noise_channel;
        ch.lfsr >>= 1;
        if new_high_bit {
            ch.lfsr |= high_bit_mask;
        } else {
            /* This code is not redundent, it's relevant when switching LFSR widths */
            ch.lfsr &= !high_bit_mask;
        }
        ch.current_lfsr_sample = ch.lfsr & 1 != 0;
        if self.apu.is_active[GB_NOISE] {
            let v = if self.apu.noise_channel.current_lfsr_sample {
                self.apu.noise_channel.current_volume as i8
            } else {
                0
            };
            self.update_sample(GB_NOISE, v, cycles_offset);
        }
    }

    /// GB_apu_run
    pub(crate) fn apu_run(&mut self, mut force: bool) {
        let clock_rate = self.get_clock_rate();
        let orig_force = force;

        let mut cycles: u16;
        'restart: loop {
            cycles = self.apu.apu_cycles;

            if force
                || (cycles as u32 + self.apu_output.cycles_since_render >= self.apu_output.max_cycles_per_sample)
                || (self.apu_output.sample_cycles >= clock_rate)
                || (self.apu.square_sweep_calculate_countdown != 0
                    || self.apu.channel_1_restart_hold != 0
                    || self.apu.square_sweep_calculate_countdown_reload_timer != 0)
                || (self.model <= model::CGB_E
                    && (self.apu.wave_channel.bugged_read_countdown != 0
                        || (self.apu.wave_channel.enable && self.apu.wave_channel.pulsed)))
            {
                force = true;
            }
            if !force {
                return;
            }

            /* Force renders to never be more than max_cycles_per_sample apart by spliting runs. */
            while cycles as u32 + self.apu_output.cycles_since_render > self.apu_output.max_cycles_per_sample {
                /* We're already past max_cycles_per_sample. This can happen when changing clock rates, etc.
                   Let this sample render normally. */
                if self.apu_output.cycles_since_render > self.apu_output.max_cycles_per_sample {
                    break;
                }

                self.apu.apu_cycles =
                    (self.apu_output.max_cycles_per_sample - self.apu_output.cycles_since_render) as u16;

                if self.apu.apu_cycles != 0 {
                    // Run for just enough cycles to reach max_cycles_per_sample
                    cycles = cycles.wrapping_sub(self.apu.apu_cycles);
                    self.apu_run(true);
                    // Re-evaluate force if needed
                    if !orig_force {
                        force = false;
                        self.apu.apu_cycles = cycles;
                        continue 'restart;
                    }
                    // Check if we need another batch
                    continue;
                }

                // Render if needed
                if self.apu_output.sample_cycles >= clock_rate {
                    self.apu_output.sample_cycles -= clock_rate;
                    self.render();
                }
                break;
            }
            break;
        }

        self.apu.apu_cycles = 0;
        if cycles == 0 {
            /* This can happen in pre-CGB stop mode */
            while self.apu_output.sample_cycles >= clock_rate {
                self.apu_output.sample_cycles -= clock_rate;
                self.render();
            }
            return;
        }

        if self.apu.wave_channel.bugged_read_countdown != 0 {
            let mut cycles_left = cycles;
            while cycles_left != 0 {
                cycles_left -= 1;
                self.apu.wave_channel.bugged_read_countdown = self.apu.wave_channel.bugged_read_countdown.wrapping_sub(1);
                if self.apu.wave_channel.bugged_read_countdown == 0 {
                    self.apu.wave_channel.current_sample_byte =
                        self.io_registers[io::WAV_START + (self.address_bus & 0xF) as usize];
                    if self.apu.is_active[GB_WAVE] {
                        self.update_wave_sample(0);
                    }
                    break;
                }
            }
        }

        let mut start_ch4 = false;
        if !self.stopped || self.is_cgb() {
            if self.apu.noise_channel.dmg_delayed_start != 0 {
                let d = self.apu.noise_channel.dmg_delayed_start as u16;
                if d == cycles {
                    self.apu.noise_channel.dmg_delayed_start = 0;
                    start_ch4 = true;
                } else if d > cycles {
                    self.apu.noise_channel.dmg_delayed_start -= cycles as u8;
                } else {
                    /* Split it into two */
                    cycles -= d;
                    self.apu.apu_cycles = d;
                    self.apu_run(true);
                }
            }
            /* To align the square signal to 1MHz */
            self.apu.lf_div ^= (cycles & 1) as u8;
            self.apu.noise_channel.alignment = self.apu.noise_channel.alignment.wrapping_add(cycles as u8);

            let mut sweep_cycles: u32 = cycles as u32 / 2;
            if (cycles & 1) != 0 && self.apu.lf_div == 0 {
                sweep_cycles += 1;
            }

            if self.apu.square_sweep_calculate_countdown_reload_timer as u32 > sweep_cycles {
                self.apu.square_sweep_calculate_countdown_reload_timer -= sweep_cycles as u8;
                sweep_cycles = 0;
            } else {
                if self.apu.square_sweep_calculate_countdown_reload_timer != 0
                    && self.apu.square_sweep_calculate_countdown == 0
                    && self.apu.square_sweep_instant_calculation_done
                {
                    self.sweep_calculation_done(cycles as u32);
                }
                self.apu.square_sweep_instant_calculation_done = false;
                sweep_cycles -= self.apu.square_sweep_calculate_countdown_reload_timer as u32;
                self.apu.square_sweep_calculate_countdown_reload_timer = 0;
            }

            if self.apu.square_sweep_calculate_countdown != 0
                && ((self.io_registers[io::NR10] & 7) != 0 || self.apu.unshifted_sweep)
            {
                // Calculation is paused if the lower bits are 0
                if self.apu.square_sweep_calculate_countdown as u32 > sweep_cycles {
                    self.apu.square_sweep_calculate_countdown -= sweep_cycles as u8;
                } else {
                    self.apu.square_sweep_calculate_countdown = 0;
                    self.sweep_calculation_done(cycles as u32);
                }
            }

            if self.apu.channel_1_restart_hold != 0 {
                if self.apu.channel_1_restart_hold as u16 > cycles {
                    self.apu.channel_1_restart_hold -= cycles as u8;
                } else {
                    self.apu.channel_1_restart_hold = 0;
                }
            }

            for i in GB_SQUARE_1..=GB_SQUARE_2 {
                if self.apu.is_active[i] {
                    let mut cycles_left: u16 = cycles;
                    {
                        let ch = &mut self.apu.square_channels[i];
                        if ch.delay != 0 {
                            if (ch.delay as u16) < cycles_left {
                                ch.delay = 0;
                            } else {
                                ch.delay -= cycles_left as u8;
                            }
                        }
                    }
                    while cycles_left > self.apu.square_channels[i].sample_countdown {
                        let ch = &mut self.apu.square_channels[i];
                        cycles_left = cycles_left.wrapping_sub(ch.sample_countdown.wrapping_add(1));
                        ch.sample_countdown = ((ch.sample_length ^ 0x7FF).wrapping_mul(2)).wrapping_add(1);
                        ch.current_sample_index = ch.current_sample_index.wrapping_add(1) & 0x7;
                        ch.sample_surpressed = false;
                        if cycles_left == 0 && self.apu.samples[i] == 0 {
                            self.apu.pcm_mask[0] &= if i == GB_SQUARE_1 { 0xF0 } else { 0x0F };
                        }
                        self.apu.square_channels[i].did_tick = true;
                        self.update_square_sample(i, (cycles - cycles_left) as u32);

                        let duty = self.io_registers[if i == GB_SQUARE_1 { io::NR11 } else { io::NR21 }] >> 6;
                        let edge_sample_index = [7u8, 7, 5, 1][duty as usize];
                        if self.apu.square_channels[i].current_sample_index == edge_sample_index {
                            self.apu_output.edge_triggered[i] = true;
                        }
                    }
                    let ch = &mut self.apu.square_channels[i];
                    ch.just_reloaded = cycles_left == 0;
                    if cycles_left != 0 {
                        ch.sample_countdown -= cycles_left;
                    }
                }
            }

            self.apu.wave_channel.wave_form_just_read = false;
            if self.apu.is_active[GB_WAVE] {
                let mut cycles_left: u16 = cycles;
                while cycles_left > self.apu.wave_channel.sample_countdown {
                    let w = &mut self.apu.wave_channel;
                    cycles_left = cycles_left.wrapping_sub(w.sample_countdown.wrapping_add(1));
                    w.sample_countdown = w.sample_length ^ 0x7FF;
                    w.current_sample_index = w.current_sample_index.wrapping_add(1) & 0x1F;
                    w.current_sample_byte = self.io_registers[io::WAV_START + (w.current_sample_index >> 1) as usize];
                    self.update_wave_sample((cycles - cycles_left) as u32);
                    self.apu.wave_channel.wave_form_just_read = true;
                    if self.apu.wave_channel.current_sample_index == 0 {
                        self.apu_output.edge_triggered[GB_WAVE] = true;
                    }
                }
                if cycles_left != 0 {
                    self.apu.wave_channel.sample_countdown -= cycles_left;
                    self.apu.wave_channel.wave_form_just_read = false;
                }
            } else if self.apu.wave_channel.enable && self.apu.wave_channel.pulsed && self.model <= model::CGB_E {
                let mut cycles_left: u16 = cycles;
                while cycles_left > self.apu.wave_channel.sample_countdown {
                    let w = &mut self.apu.wave_channel;
                    cycles_left = cycles_left.wrapping_sub(w.sample_countdown.wrapping_add(1));
                    w.sample_countdown = w.sample_length ^ 0x7FF;
                    if cycles_left != 0 {
                        w.current_sample_byte = self.io_registers[io::WAV_START + (self.address_bus & 0xF) as usize];
                    } else {
                        w.bugged_read_countdown = 1;
                    }
                }
                if cycles_left != 0 {
                    self.apu.wave_channel.sample_countdown -= cycles_left;
                }
                if self.apu.wave_channel.sample_countdown == 0 {
                    self.apu.wave_channel.bugged_read_countdown = 2;
                }
            }

            // The noise channel can step even if inactive on the DMG
            if self.apu.is_active[GB_NOISE] || !self.is_cgb() {
                let mut cycles_left: u16 = cycles;
                let mut divisor: u32 = ((self.io_registers[io::NR43] & 0x07) as u32) << 2;
                if divisor == 0 {
                    divisor = 2;
                }
                if self.apu.noise_channel.counter_countdown == 0 {
                    self.apu.noise_channel.counter_countdown = divisor as u8;
                }
                while cycles_left >= self.apu.noise_channel.counter_countdown as u16 {
                    let nr43_shift = self.io_registers[io::NR43] >> 4;
                    let ch = &mut self.apu.noise_channel;
                    cycles_left -= ch.counter_countdown as u16;
                    ch.counter_countdown = (divisor as i32 + ch.delta as i32) as u8;
                    ch.delta = 0;
                    let old_bit = (ch.counter.checked_shr(nr43_shift as u32).unwrap_or(0)) & 1 != 0;
                    ch.counter = ch.counter.wrapping_add(1) & 0x3FFF;
                    let new_bit = (ch.counter.checked_shr(nr43_shift as u32).unwrap_or(0)) & 1 != 0;

                    /* Step LFSR */
                    if new_bit && !old_bit {
                        if cycles_left == 0 && self.apu.samples[GB_NOISE] == 0 {
                            self.apu.pcm_mask[1] &= 0x0F;
                        }
                        self.step_lfsr((cycles - cycles_left) as u32);
                    }
                }
                if cycles_left != 0 {
                    self.apu.noise_channel.counter_countdown =
                        self.apu.noise_channel.counter_countdown.wrapping_sub(cycles_left as u8);
                    self.apu.noise_channel.countdown_reloaded = false;
                } else {
                    self.apu.noise_channel.countdown_reloaded = true;
                    self.apu_output.edge_triggered[GB_NOISE] = true;
                }
            }
        }

        if self.apu_output.sample_rate != 0 {
            self.apu_output.cycles_since_render = self.apu_output.cycles_since_render.wrapping_add(cycles as u32);
            let f = self.sample_fraction_multiply(cycles as u32);
            self.apu_output.sample_fraction = self.apu_output.sample_fraction.wrapping_add(f);

            if self.apu_output.sample_cycles >= clock_rate {
                self.apu_output.sample_cycles -= clock_rate;
                self.render();
            }
        }
        if start_ch4 {
            let v = self.io_registers[io::NR44] | 0x80;
            self.apu_write(io::NR44 as u8, v);
        }
    }

    /// GB_apu_init
    pub(crate) fn apu_init(&mut self) {
        self.apu = Apu::default();
        self.apu.apu_cycles_in_2mhz = true;
        self.apu.lf_div = 1;
        self.apu.wave_channel.shift = 4;
        /* APU glitch: When turning the APU on while DIV's bit 4 (or 5 in double speed mode) is on,
           the first DIV/APU event is skipped. */
        if self.div_counter & (if self.cgb_double_speed { 0x2000 } else { 0x1000 }) != 0 {
            self.apu.skip_div_event = GB_SKIP_DIV_EVENT_SKIP;
            self.apu.div_divider = 1;
        }
        self.apu.square_channels[GB_SQUARE_1].sample_countdown = 0xFFFF;
        self.apu.square_channels[GB_SQUARE_2].sample_countdown = 0xFFFF;
    }

    /// GB_apu_read (`reg` is the I/O register index, NR10..=WAV_END)
    pub(crate) fn apu_read(&mut self, reg: u8) -> u8 {
        self.apu_run(true);
        let mut reg = reg as usize;
        if reg == io::NR52 {
            let mut value: u8 = 0;
            for i in 0..GB_N_CHANNELS {
                value >>= 1;
                if self.apu.is_active[i] {
                    value |= 0x8;
                }
            }
            if self.apu.global_enable {
                value |= 0x80;
            }
            value |= 0x70;
            return value;
        }

        const READ_MASK: [u8; io::WAV_END - io::NR10 + 1] = [
            /* NRX0  NRX1  NRX2  NRX3  NRX4 */
            0x80, 0x3F, 0x00, 0xFF, 0xBF, // NR1X
            0xFF, 0x3F, 0x00, 0xFF, 0xBF, // NR2X
            0x7F, 0xFF, 0x9F, 0xFF, 0xBF, // NR3X
            0xFF, 0xFF, 0x00, 0x00, 0xBF, // NR4X
            0x00, 0x00, 0x70, 0xFF, 0xFF, // NR5X
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, // Unused
            // Wave RAM
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];

        if (io::WAV_START..=io::WAV_END).contains(&reg) && self.apu.is_active[GB_WAVE] {
            if !self.is_cgb() && !self.apu.wave_channel.wave_form_just_read {
                return 0xFF;
            }
            if self.model > model::CGB_E {
                return 0xFF;
            }
            reg = io::WAV_START + self.apu.wave_channel.current_sample_index as usize / 2;
        }

        let mask = if (io::NR10..=io::WAV_END).contains(&reg) { READ_MASK[reg - io::NR10] } else { 0 };
        self.io_registers[reg] | mask
    }

    #[inline]
    fn effective_channel4_counter(&self) -> u16 {
        let mut c = self.apu.noise_channel.counter;
        let nr43 = self.io_registers[io::NR43];
        match self.model {
            model::CGB_B => {
                if c & 8 != 0 { c |= 0xE; }
                if c & 0x80 != 0 { c |= 0xFF; }
                if c & 0x100 != 0 { c |= 0x1; }
                if c & 0x200 != 0 { c |= 0x2; }
                if c & 0x400 != 0 { c |= 0x4; }
                if c & 0x800 != 0 { c |= 0x408; }
                if c & 0x1000 != 0 { c |= 0x10; }
                if c & 0x2000 != 0 { c |= 0x20; }
            }
            model::DMG_B | model::MGB | model::SGB_NTSC | model::SGB_PAL | model::SGB_NTSC_NO_SFC
            | model::SGB_PAL_NO_SFC | model::SGB2 | model::SGB2_NO_SFC | model::CGB_0 | model::CGB_A
            | model::CGB_C => {
                if c & 8 != 0 { c |= 0xE; }
                if c & 0x80 != 0 { c |= 0xFF; }
                if c & 0x100 != 0 { c |= 0x1; }
                if c & 0x200 != 0 { c |= 0x2; }
                if c & 0x400 != 0 { c |= 0x4; }
                if c & 0x800 != 0 {
                    if nr43 & 8 != 0 {
                        c |= 0x400;
                    }
                    c |= 0x8;
                }
                if c & 0x1000 != 0 { c |= 0x10; }
                if c & 0x2000 != 0 { c |= 0x20; }
            }
            model::CGB_D => {
                if c & (if nr43 & 8 != 0 { 0x40 } else { 0x80 }) != 0 { c |= 0xFF; }
                if c & 0x100 != 0 { c |= 0x1; }
                if c & 0x200 != 0 { c |= 0x2; }
                if c & 0x400 != 0 { c |= 0x4; }
                if c & 0x800 != 0 { c |= 0x8; }
                if c & 0x1000 != 0 { c |= 0x10; }
            }
            model::CGB_E => {
                if c & (if nr43 & 8 != 0 { 0x40 } else { 0x80 }) != 0 { c |= 0xFF; }
                if c & 0x1000 != 0 { c |= 0x10; }
            }
            _ => {}
        }
        c
    }

    fn nr10_write_glitch(&mut self, value: u8) {
        // TODO: Check all of these in APU odd mode
        if self.model <= model::CGB_C {
            if self.apu.square_sweep_calculate_countdown_reload_timer == 1 && self.apu.lf_div == 0 {
                if self.cgb_double_speed {
                    const CORRUPTION: [u8; 8] = [7, 7, 5, 7, 3, 3, 5, 7];
                    self.apu.square_sweep_calculate_countdown =
                        CORRUPTION[(self.apu.square_sweep_calculate_countdown & 7) as usize];
                }
            } else if self.apu.square_sweep_calculate_countdown_reload_timer > 1 {
                if self.cgb_double_speed {
                    self.apu.square_sweep_calculate_countdown = value & 7;
                }
            } else if self.apu.square_sweep_calculate_countdown != 0 {
                // No clue why 1 is a special case here
                let mut should_zombie_step = false;
                if self.io_registers[io::NR10] & 7 == 0 {
                    should_zombie_step = (self.apu.lf_div != 0) ^ self.cgb_double_speed;
                } else if self.cgb_double_speed && self.apu.square_sweep_calculate_countdown == 1 {
                    should_zombie_step = true;
                }
                if should_zombie_step {
                    self.apu.square_sweep_calculate_countdown -= 1;
                    if self.apu.square_sweep_calculate_countdown <= 1 {
                        self.apu.square_sweep_calculate_countdown = 0;
                        self.sweep_calculation_done(0);
                    }
                }
            }
        } else {
            if self.apu.square_sweep_calculate_countdown_reload_timer == 2 {
                // Countdown just reloaded, re-reload it
                self.apu.square_sweep_calculate_countdown = value & 0x7;
                if self.apu.square_sweep_calculate_countdown == 0 {
                    self.apu.square_sweep_calculate_countdown_reload_timer = 0;
                }
            }
            if (value & 7) != 0
                && (self.io_registers[io::NR10] & 7) == 0
                && self.apu.lf_div == 0
                && self.apu.square_sweep_calculate_countdown > 1
            {
                self.apu.square_sweep_calculate_countdown -= 1;
                if self.apu.square_sweep_calculate_countdown == 0 {
                    self.sweep_calculation_done(0);
                }
            }
        }
    }

    /// GB_apu_write (`reg` is the I/O register index, NR10..=WAV_END)
    pub(crate) fn apu_write(&mut self, reg: u8, mut value: u8) {
        self.apu_run(true);
        let mut reg = reg as usize;
        if !self.apu.global_enable
            && reg != io::NR52
            && reg < io::WAV_START
            && (self.is_cgb() || (reg != io::NR11 && reg != io::NR21 && reg != io::NR31 && reg != io::NR41))
        {
            return;
        }

        if (io::WAV_START..=io::WAV_END).contains(&reg) && self.apu.is_active[GB_WAVE] {
            if (!self.is_cgb() && !self.apu.wave_channel.wave_form_just_read) || self.model > model::CGB_E {
                return;
            }
            reg = io::WAV_START + self.apu.wave_channel.current_sample_index as usize / 2;
        }

        match reg {
            /* Globals */
            io::NR50 | io::NR51 => {
                self.io_registers[reg] = value;
                /* These registers affect the output of all 4 channels (but not the output of the PCM registers).*/
                /* We call update_samples with the current value so the APU output is updated with the new outputs */
                for i in (0..GB_N_CHANNELS).rev() {
                    let sample = self.apu.samples[i] as i8;
                    self.apu.samples[i] = 0x10; // Invalidate to force update
                    self.update_sample(i, sample, 0);
                }
            }
            io::NR52 => {
                let old_pulse_lengths: [u8; 4] = [
                    self.apu.square_channels[0].pulse_length as u8,
                    self.apu.square_channels[1].pulse_length as u8,
                    self.apu.wave_channel.pulse_length as u8,
                    self.apu.noise_channel.pulse_length as u8,
                ];
                if (value & 0x80) != 0 && !self.apu.global_enable {
                    self.apu_init();
                    self.apu.global_enable = true;
                } else if (value & 0x80) == 0 && self.apu.global_enable {
                    for i in (0..GB_N_CHANNELS).rev() {
                        self.update_sample(i, 0, 0);
                    }
                    self.apu = Apu::default();
                    for r in &mut self.io_registers[io::NR10..io::WAV_START] {
                        *r = 0;
                    }
                    self.apu.global_enable = false;
                    self.apu.apu_cycles_in_2mhz = true;
                }

                if !self.is_cgb() && (value & 0x80) != 0 {
                    self.apu.square_channels[0].pulse_length = old_pulse_lengths[0] as u16;
                    self.apu.square_channels[1].pulse_length = old_pulse_lengths[1] as u16;
                    self.apu.wave_channel.pulse_length = old_pulse_lengths[2] as u16;
                    self.apu.noise_channel.pulse_length = old_pulse_lengths[3] as u16;
                }
            }

            /* Square channels */
            io::NR10 => {
                if self.apu.square_sweep_calculate_countdown != 0
                    || self.apu.square_sweep_calculate_countdown_reload_timer != 0
                {
                    self.nr10_write_glitch(value);
                }
                let mut old_negate = self.io_registers[io::NR10] & 8 != 0;
                self.io_registers[io::NR10] = value;
                if self.model <= model::CGB_C {
                    old_negate = true;
                }
                if self.apu.shadow_sweep_sample_length as u32
                    + self.apu.channel1_completed_addend as u32
                    + old_negate as u32
                    > 0x7FF
                    && (value & 8) == 0
                {
                    self.apu.is_active[GB_SQUARE_1] = false;
                    self.update_sample(GB_SQUARE_1, 0, 0);
                }
                self.trigger_sweep_calculation();
            }

            io::NR11 | io::NR21 => {
                let index = if reg == io::NR21 { GB_SQUARE_2 } else { GB_SQUARE_1 };
                self.apu.square_channels[index].pulse_length = 0x40 - (value & 0x3F) as u16;
                if !self.apu.global_enable {
                    value &= 0x3F;
                }
            }

            io::NR12 | io::NR22 => {
                let index = if reg == io::NR22 { GB_SQUARE_2 } else { GB_SQUARE_1 };
                if (value & 0xF8) == 0 {
                    /* This disables the DAC */
                    self.io_registers[reg] = value;
                    self.apu.is_active[index] = false;
                    self.update_sample(index, 0, 0);
                } else if self.apu.is_active[index] {
                    let old = self.io_registers[reg];
                    self.nrx2_glitch(Nrx2Target::Square(index), value, old);
                    self.update_square_sample(index, 0);
                }
            }

            io::NR13 | io::NR23 => {
                let index = if reg == io::NR23 { GB_SQUARE_2 } else { GB_SQUARE_1 };
                let ch = &mut self.apu.square_channels[index];
                ch.sample_length &= !0xFF;
                ch.sample_length |= value as u16;
                if ch.just_reloaded {
                    ch.sample_countdown = (ch.sample_length ^ 0x7FF) * 2 + 1;
                }
            }

            io::NR14 | io::NR24 => self.write_nrx4_square(reg, value),

            /* Wave channel */
            io::NR30 => {
                self.apu.wave_channel.enable = value & 0x80 != 0;
                if !self.apu.wave_channel.enable {
                    self.apu.wave_channel.pulsed = false;
                    if self.apu.is_active[GB_WAVE] {
                        // Todo: I assume this happens on pre-CGB models; test this with an audible test
                        if self.apu.wave_channel.sample_countdown == 0 && self.model <= model::CGB_E {
                            self.apu.wave_channel.current_sample_byte =
                                self.io_registers[io::WAV_START + (self.pc() & 0xF) as usize];
                        } else if self.apu.wave_channel.wave_form_just_read && self.model <= model::CGB_C {
                            self.apu.wave_channel.current_sample_byte =
                                self.io_registers[io::WAV_START + (io::NR30 & 0xF)];
                        }
                    }
                    self.apu.is_active[GB_WAVE] = false;
                    self.update_sample(GB_WAVE, 0, 0);
                }
            }
            io::NR31 => {
                self.apu.wave_channel.pulse_length = 0x100 - value as u16;
            }
            io::NR32 => {
                self.apu.wave_channel.shift = [4u8, 0, 1, 2][((value >> 5) & 3) as usize];
                if self.apu.is_active[GB_WAVE] {
                    self.update_wave_sample(0);
                }
            }
            io::NR33 => {
                let w = &mut self.apu.wave_channel;
                w.sample_length &= !0xFF;
                w.sample_length |= value as u16;
                if w.bugged_read_countdown == 1 {
                    // Just reloaded countdown
                    /* TODO: not verified with a test ROM yet */
                    w.sample_countdown = w.sample_length ^ 0x7FF;
                }
            }
            io::NR34 => self.write_nr34(value),

            /* Noise Channel */
            io::NR41 => {
                self.apu.noise_channel.pulse_length = 0x40 - (value & 0x3F) as u16;
            }

            io::NR42 => {
                if (value & 0xF8) == 0 {
                    /* This disables the DAC */
                    self.io_registers[reg] = value;
                    self.apu.is_active[GB_NOISE] = false;
                    self.update_sample(GB_NOISE, 0, 0);
                } else if self.apu.is_active[GB_NOISE] {
                    let old = self.io_registers[reg];
                    self.nrx2_glitch(Nrx2Target::Noise, value, old);
                    let v = if self.apu.noise_channel.current_lfsr_sample {
                        self.apu.noise_channel.current_volume as i8
                    } else {
                        0
                    };
                    self.update_sample(GB_NOISE, v, 0);
                }
            }

            io::NR43 => {
                self.apu.noise_channel.narrow = value & 8 != 0;
                let effective_counter = self.effective_channel4_counter();
                let old_bit = (effective_counter >> (self.io_registers[io::NR43] >> 4)) & 1 != 0;
                self.io_registers[io::NR43] = value;
                let new_bit = (effective_counter >> (self.io_registers[io::NR43] >> 4)) & 1 != 0;
                if self.apu.noise_channel.countdown_reloaded {
                    let mut divisor: u32 = ((self.io_registers[io::NR43] & 0x07) as u32) << 2;
                    if divisor == 0 {
                        divisor = 2;
                    }
                    let align = (self.apu.noise_channel.alignment & 3) as usize;
                    let extra: u32 = if divisor == 2 {
                        0
                    } else if self.model > model::CGB_C {
                        [2u32, 1, 0, 3][align]
                    } else {
                        [2u32, 1, 4, 3][align]
                    };
                    self.apu.noise_channel.counter_countdown = (divisor + extra) as u8;
                    self.apu.noise_channel.delta = 0;
                }
                /* Step LFSR */
                if new_bit && (!old_bit || self.model <= model::CGB_C) {
                    if self.model <= model::CGB_C {
                        let previous_narrow = self.apu.noise_channel.narrow;
                        self.apu.noise_channel.narrow = true;
                        self.step_lfsr(0);
                        self.apu.noise_channel.narrow = previous_narrow;
                    } else {
                        self.step_lfsr(0);
                    }
                }
            }

            io::NR44 => self.write_nr44(value),
            _ => {}
        }
        self.io_registers[reg] = value;
    }

    fn write_nrx4_square(&mut self, reg: usize, value: u8) {
        let index = if reg == io::NR24 { GB_SQUARE_2 } else { GB_SQUARE_1 };
        let nrx2_reg = if index == GB_SQUARE_1 { io::NR12 } else { io::NR22 };
        let was_active = self.apu.is_active[index];
        let is_de = self.model == model::CGB_E || self.model == model::CGB_D;
        /* TODO: When the sample length changes right before being updated from ≥$700 to <$700, the countdown
                 should change to the old length, but the current sample should not change. Because our write
                 timing isn't accurate to the T-cycle, we hack around it by stepping the sample index backwards. */
        if (value & 0x80) == 0 && self.apu.is_active[index] && (self.io_registers[reg] & 0x7) == 7 && (value & 7) != 7 {
            let ch = &mut self.apu.square_channels[index];
            if is_de || ch.sample_countdown & 1 != 0 {
                if ch.did_tick && ch.sample_countdown >> 1 == (ch.sample_length ^ 0x7FF) {
                    ch.current_sample_index = ch.current_sample_index.wrapping_sub(1) & 7;
                    ch.sample_surpressed = false;
                }
            }
        }

        let old_sample_length = self.apu.square_channels[index].sample_length;
        {
            let ch = &mut self.apu.square_channels[index];
            ch.sample_length &= 0xFF;
            ch.sample_length |= ((value & 7) as u16) << 8;
            if ch.just_reloaded {
                ch.sample_countdown = (ch.sample_length ^ 0x7FF) * 2 + 1;
            }
        }
        if value & 0x80 != 0 {
            /* Current sample index remains unchanged when restarting channels 1 or 2. It is only reset by
               turning the APU off. */
            let lf_div = self.apu.lf_div;
            let mut force_unsurpressed = false;
            {
                let active = self.apu.is_active[index];
                let ch = &mut self.apu.square_channels[index];
                ch.envelope_clock.locked = false;
                ch.envelope_clock.clock = false;
                ch.did_tick = false;
                if !active {
                    if is_de {
                        if (value & 4) == 0
                            && (((ch.sample_countdown as i32 - ch.delay as i32) / 2) & 0x400) == 0
                        {
                            ch.current_sample_index = ch.current_sample_index.wrapping_add(1) & 0x7;
                            force_unsurpressed = true;
                        }
                    }
                    ch.delay = 6u8.wrapping_sub(lf_div);
                    ch.sample_countdown = ((ch.sample_length ^ 0x7FF) * 2).wrapping_add(ch.delay as u16);
                } else {
                    let mut extra_delay: u8 = 0;
                    if is_de {
                        if !ch.just_reloaded
                            && (value & 4) == 0
                            && (((ch.sample_countdown as i32 - 1 - ch.delay as i32) / 2) & 0x400) == 0
                        {
                            ch.current_sample_index = ch.current_sample_index.wrapping_add(1) & 0x7;
                            ch.sample_surpressed = false;
                        }
                        /* Todo: verify with the schematics what's going on in here */
                        else if ch.sample_length == 0x7FF && old_sample_length != 0x7FF && ch.sample_surpressed {
                            extra_delay += 2;
                        }
                    }
                    /* Timing quirk: if already active, sound starts 2 (2MHz) ticks earlier.*/
                    ch.delay = 4u8.wrapping_sub(lf_div).wrapping_add(extra_delay);
                    ch.sample_countdown = ((ch.sample_length ^ 0x7FF) * 2).wrapping_add(ch.delay as u16);
                }
                ch.current_volume = self.io_registers[nrx2_reg] >> 4;
            }
            /* The volume changes caused by NRX4 sound start take effect instantly (i.e. the effect the previously
               started sound). The playback itself is not instant which is why we don't update the sample for other
               cases. */
            if self.apu.is_active[index] {
                self.update_square_sample(index, 0);
            }

            self.apu.square_channels[index].volume_countdown = self.io_registers[nrx2_reg] & 7;

            if (self.io_registers[nrx2_reg] & 0xF8) != 0 && !self.apu.is_active[index] {
                self.apu.is_active[index] = true;
                self.update_sample(index, 0, 0);
                self.apu.square_channels[index].sample_surpressed = !force_unsurpressed;
            }
            if self.apu.square_channels[index].pulse_length == 0 {
                self.apu.square_channels[index].pulse_length = 0x40;
                self.apu.square_channels[index].length_enabled = false;
            }

            if index == GB_SQUARE_1 {
                let nr10 = self.io_registers[io::NR10];
                self.apu.square_sweep_instant_calculation_done = false;
                self.apu.shadow_sweep_sample_length = 0;
                self.apu.channel1_completed_addend = 0;
                if nr10 & 7 != 0 {
                    /* APU bug: if shift is nonzero, overflow check also occurs on trigger */
                    self.apu.square_sweep_calculate_countdown = nr10 & 0x7;
                    if ((self.apu.lf_div != 0) ^ !self.cgb_double_speed) && self.model <= model::CGB_C {
                        self.apu.square_sweep_calculate_countdown_reload_timer = 3;
                    } else {
                        self.apu.square_sweep_calculate_countdown_reload_timer = 2;
                    }
                    self.apu.unshifted_sweep = false;
                    if !was_active {
                        self.apu.square_sweep_calculate_countdown_reload_timer += 1;
                    }
                    self.apu.sweep_length_addend = self.apu.square_channels[GB_SQUARE_1].sample_length;
                    self.apu.sweep_length_addend >>= nr10 & 7;
                } else {
                    self.apu.sweep_length_addend = 0;
                }
                self.apu.channel_1_restart_hold = 2u8
                    .wrapping_sub(self.apu.lf_div)
                    .wrapping_add(((self.is_cgb() && self.model != model::CGB_D) as u8) * 2);
                self.apu.square_sweep_countdown = ((nr10 >> 4) & 7) ^ 7;
            }
        }

        /* APU glitch - if length is enabled while the DIV-divider's LSB is 1, tick the length once. */
        if ((value & 0x40) != 0 || (self.is_cgb() && self.model <= model::CGB_B))
            && !self.apu.square_channels[index].length_enabled
            && (self.apu.div_divider & 1) != 0
            && self.apu.square_channels[index].pulse_length != 0
        {
            self.apu.square_channels[index].pulse_length -= 1;
            if self.apu.square_channels[index].pulse_length == 0 {
                if value & 0x80 != 0 {
                    self.apu.square_channels[index].pulse_length = 0x3F;
                } else {
                    self.apu.is_active[index] = false;
                    self.update_sample(index, 0, 0);
                }
            }
        }
        self.apu.square_channels[index].length_enabled = value & 0x40 != 0;
    }

    fn write_nr34(&mut self, value: u8) {
        {
            let w = &mut self.apu.wave_channel;
            w.sample_length &= 0xFF;
            w.sample_length |= ((value & 7) as u16) << 8;
        }
        if value & 0x80 != 0 {
            self.apu.wave_channel.pulsed = true;
            /* DMG bug: wave RAM gets corrupted if the channel is retriggerred 1 cycle before the APU
                        reads from it. */
            if !self.is_cgb() && self.apu.is_active[GB_WAVE] && self.apu.wave_channel.sample_countdown == 0 {
                let offset = ((self.apu.wave_channel.current_sample_index as usize + 1) >> 1) & 0xF;
                if offset < 4 && self.model != model::MGB {
                    self.io_registers[io::WAV_START] = self.io_registers[io::WAV_START + offset];
                } else {
                    let src = io::WAV_START + (offset & !3);
                    self.io_registers.copy_within(src..src + 4, io::WAV_START);
                }
            }
            self.apu.wave_channel.current_sample_index = 0;
            if self.apu.is_active[GB_WAVE] && self.apu.wave_channel.sample_countdown == 0 {
                self.apu.wave_channel.current_sample_byte = self.io_registers[io::WAV_START];
            }
            if self.apu.wave_channel.enable {
                self.apu.is_active[GB_WAVE] = true;
                let v = (self.apu.wave_channel.current_sample_byte >> 4) >> self.apu.wave_channel.shift;
                self.update_sample(GB_WAVE, v as i8, 0);
            }
            self.apu.wave_channel.sample_countdown = (self.apu.wave_channel.sample_length ^ 0x7FF) + 3;
            if self.apu.wave_channel.pulse_length == 0 {
                self.apu.wave_channel.pulse_length = 0x100;
                self.apu.wave_channel.length_enabled = false;
            }
            /* Note that we don't change the sample just yet! This was verified on hardware. */
        }

        /* APU glitch - if length is enabled while the DIV-divider's LSB is 1, tick the length once. */
        if ((value & 0x40) != 0 || (self.is_cgb() && self.model <= model::CGB_B))
            && !self.apu.wave_channel.length_enabled
            && (self.apu.div_divider & 1) != 0
            && self.apu.wave_channel.pulse_length != 0
        {
            self.apu.wave_channel.pulse_length -= 1;
            if self.apu.wave_channel.pulse_length == 0 {
                if value & 0x80 != 0 {
                    self.apu.wave_channel.pulse_length = 0xFF;
                } else {
                    self.apu.is_active[GB_WAVE] = false;
                    self.update_sample(GB_WAVE, 0, 0);
                }
            }
        }
        self.apu.wave_channel.length_enabled = value & 0x40 != 0;
    }

    fn write_nr44(&mut self, value: u8) {
        if value & 0x80 != 0 {
            self.apu.noise_channel.envelope_clock.locked = false;
            self.apu.noise_channel.envelope_clock.clock = false;
            if !self.is_cgb() && (self.apu.noise_channel.alignment & 3) != 0 {
                self.apu.noise_channel.dmg_delayed_start = 6;
            } else {
                let nr43 = self.io_registers[io::NR43];
                let mut divisor: u32 = ((nr43 & 0x07) as u32) << 2;
                if divisor == 0 {
                    divisor = 2;
                }
                let lf_div = self.apu.lf_div;
                let ch = &mut self.apu.noise_channel;
                ch.delta = 0;
                ch.counter_countdown = (divisor + 4) as u8;
                if divisor == 2 {
                    if self.model <= model::CGB_C {
                        ch.counter_countdown = ch.counter_countdown.wrapping_add(lf_div);
                        if !self.cgb_double_speed {
                            ch.counter_countdown = ch.counter_countdown.wrapping_sub(1);
                        }
                    } else {
                        ch.counter_countdown = ch.counter_countdown.wrapping_add(1u8.wrapping_sub(lf_div));
                    }
                } else {
                    let align = (ch.alignment & 3) as usize;
                    if self.model <= model::CGB_C {
                        ch.counter_countdown = ch.counter_countdown.wrapping_add([2u8, 1, 4, 3][align]);
                    } else {
                        ch.counter_countdown = ch.counter_countdown.wrapping_add([2u8, 1, 0, 3][align]);
                    }
                    if (ch.alignment.wrapping_add(1) & 3) < 2 {
                        if (nr43 & 0x07) == 1 {
                            ch.counter_countdown = ch.counter_countdown.wrapping_sub(2);
                            ch.delta = 2;
                        } else {
                            ch.counter_countdown = ch.counter_countdown.wrapping_sub(4);
                        }
                    }
                }

                /* TODO: These are quite weird. Verify further */
                if self.model <= model::CGB_C {
                    if self.cgb_double_speed {
                        if (nr43 & 0xF0) == 0 && (nr43 & 0x07) != 0 {
                            ch.counter_countdown = ch.counter_countdown.wrapping_sub(1);
                        } else if (nr43 & 0xF0) != 0 && (nr43 & 0x07) == 0 {
                            ch.counter_countdown = ch.counter_countdown.wrapping_add(1);
                        }
                    } else {
                        ch.counter_countdown = ch.counter_countdown.wrapping_sub(2);
                    }
                }

                ch.current_volume = self.io_registers[io::NR42] >> 4;
                /* The volume changes caused by NRX4 sound start take effect instantly (i.e. the effect the previously
                 started sound). The playback itself is not instant which is why we don't update the sample for other
                 cases. */
                if self.apu.is_active[GB_NOISE] {
                    let v = if self.apu.noise_channel.current_lfsr_sample {
                        self.apu.noise_channel.current_volume as i8
                    } else {
                        0
                    };
                    self.update_sample(GB_NOISE, v, 0);
                }
                self.apu.noise_channel.lfsr = 0;
                self.apu.noise_channel.current_lfsr_sample = false;
                self.apu.noise_channel.volume_countdown = self.io_registers[io::NR42] & 7;
                if !self.apu.is_active[GB_NOISE] && (self.io_registers[io::NR42] & 0xF8) != 0 {
                    self.apu.is_active[GB_NOISE] = true;
                    self.update_sample(GB_NOISE, 0, 0);
                }
                if self.apu.noise_channel.pulse_length == 0 {
                    self.apu.noise_channel.pulse_length = 0x40;
                    self.apu.noise_channel.length_enabled = false;
                }
            }
        }

        /* APU glitch - if length is enabled while the DIV-divider's LSB is 1, tick the length once. */
        if (value & 0x40) != 0
            && !self.apu.noise_channel.length_enabled
            && (self.apu.div_divider & 1) != 0
            && self.apu.noise_channel.pulse_length != 0
        {
            self.apu.noise_channel.pulse_length -= 1;
            if self.apu.noise_channel.pulse_length == 0 {
                if value & 0x80 != 0 {
                    self.apu.noise_channel.pulse_length = 0x3F;
                } else {
                    self.apu.is_active[GB_NOISE] = false;
                    self.update_sample(GB_NOISE, 0, 0);
                }
            }
        }
        self.apu.noise_channel.length_enabled = value & 0x40 != 0;
    }

    // ---------------- public configuration ----------------

    fn fill_quick_fraction_cache(&mut self) {
        let base = self.apu_output.quick_fraction_multiply_cache[0];
        for i in 1..GB_QUICK_MULTIPLY_COUNT {
            self.apu_output.quick_fraction_multiply_cache[i] = base.wrapping_mul(i as u32 + 1);
        }
    }

    /// GB_set_sample_rate
    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.apu_output.sample_rate = sample_rate;
        if sample_rate != 0 {
            let clock = self.get_clock_rate() as f64;
            self.apu_output.highpass_rate = 0.999958f64.powf(clock / sample_rate as f64);
            self.apu_output.max_cycles_per_sample = (clock / 2.0 / sample_rate as f64).ceil() as u32;
            self.apu_output.quick_fraction_multiply_cache[0] =
                (sample_rate as f64 * 2.0 / clock * (1u32 << 28) as f64).round() as u32;
            self.fill_quick_fraction_cache();
        } else {
            self.apu_output.max_cycles_per_sample = 0x400;
        }
    }

    /// GB_set_sample_rate_by_clocks (cycles are in 8MHz units)
    pub fn set_sample_rate_by_clocks(&mut self, cycles_per_sample: f64) {
        if cycles_per_sample == 0.0 {
            self.set_sample_rate(0);
            return;
        }
        let clock = self.get_clock_rate() as f64;
        self.apu_output.sample_rate = (clock / cycles_per_sample * 2.0) as u32;
        self.apu_output.highpass_rate = 0.999958f64.powf(cycles_per_sample);
        self.apu_output.max_cycles_per_sample = (cycles_per_sample / 4.0).ceil() as u32;
        self.apu_output.quick_fraction_multiply_cache[0] =
            (self.apu_output.sample_rate as f64 * 2.0 / clock * (1u32 << 28) as f64).round() as u32;
        self.fill_quick_fraction_cache();
    }

    pub fn get_sample_rate(&self) -> u32 {
        self.apu_output.sample_rate
    }

    pub fn set_highpass_filter_mode(&mut self, mode: HighpassMode) {
        self.apu_output.highpass_mode = mode;
    }

    pub fn set_interference_volume(&mut self, volume: f64) {
        self.apu_output.interference_volume = volume;
    }

    pub fn set_channel_muted(&mut self, channel: usize, muted: bool) {
        assert!(channel < GB_N_CHANNELS);
        self.apu_output.channel_muted[channel] = muted;
    }

    pub fn is_channel_muted(&self, channel: usize) -> bool {
        self.apu_output.channel_muted[channel]
    }

    /// Note: this intentionally does not check to see if the channel is muted.
    pub fn get_channel_volume(&self, channel: usize) -> u8 {
        match channel {
            GB_SQUARE_1 | GB_SQUARE_2 => self.apu.square_channels[channel].current_volume,
            GB_WAVE => [0xFu8, 8, 4, 0, 0][self.apu.wave_channel.shift as usize],
            GB_NOISE => self.apu.noise_channel.current_volume,
            _ => 0,
        }
    }

    pub fn get_channel_amplitude(&self, channel: usize) -> u8 {
        if self.apu.is_active[channel] {
            self.apu.samples[channel]
        } else {
            0
        }
    }

    pub fn get_channel_period(&self, channel: usize) -> u16 {
        match channel {
            GB_SQUARE_1 | GB_SQUARE_2 => self.apu.square_channels[channel].sample_length,
            GB_WAVE => self.apu.wave_channel.sample_length,
            GB_NOISE => {
                let nr43 = self.io_registers[io::NR43] as u32;
                ((nr43 & 7) << (nr43 >> 4)) as u16
            }
            _ => 0,
        }
    }

    pub fn get_apu_wave_table(&self) -> [u8; 32] {
        let mut t = [0u8; 32];
        for i in io::WAV_START..=io::WAV_END {
            t[2 * (i - io::WAV_START)] = self.io_registers[i] >> 4;
            t[2 * (i - io::WAV_START) + 1] = self.io_registers[i] & 0xF;
        }
        t
    }

    pub fn get_channel_edge_triggered(&mut self, channel: usize) -> bool {
        std::mem::replace(&mut self.apu_output.edge_triggered[channel], false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Collect {
        samples: Vec<Sample>,
    }
    impl Callbacks for Collect {
        fn mask(&self) -> u32 {
            cb::SAMPLE
        }
        fn sample(&mut self, _gb: &mut Gameboy, s: &mut Sample) {
            self.samples.push(*s);
        }
    }

    #[test]
    fn band_limited_table_sums_to_one() {
        let t = band_limited_steps();
        for phase in t.iter() {
            let s: i64 = phase.iter().map(|&x| x as i64).sum();
            assert_eq!(s, GB_BAND_LIMITED_ONE as i64);
        }
    }

    fn run_square(model: u32) -> (Vec<Sample>, u64) {
        let mut gb = Gameboy::new(model);
        gb.set_sample_rate_by_clocks(256.0);
        gb.set_highpass_filter_mode(HighpassMode::Accurate);
        gb.reset(); // like bsnes: GB_reset in ICD::power, after configuring the rate
        let mut c = Collect { samples: Vec::new() };
        let mut eight_mhz: u64 = 0;
        gb.with_callbacks(&mut c, |gb| {
            gb.apu_write(io::NR52 as u8, 0x80);
            gb.apu_write(io::NR50 as u8, 0x77);
            gb.apu_write(io::NR51 as u8, 0xFF);
            gb.apu_write(io::NR12 as u8, 0xF0);
            gb.apu_write(io::NR11 as u8, 0x80);
            gb.apu_write(io::NR13 as u8, 0x00);
            gb.apu_write(io::NR14 as u8, 0x87); // trigger, ~ 1 kHz
            for _ in 0..(70224 * 4 / 4) {
                let before = gb.cycles_since_run;
                gb.advance_cycles(4);
                eight_mhz += (gb.cycles_since_run - before) as u64;
            }
        });
        (c.samples, eight_mhz)
    }

    #[test]
    fn square_wave_produces_samples_at_rate() {
        for &m in &[model::SGB_NO_SFC, model::SGB2_NO_SFC, model::DMG_B] {
            let (samples, eight_mhz) = run_square(m);
            let expected = eight_mhz / 256;
            assert!(
                (samples.len() as i64 - expected as i64).abs() <= 2,
                "model {m:x}: {} samples for {} 8MHz cycles (expected ~{})",
                samples.len(),
                eight_mhz,
                expected
            );
            let max = samples.iter().map(|s| s.left.unsigned_abs()).max().unwrap();
            assert!(max > 1000, "model {m:x}: max amplitude {max}");
            // square wave: alternates sign (highpassed)
            let pos = samples.iter().filter(|s| s.left > 500).count();
            let neg = samples.iter().filter(|s| s.left < -500).count();
            assert!(pos > 100 && neg > 100, "pos {pos} neg {neg}");
            assert!(samples.iter().all(|s| s.left == s.right));
        }
    }

    #[test]
    fn nr52_read_and_power_off() {
        let mut gb = Gameboy::new(model::SGB_NO_SFC);
        gb.apu_write(io::NR52 as u8, 0x80);
        gb.apu_write(io::NR12 as u8, 0xF0);
        gb.apu_write(io::NR14 as u8, 0x80);
        assert_eq!(gb.apu_read(io::NR52 as u8), 0xF1);
        gb.apu_write(io::NR52 as u8, 0x00);
        assert_eq!(gb.apu_read(io::NR52 as u8), 0x70);
        assert_eq!(gb.apu_read(io::NR12 as u8), 0x00);
        assert_eq!(gb.apu_read(io::NR11 as u8), 0x3F);
    }
}
