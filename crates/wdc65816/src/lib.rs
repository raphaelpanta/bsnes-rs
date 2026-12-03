//! WDC 65C816 CPU core (port of bsnes `processor/wdc65816`).
//!
//! Used by the Ricoh 5A22 (SNES main CPU) and the Nintendo SA-1.
//!
//! The C++ class `WDC65816` with virtual methods is mirrored by the [`Wdc65816`] trait:
//! the system implements the bus-level required methods (`idle`, `read`, `write`,
//! `last_cycle`, `interrupt_pending`, ...) and gets the whole CPU core as provided
//! methods. Everything is statically dispatched (monomorphized per implementor).
//!
//! The core is a faithful cycle-for-cycle port: each `read`/`write`/`idle` call happens in
//! exactly the same order and under the same conditions as in bsnes, and `last_cycle()` is
//! invoked at the same position (immediately before the final bus cycle of each opcode).

mod alu;
mod disassembler;
mod dispatch;
mod instructions;

pub use alu::*;

/// Processor status register (P).
#[derive(savestate::Serializable, Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Flags {
    /// carry
    pub c: bool,
    /// zero
    pub z: bool,
    /// interrupt disable
    pub i: bool,
    /// decimal mode
    pub d: bool,
    /// index register mode (1 = 8-bit)
    pub x: bool,
    /// accumulator mode (1 = 8-bit)
    pub m: bool,
    /// overflow
    pub v: bool,
    /// negative
    pub n: bool,
}

impl Flags {
    #[inline(always)]
    pub fn to_u8(&self) -> u8 {
        (self.c as u8)
            | (self.z as u8) << 1
            | (self.i as u8) << 2
            | (self.d as u8) << 3
            | (self.x as u8) << 4
            | (self.m as u8) << 5
            | (self.v as u8) << 6
            | (self.n as u8) << 7
    }

    #[inline(always)]
    pub fn from_u8(&mut self, v: u8) {
        self.c = v & 0x01 != 0;
        self.z = v & 0x02 != 0;
        self.i = v & 0x04 != 0;
        self.d = v & 0x08 != 0;
        self.x = v & 0x10 != 0;
        self.m = v & 0x20 != 0;
        self.v = v & 0x40 != 0;
        self.n = v & 0x80 != 0;
    }
}

/// CPU registers (bsnes `WDC65816::Registers`).
///
/// bsnes `r16` registers are plain `u16` here; `r24` registers (`pc`, `u`, `v`, `w`) are
/// `u32` values that always hold a 24-bit quantity (bits 24..31 are always zero).
#[derive(savestate::Serializable, Clone, Default, Debug, PartialEq, Eq)]
pub struct Registers {
    /// 24-bit program counter: bank in bits 16-23 (bsnes `r.pc.b`), offset in bits 0-15.
    pub pc: u32,
    pub a: u16,
    pub x: u16,
    pub y: u16,
    /// zero register (always 0; used by STZ)
    pub z: u16,
    pub s: u16,
    pub d: u16,
    /// data bank register
    pub b: u8,
    pub p: Flags,

    /// emulation mode
    pub e: bool,
    /// IRQ pin (0 = low, 1 = trigger)
    pub irq: bool,
    /// raised during WAI, cleared after interrupt triggered
    pub wai: bool,
    /// raised during STP, never cleared (except by reset)
    pub stp: bool,

    /// interrupt vector address
    pub vector: u16,
    /// memory address register (24-bit). Not touched by the core; for the system bus.
    pub mar: u32,
    /// memory data register (open bus). Not touched by the core; for the system bus.
    pub mdr: u8,

    /// temporary register (24-bit)
    pub u: u32,
    /// temporary register (24-bit)
    pub v: u32,
    /// temporary register (24-bit)
    pub w: u32,
}

/// Selects a 16-bit register for instructions that write to a register by reference
/// (bsnes `r16&` parameters).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reg {
    A,
    X,
    Y,
    S,
    D,
}

impl Registers {
    #[inline(always)]
    pub fn reg(&self, r: Reg) -> u16 {
        match r {
            Reg::A => self.a,
            Reg::X => self.x,
            Reg::Y => self.y,
            Reg::S => self.s,
            Reg::D => self.d,
        }
    }

