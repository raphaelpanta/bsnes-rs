//! NEC uPD7725 / uPD96050 core (port of bsnes `processor/upd96050`).

/// Chip revision (bsnes `uPD96050::Revision`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Revision {
    Upd7725,
    Upd96050,
}

/// ALU flag set (bsnes `uPD96050::Flag`).
#[derive(savestate::Serializable, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Flag {
    pub ov0: bool,
    pub ov1: bool,
    pub z: bool,
    pub c: bool,
    pub s0: bool,
    pub s1: bool,
}

impl Flag {
    pub fn get(&self) -> u16 {
        (self.ov0 as u16)
            | (self.ov1 as u16) << 1
            | (self.z as u16) << 2
            | (self.c as u16) << 3
            | (self.s0 as u16) << 4
            | (self.s1 as u16) << 5
    }

    pub fn set(&mut self, data: u16) {
        self.ov0 = data & 1 != 0;
        self.ov1 = data >> 1 & 1 != 0;
        self.z = data >> 2 & 1 != 0;
        self.c = data >> 3 & 1 != 0;
        self.s0 = data >> 4 & 1 != 0;
        self.s1 = data >> 5 & 1 != 0;
    }
}

/// Status register (bsnes `uPD96050::Status`).
#[derive(savestate::Serializable, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Status {
    pub p0: bool,
    pub p1: bool,
    pub ei: bool,
    pub sic: bool,
    pub soc: bool,
    pub drc: bool,
    pub dma: bool,
    pub drs: bool,
    pub usf0: bool,
    pub usf1: bool,
    pub rqm: bool,
    // internal
    pub siack: bool,
    pub soack: bool,
}

impl Status {
    pub fn get(&self) -> u16 {
        let drs = self.drs & !self.drc; // when DRC=1, DRS=0
        (self.p0 as u16)
            | (self.p1 as u16) << 1
            | (self.ei as u16) << 7
            | (self.sic as u16) << 8
            | (self.soc as u16) << 9
            | (self.drc as u16) << 10
            | (self.dma as u16) << 11
            | (drs as u16) << 12
            | (self.usf0 as u16) << 13
            | (self.usf1 as u16) << 14
            | (self.rqm as u16) << 15
    }

    /// Note: like bsnes, does not touch `siack`/`soack`.
    pub fn set(&mut self, data: u16) {
        self.p0 = data & 1 != 0;
        self.p1 = data >> 1 & 1 != 0;
        self.ei = data >> 7 & 1 != 0;
        self.sic = data >> 8 & 1 != 0;
        self.soc = data >> 9 & 1 != 0;
        self.drc = data >> 10 & 1 != 0;
        self.dma = data >> 11 & 1 != 0;
        self.drs = data >> 12 & 1 != 0;
        self.usf0 = data >> 13 & 1 != 0;
        self.usf1 = data >> 14 & 1 != 0;
        self.rqm = data >> 15 & 1 != 0;
    }
}

/// Register file (bsnes `uPD96050::Registers`).
///
/// `pc`, `rp` and `dp` are bsnes `VariadicNatural`s; their bit widths are set
/// by `power()` according to the revision and enforced via the `*_mask` fields.
#[derive(savestate::Serializable, Debug, Clone, Default)]
pub struct Registers {
    pub stack: [u16; 16],
    pub pc: u32,
    pub rp: u32,
    pub dp: u32,
    pub sp: u8, // uint4
    pub si: u16,
    pub so: u16,
    pub k: i16,
    pub l: i16,
    pub m: i16,
    pub n: i16,
    pub a: i16,
    pub b: i16,
    pub tr: u16,
    pub trb: u16,
    pub dr: u16,
    pub sr: Status,
    pub pc_mask: u32,
    pub rp_mask: u32,
    pub dp_mask: u32,
}

impl Registers {
    #[inline]
    fn set_pc(&mut self, v: u32) {
        self.pc = v & self.pc_mask;
    }
    #[inline]
    fn set_rp(&mut self, v: u32) {
        self.rp = v & self.rp_mask;
    }
    #[inline]
    fn set_dp(&mut self, v: u32) {
        self.dp = v & self.dp_mask;
    }
}

#[derive(savestate::Serializable, Debug, Clone, Copy, Default)]
pub struct Flags {
    pub a: Flag,
    pub b: Flag,
}

