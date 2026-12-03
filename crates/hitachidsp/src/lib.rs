//! Hitachi HG51B S169 (Cx4) coprocessor — port of bsnes
//! `processor/hg51b/*`, `sfc/coprocessor/hitachidsp/*` and `sfc/coprocessor/cx4/*`
//! (the Cx4 high-level emulation).
//!
//! Scheduling: there are no coroutines. The S-CPU is master; the host advances
//! the chip with `dsp.clock -= cpu_clocks * dsp.frequency()` and then calls
//! [`HitachiDsp::run`], which executes `main()` while `clock < 0`. Each
//! `step(clocks)` adds `clocks * cpu_frequency` (as given to [`HitachiDsp::power`]).

pub mod cx4;
pub mod hg51b;
pub mod tables;

pub use cx4::{Cx4, Cx4Host};
pub use hg51b::{Hg51b, Hg51bState};

/// Host services required by the HitachiDSP glue.
/// Host methods must never call back into the chip.
pub trait HitachiHost {
    /// `cpu.irq(line)`: drive the coprocessor IRQ line into the S-CPU.
    fn set_cpu_irq(&mut self, line: bool);
}

/// `Bus::mirror(addr, size)`.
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

/// `SuperFamicom::HitachiDSP` (HG51B + Thread).
#[derive(savestate::Serializable, Clone)]
pub struct HitachiDsp {
    /// bsnes `Thread::clock`.
    pub clock: i64,
    /// Program ROM (`ReadableMemory rom`).
    #[savestate(skip)]
    pub rom: Vec<u8>,
    /// Save RAM (`WritableMemory ram`).
    pub ram: Vec<u8>,
    /// `HG51B::dataROM` (uint24 words).
    #[savestate(skip)]
    pub data_rom: [u32; 1024],
    /// `HG51B::dataRAM`.
    pub data_ram: [u8; 3072],
    /// `Roms` (1 or 2).
    #[savestate(skip)]
    pub roms: u32,
    /// `Mapping` (0 or 1).
    #[savestate(skip)]
    pub mapping: u32,
    /// `Frequency` (oscillator, default 20 MHz).
    #[savestate(skip)]
    pub frequency_hz: u32,
    /// `cartridge.has.HitachiDSP` — gates [`HitachiDsp::firmware`].
    #[savestate(skip)]
    pub present: bool,
    /// S-CPU frequency (used by `step`), set at `power`.
    #[savestate(skip)]
    pub cpu_frequency: u32,
    /// HG51B core state (registers, IO, instruction cache, stack).
    pub core: Hg51bState,
}

impl Default for HitachiDsp {
    fn default() -> Self {
        Self::new()
    }
}

/// Context that lets the HitachiDSP implement the [`Hg51b`] trait while also
/// borrowing the host (for the IRQ line).
pub struct HitachiDspContext<'a, H: HitachiHost> {
    pub dsp: &'a mut HitachiDsp,
    pub host: &'a mut H,
}

impl<H: HitachiHost> Hg51b for HitachiDspContext<'_, H> {
    #[inline]
    fn hg(&mut self) -> &mut Hg51bState {
        &mut self.dsp.core
    }
    #[inline]
    fn hg_ref(&self) -> &Hg51bState {
        &self.dsp.core
    }
    #[inline]
    fn data_rom(&self) -> &[u32; 1024] {
        &self.dsp.data_rom
    }
    #[inline]
    fn data_ram(&mut self) -> &mut [u8; 3072] {
        &mut self.dsp.data_ram
    }
    fn is_rom(&self, address: u32) -> bool {
        self.dsp.address_rom(address).is_some()
    }
    fn is_ram(&self, address: u32) -> bool {
        self.dsp.address_ram(address).is_some()
    }
    fn read(&mut self, address: u32) -> u8 {
        self.dsp.hg_read(address)
    }
    fn write(&mut self, address: u32, data: u8) {
        self.dsp.hg_write(self.host, address, data)
    }
    /// `HitachiDSP::step`.
    fn step(&mut self, clocks: u32) {
        self.hg51b_step(clocks);
        self.dsp.clock += clocks as i64 * self.dsp.cpu_frequency as i64;
        // synchronizeCPU(): no-op in this scheduling model.
    }
    /// `HitachiDSP::halt`.
    fn halt(&mut self) {
        self.hg51b_halt();
        self.dsp.raise_irq_on_halt(self.host);
    }
}

