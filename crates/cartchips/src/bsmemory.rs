//! BS Memory cassette (port of bsnes sfc/slot/bsmemory). A Thread at 1 MHz
//! (used only for block-erase timing of the flash variant).

use crate::{mem_read, mem_write, mirror, Host};

mod mode {
    pub const FLASH: u8 = 0;
    pub const CHIP: u8 = 1;
    pub const PAGE: u8 = 2;
    pub const COMPATIBLE_STATUS: u8 = 3;
    pub const EXTENDED_STATUS: u8 = 4;
}

/// Ready/busy pin modes (unsupported by bsnes beyond bookkeeping).
pub mod ready_busy_mode {
    pub const ENABLE_TO_LEVEL_MODE: u8 = 0;
    pub const PULSE_ON_WRITE: u8 = 1;
    pub const PULSE_ON_ERASE: u8 = 2;
    pub const DISABLE: u8 = 3;
}

#[derive(savestate::Serializable, Clone, Copy, Debug)]
struct BlockStatus {
    vpp_low: bool,
    queue_full: bool,
    aborted: bool,
    failed: bool,
    locked: bool,
    ready: bool,
}

impl Default for BlockStatus {
    fn default() -> Self {
        Self { vpp_low: false, queue_full: false, aborted: false, failed: false, locked: true, ready: true }
    }
}

impl BlockStatus {
    fn value(&self) -> u8 {
        (self.vpp_low as u8) << 2
            | (self.queue_full as u8) << 3
            | (self.aborted as u8) << 4
            | (self.failed as u8) << 5
            | (!self.locked as u8) << 6
            | (self.ready as u8) << 7
    }
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
struct Block {
    erased: u32,
    locked: bool,
    erasing: bool,
    status: BlockStatus,
}

#[derive(savestate::Serializable, Clone, Copy, Debug)]
struct CompatibleStatus {
    vpp_low: bool,
    write_failed: bool,
    erase_failed: bool,
    erase_suspended: bool,
    ready: bool,
}

impl Default for CompatibleStatus {
    fn default() -> Self {
        Self { vpp_low: false, write_failed: false, erase_failed: false, erase_suspended: false, ready: true }
    }
}

impl CompatibleStatus {
    fn value(&self) -> u8 {
        (self.vpp_low as u8) << 3
            | (self.write_failed as u8) << 4
            | (self.erase_failed as u8) << 5
            | (self.erase_suspended as u8) << 6
            | (self.ready as u8) << 7
    }
}

#[derive(savestate::Serializable, Clone, Copy, Debug)]
struct GlobalStatus {
    page: u8,
    page_ready: bool,
    page_available: bool,
    queue_full: bool,
    sleeping: bool,
    failed: bool,
    suspended: bool,
    ready: bool,
}

impl Default for GlobalStatus {
    fn default() -> Self {
        Self {
            page: 0,
            page_ready: true,
            page_available: true,
            queue_full: false,
            sleeping: false,
            failed: false,
            suspended: false,
            ready: true,
        }
    }
}

impl GlobalStatus {
    fn value(&self) -> u8 {
        self.page
            | (self.page_ready as u8) << 1
            | (self.page_available as u8) << 2
            | (self.queue_full as u8) << 3
            | (self.sleeping as u8) << 4
            | (self.failed as u8) << 5
            | (self.suspended as u8) << 6
            | (self.ready as u8) << 7
    }
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
struct History {
    valid: bool,
    address: u32, // uint24
    data: u8,
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
struct Queue {
    history: [History; 4],
}

impl Queue {
    fn flush(&mut self) {
        self.history = [History::default(); 4];
    }
    fn pop(&mut self) {
        for i in (0..4).rev() {
            if self.history[i].valid {
                self.history[i] = History::default();
                return;
            }
        }
    }
    fn push(&mut self, address: u32, data: u8) {
        for h in self.history.iter_mut() {
            if !h.valid {
                *h = History { valid: true, address: address & 0xffffff, data };
                return;
            }
        }
    }
    fn size(&self) -> usize {
        (0..4).rev().find(|&i| self.history[i].valid).map(|i| i + 1).unwrap_or(0)
    }
    fn address(&self, index: usize) -> u32 {
        if index > 3 || !self.history[index].valid {
            return 0;
        }
        self.history[index].address
    }
    fn data(&self, index: usize) -> u8 {
        if index > 3 || !self.history[index].valid {
            return 0;
        }
        self.history[index].data
    }
}

const BIT_COUNT: u32 = 16;
const BYTE_COUNT: u32 = 1 << BIT_COUNT;

#[derive(savestate::Serializable, Clone)]
pub struct BsMemory {
    pub clock: i64,
    #[savestate(skip)]
    cpu_frequency: u32,

