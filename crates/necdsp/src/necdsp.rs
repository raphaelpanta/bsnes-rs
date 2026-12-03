//! SNES glue for the NEC uPD7725/uPD96050 (port of bsnes `sfc/coprocessor/necdsp`).

use crate::upd96050::{Revision, Upd96050};
use std::ops::{Deref, DerefMut};

/// NEC DSP coprocessor (DSP-1/1B/2/3/4 on uPD7725, ST010/ST011 on uPD96050).
///
/// Derefs to the [`Upd96050`] core, so `necdsp.revision`, `necdsp.program_rom`,
/// `necdsp.data_rom`, `necdsp.data_ram`, `necdsp.regs`, ... are directly accessible.
#[derive(savestate::Serializable, Debug, Clone)]
pub struct NecDsp {
    /// bsnes `Thread::clock` equivalent. Negative = DSP is behind the CPU.
    pub clock: i64,
    pub core: Upd96050,
    /// bsnes `NECDSP::Frequency` (oscillator; 7.6 MHz / 11 MHz defaults set by the loader).
    #[savestate(skip)]
    frequency: u32,
    /// S-CPU frequency given at `power()`; each DSP cycle adds this to `clock`.
    #[savestate(skip)]
    cpu_frequency: u32,
}

impl Deref for NecDsp {
    type Target = Upd96050;
    fn deref(&self) -> &Upd96050 {
        &self.core
    }
}

impl DerefMut for NecDsp {
    fn deref_mut(&mut self) -> &mut Upd96050 {
        &mut self.core
    }
}

impl Default for NecDsp {
    fn default() -> Self {
        Self::new()
    }
}

impl NecDsp {
    /// Default uPD7725 oscillator frequency used by bsnes when the manifest has none.
    pub const UPD7725_DEFAULT_FREQUENCY: u32 = 7_600_000;
    /// Default uPD96050 oscillator frequency used by bsnes when the manifest has none.
    pub const UPD96050_DEFAULT_FREQUENCY: u32 = 11_000_000;

    pub fn new() -> Self {
        Self { clock: 0, core: Upd96050::new(), frequency: 0, cpu_frequency: 0 }
    }

    pub fn set_frequency(&mut self, hz: u32) {
        self.frequency = hz;
    }

    pub fn frequency(&self) -> u32 {
        self.frequency
    }

    /// bsnes `NECDSP::power()`: resets the core and (re)creates the thread (clock = 0).
    pub fn power(&mut self, cpu_frequency: u32) {
        self.core.power();
        self.cpu_frequency = cpu_frequency;
        self.clock = 0;
    }

    /// Run the DSP until it has caught up with the CPU (`clock >= 0`).
    pub fn run(&mut self) {
        if self.cpu_frequency == 0 {
            return; // not powered: would never advance
        }
        while self.clock < 0 {
            self.main();
        }
    }

    /// bsnes `NECDSP::main()` (minus synchronizeCPU, which is a no-op here).
    pub fn main(&mut self) {
        self.core.exec();
        self.step(1);
    }

    pub fn step(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
    }

    /// bsnes `NECDSP::read` for the processor `map` nodes: address bit 0 (after
    /// the bus mask reduction) selects SR (1) or DR (0).
    pub fn read(&mut self, address: u32, _data: u8) -> u8 {
        self.run();
        if address & 1 != 0 {
            self.core.read_sr()
        } else {
            self.core.read_dr()
        }
    }

    pub fn write(&mut self, address: u32, data: u8) {
        self.run();
        if address & 1 != 0 {
            self.core.write_sr(data)
        } else {
            self.core.write_dr(data)
        }
    }

    /// bsnes `NECDSP::readRAM` (uPD96050 data RAM window; address is truncated to 12 bits).
    pub fn read_ram(&mut self, address: u32, _data: u8) -> u8 {
        self.run();
        self.core.read_dp(address)
    }

