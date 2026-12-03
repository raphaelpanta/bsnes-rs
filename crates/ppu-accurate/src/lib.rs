//! S-PPU: port of bsnes's cycle-based "accurate" PPU (`sfc/ppu`).
//!
//! This is the renderer bsnes uses when Hacks/PPU/Fast is disabled. It emulates
//! the PPU dot by dot (background fetches, sprite evaluation/fetch, windows,
//! color math), so mid-scanline raster effects are supported.
//!
//! Scheduling: the S-CPU is master. It decrements [`Ppu::clock`] by the number of
//! master clocks it executes, then calls [`Ppu::run`], which executes the PPU
//! until `clock >= 0`. bsnes's `PPU::main()` (one coroutine per scanline with a
//! yield point after every 2-clock `step()`) is converted into a resumable state
//! machine ([`Phase`]) so that `run()` stops exactly where the coroutine would
//! yield and resumes later with identical results.
//!
//! Output: the public API and the output buffer layout match the fast PPU
//! (`crates/ppu`): `refresh()` returns a [`Frame`] with the same pitch/width/height
//! conventions (pitch 1024 progressive / 512 interlaced, width 256 or 512,
//! height 240 or 480, 15-bit color with red in bits 10-14 after brightness).

mod background;
mod bsnes_state;
mod io;
mod object;
mod screen;
mod window;

pub use ppu::counter::PpuCounter;
pub use ppu::{bgr555_to_rgba8888, color, video_palette, CpuView, Frame};

pub use background::{Background, BgIo, BgMosaic, BgTile, Pixel};
pub use object::{Object, OamObject, ObjIo, ObjTile};
pub use screen::Screen;
pub use window::Window;

/// Background modes (bsnes `PPU::Background::Mode`).
pub mod mode {
    pub const BPP2: u8 = 0;
    pub const BPP4: u8 = 1;
    pub const BPP8: u8 = 2;
    pub const MODE7: u8 = 3;
    pub const INACTIVE: u8 = 4;
}

/// Configuration used by the accurate PPU (bsnes `configuration.system.ppu1/ppu2`
/// and `configuration.video.blurEmulation`). `ppu1_version`, `ppu2_version` and
/// `vram_size` are applied at [`Ppu::power`] (bsnes applies them at load()).
#[derive(Clone, Copy, Debug)]
pub struct Config {
    /// allowed values: 1
    pub ppu1_version: u32,
    /// allowed values: 1, 2, 3
    pub ppu2_version: u32,
    /// VRAM size in bytes: 0x10000 (standard) or 0x20000 (hardware mod).
    pub vram_size: u32,
    /// bsnes `configuration.video.blurEmulation` (applied in `refresh()` to hires frames).
    pub blur_emulation: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { ppu1_version: 1, ppu2_version: 3, vram_size: 0x10000, blur_emulation: true }
    }
}

/// `ppu.display`
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Display {
    pub interlace: bool,
    pub overscan: bool,
    pub vdisp: u32,
}

/// `ppu1` / `ppu2`
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Chip {
    pub version: u8,
    pub mdr: u8,
}

/// `PPU::Latch`
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Latch {
    pub vram: u16,
    pub oam: u8,
    pub cgram: u8,
    pub bgofs_ppu1: u8,
    /// uint3
    pub bgofs_ppu2: u8,
    pub mode7: u8,
    pub counters: bool,
    pub hcounter: bool,
    pub vcounter: bool,
    /// uint10
    pub oam_address: u16,
    pub cgram_address: u8,
}

/// `PPU::IO`
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Io {
    pub display_disable: bool,
    pub display_brightness: u8,
    pub oam_base_address: u16,
    pub oam_address: u16,
    pub oam_priority: bool,
    pub bg_priority: bool,
    pub bg_mode: u8,
    pub hoffset_mode7: u16,
    pub voffset_mode7: u16,
    pub vram_increment_mode: bool,
    pub vram_mapping: u8,
    pub vram_increment_size: u16,
    pub vram_address: u16,
    pub repeat_mode7: u8,
    pub vflip_mode7: bool,
    pub hflip_mode7: bool,
    pub m7a: u16,
    pub m7b: u16,
    pub m7c: u16,
    pub m7d: u16,
    pub m7x: u16,
    pub m7y: u16,
    pub cgram_address: u8,
    pub cgram_address_latch: bool,
    pub extbg: bool,
    pub pseudo_hires: bool,
    pub overscan: bool,
    pub interlace: bool,
    pub hcounter: u16,
    pub vcounter: u16,
}

