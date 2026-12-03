//! ARM7TDMI register file, PSR and pipeline state
//! (port of bsnes `processor/arm7tdmi/arm7tdmi.hpp` + `registers.cpp`).

/// Memory access type flags (bsnes `ARM7TDMI::Nonsequential` ... `Signed`).
pub const NONSEQUENTIAL: u32 = 1 << 0; //N cycle
pub const SEQUENTIAL: u32 = 1 << 1; //S cycle
pub const PREFETCH: u32 = 1 << 2; //instruction fetch
pub const BYTE: u32 = 1 << 3; // 8-bit access
pub const HALF: u32 = 1 << 4; //16-bit access
pub const WORD: u32 = 1 << 5; //32-bit access
pub const LOAD: u32 = 1 << 6; //load operation
pub const STORE: u32 = 1 << 7; //store operation
pub const SIGNED: u32 = 1 << 8; //sign-extend

/// Processor status register. Only the bits bsnes models are stored
/// (mode, T, F, I, V, C, Z, N); reserved bits 8..27 read back as zero.
#[derive(savestate::Serializable, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Psr {
    pub m: u8, //mode (5 bits)
    pub t: bool, //thumb
    pub f: bool, //fiq
    pub i: bool, //irq
    pub v: bool, //overflow
    pub c: bool, //carry
    pub z: bool, //zero
    pub n: bool, //negative
}

impl Psr {
    pub const USR: u8 = 0x10; //user
    pub const FIQ: u8 = 0x11; //fast interrupt
    pub const IRQ: u8 = 0x12; //interrupt
    pub const SVC: u8 = 0x13; //service
    pub const ABT: u8 = 0x17; //abort
    pub const UND: u8 = 0x1b; //undefined
    pub const SYS: u8 = 0x1f; //system

    #[inline]
    pub fn get(&self) -> u32 {
        (self.m as u32)
            | (self.t as u32) << 5
            | (self.f as u32) << 6
            | (self.i as u32) << 7
            | (self.v as u32) << 28
            | (self.c as u32) << 29
            | (self.z as u32) << 30
            | (self.n as u32) << 31
    }

    #[inline]
    pub fn set(&mut self, data: u32) {
        self.m = (data & 31) as u8;
        self.t = data >> 5 & 1 != 0;
        self.f = data >> 6 & 1 != 0;
        self.i = data >> 7 & 1 != 0;
        self.v = data >> 28 & 1 != 0;
        self.c = data >> 29 & 1 != 0;
        self.z = data >> 30 & 1 != 0;
        self.n = data >> 31 & 1 != 0;
    }

    pub fn from_u32(data: u32) -> Self {
        let mut psr = Psr::default();
        psr.set(data);
        psr
    }
}

/// FIQ bank: r8..r14 + SPSR.
#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
pub struct FiqBank {
    pub r8: u32,
    pub r9: u32,
    pub r10: u32,
    pub r11: u32,
    pub r12: u32,
    pub r13: u32,
    pub r14: u32,
    pub spsr: Psr,
}

/// IRQ/SVC/ABT/UND bank: r13, r14 + SPSR.
#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
pub struct Bank {
    pub r13: u32,
    pub r14: u32,
    pub spsr: Psr,
}

/// bsnes `ARM7TDMI::Processor`. `r[0..16]` are the user/system registers
/// (r8..r14 being the non-FIQ / user bank).
#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
pub struct Processor {
    pub r: [u32; 16],
    pub cpsr: Psr,
    pub fiq: FiqBank,
    pub irq: Bank,
    pub svc: Bank,
    pub abt: Bank,
    pub und: Bank,
}

#[derive(savestate::Serializable, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipelineInstruction {
    pub address: u32,
    pub instruction: u32,
    pub thumb: bool, //not used by fetch stage
}

#[derive(savestate::Serializable, Clone, Copy, Debug)]
pub struct Pipeline {
    pub reload: bool,
    pub nonsequential: bool,
    pub fetch: PipelineInstruction,
    pub decode: PipelineInstruction,
    pub execute: PipelineInstruction,
}

impl Default for Pipeline {
    fn default() -> Self {
        Pipeline {
            reload: true,
            nonsequential: true,
            fetch: Default::default(),
            decode: Default::default(),
            execute: Default::default(),
        }
    }
}