    pub fn write_ram(&mut self, address: u32, data: u8) {
        self.run();
        self.core.write_dp(address, data)
    }

    /// bsnes `NECDSP::firmware()`: program ROM (3 bytes LE per word) followed by
    /// data ROM (2 bytes LE per word). 2048/1024 words for uPD7725, 16384/2048 for uPD96050.
    /// (bsnes returns an empty vector when the cartridge has no LLE NECDSP; the host
    /// should not call this in that case.)
    pub fn firmware(&self) -> Vec<u8> {
        let (plength, dlength) = match self.core.revision {
            Revision::Upd7725 => (2048, 1024),
            Revision::Upd96050 => (16384, 2048),
        };
        let mut buffer = Vec::with_capacity(plength * 3 + dlength * 2);
        for n in 0..plength {
            let w = self.core.program_rom[n];
            buffer.push(w as u8);
            buffer.push((w >> 8) as u8);
            buffer.push((w >> 16) as u8);
        }
        for n in 0..dlength {
            let w = self.core.data_rom[n];
            buffer.push(w as u8);
            buffer.push((w >> 8) as u8);
        }
        buffer
    }

    /// Load program ROM: 3 bytes little-endian per 24-bit word (bsnes `readl(3)`).
    /// Clears the whole ROM first; loads `min(len/3, 16384)` words
    /// (a 6 KiB uPD7725 image yields 2048 words, a 48 KiB uPD96050 image 16384).
    pub fn load_program_rom(&mut self, bytes: &[u8]) {
        self.core.program_rom.iter_mut().for_each(|w| *w = 0);
        for (n, c) in bytes.chunks_exact(3).take(16384).enumerate() {
            self.core.program_rom[n] = c[0] as u32 | (c[1] as u32) << 8 | (c[2] as u32) << 16;
        }
    }

    /// Load data ROM: 2 bytes little-endian per word (bsnes `readl(2)`); 1024 words for
    /// uPD7725, 2048 for uPD96050 (here `min(len/2, 2048)`). Clears the ROM first.
    pub fn load_data_rom(&mut self, bytes: &[u8]) {
        self.core.data_rom.iter_mut().for_each(|w| *w = 0);
        for (n, c) in bytes.chunks_exact(2).take(2048).enumerate() {
            self.core.data_rom[n] = c[0] as u16 | (c[1] as u16) << 8;
        }
    }

    /// Load data RAM (save file): 2 bytes little-endian per word; bsnes reads 256 words
    /// for uPD7725 and 2048 for uPD96050 (here `min(len/2, 2048)`). Clears the RAM first.
    pub fn load_data_ram(&mut self, bytes: &[u8]) {
        self.core.data_ram.iter_mut().for_each(|w| *w = 0);
        for (n, c) in bytes.chunks_exact(2).take(2048).enumerate() {
            self.core.data_ram[n] = c[0] as u16 | (c[1] as u16) << 8;
        }
    }

    /// Data RAM as bsnes saves it: 256 words (512 bytes) for uPD7725, 2048 words
    /// (4096 bytes) for uPD96050, each 2 bytes little-endian.
    pub fn save_data_ram(&self) -> Vec<u8> {
        let words = match self.core.revision {
            Revision::Upd7725 => 256,
            Revision::Upd96050 => 2048,
        };
        let mut out = Vec::with_capacity(words * 2);
        for n in 0..words {
            let w = self.core.data_ram[n];
            out.push(w as u8);
            out.push((w >> 8) as u8);
        }
        out
    }
}

impl NecDsp {
    /// bsnes `NECDSP::serialize` (uPD96050, then Thread). Each `main()` runs one whole
    /// instruction, so the thread is always at the top of its loop (nothing for `runToSave`).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        self.core.serialize_bsnes(s);
        let mut frequency = self.frequency;
        s.u32(&mut frequency);
        s.u64(&mut self.clock);
    }
}