/// `PPU::Mosaic`
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Mosaic {
    /// uint5 (1..=16)
    pub size: u8,
    /// uint5
    pub vcounter: u8,
}

/// Where the (converted) `PPU::main()` coroutine resumes.
#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Start of `main()`: per-scanline setup.
    LineStart,
    /// About to execute `cycle<H>()` (H = hcounter, even, 0..=1078).
    Cycle(u32),
    /// `obj.fetch()`: looking at item `fetch.item` (counting down).
    FetchItem,
    /// `obj.fetch()`: inside the tile loop of the current item, at tile `fetch.tx`.
    FetchTile,
    /// `obj.fetch()`: second VRAM read of the current tile.
    FetchRead1,
    /// Inside `step(clocks)`: `clocks` remain (in 2-clock units), then go to `next`.
    Wait { clocks: u32, next: Next },
}

#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Next {
    #[default]
    LineStart,
    FetchItem,
    FetchTile,
    FetchRead1,
}

/// Locals of `Object::fetch()` that live across yield points.
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
struct FetchCtx {
    item: i32,
    index: usize,
    tx: u32,
    tile_width: u32,
    x: u32,
    y: u32,
    tiledata_address: u16,
    chrx: u16,
    chry: u16,
    n: usize,
    address: u16,
}

/// Internal render buffer (bsnes layout: line y at `y * 1024`, two 512-pixel halves).
const BUFFER_SIZE: usize = 1024 * 256;
/// Size of the `output()` buffer.
pub const OUTPUT_SIZE: usize = 1024 * 256;

#[derive(savestate::Serializable)]
pub struct Ppu {
    /// Relative clock vs. the CPU (bsnes `ppu.clock`). CPU subtracts; `run()` adds.
    pub clock: i64,
    /// Set while the system emulates bsnes's synchronizing save scheduler, which resumes this
    /// thread itself (`run_synchronizing`): `run()` (the register handlers' catch-up) does
    /// nothing then.
    #[savestate(skip)]
    pub sync_hold: bool,
    pub counter: PpuCounter,
    #[savestate(skip)]
    pub config: Config,
    pub display: Display,
    pub ppu1: Chip,
    pub ppu2: Chip,
    pub latch: Latch,
    pub io: Io,
    /// 64K words; accessed through `vram_mask`.
    pub vram: Vec<u16>,
    pub vram_mask: u16,

    pub mosaic: Mosaic,
    pub bg: [Background; 4],
    pub obj: Object,
    pub window: Window,
    pub screen: Screen,

