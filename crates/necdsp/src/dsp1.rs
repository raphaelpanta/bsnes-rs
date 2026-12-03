//! DSP-1/DSP-1B high-level emulation (port of bsnes `sfc/coprocessor/dsp1`,
//! itself based on research by Overload, The Dumper, Neviksti and Andreas Naive).
//!
//! All C `int` arithmetic is reproduced with 32-bit wrapping operations and
//! explicit `int16` truncations where the C code assigns to `int16`.

use crate::tables::{DSP1_DATA_ROM, DSP1_MUL_TABLE, DSP1_SIN_TABLE};

// SR flags (upper byte of the 16-bit status register)
const DRC: u8 = 0x04;
const DRS: u8 = 0x10;
const RQM: u8 = 0x80;

const WAIT_COMMAND: u32 = 0;
const READ_DATA: u32 = 1;
const WRITE_DATA: u32 = 2;

const MAX_READS: usize = 7;
const MAX_WRITES: usize = 1024;

const MAX_AZS_EXP: [i16; 16] = [
    0x38b4, 0x38b7, 0x38ba, 0x38be, 0x38c0, 0x38c4, 0x38c7, 0x38ca, 0x38ce, 0x38d0, 0x38d4,
    0x38d7, 0x38da, 0x38dd, 0x38e0, 0x38e4,
];

