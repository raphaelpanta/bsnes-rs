//! SPC7110 (port of bsnes sfc/coprocessor/spc7110).

use crate::{mem_read, mem_write, mirror, Host};

// ---------------------------------------------------------------------------
// Decompressor (neviksti / talarubi)
// ---------------------------------------------------------------------------

const MPS: u32 = 0;
const LPS: u32 = 1;
const HALF: u32 = 0x55;
const MAX: u32 = 0xff;

#[derive(Clone, Copy)]
struct ModelState {
    probability: u8,
    next: [u8; 2],
}

const fn ms(p: u8, a: u8, b: u8) -> ModelState {
    ModelState { probability: p, next: [a, b] }
}

static EVOLUTION: [ModelState; 53] = [
    ms(0x5a, 1, 1), ms(0x25, 2, 6), ms(0x11, 3, 8),
    ms(0x08, 4, 10), ms(0x03, 5, 12), ms(0x01, 5, 15),

    ms(0x5a, 7, 7), ms(0x3f, 8, 19), ms(0x2c, 9, 21),
    ms(0x20, 10, 22), ms(0x17, 11, 23), ms(0x11, 12, 25),
    ms(0x0c, 13, 26), ms(0x09, 14, 28), ms(0x07, 15, 29),
    ms(0x05, 16, 31), ms(0x04, 17, 32), ms(0x03, 18, 34),
    ms(0x02, 5, 35),

    ms(0x5a, 20, 20), ms(0x48, 21, 39), ms(0x3a, 22, 40),
    ms(0x2e, 23, 42), ms(0x26, 24, 44), ms(0x1f, 25, 45),
    ms(0x19, 26, 46), ms(0x15, 27, 25), ms(0x11, 28, 26),
    ms(0x0e, 29, 26), ms(0x0b, 30, 27), ms(0x09, 31, 28),
    ms(0x08, 32, 29), ms(0x07, 33, 30), ms(0x05, 34, 31),
    ms(0x04, 35, 33), ms(0x04, 36, 33), ms(0x03, 37, 34),
    ms(0x02, 38, 35), ms(0x02, 5, 36),

    ms(0x58, 40, 39), ms(0x4d, 41, 47), ms(0x43, 42, 48),
    ms(0x3b, 43, 49), ms(0x34, 44, 50), ms(0x2e, 45, 51),
    ms(0x29, 46, 44), ms(0x25, 24, 45),

    ms(0x56, 48, 47), ms(0x4f, 49, 47), ms(0x47, 50, 48),
    ms(0x41, 51, 49), ms(0x3c, 52, 50), ms(0x37, 43, 51),
];

#[derive(savestate::Serializable, Clone, Copy, Default)]
struct Context {
    prediction: u8,
    swap: u8,
}

/// Data ROM view used by the decompressor (`SPC7110::dataromRead`).
pub(crate) struct DataRom<'a> {
    drom: &'a [u8],
    r4834: u8,
}

impl DataRom<'_> {
    fn read(&self, addr: u32) -> u8 {
        datarom_read(self.drom, self.r4834, addr)
    }
}

fn datarom_read(drom: &[u8], r4834: u8, addr: u32) -> u8 {
    let size = 1u32 << (r4834 & 3); // size in MB
    let mask = 0x100000 * size - 1;
    let offset = addr & mask;
    if (r4834 & 3) != 3 && (addr & 0x400000) != 0 {
        return 0x00;
    }
    mem_read(drom, mirror(offset, drom.len() as u32))
}

/// SPC7110 graphics decompressor.
#[derive(savestate::Serializable, Clone)]
pub struct Decompressor {
    context: [[Context; 15]; 5],
    pub bpp: u32,
    offset: u32,
    bits: u32,
    range: u16,
    input: u16,
    output: u8,
    pixels: u64,
    colormap: u64,
    /// decompressed word after calling decode()
    pub result: u32,
}

impl Default for Decompressor {
    fn default() -> Self {
        Self {
            context: [[Context::default(); 15]; 5],
            bpp: 1,
            offset: 0,
            bits: 0,
            range: 0,
            input: 0,
            output: 0,
            pixels: 0,
            colormap: 0,
            result: 0,
        }
    }
}

