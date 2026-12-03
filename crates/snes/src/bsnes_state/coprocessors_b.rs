//! bsnes-format state layouts of the DSP-n / Cx4 / ST-0010 (HLE and NEC/Hitachi LLE), ARM DSP,
//! Epson/Sharp RTC, SPC7110, S-DD1, OBC1, BS-X (MCC, BS Memory), Sufami Turbo, DIP and Event
//! chips. A chip whose constant is false isn't verified against C++ bsnes yet; such games use
//! this port's format.
//!
//! Each chip's layout is its crate's `serialize_bsnes` (a port of the chip's `serialize()`).

use crate::system::System;
use savestate::bsnes::Stream;

pub(super) const MCC: bool = true;
/// Verified with the SNES-EVENT board (DIP settings 0, as both frontends report).
pub(super) const DIP: bool = true;
/// Verified with an EVENT-CC92 game pak (timer, time-over and score states).
pub(super) const EVENT: bool = true;
pub(super) const ARMDSP: bool = true;
pub(super) const HITACHIDSP: bool = true;
pub(super) const NECDSP: bool = true;
pub(super) const EPSONRTC: bool = true;
pub(super) const SHARPRTC: bool = true;
pub(super) const SPC7110: bool = true;
pub(super) const SDD1: bool = true;
pub(super) const OBC1: bool = true;
pub(super) const CX4: bool = true;
pub(super) const DSP1: bool = true;
pub(super) const DSP2: bool = true;
pub(super) const DSP4: bool = true;
pub(super) const ST0010: bool = true;
pub(super) const BSMEMORY: bool = true;
pub(super) const SUFAMITURBO: bool = true;

/// bsnes `runToSave` for these chips' threads: each is taken to the top of its `Enter()` loop.
/// The NEC DSP, Hitachi DSP, RTCs and Event run whole loop iterations already; the SPC7110,
/// BS Memory (block erase) and ARM DSP (reset delay) can stop inside one.
pub(super) fn run_to_save(sys: &mut System) {
    let c = &mut sys.cart.chips;
    if let Some(x) = c.spc7110.as_deref_mut() {
        x.run_to_save();
    }
    if let Some(x) = c.bsmemory.as_deref_mut() {
        x.run_to_save();
    }
    if let Some(x) = c.armdsp.as_deref_mut() {
        x.run_to_save();
    }
}

macro_rules! chip {
    ($($name:ident),*) => {$(
        pub(super) fn $name(sys: &mut System, s: &mut Stream) {
            if let Some(c) = sys.cart.chips.$name.as_deref_mut() {
                c.serialize_bsnes(s);
            }
        }
    )*};
}
chip!(mcc, dip, event, armdsp, necdsp, epsonrtc, sharprtc, spc7110, sdd1, obc1, cx4, dsp1, dsp2, dsp4, st0010, bsmemory);

pub(super) fn hitachidsp(sys: &mut System, s: &mut Stream) {
    if let Some(c) = sys.cart.chips.hitachidsp.as_deref_mut() {
        c.serialize_bsnes(s);
    }
}

/// An empty slot (no cartridge inserted) has no RAM: nothing is written, as in bsnes.
pub(super) fn sufamiturbo(sys: &mut System, s: &mut Stream, slot: usize) {
    let c = &mut sys.cart.chips;
    let st = if slot == 0 { c.sufami_a.as_deref_mut() } else { c.sufami_b.as_deref_mut() };
    if let Some(st) = st {
        st.serialize_bsnes(s);
    }
}
