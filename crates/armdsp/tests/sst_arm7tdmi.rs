//! SingleStepTests ARM7TDMI suite (https://github.com/SingleStepTests/ARM7TDMI,
//! generated from NanoBoyAdvance) run against the bsnes-derived core.
//!
//! The `.json.bin` files are read directly (format documented by the suite's
//! `transcode_json.py`) from `testdata/arm7tdmi/v1/` at the workspace root.
//! The test is skipped if the directory is missing.
//!
//! bsnes is the reference: where bsnes' ARM7TDMI differs from real hardware
//! (as modelled by NBA), the failing cases are classified by a whitelist
//! predicate (see `whitelist()`), each documented with the bsnes behaviour.

use armdsp::arm7tdmi::*;
use std::path::PathBuf;

const FILES: &[&str] = &[
    "arm_b_bl", "arm_bx", "arm_cdp", "arm_data_proc_immediate", "arm_data_proc_immediate_shift",
    "arm_data_proc_register_shift", "arm_ldm_stm", "arm_ldr_str_immediate_offset", "arm_ldr_str_register_offset",
    "arm_ldrh_strh", "arm_ldrsb_ldrsh", "arm_mcr_mrc", "arm_mrs", "arm_msr_imm", "arm_msr_reg", "arm_mul_mla",
    "arm_mull_mlal", "arm_stc_ldc", "arm_swi", "arm_swp", "thumb_add_cmp_mov_hi", "thumb_add_sp_or_pc",
    "thumb_add_sub", "thumb_add_sub_sp", "thumb_b", "thumb_bcc", "thumb_bl_blx_prefix", "thumb_bl_suffix",
    "thumb_bx", "thumb_data_proc", "thumb_ldm_stm", "thumb_ldr_pc_rel", "thumb_ldr_str_imm_offset",
    "thumb_ldr_str_reg_offset", "thumb_ldr_str_sp_rel", "thumb_ldrb_strb_imm_offset",
    "thumb_ldrh_strh_imm_offset", "thumb_ldrh_strh_reg_offset", "thumb_ldrsb_strb_reg_offset",
    "thumb_ldrsh_ldrsb_reg_offset", "thumb_lsl_lsr_asr", "thumb_mov_cmp_add_sub", "thumb_push_pop", "thumb_swi",
    "thumb_undefined_bcc",
];

#[derive(Clone, Debug, Default)]
struct State {
    r: [u32; 16],
    fiq: [u32; 7],
    svc: [u32; 2],
    abt: [u32; 2],
    irq: [u32; 2],
    und: [u32; 2],
    cpsr: u32,
    spsr: [u32; 5], //fiq, svc, abt, irq, und
}

#[derive(Clone, Copy, Debug)]
struct Txn {
    kind: u32, //0 = code read, 1 = data read, 2 = write
    size: u32,
    addr: u32,
    data: u32,
}

#[derive(Clone, Debug)]
struct Test {
    initial: State,
    fin: State,
    txns: Vec<Txn>,
    opcode: u32,
    base_addr: u32,
}

fn u32_at(b: &[u8], p: usize) -> u32 {
    u32::from_le_bytes(b[p..p + 4].try_into().unwrap())
}

fn load_state(b: &[u8], p: usize) -> (usize, State) {
    let sz = u32_at(b, p) as usize;
    let v: Vec<u32> = (0..40).map(|i| u32_at(b, p + 8 + i * 4)).collect();
    let mut s = State::default();
    s.r.copy_from_slice(&v[0..16]);
    s.fiq.copy_from_slice(&v[16..23]);
    s.svc.copy_from_slice(&v[23..25]);
    s.abt.copy_from_slice(&v[25..27]);
    s.irq.copy_from_slice(&v[27..29]);
    s.und.copy_from_slice(&v[29..31]);
    s.cpsr = v[31];
    s.spsr.copy_from_slice(&v[32..37]);
    (sz, s)
}

fn parse(buf: &[u8]) -> Vec<Test> {
    assert_eq!(u32_at(buf, 0), 0xD33DBAE0, "bad magic");
    let n = u32_at(buf, 4) as usize;
    let mut p = 8;
    let mut tests = Vec::with_capacity(n);
    for _ in 0..n {
        let full = u32_at(buf, p) as usize;
        let mut q = p + 4;
        let (sz, initial) = load_state(buf, q);
        q += sz;
        let (sz, fin) = load_state(buf, q);
        q += sz;
        let tsz = u32_at(buf, q) as usize;
        let count = u32_at(buf, q + 8) as usize;
        let txns = (0..count)
            .map(|i| {
                let o = q + 12 + i * 24;
                Txn { kind: u32_at(buf, o), size: u32_at(buf, o + 4), addr: u32_at(buf, o + 8), data: u32_at(buf, o + 12) }
            })
            .collect();
        q += tsz;
        let opcode = u32_at(buf, q + 8);
        let base_addr = u32_at(buf, q + 12);
        tests.push(Test { initial, fin, txns, opcode, base_addr });
        p += full;
    }
    tests
}

