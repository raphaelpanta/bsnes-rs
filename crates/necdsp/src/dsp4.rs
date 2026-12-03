//! DSP-4 high-level emulation (port of bsnes `sfc/coprocessor/dsp4`, DSP-4 emulator
//! code (c) 2004-2006 Dreamer Nom, John Weidman, Kris Bleakley, Nach, z80 gaiden).
//!
//! The original C uses `goto resumeN` into the middle of loops to suspend an op while
//! waiting for more input bytes (`DSP4_WAIT`). Here every op is an explicit state
//! machine: `vars.logic` holds the resume point exactly as `DSP4_Logic` did (0 = start,
//! 1..6 = resumeN); internal stages >= 100 are loop heads that never escape the call.
//! Out-of-bounds buffer accesses (memory corruption in C) wrap at 512 bytes instead.

/// I/O state (bsnes `DSP4_t`).
#[derive(savestate::Serializable, Debug, Clone)]
pub struct Dsp4Io {
    pub waiting4command: bool,
    pub half_command: bool,
    pub command: u16,
    pub in_count: u32,
    pub in_index: u32,
    pub out_count: u32,
    pub out_index: u32,
    pub parameters: [u8; 512],
    pub output: [u8; 512],
}

/// Op working variables (bsnes `DSP4_vars_t`).
#[derive(savestate::Serializable, Debug, Clone, Default)]
pub struct Dsp4Vars {
    pub logic: i8, // DSP4_Logic
    pub lcv: i16,
    pub distance: i16,
    pub raster: i16,
    pub segments: i16,
    pub world_x: i32,
    pub world_y: i32,
    pub world_dx: i32,
    pub world_dy: i32,
    pub world_ddx: i16,
    pub world_ddy: i16,
    pub world_xenv: i32,
    pub world_yofs: i16,
    pub view_x1: i16,
    pub view_y1: i16,
    pub view_x2: i16,
    pub view_y2: i16,
    pub view_dx: i16,
    pub view_dy: i16,
    pub view_xofs1: i16,
    pub view_yofs1: i16,
    pub view_xofs2: i16,
    pub view_yofs2: i16,
    pub view_yofsenv: i16,
    pub view_turnoff_x: i16,
    pub view_turnoff_dx: i16,
    pub viewport_cx: i16,
    pub viewport_cy: i16,
    pub viewport_left: i16,
    pub viewport_right: i16,
    pub viewport_top: i16,
    pub viewport_bottom: i16,
    pub sprite_x: i16,
    pub sprite_y: i16,
    pub sprite_attr: i16,
    pub sprite_size: bool,
    pub sprite_clipy: i16,
    pub sprite_count: i16,
    pub poly_clip_lf: [[i16; 2]; 2],
    pub poly_clip_rt: [[i16; 2]; 2],
    pub poly_ptr: [[i16; 2]; 2],
    pub poly_raster: [[i16; 2]; 2],
    pub poly_top: [[i16; 2]; 2],
    pub poly_bottom: [[i16; 2]; 2],
    pub poly_cx: [[i16; 2]; 2],
    pub poly_start: [i16; 2],
    pub poly_plane: [i16; 2],
    pub oam_attr: [i16; 16],
    pub oam_index: i16,
    pub oam_bits: i16,
    pub oam_row_max: i16,
    pub oam_row: [i16; 32],
}

#[derive(savestate::Serializable, Debug, Clone)]
pub struct Dsp4 {
    pub io: Dsp4Io,
    pub vars: Dsp4Vars,
}

impl Default for Dsp4 {
    fn default() -> Self {
        Self::new()
    }
}

// Attention: This lookup table is not verified
const DIV_LUT: [u16; 64] = [
    0x0000, 0x8000, 0x4000, 0x2aaa, 0x2000, 0x1999, 0x1555, 0x1249, 0x1000, 0x0e38, 0x0ccc, 0x0ba2,
    0x0aaa, 0x09d8, 0x0924, 0x0888, 0x0800, 0x0787, 0x071c, 0x06bc, 0x0666, 0x0618, 0x05d1, 0x0590,
    0x0555, 0x051e, 0x04ec, 0x04bd, 0x0492, 0x0469, 0x0444, 0x0421, 0x0400, 0x03e0, 0x03c3, 0x03a8,
    0x038e, 0x0375, 0x035e, 0x0348, 0x0333, 0x031f, 0x030c, 0x02fa, 0x02e8, 0x02d8, 0x02c8, 0x02b9,
    0x02aa, 0x029c, 0x028f, 0x0282, 0x0276, 0x026a, 0x025e, 0x0253, 0x0249, 0x023e, 0x0234, 0x022b,
    0x0222, 0x0219, 0x0210, 0x0208,
];

const OP0A_VALUES: [u16; 16] = [
    0x0000, 0x0030, 0x0060, 0x0090, 0x00c0, 0x00f0, 0x0120, 0x0150, 0xfe80, 0xfeb0, 0xfee0, 0xff10,
    0xff40, 0xff70, 0xffa0, 0xffd0,
];

/// DSP4_Inverse: returns int16 of the LUT value (0x8000 becomes -32768).
fn dsp4_inverse(value: i16) -> i16 {
    let v = value.clamp(0, 63);
    DIV_LUT[v as usize] as i16
}

/// 1.7.8 -> 1.15.16
#[inline]
fn sex78(a: i32) -> i32 {
    ((a as i16) as i32) << 8
}

/// 1.15.0 -> 1.15.16
#[inline]
fn sex16(a: i32) -> i32 {
    ((a as i16) as i32) << 16
}

/// `a * b >> 15` in C int arithmetic.
#[inline]
fn m15(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b) >> 15
}

const TOP: i8 = 100; // loop head (never stored in vars.logic)

impl Dsp4 {
    pub fn new() -> Self {
        let mut s = Self {
            io: Dsp4Io {
                waiting4command: false,
                half_command: false,
                command: 0,
                in_count: 0,
                in_index: 0,
                out_count: 0,
                out_index: 0,
                parameters: [0; 512],
                output: [0; 512],
            },
            vars: Dsp4Vars::default(),
        };
        s.power();
        s
    }

    /// bsnes `DSP4::power()` → `InitDSP4()`: clears the I/O state only
    /// (the op variables are global statics in bsnes and survive power cycles).
    pub fn power(&mut self) {
        self.io.waiting4command = true;
        self.io.half_command = false;
        self.io.command = 0;
        self.io.in_count = 0;
        self.io.in_index = 0;
        self.io.out_count = 0;
        self.io.out_index = 0;
        self.io.parameters = [0; 512];
        self.io.output = [0; 512];
    }

