//! ARMv4 (ARM7TDMI) core — port of bsnes `processor/arm7tdmi/*`.
//!
//! The bsnes C++ base class (with pure-virtual `step`/`sleep`/`get`/`set`)
//! becomes the [`Arm7tdmi`] trait: implementors supply the bus/timing hooks
//! plus access to an [`Arm7tdmiState`]; every instruction is a provided
//! method so the core monomorphizes per implementor.
//!
//! Naming: bsnes `power/read/load/write/store/idle` are `arm_power`,
//! `arm_read`, `arm_load`, `arm_write`, `arm_store`, `arm_idle` to avoid
//! clashing with implementors' own (e.g. ArmDSP's CPU-side) methods.
//! Serialization and the disassembler are not ported.

mod state;
mod tables;

pub use state::*;
pub use tables::{ArmOp, ThumbOp};

#[inline]
fn bits(value: u32, lo: u32, hi: u32) -> u32 {
    value >> lo & ((1u64 << (hi - lo + 1)) - 1) as u32
}
#[inline]
fn bit1(value: u32, index: u32) -> u32 {
    value >> index & 1
}
#[inline]
fn sext(value: u32, width: u32) -> i32 {
    ((value << (32 - width)) as i32) >> (32 - width)
}

pub trait Arm7tdmi {
    // ---- required (bsnes virtuals + state access) ----
    fn arm(&mut self) -> &mut Arm7tdmiState;
    fn arm_ref(&self) -> &Arm7tdmiState;
    fn step(&mut self, clocks: u32);
    fn sleep(&mut self);
    fn get(&mut self, mode: u32, address: u32) -> u32;
    fn set(&mut self, mode: u32, address: u32, word: u32);

    // ---- arm7tdmi.cpp ----
    fn arm_power(&mut self) {
        let s = self.arm();
        s.processor = Processor::default();
        s.pipeline = Pipeline::default();
        s.carry = false;
        s.irq = false;
        s.processor.cpsr.f = true;
        self.exception(Psr::SVC, 0x00);
    }

    // ---- registers.cpp helpers ----
    #[inline]
    fn r(&self, index: u32) -> u32 {
        self.arm_ref().r(index)
    }
    #[inline]
    fn set_r(&mut self, index: u32, value: u32) {
        self.arm().set_r(index, value)
    }
    #[inline]
    fn cpsr(&mut self) -> &mut Psr {
        &mut self.arm().processor.cpsr
    }

    // ---- memory.cpp ----
    fn arm_idle(&mut self) {
        self.arm().pipeline.nonsequential = true;
        self.sleep();
    }

    fn arm_read(&mut self, mode: u32, address: u32) -> u32 {
        self.get(mode, address)
    }

    fn arm_load(&mut self, mode: u32, mut address: u32) -> u32 {
        self.arm().pipeline.nonsequential = true;
        let mut word = self.get(LOAD | mode, address);
        if mode & HALF != 0 {
            address &= 1;
            word = if mode & SIGNED != 0 { word as u16 as i16 as i32 as u32 } else { word as u16 as u32 };
        }
        if mode & BYTE != 0 {
            address &= 0;
            word = if mode & SIGNED != 0 { word as u8 as i8 as i32 as u32 } else { word as u8 as u32 };
        }
        if mode & SIGNED != 0 {
            word = self.alu_asr(word, ((address & 3) << 3) as u8);
        } else {
            word = self.alu_ror(word, ((address & 3) << 3) as u8);
        }
        self.arm_idle();
        word
    }

    fn arm_write(&mut self, mode: u32, address: u32, word: u32) {
        self.arm().pipeline.nonsequential = true;
        self.set(mode, address, word)
    }

    fn arm_store(&mut self, mode: u32, address: u32, mut word: u32) {
        self.arm().pipeline.nonsequential = true;
        if mode & HALF != 0 {
            word &= 0xffff;
            word |= word << 16;
        }
        if mode & BYTE != 0 {
            word &= 0xff;
            word |= word << 8;
            word |= word << 16;
        }
        self.set(STORE | mode, address, word)
    }

    // ---- algorithms.cpp ----
    #[inline]
    fn flags_enabled(&self) -> bool {
        let s = self.arm_ref();
        s.processor.cpsr.t || (s.opcode & 1 << 20) != 0
    }

    fn alu_add(&mut self, source: u32, modify: u32, carry: bool) -> u32 {
        let result = source.wrapping_add(modify).wrapping_add(carry as u32);
        if self.flags_enabled() {
            let overflow = !(source ^ modify) & (source ^ result);
            let c = self.cpsr();
            c.v = overflow >> 31 != 0;
            c.c = (overflow ^ source ^ modify ^ result) >> 31 != 0;
            c.z = result == 0;
            c.n = result >> 31 != 0;
        }
        result
    }

    fn alu_asr(&mut self, source: u32, shift: u8) -> u32 {
        let s = self.arm();
        s.carry = s.processor.cpsr.c;
        if shift == 0 {
            return source;
        }
        s.carry = if shift > 32 { source & 1 << 31 != 0 } else { source & 1 << (shift - 1) != 0 };
        if shift > 31 { ((source as i32) >> 31) as u32 } else { ((source as i32) >> shift) as u32 }
    }

    fn alu_bit(&mut self, result: u32) -> u32 {
        if self.flags_enabled() {
            let s = self.arm();
            s.processor.cpsr.c = s.carry;
            s.processor.cpsr.z = result == 0;
            s.processor.cpsr.n = result >> 31 != 0;
        }
        result
    }

    fn alu_lsl(&mut self, source: u32, shift: u8) -> u32 {
        let s = self.arm();
        s.carry = s.processor.cpsr.c;
        if shift == 0 {
            return source;
        }
        s.carry = if shift > 32 { false } else { source & 1 << (32 - shift as u32) != 0 };
        if shift > 31 { 0 } else { source << shift }
    }

