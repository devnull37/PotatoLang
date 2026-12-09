//! Kernel benchmarks and the M1 acceptance gates (std only, no criterion).
//!
//!     cargo bench --bench kernels                    # crate kernels only
//!     cargo bench --bench kernels --features blas    # + OpenBLAS reference
//!     cargo bench --bench kernels -- quick           # shorter runs
//!
//! Gates (docs/DESIGN-YUKON.md, work package M1):
//!   * sgemm 512x512x512, 1 thread: >= 50% of OpenBLAS (needs `--features blas`
//!     and a loadable libopenblas; see src/blas.rs);
//!   * elementwise f32 `a + b` (16M): >= 70% of STREAM "add" bandwidth with the
//!     same thread count. The STREAM reference is the STREAM add kernel
//!     (`c[i] = a[i] + b[i]` on preallocated arrays, 12 bytes per element)
//!     run on the same thread pool and partitioning.
//!
//! Every number is the best of several runs (the VPS is shared). Each gate
//! prints PASS/FAIL; the process exits non-zero when a gate fails.

use ptl_tensor::pool::{self, DEFAULT_PAR_MIN_ELEMS};
use ptl_tensor::{cpu_features, kernel_name, manual_seed, num_threads, set_num_threads, set_par_min_elems, DType, Tensor};
use std::hint::black_box;
use std::time::{Duration, Instant};

struct Cfg {
    min_time: Duration,
}

fn best(cfg: &Cfg, mut f: impl FnMut()) -> f64 {
    f(); // warm-up (also fills the buffer cache)
    let start = Instant::now();
    let mut best = f64::INFINITY;
    let mut iters = 0;
    while start.elapsed() < cfg.min_time || iters < 5 {
        let t = Instant::now();
        f();
        best = best.min(t.elapsed().as_secs_f64());
        iters += 1;
    }
    best
}

/// Best times of two closures, run alternately so both see the same machine
/// load (the VPS is shared). Returns (best_a, best_b).
fn best_pair(cfg: &Cfg, mut a: impl FnMut(), mut b: impl FnMut()) -> (f64, f64) {
    a();
    b();
    let start = Instant::now();
    let (mut ba, mut bb) = (f64::INFINITY, f64::INFINITY);
    let mut iters = 0;
    while start.elapsed() < cfg.min_time * 2 || iters < 7 {
        let t = Instant::now();
        a();
        ba = ba.min(t.elapsed().as_secs_f64());
        let t = Instant::now();
        b();
        bb = bb.min(t.elapsed().as_secs_f64());
        iters += 1;
    }
    (ba, bb)
}

fn gate(name: &str, ratio: f64, need: f64, failed: &mut Vec<String>) {
    let ok = ratio >= need;
    println!("GATE {:<44} {:>6.1}% (need >= {:.0}%)  {}", name, ratio * 100.0, need * 100.0, if ok { "PASS" } else { "FAIL" });
    if !ok {
        failed.push(name.to_string());
    }
}

/// STREAM "add" (`c = a + b`) on preallocated buffers with `threads`
/// threads, split like the crate's elementwise kernels (12 bytes/elem).
/// Cross-checked against C STREAM (gcc -O3 -march=native -fopenmp): within
/// noise on 1 thread.
struct StreamAdd {
    a: Vec<f32>,
    b: Vec<f32>,
    c: Vec<f32>,
}

impl StreamAdd {
    fn new(n: usize) -> StreamAdd {
        StreamAdd { a: vec![1.5; n], b: vec![2.5; n], c: vec![0.0; n] }
    }
    fn run(&mut self, threads: usize) {
        let n = self.a.len();
        let cp = self.c.as_mut_ptr() as usize;
        let (a, b) = (&self.a, &self.b);
        let chunks = (threads * 2).max(1);
        let chunk = n.div_ceil(chunks).div_ceil(64) * 64;
        pool::global().parallel_for_limited(n.div_ceil(chunk), threads, &|i| {
            let s = i * chunk;
            let e = (s + chunk).min(n);
            // SAFETY: chunks are disjoint.
            let c = unsafe { std::slice::from_raw_parts_mut((cp as *mut f32).add(s), e - s) };
            for ((o, x), y) in c.iter_mut().zip(&a[s..e]).zip(&b[s..e]) {
                *o = x + y;
            }
        });
        black_box(&self.c);
    }
}

/// STREAM-style read bandwidth (sum of one array). GB/s, 4 bytes/elem.
fn stream_read(cfg: &Cfg, n: usize, threads: usize) -> f64 {
    let a = vec![1.0f32; n];
    let chunks = (threads * 2).max(1);
    let chunk = n.div_ceil(chunks).div_ceil(64) * 64;
    let secs = best(cfg, || {
        pool::global().parallel_for_limited(n.div_ceil(chunk), threads, &|i| {
            let s = i * chunk;
            let e = (s + chunk).min(n);
            let mut acc = [0f32; 16];
            for c in a[s..e].chunks_exact(16) {
                for k in 0..16 {
                    acc[k] += c[k];
                }
            }
            black_box(acc);
        });
    });
    4.0 * n as f64 / secs / 1e9
}

