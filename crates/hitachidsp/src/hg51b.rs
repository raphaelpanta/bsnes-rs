//! Hitachi HG51B S169 core — port of bsnes `processor/hg51b/*`.
//!
//! The C++ `HG51B` base class (with pure-virtual `isROM/isRAM/read/write` and
//! virtual `step/lock/halt`) is expressed as the [`Hg51b`] trait: implementors
//! supply state accessors and the memory hooks, and get every core routine
//! (`main`, `execute`, `cache`, `dma`, instruction semantics, register file)
//! as provided methods, so the whole core monomorphizes per host.
//!
//! nall fixed-width integer semantics are reproduced with explicit masks:
//! uint24 -> `& 0xff_ffff`, uint15 -> `& 0x7fff`, uint48 -> `& 0xffff_ffff_ffff`,
//! uint23 -> `& 0x7f_ffff`.

const M24: u32 = 0x00ff_ffff;
const M48: u64 = 0xffff_ffff_ffff;

/// `HG51B::Registers`.
#[derive(savestate::Serializable, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Registers {
    /// program bank (uint15)
    pub pb: u16,
    /// program counter (uint8)
    pub pc: u8,
    pub n: bool,
    pub z: bool,
    pub c: bool,
    pub v: bool,
    pub i: bool,
    /// accumulator (uint24)
    pub a: u32,
    /// page register (uint15)
    pub p: u16,
    /// multiplier (uint48)
    pub mul: u64,
    /// bus memory data register (uint24)
    pub mdr: u32,
    /// data ROM data buffer (uint24)
    pub rom: u32,
    /// data RAM data buffer (uint24)
    pub ram: u32,
    /// bus memory address register (uint24)
    pub mar: u32,
    /// data RAM address pointer (uint24)
    pub dpr: u32,
    /// general purpose registers (uint24)
    pub gpr: [u32; 16],
}

