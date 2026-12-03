//! Port of bsnes `instructions-{read,write,modify,pc,other}.cpp`.
//!
//! Naming: bsnes `instructionBankRead8` -> `bank_read8`, etc. `last_cycle()` is called at
//! exactly the line marked `L` in bsnes. bsnes `r16` by-value parameters become `u16`
//! values; `r16&` parameters become [`Reg`] selectors.

use crate::{set24_b, set24_h, set24_l, set24_w, set_h, set_l, Reg, Registers, Wdc65816};

// ---------------------------------------------------------------------------
// small accessors
// ---------------------------------------------------------------------------

macro_rules! r {
    ($c:ident) => {
        $c.regs_mut()
    };
}

#[inline(always)]
fn w16(v: u32) -> u32 {
    v & 0xffff
}

// ===========================================================================
// instructions-read.cpp
// ===========================================================================

#[inline(always)]
pub fn immediate_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    c.last_cycle();
    let d = c.fetch();
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn immediate_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(c: &mut T, op: F) {
    let d = c.fetch();
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.fetch();
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
fn fetch_v16<T: Wdc65816 + ?Sized>(c: &mut T) -> u32 {
    let d = c.fetch();
    set24_l(&mut r!(c).v, d);
    let d = c.fetch();
    set24_h(&mut r!(c).v, d);
    w16(c.regs().v)
}

#[inline(always)]
fn fetch_v24<T: Wdc65816 + ?Sized>(c: &mut T) -> u32 {
    let d = c.fetch();
    set24_l(&mut r!(c).v, d);
    let d = c.fetch();
    set24_h(&mut r!(c).v, d);
    let d = c.fetch();
    set24_b(&mut r!(c).v, d);
    c.regs().v
}

#[inline(always)]
fn fetch_u8<T: Wdc65816 + ?Sized>(c: &mut T) -> u32 {
    let d = c.fetch();
    set24_l(&mut r!(c).u, d);
    d as u32
}

#[inline(always)]
pub fn bank_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let v = fetch_v16(c);
    c.last_cycle();
    let d = c.read_bank(v + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn bank_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(c: &mut T, op: F) {
    let v = fetch_v16(c);
    let d = c.read_bank(v + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_bank(v + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn bank_read_indexed8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(
    c: &mut T,
    op: F,
    i: u16,
) {
    let v = fetch_v16(c);
    c.idle4(v as u16, (v as u16).wrapping_add(i));
    c.last_cycle();
    let d = c.read_bank(v + i as u32 + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn bank_read_indexed16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
    i: u16,
) {
    let v = fetch_v16(c);
    c.idle4(v as u16, (v as u16).wrapping_add(i));
    let d = c.read_bank(v + i as u32 + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_bank(v + i as u32 + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn long_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F, i: u16) {
    let v = fetch_v24(c);
    c.last_cycle();
    let d = c.read_long(v + i as u32 + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn long_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(c: &mut T, op: F, i: u16) {
    let v = fetch_v24(c);
    let d = c.read_long(v + i as u32 + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_long(v + i as u32 + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn direct_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let u = fetch_u8(c);
    c.idle2();
    c.last_cycle();
    let d = c.read_direct(u + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn direct_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(c: &mut T, op: F) {
    let u = fetch_u8(c);
    c.idle2();
    let d = c.read_direct(u + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_direct(u + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn direct_read_indexed8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(
    c: &mut T,
    op: F,
    i: u16,
) {
    let u = fetch_u8(c);
    c.idle2();
    c.idle();
    c.last_cycle();
    let d = c.read_direct(u + i as u32 + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn direct_read_indexed16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
    i: u16,
) {
    let u = fetch_u8(c);
    c.idle2();
    c.idle();
    let d = c.read_direct(u + i as u32 + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_direct(u + i as u32 + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

/// `U.l = fetch(); idle2(); V.l = readDirect(U.l+0); V.h = readDirect(U.l+1);`
#[inline(always)]
fn direct_pointer<T: Wdc65816 + ?Sized>(c: &mut T) -> u32 {
    let u = fetch_u8(c);
    c.idle2();
    let d = c.read_direct(u + 0);
    set24_l(&mut r!(c).v, d);
    let d = c.read_direct(u + 1);
    set24_h(&mut r!(c).v, d);
    w16(c.regs().v)
}

/// `U.l = fetch(); idle2(); idle(); V.l = readDirectX(U.l+X.w,0); V.h = readDirectX(U.l+X.w,1);`
#[inline(always)]
fn direct_pointer_x<T: Wdc65816 + ?Sized>(c: &mut T) -> u32 {
    let u = fetch_u8(c);
    c.idle2();
    c.idle();
    let x = c.regs().x as u32;
    let d = c.read_direct_x(u + x, 0);
    set24_l(&mut r!(c).v, d);
    let x = c.regs().x as u32;
    let d = c.read_direct_x(u + x, 1);
    set24_h(&mut r!(c).v, d);
    w16(c.regs().v)
}

/// `U.l = fetch(); idle2(); V.l/h/b = readDirectN(U.l+0/1/2);`
#[inline(always)]
fn direct_pointer_long<T: Wdc65816 + ?Sized>(c: &mut T) -> u32 {
    let u = fetch_u8(c);
    c.idle2();
    let d = c.read_direct_n(u + 0);
    set24_l(&mut r!(c).v, d);
    let d = c.read_direct_n(u + 1);
    set24_h(&mut r!(c).v, d);
    let d = c.read_direct_n(u + 2);
    set24_b(&mut r!(c).v, d);
    c.regs().v
}

/// `U.l = fetch(); idle(); V.l = readStack(U.l+0); V.h = readStack(U.l+1); idle();`
#[inline(always)]
fn stack_pointer<T: Wdc65816 + ?Sized>(c: &mut T) -> u32 {
    let u = fetch_u8(c);
    c.idle();
    let d = c.read_stack(u + 0);
    set24_l(&mut r!(c).v, d);
    let d = c.read_stack(u + 1);
    set24_h(&mut r!(c).v, d);
    c.idle();
    w16(c.regs().v)
}

#[inline(always)]
pub fn indirect_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let v = direct_pointer(c);
    c.last_cycle();
    let d = c.read_bank(v + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn indirect_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(c: &mut T, op: F) {
    let v = direct_pointer(c);
    let d = c.read_bank(v + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_bank(v + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn indexed_indirect_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let v = direct_pointer_x(c);
    c.last_cycle();
    let d = c.read_bank(v + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn indexed_indirect_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
) {
    let v = direct_pointer_x(c);
    let d = c.read_bank(v + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_bank(v + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn indirect_indexed_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let v = direct_pointer(c);
    let y = c.regs().y;
    c.idle4(v as u16, (v as u16).wrapping_add(y));
    c.last_cycle();
    let y = c.regs().y as u32;
    let d = c.read_bank(v + y + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn indirect_indexed_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
) {
    let v = direct_pointer(c);
    let y = c.regs().y;
    c.idle4(v as u16, (v as u16).wrapping_add(y));
    let y = c.regs().y as u32;
    let d = c.read_bank(v + y + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_bank(v + y + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn indirect_long_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(
    c: &mut T,
    op: F,
    i: u16,
) {
    let v = direct_pointer_long(c);
    c.last_cycle();
    let d = c.read_long(v + i as u32 + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn indirect_long_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
    i: u16,
) {
    let v = direct_pointer_long(c);
    let d = c.read_long(v + i as u32 + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_long(v + i as u32 + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn stack_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let u = fetch_u8(c);
    c.idle();
    c.last_cycle();
    let d = c.read_stack(u + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn stack_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(c: &mut T, op: F) {
    let u = fetch_u8(c);
    c.idle();
    let d = c.read_stack(u + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_stack(u + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

#[inline(always)]
pub fn indirect_stack_read8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let v = stack_pointer(c);
    c.last_cycle();
    let y = c.regs().y as u32;
    let d = c.read_bank(v + y + 0);
    set24_l(&mut r!(c).w, d);
    op(r!(c), d);
}

#[inline(always)]
pub fn indirect_stack_read16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
) {
    let v = stack_pointer(c);
    let y = c.regs().y as u32;
    let d = c.read_bank(v + y + 0);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read_bank(v + y + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    op(r!(c), w);
}

// ===========================================================================
// instructions-write.cpp
// ===========================================================================

#[inline(always)]
pub fn bank_write8<T: Wdc65816 + ?Sized>(c: &mut T, f: u16) {
    let v = fetch_v16(c);
    c.last_cycle();
    c.write_bank(v + 0, f as u8);
}

#[inline(always)]
pub fn bank_write16<T: Wdc65816 + ?Sized>(c: &mut T, f: u16) {
    let v = fetch_v16(c);
    c.write_bank(v + 0, f as u8);
    c.last_cycle();
    c.write_bank(v + 1, (f >> 8) as u8);
}

#[inline(always)]
pub fn bank_write_indexed8<T: Wdc65816 + ?Sized>(c: &mut T, f: u16, i: u16) {
    let v = fetch_v16(c);
    c.idle();
    c.last_cycle();
    c.write_bank(v + i as u32 + 0, f as u8);
}

#[inline(always)]
pub fn bank_write_indexed16<T: Wdc65816 + ?Sized>(c: &mut T, f: u16, i: u16) {
    let v = fetch_v16(c);
    c.idle();
    c.write_bank(v + i as u32 + 0, f as u8);
    c.last_cycle();
    c.write_bank(v + i as u32 + 1, (f >> 8) as u8);
}

#[inline(always)]
pub fn long_write8<T: Wdc65816 + ?Sized>(c: &mut T, i: u16) {
    let v = fetch_v24(c);
    c.last_cycle();
    let a = c.regs().a;
    c.write_long(v + i as u32 + 0, a as u8);
}

#[inline(always)]
pub fn long_write16<T: Wdc65816 + ?Sized>(c: &mut T, i: u16) {
    let v = fetch_v24(c);
    let a = c.regs().a;
    c.write_long(v + i as u32 + 0, a as u8);
    c.last_cycle();
    let a = c.regs().a;
    c.write_long(v + i as u32 + 1, (a >> 8) as u8);
}

#[inline(always)]
pub fn direct_write8<T: Wdc65816 + ?Sized>(c: &mut T, f: u16) {
    let u = fetch_u8(c);
    c.idle2();
    c.last_cycle();
    c.write_direct(u + 0, f as u8);
}

#[inline(always)]
pub fn direct_write16<T: Wdc65816 + ?Sized>(c: &mut T, f: u16) {
    let u = fetch_u8(c);
    c.idle2();
    c.write_direct(u + 0, f as u8);
    c.last_cycle();
    c.write_direct(u + 1, (f >> 8) as u8);
}

#[inline(always)]
pub fn direct_write_indexed8<T: Wdc65816 + ?Sized>(c: &mut T, f: u16, i: u16) {
    let u = fetch_u8(c);
    c.idle2();
    c.idle();
    c.last_cycle();
    c.write_direct(u + i as u32 + 0, f as u8);
}

#[inline(always)]
pub fn direct_write_indexed16<T: Wdc65816 + ?Sized>(c: &mut T, f: u16, i: u16) {
    let u = fetch_u8(c);
    c.idle2();
    c.idle();
    c.write_direct(u + i as u32 + 0, f as u8);
    c.last_cycle();
    c.write_direct(u + i as u32 + 1, (f >> 8) as u8);
}

#[inline(always)]
pub fn indirect_write8<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = direct_pointer(c);
    c.last_cycle();
    let a = c.regs().a;
    c.write_bank(v + 0, a as u8);
}

#[inline(always)]
pub fn indirect_write16<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = direct_pointer(c);
    let a = c.regs().a;
    c.write_bank(v + 0, a as u8);
    c.last_cycle();
    let a = c.regs().a;
    c.write_bank(v + 1, (a >> 8) as u8);
}

#[inline(always)]
pub fn indexed_indirect_write8<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = direct_pointer_x(c);
    c.last_cycle();
    let a = c.regs().a;
    c.write_bank(v + 0, a as u8);
}

#[inline(always)]
pub fn indexed_indirect_write16<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = direct_pointer_x(c);
    let a = c.regs().a;
    c.write_bank(v + 0, a as u8);
    c.last_cycle();
    let a = c.regs().a;
    c.write_bank(v + 1, (a >> 8) as u8);
}

#[inline(always)]
pub fn indirect_indexed_write8<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = direct_pointer(c);
    c.idle();
    c.last_cycle();
    let r = c.regs();
    let (a, y) = (r.a, r.y as u32);
    c.write_bank(v + y + 0, a as u8);
}

#[inline(always)]
pub fn indirect_indexed_write16<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = direct_pointer(c);
    c.idle();
    let r = c.regs();
    let (a, y) = (r.a, r.y as u32);
    c.write_bank(v + y + 0, a as u8);
    c.last_cycle();
    let r = c.regs();
    let (a, y) = (r.a, r.y as u32);
    c.write_bank(v + y + 1, (a >> 8) as u8);
}

#[inline(always)]
pub fn indirect_long_write8<T: Wdc65816 + ?Sized>(c: &mut T, i: u16) {
    let v = direct_pointer_long(c);
    c.last_cycle();
    let a = c.regs().a;
    c.write_long(v + i as u32 + 0, a as u8);
}

#[inline(always)]
pub fn indirect_long_write16<T: Wdc65816 + ?Sized>(c: &mut T, i: u16) {
    let v = direct_pointer_long(c);
    let a = c.regs().a;
    c.write_long(v + i as u32 + 0, a as u8);
    c.last_cycle();
    let a = c.regs().a;
    c.write_long(v + i as u32 + 1, (a >> 8) as u8);
}

#[inline(always)]
pub fn stack_write8<T: Wdc65816 + ?Sized>(c: &mut T) {
    let u = fetch_u8(c);
    c.idle();
    c.last_cycle();
    let a = c.regs().a;
    c.write_stack(u + 0, a as u8);
}

#[inline(always)]
pub fn stack_write16<T: Wdc65816 + ?Sized>(c: &mut T) {
    let u = fetch_u8(c);
    c.idle();
    let a = c.regs().a;
    c.write_stack(u + 0, a as u8);
    c.last_cycle();
    let a = c.regs().a;
    c.write_stack(u + 1, (a >> 8) as u8);
}

#[inline(always)]
pub fn indirect_stack_write8<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = stack_pointer(c);
    c.last_cycle();
    let r = c.regs();
    let (a, y) = (r.a, r.y as u32);
    c.write_bank(v + y + 0, a as u8);
}

#[inline(always)]
pub fn indirect_stack_write16<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = stack_pointer(c);
    let r = c.regs();
    let (a, y) = (r.a, r.y as u32);
    c.write_bank(v + y + 0, a as u8);
    c.last_cycle();
    let r = c.regs();
    let (a, y) = (r.a, r.y as u32);
    c.write_bank(v + y + 1, (a >> 8) as u8);
}

// ===========================================================================
// instructions-modify.cpp
// ===========================================================================

#[inline(always)]
pub fn implied_modify8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F, m: Reg) {
    c.last_cycle();
    c.idle_irq();
    let r = c.regs_mut();
    let v = op(r, r.reg(m) as u8);
    set_l(r.reg_mut(m), v);
}

#[inline(always)]
pub fn implied_modify16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
    m: Reg,
) {
    c.last_cycle();
    c.idle_irq();
    let r = c.regs_mut();
    let v = op(r, r.reg(m));
    *r.reg_mut(m) = v;
}

#[inline(always)]
pub fn bank_modify8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let v = fetch_v16(c);
    let d = c.read_bank(v + 0);
    set24_l(&mut r!(c).w, d);
    c.idle();
    let d = op(r!(c), d);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    c.write_bank(v + 0, d);
}

#[inline(always)]
pub fn bank_modify16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(c: &mut T, op: F) {
    let v = fetch_v16(c);
    let d = c.read_bank(v + 0);
    set24_l(&mut r!(c).w, d);
    let d = c.read_bank(v + 1);
    set24_h(&mut r!(c).w, d);
    c.idle();
    let w = c.regs().w as u16;
    let w = op(r!(c), w);
    set24_w(&mut r!(c).w, w);
    c.write_bank(v + 1, (w >> 8) as u8);
    c.last_cycle();
    c.write_bank(v + 0, w as u8);
}

#[inline(always)]
pub fn bank_indexed_modify8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let v = fetch_v16(c);
    c.idle();
    let x = c.regs().x as u32;
    let d = c.read_bank(v + x + 0);
    set24_l(&mut r!(c).w, d);
    c.idle();
    let d = op(r!(c), d);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let x = c.regs().x as u32;
    c.write_bank(v + x + 0, d);
}

#[inline(always)]
pub fn bank_indexed_modify16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
) {
    let v = fetch_v16(c);
    c.idle();
    let x = c.regs().x as u32;
    let d = c.read_bank(v + x + 0);
    set24_l(&mut r!(c).w, d);
    let d = c.read_bank(v + x + 1);
    set24_h(&mut r!(c).w, d);
    c.idle();
    let w = c.regs().w as u16;
    let w = op(r!(c), w);
    set24_w(&mut r!(c).w, w);
    let x = c.regs().x as u32;
    c.write_bank(v + x + 1, (w >> 8) as u8);
    c.last_cycle();
    c.write_bank(v + x + 0, w as u8);
}

#[inline(always)]
pub fn direct_modify8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let u = fetch_u8(c);
    c.idle2();
    let d = c.read_direct(u + 0);
    set24_l(&mut r!(c).w, d);
    c.idle();
    let d = op(r!(c), d);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    c.write_direct(u + 0, d);
}

#[inline(always)]
pub fn direct_modify16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(c: &mut T, op: F) {
    let u = fetch_u8(c);
    c.idle2();
    let d = c.read_direct(u + 0);
    set24_l(&mut r!(c).w, d);
    let d = c.read_direct(u + 1);
    set24_h(&mut r!(c).w, d);
    c.idle();
    let w = c.regs().w as u16;
    let w = op(r!(c), w);
    set24_w(&mut r!(c).w, w);
    c.write_direct(u + 1, (w >> 8) as u8);
    c.last_cycle();
    c.write_direct(u + 0, w as u8);
}

#[inline(always)]
pub fn direct_indexed_modify8<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u8) -> u8>(c: &mut T, op: F) {
    let u = fetch_u8(c);
    c.idle2();
    c.idle();
    let x = c.regs().x as u32;
    let d = c.read_direct(u + x + 0);
    set24_l(&mut r!(c).w, d);
    c.idle();
    let d = op(r!(c), d);
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let x = c.regs().x as u32;
    c.write_direct(u + x + 0, d);
}

#[inline(always)]
pub fn direct_indexed_modify16<T: Wdc65816 + ?Sized, F: FnOnce(&mut Registers, u16) -> u16>(
    c: &mut T,
    op: F,
) {
    let u = fetch_u8(c);
    c.idle2();
    c.idle();
    let x = c.regs().x as u32;
    let d = c.read_direct(u + x + 0);
    set24_l(&mut r!(c).w, d);
    let d = c.read_direct(u + x + 1);
    set24_h(&mut r!(c).w, d);
    c.idle();
    let w = c.regs().w as u16;
    let w = op(r!(c), w);
    set24_w(&mut r!(c).w, w);
    let x = c.regs().x as u32;
    c.write_direct(u + x + 1, (w >> 8) as u8);
    c.last_cycle();
    c.write_direct(u + x + 0, w as u8);
}

// ===========================================================================
// instructions-pc.cpp
// ===========================================================================

#[inline(always)]
fn set_pc_w(r: &mut Registers, w: u16) {
    set24_w(&mut r.pc, w);
}

#[inline(always)]
pub fn branch<T: Wdc65816 + ?Sized>(c: &mut T, take: bool) {
    if !take {
        c.last_cycle();
        c.fetch();
    } else {
        let u = c.fetch();
        set24_l(&mut r!(c).u, u);
        let target = c.regs().pc.wrapping_add(u as i8 as i32 as u32) as u16;
        set24_w(&mut r!(c).v, target);
        c.idle6(target);
        c.last_cycle();
        c.idle();
        set_pc_w(r!(c), target);
        c.idle_branch();
    }
}

#[inline(always)]
pub fn branch_long<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).u, d);
    let d = c.fetch();
    set24_h(&mut r!(c).u, d);
    let disp = c.regs().u as u16 as i16;
    let target = c.regs().pc.wrapping_add(disp as i32 as u32) as u16;
    set24_w(&mut r!(c).v, target);
    c.last_cycle();
    c.idle();
    set_pc_w(r!(c), target);
    c.idle_branch();
}

#[inline(always)]
pub fn jump_short<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.fetch();
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    set_pc_w(r!(c), w);
    c.idle_jump();
}

#[inline(always)]
pub fn jump_long<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).v, d);
    let d = c.fetch();
    set24_h(&mut r!(c).v, d);
    c.last_cycle();
    let d = c.fetch();
    set24_b(&mut r!(c).v, d);
    let v = c.regs().v;
    r!(c).pc = v;
    c.idle_jump();
}

#[inline(always)]
pub fn jump_indirect<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = fetch_v16(c);
    let d = c.read(w16(v + 0));
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read(w16(v + 1));
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    set_pc_w(r!(c), w);
    c.idle_jump();
}

#[inline(always)]
pub fn jump_indexed_indirect<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = fetch_v16(c);
    c.idle();
    let r = c.regs();
    let (pb, x) = (r.pc & 0xff0000, r.x as u32);
    let d = c.read(pb | w16(v + x + 0));
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read(pb | w16(v + x + 1));
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    set_pc_w(r!(c), w);
    c.idle_jump();
}

#[inline(always)]
pub fn jump_indirect_long<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).u, d);
    let d = c.fetch();
    set24_h(&mut r!(c).u, d);
    let u = w16(c.regs().u);
    let d = c.read(w16(u + 0));
    set24_l(&mut r!(c).v, d);
    let d = c.read(w16(u + 1));
    set24_h(&mut r!(c).v, d);
    c.last_cycle();
    let d = c.read(w16(u + 2));
    set24_b(&mut r!(c).v, d);
    let v = c.regs().v;
    r!(c).pc = v;
    c.idle_jump();
}

#[inline(always)]
fn pc_dec_w(r: &mut Registers) {
    let w = (r.pc as u16).wrapping_sub(1);
    set24_w(&mut r.pc, w);
}

#[inline(always)]
fn pc_inc_w(r: &mut Registers) {
    let w = (r.pc as u16).wrapping_add(1);
    set24_w(&mut r.pc, w);
}

#[inline(always)]
fn e_stack_page<T: Wdc65816 + ?Sized>(c: &mut T) {
    let r = c.regs_mut();
    if r.e {
        set_h(&mut r.s, 0x01);
    }
}

#[inline(always)]
pub fn call_short<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).w, d);
    let d = c.fetch();
    set24_h(&mut r!(c).w, d);
    c.idle();
    pc_dec_w(r!(c));
    let pc = c.regs().pc;
    c.push((pc >> 8) as u8);
    c.last_cycle();
    c.push(pc as u8);
    let w = c.regs().w as u16;
    set_pc_w(r!(c), w);
    c.idle_jump();
}

#[inline(always)]
pub fn call_long<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).v, d);
    let d = c.fetch();
    set24_h(&mut r!(c).v, d);
    let pb = (c.regs().pc >> 16) as u8;
    c.push_n(pb);
    c.idle();
    let d = c.fetch();
    set24_b(&mut r!(c).v, d);
    pc_dec_w(r!(c));
    let pc = c.regs().pc;
    c.push_n((pc >> 8) as u8);
    c.last_cycle();
    c.push_n(pc as u8);
    let v = c.regs().v;
    r!(c).pc = v;
    e_stack_page(c);
    c.idle_jump();
}

#[inline(always)]
pub fn call_indexed_indirect<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).v, d);
    let pc = c.regs().pc;
    c.push_n((pc >> 8) as u8);
    c.push_n(pc as u8);
    let d = c.fetch();
    set24_h(&mut r!(c).v, d);
    c.idle();
    let r = c.regs();
    let (pb, x, v) = (r.pc & 0xff0000, r.x as u32, w16(r.v));
    let d = c.read(pb | w16(v + x + 0));
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    let d = c.read(pb | w16(v + x + 1));
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w as u16;
    set_pc_w(r!(c), w);
    e_stack_page(c);
    c.idle_jump();
}

/// `E XF = 1, MF = 1; if(XF) X.h = 0x00, Y.h = 0x00;`
#[inline(always)]
fn fix_mx(r: &mut Registers) {
    if r.e {
        r.p.x = true;
        r.p.m = true;
    }
    if r.p.x {
        r.x &= 0x00ff;
        r.y &= 0x00ff;
    }
}

#[inline(always)]
pub fn return_interrupt<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.idle();
    c.idle();
    let p = c.pull();
    {
        let r = r!(c);
        r.p.from_u8(p);
        fix_mx(r);
    }
    let l = c.pull();
    set24_l(&mut r!(c).pc, l);
    if c.regs().e {
        c.last_cycle();
        let h = c.pull();
        set24_h(&mut r!(c).pc, h);
    } else {
        let h = c.pull();
        set24_h(&mut r!(c).pc, h);
        c.last_cycle();
        let b = c.pull();
        set24_b(&mut r!(c).pc, b);
    }
    c.idle_jump();
}

#[inline(always)]
pub fn return_short<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.idle();
    c.idle();
    let d = c.pull();
    set24_l(&mut r!(c).w, d);
    let d = c.pull();
    set24_h(&mut r!(c).w, d);
    c.last_cycle();
    c.idle();
    let w = c.regs().w as u16;
    let r = r!(c);
    set_pc_w(r, w);
    pc_inc_w(r);
    c.idle_jump();
}

