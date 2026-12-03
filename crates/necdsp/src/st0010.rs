//! ST-0010 (ST010) high-level emulation (port of bsnes `sfc/coprocessor/st0010`;
//! ST-0010 emulation code (C) 2003 The Dumper, Matthew Kendora, Overload, Feather).

use crate::tables::{ST0010_ARCTAN, ST0010_MODE7_SCALE, ST0010_SIN_TABLE};

#[derive(savestate::Serializable, Debug, Clone)]
pub struct St0010 {
    /// 4 KiB shared RAM (bsnes `ST0010::ram`). Battery-backed on the real cart;
    /// note bsnes itself does not load/save it in HLE mode (see crate docs).
    pub ram: [u8; 0x1000],
}

impl Default for St0010 {
    fn default() -> Self {
        Self::new()
    }
}

fn sin(theta: i16) -> i16 {
    ST0010_SIN_TABLE[((theta >> 8) & 0xff) as usize]
}

fn cos(theta: i16) -> i16 {
    ST0010_SIN_TABLE[(((theta as i32 + 0x4000) >> 8) & 0xff) as usize]
}

/// op_01 helper: returns (x1, y1, quadrant, theta)
fn op_01_calc(x0: i16, y0: i16) -> (i16, i16, i16, i16) {
    let (mut x1, mut y1, mut quadrant): (i16, i16, i16);
    if x0 < 0 && y0 < 0 {
        x1 = x0.wrapping_neg();
        y1 = y0.wrapping_neg();
        quadrant = -0x8000;
    } else if x0 < 0 {
        x1 = y0;
        y1 = x0.wrapping_neg();
        quadrant = -0x4000;
    } else if y0 < 0 {
        x1 = y0.wrapping_neg();
        y1 = x0;
        quadrant = 0x4000;
    } else {
        x1 = x0;
        y1 = y0;
        quadrant = 0x0000;
    }

    while x1 > 0x1f || y1 > 0x1f {
        if x1 > 1 {
            x1 >>= 1;
        }
        if y1 > 1 {
            y1 >>= 1;
        }
    }

    if y1 == 0 {
        quadrant = quadrant.wrapping_add(0x4000);
    }

    // x1/y1 may be negative only for -32768 inputs (UB territory in C); mask the index.
    let theta = (((ST0010_ARCTAN[(y1 as usize) & 31][(x1 as usize) & 31] as i32) << 8)
        ^ quadrant as i32) as i16;
    (x1, y1, quadrant, theta)
}

impl St0010 {
    pub fn new() -> Self {
        Self { ram: [0; 0x1000] }
    }

    pub fn power(&mut self) {
        self.ram = [0; 0x1000];
    }

    /// Mapped on the uPD96050 data RAM `map` nodes (e.g. 68-6f,e8-ef:0000-7fff mask=0x8000).
    pub fn read(&mut self, address: u32, _data: u8) -> u8 {
        self.readb(address as u16)
    }

    pub fn write(&mut self, address: u32, data: u8) {
        self.writeb(address as u16, data);

        if (address & 0xfff) == 0x0021 && (data & 0x80) != 0 {
            match self.ram[0x0020] {
                0x01 => self.op_01(),
                0x02 => self.op_02(),
                0x03 => self.op_03(),
                0x04 => self.op_04(),
                0x05 => self.op_05(),
                0x06 => self.op_06(),
                0x07 => self.op_07(),
                0x08 => self.op_08(),
                _ => {}
            }
            self.ram[0x0021] &= !0x80;
        }
    }

    pub fn readb(&self, addr: u16) -> u8 {
        self.ram[(addr & 0xfff) as usize]
    }

    pub fn readw(&self, addr: u16) -> u16 {
        self.readb(addr) as u16 | (self.readb(addr.wrapping_add(1)) as u16) << 8
    }

    pub fn readd(&self, addr: u16) -> u32 {
        self.readb(addr) as u32
            | (self.readb(addr.wrapping_add(1)) as u32) << 8
            | (self.readb(addr.wrapping_add(2)) as u32) << 16
            | (self.readb(addr.wrapping_add(3)) as u32) << 24
    }

    pub fn writeb(&mut self, addr: u16, data: u8) {
        self.ram[(addr & 0xfff) as usize] = data;
    }

    pub fn writew(&mut self, addr: u16, data: u16) {
        self.writeb(addr, data as u8);
        self.writeb(addr.wrapping_add(1), (data >> 8) as u8);
    }

