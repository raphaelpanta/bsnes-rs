//! S-SMP glue (port of bsnes `sfc/smp`): memory map, IO registers $F0-$FF, timers,
//! wait states, IPL ROM. Run catch-up style by the S-CPU (see crate docs).

use crate::dsp::Dsp;
use crate::spc700::{Registers, Spc700};

#[derive(savestate::Serializable, Clone, Copy, Debug)]
pub struct Io {
    //timing
    pub clock_counter: u32,
    pub dsp_counter: u32,

    //external
    pub apu0: u8,
    pub apu1: u8,
    pub apu2: u8,
    pub apu3: u8,

    //$00f0
    pub timers_disable: bool,
    pub ram_writable: bool,
    pub ram_disable: bool,
    pub timers_enable: bool,
    pub external_wait_states: u8,
    pub internal_wait_states: u8,

    //$00f1
    pub iplrom_enable: bool,

    //$00f2
    pub dsp_addr: u8,

    //$00f4-00f7
    pub cpu0: u8,
    pub cpu1: u8,
    pub cpu2: u8,
    pub cpu3: u8,

    //$00f8-00f9
    pub aux4: u8,
    pub aux5: u8,
}

impl Default for Io {
    fn default() -> Self {
        Io {
            clock_counter: 0,
            dsp_counter: 0,
            apu0: 0,
            apu1: 0,
            apu2: 0,
            apu3: 0,
            timers_disable: false,
            ram_writable: true,
            ram_disable: false,
            timers_enable: true,
            external_wait_states: 0,
            internal_wait_states: 0,
            iplrom_enable: true,
            dsp_addr: 0,
            cpu0: 0,
            cpu1: 0,
            cpu2: 0,
            cpu3: 0,
            aux4: 0,
            aux5: 0,
        }
    }
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
pub struct Timer<const FREQUENCY: u32> {
    pub stage0: u8,
    pub stage1: u8,
    pub stage2: u8,
    pub stage3: u8, // 4-bit
    pub line: bool,
    pub enable: bool,
    pub target: u8,
}

impl<const FREQUENCY: u32> Timer<FREQUENCY> {
    #[inline(always)]
    fn step(&mut self, clocks: u32, timers_enable: bool, timers_disable: bool) {
        //stage 0 increment
        self.stage0 = self.stage0.wrapping_add(clocks as u8);
        if (self.stage0 as u32) < FREQUENCY {
            return;
        }
        self.stage0 = self.stage0.wrapping_sub(FREQUENCY as u8);

        //stage 1 increment
        self.stage1 ^= 1;
        self.synchronize_stage1(timers_enable, timers_disable);
    }

    #[inline(always)]
    fn synchronize_stage1(&mut self, timers_enable: bool, timers_disable: bool) {
        let mut level = self.stage1 != 0;
        if !timers_enable {
            level = false;
        }
        if timers_disable {
            level = false;
        }
        //only pulse on 1->0 transition
        let lowered = self.line && !level;
        self.line = level;
        if !lowered {
            return;
        }

        //stage 2 increment
        if !self.enable {
            return;
        }
        self.stage2 = self.stage2.wrapping_add(1);
        if self.stage2 != self.target {
            return;
        }

        //stage 3 increment
        self.stage2 = 0;
        self.stage3 = (self.stage3 + 1) & 15;
    }

