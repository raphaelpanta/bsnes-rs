//! SA-1 "Super Accelerator" coprocessor (port of bsnes `sfc/coprocessor/sa1`).
//!
//! # Scheduling model
//!
//! bsnes runs the SA-1 as a cooperative thread. This port has no coroutines: the S-CPU is
//! the master and the SA-1 is caught up on demand.
//!
//! * [`Sa1::clock`] uses the same units as bsnes `Thread::clock`. As the S-CPU runs `n`
//!   master clocks, the host does `sa1.clock -= n as i64 * sa1.frequency() as i64`.
//! * [`Sa1::run`] executes SA-1 `main()` iterations while `clock < 0`. Each SA-1 `step()`
//!   adds `2 * cpu_frequency` (bsnes `clock += cpu.frequency << 1`), so with the overclock
//!   hack (`frequency() = cpu_frequency * overclock`) the SA-1 runs proportionally faster.
//! * bsnes `synchronizeCPU()` is a no-op (the S-CPU is always ahead); every
//!   `cpu.synchronizeCoprocessors()` in the S-CPU-side handlers calls [`Sa1::run`] instead.
//! * WAI/STP are resumable: while inside the WAI/STP loops `synchronizing()` reports
//!   `clock >= 0`, so the loop is left as soon as the SA-1 has caught up; the next `main()`
//!   re-enters `instructionWait()`/`instructionStop()` (bsnes does exactly this on
//!   `r.wai`/`r.stp`), so `run()` never loops forever.
//!
//! The SA-1's own 65C816 core is the [`wdc65816`] crate, driven through [`Sa1Cpu`], a context
//! type borrowing the SA-1 state and the host.

mod dma;
mod io;
mod memory;

pub use wdc65816;
use wdc65816::{Registers, Wdc65816};

/// Everything the SA-1 touches outside the chip. Host methods never call back into the SA-1.
pub trait Sa1Host {
    /// S-CPU `cpu.r.mar` (bus conflict detection; only used when `delayed_sync` is false).
    fn cpu_mar(&self) -> u32;
    /// S-CPU `cpu.refresh()` (DRAM refresh in progress; only used when `delayed_sync` is false).
    fn cpu_refresh(&self) -> bool;
    /// S-CPU `cpu.irq(line)`.
    fn set_cpu_irq(&mut self, line: bool);
    /// BS Memory slot `bsmemory.read(address, 0x00)`: `None` when no BS Memory cartridge is
    /// present (`bsmemory.size() == 0`).
    fn bs_memory_read(&mut self, _address: u32) -> Option<u8> {
        None
    }
    /// `bus.read(address, data)`; only used by the disassembler read hook.
    fn bus_read(&mut self, _address: u32, data: u8) -> u8 {
        data
    }
}

/// bsnes `SA1::Status`.
#[derive(savestate::Serializable, Clone, Debug, Default, PartialEq, Eq)]
pub struct Status {
    pub counter: u8,
    pub interrupt_pending: bool,
    pub scanlines: u16,
    pub vcounter: u16,
    pub hcounter: u16,
}