    /// Address bit 0 (of the bus-reduced address): 1 = SR (always 0x80), 0 = DR.
    pub fn read(&mut self, address: u32, _data: u8) -> u8 {
        if address & 1 != 0 {
            return 0x80;
        }
        self.get_byte()
    }

    pub fn write(&mut self, address: u32, data: u8) {
        if address & 1 != 0 {
            return;
        }
        self.set_byte(data);
    }

    // ---------------------------------------------------------------- I/O protocol

    fn read_word(&mut self) -> i16 {
        let i = self.io.in_index as usize;
        let v = self.io.parameters[i & 511] as u16 | (self.io.parameters[(i + 1) & 511] as u16) << 8;
        self.io.in_index += 2;
        v as i16
    }

    fn read_dword(&mut self) -> i32 {
        let i = self.io.in_index as usize;
        let p = &self.io.parameters;
        let v = p[i & 511] as u32
            | (p[(i + 1) & 511] as u32) << 8
            | (p[(i + 2) & 511] as u32) << 16
            | (p[(i + 3) & 511] as u32) << 24;
        self.io.in_index += 4;
        v as i32
    }

    fn clear_out(&mut self) {
        self.io.out_count = 0;
        self.io.out_index = 0;
    }

    fn put_word(&mut self, d: u16) {
        let i = self.io.out_count as usize;
        self.io.output[i & 511] = d as u8;
        self.io.output[(i + 1) & 511] = (d >> 8) as u8;
    }

    fn write_byte(&mut self, d: u16) {
        self.put_word(d);
        self.io.out_count += 1;
    }

    fn write_word(&mut self, d: u16) {
        self.put_word(d);
        self.io.out_count += 2;
    }

    fn wait(&mut self, x: i8) {
        self.io.in_index = 0;
        self.vars.logic = x;
    }

    fn get_byte(&mut self) -> u8 {
        if self.io.out_count != 0 {
            let b = self.io.output[(self.io.out_index & 0x1ff) as usize];
            self.io.out_index += 1;
            if self.io.out_count == self.io.out_index {
                self.io.out_count = 0;
            }
            b
        } else {
            0xff
        }
    }

    fn set_byte(&mut self, byte: u8) {
        // clear pending read
        if self.io.out_index < self.io.out_count {
            self.io.out_index += 1;
            return;
        }

        if self.io.waiting4command {
            if self.io.half_command {
                self.io.command |= (byte as u16) << 8;
                self.io.in_index = 0;
                self.io.waiting4command = false;
                self.io.half_command = false;
                self.io.out_count = 0;
                self.io.out_index = 0;

                self.vars.logic = 0;

                match self.io.command {
                    0x0000 => self.io.in_count = 4,
                    0x0001 => self.io.in_count = 44,
                    0x0003 => self.io.in_count = 0,
                    0x0005 => self.io.in_count = 0,
                    0x0006 => self.io.in_count = 0,
                    0x0007 => self.io.in_count = 34,
                    0x0008 => self.io.in_count = 90,
                    0x0009 => self.io.in_count = 14,
                    0x000a => self.io.in_count = 6,
                    0x000b => self.io.in_count = 6,
                    0x000d => self.io.in_count = 42,
                    0x000e => self.io.in_count = 0,
                    0x000f => self.io.in_count = 46,
                    0x0010 => self.io.in_count = 36,
                    0x0011 => self.io.in_count = 8,
                    _ => self.io.waiting4command = true,
                }
            } else {
                self.io.command = byte as u16;
                self.io.half_command = true;
            }
        } else {
            self.io.parameters[(self.io.in_index & 511) as usize] = byte;
            self.io.in_index += 1;
        }

        if !self.io.waiting4command && self.io.in_count == self.io.in_index {
            // Actually execute the command
            self.io.waiting4command = true;
            self.io.out_index = 0;
            self.io.in_index = 0;

            match self.io.command {
                // 16-bit multiplication
                0x0000 => {
                    let multiplier = self.read_word() as i32;
                    let multiplicand = self.read_word() as i32;
                    let product = multiplicand.wrapping_mul(multiplier).wrapping_shl(1) >> 1;
                    self.clear_out();
                    self.write_word(product as u16);
                    self.write_word((product >> 16) as u16);
                }
                0x0001 => self.op01(), // single-player track projection
                0x0003 => self.op03(), // single-player selection
                0x0005 => self.op05(), // clear OAM
                0x0006 => self.op06(), // transfer OAM
                0x0007 => self.op07(), // single-player track turnoff projection
                0x0008 => self.op08(), // solid polygon projection
                0x0009 => self.op09(), // sprite projection
                0x000a => {
                    let _in1a = self.read_word();
                    let in2a = self.read_word() as u16;
                    let _in3a = self.read_word();
                    // DSP4_OP0A(in2a, &out2a, &out1a, &out4a, &out3a)
                    let out2a = OP0A_VALUES[((in2a & 0xf000) >> 12) as usize];
                    let out1a = OP0A_VALUES[((in2a & 0x0f00) >> 8) as usize];
                    let out4a = OP0A_VALUES[((in2a & 0x00f0) >> 4) as usize];
                    let out3a = OP0A_VALUES[(in2a & 0x000f) as usize];
                    self.clear_out();
                    self.write_word(out1a);
                    self.write_word(out2a);
                    self.write_word(out3a);
                    self.write_word(out4a);
                }
                // set OAM
                0x000b => {
                    let sp_x = self.read_word();
                    let sp_y = self.read_word();
                    let sp_attr = self.read_word();
                    let mut draw = true;
                    self.clear_out();
                    self.op0b(&mut draw, sp_x, sp_y, sp_attr, false, true);
                }
                0x000d => self.op0d(), // multi-player track projection
                0x000e => self.op0e(), // multi-player selection
                0x000f => self.op0f(), // single-player track projection with lighting
                0x0010 => self.op10(), // single-player track turnoff projection with lighting
                // unknown: horizontal mapping command
                0x0011 => {
                    let d = self.read_word() as i32;
                    let c = self.read_word() as i32;
                    let b = self.read_word() as i32;
                    let a = self.read_word() as i32;
                    let m = ((a * 0x0155 >> 2) & 0xf000)
                        | ((b * 0x0155 >> 6) & 0x0f00)
                        | ((c * 0x0155 >> 10) & 0x00f0)
                        | ((d * 0x0155 >> 14) & 0x000f);
                    self.clear_out();
                    self.write_word(m as u16);
                }
                _ => {}
            }
        }
    }

