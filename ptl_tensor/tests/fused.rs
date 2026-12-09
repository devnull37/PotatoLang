//! M2 differential tests: exact bits (including signed zero and NaN payloads),
//! validated programs, views, deterministic reductions and GEMM K/edge tiles.
use ptl_tensor::fused::{
    TileBinary as B, TileOp as O, TileProgram as P, TileReduction as R, TileUnary as U,
    TileValue::{Input as I, Scalar as S, Temp as T},
    MAX_TILE_OPS,
};
use ptl_tensor::gemm::{gemm_epilogue_slices, gemm_slices, GemmActivation as A, GemmEpilogue};
use ptl_tensor::{grad, DType, ErrorKind, Idx, Rng, Tensor};

fn bits(a: &Tensor, b: &Tensor) {
    assert_eq!(a.shape(), b.shape());
    assert_eq!(a.dtype(), b.dtype());
    match a.dtype() {
        DType::F32 => assert_eq!(
            a.to_vec::<f32>().unwrap().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            b.to_vec::<f32>().unwrap().iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        ),
        DType::F64 => assert_eq!(
            a.to_vec::<f64>().unwrap().iter().map(|v| v.to_bits()).collect::<Vec<_>>(),
            b.to_vec::<f64>().unwrap().iter().map(|v| v.to_bits()).collect::<Vec<_>>()
        ),
        _ => assert_eq!(a.to_f64_vec(), b.to_f64_vec()),
    }
}
fn check(p: &P, inputs: &[&Tensor]) {
    bits(&p.evaluate(inputs).unwrap(), &p.evaluate_unfused(inputs).unwrap());
}

#[test]
fn relu_mul_add_scalar_order_and_no_contraction() {
    let mut rng = Rng::new(91);
    for n in [0, 1, 7, 8, 9, 127, 128, 129, 1023, 1024, 1025, 32769, 100003] {
        let a = Tensor::from_vec((0..n).map(|_| rng.normal() as f32).collect(), &[n]).unwrap();
        let b = Tensor::from_vec((0..n).map(|_| rng.normal() as f32).collect(), &[n]).unwrap();
        let c = Tensor::from_vec((0..n).map(|_| rng.normal() as f32).collect(), &[n]).unwrap();
        let out = P::relu_add_mul().evaluate(&[&a, &b, &c]).unwrap();
        let want: Vec<f32> = a
            .as_slice::<f32>()
            .unwrap()
            .iter()
            .zip(b.as_slice::<f32>().unwrap())
            .zip(c.as_slice::<f32>().unwrap())
            .map(|((&a, &b), &c)| {
                let m = b * c;
                let s = a + m;
                if s > 0.0 {
                    s
                } else {
                    0.0
                }
            })
            .collect();
        bits(&out, &Tensor::from_vec(want, &[n]).unwrap());
        check(&P::relu_add_mul(), &[&a, &b, &c]);
    }
    // Multiplication rounding must occur before addition. FMA yields a
    // positive residual here; the unfused expression yields exact zero.
    let a = Tensor::full(&[1031], -(1.0 + 2.0 * f32::EPSILON));
    let b = Tensor::full(&[1031], 1.0 + f32::EPSILON);
    let c = Tensor::full(&[1031], 1.0 + f32::EPSILON);
    assert!((1.0 + f32::EPSILON).mul_add(1.0 + f32::EPSILON, -(1.0 + 2.0 * f32::EPSILON)) > 0.0);
    check(&P::relu_add_mul(), &[&a, &b, &c]);
}

#[test]
fn all_float_ops_and_random_long_chains() {
    let mut rng = Rng::new(5);
    let unary = [U::Neg, U::Abs, U::Exp, U::Log, U::Sqrt, U::Tanh, U::Sigmoid, U::Relu, U::Gelu];
    let binary = [B::Add, B::Sub, B::Mul, B::Div, B::FloorDiv, B::Rem, B::Pow, B::Maximum, B::Minimum];
    for dtype in [DType::F32, DType::F64] {
        let x = Tensor::from_f64s(&(0..1031).map(|_| 0.25 + rng.uniform() * 2.0).collect::<Vec<_>>(), &[1031], dtype).unwrap();
        for &op in &unary {
            check(&P::new(1, vec![O::Unary(op, I(0))], T(0)).unwrap(), &[&x]);
        }
        for &op in &binary {
            check(&P::new(1, vec![O::Binary(op, I(0), S(1.3))], T(0)).unwrap(), &[&x]);
        }
        for _ in 0..100 {
            let len = 1 + rng.below(32) as usize;
            let mut ops = Vec::new();
            for i in 0..len {
                let prev = if i == 0 { I(0) } else { T(i - 1) };
                // Finite bounded chains, each instruction is live. Branching
                // references exercise repeated input and earlier temporary use.
                let op = match rng.below(5) {
                    0 => O::Unary(U::Tanh, prev),
                    1 => O::Unary(U::Neg, prev),
                    2 => O::Binary(B::Mul, prev, S(0.7)),
                    3 => O::Binary(B::Add, prev, I(0)),
                    _ => O::Binary(B::Sub, prev, if i > 1 { T(i - 2) } else { I(0) }),
                };
                ops.push(op);
            }
            check(&P::new(1, ops, T(len - 1)).unwrap(), &[&x]);
        }
    }
}

