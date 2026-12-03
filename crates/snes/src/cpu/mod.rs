//! S-CPU (Ricoh 5A22) glue around the WDC65816 core.
//! Port of bsnes `sfc/cpu/*` (cpu.cpp, timing.cpp, irq.cpp, memory.cpp, io.cpp, dma.cpp, joypad).
//!
//! The 65816 core is a trait with provided methods; `System` implements the bus side
//! (idle/read/write/lastCycle/interruptPending), exactly like bsnes's `CPU : WDC65816`.

mod dma;
mod io;

use crate::system::System;
use ppu::counter::PpuCounter;
use wdc65816::{Registers, Wdc65816};

#[derive(savestate::Serializable, Clone, Default, Debug)]
pub struct Counter {
    pub cpu: u32,
    pub dma: u32,
}

#[derive(savestate::Serializable, Clone, Default, Debug)]
pub struct Status {
    pub clock_count: u32,
    pub irq_lock: bool,
    pub dram_refresh_position: u32,
    pub dram_refresh: u32, //0 = not refreshed; 1 = refresh active; 2 = refresh inactive
    pub hdma_setup_position: u32,
    pub hdma_setup_triggered: bool,
    pub hdma_position: u32,
    pub hdma_triggered: bool,

    pub nmi_valid: bool,
    pub nmi_line: bool,
    pub nmi_transition: bool,
    pub nmi_pending: bool,
    pub nmi_hold: bool,

    pub irq_valid: bool,
    pub irq_line: bool,
    pub irq_transition: bool,
    pub irq_pending: bool,
    pub irq_hold: bool,

    pub reset_pending: bool,
    pub interrupt_pending: bool,

    pub dma_active: bool,
    pub dma_pending: bool,
    pub hdma_pending: bool,
    pub hdma_mode: bool, //0 = init, 1 = run

    pub auto_joypad_counter: u32, //state machine; 4224 / 128 = 33 (inactive)
    pub auto_joypad_port1: u8,
    pub auto_joypad_port2: u8,

    pub cpu_latch: bool,
    pub auto_joypad_latch: bool,
}

#[derive(savestate::Serializable, Clone, Debug)]
pub struct Io {
    pub wram_address: u32, //uint17
    pub hirq_enable: bool,
    pub virq_enable: bool,
    pub irq_enable: bool,
    pub nmi_enable: bool,
    pub auto_joypad_poll: bool,
    pub pio: u8,
    pub wrmpya: u8,
    pub wrmpyb: u8,
    pub wrdiva: u16,
    pub wrdivb: u8,
    pub htime: u32, //uint12
    pub vtime: u32, //uint9
    pub fast_rom: bool,
    pub rddiv: u16,
    pub rdmpy: u16,
    pub joy1: u16,
    pub joy2: u16,
    pub joy3: u16,
    pub joy4: u16,
}

impl Default for Io {
    fn default() -> Self {
        Io {
            wram_address: 0,
            hirq_enable: false,
            virq_enable: false,
            irq_enable: false,
            nmi_enable: false,
            auto_joypad_poll: false,
            pio: 0xff,
            wrmpya: 0xff,
            wrmpyb: 0xff,
            wrdiva: 0xffff,
            wrdivb: 0xff,
            htime: ((0x1ff + 1) << 2) & 0xfff,
            vtime: 0x1ff,
            fast_rom: false,
            rddiv: 0,
            rdmpy: 0,
            joy1: 0,
            joy2: 0,
            joy3: 0,
            joy4: 0,
        }
    }
}

#[derive(savestate::Serializable, Clone, Default, Debug)]
pub struct Alu {
    pub mpyctr: u32,
    pub divctr: u32,
    pub shift: u32,
}

