use ppu::counter::PpuCounter;
use ppu::{CpuView, Frame, Ppu};
use std::time::{Duration, Instant};

/// Minimal CPU-side harness: keeps a CPU PpuCounter in lockstep with the PPU's
/// clock, the way the S-CPU glue will.
struct Sys {
    ppu: Box<Ppu>,
    cpu: PpuCounter,
    pio: u8,
    /// CPU clocks between PPU synchronizations
    sync_every: u32,
    pending: u32,
    flush_time: Duration,
}

impl Sys {
    fn new() -> Self {
        let mut ppu = Ppu::new();
        ppu.power(false, true);
        let mut cpu = PpuCounter::default();
        cpu.reset(true);
        Sys { ppu, cpu, pio: 0xff, sync_every: 2, pending: 0, flush_time: Duration::ZERO }
    }

    fn view(&self) -> CpuView {
        CpuView { hcounter: self.cpu.hcounter(), vcounter: self.cpu.vcounter(), hdot: self.cpu.hdot(), pio: self.pio }
    }

    fn sync(&mut self) {
        self.ppu.clock -= self.pending as i64;
        self.pending = 0;
        self.ppu.run();
    }

    fn w(&mut self, addr: u32, data: u8) {
        self.sync();
        let v = self.view();
        self.ppu.write_io(addr, data, &v);
    }

    fn r(&mut self, addr: u32) -> u8 {
        self.sync();
        let v = self.view();
        self.ppu.read_io(addr, 0, &v)
    }

    /// Advance the CPU by 2 clocks; returns Some(frame) at the frame event (V = vdisp).
    fn step2(&mut self) -> Option<Frame> {
        let new_line = self.cpu.tick(self.ppu.interlace());
        self.pending += 2;
        if self.pending >= self.sync_every {
            self.sync();
        }
        if new_line && self.cpu.vcounter() == self.ppu.vdisp() {
            self.sync();
            let t = Instant::now();
            self.ppu.flush_lines();
            self.flush_time += t.elapsed();
            return Some(self.ppu.refresh());
        }
        None
    }

    fn run_frame(&mut self) -> Frame {
        loop {
            if let Some(f) = self.step2() {
                return f;
            }
        }
    }

    fn vram_write(&mut self, addr: u16, words: &[u16]) {
        self.w(0x2115, 0x80);
        self.w(0x2116, addr as u8);
        self.w(0x2117, (addr >> 8) as u8);
        for &wd in words {
            self.w(0x2118, wd as u8);
            self.w(0x2119, (wd >> 8) as u8);
        }
    }

    fn cgram_write(&mut self, index: u8, color: u16) {
        self.w(0x2121, index);
        self.w(0x2122, color as u8);
        self.w(0x2122, (color >> 8) as u8);
    }

    fn pixel(&self, x: usize, line: usize) -> u16 {
        // overscan off: line y is drawn at output row y + 7, pitch 1024
        self.ppu.output()[(line + 7) * 1024 + x]
    }
}

/// SNES CGRAM color (red in bits 0-4) -> fast PPU output format at full brightness (red in bits 10-14).
fn out(c: u16) -> u16 {
    (c & 31) << 10 | (c & 0x3e0) | (c >> 10 & 31)
}

const RED: u16 = 0x001f;
const BLUE: u16 = 0x7c00;
const GREEN: u16 = 0x03e0;

fn setup_scene(s: &mut Sys) {
    s.w(0x2100, 0x80); // force blank
    s.w(0x2105, 0x01); // mode 1
    s.w(0x2107, 0x00); // BG1 tilemap @ 0x0000
    s.w(0x210b, 0x01); // BG1 chr @ 0x1000
    s.w(0x2101, 0x01); // OBJ chr @ 0x2000, 8x8/16x16

    s.vram_write(0x0000, &[0x0001]); // tilemap (0,0) = tile 1, palette 0
    s.vram_write(0x1010, &[0x00ff; 8]); // tile 1: every pixel = color 1 (4bpp)
    s.vram_write(0x2000, &[0x00ff; 8]); // obj char 0: every pixel = color 1

    s.cgram_write(0, RED); // backdrop
    s.cgram_write(1, BLUE);
    s.cgram_write(129, GREEN); // obj palette 0, color 1

    s.w(0x2102, 0);
    s.w(0x2103, 0);
    for n in 0..128 {
        if n == 0 {
            for b in [100u8, 50, 0, 0x30] {
                s.w(0x2104, b);
            }
        } else {
            for b in [0u8, 0xf0, 0, 0] {
                s.w(0x2104, b);
            }
        }
    }
    for _ in 0..32 {
        s.w(0x2104, 0);
    }

    s.w(0x212c, 0x11); // TM: BG1 + OBJ
    s.w(0x2100, 0x0f); // display on, full brightness
}

