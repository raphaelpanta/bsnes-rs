//! Epson RTC-4513 (port of bsnes sfc/coprocessor/epsonrtc). A Thread at 32768*64 Hz.
//!
//! Field widths follow bsnes' variable-length integers (comments give bits);
//! every assignment masks accordingly so invalid BCD behaves bit-perfectly.

use crate::{localtime, Host};

#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Mode,
    Seek,
    Read,
    Write,
}

#[derive(savestate::Serializable, Clone, Debug)]
pub struct EpsonRtc {
    pub clock: i64,
    #[savestate(skip)]
    cpu_frequency: u32,

    pub clocks: u32, // uint21
    pub seconds: u32,

    pub chipselect: u8, // uint2
    pub state: State,
    pub mdr: u8,    // uint4
    pub offset: u8, // uint4
    pub wait: u32,
    pub ready: u8,    // uint1
    pub holdtick: u8, // uint1

    pub secondlo: u8,       // 4
    pub secondhi: u8,       // 3
    pub batteryfailure: u8, // 1

    pub minutelo: u8, // 4
    pub minutehi: u8, // 3
    pub resync: u8,   // 1

    pub hourlo: u8,   // 4
    pub hourhi: u8,   // 2
    pub meridian: u8, // 1

    pub daylo: u8,  // 4
    pub dayhi: u8,  // 2
    pub dayram: u8, // 1

    pub monthlo: u8,  // 4
    pub monthhi: u8,  // 1
    pub monthram: u8, // 2

    pub yearlo: u8, // 4
    pub yearhi: u8, // 4

    pub weekday: u8, // 3

    pub hold: u8,
    pub calendar: u8,
    pub irqflag: u8,
    pub roundseconds: u8,

    pub irqmask: u8,
    pub irqduty: u8,
    pub irqperiod: u8, // 2

    pub pause: u8,
    pub stop: u8,
    pub atime: u8,
    pub test: u8,
}

impl Default for EpsonRtc {
    fn default() -> Self {
        Self::new()
    }
}

impl EpsonRtc {
    pub const FREQUENCY: u32 = 32_768 * 64;

    pub fn new() -> Self {
        let mut s = Self {
            clock: 0,
            cpu_frequency: 21_477_272,
            clocks: 0,
            seconds: 0,
            chipselect: 0,
            state: State::Mode,
            mdr: 0,
            offset: 0,
            wait: 0,
            ready: 0,
            holdtick: 0,
            secondlo: 0,
            secondhi: 0,
            batteryfailure: 0,
            minutelo: 0,
            minutehi: 0,
            resync: 0,
            hourlo: 0,
            hourhi: 0,
            meridian: 0,
            daylo: 0,
            dayhi: 0,
            dayram: 0,
            monthlo: 0,
            monthhi: 0,
            monthram: 0,
            yearlo: 0,
            yearhi: 0,
            weekday: 0,
            hold: 0,
            calendar: 0,
            irqflag: 0,
            roundseconds: 0,
            irqmask: 0,
            irqduty: 0,
            irqperiod: 0,
            pause: 0,
            stop: 0,
            atime: 0,
            test: 0,
        };
        s.initialize();
        s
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
        if self.wait != 0 {
            self.wait -= 1;
            if self.wait == 0 {
                self.ready = 1;
            }
        }

        self.clocks = (self.clocks + 1) & 0x1fffff;
        if self.clocks & !0x00ff == 0 {
            self.round_seconds(); // 125 microseconds
        }
        if self.clocks & !0x3fff == 0 {
            self.duty(); // 1/128th second
        }
        if self.clocks & !0x7fff == 0 {
            self.irq(0); // 1/64th second
        }
        if self.clocks == 0 {
            self.seconds += 1;
            self.irq(1);
            if self.seconds % 60 == 0 {
                self.irq(2);
            }
            if self.seconds % 1440 == 0 {
                self.irq(3);
                self.seconds = 0;
            }
            self.tick();
        }

        self.step(1);
    }