/// bsnes `SA1::MMIO`.
#[derive(savestate::Serializable, Clone, Debug, Default, PartialEq, Eq)]
pub struct Mmio {
    // $2200 CCNT
    pub sa1_irq: bool,
    pub sa1_rdyb: bool,
    pub sa1_resb: bool,
    pub sa1_nmi: bool,
    pub smeg: u8,
    // $2201 SIE
    pub cpu_irqen: bool,
    pub chdma_irqen: bool,
    // $2202 SIC
    pub cpu_irqcl: bool,
    pub chdma_irqcl: bool,
    // $2203,$2204 CRV
    pub crv: u16,
    // $2205,$2206 CNV
    pub cnv: u16,
    // $2207,$2208 CIV
    pub civ: u16,
    // $2209 SCNT
    pub cpu_irq: bool,
    pub cpu_ivsw: bool,
    pub cpu_nvsw: bool,
    pub cmeg: u8,
    // $220a CIE
    pub sa1_irqen: bool,
    pub timer_irqen: bool,
    pub dma_irqen: bool,
    pub sa1_nmien: bool,
    // $220b CIC
    pub sa1_irqcl: bool,
    pub timer_irqcl: bool,
    pub dma_irqcl: bool,
    pub sa1_nmicl: bool,
    // $220c,$220d SNV
    pub snv: u16,
    // $220e,$220f SIV
    pub siv: u16,
    // $2210 TMC
    pub hvselb: bool,
    pub ven: bool,
    pub hen: bool,
    // $2212,$2213
    pub hcnt: u16,
    // $2214,$2215
    pub vcnt: u16,
    // $2220 CXB
    pub cbmode: bool,
    pub cb: u32,
    // $2221 DXB
    pub dbmode: bool,
    pub db: u32,
    // $2222 EXB
    pub ebmode: bool,
    pub eb: u32,
    // $2223 FXB
    pub fbmode: bool,
    pub fb: u32,
    // $2224 BMAPS
    pub sbm: u8,
    // $2225 BMAP
    pub sw46: bool,
    pub cbm: u8,
    // $2226 SBWE
    pub swen: bool,
    // $2227 CBWE
    pub cwen: bool,
    // $2228 BWPA
    pub bwp: u8,
    // $2229 SIWP
    pub siwp: u8,
    // $222a CIWP
    pub ciwp: u8,
    // $2230 DCNT
    pub dmaen: bool,
    pub dprio: bool,
    pub cden: bool,
    pub cdsel: bool,
    pub dd: bool,
    pub sd: u8,
    // $2231 CDMA
    pub chdend: bool,
    pub dmasize: u8,
    pub dmacb: u8,
    // $2232-$2234 SDA
    pub dsa: u32,
    // $2235-$2237 DDA
    pub dda: u32,
    // $2238,$2239 DTC
    pub dtc: u16,
    // $223f BBF
    pub bbf: bool,
    // $2240-$224f BRF
    pub brf: [u8; 16],
    // $2250 MCNT
    pub acm: bool,
    pub md: bool,
    // $2251,$2252 MA
    pub ma: u16,
    // $2253,$2254 MB
    pub mb: u16,
    // $2258 VBD
    pub hl: bool,
    pub vb: u8,
    // $2259-$225b VDA
    pub va: u32,
    pub vbit: u8,
    // $2300 SFR
    pub cpu_irqfl: bool,
    pub chdma_irqfl: bool,
    // $2301 CFR
    pub sa1_irqfl: bool,
    pub timer_irqfl: bool,
    pub dma_irqfl: bool,
    pub sa1_nmifl: bool,
    // $2302,$2303 HCR
    pub hcr: u16,
    // $2304,$2305 VCR
    pub vcr: u16,
    // $2306-$230a MR
    pub mr: u64,
    // $230b OF
    pub overflow: bool,
}

/// The SA-1 chip state.
#[derive(savestate::Serializable, Clone, Debug)]
pub struct Sa1 {
    /// bsnes `Thread::clock` (see crate docs).
    pub clock: i64,
    /// Program ROM (bsnes `sa1.rom`, a ReadableMemory). Filled by the host before `power()`.
    #[savestate(skip)]
    pub rom: Vec<u8>,
    /// BW-RAM (battery-backed save RAM; bsnes `sa1.bwram`). Filled/saved by the host.
    pub bwram: Vec<u8>,
    /// I-RAM (2 KiB internal RAM; bsnes `sa1.iram`). Cleared to 0 by `power()`.
    pub iram: Vec<u8>,

    /// SA-1 65C816 registers.
    pub r: Registers,
    /// bsnes `bwram.dma` (character conversion type 1 active).
    pub bwram_dma: bool,
    /// bsnes `dma.line`.
    pub dma_line: u32,
    pub status: Status,
    pub mmio: Mmio,

    /// bsnes `configuration.hacks.coprocessor.delayedSync` (default `true`): when set, the
    /// ROM/BW-RAM/I-RAM bus conflict penalties are disabled.
    #[savestate(skip)]
    pub delayed_sync: bool,
    /// bsnes `Region::PAL()`, read by `power()` (312 vs 262 scanlines for the H/V timer).
    /// Set by the host before `power()`. Default `false` (NTSC).
    #[savestate(skip)]
    pub region_pal: bool,

