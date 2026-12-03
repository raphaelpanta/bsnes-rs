//! Cx4 high-level emulation — port of bsnes `sfc/coprocessor/cx4/*`
//! (used when `configuration.hacks.coprocessor.preferHLE` is set).
//!
//! C++ integer semantics (int16 truncation, uint16 address wrap, signed
//! wrapping) are reproduced explicitly. `(int16)double` is emulated as
//! `(x as i32) as i16` (what clang/AArch64 emits: saturating fcvtzs + sxth).
//!
//! Deviation: raw `ram[]` indexing in C++ that can run past the 0xc00-byte
//! array (into the adjacent `reg[]` array, or beyond) is modelled with a
//! contiguous ram+reg view (0x000-0xbff = ram, 0xc00-0xcff = reg); accesses
//! beyond that are ignored (reads return 0). `bus.read` addresses are masked
//! to 24 bits.

use crate::tables::{COS_TABLE_I16, IMMEDIATE_DATA, SIN_TABLE, SIN_TABLE_I16, WAVE_DATA};

const PI: f64 = std::f64::consts::PI;

/// Host services for the Cx4 HLE. Must never call back into the chip.
pub trait Cx4Host {
    /// `bus.read(addr)` (24-bit S-CPU bus read without side effects on CPU state).
    fn bus_read(&mut self, addr: u32) -> u8;
    /// `cpu.r.mdr` (open bus value returned for unmapped Cx4 addresses).
    fn cpu_mdr(&self) -> u8;
}

#[derive(savestate::Serializable, Clone)]
pub struct Cx4 {
    pub ram: [u8; 0x0c00],
    pub reg: [u8; 0x0100],
    pub r0: u32,
    pub r1: u32,
    pub r2: u32,
    pub r3: u32,
    pub r4: u32,
    pub r5: u32,
    pub r6: u32,
    pub r7: u32,
    pub r8: u32,
    pub r9: u32,
    pub r10: u32,
    pub r11: u32,
    pub r12: u32,
    pub r13: u32,
    pub r14: u32,
    pub r15: u32,

    pub c4wf_x_val: i16,
    pub c4wf_y_val: i16,
    pub c4wf_z_val: i16,
    pub c4wf_x2_val: i16,
    pub c4wf_y2_val: i16,
    pub c4wf_dist: i16,
    pub c4wf_scale: i16,
    pub c41f_x_val: i16,
    pub c41f_y_val: i16,
    pub c41f_angle_res: i16,
    pub c41f_dist: i16,
    pub c41f_dist_val: i16,
}

impl Default for Cx4 {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn f2i16(x: f64) -> i16 {
    (x as i32) as i16
}

#[inline]
fn tan(a: usize) -> i32 {
    //#define Tan(a) (CosTable[a] ? ((((int32)SinTable[a]) << 16) / CosTable[a]) : 0x80000000)
    let c = COS_TABLE_I16[a] as i32;
    if c != 0 {
        ((SIN_TABLE_I16[a] as i32) << 16).wrapping_div(c)
    } else {
        0x8000_0000u32 as i32
    }
}

impl Cx4 {
    pub fn new() -> Self {
        Cx4 {
            ram: [0; 0x0c00],
            reg: [0; 0x0100],
            r0: 0,
            r1: 0,
            r2: 0,
            r3: 0,
            r4: 0,
            r5: 0,
            r6: 0,
            r7: 0,
            r8: 0,
            r9: 0,
            r10: 0,
            r11: 0,
            r12: 0,
            r13: 0,
            r14: 0,
            r15: 0,
            c4wf_x_val: 0,
            c4wf_y_val: 0,
            c4wf_z_val: 0,
            c4wf_x2_val: 0,
            c4wf_y2_val: 0,
            c4wf_dist: 0,
            c4wf_scale: 0,
            c41f_x_val: 0,
            c41f_y_val: 0,
            c41f_angle_res: 0,
            c41f_dist: 0,
            c41f_dist_val: 0,
        }
    }

    pub fn power(&mut self) {
        self.ram = [0; 0x0c00];
        self.reg = [0; 0x0100];
    }

    // raw contiguous ram/reg access (see module docs)
    #[inline]
    fn mget(&self, i: i64) -> u8 {
        if (0..0xc00).contains(&i) {
            self.ram[i as usize]
        } else if (0xc00..0xd00).contains(&i) {
            self.reg[(i - 0xc00) as usize]
        } else {
            0
        }
    }

    #[inline]
    fn mset(&mut self, i: i64, v: u8) {
        if (0..0xc00).contains(&i) {
            self.ram[i as usize] = v;
        } else if (0xc00..0xd00).contains(&i) {
            self.reg[(i - 0xc00) as usize] = v;
        }
    }

    #[inline]
    fn bus<H: Cx4Host>(h: &mut H, addr: i64) -> u8 {
        h.bus_read(addr as u32 & 0xff_ffff)
    }

    // ------------------------------------------------------------------ cx4.cpp

    pub fn ldr(&self, r: u8) -> u32 {
        let addr = 0x0080 + r as usize * 3;
        self.reg[addr] as u32 | (self.reg[addr + 1] as u32) << 8 | (self.reg[addr + 2] as u32) << 16
    }

    pub fn str(&mut self, r: u8, data: u32) {
        let addr = 0x0080 + r as usize * 3;
        self.reg[addr] = data as u8;
        self.reg[addr + 1] = (data >> 8) as u8;
        self.reg[addr + 2] = (data >> 16) as u8;
    }