    /// Called at cartridge load (before `load()`).
    pub fn initialize(&mut self) {
        self.secondlo = 0;
        self.secondhi = 0;
        self.batteryfailure = 1;
        self.minutelo = 0;
        self.minutehi = 0;
        self.resync = 0;
        self.hourlo = 0;
        self.hourhi = 0;
        self.meridian = 0;
        self.daylo = 0;
        self.dayhi = 0;
        self.dayram = 0;
        self.monthlo = 0;
        self.monthhi = 0;
        self.monthram = 0;
        self.yearlo = 0;
        self.yearhi = 0;
        self.weekday = 0;
        self.hold = 0;
        self.calendar = 0;
        self.irqflag = 0;
        self.roundseconds = 0;
        self.irqmask = 0;
        self.irqduty = 0;
        self.irqperiod = 0;
        self.pause = 0;
        self.stop = 0;
        self.atime = 0;
        self.test = 0;
    }

    pub fn power(&mut self, cpu_frequency: u32) {
        self.cpu_frequency = cpu_frequency;
        self.clock = 0;
        self.clocks = 0;
        self.seconds = 0;
        self.chipselect = 0;
        self.state = State::Mode;
        self.offset = 0;
        self.wait = 0;
        self.ready = 0;
        self.holdtick = 0;
    }

    /// `EpsonRTC::synchronize(timestamp)`: sets the clock to `localtime(timestamp)`.
    pub fn synchronize<H: Host + ?Sized>(&mut self, host: &H, timestamp: i64) {
        let t = localtime(timestamp, host.utc_offset());

        let second = t.sec.min(59);
        self.secondlo = (second % 10) as u8 & 15;
        self.secondhi = (second / 10) as u8 & 7;

        let minute = t.min;
        self.minutelo = (minute % 10) as u8 & 15;
        self.minutehi = (minute / 10) as u8 & 7;

        let mut hour = t.hour;
        if self.atime != 0 {
            self.hourlo = (hour % 10) as u8 & 15;
            self.hourhi = (hour / 10) as u8 & 3;
        } else {
            self.meridian = (hour >= 12) as u8;
            hour %= 12;
            if hour == 0 {
                hour = 12;
            }
            self.hourlo = (hour % 10) as u8 & 15;
            self.hourhi = (hour / 10) as u8 & 3;
        }

        let day = t.mday;
        self.daylo = (day % 10) as u8 & 15;
        self.dayhi = (day / 10) as u8 & 3;

        let month = 1 + t.mon;
        self.monthlo = (month % 10) as u8 & 15;
        self.monthhi = (month / 10) as u8 & 1;

        let year = t.year.rem_euclid(100) as u32;
        self.yearlo = (year % 10) as u8;
        self.yearhi = (year / 10) as u8;

        self.weekday = t.wday as u8 & 7;

        self.resync = 1;
    }

