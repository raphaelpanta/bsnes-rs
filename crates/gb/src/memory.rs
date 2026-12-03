//! Port of SameBoy `memory.c`.
//!
//! Notes:
//! * Debugger watchpoints and cheats are excluded (as bsnes builds SameBoy).
//! * CGB-only paths are kept where they are simple (they are unreachable on the DMG/SGB models
//!   bsnes uses, since `is_cgb()`/`cgb_mode` are false there).
//! * The C MBC state is a union of bitfield structs.  Bitfield truncation is emulated by masking
//!   on assignment.  The one place where union aliasing is observable — `gb->mbc3.rtc_mapped`
//!   read for non-MBC3 carts with an RTC (TPP1, HuC3) — is emulated by [`Gameboy::mbc3_rtc_mapped_alias`].
//! * `GB_log` calls with formatted messages are only formatted when a log callback is installed.

use crate::apu::{GB_NOISE, GB_SQUARE_1, GB_SQUARE_2, GB_WAVE};
use crate::camera::GB_CAMERA_SHOOT_AND_1D_FLAGS;
use crate::display::VblankType;
use crate::gb::*;
use crate::mbc::MbcType;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Bus {
    Main, /* In DMG: Cart and RAM. In CGB: Cart only */
    Ram,  /* In CGB only. */
    Vram,
}

#[inline]
fn bitwise_glitch(a: u16, b: u16, c: u16) -> u16 {
    ((a ^ c) & (b ^ c)) ^ c
}

#[inline]
fn bitwise_glitch_read(a: u16, b: u16, c: u16) -> u16 {
    b | (a & c)
}

#[inline]
fn bitwise_glitch_read_secondary(a: u16, b: u16, c: u16, d: u16) -> u16 {
    (b & (a | c | d)) | (a & c & d)
}

fn bitwise_glitch_tertiary_read_1(a: u16, b: u16, c: u16, d: u16, e: u16) -> u16 {
    c | (a & b & d & e)
}

fn bitwise_glitch_tertiary_read_2(a: u16, b: u16, c: u16, d: u16, e: u16) -> u16 {
    (c & (a | b | d | e)) | (a & b & d & e)
}

fn bitwise_glitch_tertiary_read_3(a: u16, b: u16, c: u16, d: u16, e: u16) -> u16 {
    (c & (a | b | d | e)) | (b & d & e)
}

#[allow(clippy::too_many_arguments)]
fn bitwise_glitch_quaternary_read_dmg(_a: u16, b: u16, c: u16, d: u16, e: u16, f: u16, g: u16, h: u16) -> u16 {
    (e & (h | g | (!d & f) | c | b)) | (c & g & h)
}

#[allow(clippy::too_many_arguments)]
fn bitwise_glitch_quaternary_read_sgb2(a: u16, b: u16, c: u16, _d: u16, e: u16, f: u16, g: u16, h: u16) -> u16 {
    (e & (h | g | c | (a & b))) | ((c & g & h) & (b | a | !f))
}

type TertiaryOp = fn(u16, u16, u16, u16, u16) -> u16;
type QuaternaryOp = fn(u16, u16, u16, u16, u16, u16, u16, u16) -> u16;

impl Gameboy {
    // ----------------------------------------------------------------------------------------
    // OAM as little-endian u16 words (the C code casts gb->oam to uint16_t *)
    // ----------------------------------------------------------------------------------------
    #[inline]
    fn oam16(&self, byte_offset: isize) -> u16 {
        let i = byte_offset as usize;
        u16::from_le_bytes([self.oam_ext(i), self.oam_ext(i + 1)])
    }
    #[inline]
    fn set_oam16(&mut self, byte_offset: isize, v: u16) {
        let i = byte_offset as usize;
        let b = v.to_le_bytes();
        self.set_oam_ext(i, b[0]);
        self.set_oam_ext(i + 1, b[1]);
    }
    /// `gb->oam[i]` allowing the C out-of-bounds access past the 0xA0-byte OAM: with
    /// `accessed_oam_row == 0xA0` the OAM-bug code touches `oam[0xA0..0xA8]`, which in the C
    /// struct layout is `background_palettes_data[0..8]`.
    #[inline]
    fn oam_ext(&self, i: usize) -> u8 {
        if i < 0xA0 { self.oam[i] } else { self.background_palettes_data[i - 0xA0] }
    }
    #[inline]
    fn set_oam_ext(&mut self, i: usize, v: u8) {
        if i < 0xA0 { self.oam[i] = v } else { self.background_palettes_data[i - 0xA0] = v }
    }

    /// `gb->mbc3.rtc_mapped` as read through the C union for any cartridge type.
    #[inline]
    fn mbc3_rtc_mapped_alias(&self) -> bool {
        match self.cartridge_type.mbc_type {
            // union byte 1 bit 3: tpp1.rom_bank (uint16_t) bit 11
            MbcType::Tpp1 => self.tpp1.rom_bank & 0x800 != 0,
            // union byte 1 bit 3: huc3.ram_bank:4 bit 3
            MbcType::Huc3 => self.huc3.ram_bank & 8 != 0,
            _ => self.mbc3.rtc_mapped,
        }
    }

    fn bus_for_addr(&self, addr: u16) -> Bus {
        if addr < 0x8000 {
            return Bus::Main;
        }
        if addr < 0xA000 {
            return Bus::Vram;
        }
        if addr < 0xC000 {
            return Bus::Main;
        }
        if self.is_cgb() {
            Bus::Ram
        } else {
            Bus::Main
        }
    }

    /// GB_trigger_oam_bug
    pub(crate) fn trigger_oam_bug(&mut self, address: u16) {
        if self.is_cgb() {
            return;
        }
        if (0xFE00..0xFF00).contains(&address) {
            self.display_sync();
            if self.accessed_oam_row != 0xFF && self.accessed_oam_row >= 8 {
                let row = self.accessed_oam_row as isize;
                let v = bitwise_glitch(self.oam16(row), self.oam16(row - 8), self.oam16(row - 4));
                self.set_oam16(row, v);
                for i in 2..8 {
                    let v = self.oam_ext(row as usize - 8 + i);
                    self.set_oam_ext(row as usize + i, v);
                }
            }
        }
    }

    fn oam_bug_secondary_read_corruption(&mut self) {
        if self.accessed_oam_row < 0x98 {
            let row = self.accessed_oam_row as isize;
            let v = bitwise_glitch_read_secondary(
                self.oam16(row - 16),
                self.oam16(row - 8),
                self.oam16(row),
                self.oam16(row - 4),
            );
            self.set_oam16(row - 8, v);
            let row = row as usize;
            for i in 0..8 {
                self.oam[row - 0x10 + i] = self.oam[row - 0x08 + i];
            }
        }
    }

    fn oam_bug_quaternary_read_corruption(&mut self, op: QuaternaryOp) {
        if self.accessed_oam_row < 0x98 {
            let row = self.accessed_oam_row as isize;
            let v = op(
                self.oam16(0),
                self.oam16(row),
                self.oam16(row - 4),
                self.oam16(row - 6),
                self.oam16(row - 8),
                self.oam16(row - 14),
                self.oam16(row - 16),
                self.oam16(row - 32),
            );
            self.set_oam16(row - 8, v);
            let row = row as usize;
            for i in 0..8 {
                let b = self.oam[row - 0x08 + i];
                self.oam[row - 0x20 + i] = b;
                self.oam[row - 0x10 + i] = b;
            }
        }
    }

    fn oam_bug_tertiary_read_corruption(&mut self, op: TertiaryOp) {
        if self.accessed_oam_row < 0x98 {
            let row = self.accessed_oam_row as isize;
            let v = op(
                self.oam16(row),
                self.oam16(row - 4),
                self.oam16(row - 8),
                self.oam16(row - 16),
                self.oam16(row - 32),
            );
            self.set_oam16(row - 8, v);
            let row = row as usize;
            for i in 0..8 {
                let b = self.oam[row - 0x08 + i];
                self.oam[row - 0x20 + i] = b;
                self.oam[row - 0x10 + i] = b;
            }
        }
    }

    /// GB_trigger_oam_bug_read
    pub(crate) fn trigger_oam_bug_read(&mut self, address: u16) {
        if self.is_cgb() {
            return;
        }
        if (0xFE00..0xFF00).contains(&address) {
            if self.accessed_oam_row != 0xFF && self.accessed_oam_row >= 8 {
                let is_sgb2 = (self.model & !model::NO_SFC_BIT) == model::SGB2;
                if (self.accessed_oam_row & 0x18) == 0x10 {
                    self.oam_bug_secondary_read_corruption();
                } else if (self.accessed_oam_row & 0x18) == 0x00 {
                    /* Everything in this specific case is *extremely* revision and instance specific. */
                    if self.model == model::MGB {
                        /* TODO: This is rather simplified, research further */
                        self.oam_bug_tertiary_read_corruption(bitwise_glitch_tertiary_read_3);
                    } else if self.accessed_oam_row == 0x40 {
                        self.oam_bug_quaternary_read_corruption(if is_sgb2 {
                            bitwise_glitch_quaternary_read_sgb2
                        } else {
                            bitwise_glitch_quaternary_read_dmg
                        });
                    } else if !is_sgb2 {
                        if self.accessed_oam_row == 0x20 {
                            self.oam_bug_tertiary_read_corruption(bitwise_glitch_tertiary_read_2);
                        } else if self.accessed_oam_row == 0x60 {
                            self.oam_bug_tertiary_read_corruption(bitwise_glitch_tertiary_read_3);
                        } else {
                            self.oam_bug_tertiary_read_corruption(bitwise_glitch_tertiary_read_1);
                        }
                    } else {
                        self.oam_bug_tertiary_read_corruption(bitwise_glitch_tertiary_read_2);
                    }
                } else {
                    let row = self.accessed_oam_row as isize;
                    let v = bitwise_glitch_read(self.oam16(row), self.oam16(row - 8), self.oam16(row - 4));
                    self.set_oam16(row, v);
                    self.set_oam16(row - 8, v);
                }
                let row = self.accessed_oam_row as usize;
                for i in 0..8 {
                    let v = self.oam_ext(row - 8 + i);
                    self.set_oam_ext(row + i, v);
                }
                if self.accessed_oam_row == 0x80 || (self.model == model::MGB && self.accessed_oam_row == 0x40) {
                    let row = self.accessed_oam_row as usize;
                    self.oam.copy_within(row..row + 8, 0);
                }
            }
        }
    }

