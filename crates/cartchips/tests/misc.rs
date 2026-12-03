use cartchips::*;
use std::collections::HashMap;

struct TestHost {
    now: i64,
    files: HashMap<String, Vec<u8>>,
    cpu_active: bool,
}
impl TestHost {
    fn new() -> Self {
        Self { now: 0, files: HashMap::new(), cpu_active: true }
    }
}
impl Host for TestHost {
    fn cpu_read_dma(&mut self, _: u32, d: u8) -> u8 {
        d
    }
    fn cpu_write_dma(&mut self, _: u32, _: u8) {}
    fn now(&self) -> i64 {
        self.now
    }
    fn open_stream(&mut self, name: &str) -> Option<Box<dyn Stream>> {
        self.files.get(name).map(|d| Box::new(MemoryStream::new(d.clone())) as Box<dyn Stream>)
    }
    fn cpu_active(&self) -> bool {
        self.cpu_active
    }
}

const CPU: u32 = 21_477_272;
// 2026-12-01 13:45:07 UTC, a Tuesday
const T: i64 = 1_796_132_707;

#[test]
fn localtime_matches_known_date() {
    let t = localtime(T, 0);
    assert_eq!((t.year + 1900, t.mon + 1, t.mday, t.hour, t.min, t.sec, t.wday), (2026, 12, 1, 13, 45, 7, 2));
}

// ------------------------------------------------------------------- OBC1

#[test]
fn obc1_layout() {
    let h = &mut NullHost;
    let mut o = Obc1::new();
    o.ram = vec![0; 0x2000];
    o.power();
    o.write(h, 0x7ff5, 0x00); // baseptr 0x1c00
    o.write(h, 0x7ff6, 0x05); // object 5, shift 2
    for i in 0..4 {
        o.write(h, 0x7ff0 + i, 0x10 + i as u8);
    }
    o.write(h, 0x7ff4, 0x03);
    assert_eq!(&o.ram[0x1c14..0x1c18], &[0x10, 0x11, 0x12, 0x13]);
    assert_eq!(o.ram[0x1c00 + 1 + 0x200], 0x0c);
    assert_eq!(o.ram[0x1ff5], 0x00);
    assert_eq!(o.ram[0x1ff6], 0x05);
    assert_eq!(o.read(h, 0x7ff2, 0), 0x12);
    assert_eq!(o.read(h, 0x7ff4, 0), 0x0c);

    o.write(h, 0x7ff5, 0x01); // baseptr 0x1800
    o.write(h, 0x7ff6, 0x7f); // object 127, shift 6
    o.write(h, 0x7ff1, 0xaa);
    o.write(h, 0x7ff4, 0x02);
    assert_eq!(o.ram[0x1800 + 127 * 4 + 1], 0xaa);
    assert_eq!(o.ram[0x1800 + 31 + 0x200], 0x80);
    // power() restores pointer state from RAM
    let mut o2 = Obc1::new();
    o2.ram = o.ram.clone();
    o2.power();
    assert_eq!(o2.read(h, 0x1ff1, 0), 0xaa);
    // plain RAM access
    o.write(h, 0x6123, 0x77);
    assert_eq!(o.read(h, 0x0123, 0), 0x77);
}

// -------------------------------------------------------------- Sharp RTC

#[test]
fn sharprtc_readout() {
    let mut h = TestHost::new();
    let mut r = SharpRtc::new();
    r.power(CPU);
    r.synchronize(&h, T);
    r.write(&mut h, 0x2801, 0x0d);
    let mut out = vec![];
    for _ in 0..15 {
        out.push(r.read(&mut h, 0x2800, 0));
    }
    // 15, sec lo/hi, min lo/hi, hour lo/hi, day lo/hi, month, year lo/mid/hi (year = 900 + tm_year = 1026), weekday, 15
    assert_eq!(out, vec![15, 7, 0, 5, 4, 3, 1, 1, 0, 12, 6, 2, 10, 2, 15]);
    assert_eq!(r.read(&mut h, 0x2800, 0), 15); // restarts: start marker, then digits
    assert_eq!(r.read(&mut h, 0x2800, 0), 7);

    // one second of chip time
    r.clock -= CPU as i64;
    r.run(&mut h);
    assert_eq!(r.second, 8);
}

