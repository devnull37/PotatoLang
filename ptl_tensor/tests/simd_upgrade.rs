//! Verification tests for AVX2+FMA GEMM, small-GEMM, dot/GEMV, transcendentals,
//! casts, compare/where, reductions, sandbox budget metering, and NumPy/linalg ops.

use ptl_tensor::{
    allow_nonfinite, budget, hstack, set_kernel_set, vstack, where_, CmpOp, DType, KernelSet,
    Rng, Tensor,
};

#[global_allocator]
static ALLOC: ptl_tensor::profile::Allocator = ptl_tensor::profile::Allocator;

fn naive_matmul_f64(m: usize, n: usize, k: usize, a: &[f64], b: &[f64]) -> Vec<f64> {
    let mut c = vec![0.0; m * n];
    for i in 0..m {
        for p in 0..k {
            let av = a[i * k + p];
            for j in 0..n {
                c[i * n + j] += av * b[p * n + j];
            }
        }
    }
    c
}

#[test]
fn gemm_edge_and_large_sizes_match_reference() {
    let mut rng = Rng::new(2026);
    let sizes = [
        (1, 1, 1),
        (5, 7, 3),
        (7, 13, 19),
        (13, 13, 13),
        (63, 63, 63),
        (64, 64, 64),
        (65, 65, 65),
        (97, 129, 73),
        (129, 64, 129),
        (256, 256, 64),
    ];
    for &(m, n, k) in &sizes {
        let a_data: Vec<f64> = (0..m * k).map(|_| rng.uniform() * 2.0 - 1.0).collect();
        let b_data: Vec<f64> = (0..k * n).map(|_| rng.uniform() * 2.0 - 1.0).collect();
        let want = naive_matmul_f64(m, n, k, &a_data, &b_data);

        let a64 = Tensor::from_slice(&a_data, &[m, k]).unwrap();
        let b64 = Tensor::from_slice(&b_data, &[k, n]).unwrap();
        let c64 = a64.matmul(&b64).unwrap();
        let got64 = c64.to_vec::<f64>().unwrap();
        for (i, (&g, &w)) in got64.iter().zip(&want).enumerate() {
            assert!(
                (g - w).abs() < 1e-10 * (k as f64).sqrt() + 1e-11,
                "f64 {m}x{n}x{k} at {i}: got {g} want {w}"
            );
        }

        let a32 = a64.cast(DType::F32).unwrap();
        let b32 = b64.cast(DType::F32).unwrap();
        let c32 = a32.matmul(&b32).unwrap();
        let got32 = c32.to_vec::<f32>().unwrap();
        for (i, (&g, &w)) in got32.iter().zip(&want).enumerate() {
            assert!(
                (g as f64 - w).abs() < 1e-4 * (k as f64).sqrt() + 1e-4,
                "f32 {m}x{n}x{k} at {i}: got {g} want {w}"
            );
        }

        // Also test transposed B view (strided packing path).
        let bt64 = Tensor::from_slice(&b_data, &[k, n]).unwrap().t().unwrap().contiguous().t().unwrap();
        let ct64 = a64.matmul(&bt64).unwrap().to_vec::<f64>().unwrap();
        for (i, (&g, &w)) in ct64.iter().zip(&want).enumerate() {
            assert!(
                (g - w).abs() < 1e-10 * (k as f64).sqrt() + 1e-11,
                "f64 transposed B {m}x{n}x{k} at {i}: got {g} want {w}"
            );
        }
    }
}

