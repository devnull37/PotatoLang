//! Memory growth of repeated runs: `leak FILE N`
use ptl_rt::sandbox::{self, SandboxConfig, SandboxHost, VirtualFs};
#[global_allocator]
static METER: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;
fn rss() -> usize { std::fs::read_to_string("/proc/self/statm").unwrap().split(' ').nth(1).unwrap().parse::<usize>().unwrap() * 4 }
fn main() {
    let a: Vec<String> = std::env::args().collect();
    let src = std::fs::read_to_string(&a[1]).unwrap();
    let n: usize = a[2].parse().unwrap();
    let mut first = 0;
    for i in 0..n {
        let mut cfg = SandboxConfig::default();
        cfg.limits.fuel = Some(100_000_000);
        cfg.limits.memory_bytes = Some(256 << 20);
        let mut host = SandboxHost::new(&cfg, VirtualFs::new());
        let guard = sandbox::enter(cfg);
        let p = ptl_py::compile(&src).unwrap_or_else(|e| panic!("{}", e.message));
        let o = ptl_py::run(&p, &mut host, &[], 1);
        drop(guard);
        if i == 0 { if let Some(f) = o.failure { println!("  ({} {})", f.code, f.message) } }
        if i == n / 5 { first = rss() }
    }
    println!("{}: {:.2} KB per run", a[1], (rss() as f64 - first as f64) / (n - n / 5) as f64);
}
