//! Save states in C++ bsnes's own format (v115, `Emulator::SerializerVersion` "115.1",
//! synchronized states as target-bsnes writes them), so `.bst` files can be exchanged with it.
//! Port of `System::serialize(synchronize = true)` / `unserialize` and the chips' `serialize()`
//! (see `savestate::bsnes` for the field encoding).
//!
//! Each chip's layout lives next to the others of its group: `accurate_ppu` (the cycle-based
//! PPU), `coprocessors_a` (SA-1, SuperFX, MSU-1, Super Game Boy) and `coprocessors_b` (the DSP /
//! Cx4 / ARM / RTC / decompression / BS-X / Sufami Turbo chips). A configuration whose layout
//! isn't implemented keeps using this port's own format ([`System::serialize`]).

mod accurate_ppu;
mod coprocessors_a;
mod coprocessors_b;

use crate::system::System;
use savestate::bsnes::Stream;

/// bsnes's `runToSaveStrict` as it runs here: the threads it can resume and the scheduler state.
#[derive(Default, Debug)]
pub(crate) struct Strict {
    /// the synchronizing scheduler is running (threads leave at the top of their loops)
    pub active: bool,
    /// the frame-end instruction is being replayed; the save starts at its frame event
    pub armed: bool,
    /// `scheduler.desynchronized`
    desync: bool,
    /// the stage (0 SMP, 1 CPU, 2 SMP, 3 PPU, 4 ICD) whose `synchronize()` entered the CPU
    lambda: u8,
    /// the PPU / ICD thread left at the top of its loop (else it yielded after its last step)
    ppu_at_top: bool,
    icd_at_top: bool,
    sa1_at_top: bool,
    superfx_at_top: bool,
    /// runToSaveFast's synchronize(thread) stage instead of runToSaveStrict
    fast: bool,
    /// the runToSaveFast stage (index into `fast_threads()`) whose synchronize() runs
    stage: usize,
    /// the state, when the save point is reached with the CPU inside an instruction
    saved: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Thread {
    Smp,
    Ppu,
    Icd,
    Sa1,
    SuperFx,
}

/// "BST1"
const SIGNATURE: u32 = 0x3154_5342;
/// bsnes `Emulator::SerializerVersion`
pub const VERSION: &str = "115.1";
const HEADER_SIZE: usize = 4 + 4 + 16 + 512 + 1 + 1;

/// Is `data` a bsnes-format state (any version)?
pub fn is_bsnes_state(data: &[u8]) -> bool {
    data.len() >= HEADER_SIZE && u32::from_le_bytes(data[0..4].try_into().unwrap()) == SIGNATURE && data[8..24].iter().all(|&b| b == 0 || b.is_ascii_graphic())
        && data[8].is_ascii_digit()
}

impl System {
    /// Why this system can't use bsnes's state format, if it can't.
    pub fn bsnes_state_unsupported(&self) -> Option<String> {
        if !self.ppu.is_fast() && !accurate_ppu::SUPPORTED {
            return Some("bsnes-format states for the accurate PPU aren't implemented".into());
        }
        let h = &self.cart.has;
        let chips: [(bool, bool, &str); 23] = [
            (h.icd, coprocessors_a::ICD, "Super Game Boy"),
            (h.mcc, coprocessors_b::MCC, "BS-X MCC"),
            (h.dip, coprocessors_b::DIP, "DIP switches"),
            (h.event, coprocessors_b::EVENT, "Event"),
            (h.sa1, coprocessors_a::SA1, "SA-1"),
            (h.superfx, coprocessors_a::SUPERFX, "SuperFX"),
            (h.armdsp, coprocessors_b::ARMDSP, "ARM DSP"),
            (h.hitachidsp, coprocessors_b::HITACHIDSP, "Hitachi DSP"),
            (h.necdsp, coprocessors_b::NECDSP, "NEC DSP"),
            (h.epsonrtc, coprocessors_b::EPSONRTC, "Epson RTC"),
            (h.sharprtc, coprocessors_b::SHARPRTC, "Sharp RTC"),
            (h.spc7110, coprocessors_b::SPC7110, "SPC7110"),
            (h.sdd1, coprocessors_b::SDD1, "S-DD1"),
            (h.obc1, coprocessors_b::OBC1, "OBC1"),
            (h.msu1, coprocessors_a::MSU1, "MSU-1"),
            (h.cx4, coprocessors_b::CX4, "Cx4"),
            (h.dsp1, coprocessors_b::DSP1, "DSP-1"),
            (h.dsp2, coprocessors_b::DSP2, "DSP-2"),
            (h.dsp4, coprocessors_b::DSP4, "DSP-4"),
            (h.st0010, coprocessors_b::ST0010, "ST-0010"),
            (h.bs_memory_slot, coprocessors_b::BSMEMORY, "BS Memory"),
            (h.sufami_turbo_slot_a, coprocessors_b::SUFAMITURBO, "Sufami Turbo"),
            (h.sufami_turbo_slot_b, coprocessors_b::SUFAMITURBO, "Sufami Turbo"),
        ];
        for (present, supported, name) in chips {
            if present && !supported {
                return Some(format!("bsnes-format states for the {} aren't implemented", name));
            }
        }
        None
    }

