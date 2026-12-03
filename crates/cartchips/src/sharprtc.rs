//! Sharp S-RTC (port of bsnes sfc/coprocessor/sharprtc). A Thread at 1 Hz.

use crate::{localtime, Host};

#[derive(savestate::Serializable, Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    Command,
    Read,
    Write,
}

#[derive(savestate::Serializable, Clone, Debug)]
pub struct SharpRtc {
    pub clock: i64,
    #[savestate(skip)]
    cpu_frequency: u32,

    pub state: State,
    pub index: i32,

    pub second: u32,
    pub minute: u32,
    pub hour: u32,
    pub day: u32,
    pub month: u32,
    pub year: u32,
    pub weekday: u32,
}

const DAYS_IN_MONTH: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

impl Default for SharpRtc {
    fn default() -> Self {
        Self::new()
    }
}

impl SharpRtc {
    pub const FREQUENCY: u32 = 1;

    pub fn new() -> Self {
        let mut s = Self {
            clock: 0,
            cpu_frequency: 21_477_272,
            state: State::Read,
            index: -1,
            second: 0,
            minute: 0,
            hour: 0,
            day: 0,
            month: 0,
            year: 0,
            weekday: 0,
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
        self.tick_second();
        self.step(1);
    }

    /// Called at cartridge load (before `load()`).
    pub fn initialize(&mut self) {
        self.second = 0;
        self.minute = 0;
        self.hour = 0;
        self.day = 0;
        self.month = 0;
        self.year = 0;
        self.weekday = 0;
    }

    pub fn power(&mut self, cpu_frequency: u32) {
        self.cpu_frequency = cpu_frequency;
        self.clock = 0;
        self.state = State::Read;
        self.index = -1;
    }

    /// `SharpRTC::synchronize(timestamp)`: sets the clock to `localtime(timestamp)`.
    pub fn synchronize<H: Host + ?Sized>(&mut self, host: &H, timestamp: i64) {
        let t = localtime(timestamp, host.utc_offset());
        self.second = t.sec.min(59);
        self.minute = t.min;
        self.hour = t.hour;
        self.day = t.mday;
        self.month = 1 + t.mon;
        self.year = (900 + t.year) as u32;
        self.weekday = t.wday;
    }

    /// `SharpRTC::read` (addr & 1)
    pub fn read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) -> u8 {
        let addr = addr & 1;
        if addr == 0 {
            if self.state != State::Read {
                return 0;
            }
            if self.index < 0 {
                self.index += 1;
                return 15;
            } else if self.index > 12 {
                self.index = -1;
                return 15;
            } else {
                let i = self.index;
                self.index += 1;
                return self.rtc_read(i as u32) as u8;
            }
        }
        data
    }

