//! S-DD1 (port of bsnes sfc/coprocessor/sdd1).
//!
//! S-DD1 decompression algorithm: original code written by Andreas Naive (public domain
//! license); bsnes port written by byuu; translated to Rust here.
//!
//! The S-DD1 hooks the S-CPU DMA registers: the host must map
//! `00-3f,80-bf:4300-437f` to [`Sdd1::dma_read`] / [`Sdd1::dma_write`], which
//! snoop the transfer address ($43x2-$43x4) and size ($43x5-$43x6) and forward
//! to `Host::cpu_read_dma` / `Host::cpu_write_dma`.

use crate::{mem_read, Host};

/// MMC view (`SDD1::mmcRead`).
struct Mmc<'a> {
    rom: &'a [u8],
    banks: [u8; 4],
}

impl Mmc<'_> {
    fn read(&self, addr: u32) -> u8 {
        let bank = self.banks[(addr >> 20 & 3) as usize];
        mem_read(self.rom, ((bank & 0xf) as u32) << 20 | (addr & 0xfffff))
    }
}

static RUN_COUNT: [u8; 256] = [
    0x00, 0x00, 0x01, 0x00, 0x03, 0x01, 0x02, 0x00,
    0x07, 0x03, 0x05, 0x01, 0x06, 0x02, 0x04, 0x00,
    0x0f, 0x07, 0x0b, 0x03, 0x0d, 0x05, 0x09, 0x01,
    0x0e, 0x06, 0x0a, 0x02, 0x0c, 0x04, 0x08, 0x00,
    0x1f, 0x0f, 0x17, 0x07, 0x1b, 0x0b, 0x13, 0x03,
    0x1d, 0x0d, 0x15, 0x05, 0x19, 0x09, 0x11, 0x01,
    0x1e, 0x0e, 0x16, 0x06, 0x1a, 0x0a, 0x12, 0x02,
    0x1c, 0x0c, 0x14, 0x04, 0x18, 0x08, 0x10, 0x00,
    0x3f, 0x1f, 0x2f, 0x0f, 0x37, 0x17, 0x27, 0x07,
    0x3b, 0x1b, 0x2b, 0x0b, 0x33, 0x13, 0x23, 0x03,
    0x3d, 0x1d, 0x2d, 0x0d, 0x35, 0x15, 0x25, 0x05,
    0x39, 0x19, 0x29, 0x09, 0x31, 0x11, 0x21, 0x01,
    0x3e, 0x1e, 0x2e, 0x0e, 0x36, 0x16, 0x26, 0x06,
    0x3a, 0x1a, 0x2a, 0x0a, 0x32, 0x12, 0x22, 0x02,
    0x3c, 0x1c, 0x2c, 0x0c, 0x34, 0x14, 0x24, 0x04,
    0x38, 0x18, 0x28, 0x08, 0x30, 0x10, 0x20, 0x00,
    0x7f, 0x3f, 0x5f, 0x1f, 0x6f, 0x2f, 0x4f, 0x0f,
    0x77, 0x37, 0x57, 0x17, 0x67, 0x27, 0x47, 0x07,
    0x7b, 0x3b, 0x5b, 0x1b, 0x6b, 0x2b, 0x4b, 0x0b,
    0x73, 0x33, 0x53, 0x13, 0x63, 0x23, 0x43, 0x03,
    0x7d, 0x3d, 0x5d, 0x1d, 0x6d, 0x2d, 0x4d, 0x0d,
    0x75, 0x35, 0x55, 0x15, 0x65, 0x25, 0x45, 0x05,
    0x79, 0x39, 0x59, 0x19, 0x69, 0x29, 0x49, 0x09,
    0x71, 0x31, 0x51, 0x11, 0x61, 0x21, 0x41, 0x01,
    0x7e, 0x3e, 0x5e, 0x1e, 0x6e, 0x2e, 0x4e, 0x0e,
    0x76, 0x36, 0x56, 0x16, 0x66, 0x26, 0x46, 0x06,
    0x7a, 0x3a, 0x5a, 0x1a, 0x6a, 0x2a, 0x4a, 0x0a,
    0x72, 0x32, 0x52, 0x12, 0x62, 0x22, 0x42, 0x02,
    0x7c, 0x3c, 0x5c, 0x1c, 0x6c, 0x2c, 0x4c, 0x0c,
    0x74, 0x34, 0x54, 0x14, 0x64, 0x24, 0x44, 0x04,
    0x78, 0x38, 0x58, 0x18, 0x68, 0x28, 0x48, 0x08,
    0x70, 0x30, 0x50, 0x10, 0x60, 0x20, 0x40, 0x00,
];

