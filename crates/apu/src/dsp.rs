// The S-DSP core in this file is a Rust translation of SPC_DSP from blargg's snes_spc 0.9.0
// (http://www.slack.net/~ant/), as shipped in bsnes (sfc/dsp/SPC_DSP.cpp).
//
// The original is licensed under the GNU Lesser General Public License, version 2.1 or (at
// your option) any later version. As section 3 of that licence permits, this copy is under
// the GNU General Public License, version 3 or later, like the rest of bsnes-rs (LICENSE,
// NOTICE.md). The author's notice follows, with its references to the licence changed
// accordingly and nothing else:
//
//   Copyright (C) 2007 Shay Green. This module is free software; you
//   can redistribute it and/or modify it under the terms of the GNU
//   General Public License as published by the Free Software Foundation; either
//   version 3 of the License, or (at your option) any later version. This
//   module is distributed in the hope that it will be useful, but WITHOUT ANY
//   WARRANTY; without even the implied warranty of MERCHANTABILITY or FITNESS
//   FOR A PARTICULAR PURPOSE. See the GNU General Public License for more
//   details. You should have received a copy of the GNU General Public
//   License along with this module; if not, write to the Free Software Foundation,
//   Inc., 51 Franklin Street, Fifth Floor, Boston, MA 02110-1301 USA

//! S-DSP: port of blargg's SPC_DSP 0.9.0 (as shipped in bsnes `sfc/dsp/SPC_DSP.cpp`)
//! plus the bsnes `DSP` wrapper (`sfc/dsp/dsp.cpp`).
//!
//! The 64KB APU RAM lives here (as in bsnes, where `dsp.apuram` is shared with the SMP).

const REGISTER_COUNT: usize = 128;
const VOICE_COUNT: usize = 8;
const ECHO_HIST_SIZE: usize = 8;
const BRR_BUF_SIZE: usize = 12;
const BRR_BLOCK_SIZE: i32 = 9;

// Global registers
const R_MVOLL: usize = 0x0C;
const R_EVOLL: usize = 0x2C;
const R_KON: usize = 0x4C;
const R_KOFF: usize = 0x5C;
const R_FLG: usize = 0x6C;
const R_ENDX: usize = 0x7C;
const R_EFB: usize = 0x0D;
const R_PMON: usize = 0x2D;
const R_NON: usize = 0x3D;
const R_EON: usize = 0x4D;
const R_DIR: usize = 0x5D;
const R_ESA: usize = 0x6D;
const R_EDL: usize = 0x7D;
const R_FIR: usize = 0x0F;

// Voice registers
const V_VOLL: usize = 0x00;
const V_PITCHL: usize = 0x02;
const V_PITCHH: usize = 0x03;
const V_SRCN: usize = 0x04;
const V_ADSR0: usize = 0x05;
const V_ADSR1: usize = 0x06;
const V_GAIN: usize = 0x07;
const V_ENVX: usize = 0x08;
const V_OUTX: usize = 0x09;

const ENV_RELEASE: u8 = 0;
const ENV_ATTACK: u8 = 1;
const ENV_DECAY: u8 = 2;
const ENV_SUSTAIN: u8 = 3;

/// Upper bound on buffered (interleaved) output samples before new ones are dropped.
/// (~1 second of stereo audio; the host is expected to drain every frame.)
const MAX_BUFFERED_SAMPLES: usize = 2 * 32768;

static INITIAL_REGS: [u8; REGISTER_COUNT] = {
    let mut r = [0u8; REGISTER_COUNT];
    r[R_FLG] = 0xE0;
    r
};

#[inline(always)]
fn clamp16(io: i32) -> i32 {
    if io as i16 as i32 != io {
        (io >> 31) ^ 0x7FFF
    } else {
        io
    }
}

#[rustfmt::skip]
static GAUSS: [i16; 512] = [
   0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0,   0,
   1,   1,   1,   1,   1,   1,   1,   1,   1,   1,   1,   2,   2,   2,   2,   2,
   2,   2,   3,   3,   3,   3,   3,   4,   4,   4,   4,   4,   5,   5,   5,   5,
   6,   6,   6,   6,   7,   7,   7,   8,   8,   8,   9,   9,   9,  10,  10,  10,
  11,  11,  11,  12,  12,  13,  13,  14,  14,  15,  15,  15,  16,  16,  17,  17,
  18,  19,  19,  20,  20,  21,  21,  22,  23,  23,  24,  24,  25,  26,  27,  27,
  28,  29,  29,  30,  31,  32,  32,  33,  34,  35,  36,  36,  37,  38,  39,  40,
  41,  42,  43,  44,  45,  46,  47,  48,  49,  50,  51,  52,  53,  54,  55,  56,
  58,  59,  60,  61,  62,  64,  65,  66,  67,  69,  70,  71,  73,  74,  76,  77,
  78,  80,  81,  83,  84,  86,  87,  89,  90,  92,  94,  95,  97,  99, 100, 102,
 104, 106, 107, 109, 111, 113, 115, 117, 118, 120, 122, 124, 126, 128, 130, 132,
 134, 137, 139, 141, 143, 145, 147, 150, 152, 154, 156, 159, 161, 163, 166, 168,
 171, 173, 175, 178, 180, 183, 186, 188, 191, 193, 196, 199, 201, 204, 207, 210,
 212, 215, 218, 221, 224, 227, 230, 233, 236, 239, 242, 245, 248, 251, 254, 257,
 260, 263, 267, 270, 273, 276, 280, 283, 286, 290, 293, 297, 300, 304, 307, 311,
 314, 318, 321, 325, 328, 332, 336, 339, 343, 347, 351, 354, 358, 362, 366, 370,
 374, 378, 381, 385, 389, 393, 397, 401, 405, 410, 414, 418, 422, 426, 430, 434,
 439, 443, 447, 451, 456, 460, 464, 469, 473, 477, 482, 486, 491, 495, 499, 504,
 508, 513, 517, 522, 527, 531, 536, 540, 545, 550, 554, 559, 563, 568, 573, 577,
 582, 587, 592, 596, 601, 606, 611, 615, 620, 625, 630, 635, 640, 644, 649, 654,
 659, 664, 669, 674, 678, 683, 688, 693, 698, 703, 708, 713, 718, 723, 728, 732,
 737, 742, 747, 752, 757, 762, 767, 772, 777, 782, 787, 792, 797, 802, 806, 811,
 816, 821, 826, 831, 836, 841, 846, 851, 855, 860, 865, 870, 875, 880, 884, 889,
 894, 899, 904, 908, 913, 918, 923, 927, 932, 937, 941, 946, 951, 955, 960, 965,
 969, 974, 978, 983, 988, 992, 997,1001,1005,1010,1014,1019,1023,1027,1032,1036,
1040,1045,1049,1053,1057,1061,1066,1070,1074,1078,1082,1086,1090,1094,1098,1102,
1106,1109,1113,1117,1121,1125,1128,1132,1136,1139,1143,1146,1150,1153,1157,1160,
1164,1167,1170,1174,1177,1180,1183,1186,1190,1193,1196,1199,1202,1205,1207,1210,
1213,1216,1219,1221,1224,1227,1229,1232,1234,1237,1239,1241,1244,1246,1248,1251,
1253,1255,1257,1259,1261,1263,1265,1267,1269,1270,1272,1274,1275,1277,1279,1280,
1282,1283,1284,1286,1287,1288,1290,1291,1292,1293,1294,1295,1296,1297,1297,1298,
1299,1300,1300,1301,1302,1302,1303,1303,1303,1304,1304,1304,1304,1304,1305,1305,
];

