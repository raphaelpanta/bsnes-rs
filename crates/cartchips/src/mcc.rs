//! MCC - Memory Controller Chip inside the BS-X Satellaview base cartridge
//! (port of bsnes sfc/coprocessor/mcc).
//!
//! The MCC drives the BS Memory slot; since that is a separate device in this
//! port, methods that touch it take `bs: &mut BsMemory` (pass an empty
//! `BsMemory` when no cassette is inserted).

use crate::{mem_read, mem_write, mirror, BsMemory, Host};

#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
struct Registers {
    mapping: u8,              // bit  2 (0 = ignore A15; 1 = use A15)
    psram_enable_lo: u8,      // bit  3
    psram_enable_hi: u8,      // bit  4
    psram_mapping: u8,        // bits 5-6
    rom_enable_lo: u8,        // bit  7
    rom_enable_hi: u8,        // bit  8
    ex_enable_lo: u8,         // bit  9
    ex_enable_hi: u8,         // bit 10
    ex_mapping: u8,           // bit 11
    internally_writable: u8,  // bit 12
    externally_writable: u8,  // bit 13
}

#[derive(savestate::Serializable, Clone, Default)]
pub struct Mcc {
    #[savestate(skip)]
    pub rom: Vec<u8>,
    /// 512KB PSRAM (content=Download; saved by bsnes)
    pub psram: Vec<u8>,

    irq_flag: u8,
    irq_enable: u8,
    r: Registers,
    w: Registers,
}

impl Mcc {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn unload(&mut self) {
        self.rom.clear();
        self.psram.clear();
    }

    pub fn power(&mut self, bs: &mut BsMemory) {
        self.irq_flag = 0;
        self.irq_enable = 0;
        self.w.mapping = 1;
        self.w.psram_enable_lo = 1;
        self.w.psram_enable_hi = 0;
        self.w.psram_mapping = 3;
        self.w.rom_enable_lo = 1;
        self.w.rom_enable_hi = 1;
        self.w.ex_enable_lo = 1;
        self.w.ex_enable_hi = 0;
        self.w.ex_mapping = 1;
        self.w.internally_writable = 0;
        self.w.externally_writable = 0;
        self.commit(bs);
    }

    pub fn commit(&mut self, bs: &mut BsMemory) {
        self.r = self.w;
        bs.set_writable(self.r.externally_writable != 0);
    }

    /// `MCC::read` ($00-0f:5000-5fff)
    pub fn read<H: Host + ?Sized>(&mut self, _host: &mut H, address: u32, data: u8) -> u8 {
        if (address & 0xf0f000) == 0x005000 {
            let r = &self.r;
            return match address >> 16 & 15 {
                0 => self.irq_flag << 7,
                1 => self.irq_enable << 7,
                2 => r.mapping << 7,
                3 => r.psram_enable_lo << 7,
                4 => r.psram_enable_hi << 7,
                5 => (r.psram_mapping & 1) << 7,
                6 => (r.psram_mapping >> 1 & 1) << 7,
                7 => r.rom_enable_lo << 7,
                8 => r.rom_enable_hi << 7,
                9 => r.ex_enable_lo << 7,
                10 => r.ex_enable_hi << 7,
                11 => r.ex_mapping << 7,
                12 => r.internally_writable << 7,
                13 => r.externally_writable << 7,
                _ => 0,
            };
        }
        data
    }

    /// `MCC::write` ($00-0f:5000-5fff)
    pub fn write<H: Host + ?Sized>(&mut self, _host: &mut H, bs: &mut BsMemory, address: u32, data: u8) {
        if (address & 0xf0f000) == 0x005000 {
            let b = data >> 7;
            match address >> 16 & 15 {
                1 => self.irq_enable = b,
                2 => self.w.mapping = b,
                3 => self.w.psram_enable_lo = b,
                4 => self.w.psram_enable_hi = b,
                5 => self.w.psram_mapping = (self.w.psram_mapping & 2) | b,
                6 => self.w.psram_mapping = (self.w.psram_mapping & 1) | b << 1,
                7 => self.w.rom_enable_lo = b,
                8 => self.w.rom_enable_hi = b,
                9 => self.w.ex_enable_lo = b,
                10 => self.w.ex_enable_hi = b,
                11 => self.w.ex_mapping = b,
                12 => self.w.internally_writable = b,
                13 => self.w.externally_writable = b,
                14 => {
                    if b != 0 {
                        self.commit(bs)
                    }
                }
                _ => {}
            }
        }
    }