#[test]
fn renders_bg_and_sprite() {
    let mut s = Sys::new();
    setup_scene(&mut s);
    let f1 = s.run_frame();
    assert_eq!(f1, Frame { pitch: 1024, width: 256, height: 240, scale: 1 });
    let _ = s.run_frame();

    // BG1 tile at lines 1..=7 (vscroll 0 => line y shows BG row y), x 0..8
    for y in 1..=7 {
        for x in 0..8 {
            assert_eq!(s.pixel(x, y), out(BLUE), "bg pixel {x},{y}");
        }
        assert_eq!(s.pixel(8, y), out(RED));
    }
    assert_eq!(s.pixel(0, 8), out(RED));
    // sprite at OAM y=50 shows on lines 51..=58, x 100..=107
    for y in 51..=58 {
        assert_eq!(s.pixel(99, y), out(RED));
        for x in 100..108 {
            assert_eq!(s.pixel(x, y), out(GREEN), "obj pixel {x},{y}");
        }
        assert_eq!(s.pixel(108, y), out(RED));
    }
    assert_eq!(s.pixel(100, 50), out(RED));
    assert_eq!(s.pixel(100, 59), out(RED));
    // last visible line rendered, beyond vdisp not.
    assert_eq!(s.pixel(200, 224), out(RED));
}

#[test]
fn color_math_fixed_add() {
    let mut s = Sys::new();
    setup_scene(&mut s);
    s.w(0x2130, 0x00); // fixed color, windows "always"
    s.w(0x2131, 0x20); // add on backdrop
    s.w(0x2132, 0x40 | 16); // fixed green = 16
    s.run_frame();
    s.run_frame();
    assert_eq!(s.pixel(200, 100), out(RED | 16 << 5));
    // BG1 not enabled for math
    assert_eq!(s.pixel(0, 1), out(BLUE));
}

#[test]
fn brightness_and_force_blank() {
    let mut s = Sys::new();
    setup_scene(&mut s);
    s.w(0x2100, 0x80);
    s.run_frame();
    s.run_frame();
    assert_eq!(s.pixel(200, 100), 0);
    s.w(0x2100, 0x07);
    s.run_frame();
    // luma 7/15 * 31 + 0.5 = 14
    assert_eq!(s.pixel(200, 100), 14 << 10);
}

#[test]
fn run_is_resumable_at_any_granularity() {
    let mut a = Sys::new();
    let mut b = Sys::new();
    b.sync_every = 22; // coarser, irregular-ish synchronization
    setup_scene(&mut a);
    setup_scene(&mut b);
    for _ in 0..3 {
        let fa = a.run_frame();
        let fb = b.run_frame();
        assert_eq!(fa, fb);
        a.sync();
        b.sync();
        assert_eq!(a.ppu.counter.vcounter(), b.ppu.counter.vcounter());
        assert_eq!(a.ppu.counter.hcounter(), b.ppu.counter.hcounter());
        assert_eq!(a.ppu.clock, b.ppu.clock);
        assert!(a.ppu.output()[..1024 * 480] == b.ppu.output()[..1024 * 480]);
    }
}