#[derive(Clone, Copy)]
struct State {
    code_number: u8,
    next_if_mps: u8,
    next_if_lps: u8,
}

const fn st(c: u8, m: u8, l: u8) -> State {
    State { code_number: c, next_if_mps: m, next_if_lps: l }
}

static EVOLUTION_TABLE: [State; 33] = [
    st(0, 25, 25),
    st(0, 2, 1),
    st(0, 3, 1),
    st(0, 4, 2),
    st(0, 5, 3),
    st(1, 6, 4),
    st(1, 7, 5),
    st(1, 8, 6),
    st(1, 9, 7),
    st(2, 10, 8),
    st(2, 11, 9),
    st(2, 12, 10),
    st(2, 13, 11),
    st(3, 14, 12),
    st(3, 15, 13),
    st(3, 16, 14),
    st(3, 17, 15),
    st(4, 18, 16),
    st(4, 19, 17),
    st(5, 20, 18),
    st(5, 21, 19),
    st(6, 22, 20),
    st(6, 23, 21),
    st(7, 24, 22),
    st(7, 24, 23),
    st(0, 26, 1),
    st(1, 27, 2),
    st(2, 28, 4),
    st(3, 29, 8),
    st(4, 30, 12),
    st(5, 31, 16),
    st(6, 32, 18),
    st(7, 24, 22),
];

#[derive(savestate::Serializable, Clone, Copy, Default)]
struct Bg {
    mps_count: u8,
    lps_index: bool,
}

#[derive(savestate::Serializable, Clone, Copy, Default)]
struct ContextInfo {
    status: u8,
    mps: u8,
}

/// S-DD1 decompressor (Andreas Naive's algorithm).
#[derive(savestate::Serializable, Clone, Default)]
pub struct Decompressor {
    // IM
    im_offset: u32,
    im_bit_count: u32,
    // BG0-7
    bg: [Bg; 8],
    // PEM
    context_info: [ContextInfo; 32],
    // CM
    cm_bitplanes_info: u8,
    cm_context_bits_info: u8,
    cm_bit_number: u8,
    cm_current_bitplane: u8,
    cm_previous_bitplane_bits: [u16; 8],
    // OL
    ol_bitplanes_info: u8,
    r0: u8,
    r1: u8,
    r2: u8,
}

impl Decompressor {
    fn im_init(&mut self, offset: u32) {
        self.im_offset = offset;
        self.im_bit_count = 4;
    }

    fn im_get_code_word(&mut self, mmc: &Mmc, code_length: u8) -> u8 {
        let mut code_word: u8 = ((mmc.read(self.im_offset) as u32) << self.im_bit_count) as u8;
        self.im_bit_count += 1;

        if code_word & 0x80 != 0 {
            code_word |= (mmc.read(self.im_offset.wrapping_add(1)) as u32 >> (9 - self.im_bit_count)) as u8;
            self.im_bit_count += code_length as u32;
        }

        if self.im_bit_count & 0x08 != 0 {
            self.im_offset = self.im_offset.wrapping_add(1);
            self.im_bit_count &= 0x07;
        }

        code_word
    }

    fn gcd_get_run_count(&mut self, mmc: &Mmc, code_number: u8) -> (u8, Option<bool>) {
        let code_word = self.im_get_code_word(mmc, code_number);
        if code_word & 0x80 != 0 {
            (RUN_COUNT[(code_word >> (code_number ^ 0x07)) as usize], Some(true))
        } else {
            (1u8.wrapping_shl(code_number as u32), None)
        }
    }

