//! SuperFX coprocessor glue — port of bsnes `sfc/coprocessor/superfx/*`
//! (superfx.cpp, bus.cpp, core.cpp, memory.cpp, io.cpp, timing.cpp).

use crate::gsu::{Gsu, GsuState, PixelCache, Registers};

/// Everything outside the chip that the SuperFX touches.
/// Host methods must never call back into the chip.
pub trait SuperFxHost {
    /// bsnes `cpu.irq(line)`: drive the S-CPU IRQ line from the GSU.
    fn set_cpu_irq(&mut self, line: bool);
}

/// The SuperFX chip (GSU-1/GSU-2/MARIO CHIP 1).
#[derive(savestate::Serializable, Debug, Clone)]
pub struct SuperFx {
    /// bsnes Thread::clock (negative = chip is behind the S-CPU).
    pub clock: i64,
    /// Game pak ROM (filled by the host before `power()`).
    #[savestate(skip)]
    pub rom: Vec<u8>,
    /// Game pak RAM (filled by the host before `power()`, battery backed).
    pub ram: Vec<u8>,
    /// GSU core state (registers, instruction cache, pixel caches).
    pub gsu: GsuState,

    /// bsnes `SuperFX::Frequency` (oscillator / CPU frequency).
    #[savestate(skip)]
    base_frequency: u32,
    /// bsnes Thread::frequency = Frequency * overclock.
    #[savestate(skip)]
    thread_frequency: u32,
    /// bsnes `cpu.frequency`.
    #[savestate(skip)]
    cpu_frequency: u32,
    #[savestate(skip)]
    rom_mask: u32,
    #[savestate(skip)]
    ram_mask: u32,
    /// bsnes switches to the S-CPU inside `step()` as soon as the GSU is ahead of it, in the
    /// middle of a `main()`; see [`Yield`].
    pub yld: Yield,
    /// Set while the system emulates bsnes's synchronizing save scheduler, which enters this
    /// thread itself (`sync_main`): `run()` (the register handlers' catch-up) does nothing.
    #[savestate(skip)]
    pub sync_hold: bool,
}

/// A `main()` interrupted where bsnes's `step()` → `synchronizeCPU()` switches to the S-CPU.
///
/// This port's GSU code runs a `main()` to completion, so near the end of a time slice it is
/// recorded: at the step that leaves the GSU ahead of the S-CPU, the state the S-CPU will see
/// is kept and the rest of `main()` runs as a "ghost" (no effects). The next `run()` restores
/// the state from the start of that `main()`, replays it (logged bus reads, no clock or side
/// effects) up to the interruption, applies the S-CPU's register writes made in between, and
/// continues live.
#[derive(savestate::Serializable, Debug, Clone, Default)]
pub struct Yield {
    mode: u8,
    /// steps done in the recorded main (when stopped: up to and including the interrupting one)
    steps: u32,
    /// GSU bus reads of the recorded main
    log: Vec<u8>,
    pos: u32,
    replayed: u32,
    /// state at the start of the recorded main (the 512-byte instruction cache is covered by
    /// `lines`, the cache lines refilled since)
    regs: Registers,
    valid: [bool; 32],
    pixelcache: [PixelCache; 2],
    lines: Vec<(u16, [u8; 16])>,
    /// visible state at the interruption
    stop_regs: Registers,
    stop_pixelcache: [PixelCache; 2],
    stop_valid: [bool; 32],
    /// S-CPU register accesses made while stopped: (step, kind, address, data)
    queued: Vec<(u32, u8, u32, u8)>,
    /// finishing a stopped main unconditionally (save states)
    force: bool,
    /// record the next main whatever the clocks (`sync_main`)
    record_any: bool,
}

const Y_NORMAL: u8 = 0;
const Y_RECORD: u8 = 1;
const Y_GHOST: u8 = 2;
const Y_STOPPED: u8 = 3;
const Y_REPLAY: u8 = 4;
/// A main() starting this many GSU clocks or fewer behind the S-CPU is recorded.
const RECORD_WINDOW: i64 = 160;

impl Default for SuperFx {
    fn default() -> Self {
        Self::new()
    }
}

/// CPUROM vector table returned while the GSU owns the ROM bus.
const CPUROM_VECTOR: [u8; 16] = [
    0x00, 0x01, 0x00, 0x01, 0x04, 0x01, 0x00, 0x01, //
    0x00, 0x01, 0x08, 0x01, 0x00, 0x01, 0x0c, 0x01,
];

