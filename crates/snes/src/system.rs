//! The Super Famicom system. Port of bsnes `sfc/system/system.cpp` plus the
//! bus dispatch that bsnes performs through `function<>` objects.
//!
//! Scheduling: bsnes runs every chip as a cooperative thread. Here the S-CPU is the
//! master: every chip keeps a signed `clock` relative to the CPU (same units as bsnes's
//! `Thread::clock`), the CPU decrements it as it steps, and a chip is run ("caught up")
//! until its clock is non-negative whenever the CPU needs to observe it — exactly the
//! points where bsnes calls `synchronize*()`.

use crate::bus::Bus;
use crate::cartridge::{Cartridge, Region};
use crate::controller::{Device, DeviceId, InputState, PortContext};
use crate::cpu::Cpu;
use crate::handler::Handler;
use crate::platform::Platform;
use crate::random::{Entropy, Random};
use apu::Smp;
use wdc65816::Wdc65816;

/// Colorburst frequencies (bsnes Emulator::Constants::Colorburst)
pub const COLORBURST_NTSC: f64 = 315.0 / 88.0 * 1_000_000.0;
pub const COLORBURST_PAL: f64 = 283.75 * 15_625.0 + 25.0;

/// Port of the relevant parts of bsnes `Configuration` (sfc/interface/configuration.hpp).
#[derive(Clone, Debug)]
pub struct Configuration {
    pub cpu_version: u32,
    pub hotfixes: bool,
    pub entropy: Entropy,
    pub cpu_overclock: u32,
    pub cpu_fast_math: bool,
    pub coprocessor_delayed_sync: bool,
    pub coprocessor_prefer_hle: bool,
    pub sa1_overclock: u32,
    pub superfx_overclock: u32,
    /// Hacks/PPU/Fast: scanline renderer (default) vs cycle-accurate PPU
    pub fast_ppu: bool,
    /// expansion port: Satellaview (BS-X base unit) connected
    pub expansion_satellaview: bool,
    /// Hacks/PPU/{Deinterlace,NoSpriteLimit,NoVRAMBlocking,RenderCycle,Mode7/*} (fast PPU)
    pub ppu: ppu::PpuConfig,
    /// Hacks/DSP/Fast, Hacks/DSP/Cubic, Hacks/DSP/EchoShadow
    pub dsp_fast: bool,
    pub dsp_cubic: bool,
    pub dsp_echo_shadow: bool,
}

impl Default for Configuration {
    fn default() -> Self {
        Configuration {
            cpu_version: 2,
            hotfixes: true,
            entropy: Entropy::Low,
            cpu_overclock: 100,
            cpu_fast_math: false,
            coprocessor_delayed_sync: true,
            coprocessor_prefer_hle: false,
            sa1_overclock: 100,
            superfx_overclock: 100,
            fast_ppu: true,
            expansion_satellaview: false,
            ppu: ppu::PpuConfig::default(),
            dsp_fast: true,
            dsp_cubic: false,
            dsp_echo_shadow: false,
        }
    }
}

/// System::cpuFrequency() for a region.
pub fn cpu_frequency(region: Region) -> u32 {
    match region {
        Region::Ntsc => (COLORBURST_NTSC * 6.0) as u32,
        Region::Pal => (COLORBURST_PAL * 4.8) as u32,
    }
}

