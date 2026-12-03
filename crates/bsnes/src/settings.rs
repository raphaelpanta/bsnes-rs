//! Frontend settings. Port of target-bsnes `settings/settings.hpp` (+ `settings.cpp` bindings),
//! persisted as BML at `~/Library/Application Support/bsnes-rs/settings.bml` with bsnes's key paths.

use snes::bml;
use snes::controller::DeviceId;
use std::collections::BTreeMap;
use std::path::PathBuf;

pub const MAX_RECENT: usize = 9;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Output {
    Center,
    Scale,
    Stretch,
}

#[derive(Clone, Debug)]
pub struct Video {
    pub driver: String,
    pub exclusive: bool,
    pub blocking: bool,
    pub flush: bool,
    pub monitor: String,
    pub format: String,
    pub shader: String,
    pub luminance: u32,
    pub saturation: u32,
    pub gamma: u32,
    pub dimming: bool,
    pub snow: bool,
    pub output: String,
    pub multiplier: u32,
    pub aspect_correction: bool,
    pub overscan: bool,
    pub blur: bool,
    pub filter: String,
    /// "sRGB": the output is tagged sRGB and colour-matched to the display; "Native": sent
    /// to the display unmanaged (more saturated on wide-gamut panels).
    pub color_space: String,
    /// Extended dynamic range output (shaders with an `hdr` setting use the display's headroom).
    pub hdr: bool,
}

#[derive(Clone, Debug)]
pub struct Audio {
    pub driver: String,
    pub exclusive: bool,
    pub device: String,
    pub blocking: bool,
    pub dynamic: bool,
    pub frequency: u32,
    pub latency: u32,
    pub mute: bool,
    pub mute_unfocused: bool,
    pub skew: i32,
    pub volume: u32,
    pub balance: u32,
}

#[derive(Clone, Debug)]
pub struct Input {
    pub driver: String,
    pub frequency: u32,
    pub defocus: String,
    pub turbo_frequency: u32,
    pub hotkey_logic: String,
    /// "Port/Device/Input" (or "Hotkey/Name") -> up to 4 binding strings separated by ';'
    pub mappings: BTreeMap<String, String>,
}

#[derive(Clone, Debug, Default)]
pub struct Paths {
    pub games: String,
    pub patches: String,
    pub saves: String,
    pub cheats: String,
    pub states: String,
    pub screenshots: String,
    pub recent_super_famicom: String,
    pub recent_game_boy: String,
    pub recent_bs_memory: String,
    pub recent_sufami_turbo_a: String,
    pub recent_sufami_turbo_b: String,
}

#[derive(Clone, Debug)]
pub struct FastForward {
    pub frame_skip: u32,
    pub limiter: u32,
    pub mute: bool,
}

#[derive(Clone, Debug)]
pub struct Rewind {
    pub frequency: u32,
    pub length: u32,
    pub mute: bool,
}

#[derive(Clone, Debug)]
pub struct Hack {
    pub hotfixes: bool,
    pub entropy: String,
    pub cpu_overclock: u32,
    pub cpu_fast_math: bool,
    pub ppu_fast: bool,
    pub ppu_deinterlace: bool,
    pub ppu_no_sprite_limit: bool,
    pub ppu_no_vram_blocking: bool,
    pub mode7_scale: u32,
    pub mode7_perspective: bool,
    pub mode7_supersample: bool,
    pub mode7_mosaic: bool,
    pub dsp_fast: bool,
    pub dsp_cubic: bool,
    pub dsp_echo_shadow: bool,
    pub coprocessor_delayed_sync: bool,
    pub coprocessor_prefer_hle: bool,
    pub sa1_overclock: u32,
    pub superfx_overclock: u32,
}

#[derive(Clone, Debug)]
pub struct Emulator {
    pub warn_on_unverified_games: bool,
    pub auto_save_memory: bool,
    pub auto_save_memory_interval: u32,
    pub auto_save_state_on_unload: bool,
    pub auto_load_state_on_load: bool,
    pub serialization_method: String,
    pub run_ahead_frames: u32,
    pub hack: Hack,
    pub cheats_enable: bool,
}