#[test]
fn vram_cgram_oam_roundtrip() {
    let mut s = Sys::new(); // display disabled after power
    // VRAM: increment on high byte access
    s.vram_write(0x1234, &[0xbeef, 0xcafe]);
    s.w(0x2116, 0x34);
    s.w(0x2117, 0x12); // prefetch
    assert_eq!(s.r(0x2139), 0xef);
    assert_eq!(s.r(0x213a), 0xbe);
    // bsnes: the latch is reloaded from the current address before it increments
    assert_eq!(s.r(0x2139), 0xef);
    assert_eq!(s.r(0x213a), 0xbe);
    assert_eq!(s.r(0x2139), 0xfe);
    assert_eq!(s.r(0x213a), 0xca);
    // full 24-bit address mirrors
    s.w(0x802116, 0x34);
    s.w(0x002117, 0x12);
    assert_eq!(s.r(0x80_2139), 0xef);

    // CGRAM
    s.cgram_write(5, 0x7abc & 0x7fff);
    s.w(0x2121, 5);
    assert_eq!(s.r(0x213b), 0xbc);
    assert_eq!(s.r(0x213b) & 0x7f, 0x7a);

    // OAM low table
    s.w(0x2102, 0);
    s.w(0x2103, 0);
    for b in [0x12u8, 0x34, 0x56, 0xf8] {
        s.w(0x2104, b);
    }
    // high table byte for objects 0-3
    s.w(0x2102, 0x00);
    s.w(0x2103, 0x01);
    s.w(0x2104, 0b1010_0111);
    s.w(0x2102, 0);
    s.w(0x2103, 0);
    assert_eq!(s.r(0x2138), 0x12);
    assert_eq!(s.r(0x2138), 0x34);
    assert_eq!(s.r(0x2138), 0x56);
    assert_eq!(s.r(0x2138), 0xf8);
    s.w(0x2102, 0x00);
    s.w(0x2103, 0x01);
    assert_eq!(s.r(0x2138), 0b1010_0111);
    assert_eq!(s.ppu.objects[0].x, 0x112);
    assert!(s.ppu.objects[0].size);
    assert_eq!(s.ppu.objects[0].palette, 4);
    assert_eq!(s.ppu.objects[0].priority, 3);
    assert!(s.ppu.objects[0].vflip && s.ppu.objects[0].hflip);

    // multiply
    s.w(0x211b, 0x00);
    s.w(0x211b, 0x10); // A = 0x1000
    s.w(0x211c, 0xfe); // B high byte = -2
    s.w(0x211c, 0xfe);
    let v = s.r(0x2134) as u32 | (s.r(0x2135) as u32) << 8 | (s.r(0x2136) as u32) << 16;
    assert_eq!(v, (0x1000i32 * -2) as u32 & 0xffffff);
}

#[test]
fn vram_writes_blocked_during_active_display() {
    let mut s = Sys::new();
    s.w(0x2100, 0x0f); // display on
    // advance to line 100 (active display)
    while s.cpu.vcounter() != 100 {
        s.step2();
    }
    s.vram_write(0x0100, &[0x1234]);
    assert_eq!(s.ppu.vram[0x100], 0);
    s.w(0x2100, 0x8f);
    s.vram_write(0x0100, &[0x1234]);
    assert_eq!(s.ppu.vram[0x100], 0x1234);
}

#[test]
fn counter_latching() {
    let mut s = Sys::new();
    while !(s.cpu.vcounter() == 45 && s.cpu.hcounter() == 500) {
        s.step2();
    }
    let hdot = s.cpu.hdot();
    assert_eq!(hdot, 125);
    s.pio = 0x80;
    s.r(0x2137);
    let st = s.r(0x213f);
    assert_eq!(st & 0x40, 0x40); // counters latched flag
    assert_eq!(st & 0x10, 0); // NTSC
    // $213F reset the flip-flops: low then high
    assert_eq!(s.r(0x213c), 125);
    assert_eq!(s.r(0x213c) & 1, 0);
    assert_eq!(s.r(0x213d), 45);
    assert_eq!(s.r(0x213d) & 1, 0);
    // flag cleared after read
    assert_eq!(s.r(0x213f) & 0x40, 0);

    // high bits
    s.ppu.latch_counters_at(0x150, 0x105);
    s.r(0x213f);
    assert_eq!(s.r(0x213c), 0x50);
    assert_eq!(s.r(0x213c) & 1, 1);
    assert_eq!(s.r(0x213d), 0x05);
    assert_eq!(s.r(0x213d) & 1, 1);

    // pio bit 7 clear: no latch on $2137
    s.pio = 0x00;
    s.ppu.latch_counters_at(1, 2);
    s.r(0x2137);
    s.r(0x213f);
    assert_eq!(s.r(0x213c), 1);
}

#[test]
fn colour_helpers() {
    assert_eq!(ppu::color(0x7fff | 15 << 15, false), 0xffffff);
    assert_eq!(ppu::color(0, false), 0);
    assert_eq!(ppu::bgr555_to_rgba8888(0x7c00) & 0xffffff, 0xff0000);
    assert_eq!(ppu::bgr555_to_rgba8888(0x001f), 0xff0000ff);
    assert_eq!(ppu::bgr555_to_rgba8888(0), 0xff000000);
}