    #[inline(always)]
    pub fn reg_mut(&mut self, r: Reg) -> &mut u16 {
        match r {
            Reg::A => &mut self.a,
            Reg::X => &mut self.x,
            Reg::Y => &mut self.y,
            Reg::S => &mut self.s,
            Reg::D => &mut self.d,
        }
    }

    /// Size of the serialized register block in bytes.
    pub const SERIALIZED_SIZE: usize = 3 + 2 * 6 + 1 + 8 + 4 + 2 + 3 + 1 + 3 * 3;

    /// Serializes in the same field order as bsnes `WDC65816::serialize`.
    pub fn serialize(&self, out: &mut Vec<u8>) {
        let p24 = |out: &mut Vec<u8>, v: u32| out.extend_from_slice(&v.to_le_bytes()[..3]);
        p24(out, self.pc);
        for v in [self.a, self.x, self.y, self.z, self.s, self.d] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.push(self.b);
        let p = &self.p;
        for f in [p.c, p.z, p.i, p.d, p.x, p.m, p.v, p.n] {
            out.push(f as u8);
        }
        for f in [self.e, self.irq, self.wai, self.stp] {
            out.push(f as u8);
        }
        out.extend_from_slice(&self.vector.to_le_bytes());
        p24(out, self.mar);
        out.push(self.mdr);
        p24(out, self.u);
        p24(out, self.v);
        p24(out, self.w);
    }

    /// Inverse of [`Registers::serialize`]. Returns the number of bytes consumed,
    /// or `None` if `data` is too short.
    pub fn deserialize(&mut self, data: &[u8]) -> Option<usize> {
        if data.len() < Self::SERIALIZED_SIZE {
            return None;
        }
        let mut i = 0usize;
        let g24 = |i: &mut usize| {
            let v = data[*i] as u32 | (data[*i + 1] as u32) << 8 | (data[*i + 2] as u32) << 16;
            *i += 3;
            v
        };
        self.pc = g24(&mut i);
        let g16 = |i: &mut usize| {
            let v = u16::from_le_bytes([data[*i], data[*i + 1]]);
            *i += 2;
            v
        };
        self.a = g16(&mut i);
        self.x = g16(&mut i);
        self.y = g16(&mut i);
        self.z = g16(&mut i);
        self.s = g16(&mut i);
        self.d = g16(&mut i);
        self.b = data[i];
        i += 1;
        let gb = |i: &mut usize| {
            let v = data[*i] != 0;
            *i += 1;
            v
        };
        self.p.c = gb(&mut i);
        self.p.z = gb(&mut i);
        self.p.i = gb(&mut i);
        self.p.d = gb(&mut i);
        self.p.x = gb(&mut i);
        self.p.m = gb(&mut i);
        self.p.v = gb(&mut i);
        self.p.n = gb(&mut i);
        self.e = gb(&mut i);
        self.irq = gb(&mut i);
        self.wai = gb(&mut i);
        self.stp = gb(&mut i);
        self.vector = u16::from_le_bytes([data[i], data[i + 1]]);
        i += 2;
        self.mar = g24(&mut i);
        self.mdr = data[i];
        i += 1;
        self.u = g24(&mut i);
        self.v = g24(&mut i);
        self.w = g24(&mut i);
        Some(i)
    }
}

// ---------------------------------------------------------------------------
// r16 / r24 byte-lane helpers (bsnes unions)
// ---------------------------------------------------------------------------

#[inline(always)]
pub(crate) fn set_l(r: &mut u16, v: u8) {
    *r = (*r & 0xff00) | v as u16;
}
#[inline(always)]
pub(crate) fn set_h(r: &mut u16, v: u8) {
    *r = (*r & 0x00ff) | (v as u16) << 8;
}
#[inline(always)]
pub(crate) fn set24_l(r: &mut u32, v: u8) {
    *r = (*r & 0xffff00) | v as u32;
}
#[inline(always)]
pub(crate) fn set24_h(r: &mut u32, v: u8) {
    *r = (*r & 0xff00ff) | (v as u32) << 8;
}
#[inline(always)]
pub(crate) fn set24_b(r: &mut u32, v: u8) {
    *r = (*r & 0x00ffff) | (v as u32) << 16;
}
#[inline(always)]
pub(crate) fn set24_w(r: &mut u32, v: u16) {
    *r = (*r & 0xff0000) | v as u32;
}

