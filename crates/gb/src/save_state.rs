//! Save states (port of the non-BESS part of SameBoy `save_state.c`).
//!
//! Layout: the same sections in the same order as SameBoy (header, core_state, dma, mbc, hram,
//! timing, apu, rtc, video, accessory), each prefixed with its byte length (u32 LE), followed by
//! mbc_ram, ram and vram — like `save_state_internal(..., append_bess=false)`.  Field encoding
//! inside a section is this port's own (little-endian, packed, field by field), so states are
//! only compatible with this crate, not with SameBoy/BESS.  Loading performs SameBoy's
//! compatibility checks (`verify_and_update_state_compatibility`) and `sanitize_state`.

use crate::apu::*;
use crate::display::{Fifo, FifoItem};
use crate::gb::*;

/// A value that can be written to / read from a state buffer.
pub(crate) trait StateValue {
    fn put(&self, out: &mut Vec<u8>);
    fn get(&mut self, r: &mut Reader) -> Result<(), String>;
}

pub(crate) struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(data: &'a [u8]) -> Self {
        Reader { data, pos: 0 }
    }
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.pos + n > self.data.len() {
            return Err("save state truncated".into());
        }
        let s = &self.data[self.pos..self.pos + n];
        self.pos += n;
        Ok(s)
    }
    pub(crate) fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    pub(crate) fn remaining(&self) -> usize {
        self.data.len() - self.pos
    }
}

macro_rules! impl_prim {
    ($($t:ty),*) => {$(
        impl StateValue for $t {
            fn put(&self, out: &mut Vec<u8>) { out.extend_from_slice(&self.to_le_bytes()); }
            fn get(&mut self, r: &mut Reader) -> Result<(), String> {
                *self = <$t>::from_le_bytes(r.take(std::mem::size_of::<$t>())?.try_into().unwrap());
                Ok(())
            }
        }
    )*};
}
impl_prim!(u8, u16, u32, u64, i8, i16, i32, i64, f64);

impl StateValue for bool {
    fn put(&self, out: &mut Vec<u8>) {
        out.push(*self as u8);
    }
    fn get(&mut self, r: &mut Reader) -> Result<(), String> {
        *self = r.take(1)?[0] != 0;
        Ok(())
    }
}

impl<T: StateValue, const N: usize> StateValue for [T; N] {
    fn put(&self, out: &mut Vec<u8>) {
        for v in self.iter() {
            v.put(out);
        }
    }
    fn get(&mut self, r: &mut Reader) -> Result<(), String> {
        for v in self.iter_mut() {
            v.get(r)?;
        }
        Ok(())
    }
}

macro_rules! impl_struct {
    ($t:ty { $($f:ident),* $(,)? }) => {
        impl StateValue for $t {
            fn put(&self, out: &mut Vec<u8>) { $( self.$f.put(out); )* }
            fn get(&mut self, r: &mut Reader) -> Result<(), String> { $( self.$f.get(r)?; )* Ok(()) }
        }
    };
}