#[derive(savestate::Serializable, Clone, Debug)]
pub struct Channel {
    pub dma_enable: bool,
    pub hdma_enable: bool,
    pub transfer_mode: u8, //uint3
    pub fixed_transfer: bool,
    pub reverse_transfer: bool,
    pub unused: bool,
    pub indirect: bool,
    pub direction: bool,
    pub target_address: u8,
    pub source_address: u16,
    pub source_bank: u8,
    /// union { transferSize; indirectAddress; }
    pub transfer_size: u16,
    pub indirect_bank: u8,
    pub hdma_address: u16,
    pub line_counter: u8,
    pub unknown: u8,
    pub hdma_completed: bool,
    pub hdma_do_transfer: bool,
}

impl Default for Channel {
    fn default() -> Self {
        Channel {
            dma_enable: false,
            hdma_enable: false,
            transfer_mode: 7,
            fixed_transfer: true,
            reverse_transfer: true,
            unused: true,
            indirect: true,
            direction: true,
            target_address: 0xff,
            source_address: 0xffff,
            source_bank: 0xff,
            transfer_size: 0xffff,
            indirect_bank: 0xff,
            hdma_address: 0xffff,
            line_counter: 0xff,
            unknown: 0xff,
            hdma_completed: false,
            hdma_do_transfer: false,
        }
    }
}

#[derive(savestate::Serializable, Clone, Default, Debug)]
pub struct Overclocking {
    pub counter: u32,
    pub target: u32,
}

#[derive(savestate::Serializable)]
pub struct Cpu {
    pub r: Registers,
    pub wram: Box<[u8]>,
    /// the CPU's own copy of the H/V counters (bsnes `CPU : PPUcounter`)
    pub counter_hv: PpuCounter,
    #[savestate(skip)]
    pub version: u32,
    pub counter: Counter,
    pub status: Status,
    pub io: Io,
    pub alu: Alu,
    pub channels: [Channel; 8],
    pub overclocking: Overclocking,
}

impl Default for Cpu {
    fn default() -> Self {
        Cpu {
            r: Registers::default(),
            wram: vec![0u8; 128 * 1024].into_boxed_slice(),
            counter_hv: PpuCounter::default(),
            version: 2,
            counter: Counter::default(),
            status: Status::default(),
            io: Io::default(),
            alu: Alu::default(),
            channels: Default::default(),
            overclocking: Overclocking::default(),
        }
    }
}

impl Cpu {
    #[inline(always)]
    pub fn vcounter(&self) -> u32 {
        self.counter_hv.vcounter()
    }
    #[inline(always)]
    pub fn hcounter(&self) -> u32 {
        self.counter_hv.hcounter()
    }
    #[inline(always)]
    pub fn hdot(&self) -> u32 {
        self.counter_hv.hdot()
    }
    #[inline(always)]
    pub fn pio(&self) -> u8 {
        self.io.pio
    }
    #[inline(always)]
    pub fn refresh(&self) -> bool {
        self.status.dram_refresh == 1
    }
    //DMA clock divider
    #[inline(always)]
    pub fn dma_counter(&self) -> u32 {
        self.counter.cpu & 7
    }
    //joypad auto-poll clock divider
    #[inline(always)]
    pub fn joypad_counter(&self) -> u32 {
        self.counter.cpu & 127
    }
    pub fn view(&self) -> ppu::CpuView {
        ppu::CpuView { hcounter: self.hcounter(), vcounter: self.vcounter(), hdot: self.hdot(), pio: self.io.pio }
    }
}

impl System {
    // ---------------------------------------------------------------- cpu.cpp

    pub(crate) fn synchronize_smp(&mut self) {
        if self.smp.clock < 0 {
            if self.strict.active {
                return self.strict_resume(crate::bsnes_state::Thread::Smp);
            }
            self.sync_resumed |= self.frame_events > 0;
            self.smp.run();
        }
    }

    pub(crate) fn synchronize_ppu(&mut self) {
        if self.ppu.clock() < 0 {
            if self.strict.active {
                return self.strict_resume(crate::bsnes_state::Thread::Ppu);
            }
            self.sync_resumed |= self.frame_events > 0;
            self.ppu.run();
        }
    }