fn deinterleave(data: u64, bits: u32) -> u32 {
    let mut data = data & ((1u64 << bits).wrapping_sub(1));
    data = 0x5555555555555555 & (data << bits | data >> 1);
    data = 0x3333333333333333 & (data | data >> 1);
    data = 0x0f0f0f0f0f0f0f0f & (data | data >> 2);
    data = 0x00ff00ff00ff00ff & (data | data >> 4);
    data = 0x0000ffff0000ffff & (data | data >> 8);
    (data | data >> 16) as u32
}

fn move_to_front(list: u64, nibble: u64) -> u64 {
    let mut n = 0u32;
    let mut mask: u64 = !15u64;
    while n < 64 {
        if (list >> n & 15) == nibble {
            return (list & mask)
                .wrapping_add(list << 4 & !mask)
                .wrapping_add(nibble);
        }
        n += 4;
        mask <<= 4;
    }
    list
}

impl Decompressor {
    fn read(&mut self, rom: &DataRom) -> u8 {
        let v = rom.read(self.offset);
        self.offset = self.offset.wrapping_add(1);
        v
    }

    pub(crate) fn initialize(&mut self, rom: &DataRom, mode: u32, origin: u32) {
        for root in self.context.iter_mut() {
            for node in root.iter_mut() {
                *node = Context::default();
            }
        }
        self.bpp = 1 << mode;
        self.offset = origin;
        self.bits = 8;
        self.range = (MAX + 1) as u16;
        self.input = self.read(rom) as u16;
        self.input = self.input << 8 | self.read(rom) as u16;
        self.output = 0;
        self.pixels = 0;
        self.colormap = 0xfedcba9876543210;
    }

    pub(crate) fn decode(&mut self, rom: &DataRom) {
        let bpp = self.bpp;
        for pixel in 0..8u32 {
            let mut map = self.colormap;
            let mut diff = 0u32;

            if bpp > 1 {
                let pa = if bpp == 2 { self.pixels >> 2 & 3 } else { self.pixels & 15 };
                let pb = if bpp == 2 { self.pixels >> 14 & 3 } else { self.pixels >> 28 & 15 };
                let pc = if bpp == 2 { self.pixels >> 16 & 3 } else { self.pixels >> 32 & 15 };

                if pa != pb || pb != pc {
                    let m = pa ^ pb ^ pc;
                    diff = 4;
                    if (m ^ pc) == 0 {
                        diff = 3;
                    }
                    if (m ^ pb) == 0 {
                        diff = 2;
                    }
                    if (m ^ pa) == 0 {
                        diff = 1;
                    }
                }

                self.colormap = move_to_front(self.colormap, pa);

                map = move_to_front(map, pc);
                map = move_to_front(map, pb);
                map = move_to_front(map, pa);
            }

            for plane in 0..bpp {
                let bit: u32 = if bpp > 1 { 1 << plane } else { 1 << (pixel & 3) };
                let history = (bit - 1) & self.output as u32;
                let mut set = 0u32;

                if bpp == 1 {
                    set = (pixel >= 4) as u32;
                }
                if bpp == 2 {
                    set = diff;
                }
                if plane >= 2 && history <= 1 {
                    set = diff;
                }

                let ci = (bit + history - 1) as usize;
                let si = set as usize;
                let model = EVOLUTION[self.context[si][ci].prediction as usize];
                let lps_offset = (self.range as u32).wrapping_sub(model.probability as u32) as u8 as u32;
                let symbol = ((self.input as u32) >= (lps_offset << 8)) as u32;

                self.output = (self.output << 1) | (symbol as u8 ^ self.context[si][ci].swap);

                if symbol == MPS {
                    self.range = lps_offset as u16;
                } else {
                    self.range = self.range.wrapping_sub(lps_offset as u16);
                    self.input = self.input.wrapping_sub((lps_offset << 8) as u16);
                }

                while (self.range as u32) <= MAX / 2 {
                    self.context[si][ci].prediction = model.next[symbol as usize];

                    self.range <<= 1;
                    self.input <<= 1;

                    self.bits -= 1;
                    if self.bits == 0 {
                        self.bits = 8;
                        let b = self.read(rom);
                        self.input = self.input.wrapping_add(b as u16);
                    }
                }

                if symbol == LPS && model.probability as u32 > HALF {
                    self.context[si][ci].swap ^= 1;
                }
            }

            let mut index = self.output as u32 & ((1 << bpp) - 1);
            if bpp == 1 {
                index ^= (self.pixels >> 15 & 1) as u32;
            }

            self.pixels = self.pixels << bpp | (map >> (4 * index) & 15);
        }

        if bpp == 1 {
            self.result = self.pixels as u32;
        }
        if bpp == 2 {
            self.result = deinterleave(self.pixels, 16);
        }
        if bpp == 4 {
            self.result = deinterleave(deinterleave(self.pixels, 32) as u64, 32);
        }
    }
}

