//! The GUI. Port of target-bsnes `presentation/*` (main window, menus, status bar),
//! `settings/*` (settings window), `tools/*` (tools window) and the about dialogs, on egui.

use crate::drivers;
use crate::audio::{self, AudioConfig, AudioOutput};
use crate::input::{self, InputType, BINDING_LIMIT};
use crate::loader::{self, Kind};
use crate::program::{Program, Request, RunMode, MovieMode, QUICK_SLOTS};
use crate::settings::{self, Settings};
use crate::video::{self, Video};
use snes::controller::DeviceId;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SettingsTab {
    Video,
    Audio,
    Input,
    Hotkeys,
    Paths,
    Emulator,
    Enhancements,
    Compatibility,
    Drivers,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ToolsTab {
    CheatFinder,
    CheatEditor,
    StateManager,
    ManifestViewer,
}

/// What a pending "press a key" capture assigns to.
#[derive(Clone, Debug)]
enum Capture {
    Mapping { port: usize, device: usize, mapping: usize, slot: usize },
    Turbo { port: usize, device: usize, mapping: usize, slot: usize },
    Hotkey { index: usize, slot: usize },
}

struct ShaderSlot {
    choice_name: String,
    pipeline: Option<shaders::Pipeline>,
    error: Option<String>,
}

pub struct BsnesApp {
    program: Program,
    /// ruby drivers in use (Settings > Drivers "Active driver") and the combo selections
    active_video: String,
    active_audio: String,
    active_input: String,
    driver_choice: [String; 3],
    /// a driver change waiting for the "incompatible drivers" question (0 video, 1 audio, 2 input)
    driver_confirm: Option<usize>,
    /// hiro MessageDialog: (title, text)
    message: Option<(String, String)>,
    video: Video,
    audio: Option<AudioOutput>,
    audio_key: String,
    /// the frame for shader None/Blur, drawn by the Metal renderer (metal::FrameImage)
    frame: crate::metal::SharedFrame,
    shader: Arc<Mutex<ShaderSlot>>,
    shader_frame: Arc<Mutex<(Vec<u32>, u32, u32)>>,
    /// EDR headroom of the window's screen (current, potential), from the host
    edr: (f32, f32),
    samples: Vec<i16>,
    next_frame: Instant,
    fullscreen: bool,
    pseudo_fullscreen: bool,
    mouse_captured: bool,
    // windows
    settings_open: bool,
    settings_tab: SettingsTab,
    tools_open: bool,
    tools_tab: ToolsTab,
    about_bsnes: bool,
    about_sameboy: bool,
    database: Option<(String, Vec<(String, String, bool)>)>,
    // input capture
    capture: Option<(Capture, input::Physical, Instant)>,
    input_port: usize,
    input_device: usize,
    // tools state
    cheat_name: String,
    cheat_code: String,
    cheat_selected: Option<usize>,
    finder_size: u32,
    finder_mode: u32,
    finder_span: u32,
    finder_value: String,
    state_kind: usize,
    state_selected: Option<String>,
    state_name: String,
    state_preview: Option<(String, egui::TextureHandle)>,
    // pending modal: unverified game warning
    pending_load: Option<PathBuf>,
    mouse_delta: (f32, f32),
    initial: Option<(PathBuf, Option<PathBuf>, Option<PathBuf>)>,
    /// automation: (frames, screenshot path, window to open)
    test: Option<(u64, Option<PathBuf>, Option<String>)>,
    test_requested: bool,
    test_done: Arc<std::sync::atomic::AtomicBool>,
    screensaver: crate::screensaver::ScreenSaver,
    /// Program::load slot-cartridge prompt; None = native file dialog (tests inject one)
    slot_prompt: Option<Arc<dyn Fn(snes::platform::PathId) -> Option<snes::platform::GameSlot> + Send + Sync>>,
    /// false = never sleep for pacing (tests)
    throttle: bool,
    /// the title last sent to the window
    window_title: Option<String>,
    /// after a binding capture, the input used is still held: don't fire hotkeys until released
    settle_hotkeys: bool,
}

/// How often the GUI wakes while nothing is running (paused, no game, defocus pause).
const IDLE_POLL: Duration = Duration::from_millis(50);
const SPEEDS: [(f64, &str); 5] = [(0.5, "50% (Slowest)"), (0.75, "75% (Slow)"), (1.0, "100% (Normal)"), (1.5, "150% (Fast)"), (2.0, "200% (Fastest)")];

fn audio_config(s: &Settings) -> AudioConfig {
    AudioConfig {
        device: s.audio.device.clone(),
        frequency: s.audio.frequency,
        latency: s.audio.latency,
        blocking: s.audio.blocking,
        dynamic: s.audio.dynamic,
        volume: s.audio.volume,
        balance: s.audio.balance,
        skew: s.audio.skew,
    }
}

fn audio_key(s: &Settings) -> String {
    format!("{}|{}|{}|{}|{}|{}|{}|{}", s.audio.device, s.audio.frequency, s.audio.latency, s.audio.blocking, s.audio.dynamic, s.audio.volume, s.audio.balance, s.audio.skew)
}

fn datetime(ts: u64) -> String {
    let secs = ts as i64 + crate::program::local_offset();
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
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, m, d, rem / 3600, rem % 3600 / 60, rem % 60)
}

impl BsnesApp {
    pub fn new(ctx: &egui::Context, settings: Settings, initial: Option<(PathBuf, Option<PathBuf>, Option<PathBuf>)>) -> BsnesApp {
        ctx.set_visuals(egui::Visuals::dark());
        let video = Video::new(&settings);
        let mut app = BsnesApp {
            active_video: String::new(),
            active_audio: String::new(),
            active_input: String::new(),
            driver_choice: Default::default(),
            driver_confirm: None,
            message: None,
            audio: None,
            audio_key: String::new(),
            program: Program::new(settings),
            video,
            frame: Default::default(),
            shader: Arc::new(Mutex::new(ShaderSlot { choice_name: String::new(), pipeline: None, error: None })),
            shader_frame: Arc::new(Mutex::new((Vec::new(), 0, 0))),
            edr: (1.0, 1.0),
            samples: Vec::with_capacity(4096),
            next_frame: Instant::now(),
            fullscreen: false,
            pseudo_fullscreen: false,
            mouse_captured: false,
            settings_open: false,
            settings_tab: SettingsTab::Video,
            tools_open: false,
            tools_tab: ToolsTab::CheatEditor,
            about_bsnes: false,
            about_sameboy: false,
            database: None,
            capture: None,
            input_port: 0,
            input_device: 1,
            cheat_name: String::new(),
            cheat_code: String::new(),
            cheat_selected: None,
            finder_size: 0,
            finder_mode: 0,
            finder_span: 0,
            finder_value: String::new(),
            state_kind: 1,
            state_selected: None,
            state_name: String::new(),
            state_preview: None,
            pending_load: None,
            mouse_delta: (0.0, 0.0),
            initial,
            test: None,
            test_requested: false,
            test_done: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            screensaver: Default::default(),
            slot_prompt: None,
            throttle: true,
            window_title: None,
            settle_hotkeys: false,
        };
        app.audio_key.clear();
        app.startup_drivers();
        app
    }

    // ------------------------------------------------------------------ drivers (program.cpp, audio.cpp, video.cpp, input.cpp)

    /// Program::create: recover from a driver crash, then initialize the three drivers with the
    /// "crashed" flag set around it, so a crash during initialization is detected next launch.
    fn startup_drivers(&mut self) {
        let s = &mut self.program.settings;
        if s.general.crashed {
            self.message = Some((
                "bsnes".into(),
                "Driver crash detected. Hardware drivers have been disabled.\nPlease reconfigure drivers in the advanced settings panel.".into(),
            ));
            s.video.driver = "None".into();
            s.audio.driver = "None".into();
            s.input.driver = "None".into();
        }
        s.general.crashed = true;
        s.save();
        self.update_video_driver();
        self.update_audio_driver();
        self.update_input_driver();
        self.program.settings.general.crashed = false;
        self.program.settings.save();
    }

    /// Program::updateVideoDriver
    fn update_video_driver(&mut self) {
        self.active_video = self.program.settings.video.driver.clone();
        self.frame.lock().unwrap().width = 0;
        self.driver_choice[0] = self.active_video.clone();
    }

    /// Program::updateAudioDriver (falls back to "None" with bsnes's error when CoreAudio has no
    /// output device)
    fn update_audio_driver(&mut self) {
        let driver = self.program.settings.audio.driver.clone();
        if driver != "None" && crate::audio::device_names().is_empty() {
            self.message = Some(("bsnes".into(), format!("Error: failed to initialize [{}] audio driver.", driver)));
            self.program.settings.audio.driver = "None".into();
            return self.update_audio_driver();
        }
        self.active_audio = driver;
        self.audio = None;
        self.audio_key.clear();
        self.driver_choice[1] = self.active_audio.clone();
    }

    /// Program::updateInputDriver
    fn update_input_driver(&mut self) {
        let driver = self.program.settings.input.driver.clone();
        if !self.program.input.set_driver(&driver) {
            self.message = Some(("bsnes".into(), format!("Error: failed to initialize [{}] input driver.", driver)));
            self.program.settings.input.driver = "None".into();
            return self.update_input_driver();
        }
        self.active_input = driver;
        self.driver_choice[2] = self.active_input.clone();
    }

    /// DriverSettings::{video,audio,input}DriverChange
    fn driver_change(&mut self, kind: usize) {
        let choice = self.driver_choice[kind].clone();
        match kind {
            0 => self.program.settings.video.driver = choice.clone(),
            1 => self.program.settings.audio.driver = choice.clone(),
            _ => self.program.settings.input.driver = choice.clone(),
        }
        if self.program.session.is_none() || choice == "None" {
            self.apply_driver_change(kind);
        } else {
            self.driver_confirm = Some(kind);
        }
    }

    fn apply_driver_change(&mut self, kind: usize) {
        if let Some(s) = self.program.session.as_mut() {
            s.sys.save();
        }
        self.program.save_undo_state();
        self.program.settings.general.crashed = true;
        self.program.settings.save();
        match kind {
            0 => self.update_video_driver(),
            1 => self.update_audio_driver(),
            _ => self.update_input_driver(),
        }
        self.program.settings.general.crashed = false;
        self.program.settings.save();
    }

