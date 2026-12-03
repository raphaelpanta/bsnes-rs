//! Instruction decode tables (port of bsnes `armInitialize()` /
//! `thumbInitialize()` from `processor/arm7tdmi/instruction.cpp`).
//!
//! bsnes binds one std::function per table slot; here each slot stores an
//! opcode-class id, and the operands are extracted from the opcode at
//! dispatch time using exactly the same bit ranges as the bsnes `arguments`
//! macros / bound loop variables.

use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ArmOp {
    None,
    Branch,
    BranchExchangeRegister,
    DataImmediate,
    DataImmediateShift,
    DataRegisterShift,
    LoadImmediate,
    LoadRegister,
    MemorySwap,
    MoveHalfImmediate,
    MoveHalfRegister,
    MoveImmediateOffset,
    MoveMultiple,
    MoveRegisterOffset,
    MoveToRegisterFromStatus,
    MoveToStatusFromImmediate,
    MoveToStatusFromRegister,
    Multiply,
    MultiplyLong,
    SoftwareInterrupt,
    Undefined,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ThumbOp {
    None,
    Alu,
    AluExtended,
    AddRegister,
    AdjustImmediate,
    AdjustRegister,
    AdjustStack,
    BranchExchange,
    BranchFarPrefix,
    BranchFarSuffix,
    BranchNear,
    BranchTest,
    Immediate,
    LoadLiteral,
    MoveByteImmediate,
    MoveHalfImmediate,
    MoveMultiple,
    MoveRegisterOffset,
    MoveStack,
    MoveWordImmediate,
    ShiftImmediate,
    SoftwareInterrupt,
    StackMultiple,
    Undefined,
}

pub struct Tables {
    pub arm: [ArmOp; 4096],
    pub thumb: Box<[ThumbOp; 65536]>,
}

/// Does `bits` (MSB-first, `width` bits) match pattern `pat`?
/// '0'/'1' must match; any other non-space char is a wildcard.
fn matches(pat: &str, bits: u32, width: u32) -> bool {
    let mut pos = width;
    for ch in pat.chars() {
        if ch == ' ' || ch == '_' {
            continue;
        }
        pos -= 1;
        let b = bits >> pos & 1;
        match ch {
            '0' if b != 0 => return false,
            '1' if b != 1 => return false,
            _ => {}
        }
    }
    debug_assert_eq!(pos, 0);
    true
}

fn build_arm() -> [ArmOp; 4096] {
    let mut t = [ArmOp::None; 4096];
    // Index = opcode bits 27..20 (hi) and 7..4 (lo).
    // Exclusion for data processing: TST/TEQ/CMP/CMN without S bit.
    let dp_ok = |hi: u32| {
        let mode = hi >> 1 & 15;
        let save = hi & 1;
        !((8..=11).contains(&mode) && save == 0)
    };
    type Rule<'a> = (&'a str, &'a str, ArmOp, bool);
    let rules: [Rule; 19] = [
        ("101? ????", "????", ArmOp::Branch, false),
        ("0001 0010", "0001", ArmOp::BranchExchangeRegister, false),
        ("001? ????", "????", ArmOp::DataImmediate, true),
        ("000? ????", "???0", ArmOp::DataImmediateShift, true),
        ("000? ????", "0??1", ArmOp::DataRegisterShift, true),
        ("000? ?1?1", "11?1", ArmOp::LoadImmediate, false),
        ("000? ?0?1", "11?1", ArmOp::LoadRegister, false),
        ("0001 0?00", "1001", ArmOp::MemorySwap, false),
        ("000? ?1??", "1011", ArmOp::MoveHalfImmediate, false),
        ("000? ?0??", "1011", ArmOp::MoveHalfRegister, false),
        ("010? ????", "????", ArmOp::MoveImmediateOffset, false),
        ("100? ????", "????", ArmOp::MoveMultiple, false),
        ("011? ????", "???0", ArmOp::MoveRegisterOffset, false),
        ("0001 0?00", "0000", ArmOp::MoveToRegisterFromStatus, false),
        ("0011 0?10", "????", ArmOp::MoveToStatusFromImmediate, false),
        ("0001 0?10", "0000", ArmOp::MoveToStatusFromRegister, false),
        ("0000 00??", "1001", ArmOp::Multiply, false),
        ("0000 1???", "1001", ArmOp::MultiplyLong, false),
        ("1111 ????", "????", ArmOp::SoftwareInterrupt, false),
    ];
    for (hp, lp, op, dp) in rules {
        for index in 0..4096u32 {
            let hi = index >> 4;
            let lo = index & 15;
            if !matches(hp, hi, 8) || !matches(lp, lo, 4) {
                continue;
            }
            if dp && !dp_ok(hi) {
                continue;
            }
            assert_eq!(t[index as usize], ArmOp::None, "arm table overlap at {index:#x}");
            t[index as usize] = op;
        }
    }
    for slot in t.iter_mut() {
        if *slot == ArmOp::None {
            *slot = ArmOp::Undefined;
        }
    }
    t
}

fn build_thumb() -> Box<[ThumbOp; 65536]> {
    let mut t = Box::new([ThumbOp::None; 65536]);
    type Rule<'a> = (&'a str, ThumbOp, fn(u32) -> bool);
    let any: fn(u32) -> bool = |_| true;
    let rules: [Rule; 22] = [
        ("0100 00?? ???? ????", ThumbOp::Alu, any),
        ("0100 01?? ???? ????", ThumbOp::AluExtended, |op| (op >> 8 & 3) != 3),
        ("1010 ???? ???? ????", ThumbOp::AddRegister, any),
        ("0001 11?? ???? ????", ThumbOp::AdjustImmediate, any),
        ("0001 10?? ???? ????", ThumbOp::AdjustRegister, any),
        ("1011 0000 ???? ????", ThumbOp::AdjustStack, any),
        ("0100 0111 0??? ????", ThumbOp::BranchExchange, any),
        ("1111 0??? ???? ????", ThumbOp::BranchFarPrefix, any),
        ("1111 1??? ???? ????", ThumbOp::BranchFarSuffix, any),
        ("1110 0??? ???? ????", ThumbOp::BranchNear, any),
        ("1101 ???? ???? ????", ThumbOp::BranchTest, |op| (op >> 8 & 15) != 15),
        ("001? ???? ???? ????", ThumbOp::Immediate, any),
        ("0100 1??? ???? ????", ThumbOp::LoadLiteral, any),
        ("0111 ???? ???? ????", ThumbOp::MoveByteImmediate, any),
        ("1000 ???? ???? ????", ThumbOp::MoveHalfImmediate, any),
        ("1100 ???? ???? ????", ThumbOp::MoveMultiple, any),
        ("0101 ???? ???? ????", ThumbOp::MoveRegisterOffset, any),
        ("1001 ???? ???? ????", ThumbOp::MoveStack, any),
        ("0110 ???? ???? ????", ThumbOp::MoveWordImmediate, any),
        ("000? ???? ???? ????", ThumbOp::ShiftImmediate, |op| (op >> 11 & 3) != 3),
        ("1101 1111 ???? ????", ThumbOp::SoftwareInterrupt, any),
        ("1011 ?10? ???? ????", ThumbOp::StackMultiple, any),
    ];
    for (pat, op, ok) in rules {
        for id in 0..65536u32 {
            if !matches(pat, id, 16) || !ok(id) {
                continue;
            }
            assert_eq!(t[id as usize], ThumbOp::None, "thumb table overlap at {id:#x}");
            t[id as usize] = op;
        }
    }
    for slot in t.iter_mut() {
        if *slot == ThumbOp::None {
            *slot = ThumbOp::Undefined;
        }
    }
    t
}

pub fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| Tables { arm: build_arm(), thumb: build_thumb() })
}
