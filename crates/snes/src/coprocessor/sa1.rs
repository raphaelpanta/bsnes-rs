//! SA-1 glue: bsnes `Cartridge::loadSA1` / `saveSA1` and bus handlers.

use super::CpuLink;
use crate::bml::Node;
use crate::cartridge::Cartridge;
use crate::handler::Handler;
use crate::platform::Platform;
use crate::system::System;

pub(crate) struct Host<'a> {
    pub link: CpuLink<'a>,
}

impl ::sa1::Sa1Host for Host<'_> {
    fn cpu_mar(&self) -> u32 {
        self.link.cpu.r.mar
    }
    fn cpu_refresh(&self) -> bool {
        self.link.cpu.refresh()
    }
    fn set_cpu_irq(&mut self, line: bool) {
        self.link.set_irq(line);
    }
}

//processor(architecture=W65C816S)
pub(super) fn load(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node) -> Result<(), String> {
    cart.has.sa1 = true;
    let mut sa1 = Box::new(::sa1::Sa1::new());

    for map in node.find("map") {
        cart.add_map(map, Handler::Sa1Io, None);
    }

    if let Some(mcu) = node.get("mcu") {
        for map in mcu.find("map") {
            cart.add_map(map, Handler::Sa1Rom, None);
        }
        if let Some(memory) = mcu.get("memory(type=ROM,content=Program)") {
            sa1.rom = cart.load_memory(platform, Some(memory), true)?;
        }
        if let Some(slot) = mcu.get("slot(type=BSMemory)") {
            super::misc::load_bs_memory_slot(cart, platform, slot, None);
        }
    }

    if let Some(memory) = node.get("memory(type=RAM,content=Save)") {
        sa1.bwram = cart.load_memory(platform, Some(memory), false)?;
        for map in memory.find("map") {
            cart.add_map(map, Handler::Sa1Bwram, None);
        }
    }

    if let Some(memory) = node.get("memory(type=RAM,content=Internal)") {
        sa1.iram = cart.load_memory(platform, Some(memory), false)?;
        for map in memory.find("map") {
            cart.add_map(map, Handler::Sa1Iram, None);
        }
    }

    cart.chips.sa1 = Some(sa1);
    Ok(())
}

pub(super) fn save(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node) {
    if let Some(memory) = node.get("memory(type=RAM,content=Save)") {
        if let Some(s) = cart.chips.sa1.as_ref() {
            let data = s.bwram.clone();
            cart.save_memory(platform, &data, Some(memory));
        }
    }
}

impl System {
    pub(super) fn sa1_read(&mut self, handler: Handler, target: u32, data: u8) -> u8 {
        if self.strict.active && handler != Handler::Sa1Rom {
            //the handlers' cpu.synchronizeCoprocessors(), under the synchronizing scheduler
            self.synchronize_coprocessors();
        }
        let Some(s) = self.cart.chips.sa1.as_deref_mut() else { return data };
        let mut host = Host { link: CpuLink { cpu: &mut self.cpu } };
        match handler {
            Handler::Sa1Io => s.read_io_cpu(&mut host, target, data),
            Handler::Sa1Rom => s.rom_read_cpu(&mut host, target, data),
            Handler::Sa1Bwram => s.bwram_read_cpu(&mut host, target, data),
            Handler::Sa1Iram => s.iram_read_cpu(&mut host, target, data),
            _ => data,
        }
    }

    pub(super) fn sa1_write(&mut self, handler: Handler, target: u32, data: u8) {
        if self.strict.active && handler != Handler::Sa1Rom {
            self.synchronize_coprocessors();
        }
        let Some(s) = self.cart.chips.sa1.as_deref_mut() else { return };
        let mut host = Host { link: CpuLink { cpu: &mut self.cpu } };
        match handler {
            Handler::Sa1Io => s.write_io_cpu(&mut host, target, data),
            Handler::Sa1Rom => s.rom_write_cpu(&mut host, target, data),
            Handler::Sa1Bwram => s.bwram_write_cpu(&mut host, target, data),
            Handler::Sa1Iram => s.iram_write_cpu(&mut host, target, data),
            _ => {}
        }
    }
}
