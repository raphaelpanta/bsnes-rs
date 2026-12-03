//! Port of SameBoy `gb.h` / `gb.c` (core struct, init/reset, ROM/boot ROM/battery loading, GB_run).
//!
//! Deviations from SameBoy as built by bsnes (documented, intentional):
//! * The debugger, disassembler, symbol hash, cheats and cheat search are excluded (as in bsnes).
//! * Rewind is not ported: bsnes never calls `GB_set_rewind_length`, so `GB_rewind_push` is a no-op.
//! * The printer and workboy accessories are not ported: bsnes never connects them, so the
//!   `accessory` section is always zero and `printer_callback` is always NULL.
//! * SGB HLE (`sgb.c`) is not ported: for the `*_NO_SFC` models used by bsnes `gb->sgb` is NULL
//!   and `GB_sgb_write` returns immediately; `GB_get_player_count` returns 1.  Models with SGB HLE
//!   (`SGB`, `SGB2` without the NO_SFC bit) are therefore treated like their NO_SFC variants.
//! * Default border loading (`load_default_border`) is not ported (borders are never drawn
//!   for NO_SFC models since `border_mode` stays `GB_BORDER_SGB`).
//! * GBS/ISX loading and file-path based APIs are not ported (bsnes uses buffers only).
//! * `GB_log` without a log callback prints to stdout in C; here it is silent.
//! * CGB-only code paths are not reachable with the SGB/DMG models bsnes uses; modules document
//!   whether they keep or drop them.
//! * The save-state format is a private, self-consistent serialization (not BESS).
//! * Callbacks are a trait object installed for the duration of a call (see [`Callbacks`]).

use crate::apu::{Apu, ApuOutput};
use crate::display::{Fifo, Palette};
use crate::mbc::{Cartridge, CART_DEFS};

// ---------------------------------------------------------------------------------------------
// model.h
// ---------------------------------------------------------------------------------------------
pub mod model {
    pub const FAMILY_MASK: u32 = 0xF00;
    pub const DMG_FAMILY: u32 = 0x000;
    pub const MGB_FAMILY: u32 = 0x100;
    pub const CGB_FAMILY: u32 = 0x200;
    pub const GBP_BIT: u32 = 0x20;
    pub const PAL_BIT: u32 = 0x40;
    pub const NO_SFC_BIT: u32 = 0x80;

    pub const DMG_B: u32 = 0x002;
    pub const SGB: u32 = 0x004;
    pub const SGB_NTSC: u32 = SGB;
    pub const SGB_PAL: u32 = SGB | PAL_BIT;
    pub const SGB_NTSC_NO_SFC: u32 = SGB | NO_SFC_BIT;
    pub const SGB_NO_SFC: u32 = SGB_NTSC_NO_SFC;
    pub const SGB_PAL_NO_SFC: u32 = SGB | NO_SFC_BIT | PAL_BIT;
    pub const MGB: u32 = 0x100;
    pub const SGB2: u32 = 0x101;
    pub const SGB2_NO_SFC: u32 = SGB2 | NO_SFC_BIT;
    pub const CGB_0: u32 = 0x200;
    pub const CGB_A: u32 = 0x201;
    pub const CGB_B: u32 = 0x202;
    pub const CGB_C: u32 = 0x203;
    pub const CGB_D: u32 = 0x204;
    pub const CGB_E: u32 = 0x205;
    pub const AGB_A: u32 = 0x207;
    pub const GBP_A: u32 = AGB_A | GBP_BIT;
}

// ---------------------------------------------------------------------------------------------
// gb.h constants
// ---------------------------------------------------------------------------------------------
pub const STRUCT_VERSION: u32 = 15;
pub const LCDC_PERIOD: u32 = 70224;
pub const CPU_FREQUENCY: u32 = 0x400000;
pub const SGB_NTSC_FREQUENCY: u32 = 21477272 / 5;
pub const SGB_PAL_FREQUENCY: u32 = 21281370 / 5;
pub const DIV_CYCLES: u32 = 0x100;

pub const GB_CARRY_FLAG: u8 = 0x10;
pub const GB_HALF_CARRY_FLAG: u8 = 0x20;
pub const GB_SUBTRACT_FLAG: u8 = 0x40;
pub const GB_ZERO_FLAG: u8 = 0x80;

pub const GB_LCDC_BG_EN: u8 = 1;
pub const GB_LCDC_OBJ_EN: u8 = 2;
pub const GB_LCDC_OBJ_SIZE: u8 = 4;
pub const GB_LCDC_BG_MAP: u8 = 8;
pub const GB_LCDC_TILE_SEL: u8 = 0x10;
pub const GB_LCDC_WIN_ENABLE: u8 = 0x20;
pub const GB_LCDC_WIN_MAP: u8 = 0x40;
pub const GB_LCDC_ENABLE: u8 = 0x80;

pub const GB_REGISTER_AF: usize = 0;
pub const GB_REGISTER_BC: usize = 1;
pub const GB_REGISTER_DE: usize = 2;
pub const GB_REGISTER_HL: usize = 3;
pub const GB_REGISTER_SP: usize = 4;
pub const GB_REGISTER_PC: usize = 5;

/// I/O register offsets (relative to $FF00).
pub mod io {
    pub const JOYP: usize = 0x00;
    pub const SB: usize = 0x01;
    pub const SC: usize = 0x02;
    pub const DIV: usize = 0x04;
    pub const TIMA: usize = 0x05;
    pub const TMA: usize = 0x06;
    pub const TAC: usize = 0x07;
    pub const IF: usize = 0x0F;
    pub const NR10: usize = 0x10;
    pub const NR11: usize = 0x11;
    pub const NR12: usize = 0x12;
    pub const NR13: usize = 0x13;
    pub const NR14: usize = 0x14;
    pub const NR21: usize = 0x16;
    pub const NR22: usize = 0x17;
    pub const NR23: usize = 0x18;
    pub const NR24: usize = 0x19;
    pub const NR30: usize = 0x1A;
    pub const NR31: usize = 0x1B;
    pub const NR32: usize = 0x1C;
    pub const NR33: usize = 0x1D;
    pub const NR34: usize = 0x1E;
    pub const NR41: usize = 0x20;
    pub const NR42: usize = 0x21;
    pub const NR43: usize = 0x22;
    pub const NR44: usize = 0x23;
    pub const NR50: usize = 0x24;
    pub const NR51: usize = 0x25;
    pub const NR52: usize = 0x26;
    pub const WAV_START: usize = 0x30;
    pub const WAV_END: usize = 0x3F;
    pub const LCDC: usize = 0x40;
    pub const STAT: usize = 0x41;
    pub const SCY: usize = 0x42;
    pub const SCX: usize = 0x43;
    pub const LY: usize = 0x44;
    pub const LYC: usize = 0x45;
    pub const DMA: usize = 0x46;
    pub const BGP: usize = 0x47;
    pub const OBP0: usize = 0x48;
    pub const OBP1: usize = 0x49;
    pub const WY: usize = 0x4A;
    pub const WX: usize = 0x4B;
    pub const KEY0: usize = 0x4C;
    pub const KEY1: usize = 0x4D;
    pub const VBK: usize = 0x4F;
    pub const BANK: usize = 0x50;
    pub const HDMA1: usize = 0x51;
    pub const HDMA2: usize = 0x52;
    pub const HDMA3: usize = 0x53;
    pub const HDMA4: usize = 0x54;
    pub const HDMA5: usize = 0x55;
    pub const RP: usize = 0x56;
    pub const BGPI: usize = 0x68;
    pub const BGPD: usize = 0x69;
    pub const OBPI: usize = 0x6A;
    pub const OBPD: usize = 0x6B;
    pub const OPRI: usize = 0x6C;
    pub const SVBK: usize = 0x70;
    pub const PSM: usize = 0x71;
    pub const PSWX: usize = 0x72;
    pub const PSWY: usize = 0x73;
    pub const PSW: usize = 0x74;
    pub const PGB: usize = 0x75;
    pub const PCM12: usize = 0x76;
    pub const PCM34: usize = 0x77;
}

// GB_border_mode_t
pub const GB_BORDER_SGB: u8 = 0;
pub const GB_BORDER_NEVER: u8 = 1;
pub const GB_BORDER_ALWAYS: u8 = 2;

// tima_reload_state
pub const GB_TIMA_RUNNING: u8 = 0;
pub const GB_TIMA_RELOADING: u8 = 1;
pub const GB_TIMA_RELOADED: u8 = 2;

// frame_skip_state
pub const GB_FRAMESKIP_LCD_TURNED_ON: u8 = 0;
pub const GB_FRAMESKIP_FIRST_FRAME_RENDERED: u8 = 1;

// mbc1_wiring
pub const GB_STANDARD_MBC1_WIRING: u8 = 0;
pub const GB_MBC1M_WIRING: u8 = 1;

// GB_rtc_mode_t
pub const GB_RTC_MODE_SYNC_TO_HOST: u8 = 0;
pub const GB_RTC_MODE_ACCURATE: u8 = 1;