    /// CPU::main()
    pub(crate) fn cpu_main(&mut self) {
        if self.cpu.r.wai {
            return self.instruction_wait();
        }
        if self.cpu.r.stp {
            return self.instruction_stop();
        }
        if !self.cpu.status.interrupt_pending {
            return self.instruction();
        }

        if self.cpu.status.nmi_pending {
            self.cpu.status.nmi_pending = false;
            self.cpu.r.vector = if self.cpu.r.e { 0xfffa } else { 0xffea };
            return self.interrupt();
        }

        if self.cpu.status.irq_pending {
            self.cpu.status.irq_pending = false;
            self.cpu.r.vector = if self.cpu.r.e { 0xfffe } else { 0xffee };
            return self.interrupt();
        }

        if self.cpu.status.reset_pending {
            self.cpu.status.reset_pending = false;
            for _ in 0..22 {
                self.step(6, false); //step(132);
            }
            self.cpu.r.vector = 0xfffc;
            return self.interrupt();
        }

        self.cpu.status.interrupt_pending = false;
    }

    /// CPU::power()
    pub(crate) fn cpu_power(&mut self, reset: bool) {
        Wdc65816::power(self);
        self.cpu.version = self.config.cpu_version.clamp(1, 2);
        self.cpu.counter_hv.reset(self.ntsc());

        if !reset {
            let mut wram = std::mem::take(&mut self.cpu.wram);
            self.random.array(&mut wram);
            self.cpu.wram = wram;
        }

        if self.config.hotfixes {
            //Dirt Racer (Europe) relies on uninitialized memory containing certain values to boot without freezing.
            if self.cart.header_title() == "DIRT RACER" {
                self.cpu.wram.fill(0xff);
            }
        }

        for ch in self.cpu.channels.iter_mut() {
            *ch = Channel::default();
        }

        self.cpu.counter = Counter::default();
        self.cpu.io = Io::default();
        self.cpu.alu = Alu::default();

        let version = self.cpu.version;
        self.cpu.status = Status::default();
        self.cpu.status.auto_joypad_counter = 33;
        self.cpu.status.dram_refresh_position = if version == 1 { 530 } else { 538 };
        let dc = self.cpu.dma_counter();
        self.cpu.status.hdma_setup_position = if version == 1 { 12 + 8 - dc } else { 12 + dc };
        self.cpu.status.hdma_position = 1104;
        self.cpu.status.reset_pending = true;
        self.cpu.status.interrupt_pending = true;
    }

    // ---------------------------------------------------------------- timing.cpp

    #[inline(always)]
    fn step_once(&mut self) {
        self.cpu.counter.cpu = self.cpu.counter.cpu.wrapping_add(2);
        let interlace = self.ppu.interlace();
        if self.cpu.counter_hv.tick(interlace) {
            self.cpu_scanline();
        }
        if self.cpu.hcounter() & 2 != 0 {
            self.nmi_poll();
            self.irq_poll();
        }
        if self.cpu.joypad_counter() == 0 {
            self.joypad_edge();
        }
    }

    /// CPU::step<Clocks, Synchronize>()
    #[inline(always)]
    pub(crate) fn step(&mut self, clocks: u32, synchronize: bool) {
        self.coprocessor_step_cpu(clocks);

        if self.cpu.overclocking.target != 0 && self.step_overclocked(clocks) {
            if synchronize {
                if self.config.coprocessor_delayed_sync {
                    return;
                }
                self.synchronize_coprocessors();
            }
            return;
        }

        let mut n = clocks;
        while n >= 2 {
            self.step_once();
            n -= 2;
        }

        self.smp.clock -= clocks as i64 * self.smp_frequency as i64;
        self.ppu.sub_clock(clocks as i64);
        self.coprocessor_step_cpu_late(clocks);

        if self.cpu.status.dram_refresh == 0 && self.cpu.hcounter() >= self.cpu.status.dram_refresh_position {
            self.step_dram_refresh();
        }

        if !self.cpu.status.hdma_setup_triggered && self.cpu.hcounter() >= self.cpu.status.hdma_setup_position {
            self.step_hdma_setup();
        }

        if !self.cpu.status.hdma_triggered && self.cpu.hcounter() >= self.cpu.status.hdma_position {
            self.step_hdma_trigger();
        }

        if synchronize {
            if self.config.coprocessor_delayed_sync {
                return;
            }
            self.synchronize_coprocessors();
        }
    }