impl_struct!(RtcTime { data });
impl_struct!(Mbc1State { bank_low, bank_high, mode });
impl_struct!(Mbc2State { rom_bank });
impl_struct!(Mbc3State { rom_bank, ram_bank, rtc_mapped });
impl_struct!(Mbc5State { rom_bank_low, rom_bank_high, ram_bank });
impl_struct!(Mbc7State {
    x_latch, y_latch, rom_bank, latch_ready, eeprom_do, eeprom_di, eeprom_clk, eeprom_cs,
    eeprom_command, read_bits, argument_bits_left, secondary_ram_enable, eeprom_write_enabled
});
impl_struct!(Mmm01State {
    rom_bank_low, rom_bank_mid, mbc1_mode, rom_bank_mask, rom_bank_high, ram_bank_low,
    ram_bank_high, ram_bank_mask, locked, mbc1_mode_disable, multiplex_mode
});
impl_struct!(Huc1State { bank_low, bank_high, ir_mode });
impl_struct!(Huc3State {
    rom_bank, ram_bank, mode, minutes, days, alarm_minutes, alarm_days, access_index,
    alarm_enabled, read, access_flags
});
impl_struct!(Tpp1State { rom_bank, ram_bank, mode });
impl_struct!(FifoItem { pixel, palette, priority, bg_priority });
impl_struct!(Fifo { fifo, read_end, size });
impl_struct!(EnvelopeClock { locked, clock, should_lock });
impl_struct!(SquareChannel {
    pulse_length, current_volume, volume_countdown, current_sample_index, sample_surpressed,
    sample_countdown, sample_length, length_enabled, envelope_clock, delay, did_tick, just_reloaded
});
impl_struct!(WaveChannel {
    enable, pulse_length, shift, sample_length, length_enabled, sample_countdown,
    current_sample_index, current_sample_byte, wave_form_just_read, pulsed, bugged_read_countdown
});
impl_struct!(NoiseChannel {
    pulse_length, current_volume, volume_countdown, lfsr, narrow, counter_countdown, counter,
    length_enabled, alignment, current_lfsr_sample, delta, countdown_reloaded, dmg_delayed_start,
    envelope_clock
});
impl_struct!(Apu {
    global_enable, apu_cycles, samples, is_active, div_divider, lf_div, square_sweep_countdown,
    square_sweep_calculate_countdown, square_sweep_calculate_countdown_reload_timer,
    sweep_length_addend, shadow_sweep_sample_length, unshifted_sweep,
    square_sweep_instant_calculation_done, channel_1_restart_hold, channel1_completed_addend,
    square_channels, wave_channel, noise_channel, skip_div_event, pcm_mask, apu_cycles_in_2mhz
});

impl_struct!(Sample { left, right });
impl_struct!(DoubleSample { left, right });
impl_struct!(BandLimitedFrame { left, right });
impl_struct!(BandLimited { buffer, output, pos, input });

/// Section field lists, in SameBoy's struct order.
macro_rules! sections {
    ($m:ident, $g:expr, $out:expr) => {
        $m!($out, "core_state", $g; registers, ime, interrupt_enable, cgb_ram_bank, model, cgb_mode,
            cgb_double_speed, halted, stopped, boot_rom_finished, ime_toggle, halt_bug, just_halted,
            infrared_input, extra_oam, ram_size, ir_sensor, effective_ir_input, address_bus, data_bus,
            data_bus_decay_countdown);
        $m!($out, "dma", $g; hdma_on, hdma_on_hblank, hdma_steps_left, hdma_current_src,
            hdma_current_dest, dma_current_dest, last_dma_read, dma_current_src, dma_cycles,
            dma_cycles_modulo, dma_ppu_vram_conflict, dma_ppu_vram_conflict_addr, allow_hdma_on_wake,
            dma_restarting);
        $m!($out, "mbc", $g; mbc_rom_bank, mbc_rom0_bank, mbc_ram_bank, mbc_ram_size, mbc_ram_enable,
            mbc1, mbc2, mbc3, mbc5, mbc7, mmm01, huc1, huc3, tpp1, rumble_strength, cart_ir,
            camera_registers_mapped, camera_registers, camera_alignment, camera_countdown);
        $m!($out, "hram", $g; hram, io_registers);
        $m!($out, "timing", $g; display_cycles, display_state, div_cycles, div_state, div_counter,
            tima_reload_state, serial_master_clock, serial_mask, double_speed_alignment, serial_count,
            speed_switch_halt_countdown, speed_switch_countdown, speed_switch_freeze,
            cycles_since_vblank_callback, lcd_disabled_outside_of_vblank, allowed_pending_cycles,
            mode3_batching_length, joyp_switching_delay, joyp_switch_value, key_bounce_timing);
        $m!($out, "apu", $g; apu);
        $m!($out, "rtc", $g; rtc_real, rtc_latched, last_rtc_second, rtc_cycles, tpp1_mr4);
        $m!($out, "video", $g; vram_size, cgb_vram_bank, oam, background_palettes_data,
            object_palettes_data, position_in_line, stat_interrupt_line, window_y, frame_skip_state,
            oam_read_blocked, vram_read_blocked, oam_write_blocked, vram_write_blocked, current_line,
            ly_for_comparison, bg_fifo, oam_fifo, fetcher_y, cycles_for_line, current_tile,
            current_tile_attributes, current_tile_data, fetcher_state, window_is_being_fetched,
            wx166_glitch_do_not_use, wx_triggered, visible_objs, objects_x, objects_y,
            object_tile_data, mode2_y_bus, mode2_x_bus, n_visible_objs, orig_n_visible_objs,
            oam_search_index, accessed_oam_row, mode_for_interrupt, lyc_interrupt_line,
            cgb_palettes_blocked, current_lcd_line, object_priority, oam_ppu_blocked,
            vram_ppu_blocked, cgb_palettes_ppu_blocked, object_fetch_aborted, during_object_fetch,
            object_low_line_address, wy_triggered, window_tile_x, lcd_x, is_odd_frame,
            last_tile_data_address, last_tile_index_address, data_for_sel_glitch,
            delayed_glitch_hblank_interrupt, frame_repeat_countdown,
            disable_window_pixel_insertion_glitch, insert_bg_pixel, cpu_vram_bus, frame_parity_ticks,
            last_tileset, cgb_wx_glitch, line_has_fractional_scrolling, wy_check_modulo,
            wy_check_scheduled, wy_just_checked, wx_166_interrupt_glitch);
        $m!($out, "accessory", $g; accessory);
    };
}