    fn is_addr_in_dma_use(&self, addr: u16) -> bool {
        if !self.is_dma_active() || addr >= 0xFE00 || self.hdma_in_progress {
            return false;
        }
        if self.dma_current_dest == 0xFF || self.dma_current_dest == 0x0 {
            return false; // Warm up
        }
        if self.dma_current_src == addr {
            return false; // Shortcut for DMA access flow
        }
        if self.dma_current_src >= 0xE000 && (self.dma_current_src & !0x2000) == addr {
            return false;
        }
        if self.is_cgb() {
            if addr >= 0xC000 {
                return self.bus_for_addr(self.dma_current_src) != Bus::Vram;
            }
            if self.dma_current_src >= 0xE000 {
                return self.bus_for_addr(addr) != Bus::Vram;
            }
        }
        self.bus_for_addr(addr) == self.bus_for_addr(self.dma_current_src)
    }

    // ----------------------------------------------------------------------------------------
    // Reads
    // ----------------------------------------------------------------------------------------

    fn read_rom(&mut self, addr: u16) -> u8 {
        if addr < 0x100 && !self.boot_rom_finished {
            return self.boot_rom[addr as usize];
        }
        if (0x200..0x900).contains(&addr) && self.is_cgb() && !self.boot_rom_finished {
            return self.boot_rom[addr as usize];
        }
        if self.rom_size == 0 {
            return 0xFF;
        }
        let effective_address = (addr as u32 & 0x3FFF).wrapping_add((self.mbc_rom0_bank as u32).wrapping_mul(0x4000));
        self.rom[(effective_address & (self.rom_size - 1)) as usize]
    }

    fn read_mbc_rom(&mut self, addr: u16) -> u8 {
        if self.rom_size == 0 {
            // C indexes a NULL ROM here (undefined behaviour); return open bus value instead.
            return 0xFF;
        }
        let effective_address = (addr as u32 & 0x3FFF).wrapping_add((self.mbc_rom_bank as u32).wrapping_mul(0x4000));
        self.rom[(effective_address & (self.rom_size - 1)) as usize]
    }

    #[inline]
    fn vram_bank_base(&self) -> usize {
        if self.cgb_vram_bank {
            0x2000
        } else {
            0
        }
    }

    fn read_vram(&mut self, mut addr: u16) -> u8 {
        if !self.is_dma_active() {
            /* Prevent syncing from a DMA read. Batching doesn't happen during DMA anyway. */
            self.display_sync();
        }
        // else: C checks `(gb->dma_current_dest & 0xE000) == 0x8000`, which is always false
        // since dma_current_dest is a uint8_t; that branch is dead and omitted.

        if self.vram_read_blocked && !self.in_dma_read {
            return 0xFF;
        }
        if self.display_state == 22 {
            if !self.is_cgb() {
                if addr & 0x1000 != 0 && self.last_tile_data_address & 0x1000 == 0 {
                    addr &= !0x1000; // TODO: verify
                }
            } else if !self.cgb_double_speed {
                if addr & 0x1000 != 0 {
                    if self.model <= model::CGB_C && self.last_tile_data_address & 0x1000 == 0 {
                        return 0;
                    }
                    addr = self.last_tile_index_address;
                } else if self.last_tile_data_address & 0x1000 != 0 {
                    if self.model >= model::CGB_E {
                        let ret = self.cpu_vram_bus;
                        self.cpu_vram_bus = self.vram[(addr as usize & 0x1FFF) + self.vram_bank_base()];
                        return ret;
                    }
                    return self.cpu_vram_bus;
                } else {
                    addr = self.last_tile_data_address;
                }
            }
        }
        self.cpu_vram_bus = self.vram[(addr as usize & 0x1FFF) + self.vram_bank_base()];
        self.cpu_vram_bus
    }

    fn read_mbc7_ram(&mut self, addr: u16) -> u8 {
        if !self.mbc_ram_enable || !self.mbc7.secondary_ram_enable {
            return 0xFF;
        }
        if addr >= 0xB000 {
            return 0xFF;
        }
        match (addr >> 4) & 0xF {
            2 => self.mbc7.x_latch as u8,
            3 => (self.mbc7.x_latch >> 8) as u8,
            4 => self.mbc7.y_latch as u8,
            5 => (self.mbc7.y_latch >> 8) as u8,
            6 => 0,
            8 => {
                self.mbc7.eeprom_do as u8
                    | ((self.mbc7.eeprom_di as u8) << 1)
                    | ((self.mbc7.eeprom_clk as u8) << 6)
                    | ((self.mbc7.eeprom_cs as u8) << 7)
            }
            _ => 0xFF,
        }
    }

    fn read_mbc_ram(&mut self, addr: u16) -> u8 {
        let mbc = self.cartridge_type.mbc_type;
        if mbc == MbcType::Mbc7 {
            return self.read_mbc7_ram(addr);
        }

        if mbc == MbcType::Huc3 {
            match self.huc3.mode {
                0xC => {
                    // RTC read
                    if self.huc3.access_flags == 0x2 {
                        return 1;
                    }
                    return self.huc3.read;
                }
                0xD => return 1, // RTC status
                0xE => return self.effective_ir_input as u8, // IR mode
                0 | 0xA => {}
                _ => {
                    if self.has_cb(cb::LOG) {
                        let msg = format!("Unsupported HuC-3 mode {:x} read: {:04x}\n", self.huc3.mode, addr);
                        self.log(&msg);
                    }
                    return 1;
                }
            }
        }

        if mbc == MbcType::Tpp1 {
            match self.tpp1.mode {
                0 => {
                    return match addr & 3 {
                        0 => self.tpp1.rom_bank as u8,
                        1 => (self.tpp1.rom_bank >> 8) as u8,
                        2 => self.tpp1.ram_bank,
                        _ => self.rumble_strength | self.tpp1_mr4,
                    };
                }
                2 | 3 => {} // Read RAM
                5 => return self.rtc_latched.data[((addr & 3) ^ 3) as usize],
                _ => {
                    self.returned_open_bus = true;
                    return self.data_bus;
                }
            }
        } else if !self.mbc_ram_enable && mbc != MbcType::Camera && mbc != MbcType::Huc1 && mbc != MbcType::Huc3 {
            self.returned_open_bus = true;
            return self.data_bus;
        }

        if mbc == MbcType::Huc1 && self.huc1.ir_mode {
            return 0xC0 | self.effective_ir_input as u8;
        }

        if self.cartridge_type.has_rtc && mbc != MbcType::Huc3 && self.mbc3_rtc_mapped_alias() {
            /* RTC read */
            if self.mbc_ram_bank <= 4 {
                self.rtc_latched.data[0] &= 0x3F;
                self.rtc_latched.data[1] &= 0x3F;
                self.rtc_latched.data[2] &= 0x1F;
                self.rtc_latched.data[4] &= 0xC1;
                return self.rtc_latched.data[self.mbc_ram_bank as usize];
            }
            self.returned_open_bus = true;
            return self.data_bus;
        }

        if self.camera_registers_mapped {
            return self.camera_read_register(addr);
        }

        if self.mbc_ram.is_empty() || self.mbc_ram_size == 0 {
            self.returned_open_bus = true;
            return self.data_bus;
        }

        if mbc == MbcType::Camera {
            /* Forbid reading RAM while the camera is busy. */
            if self.camera_registers[GB_CAMERA_SHOOT_AND_1D_FLAGS] & 1 != 0 {
                return 0;
            }
            if self.mbc_ram_bank == 0 && (0xA100..0xAF00).contains(&addr) {
                return self.camera_read_image(addr - 0xA100);
            }
        }

        let mut effective_bank = self.mbc_ram_bank;
        if mbc == MbcType::Mbc3 && !self.is_mbc30 {
            if self.cartridge_type.has_rtc && effective_bank > 3 {
                return 0xFF;
            }
            effective_bank &= 0x3;
        }
        let idx = ((addr as u32 & 0x1FFF) + effective_bank as u32 * 0x2000) & (self.mbc_ram_size - 1);
        let mut ret = self.mbc_ram[idx as usize];
        if mbc == MbcType::Mbc2 {
            ret |= 0xF0;
        }
        ret
    }

    #[inline]
    fn read_ram(&mut self, addr: u16) -> u8 {
        self.ram[addr as usize & 0x0FFF]
    }

    #[inline]
    fn read_banked_ram(&mut self, addr: u16) -> u8 {
        self.ram[(addr as usize & 0x0FFF) + self.cgb_ram_bank as usize * 0x1000]
    }

    #[inline]
    fn sync_ppu_if_needed(&mut self, register_accessed: u8) {
        match register_accessed as usize {
            io::IF | io::LCDC | io::STAT | io::SCY | io::SCX | io::LY | io::LYC | io::DMA | io::BGP | io::OBP0
            | io::OBP1 | io::WY | io::WX | io::HDMA1 | io::HDMA2 | io::HDMA3 | io::HDMA4 | io::HDMA5 | io::BGPI
            | io::BGPD | io::OBPI | io::OBPD | io::OPRI => self.display_sync(),
            _ => {}
        }
    }