    #[savestate(skip)]
    frequency: u32,
    #[savestate(skip)]
    cpu_frequency: u32,
    /// bsnes switches to the S-CPU inside `step()` as soon as the SA-1 is ahead of it, in the
    /// middle of an instruction; see [`Yield`].
    pub yld: Yield,
    /// Set while the system emulates bsnes's synchronizing save scheduler, which enters this
    /// thread itself (`sync_main`): `run()` (the register handlers' catch-up) does nothing.
    #[savestate(skip)]
    pub sync_hold: bool,
}

/// The SA-1 state an instruction works on (registers, counters, MMIO).
#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct Context {
    r: Registers,
    status: Status,
    mmio: Mmio,
    bwram_dma: bool,
    dma_line: u32,
}

/// A `main()` interrupted where bsnes's `step()` → `synchronizeCPU()` switches to the S-CPU.
///
/// The SA-1 core runs a `main()` to completion, so near the end of a time slice it is
/// recorded: at the step that leaves the SA-1 ahead of the S-CPU, the state the S-CPU sees from
/// then on is kept and the rest of `main()` runs as a "ghost" (no memory writes, no IRQ line
/// changes, reads return 0). The next `run()` replays that `main()` from its start, with the
/// logged bus reads and without any external effect, up to the interruption, then takes over
/// the current state (including the S-CPU's writes made meanwhile) and continues live.
#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct Yield {
    mode: u8,
    /// what the recorded "main" is: 0 = `main()`, 1 = `instructionWait()`'s trailing `idle()`
    kind: u8,
    /// steps done in the recorded main (when stopped: up to and including the interrupting one)
    steps: u32,
    /// bus reads of the recorded main
    log: Vec<u8>,
    pos: u32,
    replayed: u32,
    /// state at the start of the recorded main
    start: Context,
    /// state at the interruption (while ghosting) / current state (while replaying)
    held: Context,
    /// bsnes `scheduler.synchronizing()` (runToSave)
    synchronizing: bool,
    /// record the next main whatever the clocks (`sync_main`)
    record_any: bool,
}

const Y_NORMAL: u8 = 0;
const Y_RECORD: u8 = 1;
const Y_GHOST: u8 = 2;
const Y_STOPPED: u8 = 3;
const Y_REPLAY: u8 = 4;
/// A main() starting this many master clocks or fewer behind the S-CPU is recorded.
const RECORD_WINDOW: i64 = 256;

impl Default for Sa1 {
    fn default() -> Self {
        Self::new()
    }
}

/// `Bus::mirror` (bsnes sfc/memory/memory-inline.hpp).
#[inline]
pub fn bus_mirror(mut addr: u32, mut size: u32) -> u32 {
    if size == 0 {
        return 0;
    }
    let mut base = 0u32;
    let mut mask = 1u32 << 23;
    while addr >= size {
        while addr & mask == 0 {
            mask >>= 1;
        }
        addr -= mask;
        if size > mask {
            size -= mask;
            base += mask;
        }
        mask >>= 1;
    }
    base + addr
}

/// Host used internally where no host access can occur (power).
struct NullHost;
impl Sa1Host for NullHost {
    fn cpu_mar(&self) -> u32 {
        0
    }
    fn cpu_refresh(&self) -> bool {
        false
    }
    fn set_cpu_irq(&mut self, _line: bool) {}
}

impl Sa1 {
    pub fn new() -> Self {
        Sa1 {
            clock: 0,
            rom: Vec::new(),
            bwram: Vec::new(),
            iram: Vec::new(),
            r: Registers::default(),
            bwram_dma: false,
            dma_line: 0,
            status: Status::default(),
            mmio: Mmio::default(),
            delayed_sync: true,
            region_pal: false,
            frequency: 0,
            cpu_frequency: 0,
            yld: Yield::default(),
            sync_hold: false,
        }
    }

    /// Thread frequency (bsnes `sa1.frequency`): `cpu_frequency * clamp(overclock/100, 1, 4)`.
    #[inline]
    pub fn frequency(&self) -> u32 {
        self.frequency
    }