    fn bg_get_bit(&mut self, mmc: &Mmc, code_number: u8) -> (u8, bool) {
        let n = code_number as usize;
        if !(self.bg[n].mps_count != 0 || self.bg[n].lps_index) {
            let (mps, lps) = self.gcd_get_run_count(mmc, code_number);
            self.bg[n].mps_count = mps;
            if let Some(l) = lps {
                self.bg[n].lps_index = l;
            }
        }

        let bit;
        if self.bg[n].mps_count != 0 {
            bit = 0;
            self.bg[n].mps_count -= 1;
        } else {
            bit = 1;
            self.bg[n].lps_index = false;
        }

        let end_of_run = !(self.bg[n].mps_count != 0 || self.bg[n].lps_index);
        (bit, end_of_run)
    }

    fn pem_get_bit(&mut self, mmc: &Mmc, context: u8) -> u8 {
        let ci = context as usize;
        let current_status = self.context_info[ci].status;
        let current_mps = self.context_info[ci].mps;
        let s = EVOLUTION_TABLE[current_status as usize];

        let (bit, end_of_run) = self.bg_get_bit(mmc, s.code_number);

        if end_of_run {
            if bit != 0 {
                if current_status & 0xfe == 0 {
                    self.context_info[ci].mps ^= 0x01;
                }
                self.context_info[ci].status = s.next_if_lps;
            } else {
                self.context_info[ci].status = s.next_if_mps;
            }
        }

        bit ^ current_mps
    }

    fn cm_init(&mut self, mmc: &Mmc, offset: u32) {
        self.cm_bitplanes_info = mmc.read(offset) & 0xc0;
        self.cm_context_bits_info = mmc.read(offset) & 0x30;
        self.cm_bit_number = 0;
        self.cm_previous_bitplane_bits = [0; 8];
        match self.cm_bitplanes_info {
            0x00 => self.cm_current_bitplane = 1,
            0x40 => self.cm_current_bitplane = 7,
            0x80 => self.cm_current_bitplane = 3,
            _ => {}
        }
    }

    fn cm_get_bit(&mut self, mmc: &Mmc) -> u8 {
        match self.cm_bitplanes_info {
            0x00 => self.cm_current_bitplane ^= 0x01,
            0x40 => {
                self.cm_current_bitplane ^= 0x01;
                if self.cm_bit_number & 0x7f == 0 {
                    self.cm_current_bitplane = (self.cm_current_bitplane.wrapping_add(2)) & 0x07;
                }
            }
            0x80 => {
                self.cm_current_bitplane ^= 0x01;
                if self.cm_bit_number & 0x7f == 0 {
                    self.cm_current_bitplane ^= 0x02;
                }
            }
            0xc0 => self.cm_current_bitplane = self.cm_bit_number & 0x07,
            _ => {}
        }

        let plane = (self.cm_current_bitplane & 7) as usize;
        let context_bits = self.cm_previous_bitplane_bits[plane];
        let mut current_context: u8 = (self.cm_current_bitplane & 0x01) << 4;
        current_context |= match self.cm_context_bits_info {
            0x00 => ((context_bits & 0x01c0) >> 5) | (context_bits & 0x0001),
            0x10 => ((context_bits & 0x0180) >> 5) | (context_bits & 0x0001),
            0x20 => ((context_bits & 0x00c0) >> 5) | (context_bits & 0x0001),
            _ => ((context_bits & 0x0180) >> 5) | (context_bits & 0x0003),
        } as u8;

        let bit = self.pem_get_bit(mmc, current_context);
        let cb = &mut self.cm_previous_bitplane_bits[plane];
        *cb <<= 1;
        *cb |= bit as u16;
        self.cm_bit_number = self.cm_bit_number.wrapping_add(1);
        bit
    }

    fn ol_init(&mut self, mmc: &Mmc, offset: u32) {
        self.ol_bitplanes_info = mmc.read(offset) & 0xc0;
        self.r0 = 0x01;
    }

    fn ol_decompress(&mut self, mmc: &Mmc) -> u8 {
        match self.ol_bitplanes_info {
            0x00 | 0x40 | 0x80 => {
                if self.r0 == 0 {
                    self.r0 = !self.r0;
                    return self.r2;
                }
                self.r0 = 0x80;
                self.r1 = 0;
                self.r2 = 0;
                while self.r0 != 0 {
                    if self.cm_get_bit(mmc) != 0 {
                        self.r1 |= self.r0;
                    }
                    if self.cm_get_bit(mmc) != 0 {
                        self.r2 |= self.r0;
                    }
                    self.r0 >>= 1;
                }
                self.r1
            }
            _ => {
                self.r0 = 0x01;
                self.r1 = 0;
                while self.r0 != 0 {
                    if self.cm_get_bit(mmc) != 0 {
                        self.r1 |= self.r0;
                    }
                    self.r0 <<= 1;
                }
                self.r1
            }
        }
    }