    /// nall `boolean::raise(value)` on `enable`.
    #[inline(always)]
    fn enable_raise(&mut self, value: bool) -> bool {
        let raised = !self.enable && value;
        self.enable = value;
        raised
    }
}

#[derive(savestate::Serializable)]
pub struct Smp {
    /// SMP thread clock (bsnes `Thread::clock`): the SMP runs while this is negative.
    /// The CPU subtracts `cpu_clocks * smp.frequency()` when it steps; each SMP step adds
    /// `smp_clocks * cpu_frequency`.
    pub clock: i64,
    pub dsp: Dsp,
    pub r: Registers,
    pub io: Io,
    pub timer0: Timer<128>,
    pub timer1: Timer<128>,
    pub timer2: Timer<16>,
    #[savestate(skip)]
    pub iplrom: [u8; 64],
    #[savestate(skip)]
    frequency: u64,
    #[savestate(skip)]
    cpu_frequency: u64,
    /// bsnes yields the SMP thread inside a CPU I/O port access ($F4-$F7, $F1 port clears)
    /// when the SMP is ahead of the CPU, and finishes the access once the CPU has caught up.
    /// This port's instructions are atomic, so such an instruction is abandoned at that access
    /// (its earlier bus cycles stay done and are logged) and replayed from the log later.
    pub port_sync: PortSync,
}

/// State of an SMP instruction stopped at a CPU I/O port access (see `Smp::port_sync`).
#[derive(savestate::Serializable, Clone, Default, Debug)]
pub struct PortSync {
    /// 0 = normal, 1 = recording, 2 = ghost (abandoned instruction), 3 = replaying
    mode: u8,
    /// bus cycles done before the stopping access: read value, or IDLE / WRITE
    log: Vec<u16>,
    pos: u16,
    /// registers at the start of the stopped instruction
    regs: Registers,
    /// finishing a stopped instruction unconditionally (`finish_port_access`)
    force: bool,
    /// where it stopped: STALL_PORT (port access), STALL_FORCED_FIRST / _SECOND (forced
    /// switch in the access's first / second wait), and the value read before a second wait
    stall: u8,
    stall_data: u8,
}

const STALL_PORT: u8 = 0;
const STALL_FORCED_FIRST: u8 = 1;
const STALL_FORCED_SECOND: u8 = 2;

const SYNC_NORMAL: u8 = 0;
const SYNC_RECORD: u8 = 1;
const SYNC_GHOST: u8 = 2;
const SYNC_REPLAY: u8 = 3;
const LOG_IDLE: u16 = 0x100;
const LOG_WRITE: u16 = 0x200;
/// bsnes `SMP::step`: `if(clock > 768 * 24 * (int64_t)24'000'000) synchronizeCPU();`
const FORCED_SYNC_CLOCK: i64 = 768 * 24 * 24_000_000;
/// Longest SMP instruction in clocks (12 cycles; 20 clocks each with the slowest wait states).
const MAX_INSTRUCTION_CLOCKS: i64 = 16 * 20;

impl Default for Smp {
    fn default() -> Self {
        Self::new()
    }
}

impl Smp {
    pub fn new() -> Self {
        Smp {
            clock: 0,
            dsp: Dsp::new(),
            r: Registers::default(),
            io: Io::default(),
            timer0: Timer::default(),
            timer1: Timer::default(),
            timer2: Timer::default(),
            iplrom: [0; 64],
            frequency: 32040 * 768 / 12,
            cpu_frequency: 21_477_272,
            port_sync: PortSync::default(),
        }
    }

    pub fn load_iplrom(&mut self, rom: &[u8; 64]) {
        self.iplrom = *rom;
    }

    /// bsnes `SMP::power(reset)` followed by `DSP::power(reset)`.
    pub fn power(&mut self, reset: bool, apu_frequency: u32, cpu_frequency: u32) {
        self.spc700_power();
        // Thread::create(Enter, system.apuFrequency() / 12.0): frequency is stored as uint (truncated).
        self.frequency = (apu_frequency as f64 / 12.0) as u64;
        self.cpu_frequency = cpu_frequency as u64;
        self.clock = 0;
        self.port_sync = PortSync::default();

        self.r.pc = (self.iplrom[63] as u16) << 8 | self.iplrom[62] as u16;

        self.io = Io::default();
        self.timer0 = Timer::default();
        self.timer1 = Timer::default();
        self.timer2 = Timer::default();

        self.dsp.power(reset, apu_frequency);
    }