// ---------------------------------------------------------------------------
// SPC7110
// ---------------------------------------------------------------------------

/// Where `main()` resumes after an `addClocks()` that yielded to the CPU.
#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq, Default)]
enum Phase {
    #[default]
    Start,
    DcuTransfer,
    CheckMul,
    MulFinish,
    CheckDiv,
    DivFinish,
    End,
}

#[derive(savestate::Serializable, Clone)]
pub struct Spc7110 {
    /// Thread clock (bsnes units).
    pub clock: i64,
    #[savestate(skip)]
    cpu_frequency: u32,
    phase: Phase,

    /// program ROM
    #[savestate(skip)]
    pub prom: Vec<u8>,
    /// data ROM
    #[savestate(skip)]
    pub drom: Vec<u8>,
    /// save RAM (battery backed)
    pub ram: Vec<u8>,

    // decompression unit
    r4801: u8,
    r4802: u8,
    r4803: u8, // uint7
    r4804: u8,
    r4805: u8,
    r4806: u8,
    r4807: u8,
    r4809: u8,
    r480a: u8,
    r480b: u8,
    r480c: u8,

    dcu_pending: bool,
    dcu_mode: u8,     // uint2
    dcu_address: u32, // uint23
    dcu_offset: u32,
    dcu_tile: [u8; 32],
    decompressor: Decompressor,

    // data port unit
    r4810: u8,
    r4811: u8,
    r4812: u8,
    r4813: u8, // uint7
    r4814: u8,
    r4815: u8,
    r4816: u8,
    r4817: u8,
    r4818: u8,
    r481a: u8,

    // arithmetic logic unit
    r4820: u8,
    r4821: u8,
    r4822: u8,
    r4823: u8,
    r4824: u8,
    r4825: u8,
    r4826: u8,
    r4827: u8,
    r4828: u8,
    r4829: u8,
    r482a: u8,
    r482b: u8,
    r482c: u8,
    r482d: u8,
    r482e: u8,
    r482f: u8,

    mul_pending: bool,
    div_pending: bool,

    // memory control unit
    r4830: u8,
    r4831: u8,
    r4832: u8,
    r4833: u8,
    r4834: u8,
}

impl Default for Spc7110 {
    fn default() -> Self {
        Self::new()
    }
}

impl Spc7110 {
    pub const FREQUENCY: u32 = 21_477_272;

    pub fn new() -> Self {
        let mut s = Self {
            clock: 0,
            cpu_frequency: 21_477_272,
            phase: Phase::Start,
            prom: Vec::new(),
            drom: Vec::new(),
            ram: Vec::new(),
            r4801: 0,
            r4802: 0,
            r4803: 0,
            r4804: 0,
            r4805: 0,
            r4806: 0,
            r4807: 0,
            r4809: 0,
            r480a: 0,
            r480b: 0,
            r480c: 0,
            dcu_pending: false,
            dcu_mode: 0,
            dcu_address: 0,
            dcu_offset: 0,
            dcu_tile: [0; 32],
            decompressor: Decompressor::default(),
            r4810: 0,
            r4811: 0,
            r4812: 0,
            r4813: 0,
            r4814: 0,
            r4815: 0,
            r4816: 0,
            r4817: 0,
            r4818: 0,
            r481a: 0,
            r4820: 0,
            r4821: 0,
            r4822: 0,
            r4823: 0,
            r4824: 0,
            r4825: 0,
            r4826: 0,
            r4827: 0,
            r4828: 0,
            r4829: 0,
            r482a: 0,
            r482b: 0,
            r482c: 0,
            r482d: 0,
            r482e: 0,
            r482f: 0,
            mul_pending: false,
            div_pending: false,
            r4830: 0,
            r4831: 0,
            r4832: 1,
            r4833: 2,
            r4834: 0,
        };
        s.power(21_477_272);
        s
    }