    pub fn writed(&mut self, addr: u16, data: u32) {
        self.writeb(addr, data as u8);
        self.writeb(addr.wrapping_add(1), (data >> 8) as u8);
        self.writeb(addr.wrapping_add(2), (data >> 16) as u8);
        self.writeb(addr.wrapping_add(3), (data >> 24) as u8);
    }

    fn op_01(&mut self) {
        let x0 = self.readw(0x0000) as i16;
        let y0 = self.readw(0x0002) as i16;
        let (x1, y1, quadrant, theta) = op_01_calc(x0, y0);
        self.writew(0x0000, x1 as u16);
        self.writew(0x0002, y1 as u16);
        self.writew(0x0004, quadrant as u16);
        // writew(0x0006, y0);  //Overload's docs note this write occurs, SNES9x disagrees
        self.writew(0x0010, theta as u16);
    }

    /// sort driver places
    fn op_02(&mut self) {
        let mut positions = self.readw(0x0024) as i16 as i32;
        let place = |s: &Self, i: i32| s.readw((0x0040 + 2 * i) as u16);
        let driver = |s: &Self, i: i32| s.readw((0x0080 + 2 * i) as u16);

        if positions > 1 {
            loop {
                let mut sorted = true;
                for i in 0..positions - 1 {
                    if place(self, i) < place(self, i + 1) {
                        let (a, b) = (place(self, i), place(self, i + 1));
                        self.writew((0x0040 + 2 * (i + 1)) as u16, a);
                        self.writew((0x0040 + 2 * i) as u16, b);

                        let (a, b) = (driver(self, i), driver(self, i + 1));
                        self.writew((0x0080 + 2 * (i + 1)) as u16, a);
                        self.writew((0x0080 + 2 * i) as u16, b);

                        sorted = false;
                    }
                }
                positions -= 1;
                if sorted {
                    break;
                }
            }
        }
    }

    fn op_03(&mut self) {
        let x0 = self.readw(0x0000) as i16 as i32;
        let y0 = self.readw(0x0002) as i16 as i32;
        let multiplier = self.readw(0x0004) as i16 as i32;
        let x1 = x0.wrapping_mul(multiplier) << 1;
        let y1 = y0.wrapping_mul(multiplier) << 1;
        self.writed(0x0010, x1 as u32);
        self.writed(0x0014, y1 as u32);
    }

    fn op_04(&mut self) {
        let x = self.readw(0x0000) as i16 as i32;
        let y = self.readw(0x0002) as i16 as i32;
        // calculate the vector length of (x,y); (int16)(double) as compiled on common targets
        let sum = y.wrapping_mul(y).wrapping_add(x.wrapping_mul(x));
        let square = ((sum as f64).sqrt() as i32) as i16;
        self.writew(0x0010, square as u16);
    }

