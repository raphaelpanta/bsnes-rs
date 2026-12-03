//! Cartridge coprocessors and expansion chips (bsnes `sfc/coprocessor/*`, `sfc/slot/*`).
//!
//! The chip implementations live in their own crates (sa1, superfx, necdsp, ...);
//! this module holds the glue: board loading (`Cartridge::load*` in load.cpp),
//! bus dispatch, clock accounting (the coprocessor part of `CPU::step`) and saving.

mod sa1;
mod superfx;
mod hitachi;
mod armdsp;
mod necdsp;
pub(crate) mod misc;
mod icd;

use crate::bml::Node;
use crate::cartridge::Cartridge;
use crate::cpu::Cpu;
use crate::handler::Handler;
use crate::platform::Platform;
use crate::system::System;

/// All optional cartridge chips. Each is boxed and present only when the board has it.
#[derive(Default)]
pub struct Chips {
    pub sa1: Option<Box<::sa1::Sa1>>,
    pub superfx: Option<Box<::superfx::SuperFx>>,
    pub hitachidsp: Option<Box<::hitachidsp::HitachiDsp>>,
    pub cx4: Option<Box<::hitachidsp::Cx4>>,
    pub armdsp: Option<Box<::armdsp::ArmDsp>>,
    pub necdsp: Option<Box<::necdsp::NecDsp>>,
    pub dsp1: Option<Box<::necdsp::Dsp1>>,
    pub dsp2: Option<Box<::necdsp::Dsp2>>,
    pub dsp4: Option<Box<::necdsp::Dsp4>>,
    pub st0010: Option<Box<::necdsp::St0010>>,
    pub spc7110: Option<Box<::cartchips::Spc7110>>,
    pub sdd1: Option<Box<::cartchips::Sdd1>>,
    pub obc1: Option<Box<::cartchips::Obc1>>,
    pub epsonrtc: Option<Box<::cartchips::EpsonRtc>>,
    pub sharprtc: Option<Box<::cartchips::SharpRtc>>,
    pub msu1: Option<Box<::cartchips::Msu1>>,
    pub mcc: Option<Box<::cartchips::Mcc>>,
    pub bsmemory: Option<Box<::cartchips::BsMemory>>,
    pub sufami_a: Option<Box<::cartchips::SufamiTurbo>>,
    pub sufami_b: Option<Box<::cartchips::SufamiTurbo>>,
    pub dip: Option<Box<::cartchips::Dip>>,
    pub event: Option<Box<::cartchips::Event>>,
    /// expansion port device (bsnes ExpansionPort; not part of save states, as in bsnes)
    pub satellaview: Option<Box<::cartchips::Satellaview>>,
    pub icd: Option<Box<::icd::Icd>>,
    /// Some chip has a clock of its own that CPU::step() advances and synchronizes
    /// (set at power-on from `any_clocked()`; most cartridges have none).
    pub clocked: bool,
}

impl Chips {
    /// Is any of the chips that run as their own thread in bsnes present?
    pub fn any_clocked(&self) -> bool {
        self.sa1.is_some()
            || self.superfx.is_some()
            || self.hitachidsp.is_some()
            || self.armdsp.is_some()
            || self.necdsp.is_some()
            || self.icd.is_some()
            || self.event.is_some()
            || self.epsonrtc.is_some()
            || self.sharprtc.is_some()
            || self.spc7110.is_some()
            || self.msu1.is_some()
            || self.bsmemory.is_some()
    }
}

/// A chip present on the board: the state must agree (same cartridge).
fn chip<T: savestate::Serializable + ?Sized>(name: &str, c: &mut Option<Box<T>>, s: &mut savestate::Serializer) {
    let mut present = c.is_some();
    savestate::Serializable::serialize(&mut present, s);
    if present != c.is_some() {
        s.fail(format!("save state {} {} the {} chip", if present { "has" } else { "lacks" }, if present { "unexpected" } else { "expected" }, name));
        return;
    }
    if let Some(c) = c {
        c.serialize(s);
    }
}

