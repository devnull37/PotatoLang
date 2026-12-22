//! Cost audit: every operation on large data must be paid for in fuel and memory.
//! `audit [FILTER]` prints the operations that cost much more time or memory than they pay for.
//! Each line of standard input (or of the built-in list) is `SETUP ;; CALL`.
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
use std::io::BufRead;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[global_allocator]
static METER: sandbox::TrackingAllocator = sandbox::TrackingAllocator;

fn limits(fuel: u64, mb: usize, secs: u64) -> SandboxConfig {
    let mut c = SandboxConfig::default();
    c.limits.fuel = Some(fuel);
    c.limits.memory_bytes = Some(mb << 20);
    c.limits.wall_time = Some(Duration::from_secs(secs));
    c.limits.output_bytes = Some(1 << 20);
    c
}

fn main() {
    let now: Arc<Mutex<(String, Instant)>> = Arc::new(Mutex::new((String::new(), Instant::now())));
    let seen = now.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(500));
        let g = seen.lock().unwrap();
        if g.1.elapsed() > Duration::from_secs(12) { println!("HANG      {}", g.0); std::process::exit(3) }
    });
    let t = std::thread::Builder::new().stack_size(64 << 20).spawn(move || {
        let per_unit: f64 = std::env::var("NS").ok().and_then(|x| x.parse().ok()).unwrap_or(2000.0);
        for (i, line) in std::io::stdin().lock().lines().enumerate() {
            eprintln!("@{}", i + 1);
            let line = line.unwrap();
            let Some((setup, call)) = line.split_once(" ;; ") else { continue };
            let name = format!("{}   [{setup}]", call);
            *now.lock().unwrap() = (name.clone(), Instant::now());
            let mut s = ptl_py::Session::new();
            let cfg = limits(1 << 40, 1500, 20);
            let mut host = SandboxHost::new(&cfg, VirtualFs::new());
            let g = sandbox::enter(cfg);
            let o = s.eval(setup, &mut host);
            drop(g);
            if o.map_or(true, |o| o.failure.is_some()) { println!("SETUP     {name}"); continue }
            *now.lock().unwrap() = (name.clone(), Instant::now());
            let cfg = limits(1_000_000, 256, 4);
            let mut host = SandboxHost::new(&cfg, VirtualFs::new());
            let base = sandbox::live_bytes();
            let g = sandbox::enter(cfg);
            let t0 = Instant::now();
            let o = s.eval(call, &mut host);
            let dt = t0.elapsed();
            let u = g.state().usage();
            drop(g);
            let _ = base;
            let ns = dt.as_nanos() as f64 / u.fuel_used.max(1) as f64;
            let end = match &o { Err(e) => format!("syntax {}", e.message), Ok(o) => o.failure.as_ref().map_or("ok".into(), |f| format!("{} {}", f.code, f.message.chars().take(60).collect::<String>())) };
            let peak = u.memory_peak_bytes >> 20;
            if std::env::var("ALL").is_ok() || (dt > Duration::from_millis(4) && ns > per_unit) || peak > 400 || end.contains("internal error") {
                println!("{:7.1} ms {:8} fuel {:7.0} ns/fuel {peak:4} MB  {name}  -> {end}", dt.as_secs_f64() * 1e3, u.fuel_used, ns);
            }
        }
    }).unwrap();
    t.join().unwrap();
}
