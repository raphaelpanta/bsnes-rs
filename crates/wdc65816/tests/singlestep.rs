//! Validation against the SingleStepTests 65816 suite
//! (https://github.com/SingleStepTests/65816), expected in `<workspace>/testdata/65816/v1`.
//!
//! For each test the CPU is loaded with `initial`, one instruction is executed on a flat
//! 16 MB RAM bus, and then compared against `final` (registers + RAM) and against the
//! `cycles` list: (a) the number of bus cycles (read + write + idle calls), and (b) the full
//! bus trace (kind, address, and written value of every cycle).
//!
//! Run with `cargo test -p wdc65816 --release -- --nocapture`.
//! Set `WDC65816_TEST_FILTER=a9` (comma separated file-name prefixes) to run a subset.
//! If the test data is missing, the test prints a message and passes.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use serde_json::Value;
use wdc65816::{Registers, Wdc65816};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cycle {
    Read(u32),
    Write(u32, u8),
    Idle,
}

struct TestBus {
    regs: Registers,
    ram: Vec<u8>,
    trace: Vec<Cycle>,
    written: Vec<u32>,
}

impl Wdc65816 for TestBus {
    fn regs(&self) -> &Registers {
        &self.regs
    }
    fn regs_mut(&mut self) -> &mut Registers {
        &mut self.regs
    }
    fn idle(&mut self) {
        self.trace.push(Cycle::Idle);
    }
    fn read(&mut self, addr: u32) -> u8 {
        let addr = addr & 0xffffff;
        self.trace.push(Cycle::Read(addr));
        self.ram[addr as usize]
    }
    fn write(&mut self, addr: u32, data: u8) {
        let addr = addr & 0xffffff;
        self.trace.push(Cycle::Write(addr, data));
        self.written.push(addr);
        self.ram[addr as usize] = data;
    }
    fn last_cycle(&mut self) {
        // Simulate an interrupt arriving so that WAI / STP loops terminate (the SNES CPU
        // clears r.wai from its interrupt logic; r.stp is only cleared by reset).
        self.regs.wai = false;
        self.regs.stp = false;
    }
    fn interrupt_pending(&self) -> bool {
        false
    }
    fn read_disassembler(&mut self, addr: u32) -> u8 {
        self.ram[(addr & 0xffffff) as usize]
    }
}

fn testdata_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../testdata/65816/v1")
}

fn num(v: &Value, k: &str) -> u32 {
    v[k].as_u64().unwrap_or_else(|| panic!("missing {k}")) as u32
}

/// Read-modify-write opcodes (memory operand). In emulation mode the real 65C816 performs a
/// dummy write of the unmodified value during the modify cycle; bsnes performs `idle()`
/// there in both modes (see instructions-modify.cpp). The expected trace is normalized by
/// turning that dummy write into an idle cycle; everything else must match exactly.
const RMW_OPCODES: [u8; 28] = [
    0x04, 0x06, 0x0c, 0x0e, 0x14, 0x16, 0x1c, 0x1e, 0x26, 0x2e, 0x36, 0x3e, 0x46, 0x4e, 0x56, 0x5e,
    0x66, 0x6e, 0x76, 0x7e, 0xc6, 0xce, 0xd6, 0xde, 0xe6, 0xee, 0xf6, 0xfe,
];

/// (dp,X) opcodes.
const DPX_INDIRECT_OPCODES: [u8; 8] = [0x01, 0x21, 0x41, 0x61, 0x81, 0xa1, 0xc1, 0xe1];

/// Per-test whitelist of known, documented differences between bsnes and the suite.
/// bsnes is the reference implementation for this port, so these behaviors are kept.
fn per_test_whitelist(opcode: u8, init: &Registers, operand: u8) -> Option<&'static str> {
    if opcode == 0xdb {
        // STP: bsnes models the halt as `while(r.stp) { lastCycle(); idle(); }`; the suite
        // records a fixed number of idle cycles plus a halt marker. Not comparable.
        return Some("STP halt loop");
    }
    if DPX_INDIRECT_OPCODES.contains(&opcode) && init.e && init.d & 0xff != 0 {
        // bsnes readDirectX(): "The (direct,X) addressing mode has a bug in which the high
        // byte is wrapped within the page if E = 1 and D&0xFF != 0". bsnes computes
        // `((D + dp + X) & 0xffff00) | ((D + dp + X + offset) & 0xff)`, so (a) the pointer
        // high byte wraps within the page, and (b) when D + dp + X > 0xffff the carry lands
        // in bit 16 (bank $01). The suite does neither.
        let base = init.d as u32 + operand as u32 + (init.x & 0xff) as u32;
        if base & 0xff == 0xff || base > 0xffff {
            return Some("bsnes (dp,X) emulation-mode page-wrap quirk");
        }
    }
    None
}

