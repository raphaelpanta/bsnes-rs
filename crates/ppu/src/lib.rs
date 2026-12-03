//! S-PPU: port of bsnes's scanline-based "fast" PPU (`sfc/ppu-fast`).
//!
//! Limitations (inherited from bsnes ppu-fast):
//! * mid-scanline effects are not supported
//! * vertical mosaic coordinates are not exact
//! * (hardware-mod) 128KB VRAM mode not supported
//!
//! Scheduling: the S-CPU is master. It decrements [`Ppu::clock`] by the number of
//! master clocks it executes, then calls [`Ppu::run`], which executes the PPU
//! until `clock >= 0` (exactly where bsnes's cooperative thread would yield).

pub mod counter;
mod color;
mod io;
mod line;

pub use color::{bgr555_to_rgba8888, color, video_palette};
use counter::PpuCounter;
use line::{Line, Scratch};

/// Layer sources (bsnes `PPUfast::Source`).
pub mod source {
    pub const BG1: u8 = 0;
    pub const BG2: u8 = 1;
    pub const BG3: u8 = 2;
    pub const BG4: u8 = 3;
    pub const OBJ1: u8 = 4;
    pub const OBJ2: u8 = 5;
    pub const COL: u8 = 6;
}

/// Background tile modes (bsnes `PPUfast::TileMode`).
pub mod tile_mode {
    pub const BPP2: u8 = 0;
    pub const BPP4: u8 = 1;
    pub const BPP8: u8 = 2;
    pub const MODE7: u8 = 3;
    pub const INACTIVE: u8 = 4;
}

/// CPU-side state the PPU needs when servicing I/O.
#[derive(Clone, Copy, Default, Debug)]
pub struct CpuView {
    /// cpu.hcounter() (master clocks into the scanline)
    pub hcounter: u32,
    /// cpu.vcounter()
    pub vcounter: u32,
    /// cpu.hdot()
    pub hdot: u32,
    /// cpu.pio() ($4201 value)
    pub pio: u8,
}

/// bsnes `configuration.hacks.ppu.mode7`.
#[derive(Clone, Copy, Debug)]
pub struct Mode7Config {
    /// HD mode 7 scale (1 = off, max 9).
    pub scale: u32,
    pub perspective: bool,
    pub supersample: bool,
    pub mosaic: bool,
}

impl Default for Mode7Config {
    fn default() -> Self {
        Mode7Config { scale: 1, perspective: true, supersample: false, mosaic: true }
    }
}

/// PPU-related configuration (bsnes `configuration.hacks.ppu` + `video.blurEmulation`).
#[derive(Clone, Copy, Debug)]
pub struct PpuConfig {
    pub deinterlace: bool,
    /// Read at `power()` (as in bsnes).
    pub no_sprite_limit: bool,
    pub no_vram_blocking: bool,
    pub render_cycle: u32,
    pub mode7: Mode7Config,
    /// bsnes `configuration.video.blurEmulation` (hires pixel blending).
    pub blur_emulation: bool,
    /// Worker threads used by `flush_lines()` when >= 8 lines are pending
    /// (bsnes uses OpenMP). 0 = automatic (available parallelism, max 8); 1 = serial.
    pub render_threads: usize,
}

impl Default for PpuConfig {
    fn default() -> Self {
        PpuConfig {
            deinterlace: true,
            no_sprite_limit: false,
            no_vram_blocking: false,
            render_cycle: 512,
            mode7: Mode7Config::default(),
            blur_emulation: true,
            render_threads: 0,
        }
    }
}

/// The fields of the accurate PPU (`ppubase.display`) that the fast PPU uses.
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Display {
    pub interlace: bool,
    pub overscan: bool,
    pub vdisp: u32,
}

