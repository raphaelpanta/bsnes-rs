//! Port of SameBoy `mbc.c`.

use crate::gb::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum MbcType {
    #[default]
    NoMbc,
    Mbc1,
    Mbc2,
    Mbc3,
    Mbc5,
    Mbc7,
    Mmm01,
    Huc1,
    Huc3,
    Tpp1,
    Camera,
}

/// GB_cartridge_t
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Cartridge {
    pub mbc_type: MbcType,
    pub has_ram: bool,
    pub has_battery: bool,
    pub has_rtc: bool,
    pub has_rumble: bool,
}

const fn c(mbc_type: MbcType, has_ram: bool, has_battery: bool, has_rtc: bool, has_rumble: bool) -> Cartridge {
    Cartridge { mbc_type, has_ram, has_battery, has_rtc, has_rumble }
}

const NONE: Cartridge = c(MbcType::NoMbc, false, false, false, false);

pub static CART_DEFS: [Cartridge; 256] = {
    use MbcType::*;
    let mut t = [NONE; 256];
    t[0x00] = c(NoMbc, false, false, false, false);
    t[0x01] = c(Mbc1, false, false, false, false);
    t[0x02] = c(Mbc1, true, false, false, false);
    t[0x03] = c(Mbc1, true, true, false, false);
    t[0x05] = c(Mbc2, true, false, false, false);
    t[0x06] = c(Mbc2, true, true, false, false);
    t[0x08] = c(NoMbc, true, false, false, false);
    t[0x09] = c(NoMbc, true, true, false, false);
    t[0x0B] = c(Mmm01, false, false, false, false);
    t[0x0C] = c(Mmm01, true, false, false, false);
    t[0x0D] = c(Mmm01, true, true, false, false);
    t[0x0F] = c(Mbc3, false, true, true, false);
    t[0x10] = c(Mbc3, true, true, true, false);
    t[0x11] = c(Mbc3, false, false, false, false);
    t[0x12] = c(Mbc3, true, false, false, false);
    t[0x13] = c(Mbc3, true, true, false, false);
    t[0x19] = c(Mbc5, false, false, false, false);
    t[0x1A] = c(Mbc5, true, false, false, false);
    t[0x1B] = c(Mbc5, true, true, false, false);
    t[0x1C] = c(Mbc5, false, false, false, true);
    t[0x1D] = c(Mbc5, true, false, false, true);
    t[0x1E] = c(Mbc5, true, true, false, true);
    t[0x22] = c(Mbc7, true, true, false, false);
    t[0xFC] = c(Camera, true, true, false, false);
    t[0xFD] = c(NoMbc, false, false, false, false); // BANDAI TAMA5 (Todo: Not supported)
    t[0xFE] = c(Huc3, true, true, true, false);
    t[0xFF] = c(Huc1, true, true, false, false);
    t
};

static TPP1_CART: Cartridge = c(MbcType::Tpp1, true, true, true, true);