    /// S-CPU frequency passed to `power()` (bsnes `cpu.frequency`).
    #[inline]
    pub fn cpu_frequency(&self) -> u32 {
        self.cpu_frequency
    }

    /// bsnes `SA1::unload`.
    pub fn unload(&mut self) {
        self.rom = Vec::new();
        self.iram = Vec::new();
        self.bwram = Vec::new();
    }

    /// bsnes `SA1::power`. `cpu_frequency` = `system.cpuFrequency()`;
    /// `overclock_percent` = `configuration.hacks.sa1.overclock` (default 100).
    pub fn power(&mut self, cpu_frequency: u32, overclock_percent: u32) {
        let overclock = (overclock_percent as f64 / 100.0).min(4.0).max(1.0);

        Sa1Cpu { sa1: self, host: &mut NullHost }.power();
        self.yld = Yield::default();
        // Thread::create
        self.cpu_frequency = cpu_frequency;
        self.frequency = (cpu_frequency as f64 * overclock) as u32;
        self.clock = 0;

        self.bwram_dma = false;
        for address in 0..self.iram.len() as u32 {
            self.iram_write(address, 0x00);
        }

        self.status.counter = 0;
        self.status.interrupt_pending = false;
        self.status.scanlines = if self.region_pal { 312 } else { 262 };
        self.status.vcounter = 0;
        self.status.hcounter = 0;

        self.dma_line = 0;

        let m = &mut self.mmio;
        *m = Mmio::default();
        // $2200 CCNT
        m.sa1_resb = true;
        // $2220-2223 CXB, DXB, EXB, FXB
        m.cb = 0x00;
        m.db = 0x01;
        m.eb = 0x02;
        m.fb = 0x03;
        // $2228 BWPA
        m.bwp = 0x0f;
        // $2258 VBD
        m.hl = false;
        m.vb = 16;
        // everything else is zero/false (see bsnes SA1::power)
    }

    /// Catch the SA-1 up to the S-CPU: runs `main()` while `clock < 0`.
    pub fn run<H: Sa1Host>(&mut self, host: &mut H) {
        if self.cpu_frequency == 0 || self.sync_hold {
            return; // not powered (step() would never advance the clock) / entered by the
                    // synchronizing scheduler only
        }
        while self.clock < 0 {
            self.main_yielding(host);
        }
    }

    fn context(&self) -> Context {
        Context {
            r: self.r.clone(),
            status: self.status.clone(),
            mmio: self.mmio.clone(),
            bwram_dma: self.bwram_dma,
            dma_line: self.dma_line,
        }
    }

    fn set_context(&mut self, c: Context) {
        self.r = c.r;
        self.status = c.status;
        self.mmio = c.mmio;
        self.bwram_dma = c.bwram_dma;
        self.dma_line = c.dma_line;
    }

    /// One `main()` (or, for `kind` 1, `instructionWait()`'s trailing `idle()`) that may stop
    /// where bsnes's would switch to the S-CPU (see [`Yield`]).
    fn main_yielding_kind<H: Sa1Host>(&mut self, host: &mut H, kind: u8) {
        let kind = if self.yld.mode == Y_STOPPED {
            let held = self.context();
            let start = std::mem::take(&mut self.yld.start);
            self.set_context(start.clone());
            self.yld.start = start;
            self.yld.held = held;
            self.yld.mode = Y_REPLAY;
            self.yld.pos = 0;
            self.yld.replayed = 0;
            self.yld.kind
        } else {
            if self.yld.record_any || self.clock + RECORD_WINDOW * self.frequency as i64 >= 0 {
                self.yld.mode = Y_RECORD;
                self.yld.kind = kind;
                self.yld.steps = 0;
                self.yld.log.clear();
                self.yld.start = self.context();
            } else {
                self.yld.mode = Y_NORMAL;
            }
            kind
        };
        if kind == 0 {
            self.main(host);
        } else {
            Sa1Cpu { sa1: self, host }.idle();
        }
        if self.yld.mode == Y_GHOST {
            let held = std::mem::take(&mut self.yld.held);
            self.set_context(held);
            self.yld.mode = Y_STOPPED;
        } else {
            self.yld.mode = Y_NORMAL;
        }
    }