    // ---------------------------------------------------------------- shared pieces

    /// Read the 44/46-byte track-projection header shared by OP01/OP0D/OP0F.
    fn read_track_header(&mut self, xenv_sex78: bool) {
        self.vars.world_y = self.read_dword();
        self.vars.poly_bottom[0][0] = self.read_word();
        self.vars.poly_top[0][0] = self.read_word();
        self.vars.poly_cx[1][0] = self.read_word();
        self.vars.viewport_bottom = self.read_word();
        self.vars.world_x = self.read_dword();
        self.vars.poly_cx[0][0] = self.read_word();
        self.vars.poly_ptr[0][0] = self.read_word();
        self.vars.world_yofs = self.read_word();
        self.vars.world_dy = self.read_dword();
        self.vars.world_dx = self.read_dword();
        self.vars.distance = self.read_word();
        self.read_word(); // 0x0000
        self.vars.world_xenv = if xenv_sex78 {
            sex78(self.read_word() as i32)
        } else {
            self.read_dword()
        };
        self.vars.world_ddy = self.read_word();
        self.vars.world_ddx = self.read_word();
        self.vars.view_yofsenv = self.read_word();

        // initial (x,y,offset) at starting raster line
        let v = &mut self.vars;
        v.view_x1 = (v.world_x.wrapping_add(v.world_xenv) >> 16) as i16;
        v.view_y1 = (v.world_y >> 16) as i16;
        v.view_xofs1 = (v.world_x >> 16) as i16;
        v.view_yofs1 = v.world_yofs;
    }

    /// Read the turnoff-projection header shared by OP07/OP10.
    fn read_turnoff_header(&mut self) {
        self.vars.world_y = self.read_dword();
        self.vars.poly_bottom[0][0] = self.read_word();
        self.vars.poly_top[0][0] = self.read_word();
        self.vars.poly_cx[1][0] = self.read_word();
        self.vars.viewport_bottom = self.read_word();
        self.vars.world_x = self.read_dword();
        self.vars.poly_cx[0][0] = self.read_word();
        self.vars.poly_ptr[0][0] = self.read_word();
        self.vars.world_yofs = self.read_word();
        self.vars.distance = self.read_word();
        self.read_turnoff_step(true);

        let v = &mut self.vars;
        v.view_x1 = (v.world_x >> 16) as i16;
        v.view_y1 = (v.world_y >> 16) as i16;
        v.view_xofs1 = v.view_x1;
        v.view_yofs1 = v.world_yofs;
    }

    fn read_turnoff_step(&mut self, with_yofsenv: bool) {
        self.vars.view_y2 = self.read_word();
        let d = self.vars.distance as i32;
        self.vars.view_dy = m15(self.read_word() as i32, d) as i16;
        self.vars.view_x2 = self.read_word();
        self.vars.view_dx = m15(self.read_word() as i32, d) as i16;
        if with_yofsenv {
            self.vars.view_yofsenv = self.read_word();
        }
    }

    /// Projection of world points for OP01/OP0D (`turnoff`) and OP0F (no turnoff term),
    /// output of the 4 header words, and segment computation (from poly_raster when
    /// `from_raster`, else from view_y1).
    fn project_track(&mut self, turnoff: bool, from_raster: bool) {
        let v = &mut self.vars;
        let d = v.distance as i32;
        let xw = v.world_x.wrapping_add(v.world_xenv) >> 16;
        let mut x2 = m15(xw, d);
        if turnoff {
            x2 = x2.wrapping_add(m15(v.view_turnoff_x as i32, d));
        }
        v.view_x2 = x2 as i16;
        v.view_y2 = m15(v.world_y >> 16, d) as i16;
        v.view_xofs2 = v.view_x2;
        v.view_yofs2 =
            (m15(v.world_yofs as i32, d) + v.poly_bottom[0][0] as i32 - v.view_y2 as i32) as i16;
        let (vx2, wy, vy2) = (v.view_x2, (v.world_y >> 16) as u16, v.view_y2);

        self.clear_out();
        self.write_word(xw as u16);
        self.write_word(vx2 as u16);
        self.write_word(wy);
        self.write_word(vy2 as u16);

        self.compute_segments(from_raster);
    }

    fn compute_segments(&mut self, from_raster: bool) {
        let v = &mut self.vars;
        let base = if from_raster { v.poly_raster[0][0] } else { v.view_y1 };
        v.segments = (base as i32 - v.view_y2 as i32) as i16;

        // prevent overdraw
        if v.view_y2 >= v.poly_raster[0][0] {
            v.segments = 0;
        } else {
            v.poly_raster[0][0] = v.view_y2;
        }

        // don't draw outside the window
        if v.view_y2 < v.poly_top[0][0] {
            v.segments = 0;
            // flush remaining raster lines
            if v.view_y1 >= v.poly_top[0][0] {
                v.segments = (v.view_y1 as i32 - v.poly_top[0][0] as i32) as i16;
            }
        }

        let s = v.segments;
        self.write_word(s as u16);
    }

    /// Linear interpolation + rasterization of scroll values (all projection ops).
    fn rasterize_scroll(&mut self) {
        let v = &mut self.vars;
        let inv = dsp4_inverse(v.segments) as i32;
        let px_dx = (v.view_xofs2 as i32 - v.view_xofs1 as i32).wrapping_mul(inv).wrapping_shl(1);
        let py_dy = (v.view_yofs2 as i32 - v.view_yofs1 as i32).wrapping_mul(inv).wrapping_shl(1);

        let mut x_scroll = sex16(v.poly_cx[0][0] as i32 + v.view_xofs1 as i32);
        let mut y_scroll = sex16(
            -(v.viewport_bottom as i32) + v.view_yofs1 as i32 + v.view_yofsenv as i32
                + v.poly_cx[1][0] as i32
                - v.world_yofs as i32,
        );

        self.vars.lcv = 0;
        while self.vars.lcv < self.vars.segments {
            let ptr = self.vars.poly_ptr[0][0];
            self.write_word(ptr as u16);
            self.write_word((y_scroll.wrapping_add(0x8000) >> 16) as u16);
            self.write_word((x_scroll.wrapping_add(0x8000) >> 16) as u16);

            self.vars.poly_ptr[0][0] = ptr.wrapping_sub(4);
            x_scroll = x_scroll.wrapping_add(px_dx);
            y_scroll = y_scroll.wrapping_add(py_dy);
            self.vars.lcv = self.vars.lcv.wrapping_add(1);
        }
    }