/// RAM variables shared between commands.
#[derive(savestate::Serializable, Debug, Clone, Copy, Default)]
pub struct SharedData {
    pub matrix_a: [[i16; 3]; 3],
    pub matrix_b: [[i16; 3]; 3],
    pub matrix_c: [[i16; 3]; 3],
    pub centre_x: i16,
    pub centre_y: i16,
    pub centre_z: i16,
    pub centre_z_c: i16,
    pub centre_z_e: i16,
    pub v_offset: i16,
    pub les: i16,
    pub c_les: i16,
    pub e_les: i16,
    pub sin_aas: i16,
    pub cos_aas: i16,
    pub sin_azs: i16,
    pub cos_azs: i16,
    pub sin_azs_c: i16, // SinAZS (clipped)
    pub cos_azs_c: i16, // CosAZS (clipped)
    pub sec_azs_c1: i16,
    pub sec_azs_e1: i16,
    pub sec_azs_c2: i16,
    pub sec_azs_e2: i16,
    pub nx: i16,
    pub ny: i16,
    pub nz: i16,
    pub gx: i16,
    pub gy: i16,
    pub gz: i16,
    pub hx: i16,
    pub hy: i16,
    pub vx: i16,
    pub vy: i16,
    pub vz: i16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cmd {
    MemoryTest,
    MemoryDump,
    MemorySize,
    Multiply,
    Multiply2,
    Inverse,
    Triangle,
    Radius,
    Range,
    Range2,
    Distance,
    Rotate,
    Polar,
    AttitudeA,
    AttitudeB,
    AttitudeC,
    ObjectiveA,
    ObjectiveB,
    ObjectiveC,
    SubjectiveA,
    SubjectiveB,
    SubjectiveC,
    ScalarA,
    ScalarB,
    ScalarC,
    Gyrate,
    Parameter,
    Raster,
    Target,
    Project,
}

use Cmd::*;

/// (callback, reads, writes) — follows Overload's docs (bsnes `mCommandTable`).
const COMMAND_TABLE: [(Option<Cmd>, usize, usize); 0x40] = [
    (Some(Multiply), 2, 1),      // 0x00
    (Some(AttitudeA), 4, 0),     // 0x01
    (Some(Parameter), 7, 4),     // 0x02
    (Some(SubjectiveA), 3, 3),   // 0x03
    (Some(Triangle), 2, 2),      // 0x04
    (Some(AttitudeA), 4, 0),     // 0x01
    (Some(Project), 3, 3),       // 0x06
    (Some(MemoryTest), 1, 1),    // 0x0f
    (Some(Radius), 3, 2),        // 0x08
    (Some(ObjectiveA), 3, 3),    // 0x0d
    (Some(Raster), 1, 4),        // 0x0a (continuous mode)
    (Some(ScalarA), 3, 1),       // 0x0b
    (Some(Rotate), 3, 2),        // 0x0c
    (Some(ObjectiveA), 3, 3),    // 0x0d
    (Some(Target), 2, 2),        // 0x0e
    (Some(MemoryTest), 1, 1),    // 0x0f
    (Some(Inverse), 2, 2),       // 0x10
    (Some(AttitudeB), 4, 0),     // 0x11
    (Some(Parameter), 7, 4),     // 0x02
    (Some(SubjectiveB), 3, 3),   // 0x13
    (Some(Gyrate), 6, 3),        // 0x14
    (Some(AttitudeB), 4, 0),     // 0x11
    (Some(Project), 3, 3),       // 0x06
    (Some(MemoryDump), 1, 1024), // 0x1f
    (Some(Range), 4, 1),         // 0x18
    (Some(ObjectiveB), 3, 3),    // 0x1d
    (None, 0, 0),                // 0x1a; the chip freezes
    (Some(ScalarB), 3, 1),       // 0x1b
    (Some(Polar), 6, 3),         // 0x1c
    (Some(ObjectiveB), 3, 3),    // 0x1d
    (Some(Target), 2, 2),        // 0x0e
    (Some(MemoryDump), 1, 1024), // 0x1f
    (Some(Multiply2), 2, 1),     // 0x20
    (Some(AttitudeC), 4, 0),     // 0x21
    (Some(Parameter), 7, 4),     // 0x02
    (Some(SubjectiveC), 3, 3),   // 0x23
    (Some(Triangle), 2, 2),      // 0x04
    (Some(AttitudeC), 4, 0),     // 0x21
    (Some(Project), 3, 3),       // 0x06
    (Some(MemorySize), 1, 1),    // 0x2f
    (Some(Distance), 3, 1),      // 0x28
    (Some(ObjectiveC), 3, 3),    // 0x2d
    (None, 0, 0),                // 0x1a; the chip freezes
    (Some(ScalarC), 3, 1),       // 0x2b
    (Some(Rotate), 3, 2),        // 0x0c
    (Some(ObjectiveC), 3, 3),    // 0x2d
    (Some(Target), 2, 2),        // 0x0e
    (Some(MemorySize), 1, 1),    // 0x2f
    (Some(Inverse), 2, 2),       // 0x10
    (Some(AttitudeA), 4, 0),     // 0x01
    (Some(Parameter), 7, 4),     // 0x02
    (Some(SubjectiveA), 3, 3),   // 0x03
    (Some(Gyrate), 6, 3),        // 0x14
    (Some(AttitudeA), 4, 0),     // 0x01
    (Some(Project), 3, 3),       // 0x06
    (Some(MemoryDump), 1, 1024), // 0x1f
    (Some(Range2), 4, 1),        // 0x38
    (Some(ObjectiveA), 3, 3),    // 0x0d
    (None, 0, 0),                // 0x1a; the chip freezes
    (Some(ScalarA), 3, 1),       // 0x0b
    (Some(Polar), 6, 3),         // 0x1c
    (Some(ObjectiveA), 3, 3),    // 0x0d
    (Some(Target), 2, 2),        // 0x0e
    (Some(MemoryDump), 1, 1024), // 0x1f
];

// ---------------------------------------------------------------------------
// arithmetic helpers (C int semantics)

/// `a * b >> 15` in C int arithmetic.
#[inline]
fn m15(a: i32, b: i32) -> i32 {
    a.wrapping_mul(b) >> 15
}

/// DataRom[index] promoted to int. Out-of-range indices (undefined behaviour in
/// the C++ code) read as 0, matching the zero entries at the start of the table.
#[inline]
fn rom(index: i32) -> i32 {
    if (0..1024).contains(&index) {
        DSP1_DATA_ROM[index as usize] as i32
    } else {
        0
    }
}

fn sin(angle: i16) -> i16 {
    if angle < 0 {
        if angle == -32768 {
            return 0;
        }
        return sin(-angle).wrapping_neg();
    }
    let a = angle as i32;
    let mut s = DSP1_SIN_TABLE[(a >> 8) as usize] as i32
        + m15(DSP1_MUL_TABLE[(a & 0xff) as usize] as i32, DSP1_SIN_TABLE[(0x40 + (a >> 8)) as usize] as i32);
    if s > 32767 {
        s = 32767;
    }
    s as i16
}

fn cos(angle: i16) -> i16 {
    let mut angle = angle;
    if angle < 0 {
        if angle == -32768 {
            return -32768;
        }
        angle = -angle;
    }
    let a = angle as i32;
    let mut s = DSP1_SIN_TABLE[(0x40 + (a >> 8)) as usize] as i32
        - m15(DSP1_MUL_TABLE[(a & 0xff) as usize] as i32, DSP1_SIN_TABLE[(a >> 8) as usize] as i32);
    if s < -32768 {
        s = -32767;
    }
    s as i16
}

/// iCoefficient*2^iExponent = 1/(Coefficient*2^Exponent)
fn inverse(coefficient: i16, exponent: i16, i_coefficient: &mut i16, i_exponent: &mut i16) {
    let mut coefficient = coefficient;
    let mut exponent = exponent;
    // Step One: Division by Zero
    if coefficient == 0x0000 {
        *i_coefficient = 0x7fff;
        *i_exponent = 0x002f;
    } else {
        let mut sign: i16 = 1;

        // Step Two: Remove Sign
        if coefficient < 0 {
            if coefficient < -32767 {
                coefficient = -32767;
            }
            coefficient = -coefficient;
            sign = -1;
        }

        // Step Three: Normalize
        while coefficient < 0x4000 {
            coefficient <<= 1;
            exponent = exponent.wrapping_sub(1);
        }

        // Step Four: Special Case
        if coefficient == 0x4000 {
            if sign == 1 {
                *i_coefficient = 0x7fff;
            } else {
                *i_coefficient = -0x4000;
                exponent = exponent.wrapping_sub(1);
            }
        } else {
            // Step Five: Initial Guess
            let c = coefficient as i32;
            let mut i = rom(((c - 0x4000) >> 7) + 0x0065) as i16 as i32;

            // Step Six: Iterate Newton's Method
            i = ((i + ((-i).wrapping_mul(m15(c, i)) >> 15)) << 1) as i16 as i32;
            i = ((i + ((-i).wrapping_mul(m15(c, i)) >> 15)) << 1) as i16 as i32;

            *i_coefficient = (i * sign as i32) as i16;
        }

        *i_exponent = (1 - exponent as i32) as i16;
    }
}

fn denormalize_and_clip(c: i16, e: i16) -> i16 {
    if e > 0 {
        if c > 0 {
            return 32767;
        } else if c < 0 {
            return -32767;
        }
    } else if e < 0 {
        return m15(c as i32, rom(0x0031 + e as i32)) as i16;
    }
    c
}

/// Normalize `m` to Coefficient*2^Exponent (|Coefficient| >= 1/2). `exponent -= e`.
fn normalize(m: i16, coefficient: &mut i16, exponent: &mut i16) {
    let mut i: i16 = 0x4000;
    let mut e: i16 = 0;

    if m < 0 {
        while (m & i) != 0 && i != 0 {
            i >>= 1;
            e += 1;
        }
    } else {
        while (m & i) == 0 && i != 0 {
            i >>= 1;
            e += 1;
        }
    }

    if e > 0 {
        *coefficient = ((m as i32).wrapping_mul(rom(0x21 + e as i32)) << 1) as i16;
    } else {
        *coefficient = m;
    }

    *exponent = exponent.wrapping_sub(e);
}

/// Same as `normalize` but with an int32 input. `exponent = e`.
fn normalize_double(product: i32, coefficient: &mut i16, exponent: &mut i16) {
    let n = (product & 0x7fff) as i16;
    let m = (product >> 15) as i16;
    let mut i: i16 = 0x4000;
    let mut e: i16 = 0;

    if m < 0 {
        while (m & i) != 0 && i != 0 {
            i >>= 1;
            e += 1;
        }
    } else {
        while (m & i) == 0 && i != 0 {
            i >>= 1;
            e += 1;
        }
    }

    if e > 0 {
        *coefficient = ((m as i32).wrapping_mul(rom(0x0021 + e as i32)) << 1) as i16;

        if e < 15 {
            *coefficient =
                (*coefficient as i32).wrapping_add(m15(n as i32, rom(0x0040 - e as i32))) as i16;
        } else {
            i = 0x4000;

            if m < 0 {
                while (n & i) != 0 && i != 0 {
                    i >>= 1;
                    e += 1;
                }
            } else {
                while (n & i) == 0 && i != 0 {
                    i >>= 1;
                    e += 1;
                }
            }

            if e > 15 {
                *coefficient = ((n as i32).wrapping_mul(rom(0x0012 + e as i32)) << 1) as i16;
            } else {
                *coefficient = (*coefficient as i32).wrapping_add(n as i32) as i16;
            }
        }
    } else {
        *coefficient = m;
    }

    *exponent = e;
}

fn shift_r(c: i16, e: i16) -> i16 {
    m15(c as i32, rom(0x0031 + e as i32)) as i16
}

// ---------------------------------------------------------------------------

/// DSP-1 HLE state machine (bsnes `Dsp1` + `DSP1` wrapper).
#[derive(savestate::Serializable, Debug, Clone)]
pub struct Dsp1 {
    pub shared: SharedData,
    sr: u8,
    sr_low_byte_access: i32,
    dr: u16,
    fsm_major_state: u32,
    command: u8,
    data_counter: u8,
    read_buffer: [i16; MAX_READS],
    write_buffer: Box<[i16; MAX_WRITES]>,
    freeze: bool,
}

impl Default for Dsp1 {
    fn default() -> Self {
        Self::new()
    }
}

impl Dsp1 {
    pub fn new() -> Self {
        let mut s = Self {
            shared: SharedData::default(),
            sr: 0,
            sr_low_byte_access: 0,
            dr: 0,
            fsm_major_state: WAIT_COMMAND,
            command: 0,
            data_counter: 0,
            read_buffer: [0; MAX_READS],
            write_buffer: Box::new([0; MAX_WRITES]),
            freeze: false,
        };
        s.reset();
        s
    }

