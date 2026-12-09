//! M2 acceptance gates: cargo bench --bench fused
//! Set PTL_THREADS and PTL_SIMD to pin threads and dispatch. Times include
//! allocation/dispatch for Tensor ops; STREAM uses preallocated buffers.
use ptl_tensor::fused::TileProgram;
use ptl_tensor::gemm::GemmActivation;
use ptl_tensor::{kernel_name, num_threads, set_num_threads, Tensor};
use std::hint::black_box;
use std::time::Instant;

fn measure(mut f: impl FnMut(), samples: usize) -> Vec<f64> {
    f();
    (0..samples)
        .map(|_| {
            let t = Instant::now();
            f();
            t.elapsed().as_secs_f64()
        })
        .collect()
}
fn best(v: &[f64]) -> f64 {
    v.iter().copied().fold(f64::INFINITY, f64::min)
}
fn median(v: &[f64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}
fn main() {
    let samples = 7;
    let max_threads = num_threads();
    let n = 1 << 24;
    let a = Tensor::full(&[n], 0.25);
    let b = Tensor::full(&[n], -1.5);
    let c = Tensor::full(&[n], -0.75);
    let p = TileProgram::relu_add_mul();
    let expected = a.add(&b.mul(&c).unwrap()).unwrap().relu().unwrap();
    let actual = p.evaluate(&[&a, &b, &c]).unwrap();
    assert_eq!(actual.as_slice::<f32>().unwrap(), expected.as_slice::<f32>().unwrap());
    drop(actual);
    drop(expected);
    let mut stream = vec![0f32; n];
    println!(
        "M2: relu(a+b*c), {n} f32, SIMD={}, samples={samples}, best and median, warm buffers",
        kernel_name()
    );
    let mut failed = false;
    let mut counts = vec![1];
    if max_threads > 1 {
        counts.push(max_threads);
    }
    for threads in counts {
        set_num_threads(threads);
        let (ad, bd) = (a.as_slice::<f32>().unwrap(), b.as_slice::<f32>().unwrap());
        let cp = stream.as_mut_ptr() as usize;
        let stream_op = || {
            let chunk = n.div_ceil(threads * 2).div_ceil(64) * 64;
            ptl_tensor::pool::global().parallel_for_limited(n.div_ceil(chunk), threads, &|i| {
                let s = i * chunk;
                let e = (s + chunk).min(n);
                let out = unsafe { std::slice::from_raw_parts_mut((cp as *mut f32).add(s), e - s) };
                for j in 0..out.len() {
                    out[j] = ad[s + j] + bd[s + j];
                }
            });
            black_box(unsafe { std::slice::from_raw_parts(cp as *const f32, n) });
        };
        // Interleave measurements so all variants see similar shared-VPS load.
        let mut st = Vec::new();
        let mut uf = Vec::new();
        let mut fu = Vec::new();
        stream_op();
        drop(p.evaluate(&[&a, &b, &c]).unwrap());
        drop(a.add(&b.mul(&c).unwrap()).unwrap().relu().unwrap());
        for i in 0..samples {
            for offset in 0..3 {
                match (i + offset) % 3 {
                    0 => {
                        let t = Instant::now();
                        stream_op();
                        st.push(t.elapsed().as_secs_f64());
                    }
                    1 => {
                        let t = Instant::now();
                        drop(black_box(a.add(&b.mul(&c).unwrap()).unwrap().relu().unwrap()));
                        uf.push(t.elapsed().as_secs_f64());
                    }
                    _ => {
                        let t = Instant::now();
                        drop(black_box(p.evaluate(&[&a, &b, &c]).unwrap()));
                        fu.push(t.elapsed().as_secs_f64());
                    }
                }
            }
        }
        let (ts, tu, tf) = (best(&st), best(&uf), best(&fu));
        let stream_gbs = 12.0 * n as f64 / ts / 1e9;
        let fused_gbs = 16.0 * n as f64 / tf / 1e9;
        let speedup = tu / tf;
        let ratio = fused_gbs / stream_gbs;
        println!(
            "threads={threads} STREAM add={stream_gbs:.2} GB/s, fused={fused_gbs:.2} GB/s ({:.1}% STREAM); unfused/fused={speedup:.2}x",
            ratio * 100.0
        );
        println!(
            "best ms: STREAM={:.3}, unfused={:.3}, fused={:.3}; median ms: STREAM={:.3}, unfused={:.3}, fused={:.3}",
            ts * 1e3,
            tu * 1e3,
            tf * 1e3,
            median(&st) * 1e3,
            median(&uf) * 1e3,
            median(&fu) * 1e3
        );
        println!(
            "raw ms: STREAM={:?}\nunfused={:?}\nfused={:?}",
            st.iter().map(|x| x * 1e3).collect::<Vec<_>>(),
            uf.iter().map(|x| x * 1e3).collect::<Vec<_>>(),
            fu.iter().map(|x| x * 1e3).collect::<Vec<_>>()
        );
        println!(
            "GATE >=2x unfused: {}; GATE >=70% STREAM bandwidth (16 vs 12 bytes/element): {}",
            if speedup >= 2.0 { "PASS" } else { "FAIL" },
            if ratio >= 0.70 { "PASS" } else { "FAIL" }
        );
        failed |= speedup < 2.0 || ratio < 0.70;
    }
    set_num_threads(max_threads);
    #[cfg(feature = "blas")]
    ptl_tensor::blas::set_enabled(false);
    for (m, n, k) in [(64, 128, 784), (512, 512, 512)] {
        let a = Tensor::full(&[m, k], 0.01);
        let b = Tensor::full(&[k, n], 0.02);
        let bias = Tensor::full(&[n], 0.1);
        let want = a.matmul(&b).unwrap().add(&bias).unwrap().relu().unwrap();
        let got = a.matmul_epilogue(&b, Some(&bias), GemmActivation::Relu).unwrap();
        assert_eq!(want.as_slice::<f32>().unwrap(), got.as_slice::<f32>().unwrap());
        let uf = measure(
            || drop(black_box(a.matmul(&b).unwrap().add(&bias).unwrap().relu().unwrap())),
            samples,
        );
        let fu = measure(
            || drop(black_box(a.matmul_epilogue(&b, Some(&bias), GemmActivation::Relu).unwrap())),
            samples,
        );
        println!(
            "GEMM {m}x{n}x{k} threads={max_threads}: unfused={:.3} ms fused={:.3} ms speedup={:.2}x",
            best(&uf) * 1e3,
            best(&fu) * 1e3,
            best(&uf) / best(&fu)
        );
    }
    if failed {
        std::process::exit(1);
    }
}
