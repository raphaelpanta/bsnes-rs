//! 21fx expansion device (port of bsnes sfc/expansion/21fx; note bsnes itself
//! has it commented out of the build).
//!
//! bsnes talks to a host-side "link" loaded from `21fx.so`. Here the link side
//! is exposed as methods (`link_*`) the host can drive instead. Map
//! `00-3f,80-bf:2184-21ff` and `00:fffc-fffd` to [`S21fx::read`]/[`S21fx::write`];
//! on disconnect, remap 00:fffc-fffd to return [`S21fx::reset_vector`].
//! A Thread at 10 MHz whose `main()` (without a link program) only idles.

use crate::Host;
use std::collections::VecDeque;

#[derive(savestate::Serializable, Clone, Debug)]
pub struct S21fx {
    pub clock: i64,
    #[savestate(skip)]
    cpu_frequency: u32,

    booted: bool,
    /// Original reset vector (read from the bus at 00:fffc-fffd before mapping).
    pub reset_vector: u16,
    ram: [u8; 122],

    /// Whether a link program is attached (`link.open()`).
    #[savestate(skip)]
    pub connected: bool,
    snes_buffer: VecDeque<u8>, // SNES -> Link
    link_buffer: VecDeque<u8>, // Link -> SNES
}

impl S21fx {
    pub const FREQUENCY: u32 = 10_000_000;

    /// `reset_vector` = `bus.read(0xfffc) | bus.read(0xfffd) << 8` before mapping;
    /// `rom` = optional contents of `21fx.rom` (copied over the 122-byte RAM).
    pub fn new(cpu_frequency: u32, reset_vector: u16, rom: Option<&[u8]>) -> Self {
        let mut ram = [0xdbu8; 122]; // stp
        ram[0] = 0x6c; // jmp ($fffc)
        ram[1] = 0xfc;
        ram[2] = 0xff;
        if let Some(r) = rom {
            let n = r.len().min(ram.len());
            ram[..n].copy_from_slice(&r[..n]);
        }
        Self {
            clock: 0,
            cpu_frequency,
            booted: false,
            reset_vector,
            ram,
            connected: false,
            snes_buffer: VecDeque::new(),
            link_buffer: VecDeque::new(),
        }
    }

    pub fn frequency(&self) -> u32 {
        Self::FREQUENCY
    }

    fn step(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
    }

    /// bsnes `main()` without a link library: `while(true) step(10'000'000)`.
    pub fn run<H: Host + ?Sized>(&mut self, _host: &mut H) {
        while self.clock < 0 {
            self.step(10_000_000);
        }
    }

    /// `S21FX::read(addr, data)`
    pub fn read<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) -> u8 {
        let addr = addr & 0x40ffff;

        if addr == 0xfffc {
            return if self.booted { self.reset_vector as u8 } else { 0x84 };
        }
        if addr == 0xfffd {
            if self.booted {
                return (self.reset_vector >> 8) as u8;
            }
            self.booted = true;
            return 0x21;
        }

        if (0x2184..=0x21fd).contains(&addr) {
            return self.ram[(addr - 0x2184) as usize];
        }

        if addr == 0x21fe {
            if !self.connected {
                return 0;
            }
            return ((!self.link_buffer.is_empty()) as u8) << 7
                | ((self.snes_buffer.len() < 1024) as u8) << 6
                | (self.connected as u8) << 5;
        }

        if addr == 0x21ff {
            if let Some(b) = self.link_buffer.pop_front() {
                return b;
            }
        }

        data
    }

    /// `S21FX::write(addr, data)`
    pub fn write<H: Host + ?Sized>(&mut self, _host: &mut H, addr: u32, data: u8) {
        let addr = addr & 0x40ffff;
        if addr == 0x21ff && self.snes_buffer.len() < 1024 {
            self.snes_buffer.push_back(data);
        }
    }

    // ---- link side (bsnes passes these as callbacks to fx_init) ----
    // Each costs `step(1)` (or `step(10 * us)` for usleep) like bsnes.

    pub fn link_quit(&mut self) -> bool {
        self.step(1);
        false
    }

    pub fn link_usleep(&mut self, microseconds: u32) {
        self.step(10 * microseconds);
    }

    pub fn link_readable(&mut self) -> bool {
        self.step(1);
        !self.snes_buffer.is_empty()
    }

    pub fn link_writable(&mut self) -> bool {
        self.step(1);
        self.link_buffer.len() < 1024
    }

    /// SNES -> Link
    pub fn link_read(&mut self) -> u8 {
        self.step(1);
        self.snes_buffer.pop_front().unwrap_or(0)
    }

    /// Link -> SNES
    pub fn link_write(&mut self, data: u8) {
        self.step(1);
        if self.link_buffer.len() < 1024 {
            self.link_buffer.push_back(data);
        }
    }
}