#[test]
fn dot_gemv_and_batched_matmul_accuracy() {
    let mut rng = Rng::new(77);
    for dt in [DType::F32, DType::F64] {
        for &k in &[1usize, 3, 7, 16, 63, 64, 65, 257] {
            let a = Tensor::from_f64s(&(0..k).map(|_| rng.uniform() - 0.5).collect::<Vec<_>>(), &[k], dt).unwrap();
            let b = Tensor::from_f64s(&(0..k).map(|_| rng.uniform() - 0.5).collect::<Vec<_>>(), &[k], dt).unwrap();
            let got = a.matmul(&b).unwrap().item().unwrap();
            let want: f64 = a.to_f64_vec().iter().zip(b.to_f64_vec()).map(|(&x, y)| x * y).sum();
            let tol = if dt == DType::F32 { 1e-4 } else { 1e-11 };
            assert!((got - want).abs() < tol, "dot {dt} k={k}: got {got} want {want}");
        }
        // GEMV (m x k) @ (k,) and (k,) @ (k x n)
        let (m, k, n) = (37, 65, 41);
        let mat = Tensor::from_f64s(&(0..m * k).map(|_| rng.uniform() - 0.5).collect::<Vec<_>>(), &[m, k], dt).unwrap();
        let vec_k = Tensor::from_f64s(&(0..k).map(|_| rng.uniform() - 0.5).collect::<Vec<_>>(), &[k], dt).unwrap();
        let mat2 = Tensor::from_f64s(&(0..k * n).map(|_| rng.uniform() - 0.5).collect::<Vec<_>>(), &[k, n], dt).unwrap();
        let mv = mat.matmul(&vec_k).unwrap();
        let vm = vec_k.matmul(&mat2).unwrap();
        let want_mv = naive_matmul_f64(m, 1, k, &mat.to_f64_vec(), &vec_k.to_f64_vec());
        let want_vm = naive_matmul_f64(1, n, k, &vec_k.to_f64_vec(), &mat2.to_f64_vec());
        let tol = if dt == DType::F32 { 1e-4 } else { 1e-11 };
        for (g, w) in mv.to_f64_vec().into_iter().zip(want_mv) {
            assert!((g - w).abs() < tol);
        }
        for (g, w) in vm.to_f64_vec().into_iter().zip(want_vm) {
            assert!((g - w).abs() < tol);
        }
    }
    // Batched matmul (triggers parallel batch path).
    let ba = Tensor::randn(&[4, 64, 64]).cast(DType::F64).unwrap();
    let bb = Tensor::randn(&[4, 64, 64]).cast(DType::F64).unwrap();
    let bc = ba.matmul(&bb).unwrap();
    assert_eq!(bc.shape(), &[4, 64, 64]);
    let s0 = ba.slice(&[ptl_tensor::Idx::At(2)]).unwrap().matmul(&bb.slice(&[ptl_tensor::Idx::At(2)]).unwrap()).unwrap();
    assert!(bc.slice(&[ptl_tensor::Idx::At(2)]).unwrap().allclose(&s0, 1e-12, 1e-12));
}

#[test]
fn avx2_transcendentals_match_scalar_including_edges() {
    let _g = allow_nonfinite(true);
    let vals: Vec<f64> = (-200..=200)
        .map(|i| i as f64 * 0.15)
        .chain([
            0.0,
            -0.0,
            1e-30,
            1e-7,
            -1e-7,
            0.2499,
            0.2501,
            -0.2501,
            1.0,
            2.0,
            50.0,
            -50.0,
            709.0,
            -708.0,
            800.0,
            -800.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ])
        .collect();
    for dt in [DType::F32, DType::F64] {
        let x = Tensor::from_f64s(&vals, &[vals.len()], dt).unwrap();
        let (rtol, atol) = if dt == DType::F32 { (2e-6, 1e-6) } else { (1e-12, 1e-12) };
        let compare_pair = |name: &str, f: fn(&Tensor) -> ptl_tensor::Result<Tensor>| {
            set_kernel_set(KernelSet::Baseline);
            let base = f(&x).unwrap();
            set_kernel_set(KernelSet::Avx2Fma);
            let avx = f(&x).unwrap();
            for (i, (&a, &b)) in avx.to_f64_vec().iter().zip(&base.to_f64_vec()).enumerate() {
                let ok = (a.is_nan() && b.is_nan())
                    || a == b
                    || (a - b).abs() <= atol + rtol * b.abs();
                assert!(ok, "{name} {dt} idx={i} x={}: avx={a} vs base={b}", vals[i]);
            }
        };
        compare_pair("exp", Tensor::exp);
        compare_pair("sigmoid", Tensor::sigmoid);
        compare_pair("tanh", Tensor::tanh);
        compare_pair("gelu", Tensor::gelu);
        compare_pair("log", Tensor::log);
    }
    set_kernel_set(KernelSet::Avx2Fma);
}