    fn post_update_view(&mut self) {
        let v = &mut self.vars;
        v.view_x1 = v.view_x2;
        v.view_y1 = v.view_y2;
        v.view_xofs1 = v.view_xofs2;
        v.view_yofs1 = v.view_yofs2;
    }

    fn post_update_world(&mut self, turnoff: bool) {
        let v = &mut self.vars;
        v.world_dx = v.world_dx.wrapping_add(sex78(v.world_ddx as i32));
        v.world_dy = v.world_dy.wrapping_add(sex78(v.world_ddy as i32));
        v.world_x = v.world_x.wrapping_add(v.world_dx.wrapping_add(v.world_xenv));
        v.world_y = v.world_y.wrapping_add(v.world_dy);
        if turnoff {
            v.view_turnoff_x = v.view_turnoff_x.wrapping_add(v.view_turnoff_dx);
        }
    }

    fn read_turnoff_change(&mut self) {
        self.vars.distance = self.read_word();
        self.vars.view_turnoff_x = self.read_word();
        self.vars.view_turnoff_dx = self.read_word();
        let v = &mut self.vars;
        let t = m15(v.view_turnoff_x as i32, v.distance as i32);
        v.view_x1 = (v.view_x1 as i32 + t) as i16;
        v.view_xofs1 = (v.view_xofs1 as i32 + t) as i16;
        v.view_turnoff_x = v.view_turnoff_x.wrapping_add(v.view_turnoff_dx);
    }

    fn read_world_deltas(&mut self) {
        self.vars.world_ddy = self.read_word();
        self.vars.world_ddx = self.read_word();
        self.vars.view_yofsenv = self.read_word();
        self.vars.world_xenv = 0; // no envelope here
    }

    fn lighting(&mut self) {
        let distance = self.read_word() as i32;
        let color = self.read_word() as i32;
        // U1+B5+G5+R5
        let red = color & 0x1f;
        let green = (color >> 5) & 0x1f;
        let blue = (color >> 10) & 0x1f;
        // dynamic lighting
        let red = m15(red, distance) & 0x1f;
        let green = m15(green, distance) & 0x1f;
        let blue = m15(blue, distance) & 0x1f;
        let color = red | (green << 5) | (blue << 10);
        self.clear_out();
        self.write_word(color as u16);
    }

    // ---------------------------------------------------------------- ops

    fn op01(&mut self) {
        self.io.waiting4command = false;
        let mut st = match self.vars.logic {
            1..=3 => self.vars.logic,
            _ => 0,
        };
        loop {
            match st {
                0 => {
                    self.read_track_header(false);
                    self.vars.view_turnoff_x = 0;
                    self.vars.view_turnoff_dx = 0;
                    self.vars.poly_raster[0][0] = self.vars.poly_bottom[0][0];
                    st = TOP;
                }
                TOP => {
                    self.project_track(true, true);
                    if self.vars.segments != 0 {
                        self.rasterize_scroll();
                    }
                    self.post_update_view();
                    self.post_update_world(true);
                    self.io.in_count = 2;
                    self.wait(1);
                    return;
                }
                1 => {
                    self.vars.distance = self.read_word();
                    if self.vars.distance == -0x8000 {
                        break;
                    }
                    if self.vars.distance as u16 == 0x8001 {
                        self.io.in_count = 6;
                        self.wait(2);
                        return;
                    }
                    self.io.in_count = 6;
                    self.wait(3);
                    return;
                }
                2 => {
                    self.read_turnoff_change();
                    self.io.in_count = 2;
                    self.wait(1);
                    return;
                }
                _ => {
                    // 3
                    self.read_world_deltas();
                    st = TOP;
                }
            }
        }
        self.io.waiting4command = true;
    }

    fn op03(&mut self) {
        self.vars.oam_row_max = 33;
        self.vars.oam_row = [0; 32];
    }

    fn op05(&mut self) {
        self.vars.oam_index = 0;
        self.vars.oam_bits = 0;
        self.vars.oam_attr = [0; 16];
        self.vars.sprite_count = 0;
    }

    fn op06(&mut self) {
        self.clear_out();
        for n in 0..16 {
            let w = self.vars.oam_attr[n] as u16;
            self.put_word(w);
            self.io.out_count += 2;
        }
    }

    fn op07(&mut self) {
        self.io.waiting4command = false;
        let mut st = match self.vars.logic {
            1..=2 => self.vars.logic,
            _ => 0,
        };
        loop {
            match st {
                0 => {
                    self.read_turnoff_header();
                    self.vars.poly_raster[0][0] = self.vars.poly_bottom[0][0];
                    st = TOP;
                }
                TOP => {
                    self.turnoff_iteration();
                    if self.vars.segments != 0 {
                        self.rasterize_scroll();
                    }
                    self.post_update_view();
                    self.io.in_count = 2;
                    self.wait(1);
                    return;
                }
                1 => {
                    self.vars.distance = self.read_word();
                    if self.vars.distance == -0x8000 {
                        break;
                    }
                    self.io.in_count = 10;
                    self.wait(2);
                    return;
                }
                _ => {
                    // 2
                    self.read_turnoff_step(true);
                    st = TOP;
                }
            }
        }
        self.io.waiting4command = true;
    }

    /// OP07/OP10 iteration head: shaping, output of view_x2/view_y2, segments.
    fn turnoff_iteration(&mut self) {
        let v = &mut self.vars;
        v.view_x2 = v.view_x2.wrapping_add(v.view_dx);
        v.view_y2 = v.view_y2.wrapping_add(v.view_dy);
        v.view_xofs2 = v.view_x2;
        v.view_yofs2 = (m15(v.world_yofs as i32, v.distance as i32) + v.poly_bottom[0][0] as i32
            - v.view_y2 as i32) as i16;
        let (x2, y2) = (v.view_x2, v.view_y2);
        self.clear_out();
        self.write_word(x2 as u16);
        self.write_word(y2 as u16);
        self.compute_segments(false);
    }