    /// GB_read_oam
    pub(crate) fn read_oam(&mut self, mut addr: u8) -> u8 {
        if addr < 0xA0 {
            return self.oam[addr as usize];
        }
        match self.model {
            model::CGB_E | model::AGB_A | model::GBP_A => (addr & 0xF0) | (addr >> 4),
            model::CGB_D => {
                if addr >= 0xC0 {
                    addr |= 0xF0;
                }
                self.extra_oam[(addr - 0xA0) as usize]
            }
            model::CGB_C | model::CGB_B | model::CGB_A | model::CGB_0 => {
                addr &= !0x18;
                self.extra_oam[(addr - 0xA0) as usize]
            }
            _ => 0, // DMG_B, MGB, SGB*, SGB2*
        }
    }

    fn read_high_memory(&mut self, addr: u16) -> u8 {
        if addr < 0xFE00 {
            return self.read_banked_ram(addr);
        }

        if addr < 0xFF00 {
            self.display_sync();
            if self.oam_write_blocked && !self.is_cgb() {
                if !self.disable_oam_corruption {
                    self.trigger_oam_bug_read(addr);
                }
                return 0xFF;
            }

            if self.is_dma_active() && (self.dma_current_dest != 0 || self.dma_restarting) {
                /* Todo: Does reading from OAM during DMA causes the OAM bug? */
                return 0xFF;
            }

            if self.oam_read_blocked {
                if !self.is_cgb() && !self.disable_oam_corruption {
                    if addr < 0xFEA0 {
                        let a8 = (addr & 0xF8) as isize;
                        let a_fe = (addr & 0xFE) as isize;
                        if self.accessed_oam_row == 0 {
                            let v = bitwise_glitch_read(self.oam16(0), self.oam16(a8), self.oam16(a_fe));
                            self.set_oam16(a8, v);
                            self.set_oam16(0, v);
                            for i in 2..8 {
                                self.oam[i] = self.oam[a8 as usize + i];
                            }
                        } else if self.accessed_oam_row == 0xA0 {
                            let target = ((addr & 7) | 0x98) as isize;
                            let target_w = target & !1;
                            let a = self.oam16(0x9C);
                            let b = self.oam16(target_w);
                            let mut c = self.oam16(a8);
                            match addr & 7 {
                                0 | 1 => {
                                    /* Probably instance specific */
                                    if (self.model & model::FAMILY_MASK) == model::DMG_FAMILY {
                                        self.set_oam16(target_w, (a & b) | (a & c) | (b & c));
                                    } else {
                                        self.set_oam16(target_w, bitwise_glitch_read(a, b, c));
                                    }
                                }
                                2 | 3 => {
                                    /* Probably instance specific */
                                    c = self.oam16(a_fe);
                                    // MGB only: oam[target >> 1] = bitwise_glitch_read(a, b, c);
                                    self.set_oam16(target_w, (a & b) | (a & c) | (b & c));
                                }
                                4 | 5 => {} // No additional corruption
                                _ => {
                                    self.set_oam16(target_w, bitwise_glitch_read(a, b, c));
                                }
                            }
                            for i in 0..8 {
                                self.oam[a8 as usize + i] = self.oam[0x98 + i];
                            }
                        }
                    }
                }
                return 0xFF;
            }

            return self.read_oam(addr as u8);
        }

        if addr < 0xFF80 {
            self.sync_ppu_if_needed(addr as u8);
            let reg = (addr & 0xFF) as usize;
            return match reg {
                io::IF => self.io_registers[io::IF] | 0xE0,
                io::TAC => self.io_registers[io::TAC] | 0xF8,
                io::STAT => self.io_registers[io::STAT] | 0x80,
                io::OPRI => {
                    if !self.is_cgb() {
                        0xFF
                    } else {
                        self.io_registers[io::OPRI] | 0xFE
                    }
                }
                io::PCM12 => {
                    if !self.is_cgb() {
                        return 0xFF;
                    }
                    self.apu_run(true);
                    let v = (if self.apu.is_active[GB_SQUARE_2] { self.apu.samples[GB_SQUARE_2] << 4 } else { 0 })
                        | (if self.apu.is_active[GB_SQUARE_1] { self.apu.samples[GB_SQUARE_1] } else { 0 });
                    v & (if self.model <= model::CGB_C { self.apu.pcm_mask[0] } else { 0xFF })
                }
                io::PCM34 => {
                    if !self.is_cgb() {
                        return 0xFF;
                    }
                    self.apu_run(true);
                    let v = (if self.apu.is_active[GB_NOISE] { self.apu.samples[GB_NOISE] << 4 } else { 0 })
                        | (if self.apu.is_active[GB_WAVE] { self.apu.samples[GB_WAVE] } else { 0 });
                    v & (if self.model <= model::CGB_C { self.apu.pcm_mask[1] } else { 0xFF })
                }
                io::JOYP => {
                    self.joyp_accessed = true;
                    self.timing_sync();
                    if self.joyp_switching_delay != 0 {
                        return (self.io_registers[reg] & !0x30) | (self.joyp_switch_value & 0x30);
                    }
                    self.io_registers[reg]
                }
                io::TMA | io::LCDC | io::SCY | io::SCX | io::LY | io::LYC | io::BGP | io::OBP0 | io::OBP1 | io::WY
                | io::WX | io::SC | io::SB | io::DMA => self.io_registers[reg],
                io::TIMA => {
                    if self.tima_reload_state == GB_TIMA_RELOADING {
                        return 0;
                    }
                    self.io_registers[io::TIMA]
                }
                io::DIV => (self.div_counter >> 8) as u8,
                io::HDMA5 => {
                    if !self.cgb_mode {
                        return 0xFF;
                    }
                    (if self.hdma_on || self.hdma_on_hblank { 0 } else { 0x80 })
                        | (self.hdma_steps_left.wrapping_sub(1) & 0x7F)
                }
                io::SVBK => {
                    if !self.cgb_mode {
                        return 0xFF;
                    }
                    self.io_registers[io::SVBK]
                }
                io::VBK => {
                    if !self.is_cgb() {
                        return 0xFF;
                    }
                    self.cgb_vram_bank as u8 | !0x1
                }
                /* Todo: It seems that a CGB in DMG mode can access BGPI and OBPI, but not BGPD and OBPD? */
                io::BGPI | io::OBPI => {
                    if !self.is_cgb() {
                        return 0xFF;
                    }
                    self.io_registers[reg] | 0x40
                }
                io::BGPD | io::OBPD => {
                    if !self.cgb_mode && self.boot_rom_finished {
                        return 0xFF;
                    }
                    if self.cgb_palettes_blocked {
                        return 0xFF;
                    }
                    let index_reg = reg - 1;
                    let idx = (self.io_registers[index_reg] & 0x3F) as usize;
                    if reg == io::BGPD {
                        self.background_palettes_data[idx]
                    } else {
                        self.object_palettes_data[idx]
                    }
                }
                io::KEY1 => {
                    if !self.cgb_mode {
                        return 0xFF;
                    }
                    (self.io_registers[io::KEY1] & 0x7F) | (if self.cgb_double_speed { 0xFE } else { 0x7E })
                }
                io::BANK => 0xFE | self.boot_rom_finished as u8,
                io::RP => {
                    if !self.cgb_mode {
                        return 0xFF;
                    }
                    /* You will read your own IR LED if it's on. */
                    let mut ret = (self.io_registers[io::RP] & 0xC1) | 0x2E;
                    if self.model != model::CGB_E {
                        ret |= 0x10;
                    }
                    if ((self.io_registers[io::RP] & 0xC0) == 0xC0 && self.effective_ir_input)
                        && self.model <= model::CGB_E
                    {
                        ret &= !2;
                    }
                    ret
                }
                io::PSWX | io::PSWY => {
                    if self.is_cgb() {
                        self.io_registers[reg]
                    } else {
                        0xFF
                    }
                }
                io::PSW => {
                    if self.cgb_mode {
                        self.io_registers[reg]
                    } else {
                        0xFF
                    }
                }
                io::PGB => {
                    if self.is_cgb() {
                        self.io_registers[reg] | 0x8F
                    } else {
                        0xFF
                    }
                }
                _ => {
                    if (io::NR10..=io::WAV_END).contains(&reg) {
                        return self.apu_read(reg as u8);
                    }
                    0xFF
                }
            };
        }

        if addr == 0xFFFF {
            /* Interrupt Mask */
            return self.interrupt_enable;
        }

        /* HRAM */
        self.hram[(addr - 0xFF80) as usize]
    }

    #[inline]
    fn read_map(&mut self, addr: u16) -> u8 {
        match addr >> 12 {
            0x0..=0x3 => self.read_rom(addr),
            0x4..=0x7 => self.read_mbc_rom(addr),
            0x8 | 0x9 => self.read_vram(addr),
            0xA | 0xB => self.read_mbc_ram(addr),
            0xC => self.read_ram(addr),
            0xD => self.read_banked_ram(addr),
            0xE => self.read_ram(addr),
            _ => self.read_high_memory(addr),
        }
    }

    /// GB_read_memory
    pub fn read_memory(&mut self, mut addr: u16) -> u8 {
        if let Some(m) = &self.flat_memory {
            return m[addr as usize];
        }
        if self.is_addr_in_dma_use(addr) {
            if self.is_cgb() && self.bus_for_addr(addr) == Bus::Main && self.dma_current_src >= 0xE000 {
                /* This is cart specific! Everdrive 7X on a CGB-A or 0 behaves differently. */
                return 0xFF;
            }
            if self.is_cgb() && self.bus_for_addr(self.dma_current_src) != Bus::Ram && addr >= 0xC000 {
                // TODO: this should probably affect the DMA dest as well
                addr = (self.dma_current_src.wrapping_sub(1) & 0x1000) | (addr & 0xFFF) | 0xC000;
            } else if self.is_cgb() && self.dma_current_src >= 0xE000 && addr >= 0xC000 {
                // TODO: this should probably affect the DMA dest as well
                addr = (self.dma_current_src.wrapping_sub(1) & 0x1000) | (addr & 0xFFF) | 0xC000;
            } else {
                addr = self.dma_current_src.wrapping_sub(1);
            }
        }
        let mut data = self.read_map(addr);
        if self.has_cb(cb::READ_MEMORY) {
            data = self.cb_read_memory(addr, data);
        }

        /* TODO: this is very naïve due to my lack of a cart that properly handles open-bus scnenarios,
        but should be good enough */
        if self.bus_for_addr(addr) == Bus::Main && addr < 0xFF00 {
            if self.returned_open_bus {
                self.returned_open_bus = false;
            } else {
                self.data_bus = data;
                self.data_bus_decay_countdown = self.data_bus_decay;
            }
        }
        data
    }