impl HitachiDsp {
    pub fn new() -> Self {
        HitachiDsp {
            clock: 0,
            rom: Vec::new(),
            ram: Vec::new(),
            data_rom: [0; 1024],
            data_ram: [0; 3072],
            roms: 1,
            mapping: 0,
            frequency_hz: 20_000_000,
            present: false,
            cpu_frequency: 0,
            core: Hg51bState::default(),
        }
    }

    pub fn set_frequency(&mut self, hz: u32) {
        self.frequency_hz = hz;
    }

    pub fn frequency(&self) -> u32 {
        self.frequency_hz
    }

    /// `HitachiDSP::power()`: `HG51B::power()` + `create(Enter, Frequency)` (clock = 0).
    pub fn power(&mut self, cpu_frequency: u32) {
        self.core.power();
        self.cpu_frequency = cpu_frequency;
        self.clock = 0;
    }

    /// `HitachiDSP::unload()`.
    pub fn unload(&mut self) {
        self.rom.clear();
        self.ram.clear();
    }

    /// Borrow the chip and host as an [`Hg51b`] implementor.
    pub fn context<'a, H: HitachiHost>(&'a mut self, host: &'a mut H) -> HitachiDspContext<'a, H> {
        HitachiDspContext { dsp: self, host }
    }

    /// Run `main()` iterations until the chip has caught up (`clock >= 0`).
    pub fn run<H: HitachiHost>(&mut self, host: &mut H) {
        let mut ctx = self.context(host);
        while ctx.dsp.clock < 0 {
            ctx.main();
        }
    }

    pub fn running(&self) -> bool {
        self.core.running()
    }

    pub fn busy(&self) -> bool {
        self.core.busy()
    }

    fn raise_irq_on_halt<H: HitachiHost>(&mut self, host: &mut H) {
        if !self.core.io.irq {
            self.core.r.i = true;
            host.set_cpu_irq(true);
        }
    }

    // ------------------------------------------------------------ cartridge load

    /// `loadHitachiDSP` prologue: clear dataROM/dataRAM and set Roms/Mapping/Frequency.
    /// `oscillator` is the board oscillator frequency if present (default 20 MHz).
    /// Sets `present = true` (bsnes sets `has.HitachiDSP` only on the non-HLE path;
    /// callers using the Cx4 HLE should set `present = false` afterwards).
    pub fn load_setup(&mut self, roms: u32, mapping: u32, oscillator: Option<u32>) {
        self.data_rom = [0; 1024];
        self.data_ram = [0; 3072];
        self.frequency_hz = oscillator.unwrap_or(20_000_000);
        self.roms = roms;
        self.mapping = mapping;
        self.present = true;
    }

    /// Fill `data_rom` from the built-in `staticDataROM` table (used when the
    /// data ROM firmware file is absent).
    pub fn load_static_data_rom(&mut self) {
        self.load_data_rom_bytes(&tables::STATIC_DATA_ROM);
    }

    /// Fill `data_rom` from a firmware file (`fp->readl(3)` per word: 3-byte
    /// little-endian). Missing bytes read as 0.
    pub fn load_data_rom_bytes(&mut self, bytes: &[u8]) {
        for n in 0..1024 {
            let b = |i: usize| bytes.get(n * 3 + i).copied().unwrap_or(0) as u32;
            self.data_rom[n] = b(0) | b(1) << 8 | b(2) << 16;
        }
    }