    fn main_yielding<H: Sa1Host>(&mut self, host: &mut H) {
        self.main_yielding_kind(host, 0);
    }

    /// bsnes's SA-1 thread entered while the scheduler is synchronizing: a stopped `main()`
    /// goes on, or (`at_top`) a new one runs (a WAI is left at once and runs its trailing
    /// `idle()`); true if it stops again where bsnes resumes the S-CPU, false if it reaches the
    /// top of its loop. A thread that yielded after the last step of its main leaves at once.
    pub fn sync_main<H: Sa1Host>(&mut self, host: &mut H, at_top: bool) -> bool {
        if self.cpu_frequency == 0 {
            return false;
        }
        self.yld.synchronizing = true;
        self.yld.record_any = true;
        if self.yld.mode == Y_STOPPED || at_top {
            self.main_yielding(host);
            if self.yld.mode != Y_STOPPED && self.r.wai {
                self.main_yielding_kind(host, 1);
            }
        } else if self.r.wai {
            //run() left the WAI loop once caught up, where bsnes's thread waits inside it
            self.main_yielding_kind(host, 1);
        }
        self.yld.record_any = false;
        self.yld.synchronizing = false;
        self.yld.mode == Y_STOPPED
    }

    /// Is a `main()` stopped where bsnes would have switched to the S-CPU?
    pub fn stopped_in_main(&self) -> bool {
        self.yld.mode == Y_STOPPED
    }

    /// bsnes `System::runToSave`'s `synchronize(sa1)`: the SA-1 thread continues where it
    /// yielded until the top of its main loop (a WAI loop is left at once and runs its trailing
    /// `idle()`). Returns true when a step on the way leaves it ahead of the S-CPU again: bsnes
    /// then resumes the S-CPU (see the caller) and saves the SA-1 stopped there.
    pub fn run_to_save<H: Sa1Host>(&mut self, host: &mut H) -> bool {
        if self.cpu_frequency == 0 {
            return false;
        }
        self.yld.synchronizing = true;
        if self.yld.mode == Y_STOPPED {
            self.main_yielding(host);
            //a WAI left because the scheduler is synchronizing runs its trailing idle()
            if self.yld.mode != Y_STOPPED && self.r.wai {
                self.main_yielding_kind(host, 1);
            }
        } else if self.r.wai {
            //run() left the WAI loop once caught up, where bsnes's thread waits inside it
            self.main_yielding_kind(host, 1);
        }
        self.yld.synchronizing = false;
        self.yld.mode == Y_STOPPED
    }

    // ----- Yield hooks -----

    /// A bus read made while replaying (logged value) or ghosting (0); None = read live.
    #[inline(always)]
    pub(crate) fn y_read(&mut self) -> Option<u8> {
        match self.yld.mode {
            Y_REPLAY => {
                let v = self.yld.log[self.yld.pos as usize];
                self.yld.pos += 1;
                Some(v)
            }
            Y_GHOST => Some(0),
            _ => None,
        }
    }

    /// Logs a live bus read of a recorded main.
    #[inline(always)]
    pub(crate) fn y_log(&mut self, v: u8) -> u8 {
        if self.yld.mode == Y_RECORD {
            self.yld.log.push(v);
        }
        v
    }

    #[inline(always)]
    pub(crate) fn yld_ghost(&self) -> bool {
        self.yld.mode == Y_GHOST
    }

    /// May the current code change memory or the S-CPU IRQ line (false while replaying the
    /// part before an interruption or ghosting the part after it)?
    #[inline(always)]
    pub(crate) fn y_live(&self) -> bool {
        !matches!(self.yld.mode, Y_REPLAY | Y_GHOST)
    }

    /// bsnes `SA1::main` (one iteration).
    pub fn main<H: Sa1Host>(&mut self, host: &mut H) {
        let mut cpu = Sa1Cpu { sa1: self, host };
        if cpu.sa1.r.wai {
            return cpu.instruction_wait();
        }
        if cpu.sa1.r.stp {
            return cpu.instruction_stop();
        }

        if cpu.sa1.mmio.sa1_rdyb || cpu.sa1.mmio.sa1_resb {
            // SA-1 co-processor is asleep
            cpu.sa1.step();
            return;
        }

        if cpu.sa1.status.interrupt_pending {
            cpu.sa1.status.interrupt_pending = false;
            cpu.interrupt();
            return;
        }

        cpu.instruction();
    }

