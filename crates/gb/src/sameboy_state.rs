//! SameBoy's own save-state format, byte for byte (`GB_save_state_to_buffer` /
//! `GB_load_state_from_buffer` of the SameBoy v1.0.2 core that bsnes v115 bundles, as compiled
//! for 64-bit little-endian targets): the header and the length-prefixed sections are raw copies
//! of `GB_gameboy_t`'s C layout (padding included), followed by MBC RAM, RAM, VRAM and the BESS
//! blocks (NAME, INFO, CORE, XOAM, MBC, RTC/HuC3/TPP1/MBC7, END, footer). bsnes's ICD embeds
//! this in its own states. The field offsets were taken from the C structs with `offsetof`.
//!
//! Only the models bsnes uses are covered (no SGB HLE: `gb->sgb` is NULL for the `_NO_SFC`
//! models), and no accessory is ever connected (the accessory section is all zeros apart from
//! the accessory type).

use crate::gb::*;
use crate::mbc::MbcType;

const HEADER: usize = 8;
const CORE_STATE: usize = 152;
const DMA: usize = 24;
const MBC: usize = 96;
const HRAM: usize = 256;
const TIMING: usize = 64;
const APU: usize = 96;
const RTC: usize = 32;
const VIDEO: usize = 464;
const ACCESSORY: usize = 32680;

/// `"SameBoy v" GB_VERSION`
const BESS_NAME: &[u8] = b"SameBoy v1.0.2";
const BESS_CORE_SIZE: usize = 216;
const BESS_XOAM_SIZE: usize = 104;

/// A view of one C struct region: saves fields into, or loads them from, their offsets.
struct Lay<'a> {
    buf: &'a mut [u8],
    load: bool,
}

impl Lay<'_> {
    fn raw(&mut self, off: usize, v: &mut [u8]) {
        if self.load {
            v.copy_from_slice(&self.buf[off..off + v.len()]);
        } else {
            self.buf[off..off + v.len()].copy_from_slice(v);
        }
    }
    fn u8(&mut self, off: usize, v: &mut u8) {
        self.raw(off, std::slice::from_mut(v));
    }
    fn i8(&mut self, off: usize, v: &mut i8) {
        let mut b = *v as u8;
        self.u8(off, &mut b);
        *v = b as i8;
    }
    fn b(&mut self, off: usize, v: &mut bool) {
        let mut b = *v as u8;
        self.u8(off, &mut b);
        *v = b != 0;
    }
    fn u16(&mut self, off: usize, v: &mut u16) {
        let mut b = v.to_le_bytes();
        self.raw(off, &mut b);
        *v = u16::from_le_bytes(b);
    }
    fn u32(&mut self, off: usize, v: &mut u32) {
        let mut b = v.to_le_bytes();
        self.raw(off, &mut b);
        *v = u32::from_le_bytes(b);
    }
    fn i32(&mut self, off: usize, v: &mut i32) {
        let mut b = v.to_le_bytes();
        self.raw(off, &mut b);
        *v = i32::from_le_bytes(b);
    }
    fn u64(&mut self, off: usize, v: &mut u64) {
        let mut b = v.to_le_bytes();
        self.raw(off, &mut b);
        *v = u64::from_le_bytes(b);
    }
    fn u16s(&mut self, off: usize, v: &mut [u16]) {
        for (i, w) in v.iter_mut().enumerate() {
            self.u16(off + 2 * i, w);
        }
    }
    fn bools(&mut self, off: usize, v: &mut [bool]) {
        for (i, b) in v.iter_mut().enumerate() {
            self.b(off + i, b);
        }
    }
    /// A bitfield of `width` bits at bit `shift` of byte `off` (other bits are preserved).
    fn bits(&mut self, off: usize, shift: u32, width: u32, v: &mut u8) {
        let mask = ((1u16 << width) - 1) as u8;
        if self.load {
            *v = (self.buf[off] >> shift) & mask;
        } else {
            self.buf[off] = (self.buf[off] & !(mask << shift)) | ((*v & mask) << shift);
        }
    }
    fn bit(&mut self, off: usize, shift: u32, v: &mut bool) {
        let mut b = *v as u8;
        self.bits(off, shift, 1, &mut b);
        *v = b != 0;
    }
}

impl Gameboy {
    fn sb_header(&mut self, l: &mut Lay) {
        l.u32(0, &mut self.magic);
        l.u32(4, &mut self.version);
    }

