//! ST018 (ARMv3 "ARM60") coprocessor glue — port of bsnes
//! `sfc/coprocessor/armdsp/*` (armdsp.cpp, memory.cpp, registers.hpp).
//!
//! note: this coprocessor uses the ARMv4 (ARM7TDMI) core as its base;
//! instruction execution forces ARM mode to remove ARMv4 THUMB access.
//!
//! Scheduling deviation from bsnes: there are no coroutines. The S-CPU is
//! master; the host subtracts `cpu_clocks * armdsp.frequency()` from
//! `clock` and calls [`ArmDsp::run`], which executes until `clock >= 0`.
//! bsnes may yield to the CPU in the middle of an instruction (every bus
//! access / idle calls `step()` -> `synchronizeCPU()`); here an instruction
//! always runs to completion, so the ARM can overshoot by at most one
//! instruction's worth of clocks. The `boot()` coroutine prologue (reset hold
//!   + 65536-clock reset delay) is modelled as a small state machine that
//!   preserves the yield points bsnes has there.

use crate::arm7tdmi::{Arm7tdmi, Arm7tdmiState, BYTE, WORD};

#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
pub struct Buffer {
    pub ready: bool,
    pub data: u8,
}

/// bsnes `ArmDSP::Bridge` (registers.hpp).
#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
pub struct Bridge {
    pub cputoarm: Buffer,
    pub armtocpu: Buffer,
    pub timer: u32,
    pub timerlatch: u32,
    pub reset: bool,
    pub ready: bool,
    pub signal: bool,
}

impl Bridge {
    pub fn status(&self) -> u8 {
        (self.armtocpu.ready as u8) << 0
            | (self.signal as u8) << 2
            | (self.cputoarm.ready as u8) << 3
            | (self.ready as u8) << 7
    }
}

/// Where the (emulated) ARM thread is inside bsnes' `ArmDSP::Enter()`.
#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootState {
    /// `while(bridge.reset) step(1);`
    Hold,
    /// `if(bridge.ready == false) step(65'536);`
    Delay,
    /// resumed after the delay: `bridge.ready = true;`
    SetReady,
    /// `while(true) main();`
    Running,
}

#[derive(savestate::Serializable)]
pub struct ArmDsp {
    /// bsnes Thread::clock (relative to the S-CPU; negative = ARM behind).
    pub clock: i64,
    #[savestate(skip)]
    pub program_rom: Vec<u8>, //128KB
    #[savestate(skip)]
    pub data_rom: Vec<u8>,    //32KB
    pub program_ram: Vec<u8>, //16KB
    pub core: Arm7tdmiState,
    pub bridge: Bridge,
    pub boot: BootState,
    /// bsnes yields to the CPU inside an instruction, before the first bus access whose cycle
    /// reaches the CPU's time. Instructions run whole here, so `run()` executes each one
    /// tentatively and undoes it when it would touch the CPU bridge ($40000000-5fffffff) at
    /// or after that point (`aborted`); it is redone once the CPU has moved on. Only the
    /// bridge is visible to (and changed by) the CPU, so this reproduces bsnes's values.
    #[savestate(skip)]
    tentative: bool,
    #[savestate(skip)]
    aborted: bool,
    /// program RAM bytes overwritten by the tentative instruction (address, old value)
    #[savestate(skip)]
    journal: Vec<(u16, u8)>,
    #[savestate(skip)]
    frequency: u32,
    #[savestate(skip)]
    cpu_frequency: u32,
}

impl Default for ArmDsp {
    fn default() -> Self {
        Self::new()
    }
}

impl ArmDsp {
    pub const DEFAULT_FREQUENCY: u32 = 21_440_000;

    pub fn new() -> Self {
        ArmDsp {
            clock: 0,
            program_rom: vec![0; 128 * 1024],
            data_rom: vec![0; 32 * 1024],
            program_ram: vec![0; 16 * 1024],
            core: Arm7tdmiState::default(),
            bridge: Bridge::default(),
            boot: BootState::Hold,
            tentative: false,
            aborted: false,
            journal: Vec::new(),
            frequency: Self::DEFAULT_FREQUENCY,
            cpu_frequency: 21_477_272,
        }
    }