/// The uPD7725/uPD96050 core state.
#[derive(savestate::Serializable, Debug, Clone)]
pub struct Upd96050 {
    #[savestate(skip)]
    pub revision: Revision,
    /// 16384 entries of 24-bit opcodes (stored in the low 24 bits).
    #[savestate(skip)]
    pub program_rom: Vec<u32>,
    /// 2048 entries.
    #[savestate(skip)]
    pub data_rom: Vec<u16>,
    /// 2048 entries.
    pub data_ram: Vec<u16>,
    pub regs: Registers,
    pub flags: Flags,
}

impl Default for Upd96050 {
    fn default() -> Self {
        Self::new()
    }
}

impl Upd96050 {
    pub fn new() -> Self {
        let mut s = Self {
            revision: Revision::Upd7725,
            program_rom: vec![0; 16384],
            data_rom: vec![0; 2048],
            data_ram: vec![0; 2048],
            regs: Registers::default(),
            flags: Flags::default(),
        };
        s.set_widths();
        s
    }

    fn set_widths(&mut self) {
        match self.revision {
            Revision::Upd7725 => {
                self.regs.pc_mask = (1 << 11) - 1;
                self.regs.rp_mask = (1 << 10) - 1;
                self.regs.dp_mask = (1 << 8) - 1;
            }
            Revision::Upd96050 => {
                self.regs.pc_mask = (1 << 14) - 1;
                self.regs.rp_mask = (1 << 11) - 1;
                self.regs.dp_mask = (1 << 11) - 1;
            }
        }
    }

    pub fn power(&mut self) {
        self.set_widths();
        let r = &mut self.regs;
        r.stack = [0; 16];
        r.pc = 0;
        r.rp = 0;
        r.dp = 0;
        r.sp = 0;
        r.si = 0;
        r.so = 0;
        r.k = 0;
        r.l = 0;
        r.m = 0;
        r.n = 0;
        r.a = 0;
        r.b = 0;
        r.tr = 0;
        r.trb = 0;
        r.dr = 0;
        r.sr.set(0);
        r.sr.siack = false;
        r.sr.soack = false;
        self.flags.a.set(0);
        self.flags.b.set(0);
    }

    pub fn exec(&mut self) {
        let opcode = self.program_rom[self.regs.pc as usize & 0x3fff] & 0xff_ffff;
        let pc = self.regs.pc + 1;
        self.regs.set_pc(pc);
        match opcode >> 22 {
            0 => self.exec_op(opcode),
            1 => self.exec_rt(opcode),
            2 => self.exec_jp(opcode),
            _ => self.exec_ld(opcode),
        }

        let result = self.regs.k as i32 * self.regs.l as i32; // sign + 30-bit result
        self.regs.m = (result >> 15) as i16; // store sign + top 15-bits
        self.regs.n = (result << 1) as i16; // store low 15-bits + zero
    }

