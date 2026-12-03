//! icd — port of bsnes `sfc/coprocessor/icd/*` (the Super Game Boy ICD2 chip), driving the
//! SameBoy port in the `gb` crate.
//!
//! Scheduling model (differs from bsnes coroutines): the S-CPU is master.  `clock` is in bsnes
//! `Thread::clock` units.  The host subtracts `cpu_clocks * icd.frequency()` after each CPU step
//! (bsnes `CPU::step` handles the ICD like the MSU1: after the CPU's own clocks) and then calls
//! [`Icd::run`], which executes `main()` while `clock < 0`.  `step(clocks)` adds
//! `clocks * cpu_frequency`.  `synchronizeCPU()` is a no-op; CPU-side `synchronizeCoprocessors()`
//! before an ICD I/O access maps to calling `run()` first.
//!
//! Deviations from bsnes:
//! * Cheats (`icd.cheats`, the SameBoy read_memory callback) are not supported.
//! * Audio is not pushed into an `Emulator::Stream`; samples are buffered as interleaved stereo
//!   i16 (SameBoy's raw `GB_sample_t`, bsnes divides by 32768 to get floats) and fetched with
//!   [`Icd::take_samples`]; the stream rate is [`Icd::sample_rate`] (`frequency / 128`, integer
//!   division as in bsnes, so it changes with the $6003 clock divider).  `system.runAhead` is not
//!   modelled (samples are always produced).
//! * The SameBoy `bitmap` (RGB pixel output) is kept enabled as in bsnes, but not exposed.
//! * Save states use a private format (`serialize`/`unserialize`).
//! * The boot ROMs of the Super Game Boy and Super Game Boy 2 are not embedded (bsnes carries
//!   them in `icd/boot-roms.cpp`): they are the console maker's code, so the host supplies the
//!   user's copies in [`Icd::boot_roms`] before [`Icd::load_game_boy`].

use gb::{cb, Callbacks, Gameboy, HighpassMode, VblankType};

/// Size of a Super Game Boy boot ROM.
pub const BOOT_ROM_SIZE: usize = 256;

/// The boot ROMs of the two Super Game Boy models, supplied by the host. Only the one for the
/// model on the board is needed.
#[derive(Clone, Default)]
pub struct BootRoms {
    pub sgb1: Option<Vec<u8>>,
    pub sgb2: Option<Vec<u8>>,
}

/// The ICD state touched by the SameBoy callbacks (bsnes `ICD` private members).
#[derive(Clone)]
struct State {
    packet: [[u8; 16]; 64],
    packet_size: u8, // uint7

    joyp_id: u8,       // uint2
    joyp_lock: bool,   // uint1
    pulse_lock: bool,  // uint1
    strobe_lock: bool, // uint1
    packet_lock: bool, // uint1
    joyp_packet: [u8; 16],
    packet_offset: u8, // uint4
    bit_data: u8,
    bit_offset: u8, // uint3

    output: [u8; 4 * 512],
    read_bank: u8,     // uint2
    read_address: u16, // uint9
    write_bank: u8,    // uint2

    r6003: u8,
    r6004: u8,
    r6005: u8,
    r6006: u8,
    r6007: u8,
    r7000: [u8; 16],
    mlt_req: u8,

    hcounter: u8,
    vcounter: u8,

    /// Pending audio (interleaved L/R).
    samples: Vec<i16>,
}

impl Default for State {
    fn default() -> Self {
        State {
            packet: [[0; 16]; 64],
            packet_size: 0,
            joyp_id: 0,
            joyp_lock: false,
            pulse_lock: false,
            strobe_lock: false,
            packet_lock: false,
            joyp_packet: [0; 16],
            packet_offset: 0,
            bit_data: 0,
            bit_offset: 0,
            output: [0; 4 * 512],
            read_bank: 0,
            read_address: 0,
            write_bank: 0,
            r6003: 0,
            r6004: 0,
            r6005: 0,
            r6006: 0,
            r6007: 0,
            r7000: [0; 16],
            mlt_req: 0,
            hcounter: 0,
            vcounter: 0,
            samples: Vec::new(),
        }
    }
}

/// Upper bound on buffered samples (stereo frames * 2) if the host never drains them.
const MAX_BUFFERED_SAMPLES: usize = 2 * 65536;

impl State {
    // ---------------- interface.cpp ----------------

