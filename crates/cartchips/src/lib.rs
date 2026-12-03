//! cartchips: port of the bsnes cartridge coprocessors / slot devices that do
//! not need their own CPU core:
//!
//! * [`spc7110::Spc7110`] (decompressor, data port, ALU, MCU ROM/RAM mapping)
//! * [`sdd1::Sdd1`] (S-DD1 incl. decompressor, DMA register snooping)
//! * [`obc1::Obc1`]
//! * [`epsonrtc::EpsonRtc`] (RTC-4513) and [`sharprtc::SharpRtc`] (S-RTC)
//! * [`msu1::Msu1`]
//! * [`mcc::Mcc`] (BS-X MCC), [`bsmemory::BsMemory`], [`sufamiturbo::SufamiTurbo`]
//! * [`dip::Dip`], [`event::Event`]
//! * [`satellaview::Satellaview`] (BS-X base unit), [`s21fx::S21fx`]
//!
//! Scheduling: the S-CPU is master. Every thread chip has `pub clock: i64`
//! (bsnes `Thread::clock` units). The host does
//! `chip.clock -= cpu_clocks as i64 * chip.frequency() as i64` and calls
//! `chip.run(host)`, which executes `main()` iterations while `clock < 0`.
//! The chip's `step(clocks)` adds `clocks * cpu_frequency` (given at `power`).

pub mod bsmemory;
pub mod dip;
pub mod epsonrtc;
pub mod event;
pub mod mcc;
pub mod msu1;
pub mod obc1;
pub mod s21fx;
pub mod satellaview;
pub mod sdd1;
pub mod sharprtc;
pub mod spc7110;
pub mod sufamiturbo;

pub use bsmemory::BsMemory;
pub use dip::Dip;
pub use epsonrtc::EpsonRtc;
pub use event::{Event, EventBoard};
pub use mcc::Mcc;
pub use msu1::Msu1;
pub use obc1::Obc1;
pub use s21fx::S21fx;
pub use satellaview::Satellaview;
pub use sdd1::Sdd1;
pub use sharprtc::SharpRtc;
pub use spc7110::Spc7110;
pub use sufamiturbo::SufamiTurbo;

/// A readable host file (bsnes `vfs::file`), used by the MSU-1.
pub trait Stream {
    fn size(&self) -> u64;
    fn seek(&mut self, offset: u64);
    fn offset(&self) -> u64;
    /// Reads one byte and advances; returns 0 past the end.
    fn read(&mut self) -> u8;
    fn end(&self) -> bool {
        self.offset() >= self.size()
    }
}

/// Everything these chips need from outside themselves.
/// Host methods must never call back into the chip that invoked them.
pub trait Host {
    /// `cpu.readDMA(addr, data)`: S-CPU DMA register read ($43xx). Used by S-DD1.
    fn cpu_read_dma(&mut self, addr: u32, data: u8) -> u8;
    /// `cpu.writeDMA(addr, data)`: S-CPU DMA register write ($43xx). Used by S-DD1.
    fn cpu_write_dma(&mut self, addr: u32, data: u8);
    /// Wall-clock unix time (`time(0)`). Used by the RTCs (load/save) and Satellaview.
    fn now(&self) -> i64;
    /// Seconds to add to a unix time to obtain local time (emulates `localtime()`).
    fn utc_offset(&self) -> i64 {
        0
    }
    /// Opens a file of the game (e.g. "msu1/data.rom", "msu1/track-3.pcm").
    fn open_stream(&mut self, name: &str) -> Option<Box<dyn Stream>>;
    /// `cpu.active()`: true while the S-CPU is the thread performing the access.
    /// (BS Memory block erase becomes asynchronous when true.)
    fn cpu_active(&self) -> bool {
        true
    }
    /// `dsp.mute()` (MSU-1 silences its output while the DSP is muted).
    fn dsp_mute(&self) -> bool {
        false
    }
    /// `system.runAhead` (MSU-1 does not emit samples while running ahead).
    fn run_ahead(&self) -> bool {
        false
    }
}

/// A host with no capabilities (DMA forwards return `data`, no files, time 0).
#[derive(Default, Debug, Clone, Copy)]
pub struct NullHost;

impl Host for NullHost {
    fn cpu_read_dma(&mut self, _addr: u32, data: u8) -> u8 {
        data
    }
    fn cpu_write_dma(&mut self, _addr: u32, _data: u8) {}
    fn now(&self) -> i64 {
        0
    }
    fn open_stream(&mut self, _name: &str) -> Option<Box<dyn Stream>> {
        None
    }
}

/// An in-memory [`Stream`] (handy for hosts and tests).
#[derive(Debug, Clone, Default)]
pub struct MemoryStream {
    pub data: Vec<u8>,
    pub pos: u64,
}

impl MemoryStream {
    pub fn new(data: Vec<u8>) -> Self {
        Self { data, pos: 0 }
    }
}

impl Stream for MemoryStream {
    fn size(&self) -> u64 {
        self.data.len() as u64
    }
    fn seek(&mut self, offset: u64) {
        self.pos = offset;
    }
    fn offset(&self) -> u64 {
        self.pos
    }
    fn read(&mut self) -> u8 {
        let b = self.data.get(self.pos as usize).copied().unwrap_or(0);
        self.pos += 1;
        b
    }
}

/// bsnes `Bus::mirror(addr, size)`.
pub fn mirror(addr: u32, size: u32) -> u32 {
    if size == 0 {
        return 0;
    }
    let mut addr = addr;
    let mut size = size;
    let mut base = 0u32;
    let mut mask: u32 = 1 << 23;
    while addr >= size {
        if addr & !(mask | (mask - 1)) != 0 {
            mask = 1 << (31 - addr.leading_zeros());
        }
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

/// Out-of-range safe memory read (bsnes would read out of bounds; we return 0).
#[inline]
pub(crate) fn mem_read(mem: &[u8], addr: u32) -> u8 {
    mem.get(addr as usize).copied().unwrap_or(0)
}

#[inline]
pub(crate) fn mem_write(mem: &mut [u8], addr: u32, data: u8) {
    if let Some(b) = mem.get_mut(addr as usize) {
        *b = data;
    }
}

/// Broken-down local time (subset of C `struct tm`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tm {
    pub sec: u32,
    pub min: u32,
    pub hour: u32,
    /// 1-31
    pub mday: u32,
    /// 0-11
    pub mon: u32,
    /// years since 1900
    pub year: i64,
    /// 0 = Sunday
    pub wday: u32,
}

/// `localtime(timestamp)` where local time = `timestamp + utc_offset`.
pub fn localtime(timestamp: i64, utc_offset: i64) -> Tm {
    let t = timestamp + utc_offset;
    let days = t.div_euclid(86400);
    let secs = t.rem_euclid(86400);
    // civil_from_days (Howard Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    Tm {
        sec: (secs % 60) as u32,
        min: (secs / 60 % 60) as u32,
        hour: (secs / 3600) as u32,
        mday: d as u32,
        mon: (m - 1) as u32,
        year: y - 1900,
        wday: (days + 4).rem_euclid(7) as u32,
    }
}