impl SuperFx {
    pub fn new() -> Self {
        SuperFx {
            clock: 0,
            rom: Vec::new(),
            ram: Vec::new(),
            gsu: GsuState::default(),
            base_frequency: 21_440_000,
            thread_frequency: 21_440_000,
            cpu_frequency: 0,
            rom_mask: 0,
            ram_mask: 0,
            yld: Yield::default(),
            sync_hold: false,
        }
    }

    /// bsnes `superfx.Frequency` (oscillator frequency for GSU-1/2, CPU
    /// frequency for MARIO CHIP 1). Must be set before `power()`.
    pub fn set_frequency(&mut self, hz: u32) {
        self.base_frequency = hz;
        self.thread_frequency = hz;
    }

    /// Thread frequency (bsnes `superfx.frequency`), i.e. Frequency * overclock.
    /// The host subtracts `cpu_clocks * frequency()` from `clock`.
    pub fn frequency(&self) -> u32 {
        self.thread_frequency
    }

    /// `SuperFX::power()`. `cpu_frequency` is bsnes `cpu.frequency` (system
    /// CPU frequency); `overclock_percent` is
    /// `configuration.hacks.superfx.overclock` (default 100).
    pub fn power(&mut self, cpu_frequency: u32, overclock_percent: u32) {
        let overclock = (overclock_percent as f64 / 100.0).min(8.0).max(1.0);

        self.gsu.power();
        self.yld = Yield::default();
        // create(SuperFX::Enter, Frequency * overclock)
        self.thread_frequency = (self.base_frequency as f64 * overclock) as u32;
        self.clock = 0;
        self.cpu_frequency = cpu_frequency;

        self.rom_mask = (self.rom.len() as u32).wrapping_sub(1);
        self.ram_mask = (self.ram.len() as u32).wrapping_sub(1);

        self.gsu.cache.buffer = [0; 512];
        self.gsu.cache.valid = [false; 32];
        for pc in self.gsu.pixelcache.iter_mut() {
            pc.offset = !0;
            pc.bitpend = 0x00;
        }

        let regs = &mut self.gsu.regs;
        regs.romcl = 0;
        regs.romdr = 0;
        regs.ramcl = 0;
        regs.ramar = 0;
        regs.ramdr = 0;
    }

    /// Run the GSU until it catches up with the S-CPU (`clock >= 0`).
    pub fn run<H: SuperFxHost>(&mut self, host: &mut H) {
        if self.cpu_frequency == 0 || self.sync_hold {
            return; // not powered / entered by the synchronizing scheduler only
        }
        while self.clock < 0 {
            self.main_yielding(host);
        }
    }

    /// One `main()` that may stop where bsnes's would switch to the S-CPU (see [`Yield`]).
    fn main_yielding<H: SuperFxHost>(&mut self, host: &mut H) {
        let y = &mut self.yld;
        if y.mode == Y_STOPPED {
            //restore the start of the main and replay it
            self.gsu.regs = y.regs.clone();
            self.gsu.cache.valid = y.valid;
            self.gsu.pixelcache = y.pixelcache;
            for (offset, line) in y.lines.drain(..).rev() {
                self.gsu.cache.buffer[offset as usize..offset as usize + 16].copy_from_slice(&line);
            }
            y.mode = Y_REPLAY;
            y.pos = 0;
            y.replayed = 0;
        } else if y.record_any || self.clock + RECORD_WINDOW * self.cpu_frequency as i64 >= 0 {
            y.mode = Y_RECORD;
            y.steps = 0;
            y.log.clear();
            y.lines.clear();
            y.queued.clear();
            y.regs = self.gsu.regs.clone();
            y.valid = self.gsu.cache.valid;
            y.pixelcache = self.gsu.pixelcache;
        } else {
            y.mode = Y_NORMAL;
        }
        SuperFxCore { fx: self, host }.main();
        let y = &mut self.yld;
        if y.mode == Y_GHOST {
            self.gsu.regs = y.stop_regs.clone();
            self.gsu.pixelcache = y.stop_pixelcache;
            self.gsu.cache.valid = y.stop_valid;
            y.mode = Y_STOPPED;
        } else {
            y.mode = Y_NORMAL;
        }
    }

