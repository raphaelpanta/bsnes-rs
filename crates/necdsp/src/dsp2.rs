//! DSP-2 high-level emulation (port of bsnes `sfc/coprocessor/dsp2`).

/// DSP-2 HLE state (bsnes `DSP2::status`).
#[derive(savestate::Serializable, Debug, Clone)]
pub struct Dsp2 {
    pub waiting_for_command: bool,
    pub command: u32,
    pub in_count: u32,
    pub in_index: u32,
    pub out_count: u32,
    pub out_index: u32,

    pub parameters: [u8; 512],
    pub output: [u8; 512],

    pub op05transparent: u8,
    pub op05haslen: bool,
    pub op05len: i32,
    pub op06haslen: bool,
    pub op06len: i32,
    pub op09word1: u16,
    pub op09word2: u16,
    pub op0dhaslen: bool,
    pub op0doutlen: i32,
    pub op0dinlen: i32,
}

impl Default for Dsp2 {
    fn default() -> Self {
        Self::new()
    }
}

impl Dsp2 {
    pub fn new() -> Self {
        let mut s = Self {
            waiting_for_command: false,
            command: 0,
            in_count: 0,
            in_index: 0,
            out_count: 0,
            out_index: 0,
            parameters: [0; 512],
            output: [0; 512],
            op05transparent: 0,
            op05haslen: false,
            op05len: 0,
            op06haslen: false,
            op06len: 0,
            op09word1: 0,
            op09word2: 0,
            op0dhaslen: false,
            op0doutlen: 0,
            op0dinlen: 0,
        };
        s.power();
        s
    }

    pub fn power(&mut self) {
        self.waiting_for_command = true;
        self.in_count = 0;
        self.in_index = 0;
        self.out_count = 0;
        self.out_index = 0;

        self.op05transparent = 0;
        self.op05haslen = false;
        self.op05len = 0;
        self.op06haslen = false;
        self.op06len = 0;
        self.op09word1 = 0;
        self.op09word2 = 0;
        self.op0dhaslen = false;
        self.op0doutlen = 0;
        self.op0dinlen = 0;
    }

    /// Address bit 0 (of the bus-reduced address): 1 = SR (always reads 0x00), 0 = DR.
    pub fn read(&mut self, address: u32, _data: u8) -> u8 {
        if address & 1 != 0 {
            return 0x00;
        }

        let mut r = 0xff;
        if self.out_count != 0 {
            r = self.output[(self.out_index & 511) as usize];
            self.out_index = (self.out_index + 1) & 511;
            if self.out_count == self.out_index {
                self.out_count = 0;
            }
        }
        r
    }

    pub fn write(&mut self, address: u32, data: u8) {
        if address & 1 != 0 {
            return;
        }

        if self.waiting_for_command {
            self.command = data as u32;
            self.in_index = 0;
            self.waiting_for_command = false;

            match data {
                0x01 => self.in_count = 32,
                0x03 => self.in_count = 1,
                0x05 => self.in_count = 1,
                0x06 => self.in_count = 1,
                0x09 => self.in_count = 4,
                0x0d => self.in_count = 2,
                0x0f => self.in_count = 0,
                _ => {}
            }
        } else {
            self.parameters[(self.in_index & 511) as usize] = data;
            self.in_index = (self.in_index + 1) & 511;
        }

        if self.in_count == self.in_index {
            self.waiting_for_command = true;
            self.out_index = 0;
            match self.command {
                0x01 => {
                    self.out_count = 32;
                    self.op01();
                }
                0x03 => self.op03(),
                0x05 => {
                    if self.op05haslen {
                        self.op05haslen = false;
                        self.out_count = self.op05len as u32;
                        self.op05();
                    } else {
                        self.op05len = self.parameters[0] as i32;
                        self.in_index = 0;
                        self.in_count = (self.op05len * 2) as u32;
                        self.op05haslen = true;
                        if data != 0 {
                            self.waiting_for_command = false;
                        }
                    }
                }
                0x06 => {
                    if self.op06haslen {
                        self.op06haslen = false;
                        self.out_count = self.op06len as u32;
                        self.op06();
                    } else {
                        self.op06len = self.parameters[0] as i32;
                        self.in_index = 0;
                        self.in_count = self.op06len as u32;
                        self.op06haslen = true;
                        if data != 0 {
                            self.waiting_for_command = false;
                        }
                    }
                }
                0x09 => self.op09(),
                0x0d => {
                    if self.op0dhaslen {
                        self.op0dhaslen = false;
                        self.out_count = self.op0doutlen as u32;
                        self.op0d();
                    } else {
                        self.op0dinlen = self.parameters[0] as i32;
                        self.op0doutlen = self.parameters[1] as i32;
                        self.in_index = 0;
                        self.in_count = ((self.op0dinlen + 1) >> 1) as u32;
                        self.op0dhaslen = true;
                        if data != 0 {
                            self.waiting_for_command = false;
                        }
                    }
                }
                _ => {} // 0x07, 0x08, 0x0f, unknown
            }
        }
    }

