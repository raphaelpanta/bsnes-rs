//! Port of bsnes `algorithms.cpp`. All ALU operations only touch registers, so they take
//! `&mut Registers` and are passed to the instruction helpers as zero-sized function items
//! (fully inlined, unlike the C++ member function pointers).

use crate::{set_l, Registers};

#[inline(always)]
pub fn alu_adc8(r: &mut Registers, data: u8) -> u8 {
    let a = (r.a & 0xff) as i32;
    let data = data as i32;
    let mut result: i32;

    if !r.p.d {
        result = a + data + r.p.c as i32;
    } else {
        result = (a & 0x0f) + (data & 0x0f) + (r.p.c as i32);
        if result > 0x09 {
            result += 0x06;
        }
        r.p.c = result > 0x0f;
        result = (a & 0xf0) + (data & 0xf0) + ((r.p.c as i32) << 4) + (result & 0x0f);
    }

    r.p.v = (!(a ^ data) & (a ^ result) & 0x80) != 0;
    if r.p.d && result > 0x9f {
        result += 0x60;
    }
    r.p.c = result > 0xff;
    r.p.z = result as u8 == 0;
    r.p.n = result & 0x80 != 0;

    set_l(&mut r.a, result as u8);
    result as u8
}

#[inline(always)]
pub fn alu_adc16(r: &mut Registers, data: u16) -> u16 {
    let a = r.a as i32;
    let data = data as i32;
    let mut result: i32;

    if !r.p.d {
        result = a + data + r.p.c as i32;
    } else {
        result = (a & 0x000f) + (data & 0x000f) + (r.p.c as i32);
        if result > 0x0009 {
            result += 0x0006;
        }
        r.p.c = result > 0x000f;
        result = (a & 0x00f0) + (data & 0x00f0) + ((r.p.c as i32) << 4) + (result & 0x000f);
        if result > 0x009f {
            result += 0x0060;
        }
        r.p.c = result > 0x00ff;
        result = (a & 0x0f00) + (data & 0x0f00) + ((r.p.c as i32) << 8) + (result & 0x00ff);
        if result > 0x09ff {
            result += 0x0600;
        }
        r.p.c = result > 0x0fff;
        result = (a & 0xf000) + (data & 0xf000) + ((r.p.c as i32) << 12) + (result & 0x0fff);
    }

    r.p.v = (!(a ^ data) & (a ^ result) & 0x8000) != 0;
    if r.p.d && result > 0x9fff {
        result += 0x6000;
    }
    r.p.c = result > 0xffff;
    r.p.z = result as u16 == 0;
    r.p.n = result & 0x8000 != 0;

    r.a = result as u16;
    result as u16
}

#[inline(always)]
pub fn alu_and8(r: &mut Registers, data: u8) -> u8 {
    let v = r.a as u8 & data;
    set_l(&mut r.a, v);
    r.p.z = v == 0;
    r.p.n = v & 0x80 != 0;
    v
}

#[inline(always)]
pub fn alu_and16(r: &mut Registers, data: u16) -> u16 {
    r.a &= data;
    r.p.z = r.a == 0;
    r.p.n = r.a & 0x8000 != 0;
    r.a
}