struct Bus {
    st: Arm7tdmiState,
    txns: Vec<Txn>,
    used: Vec<bool>,
    base_addr: u32,
    opcode: u32,
    writes: Vec<(u32, u32, u32)>, //(size, addr, data)
    bad_read: bool,
}

impl Arm7tdmi for Bus {
    fn arm(&mut self) -> &mut Arm7tdmiState {
        &mut self.st
    }
    fn arm_ref(&self) -> &Arm7tdmiState {
        &self.st
    }
    fn step(&mut self, _clocks: u32) {}
    fn sleep(&mut self) {}
    fn get(&mut self, mode: u32, addr: u32) -> u32 {
        if mode & PREFETCH != 0 {
            return if addr == self.base_addr { self.opcode } else { addr };
        }
        let size = if mode & WORD != 0 { 4 } else if mode & HALF != 0 { 2 } else { 1 };
        for (i, t) in self.txns.iter().enumerate() {
            if t.kind == 1 && !self.used[i] && (t.addr == addr || t.addr & !(size - 1) == addr & !(size - 1)) {
                self.used[i] = true;
                return t.data;
            }
        }
        self.bad_read = true;
        0
    }
    fn set(&mut self, mode: u32, addr: u32, word: u32) {
        let size = if mode & WORD != 0 { 4 } else if mode & HALF != 0 { 2 } else { 1 };
        self.writes.push((size, addr, word));
    }
}

fn setup(t: &Test) -> Bus {
    let i = &t.initial;
    let mut st = Arm7tdmiState::default();
    let p = &mut st.processor;
    p.r = i.r;
    p.fiq.r8 = i.fiq[0];
    p.fiq.r9 = i.fiq[1];
    p.fiq.r10 = i.fiq[2];
    p.fiq.r11 = i.fiq[3];
    p.fiq.r12 = i.fiq[4];
    p.fiq.r13 = i.fiq[5];
    p.fiq.r14 = i.fiq[6];
    p.svc.r13 = i.svc[0];
    p.svc.r14 = i.svc[1];
    p.abt.r13 = i.abt[0];
    p.abt.r14 = i.abt[1];
    p.irq.r13 = i.irq[0];
    p.irq.r14 = i.irq[1];
    p.und.r13 = i.und[0];
    p.und.r14 = i.und[1];
    p.fiq.spsr = Psr::from_u32(i.spsr[0]);
    p.svc.spsr = Psr::from_u32(i.spsr[1]);
    p.abt.spsr = Psr::from_u32(i.spsr[2]);
    p.irq.spsr = Psr::from_u32(i.spsr[3]);
    p.und.spsr = Psr::from_u32(i.spsr[4]);
    p.cpsr = Psr::from_u32(i.cpsr);
    // Note: the suite's R[] is the user/system bank (r8..r14 included);
    // banked copies live in R_fiq/R_svc/..., exactly like bsnes' storage.
    let thumb = i.cpsr & 0x20 != 0;
    let size = if thumb { 2 } else { 4 };
    let r15 = i.r[15];
    st.processor.r[15] = r15.wrapping_sub(size);
    st.pipeline.reload = false;
    st.pipeline.nonsequential = false;
    st.pipeline.decode = PipelineInstruction { address: r15.wrapping_sub(2 * size), instruction: t.opcode, thumb };
    st.pipeline.fetch = PipelineInstruction { address: r15.wrapping_sub(size), instruction: 0, thumb };
    let n = t.txns.len();
    Bus { st, txns: t.txns.clone(), used: vec![false; n], base_addr: t.base_addr, opcode: t.opcode, writes: vec![], bad_read: false }
}