#[derive(Default, Clone)]
struct FileResult {
    name: String,
    total: usize,
    state_pass: usize,
    count_pass: usize,
    trace_pass: usize,
    whitelisted: usize,
    first_whitelisted: Option<String>,
    first_state_fail: Option<String>,
    first_count_fail: Option<String>,
    first_trace_fail: Option<String>,
}

fn load_state(bus: &mut TestBus, st: &Value) {
    let r = &mut bus.regs;
    *r = Registers::default();
    r.pc = num(st, "pbr") << 16 | num(st, "pc");
    r.s = num(st, "s") as u16;
    r.p.from_u8(num(st, "p") as u8);
    r.a = num(st, "a") as u16;
    r.x = num(st, "x") as u16;
    r.y = num(st, "y") as u16;
    r.b = num(st, "dbr") as u8;
    r.d = num(st, "d") as u16;
    r.e = num(st, "e") != 0;
    // The suite's initial states are not always architecturally reachable (e.g. S high
    // byte != 1 in emulation mode); the suite's own model normalizes them like this.
    if r.e {
        r.s = 0x0100 | (r.s & 0xff);
        r.p.m = true;
        r.p.x = true;
    }
    if r.p.x {
        r.x &= 0xff;
        r.y &= 0xff;
    }
    for e in st["ram"].as_array().unwrap() {
        let a = e[0].as_u64().unwrap() as usize;
        bus.ram[a] = e[1].as_u64().unwrap() as u8;
    }
}

fn compare_state(bus: &TestBus, st: &Value) -> Result<(), String> {
    let r = &bus.regs;
    let mut errs = Vec::new();
    let mut chk = |name: &str, got: u32, exp: u32| {
        if got != exp {
            errs.push(format!("{name}: got {got:#x} expected {exp:#x}"));
        }
    };
    chk("pc", r.pc, num(st, "pbr") << 16 | num(st, "pc"));
    chk("s", r.s as u32, num(st, "s"));
    chk("p", r.p.to_u8() as u32, num(st, "p"));
    chk("a", r.a as u32, num(st, "a"));
    chk("x", r.x as u32, num(st, "x"));
    chk("y", r.y as u32, num(st, "y"));
    chk("dbr", r.b as u32, num(st, "dbr"));
    chk("d", r.d as u32, num(st, "d"));
    chk("e", r.e as u32, num(st, "e"));
    let ram = st["ram"].as_array().unwrap();
    let mut expected_addrs = Vec::with_capacity(ram.len());
    for e in ram {
        let a = e[0].as_u64().unwrap() as u32;
        expected_addrs.push(a);
        chk(&format!("ram[{a:#x}]"), bus.ram[a as usize] as u32, e[1].as_u64().unwrap() as u32);
    }
    for &w in &bus.written {
        if !expected_addrs.contains(&w) {
            errs.push(format!("unexpected write to {w:#x}"));
        }
    }
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join(", "))
    }
}

fn expected_trace(cycles: &Value, opcode: u8, e: bool) -> Vec<Cycle> {
    let mut out = Vec::new();
    let mut idle_addrs = Vec::new();
    for c in cycles.as_array().unwrap() {
        if c[0].is_null() {
            continue; // halt marker (WAI/STP)
        }
        let addr = c[0].as_u64().unwrap() as u32;
        let flags = c[2].as_str().unwrap().as_bytes();
        let active = flags[0] == b'd' || flags[1] == b'p' || flags[2] == b'v';
        if flags[3] == b'w' {
            out.push(Cycle::Write(addr, c[1].as_u64().unwrap_or(0) as u8));
        } else if active {
            out.push(Cycle::Read(addr));
        } else {
            idle_addrs.push((out.len(), addr));
            out.push(Cycle::Idle);
        }
    }
    if e && RMW_OPCODES.contains(&opcode) {
        // emulation-mode dummy write (old value) -> bsnes idle()
        for i in 0..out.len().saturating_sub(1) {
            if let (Cycle::Write(a, _), Cycle::Write(b, _)) = (out[i], out[i + 1]) {
                if a == b {
                    out[i] = Cycle::Idle;
                    break;
                }
            }
        }
    }
    if opcode == 0x42 {
        // WDM: the suite marks the signature-byte cycle with neither VDA nor VPA; bsnes
        // performs it as an operand fetch (read at PC, PC incremented). Same cycle count.
        if let Some(&(1, addr)) = idle_addrs.first() {
            out[1] = Cycle::Read(addr);
        }
    }
    out
}

