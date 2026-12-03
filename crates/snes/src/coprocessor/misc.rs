//! Glue for the smaller cartridge chips (crate `cartchips`): SPC7110, S-DD1, OBC1,
//! Epson/Sharp RTC, MSU-1, BS-X MCC + BS Memory slot, Sufami Turbo, DIP, Event.
//! Port of the matching parts of bsnes `sfc/cartridge/load.cpp` / `save.cpp`.

use crate::bml::{self, Node};
use crate::cartridge::{allocate, Cartridge, Game};
use crate::cpu::Cpu;
use crate::handler::Handler;
use crate::platform::{PathId, Platform, VFile};
use crate::system::System;
use cartchips::*;

pub(crate) struct Host<'a> {
    pub cpu: &'a mut Cpu,
    pub platform: &'a mut dyn Platform,
}

struct StreamAdapter(Box<dyn VFile>);

impl Stream for StreamAdapter {
    fn size(&self) -> u64 {
        self.0.size()
    }
    fn seek(&mut self, pos: u64) {
        self.0.seek(pos)
    }
    fn offset(&self) -> u64 {
        self.0.offset()
    }
    fn read(&mut self) -> u8 {
        self.0.read()
    }
    fn end(&self) -> bool {
        self.0.end()
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Local time zone offset in seconds (emulates C localtime()).
pub fn utc_offset() -> i64 {
    unsafe {
        let t: libc::time_t = now() as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

impl cartchips::Host for Host<'_> {
    fn cpu_read_dma(&mut self, addr: u32, data: u8) -> u8 {
        self.cpu.read_dma(addr, data)
    }
    fn cpu_write_dma(&mut self, addr: u32, data: u8) {
        self.cpu.write_dma(addr, data)
    }
    fn now(&self) -> i64 {
        now()
    }
    fn utc_offset(&self) -> i64 {
        utc_offset()
    }
    fn open_stream(&mut self, name: &str) -> Option<Box<dyn Stream>> {
        self.platform.open_stream(PathId::SuperFamicom, name).map(|f| Box::new(StreamAdapter(f)) as Box<dyn Stream>)
    }
}

fn rtc_load(cart: &Cartridge, platform: &mut dyn Platform, node: &Node, query: &str) -> Option<[u8; 16]> {
    let memory = node.get(query)?;
    let file = cart.game.memory(Some(memory))?;
    let data = platform.read(PathId::SuperFamicom, &file.name())?;
    let mut out = [0u8; 16];
    let n = data.len().min(16);
    out[..n].copy_from_slice(&data[..n]);
    Some(out)
}

fn rtc_save(cart: &Cartridge, platform: &mut dyn Platform, node: &Node, query: &str, data: &[u8; 16]) {
    if let Some(memory) = node.get(query) {
        if let Some(file) = cart.game.memory(Some(memory)) {
            if file.non_volatile {
                platform.write(PathId::SuperFamicom, &file.name(), data);
            }
        }
    }
}

/// slot(type=BSMemory): load the BS Memory cassette (if the platform has one) and map it.
/// `map_handler`: Some(handler) maps the slot's map nodes; None leaves mapping to the owner (SA-1/MCC).
pub(super) fn load_bs_memory_slot(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node, map_handler: Option<Handler>) {
    cart.has.bs_memory_slot = true;
    let Some(manifest) = platform.read(PathId::BsMemory, "manifest.bml") else { return };
    cart.slot_bs_memory = Game::load(&String::from_utf8_lossy(&manifest));
    let mut bs = Box::new(BsMemory::new());
    if let Some(m) = cart.slot_bs_memory.document.get("game/board/memory(content=Program)") {
        let memory = crate::cartridge::GameMemory::from_node(m);
        bs.rom = memory.ty == "ROM";
        bs.memory = allocate(memory.size as usize);
        if let Some(data) = platform.read(PathId::BsMemory, &memory.name()).or_else(|| platform.read(PathId::BsMemory, "program.rom")) {
            let n = data.len().min(bs.memory.len());
            bs.memory[..n].copy_from_slice(&data[..n]);
        }
    }
    bs.load();
    if let Some(h) = map_handler {
        //bsnes loadMap(map, bsmemory): memory-backed map, size defaults to the cassette size
        let size = bs.memory.len();
        for map in node.find("map") {
            cart.add_map(map, h, Some(size));
        }
    }
    cart.chips.bsmemory = Some(bs);
}

fn load_sufami_turbo(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node, slot_b: bool) {
    let id = if slot_b { PathId::SufamiTurboB } else { PathId::SufamiTurboA };
    if slot_b {
        cart.has.sufami_turbo_slot_b = true;
    } else {
        cart.has.sufami_turbo_slot_a = true;
    }
    let Some(manifest) = platform.read(id, "manifest.bml") else { return };
    let game = Game::load(&String::from_utf8_lossy(&manifest));
    let mut st = Box::new(SufamiTurbo::new());
    if let Some(m) = game.document.get("game/board/memory(type=ROM,content=Program)") {
        let memory = crate::cartridge::GameMemory::from_node(m);
        st.rom = allocate(memory.size as usize);
        if let Some(d) = platform.read(id, &memory.name()) {
            let n = d.len().min(st.rom.len());
            st.rom[..n].copy_from_slice(&d[..n]);
        }
    }
    if let Some(m) = game.document.get("game/board/memory(type=RAM,content=Save)") {
        let memory = crate::cartridge::GameMemory::from_node(m);
        st.ram = allocate(memory.size as usize);
        if let Some(d) = platform.read(id, &memory.name()) {
            let n = d.len().min(st.ram.len());
            st.ram[..n].copy_from_slice(&d[..n]);
        }
    }
    let (rom_h, ram_h) = if slot_b { (Handler::SufamiRomB, Handler::SufamiRamB) } else { (Handler::SufamiRomA, Handler::SufamiRamA) };
    let (rl, al) = (st.rom.len(), st.ram.len());
    for map in node.find("rom/map") {
        cart.add_map(map, rom_h, Some(rl));
    }
    for map in node.find("ram/map") {
        cart.add_map(map, ram_h, Some(al));
    }
    if slot_b {
        cart.slot_sufami_turbo_b = game;
        cart.chips.sufami_b = Some(st);
    } else {
        cart.slot_sufami_turbo_a = game;
        cart.chips.sufami_a = Some(st);
    }
}

pub(super) fn load(cart: &mut Cartridge, platform: &mut dyn Platform, board: &Node) -> Result<(), String> {
    //processor(identifier=MCC)
    if let Some(node) = board.get("processor(identifier=MCC)") {
        cart.has.mcc = true;
        let mut mcc = Box::new(Mcc::new());
        for map in node.find("map") {
            cart.add_map(map, Handler::MccIo, None);
        }
        if let Some(mcu) = node.get("mcu") {
            for map in mcu.find("map") {
                cart.add_map(map, Handler::MccMcu, None);
            }
            if let Some(memory) = mcu.get("memory(type=ROM,content=Program)") {
                mcc.rom = cart.load_memory(platform, Some(memory), true)?;
            }
            if let Some(memory) = mcu.get("memory(type=RAM,content=Download)") {
                mcc.psram = cart.load_memory(platform, Some(memory), false)?;
            }
            if let Some(slot) = mcu.get("slot(type=BSMemory)") {
                load_bs_memory_slot(cart, platform, slot, Some(Handler::BsMemory));
            }
        }
        cart.chips.mcc = Some(mcc);
    }
    //slot(type=BSMemory)
    if let Some(node) = board.get("slot(type=BSMemory)") {
        load_bs_memory_slot(cart, platform, node, Some(Handler::BsMemory));
    }
    //slot(type=SufamiTurbo)[0], [1]
    if let Some(node) = board.get("slot(type=SufamiTurbo)[0]") {
        load_sufami_turbo(cart, platform, node, false);
    }
    if let Some(node) = board.get("slot(type=SufamiTurbo)[1]") {
        load_sufami_turbo(cart, platform, node, true);
    }
    //dip
    if let Some(node) = board.get("dip") {
        cart.has.dip = true;
        let value = platform.dip_settings(node) as u8;
        for map in node.find("map") {
            cart.add_map(map, Handler::Dip, None);
        }
        cart.chips.dip = Some(Box::new(Dip::new(value)));
    }
    //processor(architecture=uPD78214)
    if let Some(node) = board.get("processor(architecture=uPD78214)") {
        cart.has.event = true;
        let mut ev = Box::new(Event::new());
        ev.board = EventBoard::from_identifier(&node.at("identifier"));
        for map in node.find("map") {
            cart.add_map(map, Handler::EventIo, None);
        }
        if let Some(mcu) = node.get("mcu") {
            for map in mcu.find("map") {
                cart.add_map(map, Handler::EventMcu, None);
            }
            for (i, content) in ["Program", "Level-1", "Level-2", "Level-3"].iter().enumerate() {
                if let Some(memory) = mcu.get(&format!("memory(type=ROM,content={})", content)) {
                    ev.rom[i] = cart.load_memory(platform, Some(memory), true)?;
                }
            }
        }
        cart.chips.event = Some(ev);
    }
    //rtc(manufacturer=Epson)
    if let Some(node) = board.get("rtc(manufacturer=Epson)") {
        cart.has.epsonrtc = true;
        let mut rtc = Box::new(EpsonRtc::new());
        rtc.initialize();
        for map in node.find("map") {
            cart.add_map(map, Handler::EpsonRtc, None);
        }
        if let Some(d) = rtc_load(cart, platform, node, "memory(type=RTC,content=Time,manufacturer=Epson)") {
            rtc.load(&d, now());
        }
        cart.chips.epsonrtc = Some(rtc);
    }
    //rtc(manufacturer=Sharp)
    if let Some(node) = board.get("rtc(manufacturer=Sharp)") {
        cart.has.sharprtc = true;
        let mut rtc = Box::new(SharpRtc::new());
        rtc.initialize();
        for map in node.find("map") {
            cart.add_map(map, Handler::SharpRtc, None);
        }
        if let Some(d) = rtc_load(cart, platform, node, "memory(type=RTC,content=Time,manufacturer=Sharp)") {
            rtc.load(&d, now());
        }
        cart.chips.sharprtc = Some(rtc);
    }
    //processor(identifier=SPC7110)
    if let Some(node) = board.get("processor(identifier=SPC7110)") {
        cart.has.spc7110 = true;
        let mut chip = Box::new(Spc7110::new());
        for map in node.find("map") {
            cart.add_map(map, Handler::Spc7110Io, None);
        }
        if let Some(mcu) = node.get("mcu") {
            for map in mcu.find("map") {
                cart.add_map(map, Handler::Spc7110McuRom, None);
            }
            if let Some(memory) = mcu.get("memory(type=ROM,content=Program)") {
                chip.prom = cart.load_memory(platform, Some(memory), true)?;
            }
            if let Some(memory) = mcu.get("memory(type=ROM,content=Data)") {
                chip.drom = cart.load_memory(platform, Some(memory), true)?;
            }
        }
        if let Some(memory) = node.get("memory(type=RAM,content=Save)") {
            chip.ram = cart.load_memory(platform, Some(memory), false)?;
            for map in memory.find("map") {
                cart.add_map(map, Handler::Spc7110McuRam, None);
            }
        }
        cart.chips.spc7110 = Some(chip);
    }
    //processor(identifier=SDD1)
    if let Some(node) = board.get("processor(identifier=SDD1)") {
        cart.has.sdd1 = true;
        let mut chip = Box::new(Sdd1::new());
        for map in node.find("map") {
            cart.add_map(map, Handler::Sdd1Io, None);
        }
        if let Some(mcu) = node.get("mcu") {
            for map in mcu.find("map") {
                cart.add_map(map, Handler::Sdd1Mcu, None);
            }
            if let Some(memory) = mcu.get("memory(type=ROM,content=Program)") {
                chip.rom = cart.load_memory(platform, Some(memory), true)?;
            }
        }
        cart.chips.sdd1 = Some(chip);
    }
    //processor(identifier=OBC1)
    if let Some(node) = board.get("processor(identifier=OBC1)") {
        cart.has.obc1 = true;
        let mut chip = Box::new(Obc1::new());
        for map in node.find("map") {
            cart.add_map(map, Handler::Obc1, None);
        }
        if let Some(memory) = node.get("memory(type=RAM,content=Save)") {
            chip.ram = cart.load_memory(platform, Some(memory), false)?;
        }
        cart.chips.obc1 = Some(chip);
    }
    Ok(())
}

/// loadMSU1(): called after the board when "msu1/data.rom" exists.
pub(crate) fn load_msu1(cart: &mut Cartridge) {
    cart.chips.msu1 = Some(Box::new(Msu1::new()));
}

pub(super) fn save(cart: &mut Cartridge, platform: &mut dyn Platform, board: &Node) {
    if let Some(node) = board.get("processor(identifier=MCC)") {
        if let (Some(mcu), Some(chip)) = (node.get("mcu"), cart.chips.mcc.as_ref()) {
            if let Some(memory) = mcu.get("memory(type=RAM,content=Download)") {
                let d = chip.psram.clone();
                cart.save_memory(platform, &d, Some(memory));
            }
        }
    }
    if let Some(node) = board.get("rtc(manufacturer=Epson)") {
        if let Some(rtc) = cart.chips.epsonrtc.as_ref() {
            let d = rtc.save(now());
            rtc_save(cart, platform, node, "memory(type=RTC,content=Time,manufacturer=Epson)", &d);
        }
    }
    if let Some(node) = board.get("rtc(manufacturer=Sharp)") {
        if let Some(rtc) = cart.chips.sharprtc.as_ref() {
            let d = rtc.save(now());
            rtc_save(cart, platform, node, "memory(type=RTC,content=Time,manufacturer=Sharp)", &d);
        }
    }
    if let Some(node) = board.get("processor(identifier=SPC7110)") {
        if let (Some(memory), Some(chip)) = (node.get("memory(type=RAM,content=Save)"), cart.chips.spc7110.as_ref()) {
            let d = chip.ram.clone();
            cart.save_memory(platform, &d, Some(memory));
        }
    }
    if let Some(node) = board.get("processor(identifier=OBC1)") {
        if let (Some(memory), Some(chip)) = (node.get("memory(type=RAM,content=Save)"), cart.chips.obc1.as_ref()) {
            let d = chip.ram.clone();
            cart.save_memory(platform, &d, Some(memory));
        }
    }
    //saveCartridgeBSMemory
    if let Some(bs) = cart.chips.bsmemory.as_ref() {
        if let Some(m) = cart.slot_bs_memory.document.get("game/board/memory(type=Flash,content=Program)") {
            let memory = crate::cartridge::GameMemory::from_node(m);
            platform.write(PathId::BsMemory, &memory.name(), &bs.memory);
        }
    }
    //saveCartridgeSufamiTurboA/B
    for (slot, id) in [(false, PathId::SufamiTurboA), (true, PathId::SufamiTurboB)] {
        let (game, st) = if slot { (&cart.slot_sufami_turbo_b, cart.chips.sufami_b.as_ref()) } else { (&cart.slot_sufami_turbo_a, cart.chips.sufami_a.as_ref()) };
        if let (Some(m), Some(st)) = (game.document.get("game/board/memory(type=RAM,content=Save)"), st) {
            let memory = crate::cartridge::GameMemory::from_node(m);
            if memory.non_volatile {
                platform.write(id, &memory.name(), &st.ram);
            }
        }
    }
    let _ = bml::natural;
}

macro_rules! host {
    ($s:ident) => {
        Host { cpu: &mut $s.cpu, platform: $s.platform.as_mut() }
    };
}

impl System {
    pub(super) fn misc_step(&mut self, clocks: u32) {
        let c = &mut self.cart.chips;
        let n = clocks as i64;
        if let Some(x) = c.event.as_deref_mut() {
            x.clock -= n * x.frequency() as i64;
        }
        if let Some(x) = c.epsonrtc.as_deref_mut() {
            x.clock -= n * x.frequency() as i64;
        }
        if let Some(x) = c.sharprtc.as_deref_mut() {
            x.clock -= n * x.frequency() as i64;
        }
        if let Some(x) = c.spc7110.as_deref_mut() {
            x.clock -= n * x.frequency() as i64;
        }
        if let Some(x) = c.bsmemory.as_deref_mut() {
            x.clock -= n * x.frequency() as i64;
        }
    }

    pub(super) fn misc_step_late(&mut self, clocks: u32) {
        if let Some(x) = self.cart.chips.msu1.as_deref_mut() {
            x.clock -= clocks as i64 * x.frequency() as i64;
        }
    }

    pub(super) fn misc_synchronize(&mut self) {
        let mut host = host!(self);
        let c = &mut self.cart.chips;
        if let Some(x) = c.event.as_deref_mut() {
            if x.clock < 0 {
                x.run(&mut host);
            }
        }
        if let Some(x) = c.epsonrtc.as_deref_mut() {
            if x.clock < 0 {
                x.run(&mut host);
            }
        }
        if let Some(x) = c.sharprtc.as_deref_mut() {
            if x.clock < 0 {
                x.run(&mut host);
            }
        }
        if let Some(x) = c.spc7110.as_deref_mut() {
            if x.clock < 0 {
                x.run(&mut host);
            }
        }
        if let Some(x) = c.msu1.as_deref_mut() {
            if x.clock < 0 {
                x.run(&mut host);
            }
        }
        if let Some(x) = c.bsmemory.as_deref_mut() {
            if x.clock < 0 {
                x.run(&mut host);
            }
        }
    }

    pub(super) fn misc_power(&mut self) {
        let cpu_frequency = self.cpu_frequency;
        let mut host = host!(self);
        let c = &mut self.cart.chips;
        if let (Some(m), Some(bs)) = (c.mcc.as_deref_mut(), c.bsmemory.as_deref_mut()) {
            m.power(bs);
        } else if let Some(m) = c.mcc.as_deref_mut() {
            let mut empty = BsMemory::new();
            m.power(&mut empty);
        }
        let dip_value = c.dip.as_deref_mut().map(|d| {
            d.power();
            d.value
        });
        if let Some(x) = c.event.as_deref_mut() {
            x.power(cpu_frequency, dip_value.unwrap_or(0));
        }
        if let Some(x) = c.epsonrtc.as_deref_mut() {
            x.power(cpu_frequency);
        }
        if let Some(x) = c.sharprtc.as_deref_mut() {
            x.power(cpu_frequency);
        }
        if let Some(x) = c.spc7110.as_deref_mut() {
            x.power(cpu_frequency);
        }
        if let Some(x) = c.sdd1.as_deref_mut() {
            x.power();
        }
        if let Some(x) = c.obc1.as_deref_mut() {
            x.power();
        }
        if let Some(x) = c.msu1.as_deref_mut() {
            x.power(&mut host, cpu_frequency);
        }
        if let Some(x) = c.bsmemory.as_deref_mut() {
            x.power(cpu_frequency);
        }
        if let Some(x) = c.sufami_a.as_deref_mut() {
            x.power();
        }
        if let Some(x) = c.sufami_b.as_deref_mut() {
            x.power();
        }
        if self.config.expansion_satellaview {
            if self.cart.chips.satellaview.is_none() {
                self.cart.chips.satellaview = Some(Box::new(Satellaview::new()));
            }
            self.bus.map(Handler::Satellaview, "00-3f,80-bf:2188-219f", 0, 0, 0);
        } else {
            self.cart.chips.satellaview = None;
        }
        let c = &mut self.cart.chips;
        if c.sdd1.is_some() {
            //SDD1::power(): snoop the DMA registers
            self.bus.map(Handler::Sdd1Dma, "00-3f,80-bf:4300-437f", 0, 0, 0);
        }
    }

    pub(super) fn misc_read(&mut self, handler: Handler, a: u32, d: u8) -> u8 {
        let mut h = host!(self);
        let c = &mut self.cart.chips;
        let bs_empty = &mut BsMemory::new();
        match handler {
            Handler::Spc7110Io => c.spc7110.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::Spc7110McuRom => c.spc7110.as_deref_mut().map_or(d, |x| x.mcurom_read(&mut h, a, d)),
            Handler::Spc7110McuRam => c.spc7110.as_deref_mut().map_or(d, |x| x.mcuram_read(&mut h, a, d)),
            Handler::Sdd1Io => c.sdd1.as_deref_mut().map_or(d, |x| x.io_read(&mut h, a, d)),
            Handler::Sdd1Mcu => c.sdd1.as_deref_mut().map_or(d, |x| x.mcu_read(&mut h, a, d)),
            Handler::Sdd1Dma => c.sdd1.as_deref_mut().map_or(d, |x| x.dma_read(&mut h, a, d)),
            Handler::Obc1 => c.obc1.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::EpsonRtc => c.epsonrtc.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::SharpRtc => c.sharprtc.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::Msu1 => c.msu1.as_deref_mut().map_or(d, |x| x.read_io(&mut h, a, d)),
            Handler::Dip => c.dip.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::EventIo => c.event.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::EventMcu => c.event.as_deref_mut().map_or(d, |x| x.mcu_read(&mut h, a, d)),
            Handler::MccIo => c.mcc.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::MccMcu => {
                let bs = c.bsmemory.as_deref_mut().unwrap_or(bs_empty);
                c.mcc.as_deref_mut().map_or(d, |x| x.mcu_read(&mut h, bs, a, d))
            }
            Handler::BsMemory => c.bsmemory.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::Satellaview => c.satellaview.as_deref_mut().map_or(d, |x| x.read(&mut h, a, d)),
            Handler::SufamiRomA => c.sufami_a.as_deref().and_then(|x| x.rom.get(a as usize).copied()).unwrap_or(d),
            Handler::SufamiRamA => c.sufami_a.as_deref().and_then(|x| x.ram.get(a as usize).copied()).unwrap_or(d),
            Handler::SufamiRomB => c.sufami_b.as_deref().and_then(|x| x.rom.get(a as usize).copied()).unwrap_or(d),
            Handler::SufamiRamB => c.sufami_b.as_deref().and_then(|x| x.ram.get(a as usize).copied()).unwrap_or(d),
            _ => d,
        }
    }

    pub(super) fn misc_write(&mut self, handler: Handler, a: u32, d: u8) {
        let mut h = host!(self);
        let c = &mut self.cart.chips;
        let bs_empty = &mut BsMemory::new();
        match handler {
            Handler::Spc7110Io => c.spc7110.as_deref_mut().map_or((), |x| x.write(&mut h, a, d)),
            Handler::Spc7110McuRom => c.spc7110.as_deref_mut().map_or((), |x| x.mcurom_write(&mut h, a, d)),
            Handler::Spc7110McuRam => c.spc7110.as_deref_mut().map_or((), |x| x.mcuram_write(&mut h, a, d)),
            Handler::Sdd1Io => c.sdd1.as_deref_mut().map_or((), |x| x.io_write(&mut h, a, d)),
            Handler::Sdd1Mcu => c.sdd1.as_deref_mut().map_or((), |x| x.mcu_write(&mut h, a, d)),
            Handler::Sdd1Dma => c.sdd1.as_deref_mut().map_or((), |x| x.dma_write(&mut h, a, d)),
            Handler::Obc1 => c.obc1.as_deref_mut().map_or((), |x| x.write(&mut h, a, d)),
            Handler::EpsonRtc => c.epsonrtc.as_deref_mut().map_or((), |x| x.write(&mut h, a, d)),
            Handler::SharpRtc => c.sharprtc.as_deref_mut().map_or((), |x| x.write(&mut h, a, d)),
            Handler::Msu1 => c.msu1.as_deref_mut().map_or((), |x| x.write_io(&mut h, a, d)),
            Handler::Dip => c.dip.as_deref_mut().map_or((), |x| x.write(&mut h, a, d)),
            Handler::EventIo => c.event.as_deref_mut().map_or((), |x| x.write(&mut h, a, d)),
            Handler::EventMcu => c.event.as_deref_mut().map_or((), |x| x.mcu_write(&mut h, a, d)),
            Handler::MccIo => {
                let bs = c.bsmemory.as_deref_mut().unwrap_or(bs_empty);
                c.mcc.as_deref_mut().map_or((), |x| x.write(&mut h, bs, a, d))
            }
            Handler::MccMcu => {
                let bs = c.bsmemory.as_deref_mut().unwrap_or(bs_empty);
                c.mcc.as_deref_mut().map_or((), |x| x.mcu_write(&mut h, bs, a, d))
            }
            Handler::BsMemory => c.bsmemory.as_deref_mut().map_or((), |x| x.write(&mut h, a, d)),
            Handler::Satellaview => c.satellaview.as_deref_mut().map_or((), |x| x.write(&mut h, a, d)),
            Handler::SufamiRamA => {
                if let Some(v) = c.sufami_a.as_deref_mut().and_then(|x| x.ram.get_mut(a as usize)) {
                    *v = d;
                }
            }
            Handler::SufamiRamB => {
                if let Some(v) = c.sufami_b.as_deref_mut().and_then(|x| x.ram.get_mut(a as usize)) {
                    *v = d;
                }
            }
            _ => {}
        }
    }

    /// After a save state load: re-open the MSU-1 data/audio streams at the restored offsets
    /// and drop audio buffered before the load.
    pub(crate) fn misc_unserialized(&mut self) {
        let mut host = host!(self);
        if let Some(m) = self.cart.chips.msu1.as_deref_mut() {
            m.reopen_streams(&mut host);
            m.clear_samples();
        }
    }

    /// Port of `Interface::synchronize`: set the cartridge RTCs to a unix timestamp
    /// (None = now). bsnes's frontend never calls this; RTCs start at zero or from the .rtc file.
    pub fn synchronize_rtc(&mut self, timestamp: Option<i64>) {
        let ts = timestamp.unwrap_or_else(now);
        let host = host!(self);
        let c = &mut self.cart.chips;
        if let Some(r) = c.epsonrtc.as_deref_mut() {
            r.synchronize(&host, ts);
        }
        if let Some(r) = c.sharprtc.as_deref_mut() {
            r.synchronize(&host, ts);
        }
    }

    /// MSU-1 audio (44100 Hz stereo) for mixing.
    pub fn take_msu1_samples(&mut self, out: &mut Vec<i16>) {
        if let Some(m) = self.cart.chips.msu1.as_deref_mut() {
            m.take_samples(out);
        }
    }
}