    pub fn exec_op(&mut self, opcode: u32) {
        let pselect = (opcode >> 20) & 3; // P select
        let alu = (opcode >> 16) & 15; // ALU operation mode
        let asl = (opcode >> 15) & 1; // accumulator select
        let dpl = (opcode >> 13) & 3; // DP low modify
        let dphm = (opcode >> 9) & 15; // DP high XOR modify
        let rpdcr = (opcode >> 8) & 1; // RP decrement
        let src = (opcode >> 4) & 15; // move source
        let dst = opcode & 15; // move destination

        let idb: u16 = match src {
            0 => self.regs.trb,
            1 => self.regs.a as u16,
            2 => self.regs.b as u16,
            3 => self.regs.tr,
            4 => self.regs.dp as u16,
            5 => self.regs.rp as u16,
            6 => self.data_rom[self.regs.rp as usize & 2047],
            7 => 0x8000u16.wrapping_sub(self.flags.a.s1 as u16), // ASL ignored; always SA1
            8 => {
                self.regs.sr.rqm = true;
                self.regs.dr
            }
            9 => self.regs.dr,
            10 => self.regs.sr.get(),
            11 => self.regs.si, // MSB
            12 => self.regs.si, // LSB
            13 => self.regs.k as u16,
            14 => self.regs.l as u16,
            _ => self.data_ram[self.regs.dp as usize & 2047],
        };

        if alu != 0 {
            let mut p: u16 = match pselect {
                0 => self.data_ram[self.regs.dp as usize & 2047],
                1 => idb,
                2 => self.regs.m as u16,
                _ => self.regs.n as u16,
            };

            let (q, mut flag, c): (u16, Flag, bool) = if asl == 0 {
                (self.regs.a as u16, self.flags.a, self.flags.b.c)
            } else {
                (self.regs.b as u16, self.flags.b, self.flags.a.c)
            };
            let c16 = c as u16;

            let r: u16 = match alu {
                1 => q | p,                                  // OR
                2 => q & p,                                  // AND
                3 => q ^ p,                                  // XOR
                4 => q.wrapping_sub(p),                      // SUB
                5 => q.wrapping_add(p),                      // ADD
                6 => q.wrapping_sub(p).wrapping_sub(c16),    // SBB
                7 => q.wrapping_add(p).wrapping_add(c16),    // ADC
                8 => {
                    p = 1;
                    q.wrapping_sub(1)
                } // DEC
                9 => {
                    p = 1;
                    q.wrapping_add(1)
                } // INC
                10 => !q,                                    // CMP
                11 => (q >> 1) | (q & 0x8000),               // SHR1 (ASR)
                12 => (q << 1) | c16,                        // SHL1 (ROL)
                13 => (q << 2) | 3,                          // SHL2
                14 => (q << 4) | 15,                         // SHL4
                _ => q.rotate_left(8),                       // XCHG
            };

            flag.z = r == 0;
            flag.s0 = r & 0x8000 != 0;
            if !flag.ov1 {
                flag.s1 = flag.s0;
            }

            match alu {
                1 | 2 | 3 | 10 | 13 | 14 | 15 => {
                    flag.ov0 = false;
                    flag.ov1 = false;
                    flag.c = false;
                }
                4..=9 => {
                    if alu & 1 != 0 {
                        // addition
                        flag.ov0 = (q ^ r) & !(q ^ p) & 0x8000 != 0;
                        flag.c = r < q;
                    } else {
                        // subtraction
                        flag.ov0 = (q ^ r) & (q ^ p) & 0x8000 != 0;
                        flag.c = r > q;
                    }
                    flag.ov1 = if flag.ov0 & flag.ov1 {
                        flag.s0 == flag.s1
                    } else {
                        flag.ov0 | flag.ov1
                    };
                }
                11 => {
                    flag.ov0 = false;
                    flag.ov1 = false;
                    flag.c = q & 1 != 0;
                }
                12 => {
                    flag.ov0 = false;
                    flag.ov1 = false;
                    flag.c = q >> 15 != 0;
                }
                _ => {}
            }

            if asl == 0 {
                self.regs.a = r as i16;
                self.flags.a = flag;
            } else {
                self.regs.b = r as i16;
                self.flags.b = flag;
            }
        }

        self.exec_ld(((idb as u32) << 6) | dst);

        if dst != 4 {
            // if LD does not write to DP
            let dp = self.regs.dp;
            match dpl {
                1 => self.regs.set_dp((dp & 0xf0) + (dp.wrapping_add(1) & 0x0f)), // DPINC
                2 => self.regs.set_dp((dp & 0xf0) + (dp.wrapping_sub(1) & 0x0f)), // DPDEC
                3 => self.regs.set_dp(dp & 0xf0),                                 // DPCLR
                _ => {}
            }
            let dp = self.regs.dp ^ (dphm << 4);
            self.regs.set_dp(dp);
        }

        if dst != 5 {
            // if LD does not write to RP
            if rpdcr != 0 {
                let rp = self.regs.rp.wrapping_sub(1);
                self.regs.set_rp(rp);
            }
        }
    }

    pub fn exec_rt(&mut self, opcode: u32) {
        self.exec_op(opcode);
        self.regs.sp = self.regs.sp.wrapping_sub(1) & 15;
        let v = self.regs.stack[self.regs.sp as usize] as u32;
        self.regs.set_pc(v);
    }