fn run_file(bus: &mut TestBus, path: &PathBuf) -> FileResult {
    let name = path.file_name().unwrap().to_string_lossy().to_string();
    let data = std::fs::read(path).unwrap();
    let tests: Value = serde_json::from_slice(&data).unwrap();
    let tests = tests.as_array().unwrap();
    let mut res = FileResult { name: name.clone(), total: tests.len(), ..Default::default() };

    for t in tests {
        let init = &t["initial"];
        let fin = &t["final"];
        load_state(bus, init);
        bus.trace.clear();
        bus.written.clear();

        let start_pc = bus.regs.pc;
        let opcode = bus.ram[start_pc as usize];
        let operand = bus.ram[((start_pc & 0xff0000) | (start_pc.wrapping_add(1) & 0xffff)) as usize];
        let init_regs = bus.regs.clone();
        if opcode == 0x44 || opcode == 0x54 {
            // MVP/MVN: the suite runs the whole block move; bsnes re-executes the opcode
            // once per byte (PC -= 3), so loop until PC moves past it.
            let mut guard = 0;
            loop {
                bus.instruction();
                guard += 1;
                if bus.regs.pc != start_pc || guard > 0x20000 {
                    break;
                }
            }
        } else {
            bus.instruction();
        }

        let tname = t["name"].as_str().unwrap_or("?").to_string();
        let exp = expected_trace(&t["cycles"], opcode, init_regs.e);
        let state = compare_state(bus, fin);
        if let Some(why) = per_test_whitelist(opcode, &init_regs, operand) {
            // STP is whitelisted for its bus trace only; its final state must still match.
            let state_ok_required = opcode == 0xdb;
            if (state.is_err() && !state_ok_required) || (exp != bus.trace && state.is_ok()) {
                res.whitelisted += 1;
                if res.first_whitelisted.is_none() {
                    res.first_whitelisted = Some(format!("{tname}: {why}"));
                }
                for e in init["ram"].as_array().unwrap() {
                    bus.ram[e[0].as_u64().unwrap() as usize] = 0;
                }
                for &w in &bus.written {
                    bus.ram[w as usize] = 0;
                }
                continue;
            }
        }
        match state {
            Ok(()) => res.state_pass += 1,
            Err(e) => {
                if res.first_state_fail.is_none() {
                    res.first_state_fail = Some(format!("{tname}: {e}"));
                }
            }
        }
        if exp.len() == bus.trace.len() {
            res.count_pass += 1;
        } else if res.first_count_fail.is_none() {
            res.first_count_fail = Some(format!("{tname}: got {} cycles expected {}", bus.trace.len(), exp.len()));
        }
        if exp == bus.trace {
            res.trace_pass += 1;
        } else if res.first_trace_fail.is_none() {
            let idx = exp.iter().zip(bus.trace.iter()).position(|(a, b)| a != b).unwrap_or(exp.len().min(bus.trace.len()));
            res.first_trace_fail = Some(format!(
                "{tname}: first diff at cycle {idx}: got {:?} expected {:?}",
                bus.trace.get(idx),
                exp.get(idx)
            ));
        }

        // reset RAM touched by this test
        for e in init["ram"].as_array().unwrap() {
            bus.ram[e[0].as_u64().unwrap() as usize] = 0;
        }
        for &w in &bus.written {
            bus.ram[w as usize] = 0;
        }
    }
    res
}

#[test]
fn singlestep_65816() {
    let dir = testdata_dir();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        eprintln!("SingleStepTests data not found at {} - skipping. Clone https://github.com/SingleStepTests/65816 into testdata/65816.", dir.display());
        return;
    };
    let filter: Vec<String> = std::env::var("WDC65816_TEST_FILTER")
        .ok()
        .map(|f| f.split(',').map(|s| s.trim().to_lowercase()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default();
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().map(|e| e == "json").unwrap_or(false))
        .filter(|p| {
            let n = p.file_name().unwrap().to_string_lossy().to_lowercase();
            filter.is_empty() || filter.iter().any(|f| n.starts_with(f.as_str()))
        })
        .collect();
    files.sort();
    if files.is_empty() {
        eprintln!("no SingleStepTests files found in {} - skipping", dir.display());
        return;
    }

    let next = AtomicUsize::new(0);
    let results: Mutex<Vec<FileResult>> = Mutex::new(Vec::new());
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(files.len());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                let mut bus = TestBus { regs: Registers::default(), ram: vec![0; 1 << 24], trace: Vec::new(), written: Vec::new() };
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= files.len() {
                        break;
                    }
                    let r = run_file(&mut bus, &files[i]);
                    results.lock().unwrap().push(r);
                }
            });
        }
    });
    let mut results = results.into_inner().unwrap();
    results.sort_by(|a, b| a.name.cmp(&b.name));

    let (mut total, mut sp, mut cp, mut tp, mut wl) = (0usize, 0usize, 0usize, 0usize, 0usize);
    let mut hard_failures = Vec::new();
    for r in &results {
        total += r.total;
        sp += r.state_pass;
        cp += r.count_pass;
        tp += r.trace_pass;
        wl += r.whitelisted;
        let checked = r.total - r.whitelisted;
        let ok = r.state_pass == checked && r.count_pass == checked && r.trace_pass == checked;
        if !ok || r.whitelisted > 0 {
            println!(
                "{}: state {}/{} cycles {}/{} trace {}/{} (whitelisted {})",
                r.name, r.state_pass, checked, r.count_pass, checked, r.trace_pass, checked, r.whitelisted
            );
            for f in [&r.first_whitelisted, &r.first_state_fail, &r.first_count_fail, &r.first_trace_fail].into_iter().flatten() {
                println!("    {f}");
            }
        }
        if !ok {
            hard_failures.push(r.name.clone());
        }
    }
    let checked = total - wl;
    println!(
        "SingleStepTests 65816: {} files, {} tests, {} whitelisted, {} checked: state {} ({:.3}%), cycle count {} ({:.3}%), full bus trace {} ({:.3}%)",
        results.len(),
        total,
        wl,
        checked,
        sp,
        100.0 * sp as f64 / checked as f64,
        cp,
        100.0 * cp as f64 / checked as f64,
        tp,
        100.0 * tp as f64 / checked as f64
    );
    assert!(hard_failures.is_empty(), "non-whitelisted failures in: {hard_failures:?}");
}

