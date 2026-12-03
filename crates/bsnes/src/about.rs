//! Program identity and legal notices, shown by Help > About, `--version` and `--license`.
//!
//! bsnes-rs is a modified version of bsnes (GPLv3 section 5): these strings say so, name the
//! copyright holders, and carry the notices the licences of the original works ask to keep.

/// Name of this port (the original program is "bsnes").
pub const NAME: &str = "bsnes-rs";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
/// bsnes release this port follows (bsnes `Emulator::Version`).
pub const BSNES_VERSION: &str = "115";
pub const SOURCE_URL: &str = "https://github.com/raphaelpanta/bsnes-rs";
pub const BSNES_URL: &str = "https://github.com/bsnes-emu/bsnes";
pub const GPL_URL: &str = "https://www.gnu.org/licenses/gpl-3.0.html";

pub const DESCRIPTION: &str = "An unofficial Rust port of bsnes for macOS on Apple Silicon.";
pub const MODIFIED: &str = "This is a modified version of bsnes, translated from C++ to Rust in December 2026. \
It is not affiliated with or endorsed by the bsnes project. Research project, not maintained.";
pub const COPYRIGHT_BSNES: &str = "bsnes: Copyright © 2004–2020 byuu et al.";
pub const COPYRIGHT_PORT: &str = "Rust port: Copyright © 2026 the bsnes-rs contributors";
pub const LICENSE: &str = "GNU General Public License, version 3 or later";
pub const WARRANTY: &str = "This program comes with ABSOLUTELY NO WARRANTY. It is free software, and you are welcome to \
redistribute it under the terms of the GNU General Public License, version 3 or (at your option) any later version.";

/// Copyright and licence notices of bsnes-rs and of every work it derives from or bundles.
pub const NOTICE: &str = include_str!("../../../NOTICE.md");

/// Text of `--version`.
pub fn version_text() -> String {
    format!(
        "{NAME} {VERSION} (Rust port of bsnes v{BSNES_VERSION})\n\
         {DESCRIPTION}\n\
         {MODIFIED}\n\
         \n\
         {COPYRIGHT_BSNES}\n\
         {COPYRIGHT_PORT}\n\
         License GPLv3+: {LICENSE} <{GPL_URL}>.\n\
         This is free software: you are free to change and redistribute it.\n\
         There is NO WARRANTY, to the extent permitted by law.\n\
         \n\
         Source code: {SOURCE_URL}\n\
         Original bsnes: {BSNES_URL}\n\
         Credits and third-party notices: run with --license"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_text_carries_the_legal_notices() {
        let t = version_text();
        for needle in [NAME, VERSION, "modified version of bsnes", "byuu et al", "NO WARRANTY", "version 3 or later", SOURCE_URL] {
            assert!(t.contains(needle), "--version lacks {needle:?}");
        }
    }

    #[test]
    fn notice_names_the_original_works() {
        for needle in ["byuu et al", "Lior Halphon", "Shay Green", "GNU General Public License", "Permission to use, copy, modify, and/or distribute"] {
            assert!(NOTICE.contains(needle), "NOTICE.md lacks {needle:?}");
        }
    }
}