    /// SMP thread frequency in Hz (apu_frequency / 12).
    #[inline(always)]
    pub fn frequency(&self) -> u64 {
        self.frequency
    }

    /// CPU-side read of $2140-$217F (bsnes `SMP::portRead`).
    #[inline]
    pub fn port_read(&self, port: u8) -> u8 {
        match port & 3 {
            0 => self.io.cpu0,
            1 => self.io.cpu1,
            2 => self.io.cpu2,
            _ => self.io.cpu3,
        }
    }

    /// CPU-side write of $2140-$217F (bsnes `SMP::portWrite`).
    #[inline]
    pub fn port_write(&mut self, port: u8, data: u8) {
        match port & 3 {
            0 => self.io.apu0 = data,
            1 => self.io.apu1 = data,
            2 => self.io.apu2 = data,
            _ => self.io.apu3 = data,
        }
    }

    /// Resume the SMP when it is behind the CPU (clock < 0), bsnes `CPU::synchronizeSMP`.
    ///
    /// As in bsnes, a resumed SMP runs on past the CPU until it reaches a CPU I/O port access
    /// while ahead (it stops in front of it), or until a bus cycle leaves it far ahead
    /// (`SMP::step`'s forced `synchronizeCPU()`).
    pub fn run(&mut self) {
        if self.clock >= 0 {
            return;
        }
        loop {
            self.main_synchronized();
            if self.port_sync.mode == SYNC_REPLAY {
                break;
            }
        }
    }

    /// One `main()`, stopping at a CPU I/O port access made while the SMP is ahead of the CPU
    /// (bsnes `synchronizeCPU()` inside `readIO`/`writeIO`); a stopped instruction is resumed
    /// (replayed) by the next call.
    #[inline]
    fn main_synchronized(&mut self) {
        if self.port_sync.mode == SYNC_REPLAY {
            self.port_sync.pos = 0;
        } else if self.clock + MAX_INSTRUCTION_CLOCKS * self.cpu_frequency as i64 >= 0 {
            self.port_sync.mode = SYNC_RECORD;
            self.port_sync.log.clear();
            self.port_sync.regs = self.r;
        }
        self.main();
        if self.port_sync.mode == SYNC_GHOST {
            self.r = self.port_sync.regs;
            self.port_sync.mode = SYNC_REPLAY;
        } else {
            self.port_sync.mode = SYNC_NORMAL;
        }
    }

    /// True while an instruction is stopped at a CPU I/O port access.
    pub fn port_access_pending(&self) -> bool {
        self.port_sync.mode == SYNC_REPLAY
    }

    /// bsnes `runToSave`'s `synchronize(smp)` of an SMP thread: an instruction stopped at a CPU
    /// I/O port access is finished, or else (the thread waits at the top of its main loop) one
    /// more instruction runs. Returns true if it stopped (again) where bsnes would switch to the
    /// CPU.
    pub fn synchronize_main(&mut self) -> bool {
        self.main_synchronized();
        self.port_sync.mode == SYNC_REPLAY
    }

    /// Finish an instruction stopped at a CPU I/O port access now, whatever the clocks.
    pub fn finish_port_access(&mut self) {
        if self.port_sync.mode == SYNC_REPLAY {
            self.port_sync.pos = 0;
            self.port_sync.force = true;
            self.main();
            self.port_sync.force = false;
            self.port_sync.mode = SYNC_NORMAL;
        }
    }

    /// Replay one logged bus cycle; None once the log is exhausted (at the stopping access,
    /// after which execution is live again).
    #[inline(always)]
    fn replayed(&mut self) -> Option<u16> {
        let ps = &mut self.port_sync;
        if (ps.pos as usize) < ps.log.len() {
            let v = ps.log[ps.pos as usize];
            ps.pos += 1;
            Some(v)
        } else {
            None
        }
    }