#[inline(always)]
pub fn return_long<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.idle();
    c.idle();
    let d = c.pull_n();
    set24_l(&mut r!(c).v, d);
    let d = c.pull_n();
    set24_h(&mut r!(c).v, d);
    c.last_cycle();
    let d = c.pull_n();
    set24_b(&mut r!(c).v, d);
    let r = r!(c);
    r.pc = r.v;
    pc_inc_w(r);
    e_stack_page(c);
    c.idle_jump();
}

// ===========================================================================
// instructions-other.cpp
// ===========================================================================

#[inline(always)]
pub fn bit_immediate8<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    let d = c.fetch();
    let r = r!(c);
    set24_l(&mut r.u, d);
    r.p.z = (d & r.a as u8) == 0;
}

#[inline(always)]
pub fn bit_immediate16<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).u, d);
    c.last_cycle();
    let d = c.fetch();
    let r = r!(c);
    set24_h(&mut r.u, d);
    r.p.z = (r.u as u16 & r.a) == 0;
}

#[inline(always)]
pub fn no_operation<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    c.idle_irq();
}

#[inline(always)]
pub fn prefix<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    c.fetch();
}

#[inline(always)]
pub fn exchange_ba<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.idle();
    c.last_cycle();
    c.idle();
    let r = r!(c);
    r.a = r.a.rotate_left(8);
    r.p.z = r.a as u8 == 0;
    r.p.n = r.a & 0x80 != 0;
}

