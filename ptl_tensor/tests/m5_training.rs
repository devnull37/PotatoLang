use ptl_tensor::{
    adam, adam_state, allow_nonfinite, batches, clip_grad_norm, grad, sgd, AdamOptions, DType, Rng,
    Tensor,
};
fn t(x: &[f64], shape: &[usize]) -> Tensor {
    Tensor::from_vec(x.to_vec(), shape).unwrap()
}
#[test]
fn adam_matches_scalar_bias_correction_and_keeps_snapshots() {
    for dt in [DType::F32, DType::F64] {
        let mut p = t(&[1.0, -2.0], &[2]).cast(dt).unwrap();
        let original = p.clone();
        let g = t(&[0.25, -0.5], &[2]).cast(dt).unwrap();
        let mut state = adam_state(&p).unwrap();
        let old = state.clone();
        let (mut m, mut v) = ([0.0; 2], [0.0; 2]);
        let mut reference = [1.0, -2.0];
        for step in 1..=30 {
            let options = AdamOptions {
                lr: 0.01,
                beta1: 0.8,
                beta2: 0.95,
                eps: 1e-6,
            };
            (p, state) = adam(&p, &g, &state, options).unwrap();
            for i in 0..2 {
                let gi = [0.25, -0.5][i];
                m[i] = 0.8 * m[i] + 0.2 * gi;
                v[i] = 0.95 * v[i] + 0.05 * gi * gi;
                reference[i] -= 0.01 * (m[i] / (1.0 - 0.8f64.powi(step)))
                    / ((v[i] / (1.0 - 0.95f64.powi(step))).sqrt() + 1e-6);
            }
            for (a, b) in p.to_f64_vec().iter().zip(reference) {
                assert!((a - b).abs() < if dt == DType::F32 { 2e-6 } else { 1e-12 });
            }
        }
        assert_eq!(state.step, 30);
        assert_eq!(old.step, 0);
        assert_eq!(old.m.to_f64_vec(), vec![0.0; 2]);
        assert_eq!(original.to_f64_vec(), vec![1.0, -2.0]);
        assert!(adam(
            &p,
            &g,
            &state,
            AdamOptions {
                eps: 0.0,
                ..AdamOptions::default()
            }
        )
        .is_err());
        assert!(sgd(&p, &g, -1.0).is_err());
        if dt == DType::F32 {
            assert_eq!(sgd(&p, &g, f64::MAX).unwrap_err().diag_code(), "X406");
        }
        assert!(sgd(&p, &t(&[1.0], &[1]).cast(dt).unwrap(), 0.1).is_err());
    }
}
#[test]
fn global_norm_is_stable_and_clipping_is_functional() {
    let a = t(&[3.0], &[1]);
    let b = t(&[4.0], &[]);
    let clipped = clip_grad_norm(&[&a, &b], 2.5).unwrap();
    assert_eq!(clipped[0].to_f64_vec(), vec![1.5]);
    assert_eq!(clipped[1].item().unwrap(), 2.0);
    assert_eq!(a.item().unwrap(), 3.0);
    assert_eq!(
        clip_grad_norm(&[&t(&[1e300], &[1])], 1.0).unwrap()[0]
            .item()
            .unwrap(),
        1.0
    );
    assert_eq!(
        clip_grad_norm(&[&a.zeros_like()], 0.0).unwrap()[0]
            .item()
            .unwrap(),
        0.0
    );
    assert!(clip_grad_norm(&[&a], f64::NAN).is_err());
}
#[test]
fn minibatches_shuffle_samples_include_tail_and_preserve_alignment() {
    let x = Tensor::from_vec((0..11).collect::<Vec<i64>>(), &[11, 1]).unwrap();
    let y = x.reshape(&[11]).unwrap();
    for shuffle in [false, true] {
        let a = batches(&x, &y, 4, shuffle, &mut Rng::new(8)).unwrap();
        let b = batches(&x, &y, 4, shuffle, &mut Rng::new(8)).unwrap();
        assert_eq!(
            a.iter().map(|(x, _)| x.shape()[0]).collect::<Vec<_>>(),
            vec![4, 4, 3]
        );
        let mut order = Vec::new();
        for ((x, y), (xx, yy)) in a.iter().zip(&b) {
            assert_eq!(x.to_f64_vec(), y.to_f64_vec());
            assert_eq!(x.to_f64_vec(), xx.to_f64_vec());
            assert_eq!(y.to_f64_vec(), yy.to_f64_vec());
            order.extend(y.to_vec::<i64>().unwrap());
        }
        if shuffle {
            assert_ne!(order, (0..11).collect::<Vec<_>>());
        }
        order.sort();
        assert_eq!(order, (0..11).collect::<Vec<_>>());
    }
    for shuffle in [false, true] {
        let x = Tensor::zeros_dtype(&[0, 3], DType::F32);
        let y = Tensor::zeros_dtype(&[0], DType::I64);
        assert!(batches(&x, &y, 4, shuffle, &mut Rng::new(0))
            .unwrap()
            .is_empty());
    }
    assert!(batches(&x, &y, 0, false, &mut Rng::new(0)).is_err());
    assert!(batches(
        &x,
        &y.slice(&[ptl_tensor::Idx::to(3)]).unwrap(),
        4,
        false,
        &mut Rng::new(0)
    )
    .is_err());
}
#[test]
fn stable_losses_large_logits_and_dense_label_gradients() {
    let labels = Tensor::from_vec(vec![0i64, 1], &[2]).unwrap();
    for dtype in [DType::F32, DType::F64] {
        let x = t(&[1e20, 1e20, 1e20, 1e20], &[2, 2]).cast(dtype).unwrap();
        let lp = x.log_softmax(-1).unwrap();
        for v in lp.to_f64_vec() {
            assert!((v + 2f64.ln()).abs() < 1e-6);
        }
        let (loss, g) = grad(|p| p[0].cross_entropy(&labels), &[&x]).unwrap();
        assert!((loss.item().unwrap() - 2f64.ln()).abs() < 1e-6);
        assert_eq!(g[0].to_f64_vec(), vec![-0.25, 0.25, 0.25, -0.25]);
        let (_, g) = grad(|p| p[0].logsumexp(), &[&x]).unwrap();
        assert_eq!(g[0].to_f64_vec(), vec![0.25; 4]);
        let extreme = t(&[1000.0, -1000.0], &[1, 2]).cast(dtype).unwrap();
        let y = Tensor::from_vec(vec![1i64], &[1]).unwrap();
        assert_eq!(extreme.cross_entropy(&y).unwrap().item().unwrap(), 2000.0);
    }
    let x = t(&[0.0, 0.0], &[1, 2]);
    let labels = t(&[2.0, 1.0], &[1, 2]);
    let (_, g) = grad(|p| p[0].cross_entropy(&p[1]), &[&x, &labels]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![-0.5, 0.5]);
    for v in g[1].to_f64_vec() {
        assert!((v - 2f64.ln()).abs() < 1e-12);
    }
}
#[test]
fn nonfinite_faults_at_first_primitive_and_scoped_override_restores() {
    let zero = t(&[0.0], &[1]);
    assert_eq!(zero.log().unwrap_err().diag_code(), "X406");
    assert_eq!(t(&[-1.0], &[1]).sqrt().unwrap_err().diag_code(), "X406");
    assert_eq!(t(&[1000.0], &[1]).exp().unwrap_err().diag_code(), "X406");
    assert_eq!(
        t(&[f64::MAX], &[1])
            .mul_scalar(2.0)
            .unwrap_err()
            .diag_code(),
        "X406"
    );
    assert_eq!(
        t(&[f64::MAX, f64::MAX], &[2])
            .sum()
            .unwrap_err()
            .diag_code(),
        "X406"
    );
    // A propagated infinity in another element must not hide a new finite-input fault.
    assert_eq!(
        t(&[f64::INFINITY, 0.0], &[2])
            .log()
            .unwrap_err()
            .diag_code(),
        "X406"
    );
    {
        let _outer = allow_nonfinite(true);
        assert!(zero.log().unwrap().item().unwrap().is_infinite());
        {
            let _inner = allow_nonfinite(false);
            assert!(zero.log().is_err());
        }
        assert!(zero.log().is_ok());
    }
    assert!(zero.log().is_err());
    assert!(t(&[f64::NEG_INFINITY, f64::NEG_INFINITY], &[2])
        .logsumexp()
        .unwrap()
        .item()
        .unwrap()
        .is_infinite());
    let p = ptl_tensor::fused::TileProgram::new(
        1,
        vec![
            ptl_tensor::fused::TileOp::Unary(
                ptl_tensor::fused::TileUnary::Log,
                ptl_tensor::fused::TileValue::Input(0),
            ),
            ptl_tensor::fused::TileOp::Unary(
                ptl_tensor::fused::TileUnary::Relu,
                ptl_tensor::fused::TileValue::Temp(0),
            ),
        ],
        ptl_tensor::fused::TileValue::Temp(1),
    )
    .unwrap();
    let err = p.evaluate(&[&zero]).unwrap_err();
    assert_eq!(err.diag_code(), "X406");
    assert!(err.message.contains("operation 0"));
}