pub struct System {
    pub cpu: Cpu,
    pub smp: Smp,
    pub ppu: crate::video::Ppu,
    pub cart: Cartridge,
    pub bus: Bus,
    pub ports: [Device; 2],
    pub port_ids: [DeviceId; 2],
    pub input: InputState,
    pub platform: Box<dyn Platform>,
    pub config: Configuration,
    pub random: Random,
    pub cpu_frequency: u32,
    pub apu_frequency: u32,
    pub smp_frequency: u64,
    /// Frame events (bsnes `scheduler.leave(Event::Frame)`) not yet handed to the frontend. bsnes
    /// leaves the scheduler mid-instruction; the catch-up CPU finishes the instruction first, so one
    /// long DMA (e.g. a 128 KiB WRAM clear) can cross vdisp twice: each crossing is its own frame.
    pub frame_events: u32,
    /// bsnes `scheduler.desynchronized`: a thread was resumed after the frame event (while bsnes
    /// would be synchronizing for a save state); see `System::run_to_save`.
    pub(crate) sync_resumed: bool,
    /// bsnes's "Strict" synchronizing save (Super Game Boy carts), see `System::run_to_save`.
    pub(crate) strict: crate::bsnes_state::Strict,
    /// Super Game Boy carts: this port's state at the start of the frame and the number of
    /// CPU `main()`s run since. bsnes leaves the CPU thread inside the instruction the frame
    /// event fell in and a Strict save goes on from there, so `run_to_save` re-runs the frame
    /// up to that instruction and replays it.
    pub(crate) frame_snapshot: Option<Vec<u8>>,
    pub(crate) frame_snapshot_mains: u32,
    /// bsnes `system.runAhead`: frames run speculatively are not rendered
    /// (their audio is discarded by the frontend, as bsnes's streams drop it).
    pub run_ahead: bool,
    /// bsnes `system.frameSkip` / `system.frameCounter` (fast-forward frame skipping)
    pub frame_skip: u32,
    pub frame_counter: u32,
    /// bsnes `Memory::GlobalWriteEnable` (cheats may write ROM)
    pub global_write_enable: bool,
    pub cheats: Vec<crate::cheat::Code>,
    /// description of the most recently completed frame in `ppu.output()`
    pub last_frame: ppu::Frame,
    /// Frames finished at frame events not yet presented by `run_frame` (oldest first). Several
    /// queue up when one instruction crosses several frame boundaries.
    frame_queue: std::collections::VecDeque<ppu::Frame>,
    /// The picture `run_frame` presents when it isn't the PPU's live output (a kept copy).
    delivered: Option<Vec<u16>>,
    msu1_scratch: Vec<i16>,
    pub loaded: bool,
}

impl System {
    /// Port of `System::load` + `Cartridge::load`.
    pub fn load(mut platform: Box<dyn Platform>, region: &str, config: Configuration) -> Result<System, String> {
        // SMP::load, which bsnes runs before Cartridge::load: the boot ROM is a required system
        // file. bsnes-rs does not include it; the platform supplies the user's copy.
        let iplrom = crate::firmware::ipl_rom(platform.as_mut())?;
        let cart = Cartridge::load(platform.as_mut(), region, config.coprocessor_prefer_hle)?;
        let ntsc = cart.region == Region::Ntsc;
        let cpu_frequency = cpu_frequency(cart.region);
        let _ = ntsc;
        let mut apu_frequency = 32040 * 768;
        if config.hotfixes && cart.header_title() == "RENDERING RANGER R2" {
            //due to poor programming, Rendering Ranger R2 will rarely lock up at 32040 * 768hz.
            apu_frequency = 32000 * 768;
        }
        let mut smp = Smp::new();
        smp.load_iplrom(&iplrom);
        let mut sys = System {
            cpu: Cpu::default(),
            smp,
            ppu: crate::video::Ppu::new(config.fast_ppu),
            cart,
            bus: Bus::new(),
            ports: [Device::new(DeviceId::Gamepad), Device::new(DeviceId::Gamepad)],
            port_ids: [DeviceId::Gamepad, DeviceId::Gamepad],
            input: InputState::default(),
            platform,
            config,
            random: Random::default(),
            cpu_frequency,
            apu_frequency,
            smp_frequency: 0,
            frame_events: 0,
            sync_resumed: false,
            strict: Default::default(),
            frame_snapshot: None,
            frame_snapshot_mains: 0,
            run_ahead: false,
            frame_skip: 0,
            frame_counter: 0,
            global_write_enable: false,
            cheats: Vec::new(),
            last_frame: ppu::Frame { pitch: 1024, width: 256, height: 240, scale: 1 },
            frame_queue: Default::default(),
            delivered: None,
            msu1_scratch: Vec::new(),
            loaded: true,
        };
        sys.power(false);
        Ok(sys)
    }