#[test]
fn sharprtc_write_and_save_load() {
    let mut h = TestHost::new();
    let mut r = SharpRtc::new();
    r.power(CPU);
    // command 0x0e, 0 -> write mode; digits: 59s 59m 23h 28d 2mo year 1024 (=2024 offset 1000)
    r.write(&mut h, 1, 0x0e);
    r.write(&mut h, 1, 0x00);
    for d in [9, 5, 9, 5, 3, 2, 8, 2, 2, 4, 2, 10] {
        r.write(&mut h, 1, d);
    }
    assert_eq!((r.second, r.minute, r.hour, r.day, r.month, r.year), (59, 59, 23, 28, 2, 1024));
    // 2024-02-28 is a Wednesday
    assert_eq!(r.weekday, 3);
    let saved = r.save(1000);
    let mut r2 = SharpRtc::new();
    r2.load(&saved, 1000 + 2); // two seconds later -> 2024 leap day 00:00:01
    assert_eq!((r2.second, r2.minute, r2.hour, r2.day, r2.month), (1, 0, 0, 29, 2));
}

// -------------------------------------------------------------- Epson RTC

fn epson_tick(r: &mut EpsonRtc, h: &mut TestHost, n: i64) {
    r.clock -= n * CPU as i64;
    r.run(h);
}

#[test]
fn epsonrtc_readout() {
    let mut h = TestHost::new();
    let mut r = EpsonRtc::new();
    r.power(CPU);
    r.synchronize(&h, T);
    r.write(&mut h, 0x4840, 1); // chip select, ready
    assert_eq!(r.read(&mut h, 0x4842, 0), 0x80);
    r.write(&mut h, 0x4841, 0x0c); // read mode
    assert_eq!(r.read(&mut h, 0x4842, 0), 0x00);
    epson_tick(&mut r, &mut h, 9);
    r.write(&mut h, 0x4841, 0x00); // seek offset 0
    epson_tick(&mut r, &mut h, 9);
    let mut out = vec![];
    for _ in 0..13 {
        out.push(r.read(&mut h, 0x4841, 0));
        assert_eq!(r.read(&mut h, 0x4841, 0), 0, "not ready immediately after a read");
        epson_tick(&mut r, &mut h, 9);
    }
    // 1:45:07 PM (12h mode, meridian bit 2 of hourhi), resync bit 3 set; 01-12-26 Tue
    assert_eq!(out, vec![7, 0 | 8, 5, 4 | 8, 1, 0 | 4 | 8, 1, 0 | 8, 2, 1 | 8, 6, 2, 2 | 8]);
}

