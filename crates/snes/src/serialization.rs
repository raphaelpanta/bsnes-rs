//! Save states. Port of bsnes `sfc/system/serialization.cpp` and the chips' `serialize()`.
//!
//! Every chip implements `savestate::Serializable` (mostly derived: all fields are saved
//! unless marked `#[savestate(skip)]`). Loading restores fields in place, so anything that is
//! not part of the state stays as `System::load`/`power()` left it:
//! - ROMs and coprocessor firmware (the header carries the cartridge SHA-256 instead),
//! - the bus mapping table (rebuilt from the cartridge maps at power; it never changes at run
//!   time) and other values derived from the cartridge/region/configuration at power
//!   (frequencies, masks, light tables, sprite limits, DSP sample rate),
//! - host state: platform, input, cheats, configuration, connected stream handles (the MSU-1
//!   streams are re-opened at the saved offsets), audio queued for the host (discarded),
//! - render caches/scratch that are rebuilt before use. The fast PPU's per-line cache,
//!   resumable `main()` phase and the 1024x480 SD output area (which keeps the other field in
//!   interlaced modes) are saved, so states may be taken mid-frame too; the frontend saves
//!   them at frame boundaries (after `run_frame()`), like bsnes does.
//!
//! The format is a flat little-endian stream tied to this build's struct layout; the header
//! version must be bumped whenever a serialized struct changes.

use crate::system::System;
use savestate::{Serializable, Serializer};
use std::sync::atomic::{AtomicUsize, Ordering};

/// Size of the last state serialized in this process: the next [`System::serialize`] reserves
/// exactly that much instead of a generic 1 MiB (a capacity hint only; it never affects the
/// bytes). States of one game are the same size from frame to frame.
static LAST_STATE_SIZE: AtomicUsize = AtomicUsize::new(0);

/// "BST1", like bsnes (`0x31545342`).
pub const SIGNATURE: u32 = 0x3154_5342;
/// Format version of the state payload.
pub const VERSION: u32 = 2;
/// Implementation tag stored next to the version (bsnes `Emulator::SerializerVersion`).
const ID: &[u8; 16] = b"bsnes-rs state\0\0";

/// Parsed save state header.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Header {
    pub signature: u32,
    pub version: u32,
    pub id: [u8; 16],
    /// hex SHA-256 of the cartridge (ROM + firmware), as `Cartridge::sha256`
    pub sha256: String,
    pub fast_ppu: bool,
}

impl Header {
    fn serialize(&mut self, s: &mut Serializer) {
        self.signature.serialize(s);
        self.version.serialize(s);
        self.id.serialize(s);
        let mut sha = [0u8; 64];
        let bytes = self.sha256.as_bytes();
        let n = bytes.len().min(64);
        sha[..n].copy_from_slice(&bytes[..n]);
        sha.serialize(s);
        if s.loading() {
            let end = sha.iter().position(|&b| b == 0).unwrap_or(64);
            self.sha256 = String::from_utf8_lossy(&sha[..end]).into_owned();
        }
        self.fast_ppu.serialize(s);
    }

    /// Read the header of a save state without touching any system.
    pub fn parse(data: &[u8]) -> Result<Header, String> {
        let mut h = Header { signature: 0, version: 0, id: [0; 16], sha256: String::new(), fast_ppu: false };
        let mut s = Serializer::loader(data);
        h.serialize(&mut s);
        if let Some(e) = s.error() {
            return Err(e.to_string());
        }
        Ok(h)
    }
}

impl System {
    fn state_header(&self) -> Header {
        Header {
            signature: SIGNATURE,
            version: VERSION,
            id: *ID,
            sha256: self.cart.sha256.clone(),
            fast_ppu: self.ppu.is_fast(),
        }
    }

    /// Port of `System::serializeAll` (fixed order; the format depends on it).
    fn serialize_all(&mut self, s: &mut Serializer) {
        self.random.serialize(s);
        //Cartridge::serialize: RAM only
        self.cart.ram.serialize(s);
        self.cpu.serialize(s);
        self.smp.serialize(s);
        self.ppu.serialize(s);
        self.cart.chips.serialize(s);

        //controller ports: the connected device types first, so a state made with other
        //devices plugged in restores them
        let ids = self.port_ids;
        self.port_ids.serialize(s);
        if s.loading() {
            for port in 0..2 {
                if self.port_ids[port] != ids[port] {
                    self.ports[port] = crate::controller::Device::new(self.port_ids[port]);
                }
            }
        }
        self.ports.serialize(s);

        //scheduler/frame bookkeeping
        self.frame_events.serialize(s);
        self.global_write_enable.serialize(s);
        self.last_frame.serialize(s);
    }