    /// Execute exactly one instruction (or one WAIT/STOP loop iteration).
    #[inline]
    pub fn step_instruction(&mut self) {
        self.main();
    }

    /// Drain generated stereo samples (interleaved L,R) at the DSP's native rate.
    pub fn take_samples(&mut self, out: &mut Vec<i16>) {
        self.dsp.take_samples(out);
    }

    /// Native DSP output rate (apu_frequency / 768; 32040 Hz by default).
    pub fn sample_rate(&self) -> f64 {
        self.dsp.sample_rate()
    }

    /// 64KB APU RAM.
    pub fn aram(&self) -> &[u8; 0x10000] {
        self.dsp.aram()
    }

    /// Side-effect free read for debuggers (bsnes `SMP::readDisassembler`).
    pub fn peek(&self, address: u16) -> u8 {
        if address & 0xfff0 == 0x00f0 {
            return 0x00;
        }
        self.read_ram(address)
    }

    // ------------------------------------------------------------ memory.cpp

    #[inline(always)]
    fn read_ram(&self, address: u16) -> u8 {
        if address >= 0xffc0 && self.io.iplrom_enable {
            return self.iplrom[(address & 0x3f) as usize];
        }
        if self.io.ram_disable {
            return 0x5a; //0xff on mini-SNES
        }
        self.dsp.aram()[address as usize]
    }

    #[inline(always)]
    fn write_ram(&mut self, address: u16, data: u8) {
        //writes to $ffc0-$ffff always go to apuram, even if the iplrom is enabled
        if self.io.ram_writable && !self.io.ram_disable {
            self.dsp.aram_mut()[address as usize] = data;
        }
    }

    // ------------------------------------------------------------ io.cpp

    #[inline(always)]
    fn read_io(&mut self, address: u16) -> u8 {
        match address {
            0xf0 => 0x00, //TEST (write-only register)
            0xf1 => 0x00, //CONTROL (write-only register)
            0xf2 => self.io.dsp_addr,
            //0x80-0xff are read-only mirrors of 0x00-0x7f
            0xf3 => self.dsp.read(self.io.dsp_addr & 0x7f),
            0xf4 => self.io.apu0,
            0xf5 => self.io.apu1,
            0xf6 => self.io.apu2,
            0xf7 => self.io.apu3,
            0xf8 => self.io.aux4,
            0xf9 => self.io.aux5,
            0xfa | 0xfb | 0xfc => 0x00, //T0-2TARGET (write-only registers)
            0xfd => {
                let data = self.timer0.stage3;
                self.timer0.stage3 = 0;
                data
            }
            0xfe => {
                let data = self.timer1.stage3;
                self.timer1.stage3 = 0;
                data
            }
            _ => {
                let data = self.timer2.stage3;
                self.timer2.stage3 = 0;
                data
            }
        }
    }

    #[inline(always)]
    fn synchronize_timers_stage1(&mut self) {
        let (en, dis) = (self.io.timers_enable, self.io.timers_disable);
        self.timer0.synchronize_stage1(en, dis);
        self.timer1.synchronize_stage1(en, dis);
        self.timer2.synchronize_stage1(en, dis);
    }