    /// bsnes `System::serialize(true)`: run the threads to their synchronization points, then
    /// write the header and every component.
    pub fn serialize_bsnes(&mut self) -> Result<Vec<u8>, String> {
        if let Some(why) = self.bsnes_state_unsupported() {
            return Err(why);
        }
        self.run_to_save();
        if let Some(data) = self.strict.saved.take() {
            return Ok(data);
        }
        Ok(self.bsnes_state_bytes())
    }

    /// The header and every component, as they are now.
    fn bsnes_state_bytes(&mut self) -> Vec<u8> {
        let mut s = Stream::saver();
        self.bsnes_header(&mut s, 0);
        self.serialize_all_bsnes(&mut s);
        let mut data = s.into_bytes();
        let size = data.len() as u32;
        data[4..8].copy_from_slice(&size.to_le_bytes());
        data
    }

    /// bsnes `System::unserialize`: checks the header, powers on, then loads every component.
    pub fn unserialize_bsnes(&mut self, data: &[u8]) -> Result<(), String> {
        if let Some(why) = self.bsnes_state_unsupported() {
            return Err(why);
        }
        if data.len() < HEADER_SIZE || u32::from_le_bytes(data[0..4].try_into().unwrap()) != SIGNATURE {
            return Err("not a save state".into());
        }
        let size = u32::from_le_bytes(data[4..8].try_into().unwrap()) as usize;
        let end = data[8..24].iter().position(|&b| b == 0).unwrap_or(16);
        let version = String::from_utf8_lossy(&data[8..8 + end]).into_owned();
        if version != VERSION {
            return Err(format!("save state is from bsnes {}, expected {}", version, VERSION));
        }
        let synchronize = data[8 + 16 + 512] != 0;
        let fast_ppu = data[8 + 16 + 512 + 1] != 0;
        if !synchronize {
            return Err("save state holds bsnes thread stacks (unsynchronized), which can't be restored here".into());
        }
        if fast_ppu != self.ppu.is_fast() {
            return Err("save state was made with a different PPU setting".into());
        }
        let expected = self.bsnes_state_size();
        if size != expected || data.len() < size {
            return Err(format!("save state is {} bytes, this game's states are {}", size, expected));
        }
        let backup = self.serialize();
        self.power(false);
        let mut s = Stream::loader(&data[HEADER_SIZE..size]);
        self.serialize_all_bsnes(&mut s);
        if s.overrun() || s.size() != size - HEADER_SIZE {
            self.unserialize(&backup).expect("restoring the pre-load state cannot fail");
            return Err("save state is truncated".into());
        }
        let mut discard = Vec::new();
        self.smp.take_samples(&mut discard);
        Ok(())
    }