    /// `SharpRTC::write`
    pub fn write<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) {
        let addr = addr & 1;
        let data = data & 15;

        if addr == 1 {
            if data == 0x0d {
                self.state = State::Read;
                self.index = -1;
                return;
            }
            if data == 0x0e {
                self.state = State::Command;
                return;
            }
            if data == 0x0f {
                return;
            }

            if self.state == State::Command {
                if data == 0 {
                    self.state = State::Write;
                    self.index = 0;
                } else if data == 4 {
                    self.state = State::Ready;
                    self.index = -1;
                    self.initialize();
                } else {
                    self.state = State::Ready;
                }
                return;
            }

            if self.state == State::Write {
                if self.index >= 0 && self.index < 12 {
                    let i = self.index;
                    self.index += 1;
                    self.rtc_write(i as u32, data as u32);
                    if self.index == 12 {
                        self.weekday = Self::calculate_weekday(1000 + self.year, self.month, self.day);
                    }
                }
            }
        }
    }

    // ----------------------------------------------------------- memory.cpp

    pub fn rtc_read(&self, addr: u32) -> u32 {
        (match addr & 15 {
            0 => self.second % 10,
            1 => self.second / 10,
            2 => self.minute % 10,
            3 => self.minute / 10,
            4 => self.hour % 10,
            5 => self.hour / 10,
            6 => self.day % 10,
            7 => self.day / 10,
            8 => self.month,
            9 => self.year % 10,
            10 => self.year / 10 % 10,
            11 => self.year / 100,
            12 => self.weekday,
            _ => 0,
        }) & 15
    }

    pub fn rtc_write(&mut self, addr: u32, data: u32) {
        let data = data & 15;
        match addr & 15 {
            0 => self.second = self.second / 10 * 10 + data,
            1 => self.second = data * 10 + self.second % 10,
            2 => self.minute = self.minute / 10 * 10 + data,
            3 => self.minute = data * 10 + self.minute % 10,
            4 => self.hour = self.hour / 10 * 10 + data,
            5 => self.hour = data * 10 + self.hour % 10,
            6 => self.day = self.day / 10 * 10 + data,
            7 => self.day = data * 10 + self.day % 10,
            8 => self.month = data,
            9 => self.year = self.year / 10 * 10 + data,
            10 => self.year = self.year / 100 * 100 + data * 10 + self.year % 10,
            11 => self.year = data * 100 + self.year % 100,
            12 => self.weekday = data,
            _ => {}
        }
    }

    /// `SharpRTC::load(data)`; `now` = current unix time (`time(0)`).
    pub fn load(&mut self, data: &[u8; 16], now: i64) {
        for byte in 0..8u32 {
            self.rtc_write(byte * 2, data[byte as usize] as u32);
            self.rtc_write(byte * 2 + 1, (data[byte as usize] >> 4) as u32);
        }

        let mut timestamp: u64 = 0;
        for byte in 0..8 {
            timestamp |= (data[8 + byte] as u64) << (byte * 8);
        }

        // bsnes: uint64 diff = time(0) - timestamp (a future timestamp would loop ~forever; clamp)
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

    /// `SharpRTC::save()`; `now` = current unix time.
    pub fn save(&self, now: i64) -> [u8; 16] {
        let mut data = [0u8; 16];
        for byte in 0..8u32 {
            data[byte as usize] = (self.rtc_read(byte * 2) | self.rtc_read(byte * 2 + 1) << 4) as u8;
        }
        let mut timestamp = now as u64;
        for byte in 0..8 {
            data[8 + byte] = timestamp as u8;
            timestamp >>= 8;
        }
        data
    }

    // ------------------------------------------------------------- time.cpp

    pub fn tick_second(&mut self) {
        self.second += 1;
        if self.second < 60 {
            return;
        }
        self.second = 0;
        self.tick_minute();
    }

    pub fn tick_minute(&mut self) {
        self.minute += 1;
        if self.minute < 60 {
            return;
        }
        self.minute = 0;
        self.tick_hour();
    }

    pub fn tick_hour(&mut self) {
        self.hour += 1;
        if self.hour < 24 {
            return;
        }
        self.hour = 0;
        self.tick_day();
    }

    pub fn tick_day(&mut self) {
        let mut days = DAYS_IN_MONTH[(self.month.wrapping_sub(1) % 12) as usize];

        if self.month == 2 {
            if self.year % 400 == 0 {
                days += 1;
            } else if self.year % 100 == 0 {
            } else if self.year % 4 == 0 {
                days += 1;
            }
        }

        let d = self.day;
        self.day += 1;
        if d < days {
            return;
        }
        self.day = 1;
        self.tick_month();
    }

    pub fn tick_month(&mut self) {
        let m = self.month;
        self.month += 1;
        if m < 12 {
            return;
        }
        self.month = 1;
        self.tick_year();
    }

    pub fn tick_year(&mut self) {
        self.year = (self.year + 1) & 0xfff;
    }

    /// 0 = Sunday ... 6 = Saturday
    pub fn calculate_weekday(year: u32, month: u32, day: u32) -> u32 {
        let mut y = 1000u32;
        let mut m = 1u32;
        let mut sum = 0u32;

        let year = year.max(1000);
        let month = month.clamp(1, 12);
        let day = day.clamp(1, 31);

        while y < year {
            let mut leapyear = false;
            if y % 4 == 0 {
                leapyear = true;
                if y % 100 == 0 && y % 400 != 0 {
                    leapyear = false;
                }
            }
            sum += 365 + leapyear as u32;
            y += 1;
        }

        while m < month {
            let days = DAYS_IN_MONTH[((m - 1) % 12) as usize];
            let mut leapyearmonth = false;
            if days == 28 && y % 4 == 0 {
                leapyearmonth = true;
                if y % 100 == 0 && y % 400 != 0 {
                    leapyearmonth = false;
                }
            }
            sum += days + leapyearmonth as u32;
            m += 1;
        }

        sum += day - 1;
        (sum + 3) % 7
    }
}

impl SharpRtc {
    /// bsnes `SharpRTC::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.constant(Self::FREQUENCY as u64, 4);
        s.u64(&mut self.clock);

        let mut state = self.state as u32;
        s.u32(&mut state); //(uint&)state
        self.state = match state & 3 {
            0 => State::Ready,
            1 => State::Command,
            2 => State::Read,
            _ => State::Write,
        };
        s.u32(&mut self.index);

        for v in [&mut self.second, &mut self.minute, &mut self.hour, &mut self.day, &mut self.month, &mut self.year, &mut self.weekday] {
            s.u32(v);
        }
    }
}