    /// bsnes `SA1::lastCycle`.
    fn last_cycle(&mut self) {
        let m = &mut self.mmio;
        if m.sa1_nmi && !m.sa1_nmicl {
            self.status.interrupt_pending = true;
            self.r.vector = m.cnv;
            m.sa1_nmifl = true;
            m.sa1_nmicl = true;
            self.r.wai = false;
        } else if !self.r.p.i {
            if m.timer_irqen && !m.timer_irqcl {
                self.status.interrupt_pending = true;
                self.r.vector = m.civ;
                m.timer_irqfl = true;
                self.r.wai = false;
            } else if m.dma_irqen && !m.dma_irqcl {
                self.status.interrupt_pending = true;
                self.r.vector = m.civ;
                m.dma_irqfl = true;
                self.r.wai = false;
            } else if m.sa1_irq && !m.sa1_irqcl {
                self.status.interrupt_pending = true;
                self.r.vector = m.civ;
                m.sa1_irqfl = true;
                self.r.wai = false;
            }
        }
    }

    /// bsnes `SA1::step`.
    #[inline]
    fn step(&mut self) {
        match self.yld.mode {
            Y_GHOST => return,
            Y_REPLAY => {
                //a step made before the interruption: its clocks are already counted
                self.yld.replayed += 1;
                if self.yld.replayed == self.yld.steps {
                    //the interruption: take over the current state and go on live
                    let held = std::mem::take(&mut self.yld.held);
                    self.set_context(held);
                    self.yld.mode = Y_RECORD;
                }
                self.step_counters();
                return;
            }
            _ => {}
        }
        self.clock += (self.cpu_frequency as i64) << 1;
        //synchronizeCPU()
        if self.yld.mode == Y_RECORD {
            self.yld.steps += 1;
            if self.clock >= 0 {
                self.yld.held = self.context();
                self.yld.mode = Y_GHOST;
                return;
            }
        }
        self.step_counters();
    }

    /// The part of bsnes `SA1::step` after `synchronizeCPU()`.
    #[inline]
    fn step_counters(&mut self) {
        // adjust counters:
        // note that internally, status counters are in clocks;
        // whereas MMIO register counters are in dots (4 clocks = 1 dot)
        let s = &mut self.status;
        if !self.mmio.hvselb {
            // HV timer
            s.hcounter = s.hcounter.wrapping_add(2);
            if s.hcounter >= 1364 {
                s.hcounter = 0;
                s.vcounter = s.vcounter.wrapping_add(1);
                if s.vcounter >= s.scanlines {
                    s.vcounter = 0;
                }
            }
        } else {
            // linear timer
            s.hcounter = s.hcounter.wrapping_add(2);
            s.vcounter = s.vcounter.wrapping_add(s.hcounter >> 11);
            s.hcounter &= 0x07ff;
            s.vcounter &= 0x01ff;
        }

        // test counters for timer IRQ
        let h = s.hcounter as u32;
        let v = s.vcounter;
        let hcnt = (self.mmio.hcnt as u32) << 2;
        let vcnt = self.mmio.vcnt;
        match (self.mmio.hen as u8) | (self.mmio.ven as u8) << 1 {
            1 => {
                if h == hcnt {
                    self.trigger_irq();
                }
            }
            2 => {
                if v == vcnt && h == 0 {
                    self.trigger_irq();
                }
            }
            3 => {
                if v == vcnt && h == hcnt {
                    self.trigger_irq();
                }
            }
            _ => {}
        }
    }

    /// bsnes `SA1::triggerIRQ`.
    #[inline]
    fn trigger_irq(&mut self) {
        self.mmio.timer_irqfl = true;
        if self.mmio.timer_irqen {
            self.mmio.timer_irqcl = false;
        }
    }

