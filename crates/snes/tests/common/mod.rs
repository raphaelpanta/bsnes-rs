//! Shared by the integration tests. The console boot ROMs are not part of the repository (see
//! `snes::firmware`), and no system starts without the S-SMP's: the tests read the developer's
//! copies from `testdata/firmware` (gitignored, like the rest of `testdata`) and are skipped
//! when they are not there.
#![allow(dead_code)]

use std::path::PathBuf;

/// `testdata/firmware`, if it holds `ipl.rom` and the `others` named.
pub fn firmware_with(others: &[&str]) -> Option<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/firmware");
    for name in ["ipl.rom"].iter().chain(others) {
        if !dir.join(name).is_file() {
            eprintln!("skipping: {} not found (the boot ROMs are not part of the repository)", dir.join(name).display());
            return None;
        }
    }
    Some(dir)
}

/// `testdata/firmware`, if it holds `ipl.rom`.
pub fn firmware() -> Option<PathBuf> {
    firmware_with(&[])
}
