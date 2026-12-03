//! Frame boundaries match bsnes when one instruction spans several of them. bsnes leaves the
//! scheduler at vdisp even in the middle of a DMA; the catch-up CPU finishes the instruction first,
//! so a boot-time DMA that clears 128 KiB of WRAM (~768 scanlines) crosses vdisp twice and must
//! still produce two frames. Reference: bsnes v115 (libretro core, entropy None) shows
//! HelloWorld's text first on frame 5 (0-based) and never earlier.

mod common;

use snes::platform::{self, RomPlatform};
use snes::random::Entropy;
use snes::{Configuration, System};

#[test]
fn a_dma_spanning_two_frames_yields_two_frame_events() {
    let Some(firmware) = common::firmware() else { return };
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/peterlemon/HelloWorld/HelloWorld.sfc");
    let Ok(rom) = std::fs::read(&path) else {
        eprintln!("skipping: {} not found", path.display());
        return;
    };
    let slot = platform::load_super_famicom(&path.to_string_lossy(), rom, None).unwrap();
    let mut plat = RomPlatform::new(slot);
    plat.user_firmware_dir = Some(firmware);
    plat.saves_dir = Some(std::env::temp_dir().join("bsnes-rs-frame-events"));
    let mut config = Configuration::default();
    config.entropy = Entropy::None;
    let mut sys = System::load(Box::new(plat), "Auto", config).unwrap();
    sys.power(false);
    let mut first_visible = None;
    for frame in 0..8 {
        sys.run_frame();
        if first_visible.is_none() && sys.ppu.output_mut().iter().any(|&p| p & 0x7fff != 0) {
            first_visible = Some(frame);
        }
    }
    assert_eq!(first_visible, Some(5));
}