    // The rare parts of step() live out of line: step() is inlined into every bus access, so
    // only the per-cycle work stays in the hot code.

    /// Overclocked extra scanline time: true while the CPU's clocks are being swallowed.
    #[cold]
    #[inline(never)]
    fn step_overclocked(&mut self, clocks: u32) -> bool {
        self.cpu.overclocking.counter += clocks;
        self.cpu.overclocking.counter < self.cpu.overclocking.target
    }

    /// DRAM refresh, once per scanline.
    #[cold]
    #[inline(never)]
    fn step_dram_refresh(&mut self) {
        //note: pattern should technically be 5-3, 5-3, 5-3, 5-3, 5-3 per logic analyzer
        //result averages out the same as no coprocessor polls refresh() at > frequency()/2
        for _ in 0..5 {
            self.cpu.status.dram_refresh = 1;
            self.step(6, false);
            self.cpu.status.dram_refresh = 2;
            self.step(2, false);
            self.alu_edge();
        }
    }

    #[cold]
    #[inline(never)]
    fn step_hdma_setup(&mut self) {
        self.cpu.status.hdma_setup_triggered = true;
        self.hdma_reset();
        if self.hdma_enable() {
            self.cpu.status.hdma_pending = true;
            self.cpu.status.hdma_mode = false;
        }
    }

    #[cold]
    #[inline(never)]
    fn step_hdma_trigger(&mut self) {
        self.cpu.status.hdma_triggered = true;
        if self.hdma_active() {
            self.cpu.status.hdma_pending = true;
            self.cpu.status.hdma_mode = true;
        }
    }

    /// called by ppu.tick() when Hcounter=0
    fn cpu_scanline(&mut self) {
        debug_assert_eq!(self.cart.chips.clocked, self.cart.chips.any_clocked(), "chips changed after power-on");
        //forcefully sync S-CPU to other processors, in case chips are not communicating
        self.synchronize_smp();
        self.synchronize_ppu();
        self.synchronize_coprocessors();

        let version = self.cpu.version;
        if self.cpu.vcounter() == 0 {
            //HDMA setup triggers once every frame
            let dc = self.cpu.dma_counter();
            self.cpu.status.hdma_setup_position = if version == 1 { 12 + 8 - dc } else { 12 + dc };
            self.cpu.status.hdma_setup_triggered = false;
            self.cpu.status.auto_joypad_counter = 33; //33 = inactive
        }

        //DRAM refresh occurs once every scanline
        if version == 2 {
            self.cpu.status.dram_refresh_position = 530 + 8 - self.cpu.dma_counter();
        }
        self.cpu.status.dram_refresh = 0;

        //HDMA triggers once every visible scanline
        if self.cpu.vcounter() < self.ppu.vdisp() {
            self.cpu.status.hdma_position = 1104;
            self.cpu.status.hdma_triggered = false;
        }

        //overclocking
        let ntsc = self.ntsc();
        if self.cpu.vcounter() == if ntsc { 261 } else { 311 } {
            self.cpu.overclocking.counter = 0;
            self.cpu.overclocking.target = 0;
            let overclock = self.config.cpu_overclock as f64 / 100.0;
            if overclock > 1.0 {
                let clocks = (if ntsc { 262 } else { 312 }) * 1364;
                self.cpu.overclocking.target = (clocks as f64 * overclock - clocks as f64) as u32;
            }
        }

        //handle video frame events from the CPU core to prevent a race condition between
        //games polling inputs during NMI and the PPU thread not being 100% synchronized.
        if self.cpu.vcounter() == self.ppu.vdisp() {
            self.controller_latch_gun(); //light guns
            self.synchronize_ppu();
            self.ppu.flush_lines();
            self.frame_events += 1; //scheduler.leave(Event::Frame)
            self.sync_resumed = false;
            self.on_frame_event();
            if self.strict.armed {
                //replaying for a Strict save: the host handles the frame, then runToSaveStrict
                //starts while this instruction is suspended here
                self.strict_on_frame_event();
            }
        }
    }