const SIMPLE_COUNTER_RANGE: i32 = 2048 * 5 * 3; // 30720

#[rustfmt::skip]
static COUNTER_RATES: [u32; 32] = [
    SIMPLE_COUNTER_RANGE as u32 + 1, // never fires
          2048, 1536,
    1280, 1024,  768,
     640,  512,  384,
     320,  256,  192,
     160,  128,   96,
      80,   64,   48,
      40,   32,   24,
      20,   16,   12,
      10,    8,    6,
       5,    4,    3,
             2,
             1,
];

#[rustfmt::skip]
static COUNTER_OFFSETS: [u32; 32] = [
      1, 0, 1040,
    536, 0, 1040,
    536, 0, 1040,
    536, 0, 1040,
    536, 0, 1040,
    536, 0, 1040,
    536, 0, 1040,
    536, 0, 1040,
    536, 0, 1040,
    536, 0, 1040,
         0,
         0,
];

#[derive(savestate::Serializable, Clone, Copy, Default)]
struct Voice {
    buf: [i32; BRR_BUF_SIZE * 2], // decoded samples (twice the size to simplify wrap handling)
    buf_pos: i32,                 // place in buffer where next samples will be decoded
    interp_pos: i32,              // relative fractional position in sample (0x1000 = 1.0)
    brr_addr: i32,                // address of current BRR block
    brr_offset: i32,              // current decoding offset in BRR block
    vbit: i32,                    // bitmask for voice: 0x01 for voice 0, 0x02 for voice 1, etc.
    kon_delay: i32,               // KON delay/current setup phase
    env_mode: u8,
    env: i32,        // current envelope level
    hidden_env: i32, // used by GAIN mode 7, very obscure quirk
    t_envx_out: u8,
}

/// The SPC_DSP `state_t` (minus ram/echo pointers and output, which live in [`Dsp`]).
#[derive(savestate::Serializable, Clone, Copy)]
struct State {
    regs: [u8; REGISTER_COUNT],

    // Echo history keeps most recent 8 samples (twice the size to simplify wrap handling)
    echo_hist: [[i32; 2]; ECHO_HIST_SIZE * 2],
    echo_hist_pos: usize, // index into echo_hist [0 to 7]

    every_other_sample: i32,
    kon: i32,
    noise: i32,
    counter: i32,
    echo_offset: i32,
    echo_length: i32,
    phase: i32,
    kon_check: bool,

    new_kon: i32,
    endx_buf: u8,
    envx_buf: u8,
    outx_buf: u8,

    t_pmon: i32,
    t_non: i32,
    t_eon: i32,
    t_dir: i32,
    t_koff: i32,

    t_brr_next_addr: i32,
    t_adsr0: i32,
    t_brr_header: i32,
    t_brr_byte: i32,
    t_srcn: i32,
    t_esa: i32,
    t_echo_enabled: i32,

    t_dir_addr: i32,
    t_pitch: i32,
    t_output: i32,
    t_looped: i32,
    t_echo_ptr: i32,

    t_main_out: [i32; 2],
    t_echo_out: [i32; 2],
    t_echo_in: [i32; 2],

    voices: [Voice; VOICE_COUNT],
}

impl Default for State {
    fn default() -> Self {
        State {
            regs: [0; REGISTER_COUNT],
            echo_hist: [[0; 2]; ECHO_HIST_SIZE * 2],
            echo_hist_pos: 0,
            every_other_sample: 0,
            kon: 0,
            noise: 0,
            counter: 0,
            echo_offset: 0,
            echo_length: 0,
            phase: 0,
            kon_check: false,
            new_kon: 0,
            endx_buf: 0,
            envx_buf: 0,
            outx_buf: 0,
            t_pmon: 0,
            t_non: 0,
            t_eon: 0,
            t_dir: 0,
            t_koff: 0,
            t_brr_next_addr: 0,
            t_adsr0: 0,
            t_brr_header: 0,
            t_brr_byte: 0,
            t_srcn: 0,
            t_esa: 0,
            t_echo_enabled: 0,
            t_dir_addr: 0,
            t_pitch: 0,
            t_output: 0,
            t_looped: 0,
            t_echo_ptr: 0,
            t_main_out: [0; 2],
            t_echo_out: [0; 2],
            t_echo_in: [0; 2],
            voices: [Voice::default(); VOICE_COUNT],
        }
    }
}

#[derive(savestate::Serializable)]
pub struct Dsp {
    /// DSP clock, in SMP clock units (bsnes `DSP::clock`). The DSP runs while this is negative.
    pub clock: i64,