    /// GB_safe_read_memory
    pub fn safe_read_memory(&mut self, addr: u16) -> u8 {
        if let Some(m) = &self.flat_memory {
            return m[addr as usize];
        }
        if addr == 0xFF00 + io::JOYP as u16 {
            return self.io_registers[io::JOYP];
        }
        self.disable_oam_corruption = true;
        let mut data = self.read_map(addr);
        self.disable_oam_corruption = false;
        if self.has_cb(cb::READ_MEMORY) {
            data = self.cb_read_memory(addr, data);
        }
        data
    }

    // ----------------------------------------------------------------------------------------
    // Writes
    // ----------------------------------------------------------------------------------------

    fn write_mbc(&mut self, addr: u16, mut value: u8) {
        match self.cartridge_type.mbc_type {
            MbcType::NoMbc => return,
            MbcType::Mbc1 => match addr & 0xF000 {
                0x0000 | 0x1000 => self.mbc_ram_enable = (value & 0xF) == 0xA,
                0x2000 | 0x3000 => self.mbc1.bank_low = value & 0x1F,
                0x4000 | 0x5000 => self.mbc1.bank_high = value & 0x3,
                0x6000 | 0x7000 => self.mbc1.mode = value & 0x1,
                _ => {}
            },
            MbcType::Mbc2 => match addr & 0x4100 {
                0x0000 => self.mbc_ram_enable = (value & 0xF) == 0xA,
                0x0100 => self.mbc2.rom_bank = value & 0xF,
                _ => {}
            },
            MbcType::Mbc3 => match addr & 0xF000 {
                0x0000 | 0x1000 => self.mbc_ram_enable = (value & 0xF) == 0xA,
                0x2000 | 0x3000 => self.mbc3.rom_bank = value,
                0x4000 | 0x5000 => {
                    self.mbc3.ram_bank = value & 0x7;
                    self.mbc3.rtc_mapped = value & 8 != 0;
                }
                0x6000 | 0x7000 => self.rtc_latched = self.rtc_real,
                _ => {}
            },
            MbcType::Mbc5 => match addr & 0xF000 {
                0x0000 | 0x1000 => self.mbc_ram_enable = value == 0x0A,
                0x2000 => self.mbc5.rom_bank_low = value,
                0x3000 => self.mbc5.rom_bank_high = value & 1,
                0x4000 | 0x5000 => {
                    if self.cartridge_type.has_rumble {
                        if (value & 8 != 0) != (self.rumble_strength != 0) {
                            self.rumble_strength = if self.rumble_strength != 0 { 0 } else { 3 };
                        }
                        value &= 7;
                    }
                    self.mbc5.ram_bank = value & 0xF;
                }
                _ => {}
            },
            MbcType::Camera => match addr & 0xF000 {
                0x0000 | 0x1000 => self.mbc_ram_enable = (value & 0xF) == 0xA,
                0x2000 | 0x3000 => self.mbc5.rom_bank_low = value,
                0x4000 | 0x5000 => {
                    self.mbc5.ram_bank = value & 0xF;
                    self.camera_registers_mapped = (value & 0x10) != 0;
                }
                _ => {}
            },
            MbcType::Mbc7 => match addr & 0xF000 {
                0x0000 | 0x1000 => self.mbc_ram_enable = value == 0x0A,
                0x2000 | 0x3000 => self.mbc7.rom_bank = value,
                0x4000 | 0x5000 => self.mbc7.secondary_ram_enable = value == 0x40,
                _ => {}
            },
            MbcType::Mmm01 => match addr & 0xF000 {
                0x0000 | 0x1000 => {
                    self.mbc_ram_enable = (value & 0xF) == 0xA;
                    if !self.mmm01.locked {
                        self.mmm01.ram_bank_mask = (value >> 4) & 0x3;
                        self.mmm01.locked = value & 0x40 != 0;
                    }
                }
                0x2000 | 0x3000 => {
                    if !self.mmm01.locked {
                        self.mmm01.rom_bank_mid = (value >> 5) & 0x3;
                    }
                    let mask = (self.mmm01.rom_bank_mask as u32) << 1;
                    let mut low = self.mmm01.rom_bank_low as u32;
                    low &= mask;
                    low |= !mask & value as u32;
                    self.mmm01.rom_bank_low = (low & 0x1F) as u8;
                }
                0x4000 | 0x5000 => {
                    self.mmm01.ram_bank_low = (value | !self.mmm01.ram_bank_mask) & 0x3;
                    if !self.mmm01.locked {
                        self.mmm01.ram_bank_high = (value >> 2) & 0x3;
                        self.mmm01.rom_bank_high = (value >> 4) & 0x3;
                        self.mmm01.mbc1_mode_disable = value & 0x40 != 0;
                    }
                }
                0x6000 | 0x7000 => {
                    if !self.mmm01.mbc1_mode_disable {
                        self.mmm01.mbc1_mode = (value & 1) != 0;
                    }
                    if !self.mmm01.locked {
                        self.mmm01.rom_bank_mask = (value >> 2) & 0xF;
                        self.mmm01.multiplex_mode = value & 0x40 != 0;
                    }
                }
                _ => {}
            },
            MbcType::Huc1 => match addr & 0xF000 {
                0x0000 | 0x1000 => self.huc1.ir_mode = (value & 0xF) == 0xE,
                0x2000 | 0x3000 => self.huc1.bank_low = value & 0x3F,
                0x4000 | 0x5000 => self.huc1.bank_high = value & 0x7,
                _ => {}
            },
            MbcType::Huc3 => match addr & 0xF000 {
                0x0000 | 0x1000 => {
                    self.huc3.mode = value & 0xF;
                    self.mbc_ram_enable = self.huc3.mode == 0xA;
                }
                0x2000 | 0x3000 => self.huc3.rom_bank = value & 0x7F,
                0x4000 | 0x5000 => self.huc3.ram_bank = value & 0xF,
                _ => {}
            },
            MbcType::Tpp1 => match addr & 3 {
                0 => {
                    self.tpp1.rom_bank &= 0xFF00;
                    self.tpp1.rom_bank |= value as u16;
                }
                1 => {
                    self.tpp1.rom_bank &= 0xFF;
                    self.tpp1.rom_bank |= (value as u16) << 8;
                }
                2 => self.tpp1.ram_bank = value,
                _ => match value {
                    0 | 2 | 3 | 5 => self.tpp1.mode = value,
                    0x10 => self.rtc_latched = self.rtc_real,
                    0x11 => self.rtc_real = self.rtc_latched,
                    0x14 => self.tpp1_mr4 &= !0x8,
                    0x18 => self.tpp1_mr4 &= !0x4,
                    0x19 => self.tpp1_mr4 |= 0x4,
                    0x20..=0x23 => self.rumble_strength = value & 3,
                    _ => {}
                },
            },
        }
        self.update_mbc_mappings();
    }

    fn write_vram(&mut self, addr: u16, value: u8) {
        self.display_sync();
        if self.vram_write_blocked {
            return;
        }
        let i = (addr as usize & 0x1FFF) + self.vram_bank_base();
        self.vram[i] = value;
    }

    fn huc3_write(&mut self, value: u8) -> bool {
        match self.huc3.mode {
            0xB => {
                // RTC Write
                let idx = self.huc3.access_index as u32;
                match value >> 4 {
                    1 => {
                        if idx < 3 {
                            self.huc3.read = ((self.huc3.minutes as u32 >> (idx * 4)) & 0xF) as u8;
                        } else if idx < 7 {
                            self.huc3.read = ((self.huc3.days as u32 >> ((idx - 3) * 4)) & 0xF) as u8;
                        } else {
                            // Attempting to read from unsupported HuC-3 register
                        }
                        self.huc3.access_index = self.huc3.access_index.wrapping_add(1);
                    }
                    2 | 3 => {
                        let v = (value & 0xF) as u32;
                        if idx < 3 {
                            let mut m = self.huc3.minutes as u32;
                            m &= !(0xF << (idx * 4));
                            m |= v << (idx * 4);
                            self.huc3.minutes = m as u16;
                        } else if idx < 7 {
                            let mut d = self.huc3.days as u32;
                            d &= !(0xF << ((idx - 3) * 4));
                            d |= v << ((idx - 3) * 4);
                            self.huc3.days = d as u16;
                        } else if (0x58..=0x5A).contains(&idx) {
                            let mut m = self.huc3.alarm_minutes as u32;
                            m &= !(0xF << ((idx - 0x58) * 4));
                            m |= v << ((idx - 0x58) * 4);
                            self.huc3.alarm_minutes = m as u16;
                        } else if (0x5B..=0x5E).contains(&idx) {
                            let mut d = self.huc3.alarm_days as u32;
                            d &= !(0xF << ((idx - 0x5B) * 4));
                            d |= v << ((idx - 0x5B) * 4);
                            self.huc3.alarm_days = d as u16;
                        } else if idx == 0x5F {
                            self.huc3.alarm_enabled = value & 1 != 0;
                        } else {
                            // Attempting to write to unsupported HuC-3 register
                        }
                        if (value >> 4) == 3 {
                            self.huc3.access_index = self.huc3.access_index.wrapping_add(1);
                        }
                    }
                    4 => {
                        self.huc3.access_index &= 0xF0;
                        self.huc3.access_index |= value & 0xF;
                    }
                    5 => {
                        self.huc3.access_index &= 0x0F;
                        self.huc3.access_index |= (value & 0xF) << 4;
                    }
                    6 => {
                        self.huc3.access_flags = value & 0xF;
                    }
                    _ => {}
                }
                true
            }
            0xD => true, // RTC status
            0xE => {
                // IR mode
                if self.cart_ir != (value & 1 != 0) {
                    self.cart_ir = value & 1 != 0;
                    self.cb_infrared(value & 1 != 0);
                }
                true
            }
            0xC => true,
            _ => false, // includes 0 (Disabled) and 0xA (RAM)
        }
    }