    /// true = MaskROM cassette; false = flash cassette. (bsnes `ROM`, default 1)
    #[savestate(skip)]
    pub rom: bool,
    /// Cassette contents (save this back for flash cassettes).
    pub memory: Vec<u8>,

    pin_writable: bool,

    pub chip_vendor: u16,
    pub chip_device: u16,
    pub chip_serial: u64, // uint48

    page_buffer: [[u8; 256]; 2],
    blocks: [Block; 64],
    compatible: CompatibleStatus,
    global: GlobalStatus,
    mode: u8,
    ready_busy_mode: u8,
    queue: Queue,

    /// Block whose erase yielded in `main()` (bsnes resumes after `step(300'000)`).
    erase_resume: Option<usize>,
    rng: u64,
}

impl Default for BsMemory {
    fn default() -> Self {
        Self::new()
    }
}

impl BsMemory {
    pub const FREQUENCY: u32 = 1_000_000;

    pub fn new() -> Self {
        Self {
            clock: 0,
            cpu_frequency: 21_477_272,
            rom: true,
            memory: Vec::new(),
            pin_writable: false,
            chip_vendor: 0,
            chip_device: 0,
            chip_serial: 0,
            page_buffer: [[0; 256]; 2],
            blocks: [Block::default(); 64],
            compatible: CompatibleStatus::default(),
            global: GlobalStatus::default(),
            mode: mode::FLASH,
            ready_busy_mode: ready_busy_mode::DISABLE,
            queue: Queue::default(),
            erase_resume: None,
            rng: 0x9e37_79b9_7f4a_7c15,
        }
    }

    pub fn frequency(&self) -> u32 {
        Self::FREQUENCY
    }

    pub fn size(&self) -> u32 {
        self.memory.len() as u32
    }

    pub fn writable(&self) -> bool {
        self.pin_writable
    }

    pub fn set_writable(&mut self, writable: bool) {
        self.pin_writable = !self.rom && writable;
    }

    fn block_count(&self) -> u32 {
        self.size() >> BIT_COUNT
    }

    fn block_index(&self, id: u32) -> usize {
        (id & 63 & self.block_count().wrapping_sub(1)) as usize
    }

    fn step(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
    }

    pub fn run<H: Host + ?Sized>(&mut self, _host: &mut H) {
        while self.clock < 0 {
            self.main();
        }
    }

    fn main(&mut self) {
        if let Some(id) = self.erase_resume.take() {
            self.block_erase_finish(id);
            return;
        }

        if self.rom {
            return self.step(1_000_000);
        }

        for id in 0..self.block_count().min(64) as usize {
            if self.blocks[id].erasing {
                // cpu.active() is false inside the BSMemory thread
                self.step(300_000);
                self.erase_resume = Some(id);
                return;
            }
            self.blocks[id].status.ready = true;
        }

        self.compatible.ready = true;
        self.global.ready = true;
        self.step(10_000);
    }

    fn next_random(&mut self) -> u8 {
        // xorshift64*; bsnes uses its own seeded random() here
        let mut x = self.rng;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.rng = x;
        (x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 56) as u8
    }

    /// `BSMemory::load()`: call after `memory`/`rom` are set. Returns false (and
    /// clears `memory`) for flash cassettes of unsupported size. Apply saved
    /// metadata afterwards with [`BsMemory::apply_metadata_bml`].
    pub fn load(&mut self) -> bool {
        if self.rom {
            return true;
        }

        let size = self.size();
        if size != 0x100000 && size != 0x200000 && size != 0x400000 {
            self.memory.clear();
            return false;
        }

        self.chip_vendor = 0x00b0; // Sharp
        if size == 0x100000 {
            self.chip_device = 0x66a8; // LH28F800SU
        }
        if size == 0x200000 {
            self.chip_device = 0x6688; // LH28F016SU
        }
        if size == 0x400000 {
            self.chip_device = 0x6688; // LH28F032SU
        }
        self.chip_serial = 0x00_01_23_45_67_89;

        for p in 0..2 {
            for i in 0..256 {
                self.page_buffer[p][i] = self.next_random();
            }
        }

        for b in self.blocks.iter_mut() {
            b.erased = 1;
            b.locked = true;
        }
        true
    }

