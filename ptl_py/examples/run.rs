//! Run Python files on the full engine inside a sandbox: `run [-v] FILE...`; `-r` prints the engine choice
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
use std::time::Duration;
// the memory limit below is only exact with the metering allocator
#[global_allocator]
static METER: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;
fn env(name: &str, or: usize) -> usize { std::env::var(name).ok().and_then(|m| m.parse().ok()).unwrap_or(or) }
/// Nanoseconds this thread ran (Linux).
fn cpu() -> u64 { std::fs::read_to_string("/proc/thread-self/schedstat").ok().and_then(|s| s.split(' ').next()?.parse().ok()).unwrap_or(0) }
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "-v");
    let t = std::thread::Builder::new().stack_size(env("THREAD_KB", 64 << 10) << 10).spawn(move || {
        if args.iter().any(|a| a == "-r") {
            // which files may the typed engine run?
            for path in args.iter().filter(|a| *a != "-r") {
                let src = std::fs::read_to_string(path).expect("read");
                let t0 = std::time::Instant::now();
                let r = ptl_py::compile_unless_typed(&src, &[]);
                println!("{} {path} {:?}", match r { Ok(None) => "typed", Ok(Some(_)) => "full", Err(_) => "syntax" }, t0.elapsed());
            }
            return;
        }
        for path in args.iter().filter(|a| *a != "-v") {
            let src = std::fs::read_to_string(path).expect("read");
            let mut cfg = SandboxConfig::default();
            cfg.limits.fuel = Some(env("PTL_FUEL", 20_000_000_000) as u64);
            cfg.limits.wall_time = Some(Duration::from_secs(env("WALL_S", 60) as u64));
            cfg.limits.memory_bytes = Some(env("MEM_MB", 1024) << 20);
            cfg.limits.output_bytes = Some(64 << 20);
            // `WITH=a.py:b.py`: files that the program can import and open
            let mut files = VirtualFs::new();
            for f in std::env::var("WITH").iter().flat_map(|w| w.split(':')) {
                files.insert(f.rsplit('/').next().unwrap_or(f), std::fs::read(f).expect("read"), true);
            }
            let mut host = SandboxHost::new(&cfg, files);
            let (t0, c0) = (std::time::Instant::now(), cpu());
            let guard = sandbox::enter(cfg);
            let p = match ptl_py::compile(&src) { Ok(p) => p, Err(e) => { drop(guard); println!("{}: {} (line {}, col {})", e.kind, e.message, e.line, e.col); continue } };
            let o = ptl_py::run(&p, &mut host, &[], 42);
            let used = guard.state().usage();
            drop(guard);
            print!("{}", host.stdout);
            if let Some(f) = &o.failure { eprint!("{}", if f.traceback.is_empty() { format!("{} {}\n", f.code, f.message) } else { f.traceback.clone() }) }
            eprint!("{}", o.stderr);
            if std::env::var_os("SHOW_CPU").is_some() { eprintln!("[cpu {:.3} ms, wall {:.3} ms]", (cpu() - c0) as f64 / 1e6, t0.elapsed().as_secs_f64() * 1e3) }
            if std::env::var_os("SHOW_FUEL").is_some() { eprintln!("[fuel {}]", used.fuel_used) }
            if verbose { eprintln!("[exit {} result {} in {:?}]", o.exit, o.result_json, t0.elapsed()) }
        }
    }).expect("spawn");
    t.join().expect("run");
}