    fn driver_confirm_modal(&mut self, ctx: &egui::Context) {
        let Some(kind) = self.driver_confirm else { return };
        let what = ["video", "audio", "input"][kind];
        let mut answer = None;
        egui::Modal::new(egui::Id::unique("driver-confirm")).show(ctx, |ui| {
            ui.label(format!(
                "Warning: incompatible drivers may cause bsnes to crash.\nIt is highly recommended you unload your game first to be safe.\nDo you wish to proceed with the {} driver change now anyway?",
                what
            ));
            ui.horizontal(|ui| {
                if ui.button("Yes").clicked() {
                    answer = Some(true);
                }
                if ui.button("No").clicked() {
                    answer = Some(false);
                }
            });
        });
        match answer {
            Some(true) => {
                self.driver_confirm = None;
                self.apply_driver_change(kind);
            }
            Some(false) => self.driver_confirm = None,
            None => {}
        }
    }

    fn message_modal(&mut self, ctx: &egui::Context) {
        let Some((title, text)) = self.message.clone() else { return };
        let mut close = false;
        egui::Modal::new(egui::Id::unique("message")).show(ctx, |ui| {
            ui.strong(&title);
            ui.label(&text);
            if ui.button("OK").clicked() {
                close = true;
            }
        });
        if close {
            self.message = None;
        }
    }

    /// `explicit` is `--firmware DIR`; `user` is the user's Firmware folder (Help menu).
    pub fn set_firmware_dirs(&mut self, explicit: Option<PathBuf>, user: Option<PathBuf>) {
        self.program.firmware_dir = explicit;
        self.program.user_firmware_dir = user;
    }

    /// Help > Open Firmware Folder: the folder the user puts the boot ROMs in. It is created on
    /// first use, and shown in the Finder.
    fn open_firmware_folder(&mut self) {
        let Some(dir) = self.program.user_firmware_dir.clone() else { return };
        let shown = std::fs::create_dir_all(&dir).and_then(|()| std::process::Command::new("/usr/bin/open").arg(&dir).status());
        if !matches!(&shown, Ok(status) if status.success()) {
            self.message = Some(("bsnes".into(), format!("Could not open the firmware folder:\n{}", dir.display())));
        }
    }

    pub fn set_test(&mut self, test: Option<(u64, Option<PathBuf>, Option<String>)>) {
        if let Some((_, _, Some(open))) = &test {
            let lower = open.to_lowercase();
            let tab = |n: &str| lower.ends_with(n);
            if lower.starts_with("settings") {
                self.settings_open = true;
                for (n, t) in [
                    ("video", SettingsTab::Video),
                    ("audio", SettingsTab::Audio),
                    ("input", SettingsTab::Input),
                    ("hotkeys", SettingsTab::Hotkeys),
                    ("paths", SettingsTab::Paths),
                    ("emulator", SettingsTab::Emulator),
                    ("enhancements", SettingsTab::Enhancements),
                    ("compatibility", SettingsTab::Compatibility),
                    ("drivers", SettingsTab::Drivers),
                ] {
                    if tab(n) {
                        self.settings_tab = t;
                    }
                }
            } else if lower.starts_with("tools") {
                self.tools_open = true;
                for (n, t) in [("finder", ToolsTab::CheatFinder), ("editor", ToolsTab::CheatEditor), ("states", ToolsTab::StateManager), ("manifest", ToolsTab::ManifestViewer)] {
                    if tab(n) {
                        self.tools_tab = t;
                    }
                }
            } else if lower == "about" {
                self.about_bsnes = true;
            }
        }
        self.test = test;
    }

