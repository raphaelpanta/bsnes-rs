//! GSU (Graphics Support Unit) core — port of bsnes `processor/gsu/*`.
//!
//! The C++ `Processor::GSU` base class is modelled as the [`Gsu`] trait: the
//! pure-virtual hooks (`step`, `stop`, `color`, `plot`, `rpix`, `pipe`, the
//! ROM/RAM buffer functions, `flushCache`, `read`, `write`) are required
//! methods, while the instruction decoder and every instruction handler are
//! provided methods, so the whole core monomorphizes per implementor.

/// bsnes `Register`: 16-bit value plus a "modified" flag set on every assignment.
#[derive(savestate::Serializable, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Reg {
    pub data: u16,
    pub modified: bool,
}

impl Reg {
    #[inline]
    pub fn get(&self) -> u32 {
        self.data as u32
    }
    /// bsnes `Register::assign` (every C++ operator=, ++, --, += ... goes through this).
    #[inline]
    pub fn set(&mut self, value: u32) -> u16 {
        self.modified = true;
        self.data = value as u16;
        self.data
    }
}

/// Status flag register.
#[derive(savestate::Serializable, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sfr {
    pub data: u16,
}

macro_rules! sfr_bit {
    ($get:ident, $set:ident, $bit:expr) => {
        #[inline]
        pub fn $get(&self) -> bool {
            self.data & (1 << $bit) != 0
        }
        #[inline]
        pub fn $set(&mut self, v: bool) {
            self.data = (self.data & !(1 << $bit)) | ((v as u16) << $bit);
        }
    };
}

impl Sfr {
    sfr_bit!(z, set_z, 1);
    sfr_bit!(cy, set_cy, 2);
    sfr_bit!(s, set_s, 3);
    sfr_bit!(ov, set_ov, 4);
    sfr_bit!(g, set_g, 5);
    sfr_bit!(r, set_r, 6);
    sfr_bit!(alt1, set_alt1, 8);
    sfr_bit!(alt2, set_alt2, 9);
    sfr_bit!(il, set_il, 10);
    sfr_bit!(ih, set_ih, 11);
    sfr_bit!(b, set_b, 12);
    sfr_bit!(irq, set_irq, 15);

    /// `operator uint()`: readable bits only.
    #[inline]
    pub fn value(&self) -> u32 {
        (self.data & 0x9f7e) as u32
    }
    #[inline]
    pub fn assign(&mut self, value: u32) {
        self.data = value as u16;
    }
}

/// Screen mode register.
#[derive(savestate::Serializable, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Scmr {
    pub ht: u32,
    pub ron: bool,
    pub ran: bool,
    pub md: u32,
}

impl Scmr {
    pub fn value(&self) -> u32 {
        ((self.ht >> 1) << 5) | ((self.ron as u32) << 4) | ((self.ran as u32) << 3) | ((self.ht & 1) << 2) | self.md
    }
    pub fn assign(&mut self, data: u32) {
        self.ht = (((data & 0x20) != 0) as u32) << 1;
        self.ht |= ((data & 0x04) != 0) as u32;
        self.ron = data & 0x10 != 0;
        self.ran = data & 0x08 != 0;
        self.md = data & 0x03;
    }
}

/// Plot option register.
#[derive(savestate::Serializable, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Por {
    pub obj: bool,
    pub freezehigh: bool,
    pub highnibble: bool,
    pub dither: bool,
    pub transparent: bool,
}

impl Por {
    pub fn value(&self) -> u32 {
        ((self.obj as u32) << 4)
            | ((self.freezehigh as u32) << 3)
            | ((self.highnibble as u32) << 2)
            | ((self.dither as u32) << 1)
            | (self.transparent as u32)
    }
    pub fn assign(&mut self, data: u32) {
        self.obj = data & 0x10 != 0;
        self.freezehigh = data & 0x08 != 0;
        self.highnibble = data & 0x04 != 0;
        self.dither = data & 0x02 != 0;
        self.transparent = data & 0x01 != 0;
    }
}

/// Config register.
#[derive(savestate::Serializable, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cfgr {
    pub irq: bool,
    pub ms0: bool,
}