fn gflops(m: usize, n: usize, k: usize, secs: f64) -> f64 {
    2.0 * (m * n * k) as f64 / secs / 1e9
}

fn main() {
    let quick = std::env::args().any(|a| a == "quick");
    let cfg = Cfg { min_time: Duration::from_millis(if quick { 300 } else { 1500 }) };
    #[cfg(feature = "blas")]
    {
        // OpenBLAS 0.3.29 mis-detects some virtual CPUs (illegal instruction).
        let f = cpu_features();
        if std::env::var_os("OPENBLAS_CORETYPE").is_none() && f.avx2 && !f.avx512f {
            std::env::set_var("OPENBLAS_CORETYPE", "Haswell");
        }
    }
    manual_seed(1);
    let all = num_threads();
    let f = cpu_features();
    println!(
        "ptl_tensor kernels: set={} threads={} avx2={} fma={} avx512f={} par_min_elems={}",
        kernel_name(),
        all,
        f.avx2,
        f.fma,
        f.avx512f,
        pool::par_min_elems()
    );
    let mut failed = Vec::new();

    // ------------------------------------------------------------ GEMM
    println!("\n== sgemm / dgemm (C = A @ B, square), GFLOP/s, best of runs");
    #[cfg(feature = "blas")]
    let blas_name = ptl_tensor::blas::library();
    #[cfg(not(feature = "blas"))]
    let blas_name: Option<&str> = None;
    println!("reference BLAS: {}", blas_name.unwrap_or("none (build with --features blas)"));
    println!("{:>6} {:>4} {:>8} {:>10} {:>10} {:>7}", "n", "dt", "threads", "ptl", "blas", "ratio");
    let mut sgemm512_1t = None;
    for &dt in &[DType::F32, DType::F64] {
        for &n in &[128usize, 512, 1024] {
            for &th in &[1usize, all] {
                if th == all && all == 1 {
                    continue;
                }
                set_num_threads(th);
                let a = Tensor::randn(&[n, n]).cast(dt).unwrap();
                let b = Tensor::randn(&[n, n]).cast(dt).unwrap();
                #[cfg(feature = "blas")]
                let (own, reference) = if blas_name.is_some() {
                    let own_mm = || {
                        ptl_tensor::blas::set_enabled(false);
                        drop(black_box(a.matmul(&b).unwrap()));
                    };
                    let blas_mm = || {
                        ptl_tensor::blas::set_enabled(true);
                        drop(black_box(a.matmul(&b).unwrap()));
                        ptl_tensor::blas::set_enabled(false);
                    };
                    let (to, tb) = best_pair(&cfg, own_mm, blas_mm);
                    (gflops(n, n, n, to), Some(gflops(n, n, n, tb)))
                } else {
                    (gflops(n, n, n, best(&cfg, || drop(black_box(a.matmul(&b).unwrap())))), None)
                };
                #[cfg(not(feature = "blas"))]
                let (own, reference): (f64, Option<f64>) = (gflops(n, n, n, best(&cfg, || drop(black_box(a.matmul(&b).unwrap())))), None);
                let ratio = reference.map(|r| own / r);
                println!(
                    "{:>6} {:>4} {:>8} {:>10.1} {:>10} {:>7}",
                    n,
                    dt.name(),
                    th,
                    own,
                    reference.map(|r| format!("{r:.1}")).unwrap_or("-".into()),
                    ratio.map(|r| format!("{:.0}%", r * 100.0)).unwrap_or("-".into())
                );
                if dt == DType::F32 && n == 512 && th == 1 {
                    sgemm512_1t = ratio;
                }
            }
        }
    }
    set_num_threads(usize::MAX);
    // Strided operand (A @ B^T view): packing absorbs the transpose.
    {
        set_num_threads(1);
        let a = Tensor::randn(&[512, 512]);
        let b = Tensor::randn(&[512, 512]);
        let bt = b.t().unwrap();
        let g = gflops(512, 512, 512, best(&cfg, || drop(black_box(a.matmul(&bt).unwrap()))));
        println!("   512  f32        1 {:>10.1}   (A @ B^T view)", g);
        set_num_threads(usize::MAX);
    }
    match sgemm512_1t {
        Some(r) => gate("sgemm 512, 1 thread, vs OpenBLAS", r, 0.50, &mut failed),
        None => println!("GATE sgemm 512, 1 thread, vs OpenBLAS           SKIPPED (no BLAS reference)"),
    }

    // ------------------------------------------------------------ elementwise vs STREAM
    println!("\n== elementwise f32 vs STREAM add (16M elements), GB/s at 12 bytes/elem");
    let n = 1 << 24;
    let x = Tensor::randn(&[n]);
    let y = Tensor::randn(&[n]);
    let z = Tensor::randn(&[n]);
    println!("{:>8} {:>10} {:>10} {:>10} {:>16}", "threads", "STREAM", "ptl add", "ratio", "relu(a+b*c) x3");
    let mut stream = StreamAdd::new(n);
    let mut ratios = Vec::new();
    for &th in &[1usize, all] {
        if th == all && all == 1 {
            continue;
        }
        set_num_threads(th);
        let (ts, t) = best_pair(&cfg, || stream.run(th), || drop(black_box(x.add(&y).unwrap())));
        let (s, ours) = (12.0 * n as f64 / ts / 1e9, 12.0 * n as f64 / t / 1e9);
        let unfused = best(&cfg, || drop(black_box(x.add(&y.mul(&z).unwrap()).unwrap().relu().unwrap())));
        println!("{:>8} {:>10.1} {:>10.1} {:>9.0}% {:>13.2} ms", th, s, ours, ours / s * 100.0, unfused * 1e3);
        ratios.push((th, ours / s));
    }
    set_num_threads(usize::MAX);
    for (th, r) in ratios {
        gate(&format!("elementwise add 16M, {th} thread(s), vs STREAM"), r, 0.70, &mut failed);
    }
    for (name, op) in [
        ("mul", Box::new(|| x.mul(&y).unwrap()) as Box<dyn Fn() -> Tensor>),
        ("exp", Box::new(|| x.exp().unwrap())),
        ("relu", Box::new(|| x.relu().unwrap())),
        ("sigmoid", Box::new(|| x.sigmoid().unwrap())),
        ("x + bias (4096x4096 + 4096)", Box::new(|| x.reshape(&[4096, 4096]).unwrap().add(&y.slice(&[ptl_tensor::Idx::to(4096)]).unwrap()).unwrap())),
        ("x^T + x (strided)", Box::new(|| {
            let m = x.reshape(&[4096, 4096]).unwrap();
            m.t().unwrap().add(&m).unwrap()
        })),
    ] {
        let t = best(&cfg, || drop(black_box(op())));
        println!("{:>28}: {:>8.2} ms  {:>6.2} Gelem/s", name, t * 1e3, n as f64 / t / 1e9);
    }

    // ------------------------------------------------------------ reductions
    println!("\n== reductions f32 4096x4096 vs STREAM read, GB/s at 4 bytes/elem");
    let m = Tensor::randn(&[4096, 4096]);
    let rd = stream_read(&cfg, 4096 * 4096, all);
    println!("STREAM read ({all} threads): {rd:.1} GB/s");
    for (name, op) in [
        ("sum (all)", Box::new(|| m.sum().unwrap()) as Box<dyn Fn() -> Tensor>),
        ("sum axis=0", Box::new(|| m.sum_axis(0, false).unwrap())),
        ("sum axis=1", Box::new(|| m.sum_axis(1, false).unwrap())),
        ("max axis=1", Box::new(|| m.max_axis(1, false).unwrap())),
        ("argmax axis=1", Box::new(|| m.argmax_axis(1, false).unwrap())),
        ("softmax axis=-1", Box::new(|| m.softmax(-1).unwrap())),
    ] {
        let t = best(&cfg, || drop(black_box(op())));
        let gbs = 4.0 * (4096.0 * 4096.0) / t / 1e9;
        println!("{:>16}: {:>8.2} ms  {:>6.1} GB/s  ({:.0}% of STREAM read)", name, t * 1e3, gbs, gbs / rd * 100.0);
    }

    // ------------------------------------------------------------ parallel threshold
    if all > 1 {
        println!("\n== parallel threshold: contiguous f32 add, 1 thread vs {all} threads (us)");
        println!("{:>10} {:>10} {:>10} {:>8}", "elements", "1 thread", "parallel", "speedup");
        let mut crossover = None;
        for p in 10..=20 {
            let n = 1usize << p;
            let a = Tensor::randn(&[n]);
            let b = Tensor::randn(&[n]);
            let c2 = Cfg { min_time: Duration::from_millis(if quick { 60 } else { 200 }) };
            set_par_min_elems(usize::MAX);
            let serial = best(&c2, || drop(black_box(a.add(&b).unwrap())));
            set_par_min_elems(1);
            let par = best(&c2, || drop(black_box(a.add(&b).unwrap())));
            let sp = serial / par;
            if crossover.is_none() && sp > 1.1 {
                crossover = Some(n);
            }
            println!("{:>10} {:>10.1} {:>10.1} {:>7.2}x", n, serial * 1e6, par * 1e6, sp);
        }
        set_par_min_elems(DEFAULT_PAR_MIN_ELEMS);
        println!(
            "measured crossover (>1.1x): {}; DEFAULT_PAR_MIN_ELEMS = {}",
            crossover.map(|c| c.to_string()).unwrap_or("none".into()),
            DEFAULT_PAR_MIN_ELEMS
        );
    }

    // ------------------------------------------------------------ dispatch overhead
    println!("\n== small-op dispatch overhead (Tensor::add on 8 f32, includes allocation)");
    let a = Tensor::randn(&[8]);
    let b = Tensor::randn(&[8]);
    let reps = 100_000;
    let t = best(&cfg, || {
        for _ in 0..reps {
            black_box(a.add(&b).unwrap());
        }
    });
    println!("add (8 elements): {:.0} ns/op", t / reps as f64 * 1e9);

    println!();
    if failed.is_empty() {
        println!("all gates passed");
    } else {
        println!("FAILED gates: {}", failed.join(", "));
        std::process::exit(1);
    }
}
