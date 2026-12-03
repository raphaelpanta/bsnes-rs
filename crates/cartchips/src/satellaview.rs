//! BS-X Satellaview base unit (expansion port), port of bsnes
//! sfc/expansion/satellaview. Map `00-3f,80-bf:2188-219f` to read/write.

use crate::{localtime, Host};

#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct Satellaview {
    r2188: u8,
    r2189: u8,
    r218a: u8,
    r218b: u8,
    r218c: u8,
    r218e: u8,
    r218f: u8,
    r2190: u8,
    r2191: u8,
    r2193: u8,
    r2194: u8,
    r2196: u8,
    r2197: u8,
    r2199: u8,

    rtc_counter: u8,
    rtc_hour: u8,
    rtc_minute: u8,
    rtc_second: u8,
}

impl Satellaview {
    pub fn new() -> Self {
        Self::default()
    }

    /// `Satellaview::read`
    pub fn read<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, data: u8) -> u8 {
        match addr & 0xffff {
            0x2188 => self.r2188,
            0x2189 => self.r2189,
            0x218a => self.r218a,
            0x218c => self.r218c,
            0x218e => self.r218e,
            0x218f => self.r218f,
            0x2190 => self.r2190,
            0x2192 => {
                let counter = self.rtc_counter;
                self.rtc_counter = self.rtc_counter.wrapping_add(1);
                if self.rtc_counter >= 18 {
                    self.rtc_counter = 0;
                }

                if counter == 0 {
                    let t = localtime(host.now(), host.utc_offset());
                    self.rtc_hour = t.hour as u8;
                    self.rtc_minute = t.min as u8;
                    self.rtc_second = t.sec as u8;
                }

                match counter {
                    5 | 6 => 0x01,
                    10 => self.rtc_second,
                    11 => self.rtc_minute,
                    12 => self.rtc_hour,
                    0..=17 => 0x00,
                    _ => data,
                }
            }
            0x2193 => self.r2193 & !0x0c,
            0x2194 => self.r2194,
            0x2196 => self.r2196,
            0x2197 => self.r2197,
            0x2199 => self.r2199,
            _ => data,
        }
    }

    /// `Satellaview::write`
    pub fn write<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) {
        match addr & 0xffff {
            0x2188 => self.r2188 = data,
            0x2189 => self.r2189 = data,
            0x218a => self.r218a = data,
            0x218b => self.r218b = data,
            0x218c => self.r218c = data,
            0x218e => self.r218e = data,
            0x218f => {
                self.r218e >>= 1;
                self.r218e = self.r218f.wrapping_sub(self.r218e);
                self.r218f >>= 1;
            }
            0x2191 => {
                self.r2191 = data;
                self.rtc_counter = 0;
            }
            0x2192 => self.r2190 = 0x80,
            0x2193 => self.r2193 = data,
            0x2194 => self.r2194 = data,
            0x2197 => self.r2197 = data,
            0x2199 => self.r2199 = data,
            _ => {}
        }
    }
}