    /// bsnes `serializeInit(true)`: the exact size of this game's states.
    pub fn bsnes_state_size(&mut self) -> usize {
        // a dry run: save into a scratch stream (doesn't change the system: every field is read)
        let mut s = Stream::saver();
        self.bsnes_header(&mut s, 0);
        self.serialize_all_bsnes(&mut s);
        s.size()
    }

    fn bsnes_header(&mut self, s: &mut Stream, size: u32) {
        s.constant(SIGNATURE as u64, 4);
        s.constant(size as u64, 4);
        let mut version = [0u8; 16];
        version[..VERSION.len()].copy_from_slice(VERSION.as_bytes());
        s.bytes(&mut version);
        s.pad(512); //description
        s.constant(1, 1); //synchronize
        s.constant(self.ppu.is_fast() as u64, 1);
    }

    /// bsnes `System::runToSave`: the CPU is already between instructions after `run_frame`
    /// and the SMP always stops between instructions; the PPU and the coprocessors are taken to
    /// the top of their main loops (`synchronize(thread)` for each).
    fn run_to_save(&mut self) {
        if self.cart.has.icd {
            //"fast serialization corrupts the Super Game Boy implementation"
            return self.run_to_save_strict();
        }
        //runToSaveFast, first loop: the CPU finishes its main() (run_frame already finished the
        //instruction the frame event fell in). A WAI left because the scheduler is synchronizing
        //runs instructionWait()'s trailing idle(). If any thread was resumed meanwhile
        //(scheduler.desynchronized), the CPU leaves desynchronized and is entered again for
        //another main(), until one ends synchronized.
        if self.cpu.r.wai {
            self.frame_events += 1;
            wdc65816::Wdc65816::idle(self);
            self.frame_events -= 1;
        }
        self.run_cpu_while_desynchronized();
        if self.fast_engine_supported() {
            return self.run_to_save_fast();
        }
        //synchronize(smp): an instruction stopped at a CPU I/O port access is finished
        self.smp.finish_port_access();
        match &mut self.ppu {
            crate::video::Ppu::Fast(p) => {
                //synchronize(ppu): a pending second half of PPU::main ends with a step() whose
                //synchronizeCPU() resumes the CPU if the PPU is then ahead of it
                if p.run_to_save() && p.clock >= 0 {
                    self.resume_cpu_while_synchronizing();
                }
            }
            crate::video::Ppu::Accurate(p) => {
                if accurate_ppu::run_to_save(p) {
                    self.resume_cpu_while_synchronizing();
                }
            }
        }
        coprocessors_a::run_to_save(self);
        coprocessors_b::run_to_save(self);
    }

    /// bsnes `System::runToSaveStrict` (Super Game Boy carts): synchronize the SMP, the CPU, the
    /// SMP again, the PPU and the ICD; whenever one of them leaves the scheduler desynchronized,
    /// start over. bsnes starts it with the CPU thread inside the instruction the frame event
    /// fell in, so the frame is re-run from the state kept at its start (`run_frame`) and that
    /// instruction replayed, the save starting at its frame event. A thread the CPU resumes
    /// runs to the top of its loop and leaves (the CPU stays inside its instruction while the
    /// scheduler goes on), or resumes the CPU back; this is emulated inline.
    fn run_to_save_strict(&mut self) {
        let (snapshot, mains) = match self.frame_snapshot.take() {
            Some(s) if self.ppu.is_fast() && self.frame_snapshot_mains > 0 => (s, self.frame_snapshot_mains),
            _ => return self.run_to_save_strict_approx(),
        };
        if self.unserialize(&snapshot).is_err() {
            return self.run_to_save_strict_approx();
        }
        //the frame up to the instruction the frame event falls in, as it ran
        let frame_events = self.frame_events;
        self.frame_events = 0;
        for _ in 1..mains {
            self.cpu_main();
        }
        self.strict = Strict { armed: true, ..Default::default() };
        //the frame-end instruction: up to the frame event as when it first ran
        self.cpu_main();
        self.strict_cpu_main_ended();
        self.strict = Strict::default();
        if let crate::video::Ppu::Fast(p) = &mut self.ppu {
            p.sync_hold = false;
        }
        self.frame_events = frame_events;
    }