    /// `MCC::mcuRead`
    pub fn mcu_read<H: Host + ?Sized>(&mut self, host: &mut H, bs: &mut BsMemory, address: u32, data: u8) -> u8 {
        self.mcu_access(host, bs, false, address, data)
    }

    /// `MCC::mcuWrite`
    pub fn mcu_write<H: Host + ?Sized>(&mut self, host: &mut H, bs: &mut BsMemory, address: u32, data: u8) {
        self.mcu_access(host, bs, true, address, data);
    }

    /// `MCC::mcuAccess` (mode: false = read, true = write)
    pub fn mcu_access<H: Host + ?Sized>(
        &mut self,
        host: &mut H,
        bs: &mut BsMemory,
        mode: bool,
        address: u32,
        data: u8,
    ) -> u8 {
        let r = self.r;

        // [[ROM]]
        if r.rom_enable_lo != 0 && (address & 0xc08000) == 0x008000 {
            return self.rom_access(mode, (address & 0x3f0000) >> 1 | (address & 0x7fff), data);
        }
        if r.rom_enable_hi != 0 && (address & 0xc08000) == 0x808000 {
            return self.rom_access(mode, (address & 0x3f0000) >> 1 | (address & 0x7fff), data);
        }

        // [[PSRAM]]
        let pm = r.psram_mapping;
        if r.psram_enable_lo != 0 && r.mapping == 0 {
            if ((address & 0xf08000) == 0x008000 && pm == 0)
                || ((address & 0xf08000) == 0x208000 && pm == 1)
                || ((address & 0xf00000) == 0x400000 && pm == 2)
                || ((address & 0xf00000) == 0x600000 && pm == 3)
            {
                return self.psram_access(mode, (address & 0x0f0000) >> 1 | (address & 0x7fff), data);
            }
            if (address & 0xf08000) == 0x700000 {
                return self.psram_access(mode, (address & 0x0f0000) >> 1 | (address & 0x7fff), data);
            }
        }

        if r.psram_enable_hi != 0 && r.mapping == 0 {
            if ((address & 0xf08000) == 0x808000 && pm == 0)
                || ((address & 0xf08000) == 0xa08000 && pm == 1)
                || ((address & 0xf00000) == 0xc00000 && pm == 2)
                || ((address & 0xf00000) == 0xe00000 && pm == 3)
            {
                return self.psram_access(mode, (address & 0x0f0000) >> 1 | (address & 0x7fff), data);
            }
            if (address & 0xf08000) == 0xf00000 {
                return self.psram_access(mode, (address & 0x0f0000) >> 1 | (address & 0x7fff), data);
            }
        }

        if r.psram_enable_lo != 0 && r.mapping == 1 {
            if ((address & 0xf88000) == 0x008000 && pm == 0)
                || ((address & 0xf88000) == 0x108000 && pm == 1)
                || ((address & 0xf88000) == 0x208000 && pm == 2)
                || ((address & 0xf88000) == 0x308000 && pm == 3)
                || ((address & 0xf80000) == 0x400000 && pm == 0)
                || ((address & 0xf80000) == 0x500000 && pm == 1)
                || ((address & 0xf80000) == 0x600000 && pm == 2)
                || ((address & 0xf80000) == 0x700000 && pm == 3)
            {
                return self.psram_access(mode, address & 0x07ffff, data);
            }
            if (address & 0xe0e000) == 0x206000 {
                return self.psram_access(mode, (address & 0x3f0000) >> 3 | (address & 0x1fff), data);
            }
        }

        if r.psram_enable_hi != 0 && r.mapping == 1 {
            if ((address & 0xf88000) == 0x808000 && pm == 0)
                || ((address & 0xf88000) == 0x908000 && pm == 1)
                || ((address & 0xf88000) == 0xa08000 && pm == 2)
                || ((address & 0xf88000) == 0xb08000 && pm == 3)
                || ((address & 0xf80000) == 0xc00000 && pm == 0)
                || ((address & 0xf80000) == 0xd00000 && pm == 1)
                || ((address & 0xf80000) == 0xe00000 && pm == 2)
                || ((address & 0xf80000) == 0xf00000 && pm == 3)
            {
                return self.psram_access(mode, address & 0x07ffff, data);
            }
            if (address & 0xe0e000) == 0xa06000 {
                return self.psram_access(mode, (address & 0x3f0000) >> 3 | (address & 0x1fff), data);
            }
        }

        // [[EXMEMORY]]
        let em = r.ex_mapping;
        if r.ex_enable_lo != 0 && r.mapping == 0 {
            if ((address & 0xe08000) == 0x008000 && em == 0) || ((address & 0xe00000) == 0x400000 && em == 1) {
                return self.ex_access(mode, (address & 0x1f0000) >> 1 | (address & 0x7fff), data);
            }
        }

        if r.ex_enable_lo != 0 && r.mapping == 1 {
            if ((address & 0xf08000) == 0x008000 && em == 0)
                || ((address & 0xf08000) == 0x208000 && em == 1)
                || ((address & 0xf00000) == 0x400000 && em == 0)
                || ((address & 0xf00000) == 0x600000 && em == 1)
            {
                return self.ex_access(mode, address & 0x0fffff, data);
            }
        }

        if r.ex_enable_hi != 0 && r.mapping == 0 {
            if ((address & 0xe08000) == 0x808000 && em == 0) || ((address & 0xe00000) == 0xc00000 && em == 1) {
                return self.ex_access(mode, (address & 0x1f0000) >> 1 | (address & 0x7fff), data);
            }
        }

        if r.ex_enable_hi != 0 && r.mapping == 1 {
            if ((address & 0xf08000) == 0x808000 && em == 0)
                || ((address & 0xf08000) == 0xa08000 && em == 1)
                || ((address & 0xf00000) == 0xc00000 && em == 0)
                || ((address & 0xf00000) == 0xe00000 && em == 1)
            {
                return self.ex_access(mode, address & 0x0fffff, data);
            }
        }

        // [[BSMEMORY]]
        if bs.size() != 0 && r.mapping == 0 {
            if (address & 0x408000) == 0x008000 || (address & 0x400000) == 0x400000 {
                return self.bs_access(host, bs, mode, (address & 0x3f0000) >> 1 | (address & 0x7fff), data);
            }
        }

        if bs.size() != 0 && r.mapping == 1 {
            if (address & 0x408000) == 0x008000 || (address & 0x400000) == 0x400000 {
                return self.bs_access(host, bs, mode, address & 0x3fffff, data);
            }
        }

        data
    }

