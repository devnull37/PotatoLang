//! Machine code changes nothing but time: every program in `cases/` gives the same output, the same
//! failure and the same fuel with machine code (made as early as possible) and without it.
#![cfg(feature = "jit")]
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
use std::path::PathBuf;

#[global_allocator]
static METER: sandbox::TrackingAllocator = sandbox::TrackingAllocator;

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

/// Compile as early as possible, on the thread of the program. (Read once, before the first program.)
fn eager() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| { std::env::set_var("PTL_PYJIT_HOT", "30"); std::env::set_var("PTL_PYJIT_SYNC", "1"); });
}

#[test]
fn machine_code_changes_nothing() {
    eager();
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

/// Functions with large frames, deep in each other, on the stack of a small thread.
#[test]
fn deep_calls_stay_on_the_stack() {
    eager();
    let many = format!("    a = [{}]\n", ["n"; 32].join(", ")).repeat(150);
    let src = format!("Q = 2\ndef d(n, x):\n    if n <= 0:\n        if x: return len(sorted([3, 1], key=K))\n        return 1\n{many}    return d(n - 1, x)\ndef K(v): return d(Q, 0)\nfor i in range(300): d(2, i % 2)\nQ = 430\nprint(d(430, 0))\nprint(d(430, 1))\n");
    for kb in [2048, 8192, 32768] {
        let src = src.clone();
        let o = std::thread::Builder::new().stack_size(kb << 10).spawn(move || run(&src, true)).unwrap().join().unwrap();
        // (a small stack may end the program, but only as an error of its own)
        assert!(o.0 == "1\n2\n" || kb < 8192 && o.1.contains("recursion"), "{kb} KB: {} {}", o.0, o.1);
    }
}

/// A recursion has no loop that would look at the budgets: the calls do.
#[test]
fn recursion_stops_inside_the_budgets() {
    eager();
    let programs = [
        ("R223", "def fib(n):\n    if n < 2: return n\n    return fib(n - 1) + fib(n - 2)\nfor i in range(60): fib(8)\nprint(fib(60))\n"),
        ("R224", "def f(n, l):\n    if n < 1: return 0\n    l.append([n, n, n, n])\n    return f(n - 1, l) + f(n - 1, l) + 1\nfor i in range(100): f(4, [])\nprint(f(40, []))\n"),
    ];
    for (code, src) in programs {
        let mut cfg = SandboxConfig::default();
        cfg.limits.fuel = Some(3_000_000);
        cfg.limits.memory_bytes = Some(32 << 20);
        let mut host = SandboxHost::new(&cfg, VirtualFs::new());
        let guard = sandbox::enter(cfg);
        let p = ptl_py::compile(src).unwrap_or_else(|e| panic!("{}", e.message));
        ptl_py::allow_jit(true);
        let f = ptl_py::run(&p, &mut host, &[], 1).failure.expect("it cannot end by itself");
        let u = guard.state().usage();
        assert_eq!(f.code.to_string(), code, "{}", f.message);
        assert!(u.fuel_used < 3_100_000 && u.memory_peak_bytes < 40 << 20, "{} fuel, {} bytes", u.fuel_used, u.memory_peak_bytes);
    }
}
