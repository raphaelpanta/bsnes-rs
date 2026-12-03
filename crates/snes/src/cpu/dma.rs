//! Port of bsnes `sfc/cpu/dma.cpp`.

use crate::system::System;

#[inline(always)]
fn valid_a(address: u32) -> bool {
    //A-bus cannot access the B-bus or CPU I/O registers
    if (address & 0x40ff00) == 0x2100 {
        return false; //00-3f,80-bf:2100-21ff
    }
    if (address & 0x40fe00) == 0x4000 {
        return false; //00-3f,80-bf:4000-41ff
    }
    if (address & 0x40ffe0) == 0x4200 {
        return false; //00-3f,80-bf:4200-421f
    }
    if (address & 0x40ff80) == 0x4300 {
        return false; //00-3f,80-bf:4300-437f
    }
    true
}

impl System {
    pub(crate) fn dma_enable(&self) -> bool {
        self.cpu.channels.iter().any(|c| c.dma_enable)
    }

    pub(crate) fn hdma_enable(&self) -> bool {
        self.cpu.channels.iter().any(|c| c.hdma_enable)
    }

    pub(crate) fn hdma_active(&self) -> bool {
        self.cpu.channels.iter().any(|c| c.hdma_enable && !c.hdma_completed)
    }

    pub(crate) fn dma_run(&mut self) {
        self.cpu.counter.dma += 8;
        self.step(8, false);
        self.dma_edge();
        for n in 0..8 {
            self.channel_dma_run(n);
        }
        self.cpu.status.irq_lock = true;
    }

    pub(crate) fn hdma_reset(&mut self) {
        for ch in self.cpu.channels.iter_mut() {
            ch.hdma_completed = false;
            ch.hdma_do_transfer = false;
        }
    }

    pub(crate) fn hdma_setup(&mut self) {
        self.cpu.counter.dma += 8;
        self.step(8, false);
        for n in 0..8 {
            self.channel_hdma_setup(n);
        }
        self.cpu.status.irq_lock = true;
    }

    pub(crate) fn hdma_run(&mut self) {
        self.cpu.counter.dma += 8;
        self.step(8, false);
        for n in 0..8 {
            self.channel_hdma_transfer(n);
        }
        for n in 0..8 {
            self.channel_hdma_advance(n);
        }
        self.cpu.status.irq_lock = true;
    }

    // ---- Channel ----

    #[inline(always)]
    fn channel_step(&mut self, clocks: u32, synchronize: bool) {
        self.cpu.counter.dma += clocks;
        self.step(clocks, synchronize);
    }

    fn channel_read_a(&mut self, address: u32) -> u8 {
        self.channel_step(4, true);
        let mdr = self.cpu.r.mdr;
        self.cpu.r.mdr = if valid_a(address) { self.bus_read(address, mdr) } else { 0x00 };
        self.channel_step(4, true);
        self.cpu.r.mdr
    }

    fn channel_read_b(&mut self, address: u8, valid: bool) -> u8 {
        self.channel_step(4, true);
        let mdr = self.cpu.r.mdr;
        self.cpu.r.mdr = if valid { self.bus_read(0x2100 | address as u32, mdr) } else { 0x00 };
        self.channel_step(4, true);
        self.cpu.r.mdr
    }

    fn channel_write_a(&mut self, address: u32, data: u8) {
        if valid_a(address) {
            self.bus_write(address, data);
        }
    }

    fn channel_write_b(&mut self, address: u8, data: u8, valid: bool) {
        if valid {
            self.bus_write(0x2100 | address as u32, data);
        }
    }

    fn channel_transfer(&mut self, n: usize, address_a: u32, index: u8) {
        let ch = &self.cpu.channels[n];
        let mut address_b = ch.target_address;
        match ch.transfer_mode {
            1 | 5 => address_b = address_b.wrapping_add(index & 1),
            3 | 7 => address_b = address_b.wrapping_add(index >> 1 & 1),
            4 => address_b = address_b.wrapping_add(index),
            _ => {}
        }
        let direction = ch.direction;

        //transfers from WRAM to WRAM are invalid
        let valid = address_b != 0x80 || ((address_a & 0xfe0000) != 0x7e0000 && (address_a & 0x40e000) != 0x0000);

        self.cpu.r.mar = address_a;
        if !direction {
            let data = self.channel_read_a(address_a);
            self.channel_write_b(address_b, data, valid);
        } else {
            let data = self.channel_read_b(address_b, valid);
            self.channel_write_a(address_a, data);
        }
    }