    fn sb_core_state(&mut self, l: &mut Lay) {
        l.u16s(0, &mut self.registers);
        l.u8(12, &mut self.ime);
        l.u8(13, &mut self.interrupt_enable);
        l.u8(14, &mut self.cgb_ram_bank);
        l.u32(16, &mut self.model);
        l.b(20, &mut self.cgb_mode);
        l.b(21, &mut self.cgb_double_speed);
        l.b(22, &mut self.halted);
        l.b(23, &mut self.stopped);
        l.b(24, &mut self.boot_rom_finished);
        l.b(25, &mut self.ime_toggle);
        l.b(26, &mut self.halt_bug);
        l.b(27, &mut self.just_halted);
        l.b(28, &mut self.infrared_input);
        l.raw(29, &mut self.extra_oam);
        l.u32(128, &mut self.ram_size);
        l.i32(132, &mut self.ir_sensor);
        l.b(136, &mut self.effective_ir_input);
        l.u16(138, &mut self.address_bus);
        l.u8(140, &mut self.data_bus);
        l.u32(144, &mut self.data_bus_decay_countdown);
    }

    fn sb_dma(&mut self, l: &mut Lay) {
        l.b(0, &mut self.hdma_on);
        l.b(1, &mut self.hdma_on_hblank);
        l.u8(2, &mut self.hdma_steps_left);
        l.u16(4, &mut self.hdma_current_src);
        l.u16(6, &mut self.hdma_current_dest);
        l.u8(8, &mut self.dma_current_dest);
        l.u8(9, &mut self.last_dma_read);
        l.u16(10, &mut self.dma_current_src);
        l.u16(12, &mut self.dma_cycles);
        l.i8(14, &mut self.dma_cycles_modulo);
        l.b(15, &mut self.dma_ppu_vram_conflict);
        l.u16(16, &mut self.dma_ppu_vram_conflict_addr);
        l.b(18, &mut self.allow_hdma_on_wake);
        l.b(19, &mut self.dma_restarting);
    }

    /// The MBC union at offset 14 of the mbc section: on save only the cartridge's own member is
    /// written (the only one SameBoy ever assigns for it); on load every member is decoded from
    /// the same bytes, as they alias in C.
    fn sb_mbc_union(&mut self, l: &mut Lay) {
        const U: usize = 14;
        let t = self.cartridge_type.mbc_type;
        let all = l.load;
        if all || t == MbcType::Mbc1 {
            let m = &mut self.mbc1;
            l.bits(U, 0, 5, &mut m.bank_low);
            l.bits(U, 5, 2, &mut m.bank_high);
            l.bits(U, 7, 1, &mut m.mode);
        }
        if all || t == MbcType::Mbc2 {
            l.bits(U, 0, 4, &mut self.mbc2.rom_bank);
        }
        if all || t == MbcType::Mbc3 {
            let m = &mut self.mbc3;
            l.u8(U, &mut m.rom_bank);
            l.bits(U + 1, 0, 3, &mut m.ram_bank);
            l.bit(U + 1, 3, &mut m.rtc_mapped);
        }
        if all || t == MbcType::Mbc5 || t == MbcType::Camera {
            let m = &mut self.mbc5;
            l.u8(U, &mut m.rom_bank_low);
            l.bits(U + 1, 0, 1, &mut m.rom_bank_high);
            l.bits(U + 1, 1, 4, &mut m.ram_bank);
        }
        if all || t == MbcType::Mbc7 {
            let m = &mut self.mbc7;
            l.u16(U, &mut m.x_latch);
            l.u16(U + 2, &mut m.y_latch);
            l.u8(U + 4, &mut m.rom_bank);
            l.bit(U + 5, 0, &mut m.latch_ready);
            l.bit(U + 5, 1, &mut m.eeprom_do);
            l.bit(U + 5, 2, &mut m.eeprom_di);
            l.bit(U + 5, 3, &mut m.eeprom_clk);
            l.bit(U + 5, 4, &mut m.eeprom_cs);
            // uint16_t eeprom_command:11 at bytes 6-7
            let mut lo = m.eeprom_command as u8;
            let mut hi = (m.eeprom_command >> 8) as u8;
            l.u8(U + 6, &mut lo);
            l.bits(U + 7, 0, 3, &mut hi);
            m.eeprom_command = (hi as u16) << 8 | lo as u16;
            l.u16(U + 8, &mut m.read_bits);
            l.bits(U + 10, 0, 5, &mut m.argument_bits_left);
            l.bit(U + 10, 5, &mut m.secondary_ram_enable);
            l.bit(U + 10, 6, &mut m.eeprom_write_enabled);
        }
        if all || t == MbcType::Mmm01 {
            let m = &mut self.mmm01;
            l.bits(U, 0, 5, &mut m.rom_bank_low);
            l.bits(U, 5, 2, &mut m.rom_bank_mid);
            l.bit(U, 7, &mut m.mbc1_mode);
            l.bits(U + 1, 0, 4, &mut m.rom_bank_mask);
            l.bits(U + 1, 4, 2, &mut m.rom_bank_high);
            l.bits(U + 1, 6, 2, &mut m.ram_bank_low);
            l.bits(U + 2, 0, 2, &mut m.ram_bank_high);
            l.bits(U + 2, 2, 2, &mut m.ram_bank_mask);
            l.bit(U + 2, 4, &mut m.locked);
            l.bit(U + 2, 5, &mut m.mbc1_mode_disable);
            l.bit(U + 2, 6, &mut m.multiplex_mode);
        }
        if all || t == MbcType::Huc1 {
            let m = &mut self.huc1;
            l.bits(U, 0, 6, &mut m.bank_low);
            l.bits(U + 1, 0, 3, &mut m.bank_high);
            l.bit(U + 1, 3, &mut m.ir_mode);
        }
        if all || t == MbcType::Huc3 {
            let m = &mut self.huc3;
            l.bits(U, 0, 7, &mut m.rom_bank);
            l.bits(U + 1, 0, 4, &mut m.ram_bank);
            l.bits(U + 1, 4, 4, &mut m.mode);
            l.u16(U + 2, &mut m.minutes);
            l.u16(U + 4, &mut m.days);
            l.u16(U + 6, &mut m.alarm_minutes);
            l.u16(U + 8, &mut m.alarm_days);
            l.u8(U + 10, &mut m.access_index);
            l.b(U + 11, &mut m.alarm_enabled);
            l.u8(U + 12, &mut m.read);
            l.u8(U + 13, &mut m.access_flags);
        }
        if all || t == MbcType::Tpp1 {
            let m = &mut self.tpp1;
            l.u16(U, &mut m.rom_bank);
            l.u8(U + 2, &mut m.ram_bank);
            l.u8(U + 3, &mut m.mode);
        }
    }