    /// Returns `(rl, rh)`.
    pub fn mul(x: u32, y: u32) -> (u32, u32) {
        let mut rx = (x & 0xffffff) as i64;
        let mut ry = (y & 0xffffff) as i64;
        if rx & 0x800000 != 0 {
            rx |= !0x7fffff;
        }
        if ry & 0x800000 != 0 {
            ry |= !0x7fffff;
        }
        rx = rx.wrapping_mul(ry);
        ((rx & 0xffffff) as u32, ((rx >> 24) & 0xffffff) as u32)
    }

    pub fn sin(&mut self, rx: u32) -> u32 {
        self.r0 = rx & 0x1ff;
        if self.r0 & 0x100 != 0 {
            self.r0 ^= 0x1ff;
        }
        if self.r0 & 0x080 != 0 {
            self.r0 ^= 0x0ff;
        }
        if rx & 0x100 != 0 {
            SIN_TABLE[self.r0 as usize + 0x80]
        } else {
            SIN_TABLE[self.r0 as usize]
        }
    }

    pub fn cos(&mut self, rx: u32) -> u32 {
        self.sin(rx.wrapping_add(0x080))
    }

    fn immediate_reg(&mut self, start: u32) {
        self.r0 = self.ldr(0);
        for i in start..48 {
            if (self.r0 & 0x0fff) < 0x0c00 {
                self.ram[(self.r0 & 0x0fff) as usize] = IMMEDIATE_DATA[i as usize];
            }
            self.r0 = self.r0.wrapping_add(1);
        }
        self.str(0, self.r0);
    }

    fn transfer_data<H: Cx4Host>(&mut self, h: &mut H) {
        let mut src = self.reg[0x40] as u32 | (self.reg[0x41] as u32) << 8 | (self.reg[0x42] as u32) << 16;
        let count = self.reg[0x43] as u16 | (self.reg[0x44] as u16) << 8;
        let mut dest = self.reg[0x45] as u16 | (self.reg[0x46] as u16) << 8;
        for _ in 0..count {
            let d = h.bus_read(src & 0xff_ffff);
            src = src.wrapping_add(1);
            self.write(h, dest as u32, d);
            dest = dest.wrapping_add(1);
        }
    }

    pub fn write<H: Cx4Host>(&mut self, h: &mut H, addr: u32, data: u8) {
        let addr = addr & 0x1fff;

        if addr < 0x0c00 {
            //ram
            self.ram[addr as usize] = data;
            return;
        }

        if addr < 0x1f00 {
            //unmapped
            return;
        }

        //command register
        self.reg[(addr & 0xff) as usize] = data;

        if addr == 0x1f47 {
            //memory transfer
            self.transfer_data(h);
            return;
        }

        if addr == 0x1f4f {
            //c4 command
            if self.reg[0x4d] == 0x0e && data & 0xc3 == 0 {
                //c4 test command
                self.reg[0x80] = data >> 2;
                return;
            }

            match data {
                0x00 => self.op00(h),
                0x01 => self.op01(h),
                0x05 => self.op05(h),
                0x0d => self.op0d(h),
                0x10 => self.op10(),
                0x13 => self.op13(),
                0x15 => self.op15(h),
                0x1f => self.op1f(h),
                0x22 => self.op22(h),
                0x25 => self.op25(),
                0x2d => self.op2d(h),
                0x40 => self.op40(),
                0x54 => self.op54(),
                0x5c => self.op5c(),
                0x5e => self.immediate_reg(0),
                0x60 => self.immediate_reg(3),
                0x62 => self.immediate_reg(6),
                0x64 => self.immediate_reg(9),
                0x66 => self.immediate_reg(12),
                0x68 => self.immediate_reg(15),
                0x6a => self.immediate_reg(18),
                0x6c => self.immediate_reg(21),
                0x6e => self.immediate_reg(24),
                0x70 => self.immediate_reg(27),
                0x72 => self.immediate_reg(30),
                0x74 => self.immediate_reg(33),
                0x76 => self.immediate_reg(36),
                0x78 => self.immediate_reg(39),
                0x7a => self.immediate_reg(42),
                0x7c => self.immediate_reg(45),
                0x89 => self.op89(),
                _ => {}
            }
        }
    }

    pub fn writeb<H: Cx4Host>(&mut self, h: &mut H, addr: u16, data: u8) {
        self.write(h, addr as u32, data);
    }

    pub fn writew<H: Cx4Host>(&mut self, h: &mut H, addr: u16, data: u16) {
        self.write(h, addr as u32, data as u8);
        self.write(h, addr as u32 + 1, (data >> 8) as u8);
    }

    pub fn writel<H: Cx4Host>(&mut self, h: &mut H, addr: u16, data: u32) {
        self.write(h, addr as u32, data as u8);
        self.write(h, addr as u32 + 1, (data >> 8) as u8);
        self.write(h, addr as u32 + 2, (data >> 16) as u8);
    }

    pub fn read<H: Cx4Host>(&mut self, h: &mut H, addr: u32, _data: u8) -> u8 {
        self.rd(h, addr)
    }

    #[inline]
    fn rd<H: Cx4Host>(&self, h: &H, addr: u32) -> u8 {
        let addr = addr & 0x1fff;
        if addr < 0x0c00 {
            return self.ram[addr as usize];
        }
        if addr >= 0x1f00 {
            return self.reg[(addr & 0xff) as usize];
        }
        h.cpu_mdr()
    }

    pub fn readb<H: Cx4Host>(&self, h: &H, addr: u16) -> u8 {
        self.rd(h, addr as u32)
    }

    pub fn readw<H: Cx4Host>(&self, h: &H, addr: u16) -> u16 {
        self.rd(h, addr as u32) as u16 | (self.rd(h, addr as u32 + 1) as u16) << 8
    }