    #[inline(always)]
    fn write_io(&mut self, address: u16, data: u8) {
        match address {
            0xf0 => {
                //TEST
                if self.r.p.p {
                    return; //writes only valid when P flag is clear
                }
                self.io.timers_disable = data & 1 != 0;
                self.io.ram_writable = data >> 1 & 1 != 0;
                self.io.ram_disable = data >> 2 & 1 != 0;
                self.io.timers_enable = data >> 3 & 1 != 0;
                self.io.external_wait_states = data >> 4 & 3;
                self.io.internal_wait_states = data >> 6 & 3;
                self.synchronize_timers_stage1();
            }
            0xf1 => {
                //CONTROL
                //0->1 transistion resets timers
                if self.timer0.enable_raise(data & 0x01 != 0) {
                    self.timer0.stage2 = 0;
                    self.timer0.stage3 = 0;
                }
                if self.timer1.enable_raise(data & 0x02 != 0) {
                    self.timer1.stage2 = 0;
                    self.timer1.stage3 = 0;
                }
                // (sic) bsnes negates this condition for timer2
                if !self.timer2.enable_raise(data & 0x04 != 0) {
                    self.timer2.stage2 = 0;
                    self.timer2.stage3 = 0;
                }
                if data & 0x10 != 0 {
                    self.io.apu0 = 0x00;
                    self.io.apu1 = 0x00;
                }
                if data & 0x20 != 0 {
                    self.io.apu2 = 0x00;
                    self.io.apu3 = 0x00;
                }
                self.io.iplrom_enable = data & 0x80 != 0;
            }
            0xf2 => self.io.dsp_addr = data,
            0xf3 => {
                //DSPDATA
                if self.io.dsp_addr & 0x80 != 0 {
                    return; //0x80-0xff are read-only mirrors of 0x00-0x7f
                }
                self.dsp.write(self.io.dsp_addr & 0x7f, data);
            }
            0xf4 => self.io.cpu0 = data,
            0xf5 => self.io.cpu1 = data,
            0xf6 => self.io.cpu2 = data,
            0xf7 => self.io.cpu3 = data,
            0xf8 => self.io.aux4 = data,
            0xf9 => self.io.aux5 = data,
            0xfa => self.timer0.target = data,
            0xfb => self.timer1.target = data,
            0xfc => self.timer2.target = data,
            _ => {} //T0-2OUT (read-only registers)
        }
    }

    // ------------------------------------------------------------ timing.cpp

    //DSP clock (~24576khz) / 12 (~2048khz) is fed into the SMP
    //from here, the wait states value is really a clock divider of {2, 4, 8, 16}
    //due to an unknown hardware issue, clock dividers of 8 and 16 are glitchy
    //the SMP ends up consuming 10 and 20 clocks per opcode cycle instead
    //the timers are not affected by this and advance by their expected values
    const CYCLE_WAIT_STATES: [u32; 4] = [2, 4, 10, 20];
    const TIMER_WAIT_STATES: [u32; 4] = [2, 4, 8, 16];

    #[inline(always)]
    fn wait_states(&self, address: Option<u16>) -> usize {
        (match address {
            None => self.io.internal_wait_states, //idle cycles
            Some(a) if a & 0xfff0 == 0x00f0 => self.io.internal_wait_states, //IO registers
            Some(a) if a >= 0xffc0 && self.io.iplrom_enable => self.io.internal_wait_states, //IPLROM
            Some(_) => self.io.external_wait_states,
        }) as usize
    }


    /// `SMP::wait` for a bus access, where `step()` may force a switch to the CPU when the SMP
    /// is far ahead (`clock > 768 * 24 * 24'000'000`): a recorded instruction stops there,
    /// before the cycle's timer ticks; returns false then.
    #[inline(always)]
    fn wait_synchronized(&mut self, address: u16, half: bool) -> bool {
        let ws = self.wait_states(Some(address));
        let h = half as u32;
        self.step(Self::CYCLE_WAIT_STATES[ws] >> h);
        if self.clock > FORCED_SYNC_CLOCK && self.port_sync.mode == SYNC_RECORD && !self.port_sync.force {
            self.port_sync.mode = SYNC_GHOST;
            return false;
        }
        self.step_timers(Self::TIMER_WAIT_STATES[ws] >> h);
        true
    }

    /// The timer ticks of a `wait_synchronized` that stopped.
    #[inline(always)]
    fn wait_timers(&mut self, address: u16, half: bool) {
        let ws = self.wait_states(Some(address));
        self.step_timers(Self::TIMER_WAIT_STATES[ws] >> half as u32);
    }