    fn op08(&mut self) {
        self.io.waiting4command = false;
        let mut st = match self.vars.logic {
            1..=2 => self.vars.logic,
            _ => 0,
        };
        loop {
            match st {
                0 => {
                    self.op08_init();
                    st = TOP;
                }
                TOP => {
                    self.io.in_count = 2;
                    self.wait(1);
                    return;
                }
                1 => {
                    self.vars.distance = self.read_word();
                    if self.vars.distance == -0x8000 {
                        break;
                    }
                    self.io.in_count = 16;
                    self.wait(2);
                    return;
                }
                _ => {
                    // 2
                    self.op08_project();
                    st = TOP;
                }
            }
        }
        // unknown output
        self.clear_out();
        self.write_word(0);
        self.io.waiting4command = true;
    }

    fn op08_init(&mut self) {
        let rd4 = |s: &mut Self| [s.read_word(), s.read_word(), s.read_word(), s.read_word()];
        // clip values
        let r = rd4(self);
        self.vars.poly_clip_rt = [[r[0], r[1]], [r[2], r[3]]];
        let r = rd4(self);
        self.vars.poly_clip_lf = [[r[0], r[1]], [r[2], r[3]]];
        // unknown (constant)
        rd4(self);
        rd4(self);
        // polygon centering (left,right)
        let r = rd4(self);
        self.vars.poly_cx = [[r[0], r[1]], [r[2], r[3]]];
        // HDMA pointer locations
        let r = rd4(self);
        self.vars.poly_ptr = [[r[0], r[1]], [r[2], r[3]]];
        // starting raster line below the horizon
        let r = rd4(self);
        self.vars.poly_bottom = [[r[0], r[1]], [r[2], r[3]]];
        // top boundary line to clip
        let r = rd4(self);
        self.vars.poly_top = [[r[0], r[1]], [r[2], r[3]]];
        // unknown
        rd4(self);

        // look at guidelines for both polygon shapes
        self.vars.distance = self.read_word();
        let view_x0 = self.read_word();
        let view_y0 = self.read_word();
        let view_x1 = self.read_word();
        let view_y1 = self.read_word();

        // envelope shaping guidelines (one frame only)
        let env = rd4(self);

        let v = &mut self.vars;
        v.poly_start = [view_x0, view_x1];
        v.poly_raster = [[view_y0, view_y0], [view_y1, view_y1]];
        v.poly_plane = [v.distance, v.distance];

        // re-center coordinates
        let mut win_left = (v.poly_cx[0][0] as i32 - view_x0 as i32 + env[0] as i32) as i16;
        let mut win_right = (v.poly_cx[0][1] as i32 - view_x0 as i32 + env[1] as i32) as i16;

        // saturate offscreen data for polygon #1
        if win_left < v.poly_clip_lf[0][0] {
            win_left = v.poly_clip_lf[0][0];
        }
        if win_left > v.poly_clip_rt[0][0] {
            win_left = v.poly_clip_rt[0][0];
        }
        if win_right < v.poly_clip_lf[0][1] {
            win_right = v.poly_clip_lf[0][1];
        }
        if win_right > v.poly_clip_rt[0][1] {
            win_right = v.poly_clip_rt[0][1];
        }

        // initial output for polygon #1
        self.clear_out();
        self.write_byte(win_left as u16 & 0xff);
        self.write_byte(win_right as u16 & 0xff);
    }

    fn op08_project(&mut self) {
        let view_x = [self.read_word(), 0];
        let view_y = [self.read_word(), 0];
        let (mut view_x, mut view_y) = (view_x, view_y);
        view_x[1] = self.read_word();
        view_y[1] = self.read_word();
        let mut envelope = [[0i16; 2]; 2];
        envelope[0][0] = self.read_word();
        envelope[0][1] = self.read_word();
        envelope[1][0] = self.read_word();
        envelope[1][1] = self.read_word();

        // projection begins
        self.clear_out();

        for polygon in 0..2usize {
            let v = &mut self.vars;
            // # raster lines to draw
            v.segments = (v.poly_raster[polygon][0] as i32 - view_y[polygon] as i32) as i16;

            // prevent overdraw
            if v.segments > 0 {
                v.poly_raster[polygon][0] = view_y[polygon];
                v.poly_raster[polygon][1] = view_y[polygon];
            } else {
                v.segments = 0;
            }

            // don't draw outside the window
            if view_y[polygon] < v.poly_top[polygon][0] {
                v.segments = 0;
                // flush remaining raster lines
                if view_y[polygon] >= v.poly_top[polygon][0] {
                    v.segments = (view_y[polygon] as i32 - v.poly_top[polygon][0] as i32) as i16;
                }
            }

            let segments = v.segments;
            self.write_word(segments as u16);

            let mut poly = polygon;

            if segments != 0 {
                let v = &mut self.vars;
                // road turnoff selection
                if envelope[polygon][0] as u16 == 0xc001 || envelope[polygon][1] == 0x3fff {
                    poly = 1;
                }

                let inv = dsp4_inverse(segments) as i32;

                // left side of polygon
                let env00 = m15(envelope[polygon][0] as i32, v.poly_plane[poly] as i32) as i16;
                let env01 = m15(envelope[polygon][0] as i32, v.distance as i32) as i16;
                let x1_final = (view_x[poly] as i32 + env00 as i32) as i16;
                let x2_final = (v.poly_start[poly] as i32 + env01 as i32) as i16;
                let mut left_inc =
                    (x2_final as i32 - x1_final as i32).wrapping_mul(inv).wrapping_shl(1);
                if segments == 1 {
                    left_inc = left_inc.wrapping_neg();
                }

                // right side of polygon
                let env10 = m15(envelope[polygon][1] as i32, v.poly_plane[poly] as i32) as i16;
                let env11 = m15(envelope[polygon][1] as i32, v.distance as i32) as i16;
                let x1_final = (view_x[poly] as i32 + env10 as i32) as i16;
                let x2_final = (v.poly_start[poly] as i32 + env11 as i32) as i16;
                let mut right_inc =
                    (x2_final as i32 - x1_final as i32).wrapping_mul(inv).wrapping_shl(1);
                if segments == 1 {
                    right_inc = right_inc.wrapping_neg();
                }

                // update each point on the line
                let mut win_left = sex16(
                    v.poly_cx[polygon][0] as i32 - v.poly_start[poly] as i32 + env00 as i32,
                );
                let mut win_right = sex16(
                    v.poly_cx[polygon][1] as i32 - v.poly_start[poly] as i32 + env10 as i32,
                );

                // update distance drawn into world
                v.poly_plane[polygon] = v.distance;

                // rasterize line
                self.vars.lcv = 0;
                while self.vars.lcv < segments {
                    // project new coordinates
                    win_left = win_left.wrapping_add(left_inc);
                    win_right = win_right.wrapping_add(right_inc);

                    // grab integer portion, drop fraction (no rounding)
                    let mut x_left = (win_left >> 16) as i16;
                    let mut x_right = (win_right >> 16) as i16;

                    let v = &self.vars;
                    // saturate offscreen data
                    if x_left < v.poly_clip_lf[polygon][0] {
                        x_left = v.poly_clip_lf[polygon][0];
                    }
                    if x_left > v.poly_clip_rt[polygon][0] {
                        x_left = v.poly_clip_rt[polygon][0];
                    }
                    if x_right < v.poly_clip_lf[polygon][1] {
                        x_right = v.poly_clip_lf[polygon][1];
                    }
                    if x_right > v.poly_clip_rt[polygon][1] {
                        x_right = v.poly_clip_rt[polygon][1];
                    }

                    let ptr = v.poly_ptr[polygon][0];
                    self.write_word(ptr as u16);
                    self.write_byte(x_left as u16 & 0xff);
                    self.write_byte(x_right as u16 & 0xff);

                    // update memory pointers
                    let v = &mut self.vars;
                    v.poly_ptr[polygon][0] = v.poly_ptr[polygon][0].wrapping_sub(4);
                    v.poly_ptr[polygon][1] = v.poly_ptr[polygon][1].wrapping_sub(4);
                    v.lcv = v.lcv.wrapping_add(1);
                }
            }

            // new projection spot to continue rasterizing from
            self.vars.poly_start[polygon] = view_x[poly];
        }
    }