    #[inline]
    fn mbc_ram16(&self, i: usize) -> u16 {
        u16::from_le_bytes([self.mbc_ram[i * 2], self.mbc_ram[i * 2 + 1]])
    }
    #[inline]
    fn set_mbc_ram16(&mut self, i: usize, v: u16) {
        let b = v.to_le_bytes();
        self.mbc_ram[i * 2] = b[0];
        self.mbc_ram[i * 2 + 1] = b[1];
    }

    fn write_mbc7_ram(&mut self, addr: u16, value: u8) {
        if !self.mbc_ram_enable || !self.mbc7.secondary_ram_enable {
            return;
        }
        if addr >= 0xB000 {
            return;
        }
        match (addr >> 4) & 0xF {
            0 => {
                if value == 0x55 {
                    self.mbc7.latch_ready = true;
                    self.mbc7.x_latch = 0x8000;
                    self.mbc7.y_latch = 0x8000;
                }
            }
            1 => {
                if value == 0xAA {
                    self.mbc7.latch_ready = false;
                    self.mbc7.x_latch = (0x81D0 as f64 + 0x70 as f64 * self.accelerometer_x) as i64 as u16;
                    self.mbc7.y_latch = (0x81D0 as f64 + 0x70 as f64 * self.accelerometer_y) as i64 as u16;
                }
            }
            8 => {
                self.mbc7.eeprom_cs = value & 0x80 != 0;
                self.mbc7.eeprom_di = value & 2 != 0;
                if self.mbc7.eeprom_cs {
                    if !self.mbc7.eeprom_clk && (value & 0x40) != 0 {
                        // Clocked
                        self.mbc7.eeprom_do = (self.mbc7.read_bits >> 15) != 0;
                        self.mbc7.read_bits <<= 1;
                        self.mbc7.read_bits |= 1;
                        if self.mbc7.argument_bits_left == 0 {
                            /* Not transferring extra bits for a command*/
                            self.mbc7.eeprom_command = (self.mbc7.eeprom_command << 1) & 0x7FF;
                            self.mbc7.eeprom_command |= self.mbc7.eeprom_di as u16;
                            if self.mbc7.eeprom_command & 0x400 != 0 {
                                // Got full command
                                let word = (self.mbc7.eeprom_command & 0x7F) as usize;
                                match (self.mbc7.eeprom_command >> 6) & 0xF {
                                    0x8..=0xB => {
                                        // READ
                                        self.mbc7.read_bits = self.mbc_ram16(word);
                                        self.mbc7.eeprom_command = 0;
                                    }
                                    0x3 => {
                                        // EWEN (Eeprom Write ENable)
                                        self.mbc7.eeprom_write_enabled = true;
                                        self.mbc7.eeprom_command = 0;
                                    }
                                    0x0 => {
                                        // EWDS (Eeprom Write DiSable)
                                        self.mbc7.eeprom_write_enabled = false;
                                        self.mbc7.eeprom_command = 0;
                                    }
                                    0x4..=0x7 => {
                                        // WRITE
                                        if self.mbc7.eeprom_write_enabled {
                                            self.set_mbc_ram16(word, 0);
                                        }
                                        self.mbc7.argument_bits_left = 16;
                                        // We still need to process this command, don't erase eeprom_command
                                    }
                                    0xC..=0xF => {
                                        // ERASE
                                        if self.mbc7.eeprom_write_enabled {
                                            self.set_mbc_ram16(word, 0xFFFF);
                                            self.mbc7.read_bits = 0x3FFF; // Emulate some time to settle
                                        }
                                        self.mbc7.eeprom_command = 0;
                                    }
                                    0x2 => {
                                        // ERAL (ERase ALl)
                                        if self.mbc7.eeprom_write_enabled {
                                            let n = self.mbc_ram_size as usize;
                                            self.mbc_ram[..n].fill(0xFF);
                                            self.set_mbc_ram16(word, 0xFFFF);
                                            self.mbc7.read_bits = 0xFF; // Emulate some time to settle
                                        }
                                        self.mbc7.eeprom_command = 0;
                                    }
                                    _ => {
                                        // 0x1: WRAL (WRite ALl)
                                        if self.mbc7.eeprom_write_enabled {
                                            let n = self.mbc_ram_size as usize;
                                            self.mbc_ram[..n].fill(0);
                                        }
                                        self.mbc7.argument_bits_left = 16;
                                        // We still need to process this command, don't erase eeprom_command
                                    }
                                }
                            }
                        } else {
                            // We're shifting in extra bits for a WRITE/WRAL command
                            self.mbc7.argument_bits_left -= 1;
                            self.mbc7.eeprom_do = true;
                            if self.mbc7.eeprom_di {
                                let bit: u16 = 1u16 << self.mbc7.argument_bits_left;
                                if self.mbc7.eeprom_command & 0x100 != 0 {
                                    // WRITE
                                    let word = (self.mbc7.eeprom_command & 0x7F) as usize;
                                    let v = self.mbc_ram16(word) | bit;
                                    self.set_mbc_ram16(word, v);
                                } else {
                                    // WRAL
                                    for i in 0..0x7F {
                                        let v = self.mbc_ram16(i) | bit;
                                        self.set_mbc_ram16(i, v);
                                    }
                                }
                            }
                            if self.mbc7.argument_bits_left == 0 {
                                // We're done
                                self.mbc7.eeprom_command = 0;
                                // (eeprom_command was just cleared, so this is always 0x3FFF, as in C)
                                self.mbc7.read_bits = if self.mbc7.eeprom_command & 0x100 != 0 { 0xFF } else { 0x3FFF };
                            }
                        }
                    }
                }
                self.mbc7.eeprom_clk = value & 0x40 != 0;
            }
            _ => {}
        }
    }

    fn write_mbc_ram(&mut self, addr: u16, value: u8) {
        let mbc = self.cartridge_type.mbc_type;
        if mbc == MbcType::Mbc7 {
            self.write_mbc7_ram(addr, value);
            return;
        }

        if mbc == MbcType::Huc3 {
            if self.huc3_write(value) {
                return;
            }
        }

        if self.camera_registers_mapped {
            self.camera_write_register(addr, value);
            return;
        }

        if mbc == MbcType::Tpp1 {
            match self.tpp1.mode {
                3 => {}
                5 => {
                    self.rtc_latched.data[((addr & 3) ^ 3) as usize] = value;
                    return;
                }
                _ => return,
            }
        }

        if !self.mbc_ram_enable && mbc != MbcType::Huc1 {
            return;
        }

        if mbc == MbcType::Huc1 && self.huc1.ir_mode {
            if self.cart_ir != (value & 1 != 0) {
                self.cart_ir = value & 1 != 0;
                self.cb_infrared(value & 1 != 0);
            }
            return;
        }

        if self.cartridge_type.has_rtc && self.mbc3_rtc_mapped_alias() {
            if self.mbc_ram_bank <= 4 {
                if self.mbc_ram_bank == 0 {
                    self.rtc_cycles = 0;
                }
                self.rtc_real.data[self.mbc_ram_bank as usize] = value;
            }
            return;
        }

        if self.mbc_ram.is_empty() || self.mbc_ram_size == 0 {
            return;
        }

        if mbc == MbcType::Camera && (self.camera_registers[GB_CAMERA_SHOOT_AND_1D_FLAGS] & 1) != 0 {
            /* Forbid writing to RAM while the camera is busy. */
            return;
        }

        let mut effective_bank = self.mbc_ram_bank;
        if mbc == MbcType::Mbc3 && !self.is_mbc30 {
            if self.cartridge_type.has_rtc && effective_bank > 3 {
                return;
            }
            effective_bank &= 0x3;
        }

        let idx = ((addr as u32 & 0x1FFF) + effective_bank as u32 * 0x2000) & (self.mbc_ram_size - 1);
        self.mbc_ram[idx as usize] = value;
    }

    #[inline]
    fn write_ram(&mut self, addr: u16, value: u8) {
        self.ram[addr as usize & 0x0FFF] = value;
    }

    #[inline]
    fn write_banked_ram(&mut self, addr: u16, value: u8) {
        self.ram[(addr as usize & 0x0FFF) + self.cgb_ram_bank as usize * 0x1000] = value;
    }

    fn write_oam(&mut self, mut addr: u8, value: u8) {
        if addr < 0xA0 {
            self.oam[addr as usize] = value;
            return;
        }
        match self.model {
            model::CGB_D => {
                if addr >= 0xC0 {
                    addr |= 0xF0;
                }
                self.extra_oam[(addr - 0xA0) as usize] = value;
            }
            model::CGB_C | model::CGB_B | model::CGB_A | model::CGB_0 => {
                addr &= !0x18;
                self.extra_oam[(addr - 0xA0) as usize] = value;
            }
            _ => {}
        }
    }