/// Shared part of MVN/MVP up to and including the data transfer and first idle.
#[inline(always)]
fn block_move_transfer<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_b(&mut r!(c).u, d);
    let s = c.fetch();
    set24_b(&mut r!(c).v, s);
    r!(c).b = d;
    let x = c.regs().x as u32;
    let data = c.read((s as u32) << 16 | x);
    set24_l(&mut r!(c).w, data);
    let y = c.regs().y as u32;
    c.write((d as u32) << 16 | y, data);
    c.idle();
}

#[inline(always)]
fn block_move_finish<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    c.idle();
    let r = r!(c);
    let a = r.a;
    r.a = a.wrapping_sub(1);
    if a != 0 {
        let w = (r.pc as u16).wrapping_sub(3);
        set24_w(&mut r.pc, w);
    }
}

#[inline(always)]
pub fn block_move8<T: Wdc65816 + ?Sized>(c: &mut T, adjust: i8) {
    block_move_transfer(c);
    {
        let r = r!(c);
        let x = (r.x as u8).wrapping_add(adjust as u8);
        set_l(&mut r.x, x);
        let y = (r.y as u8).wrapping_add(adjust as u8);
        set_l(&mut r.y, y);
    }
    block_move_finish(c);
}

#[inline(always)]
pub fn block_move16<T: Wdc65816 + ?Sized>(c: &mut T, adjust: i8) {
    block_move_transfer(c);
    {
        let r = r!(c);
        r.x = r.x.wrapping_add(adjust as i16 as u16);
        r.y = r.y.wrapping_add(adjust as i16 as u16);
    }
    block_move_finish(c);
}