    /// Fill `data_ram` from a file (`fp->readl(1)` per byte).
    pub fn load_data_ram_bytes(&mut self, bytes: &[u8]) {
        for (n, d) in self.data_ram.iter_mut().enumerate() {
            *d = bytes.get(n).copied().unwrap_or(0);
        }
    }

    /// `HitachiDSP::firmware()`: data ROM as 3072 bytes (empty if not present).
    pub fn firmware(&self) -> Vec<u8> {
        let mut buffer = Vec::new();
        if !self.present {
            return buffer;
        }
        buffer.reserve(1024 * 3);
        for &w in self.data_rom.iter() {
            buffer.push(w as u8);
            buffer.push((w >> 8) as u8);
            buffer.push((w >> 16) as u8);
        }
        buffer
    }

    // ------------------------------------------------------- HG51B read/write

    /// `HitachiDSP::read` (HG51B side; `hitachidsp.active()` is true).
    fn hg_read(&mut self, address: u32) -> u8 {
        if let Some(l) = self.address_rom(address) {
            return self.rom_read(l, 0);
        }
        if let Some(l) = self.address_ram(address) {
            return self.read_ram_inner(l, 0);
        }
        if let Some(l) = self.address_dram(address) {
            return self.read_dram_inner(l, 0);
        }
        if let Some(l) = self.address_io(address) {
            return self.read_io_inner(l, 0);
        }
        0x00
    }

    /// `HitachiDSP::write` (HG51B side).
    fn hg_write<H: HitachiHost>(&mut self, host: &mut H, address: u32, data: u8) {
        if self.address_rom(address).is_some() {
            return; //writeROM: no-op
        }
        if let Some(l) = self.address_ram(address) {
            return self.write_ram_inner(l, data);
        }
        if let Some(l) = self.address_dram(address) {
            return self.write_dram_inner(l, data);
        }
        if let Some(l) = self.address_io(address) {
            self.write_io_inner(host, l, data);
        }
    }

    // ---------------------------------------------------------------- ROM

    pub fn address_rom(&self, address: u32) -> Option<u32> {
        //00-3f,80-bf:8000-ffff; c0-ff:0000-ffff
        if (address & 0x408000) == 0x008000 || (address & 0xc00000) == 0xc00000 {
            if self.mapping == 0 {
                let address = (address & 0x3f0000) >> 1 | (address & 0x7fff);
                return Some(address & 0x1fffff);
            } else {
                return Some(address & 0x3fffff);
            }
        }
        None
    }

    fn rom_read(&self, address: u32, data: u8) -> u8 {
        let address = bus_mirror(address, self.rom.len() as u32);
        self.rom.get(address as usize).copied().unwrap_or(data)
    }

    /// CPU-side `readROM` (`hitachidsp.active()` is false here).
    pub fn read_rom<H: HitachiHost>(&mut self, _host: &mut H, address: u32, data: u8) -> u8 {
        if !self.busy() {
            //if(Roms == 2 && mmio.r1f52 == 1 && address >= (bit::round(rom.size()) >> 1)) return 0x00;
            return self.rom_read(address, data);
        }
        //DSP has the bus acquired: CPU reads from 00:ffc0-ffff return IO registers (including reset vector overrides)
        if self.mapping == 0 && (address & 0xbfffc0) == 0x007fc0 {
            return self.read_io_inner(0x7f40 | address & 0x3f, 0);
        }
        if self.mapping != 0 && (address & 0xbfffc0) == 0x00ffc0 {
            return self.read_io_inner(0x7f40 | address & 0x3f, 0);
        }
        data
    }

    pub fn write_rom<H: HitachiHost>(&mut self, _host: &mut H, _address: u32, _data: u8) {}

    // ---------------------------------------------------------------- RAM