#[derive(Clone, Debug)]
pub struct General {
    /// set while drivers are being (re)initialized; still set at startup = a driver crashed
    pub crashed: bool,
    pub status_bar: bool,
    pub screen_saver: bool,
    pub tool_tips: bool,
    pub native_file_dialogs: bool,
}

#[derive(Clone, Debug)]
pub struct Ports {
    pub port1: String,
    pub port2: String,
    pub expansion: String,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub video: Video,
    pub audio: Audio,
    pub input: Input,
    pub path: Paths,
    pub fast_forward: FastForward,
    pub rewind: Rewind,
    pub emulator: Emulator,
    pub general: General,
    pub ports: Ports,
    pub recent: Vec<String>,
    /// test/automation runs never write the user's settings file
    pub ephemeral: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            video: Video {
                driver: crate::drivers::VIDEO[0].into(),
                exclusive: false,
                blocking: false,
                flush: false,
                monitor: "Primary".into(),
                format: "Default".into(),
                shader: "Blur".into(),
                luminance: 100,
                saturation: 100,
                gamma: 150,
                dimming: true,
                snow: false,
                output: "Scale".into(),
                multiplier: 2,
                aspect_correction: true,
                overscan: false,
                blur: false,
                filter: "None".into(),
                color_space: "sRGB".into(),
                hdr: false,
            },
            audio: Audio {
                driver: crate::drivers::AUDIO[0].into(),
                exclusive: false,
                device: String::new(),
                blocking: true,
                dynamic: false,
                frequency: 48000,
                latency: 0,
                mute: false,
                mute_unfocused: false,
                skew: 0,
                volume: 100,
                balance: 50,
            },
            input: Input { driver: crate::drivers::INPUT[0].into(), frequency: 5, defocus: "Pause".into(), turbo_frequency: 4, hotkey_logic: "or".into(), mappings: BTreeMap::new() },
            path: Paths::default(),
            fast_forward: FastForward { frame_skip: 9, limiter: 0, mute: false },
            rewind: Rewind { frequency: 0, length: 80, mute: false },
            emulator: Emulator {
                warn_on_unverified_games: false,
                auto_save_memory: true,
                auto_save_memory_interval: 30,
                auto_save_state_on_unload: false,
                auto_load_state_on_load: false,
                serialization_method: "Fast".into(),
                run_ahead_frames: 0,
                hack: Hack {
                    hotfixes: true,
                    entropy: "Low".into(),
                    cpu_overclock: 100,
                    cpu_fast_math: false,
                    ppu_fast: true,
                    ppu_deinterlace: true,
                    ppu_no_sprite_limit: false,
                    ppu_no_vram_blocking: false,
                    mode7_scale: 1,
                    mode7_perspective: true,
                    mode7_supersample: false,
                    mode7_mosaic: true,
                    dsp_fast: true,
                    dsp_cubic: false,
                    dsp_echo_shadow: false,
                    coprocessor_delayed_sync: true,
                    coprocessor_prefer_hle: false,
                    sa1_overclock: 100,
                    superfx_overclock: 100,
                },
                cheats_enable: true,
            },
            general: General { crashed: false, status_bar: true, screen_saver: false, tool_tips: true, native_file_dialogs: true },
            ports: Ports { port1: "Gamepad".into(), port2: "Gamepad".into(), expansion: "None".into() },
            recent: Vec::new(),
            ephemeral: false,
        }
    }
}