#[test]
fn epsonrtc_ticks_and_save_load() {
    let mut h = TestHost::new();
    let mut r = EpsonRtc::new();
    r.power(CPU);
    // write 24h mode, calendar on via the serial protocol
    r.write(&mut h, 0, 1);
    r.write(&mut h, 1, 0x03);
    epson_tick(&mut r, &mut h, 9);
    r.write(&mut h, 1, 13);
    epson_tick(&mut r, &mut h, 9);
    r.write(&mut h, 1, 0x2); // reg13: calendar
    epson_tick(&mut r, &mut h, 9);
    r.write(&mut h, 1, 0x0); // reg14
    epson_tick(&mut r, &mut h, 9);
    r.write(&mut h, 1, 0x4); // reg15: 24h
    epson_tick(&mut r, &mut h, 9);
    assert_eq!((r.calendar, r.atime), (1, 1));
    // 23:59:59, Dec 31 '99
    r.secondlo = 9; r.secondhi = 5; r.minutelo = 9; r.minutehi = 5; r.hourlo = 3; r.hourhi = 2;
    r.daylo = 1; r.dayhi = 3; r.monthlo = 2; r.monthhi = 1; r.yearlo = 9; r.yearhi = 9; r.weekday = 5;
    // run one full second of RTC clocks
    epson_tick(&mut r, &mut h, EpsonRtc::FREQUENCY as i64);
    assert_eq!((r.secondhi, r.secondlo, r.minutehi, r.minutelo, r.hourhi, r.hourlo), (0, 0, 0, 0, 0, 0));
    assert_eq!((r.dayhi, r.daylo, r.monthhi, r.monthlo, r.yearhi, r.yearlo, r.weekday), (0, 1, 0, 1, 0, 0, 6));

    let saved = r.save(5000);
    let mut r2 = EpsonRtc::new();
    r2.load(&saved, 5000 + 86400 + 3600 + 61);
    assert_eq!((r2.dayhi, r2.daylo, r2.hourlo, r2.minutelo, r2.secondlo), (0, 2, 1, 1, 1));
}

// ------------------------------------------------------------------ MSU-1

fn pcm(loop_point: u32, samples: &[(i16, i16)]) -> Vec<u8> {
    let mut v = b"MSU1".to_vec();
    v.extend(loop_point.to_le_bytes());
    for (l, r) in samples {
        v.extend(l.to_le_bytes());
        v.extend(r.to_le_bytes());
    }
    v
}

fn msu_samples(m: &mut Msu1, h: &mut TestHost, n: i64) -> Vec<i16> {
    m.clock -= n * CPU as i64;
    m.run(h);
    let mut out = vec![];
    m.take_samples(&mut out);
    out
}

#[test]
fn msu1_data_port() {
    let mut h = TestHost::new();
    h.files.insert("msu1/data.rom".into(), (0..=255u8).collect());
    let mut m = Msu1::new();
    m.power(&mut h, CPU);
    let id: Vec<u8> = (2..8).map(|a| m.read_io(&mut h, 0x2000 + a, 0)).collect();
    assert_eq!(id, b"S-MSU1");
    assert_eq!(m.read_io(&mut h, 0x2001, 0), 0);
    assert_eq!(m.read_io(&mut h, 0x2001, 0), 1);
    for (i, b) in 0xfcu32.to_le_bytes().iter().enumerate() {
        m.write_io(&mut h, 0x2000 + i as u32, *b);
    }
    assert_eq!(m.read_io(&mut h, 0x2001, 0), 0xfc);
    assert_eq!(m.read_io(&mut h, 0x2001, 0), 0xfd);
    assert_eq!(m.read_io(&mut h, 0x2001, 0), 0xfe);
    assert_eq!(m.read_io(&mut h, 0x2001, 0), 0xff);
    assert_eq!(m.read_io(&mut h, 0x2001, 0), 0x00, "end of file");
    // status: revision 2, audio error (no track 0)
    assert_eq!(m.read_io(&mut h, 0x2000, 0), 0x02 | 0x08);
}