    fn channel_dma_run(&mut self, n: usize) {
        if !self.cpu.channels[n].dma_enable {
            return;
        }

        self.channel_step(8, false);
        self.dma_edge();

        let mut index: u8 = 0;
        loop {
            let ch = &self.cpu.channels[n];
            let addr = (ch.source_bank as u32) << 16 | ch.source_address as u32;
            self.channel_transfer(n, addr, index & 3);
            index = index.wrapping_add(1);
            let ch = &mut self.cpu.channels[n];
            if !ch.fixed_transfer {
                if !ch.reverse_transfer {
                    ch.source_address = ch.source_address.wrapping_add(1);
                } else {
                    ch.source_address = ch.source_address.wrapping_sub(1);
                }
            }
            self.dma_edge();
            let ch = &mut self.cpu.channels[n];
            if !ch.dma_enable {
                break;
            }
            ch.transfer_size = ch.transfer_size.wrapping_sub(1);
            if ch.transfer_size == 0 {
                break;
            }
        }

        self.cpu.channels[n].dma_enable = false;
    }

    fn channel_hdma_finished(&self, n: usize) -> bool {
        for c in &self.cpu.channels[n + 1..] {
            if c.hdma_enable && !c.hdma_completed {
                return false;
            }
        }
        true
    }

    fn channel_hdma_setup(&mut self, n: usize) {
        let ch = &mut self.cpu.channels[n];
        ch.hdma_do_transfer = true; //note: needs hardware verification
        if !ch.hdma_enable {
            return;
        }

        ch.dma_enable = false; //HDMA will stop active DMA mid-transfer
        ch.hdma_address = ch.source_address;
        ch.line_counter = 0;
        self.channel_hdma_reload(n);
    }

    fn channel_hdma_reload(&mut self, n: usize) {
        let ch = &self.cpu.channels[n];
        let a = (ch.source_bank as u32) << 16 | ch.hdma_address as u32;
        self.cpu.r.mar = a;
        let mut data = self.channel_read_a(a);

        if self.cpu.channels[n].line_counter & 0x7f == 0 {
            let ch = &mut self.cpu.channels[n];
            ch.line_counter = data;
            ch.hdma_address = ch.hdma_address.wrapping_add(1);

            ch.hdma_completed = ch.line_counter == 0;
            ch.hdma_do_transfer = !ch.hdma_completed;

            if ch.indirect {
                let a = (ch.source_bank as u32) << 16 | ch.hdma_address as u32;
                ch.hdma_address = ch.hdma_address.wrapping_add(1);
                self.cpu.r.mar = a;
                data = self.channel_read_a(a);
                let ch = &mut self.cpu.channels[n];
                ch.transfer_size = (data as u16) << 8; //todo: should 0x00 be indirectAddress >> 8 ?
                let completed = ch.hdma_completed;
                if completed && self.channel_hdma_finished(n) {
                    return;
                }

                let ch = &mut self.cpu.channels[n];
                let a = (ch.source_bank as u32) << 16 | ch.hdma_address as u32;
                ch.hdma_address = ch.hdma_address.wrapping_add(1);
                self.cpu.r.mar = a;
                data = self.channel_read_a(a);
                let ch = &mut self.cpu.channels[n];
                ch.transfer_size = (data as u16) << 8 | ch.transfer_size >> 8;
            }
        }
    }

    fn channel_hdma_transfer(&mut self, n: usize) {
        let ch = &mut self.cpu.channels[n];
        if !(ch.hdma_enable && !ch.hdma_completed) {
            return;
        }
        ch.dma_enable = false; //HDMA will stop active DMA mid-transfer
        if !ch.hdma_do_transfer {
            return;
        }

        const LENGTHS: [u8; 8] = [1, 2, 2, 4, 4, 4, 2, 4];
        let len = LENGTHS[ch.transfer_mode as usize];
        for index in 0..len {
            let ch = &mut self.cpu.channels[n];
            let address = if !ch.indirect {
                let a = (ch.source_bank as u32) << 16 | ch.hdma_address as u32;
                ch.hdma_address = ch.hdma_address.wrapping_add(1);
                a
            } else {
                let a = (ch.indirect_bank as u32) << 16 | ch.transfer_size as u32;
                ch.transfer_size = ch.transfer_size.wrapping_add(1);
                a
            };
            self.channel_transfer(n, address, index);
        }
    }

    fn channel_hdma_advance(&mut self, n: usize) {
        let ch = &mut self.cpu.channels[n];
        if !(ch.hdma_enable && !ch.hdma_completed) {
            return;
        }
        ch.line_counter = ch.line_counter.wrapping_sub(1);
        ch.hdma_do_transfer = ch.line_counter & 0x80 != 0;
        self.channel_hdma_reload(n);
    }
}