#[test]
fn casts_compare_where_and_reductions_edge_cases() {
    // Bit-exact i64 -> f64 across small, negative, and extreme 64-bit values.
    let ints: Vec<i64> = (-20..20)
        .chain([
            0,
            1,
            -1,
            4095,
            (1i64 << 51) - 1,
            1i64 << 51,
            -(1i64 << 51),
            -(1i64 << 51) - 1,
            1i64 << 53,
            i64::MAX,
            i64::MIN,
        ])
        .collect();
    let t_i64 = Tensor::from_slice(&ints, &[ints.len()]).unwrap();
    let f_out = t_i64.cast(DType::F64).unwrap().to_vec::<f64>().unwrap();
    for (&iv, &fv) in ints.iter().zip(&f_out) {
        assert_eq!(fv.to_bits(), (iv as f64).to_bits(), "i64->f64 mismatch for {iv}");
    }

    // Compare & where with NaNs and non-multiple-of-8 length.
    let _g = allow_nonfinite(true);
    let a = Tensor::from_slice(&[1.0f64, 2.0, f64::NAN, -0.0, 5.0, 6.0, 7.0, 8.0, 9.0], &[9]).unwrap();
    let b = Tensor::from_slice(&[1.0f64, 3.0, 2.0, 0.0, 4.0, 6.0, 8.0, 7.0, 9.0], &[9]).unwrap();
    for op in [CmpOp::Eq, CmpOp::Ne, CmpOp::Lt, CmpOp::Le, CmpOp::Gt, CmpOp::Ge] {
        set_kernel_set(KernelSet::Baseline);
        let base = a.compare(&b, op).unwrap().to_vec::<bool>().unwrap();
        set_kernel_set(KernelSet::Avx2Fma);
        let avx = a.compare(&b, op).unwrap().to_vec::<bool>().unwrap();
        assert_eq!(avx, base, "compare {op:?}");
    }
    let cond = a.gt(&b).unwrap();
    let w = where_(&cond, &a, &b).unwrap().to_vec::<f64>().unwrap();
    assert_eq!(w[0], 1.0);
    assert_eq!(w[1], 3.0);
    assert_eq!(w[2], 2.0);
    assert_eq!(w[4], 5.0);

    // Reductions with > 1024 elements and NaN propagation.
    let big = Tensor::arange_int(0, 1, 4096, DType::I64).unwrap().cast(DType::F64).unwrap();
    assert_eq!(big.sum().unwrap().item().unwrap(), 4095.0 * 4096.0 / 2.0);
    assert_eq!(big.max().unwrap().item().unwrap(), 4095.0);
    assert_eq!(big.min().unwrap().item().unwrap(), 0.0);
    assert_eq!(big.mean().unwrap().item().unwrap(), 2047.5);
    let with_nan = Tensor::from_slice(&[1.0f64, 2.0, f64::NAN, 4.0, 5.0], &[5]).unwrap();
    assert!(with_nan.max().unwrap().item().unwrap().is_nan());
    assert!(with_nan.min().unwrap().item().unwrap().is_nan());
}

