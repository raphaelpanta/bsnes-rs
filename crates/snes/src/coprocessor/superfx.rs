//! SuperFX glue: bsnes `Cartridge::loadSuperFX` / `saveSuperFX` and bus handlers.

use super::CpuLink;
use crate::bml::Node;
use crate::cartridge::Cartridge;
use crate::handler::Handler;
use crate::platform::Platform;
use crate::system::System;

pub(crate) struct Host<'a> {
    pub link: CpuLink<'a>,
}

impl ::superfx::SuperFxHost for Host<'_> {
    fn set_cpu_irq(&mut self, line: bool) {
        self.link.set_irq(line);
    }
}

//processor(architecture=GSU)
pub(super) fn load(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node, cpu_frequency: u32) -> Result<(), String> {
    cart.has.superfx = true;
    let mut fx = Box::new(::superfx::SuperFx::new());
    match cart.game.oscillator() {
        Some(f) => fx.set_frequency(f as u32), //GSU-1, GSU-2
        None => fx.set_frequency(cpu_frequency), //MARIO CHIP 1
    }

    for map in node.find("map") {
        cart.add_map(map, Handler::SuperFxIo, None);
    }
    if let Some(memory) = node.get("memory(type=ROM,content=Program)") {
        fx.rom = cart.load_memory(platform, Some(memory), true)?;
        let size = fx.rom.len();
        for map in memory.find("map") {
            cart.add_map(map, Handler::SuperFxRom, Some(size));
        }
    }
    if let Some(memory) = node.get("memory(type=RAM,content=Save)") {
        fx.ram = cart.load_memory(platform, Some(memory), false)?;
        let size = fx.ram.len();
        for map in memory.find("map") {
            cart.add_map(map, Handler::SuperFxRam, Some(size));
        }
    }
    cart.chips.superfx = Some(fx);
    Ok(())
}

pub(super) fn save(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node) {
    if let Some(memory) = node.get("memory(type=RAM,content=Save)") {
        if let Some(fx) = cart.chips.superfx.as_ref() {
            let data = fx.ram.clone();
            cart.save_memory(platform, &data, Some(memory));
        }
    }
}

impl System {
    pub(super) fn superfx_read(&mut self, handler: Handler, target: u32, data: u8) -> u8 {
        if self.strict.active && handler == Handler::SuperFxIo {
            //readIO's cpu.synchronizeCoprocessors(), under the synchronizing scheduler
            self.synchronize_coprocessors();
        }
        let Some(fx) = self.cart.chips.superfx.as_deref_mut() else { return data };
        let mut host = Host { link: CpuLink { cpu: &mut self.cpu } };
        match handler {
            Handler::SuperFxIo => fx.read_io(&mut host, target, data),
            Handler::SuperFxRom => fx.cpurom_read(&mut host, target, data),
            Handler::SuperFxRam => fx.cpuram_read(&mut host, target, data),
            _ => data,
        }
    }

    pub(super) fn superfx_write(&mut self, handler: Handler, target: u32, data: u8) {
        if self.strict.active && handler == Handler::SuperFxIo {
            self.synchronize_coprocessors();
        }
        let Some(fx) = self.cart.chips.superfx.as_deref_mut() else { return };
        let mut host = Host { link: CpuLink { cpu: &mut self.cpu } };
        match handler {
            Handler::SuperFxIo => fx.write_io(&mut host, target, data),
            Handler::SuperFxRom => fx.cpurom_write(&mut host, target, data),
            Handler::SuperFxRam => fx.cpuram_write(&mut host, target, data),
            _ => {}
        }
    }
}
