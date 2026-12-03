//! The frontend's emulation driver. Port of target-bsnes `program/*` (program.cpp main loop,
//! game.cpp, hacks.cpp, states.cpp, rewind.cpp, movies.cpp, utility.cpp, paths.cpp) and the
//! non-GUI parts of `tools/*` (cheat editor/database, cheat finder, state manager).

use crate::input::InputManager;
use crate::loader;
use crate::settings::{self, Settings};
use snes::controller::DeviceId;
use snes::platform::{GameSlot, RomPlatform};
use snes::System;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

pub const QUICK_SLOTS: usize = 10;
const STATE_SIGNATURE: u32 = 0x5a22_0000;

/// bsnes `emulator->serialize()` for states the user keeps (quick/managed states, movies): C++
/// bsnes's own layout when this game supports it, so the files work in bsnes too; otherwise
/// this port's format.
fn portable_state(sys: &mut snes::System) -> Vec<u8> {
    sys.serialize_bsnes().unwrap_or_else(|_| sys.serialize())
}

/// bsnes `emulator->unserialize()`, accepting either layout.
fn restore_state(sys: &mut snes::System, data: &[u8]) -> Result<(), String> {
    if snes::bsnes_state::is_bsnes_state(data) {
        sys.unserialize_bsnes(data)
    } else {
        sys.unserialize(data)
    }
}

/// A `.bst` payload: bsnes RLE-encodes it (`Encode::RLE<1>` for the state, `<2>` for the
/// preview); states saved by earlier versions of this port were stored raw.
fn bst_payload(raw: &[u8], word: usize) -> Vec<u8> {
    savestate::bsnes::rle_decode(raw, word).filter(|d| word != 1 || d.starts_with(b"BST1")).unwrap_or_else(|| raw.to_vec())
}