/// Port of the coprocessor part of bsnes `System::serializeAll`.
impl savestate::Serializable for Chips {
    fn serialize(&mut self, s: &mut savestate::Serializer) {
        chip("MCC", &mut self.mcc, s);
        chip("DIP", &mut self.dip, s);
        chip("Event", &mut self.event, s);
        chip("SA-1", &mut self.sa1, s);
        chip("SuperFX", &mut self.superfx, s);
        chip("ARM DSP", &mut self.armdsp, s);
        chip("Hitachi DSP", &mut self.hitachidsp, s);
        chip("NEC DSP", &mut self.necdsp, s);
        chip("Epson RTC", &mut self.epsonrtc, s);
        chip("Sharp RTC", &mut self.sharprtc, s);
        chip("SPC7110", &mut self.spc7110, s);
        chip("S-DD1", &mut self.sdd1, s);
        chip("OBC1", &mut self.obc1, s);
        chip("MSU-1", &mut self.msu1, s);
        chip("Cx4", &mut self.cx4, s);
        chip("DSP-1", &mut self.dsp1, s);
        chip("DSP-2", &mut self.dsp2, s);
        chip("DSP-4", &mut self.dsp4, s);
        chip("ST-0010", &mut self.st0010, s);
        //bsnes BSMemory::serialize: a mask ROM pack has no state
        let mut bsmemory_state = self.bsmemory.as_ref().map_or(false, |b| !b.rom);
        savestate::Serializable::serialize(&mut bsmemory_state, s);
        match self.bsmemory.as_deref_mut() {
            Some(b) if !b.rom && bsmemory_state => b.serialize(s),
            Some(b) if b.rom && !bsmemory_state => {}
            None if !bsmemory_state => {}
            _ => s.fail("save state BS Memory slot does not match the loaded cartridge"),
        }
        chip("Sufami Turbo slot A", &mut self.sufami_a, s);
        chip("Sufami Turbo slot B", &mut self.sufami_b, s);
        icd::serialize(&mut self.icd, s);
    }
}

impl Chips {
    pub fn hash_roms(&self, sha: &mut sha2::Sha256) {
        use sha2::Digest;
        if let Some(s) = &self.sa1 {
            sha.update(&s.rom);
        }
        if let Some(s) = &self.superfx {
            sha.update(&s.rom);
        }
        if let Some(s) = &self.hitachidsp {
            sha.update(&s.rom);
            sha.update(s.firmware());
        }
        if let Some(s) = &self.armdsp {
            sha.update(s.firmware());
        }
        if let Some(s) = &self.necdsp {
            sha.update(s.firmware());
        }
        if let Some(s) = &self.mcc {
            sha.update(&s.rom);
        }
        if let Some(s) = &self.spc7110 {
            sha.update(&s.prom);
            sha.update(&s.drom);
        }
        if let Some(s) = &self.sdd1 {
            sha.update(&s.rom);
        }
    }
}

/// Host-side view of the S-CPU that chips may query (cpu.r.mar, cpu.refresh(), cpu.irq()).
/// The SA-1's host, for code outside this module.
pub(crate) fn sa1_host(cpu: &mut Cpu) -> sa1::Host<'_> {
    sa1::Host { link: CpuLink { cpu } }
}

/// The SuperFX's host (its S-CPU IRQ line), for code outside this module.
pub(crate) fn superfx_host(cpu: &mut Cpu) -> superfx::Host<'_> {
    superfx::Host { link: CpuLink { cpu } }
}

pub(crate) struct CpuLink<'a> {
    pub cpu: &'a mut Cpu,
}

impl CpuLink<'_> {
    pub fn set_irq(&mut self, line: bool) {
        self.cpu.r.irq = line;
    }
}

