//! SPC700 core validation against the SingleStepTests spc700 suite
//! (https://github.com/SingleStepTests/spc700), expected at `<workspace>/testdata/spc700/v1/XX.json`.
//! Skips (passes) if the test data is absent.

use apu::spc700::{Registers, Spc700};
use serde_json::Value;
use std::path::PathBuf;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Read,
    Write,
    Wait,
}

struct TestCpu {
    r: Registers,
    ram: Vec<u8>,
    log: Vec<(Option<u16>, Option<u8>, Kind)>,
}

impl Spc700 for TestCpu {
    fn regs(&self) -> &Registers {
        &self.r
    }
    fn regs_mut(&mut self) -> &mut Registers {
        &mut self.r
    }
    fn idle(&mut self) {
        self.log.push((None, None, Kind::Wait));
    }
    fn read(&mut self, address: u16) -> u8 {
        let d = self.ram[address as usize];
        self.log.push((Some(address), Some(d), Kind::Read));
        d
    }
    fn write(&mut self, address: u16, data: u8) {
        self.ram[address as usize] = data;
        self.log.push((Some(address), Some(data), Kind::Write));
    }
}

/// Opcodes where bsnes (the reference) is known to deviate from the suite's per-cycle
/// bus log, while final state and cycle count still match. Filled in from test results;
/// see comments per entry.
///
/// `(dp)+Y` read opcodes (OR/AND/EOR/CMP/ADC/SBC/MOV A,(dp)+Y): the suite places the idle
/// cycle *before* the two pointer reads (`fetch, fetch, idle, load lo, load hi, read`), while
/// bsnes `instructionIndirectIndexedRead` does `fetch, fetch, load lo, load hi, idle, read`.
/// Same total cycle count and final state; only the sub-instruction ordering differs. bsnes is
/// the reference, so the port keeps bsnes ordering. (The write form, $D7, matches the suite.)
const BUS_LOG_WHITELIST: &[u8] = &[0x17, 0x37, 0x57, 0x77, 0x97, 0xb7, 0xf7];

/// Opcodes whose final state / cycle count deviate (bsnes is the reference).
const STATE_WHITELIST: &[u8] = &[];

fn testdata_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/spc700/v1")
}

fn u(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or_else(|| panic!("missing {k}"))
}

