//! DIP switches (Nintendo Super System), port of bsnes sfc/coprocessor/dip.

use crate::Host;

#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
pub struct Dip {
    /// `platform->dipSettings(node)`: set by the host at load.
    pub value: u8,
}

impl Dip {
    pub fn new(value: u8) -> Self {
        Self { value }
    }

    pub fn power(&mut self) {}

    /// `DIP::read`
    pub fn read<H: Host + ?Sized>(&mut self, _host: &mut H, _addr: u32, _data: u8) -> u8 {
        self.value
    }

    /// `DIP::write` (no-op)
    pub fn write<H: Host + ?Sized>(&mut self, _host: &mut H, _addr: u32, _data: u8) {}
}

impl Dip {
    /// bsnes `DIP::serialize`
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.u8(&mut self.value);
    }
}