    pub fn readl<H: Cx4Host>(&self, h: &H, addr: u16) -> u32 {
        self.rd(h, addr as u32) as u32
            | ((self.rd(h, addr as u32 + 1) as u32) << 8) + ((self.rd(h, addr as u32 + 2) as u32) << 16)
    }

    // ------------------------------------------------------------ functions.cpp

    fn c4_transf_wire_frame(&mut self) {
        let mut c4x = self.c4wf_x_val as f64;
        let mut c4y = self.c4wf_y_val as f64;
        let mut c4z = self.c4wf_z_val as f64 - 0x95 as f64;

        //Rotate X
        let mut tanval = -(self.c4wf_x2_val as f64) * PI * 2.0 / 128.0;
        let c4y2 = c4y * tanval.cos() - c4z * tanval.sin();
        let c4z2 = c4y * tanval.sin() + c4z * tanval.cos();

        //Rotate Y
        tanval = -(self.c4wf_y2_val as f64) * PI * 2.0 / 128.0;
        let c4x2 = c4x * tanval.cos() + c4z2 * tanval.sin();
        c4z = c4x * -tanval.sin() + c4z2 * tanval.cos();

        //Rotate Z
        tanval = -(self.c4wf_dist as f64) * PI * 2.0 / 128.0;
        c4x = c4x2 * tanval.cos() - c4y2 * tanval.sin();
        c4y = c4x2 * tanval.sin() + c4y2 * tanval.cos();

        //Scale
        let scale = self.c4wf_scale as f64;
        self.c4wf_x_val = f2i16(c4x * scale / (0x90 as f64 * (c4z + 0x95 as f64)) * 0x95 as f64);
        self.c4wf_y_val = f2i16(c4y * scale / (0x90 as f64 * (c4z + 0x95 as f64)) * 0x95 as f64);
    }

    fn c4_calc_wire_frame(&mut self) {
        self.c4wf_x_val = (self.c4wf_x2_val as i32 - self.c4wf_x_val as i32) as i16;
        self.c4wf_y_val = (self.c4wf_y2_val as i32 - self.c4wf_y_val as i32) as i16;

        let ax = (self.c4wf_x_val as i32).abs();
        let ay = (self.c4wf_y_val as i32).abs();
        if ax > ay {
            self.c4wf_dist = (ax + 1) as i16;
            self.c4wf_y_val = ((256 * self.c4wf_y_val as i64) / ax as i64) as i16;
            self.c4wf_x_val = if self.c4wf_x_val < 0 { -256 } else { 256 };
        } else if self.c4wf_y_val != 0 {
            self.c4wf_dist = (ay + 1) as i16;
            self.c4wf_x_val = ((256 * self.c4wf_x_val as i64) / ay as i64) as i16;
            self.c4wf_y_val = if self.c4wf_y_val < 0 { -256 } else { 256 };
        } else {
            self.c4wf_dist = 0;
        }
    }

    fn c4_transf_wire_frame2(&mut self) {
        let mut c4x = self.c4wf_x_val as f64;
        let mut c4y = self.c4wf_y_val as f64;
        let mut c4z = self.c4wf_z_val as f64;

        //Rotate X
        let mut tanval = -(self.c4wf_x2_val as f64) * PI * 2.0 / 128.0;
        let c4y2 = c4y * tanval.cos() - c4z * tanval.sin();
        let c4z2 = c4y * tanval.sin() + c4z * tanval.cos();

        //Rotate Y
        tanval = -(self.c4wf_y2_val as f64) * PI * 2.0 / 128.0;
        let c4x2 = c4x * tanval.cos() + c4z2 * tanval.sin();
        c4z = c4x * -tanval.sin() + c4z2 * tanval.cos();
        let _ = c4z;

        //Rotate Z
        tanval = -(self.c4wf_dist as f64) * PI * 2.0 / 128.0;
        c4x = c4x2 * tanval.cos() - c4y2 * tanval.sin();
        c4y = c4x2 * tanval.sin() + c4y2 * tanval.cos();

        //Scale
        self.c4wf_x_val = f2i16(c4x * self.c4wf_scale as f64 / 0x100 as f64);
        self.c4wf_y_val = f2i16(c4y * self.c4wf_scale as f64 / 0x100 as f64);
    }