impl Cfgr {
    pub fn value(&self) -> u32 {
        ((self.irq as u32) << 7) | ((self.ms0 as u32) << 5)
    }
    pub fn assign(&mut self, data: u32) {
        self.irq = data & 0x80 != 0;
        self.ms0 = data & 0x20 != 0;
    }
}

#[derive(savestate::Serializable, Debug, Clone, Default)]
pub struct Registers {
    pub pipeline: u8,
    pub ramaddr: u16,

    /// general purpose registers
    pub r: [Reg; 16],
    /// status flag register
    pub sfr: Sfr,
    /// program bank register
    pub pbr: u8,
    /// game pack ROM bank register
    pub rombr: u8,
    /// game pack RAM bank register
    pub rambr: bool,
    /// cache base register
    pub cbr: u16,
    /// screen base register
    pub scbr: u8,
    /// screen mode register
    pub scmr: Scmr,
    /// color register
    pub colr: u8,
    /// plot option register
    pub por: Por,
    /// back-up RAM register
    pub bramr: bool,
    /// version code register
    pub vcr: u8,
    /// config register
    pub cfgr: Cfgr,
    /// clock select register
    pub clsr: bool,

    /// clock ticks until romdr is valid
    pub romcl: u32,
    /// ROM buffer data register
    pub romdr: u8,

    /// clock ticks until ramdr is valid
    pub ramcl: u32,
    /// RAM buffer address register
    pub ramar: u16,
    /// RAM buffer data register
    pub ramdr: u8,

    pub sreg: usize,
    pub dreg: usize,
}

impl Registers {
    /// source register value (from)
    #[inline]
    pub fn sr(&self) -> u32 {
        self.r[self.sreg].get()
    }
    /// destination register value (to)
    #[inline]
    pub fn dr(&self) -> u32 {
        self.r[self.dreg].get()
    }
    #[inline]
    pub fn set_dr(&mut self, value: u32) -> u16 {
        let d = self.dreg;
        self.r[d].set(value)
    }

    pub fn reset(&mut self) {
        self.sfr.set_b(false);
        self.sfr.set_alt1(false);
        self.sfr.set_alt2(false);
        self.sreg = 0;
        self.dreg = 0;
    }
}

#[derive(savestate::Serializable, Debug, Clone)]
pub struct Cache {
    pub buffer: [u8; 512],
    pub valid: [bool; 32],
}

impl Default for Cache {
    fn default() -> Self {
        Cache { buffer: [0; 512], valid: [false; 32] }
    }
}

#[derive(savestate::Serializable, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PixelCache {
    pub offset: u16,
    pub bitpend: u8,
    pub data: [u8; 8],
}

/// All GSU state that bsnes keeps in the `Processor::GSU` base class.
#[derive(savestate::Serializable, Debug, Clone, Default)]
pub struct GsuState {
    pub regs: Registers,
    pub cache: Cache,
    pub pixelcache: [PixelCache; 2],
}

impl GsuState {
    /// `GSU::power()`.
    pub fn power(&mut self) {
        for r in self.regs.r.iter_mut() {
            r.data = 0x0000;
            r.modified = false;
        }
        let regs = &mut self.regs;
        regs.sfr.assign(0x0000);
        regs.pbr = 0x00;
        regs.rombr = 0x00;
        regs.rambr = false;
        regs.cbr = 0x0000;
        regs.scbr = 0x00;
        regs.scmr.assign(0x00);
        regs.colr = 0x00;
        regs.por.assign(0x00);
        regs.bramr = false;
        regs.vcr = 0x04;
        regs.cfgr.assign(0x00);
        regs.clsr = false;
        regs.pipeline = 0x01; //nop
        regs.ramaddr = 0x0000;
        regs.reset();
    }
}

/// The GSU base class. Implementors provide the bus/timing hooks; the
/// instruction set is provided.
pub trait Gsu {
    fn state(&mut self) -> &mut GsuState;

    fn step(&mut self, clocks: u32);

    fn stop(&mut self);
    fn color(&mut self, source: u8) -> u8;
    fn plot(&mut self, x: u8, y: u8);
    fn rpix(&mut self, x: u8, y: u8) -> u8;

