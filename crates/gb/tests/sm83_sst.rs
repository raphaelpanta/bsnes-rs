//! SingleStepTests sm83 (https://github.com/SingleStepTests/sm83) run against the SM83 core.
//!
//! Data is expected at `<workspace>/testdata/sm83/v1/*.json` (or `$SM83_TESTDATA`); the test is skipped if missing.
//!
//! Harness model: SameBoy's `GB_cpu_run` fetches the opcode at PC and executes it within the
//! same call (no prefetch carried across instructions), which matches the SST state layout
//! (initial PC points at the opcode, final PC is past the instruction).  All CPU bus accesses
//! are routed to `Gameboy::flat_memory`.  IE is loaded into `interrupt_enable` (SameBoy keeps
//! IE/IF in struct fields, not in the bus); IF stays 0, so no interrupt is dispatched.
//! The full Game Boy is otherwise live (timers, DIV etc. tick through `GB_advance_cycles`).
//! Cycle counts are compared as M-cycles (`cycles_since_run / 8`, 8 MHz ticks).

use gb::Gameboy;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::PathBuf;

fn data_dir() -> PathBuf {
    if let Ok(p) = std::env::var("SM83_TESTDATA") {
        return PathBuf::from(p);
    }
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/sm83/v1")
}

fn u(v: &Value, k: &str) -> u64 {
    v[k].as_u64().unwrap_or_else(|| panic!("missing {k}"))
}

fn run_case(gb: &mut Gameboy, case: &Value) -> Result<(), String> {
    let init = &case["initial"];
    let fin = &case["final"];
    let mem = gb.flat_memory.as_mut().unwrap();
    mem.fill(0);
    for e in init["ram"].as_array().unwrap() {
        mem[e[0].as_u64().unwrap() as usize] = e[1].as_u64().unwrap() as u8;
    }
    gb.set_pc(u(init, "pc") as u16);
    gb.set_sp(u(init, "sp") as u16);
    gb.set_a(u(init, "a") as u8);
    gb.set_f(u(init, "f") as u8);
    gb.set_b(u(init, "b") as u8);
    gb.set_c(u(init, "c") as u8);
    gb.set_d(u(init, "d") as u8);
    gb.set_e(u(init, "e") as u8);
    gb.set_h(u(init, "h") as u8);
    gb.set_l(u(init, "l") as u8);
    gb.ime = u(init, "ime") as u8;
    gb.interrupt_enable = init["ie"].as_u64().unwrap_or(0) as u8;
    gb.io_registers[gb::io::IF] = 0;
    gb.halted = false;
    gb.halt_bug = false;
    gb.ime_toggle = false;
    gb.just_halted = false;
    gb.stopped = false;

    let ticks = gb.test_step_instruction();

    let mut errs = Vec::new();
    let checks: [(&str, u64); 10] = [
        ("pc", gb.pc() as u64),
        ("sp", gb.sp() as u64),
        ("a", gb.a() as u64),
        ("f", gb.f() as u64),
        ("b", gb.b() as u64),
        ("c", gb.c() as u64),
        ("d", gb.d() as u64),
        ("e", gb.e() as u64),
        ("h", gb.h() as u64),
        ("l", gb.l() as u64),
    ];
    for (k, got) in checks {
        let exp = u(fin, k);
        if exp != got {
            errs.push(format!("{k}: expected {exp:#x} got {got:#x}"));
        }
    }
    // SST's "ime" after EI is still 0 (the enable is delayed); SameBoy keeps it in ime_toggle.
    let ime = gb.ime as u64;
    if let Some(exp) = fin["ime"].as_u64() {
        if exp != ime {
            errs.push(format!("ime: expected {exp} got {ime}"));
        }
    }
    let mem = gb.flat_memory.as_ref().unwrap();
    for e in fin["ram"].as_array().unwrap() {
        let a = e[0].as_u64().unwrap() as usize;
        let exp = e[1].as_u64().unwrap() as u8;
        if mem[a] != exp {
            errs.push(format!("ram[{a:#06x}]: expected {exp:#x} got {:#x}", mem[a]));
        }
    }
    let exp_cycles = case["cycles"].as_array().unwrap().len() as u32;
    if ticks / 8 != exp_cycles || ticks % 8 != 0 {
        errs.push(format!("cycles: expected {exp_cycles} M got {} ticks", ticks));
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join(", "))
    }
}

#[test]
fn sm83_single_step_tests() {
    let dir = data_dir();
    if !dir.is_dir() {
        eprintln!("skipping: {} not found", dir.display());
        return;
    }
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().map(|x| x == "json").unwrap_or(false))
        .collect();
    files.sort();

    let mut gb = Gameboy::new(gb::model::DMG_B);
    gb.boot_rom_finished = true;
    gb.flat_memory = Some(Box::new([0u8; 0x10000]));

    let mut total = 0usize;
    let mut passed = 0usize;
    let mut failed_files: BTreeMap<String, (usize, usize, String)> = BTreeMap::new();
    for path in &files {
        let name = path.file_stem().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(path).unwrap();
        let cases: Value = serde_json::from_str(&text).unwrap();
        let mut f_pass = 0;
        let mut f_total = 0;
        let mut first_err = None;
        for case in cases.as_array().unwrap() {
            f_total += 1;
            match run_case(&mut gb, case) {
                Ok(()) => f_pass += 1,
                Err(e) => {
                    if first_err.is_none() {
                        first_err = Some(format!("{}: {e}", case["name"].as_str().unwrap_or("?")));
                    }
                }
            }
        }
        total += f_total;
        passed += f_pass;
        if f_pass != f_total {
            failed_files.insert(name, (f_pass, f_total, first_err.unwrap()));
        }
    }
    eprintln!("SM83 SST: {passed}/{total} passed over {} opcode files", files.len());
    for (name, (p, t, e)) in &failed_files {
        eprintln!("  {name}: {p}/{t}  first failure: {e}");
    }
    // Expected mismatches (harness/model differences, see report): STOP (0x10) and HALT (0x76).
    let unexpected: Vec<_> = failed_files.keys().filter(|k| !matches!(k.as_str(), "10" | "76")).collect();
    assert!(unexpected.is_empty(), "unexpected failures in {unexpected:?}");
}