    /// The frame event of the replayed instruction: bsnes's host runs `frameEvent()`, then
    /// `runToSaveStrict` with this CPU instruction suspended.
    pub(crate) fn strict_on_frame_event(&mut self) {
        self.strict.armed = false;
        self.strict.active = true;
        if let crate::video::Ppu::Fast(p) = &mut self.ppu {
            p.sync_hold = true;
        }
        //(the frame event itself already ran frameEvent())
        self.strict_stages(0, true);
    }

    /// The CPU instruction resumes `thread` (behind it) while the scheduler synchronizes.
    pub(crate) fn strict_resume(&mut self, thread: Thread) {
        if self.strict.fast {
            return self.fast_resume(thread);
        }
        self.strict.desync = true;
        if self.strict_run_thread(thread) {
            //it resumed the CPU back
            return;
        }
        //it left at the top of its loop: the synchronize() in progress fails; runToSaveStrict
        //starts over until it enters the CPU again
        self.strict.desync = false;
        self.strict_stages(0, true);
    }

    /// Enter a thread (not the CPU): true if it resumed the CPU, false if it left at the top
    /// of its loop.
    fn strict_run_thread(&mut self, thread: Thread) -> bool {
        match thread {
            Thread::Smp => self.smp.synchronize_main(),
            Thread::Ppu => match &mut self.ppu {
                crate::video::Ppu::Fast(p) => {
                    let resumed = p.run_synchronizing(self.strict.ppu_at_top);
                    self.strict.ppu_at_top = !resumed;
                    resumed
                }
                crate::video::Ppu::Accurate(p) => {
                    let resumed = p.run_synchronizing(self.strict.ppu_at_top);
                    self.strict.ppu_at_top = !resumed;
                    resumed
                }
            },
            Thread::Sa1 => {
                let at_top = self.strict.sa1_at_top;
                let Some(s) = self.cart.chips.sa1.as_deref_mut() else { return false };
                let mut host = crate::coprocessor::sa1_host(&mut self.cpu);
                let resumed = s.sync_main(&mut host, at_top);
                self.strict.sa1_at_top = !resumed;
                resumed
            }
            Thread::SuperFx => {
                let at_top = self.strict.superfx_at_top;
                let Some(fx) = self.cart.chips.superfx.as_deref_mut() else { return false };
                let mut host = crate::coprocessor::superfx_host(&mut self.cpu);
                let resumed = fx.sync_main(&mut host, at_top);
                self.strict.superfx_at_top = !resumed;
                resumed
            }
            Thread::Icd => {
                let Some(i) = self.cart.chips.icd.as_deref_mut() else { return false };
                if self.strict.icd_at_top {
                    //ICD::main() ends with step() and synchronizeCPU()
                    i.main_once();
                    if i.clock >= 0 {
                        self.strict.icd_at_top = false;
                        return true;
                    }
                }
                self.strict.icd_at_top = true;
                false
            }
        }
    }