// GB_rumble_mode_t
pub const GB_RUMBLE_DISABLED: u8 = 0;
pub const GB_RUMBLE_CARTRIDGE_ONLY: u8 = 1;
pub const GB_RUMBLE_ALL_GAMES: u8 = 2;

// GB_color_correction_mode_t (only stored; CGB only)
pub const GB_COLOR_CORRECTION_DISABLED: u8 = 0;

pub const GB_KEY_MAX: usize = 8;

// ---------------------------------------------------------------------------------------------
// Callbacks
// ---------------------------------------------------------------------------------------------

/// Callback presence mask bits (SameBoy distinguishes NULL from non-NULL callbacks; the
/// behaviour of the core sometimes depends on whether a callback is installed).
pub mod cb {
    pub const VBLANK: u32 = 1 << 0;
    pub const LCD_LINE: u32 = 1 << 1;
    pub const JOYP_WRITE: u32 = 1 << 2;
    pub const ICD_PIXEL: u32 = 1 << 3;
    pub const ICD_HRESET: u32 = 1 << 4;
    pub const ICD_VRESET: u32 = 1 << 5;
    pub const SAMPLE: u32 = 1 << 6;
    pub const RGB_ENCODE: u32 = 1 << 7;
    pub const READ_MEMORY: u32 = 1 << 8;
    pub const WRITE_MEMORY: u32 = 1 << 9;
    pub const SERIAL_BIT_START: u32 = 1 << 10;
    pub const SERIAL_BIT_END: u32 = 1 << 11;
    pub const LOG: u32 = 1 << 12;
    pub const RUMBLE: u32 = 1 << 13;
    pub const INFRARED: u32 = 1 << 14;
    pub const CAMERA_GET_PIXEL: u32 = 1 << 15;
    pub const CAMERA_UPDATE_REQUEST: u32 = 1 << 16;
    pub const LCD_STATUS: u32 = 1 << 17;
    pub const EXECUTION: u32 = 1 << 18;
    pub const UPDATE_INPUT_HINT: u32 = 1 << 19;
}

/// Host callbacks (SameBoy's `GB_set_*_callback` family).
///
/// `mask()` declares which callbacks are "installed" (non-NULL in C terms); it is read once
/// when the callbacks are attached with [`Gameboy::with_callbacks`].  Methods that are not
/// in the mask are never called.
#[allow(unused_variables)]
pub trait Callbacks {
    fn mask(&self) -> u32;
    fn vblank(&mut self, gb: &mut Gameboy, ty: crate::display::VblankType) {}
    fn lcd_line(&mut self, gb: &mut Gameboy, line: u8) {}
    fn lcd_status(&mut self, gb: &mut Gameboy, on: bool) {}
    fn joyp_write(&mut self, gb: &mut Gameboy, value: u8) {}
    fn icd_pixel(&mut self, gb: &mut Gameboy, pixel: u8) {}
    fn icd_hreset(&mut self, gb: &mut Gameboy) {}
    fn icd_vreset(&mut self, gb: &mut Gameboy) {}
    fn sample(&mut self, gb: &mut Gameboy, sample: &mut crate::apu::Sample) {}
    fn rgb_encode(&mut self, r: u8, g: u8, b: u8) -> u32 {
        (r as u32) << 16 | (g as u32) << 8 | b as u32
    }
    fn read_memory(&mut self, gb: &mut Gameboy, addr: u16, data: u8) -> u8 {
        data
    }
    /// Return false to prevent the write.
    fn write_memory(&mut self, gb: &mut Gameboy, addr: u16, data: u8) -> bool {
        true
    }
    fn serial_bit_start(&mut self, gb: &mut Gameboy, bit: bool) {}
    fn serial_bit_end(&mut self, gb: &mut Gameboy) -> bool {
        true
    }
    fn log(&mut self, gb: &mut Gameboy, msg: &str) {}
    fn rumble(&mut self, gb: &mut Gameboy, amplitude: f64) {}
    fn infrared(&mut self, gb: &mut Gameboy, on: bool) {}
    fn camera_get_pixel(&mut self, gb: &mut Gameboy, x: u8, y: u8) -> u8 {
        0
    }
    fn camera_update_request(&mut self, gb: &mut Gameboy) {}
    fn execution(&mut self, gb: &mut Gameboy, addr: u16, opcode: u8) {}
    fn update_input_hint(&mut self, gb: &mut Gameboy) {}
}

/// A no-op callback set.
pub struct NoCallbacks;
impl Callbacks for NoCallbacks {
    fn mask(&self) -> u32 {
        0
    }
}

// ---------------------------------------------------------------------------------------------
// Sub-structures
// ---------------------------------------------------------------------------------------------

/// GB_rtc_time_t: data[5] = seconds, minutes, hours, days, high.
/// TPP1 view: seconds, minutes, hours:5 | weekday:3 << 5, weeks.
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct RtcTime {
    pub data: [u8; 5],
}

impl RtcTime {
    #[inline] pub fn seconds(&self) -> u8 { self.data[0] }
    #[inline] pub fn minutes(&self) -> u8 { self.data[1] }
    #[inline] pub fn hours(&self) -> u8 { self.data[2] }
    #[inline] pub fn days(&self) -> u8 { self.data[3] }
    #[inline] pub fn high(&self) -> u8 { self.data[4] }
    #[inline] pub fn set_seconds(&mut self, v: u8) { self.data[0] = v }
    #[inline] pub fn set_minutes(&mut self, v: u8) { self.data[1] = v }
    #[inline] pub fn set_hours(&mut self, v: u8) { self.data[2] = v }
    #[inline] pub fn set_days(&mut self, v: u8) { self.data[3] = v }
    #[inline] pub fn set_high(&mut self, v: u8) { self.data[4] = v }
    // TPP1 bitfield view
    #[inline] pub fn tpp1_hours(&self) -> u8 { self.data[2] & 0x1F }
    #[inline] pub fn tpp1_weekday(&self) -> u8 { self.data[2] >> 5 }
    #[inline] pub fn tpp1_weeks(&self) -> u8 { self.data[3] }
    #[inline] pub fn set_tpp1_hours(&mut self, v: u8) { self.data[2] = (self.data[2] & 0xE0) | (v & 0x1F) }
    #[inline] pub fn set_tpp1_weekday(&mut self, v: u8) { self.data[2] = (self.data[2] & 0x1F) | ((v & 7) << 5) }
    #[inline] pub fn set_tpp1_weeks(&mut self, v: u8) { self.data[3] = v }
}