    pub fn address_ram(&self, address: u32) -> Option<u32> {
        if self.mapping == 0 {
            //70-77:0000-7fff
            if (address & 0xf88000) == 0x700000 {
                let address = (address & 0x070000) >> 1 | (address & 0x7fff);
                return Some(address & 0x03ffff);
            }
        } else {
            //30-3f,b0-bf:6000-7fff
            if (address & 0x70e000) == 0x306000 {
                let address = (address & 0x0f0000) >> 3 | (address & 0x1fff);
                return Some(address & 0x01ffff);
            }
        }
        None
    }

    fn read_ram_inner(&self, address: u32, _data: u8) -> u8 {
        if self.ram.is_empty() {
            return 0x00; //not open bus
        }
        self.ram[bus_mirror(address, self.ram.len() as u32) as usize]
    }

    fn write_ram_inner(&mut self, address: u32, data: u8) {
        if self.ram.is_empty() {
            return;
        }
        let a = bus_mirror(address, self.ram.len() as u32) as usize;
        self.ram[a] = data;
    }

    pub fn read_ram<H: HitachiHost>(&mut self, _host: &mut H, address: u32, data: u8) -> u8 {
        self.read_ram_inner(address, data)
    }

    pub fn write_ram<H: HitachiHost>(&mut self, _host: &mut H, address: u32, data: u8) {
        self.write_ram_inner(address, data)
    }

    // ---------------------------------------------------------------- DRAM

    pub fn address_dram(&self, address: u32) -> Option<u32> {
        if self.mapping == 0 {
            //00-3f,80-bf:6000-6bff,7000-7bff
            if (address & 0x40e000) == 0x006000 && (address & 0x0c00) != 0x0c00 {
                return Some(address & 0x0fff);
            }
        } else {
            //00-2f,80-af:6000-6bff,7000-7bff
            if (address & 0x40e000) == 0x006000
                && (address & 0x0c00) != 0x0c00
                && (address & 0x300000) != 0x300000
            {
                return Some(address & 0x0fff);
            }
        }
        None
    }

    fn read_dram_inner(&self, address: u32, data: u8) -> u8 {
        let address = address & 0xfff;
        if address >= 0xc00 {
            return data;
        }
        self.data_ram[address as usize]
    }

    fn write_dram_inner(&mut self, address: u32, data: u8) {
        let address = address & 0xfff;
        if address >= 0xc00 {
            return;
        }
        self.data_ram[address as usize] = data;
    }

    pub fn read_dram<H: HitachiHost>(&mut self, _host: &mut H, address: u32, data: u8) -> u8 {
        self.read_dram_inner(address, data)
    }

    pub fn write_dram<H: HitachiHost>(&mut self, _host: &mut H, address: u32, data: u8) {
        self.write_dram_inner(address, data)
    }

    // ---------------------------------------------------------------- IO

    pub fn address_io(&self, address: u32) -> Option<u32> {
        if self.mapping == 0 {
            //00-3f,80-bf:6c00-6fff,7c00-7fff
            if (address & 0x40ec00) == 0x006c00 {
                return Some(address & 0x03ff);
            }
        } else {
            //00-2f,80-af:6c00-6fff,7c00-7fff
            if (address & 0x40ec00) == 0x006c00 && (address & 0x300000) != 0x300000 {
                return Some(address & 0x03ff);
            }
        }
        None
    }