impl Gameboy {
    /// GB_update_mbc_mappings
    pub(crate) fn update_mbc_mappings(&mut self) {
        match self.cartridge_type.mbc_type {
            MbcType::NoMbc => {}
            MbcType::Mbc1 => match self.mbc1_wiring {
                GB_STANDARD_MBC1_WIRING => {
                    self.mbc_rom_bank = self.mbc1.bank_low as u16 | ((self.mbc1.bank_high as u16) << 5);
                    if self.mbc1.mode == 0 {
                        self.mbc_ram_bank = 0;
                        self.mbc_rom0_bank = 0;
                    } else {
                        self.mbc_ram_bank = self.mbc1.bank_high;
                        self.mbc_rom0_bank = (self.mbc1.bank_high as u16) << 5;
                    }
                    if (self.mbc_rom_bank & 0x1F) == 0 {
                        self.mbc_rom_bank += 1;
                    }
                }
                _ => {
                    self.mbc_rom_bank = (self.mbc1.bank_low as u16 & 0xF) | ((self.mbc1.bank_high as u16) << 4);
                    if self.mbc1.mode == 0 {
                        self.mbc_ram_bank = 0;
                        self.mbc_rom0_bank = 0;
                    } else {
                        self.mbc_rom0_bank = (self.mbc1.bank_high as u16) << 4;
                        self.mbc_ram_bank = 0;
                    }
                    if (self.mbc1.bank_low & 0x1F) == 0 {
                        self.mbc_rom_bank += 1;
                    }
                }
            },
            MbcType::Mbc2 => {
                self.mbc_rom_bank = self.mbc2.rom_bank as u16;
                if (self.mbc_rom_bank & 0xF) == 0 {
                    self.mbc_rom_bank = 1;
                }
            }
            MbcType::Mbc3 => {
                self.mbc_rom_bank = self.mbc3.rom_bank as u16;
                self.mbc_ram_bank = self.mbc3.ram_bank;
                if !self.is_mbc30 {
                    self.mbc_rom_bank &= 0x7F;
                }
                if self.mbc_rom_bank == 0 {
                    self.mbc_rom_bank = 1;
                }
            }
            MbcType::Mbc5 | MbcType::Camera => {
                self.mbc_rom_bank = self.mbc5.rom_bank_low as u16 | ((self.mbc5.rom_bank_high as u16) << 8);
                self.mbc_ram_bank = self.mbc5.ram_bank;
            }
            MbcType::Mbc7 => {
                self.mbc_rom_bank = self.mbc7.rom_bank as u16;
            }
            MbcType::Mmm01 => {
                let m = self.mmm01;
                if m.locked {
                    if m.multiplex_mode {
                        self.mbc_rom0_bank = (m.rom_bank_low as u16 & ((m.rom_bank_mask as u16) << 1))
                            | ((if m.mbc1_mode { 0 } else { m.ram_bank_low as u16 }) << 5)
                            | ((m.rom_bank_high as u16) << 7);
                        self.mbc_rom_bank = m.rom_bank_low as u16
                            | ((m.ram_bank_low as u16) << 5)
                            | ((m.rom_bank_high as u16) << 7);
                        self.mbc_ram_bank = m.rom_bank_mid | (m.ram_bank_high << 2);
                    } else {
                        self.mbc_rom0_bank = (m.rom_bank_low as u16 & ((m.rom_bank_mask as u16) << 1))
                            | ((m.rom_bank_mid as u16) << 5)
                            | ((m.rom_bank_high as u16) << 7);
                        self.mbc_rom_bank = m.rom_bank_low as u16
                            | ((m.rom_bank_mid as u16) << 5)
                            | ((m.rom_bank_high as u16) << 7);
                        self.mbc_ram_bank = m.ram_bank_low | (m.ram_bank_high << 2);
                    }
                    if self.mbc_rom_bank == self.mbc_rom0_bank {
                        self.mbc_rom_bank = self.mbc_rom_bank.wrapping_add(1);
                    }
                } else {
                    self.mbc_rom_bank = 0xFFFF; // -1
                    self.mbc_rom0_bank = 0xFFFE; // -2
                }
            }
            MbcType::Huc1 => {
                self.mbc_rom_bank = self.huc1.bank_low as u16;
                self.mbc_ram_bank = self.huc1.bank_high;
            }
            MbcType::Huc3 => {
                self.mbc_rom_bank = self.huc3.rom_bank as u16;
                self.mbc_ram_bank = self.huc3.ram_bank;
            }
            MbcType::Tpp1 => {
                self.mbc_rom_bank = self.tpp1.rom_bank;
                self.mbc_ram_bank = self.tpp1.ram_bank;
                self.mbc_ram_enable = (self.tpp1.mode == 2) || (self.tpp1.mode == 3);
            }
        }
    }

    /// Zero the `mbc` save-state section.
    pub(crate) fn clear_mbc_section(&mut self) {
        self.mbc_rom_bank = 0;
        self.mbc_rom0_bank = 0;
        self.mbc_ram_bank = 0;
        self.mbc_ram_size = 0;
        self.mbc_ram_enable = false;
        self.mbc1 = Default::default();
        self.mbc2 = Default::default();
        self.mbc3 = Default::default();
        self.mbc5 = Default::default();
        self.mbc7 = Default::default();
        self.mmm01 = Default::default();
        self.huc1 = Default::default();
        self.huc3 = Default::default();
        self.tpp1 = Default::default();
        self.rumble_strength = 0;
        self.cart_ir = false;
        self.camera_registers_mapped = false;
        self.camera_registers = [0; 0x36];
        self.camera_alignment = 0;
        self.camera_countdown = 0;
    }

