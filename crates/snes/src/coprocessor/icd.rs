//! Super Game Boy (ICD2) glue: bsnes `Cartridge::loadICD`, `ICD::load/save` and bus handlers.

use crate::bml::Node;
use crate::cartridge::Cartridge;
use crate::handler::Handler;
use crate::platform::{PathId, Platform};

//processor(identifier=ICD)
pub(super) fn load(cart: &mut Cartridge, platform: &mut dyn Platform, node: &Node) -> Result<(), String> {
    cart.has.game_boy_slot = true;
    cart.has.icd = true;
    let revision = node.nat("revision") as u32;
    let frequency = cart.game.oscillator().map(|f| f as u32).unwrap_or(0);

    for map in node.find("map") {
        cart.add_map(map, Handler::IcdIo, None);
    }

    let mut icd = Box::new(::icd::Icd::new());
    icd.configure(revision, frequency);
    //the console's boot ROM (bsnes embeds both models'; here the platform supplies the user's copy)
    let sgb2 = frequency != 0;
    let boot = crate::firmware::sgb_boot_rom(platform, sgb2)?;
    if sgb2 {
        icd.boot_roms.sgb2 = Some(boot);
    } else {
        icd.boot_roms.sgb1 = Some(boot);
    }
    //Game Boy core loads data through ICD interface
    let rom = platform
        .read(PathId::GameBoy, "program.rom")
        .ok_or("Super Game Boy: no Game Boy cartridge inserted (use --slot game.gb)")?;
    let save = platform.read(PathId::GameBoy, "save.ram");
    icd.load_game_boy(rom, save)?;
    cart.chips.icd = Some(icd);
    Ok(())
}

pub(super) fn save(cart: &mut Cartridge, platform: &mut dyn Platform) {
    if let Some(icd) = cart.chips.icd.as_ref() {
        if let Some(data) = icd.save_ram() {
            platform.write(PathId::GameBoy, "save.ram", &data);
        }
    }
}

/// Save-state bridge: the ICD carries its own SameBoy-style state blob.
pub(super) fn serialize(icd: &mut Option<Box<::icd::Icd>>, s: &mut savestate::Serializer) {
    let mut present = icd.is_some();
    savestate::Serializable::serialize(&mut present, s);
    if present != icd.is_some() {
        s.fail("save state Super Game Boy presence does not match the loaded cartridge");
        return;
    }
    if let Some(icd) = icd.as_deref_mut() {
        let mut blob = if s.saving() { icd.serialize() } else { Vec::new() };
        savestate::Serializable::serialize(&mut blob, s);
        if s.loading() && s.error().is_none() {
            if let Err(e) = icd.unserialize(&blob) {
                s.fail(e);
            }
        }
    }
}