    /// bsnes `ArmDSP::Frequency` (cartridge oscillator; default 21.44 MHz).
    pub fn set_frequency(&mut self, hz: u32) {
        self.frequency = hz;
    }

    pub fn frequency(&self) -> u32 {
        self.frequency
    }

    /// bsnes `ArmDSP::power()`. `randomize` stands in for
    /// `random.array(programRAM)`; `cpu_frequency` is bsnes `cpu.frequency`
    /// (used by `step()`).
    pub fn power(&mut self, cpu_frequency: u32, mut randomize: impl FnMut(&mut [u8])) {
        self.cpu_frequency = cpu_frequency;
        randomize(&mut self.program_ram);
        self.bridge.reset = false;
        self.reset();
    }

    /// bsnes `ArmDSP::reset()` (soft reset; also restarts the thread at
    /// `Enter()`, i.e. `boot()`, with clock = 0).
    pub fn reset(&mut self) {
        self.arm_power();
        self.clock = 0;
        self.boot = BootState::Hold;
        self.aborted = false;

        self.bridge.ready = false;
        self.bridge.signal = false;
        self.bridge.timer = 0;
        self.bridge.timerlatch = 0;
        self.bridge.cputoarm.ready = false;
        self.bridge.armtocpu.ready = false;
    }

    /// Run the ARM until it has caught up with the CPU (`clock >= 0`).
    pub fn run(&mut self) {
        while self.clock < 0 {
            match self.boot {
                BootState::Hold => {
                    //reset hold delay
                    if self.bridge.reset {
                        self.step(1);
                    } else if !self.bridge.ready {
                        self.boot = BootState::Delay;
                    } else {
                        self.boot = BootState::Running;
                    }
                }
                BootState::Delay => {
                    //reset sequence delay
                    self.step(65_536);
                    self.boot = BootState::SetReady;
                }
                BootState::SetReady => {
                    self.bridge.ready = true;
                    self.boot = BootState::Running;
                }
                BootState::Running => {
                    if !self.main_tentative() {
                        return; //the CPU accesses the bridge first
                    }
                }
            }
        }
    }

    /// One `main()` that is undone (returning false) if it would access the bridge at or after
    /// the CPU's time (see `tentative`).
    fn main_tentative(&mut self) -> bool {
        let core = self.core.clone();
        let bridge = self.bridge;
        let clock = self.clock;
        self.journal.clear();
        self.tentative = true;
        self.aborted = false;
        self.main();
        self.tentative = false;
        if !self.aborted {
            return true;
        }
        self.core = core;
        self.bridge = bridge;
        self.clock = clock;
        while let Some((a, v)) = self.journal.pop() {
            self.program_ram[a as usize] = v;
        }
        false
    }

    /// bsnes `ArmDSP::main()`.
    pub fn main(&mut self) {
        self.core.processor.cpsr.t = false; //force ARM mode
        self.instruction();
    }

    //MMIO: 00-3f,80-bf:3800-38ff
    //3800-3807 mirrored throughout
    //a0 ignored

    /// CPU-side MMIO read (bsnes `ArmDSP::read`).
    pub fn read(&mut self, address: u32, _data: u8) -> u8 {
        self.run(); //cpu.synchronizeCoprocessors()

        let mut data = 0x00;
        let address = address & 0xff06;

        if address == 0x3800 && self.bridge.armtocpu.ready {
            self.bridge.armtocpu.ready = false;
            data = self.bridge.armtocpu.data;
        }

        if address == 0x3802 {
            self.bridge.signal = false;
        }

        if address == 0x3804 {
            data = self.bridge.status();
        }

        data
    }

