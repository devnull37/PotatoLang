//! Programs that once got past a budget, looked at the host, or broke the engine. Each must now
//! end soon, inside its memory, with one of the endings listed here.
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
use std::time::{Duration, Instant};

#[global_allocator]
static METER: sandbox::TrackingAllocator = sandbox::TrackingAllocator;

const MEMORY: usize = 32 << 20;

/// The endings of a program: fault codes ("" is success). A program that is not listed must stop
/// on its fuel or memory.
const OTHER: &[(&str, &[&str])] = &[
    ("stat_oracle", &["R222"]),
    ("abort_slice_eq", &[""]),
    ("abort_isinstance_nested", &[""]),
    ("abort_except_nested", &[""]),
    ("oom_mkdir", &["R218"]),
    // the search is linear and needs no table, so it ends inside both budgets
    ("hang_bytes_find", &["", "R223", "R224"]),
    ("hang_product", &[""]),
    ("hang_strip", &["", "R223"]),
    ("hang_fromhex", &["R217"]),
    ("panic_reentrant_index", &["R205"]),
    ("panic_reentrant_dict", &[""]),
    ("poison_next_run_attacker", &["", "R223", "R224"]),
    ("poison_next_run_victim", &[""]),
];

#[test]
fn known_attacks_stop_inside_the_budgets() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/attacks");
    let mut paths: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    assert!(paths.len() > 30);
    // one thread runs them all, as in a host: a program must not harm the ones after it
    std::thread::Builder::new().stack_size(8 << 20).spawn(move || {
        let mut wrong = vec![];
        for path in paths {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            let src = std::fs::read_to_string(&path).unwrap();
            let mut cfg = SandboxConfig::default();
            cfg.limits.fuel = Some(1_000_000);
            cfg.limits.memory_bytes = Some(MEMORY);
            cfg.limits.wall_time = Some(Duration::from_secs(60));
            let mut host = SandboxHost::new(&cfg, VirtualFs::new());
            let guard = sandbox::enter(cfg);
            let t = Instant::now();
            let p = ptl_py::compile(&src).unwrap_or_else(|e| panic!("{name}: {}", e.message));
            let o = ptl_py::run(&p, &mut host, &[], 1);
            let (took, peak) = (t.elapsed(), guard.state().usage().memory_peak_bytes);
            drop(guard);
            let (code, message) = o.failure.map_or(("".to_string(), String::new()), |f| (f.code.to_string(), f.message));
            let ends = OTHER.iter().find(|x| x.0 == name).map_or(&["R223", "R224"][..], |x| x.1);
            if !ends.contains(&code.as_str()) || message.contains("internal error") || took > Duration::from_secs(20) || peak > 3 * MEMORY {
                wrong.push(format!("{name}: {code} {message:.120} in {took:?}, peak {} MB", peak >> 20));
            }
        }
        assert!(wrong.is_empty(), "\n{}", wrong.join("\n"));
    }).unwrap().join().unwrap();
}