    fn init(&mut self, mmc: &Mmc, offset: u32) {
        self.im_init(offset);
        self.bg = [Bg::default(); 8];
        self.context_info = [ContextInfo::default(); 32];
        self.cm_init(mmc, offset);
        self.ol_init(mmc, offset);
    }

    fn read(&mut self, mmc: &Mmc) -> u8 {
        self.ol_decompress(mmc)
    }
}

/// Standalone S-DD1 decompression helper: decompresses `length` bytes starting
/// at `offset` of `rom` (with identity MMC banking `0,1,2,3`).
pub fn decompress(rom: &[u8], offset: u32, length: usize) -> Vec<u8> {
    let mmc = Mmc { rom, banks: [0, 1, 2, 3] };
    let mut d = Decompressor::default();
    d.init(&mmc, offset);
    (0..length).map(|_| d.read(&mmc)).collect()
}

#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
struct Dma {
    addr: u32, // uint24
    size: u16,
}

#[derive(savestate::Serializable, Clone)]
pub struct Sdd1 {
    #[savestate(skip)]
    pub rom: Vec<u8>,

    r4800: u8,
    r4801: u8,
    r4804: u8,
    r4805: u8,
    r4806: u8,
    r4807: u8,

    dma: [Dma; 8],
    dma_ready: bool,

    decompressor: Decompressor,
}

impl Default for Sdd1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sdd1 {
    pub fn new() -> Self {
        let mut s = Self {
            rom: Vec::new(),
            r4800: 0,
            r4801: 0,
            r4804: 0,
            r4805: 1,
            r4806: 2,
            r4807: 3,
            dma: [Dma::default(); 8],
            dma_ready: false,
            decompressor: Decompressor::default(),
        };
        s.power();
        s
    }

    pub fn unload(&mut self) {
        self.rom.clear();
    }

    /// bsnes also maps `00-3f,80-bf:4300-437f` here -> the host must route
    /// those addresses to `dma_read` / `dma_write`.
    pub fn power(&mut self) {
        self.r4800 = 0x00;
        self.r4801 = 0x00;
        self.r4804 = 0x00;
        self.r4805 = 0x01;
        self.r4806 = 0x02;
        self.r4807 = 0x03;
        self.dma = [Dma::default(); 8];
        self.dma_ready = false;
    }