    fn ppu_hreset(&mut self) {
        self.hcounter = 0;
        self.vcounter = self.vcounter.wrapping_add(1);
        if self.vcounter & 7 == 0 {
            self.write_bank = (self.write_bank + 1) & 3;
        }
    }

    fn ppu_vreset(&mut self) {
        self.hcounter = 0;
        self.vcounter = 0;
    }

    fn ppu_write(&mut self, color: u8) {
        let color = color & 3;
        let x = self.hcounter;
        self.hcounter = self.hcounter.wrapping_add(1);
        let y = (self.vcounter & 7) as usize;
        if x >= 160 {
            return; //unverified behavior
        }
        let address = (self.write_bank as usize * 512 + y * 2 + (x as usize / 8) * 16) & 0x7FF; // uint11
        self.output[address] = (self.output[address] << 1) | (color & 1 != 0) as u8;
        self.output[address + 1] = (self.output[address + 1] << 1) | (color & 2 != 0) as u8;
    }

    fn apu_write(&mut self, left: i16, right: i16) {
        if self.samples.len() >= MAX_BUFFERED_SAMPLES {
            self.samples.drain(..2);
        }
        self.samples.push(left);
        self.samples.push(right);
    }

    fn joyp_write_bits(&mut self, gb: &mut Gameboy, p14: bool, p15: bool) {
        //joypad handling
        if p14 && p15 {
            if !self.joyp_lock {
                self.joyp_lock = true;
                self.joyp_id = (self.joyp_id + 1) & 3;
                match self.mlt_req {
                    0 => self.joyp_id &= 0, //1-player mode
                    1 => self.joyp_id &= 1, //2-player mode
                    2 => self.joyp_id &= 3, //4-player mode (unverified; but the most likely behavior)
                    _ => self.joyp_id &= 3, //4-player mode
                }
            }
        }

        let joypad = match self.joyp_id {
            0 => self.r6004,
            1 => self.r6005,
            2 => self.r6006,
            _ => self.r6007,
        };

        let mut input: u8 = 0xf;
        if p14 && p15 {
            input = (0xf - self.joyp_id) & 0xf;
        }
        if !p14 {
            input &= joypad & 15; //d-pad
        }
        if !p15 {
            input &= (joypad >> 4) & 15; //buttons
        }

        gb.icd_set_joyp(input);

        if p14 && !p15 {
            self.joyp_lock ^= true;
        }

        //packet handling
        if !p14 && !p15 {
            //pulse
            self.pulse_lock = false;
            self.packet_offset = 0;
            self.bit_offset = 0;
            self.strobe_lock = true;
            self.packet_lock = false;
            return;
        }

        if self.pulse_lock {
            return;
        }

        if p14 && p15 {
            self.strobe_lock = false;
            return;
        }

        if self.strobe_lock {
            if p14 || p15 {
                //malformed packet
                self.packet_lock = false;
                self.pulse_lock = true;
                self.bit_offset = 0;
                self.packet_offset = 0;
            } else {
                return;
            }
        }

        //p14:0, p15:1 = 0
        //p14:1, p15:0 = 1
        let bit = !p15;
        self.strobe_lock = true;

        if self.packet_lock {
            if !p14 && p15 {
                if self.packet_size < 64 {
                    self.packet[self.packet_size as usize] = self.joyp_packet;
                    self.packet_size += 1;
                }
                self.packet_lock = false;
                self.pulse_lock = true;
            }
            return;
        }

        self.bit_data = ((bit as u8) << 7) | (self.bit_data >> 1);
        self.bit_offset = (self.bit_offset + 1) & 7;
        if self.bit_offset != 0 {
            return;
        }

        self.joyp_packet[self.packet_offset as usize] = self.bit_data;
        self.packet_offset = (self.packet_offset + 1) & 15;
        if self.packet_offset != 0 {
            return;
        }

        self.packet_lock = true;
    }
}