    fn rom_access(&mut self, mode: bool, address: u32, data: u8) -> u8 {
        let address = mirror(address, self.rom.len() as u32);
        if !mode {
            return mem_read(&self.rom, address);
        }
        data
    }

    fn psram_access(&mut self, mode: bool, address: u32, data: u8) -> u8 {
        let address = mirror(address, self.psram.len() as u32);
        if !mode {
            return mem_read(&self.psram, address);
        }
        mem_write(&mut self.psram, address, data);
        data
    }

    fn ex_access(&mut self, _mode: bool, _address: u32, data: u8) -> u8 {
        // not physically present on BSC-1A5B9P-01
        data
    }

    fn bs_access<H: Host + ?Sized>(&mut self, host: &mut H, bs: &mut BsMemory, mode: bool, address: u32, data: u8) -> u8 {
        let address = mirror(address, bs.size());
        if !mode {
            return bs.read(host, address, data);
        }
        if self.r.internally_writable == 0 {
            return data;
        }
        bs.write(host, address, data);
        data
    }
}

impl Registers {
    fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        for v in [
            &mut self.mapping, &mut self.psram_enable_lo, &mut self.psram_enable_hi, &mut self.psram_mapping,
            &mut self.rom_enable_lo, &mut self.rom_enable_hi, &mut self.ex_enable_lo, &mut self.ex_enable_hi,
            &mut self.ex_mapping, &mut self.internally_writable, &mut self.externally_writable,
        ] {
            s.u8(v);
        }
    }
}

impl Mcc {
    /// bsnes `MCC::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.bytes(&mut self.psram);
        s.u8(&mut self.irq_flag);
        s.u8(&mut self.irq_enable);
        self.r.serialize_bsnes(s);
        self.w.serialize_bsnes(s);
    }
}
