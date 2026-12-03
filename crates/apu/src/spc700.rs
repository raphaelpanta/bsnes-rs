//! Sony SPC700 CPU core (port of bsnes `processor/spc700`).
//!
//! The core is a trait with provided methods, mirroring the C++ base class with
//! pure-virtual `idle`/`read`/`write`. Implementors supply the bus and register
//! storage; everything else is monomorphized into the implementor.
//!
//! Note on `WAIT`/`STOP`: bsnes loops `read(PC); idle();` inside the opcode until
//! the scheduler synchronizes (it yields from within the bus calls). In the
//! catch-up model that would never return, so each call to [`Spc700::main`] performs
//! exactly one iteration of that loop while `r.wait`/`r.stop` is set. The sequence
//! of bus cycles is identical.

/// Processor status word.
#[derive(savestate::Serializable, Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Flags {
    pub c: bool, // carry
    pub z: bool, // zero
    pub i: bool, // interrupt disable
    pub h: bool, // half-carry
    pub b: bool, // break
    pub p: bool, // page
    pub v: bool, // overflow
    pub n: bool, // negative
}

impl Flags {
    #[inline(always)]
    pub fn bits(self) -> u8 {
        (self.c as u8)
            | (self.z as u8) << 1
            | (self.i as u8) << 2
            | (self.h as u8) << 3
            | (self.b as u8) << 4
            | (self.p as u8) << 5
            | (self.v as u8) << 6
            | (self.n as u8) << 7
    }

    #[inline(always)]
    pub fn set_bits(&mut self, data: u8) {
        self.c = data & 0x01 != 0;
        self.z = data & 0x02 != 0;
        self.i = data & 0x04 != 0;
        self.h = data & 0x08 != 0;
        self.b = data & 0x10 != 0;
        self.p = data & 0x20 != 0;
        self.v = data & 0x40 != 0;
        self.n = data & 0x80 != 0;
    }

    #[inline(always)]
    pub fn from_bits(data: u8) -> Self {
        let mut f = Flags::default();
        f.set_bits(data);
        f
    }
}

/// SPC700 register file.
#[derive(savestate::Serializable, Clone, Copy, Default, Debug)]
pub struct Registers {
    pub pc: u16,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub s: u8,
    pub p: Flags,
    pub wait: bool,
    pub stop: bool,
}

impl Registers {
    #[inline(always)]
    pub fn ya(&self) -> u16 {
        (self.y as u16) << 8 | self.a as u16
    }
    #[inline(always)]
    pub fn set_ya(&mut self, v: u16) {
        self.a = v as u8;
        self.y = (v >> 8) as u8;
    }
}

/// Register selector (stands in for the C++ `uint8&` parameters).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Reg {
    A,
    X,
    Y,
    S,
}

/// Flag selector (stands in for the C++ `bool&` parameter of instructionFlagSet).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flag {
    C,
    I,
    P,
}

type Fps<T> = fn(&mut T, u8) -> u8;
type Fpb<T> = fn(&mut T, u8, u8) -> u8;
type Fpw<T> = fn(&mut T, u16, u16) -> u16;

pub trait Spc700: Sized {
    fn regs(&self) -> &Registers;
    fn regs_mut(&mut self) -> &mut Registers;

    fn idle(&mut self);
    fn read(&mut self, address: u16) -> u8;
    fn write(&mut self, address: u16, data: u8);

    /// Side-effect free read used by the disassembler.
    fn read_disassembler(&mut self, _address: u16) -> u8 {
        0
    }

    // ---------------------------------------------------------------- spc700.cpp

    fn spc700_power(&mut self) {
        let r = self.regs_mut();
        r.pc = 0x0000;
        r.set_ya(0x0000);
        r.x = 0x00;
        r.s = 0xef;
        r.p.set_bits(0x02);
        r.wait = false;
        r.stop = false;
    }

    /// Equivalent of bsnes `SMP::main()` body: one instruction (or one WAIT/STOP loop iteration).
    #[inline]
    fn main(&mut self) {
        if self.regs().wait {
            return self.instruction_wait_step();
        }
        if self.regs().stop {
            return self.instruction_stop_step();
        }
        self.instruction();
    }

    // ---------------------------------------------------------------- helpers

    #[inline(always)]
    fn get_reg(&self, reg: Reg) -> u8 {
        let r = self.regs();
        match reg {
            Reg::A => r.a,
            Reg::X => r.x,
            Reg::Y => r.y,
            Reg::S => r.s,
        }
    }

    #[inline(always)]
    fn set_reg(&mut self, reg: Reg, v: u8) {
        let r = self.regs_mut();
        match reg {
            Reg::A => r.a = v,
            Reg::X => r.x = v,
            Reg::Y => r.y = v,
            Reg::S => r.s = v,
        }
    }

    #[inline(always)]
    fn pc(&self) -> u16 {
        self.regs().pc
    }

    #[inline(always)]
    fn set_pc(&mut self, v: u16) {
        self.regs_mut().pc = v;
    }

    #[inline(always)]
    fn flags(&mut self) -> &mut Flags {
        &mut self.regs_mut().p
    }

    // ---------------------------------------------------------------- memory.cpp

    #[inline(always)]
    fn fetch(&mut self) -> u8 {
        let pc = self.regs().pc;
        self.regs_mut().pc = pc.wrapping_add(1);
        self.read(pc)
    }

    #[inline(always)]
    fn load(&mut self, address: u8) -> u8 {
        let a = (self.regs().p.p as u16) << 8 | address as u16;
        self.read(a)
    }

    #[inline(always)]
    fn store(&mut self, address: u8, data: u8) {
        let a = (self.regs().p.p as u16) << 8 | address as u16;
        self.write(a, data)
    }

    #[inline(always)]
    fn pull(&mut self) -> u8 {
        let s = self.regs().s.wrapping_add(1);
        self.regs_mut().s = s;
        self.read(0x100 | s as u16)
    }

    #[inline(always)]
    fn push(&mut self, data: u8) {
        let s = self.regs().s;
        self.regs_mut().s = s.wrapping_sub(1);
        self.write(0x100 | s as u16, data)
    }

    // ---------------------------------------------------------------- algorithms.cpp