    #[inline(always)]
    pub(crate) fn alu_edge(&mut self) {
        if self.cpu.alu.mpyctr != 0 || self.cpu.alu.divctr != 0 {
            self.alu_edge_busy();
        }
    }

    /// A multiplication or division is in progress: one shift step per CPU cycle.
    #[inline(never)]
    fn alu_edge_busy(&mut self) {
        let alu = &mut self.cpu.alu;
        let io = &mut self.cpu.io;
        if alu.mpyctr != 0 {
            alu.mpyctr -= 1;
            if io.rddiv & 1 != 0 {
                io.rdmpy = io.rdmpy.wrapping_add(alu.shift as u16);
            }
            io.rddiv >>= 1;
            alu.shift <<= 1;
        }

        if alu.divctr != 0 {
            alu.divctr -= 1;
            io.rddiv <<= 1;
            alu.shift >>= 1;
            if io.rdmpy as u32 >= alu.shift {
                io.rdmpy = (io.rdmpy as u32).wrapping_sub(alu.shift) as u16;
                io.rddiv |= 1;
            }
        }
    }

    #[inline(always)]
    pub(crate) fn dma_edge(&mut self) {
        let st = &self.cpu.status;
        if st.dma_active || st.dma_pending || st.hdma_pending {
            self.dma_edge_pending();
        }
    }

    #[inline(never)]
    fn dma_edge_pending(&mut self) {
        //H/DMA pending && DMA inactive?
        //.. Run one full CPU cycle
        //.. HDMA pending && HDMA enabled ? DMA sync + HDMA run
        //.. DMA pending && DMA enabled ? DMA sync + DMA run
        //.... HDMA during DMA && HDMA enabled ? DMA sync + HDMA run
        //.. Run one bus CPU cycle
        //.. CPU sync

        if self.cpu.status.dma_active {
            if self.cpu.status.hdma_pending {
                self.cpu.status.hdma_pending = false;
                if self.hdma_enable() {
                    if !self.dma_enable() {
                        self.cpu.counter.dma = 8 - self.cpu.dma_counter();
                        let c = self.cpu.counter.dma;
                        self.step_n(c);
                    }
                    if !self.cpu.status.hdma_mode {
                        self.hdma_setup();
                    } else {
                        self.hdma_run();
                    }
                    if !self.dma_enable() {
                        let cc = self.cpu.status.clock_count;
                        let c = cc - self.cpu.counter.dma % cc;
                        self.step_n(c);
                        self.cpu.status.dma_active = false;
                    }
                }
            }

            if self.cpu.status.dma_pending {
                self.cpu.status.dma_pending = false;
                if self.dma_enable() {
                    self.cpu.counter.dma = 8 - self.cpu.dma_counter();
                    let c = self.cpu.counter.dma;
                    self.step_n(c);
                    self.dma_run();
                    let cc = self.cpu.status.clock_count;
                    let c = cc - self.cpu.counter.dma % cc;
                    self.step_n(c);
                    self.cpu.status.dma_active = false;
                }
            }
        }

        if !self.cpu.status.dma_active && (self.cpu.status.dma_pending || self.cpu.status.hdma_pending) {
            self.cpu.status.dma_active = true;
        }
    }

    /// CPU::step(uint clocks): synchronizing step of an arbitrary (even) clock count.
    fn step_n(&mut self, clocks: u32) {
        match clocks {
            2 | 4 | 6 | 8 | 10 | 12 => self.step(clocks, true),
            _ => {}
        }
    }

