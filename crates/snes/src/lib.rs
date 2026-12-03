//! bsnes Super Famicom emulation core, ported to Rust.
//!
//! Crate layout mirrors bsnes `sfc/`:
//! - `system`: the System (scheduler, bus dispatch, power, frame loop)
//! - `cpu`: S-CPU glue (timing, DMA/HDMA, IRQ/NMI, I/O) around the `wdc65816` core
//! - `cartridge`: board loading (BML boards database, heuristics)
//! - `controller`: controller port devices
//! - `coprocessor`: cartridge chips
//! The S-SMP/S-DSP live in the `apu` crate and the S-PPU in the `ppu` crate.

pub mod bml;
pub mod bsnes_state;
pub mod bus;
pub mod cartridge;
pub mod cheat;
pub mod controller;
pub mod coprocessor;
pub mod cpu;
pub mod firmware;
pub mod handler;
pub mod heuristics;
pub mod patch;
pub mod platform;
pub mod random;
pub mod serialization;
pub mod system;
pub mod video;

pub use cartridge::Region;
pub use controller::{DeviceId, InputState};
pub use platform::{GameSlot, Platform, RomPlatform};
pub use system::{Configuration, System};
pub use ppu;
pub use apu;