    #[inline(always)]
    fn wait_idle(&mut self, address: Option<u16>, half: bool) {
        let ws = self.wait_states(address);
        let h = half as u32;
        self.step_idle(Self::CYCLE_WAIT_STATES[ws] >> h);
        self.step_timers(Self::TIMER_WAIT_STATES[ws] >> h);
    }

    #[inline(always)]
    fn step(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
        self.dsp.clock -= clocks as i64;
        //synchronizeDSP()
        while self.dsp.clock < 0 {
            self.dsp.main();
        }
        // (forced synchronizeCPU is a no-op in the catch-up model)
    }

    #[inline(always)]
    fn step_idle(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
        self.dsp.clock -= clocks as i64;
    }

    #[inline(always)]
    fn step_timers(&mut self, clocks: u32) {
        let (en, dis) = (self.io.timers_enable, self.io.timers_disable);
        self.timer0.step(clocks, en, dis);
        self.timer1.step(clocks, en, dis);
        self.timer2.step(clocks, en, dis);
    }
}

impl Spc700 for Smp {
    #[inline(always)]
    fn regs(&self) -> &Registers {
        &self.r
    }

    #[inline(always)]
    fn regs_mut(&mut self) -> &mut Registers {
        &mut self.r
    }

    #[inline(always)]
    fn idle(&mut self) {
        match self.port_sync.mode {
            SYNC_NORMAL => {}
            SYNC_RECORD => self.port_sync.log.push(LOG_IDLE),
            SYNC_GHOST => return,
            _ => {
                if self.replayed().is_some() {
                    return;
                }
                self.port_sync.mode = SYNC_RECORD;
                self.port_sync.log.push(LOG_IDLE);
            }
        }
        self.wait_idle(None, false);
    }

    #[inline(always)]
    fn read(&mut self, address: u16) -> u8 {
        let mut resume = None;
        match self.port_sync.mode {
            SYNC_NORMAL | SYNC_RECORD => {}
            SYNC_GHOST => return 0,
            _ => {
                if let Some(v) = self.replayed() {
                    return v as u8;
                }
                //the access the instruction stopped at; the rest of the instruction may stop
                //again later
                self.port_sync.mode = SYNC_RECORD;
                resume = Some(self.port_sync.stall);
            }
        }
        //Kishin Douji Zenki - Tenchi Meidou requires bus hold delays on CPU I/O reads.
        //smp_mem_access_times requires no bus hold delays on APU RAM reads.
        let half = address & 0xfffc == 0x00f4;
        match resume {
            None => {
                if !self.wait_synchronized(address, half) {
                    self.port_sync.stall = STALL_FORCED_FIRST;
                    return 0;
                }
            }
            Some(STALL_FORCED_FIRST) => self.wait_timers(address, half),
            Some(STALL_FORCED_SECOND) => {
                self.wait_timers(address, true);
                let data = self.port_sync.stall_data;
                self.port_sync.log.push(data as u16);
                return data;
            }
            _ => {} //STALL_PORT: the first half-wait was done
        }
        if half && resume != Some(STALL_PORT) {
            //readIO: synchronizeCPU()
            if self.port_sync.mode == SYNC_RECORD && self.clock >= 0 && !self.port_sync.force {
                self.port_sync.mode = SYNC_GHOST;
                self.port_sync.stall = STALL_PORT;
                return 0;
            }
        }
        let mut data = self.read_ram(address);
        if address & 0xfff0 == 0x00f0 {
            data = self.read_io(address);
        }
        if half && !self.wait_synchronized(address, true) {
            self.port_sync.stall = STALL_FORCED_SECOND;
            self.port_sync.stall_data = data;
            return 0;
        }
        if self.port_sync.mode == SYNC_RECORD {
            self.port_sync.log.push(data as u16);
        }
        data
    }