    /// `EpsonRTC::read` (addr & 3)
    pub fn read<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, data: u8) -> u8 {
        self.run(host);
        let addr = addr & 3;

        if addr == 0 {
            return self.chipselect;
        }

        if addr == 1 {
            if self.chipselect != 1 {
                return 0;
            }
            if self.ready == 0 {
                return 0;
            }
            if self.state == State::Write {
                return self.mdr;
            }
            if self.state != State::Read {
                return 0;
            }
            self.ready = 0;
            self.wait = 8;
            let o = self.offset;
            self.offset = (self.offset + 1) & 15;
            return self.rtc_read(o);
        }

        if addr == 2 {
            return self.ready << 7;
        }

        data
    }

    /// `EpsonRTC::write`
    pub fn write<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, data: u8) {
        self.run(host);
        let addr = addr & 3;
        let data = data & 15;

        if addr == 0 {
            self.chipselect = data & 3;
            if self.chipselect != 1 {
                self.rtc_reset();
            }
            self.ready = 1;
        }

        if addr == 1 {
            if self.chipselect != 1 {
                return;
            }
            if self.ready == 0 {
                return;
            }

            if self.state == State::Mode {
                if data != 0x03 && data != 0x0c {
                    return;
                }
                self.state = State::Seek;
                self.ready = 0;
                self.wait = 8;
                self.mdr = data;
            } else if self.state == State::Seek {
                if self.mdr == 0x03 {
                    self.state = State::Write;
                }
                if self.mdr == 0x0c {
                    self.state = State::Read;
                }
                self.offset = data;
                self.ready = 0;
                self.wait = 8;
                self.mdr = data;
            } else if self.state == State::Write {
                let o = self.offset;
                self.offset = (self.offset + 1) & 15;
                self.rtc_write(o, data);
                self.ready = 0;
                self.wait = 8;
                self.mdr = data;
            }
        }
    }

    // ----------------------------------------------------------- memory.cpp

    fn rtc_reset(&mut self) {
        self.state = State::Mode;
        self.offset = 0;
        self.resync = 0;
        self.pause = 0;
        self.test = 0;
    }

    pub fn rtc_read(&mut self, addr: u8) -> u8 {
        (match addr & 15 {
            0 => self.secondlo,
            1 => self.secondhi | self.batteryfailure << 3,
            2 => self.minutelo,
            3 => self.minutehi | self.resync << 3,
            4 => self.hourlo,
            5 => self.hourhi | self.meridian << 2 | self.resync << 3,
            6 => self.daylo,
            7 => self.dayhi | self.dayram << 2 | self.resync << 3,
            8 => self.monthlo,
            9 => self.monthhi | self.monthram << 1 | self.resync << 3,
            10 => self.yearlo,
            11 => self.yearhi,
            12 => self.weekday | self.resync << 3,
            13 => {
                let readflag = self.irqflag & (self.irqmask ^ 1);
                self.irqflag = 0;
                self.hold | self.calendar << 1 | readflag << 2 | self.roundseconds << 3
            }
            14 => self.irqmask | self.irqduty << 1 | self.irqperiod << 2,
            _ => self.pause | self.stop << 1 | self.atime << 2 | self.test << 3,
        }) & 15
    }

    pub fn rtc_write(&mut self, addr: u8, data: u8) {
        let data = data & 15;
        match addr & 15 {
            0 => self.secondlo = data,
            1 => {
                self.secondhi = data & 7;
                self.batteryfailure = data >> 3 & 1;
            }
            2 => self.minutelo = data,
            3 => self.minutehi = data & 7,
            4 => self.hourlo = data,
            5 => {
                self.hourhi = data & 3;
                self.meridian = data >> 2 & 1;
                if self.atime == 1 {
                    self.meridian = 0;
                }
                if self.atime == 0 {
                    self.hourhi &= 1;
                }
            }
            6 => self.daylo = data,
            7 => {
                self.dayhi = data & 3;
                self.dayram = data >> 2 & 1;
            }
            8 => self.monthlo = data,
            9 => {
                self.monthhi = data & 1;
                self.monthram = data >> 1 & 3;
            }
            10 => self.yearlo = data,
            11 => self.yearhi = data,
            12 => self.weekday = data & 7,
            13 => {
                let held = self.hold;
                self.hold = data & 1;
                self.calendar = data >> 1 & 1;
                self.roundseconds = data >> 3 & 1;
                if held == 1 && self.hold == 0 && self.holdtick == 1 {
                    self.holdtick = 0;
                    self.tick_second();
                }
            }
            14 => {
                self.irqmask = data & 1;
                self.irqduty = data >> 1 & 1;
                self.irqperiod = data >> 2 & 3;
            }
            _ => {
                self.pause = data & 1;
                self.stop = data >> 1 & 1;
                self.atime = data >> 2 & 1;
                self.test = data >> 3 & 1;
                if self.atime == 1 {
                    self.meridian = 0;
                }
                if self.atime == 0 {
                    self.hourhi &= 1;
                }
                if self.pause != 0 {
                    self.secondlo = 0;
                    self.secondhi = 0;
                }
            }
        }
    }

    /// `EpsonRTC::load(data)`; `now` = current unix time (`time(0)`).
    pub fn load(&mut self, data: &[u8; 16], now: i64) {
        self.secondlo = data[0] & 15;
        self.secondhi = data[0] >> 4 & 7;
        self.batteryfailure = data[0] >> 7 & 1;

        self.minutelo = data[1] & 15;
        self.minutehi = data[1] >> 4 & 7;
        self.resync = data[1] >> 7 & 1;

        self.hourlo = data[2] & 15;
        self.hourhi = data[2] >> 4 & 3;
        self.meridian = data[2] >> 6 & 1;

        self.daylo = data[3] & 15;
        self.dayhi = data[3] >> 4 & 3;
        self.dayram = data[3] >> 6 & 1;

        self.monthlo = data[4] & 15;
        self.monthhi = data[4] >> 4 & 1;
        self.monthram = data[4] >> 5 & 3;

        self.yearlo = data[5] & 15;
        self.yearhi = data[5] >> 4 & 15;

        self.weekday = data[6] & 7;

        self.hold = data[6] >> 4 & 1;
        self.calendar = data[6] >> 5 & 1;
        self.irqflag = data[6] >> 6 & 1;
        self.roundseconds = data[6] >> 7 & 1;

        self.irqmask = data[7] & 1;
        self.irqduty = data[7] >> 1 & 1;
        self.irqperiod = data[7] >> 2 & 3;

        self.pause = data[7] >> 4 & 1;
        self.stop = data[7] >> 5 & 1;
        self.atime = data[7] >> 6 & 1;
        self.test = data[7] >> 7 & 1;

        let mut timestamp: u64 = 0;
        for byte in 0..8 {
            timestamp |= (data[8 + byte] as u64) << (byte * 8);
        }

        // bsnes: uint64 diff = time(0) - timestamp (clamped here for future timestamps)
        let mut diff = (now as u64).saturating_sub(timestamp);
        while diff >= 60 * 60 * 24 {
            self.tick_day();
            diff -= 60 * 60 * 24;
        }
        while diff >= 60 * 60 {
            self.tick_hour();
            diff -= 60 * 60;
        }
        while diff >= 60 {
            self.tick_minute();
            diff -= 60;
        }
        while diff > 0 {
            self.tick_second();
            diff -= 1;
        }
    }

    /// `EpsonRTC::save()`; `now` = current unix time.
    pub fn save(&self, now: i64) -> [u8; 16] {
        let mut data = [0u8; 16];
        data[0] = self.secondlo | self.secondhi << 4 | self.batteryfailure << 7;
        data[1] = self.minutelo | self.minutehi << 4 | self.resync << 7;
        data[2] = self.hourlo | self.hourhi << 4 | self.meridian << 6 | self.resync << 7;
        data[3] = self.daylo | self.dayhi << 4 | self.dayram << 6 | self.resync << 7;
        data[4] = self.monthlo | self.monthhi << 4 | self.monthram << 5 | self.resync << 7;
        data[5] = self.yearlo | self.yearhi << 4;
        data[6] = self.weekday
            | self.resync << 3
            | self.hold << 4
            | self.calendar << 5
            | self.irqflag << 6
            | self.roundseconds << 7;
        data[7] = self.irqmask
            | self.irqduty << 1
            | self.irqperiod << 2
            | self.pause << 4
            | self.stop << 5
            | self.atime << 6
            | self.test << 7;

        let mut timestamp = now as u64;
        for byte in 0..8 {
            data[8 + byte] = timestamp as u8;
            timestamp >>= 8;
        }
        data
    }

    // ------------------------------------------------------------- time.cpp

    fn irq(&mut self, period: u8) {
        if self.stop != 0 || self.pause != 0 {
            return;
        }
        if period == self.irqperiod {
            self.irqflag = 1;
        }
    }

    fn duty(&mut self) {
        if self.irqduty != 0 {
            self.irqflag = 0;
        }
    }

    fn round_seconds(&mut self) {
        if self.roundseconds == 0 {
            return;
        }
        self.roundseconds = 0;
        if self.secondhi >= 3 {
            self.tick_minute();
        }
        self.secondlo = 0;
        self.secondhi = 0;
    }

    fn tick(&mut self) {
        if self.stop != 0 || self.pause != 0 {
            return;
        }
        if self.hold != 0 {
            self.holdtick = 1;
            return;
        }
        self.resync = 1;
        self.tick_second();
    }

    pub fn tick_second(&mut self) {
        if self.secondlo <= 8 || self.secondlo == 12 {
            self.secondlo = (self.secondlo + 1) & 15;
        } else {
            self.secondlo = 0;
            if self.secondhi < 5 {
                self.secondhi = (self.secondhi + 1) & 7;
            } else {
                self.secondhi = 0;
                self.tick_minute();
            }
        }
    }

    pub fn tick_minute(&mut self) {
        if self.minutelo <= 8 || self.minutelo == 12 {
            self.minutelo = (self.minutelo + 1) & 15;
        } else {
            self.minutelo = 0;
            if self.minutehi < 5 {
                self.minutehi = (self.minutehi + 1) & 7;
            } else {
                self.minutehi = 0;
                self.tick_hour();
            }
        }
    }

    pub fn tick_hour(&mut self) {
        let not_odd = |v: u8| ((v & 1) == 0) as u8;
        if self.atime != 0 {
            if self.hourhi < 2 {
                if self.hourlo <= 8 || self.hourlo == 12 {
                    self.hourlo = (self.hourlo + 1) & 15;
                } else {
                    self.hourlo = not_odd(self.hourlo);
                    self.hourhi = (self.hourhi + 1) & 3;
                }
            } else if self.hourlo != 3 && self.hourlo & 4 == 0 {
                if self.hourlo <= 8 || self.hourlo >= 12 {
                    self.hourlo = (self.hourlo + 1) & 15;
                } else {
                    self.hourlo = not_odd(self.hourlo);
                    self.hourhi = (self.hourhi + 1) & 3;
                }
            } else {
                self.hourlo = not_odd(self.hourlo);
                self.hourhi = 0;
                self.tick_day();
            }
        } else if self.hourhi == 0 {
            if self.hourlo <= 8 || self.hourlo == 12 {
                self.hourlo = (self.hourlo + 1) & 15;
            } else {
                self.hourlo = not_odd(self.hourlo);
                self.hourhi ^= 1;
            }
        } else {
            if self.hourlo & 1 != 0 {
                self.meridian ^= 1;
            }
            if self.hourlo < 2 || self.hourlo == 4 || self.hourlo == 5 || self.hourlo == 8 || self.hourlo == 12 {
                self.hourlo = (self.hourlo + 1) & 15;
            } else {
                self.hourlo = not_odd(self.hourlo);
                self.hourhi ^= 1;
            }
            if self.meridian == 0 && self.hourlo & 1 == 0 {
                self.tick_day();
            }
        }
    }

    pub fn tick_day(&mut self) {
        if self.calendar == 0 {
            return;
        }
        self.weekday = (self.weekday + 1 + (self.weekday == 6) as u8) & 7;

        // January - December = 0x01 - 0x09; 0x10 - 0x12
        const DAYSINMONTH: [u32; 32] = [
            30, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31, 30, 31, 30,
            31, 30, 31, 30, 31, 30, 31, 30, 31, 30, 31, 30, 31, 30, 31, 30,
        ];

        let mut days = DAYSINMONTH[((self.monthhi as usize) << 4 | self.monthlo as usize) & 31];
        if days == 28 {
            if self.yearhi & 1 == 0 && (self.yearlo.wrapping_sub(0) & 3) == 0 {
                days += 1;
            }
            if self.yearhi & 1 == 1 && (self.yearlo.wrapping_sub(2) & 3) == 0 {
                days += 1;
            }
        }

        if days == 28 && (self.dayhi == 3 || (self.dayhi == 2 && self.daylo >= 8)) {
            self.daylo = 1;
            self.dayhi = 0;
            return self.tick_month();
        }

        if days == 29 && (self.dayhi == 3 || (self.dayhi == 2 && (self.daylo > 8 && self.daylo != 12))) {
            self.daylo = 1;
            self.dayhi = 0;
            return self.tick_month();
        }

        if days == 30 && (self.dayhi == 3 || (self.dayhi == 2 && (self.daylo == 10 || self.daylo == 14))) {
            self.daylo = 1;
            self.dayhi = 0;
            return self.tick_month();
        }

        if days == 31 && (self.dayhi == 3 && (self.daylo & 3) != 0) {
            self.daylo = 1;
            self.dayhi = 0;
            return self.tick_month();
        }

        if self.daylo <= 8 || self.daylo == 12 {
            self.daylo = (self.daylo + 1) & 15;
        } else {
            self.daylo = ((self.daylo & 1) == 0) as u8;
            self.dayhi = (self.dayhi + 1) & 3;
        }
    }

    pub fn tick_month(&mut self) {
        if self.monthhi == 0 || self.monthlo & 2 == 0 {
            if self.monthlo <= 8 || self.monthlo == 12 {
                self.monthlo = (self.monthlo + 1) & 15;
            } else {
                self.monthlo = ((self.monthlo & 1) == 0) as u8;
                self.monthhi ^= 1;
            }
        } else {
            self.monthlo = ((self.monthlo & 1) == 0) as u8;
            self.monthhi = 0;
            self.tick_year();
        }
    }

    pub fn tick_year(&mut self) {
        if self.yearlo <= 8 || self.yearlo == 12 {
            self.yearlo = (self.yearlo + 1) & 15;
        } else {
            self.yearlo = ((self.yearlo & 1) == 0) as u8;
            if self.yearhi <= 8 || self.yearhi == 12 {
                self.yearhi = (self.yearhi + 1) & 15;
            } else {
                self.yearhi = ((self.yearhi & 1) == 0) as u8;
            }
        }
    }
}