    fn alu_lsr(&mut self, source: u32, shift: u8) -> u32 {
        let s = self.arm();
        s.carry = s.processor.cpsr.c;
        if shift == 0 {
            return source;
        }
        s.carry = if shift > 32 { false } else { source & 1 << (shift - 1) != 0 };
        if shift > 31 { 0 } else { source >> shift }
    }

    fn alu_mul(&mut self, mut product: u32, multiplicand: u32, multiplier: u32) -> u32 {
        self.arm_idle();
        if multiplier >> 8 != 0 && multiplier >> 8 != 0xffffff {
            self.arm_idle();
        }
        if multiplier >> 16 != 0 && multiplier >> 16 != 0xffff {
            self.arm_idle();
        }
        if multiplier >> 24 != 0 && multiplier >> 24 != 0xff {
            self.arm_idle();
        }
        product = product.wrapping_add(multiplicand.wrapping_mul(multiplier));
        if self.flags_enabled() {
            let c = self.cpsr();
            c.z = product == 0;
            c.n = product >> 31 != 0;
        }
        product
    }

    fn alu_ror(&mut self, mut source: u32, mut shift: u8) -> u32 {
        let s = self.arm();
        s.carry = s.processor.cpsr.c;
        if shift == 0 {
            return source;
        }
        shift &= 31;
        if shift != 0 {
            source = source.rotate_right(shift as u32);
        }
        s.carry = source & 1 << 31 != 0;
        source
    }

    fn alu_rrx(&mut self, source: u32) -> u32 {
        let s = self.arm();
        s.carry = source & 1 != 0;
        (s.processor.cpsr.c as u32) << 31 | source >> 1
    }

    fn alu_sub(&mut self, source: u32, modify: u32, carry: bool) -> u32 {
        self.alu_add(source, !modify, carry)
    }

    fn alu_tst(&self, mode: u32) -> bool {
        let c = &self.arm_ref().processor.cpsr;
        match mode & 15 {
            0 => c.z,                     //EQ (equal)
            1 => !c.z,                    //NE (not equal)
            2 => c.c,                     //CS (carry set)
            3 => !c.c,                    //CC (carry clear)
            4 => c.n,                     //MI (negative)
            5 => !c.n,                    //PL (positive)
            6 => c.v,                     //VS (overflow)
            7 => !c.v,                    //VC (no overflow)
            8 => c.c && !c.z,             //HI (unsigned higher)
            9 => !c.c || c.z,             //LS (unsigned lower or same)
            10 => c.n == c.v,             //GE (signed greater than or equal)
            11 => c.n != c.v,             //LT (signed less than)
            12 => !c.z && c.n == c.v,     //GT (signed greater than)
            13 => c.z || c.n != c.v,      //LE (signed less than or equal)
            14 => true,                   //AL (always)
            _ => false,                   //NV (never)
        }
    }

    // ---- instruction.cpp ----
    fn fetch(&mut self) {
        let s = self.arm();
        s.pipeline.execute = s.pipeline.decode;
        s.pipeline.decode = s.pipeline.fetch;
        s.pipeline.decode.thumb = s.processor.cpsr.t;

        let mut sequential = SEQUENTIAL;
        if s.pipeline.nonsequential {
            s.pipeline.nonsequential = false;
            sequential = NONSEQUENTIAL;
        }

        let t = s.processor.cpsr.t;
        let mask = if !t { 3 } else { 1 };
        let size = if !t { WORD } else { HALF };

        s.processor.r[15] = s.processor.r[15].wrapping_add(size >> 3);
        let address = s.processor.r[15] & !mask;
        s.pipeline.fetch.address = address;
        let instruction = self.arm_read(PREFETCH | size | sequential, address);
        self.arm().pipeline.fetch.instruction = instruction;
    }

    fn instruction(&mut self) {
        let s = self.arm();
        let t = s.processor.cpsr.t;
        let mask = if !t { 3 } else { 1 };
        let size = if !t { WORD } else { HALF };

        if s.pipeline.reload {
            s.pipeline.reload = false;
            s.processor.r[15] &= !mask;
            let address = s.processor.r[15] & !mask;
            s.pipeline.fetch.address = address;
            let instruction = self.arm_read(PREFETCH | size | NONSEQUENTIAL, address);
            self.arm().pipeline.fetch.instruction = instruction;
            self.fetch();
        }
        self.fetch();

        let s = self.arm();
        if s.irq && !s.processor.cpsr.i {
            self.exception(Psr::IRQ, 0x18);
            let s = self.arm();
            if s.pipeline.execute.thumb {
                let r14 = s.r_data(14);
                *r14 = r14.wrapping_add(2);
            }
            return;
        }

        let s = self.arm();
        s.opcode = s.pipeline.execute.instruction;
        let opcode = s.opcode;
        if !s.pipeline.execute.thumb {
            if !self.alu_tst(opcode >> 28) {
                return;
            }
            let index = (opcode & 0x0ff0_0000) >> 16 | (opcode & 0x0000_00f0) >> 4;
            self.arm_dispatch(tables::tables().arm[index as usize], opcode);
        } else {
            self.thumb_dispatch(tables::tables().thumb[(opcode & 0xffff) as usize], opcode & 0xffff);
        }
    }

    fn exception(&mut self, mode: u8, address: u32) {
        let s = self.arm();
        let psr = s.processor.cpsr;
        s.processor.cpsr.m = mode;
        *s.spsr() = psr;
        s.processor.cpsr.t = false;
        if s.processor.cpsr.m == Psr::FIQ {
            s.processor.cpsr.f = true;
        }
        s.processor.cpsr.i = true;
        let decode = s.pipeline.decode.address;
        s.set_r(14, decode);
        s.set_r(15, address);
    }

