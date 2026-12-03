//! Driver choices (Settings > Drivers): one native macOS driver per kind plus ruby's "None"
//! driver. bsnes's macOS build uses `video.cgl` ("OpenGL 3.2"), `audio.openal` ("OpenAL") and
//! `input.quartz` ("Quartz"); this port uses Apple's own APIs throughout: Metal for video
//! (metal.rs, host.rs, and the shaders crate), CoreAudio AudioUnits for audio (audio.rs), and
//! Quartz keyboard + IOKit HID joypads for input (input.rs).

pub const VIDEO: &[&str] = &["Metal", "None"];
pub const AUDIO: &[&str] = &["CoreAudio", "None"];
pub const INPUT: &[&str] = &["Quartz", "None"];

/// A settings file written by bsnes on macOS (or an earlier version of this port) names its
/// drivers "OpenGL 3.2" and "OpenAL": map them to their native replacements.
pub fn normalize(kind: &[&str], name: &str) -> String {
    if kind == AUDIO && name == "OpenAL" {
        return "CoreAudio".into();
    }
    if kind == VIDEO && name.starts_with("OpenGL") {
        return "Metal".into();
    }
    if kind.contains(&name) {
        name.into()
    } else {
        kind[0].into()
    }
}

/// ruby `Video::has*` for a driver.
pub struct VideoCaps {
    pub exclusive: bool,
    pub blocking: bool,
    pub flush: bool,
    pub monitors: bool,
}

pub fn video_caps(driver: &str) -> VideoCaps {
    let metal = driver != "None";
    // like ruby's CGL driver: no exclusive mode; vsync (CAMetalLayer displaySyncEnabled), GPU
    // flush (wait for the command buffer) and monitor choice are supported
    VideoCaps { exclusive: false, blocking: metal, flush: metal, monitors: metal }
}

/// ruby `Audio::has*` for a driver.
pub struct AudioCaps {
    pub exclusive: bool,
    pub blocking: bool,
    pub dynamic: bool,
}

pub fn audio_caps(driver: &str) -> AudioCaps {
    let ca = driver != "None";
    AudioCaps { exclusive: false, blocking: ca, dynamic: ca }
}

/// A display for Video > Fullscreen monitor (ruby `Video::hasMonitors`).
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub name: String,
    pub primary: bool,
    /// global display coordinates in points (top-left origin)
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CGRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGGetActiveDisplayList(max: u32, displays: *mut u32, count: *mut u32) -> i32;
    fn CGDisplayBounds(display: u32) -> CGRect;
    fn CGMainDisplayID() -> u32;
}

/// The active displays; the main one is named "Primary" (bsnes's default `Video/Monitor`).
pub fn monitors() -> Vec<Monitor> {
    let mut ids = [0u32; 16];
    let mut count = 0u32;
    if unsafe { CGGetActiveDisplayList(16, ids.as_mut_ptr(), &mut count) } != 0 {
        return vec![];
    }
    let main = unsafe { CGMainDisplayID() };
    let mut list: Vec<Monitor> = ids[..count as usize]
        .iter()
        .enumerate()
        .map(|(n, &id)| {
            let b = unsafe { CGDisplayBounds(id) };
            let primary = id == main;
            Monitor {
                name: if primary { "Primary".into() } else { format!("Display {} ({}x{})", n + 1, b.w as u32, b.h as u32) },
                primary,
                x: b.x,
                y: b.y,
                width: b.w,
                height: b.h,
            }
        })
        .collect();
    list.sort_by_key(|m| !m.primary);
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_capabilities() {
        assert_eq!(normalize(AUDIO, "OpenAL"), "CoreAudio");
        assert_eq!(normalize(VIDEO, "Direct3D 9.0"), "Metal");
        assert_eq!(normalize(VIDEO, "OpenGL 3.2"), "Metal");
        assert_eq!(normalize(INPUT, "None"), "None");
        assert!(!video_caps("None").blocking && video_caps("Metal").flush);
        assert!(!audio_caps("None").blocking && audio_caps("CoreAudio").dynamic);
        let m = monitors();
        if !m.is_empty() {
            assert_eq!(m[0].name, "Primary");
            assert!(m[0].width > 0.0);
        }
    }
}