#[test]
fn signed_zero_and_nonfinite_values() {
    let _policy = ptl_tensor::allow_nonfinite(true);
    let vals = [
        0.0f32,
        -0.0,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::from_bits(0x7fc12345),
        1e-40,
        -1e-40,
        -3.0,
    ];
    let x = Tensor::from_vec(vals.into_iter().cycle().take(1031).collect(), &[1031]).unwrap();
    for op in [U::Neg, U::Abs, U::Relu, U::Exp, U::Sigmoid, U::Sqrt] {
        check(&P::new(1, vec![O::Unary(op, I(0))], T(0)).unwrap(), &[&x]);
    }
    for op in [B::Add, B::Sub, B::Mul, B::Div, B::Maximum, B::Minimum] {
        check(&P::new(1, vec![O::Binary(op, I(0), S(-0.0))], T(0)).unwrap(), &[&x]);
    }
    check(&P::relu_add_mul(), &[&x, &x, &x]);
}

#[test]
fn strides_bias_broadcast_scalar_and_shape_checks() {
    for dtype in [DType::F32, DType::F64] {
        let x = Tensor::arange_dtype(0.0, 341.0, 1.0, dtype).unwrap().reshape(&[11, 31]).unwrap();
        let trans = x.t().unwrap();
        let rev = x.slice(&[Idx::step(-1), Idx::step(-1)]).unwrap();
        let stepped = Tensor::arange_dtype(0.0, 682.0, 1.0, dtype)
            .unwrap()
            .slice(&[Idx::step(2)])
            .unwrap()
            .reshape(&[11, 31])
            .unwrap();
        let bias = Tensor::arange_dtype(0.0, 31.0, 1.0, dtype).unwrap();
        let scalar = Tensor::scalar_dtype(0.5, dtype);
        check(&P::relu_add_mul(), &[&rev, &bias, &scalar]);
        check(&P::relu_add_mul(), &[&x, &rev, &stepped]);
        check(&P::relu_add_mul(), &[&trans, &trans, &scalar]);
        let row = x.narrow(0, 1, 1).unwrap();
        let col = x.narrow(1, 3, 1).unwrap();
        check(&P::relu_add_mul(), &[&x, &row, &col]);
        // A unary subexpression broadcasts at a later operation.
        check(
            &P::new(2, vec![O::Unary(U::Exp, I(1)), O::Binary(B::Add, I(0), T(0))], T(1)).unwrap(),
            &[&x, &bias],
        );
        let v = Tensor::ones_dtype(&[11], dtype);
        let bad = Tensor::ones_dtype(&[11, 1], dtype);
        assert_eq!(
            P::new(2, vec![O::Binary(B::Add, I(0), I(1))], T(0))
                .unwrap()
                .evaluate(&[&v, &bad])
                .unwrap_err()
                .kind,
            ErrorKind::Broadcast
        );
    }
}

#[test]
fn reductions_match_m1_tree_order() {
    let mut rng = Rng::new(19);
    for dtype in [DType::F32, DType::F64] {
        for n in [0, 1, 7, 1023, 1024, 1025, 2049, 8197, 65539] {
            let x = Tensor::from_f64s(&(0..n).map(|_| rng.normal() * 0.05).collect::<Vec<_>>(), &[n], dtype).unwrap();
            let p = P::new(1, vec![O::Binary(B::Add, I(0), S(1.0))], T(0)).unwrap();
            for r in [R::Sum, R::Prod, R::Max, R::Min] {
                if n == 0 && matches!(r, R::Max | R::Min) {
                    assert_eq!(p.clone().with_reduction(r).evaluate(&[&x]).unwrap_err().kind, ErrorKind::Empty);
                } else {
                    check(&p.clone().with_reduction(r), &[&x]);
                }
            }
        }
        let x = Tensor::from_f64s(&[0.0, -0.0, f64::NAN, 1.0], &[4], dtype).unwrap();
        for r in [R::Max, R::Min] {
            check(&P::new(1, vec![], I(0)).unwrap().with_reduction(r), &[&x]);
        }
    }
}