    #[inline(always)]
    fn alg_adc(&mut self, x: u8, y: u8) -> u8 {
        let f = self.flags();
        let z = x as i32 + y as i32 + f.c as i32;
        let (x, y) = (x as i32, y as i32);
        f.c = z > 0xff;
        f.z = z as u8 == 0;
        f.h = (x ^ y ^ z) & 0x10 != 0;
        f.v = !(x ^ y) & (x ^ z) & 0x80 != 0;
        f.n = z & 0x80 != 0;
        z as u8
    }

    #[inline(always)]
    fn alg_and(&mut self, x: u8, y: u8) -> u8 {
        let x = x & y;
        let f = self.flags();
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_asl(&mut self, x: u8) -> u8 {
        let f = self.flags();
        f.c = x & 0x80 != 0;
        let x = x << 1;
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_cmp(&mut self, x: u8, y: u8) -> u8 {
        let z = x as i32 - y as i32;
        let f = self.flags();
        f.c = z >= 0;
        f.z = z as u8 == 0;
        f.n = z & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_dec(&mut self, x: u8) -> u8 {
        let x = x.wrapping_sub(1);
        let f = self.flags();
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_eor(&mut self, x: u8, y: u8) -> u8 {
        let x = x ^ y;
        let f = self.flags();
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_inc(&mut self, x: u8) -> u8 {
        let x = x.wrapping_add(1);
        let f = self.flags();
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_ld(&mut self, _x: u8, y: u8) -> u8 {
        let f = self.flags();
        f.z = y == 0;
        f.n = y & 0x80 != 0;
        y
    }

    #[inline(always)]
    fn alg_lsr(&mut self, x: u8) -> u8 {
        let f = self.flags();
        f.c = x & 0x01 != 0;
        let x = x >> 1;
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_or(&mut self, x: u8, y: u8) -> u8 {
        let x = x | y;
        let f = self.flags();
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_rol(&mut self, x: u8) -> u8 {
        let f = self.flags();
        let carry = f.c as u8;
        f.c = x & 0x80 != 0;
        let x = x << 1 | carry;
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_ror(&mut self, x: u8) -> u8 {
        let f = self.flags();
        let carry = f.c as u8;
        f.c = x & 0x01 != 0;
        let x = carry << 7 | x >> 1;
        f.z = x == 0;
        f.n = x & 0x80 != 0;
        x
    }

    #[inline(always)]
    fn alg_sbc(&mut self, x: u8, y: u8) -> u8 {
        self.alg_adc(x, !y)
    }

    #[inline(always)]
    fn alg_adw(&mut self, x: u16, y: u16) -> u16 {
        self.flags().c = false;
        let mut z = self.alg_adc(x as u8, y as u8) as u16;
        z |= (self.alg_adc((x >> 8) as u8, (y >> 8) as u8) as u16) << 8;
        self.flags().z = z == 0;
        z
    }

    #[inline(always)]
    fn alg_cpw(&mut self, x: u16, y: u16) -> u16 {
        let z = x as i32 - y as i32;
        let f = self.flags();
        f.c = z >= 0;
        f.z = z as u16 == 0;
        f.n = z & 0x8000 != 0;
        x
    }

    #[inline(always)]
    fn alg_ldw(&mut self, _x: u16, y: u16) -> u16 {
        let f = self.flags();
        f.z = y == 0;
        f.n = y & 0x8000 != 0;
        y
    }

    #[inline(always)]
    fn alg_sbw(&mut self, x: u16, y: u16) -> u16 {
        self.flags().c = true;
        let mut z = self.alg_sbc(x as u8, y as u8) as u16;
        z |= (self.alg_sbc((x >> 8) as u8, (y >> 8) as u8) as u16) << 8;
        self.flags().z = z == 0;
        z
    }

    // ---------------------------------------------------------------- instructions.cpp

    #[inline(always)]
    fn fetch16(&mut self) -> u16 {
        let lo = self.fetch() as u16;
        let hi = self.fetch() as u16;
        lo | hi << 8
    }

    #[inline(always)]
    fn instruction_absolute_bit_modify(&mut self, mode: u8) {
        let mut address = self.fetch16();
        let bit = (address >> 13) as u8;
        address &= 0x1fff;
        let mut data = self.read(address);
        let b = data & (1 << bit) != 0;
        match mode {
            0 => {
                self.idle();
                self.flags().c |= b;
            }
            1 => {
                self.idle();
                self.flags().c |= !b;
            }
            2 => self.flags().c &= b,
            3 => self.flags().c &= !b,
            4 => {
                self.idle();
                self.flags().c ^= b;
            }
            5 => self.flags().c = b,
            6 => {
                self.idle();
                data &= !(1 << bit);
                data |= (self.regs().p.c as u8) << bit;
                self.write(address, data);
            }
            _ => {
                data ^= 1 << bit;
                self.write(address, data);
            }
        }
    }

    #[inline(always)]
    fn instruction_absolute_bit_set(&mut self, bit: u8, value: bool) {
        let address = self.fetch();
        let mut data = self.load(address);
        data &= !(1 << bit);
        data |= (value as u8) << bit;
        self.store(address, data);
    }

    #[inline(always)]
    fn instruction_absolute_read(&mut self, op: Fpb<Self>, target: Reg) {
        let address = self.fetch16();
        let data = self.read(address);
        let t = self.get_reg(target);
        let v = op(self, t, data);
        self.set_reg(target, v);
    }

    #[inline(always)]
    fn instruction_absolute_modify(&mut self, op: Fps<Self>) {
        let address = self.fetch16();
        let data = self.read(address);
        let v = op(self, data);
        self.write(address, v);
    }

    #[inline(always)]
    fn instruction_absolute_write(&mut self, data: Reg) {
        let address = self.fetch16();
        self.read(address);
        let d = self.get_reg(data);
        self.write(address, d);
    }

    #[inline(always)]
    fn instruction_absolute_indexed_read(&mut self, op: Fpb<Self>, index: Reg) {
        let address = self.fetch16();
        self.idle();
        let a = address.wrapping_add(self.get_reg(index) as u16);
        let data = self.read(a);
        let acc = self.regs().a;
        let v = op(self, acc, data);
        self.regs_mut().a = v;
    }

    #[inline(always)]
    fn instruction_absolute_indexed_write(&mut self, index: Reg) {
        let address = self.fetch16();
        self.idle();
        let a = address.wrapping_add(self.get_reg(index) as u16);
        self.read(a);
        let acc = self.regs().a;
        self.write(a, acc);
    }

    #[inline(always)]
    fn branch_to(&mut self, displacement: u8) {
        self.idle();
        self.idle();
        let pc = self.pc().wrapping_add(displacement as i8 as u16);
        self.set_pc(pc);
    }

    #[inline(always)]
    fn instruction_branch(&mut self, take: bool) {
        let data = self.fetch();
        if !take {
            return;
        }
        self.branch_to(data);
    }

    #[inline(always)]
    fn instruction_branch_bit(&mut self, bit: u8, matching: bool) {
        let address = self.fetch();
        let data = self.load(address);
        self.idle();
        let displacement = self.fetch();
        if (data & (1 << bit) != 0) != matching {
            return;
        }
        self.branch_to(displacement);
    }

    #[inline(always)]
    fn instruction_branch_not_direct(&mut self) {
        let address = self.fetch();
        let data = self.load(address);
        self.idle();
        let displacement = self.fetch();
        if self.regs().a == data {
            return;
        }
        self.branch_to(displacement);
    }

    #[inline(always)]
    fn instruction_branch_not_direct_decrement(&mut self) {
        let address = self.fetch();
        let data = self.load(address).wrapping_sub(1);
        self.store(address, data);
        let displacement = self.fetch();
        if data == 0 {
            return;
        }
        self.branch_to(displacement);
    }

    #[inline(always)]
    fn instruction_branch_not_direct_indexed(&mut self, index: Reg) {
        let address = self.fetch();
        self.idle();
        let data = self.load(address.wrapping_add(self.get_reg(index)));
        self.idle();
        let displacement = self.fetch();
        if self.regs().a == data {
            return;
        }
        self.branch_to(displacement);
    }

    #[inline(always)]
    fn instruction_branch_not_y_decrement(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        let displacement = self.fetch();
        let y = self.regs().y.wrapping_sub(1);
        self.regs_mut().y = y;
        if y == 0 {
            return;
        }
        self.branch_to(displacement);
    }

    #[inline(always)]
    fn instruction_break(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.push((pc >> 8) as u8);
        self.push(pc as u8);
        let p = self.regs().p.bits();
        self.push(p);
        self.idle();
        let mut address = self.read(0xffde) as u16;
        address |= (self.read(0xffdf) as u16) << 8;
        self.set_pc(address);
        let f = self.flags();
        f.i = false;
        f.b = true;
    }

    #[inline(always)]
    fn instruction_call_absolute(&mut self) {
        let address = self.fetch16();
        self.idle();
        let pc = self.pc();
        self.push((pc >> 8) as u8);
        self.push(pc as u8);
        self.idle();
        self.idle();
        self.set_pc(address);
    }

    #[inline(always)]
    fn instruction_call_page(&mut self) {
        let address = self.fetch();
        self.idle();
        let pc = self.pc();
        self.push((pc >> 8) as u8);
        self.push(pc as u8);
        self.idle();
        self.set_pc(0xff00 | address as u16);
    }

    #[inline(always)]
    fn instruction_call_table(&mut self, vector: u8) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        self.push((pc >> 8) as u8);
        self.push(pc as u8);
        self.idle();
        let address = 0xffdeu16.wrapping_sub((vector as u16) << 1);
        let mut npc = self.read(address) as u16;
        npc |= (self.read(address.wrapping_add(1)) as u16) << 8;
        self.set_pc(npc);
    }

    #[inline(always)]
    fn instruction_complement_carry(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        let f = self.flags();
        f.c = !f.c;
    }

    #[inline(always)]
    fn instruction_decimal_adjust_add(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        let r = self.regs_mut();
        if r.p.c || r.a > 0x99 {
            r.a = r.a.wrapping_add(0x60);
            r.p.c = true;
        }
        if r.p.h || (r.a & 15) > 0x09 {
            r.a = r.a.wrapping_add(0x06);
        }
        r.p.z = r.a == 0;
        r.p.n = r.a & 0x80 != 0;
    }

    #[inline(always)]
    fn instruction_decimal_adjust_sub(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        let r = self.regs_mut();
        if !r.p.c || r.a > 0x99 {
            r.a = r.a.wrapping_sub(0x60);
            r.p.c = false;
        }
        if !r.p.h || (r.a & 15) > 0x09 {
            r.a = r.a.wrapping_sub(0x06);
        }
        r.p.z = r.a == 0;
        r.p.n = r.a & 0x80 != 0;
    }

    #[inline(always)]
    fn instruction_direct_read(&mut self, op: Fpb<Self>, target: Reg) {
        let address = self.fetch();
        let data = self.load(address);
        let t = self.get_reg(target);
        let v = op(self, t, data);
        self.set_reg(target, v);
    }

    #[inline(always)]
    fn instruction_direct_modify(&mut self, op: Fps<Self>) {
        let address = self.fetch();
        let data = self.load(address);
        let v = op(self, data);
        self.store(address, v);
    }

    #[inline(always)]
    fn instruction_direct_write(&mut self, data: Reg) {
        let address = self.fetch();
        self.load(address);
        let d = self.get_reg(data);
        self.store(address, d);
    }

    #[inline(always)]
    fn instruction_direct_direct_compare(&mut self, op: Fpb<Self>) {
        let source = self.fetch();
        let rhs = self.load(source);
        let target = self.fetch();
        let lhs = self.load(target);
        op(self, lhs, rhs);
        self.idle();
    }

    #[inline(always)]
    fn instruction_direct_direct_modify(&mut self, op: Fpb<Self>) {
        let source = self.fetch();
        let rhs = self.load(source);
        let target = self.fetch();
        let lhs = self.load(target);
        let lhs = op(self, lhs, rhs);
        self.store(target, lhs);
    }

    #[inline(always)]
    fn instruction_direct_direct_write(&mut self) {
        let source = self.fetch();
        let data = self.load(source);
        let target = self.fetch();
        self.store(target, data);
    }

    #[inline(always)]
    fn instruction_direct_immediate_compare(&mut self, op: Fpb<Self>) {
        let immediate = self.fetch();
        let address = self.fetch();
        let data = self.load(address);
        op(self, data, immediate);
        self.idle();
    }

    #[inline(always)]
    fn instruction_direct_immediate_modify(&mut self, op: Fpb<Self>) {
        let immediate = self.fetch();
        let address = self.fetch();
        let data = self.load(address);
        let data = op(self, data, immediate);
        self.store(address, data);
    }

    #[inline(always)]
    fn instruction_direct_immediate_write(&mut self) {
        let immediate = self.fetch();
        let address = self.fetch();
        self.load(address);
        self.store(address, immediate);
    }

    #[inline(always)]
    fn instruction_direct_compare_word(&mut self, op: Fpw<Self>) {
        let address = self.fetch();
        let mut data = self.load(address) as u16;
        data |= (self.load(address.wrapping_add(1)) as u16) << 8;
        let ya = self.regs().ya();
        let v = op(self, ya, data);
        self.regs_mut().set_ya(v);
    }

    #[inline(always)]
    fn instruction_direct_read_word(&mut self, op: Fpw<Self>) {
        let address = self.fetch();
        let mut data = self.load(address) as u16;
        self.idle();
        data |= (self.load(address.wrapping_add(1)) as u16) << 8;
        let ya = self.regs().ya();
        let v = op(self, ya, data);
        self.regs_mut().set_ya(v);
    }

    #[inline(always)]
    fn instruction_direct_modify_word(&mut self, adjust: i32) {
        let address = self.fetch();
        let mut data = (self.load(address) as u16).wrapping_add(adjust as u16);
        self.store(address, data as u8);
        data = data.wrapping_add((self.load(address.wrapping_add(1)) as u16) << 8);
        self.store(address.wrapping_add(1), (data >> 8) as u8);
        let f = self.flags();
        f.z = data == 0;
        f.n = data & 0x8000 != 0;
    }

    #[inline(always)]
    fn instruction_direct_write_word(&mut self) {
        let address = self.fetch();
        self.load(address);
        let (a, y) = (self.regs().a, self.regs().y);
        self.store(address, a);
        self.store(address.wrapping_add(1), y);
    }

    #[inline(always)]
    fn instruction_direct_indexed_read(&mut self, op: Fpb<Self>, target: Reg, index: Reg) {
        let address = self.fetch();
        self.idle();
        let data = self.load(address.wrapping_add(self.get_reg(index)));
        let t = self.get_reg(target);
        let v = op(self, t, data);
        self.set_reg(target, v);
    }

    #[inline(always)]
    fn instruction_direct_indexed_modify(&mut self, op: Fps<Self>, index: Reg) {
        let address = self.fetch();
        self.idle();
        let a = address.wrapping_add(self.get_reg(index));
        let data = self.load(a);
        let v = op(self, data);
        self.store(a, v);
    }

    #[inline(always)]
    fn instruction_direct_indexed_write(&mut self, data: Reg, index: Reg) {
        let address = self.fetch();
        self.idle();
        let a = address.wrapping_add(self.get_reg(index));
        self.load(a);
        let d = self.get_reg(data);
        self.store(a, d);
    }

    #[inline(always)]
    fn instruction_divide(&mut self) {
        let pc = self.pc();
        self.read(pc);
        for _ in 0..10 {
            self.idle();
        }
        let r = self.regs_mut();
        let ya = r.ya() as u32;
        let (x, y) = (r.x as u32, r.y as u32);
        //overflow set if quotient >= 256
        r.p.h = (y & 15) >= (x & 15);
        r.p.v = y >= x;
        if y < (x << 1) {
            //if quotient is <= 511 (will fit into 9-bit result)
            r.a = (ya / x) as u8;
            r.y = (ya % x) as u8;
        } else {
            //otherwise, the quotient won't fit into VF + A
            //this emulates the odd behavior of the S-SMP in this case
            r.a = (255 - (ya - (x << 9)) / (256 - x)) as u8;
            r.y = (x + (ya - (x << 9)) % (256 - x)) as u8;
        }
        //result is set based on a (quotient) only
        r.p.z = r.a == 0;
        r.p.n = r.a & 0x80 != 0;
    }

    #[inline(always)]
    fn instruction_exchange_nibble(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        self.idle();
        self.idle();
        let r = self.regs_mut();
        r.a = r.a.rotate_left(4);
        r.p.z = r.a == 0;
        r.p.n = r.a & 0x80 != 0;
    }

    #[inline(always)]
    fn instruction_flag_set(&mut self, flag: Flag, value: bool) {
        let pc = self.pc();
        self.read(pc);
        if flag == Flag::I {
            self.idle();
        }
        let f = self.flags();
        match flag {
            Flag::C => f.c = value,
            Flag::I => f.i = value,
            Flag::P => f.p = value,
        }
    }

    #[inline(always)]
    fn instruction_immediate_read(&mut self, op: Fpb<Self>, target: Reg) {
        let data = self.fetch();
        let t = self.get_reg(target);
        let v = op(self, t, data);
        self.set_reg(target, v);
    }

    #[inline(always)]
    fn instruction_implied_modify(&mut self, op: Fps<Self>, target: Reg) {
        let pc = self.pc();
        self.read(pc);
        let t = self.get_reg(target);
        let v = op(self, t);
        self.set_reg(target, v);
    }

    #[inline(always)]
    fn indexed_indirect_address(&mut self, index: Reg) -> u16 {
        let indirect = self.fetch();
        self.idle();
        let i = indirect.wrapping_add(self.get_reg(index));
        let mut address = self.load(i) as u16;
        address |= (self.load(i.wrapping_add(1)) as u16) << 8;
        address
    }

    #[inline(always)]
    fn instruction_indexed_indirect_read(&mut self, op: Fpb<Self>, index: Reg) {
        let address = self.indexed_indirect_address(index);
        let data = self.read(address);
        let a = self.regs().a;
        let v = op(self, a, data);
        self.regs_mut().a = v;
    }

    #[inline(always)]
    fn instruction_indexed_indirect_write(&mut self, data: Reg, index: Reg) {
        let address = self.indexed_indirect_address(index);
        self.read(address);
        let d = self.get_reg(data);
        self.write(address, d);
    }

    #[inline(always)]
    fn indirect_indexed_address(&mut self, index: Reg) -> u16 {
        let indirect = self.fetch();
        let mut address = self.load(indirect) as u16;
        address |= (self.load(indirect.wrapping_add(1)) as u16) << 8;
        self.idle();
        address.wrapping_add(self.get_reg(index) as u16)
    }

    #[inline(always)]
    fn instruction_indirect_indexed_read(&mut self, op: Fpb<Self>, index: Reg) {
        let address = self.indirect_indexed_address(index);
        let data = self.read(address);
        let a = self.regs().a;
        let v = op(self, a, data);
        self.regs_mut().a = v;
    }

    #[inline(always)]
    fn instruction_indirect_indexed_write(&mut self, data: Reg, index: Reg) {
        let address = self.indirect_indexed_address(index);
        self.read(address);
        let d = self.get_reg(data);
        self.write(address, d);
    }

    #[inline(always)]
    fn instruction_indirect_x_read(&mut self, op: Fpb<Self>) {
        let pc = self.pc();
        self.read(pc);
        let x = self.regs().x;
        let data = self.load(x);
        let a = self.regs().a;
        let v = op(self, a, data);
        self.regs_mut().a = v;
    }

    #[inline(always)]
    fn instruction_indirect_x_write(&mut self, data: Reg) {
        let pc = self.pc();
        self.read(pc);
        let x = self.regs().x;
        self.load(x);
        let d = self.get_reg(data);
        self.store(x, d);
    }

    #[inline(always)]
    fn instruction_indirect_x_increment_read(&mut self, data: Reg) {
        let pc = self.pc();
        self.read(pc);
        let x = self.regs().x;
        self.regs_mut().x = x.wrapping_add(1);
        let d = self.load(x);
        self.set_reg(data, d);
        self.idle(); //quirk: consumes extra idle cycle compared to most read instructions
        let f = self.flags();
        f.z = d == 0;
        f.n = d & 0x80 != 0;
    }

    #[inline(always)]
    fn instruction_indirect_x_increment_write(&mut self, data: Reg) {
        let pc = self.pc();
        self.read(pc);
        self.idle(); //quirk: not a read cycle as with most write instructions
        let x = self.regs().x;
        self.regs_mut().x = x.wrapping_add(1);
        let d = self.get_reg(data);
        self.store(x, d);
    }

    #[inline(always)]
    fn instruction_indirect_x_compare_indirect_y(&mut self, op: Fpb<Self>) {
        let pc = self.pc();
        self.read(pc);
        let y = self.regs().y;
        let rhs = self.load(y);
        let x = self.regs().x;
        let lhs = self.load(x);
        op(self, lhs, rhs);
        self.idle();
    }

    #[inline(always)]
    fn instruction_indirect_x_write_indirect_y(&mut self, op: Fpb<Self>) {
        let pc = self.pc();
        self.read(pc);
        let y = self.regs().y;
        let rhs = self.load(y);
        let x = self.regs().x;
        let lhs = self.load(x);
        let lhs = op(self, lhs, rhs);
        let x = self.regs().x;
        self.store(x, lhs);
    }

    #[inline(always)]
    fn instruction_jump_absolute(&mut self) {
        let address = self.fetch16();
        self.set_pc(address);
    }

    #[inline(always)]
    fn instruction_jump_indirect_x(&mut self) {
        let address = self.fetch16();
        self.idle();
        let a = address.wrapping_add(self.regs().x as u16);
        let mut pc = self.read(a) as u16;
        pc |= (self.read(a.wrapping_add(1)) as u16) << 8;
        self.set_pc(pc);
    }

    #[inline(always)]
    fn instruction_multiply(&mut self) {
        let pc = self.pc();
        self.read(pc);
        for _ in 0..7 {
            self.idle();
        }
        let r = self.regs_mut();
        let ya = r.y as u16 * r.a as u16;
        r.set_ya(ya);
        //result is set based on y (high-byte) only
        r.p.z = r.y == 0;
        r.p.n = r.y & 0x80 != 0;
    }

    #[inline(always)]
    fn instruction_no_operation(&mut self) {
        let pc = self.pc();
        self.read(pc);
    }

    #[inline(always)]
    fn instruction_overflow_clear(&mut self) {
        let pc = self.pc();
        self.read(pc);
        let f = self.flags();
        f.h = false;
        f.v = false;
    }

    #[inline(always)]
    fn instruction_pull(&mut self, data: Reg) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        let d = self.pull();
        self.set_reg(data, d);
    }

    #[inline(always)]
    fn instruction_pull_p(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        let d = self.pull();
        self.flags().set_bits(d);
    }

    #[inline(always)]
    fn instruction_push(&mut self, data: u8) {
        let pc = self.pc();
        self.read(pc);
        self.push(data);
        self.idle();
    }

    #[inline(always)]
    fn instruction_return_interrupt(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        let p = self.pull();
        self.flags().set_bits(p);
        let mut address = self.pull() as u16;
        address |= (self.pull() as u16) << 8;
        self.set_pc(address);
    }

    #[inline(always)]
    fn instruction_return_subroutine(&mut self) {
        let pc = self.pc();
        self.read(pc);
        self.idle();
        let mut address = self.pull() as u16;
        address |= (self.pull() as u16) << 8;
        self.set_pc(address);
    }

    /// One iteration of bsnes' `instructionStop` loop.
    #[inline(always)]
    fn instruction_stop_step(&mut self) {
        self.regs_mut().stop = true;
        let pc = self.pc();
        self.read(pc);
        self.idle();
    }

    #[inline(always)]
    fn instruction_test_set_bits_absolute(&mut self, set: bool) {
        let address = self.fetch16();
        let data = self.read(address);
        let a = self.regs().a;
        let diff = a as i32 - data as i32;
        let f = self.flags();
        f.z = diff == 0;
        f.n = diff & 0x80 != 0;
        self.read(address);
        self.write(address, if set { data | a } else { data & !a });
    }

    #[inline(always)]
    fn instruction_transfer(&mut self, from: Reg, to: Reg) {
        let pc = self.pc();
        self.read(pc);
        let v = self.get_reg(from);
        self.set_reg(to, v);
        if to == Reg::S {
            return;
        }
        let f = self.flags();
        f.z = v == 0;
        f.n = v & 0x80 != 0;
    }

    /// One iteration of bsnes' `instructionWait` loop.
    #[inline(always)]
    fn instruction_wait_step(&mut self) {
        self.regs_mut().wait = true;
        let pc = self.pc();
        self.read(pc);
        self.idle();
    }

    // ---------------------------------------------------------------- instruction.cpp

    #[inline]
    fn instruction(&mut self) {
        use Reg::*;
        let opcode = self.fetch();
        let p = self.regs().p;
        match opcode {
            0x00 => self.instruction_no_operation(),
            0x01 => self.instruction_call_table(0),
            0x02 => self.instruction_absolute_bit_set(0, true),
            0x03 => self.instruction_branch_bit(0, true),
            0x04 => self.instruction_direct_read(Self::alg_or, A),
            0x05 => self.instruction_absolute_read(Self::alg_or, A),
            0x06 => self.instruction_indirect_x_read(Self::alg_or),
            0x07 => self.instruction_indexed_indirect_read(Self::alg_or, X),
            0x08 => self.instruction_immediate_read(Self::alg_or, A),
            0x09 => self.instruction_direct_direct_modify(Self::alg_or),
            0x0a => self.instruction_absolute_bit_modify(0),
            0x0b => self.instruction_direct_modify(Self::alg_asl),
            0x0c => self.instruction_absolute_modify(Self::alg_asl),
            0x0d => self.instruction_push(p.bits()),
            0x0e => self.instruction_test_set_bits_absolute(true),
            0x0f => self.instruction_break(),
            0x10 => self.instruction_branch(!p.n),
            0x11 => self.instruction_call_table(1),
            0x12 => self.instruction_absolute_bit_set(0, false),
            0x13 => self.instruction_branch_bit(0, false),
            0x14 => self.instruction_direct_indexed_read(Self::alg_or, A, X),
            0x15 => self.instruction_absolute_indexed_read(Self::alg_or, X),
            0x16 => self.instruction_absolute_indexed_read(Self::alg_or, Y),
            0x17 => self.instruction_indirect_indexed_read(Self::alg_or, Y),
            0x18 => self.instruction_direct_immediate_modify(Self::alg_or),
            0x19 => self.instruction_indirect_x_write_indirect_y(Self::alg_or),
            0x1a => self.instruction_direct_modify_word(-1),
            0x1b => self.instruction_direct_indexed_modify(Self::alg_asl, X),
            0x1c => self.instruction_implied_modify(Self::alg_asl, A),
            0x1d => self.instruction_implied_modify(Self::alg_dec, X),
            0x1e => self.instruction_absolute_read(Self::alg_cmp, X),
            0x1f => self.instruction_jump_indirect_x(),
            0x20 => self.instruction_flag_set(Flag::P, false),
            0x21 => self.instruction_call_table(2),
            0x22 => self.instruction_absolute_bit_set(1, true),
            0x23 => self.instruction_branch_bit(1, true),
            0x24 => self.instruction_direct_read(Self::alg_and, A),
            0x25 => self.instruction_absolute_read(Self::alg_and, A),
            0x26 => self.instruction_indirect_x_read(Self::alg_and),
            0x27 => self.instruction_indexed_indirect_read(Self::alg_and, X),
            0x28 => self.instruction_immediate_read(Self::alg_and, A),
            0x29 => self.instruction_direct_direct_modify(Self::alg_and),
            0x2a => self.instruction_absolute_bit_modify(1),
            0x2b => self.instruction_direct_modify(Self::alg_rol),
            0x2c => self.instruction_absolute_modify(Self::alg_rol),
            0x2d => self.instruction_push(self.regs().a),
            0x2e => self.instruction_branch_not_direct(),
            0x2f => self.instruction_branch(true),
            0x30 => self.instruction_branch(p.n),
            0x31 => self.instruction_call_table(3),
            0x32 => self.instruction_absolute_bit_set(1, false),
            0x33 => self.instruction_branch_bit(1, false),
            0x34 => self.instruction_direct_indexed_read(Self::alg_and, A, X),
            0x35 => self.instruction_absolute_indexed_read(Self::alg_and, X),
            0x36 => self.instruction_absolute_indexed_read(Self::alg_and, Y),
            0x37 => self.instruction_indirect_indexed_read(Self::alg_and, Y),
            0x38 => self.instruction_direct_immediate_modify(Self::alg_and),
            0x39 => self.instruction_indirect_x_write_indirect_y(Self::alg_and),
            0x3a => self.instruction_direct_modify_word(1),
            0x3b => self.instruction_direct_indexed_modify(Self::alg_rol, X),
            0x3c => self.instruction_implied_modify(Self::alg_rol, A),
            0x3d => self.instruction_implied_modify(Self::alg_inc, X),
            0x3e => self.instruction_direct_read(Self::alg_cmp, X),
            0x3f => self.instruction_call_absolute(),
            0x40 => self.instruction_flag_set(Flag::P, true),
            0x41 => self.instruction_call_table(4),
            0x42 => self.instruction_absolute_bit_set(2, true),
            0x43 => self.instruction_branch_bit(2, true),
            0x44 => self.instruction_direct_read(Self::alg_eor, A),
            0x45 => self.instruction_absolute_read(Self::alg_eor, A),
            0x46 => self.instruction_indirect_x_read(Self::alg_eor),
            0x47 => self.instruction_indexed_indirect_read(Self::alg_eor, X),
            0x48 => self.instruction_immediate_read(Self::alg_eor, A),
            0x49 => self.instruction_direct_direct_modify(Self::alg_eor),
            0x4a => self.instruction_absolute_bit_modify(2),
            0x4b => self.instruction_direct_modify(Self::alg_lsr),
            0x4c => self.instruction_absolute_modify(Self::alg_lsr),
            0x4d => self.instruction_push(self.regs().x),
            0x4e => self.instruction_test_set_bits_absolute(false),
            0x4f => self.instruction_call_page(),
            0x50 => self.instruction_branch(!p.v),
            0x51 => self.instruction_call_table(5),
            0x52 => self.instruction_absolute_bit_set(2, false),
            0x53 => self.instruction_branch_bit(2, false),
            0x54 => self.instruction_direct_indexed_read(Self::alg_eor, A, X),
            0x55 => self.instruction_absolute_indexed_read(Self::alg_eor, X),
            0x56 => self.instruction_absolute_indexed_read(Self::alg_eor, Y),
            0x57 => self.instruction_indirect_indexed_read(Self::alg_eor, Y),
            0x58 => self.instruction_direct_immediate_modify(Self::alg_eor),
            0x59 => self.instruction_indirect_x_write_indirect_y(Self::alg_eor),
            0x5a => self.instruction_direct_compare_word(Self::alg_cpw),
            0x5b => self.instruction_direct_indexed_modify(Self::alg_lsr, X),
            0x5c => self.instruction_implied_modify(Self::alg_lsr, A),
            0x5d => self.instruction_transfer(A, X),
            0x5e => self.instruction_absolute_read(Self::alg_cmp, Y),
            0x5f => self.instruction_jump_absolute(),
            0x60 => self.instruction_flag_set(Flag::C, false),
            0x61 => self.instruction_call_table(6),
            0x62 => self.instruction_absolute_bit_set(3, true),
            0x63 => self.instruction_branch_bit(3, true),
            0x64 => self.instruction_direct_read(Self::alg_cmp, A),
            0x65 => self.instruction_absolute_read(Self::alg_cmp, A),
            0x66 => self.instruction_indirect_x_read(Self::alg_cmp),
            0x67 => self.instruction_indexed_indirect_read(Self::alg_cmp, X),
            0x68 => self.instruction_immediate_read(Self::alg_cmp, A),
            0x69 => self.instruction_direct_direct_compare(Self::alg_cmp),
            0x6a => self.instruction_absolute_bit_modify(3),
            0x6b => self.instruction_direct_modify(Self::alg_ror),
            0x6c => self.instruction_absolute_modify(Self::alg_ror),
            0x6d => self.instruction_push(self.regs().y),
            0x6e => self.instruction_branch_not_direct_decrement(),
            0x6f => self.instruction_return_subroutine(),
            0x70 => self.instruction_branch(p.v),
            0x71 => self.instruction_call_table(7),
            0x72 => self.instruction_absolute_bit_set(3, false),
            0x73 => self.instruction_branch_bit(3, false),
            0x74 => self.instruction_direct_indexed_read(Self::alg_cmp, A, X),
            0x75 => self.instruction_absolute_indexed_read(Self::alg_cmp, X),
            0x76 => self.instruction_absolute_indexed_read(Self::alg_cmp, Y),
            0x77 => self.instruction_indirect_indexed_read(Self::alg_cmp, Y),
            0x78 => self.instruction_direct_immediate_compare(Self::alg_cmp),
            0x79 => self.instruction_indirect_x_compare_indirect_y(Self::alg_cmp),
            0x7a => self.instruction_direct_read_word(Self::alg_adw),
            0x7b => self.instruction_direct_indexed_modify(Self::alg_ror, X),
            0x7c => self.instruction_implied_modify(Self::alg_ror, A),
            0x7d => self.instruction_transfer(X, A),
            0x7e => self.instruction_direct_read(Self::alg_cmp, Y),
            0x7f => self.instruction_return_interrupt(),
            0x80 => self.instruction_flag_set(Flag::C, true),
            0x81 => self.instruction_call_table(8),
            0x82 => self.instruction_absolute_bit_set(4, true),
            0x83 => self.instruction_branch_bit(4, true),
            0x84 => self.instruction_direct_read(Self::alg_adc, A),
            0x85 => self.instruction_absolute_read(Self::alg_adc, A),
            0x86 => self.instruction_indirect_x_read(Self::alg_adc),
            0x87 => self.instruction_indexed_indirect_read(Self::alg_adc, X),
            0x88 => self.instruction_immediate_read(Self::alg_adc, A),
            0x89 => self.instruction_direct_direct_modify(Self::alg_adc),
            0x8a => self.instruction_absolute_bit_modify(4),
            0x8b => self.instruction_direct_modify(Self::alg_dec),
            0x8c => self.instruction_absolute_modify(Self::alg_dec),
            0x8d => self.instruction_immediate_read(Self::alg_ld, Y),
            0x8e => self.instruction_pull_p(),
            0x8f => self.instruction_direct_immediate_write(),
            0x90 => self.instruction_branch(!p.c),
            0x91 => self.instruction_call_table(9),
            0x92 => self.instruction_absolute_bit_set(4, false),
            0x93 => self.instruction_branch_bit(4, false),
            0x94 => self.instruction_direct_indexed_read(Self::alg_adc, A, X),
            0x95 => self.instruction_absolute_indexed_read(Self::alg_adc, X),
            0x96 => self.instruction_absolute_indexed_read(Self::alg_adc, Y),
            0x97 => self.instruction_indirect_indexed_read(Self::alg_adc, Y),
            0x98 => self.instruction_direct_immediate_modify(Self::alg_adc),
            0x99 => self.instruction_indirect_x_write_indirect_y(Self::alg_adc),
            0x9a => self.instruction_direct_read_word(Self::alg_sbw),
            0x9b => self.instruction_direct_indexed_modify(Self::alg_dec, X),
            0x9c => self.instruction_implied_modify(Self::alg_dec, A),
            0x9d => self.instruction_transfer(S, X),
            0x9e => self.instruction_divide(),
            0x9f => self.instruction_exchange_nibble(),
            0xa0 => self.instruction_flag_set(Flag::I, true),
            0xa1 => self.instruction_call_table(10),
            0xa2 => self.instruction_absolute_bit_set(5, true),
            0xa3 => self.instruction_branch_bit(5, true),
            0xa4 => self.instruction_direct_read(Self::alg_sbc, A),
            0xa5 => self.instruction_absolute_read(Self::alg_sbc, A),
            0xa6 => self.instruction_indirect_x_read(Self::alg_sbc),
            0xa7 => self.instruction_indexed_indirect_read(Self::alg_sbc, X),
            0xa8 => self.instruction_immediate_read(Self::alg_sbc, A),
            0xa9 => self.instruction_direct_direct_modify(Self::alg_sbc),
            0xaa => self.instruction_absolute_bit_modify(5),
            0xab => self.instruction_direct_modify(Self::alg_inc),
            0xac => self.instruction_absolute_modify(Self::alg_inc),
            0xad => self.instruction_immediate_read(Self::alg_cmp, Y),
            0xae => self.instruction_pull(A),
            0xaf => self.instruction_indirect_x_increment_write(A),
            0xb0 => self.instruction_branch(p.c),
            0xb1 => self.instruction_call_table(11),
            0xb2 => self.instruction_absolute_bit_set(5, false),
            0xb3 => self.instruction_branch_bit(5, false),
            0xb4 => self.instruction_direct_indexed_read(Self::alg_sbc, A, X),
            0xb5 => self.instruction_absolute_indexed_read(Self::alg_sbc, X),
            0xb6 => self.instruction_absolute_indexed_read(Self::alg_sbc, Y),
            0xb7 => self.instruction_indirect_indexed_read(Self::alg_sbc, Y),
            0xb8 => self.instruction_direct_immediate_modify(Self::alg_sbc),
            0xb9 => self.instruction_indirect_x_write_indirect_y(Self::alg_sbc),
            0xba => self.instruction_direct_read_word(Self::alg_ldw),
            0xbb => self.instruction_direct_indexed_modify(Self::alg_inc, X),
            0xbc => self.instruction_implied_modify(Self::alg_inc, A),
            0xbd => self.instruction_transfer(X, S),
            0xbe => self.instruction_decimal_adjust_sub(),
            0xbf => self.instruction_indirect_x_increment_read(A),
            0xc0 => self.instruction_flag_set(Flag::I, false),
            0xc1 => self.instruction_call_table(12),
            0xc2 => self.instruction_absolute_bit_set(6, true),
            0xc3 => self.instruction_branch_bit(6, true),
            0xc4 => self.instruction_direct_write(A),
            0xc5 => self.instruction_absolute_write(A),
            0xc6 => self.instruction_indirect_x_write(A),
            0xc7 => self.instruction_indexed_indirect_write(A, X),
            0xc8 => self.instruction_immediate_read(Self::alg_cmp, X),
            0xc9 => self.instruction_absolute_write(X),
            0xca => self.instruction_absolute_bit_modify(6),
            0xcb => self.instruction_direct_write(Y),
            0xcc => self.instruction_absolute_write(Y),
            0xcd => self.instruction_immediate_read(Self::alg_ld, X),
            0xce => self.instruction_pull(X),
            0xcf => self.instruction_multiply(),
            0xd0 => self.instruction_branch(!p.z),
            0xd1 => self.instruction_call_table(13),
            0xd2 => self.instruction_absolute_bit_set(6, false),
            0xd3 => self.instruction_branch_bit(6, false),
            0xd4 => self.instruction_direct_indexed_write(A, X),
            0xd5 => self.instruction_absolute_indexed_write(X),
            0xd6 => self.instruction_absolute_indexed_write(Y),
            0xd7 => self.instruction_indirect_indexed_write(A, Y),
            0xd8 => self.instruction_direct_write(X),
            0xd9 => self.instruction_direct_indexed_write(X, Y),
            0xda => self.instruction_direct_write_word(),
            0xdb => self.instruction_direct_indexed_write(Y, X),
            0xdc => self.instruction_implied_modify(Self::alg_dec, Y),
            0xdd => self.instruction_transfer(Y, A),
            0xde => self.instruction_branch_not_direct_indexed(X),
            0xdf => self.instruction_decimal_adjust_add(),
            0xe0 => self.instruction_overflow_clear(),
            0xe1 => self.instruction_call_table(14),
            0xe2 => self.instruction_absolute_bit_set(7, true),
            0xe3 => self.instruction_branch_bit(7, true),
            0xe4 => self.instruction_direct_read(Self::alg_ld, A),
            0xe5 => self.instruction_absolute_read(Self::alg_ld, A),
            0xe6 => self.instruction_indirect_x_read(Self::alg_ld),
            0xe7 => self.instruction_indexed_indirect_read(Self::alg_ld, X),
            0xe8 => self.instruction_immediate_read(Self::alg_ld, A),
            0xe9 => self.instruction_absolute_read(Self::alg_ld, X),
            0xea => self.instruction_absolute_bit_modify(7),
            0xeb => self.instruction_direct_read(Self::alg_ld, Y),
            0xec => self.instruction_absolute_read(Self::alg_ld, Y),
            0xed => self.instruction_complement_carry(),
            0xee => self.instruction_pull(Y),
            0xef => self.instruction_wait_step(),
            0xf0 => self.instruction_branch(p.z),
            0xf1 => self.instruction_call_table(15),
            0xf2 => self.instruction_absolute_bit_set(7, false),
            0xf3 => self.instruction_branch_bit(7, false),
            0xf4 => self.instruction_direct_indexed_read(Self::alg_ld, A, X),
            0xf5 => self.instruction_absolute_indexed_read(Self::alg_ld, X),
            0xf6 => self.instruction_absolute_indexed_read(Self::alg_ld, Y),
            0xf7 => self.instruction_indirect_indexed_read(Self::alg_ld, Y),
            0xf8 => self.instruction_direct_read(Self::alg_ld, X),
            0xf9 => self.instruction_direct_indexed_read(Self::alg_ld, X, Y),
            0xfa => self.instruction_direct_direct_write(),
            0xfb => self.instruction_direct_indexed_read(Self::alg_ld, Y, X),
            0xfc => self.instruction_implied_modify(Self::alg_inc, Y),
            0xfd => self.instruction_transfer(A, Y),
            0xfe => self.instruction_branch_not_y_decrement(),
            0xff => self.instruction_stop_step(),
        }
    }
}
