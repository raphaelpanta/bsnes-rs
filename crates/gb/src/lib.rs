// A Rust translation of the SameBoy Game Boy core (https://sameboy.github.io), version 1.0.2
// as bundled with bsnes. SameBoy is Copyright (c) 2015-2025 Lior Halphon and is licensed
// under the Expat (MIT) License; this crate keeps that licence. See LICENSE in this crate.

//! gb — Rust port of the SameBoy Game Boy core, restricted to what bsnes builds and uses
//! for the Super Game Boy (ICD2) path.
//!
//! bsnes compiles SameBoy with `-DGB_INTERNAL -DGB_DISABLE_DEBUGGER -DGB_DISABLE_CHEATS
//! -DNDEBUG` and links apu, camera, rumble, display, gb, joypad, mbc, memory, printer,
//! random, rewind, save_state, sgb, sm83_cpu and timing.  The ICD only ever instantiates
//! `GB_MODEL_SGB_NO_SFC` / `GB_MODEL_SGB2_NO_SFC`, for which `gb->sgb` is always NULL
//! (no SGB HLE), the printer/workboy are never connected and rewind is never enabled.
//! See the crate README section in `gb.rs` for the exact list of deviations.

#![allow(clippy::too_many_arguments)]
#![allow(clippy::collapsible_if)]
#![allow(clippy::collapsible_else_if)]
#![allow(clippy::needless_return)]

pub mod apu;
pub mod camera;
pub mod display;
pub mod gb;
pub mod joypad;
pub mod mbc;
pub mod memory;
pub mod random;
pub mod rumble;
pub mod sameboy_state;
pub mod save_state;
pub mod sm83_cpu;
pub mod timing;

pub use apu::{HighpassMode, Sample};
pub use display::VblankType;
pub use gb::*;
pub use joypad::Key;
