//! Drives the accurate PPU (and the fast PPU from `crates/ppu`) through
//! write_io/read_io with a CPU-side PpuCounter in lockstep, and compares output.

use ppu::counter::PpuCounter;
use ppu::{CpuView, Frame};
use std::time::Instant;

trait Dev {
    fn power(&mut self);
    fn clock_sub(&mut self, n: i64);
    fn run(&mut self);
    fn read_io(&mut self, addr: u32, data: u8, cpu: &CpuView) -> u8;
    fn write_io(&mut self, addr: u32, data: u8, cpu: &CpuView);
    fn vdisp(&self) -> u32;
    fn interlace(&self) -> bool;
    fn flush_lines(&mut self);
    fn refresh(&mut self) -> Frame;
    fn output(&self) -> &[u16];
}

impl Dev for Box<ppu_accurate::Ppu> {
    fn power(&mut self) {
        (**self).power(false, true, &mut |d: &mut [u8]| d.fill(0), &mut |b| b);
    }
    fn clock_sub(&mut self, n: i64) { self.clock -= n; }
    fn run(&mut self) { (**self).run() }
    fn read_io(&mut self, a: u32, d: u8, c: &CpuView) -> u8 { (**self).read_io(a, d, c) }
    fn write_io(&mut self, a: u32, d: u8, c: &CpuView) { (**self).write_io(a, d, c) }
    fn vdisp(&self) -> u32 { (**self).vdisp() }
    fn interlace(&self) -> bool { (**self).interlace() }
    fn flush_lines(&mut self) { (**self).flush_lines() }
    fn refresh(&mut self) -> Frame { (**self).refresh() }
    fn output(&self) -> &[u16] { (**self).output() }
}

impl Dev for Box<ppu::Ppu> {
    fn power(&mut self) {
        self.config.render_threads = 1;
        (**self).power(false, true);
    }
    fn clock_sub(&mut self, n: i64) { self.clock -= n; }
    fn run(&mut self) { (**self).run() }
    fn read_io(&mut self, a: u32, d: u8, c: &CpuView) -> u8 { (**self).read_io(a, d, c) }
    fn write_io(&mut self, a: u32, d: u8, c: &CpuView) { (**self).write_io(a, d, c) }
    fn vdisp(&self) -> u32 { (**self).vdisp() }
    fn interlace(&self) -> bool { (**self).interlace() }
    fn flush_lines(&mut self) { (**self).flush_lines() }
    fn refresh(&mut self) -> Frame { (**self).refresh() }
    fn output(&self) -> &[u16] { (**self).output() }
}

struct Sys<P: Dev> {
    ppu: P,
    cpu: PpuCounter,
    pio: u8,
    sync_every: u32,
    pending: u32,
    /// pseudo-random sync granularity (overrides sync_every when set)
    jitter: Option<u64>,
}

impl<P: Dev> Sys<P> {
    fn new(mut ppu: P, sync_every: u32) -> Self {
        ppu.power();
        let mut cpu = PpuCounter::default();
        cpu.reset(true);
        Sys { ppu, cpu, pio: 0xff, sync_every, pending: 0, jitter: None }
    }

    fn view(&self) -> CpuView {
        CpuView { hcounter: self.cpu.hcounter(), vcounter: self.cpu.vcounter(), hdot: self.cpu.hdot(), pio: self.pio }
    }

