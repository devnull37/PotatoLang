//! Every program in `cases/` prints exactly what CPython printed (`record.py` wrote the `.out`
//! files).
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// The output, and the traceback of a program that failed.
fn run(src: &str) -> (String, String) {
    let mut cfg = SandboxConfig::default();
    cfg.limits.fuel = Some(100_000_000);
    let mut host = SandboxHost::new(&cfg, VirtualFs::new());
    let _guard = sandbox::enter(cfg);
    let p = match ptl_py::compile(src) {
        Ok(p) => p,
        Err(e) => return (String::new(), format!("line {}: {}", e.line, e.message)),
    };
    let o = ptl_py::run(&p, &mut host, &[], 42);
    let failed = o.failure.map_or(String::new(), |f| if f.traceback.is_empty() { f.message } else { f.traceback });
    (host.stdout, failed)
}

#[test]
fn programs_print_what_cpython_prints() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "py")).collect();
    files.sort();
    assert!(files.len() > 40);
    let (next, bad) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|s| {
        for _ in 0..3 {
            std::thread::Builder::new().stack_size(16 << 20).spawn_scoped(s, || {
                while let Some(f) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let want = std::fs::read_to_string(f.with_extension("out")).unwrap_or_else(|e| panic!("{}: {e} (run record.py)", f.display()));
                    let (got, failed) = run(&std::fs::read_to_string(f).unwrap());
                    if got != want {
                        let line = got.lines().zip(want.lines()).position(|(a, b)| a != b).unwrap_or(got.lines().count().min(want.lines().count()));
                        bad.lock().unwrap().push(format!("{} line {}:\n  CPython: {:?}\n  here:    {:?}\n{failed}", f.file_name().unwrap().to_string_lossy(), line + 1, want.lines().nth(line), got.lines().nth(line)));
                    }
                }
            }).unwrap();
        }
    });
    let bad = bad.into_inner().unwrap();
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
