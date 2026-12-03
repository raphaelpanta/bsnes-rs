//! NEC uPD7725 / uPD96050 glue (+ DSP-1/2/4, ST010 HLE fallbacks):
//! bsnes `Cartridge::loaduPD7725` / `loaduPD96050` / `saveuPD7725` / `saveuPD96050`.

use crate::bml::Node;
use crate::cartridge::Cartridge;
use crate::handler::Handler;
use crate::platform::{PathId, Platform};

fn read_firmware(cart: &Cartridge, platform: &mut dyn Platform, node: &Node, query: &str) -> Option<Option<Vec<u8>>> {
    // None: no such node; Some(None): node present but file missing; Some(Some(data)): loaded
    let memory = node.get(query)?;
    let file = cart.game.memory(Some(memory))?;
    Some(platform.read(PathId::SuperFamicom, &file.name()))
}

fn manifest_has(cart: &Cartridge, id: &str) -> bool {
    cart.game.document.serialize().contains(&format!("identifier: {}", id))
}

//processor(architecture=uPD7725)
pub(super) fn load_upd7725(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node, prefer_hle: bool) -> Result<(), String> {
    let mut dsp = Box::new(::necdsp::NecDsp::new());
    dsp.set_frequency(cart.game.oscillator().map(|f| f as u32).unwrap_or(7_600_000));
    let mut failed = false;
    match read_firmware(cart, platform, node, "memory(type=ROM,content=Program,architecture=uPD7725)") {
        Some(Some(d)) => dsp.load_program_rom(&d),
        Some(None) => failed = true,
        None => {}
    }
    match read_firmware(cart, platform, node, "memory(type=ROM,content=Data,architecture=uPD7725)") {
        Some(Some(d)) => dsp.load_data_rom(&d),
        Some(None) => failed = true,
        None => {}
    }

    if failed || prefer_hle {
        let hle = if manifest_has(cart, "DSP1") {
            cart.has.dsp1 = true;
            cart.chips.dsp1 = Some(Box::new(::necdsp::Dsp1::new()));
            Some(Handler::Dsp1)
        } else if manifest_has(cart, "DSP2") {
            cart.has.dsp2 = true;
            cart.chips.dsp2 = Some(Box::new(::necdsp::Dsp2::new()));
            Some(Handler::Dsp2)
        } else if manifest_has(cart, "DSP4") {
            cart.has.dsp4 = true;
            cart.chips.dsp4 = Some(Box::new(::necdsp::Dsp4::new()));
            Some(Handler::Dsp4)
        } else {
            None
        };
        if let Some(h) = hle {
            for map in node.find("map") {
                cart.add_map(map, h, None);
            }
            return Ok(());
        }
    }
    if failed {
        return Err("missing required data: DSP3 firmware (upd7725.program.rom / upd7725.data.rom)".into());
    }

    if let Some(memory) = node.get("memory(type=RAM,content=Data,architecture=uPD7725)") {
        if let Some(file) = cart.game.memory(Some(memory)) {
            if let Some(d) = platform.read(PathId::SuperFamicom, &file.name()) {
                dsp.load_data_ram(&d);
            }
        }
        for map in memory.find("map") {
            cart.add_map(map, Handler::NecDspRam, None);
        }
    }
    cart.has.necdsp = true;
    dsp.revision = ::necdsp::Revision::Upd7725;
    for map in node.find("map") {
        cart.add_map(map, Handler::NecDsp, None);
    }
    cart.chips.necdsp = Some(dsp);
    Ok(())
}

//processor(architecture=uPD96050)
pub(super) fn load_upd96050(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node, prefer_hle: bool) -> Result<(), String> {
    let mut dsp = Box::new(::necdsp::NecDsp::new());
    dsp.set_frequency(cart.game.oscillator().map(|f| f as u32).unwrap_or(11_000_000));
    let mut failed = false;
    match read_firmware(cart, platform, node, "memory(type=ROM,content=Program,architecture=uPD96050)") {
        Some(Some(d)) => dsp.load_program_rom(&d),
        Some(None) => failed = true,
        None => {}
    }
    match read_firmware(cart, platform, node, "memory(type=ROM,content=Data,architecture=uPD96050)") {
        Some(Some(d)) => dsp.load_data_rom(&d),
        Some(None) => failed = true,
        None => {}
    }

    if (failed || prefer_hle) && manifest_has(cart, "ST010") {
        cart.has.st0010 = true;
        let mut st = Box::new(::necdsp::St0010::new());
        // bsnes neither loads nor saves st0010.ram; we persist it so HLE saves work (same 4KB layout)
        if let Some(memory) = node.get("memory(type=RAM,content=Data,architecture=uPD96050)") {
            if let Some(file) = cart.game.memory(Some(memory)) {
                if let Some(d) = platform.read(PathId::SuperFamicom, &file.name()) {
                    let n = d.len().min(st.ram.len());
                    st.ram[..n].copy_from_slice(&d[..n]);
                }
            }
            for map in memory.find("map") {
                cart.add_map(map, Handler::St0010, None);
            }
        }
        cart.chips.st0010 = Some(st);
        return Ok(());
    }
    if failed {
        return Err("missing required data: ST011 firmware (upd96050.program.rom / upd96050.data.rom)".into());
    }

    if let Some(memory) = node.get("memory(type=RAM,content=Data,architecture=uPD96050)") {
        if let Some(file) = cart.game.memory(Some(memory)) {
            if let Some(d) = platform.read(PathId::SuperFamicom, &file.name()) {
                dsp.load_data_ram(&d);
            }
        }
        for map in memory.find("map") {
            cart.add_map(map, Handler::NecDspRam, None);
        }
    }
    cart.has.necdsp = true;
    dsp.revision = ::necdsp::Revision::Upd96050;
    for map in node.find("map") {
        cart.add_map(map, Handler::NecDsp, None);
    }
    cart.chips.necdsp = Some(dsp);
    Ok(())
}

pub(super) fn save(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node, arch: &str) {
    let query = format!("memory(type=RAM,content=Data,architecture={})", arch);
    let Some(memory) = node.get(&query) else { return };
    let Some(file) = cart.game.memory(Some(memory)) else { return };
    if !file.non_volatile {
        return;
    }
    if let Some(dsp) = cart.chips.necdsp.as_ref() {
        platform.write(PathId::SuperFamicom, &file.name(), &dsp.save_data_ram());
    } else if let Some(st) = cart.chips.st0010.as_ref() {
        platform.write(PathId::SuperFamicom, &file.name(), &st.ram[..]);
    }
}