    /// runToSaveStrict from `stage` on. With the CPU inside an instruction (`cpu_mid`), returns
    /// when the CPU thread is entered again (false); otherwise runs the CPU's main()s itself
    /// and returns true after each one, false once all threads are synchronized.
    fn strict_stages(&mut self, mut stage: u8, cpu_mid: bool) -> bool {
        loop {
            let thread = match stage {
                0 | 2 => Thread::Smp,
                1 => {
                    self.strict.lambda = 1;
                    if cpu_mid {
                        return false;
                    }
                    self.strict_cpu_main();
                    return true;
                }
                3 => Thread::Ppu,
                4 if self.cart.has.icd => Thread::Icd,
                4 => {
                    stage = 5;
                    continue;
                }
                _ => return false,
            };
            if self.strict_run_thread(thread) {
                //the thread resumed the CPU: synchronize(thread) gets the CPU's leave()
                self.strict.desync = true;
                self.strict.lambda = stage;
                if cpu_mid {
                    return false;
                }
                self.strict_cpu_main();
                return true;
            }
            stage = if std::mem::take(&mut self.strict.desync) { 0 } else { stage + 1 };
        }
    }

    /// A CPU main() from the top of its loop (a WAI is left at once and runs its trailing
    /// idle()).
    fn strict_cpu_main(&mut self) {
        self.cpu_main();
        if self.cpu.r.wai {
            wdc65816::Wdc65816::idle(self);
        }
    }

    /// The CPU reached its `scheduler.synchronize()`: it leaves (desynchronized or not) to the
    /// `synchronize()` that entered it, and runToSaveStrict goes on.
    fn strict_cpu_main_ended(&mut self) {
        if self.cpu.r.wai {
            wdc65816::Wdc65816::idle(self);
        }
        loop {
            let next = if std::mem::take(&mut self.strict.desync) { 0 } else { self.strict.lambda + 1 };
            if !self.strict_stages(next, false) {
                break;
            }
        }
    }

    /// Can runToSaveFast's synchronize(thread) stage be emulated thread by thread (only
    /// threads with a synchronizing entry point)?
    fn fast_engine_supported(&self) -> bool {
        let h = &self.cart.has;
        !(h.icd || h.mcc || h.event || h.armdsp || h.hitachidsp || h.necdsp || h.epsonrtc || h.sharprtc
            || h.spc7110 || h.msu1 || h.bs_memory_slot)
    }

    /// runToSaveFast's `synchronize(thread)` for each thread, in bsnes's order.
    fn fast_threads(&self) -> Vec<Thread> {
        let mut v = vec![Thread::Smp, Thread::Ppu];
        if self.cart.has.sa1 {
            v.push(Thread::Sa1);
        }
        if self.cart.has.superfx {
            v.push(Thread::SuperFx);
        }
        v
    }

    fn set_sync_holds(&mut self, hold: bool) {
        match &mut self.ppu {
            crate::video::Ppu::Fast(p) => p.sync_hold = hold,
            crate::video::Ppu::Accurate(p) => p.sync_hold = hold,
        }
        if let Some(s) = self.cart.chips.sa1.as_deref_mut() {
            s.sync_hold = hold;
        }
        if let Some(s) = self.cart.chips.superfx.as_deref_mut() {
            s.sync_hold = hold;
        }
    }

    /// runToSaveFast after its first loop: `synchronize(thread)` for each thread. A thread
    /// runs from where it yielded; when it resumes the CPU, the CPU runs main()s until one ends
    /// synchronized. A thread the CPU resumes meanwhile that leaves at the top of its loop is
    /// entered again by the host, and when it then leaves synchronized, that synchronize()
    /// ends with the CPU still inside its instruction: the remaining stages (and the save)
    /// happen there, inline, and the instruction then goes on as the next frame's.
    fn run_to_save_fast(&mut self) {
        self.strict = Strict { active: true, fast: true, ..Default::default() };
        self.set_sync_holds(true);
        self.fast_stages(0, false);
        if self.strict.active {
            self.strict.active = false;
            self.strict.fast = false;
            self.set_sync_holds(false);
        }
    }

