//! The optional system-BLAS fast path agrees with the crate's own GEMM.
//! Runs only with `--features blas`; skips when no BLAS library loads
//! (set `PTL_BLAS_LIB` to a libopenblas path to force one).
#![cfg(feature = "blas")]

use ptl_tensor::{blas, DType, Rng, Tensor};

#[test]
fn blas_matches_own_gemm() {
    if std::env::var_os("OPENBLAS_CORETYPE").is_none() {
        // OpenBLAS 0.3.29 mis-detects some virtual CPUs; see src/blas.rs.
        std::env::set_var("OPENBLAS_CORETYPE", "Haswell");
    }
    let Some(name) = blas::library() else {
        eprintln!("no BLAS library found; skipping");
        return;
    };
    eprintln!("BLAS: {name}");
    let mut r = Rng::new(5);
    for dt in [DType::F32, DType::F64] {
        for &(m, n, k) in &[(64, 64, 64), (97, 33, 129), (40, 300, 70)] {
            let a = Tensor::randn_with(&[m, k], &mut r).cast(dt).unwrap();
            let b = Tensor::randn_with(&[k, n], &mut r).cast(dt).unwrap();
            // Plain, transposed and non-unit-stride (falls back) operands.
            let at = Tensor::randn_with(&[k, m], &mut r).cast(dt).unwrap().t().unwrap();
            let bs = Tensor::randn_with(&[k, 2 * n], &mut r).cast(dt).unwrap().slice(&[ptl_tensor::Idx::All, ptl_tensor::Idx::step(2)]).unwrap();
            for (x, y) in [(&a, &b), (&at, &b), (&a, &bs)] {
                blas::set_enabled(false);
                let own = x.matmul(y).unwrap();
                blas::set_enabled(true);
                let fast = x.matmul(y).unwrap();
                let tol = if dt == DType::F32 { 1e-4 } else { 1e-11 };
                assert!(own.allclose(&fast, tol, tol), "{dt} {m}x{n}x{k}");
            }
        }
    }
    blas::set_enabled(true);
    assert!(blas::enabled());
}