impl EpsonRtc {
    /// bsnes `EpsonRTC::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.constant(Self::FREQUENCY as u64, 4);
        s.u64(&mut self.clock);

        s.u32(&mut self.clocks); //uint21
        s.u32(&mut self.seconds);

        s.u8(&mut self.chipselect);
        let mut state = self.state as u32;
        s.u32(&mut state); //(uint&)state
        self.state = match state & 3 {
            0 => State::Mode,
            1 => State::Seek,
            2 => State::Read,
            _ => State::Write,
        };
        s.u8(&mut self.mdr);
        s.u8(&mut self.offset);
        s.u32(&mut self.wait);
        s.u8(&mut self.ready);
        s.u8(&mut self.holdtick);

        for v in [
            &mut self.secondlo, &mut self.secondhi, &mut self.batteryfailure,
            &mut self.minutelo, &mut self.minutehi, &mut self.resync,
            &mut self.hourlo, &mut self.hourhi, &mut self.meridian,
            &mut self.daylo, &mut self.dayhi, &mut self.dayram,
            &mut self.monthlo, &mut self.monthhi, &mut self.monthram,
            &mut self.yearlo, &mut self.yearhi,
            &mut self.weekday,
            &mut self.hold, &mut self.calendar, &mut self.irqflag, &mut self.roundseconds,
            &mut self.irqmask, &mut self.irqduty, &mut self.irqperiod,
            &mut self.pause, &mut self.stop, &mut self.atime, &mut self.test,
        ] {
            s.u8(v);
        }
    }
}