    pub fn exec_jp(&mut self, opcode: u32) {
        let brch = (opcode >> 13) & 0x1ff; // branch
        let na = (opcode >> 2) & 0x7ff; // next address
        let bank = opcode & 3; // bank address

        let jp = ((self.regs.pc & 0x2000) | bank << 11 | na) & 0x3fff;

        let f = self.flags;
        let sr = self.regs.sr;
        let dpl = self.regs.dp & 0x0f;
        let cond = match brch {
            0x000 => {
                let so = self.regs.so as u32;
                self.regs.set_pc(so); // JMPSO
                return;
            }
            0x080 => !f.a.c,   // JNCA
            0x082 => f.a.c,    // JCA
            0x084 => !f.b.c,   // JNCB
            0x086 => f.b.c,    // JCB
            0x088 => !f.a.z,   // JNZA
            0x08a => f.a.z,    // JZA
            0x08c => !f.b.z,   // JNZB
            0x08e => f.b.z,    // JZB
            0x090 => !f.a.ov0, // JNOVA0
            0x092 => f.a.ov0,  // JOVA0
            0x094 => !f.b.ov0, // JNOVB0
            0x096 => f.b.ov0,  // JOVB0
            0x098 => !f.a.ov1, // JNOVA1
            0x09a => f.a.ov1,  // JOVA1
            0x09c => !f.b.ov1, // JNOVB1
            0x09e => f.b.ov1,  // JOVB1
            0x0a0 => !f.a.s0,  // JNSA0
            0x0a2 => f.a.s0,   // JSA0
            0x0a4 => !f.b.s0,  // JNSB0
            0x0a6 => f.b.s0,   // JSB0
            0x0a8 => !f.a.s1,  // JNSA1
            0x0aa => f.a.s1,   // JSA1
            0x0ac => !f.b.s1,  // JNSB1
            0x0ae => f.b.s1,   // JSB1
            0x0b0 => dpl == 0x00, // JDPL0
            0x0b1 => dpl != 0x00, // JDPLN0
            0x0b2 => dpl == 0x0f, // JDPLF
            0x0b3 => dpl != 0x0f, // JDPLNF
            // serial input/output acknowledge not emulated
            0x0b4 => !sr.siack, // JNSIAK
            0x0b6 => sr.siack,  // JSIAK
            0x0b8 => !sr.soack, // JNSOAK
            0x0ba => sr.soack,  // JSOAK
            0x0bc => !sr.rqm,   // JNRQM
            0x0be => sr.rqm,    // JRQM
            0x100 => {
                self.regs.set_pc(jp & !0x2000); // LJMP
                return;
            }
            0x101 => {
                self.regs.set_pc(jp | 0x2000); // HJMP
                return;
            }
            0x140 => {
                // LCALL
                self.regs.stack[self.regs.sp as usize] = self.regs.pc as u16;
                self.regs.sp = (self.regs.sp + 1) & 15;
                self.regs.set_pc(jp & !0x2000);
                return;
            }
            0x141 => {
                // HCALL
                self.regs.stack[self.regs.sp as usize] = self.regs.pc as u16;
                self.regs.sp = (self.regs.sp + 1) & 15;
                self.regs.set_pc(jp | 0x2000);
                return;
            }
            _ => false,
        };
        if cond {
            self.regs.set_pc(jp);
        }
    }

    pub fn exec_ld(&mut self, opcode: u32) {
        let id = (opcode >> 6) as u16; // immediate data
        let dst = opcode & 15; // destination

        match dst {
            0 => {}
            1 => self.regs.a = id as i16,
            2 => self.regs.b = id as i16,
            3 => self.regs.tr = id,
            4 => self.regs.set_dp(id as u32),
            5 => self.regs.set_rp(id as u32),
            6 => {
                self.regs.dr = id;
                self.regs.sr.rqm = true;
            }
            7 => {
                let v = (self.regs.sr.get() & 0x907c) | (id & !0x907c);
                self.regs.sr.set(v);
            }
            8 => self.regs.so = id, // LSB
            9 => self.regs.so = id, // MSB
            10 => self.regs.k = id as i16,
            11 => {
                self.regs.k = id as i16;
                self.regs.l = self.data_rom[self.regs.rp as usize & 2047] as i16;
            }
            12 => {
                self.regs.l = id as i16;
                self.regs.k = self.data_ram[(self.regs.dp | 0x40) as usize & 2047] as i16;
            }
            13 => self.regs.l = id as i16,
            14 => self.regs.trb = id,
            _ => self.data_ram[self.regs.dp as usize & 2047] = id,
        }
    }

    pub fn read_sr(&mut self) -> u8 {
        (self.regs.sr.get() >> 8) as u8
    }

    pub fn write_sr(&mut self, _data: u8) {}