    fn c4_draw_wire_frame<H: Cx4Host>(&mut self, h: &mut H) {
        let mut line = self.readl(h, 0x1f80);
        let mut i = self.ram[0x0295] as i32;
        while i > 0 {
            let l = line as i64;
            let point1: u32;
            if Self::bus(h, l) == 0xff && Self::bus(h, l + 1) == 0xff {
                let mut tmp = line.wrapping_sub(5) as i32;
                while Self::bus(h, tmp as i64 + 2) == 0xff
                    && Self::bus(h, tmp as i64 + 3) == 0xff
                    && tmp.wrapping_add(2) >= 0
                {
                    tmp = tmp.wrapping_sub(5);
                }
                point1 = (self.rd(h, 0x1f82) as u32) << 16
                    | (Self::bus(h, tmp as i64 + 2) as u32) << 8
                    | Self::bus(h, tmp as i64 + 3) as u32;
            } else {
                point1 = (self.rd(h, 0x1f82) as u32) << 16 | (Self::bus(h, l) as u32) << 8 | Self::bus(h, l + 1) as u32;
            }
            let point2 =
                (self.rd(h, 0x1f82) as u32) << 16 | (Self::bus(h, l + 2) as u32) << 8 | Self::bus(h, l + 3) as u32;

            let p1 = point1 as i64;
            let p2 = point2 as i64;
            let w = |h: &mut H, a: i64| ((Self::bus(h, a) as u16) << 8 | Self::bus(h, a + 1) as u16) as i16;
            let x1 = w(h, p1);
            let y1 = w(h, p1 + 2);
            let z1 = w(h, p1 + 4);
            let x2 = w(h, p2);
            let y2 = w(h, p2 + 2);
            let z2 = w(h, p2 + 4);
            let color = Self::bus(h, l + 4);
            self.c4_draw_line(h, x1 as i32, y1 as i32, z1, x2 as i32, y2 as i32, z2, color);

            i -= 1;
            line = line.wrapping_add(5);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn c4_draw_line<H: Cx4Host>(
        &mut self,
        h: &mut H,
        mut x1: i32,
        mut y1: i32,
        z1: i16,
        mut x2: i32,
        mut y2: i32,
        z2: i16,
        color: u8,
    ) {
        //Transform coordinates
        self.c4wf_x_val = x1 as i16;
        self.c4wf_y_val = y1 as i16;
        self.c4wf_z_val = z1;
        self.c4wf_scale = self.rd(h, 0x1f90) as i16;
        self.c4wf_x2_val = self.rd(h, 0x1f86) as i16;
        self.c4wf_y2_val = self.rd(h, 0x1f87) as i16;
        self.c4wf_dist = self.rd(h, 0x1f88) as i16;
        self.c4_transf_wire_frame2();
        x1 = (self.c4wf_x_val as i32 + 48) << 8;
        y1 = (self.c4wf_y_val as i32 + 48) << 8;

        self.c4wf_x_val = x2 as i16;
        self.c4wf_y_val = y2 as i16;
        self.c4wf_z_val = z2;
        self.c4_transf_wire_frame2();
        x2 = (self.c4wf_x_val as i32 + 48) << 8;
        y2 = (self.c4wf_y_val as i32 + 48) << 8;

        //Get line info
        self.c4wf_x_val = (x1 >> 8) as i16;
        self.c4wf_y_val = (y1 >> 8) as i16;
        self.c4wf_x2_val = (x2 >> 8) as i16;
        self.c4wf_y2_val = (y2 >> 8) as i16;
        self.c4_calc_wire_frame();
        x2 = self.c4wf_x_val as i32;
        y2 = self.c4wf_y_val as i32;

        //Render line
        let mut i: i32 = if self.c4wf_dist != 0 { self.c4wf_dist as i32 } else { 1 };
        while i > 0 {
            if x1 > 0xff && y1 > 0xff && x1 < 0x6000 && y1 < 0x6000 {
                let addr = ((((y1 >> 8) >> 3) << 8) - (((y1 >> 8) >> 3) << 6) + (((x1 >> 8) >> 3) << 4)
                    + ((y1 >> 8) & 7) * 2) as u16 as i64;
                let bit = (0x80u32 >> ((x1 >> 8) & 7)) as u8;
                let a0 = self.mget(addr + 0x300) & !bit;
                self.mset(addr + 0x300, a0);
                let a1 = self.mget(addr + 0x301) & !bit;
                self.mset(addr + 0x301, a1);
                if color & 1 != 0 {
                    let v = self.mget(addr + 0x300) | bit;
                    self.mset(addr + 0x300, v);
                }
                if color & 2 != 0 {
                    let v = self.mget(addr + 0x301) | bit;
                    self.mset(addr + 0x301, v);
                }
            }
            x1 = x1.wrapping_add(x2);
            y1 = y1.wrapping_add(y2);
            i -= 1;
        }
    }

    fn c4_do_scale_rotate<H: Cx4Host>(&mut self, h: &mut H, row_padding: i32) {
        let (a, b, c, d): (i16, i16, i16, i16);

        //Calculate matrix
        let mut x_scale = self.readw(h, 0x1f8f) as i32;
        let mut y_scale = self.readw(h, 0x1f92) as i32;

        if x_scale & 0x8000 != 0 {
            x_scale = 0x7fff;
        }
        if y_scale & 0x8000 != 0 {
            y_scale = 0x7fff;
        }

        let angle = self.readw(h, 0x1f80);
        if angle == 0 {
            //no rotation
            a = x_scale as i16;
            b = 0;
            c = 0;
            d = y_scale as i16;
        } else if angle == 128 {
            //90 degree rotation
            a = 0;
            b = (-y_scale) as i16;
            c = x_scale as i16;
            d = 0;
        } else if angle == 256 {
            //180 degree rotation
            a = (-x_scale) as i16;
            b = 0;
            c = 0;
            d = (-y_scale) as i16;
        } else if angle == 384 {
            //270 degree rotation
            a = 0;
            b = y_scale as i16;
            c = (-x_scale) as i16;
            d = 0;
        } else {
            let k = (angle & 0x1ff) as usize;
            let cs = COS_TABLE_I16[k] as i32;
            let sn = SIN_TABLE_I16[k] as i32;
            a = (cs.wrapping_mul(x_scale) >> 15) as i16;
            b = (-(sn.wrapping_mul(y_scale) >> 15)) as i16;
            c = (sn.wrapping_mul(x_scale) >> 15) as i16;
            d = (cs.wrapping_mul(y_scale) >> 15) as i16;
        }

        //Calculate Pixel Resolution
        let w = self.rd(h, 0x1f89) & !7;
        let hh = self.rd(h, 0x1f8c) & !7;

        //Clear the output RAM
        let n = ((w as i32 + row_padding / 4) * hh as i32 / 2) as i64;
        for i in 0..n.min(0xd00) {
            self.mset(i, 0);
        }

        let cx = self.readw(h, 0x1f83) as i16 as i32;
        let cy = self.readw(h, 0x1f86) as i16 as i32;

        let (a32, b32, c32, d32) = (a as i32, b as i32, c as i32, d as i32);
        let mut line_x = (cx << 12).wrapping_sub(cx.wrapping_mul(a32)).wrapping_sub(cx.wrapping_mul(b32));
        let mut line_y = (cy << 12).wrapping_sub(cy.wrapping_mul(c32)).wrapping_sub(cy.wrapping_mul(d32));

        //Start loop
        let mut outidx: i32 = 0;
        let mut bit: u8 = 0x80;
        let (w32, h32) = (w as u32, hh as u32);

        for _y in 0..hh as i32 {
            let mut x = line_x as u32;
            let mut y = line_y as u32;
            for _x in 0..w as i32 {
                let mut byte: u8;
                if (x >> 12) >= w32 || (y >> 12) >= h32 {
                    byte = 0;
                } else {
                    let addr = (y >> 12).wrapping_mul(w32).wrapping_add(x >> 12);
                    byte = self.rd(h, 0x600u32.wrapping_add(addr >> 1));
                    if addr & 1 != 0 {
                        byte >>= 4;
                    }
                }

                //De-bitplanify
                let o = outidx as i64;
                if byte & 1 != 0 {
                    let v = self.mget(o) | bit;
                    self.mset(o, v);
                }
                if byte & 2 != 0 {
                    let v = self.mget(o + 1) | bit;
                    self.mset(o + 1, v);
                }
                if byte & 4 != 0 {
                    let v = self.mget(o + 16) | bit;
                    self.mset(o + 16, v);
                }
                if byte & 8 != 0 {
                    let v = self.mget(o + 17) | bit;
                    self.mset(o + 17, v);
                }

                bit >>= 1;
                if bit == 0 {
                    bit = 0x80;
                    outidx += 32;
                }

                x = x.wrapping_add(a32 as u32); //Add 1 to output x => add an A and a C
                y = y.wrapping_add(c32 as u32);
            }
            outidx += 2 + row_padding;
            if outidx & 0x10 != 0 {
                outidx &= !0x10;
            } else {
                outidx -= w as i32 * 4 + row_padding;
            }
            line_x = line_x.wrapping_add(b32); //Add 1 to output y => add a B and a D
            line_y = line_y.wrapping_add(d32);
        }
    }

    // ------------------------------------------------------------------ oam.cpp

    //Build OAM
    fn op00_00<H: Cx4Host>(&mut self, h: &mut H) {
        let mut oamptr: u32 = (self.ram[0x626] as u32) << 2;
        let mut i: i32 = 0x1fd;
        while (i as u32) > oamptr && i >= 0 {
            //clear oam-to-be
            self.mset(i as i64, 0xe0);
            i -= 4;
        }

        let globalx = self.readw(h, 0x621);
        let globaly = self.readw(h, 0x623);
        let mut oamptr2: u32 = 0x200 + (self.ram[0x626] as u32 >> 2);

        if self.ram[0x620] == 0 {
            return;
        }

        let mut sprcount: u8 = 128u8.wrapping_sub(self.ram[0x626]);
        let mut offset: u8 = (self.ram[0x626] & 3) * 2;
        let mut srcptr: u32 = 0x220;

        let mut i = self.ram[0x620] as i32;
        while i > 0 && sprcount > 0 {
            let sprx = (self.readw(h, srcptr as u16) as i32 - globalx as i32) as i16;
            let spry = (self.readw(h, (srcptr + 2) as u16) as i32 - globaly as i32) as i16;
            let sprname = self.mget(srcptr as i64 + 5);
            let sprattr = self.mget(srcptr as i64 + 4) | self.mget(srcptr as i64 + 6);

            let mut spraddr = self.readl(h, (srcptr + 7) as u16) as i64;
            if Self::bus(h, spraddr) != 0 {
                let mut sprcnt = Self::bus(h, spraddr) as i32;
                spraddr += 1;
                while sprcnt > 0 && sprcount > 0 {
                    let mut x: i16 = Self::bus(h, spraddr + 1) as i8 as i16;
                    if sprattr & 0x40 != 0 {
                        let k = if Self::bus(h, spraddr) & 0x20 != 0 { 16 } else { 8 };
                        x = (-(x as i32) - k) as i16;
                    }
                    x = (x as i32 + sprx as i32) as i16;
                    if (-16..=272).contains(&(x as i32)) {
                        let mut y: i16 = Self::bus(h, spraddr + 2) as i8 as i16;
                        if sprattr & 0x80 != 0 {
                            let k = if Self::bus(h, spraddr) & 0x20 != 0 { 16 } else { 8 };
                            y = (-(y as i32) - k) as i16;
                        }
                        y = (y as i32 + spry as i32) as i16;
                        if (-16..=224).contains(&(y as i32)) {
                            let o = oamptr as i64;
                            self.mset(o, x as u8);
                            self.mset(o + 1, y as u8);
                            let v = sprname.wrapping_add(Self::bus(h, spraddr + 3));
                            self.mset(o + 2, v);
                            let v = sprattr ^ (Self::bus(h, spraddr) & 0xc0);
                            self.mset(o + 3, v);
                            let o2 = oamptr2 as i64;
                            let mut v = self.mget(o2) & !(3u32 << offset) as u8;
                            if x & 0x100 != 0 {
                                v |= (1u32 << offset) as u8;
                            }
                            if Self::bus(h, spraddr) & 0x20 != 0 {
                                v |= (2u32 << offset) as u8;
                            }
                            self.mset(o2, v);
                            oamptr += 4;
                            sprcount -= 1;
                            offset = (offset + 2) & 6;
                            if offset == 0 {
                                oamptr2 += 1;
                            }
                        }
                    }
                    sprcnt -= 1;
                    spraddr += 4;
                }
            } else if sprcount > 0 {
                let o = oamptr as i64;
                self.mset(o, sprx as u8);
                self.mset(o + 1, spry as u8);
                self.mset(o + 2, sprname);
                self.mset(o + 3, sprattr);
                let o2 = oamptr2 as i64;
                let mut v = self.mget(o2) & !(3u32 << offset) as u8;
                if sprx & 0x100 != 0 {
                    v |= (3u32 << offset) as u8;
                } else {
                    v |= (2u32 << offset) as u8;
                }
                self.mset(o2, v);
                oamptr += 4;
                sprcount -= 1;
                offset = (offset + 2) & 6;
                if offset == 0 {
                    oamptr2 += 1;
                }
            }

            i -= 1;
            srcptr += 16;
        }
    }

    //Scale and Rotate
    fn op00_03<H: Cx4Host>(&mut self, h: &mut H) {
        self.c4_do_scale_rotate(h, 0);
    }

    //Transform Lines
    fn op00_05<H: Cx4Host>(&mut self, h: &mut H) {
        self.c4wf_x2_val = self.rd(h, 0x1f83) as i16;
        self.c4wf_y2_val = self.rd(h, 0x1f86) as i16;
        self.c4wf_dist = self.rd(h, 0x1f89) as i16;
        self.c4wf_scale = self.rd(h, 0x1f8c) as i16;

        //Transform Vertices
        let mut ptr: u32 = 0;
        let mut i = self.readw(h, 0x1f80) as i32;
        while i > 0 {
            self.c4wf_x_val = self.readw(h, (ptr + 1) as u16) as i16;
            self.c4wf_y_val = self.readw(h, (ptr + 5) as u16) as i16;
            self.c4wf_z_val = self.readw(h, (ptr + 9) as u16) as i16;
            self.c4_transf_wire_frame();

            //Displace
            self.writew(h, (ptr + 1) as u16, (self.c4wf_x_val as i32 + 0x80) as u16);
            self.writew(h, (ptr + 5) as u16, (self.c4wf_y_val as i32 + 0x50) as u16);
            i -= 1;
            ptr = ptr.wrapping_add(0x10);
        }

        self.writew(h, 0x600, 23);
        self.writew(h, 0x602, 0x60);
        self.writew(h, 0x605, 0x40);
        self.writew(h, 0x600 + 8, 23);
        self.writew(h, 0x602 + 8, 0x60);
        self.writew(h, 0x605 + 8, 0x40);

        ptr = 0xb02;
        let mut ptr2: u32 = 0;

        let mut i = self.readw(h, 0xb00) as i32;
        while i > 0 {
            let p0 = (self.rd(h, ptr) as u32) << 4;
            let p1 = (self.rd(h, ptr + 1) as u32) << 4;
            self.c4wf_x_val = self.readw(h, (p0 + 1) as u16) as i16;
            self.c4wf_y_val = self.readw(h, (p0 + 5) as u16) as i16;
            self.c4wf_x2_val = self.readw(h, (p1 + 1) as u16) as i16;
            self.c4wf_y2_val = self.readw(h, (p1 + 5) as u16) as i16;
            self.c4_calc_wire_frame();
            let dist = if self.c4wf_dist != 0 { self.c4wf_dist } else { 1 };
            self.writew(h, (ptr2 + 0x600) as u16, dist as u16);
            self.writew(h, (ptr2 + 0x602) as u16, self.c4wf_x_val as u16);
            self.writew(h, (ptr2 + 0x605) as u16, self.c4wf_y_val as u16);
            i -= 1;
            ptr = ptr.wrapping_add(2);
            ptr2 = ptr2.wrapping_add(8);
        }
    }

    //Scale and Rotate
    fn op00_07<H: Cx4Host>(&mut self, h: &mut H) {
        self.c4_do_scale_rotate(h, 64);
    }

    //Draw Wireframe
    fn op00_08<H: Cx4Host>(&mut self, h: &mut H) {
        self.c4_draw_wire_frame(h);
    }

    //Disintegrate
    fn op00_0b<H: Cx4Host>(&mut self, h: &mut H) {
        let width = self.rd(h, 0x1f89);
        let height = self.rd(h, 0x1f8c);
        let cx = self.readw(h, 0x1f80) as i32;
        let cy = self.readw(h, 0x1f83) as i32;

        let scalex = self.readw(h, 0x1f86) as i16 as i32;
        let scaley = self.readw(h, 0x1f8f) as i16 as i32;
        let startx = (-cx).wrapping_mul(scalex).wrapping_add(cx << 8) as u32;
        let starty = (-cy).wrapping_mul(scaley).wrapping_add(cy << 8) as u32;
        let mut srcptr: i64 = 0x600;

        let n = (width as i32 * height as i32) >> 1;
        for i in 0..n {
            self.write(h, i as u32, 0);
        }

        let (w32, h32) = (width as u32, height as u32);
        let mut y = starty;
        for _i in 0..height as i32 {
            let mut x = startx;
            for j in 0..width as i32 {
                if (x >> 8) < w32 && (y >> 8) < h32 && (y >> 8).wrapping_mul(w32).wrapping_add(x >> 8) < 0x2000 {
                    let pixel: u8 = if j & 1 != 0 { self.mget(srcptr) >> 4 } else { self.mget(srcptr) };
                    let index = ((y >> 11).wrapping_mul(w32 * 4))
                        .wrapping_add((x >> 11).wrapping_mul(32))
                        .wrapping_add(((y >> 8) & 7) * 2) as i32 as i64;
                    let mask = (0x80u32 >> ((x >> 8) & 7)) as u8;

                    if pixel & 1 != 0 {
                        let v = self.mget(index) | mask;
                        self.mset(index, v);
                    }
                    if pixel & 2 != 0 {
                        let v = self.mget(index + 1) | mask;
                        self.mset(index + 1, v);
                    }
                    if pixel & 4 != 0 {
                        let v = self.mget(index + 16) | mask;
                        self.mset(index + 16, v);
                    }
                    if pixel & 8 != 0 {
                        let v = self.mget(index + 17) | mask;
                        self.mset(index + 17, v);
                    }
                }
                if j & 1 != 0 {
                    srcptr += 1;
                }
                x = x.wrapping_add(scalex as u32);
            }
            y = y.wrapping_add(scaley as u32);
        }
    }

    //Bitplane Wave
    fn op00_0c<H: Cx4Host>(&mut self, h: &mut H) {
        let mut destptr: u32 = 0;
        let mut waveptr: u32 = self.rd(h, 0x1f83) as u32;
        let mut mask1: u16 = 0xc0c0;
        let mut mask2: u16 = 0x3f3f;

        for _j in 0..0x10 {
            for base in [0xa00u32, 0xa10u32] {
                loop {
                    let mut height: i16 = (-(self.rd(h, waveptr + 0xb00) as i8 as i32) - 16) as i16;
                    for i in 0..40 {
                        let a = destptr.wrapping_add(WAVE_DATA[i] as u32) as u16;
                        let mut temp = self.readw(h, a) & mask2;
                        if height >= 0 {
                            if height < 8 {
                                temp |= mask1 & self.readw(h, (base as i32 + height as i32 * 2) as u16);
                            } else {
                                temp |= mask1 & 0xff00;
                            }
                        }
                        self.writew(h, a, temp);
                        height = height.wrapping_add(1);
                    }
                    waveptr = (waveptr + 1) & 0x7f;
                    mask1 = (mask1 >> 2) | (mask1 << 6);
                    mask2 = (mask2 >> 2) | (mask2 << 6);
                    if mask1 == 0xc0c0 {
                        break;
                    }
                }
                destptr += 16;
            }
        }
    }

    // -------------------------------------------------------------- opcodes.cpp

    //Sprite Functions
    fn op00<H: Cx4Host>(&mut self, h: &mut H) {
        match self.reg[0x4d] {
            0x00 => self.op00_00(h),
            0x03 => self.op00_03(h),
            0x05 => self.op00_05(h),
            0x07 => self.op00_07(h),
            0x08 => self.op00_08(h),
            0x0b => self.op00_0b(h),
            0x0c => self.op00_0c(h),
            _ => {}
        }
    }

    //Draw Wireframe
    fn op01<H: Cx4Host>(&mut self, h: &mut H) {
        self.ram[0x300..0x300 + 2304].fill(0);
        self.c4_draw_wire_frame(h);
    }

    //Propulsion
    fn op05<H: Cx4Host>(&mut self, h: &mut H) {
        let mut temp: i32 = 0x10000;
        let d = self.readw(h, 0x1f83) as i32;
        if d != 0 {
            temp = (temp / d).wrapping_mul(self.readw(h, 0x1f81) as i32) >> 8;
        }
        self.writew(h, 0x1f80, temp as u16);
    }

    //Set Vector length
    fn op0d<H: Cx4Host>(&mut self, h: &mut H) {
        self.c41f_x_val = self.readw(h, 0x1f80) as i16;
        self.c41f_y_val = self.readw(h, 0x1f83) as i16;
        self.c41f_dist_val = self.readw(h, 0x1f86) as i16;
        let (fx, fy) = (self.c41f_x_val as f64, self.c41f_y_val as f64);
        let mut tanval = (fy * fy + fx * fx).sqrt();
        tanval = self.c41f_dist_val as f64 / tanval;
        self.c41f_y_val = f2i16((fy * tanval) * 0.99);
        self.c41f_x_val = f2i16((fx * tanval) * 0.98);
        self.writew(h, 0x1f89, self.c41f_x_val as u16);
        self.writew(h, 0x1f8c, self.c41f_y_val as u16);
    }

    //Triangle
    fn op10(&mut self) {
        self.r0 = self.ldr(0);
        self.r1 = self.ldr(1);

        self.r4 = self.r0 & 0x1ff;
        if self.r1 & 0x8000 != 0 {
            self.r1 |= !0x7fff;
        } else {
            self.r1 &= 0x7fff;
        }

        let c = self.cos(self.r4);
        (self.r5, self.r2) = Self::mul(c, self.r1);
        self.r5 = (self.r5 >> 16) & 0xff;
        self.r2 = (self.r2 << 8).wrapping_add(self.r5);

        let s = self.sin(self.r4);
        (self.r5, self.r3) = Self::mul(s, self.r1);
        self.r5 = (self.r5 >> 16) & 0xff;
        self.r3 = (self.r3 << 8).wrapping_add(self.r5);

        self.store_r0_r5();
    }

    //Triangle
    fn op13(&mut self) {
        self.r0 = self.ldr(0);
        self.r1 = self.ldr(1);

        self.r4 = self.r0 & 0x1ff;

        let c = self.cos(self.r4);
        (self.r5, self.r2) = Self::mul(c, self.r1);
        self.r5 = (self.r5 >> 8) & 0xffff;
        self.r2 = (self.r2 << 16).wrapping_add(self.r5);

        let s = self.sin(self.r4);
        (self.r5, self.r3) = Self::mul(s, self.r1);
        self.r5 = (self.r5 >> 8) & 0xffff;
        self.r3 = (self.r3 << 16).wrapping_add(self.r5);

        self.store_r0_r5();
    }

    fn store_r0_r5(&mut self) {
        self.str(0, self.r0);
        self.str(1, self.r1);
        self.str(2, self.r2);
        self.str(3, self.r3);
        self.str(4, self.r4);
        self.str(5, self.r5);
    }

    //Pythagorean
    fn op15<H: Cx4Host>(&mut self, h: &mut H) {
        self.c41f_x_val = self.readw(h, 0x1f80) as i16;
        self.c41f_y_val = self.readw(h, 0x1f83) as i16;
        let (fx, fy) = (self.c41f_x_val as f64, self.c41f_y_val as f64);
        self.c41f_dist = f2i16((fx * fx + fy * fy).sqrt());
        self.writew(h, 0x1f80, self.c41f_dist as u16);
    }

    //Calculate distance
    fn op1f<H: Cx4Host>(&mut self, h: &mut H) {
        self.c41f_x_val = self.readw(h, 0x1f80) as i16;
        self.c41f_y_val = self.readw(h, 0x1f83) as i16;
        if self.c41f_x_val == 0 {
            self.c41f_angle_res = if self.c41f_y_val > 0 { 0x080 } else { 0x180 };
        } else {
            let tanval = self.c41f_y_val as f64 / self.c41f_x_val as f64;
            self.c41f_angle_res = f2i16(tanval.atan() / (PI * 2.0) * 512.0);
            if self.c41f_x_val < 0 {
                self.c41f_angle_res = self.c41f_angle_res.wrapping_add(0x100);
            }
            self.c41f_angle_res &= 0x1ff;
        }
        self.writew(h, 0x1f86, self.c41f_angle_res as u16);
    }

    //Trapezoid
    fn op22<H: Cx4Host>(&mut self, h: &mut H) {
        let angle1 = (self.readw(h, 0x1f8c) & 0x1ff) as usize;
        let angle2 = (self.readw(h, 0x1f8f) & 0x1ff) as usize;
        let tan1 = tan(angle1);
        let tan2 = tan(angle2);
        let mut y = (self.readw(h, 0x1f83) as i32 - self.readw(h, 0x1f89) as i32) as i16;

        for j in 0..225usize {
            let (mut left, mut right): (i16, i16);
            if y >= 0 {
                let r80 = self.readw(h, 0x1f80) as i32;
                let r86 = self.readw(h, 0x1f86) as i32;
                let r93 = self.readw(h, 0x1f93) as i32;
                left = ((tan1.wrapping_mul(y as i32) >> 16) - r80 + r86) as i16;
                right = ((tan2.wrapping_mul(y as i32) >> 16) - r80 + r86 + r93) as i16;

                if left < 0 && right < 0 {
                    left = 1;
                    right = 0;
                } else if left < 0 {
                    left = 0;
                } else if right < 0 {
                    right = 0;
                }

                if left > 255 && right > 255 {
                    left = 255;
                    right = 254;
                } else if left > 255 {
                    left = 255;
                } else if right > 255 {
                    right = 255;
                }
            } else {
                left = 1;
                right = 0;
            }
            self.ram[j + 0x800] = left as u8;
            self.ram[j + 0x900] = right as u8;
            y = y.wrapping_add(1);
        }
    }

    //Multiply
    fn op25(&mut self) {
        self.r0 = self.ldr(0);
        self.r1 = self.ldr(1);
        (self.r0, self.r1) = Self::mul(self.r0, self.r1);
        self.str(0, self.r0);
        self.str(1, self.r1);
    }

    //Transform Coords
    fn op2d<H: Cx4Host>(&mut self, h: &mut H) {
        self.c4wf_x_val = self.readw(h, 0x1f81) as i16;
        self.c4wf_y_val = self.readw(h, 0x1f84) as i16;
        self.c4wf_z_val = self.readw(h, 0x1f87) as i16;
        self.c4wf_x2_val = self.rd(h, 0x1f89) as i16;
        self.c4wf_y2_val = self.rd(h, 0x1f8a) as i16;
        self.c4wf_dist = self.rd(h, 0x1f8b) as i16;
        self.c4wf_scale = self.readw(h, 0x1f90) as i16;
        self.c4_transf_wire_frame2();
        self.writew(h, 0x1f80, self.c4wf_x_val as u16);
        self.writew(h, 0x1f83, self.c4wf_y_val as u16);
    }

    //Sum
    fn op40(&mut self) {
        self.r0 = 0;
        for i in 0..0x800 {
            self.r0 = self.r0.wrapping_add(self.ram[i] as u32);
        }
        self.str(0, self.r0);
    }

    //Square
    fn op54(&mut self) {
        self.r0 = self.ldr(0);
        (self.r1, self.r2) = Self::mul(self.r0, self.r0);
        self.str(1, self.r1);
        self.str(2, self.r2);
    }

    //Immediate Register
    fn op5c(&mut self) {
        self.str(0, 0x000000);
        self.immediate_reg(0);
    }

    //Immediate ROM
    fn op89(&mut self) {
        self.str(0, 0x054336);
        self.str(1, 0xffffff);
    }
}

impl Cx4 {
    /// bsnes `Cx4::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.bytes(&mut self.ram);
        s.bytes(&mut self.reg);
        for r in [
            &mut self.r0, &mut self.r1, &mut self.r2, &mut self.r3, &mut self.r4, &mut self.r5, &mut self.r6, &mut self.r7,
            &mut self.r8, &mut self.r9, &mut self.r10, &mut self.r11, &mut self.r12, &mut self.r13, &mut self.r14, &mut self.r15,
        ] {
            s.u32(r);
        }
        for v in [
            &mut self.c4wf_x_val, &mut self.c4wf_y_val, &mut self.c4wf_z_val, &mut self.c4wf_x2_val, &mut self.c4wf_y2_val,
            &mut self.c4wf_dist, &mut self.c4wf_scale, &mut self.c41f_x_val, &mut self.c41f_y_val, &mut self.c41f_angle_res,
            &mut self.c41f_dist, &mut self.c41f_dist_val,
        ] {
            s.u16(v);
        }
    }
}
