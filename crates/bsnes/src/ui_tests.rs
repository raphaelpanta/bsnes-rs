//! Interactive tests: drive the real GUI (BsnesApp) with egui_kittest — clicking menu items
//! by label, pressing keys, typing — and check the emulator's reaction.

use super::*;
use egui_kittest::kittest::Queryable;
use egui_kittest::Harness;

const ROM: &str = "../../testdata/peterlemon/PPU/Mode7/StarWars/StarWars.sfc";

struct Fixture {
    dir: PathBuf,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn test_settings() -> Settings {
    let mut s = Settings::default();
    s.ephemeral = true;
    s.input.defocus = "Allow".into(); // the test harness window is never "focused"
    s.audio.blocking = false;
    s.audio.mute = true;
    s.emulator.auto_save_memory = false;
    s.emulator.hack.entropy = "None".into();
    s
}

/// None (the test is skipped) without the test ROM or the boot ROMs, which are not part of the
/// repository.
fn harness_with(name: &str, rom: Option<Vec<u8>>, prompt: Option<Arc<dyn Fn(snes::platform::PathId) -> Option<snes::platform::GameSlot> + Send + Sync>>) -> Option<(Harness<'static, BsnesApp>, Fixture)> {
    let firmware = crate::program::test_firmware_dir()?;
    let dir = std::env::temp_dir().join(format!("bsnes-ui-{}-{}", name, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("game.sfc");
    match rom {
        Some(data) => std::fs::write(&path, data).unwrap(),
        None => {
            let src = Path::new(env!("CARGO_MANIFEST_DIR")).join(ROM);
            if !src.exists() {
                eprintln!("SKIPPED: {} missing", src.display());
                return None;
            }
            std::fs::copy(&src, &path).unwrap();
        }
    }
    let initial = Some((path, None, None));
    let mut app = BsnesApp::new(&egui::Context::default(), test_settings(), initial);
    app.set_firmware_dirs(None, Some(firmware));
    app.slot_prompt = prompt;
    app.throttle = false;
    let harness = Harness::builder().with_size(egui::vec2(800.0, 640.0)).with_max_steps(10_000).build_ui_state(|ui, app: &mut BsnesApp| crate::host::App::ui(app, ui), app);
    Some((harness, Fixture { dir }))
}

fn steps(h: &mut Harness<'static, BsnesApp>, n: usize) {
    for _ in 0..n {
        h.step();
    }
}

/// Open a top-level menu (the popup appears on the frame after the click).
fn open_menu(h: &mut Harness<'static, BsnesApp>, menu: &str) {
    h.get_by_label(menu).click();
    steps(h, 2);
}

/// Hover a submenu so it opens.
fn open_submenu(h: &mut Harness<'static, BsnesApp>, submenu: &str) {
    h.get_by_label(submenu).hover();
    steps(h, 3);
}

fn click_menu(h: &mut Harness<'static, BsnesApp>, menu: &str, item: &str) {
    open_menu(h, menu);
    h.get_by_label(item).click();
    steps(h, 2);
}

#[test]
fn menus_drive_the_emulator() {
    let Some((mut h, _f)) = harness_with("menus", None, None) else { return };
    steps(&mut h, 30);
    assert!(h.state().program.session.is_some(), "game loaded from the command line");
    assert!(h.state().program.frames > 0, "emulation runs");

    // System > Reset System
    click_menu(&mut h, "System", "Reset System");
    assert_eq!(h.state().program.status().0, "System reset");

    // Tools > Run Mode > Pause, then Run
    open_menu(&mut h, "Tools");
    open_submenu(&mut h, "Run Mode");
    h.get_by_label("Pause").click();
    steps(&mut h, 3);
    assert_eq!(h.state().program.run_mode, RunMode::Pause);
    let paused_at = h.state().program.frames;
    steps(&mut h, 5);
    assert_eq!(h.state().program.frames, paused_at, "no frames while paused");
    assert_eq!(h.state().program.status().1, "Paused");

    // Settings > Filter > HQ2x changes the presented frame size
    h.state_mut().program.set_run_mode(RunMode::Run);
    open_menu(&mut h, "Settings");
    open_submenu(&mut h, "Filter");
    h.get_by_label("HQ2x").click();
    steps(&mut h, 4);
    assert_eq!(h.state().program.settings.video.filter, "HQ2x");
    assert_eq!(h.state().video.frame.width, 512);

    // Settings > Output > Show Overscan Area
    open_menu(&mut h, "Settings");
    open_submenu(&mut h, "Output");
    h.get_by_label("Show Overscan Area").click();
    steps(&mut h, 3);
    assert!(h.state().program.settings.video.overscan);

    // Tools > Speed > 50%
    open_menu(&mut h, "Tools");
    open_submenu(&mut h, "Speed");
    h.get_by_label("50% (Slowest)").click();
    steps(&mut h, 2);
    assert_eq!(h.state().program.speed, 0.5);

    // System > Unload Game
    click_menu(&mut h, "System", "Unload Game");
    assert!(h.state().program.session.is_none());
}

#[test]
fn hotkeys_from_the_keyboard() {
    let Some((mut h, f)) = harness_with("hotkeys", None, None) else { return };
    steps(&mut h, 20);
    // F2 = Save State (slot 1), F4 = Load State
    h.key_press(egui::Key::F2);
    steps(&mut h, 3);
    assert!(f.dir.join("game.bsz").exists(), "F2 saved a quick state");
    assert!(h.state().program.has_state("Quick/Slot 1"));
    h.key_press(egui::Key::F4);
    steps(&mut h, 3);
    assert_eq!(h.state().program.status().0, "Loaded [Slot 1]");
    // F7 = Increment State Slot
    h.key_press(egui::Key::F7);
    steps(&mut h, 3);
    assert_eq!(h.state().program.quick_slot, 1);
    // P = Pause Emulation (toggle)
    h.key_press(egui::Key::P);
    steps(&mut h, 3);
    assert_eq!(h.state().program.run_mode, RunMode::Pause);
    h.key_press(egui::Key::P);
    steps(&mut h, 3);
    assert_eq!(h.state().program.run_mode, RunMode::Run);
    // O = Frame Advance: one frame per press
    h.key_press(egui::Key::O);
    steps(&mut h, 3);
    assert_eq!(h.state().program.run_mode, RunMode::FrameAdvance);
    let f0 = h.state().program.frames;
    steps(&mut h, 4);
    assert_eq!(h.state().program.frames, f0, "frame advance waits");
    h.key_press(egui::Key::O);
    steps(&mut h, 4);
    assert_eq!(h.state().program.frames, f0 + 1, "one frame advanced");
    h.state_mut().program.set_run_mode(RunMode::Run);
    // Tab held = Fast Forward
    h.key_down(egui::Key::Tab);
    steps(&mut h, 2);
    assert!(h.state().program.fast_forwarding);
    h.key_up(egui::Key::Tab);
    steps(&mut h, 2);
    assert!(!h.state().program.fast_forwarding);
    // F12 = Capture Screenshot
    h.key_press(egui::Key::F12);
    steps(&mut h, 3);
    assert!(f.dir.join("game-001.bmp").exists(), "F12 captured a screenshot");
    // M = Toggle Mute
    let m = h.state().program.settings.audio.mute;
    h.key_press(egui::Key::M);
    steps(&mut h, 3);
    assert_ne!(h.state().program.settings.audio.mute, m);
    // F5 = Reset Emulation
    h.key_press(egui::Key::F5);
    steps(&mut h, 3);
    assert_eq!(h.state().program.status().0, "System reset");
}

#[test]
fn input_binding_capture_and_emulated_input() {
    let Some((mut h, _f)) = harness_with("binding", None, None) else { return };
    steps(&mut h, 10);
    click_menu(&mut h, "Settings", "Input …");
    assert!(h.state().settings_open);
    steps(&mut h, 8); // let the window settle its layout before clicking inside it
    // the B button's first mapping is "Keyboard Z"; click it and press K
    h.get_by_label("Keyboard Z").click();
    steps(&mut h, 2);
    assert!(h.state().capture.is_some(), "waiting for an input");
    std::thread::sleep(Duration::from_millis(300));
    h.key_down(egui::Key::K);
    steps(&mut h, 3);
    h.key_up(egui::Key::K);
    steps(&mut h, 2);
    assert!(h.state().capture.is_none(), "capture finished");
    let b = &h.state().program.input.ports[0].devices[1].mappings.iter().find(|m| m.name == "B").unwrap().bindings[0];
    assert_eq!(b, "Keyboard/K");
    assert_eq!(h.state().program.settings.input.mappings.get("Controller Port 1/Gamepad/B").map(|s| s.starts_with("Keyboard/K")), Some(true), "stored in settings");
    // close settings so key presses reach the game, then hold K: the SNES sees B pressed
    h.state_mut().settings_open = false;
    h.key_down(egui::Key::K);
    steps(&mut h, 2);
    let st = h.state().program.input.emulated(h.state().program.device_ports);
    assert_eq!(st.ports[0][snes::controller::gamepad::B], 1, "mapped key drives the emulated pad");
    h.key_up(egui::Key::K);
    steps(&mut h, 2);
    let st = h.state().program.input.emulated(h.state().program.device_ports);
    assert_eq!(st.ports[0][snes::controller::gamepad::B], 0);
    // right-click clears a mapping
    h.state_mut().settings_open = true;
    steps(&mut h, 2);
    h.get_by_label("Keyboard K").click_secondary();
    steps(&mut h, 2);
    let b = &h.state().program.input.ports[0].devices[1].mappings.iter().find(|m| m.name == "B").unwrap().bindings[0];
    assert!(b.is_empty());
}

#[test]
fn hotkey_rebinding_and_logic() {
    let Some((mut h, _f)) = harness_with("hotkeybind", None, None) else { return };
    steps(&mut h, 10);
    click_menu(&mut h, "Settings", "Hotkeys …");
    steps(&mut h, 8);
    // "Pause Emulation" is bound to Keyboard P; rebind it to L
    h.get_by_label("Keyboard P").click();
    steps(&mut h, 2);
    std::thread::sleep(Duration::from_millis(300));
    h.key_down(egui::Key::L);
    steps(&mut h, 3);
    h.key_up(egui::Key::L);
    steps(&mut h, 2);
    let hk = h.state().program.input.hotkeys.iter().find(|k| k.name == "Pause Emulation").unwrap().bindings[0].clone();
    assert_eq!(hk, "Keyboard/L");
    h.state_mut().settings_open = false;
    steps(&mut h, 2);
    h.key_press(egui::Key::L);
    steps(&mut h, 3);
    assert_eq!(h.state().program.run_mode, RunMode::Pause, "rebound hotkey works");
    // AND logic radio
    h.state_mut().settings_open = true;
    steps(&mut h, 2);
    h.get_by_label("AND").click();
    steps(&mut h, 2);
    assert_eq!(h.state().program.settings.input.hotkey_logic, "and");
}

#[test]
fn cheat_editor_through_the_ui() {
    let Some((mut h, f)) = harness_with("cheats", None, None) else { return };
    steps(&mut h, 10);
    click_menu(&mut h, "Tools", "Cheat Editor …");
    assert!(h.state().tools_open);
    h.state_mut().cheat_name = "Infinite test".into();
    h.state_mut().cheat_code = "7E0100:42".into(); // invalid format -> Add disabled
    steps(&mut h, 2);
    assert!(h.query_by_label("invalid code").is_some());
    h.state_mut().cheat_code = "7e0100=42".into();
    steps(&mut h, 2);
    h.get_by_label("Add").click();
    steps(&mut h, 5);
    assert_eq!(h.state().program.cheats.len(), 1);
    assert!(f.dir.join("game.cht").exists());
    assert_eq!(h.state().program.session.as_ref().unwrap().sys.cpu.wram[0x100], 0x42, "cheat applied");
}

#[test]
fn state_manager_through_the_ui() {
    let Some((mut h, _f)) = harness_with("statemgr", None, None) else { return };
    steps(&mut h, 30);
    click_menu(&mut h, "Tools", "State Manager …");
    h.state_mut().state_name = "My state".into();
    steps(&mut h, 2);
    h.get_by_label("Add").click();
    steps(&mut h, 3);
    let states = h.state().program.available_states("Managed/");
    assert_eq!(states.len(), 1);
    assert_eq!(states[0].name, "Managed/My state");
    steps(&mut h, 3);
    assert!(h.state().state_preview.is_some(), "preview shown");
    h.get_by_label("Load").click();
    steps(&mut h, 2);
    assert_eq!(h.state().program.status().0, "Loaded [My state]");
    h.get_by_label("Remove").click();
    steps(&mut h, 2);
    assert!(h.state().program.available_states("Managed/").is_empty());
}

/// Super Game Boy board: the core asks for the Game Boy cartridge through the UI's slot prompt.
#[test]
fn slot_prompt_for_super_game_boy() {
    if !crate::program::test_firmware_dir().is_some_and(|dir| dir.join("sgb1.boot.rom").is_file()) {
        eprintln!("SKIPPED: sgb1.boot.rom missing");
        return;
    }
    let gb = {
        let mut rom = vec![0u8; 0x8000];
        rom[0x100..0x104].copy_from_slice(&[0x00, 0xC3, 0x50, 0x01]);
        rom[0x134..0x13B].copy_from_slice(b"SGBTEST");
        rom[0x146] = 0x03;
        rom[0x14B] = 0x33;
        let mut chk: u8 = 0;
        for a in 0x134..=0x14C {
            chk = chk.wrapping_sub(rom[a]).wrapping_sub(1);
        }
        rom[0x14D] = chk;
        rom[0x150..0x156].copy_from_slice(&[0x3E, 0x91, 0xE0, 0x40, 0x18, 0xFE]);
        rom
    };
    let sfc = {
        let mut rom = vec![0u8; 0x8000];
        let code = [0x78, 0x18, 0xFB, 0xA9, 0x81, 0x8D, 0x03, 0x60, 0xAD, 0x00, 0x60, 0x8D, 0x10, 0x00, 0x80, 0xF8];
        rom[..code.len()].copy_from_slice(&code);
        rom[0x7fc0..0x7fd5].copy_from_slice(b"SUPER GAMEBOY        ");
        rom[0x7fd5] = 0x20;
        rom[0x7fd6] = 0xE3;
        rom[0x7fd7] = 0x08;
        rom[0x7fd9] = 0x01;
        rom[0x7ffd] = 0x80;
        rom
    };
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = asked.clone();
    let prompt: Arc<dyn Fn(snes::platform::PathId) -> Option<snes::platform::GameSlot> + Send + Sync> = Arc::new(move |id| {
        assert_eq!(id, snes::platform::PathId::GameBoy);
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Some(snes::platform::GameSlot { location: "/tmp/test.gb".into(), program: gb.clone(), ..Default::default() })
    });
    let Some((mut h, _f)) = harness_with("sgb", Some(sfc), Some(prompt)) else { return };
    steps(&mut h, 60);
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "the UI prompted for the Game Boy cartridge once");
    let s = h.state().program.session.as_ref().expect("Super Game Boy loaded");
    assert!(s.sys.cart.has.icd);
    assert_ne!(s.sys.cpu.wram[0x10], 0, "Game Boy LCD row counter visible to the SNES");
}


#[test]
fn drivers_panel_changes_drivers_like_bsnes() {
    let Some((mut h, _f)) = harness_with("drivers", None, None) else { return };
    steps(&mut h, 10);
    assert_eq!(h.state().active_video, "Metal");
    assert_eq!(h.state().active_input, "Quartz");
    click_menu(&mut h, "Settings", "Drivers …");
    steps(&mut h, 8);
    assert!(h.query_by_label("Active driver: Metal").is_some());
    assert!(h.query_by_label("Active driver: Quartz").is_some());

    // input driver -> None: applies at once (bsnes never asks for "None"); keys stop reaching the game
    h.state_mut().driver_choice[2] = "None".into();
    steps(&mut h, 2);
    h.get_by_label("Change").click();
    steps(&mut h, 3);
    assert_eq!(h.state().active_input, "None");
    assert_eq!(h.state().program.settings.input.driver, "None");
    assert!(h.state().driver_confirm.is_none());
    h.state_mut().settings_open = false;
    h.key_down(egui::Key::Z);
    steps(&mut h, 2);
    let st = h.state().program.input.emulated(h.state().program.device_ports);
    assert_eq!(st.ports[0][snes::controller::gamepad::B], 0, "no input driver, no input");
    h.key_up(egui::Key::Z);
    h.state_mut().settings_open = true;
    steps(&mut h, 4);

    // video driver -> None, then back to Metal: with a game loaded bsnes asks first
    h.state_mut().driver_choice[0] = "None".into();
    steps(&mut h, 2);
    h.get_by_label("Change").click();
    steps(&mut h, 3);
    assert_eq!(h.state().active_video, "None");
    h.state_mut().driver_choice[0] = "Metal".into();
    steps(&mut h, 2);
    h.get_by_label("Change").click();
    steps(&mut h, 3);
    assert_eq!(h.state().driver_confirm, Some(0), "incompatible-driver warning shown");
    assert_eq!(h.state().active_video, "None", "nothing changes until answered");
    h.get_by_label("Yes").click();
    steps(&mut h, 3);
    assert_eq!(h.state().active_video, "Metal");
    assert!(h.state().program.has_state("Quick/Undo"), "an undo state is saved before the switch");
    assert!(!h.state().program.settings.general.crashed, "crash flag cleared after a successful switch");

    // presets check the drivers' capabilities: no audio driver -> adaptive sync fails
    h.state_mut().driver_choice[1] = "None".into();
    steps(&mut h, 2);
    h.get_by_label("Change").click();
    steps(&mut h, 3);
    assert_eq!(h.state().active_audio, "None");
    h.get_by_label("Adaptive Sync").click();
    steps(&mut h, 3);
    assert_eq!(h.state().message.as_ref().map(|m| m.0.as_str()), Some("Failure"));
    h.get_by_label("OK").click();
    steps(&mut h, 2);
    assert!(h.state().message.is_none());
    h.get_by_label("Dynamic Rate Control").click();
    steps(&mut h, 3);
    assert_eq!(h.state().message.as_ref().map(|m| m.0.as_str()), Some("Failure"));
}

/// The boot ROMs are the user's to supply: the Help menu leads to the folder they go in.
#[test]
fn help_menu_offers_the_firmware_folder() {
    let mut app = BsnesApp::new(&egui::Context::default(), test_settings(), None);
    app.set_firmware_dirs(None, Some(std::env::temp_dir().join("bsnes-ui-firmware-folder")));
    let mut h = Harness::builder().with_size(egui::vec2(800.0, 640.0)).build_ui_state(|ui, app: &mut BsnesApp| crate::host::App::ui(app, ui), app);
    steps(&mut h, 3);
    open_menu(&mut h, "Help");
    h.get_by_label("Open Firmware Folder"); // panics if the item is not there
    h.get_by_label("About bsnes …");
}

#[test]
fn driver_crash_recovery_at_startup() {
    let mut s = test_settings();
    s.general.crashed = true; // a previous run died while initializing drivers
    let app = BsnesApp::new(&egui::Context::default(), s, None);
    let mut h = Harness::builder().with_size(egui::vec2(800.0, 640.0)).build_ui_state(|ui, app: &mut BsnesApp| crate::host::App::ui(app, ui), app);
    steps(&mut h, 3);
    assert!(h.state().message.as_ref().unwrap().1.starts_with("Driver crash detected. Hardware drivers have been disabled."));
    assert_eq!((h.state().active_video.as_str(), h.state().active_audio.as_str(), h.state().active_input.as_str()), ("None", "None", "None"));
    assert!(!h.state().program.settings.general.crashed);
}