    /// Save the complete emulation state (bsnes `System::serialize`).
    pub fn serialize(&mut self) -> Vec<u8> {
        let mut data = match LAST_STATE_SIZE.load(Ordering::Relaxed) {
            0 => Serializer::saver().into_data(),
            n => Vec::with_capacity(n),
        };
        self.serialize_into(&mut data);
        data
    }

    /// [`System::serialize`] into `buffer`, replacing its contents and reusing its allocation
    /// (for snapshots taken every frame, like run-ahead's). The bytes are identical.
    pub fn serialize_into(&mut self, buffer: &mut Vec<u8>) {
        let mut s = Serializer::saver_into(std::mem::take(buffer));
        let mut header = self.state_header();
        header.serialize(&mut s);
        self.serialize_all(&mut s);
        *buffer = s.into_data();
        LAST_STATE_SIZE.store(buffer.len(), Ordering::Relaxed);
    }

    /// The header checks of [`System::unserialize`]; they touch nothing.
    fn check_header(&self, data: &[u8]) -> Result<(), String> {
        let header = Header::parse(data)?;
        if header.signature != SIGNATURE {
            return Err("not a save state".into());
        }
        if header.id != *ID || header.version != VERSION {
            return Err(format!("unsupported save state version {}", header.version));
        }
        if header.sha256 != self.cart.sha256 {
            return Err("save state was made with a different game".into());
        }
        if header.fast_ppu != self.ppu.is_fast() {
            return Err(format!(
                "save state was made with the {} PPU but the {} PPU is active",
                if header.fast_ppu { "fast" } else { "accurate" },
                if self.ppu.is_fast() { "fast" } else { "accurate" }
            ));
        }
        Ok(())
    }

    /// Restore a state produced by [`System::serialize`] (bsnes `System::unserialize`).
    /// The header must match this build's format and the loaded cartridge; on any error the
    /// system is left exactly as it was.
    pub fn unserialize(&mut self, data: &[u8]) -> Result<(), String> {
        self.check_header(data)?;

        //a failed load may have overwritten part of the state: keep a copy to roll back to
        let backup = self.serialize();
        match self.unserialize_unchecked(data) {
            Ok(()) => {
                self.unserialized();
                Ok(())
            }
            Err(e) => {
                self.unserialize_unchecked(&backup).expect("restoring the pre-load state cannot fail");
                Err(e)
            }
        }
    }

    /// Restore an in-process snapshot: a state this same `System` produced with
    /// [`System::serialize`]/[`System::serialize_into`] since its game was loaded (run-ahead,
    /// rewind). Same result as [`System::unserialize`], without its rollback backup.
    ///
    /// The header checks still run first and leave the system untouched on error. Past them,
    /// the payload cannot fail to load: it was written by this build's serializer from this
    /// system's own (valid) values, so every boolean/enum/char is in range, every length
    /// prefix matches the data that follows, and the fixed-size memories (cartridge RAM,
    /// coprocessor RAMs) have the sizes the loaded cartridge gives them, which do not change
    /// until another game is loaded (the frontend drops its snapshots then). Load errors only
    /// come from foreign or corrupted bytes, which belong to [`System::unserialize`]. Should a
    /// snapshot fail anyway, the error is returned and the system may hold a partially
    /// restored state (debug builds assert).
    pub fn restore_snapshot(&mut self, data: &[u8]) -> Result<(), String> {
        self.check_header(data)?;
        let result = self.unserialize_unchecked(data);
        debug_assert!(result.is_ok(), "in-process snapshot failed to load: {:?}", result);
        result?;
        self.unserialized();
        Ok(())
    }

    fn unserialize_unchecked(&mut self, data: &[u8]) -> Result<(), String> {
        let mut s = Serializer::loader(data);
        let mut header = self.state_header();
        header.serialize(&mut s);
        self.serialize_all(&mut s);
        if let Some(e) = s.error() {
            return Err(e.to_string());
        }
        if s.remaining() != 0 {
            return Err(format!("save state has {} unexpected trailing bytes", s.remaining()));
        }
        Ok(())
    }

    /// Fix-ups after a successful load: discard audio buffered before the load and re-open
    /// the MSU-1 streams at their restored offsets.
    fn unserialized(&mut self) {
        let mut discard = Vec::new();
        self.smp.take_samples(&mut discard);
        self.misc_unserialized();
    }
}
