//! bsnes-rs: the bsnes frontend (target-bsnes) for macOS on Apple Silicon.
//!
//! Native macOS drivers: the egui GUI and the video output render with Metal (bsnes's GLSL
//! shader packages are translated to Metal Shading Language), audio plays through a CoreAudio
//! AudioUnit, and input reads the keyboard through Quartz and joypads through IOKit HID.
//! A headless mode drives the same Program for automated runs.

mod about;
mod audio;
mod dialog_test;
mod drivers;
mod host;
mod input;
mod loader;
mod metal;
mod program;
mod screensaver;
mod settings;
mod snow;
mod ui;
mod video;

use program::Program;
use settings::Settings;
use snes::controller::DeviceId;
use std::path::PathBuf;
use std::time::Instant;

struct Options {
    rom: Option<PathBuf>,
    region: Option<String>,
    headless: bool,
    frames: Option<u64>,
    screenshot: Option<PathBuf>,
    port2: Option<DeviceId>,
    firmware_dir: Option<PathBuf>,
    input_script: Vec<(u64, u64, usize)>,
    wav: Option<PathBuf>,
    cheats: Vec<String>,
    accurate_ppu: bool,
    prefer_hle: bool,
    filter: Option<String>,
    run_ahead: Option<u32>,
    entropy: Option<String>,
    dump_raw: Option<PathBuf>,
    slot_a: Option<PathBuf>,
    slot_b: Option<PathBuf>,
    save_state: Option<PathBuf>,
    load_state: Option<PathBuf>,
    fullscreen: bool,
    shader: Option<String>,
    open: Option<String>,
}

/// Name the program was started as ("bsnes" from a cargo build, "bsnes-rs" when installed).
fn program_name() -> String {
    std::env::args_os()
        .next()
        .and_then(|a| std::path::Path::new(&a).file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "bsnes".into())
}

/// Write to stdout and exit successfully (ignores a closed pipe, e.g. `--license | head`).
fn print_and_exit(text: &str) -> ! {
    use std::io::Write;
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes());
    if !text.ends_with('\n') {
        let _ = out.write_all(b"\n");
    }
    let _ = out.flush();
    std::process::exit(0);
}

fn usage() -> ! {
    eprintln!(
        "usage: {} [options] [game]   (game: .sfc/.smc, .zip/.7z archive, or game pak folder)\n\
         options:\n\
         \x20 --version                   print the version, copyright and licence summary\n\
         \x20 --license                   print the credits and third-party notices\n\
         \x20 --fullscreen                start in fullscreen\n\
         \x20 --accurate-ppu              use the cycle-accurate PPU instead of the fast scanline renderer\n\
         \x20 --prefer-hle                use HLE for DSP-n/Cx4/ST010 even when firmware is present\n\
         \x20 --slot FILE                 BS Memory (.bs), Sufami Turbo slot A (.st) or Super Game Boy (.gb) cartridge\n\
         \x20 --slot-b FILE               Sufami Turbo slot B cartridge (.st)\n\
         \x20 --cheat CODE                Game Genie (xxxx-xxxx), Pro Action Replay (xxxxxxxx) or addr=data\n\
         \x20 --port2 gamepad|mouse|multitap|superscope|justifier|justifiers|none\n\
         \x20 --firmware DIR              folder with the boot ROMs (ipl.rom, ...) and coprocessor firmware; searched\n\
         \x20                             before the game's folder and ~/Library/Application Support/bsnes-rs/Firmware\n\
         \x20 --shader NAME               video shader for this run (e.g. \"HD-Smooth\", \"CRT-Royale\", or a .shader folder)\n\
         headless (automation):\n\
         \x20 --headless --frames N       run N frames without a window\n\
         \x20 --screenshot out.png        write the last frame as PNG\n\
         \x20 --wav out.wav               write emulated audio\n\
         \x20 --filter NAME               apply a video filter to the screenshot (e.g. \"HQ2x\")\n\
         \x20 --run-ahead N               run-ahead frames (0-4)\n\
         \x20 --entropy None|Low|High     power-on RAM randomization (Emulator > Hack > Entropy)\n\
         \x20 --dump-raw FILE             (headless) write the last frame as raw 15-bit pixels\n\
         \x20 --press FRAME:LEN:BUTTON    hold a pad-1 button (up,down,left,right,b,a,y,x,l,r,select,start)\n\
         \x20 --load-state FILE.bst / --save-state FILE.bst\n\
         \x20 --region auto|ntsc|pal\n\
         \n\
         Everything else (settings, input mapping, hotkeys, shaders, filters, states, cheats,\n\
         movies, rewind, run-ahead, ...) is in the menus, like bsnes.",
        program_name()
    );
    std::process::exit(1);
}