    /// bsnes Hacks/DSP/Fast (default true): run 32 DSP clocks per `main()` call.
    #[savestate(skip)]
    pub fast: bool,
    /// bsnes Hacks/DSP/Cubic (default false): cubic instead of gaussian interpolation.
    #[savestate(skip)]
    pub cubic: bool,
    /// bsnes Hacks/DSP/EchoShadow (default false): echo buffer in separate RAM.
    /// Takes effect at the next `power(false)`.
    #[savestate(skip)]
    pub echo_shadow: bool,

    apuram: Box<[u8; 0x10000]>,
    echoram: Box<[u8; 0x10000]>,
    use_echoram: bool,

    m: State,
    #[savestate(skip)]
    mute_mask: i32,
    #[savestate(skip)]
    samples: Vec<i16>,
    /// bsnes `samplebuffer[0..1]`: every sample is written to the start of bsnes's output buffer
    /// (`set_output` rewinds it after each one), so it holds the latest sample.
    last_sample: [i16; 2],
    #[savestate(skip)]
    sample_rate: f64,
}

impl Default for Dsp {
    fn default() -> Self {
        Self::new()
    }
}

macro_rules! vreg {
    ($self:ident, $v:expr, $r:expr) => {
        $self.m.regs[$v * 0x10 + $r]
    };
}

impl Dsp {
    pub fn new() -> Self {
        let mut dsp = Dsp {
            clock: 0,
            fast: true,
            cubic: false,
            echo_shadow: false,
            apuram: vec![0u8; 0x10000].into_boxed_slice().try_into().unwrap(),
            echoram: vec![0u8; 0x10000].into_boxed_slice().try_into().unwrap(),
            use_echoram: false,
            m: State::default(),
            mute_mask: 0,
            samples: Vec::with_capacity(MAX_BUFFERED_SAMPLES),
            last_sample: [0; 2],
            sample_rate: 32040.0,
        };
        dsp.init(false);
        dsp
    }

    // ------------------------------------------------------------ bsnes DSP wrapper

    /// 64KB APU RAM (shared with the SMP).
    #[inline(always)]
    pub fn aram(&self) -> &[u8; 0x10000] {
        &self.apuram
    }

    #[inline(always)]
    pub fn aram_mut(&mut self) -> &mut [u8; 0x10000] {
        &mut self.apuram
    }

    /// bsnes `DSP::main()`.
    #[inline]
    pub fn main(&mut self) {
        if !self.fast {
            self.run(1);
            self.clock += 2;
        } else {
            self.run(32);
            self.clock += 2 * 32;
        }
    }

    /// bsnes `DSP::read()`.
    #[inline]
    pub fn read(&self, address: u8) -> u8 {
        self.m.regs[(address & 0x7f) as usize]
    }

    /// bsnes `DSP::write()`.
    #[inline]
    pub fn write(&mut self, address: u8, data: u8) {
        if self.echo_shadow && address == 0x6c && data & 0x20 != 0 {
            self.echoram.fill(0);
        }
        self.spc_write((address & 0x7f) as usize, data);
    }

    /// bsnes `DSP::power()`. `apu_frequency` is in Hz (e.g. 32040*768).
    pub fn power(&mut self, reset: bool, apu_frequency: u32) {
        self.clock = 0;
        self.sample_rate = apu_frequency as f64 / 768.0;
        self.samples.clear();
        if !reset {
            if self.echo_shadow {
                self.echoram.fill(0);
            }
            self.init(self.echo_shadow);
        } else {
            self.soft_reset();
        }
    }

    /// bsnes hotfix: Magical Drop (Japan) does not initialize the DSP registers at startup.
    pub fn apply_magical_drop_hotfix(&mut self) {
        for address in 0..0x80 {
            self.spc_write(address, 0xff);
        }
    }

    /// bsnes `DSP::mute()`.
    pub fn mute(&self) -> bool {
        self.m.regs[R_FLG] & 0x40 != 0
    }

    pub fn sample_rate(&self) -> f64 {
        self.sample_rate
    }

    /// Drain generated samples (interleaved L,R).
    pub fn take_samples(&mut self, out: &mut Vec<i16>) {
        out.extend_from_slice(&self.samples);
        self.samples.clear();
    }

    /// Number of buffered interleaved samples.
    pub fn sample_count(&self) -> usize {
        self.samples.len()
    }

    /// Mutes voices corresponding to non-zero bits in mask.
    pub fn mute_voices(&mut self, mask: i32) {
        self.mute_mask = mask;
    }

    /// Returns non-zero if new key-on events occurred since last call.
    pub fn check_kon(&mut self) -> bool {
        let old = self.m.kon_check;
        self.m.kon_check = false;
        old
    }

    // ------------------------------------------------------------ SPC_DSP setup

    fn init(&mut self, use_echoram: bool) {
        self.use_echoram = use_echoram;
        self.mute_voices(0);
        self.reset();
    }

    fn reset(&mut self) {
        self.load(&INITIAL_REGS);
    }

    /// Resets DSP and uses supplied values to initialize registers.
    pub fn load(&mut self, regs: &[u8; REGISTER_COUNT]) {
        self.m = State {
            regs: *regs,
            ..State::default()
        };
        for i in 0..VOICE_COUNT {
            let v = &mut self.m.voices[i];
            v.brr_offset = 1;
            v.vbit = 1 << i;
        }
        self.m.new_kon = self.m.regs[R_KON] as i32;
        self.m.t_dir = self.m.regs[R_DIR] as i32;
        self.m.t_esa = self.m.regs[R_ESA] as i32;
        self.soft_reset_common();
    }

    fn soft_reset_common(&mut self) {
        self.m.noise = 0x4000;
        self.m.echo_hist_pos = 0;
        self.m.every_other_sample = 1;
        self.m.echo_offset = 0;
        self.m.phase = 0;
        self.m.counter = 0;
    }