    /// bsnes's SuperFX thread entered while the scheduler is synchronizing: a stopped `main()`
    /// goes on, or (`at_top`: the thread waits at the top of its loop) a new one runs; true if
    /// it stops again where bsnes resumes the S-CPU, false if it reaches the top of its loop.
    /// A thread that yielded after the last step of its main (neither) leaves at once.
    pub fn sync_main<H: SuperFxHost>(&mut self, host: &mut H, at_top: bool) -> bool {
        if self.cpu_frequency == 0 {
            return false;
        }
        if self.yld.mode == Y_STOPPED || at_top {
            //record it even when far behind: it can't stop without getting ahead anyway
            self.yld.record_any = true;
            self.main_yielding(host);
            self.yld.record_any = false;
        }
        self.yld.mode == Y_STOPPED
    }

    /// Is a `main()` stopped where bsnes would have switched to the S-CPU?
    pub fn stopped_in_main(&self) -> bool {
        self.yld.mode == Y_STOPPED
    }

    /// bsnes `runToSave`'s `synchronize(superfx)`: resume a stopped `main()`, whatever the
    /// clocks; returns true if it stopped again (the GSU got ahead of the S-CPU, whose thread
    /// bsnes then resumes).
    pub fn resume_main<H: SuperFxHost>(&mut self, host: &mut H) -> bool {
        if self.yld.mode == Y_STOPPED {
            self.main_yielding(host);
        }
        self.yld.mode == Y_STOPPED
    }

    /// Records an S-CPU register access made while a main is stopped, for its replay.
    fn queue(&mut self, kind: u8, address: u32, data: u8) {
        if self.yld.mode == Y_STOPPED {
            let step = self.yld.steps;
            self.yld.queued.push((step, kind, address, data));
        }
    }

    /// Re-applies the S-CPU accesses made at this point of the replayed main.
    fn apply_queued<H: SuperFxHost>(&mut self, host: &mut H) {
        if self.yld.queued.is_empty() {
            return;
        }
        let step = self.yld.replayed;
        let ops: Vec<_> = self.yld.queued.iter().filter(|q| q.0 == step).copied().collect();
        for (_, kind, address, data) in ops {
            match kind {
                0 => self.write_io_inner(host, address, data),
                _ => self.gsu.regs.sfr.set_irq(false), //$3031 read
            }
        }
    }

    /// True while the GSU is running (SFR.G).
    pub fn running(&self) -> bool {
        self.gsu.regs.sfr.g()
    }

    // ----- memory helpers (ReadableMemory / WritableMemory semantics) -----

    #[inline]
    fn rom_at(&self, index: u32) -> u8 {
        let len = self.rom.len();
        if len == 0 {
            return 0x00;
        }
        let i = index as usize;
        self.rom[if i < len { i } else { i % len }]
    }

    #[inline]
    fn ram_at(&self, index: u32) -> u8 {
        let len = self.ram.len();
        if len == 0 {
            return 0x00;
        }
        let i = index as usize;
        self.ram[if i < len { i } else { i % len }]
    }

    #[inline]
    fn ram_set(&mut self, index: u32, data: u8) {
        let len = self.ram.len();
        if len == 0 {
            return;
        }
        let i = index as usize;
        let i = if i < len { i } else { i % len };
        self.ram[i] = data;
    }

    // ----- memory.cpp (cache) -----

    /// `SuperFX::flushCache()`.
    pub fn flush_cache(&mut self) {
        self.gsu.cache.valid = [false; 32];
    }

    fn read_cache(&self, addr: u16) -> u8 {
        let addr = (addr.wrapping_add(self.gsu.regs.cbr) & 511) as usize;
        self.gsu.cache.buffer[addr]
    }

    fn write_cache(&mut self, addr: u16, data: u8) {
        let addr = (addr.wrapping_add(self.gsu.regs.cbr) & 511) as usize;
        self.gsu.cache.buffer[addr] = data;
        if addr & 15 == 15 {
            self.gsu.cache.valid[addr >> 4] = true;
        }
    }

    // ----- timing.cpp -----

    fn update_rom_buffer(&mut self) {
        let regs = &mut self.gsu.regs;
        regs.sfr.set_r(true);
        regs.romcl = if regs.clsr { 5 } else { 6 };
    }

    // ----- io.cpp -----