    /// called every 128 clocks from inside step_once()
    fn joypad_edge(&mut self) {
        let vdisp = self.ppu.vdisp();
        let st = &mut self.cpu.status;
        let h = self.cpu.counter_hv.hcounter();
        if self.cpu.counter_hv.vcounter() == vdisp && (self.cpu.counter.cpu & 255) == 0 && (130..=384).contains(&h) {
            //begin new polling sequence
            st.auto_joypad_counter = 0;
        } else {
            //stop after polling has been completed for this frame
            if st.auto_joypad_counter >= 33 {
                return;
            }
            st.auto_joypad_counter += 1;
        }

        if self.cpu.status.auto_joypad_counter == 0 {
            //latch controller states on the first polling cycle
            self.cpu.status.auto_joypad_latch = self.cpu.io.auto_joypad_poll;
            let l = self.cpu.status.auto_joypad_latch | self.cpu.status.cpu_latch;
            self.controller_latch(l);
            if self.cpu.io.auto_joypad_poll {
                //shift registers are cleared to zero at start of auto-joypad polling
                self.cpu.io.joy1 = 0;
                self.cpu.io.joy2 = 0;
                self.cpu.io.joy3 = 0;
                self.cpu.io.joy4 = 0;
            }
        }

        if self.cpu.status.auto_joypad_counter == 1 {
            //release latch and begin reading on the second cycle
            self.cpu.status.auto_joypad_latch = false;
            let l = self.cpu.status.auto_joypad_latch | self.cpu.status.cpu_latch;
            self.controller_latch(l);
        }

        if self.cpu.status.auto_joypad_counter != 1 && !self.cpu.io.auto_joypad_poll {
            // if auto-joypad polling is disabled at this point skip the rest of the polling
            self.cpu.status.auto_joypad_counter = 33;
            return;
        }

        if self.cpu.status.auto_joypad_counter >= 2 {
            //sixteen bits are shifted into joy{1-4}, one bit per 256 clocks
            //the bits are read on one 128-clock cycle and written on the next
            if self.cpu.status.auto_joypad_counter & 1 == 0 {
                self.cpu.status.auto_joypad_port1 = self.controller_data(0);
                self.cpu.status.auto_joypad_port2 = self.controller_data(1);
            } else {
                let p1 = self.cpu.status.auto_joypad_port1;
                let p2 = self.cpu.status.auto_joypad_port2;
                let io = &mut self.cpu.io;
                io.joy1 = io.joy1 << 1 | (p1 & 1) as u16;
                io.joy2 = io.joy2 << 1 | (p2 & 1) as u16;
                io.joy3 = io.joy3 << 1 | (p1 >> 1 & 1) as u16;
                io.joy4 = io.joy4 << 1 | (p2 >> 1 & 1) as u16;
            }
        }
    }

    // ---------------------------------------------------------------- irq.cpp

    //nmiPoll() and irqPoll() are called once every four clock cycles;
    //as NMI steps by scanlines (divisible by 4) and IRQ by PPU 4-cycle dots.
    #[inline(always)]
    fn nmi_poll(&mut self) {
        let vdisp = self.ppu.vdisp();
        let st = &mut self.cpu.status;
        //NMI hold
        if st.nmi_hold && self.cpu.io.nmi_enable {
            st.nmi_hold = false;
            st.nmi_transition = true;
        } else {
            st.nmi_hold = false; // boolean::lower() always clears
        }

        //NMI test
        let valid = self.cpu.counter_hv.vcounter_at(2) >= vdisp;
        if st.nmi_valid != valid {
            st.nmi_valid = valid;
            st.nmi_line = st.nmi_valid;
            if st.nmi_line {
                st.nmi_hold = true; //hold /NMI for four cycles
            }
        }
    }