/// The WDC 65C816 core. See the crate documentation.
///
/// Required methods are the bus interface supplied by the system; all provided methods are
/// the bsnes core and normally should not be overridden, with the exception of
/// [`Wdc65816::interrupt`] (virtual in bsnes; the SA-1 overrides it).
pub trait Wdc65816 {
    fn regs(&self) -> &Registers;
    fn regs_mut(&mut self) -> &mut Registers;

    // ---- required (system) -------------------------------------------------
    fn idle(&mut self);
    fn idle_branch(&mut self) {}
    fn idle_jump(&mut self) {}
    fn read(&mut self, addr: u32) -> u8;
    fn write(&mut self, addr: u32, data: u8);
    fn last_cycle(&mut self);
    fn interrupt_pending(&self) -> bool;
    fn synchronizing(&self) -> bool {
        false
    }
    fn read_disassembler(&mut self, _addr: u32) -> u8 {
        0
    }

    // ---- wdc65816.hpp inline accessors -------------------------------------
    #[inline(always)]
    fn irq(&self) -> bool {
        self.regs().irq
    }
    #[inline(always)]
    fn set_irq(&mut self, line: bool) {
        self.regs_mut().irq = line;
    }

    // ---- wdc65816.cpp --------------------------------------------------------
    fn power(&mut self) {
        let r = self.regs_mut();
        r.pc = 0x000000;
        r.a = 0x0000;
        r.x = 0x0000;
        r.y = 0x0000;
        r.s = 0x01ff;
        r.d = 0x0000;
        r.b = 0x00;
        r.p.from_u8(0x34);
        r.e = true;

        r.irq = false;
        r.wai = false;
        r.stp = false;
        r.mar = 0x000000;
        r.mdr = 0x00;

        r.vector = 0xfffc; // reset vector address
    }

    // ---- instruction.cpp -----------------------------------------------------

    /// Fetch and execute one opcode.
    #[inline]
    fn instruction(&mut self) {
        dispatch::instruction(self);
    }

    /// Hardware interrupt entry (bsnes `WDC65816::interrupt`, virtual).
    /// Uses `regs().vector` as the vector address.
    fn interrupt(&mut self) {
        let pc = self.regs().pc;
        self.read(pc);
        self.idle();
        if !self.regs().e {
            let b = (self.regs().pc >> 16) as u8;
            self.push(b);
        }
        let h = (self.regs().pc >> 8) as u8;
        self.push(h);
        let l = self.regs().pc as u8;
        self.push(l);
        let p = {
            let r = self.regs();
            if r.e {
                r.p.to_u8() & !0x10
            } else {
                r.p.to_u8()
            }
        };
        self.push(p);
        {
            let r = self.regs_mut();
            r.p.i = true;
            r.p.d = false;
        }
        let vector = self.regs().vector as u32;
        let lo = self.read(vector + 0);
        set24_l(&mut self.regs_mut().pc, lo);
        self.last_cycle();
        let hi = self.read(vector + 1);
        set24_h(&mut self.regs_mut().pc, hi);
        set24_b(&mut self.regs_mut().pc, 0x00);
        self.idle_jump();
    }

    /// WAI (also called directly by the system while `regs().wai` is set).
    #[inline]
    fn instruction_wait(&mut self) {
        instructions::wait(self);
    }

    /// STP (also called directly by the system while `regs().stp` is set).
    #[inline]
    fn instruction_stop(&mut self) {
        instructions::stop(self);
    }

    // ---- disassembler.cpp ----------------------------------------------------

    /// Disassemble at the current PC with current E/M/X.
    fn disassemble_current(&mut self) -> String {
        let r = self.regs();
        let (pc, e, m, x) = (r.pc, r.e, r.p.m, r.p.x);
        self.disassemble(pc, e, m, x)
    }

    fn disassemble(&mut self, pc: u32, e: bool, m: bool, x: bool) -> String {
        disassembler::disassemble(self, pc, e, m, x)
    }

    // ---- memory.cpp ------------------------------------------------------------

    /// Immediate, 2-cycle opcodes with an idle cycle turn it into a bus read
    /// when an IRQ is to be triggered immediately after opcode completion.
    #[inline(always)]
    fn idle_irq(&mut self) {
        if self.interrupt_pending() {
            // modify I/O cycle to bus read cycle, do not increment PC
            let pc = self.regs().pc;
            self.read(pc);
        } else {
            self.idle();
        }
    }

