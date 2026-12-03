//! PPU selection: bsnes uses `ppufast` when Hacks/PPU/Fast is set (default) and the
//! cycle-based `ppu` otherwise. Both expose the same interface; this enum dispatches.

use ppu::{CpuView, Frame};

pub enum Ppu {
    Fast(Box<ppu::Ppu>),
    Accurate(Box<ppu_accurate::Ppu>),
}

macro_rules! dispatch {
    ($self:ident, $p:ident => $e:expr) => {
        match $self {
            Ppu::Fast($p) => $e,
            Ppu::Accurate($p) => $e,
        }
    };
}

/// Both PPUs serialize their own state; the System header records which one is active
/// (bsnes stores `hacks.fastPPU` and refuses states made with the other PPU).
impl savestate::Serializable for Ppu {
    fn serialize(&mut self, s: &mut savestate::Serializer) {
        dispatch!(self, p => p.serialize(s))
    }
}

impl Ppu {
    pub fn new(fast: bool) -> Ppu {
        if fast {
            Ppu::Fast(ppu::Ppu::new())
        } else {
            Ppu::Accurate(ppu_accurate::Ppu::new())
        }
    }

    pub fn is_fast(&self) -> bool {
        matches!(self, Ppu::Fast(_))
    }

    #[inline(always)]
    pub fn clock(&self) -> i64 {
        dispatch!(self, p => p.clock)
    }

    #[inline(always)]
    pub fn sub_clock(&mut self, clocks: i64) {
        dispatch!(self, p => p.clock -= clocks)
    }

    pub fn power(&mut self, reset: bool, ntsc: bool, random: &mut crate::random::Random) {
        match self {
            Ppu::Fast(p) => p.power(reset, ntsc),
            Ppu::Accurate(p) => {
                let r = std::cell::RefCell::new(random);
                p.power(reset, ntsc, &mut |d: &mut [u8]| r.borrow_mut().array(d), &mut |b: u64| r.borrow_mut().bias(b))
            }
        }
    }

    #[inline]
    pub fn read_io(&mut self, addr: u32, data: u8, cpu: &CpuView) -> u8 {
        dispatch!(self, p => p.read_io(addr, data, cpu))
    }
    #[inline]
    pub fn write_io(&mut self, addr: u32, data: u8, cpu: &CpuView) {
        dispatch!(self, p => p.write_io(addr, data, cpu))
    }
    #[inline]
    pub fn run(&mut self) {
        dispatch!(self, p => p.run())
    }
    pub fn latch_counters(&mut self, cpu: &CpuView) {
        dispatch!(self, p => p.latch_counters(cpu))
    }
    pub fn latch_counters_at(&mut self, h: u32, v: u32) {
        dispatch!(self, p => p.latch_counters_at(h, v))
    }
    #[inline(always)]
    pub fn vdisp(&self) -> u32 {
        dispatch!(self, p => p.vdisp())
    }
    #[inline(always)]
    pub fn interlace(&self) -> bool {
        dispatch!(self, p => p.interlace())
    }
    pub fn overscan(&self) -> bool {
        dispatch!(self, p => p.overscan())
    }
    pub fn hires(&self) -> bool {
        dispatch!(self, p => p.hires())
    }
    pub fn flush_lines(&mut self) {
        dispatch!(self, p => p.flush_lines())
    }
    pub fn hold_output(&mut self) {
        dispatch!(self, p => p.hold_output())
    }
    pub fn release_hold(&mut self) {
        dispatch!(self, p => p.release_hold())
    }
    pub fn take_held(&mut self) -> Option<Vec<u16>> {
        dispatch!(self, p => p.take_held())
    }
    pub fn clear_held(&mut self) {
        dispatch!(self, p => p.clear_held())
    }
    pub fn refresh(&mut self) -> Frame {
        dispatch!(self, p => p.refresh())
    }
    pub fn output(&self) -> &[u16] {
        dispatch!(self, p => p.output())
    }
    pub fn output_mut(&mut self) -> &mut [u16] {
        dispatch!(self, p => p.output_mut())
    }
    /// bsnes `system.frameCounter == 0 && !system.runAhead` (only the fast PPU skips work).
    pub fn set_render(&mut self, render: bool) {
        if let Ppu::Fast(p) = self {
            p.render = render;
        }
    }

    /// Apply the fast PPU options (bsnes Hacks/PPU/*); the accurate PPU ignores them.
    pub fn set_fast_config(&mut self, config: &ppu::PpuConfig) {
        if let Ppu::Fast(p) = self {
            let blur = p.config.blur_emulation;
            p.config = config.clone();
            p.config.blur_emulation = blur;
        }
    }

    /// bsnes Video/BlurEmulation
    pub fn set_blur_emulation(&mut self, on: bool) {
        dispatch!(self, p => p.config.blur_emulation = on)
    }
}