    fn fast_stages(&mut self, mut stage: usize, cpu_mid: bool) {
        let threads = self.fast_threads();
        'stages: loop {
            let Some(&thread) = threads.get(stage) else {
                if cpu_mid {
                    //the save point, inside a CPU instruction
                    self.strict.active = false;
                    self.strict.fast = false;
                    self.set_sync_holds(false);
                    let data = self.bsnes_state_bytes();
                    self.strict.saved = Some(data);
                }
                return;
            };
            let mut cpu_active = false;
            loop {
                if cpu_active {
                    self.strict.stage = stage;
                    if cpu_mid {
                        return;
                    }
                    loop {
                        self.fast_cpu_main();
                        if !self.strict.active {
                            return;
                        }
                        if !std::mem::take(&mut self.strict.desync) {
                            break;
                        }
                    }
                    //the CPU left synchronized to the synchronize() then in progress
                    stage = self.strict.stage + 1;
                    continue 'stages;
                }
                if self.strict_run_thread(thread) {
                    self.strict.desync = true;
                    cpu_active = true;
                    continue;
                }
                if std::mem::take(&mut self.strict.desync) {
                    continue;
                }
                stage += 1;
                continue 'stages;
            }
        }
    }

    /// A CPU main() from the top of its loop while the scheduler synchronizes.
    fn fast_cpu_main(&mut self) {
        self.frame_events += 1;
        self.cpu_main();
        //an inline save point switches back to running
        if self.strict.active && self.cpu.r.wai {
            wdc65816::Wdc65816::idle(self);
        }
        self.frame_events -= 1;
    }

    /// The CPU, inside an instruction, resumes `thread` while runToSaveFast synchronizes.
    fn fast_resume(&mut self, thread: Thread) {
        self.strict.desync = true;
        if self.strict_run_thread(thread) {
            return;
        }
        //it left desynchronized: the host enters it again until it resumes the CPU or leaves
        //synchronized, which ends the synchronize() in progress
        self.strict.desync = false;
        loop {
            if self.strict_run_thread(thread) {
                self.strict.desync = true;
                return;
            }
            if !std::mem::take(&mut self.strict.desync) {
                break;
            }
        }
        let next = self.strict.stage + 1;
        self.fast_stages(next, true);
    }

    /// bsnes `System::runToSaveStrict` without the frame-end instruction's replay (fallback):
    /// CPU, the SMP again, the PPU and each coprocessor; whenever one of them leaves the
    /// scheduler desynchronized, start over.
    fn run_to_save_strict_approx(&mut self) {
        //the CPU is inside the instruction the frame event fell in until its first synchronize
        let mut cpu_in_main = true;
        let resumed_cpu = |sys: &mut System, cpu_in_main: &mut bool| {
            //another thread resumed the CPU: it finishes its main() and leaves desynchronized
            sys.frame_events += 1;
            if !std::mem::take(cpu_in_main) {
                sys.cpu_main();
            }
            if sys.cpu.r.wai {
                wdc65816::Wdc65816::idle(sys);
            }
            sys.frame_events -= 1;
            sys.sync_resumed = false;
        };
        loop {
            //synchronize(smp)
            if self.smp.synchronize_main() {
                resumed_cpu(self, &mut cpu_in_main);
                continue;
            }
            //synchronize(cpu)
            self.frame_events += 1;
            if !std::mem::take(&mut cpu_in_main) {
                self.cpu_main();
            }
            if self.cpu.r.wai {
                wdc65816::Wdc65816::idle(self);
            }
            self.frame_events -= 1;
            if std::mem::take(&mut self.sync_resumed) {
                continue;
            }
            //synchronize(smp)
            if self.smp.synchronize_main() {
                resumed_cpu(self, &mut cpu_in_main);
                continue;
            }
            //synchronize(ppu)
            match &mut self.ppu {
                crate::video::Ppu::Fast(p) => {
                    if p.run_to_save() && p.clock >= 0 {
                        resumed_cpu(self, &mut cpu_in_main);
                        continue;
                    }
                }
                crate::video::Ppu::Accurate(p) => {
                    if accurate_ppu::run_to_save(p) {
                        resumed_cpu(self, &mut cpu_in_main);
                        continue;
                    }
                }
            }
            //the ICD thread waits at the end of its main(), right after synchronizeCPU()
            coprocessors_a::run_to_save(self);
            coprocessors_b::run_to_save(self);
            break;
        }
    }