    fn sb_mbc(&mut self, l: &mut Lay) {
        l.u16(0, &mut self.mbc_rom_bank);
        l.u16(2, &mut self.mbc_rom0_bank);
        l.u8(4, &mut self.mbc_ram_bank);
        l.u32(8, &mut self.mbc_ram_size);
        l.b(12, &mut self.mbc_ram_enable);
        self.sb_mbc_union(l);
        l.u8(28, &mut self.rumble_strength);
        l.b(29, &mut self.cart_ir);
        l.b(30, &mut self.camera_registers_mapped);
        l.raw(31, &mut self.camera_registers);
        l.u8(85, &mut self.camera_alignment);
        l.i32(88, &mut self.camera_countdown);
    }

    fn sb_hram(&mut self, l: &mut Lay) {
        l.raw(0, &mut self.hram);
        l.raw(127, &mut self.io_registers);
    }

    fn sb_timing(&mut self, l: &mut Lay) {
        l.i32(0, &mut self.display_cycles);
        l.i32(4, &mut self.display_state);
        l.i32(8, &mut self.div_cycles);
        l.i32(12, &mut self.div_state);
        l.u16(16, &mut self.div_counter);
        l.u8(18, &mut self.tima_reload_state);
        l.b(19, &mut self.serial_master_clock);
        l.u8(20, &mut self.serial_mask);
        l.u8(21, &mut self.double_speed_alignment);
        l.u8(22, &mut self.serial_count);
        l.i32(24, &mut self.speed_switch_halt_countdown);
        l.u8(28, &mut self.speed_switch_countdown);
        l.u8(29, &mut self.speed_switch_freeze);
        l.u32(32, &mut self.cycles_since_vblank_callback);
        l.b(36, &mut self.lcd_disabled_outside_of_vblank);
        l.i32(40, &mut self.allowed_pending_cycles);
        l.u16(44, &mut self.mode3_batching_length);
        l.u8(46, &mut self.joyp_switching_delay);
        l.u8(47, &mut self.joyp_switch_value);
        l.u16s(48, &mut self.key_bounce_timing);
    }