    fn read_io_inner(&self, address: u32, _data: u8) -> u8 {
        let address = 0x7c00 | (address & 0x03ff);
        let io = &self.core.io;
        let r = &self.core.r;

        match address {
            0x7f40 => return io.dma.source as u8,
            0x7f41 => return (io.dma.source >> 8) as u8,
            0x7f42 => return (io.dma.source >> 16) as u8,
            0x7f43 => return io.dma.length as u8,
            0x7f44 => return (io.dma.length >> 8) as u8,
            0x7f45 => return io.dma.target as u8,
            0x7f46 => return (io.dma.target >> 8) as u8,
            0x7f47 => return (io.dma.target >> 16) as u8,
            0x7f48 => return io.cache.page,
            0x7f49 => return io.cache.base as u8,
            0x7f4a => return (io.cache.base >> 8) as u8,
            0x7f4b => return (io.cache.base >> 16) as u8,
            0x7f4c => return io.cache.lock[0] as u8 | (io.cache.lock[1] as u8) << 1,
            0x7f4d => return io.cache.pb as u8,
            0x7f4e => return (io.cache.pb >> 8) as u8,
            0x7f4f => return io.cache.pc,
            0x7f50 => return io.wait.ram | io.wait.rom << 4,
            0x7f51 => return io.irq as u8,
            0x7f52 => return io.rom as u8,
            0x7f53..=0x7f57 | 0x7f59 | 0x7f5b..=0x7f5f => {
                return io.suspend.enable as u8
                    | (r.i as u8) << 1
                    | (self.core.running() as u8) << 6
                    | (self.core.busy() as u8) << 7;
            }
            _ => {}
        }

        //vectors
        if (0x7f60..=0x7f7f).contains(&address) {
            return io.vector[(address & 0x1f) as usize];
        }

        //registers
        if (0x7f80..=0x7faf).contains(&address) || (0x7fc0..=0x7fef).contains(&address) {
            let address = address & 0x3f;
            let g = r.gpr[(address / 3) as usize];
            return (g >> (8 * (address % 3))) as u8;
        }

        0x00
    }

    fn write_io_inner<H: HitachiHost>(&mut self, host: &mut H, address: u32, data: u8) {
        let address = 0x7c00 | (address & 0x03ff);
        let d = data as u32;
        let core = &mut self.core;
        let io = &mut core.io;

        match address {
            0x7f40 => return io.dma.source = io.dma.source & 0xffff00 | d,
            0x7f41 => return io.dma.source = io.dma.source & 0xff00ff | d << 8,
            0x7f42 => return io.dma.source = io.dma.source & 0x00ffff | d << 16,

            0x7f43 => return io.dma.length = io.dma.length & 0xff00 | d as u16,
            0x7f44 => return io.dma.length = io.dma.length & 0x00ff | (d as u16) << 8,

            0x7f45 => return io.dma.target = io.dma.target & 0xffff00 | d,
            0x7f46 => return io.dma.target = io.dma.target & 0xff00ff | d << 8,
            0x7f47 => {
                io.dma.target = io.dma.target & 0x00ffff | d << 16;
                if io.halt {
                    io.dma.enable = true;
                }
                return;
            }

            0x7f48 => {
                io.cache.page = data & 1;
                if io.halt {
                    core.r.pb = io.cache.pb;
                    io.cache.preload = true;
                    io.cache.enable = true;
                }
                return;
            }

            0x7f49 => return io.cache.base = io.cache.base & 0xffff00 | d,
            0x7f4a => return io.cache.base = io.cache.base & 0xff00ff | d << 8,
            0x7f4b => return io.cache.base = io.cache.base & 0x00ffff | d << 16,

            0x7f4c => {
                io.cache.lock[0] = data & 1 != 0;
                io.cache.lock[1] = data & 2 != 0;
                return;
            }

            0x7f4d => return io.cache.pb = io.cache.pb & 0xff00 | d as u16,
            0x7f4e => return io.cache.pb = (io.cache.pb & 0x00ff | (d as u16) << 8) & 0x7fff,

            0x7f4f => {
                io.cache.pc = data;
                if io.halt {
                    io.halt = false;
                    core.r.pb = io.cache.pb;
                    core.r.pc = io.cache.pc;
                }
                return;
            }

            0x7f50 => {
                io.wait.ram = data & 7;
                io.wait.rom = data >> 4 & 7;
                return;
            }

            0x7f51 => {
                io.irq = data & 1 != 0;
                if io.irq {
                    core.r.i = false;
                    host.set_cpu_irq(false);
                }
                return;
            }

            0x7f52 => return io.rom = data & 1 != 0,

            0x7f53 => {
                io.lock = false;
                io.halt = true;
                return;
            }

            0x7f55..=0x7f5c => {
                io.suspend.enable = true;
                io.suspend.duration = ((address - 0x7f55) * 32) as u8; //0 = indefinite
                return;
            }
            0x7f5d => return io.suspend.enable = false, //resume

            0x7f5e => return core.r.i = false, //does not deassert CPU IRQ line
            _ => {}
        }

        //vectors
        if (0x7f60..=0x7f7f).contains(&address) {
            io.vector[(address & 0x1f) as usize] = data;
            return;
        }

        //registers
        if (0x7f80..=0x7faf).contains(&address) || (0x7fc0..=0x7fef).contains(&address) {
            let address = address & 0x3f;
            let g = &mut core.r.gpr[(address / 3) as usize];
            let sh = 8 * (address % 3);
            *g = (*g & !(0xff << sh) | d << sh) & 0xffffff;
        }
    }