    #[inline(always)]
    fn idle2(&mut self) {
        if self.regs().d as u8 != 0 {
            self.idle();
        }
    }

    #[inline(always)]
    fn idle4(&mut self, x: u16, y: u16) {
        if !self.regs().p.x || x >> 8 != y >> 8 {
            self.idle();
        }
    }

    #[inline(always)]
    fn idle6(&mut self, address: u16) {
        let r = self.regs();
        if r.e && (r.pc >> 8) as u8 != (address >> 8) as u8 {
            self.idle();
        }
    }

    #[inline(always)]
    fn fetch(&mut self) -> u8 {
        let r = self.regs_mut();
        let pc = r.pc;
        r.pc = (pc & 0xff0000) | (pc.wrapping_add(1) & 0xffff);
        self.read(pc)
    }

    #[inline(always)]
    fn pull(&mut self) -> u8 {
        let r = self.regs_mut();
        if r.e {
            let l = (r.s as u8).wrapping_add(1);
            set_l(&mut r.s, l);
        } else {
            r.s = r.s.wrapping_add(1);
        }
        let s = r.s as u32;
        self.read(s)
    }

    #[inline]
    fn push(&mut self, data: u8) {
        let s = self.regs().s as u32;
        self.write(s, data);
        let r = self.regs_mut();
        if r.e {
            let l = (r.s as u8).wrapping_sub(1);
            set_l(&mut r.s, l);
        } else {
            r.s = r.s.wrapping_sub(1);
        }
    }

    #[inline(always)]
    fn pull_n(&mut self) -> u8 {
        let r = self.regs_mut();
        r.s = r.s.wrapping_add(1);
        let s = r.s as u32;
        self.read(s)
    }

    #[inline(always)]
    fn push_n(&mut self, data: u8) {
        let r = self.regs_mut();
        let s = r.s;
        r.s = s.wrapping_sub(1);
        self.write(s as u32, data);
    }

    #[inline(always)]
    fn read_direct(&mut self, address: u32) -> u8 {
        let r = self.regs();
        let d = r.d as u32;
        if r.e && d & 0xff == 0 {
            return self.read(d | (address & 0xff));
        }
        self.read(d.wrapping_add(address) & 0xffff)
    }

    #[inline(always)]
    fn write_direct(&mut self, address: u32, data: u8) {
        let r = self.regs();
        let d = r.d as u32;
        if r.e && d & 0xff == 0 {
            return self.write(d | (address & 0xff), data);
        }
        self.write(d.wrapping_add(address) & 0xffff, data);
    }

    /// The (direct,X) addressing mode has a bug in which the high byte is wrapped within
    /// the page if E = 1 and D&0xFF != 0.
    #[inline(always)]
    fn read_direct_x(&mut self, address: u32, offset: u32) -> u8 {
        let r = self.regs();
        let d = r.d as u32;
        if r.e && d & 0xff != 0 {
            let base = d.wrapping_add(address);
            self.read((base & 0xffff00) | (base.wrapping_add(offset) & 0xff))
        } else {
            self.read_direct(address.wrapping_add(offset))
        }
    }

    #[inline(always)]
    fn read_direct_n(&mut self, address: u32) -> u8 {
        let d = self.regs().d as u32;
        self.read(d.wrapping_add(address) & 0xffff)
    }

    #[inline(always)]
    fn read_bank(&mut self, address: u32) -> u8 {
        let b = self.regs().b as u32;
        self.read(((b << 16).wrapping_add(address)) & 0xffffff)
    }

    #[inline(always)]
    fn write_bank(&mut self, address: u32, data: u8) {
        let b = self.regs().b as u32;
        self.write(((b << 16).wrapping_add(address)) & 0xffffff, data);
    }

    #[inline(always)]
    fn read_long(&mut self, address: u32) -> u8 {
        self.read(address & 0xffffff)
    }

    #[inline(always)]
    fn write_long(&mut self, address: u32, data: u8) {
        self.write(address & 0xffffff, data);
    }

    #[inline(always)]
    fn read_stack(&mut self, address: u32) -> u8 {
        let s = self.regs().s as u32;
        self.read(s.wrapping_add(address) & 0xffff)
    }

    #[inline(always)]
    fn write_stack(&mut self, address: u32, data: u8) {
        let s = self.regs().s as u32;
        self.write(s.wrapping_add(address) & 0xffff, data);
    }
}