    /// `SuperFX::readIO` ($3000-$34ff region; `address` is the bus offset).
    pub fn read_io<H: SuperFxHost>(&mut self, host: &mut H, address: u32, _data: u8) -> u8 {
        self.run(host); // cpu.synchronizeCoprocessors()
        let addr = 0x3000 | (address & 0x3ff);

        if (0x3100..=0x32ff).contains(&addr) {
            return self.read_cache((addr - 0x3100) as u16);
        }

        let regs = &mut self.gsu.regs;
        if (0x3000..=0x301f).contains(&addr) {
            return (regs.r[((addr >> 1) & 15) as usize].get() >> ((addr & 1) << 3)) as u8;
        }

        match addr {
            0x3030 => regs.sfr.value() as u8,
            0x3031 => {
                let r = (regs.sfr.value() >> 8) as u8;
                regs.sfr.set_irq(false);
                host.set_cpu_irq(false);
                self.queue(1, addr, 0);
                r
            }
            0x3034 => regs.pbr,
            0x3036 => regs.rombr,
            0x303b => regs.vcr,
            0x303c => regs.rambr as u8,
            0x303e => regs.cbr as u8,
            0x303f => (regs.cbr >> 8) as u8,
            _ => 0x00,
        }
    }

    /// `SuperFX::writeIO`.
    pub fn write_io<H: SuperFxHost>(&mut self, host: &mut H, address: u32, data: u8) {
        self.run(host); // cpu.synchronizeCoprocessors()
        self.queue(0, address, data);
        self.write_io_inner(host, address, data);
    }

    fn write_io_inner<H: SuperFxHost>(&mut self, _host: &mut H, address: u32, data: u8) {
        let addr = 0x3000 | (address & 0x3ff);

        if (0x3100..=0x32ff).contains(&addr) {
            return self.write_cache((addr - 0x3100) as u16, data);
        }

        if (0x3000..=0x301f).contains(&addr) {
            let n = ((addr >> 1) & 15) as usize;
            let regs = &mut self.gsu.regs;
            let cur = regs.r[n].get();
            if addr & 1 == 0 {
                regs.r[n].set((cur & 0xff00) | data as u32);
            } else {
                regs.r[n].set((data as u32) << 8 | (cur & 0xff));
            }
            if n == 14 {
                self.update_rom_buffer();
            }
            if addr == 0x301f {
                self.gsu.regs.sfr.set_g(true);
            }
            return;
        }

        match addr {
            0x3030 => {
                let regs = &mut self.gsu.regs;
                let g = regs.sfr.g();
                let v = (regs.sfr.value() & 0xff00) | data as u32;
                regs.sfr.assign(v);
                if g && !regs.sfr.g() {
                    regs.cbr = 0x0000;
                    self.flush_cache();
                }
            }
            0x3031 => {
                let regs = &mut self.gsu.regs;
                let v = (data as u32) << 8 | (regs.sfr.value() & 0x00ff);
                regs.sfr.assign(v);
            }
            0x3033 => self.gsu.regs.bramr = data & 0x01 != 0,
            0x3034 => {
                self.gsu.regs.pbr = data & 0x7f;
                self.flush_cache();
            }
            0x3037 => self.gsu.regs.cfgr.assign(data as u32),
            0x3038 => self.gsu.regs.scbr = data,
            0x3039 => self.gsu.regs.clsr = data & 0x01 != 0,
            0x303a => self.gsu.regs.scmr.assign(data as u32),
            _ => {}
        }
    }

    // ----- bus.cpp (S-CPU access to game pak ROM/RAM) -----

    /// `SuperFX::CPUROM::read`. `address` is the bus target offset into ROM.
    pub fn cpurom_read<H: SuperFxHost>(&mut self, _host: &mut H, address: u32, _data: u8) -> u8 {
        let regs = &self.gsu.regs;
        if regs.sfr.g() && regs.scmr.ron {
            return CPUROM_VECTOR[(address & 15) as usize];
        }
        self.rom_at(address)
    }

    /// `SuperFX::CPUROM::write` → `ReadableMemory::write`, which only writes
    /// when `Memory::GlobalWriteEnable` is set (cheat/debugger only). No-op.
    pub fn cpurom_write<H: SuperFxHost>(&mut self, _host: &mut H, _address: u32, _data: u8) {}

    /// `SuperFX::CPURAM::read`. `address` is the bus target offset into RAM.
    pub fn cpuram_read<H: SuperFxHost>(&mut self, _host: &mut H, address: u32, data: u8) -> u8 {
        let regs = &self.gsu.regs;
        if regs.sfr.g() && regs.scmr.ran {
            return data;
        }
        self.ram_at(address)
    }

    /// `SuperFX::CPURAM::write`.
    pub fn cpuram_write<H: SuperFxHost>(&mut self, _host: &mut H, address: u32, data: u8) {
        self.ram_set(address, data);
    }
}

