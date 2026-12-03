//! Port of SameBoy `random.c`.  The C version uses a process-global seed; here it is
//! thread-local (identical semantics for single-threaded use).

use std::cell::Cell;

thread_local! {
    static SEED: Cell<u64> = Cell::new(init_seed());
    static ENABLED: Cell<bool> = const { Cell::new(true) };
}

fn step(seed: u64) -> u64 {
    seed.wrapping_mul(0x27BB2EE687B0B0FD).wrapping_add(0xB504F32D)
}

fn init_seed() -> u64 {
    let mut seed = crate::timing::time_now();
    for _ in 0..64 {
        seed = step(seed);
    }
    seed
}

/// GB_random
pub fn random() -> u8 {
    if !ENABLED.with(|e| e.get()) {
        return 0;
    }
    SEED.with(|s| {
        let n = step(s.get());
        s.set(n);
        (n >> 56) as u8
    })
}

/// GB_random32
pub fn random32() -> u32 {
    random();
    SEED.with(|s| (s.get() >> 32) as u32)
}

/// GB_random_seed
pub fn seed(new_seed: u64) {
    SEED.with(|s| s.set(new_seed));
}

/// GB_random_set_enabled
pub fn set_enabled(enable: bool) {
    ENABLED.with(|e| e.set(enable));
}