    fn arm_dispatch(&mut self, op: ArmOp, o: u32) {
        match op {
            ArmOp::Branch => self.arm_instruction_branch(sext(bits(o, 0, 23), 24), bit1(o, 24)),
            ArmOp::BranchExchangeRegister => self.arm_instruction_branch_exchange_register(bits(o, 0, 3)),
            ArmOp::DataImmediate => self.arm_instruction_data_immediate(
                bits(o, 0, 7), bits(o, 8, 11), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 20), bits(o, 21, 24)),
            ArmOp::DataImmediateShift => self.arm_instruction_data_immediate_shift(
                bits(o, 0, 3), bits(o, 5, 6), bits(o, 7, 11), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 20), bits(o, 21, 24)),
            ArmOp::DataRegisterShift => self.arm_instruction_data_register_shift(
                bits(o, 0, 3), bits(o, 5, 6), bits(o, 8, 11), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 20), bits(o, 21, 24)),
            ArmOp::LoadImmediate => self.arm_instruction_load_immediate(
                bits(o, 0, 3) | bits(o, 8, 11) << 4, bit1(o, 5), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 21), bit1(o, 23), bit1(o, 24)),
            ArmOp::LoadRegister => self.arm_instruction_load_register(
                bits(o, 0, 3), bit1(o, 5), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 21), bit1(o, 23), bit1(o, 24)),
            ArmOp::MemorySwap => self.arm_instruction_memory_swap(bits(o, 0, 3), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 22)),
            ArmOp::MoveHalfImmediate => self.arm_instruction_move_half_immediate(
                bits(o, 0, 3) | bits(o, 8, 11) << 4, bits(o, 12, 15), bits(o, 16, 19), bit1(o, 20), bit1(o, 21), bit1(o, 23), bit1(o, 24)),
            ArmOp::MoveHalfRegister => self.arm_instruction_move_half_register(
                bits(o, 0, 3), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 20), bit1(o, 21), bit1(o, 23), bit1(o, 24)),
            ArmOp::MoveImmediateOffset => self.arm_instruction_move_immediate_offset(
                bits(o, 0, 11), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 20), bit1(o, 21), bit1(o, 22), bit1(o, 23), bit1(o, 24)),
            ArmOp::MoveMultiple => self.arm_instruction_move_multiple(
                bits(o, 0, 15), bits(o, 16, 19), bit1(o, 20), bit1(o, 21), bit1(o, 22), bit1(o, 23), bit1(o, 24)),
            ArmOp::MoveRegisterOffset => self.arm_instruction_move_register_offset(
                bits(o, 0, 3), bits(o, 5, 6), bits(o, 7, 11), bits(o, 12, 15), bits(o, 16, 19),
                bit1(o, 20), bit1(o, 21), bit1(o, 22), bit1(o, 23), bit1(o, 24)),
            ArmOp::MoveToRegisterFromStatus => self.arm_instruction_move_to_register_from_status(bits(o, 12, 15), bit1(o, 22)),
            ArmOp::MoveToStatusFromImmediate => self.arm_instruction_move_to_status_from_immediate(
                bits(o, 0, 7), bits(o, 8, 11), bits(o, 16, 19), bit1(o, 22)),
            ArmOp::MoveToStatusFromRegister => self.arm_instruction_move_to_status_from_register(
                bits(o, 0, 3), bits(o, 16, 19), bit1(o, 22)),
            ArmOp::Multiply => self.arm_instruction_multiply(
                bits(o, 0, 3), bits(o, 8, 11), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 20), bit1(o, 21)),
            ArmOp::MultiplyLong => self.arm_instruction_multiply_long(
                bits(o, 0, 3), bits(o, 8, 11), bits(o, 12, 15), bits(o, 16, 19), bit1(o, 20), bit1(o, 21), bit1(o, 22)),
            ArmOp::SoftwareInterrupt => self.arm_instruction_software_interrupt(bits(o, 0, 23)),
            ArmOp::Undefined | ArmOp::None => self.arm_instruction_undefined(),
        }
    }

    fn thumb_dispatch(&mut self, op: ThumbOp, o: u32) {
        match op {
            ThumbOp::Alu => self.thumb_instruction_alu(bits(o, 0, 2), bits(o, 3, 5), bits(o, 6, 9)),
            ThumbOp::AluExtended => self.thumb_instruction_alu_extended(
                bits(o, 0, 2) | bit1(o, 7) << 3, bits(o, 3, 6), bits(o, 8, 9)),
            ThumbOp::AddRegister => self.thumb_instruction_add_register(bits(o, 0, 7), bits(o, 8, 10), bit1(o, 11)),
            ThumbOp::AdjustImmediate => self.thumb_instruction_adjust_immediate(
                bits(o, 0, 2), bits(o, 3, 5), bits(o, 6, 8), bit1(o, 9)),
            ThumbOp::AdjustRegister => self.thumb_instruction_adjust_register(
                bits(o, 0, 2), bits(o, 3, 5), bits(o, 6, 8), bit1(o, 9)),
            ThumbOp::AdjustStack => self.thumb_instruction_adjust_stack(bits(o, 0, 6), bit1(o, 7)),
            ThumbOp::BranchExchange => self.thumb_instruction_branch_exchange(bits(o, 3, 6)),
            ThumbOp::BranchFarPrefix => self.thumb_instruction_branch_far_prefix(sext(bits(o, 0, 10), 11)),
            ThumbOp::BranchFarSuffix => self.thumb_instruction_branch_far_suffix(bits(o, 0, 10)),
            ThumbOp::BranchNear => self.thumb_instruction_branch_near(sext(bits(o, 0, 10), 11)),
            ThumbOp::BranchTest => self.thumb_instruction_branch_test(sext(bits(o, 0, 7), 8), bits(o, 8, 11)),
            ThumbOp::Immediate => self.thumb_instruction_immediate(bits(o, 0, 7), bits(o, 8, 10), bits(o, 11, 12)),
            ThumbOp::LoadLiteral => self.thumb_instruction_load_literal(bits(o, 0, 7), bits(o, 8, 10)),
            ThumbOp::MoveByteImmediate => self.thumb_instruction_move_byte_immediate(
                bits(o, 0, 2), bits(o, 3, 5), bits(o, 6, 10), bit1(o, 11)),
            ThumbOp::MoveHalfImmediate => self.thumb_instruction_move_half_immediate(
                bits(o, 0, 2), bits(o, 3, 5), bits(o, 6, 10), bit1(o, 11)),
            ThumbOp::MoveMultiple => self.thumb_instruction_move_multiple(bits(o, 0, 7), bits(o, 8, 10), bit1(o, 11)),
            ThumbOp::MoveRegisterOffset => self.thumb_instruction_move_register_offset(
                bits(o, 0, 2), bits(o, 3, 5), bits(o, 6, 8), bits(o, 9, 11)),
            ThumbOp::MoveStack => self.thumb_instruction_move_stack(bits(o, 0, 7), bits(o, 8, 10), bit1(o, 11)),
            ThumbOp::MoveWordImmediate => self.thumb_instruction_move_word_immediate(
                bits(o, 0, 2), bits(o, 3, 5), bits(o, 6, 10), bit1(o, 11)),
            ThumbOp::ShiftImmediate => self.thumb_instruction_shift_immediate(
                bits(o, 0, 2), bits(o, 3, 5), bits(o, 6, 10), bits(o, 11, 12)),
            ThumbOp::SoftwareInterrupt => self.thumb_instruction_software_interrupt(bits(o, 0, 7)),
            ThumbOp::StackMultiple => self.thumb_instruction_stack_multiple(bits(o, 0, 7), bit1(o, 8), bit1(o, 11)),
            ThumbOp::Undefined | ThumbOp::None => self.thumb_instruction_undefined(),
        }
    }

    // ---- instructions-arm.cpp ----
    fn arm_alu(&mut self, mode: u32, d: u32, n: u32, rm: u32) {
        let rn = self.r(n);
        let c = self.arm_ref().processor.cpsr.c;
        match mode {
            0 => { let v = self.alu_bit(rn & rm); self.set_r(d, v) } //AND
            1 => { let v = self.alu_bit(rn ^ rm); self.set_r(d, v) } //EOR
            2 => { let v = self.alu_sub(rn, rm, true); self.set_r(d, v) } //SUB
            3 => { let v = self.alu_sub(rm, rn, true); self.set_r(d, v) } //RSB
            4 => { let v = self.alu_add(rn, rm, false); self.set_r(d, v) } //ADD
            5 => { let v = self.alu_add(rn, rm, c); self.set_r(d, v) } //ADC
            6 => { let v = self.alu_sub(rn, rm, c); self.set_r(d, v) } //SBC
            7 => { let v = self.alu_sub(rm, rn, c); self.set_r(d, v) } //RSC
            8 => { self.alu_bit(rn & rm); } //TST
            9 => { self.alu_bit(rn ^ rm); } //TEQ
            10 => { self.alu_sub(rn, rm, true); } //CMP
            11 => { self.alu_add(rn, rm, false); } //CMN
            12 => { let v = self.alu_bit(rn | rm); self.set_r(d, v) } //ORR
            13 => { let v = self.alu_bit(rm); self.set_r(d, v) } //MOV
            14 => { let v = self.alu_bit(rn & !rm); self.set_r(d, v) } //BIC
            _ => { let v = self.alu_bit(!rm); self.set_r(d, v) } //MVN
        }

        let s = self.arm();
        if s.exception_mode() && d == 15 && (s.opcode & 1 << 20) != 0 {
            s.processor.cpsr = *s.spsr();
        }
    }

    fn arm_move_to_status(&mut self, field: u32, mode: u32, data: u32) {
        let s = self.arm();
        let m = s.processor.cpsr.m;
        if mode != 0 && (m == Psr::USR || m == Psr::SYS) {
            return;
        }
        let privileged = s.privileged();
        let mut psr = if mode != 0 { *s.spsr() } else { s.processor.cpsr };

        if field & 1 != 0 && (mode != 0 || privileged) {
            psr.m = (data & 31) as u8;
            psr.t = data >> 5 & 1 != 0;
            psr.f = data >> 6 & 1 != 0;
            psr.i = data >> 7 & 1 != 0;
            if mode == 0 && psr.t {
                s.processor.r[15] = s.processor.r[15].wrapping_add(2);
            }
        }

        if field & 8 != 0 {
            psr.v = data >> 28 & 1 != 0;
            psr.c = data >> 29 & 1 != 0;
            psr.z = data >> 30 & 1 != 0;
            psr.n = data >> 31 & 1 != 0;
        }

        if mode != 0 {
            *s.spsr() = psr;
        } else {
            s.processor.cpsr = psr;
        }
    }

    fn arm_instruction_branch(&mut self, displacement: i32, link: u32) {
        if link != 0 {
            let v = self.r(15).wrapping_sub(4);
            self.set_r(14, v);
        }
        let v = self.r(15).wrapping_add((displacement as u32).wrapping_mul(4));
        self.set_r(15, v);
    }

    fn arm_instruction_branch_exchange_register(&mut self, m: u32) {
        let address = self.r(m);
        self.cpsr().t = address & 1 != 0;
        self.set_r(15, address);
    }

    fn arm_instruction_data_immediate(&mut self, immediate: u32, shift: u32, d: u32, n: u32, _save: u32, mode: u32) {
        let mut data = immediate;
        let s = self.arm();
        s.carry = s.processor.cpsr.c;
        if shift != 0 {
            data = self.alu_ror(data, (shift << 1) as u8);
        }
        self.arm_alu(mode, d, n, data);
    }

    fn arm_instruction_data_immediate_shift(
        &mut self, m: u32, ty: u32, shift: u32, d: u32, n: u32, _save: u32, mode: u32,
    ) {
        let mut rm = self.r(m);
        let s = self.arm();
        s.carry = s.processor.cpsr.c;

        rm = match ty {
            0 => self.alu_lsl(rm, shift as u8),
            1 => self.alu_lsr(rm, if shift != 0 { shift as u8 } else { 32 }),
            2 => self.alu_asr(rm, if shift != 0 { shift as u8 } else { 32 }),
            _ => if shift != 0 { self.alu_ror(rm, shift as u8) } else { self.alu_rrx(rm) },
        };

        self.arm_alu(mode, d, n, rm);
    }

    fn arm_instruction_data_register_shift(
        &mut self, m: u32, ty: u32, s: u32, d: u32, n: u32, _save: u32, mode: u32,
    ) {
        let rs = self.r(s).wrapping_add(if s == 15 { 4 } else { 0 }) as u8;
        let mut rm = self.r(m).wrapping_add(if m == 15 { 4 } else { 0 });
        let st = self.arm();
        st.carry = st.processor.cpsr.c;

        match ty {
            0 => rm = self.alu_lsl(rm, if rs < 33 { rs } else { 33 }),
            1 => rm = self.alu_lsr(rm, if rs < 33 { rs } else { 33 }),
            2 => rm = self.alu_asr(rm, if rs < 32 { rs } else { 32 }),
            _ => {
                if rs != 0 {
                    rm = self.alu_ror(rm, if rs & 31 != 0 { rs & 31 } else { 32 });
                }
            }
        }

        self.arm_alu(mode, d, n, rm);
    }

    fn arm_instruction_load_immediate(
        &mut self, immediate: u32, half: u32, d: u32, n: u32, writeback: u32, up: u32, pre: u32,
    ) {
        let mut rn = self.r(n);
        let offset = |rn: u32| if up != 0 { rn.wrapping_add(immediate) } else { rn.wrapping_sub(immediate) };
        if pre == 1 {
            rn = offset(rn);
        }
        let rd = self.arm_load((if half != 0 { HALF } else { BYTE }) | NONSEQUENTIAL | SIGNED, rn);
        if pre == 0 {
            rn = offset(rn);
        }
        if pre == 0 || writeback != 0 {
            self.set_r(n, rn);
        }
        self.set_r(d, rd);
    }

    fn arm_instruction_load_register(
        &mut self, m: u32, half: u32, d: u32, n: u32, writeback: u32, up: u32, pre: u32,
    ) {
        let mut rn = self.r(n);
        let rm = self.r(m);
        let offset = |rn: u32| if up != 0 { rn.wrapping_add(rm) } else { rn.wrapping_sub(rm) };
        if pre == 1 {
            rn = offset(rn);
        }
        let rd = self.arm_load((if half != 0 { HALF } else { BYTE }) | NONSEQUENTIAL | SIGNED, rn);
        if pre == 0 {
            rn = offset(rn);
        }
        if pre == 0 || writeback != 0 {
            self.set_r(n, rn);
        }
        self.set_r(d, rd);
    }

    fn arm_instruction_memory_swap(&mut self, m: u32, d: u32, n: u32, byte: u32) {
        let size = if byte != 0 { BYTE } else { WORD };
        let address = self.r(n);
        let word = self.arm_load(size | NONSEQUENTIAL, address);
        let address = self.r(n);
        let data = self.r(m);
        self.arm_store(size | NONSEQUENTIAL, address, data);
        self.set_r(d, word);
    }

    fn arm_instruction_move_half_immediate(
        &mut self, immediate: u32, d: u32, n: u32, mode: u32, writeback: u32, up: u32, pre: u32,
    ) {
        let mut rn = self.r(n);
        let mut rd = self.r(d);
        let offset = |rn: u32| if up != 0 { rn.wrapping_add(immediate) } else { rn.wrapping_sub(immediate) };
        if pre == 1 {
            rn = offset(rn);
        }
        if mode == 1 {
            rd = self.arm_load(HALF | NONSEQUENTIAL, rn);
        }
        if mode == 0 {
            self.arm_store(HALF | NONSEQUENTIAL, rn, rd);
        }
        if pre == 0 {
            rn = offset(rn);
        }
        if pre == 0 || writeback != 0 {
            self.set_r(n, rn);
        }
        if mode == 1 {
            self.set_r(d, rd);
        }
    }

    fn arm_instruction_move_half_register(
        &mut self, m: u32, d: u32, n: u32, mode: u32, writeback: u32, up: u32, pre: u32,
    ) {
        let mut rn = self.r(n);
        let rm = self.r(m);
        let mut rd = self.r(d);
        let offset = |rn: u32| if up != 0 { rn.wrapping_add(rm) } else { rn.wrapping_sub(rm) };
        if pre == 1 {
            rn = offset(rn);
        }
        if mode == 1 {
            rd = self.arm_load(HALF | NONSEQUENTIAL, rn);
        }
        if mode == 0 {
            self.arm_store(HALF | NONSEQUENTIAL, rn, rd);
        }
        if pre == 0 {
            rn = offset(rn);
        }
        if pre == 0 || writeback != 0 {
            self.set_r(n, rn);
        }
        if mode == 1 {
            self.set_r(d, rd);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn arm_instruction_move_immediate_offset(
        &mut self, immediate: u32, d: u32, n: u32, mode: u32, writeback: u32, byte: u32, up: u32, pre: u32,
    ) {
        let mut rn = self.r(n);
        let mut rd = self.r(d);
        let size = if byte != 0 { BYTE } else { WORD };
        let offset = |rn: u32| if up != 0 { rn.wrapping_add(immediate) } else { rn.wrapping_sub(immediate) };
        if pre == 1 {
            rn = offset(rn);
        }
        if mode == 1 {
            rd = self.arm_load(size | NONSEQUENTIAL, rn);
        }
        if mode == 0 {
            self.arm_store(size | NONSEQUENTIAL, rn, rd);
        }
        if pre == 0 {
            rn = offset(rn);
        }
        if pre == 0 || writeback != 0 {
            self.set_r(n, rn);
        }
        if mode == 1 {
            self.set_r(d, rd);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn arm_instruction_move_multiple(
        &mut self, list: u32, n: u32, mode: u32, writeback: u32, ty: u32, up: u32, pre: u32,
    ) {
        let count = list.count_ones();
        let mut rn = self.r(n);
        if pre == 0 && up == 1 {
            rn = rn.wrapping_add(0); //IA
        }
        if pre == 1 && up == 1 {
            rn = rn.wrapping_add(4); //IB
        }
        if pre == 1 && up == 0 {
            rn = rn.wrapping_sub(count * 4); //DB
        }
        if pre == 0 && up == 0 {
            rn = rn.wrapping_sub(count * 4).wrapping_add(4); //DA
        }

        if writeback != 0 && mode == 1 {
            let v = if up == 1 { self.r(n).wrapping_add(count * 4) } else { self.r(n).wrapping_sub(count * 4) };
            self.set_r(n, v);
        }

        let cpsr_mode = self.arm_ref().processor.cpsr.m;
        let mut usr = false;
        if ty != 0 && mode == 1 && list & 0x8000 == 0 {
            usr = true;
        }
        if ty != 0 && mode == 0 {
            usr = true;
        }
        if usr {
            self.cpsr().m = Psr::USR;
        }

        let mut sequential = NONSEQUENTIAL;
        for m in 0..16 {
            if list & 1 << m == 0 {
                continue;
            }
            if mode == 1 {
                let v = self.arm_read(WORD | sequential, rn);
                self.set_r(m, v);
            }
            if mode == 0 {
                let v = self.r(m);
                self.arm_write(WORD | sequential, rn, v);
            }
            rn = rn.wrapping_add(4);
            sequential = SEQUENTIAL;
        }

        if usr {
            self.cpsr().m = cpsr_mode;
        }

        if mode != 0 {
            self.arm_idle();
            let s = self.arm();
            let m = s.processor.cpsr.m;
            if ty != 0 && list & 0x8000 != 0 && m != Psr::USR && m != Psr::SYS {
                s.processor.cpsr = *s.spsr();
            }
        } else {
            self.arm().pipeline.nonsequential = true;
        }

        if writeback != 0 && mode == 0 {
            let v = if up == 1 { self.r(n).wrapping_add(count * 4) } else { self.r(n).wrapping_sub(count * 4) };
            self.set_r(n, v);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn arm_instruction_move_register_offset(
        &mut self, m: u32, ty: u32, shift: u32, d: u32, n: u32, mode: u32, writeback: u32, byte: u32, up: u32,
        pre: u32,
    ) {
        let mut rm = self.r(m);
        let mut rd = self.r(d);
        let mut rn = self.r(n);
        let s = self.arm();
        s.carry = s.processor.cpsr.c;

        rm = match ty {
            0 => self.alu_lsl(rm, shift as u8),
            1 => self.alu_lsr(rm, if shift != 0 { shift as u8 } else { 32 }),
            2 => self.alu_asr(rm, if shift != 0 { shift as u8 } else { 32 }),
            _ => if shift != 0 { self.alu_ror(rm, shift as u8) } else { self.alu_rrx(rm) },
        };

        let size = if byte != 0 { BYTE } else { WORD };
        let offset = |rn: u32| if up != 0 { rn.wrapping_add(rm) } else { rn.wrapping_sub(rm) };
        if pre == 1 {
            rn = offset(rn);
        }
        if mode == 1 {
            rd = self.arm_load(size | NONSEQUENTIAL, rn);
        }
        if mode == 0 {
            self.arm_store(size | NONSEQUENTIAL, rn, rd);
        }
        if pre == 0 {
            rn = offset(rn);
        }
        if pre == 0 || writeback != 0 {
            self.set_r(n, rn);
        }
        if mode == 1 {
            self.set_r(d, rd);
        }
    }

    fn arm_instruction_move_to_register_from_status(&mut self, d: u32, mode: u32) {
        let s = self.arm();
        let m = s.processor.cpsr.m;
        if mode != 0 && (m == Psr::USR || m == Psr::SYS) {
            return;
        }
        let v = if mode != 0 { s.spsr().get() } else { s.processor.cpsr.get() };
        self.set_r(d, v);
    }

    fn arm_instruction_move_to_status_from_immediate(&mut self, immediate: u32, rotate: u32, field: u32, mode: u32) {
        let mut data = immediate;
        if rotate != 0 {
            data = self.alu_ror(data, (rotate << 1) as u8);
        }
        self.arm_move_to_status(field, mode, data);
    }

    fn arm_instruction_move_to_status_from_register(&mut self, m: u32, field: u32, mode: u32) {
        let v = self.r(m);
        self.arm_move_to_status(field, mode, v);
    }

    fn arm_instruction_multiply(&mut self, m: u32, s: u32, n: u32, d: u32, _save: u32, accumulate: u32) {
        if accumulate != 0 {
            self.arm_idle();
        }
        let product = if accumulate != 0 { self.r(n) } else { 0 };
        let (rm, rs) = (self.r(m), self.r(s));
        let v = self.alu_mul(product, rm, rs);
        self.set_r(d, v);
    }

    #[allow(clippy::too_many_arguments)]
    fn arm_instruction_multiply_long(
        &mut self, m: u32, s: u32, l: u32, h: u32, save: u32, accumulate: u32, sign: u32,
    ) {
        let mut rm = self.r(m) as u64;
        let mut rs = self.r(s) as u64;

        self.arm_idle();
        self.arm_idle();
        if accumulate != 0 {
            self.arm_idle();
        }

        if sign != 0 {
            if rs >> 8 != 0 && rs >> 8 != 0xffffff {
                self.arm_idle();
            }
            if rs >> 16 != 0 && rs >> 16 != 0xffff {
                self.arm_idle();
            }
            if rs >> 24 != 0 && rs >> 24 != 0xff {
                self.arm_idle();
            }
            rm = rm as u32 as i32 as i64 as u64;
            rs = rs as u32 as i32 as i64 as u64;
        } else {
            if rs >> 8 != 0 {
                self.arm_idle();
            }
            if rs >> 16 != 0 {
                self.arm_idle();
            }
            if rs >> 24 != 0 {
                self.arm_idle();
            }
        }

        let mut rd = rm.wrapping_mul(rs);
        if accumulate != 0 {
            rd = rd.wrapping_add((self.r(h) as u64) << 32 | self.r(l) as u64);
        }

        self.set_r(h, (rd >> 32) as u32);
        self.set_r(l, rd as u32);

        if save != 0 {
            let c = self.cpsr();
            c.z = rd == 0;
            c.n = rd >> 63 & 1 != 0;
        }
    }

    fn arm_instruction_software_interrupt(&mut self, _immediate: u32) {
        self.exception(Psr::SVC, 0x08);
    }

    fn arm_instruction_undefined(&mut self) {
        self.exception(Psr::UND, 0x04);
    }

    // ---- instructions-thumb.cpp ----
    fn thumb_instruction_alu(&mut self, d: u32, m: u32, mode: u32) {
        let rd = self.r(d);
        let rm = self.r(m);
        let c = self.arm_ref().processor.cpsr.c;
        match mode {
            0 => { let v = self.alu_bit(rd & rm); self.set_r(d, v) } //AND
            1 => { let v = self.alu_bit(rd ^ rm); self.set_r(d, v) } //EOR
            2 => { let v = self.alu_lsl(rd, rm as u8); let v = self.alu_bit(v); self.set_r(d, v) } //LSL
            3 => { let v = self.alu_lsr(rd, rm as u8); let v = self.alu_bit(v); self.set_r(d, v) } //LSR
            4 => { let v = self.alu_asr(rd, rm as u8); let v = self.alu_bit(v); self.set_r(d, v) } //ASR
            5 => { let v = self.alu_add(rd, rm, c); self.set_r(d, v) } //ADC
            6 => { let v = self.alu_sub(rd, rm, c); self.set_r(d, v) } //SBC
            7 => { let v = self.alu_ror(rd, rm as u8); let v = self.alu_bit(v); self.set_r(d, v) } //ROR
            8 => { self.alu_bit(rd & rm); } //TST
            9 => { let v = self.alu_sub(0, rm, true); self.set_r(d, v) } //NEG
            10 => { self.alu_sub(rd, rm, true); } //CMP
            11 => { self.alu_add(rd, rm, false); } //CMN
            12 => { let v = self.alu_bit(rd | rm); self.set_r(d, v) } //ORR
            13 => { let v = self.alu_mul(0, rm, rd); self.set_r(d, v) } //MUL
            14 => { let v = self.alu_bit(rd & !rm); self.set_r(d, v) } //BIC
            _ => { let v = self.alu_bit(!rm); self.set_r(d, v) } //MVN
        }
    }

    fn thumb_instruction_alu_extended(&mut self, d: u32, m: u32, mode: u32) {
        match mode {
            0 => { let v = self.r(d).wrapping_add(self.r(m)); self.set_r(d, v) } //ADD
            1 => { let (a, b) = (self.r(d), self.r(m)); self.alu_sub(a, b, true); } //SUBS
            2 => { let v = self.r(m); self.set_r(d, v) } //MOV
            _ => {}
        }
    }

    fn thumb_instruction_add_register(&mut self, immediate: u32, d: u32, mode: u32) {
        let v = match mode {
            0 => (self.r(15) & !3).wrapping_add(immediate * 4), //ADD pc
            _ => self.r(13).wrapping_add(immediate * 4),        //ADD sp
        };
        self.set_r(d, v);
    }

    fn thumb_instruction_adjust_immediate(&mut self, d: u32, n: u32, immediate: u32, mode: u32) {
        let rn = self.r(n);
        let v = match mode {
            0 => self.alu_add(rn, immediate, false), //ADD
            _ => self.alu_sub(rn, immediate, true),  //SUB
        };
        self.set_r(d, v);
    }

    fn thumb_instruction_adjust_register(&mut self, d: u32, n: u32, m: u32, mode: u32) {
        let (rn, rm) = (self.r(n), self.r(m));
        let v = match mode {
            0 => self.alu_add(rn, rm, false), //ADD
            _ => self.alu_sub(rn, rm, true),  //SUB
        };
        self.set_r(d, v);
    }

    fn thumb_instruction_adjust_stack(&mut self, immediate: u32, mode: u32) {
        let v = match mode {
            0 => self.r(13).wrapping_add(immediate * 4), //ADD
            _ => self.r(13).wrapping_sub(immediate * 4), //SUB
        };
        self.set_r(13, v);
    }

    fn thumb_instruction_branch_exchange(&mut self, m: u32) {
        let address = self.r(m);
        self.cpsr().t = address & 1 != 0;
        self.set_r(15, address);
    }

    fn thumb_instruction_branch_far_prefix(&mut self, displacement: i32) {
        let v = self.r(15).wrapping_add(((displacement as u32).wrapping_mul(2)) << 11);
        self.set_r(14, v);
    }

    fn thumb_instruction_branch_far_suffix(&mut self, displacement: u32) {
        let v = self.r(14).wrapping_add(displacement * 2);
        self.set_r(15, v);
        let a = self.arm_ref().pipeline.decode.address | 1;
        self.set_r(14, a);
    }

    fn thumb_instruction_branch_near(&mut self, displacement: i32) {
        let v = self.r(15).wrapping_add((displacement as u32).wrapping_mul(2));
        self.set_r(15, v);
    }

    fn thumb_instruction_branch_test(&mut self, displacement: i32, condition: u32) {
        if !self.alu_tst(condition) {
            return;
        }
        let v = self.r(15).wrapping_add((displacement as u32).wrapping_mul(2));
        self.set_r(15, v);
    }

    fn thumb_instruction_immediate(&mut self, immediate: u32, d: u32, mode: u32) {
        let rd = self.r(d);
        match mode {
            0 => { let v = self.alu_bit(immediate); self.set_r(d, v) } //MOV
            1 => { self.alu_sub(rd, immediate, true); } //CMP
            2 => { let v = self.alu_add(rd, immediate, false); self.set_r(d, v) } //ADD
            _ => { let v = self.alu_sub(rd, immediate, true); self.set_r(d, v) } //SUB
        }
    }

    fn thumb_instruction_load_literal(&mut self, displacement: u32, d: u32) {
        let address = (self.r(15) & !3).wrapping_add(displacement << 2);
        let v = self.arm_load(WORD | NONSEQUENTIAL, address);
        self.set_r(d, v);
    }

    fn thumb_instruction_move_byte_immediate(&mut self, d: u32, n: u32, offset: u32, mode: u32) {
        let address = self.r(n).wrapping_add(offset);
        match mode {
            0 => { let v = self.r(d); self.arm_store(BYTE | NONSEQUENTIAL, address, v) } //STRB
            _ => { let v = self.arm_load(BYTE | NONSEQUENTIAL, address); self.set_r(d, v) } //LDRB
        }
    }

    fn thumb_instruction_move_half_immediate(&mut self, d: u32, n: u32, offset: u32, mode: u32) {
        let address = self.r(n).wrapping_add(offset * 2);
        match mode {
            0 => { let v = self.r(d); self.arm_store(HALF | NONSEQUENTIAL, address, v) } //STRH
            _ => { let v = self.arm_load(HALF | NONSEQUENTIAL, address); self.set_r(d, v) } //LDRH
        }
    }

    fn thumb_instruction_move_multiple(&mut self, list: u32, n: u32, mode: u32) {
        let mut rn = self.r(n);

        for m in 0..8 {
            if list & 1 << m == 0 {
                continue;
            }
            match mode {
                0 => { let v = self.r(m); self.arm_write(WORD | NONSEQUENTIAL, rn, v) } //STMIA
                _ => { let v = self.arm_read(WORD | NONSEQUENTIAL, rn); self.set_r(m, v) } //LDMIA
            }
            rn = rn.wrapping_add(4);
        }

        if mode == 0 || list & 1 << n == 0 {
            self.set_r(n, rn);
        }
        if mode == 1 {
            self.arm_idle();
        }
    }

    fn thumb_instruction_move_register_offset(&mut self, d: u32, n: u32, m: u32, mode: u32) {
        let address = self.r(n).wrapping_add(self.r(m));
        let rd = self.r(d);
        match mode {
            0 => self.arm_store(WORD | NONSEQUENTIAL, address, rd), //STR
            1 => self.arm_store(HALF | NONSEQUENTIAL, address, rd), //STRH
            2 => self.arm_store(BYTE | NONSEQUENTIAL, address, rd), //STRB
            3 => { let v = self.arm_load(BYTE | NONSEQUENTIAL | SIGNED, address); self.set_r(d, v) } //LDSB
            4 => { let v = self.arm_load(WORD | NONSEQUENTIAL, address); self.set_r(d, v) } //LDR
            5 => { let v = self.arm_load(HALF | NONSEQUENTIAL, address); self.set_r(d, v) } //LDRH
            6 => { let v = self.arm_load(BYTE | NONSEQUENTIAL, address); self.set_r(d, v) } //LDRB
            _ => { let v = self.arm_load(HALF | NONSEQUENTIAL | SIGNED, address); self.set_r(d, v) } //LDSH
        }
    }

    fn thumb_instruction_move_stack(&mut self, immediate: u32, d: u32, mode: u32) {
        let address = self.r(13).wrapping_add(immediate * 4);
        match mode {
            0 => { let v = self.r(d); self.arm_store(WORD | NONSEQUENTIAL, address, v) } //STR
            _ => { let v = self.arm_load(WORD | NONSEQUENTIAL, address); self.set_r(d, v) } //LDR
        }
    }

    fn thumb_instruction_move_word_immediate(&mut self, d: u32, n: u32, offset: u32, mode: u32) {
        let address = self.r(n).wrapping_add(offset * 4);
        match mode {
            0 => { let v = self.r(d); self.arm_store(WORD | NONSEQUENTIAL, address, v) } //STR
            _ => { let v = self.arm_load(WORD | NONSEQUENTIAL, address); self.set_r(d, v) } //LDR
        }
    }

    fn thumb_instruction_shift_immediate(&mut self, d: u32, m: u32, immediate: u32, mode: u32) {
        let rm = self.r(m);
        let v = match mode {
            0 => self.alu_lsl(rm, immediate as u8),                                       //LSL
            1 => self.alu_lsr(rm, if immediate != 0 { immediate as u8 } else { 32 }),   //LSR
            _ => self.alu_asr(rm, if immediate != 0 { immediate as u8 } else { 32 }),   //ASR
        };
        let v = self.alu_bit(v);
        self.set_r(d, v);
    }

    fn thumb_instruction_software_interrupt(&mut self, _immediate: u32) {
        self.exception(Psr::SVC, 0x08);
    }

    fn thumb_instruction_stack_multiple(&mut self, list: u32, lrpc: u32, mode: u32) {
        let count = list.count_ones() + lrpc;
        let mut sp = match mode {
            0 => self.r(13).wrapping_sub(count * 4), //PUSH
            _ => self.r(13),                         //POP
        };

        let mut sequential = NONSEQUENTIAL;
        for m in 0..8 {
            if list & 1 << m == 0 {
                continue;
            }
            match mode {
                0 => { let v = self.r(m); self.arm_write(WORD | sequential, sp, v) } //PUSH
                _ => { let v = self.arm_read(WORD | sequential, sp); self.set_r(m, v) } //POP
            }
            sp = sp.wrapping_add(4);
            sequential = SEQUENTIAL;
        }

        if lrpc != 0 {
            match mode {
                0 => { let v = self.r(14); self.arm_write(WORD | sequential, sp, v) } //PUSH
                _ => { let v = self.arm_read(WORD | sequential, sp); self.set_r(15, v) } //POP
            }
        }

        if mode == 1 {
            self.arm_idle();
            let v = self.r(13).wrapping_add(count * 4); //POP
            self.set_r(13, v);
        } else {
            self.arm().pipeline.nonsequential = true;
            let v = self.r(13).wrapping_sub(count * 4); //PUSH
            self.set_r(13, v);
        }
    }

    fn thumb_instruction_undefined(&mut self) {
        self.exception(Psr::UND, 0x04);
    }
}