/// Extension (not in SameBoy): runtime state of the audio output pipeline, so that audio after
/// loading a state is bit-identical (SameBoy leaves `apu_output` untouched on load).
macro_rules! apu_output_section {
    ($m:ident, $g:expr, $out:expr) => {
        $m!($out, "apu_output", $g; sample_cycles, cycles_since_render, sample_fraction, band_limited,
            dac_discharge, edge_triggered, highpass_diff, interference_highpass);
    };
}

macro_rules! dump_section {
    ($out:expr, $name:literal, $g:expr; $($f:ident),* $(,)?) => {{
        let mut sec: Vec<u8> = Vec::new();
        $( $g.$f.put(&mut sec); )*
        $out.extend_from_slice(&(sec.len() as u32).to_le_bytes());
        $out.extend_from_slice(&sec);
    }};
}

macro_rules! read_section {
    ($r:expr, $name:literal, $g:expr; $($f:ident),* $(,)?) => {{
        let size = $r.u32()? as usize;
        let bytes = $r.take(size)?;
        let mut sr = Reader::new(bytes);
        $( $g.$f.get(&mut sr).map_err(|_| format!("save state section {} truncated", $name))?; )*
        if sr.remaining() != 0 {
            return Err(format!("save state section {} has unexpected size", $name));
        }
    }};
}

impl Gameboy {
    /// GB_get_save_state_size (without BESS).
    pub fn get_save_state_size(&self) -> usize {
        self.save_state().len()
    }

    /// GB_save_state_to_buffer (without BESS).
    pub fn save_state(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(0x8000 + self.mbc_ram_size as usize);
        // header section (not length-prefixed, as in SameBoy)
        self.magic.put(&mut out);
        self.version.put(&mut out);
        sections!(dump_section, self, out);
        apu_output_section!(dump_section, self.apu_output, out);
        out.extend_from_slice(&self.mbc_ram[..self.mbc_ram_size as usize]);
        out.extend_from_slice(&self.ram[..self.ram_size as usize]);
        out.extend_from_slice(&self.vram[..self.vram_size as usize]);
        out
    }

    /// GB_load_state_from_buffer (without BESS).  On error the state is left unchanged.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), String> {
        let mut r = Reader::new(data);

        // "Every unread value should be kept the same": decode into a scratch copy of the saved
        // sections, then commit.
        let mut save = self.clone_saved_sections();
        save.ram_size = 0;
        let mut magic = 0u32;
        let mut version = 0u32;
        magic.get(&mut r)?;
        version.get(&mut r)?;
        if magic != self.magic {
            return Err("not a save state for this core".into());
        }
        save.magic = magic;
        save.version = version;
        sections!(read_section, save, r);
        let mut apu_output = self.apu_output.clone();
        apu_output_section!(read_section, apu_output, r);