    pub fn read_io<H: HitachiHost>(&mut self, _host: &mut H, address: u32, data: u8) -> u8 {
        self.read_io_inner(address, data)
    }

    pub fn write_io<H: HitachiHost>(&mut self, host: &mut H, address: u32, data: u8) {
        self.write_io_inner(host, address, data)
    }
}

impl HitachiDsp {
    /// bsnes `HitachiDSP::serialize` (HG51B, then Thread). `main()` runs each step (instruction,
    /// cache page load, DMA) whole, so the thread is always at the top of its loop.
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        let c = &mut self.core;
        for page in c.program_ram.iter_mut() {
            s.words(page);
        }
        s.bytes(&mut self.data_ram);

        let r = &mut c.r;
        s.u16(&mut r.pb); //uint15
        s.u8(&mut r.pc);
        for f in [&mut r.n, &mut r.z, &mut r.c, &mut r.v, &mut r.i] {
            s.bool(f);
        }
        s.u32(&mut r.a); //uint24
        s.u16(&mut r.p); //uint15
        s.u64(&mut r.mul); //uint48
        for v in [&mut r.mdr, &mut r.rom, &mut r.ram, &mut r.mar, &mut r.dpr] {
            s.u32(v); //uint24
        }
        for v in r.gpr.iter_mut() {
            s.u32(v);
        }

        let io = &mut c.io;
        s.bool(&mut io.lock);
        s.bool(&mut io.halt);
        s.bool(&mut io.irq);
        s.bool(&mut io.rom);
        s.bytes(&mut io.vector);
        s.u8(&mut io.wait.rom);
        s.u8(&mut io.wait.ram);
        s.bool(&mut io.suspend.enable);
        s.u8(&mut io.suspend.duration);
        s.bool(&mut io.cache.enable);
        s.u8(&mut io.cache.page);
        s.bool(&mut io.cache.lock[0]);
        s.bool(&mut io.cache.lock[1]);
        s.u32(&mut io.cache.address[0]);
        s.u32(&mut io.cache.address[1]);
        s.u32(&mut io.cache.base);
        s.u16(&mut io.cache.pb);
        s.u8(&mut io.cache.pc);
        s.bool(&mut io.dma.enable);
        s.u32(&mut io.dma.source);
        s.u32(&mut io.dma.target);
        s.u16(&mut io.dma.length);
        s.bool(&mut io.bus.enable);
        s.bool(&mut io.bus.reading);
        s.bool(&mut io.bus.writing);
        s.u8(&mut io.bus.pending);
        s.u32(&mut io.bus.address);

        for v in c.stack.iter_mut() {
            s.u32(v); //uint23
        }

        let mut frequency = self.frequency_hz;
        s.u32(&mut frequency);
        s.u64(&mut self.clock);
    }
}