    fn write_high_memory(&mut self, addr: u16, mut value: u8) {
        if addr < 0xFE00 {
            if self.has_cb(cb::LOG) {
                let msg = format!("Wrote {:02x} to {:04x} (RAM Mirror)\n", value, addr);
                self.log(&msg);
            }
            self.write_banked_ram(addr, value);
            return;
        }

        if addr < 0xFF00 {
            self.display_sync();
            if self.oam_write_blocked {
                self.trigger_oam_bug(addr);
                return;
            }

            if self.is_dma_active() {
                /* Todo: Does writing to OAM during DMA causes the OAM bug? */
                return;
            }

            if self.is_cgb() {
                self.write_oam(addr as u8, value);
                return;
            }

            if addr < 0xFEA0 {
                let a8 = (addr & 0xF8) as usize;
                if self.accessed_oam_row == 0xA0 {
                    for i in 0..8usize {
                        if (i & 6) != (addr as usize & 6) {
                            self.oam[a8 + i] = self.oam[0x98 + i];
                        } else {
                            self.oam[a8 + i] = bitwise_glitch(
                                self.oam[a8 + i] as u16,
                                self.oam[0x9C] as u16,
                                self.oam[0x98 + i] as u16,
                            ) as u8;
                        }
                    }
                }

                self.oam[addr as usize & 0xFF] = value;

                if self.accessed_oam_row == 0 {
                    self.oam[0] = bitwise_glitch(
                        self.oam[0] as u16,
                        self.oam[a8] as u16,
                        self.oam[addr as usize & 0xFE] as u16,
                    ) as u8;
                    self.oam[1] = bitwise_glitch(
                        self.oam[1] as u16,
                        self.oam[a8 + 1] as u16,
                        self.oam[(addr as usize & 0xFE) | 1] as u16,
                    ) as u8;
                    for i in 2..8 {
                        self.oam[i] = self.oam[a8 + i];
                    }
                }
            } else if self.accessed_oam_row == 0 {
                self.oam[addr as usize & 0x7] = value;
            }
            return;
        }

        if addr < 0xFF80 {
            self.sync_ppu_if_needed(addr as u8);
            let reg = (addr & 0xFF) as usize;

            /* Hardware registers */
            match reg {
                io::WX => {
                    self.io_registers[reg] = value;
                    self.update_wx_glitch();
                    // C `break`s here instead of returning, falling through to
                    // `gb->hram[addr - 0xFF80] = value` with addr = 0xFF4B, i.e. hram[-53].  In the C
                    // struct layout (verified with offsetof on the bsnes build flags) that byte is
                    // camera_registers[12]; emulate the out-of-bounds write faithfully.
                    self.camera_registers[12] = value;
                    return;
                }
                io::IF | io::SCX | io::SCY | io::BGP | io::OBP0 | io::OBP1 | io::SB | io::PSWX | io::PSWY | io::PSW
                | io::PGB => {
                    self.io_registers[reg] = value;
                    return;
                }
                io::OPRI => {
                    if (!self.boot_rom_finished || (self.io_registers[io::KEY0] & 8) != 0) && self.is_cgb() {
                        self.io_registers[reg] = value;
                        self.object_priority = if value & 1 != 0 {
                            crate::display::GB_OBJECT_PRIORITY_X
                        } else {
                            crate::display::GB_OBJECT_PRIORITY_INDEX
                        };
                    } else if self.cgb_mode {
                        self.io_registers[reg] = value;
                    }
                    return;
                }
                io::WY => {
                    self.io_registers[reg] = value;
                    self.wy_check_scheduled = true;
                    return;
                }
                io::LYC => {
                    /* TODO: Probably completely wrong in double speed mode */

                    /* TODO: This hack is disgusting */
                    if self.display_state == 29 && self.is_cgb() {
                        self.ly_for_comparison = 153;
                        self.stat_update();
                        self.ly_for_comparison = 0;
                    }

                    self.io_registers[reg] = value;

                    /* These are the states when LY changes, let the display routine call GB_STAT_update for use
                    so it correctly handles T-cycle accurate LYC writes */
                    if !self.is_cgb()
                        || (self.display_state != 35
                            && self.display_state != 26
                            && self.display_state != 15
                            && self.display_state != 16)
                    {
                        /* More hacks to make LYC write conflicts work */
                        if self.display_state == 14 && self.is_cgb() {
                            self.ly_for_comparison = 153;
                            self.stat_update();
                            self.ly_for_comparison = 0xFFFF; // -1
                        } else {
                            self.stat_update();
                        }
                    }
                    return;
                }
                io::TIMA => {
                    if self.tima_reload_state != GB_TIMA_RELOADED {
                        self.io_registers[io::TIMA] = value;
                    }
                    return;
                }
                io::TMA => {
                    self.io_registers[io::TMA] = value;
                    if self.tima_reload_state != GB_TIMA_RUNNING {
                        self.io_registers[io::TIMA] = value;
                    }
                    return;
                }
                io::TAC => {
                    let old = self.io_registers[io::TAC];
                    self.emulate_timer_glitch(old, value);
                    self.io_registers[io::TAC] = value;
                    return;
                }
                io::LCDC => {
                    if (value & GB_LCDC_ENABLE) != 0 && (self.io_registers[io::LCDC] & GB_LCDC_ENABLE) == 0 {
                        // LCD turned on
                        self.cb_lcd_status(true);
                        if !self.lcd_disabled_outside_of_vblank
                            && (self.cycles_since_vblank_callback > 10 * 456 || self.is_sgb())
                        {
                            // Trigger a vblank here so we don't exceed LCDC_PERIOD
                            self.display_vblank(VblankType::Artificial);
                        }

                        self.display_cycles = 0;
                        self.display_state = 0;
                        self.double_speed_alignment = 0;
                        self.cycles_for_line = 0;
                        if self.is_sgb() {
                            self.frame_skip_state = GB_FRAMESKIP_FIRST_FRAME_RENDERED;
                        } else {
                            self.frame_skip_state = GB_FRAMESKIP_LCD_TURNED_ON;
                        }
                        self.timing_sync();
                    } else if (value & GB_LCDC_ENABLE) == 0 && (self.io_registers[io::LCDC] & GB_LCDC_ENABLE) != 0 {
                        /* Sync after turning off LCD */
                        self.cb_lcd_status(false);
                        self.double_speed_alignment = 0;
                        if self.model <= model::CGB_E {
                            /* TODO: Verify this, it's a bit... odd */
                            self.is_odd_frame ^= true;
                        }
                        self.timing_sync();
                        self.lcd_off();
                    }
                    /* Handle disabling objects while already fetching an object */
                    if !self.is_cgb()
                        && (self.io_registers[io::LCDC] & GB_LCDC_OBJ_EN) != 0
                        && (value & GB_LCDC_OBJ_EN) == 0
                    {
                        if self.during_object_fetch {
                            self.cycles_for_line = self.cycles_for_line.wrapping_add((self.display_cycles / 2) as u16);
                            self.display_cycles = 0;
                            self.object_fetch_aborted = true;
                        }
                    }
                    self.io_registers[io::LCDC] = value;
                    self.wy_check_scheduled = true;
                    return;
                }
                io::STAT => {
                    self.io_registers[io::STAT] &= 7;
                    self.io_registers[io::STAT] |= value & !7;
                    self.io_registers[io::STAT] |= 0x80;

                    /* Annoying edge timing case */
                    if self.cgb_double_speed
                        && self.display_state == 8
                        && self.oam_search_index == 0
                        && self.display_cycles == 0
                        && (value & 0x20) != 0
                    {
                        self.mode_for_interrupt = 2;
                        self.stat_update();
                        self.mode_for_interrupt = 0xFF; // -1
                    } else {
                        self.stat_update();
                    }
                    return;
                }
                io::DIV => {
                    self.during_div_write = true;
                    self.set_internal_div_counter(0);
                    self.during_div_write = false;
                    /* Reset the div state machine */
                    self.div_state = 0;
                    self.div_cycles = 0;
                    return;
                }
                io::JOYP => {
                    if self.has_cb(cb::JOYP_WRITE) {
                        self.cb_joyp_write(value);
                        self.update_joyp();
                    } else if (self.io_registers[io::JOYP] & 0x30) != (value & 0x30) {
                        if !self.is_cgb() && !self.is_sgb() {
                            if self.joyp_switching_delay != 0 {
                                self.io_registers[io::JOYP] =
                                    (self.joyp_switch_value & 0xF0) | (self.io_registers[io::JOYP] & 0x0F);
                            }
                            self.joyp_switch_value = value;
                            let mut delay: u8 = 0;
                            match ((self.io_registers[io::JOYP] & 0x30) >> 4) | ((value & 0x30) >> 2) {
                                0x4 => delay = 48,
                                0x6 => delay = if self.model == model::MGB { 56 } else { 48 },
                                0x8 => delay = 24,
                                0x9 => delay = 24,
                                0xC => delay = 48,
                                0xD => delay = 24,
                                0xE => delay = 48,
                                _ => {}
                            }
                            if delay != 0 && self.model == model::MGB {
                                delay -= 16;
                            }
                            self.joyp_switching_delay = self.joyp_switching_delay.max(delay);
                            if self.joyp_switching_delay != 0 {
                                value &= self.io_registers[io::JOYP];
                                self.joypad_is_stable = false;
                            }
                        }
                        // GB_sgb_write(gb, value): no-op (SGB HLE not ported; NO_SFC models return early)
                        self.io_registers[io::JOYP] = (value & 0xF0) | (self.io_registers[io::JOYP] & 0x0F);
                        self.update_joyp();
                    }
                    return;
                }
                io::BANK => {
                    self.boot_rom_finished |= value & 1 != 0;
                    return;
                }
                io::KEY0 => {
                    if self.is_cgb() && !self.boot_rom_finished {
                        self.cgb_mode = (value & 0xC) == 0; /* The real "contents" of this register aren't quite known yet. */
                        self.io_registers[io::KEY0] = value;
                    }
                    return;
                }
                io::DMA => {
                    self.dma_restarting = self.dma_current_dest != 0xA1 && self.dma_current_dest != 0xA0;
                    self.dma_cycles = 0;
                    self.dma_cycles_modulo = 2;
                    self.dma_current_dest = 0xFF;
                    self.dma_current_src = (value as u16) << 8;
                    self.io_registers[io::DMA] = value;
                    self.stat_update();
                    return;
                }
                io::SVBK => {
                    if self.cgb_mode || (self.is_cgb() && !self.boot_rom_finished) {
                        self.cgb_ram_bank = value & 0x7;
                        if self.cgb_ram_bank == 0 {
                            self.cgb_ram_bank += 1;
                        }
                        self.io_registers[io::SVBK] = value | !0x7;
                    }
                    return;
                }
                io::VBK => {
                    if !self.cgb_mode {
                        return;
                    }
                    self.cgb_vram_bank = value & 0x1 != 0;
                    return;
                }
                io::BGPI | io::OBPI => {
                    if !self.is_cgb() {
                        return;
                    }
                    self.io_registers[reg] = value;
                    return;
                }
                io::BGPD | io::OBPD => {
                    if !self.cgb_mode && self.boot_rom_finished {
                        /* Todo: Due to the behavior of a broken Game & Watch Gallery 2 ROM on a real CGB. A proper test ROM
                        is required. */
                        return;
                    }
                    let index_reg = reg - 1;
                    if self.cgb_palettes_blocked {
                        if self.io_registers[index_reg] & 0x80 != 0 {
                            self.io_registers[index_reg] = self.io_registers[index_reg].wrapping_add(1);
                            self.io_registers[index_reg] |= 0x80;
                        }
                        return;
                    }
                    let idx = self.io_registers[index_reg] & 0x3F;
                    if reg == io::BGPD {
                        self.background_palettes_data[idx as usize] = value;
                    } else {
                        self.object_palettes_data[idx as usize] = value;
                    }
                    self.palette_changed(reg == io::BGPD, idx);
                    if self.io_registers[index_reg] & 0x80 != 0 {
                        self.io_registers[index_reg] = self.io_registers[index_reg].wrapping_add(1);
                        self.io_registers[index_reg] |= 0x80;
                    }
                    return;
                }
                io::KEY1 => {
                    if !self.cgb_mode {
                        return;
                    }
                    self.io_registers[io::KEY1] = value;
                    return;
                }
                io::HDMA1 => {
                    if self.cgb_mode {
                        self.hdma_current_src &= 0xF0;
                        self.hdma_current_src |= (value as u16) << 8;
                    }
                    /* Range 0xE*** like 0xF***  and can't overflow (with 0x800 bytes) to anything meaningful */
                    if self.hdma_current_src >= 0xE000 {
                        self.hdma_current_src |= 0xF000;
                    }
                    return;
                }
                io::HDMA2 => {
                    if self.cgb_mode {
                        self.hdma_current_src &= 0xFF00;
                        self.hdma_current_src |= (value & 0xF0) as u16;
                    }
                    return;
                }
                io::HDMA3 => {
                    if self.cgb_mode {
                        self.hdma_current_dest &= 0xF0;
                        self.hdma_current_dest |= (value as u16) << 8;
                    }
                    return;
                }
                io::HDMA4 => {
                    if self.cgb_mode {
                        self.hdma_current_dest &= 0xFF00;
                        self.hdma_current_dest |= (value & 0xF0) as u16;
                    }
                    return;
                }
                io::HDMA5 => {
                    if !self.cgb_mode {
                        return;
                    }
                    self.hdma_steps_left = (value & 0x7F) + 1;
                    if (value & 0x80) == 0 && self.hdma_on_hblank {
                        self.hdma_on_hblank = false;
                        return;
                    }
                    self.hdma_on = (value & 0x80) == 0;
                    self.hdma_on_hblank = (value & 0x80) != 0;
                    if self.hdma_on_hblank && (self.io_registers[io::STAT] & 3) == 0 && self.display_state != 7 {
                        self.hdma_on = true;
                    }
                    return;
                }
                /*  TODO: What happens when starting a transfer during external clock?
                TODO: When a cable is connected, the clock of the other side affects "zombie" serial clocking */
                io::SC => {
                    self.serial_count = 0;
                    if !self.cgb_mode {
                        value |= 2;
                    }
                    if self.serial_master_clock {
                        self.serial_master_edge();
                    }
                    self.io_registers[io::SC] = value | !0x83;
                    self.serial_mask = if self.cgb_mode && (value & 2) != 0 { 4 } else { 0x80 };
                    if (value & 0x80) != 0 && (value & 0x1) != 0 {
                        let bit = self.io_registers[io::SB] & 0x80 != 0;
                        self.cb_serial_bit_start(bit);
                    }
                    return;
                }
                io::RP => {
                    if !self.is_cgb() {
                        return;
                    }
                    if (self.io_registers[io::RP] ^ value) & 1 != 0 {
                        self.cb_infrared(value & 1 != 0);
                    }
                    self.io_registers[io::RP] = value;
                    return;
                }
                _ => {
                    if (io::NR10..=io::WAV_END).contains(&reg) {
                        self.apu_write(reg as u8, value);
                        return;
                    }
                    if self.has_cb(cb::LOG) {
                        let msg = format!("Wrote {:02x} to {:04x} (HW Register)\n", value, addr);
                        self.log(&msg);
                    }
                    return;
                }
            }
        }

        if addr == 0xFFFF {
            self.display_sync();
            /* Interrupt mask */
            self.interrupt_enable = value;
            return;
        }

        /* HRAM */
        self.hram[(addr - 0xFF80) as usize] = value;
    }