/// BRK / COP.
#[inline(always)]
pub fn interrupt<T: Wdc65816 + ?Sized>(c: &mut T, vector: u16) {
    c.fetch();
    if !c.regs().e {
        let b = (c.regs().pc >> 16) as u8;
        c.push(b);
    }
    let h = (c.regs().pc >> 8) as u8;
    c.push(h);
    let l = c.regs().pc as u8;
    c.push(l);
    let p = c.regs().p.to_u8();
    c.push(p);
    {
        let r = r!(c);
        r.p.i = true;
        r.p.d = false;
    }
    let vector = vector as u32;
    let lo = c.read(vector + 0);
    set24_l(&mut r!(c).pc, lo);
    c.last_cycle();
    let hi = c.read(vector + 1);
    set24_h(&mut r!(c).pc, hi);
    set24_b(&mut r!(c).pc, 0x00);
}

pub fn stop<T: Wdc65816 + ?Sized>(c: &mut T) {
    r!(c).stp = true;
    while c.regs().stp && !c.synchronizing() {
        c.last_cycle();
        c.idle();
    }
}

pub fn wait<T: Wdc65816 + ?Sized>(c: &mut T) {
    r!(c).wai = true;
    while c.regs().wai && !c.synchronizing() {
        c.last_cycle();
        c.idle();
    }
    // Rust port: the system leaves the CPU loop at frame boundaries via synchronizing()
    // (bsnes yields its coroutine inside idle() instead). If we left while still waiting,
    // the trailing idle runs when WAI resumes, keeping timing identical to bsnes.
    if !c.regs().wai {
        c.idle();
    }
}

