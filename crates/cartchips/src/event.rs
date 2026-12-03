//! SNES-EVENT boards (HLE of the uPD78214), port of bsnes sfc/coprocessor/event.
//! A Thread at 1 Hz.

use crate::{mem_read, mirror, Host};

#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum EventBoard {
    #[default]
    Unknown,
    CampusChallenge92,
    PowerFest94,
}

impl EventBoard {
    /// From the manifest `identifier` text.
    pub fn from_identifier(s: &str) -> Self {
        match s {
            "Campus Challenge '92" => Self::CampusChallenge92,
            "PowerFest '94" => Self::PowerFest94,
            _ => Self::Unknown,
        }
    }
}

#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct Event {
    pub clock: i64,
    #[savestate(skip)]
    cpu_frequency: u32,

    /// [Program, Level-1, Level-2, Level-3]
    #[savestate(skip)]
    pub rom: [Vec<u8>; 4],
    #[savestate(skip)]
    pub board: EventBoard,
    /// seconds
    pub timer: u32,

    status: u8,
    select: u8,
    timer_active: bool,
    score_active: bool,
    timer_seconds_remaining: u32,
    score_seconds_remaining: u32,
}

impl Event {
    pub const FREQUENCY: u32 = 1;

    pub fn new() -> Self {
        Self { cpu_frequency: 21_477_272, ..Self::default() }
    }

    pub fn frequency(&self) -> u32 {
        Self::FREQUENCY
    }

    fn step(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
    }

    pub fn run<H: Host + ?Sized>(&mut self, _host: &mut H) {
        while self.clock < 0 {
            self.main();
        }
    }

    fn main(&mut self) {
        if self.score_active && self.score_seconds_remaining != 0 {
            self.score_seconds_remaining -= 1;
            if self.score_seconds_remaining == 0 {
                self.score_active = false;
            }
        }

        if self.timer_active && self.timer_seconds_remaining != 0 {
            self.timer_seconds_remaining -= 1;
            if self.timer_seconds_remaining == 0 {
                self.timer_active = false;
                self.status |= 0x02; // time over
                self.score_active = true;
                self.score_seconds_remaining = 5;
            }
        }

        self.step(1);
    }

    pub fn unload(&mut self) {
        for r in self.rom.iter_mut() {
            r.clear();
        }
    }

    /// `dip_value` = the DIP chip's `value` (switches 0-3: 3 + 0-15 extra minutes).
    pub fn power(&mut self, cpu_frequency: u32, dip_value: u8) {
        self.cpu_frequency = cpu_frequency;
        self.clock = 0;
        self.timer = (3 + (dip_value & 15) as u32) * 60;
        self.status = 0;
        self.select = 0;
        self.timer_active = false;
        self.score_active = false;
        self.timer_seconds_remaining = 0;
        self.score_seconds_remaining = 0;
    }

    fn rom_read(&self, id: usize, addr: u32, data: u8) -> u8 {
        let r = &self.rom[id];
        if r.is_empty() {
            return data;
        }
        mem_read(r, mirror(addr, r.len() as u32))
    }

    /// `Event::mcuRead`
    pub fn mcu_read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) -> u8 {
        let mut addr = addr;
        if self.board == EventBoard::CampusChallenge92 {
            let mut id = 0;
            if self.select == 0x09 {
                id = 1;
            }
            if self.select == 0x05 {
                id = 2;
            }
            if self.select == 0x03 {
                id = 3;
            }
            if (addr & 0x808000) == 0x808000 {
                id = 0;
            }

            if addr & 0x008000 != 0 {
                addr = ((addr & 0x7f0000) >> 1) | (addr & 0x7fff);
                return self.rom_read(id, addr, data);
            }
        }

        if self.board == EventBoard::PowerFest94 {
            let mut id = 0;
            if self.select == 0x09 {
                id = 1;
            }
            if self.select == 0x0c {
                id = 2;
            }
            if self.select == 0x0a {
                id = 3;
            }
            if (addr & 0x208000) == 0x208000 {
                id = 0;
            }

            if addr & 0x400000 != 0 {
                addr &= 0x3fffff;
                return self.rom_read(id, addr, data);
            }

            if addr & 0x008000 != 0 {
                addr &= 0x1fffff;
                if id != 2 {
                    addr = ((addr & 0x1f0000) >> 1) | (addr & 0x7fff);
                }
                return self.rom_read(id, addr, data);
            }
        }

        data
    }

    /// `Event::mcuWrite` (no-op)
    pub fn mcu_write<H: Host + ?Sized>(&mut self, _host: &mut H, _addr: u32, _data: u8) {}

    /// `Event::read`
    pub fn read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) -> u8 {
        if addr == 0x106000 || addr == 0xc00000 {
            return self.status;
        }
        data
    }

    /// `Event::write`
    pub fn write<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) {
        if addr == 0x206000 || addr == 0xe00000 {
            self.select = data;
            if self.timer != 0 && data == 0x09 {
                self.timer_active = true;
                self.timer_seconds_remaining = self.timer;
            }
        }
    }
}

impl Event {
    /// bsnes `Event::serialize` (Thread: uint32 frequency, int64 clock).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.constant(Self::FREQUENCY as u64, 4);
        s.u64(&mut self.clock);
        s.u8(&mut self.status);
        s.u8(&mut self.select);
        s.bool(&mut self.timer_active);
        s.bool(&mut self.score_active);
        s.u32(&mut self.timer_seconds_remaining);
        s.u32(&mut self.score_seconds_remaining);
    }
}