/// Load every chip described by the board (the coprocessor part of `Cartridge::loadCartridge`).
pub fn load_chips(cart: &mut Cartridge, platform: &mut dyn Platform, board: &Node, prefer_hle: bool) -> Result<(), String> {
    if let Some(node) = board.get("processor(architecture=W65C816S)") {
        sa1::load(cart, platform, node)?;
    }
    if let Some(node) = board.get("processor(architecture=GSU)") {
        let cpu_frequency = crate::system::cpu_frequency(cart.region);
        superfx::load(cart, platform, node, cpu_frequency)?;
    }
    if let Some(node) = board.get("processor(architecture=HG51BS169)") {
        hitachi::load(cart, platform, node, prefer_hle)?;
    }
    if let Some(node) = board.get("processor(architecture=ARM6)") {
        armdsp::load(cart, platform, node)?;
    }
    if let Some(node) = board.get("processor(architecture=uPD7725)") {
        necdsp::load_upd7725(cart, platform, node, prefer_hle)?;
    }
    if let Some(node) = board.get("processor(architecture=uPD96050)") {
        necdsp::load_upd96050(cart, platform, node, prefer_hle)?;
    }

    misc::load(cart, platform, board)?;

    if let Some(node) = board.get("processor(identifier=ICD)") {
        icd::load(cart, platform, node)?;
    }
    Ok(())
}

pub fn save_chips(cart: &mut Cartridge, platform: &mut dyn Platform, board: &Node) {
    if let Some(node) = board.get("processor(architecture=W65C816S)") {
        sa1::save(cart, platform, node);
    }
    if let Some(node) = board.get("processor(architecture=GSU)") {
        superfx::save(cart, platform, node);
    }
    if let Some(node) = board.get("processor(architecture=HG51BS169)") {
        hitachi::save(cart, platform, node);
    }
    if let Some(node) = board.get("processor(architecture=ARM6)") {
        armdsp::save(cart, platform, node);
    }
    if let Some(node) = board.get("processor(architecture=uPD7725)") {
        necdsp::save(cart, platform, node, "uPD7725");
    }
    if let Some(node) = board.get("processor(architecture=uPD96050)") {
        necdsp::save(cart, platform, node, "uPD96050");
    }
    misc::save(cart, platform, board);
    icd::save(cart, platform);
}

impl System {
    /// Coprocessor part of CPU::step(): every coprocessor except ICD/MSU1 falls behind
    /// by `clocks * frequency` before the CPU's own clocks are counted.
    #[inline(always)]
    pub(crate) fn coprocessor_step_cpu(&mut self, clocks: u32) {
        if !self.cart.chips.clocked {
            return;
        }
        if let Some(s) = self.cart.chips.sa1.as_deref_mut() {
            s.clock -= clocks as i64 * s.frequency() as i64;
        }
        if let Some(s) = self.cart.chips.superfx.as_deref_mut() {
            s.clock -= clocks as i64 * s.frequency() as i64;
        }
        if self.cart.has.hitachidsp {
            if let Some(s) = self.cart.chips.hitachidsp.as_deref_mut() {
                s.clock -= clocks as i64 * s.frequency() as i64;
            }
        }
        if let Some(s) = self.cart.chips.armdsp.as_deref_mut() {
            s.clock -= clocks as i64 * s.frequency() as i64;
        }
        if let Some(s) = self.cart.chips.necdsp.as_deref_mut() {
            s.clock -= clocks as i64 * s.frequency() as i64;
        }
        self.misc_step(clocks);
    }

    /// ICD and MSU1 are stepped after the CPU's own clocks (bsnes CPU::step tail).
    #[inline(always)]
    pub(crate) fn coprocessor_step_cpu_late(&mut self, clocks: u32) {
        if !self.cart.chips.clocked {
            return;
        }
        if let Some(i) = self.cart.chips.icd.as_deref_mut() {
            i.clock -= clocks as i64 * i.frequency() as i64;
        }
        self.misc_step_late(clocks);
    }