#[derive(Clone, Debug, PartialEq)]
enum Field {
    R(usize),
    Cpsr,
    Spsr(usize),
    Bank(&'static str),
    Write(usize),
    WriteCount,
    BadRead,
}

#[derive(Clone, Debug)]
struct Diff {
    field: Field,
    got: u32,
    exp: u32,
    text: String,
}

/// Returns the list of mismatches (empty = pass).
fn check(t: &Test, bus: &mut Bus) -> Vec<Diff> {
    let mut d = vec![];
    let mut push = |field: Field, got: u32, exp: u32, text: String| d.push(Diff { field, got, exp, text });
    let f = &t.fin;
    let st = &mut bus.st;
    // R15: NBA's final R15 = next instruction + 2*size (pipeline refilled);
    // bsnes defers the refill (pipeline.reload) to the next instruction().
    let thumb = st.processor.cpsr.t;
    let size = if thumb { 2 } else { 4 };
    let r15 = if st.pipeline.reload {
        let mask = if thumb { 1 } else { 3 };
        (st.processor.r[15] & !mask).wrapping_add(2 * size)
    } else {
        st.processor.r[15].wrapping_add(size)
    };
    for n in 0..16 {
        let v = if n == 15 { r15 } else { st.processor.r[n] };
        if v != f.r[n] {
            push(Field::R(n), v, f.r[n], format!("r{n}={v:08x} exp {:08x}", f.r[n]));
        }
    }
    // bsnes' PSR only stores M, T, F, I, V, C, Z, N.
    const MASK: u32 = 0xf000_00ff;
    let cpsr = st.processor.cpsr.get();
    if cpsr != f.cpsr & MASK {
        push(Field::Cpsr, cpsr, f.cpsr & MASK, format!("cpsr={cpsr:08x} exp {:08x}", f.cpsr));
    }
    let p = st.processor;
    let spsr = [p.fiq.spsr, p.svc.spsr, p.abt.spsr, p.irq.spsr, p.und.spsr];
    for k in 0..5 {
        if spsr[k].get() != f.spsr[k] & MASK {
            push(Field::Spsr(k), spsr[k].get(), f.spsr[k] & MASK, format!("spsr[{k}]={:08x} exp {:08x}", spsr[k].get(), f.spsr[k]));
        }
    }
    let banks: [(&'static str, [u32; 2], [u32; 2]); 4] = [
        ("svc", [p.svc.r13, p.svc.r14], f.svc),
        ("abt", [p.abt.r13, p.abt.r14], f.abt),
        ("irq", [p.irq.r13, p.irq.r14], f.irq),
        ("und", [p.und.r13, p.und.r14], f.und),
    ];
    for (m, got, exp) in banks {
        for k in 0..2 {
            if got[k] != exp[k] {
                push(Field::Bank(m), got[k], exp[k], format!("{m} r{}={:08x} exp {:08x}", 13 + k, got[k], exp[k]));
            }
        }
    }
    let got = [p.fiq.r8, p.fiq.r9, p.fiq.r10, p.fiq.r11, p.fiq.r12, p.fiq.r13, p.fiq.r14];
    for k in 0..7 {
        if got[k] != f.fiq[k] {
            push(Field::Bank("fiq"), got[k], f.fiq[k], format!("fiq r{}={:08x} exp {:08x}", 8 + k, got[k], f.fiq[k]));
        }
    }
    // Memory writes (order + address + data masked to access size).
    let exp_w: Vec<&Txn> = t.txns.iter().filter(|x| x.kind == 2).collect();
    if exp_w.len() != bus.writes.len() {
        push(Field::WriteCount, bus.writes.len() as u32, exp_w.len() as u32, format!("writes {:x?} exp {:x?}", bus.writes, exp_w));
    } else {
        for (i, (w, e)) in bus.writes.iter().zip(exp_w).enumerate() {
            let mask = if w.0 == 4 { !0 } else { (1u32 << (w.0 * 8)) - 1 };
            if w.0 != e.size || w.1 & !(w.0 - 1) != e.addr & !(e.size - 1) {
                push(Field::WriteCount, 0, 1, format!("write {w:x?} exp {e:x?}"));
            } else if w.2 & mask != e.data & mask {
                push(Field::Write(i), w.2 & mask, e.data & mask, format!("write {w:x?} exp {e:x?}"));
            }
        }
    }
    if bus.bad_read {
        push(Field::BadRead, 0, 0, "unmatched data read".into());
    }
    d
}

/// Register `n` as seen from the state's current mode.
fn reg_view(s: &State, n: u32) -> u32 {
    let m = s.cpsr & 31;
    let n = n as usize;
    match (m, n) {
        (0x11, 8..=14) => s.fiq[n - 8],
        (0x13, 13..=14) => s.svc[n - 13],
        (0x17, 13..=14) => s.abt[n - 13],
        (0x12, 13..=14) => s.irq[n - 13],
        (0x1b, 13..=14) => s.und[n - 13],
        _ => s.r[n],
    }
}

fn valid_mode(m: u32) -> bool {
    matches!(m & 31, 0x10 | 0x11 | 0x12 | 0x13 | 0x17 | 0x1b | 0x1f)
}

/// Known bsnes-vs-hardware (NBA) deviations. Returns a category name when
/// the failing test is explained by documented bsnes behaviour (or by an
/// architecturally UNPREDICTABLE encoding where bsnes and NBA legitimately
/// differ). Each category is documented below.
fn whitelist(file: &str, t: &Test, d: &[Diff]) -> Option<&'static str> {
    let o = t.opcode;
    let thumb = t.initial.cpsr & 0x20 != 0;
    let only = |pred: &dyn Fn(&Diff) -> bool| d.iter().all(pred);
    let bits = |lo: u32, n: u32| o >> lo & ((1 << n) - 1);
    let init_mode = t.initial.cpsr & 31;

    // [pc-align] Writing an unaligned value to PC: bsnes' pipeline reload
    // clears r15 bits 0-1 (ARM) / bit 0 (THUMB); NBA keeps them in R15.
    // Execution continues at the same (aligned) address in both.
    let pc_low_only = |x: &Diff| x.field == Field::R(15) && (x.got ^ x.exp) & !3 == 0;
    if only(&pc_low_only) {
        return Some("pc-align");
    }

    // [invalid-mode] The initial or resulting CPSR/SPSR mode is not a valid
    // ARM mode. bsnes stores the raw 5 bits (r()/spsr() fall back to the
    // user bank / a scratch SPSR); NBA treats bit 4 / bank selection
    // differently. UNPREDICTABLE on hardware.
    if !valid_mode(t.initial.cpsr) || !valid_mode(t.fin.cpsr) {
        return Some("invalid-mode");
    }

    if !thumb {
        let cls = o >> 25 & 7;
        // data processing
        if file.starts_with("arm_data_proc") {
            let n = bits(16, 4);
            let dd = bits(12, 4);
            let reg_shift = cls == 0 && o & 0x10 != 0;
            // [pc+12] With a register-specified shift, hardware reads PC
            // operands as PC+12; bsnes adds +4 only for Rm/Rs, not for Rn.
            if reg_shift && n == 15 {
                return Some("dp-regshift-rn-pc");
            }
            // [dp-regshift-rs-pc] Rs=15 is UNPREDICTABLE; bsnes uses PC+12
            // (r(15)+4) as the shift amount, NBA uses PC+8.
            if reg_shift && bits(8, 4) == 15 {
                return Some("dp-regshift-rs-pc");
            }
            // [dp-pc-dest] Rd=15: bsnes flushes via reload (aligning PC); with
            // S=1 in USR/SYS mode (no SPSR) the result is UNPREDICTABLE.
            if dd == 15 {
                return Some("dp-pc-dest");
            }
        }
        if file == "arm_mrs" {
            let dd = bits(12, 4);
            // [mrs-pc] MRS to r15 (UNPREDICTABLE): bsnes reloads the pipeline,
            // NBA writes R15 without a flush.
            if dd == 15 {
                return Some("mrs-pc");
            }
            // [mrs-spsr-usr] MRS Rd,SPSR in USR/SYS: bsnes leaves Rd unchanged
            // (early return), NBA returns CPSR. UNPREDICTABLE.
            if o & 1 << 22 != 0 && (init_mode == 0x10 || init_mode == 0x1f) {
                return Some("mrs-spsr-usr");
            }
        }
        if file == "arm_msr_reg" || file == "arm_msr_imm" {
            // [msr-invalid-mode] MSR writing an invalid mode value to the
            // control field (e.g. M4=0 26-bit modes): bsnes stores the raw
            // 5 bits; NBA forces M4=1. UNPREDICTABLE on ARMv4.
            let data = if file == "arm_msr_reg" {
                let m = bits(0, 4);
                if m == 15 { t.initial.r[15] } else { reg_view(&t.initial, m) }
            } else {
                bits(0, 8).rotate_right(bits(8, 4) * 2)
            };
            let spsr = o & 1 << 22 != 0;
            let privileged = init_mode != 0x10;
            if bits(16, 1) == 1 && (spsr || privileged) && !valid_mode(data) {
                return Some("msr-invalid-mode");
            }
        }
        if file == "arm_mul_mla" || file == "arm_mull_mlal" {
            let regs = [bits(0, 4), bits(8, 4), bits(12, 4), bits(16, 4)];
            // [mul-r15] r15 as any MUL/MLA/MULL operand: UNPREDICTABLE.
            if regs.contains(&15) {
                return Some("mul-r15");
            }
            // [mul-carry] MULS/MLAS/MULLS: ARM7TDMI sets C to an internal
            // Booth-multiplier value (and MULL also V); bsnes leaves C/V unchanged.
            if only(&|x: &Diff| x.field == Field::Cpsr && (x.got ^ x.exp) & !0x3000_0000 == 0) {
                return Some("mul-carry");
            }
            // [mul-overlap] MUL Rd==Rm, MULL RdHi==RdLo or either ==Rm:
            // UNPREDICTABLE.
            let overlap = if file == "arm_mull_mlal" {
                regs[2] == regs[3] || regs[2] == regs[0] || regs[3] == regs[0]
            } else {
                regs[3] == regs[0]
            };
            if overlap {
                return Some("mul-overlap");
            }
        }
        // Load/store single (word/byte, halfword, signed), swap.
        if file.starts_with("arm_ldr") || file == "arm_swp" {
            let n = bits(16, 4);
            let dd = bits(12, 4);
            let load = o & 1 << 20 != 0;
            let wb = o & 1 << 21 != 0 || o & 1 << 24 == 0;
            // [str-pc] Storing r15 (STR/STRB/STRH/SWP Rm=15): hardware stores
            // PC+12, bsnes stores PC+8.
            let store_src = if file == "arm_swp" { bits(0, 4) } else { dd };
            if (file == "arm_swp" || !load) && store_src == 15
                && only(&|x: &Diff| matches!(x.field, Field::Write(_)) || pc_low_only(x))
            {
                return Some("str-pc");
            }
            // [ldst-pc-base] Rn=15 with writeback (NBA writes back PC+12 and
            // keeps the low bits), or SWP with any r15 operand: UNPREDICTABLE.
            if (n == 15 && wb) || (file == "arm_swp" && (n == 15 || dd == 15 || bits(0, 4) == 15)) {
                return Some("ldst-unpredictable");
            }
        }
        if file == "arm_ldm_stm" {
            let n = bits(16, 4);
            let list = o & 0xffff;
            let load = o & 1 << 20 != 0;
            let wb = o & 1 << 21 != 0;
            let s = o & 1 << 22 != 0;
            // [ldm-empty] empty register list: hardware transfers r15 and
            // adjusts the base by 0x40; bsnes transfers nothing.
            if list == 0 {
                return Some("ldm-stm-empty-list");
            }
            // [stm-pc] STM storing r15: hardware stores PC+12, bsnes PC+8.
            if !load && list & 0x8000 != 0 && only(&|x: &Diff| matches!(x.field, Field::Write(_))) {
                return Some("stm-pc");
            }
            // [stm-wb-base] STM with writeback and Rn in the list but not
            // first: hardware stores the updated base; bsnes stores the
            // original (writeback applied after the transfer).
            if !load && wb && list & 1 << n != 0 && list.trailing_zeros() != n {
                return Some("stm-writeback-base");
            }
            // [ldm-wb-base] LDM with writeback and Rn in the list: ARM7TDMI
            // keeps the written-back base if Rn is not last; bsnes keeps the
            // loaded value.
            if load && wb && list & 1 << n != 0 {
                return Some("ldm-writeback-base");
            }
            // [ldm-stm-user] S bit (user-bank transfer / CPSR restore) with
            // writeback, or in USR/SYS mode, or r15 as base: UNPREDICTABLE.
            let usr_sys = init_mode == 0x10 || init_mode == 0x1f;
            if (s && wb) || (s && usr_sys) || n == 15 {
                return Some("ldm-stm-unpredictable");
            }
            // [ldm-pc] LDM loading r15 with unaligned value -> pc-align.
        }
        if file == "arm_bx" {
            // BX with an ARM target whose bit 1 is set: see pc-align.
        }
    } else {
        let alu = (o & 0xfc00) == 0x4000;
        let alu_mode = bits(6, 4);
        // [thumb-bx-h1] BX with H1 (bit 7) set: bsnes' decode table leaves
        // 0x4780-0x47ff unbound (=> undefined instruction exception); the
        // ARM7TDMI ignores H1 and performs BX.
        if o & 0xff80 == 0x4780 {
            return Some("thumb-bx-h1-undefined");
        }
        // [thumb-stale-carry] bsnes' THUMB logical ops (AND/EOR/TST/ORR/
        // BIC/MVN ALU forms, MOV #imm) call BIT() without first reloading
        // `carry` from CPSR.C, so C receives a stale value; hardware leaves
        // C unchanged. (ARM mode, which the ST018 uses, is unaffected.)
        let stale = (alu && matches!(alu_mode, 0 | 1 | 8 | 12 | 14 | 15)) || (o & 0xf800) == 0x2000;
        let c_only = |x: &Diff| x.field == Field::Cpsr && (x.got ^ x.exp) == 1 << 29;
        if stale && only(&c_only) {
            return Some("thumb-stale-carry");
        }
        // [thumb-mul-carry] MUL: hardware sets C to a Booth value; bsnes
        // leaves C unchanged.
        if alu && alu_mode == 13 && only(&c_only) {
            return Some("mul-carry");
        }
        // [thumb-ldm-stm-empty] empty list (LDMIA/STMIA/PUSH/POP): hardware
        // transfers r15 and adjusts by 0x40; bsnes transfers nothing.
        if ((o & 0xf000) == 0xc000 && o & 0xff == 0) || ((o & 0xf600) == 0xb400 && o & 0x1ff == 0) {
            return Some("ldm-stm-empty-list");
        }
        // [stm-wb-base] STMIA with Rn in the list but not lowest: hardware
        // stores the updated base, bsnes the original.
        if (o & 0xf800) == 0xc000 && o & 1 << bits(8, 3) != 0 && (o & 0xff).trailing_zeros() != bits(8, 3) {
            return Some("stm-writeback-base");
        }
    }
    None
}

#[test]
fn singlesteptests_arm7tdmi() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/arm7tdmi/v1");
    if !dir.exists() {
        eprintln!("skipping: {} not found", dir.display());
        return;
    }
    let verbose = std::env::var("SST_VERBOSE").ok().map(|v| v.parse::<usize>().unwrap_or(5));
    let only = std::env::var("SST_ONLY").ok();
    // Debug aid: SST_DISABLE=cat1,cat2 treats those whitelist categories as failures.
    let disabled: Vec<String> =
        std::env::var("SST_DISABLE").map(|v| v.split(',').map(String::from).collect()).unwrap_or_default();
    let disabled = &disabled;
    let results: Vec<_> = std::thread::scope(|scope| {
        let handles: Vec<_> = FILES
            .iter()
            .filter(|f| only.as_deref().map_or(true, |o| f.contains(o)))
            .map(|&file| {
                let dir = dir.clone();
                scope.spawn(move || {
                    let path = dir.join(format!("{file}.json.bin"));
                    let Ok(buf) = std::fs::read(&path) else { return (file, 0, 0, 0, vec![], vec![]) };
                    let tests = parse(&buf);
                    let (mut pass, mut wl, mut fail) = (0, 0, 0);
                    let mut cats: Vec<(&'static str, usize)> = vec![];
                    let mut samples = vec![];
                    for t in &tests {
                        let mut bus = setup(t);
                        bus.instruction();
                        let errs = check(t, &mut bus);
                        if errs.is_empty() {
                            pass += 1;
                        } else if let Some(c) = whitelist(file, t, &errs).filter(|c| !disabled.iter().any(|x| x == c)) {
                            wl += 1;
                            match cats.iter_mut().find(|x| x.0 == c) {
                                Some(x) => x.1 += 1,
                                None => cats.push((c, 1)),
                            }
                        } else {
                            fail += 1;
                            if samples.len() < verbose.unwrap_or(0) {
                                samples.push(format!(
                                    "  op={:08x} cpsr={:08x} r15={:08x}: {}",
                                    t.opcode, t.initial.cpsr, t.initial.r[15], errs.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join("; ")
                                ));
                            }
                        }
                    }
                    (file, pass, wl, fail, cats, samples)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    let mut total_fail = 0;
    let (mut tp, mut tw) = (0, 0);
    for (file, pass, wl, fail, cats, samples) in &results {
        println!("{file:36} pass {pass:6} whitelisted {wl:6} fail {fail:6} {cats:?}");
        for s in samples {
            println!("{s}");
        }
        total_fail += fail;
        tp += pass;
        tw += wl;
    }
    println!("TOTAL pass {tp} whitelisted {tw} fail {total_fail}");
    assert_eq!(total_fail, 0, "unexplained ARM7TDMI mismatches");
}