    fn automation(&mut self, ctx: &egui::Context) {
        let Some((frames, shot, _)) = self.test.clone() else { return };
        if self.test_done.load(std::sync::atomic::Ordering::SeqCst) {
            eprintln!("gui test: {} frames emulated, status: {:?}", self.program.frames, self.program.status());
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        let ready = self.program.frames >= frames || (self.program.session.is_none() && self.initial.is_none());
        if ready && !self.test_requested {
            self.test_requested = true;
            let done = self.test_done.clone();
            match shot {
                Some(path) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                        let [w, h] = img.resolution();
                        let mut rgb = Vec::with_capacity(w * h * 3);
                        for p in img.pixels().iter() {
                            rgb.extend_from_slice(&[p.r(), p.g(), p.b()]);
                        }
                        match video::write_png(&path, w, h, &rgb) {
                            Ok(()) => eprintln!("gui test: wrote window screenshot {} ({}x{})", path.display(), w, h),
                            Err(e) => eprintln!("gui test: screenshot failed: {}", e),
                        }
                        done.store(true, std::sync::atomic::Ordering::SeqCst);
                    })));
                }
                None => done.store(true, std::sync::atomic::Ordering::SeqCst),
            }
        }
    }

    pub fn add_cli_cheats(&mut self, codes: &[String]) {
        for (i, c) in codes.iter().enumerate() {
            self.program.cheats.push(crate::program::Cheat { name: format!("Command line {}", i + 1), code: c.clone(), enable: true });
        }
        if !codes.is_empty() {
            self.program.synchronize_cheats();
        }
    }

    fn start_dir(&self) -> Option<PathBuf> {
        let p = &self.program.settings.path;
        if !p.games.is_empty() {
            return Some(PathBuf::from(&p.games));
        }
        if !p.recent_super_famicom.is_empty() {
            return Some(PathBuf::from(&p.recent_super_famicom));
        }
        None
    }

    fn load_with_slots(&mut self, path: &Path, a: Option<&Path>, b: Option<&Path>) {
        let start = path.parent().map(|p| p.to_path_buf());
        let prompt: snes::platform::SlotLoader = match &self.slot_prompt {
            Some(f) => {
                let f = f.clone();
                Box::new(move |id| f(id))
            }
            None => loader::slot_prompt(start),
        };
        match self.program.load(path, a, b, Some(prompt)) {
            Ok(()) => {
                self.after_load();
                let verified = self.program.session.as_ref().map(|s| s.verified).unwrap_or(true);
                if !verified && self.program.settings.emulator.warn_on_unverified_games {
                    self.program.set_run_mode(RunMode::Pause);
                    self.pending_load = Some(path.to_path_buf());
                }
            }
            Err(e) => {
                eprintln!("Error: {}", e);
                rfd::MessageDialog::new().set_title("bsnes").set_level(rfd::MessageLevel::Error).set_description(format!("Error: {}", e)).show();
            }
        }
        self.program.settings.save();
    }

    fn load(&mut self, path: &Path) {
        self.load_with_slots(path, None, None);
    }

    fn after_load(&mut self) {
        self.audio = None;
        self.audio_key.clear();
        self.next_frame = Instant::now();
        self.state_preview = None;
        self.state_selected = None;
    }

    fn ensure_audio(&mut self) {
        let Some(s) = self.program.session.as_ref() else {
            self.audio = None;
            return;
        };
        if self.active_audio == "None" {
            self.audio = None;
            return;
        }
        let key = audio_key(&self.program.settings);
        if self.audio.is_none() || key != self.audio_key {
            self.audio = AudioOutput::new(s.sys.sample_rate(), &audio_config(&self.program.settings));
            self.audio_key = key;
        }
    }

    fn open_game_dialog(&mut self) {
        let mut exts: Vec<&str> = Kind::SuperFamicom.extensions().to_vec();
        exts.extend_from_slice(&["zip", "7z"]);
        let mut d = rfd::FileDialog::new().set_title("Load Game").add_filter("Super Famicom games", &exts).add_filter("All Files", &["*"]);
        if let Some(dir) = self.start_dir() {
            d = d.set_directory(dir);
        }
        if let Some(p) = d.pick_file() {
            self.load(&p);
        }
    }

    fn open_pak_dialog(&mut self) {
        if let Some(p) = loader::pick_folder("Load Game Pak", self.start_dir().as_deref()) {
            self.load(&p);
        }
    }

    // ------------------------------------------------------------------ emulation step

    fn keyboard_state(ctx: &egui::Context) -> (Vec<String>, Vec<&'static str>) {
        ctx.input(|i| {
            let mut keys: Vec<String> = i.keys_down.iter().map(|k| k.name().to_string()).collect();
            if i.modifiers.shift {
                keys.push("Shift".into());
            }
            if i.modifiers.ctrl {
                keys.push("Control".into());
            }
            if i.modifiers.alt {
                keys.push("Alt".into());
            }
            if i.modifiers.mac_cmd {
                keys.push("Command".into());
            }
            let mut mouse = Vec::new();
            if i.pointer.primary_down() {
                mouse.push("Left");
            }
            if i.pointer.secondary_down() {
                mouse.push("Right");
            }
            if i.pointer.middle_down() {
                mouse.push("Middle");
            }
            (keys, mouse)
        })
    }

    fn step(&mut self, ctx: &egui::Context, viewport_hover: bool) {
        let focused = ctx.input(|i| i.focused);
        self.program.focused = focused;
        // the game owns the keyboard unless a window with text fields is open
        let windows_open = self.settings_open || self.tools_open || self.database.is_some() || self.pending_load.is_some();
        if !windows_open {
            if let Some(id) = ctx.memory(|m| m.focused()) {
                // Tab navigation must not park focus on a menu button (Space/Enter would press it)
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
        }
        let text_focus = windows_open && ctx.egui_wants_keyboard_input();
        let (mut keys, mut mouse) = Self::keyboard_state(ctx);
        // while capturing a binding every key counts; otherwise typing in a text field isn't game input
        if self.capture.is_none() && (text_focus || self.settings_open && !focused) {
            keys.clear();
        }
        // mouse buttons only count over the game (or when captured), so menus stay usable
        if !(viewport_hover || self.mouse_captured) {
            mouse.clear();
        }
        // relative mouse motion (raw deltas while captured)
        let delta = ctx.input(|i| {
            let mut d = (0.0f32, 0.0f32);
            for e in &i.events {
                if let egui::Event::MouseMoved(v) = e {
                    d.0 += v.x;
                    d.1 += v.y;
                }
            }
            if d == (0.0, 0.0) {
                let v = i.pointer.delta();
                d = (v.x, v.y);
            }
            d
        });
        self.mouse_delta = delta;
        let defocus_block = !focused && self.program.settings.input.defocus == "Block";
        if defocus_block {
            keys.clear();
            mouse.clear();
        }
        // Quartz reads the system-wide key state: ignore it while typing into the GUI or when
        // the window is unfocused and Input/Defocus is Block
        self.program.input.keyboard_enabled = !defocus_block && !(self.capture.is_none() && (text_focus || self.settings_open && !focused));
        self.program.input.poll(&keys, &mouse, delta);

        // binding capture (Settings > Input / Hotkeys)
        if let Some((cap, before, started)) = self.capture.clone() {
            if started.elapsed() > Duration::from_millis(250) {
                if let Some(b) = self.program.input.physical.changed_from(&before) {
                    self.assign(&cap, b);
                    self.capture = None;
                    self.settle_hotkeys = true;
                } else if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    self.capture = None;
                }
            } else {
                self.capture = Some((cap, self.program.input.physical.clone(), started));
            }
            return;
        }

        let events = self.program.input.poll_hotkeys();
        if self.settle_hotkeys {
            // re-sync hotkey states silently while the just-captured input is still held
            let held = self.program.input.physical.values.iter().any(|(k, v)| *v != 0 && !k.starts_with("Mouse/X") && !k.starts_with("Mouse/Y") && !k.starts_with("Gamepad/") || (k.starts_with("Gamepad/") && *v == 1));
            if !held {
                self.settle_hotkeys = false;
            }
        } else {
            for (name, pressed) in events {
                self.program.hotkey(name, pressed);
            }
        }
        let requests = std::mem::take(&mut self.program.requests);
        for r in requests {
            match r {
                Request::ToggleFullscreen => self.toggle_fullscreen(ctx, false),
                Request::TogglePseudoFullscreen => self.toggle_fullscreen(ctx, true),
                Request::ToggleMouseCapture => self.toggle_mouse_capture(ctx),
                Request::Quit => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            }
        }

        let inactive = self.program.inactive();
        self.screensaver.set(inactive || self.program.settings.general.screen_saver);
        if inactive {
            self.audio.as_ref().map(|a| a.clear());
            let dim = self.program.session.is_some() && self.program.settings.video.dimming && self.program.run_mode != RunMode::FrameAdvance;
            let snow = self.program.settings.video.snow;
            if self.program.session.is_some() || snow {
                self.video.refresh(self.program.session.as_ref(), &self.program.settings, dim, snow);
                self.upload();
            }
            if self.throttle {
                std::thread::sleep(Duration::from_millis(16));
            }
            self.next_frame = Instant::now();
            return;
        }

        self.ensure_audio();
        // fast forward runs several frames per UI frame (bsnes runs unthrottled)
        let budget = if self.program.fast_forwarding { Duration::from_millis(14) } else { Duration::ZERO };
        let start = Instant::now();
        loop {
            let produced = self.program.run(&mut self.samples);
            if produced {
                let speed = self.program.speed;
                let refresh = self.program.session.as_ref().map(|s| s.sys.refresh_rate()).unwrap_or(60.0);
                let rate = self.program.target_rate(refresh);
                match (&mut self.audio, rate) {
                    (Some(a), Some(_)) if !self.program.fast_forwarding => a.push(&self.samples, speed, true),
                    (Some(a), _) => a.push(&self.samples, speed, false),
                    (None, _) => {}
                }
                // wall-clock pacing when audio isn't driving (no device, non-blocking, or limiter)
                let audio_paces = self.audio.is_some() && self.program.settings.audio.blocking && !self.program.fast_forwarding;
                if !audio_paces && self.throttle {
                    if let Some(rate) = rate {
                        self.next_frame += Duration::from_secs_f64(1.0 / rate);
                        let now = Instant::now();
                        if self.next_frame > now {
                            std::thread::sleep(self.next_frame - now);
                        } else if now - self.next_frame > Duration::from_millis(100) {
                            self.next_frame = now;
                        }
                    }
                } else {
                    self.next_frame = Instant::now();
                }
            }
            if budget.is_zero() || start.elapsed() >= budget || self.program.inactive() {
                break;
            }
        }
        if self.program.session.is_some() {
            self.video.refresh(self.program.session.as_ref(), &self.program.settings, false, false);
            self.upload();
        }
    }

    fn upload(&mut self) {
        let f = &self.video.frame;
        if f.width == 0 || f.height == 0 {
            return;
        }
        let shader_name = self.program.settings.video.shader.clone();
        if shader_name == "None" || shader_name == "Blur" {
            let mut fr = self.frame.lock().unwrap();
            fr.pixels.clear();
            fr.pixels.extend_from_slice(&f.pixels[..(f.width * f.height) as usize]);
            fr.width = f.width;
            fr.height = f.height;
            fr.linear = shader_name == "Blur";
            fr.generation = fr.generation.wrapping_add(1);
        } else {
            let mut sf = self.shader_frame.lock().unwrap();
            sf.0.clear();
            sf.0.extend_from_slice(&f.pixels);
            sf.1 = f.width;
            sf.2 = f.height;
        }
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context, pseudo: bool) {
        if pseudo {
            self.pseudo_fullscreen = !self.pseudo_fullscreen;
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(self.pseudo_fullscreen));
            ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(!self.pseudo_fullscreen));
        } else {
            self.fullscreen = !self.fullscreen;
            if self.fullscreen {
                // Video > Fullscreen monitor: move the window onto that display first
                let want = self.program.settings.video.monitor.clone();
                if let Some(m) = drivers::monitors().into_iter().find(|m| m.name == want) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2((m.x + 40.0) as f32, (m.y + 40.0) as f32)));
                }
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(self.fullscreen));
        }
    }

    fn toggle_mouse_capture(&mut self, ctx: &egui::Context) {
        self.mouse_captured = !self.mouse_captured;
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorGrab(if self.mouse_captured { egui::CursorGrab::Locked } else { egui::CursorGrab::None }));
        ctx.send_viewport_cmd(egui::ViewportCommand::CursorVisible(!self.mouse_captured));
    }

    fn resize_window(&mut self, ctx: &egui::Context) {
        let (w, h) = video::window_size(&self.program.settings);
        let extra = if self.program.settings.general.status_bar { 24.0 } else { 0.0 } + 24.0;
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w, h + extra)));
    }

    fn assign(&mut self, cap: &Capture, binding: String) {
        let im = &mut self.program.input;
        match *cap {
            Capture::Mapping { port, device, mapping, slot } => {
                im.ports[port].devices[device].mappings[mapping].bindings[slot] = binding;
            }
            Capture::Turbo { port, device, mapping, slot } => {
                let dev = im.ports[port].devices[device].name;
                let name = im.ports[port].devices[device].mappings[mapping].name.clone();
                im.turbo_bindings(port, dev, &name)[slot] = binding;
            }
            Capture::Hotkey { index, slot } => {
                im.hotkeys[index].bindings[slot] = binding;
            }
        }
        let mut s = std::mem::take(&mut self.program.settings);
        self.program.input.store(&mut s);
        self.program.settings = s;
        self.program.settings.save();
    }

    // ------------------------------------------------------------------ menus (presentation.cpp)

    fn menu_bar(&mut self, ui: &mut egui::Ui) {
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button("System", |ui| self.system_menu(ui));
            ui.menu_button("Settings", |ui| self.settings_menu(ui));
            ui.menu_button("Tools", |ui| self.tools_menu(ui));
            ui.menu_button("Help", |ui| {
                // not in bsnes, which includes the boot ROMs: here the user supplies them
                if self.program.user_firmware_dir.is_some() && ui.button("Open Firmware Folder").clicked() {
                    ui.close();
                    self.open_firmware_folder();
                }
                if ui.button("About SameBoy …").clicked() {
                    self.about_sameboy = true;
                }
                if ui.button("About bsnes …").clicked() {
                    self.about_bsnes = true;
                }
            });
        });
    }

    fn system_menu(&mut self, ui: &mut egui::Ui) {
        let loaded = self.program.session.is_some();
        if ui.button("Load Game …").clicked() {
            ui.close();
            self.open_game_dialog();
        }
        if ui.button("Load Game Pak Folder …").clicked() {
            ui.close();
            self.open_pak_dialog();
        }
        ui.menu_button("Region", |ui| {
            for r in ["Auto", "NTSC", "PAL"] {
                if ui.radio(self.program.load_region == r, r).on_hover_text("applies to the next game loaded (bsnes Load Game dialog option)").clicked() {
                    self.program.load_region = r.into();
                }
            }
        });
        ui.menu_button("Load Recent Game", |ui| {
            let recent = self.program.settings.recent.clone();
            if recent.is_empty() {
                ui.add_enabled(false, egui::Button::new("(empty)"));
            }
            for r in &recent {
                let label = Path::new(r.trim_end_matches('/')).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| r.clone());
                if ui.button(label).on_hover_text(r).clicked() {
                    ui.close();
                    let p = PathBuf::from(r.trim_end_matches('/'));
                    if p.exists() {
                        self.load(&p);
                    } else {
                        self.program.show_message(format!("{} no longer exists", r));
                        self.program.settings.recent.retain(|x| x != r);
                    }
                }
            }
            ui.separator();
            if ui.button("Clear List").clicked() {
                self.program.settings.recent.clear();
                self.program.settings.save();
            }
        });
        if ui.add_enabled(loaded, egui::Button::new("Reset System")).clicked() {
            self.program.reset();
        }
        if ui.add_enabled(loaded, egui::Button::new("Power Cycle")).clicked() {
            self.program.power_cycle();
        }
        if ui.add_enabled(loaded, egui::Button::new("Unload Game")).clicked() {
            self.program.unload();
            self.audio = None;
        }
        ui.separator();
        for port in 0..2 {
            let list: &[DeviceId] = if port == 0 { &settings::PORT1_DEVICES } else { &settings::PORT2_DEVICES };
            ui.menu_button(format!("Controller Port {}", port + 1), |ui| {
                for d in list {
                    let sel = self.program.device_ports[port] == *d;
                    if ui.radio(sel, settings::device_name(*d)).clicked() {
                        self.program.connect(port, *d);
                        self.program.settings.save();
                    }
                }
            });
        }
        ui.menu_button("Expansion Port", |ui| {
            for e in ["None", "Satellaview"] {
                if ui.radio(self.program.settings.ports.expansion == e, e).on_hover_text("takes effect on the next game load").clicked() {
                    self.program.settings.ports.expansion = e.into();
                    self.program.settings.save();
                }
            }
        });
        ui.separator();
        if ui.button("Quit").clicked() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn settings_menu(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        let mut resize = false;
        ui.menu_button("Size", |ui| {
            for m in 1..=6u32 {
                if ui.radio(self.program.settings.video.multiplier == m, format!("{}x ({}p)", m, 240 * m)).clicked() {
                    self.program.settings.video.multiplier = m;
                    changed = true;
                    resize = true;
                }
            }
            ui.separator();
            if ui.button("Shrink Window To Size").clicked() {
                resize = true;
            }
            if ui.button("Center Window").clicked() {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::center_on_screen(ui.ctx()).unwrap_or(egui::ViewportCommand::Focus));
            }
        });
        ui.menu_button("Output", |ui| {
            for o in ["Center", "Scale", "Stretch"] {
                if ui.radio(self.program.settings.video.output == o, o).clicked() {
                    self.program.settings.video.output = o.into();
                    changed = true;
                }
            }
            ui.separator();
            if ui.checkbox(&mut self.program.settings.video.aspect_correction, "Aspect Correction").changed() {
                changed = true;
                resize = true;
            }
            if ui.checkbox(&mut self.program.settings.video.overscan, "Show Overscan Area").changed() {
                changed = true;
                resize = true;
            }
            if ui.checkbox(&mut self.program.settings.video.blur, "Blur Emulation").changed() {
                let b = self.program.settings.video.blur;
                if let Some(s) = self.program.session.as_mut() {
                    s.sys.ppu.set_blur_emulation(b);
                }
                changed = true;
            }
        });
        ui.menu_button("Filter", |ui| {
            for f in filters::Filter::ALL {
                if ui.radio(self.program.settings.video.filter == f.name(), f.name()).clicked() {
                    self.program.settings.video.filter = f.name().into();
                    changed = true;
                }
            }
        });
        ui.menu_button("Shader", |ui| {
            let mut names = vec!["None".to_string(), "Blur".to_string()];
            names.extend(shaders::ShaderPackage::builtin_names().into_iter().map(|s| s.to_string()));
            for n in names {
                if ui.radio(self.program.settings.video.shader == n, &n).clicked() {
                    self.program.settings.video.shader = n.clone();
                    changed = true;
                }
            }
            ui.separator();
            if ui.button("Load Shader Folder …").clicked() {
                if let Some(p) = rfd::FileDialog::new().set_title("Load Shader").pick_folder() {
                    self.program.settings.video.shader = p.display().to_string();
                    changed = true;
                }
            }
        });
        ui.separator();
        if ui.checkbox(&mut self.program.settings.audio.mute, "Mute Audio").changed() {
            changed = true;
        }
        changed |= ui.checkbox(&mut self.program.settings.general.status_bar, "Show Status Bar").changed();
        ui.separator();
        for (tab, label) in [
            (SettingsTab::Video, "Video …"),
            (SettingsTab::Audio, "Audio …"),
            (SettingsTab::Input, "Input …"),
            (SettingsTab::Hotkeys, "Hotkeys …"),
            (SettingsTab::Paths, "Paths …"),
            (SettingsTab::Emulator, "Emulator …"),
            (SettingsTab::Enhancements, "Enhancements …"),
            (SettingsTab::Compatibility, "Compatibility …"),
            (SettingsTab::Drivers, "Drivers …"),
        ] {
            if ui.button(label).clicked() {
                ui.close();
                self.settings_open = true;
                self.settings_tab = tab;
            }
        }
        if resize {
            self.resize_window(ui.ctx());
        }
        if changed {
            self.program.settings.save();
        }
    }

    fn tools_menu(&mut self, ui: &mut egui::Ui) {
        let loaded = self.program.session.is_some();
        let states = if loaded { self.program.available_states("Quick/") } else { vec![] };
        let label = |name: &str, title: &str| -> String {
            match states.iter().find(|s| s.name == name) {
                Some(s) => format!("{} ({})", title, datetime(s.timestamp)),
                None => format!("{} (empty)", title),
            }
        };
        ui.add_enabled_ui(loaded, |ui| {
            ui.menu_button("Save State", |ui| {
                for i in 0..QUICK_SLOTS {
                    let n = format!("Quick/Slot {}", i + 1);
                    if ui.button(label(&n, &format!("Slot {}", i + 1))).clicked() {
                        self.program.save_state(&n);
                    }
                }
            });
            ui.menu_button("Load State", |ui| {
                for i in 0..QUICK_SLOTS {
                    let n = format!("Quick/Slot {}", i + 1);
                    if ui.button(label(&n, &format!("Slot {}", i + 1))).clicked() {
                        self.program.load_state(&n);
                    }
                }
                ui.separator();
                if ui.add_enabled(self.program.has_state("Quick/Undo"), egui::Button::new(label("Quick/Undo", "Undo Last Save"))).clicked() {
                    self.program.load_state("Quick/Undo");
                }
                if ui.add_enabled(self.program.has_state("Quick/Redo"), egui::Button::new(label("Quick/Redo", "Redo Last Undo"))).clicked() {
                    self.program.load_state("Quick/Redo");
                }
                if ui.button("Remove All States").clicked() {
                    let ok = rfd::MessageDialog::new()
                        .set_title("bsnes")
                        .set_description("Are you sure you want to permanently remove all quick states for this game?")
                        .set_buttons(rfd::MessageButtons::YesNo)
                        .show();
                    if ok == rfd::MessageDialogResult::Yes {
                        for i in 0..QUICK_SLOTS {
                            self.program.remove_state(&format!("Quick/Slot {}", i + 1));
                        }
                        self.program.remove_state("Quick/Undo");
                        self.program.remove_state("Quick/Redo");
                    }
                }
            });
        });
        ui.separator();
        ui.menu_button("Speed", |ui| {
            for (v, l) in SPEEDS {
                if ui.radio(self.program.speed == v, l).clicked() {
                    self.program.speed = v;
                }
            }
        });
        ui.add_enabled_ui(loaded, |ui| {
            ui.menu_button("Run Mode", |ui| {
                for (m, l) in [(RunMode::Run, "Run"), (RunMode::Pause, "Pause"), (RunMode::FrameAdvance, "Frame Advance")] {
                    if ui.radio(self.program.run_mode == m, l).clicked() {
                        self.program.set_run_mode(m);
                    }
                }
            });
            ui.menu_button("Movie", |ui| {
                let mode = self.program.movie_mode_get();
                if ui.add_enabled(mode == MovieMode::Inactive, egui::Button::new("Play")).clicked() {
                    if let Some(p) = rfd::FileDialog::new().set_title("Play Movie").add_filter("Movies (.bsv)", &["bsv"]).pick_file() {
                        self.program.movie_play(&p);
                    }
                }
                if ui.add_enabled(mode == MovieMode::Inactive, egui::Button::new("Record")).clicked() {
                    self.program.movie_record(false);
                }
                if ui.add_enabled(mode == MovieMode::Inactive, egui::Button::new("Record (From Beginning)")).clicked() {
                    self.program.movie_record(true);
                }
                if ui.add_enabled(mode != MovieMode::Inactive, egui::Button::new("Stop")).clicked() {
                    if mode == MovieMode::Recording {
                        let p = rfd::FileDialog::new().set_title("Save Movie").add_filter("Movies (.bsv)", &["bsv"]).save_file();
                        self.program.movie_stop(p.as_deref());
                    } else {
                        self.program.movie_stop(None);
                    }
                }
            });
            if ui.button("Capture Screenshot").clicked() {
                self.program.capture_screenshot();
            }
        });
        ui.separator();
        for (tab, label) in [
            (ToolsTab::CheatFinder, "Cheat Finder …"),
            (ToolsTab::CheatEditor, "Cheat Editor …"),
            (ToolsTab::StateManager, "State Manager …"),
            (ToolsTab::ManifestViewer, "Manifest Viewer …"),
        ] {
            if ui.button(label).clicked() {
                ui.close();
                self.tools_open = true;
                self.tools_tab = tab;
            }
        }
    }

    // ------------------------------------------------------------------ viewport

    fn viewport(&mut self, ui: &mut egui::Ui) -> bool {
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, egui::Sense::click());
        ui.painter().rect_filled(rect, 0.0, egui::Color32::BLACK);
        let (w, h) = video::viewport_size(&self.program.settings, rect.width(), rect.height());
        let out = egui::Rect::from_center_size(rect.center(), egui::vec2(w, h));
        let shader_name = self.program.settings.video.shader.clone();
        let show = self.program.session.is_some() || self.program.settings.video.snow;
        let flush = self.program.settings.video.flush && drivers::video_caps(&self.active_video).flush;
        if self.active_video == "None" {
            // ruby's "None" video driver discards every frame
        } else if show {
            if shader_name == "None" || shader_name == "Blur" {
                // drawn like `Painter::image(frame, out, uv 0..1, WHITE)`, without egui texture copies
                ui.painter().add(egui::PaintCallback { rect: out, callback: Arc::new(crate::metal::FrameImage(self.frame.clone())) });
            } else {
                let slot = self.shader.clone();
                let frame = self.shader_frame.clone();
                let name = shader_name.clone();
                let cb = crate::metal::Callback::new(move |c| {
                    let mut s = slot.lock().unwrap();
                    if s.choice_name != name {
                        s.pipeline = None;
                        let package = shaders::ShaderPackage::builtin(&name).ok_or(()).or_else(|_| shaders::ShaderPackage::load_dir(Path::new(&name)).map_err(|_| ()));
                        let result = match package {
                            Ok(p) => shaders::Pipeline::new(c.device, shaders::ShaderChoice::Package(p)),
                            Err(()) => Err(format!("shader not found: {}", name)),
                        };
                        match result {
                            Ok(p) => {
                                s.pipeline = Some(p);
                                s.error = None;
                            }
                            Err(e) => {
                                eprintln!("shader error: {}", e);
                                s.error = Some(e);
                                s.pipeline = shaders::Pipeline::new(c.device, shaders::ShaderChoice::Blur).ok();
                            }
                        }
                        s.choice_name = name.clone();
                    }
                    let f = frame.lock().unwrap();
                    if let Some(p) = s.pipeline.as_mut() {
                        p.set_display(c.headroom);
                        if f.1 > 0 {
                            let r = c.rect_px;
                            p.render(c.cmd, c.target, &f.0, f.1, f.2, f.1, r, (r.2.max(0) as u32, r.3.max(0) as u32));
                        }
                    }
                });
                ui.painter().add(egui::PaintCallback { rect: out, callback: Arc::new(cb) });
            }
            if flush {
                // Video > GPU sync (ruby `video.setFlush`): wait for the GPU after drawing the frame
                let cb = crate::metal::Callback::new(|c| c.flush.set(true));
                ui.painter().add(egui::PaintCallback { rect: out, callback: Arc::new(cb) });
            }
        } else {
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "System > Load Game (Cmd+O)", egui::FontId::proportional(18.0), egui::Color32::GRAY);
        }
        if response.double_clicked() && !self.mouse_captured {
            self.toggle_fullscreen(ui.ctx(), false);
        }
        response.hovered()
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        let (left, right) = self.program.status();
        ui.horizontal(|ui| {
            ui.label(left);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(right);
                if let Some(e) = &self.shader.lock().unwrap().error {
                    ui.colored_label(egui::Color32::LIGHT_RED, format!("shader: {}", e)).on_hover_text(e.as_str());
                }
            });
        });
    }

    // ------------------------------------------------------------------ settings window (settings/*.cpp)

    fn settings_window(&mut self, ctx: &egui::Context) {
        let mut open = self.settings_open;
        egui::Window::new("Settings").open(&mut open).default_size([640.0, 480.0]).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (t, l) in [
                    (SettingsTab::Video, "Video"),
                    (SettingsTab::Audio, "Audio"),
                    (SettingsTab::Input, "Input"),
                    (SettingsTab::Hotkeys, "Hotkeys"),
                    (SettingsTab::Paths, "Paths"),
                    (SettingsTab::Emulator, "Emulator"),
                    (SettingsTab::Enhancements, "Enhancements"),
                    (SettingsTab::Compatibility, "Compatibility"),
                    (SettingsTab::Drivers, "Drivers"),
                ] {
                    ui.selectable_value(&mut self.settings_tab, t, l);
                }
            });
            ui.separator();
            let before = format!("{:?}", self.program.settings);
            egui::ScrollArea::vertical().show(ui, |ui| match self.settings_tab {
                SettingsTab::Video => self.video_settings(ui),
                SettingsTab::Audio => self.audio_settings(ui),
                SettingsTab::Input => self.input_settings(ui),
                SettingsTab::Hotkeys => self.hotkey_settings(ui),
                SettingsTab::Paths => self.path_settings(ui),
                SettingsTab::Emulator => self.emulator_settings(ui),
                SettingsTab::Enhancements => self.enhancement_settings(ui),
                SettingsTab::Compatibility => self.compatibility_settings(ui),
                SettingsTab::Drivers => self.driver_settings(ui),
            });
            if format!("{:?}", self.program.settings) != before {
                self.program.settings.save();
            }
        });
        self.settings_open = open;
    }

    fn video_settings(&mut self, ui: &mut egui::Ui) {
        let (headroom, potential) = self.edr;
        let v = &mut self.program.settings.video;
        ui.heading("Display");
        ui.horizontal(|ui| {
            ui.label("Color space:");
            for (value, label, hint) in [
                ("sRGB", "sRGB (accurate)", "Colours are matched to the display, as on an sRGB monitor."),
                ("Native", "Native (vivid)", "Colours are sent to the display as they are: more saturated on wide-gamut (P3) screens."),
            ] {
                ui.radio_value(&mut v.color_space, value.to_string(), label).on_hover_text(hint);
            }
        });
        ui.horizontal(|ui| {
            ui.add_enabled(potential > 1.0, egui::Checkbox::new(&mut v.hdr, "HDR output"))
                .on_hover_text("Lets shaders with HDR support (HD-Vivid, HD-2D) show highlights brighter than white.\nNeeds a display with extended dynamic range.")
                .on_disabled_hover_text("This display has no extended dynamic range.");
            if potential > 1.0 {
                ui.weak(format!("headroom {:.1}x now, up to {:.1}x", headroom, potential));
            }
        });
        ui.heading("Color Adjustment");
        ui.add(egui::Slider::new(&mut v.luminance, 0..=100).text("Luminance").suffix("%"));
        ui.add(egui::Slider::new(&mut v.saturation, 0..=200).text("Saturation").suffix("%"));
        ui.add(egui::Slider::new(&mut v.gamma, 100..=200).text("Gamma").suffix("%"));
        ui.checkbox(&mut v.dimming, "Dim video when idle").on_hover_text("Darkens the video to indicate that the emulation is not running.");
        ui.checkbox(&mut v.snow, "Draw snow effect when idle");
    }

    fn audio_settings(&mut self, ui: &mut egui::Ui) {
        let a = &mut self.program.settings.audio;
        ui.heading("Effects");
        ui.add(egui::Slider::new(&mut a.skew, -5000..=5000).text("Skew").suffix(" Hz")).on_hover_text("Adjusts the audio frequency by the skew amount (in Hz).");
        ui.add(egui::Slider::new(&mut a.volume, 0..=200).text("Volume").suffix("%"));
        ui.add(egui::Slider::new(&mut a.balance, 0..=100).text("Balance").suffix("%"));
        ui.checkbox(&mut a.mute_unfocused, "Mute when unfocused");
    }

    fn input_settings(&mut self, ui: &mut egui::Ui) {
        let i = &mut self.program.settings.input;
        ui.horizontal(|ui| {
            ui.label("When focus is lost:");
            for d in ["Pause", "Block", "Allow"] {
                ui.radio_value(&mut i.defocus, d.to_string(), match d {
                    "Pause" => "Pause emulation",
                    "Block" => "Block input",
                    _ => "Allow input",
                });
            }
        });
        let mut tf = i.turbo_frequency;
        if ui.add(egui::Slider::new(&mut tf, 1..=10).text("Turbo rate (frames)")).changed() {
            i.turbo_frequency = tf;
            let s = self.program.settings.clone();
            self.program.input.load(&s);
        }
        ui.separator();
        ui.horizontal(|ui| {
            egui::ComboBox::from_label("Port").selected_text(input::port_path(self.input_port)).show_ui(ui, |ui| {
                for p in 0..2 {
                    ui.selectable_value(&mut self.input_port, p, input::port_path(p));
                }
            });
            let devs: Vec<&str> = self.program.input.ports[self.input_port].devices.iter().map(|d| d.name).collect();
            if self.input_device >= devs.len() {
                self.input_device = 0;
            }
            egui::ComboBox::from_label("Device").selected_text(devs[self.input_device]).show_ui(ui, |ui| {
                for (n, d) in devs.iter().enumerate() {
                    ui.selectable_value(&mut self.input_device, n, *d);
                }
            });
        });
        let pads = self.program.input.gamepad_names();
        if !pads.is_empty() {
            ui.label(format!("Joypads: {}", pads.iter().enumerate().map(|(i, n)| format!("{}: {}", i + 1, n)).collect::<Vec<_>>().join(", ")));
        }
        let (port, device) = (self.input_port, self.input_device);
        let mappings = self.program.input.ports[port].devices[device].mappings.clone();
        let dev_name = self.program.input.ports[port].devices[device].name;
        egui::Grid::new("mappings").striped(true).show(ui, |ui| {
            ui.strong("Name");
            for s in 0..BINDING_LIMIT {
                ui.strong(format!("Mapping {}", s + 1));
            }
            ui.end_row();
            for (mi, m) in mappings.iter().enumerate() {
                ui.label(&m.name).on_hover_text(if m.ty == InputType::Axis { "analog (bind a mouse axis or joypad stick)" } else { "digital" });
                for slot in 0..BINDING_LIMIT {
                    let cap = Capture::Mapping { port, device, mapping: mi, slot };
                    self.binding_button(ui, &m.bindings[slot], cap);
                }
                ui.end_row();
                if m.turbo {
                    ui.label(format!("Turbo {}", m.name));
                    let turbo = self.program.input.turbo_bindings(port, dev_name, &m.name).clone();
                    for slot in 0..BINDING_LIMIT {
                        let cap = Capture::Turbo { port, device, mapping: mi, slot };
                        self.binding_button(ui, &turbo[slot], cap);
                    }
                    ui.end_row();
                }
            }
        });
        ui.label("Click a mapping and press a key, joypad button, axis or mouse input; right-click clears; Esc cancels.");
    }

    fn binding_button(&mut self, ui: &mut egui::Ui, binding: &str, cap: Capture) {
        let waiting = matches!(&self.capture, Some((c, _, _)) if format!("{:?}", c) == format!("{:?}", cap));
        let text = if waiting { "(press input…)".to_string() } else { input::binding_label(binding) };
        let r = ui.add(egui::Button::new(if text.is_empty() { "—".to_string() } else { text }).min_size(egui::vec2(120.0, 0.0)));
        if r.clicked() {
            self.capture = Some((cap.clone(), self.program.input.physical.clone(), Instant::now()));
        }
        if r.secondary_clicked() {
            self.assign(&cap, String::new());
        }
    }

    fn hotkey_settings(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Combinational logic:");
            let l = &mut self.program.settings.input.hotkey_logic;
            ui.radio_value(l, "or".to_string(), "OR").on_hover_text("Any mapping can be pressed to activate a given hotkey.");
            ui.radio_value(l, "and".to_string(), "AND").on_hover_text("Every mapping must be pressed to activate a given hotkey.");
        });
        self.program.input.hotkey_logic_and = self.program.settings.input.hotkey_logic == "and";
        let hotkeys = self.program.input.hotkeys.clone();
        egui::Grid::new("hotkeys").striped(true).show(ui, |ui| {
            ui.strong("Name");
            for s in 0..BINDING_LIMIT {
                ui.strong(format!("Mapping {}", s + 1));
            }
            ui.end_row();
            for (index, hk) in hotkeys.iter().enumerate() {
                ui.label(hk.name);
                for slot in 0..BINDING_LIMIT {
                    self.binding_button(ui, &hk.bindings[slot], Capture::Hotkey { index, slot });
                }
                ui.end_row();
            }
        });
    }

    fn path_settings(&mut self, ui: &mut egui::Ui) {
        let p = &mut self.program.settings.path;
        let row = |ui: &mut egui::Ui, label: &str, value: &mut String, default: &str| {
            ui.horizontal(|ui| {
                ui.label(format!("{}:", label));
                let shown = if value.is_empty() { default.to_string() } else { value.clone() };
                ui.add_enabled(false, egui::TextEdit::singleline(&mut shown.clone()).desired_width(320.0));
                if ui.button("Assign …").clicked() {
                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                        *value = d.display().to_string();
                    }
                }
                if ui.button("Reset").clicked() {
                    value.clear();
                }
            });
        };
        row(ui, "Games", &mut p.games, "(last recently used)");
        row(ui, "Patches", &mut p.patches, "(same as loaded game)");
        row(ui, "Saves", &mut p.saves, "(same as loaded game)");
        row(ui, "Cheats", &mut p.cheats, "(same as loaded game)");
        row(ui, "States", &mut p.states, "(same as loaded game)");
        row(ui, "Screenshots", &mut p.screenshots, "(same as loaded game)");
    }

    fn emulator_settings(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.program.settings;
        ui.heading("Options");
        ui.checkbox(&mut s.emulator.warn_on_unverified_games, "Warn when loading games that have not been verified");
        ui.horizontal(|ui| {
            ui.checkbox(&mut s.emulator.auto_save_memory, "Auto-save memory periodically");
            ui.add(egui::DragValue::new(&mut s.emulator.auto_save_memory_interval).range(1..=600).suffix(" s"));
        });
        ui.checkbox(&mut s.emulator.auto_save_state_on_unload, "Auto-save undo state when unloading games");
        ui.checkbox(&mut s.emulator.auto_load_state_on_load, "Auto-resume on load");
        ui.checkbox(&mut s.general.native_file_dialogs, "Use native file dialogs");
        ui.checkbox(&mut s.general.screen_saver, "Allow screensaver during emulation");
        ui.heading("Fast Forward");
        ui.horizontal(|ui| {
            egui::ComboBox::from_label("Frame skip").selected_text(if s.fast_forward.frame_skip == 0 { "None".to_string() } else { format!("{} frame{}", s.fast_forward.frame_skip, if s.fast_forward.frame_skip == 1 { "" } else { "s" }) }).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.fast_forward.frame_skip, 0, "None");
                for n in 1..=9 {
                    ui.selectable_value(&mut s.fast_forward.frame_skip, n, format!("{} frame{}", n, if n == 1 { "" } else { "s" }));
                }
            });
            egui::ComboBox::from_label("Limiter").selected_text(if s.fast_forward.limiter == 0 { "None".to_string() } else { format!("{}%", s.fast_forward.limiter * 100) }).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.fast_forward.limiter, 0, "None");
                for n in 2..=8 {
                    ui.selectable_value(&mut s.fast_forward.limiter, n, format!("{}%", n * 100));
                }
            });
            ui.checkbox(&mut s.fast_forward.mute, "Mute while fast forwarding");
        });
        ui.heading("Rewind");
        ui.horizontal(|ui| {
            egui::ComboBox::from_label("Frequency").selected_text(if s.rewind.frequency == 0 { "Disabled".to_string() } else { format!("Every {} frames", s.rewind.frequency) }).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.rewind.frequency, 0, "Disabled");
                for n in [10, 20, 30, 40, 50, 60] {
                    ui.selectable_value(&mut s.rewind.frequency, n, format!("Every {} frames", n));
                }
            });
            egui::ComboBox::from_label("Length").selected_text(format!("{} states", s.rewind.length)).show_ui(ui, |ui| {
                for n in [10, 20, 40, 80, 160, 320] {
                    ui.selectable_value(&mut s.rewind.length, n, format!("{} states", n));
                }
            });
            ui.checkbox(&mut s.rewind.mute, "Mute while rewinding");
        });
        if s.rewind.frequency != self.program_rewind_frequency() {
            self.program.rewind_reset();
        }
    }

    fn program_rewind_frequency(&self) -> u32 {
        // rewind settings take effect immediately (bsnes calls rewindReset on change)
        self.program.settings.rewind.frequency
    }

    fn enhancement_settings(&mut self, ui: &mut egui::Ui) {
        let s = &mut self.program.settings;
        let h = &mut s.emulator.hack;
        ui.heading("Run-Ahead");
        ui.horizontal(|ui| {
            for (n, l) in [(0, "Disabled"), (1, "One Frame"), (2, "Two Frames"), (3, "Three Frames"), (4, "Four Frames")] {
                ui.radio_value(&mut s.emulator.run_ahead_frames, n, l);
            }
        });
        ui.heading("Overclocking");
        ui.add(egui::Slider::new(&mut h.cpu_overclock, 100..=400).text("CPU").suffix("%"));
        ui.add(egui::Slider::new(&mut h.sa1_overclock, 100..=400).text("SA-1").suffix("%"));
        ui.add(egui::Slider::new(&mut h.superfx_overclock, 100..=800).text("SuperFX").suffix("%"));
        ui.heading("PPU (video)");
        ui.horizontal(|ui| {
            ui.checkbox(&mut h.ppu_fast, "Fast mode");
            ui.checkbox(&mut h.ppu_deinterlace, "Deinterlace");
            ui.checkbox(&mut h.ppu_no_sprite_limit, "No sprite limit");
        });
        ui.heading("HD Mode 7 (fast PPU only)");
        let mut mode7_changed = false;
        ui.horizontal(|ui| {
            egui::ComboBox::from_label("Scale").selected_text(if h.mode7_scale <= 1 { "240p".to_string() } else { format!("{}p", 240 * h.mode7_scale) }).show_ui(ui, |ui| {
                for n in 1..=8 {
                    mode7_changed |= ui.selectable_value(&mut h.mode7_scale, n, format!("{}p", 240 * n)).changed();
                }
            });
            mode7_changed |= ui.checkbox(&mut h.mode7_perspective, "Perspective correction").changed();
            mode7_changed |= ui.checkbox(&mut h.mode7_supersample, "Supersampling").changed();
            mode7_changed |= ui.checkbox(&mut h.mode7_mosaic, "HD->SD Mosaic").changed();
        });
        ui.heading("DSP (audio)");
        ui.horizontal(|ui| {
            ui.checkbox(&mut h.dsp_fast, "Fast mode");
            ui.checkbox(&mut h.dsp_cubic, "Cubic interpolation");
        });
        ui.heading("Coprocessors");
        ui.horizontal(|ui| {
            ui.checkbox(&mut h.coprocessor_delayed_sync, "Fast mode");
            ui.checkbox(&mut h.coprocessor_prefer_hle, "Prefer HLE");
        });
        ui.heading("Game Enhancements");
        ui.checkbox(&mut h.hotfixes, "Hotfixes");
        ui.label("Note: some settings do not take effect until after reloading games.");
        if mode7_changed {
            self.program.apply_mode7();
        }
    }

    fn compatibility_settings(&mut self, ui: &mut egui::Ui) {
        let h = &mut self.program.settings.emulator.hack;
        ui.heading("Entropy (randomization)");
        ui.horizontal(|ui| {
            for e in ["None", "Low", "High"] {
                ui.radio_value(&mut h.entropy, e.to_string(), e);
            }
        });
        ui.heading("CPU (processor)");
        ui.checkbox(&mut h.cpu_fast_math, "Fast math");
        ui.heading("PPU (video)");
        ui.checkbox(&mut h.ppu_no_vram_blocking, "No VRAM blocking");
        ui.heading("DSP (audio)");
        ui.checkbox(&mut h.dsp_echo_shadow, "Echo shadow RAM");
        ui.label("Note: some settings do not take effect until after reloading games.");
    }

    fn driver_settings(&mut self, ui: &mut egui::Ui) {
        let vcaps = drivers::video_caps(&self.active_video);
        let acaps = drivers::audio_caps(&self.active_audio);
        let combo = |ui: &mut egui::Ui, id: &str, list: &[&str], choice: &mut String| {
            egui::ComboBox::from_id_salt(id.to_string()).selected_text(choice.clone()).show_ui(ui, |ui| {
                for d in list {
                    ui.selectable_value(choice, d.to_string(), *d);
                }
            });
        };

        ui.heading("Video");
        let mut change = None;
        ui.horizontal(|ui| {
            ui.label("Driver:");
            combo(ui, "video-driver", drivers::VIDEO, &mut self.driver_choice[0]);
            let label = if self.driver_choice[0] != self.active_video { "Change" } else { "Reload" };
            if ui.button(label).clicked() {
                change = Some(0);
            }
            ui.label(format!("Active driver: {}", self.active_video));
        });
        let v = &mut self.program.settings.video;
        ui.horizontal(|ui| {
            ui.label("Fullscreen monitor:").on_hover_text("Sets which monitor video is sent to in fullscreen mode.");
            let monitors = drivers::monitors();
            ui.add_enabled_ui(vcaps.monitors && monitors.len() > 1, |ui| {
                egui::ComboBox::from_id_salt("video-monitor").selected_text(v.monitor.clone()).show_ui(ui, |ui| {
                    for m in &monitors {
                        ui.selectable_value(&mut v.monitor, m.name.clone(), &m.name);
                    }
                });
            });
            ui.label("Format:");
            ui.add_enabled_ui(false, |ui| {
                egui::ComboBox::from_id_salt("video-format").selected_text(v.format.clone()).show_ui(ui, |_| {});
            });
        });
        ui.horizontal(|ui| {
            ui.add_enabled(vcaps.exclusive, egui::Checkbox::new(&mut v.exclusive, "Exclusive mode"))
                .on_hover_text("Causes fullscreen mode to take over all monitors.\nThis allows adaptive sync to work better and lowers input latency.\nHowever, multi-monitor users should turn this option off.");
            ui.add_enabled(vcaps.blocking, egui::Checkbox::new(&mut v.blocking, "Synchronize"))
                .on_hover_text("Waits for the video card to be ready before rendering frames.\nEliminates dropped or duplicated frames; but can distort audio.\n\nWith this option, it's recommended to disable audio sync,\nand enable dynamic rate control. Or alternatively, adjust\nthe audio skew option to reduce buffer under/overflows.");
            ui.add_enabled(vcaps.flush, egui::Checkbox::new(&mut v.flush, "GPU sync"))
                .on_hover_text("Minimizes input latency by asking the GPU to finish rendering each frame.\nMay reduce performance, but makes video sync work better.");
        });

        ui.heading("Audio");
        ui.horizontal(|ui| {
            ui.label("Driver:");
            combo(ui, "audio-driver", drivers::AUDIO, &mut self.driver_choice[1]);
            let label = if self.driver_choice[1] != self.active_audio { "Change" } else { "Reload" };
            if ui.button(label).clicked() {
                change = Some(1);
            }
            ui.label(format!(
                "Active driver: {}{}",
                self.active_audio,
                self.audio.as_ref().map(|o| format!(" — {}", o.device_name)).unwrap_or_default()
            ));
        });
        let a = &mut self.program.settings.audio;
        ui.add_enabled_ui(self.active_audio != "None", |ui| {
            egui::ComboBox::from_label("Output device").selected_text(if a.device.is_empty() { "Default".to_string() } else { a.device.clone() }).show_ui(ui, |ui| {
                ui.selectable_value(&mut a.device, String::new(), "Default");
                for d in audio::device_names() {
                    ui.selectable_value(&mut a.device, d.clone(), d);
                }
            });
            egui::ComboBox::from_label("Frequency").selected_text(format!("{} Hz", a.frequency)).show_ui(ui, |ui| {
                for f in audio::supported_frequencies() {
                    ui.selectable_value(&mut a.frequency, f, format!("{} Hz", f));
                }
            });
            egui::ComboBox::from_label("Latency").selected_text(if a.latency == 0 { "Default".to_string() } else { format!("{} ms", a.latency) }).show_ui(ui, |ui| {
                for l in audio::supported_latencies() {
                    ui.selectable_value(&mut a.latency, l, if l == 0 { "Default".to_string() } else { format!("{} ms", l) });
                }
            });
        });
        ui.horizontal(|ui| {
            ui.add_enabled(acaps.exclusive, egui::Checkbox::new(&mut a.exclusive, "Exclusive mode"))
                .on_hover_text("(Only for WASAPI driver)\nAcquires exclusive access to the audio card being used.\nThis can significantly lower audio latency.\nHowever, it will block sounds from all other applications.");
            ui.add_enabled(acaps.blocking, egui::Checkbox::new(&mut a.blocking, "Synchronize"))
                .on_hover_text("Waits for the audio card to be ready before outputting samples.\nEliminates audio distortion; but can distort video.\n\nWith this option, it's recommended to disable video sync.\nFor best results, use this with an adaptive sync monitor.");
            ui.add_enabled(acaps.dynamic, egui::Checkbox::new(&mut a.dynamic, "Dynamic rate"))
                .on_hover_text("(OSS, XAudio drivers only)\nDynamically adjusts the audio frequency by tiny amounts.\nUse this with video sync enabled, and audio sync disabled.\n\nThis can produce perfectly smooth video and clean audio,\nbut only if your monitor refresh rate is set correctly:\n60 Hz for NTSC games, and 50 Hz for PAL games.");
        });

        ui.heading("Input");
        ui.horizontal(|ui| {
            ui.label("Driver:");
            combo(ui, "input-driver", drivers::INPUT, &mut self.driver_choice[2]);
            let label = if self.driver_choice[2] != self.active_input { "Change" } else { "Reload" };
            if ui.button(label).on_hover_text("A driver reload can be used to detect hotplugged devices.\nThis is useful for APIs that lack auto-hotplug support,\nsuch as DirectInput and SDL.").clicked() {
                change = Some(2);
            }
            ui.label(format!("Active driver: {}", self.active_input));
        });

        ui.heading("Synchronization Mode Presets:");
        ui.label("Adaptive Sync: requires G-sync or FreeSync monitor.\nDynamic Rate Control: requires monitor and SNES refresh rates to match.");
        ui.horizontal(|ui| {
            if ui.button("Adaptive Sync").clicked() {
                if !acaps.blocking {
                    self.message = Some(("Failure".into(), "Sorry, the current driver configuration is not compatible with adaptive sync mode.\nAdaptive sync requires audio synchronization support.".into()));
                } else {
                    let s = &mut self.program.settings;
                    if vcaps.exclusive {
                        s.video.exclusive = true;
                    }
                    if vcaps.blocking {
                        s.video.blocking = false;
                    }
                    s.audio.blocking = true;
                    if acaps.dynamic {
                        s.audio.dynamic = false;
                    }
                    self.message = Some(("Success".into(), "Adaptive sync works best in fullscreen exclusive mode.\nUse the lowest audio latency setting your system can manage.\nA G-sync or FreeSync monitor is required.\nAdaptive sync must be enabled in your driver settings panel.".into()));
                }
            }
            if ui.button("Dynamic Rate Control").clicked() {
                if !vcaps.blocking || !acaps.dynamic {
                    self.message = Some(("Failure".into(), "Sorry, the current driver configuration is not compatible with dynamic rate control mode.\nDynamic rate control requires video synchronization and audio dynamic rate support.".into()));
                } else {
                    let s = &mut self.program.settings;
                    s.video.blocking = true;
                    if acaps.exclusive {
                        s.audio.exclusive = true;
                    }
                    if acaps.blocking {
                        s.audio.blocking = false;
                    }
                    s.audio.dynamic = true;
                    self.message = Some(("Success".into(), "Dynamic rate control requires your monitor to be running at:\n60hz refresh rate for NTSC games, 50hz refresh rate for PAL games.\nUse the lowest audio latency setting your system can manage.".into()));
                }
            }
        });
        if let Some(kind) = change {
            self.driver_change(kind);
        }
    }

    // ------------------------------------------------------------------ tools window (tools/*.cpp)

    fn tools_window(&mut self, ctx: &egui::Context) {
        let mut open = self.tools_open;
        egui::Window::new("Tools").open(&mut open).default_size([640.0, 480.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.tools_tab, ToolsTab::CheatFinder, "Cheat Finder");
                ui.selectable_value(&mut self.tools_tab, ToolsTab::CheatEditor, "Cheat Editor");
                ui.selectable_value(&mut self.tools_tab, ToolsTab::StateManager, "State Manager");
                ui.selectable_value(&mut self.tools_tab, ToolsTab::ManifestViewer, "Manifest Viewer");
            });
            ui.separator();
            if self.program.session.is_none() {
                ui.label("No game loaded.");
                return;
            }
            match self.tools_tab {
                ToolsTab::CheatFinder => self.cheat_finder(ui),
                ToolsTab::CheatEditor => self.cheat_editor(ui),
                ToolsTab::StateManager => self.state_manager(ui),
                ToolsTab::ManifestViewer => self.manifest_viewer(ui),
            }
        });
        self.tools_open = open;
    }

    fn cheat_finder(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
            egui::Grid::new("finder").striped(true).show(ui, |ui| {
                ui.strong("Address");
                ui.strong("Value");
                ui.end_row();
                let list = self.program.finder.clone();
                for c in list.iter().take(4096) {
                    let width = (c.size as usize + 1) * 2;
                    if ui.button(format!("0x{:06x}", c.address)).on_hover_text("Add to Cheat Editor").clicked() {
                        self.cheat_name = format!("Cheat 0x{:06x}", c.address);
                        self.cheat_code = Program::finder_code(c);
                        self.tools_tab = ToolsTab::CheatEditor;
                    }
                    ui.label(format!("0x{:0w$x} ({})", c.value, c.value, w = width));
                    ui.end_row();
                }
            });
        });
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(&mut self.finder_value).hint_text("value ($hex, #dec)").desired_width(100.0));
            egui::ComboBox::from_id_salt("fsize").selected_text(["Byte", "Word", "Long"][self.finder_size as usize]).show_ui(ui, |ui| {
                for (n, l) in ["Byte", "Word", "Long"].iter().enumerate() {
                    ui.selectable_value(&mut self.finder_size, n as u32, *l);
                }
            });
            egui::ComboBox::from_id_salt("fmode").selected_text(["=", "!=", ">=", "<=", ">", "<"][self.finder_mode as usize]).show_ui(ui, |ui| {
                for (n, l) in ["=", "!=", ">=", "<=", ">", "<"].iter().enumerate() {
                    ui.selectable_value(&mut self.finder_mode, n as u32, *l);
                }
            });
            egui::ComboBox::from_id_salt("fspan").selected_text(["WRAM", "All"][self.finder_span as usize]).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.finder_span, 0, "WRAM");
                ui.selectable_value(&mut self.finder_span, 1, "All");
            });
            if ui.button("Scan").clicked() {
                let t = self.finder_value.trim().replace('$', "0x").replace('#', "");
                let v = if let Some(h) = t.strip_prefix("0x") { u32::from_str_radix(h, 16).unwrap_or(0) } else { t.parse().unwrap_or(0) };
                self.program.finder_scan(self.finder_size, self.finder_mode, self.finder_span == 1, v);
            }
            if ui.button("Clear").clicked() {
                self.program.finder.clear();
            }
        });
    }

    fn cheat_editor(&mut self, ui: &mut egui::Ui) {
        let mut changed = false;
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            let mut remove = None;
            for (i, c) in self.program.cheats.iter_mut().enumerate() {
                ui.horizontal(|ui| {
                    changed |= ui.checkbox(&mut c.enable, "").changed();
                    if ui.selectable_label(self.cheat_selected == Some(i), &c.name).clicked() {
                        self.cheat_selected = Some(i);
                        self.cheat_name = c.name.clone();
                        self.cheat_code = c.code.replace('+', "\n");
                    }
                    if ui.small_button("Remove").clicked() {
                        remove = Some(i);
                    }
                });
            }
            if let Some(i) = remove {
                self.program.cheats.remove(i);
                self.cheat_selected = None;
                changed = true;
            }
        });
        ui.separator();
        ui.horizontal(|ui| {
            ui.label("Name:");
            ui.text_edit_singleline(&mut self.cheat_name);
        });
        ui.label("Code(s) — Game Genie, Pro Action Replay or address=data / address=compare?data, one per line:");
        ui.add(egui::TextEdit::multiline(&mut self.cheat_code).desired_rows(3).font(egui::TextStyle::Monospace));
        ui.horizontal(|ui| {
            let decoded: Option<Vec<String>> = self.cheat_code.split(['\n', '+']).map(|c| c.trim()).filter(|c| !c.is_empty()).map(snes::cheat::decode_snes).collect();
            let valid = decoded.as_ref().map(|d| !d.is_empty()).unwrap_or(false) && !self.cheat_name.trim().is_empty();
            if ui.add_enabled(valid, egui::Button::new("Add")).clicked() {
                self.program.cheats.push(crate::program::Cheat { name: self.cheat_name.trim().into(), code: decoded.clone().unwrap().join("+"), enable: true });
                self.program.cheats.sort_by(|a, b| a.name.cmp(&b.name));
                changed = true;
            }
            if ui.add_enabled(valid && self.cheat_selected.is_some(), egui::Button::new("Modify")).clicked() {
                if let Some(c) = self.cheat_selected.and_then(|i| self.program.cheats.get_mut(i)) {
                    c.name = self.cheat_name.trim().into();
                    c.code = decoded.clone().unwrap().join("+");
                }
                changed = true;
            }
            if !valid && !self.cheat_code.trim().is_empty() {
                ui.colored_label(egui::Color32::LIGHT_RED, "invalid code");
            }
        });
        ui.horizontal(|ui| {
            if ui.button("Find Cheats …").clicked() {
                match self.program.find_database_cheats() {
                    Some((name, list)) => self.database = Some((name, list.into_iter().map(|(d, c)| (d, c, false)).collect())),
                    None => {
                        rfd::MessageDialog::new().set_title("bsnes").set_description("Sorry, no cheats were found for this game.").show();
                    }
                }
            }
            if ui.button("Remove All").clicked() {
                self.program.cheats.clear();
                changed = true;
            }
            if ui.checkbox(&mut self.program.settings.emulator.cheats_enable, "Enable Cheats").changed() {
                changed = true;
            }
        });
        if changed {
            self.program.synchronize_cheats();
            self.program.save_cheats();
            self.program.settings.save();
        }
    }

    fn database_window(&mut self, ctx: &egui::Context) {
        let Some((name, list)) = self.database.as_mut() else { return };
        let mut open = true;
        let mut add = false;
        egui::Window::new(format!("Cheat Database — {}", name)).open(&mut open).default_size([520.0, 400.0]).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (d, _, sel) in list.iter_mut() {
                    ui.checkbox(sel, d.as_str());
                }
            });
            ui.horizontal(|ui| {
                if ui.button("Select All").clicked() {
                    list.iter_mut().for_each(|x| x.2 = true);
                }
                if ui.button("Unselect All").clicked() {
                    list.iter_mut().for_each(|x| x.2 = false);
                }
                if ui.button("Add Cheats").clicked() {
                    add = true;
                }
            });
        });
        if add {
            let list = self.database.take().map(|d| d.1).unwrap_or_default();
            for (d, c, sel) in list {
                if sel && !self.program.cheats.iter().any(|x| x.code == c) {
                    self.program.cheats.push(crate::program::Cheat { name: d, code: c, enable: false });
                }
            }
            self.program.cheats.sort_by(|a, b| a.name.cmp(&b.name));
            self.program.save_cheats();
            self.program.synchronize_cheats();
        } else if !open {
            self.database = None;
        }
    }

    fn state_manager(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.state_kind, 0, "Quick States");
            ui.selectable_value(&mut self.state_kind, 1, "Managed States");
        });
        let kind = if self.state_kind == 0 { "Quick/" } else { "Managed/" };
        let states = self.program.available_states(kind);
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                egui::ScrollArea::vertical().max_height(260.0).min_scrolled_width(260.0).show(ui, |ui| {
                    for s in &states {
                        let title = s.name.trim_start_matches(kind).to_string();
                        if ui.selectable_label(self.state_selected.as_deref() == Some(&s.name), format!("{}   {}", title, datetime(s.timestamp))).clicked() {
                            self.state_selected = Some(s.name.clone());
                            self.state_name = title;
                        }
                    }
                });
            });
            // preview
            if let Some(sel) = self.state_selected.clone() {
                let need = self.state_preview.as_ref().map(|(n, _)| n != &sel).unwrap_or(true);
                if need {
                    if let Some(px) = self.program.state_preview(&sel) {
                        let mut rgba = Vec::with_capacity(256 * 240 * 4);
                        for c in px {
                            let c = c as usize & 0x7fff;
                            let p = self.video.palette.colors[c];
                            rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, p as u8, 255]);
                        }
                        let img = egui::ColorImage::from_rgba_unmultiplied([256, 240], &rgba);
                        self.state_preview = Some((sel.clone(), ui.ctx().load_texture("state-preview", img, egui::TextureOptions::NEAREST)));
                    } else {
                        self.state_preview = None;
                    }
                }
                if let Some((_, t)) = &self.state_preview {
                    ui.image((t.id(), egui::vec2(256.0, 224.0)));
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Name:");
            ui.text_edit_singleline(&mut self.state_name);
        });
        ui.horizontal(|ui| {
            let sel = self.state_selected.clone();
            if ui.add_enabled(sel.is_some(), egui::Button::new("Load")).clicked() {
                self.program.load_state(sel.as_ref().unwrap());
            }
            if ui.add_enabled(sel.is_some(), egui::Button::new("Save")).clicked() {
                self.program.save_state(sel.as_ref().unwrap());
                self.state_preview = None;
            }
            let name = self.state_name.trim().replace('/', "-");
            if ui.add_enabled(self.state_kind == 1 && !name.is_empty(), egui::Button::new("Add")).clicked() {
                let n = format!("Managed/{}", name);
                self.program.save_state(&n);
                self.state_selected = Some(n);
                self.state_preview = None;
            }
            if ui.add_enabled(sel.is_some() && self.state_kind == 1 && !name.is_empty(), egui::Button::new("Rename")).clicked() {
                let to = format!("Managed/{}", name);
                if self.program.rename_state(sel.as_ref().unwrap(), &to) {
                    self.state_selected = Some(to);
                }
            }
            if ui.add_enabled(sel.is_some(), egui::Button::new("Remove")).clicked() {
                self.program.remove_state(sel.as_ref().unwrap());
                self.state_selected = None;
                self.state_preview = None;
            }
        });
    }

    fn manifest_viewer(&mut self, ui: &mut egui::Ui) {
        let Some(s) = self.program.session.as_ref() else { return };
        ui.label(format!("{}{}", s.location, if s.verified { "  (verified)" } else { "" }));
        let mut text = s.sys.cart.manifest();
        egui::ScrollArea::both().show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut text).font(egui::TextStyle::Monospace).desired_width(f32::INFINITY).interactive(true));
        });
    }

    /// Help > About. bsnes-rs is a modified version of bsnes, so the dialog says so and shows
    /// the legal notices (copyright, licence, no warranty) GPLv3 section 5 asks for.
    fn about_windows(&mut self, ctx: &egui::Context) {
        use crate::about;
        egui::Window::new("About bsnes").open(&mut self.about_bsnes).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.set_width(460.0);
            ui.heading(about::NAME);
            ui.label(format!("Version {} (Rust port of bsnes v{})", about::VERSION, about::BSNES_VERSION));
            ui.label(about::DESCRIPTION);
            ui.label(about::MODIFIED);
            ui.add_space(6.0);
            ui.label(about::COPYRIGHT_BSNES);
            ui.label(about::COPYRIGHT_PORT);
            ui.label(format!("License: {}", about::LICENSE));
            ui.add_space(6.0);
            ui.label(about::WARRANTY);
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.hyperlink_to("Source code", about::SOURCE_URL);
                ui.hyperlink_to("Original bsnes", about::BSNES_URL);
                ui.hyperlink_to("GNU GPL", about::GPL_URL);
            });
            ui.collapsing("Credits and third-party notices", |ui| {
                egui::ScrollArea::vertical().max_height(280.0).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(about::NOTICE).monospace().small()).wrap());
                });
            });
        });
        egui::Window::new("About SameBoy").open(&mut self.about_sameboy).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading("SameBoy");
            ui.label("Game Boy emulator used by bsnes for the Super Game Boy (version 1.0.2, ported to Rust)");
            ui.label("Copyright © 2015–2025 Lior Halphon");
            ui.label("License: Expat (MIT)");
            ui.hyperlink_to("Website", "https://sameboy.github.io");
        });
    }

    fn unverified_modal(&mut self, ctx: &egui::Context) {
        if self.pending_load.is_none() {
            return;
        }
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("unverified")).show(ctx, |ui| {
            ui.label("Warning: this game image is unverified.\nRunning it *may* be a security risk.\n\nDo you wish to run the game anyway?");
            ui.horizontal(|ui| {
                if ui.button("Always").clicked() {
                    choice = Some(2);
                }
                if ui.button("Yes").clicked() {
                    choice = Some(1);
                }
                if ui.button("No").clicked() {
                    choice = Some(0);
                }
            });
        });
        match choice {
            Some(0) => {
                self.pending_load = None;
                self.program.unload();
                self.program.show_message("Game loading cancelled");
            }
            Some(n) => {
                if n == 2 {
                    self.program.settings.emulator.warn_on_unverified_games = false;
                    self.program.settings.save();
                }
                self.pending_load = None;
                self.program.set_run_mode(RunMode::Run);
            }
            None => {}
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let (open, pak, quit) = ctx.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::O),
                i.consume_key(egui::Modifiers::COMMAND | egui::Modifiers::SHIFT, egui::Key::O),
                i.consume_key(egui::Modifiers::COMMAND, egui::Key::Q),
            )
        });
        if pak {
            self.open_pak_dialog();
        } else if open {
            self.open_game_dialog();
        }
        if quit {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        // dropped files load like the System > Load Game menu
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
        if let Some(p) = dropped.first() {
            self.load(p);
        }
    }
}