    /// bsnes `DSP1::power()` → `Dsp1::reset()`.
    pub fn power(&mut self) {
        self.reset();
    }

    fn reset(&mut self) {
        self.sr = DRC | RQM;
        self.sr_low_byte_access = 0;
        self.dr = 0x0080; // Only a supposition. Is this correct?
        self.freeze = false;
        self.fsm_major_state = WAIT_COMMAND;
        self.shared = SharedData::default(); // another supposition
    }

    /// Address bit 0 (of the bus-reduced address) selects SR (1) / DR (0).
    pub fn read(&mut self, address: u32, _data: u8) -> u8 {
        if address & 1 != 0 {
            self.get_sr()
        } else {
            self.get_dr()
        }
    }

    pub fn write(&mut self, address: u32, data: u8) {
        if address & 1 != 0 {
        } else {
            self.set_dr(data)
        }
    }

    /// Return the status register's high byte. Like bsnes, every other read returns 0.
    pub fn get_sr(&mut self) -> u8 {
        self.sr_low_byte_access = !self.sr_low_byte_access;
        if self.sr_low_byte_access != 0 {
            0
        } else {
            self.sr
        }
    }

    pub fn get_dr(&mut self) -> u8 {
        // bsnes leaves the output uninitialised when RQM is clear (frozen); we return 0.
        let mut o = 0u8;
        self.fsm_step(true, &mut o);
        o
    }

    pub fn set_dr(&mut self, data: u8) {
        let mut d = data;
        self.fsm_step(false, &mut d);
    }

