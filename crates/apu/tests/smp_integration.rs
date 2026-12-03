//! SMP + DSP integration: IPL boot handshake, IPL upload protocol, audible output.

use apu::Smp;

const APU_FREQUENCY: u32 = 32040 * 768;
const CPU_FREQUENCY: u32 = 21_477_272;

/// The S-SMP boot ROM is not part of the repository: the tests read the developer's copy from
/// `testdata/firmware/ipl.rom` and are skipped when it is not there.
fn load_ipl() -> Option<[u8; 64]> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../testdata/firmware/ipl.rom");
    let Ok(data) = std::fs::read(path) else {
        eprintln!("skipping: {path} not found");
        return None;
    };
    Some(data.as_slice().try_into().expect("ipl.rom must be 64 bytes"))
}

fn new_smp() -> Option<Smp> {
    let mut smp = Smp::new();
    smp.load_iplrom(&load_ipl()?);
    smp.power(false, APU_FREQUENCY, CPU_FREQUENCY);
    Some(smp)
}

/// Advance the (virtual) S-CPU by `cpu_clocks` master clocks and catch the SMP up.
fn advance(smp: &mut Smp, cpu_clocks: i64) {
    smp.clock -= cpu_clocks * smp.frequency() as i64;
    smp.run();
}

/// Poll a port like a CPU busy-loop would, until `pred` holds (or panic after a timeout).
fn wait_port(smp: &mut Smp, port: u8, value: u8) {
    for _ in 0..200_000 {
        if smp.port_read(port) == value {
            return;
        }
        advance(smp, 48);
    }
    panic!("timeout waiting for port {port} == {value:#04x} (got {:#04x})", smp.port_read(port));
}

/// Emulate the CPU side of the IPL transfer protocol. `blocks` = (address, data).
fn ipl_upload(smp: &mut Smp, blocks: &[(u16, &[u8])], entry: u16) {
    wait_port(smp, 0, 0xaa);
    wait_port(smp, 1, 0xbb);
    let mut kick: u8 = 0xcc;
    for (addr, data) in blocks {
        smp.port_write(1, 1); // transfer
        smp.port_write(2, *addr as u8);
        smp.port_write(3, (*addr >> 8) as u8);
        smp.port_write(0, kick);
        wait_port(smp, 0, kick);
        let mut index: u8 = 0;
        for &b in data.iter() {
            smp.port_write(1, b);
            smp.port_write(0, index);
            wait_port(smp, 0, index);
            index = index.wrapping_add(1);
        }
        kick = index.wrapping_add(2);
        if kick == 0 {
            kick = 1;
        }
    }
    smp.port_write(1, 0); // execute
    smp.port_write(2, entry as u8);
    smp.port_write(3, (entry >> 8) as u8);
    smp.port_write(0, kick);
    wait_port(smp, 0, kick);
}

#[test]
fn ipl_boot_handshake() {
    let Some(mut smp) = new_smp() else { return };
    assert_eq!(smp.frequency(), 2_050_560);
    assert!((smp.sample_rate() - 32040.0).abs() < 1e-9);
    // The IPL clears $01-$EF (~2.4k SMP cycles ~= 2.4ms) then signals ready; run ~5ms.
    for _ in 0..500 {
        advance(&mut smp, 214);
    }
    assert_eq!(smp.port_read(0), 0xaa);
    assert_eq!(smp.port_read(1), 0xbb);
    // The SMP should be spinning in the `cmp $f4,#$cc; bne` loop inside the IPL ROM.
    assert!(smp.r.pc >= 0xffc0, "pc = {:#06x}", smp.r.pc);

    // DSP produced (silent) samples at ~32 kHz: 500*214 cpu clocks ~= 4.98 ms -> ~160 pairs.
    let mut out = Vec::new();
    smp.take_samples(&mut out);
    let pairs = out.len() / 2;
    assert!((150..=170).contains(&pairs), "pairs = {pairs}");
    assert!(out.iter().all(|&s| s == 0));
}