    /// CPU::synchronizeCoprocessors(): run every coprocessor that is behind the CPU.
    #[inline(always)]
    pub(crate) fn synchronize_coprocessors(&mut self) {
        if !self.cart.chips.clocked {
            return;
        }
        if self.frame_events > 0 && self.coprocessor_behind() {
            self.sync_resumed = true;
        }
        if self.strict.active {
            //bsnes's synchronizing save scheduler (see bsnes_state)
            if self.cart.chips.sa1.as_deref().is_some_and(|s| s.clock < 0) {
                self.strict_resume(crate::bsnes_state::Thread::Sa1);
            }
            if self.cart.chips.superfx.as_deref().is_some_and(|s| s.clock < 0) {
                self.strict_resume(crate::bsnes_state::Thread::SuperFx);
            }
        }
        if let Some(s) = self.cart.chips.sa1.as_deref_mut() {
            if s.clock < 0 {
                let mut host = sa1::Host { link: CpuLink { cpu: &mut self.cpu } };
                s.run(&mut host);
            }
        }
        if let Some(s) = self.cart.chips.superfx.as_deref_mut() {
            if s.clock < 0 {
                let mut host = superfx::Host { link: CpuLink { cpu: &mut self.cpu } };
                s.run(&mut host);
            }
        }
        if self.cart.has.hitachidsp {
            if let Some(s) = self.cart.chips.hitachidsp.as_deref_mut() {
                if s.clock < 0 {
                    let mut host = hitachi::Host { link: CpuLink { cpu: &mut self.cpu } };
                    s.run(&mut host);
                }
            }
        }
        if let Some(s) = self.cart.chips.armdsp.as_deref_mut() {
            if s.clock < 0 {
                s.run();
            }
        }
        if let Some(s) = self.cart.chips.necdsp.as_deref_mut() {
            if s.clock < 0 {
                s.run();
            }
        }
        if self.cart.chips.icd.as_deref().is_some_and(|i| i.clock < 0) {
            if self.strict.active {
                self.strict_resume(crate::bsnes_state::Thread::Icd);
            } else if let Some(i) = self.cart.chips.icd.as_deref_mut() {
                i.run();
            }
        }
        self.misc_synchronize();
    }

    /// Is any coprocessor thread behind the CPU (would `synchronizeCoprocessors()` resume one)?
    fn coprocessor_behind(&self) -> bool {
        let c = &self.cart.chips;
        let behind = |clock: Option<i64>| clock.is_some_and(|k| k < 0);
        behind(c.sa1.as_ref().map(|x| x.clock))
            || behind(c.superfx.as_ref().map(|x| x.clock))
            || (self.cart.has.hitachidsp && behind(c.hitachidsp.as_ref().map(|x| x.clock)))
            || behind(c.armdsp.as_ref().map(|x| x.clock))
            || behind(c.necdsp.as_ref().map(|x| x.clock))
            || behind(c.icd.as_ref().map(|x| x.clock))
            || behind(c.event.as_ref().map(|x| x.clock))
            || behind(c.epsonrtc.as_ref().map(|x| x.clock))
            || behind(c.sharprtc.as_ref().map(|x| x.clock))
            || behind(c.spc7110.as_ref().map(|x| x.clock))
            || behind(c.msu1.as_ref().map(|x| x.clock))
            || behind(c.bsmemory.as_ref().map(|x| x.clock))
    }

    pub(crate) fn coprocessors_power(&mut self, _reset: bool) {
        self.cart.chips.clocked = self.cart.chips.any_clocked();
        let cpu_frequency = self.cpu_frequency;
        let pal = !self.ntsc();
        let delayed = self.config.coprocessor_delayed_sync;
        let overclock = self.config.sa1_overclock;
        if let Some(s) = self.cart.chips.sa1.as_deref_mut() {
            s.region_pal = pal;
            s.delayed_sync = delayed;
            s.power(cpu_frequency, overclock);
        }
        let fx_overclock = self.config.superfx_overclock;
        if let Some(s) = self.cart.chips.superfx.as_deref_mut() {
            s.power(cpu_frequency, fx_overclock);
        }
        if self.cart.has.hitachidsp {
            if let Some(s) = self.cart.chips.hitachidsp.as_deref_mut() {
                s.power(cpu_frequency);
            }
        }
        if let Some(s) = self.cart.chips.cx4.as_deref_mut() {
            s.power();
        }
        if let Some(s) = self.cart.chips.armdsp.as_deref_mut() {
            let random = &mut self.random;
            s.power(cpu_frequency, |ram: &mut [u8]| random.array(ram));
        }
        if let Some(s) = self.cart.chips.necdsp.as_deref_mut() {
            s.power(cpu_frequency);
        }
        if let Some(s) = self.cart.chips.dsp1.as_deref_mut() {
            s.power();
        }
        if let Some(s) = self.cart.chips.dsp2.as_deref_mut() {
            s.power();
        }
        if let Some(s) = self.cart.chips.dsp4.as_deref_mut() {
            s.power();
        }
        if let Some(s) = self.cart.chips.st0010.as_deref_mut() {
            s.power();
        }
        self.misc_power();
        let entropy = self.config.entropy != crate::random::Entropy::None;
        if let Some(i) = self.cart.chips.icd.as_deref_mut() {
            ::icd::Icd::set_random_enabled(entropy);
            let (rev, freq) = (i.revision, i.frequency_override);
            i.power(rev, freq, cpu_frequency);
        }
    }

