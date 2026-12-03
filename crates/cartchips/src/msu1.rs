//! MSU-1 (port of bsnes sfc/coprocessor/msu1). A Thread at 44100 Hz that
//! produces one stereo sample per `main()` iteration.
//!
//! Instead of an `Emulator::Stream`, samples are buffered as interleaved
//! stereo i16 at 44100 Hz; drain them with [`Msu1::take_samples`] (or
//! [`Msu1::take_samples_f32`] for the exact float values bsnes produced).

use crate::{Host, Stream};

const REVISION: u8 = 0x02;

#[derive(savestate::Serializable, Clone, Copy, Debug, Default)]
struct Io {
    data_seek_offset: u32,
    data_read_offset: u32,

    audio_play_offset: u32,
    audio_loop_offset: u32,

    audio_track: u16,
    audio_volume: u8,

    audio_resume_track: u32,
    audio_resume_offset: u32,

    audio_error: bool,
    audio_play: bool,
    audio_repeat: bool,
    audio_busy: bool,
    data_busy: bool,
}

#[derive(savestate::Serializable)]
pub struct Msu1 {
    pub clock: i64,
    #[savestate(skip)]
    cpu_frequency: u32,

    #[savestate(skip)]
    data_file: Option<Box<dyn Stream>>,
    #[savestate(skip)]
    audio_file: Option<Box<dyn Stream>>,
    io: Io,

    #[savestate(skip)]
    samples: Vec<f32>,
}

impl Default for Msu1 {
    fn default() -> Self {
        Self::new()
    }
}

fn readl(f: &mut dyn Stream, n: u32) -> u32 {
    let mut v = 0u32;
    for i in 0..n {
        v |= (f.read() as u32) << (8 * i);
    }
    v
}

fn readm(f: &mut dyn Stream, n: u32) -> u32 {
    let mut v = 0u32;
    for _ in 0..n {
        v = v << 8 | f.read() as u32;
    }
    v
}

impl Msu1 {
    pub const FREQUENCY: u32 = 44100;

    pub fn new() -> Self {
        Self {
            clock: 0,
            cpu_frequency: 21_477_272,
            data_file: None,
            audio_file: None,
            io: Io { audio_resume_track: !0, ..Io::default() },
            samples: Vec::new(),
        }
    }

    pub fn frequency(&self) -> u32 {
        Self::FREQUENCY
    }

    fn step(&mut self, clocks: u32) {
        self.clock += clocks as i64 * self.cpu_frequency as i64;
    }

    pub fn run<H: Host + ?Sized>(&mut self, host: &mut H) {
        while self.clock < 0 {
            self.main(host);
        }
    }

    fn main<H: Host + ?Sized>(&mut self, host: &mut H) {
        let mut left = 0.0f64;
        let mut right = 0.0f64;

        if self.io.audio_play {
            if let Some(f) = self.audio_file.as_mut() {
                if f.end() {
                    if !self.io.audio_repeat {
                        self.io.audio_play = false;
                        self.io.audio_play_offset = 8;
                        f.seek(8);
                    } else {
                        self.io.audio_play_offset = self.io.audio_loop_offset;
                        f.seek(self.io.audio_loop_offset as u64);
                    }
                } else {
                    self.io.audio_play_offset = self.io.audio_play_offset.wrapping_add(4);
                    let vol = self.io.audio_volume as f64 / 255.0;
                    left = readl(f.as_mut(), 2) as u16 as i16 as f64 / 32768.0 * vol;
                    right = readl(f.as_mut(), 2) as u16 as i16 as f64 / 32768.0 * vol;
                    if host.dsp_mute() {
                        left = 0.0;
                        right = 0.0;
                    }
                }
            } else {
                self.io.audio_play = false;
            }
        }

        if !host.run_ahead() {
            self.samples.push(left as f32);
            self.samples.push(right as f32);
        }
        self.step(1);
    }

    pub fn unload(&mut self) {
        self.data_file = None;
        self.audio_file = None;
    }

    pub fn power<H: Host + ?Sized>(&mut self, host: &mut H, cpu_frequency: u32) {
        self.cpu_frequency = cpu_frequency;
        self.clock = 0;
        self.samples.clear();

        self.io = Io { audio_resume_track: !0, ..Io::default() };

        self.data_open(host);
        self.audio_open(host);
    }

    fn data_open<H: Host + ?Sized>(&mut self, host: &mut H) {
        self.data_file = host.open_stream("msu1/data.rom");
        if let Some(f) = self.data_file.as_mut() {
            f.seek(self.io.data_read_offset as u64);
        }
    }

    fn audio_open<H: Host + ?Sized>(&mut self, host: &mut H) {
        self.audio_file = None;
        let name = format!("msu1/track-{}.pcm", self.io.audio_track);
        if let Some(mut f) = host.open_stream(&name) {
            if f.size() >= 8 {
                let header = readm(f.as_mut(), 4);
                if header == 0x4d535531 {
                    // "MSU1"
                    self.io.audio_loop_offset = 8u32.wrapping_add(readl(f.as_mut(), 4).wrapping_mul(4));
                    if self.io.audio_loop_offset as u64 > f.size() {
                        self.io.audio_loop_offset = 8;
                    }
                    self.io.audio_error = false;
                    f.seek(self.io.audio_play_offset as u64);
                    self.audio_file = Some(f);
                    return;
                }
            }
        }
        self.io.audio_error = true;
    }