    #[inline(always)]
    fn write(&mut self, address: u16, data: u8) {
        let mut resume = None;
        match self.port_sync.mode {
            SYNC_NORMAL | SYNC_RECORD => {}
            SYNC_GHOST => return,
            _ => {
                if self.replayed().is_some() {
                    return;
                }
                self.port_sync.mode = SYNC_RECORD;
                resume = Some(self.port_sync.stall);
            }
        }
        match resume {
            None => {
                if !self.wait_synchronized(address, false) {
                    self.port_sync.stall = STALL_FORCED_FIRST;
                    return;
                }
                self.write_ram(address, data); //even IO writes affect underlying RAM
            }
            Some(STALL_FORCED_FIRST) => {
                self.wait_timers(address, false);
                self.write_ram(address, data);
            }
            _ => {} //STALL_PORT: the wait and the RAM write were done
        }
        if address & 0xfff0 == 0x00f0 {
            //writeIO: synchronizeCPU() for the CPU I/O ports and the $F1 port clears
            let port = address & 0xfffc == 0x00f4 || (address == 0x00f1 && data & 0x30 != 0);
            if port && resume != Some(STALL_PORT) && self.port_sync.mode == SYNC_RECORD && self.clock >= 0 && !self.port_sync.force {
                self.port_sync.mode = SYNC_GHOST;
                self.port_sync.stall = STALL_PORT;
                return;
            }
            self.write_io(address, data);
        }
        if self.port_sync.mode == SYNC_RECORD {
            self.port_sync.log.push(LOG_WRITE);
        }
    }

    fn read_disassembler(&mut self, address: u16) -> u8 {
        self.peek(address)
    }
}

impl Smp {
    /// bsnes `SMP::serialize` (SPC700 registers, Thread, I/O, timers) in bsnes's layout.
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        //SPC700::serialize
        let r = &mut self.r;
        s.u16(&mut r.pc);
        let mut ya = (r.y as u16) << 8 | r.a as u16;
        s.u16(&mut ya);
        r.y = (ya >> 8) as u8;
        r.a = ya as u8;
        s.u8(&mut r.x);
        s.u8(&mut r.s);
        let p = &mut r.p;
        for f in [&mut p.c, &mut p.z, &mut p.i, &mut p.h, &mut p.b, &mut p.p, &mut p.v, &mut p.n] {
            s.bool(f);
        }
        s.bool(&mut r.wait);
        s.bool(&mut r.stop);

        //Thread::serialize
        let mut frequency = self.frequency as u32;
        s.u32(&mut frequency);
        s.u64(&mut self.clock);

        let io = &mut self.io;
        s.u32(&mut io.clock_counter);
        s.u32(&mut io.dsp_counter);
        s.u8(&mut io.apu0);
        s.u8(&mut io.apu1);
        s.u8(&mut io.apu2);
        s.u8(&mut io.apu3);
        s.bool(&mut io.timers_disable);
        s.bool(&mut io.ram_writable);
        s.bool(&mut io.ram_disable);
        s.bool(&mut io.timers_enable);
        s.u8(&mut io.external_wait_states);
        s.u8(&mut io.internal_wait_states);
        s.bool(&mut io.iplrom_enable);
        s.u8(&mut io.dsp_addr);
        s.u8(&mut io.cpu0);
        s.u8(&mut io.cpu1);
        s.u8(&mut io.cpu2);
        s.u8(&mut io.cpu3);
        s.u8(&mut io.aux4);
        s.u8(&mut io.aux5);

        self.timer0.serialize_bsnes(s);
        self.timer1.serialize_bsnes(s);
        self.timer2.serialize_bsnes(s);
    }
}

impl<const FREQUENCY: u32> Timer<FREQUENCY> {
    fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.u8(&mut self.stage0);
        s.u8(&mut self.stage1);
        s.u8(&mut self.stage2);
        s.u8(&mut self.stage3);
        s.bool(&mut self.line);
        s.bool(&mut self.enable);
        s.u8(&mut self.target);
    }
}