#[test]
fn spc700_single_step_tests() {
    let dir = testdata_dir();
    if !dir.exists() {
        eprintln!("SingleStepTests spc700 data not found at {}; skipping", dir.display());
        return;
    }
    let mut total = 0usize;
    let mut passed = 0usize;
    let mut bus_mismatch = 0usize;
    let mut failures: Vec<String> = Vec::new();
    let mut failing_ops: Vec<(u8, usize)> = Vec::new();
    let mut bus_ops: Vec<(u8, usize)> = Vec::new();
    let mut cpu = TestCpu { r: Registers::default(), ram: vec![0; 0x10000], log: Vec::with_capacity(64) };

    for op in 0..=255u8 {
        let path = dir.join(format!("{op:02x}.json"));
        let Ok(text) = std::fs::read_to_string(&path) else {
            eprintln!("missing {}", path.display());
            continue;
        };
        let tests: Vec<Value> = serde_json::from_str(&text).unwrap();
        let mut op_fail = 0;
        let mut op_bus = 0;
        for t in &tests {
            total += 1;
            let ini = &t["initial"];
            let fin = &t["final"];
            cpu.r = Registers::default();
            cpu.r.pc = u(ini, "pc") as u16;
            cpu.r.a = u(ini, "a") as u8;
            cpu.r.x = u(ini, "x") as u8;
            cpu.r.y = u(ini, "y") as u8;
            cpu.r.s = u(ini, "sp") as u8;
            cpu.r.p.set_bits(u(ini, "psw") as u8);
            for e in ini["ram"].as_array().unwrap() {
                cpu.ram[e[0].as_u64().unwrap() as usize] = e[1].as_u64().unwrap() as u8;
            }
            cpu.log.clear();
            let cycles = t["cycles"].as_array().unwrap();
            cpu.main();
            // WAIT/STOP: bsnes loops forever; each main() call is one loop iteration.
            while (op == 0xef || op == 0xff) && cpu.log.len() < cycles.len() {
                cpu.main();
            }

            let mut errs = Vec::new();
            let chk = |name: &str, got: u64, exp: u64, errs: &mut Vec<String>| {
                if got != exp {
                    errs.push(format!("{name}: got {got:#x} exp {exp:#x}"));
                }
            };
            chk("pc", cpu.r.pc as u64, u(fin, "pc"), &mut errs);
            chk("a", cpu.r.a as u64, u(fin, "a"), &mut errs);
            chk("x", cpu.r.x as u64, u(fin, "x"), &mut errs);
            chk("y", cpu.r.y as u64, u(fin, "y"), &mut errs);
            chk("sp", cpu.r.s as u64, u(fin, "sp"), &mut errs);
            chk("psw", cpu.r.p.bits() as u64, u(fin, "psw"), &mut errs);
            for e in fin["ram"].as_array().unwrap() {
                let a = e[0].as_u64().unwrap() as usize;
                chk(&format!("ram[{a:#06x}]"), cpu.ram[a] as u64, e[1].as_u64().unwrap(), &mut errs);
            }
            chk("cycles", cpu.log.len() as u64, cycles.len() as u64, &mut errs);

            // Per-cycle bus log (address + kind; data for reads/writes).
            let mut bus_ok = cpu.log.len() == cycles.len();
            if bus_ok {
                for (got, exp) in cpu.log.iter().zip(cycles) {
                    let kind = match exp[2].as_str().unwrap() {
                        "read" => Kind::Read,
                        "write" => Kind::Write,
                        _ => Kind::Wait,
                    };
                    let addr = exp[0].as_u64().map(|a| a as u16);
                    let data = exp[1].as_u64().map(|d| d as u8);
                    if got.2 != kind || (kind != Kind::Wait && (got.0 != addr || (data.is_some() && got.1 != data))) {
                        bus_ok = false;
                        break;
                    }
                }
            }
            if !bus_ok && errs.is_empty() {
                op_bus += 1;
                bus_mismatch += 1;
            }

            // Clean RAM touched by this test.
            for e in ini["ram"].as_array().unwrap().iter().chain(fin["ram"].as_array().unwrap()) {
                cpu.ram[e[0].as_u64().unwrap() as usize] = 0;
            }
            for (a, _, _) in &cpu.log {
                if let Some(a) = a {
                    cpu.ram[*a as usize] = 0;
                }
            }

            if errs.is_empty() {
                passed += 1;
            } else {
                op_fail += 1;
                if failures.len() < 40 {
                    failures.push(format!("{}: {}", t["name"].as_str().unwrap_or("?"), errs.join(", ")));
                }
            }
        }
        if op_fail > 0 {
            failing_ops.push((op, op_fail));
        }
        if op_bus > 0 {
            bus_ops.push((op, op_bus));
        }
    }

    eprintln!("SPC700 SingleStepTests: {passed}/{total} passed (state+cycle count)");
    eprintln!("bus-log mismatches (state ok): {bus_mismatch} in opcodes {:02x?}", bus_ops);
    for f in &failures {
        eprintln!("  {f}");
    }
    let unexpected: Vec<_> = failing_ops.iter().filter(|(op, _)| !STATE_WHITELIST.contains(op)).collect();
    assert!(unexpected.is_empty(), "failing opcodes: {:02x?}", unexpected);
    let unexpected_bus: Vec<_> = bus_ops.iter().filter(|(op, _)| !BUS_LOG_WHITELIST.contains(op)).collect();
    assert!(unexpected_bus.is_empty(), "bus log mismatches: {:02x?}", unexpected_bus);
}