    fn sb_apu(&mut self, l: &mut Lay) {
        let a = &mut self.apu;
        l.b(0, &mut a.global_enable);
        l.u16(2, &mut a.apu_cycles);
        l.raw(4, &mut a.samples);
        l.bools(8, &mut a.is_active);
        l.u8(12, &mut a.div_divider);
        l.u8(13, &mut a.lf_div);
        l.u8(14, &mut a.square_sweep_countdown);
        l.u8(15, &mut a.square_sweep_calculate_countdown);
        l.u8(16, &mut a.square_sweep_calculate_countdown_reload_timer);
        l.u16(18, &mut a.sweep_length_addend);
        l.u16(20, &mut a.shadow_sweep_sample_length);
        l.b(22, &mut a.unshifted_sweep);
        l.b(23, &mut a.square_sweep_instant_calculation_done);
        l.u8(24, &mut a.channel_1_restart_hold);
        l.u16(26, &mut a.channel1_completed_addend);
        for (i, c) in a.square_channels.iter_mut().enumerate() {
            let o = 28 + 14 * i;
            l.u16(o, &mut c.pulse_length);
            l.u8(o + 2, &mut c.current_volume);
            l.u8(o + 3, &mut c.volume_countdown);
            l.u8(o + 4, &mut c.current_sample_index);
            l.b(o + 5, &mut c.sample_surpressed);
            l.u16(o + 6, &mut c.sample_countdown);
            l.u16(o + 8, &mut c.sample_length);
            l.b(o + 10, &mut c.length_enabled);
            l.bit(o + 11, 0, &mut c.envelope_clock.locked);
            l.bit(o + 11, 1, &mut c.envelope_clock.clock);
            l.bit(o + 11, 2, &mut c.envelope_clock.should_lock);
            l.u8(o + 12, &mut c.delay);
            l.bit(o + 13, 0, &mut c.did_tick);
            l.bit(o + 13, 1, &mut c.just_reloaded);
        }
        let w = &mut a.wave_channel;
        l.b(56, &mut w.enable);
        l.u16(58, &mut w.pulse_length);
        l.u8(60, &mut w.shift);
        l.u16(62, &mut w.sample_length);
        l.b(64, &mut w.length_enabled);
        l.u16(66, &mut w.sample_countdown);
        l.u8(68, &mut w.current_sample_index);
        l.u8(69, &mut w.current_sample_byte);
        l.b(70, &mut w.wave_form_just_read);
        l.b(71, &mut w.pulsed);
        l.u8(72, &mut w.bugged_read_countdown);
        let n = &mut a.noise_channel;
        l.u16(74, &mut n.pulse_length);
        l.u8(76, &mut n.current_volume);
        l.u8(77, &mut n.volume_countdown);
        l.u16(78, &mut n.lfsr);
        l.b(80, &mut n.narrow);
        l.u8(81, &mut n.counter_countdown);
        l.u16(82, &mut n.counter);
        l.b(84, &mut n.length_enabled);
        l.u8(85, &mut n.alignment);
        l.b(86, &mut n.current_lfsr_sample);
        l.i8(87, &mut n.delta);
        l.b(88, &mut n.countdown_reloaded);
        l.u8(89, &mut n.dmg_delayed_start);
        l.bit(90, 0, &mut n.envelope_clock.locked);
        l.bit(90, 1, &mut n.envelope_clock.clock);
        l.bit(90, 2, &mut n.envelope_clock.should_lock);
        l.u8(92, &mut a.skip_div_event);
        l.raw(93, &mut a.pcm_mask);
        l.b(95, &mut a.apu_cycles_in_2mhz);
    }

    fn sb_rtc(&mut self, l: &mut Lay) {
        l.raw(0, &mut self.rtc_real.data);
        l.raw(5, &mut self.rtc_latched.data);
        l.u64(16, &mut self.last_rtc_second);
        l.u32(24, &mut self.rtc_cycles);
        l.u8(28, &mut self.tpp1_mr4);
    }

    fn sb_video(&mut self, l: &mut Lay) {
        l.u32(0, &mut self.vram_size);
        l.b(4, &mut self.cgb_vram_bank);
        l.raw(5, &mut self.oam);
        l.raw(165, &mut self.background_palettes_data);
        l.raw(229, &mut self.object_palettes_data);
        l.u8(293, &mut self.position_in_line);
        l.b(294, &mut self.stat_interrupt_line);
        l.u8(295, &mut self.window_y);
        l.u8(296, &mut self.frame_skip_state);
        l.b(297, &mut self.oam_read_blocked);
        l.b(298, &mut self.vram_read_blocked);
        l.b(299, &mut self.oam_write_blocked);
        l.b(300, &mut self.vram_write_blocked);
        l.u8(301, &mut self.current_line);
        l.u16(302, &mut self.ly_for_comparison);
        for (o, f) in [(304, &mut self.bg_fifo), (338, &mut self.oam_fifo)] {
            for (i, it) in f.fifo.iter_mut().enumerate() {
                l.u8(o + 4 * i, &mut it.pixel);
                l.u8(o + 4 * i + 1, &mut it.palette);
                l.u8(o + 4 * i + 2, &mut it.priority);
                l.b(o + 4 * i + 3, &mut it.bg_priority);
            }
            l.u8(o + 32, &mut f.read_end);
            l.u8(o + 33, &mut f.size);
        }
        l.u8(372, &mut self.fetcher_y);
        l.u16(374, &mut self.cycles_for_line);
        l.u8(376, &mut self.current_tile);
        l.u8(377, &mut self.current_tile_attributes);
        l.raw(378, &mut self.current_tile_data);
        l.u8(380, &mut self.fetcher_state);
        l.b(381, &mut self.window_is_being_fetched);
        l.b(382, &mut self.wx166_glitch_do_not_use);
        l.b(383, &mut self.wx_triggered);
        l.raw(384, &mut self.visible_objs);
        l.raw(394, &mut self.objects_x);
        l.raw(404, &mut self.objects_y);
        l.raw(414, &mut self.object_tile_data);
        l.u8(416, &mut self.mode2_y_bus);
        l.u8(417, &mut self.mode2_x_bus);
        l.u8(418, &mut self.n_visible_objs);
        l.u8(419, &mut self.orig_n_visible_objs);
        l.u8(420, &mut self.oam_search_index);
        l.u8(421, &mut self.accessed_oam_row);
        l.u8(422, &mut self.mode_for_interrupt);
        l.b(423, &mut self.lyc_interrupt_line);
        l.b(424, &mut self.cgb_palettes_blocked);
        l.u8(425, &mut self.current_lcd_line);
        l.u8(426, &mut self.object_priority);
        l.b(427, &mut self.oam_ppu_blocked);
        l.b(428, &mut self.vram_ppu_blocked);
        l.b(429, &mut self.cgb_palettes_ppu_blocked);
        l.b(430, &mut self.object_fetch_aborted);
        l.b(431, &mut self.during_object_fetch);
        l.u16(432, &mut self.object_low_line_address);
        l.b(434, &mut self.wy_triggered);
        l.u8(435, &mut self.window_tile_x);
        l.u8(436, &mut self.lcd_x);
        l.b(437, &mut self.is_odd_frame);
        l.u16(438, &mut self.last_tile_data_address);
        l.u16(440, &mut self.last_tile_index_address);
        l.u8(442, &mut self.data_for_sel_glitch);
        l.b(443, &mut self.delayed_glitch_hblank_interrupt);
        l.u32(444, &mut self.frame_repeat_countdown);
        l.b(448, &mut self.disable_window_pixel_insertion_glitch);
        l.b(449, &mut self.insert_bg_pixel);
        l.u8(450, &mut self.cpu_vram_bus);
        l.u32(452, &mut self.frame_parity_ticks);
        l.b(456, &mut self.last_tileset);
        l.b(457, &mut self.cgb_wx_glitch);
        l.b(458, &mut self.line_has_fractional_scrolling);
        l.u8(459, &mut self.wy_check_modulo);
        l.b(460, &mut self.wy_check_scheduled);
        l.b(461, &mut self.wy_just_checked);
        l.b(462, &mut self.wx_166_interrupt_glitch);
    }

