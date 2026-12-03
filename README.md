# bsnes-rs

An unofficial Rust port of [bsnes](https://github.com/bsnes-emu/bsnes), the Super Famicom /
SNES emulator originally developed by Near (byuu), for **macOS on Apple Silicon**.

> **This is a research project, and it is not maintained.**
> It was made to study how bsnes translates to Rust and how such a translation can be checked
> against the original. It is published as it is, for reference. I have no intention of
> maintaining it: do not expect bug fixes, new releases, or answers to issues and pull
> requests. To play games, use [bsnes](https://github.com/bsnes-emu/bsnes) itself.

bsnes-rs is a modified version of bsnes. It is not affiliated with or endorsed by the bsnes
project, by Nintendo, or by anyone credited below.

## Original work and credits

Everything of substance here comes from other people's work. The emulation design, the
hardware research behind it, the game and board databases, the frontend's behaviour and the
save-state format are those of bsnes; this repository translates them into another language.

- **[bsnes](https://github.com/bsnes-emu/bsnes)**, originally developed by Near (byuu) and now
  a group project. Copyright © 2004–2020 byuu et al., GNU General Public License version 3 or
  later. The port follows the v115 lineage (commit
  [`d217a2c6a465`](https://github.com/bsnes-emu/bsnes/commit/d217a2c6a465959876c142076a526dac3c9329f4)):
  `bsnes/sfc`, `bsnes/processor`, `bsnes/heuristics`, `bsnes/filter`, `bsnes/emulator`,
  `bsnes/Database` and `bsnes/target-bsnes`.
- **[SameBoy](https://sameboy.github.io)** by Lior Halphon, the Game Boy emulator bsnes uses
  for the Super Game Boy (version 1.0.2, as bundled by bsnes). Expat licence.
- **snes_spc** and **snes_ntsc** by Shay Green (blargg): the S-DSP core and the NTSC filter.
  GNU Lesser General Public License version 2.1 or later.
- **nall** and **ruby** by Near and contributors: the serializer and file formats, the shader
  pipeline and the input drivers, and the design of the video and audio output. ISC licence.
- Coprocessor emulation from research and code by Overload, The Dumper, neviksti, Andreas
  Naive, Dreamer Nom, John Weidman, Kris Bleakley, Nach, z80 gaiden, Matthew Kendora, Feather
  and talarubi. HD Mode 7 by DerKoun, HQ2x by MaxSt, the cheat database by mightymo.
- The shader packages, by cgwg, Themaister, DOLLS, Timothy Lottes, TroggleMonkey, aliaspider,
  Hyllian, Sp00kyFox, guest(r), jimbo1qaz, wareya, r57shell and others.

[`NOTICE.md`](NOTICE.md) has the full list, bsnes's own list of contributors, and every
copyright and licence notice. If you write about this repository or build on it, please
credit bsnes and its authors first.

## About this port

The emulation core is a cycle-level translation of bsnes's C++. bsnes's cooperative threads
(libco) are replaced by a catch-up scheduler: the S-CPU is the master clock, every other chip
keeps bsnes's signed `clock` counter and is run to the CPU's time exactly where bsnes would
have synchronized it. The frontend follows target-bsnes feature by feature: its program logic
is translated, the GUI is rebuilt with egui, and the video, audio and input drivers are
rewritten on Apple's native APIs (Metal, CoreAudio, Quartz, IOKit). How the result was
compared with the original is described under [Verification](#verification).

The translation was written in December 2026 with AI coding assistance (Claude Code). This
repository holds the result as a single commit, not the working history.

## Install

bsnes-rs runs on Macs with Apple Silicon. It was built and tested on macOS 27; the executable
declares macOS 11 as its minimum, but nothing older than the build machine was tried.

The release is not notarized by Apple (there is no Apple Developer ID behind this project);
it carries an ad hoc signature only.

### With the install script

```bash
curl -fsSL https://raw.githubusercontent.com/raphaelpanta/bsnes-rs/main/scripts/install.sh | bash
```

The script downloads the latest release, checks it against the release's `SHA256SUMS`, copies
`bsnes-rs.app` to `~/Applications` and writes a `bsnes-rs` command to `~/.local/bin`. It asks
for no administrator rights and changes nothing else. Options go after `bash -s --`, for
example `| bash -s -- --app-dir /Applications --no-cli`; `--help` lists them. The checksum
protects against a damaged download, not against a tampered release: both files come from the
same place.

### From a release archive

Download `bsnes-rs-<version>-macos-arm64.zip` from the
[releases page](https://github.com/raphaelpanta/bsnes-rs/releases), unpack it, and either drag
`bsnes-rs.app` to an Applications folder or run the script that comes with it:

```bash
bash install.sh
```

macOS marks browser downloads, and stops an application that is not notarized the first time
it is opened. To allow it, try to open it once, then go to System Settings > Privacy &
Security and choose Open Anyway (on macOS 14 and earlier: Control-click the application and
choose Open).

### From source

Needs a recent stable [Rust](https://www.rust-lang.org/tools/install) toolchain (the release
was built with Rust 1.100) and the Xcode Command Line Tools (`xcode-select --install`); the
shader translators glslang and SPIRV-Cross are C++ and are compiled as part of the build.

```bash
git clone https://github.com/raphaelpanta/bsnes-rs.git
cd bsnes-rs
scripts/install.sh
```

That builds the checkout and installs it like the release. To only build and run:

```bash
cargo build --release
./target/release/bsnes path/to/game.sfc
```

### Uninstall

```bash
bash ~/Applications/bsnes-rs.app/Contents/Resources/uninstall.sh
```

It lists what it will remove (the application and the `bsnes-rs` command) and asks first.
Settings are kept unless `--purge` is given. Games, saves, states and screenshots are never
touched, and neither are the boot ROM files you put in the Firmware folder.

## Running

Open bsnes-rs from the Applications folder, or from a terminal:

```bash
bsnes-rs path/to/game.sfc      # without a game the window opens empty: System > Load Game
```

No games are included, and **no game starts until you supply the console's boot ROM** (next
section). Games load from `.sfc`/`.smc` files, `.zip`/`.7z` archives, bsnes game pak folders,
or by dragging a file onto the window. Settings, input mappings and recent games are kept in
`~/Library/Application Support/bsnes-rs/settings.bml` (bsnes's key names).

The installed command is `bsnes-rs`; `cargo build --release` produces the same program as
`target/release/bsnes`. Both names appear below.

### Boot ROMs

bsnes embeds three small programs that the consoles hold in ROM. They were written by the
maker of the consoles and no free licence covers them, so bsnes-rs does not include them: it
reads your own copies.

| file | other name accepted | size | needed for |
|---|---|---|---|
| `ipl.rom` | `spc700.rom` | 64 bytes | every game: the boot ROM of the S-SMP sound processor |
| `sgb1.boot.rom` | `sgb_boot.bin` | 256 bytes | games on the Super Game Boy |
| `sgb2.boot.rom` | `sgb2_boot.bin` | 256 bytes | games on the Super Game Boy 2 |

Put them in `~/Library/Application Support/bsnes-rs/Firmware`; Help > Open Firmware Folder
creates that folder and shows it in the Finder. The files are also found next to the game,
in a `Firmware` folder next to the game, and in the folder given with `--firmware DIR`, and
a Super Game Boy boot ROM may sit at the end of the cartridge's ROM image, where bsnes looks
for coprocessor firmware. When a file is missing, loading the game stops with a message that
names it.

#### Where bsnes has them

The original repository carries all three, at the commit this port follows:

- `ipl.rom` is the file
  [`bsnes/target-bsnes/resource/system/ipl.rom`](https://github.com/bsnes-emu/bsnes/blob/d217a2c6a465959876c142076a526dac3c9329f4/bsnes/target-bsnes/resource/system/ipl.rom).
- The two Super Game Boy boot ROMs are the tables `SGB1BootROM` and `SGB2BootROM` in
  [`bsnes/sfc/coprocessor/icd/boot-roms.cpp`](https://github.com/bsnes-emu/bsnes/blob/d217a2c6a465959876c142076a526dac3c9329f4/bsnes/sfc/coprocessor/icd/boot-roms.cpp),
  written as numbers, not as files.

These commands fetch them from there into the Firmware folder; the last one turns the two
tables into files:

```bash
mkdir -p ~/Library/Application\ Support/bsnes-rs/Firmware && cd ~/Library/Application\ Support/bsnes-rs/Firmware
```

```bash
curl -fsSLO https://raw.githubusercontent.com/bsnes-emu/bsnes/d217a2c6a465959876c142076a526dac3c9329f4/bsnes/target-bsnes/resource/system/ipl.rom
```

```bash
curl -fsSL https://raw.githubusercontent.com/bsnes-emu/bsnes/d217a2c6a465959876c142076a526dac3c9329f4/bsnes/sfc/coprocessor/icd/boot-roms.cpp | python3 -c '
import re, sys
tables = re.findall(r"\{(.*?)\}", sys.stdin.read(), re.S)
for name, table in zip(("sgb1.boot.rom", "sgb2.boot.rom"), tables):
    open(name, "wb").write(bytes(int(n) for n in re.findall(r"\d+", table)))
'
```

Those files are part of bsnes, not of bsnes-rs, and whether you may use them is for you to
judge where you live.

Only the size of a file is checked. To compare your copies with the ones bsnes uses, save
these lines as `boot-roms.sha256` in the folder and run `shasum -a 256 -c boot-roms.sha256`
there:

```text
c95f88b299030d5afa55b1031e2b5ef2dff650c4b4e6bb6f8b1359436521278f  ipl.rom
0e4ddff32fc9d1eeaae812a157dd246459b00c9e14f2f61751f661f32361e360  sgb1.boot.rom
fd243c4fb27008986316ce3df29e9cfbcdc0cd52704970555a8bb76edbec3988  sgb2.boot.rom
```

## Frontend (parity with target-bsnes)

The GUI is egui in a winit window, and everything platform-specific uses Apple's native APIs
(see [Native drivers](#native-drivers)): video renders with Metal, audio plays through CoreAudio,
and input reads the keyboard through Quartz and joypads through IOKit HID. Every target-bsnes
feature is present. Two things differ for licensing reasons: the boot ROMs are yours to supply
([Boot ROMs](#boot-roms)), and two of bsnes's shader packages are left out.

| target-bsnes | bsnes-rs |
|---|---|
| **System**: Load Game, Load Recent Game (+ Clear List), Reset, Unload, Controller Port 1/2, Expansion Port, Quit | same, plus Load Game Pak Folder, Power Cycle, Region (the Load Game dialog's option), drag & drop |
| Slot prompts for Super Game Boy / BS Memory / Sufami Turbo boards | same (file dialog when the board needs one) |
| **Settings**: Size (multipliers, Shrink/Center), Output (Center/Scale/Stretch), Aspect Correction, Show Overscan Area, Blur Emulation | same |
| Filters: None, Scanlines ×3, Pixellate2x, Scale2x, 2xSaI, Super 2xSaI, Super Eagle, LQ2x, HQ2x, NTSC ×4 | all 15, bit-exact with the C++ (`crates/filters`) |
| Shaders: None, Blur and the 18 bundled `.shader` packages (+ user folders) | None, Blur and 16 of the 18 packages, via ruby's shader pipeline ported to Metal (`crates/shaders`; GLSL translated to MSL). NTSC-MAME and xBRZ are not bundled, because their terms do not fit the GPL ([`NOTICE.md`](NOTICE.md), section 8); a copy from bsnes loads with Load Shader Folder. 8 packages are added by this port (HD-Smooth, HD-Sharp, HD-Vivid, HD-2D, HD-Pixel, HD-Vector, CRT-Guest, CRT-Guest-Aperture) |
| Mute Audio, Show Status Bar | same |
| Video settings: luminance/saturation/gamma, dim when idle, snow effect | same |
| Audio settings: skew, volume, balance, mute when unfocused | same |
| Input settings: per-port device mappings (4 bindings each, keyboard/joypad/mouse), turbo buttons + turbo rate, focus-loss behaviour (pause/block/allow) | same |
| Hotkeys (23, OR/AND logic): fullscreen, pseudo-fullscreen, mouse capture, cheats, mute, rewind, save/load state, undo/redo, state slot ±, screenshot, fast forward, pause, frame advance, HD mode 7 ±, supersampling, reset, power cycle, unload, quit | same |
| Paths: games, patches, saves, cheats, states, screenshots | same |
| Emulator: warn on unverified games, auto-save memory (interval), auto-save undo state on unload, auto-resume on load, screensaver, fast forward (frame skip, limiter, mute), rewind (frequency, length, mute) | same |
| Enhancements: run-ahead (0-4), CPU/SA-1/SuperFX overclock, PPU fast/deinterlace/no sprite limit, HD Mode 7 (scale, perspective, supersampling, mosaic), DSP fast/cubic, coprocessor fast/prefer HLE, hotfixes | same, plus bsnes's per-game compatibility overrides |
| Compatibility: entropy, fast math, no VRAM blocking, echo shadow RAM | same |
| Drivers: video/audio/input driver choice with Change/Reload (warning when a game is loaded, undo state + crash flag around the switch, crash recovery at startup), fullscreen monitor, format, exclusive mode, synchronize, GPU sync, audio device/frequency/latency/exclusive/sync/dynamic rate, sync presets with capability checks | same, with one native macOS driver per kind plus ruby's "None" driver — video "Metal" (bsnes uses OpenGL 3.2), audio "CoreAudio" (bsnes uses OpenAL), input "Quartz" (Quartz keyboard, IOKit HID joypads); settings files naming bsnes's drivers are migrated. See [Native drivers](#native-drivers). Options a driver doesn't support are greyed out as in bsnes (no exclusive mode on macOS). Windows/Linux drivers (Direct3D, WASAPI, XAudio2, DirectInput, ALSA, …) aren't part of bsnes's macOS build either |
| **Tools**: Save/Load State (10 quick slots with timestamps, Undo Last Save, Redo Last Undo, Remove All), Speed (50–200%), Run Mode (run/pause/frame advance), Movie (play/record/record from beginning/stop), Capture Screenshot | same (states in `<game>.bsz` with previews, screenshots as BMP like bsnes) |
| Cheat Finder, Cheat Editor (+ cheat database), State Manager (managed states with previews, rename/remove), Manifest Viewer | same (`<game>.cht`, the 2.2 MB bsnes cheat database is bundled) |
| Movies (`.bsv`: `BSV1`, state size, state, one int16 per controller poll) | same file layout and per-poll recording; movies recorded from power-on use no state. Verified against the original C++ bsnes: a power-on movie it recorded (1,800 frames of input) plays back here with every frame bit-identical (`plays_a_movie_recorded_by_cpp_bsnes`, run with `BSNES_REFERENCE_MOVIE=<dir>`) |
| Help: About bsnes / About SameBoy | same, with the copyright, licence and warranty notices and the credits (also `--version` and `--license`), plus Open Firmware Folder |

`bsnes-rs --help` lists the command-line options (`--fullscreen`, `--slot`, `--firmware`,
`--cheat`, ...) and the headless/automation mode (`--headless --frames N --screenshot out.png`,
`--filter`, `--run-ahead`, `--load-state`/`--save-state`). In GUI mode, `--frames N --screenshot
out.png [--open settings:input|tools:states|about] [--shader NAME]` captures the real window
and exits (used to verify the GUI); such runs use default settings and never save them.
With `BSNES_TEST_DIALOG_FILE=<path>` set, a helper thread types that path into the real macOS
Open panel the app shows (Cmd+Shift+G, path, Return), posting key events to the app's own
process only, so native dialogs (e.g. the Super Game Boy / Sufami Turbo / BS-X slot prompt) can
be checked end to end without Accessibility permissions:
`BSNES_TEST_DIALOG_FILE=$PWD/cart.gb bsnes --frames 120 --screenshot out.png sgb.sfc` prints
"Game loaded" once the panel has returned the file. The panel only receives these keys while
the app is the active application, so run it while you're not using another app (macOS may
refuse to bring it to the front otherwise).

Save RAM / RTC data is written next to the game (`.srm`, `.rtc`, `.psr`) or in the Saves path.
IPS/BPS patches (`<game>.ips`/`.bps`, or the Patches path) are applied automatically. MSU-1 data
(`<game>.msu`, `<game>-N.pcm`) is picked up automatically. Coprocessor firmware is read from the
end of the ROM image (bsnes "combined" dumps) or from the folders the boot ROMs are looked for
in (`--firmware`, the game's directory, the Firmware folder); without firmware the HLE
implementations are used where bsnes has them.

## Native drivers

All three driver kinds use Apple's own APIs (Settings > Drivers lists "Metal", "CoreAudio" and
"Quartz", each plus ruby's "None"; settings files naming bsnes's "OpenGL 3.2"/"OpenAL" are
migrated):

- **Video: Metal.** The window (winit) is backed by a `CAMetalLayer`; the egui GUI is drawn by a
  small Metal renderer (`crates/bsnes/src/metal.rs`, `host.rs`), and the emulator frame by
  `crates/shaders`, ruby's multi-pass shader pipeline rewritten for Metal. bsnes's GLSL
  `.shader` packages are translated at load time (glslang → SPIR-V → SPIRV-Cross → Metal Shading
  Language, compiled with `newLibraryWithSource`), with uniforms filled by name through
  reflection like ruby's `glrUniform*`. Video > Synchronize maps to the layer's
  `displaySyncEnabled`, GPU sync waits for the command buffer, and window screenshots blit the
  drawable back.
- **Audio: CoreAudio.** An AUHAL output AudioUnit with a render callback fed from a lock-free
  ring buffer; devices, names, default device and sample rates come from the AudioObject HAL
  API; latency sets the device buffer size (`crates/bsnes/src/audio.rs`).
- **Input: Quartz + IOKit.** Ports of ruby's macOS drivers (`input/keyboard/quartz.cpp`,
  `input/joypad/iokit.cpp`): the keyboard is read with `CGEventSourceKeyState` (no Accessibility
  or Input Monitoring permission needed; ignored while typing into the GUI or when unfocused with
  Defocus = Block), joypads through an `IOHIDManager` with hot-plug, buttons, axes and hats
  (`crates/bsnes/src/input.rs`).

## Workspace

| crate | bsnes source | contents |
|---|---|---|
| `wdc65816` | `processor/wdc65816` | 65C816 core (S-CPU and SA-1) |
| `apu` | `processor/spc700`, `sfc/smp`, `sfc/dsp` | SPC700, S-SMP, S-DSP (blargg SPC_DSP) |
| `ppu` | `sfc/ppu-fast`, `sfc/ppu/counter` | default scanline PPU (multithreaded line rendering), H/V counters |
| `ppu-accurate` | `sfc/ppu` | cycle-based PPU |
| `sa1` | `sfc/coprocessor/sa1` | SA-1 |
| `superfx` | `processor/gsu`, `sfc/coprocessor/superfx` | GSU / SuperFX |
| `necdsp` | `processor/upd96050`, `sfc/coprocessor/{necdsp,dsp1,dsp2,dsp4,st0010}` | uPD7725/uPD96050 + HLE |
| `hitachidsp` | `processor/hg51b`, `sfc/coprocessor/{hitachidsp,cx4}` | HG51B169 (Cx4) + HLE |
| `armdsp` | `processor/arm7tdmi`, `sfc/coprocessor/armdsp` | ARM7TDMI, ST018 |
| `gb` | `gb/Core` (SameBoy, as built by bsnes) | Game Boy core for the Super Game Boy |
| `icd` | `sfc/coprocessor/icd` | ICD2 (Super Game Boy); the boot ROMs bsnes embeds are not included |
| `savestate`, `savestate-derive` | `nall/serializer` | save-state serializer |
| `cartchips` | `sfc/coprocessor/{spc7110,sdd1,obc1,epsonrtc,sharprtc,msu1,mcc,dip,event}`, `sfc/slot`, `sfc/expansion` | the remaining cartridge hardware |
| `snes` | `sfc/{system,cpu,cartridge,memory,controller}`, `heuristics`, `Database`, target-bsnes loading | system glue, bus, DMA, scheduler, cartridge/board loading, cheats, patches |
| `workers` | (bsnes uses an OpenMP pool in `sfc/ppu-fast`) | persistent worker pool for the fast PPU's lines and the software filters |
| `filters` | `bsnes/filter` | the 15 software video filters (incl. blargg snes_ntsc) |
| `shaders` | `ruby/video/opengl`, `shaders/` | ruby's shader pipeline on Metal (GLSL packages translated to MSL) + 16 of the 18 bsnes shader packages and 8 added ones |
| `bsnes` | `target-bsnes`, `ruby/audio`, `ruby/input/{quartz,keyboard/quartz,joypad/iokit}` | macOS frontend: egui GUI on Metal, CoreAudio AudioUnit, Quartz keyboard + IOKit HID joypads |

## Verification

- 65816: SingleStepTests 65816 suite: 5,059,830 / 5,080,400 pass on state, cycle count and full bus
  trace. The rest are documented bsnes-vs-hardware differences, kept on purpose.
- SPC700: SingleStepTests spc700 suite, 256,000 / 256,000 (state + cycles).
- ARM7TDMI: SingleStepTests ARM7TDMI, 2,126,064 pass; the remainder are documented bsnes behaviours.
- SM83 (Game Boy): SingleStepTests sm83, 498,000 / 500,000 (HALT/STOP modelled differently by the suite);
  Blargg cpu_instrs, instr_timing, mem_timing(-2), oam_bug, dmg_sound and halt_bug pass.
- PeterLemon's SNES test ROMs: all CPU, SPC700, bank and GSU instruction tests show PASS; PPU,
  HDMA, Mode 7, mosaic, window, interlace, hi-color and MSU-1 demos render/play correctly; the
  accurate PPU matches the fast PPU pixel-for-pixel on these scenes.
- End-to-end chip tests (`crates/snes/tests/coprocessors.rs`, `sgb.rs`): hand-assembled SNES programs,
  detected through the normal header heuristics and board database, drive every chip through the
  real bus: SA-1, SuperFX (PeterLemon GSU ROMs), uPD7725 running firmware, DSP-1 HLE, ST010 HLE,
  Cx4 running an HG51B program and Cx4 HLE, ST018 running an ARM program, OBC1, S-DD1, SPC7110,
  Epson and Sharp RTCs, BS Memory slot, MSU-1, and the Super Game Boy.
- Per-crate unit/reference tests (`cargo test --release --workspace`), including byte-exact traces
  of the DSP-1/2/4 and ST010 HLE against the original C++.

The large external suites live in `testdata/` (gitignored); tests skip if it's missing. The
tests that start a system or a Super Game Boy need the boot ROMs as well, in
`testdata/firmware/` (`ipl.rom`, `sgb1.boot.rom`, `sgb2.boot.rom`), and are skipped without
them: in a fresh clone `cargo test` passes without having run them. Everything reported in
this section was obtained with the boot ROMs bsnes embeds.

- Frontend GUI, driven interactively with `egui_kittest` (`crates/bsnes/src/ui_tests.rs`: real
  clicks on menu items by label, key presses, typing): menus (reset, run mode, filter, output,
  speed, unload), keyboard hotkeys (save/load state, slot, pause, frame advance, fast forward,
  screenshot, mute, reset), input binding capture (press a key → it drives the emulated pad;
  right-click clears), hotkey rebinding and AND/OR logic, cheat editor, state manager, and the
  Super Game Boy slot prompt.
- Frontend: `crates/bsnes` tests cover quick/managed states (archive, previews, undo/redo,
  rename/remove, exact restore), rewind, movie record/playback, run-ahead (presents the frame N
  ahead without changing the timeline), cheats/cheat finder, screenshots, fast-forward frame
  skip, settings persistence, and loading from zip/7z/pak. Filters are checked bit-exact against
  the C++. The Metal shader pipeline is compared against reference images rendered by the
  previous OpenGL pipeline (`crates/shaders/tests/reference/`): None, Blur and 10 of the
  16 packages are pixel-identical, the rest within 1–2 per channel (float rounding), except one
  frame of xBR-mode7-960p where symmetric edge ties resolve differently in about 0.3% of the
  colour values. The egui Metal renderer, the CoreAudio output (opens, plays, drains) and the
  IOKit HID manager have unit tests; the real app runs games and every shader package through
  the CAMetalLayer path
  (`bsnes --frames N [--shader NAME] --screenshot out.png rom`).

Save states cover every chip and round-trip bit-exactly (`crates/snes/tests/savestate.rs`).
Quick/managed states, `--save-state`/`--load-state` files and movies recorded from a state use
C++ bsnes v115's own format (`.bst`: signature, RLE-encoded "BST1"/"115.1" synchronized state,
RLE-encoded preview), so they can be exchanged with bsnes: verified against bsnes's own core
built from the original source (`save_states_interchange_with_cpp_bsnes`: a bsnes state loads
here and continues exactly as when bsnes loads it; states written here load in bsnes and continue
exactly as here; a state saved at the same frame is byte-identical apart from bsnes's clock-seeded
RNG). Covered: fast and accurate PPU, SA-1, SuperFX, MSU-1, Super Game Boy (SameBoy's state
layout), DSP-1/2/4, ST-0010, Cx4 (HLE and HG51B LLE), NEC uPD7725/96050 LLE, ARM DSP, OBC1,
S-DD1, SPC7110, Epson/Sharp RTC, BS-X (MCC, BS Memory) and Sufami Turbo, each checked against
bsnes with homebrew test ROMs (`crates/snes/src/bsnes_state/`), plus the DIP and Event boards
(checked through a game-pak manifest). Saves taken while the SA-1 or (Super Game Boy "Strict"
saves) the S-CPU is mid-instruction are byte-identical too. On all 164 PeterLemon test ROMs the
port runs frame-identically to bsnes, states are byte-identical apart from bsnes's clock-seeded
RNG, and a bsnes state loads here exactly as it does in bsnes, first frame included — with both
the fast and the accurate PPU. The same holds against the target-bsnes app itself (built from
the original source with a small test-automation hook that loads/saves a state after N frames and
dumps the frame), on all 164 PeterLemon ROMs with each PPU: after 300 frames the states are
byte-identical and the frames pixel-identical, and each program loads the other's `.bst`/`.bsz`
state and, 97 frames later, shows the same frame as the other program does after loading it.
(target-bsnes's accurate PPU outputs progressive frames at 480 lines, each line twice; the
port presents the same picture at 240 lines.) `bsnes --entropy None` matches bsnes's
Hack/Entropy setting, and `--dump-raw FILE` writes the raw frame, for such checks.

## Building a release

- `scripts/package.sh` builds the release files in `dist/`: the application archive
  `bsnes-rs-<version>-macos-arm64.zip`, the dependency sources
  `bsnes-rs-<version>-third-party-source.tar` and `SHA256SUMS`. It exports the committed
  tree, builds it with the dependency versions in `Cargo.lock`, assembles `bsnes-rs.app`
  (`scripts/make-app.sh`) and records the commit in the application's `Info.plist`.
- `scripts/third-party-licenses.py` regenerates `THIRD-PARTY-LICENSES.md` from `Cargo.lock`;
  `package.sh` refuses to build when that file is out of date.
- `scripts/third-party-source.py` collects the crates.io packages the executable is built
  from, each checked against its checksum in `Cargo.lock`.
- `scripts/pgo.sh` makes a profile-guided build.

The source code of a release is the commit its tag names, together with the third-party
crates: the crates.io packages pinned by `Cargo.lock`, which cargo downloads when building.
The release carries a copy of those packages too, so that the source of everything in the
executable is available next to it.

## Licence

bsnes-rs is free software: you can redistribute it and/or modify it under the terms of the
GNU General Public License as published by the Free Software Foundation, either version 3 of
the License, or (at your option) any later version. This is the licence of bsnes. The text is
in [`LICENSE`](LICENSE).

It is distributed in the hope that it will be useful, but **without any warranty**; without
even the implied warranty of merchantability or fitness for a particular purpose.

- [`NOTICE.md`](NOTICE.md): the copyright and licence notices of bsnes, nall and ruby (ISC),
  SameBoy (Expat), snes_spc and snes_ntsc (LGPL 2.1 or later, used under the GPL), the
  coprocessor emulation, the data files and each shader package. `crates/gb`, the SameBoy
  port, stays under the Expat licence ([`crates/gb/LICENSE`](crates/gb/LICENSE)).
- [`THIRD-PARTY-LICENSES.md`](THIRD-PARTY-LICENSES.md): the licences of the Rust crates linked
  into the executable, and of the fonts embedded in it.
- In the program: Help > About bsnes, `bsnes-rs --version` and `bsnes-rs --license`.

Two things that bsnes distributes are left out because no licence that fits the GPL covers
them: the console boot ROMs ([Boot ROMs](#boot-roms)) and the shader packages NTSC-MAME and
xBRZ. `NOTICE.md` explains both, in sections 7 and 8.

Super Nintendo Entertainment System, Super Famicom, Game Boy and Super Game Boy are
trademarks of Nintendo. bsnes-rs is not affiliated with Nintendo.
