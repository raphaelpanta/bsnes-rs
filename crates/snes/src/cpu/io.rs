//! Port of bsnes `sfc/cpu/io.cpp`.

use crate::system::System;

impl System {
    pub(crate) fn cpu_read_apu(&mut self, addr: u32) -> u8 {
        self.synchronize_smp();
        self.smp.port_read((addr & 3) as u8)
    }

    pub(crate) fn cpu_write_apu(&mut self, addr: u32, data: u8) {
        self.synchronize_smp();
        self.smp.port_write((addr & 3) as u8, data)
    }

    pub(crate) fn cpu_read_io(&mut self, addr: u32, mut data: u8) -> u8 {
        match addr & 0xffff {
            0x2180 => {
                //WMDATA
                let a = 0x7e0000 | self.cpu.io.wram_address;
                self.cpu.io.wram_address = (self.cpu.io.wram_address + 1) & 0x1ffff;
                self.bus_read(a, data)
            }
            //todo: it is not known what happens when reading from this register during auto-joypad polling
            0x4016 => {
                //JOYSER0
                data &= 0xfc;
                data |= self.controller_data(0);
                data
            }
            //todo: it is not known what happens when reading from this register during auto-joypad polling
            0x4017 => {
                //JOYSER1
                data &= 0xe0;
                data |= 0x1c; //pins are connected to GND
                data |= self.controller_data(1);
                data
            }
            0x4210 => {
                //RDNMI
                data &= 0x70;
                data |= (self.rdnmi() as u8) << 7;
                data |= (self.cpu.version & 15) as u8;
                data
            }
            0x4211 => {
                //TIMEUP
                data &= 0x7f;
                data |= (self.timeup() as u8) << 7;
                data
            }
            0x4212 => {
                //HVBJOY
                data &= 0x3e;
                data |= (self.cpu.io.auto_joypad_poll && self.cpu.status.auto_joypad_counter < 33) as u8;
                let h = self.cpu.hcounter();
                data |= ((h <= 2 || h >= 1096) as u8) << 6; //hblank
                data |= ((self.cpu.vcounter() >= self.ppu.vdisp()) as u8) << 7; //vblank
                data
            }
            0x4213 => self.cpu.io.pio, //RDIO
            0x4214 => self.cpu.io.rddiv as u8,        //RDDIVL
            0x4215 => (self.cpu.io.rddiv >> 8) as u8, //RDDIVH
            0x4216 => self.cpu.io.rdmpy as u8,        //RDMPYL
            0x4217 => (self.cpu.io.rdmpy >> 8) as u8, //RDMPYH
            //todo: it is not known what happens when reading from these registers during auto-joypad polling
            0x4218 => self.cpu.io.joy1 as u8,
            0x4219 => (self.cpu.io.joy1 >> 8) as u8,
            0x421a => self.cpu.io.joy2 as u8,
            0x421b => (self.cpu.io.joy2 >> 8) as u8,
            0x421c => self.cpu.io.joy3 as u8,
            0x421d => (self.cpu.io.joy3 >> 8) as u8,
            0x421e => self.cpu.io.joy4 as u8,
            0x421f => (self.cpu.io.joy4 >> 8) as u8,
            _ => data,
        }
    }

    pub(crate) fn cpu_read_dma(&mut self, addr: u32, data: u8) -> u8 {
        self.cpu.read_dma(addr, data)
    }

    pub(crate) fn cpu_write_dma(&mut self, addr: u32, data: u8) {
        self.cpu.write_dma(addr, data)
    }
}