#[test]
fn fused_relu_cannot_hide_negative_overflow_even_in_parallel_tiles() {
    for dtype in [DType::F32, DType::F64] {
        let n = 1 << 20;
        let a = Tensor::zeros_dtype(&[n], dtype);
        let b = Tensor::full_dtype(
            &[n],
            if dtype == DType::F32 {
                -(f32::MAX as f64)
            } else {
                -f64::MAX
            },
            dtype,
        );
        let c = Tensor::full_dtype(&[n], 2.0, dtype);
        let err = ptl_tensor::fused::TileProgram::relu_add_mul()
            .evaluate(&[&a, &b, &c])
            .unwrap_err();
        assert_eq!(err.diag_code(), "X406");
        assert!(err.message.contains("operation 0"));
        let a = b.reshape(&[1, n as isize]).unwrap();
        let c = c.reshape(&[n as isize, 1]).unwrap();
        let err = a
            .matmul_epilogue(&c, None, ptl_tensor::gemm::GemmActivation::Relu)
            .unwrap_err();
        assert_eq!(err.diag_code(), "X406");
    }
    let clipped = clip_grad_norm(&[&t(&[f64::MAX, f64::MAX], &[2])], 1.0).unwrap();
    for x in clipped[0].to_f64_vec() {
        assert!((x - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-12);
    }
}

#[test]
fn nonfinite_rows_do_not_hide_finite_row_overflow() {
    let x = t(&[f64::INFINITY, 0.0, f64::MAX, f64::MAX], &[2, 2]);
    assert_eq!(x.sum_axis(1, false).unwrap_err().diag_code(), "X406");
    let a = t(&[f64::INFINITY, 0.0, f64::MAX, f64::MAX], &[2, 2]);
    let b = t(&[2.0, 2.0], &[2, 1]);
    assert_eq!(a.matmul(&b).unwrap_err().diag_code(), "X406");
}
