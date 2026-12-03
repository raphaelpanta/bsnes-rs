//! Sufami Turbo cartridge (port of bsnes sfc/slot/sufamiturbo).
//! The host maps `rom` / `ram` directly per the slot's `rom/map` and `ram/map`
//! nodes; there is no logic beyond memory.

#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct SufamiTurbo {
    #[savestate(skip)]
    pub rom: Vec<u8>,
    /// battery-backed save RAM
    pub ram: Vec<u8>,
}

impl SufamiTurbo {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn unload(&mut self) {
        self.rom.clear();
        self.ram.clear();
    }

    pub fn power(&mut self) {}
}

impl SufamiTurbo {
    /// bsnes `SufamiTurboCartridge::serialize`
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.bytes(&mut self.ram);
    }
}