impl System {
    pub(crate) fn cpu_write_io(&mut self, addr: u32, data: u8) {
        match addr & 0xffff {
            0x2180 => {
                //WMDATA
                let a = 0x7e0000 | self.cpu.io.wram_address;
                self.cpu.io.wram_address = (self.cpu.io.wram_address + 1) & 0x1ffff;
                self.bus_write(a, data);
            }
            0x2181 => self.cpu.io.wram_address = (self.cpu.io.wram_address & 0x1ff00) | data as u32,
            0x2182 => self.cpu.io.wram_address = (self.cpu.io.wram_address & 0x100ff) | (data as u32) << 8,
            0x2183 => self.cpu.io.wram_address = (self.cpu.io.wram_address & 0x0ffff) | ((data & 1) as u32) << 16,
            //todo: it is not known what happens when writing to this register during auto-joypad polling
            0x4016 => {
                //JOYSER0
                //bit 0 is shared between JOYSER0 and JOYSER1:
                //strobing $4016.d0 affects both controller port latches.
                //$4017 bit 0 writes are ignored.
                self.cpu.status.cpu_latch = data & 1 != 0;
                let l = self.cpu.status.auto_joypad_latch | self.cpu.status.cpu_latch;
                self.controller_latch(l);
            }
            0x4200 => {
                //NMITIMEN
                self.cpu.io.auto_joypad_poll = data & 1 != 0;
                if self.cpu.status.auto_joypad_counter == 0 {
                    // allow controller latches during this time
                    self.cpu.status.auto_joypad_latch = self.cpu.io.auto_joypad_poll;
                    let l = self.cpu.status.auto_joypad_latch | self.cpu.status.cpu_latch;
                    self.controller_latch(l);
                } else if !self.cpu.io.auto_joypad_poll && self.cpu.status.auto_joypad_counter >= 2 {
                    self.cpu.status.auto_joypad_counter = 33;
                }
                self.nmitimen_update(data);
            }
            0x4201 => {
                //WRIO
                if (self.cpu.io.pio & 0x80) != 0 && (data & 0x80) == 0 {
                    let view = self.cpu.view();
                    self.ppu.latch_counters(&view);
                }
                self.cpu.io.pio = data;
            }
            0x4202 => self.cpu.io.wrmpya = data, //WRMPYA
            0x4203 => {
                //WRMPYB
                self.cpu.io.rdmpy = 0;
                if self.cpu.alu.mpyctr != 0 || self.cpu.alu.divctr != 0 {
                    return;
                }
                self.cpu.io.wrmpyb = data;
                self.cpu.io.rddiv = (self.cpu.io.wrmpyb as u16) << 8 | self.cpu.io.wrmpya as u16;
                if !self.config.cpu_fast_math {
                    self.cpu.alu.mpyctr = 8; //perform multiplication over the next eight cycles
                    self.cpu.alu.shift = self.cpu.io.wrmpyb as u32;
                } else {
                    self.cpu.io.rdmpy = self.cpu.io.wrmpya as u16 * self.cpu.io.wrmpyb as u16;
                }
            }
            0x4204 => self.cpu.io.wrdiva = (self.cpu.io.wrdiva & 0xff00) | data as u16, //WRDIVL
            0x4205 => self.cpu.io.wrdiva = (self.cpu.io.wrdiva & 0x00ff) | (data as u16) << 8, //WRDIVH
            0x4206 => {
                //WRDIVB
                self.cpu.io.rdmpy = self.cpu.io.wrdiva;
                if self.cpu.alu.mpyctr != 0 || self.cpu.alu.divctr != 0 {
                    return;
                }
                self.cpu.io.wrdivb = data;
                if !self.config.cpu_fast_math {
                    self.cpu.alu.divctr = 16; //perform division over the next sixteen cycles
                    self.cpu.alu.shift = (self.cpu.io.wrdivb as u32) << 16;
                } else if self.cpu.io.wrdivb != 0 {
                    self.cpu.io.rddiv = self.cpu.io.wrdiva / self.cpu.io.wrdivb as u16;
                    self.cpu.io.rdmpy = self.cpu.io.wrdiva % self.cpu.io.wrdivb as u16;
                } else {
                    self.cpu.io.rddiv = 0xffff;
                    self.cpu.io.rdmpy = self.cpu.io.wrdiva;
                }
            }
            0x4207 => {
                //HTIMEL
                let io = &mut self.cpu.io;
                io.htime = ((io.htime >> 2).wrapping_sub(1)) & 0xfff;
                io.htime = (io.htime & 0x100) | data as u32;
                io.htime = ((io.htime + 1) << 2) & 0xfff;
                self.irq_poll(); //unverified
            }
            0x4208 => {
                //HTIMEH
                let io = &mut self.cpu.io;
                io.htime = ((io.htime >> 2).wrapping_sub(1)) & 0xfff;
                io.htime = (io.htime & 0x0ff) | ((data & 1) as u32) << 8;
                io.htime = ((io.htime + 1) << 2) & 0xfff;
                self.irq_poll(); //unverified
            }
            0x4209 => {
                //VTIMEL
                self.cpu.io.vtime = (self.cpu.io.vtime & 0x100) | data as u32;
                self.irq_poll(); //unverified
            }
            0x420a => {
                //VTIMEH
                self.cpu.io.vtime = (self.cpu.io.vtime & 0x0ff) | ((data & 1) as u32) << 8;
                self.irq_poll(); //unverified
            }
            0x420b => {
                //DMAEN
                for n in 0..8 {
                    self.cpu.channels[n].dma_enable = data & (1 << n) != 0;
                }
                if data != 0 {
                    self.cpu.status.dma_pending = true;
                }
            }
            0x420c => {
                //HDMAEN
                for n in 0..8 {
                    self.cpu.channels[n].hdma_enable = data & (1 << n) != 0;
                }
            }
            0x420d => self.cpu.io.fast_rom = data & 1 != 0, //MEMSEL
            _ => {}
        }
    }
}