#[test]
fn sandbox_budget_enforces_uninit_allocations() {
    ptl_tensor::storage::set_thread_cache_bypass(true);
    let saved = budget::start(64 * 1024); // 64 KiB cap
    assert!(budget::is_active());
    // 64x64 f64 = 32 KiB per tensor; creating 4 live tensors (128 KiB) must trip `over`.
    let a = Tensor::arange_int(0, 1, 4096, DType::I64).unwrap().cast(DType::F64).unwrap().reshape(&[64, 64]).unwrap();
    let b = a.mul_scalar(0.002).unwrap();
    let c = a.matmul(&b).unwrap();
    let d = c.abs().unwrap();
    let reading = budget::stop(saved);
    ptl_tensor::storage::set_thread_cache_bypass(false);
    drop((a, b, c, d));
    assert!(reading.peak >= 128 * 1024, "expected peak >= 128 KiB, got {}", reading.peak);
    assert!(reading.over, "expected budget.over to be true");
}

#[test]
fn numpy_and_linalg_apis_work() {
    let v = Tensor::from_slice(&[3.0f64, -4.0], &[2]).unwrap();
    assert!((v.norm(None).unwrap().item().unwrap() - 5.0).abs() < 1e-12);
    assert!((v.norm(Some(1.0)).unwrap().item().unwrap() - 7.0).abs() < 1e-12);
    assert!((v.norm(Some(f64::INFINITY)).unwrap().item().unwrap() - 4.0).abs() < 1e-12);

    let m = Tensor::from_slice(&[4.0f64, 7.0, 2.0, 6.0], &[2, 2]).unwrap();
    assert!((m.trace().unwrap().item().unwrap() - 10.0).abs() < 1e-12);
    assert!((m.det().unwrap().item().unwrap() - 10.0).abs() < 1e-12);
    let minv = m.inv().unwrap();
    assert!(m.matmul(&minv).unwrap().allclose(&Tensor::eye(2, None, DType::F64), 1e-11, 1e-11));

    let rhs = Tensor::from_slice(&[1.0f64, 2.0], &[2]).unwrap();
    let sol = m.solve(&rhs).unwrap();
    assert!(m.matmul(&sol).unwrap().allclose(&rhs, 1e-11, 1e-11));

    assert_eq!(m.diag(0).unwrap().to_vec::<f64>().unwrap(), vec![4.0, 6.0]);
    assert_eq!(Tensor::from_slice(&[1.0f64, 2.0], &[2]).unwrap().diag(0).unwrap().to_vec::<f64>().unwrap(), vec![1.0, 0.0, 0.0, 2.0]);
    assert_eq!(m.tril(0).unwrap().to_vec::<f64>().unwrap(), vec![4.0, 0.0, 2.0, 6.0]);
    assert_eq!(m.triu(0).unwrap().to_vec::<f64>().unwrap(), vec![4.0, 7.0, 0.0, 6.0]);
    assert_eq!(m.cumsum(Some(1)).unwrap().to_vec::<f64>().unwrap(), vec![4.0, 11.0, 2.0, 8.0]);
    assert_eq!(Tensor::from_slice(&[3.0f64, 1.0, 2.0], &[3]).unwrap().argsort(-1).unwrap().to_vec::<i64>().unwrap(), vec![1, 2, 0]);
    assert_eq!(Tensor::from_slice(&[3.0f64, 1.0, 2.0], &[3]).unwrap().sort(-1).unwrap().to_vec::<f64>().unwrap(), vec![1.0, 2.0, 3.0]);

    let a1 = Tensor::from_slice(&[1.0f64, 2.0], &[2]).unwrap();
    let b1 = Tensor::from_slice(&[3.0f64, 4.0], &[2]).unwrap();
    assert_eq!(vstack(&[&a1, &b1]).unwrap().shape(), &[2, 2]);
    assert_eq!(hstack(&[&a1, &b1]).unwrap().shape(), &[4]);
    assert_eq!(a1.outer(&b1).unwrap().to_vec::<f64>().unwrap(), vec![3.0, 4.0, 6.0, 8.0]);
    assert!(a1.all());
    assert!(a1.any());
    assert!(!Tensor::zeros(&[3]).any());
}