    /// Re-open the data and audio streams at the restored offsets after a save state load
    /// (bsnes `MSU1::serialize` calls `dataOpen()` + `audioOpen()`).
    pub fn reopen_streams<H: Host + ?Sized>(&mut self, host: &mut H) {
        self.data_open(host);
        self.audio_open(host);
    }

    /// bsnes `MSU1::serialize` (Thread, then the I/O registers) in bsnes's layout. bsnes then
    /// re-opens the data and audio files (`dataOpen()` + `audioOpen()`); after a load the
    /// caller does that with [`Msu1::reopen_streams`].
    pub fn serialize_bsnes(&mut self, s: &mut savestate::bsnes::Stream) {
        let mut frequency = Self::FREQUENCY;
        s.u32(&mut frequency);
        s.u64(&mut self.clock);
        let io = &mut self.io;
        s.u32(&mut io.data_seek_offset);
        s.u32(&mut io.data_read_offset);
        s.u32(&mut io.audio_play_offset);
        s.u32(&mut io.audio_loop_offset);
        s.u16(&mut io.audio_track);
        s.u8(&mut io.audio_volume);
        s.u32(&mut io.audio_resume_track);
        s.u32(&mut io.audio_resume_offset);
        s.bool(&mut io.audio_error);
        s.bool(&mut io.audio_play);
        s.bool(&mut io.audio_repeat);
        s.bool(&mut io.audio_busy);
        s.bool(&mut io.data_busy);
    }

    /// Discard buffered output samples.
    pub fn clear_samples(&mut self) {
        self.samples.clear();
    }

    /// `MSU1::readIO` ($00-3f,80-bf:2000-2007)
    pub fn read_io<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, _data: u8) -> u8 {
        self.run(host);
        match 0x2000 | (addr & 7) {
            0x2000 => {
                REVISION
                    | (self.io.audio_error as u8) << 3
                    | (self.io.audio_play as u8) << 4
                    | (self.io.audio_repeat as u8) << 5
                    | (self.io.audio_busy as u8) << 6
                    | (self.io.data_busy as u8) << 7
            }
            0x2001 => {
                if self.io.data_busy {
                    return 0;
                }
                let Some(f) = self.data_file.as_mut() else { return 0 };
                if f.end() {
                    return 0;
                }
                self.io.data_read_offset = self.io.data_read_offset.wrapping_add(1);
                f.read()
            }
            0x2002 => b'S',
            0x2003 => b'-',
            0x2004 => b'M',
            0x2005 => b'S',
            0x2006 => b'U',
            _ => b'1',
        }
    }

    /// `MSU1::writeIO` ($00-3f,80-bf:2000-2007)
    pub fn write_io<H: Host + ?Sized>(&mut self, host: &mut H, addr: u32, data: u8) {
        self.run(host);
        let d = data as u32;
        match 0x2000 | (addr & 7) {
            0x2000 => self.io.data_seek_offset = (self.io.data_seek_offset & 0xffffff00) | d,
            0x2001 => self.io.data_seek_offset = (self.io.data_seek_offset & 0xffff00ff) | d << 8,
            0x2002 => self.io.data_seek_offset = (self.io.data_seek_offset & 0xff00ffff) | d << 16,
            0x2003 => {
                self.io.data_seek_offset = (self.io.data_seek_offset & 0x00ffffff) | d << 24;
                self.io.data_read_offset = self.io.data_seek_offset;
                if let Some(f) = self.data_file.as_mut() {
                    f.seek(self.io.data_read_offset as u64);
                }
            }
            0x2004 => self.io.audio_track = (self.io.audio_track & 0xff00) | data as u16,
            0x2005 => {
                self.io.audio_track = (self.io.audio_track & 0x00ff) | (data as u16) << 8;
                self.io.audio_play = false;
                self.io.audio_repeat = false;
                self.io.audio_play_offset = 8;
                if self.io.audio_track as u32 == self.io.audio_resume_track {
                    self.io.audio_play_offset = self.io.audio_resume_offset;
                    self.io.audio_resume_track = !0;
                    self.io.audio_resume_offset = 0;
                }
                self.audio_open(host);
            }
            0x2006 => self.io.audio_volume = data,
            _ => {
                if self.io.audio_busy || self.io.audio_error {
                    return;
                }
                self.io.audio_play = data & 1 != 0;
                self.io.audio_repeat = data & 2 != 0;
                let audio_resume = data & 4 != 0;
                if !self.io.audio_play && audio_resume {
                    self.io.audio_resume_track = self.io.audio_track as u32;
                    self.io.audio_resume_offset = self.io.audio_play_offset;
                }
            }
        }
    }

    /// Number of buffered stereo frames.
    pub fn pending_frames(&self) -> usize {
        self.samples.len() / 2
    }

    /// Drains buffered samples as interleaved stereo i16 at 44100 Hz.
    pub fn take_samples(&mut self, out: &mut Vec<i16>) {
        out.extend(
            self.samples
                .drain(..)
                .map(|s| (s as f64 * 32768.0).round().clamp(-32768.0, 32767.0) as i16),
        );
    }

    /// Drains buffered samples as interleaved stereo f32 (bsnes' exact values) at 44100 Hz.
    pub fn take_samples_f32(&mut self, out: &mut Vec<f32>) {
        out.append(&mut self.samples);
    }
}