    fn op09(&mut self) {
        const SPRITE: i8 = 101; // after sprite identification
        const TILE: i8 = 102; // inner loop head
        self.io.waiting4command = false;
        let mut st = match self.vars.logic {
            1..=6 => self.vars.logic,
            _ => 0,
        };
        loop {
            match st {
                0 => {
                    // grab screen information
                    self.vars.viewport_cx = self.read_word();
                    self.vars.viewport_cy = self.read_word();
                    self.read_word(); // 0x0000
                    self.vars.viewport_left = self.read_word();
                    self.vars.viewport_right = self.read_word();
                    self.vars.viewport_top = self.read_word();
                    self.vars.viewport_bottom = self.read_word();

                    let v = &mut self.vars;
                    v.poly_bottom[0][0] = v.viewport_bottom.wrapping_sub(v.viewport_cy);
                    v.poly_raster[0][0] = 0x100;
                    st = TOP;
                }
                TOP => {
                    // check for new sprites
                    self.io.in_count = 4;
                    self.wait(1);
                    return;
                }
                1 => {
                    // raster overdraw check
                    self.vars.raster = self.read_word();
                    let v = &mut self.vars;
                    if v.raster < v.poly_raster[0][0] {
                        v.sprite_clipy = (v.viewport_bottom as i32
                            - (v.poly_bottom[0][0] as i32 - v.raster as i32))
                            as i16;
                        v.poly_raster[0][0] = v.raster;
                    }

                    // identify sprite
                    self.vars.distance = self.read_word();
                    if self.vars.distance == -0x8000 {
                        break; // terminate
                    }
                    if self.vars.distance == 0x0000 {
                        st = TOP; // no sprite
                        continue;
                    }
                    if self.vars.distance as u16 == 0x9000 {
                        // vehicle sprite
                        self.io.in_count = 14;
                        self.wait(2);
                    } else {
                        // terrain sprite
                        self.io.in_count = 10;
                        self.wait(4);
                    }
                    return;
                }
                2 => {
                    // filter inputs
                    let energy = self.read_word() as u16 as i32;
                    let impact_back = self.read_word() as i32;
                    let car_back = self.read_word() as i32;
                    let impact_left = self.read_word() as i32;
                    let car_left = self.read_word() as i32;
                    self.vars.distance = self.read_word();
                    let car_right = self.read_word() as i32;

                    // calculate car's world (x,y) values
                    let mut world_spx = (car_right - car_left) as i16;
                    let mut world_spy = car_back as i16;

                    // add in collision vector [needs bit-twiddling]
                    world_spx = (world_spx as i32 - (energy.wrapping_mul(impact_left - car_left) >> 16)) as i16;
                    world_spy = (world_spy as i32 - (energy.wrapping_mul(car_back - impact_back) >> 16)) as i16;

                    let v = &mut self.vars;
                    // perspective correction for world (x,y)
                    let view_spx = m15(world_spx as i32, v.distance as i32) as i16;
                    let view_spy = m15(world_spy as i32, v.distance as i32) as i16;

                    // convert to screen values
                    v.sprite_x = v.viewport_cx.wrapping_add(view_spx);
                    v.sprite_y = (v.viewport_bottom as i32
                        - (v.poly_bottom[0][0] as i32 - view_spy as i32))
                        as i16;

                    // make the car's (x)-coordinate available
                    self.clear_out();
                    self.write_word(world_spx as u16);

                    // grab a few remaining vehicle values
                    self.io.in_count = 4;
                    self.wait(3);
                    return;
                }
                3 => {
                    // add vertical lift factor
                    let lift = self.read_word();
                    self.vars.sprite_y = self.vars.sprite_y.wrapping_add(lift);
                    st = SPRITE;
                }
                4 => {
                    // sort loop inputs
                    self.vars.poly_cx[0][0] = self.read_word();
                    self.vars.poly_raster[0][1] = self.read_word();
                    let world_spx = self.read_word() as i32;
                    let world_spy = self.read_word() as i32;

                    let v = &mut self.vars;
                    // compute base raster line from the bottom
                    v.segments = v.poly_bottom[0][0].wrapping_sub(v.raster);

                    // perspective correction for world (x,y)
                    let view_spx = m15(world_spx, v.distance as i32) as i16;
                    let view_spy = m15(world_spy, v.distance as i32) as i16;

                    // convert to screen values
                    v.sprite_x = (v.viewport_cx as i32 + view_spx as i32 - v.poly_cx[0][0] as i32) as i16;
                    v.sprite_y =
                        (v.viewport_bottom as i32 - v.segments as i32 + view_spy as i32) as i16;
                    st = SPRITE;
                }
                SPRITE => {
                    // default sprite size: 16x16
                    self.vars.sprite_size = true;
                    self.vars.sprite_attr = self.read_word();
                    st = TILE;
                }
                TILE => {
                    self.io.in_count = 2;
                    self.wait(5);
                    return;
                }
                5 => {
                    // opcode termination
                    self.vars.raster = self.read_word();
                    if self.vars.raster == -0x8000 {
                        break; // terminate
                    }

                    // stop code
                    if self.vars.raster == 0x0000 && !self.vars.sprite_size {
                        st = TOP;
                        continue;
                    }

                    // toggle sprite size
                    if self.vars.raster == 0x0000 {
                        self.vars.sprite_size = !self.vars.sprite_size;
                        st = TILE;
                        continue;
                    }

                    // check for valid sprite header
                    let header = (self.vars.raster as u16) >> 8;
                    if !matches!(header, 0x20 | 0x2e | 0x40 | 0x60 | 0xa0 | 0xc0 | 0xe0) {
                        st = TOP;
                        continue;
                    }

                    // read in rest of sprite data
                    self.io.in_count = 4;
                    self.wait(6);
                    return;
                }
                _ => {
                    // 6
                    let mut draw = true;

                    // sprite deltas
                    let sp_dattr = self.vars.raster;
                    let sp_dy = self.read_word();
                    let sp_dx = self.read_word();

                    let v = &self.vars;
                    // update coordinates to screen space
                    let sp_x = v.sprite_x.wrapping_add(sp_dx);
                    let sp_y = v.sprite_y.wrapping_add(sp_dy);

                    // update sprite nametable/attribute information
                    let sp_attr = v.sprite_attr.wrapping_add(sp_dattr);

                    // allow partially visibile tiles
                    let pixels: i32 = if v.sprite_size { 15 } else { 7 };

                    let (x, y) = (sp_x as i32, sp_y as i32);
                    let clipy = v.sprite_clipy as i32;
                    let (left, right) = (v.viewport_left as i32, v.viewport_right as i32);
                    let (top, bottom) = (v.viewport_top as i32, v.viewport_bottom as i32);
                    let size = v.sprite_size;
                    let sprite_clipy = v.sprite_clipy;

                    self.clear_out();

                    // transparent tile to clip off parts of a sprite (overdraw)
                    if clipy - pixels <= y
                        && y <= clipy
                        && x >= left - pixels
                        && x <= right
                        && clipy >= top - pixels
                        && clipy <= bottom
                    {
                        self.op0b(&mut draw, sp_x, sprite_clipy, 0x00ee, size, false);
                    }

                    // normal sprite tile
                    if x >= left - pixels && x <= right && y >= top - pixels && y <= bottom && y <= clipy {
                        self.op0b(&mut draw, sp_x, sp_y, sp_attr, size, false);
                    }

                    // no following OAM data
                    self.op0b(&mut draw, 0, 0x0100, 0, false, true);
                    st = TILE;
                }
            }
        }
        self.io.waiting4command = true;
    }