/// SameBoy callbacks (bsnes `namespace SameBoy` in icd.cpp).
impl Callbacks for State {
    fn mask(&self) -> u32 {
        // bsnes also installs read_memory (cheats), vblank (empty) and log (empty); vblank/log
        // are installed for fidelity, read_memory is omitted (cheats unsupported, identity).
        cb::ICD_HRESET | cb::ICD_VRESET | cb::ICD_PIXEL | cb::JOYP_WRITE | cb::RGB_ENCODE | cb::SAMPLE | cb::VBLANK | cb::LOG
    }
    fn icd_hreset(&mut self, _gb: &mut Gameboy) {
        self.ppu_hreset();
    }
    fn icd_vreset(&mut self, _gb: &mut Gameboy) {
        self.ppu_vreset();
    }
    fn icd_pixel(&mut self, _gb: &mut Gameboy, pixel: u8) {
        self.ppu_write(pixel);
    }
    fn joyp_write(&mut self, gb: &mut Gameboy, value: u8) {
        let p14 = value & 0x10 != 0;
        let p15 = value & 0x20 != 0;
        self.joyp_write_bits(gb, p14, p15);
    }
    fn rgb_encode(&mut self, r: u8, g: u8, b: u8) -> u32 {
        (r as u32) << 16 | (g as u32) << 8 | b as u32
    }
    fn sample(&mut self, _gb: &mut Gameboy, sample: &mut gb::Sample) {
        self.apu_write(sample.left, sample.right);
    }
    fn vblank(&mut self, _gb: &mut Gameboy, _ty: VblankType) {}
    fn log(&mut self, _gb: &mut Gameboy, _msg: &str) {}
}

/// The ICD2 coprocessor with its embedded Game Boy.
pub struct Icd {
    /// bsnes `Thread::clock`.
    pub clock: i64,
    /// bsnes `Thread::frequency` (changes with the $6003 divider).
    frequency: u32,
    /// S-CPU frequency (`cpu.frequency`).
    cpu_frequency: u32,
    /// Board revision (1 = SGB1, 2 = SGB2); informational, as in bsnes.
    pub revision: u32,
    /// Oscillator frequency from the board (0 = use the S-CPU clock, i.e. SGB1).
    pub frequency_override: u32,
    /// Set before `load_game_boy`.
    pub boot_roms: BootRoms,

    gb: Box<Gameboy>,
    s: State,

    rom: Option<Vec<u8>>,
    /// Frequency (`Frequency`) the Game Boy was initialised with (selects SGB1/SGB2 model).
    loaded_frequency: u32,
}

impl Default for Icd {
    fn default() -> Self {
        Self::new()
    }
}

impl Icd {
    pub fn new() -> Self {
        Icd {
            clock: 0,
            frequency: 0,
            cpu_frequency: 21_477_272,
            revision: 0,
            frequency_override: 0,
            boot_roms: BootRoms::default(),
            gb: Box::new(Gameboy::new(gb::model::SGB_NO_SFC)),
            s: State::default(),
            rom: None,
            loaded_frequency: 0,
        }
    }

    /// Optionally set the board parameters before `load_game_boy` (bsnes `Cartridge::loadICD`
    /// sets `Revision`/`Frequency` before `ICD::load`).  `power()` also accepts them and reloads
    /// the Game Boy if the model (SGB1 vs SGB2, chosen by `frequency != 0`) changes.
    pub fn configure(&mut self, revision: u32, frequency: u32) {
        self.revision = revision;
        self.frequency_override = frequency;
    }

    /// ICD::load: create the SameBoy instance and load the Game Boy cartridge
    /// ("program.rom" and optional "save.ram"). The boot ROM for the model must have been put
    /// in `boot_roms`.
    pub fn load_game_boy(&mut self, rom: Vec<u8>, save: Option<Vec<u8>>) -> Result<(), String> {
        if rom.len() < 0x150 {
            return Err("Game Boy ROM too small".into());
        }
        let frequency = self.frequency_override;
        let (model, name, boot) = if frequency == 0 {
            (gb::model::SGB_NO_SFC, "Super Game Boy", &self.boot_roms.sgb1)
        } else {
            (gb::model::SGB2_NO_SFC, "Super Game Boy 2", &self.boot_roms.sgb2)
        };
        let boot = boot.as_deref().ok_or_else(|| format!("{name} boot ROM not supplied"))?;
        if boot.len() != BOOT_ROM_SIZE {
            return Err(format!("{name} boot ROM must be {BOOT_ROM_SIZE} bytes, not {}", boot.len()));
        }
        let mut gb = Gameboy::new(model);
        gb.load_boot_rom(boot);
        gb.set_sample_rate_by_clocks(256.0);
        gb.set_highpass_filter_mode(HighpassMode::Accurate);
        // GB_set_rgb_encode_callback: refresh the RGB palettes with the encoder installed.
        gb.with_callbacks(&mut self.s, |gb| gb.refresh_rgb_palettes());
        gb.set_pixels_output(true);
        gb.load_rom(&rom);
        if let Some(save) = &save {
            gb.load_battery(save);
        }
        self.gb = Box::new(gb);
        self.rom = Some(rom);
        self.loaded_frequency = frequency;
        Ok(())
    }