    ntsc: bool,
    phase: Phase,
    fetch: FetchCtx,
    /// any pixel of the current frame (V < vdisp) was rendered in hires.
    frame_hires: bool,
    /// bsnes `ppu.output` (rendering in progress).
    buffer: Vec<u16>,
    /// completed frame, in the fast PPU's layout.
    #[savestate(skip)]
    output: Vec<u16>,
    #[savestate(skip)]
    hold: bool,
    #[savestate(skip)]
    held: std::collections::VecDeque<Vec<u16>>,
    /// 16 * 32768
    #[savestate(skip)]
    light_table: Vec<u16>,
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
                        light_table[(l << 15 | r << 10 | g << 5 | b) as usize] = (ab << 10 | ag << 5 | ar) as u16;
                    }
                }
            }
        }
        Box::new(Ppu {
            clock: 0,
            sync_hold: false,
            counter: PpuCounter::default(),
            config: Config::default(),
            display: Display { interlace: false, overscan: false, vdisp: 225 },
            ppu1: Chip { version: 1, mdr: 0 },
            ppu2: Chip { version: 3, mdr: 0 },
            latch: Latch::default(),
            io: Io::default(),
            vram: vec![0; 0x10000],
            vram_mask: 0x7fff,
            mosaic: Mosaic { size: 1, vcounter: 0 },
            bg: [Background::new(0), Background::new(1), Background::new(2), Background::new(3)],
            obj: Object::default(),
            window: Window::default(),
            screen: Screen::default(),
            ntsc: true,
            phase: Phase::LineStart,
            fetch: FetchCtx::default(),
            frame_hires: false,
            buffer: vec![0; BUFFER_SIZE],
            output: vec![0; OUTPUT_SIZE],
            hold: false,
            held: Default::default(),
            light_table,
        })
    }

    // ---- accessors ----
    #[inline] pub fn interlace(&self) -> bool { self.display.interlace }
    #[inline] pub fn overscan(&self) -> bool { self.display.overscan }
    #[inline] pub fn vdisp(&self) -> u32 { self.display.vdisp }
    /// Whether the current frame contains hires pixels (output width 512).
    #[inline] pub fn hires(&self) -> bool { self.frame_hires }
    #[inline] pub fn field(&self) -> bool { self.counter.field() }
    #[inline] pub fn ntsc(&self) -> bool { self.ntsc }
    #[inline] pub(crate) fn vcounter(&self) -> u32 { self.counter.vcounter() }
    #[inline] pub(crate) fn hcounter(&self) -> u32 { self.counter.hcounter() }

    #[inline(always)]
    pub(crate) fn vram_at(&self, address: u32) -> u16 {
        self.vram[(address & self.vram_mask as u32) as usize]
    }

    /// The completed frame (after `refresh()`), 15-bit color, red in bits 10-14.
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
        (248 * 2 * 512).min(self.output.len())
    }
    pub fn output_mut(&mut self) -> &mut [u16] { &mut self.output }
    /// bsnes's raw `ppu.output` buffer (frame in progress; 512 pixels per line,
    /// line y at `y * 1024`, second half = odd field / duplicate row).
    pub fn raw_output(&self) -> &[u16] { &self.buffer }

    /// The accurate PPU renders as it goes; nothing to flush.
    pub fn flush_lines(&mut self) {}

    /// Advance by `clocks` (a multiple of 2) without yielding in between.
    #[inline(always)]
    fn step(&mut self, clocks: u32) {
        self.counter.tick_clocks(clocks, self.display.interlace);
        self.clock += clocks as i64;
    }

    /// Execute the PPU until `clock >= 0`.
    pub fn run(&mut self) {
        if self.sync_hold {
            return;
        }
        while self.clock < 0 {
            match self.phase {
                Phase::LineStart => self.line_start(),
                Phase::Cycle(h) => self.run_cycles(h),
                Phase::FetchItem => self.fetch_item(),
                Phase::FetchTile => self.fetch_tile(),
                Phase::FetchRead1 => self.fetch_read1(),
                Phase::Wait { clocks, next } => {
                    //step(clocks) is a sequence of 2-clock steps, each a potential yield point:
                    //advance to the first step at which clock >= 0 (or until done).
                    let need = ((-self.clock) as u64 + 1) & !1;
                    let n = (clocks as u64).min(need) as u32;
                    self.step(n);
                    let rem = clocks - n;
                    self.phase = if rem > 0 {
                        Phase::Wait { clocks: rem, next }
                    } else {
                        match next {
                            Next::LineStart => Phase::LineStart,
                            Next::FetchItem => Phase::FetchItem,
                            Next::FetchTile => Phase::FetchTile,
                            Next::FetchRead1 => Phase::FetchRead1,
                        }
                    };
                }
            }
        }
    }

    /// Beginning of bsnes `PPU::main()`.
    fn line_start(&mut self) {
        let v = self.vcounter();
        if v == 0 {
            if self.display.overscan && !self.io.overscan {
                //when disabling overscan, clear the overscan area that won't be rendered to:
                for y in 1..=240usize {
                    if (8..=231).contains(&y) {
                        continue;
                    }
                    self.buffer[y * 1024..y * 1024 + 1024].fill(0);
                }
            }
            self.display.interlace = self.io.interlace;
            self.display.overscan = self.io.overscan;
            self.obj_frame();
            self.frame_hires = false;
        }

        self.mosaic_scanline();
        for id in 0..4 {
            self.bg_scanline(id);
        }
        self.obj_scanline();
        self.window.scanline();
        self.screen_scanline();

        if v > 240 {
            self.phase = Phase::Wait { clocks: self.counter.hperiod(), next: Next::LineStart };
        } else {
            self.phase = Phase::Cycle(0);
        }
    }

    /// `cycle<H>()` for H = h, h+2, ... until a yield or H = 1080 (then `obj.fetch()`).
    fn run_cycles(&mut self, mut h: u32) {
        loop {
            self.cycle(h);
            self.step(2);
            h += 2;
            if h == 1080 {
                self.fetch.item = 31;
                self.phase = Phase::FetchItem;
                return;
            }
            if self.clock >= 0 {
                self.phase = Phase::Cycle(h);
                return;
            }
        }
    }

    #[inline(always)]
    fn cycle(&mut self, h: u32) {
        if h <= 1016 && h % 8 == 0 {
            //cycleObjectEvaluate
            self.obj_evaluate((h >> 3) as u8 & 127);
        }
        if h <= 1054 && h % 4 == 0 {
            self.cycle_background_fetch((h / 4) & 7);
        }
        if h == 56 {
            for id in 0..4 {
                self.bg_begin(id);
            }
        }
        if (56..=1078).contains(&h) {
            if (h - 56) % 4 == 0 {
                //cycleBackgroundBelow
                for id in 0..4 {
                    self.bg_run(id, true);
                }
            } else {
                //cycleBackgroundAbove
                for id in 0..4 {
                    self.bg_run(id, false);
                }
                //cycleRenderPixel
                self.obj_run();
                self.window_run();
                self.screen_run();
            }
        }
    }

    fn cycle_background_fetch(&mut self, cycle: u32) {
        const BG1: usize = 0;
        const BG2: usize = 1;
        const BG3: usize = 2;
        const BG4: usize = 3;
        match self.io.bg_mode {
            0 => match cycle {
                0 => self.bg_fetch_name_table(BG4),
                1 => self.bg_fetch_name_table(BG3),
                2 => self.bg_fetch_name_table(BG2),
                3 => self.bg_fetch_name_table(BG1),
                4 => self.bg_fetch_character(BG4, 0, false),
                5 => self.bg_fetch_character(BG3, 0, false),
                6 => self.bg_fetch_character(BG2, 0, false),
                _ => self.bg_fetch_character(BG1, 0, false),
            },
            1 => match cycle {
                0 => self.bg_fetch_name_table(BG3),
                1 => self.bg_fetch_name_table(BG2),
                2 => self.bg_fetch_name_table(BG1),
                3 => self.bg_fetch_character(BG3, 0, false),
                4 => self.bg_fetch_character(BG2, 0, false),
                5 => self.bg_fetch_character(BG2, 1, false),
                6 => self.bg_fetch_character(BG1, 0, false),
                _ => self.bg_fetch_character(BG1, 1, false),
            },
            2 => match cycle {
                0 => self.bg_fetch_name_table(BG2),
                1 => self.bg_fetch_name_table(BG1),
                2 => self.bg_fetch_offset(BG3, 0),
                3 => self.bg_fetch_offset(BG3, 8),
                4 => self.bg_fetch_character(BG2, 0, false),
                5 => self.bg_fetch_character(BG2, 1, false),
                6 => self.bg_fetch_character(BG1, 0, false),
                _ => self.bg_fetch_character(BG1, 1, false),
            },
            3 => match cycle {
                0 => self.bg_fetch_name_table(BG2),
                1 => self.bg_fetch_name_table(BG1),
                2 => self.bg_fetch_character(BG2, 0, false),
                3 => self.bg_fetch_character(BG2, 1, false),
                4 => self.bg_fetch_character(BG1, 0, false),
                5 => self.bg_fetch_character(BG1, 1, false),
                6 => self.bg_fetch_character(BG1, 2, false),
                _ => self.bg_fetch_character(BG1, 3, false),
            },
            4 => match cycle {
                0 => self.bg_fetch_name_table(BG2),
                1 => self.bg_fetch_name_table(BG1),
                2 => self.bg_fetch_offset(BG3, 0),
                3 => self.bg_fetch_character(BG2, 0, false),
                4 => self.bg_fetch_character(BG1, 0, false),
                5 => self.bg_fetch_character(BG1, 1, false),
                6 => self.bg_fetch_character(BG1, 2, false),
                _ => self.bg_fetch_character(BG1, 3, false),
            },
            5 => match cycle {
                0 => self.bg_fetch_name_table(BG2),
                1 => self.bg_fetch_name_table(BG1),
                2 => self.bg_fetch_character(BG2, 0, false),
                3 => self.bg_fetch_character(BG2, 0, true),
                4 => self.bg_fetch_character(BG1, 0, false),
                5 => self.bg_fetch_character(BG1, 1, false),
                6 => self.bg_fetch_character(BG1, 0, true),
                _ => self.bg_fetch_character(BG1, 1, true),
            },
            6 => match cycle {
                0 => self.bg_fetch_name_table(BG2),
                1 => self.bg_fetch_name_table(BG1),
                2 => self.bg_fetch_offset(BG3, 0),
                3 => self.bg_fetch_offset(BG3, 8),
                4 => self.bg_fetch_character(BG1, 0, false),
                5 => self.bg_fetch_character(BG1, 1, false),
                6 => self.bg_fetch_character(BG1, 0, true),
                _ => self.bg_fetch_character(BG1, 1, true),
            },
            //7: handled separately by mode7
            _ => {}
        }
    }

    // ---- obj.fetch() as a resumable state machine ----

    fn fetch_item(&mut self) {
        let active = self.obj.t.active as usize;
        loop {
            let i = self.fetch.item;
            if i < 0 {
                self.obj.io.time_over |= self.obj.t.tile_count > 34;
                self.obj.io.range_over |= self.obj.t.item_count > 32;
                //H = 1352 (max)
                let clocks = self.counter.hperiod() - self.counter.hcounter();
                self.phase = Phase::Wait { clocks, next: Next::LineStart };
                return;
            }
            let item = self.obj.t.item[active][i as usize];
            if !item.valid {
                self.fetch.item -= 1;
                continue;
            }
            if self.io.display_disable || self.vcounter() >= self.vdisp() - 1 {
                self.fetch.item -= 1;
                self.phase = Phase::Wait { clocks: 8, next: Next::FetchItem };
                return;
            }

            self.latch.oam_address = 0x0200 + (item.index as u16 >> 2);
            let index = item.index as usize;
            let sprite = self.obj.oam[index];
            let width = self.obj_width(&sprite);
            let height = self.obj_height(&sprite);

            let tile_width = width >> 3;
            let x = sprite.x as i32;
            let mut y = (self.obj.t.y as i32 - sprite.y as i32) & 0xff;
            if self.obj.io.interlace {
                y <<= 1;
            }
            if sprite.vflip {
                let (w, h) = (width as i32, height as i32);
                if w == h {
                    y = h - 1 - y;
                } else if y < w {
                    y = w - 1 - y;
                } else {
                    y = w + (w - 1) - (y - w);
                }
            }
            if self.obj.io.interlace {
                let f = self.field() as i32;
                y = if !sprite.vflip { y + f } else { y - f };
            }
            let x = (x & 511) as u32;
            let y = (y & 255) as u32;

            let mut tiledata_address = self.obj.io.tiledata_address;
            if sprite.nameselect {
                tiledata_address = tiledata_address.wrapping_add(((1 + self.obj.io.nameselect as u16) << 12) as u16);
            }
            let chrx = (sprite.character & 15) as u16;
            let chry = ((((sprite.character >> 4) as u16) + (y >> 3) as u16) & 15) << 4;

            self.fetch.index = index;
            self.fetch.tx = 0;
            self.fetch.tile_width = tile_width;
            self.fetch.x = x;
            self.fetch.y = y;
            self.fetch.tiledata_address = tiledata_address;
            self.fetch.chrx = chrx;
            self.fetch.chry = chry;
            self.phase = Phase::FetchTile;
            return;
        }
    }

    fn fetch_tile(&mut self) {
        let active = self.obj.t.active as usize;
        let f = self.fetch;
        let mut tx = f.tx;
        loop {
            if tx >= f.tile_width {
                self.fetch.item -= 1;
                self.phase = Phase::FetchItem;
                return;
            }
            let sx = (f.x + (tx << 3)) & 511;
            if f.x != 256 && sx >= 256 && sx + 7 < 512 {
                tx += 1;
                continue;
            }
            let count = self.obj.t.tile_count;
            self.obj.t.tile_count += 1;
            if count >= 34 {
                self.fetch.item -= 1;
                self.phase = Phase::FetchItem;
                return;
            }
            let n = (self.obj.t.tile_count - 1) as usize;
            let sprite = self.obj.oam[f.index];
            let tile = &mut self.obj.t.tile[active][n];
            tile.valid = true;
            tile.x = sx as u16;
            tile.priority = sprite.priority;
            tile.palette = 128 + (sprite.palette << 4);
            tile.hflip = sprite.hflip;

            let mx = if !sprite.hflip { tx } else { f.tile_width - 1 - tx };
            let pos = f.tiledata_address as u32 + (((f.chry as u32) + ((f.chrx as u32 + mx) & 15)) << 4);
            let address = ((pos & 0xfff0) + (f.y & 7)) as u16;

            if !self.io.display_disable {
                let d = self.vram_at(address as u32) as u32;
                self.obj.t.tile[active][n].data = d;
            }
            self.fetch.tx = tx;
            self.fetch.n = n;
            self.fetch.address = address;
            self.phase = Phase::Wait { clocks: 4, next: Next::FetchRead1 };
            return;
        }
    }

    fn fetch_read1(&mut self) {
        let active = self.obj.t.active as usize;
        if !self.io.display_disable {
            let d = self.vram_at(self.fetch.address as u32 + 8) as u32;
            self.obj.t.tile[active][self.fetch.n].data |= d << 16;
        }
        self.fetch.tx += 1;
        self.phase = Phase::Wait { clocks: 4, next: Next::FetchTile };
    }

    // ---- mosaic.cpp ----

    #[inline]
    pub(crate) fn mosaic_enable(&self) -> bool {
        self.bg.iter().any(|b| b.mosaic.enable)
    }

    #[inline]
    pub(crate) fn mosaic_voffset(&self) -> u32 {
        (self.mosaic.size as u32).wrapping_sub(self.mosaic.vcounter as u32)
    }

    fn mosaic_scanline(&mut self) {
        if self.vcounter() == 1 {
            self.mosaic.vcounter = if self.mosaic_enable() { (self.mosaic.size + 1) & 31 } else { 0 };
        }
        if self.mosaic.vcounter != 0 {
            self.mosaic.vcounter -= 1;
            if self.mosaic.vcounter == 0 {
                self.mosaic.vcounter = if self.mosaic_enable() { self.mosaic.size } else { 0 };
            }
        }
    }

    /// bsnes `PPU::refresh()`: finalize the frame into `output()`.
    ///
    /// bsnes's accurate PPU always produces a 512x480 image; here it is converted
    /// to the fast PPU's conventions: lowres frames are 256 pixels wide (every
    /// lowres pixel is drawn twice by the accurate PPU, so this is lossless),
    /// progressive frames use pitch 1024 (one row per scanline) and interlaced
    /// frames pitch 512 (fields interleaved). Blur emulation (bsnes: average with
    /// the right neighbor over the 512-wide line) is applied to hires frames.
    pub fn refresh(&mut self) -> Frame {
        let interlace = self.interlace();
        let hires = self.frame_hires;
        let blur = self.config.blur_emulation;
        let pitch = 512usize << (!interlace) as usize;
        let width = 256usize << hires as usize;
        let height = 240usize << interlace as usize;

        self.preserve_output();
        //rows 0..247 (V + 7 for V <= 240), both 512-pixel halves.
        let rows = 248 * 2;
        for r in 0..rows {
            let src = &self.buffer[r * 512..r * 512 + 512];
            let dst = &mut self.output[r * 512..r * 512 + 512];
            if hires {
                if blur {
                    for x in 0..511 {
                        let a = src[x] as u32;
                        let b = src[x + 1] as u32;
                        dst[x] = ((a + b - ((a ^ b) & 0x0421)) >> 1) as u16;
                    }
                    dst[511] = src[511];
                } else {
                    dst.copy_from_slice(src);
                }
            } else {
                for x in 0..256 {
                    dst[x] = src[x * 2];
                }
            }
        }

        Frame { pitch, width, height, scale: 1 }
    }

    /// bsnes `PPU::power()`. `randomize` is bsnes `random.array`, `bias` is
    /// `random.bias` (bsnes `random()` == `bias(0)`).
    pub fn power(
        &mut self,
        reset: bool,
        ntsc: bool,
        randomize: &mut dyn FnMut(&mut [u8]),
        bias: &mut dyn FnMut(u64) -> u64,
    ) {
        //PPU::load()
        self.ppu1.version = self.config.ppu1_version.clamp(1, 1) as u8;
        self.ppu2.version = self.config.ppu2_version.clamp(1, 3) as u8;
        let mask = (self.config.vram_size / 2).wrapping_sub(1);
        self.vram_mask = if mask != 0xffff { 0x7fff } else { 0xffff };

        self.ntsc = ntsc;
        self.clock = 0;
        self.phase = Phase::LineStart;
        self.fetch = FetchCtx::default();
        self.counter.reset(ntsc);
        self.buffer.fill(0);
        self.output.fill(0);
        self.frame_hires = false;

        if !reset {
            let mut bytes = vec![0u8; self.vram.len() * 2];
            randomize(&mut bytes);
            for (i, w) in self.vram.iter_mut().enumerate() {
                *w = u16::from_le_bytes([bytes[i * 2], bytes[i * 2 + 1]]);
            }
        }

        self.ppu1.mdr = bias(0xff) as u8;
        self.ppu2.mdr = bias(0xff) as u8;

        let mut r = || bias(0);
        self.latch.vram = r() as u16;
        self.latch.oam = r() as u8;
        self.latch.cgram = r() as u8;
        self.latch.bgofs_ppu1 = r() as u8;
        self.latch.bgofs_ppu2 = r() as u8 & 7;
        self.latch.mode7 = r() as u8;
        self.latch.counters = false;
        self.latch.hcounter = false;
        self.latch.vcounter = false;
        self.latch.oam_address = 0;
        self.latch.cgram_address = 0;

        //$2100  INIDISP
        self.io.display_disable = true;
        self.io.display_brightness = 0;
        //$2102  OAMADDL / $2103  OAMADDH
        self.io.oam_base_address = (r() as u16 & !1) & 0x3ff;
        self.io.oam_address = r() as u16 & 0x3ff;
        self.io.oam_priority = r() & 1 != 0;
        //$2105  BGMODE
        self.io.bg_priority = false;
        self.io.bg_mode = 0;
        //$210d  BG1HOFS / $210e  BG1VOFS
        self.io.hoffset_mode7 = r() as u16;
        self.io.voffset_mode7 = r() as u16;
        //$2115  VMAIN
        self.io.vram_increment_mode = bias(1) & 1 != 0;
        let mut r = || bias(0);
        self.io.vram_mapping = r() as u8 & 3;
        self.io.vram_increment_size = 1;
        //$2116  VMADDL / $2117  VMADDH
        self.io.vram_address = r() as u16;
        //$211a  M7SEL
        self.io.repeat_mode7 = r() as u8 & 3;
        self.io.vflip_mode7 = r() & 1 != 0;
        self.io.hflip_mode7 = r() & 1 != 0;
        //$211b-$2120
        self.io.m7a = r() as u16;
        self.io.m7b = r() as u16;
        self.io.m7c = r() as u16;
        self.io.m7d = r() as u16;
        self.io.m7x = r() as u16;
        self.io.m7y = r() as u16;
        //$2121  CGADD
        self.io.cgram_address = r() as u8;
        self.io.cgram_address_latch = r() & 1 != 0;
        //$2133  SETINI
        self.io.extbg = r() & 1 != 0;
        self.io.pseudo_hires = r() & 1 != 0;
        self.io.overscan = false;
        self.io.interlace = false;
        //$213c  OPHCT / $213d  OPVCT
        self.io.hcounter = 0;
        self.io.vcounter = 0;

        //mosaic.power()
        self.mosaic.size = ((r() & 15) + 1) as u8;
        self.mosaic.vcounter = 0;

        for bg in self.bg.iter_mut() {
            bg.power(&mut r);
        }
        self.obj.power(&mut r);
        self.window.power(&mut r);
        self.screen.power(randomize, &mut || bias(0));

        self.update_video_mode();
    }
}