#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wait {
    pub rom: u8, // uint3
    pub ram: u8, // uint3
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Suspend {
    pub enable: bool,
    pub duration: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cache {
    pub enable: bool,
    /// uint1
    pub page: u8,
    pub preload: bool,
    pub lock: [bool; 2],
    /// cache address is in bytes; so 24-bit
    pub address: [u32; 2],
    /// base address is also in bytes (uint24)
    pub base: u32,
    /// uint15
    pub pb: u16,
    pub pc: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Dma {
    pub enable: bool,
    pub source: u32, // uint24
    pub target: u32, // uint24
    pub length: u16,
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bus {
    pub enable: bool,
    pub reading: bool,
    pub writing: bool,
    /// uint4
    pub pending: u8,
    /// uint24
    pub address: u32,
}

/// `HG51B::IO`.
#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Io {
    pub lock: bool,
    pub halt: bool,
    /// 0 = enable, 1 = disable
    pub irq: bool,
    /// 0 = 2 ROMs, 1 = 1 ROM
    pub rom: bool,
    pub vector: [u8; 32],
    pub wait: Wait,
    pub suspend: Suspend,
    pub cache: Cache,
    pub dma: Dma,
    pub bus: Bus,
}

impl Default for Io {
    fn default() -> Self {
        Io {
            lock: false,
            halt: true,
            irq: false,
            rom: true,
            vector: [0; 32],
            wait: Wait { rom: 3, ram: 3 },
            suspend: Suspend::default(),
            cache: Cache::default(),
            dma: Dma::default(),
            bus: Bus::default(),
        }
    }
}

/// Core HG51B state, minus `dataROM`/`dataRAM` (which the host struct owns and
/// exposes through [`Hg51b::data_rom`] / [`Hg51b::data_ram`]).
#[derive(savestate::Serializable, Clone, Debug)]
pub struct Hg51bState {
    /// instruction cache (`programRAM[2][256]`)
    pub program_ram: [[u16; 256]; 2],
    pub r: Registers,
    pub io: Io,
    /// uint23 call stack
    pub stack: [u32; 8],
}

impl Default for Hg51bState {
    fn default() -> Self {
        Hg51bState {
            program_ram: [[0; 256]; 2],
            r: Registers::default(),
            io: Io::default(),
            stack: [0; 8],
        }
    }
}

impl Hg51bState {
    /// `HG51B::power()` — resets `r` and `io` only (program RAM and stack are kept).
    pub fn power(&mut self) {
        self.r = Registers::default();
        self.io = Io::default();
    }

    pub fn running(&self) -> bool {
        self.io.cache.enable || self.io.dma.enable || self.io.bus.pending != 0 || !self.io.halt
    }

    pub fn busy(&self) -> bool {
        self.io.cache.enable || self.io.dma.enable || self.io.bus.pending != 0
    }
}

/// Branch/skip condition selector (internal decode helper).
#[doc(hidden)]
#[derive(Clone, Copy, Debug)]
pub enum Flag {
    Always,
    Z,
    C,
    N,
    V,
}

const SHIFTS: [u32; 4] = [0, 1, 8, 16];

/// The HG51B processor. Required methods are the C++ pure-virtual hooks plus
/// state accessors; `step`, `lock` and `halt` are overridable (C++ virtuals) and
/// the base behaviour is available as `hg51b_step` / `hg51b_lock` / `hg51b_halt`.
pub trait Hg51b {
    fn hg(&mut self) -> &mut Hg51bState;
    fn hg_ref(&self) -> &Hg51bState;
    fn data_rom(&self) -> &[u32; 1024];
    fn data_ram(&mut self) -> &mut [u8; 3072];

    fn is_rom(&self, address: u32) -> bool;
    fn is_ram(&self, address: u32) -> bool;
    fn read(&mut self, address: u32) -> u8;
    fn write(&mut self, address: u32, data: u8);

    fn step(&mut self, clocks: u32) {
        self.hg51b_step(clocks);
    }
    fn lock(&mut self) {
        self.hg51b_lock();
    }
    fn halt(&mut self) {
        self.hg51b_halt();
    }

    // ---------------------------------------------------------------- hg51b.cpp

    fn hg51b_lock(&mut self) {
        self.hg().io.lock = true;
    }

    fn hg51b_halt(&mut self) {
        self.hg().io.halt = true;
    }

    fn wait(&self, address: u32) -> u32 {
        let address = address & M24;
        let io = &self.hg_ref().io;
        let (rom, ram) = (io.wait.rom as u32, io.wait.ram as u32);
        if self.is_rom(address) {
            return 1 + rom;
        }
        if self.is_ram(address) {
            return 1 + ram;
        }
        0
    }

    fn main(&mut self) {
        let io = self.hg_ref().io;
        if io.lock {
            return self.step(1);
        }
        if io.suspend.enable {
            return self.suspend();
        }
        if io.cache.enable {
            self.cache();
            return;
        }
        if io.dma.enable {
            return self.dma();
        }
        if io.halt {
            return self.step(1);
        }
        self.execute()
    }

    fn hg51b_step(&mut self, clocks: u32) {
        let bus = self.hg_ref().io.bus;
        if bus.enable {
            if bus.pending as u32 > clocks {
                self.hg().io.bus.pending = ((bus.pending as u32 - clocks) & 15) as u8;
            } else {
                {
                    let b = &mut self.hg().io.bus;
                    b.enable = false;
                    b.pending = 0;
                }
                if self.hg_ref().io.bus.reading {
                    self.hg().io.bus.reading = false;
                    let address = self.hg_ref().io.bus.address;
                    let data = self.read(address);
                    self.hg().r.mdr = data as u32;
                }
                if self.hg_ref().io.bus.writing {
                    self.hg().io.bus.writing = false;
                    let address = self.hg_ref().io.bus.address;
                    let data = self.hg_ref().r.mdr as u8;
                    self.write(address, data);
                }
            }
        }
    }

    fn execute(&mut self) {
        if !self.cache() {
            return self.halt();
        }
        let s = self.hg_ref();
        let opcode = s.program_ram[s.io.cache.page as usize][s.r.pc as usize];
        self.advance();
        self.step(1);
        self.instruction(opcode);
    }

    fn advance(&mut self) {
        let pc = self.hg_ref().r.pc.wrapping_add(1);
        self.hg().r.pc = pc;
        if pc == 0 {
            if self.hg_ref().io.cache.page == 1 {
                return self.halt();
            }
            self.hg().io.cache.page = 1;
            if self.hg_ref().io.cache.lock[1] {
                return self.halt();
            }
            let p = self.hg_ref().r.p;
            self.hg().r.pb = p;
            if !self.cache() {
                return self.halt();
            }
        }
    }

    fn suspend(&mut self) {
        let duration = self.hg_ref().io.suspend.duration;
        if duration == 0 {
            return self.step(1); //indefinite
        }
        self.step(duration as u32);
        let s = &mut self.hg().io.suspend;
        s.duration = 0;
        s.enable = false;
    }

    fn cache(&mut self) -> bool {
        let mut address = {
            let s = self.hg_ref();
            s.io.cache.base.wrapping_add(s.r.pb as u32 * 512) & M24
        };

        if !self.hg_ref().io.cache.preload {
            let c = &mut self.hg().io.cache;
            //try to use the current page ...
            if c.address[c.page as usize] == address {
                c.enable = false;
                return true;
            }
            //if it's not valid, try to use the other page ...
            c.page ^= 1;
            if c.address[c.page as usize] == address {
                c.enable = false;
                return true;
            }
            //if it's not valid, try to load into the other page ...
            if c.lock[c.page as usize] {
                c.page ^= 1;
            }
            //if it's locked, try to load into the first page ...
            if c.lock[c.page as usize] {
                c.enable = false;
                return false;
            }
        }
        self.hg().io.cache.preload = false;

        let page = self.hg_ref().io.cache.page as usize;
        self.hg().io.cache.address[page] = address;
        for offset in 0..256 {
            let w = self.wait(address);
            self.step(w);
            let lo = self.read(address) as u16;
            address = (address + 1) & M24;
            self.hg().program_ram[page][offset] = lo;
            let w = self.wait(address);
            self.step(w);
            let hi = self.read(address) as u16;
            address = (address + 1) & M24;
            self.hg().program_ram[page][offset] |= hi << 8;
        }
        self.hg().io.cache.enable = false;
        true
    }

    fn dma(&mut self) {
        let length = self.hg_ref().io.dma.length as u32;
        for offset in 0..length {
            let (source, target) = {
                let d = &self.hg_ref().io.dma;
                (d.source.wrapping_add(offset) & M24, d.target.wrapping_add(offset) & M24)
            };

            if self.is_rom(source) && self.is_rom(target) {
                return self.lock();
            }
            if self.is_ram(source) && self.is_ram(target) {
                return self.lock();
            }

            let w = self.wait(source);
            self.step(w);
            let data = self.read(source);

            let w = self.wait(target);
            self.step(w);
            self.write(target, data);
        }
        self.hg().io.dma.enable = false;
    }

    fn running(&self) -> bool {
        self.hg_ref().running()
    }

    fn busy(&self) -> bool {
        self.hg_ref().busy()
    }

    // ------------------------------------------------------------ registers.cpp

    fn read_register(&mut self, address: u8) -> u32 {
        let address = address & 0x7f;
        let s = self.hg();
        match address {
            0x01 => (s.r.mul >> 24 & 0xffffff) as u32,
            0x02 => (s.r.mul & 0xffffff) as u32,
            0x03 => s.r.mdr,
            0x08 => s.r.rom,
            0x0c => s.r.ram,
            0x13 => s.r.mar,
            0x1c => s.r.dpr,
            0x20 => s.r.pc as u32,
            0x28 => s.r.p as u32,
            0x2e | 0x2f => {
                s.io.bus.enable = true;
                s.io.bus.reading = true;
                s.io.bus.pending = if address == 0x2e { s.io.wait.rom } else { s.io.wait.ram };
                s.io.bus.address = s.r.mar;
                0
            }
            //constant registers
            0x50 => 0x000000,
            0x51 => 0xffffff,
            0x52 => 0x00ff00,
            0x53 => 0xff0000,
            0x54 => 0x00ffff,
            0x55 => 0xffff00,
            0x56 => 0x800000,
            0x57 => 0x7fffff,
            0x58 => 0x008000,
            0x59 => 0x007fff,
            0x5a => 0xff7fff,
            0x5b => 0xffff7f,
            0x5c => 0x010000,
            0x5d => 0xfeffff,
            0x5e => 0x000100,
            0x5f => 0x00feff,
            //general purpose registers
            0x60..=0x7f => s.r.gpr[(address & 15) as usize],
            _ => 0x000000, //verified
        }
    }

    fn write_register(&mut self, address: u8, data: u32) {
        let address = address & 0x7f;
        let data = data & M24;
        let s = self.hg();
        match address {
            // C++: `r.mul & 0xffffffull | data << 24` where `data << 24` is evaluated
            // in uint32_t (nall uint24 -> uint32_t), so only data bits 0-7 survive
            // into mul bits 24-31 and mul bits 32-47 are cleared. Reproduced verbatim.
            0x01 => s.r.mul = (s.r.mul & 0xffffff | (data << 24) as u64) & M48,
            0x02 => s.r.mul = (s.r.mul & !0xffffffu64 | data as u64) & M48,
            0x03 => s.r.mdr = data,
            0x08 => s.r.rom = data,
            0x0c => s.r.ram = data,
            0x13 => s.r.mar = data,
            0x1c => s.r.dpr = data,
            0x20 => s.r.pc = data as u8,
            0x28 => s.r.p = (data & 0x7fff) as u16,
            0x2e | 0x2f => {
                s.io.bus.enable = true;
                s.io.bus.writing = true;
                s.io.bus.pending = if address == 0x2e { s.io.wait.rom } else { s.io.wait.ram };
                s.io.bus.address = s.r.mar;
            }
            0x60..=0x7f => s.r.gpr[(address & 15) as usize] = data,
            _ => {}
        }
    }

    // --------------------------------------------------------- instructions.cpp

    fn push(&mut self) {
        let s = self.hg();
        for n in (1..8).rev() {
            s.stack[n] = s.stack[n - 1];
        }
        s.stack[0] = ((s.r.pb as u32) << 8 | s.r.pc as u32) & 0x7f_ffff;
    }

    fn pull(&mut self) {
        let s = self.hg();
        let pc = s.stack[0];
        for n in 0..7 {
            s.stack[n] = s.stack[n + 1];
        }
        s.stack[7] = 0;
        s.r.pb = ((pc >> 8) & 0x7fff) as u16;
        s.r.pc = pc as u8;
    }

    fn algorithm_add(&mut self, x: u32, y: u32) -> u32 {
        let (x, y) = (x & M24, y & M24);
        let z = x.wrapping_add(y);
        let r = &mut self.hg().r;
        r.n = z & 0x800000 != 0;
        r.z = z & M24 == 0;
        r.c = (z as i32) > 0xffffff;
        r.v = !(x ^ y) & (x ^ z) & 0x800000 != 0;
        z & M24
    }

    fn algorithm_and(&mut self, x: u32, y: u32) -> u32 {
        let x = x & y & M24;
        self.flags_nz(x);
        x
    }

    fn algorithm_asr(&mut self, a: u32, s: u32) -> u32 {
        let mut s = s & 31;
        if s > 24 {
            s = 0;
        }
        let a = ((sx24(a) >> s) as u32) & M24;
        self.flags_nz(a);
        a
    }

    fn algorithm_mul(&mut self, x: u32, y: u32) -> u64 {
        (sx24(x) as i64).wrapping_mul(sx24(y) as i64) as u64 & M48
    }

    fn algorithm_or(&mut self, x: u32, y: u32) -> u32 {
        let x = (x | y) & M24;
        self.flags_nz(x);
        x
    }

    fn algorithm_ror(&mut self, a: u32, s: u32) -> u32 {
        let a = a & M24;
        let mut s = s & 31;
        if s > 24 {
            s = 0;
        }
        let a = ((a >> s) | a.wrapping_shl(24 - s)) & M24;
        self.flags_nz(a);
        a
    }

    fn algorithm_shl(&mut self, a: u32, s: u32) -> u32 {
        let mut s = s & 31;
        if s > 24 {
            s = 0;
        }
        let a = (a & M24).wrapping_shl(s) & M24;
        self.flags_nz(a);
        a
    }

    fn algorithm_shr(&mut self, a: u32, s: u32) -> u32 {
        let mut s = s & 31;
        if s > 24 {
            s = 0;
        }
        let a = (a & M24) >> s;
        self.flags_nz(a);
        a
    }

    fn algorithm_sub(&mut self, x: u32, y: u32) -> u32 {
        let (x, y) = (x & M24, y & M24);
        let z = (x as i32).wrapping_sub(y as i32);
        let zu = z as u32;
        let r = &mut self.hg().r;
        r.n = zu & 0x800000 != 0;
        r.z = zu & M24 == 0;
        r.c = z >= 0;
        r.v = !(x ^ y) & (x ^ zu) & 0x800000 != 0;
        zu & M24
    }

    fn algorithm_sx(&mut self, x: u32) -> u32 {
        let x = x & M24;
        self.flags_nz(x);
        x
    }

    fn algorithm_xnor(&mut self, x: u32, y: u32) -> u32 {
        let x = (!x ^ y) & M24;
        self.flags_nz(x);
        x
    }

    fn algorithm_xor(&mut self, x: u32, y: u32) -> u32 {
        let x = (x ^ y) & M24;
        self.flags_nz(x);
        x
    }

    #[doc(hidden)]
    fn flags_nz(&mut self, x: u32) {
        let r = &mut self.hg().r;
        r.n = x & 0x800000 != 0;
        r.z = x == 0;
    }

    #[doc(hidden)]
    fn flag(&self, f: Flag) -> bool {
        let r = &self.hg_ref().r;
        match f {
            Flag::Always => true,
            Flag::Z => r.z,
            Flag::C => r.c,
            Flag::N => r.n,
            Flag::V => r.v,
        }
    }

    fn instruction_jmp(&mut self, data: u8, far: bool, take: bool) {
        if !take {
            return;
        }
        let r = &mut self.hg().r;
        if far {
            r.pb = r.p;
        }
        r.pc = data;
        self.step(2);
    }

    fn instruction_jsr(&mut self, data: u8, far: bool, take: bool) {
        if !take {
            return;
        }
        self.push();
        let r = &mut self.hg().r;
        if far {
            r.pb = r.p;
        }
        r.pc = data;
        self.step(2);
    }

    fn instruction_rts(&mut self) {
        self.pull();
        self.step(2);
    }

    fn instruction_skip(&mut self, take: bool, flag: bool) {
        if flag != take {
            return;
        }
        self.advance();
        self.step(1);
    }

    fn instruction_wait(&mut self) {
        if !self.hg_ref().io.bus.enable {
            return;
        }
        let pending = self.hg_ref().io.bus.pending as u32;
        self.step(pending);
    }

    fn instruction_rdram(&mut self, byte: u32, address: u32) {
        let mut address = address & 0xfff;
        if address >= 0xc00 {
            address -= 0x400;
        }
        let data = self.data_ram()[address as usize] as u32;
        let r = &mut self.hg().r;
        let sh = byte * 8;
        r.ram = (r.ram & !(0xff << sh) | data << sh) & M24;
    }

    fn instruction_wrram(&mut self, byte: u32, address: u32) {
        let mut address = address & 0xfff;
        if address >= 0xc00 {
            address -= 0x400;
        }
        let data = (self.hg_ref().r.ram >> (byte * 8)) as u8;
        self.data_ram()[address as usize] = data;
    }

    /// Decode and execute one opcode (equivalent of `instructionTable[opcode]()`).
    fn instruction(&mut self, opcode: u16) {
        let op = opcode as u32;
        let reg = (op & 0x7f) as u8;
        let imm8 = op & 0xff;
        let shift = SHIFTS[((op >> 8) & 3) as usize];
        let far = op & 0x200 != 0;
        let a = self.hg_ref().r.a;
        let ash = (a << shift) & M24;

        match op >> 10 {
            0x00 | 0x01 => {} //NOP, ???
            0x02..=0x06 => {
                let f = [Flag::Always, Flag::Z, Flag::C, Flag::N, Flag::V][(op >> 10) as usize - 2];
                let take = self.flag(f);
                self.instruction_jmp(imm8 as u8, far, take);
            }
            0x07 => self.instruction_wait(),
            0x08 => {} //???
            0x09 => {
                //SKIP V/C/Z/N
                let f = [Flag::V, Flag::C, Flag::Z, Flag::N][((op >> 8) & 3) as usize];
                let flag = self.flag(f);
                self.instruction_skip(op & 1 != 0, flag);
            }
            0x0a..=0x0e => {
                let f = [Flag::Always, Flag::Z, Flag::C, Flag::N, Flag::V][(op >> 10) as usize - 0x0a];
                let take = self.flag(f);
                self.instruction_jsr(imm8 as u8, far, take);
            }
            0x0f => self.instruction_rts(),
            0x10 => {
                //INC MAR
                let r = &mut self.hg().r;
                r.mar = (r.mar + 1) & M24;
            }
            0x11 => {} //???
            0x12 => {
                //CMPR A<<s,reg
                let v = self.read_register(reg);
                self.algorithm_sub(v, ash);
            }
            0x13 => {
                self.algorithm_sub(imm8, ash);
            }
            0x14 => {
                //CMP A<<s,reg
                let v = self.read_register(reg);
                self.algorithm_sub(ash, v);
            }
            0x15 => {
                self.algorithm_sub(ash, imm8);
            }
            0x16 => match (op >> 8) & 3 {
                1 => {
                    //SXB
                    let v = self.algorithm_sx(a as u8 as i8 as i32 as u32);
                    self.hg().r.a = v;
                }
                2 => {
                    //SXW
                    let v = self.algorithm_sx(a as u16 as i16 as i32 as u32);
                    self.hg().r.a = v;
                }
                _ => {}
            },
            0x17 => {}
            0x18 => match (op >> 8) & 3 {
                0 => {
                    let v = self.read_register(reg);
                    self.hg().r.a = v;
                }
                1 => {
                    let v = self.read_register(reg);
                    self.hg().r.mdr = v;
                }
                2 => {
                    let v = self.read_register(reg);
                    self.hg().r.mar = v;
                }
                _ => {
                    //LD P,reg
                    let r = &mut self.hg().r;
                    r.p = (r.gpr[(op & 15) as usize] & 0x7fff) as u16;
                }
            },
            0x19 => {
                let r = &mut self.hg().r;
                match (op >> 8) & 3 {
                    0 => r.a = imm8,
                    1 => r.mdr = imm8,
                    2 => r.mar = imm8,
                    _ => r.p = imm8 as u16,
                }
            }
            0x1a => {
                let byte = (op >> 8) & 3;
                if byte != 3 {
                    self.instruction_rdram(byte, a);
                }
            }
            0x1b => {
                let byte = (op >> 8) & 3;
                if byte != 3 {
                    let dpr = self.hg_ref().r.dpr;
                    self.instruction_rdram(byte, dpr.wrapping_add(imm8));
                }
            }
            0x1c => {
                //RDROM A
                let v = self.data_rom()[(a & 0x3ff) as usize];
                self.hg().r.rom = v & M24;
            }
            0x1d => {
                //RDROM imm
                let v = self.data_rom()[(op & 0x3ff) as usize];
                self.hg().r.rom = v & M24;
            }
            0x1e => {}
            0x1f => {
                let r = &mut self.hg().r;
                match (op >> 8) & 3 {
                    0 => r.p = r.p & 0x7f00 | imm8 as u16,              //LD PL,imm
                    1 => r.p = r.p & 0x00ff | ((op & 0x7f) as u16) << 8, //LD PH,imm
                    _ => {}
                }
            }
            0x20 => {
                let v = self.read_register(reg);
                let v = self.algorithm_add(ash, v);
                self.hg().r.a = v;
            }
            0x21 => {
                let v = self.algorithm_add(ash, imm8);
                self.hg().r.a = v;
            }
            0x22 => {
                let v = self.read_register(reg);
                let v = self.algorithm_sub(v, ash);
                self.hg().r.a = v;
            }
            0x23 => {
                let v = self.algorithm_sub(imm8, ash);
                self.hg().r.a = v;
            }
            0x24 => {
                let v = self.read_register(reg);
                let v = self.algorithm_sub(ash, v);
                self.hg().r.a = v;
            }
            0x25 => {
                let v = self.algorithm_sub(ash, imm8);
                self.hg().r.a = v;
            }
            0x26 => {
                let v = self.read_register(reg);
                let m = self.algorithm_mul(a, v);
                self.hg().r.mul = m;
            }
            0x27 => {
                let m = self.algorithm_mul(a, imm8);
                self.hg().r.mul = m;
            }
            0x28 => {
                let v = self.read_register(reg);
                let v = self.algorithm_xnor(ash, v);
                self.hg().r.a = v;
            }
            0x29 => {
                let v = self.algorithm_xnor(ash, imm8);
                self.hg().r.a = v;
            }
            0x2a => {
                let v = self.read_register(reg);
                let v = self.algorithm_xor(ash, v);
                self.hg().r.a = v;
            }
            0x2b => {
                let v = self.algorithm_xor(ash, imm8);
                self.hg().r.a = v;
            }
            0x2c => {
                let v = self.read_register(reg);
                let v = self.algorithm_and(ash, v);
                self.hg().r.a = v;
            }
            0x2d => {
                let v = self.algorithm_and(ash, imm8);
                self.hg().r.a = v;
            }
            0x2e => {
                let v = self.read_register(reg);
                let v = self.algorithm_or(ash, v);
                self.hg().r.a = v;
            }
            0x2f => {
                let v = self.algorithm_or(ash, imm8);
                self.hg().r.a = v;
            }
            0x30..=0x37 => {
                let s = if op & 0x400 != 0 { op & 0x1f } else { self.read_register(reg) & 0x1f };
                let v = match (op >> 11) & 3 {
                    0 => self.algorithm_shr(a, s),
                    1 => self.algorithm_asr(a, s),
                    2 => self.algorithm_ror(a, s),
                    _ => self.algorithm_shl(a, s),
                };
                self.hg().r.a = v;
            }
            0x38 => match (op >> 8) & 3 {
                0 => self.write_register(reg, a), //ST reg,A
                1 => {
                    let mdr = self.hg_ref().r.mdr;
                    self.write_register(reg, mdr); //ST reg,MDR
                }
                _ => {}
            },
            0x39 => {}
            0x3a => {
                let byte = (op >> 8) & 3;
                if byte != 3 {
                    self.instruction_wrram(byte, a);
                }
            }
            0x3b => {
                let byte = (op >> 8) & 3;
                if byte != 3 {
                    let dpr = self.hg_ref().r.dpr;
                    self.instruction_wrram(byte, dpr.wrapping_add(imm8));
                }
            }
            0x3c => {
                //SWAP A,Rn
                let r = &mut self.hg().r;
                std::mem::swap(&mut r.a, &mut r.gpr[(op & 15) as usize]);
            }
            0x3d => {}
            0x3e => {
                //CLEAR
                let r = &mut self.hg().r;
                r.a = 0;
                r.p = 0;
                r.ram = 0;
                r.dpr = 0;
            }
            _ => self.halt(), //HALT (0x3f)
        }
    }
}

/// Sign-extend a 24-bit value (`int24`).
#[inline]
fn sx24(x: u32) -> i32 {
    ((x << 8) as i32) >> 8
}