    pub fn frequency(&self) -> u32 {
        Self::FREQUENCY
    }

    pub fn unload(&mut self) {
        self.prom.clear();
        self.drom.clear();
        self.ram.clear();
    }

    pub fn power(&mut self, cpu_frequency: u32) {
        self.cpu_frequency = cpu_frequency;
        self.clock = 0;
        self.phase = Phase::Start;

        self.r4801 = 0;
        self.r4802 = 0;
        self.r4803 = 0;
        self.r4804 = 0;
        self.r4805 = 0;
        self.r4806 = 0;
        self.r4807 = 0;
        self.r4809 = 0;
        self.r480a = 0;
        self.r480b = 0;
        self.r480c = 0;

        self.dcu_pending = false;
        self.dcu_mode = 0;
        self.dcu_address = 0;

        self.r4810 = 0;
        self.r4811 = 0;
        self.r4812 = 0;
        self.r4813 = 0;
        self.r4814 = 0;
        self.r4815 = 0;
        self.r4816 = 0;
        self.r4817 = 0;
        self.r4818 = 0;
        self.r481a = 0;

        self.r4820 = 0;
        self.r4821 = 0;
        self.r4822 = 0;
        self.r4823 = 0;
        self.r4824 = 0;
        self.r4825 = 0;
        self.r4826 = 0;
        self.r4827 = 0;
        self.r4828 = 0;
        self.r4829 = 0;
        self.r482a = 0;
        self.r482b = 0;
        self.r482c = 0;
        self.r482d = 0;
        self.r482e = 0;
        self.r482f = 0;

        self.mul_pending = false;
        self.div_pending = false;

        self.r4830 = 0x00;
        self.r4831 = 0x00;
        self.r4832 = 0x01;
        self.r4833 = 0x02;
        self.r4834 = 0x00;
    }

    fn step(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
    }

    /// Runs `main()` while `clock < 0`.
    pub fn run<H: Host + ?Sized>(&mut self, _host: &mut H) {
        while self.clock < 0 {
            // fast path: idle iterations only add one clock each
            if self.phase == Phase::Start && !self.dcu_pending && !self.mul_pending && !self.div_pending {
                let per = self.cpu_frequency as i64;
                if per <= 0 {
                    return;
                }
                let n = (-self.clock + per - 1) / per;
                self.clock += n * per;
                continue;
            }
            self.main();
        }
    }

    /// One iteration of bsnes `SPC7110::main()`, resumable at `addClocks()` yield points.
    fn main(&mut self) {
        loop {
            match self.phase {
                Phase::Start => {
                    if self.dcu_pending {
                        self.dcu_pending = false;
                        // dcuBeginTransfer()
                        if self.dcu_mode != 3 {
                            self.step(20);
                            self.phase = Phase::DcuTransfer;
                            if self.clock >= 0 {
                                return;
                            }
                            continue;
                        }
                    }
                    self.phase = Phase::CheckMul;
                }
                Phase::DcuTransfer => {
                    self.dcu_finish_transfer();
                    self.phase = Phase::CheckMul;
                }
                Phase::CheckMul => {
                    if self.mul_pending {
                        self.mul_pending = false;
                        self.step(30);
                        self.phase = Phase::MulFinish;
                        if self.clock >= 0 {
                            return;
                        }
                        continue;
                    }
                    self.phase = Phase::CheckDiv;
                }
                Phase::MulFinish => {
                    self.alu_multiply();
                    self.phase = Phase::CheckDiv;
                }
                Phase::CheckDiv => {
                    if self.div_pending {
                        self.div_pending = false;
                        self.step(40);
                        self.phase = Phase::DivFinish;
                        if self.clock >= 0 {
                            return;
                        }
                        continue;
                    }
                    self.phase = Phase::End;
                }
                Phase::DivFinish => {
                    self.alu_divide();
                    self.phase = Phase::End;
                }
                Phase::End => {
                    self.step(1);
                    self.phase = Phase::Start;
                    return;
                }
            }
        }
    }

    // -------------------------------------------------------------- dcu.cpp