    /// convert bitmap to bitplane tile
    fn op01(&mut self) {
        let mut p1 = 0usize;
        let mut p2a = 0usize;
        let mut p2b = 16usize; // halfway
        for _ in 0..8 {
            let c0 = self.parameters[p1];
            let c1 = self.parameters[p1 + 1];
            let c2 = self.parameters[p1 + 2];
            let c3 = self.parameters[p1 + 3];
            p1 += 4;

            self.output[p2a] = (c0 & 0x10) << 3
                | (c0 & 0x01) << 6
                | (c1 & 0x10) << 1
                | (c1 & 0x01) << 4
                | (c2 & 0x10) >> 1
                | (c2 & 0x01) << 2
                | (c3 & 0x10) >> 3
                | (c3 & 0x01);
            self.output[p2a + 1] = (c0 & 0x20) << 2
                | (c0 & 0x02) << 5
                | (c1 & 0x20)
                | (c1 & 0x02) << 3
                | (c2 & 0x20) >> 2
                | (c2 & 0x02) << 1
                | (c3 & 0x20) >> 4
                | (c3 & 0x02) >> 1;
            p2a += 2;

            self.output[p2b] = (c0 & 0x40) << 1
                | (c0 & 0x04) << 4
                | (c1 & 0x40) >> 1
                | (c1 & 0x04) << 2
                | (c2 & 0x40) >> 3
                | (c2 & 0x04)
                | (c3 & 0x40) >> 5
                | (c3 & 0x04) >> 2;
            self.output[p2b + 1] = (c0 & 0x80)
                | (c0 & 0x08) << 3
                | (c1 & 0x80) >> 2
                | (c1 & 0x08) << 1
                | (c2 & 0x80) >> 4
                | (c2 & 0x08) >> 1
                | (c3 & 0x80) >> 6
                | (c3 & 0x08) >> 3;
            p2b += 2;
        }
    }

    /// set transparent color
    fn op03(&mut self) {
        self.op05transparent = self.parameters[0];
    }

    /// replace bitmap using transparent color
    fn op05(&mut self) {
        let color = self.op05transparent & 0x0f;
        let len = self.op05len.max(0) as usize;
        for n in 0..len {
            let c1 = self.parameters[n & 511];
            let c2 = self.parameters[(len + n) & 511];
            self.output[n & 511] = (if (c2 >> 4) == color { c1 & 0xf0 } else { c2 & 0xf0 })
                | (if (c2 & 0x0f) == color { c1 & 0x0f } else { c2 & 0x0f });
        }
    }

    /// reverse bitmap
    fn op06(&mut self) {
        let len = self.op06len;
        let mut j = len - 1;
        for i in 0..len {
            let p = self.parameters[i as usize & 511];
            self.output[j as usize & 511] = (p << 4) | (p >> 4);
            j -= 1;
        }
    }

    /// multiply
    fn op09(&mut self) {
        self.out_count = 4;

        self.op09word1 = self.parameters[0] as u16 | (self.parameters[1] as u16) << 8;
        self.op09word2 = self.parameters[2] as u16 | (self.parameters[3] as u16) << 8;

        let r = (self.op09word1 as u32).wrapping_mul(self.op09word2 as u32);
        self.output[0] = r as u8;
        self.output[1] = (r >> 8) as u8;
        self.output[2] = (r >> 16) as u8;
        self.output[3] = (r >> 24) as u8;
    }

    /// scale bitmap
    fn op0d(&mut self) {
        let mut pixelarray = [0u8; 512];
        let multiplier: u32 = if self.op0dinlen <= self.op0doutlen {
            0x10000 // In our self defined fixed point 0x10000 == 1
        } else {
            ((self.op0dinlen as u32) << 17) / (((self.op0doutlen as u32) << 1) + 1)
        };

        let mut pixloc: u32 = 0;
        for i in 0..(self.op0doutlen * 2).max(0) as usize {
            let j = (pixloc >> 16) as usize;
            let p = self.parameters[(j >> 1) & 511];
            pixelarray[i & 511] = if j & 1 != 0 { p & 0x0f } else { (p & 0xf0) >> 4 };
            pixloc = pixloc.wrapping_add(multiplier);
        }

        for i in 0..self.op0doutlen.max(0) as usize {
            self.output[i & 511] = (pixelarray[(i << 1) & 511] << 4) | pixelarray[((i << 1) + 1) & 511];
        }
    }
}

impl Dsp2 {
    /// bsnes `DSP2::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.bool(&mut self.waiting_for_command);
        for v in [&mut self.command, &mut self.in_count, &mut self.in_index, &mut self.out_count, &mut self.out_index] {
            s.u32(v);
        }
        s.bytes(&mut self.parameters);
        s.bytes(&mut self.output);
        s.u8(&mut self.op05transparent);
        s.bool(&mut self.op05haslen);
        s.u32(&mut self.op05len);
        s.bool(&mut self.op06haslen);
        s.u32(&mut self.op06len);
        s.u16(&mut self.op09word1);
        s.u16(&mut self.op09word2);
        s.bool(&mut self.op0dhaslen);
        s.u32(&mut self.op0doutlen);
        s.u32(&mut self.op0dinlen);
    }
}
