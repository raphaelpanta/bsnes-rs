//! Hitachi DSP (Cx4) glue: bsnes `Cartridge::loadHitachiDSP` / `saveHitachiDSP` and bus handlers,
//! including the Cx4 HLE fallback (preferHLE).

use super::CpuLink;
use crate::bml::Node;
use crate::cartridge::Cartridge;
use crate::handler::Handler;
use crate::platform::{PathId, Platform};
use crate::system::System;

pub(crate) struct Host<'a> {
    pub link: CpuLink<'a>,
}

impl ::hitachidsp::HitachiHost for Host<'_> {
    fn set_cpu_irq(&mut self, line: bool) {
        self.link.set_irq(line);
    }
}

/// Cx4 HLE host: bus.read() for plain memory and the CPU MDR.
pub(crate) struct Cx4Host<'a> {
    pub bus: &'a crate::bus::Bus,
    pub rom: &'a [u8],
    pub ram: &'a [u8],
    pub wram: &'a [u8],
    pub mdr: u8,
}

impl ::hitachidsp::Cx4Host for Cx4Host<'_> {
    fn bus_read(&mut self, addr: u32) -> u8 {
        let (h, t) = self.bus.lookup(addr);
        match h {
            Handler::Rom | Handler::HitachiRom => self.rom.get(::hitachidsp::bus_mirror(t, self.rom.len() as u32) as usize).copied().unwrap_or(0),
            Handler::Ram | Handler::HitachiRam => self.ram.get(t as usize).copied().unwrap_or(0),
            Handler::CpuRam => self.wram[t as usize & 0x1ffff],
            _ => 0,
        }
    }
    fn cpu_mdr(&self) -> u8 {
        self.mdr
    }
}

//processor(architecture=HG51BS169)
pub(super) fn load(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node, prefer_hle: bool) -> Result<(), String> {
    let roms = if crate::bml::glob_match(&cart.game.board, "2DC*") { 2 } else { 1 };
    let mut dsp = Box::new(::hitachidsp::HitachiDsp::new());
    dsp.load_setup(roms, 0, cart.game.oscillator().map(|f| f as u32));

    if let Some(memory) = node.get("memory(type=ROM,content=Program)") {
        dsp.rom = cart.load_memory(platform, Some(memory), true)?;
        for map in memory.find("map") {
            cart.add_map(map, Handler::HitachiRom, None);
        }
    }
    if let Some(memory) = node.get("memory(type=RAM,content=Save)") {
        dsp.ram = cart.load_memory(platform, Some(memory), false)?;
        for map in memory.find("map") {
            cart.add_map(map, Handler::HitachiRam, None);
        }
    }

    if prefer_hle {
        cart.has.cx4 = true;
        dsp.present = false;
        for map in node.find("map") {
            cart.add_map(map, Handler::Cx4, None);
        }
        if let Some(memory) = node.get("memory(type=RAM,content=Data,architecture=HG51BS169)") {
            for map in memory.find("map") {
                cart.add_map(map, Handler::Cx4, None);
            }
        }
        cart.chips.hitachidsp = Some(dsp);
        cart.chips.cx4 = Some(Box::new(::hitachidsp::Cx4::new()));
        return Ok(());
    }

    if let Some(memory) = node.get("memory(type=ROM,content=Data,architecture=HG51BS169)") {
        if let Some(file) = cart.game.memory(Some(memory)) {
            match platform.read(PathId::SuperFamicom, &file.name()) {
                Some(data) => dsp.load_data_rom_bytes(&data),
                None => dsp.load_static_data_rom(),
            }
        }
    }
    if let Some(memory) = node.get("memory(type=RAM,content=Data,architecture=HG51BS169)") {
        if let Some(file) = cart.game.memory(Some(memory)) {
            if let Some(data) = platform.read(PathId::SuperFamicom, &file.name()) {
                dsp.load_data_ram_bytes(&data);
            }
        }
        for map in memory.find("map") {
            cart.add_map(map, Handler::HitachiDram, None);
        }
    }

    cart.has.hitachidsp = true;
    for map in node.find("map") {
        cart.add_map(map, Handler::HitachiIo, None);
    }
    cart.chips.hitachidsp = Some(dsp);
    Ok(())
}