    fn rom(&self) -> DataRom<'_> {
        DataRom { drom: &self.drom, r4834: self.r4834 }
    }

    fn dcu_load_address(&mut self) {
        let table = self.r4801 as u32 | (self.r4802 as u32) << 8 | (self.r4803 as u32) << 16;
        let index = (self.r4804 as u32) << 2;

        let address = table + index;
        self.dcu_mode = self.datarom_read(address) & 3;
        let mut a = (self.datarom_read(address + 1) as u32) << 16;
        a |= (self.datarom_read(address + 2) as u32) << 8;
        a |= self.datarom_read(address + 3) as u32;
        self.dcu_address = a & 0x7fffff;
    }

    /// Second half of `dcuBeginTransfer()` (after `addClocks(20)`).
    fn dcu_finish_transfer(&mut self) {
        let mode = self.dcu_mode as u32;
        let address = self.dcu_address;
        let mut dec = std::mem::take(&mut self.decompressor);
        {
            let rom = self.rom();
            dec.initialize(&rom, mode, address);
            dec.decode(&rom);

            let mut seek: u32 = if self.r480b & 2 != 0 {
                self.r4805 as u32 | (self.r4806 as u32) << 8
            } else {
                0
            };
            while seek > 0 {
                seek -= 1;
                dec.decode(&rom);
            }
        }
        self.decompressor = dec;

        self.r480c |= 0x80;
        self.dcu_offset = 0;
    }

    fn dcu_read(&mut self) -> u8 {
        if self.r480c & 0x80 == 0 {
            return 0x00;
        }

        if self.dcu_offset == 0 {
            let mut dec = std::mem::take(&mut self.decompressor);
            {
                let rom = DataRom { drom: &self.drom, r4834: self.r4834 };
                for row in 0..8usize {
                    let r = dec.result;
                    match dec.bpp {
                        1 => self.dcu_tile[row] = r as u8,
                        2 => {
                            self.dcu_tile[row * 2] = r as u8;
                            self.dcu_tile[row * 2 + 1] = (r >> 8) as u8;
                        }
                        4 => {
                            self.dcu_tile[row * 2] = r as u8;
                            self.dcu_tile[row * 2 + 1] = (r >> 8) as u8;
                            self.dcu_tile[row * 2 + 16] = (r >> 16) as u8;
                            self.dcu_tile[row * 2 + 17] = (r >> 24) as u8;
                        }
                        _ => {}
                    }

                    let mut seek: u32 = if self.r480b & 1 != 0 { self.r4807 as u32 } else { 1 };
                    while seek > 0 {
                        seek -= 1;
                        dec.decode(&rom);
                    }
                }
            }
            self.decompressor = dec;
        }

        let data = self.dcu_tile[(self.dcu_offset & 31) as usize];
        self.dcu_offset += 1;
        self.dcu_offset &= 8 * self.decompressor.bpp - 1;
        data
    }

    // ------------------------------------------------------------- data.cpp

    /// `SPC7110::dataromRead(addr)`
    pub fn datarom_read(&self, addr: u32) -> u8 {
        datarom_read(&self.drom, self.r4834, addr)
    }

    fn data_offset(&self) -> u32 {
        self.r4811 as u32 | (self.r4812 as u32) << 8 | (self.r4813 as u32) << 16
    }
    fn data_adjust(&self) -> u32 {
        self.r4814 as u32 | (self.r4815 as u32) << 8
    }
    fn data_stride(&self) -> u32 {
        self.r4816 as u32 | (self.r4817 as u32) << 8
    }
    fn set_data_offset(&mut self, addr: u32) {
        self.r4811 = addr as u8;
        self.r4812 = (addr >> 8) as u8;
        self.r4813 = (addr >> 16) as u8 & 0x7f;
    }
    fn set_data_adjust(&mut self, addr: u32) {
        self.r4814 = addr as u8;
        self.r4815 = (addr >> 8) as u8;
    }

    fn data_port_read(&mut self) {
        let offset = self.data_offset();
        let mut adjust = if self.r4818 & 2 != 0 { self.data_adjust() } else { 0 };
        if self.r4818 & 8 != 0 {
            adjust = adjust as u16 as i16 as i32 as u32;
        }
        self.r4810 = self.datarom_read(offset.wrapping_add(adjust));
    }

    fn data_port_increment_4810(&mut self) {
        let offset = self.data_offset();
        let mut stride = if self.r4818 & 1 != 0 { self.data_stride() } else { 1 };
        let mut adjust = self.data_adjust();
        if self.r4818 & 4 != 0 {
            stride = stride as u16 as i16 as i32 as u32;
        }
        if self.r4818 & 8 != 0 {
            adjust = adjust as u16 as i16 as i32 as u32;
        }
        if self.r4818 & 16 == 0 {
            self.set_data_offset(offset.wrapping_add(stride));
        }
        if self.r4818 & 16 != 0 {
            self.set_data_adjust(adjust.wrapping_add(stride));
        }
        self.data_port_read();
    }

    fn data_port_increment_adjust(&mut self, sel: u8) {
        if self.r4818 >> 5 != sel {
            return;
        }
        let offset = self.data_offset();
        let mut adjust = self.data_adjust();
        if self.r4818 & 8 != 0 {
            adjust = adjust as u16 as i16 as i32 as u32;
        }
        self.set_data_offset(offset.wrapping_add(adjust));
        self.data_port_read();
    }

    // -------------------------------------------------------------- alu.cpp

    /// Second half of `aluMultiply()` (after `addClocks(30)`).
    fn alu_multiply(&mut self) {
        let result: u32 = if self.r482e & 1 != 0 {
            let r0 = (self.r4824 as u16 | (self.r4825 as u16) << 8) as i16 as i32;
            let r1 = (self.r4820 as u16 | (self.r4821 as u16) << 8) as i16 as i32;
            r0.wrapping_mul(r1) as u32
        } else {
            let r0 = (self.r4824 as u16 | (self.r4825 as u16) << 8) as u32;
            let r1 = (self.r4820 as u16 | (self.r4821 as u16) << 8) as u32;
            r0.wrapping_mul(r1)
        };
        self.r4828 = result as u8;
        self.r4829 = (result >> 8) as u8;
        self.r482a = (result >> 16) as u8;
        self.r482b = (result >> 24) as u8;
        self.r482f &= 0x7f;
    }

    /// Second half of `aluDivide()` (after `addClocks(40)`).
    fn alu_divide(&mut self) {
        let dividend_u = self.r4820 as u32
            | (self.r4821 as u32) << 8
            | (self.r4822 as u32) << 16
            | (self.r4823 as u32) << 24;
        let divisor_u = self.r4826 as u16 | (self.r4827 as u16) << 8;

        let (quotient, remainder): (u32, u16) = if self.r482e & 1 != 0 {
            let dividend = dividend_u as i32;
            let divisor = divisor_u as i16;
            if divisor != 0 {
                let d = divisor as i32;
                (dividend.wrapping_div(d) as u32, dividend.wrapping_rem(d) as i16 as u16)
            } else {
                (0, dividend as i16 as u16)
            }
        } else {
            let dividend = dividend_u;
            let divisor = divisor_u;
            if divisor != 0 {
                (dividend / divisor as u32, (dividend % divisor as u32) as u16)
            } else {
                (0, dividend as u16)
            }
        };

        self.r4828 = quotient as u8;
        self.r4829 = (quotient >> 8) as u8;
        self.r482a = (quotient >> 16) as u8;
        self.r482b = (quotient >> 24) as u8;
        self.r482c = remainder as u8;
        self.r482d = (remainder >> 8) as u8;

        self.r482f &= 0x7f;
    }

    // --------------------------------------------------------- bus handlers

    fn reduce_io(addr: u32) -> u32 {
        let mut addr = addr;
        if (addr & 0xff0000) == 0x500000 {
            addr = 0x4800;
        }
        if (addr & 0xff0000) == 0x580000 {
            addr = 0x4808;
        }
        0x4800 | (addr & 0x3f)
    }

    /// `SPC7110::read` ($00-3f,80-bf:4800-483f; $50:0000-ffff; $58:0000-ffff)
    pub fn read<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, data: u8) -> u8 {
        self.run(host);
        let addr = Self::reduce_io(addr);

        match addr {
            0x4800 => {
                let counter = (self.r4809 as u16 | (self.r480a as u16) << 8).wrapping_sub(1);
                self.r4809 = counter as u8;
                self.r480a = (counter >> 8) as u8;
                self.dcu_read()
            }
            0x4801 => self.r4801,
            0x4802 => self.r4802,
            0x4803 => self.r4803,
            0x4804 => self.r4804,
            0x4805 => self.r4805,
            0x4806 => self.r4806,
            0x4807 => self.r4807,
            0x4808 => 0x00,
            0x4809 => self.r4809,
            0x480a => self.r480a,
            0x480b => self.r480b,
            0x480c => self.r480c,

            0x4810 => {
                let d = self.r4810;
                self.data_port_increment_4810();
                d
            }
            0x4811 => self.r4811,
            0x4812 => self.r4812,
            0x4813 => self.r4813,
            0x4814 => self.r4814,
            0x4815 => self.r4815,
            0x4816 => self.r4816,
            0x4817 => self.r4817,
            0x4818 => self.r4818,
            0x481a => {
                self.data_port_increment_adjust(3);
                0x00
            }

            0x4820 => self.r4820,
            0x4821 => self.r4821,
            0x4822 => self.r4822,
            0x4823 => self.r4823,
            0x4824 => self.r4824,
            0x4825 => self.r4825,
            0x4826 => self.r4826,
            0x4827 => self.r4827,
            0x4828 => self.r4828,
            0x4829 => self.r4829,
            0x482a => self.r482a,
            0x482b => self.r482b,
            0x482c => self.r482c,
            0x482d => self.r482d,
            0x482e => self.r482e,
            0x482f => self.r482f,

            0x4830 => self.r4830,
            0x4831 => self.r4831,
            0x4832 => self.r4832,
            0x4833 => self.r4833,
            0x4834 => self.r4834,
            _ => data,
        }
    }

    /// `SPC7110::write`
    pub fn write<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, data: u8) {
        self.run(host);
        let addr = Self::reduce_io(addr);

        match addr {
            0x4801 => self.r4801 = data,
            0x4802 => self.r4802 = data,
            0x4803 => self.r4803 = data & 0x7f,
            0x4804 => {
                self.r4804 = data;
                self.dcu_load_address();
            }
            0x4805 => self.r4805 = data,
            0x4806 => {
                self.r4806 = data;
                self.r480c &= 0x7f;
                self.dcu_pending = true;
            }
            0x4807 => self.r4807 = data,
            0x4808 => {}
            0x4809 => self.r4809 = data,
            0x480a => self.r480a = data,
            0x480b => self.r480b = data & 0x03,

            0x4811 => self.r4811 = data,
            0x4812 => self.r4812 = data,
            0x4813 => {
                self.r4813 = data & 0x7f;
                self.data_port_read();
            }
            0x4814 => {
                self.r4814 = data;
                self.data_port_increment_adjust(1);
            }
            0x4815 => {
                self.r4815 = data;
                if self.r4818 & 2 != 0 {
                    self.data_port_read();
                }
                self.data_port_increment_adjust(2);
            }
            0x4816 => self.r4816 = data,
            0x4817 => self.r4817 = data,
            0x4818 => {
                self.r4818 = data & 0x7f;
                self.data_port_read();
            }

            0x4820 => self.r4820 = data,
            0x4821 => self.r4821 = data,
            0x4822 => self.r4822 = data,
            0x4823 => self.r4823 = data,
            0x4824 => self.r4824 = data,
            0x4825 => {
                self.r4825 = data;
                self.r482f |= 0x81;
                self.mul_pending = true;
            }
            0x4826 => self.r4826 = data,
            0x4827 => {
                self.r4827 = data;
                self.r482f |= 0x80;
                self.div_pending = true;
            }
            0x482e => self.r482e = data & 0x01,

            0x4830 => self.r4830 = data & 0x87,
            0x4831 => self.r4831 = data & 0x07,
            0x4832 => self.r4832 = data & 0x07,
            0x4833 => self.r4833 = data & 0x07,
            0x4834 => self.r4834 = data & 0x07,
            _ => {}
        }
    }

    /// `SPC7110::mcuromRead`
    /// map address=00-3f,80-bf:8000-ffff mask=0x800000 => 00-3f:8000-ffff
    /// map address=c0-ff:0000-ffff mask=0xc00000 => c0-ff:0000-ffff
    pub fn mcurom_read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) -> u8 {
        let mut addr = addr;
        if addr < 0x100000 {
            addr &= 0x0fffff;
            if !self.prom.is_empty() {
                return mem_read(&self.prom, mirror(addr, self.prom.len() as u32));
            }
            addr |= 0x100000 * (self.r4830 & 7) as u32;
            return self.datarom_read(addr);
        }

        if addr < 0x200000 {
            addr &= 0x0fffff;
            if self.r4834 & 4 != 0 {
                return mem_read(&self.prom, mirror(0x100000 + addr, self.prom.len() as u32));
            }
            addr |= 0x100000 * (self.r4831 & 7) as u32;
            return self.datarom_read(addr);
        }

        if addr < 0x300000 {
            addr &= 0x0fffff;
            addr |= 0x100000 * (self.r4832 & 7) as u32;
            return self.datarom_read(addr);
        }

        if addr < 0x400000 {
            addr &= 0x0fffff;
            addr |= 0x100000 * (self.r4833 & 7) as u32;
            return self.datarom_read(addr);
        }

        data
    }

    /// `SPC7110::mcuromWrite` (no-op)
    pub fn mcurom_write<H: Host + ?Sized>(&mut self, _host: &mut H, _addr: u32, _data: u8) {}

    /// `SPC7110::mcuramRead`
    /// map address=00-3f,80-bf:6000-7fff mask=0x80e000 => 00-07:0000-ffff
    pub fn mcuram_read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, _data: u8) -> u8 {
        if self.r4830 & 0x80 != 0 {
            let a = mirror(addr, self.ram.len() as u32);
            return mem_read(&self.ram, a);
        }
        0x00
    }

    /// `SPC7110::mcuramWrite`
    pub fn mcuram_write<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) {
        if self.r4830 & 0x80 != 0 {
            let a = mirror(addr, self.ram.len() as u32);
            mem_write(&mut self.ram, a, data);
        }
    }
}