pub const CHEAT_DATABASE: &str = include_str!("../resources/cheat-codes.bml");

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RunMode {
    Run,
    Pause,
    FrameAdvance,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MovieMode {
    Inactive,
    Playing,
    Recording,
}

#[derive(Clone, Debug)]
pub struct Cheat {
    pub name: String,
    pub code: String,
    pub enable: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct Candidate {
    pub address: u32,
    pub value: u32,
    pub size: u32,
}

/// A saved state entry (Program::State).
#[derive(Clone, Debug)]
pub struct StateInfo {
    pub name: String,
    pub timestamp: u64,
}

pub struct Session {
    pub sys: System,
    pub location: String,
    pub pak: bool,
    pub title: String,
    pub verified: bool,
    /// raw PPU output of the last presented frame (for screenshots and state previews)
    pub screenshot: Option<(Vec<u16>, usize, usize, usize)>,
    pub screenshot_scale: usize,
}

struct Rewind {
    rewinding: bool,
    history: VecDeque<Vec<u8>>,
    counter: u32,
    frequency: u32,
    length: u32,
}

struct Movie {
    mode: MovieMode,
    state: Vec<u8>,
    tape: snes::controller::SharedTape,
}

pub struct Program {
    pub settings: Settings,
    pub input: InputManager,
    pub session: Option<Session>,
    pub run_mode: RunMode,
    pub fast_forwarding: bool,
    pub speed: f64,
    pub quick_slot: usize,
    pub focused: bool,
    pub cheats: Vec<Cheat>,
    pub finder: Vec<Candidate>,
    status_message: String,
    status_time: Option<Instant>,
    pub frame_rate: String,
    rewind: Rewind,
    movie: Movie,
    auto_save_time: Instant,
    frame_advance_lock: bool,
    /// run-ahead's per-frame snapshot (allocation reused across frames)
    run_ahead_state: Vec<u8>,
    fps_counter: u32,
    fps_time: Instant,
    pub device_ports: [DeviceId; 2],
    /// pending UI requests the program can't do itself (open dialogs etc.)
    pub requests: Vec<Request>,
    /// `--firmware DIR`: searched first for boot ROMs and coprocessor firmware
    pub firmware_dir: Option<PathBuf>,
    /// the user's Firmware folder (`Settings::firmware_dir`), searched last; None in tests
    pub user_firmware_dir: Option<PathBuf>,
    /// automation: replaces the mapped input for the next frame
    pub scripted_input: Option<snes::InputState>,
    /// region option of the Load Game dialog ("Auto", "NTSC", "PAL")
    pub load_region: String,
    /// emulated frames since start (for automation)
    pub frames: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    ToggleFullscreen,
    TogglePseudoFullscreen,
    ToggleMouseCapture,
    Quit,
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

impl Program {
    pub fn new(settings: Settings) -> Program {
        let input = InputManager::new(&settings);
        let device_ports = [settings::device_from_name(&settings.ports.port1), settings::device_from_name(&settings.ports.port2)];
        Program {
            settings,
            input,
            session: None,
            run_mode: RunMode::Run,
            fast_forwarding: false,
            speed: 1.0,
            quick_slot: 0,
            focused: true,
            cheats: Vec::new(),
            finder: Vec::new(),
            status_message: String::new(),
            status_time: None,
            frame_rate: String::new(),
            rewind: Rewind { rewinding: false, history: VecDeque::new(), counter: 0, frequency: 0, length: 80 },
            movie: Movie { mode: MovieMode::Inactive, state: Vec::new(), tape: Default::default() },
            auto_save_time: Instant::now(),
            frame_advance_lock: false,
            run_ahead_state: Vec::new(),
            fps_counter: 0,
            fps_time: Instant::now(),
            device_ports,
            requests: Vec::new(),
            firmware_dir: None,
            user_firmware_dir: None,
            load_region: "Auto".into(),
            scripted_input: None,
            frames: 0,
        }
    }

    // ------------------------------------------------------------------ status (utility.cpp)

    pub fn show_message(&mut self, text: impl Into<String>) {
        self.status_message = text.into();
        self.status_time = Some(Instant::now());
        eprintln!("{}", self.status_message);
    }

    /// Program::updateStatus: (message, frame rate / state).
    pub fn status(&self) -> (String, String) {
        let message = match self.status_time {
            Some(t) if t.elapsed() <= Duration::from_secs(2) => self.status_message.clone(),
            _ => String::new(),
        };
        let right = if self.session.is_none() {
            "Unloaded".into()
        } else if self.run_mode == RunMode::FrameAdvance {
            "Frame Advance".into()
        } else if self.run_mode == RunMode::Pause {
            "Paused".into()
        } else if !self.focused && self.settings.input.defocus == "Pause" {
            "Paused".into()
        } else {
            self.frame_rate.clone()
        };
        (message, right)
    }

    /// Program::inactive
    pub fn inactive(&self) -> bool {
        if self.session.is_none() {
            return true;
        }
        if self.run_mode == RunMode::Pause {
            return true;
        }
        if self.run_mode == RunMode::FrameAdvance && self.frame_advance_lock {
            return true;
        }
        if !self.focused && self.settings.input.defocus == "Pause" {
            return true;
        }
        false
    }

    // ------------------------------------------------------------------ paths (paths.cpp)

    /// Program::path: directory override for a kind of file, else next to the game.
    pub fn path(&self, kind: &str, location: &str, extension: &str) -> PathBuf {
        let loc = Path::new(location.trim_end_matches('/'));
        let dir = loc.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let prefix = loc.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let p = &self.settings.path;
        let over = match kind {
            "Games" => &p.games,
            "Patches" => &p.patches,
            "Saves" => &p.saves,
            "Cheats" => &p.cheats,
            "States" => &p.states,
            "Screenshots" => &p.screenshots,
            _ => "",
        };
        let base = if over.is_empty() { dir } else { PathBuf::from(over) };
        base.join(format!("{}{}", prefix, extension))
    }

    pub fn cheat_path(&self) -> Option<PathBuf> {
        let s = self.session.as_ref()?;
        Some(if s.pak { PathBuf::from(&s.location).join("cheats.bml") } else { self.path("Cheats", &s.location, ".cht") })
    }

    fn state_path(&self) -> Option<PathBuf> {
        let s = self.session.as_ref()?;
        Some(if s.pak { PathBuf::from(&s.location).join("bsnes/states") } else { self.path("States", &s.location, ".bsz") })
    }

    fn screenshot_path(&self) -> Option<PathBuf> {
        let s = self.session.as_ref()?;
        let (dir, prefix) = if s.pak {
            let d = PathBuf::from(&s.location).join("bsnes/screenshots");
            let _ = std::fs::create_dir_all(&d);
            (d, String::new())
        } else {
            let p = self.path("Screenshots", &s.location, "-");
            (p.parent().map(|x| x.to_path_buf()).unwrap_or_default(), p.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default())
        };
        for n in 1..1000 {
            let f = dir.join(format!("{}{:03}.bmp", prefix, n));
            if !f.exists() {
                return Some(f);
            }
        }
        Some(dir.join(format!("{}000.bmp", prefix)))
    }

    // ------------------------------------------------------------------ load / unload (game.cpp, hacks.cpp)

    /// Program::hackCompatibility: per-game overrides on top of the settings.
    fn hack_compatibility(&self, title: &str, region: &str) -> snes::Configuration {
        let mut c = self.settings.configuration();
        let mut fast_dsp = c.dsp_fast;
        let mut render_cycle = 512;
        if title == "AIR STRIKE PATROL" || title == "DESERT FIGHTER" {
            c.fast_ppu = false;
        }
        if title == "マーヴェラス" || title == "SFC クレヨンシンチャン" || title == "Winter olympics" || title == "WORLD CUP STRIKER" {
            c.fast_ppu = false;
        }
        if title == "KOUSHIEN_2" || title == "RENDERING RANGER R2" || (title == "BUBSY II" && region == "PAL") {
            fast_dsp = false;
        }
        if (title == "ADVENTURES OF FRANKEN" && region == "PAL") || title == "FIREPOWER 2000" || title == "SUPER SWIV" || title == "NHL '94" || title == "NHL PROHOCKEY'94" {
            render_cycle = 32;
        }
        if title == "Sugoro Quest++" {
            render_cycle = 128;
        }
        if self.settings.emulator.hack.hotfixes && (title == "The Hurricanes" || title == "ニチブツ・アーケード・クラシックス") {
            c.entropy = snes::random::Entropy::None;
        }
        c.dsp_fast = fast_dsp;
        c.ppu.render_cycle = render_cycle;
        c
    }

    /// Program::load: `slot_a`/`slot_b` are optional slot cartridges; missing ones are requested
    /// through `slot_loader` when the board needs them.
    pub fn load(&mut self, path: &Path, slot_a: Option<&Path>, slot_b: Option<&Path>, slot_loader: Option<snes::platform::SlotLoader>) -> Result<(), String> {
        self.unload();
        let p = &self.settings.path.patches;
        snes::platform::set_patches_dir(if p.is_empty() { None } else { Some(PathBuf::from(p)) });
        let mut slot = loader::load_super_famicom(path)?;
        hack_patch_memory(&mut slot);
        let mut plat = RomPlatform::new(slot.clone());
        plat.firmware_dir = self.firmware_dir.clone();
        plat.user_firmware_dir = self.user_firmware_dir.clone();
        if !self.settings.path.saves.is_empty() && !slot.pak {
            plat.saves_dir = Some(PathBuf::from(&self.settings.path.saves));
        }
        let manifest = slot.manifest.clone();
        let sgb = manifest.contains("GB-") || manifest.contains("identifier=ICD");
        let sufami_base = manifest.contains("ST-") || slot.title.contains("ADD-ON BASE");
        if let Some(p) = slot_a {
            let e = p.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if sgb || e == "gb" || e == "gbc" {
                plat.game_boy = Some(loader::load_slot(p, loader::Kind::GameBoy)?);
            } else if sufami_base || e == "st" {
                plat.sufami_turbo_a = Some(loader::load_slot(p, loader::Kind::SufamiTurbo)?);
            } else {
                plat.bs_memory = Some(loader::load_slot(p, loader::Kind::BsMemory)?);
            }
        }
        if let Some(p) = slot_b {
            plat.sufami_turbo_b = Some(loader::load_slot(p, loader::Kind::SufamiTurbo)?);
        }
        plat.slot_loader = slot_loader;
        let mut config = self.hack_compatibility(&slot.title, &slot.region);
        config.expansion_satellaview = self.settings.ports.expansion == "Satellaview" || slot.title == "Satellaview BS-X" || manifest.contains("BS-MCC");
        let region = self.load_region.clone();
        let mut sys = System::load(Box::new(plat), &region, config).map_err(|e| self.explain_missing_boot_rom(e))?;
        sys.ppu.set_blur_emulation(self.settings.video.blur);
        sys.connect(0, self.device_ports[0]);
        sys.connect(1, self.device_ports[1]);
        let title = sys.cart.title();
        self.session = Some(Session {
            sys,
            location: slot.location.clone(),
            pak: slot.pak,
            title,
            verified: slot.verified,
            screenshot: None,
            screenshot_scale: 1,
        });
        self.settings.add_recent(&slot.location);
        self.run_mode = RunMode::Run;
        self.quick_slot = 0;
        self.rewind_reset();
        self.movie_mode(MovieMode::Inactive);
        self.finder.clear();
        self.load_cheats();
        if self.settings.emulator.auto_load_state_on_load {
            self.load_state("Quick/Undo");
        }
        let msg = format!("{}{}", if slot.verified { "Verified game loaded" } else { "Game loaded" }, if slot.patched { " and patch applied" } else { "" });
        self.show_message(msg);
        Ok(())
    }

    /// A missing boot ROM is the one load error every new user meets: say where the file goes.
    fn explain_missing_boot_rom(&self, error: String) -> String {
        if !snes::firmware::is_missing(&error) {
            return error;
        }
        match &self.user_firmware_dir {
            Some(dir) => format!("{error}\n\nPut the file in {} (Help > Open Firmware Folder opens it), or next to the game.", dir.display()),
            None => format!("{error}\n\nPut the file next to the game, or name its folder with --firmware."),
        }
    }

    /// Program::unload
    pub fn unload(&mut self) {
        if self.session.is_none() {
            return;
        }
        self.movie_stop(None);
        if self.settings.emulator.auto_save_state_on_unload {
            self.save_undo_state();
        }
        self.save_cheats();
        if let Some(mut s) = self.session.take() {
            s.sys.save();
        }
        self.rewind_reset();
        self.show_message("Game unloaded");
    }

    pub fn reset(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.sys.reset();
            self.rewind_reset();
            self.show_message("System reset");
        }
    }

    pub fn power_cycle(&mut self) {
        if let Some(s) = self.session.as_mut() {
            s.sys.save();
            s.sys.power(false);
            self.rewind_reset();
            self.show_message("Power cycled");
        }
    }

    pub fn connect(&mut self, port: usize, id: DeviceId) {
        self.device_ports[port] = id;
        let name = settings::device_name(id).to_string();
        if port == 0 {
            self.settings.ports.port1 = name;
        } else {
            self.settings.ports.port2 = name;
        }
        if let Some(s) = self.session.as_mut() {
            s.sys.connect(port, id);
        }
    }

    // ------------------------------------------------------------------ main loop (program.cpp)

    /// One iteration of Program::main. Returns true when a new video frame was produced.
    /// `audio_out` receives the samples to play (already filtered for mute/run-ahead).
    pub fn run(&mut self, audio_out: &mut Vec<i16>) -> bool {
        audio_out.clear();
        if self.inactive() {
            return false;
        }
        let input_state = self.next_input();
        self.rewind_run();
        let run_ahead = self.settings.emulator.run_ahead_frames;
        let fast_forward = self.fast_forwarding;
        let rewinding = self.rewind.rewinding;
        let frame_skip = if fast_forward { self.settings.fast_forward.frame_skip } else { 0 };
        let s = self.session.as_mut().unwrap();
        let sys = &mut s.sys;
        sys.input = input_state;
        sys.frame_skip = frame_skip;
        let mut captured = false;
        if run_ahead == 0 || fast_forward || rewinding {
            sys.run_frame();
            sys.take_samples(audio_out);
        } else {
            // Program::main run-ahead: the first frame runs with runAhead set (not rendered, its audio
            // dropped), the state after it is kept, the extra frames run ahead, and the final frame is
            // rendered with audio; then the kept state is restored.
            let mut discard = Vec::new();
            sys.run_ahead = true;
            sys.run_frame();
            sys.take_samples(&mut discard);
            sys.serialize_into(&mut self.run_ahead_state);
            for _ in 1..run_ahead {
                sys.run_frame();
                discard.clear();
                sys.take_samples(&mut discard);
            }
            sys.run_ahead = false;
            sys.run_frame();
            sys.take_samples(audio_out);
            // present the speculative frame (bsnes shows it at videoFrame time, before the restore)
            Self::capture(s);
            captured = true;
            let sys = &mut s.sys;
            if sys.restore_snapshot(&self.run_ahead_state).is_err() {
                eprintln!("run-ahead: failed to restore state");
            }
        }
        // audio muting rules
        if self.settings.audio.mute
            || (fast_forward && self.settings.fast_forward.mute)
            || (rewinding && self.settings.rewind.mute)
            || (!self.focused && self.settings.audio.mute_unfocused)
        {
            audio_out.iter_mut().for_each(|x| *x = 0);
        }
        if self.run_mode == RunMode::FrameAdvance {
            self.frame_advance_lock = true;
        }
        if !captured {
            if let Some(s) = self.session.as_mut() {
                Self::capture(s);
            }
        }
        self.input.frame();
        self.frames += 1;

        // auto-save memory
        if self.settings.emulator.auto_save_memory && self.auto_save_time.elapsed() >= Duration::from_secs(self.settings.emulator.auto_save_memory_interval.max(1) as u64) {
            self.auto_save_time = Instant::now();
            if let Some(s) = self.session.as_mut() {
                s.sys.save();
            }
        }

        // frame rate display (Program::videoFrame)
        self.fps_counter += 1;
        if self.fps_time.elapsed() >= Duration::from_secs(1) {
            self.frame_rate = format!("{} FPS", self.fps_counter);
            self.fps_counter = 0;
            self.fps_time = Instant::now();
        }
        true
    }

    /// Program::videoFrame: keep the presented frame (screenshot.data in bsnes).
    fn capture(s: &mut Session) {
        let f = s.sys.last_frame;
        let out = s.sys.video_output();
        let need = (f.pitch * f.height).min(out.len());
        let buf = match s.screenshot.take() {
            Some((mut b, _, _, _)) => {
                b.clear();
                b.extend_from_slice(&out[..need]);
                b
            }
            None => out[..need].to_vec(),
        };
        s.screenshot = Some((buf, f.pitch, f.width, f.height));
        s.screenshot_scale = f.scale.max(1);
    }

    /// Program::inputPoll: mapped input, with the movie tape attached while recording/playing.
    fn next_input(&mut self) -> snes::InputState {
        if self.movie.mode == MovieMode::Playing && self.movie.tape.lock().unwrap().exhausted {
            self.movie_stop(None);
        }
        let mut s = match self.scripted_input.take() {
            Some(s) => s,
            None => self.input.emulated(self.device_ports),
        };
        if self.movie.mode != MovieMode::Inactive {
            s.tape = Some(self.movie.tape.clone());
        }
        s
    }

    pub fn set_run_mode(&mut self, mode: RunMode) {
        self.run_mode = mode;
        self.frame_advance_lock = false;
    }

    /// Hotkey "Frame Advance": enter frame-advance mode or step one frame.
    pub fn frame_advance(&mut self) {
        if self.run_mode != RunMode::FrameAdvance {
            self.set_run_mode(RunMode::FrameAdvance);
        } else {
            self.frame_advance_lock = false;
        }
    }

    /// Frames per second the emulation should run at (speed + fast forward limiter).
    pub fn target_rate(&self, refresh: f64) -> Option<f64> {
        if self.fast_forwarding {
            let limiter = self.settings.fast_forward.limiter;
            if limiter == 0 {
                return None;
            }
            return Some(refresh * limiter as f64);
        }
        Some(refresh * self.speed)
    }

    // ------------------------------------------------------------------ hotkeys (input/hotkeys.cpp)

    pub fn hotkey(&mut self, name: &str, pressed: bool) {
        match (name, pressed) {
            ("Toggle Fullscreen", true) => self.requests.push(Request::ToggleFullscreen),
            ("Toggle Pseudo-Fullscreen", true) => self.requests.push(Request::TogglePseudoFullscreen),
            ("Toggle Mouse Capture", true) => self.requests.push(Request::ToggleMouseCapture),
            ("Toggle Cheat Codes", true) => {
                self.settings.emulator.cheats_enable = !self.settings.emulator.cheats_enable;
                self.synchronize_cheats();
                let on = self.settings.emulator.cheats_enable;
                self.show_message(if on { "Cheat codes enabled" } else { "Cheat codes disabled" });
            }
            ("Toggle Mute", true) => {
                self.settings.audio.mute = !self.settings.audio.mute;
                let m = self.settings.audio.mute;
                self.show_message(if m { "Audio muted" } else { "Audio unmuted" });
            }
            ("Rewind", p) => {
                if self.session.is_none() || self.rewind.frequency == 0 {
                    return;
                }
                if p {
                    if self.movie.mode != MovieMode::Inactive {
                        return;
                    }
                    self.rewind.rewinding = true;
                    self.rewind.counter = 0;
                } else {
                    self.rewind.rewinding = false;
                    self.rewind.counter = 0;
                }
            }
            ("Save State", true) => {
                let n = format!("Quick/Slot {}", self.quick_slot + 1);
                self.save_state(&n);
            }
            ("Load State", true) => {
                let n = format!("Quick/Slot {}", self.quick_slot + 1);
                self.load_state(&n);
            }
            ("Load Undo State", true) => {
                self.load_state("Quick/Undo");
            }
            ("Load Redo State", true) => {
                self.load_state("Quick/Redo");
            }
            ("Decrement State Slot", true) => {
                self.quick_slot = (self.quick_slot + QUICK_SLOTS - 1) % QUICK_SLOTS;
                let n = self.quick_slot + 1;
                self.show_message(format!("Selected state slot {}", n));
            }
            ("Increment State Slot", true) => {
                self.quick_slot = (self.quick_slot + 1) % QUICK_SLOTS;
                let n = self.quick_slot + 1;
                self.show_message(format!("Selected state slot {}", n));
            }
            ("Capture Screenshot", true) => {
                self.capture_screenshot();
            }
            ("Fast Forward", p) => {
                if self.session.is_none() || self.movie.mode != MovieMode::Inactive {
                    return;
                }
                self.fast_forwarding = p;
                if let Some(s) = self.session.as_mut() {
                    if !p {
                        s.sys.frame_skip = 0;
                    }
                }
            }
            ("Pause Emulation", true) => {
                if self.session.is_none() {
                    return;
                }
                let m = if self.run_mode == RunMode::Pause { RunMode::Run } else { RunMode::Pause };
                self.set_run_mode(m);
            }
            ("Frame Advance", true) => {
                if self.session.is_some() {
                    self.frame_advance();
                }
            }
            ("Decrease HD Mode 7", true) | ("Increase HD Mode 7", true) => {
                let h = &mut self.settings.emulator.hack;
                if name.starts_with("Decrease") {
                    h.mode7_scale = h.mode7_scale.saturating_sub(1).max(1);
                } else {
                    h.mode7_scale = (h.mode7_scale + 1).min(8);
                }
                let scale = h.mode7_scale;
                self.apply_mode7();
                self.show_message(format!("High-resolution mode 7: {}x", scale));
            }
            ("Toggle Supersampling", true) => {
                let h = &mut self.settings.emulator.hack;
                h.mode7_supersample = !h.mode7_supersample;
                let on = h.mode7_supersample;
                self.apply_mode7();
                self.show_message(if on { "Supersampling enabled" } else { "Supersampling disabled" });
            }
            ("Reset Emulation", true) => self.reset(),
            ("Power Cycle", true) => self.power_cycle(),
            ("Unload Game", true) => self.unload(),
            ("Quit Emulator", true) => self.requests.push(Request::Quit),
            _ => {}
        }
    }

    /// Live update of the HD mode 7 options (bsnes applies these immediately).
    pub fn apply_mode7(&mut self) {
        let cfg = self.settings.configuration();
        if let Some(s) = self.session.as_mut() {
            s.sys.config.ppu.mode7 = cfg.ppu.mode7;
            let mut p = s.sys.config.ppu.clone();
            p.mode7 = cfg.ppu.mode7;
            s.sys.ppu.set_fast_config(&p);
        }
    }

    // ------------------------------------------------------------------ states (states.cpp)

    fn read_states_archive(&self) -> Vec<(String, u64, Vec<u8>)> {
        let mut out = Vec::new();
        let Some(path) = self.state_path() else { return out };
        if self.session.as_ref().map(|s| s.pak).unwrap_or(false) {
            for kind in ["Quick", "Managed"] {
                let dir = path.join(kind);
                if let Ok(rd) = std::fs::read_dir(&dir) {
                    for e in rd.flatten() {
                        let n = e.file_name().to_string_lossy().to_string();
                        if let Some(stem) = n.strip_suffix(".bst") {
                            let ts = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
                            if let Ok(d) = std::fs::read(e.path()) {
                                out.push((format!("{}/{}", kind, stem), ts, d));
                            }
                        }
                    }
                }
            }
            return out;
        }
        let Ok(data) = std::fs::read(&path) else { return out };
        let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(data)) else { return out };
        for i in 0..zip.len() {
            if let Ok(mut f) = zip.by_index(i) {
                let Ok(name) = f.name().map(|n| n.into_owned()) else { continue };
                let Some(stem) = name.strip_suffix(".bst") else { continue };
                let ts = f.last_modified().map(zip_to_unix).unwrap_or(0);
                let mut d = Vec::new();
                if f.read_to_end(&mut d).is_ok() {
                    out.push((stem.to_string(), ts, d));
                }
            }
        }
        out
    }

    fn write_states_archive(&self, entries: &[(String, u64, Vec<u8>)]) -> Result<(), String> {
        let path = self.state_path().ok_or("no game loaded")?;
        if self.session.as_ref().map(|s| s.pak).unwrap_or(false) {
            // pak: one file per state; rewrite the set
            for kind in ["Quick", "Managed"] {
                if let Ok(rd) = std::fs::read_dir(path.join(kind)) {
                    for e in rd.flatten() {
                        let n = e.file_name().to_string_lossy().to_string();
                        let key = format!("{}/{}", kind, n.trim_end_matches(".bst"));
                        if n.ends_with(".bst") && !entries.iter().any(|x| x.0 == key) {
                            let _ = std::fs::remove_file(e.path());
                        }
                    }
                }
            }
            for (name, _, data) in entries {
                let f = path.join(format!("{}.bst", name));
                if let Some(d) = f.parent() {
                    std::fs::create_dir_all(d).map_err(|e| e.to_string())?;
                }
                std::fs::write(&f, data).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        if entries.is_empty() {
            let _ = std::fs::remove_file(&path);
            return Ok(());
        }
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let file = std::fs::File::create(&path).map_err(|e| format!("{}: {}", path.display(), e))?;
        let mut z = zip::ZipWriter::new(file);
        for (name, ts, data) in entries {
            let mut opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            if let Some(dt) = unix_to_zip(*ts) {
                opts = opts.last_modified_time(dt);
            }
            z.start_file(format!("{}.bst", name), opts).map_err(|e| e.to_string())?;
            z.write_all(data).map_err(|e| e.to_string())?;
        }
        z.finish().map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Program::availableStates(type) — type is "Quick/" or "Managed/".
    pub fn available_states(&self, kind: &str) -> Vec<StateInfo> {
        let mut v: Vec<StateInfo> = self
            .read_states_archive()
            .into_iter()
            .filter(|(n, _, _)| n.starts_with(kind))
            .map(|(name, timestamp, _)| StateInfo { name, timestamp })
            .collect();
        v.sort_by(|a, b| a.name.cmp(&b.name));
        v
    }

    pub fn has_state(&self, name: &str) -> bool {
        self.read_states_archive().iter().any(|(n, _, _)| n == name)
    }

    fn load_state_data(&self, name: &str) -> Option<Vec<u8>> {
        let data = self.read_states_archive().into_iter().find(|(n, _, _)| n == name)?.2;
        if data.len() < 12 || u32::from_le_bytes([data[0], data[1], data[2], data[3]]) != STATE_SIGNATURE {
            return None;
        }
        Some(data)
    }

    /// State preview (256x240 RGB555) for the state manager.
    pub fn state_preview(&self, name: &str) -> Option<Vec<u16>> {
        let data = self.load_state_data(name)?;
        let slen = u32::from_le_bytes(data[4..8].try_into().ok()?) as usize;
        let plen = u32::from_le_bytes(data[8..12].try_into().ok()?) as usize;
        let p = bst_payload(data.get(12 + slen..12 + slen + plen)?, 2);
        if p.len() != 256 * 240 * 2 {
            return None;
        }
        Some(p.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect())
    }

    pub fn load_state(&mut self, name: &str) -> bool {
        let prefix = name.rsplit('/').next().unwrap_or(name).to_string();
        let Some(data) = self.load_state_data(name) else {
            self.show_message(format!("[{}] not found", prefix));
            return false;
        };
        if name != "Quick/Undo" {
            self.save_undo_state();
        }
        if name == "Quick/Undo" {
            self.save_redo_state();
        }
        let slen = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let Some(state) = data.get(12..12 + slen) else {
            self.show_message(format!("[{}] is in incompatible format", prefix));
            return false;
        };
        let state = bst_payload(state, 1);
        let ok = self.session.as_mut().map(|s| restore_state(&mut s.sys, &state).is_ok()).unwrap_or(false);
        if !ok {
            self.show_message(format!("[{}] is in incompatible format", prefix));
            return false;
        }
        self.rewind_reset(); //do not allow rewinding past a state load event
        self.show_message(format!("Loaded [{}]", prefix));
        true
    }

    fn preview(&self) -> Vec<u8> {
        let Some(s) = self.session.as_ref() else { return Vec::new() };
        let Some((buf, pitch, width, height)) = &s.screenshot else { return Vec::new() };
        let mut out = Vec::with_capacity(256 * 240 * 2);
        for y in 0..240 {
            let sy = y * height / 240;
            for x in 0..256 {
                let sx = x * width / 256;
                let v = buf.get(sy * pitch + sx).copied().unwrap_or(0);
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        out
    }

    /// A `.bst` file exactly as target-bsnes writes it (`Program::saveState`): signature, RLE
    /// sizes, `Encode::RLE<1>` of the state, `Encode::RLE<2>` of the 256x240 RGB555 preview.
    pub fn state_file(&mut self) -> Option<Vec<u8>> {
        let s = self.session.as_mut()?;
        let state = savestate::bsnes::rle_encode(&portable_state(&mut s.sys), 1);
        let preview = self.preview();
        let preview = if preview.is_empty() { preview } else { savestate::bsnes::rle_encode(&preview, 2) };
        let mut data = Vec::with_capacity(12 + state.len() + preview.len());
        data.extend_from_slice(&STATE_SIGNATURE.to_le_bytes());
        data.extend_from_slice(&(state.len() as u32).to_le_bytes());
        data.extend_from_slice(&(preview.len() as u32).to_le_bytes());
        data.extend_from_slice(&state);
        data.extend_from_slice(&preview);
        Some(data)
    }

    /// Restore a `.bst` file's state (target-bsnes `Program::loadState`, without the undo slot).
    pub fn load_state_file(&mut self, data: &[u8]) -> Result<(), String> {
        if data.len() < 12 || u32::from_le_bytes(data[0..4].try_into().unwrap()) != STATE_SIGNATURE {
            return Err("not a bsnes state file".into());
        }
        let slen = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let state = bst_payload(data.get(12..12 + slen).ok_or("truncated state file")?, 1);
        let s = self.session.as_mut().ok_or("no game loaded")?;
        restore_state(&mut s.sys, &state)
    }

    pub fn save_state(&mut self, name: &str) -> bool {
        let prefix = name.rsplit('/').next().unwrap_or(name).to_string();
        let Some(data) = self.state_file() else { return false };
        let mut entries: Vec<_> = self.read_states_archive().into_iter().filter(|(n, _, _)| n != name).collect();
        entries.push((name.to_string(), now_secs(), data));
        match self.write_states_archive(&entries) {
            Ok(()) => {
                self.show_message(format!("Saved [{}]", prefix));
                true
            }
            Err(e) => {
                self.show_message(format!("Unable to write [{}] to disk: {}", prefix, e));
                false
            }
        }
    }

    fn quiet<F: FnOnce(&mut Self) -> bool>(&mut self, f: F) -> bool {
        let (m, t) = (self.status_message.clone(), self.status_time);
        let r = f(self);
        self.status_message = m;
        self.status_time = t;
        r
    }

    pub fn save_undo_state(&mut self) -> bool {
        self.quiet(|p| p.save_state("Quick/Undo"))
    }

    pub fn save_redo_state(&mut self) -> bool {
        self.quiet(|p| p.save_state("Quick/Redo"))
    }

    pub fn remove_state(&mut self, name: &str) -> bool {
        let entries = self.read_states_archive();
        let before = entries.len();
        let kept: Vec<_> = entries.into_iter().filter(|(n, _, _)| n != name).collect();
        if kept.len() == before {
            return false;
        }
        self.write_states_archive(&kept).is_ok()
    }

    pub fn rename_state(&mut self, from: &str, to: &str) -> bool {
        let mut entries = self.read_states_archive();
        let mut found = false;
        for e in entries.iter_mut() {
            if e.0 == from {
                e.0 = to.to_string();
                found = true;
            }
        }
        found && self.write_states_archive(&entries).is_ok()
    }

    // ------------------------------------------------------------------ rewind (rewind.cpp)

    pub fn rewind_reset(&mut self) {
        self.rewind.rewinding = false;
        self.rewind.counter = 0;
        self.rewind.history.clear();
        self.rewind.frequency = self.settings.rewind.frequency;
        self.rewind.length = self.settings.rewind.length;
    }

    fn rewind_run(&mut self) {
        if self.rewind.frequency == 0 {
            return;
        }
        let Some(s) = self.session.as_mut() else { return };
        if !self.rewind.rewinding {
            self.rewind.counter += 1;
            if self.rewind.counter < self.rewind.frequency {
                return;
            }
            self.rewind.counter = 0;
            // reuse the dropped entry's allocation; entries are kept at their exact size
            let mut state = Vec::new();
            if self.rewind.history.len() as u32 >= self.rewind.length {
                state = self.rewind.history.pop_front().unwrap_or_default();
            }
            s.sys.serialize_into(&mut state);
            state.shrink_to_fit();
            self.rewind.history.push_back(state);
            return;
        }
        if self.rewind.history.is_empty() {
            self.rewind.rewinding = false;
            self.rewind.counter = 0;
            return;
        }
        self.rewind.counter += 1;
        if self.rewind.counter < self.rewind.frequency / 4 {
            return;
        }
        self.rewind.counter = 0;
        let t = self.rewind.history.pop_back().unwrap();
        let _ = s.sys.restore_snapshot(&t);
        if self.rewind.history.is_empty() {
            self.show_message("Rewind history exhausted");
            self.rewind_reset();
        }
    }

    // ------------------------------------------------------------------ movies (movies.cpp)

    pub fn movie_mode_get(&self) -> MovieMode {
        self.movie.mode
    }

    fn movie_mode(&mut self, mode: MovieMode) {
        self.movie.mode = mode;
    }

    /// Program::moviePlay (bsnes .bsv: "BSV1", u32 state size, state, then one int16 per input poll).
    pub fn movie_play(&mut self, path: &Path) {
        let Ok(data) = std::fs::read(path) else {
            self.show_message("Movie format not supported");
            return;
        };
        let mut failed = data.len() < 8 || &data[0..4] != b"BSV1";
        let mut offset = 8;
        if !failed {
            let size = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
            if size > 0 {
                if data.len() - 8 < size {
                    failed = true;
                } else {
                    let ok = self.session.as_mut().map(|s| restore_state(&mut s.sys, &data[8..8 + size]).is_ok()).unwrap_or(false);
                    failed = !ok;
                }
                offset = 8 + size;
            } else if let Some(s) = self.session.as_mut() {
                //entropy can desync movies recorded without save states
                s.sys.config.entropy = snes::random::Entropy::None;
                s.sys.power(false);
            }
        }
        if failed {
            self.show_message("Movie format not supported");
            return;
        }
        let mut t = self.movie.tape.lock().unwrap();
        t.playing = true;
        t.exhausted = false;
        t.values = data[offset..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect();
        drop(t);
        self.movie_mode(MovieMode::Playing);
        self.show_message("Movie playback started");
    }

    /// Program::movieRecord
    pub fn movie_record(&mut self, from_beginning: bool) {
        if self.movie.mode != MovieMode::Inactive {
            return;
        }
        let Some(s) = self.session.as_mut() else { return };
        if from_beginning {
            //entropy can desync movies recorded without save states
            s.sys.config.entropy = snes::random::Entropy::None;
            s.sys.power(false);
            self.movie.state.clear();
        } else {
            self.movie.state = portable_state(&mut s.sys);
        }
        let mut t = self.movie.tape.lock().unwrap();
        t.playing = false;
        t.exhausted = false;
        t.values.clear();
        drop(t);
        self.movie_mode(MovieMode::Recording);
        self.show_message("Movie recording started");
    }

    /// Program::movieStop. When recording, `save_to` is the chosen file (None = dialog cancelled).
    pub fn movie_stop(&mut self, save_to: Option<&Path>) {
        match self.movie.mode {
            MovieMode::Inactive => return,
            MovieMode::Playing => self.show_message("Movie playback stopped"),
            MovieMode::Recording => {
                self.movie_mode(MovieMode::Inactive);
                match save_to {
                    Some(path) => {
                        let mut path = path.to_path_buf();
                        if path.extension().map(|e| e != "bsv").unwrap_or(true) {
                            path.set_extension("bsv");
                        }
                        let mut out = b"BSV1".to_vec();
                        out.extend_from_slice(&(self.movie.state.len() as u32).to_le_bytes());
                        out.extend_from_slice(&self.movie.state);
                        for v in self.movie.tape.lock().unwrap().values.iter() {
                            out.extend_from_slice(&v.to_le_bytes());
                        }
                        match std::fs::write(&path, out) {
                            Ok(()) => self.show_message("Movie recorded"),
                            Err(_) => self.show_message("Movie could not be recorded"),
                        }
                    }
                    None => self.show_message("Movie not recorded"),
                }
            }
        }
        self.movie_mode(MovieMode::Inactive);
        self.movie.state.clear();
        let mut t = self.movie.tape.lock().unwrap();
        t.values.clear();
        t.playing = false;
    }

    // ------------------------------------------------------------------ screenshots (utility.cpp)

    pub fn capture_screenshot(&mut self) -> bool {
        let Some(path) = self.screenshot_path() else { return false };
        let Some(s) = self.session.as_ref() else { return false };
        let Some((buf, pitch, width, height)) = &s.screenshot else { return false };
        let (pitch, mut width, mut height) = (*pitch, *width, *height);
        // RGB555 -> RGB888
        let px = |x: usize, y: usize| -> [u8; 3] {
            let c = buf.get(y * pitch + x).copied().unwrap_or(0) as u32;
            let r = (c >> 10) & 31;
            let g = (c >> 5) & 31;
            let b = c & 31;
            [(r << 3 | r >> 2) as u8, (g << 3 | g >> 2) as u8, (b << 3 | b >> 2) as u8]
        };
        let mut img: Vec<[u8; 3]> = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                img.push(px(x, y));
            }
        }
        //normalize pixel aspect ratio to 1:1
        if (width == 512 && height == 240) || (width == 256 && height == 480) {
            let (ow, oh) = (512, 480);
            let mut out = Vec::with_capacity(ow * oh);
            for y in 0..oh {
                for x in 0..ow {
                    out.push(img[(y * height / oh) * width + x * width / ow]);
                }
            }
            img = out;
            width = ow;
            height = oh;
        }
        let mut top = 0;
        if !self.settings.video.overscan {
            if height == 240 {
                top = 8;
                height -= 16;
            } else if height == 480 {
                top = 16;
                height -= 32;
            }
        }
        let rows: Vec<&[[u8; 3]]> = (0..height).map(|y| &img[(top + y) * width..(top + y + 1) * width]).collect();
        let name = path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        match write_bmp(&path, width, &rows) {
            Ok(()) => {
                self.show_message(format!("Captured screenshot [{}]", name));
                true
            }
            Err(e) => {
                self.show_message(format!("Failed to capture screenshot: {}", e));
                false
            }
        }
    }

    // ------------------------------------------------------------------ cheats (tools/cheat-editor.cpp)

    pub fn load_cheats(&mut self) {
        self.cheats.clear();
        if let Some(path) = self.cheat_path() {
            if let Ok(text) = std::fs::read_to_string(path) {
                let doc = snes::bml::unserialize(&text);
                for c in doc.find("cheat") {
                    self.cheats.push(Cheat { name: c.at("name"), code: c.at("code"), enable: c.get("enable").is_some() });
                }
            }
        }
        self.cheats.sort_by(|a, b| a.name.cmp(&b.name));
        self.synchronize_cheats();
    }

    pub fn save_cheats(&mut self) {
        let Some(path) = self.cheat_path() else { return };
        let mut doc = String::new();
        for c in &self.cheats {
            doc += "cheat\n";
            doc += &format!("  name: {}\n", c.name);
            doc += &format!("  code: {}\n", c.code);
            if c.enable {
                doc += "  enable\n";
            }
            doc += "\n";
        }
        if doc.is_empty() {
            let _ = std::fs::remove_file(path);
        } else {
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(path, doc);
        }
    }

    /// CheatEditor::synchronizeCodes
    pub fn synchronize_cheats(&mut self) {
        let mut codes = Vec::new();
        if self.settings.emulator.cheats_enable {
            for c in &self.cheats {
                if c.enable {
                    codes.push(c.code.clone());
                }
            }
        }
        if let Some(s) = self.session.as_mut() {
            s.sys.set_cheats(&codes);
        }
    }

    /// CheatDatabase::findCheats: (game name, [(description, code)]) for the loaded game.
    pub fn find_database_cheats(&self) -> Option<(String, Vec<(String, String)>)> {
        let s = self.session.as_ref()?;
        let sha = s.sys.cart.sha256.clone();
        let gb_sha = String::new();
        let doc = snes::bml::unserialize(CHEAT_DATABASE);
        for game in doc.find("cartridge") {
            let h = game.at("sha256");
            if h != sha && (gb_sha.is_empty() || h != gb_sha) {
                continue;
            }
            let mut list = Vec::new();
            for cheat in game.find("cheat") {
                //convert old cheat format (address/data and address/compare/data) to address=data / address=compare?data
                let codes: Vec<String> = cheat
                    .at("code")
                    .split('+')
                    .map(|c| {
                        let c = c.trim().to_string();
                        let c = c.replacen('/', "=", 1);
                        c.replacen('/', "?", 1)
                    })
                    .collect();
                list.push((cheat.at("description"), codes.join("+")));
            }
            return Some((game.at("name"), list));
        }
        None
    }

    // ------------------------------------------------------------------ cheat finder (tools/cheat-finder.cpp)

    fn finder_read(&mut self, size: u32, address: u32) -> u32 {
        let Some(s) = self.session.as_mut() else { return 0 };
        let mut v = 0;
        for i in 0..=size {
            v |= (s.sys.bus_peek(address.wrapping_add(i) & 0xffffff, 0) as u32) << (i * 8);
        }
        v
    }

    fn finder_skip(address: u32, span_all: bool) -> bool {
        if (address & 0x40e000) == 0x000000 || (address & 0x40e000) == 0x002000 || (address & 0x40e000) == 0x004000 {
            return true;
        }
        !span_all && !(0x7e0000..=0x7fffff).contains(&address)
    }

    /// CheatFinder::eventScan. size: 0=byte 1=word 2=long; mode: 0 "=",1 "!=",2 ">=",3 "<=",4 ">",5 "<".
    pub fn finder_scan(&mut self, size: u32, mode: u32, span_all: bool, value: u32) {
        let data = value & [0xff, 0xffff, 0xffffff][size.min(2) as usize];
        let compare = |x: u32| match mode {
            0 => x == data,
            1 => x != data,
            2 => x >= data,
            3 => x <= data,
            4 => x > data,
            _ => x < data,
        };
        if self.finder.is_empty() {
            let mut result = Vec::new();
            for address in 0..(1u32 << 24) {
                if Self::finder_skip(address, span_all) {
                    continue;
                }
                let v = self.finder_read(size, address);
                if compare(v) {
                    result.push(Candidate { address, value: v, size });
                    if result.len() >= 4096 {
                        break;
                    }
                }
            }
            self.finder = result;
        } else {
            let old = std::mem::take(&mut self.finder);
            let mut result = Vec::new();
            for c in old {
                if Self::finder_skip(c.address, span_all) {
                    continue;
                }
                let v = self.finder_read(size, c.address);
                if compare(v) {
                    result.push(Candidate { address: c.address, value: v, size });
                    if result.len() >= 4096 {
                        break;
                    }
                }
            }
            self.finder = result;
        }
    }

    /// Codes for a finder candidate (CheatFinder onActivate).
    pub fn finder_code(c: &Candidate) -> String {
        let mut parts = Vec::new();
        for i in 0..=c.size {
            parts.push(format!("{:06x}={:02x}", c.address + i, (c.value >> (i * 8)) & 0xff));
        }
        parts.join("+")
    }
}

/// Program::hackPatchMemory
fn hack_patch_memory(slot: &mut GameSlot) {
    if slot.title == "Satellaview BS-X" && slot.program.len() >= 0x100000 {
        //disable limited play check for BS Memory flash cartridges
        for a in [0x4a9b, 0x4d6d, 0x4ded, 0x4e9a] {
            if slot.program[a] == 0x10 {
                slot.program[a] = 0x80;
            }
        }
    }
}

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn zip_to_unix(t: zip::DateTime) -> u64 {
    let days = days_from_civil(t.year() as i64, t.month() as i64, t.day() as i64);
    (days * 86400 + t.hour() as i64 * 3600 + t.minute() as i64 * 60 + t.second() as i64).max(0) as u64
}

fn unix_to_zip(ts: u64) -> Option<zip::DateTime> {
    let secs = ts as i64;
    let z = secs.div_euclid(86400) + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    let rem = secs.rem_euclid(86400);
    zip::DateTime::from_date_and_time(y as u16, m as u8, d as u8, (rem / 3600) as u8, (rem % 3600 / 60) as u8, (rem % 60) as u8).ok()
}

/// Encode::BMP::create (24-bit, bottom-up).
fn write_bmp(path: &Path, width: usize, rows: &[&[[u8; 3]]]) -> std::io::Result<()> {
    let height = rows.len();
    let row_size = (width * 3 + 3) & !3;
    let size = 54 + row_size * height;
    let mut v = Vec::with_capacity(size);
    v.extend_from_slice(b"BM");
    v.extend_from_slice(&(size as u32).to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&54u32.to_le_bytes());
    v.extend_from_slice(&40u32.to_le_bytes());
    v.extend_from_slice(&(width as i32).to_le_bytes());
    v.extend_from_slice(&(height as i32).to_le_bytes());
    v.extend_from_slice(&1u16.to_le_bytes());
    v.extend_from_slice(&24u16.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&((row_size * height) as u32).to_le_bytes());
    v.extend_from_slice(&2835u32.to_le_bytes());
    v.extend_from_slice(&2835u32.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    v.extend_from_slice(&0u32.to_le_bytes());
    for row in rows.iter().rev() {
        let start = v.len();
        for p in row.iter() {
            v.extend_from_slice(&[p[2], p[1], p[0]]);
        }
        while v.len() - start < row_size {
            v.push(0);
        }
    }
    if let Some(d) = path.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    std::fs::write(path, v)
}

/// Local time zone offset in seconds (for state timestamps).
pub fn local_offset() -> i64 {
    unsafe {
        let t: libc::time_t = now_secs() as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

/// Tests: the folder with the developer's copies of the console boot ROMs, which are not part
/// of the repository (`testdata` is gitignored). A test that loads a game is skipped without it.
#[cfg(test)]
pub fn test_firmware_dir() -> Option<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/firmware");
    if dir.join("ipl.rom").is_file() {
        Some(dir)
    } else {
        eprintln!("SKIPPED: {} missing", dir.join("ipl.rom").display());
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROM: &str = "../../testdata/peterlemon/PPU/Mode7/StarWars/StarWars.sfc";

    fn setup(name: &str) -> Option<(Program, PathBuf)> {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(ROM);
        if !src.exists() {
            eprintln!("SKIPPED: {} missing", src.display());
            return None;
        }
        let firmware = test_firmware_dir()?;
        let dir = std::env::temp_dir().join(format!("bsnes-program-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("game.sfc");
        std::fs::copy(&src, &rom).unwrap();
        let mut s = Settings::default();
        s.ephemeral = true;
        s.emulator.hack.entropy = "None".into();
        let mut p = Program::new(s);
        p.user_firmware_dir = Some(firmware);
        p.load(&rom, None, None, None).unwrap();
        Some((p, dir))
    }

    #[test]
    fn a_missing_boot_rom_says_where_to_put_it() {
        // needs no boot ROM and no test ROM: any image gets as far as the check
        let dir = std::env::temp_dir().join(format!("bsnes-program-noboot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("game.sfc");
        let mut image = vec![0u8; 0x8000];
        image[0x7fc0..0x7fd5].copy_from_slice(b"NO BOOT ROM TEST     ");
        image[0x7fd5] = 0x20;
        image[0x7ffd] = 0x80;
        std::fs::write(&rom, &image).unwrap();
        let mut s = Settings::default();
        s.ephemeral = true;
        let mut p = Program::new(s);
        // nothing supplied anywhere: the error names the file and the places it may go
        let e = p.load(&rom, None, None, None).unwrap_err();
        assert!(e.starts_with("Missing boot ROM: ipl.rom (the boot ROM of the S-SMP sound processor, 64 bytes)."), "{e}");
        assert!(e.contains("next to the game") && e.contains("--firmware"), "{e}");
        assert!(p.session.is_none());
        // with the user's folder known (as when the application runs), the error points at it
        let user = dir.join("Firmware folder");
        p.user_firmware_dir = Some(user.clone());
        let e = p.load(&rom, None, None, None).unwrap_err();
        assert!(e.contains(&format!("Put the file in {} (Help > Open Firmware Folder opens it)", user.display())), "{e}");
        // a file of the wrong size is refused as such, not reported as missing
        std::fs::create_dir_all(&user).unwrap();
        std::fs::write(user.join("ipl.rom"), [0u8; 63]).unwrap();
        let e = p.load(&rom, None, None, None).unwrap_err();
        assert_eq!(e, "ipl.rom must be 64 bytes, the file supplied has 63");
        // a file of the right size (made-up contents) in the user's folder is accepted
        std::fs::write(user.join("ipl.rom"), [0u8; 64]).unwrap();
        p.load(&rom, None, None, None).unwrap();
        assert!(p.session.is_some());
        p.unload();
        let _ = std::fs::remove_dir_all(dir);
    }

    fn frame_hash(p: &Program) -> u64 {
        let s = p.session.as_ref().unwrap();
        let mut h: u64 = 0xcbf29ce484222325;
        for &v in s.screenshot.as_ref().unwrap().0.iter() {
            h = (h ^ v as u64).wrapping_mul(0x100000001b3);
        }
        h
    }

    fn run(p: &mut Program, n: usize) {
        let mut a = Vec::new();
        for _ in 0..n {
            p.run(&mut a);
        }
    }

    #[test]
    fn quick_and_managed_states() {
        let Some((mut p, dir)) = setup("states") else { return };
        run(&mut p, 300);
        assert!(p.save_state("Quick/Slot 1"));
        let h1 = frame_hash(&p);
        run(&mut p, 120);
        assert_ne!(frame_hash(&p), h1);
        assert!(p.save_state("Managed/Boss fight"));
        assert!(dir.join("game.bsz").exists(), "states live in <game>.bsz");
        assert_eq!(p.available_states("Quick/").len(), 1);
        assert_eq!(p.available_states("Managed/").len(), 1);
        // preview is a 256x240 picture
        assert_eq!(p.state_preview("Quick/Slot 1").unwrap().len(), 256 * 240);
        // load slot 1 -> undo state is written; the emulation continues exactly. (The state is in
        // bsnes's format: like bsnes, a load re-primes the fast PPU's line caches, so only the
        // frame right after the load may be painted differently.)
        assert!(p.load_state("Quick/Slot 1"));
        assert!(p.has_state("Quick/Undo"));
        run(&mut p, 2);
        let mut q = setup("states2").unwrap().0;
        run(&mut q, 302);
        assert_eq!(frame_hash(&p), frame_hash(&q), "state restores the exact emulation");
        // undo the load -> redo state exists
        assert!(p.load_state("Quick/Undo"));
        assert!(p.has_state("Quick/Redo"));
        // rename / remove
        assert!(p.rename_state("Managed/Boss fight", "Managed/Final boss"));
        assert_eq!(p.available_states("Managed/")[0].name, "Managed/Final boss");
        assert!(p.remove_state("Managed/Final boss"));
        assert!(p.available_states("Managed/").is_empty());
        assert!(!p.load_state("Managed/Nope"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn movie_from_beginning_uses_bsnes_bsv_layout() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/peterlemon/INPUT/ControllerLatency/ControllerLatency.sfc");
        if !src.exists() {
            return;
        }
        let Some(firmware) = test_firmware_dir() else { return };
        let dir = std::env::temp_dir().join(format!("bsnes-program-moviebsv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("game.sfc");
        std::fs::copy(&src, &rom).unwrap();
        let mut s = Settings::default();
        s.ephemeral = true;
        let mut p = Program::new(s);
        p.user_firmware_dir = Some(firmware);
        p.load(&rom, None, None, None).unwrap();
        p.movie_record(true);
        let mut a = Vec::new();
        for f in 0..120 {
            let mut st = snes::InputState::default();
            if (30..60).contains(&f) {
                st.ports[0][snes::controller::gamepad::B] = 1;
            }
            p.scripted_input = Some(st);
            p.run(&mut a);
        }
        let end = frame_hash(&p);
        let file = dir.join("m.bsv");
        p.movie_stop(Some(&file));
        let data = std::fs::read(&file).unwrap();
        assert_eq!(&data[0..4], b"BSV1");
        assert_eq!(u32::from_le_bytes(data[4..8].try_into().unwrap()), 0, "recorded from power-on: no state");
        let polls = (data.len() - 8) / 2;
        assert!(polls > 100, "one int16 per controller poll ({} polls)", polls);
        assert!(data[8..].chunks_exact(2).any(|c| i16::from_le_bytes([c[0], c[1]]) == 1), "the B presses were recorded");
        // play back with no live input: identical result
        p.movie_play(&file);
        for _ in 0..120 {
            p.scripted_input = Some(snes::InputState::default());
            p.run(&mut a);
        }
        assert_eq!(frame_hash(&p), end, "playback reproduces the input");
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Plays a movie recorded by the original C++ bsnes (its libretro core driven by a harness that
    /// logs every inputPoll value in .bsv layout and dumps its final XRGB8888 frame) and checks the
    /// port reproduces that frame. Runs only when BSNES_REFERENCE_MOVIE=<dir> points at
    /// `bsnes.bsv` + `bsnes.rgb` (u32 width, u32 height, pixels), recorded on BSNES_REFERENCE_ROM
    /// (default ControllerLatency.sfc) for BSNES_REFERENCE_FRAMES frames (default 240).
    #[test]
    fn plays_a_movie_recorded_by_cpp_bsnes() {
        let Ok(refdir) = std::env::var("BSNES_REFERENCE_MOVIE") else { return };
        let refdir = PathBuf::from(refdir);
        let frames: usize = std::env::var("BSNES_REFERENCE_FRAMES").ok().and_then(|f| f.parse().ok()).unwrap_or(240);
        let src = std::env::var("BSNES_REFERENCE_ROM").map(PathBuf::from).unwrap_or_else(|_| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../testdata/peterlemon/INPUT/ControllerLatency/ControllerLatency.sfc")
        });
        let dir = std::env::temp_dir().join(format!("bsnes-program-cppmovie-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("game.sfc");
        std::fs::copy(&src, &rom).unwrap();
        let mut s = Settings::default();
        s.ephemeral = true;
        let mut p = Program::new(s);
        p.user_firmware_dir = test_firmware_dir();
        p.load(&rom, None, None, None).unwrap();
        p.movie_play(&refdir.join("bsnes.bsv"));
        assert_eq!(p.movie_mode_get(), MovieMode::Playing);
        let total = p.movie.tape.lock().unwrap().values.len();
        let hashes: Vec<String> = std::fs::read_to_string(refdir.join("hashes.txt")).map(|t| t.lines().map(String::from).collect()).unwrap_or_default();
        let mut first_diff = None;
        let mut port_hashes = Vec::new();
        let mut a = Vec::new();
        for f in 0..frames {
            p.scripted_input = Some(snes::InputState::default());
            p.run(&mut a);
            if let Some(want) = hashes.get(f) {
                let (_, _, rgb) = crate::video::render_rgb(p.session.as_ref().unwrap(), &p.settings);
                let mut hs: u64 = 0xcbf29ce484222325;
                for c in rgb.chunks_exact(3) {
                    hs = (hs ^ ((c[0] as u64) << 16 | (c[1] as u64) << 8 | c[2] as u64)).wrapping_mul(0x100000001b3);
                }
                port_hashes.push(format!("{:016x}", hs));
                if format!("{:016x}", hs) != *want && first_diff.is_none() {
                    first_diff = Some(f);
                    crate::video::write_png(&refdir.join(format!("port-{}.png", f)), 256, 224, &rgb).ok();
                }
            }
        }
        eprintln!("first frame differing from bsnes: {:?}", first_diff);
        assert_eq!(first_diff, None, "every frame matches bsnes (hashes.txt)");
        std::fs::write(refdir.join("port-hashes.txt"), port_hashes.join("\n") + "\n").ok();
        let left = p.movie.tape.lock().unwrap().values.len();
        eprintln!("consumed {} of {} polls", total - left, total);
        assert_eq!(left, 0, "same number of input polls as bsnes");
        let r = std::fs::read(refdir.join("bsnes.rgb")).unwrap();
        let rw = u32::from_le_bytes(r[0..4].try_into().unwrap()) as usize;
        let rh = u32::from_le_bytes(r[4..8].try_into().unwrap()) as usize;
        let (w, h, rgb) = crate::video::render_rgb(p.session.as_ref().unwrap(), &p.settings);
        assert_eq!((w, h), (rw, rh), "frame size");
        // both frontends build the same palette (luminance 100%, saturation 100%, gamma 150%)
        let mut differ = Vec::new();
        for i in 0..w * h {
            let c = u32::from_le_bytes(r[8 + i * 4..12 + i * 4].try_into().unwrap()) & 0xffffff;
            let o = (rgb[i * 3] as u32) << 16 | (rgb[i * 3 + 1] as u32) << 8 | rgb[i * 3 + 2] as u32;
            if c != o {
                differ.push((i % w, i / w, o, c));
            }
        }
        crate::video::write_png(&refdir.join("port.png"), w, h, &rgb).unwrap();
        let colors: std::collections::HashSet<_> = rgb.chunks_exact(3).collect();
        eprintln!("{} of {} pixels differ, {} colors; first: {:x?}", differ.len(), w * h, colors.len(), differ.iter().take(4).collect::<Vec<_>>());
        assert!(differ.is_empty(), "final frame matches bsnes");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn rgb_hash(p: &Program) -> String {
        let (_, _, rgb) = crate::video::render_rgb(p.session.as_ref().unwrap(), &p.settings);
        let mut hs: u64 = 0xcbf29ce484222325;
        for c in rgb.chunks_exact(3) {
            hs = (hs ^ ((c[0] as u64) << 16 | (c[1] as u64) << 8 | c[2] as u64)).wrapping_mul(0x100000001b3);
        }
        format!("{:016x}", hs)
    }

    /// Save states exchanged with the original C++ bsnes (its libretro core, driven by a harness
    /// that saves after N frames and logs the next frames' XRGB hashes). Runs only when
    /// BSNES_REFERENCE_STATES=<dir> holds `<name>.state` + `<name>.after.txt` (saved at frame
    /// BSNES_REFERENCE_FRAMES, default 300, from power-on without input, entropy None) for
    /// BSNES_REFERENCE_ROM, plus optionally `<name>.self.txt` (bsnes loading that state). Writes `<name>.port.state` + `<name>.port.after.txt` for the reverse
    /// check (bsnes loads the port's state).
    #[test]
    fn save_states_interchange_with_cpp_bsnes() {
        let Ok(refdir) = std::env::var("BSNES_REFERENCE_STATES") else { return };
        let refdir = PathBuf::from(refdir);
        let rom_src = PathBuf::from(std::env::var("BSNES_REFERENCE_ROM").expect("BSNES_REFERENCE_ROM"));
        let name = rom_src.file_stem().unwrap().to_string_lossy().into_owned();
        let frames: usize = std::env::var("BSNES_REFERENCE_FRAMES").ok().and_then(|f| f.parse().ok()).unwrap_or(300);
        let dir = std::env::temp_dir().join(format!("bsnes-program-cppstate-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join(format!("game.{}", rom_src.extension().unwrap().to_string_lossy()));
        if rom_src.is_dir() {
            // a game pak folder (manifest.bml + files), e.g. `<name>.sfc/`
            std::os::unix::fs::symlink(&rom_src, &rom).unwrap();
        } else {
            std::fs::copy(&rom_src, &rom).unwrap();
        }
        // the game's MSU-1 files (`<name>.msu`, `<name>-N.pcm`) go along with it
        for entry in std::fs::read_dir(rom_src.parent().unwrap()).unwrap().flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if let Some(rest) = file.strip_prefix(name.as_str()) {
                if rest == ".msu" || (rest.starts_with('-') && rest.ends_with(".pcm")) {
                    std::os::unix::fs::symlink(entry.path(), dir.join(format!("game{}", rest))).unwrap();
                }
            }
        }
        // BSNES_REFERENCE_ACCURATE_PPU=1: use the cycle-based PPU (bsnes_ppu_fast=OFF in bsnes)
        let accurate = std::env::var("BSNES_REFERENCE_ACCURATE_PPU").is_ok_and(|v| v == "1");
        let fresh = || {
            let mut st = Settings::default();
            st.ephemeral = true;
            if accurate {
                st.emulator.hack.ppu_fast = false;
            }
            // BSNES_REFERENCE_PREFER_HLE: coprocessor HLE (bsnes_coprocessor_prefer_hle=ON)
            if std::env::var("BSNES_REFERENCE_PREFER_HLE").is_ok() {
                st.emulator.hack.coprocessor_prefer_hle = true;
            }
            let mut p = Program::new(st);
            p.user_firmware_dir = test_firmware_dir();
            // BSNES_REFERENCE_SLOT: a slot cartridge (BS Memory, Sufami Turbo) for the ROM's board
            let slot = std::env::var("BSNES_REFERENCE_SLOT").ok().map(PathBuf::from);
            p.load(&rom, slot.as_deref(), None, None).unwrap();
            let s = p.session.as_mut().unwrap();
            s.sys.config.entropy = snes::random::Entropy::None;
            s.sys.power(false);
            p
        };
        let run = |p: &mut Program, n: usize| -> Vec<String> {
            let mut a = Vec::new();
            (0..n)
                .map(|_| {
                    p.scripted_input = Some(snes::InputState::default());
                    p.run(&mut a);
                    if !accurate {
                        return rgb_hash(p);
                    }
                    // bsnes's accurate PPU always outputs 512x448 (lowres pixels doubled,
                    // progressive lines doubled): hash the port's frame at that size
                    let (w, h, rgb) = crate::video::render_rgb(p.session.as_ref().unwrap(), &p.settings);
                    let (sx, sy) = (512 / w.max(1), 448 / h.max(1));
                    let mut hs: u64 = 0xcbf29ce484222325;
                    for y in 0..h * sy {
                        for x in 0..w * sx {
                            let c = &rgb[((y / sy) * w + x / sx) * 3..][..3];
                            hs = (hs ^ ((c[0] as u64) << 16 | (c[1] as u64) << 8 | c[2] as u64)).wrapping_mul(0x100000001b3);
                        }
                    }
                    format!("{:016x}", hs)
                })
                .collect()
        };
        let reference = std::fs::read(refdir.join(format!("{}.state", name))).unwrap();
        let read_hashes = |file: String| -> Option<Vec<String>> {
            std::fs::read_to_string(refdir.join(file)).ok().map(|t| t.lines().map(String::from).collect())
        };
        let after = read_hashes(format!("{}.after.txt", name)).unwrap();
        // bsnes itself loading the same state: a load re-primes the fast PPU's line caches, so the
        // first frame after any load can differ from the uninterrupted run (in bsnes as here)
        let loaded = read_hashes(format!("{}.self.txt", name)).unwrap_or_else(|| after.clone());

        // 1. the port's own state at the same frame, byte for byte against bsnes's
        let mut p = fresh();
        run(&mut p, frames);
        let ours = p.session.as_mut().unwrap().sys.serialize_bsnes().expect("bsnes-format state");
        eprintln!("state sizes: port {} bsnes {}", ours.len(), reference.len());
        let diffs: Vec<usize> = (0..ours.len().min(reference.len())).filter(|&i| ours[i] != reference[i]).collect();
        eprintln!("{} bytes differ; first offsets {:?}", diffs.len(), &diffs[..diffs.len().min(24)]);
        std::fs::write(refdir.join(format!("{}.port.state", name)), &ours).unwrap();
        let ours_after = run(&mut p, after.len());
        std::fs::write(refdir.join(format!("{}.port.after.txt", name)), ours_after.join("\n") + "\n").unwrap();
        assert_eq!(ours.len(), reference.len(), "same state size as bsnes (bsnes rejects any other)");

        // 2. bsnes's state loaded here continues exactly like bsnes did
        let mut q = fresh();
        run(&mut q, 10);
        q.session.as_mut().unwrap().sys.unserialize_bsnes(&reference).expect("bsnes state loads");
        let got = run(&mut q, after.len());
        let first = got.iter().zip(loaded.iter()).position(|(a, b)| a != b);
        eprintln!("after loading bsnes's state: first differing frame {:?} of {}", first, loaded.len());
        assert_eq!(first, None, "frames after loading the bsnes state match bsnes loading it");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn rewind_steps_back() {
        let Some((mut p, dir)) = setup("rewind") else { return };
        p.settings.rewind.frequency = 10;
        p.rewind_reset();
        run(&mut p, 100);
        assert!(p.rewind.history.len() >= 9);
        let before = p.rewind.history.len();
        p.hotkey("Rewind", true);
        run(&mut p, 10);
        assert!(p.rewind.history.len() < before, "rewinding consumes history");
        p.hotkey("Rewind", false);
        assert!(!p.rewind.rewinding);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Manual benchmark (`cargo test --release -p bsnes snapshot_bench -- --ignored --nocapture`):
    /// run-ahead + rewind on BSNES_BENCH_ROM (default: the test ROM) for BSNES_BENCH_FRAMES
    /// frames; prints fps, a digest of every presented frame, the final state's digest and the
    /// rewind history's heap use, so runs of different builds can be compared.
    #[test]
    #[ignore]
    fn snapshot_bench() {
        let rom_src = std::env::var("BSNES_BENCH_ROM").map(PathBuf::from).unwrap_or_else(|_| Path::new(env!("CARGO_MANIFEST_DIR")).join(ROM));
        let frames: usize = std::env::var("BSNES_BENCH_FRAMES").ok().and_then(|f| f.parse().ok()).unwrap_or(1500);
        let run_ahead: u32 = std::env::var("BSNES_BENCH_RUN_AHEAD").ok().and_then(|f| f.parse().ok()).unwrap_or(1);
        let rewind: u32 = std::env::var("BSNES_BENCH_REWIND").ok().and_then(|f| f.parse().ok()).unwrap_or(10);
        let dir = std::env::temp_dir().join(format!("bsnes-program-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("game.sfc");
        std::fs::copy(&rom_src, &rom).unwrap();
        let mut s = Settings::default();
        s.ephemeral = true;
        s.emulator.hack.entropy = "None".into();
        s.emulator.run_ahead_frames = run_ahead;
        s.rewind.frequency = rewind;
        let mut p = Program::new(s);
        p.user_firmware_dir = test_firmware_dir();
        p.load(&rom, None, None, None).unwrap();
        p.rewind_reset();
        let mut a = Vec::new();
        let mut digest: u64 = 0xcbf29ce484222325;
        let start = std::time::Instant::now();
        for _ in 0..frames {
            p.run(&mut a);
            digest = (digest ^ frame_hash(&p)).wrapping_mul(0x100000001b3);
        }
        let elapsed = start.elapsed();
        let state = p.session.as_mut().unwrap().sys.serialize();
        let mut sh: u64 = 0xcbf29ce484222325;
        for &b in &state {
            sh = (sh ^ b as u64).wrapping_mul(0x100000001b3);
        }
        if let Ok(path) = std::env::var("BSNES_BENCH_STATE") {
            std::fs::write(path, &state).unwrap();
        }
        let history: usize = p.rewind.history.iter().map(|v| v.capacity()).sum();
        eprintln!(
            "bench: {} frames in {:.2?} ({:.1} fps); frames digest {:016x}; state {} bytes digest {:016x}; rewind {} entries, {} KiB",
            frames,
            elapsed,
            frames as f64 / elapsed.as_secs_f64(),
            digest,
            state.len(),
            sh,
            p.rewind.history.len(),
            history / 1024
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn movie_record_and_play() {
        let Some((mut p, dir)) = setup("movie") else { return };
        run(&mut p, 10);
        p.movie_record(false);
        assert_eq!(p.movie_mode_get(), MovieMode::Recording);
        run(&mut p, 40);
        let end = frame_hash(&p);
        let file = dir.join("test.bsv");
        p.movie_stop(Some(&file));
        assert!(file.exists());
        run(&mut p, 20);
        p.movie_play(&file);
        assert_eq!(p.movie_mode_get(), MovieMode::Playing);
        run(&mut p, 40);
        assert_eq!(frame_hash(&p), end, "playback reproduces the recording");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn run_ahead_keeps_timeline() {
        let Some((mut p, dir)) = setup("runahead") else { return };
        let mut q = setup("runahead2").unwrap().0;
        p.settings.emulator.run_ahead_frames = 2;
        run(&mut p, 50);
        run(&mut q, 52);
        // run-ahead shows the frame `n` ahead of the real timeline
        assert_eq!(frame_hash(&p), frame_hash(&q));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn cheats_screenshot_and_finder() {
        let Some((mut p, dir)) = setup("cheats") else { return };
        run(&mut p, 5);
        p.cheats.push(Cheat { name: "test".into(), code: "7e0100=42".into(), enable: true });
        p.synchronize_cheats();
        p.save_cheats();
        assert!(dir.join("game.cht").exists());
        run(&mut p, 2);
        assert_eq!(p.session.as_ref().unwrap().sys.cpu.wram[0x100], 0x42);
        p.load_cheats();
        assert_eq!(p.cheats.len(), 1);
        // cheat finder: WRAM byte search
        p.finder_scan(0, 0, false, 0x42);
        assert!(p.finder.iter().any(|c| c.address == 0x7e0100));
        p.finder_scan(0, 0, false, 0x42);
        assert!(p.finder.iter().all(|c| c.value == 0x42));
        assert_eq!(Program::finder_code(&Candidate { address: 0x7e0100, value: 0x1234, size: 1 }), "7e0100=34+7e0101=12");
        // screenshot
        assert!(p.capture_screenshot());
        let bmp = dir.join("game-001.bmp");
        let data = std::fs::read(&bmp).unwrap();
        assert_eq!(&data[0..2], b"BM");
        assert_eq!(i32::from_le_bytes(data[18..22].try_into().unwrap()), 256);
        assert_eq!(i32::from_le_bytes(data[22..26].try_into().unwrap()), 224);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn fast_forward_skips_rendering() {
        let Some((mut p, dir)) = setup("ff") else { return };
        run(&mut p, 5);
        p.hotkey("Fast Forward", true);
        let mut a = Vec::new();
        p.run(&mut a);
        let s = p.session.as_ref().unwrap();
        assert_eq!(s.sys.frame_skip, 9);
        p.hotkey("Fast Forward", false);
        assert_eq!(p.session.as_ref().unwrap().sys.frame_skip, 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