    fn pipe(&mut self) -> u8;
    fn sync_rom_buffer(&mut self);
    fn read_rom_buffer(&mut self) -> u8;
    fn sync_ram_buffer(&mut self);
    fn read_ram_buffer(&mut self, addr: u16) -> u8;
    fn write_ram_buffer(&mut self, addr: u16, data: u8);
    fn flush_cache(&mut self);

    fn read(&mut self, addr: u32, data: u8) -> u8;
    fn write(&mut self, addr: u32, data: u8);

    #[inline]
    fn regs(&mut self) -> &mut Registers {
        &mut self.state().regs
    }

    /// Opcode dispatch (bsnes instruction.cpp).
    fn instruction(&mut self, opcode: u8) {
        let n = (opcode & 15) as u32;
        match opcode {
            0x00 => self.instruction_stop(),
            0x01 => self.instruction_nop(),
            0x02 => self.instruction_cache(),
            0x03 => self.instruction_lsr(),
            0x04 => self.instruction_rol(),
            0x05 => self.instruction_branch(true), //bra
            0x06..=0x0f => {
                let f = self.regs().sfr;
                let take = match opcode {
                    0x06 => !(f.s() ^ f.ov()), //blt
                    0x07 => f.s() ^ f.ov(),    //bge
                    0x08 => !f.z(),            //bne
                    0x09 => f.z(),             //beq
                    0x0a => !f.s(),            //bpl
                    0x0b => f.s(),             //bmi
                    0x0c => !f.cy(),           //bcc
                    0x0d => f.cy(),            //bcs
                    0x0e => !f.ov(),           //bvc
                    _ => f.ov(),               //bvs
                };
                self.instruction_branch(take)
            }
            0x10..=0x1f => self.instruction_to_move(n),
            0x20..=0x2f => self.instruction_with(n),
            0x30..=0x3b => self.instruction_store(n),
            0x3c => self.instruction_loop(),
            0x3d => self.instruction_alt1(),
            0x3e => self.instruction_alt2(),
            0x3f => self.instruction_alt3(),
            0x40..=0x4b => self.instruction_load(n),
            0x4c => self.instruction_plot_rpix(),
            0x4d => self.instruction_swap(),
            0x4e => self.instruction_color_cmode(),
            0x4f => self.instruction_not(),
            0x50..=0x5f => self.instruction_add_adc(n),
            0x60..=0x6f => self.instruction_sub_sbc_cmp(n),
            0x70 => self.instruction_merge(),
            0x71..=0x7f => self.instruction_and_bic(n),
            0x80..=0x8f => self.instruction_mult_umult(n),
            0x90 => self.instruction_sbk(),
            0x91..=0x94 => self.instruction_link(n),
            0x95 => self.instruction_sex(),
            0x96 => self.instruction_asr_div2(),
            0x97 => self.instruction_ror(),
            0x98..=0x9d => self.instruction_jmp_ljmp(n),
            0x9e => self.instruction_lob(),
            0x9f => self.instruction_fmult_lmult(),
            0xa0..=0xaf => self.instruction_ibt_lms_sms(n),
            0xb0..=0xbf => self.instruction_from_moves(n),
            0xc0 => self.instruction_hib(),
            0xc1..=0xcf => self.instruction_or_xor(n),
            0xd0..=0xde => self.instruction_inc(n),
            0xdf => self.instruction_getc_ramb_romb(),
            0xe0..=0xee => self.instruction_dec(n),
            0xef => self.instruction_getb(),
            0xf0..=0xff => self.instruction_iwt_lm_sm(n),
        }
    }

    //$00 stop
    fn instruction_stop(&mut self) {
        if !self.regs().cfgr.irq {
            self.regs().sfr.set_irq(true);
            self.stop();
        }
        let r = self.regs();
        r.sfr.set_g(false);
        r.pipeline = 0x01; //nop
        r.reset();
    }

    //$01 nop
    fn instruction_nop(&mut self) {
        self.regs().reset();
    }

    //$02 cache
    fn instruction_cache(&mut self) {
        let r = self.regs();
        let base = (r.r[15].get() & 0xfff0) as u16;
        if r.cbr != base {
            r.cbr = base;
            self.flush_cache();
        }
        self.regs().reset();
    }

