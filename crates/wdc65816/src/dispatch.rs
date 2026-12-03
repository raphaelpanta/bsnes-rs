//! Port of bsnes `instruction.cpp` / `instruction.hpp` (opcode dispatch).
//!
//! bsnes generates four switch tables (M x X) from a template; here one `match` is used and
//! each M- or X-dependent arm picks its 8/16-bit variant with the flag sampled before the
//! opcode fetch (exactly as bsnes selects the table before calling `fetch()`).

use crate::alu::*;
use crate::instructions as i;
use crate::instructions::Flag;
use crate::{Reg, Wdc65816};

/// `opM`: pick the 8-bit variant when M=1.
macro_rules! m {
    ($mf:ident, $e8:expr, $e16:expr) => {
        if $mf {
            $e8
        } else {
            $e16
        }
    };
}
/// `opX`: pick the 8-bit variant when X=1.
macro_rules! x {
    ($xf:ident, $e8:expr, $e16:expr) => {
        if $xf {
            $e8
        } else {
            $e16
        }
    };
}

#[inline(always)]
pub(crate) fn instruction<T: Wdc65816 + ?Sized>(c: &mut T) {
    let mf = c.regs().p.m;
    let xf = c.regs().p.x;
    let opcode = c.fetch();
    // by-value r16 operands (evaluated at call time in bsnes; fetch() does not alter them)
    let (ra, rx, ry, rz) = {
        let r = c.regs();
        (r.a, r.x, r.y, r.z)
    };
    match opcode {
        0x00 => {
            let v = if c.regs().e { 0xfffe } else { 0xffe6 }; // emulation mode lacks BRK vector; uses IRQ vector instead
            i::interrupt(c, v)
        }
        0x01 => m!(mf, i::indexed_indirect_read8(c, alu_ora8), i::indexed_indirect_read16(c, alu_ora16)),
        0x02 => {
            let v = if c.regs().e { 0xfff4 } else { 0xffe4 };
            i::interrupt(c, v)
        }
        0x03 => m!(mf, i::stack_read8(c, alu_ora8), i::stack_read16(c, alu_ora16)),
        0x04 => m!(mf, i::direct_modify8(c, alu_tsb8), i::direct_modify16(c, alu_tsb16)),
        0x05 => m!(mf, i::direct_read8(c, alu_ora8), i::direct_read16(c, alu_ora16)),
        0x06 => m!(mf, i::direct_modify8(c, alu_asl8), i::direct_modify16(c, alu_asl16)),
        0x07 => m!(mf, i::indirect_long_read8(c, alu_ora8, 0), i::indirect_long_read16(c, alu_ora16, 0)),
        0x08 => {
            let p = c.regs().p.to_u8() as u16;
            i::push8(c, p)
        }
        0x09 => m!(mf, i::immediate_read8(c, alu_ora8), i::immediate_read16(c, alu_ora16)),
        0x0a => m!(mf, i::implied_modify8(c, alu_asl8, Reg::A), i::implied_modify16(c, alu_asl16, Reg::A)),
        0x0b => i::push_d(c),
        0x0c => m!(mf, i::bank_modify8(c, alu_tsb8), i::bank_modify16(c, alu_tsb16)),
        0x0d => m!(mf, i::bank_read8(c, alu_ora8), i::bank_read16(c, alu_ora16)),
        0x0e => m!(mf, i::bank_modify8(c, alu_asl8), i::bank_modify16(c, alu_asl16)),
        0x0f => m!(mf, i::long_read8(c, alu_ora8, 0), i::long_read16(c, alu_ora16, 0)),
        0x10 => {
            let t = !c.regs().p.n;
            i::branch(c, t)
        }
        0x11 => m!(mf, i::indirect_indexed_read8(c, alu_ora8), i::indirect_indexed_read16(c, alu_ora16)),
        0x12 => m!(mf, i::indirect_read8(c, alu_ora8), i::indirect_read16(c, alu_ora16)),
        0x13 => m!(mf, i::indirect_stack_read8(c, alu_ora8), i::indirect_stack_read16(c, alu_ora16)),
        0x14 => m!(mf, i::direct_modify8(c, alu_trb8), i::direct_modify16(c, alu_trb16)),
        0x15 => m!(mf, i::direct_read_indexed8(c, alu_ora8, rx), i::direct_read_indexed16(c, alu_ora16, rx)),
        0x16 => m!(mf, i::direct_indexed_modify8(c, alu_asl8), i::direct_indexed_modify16(c, alu_asl16)),
        0x17 => m!(mf, i::indirect_long_read8(c, alu_ora8, ry), i::indirect_long_read16(c, alu_ora16, ry)),
        0x18 => i::clear_flag(c, Flag::C),
        0x19 => m!(mf, i::bank_read_indexed8(c, alu_ora8, ry), i::bank_read_indexed16(c, alu_ora16, ry)),
        0x1a => m!(mf, i::implied_modify8(c, alu_inc8, Reg::A), i::implied_modify16(c, alu_inc16, Reg::A)),
        0x1b => i::transfer_cs(c),
        0x1c => m!(mf, i::bank_modify8(c, alu_trb8), i::bank_modify16(c, alu_trb16)),
        0x1d => m!(mf, i::bank_read_indexed8(c, alu_ora8, rx), i::bank_read_indexed16(c, alu_ora16, rx)),
        0x1e => m!(mf, i::bank_indexed_modify8(c, alu_asl8), i::bank_indexed_modify16(c, alu_asl16)),
        0x1f => m!(mf, i::long_read8(c, alu_ora8, rx), i::long_read16(c, alu_ora16, rx)),
        0x20 => i::call_short(c),
        0x21 => m!(mf, i::indexed_indirect_read8(c, alu_and8), i::indexed_indirect_read16(c, alu_and16)),
        0x22 => i::call_long(c),
        0x23 => m!(mf, i::stack_read8(c, alu_and8), i::stack_read16(c, alu_and16)),
        0x24 => m!(mf, i::direct_read8(c, alu_bit8), i::direct_read16(c, alu_bit16)),
        0x25 => m!(mf, i::direct_read8(c, alu_and8), i::direct_read16(c, alu_and16)),
        0x26 => m!(mf, i::direct_modify8(c, alu_rol8), i::direct_modify16(c, alu_rol16)),
        0x27 => m!(mf, i::indirect_long_read8(c, alu_and8, 0), i::indirect_long_read16(c, alu_and16, 0)),
        0x28 => i::pull_p(c),
        0x29 => m!(mf, i::immediate_read8(c, alu_and8), i::immediate_read16(c, alu_and16)),
        0x2a => m!(mf, i::implied_modify8(c, alu_rol8, Reg::A), i::implied_modify16(c, alu_rol16, Reg::A)),
        0x2b => i::pull_d(c),
        0x2c => m!(mf, i::bank_read8(c, alu_bit8), i::bank_read16(c, alu_bit16)),
        0x2d => m!(mf, i::bank_read8(c, alu_and8), i::bank_read16(c, alu_and16)),
        0x2e => m!(mf, i::bank_modify8(c, alu_rol8), i::bank_modify16(c, alu_rol16)),
        0x2f => m!(mf, i::long_read8(c, alu_and8, 0), i::long_read16(c, alu_and16, 0)),
        0x30 => {
            let t = c.regs().p.n;
            i::branch(c, t)
        }
        0x31 => m!(mf, i::indirect_indexed_read8(c, alu_and8), i::indirect_indexed_read16(c, alu_and16)),
        0x32 => m!(mf, i::indirect_read8(c, alu_and8), i::indirect_read16(c, alu_and16)),
        0x33 => m!(mf, i::indirect_stack_read8(c, alu_and8), i::indirect_stack_read16(c, alu_and16)),
        0x34 => m!(mf, i::direct_read_indexed8(c, alu_bit8, rx), i::direct_read_indexed16(c, alu_bit16, rx)),
        0x35 => m!(mf, i::direct_read_indexed8(c, alu_and8, rx), i::direct_read_indexed16(c, alu_and16, rx)),
        0x36 => m!(mf, i::direct_indexed_modify8(c, alu_rol8), i::direct_indexed_modify16(c, alu_rol16)),
        0x37 => m!(mf, i::indirect_long_read8(c, alu_and8, ry), i::indirect_long_read16(c, alu_and16, ry)),
        0x38 => i::set_flag(c, Flag::C),
        0x39 => m!(mf, i::bank_read_indexed8(c, alu_and8, ry), i::bank_read_indexed16(c, alu_and16, ry)),
        0x3a => m!(mf, i::implied_modify8(c, alu_dec8, Reg::A), i::implied_modify16(c, alu_dec16, Reg::A)),
        0x3b => i::transfer16(c, Reg::S, Reg::A),
        0x3c => m!(mf, i::bank_read_indexed8(c, alu_bit8, rx), i::bank_read_indexed16(c, alu_bit16, rx)),
        0x3d => m!(mf, i::bank_read_indexed8(c, alu_and8, rx), i::bank_read_indexed16(c, alu_and16, rx)),
        0x3e => m!(mf, i::bank_indexed_modify8(c, alu_rol8), i::bank_indexed_modify16(c, alu_rol16)),
        0x3f => m!(mf, i::long_read8(c, alu_and8, rx), i::long_read16(c, alu_and16, rx)),
        0x40 => i::return_interrupt(c),
        0x41 => m!(mf, i::indexed_indirect_read8(c, alu_eor8), i::indexed_indirect_read16(c, alu_eor16)),
        0x42 => i::prefix(c),
        0x43 => m!(mf, i::stack_read8(c, alu_eor8), i::stack_read16(c, alu_eor16)),
        0x44 => x!(xf, i::block_move8(c, -1), i::block_move16(c, -1)),
        0x45 => m!(mf, i::direct_read8(c, alu_eor8), i::direct_read16(c, alu_eor16)),
        0x46 => m!(mf, i::direct_modify8(c, alu_lsr8), i::direct_modify16(c, alu_lsr16)),
        0x47 => m!(mf, i::indirect_long_read8(c, alu_eor8, 0), i::indirect_long_read16(c, alu_eor16, 0)),
        0x48 => m!(mf, i::push8(c, ra), i::push16(c, ra)),
        0x49 => m!(mf, i::immediate_read8(c, alu_eor8), i::immediate_read16(c, alu_eor16)),
        0x4a => m!(mf, i::implied_modify8(c, alu_lsr8, Reg::A), i::implied_modify16(c, alu_lsr16, Reg::A)),
        0x4b => {
            let pb = (c.regs().pc >> 16) as u16;
            i::push8(c, pb)
        }
        0x4c => i::jump_short(c),
        0x4d => m!(mf, i::bank_read8(c, alu_eor8), i::bank_read16(c, alu_eor16)),
        0x4e => m!(mf, i::bank_modify8(c, alu_lsr8), i::bank_modify16(c, alu_lsr16)),
        0x4f => m!(mf, i::long_read8(c, alu_eor8, 0), i::long_read16(c, alu_eor16, 0)),
        0x50 => {
            let t = !c.regs().p.v;
            i::branch(c, t)
        }
        0x51 => m!(mf, i::indirect_indexed_read8(c, alu_eor8), i::indirect_indexed_read16(c, alu_eor16)),
        0x52 => m!(mf, i::indirect_read8(c, alu_eor8), i::indirect_read16(c, alu_eor16)),
        0x53 => m!(mf, i::indirect_stack_read8(c, alu_eor8), i::indirect_stack_read16(c, alu_eor16)),
        0x54 => x!(xf, i::block_move8(c, 1), i::block_move16(c, 1)),
        0x55 => m!(mf, i::direct_read_indexed8(c, alu_eor8, rx), i::direct_read_indexed16(c, alu_eor16, rx)),
        0x56 => m!(mf, i::direct_indexed_modify8(c, alu_lsr8), i::direct_indexed_modify16(c, alu_lsr16)),
        0x57 => m!(mf, i::indirect_long_read8(c, alu_eor8, ry), i::indirect_long_read16(c, alu_eor16, ry)),
        0x58 => i::clear_flag(c, Flag::I),
        0x59 => m!(mf, i::bank_read_indexed8(c, alu_eor8, ry), i::bank_read_indexed16(c, alu_eor16, ry)),
        0x5a => x!(xf, i::push8(c, ry), i::push16(c, ry)),
        0x5b => i::transfer16(c, Reg::A, Reg::D),
        0x5c => i::jump_long(c),
        0x5d => m!(mf, i::bank_read_indexed8(c, alu_eor8, rx), i::bank_read_indexed16(c, alu_eor16, rx)),
        0x5e => m!(mf, i::bank_indexed_modify8(c, alu_lsr8), i::bank_indexed_modify16(c, alu_lsr16)),
        0x5f => m!(mf, i::long_read8(c, alu_eor8, rx), i::long_read16(c, alu_eor16, rx)),
        0x60 => i::return_short(c),
        0x61 => m!(mf, i::indexed_indirect_read8(c, alu_adc8), i::indexed_indirect_read16(c, alu_adc16)),
        0x62 => i::push_effective_relative_address(c),
        0x63 => m!(mf, i::stack_read8(c, alu_adc8), i::stack_read16(c, alu_adc16)),
        0x64 => m!(mf, i::direct_write8(c, rz), i::direct_write16(c, rz)),
        0x65 => m!(mf, i::direct_read8(c, alu_adc8), i::direct_read16(c, alu_adc16)),
        0x66 => m!(mf, i::direct_modify8(c, alu_ror8), i::direct_modify16(c, alu_ror16)),
        0x67 => m!(mf, i::indirect_long_read8(c, alu_adc8, 0), i::indirect_long_read16(c, alu_adc16, 0)),
        0x68 => m!(mf, i::pull8(c, Reg::A), i::pull16(c, Reg::A)),
        0x69 => m!(mf, i::immediate_read8(c, alu_adc8), i::immediate_read16(c, alu_adc16)),
        0x6a => m!(mf, i::implied_modify8(c, alu_ror8, Reg::A), i::implied_modify16(c, alu_ror16, Reg::A)),
        0x6b => i::return_long(c),
        0x6c => i::jump_indirect(c),
        0x6d => m!(mf, i::bank_read8(c, alu_adc8), i::bank_read16(c, alu_adc16)),
        0x6e => m!(mf, i::bank_modify8(c, alu_ror8), i::bank_modify16(c, alu_ror16)),
        0x6f => m!(mf, i::long_read8(c, alu_adc8, 0), i::long_read16(c, alu_adc16, 0)),
        0x70 => {
            let t = c.regs().p.v;
            i::branch(c, t)
        }
        0x71 => m!(mf, i::indirect_indexed_read8(c, alu_adc8), i::indirect_indexed_read16(c, alu_adc16)),
        0x72 => m!(mf, i::indirect_read8(c, alu_adc8), i::indirect_read16(c, alu_adc16)),
        0x73 => m!(mf, i::indirect_stack_read8(c, alu_adc8), i::indirect_stack_read16(c, alu_adc16)),
        0x74 => m!(mf, i::direct_write_indexed8(c, rz, rx), i::direct_write_indexed16(c, rz, rx)),
        0x75 => m!(mf, i::direct_read_indexed8(c, alu_adc8, rx), i::direct_read_indexed16(c, alu_adc16, rx)),
        0x76 => m!(mf, i::direct_indexed_modify8(c, alu_ror8), i::direct_indexed_modify16(c, alu_ror16)),
        0x77 => m!(mf, i::indirect_long_read8(c, alu_adc8, ry), i::indirect_long_read16(c, alu_adc16, ry)),
        0x78 => i::set_flag(c, Flag::I),
        0x79 => m!(mf, i::bank_read_indexed8(c, alu_adc8, ry), i::bank_read_indexed16(c, alu_adc16, ry)),
        0x7a => x!(xf, i::pull8(c, Reg::Y), i::pull16(c, Reg::Y)),
        0x7b => i::transfer16(c, Reg::D, Reg::A),
        0x7c => i::jump_indexed_indirect(c),
        0x7d => m!(mf, i::bank_read_indexed8(c, alu_adc8, rx), i::bank_read_indexed16(c, alu_adc16, rx)),
        0x7e => m!(mf, i::bank_indexed_modify8(c, alu_ror8), i::bank_indexed_modify16(c, alu_ror16)),
        0x7f => m!(mf, i::long_read8(c, alu_adc8, rx), i::long_read16(c, alu_adc16, rx)),
        0x80 => i::branch(c, true),
        0x81 => m!(mf, i::indexed_indirect_write8(c), i::indexed_indirect_write16(c)),
        0x82 => i::branch_long(c),
        0x83 => m!(mf, i::stack_write8(c), i::stack_write16(c)),
        0x84 => x!(xf, i::direct_write8(c, ry), i::direct_write16(c, ry)),
        0x85 => m!(mf, i::direct_write8(c, ra), i::direct_write16(c, ra)),
        0x86 => x!(xf, i::direct_write8(c, rx), i::direct_write16(c, rx)),
        0x87 => m!(mf, i::indirect_long_write8(c, 0), i::indirect_long_write16(c, 0)),
        0x88 => x!(xf, i::implied_modify8(c, alu_dec8, Reg::Y), i::implied_modify16(c, alu_dec16, Reg::Y)),
        0x89 => m!(mf, i::bit_immediate8(c), i::bit_immediate16(c)),
        0x8a => m!(mf, i::transfer8(c, Reg::X, Reg::A), i::transfer16(c, Reg::X, Reg::A)),
        0x8b => {
            let b = c.regs().b as u16;
            i::push8(c, b)
        }
        0x8c => x!(xf, i::bank_write8(c, ry), i::bank_write16(c, ry)),
        0x8d => m!(mf, i::bank_write8(c, ra), i::bank_write16(c, ra)),
        0x8e => x!(xf, i::bank_write8(c, rx), i::bank_write16(c, rx)),
        0x8f => m!(mf, i::long_write8(c, 0), i::long_write16(c, 0)),
        0x90 => {
            let t = !c.regs().p.c;
            i::branch(c, t)
        }
        0x91 => m!(mf, i::indirect_indexed_write8(c), i::indirect_indexed_write16(c)),
        0x92 => m!(mf, i::indirect_write8(c), i::indirect_write16(c)),
        0x93 => m!(mf, i::indirect_stack_write8(c), i::indirect_stack_write16(c)),
        0x94 => x!(xf, i::direct_write_indexed8(c, ry, rx), i::direct_write_indexed16(c, ry, rx)),
        0x95 => m!(mf, i::direct_write_indexed8(c, ra, rx), i::direct_write_indexed16(c, ra, rx)),
        0x96 => x!(xf, i::direct_write_indexed8(c, rx, ry), i::direct_write_indexed16(c, rx, ry)),
        0x97 => m!(mf, i::indirect_long_write8(c, ry), i::indirect_long_write16(c, ry)),
        0x98 => m!(mf, i::transfer8(c, Reg::Y, Reg::A), i::transfer16(c, Reg::Y, Reg::A)),
        0x99 => m!(mf, i::bank_write_indexed8(c, ra, ry), i::bank_write_indexed16(c, ra, ry)),
        0x9a => i::transfer_xs(c),
        0x9b => x!(xf, i::transfer8(c, Reg::X, Reg::Y), i::transfer16(c, Reg::X, Reg::Y)),
        0x9c => m!(mf, i::bank_write8(c, rz), i::bank_write16(c, rz)),
        0x9d => m!(mf, i::bank_write_indexed8(c, ra, rx), i::bank_write_indexed16(c, ra, rx)),
        0x9e => m!(mf, i::bank_write_indexed8(c, rz, rx), i::bank_write_indexed16(c, rz, rx)),
        0x9f => m!(mf, i::long_write8(c, rx), i::long_write16(c, rx)),
        0xa0 => x!(xf, i::immediate_read8(c, alu_ldy8), i::immediate_read16(c, alu_ldy16)),
        0xa1 => m!(mf, i::indexed_indirect_read8(c, alu_lda8), i::indexed_indirect_read16(c, alu_lda16)),
        0xa2 => x!(xf, i::immediate_read8(c, alu_ldx8), i::immediate_read16(c, alu_ldx16)),
        0xa3 => m!(mf, i::stack_read8(c, alu_lda8), i::stack_read16(c, alu_lda16)),
        0xa4 => x!(xf, i::direct_read8(c, alu_ldy8), i::direct_read16(c, alu_ldy16)),
        0xa5 => m!(mf, i::direct_read8(c, alu_lda8), i::direct_read16(c, alu_lda16)),
        0xa6 => x!(xf, i::direct_read8(c, alu_ldx8), i::direct_read16(c, alu_ldx16)),
        0xa7 => m!(mf, i::indirect_long_read8(c, alu_lda8, 0), i::indirect_long_read16(c, alu_lda16, 0)),
        0xa8 => x!(xf, i::transfer8(c, Reg::A, Reg::Y), i::transfer16(c, Reg::A, Reg::Y)),
        0xa9 => m!(mf, i::immediate_read8(c, alu_lda8), i::immediate_read16(c, alu_lda16)),
        0xaa => x!(xf, i::transfer8(c, Reg::A, Reg::X), i::transfer16(c, Reg::A, Reg::X)),
        0xab => i::pull_b(c),
        0xac => x!(xf, i::bank_read8(c, alu_ldy8), i::bank_read16(c, alu_ldy16)),
        0xad => m!(mf, i::bank_read8(c, alu_lda8), i::bank_read16(c, alu_lda16)),
        0xae => x!(xf, i::bank_read8(c, alu_ldx8), i::bank_read16(c, alu_ldx16)),
        0xaf => m!(mf, i::long_read8(c, alu_lda8, 0), i::long_read16(c, alu_lda16, 0)),
        0xb0 => {
            let t = c.regs().p.c;
            i::branch(c, t)
        }
        0xb1 => m!(mf, i::indirect_indexed_read8(c, alu_lda8), i::indirect_indexed_read16(c, alu_lda16)),
        0xb2 => m!(mf, i::indirect_read8(c, alu_lda8), i::indirect_read16(c, alu_lda16)),
        0xb3 => m!(mf, i::indirect_stack_read8(c, alu_lda8), i::indirect_stack_read16(c, alu_lda16)),
        0xb4 => x!(xf, i::direct_read_indexed8(c, alu_ldy8, rx), i::direct_read_indexed16(c, alu_ldy16, rx)),
        0xb5 => m!(mf, i::direct_read_indexed8(c, alu_lda8, rx), i::direct_read_indexed16(c, alu_lda16, rx)),
        0xb6 => x!(xf, i::direct_read_indexed8(c, alu_ldx8, ry), i::direct_read_indexed16(c, alu_ldx16, ry)),
        0xb7 => m!(mf, i::indirect_long_read8(c, alu_lda8, ry), i::indirect_long_read16(c, alu_lda16, ry)),
        0xb8 => i::clear_flag(c, Flag::V),
        0xb9 => m!(mf, i::bank_read_indexed8(c, alu_lda8, ry), i::bank_read_indexed16(c, alu_lda16, ry)),
        0xba => x!(xf, i::transfer_sx8(c), i::transfer_sx16(c)),
        0xbb => x!(xf, i::transfer8(c, Reg::Y, Reg::X), i::transfer16(c, Reg::Y, Reg::X)),
        0xbc => x!(xf, i::bank_read_indexed8(c, alu_ldy8, rx), i::bank_read_indexed16(c, alu_ldy16, rx)),
        0xbd => m!(mf, i::bank_read_indexed8(c, alu_lda8, rx), i::bank_read_indexed16(c, alu_lda16, rx)),
        0xbe => x!(xf, i::bank_read_indexed8(c, alu_ldx8, ry), i::bank_read_indexed16(c, alu_ldx16, ry)),
        0xbf => m!(mf, i::long_read8(c, alu_lda8, rx), i::long_read16(c, alu_lda16, rx)),
        0xc0 => x!(xf, i::immediate_read8(c, alu_cpy8), i::immediate_read16(c, alu_cpy16)),
        0xc1 => m!(mf, i::indexed_indirect_read8(c, alu_cmp8), i::indexed_indirect_read16(c, alu_cmp16)),
        0xc2 => i::reset_p(c),
        0xc3 => m!(mf, i::stack_read8(c, alu_cmp8), i::stack_read16(c, alu_cmp16)),
        0xc4 => x!(xf, i::direct_read8(c, alu_cpy8), i::direct_read16(c, alu_cpy16)),
        0xc5 => m!(mf, i::direct_read8(c, alu_cmp8), i::direct_read16(c, alu_cmp16)),
        0xc6 => m!(mf, i::direct_modify8(c, alu_dec8), i::direct_modify16(c, alu_dec16)),
        0xc7 => m!(mf, i::indirect_long_read8(c, alu_cmp8, 0), i::indirect_long_read16(c, alu_cmp16, 0)),
        0xc8 => x!(xf, i::implied_modify8(c, alu_inc8, Reg::Y), i::implied_modify16(c, alu_inc16, Reg::Y)),
        0xc9 => m!(mf, i::immediate_read8(c, alu_cmp8), i::immediate_read16(c, alu_cmp16)),
        0xca => x!(xf, i::implied_modify8(c, alu_dec8, Reg::X), i::implied_modify16(c, alu_dec16, Reg::X)),
        0xcb => c.instruction_wait(),
        0xcc => x!(xf, i::bank_read8(c, alu_cpy8), i::bank_read16(c, alu_cpy16)),
        0xcd => m!(mf, i::bank_read8(c, alu_cmp8), i::bank_read16(c, alu_cmp16)),
        0xce => m!(mf, i::bank_modify8(c, alu_dec8), i::bank_modify16(c, alu_dec16)),
        0xcf => m!(mf, i::long_read8(c, alu_cmp8, 0), i::long_read16(c, alu_cmp16, 0)),
        0xd0 => {
            let t = !c.regs().p.z;
            i::branch(c, t)
        }
        0xd1 => m!(mf, i::indirect_indexed_read8(c, alu_cmp8), i::indirect_indexed_read16(c, alu_cmp16)),
        0xd2 => m!(mf, i::indirect_read8(c, alu_cmp8), i::indirect_read16(c, alu_cmp16)),
        0xd3 => m!(mf, i::indirect_stack_read8(c, alu_cmp8), i::indirect_stack_read16(c, alu_cmp16)),
        0xd4 => i::push_effective_indirect_address(c),
        0xd5 => m!(mf, i::direct_read_indexed8(c, alu_cmp8, rx), i::direct_read_indexed16(c, alu_cmp16, rx)),
        0xd6 => m!(mf, i::direct_indexed_modify8(c, alu_dec8), i::direct_indexed_modify16(c, alu_dec16)),
        0xd7 => m!(mf, i::indirect_long_read8(c, alu_cmp8, ry), i::indirect_long_read16(c, alu_cmp16, ry)),
        0xd8 => i::clear_flag(c, Flag::D),
        0xd9 => m!(mf, i::bank_read_indexed8(c, alu_cmp8, ry), i::bank_read_indexed16(c, alu_cmp16, ry)),
        0xda => x!(xf, i::push8(c, rx), i::push16(c, rx)),
        0xdb => c.instruction_stop(),
        0xdc => i::jump_indirect_long(c),
        0xdd => m!(mf, i::bank_read_indexed8(c, alu_cmp8, rx), i::bank_read_indexed16(c, alu_cmp16, rx)),
        0xde => m!(mf, i::bank_indexed_modify8(c, alu_dec8), i::bank_indexed_modify16(c, alu_dec16)),
        0xdf => m!(mf, i::long_read8(c, alu_cmp8, rx), i::long_read16(c, alu_cmp16, rx)),
        0xe0 => x!(xf, i::immediate_read8(c, alu_cpx8), i::immediate_read16(c, alu_cpx16)),
        0xe1 => m!(mf, i::indexed_indirect_read8(c, alu_sbc8), i::indexed_indirect_read16(c, alu_sbc16)),
        0xe2 => i::set_p(c),
        0xe3 => m!(mf, i::stack_read8(c, alu_sbc8), i::stack_read16(c, alu_sbc16)),
        0xe4 => x!(xf, i::direct_read8(c, alu_cpx8), i::direct_read16(c, alu_cpx16)),
        0xe5 => m!(mf, i::direct_read8(c, alu_sbc8), i::direct_read16(c, alu_sbc16)),
        0xe6 => m!(mf, i::direct_modify8(c, alu_inc8), i::direct_modify16(c, alu_inc16)),
        0xe7 => m!(mf, i::indirect_long_read8(c, alu_sbc8, 0), i::indirect_long_read16(c, alu_sbc16, 0)),
        0xe8 => x!(xf, i::implied_modify8(c, alu_inc8, Reg::X), i::implied_modify16(c, alu_inc16, Reg::X)),
        0xe9 => m!(mf, i::immediate_read8(c, alu_sbc8), i::immediate_read16(c, alu_sbc16)),
        0xea => i::no_operation(c),
        0xeb => i::exchange_ba(c),
        0xec => x!(xf, i::bank_read8(c, alu_cpx8), i::bank_read16(c, alu_cpx16)),
        0xed => m!(mf, i::bank_read8(c, alu_sbc8), i::bank_read16(c, alu_sbc16)),
        0xee => m!(mf, i::bank_modify8(c, alu_inc8), i::bank_modify16(c, alu_inc16)),
        0xef => m!(mf, i::long_read8(c, alu_sbc8, 0), i::long_read16(c, alu_sbc16, 0)),
        0xf0 => {
            let t = c.regs().p.z;
            i::branch(c, t)
        }
        0xf1 => m!(mf, i::indirect_indexed_read8(c, alu_sbc8), i::indirect_indexed_read16(c, alu_sbc16)),
        0xf2 => m!(mf, i::indirect_read8(c, alu_sbc8), i::indirect_read16(c, alu_sbc16)),
        0xf3 => m!(mf, i::indirect_stack_read8(c, alu_sbc8), i::indirect_stack_read16(c, alu_sbc16)),
        0xf4 => i::push_effective_address(c),
        0xf5 => m!(mf, i::direct_read_indexed8(c, alu_sbc8, rx), i::direct_read_indexed16(c, alu_sbc16, rx)),
        0xf6 => m!(mf, i::direct_indexed_modify8(c, alu_inc8), i::direct_indexed_modify16(c, alu_inc16)),
        0xf7 => m!(mf, i::indirect_long_read8(c, alu_sbc8, ry), i::indirect_long_read16(c, alu_sbc16, ry)),
        0xf8 => i::set_flag(c, Flag::D),
        0xf9 => m!(mf, i::bank_read_indexed8(c, alu_sbc8, ry), i::bank_read_indexed16(c, alu_sbc16, ry)),
        0xfa => x!(xf, i::pull8(c, Reg::X), i::pull16(c, Reg::X)),
        0xfb => i::exchange_ce(c),
        0xfc => i::call_indexed_indirect(c),
        0xfd => m!(mf, i::bank_read_indexed8(c, alu_sbc8, rx), i::bank_read_indexed16(c, alu_sbc16, rx)),
        0xfe => m!(mf, i::bank_indexed_modify8(c, alu_inc8), i::bank_indexed_modify16(c, alu_inc16)),
        0xff => m!(mf, i::long_read8(c, alu_sbc8, rx), i::long_read16(c, alu_sbc16, rx)),
    }
}