    fn sync(&mut self) {
        self.ppu.clock_sub(self.pending as i64);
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

    fn threshold(&mut self) -> u32 {
        match &mut self.jitter {
            None => self.sync_every,
            Some(s) => {
                *s ^= *s << 13;
                *s ^= *s >> 7;
                *s ^= *s << 17;
                2 + (*s % 400) as u32 * 2
            }
        }
    }

    /// Advance the CPU by 2 clocks; returns Some(frame) at the frame event (V = vdisp).
    fn step2(&mut self) -> Option<Frame> {
        let new_line = self.cpu.tick(self.ppu.interlace());
        self.pending += 2;
        if self.pending >= self.threshold() {
            self.sync();
        }
        if new_line {
            //cpu.scanline(): synchronizePPU
            self.sync();
            if self.cpu.vcounter() == self.ppu.vdisp() {
                self.ppu.flush_lines();
                return Some(self.ppu.refresh());
            }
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

    /// advance until the CPU counter reaches (v, h)
    fn run_to(&mut self, v: u32, h: u32) {
        while !(self.cpu.vcounter() == v && self.cpu.hcounter() == h) {
            self.step2();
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

    fn cgram_write(&mut self, index: u8, colors: &[u16]) {
        self.w(0x2121, index);
        for &c in colors {
            self.w(0x2122, c as u8);
            self.w(0x2122, (c >> 8) as u8);
        }
    }

    fn oam_write(&mut self, bytes: &[u8]) {
        self.w(0x2102, 0);
        self.w(0x2103, 0);
        for &b in bytes {
            self.w(0x2104, b);
        }
    }
}

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

/// A scene: register setup performed in forced blank right after power.
type Scene = fn(&mut dyn FnMut(u32, u8), &mut Rng);

fn setup<P: Dev>(s: &mut Sys<P>, scene: Scene, vram: &[u16], cgram: &[u16], oam: &[u8]) {
    s.w(0x2100, 0x80);
    s.vram_write(0, vram);
    s.cgram_write(0, cgram);
    s.oam_write(oam);
    let mut rng = Rng(0x1234_5678_9abc_def1);
    let mut regs: Vec<(u32, u8)> = Vec::new();
    scene(&mut |a, d| regs.push((a, d)), &mut rng);
    for (a, d) in regs {
        s.w(a, d);
    }
}

fn data(seed: u64) -> (Vec<u16>, Vec<u16>, Vec<u8>) {
    let mut rng = Rng(seed);
    let vram: Vec<u16> = (0..0x8000).map(|_| rng.next() as u16).collect();
    let cgram: Vec<u16> = (0..256).map(|_| rng.next() as u16 & 0x7fff).collect();
    let mut oam: Vec<u8> = (0..544).map(|_| rng.next() as u8).collect();
    //keep the sprite count per line moderate: most sprites off-screen (y = 240)
    for i in 0..128 {
        if i % 4 != 0 {
            oam[i * 4 + 1] = 0xf0;
        }
    }
    for b in oam[512..].iter_mut() {
        *b &= 0x55; //small sprites, x < 256 mostly
    }
    (vram, cgram, oam)
}

fn render<P: Dev>(ppu: P, sync_every: u32, jitter: Option<u64>, scene: Scene, frames: usize) -> (Frame, Vec<u16>) {
    let (vram, cgram, oam) = data(0xfeed_beef_cafe_1234);
    let mut s = Sys::new(ppu, sync_every);
    s.jitter = jitter;
    setup(&mut s, scene, &vram, &cgram, &oam);
    s.w(0x2100, 0x0f);
    let mut f = Frame::default();
    for _ in 0..frames {
        f = s.run_frame();
    }
    (f, s.ppu.output().to_vec())
}

fn compare(scene: Scene, name: &str, max_diff_rows: usize) {
    let (fa, a) = render(ppu_accurate::Ppu::new(), 2, None, scene, 3);
    let (ff, b) = render(ppu::Ppu::new(), 2, None, scene, 3);
    assert_eq!(fa, ff, "{name}: frame geometry");
    let mut diff_rows = 0;
    let mut first = None;
    for y in 0..fa.height {
        let row = |o: &[u16]| o[y * fa.pitch..y * fa.pitch + fa.width].to_vec();
        let (ra, rb) = (row(&a), row(&b));
        if ra != rb {
            diff_rows += 1;
            if first.is_none() {
                let x = (0..fa.width).find(|&x| ra[x] != rb[x]).unwrap();
                let n = (0..fa.width).filter(|&x| ra[x] != rb[x]).count();
                first = Some((y, x, n, ra[x], rb[x]));
            }
        }
    }
    let nonzero = a.iter().take(fa.pitch * fa.height).filter(|&&p| p != 0).count();
    eprintln!("{name}: {diff_rows} differing rows of {}; non-black pixels {nonzero}; first diff {:?}", fa.height, first);
    assert!(nonzero > 1000, "{name}: blank image");
    assert!(diff_rows <= max_diff_rows, "{name}: {diff_rows} rows differ, first {:?}", first);
}

fn mode1(w: &mut dyn FnMut(u32, u8), _r: &mut Rng) {
    w(0x2105, 0x09); // mode 1, BG3 priority
    w(0x2107, 0x70); // BG1 map at 0x7000 (words), 32x32
    w(0x2108, 0x75); // BG2 map at 0x7400, 64x32
    w(0x2109, 0x7a); // BG3 map 0x7800, 32x64
    w(0x210b, 0x21); // BG1 chr 0x1000, BG2 chr 0x2000
    w(0x210c, 0x04); // BG3 chr 0x4000
    for (reg, v) in [(0x210d, 13u16), (0x210e, 0x1f7), (0x210f, 0x105), (0x2110, 3), (0x2111, 7), (0x2112, 250)] {
        w(reg, v as u8);
        w(reg, (v >> 8) as u8);
    }
    w(0x2101, 0x62); // obj 16x16/32x32, chr 0x4000
    w(0x212c, 0x17);
    w(0x212d, 0x00);
    w(0x2130, 0x00);
    w(0x2131, 0x00);
    w(0x2123, 0);
    w(0x2124, 0);
    w(0x2125, 0);
    w(0x212e, 0);
    w(0x212f, 0);
}

fn color_math(w: &mut dyn FnMut(u32, u8), r: &mut Rng) {
    mode1(w, r);
    w(0x212c, 0x11); // main: BG1 + OBJ
    w(0x212d, 0x06); // sub: BG2 + BG3
    w(0x2130, 0x22); // color math on sub screen, window: math in "inside"
    w(0x2131, 0x53); // add, halve, BG1+BG2+OBJ
    w(0x2132, 0x3f);
    w(0x2132, 0x48);
    w(0x2132, 0x82);
    // windows
    w(0x2126, 40);
    w(0x2127, 180);
    w(0x2128, 100);
    w(0x2129, 230);
    w(0x2123, 0x2b); // BG1: win1 enable+invert? (0x2b = one inv, one en, two en)  BG2: win1 en
    w(0x2125, 0xa2); // obj win1, col win1+win2
    w(0x212a, 0x01);
    w(0x212b, 0x04);
    w(0x212e, 0x11);
    w(0x212f, 0x02);
}

fn color_sub(w: &mut dyn FnMut(u32, u8), r: &mut Rng) {
    color_math(w, r);
    w(0x2131, 0x9f); // subtract, no halve
    w(0x2130, 0x10); // fixed color, window
}

fn mode7(w: &mut dyn FnMut(u32, u8), _r: &mut Rng) {
    w(0x2105, 0x07);
    w(0x211a, 0x00);
    for (reg, v) in [(0x211b, 0x0180u16), (0x211c, 0x0040), (0x211d, 0xffd0), (0x211e, 0x0120), (0x211f, 0x0080), (0x2120, 0x0070)] {
        w(reg, v as u8);
        w(reg, (v >> 8) as u8);
    }
    for (reg, v) in [(0x210d, 0x0030u16), (0x210e, 0x1fe0)] {
        w(reg, v as u8);
        w(reg, (v >> 8) as u8);
    }
    w(0x2101, 0x02);
    w(0x212c, 0x11);
    w(0x212d, 0x00);
    w(0x2130, 0x00);
    w(0x2131, 0x00);
}

fn mode7_repeat(w: &mut dyn FnMut(u32, u8), r: &mut Rng) {
    mode7(w, r);
    w(0x211a, 0x83); // flips + repeat mode 2 (transparent outside)
}

fn mode0(w: &mut dyn FnMut(u32, u8), r: &mut Rng) {
    mode1(w, r);
    w(0x2105, 0xf0); // mode 0, 16x16 tiles on all
    w(0x210a, 0x7c);
    w(0x212c, 0x1f);
}

fn mode3(w: &mut dyn FnMut(u32, u8), r: &mut Rng) {
    mode1(w, r);
    w(0x2105, 0x03);
    w(0x2130, 0x01); // direct color
    w(0x212c, 0x13);
}

fn mode5(w: &mut dyn FnMut(u32, u8), r: &mut Rng) {
    mode1(w, r);
    w(0x2105, 0x05);
    w(0x212c, 0x13);
    w(0x212d, 0x13);
}

#[test]
fn compare_mode1() {
    compare(mode1, "mode1", 0);
}

#[test]
fn compare_color_math_windows() {
    compare(color_math, "color math add/halve + windows", 0);
    compare(color_sub, "color math sub + windows", 0);
}

#[test]
fn compare_mode7() {
    compare(mode7, "mode7", 0);
    compare(mode7_repeat, "mode7 flip/repeat", 0);
}

#[test]
fn compare_mode0_mode3() {
    compare(mode0, "mode0 16x16", 0);
    compare(mode3, "mode3 direct color", 0);
}

#[test]
fn compare_mode5_hires_no_blur() {
    let scene: Scene = mode5;
    let mut acc = ppu_accurate::Ppu::new();
    acc.config.blur_emulation = false;
    let (fa, a) = render(acc, 2, None, scene, 3);
    let mut fast = ppu::Ppu::new();
    fast.config.blur_emulation = false;
    let (ff, b) = render(fast, 2, None, scene, 3);
    assert_eq!(fa, ff);
    assert_eq!(fa.width, 512);
    //known difference: in bsnes's accurate PPU "the first hires pixel of each scanline is
    //transparent" (screen math state is reset at H=0), so column 0 (sub screen pixel of x=0)
    //is black in hires; the fast PPU renders it. Everything else must match.
    let mut rows = 0;
    for y in 0..fa.height {
        let r = y * fa.pitch;
        if a[r + 1..r + 512] != b[r + 1..r + 512] {
            rows += 1;
        }
    }
    let col0_black = (0..fa.height).filter(|&y| a[y * fa.pitch] == 0).count();
    eprintln!("mode5: {rows} differing rows (excluding column 0); column 0 black in {col0_black} rows");
    assert_eq!(rows, 0);
}

#[test]
fn granularity_independent() {
    for scene in [mode1 as Scene, color_math, mode7, mode5] {
        let (f0, a) = render(ppu_accurate::Ppu::new(), 2, None, scene, 2);
        for (every, jit) in [(64, None), (1364, None), (100_000, None), (2, Some(0x9e3779b97f4a7c15u64))] {
            let (f1, b) = render(ppu_accurate::Ppu::new(), every, jit, scene, 2);
            assert_eq!(f0, f1);
            assert!(a == b, "output differs with sync granularity {every} {jit:?}");
        }
    }
}

/// Mid-frame raster effect: change BG1 scroll and fixed color mid-scanline/mid-frame.
/// Accurate output must be identical for any run() granularity.
#[test]
fn raster_effects_granularity() {
    let go = |every: u32, jit: Option<u64>| {
        let (vram, cgram, oam) = data(7);
        let mut s = Sys::new(ppu_accurate::Ppu::new(), every);
        s.jitter = jit;
        setup(&mut s, color_math, &vram, &cgram, &oam);
        s.w(0x2100, 0x0f);
        s.run_frame();
        for v in (20..200).step_by(7) {
            s.run_to(v, 400 + (v * 26 % 600));
            s.w(0x210d, v as u8);
            s.w(0x210d, 0);
            s.w(0x2132, 0x20 | (v as u8 & 31));
            s.w(0x2126, v as u8);
            // CGRAM write during active display goes to the latched address
            s.w(0x2121, 5);
            s.w(0x2122, v as u8);
            s.w(0x2122, 0x11);
        }
        s.run_frame();
        s.ppu.output().to_vec()
    };
    let a = go(2, None);
    for (e, j) in [(40, None), (1000, None), (1_000_000, None), (2, Some(12345))] {
        assert!(a == go(e, j), "raster output differs with granularity {e}");
    }
}

#[test]
fn register_readback() {
    let mut s = Sys::new(ppu_accurate::Ppu::new(), 2);
    s.w(0x2100, 0x80);
    // VRAM read-back (prefetch latch)
    s.vram_write(0x1234, &[0xbeef, 0xcafe]);
    s.w(0x2115, 0x80);
    s.w(0x2116, 0x34);
    s.w(0x2117, 0x12);
    assert_eq!(s.r(0x2139), 0xef);
    assert_eq!(s.r(0x213a), 0xbe);
    //prefetch: the $213a read reloads the latch from the address *before* incrementing
    assert_eq!(s.r(0x2139), 0xef);
    assert_eq!(s.r(0x213a), 0xbe);
    assert_eq!(s.r(0x2139), 0xfe);
    assert_eq!(s.r(0x213a), 0xca);
    // CGRAM read-back
    s.cgram_write(10, &[0x7abc]);
    s.w(0x2121, 10);
    assert_eq!(s.r(0x213b), 0xbc);
    assert_eq!(s.r(0x213b) & 0x7f, 0x7a);
    // OAM read-back
    s.w(0x2102, 0);
    s.w(0x2103, 0);
    for b in [1, 2, 3, 4] {
        s.w(0x2104, b);
    }
    s.w(0x2102, 0);
    s.w(0x2103, 0);
    assert_eq!([s.r(0x2138), s.r(0x2138), s.r(0x2138), s.r(0x2138)], [1, 2, 3, 4]);
    // multiplier
    s.w(0x211b, 0x34);
    s.w(0x211b, 0x12);
    s.w(0x211c, 0x00);
    s.w(0x211c, 0xfe); // -2
    let p = (0x1234i32 * -2) as u32 & 0xffffff;
    assert_eq!([s.r(0x2134), s.r(0x2135), s.r(0x2136)], [p as u8, (p >> 8) as u8, (p >> 16) as u8]);
    // STAT77 / STAT78 versions
    assert_eq!(s.r(0x213e) & 0x0f, 1);
    assert_eq!(s.r(0x213f) & 0x1f, 3);
    // open bus for write-only regs returns ppu1.mdr
    let mdr = s.r(0x2136);
    assert_eq!(s.r(0x2105), mdr);
}

#[test]
fn counter_latching() {
    let mut s = Sys::new(ppu_accurate::Ppu::new(), 2);
    s.run_frame();
    for (v, h) in [(10u32, 100u32), (100, 1300), (200, 0), (261, 1360), (0, 4)] {
        s.run_to(v, h);
        s.r(0x213f); // reset hi/lo flip-flops
        let cpu_hdot = s.cpu.hdot();
        s.r(0x2137); // SLHV
        let lo = s.r(0x213c) as u32;
        let hi = s.r(0x213c) as u32 & 1;
        let vlo = s.r(0x213d) as u32;
        let vhi = s.r(0x213d) as u32 & 1;
        assert_eq!(hi << 8 | lo, cpu_hdot, "hcounter at {v},{h}");
        assert_eq!(vhi << 8 | vlo, v, "vcounter at {v},{h}");
        assert!(s.r(0x213f) & 0x40 != 0, "counter latch flag");
        assert!(s.r(0x213f) & 0x40 == 0, "counter latch flag cleared");
    }
    // ppu counter stays in lockstep with the CPU counter
    assert_eq!(s.ppu.counter.vcounter(), s.cpu.vcounter());
    assert_eq!(s.ppu.counter.hcounter(), s.cpu.hcounter());
}

#[test]
fn performance() {
    let (vram, cgram, oam) = data(99);
    let mut s = Sys::new(ppu_accurate::Ppu::new(), 64);
    setup(&mut s, color_math, &vram, &cgram, &oam);
    s.w(0x2100, 0x0f);
    s.run_frame();
    let n = 60;
    let t = Instant::now();
    for _ in 0..n {
        s.run_frame();
    }
    let per = t.elapsed() / n;
    eprintln!("accurate PPU: {:?} per frame (incl. harness)", per);
    if !cfg!(debug_assertions) {
        assert!(per.as_millis() < 16);
    }
}

fn mode1_no_obj(w: &mut dyn FnMut(u32, u8), r: &mut Rng) {
    mode1(w, r);
    w(0x212c, 0x07);
}

fn obj_only(w: &mut dyn FnMut(u32, u8), r: &mut Rng) {
    mode1(w, r);
    w(0x212c, 0x10);
}

/// Sprites are really rendered in the compared scenes, and an OBJ-only scene matches too.
#[test]
fn sprites_present_and_match() {
    let (_, a) = render(ppu_accurate::Ppu::new(), 2, None, mode1, 2);
    let (_, b) = render(ppu_accurate::Ppu::new(), 2, None, mode1_no_obj, 2);
    let diff = a.iter().zip(b.iter()).filter(|(x, y)| x != y).count();
    eprintln!("pixels changed by sprites: {diff}");
    assert!(diff > 500);
    compare(obj_only, "obj only", 0);
}

#[test]
fn performance_coarse_sync() {
    let (vram, cgram, oam) = data(99);
    let mut s = Sys::new(ppu_accurate::Ppu::new(), 1364);
    setup(&mut s, mode1, &vram, &cgram, &oam);
    s.w(0x2100, 0x0f);
    s.run_frame();
    let n = 60;
    let t = Instant::now();
    for _ in 0..n {
        s.run_frame();
    }
    eprintln!("accurate PPU, sync once per scanline: {:?} per frame", t.elapsed() / n);
}