/// Complete ARM7TDMI core state (everything in bsnes' `ARM7TDMI` struct
/// except the virtual bus interface and the disassembler).
#[derive(savestate::Serializable, Clone, Debug, Default)]
pub struct Arm7tdmiState {
    pub processor: Processor,
    pub pipeline: Pipeline,
    pub opcode: u32,
    pub carry: bool,
    pub irq: bool,
    /// Deviation: bsnes' `spsr()` executes `throw;` (std::terminate) when the
    /// current mode has no SPSR (USR/SYS/invalid). All bsnes call sites guard
    /// against USR/SYS; for invalid modes this scratch PSR is used instead.
    pub spsr_none: Psr,
}

impl Arm7tdmiState {
    /// bsnes `r(index)` (by value).
    #[inline]
    pub fn r(&self, index: u32) -> u32 {
        let p = &self.processor;
        let fiq = p.cpsr.m == Psr::FIQ;
        match index & 15 {
            8 if fiq => p.fiq.r8,
            9 if fiq => p.fiq.r9,
            10 if fiq => p.fiq.r10,
            11 if fiq => p.fiq.r11,
            12 if fiq => p.fiq.r12,
            13 => match p.cpsr.m {
                Psr::FIQ => p.fiq.r13,
                Psr::IRQ => p.irq.r13,
                Psr::SVC => p.svc.r13,
                Psr::ABT => p.abt.r13,
                Psr::UND => p.und.r13,
                _ => p.r[13],
            },
            14 => match p.cpsr.m {
                Psr::FIQ => p.fiq.r14,
                Psr::IRQ => p.irq.r14,
                Psr::SVC => p.svc.r14,
                Psr::ABT => p.abt.r14,
                Psr::UND => p.und.r14,
                _ => p.r[14],
            },
            i => p.r[i as usize],
        }
    }

    /// bsnes `r(index).data` (raw access, does not trigger the r15 reload hook).
    #[inline]
    pub fn r_data(&mut self, index: u32) -> &mut u32 {
        let p = &mut self.processor;
        let fiq = p.cpsr.m == Psr::FIQ;
        match index & 15 {
            8 if fiq => &mut p.fiq.r8,
            9 if fiq => &mut p.fiq.r9,
            10 if fiq => &mut p.fiq.r10,
            11 if fiq => &mut p.fiq.r11,
            12 if fiq => &mut p.fiq.r12,
            13 => match p.cpsr.m {
                Psr::FIQ => &mut p.fiq.r13,
                Psr::IRQ => &mut p.irq.r13,
                Psr::SVC => &mut p.svc.r13,
                Psr::ABT => &mut p.abt.r13,
                Psr::UND => &mut p.und.r13,
                _ => &mut p.r[13],
            },
            14 => match p.cpsr.m {
                Psr::FIQ => &mut p.fiq.r14,
                Psr::IRQ => &mut p.irq.r14,
                Psr::SVC => &mut p.svc.r14,
                Psr::ABT => &mut p.abt.r14,
                Psr::UND => &mut p.und.r14,
                _ => &mut p.r[14],
            },
            i => &mut p.r[i as usize],
        }
    }

    /// bsnes `r(index) = value` (GPR::operator=; r15's modify hook sets
    /// `pipeline.reload`).
    #[inline]
    pub fn set_r(&mut self, index: u32, value: u32) {
        *self.r_data(index) = value;
        if index & 15 == 15 {
            self.pipeline.reload = true;
        }
    }

    #[inline]
    pub fn cpsr(&mut self) -> &mut Psr {
        &mut self.processor.cpsr
    }

    /// bsnes `spsr()`.
    #[inline]
    pub fn spsr(&mut self) -> &mut Psr {
        match self.processor.cpsr.m {
            Psr::FIQ => &mut self.processor.fiq.spsr,
            Psr::IRQ => &mut self.processor.irq.spsr,
            Psr::SVC => &mut self.processor.svc.spsr,
            Psr::ABT => &mut self.processor.abt.spsr,
            Psr::UND => &mut self.processor.und.spsr,
            _ => &mut self.spsr_none,
        }
    }

    #[inline]
    pub fn privileged(&self) -> bool {
        self.processor.cpsr.m != Psr::USR
    }

    /// bsnes `exception()` const predicate (mode has an SPSR).
    #[inline]
    pub fn exception_mode(&self) -> bool {
        self.privileged() && self.processor.cpsr.m != Psr::SYS
    }
}