impl Decompressor {
    /// bsnes `Decompressor::serialize`
    fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        for root in self.context.iter_mut() {
            for node in root.iter_mut() {
                s.u8(&mut node.prediction);
                s.u8(&mut node.swap);
            }
        }
        s.u32(&mut self.bpp);
        s.u32(&mut self.offset);
        s.u32(&mut self.bits);
        s.u16(&mut self.range);
        s.u16(&mut self.input);
        s.u8(&mut self.output);
        s.u64(&mut self.pixels);
        s.u64(&mut self.colormap);
        s.u32(&mut self.result);
    }
}

impl Spc7110 {
    /// bsnes `runToSave` for this thread: finish an in-progress `main()` so the state is taken
    /// at the top of the thread's loop (where a loaded state resumes).
    pub fn run_to_save(&mut self) {
        while self.phase != Phase::Start {
            self.main();
        }
    }

    /// bsnes `SPC7110::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.constant(Self::FREQUENCY as u64, 4);
        s.u64(&mut self.clock);
        s.bytes(&mut self.ram);

        for r in [
            &mut self.r4801, &mut self.r4802, &mut self.r4803, &mut self.r4804, &mut self.r4805, &mut self.r4806,
            &mut self.r4807, &mut self.r4809, &mut self.r480a, &mut self.r480b, &mut self.r480c,
        ] {
            s.u8(r);
        }

