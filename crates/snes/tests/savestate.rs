//! Save state round trips: run, save, keep running (reference), then load the state into a
//! fresh System and into the same System and check that video output and audio samples are
//! bit-identical to the reference. Skips ROMs that are not present.

mod common;

use snes::platform::{self, RomPlatform};
use snes::random::Entropy;
use snes::{Configuration, System};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

fn testdata(rel: &str) -> Option<PathBuf> {
    common::firmware()?;
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/peterlemon").join(rel);
    if p.exists() {
        Some(p)
    } else {
        eprintln!("skipping: {} not found", p.display());
        None
    }
}

fn load(path: &PathBuf, config: &Configuration) -> System {
    let rom = std::fs::read(path).unwrap();
    let slot = platform::load_super_famicom(&path.to_string_lossy(), rom, None).expect("valid ROM");
    let mut plat = RomPlatform::new(slot);
    plat.user_firmware_dir = common::firmware();
    // never write save RAM next to the test ROMs
    plat.saves_dir = Some(std::env::temp_dir().join("bsnes-rs-savestate-test"));
    System::load(Box::new(plat), "Auto", config.clone()).expect("load")
}

/// Scripted pad-1 input for absolute frame `frame` (the demos rotate/zoom/scroll on input).
fn set_input(sys: &mut System, frame: usize) {
    use snes::controller::gamepad as gp;
    sys.input = Default::default();
    let buttons: &[usize] = match (frame / 16) % 4 {
        0 => &[gp::A, gp::L, gp::RIGHT],
        1 => &[gp::B, gp::UP],
        2 => &[gp::R, gp::LEFT, gp::Y],
        _ => &[gp::DOWN, gp::X],
    };
    for &b in buttons {
        sys.input.ports[0][b] = 1;
    }
}

/// Run frames `start..start + frames`; returns one hash of the whole output buffer per frame
/// plus all audio.
fn run(sys: &mut System, start: usize, frames: usize) -> (Vec<u64>, Vec<i16>) {
    let mut video = Vec::with_capacity(frames);
    let mut audio = Vec::new();
    for f in start..start + frames {
        set_input(sys, f);
        sys.run_frame();
        sys.take_samples(&mut audio);
        let mut h = DefaultHasher::new();
        sys.ppu.output().hash(&mut h);
        let f = sys.last_frame;
        (f.pitch, f.width, f.height, f.scale).hash(&mut h);
        video.push(h.finish());
    }
    (video, audio)
}

fn round_trip(rel: &str, config: Configuration, before: usize, after: usize) {
    round_trip_with(rel, config, before, after, |_| {});
}

/// `setup` adjusts host-side settings (not part of the state) on every System it creates.
fn round_trip_with(rel: &str, config: Configuration, before: usize, after: usize, setup: fn(&mut System)) {
    let Some(path) = testdata(rel) else { return };
    let mut sys = load(&path, &config);
    setup(&mut sys);
    let mut sink = Vec::new();
    for f in 0..before {
        set_input(&mut sys, f);
        sys.run_frame();
        sink.clear();
        sys.take_samples(&mut sink);
    }

    let state = sys.serialize();
    // serialize_into a reused (dirty, too small) buffer writes the same bytes
    let mut reused = vec![0xa5u8; 17];
    sys.serialize_into(&mut reused);
    assert!(reused == state, "{}: serialize_into differs from serialize", rel);
    sys.serialize_into(&mut reused);
    assert!(reused == state, "{}: serialize_into into a reused buffer differs", rel);
    assert!(state.len() > 128 * 1024, "state is suspiciously small ({} bytes)", state.len());
    let (ref_video, ref_audio) = run(&mut sys, before, after);
    assert!(!ref_audio.is_empty());
    assert!(
        ref_video.windows(2).any(|w| w[0] != w[1]) || ref_audio.iter().any(|&x| x != 0),
        "{}: neither video nor audio changes after the save point; the test proves nothing",
        rel
    );

    // a fresh system (different power-on WRAM/Random when entropy is enabled)
    let mut fresh = load(&path, &config);
    setup(&mut fresh);
    fresh.run_frame();
    fresh.unserialize(&state).expect("load into fresh system");
    assert!(fresh.serialize() == state, "{}: re-serialized state differs right after loading", rel);
    let (video, audio) = run(&mut fresh, before, after);
    assert_eq!(video.len(), ref_video.len());
    for (i, (a, b)) in video.iter().zip(&ref_video).enumerate() {
        assert_eq!(a, b, "{}: fresh system video differs at frame {}", rel, i);
    }
    assert!(audio == ref_audio, "{}: fresh system audio differs ({} vs {} samples)", rel, audio.len(), ref_audio.len());

    // the same system, after it ran on
    sys.unserialize(&state).expect("load into same system");
    let (video, audio) = run(&mut sys, before, after);
    assert!(video == ref_video, "{}: same system video differs", rel);
    assert!(audio == ref_audio, "{}: same system audio differs", rel);

    // the in-process snapshot path (run-ahead, rewind) restores the same state
    sys.restore_snapshot(&state).expect("restore snapshot into same system");
    assert!(sys.serialize() == state, "{}: re-serialized state differs after restore_snapshot", rel);
    let (video, audio) = run(&mut sys, before, after);
    assert!(video == ref_video, "{}: restore_snapshot video differs", rel);
    assert!(audio == ref_audio, "{}: restore_snapshot audio differs", rel);

    // a corrupted state is rejected and leaves the system untouched
    let current = sys.serialize();
    assert!(sys.unserialize(&state[..state.len() - 1]).is_err());
    let mut bad = state.clone();
    bad.push(0);
    assert!(sys.unserialize(&bad).is_err());
    let mut bad = state.clone();
    bad[0] ^= 0xff;
    assert!(sys.unserialize(&bad).is_err());
    assert!(sys.restore_snapshot(&bad).is_err(), "restore_snapshot checks the header");
    assert!(sys.serialize() == current, "{}: failed load modified the system", rel);
}