    fn mmc(&self) -> Mmc<'_> {
        Mmc { rom: &self.rom, banks: [self.r4804, self.r4805, self.r4806, self.r4807] }
    }

    /// `SDD1::ioRead` ($00-3f,80-bf:4800-480f)
    pub fn io_read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, _data: u8) -> u8 {
        let addr = 0x4800 | (addr & 0xf);
        match addr {
            0x4800 => self.r4800,
            0x4801 => self.r4801,
            0x4804 => self.r4804,
            0x4805 => self.r4805,
            0x4806 => self.r4806,
            0x4807 => self.r4807,
            // 00-3f,80-bf:4802-4803,4808-480f falls through to ROM
            _ => mem_read(&self.rom, addr),
        }
    }

    /// `SDD1::ioWrite`
    pub fn io_write<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) {
        let addr = 0x4800 | (addr & 0xf);
        match addr {
            0x4800 => self.r4800 = data,
            0x4801 => self.r4801 = data,
            0x4804 => self.r4804 = data & 0x8f,
            0x4805 => self.r4805 = data & 0x8f,
            0x4806 => self.r4806 = data & 0x8f,
            0x4807 => self.r4807 = data & 0x8f,
            _ => {}
        }
    }

    /// `SDD1::dmaRead` ($00-3f,80-bf:4300-437f) -> `cpu.readDMA`
    pub fn dma_read<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, data: u8) -> u8 {
        host.cpu_read_dma(addr, data)
    }

    /// `SDD1::dmaWrite` ($00-3f,80-bf:4300-437f): snoops, then -> `cpu.writeDMA`
    pub fn dma_write<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, data: u8) {
        let channel = (addr >> 4 & 7) as usize;
        let d = &mut self.dma[channel];
        match addr & 15 {
            2 => d.addr = (d.addr & 0xffff00) | data as u32,
            3 => d.addr = (d.addr & 0xff00ff) | (data as u32) << 8,
            4 => d.addr = (d.addr & 0x00ffff) | (data as u32) << 16,
            5 => d.size = (d.size & 0xff00) | data as u16,
            6 => d.size = (d.size & 0x00ff) | (data as u16) << 8,
            _ => {}
        }
        host.cpu_write_dma(addr, data)
    }

    /// `SDD1::mmcRead`
    pub fn mmc_read(&self, addr: u32) -> u8 {
        self.mmc().read(addr)
    }

    /// `SDD1::mcuRead`
    /// map address=00-3f,80-bf:8000-ffff; map address=c0-ff:0000-ffff
    pub fn mcu_read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, _data: u8) -> u8 {
        let mut addr = addr;
        if addr & (1 << 22) == 0 {
            if addr & (1 << 23) == 0 && addr & (1 << 21) != 0 && self.r4805 & 0x80 != 0 {
                addr &= !(1 << 21);
            }
            if addr & (1 << 23) != 0 && addr & (1 << 21) != 0 && self.r4807 & 0x80 != 0 {
                addr &= !(1 << 21);
            }
            addr = (addr >> 1 & 0x1f8000) | (addr & 0x7fff);
            return mem_read(&self.rom, addr);
        }

        if self.r4800 & self.r4801 != 0 {
            for n in 0..8usize {
                if self.r4800 & (1 << n) != 0 && self.r4801 & (1 << n) != 0 && addr == self.dma[n].addr {
                    let mut dec = std::mem::take(&mut self.decompressor);
                    let data;
                    {
                        let mmc = Mmc {
                            rom: &self.rom,
                            banks: [self.r4804, self.r4805, self.r4806, self.r4807],
                        };
                        if !self.dma_ready {
                            dec.init(&mmc, addr);
                            self.dma_ready = true;
                        }
                        data = dec.read(&mmc);
                    }
                    self.decompressor = dec;
                    self.dma[n].size = self.dma[n].size.wrapping_sub(1);
                    if self.dma[n].size == 0 {
                        self.dma_ready = false;
                        self.r4801 &= !(1u8 << n);
                    }
                    return data;
                }
            }
        }

        self.mmc_read(addr)
    }

    /// `SDD1::mcuWrite` (no-op)
    pub fn mcu_write<H: Host + ?Sized>(&mut self, _host: &mut H, _addr: u32, _data: u8) {}
}

impl Decompressor {
    /// bsnes `SDD1::Decompressor::serialize` (IM, GCD, BG0-7, PEM, CM, OL).
    fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.u32(&mut self.im_offset);
        s.u32(&mut self.im_bit_count);
        for bg in self.bg.iter_mut() {
            s.u8(&mut bg.mps_count);
            s.bool(&mut bg.lps_index);
        }
        for info in self.context_info.iter_mut() {
            s.u8(&mut info.status);
            s.u8(&mut info.mps);
        }
        s.u8(&mut self.cm_bitplanes_info);
        s.u8(&mut self.cm_context_bits_info);
        s.u8(&mut self.cm_bit_number);
        s.u8(&mut self.cm_current_bitplane);
        s.words(&mut self.cm_previous_bitplane_bits);
        s.u8(&mut self.ol_bitplanes_info);
        s.u8(&mut self.r0);
        s.u8(&mut self.r1);
        s.u8(&mut self.r2);
    }
}

impl Sdd1 {
    /// bsnes `SDD1::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        for r in [&mut self.r4800, &mut self.r4801, &mut self.r4804, &mut self.r4805, &mut self.r4806, &mut self.r4807] {
            s.u8(r);
        }
        for ch in self.dma.iter_mut() {
            s.u32(&mut ch.addr); //uint24
            s.u16(&mut ch.size);
        }
        s.bool(&mut self.dma_ready);
        self.decompressor.serialize_bsnes(s);
    }
}