    /// Parses bsnes' `metadata.bml` (as written by [`BsMemory::metadata_bml`]).
    pub fn apply_metadata_bml(&mut self, text: &str) {
        fn natural(s: &str) -> u64 {
            let s = s.trim();
            if let Some(h) = s.strip_prefix("0x").or_else(|| s.strip_prefix("$")) {
                u64::from_str_radix(h, 16).unwrap_or(0)
            } else if let Some(b) = s.strip_prefix("0b").or_else(|| s.strip_prefix("%")) {
                u64::from_str_radix(b, 2).unwrap_or(0)
            } else {
                s.parse().unwrap_or(0)
            }
        }
        fn boolean(s: &str) -> bool {
            matches!(s.trim(), "true" | "1" | "")
        }

        let mut in_flash = false;
        let mut block: Option<(Option<u32>, Option<u32>, Option<bool>)> = None;
        let mut blocks = Vec::new();
        for line in text.lines() {
            let indent = line.len() - line.trim_start().len();
            let t = line.trim();
            if t.is_empty() {
                continue;
            }
            let (key, value) = match t.split_once(':') {
                Some((k, v)) => (k.trim(), v.trim()),
                None => (t, ""),
            };
            if indent == 0 {
                if let Some(b) = block.take() {
                    blocks.push(b);
                }
                in_flash = key == "flash";
                continue;
            }
            if !in_flash {
                continue;
            }
            if indent <= 2 {
                if let Some(b) = block.take() {
                    blocks.push(b);
                }
                match key {
                    "vendor" => self.chip_vendor = natural(value) as u16,
                    "device" => self.chip_device = natural(value) as u16,
                    "serial" => self.chip_serial = natural(value) & 0xffff_ffff_ffff,
                    "block" => block = Some((None, None, None)),
                    _ => {}
                }
            } else if let Some(b) = block.as_mut() {
                match key {
                    "id" => b.0 = Some(natural(value) as u32),
                    "erased" => b.1 = Some(natural(value) as u32),
                    "locked" => b.2 = Some(boolean(value)),
                    _ => {}
                }
            }
        }
        if let Some(b) = block.take() {
            blocks.push(b);
        }
        let count = self.block_count();
        for (id, erased, locked) in blocks {
            let Some(id) = id else { continue };
            if id >= count {
                continue;
            }
            let i = self.block_index(id);
            if let Some(e) = erased {
                self.blocks[i].erased = e;
            }
            if let Some(l) = locked {
                self.blocks[i].locked = l;
            }
        }
    }

    /// bsnes `unload()` metadata.bml contents (flash cassettes only; `None` for ROM).
    pub fn metadata_bml(&self) -> Option<String> {
        if self.rom {
            return None;
        }
        let mut m = String::new();
        m.push_str("flash\n");
        m.push_str(&format!("  vendor: 0x{:04x}\n", self.chip_vendor));
        m.push_str(&format!("  device: 0x{:04x}\n", self.chip_device));
        m.push_str(&format!("  serial: 0x{:012x}\n", self.chip_serial));
        for id in 0..self.block_count().min(64) {
            let b = &self.blocks[self.block_index(id)];
            m.push_str("  block\n");
            m.push_str(&format!("    id: {}\n", id));
            m.push_str(&format!("    erased: {}\n", b.erased));
            m.push_str(&format!("    locked: {}\n", b.locked));
        }
        Some(m)
    }

    pub fn unload(&mut self) {
        self.memory.clear();
    }

    pub fn power(&mut self, cpu_frequency: u32) {
        self.cpu_frequency = cpu_frequency;
        self.clock = 0;
        self.erase_resume = None;
        for b in self.blocks.iter_mut() {
            b.erasing = false;
            b.status = BlockStatus::default();
        }
        self.compatible = CompatibleStatus::default();
        self.global = GlobalStatus::default();
        self.mode = mode::FLASH;
        self.ready_busy_mode = ready_busy_mode::DISABLE;
        self.queue.flush();
    }

    // ------------------------------------------------------------- page

    fn page_swap(&mut self) {
        self.global.page ^= 1;
    }
    fn page_read(&self, address: u32) -> u8 {
        self.page_buffer[self.global.page as usize][(address & 0xff) as usize]
    }
    fn page_write(&mut self, address: u32, data: u8) {
        self.page_buffer[self.global.page as usize][(address & 0xff) as usize] = data;
    }