#[test]
fn validation_and_fallbacks() {
    assert!(P::new(0, vec![], S(1.0)).is_err());
    assert!(P::new(1, vec![O::Unary(U::Neg, T(0))], T(0)).is_err());
    assert!(P::new(1, vec![], I(1)).is_err());
    let ops = (0..MAX_TILE_OPS)
        .map(|i| O::Unary(U::Neg, if i == 0 { I(0) } else { T(i - 1) }))
        .collect::<Vec<_>>();
    assert!(P::new(1, ops.clone(), T(31)).is_ok());
    let mut excess = ops;
    excess.push(O::Unary(U::Neg, T(31)));
    assert!(P::new(1, excess, T(32)).is_err());
    let x = Tensor::ones(&[4]);
    assert!(P::relu_add_mul().evaluate(&[&x]).is_err());
    let double = x.astype(DType::F64).unwrap();
    assert_eq!(P::relu_add_mul().evaluate(&[&x, &x, &double]).unwrap_err().kind, ErrorKind::DType);
    let ints = Tensor::from_vec(vec![i64::MAX, 2, -3], &[3]).unwrap();
    check(&P::new(1, vec![O::Binary(B::Add, I(0), S(1.0))], T(0)).unwrap(), &[&ints]);
    check(&P::new(1, vec![O::Binary(B::Div, I(0), S(2.0))], T(0)).unwrap(), &[&ints]);
    let p = P::new(1, vec![O::Binary(B::FloorDiv, I(0), S(0.0))], T(0)).unwrap();
    assert_eq!(p.evaluate(&[&ints]).unwrap_err().kind, ErrorKind::ZeroDivision);
    // Unused inputs and dead instructions do not require a common grid.
    let unrelated = Tensor::ones(&[3, 2]);
    check(&P::new(2, vec![], I(0)).unwrap(), &[&x, &unrelated]);
    check(
        &P::new(2, vec![O::Unary(U::Neg, I(1)), O::Unary(U::Relu, I(0))], T(1)).unwrap(),
        &[&x, &unrelated],
    );
    check(&P::new(1, vec![], S(3.5)).unwrap(), &[&x]);
}

#[test]
fn tracked_tile_and_gemm_inputs_keep_gradients() {
    let x = Tensor::full(&[3], 2.0);
    let p = P::new(1, vec![O::Binary(B::Mul, I(0), I(0))], T(0)).unwrap().with_reduction(R::Sum);
    let (_, g) = grad(|params| p.evaluate(&[&params[0]]), &[&x]).unwrap();
    assert_eq!(g[0].to_vec::<f32>().unwrap(), vec![4.0; 3]);
    let w = Tensor::ones(&[3, 2]);
    let bias = Tensor::ones(&[2]);
    let a = Tensor::ones(&[4, 3]);
    let (_, g) = grad(|p| a.matmul_epilogue(&p[0], Some(&p[1]), A::Relu)?.sum(), &[&w, &bias]).unwrap();
    assert_eq!(g[0].to_vec::<f32>().unwrap(), vec![4.0; 6]);
    assert_eq!(g[1].to_vec::<f32>().unwrap(), vec![4.0; 2]);
}