impl crate::host::App for BsnesApp {
    /// Video > Synchronize: present on the display's vertical blank (CAMetalLayer displaySyncEnabled)
    fn display_sync(&self) -> bool {
        self.program.settings.video.blocking && drivers::video_caps(&self.active_video).blocking && self.throttle
    }

    /// Settings > Video > Display
    fn display_mode(&self) -> crate::host::DisplayMode {
        let v = &self.program.settings.video;
        crate::host::DisplayMode { managed: v.color_space != "Native", hdr: v.hdr }
    }

    fn set_headroom(&mut self, current: f32, potential: f32) {
        self.edr = (current, potential);
    }

    fn ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if let Some((rom, a, b)) = self.initial.take() {
            self.load_with_slots(&rom, a.as_deref(), b.as_deref());
        }
        self.handle_shortcuts(&ctx);
        let title = match &self.program.session {
            Some(s) => s.title.clone(),
            None => "bsnes".into(),
        };
        // a viewport command makes egui repaint at once, so only send the title when it changes
        if self.window_title.as_deref() != Some(title.as_str()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.window_title = Some(title);
        }

        let chrome = !(self.fullscreen || self.pseudo_fullscreen);
        if chrome {
            egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
            if self.program.settings.general.status_bar {
                egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
            }
        }
        let mut hover = false;
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
            hover = self.viewport(ui);
        });
        if self.settings_open {
            self.settings_window(&ctx);
        }
        if self.tools_open {
            self.tools_window(&ctx);
        }
        self.database_window(&ctx);
        self.about_windows(&ctx);
        self.unverified_modal(&ctx);
        self.driver_confirm_modal(&ctx);
        self.message_modal(&ctx);

        self.step(&ctx, hover);
        self.automation(&ctx);
        // Redraw at full rate only while every pass shows something new: a running game, the
        // snow animation, a binding capture or a test run. Otherwise wake a few times a second,
        // which keeps gamepad hotkeys (they raise no window events) and status timeouts alive;
        // window events and egui animations still repaint at once.
        let snow = self.program.session.is_none() && self.program.settings.video.snow;
        if !self.program.inactive() || snow || self.capture.is_some() || self.test.is_some() {
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(IDLE_POLL);
        }
    }

    fn on_exit(&mut self) {
        self.program.unload();
        let mut s = std::mem::take(&mut self.program.settings);
        self.program.input.store(&mut s);
        s.save();
    }
}

#[cfg(test)]
#[path = "ui_tests.rs"]
mod tests;