    /// CPU-side MMIO write (bsnes `ArmDSP::write`).
    pub fn write(&mut self, address: u32, data: u8) {
        self.run(); //cpu.synchronizeCoprocessors()

        let address = address & 0xff06;

        if address == 0x3802 {
            self.bridge.cputoarm.ready = true;
            self.bridge.cputoarm.data = data;
        }

        if address == 0x3804 {
            let data = data & 1 != 0;
            if !self.bridge.reset && data {
                self.reset();
            }
            self.bridge.reset = data;
        }
    }

    /// Program ROM (128KB) followed by data ROM (32KB). Unlike bsnes this does
    /// not check `cartridge.has.ARMDSP`; the caller only asks when present.
    pub fn firmware(&self) -> Vec<u8> {
        let mut buffer = Vec::with_capacity(128 * 1024 + 32 * 1024);
        buffer.extend_from_slice(&self.program_rom[..128 * 1024]);
        buffer.extend_from_slice(&self.data_rom[..32 * 1024]);
        buffer
    }
}

fn memory_get(memory: &[u8], mode: u32, address: u32) -> u32 {
    if mode & WORD != 0 {
        let a = (address & !3) as usize;
        u32::from_le_bytes([memory[a], memory[a + 1], memory[a + 2], memory[a + 3]])
    } else if mode & BYTE != 0 {
        memory[address as usize] as u32
    } else {
        0 //should never occur
    }
}

impl Arm7tdmi for ArmDsp {
    #[inline]
    fn arm(&mut self) -> &mut Arm7tdmiState {
        &mut self.core
    }
    #[inline]
    fn arm_ref(&self) -> &Arm7tdmiState {
        &self.core
    }

    fn step(&mut self, clocks: u32) {
        if self.bridge.timer != 0 {
            self.bridge.timer -= 1;
        }
        self.clock += clocks as i64 * self.cpu_frequency as i64;
        //synchronizeCPU(): no-op (CPU is master)
    }

    //note: timings are completely unverified
    //due to the ST018 chip design (on-die ROM), testing is nearly impossible

    fn sleep(&mut self) {
        self.step(1);
    }

    fn get(&mut self, mode: u32, address: u32) -> u32 {
        self.step(1);

        match address & 0xe000_0000 {
            0x0000_0000 => return memory_get(&self.program_rom, mode, address & 0x1ffff),
            0x2000_0000 => return self.core.pipeline.fetch.instruction,
            0x4000_0000 => {
                if self.tentative && self.clock >= 0 {
                    self.aborted = true;
                    return 0;
                }
            }
            0x6000_0000 => return 0x40404001,
            0x8000_0000 => return self.core.pipeline.fetch.instruction,
            0xa000_0000 => return memory_get(&self.data_rom, mode, address & 0x7fff),
            0xc000_0000 => return self.core.pipeline.fetch.instruction,
            _ => return memory_get(&self.program_ram, mode, address & 0x3fff),
        }

        let address = address & 0xe000_003f;

        if address == 0x4000_0010 && self.bridge.cputoarm.ready {
            self.bridge.cputoarm.ready = false;
            return self.bridge.cputoarm.data as u32;
        }

        if address == 0x4000_0020 {
            return self.bridge.status() as u32;
        }

        0
    }