    fn sb_accessory(&mut self, l: &mut Lay) {
        l.u8(0, &mut self.accessory);
    }

    /// `GB_get_save_state_size`
    pub fn sameboy_state_size(&self) -> usize {
        HEADER
            + 4 * 9
            + CORE_STATE + DMA + MBC + HRAM + TIMING + APU + RTC + VIDEO + ACCESSORY
            + self.mbc_ram_size as usize
            + self.ram_size as usize
            + self.vram_size as usize
            + 8 + BESS_NAME.len()
            + 26
            + BESS_CORE_SIZE
            + BESS_XOAM_SIZE
            + self.bess_mbc_size()
            + 8
            + 8
    }

    /// `bess_size_for_cartridge`
    fn bess_mbc_size(&self) -> usize {
        let c = &self.cartridge_type;
        match c.mbc_type {
            MbcType::NoMbc => 0,
            MbcType::Mbc1 | MbcType::Mbc5 => 8 + 4 * 3,
            MbcType::Mbc2 => 8 + 2 * 3,
            MbcType::Mbc3 => 8 + 3 * 3 + if c.has_rtc { 56 } else { 0 },
            MbcType::Camera | MbcType::Huc1 => 8 + 3 * 3,
            MbcType::Mbc7 => 8 + 3 * 3 + 18,
            MbcType::Mmm01 => 8 + 8 * 3,
            MbcType::Huc3 => 8 + 3 * 3 + 25,
            MbcType::Tpp1 => 8 + 4 * 3 + 25,
        }
    }

    /// `GB_save_state_to_buffer`
    pub fn save_state_sameboy(&mut self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.sameboy_state_size());
        let section = |out: &mut Vec<u8>, size: usize, prefixed: bool, f: &mut dyn FnMut(&mut Lay)| -> usize {
            if prefixed {
                out.extend_from_slice(&(size as u32).to_le_bytes());
            }
            let start = out.len();
            out.resize(start + size, 0);
            f(&mut Lay { buf: &mut out[start..], load: false });
            start
        };
        section(&mut out, HEADER, false, &mut |l| self.sb_header(l));
        section(&mut out, CORE_STATE, true, &mut |l| self.sb_core_state(l));
        section(&mut out, DMA, true, &mut |l| self.sb_dma(l));
        section(&mut out, MBC, true, &mut |l| self.sb_mbc(l));
        let hram_offset = section(&mut out, HRAM, true, &mut |l| self.sb_hram(l));
        section(&mut out, TIMING, true, &mut |l| self.sb_timing(l));
        section(&mut out, APU, true, &mut |l| self.sb_apu(l));
        section(&mut out, RTC, true, &mut |l| self.sb_rtc(l));
        let video_offset = section(&mut out, VIDEO, true, &mut |l| self.sb_video(l));
        section(&mut out, ACCESSORY, true, &mut |l| self.sb_accessory(l));

        let mbc_ram_offset = out.len();
        out.extend_from_slice(&self.mbc_ram[..self.mbc_ram_size as usize]);
        let ram_offset = out.len();
        out.extend_from_slice(&self.ram[..self.ram_size as usize]);
        let vram_offset = out.len();
        out.extend_from_slice(&self.vram[..self.vram_size as usize]);