        // verify_and_update_state_compatibility
        if self.version != save.version {
            return Err("The save state is for a different version of SameBoy.".into());
        }
        if self.is_cgb() != save.is_cgb() {
            return Err("The save state is for a different Game Boy model.".into());
        }
        if self.mbc_ram_size < save.mbc_ram_size {
            return Err("The save state has non-matching MBC RAM size.".into());
        }
        if self.vram_size != save.vram_size {
            return Err("The save state has non-matching VRAM size.".into());
        }
        if self.ram_size != save.ram_size {
            return Err("The save state has non-matching RAM size.".into());
        }
        if self.accessory != save.accessory {
            save.accessory = 0;
        }
        match save.model {
            model::DMG_B | model::SGB_NTSC | model::SGB_PAL | model::SGB_NTSC_NO_SFC | model::SGB_PAL_NO_SFC
            | model::MGB | model::SGB2 | model::SGB2_NO_SFC | model::CGB_0 | model::CGB_A | model::CGB_B
            | model::CGB_C | model::CGB_D | model::CGB_E | model::AGB_A | model::GBP_A => {}
            _ => {
                if (self.model & model::FAMILY_MASK) == (save.model & model::FAMILY_MASK) {
                    save.model = self.model;
                } else {
                    return Err("This save state is for an unknown Game Boy model".into());
                }
            }
        }

        let mbc_ram = r.take(save.mbc_ram_size as usize)?.to_vec();
        let ram = r.take(self.ram_size as usize)?.to_vec();
        let vram = r.take(self.vram_size as usize)?.to_vec();

        // Commit
        let ram_size = self.ram_size;
        let mbc_ram_size = self.mbc_ram_size;
        self.copy_saved_sections_from(save);
        self.ram_size = ram_size;
        self.mbc_ram_size = mbc_ram_size;
        let n = mbc_ram.len();
        self.mbc_ram[n..mbc_ram_size as usize].fill(0xFF);
        self.mbc_ram[..n].copy_from_slice(&mbc_ram);
        self.ram[..ram.len()].copy_from_slice(&ram);
        self.vram[..vram.len()].copy_from_slice(&vram);

        self.apu_output = apu_output;
        self.sanitize_state();
        Ok(())
    }

    pub(crate) fn sanitize_state(&mut self) {
        for i in 0..32u8 {
            self.palette_changed(false, i * 2);
            self.palette_changed(true, i * 2);
        }
        self.bg_fifo.read_end &= (crate::display::GB_FIFO_LENGTH - 1) as u8;
        self.oam_fifo.read_end &= (crate::display::GB_FIFO_LENGTH - 1) as u8;
        self.last_tile_index_address &= 0x1FFF;
        self.window_tile_x &= 0x1F;

        /* These are kind of DOS-ish if too large */
        if self.display_cycles.unsigned_abs() > 0x80000 {
            self.display_cycles = 0;
        }
        if self.div_cycles.unsigned_abs() > 0x8000 {
            self.div_cycles = 0;
        }
        if !self.is_cgb() {
            self.cgb_mode = false;
        }
        if self.ram_size == 0x8000 {
            self.cgb_ram_bank &= 0x7;
        } else {
            self.cgb_ram_bank = 1;
        }
        if self.vram_size != 0x4000 {
            self.cgb_vram_bank = false;
        }
        if !self.is_cgb() {
            self.current_tile_attributes = 0;
        }
        self.object_low_line_address &= (self.vram_size & !1) as u16;
        if self.lcd_x > self.position_in_line {
            self.lcd_x = self.position_in_line;
        }
        self.update_clock_rate();
        if self.has_cb(cb::CAMERA_UPDATE_REQUEST) {
            self.camera_updated();
        }
        if !self.apu.apu_cycles_in_2mhz {
            self.apu.apu_cycles >>= 2;
            self.apu.apu_cycles_in_2mhz = true;
        }
        if self.n_visible_objs > 10 {
            self.n_visible_objs = 10;
        }
    }

    /// Copy of the saved sections (unsaved fields are blank).
    fn clone_saved_sections(&self) -> Box<Gameboy> {
        let mut out = Box::new(Gameboy::new_blank_for_state());
        out.model = self.model;
        macro_rules! cp {
            ($o:expr, $name:literal, $g:expr; $($f:ident),* $(,)?) => { $( $o.$f = $g.$f.clone(); )* };
        }
        out.magic = self.magic;
        out.version = self.version;
        sections!(cp, self, out);
        out
    }

    fn copy_saved_sections_from(&mut self, src: Box<Gameboy>) {
        macro_rules! cp {
            ($o:expr, $name:literal, $g:expr; $($f:ident),* $(,)?) => { $( $o.$f = $g.$f.clone(); )* };
        }
        self.magic = src.magic;
        self.version = src.version;
        sections!(cp, src, self);
    }
}