    fn fsm_step(&mut self, read: bool, data: &mut u8) {
        if self.sr & RQM == 0 {
            return;
        }

        // binding
        if read {
            if self.sr & DRS != 0 {
                *data = (self.dr >> 8) as u8;
            } else {
                *data = self.dr as u8;
            }
        } else if self.sr & DRS != 0 {
            self.dr &= 0x00ff;
            self.dr |= (*data as u16) << 8;
        } else {
            self.dr &= 0xff00;
            self.dr |= *data as u16;
        }

        match self.fsm_major_state {
            WAIT_COMMAND => {
                self.command = self.dr as u8;
                if self.command & 0xc0 == 0 {
                    // valid command?
                    match self.command {
                        0x1a | 0x2a | 0x3a => self.freeze = true,
                        _ => {
                            self.data_counter = 0;
                            self.fsm_major_state = READ_DATA;
                            self.sr &= !DRC;
                        }
                    }
                }
            }
            READ_DATA => {
                self.sr ^= DRS;
                if self.sr & DRS == 0 {
                    self.read_buffer[self.data_counter as usize % MAX_READS] = self.dr as i16;
                    self.data_counter = self.data_counter.wrapping_add(1);
                    let (cb, reads, writes) = COMMAND_TABLE[self.command as usize];
                    if self.data_counter as usize >= reads {
                        if let Some(cb) = cb {
                            self.execute(cb);
                        }
                        if writes != 0 {
                            // any output?
                            self.data_counter = 0;
                            self.dr = self.write_buffer[0] as u16;
                            self.fsm_major_state = WRITE_DATA;
                        } else {
                            self.dr = 0x0080; // valid command completion
                            self.fsm_major_state = WAIT_COMMAND;
                            self.sr |= DRC;
                        }
                    }
                }
            }
            WRITE_DATA => {
                self.sr ^= DRS;
                if self.sr & DRS == 0 {
                    // mDataCounter is a uint8 in bsnes (so 0x1f never completes).
                    self.data_counter = self.data_counter.wrapping_add(1);
                    let (cb, _, writes) = COMMAND_TABLE[self.command as usize];
                    if self.data_counter as usize >= writes {
                        if self.command == 0x0a && self.dr != 0x8000 {
                            // works in continuous mode
                            self.read_buffer[0] = self.read_buffer[0].wrapping_add(1); // next raster line
                            if let Some(cb) = cb {
                                self.execute(cb);
                            }
                            self.data_counter = 0;
                            self.dr = self.write_buffer[0] as u16;
                        } else {
                            self.dr = 0x0080; // valid command completion
                            self.fsm_major_state = WAIT_COMMAND;
                            self.sr |= DRC;
                        }
                    } else {
                        self.dr = self.write_buffer[self.data_counter as usize] as u16;
                    }
                }
            }
            _ => {}
        }

        // Now RQM would be set (except when executing Op1A -command equals 0x1a, 0x2a or 0x3a-).
        if self.freeze {
            self.sr &= !RQM;
        }
    }