    pub fn read_dr(&mut self) -> u8 {
        let sr = &mut self.regs.sr;
        if !sr.drc {
            // 16-bit
            if !sr.drs {
                sr.drs = true;
                self.regs.dr as u8
            } else {
                sr.rqm = false;
                sr.drs = false;
                (self.regs.dr >> 8) as u8
            }
        } else {
            // 8-bit
            sr.rqm = false;
            self.regs.dr as u8
        }
    }

    pub fn write_dr(&mut self, data: u8) {
        let sr = &mut self.regs.sr;
        if !sr.drc {
            // 16-bit
            if !sr.drs {
                sr.drs = true;
                self.regs.dr = (self.regs.dr & 0xff00) | data as u16;
            } else {
                sr.rqm = false;
                sr.drs = false;
                self.regs.dr = ((data as u16) << 8) | (self.regs.dr & 0x00ff);
            }
        } else {
            // 8-bit
            sr.rqm = false;
            self.regs.dr = (self.regs.dr & 0xff00) | data as u16;
        }
    }

    /// `addr` is a uint12 in bsnes (truncated here).
    pub fn read_dp(&self, addr: u32) -> u8 {
        let addr = addr & 0xfff;
        let hi = addr & 1 != 0;
        let a = ((addr >> 1) & 2047) as usize;
        if !hi {
            self.data_ram[a] as u8
        } else {
            (self.data_ram[a] >> 8) as u8
        }
    }

    pub fn write_dp(&mut self, addr: u32, data: u8) {
        let addr = addr & 0xfff;
        let hi = addr & 1 != 0;
        let a = ((addr >> 1) & 2047) as usize;
        if !hi {
            self.data_ram[a] = (self.data_ram[a] & 0xff00) | data as u16;
        } else {
            self.data_ram[a] = (self.data_ram[a] & 0x00ff) | (data as u16) << 8;
        }
    }

    /// Disassemble the instruction at `ip` (port of bsnes `disassemble`).
    pub fn disassemble(&self, ip: u32) -> String {
        let ip = ip & 0x3fff;
        let mut output = format!("{:04x}  ", ip);
        let opcode = self.program_rom[ip as usize] & 0xff_ffff;
        let ty = opcode >> 22;

        if ty == 0 || ty == 1 {
            let pselect = (opcode >> 20) & 3;
            let alu = (opcode >> 16) & 15;
            let asl = (opcode >> 15) & 1;
            let dpl = (opcode >> 13) & 3;
            let dphm = (opcode >> 9) & 15;
            let rpdcr = (opcode >> 8) & 1;
            let src = (opcode >> 4) & 15;
            let dst = opcode & 15;

            const ALU: [&str; 16] = [
                "nop     ", "or      ", "and     ", "xor     ", "sub     ", "add     ", "sbb     ",
                "adc     ", "dec     ", "inc     ", "cmp     ", "shr1    ", "shl1    ", "shl2    ",
                "shl4    ", "xchg    ",
            ];
            output.push_str(ALU[alu as usize]);
            if alu < 8 {
                output.push_str(["ram,", "idb,", "m,", "n,"][pselect as usize]);
            }
            output.push_str(if asl == 0 { "a" } else { "b" });
            output.push_str("\n      mov     ");
            const SRC: [&str; 16] = [
                "trb,", "a,", "b,", "tr,", "dp,", "rp,", "ro,", "sgn,", "dr,", "drnf,", "sr,", "sim,",
                "sil,", "k,", "l,", "mem,",
            ];
            output.push_str(SRC[src as usize]);
            output.push_str(DST[dst as usize]);
            if dpl != 0 {
                output.push_str(
                    ["\n      dpnop", "\n      dpinc", "\n      dpdec", "\n      dpclr"][dpl as usize],
                );
            }
            if dphm != 0 {
                output.push_str(&format!("\n      m{:x}", dphm));
            }
            if rpdcr == 1 {
                output.push_str("\n      rpdec");
            }
            if ty == 1 {
                output.push_str("\n      ret");
            }
        }

        if ty == 2 {
            let brch = (opcode >> 13) & 0x1ff;
            let na = (opcode >> 2) & 0x7ff;
            let bank = opcode & 0xff; // uint8 in bsnes (sic)
            let mut jp = ((self.regs.pc & 0x2000) | (bank << 11) | na) & 0x3fff;
            let name = match brch {
                0x000 => {
                    jp = 0;
                    "jmpso   "
                }
                0x080 => "jnca    ",
                0x082 => "jca     ",
                0x084 => "jncb    ",
                0x086 => "jcb     ",
                0x088 => "jnza    ",
                0x08a => "jza     ",
                0x08c => "jnzb    ",
                0x08e => "jzb     ",
                0x090 => "jnova0  ",
                0x092 => "jova0   ",
                0x094 => "jnovb0  ",
                0x096 => "jovb0   ",
                0x098 => "jnova1  ",
                0x09a => "jova1   ",
                0x09c => "jnovb1  ",
                0x09e => "jovb1   ",
                0x0a0 => "jnsa0   ",
                0x0a2 => "jsa0    ",
                0x0a4 => "jnsb0   ",
                0x0a6 => "jsb0    ",
                0x0a8 => "jnsa1   ",
                0x0aa => "jsa1    ",
                0x0ac => "jnsb1   ",
                0x0ae => "jsb1    ",
                0x0b0 => "jdpl0   ",
                0x0b1 => "jdpln0  ",
                0x0b2 => "jdplf   ",
                0x0b3 => "jdplnf  ",
                0x0b4 => "jnsiak  ",
                0x0b6 => "jsiak   ",
                0x0b8 => "jnsoak  ",
                0x0ba => "jsoak   ",
                0x0bc => "jnrqm   ",
                0x0be => "jrqm    ",
                0x100 => {
                    jp &= !0x2000;
                    "ljmp    "
                }
                0x101 => {
                    jp |= 0x2000;
                    "hjmp    "
                }
                0x140 => {
                    jp &= !0x2000;
                    "lcall   "
                }
                0x141 => {
                    jp |= 0x2000;
                    "hcall   "
                }
                _ => "??????  ",
            };
            output.push_str(name);
            output.push_str(&format!("${:04x}", jp));
        }

        if ty == 3 {
            output.push_str("ld      ");
            let id = (opcode >> 6) as u16;
            let dst = opcode & 15;
            output.push_str(&format!("${:04x},", id));
            output.push_str(DST[dst as usize]);
        }

        output
    }
}