impl crate::cpu::Cpu {
    /// CPU::readDMA ($43x0-$43xf)
    pub fn read_dma(&self, addr: u32, data: u8) -> u8 {
        let ch = &self.channels[(addr >> 4 & 7) as usize];
        match addr & 0xff8f {
            0x4300 => {
                //DMAPx
                ch.transfer_mode
                    | (ch.fixed_transfer as u8) << 3
                    | (ch.reverse_transfer as u8) << 4
                    | (ch.unused as u8) << 5
                    | (ch.indirect as u8) << 6
                    | (ch.direction as u8) << 7
            }
            0x4301 => ch.target_address,              //BBADx
            0x4302 => ch.source_address as u8,        //A1TxL
            0x4303 => (ch.source_address >> 8) as u8, //A1TxH
            0x4304 => ch.source_bank,                 //A1Bx
            0x4305 => ch.transfer_size as u8,         //DASxL
            0x4306 => (ch.transfer_size >> 8) as u8,  //DASxH
            0x4307 => ch.indirect_bank,               //DASBx
            0x4308 => ch.hdma_address as u8,          //A2AxL
            0x4309 => (ch.hdma_address >> 8) as u8,   //A2AxH
            0x430a => ch.line_counter,                //NTRLx
            0x430b | 0x430f => ch.unknown,            //???x
            _ => data,
        }
    }

    /// CPU::writeDMA ($43x0-$43xf)
    pub fn write_dma(&mut self, addr: u32, data: u8) {
        let ch = &mut self.channels[(addr >> 4 & 7) as usize];
        match addr & 0xff8f {
            0x4300 => {
                //DMAPx
                ch.transfer_mode = data & 7;
                ch.fixed_transfer = data >> 3 & 1 != 0;
                ch.reverse_transfer = data >> 4 & 1 != 0;
                ch.unused = data >> 5 & 1 != 0;
                ch.indirect = data >> 6 & 1 != 0;
                ch.direction = data >> 7 & 1 != 0;
            }
            0x4301 => ch.target_address = data,
            0x4302 => ch.source_address = (ch.source_address & 0xff00) | data as u16,
            0x4303 => ch.source_address = (ch.source_address & 0x00ff) | (data as u16) << 8,
            0x4304 => ch.source_bank = data,
            0x4305 => ch.transfer_size = (ch.transfer_size & 0xff00) | data as u16,
            0x4306 => ch.transfer_size = (ch.transfer_size & 0x00ff) | (data as u16) << 8,
            0x4307 => ch.indirect_bank = data,
            0x4308 => ch.hdma_address = (ch.hdma_address & 0xff00) | data as u16,
            0x4309 => ch.hdma_address = (ch.hdma_address & 0x00ff) | (data as u16) << 8,
            0x430a => ch.line_counter = data,
            0x430b | 0x430f => ch.unknown = data,
            _ => {}
        }
    }
}