    /// Run one SA-1 opcode-level disassembly at the current PC (debug aid).
    pub fn disassemble_current<H: Sa1Host>(&mut self, host: &mut H) -> String {
        Sa1Cpu { sa1: self, host }.disassemble_current()
    }
}

/// The SA-1's 65C816 core bound to the SA-1 state and the host (bsnes `SA1` as a
/// `WDC65816` subclass).
pub struct Sa1Cpu<'a, H: Sa1Host> {
    pub sa1: &'a mut Sa1,
    pub host: &'a mut H,
}

impl<'a, H: Sa1Host> Wdc65816 for Sa1Cpu<'a, H> {
    #[inline(always)]
    fn regs(&self) -> &Registers {
        &self.sa1.r
    }
    #[inline(always)]
    fn regs_mut(&mut self) -> &mut Registers {
        &mut self.sa1.r
    }

    #[inline(always)]
    fn idle(&mut self) {
        self.sa1.step();
    }

    /// RTx, JMx, JSx
    #[inline]
    fn idle_jump(&mut self) {
        self.sa1.idle_jump(self.host);
    }

    /// Bxx
    #[inline]
    fn idle_branch(&mut self) {
        if self.sa1.r.pc & 1 != 0 {
            self.sa1.idle_jump(self.host);
        }
    }

    #[inline]
    fn read(&mut self, addr: u32) -> u8 {
        self.sa1.read(self.host, addr)
    }

    #[inline]
    fn write(&mut self, addr: u32, data: u8) {
        self.sa1.write(self.host, addr, data)
    }

    #[inline]
    fn last_cycle(&mut self) {
        self.sa1.last_cycle();
    }

    #[inline]
    fn interrupt_pending(&self) -> bool {
        self.sa1.status.interrupt_pending
    }

    /// bsnes returns `scheduler.synchronizing()` (save-state sync, never in this port).
    /// Only the WAI/STP loops query it: reporting `clock >= 0` makes them yield back to
    /// `run()` once the SA-1 has caught up (resumed by `main()` via `r.wai`/`r.stp`).
    #[inline]
    fn synchronizing(&self) -> bool {
        match self.sa1.yld.mode {
            //replaying: as when it was recorded, the loop goes on up to the interruption
            Y_REPLAY => false,
            Y_GHOST => true,
            _ => self.sa1.yld.synchronizing || self.sa1.clock >= 0,
        }
    }

    fn read_disassembler(&mut self, addr: u32) -> u8 {
        // TODO in bsnes: this is a hack; SA1::read() advances the clock; Bus::read() does not
        let mdr = self.sa1.r.mdr;
        self.host.bus_read(addr, mdr)
    }

    /// Override of `WDC65816::interrupt()` to support SA-1 vector location I/O registers:
    /// `r.vector` holds the target PC directly.
    fn interrupt(&mut self) {
        let pc = self.sa1.r.pc;
        self.read(pc);
        self.idle();
        if !self.sa1.r.e {
            let b = (self.sa1.r.pc >> 16) as u8;
            self.push(b);
        }
        let h = (self.sa1.r.pc >> 8) as u8;
        self.push(h);
        let l = self.sa1.r.pc as u8;
        self.push(l);
        let p = if self.sa1.r.e {
            self.sa1.r.p.to_u8() & !0x10
        } else {
            self.sa1.r.p.to_u8()
        };
        self.push(p);
        self.sa1.r.p.i = true;
        self.sa1.r.p.d = false;
        self.sa1.r.pc = self.sa1.r.vector as u32; // PC bank set to 0x00
    }
}

impl Sa1 {
    /// bsnes `SA1::serialize` (WDC65816, Thread, memories, status, DMA, MMIO) in bsnes's layout.
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        //WDC65816::serialize
        let r = &mut self.r;
        s.u32(&mut r.pc);
        for v in [&mut r.a, &mut r.x, &mut r.y, &mut r.z, &mut r.s, &mut r.d] {
            s.u16(v);
        }
        s.u8(&mut r.b);
        let p = &mut r.p;
        for f in [&mut p.c, &mut p.z, &mut p.i, &mut p.d, &mut p.x, &mut p.m, &mut p.v, &mut p.n] {
            s.bool(f);
        }
        s.bool(&mut r.e);
        s.bool(&mut r.irq);
        s.bool(&mut r.wai);
        s.bool(&mut r.stp);
        s.u16(&mut r.vector);
        s.u32(&mut r.mar);
        s.u8(&mut r.mdr);
        s.u32(&mut r.u);
        s.u32(&mut r.v);
        s.u32(&mut r.w);