#[inline(always)]
pub fn exchange_ce<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    c.idle_irq();
    let r = r!(c);
    std::mem::swap(&mut r.p.c, &mut r.e);
    if r.e {
        r.p.x = true;
        r.p.m = true;
        r.x &= 0x00ff;
        r.y &= 0x00ff;
        set_h(&mut r.s, 0x01);
    }
}

/// Flag selector for SEC/CLC/SEI/CLI/SED/CLD/CLV.
#[derive(Clone, Copy)]
pub enum Flag {
    C,
    I,
    D,
    V,
}

#[inline(always)]
fn flag_mut(r: &mut Registers, f: Flag) -> &mut bool {
    match f {
        Flag::C => &mut r.p.c,
        Flag::I => &mut r.p.i,
        Flag::D => &mut r.p.d,
        Flag::V => &mut r.p.v,
    }
}

#[inline(always)]
pub fn set_flag<T: Wdc65816 + ?Sized>(c: &mut T, f: Flag) {
    c.last_cycle();
    c.idle_irq();
    *flag_mut(r!(c), f) = true;
}

#[inline(always)]
pub fn clear_flag<T: Wdc65816 + ?Sized>(c: &mut T, f: Flag) {
    c.last_cycle();
    c.idle_irq();
    *flag_mut(r!(c), f) = false;
}