    /// ICD::save: battery RAM ("save.ram"), or None if the cartridge has none.
    pub fn save_ram(&self) -> Option<Vec<u8>> {
        if self.rom.is_none() {
            return None;
        }
        self.gb.save_battery()
    }

    /// SGB1 uses the CPU oscillator (~2.4% faster than a real Game Boy).
    /// SGB2 uses a dedicated oscillator (same speed as a real Game Boy).
    fn clock_frequency(&self) -> u32 {
        if self.frequency_override != 0 {
            self.frequency_override
        } else {
            self.cpu_frequency
        }
    }

    /// ICD::power(reset=false).  `frequency` is the board oscillator (0 = derive from the S-CPU
    /// clock like bsnes); `cpu_frequency` is the S-CPU (master) clock, e.g. 21477272.
    pub fn power(&mut self, revision: u32, frequency: u32, cpu_frequency: u32) {
        self.revision = revision;
        self.frequency_override = frequency;
        self.cpu_frequency = cpu_frequency;
        if let Some(rom) = &self.rom {
            if (self.loaded_frequency == 0) != (frequency == 0) {
                // Model (SGB1/SGB2) changed since load: redo ICD::load with the current battery.
                let rom = rom.clone();
                let save = self.gb.save_battery();
                let _ = self.load_game_boy(rom, save);
            }
        }
        self.power_internal(false);
    }

    fn power_internal(&mut self, reset: bool) {
        let frequency = self.clock_frequency() / 5;
        // create(ICD::Enter, frequency)
        self.frequency = frequency;
        self.clock = 0;
        if !reset {
            self.s.samples.clear();
        }

        let s = &mut self.s;
        s.packet = [[0; 16]; 64];
        s.packet_size = 0;

        s.joyp_id = 0;
        s.joyp_lock = true;
        s.pulse_lock = true;
        s.strobe_lock = false;
        s.packet_lock = false;
        s.joyp_packet = [0; 16];
        s.packet_offset = 0;
        s.bit_data = 0;
        s.bit_offset = 0;

        s.output.fill(0xff);
        s.read_bank = 0;
        s.read_address = 0;
        s.write_bank = 0;

        s.r6003 = 0x00;
        s.r6004 = 0xff;
        s.r6005 = 0xff;
        s.r6006 = 0xff;
        s.r6007 = 0xff;
        s.r7000 = [0; 16];
        s.mlt_req = 0;

        s.hcounter = 0;
        s.vcounter = 0;

        self.gb.with_callbacks(&mut self.s, |gb| gb.reset());
    }

    /// Current thread frequency (bsnes `Thread::frequency`), used by the host as
    /// `icd.clock -= cpu_clocks * icd.frequency()`.
    pub fn frequency(&self) -> u32 {
        self.frequency
    }

    /// Audio stream rate in Hz (`frequency / 128`).
    pub fn sample_rate(&self) -> f64 {
        (self.frequency / 128) as f64
    }

    /// Move pending audio samples (interleaved stereo i16) into `out`.
    pub fn take_samples(&mut self, out: &mut Vec<i16>) {
        out.append(&mut self.s.samples);
    }

    /// Run the ICD until it catches up with the CPU (`while clock < 0 { main() }`).
    pub fn run(&mut self) {
        while self.clock < 0 {
            self.main();
        }
    }

    fn step(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
    }

    /// One `ICD::main()` regardless of the clocks (bsnes's thread entered by runToSave).
    pub fn main_once(&mut self) {
        self.main();
    }

    /// ICD::main
    fn main(&mut self) {
        if self.s.r6003 & 0x80 != 0 && self.rom.is_some() {
            let clocks = self.gb.with_callbacks(&mut self.s, |gb| gb.run());
            self.step(clocks >> 1);
        } else {
            //DMG halted
            self.s.apu_write(0, 0);
            self.step(128);
        }
    }

    // ---------------- io.cpp ----------------