fn button_by_name(name: &str) -> Option<usize> {
    use snes::controller::gamepad as gp;
    Some(match name.to_lowercase().as_str() {
        "up" => gp::UP,
        "down" => gp::DOWN,
        "left" => gp::LEFT,
        "right" => gp::RIGHT,
        "b" => gp::B,
        "a" => gp::A,
        "y" => gp::Y,
        "x" => gp::X,
        "l" => gp::L,
        "r" => gp::R,
        "select" => gp::SELECT,
        "start" => gp::START,
        _ => return None,
    })
}

fn parse_args() -> Options {
    let mut o = Options {
        rom: None,
        region: None,
        headless: false,
        frames: None,
        screenshot: None,
        port2: None,
        firmware_dir: None,
        input_script: Vec::new(),
        wav: None,
        cheats: Vec::new(),
        accurate_ppu: false,
        prefer_hle: false,
        filter: None,
        run_ahead: None,
        entropy: None,
        dump_raw: None,
        slot_a: None,
        slot_b: None,
        save_state: None,
        load_state: None,
        fullscreen: false,
        shader: None,
        open: None,
    };
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--region" => {
                o.region = Some(match args.next().unwrap_or_default().to_lowercase().as_str() {
                    "ntsc" => "NTSC".into(),
                    "pal" => "PAL".into(),
                    _ => "Auto".into(),
                })
            }
            "--headless" => o.headless = true,
            "--fullscreen" => o.fullscreen = true,
            "--shader" => o.shader = args.next(),
            "--open" => o.open = args.next(),
            "--frames" => o.frames = args.next().and_then(|s| s.parse().ok()),
            "--screenshot" => o.screenshot = args.next().map(PathBuf::from),
            "--wav" => o.wav = args.next().map(PathBuf::from),
            "--filter" => o.filter = args.next(),
            "--run-ahead" => o.run_ahead = args.next().and_then(|s| s.parse().ok()),
            "--entropy" => o.entropy = Some(args.next().unwrap_or_else(|| usage())),
            "--dump-raw" => o.dump_raw = Some(args.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            "--mute" => {}
            "--accurate-ppu" => o.accurate_ppu = true,
            "--prefer-hle" => o.prefer_hle = true,
            "--slot" => o.slot_a = args.next().map(PathBuf::from),
            "--slot-b" => o.slot_b = args.next().map(PathBuf::from),
            "--save-state" => o.save_state = Some(args.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            "--load-state" => o.load_state = Some(args.next().map(PathBuf::from).unwrap_or_else(|| usage())),
            "--cheat" => {
                let c = args.next().unwrap_or_default();
                match snes::cheat::decode_snes(&c) {
                    Some(d) => o.cheats.push(d),
                    None => {
                        eprintln!("invalid cheat code: {}", c);
                        usage();
                    }
                }
            }
            "--firmware" => o.firmware_dir = args.next().map(PathBuf::from),
            "--port2" => {
                o.port2 = Some(match args.next().unwrap_or_default().to_lowercase().as_str() {
                    "mouse" => DeviceId::Mouse,
                    "multitap" => DeviceId::SuperMultitap,
                    "superscope" => DeviceId::SuperScope,
                    "justifier" => DeviceId::Justifier,
                    "justifiers" => DeviceId::Justifiers,
                    "none" => DeviceId::None,
                    _ => DeviceId::Gamepad,
                })
            }
            "--press" => {
                let spec = args.next().unwrap_or_default();
                let p: Vec<&str> = spec.split(':').collect();
                if p.len() == 3 {
                    if let (Ok(f), Ok(l), Some(b)) = (p[0].parse(), p[1].parse(), button_by_name(p[2])) {
                        o.input_script.push((f, l, b));
                        continue;
                    }
                }
                usage();
            }
            "-V" | "--version" => print_and_exit(&about::version_text()),
            "--license" | "--licence" | "--credits" => print_and_exit(about::NOTICE),
            "-h" | "--help" => usage(),
            s if s.starts_with("--") => usage(),
            _ => o.rom = Some(PathBuf::from(a)),
        }
    }
    o
}

fn apply_overrides(o: &Options, s: &mut Settings) {
    if o.accurate_ppu {
        s.emulator.hack.ppu_fast = false;
    }
    if o.prefer_hle {
        s.emulator.hack.coprocessor_prefer_hle = true;
    }
    if let Some(f) = &o.filter {
        s.video.filter = f.clone();
    }
    if let Some(e) = &o.entropy {
        s.emulator.hack.entropy = e.clone();
    }
    if let Some(n) = o.run_ahead {
        s.emulator.run_ahead_frames = n.min(4);
    }
    if let Some(sh) = &o.shader {
        s.video.shader = sh.clone();
    }
    if let Some(p) = o.port2 {
        s.ports.port2 = settings::device_name(p).into();
    }
}