    /// Emulates pressing reset switch on SNES.
    pub fn soft_reset(&mut self) {
        self.m.regs[R_FLG] = 0xE0;
        self.soft_reset_common();
    }

    #[inline]
    fn spc_write(&mut self, addr: usize, data: u8) {
        self.m.regs[addr] = data;
        match addr & 0x0F {
            V_ENVX => self.m.envx_buf = data,
            V_OUTX => self.m.outx_buf = data,
            0x0C => {
                if addr == R_KON {
                    self.m.new_kon = data as i32;
                }
                if addr == R_ENDX {
                    // always cleared, regardless of data written
                    self.m.endx_buf = 0;
                    self.m.regs[R_ENDX] = 0;
                }
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ memory helpers

    #[inline(always)]
    fn ram(&self, addr: i32) -> u8 {
        self.apuram[(addr & 0xFFFF) as usize]
    }

    #[inline(always)]
    fn echo_get16(&self, addr: i32) -> i32 {
        let mem: &[u8; 0x10000] = if self.use_echoram { &self.echoram } else { &self.apuram };
        let lo = mem[(addr & 0xFFFF) as usize] as u16;
        let hi = mem[((addr + 1) & 0xFFFF) as usize] as u16;
        (lo | hi << 8) as i16 as i32
    }

    #[inline(always)]
    fn echo_set16(&mut self, addr: i32, data: i32) {
        let mem: &mut [u8; 0x10000] = if self.use_echoram { &mut self.echoram } else { &mut self.apuram };
        mem[(addr & 0xFFFF) as usize] = data as u8;
        mem[((addr + 1) & 0xFFFF) as usize] = (data >> 8) as u8;
    }

    // ------------------------------------------------------------ interpolation

    #[inline(always)]
    fn interpolate(&self, v: usize) -> i32 {
        let voice = &self.m.voices[v];
        let base = ((voice.interp_pos >> 12) + voice.buf_pos) as usize;
        let inp = &voice.buf[base..base + 4];
        //in[3] is the newest sample, in[0] is the oldest sample
        let mut out: i32;
        if self.cubic {
            let a = (inp[0] as f64 / 32768.0) as f32;
            let b = (inp[1] as f64 / 32768.0) as f32;
            let c = (inp[2] as f64 / 32768.0) as f32;
            let d = (inp[3] as f64 / 32768.0) as f32;
            let ca = d - c - a + b;
            let cb = a - b - ca;
            let cc = c - a;
            let cd = b;
            let p = ((voice.interp_pos & 0xFFF) as f64 / 4096.0) as f32;
            let o = (ca * p * p * p) + (cb * p * p) + (cc * p) + cd;
            out = (o as f64 * 32768.0) as i32;
        } else {
            // Make pointers into gaussian based on fractional position between samples
            let offset = (voice.interp_pos >> 4 & 0xFF) as usize;
            let fwd = 255 - offset;
            let rev = offset; // mirror left half of gaussian
            out = (GAUSS[fwd] as i32 * inp[0]) >> 11;
            out += (GAUSS[fwd + 256] as i32 * inp[1]) >> 11;
            out += (GAUSS[rev + 256] as i32 * inp[2]) >> 11;
            out = out as i16 as i32;
            out += (GAUSS[rev] as i32 * inp[3]) >> 11;
        }
        out = clamp16(out);
        out & !1
    }

    // ------------------------------------------------------------ counters

    #[inline(always)]
    fn run_counters(&mut self) {
        self.m.counter -= 1;
        if self.m.counter < 0 {
            self.m.counter = SIMPLE_COUNTER_RANGE - 1;
        }
    }

    #[inline(always)]
    fn read_counter(&self, rate: i32) -> u32 {
        let rate = rate as usize;
        (self.m.counter as u32).wrapping_add(COUNTER_OFFSETS[rate]) % COUNTER_RATES[rate]
    }

    // ------------------------------------------------------------ envelope

    #[inline(always)]
    fn run_envelope(&mut self, v: usize) {
        let mut env = self.m.voices[v].env;
        if self.m.voices[v].env_mode == ENV_RELEASE {
            // 60%
            env -= 0x8;
            if env < 0 {
                env = 0;
            }
            self.m.voices[v].env = env;
        } else {
            let rate: i32;
            let mut env_data = vreg!(self, v, V_ADSR1) as i32;
            let env_mode = self.m.voices[v].env_mode;
            if self.m.t_adsr0 & 0x80 != 0 {
                // 99% ADSR
                if env_mode >= ENV_DECAY {
                    // 99%
                    env -= 1;
                    env -= env >> 8;
                    let mut r = env_data & 0x1F;
                    if env_mode == ENV_DECAY {
                        // 1%
                        r = (self.m.t_adsr0 >> 3 & 0x0E) + 0x10;
                    }
                    rate = r;
                } else {
                    // env_attack
                    rate = (self.m.t_adsr0 & 0x0F) * 2 + 1;
                    env += if rate < 31 { 0x20 } else { 0x400 };
                }
            } else {
                // GAIN
                env_data = vreg!(self, v, V_GAIN) as i32;
                let mode = env_data >> 5;
                if mode < 4 {
                    // direct
                    env = env_data * 0x10;
                    rate = 31;
                } else {
                    rate = env_data & 0x1F;
                    if mode == 4 {
                        // 4: linear decrease
                        env -= 0x20;
                    } else if mode < 6 {
                        // 5: exponential decrease
                        env -= 1;
                        env -= env >> 8;
                    } else {
                        // 6,7: linear increase
                        env += 0x20;
                        if mode > 6 && self.m.voices[v].hidden_env as u32 >= 0x600 {
                            env += 0x8 - 0x20; // 7: two-slope linear increase
                        }
                    }
                }
            }

            let voice = &mut self.m.voices[v];
            // Sustain level
            if (env >> 8) == (env_data >> 5) && voice.env_mode == ENV_DECAY {
                voice.env_mode = ENV_SUSTAIN;
            }

            voice.hidden_env = env;

            // unsigned cast because linear decrease going negative also triggers this
            if env as u32 > 0x7FF {
                env = if env < 0 { 0 } else { 0x7FF };
                if voice.env_mode == ENV_ATTACK {
                    voice.env_mode = ENV_DECAY;
                }
            }

            if self.read_counter(rate) == 0 {
                self.m.voices[v].env = env; // nothing else is controlled by the counter
            }
        }
    }

    // ------------------------------------------------------------ BRR decoding

    #[inline(always)]
    fn decode_brr(&mut self, v: usize) {
        // Arrange the four input nybbles in 0xABCD order for easy decoding
        let (brr_addr, brr_offset) = (self.m.voices[v].brr_addr, self.m.voices[v].brr_offset);
        let mut nybbles = self.m.t_brr_byte * 0x100 + self.ram(brr_addr + brr_offset + 1) as i32;

        let header = self.m.t_brr_header;

        let voice = &mut self.m.voices[v];
        // Write to next four samples in circular buffer
        let start = voice.buf_pos as usize;
        voice.buf_pos += 4;
        if voice.buf_pos >= BRR_BUF_SIZE as i32 {
            voice.buf_pos = 0;
        }

        // Decode four samples
        for pos in start..start + 4 {
            // Extract nybble and sign-extend
            let mut s = (nybbles as i16 as i32) >> 12;

            // Shift sample based on header
            let shift = header >> 4;
            s = (s << shift) >> 1;
            if shift >= 0xD {
                // handle invalid range
                s = (s >> 25) << 11; // same as: s = (s < 0 ? -0x800 : 0)
            }

            // Apply IIR filter (8 is the most commonly used)
            let filter = header & 0x0C;
            let p1 = voice.buf[pos + BRR_BUF_SIZE - 1];
            let p2 = voice.buf[pos + BRR_BUF_SIZE - 2] >> 1;
            if filter >= 8 {
                s += p1;
                s -= p2;
                if filter == 8 {
                    // s += p1 * 0.953125 - p2 * 0.46875
                    s += p2 >> 4;
                    s += (p1 * -3) >> 6;
                } else {
                    // s += p1 * 0.8984375 - p2 * 0.40625
                    s += (p1 * -13) >> 7;
                    s += (p2 * 3) >> 4;
                }
            } else if filter != 0 {
                // s += p1 * 0.46875
                s += p1 >> 1;
                s += (-p1) >> 5;
            }

            // Adjust and write sample
            s = clamp16(s);
            s = (s * 2) as i16 as i32;
            voice.buf[pos + BRR_BUF_SIZE] = s;
            voice.buf[pos] = s; // second copy simplifies wrap-around

            nybbles <<= 4;
        }
    }

    // ------------------------------------------------------------ misc

    #[inline(always)]
    fn misc_27(&mut self) {
        self.m.t_pmon = (self.m.regs[R_PMON] & 0xFE) as i32; // voice 0 doesn't support PMON
    }

    #[inline(always)]
    fn misc_28(&mut self) {
        self.m.t_non = self.m.regs[R_NON] as i32;
        self.m.t_eon = self.m.regs[R_EON] as i32;
        self.m.t_dir = self.m.regs[R_DIR] as i32;
    }

    #[inline(always)]
    fn misc_29(&mut self) {
        self.m.every_other_sample ^= 1;
        if self.m.every_other_sample != 0 {
            self.m.new_kon &= !self.m.kon; // clears KON 63 clocks after it was last read
        }
    }

    #[inline(always)]
    fn misc_30(&mut self) {
        if self.m.every_other_sample != 0 {
            self.m.kon = self.m.new_kon;
            self.m.t_koff = self.m.regs[R_KOFF] as i32 | self.mute_mask;
        }

        self.run_counters();

        // Noise
        if self.read_counter((self.m.regs[R_FLG] & 0x1F) as i32) == 0 {
            let feedback = (self.m.noise << 13) ^ (self.m.noise << 14);
            self.m.noise = (feedback & 0x4000) ^ (self.m.noise >> 1);
        }
    }

    // ------------------------------------------------------------ voices

    #[inline(always)]
    fn voice_v1(&mut self, v: usize) {
        self.m.t_dir_addr = (self.m.t_dir * 0x100 + self.m.t_srcn * 4) & 0xffff;
        self.m.t_srcn = vreg!(self, v, V_SRCN) as i32;
    }

    #[inline(always)]
    fn voice_v2(&mut self, v: usize) {
        // Read sample pointer (ignored if not needed)
        let mut entry = self.m.t_dir_addr;
        if self.m.voices[v].kon_delay == 0 {
            entry += 2;
        }
        self.m.t_brr_next_addr = self.ram(entry) as i32 | (self.ram(entry + 1) as i32) << 8;

        self.m.t_adsr0 = vreg!(self, v, V_ADSR0) as i32;

        // Read pitch, spread over two clocks
        self.m.t_pitch = vreg!(self, v, V_PITCHL) as i32;
    }

    #[inline(always)]
    fn voice_v3a(&mut self, v: usize) {
        self.m.t_pitch += ((vreg!(self, v, V_PITCHH) & 0x3F) as i32) << 8;
    }

    #[inline(always)]
    fn voice_v3b(&mut self, v: usize) {
        // Read BRR header and byte
        let voice = &self.m.voices[v];
        self.m.t_brr_byte = self.ram(voice.brr_addr + voice.brr_offset) as i32;
        self.m.t_brr_header = self.ram(voice.brr_addr) as i32; // brr_addr doesn't need masking
    }

    #[inline(always)]
    fn voice_v3c(&mut self, v: usize) {
        let vbit = self.m.voices[v].vbit;
        // Pitch modulation using previous voice's output
        if self.m.t_pmon & vbit != 0 {
            self.m.t_pitch += ((self.m.t_output >> 5) * self.m.t_pitch) >> 10;
        }

        if self.m.voices[v].kon_delay != 0 {
            // Get ready to start BRR decoding on next sample
            if self.m.voices[v].kon_delay == 5 {
                let next = self.m.t_brr_next_addr;
                let voice = &mut self.m.voices[v];
                voice.brr_addr = next;
                voice.brr_offset = 1;
                voice.buf_pos = 0;
                self.m.t_brr_header = 0; // header is ignored on this sample
                self.m.kon_check = true;
            }

            let voice = &mut self.m.voices[v];
            // Envelope is never run during KON
            voice.env = 0;
            voice.hidden_env = 0;

            // Disable BRR decoding until last three samples
            voice.interp_pos = 0;
            voice.kon_delay -= 1;
            if voice.kon_delay & 3 != 0 {
                voice.interp_pos = 0x4000;
            }

            // Pitch is never added during KON
            self.m.t_pitch = 0;
        }

        // Gaussian interpolation
        {
            let mut output = self.interpolate(v);

            // Noise
            if self.m.t_non & vbit != 0 {
                output = (self.m.noise * 2) as i16 as i32;
            }

            // Apply envelope
            let voice = &mut self.m.voices[v];
            self.m.t_output = (output * voice.env) >> 11 & !1;
            voice.t_envx_out = (voice.env >> 4) as u8;
        }

        // Immediate silence due to end of sample or soft reset
        if self.m.regs[R_FLG] & 0x80 != 0 || (self.m.t_brr_header & 3) == 1 {
            let voice = &mut self.m.voices[v];
            voice.env_mode = ENV_RELEASE;
            voice.env = 0;
        }

        if self.m.every_other_sample != 0 {
            let voice = &mut self.m.voices[v];
            // KOFF
            if self.m.t_koff & vbit != 0 {
                voice.env_mode = ENV_RELEASE;
            }

            // KON
            if self.m.kon & vbit != 0 {
                voice.kon_delay = 5;
                voice.env_mode = ENV_ATTACK;
            }
        }

        // Run envelope for next sample
        if self.m.voices[v].kon_delay == 0 {
            self.run_envelope(v);
        }
    }

    #[inline(always)]
    fn voice_output(&mut self, v: usize, ch: usize) {
        // Apply left/right volume
        let amp = (self.m.t_output * (vreg!(self, v, V_VOLL + ch) as i8 as i32)) >> 7;

        // Add to output total
        self.m.t_main_out[ch] = clamp16(self.m.t_main_out[ch] + amp);

        // Optionally add to echo total
        if self.m.t_eon & self.m.voices[v].vbit != 0 {
            self.m.t_echo_out[ch] = clamp16(self.m.t_echo_out[ch] + amp);
        }
    }

    #[inline(always)]
    fn voice_v4(&mut self, v: usize) {
        // Decode BRR
        self.m.t_looped = 0;
        if self.m.voices[v].interp_pos >= 0x4000 {
            self.decode_brr(v);

            let header = self.m.t_brr_header;
            let next = self.m.t_brr_next_addr;
            let voice = &mut self.m.voices[v];
            voice.brr_offset += 2;
            if voice.brr_offset >= BRR_BLOCK_SIZE {
                // Start decoding next BRR block
                debug_assert!(voice.brr_offset == BRR_BLOCK_SIZE);
                voice.brr_addr = (voice.brr_addr + BRR_BLOCK_SIZE) & 0xFFFF;
                if header & 1 != 0 {
                    voice.brr_addr = next;
                    self.m.t_looped = voice.vbit;
                }
                voice.brr_offset = 1;
            }
        }

        // Apply pitch
        let pitch = self.m.t_pitch;
        let voice = &mut self.m.voices[v];
        voice.interp_pos = (voice.interp_pos & 0x3FFF) + pitch;

        // Keep from getting too far ahead (when using pitch modulation)
        if voice.interp_pos > 0x7FFF {
            voice.interp_pos = 0x7FFF;
        }

        // Output left
        self.voice_output(v, 0);
    }

    #[inline(always)]
    fn voice_v5(&mut self, v: usize) {
        // Output right
        self.voice_output(v, 1);

        // ENDX, OUTX, and ENVX won't update if you wrote to them 1-2 clocks earlier
        let mut endx_buf = self.m.regs[R_ENDX] as i32 | self.m.t_looped;

        // Clear bit in ENDX if KON just began
        if self.m.voices[v].kon_delay == 5 {
            endx_buf &= !self.m.voices[v].vbit;
        }
        self.m.endx_buf = endx_buf as u8;
    }

    #[inline(always)]
    fn voice_v6(&mut self, _v: usize) {
        self.m.outx_buf = (self.m.t_output >> 8) as u8;
    }

    #[inline(always)]
    fn voice_v7(&mut self, v: usize) {
        // Update ENDX
        self.m.regs[R_ENDX] = self.m.endx_buf;
        self.m.envx_buf = self.m.voices[v].t_envx_out;
    }

    #[inline(always)]
    fn voice_v8(&mut self, v: usize) {
        // Update OUTX
        vreg!(self, v, V_OUTX) = self.m.outx_buf;
    }

    #[inline(always)]
    fn voice_v9(&mut self, v: usize) {
        // Update ENVX
        vreg!(self, v, V_ENVX) = self.m.envx_buf;
    }

    #[inline(always)]
    fn voice_v3(&mut self, v: usize) {
        self.voice_v3a(v);
        self.voice_v3b(v);
        self.voice_v3c(v);
    }

    #[inline(always)]
    fn voice_v7_v4_v1(&mut self, v: usize) {
        self.voice_v7(v);
        self.voice_v1(v + 3);
        self.voice_v4(v + 1);
    }

    #[inline(always)]
    fn voice_v8_v5_v2(&mut self, v: usize) {
        self.voice_v8(v);
        self.voice_v5(v + 1);
        self.voice_v2(v + 2);
    }

    #[inline(always)]
    fn voice_v9_v6_v3(&mut self, v: usize) {
        self.voice_v9(v);
        self.voice_v6(v + 1);
        self.voice_v3(v + 2);
    }

    // ------------------------------------------------------------ echo

    #[inline(always)]
    fn calc_fir(&self, i: usize, ch: usize) -> i32 {
        (self.m.echo_hist[self.m.echo_hist_pos + i + 1][ch] * (self.m.regs[R_FIR + i * 0x10] as i8 as i32)) >> 6
    }

    #[inline(always)]
    fn echo_read(&mut self, ch: usize) {
        let s = self.echo_get16(self.m.t_echo_ptr + ch as i32 * 2);
        // second copy simplifies wrap-around handling
        let pos = self.m.echo_hist_pos;
        self.m.echo_hist[pos][ch] = s >> 1;
        self.m.echo_hist[pos + 8][ch] = s >> 1;
    }

    #[inline(always)]
    fn echo_22(&mut self) {
        // History
        self.m.echo_hist_pos += 1;
        if self.m.echo_hist_pos >= ECHO_HIST_SIZE {
            self.m.echo_hist_pos = 0;
        }

        self.m.t_echo_ptr = (self.m.t_esa * 0x100 + self.m.echo_offset) & 0xFFFF;
        self.echo_read(0);

        // FIR (using l and r temporaries below helps compiler optimize)
        let l = self.calc_fir(0, 0);
        let r = self.calc_fir(0, 1);

        self.m.t_echo_in[0] = l;
        self.m.t_echo_in[1] = r;
    }

    #[inline(always)]
    fn echo_23(&mut self) {
        let l = self.calc_fir(1, 0) + self.calc_fir(2, 0);
        let r = self.calc_fir(1, 1) + self.calc_fir(2, 1);

        self.m.t_echo_in[0] += l;
        self.m.t_echo_in[1] += r;

        self.echo_read(1);
    }

    #[inline(always)]
    fn echo_24(&mut self) {
        let l = self.calc_fir(3, 0) + self.calc_fir(4, 0) + self.calc_fir(5, 0);
        let r = self.calc_fir(3, 1) + self.calc_fir(4, 1) + self.calc_fir(5, 1);

        self.m.t_echo_in[0] += l;
        self.m.t_echo_in[1] += r;
    }

    #[inline(always)]
    fn echo_25(&mut self) {
        let mut l = self.m.t_echo_in[0] + self.calc_fir(6, 0);
        let mut r = self.m.t_echo_in[1] + self.calc_fir(6, 1);

        l = l as i16 as i32;
        r = r as i16 as i32;

        l += self.calc_fir(7, 0) as i16 as i32;
        r += self.calc_fir(7, 1) as i16 as i32;

        l = clamp16(l);
        r = clamp16(r);

        self.m.t_echo_in[0] = l & !1;
        self.m.t_echo_in[1] = r & !1;
    }

    #[inline(always)]
    fn echo_output(&self, ch: usize) -> i32 {
        let out = ((self.m.t_main_out[ch] * (self.m.regs[R_MVOLL + ch * 0x10] as i8 as i32)) >> 7) as i16 as i32
            + ((self.m.t_echo_in[ch] * (self.m.regs[R_EVOLL + ch * 0x10] as i8 as i32)) >> 7) as i16 as i32;
        clamp16(out)
    }

    #[inline(always)]
    fn echo_26(&mut self) {
        // Left output volumes
        // (save sample for next clock so we can output both together)
        self.m.t_main_out[0] = self.echo_output(0);

        // Echo feedback
        let efb = self.m.regs[R_EFB] as i8 as i32;
        let l = self.m.t_echo_out[0] + ((self.m.t_echo_in[0] * efb) >> 7) as i16 as i32;
        let r = self.m.t_echo_out[1] + ((self.m.t_echo_in[1] * efb) >> 7) as i16 as i32;

        self.m.t_echo_out[0] = clamp16(l) & !1;
        self.m.t_echo_out[1] = clamp16(r) & !1;
    }

    #[inline(always)]
    fn echo_27(&mut self) {
        // Output
        let mut l = self.m.t_main_out[0];
        let mut r = self.echo_output(1);
        self.m.t_main_out[0] = 0;
        self.m.t_main_out[1] = 0;

        // TODO: global muting isn't this simple (turns DAC on and off
        // or something, causing small ~37-sample pulse when first muted)
        if self.m.regs[R_FLG] & 0x40 != 0 {
            l = 0;
            r = 0;
        }

        // Output sample to DAC
        self.last_sample = [l as i16, r as i16];
        if self.samples.len() + 2 <= MAX_BUFFERED_SAMPLES {
            self.samples.push(l as i16);
            self.samples.push(r as i16);
        }
    }

    #[inline(always)]
    fn echo_28(&mut self) {
        self.m.t_echo_enabled = self.m.regs[R_FLG] as i32;
    }

    #[inline(always)]
    fn echo_write(&mut self, ch: usize) {
        if self.m.t_echo_enabled & 0x20 == 0 {
            let (ptr, val) = (self.m.t_echo_ptr + ch as i32 * 2, self.m.t_echo_out[ch]);
            self.echo_set16(ptr, val);
        }
        self.m.t_echo_out[ch] = 0;
    }

    #[inline(always)]
    fn echo_29(&mut self) {
        self.m.t_esa = self.m.regs[R_ESA] as i32;

        if self.m.echo_offset == 0 {
            self.m.echo_length = (self.m.regs[R_EDL] & 0x0F) as i32 * 0x800;
        }

        self.m.echo_offset += 4;
        if self.m.echo_offset >= self.m.echo_length {
            self.m.echo_offset = 0;
        }

        // Write left echo
        self.echo_write(0);

        self.m.t_echo_enabled = self.m.regs[R_FLG] as i32;
    }

    #[inline(always)]
    fn echo_30(&mut self) {
        // Write right echo
        self.echo_write(1);
    }

    // ------------------------------------------------------------ timing

    #[inline(always)]
    fn run_phase(&mut self, phase: i32) {
        match phase {
            0 => {
                self.voice_v5(0);
                self.voice_v2(1);
            }
            1 => {
                self.voice_v6(0);
                self.voice_v3(1);
            }
            2 => self.voice_v7_v4_v1(0),
            3 => self.voice_v8_v5_v2(0),
            4 => self.voice_v9_v6_v3(0),
            5 => self.voice_v7_v4_v1(1),
            6 => self.voice_v8_v5_v2(1),
            7 => self.voice_v9_v6_v3(1),
            8 => self.voice_v7_v4_v1(2),
            9 => self.voice_v8_v5_v2(2),
            10 => self.voice_v9_v6_v3(2),
            11 => self.voice_v7_v4_v1(3),
            12 => self.voice_v8_v5_v2(3),
            13 => self.voice_v9_v6_v3(3),
            14 => self.voice_v7_v4_v1(4),
            15 => self.voice_v8_v5_v2(4),
            16 => self.voice_v9_v6_v3(4),
            17 => {
                self.voice_v1(0);
                self.voice_v7(5);
                self.voice_v4(6);
            }
            18 => self.voice_v8_v5_v2(5),
            19 => self.voice_v9_v6_v3(5),
            20 => {
                self.voice_v1(1);
                self.voice_v7(6);
                self.voice_v4(7);
            }
            21 => {
                self.voice_v8(6);
                self.voice_v5(7);
                self.voice_v2(0); // t_brr_next_addr order dependency
            }
            22 => {
                self.voice_v3a(0);
                self.voice_v9(6);
                self.voice_v6(7);
                self.echo_22();
            }
            23 => {
                self.voice_v7(7);
                self.echo_23();
            }
            24 => {
                self.voice_v8(7);
                self.echo_24();
            }
            25 => {
                self.voice_v3b(0);
                self.voice_v9(7);
                self.echo_25();
            }
            26 => self.echo_26(),
            27 => {
                self.misc_27();
                self.echo_27();
            }
            28 => {
                self.misc_28();
                self.echo_28();
            }
            29 => {
                self.misc_29();
                self.echo_29();
            }
            30 => {
                self.misc_30();
                self.voice_v3c(0);
                self.echo_30();
            }
            _ => {
                self.voice_v4(0);
                self.voice_v1(2);
            }
        }
    }

    /// Runs DSP for specified number of DSP clocks (~1024000 per second). Every 32 clocks
    /// a pair of samples is generated.
    #[inline]
    pub fn run(&mut self, clocks: i32) {
        let mut phase = self.m.phase;
        for _ in 0..clocks {
            self.run_phase(phase);
            phase = (phase + 1) & 31;
        }
        self.m.phase = phase;
    }

    /// Current DSP register file (debug).
    pub fn registers(&self) -> &[u8; REGISTER_COUNT] {
        &self.m.regs
    }
}

impl Dsp {
    /// bsnes `DSP::serialize`: APU RAM, the (unused here) 8192-sample output buffer, the DSP
    /// clock, then blargg's `SPC_DSP::copy_state` image padded to `state_size` (640 bytes).
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        s.bytes(&mut self.apuram[..]);
        //samplebuffer: only its first stereo sample is ever written (see `last_sample`)
        s.int(&mut self.last_sample[0], 2);
        s.int(&mut self.last_sample[1], 2);
        s.pad(8190 * 2);
        s.u64(&mut self.clock);

        let start = s.size();
        let m = &mut self.m;
        s.bytes(&mut m.regs);
        for v in m.voices.iter_mut() {
            for i in 0..BRR_BUF_SIZE {
                s.int(&mut v.buf[i], 2);
                v.buf[i + BRR_BUF_SIZE] = v.buf[i];
            }
            s.int(&mut v.interp_pos, 2);
            if s.loading() {
                v.interp_pos &= 0xffff;
            }
            s.int(&mut v.brr_addr, 2);
            if s.loading() {
                v.brr_addr &= 0xffff;
            }
            let mut env = v.env as u16;
            s.u16(&mut env);
            v.env = env as i32;
            s.int(&mut v.hidden_env, 2);
            let mut b = v.buf_pos as u8;
            s.u8(&mut b);
            v.buf_pos = b as i32;
            let mut b = v.brr_offset as u8;
            s.u8(&mut b);
            v.brr_offset = b as i32;
            let mut b = v.kon_delay as u8;
            s.u8(&mut b);
            v.kon_delay = b as i32;
            s.u8(&mut v.env_mode);
            s.u8(&mut v.t_envx_out);
            s.pad(1); //copier.extra(): no extra bytes
        }
        //echo history, rotated so the current position is entry 0
        let pos = m.echo_hist_pos;
        let mut hist = [[0i32; 2]; ECHO_HIST_SIZE];
        for (i, h) in hist.iter_mut().enumerate() {
            *h = m.echo_hist[pos + i];
            for j in 0..2 {
                s.int(&mut h[j], 2);
            }
        }
        for i in 0..ECHO_HIST_SIZE {
            m.echo_hist[i] = hist[i];
            m.echo_hist[i + ECHO_HIST_SIZE] = hist[i];
        }
        m.echo_hist_pos = 0;
        macro_rules! u8f { ($($f:ident),*) => {$( let mut b = m.$f as u8; s.u8(&mut b); if s.loading() { m.$f = b as _; } )*}; }
        macro_rules! u16f { ($($f:ident),*) => {$( let mut w = m.$f as u16; s.u16(&mut w); if s.loading() { m.$f = w as _; } )*}; }
        macro_rules! i16f { ($($e:expr),*) => {$( let mut w = $e as i16; s.u16(&mut w); if s.loading() { $e = w as i32; } )*}; }
        u8f!(every_other_sample, kon);
        u16f!(noise, counter, echo_offset, echo_length);
        u8f!(phase, new_kon, endx_buf, envx_buf, outx_buf, t_pmon, t_non, t_eon, t_dir, t_koff);
        u16f!(t_brr_next_addr);
        u8f!(t_adsr0, t_brr_header, t_brr_byte, t_srcn, t_esa, t_echo_enabled);
        i16f!(m.t_main_out[0], m.t_main_out[1], m.t_echo_out[0], m.t_echo_out[1], m.t_echo_in[0], m.t_echo_in[1]);
        u16f!(t_dir_addr, t_pitch);
        i16f!(m.t_output);
        u16f!(t_echo_ptr);
        u8f!(t_looped);
        s.pad(1); //copier.extra()
        let used = s.size() - start;
        s.pad(640 - used);
    }
}