    #[inline(always)]
    pub fn ntsc(&self) -> bool {
        self.cart.region == Region::Ntsc
    }

    pub fn region(&self) -> Region {
        self.cart.region
    }

    /// Video refresh rate in Hz.
    pub fn refresh_rate(&self) -> f64 {
        if self.ntsc() {
            self.cpu_frequency as f64 / (262.0 * 1364.0 - 2.0)
        } else {
            self.cpu_frequency as f64 / (312.0 * 1364.0)
        }
    }

    /// Port of `System::power`.
    pub fn power(&mut self, reset: bool) {
        self.random.entropy(self.config.entropy);

        // rebuild the bus: cartridge mappings first (loaded at cartridge load time in bsnes),
        // then the CPU and PPU mappings applied by their power() functions.
        self.bus.reset();
        for m in self.cart.maps.clone() {
            self.bus.map(m.handler, &m.address, m.size, m.base, m.mask);
        }
        self.bus.map(Handler::CpuRam, "00-3f,80-bf:0000-1fff", 0x2000, 0, 0);
        self.bus.map(Handler::CpuRam, "7e-7f:0000-ffff", 0x20000, 0, 0);
        self.bus.map(Handler::CpuApu, "00-3f,80-bf:2140-217f", 0, 0, 0);
        self.bus.map(Handler::CpuIo, "00-3f,80-bf:2180-2183,4016-4017,4200-421f", 0, 0, 0);
        self.bus.map(Handler::CpuDma, "00-3f,80-bf:4300-437f", 0, 0, 0);
        self.bus.map(Handler::PpuIo, "00-3f,80-bf:2100-213f", 0, 0, 0);

        self.cpu_power(reset);
        self.smp.dsp.fast = self.config.dsp_fast;
        self.smp.dsp.cubic = self.config.dsp_cubic;
        self.smp.dsp.echo_shadow = self.config.dsp_echo_shadow;
        self.smp.power(reset, self.apu_frequency, self.cpu_frequency);
        self.smp_frequency = self.smp.frequency();
        if self.config.hotfixes && self.cart.header_title() == "MAGICAL DROP" {
            //Magical Drop (Japan) does not initialize the DSP registers at startup
            self.smp.dsp.apply_magical_drop_hotfix();
        }
        let ntsc = self.ntsc();
        if self.ppu.is_fast() != self.config.fast_ppu {
            self.ppu = crate::video::Ppu::new(self.config.fast_ppu);
        }
        let ppu_config = self.config.ppu.clone();
        self.ppu.set_fast_config(&ppu_config);
        self.ppu.power(reset, ntsc, &mut self.random);

        self.coprocessors_power(reset);

        let ids = self.port_ids;
        self.ports = [Device::new(ids[0]), Device::new(ids[1])];
        self.frame_events = 0;
        self.frame_queue.clear();
        self.delivered = None;
        self.ppu.clear_held();
    }

    pub fn reset(&mut self) {
        self.power(true);
    }

    /// Connect a controller to port 0 or 1 (bsnes `ControllerPort::connect`).
    pub fn connect(&mut self, port: usize, id: DeviceId) {
        self.port_ids[port] = id;
        self.ports[port] = Device::new(id);
    }

    /// Run until the next video frame is complete (bsnes `System::run` with Event::Frame).
    pub fn run_frame(&mut self) {
        self.ppu.set_render(self.frame_counter == 0 && !self.run_ahead);
        if self.cart.has.icd {
            self.frame_snapshot = Some(self.serialize());
            self.frame_snapshot_mains = 0;
            while self.frame_events == 0 {
                self.frame_snapshot_mains += 1;
                self.cpu_main();
            }
        } else {
            while self.frame_events == 0 {
                self.cpu_main();
            }
        }
        self.frame_events -= 1;
        //present the oldest finished frame: a kept copy if the PPU has drawn past it since
        if let Some(frame) = self.frame_queue.pop_front() {
            self.last_frame = frame;
        }
        self.delivered = self.ppu.take_held();
        if self.delivered.is_none() {
            self.ppu.release_hold();
        }
    }