/// Execution context: the chip plus a borrow of the host. Implements the
/// [`Gsu`] trait (bsnes `SuperFX : Processor::GSU`).
pub struct SuperFxCore<'a, H: SuperFxHost> {
    pub fx: &'a mut SuperFx,
    pub host: &'a mut H,
}

impl<'a, H: SuperFxHost> SuperFxCore<'a, H> {
    /// `SuperFX::main()`.
    pub fn main(&mut self) {
        if !self.fx.gsu.regs.sfr.g() {
            return self.step(6);
        }

        let opcode = self.peekpipe();
        self.instruction(opcode);

        let regs = &mut self.fx.gsu.regs;
        if regs.r[14].modified {
            regs.r[14].modified = false;
            self.fx.update_rom_buffer();
        }

        let regs = &mut self.fx.gsu.regs;
        if regs.r[15].modified {
            regs.r[15].modified = false;
        } else {
            let v = regs.r[15].get() + 1;
            regs.r[15].set(v);
        }
    }

    /// Stall while the S-CPU owns the ROM (RON=0) or RAM (RAN=0) bus: bsnes loops
    /// `step(6); synchronizeCPU(); if(synchronizing()) break;` until the S-CPU hands the bus
    /// back. A recorded main stops in the loop like bsnes's (see [`Yield`]); an unrecorded one
    /// (it started far behind the S-CPU) stalls until it has caught up and then makes the
    /// access.
    #[inline]
    fn wait(&mut self, ram: bool) {
        loop {
            let scmr = self.fx.gsu.regs.scmr;
            let owned = if ram { scmr.ran } else { scmr.ron };
            if owned {
                break;
            }
            self.step(6);
            //synchronizeCPU() inside step(); if(synchronizing()) break;
            let y = &self.fx.yld;
            if y.mode == Y_GHOST || (y.force && y.mode != Y_REPLAY) {
                break;
            }
            //an unrecorded main can't stop here: the access is made at the end of the slice
            if y.mode == Y_NORMAL && self.fx.clock >= 0 {
                break;
            }
        }
    }

    /// `SuperFX::readOpcode`.
    fn read_opcode(&mut self, addr: u16) -> u8 {
        let regs = &self.fx.gsu.regs;
        let offset = addr.wrapping_sub(regs.cbr);
        let clsr = regs.clsr;
        if offset < 512 {
            if self.fx.yld.mode == Y_GHOST {
                return 0;
            }
            if !self.fx.gsu.cache.valid[(offset >> 4) as usize] {
                let mut dp = (offset & 0xfff0) as usize;
                if matches!(self.fx.yld.mode, Y_RECORD | Y_REPLAY) {
                    let mut line = [0u8; 16];
                    line.copy_from_slice(&self.fx.gsu.cache.buffer[dp..dp + 16]);
                    self.fx.yld.lines.push((dp as u16, line));
                }
                let regs = &self.fx.gsu.regs;
                let mut sp = ((regs.pbr as u32) << 16) + ((regs.cbr as u32 + dp as u32) & 0xfff0);
                for _ in 0..16 {
                    let c = if self.fx.gsu.regs.clsr { 5 } else { 6 };
                    self.step(c);
                    let v = self.read(sp, 0);
                    if self.fx.yld.mode == Y_GHOST {
                        return 0;
                    }
                    self.fx.gsu.cache.buffer[dp] = v;
                    dp += 1;
                    sp = sp.wrapping_add(1);
                }
                self.fx.gsu.cache.valid[(offset >> 4) as usize] = true;
            } else {
                self.step(if clsr { 1 } else { 2 });
            }
            return self.fx.gsu.cache.buffer[offset as usize];
        }

        let pbr = self.fx.gsu.regs.pbr;
        if pbr <= 0x5f {
            //$00-5f:0000-ffff ROM
            self.sync_rom_buffer();
        } else {
            //$60-7f:0000-ffff RAM
            self.sync_ram_buffer();
        }
        let c = if self.fx.gsu.regs.clsr { 5 } else { 6 };
        self.step(c);
        let pbr = self.fx.gsu.regs.pbr as u32;
        self.read(pbr << 16 | addr as u32, 0)
    }

    /// `SuperFX::peekpipe`.
    fn peekpipe(&mut self) -> u8 {
        let result = self.fx.gsu.regs.pipeline;
        let pc = self.fx.gsu.regs.r[15].data;
        let v = self.read_opcode(pc);
        let regs = &mut self.fx.gsu.regs;
        regs.pipeline = v;
        regs.r[15].modified = false;
        result
    }