#[test]
fn msu1_audio_playback() {
    let mut h = TestHost::new();
    let samples: Vec<(i16, i16)> = (0..6).map(|i| (1000 * (i + 1), -500 * (i + 1))).collect();
    h.files.insert("msu1/track-258.pcm".into(), pcm(2, &samples));
    let mut m = Msu1::new();
    m.power(&mut h, CPU);
    m.write_io(&mut h, 0x2004, 0x02);
    m.write_io(&mut h, 0x2005, 0x01); // track 258
    assert_eq!(m.read_io(&mut h, 0x2000, 0), 0x02, "track opened ok");
    m.write_io(&mut h, 0x2006, 0xff);
    m.write_io(&mut h, 0x2007, 0x01); // play, no repeat
    assert_eq!(m.read_io(&mut h, 0x2000, 0) & 0x10, 0x10);
    let out = msu_samples(&mut m, &mut h, 8);
    let expect: Vec<i16> = samples.iter().flat_map(|&(l, r)| [l, r]).chain([0, 0, 0, 0]).collect();
    assert_eq!(out, expect);
    assert_eq!(m.read_io(&mut h, 0x2000, 0) & 0x10, 0, "stopped at end");

    // repeat: after the end, loops to sample index 2 (byte 8 + 2*4)
    m.write_io(&mut h, 0x2005, 0x01);
    m.write_io(&mut h, 0x2007, 0x03);
    let out = msu_samples(&mut m, &mut h, 10);
    let lr = |i: usize| [samples[i].0, samples[i].1];
    let mut expect = vec![];
    for i in 0..6 { expect.extend(lr(i)); }
    expect.extend([0, 0]); // end-of-file iteration seeks (silent)
    for i in 2..5 { expect.extend(lr(i)); }
    assert_eq!(out, expect);

    // half volume
    m.write_io(&mut h, 0x2005, 0x01);
    m.write_io(&mut h, 0x2006, 0x80);
    m.write_io(&mut h, 0x2007, 0x01);
    let out = msu_samples(&mut m, &mut h, 1);
    assert_eq!(out, vec![(1000.0f64 * 128.0 / 255.0).round() as i16, (-500.0f64 * 128.0 / 255.0).round() as i16]);

    // pause with resume, then reselect the track resumes at the same offset
    m.write_io(&mut h, 0x2007, 0x04);
    m.write_io(&mut h, 0x2006, 0xff);
    m.write_io(&mut h, 0x2005, 0x01);
    m.write_io(&mut h, 0x2007, 0x01);
    let out = msu_samples(&mut m, &mut h, 1);
    assert_eq!(out, lr(1).to_vec());

    // missing track -> audio error, play ignored
    m.write_io(&mut h, 0x2004, 0x07);
    m.write_io(&mut h, 0x2005, 0x00);
    m.write_io(&mut h, 0x2007, 0x01);
    assert_eq!(m.read_io(&mut h, 0x2000, 0), 0x0a);
}

// ------------------------------------------------------------ BS Memory

fn flash() -> BsMemory {
    let mut b = BsMemory::new();
    b.rom = false;
    b.memory = vec![0xff; 0x100000];
    assert!(b.load());
    b.power(CPU);
    b
}

#[test]
fn bsmemory_read_id() {
    let mut h = TestHost::new();
    let mut b = flash();
    b.write(&mut h, 0, 0x90);
    let id: Vec<u8> = (0..4).map(|a| b.read(&mut h, a, 0)).collect();
    assert_eq!(id, vec![0xb0, 0xa8, 0x63, 0x20]);
    assert_eq!(b.read(&mut h, 10, 0), 0x63);
    b.write(&mut h, 0, 0xff);
    assert_eq!(b.read(&mut h, 0, 0), 0xff);
}

#[test]
fn bsmemory_program_byte() {
    let mut h = TestHost::new();
    let mut b = flash();
    // locked + not writable -> fails
    b.write(&mut h, 0x12345, 0x10);
    b.write(&mut h, 0x12345, 0x5a);
    assert_eq!(b.read(&mut h, 0, 0), 0x80 | 0x20 | 0x10, "compatible status: ready + failed");
    assert_eq!(b.memory[0x12345], 0xff);
    b.write(&mut h, 0, 0x50); // clear status
    assert_eq!(b.read(&mut h, 0, 0), 0x80);

    b.set_writable(true);
    b.write(&mut h, 0x12345, 0x40);
    b.write(&mut h, 0x12345, 0x5a);
    assert_eq!(b.read(&mut h, 0, 0), 0x80);
    assert_eq!(b.memory[0x12345], 0x5a);
    // programming can only clear bits
    b.write(&mut h, 0x12345, 0x10);
    b.write(&mut h, 0x12345, 0xa5);
    assert_eq!(b.memory[0x12345], 0x00);
    b.write(&mut h, 0, 0xff);
    assert_eq!(b.read(&mut h, 0x12345, 0), 0x00);
    // write word (0xfb): a0 toggles
    // (cmd, value lo @even addr, value hi, target address = 3rd write's address)
    b.write(&mut h, 0x20000, 0xfb);
    b.write(&mut h, 0x20000, 0x34);
    b.write(&mut h, 0x20005, 0x12);
    assert_eq!(&b.memory[0x20004..0x20006], &[0x12, 0x34]);
}