    pub(crate) fn chip_read(&mut self, handler: Handler, target: u32, data: u8) -> u8 {
        match handler {
            Handler::Sa1Io | Handler::Sa1Rom | Handler::Sa1Bwram | Handler::Sa1Iram => self.sa1_read(handler, target, data),
            Handler::SuperFxIo | Handler::SuperFxRom | Handler::SuperFxRam => self.superfx_read(handler, target, data),
            Handler::HitachiRom | Handler::HitachiRam | Handler::HitachiDram | Handler::HitachiIo | Handler::Cx4 => self.hitachi_read(handler, target, data),
            Handler::ArmDsp => match self.cart.chips.armdsp.as_deref_mut() {
                Some(d) => d.read(target, data),
                None => data,
            },
            Handler::NecDsp => self.cart.chips.necdsp.as_deref_mut().map_or(data, |d| d.read(target, data)),
            Handler::NecDspRam => self.cart.chips.necdsp.as_deref_mut().map_or(data, |d| d.read_ram(target, data)),
            Handler::Dsp1 => self.cart.chips.dsp1.as_deref_mut().map_or(data, |d| d.read(target, data)),
            Handler::Dsp2 => self.cart.chips.dsp2.as_deref_mut().map_or(data, |d| d.read(target, data)),
            Handler::Dsp4 => self.cart.chips.dsp4.as_deref_mut().map_or(data, |d| d.read(target, data)),
            Handler::St0010 => self.cart.chips.st0010.as_deref_mut().map_or(data, |d| d.read(target, data)),
            Handler::IcdIo => {
                if let Some(i) = self.cart.chips.icd.as_deref_mut() {
                    i.read_io(target, data)
                } else {
                    data
                }
            }
            _ => self.misc_read(handler, target, data),
        }
    }

    pub(crate) fn chip_write(&mut self, handler: Handler, target: u32, data: u8) {
        match handler {
            Handler::Sa1Io | Handler::Sa1Rom | Handler::Sa1Bwram | Handler::Sa1Iram => self.sa1_write(handler, target, data),
            Handler::SuperFxIo | Handler::SuperFxRom | Handler::SuperFxRam => self.superfx_write(handler, target, data),
            Handler::HitachiRom | Handler::HitachiRam | Handler::HitachiDram | Handler::HitachiIo | Handler::Cx4 => self.hitachi_write(handler, target, data),
            Handler::ArmDsp => {
                if let Some(d) = self.cart.chips.armdsp.as_deref_mut() {
                    d.write(target, data)
                }
            }
            Handler::NecDsp => {
                if let Some(d) = self.cart.chips.necdsp.as_deref_mut() {
                    d.write(target, data)
                }
            }
            Handler::NecDspRam => {
                if let Some(d) = self.cart.chips.necdsp.as_deref_mut() {
                    d.write_ram(target, data)
                }
            }
            Handler::Dsp1 => {
                if let Some(d) = self.cart.chips.dsp1.as_deref_mut() {
                    d.write(target, data)
                }
            }
            Handler::Dsp2 => {
                if let Some(d) = self.cart.chips.dsp2.as_deref_mut() {
                    d.write(target, data)
                }
            }
            Handler::Dsp4 => {
                if let Some(d) = self.cart.chips.dsp4.as_deref_mut() {
                    d.write(target, data)
                }
            }
            Handler::St0010 => {
                if let Some(d) = self.cart.chips.st0010.as_deref_mut() {
                    d.write(target, data)
                }
            }
            Handler::IcdIo => {
                if let Some(i) = self.cart.chips.icd.as_deref_mut() {
                    i.write_io(target, data)
                }
            }
            _ => self.misc_write(handler, target, data),
        }
    }
}