        let footer_start = out.len() as u32;
        let block = |out: &mut Vec<u8>, magic: &[u8; 4], size: usize| {
            out.extend_from_slice(magic);
            out.extend_from_slice(&(size as u32).to_le_bytes());
        };
        let le16 = |out: &mut Vec<u8>, v: u16| out.extend_from_slice(&v.to_le_bytes());
        let le32 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes());

        //NAME
        block(&mut out, b"NAME", BESS_NAME.len());
        out.extend_from_slice(BESS_NAME);

        //INFO: title and global checksum of the header bank
        block(&mut out, b"INFO", 18);
        let bank = if self.cartridge_type.mbc_type == MbcType::Mmm01 { self.rom.len().saturating_sub(0x8000) } else { 0 };
        let rom_byte = |a: usize| self.rom.get(bank + a).copied().unwrap_or(0);
        for a in 0x134..0x144 {
            out.push(rom_byte(a));
        }
        out.push(rom_byte(0x14e));
        out.push(rom_byte(0x14f));

        //CORE
        block(&mut out, b"CORE", BESS_CORE_SIZE - 8);
        le16(&mut out, 1);
        le16(&mut out, 1);
        let full_model: &[u8; 4] = match self.model {
            model::DMG_B => b"GDB ",
            model::MGB => b"GM  ",
            model::SGB_NTSC | model::SGB_NTSC_NO_SFC => b"SN  ",
            model::SGB_PAL | model::SGB_PAL_NO_SFC => b"SP  ",
            model::SGB2 | model::SGB2_NO_SFC => b"S2  ",
            model::CGB_0 => b"CC0 ",
            model::CGB_A => b"CCA ",
            model::CGB_B => b"CCB ",
            model::CGB_C => b"CCC ",
            model::CGB_D => b"CCD ",
            model::CGB_E => b"CCE ",
            model::AGB_A | model::GBP_A => b"CAA ",
            _ => &[0; 4],
        };
        out.extend_from_slice(full_model);
        // pc, af, bc, de, hl, sp (registers[]: af, bc, de, hl, sp, pc)
        for r in [5, 0, 1, 2, 3, 4] {
            le16(&mut out, self.registers[r]);
        }
        out.push(self.ime);
        out.push(self.interrupt_enable);
        out.push(if self.halted { 1 } else if self.stopped { 2 } else { 0 });
        out.push(0);
        let mut io = self.io_registers;
        io[io::DIV] = (self.div_counter >> 8) as u8;
        io[io::BANK] = self.boot_rom_finished as u8;
        if self.cgb_double_speed {
            io[io::KEY1] |= 0x80;
        }
        out.extend_from_slice(&io);
        let buffer = |out: &mut Vec<u8>, size: usize, offset: usize| {
            le32(out, size as u32);
            le32(out, offset as u32);
        };
        buffer(&mut out, self.ram_size as usize, ram_offset);
        buffer(&mut out, self.vram_size as usize, vram_offset);
        buffer(&mut out, self.mbc_ram_size as usize, mbc_ram_offset);
        buffer(&mut out, 0xa0, video_offset + 5);
        buffer(&mut out, 0x7f, hram_offset);
        if self.is_cgb() {
            buffer(&mut out, 0x40, video_offset + 165);
            buffer(&mut out, 0x40, video_offset + 229);
        } else {
            buffer(&mut out, 0, 0);
            buffer(&mut out, 0, 0);
        }

        //XOAM
        block(&mut out, b"XOAM", BESS_XOAM_SIZE - 8);
        if self.is_cgb() {
            out.extend_from_slice(&self.extra_oam);
        } else {
            out.extend_from_slice(&[0; 96]);
        }

        self.save_bess_mbc_block(&mut out);
        let c = self.cartridge_type;
        if c.has_rtc {
            if c.mbc_type == MbcType::Tpp1 {
                block(&mut out, b"TPP1", 17);
                out.extend_from_slice(&self.last_rtc_second.to_le_bytes());
                for i in 0..4 {
                    out.push(self.rtc_real.data[i ^ 3]);
                }
                for i in 0..4 {
                    out.push(self.rtc_latched.data[i ^ 3]);
                }
                out.push(self.tpp1_mr4);
            } else if c.mbc_type != MbcType::Huc3 {
                block(&mut out, b"RTC ", 48);
                for t in [self.rtc_real, self.rtc_latched] {
                    for v in [t.seconds(), t.minutes(), t.hours(), t.days(), t.high()] {
                        out.extend_from_slice(&[v, 0, 0, 0]);
                    }
                }
                out.extend_from_slice(&self.last_rtc_second.to_le_bytes());
            } else {
                block(&mut out, b"HUC3", 17);
                out.extend_from_slice(&self.last_rtc_second.to_le_bytes());
                let h = &self.huc3;
                for v in [h.minutes, h.days, h.alarm_minutes, h.alarm_days] {
                    le16(&mut out, v);
                }
                out.push(h.alarm_enabled as u8);
            }
        }
        if c.mbc_type == MbcType::Mbc7 {
            block(&mut out, b"MBC7", 10);
            let m = &self.mbc7;
            out.push(
                m.latch_ready as u8
                    | (m.eeprom_do as u8) << 1
                    | (m.eeprom_di as u8) << 2
                    | (m.eeprom_clk as u8) << 3
                    | (m.eeprom_cs as u8) << 4
                    | (m.eeprom_write_enabled as u8) << 5,
            );
            out.push(m.argument_bits_left);
            for v in [m.eeprom_command, m.read_bits, m.x_latch, m.y_latch] {
                le16(&mut out, v);
            }
        }

        //END
        block(&mut out, b"END ", 0);
        //footer
        le32(&mut out, footer_start);
        out.extend_from_slice(b"BESS");
        debug_assert_eq!(out.len(), self.sameboy_state_size());
        out
    }

    /// `save_bess_mbc_block`
    fn save_bess_mbc_block(&self, out: &mut Vec<u8>) {
        let en = if self.mbc_ram_enable { 0xa } else { 0 };
        let pairs: Vec<(u16, u8)> = match self.cartridge_type.mbc_type {
            MbcType::NoMbc => return,
            MbcType::Mbc1 => vec![(0x0000, en), (0x2000, self.mbc1.bank_low), (0x4000, self.mbc1.bank_high), (0x6000, self.mbc1.mode)],
            MbcType::Mbc2 => vec![(0x0000, en), (0x0100, self.mbc2.rom_bank)],
            MbcType::Mbc3 => vec![
                (0x0000, en),
                (0x2000, self.mbc3.rom_bank),
                (0x4000, self.mbc3.ram_bank | if self.mbc3.rtc_mapped { 8 } else { 0 }),
            ],
            MbcType::Mbc5 => vec![
                (0x0000, en),
                (0x2000, self.mbc5.rom_bank_low),
                (0x3000, self.mbc5.rom_bank_high),
                (0x4000, self.mbc5.ram_bank),
            ],
            MbcType::Camera => vec![(0x0000, en), (0x2000, self.mbc5.rom_bank_low), (0x4000, self.mbc5.ram_bank)],
            MbcType::Mbc7 => vec![
                (0x0000, en),
                (0x2000, self.mbc7.rom_bank),
                (0x4000, if self.mbc7.secondary_ram_enable { 0x40 } else { 0 }),
            ],
            MbcType::Mmm01 => {
                let m = &self.mmm01;
                let p0 = (0x2000, (m.rom_bank_low & (m.rom_bank_mask << 1)) | (m.rom_bank_mid << 5));
                let p1 = (0x6000, m.mbc1_mode as u8 | (m.rom_bank_mask << 2) | (m.multiplex_mode as u8) << 6);
                let p2 = (0x4000, m.ram_bank_low | (m.ram_bank_high << 2) | (m.rom_bank_high << 4) | (m.mbc1_mode_disable as u8) << 6);
                let p3 = (0x0000, en | (m.ram_bank_mask << 4) | (m.locked as u8) << 6);
                let p4 = (0x2000, m.rom_bank_low & !(m.rom_bank_mask << 1));
                vec![p0, p1, p2, p3, p4, p1, p2, p3]
            }
            // (sic) SameBoy's HuC1 case falls through into HuC3's
            MbcType::Huc1 | MbcType::Huc3 => {
                vec![(0x0000, self.huc3.mode), (0x2000, self.huc3.rom_bank), (0x4000, self.huc3.ram_bank)]
            }
            MbcType::Tpp1 => vec![
                (0x0000, self.tpp1.rom_bank as u8),
                (0x0001, (self.tpp1.rom_bank >> 8) as u8),
                (0x0002, self.tpp1.rom_bank as u8),
                (0x0003, self.tpp1.mode),
            ],
        };
        out.extend_from_slice(b"MBC ");
        out.extend_from_slice(&(pairs.len() as u32 * 3).to_le_bytes());
        for (a, v) in pairs {
            out.extend_from_slice(&a.to_le_bytes());
            out.push(v);
        }
    }

    /// `GB_load_state_from_buffer` for states in SameBoy's own format of this version (BESS-only
    /// states from other emulators aren't supported). On error the state is left unchanged.
    pub fn load_state_sameboy(&mut self, data: &[u8]) -> Result<(), String> {
        let mut pos = 0usize;
        let mut save = self.clone_for_sameboy_load();
        // "...Except ram size, we use it to detect old saves with incorrect ram sizes"
        save.ram_size = 0;
        let mut take = |n: usize| -> Result<&[u8], String> {
            let r = data.get(pos..pos + n).ok_or("save state truncated")?;
            pos += n;
            Ok(r)
        };
        let mut header = take(HEADER)?.to_vec();
        save.sb_header(&mut Lay { buf: &mut header, load: true });
        if save.magic != self.magic {
            return Err("not a SameBoy save state of this build".into());
        }
        type F = fn(&mut Gameboy, &mut Lay);
        let sections: [(usize, F); 9] = [
            (CORE_STATE, Gameboy::sb_core_state),
            (DMA, Gameboy::sb_dma),
            (MBC, Gameboy::sb_mbc),
            (HRAM, Gameboy::sb_hram),
            (TIMING, Gameboy::sb_timing),
            (APU, Gameboy::sb_apu),
            (RTC, Gameboy::sb_rtc),
            (VIDEO, Gameboy::sb_video),
            (ACCESSORY, Gameboy::sb_accessory),
        ];
        for (size, f) in sections {
            // read_section: a shorter saved section leaves the rest as it was, a longer one is cut
            let saved = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
            let bytes = take(saved)?;
            let mut buf = vec![0u8; size];
            save.sb_dump_section(size, f, &mut buf);
            let n = saved.min(size);
            buf[..n].copy_from_slice(&bytes[..n]);
            f(&mut save, &mut Lay { buf: &mut buf, load: true });
        }

        // verify_and_update_state_compatibility
        if self.version != save.version {
            return Err("The save state is for a different version of SameBoy.".into());
        }
        if self.is_cgb() != save.is_cgb() || self.is_hle_sgb() != save.is_hle_sgb() {
            return Err("The save state is for a different Game Boy model.".into());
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
        if save.mbc_ram_size > self.mbc_ram_size {
            return Err("The save state has non-matching MBC RAM size.".into());
        }
        let mbc_ram = take(save.mbc_ram_size as usize)?.to_vec();
        let ram = take(self.ram_size as usize)?.to_vec();
        // Fix for 0.11 save states that allocate twice the amount of RAM in CGB instances
        let skip = save.ram_size.wrapping_sub(self.ram_size) as i32 as isize;
        pos = (pos as isize + skip).clamp(0, data.len() as isize) as usize;
        let vram = data.get(pos..pos + self.vram_size as usize).ok_or("save state truncated")?.to_vec();

        let ram_size = self.ram_size;
        let mbc_ram_size = self.mbc_ram_size;
        self.mbc_ram[save.mbc_ram_size as usize..mbc_ram_size as usize].fill(0xff);
        self.mbc_ram[..mbc_ram.len()].copy_from_slice(&mbc_ram);
        self.ram[..ram.len()].copy_from_slice(&ram);
        self.vram[..vram.len()].copy_from_slice(&vram);
        self.copy_sameboy_sections_from(&mut save);
        self.ram_size = ram_size;
        self.mbc_ram_size = mbc_ram_size;
        self.sanitize_state();
        Ok(())
    }

    /// The current contents of a section (what a shorter saved section leaves in place).
    fn sb_dump_section(&mut self, size: usize, f: fn(&mut Gameboy, &mut Lay), buf: &mut [u8]) {
        debug_assert_eq!(buf.len(), size);
        f(self, &mut Lay { buf, load: false });
    }

    fn clone_for_sameboy_load(&mut self) -> Box<Gameboy> {
        let mut save = Box::new(Gameboy::new_blank_for_state());
        save.copy_sameboy_sections_from(self);
        save.cartridge_type = self.cartridge_type;
        save.mbc_ram_size = self.mbc_ram_size;
        save
    }

    /// Copies every saved field (through the section layouts, so nothing is missed).
    fn copy_sameboy_sections_from(&mut self, src: &mut Gameboy) {
        type F = fn(&mut Gameboy, &mut Lay);
        let sections: [(usize, F); 10] = [
            (HEADER, Gameboy::sb_header),
            (CORE_STATE, Gameboy::sb_core_state),
            (DMA, Gameboy::sb_dma),
            (MBC, Gameboy::sb_mbc),
            (HRAM, Gameboy::sb_hram),
            (TIMING, Gameboy::sb_timing),
            (APU, Gameboy::sb_apu),
            (RTC, Gameboy::sb_rtc),
            (VIDEO, Gameboy::sb_video),
            (ACCESSORY, Gameboy::sb_accessory),
        ];
        let cartridge_type = self.cartridge_type;
        self.cartridge_type = src.cartridge_type;
        for (size, f) in sections {
            let mut buf = vec![0u8; size];
            // save every member of the MBC union so the copy is complete
            f(src, &mut Lay { buf: &mut buf, load: false });
            f(self, &mut Lay { buf: &mut buf, load: true });
        }
        self.mbc1 = src.mbc1;
        self.mbc2 = src.mbc2;
        self.mbc3 = src.mbc3;
        self.mbc5 = src.mbc5;
        self.mbc7 = src.mbc7;
        self.mmm01 = src.mmm01;
        self.huc1 = src.huc1;
        self.huc3 = src.huc3;
        self.tpp1 = src.tpp1;
        self.cartridge_type = cartridge_type;
    }
}