    fn set(&mut self, mode: u32, address: u32, word: u32) {
        self.step(1);

        match address & 0xe000_0000 {
            0x4000_0000 => {
                if self.tentative && self.clock >= 0 {
                    self.aborted = true;
                    return;
                }
            }
            0xe000_0000 => {
                let a = (address & 0x3fff) as usize;
                if self.tentative {
                    let n = if mode & WORD != 0 { 4 } else { 1 };
                    let b = if mode & WORD != 0 { a & !3 } else { a };
                    for i in b..b + n {
                        self.journal.push((i as u16, self.program_ram[i]));
                    }
                }
                if mode & WORD != 0 {
                    let a = a & !3;
                    self.program_ram[a..a + 4].copy_from_slice(&word.to_le_bytes());
                } else if mode & BYTE != 0 {
                    self.program_ram[a] = word as u8;
                }
                return;
            }
            _ => return,
        }

        let address = address & 0xe000_003f;
        let word = word & 0x0000_00ff;

        if address == 0x4000_0000 {
            self.bridge.armtocpu.ready = true;
            self.bridge.armtocpu.data = word as u8;
        }

        if address == 0x4000_0010 {
            self.bridge.signal = true;
        }

        if address == 0x4000_0020 {
            self.bridge.timerlatch = self.bridge.timerlatch & 0xffff00 | word;
        }
        if address == 0x4000_0024 {
            self.bridge.timerlatch = self.bridge.timerlatch & 0xff00ff | word << 8;
        }
        if address == 0x4000_0028 {
            self.bridge.timerlatch = self.bridge.timerlatch & 0x00ffff | word << 16;
        }

        if address == 0x4000_002c {
            self.bridge.timer = self.bridge.timerlatch;
        }
    }
}

fn psr_bsnes(s: &mut savestate::bsnes::Stream, p: &mut crate::arm7tdmi::Psr) {
    s.u8(&mut p.m); //uint5
    p.m &= 31;
    for f in [&mut p.t, &mut p.f, &mut p.i, &mut p.v, &mut p.c, &mut p.z, &mut p.n] {
        s.bool(f);
    }
}

impl ArmDsp {
    /// bsnes `runToSave` for this thread: a reset delay that yielded (`step(65'536)` in
    /// `boot()`) completes, as the bsnes thread resumes to the top of its loop.
    pub fn run_to_save(&mut self) {
        if self.boot == BootState::SetReady {
            self.bridge.ready = true;
            self.boot = BootState::Running;
        }
        //an instruction bsnes had started (and stopped inside, at the CPU's time) is finished
        if self.boot == BootState::Running && self.aborted {
            self.aborted = false;
            self.main();
        }
    }

    /// bsnes `ArmDSP::serialize` (ARM7TDMI, Thread, program RAM, bridge). bsnes recreates the
    /// thread at load (`power()`), so a loaded state starts over at `boot()` with the loaded
    /// bridge.
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        //ARM7TDMI::serialize
        let p = &mut self.core.processor;
        for r in p.r.iter_mut() {
            s.u32(r);
        }
        psr_bsnes(s, &mut p.cpsr);
        let f = &mut p.fiq;
        for r in [&mut f.r8, &mut f.r9, &mut f.r10, &mut f.r11, &mut f.r12, &mut f.r13, &mut f.r14] {
            s.u32(r);
        }
        psr_bsnes(s, &mut f.spsr);
        for b in [&mut p.irq, &mut p.svc, &mut p.abt, &mut p.und] {
            s.u32(&mut b.r13);
            s.u32(&mut b.r14);
            psr_bsnes(s, &mut b.spsr);
        }
        let pl = &mut self.core.pipeline;
        s.bool(&mut pl.reload); //uint1
        s.bool(&mut pl.nonsequential); //uint1
        for i in [&mut pl.fetch, &mut pl.decode, &mut pl.execute] {
            s.u32(&mut i.address);
            s.u32(&mut i.instruction);
            s.bool(&mut i.thumb);
        }
        s.bool(&mut self.core.carry);
        s.bool(&mut self.core.irq);

        //Thread::serialize
        let mut frequency = self.frequency;
        s.u32(&mut frequency);
        s.u64(&mut self.clock);

        s.bytes(&mut self.program_ram[..16 * 1024]);

        let b = &mut self.bridge;
        s.bool(&mut b.cputoarm.ready);
        s.u8(&mut b.cputoarm.data);
        s.bool(&mut b.armtocpu.ready);
        s.u8(&mut b.armtocpu.data);
        s.u32(&mut b.timer);
        s.u32(&mut b.timerlatch);
        s.bool(&mut b.reset);
        s.bool(&mut b.ready);
        s.bool(&mut b.signal);

        if s.loading() {
            self.boot = BootState::Hold;
            self.aborted = false;
        }
    }
}