#[test]
fn gemm_epilogues_edges_k_panels_strides_and_batches() {
    #[cfg(feature = "blas")]
    ptl_tensor::blas::set_enabled(false);
    let mut rng = Rng::new(3);
    for dtype in [DType::F32, DType::F64, DType::I32, DType::I64] {
        for (m, n, k) in [
            (0, 3, 4),
            (3, 0, 4),
            (3, 3, 0),
            (1, 1, 1),
            (6, 16, 3),
            (7, 17, 193),
            (13, 33, 513),
            (149, 67, 259),
        ] {
            let a = Tensor::from_f64s(&(0..m * k).map(|_| (rng.below(7) as f64) - 3.0).collect::<Vec<_>>(), &[m, k], dtype).unwrap();
            let b = Tensor::from_f64s(&(0..k * n).map(|_| (rng.below(7) as f64) - 3.0).collect::<Vec<_>>(), &[k, n], dtype).unwrap();
            let bias = if n == 1 {
                Tensor::scalar_dtype(0.5, dtype)
            } else {
                Tensor::from_f64s(&(0..n).map(|_| rng.normal()).collect::<Vec<_>>(), &[n], dtype).unwrap()
            };
            for activation in [A::None, A::Relu] {
                for bias in [None, Some(&bias)] {
                    let out = a.matmul_epilogue(&b, bias, activation).unwrap();
                    let want = a.matmul(&b).unwrap();
                    let want = if let Some(bias) = bias { want.add(bias).unwrap() } else { want };
                    let want = if activation == A::Relu { want.relu().unwrap() } else { want };
                    bits(&out, &want);
                }
            }
        }
    }
    let a = Tensor::randn(&[2, 29, 37]).transpose(-1, -2).unwrap();
    let b = Tensor::randn(&[1, 41, 29]).transpose(-1, -2).unwrap();
    let bias = Tensor::randn(&[82]).slice(&[Idx::step(-2)]).unwrap();
    bits(
        &a.matmul_epilogue(&b, Some(&bias), A::Relu).unwrap(),
        &a.matmul(&b).unwrap().add(&bias).unwrap().relu().unwrap(),
    );
    let a = Tensor::ones(&[29]);
    bits(
        &a.matmul_epilogue(&b, Some(&bias), A::Relu).unwrap(),
        &a.matmul(&b).unwrap().add(&bias).unwrap().relu().unwrap(),
    );
    let b = Tensor::ones(&[29]);
    let a = Tensor::ones(&[3, 29]);
    let bias = Tensor::ones(&[3]);
    bits(
        &a.matmul_epilogue(&b, Some(&bias), A::Relu).unwrap(),
        &a.matmul(&b).unwrap().add(&bias).unwrap().relu().unwrap(),
    );
}

#[test]
fn safe_gemm_wrapper_validates_and_does_not_touch_padding() {
    let (m, n, k) = (7, 17, 400);
    let a = vec![0.1f32; m * k];
    let b = vec![0.3f32; k * n];
    let bias = vec![0.7f32; n];
    let mut refc = vec![0.0; m * n];
    gemm_slices(m, n, k, &a, &b, &mut refc);
    let mut c = vec![123.0; m * n + 8];
    gemm_epilogue_slices(
        m,
        n,
        k,
        &a,
        &b,
        &mut c,
        GemmEpilogue {
            bias: Some(&bias),
            activation: A::Relu,
        },
    )
    .unwrap();
    for (got, want) in c[..m * n].iter().zip(refc) {
        assert_eq!(got.to_bits(), (want + 0.7).to_bits());
    }
    assert_eq!(&c[m * n..], &[123.0; 8]);
    assert!(gemm_epilogue_slices(
        m,
        n,
        k,
        &a,
        &b,
        &mut c,
        GemmEpilogue {
            bias: Some(&bias[..n - 1]),
            activation: A::Relu
        }
    )
    .is_err());
    assert!(gemm_epilogue_slices(
        usize::MAX,
        2,
        k,
        &a,
        &b,
        &mut c,
        GemmEpilogue {
            bias: None,
            activation: A::None
        }
    )
    .is_err());
}

#[test]
fn streaming_stores_preserve_rounding_and_are_visible_after_join() {
    let saved = ptl_tensor::num_threads();
    for threads in [1, 4] {
        ptl_tensor::set_num_threads(threads);
        for dtype in [DType::F32, DType::F64] {
            // Each pool chunk exceeds the streaming-store threshold, with a
            // non-vector tail. Include values around zero and NaN/Inf.
            let n = 2_097_159;
            let eps = if dtype == DType::F32 { f32::EPSILON as f64 } else { f64::EPSILON };
            let pattern = [-(1.0 + 2.0 * eps), 0.0, -0.0, 1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY];
            let x = Tensor::from_f64s(&pattern.into_iter().cycle().take(n).collect::<Vec<_>>(), &[n], dtype).unwrap();
            let b = Tensor::full_dtype(&[n], 1.0 + eps, dtype);
            let c = Tensor::full_dtype(&[n], 1.0 + eps, dtype);
            check(&P::relu_add_mul(), &[&x, &b, &c]);
        }
    }
    ptl_tensor::set_num_threads(saved);
}
