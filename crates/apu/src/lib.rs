//! S-SMP (SPC700) + S-DSP (port of bsnes sfc/smp, sfc/dsp, processor/spc700).
//!
//! Scheduling: the S-CPU is the master. It subtracts `cpu_clocks * smp.frequency()` from
//! `smp.clock` and calls [`Smp::run`], which executes SMP instructions while `clock < 0`.
//! Each SMP bus cycle adds `smp_clocks * cpu_frequency` to `clock` (bsnes `SMP::step`).
//! The DSP is owned by the SMP and run inline (`while dsp.clock < 0 { dsp.main() }`).

pub mod dsp;
pub mod smp;
pub mod spc700;

pub use dsp::Dsp;
pub use smp::Smp;
pub use spc700::{Flags, Registers, Spc700};