    #[inline]
    fn write_map(&mut self, addr: u16, value: u8) {
        match addr >> 12 {
            0x0..=0x7 => self.write_mbc(addr, value),
            0x8 | 0x9 => self.write_vram(addr, value),
            0xA | 0xB => self.write_mbc_ram(addr, value),
            0xC => self.write_ram(addr, value),
            0xD => self.write_banked_ram(addr, value),
            0xE => self.write_ram(addr, value),
            _ => self.write_high_memory(addr, value),
        }
    }

    /// GB_write_memory
    pub fn write_memory(&mut self, mut addr: u16, value: u8) {
        if let Some(m) = &mut self.flat_memory {
            m[addr as usize] = value;
            return;
        }
        if self.bus_for_addr(addr) == Bus::Main && addr < 0xFF00 {
            self.data_bus = value;
            self.data_bus_decay_countdown = self.data_bus_decay;
        }

        if self.has_cb(cb::WRITE_MEMORY) {
            if !self.cb_write_memory(addr, value) {
                return;
            }
        }

        if self.is_addr_in_dma_use(addr) {
            let oam_write = addr >= 0xFE00;
            if self.is_cgb() && self.bus_for_addr(addr) == Bus::Main && self.dma_current_src >= 0xE000 {
                /* This is cart specific! Everdrive 7X on a CGB-A or 0 behaves differently. */
                return;
            }

            if self.is_cgb() && (self.dma_current_src < 0xC000 || self.dma_current_src >= 0xE000) && addr >= 0xC000 {
                // TODO: this should probably affect the DMA dest as well
                addr = (self.dma_current_src.wrapping_sub(1) & 0x1000) | (addr & 0xFFF) | 0xC000;
                self.write_map(addr, value);
                return;
            } else if self.is_cgb() && self.dma_current_src >= 0xE000 && addr >= 0xC000 {
                // TODO: this should probably affect the DMA dest as well
                addr = (self.dma_current_src.wrapping_sub(1) & 0x1000) | (addr & 0xFFF) | 0xC000;
            } else {
                addr = self.dma_current_src.wrapping_sub(1);
            }
            if self.is_cgb() || addr >= 0xA000 {
                let dest = self.dma_current_dest.wrapping_sub(1) as usize;
                if addr < 0xA000 {
                    self.oam[dest] = 0;
                } else if self.model < model::CGB_0 || self.model == model::CGB_B {
                    self.oam[dest] &= value;
                } else if (self.model < model::CGB_C || self.model > model::CGB_E) && !oam_write {
                    self.oam[dest] = value;
                }
                if self.model < model::CGB_E || addr >= 0xA000 {
                    return;
                }
            }
        }
        self.write_map(addr, value);
    }

    // ----------------------------------------------------------------------------------------
    // DMA
    // ----------------------------------------------------------------------------------------

    /// GB_is_dma_active
    #[inline]
    pub(crate) fn is_dma_active(&self) -> bool {
        self.dma_current_dest != 0xA1
    }

    /// GB_dma_run
    pub(crate) fn dma_run(&mut self) {
        if self.dma_current_dest == 0xA1 {
            return;
        }
        if self.halted || self.stopped {
            return;
        }
        let mut cycles: i32 = self.dma_cycles as i32 + self.dma_cycles_modulo as i32;
        self.in_dma_read = true;
        while cycles >= 4 {
            cycles -= 4;
            if self.dma_current_dest >= 0xA0 {
                self.dma_current_dest = self.dma_current_dest.wrapping_add(1);
                if self.display_state == 8 {
                    self.io_registers[io::STAT] |= 2;
                    self.stat_update();
                }
                break;
            }
            if self.hdma_in_progress && (self.hdma_steps_left > 1 || (self.hdma_current_dest & 0xF) != 0xF) {
                self.dma_current_dest = self.dma_current_dest.wrapping_add(1);
            } else if self.dma_current_src < 0xE000 {
                let v = self.read_memory(self.dma_current_src);
                let d = self.dma_current_dest as usize;
                self.dma_current_dest = self.dma_current_dest.wrapping_add(1);
                self.oam[d] = v;
            } else {
                let v = if self.is_cgb() { 0xFF } else { self.read_memory(self.dma_current_src & !0x2000) };
                let d = self.dma_current_dest as usize;
                self.dma_current_dest = self.dma_current_dest.wrapping_add(1);
                self.oam[d] = v;
            }

            /* dma_current_src must be the correct value during GB_read_memory */
            self.dma_current_src = self.dma_current_src.wrapping_add(1);
            self.dma_ppu_vram_conflict = false;
        }
        self.in_dma_read = false;
        self.dma_cycles_modulo = cycles as i8;
        self.dma_cycles = 0;
    }