    fn execute(&mut self, cmd: Cmd) {
        let sh = &mut self.shared;
        let i = &mut self.read_buffer;
        let o = &mut *self.write_buffer;
        match cmd {
            MemoryTest => o[0] = 0x0000,
            MemoryDump => {
                // memcpy(output, DataRom, 1024): 1024 *bytes* = 512 words
                for n in 0..512 {
                    o[n] = DSP1_DATA_ROM[n] as i16;
                }
            }
            MemorySize => o[0] = 0x0100,
            Multiply => o[0] = m15(i[0] as i32, i[1] as i32) as i16,
            Multiply2 => o[0] = (m15(i[0] as i32, i[1] as i32) + 1) as i16,
            Inverse => {
                let (mut c, mut e) = (0, 0);
                inverse(i[0], i[1], &mut c, &mut e);
                o[0] = c;
                o[1] = e;
            }
            Triangle => {
                let (angle, radius) = (i[0], i[1] as i32);
                o[0] = m15(sin(angle) as i32, radius) as i16;
                o[1] = m15(cos(angle) as i32, radius) as i16;
            }
            Radius => {
                let (x, y, z) = (i[0] as i32, i[1] as i32, i[2] as i32);
                let r = x.wrapping_mul(x).wrapping_add(y.wrapping_mul(y)).wrapping_add(z.wrapping_mul(z)) << 1;
                o[0] = r as i16;
                o[1] = (r >> 16) as i16;
            }
            Range | Range2 => {
                let (x, y, z, r) = (i[0] as i32, i[1] as i32, i[2] as i32, i[3] as i32);
                let v = x
                    .wrapping_mul(x)
                    .wrapping_add(y.wrapping_mul(y))
                    .wrapping_add(z.wrapping_mul(z))
                    .wrapping_sub(r.wrapping_mul(r))
                    >> 15;
                o[0] = if cmd == Range { v as i16 } else { (v + 1) as i16 };
            }
            Distance => {
                let (x, y, z) = (i[0] as i32, i[1] as i32, i[2] as i32);
                let radius = x.wrapping_mul(x).wrapping_add(y.wrapping_mul(y)).wrapping_add(z.wrapping_mul(z));
                if radius == 0 {
                    o[0] = 0;
                } else {
                    let (mut c, mut e) = (0i16, 0i16);
                    normalize_double(radius, &mut c, &mut e);
                    if e & 1 != 0 {
                        c = m15(c as i32, 0x4000) as i16;
                    }
                    let pos = m15(c as i32, 0x0040) as i16 as i32;
                    let node1 = rom(0x00d5 + pos) as i16 as i32;
                    let node2 = rom(0x00d6 + pos) as i16 as i32;
                    let mut distance =
                        ((((node2 - node1).wrapping_mul(c as i32 & 0x1ff)) >> 9) + node1) as i16;
                    // DSP1_VERSION >= 0x0102: no odd-position correction
                    distance = ((distance as i32) >> ((e >> 1) as i32).clamp(0, 31)) as i16;
                    o[0] = distance;
                }
            }
            Rotate => {
                let (angle, x1, y1) = (i[0], i[1] as i32, i[2] as i32);
                let (s, c) = (sin(angle) as i32, cos(angle) as i32);
                o[0] = (m15(y1, s) + m15(x1, c)) as i16;
                o[1] = (m15(y1, c) - m15(x1, s)) as i16;
            }
            Polar => {
                let (az, ay, ax) = (i[0], i[1], i[2]);
                // Rotate Around Z
                let x = (m15(i[4] as i32, sin(az) as i32) + m15(i[3] as i32, cos(az) as i32)) as i16;
                let y = (m15(i[4] as i32, cos(az) as i32) - m15(i[3] as i32, sin(az) as i32)) as i16;
                i[3] = x;
                i[4] = y;
                // Rotate Around Y
                let z = (m15(i[3] as i32, sin(ay) as i32) + m15(i[5] as i32, cos(ay) as i32)) as i16;
                let x = (m15(i[3] as i32, cos(ay) as i32) - m15(i[5] as i32, sin(ay) as i32)) as i16;
                o[0] = x;
                i[5] = z;
                // Rotate Around X
                let y = (m15(i[5] as i32, sin(ax) as i32) + m15(i[4] as i32, cos(ax) as i32)) as i16;
                let z = (m15(i[5] as i32, cos(ax) as i32) - m15(i[4] as i32, sin(ax) as i32)) as i16;
                o[1] = y;
                o[2] = z;
            }
            AttitudeA => attitude(&mut sh.matrix_a, i),
            AttitudeB => attitude(&mut sh.matrix_b, i),
            AttitudeC => attitude(&mut sh.matrix_c, i),
            ObjectiveA => objective(&sh.matrix_a, i, o),
            ObjectiveB => objective(&sh.matrix_b, i, o),
            ObjectiveC => objective(&sh.matrix_c, i, o),
            SubjectiveA => subjective(&sh.matrix_a, i, o),
            SubjectiveB => subjective(&sh.matrix_b, i, o),
            SubjectiveC => subjective(&sh.matrix_c, i, o),
            ScalarA => scalar(&sh.matrix_a, i, o),
            ScalarB => scalar(&sh.matrix_b, i, o),
            ScalarC => scalar(&sh.matrix_c, i, o),
            Gyrate => gyrate(i, o),
            Parameter => parameter(sh, i, o),
            Raster => raster(sh, i, o),
            Target => target(sh, i, o),
            Project => project(sh, i, o),
        }
    }
}

fn attitude(mat: &mut [[i16; 3]; 3], input: &mut [i16; MAX_READS]) {
    let (rz, ry, rx) = (input[1], input[2], input[3]);
    let sin_rz = sin(rz) as i32;
    let cos_rz = cos(rz) as i32;
    let sin_ry = sin(ry) as i32;
    let cos_ry = cos(ry) as i32;
    let sin_rx = sin(rx) as i32;
    let cos_rx = cos(rx) as i32;

    input[0] >>= 1;
    let s = input[0] as i32;

    mat[0][0] = m15(m15(s, cos_rz), cos_ry) as i16;
    mat[0][1] = (m15(m15(s, sin_rz), cos_rx) + m15(m15(m15(s, cos_rz), sin_rx), sin_ry)) as i16;
    mat[0][2] = (m15(m15(s, sin_rz), sin_rx) - m15(m15(m15(s, cos_rz), cos_rx), sin_ry)) as i16;

    mat[1][0] = (-m15(m15(s, sin_rz), cos_ry)) as i16;
    mat[1][1] = (m15(m15(s, cos_rz), cos_rx) - m15(m15(m15(s, sin_rz), sin_rx), sin_ry)) as i16;
    mat[1][2] = (m15(m15(s, cos_rz), sin_rx) + m15(m15(m15(s, sin_rz), cos_rx), sin_ry)) as i16;

    mat[2][0] = m15(s, sin_ry) as i16;
    mat[2][1] = (-m15(m15(s, sin_rx), cos_ry)) as i16;
    mat[2][2] = m15(m15(s, cos_rx), cos_ry) as i16;
}

fn objective(m: &[[i16; 3]; 3], i: &[i16; MAX_READS], o: &mut [i16; MAX_WRITES]) {
    let (x, y, z) = (i[0] as i32, i[1] as i32, i[2] as i32);
    let g = |a: i16, b: i32| m15(a as i32, b);
    o[0] = (g(m[0][0], x) + g(m[1][0], y) + g(m[2][0], z)) as i16;
    o[1] = (g(m[0][1], x) + g(m[1][1], y) + g(m[2][1], z)) as i16;
    o[2] = (g(m[0][2], x) + g(m[1][2], y) + g(m[2][2], z)) as i16;
}

fn subjective(m: &[[i16; 3]; 3], i: &[i16; MAX_READS], o: &mut [i16; MAX_WRITES]) {
    let (f, l, u) = (i[0] as i32, i[1] as i32, i[2] as i32);
    let g = |a: i16, b: i32| m15(a as i32, b);
    o[0] = (g(m[0][0], f) + g(m[0][1], l) + g(m[0][2], u)) as i16;
    o[1] = (g(m[1][0], f) + g(m[1][1], l) + g(m[1][2], u)) as i16;
    o[2] = (g(m[2][0], f) + g(m[2][1], l) + g(m[2][2], u)) as i16;
}

fn scalar(m: &[[i16; 3]; 3], i: &[i16; MAX_READS], o: &mut [i16; MAX_WRITES]) {
    let (x, y, z) = (i[0] as i32, i[1] as i32, i[2] as i32);
    o[0] = (x
        .wrapping_mul(m[0][0] as i32)
        .wrapping_add(y.wrapping_mul(m[1][0] as i32))
        .wrapping_add(z.wrapping_mul(m[2][0] as i32))
        >> 15) as i16;
}

fn gyrate(i: &[i16; MAX_READS], o: &mut [i16; MAX_WRITES]) {
    let (az, ax, ay) = (i[0], i[1], i[2]);
    let (u, f, l) = (i[3] as i32, i[4] as i32, i[5]);

    let (mut csec, mut esec, mut csin, mut c, mut e) = (0i16, 0i16, 0i16, 0i16, 0i16);
    let sin_ay = sin(ay) as i32;
    let cos_ay = cos(ay) as i32;

    inverse(cos(ax), 0, &mut csec, &mut esec);

    // Rotation Around Z
    normalize_double(u.wrapping_mul(cos_ay).wrapping_sub(f.wrapping_mul(sin_ay)), &mut c, &mut e);
    e = esec.wrapping_sub(e);
    normalize(m15(c as i32, csec as i32) as i16, &mut c, &mut e);
    o[0] = (az as i32 + denormalize_and_clip(c, e) as i32) as i16;

    // Rotation Around X
    o[1] = (ax as i32 + m15(u, sin_ay) + m15(f, cos_ay)) as i16;

    // Rotation Around Y
    normalize_double(u.wrapping_mul(cos_ay).wrapping_add(f.wrapping_mul(sin_ay)), &mut c, &mut e);
    e = esec.wrapping_sub(e);
    normalize(sin(ax), &mut csin, &mut e);
    normalize((-m15(c as i32, m15(csec as i32, csin as i32))) as i16, &mut c, &mut e);
    o[2] = (ay as i32 + denormalize_and_clip(c, e) as i32 + l as i32) as i16;
}

fn parameter(sh: &mut SharedData, i: &mut [i16; MAX_READS], o: &mut [i16; MAX_WRITES]) {
    let (fx, fy, fz, lfe, les, aas) = (i[0], i[1], i[2], i[3] as i32, i[4], i[5]);
    let mut azs = i[6];

    let (mut csec, mut c) = (0i16, 0i16);
    let mut e: i16;

    // Copy Zenith angle for clipping
    let mut azs_c = azs; // AZS

    // Store Les and his coefficient and exponent when normalized
    sh.les = les;
    sh.e_les = 0;
    normalize(les, &mut sh.c_les, &mut sh.e_les);

    // Store Sine and Cosine of Azimuth and Zenith angle
    sh.sin_aas = sin(aas);
    sh.cos_aas = cos(aas);
    sh.sin_azs = sin(azs);
    sh.cos_azs = cos(azs);

    let (sin_aas, cos_aas, sin_azs, cos_azs) =
        (sh.sin_aas as i32, sh.cos_aas as i32, sh.sin_azs as i32, sh.cos_azs as i32);

    // normal vector to the screen
    sh.nx = m15(sin_azs, -sin_aas) as i16;
    sh.ny = m15(sin_azs, cos_aas) as i16;
    sh.nz = m15(cos_azs, 0x7fff) as i16;

    // horizontal vector of the screen
    sh.hx = m15(cos_aas, 0x7fff) as i16;
    sh.hy = m15(sin_aas, 0x7fff) as i16;

    // vertical vector of the screen
    sh.vx = m15(cos_azs, -sin_aas) as i16;
    sh.vy = m15(cos_azs, cos_aas) as i16;
    sh.vz = m15(-sin_azs, 0x7fff) as i16;

    let lfe_nx = m15(lfe, sh.nx as i32) as i16;
    let lfe_ny = m15(lfe, sh.ny as i32) as i16;
    let lfe_nz = m15(lfe, sh.nz as i32) as i16;

    // Center of Projection
    sh.centre_x = fx.wrapping_add(lfe_nx);
    sh.centre_y = fy.wrapping_add(lfe_ny);
    sh.centre_z = fz.wrapping_add(lfe_nz);

    let les32 = les as i32;
    let les_nx = m15(les32, sh.nx as i32) as i16;
    let les_ny = m15(les32, sh.ny as i32) as i16;
    let les_nz = m15(les32, sh.nz as i32) as i16;

    // center of the screen (global coordinates)
    sh.gx = sh.centre_x.wrapping_sub(les_nx);
    sh.gy = sh.centre_y.wrapping_sub(les_ny);
    sh.gz = sh.centre_z.wrapping_sub(les_nz);

    e = 0;
    normalize(sh.centre_z, &mut c, &mut e);

    sh.centre_z_c = c;
    sh.centre_z_e = e;

    // Determine clip boundary and clip Zenith angle if necessary
    let mut max_azs = MAX_AZS_EXP[(-(e as i32)) as usize & 15];

    if azs_c < 0 {
        max_azs = -max_azs;
        if (azs_c as i32) < max_azs as i32 + 1 {
            azs_c = max_azs + 1;
        }
    } else if azs_c > max_azs {
        azs_c = max_azs;
    }

    // Store Sine and Cosine of clipped Zenith angle
    sh.sin_azs_c = sin(azs_c);
    sh.cos_azs_c = cos(azs_c);

    inverse(sh.cos_azs_c, 0, &mut sh.sec_azs_c1, &mut sh.sec_azs_e1);
    normalize(m15(c as i32, sh.sec_azs_c1 as i32) as i16, &mut c, &mut e);
    e = e.wrapping_add(sh.sec_azs_e1);
    c = m15(denormalize_and_clip(c, e) as i32, sh.sin_azs_c as i32) as i16;

    sh.centre_x = (sh.centre_x as i32 + m15(c as i32, sin_aas)) as i16;
    sh.centre_y = (sh.centre_y as i32 - m15(c as i32, cos_aas)) as i16;

    o[2] = sh.centre_x; // Cx
    o[3] = sh.centre_y; // Cy

    // Raster number of imaginary center and horizontal line
    let mut vof: i16 = 0;

    if azs != azs_c || azs == max_azs {
        if azs == -32768 {
            azs = -32767;
            i[6] = azs;
        }

        c = (azs as i32 - max_azs as i32) as i16;
        if c >= 0 {
            c -= 1;
        }
        let mut aux = (!((c as i32) << 2)) as i16;

        // Vof += x+(1/3)*x^3
        c = m15(aux as i32, rom(0x0328)) as i16;
        c = (m15(c as i32, aux as i32) + rom(0x0327)) as i16;
        vof = (vof as i32 - m15(m15(c as i32, aux as i32), les32)) as i16;

        // CosAZS *= 1+(1/2)*x^2+(5/24)*x^24
        c = m15(aux as i32, aux as i32) as i16;
        aux = (m15(c as i32, rom(0x0324)) + rom(0x0325)) as i16;
        sh.cos_azs_c = (sh.cos_azs_c as i32
            + m15(m15(c as i32, aux as i32), sh.cos_azs_c as i32))
            as i16;
    }

    // vertical offset of the screen with regard to the horizontal plane
    sh.v_offset = m15(les32, sh.cos_azs_c as i32) as i16;

    inverse(sh.sin_azs_c, 0, &mut csec, &mut e);
    normalize(sh.v_offset, &mut c, &mut e);
    normalize(m15(c as i32, csec as i32) as i16, &mut c, &mut e);

    if c == -32768 {
        c >>= 1;
        e = e.wrapping_add(1);
    }

    o[0] = vof;
    o[1] = denormalize_and_clip(c.wrapping_neg(), e); // Vva

    // Store Secant of clipped Zenith angle
    inverse(sh.cos_azs_c, 0, &mut sh.sec_azs_c2, &mut sh.sec_azs_e2);
}

fn raster(sh: &mut SharedData, i: &[i16; MAX_READS], o: &mut [i16; MAX_WRITES]) {
    let vs = i[0] as i32;
    let (mut c, mut e) = (0i16, 0i16);

    inverse((m15(vs, sh.sin_azs as i32) + sh.v_offset as i32) as i16, 7, &mut c, &mut e);

    e = e.wrapping_add(sh.centre_z_e);
    let c1 = m15(c as i32, sh.centre_z_c as i32) as i16;

    let mut e1 = e.wrapping_add(sh.sec_azs_e2);

    normalize(c1, &mut c, &mut e);
    c = denormalize_and_clip(c, e);

    o[0] = m15(c as i32, sh.cos_aas as i32) as i16; // An
    o[2] = m15(c as i32, sh.sin_aas as i32) as i16; // Cn

    normalize(m15(c1 as i32, sh.sec_azs_c2 as i32) as i16, &mut c, &mut e1);
    c = denormalize_and_clip(c, e1);

    o[1] = m15(c as i32, -(sh.sin_aas as i32)) as i16; // Bn
    o[3] = m15(c as i32, sh.cos_aas as i32) as i16; // Dn
}

fn target(sh: &mut SharedData, i: &mut [i16; MAX_READS], o: &mut [i16; MAX_WRITES]) {
    let (mut c, mut e) = (0i16, 0i16);

    inverse((m15(i[1] as i32, sh.sin_azs as i32) + sh.v_offset as i32) as i16, 8, &mut c, &mut e);

    e = e.wrapping_add(sh.centre_z_e);
    let c1 = m15(c as i32, sh.centre_z_c as i32) as i16;

    let mut e1 = e.wrapping_add(sh.sec_azs_e1);

    i[0] = ((i[0] as i32) << 8) as i16; // H <<= 8
    normalize(c1, &mut c, &mut e);
    c = m15(denormalize_and_clip(c, e) as i32, i[0] as i32) as i16;

    let mut x = (sh.centre_x as i32 + m15(c as i32, sh.cos_aas as i32)) as i16;
    let mut y = (sh.centre_y as i32 - m15(c as i32, sh.sin_aas as i32)) as i16;

    i[1] = ((i[1] as i32) << 8) as i16; // V <<= 8
    normalize(m15(c1 as i32, sh.sec_azs_c1 as i32) as i16, &mut c, &mut e1);
    c = m15(denormalize_and_clip(c, e1) as i32, i[1] as i32) as i16;

    x = (x as i32 + m15(c as i32, -(sh.sin_aas as i32))) as i16;
    y = (y as i32 + m15(c as i32, sh.cos_aas as i32)) as i16;
    o[0] = x;
    o[1] = y;
}

fn project(sh: &mut SharedData, i: &[i16; MAX_READS], o: &mut [i16; MAX_WRITES]) {
    let (x, y, z) = (i[0] as i32, i[1] as i32, i[2] as i32);

    let (mut e, mut e2, mut e3, mut e4) = (0i16, 0i16, 0i16, 0i16);
    let (mut px, mut py, mut pz) = (0i16, 0i16, 0i16);
    let (mut c4, mut c6, mut c10, mut c19, mut c25) = (0i16, 0i16, 0i16, 0i16, 0i16);

    normalize_double(x.wrapping_sub(sh.gx as i32), &mut px, &mut e4);
    normalize_double(y.wrapping_sub(sh.gy as i32), &mut py, &mut e);
    normalize_double(z.wrapping_sub(sh.gz as i32), &mut pz, &mut e3);
    px >>= 1;
    e4 = e4.wrapping_sub(1); // to avoid overflows when calculating the scalar products
    py >>= 1;
    e = e.wrapping_sub(1);
    pz >>= 1;
    e3 = e3.wrapping_sub(1);

    let mut ref_e = if e < e3 { e } else { e3 };
    ref_e = if ref_e < e4 { ref_e } else { e4 };

    px = shift_r(px, e4.wrapping_sub(ref_e)); // normalize them to the same exponent
    py = shift_r(py, e.wrapping_sub(ref_e));
    pz = shift_r(pz, e3.wrapping_sub(ref_e));

    let c11 = (-m15(px as i32, sh.nx as i32)) as i16;
    let c8 = (-m15(py as i32, sh.ny as i32)) as i16;
    let c9 = (-m15(pz as i32, sh.nz as i32)) as i16;
    let c12 = (c11 as i32 + c8 as i32 + c9 as i32) as i16; // this cannot overflow!

    let mut aux4 = c12 as i32; // de-normalization with 32-bits arithmetic
    ref_e = (16 - ref_e as i32) as i16; // refE can be up to 3
    if ref_e >= 0 {
        aux4 = aux4.wrapping_shl(ref_e as u32);
    } else {
        aux4 >>= (-(ref_e as i32)).min(31);
    }
    if aux4 == -1 {
        aux4 = 0; // why?
    }
    aux4 >>= 1;

    let aux = (sh.les as u16 as i32).wrapping_add(aux4); // Les - the scalar product of P with the normal vector of the screen
    normalize_double(aux, &mut c10, &mut e2);
    e2 = (15 - e2 as i32) as i16;

    inverse(c10, 0, &mut c4, &mut e4);
    let c2 = m15(c4 as i32, sh.c_les as i32) as i16; // scale factor

    // H
    let mut e7: i16 = 0;
    let c16 = m15(px as i32, sh.hx as i32) as i16;
    let c20 = m15(py as i32, sh.hy as i32) as i16;
    let c17 = c16.wrapping_add(c20); // scalar product of P with the normalized horizontal vector of the screen...

    let c18 = m15(c17 as i32, c2 as i32) as i16; // ... multiplied by the scale factor
    normalize(c18, &mut c19, &mut e7);
    o[0] = denormalize_and_clip(
        c19,
        (sh.e_les as i32 - e2 as i32 + ref_e as i32 + e7 as i32) as i16,
    );

    // V
    let mut e6: i16 = 0;
    let c21 = m15(px as i32, sh.vx as i32) as i16;
    let c22 = m15(py as i32, sh.vy as i32) as i16;
    let c23 = m15(pz as i32, sh.vz as i32) as i16;
    let c24 = (c21 as i32 + c22 as i32 + c23 as i32) as i16; // scalar product of P with the normalized vertical vector of the screen...

    let c26 = m15(c24 as i32, c2 as i32) as i16; // ... multiplied by the scale factor
    normalize(c26, &mut c25, &mut e6);
    o[1] = denormalize_and_clip(
        c25,
        (sh.e_les as i32 - e2 as i32 + ref_e as i32 + e6 as i32) as i16,
    );

    // M
    normalize(c2, &mut c6, &mut e4);
    o[2] = denormalize_and_clip(c6, (e4 as i32 + sh.e_les as i32 - e2 as i32 - 7) as i16); // M is the scale factor divided by 2^7
}

impl Dsp1 {
    /// bsnes `Dsp1::serialize` (save-state layout of C++ bsnes v115).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        let sh = &mut self.shared;
        for i in 0..3 {
            for m in [&mut sh.matrix_a[i], &mut sh.matrix_b[i], &mut sh.matrix_c[i]] {
                for v in m.iter_mut() {
                    s.u16(v);
                }
            }
        }
        for v in [
            &mut sh.centre_x, &mut sh.centre_y, &mut sh.centre_z, &mut sh.centre_z_c, &mut sh.centre_z_e,
            &mut sh.v_offset, &mut sh.les, &mut sh.c_les, &mut sh.e_les, &mut sh.sin_aas, &mut sh.cos_aas,
            &mut sh.sin_azs, &mut sh.cos_azs, &mut sh.sin_azs_c, &mut sh.cos_azs_c, &mut sh.sec_azs_c1,
            &mut sh.sec_azs_e1, &mut sh.sec_azs_c2, &mut sh.sec_azs_e2, &mut sh.nx, &mut sh.ny, &mut sh.nz,
            &mut sh.gx, &mut sh.gy, &mut sh.gz, &mut sh.hx, &mut sh.hy, &mut sh.vx, &mut sh.vy, &mut sh.vz,
        ] {
            s.u16(v);
        }

        s.u8(&mut self.sr);
        s.u32(&mut self.sr_low_byte_access);
        s.u16(&mut self.dr);
        s.u32(&mut self.fsm_major_state);
        s.u8(&mut self.command);
        s.u8(&mut self.data_counter);
        for v in self.read_buffer.iter_mut() {
            s.u16(v);
        }
        for v in self.write_buffer.iter_mut() {
            s.u16(v);
        }
        s.bool(&mut self.freeze);
    }
}