    /// The picture of the frame `run_frame` just completed (described by `last_frame`).
    pub fn video_output(&self) -> &[u16] {
        match &self.delivered {
            Some(v) => v,
            None => self.ppu.output(),
        }
    }

    /// bsnes leaves the scheduler at the frame event and runs `frameEvent()` right there, with
    /// the CPU suspended mid-instruction: refresh the picture (cheats apply at that moment too)
    /// and keep it until `run_frame` presents it.
    pub(crate) fn on_frame_event(&mut self) {
        self.frame_event();
        self.frame_queue.push_back(self.last_frame);
        self.ppu.hold_output();
    }

    /// Port of `System::frameEvent`: refresh the PPU output and apply cheats.
    pub(crate) fn frame_event(&mut self) {
        let vdisp = self.ppu.vdisp();
        let frame = self.ppu.refresh();
        if self.ports[1].is_light_gun() {
            let (pitch, width, height) = (frame.pitch, frame.width, frame.height);
            self.ports[1].draw(self.ppu.output_mut(), pitch, width, height, vdisp);
        }
        self.last_frame = frame;
        //ppu-fast refresh(): if(system.frameCounter++ >= system.frameSkip) system.frameCounter = 0;
        self.frame_counter += 1;
        if self.frame_counter > self.frame_skip {
            self.frame_counter = 0;
        }

        //refresh all cheat codes once per frame
        self.global_write_enable = true;
        let cheats = std::mem::take(&mut self.cheats);
        for code in &cheats {
            if code.enable {
                self.bus_write(code.address, code.data);
            }
        }
        self.cheats = cheats;
        self.global_write_enable = false;
    }

    /// Persist battery-backed memory through the platform.
    pub fn save(&mut self) {
        let mut cart = std::mem::replace(&mut self.cart, Cartridge::empty());
        cart.save(self.platform.as_mut());
        self.cart = cart;
    }

    /// Generated audio since the last call (interleaved stereo i16 at `sample_rate()`).
    pub fn take_samples(&mut self, out: &mut Vec<i16>) {
        let start = out.len();
        self.smp.take_samples(out);
        // mix coprocessor audio streams (MSU-1 at 44.1 kHz, Super Game Boy) into the DSP stream
        // (bsnes mixes all Emulator::Streams)
        let dsp_frames = (out.len() - start) / 2;
        let mut extra = std::mem::take(&mut self.msu1_scratch);
        for source in 0..2 {
            extra.clear();
            match source {
                0 => self.take_msu1_samples(&mut extra),
                _ => {
                    if let Some(i) = self.cart.chips.icd.as_deref_mut() {
                        i.take_samples(&mut extra);
                    }
                }
            }
            let frames = extra.len() / 2;
            if dsp_frames > 0 && frames > 0 {
                for i in 0..dsp_frames {
                    let j = (i * frames / dsp_frames).min(frames - 1);
                    for c in 0..2 {
                        let v = out[start + i * 2 + c] as i32 + extra[j * 2 + c] as i32;
                        out[start + i * 2 + c] = v.clamp(-32768, 32767) as i16;
                    }
                }
            }
        }
        self.msu1_scratch = extra;
    }

    pub fn sample_rate(&self) -> f64 {
        self.smp.sample_rate()
    }

    // ------------------------------------------------------------------ bus