    /// GB_hdma_run (CGB only; never reached on DMG/SGB models)
    pub(crate) fn hdma_run(&mut self) {
        let cycles: u8 = if self.cgb_double_speed { 4 } else { 2 };
        self.addr_for_hdma_conflict = 0xFFFF;
        let vram_base: usize = if self.cgb_vram_bank { 0x2000 } else { 0 };
        self.hdma_in_progress = true;
        self.advance_cycles(cycles);
        while self.hdma_on {
            let mut byte = self.data_bus;
            self.addr_for_hdma_conflict = 0xFFFF;

            if self.hdma_current_src < 0x8000
                || (self.hdma_current_src & 0xE000) == 0xC000
                || (self.hdma_current_src & 0xE000) == 0xA000
            {
                byte = self.read_memory(self.hdma_current_src);
            }
            if self.is_dma_active() && (self.dma_cycles_modulo == 2 || self.cgb_double_speed) {
                self.write_oam(self.hdma_current_src as u8, byte);
            }
            self.hdma_current_src = self.hdma_current_src.wrapping_add(1);
            self.advance_cycles(cycles);
            if self.addr_for_hdma_conflict == 0xFFFF {
                let addr = (self.hdma_current_dest & 0x1FFF) as usize;
                self.hdma_current_dest = self.hdma_current_dest.wrapping_add(1);
                if vram_base + addr < self.vram.len() {
                    self.vram[vram_base + addr] = byte;
                }
                // TODO: vram_write_blocked might not be the correct timing
                if self.vram_write_blocked && (vram_base ^ 0x2000) + addr < self.vram.len() {
                    self.vram[(vram_base ^ 0x2000) + addr] = byte;
                }
            } else {
                if self.model == model::CGB_E || self.cgb_double_speed {
                    self.addr_for_hdma_conflict &= 0x1FFF;
                    let addr = (self.hdma_current_dest & self.addr_for_hdma_conflict & 0x1FFF) as usize;
                    if vram_base + addr < self.vram.len() {
                        self.vram[vram_base + addr] = byte;
                    }
                    if self.vram_write_blocked && (vram_base ^ 0x2000) + addr < self.vram.len() {
                        self.vram[(vram_base ^ 0x2000) + addr] = byte;
                    }
                }
                self.hdma_current_dest = self.hdma_current_dest.wrapping_add(1);
            }

            if (self.hdma_current_dest & 0xF) == 0 {
                self.hdma_steps_left = self.hdma_steps_left.wrapping_sub(1);
                if self.hdma_steps_left == 0 || self.hdma_current_dest == 0 {
                    self.hdma_on = false;
                    self.hdma_on_hblank = false;
                } else if self.hdma_on_hblank {
                    self.hdma_on = false;
                }
            }
        }
        self.hdma_in_progress = false; // TODO: timing? (affects VRAM reads)
        if !self.cgb_double_speed {
            self.advance_cycles(2);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::gb::*;

    fn make_rom(cart_type: u8, rom_banks: usize, ram_code: u8) -> Vec<u8> {
        let mut rom = vec![0u8; rom_banks * 0x4000];
        for b in 0..rom_banks {
            rom[b * 0x4000] = b as u8;
            rom[b * 0x4000 + 1] = (b >> 8) as u8;
        }
        rom[0x147] = cart_type;
        rom[0x149] = ram_code;
        // Make header differ from the last 32K so MMM01 detection does not trigger
        rom[0x104] = 0xCE;
        rom
    }

    fn gb_with(rom: &[u8]) -> Gameboy {
        let mut gb = Gameboy::new(model::SGB_NO_SFC);
        gb.load_rom(rom);
        gb.boot_rom_finished = true;
        gb
    }

    #[test]
    fn mbc1_banking_and_ram() {
        let mut gb = gb_with(&make_rom(0x03, 64, 3));
        assert_eq!(gb.read_memory(0x4000), 1);
        gb.write_memory(0x2000, 5);
        assert_eq!(gb.read_memory(0x4000), 5);
        gb.write_memory(0x2000, 0);
        assert_eq!(gb.read_memory(0x4000), 1);
        gb.write_memory(0x2000, 0x21); // masked to 5 bits -> 1
        assert_eq!(gb.read_memory(0x4000), 1);
        gb.write_memory(0x2000, 3);
        gb.write_memory(0x4000, 1);
        assert_eq!(gb.read_memory(0x4000), 0x23);
        // RAM disabled -> open bus (last data bus value)
        gb.write_memory(0xA000, 0x42);
        assert_eq!(gb.mbc_ram[0], 0xFF);
        gb.write_memory(0x0000, 0x0A);
        gb.write_memory(0xA000, 0x42);
        assert_eq!(gb.read_memory(0xA000), 0x42);
        // mode 1: RAM bank from bank_high
        gb.write_memory(0x6000, 1);
        gb.write_memory(0xA001, 0x77);
        assert_eq!(gb.mbc_ram[0x2000 + 1], 0x77);
        assert_eq!(gb.read_memory(0x0000), 0x20); // rom0 bank = 1 << 5
        gb.write_memory(0x0000, 0x00);
        gb.data_bus = 0x5A;
        assert_eq!(gb.read_memory(0xA000), 0x5A);
    }

    #[test]
    fn mbc3_banking_and_rtc() {
        let mut gb = gb_with(&make_rom(0x10, 128, 3));
        gb.write_memory(0x2000, 0x7F);
        assert_eq!(gb.read_memory(0x4000), 0x7F);
        gb.write_memory(0x2000, 0);
        assert_eq!(gb.read_memory(0x4000), 1);
        gb.write_memory(0x0000, 0x0A);
        gb.write_memory(0x4000, 2);
        gb.write_memory(0xA123, 0x99);
        assert_eq!(gb.mbc_ram[0x4123], 0x99);
        assert_eq!(gb.read_memory(0xA123), 0x99);
        // RTC register write/latch/read
        gb.write_memory(0x4000, 0x09); // minutes
        gb.write_memory(0xA000, 0x2A);
        assert_eq!(gb.rtc_real.data[1], 0x2A);
        gb.write_memory(0x6000, 0);
        gb.write_memory(0x6000, 1);
        assert_eq!(gb.read_memory(0xA000), 0x2A);
    }

    #[test]
    fn mbc5_banking_and_ram() {
        let mut gb = gb_with(&make_rom(0x1B, 512, 4));
        gb.write_memory(0x2000, 0x34);
        gb.write_memory(0x3000, 1);
        assert_eq!(gb.read_memory(0x4000), 0x34);
        assert_eq!(gb.read_memory(0x4001), 1);
        gb.write_memory(0x2000, 0);
        gb.write_memory(0x3000, 0);
        assert_eq!(gb.read_memory(0x4000), 0); // MBC5 allows bank 0
        gb.write_memory(0x0000, 0x0A);
        gb.write_memory(0x4000, 0x0F);
        gb.write_memory(0xBFFF, 0x12);
        assert_eq!(gb.mbc_ram[0x1FFFF], 0x12);
        gb.write_memory(0x0000, 0x1A); // MBC5 requires exactly 0x0A
        assert!(!gb.mbc_ram_enable);
    }

    #[test]
    fn wram_echo_hram_ie_if() {
        let mut gb = gb_with(&make_rom(0x00, 2, 0));
        gb.write_memory(0xC123, 0xAB);
        assert_eq!(gb.read_memory(0xE123), 0xAB);
        gb.write_memory(0xFD00, 0xCD);
        assert_eq!(gb.read_memory(0xDD00), 0xCD);
        gb.write_memory(0xFF80, 0x11);
        gb.write_memory(0xFFFE, 0x22);
        assert_eq!(gb.read_memory(0xFF80), 0x11);
        assert_eq!(gb.read_memory(0xFFFE), 0x22);
        gb.write_memory(0xFFFF, 0x1F);
        assert_eq!(gb.read_memory(0xFFFF), 0x1F);
        assert_eq!(gb.interrupt_enable, 0x1F);
        gb.write_memory(0xFF0F, 0x05);
        assert_eq!(gb.read_memory(0xFF0F), 0xE5);
        assert_eq!(gb.read_memory(0xFF50), 0xFF);
        assert_eq!(gb.read_memory(0xFF4D), 0xFF); // KEY1 on DMG/SGB
        assert_eq!(gb.read_memory(0xFF07) & 0xF8, 0xF8);
    }

    #[test]
    fn oam_dma_copy() {
        let mut gb = gb_with(&make_rom(0x00, 2, 0));
        for i in 0..0xA0u16 {
            gb.write_memory(0xC000 + i, (i as u8) ^ 0x5A);
        }
        gb.write_memory(0xFF46, 0xC0);
        assert!(gb.is_dma_active());
        for _ in 0..200 {
            gb.advance_cycles(4);
            if !gb.is_dma_active() {
                break;
            }
        }
        assert!(!gb.is_dma_active());
        for i in 0..0xA0usize {
            assert_eq!(gb.oam[i], (i as u8) ^ 0x5A, "oam[{i}]");
        }
    }

    #[test]
    fn flat_memory_hook() {
        let mut gb = gb_with(&make_rom(0x00, 2, 0));
        gb.flat_memory = Some(Box::new([0; 0x10000]));
        gb.write_memory(0x1234, 9);
        assert_eq!(gb.read_memory(0x1234), 9);
        assert_eq!(gb.safe_read_memory(0x1234), 9);
    }
}