fn deterministic() -> Configuration {
    Configuration { entropy: Entropy::None, ..Configuration::default() }
}

#[test]
fn mode7_rotzoom() {
    round_trip("PPU/Mode7/RotZoom/RotZoom.sfc", deterministic(), 90, 60);
}

#[test]
fn mode7_rotzoom_random_entropy() {
    // power-on state is randomized (time-seeded); the state must carry Random + RAM
    round_trip("PPU/Mode7/RotZoom/RotZoom.sfc", Configuration { entropy: Entropy::High, ..Configuration::default() }, 45, 45);
}

#[test]
fn mode7_rotzoom_accurate_ppu() {
    round_trip("PPU/Mode7/RotZoom/RotZoom.sfc", Configuration { fast_ppu: false, ..deterministic() }, 45, 30);
}

#[test]
fn spc700_twinkle() {
    round_trip("SPC700/Twinkle/Twinkle.sfc", deterministic(), 120, 120);
}

#[test]
fn interlace_scroll() {
    round_trip("PPU/Interlace/InterlaceScroll/InterlaceScroll.sfc", deterministic(), 61, 40);
}

#[test]
fn interlace_scroll_no_deinterlace() {
    // 480i rendering: only one field is drawn per frame, the other field's rows persist in
    // the output buffer, so the state must carry them
    round_trip_with("PPU/Interlace/InterlaceScroll/InterlaceScroll.sfc", deterministic(), 61, 40, |sys| {
        if let snes::video::Ppu::Fast(p) = &mut sys.ppu {
            p.config.deinterlace = false;
        }
    });
}

#[test]
fn interlace_scroll_accurate_ppu() {
    round_trip("PPU/Interlace/InterlaceScroll/InterlaceScroll.sfc", Configuration { fast_ppu: false, ..deterministic() }, 61, 20);
}

#[test]
fn superfx_fill_poly() {
    // the GSU renders during the first ~8 frames: save at several points while it is busy
    for before in 2..=6 {
        round_trip("CHIP/GSU/4BPP/FillPoly/256x192/GSU4BPP256x192FillPoly.sfc", deterministic(), before, 6);
    }
}

#[test]
fn superfx_plot_line_8bpp() {
    for before in [3, 5, 7] {
        round_trip("CHIP/GSU/8BPP/FillPoly/256x192/GSU8BPP256x192FillPoly.sfc", deterministic(), before, 6);
    }
}

#[test]
fn msu1_video() {
    // streams data + audio from <rom>.msu / <rom>-0.pcm: the streams are re-opened at the saved offsets
    round_trip("MSU/VIDEO15FPS15Col16Pal/VIDEO15FPS15Col16Pal.sfc", deterministic(), 120, 60);
}

#[test]
fn rejects_other_game() {
    let (Some(a), Some(b)) = (testdata("PPU/Mode7/RotZoom/RotZoom.sfc"), testdata("SPC700/Twinkle/Twinkle.sfc")) else { return };
    let mut sa = load(&a, &deterministic());
    let mut sb = load(&b, &deterministic());
    sa.run_frame();
    sb.run_frame();
    let state = sa.serialize();
    let before = sb.serialize();
    let err = sb.unserialize(&state).unwrap_err();
    assert!(err.contains("different game"), "{}", err);
    assert!(sb.serialize() == before);
    let err = sb.restore_snapshot(&state).unwrap_err();
    assert!(err.contains("different game"), "{}", err);
    assert!(sb.serialize() == before);

    // fast vs accurate PPU states are not interchangeable (bsnes checks hacks.fastPPU too)
    let mut acc = load(&a, &Configuration { fast_ppu: false, ..deterministic() });
    assert!(acc.unserialize(&state).is_err());
}