    /// The CPU at its synchronization point while bsnes's scheduler is synchronizing: each time
    /// it was resumed or resumed another thread (`scheduler.desynchronized`), it runs one more
    /// `main()`; a WAI is left at once and runs its trailing `idle()`.
    pub(crate) fn run_cpu_while_desynchronized(&mut self) {
        self.frame_events += 1;
        while self.sync_resumed {
            self.sync_resumed = false;
            self.cpu_main();
            if self.cpu.r.wai {
                wdc65816::Wdc65816::idle(self);
            }
        }
        self.frame_events -= 1;
    }

    /// Another thread's `synchronizeCPU()` resumed the CPU while bsnes's scheduler is
    /// synchronizing: the CPU runs a `main()`, leaves desynchronized and is entered again for at
    /// least one more.
    pub(crate) fn resume_cpu_while_synchronizing(&mut self) {
        self.frame_events += 1;
        self.cpu_main();
        if self.cpu.r.wai {
            wdc65816::Wdc65816::idle(self);
        }
        self.frame_events -= 1;
        //the resume left the scheduler desynchronized whatever this main() did
        self.sync_resumed = true;
        self.run_cpu_while_desynchronized();
    }

    /// bsnes `System::serializeAll(s, synchronize = true)`.
    fn serialize_all_bsnes(&mut self, s: &mut Stream) {
        self.random.serialize_bsnes(s);
        //Cartridge::serialize
        s.bytes(&mut self.cart.ram);
        self.cpu_serialize_bsnes(s);
        self.smp.serialize_bsnes(s);
        let cpu_frequency = self.cpu_frequency;
        match &mut self.ppu {
            crate::video::Ppu::Fast(p) => p.serialize_bsnes(s, cpu_frequency),
            crate::video::Ppu::Accurate(p) => accurate_ppu::serialize(p, s, cpu_frequency),
        }
        self.smp.dsp.serialize_bsnes(s);

        let h = self.cart.has.clone();
        if h.icd { coprocessors_a::icd(self, s); }
        if h.mcc { coprocessors_b::mcc(self, s); }
        if h.dip { coprocessors_b::dip(self, s); }
        if h.event { coprocessors_b::event(self, s); }
        if h.sa1 { coprocessors_a::sa1(self, s); }
        if h.superfx { coprocessors_a::superfx(self, s); }
        if h.armdsp { coprocessors_b::armdsp(self, s); }
        if h.hitachidsp { coprocessors_b::hitachidsp(self, s); }
        if h.necdsp { coprocessors_b::necdsp(self, s); }
        if h.epsonrtc { coprocessors_b::epsonrtc(self, s); }
        if h.sharprtc { coprocessors_b::sharprtc(self, s); }
        if h.spc7110 { coprocessors_b::spc7110(self, s); }
        if h.sdd1 { coprocessors_b::sdd1(self, s); }
        if h.obc1 { coprocessors_b::obc1(self, s); }
        if h.msu1 { coprocessors_a::msu1(self, s); }
        if h.cx4 { coprocessors_b::cx4(self, s); }
        if h.dsp1 { coprocessors_b::dsp1(self, s); }
        if h.dsp2 { coprocessors_b::dsp2(self, s); }
        if h.dsp4 { coprocessors_b::dsp4(self, s); }
        if h.st0010 { coprocessors_b::st0010(self, s); }
        if h.bs_memory_slot { coprocessors_b::bsmemory(self, s); }
        if h.sufami_turbo_slot_a { coprocessors_b::sufamiturbo(self, s, 0); }
        if h.sufami_turbo_slot_b { coprocessors_b::sufamiturbo(self, s, 1); }
        //controllerPort1/2, expansionPort: ControllerPort::serialize writes nothing
    }