    /// `SuperFX::flushPixelCache`.
    fn flush_pixel_cache(&mut self, index: usize) {
        let cache = self.fx.gsu.pixelcache[index];
        if cache.bitpend == 0x00 {
            return;
        }

        let x = (cache.offset << 3) as u8;
        let y = (cache.offset >> 5) as u8;

        let regs = &self.fx.gsu.regs;
        let addr = tile_address(regs.por.obj, regs.scmr.ht, regs.scmr.md, regs.scbr, x, y);
        let bpp = bpp(regs.scmr.md);

        for n in 0..bpp {
            let byte = ((n >> 1) << 4) + (n & 1); // = [n]{ 0, 1, 16, 17, 32, 33, 48, 49 };
            let mut data: u8 = 0x00;
            for x in 0..8 {
                data |= ((cache.data[x] >> n) & 1) << x;
            }
            if cache.bitpend != 0xff {
                let c = if self.fx.gsu.regs.clsr { 5 } else { 6 };
                self.step(c);
                data &= cache.bitpend;
                data |= self.read(addr + byte, 0) & !cache.bitpend;
            }
            let c = if self.fx.gsu.regs.clsr { 5 } else { 6 };
            self.step(c);
            self.write(addr + byte, data);
        }

        self.fx.gsu.pixelcache[index].bitpend = 0x00;
    }
}

#[inline]
fn bpp(md: u32) -> u32 {
    2 << (md - (md >> 1)) // = [regs.scmr.md]{ 2, 4, 4, 8 };
}

#[inline]
fn tile_address(obj: bool, ht: u32, md: u32, scbr: u8, x: u8, y: u8) -> u32 {
    let (x, y) = (x as u32, y as u32);
    //character number
    let cn = match if obj { 3 } else { ht } {
        0 => ((x & 0xf8) << 1) + ((y & 0xf8) >> 3),
        1 => ((x & 0xf8) << 1) + ((x & 0xf8) >> 1) + ((y & 0xf8) >> 3),
        2 => ((x & 0xf8) << 1) + (x & 0xf8) + ((y & 0xf8) >> 3),
        _ => ((y & 0x80) << 2) + ((x & 0x80) << 1) + ((y & 0x78) << 1) + ((x & 0x78) >> 3),
    };
    0x700000 + cn * (bpp(md) << 3) + ((scbr as u32) << 10) + ((y & 0x07) * 2)
}

impl<'a, H: SuperFxHost> Gsu for SuperFxCore<'a, H> {
    #[inline]
    fn state(&mut self) -> &mut GsuState {
        &mut self.fx.gsu
    }

    /// `SuperFX::step` (timing.cpp).
    fn step(&mut self, clocks: u32) {
        if self.fx.yld.mode == Y_GHOST {
            return;
        }
        let regs = &mut self.fx.gsu.regs;
        if regs.romcl != 0 {
            regs.romcl -= clocks.min(regs.romcl);
            if regs.romcl == 0 {
                regs.sfr.set_r(false);
                let addr = ((regs.rombr as u32) << 16) + regs.r[14].get();
                let v = self.read(addr, 0);
                self.fx.gsu.regs.romdr = v;
            }
        }

        let regs = &mut self.fx.gsu.regs;
        if regs.ramcl != 0 {
            regs.ramcl -= clocks.min(regs.ramcl);
            if regs.ramcl == 0 {
                let addr = 0x700000 + ((regs.rambr as u32) << 16) + regs.ramar as u32;
                let data = regs.ramdr;
                self.write(addr, data);
            }
        }

        let y = &mut self.fx.yld;
        if y.mode == Y_REPLAY && y.replayed < y.steps {
            //a step made before the interruption: its clocks are already counted
            y.replayed += 1;
            self.fx.apply_queued(self.host);
            if self.fx.yld.replayed == self.fx.yld.steps {
                //past the interruption: live again (and recording)
                self.fx.yld.mode = Y_RECORD;
            }
            return;
        }

        self.fx.clock += clocks as i64 * self.fx.cpu_frequency as i64;
        //synchronizeCPU()
        let y = &mut self.fx.yld;
        if y.mode == Y_RECORD {
            y.steps += 1;
            if self.fx.clock >= 0 && !y.force {
                y.stop_regs = self.fx.gsu.regs.clone();
                y.stop_pixelcache = self.fx.gsu.pixelcache;
                y.stop_valid = self.fx.gsu.cache.valid;
                y.mode = Y_GHOST;
            }
        }
    }