    // ------------------------------------------------------------- blocks

    fn block_read(&self, id: usize, address: u32) -> u8 {
        let address = address & (BYTE_COUNT - 1);
        mem_read(&self.memory, (id as u32) << BIT_COUNT | address)
    }

    fn block_write(&mut self, id: usize, address: u32, data: u8) {
        if !self.writable() && self.blocks[id].status.locked {
            self.blocks[id].status.failed = true;
            return self.failed();
        }
        let address = address & (BYTE_COUNT - 1);
        let a = (id as u32) << BIT_COUNT | address;
        let data = data & mem_read(&self.memory, a);
        mem_write(&mut self.memory, a, data);
    }

    fn block_erase(&mut self, id: usize, cpu_active: bool) {
        if cpu_active {
            self.blocks[id].erasing = true;
            self.blocks[id].status.ready = false;
            self.compatible.ready = false;
            self.global.ready = false;
            return;
        }
        self.step(300_000);
        self.block_erase_finish(id);
    }

    fn block_erase_finish(&mut self, id: usize) {
        self.blocks[id].erasing = false;

        if !self.writable() && self.blocks[id].status.locked {
            return;
        }

        let base = (id as u32) << BIT_COUNT;
        for address in 0..BYTE_COUNT {
            mem_write(&mut self.memory, base | address, 0xff);
        }

        self.blocks[id].erased = self.blocks[id].erased.wrapping_add(1);
        self.blocks[id].locked = false;
        self.blocks[id].status.locked = false;
    }

    fn block_lock(&mut self, id: usize) {
        if !self.writable() {
            self.blocks[id].status.failed = true;
            return self.failed();
        }
        self.blocks[id].locked = true;
        self.blocks[id].status.locked = true;
    }

    fn block_update(&mut self, id: usize) {
        self.blocks[id].status.locked = self.blocks[id].locked;
    }

    fn block_of(&self, address: u32) -> usize {
        self.block_index(address >> BIT_COUNT)
    }

    fn failed(&mut self) {
        self.compatible.write_failed = true;
        self.compatible.erase_failed = true;
        self.global.failed = true;
    }

    // ------------------------------------------------------------- bus

    /// `BSMemory::read` (address is relative to the cassette; mirrored for ROM)
    pub fn read<H: Host + ?Sized>(&mut self, _host: &mut H, address: u32, data: u8) -> u8 {
        if self.size() == 0 {
            return data;
        }
        if self.rom {
            return mem_read(&self.memory, mirror(address, self.size()));
        }

        if self.mode == mode::CHIP {
            if address == 0 {
                return self.chip_vendor as u8;
            }
            if address == 1 {
                return self.chip_device as u8;
            }
            if address & 7 == 2 {
                return 0x63;
            }
            return 0x20;
        }

        if self.mode == mode::PAGE {
            return self.page_read(address);
        }

        if self.mode == mode::COMPATIBLE_STATUS {
            return self.compatible.value();
        }

        if self.mode == mode::EXTENDED_STATUS {
            if address & 0xffff == 0x0002 {
                return self.blocks[self.block_of(address)].status.value();
            }
            if address & 0xffff == 0x0004 {
                return self.global.value();
            }
            return 0x00;
        }

        self.block_read(self.block_of(address), address)
    }