#[inline(always)]
pub fn reset_p<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    c.idle();
    let r = r!(c);
    let p = r.p.to_u8() & !d;
    r.p.from_u8(p);
    fix_mx(r);
}

#[inline(always)]
pub fn set_p<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).w, d);
    c.last_cycle();
    c.idle();
    let r = r!(c);
    let p = r.p.to_u8() | d;
    r.p.from_u8(p);
    fix_mx(r);
}

#[inline(always)]
pub fn transfer8<T: Wdc65816 + ?Sized>(c: &mut T, f: Reg, t: Reg) {
    c.last_cycle();
    c.idle_irq();
    let r = r!(c);
    let v = r.reg(f) as u8;
    set_l(r.reg_mut(t), v);
    r.p.z = v == 0;
    r.p.n = v & 0x80 != 0;
}

#[inline(always)]
pub fn transfer16<T: Wdc65816 + ?Sized>(c: &mut T, f: Reg, t: Reg) {
    c.last_cycle();
    c.idle_irq();
    let r = r!(c);
    let v = r.reg(f);
    *r.reg_mut(t) = v;
    r.p.z = v == 0;
    r.p.n = v & 0x8000 != 0;
}

#[inline(always)]
pub fn transfer_cs<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    c.idle_irq();
    let r = r!(c);
    r.s = r.a;
    if r.e {
        set_h(&mut r.s, 0x01);
    }
}