    fn op0b(&mut self, draw: &mut bool, sp_x: i16, sp_y: i16, sp_attr: i16, size: bool, stop: bool) {
        // align to nearest 8-pixel row
        let row1 = ((sp_y >> 3) & 0x1f) as usize;
        let row2 = (row1 + 1) & 0x1f;

        let v = &mut self.vars;
        // check boundaries
        if !((sp_y < 0) || ((sp_y & 0x01ff) < 0x00eb)) {
            *draw = false;
        }
        if size {
            if v.oam_row[row1] as i32 + 1 >= v.oam_row_max as i32 {
                *draw = false;
            }
            if v.oam_row[row2] as i32 + 1 >= v.oam_row_max as i32 {
                *draw = false;
            }
        } else if v.oam_row[row1] >= v.oam_row_max {
            *draw = false;
        }

        // emulator fail-safe (unknown if this really exists)
        if v.sprite_count >= 128 {
            *draw = false;
        }

        if *draw {
            // Row tiles
            if size {
                v.oam_row[row1] = v.oam_row[row1].wrapping_add(2);
                v.oam_row[row2] = v.oam_row[row2].wrapping_add(2);
            } else {
                v.oam_row[row1] = v.oam_row[row1].wrapping_add(1);
            }

            // yield OAM output
            self.write_word(1);

            // pack OAM data: x,y,name,attr
            self.write_byte(sp_x as u16 & 0xff);
            self.write_byte(sp_y as u16 & 0xff);
            self.write_word(sp_attr as u16);

            let v = &mut self.vars;
            v.sprite_count = v.sprite_count.wrapping_add(1);

            // OAM: size,msb data
            let idx = (v.oam_index as usize) & 15;
            let offscreen = (sp_x < 0 || sp_x > 255) as i32;
            v.oam_attr[idx] |= (offscreen << (v.oam_bits as u32 & 31)) as i16;
            v.oam_bits = v.oam_bits.wrapping_add(1);

            v.oam_attr[idx] |= ((size as i32) << (v.oam_bits as u32 & 31)) as i16;
            v.oam_bits = v.oam_bits.wrapping_add(1);

            // move to next byte in buffer
            if v.oam_bits == 16 {
                v.oam_bits = 0;
                v.oam_index = v.oam_index.wrapping_add(1);
            }
        } else if stop {
            // yield no OAM output
            self.write_word(0);
        }
    }

    fn op0d(&mut self) {
        self.io.waiting4command = false;
        let mut st = match self.vars.logic {
            1..=2 => self.vars.logic,
            _ => 0,
        };
        loop {
            match st {
                0 => {
                    self.read_track_header(true);
                    self.vars.poly_raster[0][0] = self.vars.poly_bottom[0][0];
                    st = TOP;
                }
                TOP => {
                    self.project_track(true, false);
                    if self.vars.segments != 0 {
                        self.rasterize_scroll();
                    }
                    self.post_update_view();
                    self.post_update_world(false);
                    self.io.in_count = 2;
                    self.wait(1);
                    return;
                }
                1 => {
                    self.vars.distance = self.read_word();
                    if self.vars.distance == -0x8000 {
                        break;
                    }
                    self.io.in_count = 6;
                    self.wait(2);
                    return;
                }
                _ => {
                    self.read_world_deltas();
                    st = TOP;
                }
            }
        }
        self.io.waiting4command = true;
    }