const DST: [&str; 16] = [
    "non", "a", "b", "tr", "dp", "rp", "dr", "sr", "sol", "som", "k", "klr", "klm", "l", "trb", "mem",
];

impl Flag {
    fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        for v in [&mut self.ov0, &mut self.ov1, &mut self.z, &mut self.c, &mut self.s0, &mut self.s1] {
            s.bool(v);
        }
    }
}

impl Status {
    fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        for v in [
            &mut self.p0, &mut self.p1, &mut self.ei, &mut self.sic, &mut self.soc, &mut self.drc, &mut self.dma,
            &mut self.drs, &mut self.usf0, &mut self.usf1, &mut self.rqm, &mut self.siack, &mut self.soack,
        ] {
            s.bool(v);
        }
    }
}

/// `s.integer(VariadicNatural)`: nall writes `sizeof(VariadicNatural)` = 16 bytes (the 64-bit
/// value, then 8 zero bytes as the copy is shifted out).
fn variadic_natural(s: &mut savestate::bsnes::Stream, v: &mut u32, mask: u32) {
    let mut x = *v as u64;
    s.u64(&mut x);
    s.pad(8);
    *v = x as u32 & mask;
}

impl Upd96050 {
    /// bsnes `uPD96050::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.words(&mut self.data_ram[..2048]);
        let r = &mut self.regs;
        s.words(&mut r.stack);
        variadic_natural(s, &mut r.pc, r.pc_mask);
        variadic_natural(s, &mut r.rp, r.rp_mask);
        variadic_natural(s, &mut r.dp, r.dp_mask);
        s.u8(&mut r.sp);
        r.sp &= 15;
        s.u16(&mut r.si);
        s.u16(&mut r.so);
        for v in [&mut r.k, &mut r.l, &mut r.m, &mut r.n, &mut r.a, &mut r.b] {
            s.u16(v);
        }
        s.u16(&mut r.tr);
        s.u16(&mut r.trb);
        s.u16(&mut r.dr);
        r.sr.serialize_bsnes(s);
        self.flags.a.serialize_bsnes(s);
        self.flags.b.serialize_bsnes(s);
    }
}