    #[inline(always)]
    fn irq_poll(&mut self) {
        let c = &self.cpu.counter_hv;
        let io = &self.cpu.io;
        let st = &mut self.cpu.status;
        //IRQ hold
        st.irq_hold = false;
        if !io.irq_enable {
            //nothing can raise: the test below would only clear irq_valid
            st.irq_valid = false;
            return;
        }
        if st.irq_line {
            st.irq_transition = true;
        }

        //IRQ test
        let mut vtime = c.vcounter_at(10);
        if c.vcounter() == 0 && c.hcounter() == 6 {
            vtime = 0;
        }
        //H=0 is held for two polls, so HTIME=0 (stored as 4) matches one poll earlier than HTIME>=1
        let htime = c.hcounter_at(if io.htime == 4 { 6 } else { 10 });
        let raise = io.irq_enable && (!io.virq_enable || vtime == io.vtime) && (!io.hirq_enable || htime == io.htime);
        // boolean::raise(): true only on a 0->1 transition
        let raised = !st.irq_valid && raise;
        st.irq_valid = raise;
        if raised {
            st.irq_line = true;
            st.irq_hold = true; //hold /IRQ for four cycles
        }
    }

    pub(crate) fn nmitimen_update(&mut self, data: u8) {
        let io = &mut self.cpu.io;
        let st = &mut self.cpu.status;
        io.hirq_enable = data & 0x10 != 0;
        io.virq_enable = data & 0x20 != 0;
        io.irq_enable = io.hirq_enable || io.virq_enable;

        if io.virq_enable && !io.hirq_enable && st.irq_line {
            st.irq_transition = true;
        } else if !io.irq_enable {
            st.irq_line = false;
            st.irq_transition = false;
        }

        let new_nmi = data & 0x80 != 0;
        let raised = !io.nmi_enable && new_nmi;
        io.nmi_enable = new_nmi;
        if raised && st.nmi_line {
            st.nmi_transition = true;
        }

        st.irq_lock = true;
    }

    pub(crate) fn rdnmi(&mut self) -> bool {
        let st = &mut self.cpu.status;
        let result = st.nmi_line;
        if !st.nmi_hold {
            st.nmi_line = false;
        }
        result
    }

    pub(crate) fn timeup(&mut self) -> bool {
        let st = &mut self.cpu.status;
        let result = st.irq_line;
        if !st.irq_hold {
            st.irq_line = false;
            st.irq_transition = false;
        }
        result
    }

    #[inline(always)]
    fn nmi_test(&mut self) -> bool {
        if !self.cpu.status.nmi_transition {
            return false;
        }
        self.cpu.status.nmi_transition = false;
        self.cpu.r.wai = false;
        true
    }

    #[inline(always)]
    fn irq_test(&mut self) -> bool {
        if !self.cpu.status.irq_transition && !self.cpu.r.irq {
            return false;
        }
        self.cpu.status.irq_transition = false;
        self.cpu.r.wai = false;
        !self.cpu.r.p.i
    }

    // ---------------------------------------------------------------- memory.cpp

    #[inline(always)]
    fn cpu_read(&mut self, address: u32) -> u8 {
        let address = address & 0xff_ffff;
        if address & 0x408000 != 0 {
            if address & 0x800000 != 0 && self.cpu.io.fast_rom {
                self.cpu.status.clock_count = 6;
                self.dma_edge();
                self.cpu.r.mar = address;
                self.step(2, true);
            } else {
                self.cpu.status.clock_count = 8;
                self.dma_edge();
                self.cpu.r.mar = address;
                self.step(4, true);
            }
        } else if (address.wrapping_add(0x6000)) & 0x4000 != 0 {
            self.cpu.status.clock_count = 8;
            self.dma_edge();
            self.cpu.r.mar = address;
            self.step(4, true);
        } else if (address.wrapping_sub(0x4000)) & 0x7e00 != 0 {
            self.cpu.status.clock_count = 6;
            self.dma_edge();
            self.cpu.r.mar = address;
            self.step(2, true);
        } else {
            self.cpu.status.clock_count = 12;
            self.dma_edge();
            self.cpu.r.mar = address;
            self.step(8, true);
        }

        self.cpu.status.irq_lock = false;
        let mdr = self.cpu.r.mdr;
        let data = self.bus_read(address, mdr);
        self.step(4, false);
        self.alu_edge();
        //$00-3f,80-bf:4000-43ff reads are internal to CPU, and do not update the MDR
        if (address & 0x40fc00) != 0x4000 {
            self.cpu.r.mdr = data;
        }
        data
    }