    /// bsnes `bus.read(address, data)`
    #[inline]
    pub fn bus_read(&mut self, addr: u32, data: u8) -> u8 {
        let (handler, target) = self.bus.lookup(addr);
        match handler {
            Handler::Unmapped => data,
            Handler::CpuRam => self.cpu.wram[target as usize & 0x1ffff],
            Handler::CpuApu => self.cpu_read_apu(target),
            Handler::CpuIo => self.cpu_read_io(target, data),
            Handler::CpuDma => self.cpu_read_dma(target, data),
            Handler::PpuIo => {
                //PPU::readIO: cpu.synchronizePPU()
                self.sync_resumed |= self.frame_events > 0 && self.ppu.clock() < 0;
                if self.strict.active && self.ppu.clock() < 0 {
                    self.strict_resume(crate::bsnes_state::Thread::Ppu);
                }
                let view = self.cpu.view();
                self.ppu.read_io(target, data, &view)
            }
            Handler::Rom => match self.cart.rom.get(target as usize) {
                Some(&v) => v,
                None => data,
            },
            Handler::Ram => match self.cart.ram.get(target as usize) {
                Some(&v) => v,
                None => data,
            },
            _ => self.chip_read(handler, target, data),
        }
    }

    /// bsnes `bus.write(address, data)`
    #[inline]
    pub fn bus_write(&mut self, addr: u32, data: u8) {
        let (handler, target) = self.bus.lookup(addr);
        match handler {
            Handler::Unmapped => {}
            Handler::CpuRam => self.cpu.wram[target as usize & 0x1ffff] = data,
            Handler::CpuApu => self.cpu_write_apu(target, data),
            Handler::CpuIo => self.cpu_write_io(target, data),
            Handler::CpuDma => self.cpu_write_dma(target, data),
            Handler::PpuIo => {
                //PPU::writeIO: cpu.synchronizePPU()
                self.sync_resumed |= self.frame_events > 0 && self.ppu.clock() < 0;
                if self.strict.active && self.ppu.clock() < 0 {
                    self.strict_resume(crate::bsnes_state::Thread::Ppu);
                }
                let view = self.cpu.view();
                self.ppu.write_io(target, data, &view)
            }
            Handler::Rom => {
                if self.global_write_enable {
                    if let Some(v) = self.cart.rom.get_mut(target as usize) {
                        *v = data;
                    }
                }
            }
            Handler::Ram => {
                if let Some(v) = self.cart.ram.get_mut(target as usize) {
                    *v = data;
                }
            }
            _ => self.chip_write(handler, target, data),
        }
    }

    /// Side-effect free read for debuggers/cheats: only plain memory is visible.
    pub fn bus_peek(&mut self, addr: u32, data: u8) -> u8 {
        let (handler, target) = self.bus.lookup(addr);
        match handler {
            Handler::CpuRam => self.cpu.wram[target as usize & 0x1ffff],
            Handler::Rom => self.cart.rom.get(target as usize).copied().unwrap_or(data),
            Handler::Ram => self.cart.ram.get(target as usize).copied().unwrap_or(data),
            _ => data,
        }
    }

    // ------------------------------------------------------------ controllers

    pub(crate) fn controller_latch(&mut self, data: bool) {
        let vdisp = self.ppu.vdisp();
        let pio = self.cpu.io.pio;
        for port in 0..2 {
            let ctx = PortContext { input: &self.input, port, pio, vdisp };
            self.ports[port].latch(data, &ctx);
        }
    }

    pub(crate) fn controller_data(&mut self, port: usize) -> u8 {
        let vdisp = self.ppu.vdisp();
        let pio = self.cpu.io.pio;
        let ctx = PortContext { input: &self.input, port, pio, vdisp };
        self.ports[port].data(&ctx) & 3
    }

    pub(crate) fn controller_latch_gun(&mut self) {
        let vdisp = self.ppu.vdisp();
        let pio = self.cpu.io.pio;
        let ctx = PortContext { input: &self.input, port: 1, pio, vdisp };
        if let Some((x, y)) = self.ports[1].latch_gun(&ctx) {
            self.ppu.latch_counters_at(x, y);
        }
    }

    pub fn disassemble_pc(&mut self) -> String {
        let r = self.cpu.r.clone();
        self.disassemble(r.pc, r.e, r.p.m, r.p.x)
    }
}