#[inline(always)]
pub fn transfer_sx8<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    c.idle_irq();
    let r = r!(c);
    let v = r.s as u8;
    set_l(&mut r.x, v);
    r.p.z = v == 0;
    r.p.n = v & 0x80 != 0;
}

#[inline(always)]
pub fn transfer_sx16<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    c.idle_irq();
    let r = r!(c);
    r.x = r.s;
    r.p.z = r.x == 0;
    r.p.n = r.x & 0x8000 != 0;
}

#[inline(always)]
pub fn transfer_xs<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.last_cycle();
    c.idle_irq();
    let r = r!(c);
    if r.e {
        let v = r.x as u8;
        set_l(&mut r.s, v);
    } else {
        r.s = r.x;
    }
}

#[inline(always)]
pub fn push8<T: Wdc65816 + ?Sized>(c: &mut T, f: u16) {
    c.idle();
    c.last_cycle();
    c.push(f as u8);
}

#[inline(always)]
pub fn push16<T: Wdc65816 + ?Sized>(c: &mut T, f: u16) {
    c.idle();
    c.push((f >> 8) as u8);
    c.last_cycle();
    c.push(f as u8);
}

#[inline(always)]
pub fn push_d<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.idle();
    let d = c.regs().d;
    c.push_n((d >> 8) as u8);
    c.last_cycle();
    c.push_n(d as u8);
    e_stack_page(c);
}