    //$03 lsr
    fn instruction_lsr(&mut self) {
        let r = self.regs();
        r.sfr.set_cy(r.sr() & 1 != 0);
        r.set_dr(r.sr() >> 1);
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$04 rol
    fn instruction_rol(&mut self) {
        let r = self.regs();
        let carry = r.sr() & 0x8000 != 0;
        r.set_dr((r.sr() << 1) | r.sfr.cy() as u32);
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_cy(carry);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$05-0f branches
    fn instruction_branch(&mut self, take: bool) {
        let displacement = self.pipe() as i8;
        if take {
            let r = self.regs();
            let v = r.r[15].get().wrapping_add(displacement as i32 as u32);
            r.r[15].set(v);
        }
    }

    //$10-1f(b0) to rN
    //$10-1f(b1) move rN
    fn instruction_to_move(&mut self, n: u32) {
        let r = self.regs();
        if !r.sfr.b() {
            r.dreg = n as usize;
        } else {
            let v = r.sr();
            r.r[n as usize].set(v);
            r.reset();
        }
    }

    //$20-2f with rN
    fn instruction_with(&mut self, n: u32) {
        let r = self.regs();
        r.sreg = n as usize;
        r.dreg = n as usize;
        r.sfr.set_b(true);
    }

    //$30-3b(alt0) stw (rN)
    //$30-3b(alt1) stb (rN)
    fn instruction_store(&mut self, n: u32) {
        let r = self.regs();
        r.ramaddr = r.r[n as usize].data;
        let (addr, sr, alt1) = (r.ramaddr, r.sr(), r.sfr.alt1());
        self.write_ram_buffer(addr, sr as u8);
        if !alt1 {
            self.write_ram_buffer(addr ^ 1, (sr >> 8) as u8);
        }
        self.regs().reset();
    }

    //$3c loop
    fn instruction_loop(&mut self) {
        let r = self.regs();
        let v = r.r[12].get().wrapping_sub(1);
        r.r[12].set(v);
        r.sfr.set_s(r.r[12].get() & 0x8000 != 0);
        r.sfr.set_z(r.r[12].get() == 0);
        if !r.sfr.z() {
            let t = r.r[13].get();
            r.r[15].set(t);
        }
        r.reset();
    }

    //$3d alt1
    fn instruction_alt1(&mut self) {
        let r = self.regs();
        r.sfr.set_b(false);
        r.sfr.set_alt1(true);
    }

    //$3e alt2
    fn instruction_alt2(&mut self) {
        let r = self.regs();
        r.sfr.set_b(false);
        r.sfr.set_alt2(true);
    }

    //$3f alt3
    fn instruction_alt3(&mut self) {
        let r = self.regs();
        r.sfr.set_b(false);
        r.sfr.set_alt1(true);
        r.sfr.set_alt2(true);
    }

    //$40-4b(alt0) ldw (rN)
    //$40-4b(alt1) ldb (rN)
    fn instruction_load(&mut self, n: u32) {
        let r = self.regs();
        r.ramaddr = r.r[n as usize].data;
        let addr = r.ramaddr;
        let lo = self.read_ram_buffer(addr);
        self.regs().set_dr(lo as u32);
        if !self.regs().sfr.alt1() {
            let hi = self.read_ram_buffer(addr ^ 1);
            let r = self.regs();
            let v = r.dr() | (hi as u32) << 8;
            r.set_dr(v);
        }
        self.regs().reset();
    }

    //$4c(alt0) plot
    //$4c(alt1) rpix
    fn instruction_plot_rpix(&mut self) {
        let r = self.regs();
        let (x, y) = (r.r[1].data as u8, r.r[2].data as u8);
        if !r.sfr.alt1() {
            self.plot(x, y);
            let r = self.regs();
            let v = r.r[1].get() + 1;
            r.r[1].set(v);
        } else {
            let v = self.rpix(x, y);
            let r = self.regs();
            r.set_dr(v as u32);
            r.sfr.set_s(r.dr() & 0x8000 != 0);
            r.sfr.set_z(r.dr() == 0);
        }
        self.regs().reset();
    }

    //$4d swap
    fn instruction_swap(&mut self) {
        let r = self.regs();
        r.set_dr(r.sr() >> 8 | r.sr() << 8);
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$4e(alt0) color
    //$4e(alt1) cmode
    fn instruction_color_cmode(&mut self) {
        let r = self.regs();
        let sr = r.sr();
        if !r.sfr.alt1() {
            let c = self.color(sr as u8);
            self.regs().colr = c;
        } else {
            r.por.assign(sr);
        }
        self.regs().reset();
    }

    //$4f not
    fn instruction_not(&mut self) {
        let r = self.regs();
        r.set_dr(!r.sr());
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$50-5f(alt0) add rN
    //$50-5f(alt1) adc rN
    //$50-5f(alt2) add #N
    //$50-5f(alt3) adc #N
    fn instruction_add_adc(&mut self, mut n: u32) {
        let r = self.regs();
        if !r.sfr.alt2() {
            n = r.r[n as usize].get();
        }
        let sr = r.sr();
        let res = sr + n + if r.sfr.alt1() { r.sfr.cy() as u32 } else { 0 };
        r.sfr.set_ov(!(sr ^ n) & (n ^ res) & 0x8000 != 0);
        r.sfr.set_s(res & 0x8000 != 0);
        r.sfr.set_cy(res >= 0x10000);
        r.sfr.set_z(res as u16 == 0);
        r.set_dr(res);
        r.reset();
    }

    //$60-6f(alt0) sub rN
    //$60-6f(alt1) sbc rN
    //$60-6f(alt2) sub #N
    //$60-6f(alt3) cmp rN
    fn instruction_sub_sbc_cmp(&mut self, mut n: u32) {
        let r = self.regs();
        let (alt1, alt2) = (r.sfr.alt1(), r.sfr.alt2());
        if !alt2 || alt1 {
            n = r.r[n as usize].get();
        }
        let sr = r.sr();
        let borrow = if !alt2 && alt1 { !r.sfr.cy() as i32 } else { 0 };
        let res: i32 = sr as i32 - n as i32 - borrow;
        r.sfr.set_ov((sr ^ n) & (sr ^ res as u32) & 0x8000 != 0);
        r.sfr.set_s(res as u32 & 0x8000 != 0);
        r.sfr.set_cy(res >= 0);
        r.sfr.set_z(res as u16 == 0);
        if !alt2 || !alt1 {
            r.set_dr(res as u32);
        }
        r.reset();
    }

    //$70 merge
    fn instruction_merge(&mut self) {
        let r = self.regs();
        r.set_dr((r.r[7].get() & 0xff00) | (r.r[8].get() >> 8));
        let d = r.dr();
        r.sfr.set_ov(d & 0xc0c0 != 0);
        r.sfr.set_s(d & 0x8080 != 0);
        r.sfr.set_cy(d & 0xe0e0 != 0);
        r.sfr.set_z(d & 0xf0f0 != 0);
        r.reset();
    }

    //$71-7f(alt0) and rN
    //$71-7f(alt1) bic rN
    //$71-7f(alt2) and #N
    //$71-7f(alt3) bic #N
    fn instruction_and_bic(&mut self, mut n: u32) {
        let r = self.regs();
        if !r.sfr.alt2() {
            n = r.r[n as usize].get();
        }
        r.set_dr(r.sr() & if r.sfr.alt1() { !n } else { n });
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$80-8f(alt0) mult rN
    //$80-8f(alt1) umult rN
    //$80-8f(alt2) mult #N
    //$80-8f(alt3) umult #N
    fn instruction_mult_umult(&mut self, mut n: u32) {
        let r = self.regs();
        if !r.sfr.alt2() {
            n = r.r[n as usize].get();
        }
        let sr = r.sr();
        let v = if !r.sfr.alt1() {
            ((sr as u8 as i8 as i32) * (n as u8 as i8 as i32)) as u16
        } else {
            ((sr as u8 as u32) * (n as u8 as u32)) as u16
        };
        r.set_dr(v as u32);
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
        if !r.cfgr.ms0 {
            let c = if r.clsr { 1 } else { 2 };
            self.step(c);
        }
    }

    //$90 sbk
    fn instruction_sbk(&mut self) {
        let r = self.regs();
        let (addr, sr) = (r.ramaddr, r.sr());
        self.write_ram_buffer(addr ^ 0, sr as u8);
        self.write_ram_buffer(addr ^ 1, (sr >> 8) as u8);
        self.regs().reset();
    }

    //$91-94 link #N
    fn instruction_link(&mut self, n: u32) {
        let r = self.regs();
        let v = r.r[15].get() + n;
        r.r[11].set(v);
        r.reset();
    }

    //$95 sex
    fn instruction_sex(&mut self) {
        let r = self.regs();
        r.set_dr(r.sr() as u8 as i8 as i32 as u32);
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$96(alt0) asr
    //$96(alt1) div2
    fn instruction_asr_div2(&mut self) {
        let r = self.regs();
        let sr = r.sr();
        r.sfr.set_cy(sr & 1 != 0);
        let extra = if r.sfr.alt1() { ((sr + 1) >> 16) as i32 } else { 0 };
        r.set_dr((((sr as u16 as i16 as i32) >> 1) + extra) as u32);
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$97 ror
    fn instruction_ror(&mut self) {
        let r = self.regs();
        let carry = r.sr() & 1 != 0;
        r.set_dr(((r.sfr.cy() as u32) << 15) | (r.sr() >> 1));
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_cy(carry);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$98-9d(alt0) jmp rN
    //$98-9d(alt1) ljmp rN
    fn instruction_jmp_ljmp(&mut self, n: u32) {
        let r = self.regs();
        if !r.sfr.alt1() {
            let v = r.r[n as usize].get();
            r.r[15].set(v);
        } else {
            r.pbr = (r.r[n as usize].get() & 0x7f) as u8;
            let v = r.sr();
            r.r[15].set(v);
            r.cbr = (r.r[15].get() & 0xfff0) as u16;
            self.flush_cache();
        }
        self.regs().reset();
    }

    //$9e lob
    fn instruction_lob(&mut self) {
        let r = self.regs();
        r.set_dr(r.sr() & 0xff);
        r.sfr.set_s(r.dr() & 0x80 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$9f(alt0) fmult
    //$9f(alt1) lmult
    fn instruction_fmult_lmult(&mut self) {
        let r = self.regs();
        let result = ((r.sr() as u16 as i16 as i32) * (r.r[6].data as i16 as i32)) as u32;
        if r.sfr.alt1() {
            r.r[4].set(result);
        }
        r.set_dr(result >> 16);
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_cy(result & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
        let c = (if r.cfgr.ms0 { 3 } else { 7 }) * (if r.clsr { 1 } else { 2 });
        self.step(c);
    }

    //$a0-af(alt0) ibt rN,#pp
    //$a0-af(alt1) lms rN,(yy)
    //$a0-af(alt2) sms (yy),rN
    fn instruction_ibt_lms_sms(&mut self, n: u32) {
        let n = n as usize;
        let f = self.regs().sfr;
        if f.alt1() {
            let addr = (self.pipe() as u16) << 1;
            self.regs().ramaddr = addr;
            let lo = self.read_ram_buffer(addr ^ 0);
            let hi = self.read_ram_buffer(addr ^ 1);
            self.regs().r[n].set((hi as u32) << 8 | lo as u32);
        } else if f.alt2() {
            let addr = (self.pipe() as u16) << 1;
            self.regs().ramaddr = addr;
            let v = self.regs().r[n].get();
            self.write_ram_buffer(addr ^ 0, v as u8);
            self.write_ram_buffer(addr ^ 1, (v >> 8) as u8);
        } else {
            let v = self.pipe() as i8 as i32 as u32;
            self.regs().r[n].set(v);
        }
        self.regs().reset();
    }

    //$b0-bf(b0) from rN
    //$b0-bf(b1) moves rN
    fn instruction_from_moves(&mut self, n: u32) {
        let r = self.regs();
        if !r.sfr.b() {
            r.sreg = n as usize;
        } else {
            let v = r.r[n as usize].get();
            r.set_dr(v);
            r.sfr.set_ov(r.dr() & 0x80 != 0);
            r.sfr.set_s(r.dr() & 0x8000 != 0);
            r.sfr.set_z(r.dr() == 0);
            r.reset();
        }
    }

    //$c0 hib
    fn instruction_hib(&mut self) {
        let r = self.regs();
        r.set_dr(r.sr() >> 8);
        r.sfr.set_s(r.dr() & 0x80 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$c1-cf(alt0) or rN
    //$c1-cf(alt1) xor rN
    //$c1-cf(alt2) or #N
    //$c1-cf(alt3) xor #N
    fn instruction_or_xor(&mut self, mut n: u32) {
        let r = self.regs();
        if !r.sfr.alt2() {
            n = r.r[n as usize].get();
        }
        r.set_dr(if !r.sfr.alt1() { r.sr() | n } else { r.sr() ^ n });
        r.sfr.set_s(r.dr() & 0x8000 != 0);
        r.sfr.set_z(r.dr() == 0);
        r.reset();
    }

    //$d0-de inc rN
    fn instruction_inc(&mut self, n: u32) {
        let r = self.regs();
        let n = n as usize;
        let v = r.r[n].get() + 1;
        r.r[n].set(v);
        r.sfr.set_s(r.r[n].get() & 0x8000 != 0);
        r.sfr.set_z(r.r[n].get() == 0);
        r.reset();
    }

    //$df(alt0) getc
    //$df(alt2) ramb
    //$df(alt3) romb
    fn instruction_getc_ramb_romb(&mut self) {
        let f = self.regs().sfr;
        if !f.alt2() {
            let v = self.read_rom_buffer();
            let c = self.color(v);
            self.regs().colr = c;
        } else if !f.alt1() {
            self.sync_ram_buffer();
            let r = self.regs();
            r.rambr = r.sr() & 0x01 != 0;
        } else {
            self.sync_rom_buffer();
            let r = self.regs();
            r.rombr = (r.sr() & 0x7f) as u8;
        }
        self.regs().reset();
    }

    //$e0-ee dec rN
    fn instruction_dec(&mut self, n: u32) {
        let r = self.regs();
        let n = n as usize;
        let v = r.r[n].get().wrapping_sub(1);
        r.r[n].set(v);
        r.sfr.set_s(r.r[n].get() & 0x8000 != 0);
        r.sfr.set_z(r.r[n].get() == 0);
        r.reset();
    }

    //$ef(alt0) getb
    //$ef(alt1) getbh
    //$ef(alt2) getbl
    //$ef(alt3) getbs
    fn instruction_getb(&mut self) {
        let f = self.regs().sfr;
        let mode = (f.alt2() as u32) << 1 | f.alt1() as u32;
        let b = self.read_rom_buffer() as u32;
        let r = self.regs();
        let v = match mode {
            0 => b,
            1 => b << 8 | (r.sr() & 0xff),
            2 => (r.sr() & 0xff00) | b,
            _ => b as u8 as i8 as i32 as u32,
        };
        r.set_dr(v);
        r.reset();
    }

    //$f0-ff(alt0) iwt rN,#xx
    //$f0-ff(alt1) lm rN,(xx)
    //$f0-ff(alt2) sm (xx),rN
    fn instruction_iwt_lm_sm(&mut self, n: u32) {
        let n = n as usize;
        let f = self.regs().sfr;
        if f.alt1() {
            let lo = self.pipe() as u16;
            self.regs().ramaddr = lo;
            let hi = self.pipe() as u16;
            self.regs().ramaddr |= hi << 8;
            let addr = self.regs().ramaddr;
            let lo = self.read_ram_buffer(addr ^ 0);
            let hi = self.read_ram_buffer(addr ^ 1);
            self.regs().r[n].set((hi as u32) << 8 | lo as u32);
        } else if f.alt2() {
            let lo = self.pipe() as u16;
            self.regs().ramaddr = lo;
            let hi = self.pipe() as u16;
            self.regs().ramaddr |= hi << 8;
            let addr = self.regs().ramaddr;
            let v = self.regs().r[n].get();
            self.write_ram_buffer(addr ^ 0, v as u8);
            self.write_ram_buffer(addr ^ 1, (v >> 8) as u8);
        } else {
            let lo = self.pipe() as u32;
            let hi = self.pipe() as u32;
            self.regs().r[n].set(hi << 8 | lo);
        }
        self.regs().reset();
    }
}
