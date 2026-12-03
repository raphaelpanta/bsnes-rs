//! OBC1 (port of bsnes sfc/coprocessor/obc1).

use crate::{mem_read, mem_write, Host};

#[derive(savestate::Serializable, Clone, Default)]
pub struct Obc1 {
    /// 8KB save RAM
    pub ram: Vec<u8>,
    address: u16,
    baseptr: u16,
    shift: u16,
}

impl Obc1 {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn unload(&mut self) {
        self.ram.clear();
    }

    /// Call after `ram` has been loaded.
    pub fn power(&mut self) {
        self.baseptr = if self.ram_read(0x1ff5) & 1 != 0 { 0x1800 } else { 0x1c00 };
        self.address = (self.ram_read(0x1ff6) & 0x7f) as u16;
        self.shift = ((self.ram_read(0x1ff6) & 3) << 1) as u16;
    }

    fn ram_read(&self, addr: u32) -> u8 {
        mem_read(&self.ram, addr & 0x1fff)
    }

    fn ram_write(&mut self, addr: u32, data: u8) {
        mem_write(&mut self.ram, addr & 0x1fff, data);
    }

    fn slot(&self, n: u32) -> u32 {
        self.baseptr as u32 + ((self.address as u32) << 2) + n
    }

    fn attr(&self) -> u32 {
        self.baseptr as u32 + ((self.address as u32) >> 2) + 0x200
    }

    /// `OBC1::read`
    pub fn read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, _data: u8) -> u8 {
        let addr = addr & 0x1fff;
        match addr {
            0x1ff0..=0x1ff3 => self.ram_read(self.slot(addr - 0x1ff0)),
            0x1ff4 => self.ram_read(self.attr()),
            _ => self.ram_read(addr),
        }
    }

    /// `OBC1::write`
    pub fn write<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) {
        let addr = addr & 0x1fff;
        match addr {
            0x1ff0..=0x1ff3 => {
                let a = self.slot(addr - 0x1ff0);
                self.ram_write(a, data);
            }
            0x1ff4 => {
                let a = self.attr();
                let mut temp = self.ram_read(a) as u32;
                temp = (temp & !(3 << self.shift)) | (((data & 3) as u32) << self.shift);
                self.ram_write(a, temp as u8);
            }
            0x1ff5 => {
                self.baseptr = if data & 1 != 0 { 0x1800 } else { 0x1c00 };
                self.ram_write(addr, data);
            }
            0x1ff6 => {
                self.address = (data & 0x7f) as u16;
                self.shift = ((data & 3) << 1) as u16;
                self.ram_write(addr, data);
            }
            _ => self.ram_write(addr, data),
        }
    }
}

impl Obc1 {
    /// bsnes `OBC1::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.bytes(&mut self.ram);
        s.u16(&mut self.address);
        s.u16(&mut self.baseptr);
        s.u16(&mut self.shift);
    }
}