#[inline(always)]
pub fn pull8<T: Wdc65816 + ?Sized>(c: &mut T, t: Reg) {
    c.idle();
    c.idle();
    c.last_cycle();
    let v = c.pull();
    let r = r!(c);
    set_l(r.reg_mut(t), v);
    r.p.z = v == 0;
    r.p.n = v & 0x80 != 0;
}

#[inline(always)]
pub fn pull16<T: Wdc65816 + ?Sized>(c: &mut T, t: Reg) {
    c.idle();
    c.idle();
    let l = c.pull();
    set_l(r!(c).reg_mut(t), l);
    c.last_cycle();
    let h = c.pull();
    let r = r!(c);
    set_h(r.reg_mut(t), h);
    let v = r.reg(t);
    r.p.z = v == 0;
    r.p.n = v & 0x8000 != 0;
}

#[inline(always)]
pub fn pull_d<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.idle();
    c.idle();
    let l = c.pull_n();
    set_l(&mut r!(c).d, l);
    c.last_cycle();
    let h = c.pull_n();
    let r = r!(c);
    set_h(&mut r.d, h);
    r.p.z = r.d == 0;
    r.p.n = r.d & 0x8000 != 0;
    e_stack_page(c);
}

#[inline(always)]
pub fn pull_b<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.idle();
    c.idle();
    c.last_cycle();
    let b = c.pull_n();
    let r = r!(c);
    r.b = b;
    r.p.z = b == 0;
    r.p.n = b & 0x80 != 0;
    e_stack_page(c);
}

#[inline(always)]
pub fn pull_p<T: Wdc65816 + ?Sized>(c: &mut T) {
    c.idle();
    c.idle();
    c.last_cycle();
    let p = c.pull();
    let r = r!(c);
    r.p.from_u8(p);
    fix_mx(r);
}

#[inline(always)]
pub fn push_effective_address<T: Wdc65816 + ?Sized>(c: &mut T) {
    let d = c.fetch();
    set24_l(&mut r!(c).w, d);
    let d = c.fetch();
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w;
    c.push_n((w >> 8) as u8);
    c.last_cycle();
    c.push_n(w as u8);
    e_stack_page(c);
}

#[inline(always)]
pub fn push_effective_indirect_address<T: Wdc65816 + ?Sized>(c: &mut T) {
    let u = fetch_u8(c);
    c.idle2();
    let d = c.read_direct_n(u + 0);
    set24_l(&mut r!(c).w, d);
    let d = c.read_direct_n(u + 1);
    set24_h(&mut r!(c).w, d);
    let w = c.regs().w;
    c.push_n((w >> 8) as u8);
    c.last_cycle();
    c.push_n(w as u8);
    e_stack_page(c);
}

#[inline(always)]
pub fn push_effective_relative_address<T: Wdc65816 + ?Sized>(c: &mut T) {
    let v = fetch_v16(c);
    c.idle();
    let w = c.regs().pc.wrapping_add(v as u16 as i16 as i32 as u32) as u16;
    set24_w(&mut r!(c).w, w);
    c.push_n((w >> 8) as u8);
    c.last_cycle();
    c.push_n(w as u8);
    e_stack_page(c);
}