    /// `BSMemory::write`
    pub fn write<H: Host + ?Sized>(&mut self, host: &mut H, address: u32, data: u8) {
        if self.size() == 0 || self.rom {
            return;
        }
        let cpu_active = host.cpu_active();
        self.queue.push(address, data);
        let q = self.queue;
        let cmd = q.data(0);

        macro_rules! need {
            ($n:expr) => {
                if q.size() < $n {
                    return;
                }
            };
        }
        macro_rules! confirm {
            () => {
                if q.data(1) != 0xd0 {
                    self.failed();
                    return self.queue.flush();
                }
            };
        }

        match cmd {
            // write page to flash
            0x0c => {
                need!(3);
                let mut count: u16 = q.data(if q.address(1) & 1 == 0 { 1 } else { 2 }) as u16;
                count |= (q.data(if q.address(1) & 1 == 0 { 2 } else { 1 }) as u16) << 8;
                let mut address = q.address(2);
                loop {
                    let b = self.block_of(address);
                    let v = self.page_read(address);
                    self.block_write(b, address, v);
                    address = address.wrapping_add(1);
                    let c = count;
                    count = count.wrapping_sub(1);
                    if c == 0 {
                        break;
                    }
                }
                self.page_swap();
                self.mode = mode::COMPATIBLE_STATUS;
                self.queue.flush()
            }
            // write byte
            0x10 | 0x40 => {
                need!(2);
                let b = self.block_of(q.address(1));
                self.block_write(b, q.address(1), q.data(1));
                self.mode = mode::COMPATIBLE_STATUS;
                self.queue.flush()
            }
            // erase block
            0x20 => {
                need!(2);
                confirm!();
                let b = self.block_of(q.address(1));
                self.block_erase(b, cpu_active);
                self.mode = mode::COMPATIBLE_STATUS;
                self.queue.flush()
            }
            // write signature, identifier, serial# into page buffer, then swap
            0x38 => {
                need!(2);
                confirm!();
                self.page_write(0x00, 0x4d);
                self.page_write(0x02, 0x50);
                self.page_write(0x04, 0x04);
                let log2 = 31 - (self.size() >> 10).max(1).leading_zeros();
                self.page_write(0x06, 0x10 | (log2 & 15) as u8);
                let s = self.chip_serial;
                self.page_write(0x08, (s >> 40) as u8);
                self.page_write(0x0a, (s >> 32) as u8);
                self.page_write(0x0c, (s >> 24) as u8);
                self.page_write(0x0e, (s >> 16) as u8);
                self.page_write(0x10, (s >> 8) as u8);
                self.page_write(0x12, s as u8);
                self.page_swap();
                self.queue.flush()
            }
            // clear status register
            0x50 => {
                for id in 0..self.block_count().min(64) {
                    let i = self.block_index(id);
                    self.blocks[i].status.vpp_low = false;
                    self.blocks[i].status.failed = false;
                }
                self.compatible.vpp_low = false;
                self.compatible.write_failed = false;
                self.compatible.erase_failed = false;
                self.global.failed = false;
                self.queue.flush()
            }
            0x70 => {
                self.mode = mode::COMPATIBLE_STATUS;
                self.queue.flush()
            }
            0x71 => {
                self.mode = mode::EXTENDED_STATUS;
                self.queue.flush()
            }
            0x72 => {
                self.page_swap();
                self.queue.flush()
            }
            // single load to page buffer
            0x74 => {
                need!(2);
                self.page_write(q.address(1), q.data(1));
                self.queue.flush()
            }
            0x75 => {
                self.mode = mode::PAGE;
                self.queue.flush()
            }
            // lock block
            0x77 => {
                need!(2);
                confirm!();
                let b = self.block_of(q.address(1));
                self.block_lock(b);
                self.queue.flush()
            }
            // abort (unsupported)
            0x80 => {
                self.global.sleeping = true;
                self.queue.flush()
            }
            0x90 => {
                self.mode = mode::CHIP;
                self.queue.flush()
            }
            // update ry/by mode
            0x96 => {
                need!(2);
                match q.data(1) {
                    0x01 => self.ready_busy_mode = ready_busy_mode::ENABLE_TO_LEVEL_MODE,
                    0x02 => self.ready_busy_mode = ready_busy_mode::PULSE_ON_WRITE,
                    0x03 => self.ready_busy_mode = ready_busy_mode::PULSE_ON_ERASE,
                    0x04 => self.ready_busy_mode = ready_busy_mode::DISABLE,
                    _ => {}
                }
                self.queue.flush()
            }
            // upload lock status bits
            0x97 => {
                need!(2);
                confirm!();
                for id in 0..self.block_count().min(64) {
                    let i = self.block_index(id);
                    self.block_update(i);
                }
                self.queue.flush()
            }
            // upload device information (erase cycles per block)
            0x99 => {
                need!(2);
                confirm!();
                self.page_write(0x06, 0x06);
                self.page_write(0x07, 0x00);
                for id in 0..self.block_count().min(64) {
                    // bsnes leaves `uint8 address` uninitialized; we start at 0
                    let mut address: u8 = 0;
                    address = address.wrapping_add(((id & 3) * 0x08) as u8);
                    address = address.wrapping_add(((id >> 2 & 3) * 0x40) as u8);
                    address = address.wrapping_add(((id >> 4 & 1) * 0x20) as u8);
                    address = address.wrapping_add(((id >> 5 & 1) * 0x04) as u8);
                    let erased = 1u32 << 31 | self.blocks[self.block_index(id)].erased;
                    for byte in 0..4u32 {
                        let a = address.wrapping_add(byte as u8) as u32;
                        self.page_write(a, (erased >> (byte * 8)) as u8);
                    }
                }
                self.page_swap();
                self.queue.flush()
            }
            // erase all blocks
            0xa7 => {
                need!(2);
                confirm!();
                for id in 0..self.block_count().min(64) {
                    let i = self.block_index(id);
                    self.block_erase(i, cpu_active);
                }
                self.mode = mode::COMPATIBLE_STATUS;
                self.queue.flush()
            }
            // erase suspend/resume (unsupported)
            0xb0 => {
                need!(2);
                confirm!();
                self.mode = mode::COMPATIBLE_STATUS;
                self.queue.flush()
            }
            // sequential load to page buffer
            0xe0 => {
                need!(4);
                let mut count: u16 = q.data(1) as u16;
                count |= (q.data(2) as u16) << 8;
                self.page_write(q.address(3), q.data(3));
                if count != 0 {
                    count -= 1;
                    self.queue.history[1].data = count as u8;
                    self.queue.history[2].data = (count >> 8) as u8;
                    self.queue.pop()
                } else {
                    self.queue.flush()
                }
            }
            // sleep (unsupported)
            0xf0 => {
                self.global.sleeping = true;
                self.queue.flush()
            }
            // write word
            0xfb => {
                need!(3);
                let mut value: u16 = q.data(if q.address(1) & 1 == 0 { 1 } else { 2 }) as u16;
                value |= (q.data(if q.address(1) & 1 == 0 { 2 } else { 1 }) as u16) << 8;
                let a = q.address(2);
                let b = self.block_of(a);
                self.block_write(b, a, value as u8);
                let b = self.block_of(a ^ 1);
                self.block_write(b, a ^ 1, (value >> 8) as u8);
                self.mode = mode::COMPATIBLE_STATUS;
                self.queue.flush()
            }
            0xff => {
                self.mode = mode::FLASH;
                self.queue.flush()
            }
            _ => self.queue.flush(),
        }
    }
}

impl BsMemory {
    /// bsnes `runToSave` for this thread: a block erase that yielded in `main()` completes
    /// (bsnes resumes the thread to the top of its loop).
    pub fn run_to_save(&mut self) {
        if let Some(id) = self.erase_resume.take() {
            self.block_erase_finish(id);
        }
    }