    pub fn read_io(&mut self, addr: u32, data: u8) -> u8 {
        let addr = addr & 0x40ffff;
        let s = &mut self.s;

        //LY counter
        if addr == 0x6000 {
            return (s.vcounter & !7) | s.write_bank;
        }

        //command ready port
        if addr == 0x6002 {
            let data = (s.packet_size > 0) as u8;
            if data != 0 {
                s.r7000 = s.packet[0];
                s.packet_size -= 1;
                for n in 0..s.packet_size as usize {
                    s.packet[n] = s.packet[n + 1];
                }
            }
            return data;
        }

        //ICD2 revision
        if addr == 0x600f {
            return 0x21;
        }

        //command port
        if (addr & 0x40fff0) == 0x7000 {
            return s.r7000[(addr & 15) as usize];
        }

        //VRAM port
        if addr == 0x7800 {
            let data = s.output[s.read_bank as usize * 512 + s.read_address as usize];
            s.read_address = (s.read_address + 1) & 511;
            return data;
        }

        let _ = data;
        0x00
    }

    pub fn write_io(&mut self, addr: u32, data: u8) {
        let addr = addr & 0xffff;

        //VRAM port
        if addr == 0x6001 {
            self.s.read_bank = data & 3;
            self.s.read_address = 0;
            return;
        }

        //control port
        //d7: 0 = halt, 1 = reset
        //d5,d4: 0 = 1-player, 1 = 2-player, 2 = 4-player, 3 = ???
        //d1,d0: 0 = frequency divider (clock rate adjust)
        if addr == 0x6003 {
            if (self.s.r6003 & 0x80) == 0x00 && (data & 0x80) == 0x80 {
                self.power_internal(true); //soft reset
            }

            let s = &mut self.s;
            s.mlt_req = (data >> 4) & 3;
            // joypID &= ~0 / ~1 / ~3 (uint2)
            match s.mlt_req {
                0 => s.joyp_id &= 3,
                1 => s.joyp_id &= !1 & 3,
                _ => s.joyp_id &= !3 & 3,
            }

            let frequency = self.clock_frequency();
            self.frequency = match data & 3 {
                0 => frequency / 4, //fast (glitchy, even on real hardware)
                1 => frequency / 5, //normal
                2 => frequency / 7, //slow
                _ => frequency / 9, //very slow
            };
            // stream->setFrequency(this->frequency / 128): see sample_rate()
            self.s.r6003 = data;
            return;
        }

        match addr {
            0x6004 => self.s.r6004 = data, //joypad 1
            0x6005 => self.s.r6005 = data, //joypad 2
            0x6006 => self.s.r6006 = data, //joypad 3
            0x6007 => self.s.r6007 = data, //joypad 4
            _ => {}
        }
    }

    // ---------------- serialization.cpp ----------------

    pub fn serialize(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"ICD2");
        out.extend_from_slice(&1u32.to_le_bytes());
        // Thread::serialize
        out.extend_from_slice(&self.frequency.to_le_bytes());
        out.extend_from_slice(&self.clock.to_le_bytes());

        let state = self.gb.save_state();
        out.extend_from_slice(&(state.len() as u32).to_le_bytes());
        out.extend_from_slice(&state);