    fn op0e(&mut self) {
        self.vars.oam_row_max = 16;
        self.vars.oam_row = [0; 32];
    }

    fn op0f(&mut self) {
        const LIGHT: i8 = 101; // lighting for-loop condition
        const POST: i8 = 102; // post-update
        self.io.waiting4command = false;
        let mut st = match self.vars.logic {
            1..=4 => self.vars.logic,
            _ => 0,
        };
        loop {
            match st {
                0 => {
                    self.read_word(); // 0x0000
                    self.read_track_header(false);
                    self.vars.view_turnoff_x = 0;
                    self.vars.view_turnoff_dx = 0;
                    self.vars.poly_raster[0][0] = self.vars.poly_bottom[0][0];
                    st = TOP;
                }
                TOP => {
                    self.project_track(false, true);
                    if self.vars.segments != 0 {
                        self.vars.lcv = 0;
                        st = LIGHT;
                    } else {
                        st = POST;
                    }
                }
                LIGHT => {
                    if self.vars.lcv < 4 {
                        // grab inputs
                        self.io.in_count = 4;
                        self.wait(1);
                        return;
                    }
                    self.rasterize_scroll();
                    st = POST;
                }
                1 => {
                    self.lighting();
                    self.vars.lcv = self.vars.lcv.wrapping_add(1);
                    st = LIGHT;
                }
                POST => {
                    self.post_update_view();
                    self.post_update_world(true);
                    self.io.in_count = 2;
                    self.wait(2);
                    return;
                }
                2 => {
                    self.vars.distance = self.read_word();
                    if self.vars.distance == -0x8000 {
                        break;
                    }
                    if self.vars.distance as u16 == 0x8001 {
                        // road splice
                        self.io.in_count = 6;
                        self.wait(3);
                        return;
                    }
                    self.io.in_count = 6;
                    self.wait(4);
                    return;
                }
                3 => {
                    self.read_turnoff_change();
                    self.io.in_count = 2;
                    self.wait(2);
                    return;
                }
                _ => {
                    // 4
                    self.read_world_deltas();
                    st = TOP;
                }
            }
        }
        self.io.waiting4command = true;
    }

    fn op10(&mut self) {
        const LIGHT: i8 = 101;
        const POST: i8 = 102;
        self.io.waiting4command = false;
        let mut st = match self.vars.logic {
            1..=3 => self.vars.logic,
            _ => 0,
        };
        loop {
            match st {
                0 => {
                    self.read_word(); // 0x0000
                    self.read_turnoff_header();
                    self.vars.poly_raster[0][0] = self.vars.poly_bottom[0][0];
                    st = TOP;
                }
                TOP => {
                    self.turnoff_iteration();
                    if self.vars.segments != 0 {
                        self.vars.lcv = 0;
                        st = LIGHT;
                    } else {
                        st = POST;
                    }
                }
                LIGHT => {
                    if self.vars.lcv < 4 {
                        self.io.in_count = 4;
                        self.wait(1);
                        return;
                    }
                    if self.vars.segments != 0 {
                        self.rasterize_scroll();
                    }
                    st = POST;
                }
                1 => {
                    self.lighting();
                    self.vars.lcv = self.vars.lcv.wrapping_add(1);
                    st = LIGHT;
                }
                POST => {
                    self.post_update_view();
                    self.io.in_count = 2;
                    self.wait(2);
                    return;
                }
                2 => {
                    self.vars.distance = self.read_word();
                    if self.vars.distance == -0x8000 {
                        break;
                    }
                    self.io.in_count = 10;
                    self.wait(3);
                    return;
                }
                _ => {
                    // 3
                    self.read_turnoff_step(false);
                    st = TOP;
                }
            }
        }
        self.io.waiting4command = true;
    }
}

impl Dsp4 {
    /// bsnes `DSP4::serialize` (save-state layout of C++ bsnes v115; the C types of dsp4emu.h).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        fn i16s(s: &mut savestate::bsnes::Stream, a: &mut [i16]) {
            for v in a.iter_mut() {
                s.u16(v);
            }
        }
        let io = &mut self.io;
        s.bool(&mut io.waiting4command); //bool8
        s.bool(&mut io.half_command); //bool8
        s.u16(&mut io.command);
        for v in [&mut io.in_count, &mut io.in_index, &mut io.out_count, &mut io.out_index] {
            s.u32(v);
        }
        s.bytes(&mut io.parameters);
        s.bytes(&mut io.output);

        let v = &mut self.vars;
        s.u8(&mut v.logic);
        for x in [&mut v.lcv, &mut v.distance, &mut v.raster, &mut v.segments] {
            s.u16(x);
        }
        for x in [&mut v.world_x, &mut v.world_y, &mut v.world_dx, &mut v.world_dy] {
            s.u32(x);
        }
        s.u16(&mut v.world_ddx);
        s.u16(&mut v.world_ddy);
        s.u32(&mut v.world_xenv);
        for x in [
            &mut v.world_yofs, &mut v.view_x1, &mut v.view_y1, &mut v.view_x2, &mut v.view_y2, &mut v.view_dx,
            &mut v.view_dy, &mut v.view_xofs1, &mut v.view_yofs1, &mut v.view_xofs2, &mut v.view_yofs2,
            &mut v.view_yofsenv, &mut v.view_turnoff_x, &mut v.view_turnoff_dx, &mut v.viewport_cx,
            &mut v.viewport_cy, &mut v.viewport_left, &mut v.viewport_right, &mut v.viewport_top,
            &mut v.viewport_bottom, &mut v.sprite_x, &mut v.sprite_y, &mut v.sprite_attr,
        ] {
            s.u16(x);
        }
        s.bool(&mut v.sprite_size); //bool8
        s.u16(&mut v.sprite_clipy);
        s.u16(&mut v.sprite_count);

        for a in [&mut v.poly_clip_lf, &mut v.poly_clip_rt, &mut v.poly_ptr, &mut v.poly_raster, &mut v.poly_top, &mut v.poly_bottom, &mut v.poly_cx] {
            i16s(s, &mut a[0]);
            i16s(s, &mut a[1]);
        }
        i16s(s, &mut v.poly_start);
        i16s(s, &mut v.poly_plane);
        i16s(s, &mut v.oam_attr);
        s.u16(&mut v.oam_index);
        s.u16(&mut v.oam_bits);
        s.u16(&mut v.oam_row_max);
        i16s(s, &mut v.oam_row);
    }
}
