//! ST018 glue test: a tiny ARM program polls the bridge status, reads the
//! byte the S-CPU wrote to $3802, adds one, returns it via the ARM->CPU
//! latch ($3800) and raises the signal flag.

use armdsp::ArmDsp;

const CPU_FREQ: u32 = 21_477_272;

fn program() -> Vec<u32> {
    vec![
        0xE3A0_0101, // 00: mov  r0, #0x40000000
        0xE5D0_1020, // 04: loop: ldrb r1, [r0, #0x20]   ; bridge status
        0xE311_0008, // 08: tst  r1, #8                  ; cputoarm.ready
        0x0AFF_FFFC, // 0c: beq  loop
        0xE5D0_2010, // 10: ldrb r2, [r0, #0x10]         ; cputoarm.data
        0xE282_2001, // 14: add  r2, r2, #1
        0xE5C0_2000, // 18: strb r2, [r0]                ; armtocpu
        0xE5C0_2010, // 1c: strb r2, [r0, #0x10]         ; signal
        0xEAFF_FFF7, // 20: b    loop
    ]
}

fn advance(dsp: &mut ArmDsp, cpu_clocks: i64) {
    dsp.clock -= cpu_clocks * dsp.frequency() as i64;
    dsp.run();
}

#[test]
fn bridge_handshake() {
    let mut dsp = ArmDsp::new();
    assert_eq!(dsp.frequency(), 21_440_000);
    for (i, w) in program().iter().enumerate() {
        dsp.program_rom[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    let mut seeded = false;
    dsp.power(CPU_FREQ, |ram| {
        seeded = true;
        ram.fill(0x55)
    });
    assert!(seeded);
    assert!(dsp.program_ram.iter().all(|&b| b == 0x55));

    // Before the 65536-clock reset sequence completes, ready (bit 7) is clear.
    assert_eq!(dsp.read(0x3804, 0) & 0x80, 0);
    advance(&mut dsp, 10_000);
    assert_eq!(dsp.read(0x3804, 0) & 0x80, 0);
    advance(&mut dsp, 70_000);
    let status = dsp.read(0x3804, 0);
    assert_eq!(status, 0x80, "ready, no data pending");
    // caught up, except that (as in bsnes) an instruction whose bridge access would come at or
    // after the CPU's time waits for the CPU: at most one instruction behind
    assert!(dsp.clock > -16 * CPU_FREQ as i64);

    for value in [0x41u8, 0xff, 0x00] {
        // CPU -> ARM
        dsp.write(0x3802, value);
        assert_eq!(dsp.read(0x3804, 0) & 0x08, 0x08, "cputoarm.ready visible before ARM runs");
        advance(&mut dsp, 200);
        let status = dsp.read(0x3804, 0);
        assert_eq!(status, 0x80 | 0x04 | 0x01, "armtocpu ready + signal, cputoarm consumed");
        // ARM -> CPU (also mirrored: a0 ignored, bank bits ignored)
        assert_eq!(dsp.read(0x00_3801 | 0x3f_0000, 0), value.wrapping_add(1));
        assert_eq!(dsp.read(0x3804, 0), 0x84, "armtocpu latch consumed");
        assert_eq!(dsp.read(0x3800, 0), 0x00, "empty latch reads 0");
        // reading $3802 acknowledges the signal
        dsp.read(0x3802, 0);
        assert_eq!(dsp.read(0x3804, 0), 0x80);
    }

    // Soft reset via $3804: holding reset drops ready; releasing it restarts
    // the 65536-clock sequence.
    dsp.write(0x3804, 1);
    assert_eq!(dsp.read(0x3804, 0), 0x00);
    advance(&mut dsp, 100_000);
    assert_eq!(dsp.read(0x3804, 0), 0x00, "held in reset");
    dsp.write(0x3804, 0);
    advance(&mut dsp, 100_000);
    assert_eq!(dsp.read(0x3804, 0), 0x80);
    dsp.write(0x3802, 0x10);
    advance(&mut dsp, 200);
    assert_eq!(dsp.read(0x3800, 0), 0x11);

    // program RAM is untouched by the soft reset; firmware() = PROM ++ DROM.
    assert!(dsp.program_ram.iter().all(|&b| b == 0x55));
    let fw = dsp.firmware();
    assert_eq!(fw.len(), 160 * 1024);
    assert_eq!(&fw[0..4], &0xE3A0_0101u32.to_le_bytes());
}

#[test]
fn program_ram_writes() {
    // word + byte stores to program RAM ($E0000000).
    let prog: [u32; 8] = [
        0xE3A0_020E, // mov r0, #0xe0000000
        0xE59F_1010, // ldr r1, [pc, #16]  ; =0x12345678 (literal at 0x1c)
        0xE580_1004, // str r1, [r0, #4]
        0xE5C0_1009, // strb r1, [r0, #9]
        0xEAFF_FFFE, // b .
        0, 0,
        0x1234_5678,
    ];
    let mut dsp = ArmDsp::new();
    for (i, w) in prog.iter().enumerate() {
        dsp.program_rom[i * 4..i * 4 + 4].copy_from_slice(&w.to_le_bytes());
    }
    dsp.power(CPU_FREQ, |ram| ram.fill(0));
    advance(&mut dsp, 70_000);
    assert_eq!(&dsp.program_ram[4..8], &0x1234_5678u32.to_le_bytes());
    assert_eq!(dsp.program_ram[9], 0x78);
}