#[test]
fn ipl_upload_and_play_brr() {
    let Some(mut smp) = new_smp() else { return };

    #[rustfmt::skip]
    let program: Vec<u8> = {
        let mut p = Vec::new();
        let mut dsp = |reg: u8, val: u8| p.extend_from_slice(&[0x8f, reg, 0xf2, 0x8f, val, 0xf3]);
        dsp(0x6c, 0x20); // FLG: no reset, unmuted, echo writes disabled
        dsp(0x0c, 0x7f); // MVOLL
        dsp(0x1c, 0x7f); // MVOLR
        dsp(0x5d, 0x03); // DIR = $0300
        dsp(0x00, 0x7f); // V0 VOLL
        dsp(0x01, 0x7f); // V0 VOLR
        dsp(0x02, 0x00); // V0 PITCHL
        dsp(0x03, 0x10); // V0 PITCHH -> $1000 = native rate
        dsp(0x04, 0x00); // V0 SRCN
        dsp(0x05, 0x00); // V0 ADSR0 (GAIN mode)
        dsp(0x07, 0x7f); // V0 GAIN direct $7f
        dsp(0x5c, 0x00); // KOFF
        dsp(0x4c, 0x01); // KON voice 0
        p.extend_from_slice(&[0x2f, 0xfe]); // bra *
        p
    };
    let program_end = 0x0200 + program.len() as u16 - 2;
    let directory: [u8; 4] = [0x00, 0x04, 0x00, 0x04]; // start $0400, loop $0400
    // One BRR block: shift 12, filter 0, loop+end; square wave.
    let brr: [u8; 9] = [0xc3, 0x77, 0x77, 0x77, 0x77, 0x99, 0x99, 0x99, 0x99];

    ipl_upload(&mut smp, &[(0x0300, &directory), (0x0400, &brr), (0x0200, &program)], 0x0200);
    assert_eq!(&smp.aram()[0x0400..0x0409], &brr);
    assert_eq!(&smp.aram()[0x0300..0x0304], &directory);

    let mut out = Vec::new();
    smp.take_samples(&mut out); // discard boot/upload silence
    out.clear();

    // Run ~50ms of CPU time.
    for _ in 0..1000 {
        advance(&mut smp, 1074);
    }
    assert_eq!(smp.r.pc, program_end, "SMP should be parked in its idle loop");
    assert_eq!(smp.dsp.registers()[0x4c], 0x01);

    smp.take_samples(&mut out);
    let pairs = out.len() / 2;
    // 1000*1074 / 21477272 s * 32040 Hz ~= 1602 pairs. Like bsnes's, a resumed SMP that makes
    // no CPU I/O port access runs up to ~10ms (`SMP::step`'s forced sync, ~320 pairs) ahead
    // of the CPU, so the window's start and end can each be shifted by that much.
    assert!((1250..=1950).contains(&pairs), "pairs = {pairs}");
    let peak = out.iter().map(|&s| (s as i32).abs()).max().unwrap();
    let nonzero = out.iter().filter(|&&s| s != 0).count();
    eprintln!("pairs={pairs} peak={peak} nonzero={nonzero}");
    assert!(peak > 4000, "peak = {peak}");
    assert!(nonzero > out.len() / 2);
    // Left and right are identical for this setup.
    assert!(out.chunks(2).all(|c| c[0] == c[1]));
    // ENVX for voice 0 should reflect GAIN $7f -> env $7f0 >> 4 = $7f.
    assert_eq!(smp.dsp.registers()[0x08], 0x7f);
}

/// Rough throughput check: emulate 1 second of APU time (IPL idle loop + DSP).
/// Run with `cargo test -p apu --release -- --ignored --nocapture`.
#[test]
#[ignore]
fn bench_one_second() {
    let Some(mut smp) = new_smp() else { return };
    let start = std::time::Instant::now();
    let mut out = Vec::with_capacity(70000);
    for _ in 0..(CPU_FREQUENCY / 1364) {
        advance(&mut smp, 1364);
        smp.take_samples(&mut out);
    }
    eprintln!("1s emulated in {:?}, {} sample pairs", start.elapsed(), out.len() / 2);
}
