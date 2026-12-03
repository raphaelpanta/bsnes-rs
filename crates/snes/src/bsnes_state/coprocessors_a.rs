//! bsnes-format state layouts of the SA-1, SuperFX, MSU-1 and Super Game Boy (ICD + SameBoy).
//! A chip whose constant is false isn't implemented yet; such games use this port's format.

use crate::system::System;
use savestate::bsnes::Stream;

pub(super) const SA1: bool = true;
pub(super) const SUPERFX: bool = true;
pub(super) const MSU1: bool = true;
pub(super) const ICD: bool = true;

/// bsnes `runToSave` (`synchronize(thread)` for each coprocessor): each thread continues where
/// it yielded up to the top of its main loop. The SuperFX and SA-1 stop mid-`main()` where
/// bsnes's threads yield (their `Yield` records), so a stopped one is resumed here; the MSU-1
/// (one `step(1)` per sample) never stops inside a main.
///
/// When the SA-1's or SuperFX's step leaves it ahead of the S-CPU, bsnes's `synchronizeCPU()`
/// resumes the S-CPU from its synchronization point: it runs one `main()` (desynchronizing the
/// scheduler), leaves, and `runToSave` enters it for more `main()`s until one ends
/// synchronized; the coprocessor is saved stopped there.
pub(super) fn run_to_save(sys: &mut System) {
    if let Some(fx) = sys.cart.chips.superfx.as_deref_mut() {
        //the GSU resumes its stopped main(); if it gets ahead of the CPU again, its step()
        //resumes the CPU and the state is saved with the main() stopped there
        if fx.stopped_in_main() {
            let mut host = crate::coprocessor::superfx_host(&mut sys.cpu);
            if fx.resume_main(&mut host) {
                sys.resume_cpu_while_synchronizing();
            }
        }
    }
    let resumes_cpu = match sys.cart.chips.sa1.as_deref_mut() {
        Some(sa1) => {
            let mut host = crate::coprocessor::sa1_host(&mut sys.cpu);
            sa1.run_to_save(&mut host)
        }
        None => false,
    };
    if resumes_cpu {
        sys.resume_cpu_while_synchronizing();
    }
}

pub(super) fn sa1(sys: &mut System, s: &mut Stream) {
    sys.cart.chips.sa1.as_deref_mut().expect("SA-1").serialize_bsnes(s);
}
pub(super) fn superfx(sys: &mut System, s: &mut Stream) {
    sys.cart.chips.superfx.as_deref_mut().expect("SuperFX").serialize_bsnes(s);
}
pub(super) fn msu1(sys: &mut System, s: &mut Stream) {
    sys.cart.chips.msu1.as_deref_mut().expect("MSU-1").serialize_bsnes(s);
    if s.loading() {
        //dataOpen(), audioOpen() at the restored offsets
        sys.misc_unserialized();
    }
}
pub(super) fn icd(sys: &mut System, s: &mut Stream) {
    sys.cart.chips.icd.as_deref_mut().expect("ICD").serialize_bsnes(s);
}