        let s = &self.s;
        for p in &s.packet {
            out.extend_from_slice(p);
        }
        out.push(s.packet_size);
        out.push(s.joyp_id);
        out.push(s.joyp_lock as u8);
        out.push(s.pulse_lock as u8);
        out.push(s.strobe_lock as u8);
        out.push(s.packet_lock as u8);
        out.extend_from_slice(&s.joyp_packet);
        out.push(s.packet_offset);
        out.push(s.bit_data);
        out.push(s.bit_offset);
        out.extend_from_slice(&s.output);
        out.push(s.read_bank);
        out.extend_from_slice(&s.read_address.to_le_bytes());
        out.push(s.write_bank);
        out.push(s.r6003);
        out.push(s.r6004);
        out.push(s.r6005);
        out.push(s.r6006);
        out.push(s.r6007);
        out.extend_from_slice(&s.r7000);
        out.push(s.mlt_req);
        out.push(s.hcounter);
        out.push(s.vcounter);
        out
    }

    pub fn unserialize(&mut self, data: &[u8]) -> Result<(), String> {
        let mut pos = 0usize;
        let mut take = |n: usize| -> Result<&[u8], String> {
            if pos + n > data.len() {
                return Err("ICD state truncated".into());
            }
            let r = &data[pos..pos + n];
            pos += n;
            Ok(r)
        };
        if take(4)? != b"ICD2" {
            return Err("not an ICD state".into());
        }
        let version = u32::from_le_bytes(take(4)?.try_into().unwrap());
        if version != 1 {
            return Err(format!("unsupported ICD state version {version}"));
        }
        let frequency = u32::from_le_bytes(take(4)?.try_into().unwrap());
        let clock = i64::from_le_bytes(take(8)?.try_into().unwrap());
        let len = u32::from_le_bytes(take(4)?.try_into().unwrap()) as usize;
        let gb_state = take(len)?.to_vec();

        let mut s = self.s.clone();
        for p in s.packet.iter_mut() {
            p.copy_from_slice(take(16)?);
        }
        let b = |x: &[u8]| x[0];
        s.packet_size = b(take(1)?) & 0x7f;
        s.joyp_id = b(take(1)?) & 3;
        s.joyp_lock = b(take(1)?) != 0;
        s.pulse_lock = b(take(1)?) != 0;
        s.strobe_lock = b(take(1)?) != 0;
        s.packet_lock = b(take(1)?) != 0;
        s.joyp_packet.copy_from_slice(take(16)?);
        s.packet_offset = b(take(1)?) & 15;
        s.bit_data = b(take(1)?);
        s.bit_offset = b(take(1)?) & 7;
        s.output.copy_from_slice(take(4 * 512)?);
        s.read_bank = b(take(1)?) & 3;
        s.read_address = u16::from_le_bytes(take(2)?.try_into().unwrap()) & 511;
        s.write_bank = b(take(1)?) & 3;
        s.r6003 = b(take(1)?);
        s.r6004 = b(take(1)?);
        s.r6005 = b(take(1)?);
        s.r6006 = b(take(1)?);
        s.r6007 = b(take(1)?);
        s.r7000.copy_from_slice(take(16)?);
        s.mlt_req = b(take(1)?);
        s.hcounter = b(take(1)?);
        s.vcounter = b(take(1)?);

        let s_ptr = &mut self.s;
        self.gb.with_callbacks(s_ptr, |gb| gb.load_state(&gb_state))?;
        s.samples = std::mem::take(&mut self.s.samples);
        self.s = s;
        self.frequency = frequency;
        self.clock = clock;
        Ok(())
    }

    /// bsnes `ICD::serialize` in bsnes's layout: Thread, SameBoy's own state
    /// (`GB_save_state_to_buffer`, `GB_get_save_state_size` bytes), then the ICD registers.
    pub fn serialize_bsnes(&mut self, st: &mut savestate::bsnes::Stream) {
        st.u32(&mut self.frequency);
        st.u64(&mut self.clock);

        if st.loading() {
            let mut data = vec![0u8; self.gb.sameboy_state_size()];
            st.bytes(&mut data);
            //bsnes ignores GB_load_state_from_buffer's result
            let _ = self.gb.with_callbacks(&mut self.s, |gb| gb.load_state_sameboy(&data));
        } else {
            let mut data = self.gb.save_state_sameboy();
            st.bytes(&mut data);
        }

        let s = &mut self.s;
        for p in s.packet.iter_mut() {
            st.bytes(p);
        }
        st.u8(&mut s.packet_size);
        st.u8(&mut s.joyp_id);
        st.bool(&mut s.joyp_lock);
        st.bool(&mut s.pulse_lock);
        st.bool(&mut s.strobe_lock);
        st.bool(&mut s.packet_lock);
        st.bytes(&mut s.joyp_packet);
        st.u8(&mut s.packet_offset);
        st.u8(&mut s.bit_data);
        st.u8(&mut s.bit_offset);
        st.bytes(&mut s.output);
        st.u8(&mut s.read_bank);
        st.u16(&mut s.read_address);
        st.u8(&mut s.write_bank);
        st.u8(&mut s.r6003);
        st.u8(&mut s.r6004);
        st.u8(&mut s.r6005);
        st.u8(&mut s.r6006);
        st.u8(&mut s.r6007);
        st.bytes(&mut s.r7000);
        st.u8(&mut s.mlt_req);
        st.u8(&mut s.hcounter);
        st.u8(&mut s.vcounter);
        //nall Natural<N> assignments mask to the declared width
        s.packet_size &= 0x7f;
        s.joyp_id &= 3;
        s.packet_offset &= 15;
        s.bit_offset &= 7;
        s.read_bank &= 3;
        s.read_address &= 511;
        s.write_bank &= 3;
    }

    /// Access to the embedded Game Boy (for debugging/tests).
    pub fn gameboy(&self) -> &Gameboy {
        &self.gb
    }

    /// bsnes: `GB_random_set_enabled(configuration.hacks.entropy != "None")`.
    pub fn set_random_enabled(enabled: bool) {
        gb::random::set_enabled(enabled);
    }
}