/// Busy scene: all mode-1 layers filled + 128 sprites; reports flush timing.
#[test]
fn perf_busy_frame() {
    let mut s = Sys::new();
    s.w(0x2100, 0x80);
    s.w(0x2105, 0x01);
    s.w(0x2107, 0x00);
    s.w(0x2108, 0x04);
    s.w(0x2109, 0x08);
    s.w(0x210b, 0x21);
    s.w(0x210c, 0x03);
    s.w(0x2101, 0x02);
    let mut seed = 0x1234_5678u32;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    let words: Vec<u16> = (0..0x8000).map(|_| rnd() as u16).collect();
    s.vram_write(0, &words);
    for i in 0..256u32 {
        s.cgram_write(i as u8, (rnd() & 0x7fff) as u16);
    }
    s.w(0x2102, 0);
    s.w(0x2103, 0);
    for _ in 0..544 {
        let b = rnd() as u8;
        s.w(0x2104, b);
    }
    s.w(0x212c, 0x17);
    s.w(0x212d, 0x02);
    s.w(0x2130, 0x02);
    s.w(0x2131, 0x01);
    s.w(0x2100, 0x0f);
    s.run_frame();
    let reference: Vec<u16> = {
        s.run_frame();
        s.ppu.output()[..1024 * 480].to_vec()
    };
    for threads in [1usize, 0] {
        s.ppu.config.render_threads = threads;
        s.flush_time = Duration::ZERO;
        let frames = 30;
        let t = Instant::now();
        for _ in 0..frames {
            s.run_frame();
        }
        let total = t.elapsed();
        eprintln!(
            "busy frame (render_threads={threads}): flush {:?}/frame, total (incl. 2-clock CPU stepping harness) {:?}/frame",
            s.flush_time / frames,
            total / frames
        );
        assert!(s.flush_time / frames < Duration::from_millis(20));
        // serial and parallel rendering must be identical
        assert!(s.ppu.output()[..1024 * 480] == reference[..]);
    }
}

fn random_scene(s: &mut Sys, seed: u32) {
    let mut seed = seed;
    let mut rnd = move || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    s.w(0x2100, 0x80);
    let words: Vec<u16> = (0..0x8000).map(|_| rnd() as u16).collect();
    s.vram_write(0, &words);
    for i in 0..256u32 {
        s.cgram_write(i as u8, (rnd() & 0x7fff) as u16);
    }
    s.w(0x2102, 0);
    s.w(0x2103, 0);
    for _ in 0..544 {
        let b = rnd() as u8;
        s.w(0x2104, b);
    }
    // random register soup (excluding INIDISP/data ports)
    for _ in 0..400 {
        let reg = 0x2101 + rnd() % 0x33;
        if matches!(reg, 0x2104 | 0x2118 | 0x2119 | 0x2122) {
            continue;
        }
        let v = rnd() as u8;
        s.w(reg, v);
    }
}

/// Exercise every mode (incl. hires, interlace, offset-per-tile, mosaic, mode 7, EXTBG,
/// HD mode 7 with and without supersampling) for crashes / out-of-bounds.
#[test]
fn smoke_all_modes() {
    for scale in [1u32, 2, 4] {
        for ss in [false, true] {
            for mode in 0..8u8 {
                for setini in [0x00u8, 0x09, 0x45, 0x0f] {
                    let mut s = Sys::new();
                    s.ppu.config.mode7.scale = scale;
                    s.ppu.config.mode7.supersample = ss;
                    s.ppu.config.deinterlace = mode & 1 == 0;
                    random_scene(&mut s, 0x9e37_79b9 ^ (mode as u32) << 8 ^ setini as u32 ^ scale << 16);
                    s.w(0x2105, mode | 0xf0);
                    s.w(0x2133, setini);
                    s.w(0x2106, 0x3f);
                    s.w(0x212c, 0x1f);
                    s.w(0x212d, 0x1f);
                    s.w(0x2100, 0x0f);
                    s.run_frame();
                    let f = s.run_frame();
                    if mode == 7 && scale > 1 && (!ss || setini & 0x40 != 0) {
                        assert_eq!(f.scale, scale as usize);
                    } else {
                        assert_eq!(f.scale, 1);
                    }
                }
            }
        }
    }
}