pub(super) fn save(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node) {
    let Some(dsp) = cart.chips.hitachidsp.as_ref() else { return };
    let ram = dsp.ram.clone();
    let data_ram = dsp.data_ram.to_vec();
    if let Some(memory) = node.get("ram") {
        cart.save_memory(platform, &ram, Some(memory));
    }
    if let Some(memory) = node.get("memory(type=RAM,content=Save)") {
        cart.save_memory(platform, &ram, Some(memory));
    }
    if let Some(memory) = node.get("memory(type=RAM,content=Data,architecture=HG51BS169)") {
        if let Some(file) = cart.game.memory(Some(memory)) {
            if file.non_volatile {
                platform.write(PathId::SuperFamicom, &file.name(), &data_ram);
            }
        }
    }
}

/// Cx4 HLE host for the commands that read the bus (memory transfer, sprite/wireframe ops):
/// bsnes `bus.read(address)` with full side effects (I/O registers, $2180, open bus = 0).
/// Reads that map back to the Cx4 itself see its memory as it was when the command started.
struct SystemCx4Host<'a> {
    sys: &'a mut System,
    cx4: &'a ::hitachidsp::Cx4,
    mdr: u8,
}

impl ::hitachidsp::Cx4Host for SystemCx4Host<'_> {
    fn bus_read(&mut self, addr: u32) -> u8 {
        let (handler, target) = self.sys.bus.lookup(addr);
        if handler == Handler::Cx4 {
            //Cx4::read
            let a = target & 0x1fff;
            if a < 0x0c00 {
                return self.cx4.ram[a as usize];
            }
            if a >= 0x1f00 {
                return self.cx4.reg[(a & 0xff) as usize];
            }
            return self.sys.cpu.r.mdr;
        }
        self.sys.bus_read(addr, 0x00)
    }
    fn cpu_mdr(&self) -> u8 {
        self.mdr
    }
}

impl System {
    pub(super) fn hitachi_read(&mut self, handler: Handler, target: u32, data: u8) -> u8 {
        if handler == Handler::Cx4 {
            let mdr = self.cpu.r.mdr;
            let (Some(cx4), Some(dsp)) = (self.cart.chips.cx4.as_deref_mut(), self.cart.chips.hitachidsp.as_deref()) else { return data };
            let mut host = Cx4Host { bus: &self.bus, rom: &dsp.rom, ram: &dsp.ram, wram: &self.cpu.wram, mdr };
            return cx4.read(&mut host, target, data);
        }
        let Some(dsp) = self.cart.chips.hitachidsp.as_deref_mut() else { return data };
        let mut host = Host { link: CpuLink { cpu: &mut self.cpu } };
        match handler {
            Handler::HitachiRom => dsp.read_rom(&mut host, target, data),
            Handler::HitachiRam => dsp.read_ram(&mut host, target, data),
            Handler::HitachiDram => dsp.read_dram(&mut host, target, data),
            Handler::HitachiIo => dsp.read_io(&mut host, target, data),
            _ => data,
        }
    }

    pub(super) fn hitachi_write(&mut self, handler: Handler, target: u32, data: u8) {
        if handler == Handler::Cx4 {
            let mdr = self.cpu.r.mdr;
            if matches!(target & 0x1fff, 0x1f47 | 0x1f4f) {
                //memory transfer / command: these may read the S-CPU bus
                let Some(mut cx4) = self.cart.chips.cx4.take() else { return };
                let before = cx4.clone();
                cx4.write(&mut SystemCx4Host { sys: self, cx4: &before, mdr }, target, data);
                self.cart.chips.cx4 = Some(cx4);
                return;
            }
            let (Some(cx4), Some(dsp)) = (self.cart.chips.cx4.as_deref_mut(), self.cart.chips.hitachidsp.as_deref()) else { return };
            let mut host = Cx4Host { bus: &self.bus, rom: &dsp.rom, ram: &dsp.ram, wram: &self.cpu.wram, mdr };
            return cx4.write(&mut host, target, data);
        }
        let Some(dsp) = self.cart.chips.hitachidsp.as_deref_mut() else { return };
        let mut host = Host { link: CpuLink { cpu: &mut self.cpu } };
        match handler {
            Handler::HitachiRom => dsp.write_rom(&mut host, target, data),
            Handler::HitachiRam => dsp.write_ram(&mut host, target, data),
            Handler::HitachiDram => dsp.write_dram(&mut host, target, data),
            Handler::HitachiIo => dsp.write_io(&mut host, target, data),
            _ => {}
        }
    }
}