    fn op_05(&mut self) {
        let mut wrap = false;

        // target (x,y) coordinates
        let mut ypos_max = self.readw(0x00c0) as i16;
        let mut xpos_max = self.readw(0x00c2) as i16;

        // current coordinates and direction
        let mut ypos = self.readd(0x00c4) as i32;
        let mut xpos = self.readd(0x00c8) as i32;
        let mut rot = self.readw(0x00cc);

        // physics
        let mut speed = self.readw(0x00d4);
        let accel = self.readw(0x00d6);
        let speed_max = self.readw(0x00d8);

        // special condition acknowledgement
        let system = self.readw(0x00da) as i16;
        let mut flags = self.readw(0x00dc) as i16;

        // new target coordinates
        let ypos_new = self.readw(0x00de) as i16;
        let mut xpos_new = self.readw(0x00e0) as i16;

        // mask upper bit
        xpos_new &= 0x7fff;

        // get the current distance
        let mut dx = (xpos_max as i32).wrapping_sub(xpos >> 16);
        let mut dy = (ypos_max as i32).wrapping_sub(ypos >> 16);

        // quirk: clear and move in9
        self.writew(0x00d2, 0xffff);
        self.writew(0x00da, 0x0000);

        // grab the target angle
        let (_a1, _b1, _c1, theta) = op_01_calc(dy as i16, dx as i16);
        let mut o1 = theta as u16;

        let diff = |o1: u16, rot: u16| (o1 as i32 - rot as i32).abs();

        // check for wrapping
        if diff(o1, rot) > 0x8000 {
            o1 = o1.wrapping_add(0x8000);
            rot = rot.wrapping_add(0x8000);
            wrap = true;
        }

        let old_speed = speed;

        if diff(o1, rot) == 0x8000 {
            // special case
            speed = 0x100;
        } else if diff(o1, rot) >= 0x1000 {
            // slow down for sharp curves
            let mut slow = diff(o1, rot) as u32;
            slow >>= 4; // scaling
            speed = speed.wrapping_sub(slow as u16);
        } else {
            // otherwise accelerate
            speed = speed.wrapping_add(accel);
            if speed > speed_max {
                speed = speed_max; // clip speed
            }
        }

        // prevent negative/positive overflow
        if (old_speed as i32 - speed as i32).abs() > 0x8000 {
            if old_speed < speed {
                speed = 0;
            } else {
                speed = 0xff00;
            }
        }

        // adjust direction by so many degrees
        if (o1 > rot && (o1 as i32 - rot as i32) > 0x80) || (o1 < rot && (rot as i32 - o1 as i32) >= 0x80) {
            if o1 < rot {
                rot = rot.wrapping_sub(0x280);
            } else if o1 > rot {
                rot = rot.wrapping_add(0x280);
            }
        }

        // turn off wrapping
        if wrap {
            rot = rot.wrapping_sub(0x8000);
        }

        // now check the distances (store for later)
        dx = ((xpos_max as i32) << 16).wrapping_sub(xpos);
        dy = ((ypos_max as i32) << 16).wrapping_sub(ypos);
        dx >>= 16;
        dy >>= 16;

        // if we're in so many units of the target, signal it
        if (system != 0 && (dy <= 6 && dy >= -8) && (dx <= 126 && dx >= -128))
            || (system == 0 && (dx <= 6 && dx >= -8) && (dy <= 126 && dy >= -128))
        {
            // announce our new destination and flag it
            xpos_max = xpos_new & 0x7fff;
            ypos_max = ypos_new;
            flags |= 0x08;
        }

        // update position
        let sp = (speed >> 8) as i32;
        xpos = xpos.wrapping_sub(((cos(rot as i16) as i32 * 0x400) >> 15).wrapping_mul(sp) << 1);
        ypos = ypos.wrapping_sub(((sin(rot as i16) as i32 * 0x400) >> 15).wrapping_mul(sp) << 1);

        // quirk: mask upper byte
        xpos &= 0x1fffffff;
        ypos &= 0x1fffffff;

        self.writew(0x00c0, ypos_max as u16);
        self.writew(0x00c2, xpos_max as u16);
        self.writed(0x00c4, ypos as u32);
        self.writed(0x00c8, xpos as u32);
        self.writew(0x00cc, rot);
        self.writew(0x00d4, speed);
        self.writew(0x00dc, flags as u16);
    }

    fn op_06(&mut self) {
        let multiplicand = self.readw(0x0000) as i16 as i32;
        let multiplier = self.readw(0x0002) as i16 as i32;
        let product = multiplicand.wrapping_mul(multiplier) << 1;
        self.writed(0x0010, product as u32);
    }

    fn op_07(&mut self) {
        let theta = self.readw(0x0000) as i16;
        let mut offset: u16 = 0;
        for i in 0..176 {
            let scale = ST0010_MODE7_SCALE[i] as i32;
            let mut data = ((scale * cos(theta) as i32) >> 15) as i16;
            self.writew(0x00f0 + offset, data as u16);
            self.writew(0x0510 + offset, data as u16);

            data = ((scale * sin(theta) as i32) >> 15) as i16;
            self.writew(0x0250 + offset, data as u16);
            if data != 0 {
                data = !data;
            }
            self.writew(0x03b0 + offset, data as u16);

            offset += 2;
        }
    }

    fn op_08(&mut self) {
        let x0 = self.readw(0x0000) as i16 as i32;
        let y0 = self.readw(0x0002) as i16 as i32;
        let theta = self.readw(0x0004) as i16;
        let (s, c) = (sin(theta) as i32, cos(theta) as i32);
        let x1 = ((y0 * s >> 15) + (x0 * c >> 15)) as i16;
        let y1 = ((y0 * c >> 15) - (x0 * s >> 15)) as i16;
        self.writew(0x0010, x1 as u16);
        self.writew(0x0012, y1 as u16);
    }
}

impl St0010 {
    /// bsnes `ST0010::serialize`
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.bytes(&mut self.ram);
    }
}
