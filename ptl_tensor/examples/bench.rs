//! Quick GEMM and elementwise micro-benchmarks (no `cargo bench` needed).
//! The full suite with the M1 gates is `cargo bench --bench kernels`.
//!
//!     cargo run --release --example bench
//!     PTL_THREADS=1 cargo run --release --example bench   # single thread
//!     PTL_SIMD=baseline cargo run --release --example bench   # SSE2 kernels

use ptl_tensor::{cpu_features, kernel_name, manual_seed, num_threads, DType, Tensor};
use std::time::{Duration, Instant};

fn time_it(mut f: impl FnMut(), min_time: Duration) -> f64 {
    f(); // warm-up
    let mut iters = 0u32;
    let start = Instant::now();
    let mut best = f64::INFINITY;
    while start.elapsed() < min_time || iters < 3 {
        let t = Instant::now();
        f();
        best = best.min(t.elapsed().as_secs_f64());
        iters += 1;
    }
    best
}

fn main() {
    manual_seed(1);
    let f = cpu_features();
    println!(
        "ptl_tensor bench: kernels={} threads={} (avx2={} fma={} avx512f={})",
        kernel_name(),
        num_threads(),
        f.avx2,
        f.fma,
        f.avx512f
    );
    println!("\nGEMM C = A @ B (square, best of runs)");
    println!("{:>6} {:>5} {:>12} {:>10}", "n", "dtype", "time", "GFLOP/s");
    for &dt in &[DType::F32, DType::F64] {
        for &n in &[128usize, 512, 1024] {
            let a = Tensor::randn(&[n, n]).cast(dt).unwrap();
            let b = Tensor::randn(&[n, n]).cast(dt).unwrap();
            let secs = time_it(
                || {
                    std::hint::black_box(a.matmul(&b).unwrap());
                },
                Duration::from_millis(if n >= 1024 { 1500 } else { 600 }),
            );
            let gflops = 2.0 * (n as f64).powi(3) / secs / 1e9;
            println!("{:>6} {:>5} {:>10.3}ms {:>10.1}", n, dt.name(), secs * 1e3, gflops);
        }
    }

    // Transposed operand (strided view, packing absorbs it).
    let n = 512;
    let a = Tensor::randn(&[n, n]);
    let b = Tensor::randn(&[n, n]);
    let bt = b.t().unwrap();
    let secs = time_it(|| { std::hint::black_box(a.matmul(&bt).unwrap()); }, Duration::from_millis(500));
    println!("{:>6} {:>5} {:>10.3}ms {:>10.1}   (A @ B^T view)", n, "f32", secs * 1e3, 2.0 * (n as f64).powi(3) / secs / 1e9);

    println!("\nElementwise f32 (4M elements)");
    let n = 1 << 22;
    let x = Tensor::randn(&[n]);
    let y = Tensor::randn(&[n]);
    for (name, op) in [
        ("add", Box::new(|| x.add(&y).unwrap()) as Box<dyn Fn() -> Tensor>),
        ("mul", Box::new(|| x.mul(&y).unwrap())),
        ("exp", Box::new(|| x.exp().unwrap())),
        ("relu", Box::new(|| x.relu().unwrap())),
        ("sigmoid", Box::new(|| x.sigmoid().unwrap())),
        ("sum", Box::new(|| x.sum().unwrap())),
    ] {
        let secs = time_it(|| { std::hint::black_box(op()); }, Duration::from_millis(300));
        println!("{:>8}: {:>8.3}ms  {:>6.2} Gelem/s", name, secs * 1e3, n as f64 / secs / 1e9);
    }
    let rows = Tensor::randn(&[4096, 1000]);
    let secs = time_it(|| { std::hint::black_box(rows.softmax(-1).unwrap()); }, Duration::from_millis(300));
    println!("softmax (4096x1000): {:.3}ms", secs * 1e3);
}