#[test]
fn bsmemory_erase() {
    let mut h = TestHost::new();
    let mut b = flash();
    b.set_writable(true);
    b.memory[0x30000..0x40000].fill(0x00);
    b.memory[0x40000] = 0x00;

    // erase block 3 while the CPU is active -> asynchronous
    b.write(&mut h, 0x30000, 0x20);
    b.write(&mut h, 0x30000, 0xd0);
    assert_eq!(b.read(&mut h, 0, 0) & 0x80, 0, "busy");
    b.write(&mut h, 0, 0x71); // extended status
    assert_eq!(b.read(&mut h, 0x30002, 0) & 0x80, 0);
    // 100ms in: still busy
    b.clock -= 100_000 * CPU as i64;
    b.run(&mut h);
    assert_eq!(b.memory[0x30000], 0x00);
    // after > 300ms + 10ms: erased and ready
    b.clock -= 320_000 * CPU as i64;
    b.run(&mut h);
    assert!(b.memory[0x30000..0x40000].iter().all(|&x| x == 0xff));
    assert_eq!(b.memory[0x40000], 0x00, "other block untouched");
    assert_eq!(b.read(&mut h, 0x30002, 0), 0x80 | 0x40, "ready + unlocked");

    // synchronous erase when another thread (cpu inactive) issues it
    h.cpu_active = false;
    b.write(&mut h, 0x40000, 0x20);
    b.write(&mut h, 0x40000, 0xd0);
    assert_eq!(b.memory[0x40000], 0xff);

    // bad confirm byte -> failure bits
    b.write(&mut h, 0, 0x20);
    b.write(&mut h, 0, 0x00);
    b.write(&mut h, 0, 0x70);
    assert_eq!(b.read(&mut h, 0, 0), 0x80 | 0x20 | 0x10);

    let meta = b.metadata_bml().unwrap();
    assert!(meta.contains("    id: 3\n    erased: 2\n    locked: false"));
    let mut b2 = flash();
    b2.apply_metadata_bml(&meta);
    assert_eq!(b2.metadata_bml().unwrap(), meta);
}

#[test]
fn bsmemory_page_buffer() {
    let mut h = TestHost::new();
    let mut b = flash();
    b.set_writable(true);
    // sequential load of 3 bytes (count-1 = 2) to the page buffer
    b.write(&mut h, 0, 0xe0);
    b.write(&mut h, 0, 0x02);
    b.write(&mut h, 0, 0x00);
    b.write(&mut h, 0x10, 0xaa);
    b.write(&mut h, 0x11, 0xbb);
    b.write(&mut h, 0x12, 0xcc);
    b.write(&mut h, 0, 0x75);
    assert_eq!([b.read(&mut h, 0x10, 0), b.read(&mut h, 0x11, 0), b.read(&mut h, 0x12, 0)], [0xaa, 0xbb, 0xcc]);
    // write page to flash: 0x0c, count lo, count hi, start address (count 2 -> 3 bytes)
    b.write(&mut h, 0, 0x0c);
    b.write(&mut h, 0, 0x02);
    b.write(&mut h, 0x50010, 0x00);
    assert_eq!(&b.memory[0x50010..0x50013], &[0xaa, 0xbb, 0xcc]);
}