        //Thread::serialize
        s.u32(&mut self.frequency);
        s.u64(&mut self.clock);

        s.bytes(&mut self.iram);
        s.bytes(&mut self.bwram);
        s.bool(&mut self.bwram_dma);

        let st = &mut self.status;
        s.u8(&mut st.counter);
        s.bool(&mut st.interrupt_pending);
        s.u16(&mut st.scanlines);
        s.u16(&mut st.vcounter);
        s.u16(&mut st.hcounter);

        s.u32(&mut self.dma_line);

        let m = &mut self.mmio;
        for b in [&mut m.sa1_irq, &mut m.sa1_rdyb, &mut m.sa1_resb, &mut m.sa1_nmi] {
            s.bool(b);
        }
        s.u8(&mut m.smeg);
        for b in [&mut m.cpu_irqen, &mut m.chdma_irqen, &mut m.cpu_irqcl, &mut m.chdma_irqcl] {
            s.bool(b);
        }
        s.u16(&mut m.crv);
        s.u16(&mut m.cnv);
        s.u16(&mut m.civ);
        for b in [&mut m.cpu_irq, &mut m.cpu_ivsw, &mut m.cpu_nvsw] {
            s.bool(b);
        }
        s.u8(&mut m.cmeg);
        for b in [
            &mut m.sa1_irqen, &mut m.timer_irqen, &mut m.dma_irqen, &mut m.sa1_nmien,
            &mut m.sa1_irqcl, &mut m.timer_irqcl, &mut m.dma_irqcl, &mut m.sa1_nmicl,
        ] {
            s.bool(b);
        }
        s.u16(&mut m.snv);
        s.u16(&mut m.siv);
        for b in [&mut m.hvselb, &mut m.ven, &mut m.hen] {
            s.bool(b);
        }
        s.u16(&mut m.hcnt);
        s.u16(&mut m.vcnt);
        s.bool(&mut m.cbmode);
        s.u32(&mut m.cb);
        s.bool(&mut m.dbmode);
        s.u32(&mut m.db);
        s.bool(&mut m.ebmode);
        s.u32(&mut m.eb);
        s.bool(&mut m.fbmode);
        s.u32(&mut m.fb);
        s.u8(&mut m.sbm);
        s.bool(&mut m.sw46);
        s.u8(&mut m.cbm);
        s.bool(&mut m.swen);
        s.bool(&mut m.cwen);
        s.u8(&mut m.bwp);
        s.u8(&mut m.siwp);
        s.u8(&mut m.ciwp);
        for b in [&mut m.dmaen, &mut m.dprio, &mut m.cden, &mut m.cdsel, &mut m.dd] {
            s.bool(b);
        }
        s.u8(&mut m.sd);
        s.bool(&mut m.chdend);
        s.u8(&mut m.dmasize);
        s.u8(&mut m.dmacb);
        s.u32(&mut m.dsa);
        s.u32(&mut m.dda);
        s.u16(&mut m.dtc);
        s.bool(&mut m.bbf);
        s.bytes(&mut m.brf);
        s.bool(&mut m.acm);
        s.bool(&mut m.md);
        s.u16(&mut m.ma);
        s.u16(&mut m.mb);
        s.bool(&mut m.hl);
        s.u8(&mut m.vb);
        s.u32(&mut m.va);
        s.u8(&mut m.vbit);
        for b in [
            &mut m.cpu_irqfl, &mut m.chdma_irqfl, &mut m.sa1_irqfl, &mut m.timer_irqfl, &mut m.dma_irqfl,
            &mut m.sa1_nmifl,
        ] {
            s.bool(b);
        }
        s.u16(&mut m.hcr);
        s.u16(&mut m.vcr);
        s.u64(&mut m.mr);
        s.bool(&mut m.overflow);
    }
}