    /// bsnes `CPU::serialize` (WDC65816, Thread, PPUcounter, then the S-CPU).
    fn cpu_serialize_bsnes(&mut self, s: &mut Stream) {
        let cpu_frequency = self.cpu_frequency;
        let c = &mut self.cpu;
        let r = &mut c.r;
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

        //Thread::serialize: the CPU is the reference clock (bsnes never moves cpu.clock)
        let mut frequency = cpu_frequency;
        s.u32(&mut frequency);
        let mut clock = 0i64;
        s.u64(&mut clock);
        c.counter_hv.serialize_bsnes(s);

        s.bytes(&mut c.wram);
        let mut version = c.version;
        s.u32(&mut version);
        s.u32(&mut c.counter.cpu);
        s.u32(&mut c.counter.dma);

        let st = &mut c.status;
        s.u32(&mut st.clock_count);
        s.bool(&mut st.irq_lock);
        s.u32(&mut st.dram_refresh_position);
        s.u32(&mut st.dram_refresh);
        s.u32(&mut st.hdma_setup_position);
        s.bool(&mut st.hdma_setup_triggered);
        s.u32(&mut st.hdma_position);
        s.bool(&mut st.hdma_triggered);
        for b in [
            &mut st.nmi_valid, &mut st.nmi_line, &mut st.nmi_transition, &mut st.nmi_pending, &mut st.nmi_hold,
            &mut st.irq_valid, &mut st.irq_line, &mut st.irq_transition, &mut st.irq_pending, &mut st.irq_hold,
            &mut st.reset_pending, &mut st.interrupt_pending, &mut st.dma_active, &mut st.dma_pending,
            &mut st.hdma_pending, &mut st.hdma_mode,
        ] {
            s.bool(b);
        }
        s.u32(&mut st.auto_joypad_counter);
        s.u8(&mut st.auto_joypad_port1);
        s.u8(&mut st.auto_joypad_port2);
        s.bool(&mut st.cpu_latch);
        s.bool(&mut st.auto_joypad_latch);

        let io = &mut c.io;
        s.u32(&mut io.wram_address);
        for b in [&mut io.hirq_enable, &mut io.virq_enable, &mut io.irq_enable, &mut io.nmi_enable, &mut io.auto_joypad_poll] {
            s.bool(b);
        }
        s.u8(&mut io.pio);
        s.u8(&mut io.wrmpya);
        s.u8(&mut io.wrmpyb);
        s.u16(&mut io.wrdiva);
        s.u8(&mut io.wrdivb);
        s.u16(&mut io.htime);
        s.u16(&mut io.vtime);
        s.bool(&mut io.fast_rom);
        s.u16(&mut io.rddiv);
        s.u16(&mut io.rdmpy);
        s.u16(&mut io.joy1);
        s.u16(&mut io.joy2);
        s.u16(&mut io.joy3);
        s.u16(&mut io.joy4);

        s.u32(&mut c.alu.mpyctr);
        s.u32(&mut c.alu.divctr);
        s.u32(&mut c.alu.shift);

        for ch in c.channels.iter_mut() {
            s.bool(&mut ch.dma_enable);
            s.bool(&mut ch.hdma_enable);
            s.bool(&mut ch.direction);
            s.bool(&mut ch.indirect);
            s.bool(&mut ch.unused);
            s.bool(&mut ch.reverse_transfer);
            s.bool(&mut ch.fixed_transfer);
            s.u8(&mut ch.transfer_mode);
            s.u8(&mut ch.target_address);
            s.u16(&mut ch.source_address);
            s.u8(&mut ch.source_bank);
            s.u16(&mut ch.transfer_size);
            s.u8(&mut ch.indirect_bank);
            s.u16(&mut ch.hdma_address);
            s.u8(&mut ch.line_counter);
            s.u8(&mut ch.unknown);
            s.bool(&mut ch.hdma_completed);
            s.bool(&mut ch.hdma_do_transfer);
        }
    }
}