#[test]
fn disassembler_smoke() {
    let mut bus = TestBus { regs: Registers::default(), ram: vec![0; 1 << 24], trace: Vec::new(), written: Vec::new() };
    bus.power();
    // lda #$1234 (16-bit A) at $00:8000
    bus.ram[0x8000] = 0xa9;
    bus.ram[0x8001] = 0x34;
    bus.ram[0x8002] = 0x12;
    let s = bus.disassemble(0x008000, false, false, true);
    assert!(s.starts_with("008000  lda #$1234"), "{s}");
    // bra -2 at $7e:1000 -> target $7e1000
    bus.ram[0x7e1000] = 0x80;
    bus.ram[0x7e1001] = 0xfe;
    let s = bus.disassemble(0x7e1000, true, true, true);
    assert!(s.starts_with("7e1000  bra $1000      [7e1000]"), "{s}");
    assert!(s.ends_with("A:0000 X:0000 Y:0000 S:01ff D:0000 B:00 nv1BdIzc"), "{s}");
}

#[test]
fn serialization_roundtrip() {
    let mut r = Registers::default();
    r.pc = 0x123456;
    r.a = 0xbeef;
    r.p.from_u8(0xa5);
    r.e = true;
    r.w = 0xabcdef;
    let mut buf = Vec::new();
    r.serialize(&mut buf);
    assert_eq!(buf.len(), Registers::SERIALIZED_SIZE);
    let mut r2 = Registers::default();
    assert_eq!(r2.deserialize(&buf), Some(Registers::SERIALIZED_SIZE));
    assert_eq!(r, r2);
}

#[test]
fn hardware_interrupt_native_and_emulation() {
    let mut bus = TestBus { regs: Registers::default(), ram: vec![0; 1 << 24], trace: Vec::new(), written: Vec::new() };
    // native mode NMI
    bus.power();
    bus.regs.e = false;
    bus.regs.pc = 0x12_3456;
    bus.regs.s = 0x1fff;
    bus.regs.p.from_u8(0x0b); // d,c,z set
    bus.regs.vector = 0xffea;
    bus.ram[0xffea] = 0x00;
    bus.ram[0xffeb] = 0x90;
    bus.interrupt();
    assert_eq!(bus.regs.pc, 0x00_9000);
    assert_eq!(bus.regs.s, 0x1ffb);
    assert_eq!(&bus.ram[0x1ffc..=0x1fff], &[0x0b, 0x56, 0x34, 0x12]);
    assert!(bus.regs.p.i && !bus.regs.p.d);
    // read PC, idle, 4 pushes, 2 vector reads
    assert_eq!(bus.trace.len(), 8);
    assert_eq!(bus.trace[0], Cycle::Read(0x12_3456));
    assert_eq!(bus.trace[1], Cycle::Idle);

    // emulation mode IRQ: no PB push, B flag (0x10) cleared in pushed P
    bus.trace.clear();
    bus.power();
    bus.regs.pc = 0x00_8123;
    bus.regs.s = 0x01ff;
    bus.regs.vector = 0xfffe;
    bus.ram[0xfffe] = 0x34;
    bus.ram[0xffff] = 0x12;
    bus.interrupt();
    assert_eq!(bus.regs.pc, 0x00_1234);
    assert_eq!(bus.regs.s, 0x01fc);
    assert_eq!(&bus.ram[0x01fd..=0x01ff], &[0x34 & !0x10 | 0x04, 0x23, 0x81]);
    assert_eq!(bus.trace.len(), 7);
}