fn run_headless(o: &Options) {
    let Some(rom) = o.rom.clone() else { usage() };
    // headless runs never touch the user's saved settings
    let mut s = Settings::default();
    apply_overrides(o, &mut s);
    s.emulator.auto_save_memory = false;
    let mut program = Program::new(s);
    program.firmware_dir = o.firmware_dir.clone();
    program.user_firmware_dir = Settings::firmware_dir();
    if let Err(e) = program.load(&rom, o.slot_a.as_deref(), o.slot_b.as_deref(), None) {
        eprintln!("error: {}", e);
        std::process::exit(1);
    }
    if !o.cheats.is_empty() {
        for (i, c) in o.cheats.iter().enumerate() {
            program.cheats.push(program::Cheat { name: format!("cli {}", i), code: c.clone(), enable: true });
        }
        program.synchronize_cheats();
    }
    if let Some(path) = &o.load_state {
        match std::fs::read(path).map_err(|e| e.to_string()).and_then(|d| program.load_state_file(&d)) {
            Ok(()) => eprintln!("loaded state {}", path.display()),
            Err(e) => {
                eprintln!("error: failed to load state {}: {}", path.display(), e);
                std::process::exit(1);
            }
        }
    }
    let frames = o.frames.unwrap_or(600);
    let mut samples = Vec::new();
    let mut all = Vec::new();
    let start = Instant::now();
    for f in 0..frames {
        // scripted pad input goes through the movie-less input path
        let mut st = snes::InputState::default();
        for &(at, len, button) in &o.input_script {
            if f >= at && f < at + len {
                st.ports[0][button] = 1;
            }
        }
        // drive the Program like the GUI does, with the scripted input as the emulated pad
        program.scripted_input = Some(st);
        program.run(&mut samples);
        if o.wav.is_some() {
            all.extend_from_slice(&samples);
        }
    }
    let refresh = program.session.as_ref().unwrap().sys.refresh_rate();
    let elapsed = start.elapsed();
    eprintln!(
        "ran {} frames in {:.2?} ({:.1} fps, {:.0}% of real time)",
        frames,
        elapsed,
        frames as f64 / elapsed.as_secs_f64(),
        frames as f64 / elapsed.as_secs_f64() / refresh * 100.0
    );
    if let Some(path) = &o.screenshot {
        let (w, h, rgb) = video::render_rgb(program.session.as_ref().unwrap(), &program.settings);
        match video::write_png(path, w, h, &rgb) {
            Ok(()) => eprintln!("wrote {}", path.display()),
            Err(e) => eprintln!("screenshot failed: {}", e),
        }
    }
    if let Some(path) = &o.dump_raw {
        // u32 width, u32 height, u32 pitch (bytes, = width*2: lines are written packed), then pixels
        let s = program.session.as_ref().unwrap();
        if let Some((buf, pitch, w, h)) = &s.screenshot {
            let mut out = Vec::new();
            for v in [*w as u32, *h as u32, (*w * 2) as u32] {
                out.extend_from_slice(&v.to_le_bytes());
            }
            for y in 0..*h {
                for x in 0..*w {
                    out.extend_from_slice(&buf.get(y * pitch + x).copied().unwrap_or(0).to_le_bytes());
                }
            }
            let _ = std::fs::write(path, out);
        }
    }
    if let Some(path) = &o.save_state {
        let data = program.state_file().unwrap();
        match std::fs::write(path, data) {
            Ok(()) => eprintln!("wrote state {}", path.display()),
            Err(e) => eprintln!("error: failed to save state: {}", e),
        }
    }
    let sys = &mut program.session.as_mut().unwrap().sys;
    if let Some(path) = &o.wav {
        match audio::write_wav(path, sys.sample_rate().round() as u32, &all) {
            Ok(()) => eprintln!("wrote {}", path.display()),
            Err(e) => eprintln!("wav failed: {}", e),
        }
    }
    sys.save();
}

fn main() {
    let o = parse_args();
    if o.headless {
        run_headless(&o);
        return;
    }
    // a GUI test run (--frames N [--screenshot out.png]) uses default settings and saves nothing
    let test = o.frames.map(|n| (n, o.screenshot.clone(), o.open.clone()));
    let mut s = if test.is_some() { Settings::default() } else { Settings::load() };
    s.ephemeral = test.is_some();
    apply_overrides(&o, &mut s);
    let (w, h) = video::window_size(&s);
    let extra = 24.0 + if s.general.status_bar { 24.0 } else { 0.0 };
    let builder = egui::ViewportBuilder::default()
        .with_title("bsnes")
        .with_inner_size([w, h + extra])
        .with_min_inner_size([256.0, 224.0])
        .with_drag_and_drop(true)
        .with_fullscreen(o.fullscreen);
    let initial = o.rom.clone().map(|r| (r, o.slot_a.clone(), o.slot_b.clone()));
    let cheats = o.cheats.clone();
    let firmware = o.firmware_dir.clone();
    dialog_test::start();
    let result = host::run(
        builder,
        Box::new(move |ctx| {
            let mut app = ui::BsnesApp::new(ctx, s, initial);
            app.set_firmware_dirs(firmware, Settings::firmware_dir());
            app.set_test(test);
            app.add_cli_cheats(&cheats);
            Box::new(app)
        }),
    );
    if let Err(e) = result {
        eprintln!("error: {}", e);
        std::process::exit(1);
    }
}
