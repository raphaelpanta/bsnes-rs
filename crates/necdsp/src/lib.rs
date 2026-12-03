//! NEC uPD7725/uPD96050 DSP coprocessor (LLE) and the DSP-1/2/4 and ST010 HLE fallbacks.
//!
//! Port of bsnes `processor/upd96050`, `sfc/coprocessor/necdsp`, `dsp1`, `dsp2`, `dsp4`
//! and `st0010`.
//!
//! # Address decoding
//! All `read`/`write` methods take the *bus-reduced* address exactly as bsnes passes it
//! (after `Bus::reduce(address, mask)` from the board `map` node). For the DR/SR ports
//! (NecDsp::read/write, Dsp1/Dsp2/Dsp4::read/write), bit 0 of that reduced address
//! selects SR (1) or DR (0); e.g. `map address=30-3f,b0-bf:8000-ffff mask=0x3fff`
//! squeezes out bits 0-13 so CPU address bit 14 becomes bit 0, while
//! `00-1f,80-9f:6000-7fff mask=0xfff` makes CPU bit 12 the select bit.
//! `NecDsp::read_ram/write_ram` and `St0010::read/write` use the low 12 bits.
//!
//! # Scheduling
//! [`NecDsp`] is driven by the host: `necdsp.clock -= cpu_clocks * necdsp.frequency()`,
//! then `necdsp.run()` executes instructions while `clock < 0`; each instruction adds
//! `cpu_frequency` (given to `power`). Every DR/SR/RAM access calls `run()` first
//! (bsnes `cpu.synchronizeCoprocessors()`). HLE chips compute on access.

mod tables;

pub mod dsp1;
pub mod dsp2;
pub mod dsp4;
pub mod necdsp;
pub mod st0010;
pub mod upd96050;

pub use dsp1::Dsp1;
pub use dsp2::Dsp2;
pub use dsp4::Dsp4;
pub use necdsp::NecDsp;
pub use st0010::St0010;
pub use upd96050::{Flag, Revision, Status, Upd96050};