#[test]
fn bsmemory_rom() {
    let mut h = TestHost::new();
    let mut b = BsMemory::new();
    b.memory = (0..0x80000u32).map(|i| (i >> 12) as u8).collect();
    assert!(b.load());
    b.power(CPU);
    assert_eq!(b.read(&mut h, 0x81000, 0), 0x01);
    b.write(&mut h, 0, 0x90);
    assert_eq!(b.read(&mut h, 0, 0), 0x00);
}

// -------------------------------------------------------------------- MCC

#[test]
fn mcc_mapping() {
    let mut h = TestHost::new();
    let mut bs = flash();
    let mut m = Mcc::new();
    m.rom = (0..0x100000u32).map(|i| (i >> 15) as u8).collect();
    m.psram = vec![0; 0x80000];
    m.power(&mut bs);
    // default: rom at 00-3f:8000-ffff, psram (mapping 1, psram_mapping 3) at 70-77:0000-ffff
    assert_eq!(m.mcu_read(&mut h, &mut bs, 0x018000, 0), 1);
    m.mcu_write(&mut h, &mut bs, 0x701234, 0x42);
    assert_eq!(m.psram[0x01234], 0x42);
    assert_eq!(m.mcu_read(&mut h, &mut bs, 0x701234, 0), 0x42);
    // registers latch on commit
    m.write(&mut h, &mut bs, 0x0d5000, 0x80); // externally writable
    assert_eq!(m.read(&mut h, 0x0d5000, 0), 0x00);
    assert!(!bs.writable());
    m.write(&mut h, &mut bs, 0x0e5000, 0x80); // commit
    assert_eq!(m.read(&mut h, 0x0d5000, 0), 0x80);
    assert!(bs.writable());
    // BS memory at c0-ff
    bs.memory[0x0123] = 0x99;
    assert_eq!(m.mcu_read(&mut h, &mut bs, 0xc00123, 0), 0x99);
}

// ------------------------------------------------------- Event / DIP / BS-X

#[test]
fn event_timer() {
    let mut h = TestHost::new();
    let dip = Dip::new(0x01);
    let mut e = Event::new();
    e.board = EventBoard::PowerFest94;
    e.rom[1] = vec![0x11; 0x8000];
    e.power(CPU, dip.value);
    assert_eq!(e.timer, 4 * 60);
    e.write(&mut h, 0x206000, 0x09);
    assert_eq!(e.mcu_read(&mut h, 0x008000, 0xee), 0x11);
    e.clock -= 239 * CPU as i64;
    e.run(&mut h);
    assert_eq!(e.read(&mut h, 0x106000, 0), 0);
    e.clock -= CPU as i64;
    e.run(&mut h);
    assert_eq!(e.read(&mut h, 0x106000, 0), 0x02);
}

#[test]
fn satellaview_rtc() {
    let mut h = TestHost::new();
    h.now = T;
    let mut s = Satellaview::new();
    s.write(&mut h, 0x2191, 0);
    let v: Vec<u8> = (0..18).map(|_| s.read(&mut h, 0x2192, 0)).collect();
    assert_eq!(&v[10..13], &[7, 45, 13]);
    assert_eq!(&v[5..7], &[1, 1]);
}

#[test]
fn s21fx_boot_vector() {
    let mut h = TestHost::new();
    let mut f = S21fx::new(CPU, 0x8000, None);
    assert_eq!(f.read(&mut h, 0xfffc, 0), 0x84);
    assert_eq!(f.read(&mut h, 0xfffd, 0), 0x21);
    assert_eq!(f.read(&mut h, 0xfffc, 0), 0x00);
    assert_eq!(f.read(&mut h, 0xfffd, 0), 0x80);
    assert_eq!(f.read(&mut h, 0x2184, 0), 0x6c);
    f.connected = true;
    f.link_write(0x5a);
    assert_eq!(f.read(&mut h, 0x21fe, 0), 0xe0);
    assert_eq!(f.read(&mut h, 0x21ff, 0), 0x5a);
    f.write(&mut h, 0x21ff, 0x33);
    assert!(f.link_readable());
    assert_eq!(f.link_read(), 0x33);
}