    /// bsnes `BSMemory::serialize` (save-state layout of C++ bsnes v115): nothing for a mask
    /// ROM cassette (bsnes `ROM`, also the state without a cassette).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        if self.rom {
            return;
        }
        s.constant(Self::FREQUENCY as u64, 4);
        s.u64(&mut self.clock);

        s.bytes(&mut self.memory);

        s.bool(&mut self.pin_writable); //uint1

        s.u16(&mut self.chip_vendor);
        s.u16(&mut self.chip_device);
        s.u64(&mut self.chip_serial); //uint48
        self.chip_serial &= 0xffff_ffff_ffff;

        for page in self.page_buffer.iter_mut() {
            s.bytes(page);
        }

        for (n, block) in self.blocks.iter_mut().enumerate() {
            s.constant(n as u64 & 15, 1); //uint4 id
            s.u32(&mut block.erased);
            s.bool(&mut block.locked);
            s.bool(&mut block.erasing);
            let st = &mut block.status;
            for v in [&mut st.vpp_low, &mut st.queue_full, &mut st.aborted, &mut st.failed, &mut st.locked, &mut st.ready] {
                s.bool(v);
            }
        }

        let c = &mut self.compatible;
        for v in [&mut c.vpp_low, &mut c.write_failed, &mut c.erase_failed, &mut c.erase_suspended, &mut c.ready] {
            s.bool(v);
        }

        let g = &mut self.global;
        s.u8(&mut g.page);
        for v in [&mut g.page_ready, &mut g.page_available, &mut g.queue_full, &mut g.sleeping, &mut g.failed, &mut g.suspended, &mut g.ready] {
            s.bool(v);
        }

        s.u8(&mut self.mode); //uint3
        s.u8(&mut self.ready_busy_mode); //uint2

        for h in self.queue.history.iter_mut() {
            s.bool(&mut h.valid);
            s.u32(&mut h.address); //uint24
            s.u8(&mut h.data);
        }
        if s.loading() {
            self.erase_resume = None;
        }
    }
}