    /// `SuperFX::stop` (core.cpp).
    fn stop(&mut self) {
        if matches!(self.fx.yld.mode, Y_NORMAL | Y_RECORD) {
            self.host.set_cpu_irq(true);
        }
    }

    /// `SuperFX::color`.
    fn color(&mut self, source: u8) -> u8 {
        let regs = &self.fx.gsu.regs;
        if regs.por.highnibble {
            return (regs.colr & 0xf0) | (source >> 4);
        }
        if regs.por.freezehigh {
            return (regs.colr & 0xf0) | (source & 0x0f);
        }
        source
    }

    /// `SuperFX::plot`.
    fn plot(&mut self, x: u8, y: u8) {
        let regs = &self.fx.gsu.regs;
        if !regs.por.transparent {
            if regs.scmr.md == 3 {
                if regs.por.freezehigh {
                    if regs.colr & 0x0f == 0 {
                        return;
                    }
                } else if regs.colr == 0 {
                    return;
                }
            } else if regs.colr & 0x0f == 0 {
                return;
            }
        }

        let mut color = regs.colr;
        if regs.por.dither && regs.scmr.md != 3 {
            if (x ^ y) & 1 != 0 {
                color >>= 4;
            }
            color &= 0x0f;
        }

        let offset: u16 = ((y as u16) << 5) + ((x >> 3) as u16);
        if offset != self.fx.gsu.pixelcache[0].offset {
            self.flush_pixel_cache(1);
            let pc = &mut self.fx.gsu.pixelcache;
            pc[1] = pc[0];
            pc[0].bitpend = 0x00;
            pc[0].offset = offset;
        }

        let x = ((x & 7) ^ 7) as usize;
        let pc = &mut self.fx.gsu.pixelcache;
        pc[0].data[x] = color;
        pc[0].bitpend |= 1 << x;
        if pc[0].bitpend == 0xff {
            self.flush_pixel_cache(1);
            let pc = &mut self.fx.gsu.pixelcache;
            pc[1] = pc[0];
            pc[0].bitpend = 0x00;
        }
    }

    /// `SuperFX::rpix`.
    fn rpix(&mut self, x: u8, y: u8) -> u8 {
        self.flush_pixel_cache(1);
        self.flush_pixel_cache(0);

        let regs = &self.fx.gsu.regs;
        let addr = tile_address(regs.por.obj, regs.scmr.ht, regs.scmr.md, regs.scbr, x, y);
        let bpp = bpp(regs.scmr.md);
        let mut data: u8 = 0x00;
        let x = (x & 7) ^ 7;

        for n in 0..bpp {
            let byte = ((n >> 1) << 4) + (n & 1); // = [n]{ 0, 1, 16, 17, 32, 33, 48, 49 };
            let c = if self.fx.gsu.regs.clsr { 5 } else { 6 };
            self.step(c);
            data |= ((self.read(addr + byte, 0) >> x) & 1) << n;
        }

        data
    }

    /// `SuperFX::pipe`.
    fn pipe(&mut self) -> u8 {
        let result = self.fx.gsu.regs.pipeline;
        let regs = &mut self.fx.gsu.regs;
        let pc = regs.r[15].get() + 1;
        let pc = regs.r[15].set(pc);
        let v = self.read_opcode(pc);
        let regs = &mut self.fx.gsu.regs;
        regs.pipeline = v;
        regs.r[15].modified = false;
        result
    }

    fn sync_rom_buffer(&mut self) {
        let cl = self.fx.gsu.regs.romcl;
        if cl != 0 {
            self.step(cl);
        }
    }

    fn read_rom_buffer(&mut self) -> u8 {
        self.sync_rom_buffer();
        self.fx.gsu.regs.romdr
    }

    fn sync_ram_buffer(&mut self) {
        let cl = self.fx.gsu.regs.ramcl;
        if cl != 0 {
            self.step(cl);
        }
    }

    fn read_ram_buffer(&mut self, addr: u16) -> u8 {
        self.sync_ram_buffer();
        let rambr = self.fx.gsu.regs.rambr as u32;
        self.read(0x700000 + (rambr << 16) + addr as u32, 0)
    }

    fn write_ram_buffer(&mut self, addr: u16, data: u8) {
        self.sync_ram_buffer();
        let regs = &mut self.fx.gsu.regs;
        regs.ramcl = if regs.clsr { 5 } else { 6 };
        regs.ramar = addr;
        regs.ramdr = data;
    }

