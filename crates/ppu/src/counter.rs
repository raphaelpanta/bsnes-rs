//! PPUcounter: emulates the H/V latch counters of the S-PPU2.
//!
//! Port of bsnes `sfc/ppu/counter`. Both the CPU and the PPU keep their own copy
//! of these counters; they tick identically, so the two can run out of order.

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
struct Time {
    interlace: bool,
    field: bool,
    vperiod: u32,
    hperiod: u32,
    vcounter: u32,
    hcounter: u32,
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
struct Last {
    vperiod: u32,
    hperiod: u32,
}

#[derive(savestate::Serializable, Clone, Debug)]
pub struct PpuCounter {
    time: Time,
    last: Last,
    ntsc: bool,
}

impl Default for PpuCounter {
    fn default() -> Self {
        let mut c = PpuCounter { time: Time::default(), last: Last::default(), ntsc: true };
        c.reset(true);
        c
    }
}

impl PpuCounter {
    /// Advance by the smallest unit of time (2 clocks).
    /// `interlace` is the PPU's current interlace setting (sampled at V=128).
    /// Returns true when a new scanline begins (H counter wrapped to 0).
    #[inline(always)]
    pub fn tick(&mut self, interlace: bool) -> bool {
        self.time.hcounter += 2;
        if self.time.hcounter == self.hperiod() {
            self.last.hperiod = self.hperiod();
            self.time.hcounter = 0;
            self.tick_scanline(interlace);
            return true;
        }
        false
    }

    /// Advance by `clocks`. Returns true when a new scanline begins.
    #[inline(always)]
    pub fn tick_clocks(&mut self, clocks: u32, interlace: bool) -> bool {
        self.time.hcounter += clocks;
        if self.time.hcounter >= self.hperiod() {
            self.last.hperiod = self.hperiod();
            self.time.hcounter -= self.hperiod();
            self.tick_scanline(interlace);
            return true;
        }
        false
    }

    #[inline(always)]
    fn tick_scanline(&mut self, interlace: bool) {
        self.time.vcounter += 1;
        if self.time.vcounter == 128 {
            //it's not important when this is captured: it is only needed at V=240 or V=311.
            self.time.interlace = interlace;
            self.time.vperiod += (self.interlace() && !self.field()) as u32;
        }

        if self.vcounter() == self.vperiod() {
            self.last.vperiod = self.vperiod();
            //this may be off by one until V=128, hence why vperiod() is a private function.
            self.time.vperiod = if self.ntsc { 262 } else { 312 };
            self.time.vcounter = 0;
            self.time.field ^= true;
        }

        self.time.hperiod = 1364;
        //NTSC and PAL scanline rates would not match up with color clocks if every scanline were 1364 clocks.
        //to offset for this error, NTSC has one short scanline, and PAL has one long scanline.
        if self.ntsc && !self.interlace() && self.field() && self.vcounter() == 240 {
            self.time.hperiod -= 4;
        }
        if !self.ntsc && self.interlace() && self.field() && self.vcounter() == 311 {
            self.time.hperiod += 4;
        }
    }

    #[inline(always)]
    pub fn ntsc(&self) -> bool { self.ntsc }
    #[inline(always)]
    pub fn interlace(&self) -> bool { self.time.interlace }
    #[inline(always)]
    pub fn field(&self) -> bool { self.time.field }
    #[inline(always)]
    pub fn vcounter(&self) -> u32 { self.time.vcounter }
    #[inline(always)]
    pub fn hcounter(&self) -> u32 { self.time.hcounter }
    #[inline(always)]
    fn vperiod(&self) -> u32 { self.time.vperiod }
    #[inline(always)]
    pub fn hperiod(&self) -> u32 { self.time.hperiod }

    /// V counter value `offset` clocks before the current time.
    #[inline(always)]
    pub fn vcounter_at(&self, offset: u32) -> u32 {
        if offset <= self.hcounter() {
            return self.vcounter();
        }
        if self.vcounter() > 0 {
            return self.vcounter() - 1;
        }
        self.last.vperiod - 1
    }

    /// H counter value `offset` clocks before the current time.
    #[inline(always)]
    pub fn hcounter_at(&self, offset: u32) -> u32 {
        if offset <= self.hcounter() {
            return self.hcounter() - offset;
        }
        self.hcounter() + self.last.hperiod - offset
    }

    /// One PPU dot = 4 CPU clocks; dots 323 and 327 are 6 clocks long
    /// (except on the NTSC short scanline).
    #[inline(always)]
    pub fn hdot(&self) -> u32 {
        if self.hperiod() == 1360 {
            self.hcounter() >> 2
        } else {
            let h = self.hcounter();
            (h - (((h > 1292) as u32) << 1) - (((h > 1310) as u32) << 1)) >> 2
        }
    }

    pub fn reset(&mut self, ntsc: bool) {
        self.ntsc = ntsc;
        self.time = Time::default();
        self.last = Last::default();
        self.time.vperiod = if ntsc { 262 } else { 312 };
        self.last.vperiod = self.time.vperiod;
        self.time.hperiod = 1364;
        self.last.hperiod = 1364;
    }
}

impl PpuCounter {
    /// bsnes `PPUcounter::serialize`
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.bool(&mut self.time.interlace);
        s.bool(&mut self.time.field);
        s.u32(&mut self.time.vperiod);
        s.u32(&mut self.time.hperiod);
        s.u32(&mut self.time.vcounter);
        s.u32(&mut self.time.hcounter);
        s.u32(&mut self.last.vperiod);
        s.u32(&mut self.last.hperiod);
    }
}
