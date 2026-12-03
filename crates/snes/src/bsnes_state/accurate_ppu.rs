//! bsnes-format state layout of the cycle-based PPU (`sfc/ppu/serialization.cpp`); the field
//! encoding lives in `ppu_accurate::Ppu::serialize_bsnes`.

use savestate::bsnes::Stream;

pub(super) const SUPPORTED: bool = true;

/// bsnes `synchronize(ppu.thread)`: run the PPU to the top of `PPU::main`.
/// Returns whether the PPU resumed the CPU (it got ahead of it on the way).
pub(super) fn run_to_save(ppu: &mut ppu_accurate::Ppu) -> bool {
    ppu.run_to_save()
}

/// bsnes `PPU::serialize` for the accurate PPU (display fields, Thread, PPUcounter, ...).
pub(super) fn serialize(ppu: &mut ppu_accurate::Ppu, s: &mut Stream, cpu_frequency: u32) {
    ppu.serialize_bsnes(s, cpu_frequency);
}