enum Field<'a> {
    Bool(&'a mut bool),
    Nat(&'a mut u32),
    Int(&'a mut i32),
    Text(&'a mut String),
}

impl Settings {
    /// The bsnes settings.bml key paths (settings.cpp `bind(...)`).
    fn fields(&mut self) -> Vec<(&'static str, Field<'_>)> {
        use Field::*;
        let v = &mut self.video;
        let a = &mut self.audio;
        let i = &mut self.input;
        let p = &mut self.path;
        let f = &mut self.fast_forward;
        let r = &mut self.rewind;
        let e = &mut self.emulator;
        let g = &mut self.general;
        let o = &mut self.ports;
        vec![
            ("Video/Driver", Text(&mut v.driver)),
            ("Video/Exclusive", Bool(&mut v.exclusive)),
            ("Video/Blocking", Bool(&mut v.blocking)),
            ("Video/Flush", Bool(&mut v.flush)),
            ("Video/Monitor", Text(&mut v.monitor)),
            ("Video/Format", Text(&mut v.format)),
            ("Video/Shader", Text(&mut v.shader)),
            ("Video/Luminance", Nat(&mut v.luminance)),
            ("Video/Saturation", Nat(&mut v.saturation)),
            ("Video/Gamma", Nat(&mut v.gamma)),
            ("Video/Dimming", Bool(&mut v.dimming)),
            ("Video/Snow", Bool(&mut v.snow)),
            ("Video/Output", Text(&mut v.output)),
            ("Video/Multiplier", Nat(&mut v.multiplier)),
            ("Video/AspectCorrection", Bool(&mut v.aspect_correction)),
            ("Video/Overscan", Bool(&mut v.overscan)),
            ("Video/Blur", Bool(&mut v.blur)),
            ("Video/Filter", Text(&mut v.filter)),
            ("Video/ColorSpace", Text(&mut v.color_space)),
            ("Video/HDR", Bool(&mut v.hdr)),
            ("Audio/Driver", Text(&mut a.driver)),
            ("Audio/Exclusive", Bool(&mut a.exclusive)),
            ("Audio/Device", Text(&mut a.device)),
            ("Audio/Blocking", Bool(&mut a.blocking)),
            ("Audio/Dynamic", Bool(&mut a.dynamic)),
            ("Audio/Frequency", Nat(&mut a.frequency)),
            ("Audio/Latency", Nat(&mut a.latency)),
            ("Audio/Mute", Bool(&mut a.mute)),
            ("Audio/MuteUnfocused", Bool(&mut a.mute_unfocused)),
            ("Audio/Skew", Int(&mut a.skew)),
            ("Audio/Volume", Nat(&mut a.volume)),
            ("Audio/Balance", Nat(&mut a.balance)),
            ("Input/Driver", Text(&mut i.driver)),
            ("Input/Frequency", Nat(&mut i.frequency)),
            ("Input/Defocus", Text(&mut i.defocus)),
            ("Input/Turbo/Frequency", Nat(&mut i.turbo_frequency)),
            ("Input/Hotkey/Logic", Text(&mut i.hotkey_logic)),
            ("Path/Games", Text(&mut p.games)),
            ("Path/Patches", Text(&mut p.patches)),
            ("Path/Saves", Text(&mut p.saves)),
            ("Path/Cheats", Text(&mut p.cheats)),
            ("Path/States", Text(&mut p.states)),
            ("Path/Screenshots", Text(&mut p.screenshots)),
            ("Path/Recent/SuperFamicom", Text(&mut p.recent_super_famicom)),
            ("Path/Recent/GameBoy", Text(&mut p.recent_game_boy)),
            ("Path/Recent/BSMemory", Text(&mut p.recent_bs_memory)),
            ("Path/Recent/SufamiTurboA", Text(&mut p.recent_sufami_turbo_a)),
            ("Path/Recent/SufamiTurboB", Text(&mut p.recent_sufami_turbo_b)),
            ("FastForward/FrameSkip", Nat(&mut f.frame_skip)),
            ("FastForward/Limiter", Nat(&mut f.limiter)),
            ("FastForward/Mute", Bool(&mut f.mute)),
            ("Rewind/Frequency", Nat(&mut r.frequency)),
            ("Rewind/Length", Nat(&mut r.length)),
            ("Rewind/Mute", Bool(&mut r.mute)),
            ("Emulator/WarnOnUnverifiedGames", Bool(&mut e.warn_on_unverified_games)),
            ("Emulator/AutoSaveMemory/Enable", Bool(&mut e.auto_save_memory)),
            ("Emulator/AutoSaveMemory/Interval", Nat(&mut e.auto_save_memory_interval)),
            ("Emulator/AutoSaveStateOnUnload", Bool(&mut e.auto_save_state_on_unload)),
            ("Emulator/AutoLoadStateOnLoad", Bool(&mut e.auto_load_state_on_load)),
            ("Emulator/Serialization/Method", Text(&mut e.serialization_method)),
            ("Emulator/RunAhead/Frames", Nat(&mut e.run_ahead_frames)),
            ("Emulator/Hack/Hotfixes", Bool(&mut e.hack.hotfixes)),
            ("Emulator/Hack/Entropy", Text(&mut e.hack.entropy)),
            ("Emulator/Hack/CPU/Overclock", Nat(&mut e.hack.cpu_overclock)),
            ("Emulator/Hack/CPU/FastMath", Bool(&mut e.hack.cpu_fast_math)),
            ("Emulator/Hack/PPU/Fast", Bool(&mut e.hack.ppu_fast)),
            ("Emulator/Hack/PPU/Deinterlace", Bool(&mut e.hack.ppu_deinterlace)),
            ("Emulator/Hack/PPU/NoSpriteLimit", Bool(&mut e.hack.ppu_no_sprite_limit)),
            ("Emulator/Hack/PPU/NoVRAMBlocking", Bool(&mut e.hack.ppu_no_vram_blocking)),
            ("Emulator/Hack/PPU/Mode7/Scale", Nat(&mut e.hack.mode7_scale)),
            ("Emulator/Hack/PPU/Mode7/Perspective", Bool(&mut e.hack.mode7_perspective)),
            ("Emulator/Hack/PPU/Mode7/Supersample", Bool(&mut e.hack.mode7_supersample)),
            ("Emulator/Hack/PPU/Mode7/Mosaic", Bool(&mut e.hack.mode7_mosaic)),
            ("Emulator/Hack/DSP/Fast", Bool(&mut e.hack.dsp_fast)),
            ("Emulator/Hack/DSP/Cubic", Bool(&mut e.hack.dsp_cubic)),
            ("Emulator/Hack/DSP/EchoShadow", Bool(&mut e.hack.dsp_echo_shadow)),
            ("Emulator/Hack/Coprocessor/DelayedSync", Bool(&mut e.hack.coprocessor_delayed_sync)),
            ("Emulator/Hack/Coprocessor/PreferHLE", Bool(&mut e.hack.coprocessor_prefer_hle)),
            ("Emulator/Hack/SA1/Overclock", Nat(&mut e.hack.sa1_overclock)),
            ("Emulator/Hack/SuperFX/Overclock", Nat(&mut e.hack.superfx_overclock)),
            ("Emulator/Cheats/Enable", Bool(&mut e.cheats_enable)),
            ("General/Crashed", Bool(&mut g.crashed)),
            ("General/StatusBar", Bool(&mut g.status_bar)),
            ("General/ScreenSaver", Bool(&mut g.screen_saver)),
            ("General/ToolTips", Bool(&mut g.tool_tips)),
            ("General/NativeFileDialogs", Bool(&mut g.native_file_dialogs)),
            ("Ports/Controller1", Text(&mut o.port1)),
            ("Ports/Controller2", Text(&mut o.port2)),
            ("Ports/Expansion", Text(&mut o.expansion)),
        ]
    }

    pub fn path() -> Option<PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(PathBuf::from(home).join("Library/Application Support/bsnes-rs/settings.bml"))
    }

    /// The user's folder for the console boot ROMs and coprocessor firmware, next to the
    /// settings (bsnes: `Firmware/`). bsnes-rs includes none of these files.
    pub fn firmware_dir() -> Option<PathBuf> {
        Some(Self::path()?.parent()?.join("Firmware"))
    }

    pub fn load() -> Settings {
        let mut s = Settings::default();
        let Some(path) = Self::path() else { return s };
        if let Ok(text) = std::fs::read_to_string(path) {
            s.parse(&text);
        }
        s
    }

    pub fn parse(&mut self, text: &str) {
        self.parse_fields(text);
        self.video.driver = crate::drivers::normalize(crate::drivers::VIDEO, &self.video.driver);
        self.audio.driver = crate::drivers::normalize(crate::drivers::AUDIO, &self.audio.driver);
        self.input.driver = crate::drivers::normalize(crate::drivers::INPUT, &self.input.driver);
    }

    fn parse_fields(&mut self, text: &str) {
        let doc = bml::unserialize(text);
        let Some(root) = doc.get("settings") else { return };
        for (key, field) in self.fields() {
            let Some(node) = root.get(key) else { continue };
            let t = node.text();
            match field {
                Field::Bool(b) => *b = t == "true",
                Field::Nat(n) => *n = bml::natural(&t) as u32,
                Field::Int(n) => *n = t.parse().unwrap_or(*n),
                Field::Text(s) => *s = t,
            }
        }
        if let Some(mappings) = root.get("Input/Mapping") {
            for node in &mappings.children {
                if let Some(path) = node.get("path") {
                    self.input.mappings.insert(path.text(), node.at("assign"));
                }
            }
        }
        self.recent = root.find("Recent/Game").iter().map(|n| n.text()).filter(|t| !t.is_empty()).take(MAX_RECENT).collect();
    }

    pub fn serialize(&mut self) -> String {
        // build a nested tree from the flat key paths
        let mut root = bml::Node::new("settings");
        fn insert(node: &mut bml::Node, path: &[&str], value: String) {
            if path.is_empty() {
                node.value = value;
                return;
            }
            let idx = match node.children.iter().position(|c| c.name == path[0]) {
                Some(i) => i,
                None => {
                    node.children.push(bml::Node::new(path[0]));
                    node.children.len() - 1
                }
            };
            insert(&mut node.children[idx], &path[1..], value);
        }
        let entries: Vec<(&'static str, String)> = self
            .fields()
            .into_iter()
            .map(|(k, f)| {
                let v = match f {
                    Field::Bool(b) => b.to_string(),
                    Field::Nat(n) => n.to_string(),
                    Field::Int(n) => n.to_string(),
                    Field::Text(s) => s.clone(),
                };
                (k, v)
            })
            .collect();
        for (k, v) in entries {
            let parts: Vec<&str> = k.split('/').collect();
            insert(&mut root, &parts, v);
        }
        let mut mapping = bml::Node::new("Mapping");
        for (path, assign) in &self.input.mappings {
            let mut m = bml::Node::new("map");
            let mut p = bml::Node::new("path");
            p.value = path.clone();
            let mut a = bml::Node::new("assign");
            a.value = assign.clone();
            m.children.push(p);
            m.children.push(a);
            mapping.children.push(m);
        }
        if let Some(input) = root.children.iter_mut().find(|c| c.name == "Input") {
            input.children.push(mapping);
        }
        let mut recent = bml::Node::new("Recent");
        for r in &self.recent {
            let mut g = bml::Node::new("Game");
            g.value = r.clone();
            recent.children.push(g);
        }
        root.children.push(recent);
        let mut doc = bml::Node::default();
        doc.children.push(root);
        doc.serialize()
    }

    pub fn save(&mut self) {
        if self.ephemeral {
            return;
        }
        let Some(path) = Self::path() else { return };
        let text = self.serialize();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Err(e) = std::fs::write(&path, text) {
            eprintln!("failed to write settings {}: {}", path.display(), e);
        }
    }

    /// Presentation::addRecentGame
    pub fn add_recent(&mut self, location: &str) {
        self.recent.retain(|r| r != location);
        self.recent.insert(0, location.to_string());
        self.recent.truncate(MAX_RECENT);
        if let Some(dir) = std::path::Path::new(location.trim_end_matches('/')).parent() {
            self.path.recent_super_famicom = dir.display().to_string();
        }
    }

    pub fn output(&self) -> Output {
        match self.video.output.as_str() {
            "Center" => Output::Center,
            "Stretch" => Output::Stretch,
            _ => Output::Scale,
        }
    }

    /// The core configuration these settings imply (Program::load `emulator->configure(...)`).
    pub fn configuration(&self) -> snes::Configuration {
        let h = &self.emulator.hack;
        let mut ppu = snes::ppu::PpuConfig::default();
        ppu.deinterlace = h.ppu_deinterlace;
        ppu.no_sprite_limit = h.ppu_no_sprite_limit;
        ppu.no_vram_blocking = h.ppu_no_vram_blocking;
        ppu.mode7.scale = h.mode7_scale.clamp(1, 8);
        ppu.mode7.perspective = h.mode7_perspective;
        ppu.mode7.supersample = h.mode7_supersample;
        ppu.mode7.mosaic = h.mode7_mosaic;
        snes::Configuration {
            hotfixes: h.hotfixes,
            entropy: match h.entropy.as_str() {
                "None" => snes::random::Entropy::None,
                "High" => snes::random::Entropy::High,
                _ => snes::random::Entropy::Low,
            },
            cpu_overclock: h.cpu_overclock,
            cpu_fast_math: h.cpu_fast_math,
            coprocessor_delayed_sync: h.coprocessor_delayed_sync,
            coprocessor_prefer_hle: h.coprocessor_prefer_hle,
            sa1_overclock: h.sa1_overclock,
            superfx_overclock: h.superfx_overclock,
            fast_ppu: h.ppu_fast,
            ppu,
            dsp_fast: h.dsp_fast,
            dsp_cubic: h.dsp_cubic,
            dsp_echo_shadow: h.dsp_echo_shadow,
            ..snes::Configuration::default()
        }
    }
}

pub fn device_from_name(s: &str) -> DeviceId {
    match s {
        "None" => DeviceId::None,
        "Mouse" => DeviceId::Mouse,
        "Super Multitap" => DeviceId::SuperMultitap,
        "Super Scope" => DeviceId::SuperScope,
        "Justifier" => DeviceId::Justifier,
        "Justifiers" => DeviceId::Justifiers,
        _ => DeviceId::Gamepad,
    }
}

pub fn device_name(d: DeviceId) -> &'static str {
    match d {
        DeviceId::None => "None",
        DeviceId::Gamepad => "Gamepad",
        DeviceId::Mouse => "Mouse",
        DeviceId::SuperMultitap => "Super Multitap",
        DeviceId::SuperScope => "Super Scope",
        DeviceId::Justifier => "Justifier",
        DeviceId::Justifiers => "Justifiers",
    }
}

/// sfc/interface: devices allowed per port.
pub const PORT1_DEVICES: [DeviceId; 4] = [DeviceId::None, DeviceId::Gamepad, DeviceId::Mouse, DeviceId::SuperMultitap];
pub const PORT2_DEVICES: [DeviceId; 7] =
    [DeviceId::None, DeviceId::Gamepad, DeviceId::Mouse, DeviceId::SuperMultitap, DeviceId::SuperScope, DeviceId::Justifier, DeviceId::Justifiers];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let mut s = Settings::default();
        s.video.luminance = 80;
        s.audio.skew = -3;
        s.emulator.hack.mode7_scale = 4;
        s.input.mappings.insert("Controller Port 1/Gamepad/B".into(), "Keyboard/Z;Gamepad/0/South".into());
        s.add_recent("/games/a.sfc");
        let text = s.serialize();
        let mut t = Settings::default();
        t.parse(&text);
        assert_eq!(t.video.luminance, 80);
        assert_eq!(t.audio.skew, -3);
        assert_eq!(t.emulator.hack.mode7_scale, 4);
        assert_eq!(t.input.mappings.get("Controller Port 1/Gamepad/B").unwrap(), "Keyboard/Z;Gamepad/0/South");
        assert_eq!(t.recent, vec!["/games/a.sfc".to_string()]);
    }
}
