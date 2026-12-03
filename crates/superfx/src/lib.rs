//! superfx — port of bsnes `processor/gsu` (GSU core) and
//! `sfc/coprocessor/superfx` (SuperFX glue).
//!
//! Scheduling: the S-CPU is master. The host decrements `SuperFx::clock` by
//! `cpu_clocks * frequency()` and calls `run()`, which executes `main()`
//! iterations while `clock < 0`; every GSU `step(n)` adds `n * cpu_frequency`.

pub mod gsu;
pub mod superfx;

pub use gsu::{Cfgr, Gsu, GsuState, PixelCache, Por, Reg, Registers, Scmr, Sfr};
pub use superfx::{SuperFx, SuperFxCore, SuperFxHost};