    #[inline(always)]
    fn cpu_write(&mut self, address: u32, data: u8) {
        let address = address & 0xff_ffff;
        self.alu_edge();

        if address & 0x408000 != 0 {
            if address & 0x800000 != 0 && self.cpu.io.fast_rom {
                self.cpu.status.clock_count = 6;
                self.dma_edge();
                self.cpu.r.mar = address;
                self.step(6, true);
            } else {
                self.cpu.status.clock_count = 8;
                self.dma_edge();
                self.cpu.r.mar = address;
                self.step(8, true);
            }
        } else if (address.wrapping_add(0x6000)) & 0x4000 != 0 {
            self.cpu.status.clock_count = 8;
            self.dma_edge();
            self.cpu.r.mar = address;
            self.step(8, true);
        } else if (address.wrapping_sub(0x4000)) & 0x7e00 != 0 {
            self.cpu.status.clock_count = 6;
            self.dma_edge();
            self.cpu.r.mar = address;
            self.step(6, true);
        } else {
            self.cpu.status.clock_count = 12;
            self.dma_edge();
            self.cpu.r.mar = address;
            self.step(12, true);
        }

        self.cpu.status.irq_lock = false;
        self.cpu.r.mdr = data;
        self.bus_write(address, data);
    }
}

impl Wdc65816 for System {
    #[inline(always)]
    fn regs(&self) -> &Registers {
        &self.cpu.r
    }
    #[inline(always)]
    fn regs_mut(&mut self) -> &mut Registers {
        &mut self.cpu.r
    }

    // One bus cycle is one call: the cycle bodies (with step() expanded for their fixed clock
    // counts) exist once each instead of once per use in every opcode.
    #[inline(never)]
    fn idle(&mut self) {
        self.cpu.status.clock_count = 6;
        self.dma_edge();
        self.step(6, false);
        self.cpu.status.irq_lock = false;
        self.alu_edge();
    }

    #[inline(never)]
    fn read(&mut self, addr: u32) -> u8 {
        self.cpu_read(addr)
    }

    #[inline(never)]
    fn write(&mut self, addr: u32, data: u8) {
        self.cpu_write(addr, data)
    }

    //used to test for NMI/IRQ, which can trigger on the edge of every opcode.
    //test one cycle early to simulate two-stage pipeline of the 65816 CPU.
    //
    //status.irqLock is used to simulate hardware delay before interrupts can
    //trigger during certain events (immediately after DMA, writes to $4200, etc)
    #[inline(always)]
    fn last_cycle(&mut self) {
        if !self.cpu.status.irq_lock {
            if self.nmi_test() {
                self.cpu.status.nmi_pending = true;
                self.cpu.status.interrupt_pending = true;
            }
            if self.irq_test() {
                self.cpu.status.irq_pending = true;
                self.cpu.status.interrupt_pending = true;
            }
        }
    }

    #[inline(always)]
    fn interrupt_pending(&self) -> bool {
        self.cpu.status.interrupt_pending
    }

    /// The frame event (bsnes scheduler.leave) interrupts WAI/STP loops.
    #[inline(always)]
    fn synchronizing(&self) -> bool {
        self.frame_events > 0
    }

    fn read_disassembler(&mut self, addr: u32) -> u8 {
        let mdr = self.cpu.r.mdr;
        self.bus_peek(addr, mdr)
    }
}