        s.bool(&mut self.dcu_pending);
        s.u8(&mut self.dcu_mode); //uint2
        s.u32(&mut self.dcu_address); //uint23
        s.u32(&mut self.dcu_offset);
        s.bytes(&mut self.dcu_tile);
        self.decompressor.serialize_bsnes(s);

        for r in [
            &mut self.r4810, &mut self.r4811, &mut self.r4812, &mut self.r4813, &mut self.r4814, &mut self.r4815,
            &mut self.r4816, &mut self.r4817, &mut self.r4818, &mut self.r481a,
            &mut self.r4820, &mut self.r4821, &mut self.r4822, &mut self.r4823, &mut self.r4824, &mut self.r4825,
            &mut self.r4826, &mut self.r4827, &mut self.r4828, &mut self.r4829, &mut self.r482a, &mut self.r482b,
            &mut self.r482c, &mut self.r482d, &mut self.r482e, &mut self.r482f,
        ] {
            s.u8(r);
        }

        s.bool(&mut self.mul_pending);
        s.bool(&mut self.div_pending);

        for r in [&mut self.r4830, &mut self.r4831, &mut self.r4832, &mut self.r4833, &mut self.r4834] {
            s.u8(r);
        }
        if s.loading() {
            self.phase = Phase::Start;
        }
    }
}