    fn flush_cache(&mut self) {
        self.fx.flush_cache();
    }

    /// `SuperFX::read` (memory.cpp): GSU-side bus.
    fn read(&mut self, addr: u32, data: u8) -> u8 {
        if self.fx.yld.mode == Y_GHOST {
            return 0;
        }
        let v = self.read_bus(addr, data);
        if self.fx.yld.mode == Y_RECORD {
            self.fx.yld.log.push(v);
        }
        v
    }

    /// `SuperFX::write` (memory.cpp).
    fn write(&mut self, addr: u32, data: u8) {
        if self.fx.yld.mode == Y_GHOST {
            return;
        }
        if addr & 0xe00000 == 0x600000 {
            //$60-7f:0000-ffff
            self.wait(true);
            //a replayed write was already made; none after the interruption
            if matches!(self.fx.yld.mode, Y_GHOST | Y_REPLAY) {
                return;
            }
            let a = addr & self.fx.ram_mask;
            self.fx.ram_set(a, data);
        }
    }
}

impl<'a, H: SuperFxHost> SuperFxCore<'a, H> {
    /// `SuperFX::read` (memory.cpp): GSU-side bus. A replayed read returns the logged value.
    fn read_bus(&mut self, addr: u32, data: u8) -> u8 {
        let source = if addr & 0xc00000 == 0x000000 {
            //$00-3f:0000-7fff,:8000-ffff
            self.wait(false);
            Some((false, (((addr & 0x3f0000) >> 1) | (addr & 0x7fff)) & self.fx.rom_mask))
        } else if addr & 0xe00000 == 0x400000 {
            //$40-5f:0000-ffff
            self.wait(false);
            Some((false, addr & self.fx.rom_mask))
        } else if addr & 0xe00000 == 0x600000 {
            //$60-7f:0000-ffff
            self.wait(true);
            Some((true, addr & self.fx.ram_mask))
        } else {
            None
        };
        match self.fx.yld.mode {
            Y_GHOST => 0,
            Y_REPLAY => {
                let y = &mut self.fx.yld;
                let v = y.log[y.pos as usize];
                y.pos += 1;
                v
            }
            _ => match source {
                Some((false, a)) => self.fx.rom_at(a),
                Some((true, a)) => self.fx.ram_at(a),
                None => data,
            },
        }
    }
}

impl SuperFx {
    /// bsnes `SuperFX::serialize` (GSU registers and caches, Thread, RAM) in bsnes's layout.
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        //GSU::serialize
        let g = &mut self.gsu;
        let r = &mut g.regs;
        s.u8(&mut r.pipeline);
        s.u16(&mut r.ramaddr);
        for reg in r.r.iter_mut() {
            s.u16(&mut reg.data);
            s.bool(&mut reg.modified);
        }
        s.u16(&mut r.sfr.data);
        s.u8(&mut r.pbr);
        s.u8(&mut r.rombr);
        s.bool(&mut r.rambr);
        s.u16(&mut r.cbr);
        s.u8(&mut r.scbr);
        s.u32(&mut r.scmr.ht);
        s.bool(&mut r.scmr.ron);
        s.bool(&mut r.scmr.ran);
        s.u32(&mut r.scmr.md);
        s.u8(&mut r.colr);
        let p = &mut r.por;
        for b in [&mut p.obj, &mut p.freezehigh, &mut p.highnibble, &mut p.dither, &mut p.transparent] {
            s.bool(b);
        }
        s.bool(&mut r.bramr);
        s.u8(&mut r.vcr);
        s.bool(&mut r.cfgr.irq);
        s.bool(&mut r.cfgr.ms0);
        s.bool(&mut r.clsr);
        s.u32(&mut r.romcl);
        s.u8(&mut r.romdr);
        s.u32(&mut r.ramcl);
        s.u16(&mut r.ramar);
        s.u8(&mut r.ramdr);
        s.u32(&mut r.sreg);
        s.u32(&mut r.dreg);
        r.sreg &= 15;
        r.dreg &= 15;
        s.bytes(&mut g.cache.buffer);
        for v in g.cache.valid.iter_mut() {
            s.bool(v);
        }
        for pc in g.pixelcache.iter_mut() {
            s.u16(&mut pc.offset);
            s.u8(&mut pc.bitpend);
            s.bytes(&mut pc.data);
        }

        //Thread::serialize
        s.u32(&mut self.thread_frequency);
        s.u64(&mut self.clock);

        s.bytes(&mut self.ram);
    }
}