// MBC union members.  In C these are bitfields inside a union; here each is a separate struct
// and the code must mask on assignment to emulate the bitfield width (noted per field).
#[derive(Clone, Copy, Default, Debug)]
pub struct Mbc1State { pub bank_low: u8 /*5*/, pub bank_high: u8 /*2*/, pub mode: u8 /*1*/ }
#[derive(Clone, Copy, Default, Debug)]
pub struct Mbc2State { pub rom_bank: u8 /*4*/ }
#[derive(Clone, Copy, Default, Debug)]
pub struct Mbc3State { pub rom_bank: u8, pub ram_bank: u8 /*3*/, pub rtc_mapped: bool }
#[derive(Clone, Copy, Default, Debug)]
pub struct Mbc5State { pub rom_bank_low: u8, pub rom_bank_high: u8 /*1*/, pub ram_bank: u8 /*4*/ }
#[derive(Clone, Copy, Default, Debug)]
pub struct Mbc7State {
    pub x_latch: u16,
    pub y_latch: u16,
    pub rom_bank: u8,
    pub latch_ready: bool,
    pub eeprom_do: bool,
    pub eeprom_di: bool,
    pub eeprom_clk: bool,
    pub eeprom_cs: bool,
    pub eeprom_command: u16, /*11*/
    pub read_bits: u16,
    pub argument_bits_left: u8, /*5*/
    pub secondary_ram_enable: bool,
    pub eeprom_write_enabled: bool,
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Mmm01State {
    pub rom_bank_low: u8,  /*5*/
    pub rom_bank_mid: u8,  /*2*/
    pub mbc1_mode: bool,
    pub rom_bank_mask: u8, /*4*/
    pub rom_bank_high: u8, /*2*/
    pub ram_bank_low: u8,  /*2*/
    pub ram_bank_high: u8, /*2*/
    pub ram_bank_mask: u8, /*2*/
    pub locked: bool,
    pub mbc1_mode_disable: bool,
    pub multiplex_mode: bool,
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Huc1State { pub bank_low: u8 /*6*/, pub bank_high: u8 /*3*/, pub ir_mode: bool }
#[derive(Clone, Copy, Default, Debug)]
pub struct Huc3State {
    pub rom_bank: u8, /*7*/
    pub ram_bank: u8, /*4*/
    pub mode: u8,     /*4*/
    pub minutes: u16,
    pub days: u16,
    pub alarm_minutes: u16,
    pub alarm_days: u16,
    pub access_index: u8,
    pub alarm_enabled: bool,
    pub read: u8,
    pub access_flags: u8,
}
#[derive(Clone, Copy, Default, Debug)]
pub struct Tpp1State { pub rom_bank: u16, pub ram_bank: u8, pub mode: u8 }

// ---------------------------------------------------------------------------------------------
// GB_gameboy_t
// ---------------------------------------------------------------------------------------------

pub struct Gameboy {
    // ---- header ----
    pub magic: u32,
    pub version: u32,

    // ---- core_state ----
    /// af, bc, de, hl, sp, pc. Low byte of af is f, high byte is a (little-endian union).
    pub registers: [u16; 6],
    pub ime: u8,
    pub interrupt_enable: u8,
    pub cgb_ram_bank: u8,
    pub model: u32,
    pub cgb_mode: bool,
    pub cgb_double_speed: bool,
    pub halted: bool,
    pub stopped: bool,
    pub boot_rom_finished: bool,
    pub ime_toggle: bool,
    pub halt_bug: bool,
    pub just_halted: bool,
    pub infrared_input: bool,
    pub extra_oam: [u8; 0xFF00 - 0xFEA0],
    pub ram_size: u32,
    pub ir_sensor: i32,
    pub effective_ir_input: bool,
    pub address_bus: u16,
    pub data_bus: u8,
    pub data_bus_decay_countdown: u32,

    // ---- dma ----
    pub hdma_on: bool,
    pub hdma_on_hblank: bool,
    pub hdma_steps_left: u8,
    pub hdma_current_src: u16,
    pub hdma_current_dest: u16,
    pub dma_current_dest: u8,
    pub last_dma_read: u8,
    pub dma_current_src: u16,
    pub dma_cycles: u16,
    pub dma_cycles_modulo: i8,
    pub dma_ppu_vram_conflict: bool,
    pub dma_ppu_vram_conflict_addr: u16,
    pub allow_hdma_on_wake: bool,
    pub dma_restarting: bool,

    // ---- mbc ----
    pub mbc_rom_bank: u16,
    pub mbc_rom0_bank: u16,
    pub mbc_ram_bank: u8,
    pub mbc_ram_size: u32,
    pub mbc_ram_enable: bool,
    pub mbc1: Mbc1State,
    pub mbc2: Mbc2State,
    pub mbc3: Mbc3State,
    pub mbc5: Mbc5State,
    pub mbc7: Mbc7State,
    pub mmm01: Mmm01State,
    pub huc1: Huc1State,
    pub huc3: Huc3State,
    pub tpp1: Tpp1State,
    pub rumble_strength: u8,
    pub cart_ir: bool,
    pub camera_registers_mapped: bool,
    pub camera_registers: [u8; 0x36],
    pub camera_alignment: u8,
    pub camera_countdown: i32,

    // ---- hram ----
    pub hram: [u8; 0xFFFF - 0xFF80],
    pub io_registers: [u8; 0x80],

    // ---- timing ----
    pub display_cycles: i32,
    pub display_state: i32,
    pub div_cycles: i32,
    pub div_state: i32,
    pub div_counter: u16,
    pub tima_reload_state: u8,
    pub serial_master_clock: bool,
    pub serial_mask: u8,
    pub double_speed_alignment: u8,
    pub serial_count: u8,
    pub speed_switch_halt_countdown: i32,
    pub speed_switch_countdown: u8,
    pub speed_switch_freeze: u8,
    pub cycles_since_vblank_callback: u32,
    pub lcd_disabled_outside_of_vblank: bool,
    pub allowed_pending_cycles: i32,
    pub mode3_batching_length: u16,
    pub joyp_switching_delay: u8,
    pub joyp_switch_value: u8,
    pub key_bounce_timing: [u16; GB_KEY_MAX],

    // ---- apu ----
    pub apu: Apu,

    // ---- rtc ----
    pub rtc_real: RtcTime,
    pub rtc_latched: RtcTime,
    pub last_rtc_second: u64,
    pub rtc_cycles: u32,
    pub tpp1_mr4: u8,

    // ---- video ----
    pub vram_size: u32,
    pub cgb_vram_bank: bool,
    pub oam: [u8; 0xA0],
    pub background_palettes_data: [u8; 0x40],
    pub object_palettes_data: [u8; 0x40],
    pub position_in_line: u8,
    pub stat_interrupt_line: bool,
    pub window_y: u8,
    pub frame_skip_state: u8,
    pub oam_read_blocked: bool,
    pub vram_read_blocked: bool,
    pub oam_write_blocked: bool,
    pub vram_write_blocked: bool,
    pub current_line: u8,
    pub ly_for_comparison: u16,
    pub bg_fifo: Fifo,
    pub oam_fifo: Fifo,
    pub fetcher_y: u8,
    pub cycles_for_line: u16,
    pub current_tile: u8,
    pub current_tile_attributes: u8,
    pub current_tile_data: [u8; 2],
    pub fetcher_state: u8,
    pub window_is_being_fetched: bool,
    pub wx166_glitch_do_not_use: bool,
    pub wx_triggered: bool,
    pub visible_objs: [u8; 10],
    pub objects_x: [u8; 10],
    pub objects_y: [u8; 10],
    pub object_tile_data: [u8; 2],
    pub mode2_y_bus: u8,
    /// union { mode2_x_bus; object_flags; } — same storage, use either name via accessors.
    pub mode2_x_bus: u8,
    pub n_visible_objs: u8,
    pub orig_n_visible_objs: u8,
    pub oam_search_index: u8,
    pub accessed_oam_row: u8,
    pub mode_for_interrupt: u8,
    pub lyc_interrupt_line: bool,
    pub cgb_palettes_blocked: bool,
    pub current_lcd_line: u8,
    pub object_priority: u8,
    pub oam_ppu_blocked: bool,
    pub vram_ppu_blocked: bool,
    pub cgb_palettes_ppu_blocked: bool,
    pub object_fetch_aborted: bool,
    pub during_object_fetch: bool,
    pub object_low_line_address: u16,
    pub wy_triggered: bool,
    pub window_tile_x: u8,
    pub lcd_x: u8,
    pub is_odd_frame: bool,
    pub last_tile_data_address: u16,
    pub last_tile_index_address: u16,
    pub data_for_sel_glitch: u8,
    pub delayed_glitch_hblank_interrupt: bool,
    pub frame_repeat_countdown: u32,
    pub disable_window_pixel_insertion_glitch: bool,
    pub insert_bg_pixel: bool,
    pub cpu_vram_bus: u8,
    pub frame_parity_ticks: u32,
    pub last_tileset: bool,
    pub cgb_wx_glitch: bool,
    pub line_has_fractional_scrolling: bool,
    pub wy_check_modulo: u8,
    pub wy_check_scheduled: bool,
    pub wy_just_checked: bool,
    pub wx_166_interrupt_glitch: bool,

    // ---- accessory ---- (printer/workboy not ported; always GB_ACCESSORY_NONE)
    pub accessory: u8,

    // ---- unsaved ----
    pub rom: Vec<u8>,
    pub rom_size: u32,
    pub cartridge_type: Cartridge,
    pub mbc1_wiring: u8,
    pub is_mbc30: bool,
    pub pending_cycles: u32,
    pub ram: Vec<u8>,
    pub vram: Vec<u8>,
    pub mbc_ram: Vec<u8>,
    /// Pixel output (NULL in C unless GB_set_pixels_output is called).
    pub screen: Option<Vec<u32>>,
    pub background_palettes_rgb: [u32; 0x20],
    pub object_palettes_rgb: [u32; 0x20],
    pub dmg_palette: Option<Palette>,
    pub color_correction_mode: u8,
    pub light_temperature: f64,
    pub keys: [[bool; GB_KEY_MAX]; 4],
    pub use_faux_analog: [bool; 4],
    pub faux_analog_inputs: [(i8, i8); 4],
    pub faux_analog_ticks: u8,
    pub accelerometer_x: f64,
    pub accelerometer_y: f64,
    pub border_mode: u8,
    pub tried_loading_sgb_border: bool,
    pub has_sgb_border: bool,
    pub objects_disabled: bool,
    pub background_disabled: bool,
    pub joyp_accessed: bool,
    pub illegal_inputs_allowed: bool,
    pub no_bouncing_emulation: bool,
    pub joypad_is_stable: bool,
    pub last_sync: u64,
    pub last_render: u64,
    pub cycles_since_last_sync: u64,
    pub rtc_mode: u8,
    pub rtc_second_length: u32,
    pub clock_rate: u32,
    pub unmultiplied_clock_rate: u32,
    pub data_bus_decay: u32,
    pub apu_output: ApuOutput,
    pub turbo: bool,
    pub turbo_dont_skip: bool,
    pub turbo_cap_multiplier: f64,
    pub enable_skipped_frame_vblank_callbacks: bool,
    pub disable_rendering: bool,
    pub boot_rom: [u8; 0x900],
    pub vblank_just_occured: bool,
    pub cycles_since_run: u32,
    pub clock_multiplier: f64,
    pub rumble_mode: u8,
    pub rumble_on_cycles: u32,
    pub rumble_off_cycles: u32,
    pub wx_just_changed: bool,
    pub tile_sel_glitch: bool,
    pub disable_oam_corruption: bool,
    pub in_dma_read: bool,
    pub hdma_in_progress: bool,
    pub returned_open_bus: bool,
    pub addr_for_hdma_conflict: u16,
    pub during_div_write: bool,

    // ---- Rust-specific ----
    /// Installed callbacks (valid only during `with_callbacks`).
    pub(crate) cb: Option<*mut (dyn Callbacks + 'static)>,
    pub(crate) cb_mask: u32,
    /// Test hook: when set, all CPU memory accesses (GB_read_memory/GB_write_memory and the
    /// CPU-internal cycle accesses) go to this flat 64 KiB array (used by the SM83 JSON tests).
    pub flat_memory: Option<Box<[u8; 0x10000]>>,
}

// The raw callback pointer is only ever dereferenced while `with_callbacks` holds the
// `&mut dyn Callbacks` borrow, so moving a Gameboy between threads is sound.
unsafe impl Send for Gameboy {}

impl Gameboy {
    /// All fields zeroed (the state after `memset(gb, 0, sizeof(*gb))`).
    fn blank() -> Self {
        Gameboy {
            magic: 0,
            version: 0,
            registers: [0; 6],
            ime: 0,
            interrupt_enable: 0,
            cgb_ram_bank: 0,
            model: 0,
            cgb_mode: false,
            cgb_double_speed: false,
            halted: false,
            stopped: false,
            boot_rom_finished: false,
            ime_toggle: false,
            halt_bug: false,
            just_halted: false,
            infrared_input: false,
            extra_oam: [0; 0x60],
            ram_size: 0,
            ir_sensor: 0,
            effective_ir_input: false,
            address_bus: 0,
            data_bus: 0,
            data_bus_decay_countdown: 0,
            hdma_on: false,
            hdma_on_hblank: false,
            hdma_steps_left: 0,
            hdma_current_src: 0,
            hdma_current_dest: 0,
            dma_current_dest: 0,
            last_dma_read: 0,
            dma_current_src: 0,
            dma_cycles: 0,
            dma_cycles_modulo: 0,
            dma_ppu_vram_conflict: false,
            dma_ppu_vram_conflict_addr: 0,
            allow_hdma_on_wake: false,
            dma_restarting: false,
            mbc_rom_bank: 0,
            mbc_rom0_bank: 0,
            mbc_ram_bank: 0,
            mbc_ram_size: 0,
            mbc_ram_enable: false,
            mbc1: Default::default(),
            mbc2: Default::default(),
            mbc3: Default::default(),
            mbc5: Default::default(),
            mbc7: Default::default(),
            mmm01: Default::default(),
            huc1: Default::default(),
            huc3: Default::default(),
            tpp1: Default::default(),
            rumble_strength: 0,
            cart_ir: false,
            camera_registers_mapped: false,
            camera_registers: [0; 0x36],
            camera_alignment: 0,
            camera_countdown: 0,
            hram: [0; 0x7F],
            io_registers: [0; 0x80],
            display_cycles: 0,
            display_state: 0,
            div_cycles: 0,
            div_state: 0,
            div_counter: 0,
            tima_reload_state: 0,
            serial_master_clock: false,
            serial_mask: 0,
            double_speed_alignment: 0,
            serial_count: 0,
            speed_switch_halt_countdown: 0,
            speed_switch_countdown: 0,
            speed_switch_freeze: 0,
            cycles_since_vblank_callback: 0,
            lcd_disabled_outside_of_vblank: false,
            allowed_pending_cycles: 0,
            mode3_batching_length: 0,
            joyp_switching_delay: 0,
            joyp_switch_value: 0,
            key_bounce_timing: [0; GB_KEY_MAX],
            apu: Apu::default(),
            rtc_real: RtcTime::default(),
            rtc_latched: RtcTime::default(),
            last_rtc_second: 0,
            rtc_cycles: 0,
            tpp1_mr4: 0,
            vram_size: 0,
            cgb_vram_bank: false,
            oam: [0; 0xA0],
            background_palettes_data: [0; 0x40],
            object_palettes_data: [0; 0x40],
            position_in_line: 0,
            stat_interrupt_line: false,
            window_y: 0,
            frame_skip_state: 0,
            oam_read_blocked: false,
            vram_read_blocked: false,
            oam_write_blocked: false,
            vram_write_blocked: false,
            current_line: 0,
            ly_for_comparison: 0,
            bg_fifo: Fifo::default(),
            oam_fifo: Fifo::default(),
            fetcher_y: 0,
            cycles_for_line: 0,
            current_tile: 0,
            current_tile_attributes: 0,
            current_tile_data: [0; 2],
            fetcher_state: 0,
            window_is_being_fetched: false,
            wx166_glitch_do_not_use: false,
            wx_triggered: false,
            visible_objs: [0; 10],
            objects_x: [0; 10],
            objects_y: [0; 10],
            object_tile_data: [0; 2],
            mode2_y_bus: 0,
            mode2_x_bus: 0,
            n_visible_objs: 0,
            orig_n_visible_objs: 0,
            oam_search_index: 0,
            accessed_oam_row: 0,
            mode_for_interrupt: 0,
            lyc_interrupt_line: false,
            cgb_palettes_blocked: false,
            current_lcd_line: 0,
            object_priority: 0,
            oam_ppu_blocked: false,
            vram_ppu_blocked: false,
            cgb_palettes_ppu_blocked: false,
            object_fetch_aborted: false,
            during_object_fetch: false,
            object_low_line_address: 0,
            wy_triggered: false,
            window_tile_x: 0,
            lcd_x: 0,
            is_odd_frame: false,
            last_tile_data_address: 0,
            last_tile_index_address: 0,
            data_for_sel_glitch: 0,
            delayed_glitch_hblank_interrupt: false,
            frame_repeat_countdown: 0,
            disable_window_pixel_insertion_glitch: false,
            insert_bg_pixel: false,
            cpu_vram_bus: 0,
            frame_parity_ticks: 0,
            last_tileset: false,
            cgb_wx_glitch: false,
            line_has_fractional_scrolling: false,
            wy_check_modulo: 0,
            wy_check_scheduled: false,
            wy_just_checked: false,
            wx_166_interrupt_glitch: false,
            accessory: 0,
            rom: Vec::new(),
            rom_size: 0,
            cartridge_type: CART_DEFS[0],
            mbc1_wiring: 0,
            is_mbc30: false,
            pending_cycles: 0,
            ram: Vec::new(),
            vram: Vec::new(),
            mbc_ram: Vec::new(),
            screen: None,
            background_palettes_rgb: [0; 0x20],
            object_palettes_rgb: [0; 0x20],
            dmg_palette: None,
            color_correction_mode: 0,
            light_temperature: 0.0,
            keys: [[false; GB_KEY_MAX]; 4],
            use_faux_analog: [false; 4],
            faux_analog_inputs: [(0, 0); 4],
            faux_analog_ticks: 0,
            accelerometer_x: 0.0,
            accelerometer_y: 0.0,
            border_mode: 0,
            tried_loading_sgb_border: false,
            has_sgb_border: false,
            objects_disabled: false,
            background_disabled: false,
            joyp_accessed: false,
            illegal_inputs_allowed: false,
            no_bouncing_emulation: false,
            joypad_is_stable: false,
            last_sync: 0,
            last_render: 0,
            cycles_since_last_sync: 0,
            rtc_mode: 0,
            rtc_second_length: 0,
            clock_rate: 0,
            unmultiplied_clock_rate: 0,
            data_bus_decay: 0,
            apu_output: ApuOutput::default(),
            turbo: false,
            turbo_dont_skip: false,
            turbo_cap_multiplier: 0.0,
            enable_skipped_frame_vblank_callbacks: false,
            disable_rendering: false,
            boot_rom: [0; 0x900],
            vblank_just_occured: false,
            cycles_since_run: 0,
            clock_multiplier: 0.0,
            rumble_mode: 0,
            rumble_on_cycles: 0,
            rumble_off_cycles: 0,
            wx_just_changed: false,
            tile_sel_glitch: false,
            disable_oam_corruption: false,
            in_dma_read: false,
            hdma_in_progress: false,
            returned_open_bus: false,
            addr_for_hdma_conflict: 0,
            during_div_write: false,
            cb: None,
            cb_mask: 0,
            flat_memory: None,
        }
    }

    pub(crate) fn new_blank_for_state() -> Self {
        Self::blank()
    }

    // ---------------- register accessors (GB_REGISTER_ORDER, little endian) ----------------
    #[inline] pub fn af(&self) -> u16 { self.registers[GB_REGISTER_AF] }
    #[inline] pub fn bc(&self) -> u16 { self.registers[GB_REGISTER_BC] }
    #[inline] pub fn de(&self) -> u16 { self.registers[GB_REGISTER_DE] }
    #[inline] pub fn hl(&self) -> u16 { self.registers[GB_REGISTER_HL] }
    #[inline] pub fn sp(&self) -> u16 { self.registers[GB_REGISTER_SP] }
    #[inline] pub fn pc(&self) -> u16 { self.registers[GB_REGISTER_PC] }
    #[inline] pub fn set_af(&mut self, v: u16) { self.registers[GB_REGISTER_AF] = v }
    #[inline] pub fn set_bc(&mut self, v: u16) { self.registers[GB_REGISTER_BC] = v }
    #[inline] pub fn set_de(&mut self, v: u16) { self.registers[GB_REGISTER_DE] = v }
    #[inline] pub fn set_hl(&mut self, v: u16) { self.registers[GB_REGISTER_HL] = v }
    #[inline] pub fn set_sp(&mut self, v: u16) { self.registers[GB_REGISTER_SP] = v }
    #[inline] pub fn set_pc(&mut self, v: u16) { self.registers[GB_REGISTER_PC] = v }
    #[inline] pub fn a(&self) -> u8 { (self.registers[0] >> 8) as u8 }
    #[inline] pub fn f(&self) -> u8 { self.registers[0] as u8 }
    #[inline] pub fn b(&self) -> u8 { (self.registers[1] >> 8) as u8 }
    #[inline] pub fn c(&self) -> u8 { self.registers[1] as u8 }
    #[inline] pub fn d(&self) -> u8 { (self.registers[2] >> 8) as u8 }
    #[inline] pub fn e(&self) -> u8 { self.registers[2] as u8 }
    #[inline] pub fn h(&self) -> u8 { (self.registers[3] >> 8) as u8 }
    #[inline] pub fn l(&self) -> u8 { self.registers[3] as u8 }
    #[inline] pub fn set_a(&mut self, v: u8) { self.registers[0] = (self.registers[0] & 0x00FF) | ((v as u16) << 8) }
    #[inline] pub fn set_f(&mut self, v: u8) { self.registers[0] = (self.registers[0] & 0xFF00) | v as u16 }
    #[inline] pub fn set_b(&mut self, v: u8) { self.registers[1] = (self.registers[1] & 0x00FF) | ((v as u16) << 8) }
    #[inline] pub fn set_c(&mut self, v: u8) { self.registers[1] = (self.registers[1] & 0xFF00) | v as u16 }
    #[inline] pub fn set_d(&mut self, v: u8) { self.registers[2] = (self.registers[2] & 0x00FF) | ((v as u16) << 8) }
    #[inline] pub fn set_e(&mut self, v: u8) { self.registers[2] = (self.registers[2] & 0xFF00) | v as u16 }
    #[inline] pub fn set_h(&mut self, v: u8) { self.registers[3] = (self.registers[3] & 0x00FF) | ((v as u16) << 8) }
    #[inline] pub fn set_l(&mut self, v: u8) { self.registers[3] = (self.registers[3] & 0xFF00) | v as u16 }

    /// union { mode2_x_bus; object_flags; }
    #[inline] pub fn object_flags(&self) -> u8 { self.mode2_x_bus }
    #[inline] pub fn set_object_flags(&mut self, v: u8) { self.mode2_x_bus = v }

    // ---------------- callbacks ----------------

    /// Install `cb` for the duration of `f`.  Nested calls restore the previous callbacks.
    pub fn with_callbacks<R>(&mut self, cb: &mut dyn Callbacks, f: impl FnOnce(&mut Self) -> R) -> R {
        let mask = cb.mask();
        let ptr: *mut (dyn Callbacks + '_) = cb;
        // SAFETY: the pointer is only dereferenced while this function's borrow of `cb` is live;
        // it is removed (restored to the previous value) before returning.
        let ptr: *mut (dyn Callbacks + 'static) = unsafe { std::mem::transmute(ptr) };
        let prev = self.cb.replace(ptr);
        let prev_mask = std::mem::replace(&mut self.cb_mask, mask);
        let r = f(self);
        self.cb = prev;
        self.cb_mask = prev_mask;
        r
    }

    #[inline(always)]
    pub fn has_cb(&self, mask: u32) -> bool {
        self.cb_mask & mask != 0
    }

    #[inline(always)]
    fn cbp(&self) -> Option<*mut (dyn Callbacks + 'static)> {
        self.cb
    }

    pub(crate) fn cb_vblank(&mut self, ty: crate::display::VblankType) {
        if self.has_cb(cb::VBLANK) { if let Some(p) = self.cbp() { unsafe { (*p).vblank(self, ty) } } }
    }
    pub(crate) fn cb_lcd_line(&mut self, line: u8) {
        if self.has_cb(cb::LCD_LINE) { if let Some(p) = self.cbp() { unsafe { (*p).lcd_line(self, line) } } }
    }
    pub(crate) fn cb_lcd_status(&mut self, on: bool) {
        if self.has_cb(cb::LCD_STATUS) { if let Some(p) = self.cbp() { unsafe { (*p).lcd_status(self, on) } } }
    }
    pub(crate) fn cb_joyp_write(&mut self, value: u8) {
        if self.has_cb(cb::JOYP_WRITE) { if let Some(p) = self.cbp() { unsafe { (*p).joyp_write(self, value) } } }
    }
    pub(crate) fn cb_icd_pixel(&mut self, pixel: u8) {
        if self.has_cb(cb::ICD_PIXEL) { if let Some(p) = self.cbp() { unsafe { (*p).icd_pixel(self, pixel) } } }
    }
    pub(crate) fn cb_icd_hreset(&mut self) {
        if self.has_cb(cb::ICD_HRESET) { if let Some(p) = self.cbp() { unsafe { (*p).icd_hreset(self) } } }
    }
    pub(crate) fn cb_icd_vreset(&mut self) {
        if self.has_cb(cb::ICD_VRESET) { if let Some(p) = self.cbp() { unsafe { (*p).icd_vreset(self) } } }
    }
    pub(crate) fn cb_sample(&mut self, sample: &mut crate::apu::Sample) {
        if self.has_cb(cb::SAMPLE) { if let Some(p) = self.cbp() { unsafe { (*p).sample(self, sample) } } }
    }
    /// Caller must check `has_cb(cb::RGB_ENCODE)` (C dereferences the callback unconditionally
    /// in some places); returns 0 if none is installed.
    pub(crate) fn cb_rgb_encode(&mut self, r: u8, g: u8, b: u8) -> u32 {
        if self.has_cb(cb::RGB_ENCODE) { if let Some(p) = self.cbp() { return unsafe { (*p).rgb_encode(r, g, b) }; } }
        0
    }
    pub(crate) fn cb_read_memory(&mut self, addr: u16, data: u8) -> u8 {
        if self.has_cb(cb::READ_MEMORY) { if let Some(p) = self.cbp() { return unsafe { (*p).read_memory(self, addr, data) }; } }
        data
    }
    pub(crate) fn cb_write_memory(&mut self, addr: u16, data: u8) -> bool {
        if self.has_cb(cb::WRITE_MEMORY) { if let Some(p) = self.cbp() { return unsafe { (*p).write_memory(self, addr, data) }; } }
        true
    }
    pub(crate) fn cb_serial_bit_start(&mut self, bit: bool) {
        if self.has_cb(cb::SERIAL_BIT_START) { if let Some(p) = self.cbp() { unsafe { (*p).serial_bit_start(self, bit) } } }
    }
    pub(crate) fn cb_serial_bit_end(&mut self) -> bool {
        if self.has_cb(cb::SERIAL_BIT_END) { if let Some(p) = self.cbp() { return unsafe { (*p).serial_bit_end(self) }; } }
        true
    }
    pub(crate) fn cb_rumble(&mut self, amp: f64) {
        if self.has_cb(cb::RUMBLE) { if let Some(p) = self.cbp() { unsafe { (*p).rumble(self, amp) } } }
    }
    pub(crate) fn cb_infrared(&mut self, on: bool) {
        if self.has_cb(cb::INFRARED) { if let Some(p) = self.cbp() { unsafe { (*p).infrared(self, on) } } }
    }
    pub(crate) fn cb_camera_get_pixel(&mut self, x: u8, y: u8) -> u8 {
        if self.has_cb(cb::CAMERA_GET_PIXEL) { if let Some(p) = self.cbp() { return unsafe { (*p).camera_get_pixel(self, x, y) }; } }
        0
    }
    pub(crate) fn cb_camera_update_request(&mut self) {
        if self.has_cb(cb::CAMERA_UPDATE_REQUEST) { if let Some(p) = self.cbp() { unsafe { (*p).camera_update_request(self) } } }
    }
    pub(crate) fn cb_execution(&mut self, addr: u16, opcode: u8) {
        if self.has_cb(cb::EXECUTION) { if let Some(p) = self.cbp() { unsafe { (*p).execution(self, addr, opcode) } } }
    }
    pub(crate) fn cb_update_input_hint(&mut self) {
        if self.has_cb(cb::UPDATE_INPUT_HINT) { if let Some(p) = self.cbp() { unsafe { (*p).update_input_hint(self) } } }
    }

    /// GB_log.  Without a log callback this is silent (C prints to stdout).
    pub fn log(&mut self, msg: &str) {
        if self.has_cb(cb::LOG) {
            if let Some(p) = self.cbp() {
                unsafe { (*p).log(self, msg) }
            }
        }
    }

    // ---------------- model queries ----------------
    #[inline] pub fn is_cgb(&self) -> bool { self.model >= model::CGB_0 }
    #[inline] pub fn is_cgb_in_cgb_mode(&self) -> bool { self.cgb_mode }
    #[inline]
    pub fn is_sgb(&self) -> bool {
        (self.model & !model::PAL_BIT & !model::NO_SFC_BIT) == model::SGB
            || (self.model & !model::NO_SFC_BIT) == model::SGB2
    }
    /// SGB HLE is not ported (see module docs): always false here, which matches bsnes's
    /// NO_SFC models.  (`(model & ~PAL) == SGB || model == SGB2` in C.)
    #[inline]
    pub fn is_hle_sgb(&self) -> bool {
        false
    }
    /// `gb->sgb != NULL` — always false in this port (SGB HLE not ported).
    #[inline]
    pub fn has_sgb(&self) -> bool {
        false
    }
    pub fn get_model(&self) -> u32 { self.model }
    pub fn is_inited(&self) -> bool { self.magic == state_magic() }

    // ---------------- GB_init ----------------
    pub fn new(model: u32) -> Self {
        let mut gb = Self::blank();
        gb.model = model;
        if gb.is_cgb() {
            gb.ram_size = 0x1000 * 8;
            gb.vram_size = 0x2000 * 2;
        } else {
            gb.ram_size = 0x2000;
            gb.vram_size = 0x2000;
        }
        // malloc'd, uninitialized in C; reset_ram fills ram, reset clears vram
        gb.ram = vec![0; gb.ram_size as usize];
        gb.vram = vec![0; gb.vram_size as usize];
        gb.cartridge_type = CART_DEFS[0];
        gb.clock_multiplier = 1.0;
        gb.apu_output.max_cycles_per_sample = 0x400;
        if model & model::NO_SFC_BIT != 0 {
            /* Disable time syncing. Timing should be done by the SFC emulator. */
            gb.turbo = true;
        }
        gb.data_bus_decay = 12;
        gb.reset();
        gb
    }

    pub fn load_boot_rom(&mut self, buffer: &[u8]) {
        let size = buffer.len().min(self.boot_rom.len());
        self.boot_rom.fill(0xFF);
        self.boot_rom[..size].copy_from_slice(&buffer[..size]);
    }

    pub fn load_rom(&mut self, buffer: &[u8]) {
        self.rom_size = rounded_rom_size(buffer.len()) as u32;
        self.rom = vec![0xFF; self.rom_size as usize];
        self.rom[..buffer.len()].copy_from_slice(buffer);
        self.configure_cart();
        self.tried_loading_sgb_border = false;
        self.has_sgb_border = false;
    }

    /// GB_set_pixels_output: enable (or disable) the internal 160x144 (256x224 capacity) RGB
    /// output buffer.
    pub fn set_pixels_output(&mut self, enabled: bool) {
        self.screen = if enabled { Some(vec![0; 256 * 224]) } else { None };
    }
    pub fn pixels(&self) -> Option<&[u32]> {
        self.screen.as_deref()
    }

    pub fn set_turbo_mode(&mut self, on: bool, no_frame_skip: bool) {
        self.turbo = on;
        self.turbo_dont_skip = no_frame_skip;
    }
    pub fn set_turbo_cap(&mut self, multiplier: f64) { self.turbo_cap_multiplier = multiplier; }
    pub fn set_rendering_disabled(&mut self, disabled: bool) { self.disable_rendering = disabled; }
    pub fn set_infrared_input(&mut self, state: bool) { self.infrared_input = state; }
    pub fn set_open_bus_decay_time(&mut self, decay: u32) { self.data_bus_decay = decay; }
    pub fn set_border_mode(&mut self, mode: u8) {
        if self.border_mode > GB_BORDER_ALWAYS { return; }
        self.border_mode = mode;
    }
    pub fn set_accelerometer_values(&mut self, x: f64, y: f64) {
        self.accelerometer_x = x;
        self.accelerometer_y = y;
    }
    pub fn has_accelerometer(&self) -> bool { self.cartridge_type.mbc_type == crate::mbc::MbcType::Mbc7 }
    pub fn rom_supports_alarms(&self) -> bool { self.cartridge_type.mbc_type == crate::mbc::MbcType::Huc3 }
    pub fn get_player_count(&self) -> u32 { 1 }

    // ---------------- serial (external clock) ----------------
    pub fn serial_get_data_bit(&mut self) -> bool {
        if self.io_registers[io::SC] & 0x80 == 0 {
            return false;
        }
        if self.io_registers[io::SC] & 1 != 0 {
            self.log("Serial read request while using internal clock. \n");
            return true;
        }
        self.io_registers[io::SB] & 0x80 != 0
    }
    pub fn serial_set_data_bit(&mut self, data: bool) {
        if self.io_registers[io::SC] & 0x80 == 0 {
            return;
        }
        if self.io_registers[io::SC] & 1 != 0 {
            self.log("Serial write request while using internal clock. \n");
            return;
        }
        self.io_registers[io::SB] <<= 1;
        self.io_registers[io::SB] |= data as u8;
        self.serial_count += 1;
        if self.serial_count == 8 {
            self.io_registers[io::SC] &= !0x80;
            self.io_registers[io::IF] |= 8;
            self.serial_count = 0;
        }
    }

    // ---------------- clock rate ----------------
    pub fn get_clock_rate(&self) -> u32 { self.clock_rate }
    pub fn get_unmultiplied_clock_rate(&self) -> u32 { self.unmultiplied_clock_rate }
    pub fn set_clock_multiplier(&mut self, multiplier: f64) {
        if multiplier != self.clock_multiplier {
            self.clock_multiplier = multiplier;
            self.update_clock_rate();
        }
    }
    pub fn update_clock_rate(&mut self) {
        if self.model & model::PAL_BIT != 0 {
            self.unmultiplied_clock_rate = SGB_PAL_FREQUENCY;
        } else if (self.model & !model::NO_SFC_BIT) == model::SGB {
            self.unmultiplied_clock_rate = SGB_NTSC_FREQUENCY;
        } else {
            self.unmultiplied_clock_rate = CPU_FREQUENCY;
        }
        self.clock_rate = (self.unmultiplied_clock_rate as f64 * self.clock_multiplier) as u32;
        let rate = self.apu_output.sample_rate;
        self.set_sample_rate(rate);
    }

    // ---------------- reset ----------------
    fn reset_ram(&mut self) {
        use crate::random::random as rnd;
        match self.model {
            model::MGB | model::CGB_E | model::AGB_A | model::GBP_A => {
                for i in 0..self.ram_size as usize {
                    self.ram[i] = rnd();
                }
            }
            model::DMG_B | model::SGB_NTSC | model::SGB_PAL | model::SGB_NTSC_NO_SFC | model::SGB_PAL_NO_SFC => {
                for i in 0..self.ram_size as usize {
                    self.ram[i] = rnd();
                    if i & 0x100 != 0 {
                        self.ram[i] &= rnd();
                    } else {
                        self.ram[i] |= rnd();
                    }
                }
            }
            model::SGB2 | model::SGB2_NO_SFC => {
                for i in 0..self.ram_size as usize {
                    self.ram[i] = 0x55;
                    self.ram[i] ^= rnd() & rnd() & rnd();
                }
            }
            model::CGB_0 | model::CGB_A | model::CGB_B | model::CGB_C => {
                for i in 0..self.ram_size as usize {
                    if (i & 0x808) == 0x800 || (i & 0x808) == 0x008 {
                        self.ram[i] = 0;
                    } else {
                        self.ram[i] = rnd() | rnd() | rnd() | rnd() | rnd();
                    }
                }
            }
            model::CGB_D => {
                for i in 0..self.ram_size as usize {
                    self.ram[i] = rnd();
                    if i & 0x800 != 0 {
                        self.ram[i] &= rnd();
                    } else {
                        self.ram[i] |= rnd();
                    }
                }
            }
            _ => {}
        }

        /* HRAM */
        match self.model {
            model::CGB_0 | model::CGB_A | model::CGB_B | model::CGB_C | model::CGB_D | model::CGB_E
            | model::AGB_A | model::GBP_A => {
                for i in 0..self.hram.len() {
                    self.hram[i] = rnd();
                }
            }
            model::DMG_B | model::MGB | model::SGB_NTSC | model::SGB_PAL | model::SGB_NTSC_NO_SFC
            | model::SGB_PAL_NO_SFC | model::SGB2 | model::SGB2_NO_SFC => {
                for i in 0..self.hram.len() {
                    if i & 1 != 0 {
                        self.hram[i] = rnd() | rnd() | rnd();
                    } else {
                        self.hram[i] = rnd() & rnd() & rnd();
                    }
                }
            }
            _ => {}
        }

        /* OAM */
        match self.model {
            model::DMG_B | model::MGB | model::SGB_NTSC | model::SGB_PAL | model::SGB_NTSC_NO_SFC
            | model::SGB_PAL_NO_SFC | model::SGB2 | model::SGB2_NO_SFC => {
                for i in 0..self.oam.len() {
                    if i & 2 != 0 {
                        self.oam[i] = rnd() & rnd() & rnd();
                    } else {
                        self.oam[i] = rnd() | rnd() | rnd();
                    }
                }
            }
            _ => {}
        }

        /* Wave RAM */
        match self.model {
            model::MGB => {
                for i in 0..(io::WAV_END - io::WAV_START) {
                    if i & 1 != 0 {
                        self.io_registers[io::WAV_START + i] = rnd() & rnd();
                    } else {
                        self.io_registers[io::WAV_START + i] = rnd() | rnd();
                    }
                }
            }
            model::DMG_B | model::SGB_NTSC | model::SGB_PAL | model::SGB_NTSC_NO_SFC | model::SGB_PAL_NO_SFC
            | model::SGB2 | model::SGB2_NO_SFC => {
                for i in 0..(io::WAV_END - io::WAV_START) {
                    if i & 1 != 0 {
                        self.io_registers[io::WAV_START + i] = rnd() & rnd() & rnd();
                    } else {
                        self.io_registers[io::WAV_START + i] = rnd() | rnd() | rnd();
                    }
                }
            }
            _ => {}
        }

        for i in 0..self.extra_oam.len() {
            self.extra_oam[i] = rnd();
        }

        if self.is_cgb() {
            for i in 0..64 {
                self.background_palettes_data[i] = rnd();
                self.object_palettes_data[i] = rnd();
            }
            for i in 0..32u8 {
                self.palette_changed(true, i * 2);
                self.palette_changed(false, i * 2);
            }
        }

        if !self.cartridge_type.has_battery {
            self.mbc_ram.fill(0xFF);
        }
    }

    /// Zero every saved section (`memset(gb, 0, GB_SECTION_OFFSET(unsaved))`), keeping all
    /// unsaved fields.
    fn clear_saved_sections(&mut self) {
        let mut fresh = Self::blank();
        macro_rules! keep {
            ($($f:ident),* $(,)?) => { $( std::mem::swap(&mut fresh.$f, &mut self.$f); )* };
        }
        keep!(
            rom, rom_size, cartridge_type, mbc1_wiring, is_mbc30, pending_cycles, ram, vram, mbc_ram,
            screen, background_palettes_rgb, object_palettes_rgb, dmg_palette, color_correction_mode,
            light_temperature, keys, use_faux_analog, faux_analog_inputs, faux_analog_ticks,
            accelerometer_x, accelerometer_y, border_mode, tried_loading_sgb_border, has_sgb_border,
            objects_disabled, background_disabled, joyp_accessed, illegal_inputs_allowed,
            no_bouncing_emulation, joypad_is_stable, last_sync, last_render, cycles_since_last_sync,
            rtc_mode, rtc_second_length, clock_rate, unmultiplied_clock_rate, data_bus_decay,
            apu_output, turbo, turbo_dont_skip, turbo_cap_multiplier,
            enable_skipped_frame_vblank_callbacks, disable_rendering, boot_rom, vblank_just_occured,
            cycles_since_run, clock_multiplier, rumble_mode, rumble_on_cycles, rumble_off_cycles,
            wx_just_changed, tile_sel_glitch, disable_oam_corruption, in_dma_read, hdma_in_progress,
            returned_open_bus, addr_for_hdma_conflict, during_div_write, cb, cb_mask, flat_memory,
        );
        *self = fresh;
    }

    fn reset_internal(&mut self, quick: bool) {
        struct Preserved {
            hram: [u8; 0x7F],
            background_palettes_data: [u8; 0x40],
            object_palettes_data: [u8; 0x40],
            oam: [u8; 0xA0],
            extra_oam: [u8; 0x60],
            dma: u8,
            obp0: u8,
            obp1: u8,
        }
        let preserved = if quick {
            Some(Preserved {
                hram: self.hram,
                background_palettes_data: self.background_palettes_data,
                object_palettes_data: self.object_palettes_data,
                oam: self.oam,
                extra_oam: self.extra_oam,
                dma: self.io_registers[io::DMA],
                obp0: self.io_registers[io::OBP0],
                obp1: self.io_registers[io::OBP1],
            })
        } else {
            None
        };

        let mbc_ram_size = self.mbc_ram_size;
        let model = self.model;
        self.update_clock_rate();
        let rtc = (self.rtc_real, self.rtc_latched, self.last_rtc_second, self.rtc_cycles, self.tpp1_mr4);
        self.clear_saved_sections();
        (self.rtc_real, self.rtc_latched, self.last_rtc_second, self.rtc_cycles, self.tpp1_mr4) = rtc;
        self.model = model;
        self.version = STRUCT_VERSION;

        self.reset_mbc();

        self.last_rtc_second = crate::timing::time_now();
        self.cgb_ram_bank = 1;
        self.io_registers[io::JOYP] = 0xCF;
        self.mbc_ram_size = mbc_ram_size;
        if self.is_cgb() {
            self.ram_size = 0x1000 * 8;
            self.vram_size = 0x2000 * 2;
            self.vram.clear();
            self.vram.resize(self.vram_size as usize, 0);
            self.cgb_mode = true;
            self.object_priority = crate::display::GB_OBJECT_PRIORITY_INDEX;
        } else {
            self.ram_size = 0x2000;
            self.vram_size = 0x2000;
            self.vram.clear();
            self.vram.resize(self.vram_size as usize, 0);
            self.object_priority = crate::display::GB_OBJECT_PRIORITY_X;
            self.update_dmg_palette();
        }
        if self.ram.len() != self.ram_size as usize {
            self.ram.resize(self.ram_size as usize, 0);
        }

        self.serial_mask = 0x80;
        self.io_registers[io::SC] = 0x7E;
        self.accessed_oam_row = 0xFF; // -1
        self.dma_current_dest = 0xA1;

        // GB_is_hle_sgb: SGB HLE not ported (gb->sgb stays NULL)

        self.set_internal_div_counter(8);
        /* TODO: AGS-101 is inverted in comparison to AGS-001 and AGB */
        self.is_odd_frame = self.model > model::CGB_E;

        if let Some(p) = preserved {
            self.hram = p.hram;
            self.background_palettes_data = p.background_palettes_data;
            self.object_palettes_data = p.object_palettes_data;
            self.oam = p.oam;
            self.extra_oam = p.extra_oam;
            self.io_registers[io::DMA] = p.dma;
            self.io_registers[io::OBP0] = p.obp0;
            self.io_registers[io::OBP1] = p.obp1;
        } else {
            self.reset_ram();
            /* These are not deterministic, but 00 (CGB) and FF (DMG) are the most common initial values by far.
             The retain their previous values on quick resets */
            let v = if self.is_cgb() { 0x00 } else { 0xFF };
            self.io_registers[io::DMA] = v;
            self.io_registers[io::OBP0] = v;
            self.io_registers[io::OBP1] = v;
        }
        self.apu.apu_cycles_in_2mhz = true;

        self.magic = state_magic();
        // request_boot_rom: boot_rom_load_callback not supported (bsnes loads the boot ROM
        // explicitly with GB_load_boot_rom_from_buffer).
        // GB_rewind_push: rewind not ported (never enabled by bsnes).
    }

    pub fn reset(&mut self) {
        self.reset_internal(false);
    }

    pub fn quick_reset(&mut self) {
        self.reset_internal(true);
    }

    pub fn switch_model_and_reset(&mut self, model: u32) {
        self.model = model;
        if self.is_cgb() {
            self.ram_size = 0x1000 * 8;
            self.vram_size = 0x2000 * 2;
        } else {
            self.ram_size = 0x2000;
            self.vram_size = 0x2000;
        }
        self.ram.resize(self.ram_size as usize, 0);
        self.vram.resize(self.vram_size as usize, 0);
        self.reset();
    }

    // ---------------- GB_run ----------------

    /// GB_run: runs one CPU "step" (an instruction or interrupt dispatch, possibly batched),
    /// returning the time passed in 8 MHz ticks.  Uses the currently installed callbacks.
    pub fn run(&mut self) -> u32 {
        self.vblank_just_occured = false;
        // gb->sgb intro-animation branch: SGB HLE not ported (gb->sgb is NULL for NO_SFC).
        self.cycles_since_run = 0;
        self.cpu_run();
        if self.vblank_just_occured {
            self.update_faux_analog();
        }
        if self.io_registers[io::IF] & 0x10 == 0 && (self.io_registers[io::JOYP] & 0x30) != 0x30 {
            self.joyp_accessed = true;
        }
        self.cycles_since_run
    }

    /// GB_run with `cb` installed.
    pub fn run_with(&mut self, cb: &mut dyn Callbacks) -> u32 {
        self.with_callbacks(cb, |gb| gb.run())
    }

    /// GB_run_frame: returns the time passed since the last frame, in nanoseconds.
    pub fn run_frame(&mut self) -> u64 {
        let old_turbo = self.turbo;
        let old_dont_skip = self.turbo_dont_skip;
        let old_turbo_cap = self.turbo_cap_multiplier;
        self.turbo = true;
        self.turbo_dont_skip = true;
        self.turbo_cap_multiplier = 0.0;
        self.cycles_since_last_sync = 0;
        loop {
            self.run();
            if self.vblank_just_occured {
                break;
            }
        }
        self.turbo = old_turbo;
        self.turbo_dont_skip = old_dont_skip;
        self.turbo_cap_multiplier = old_turbo_cap;
        self.cycles_since_last_sync * 1_000_000_000 / 2 / self.get_clock_rate() as u64
    }

    // ---------------- battery ----------------

    pub fn save_battery_size(&self) -> usize {
        use crate::mbc::MbcType;
        if !self.cartridge_type.has_battery {
            return 0;
        }
        if self.cartridge_type.mbc_type == MbcType::Tpp1 && self.rom[0x153] & 8 == 0 {
            return 0;
        }
        if self.mbc_ram_size == 0 && !self.cartridge_type.has_rtc {
            return 0;
        }
        if self.cartridge_type.mbc_type == MbcType::Huc3 {
            return self.mbc_ram_size as usize + HUC3_RTC_SAVE_SIZE;
        }
        if self.cartridge_type.mbc_type == MbcType::Tpp1 {
            return self.mbc_ram_size as usize + TPP1_RTC_SAVE_SIZE;
        }
        self.mbc_ram_size as usize + if self.cartridge_type.has_rtc { VBA64_RTC_SAVE_SIZE } else { 0 }
    }

    fn fill_tpp1_save_data(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(b"TPP1");
        out.extend_from_slice(&0x100u16.to_be_bytes());
        out.push(self.tpp1_mr4);
        out.push(0);
        out.extend_from_slice(&crate::timing::time_now().to_le_bytes());
        for i in 0..4 {
            out.push(self.rtc_real.data[i ^ 3]);
        }
    }

    fn vba_rtc_bytes(t: &RtcTime, out: &mut Vec<u8>) {
        for i in 0..5 {
            out.push(t.data[i]);
            out.extend_from_slice(&[0, 0, 0]);
        }
    }

    /// GB_save_battery_to_buffer; returns None if there is nothing to save.
    pub fn save_battery(&self) -> Option<Vec<u8>> {
        use crate::mbc::MbcType;
        if self.save_battery_size() == 0 {
            return None;
        }
        let mut out = Vec::with_capacity(self.save_battery_size());
        out.extend_from_slice(&self.mbc_ram[..self.mbc_ram_size as usize]);
        if self.cartridge_type.mbc_type == MbcType::Tpp1 {
            self.fill_tpp1_save_data(&mut out);
        } else if self.cartridge_type.mbc_type == MbcType::Huc3 {
            out.extend_from_slice(&self.last_rtc_second.to_le_bytes());
            out.extend_from_slice(&self.huc3.minutes.to_le_bytes());
            out.extend_from_slice(&self.huc3.days.to_le_bytes());
            out.extend_from_slice(&self.huc3.alarm_minutes.to_le_bytes());
            out.extend_from_slice(&self.huc3.alarm_days.to_le_bytes());
            out.push(self.huc3.alarm_enabled as u8);
        } else if self.cartridge_type.has_rtc {
            Self::vba_rtc_bytes(&self.rtc_real, &mut out);
            Self::vba_rtc_bytes(&self.rtc_latched, &mut out);
            out.extend_from_slice(&crate::timing::time_now().to_le_bytes());
        }
        Some(out)
    }

    /// GB_load_battery_from_buffer
    pub fn load_battery(&mut self, buffer: &[u8]) {
        use crate::mbc::MbcType;
        let size = buffer.len();
        let n = (self.mbc_ram_size as usize).min(size).min(self.mbc_ram.len());
        self.mbc_ram[..n].copy_from_slice(&buffer[..n]);
        let ram = self.mbc_ram_size as usize;
        let now = crate::timing::time_now();
        let reset_rtc = 'load: {
            if size <= ram {
                break 'load true;
            }
            let rest = &buffer[ram..];
            if self.cartridge_type.mbc_type == MbcType::Tpp1 {
                if rest.len() < TPP1_RTC_SAVE_SIZE {
                    break 'load true;
                }
                self.last_rtc_second = u64::from_le_bytes(rest[8..16].try_into().unwrap());
                for i in 0..4 {
                    self.rtc_real.data[i ^ 3] = rest[16 + i];
                }
                if self.last_rtc_second > now {
                    break 'load true;
                }
                return;
            }
            if self.cartridge_type.mbc_type == MbcType::Huc3 {
                if rest.len() < HUC3_RTC_SAVE_SIZE {
                    break 'load true;
                }
                self.last_rtc_second = u64::from_le_bytes(rest[0..8].try_into().unwrap());
                self.huc3.minutes = u16::from_le_bytes([rest[8], rest[9]]);
                self.huc3.days = u16::from_le_bytes([rest[10], rest[11]]);
                self.huc3.alarm_minutes = u16::from_le_bytes([rest[12], rest[13]]);
                self.huc3.alarm_days = u16::from_le_bytes([rest[14], rest[15]]);
                self.huc3.alarm_enabled = rest[16] != 0;
                if self.last_rtc_second > now {
                    break 'load true;
                }
                return;
            }
            let vba = |rest: &[u8], off: usize| {
                let mut t = RtcTime::default();
                for i in 0..5 {
                    t.data[i] = rest[off + i * 4];
                }
                t
            };
            match rest.len() {
                SAMEBOY_LEGACY_RTC_SAVE_SIZE => {
                    self.rtc_real.data.copy_from_slice(&rest[0..5]);
                    self.rtc_latched.data.copy_from_slice(&rest[0..5]);
                    // time_t, platform specific: 8 bytes on all supported (64-bit) platforms
                    self.last_rtc_second = u64::from_le_bytes(rest[5..13].try_into().unwrap());
                }
                VBA32_RTC_SAVE_SIZE => {
                    self.rtc_real = vba(rest, 0);
                    self.rtc_latched = vba(rest, 20);
                    self.last_rtc_second = u32::from_le_bytes(rest[40..44].try_into().unwrap()) as u64;
                }
                VBA64_RTC_SAVE_SIZE => {
                    self.rtc_real = vba(rest, 0);
                    self.rtc_latched = vba(rest, 20);
                    self.last_rtc_second = u64::from_le_bytes(rest[40..48].try_into().unwrap());
                }
                _ => break 'load true,
            }
            if self.last_rtc_second > now {
                break 'load true;
            }
            if self.last_rtc_second < 852076800 {
                break 'load true;
            }
            self.rtc_set_time(now);
            false
        };
        if reset_rtc {
            self.last_rtc_second = now;
            self.rtc_real.data[4] |= 0x80;
            if self.cartridge_type.mbc_type == MbcType::Huc3 {
                self.huc3.days = 0xFFFF;
                self.huc3.minutes = 0xFFF;
                self.huc3.alarm_enabled = false;
            }
        }
    }

    pub fn time_to_alarm(&self) -> u32 {
        if self.cartridge_type.mbc_type != crate::mbc::MbcType::Huc3 { return 0; }
        if !self.huc3.alarm_enabled { return 0; }
        if self.huc3.alarm_days & 0x2000 == 0 { return 0; }
        let current_time = (self.huc3.days as u32 & 0x1FFF) * 24 * 60 * 60 + self.huc3.minutes as u32 * 60
            + (crate::timing::time_now() % 60) as u32;
        let alarm_time = (self.huc3.alarm_days as u32 & 0x1FFF) * 24 * 60 * 60 + self.huc3.alarm_minutes as u32 * 60;
        if current_time > alarm_time { return 0; }
        alarm_time - current_time
    }

    pub fn get_rom_title(&self) -> String {
        let mut s = String::new();
        if self.rom_size >= 0x4000 {
            for i in 0..0x10 {
                let c = self.rom[0x134 + i];
                if !(0x20..0x80).contains(&c) { break; }
                s.push(c as char);
            }
        }
        s
    }
}

const SAMEBOY_LEGACY_RTC_SAVE_SIZE: usize = 5 + 8; // packed GB_rtc_time_t + time_t
const VBA32_RTC_SAVE_SIZE: usize = 20 + 20 + 4;
const VBA64_RTC_SAVE_SIZE: usize = 20 + 20 + 8;
const TPP1_RTC_SAVE_SIZE: usize = 4 + 2 + 1 + 1 + 8 + 4;
const HUC3_RTC_SAVE_SIZE: usize = 8 + 2 + 2 + 2 + 2 + 1;

pub fn state_magic() -> u32 {
    u32::from_be_bytes(*b"SAME")
}

pub(crate) fn rounded_rom_size(size: usize) -> usize {
    let mut size = (size + 0x3FFF) & !0x3FFF; /* Round to bank */
    /* And then round to a power of two */
    while size & (size.wrapping_sub(1)) != 0 {
        size |= size >> 1;
        size += 1;
    }
    if size < 0x8000 {
        size = 0x8000;
    }
    size
}