/// Frame description returned by [`Ppu::refresh`].
#[derive(savestate::Serializable, Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Distance between rows of the frame in `output()`, in u16 units.
    pub pitch: usize,
    pub width: usize,
    pub height: usize,
    /// HD mode 7 scale (1 unless HD mode 7 is active).
    pub scale: usize,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct PpuState {
    pub mdr: u8,
    pub bgofs: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Latch {
    pub interlace: bool,
    pub overscan: bool,
    pub hires: bool,
    pub hd: bool,
    pub ss: bool,
    pub vram: u16,
    pub oam: u8,
    pub cgram: u8,
    pub oam_address: u16,
    pub cgram_address: u8,
    pub mode7: u8,
    pub counters: bool,
    pub hcounter: bool,
    pub vcounter: bool,
    pub ppu1: PpuState,
    pub ppu2: PpuState,
}

#[derive(savestate::Serializable, Clone, Copy, Debug)]
pub struct Mosaic {
    pub size: u8,
    pub counter: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Mode7 {
    pub hflip: bool,
    pub vflip: bool,
    pub repeat: u32,
    pub a: u16,
    pub b: u16,
    pub c: u16,
    pub d: u16,
    pub x: u16,
    pub y: u16,
    pub hoffset: u16,
    pub voffset: u16,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Window {
    pub one_left: u8,
    pub one_right: u8,
    pub two_left: u8,
    pub two_right: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct WindowLayer {
    pub one_enable: bool,
    pub one_invert: bool,
    pub two_enable: bool,
    pub two_invert: bool,
    pub mask: u32,
    pub above_enable: bool,
    pub below_enable: bool,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct WindowColor {
    pub one_enable: bool,
    pub one_invert: bool,
    pub two_enable: bool,
    pub two_invert: bool,
    pub mask: u32,
    pub above_mask: u32,
    pub below_mask: u32,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Background {
    pub window: WindowLayer,
    pub above_enable: bool,
    pub below_enable: bool,
    pub mosaic_enable: bool,
    pub tiledata_address: u16,
    pub screen_address: u16,
    pub screen_size: u8,
    pub tile_size: bool,
    pub hoffset: u16,
    pub voffset: u16,
    pub tile_mode: u8,
    pub priority: [u8; 2],
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct ObjectIo {
    pub window: WindowLayer,
    pub above_enable: bool,
    pub below_enable: bool,
    pub interlace: bool,
    pub base_size: u8,
    pub nameselect: u8,
    pub tiledata_address: u16,
    pub first: u8,
    pub range_over: bool,
    pub time_over: bool,
    pub priority: [u8; 4],
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct ColorIo {
    pub window: WindowColor,
    pub enable: [bool; 7],
    pub direct_color: bool,
    /// 0 = fixed; 1 = pixel
    pub blend_mode: bool,
    pub halve: bool,
    /// 0 = add; 1 = sub
    pub math_mode: bool,
    pub fixed_color: u16,
}

#[derive(savestate::Serializable, Clone, Copy, Debug)]
pub struct Io {
    pub display_disable: bool,
    pub display_brightness: u8,
    pub oam_base_address: u16,
    pub oam_address: u16,
    pub oam_priority: bool,
    pub bg_priority: bool,
    pub bg_mode: u8,
    pub vram_increment_mode: bool,
    pub vram_mapping: u8,
    pub vram_increment_size: u8,
    pub vram_address: u16,
    pub cgram_address: u8,
    pub cgram_address_latch: bool,
    /// hdot
    pub hcounter: u16,
    pub vcounter: u16,
    pub interlace: bool,
    pub overscan: bool,
    pub pseudo_hires: bool,
    pub extbg: bool,
    pub mosaic: Mosaic,
    pub mode7: Mode7,
    pub window: Window,
    pub bg1: Background,
    pub bg2: Background,
    pub bg3: Background,
    pub bg4: Background,
    pub obj: ObjectIo,
    pub col: ColorIo,
}

impl Default for Io {
    fn default() -> Self {
        Io {
            display_disable: true,
            display_brightness: 0,
            oam_base_address: 0,
            oam_address: 0,
            oam_priority: false,
            bg_priority: false,
            bg_mode: 0,
            vram_increment_mode: false,
            vram_mapping: 0,
            vram_increment_size: 0,
            vram_address: 0,
            cgram_address: 0,
            cgram_address_latch: false,
            hcounter: 0,
            vcounter: 0,
            interlace: false,
            overscan: false,
            pseudo_hires: false,
            extbg: false,
            mosaic: Mosaic { size: 1, counter: 0 },
            mode7: Mode7::default(),
            window: Window::default(),
            bg1: Background::default(),
            bg2: Background::default(),
            bg3: Background::default(),
            bg4: Background::default(),
            obj: ObjectIo::default(),
            col: ColorIo::default(),
        }
    }
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Object {
    pub x: u16,
    pub y: u8,
    pub character: u8,
    pub nameselect: bool,
    pub vflip: bool,
    pub hflip: bool,
    pub priority: u8,
    pub palette: u8,
    pub size: bool,
}

#[derive(savestate::Serializable, Clone, Copy, Debug)]
pub(crate) struct Mode7LineGroups {
    pub count: i32,
    pub start_line: [i32; 32],
    pub end_line: [i32; 32],
    pub start_lerp_line: [i32; 32],
    pub end_lerp_line: [i32; 32],
}

impl Default for Mode7LineGroups {
    fn default() -> Self {
        Mode7LineGroups {
            count: -1,
            start_line: [0; 32],
            end_line: [0; 32],
            start_lerp_line: [0; 32],
            end_lerp_line: [0; 32],
        }
    }
}

/// Where `main()` resumes after a yield.
#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Start of `main()`: call `scanline()`.
    Scanline,
    /// After `step(renderCycle)` on visible line `y`: mosaic update + `lines[y].cache()`.
    Render { y: u32 },
}

pub const OUTPUT_SIZE: usize = 2304 * 2160;

/// Save the 1024x480 standard-definition part of the output buffer (HD Mode 7 frames are
/// redrawn completely every frame).
fn serialize_sd_output(output: &mut Vec<u16>, s: &mut savestate::Serializer) {
    savestate::Serializable::serialize(&mut output[..1024 * 480], s);
}

#[derive(savestate::Serializable)]
pub struct Ppu {
    /// Relative clock vs. the CPU (bsnes `ppubase.clock`). CPU subtracts; `run()` adds.
    pub clock: i64,
    /// Set while the system emulates bsnes's synchronizing save (runToSaveStrict), which
    /// resumes this thread itself (`run_synchronizing`): `run()` (the catch-up done by the
    /// register handlers) does nothing then.
    #[savestate(skip)]
    pub sync_hold: bool,
    pub counter: PpuCounter,
    #[savestate(skip)]
    pub config: PpuConfig,
    /// bsnes `system.frameCounter == 0 && !system.runAhead`: when false, this frame is not
    /// rendered (fast-forward frame skip and run-ahead), exactly as ppu-fast skips its work.
    #[savestate(skip)]
    pub render: bool,
    /// `ppubase.display`
    pub display: Display,
    pub latch: Latch,
    pub io: Io,
    /// 32K words
    pub vram: Vec<u16>,
    pub cgram: [u16; 256],
    pub objects: [Object; 128],

    ntsc: bool,
    phase: Phase,
    /// Only the standard-definition area is saved: in interlaced mode a frame renders one
    /// field and the other field's rows persist into the next output frame.
    #[savestate(with = "serialize_sd_output")]
    output: Vec<u16>,
    /// 16 * 32768
    #[savestate(skip)]
    light_table: Vec<u16>,
    #[savestate(skip)]
    item_limit: usize,
    #[savestate(skip)]
    tile_limit: usize,
    lines: Vec<Line>,
    #[savestate(skip)]
    hold: bool,
    #[savestate(skip)]
    held: std::collections::VecDeque<Vec<u16>>,
    line_start: usize,
    line_count: usize,
    frame: Frame,
    mode7_line_groups: Mode7LineGroups,
    #[savestate(skip)]
    scratch: Vec<Scratch>,
    #[savestate(skip)]
    auto_threads: usize,
    #[savestate(skip)]
    pool: workers::Pool,
}

impl Ppu {
    pub fn new() -> Box<Self> {
        let mut light_table = vec![0u16; 16 * 32768];
        for l in 0..16u32 {
            for r in 0..32u32 {
                for g in 0..32u32 {
                    for b in 0..32u32 {
                        let luma = l as f64 / 15.0;
                        let ar = (luma * r as f64 + 0.5) as u32;
                        let ag = (luma * g as f64 + 0.5) as u32;
                        let ab = (luma * b as f64 + 0.5) as u32;
                        light_table[(l << 15 | r << 10 | g << 5 | b) as usize] =
                            (ab << 10 | ag << 5 | ar) as u16;
                    }
                }
            }
        }
        let lines = (0..240u32).map(Line::new).collect();
        let auto_threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).min(8);
        Box::new(Ppu {
            clock: 0,
            sync_hold: false,
            counter: PpuCounter::default(),
            config: PpuConfig::default(),
            display: Display::default(),
            latch: Latch::default(),
            io: Io::default(),
            vram: vec![0; 0x8000],
            cgram: [0; 256],
            objects: [Object::default(); 128],
            ntsc: true,
            phase: Phase::Scanline,
            output: vec![0; OUTPUT_SIZE],
            light_table,
            item_limit: 32,
            tile_limit: 34,
            lines,
            line_start: 0,
            line_count: 0,
            frame: Frame::default(),
            hold: false,
            held: Default::default(),
            render: true,
            mode7_line_groups: Mode7LineGroups::default(),
            scratch: Vec::new(),
            auto_threads,
            pool: workers::Pool::new("ppu-render"),
        })
    }

    // ---- accessors (ppu.cpp) ----
    #[inline] pub fn interlace(&self) -> bool { self.display.interlace }
    #[inline] pub fn overscan(&self) -> bool { self.display.overscan }
    #[inline] pub fn vdisp(&self) -> u32 { self.display.vdisp }
    #[inline] pub fn hires(&self) -> bool { self.latch.hires }
    #[inline] pub fn hd(&self) -> bool { self.latch.hd }
    #[inline] pub fn ss(&self) -> bool { self.latch.ss }
    #[inline] pub fn field(&self) -> bool { self.counter.field() }
    #[inline] pub fn ntsc(&self) -> bool { self.ntsc }
    #[inline] pub fn hd_scale(&self) -> u32 { self.config.mode7.scale.clamp(1, 9) }
    #[inline] fn render_cycle(&self) -> u32 { self.config.render_cycle }

    /// The bsnes `output` buffer (2304*2160 u16 words, 15-bit color; red in bits 10-14).
    pub fn output(&self) -> &[u16] { &self.output }

    /// A frame event happened: the finished frame in `output` must survive until it's presented.
    /// The next write to `output` first keeps a copy (see `take_held`). With one frame event per
    /// `run_frame` nothing is ever copied; when one CPU instruction crosses several frame
    /// boundaries (a long DMA), each frame keeps its own picture, as with bsnes.
    pub fn hold_output(&mut self) {
        self.hold = true;
    }

    /// The frame was presented from `output` itself: stop protecting it.
    pub fn release_hold(&mut self) {
        self.hold = false;
    }

    /// The oldest kept copy of a finished frame, if any.
    pub fn take_held(&mut self) -> Option<Vec<u16>> {
        self.held.pop_front()
    }

    pub fn clear_held(&mut self) {
        self.hold = false;
        self.held.clear();
    }

    fn preserve_output(&mut self) {
        if self.hold {
            self.hold = false;
            let n = self.held_len();
            self.held.push_back(self.output[..n].to_vec());
        }
    }

    fn held_len(&self) -> usize {
        //the SD area (both fields) or the HD frame
        let hd = (256 * self.hd_scale() as usize).pow(2) * 240;
        (1024 * 960).max(if self.hd() { hd } else { 0 }).min(self.output.len())
    }
    pub fn output_mut(&mut self) -> &mut [u16] { &mut self.output }

    #[inline]
    fn step(&mut self, clocks: u32) {
        self.counter.tick_clocks(clocks, self.display.interlace);
        self.clock += clocks as i64;
    }

    /// Execute the PPU until `clock >= 0` (bsnes `PPU::main` as a resumable state machine).
    pub fn run(&mut self) {
        if self.sync_hold {
            return;
        }
        while self.clock < 0 {
            match self.phase {
                Phase::Scanline => {
                    self.scanline();
                    // if(system.frameCounter == 0 && !system.runAhead) { ... }
                    let y = self.counter.vcounter();
                    if self.render && (1..=239).contains(&y) {
                        self.phase = Phase::Render { y };
                        let rc = self.render_cycle();
                        self.step(rc);
                    } else {
                        let n = self.counter.hperiod() - self.counter.hcounter();
                        self.step(n);
                    }
                }
                Phase::Render { y } => self.finish_render(y),
            }
        }
    }


    /// Second half of `PPU::main` for a rendered line: cache it and step to the end of the line.
    fn finish_render(&mut self, y: u32) {
        let mosaic_enable = self.io.bg1.mosaic_enable
            || self.io.bg2.mosaic_enable
            || self.io.bg3.mosaic_enable
            || self.io.bg4.mosaic_enable;
        if y == 1 {
            self.io.mosaic.counter = if mosaic_enable { self.io.mosaic.size.wrapping_add(1) } else { 0 };
        }
        if self.io.mosaic.counter != 0 {
            self.io.mosaic.counter -= 1;
            if self.io.mosaic.counter == 0 {
                self.io.mosaic.counter = if mosaic_enable { self.io.mosaic.size } else { 0 };
            }
        }
        self.cache_line();
        self.phase = Phase::Scanline;
        let n = self.counter.hperiod().saturating_sub(self.counter.hcounter());
        self.step(n);
    }

    fn scanline(&mut self) {
        let v = self.counter.vcounter();
        if v == 0 {
            if self.latch.overscan && !self.io.overscan {
                //when disabling overscan, clear the overscan area that won't be rendered to:
                for y in 1..=240usize {
                    if (8..=231).contains(&y) {
                        continue;
                    }
                    self.output[y * 1024..y * 1024 + 1024].fill(0);
                }
            }
            self.display.interlace = self.io.interlace;
            self.display.overscan = self.io.overscan;
            self.latch.overscan = self.io.overscan;
            self.latch.hires = false;
            self.latch.hd = false;
            self.latch.ss = false;
            self.io.obj.time_over = false;
            self.io.obj.range_over = false;
        }

        if v > 0 && v < self.vdisp() {
            let io = &self.io;
            let scale = self.hd_scale();
            let ss = self.config.mode7.supersample;
            self.latch.hires |= io.pseudo_hires || io.bg_mode == 5 || io.bg_mode == 6;
            //supersampling and EXTBG mode are not compatible, so disable supersampling in EXTBG mode
            self.latch.hd |= io.bg_mode == 7 && scale > 1 && (!ss || io.extbg);
            self.latch.ss |= io.bg_mode == 7 && scale > 1 && (ss && !io.extbg);
        }

        if v == self.vdisp() && !self.io.display_disable {
            self.oam_address_reset();
        }

        if v == 240 {
            self.flush_lines();
        }
    }

    fn cache_line(&mut self) {
        let y = self.counter.vcounter() as usize;
        let vdisp = self.vdisp() as usize;
        let line = &mut self.lines[y];
        if self.io.display_disable || y >= vdisp {
            line.io.display_disable = true;
        } else {
            line.io = self.io;
            line.cgram = self.cgram;
        }
        if self.line_count == 0 {
            self.line_start = y;
        }
        self.line_count += 1;
    }

    /// bsnes `PPU::refresh()`: finalize the frame.
    pub fn refresh(&mut self) -> Frame {
        if !self.render {
            // frame skipped: leave the previous output untouched
            let f = self.frame;
            return Frame { scale: f.scale.max(1), ..f };
        }
        let hd = self.hd();
        let scale = self.hd_scale() as usize;
        let (pitch, width, height) = if !hd {
            (512usize << (!self.interlace()) as usize, 256usize << self.hires() as usize, 240usize << self.interlace() as usize)
        } else {
            (256 * scale, 256 * scale, 240 * scale)
        };

        self.preserve_output();
        //clear the areas of the screen that won't be rendered:
        //previous video frames may have drawn data here that would now be stale otherwise.
        if !self.latch.overscan && pitch != self.frame.pitch && width != self.frame.width && height != self.frame.height {
            for y in 0..240usize {
                if (8..=230).contains(&y) {
                    continue; //these scanlines are always rendered.
                }
                let off = if !hd {
                    y * 1024 + if self.interlace() && self.field() { 512 } else { 0 }
                } else {
                    y * 256 * scale * scale
                };
                let w = if !hd { if !self.hires() { 256 } else { 512 } } else { 256 * scale * scale };
                self.output[off..off + w].fill(0);
            }
        }

        let frame = Frame { pitch, width, height, scale: if hd { scale } else { 1 } };
        self.frame = Frame { pitch, width, height, scale: 0 };
        frame
    }

    /// `ntsc` selects the region (bsnes Region::NTSC()).
    pub fn power(&mut self, reset: bool, ntsc: bool) {
        self.ntsc = ntsc;
        self.clock = 0;
        self.phase = Phase::Scanline;
        self.counter.reset(ntsc);
        self.output[..1024 * 960].fill(0);

        if !reset {
            self.vram.fill(0);
            self.cgram = [0; 256];
            self.objects = [Object::default(); 128];
        }

        self.latch = Latch::default();
        self.io = Io::default();
        self.update_video_mode();

        self.item_limit = if !self.config.no_sprite_limit { 32 } else { 128 };
        self.tile_limit = if !self.config.no_sprite_limit { 34 } else { 128 };

        self.line_start = 0;
        self.line_count = 0;

        self.frame = Frame::default();
        self.mode7_line_groups = Mode7LineGroups::default();
    }
}

impl Ppu {
    /// bsnes's PPU thread resumed while the scheduler is synchronizing (runToSave): it runs
    /// from where it yielded (or, when it waits at the top of its loop, a whole `PPU::main`)
    /// until a step leaves it ahead of the CPU (true: its `synchronizeCPU()` resumes the CPU)
    /// or until `main()` returns (false: it leaves at the top of its loop). A PPU that yielded
    /// after the last step of `main()` (`at_top` false, no pending half) leaves at once.
    pub fn run_synchronizing(&mut self, at_top: bool) -> bool {
        match self.phase {
            Phase::Render { y } => {
                self.finish_render(y);
                self.clock >= 0
            }
            Phase::Scanline if !at_top => false,
            Phase::Scanline => {
                self.scanline();
                let y = self.counter.vcounter();
                if self.render && (1..=239).contains(&y) {
                    self.phase = Phase::Render { y };
                    let rc = self.render_cycle();
                    self.step(rc);
                    if self.clock >= 0 {
                        return true;
                    }
                    self.finish_render(y);
                } else {
                    let n = self.counter.hperiod() - self.counter.hcounter();
                    self.step(n);
                }
                self.clock >= 0
            }
        }
    }

    /// bsnes `System::runToSave` for this thread: a scanline whose rendering half is pending is
    /// finished, so the PPU sits at the top of `PPU::main` like bsnes's synchronized thread.
    /// Returns whether a pending half was run.
    pub fn run_to_save(&mut self) -> bool {
        if let Phase::Render { y } = self.phase {
            self.finish_render(y);
            return true;
        }
        false
    }

    /// bsnes `PPU::serialize` (the wrapper's display fields, then `ppufast.serialize`).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream, cpu_frequency: u32) {
        s.bool(&mut self.display.interlace);
        s.bool(&mut self.display.overscan);
        s.u32(&mut self.display.vdisp);

        //ppubase.Thread::serialize
        let mut frequency = cpu_frequency;
        s.u32(&mut frequency);
        s.u64(&mut self.clock);
        self.counter.serialize_bsnes(s);

        let l = &mut self.latch;
        for b in [&mut l.interlace, &mut l.overscan, &mut l.hires, &mut l.hd, &mut l.ss] {
            s.bool(b);
        }
        s.u16(&mut l.vram);
        s.u8(&mut l.oam);
        s.u8(&mut l.cgram);
        s.u16(&mut l.oam_address);
        s.u8(&mut l.cgram_address);
        s.u8(&mut l.mode7);
        s.bool(&mut l.counters);
        s.bool(&mut l.hcounter);
        s.bool(&mut l.vcounter);
        for p in [&mut l.ppu1, &mut l.ppu2] {
            s.u8(&mut p.mdr);
            s.u8(&mut p.bgofs);
        }

        let io = &mut self.io;
        s.bool(&mut io.display_disable);
        s.u8(&mut io.display_brightness);
        s.u16(&mut io.oam_base_address);
        s.u16(&mut io.oam_address);
        s.bool(&mut io.oam_priority);
        s.bool(&mut io.bg_priority);
        s.u8(&mut io.bg_mode);
        s.bool(&mut io.vram_increment_mode);
        s.u8(&mut io.vram_mapping);
        s.u8(&mut io.vram_increment_size);
        s.u16(&mut io.vram_address);
        s.u8(&mut io.cgram_address);
        s.bool(&mut io.cgram_address_latch);
        s.u16(&mut io.hcounter);
        s.u16(&mut io.vcounter);
        s.bool(&mut io.interlace);
        s.bool(&mut io.overscan);
        s.bool(&mut io.pseudo_hires);
        s.bool(&mut io.extbg);

        s.u8(&mut io.mosaic.size);
        s.u8(&mut io.mosaic.counter);

        let m = &mut io.mode7;
        s.bool(&mut m.hflip);
        s.bool(&mut m.vflip);
        s.u32(&mut m.repeat);
        for v in [&mut m.a, &mut m.b, &mut m.c, &mut m.d, &mut m.x, &mut m.y, &mut m.hoffset, &mut m.voffset] {
            s.u16(v);
        }

        let w = &mut io.window;
        for v in [&mut w.one_left, &mut w.one_right, &mut w.two_left, &mut w.two_right] {
            s.u8(v);
        }

        fn layer(s: &mut savestate::bsnes::Stream, w: &mut WindowLayer) {
            s.bool(&mut w.one_enable);
            s.bool(&mut w.one_invert);
            s.bool(&mut w.two_enable);
            s.bool(&mut w.two_invert);
            s.u32(&mut w.mask);
            s.bool(&mut w.above_enable);
            s.bool(&mut w.below_enable);
        }
        for bg in [&mut io.bg1, &mut io.bg2, &mut io.bg3, &mut io.bg4] {
            layer(s, &mut bg.window);
            s.bool(&mut bg.above_enable);
            s.bool(&mut bg.below_enable);
            s.bool(&mut bg.mosaic_enable);
            s.u16(&mut bg.tiledata_address);
            s.u16(&mut bg.screen_address);
            s.u8(&mut bg.screen_size);
            s.bool(&mut bg.tile_size);
            s.u16(&mut bg.hoffset);
            s.u16(&mut bg.voffset);
            s.u8(&mut bg.tile_mode);
            s.bytes(&mut bg.priority);
        }
        let o = &mut io.obj;
        layer(s, &mut o.window);
        s.bool(&mut o.above_enable);
        s.bool(&mut o.below_enable);
        s.bool(&mut o.interlace);
        s.u8(&mut o.base_size);
        s.u8(&mut o.nameselect);
        s.u16(&mut o.tiledata_address);
        s.u8(&mut o.first);
        s.bool(&mut o.range_over);
        s.bool(&mut o.time_over);
        s.bytes(&mut o.priority);

        let c = &mut io.col;
        s.bool(&mut c.window.one_enable);
        s.bool(&mut c.window.one_invert);
        s.bool(&mut c.window.two_enable);
        s.bool(&mut c.window.two_invert);
        s.u32(&mut c.window.mask);
        s.u32(&mut c.window.above_mask);
        s.u32(&mut c.window.below_mask);
        for e in c.enable.iter_mut() {
            s.bool(e);
        }
        s.bool(&mut c.direct_color);
        s.bool(&mut c.blend_mode);
        s.bool(&mut c.halve);
        s.bool(&mut c.math_mode);
        s.u16(&mut c.fixed_color);

        s.words(&mut self.vram[..32 * 1024]);
        s.words(&mut self.cgram);
        for o in self.objects.iter_mut() {
            s.u16(&mut o.x);
            s.u8(&mut o.y);
            s.u8(&mut o.character);
            s.bool(&mut o.nameselect);
            s.bool(&mut o.vflip);
            s.bool(&mut o.hflip);
            s.u8(&mut o.priority);
            s.u8(&mut o.palette);
            s.bool(&mut o.size);
        }

        //Line::start = 0; Line::count = 0;
        self.line_start = 0;
        self.line_count = 0;
        if s.loading() {
            self.phase = Phase::Scanline;
        }
    }
}