#[inline(always)]
pub fn alu_asl8(r: &mut Registers, mut data: u8) -> u8 {
    r.p.c = data & 0x80 != 0;
    data <<= 1;
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_asl16(r: &mut Registers, mut data: u16) -> u16 {
    r.p.c = data & 0x8000 != 0;
    data <<= 1;
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_bit8(r: &mut Registers, data: u8) -> u8 {
    r.p.z = (data & r.a as u8) == 0;
    r.p.v = data & 0x40 != 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_bit16(r: &mut Registers, data: u16) -> u16 {
    r.p.z = (data & r.a) == 0;
    r.p.v = data & 0x4000 != 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
fn compare8(r: &mut Registers, reg: u8, data: u8) -> u8 {
    let result = reg as i32 - data as i32;
    r.p.c = result >= 0;
    r.p.z = result as u8 == 0;
    r.p.n = result & 0x80 != 0;
    result as u8
}

#[inline(always)]
fn compare16(r: &mut Registers, reg: u16, data: u16) -> u16 {
    let result = reg as i32 - data as i32;
    r.p.c = result >= 0;
    r.p.z = result as u16 == 0;
    r.p.n = result & 0x8000 != 0;
    result as u16
}

#[inline(always)]
pub fn alu_cmp8(r: &mut Registers, data: u8) -> u8 {
    let reg = r.a as u8;
    compare8(r, reg, data)
}

#[inline(always)]
pub fn alu_cmp16(r: &mut Registers, data: u16) -> u16 {
    let reg = r.a;
    compare16(r, reg, data)
}

#[inline(always)]
pub fn alu_cpx8(r: &mut Registers, data: u8) -> u8 {
    let reg = r.x as u8;
    compare8(r, reg, data)
}

#[inline(always)]
pub fn alu_cpx16(r: &mut Registers, data: u16) -> u16 {
    let reg = r.x;
    compare16(r, reg, data)
}

#[inline(always)]
pub fn alu_cpy8(r: &mut Registers, data: u8) -> u8 {
    let reg = r.y as u8;
    compare8(r, reg, data)
}

#[inline(always)]
pub fn alu_cpy16(r: &mut Registers, data: u16) -> u16 {
    let reg = r.y;
    compare16(r, reg, data)
}

#[inline(always)]
pub fn alu_dec8(r: &mut Registers, data: u8) -> u8 {
    let data = data.wrapping_sub(1);
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_dec16(r: &mut Registers, data: u16) -> u16 {
    let data = data.wrapping_sub(1);
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_eor8(r: &mut Registers, data: u8) -> u8 {
    let v = r.a as u8 ^ data;
    set_l(&mut r.a, v);
    r.p.z = v == 0;
    r.p.n = v & 0x80 != 0;
    v
}

#[inline(always)]
pub fn alu_eor16(r: &mut Registers, data: u16) -> u16 {
    r.a ^= data;
    r.p.z = r.a == 0;
    r.p.n = r.a & 0x8000 != 0;
    r.a
}

#[inline(always)]
pub fn alu_inc8(r: &mut Registers, data: u8) -> u8 {
    let data = data.wrapping_add(1);
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_inc16(r: &mut Registers, data: u16) -> u16 {
    let data = data.wrapping_add(1);
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_lda8(r: &mut Registers, data: u8) -> u8 {
    set_l(&mut r.a, data);
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_lda16(r: &mut Registers, data: u16) -> u16 {
    r.a = data;
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_ldx8(r: &mut Registers, data: u8) -> u8 {
    set_l(&mut r.x, data);
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_ldx16(r: &mut Registers, data: u16) -> u16 {
    r.x = data;
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_ldy8(r: &mut Registers, data: u8) -> u8 {
    set_l(&mut r.y, data);
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_ldy16(r: &mut Registers, data: u16) -> u16 {
    r.y = data;
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_lsr8(r: &mut Registers, mut data: u8) -> u8 {
    r.p.c = data & 1 != 0;
    data >>= 1;
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_lsr16(r: &mut Registers, mut data: u16) -> u16 {
    r.p.c = data & 1 != 0;
    data >>= 1;
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_ora8(r: &mut Registers, data: u8) -> u8 {
    let v = r.a as u8 | data;
    set_l(&mut r.a, v);
    r.p.z = v == 0;
    r.p.n = v & 0x80 != 0;
    v
}

#[inline(always)]
pub fn alu_ora16(r: &mut Registers, data: u16) -> u16 {
    r.a |= data;
    r.p.z = r.a == 0;
    r.p.n = r.a & 0x8000 != 0;
    r.a
}

#[inline(always)]
pub fn alu_rol8(r: &mut Registers, data: u8) -> u8 {
    let carry = r.p.c as u8;
    r.p.c = data & 0x80 != 0;
    let data = data << 1 | carry;
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_rol16(r: &mut Registers, data: u16) -> u16 {
    let carry = r.p.c as u16;
    r.p.c = data & 0x8000 != 0;
    let data = data << 1 | carry;
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_ror8(r: &mut Registers, data: u8) -> u8 {
    let carry = r.p.c as u8;
    r.p.c = data & 1 != 0;
    let data = carry << 7 | data >> 1;
    r.p.z = data == 0;
    r.p.n = data & 0x80 != 0;
    data
}

#[inline(always)]
pub fn alu_ror16(r: &mut Registers, data: u16) -> u16 {
    let carry = r.p.c as u16;
    r.p.c = data & 1 != 0;
    let data = carry << 15 | data >> 1;
    r.p.z = data == 0;
    r.p.n = data & 0x8000 != 0;
    data
}

#[inline(always)]
pub fn alu_sbc8(r: &mut Registers, data: u8) -> u8 {
    let a = (r.a & 0xff) as i32;
    let data = (!data) as i32;
    let mut result: i32;

    if !r.p.d {
        result = a + data + r.p.c as i32;
    } else {
        result = (a & 0x0f) + (data & 0x0f) + (r.p.c as i32);
        if result <= 0x0f {
            result -= 0x06;
        }
        r.p.c = result > 0x0f;
        result = (a & 0xf0) + (data & 0xf0) + ((r.p.c as i32) << 4) + (result & 0x0f);
    }

    r.p.v = (!(a ^ data) & (a ^ result) & 0x80) != 0;
    if r.p.d && result <= 0xff {
        result -= 0x60;
    }
    r.p.c = result > 0xff;
    r.p.z = result as u8 == 0;
    r.p.n = result & 0x80 != 0;

    set_l(&mut r.a, result as u8);
    result as u8
}

#[inline(always)]
pub fn alu_sbc16(r: &mut Registers, data: u16) -> u16 {
    let a = r.a as i32;
    let data = (!data) as i32;
    let mut result: i32;

    if !r.p.d {
        result = a + data + r.p.c as i32;
    } else {
        result = (a & 0x000f) + (data & 0x000f) + (r.p.c as i32);
        if result <= 0x000f {
            result -= 0x0006;
        }
        r.p.c = result > 0x000f;
        result = (a & 0x00f0) + (data & 0x00f0) + ((r.p.c as i32) << 4) + (result & 0x000f);
        if result <= 0x00ff {
            result -= 0x0060;
        }
        r.p.c = result > 0x00ff;
        result = (a & 0x0f00) + (data & 0x0f00) + ((r.p.c as i32) << 8) + (result & 0x00ff);
        if result <= 0x0fff {
            result -= 0x0600;
        }
        r.p.c = result > 0x0fff;
        result = (a & 0xf000) + (data & 0xf000) + ((r.p.c as i32) << 12) + (result & 0x0fff);
    }

    r.p.v = (!(a ^ data) & (a ^ result) & 0x8000) != 0;
    if r.p.d && result <= 0xffff {
        result -= 0x6000;
    }
    r.p.c = result > 0xffff;
    r.p.z = result as u16 == 0;
    r.p.n = result & 0x8000 != 0;

    r.a = result as u16;
    result as u16
}

#[inline(always)]
pub fn alu_trb8(r: &mut Registers, data: u8) -> u8 {
    let a = r.a as u8;
    r.p.z = (data & a) == 0;
    data & !a
}

#[inline(always)]
pub fn alu_trb16(r: &mut Registers, data: u16) -> u16 {
    r.p.z = (data & r.a) == 0;
    data & !r.a
}

#[inline(always)]
pub fn alu_tsb8(r: &mut Registers, data: u8) -> u8 {
    let a = r.a as u8;
    r.p.z = (data & a) == 0;
    data | a
}

#[inline(always)]
pub fn alu_tsb16(r: &mut Registers, data: u16) -> u16 {
    r.p.z = (data & r.a) == 0;
    data | r.a
}