    /// GB_configure_cart
    pub(crate) fn configure_cart(&mut self) {
        // memset(GB_GET_SECTION(gb, mbc), 0, ...) — note this also clears mbc_ram_size, which is
        // read back below as old_mbc_ram_size (always 0 in C as well).
        self.clear_mbc_section();
        let mut cart_index: Option<usize> = Some(self.rom[0x147] as usize);
        self.cartridge_type = CART_DEFS[self.rom[0x147] as usize];
        let rom_size = self.rom_size as usize;
        if self.cartridge_type.mbc_type == MbcType::Mmm01 {
            let temp: Vec<u8> = self.rom[..0x8000].to_vec();
            self.rom.copy_within(0x8000..rom_size, 0);
            self.rom[rom_size - 0x8000..rom_size].copy_from_slice(&temp);
        } else {
            let idx = self.rom[rom_size - 0x8000 + 0x147] as usize;
            let maybe_mmm01_type = CART_DEFS[idx];
            if self.rom[0x104..0x134] == self.rom[rom_size - 0x8000 + 0x104..rom_size - 0x8000 + 0x134] {
                if maybe_mmm01_type.mbc_type == MbcType::Mmm01 {
                    self.cartridge_type = maybe_mmm01_type;
                    cart_index = Some(idx);
                } else if self.rom[rom_size - 0x8000 + 0x147] == 0x11 {
                    self.log("ROM header reports MBC3, but it appears to be an MMM01 ROM. Assuming cartridge uses MMM01.");
                    self.cartridge_type = CART_DEFS[0xB];
                    cart_index = Some(0xB);
                }
            }
        }

        if self.rom[0x147] == 0xBC && self.rom[0x149] == 0xC1 && self.rom[0x14A] == 0x65 {
            self.cartridge_type = TPP1_CART;
            cart_index = None;
            self.tpp1.rom_bank = 1;
        }

        if self.cartridge_type.mbc_type != MbcType::Mmm01 {
            if self.rom[0x147] == 0 && rom_size > 0x8000 {
                self.log("ROM header reports no MBC, but file size is over 32Kb. Assuming cartridge uses MBC3.\n");
                self.cartridge_type = CART_DEFS[0x11];
                cart_index = Some(0x11);
            } else if self.rom[0x147] != 0 && self.cartridge_type == CART_DEFS[0] {
                let msg = format!("Cartridge type {:02x} is not yet supported.\n", self.rom[0x147]);
                self.log(&msg);
            }
        }

        if !self.cartridge_type.has_ram
            && self.cartridge_type.mbc_type != MbcType::NoMbc
            && self.cartridge_type.mbc_type != MbcType::Tpp1
            && self.rom[0x149] != 0
        {
            self.log("ROM header reports no RAM, but also reports a non-zero RAM size. Assuming cartridge has RAM.\n");
            // gb->cartridge_type++
            if let Some(i) = cart_index {
                self.cartridge_type = CART_DEFS[(i + 1) & 0xFF];
            }
        }

        let old_mbc_ram_size = self.mbc_ram_size;
        self.mbc_ram_size = 0;

        if self.cartridge_type.has_ram {
            if self.cartridge_type.mbc_type == MbcType::Mbc2 {
                self.mbc_ram_size = 0x200;
            } else if self.cartridge_type.mbc_type == MbcType::Mbc7 {
                self.mbc_ram_size = 0x100;
            } else if self.cartridge_type.mbc_type == MbcType::Tpp1 {
                if self.rom[0x152] >= 1 && self.rom[0x152] <= 9 {
                    self.mbc_ram_size = 0x2000 << (self.rom[0x152] - 1);
                }
            } else {
                const RAM_SIZES: [u32; 6] = [0, 0x800, 0x2000, 0x8000, 0x20000, 0x10000];
                let code = if self.cartridge_type.mbc_type == MbcType::Mmm01 {
                    self.rom[rom_size - 0x8000 + 0x149]
                } else {
                    self.rom[0x149]
                } as usize;
                self.mbc_ram_size = if code < RAM_SIZES.len() { RAM_SIZES[code] } else { 0 };
            }

            if self.mbc_ram_size != 0
                && self.mbc_ram_size < 0x2000
                && self.cartridge_type.mbc_type != MbcType::Mbc2
                && self.cartridge_type.mbc_type != MbcType::Mbc7
            {
                self.log("This ROM requests a RAM size smaller than a bank, it may misbehave if this was not done intentionally.\n");
            }

            if !self.mbc_ram.is_empty() && old_mbc_ram_size != self.mbc_ram_size {
                self.mbc_ram = Vec::new();
            }

            if self.mbc_ram_size != 0 && self.mbc_ram.is_empty() {
                /* Todo: Some games assume unintialized MBC RAM is 0xFF. It this true for all cartridge types? */
                self.mbc_ram = vec![0xFF; self.mbc_ram_size as usize];
            }
        }

        /* Attempt to "guess" wiring */
        if self.cartridge_type.mbc_type == MbcType::Mbc1 {
            if rom_size >= 0x44000 && self.rom[0x104..0x134] == self.rom[0x40104..0x40134] {
                self.mbc1_wiring = GB_MBC1M_WIRING;
            }
        }

        /* Detect MBC30 */
        if self.cartridge_type.mbc_type == MbcType::Mbc3 {
            if rom_size > 0x200000 || self.mbc_ram_size > 0x8000 {
                self.is_mbc30 = true;
            }
        }

        self.reset_mbc();
    }

    /// GB_reset_mbc
    pub(crate) fn reset_mbc(&mut self) {
        self.mbc_rom0_bank = 0;
        match self.cartridge_type.mbc_type {
            MbcType::Mmm01 => {
                self.mbc_rom_bank = 0xFFFF;
                self.mbc_rom0_bank = 0xFFFE;
                self.mmm01.ram_bank_mask = 3; // -1 in a 2-bit field
            }
            MbcType::Mbc5 | MbcType::Camera => {
                self.mbc5.rom_bank_low = 1;
                self.mbc_rom_bank = 1;
            }
            MbcType::Mbc7 => {
                self.mbc7.x_latch = 0x8000;
                self.mbc7.y_latch = 0x8000;
                self.mbc7.latch_ready = true;
                self.mbc7.read_bits = 0xFFFF;
                self.mbc7.eeprom_do = true;
            }
            _ => {
                self.mbc_rom_bank = 1;
            }
        }
    }
}
