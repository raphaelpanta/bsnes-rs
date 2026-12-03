//! Byte-exact comparison of the HLE chips against traces recorded from the original
//! bsnes C/C++ sources (dsp1emu.cpp, dsp2 opcodes, dsp4emu.c, st0010 opcodes) compiled
//! natively. The generator is `tests/fixtures/hle_reference_harness.cpp`.

use necdsp::{Dsp1, Dsp2, Dsp4, St0010};
use serde_json::Value;

enum Chip {
    D1(Dsp1),
    D2(Dsp2),
    D4(Dsp4),
    St(St0010),
}

impl Chip {
    fn read(&mut self, a: u32) -> u8 {
        match self {
            Chip::D1(c) => c.read(a, 0),
            Chip::D2(c) => c.read(a, 0),
            Chip::D4(c) => c.read(a, 0),
            Chip::St(c) => c.read(a, 0),
        }
    }
    fn write(&mut self, a: u32, d: u8) {
        match self {
            Chip::D1(c) => c.write(a, d),
            Chip::D2(c) => c.write(a, d),
            Chip::D4(c) => c.write(a, d),
            Chip::St(c) => c.write(a, d),
        }
    }
}

fn run(chip_name: &str) {
    let data: Value =
        serde_json::from_str(include_str!("fixtures/hle_reference.json")).expect("fixture json");
    let mut count = 0;
    for scen in data.as_array().unwrap() {
        if scen["chip"] != chip_name {
            continue;
        }
        count += 1;
        let name = scen["name"].as_str().unwrap();
        let mut chip = match chip_name {
            "dsp1" => Chip::D1(Dsp1::new()),
            "dsp2" => Chip::D2(Dsp2::new()),
            "dsp4" => Chip::D4(Dsp4::new()),
            _ => Chip::St(St0010::new()),
        };
        for (n, op) in scen["ops"].as_array().unwrap().iter().enumerate() {
            let op = op.as_array().unwrap();
            match op[0].as_str().unwrap() {
                "w" => chip.write(op[1].as_u64().unwrap() as u32, op[2].as_u64().unwrap() as u8),
                "r" => {
                    let got = chip.read(op[1].as_u64().unwrap() as u32);
                    let want = op[2].as_u64().unwrap() as u8;
                    assert_eq!(got, want, "{name}: op #{n} read addr {} mismatch", op[1]);
                }
                "ram" => {
                    let hex = op[1].as_str().unwrap();
                    let Chip::St(st) = &chip else { panic!() };
                    for i in 0..0x1000 {
                        let want = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap();
                        assert_eq!(st.ram[i], want, "{name}: op #{n} ram[{i:#x}] mismatch");
                    }
                }
                other => panic!("unknown op {other}"),
            }
        }
    }
    assert!(count > 0, "no scenarios for {chip_name}");
}

#[test]
fn dsp1_matches_bsnes() {
    run("dsp1");
}

#[test]
fn dsp2_matches_bsnes() {
    run("dsp2");
}

#[test]
fn dsp4_matches_bsnes() {
    run("dsp4");
}

#[test]
fn st0010_matches_bsnes() {
    run("st0010");
}
