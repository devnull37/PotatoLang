//! Run Python files on the full engine inside a sandbox: `run [-v] FILE...`; `-r` prints the engine choice
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
use std::time::Duration;
// the memory limit below is only exact with the metering allocator
#[global_allocator]
static METER: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let verbose = args.iter().any(|a| a == "-v");
    let t = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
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
            cfg.limits.fuel = Some(20_000_000_000);
            cfg.limits.wall_time = Some(Duration::from_secs(60));
            cfg.limits.memory_bytes = Some(std::env::var("MEM_MB").ok().and_then(|m| m.parse().ok()).unwrap_or(1024usize) << 20);
            cfg.limits.output_bytes = Some(64 << 20);
            let mut host = SandboxHost::new(&cfg, VirtualFs::new());
            let t0 = std::time::Instant::now();
            let guard = sandbox::enter(cfg);
            let p = match ptl_py::compile(&src) { Ok(p) => p, Err(e) => { drop(guard); println!("{}: {} (line {}, col {})", e.kind, e.message, e.line, e.col); continue } };
            let o = ptl_py::run(&p, &mut host, &[], 42);
            drop(guard);
            print!("{}", host.stdout);
            if let Some(f) = &o.failure { eprint!("{}", if f.traceback.is_empty() { format!("{} {}\n", f.code, f.message) } else { f.traceback.clone() }) }
            eprint!("{}", o.stderr);
            if verbose { eprintln!("[exit {} result {} in {:?}]", o.exit, o.result_json, t0.elapsed()) }
        }
    }).expect("spawn");
    t.join().expect("run");
}
