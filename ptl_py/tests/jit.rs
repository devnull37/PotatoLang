//! Machine code changes nothing but time: every program in `cases/` gives the same output, the same
//! failure and the same fuel with machine code (made as early as possible) and without it.
#![cfg(feature = "jit")]
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
use std::path::PathBuf;

fn run(src: &str, machine: bool) -> (String, String, u64) {
    let mut cfg = SandboxConfig::default();
    cfg.limits.fuel = Some(100_000_000);
    let mut host = SandboxHost::new(&cfg, VirtualFs::new());
    let guard = sandbox::enter(cfg);
    let Ok(p) = ptl_py::compile(src) else { return Default::default() };
    ptl_py::allow_jit(machine);
    let o = ptl_py::run(&p, &mut host, &[], 42);
    let failed = o.failure.map_or(String::new(), |f| if f.traceback.is_empty() { f.message } else { f.traceback });
    (host.stdout, failed + &o.stderr, guard.state().usage().fuel_used)
}

/// The name of the field of `a` and `b` that is not the same.
fn part(a: &(String, String, u64), b: &(String, String, u64)) -> Option<String> {
    if a.0 != b.0 {
        let l = a.0.lines().zip(b.0.lines()).find(|(x, y)| x != y);
        return Some(format!("output: {l:?}"));
    }
    if a.1 != b.1 { return Some(format!("failure:\n{}\n{}", a.1, b.1)) }
    (a.2 != b.2).then(|| format!("fuel: {} and {}", a.2, b.2))
}

#[test]
fn machine_code_changes_nothing() {
    // (both are read once, before the first program: compile at once, on this thread)
    std::env::set_var("PTL_PYJIT_HOT", "30");
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "py")).collect();
    files.sort();
    let all = move || {
        let mut bad = vec![];
        for f in &files {
            let src = std::fs::read_to_string(f).unwrap();
            if let Some(what) = part(&run(&src, false), &run(&src, true)) { bad.push(format!("{} {what}", f.file_name().unwrap().to_string_lossy())) }
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    };
    std::thread::Builder::new().stack_size(16 << 20).spawn(all).unwrap().join().unwrap();
}
