//! ARM DSP (ST018) glue: bsnes `Cartridge::loadARMDSP` / `saveARMDSP`.

use crate::bml::Node;
use crate::cartridge::Cartridge;
use crate::handler::Handler;
use crate::platform::{PathId, Platform};

//processor(architecture=ARM6)
pub(super) fn load(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node) -> Result<(), String> {
    cart.has.armdsp = true;
    let mut dsp = Box::new(::armdsp::ArmDsp::new());
    dsp.program_rom = vec![0; 128 * 1024];
    dsp.data_rom = vec![0; 32 * 1024];
    dsp.program_ram = vec![0; 16 * 1024];
    dsp.set_frequency(cart.game.oscillator().map(|f| f as u32).unwrap_or(21_440_000));

    for map in node.find("map") {
        cart.add_map(map, Handler::ArmDsp, None);
    }

    let mut fill = |query: &str, dst: &mut Vec<u8>, required: bool| -> Result<(), String> {
        if let Some(memory) = node.get(query) {
            if let Some(file) = cart.game.memory(Some(memory)) {
                match platform.read(PathId::SuperFamicom, &file.name()) {
                    Some(data) => {
                        let n = data.len().min(dst.len());
                        dst[..n].copy_from_slice(&data[..n]);
                    }
                    None if required => return Err(format!("missing required data: {}", file.name())),
                    None => {}
                }
            }
        }
        Ok(())
    };
    fill("memory(type=ROM,content=Program,architecture=ARM6)", &mut dsp.program_rom, true)?;
    fill("memory(type=ROM,content=Data,architecture=ARM6)", &mut dsp.data_rom, true)?;
    fill("memory(type=RAM,content=Data,architecture=ARM6)", &mut dsp.program_ram, false)?;

    cart.chips.armdsp = Some(dsp);
    Ok(())
}

pub(super) fn save(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node) {
    let Some(dsp) = cart.chips.armdsp.as_ref() else { return };
    if let Some(memory) = node.get("memory(type=RAM,content=Data,architecture=ARM6)") {
        if let Some(file) = cart.game.memory(Some(memory)) {
            if file.non_volatile {
                platform.write(PathId::SuperFamicom, &file.name(), &dsp.program_ram);
            }
        }
    }
}
