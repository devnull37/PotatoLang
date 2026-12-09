use ptl_tensor::{assert_grad_close, grad, DType, GradCheckOptions, Idx, Rng, Tensor};
fn t(v: &[f64], s: &[usize]) -> Tensor {
    Tensor::from_vec(v.to_vec(), s).unwrap()
}
fn random(s: &[usize], rng: &mut Rng) -> Tensor {
    Tensor::from_vec(
        (0..s.iter().product())
            .map(|_| rng.uniform() * 1.4 - 0.7)
            .collect::<Vec<_>>(),
        s,
    )
    .unwrap()
}
fn loss(x: Tensor) -> ptl_tensor::Result<Tensor> {
    x.mul(&x)?.sum()
}
#[test]
fn finite_differences_all_m7_vjps() {
    let mut rng = Rng::new(715);
    let mut elements = 0;
    let mut max_abs = 0.0f64;
    let mut max_rel = 0.0f64;
    let opts = GradCheckOptions {
        rtol: 1e-6,
        atol: 1e-9,
    };
    macro_rules! check {
        ($f:expr,$p:expr) => {{
            let r = assert_grad_close($f, $p, opts).unwrap();
            elements += r.elements;
            max_abs = max_abs.max(r.max_abs_error);
            max_rel = max_rel.max(r.max_relative_error);
        }};
    }
    for stride in [1, 2] {
        for padding in [0, 1] {
            let x = random(&[2, 4, 3, 2], &mut rng);
            let w = random(&[2, 2, 2, 3], &mut rng);
            let b = random(&[3], &mut rng);
            check!(
                |p: &[Tensor]| loss(p[0].conv2d(&p[1], Some(&p[2]), stride, padding)?),
                &[&x, &w, &b]
            );
            let x = x
                .slice(&[
                    Idx::All,
                    Idx::Range {
                        start: None,
                        end: None,
                        step: -1,
                    },
                ])
                .unwrap();
            check!(
                |p: &[Tensor]| loss(p[0].conv2d(&p[1], None, stride, padding)?),
                &[&x, &w]
            );
        }
    }
    for stride in [1, 2] {
        let x = random(&[2, 4, 4, 2], &mut rng);
        check!(
            |p: &[Tensor]| loss(p[0].max_pool2d(2, Some(stride))?),
            &[&x]
        );
    }
    let x = random(&[2, 3, 4], &mut rng);
    let w = random(&[4], &mut rng);
    let b = random(&[4], &mut rng);
    check!(
        |p: &[Tensor]| loss(p[0].layer_norm(Some(&p[1]), Some(&p[2]), 1e-5)?),
        &[&x, &w, &b]
    );
    check!(
        |p: &[Tensor]| loss(p[0].layer_norm(None, Some(&p[1]), 1e-3)?),
        &[&x, &b]
    );
    let constant = t(&[3.0, 3.0, 3.0, 3.0], &[1, 4]);
    check!(
        |p: &[Tensor]| p[0].layer_norm(Some(&w), None, 0.1)?.mul(&w)?.sum(),
        &[&constant]
    );
    let table = random(&[4, 3], &mut rng);
    let ids = Tensor::from_vec(vec![2i64, 0, 2, 1], &[2, 2]).unwrap();
    check!(|p: &[Tensor]| loss(p[0].embedding(&ids)?), &[&table]);
    for p in [0.0, 0.2, 0.8, 1.0] {
        check!(
            |params: &[Tensor]| {
                let mut rng = Rng::new(123);
                loss(ptl_tensor::dropout_with(&params[0], p, true, || {
                    rng.uniform()
                })?)
            },
            &[&x]
        );
    }
    for batch in [false, true] {
        let qs = if batch { vec![2, 2, 3] } else { vec![2, 3] };
        let ks = if batch { vec![2, 4, 3] } else { vec![4, 3] };
        let vs = if batch { vec![2, 4, 2] } else { vec![4, 2] };
        let q = random(&qs, &mut rng);
        let k = random(&ks, &mut rng);
        let v = random(&vs, &mut rng);
        let m = random(&[2, 4], &mut rng);
        check!(
            |p: &[Tensor]| loss(p[0].attention(&p[1], &p[2], None)?),
            &[&q, &k, &v]
        );
        check!(
            |p: &[Tensor]| loss(p[0].attention(&p[1], &p[2], Some(&p[3]))?),
            &[&q, &k, &v, &m]
        );
        let mask = Tensor::from_vec(
            vec![true, false, true, true, false, false, false, false],
            &[2, 4],
        )
        .unwrap();
        check!(
            |p: &[Tensor]| loss(p[0].attention(&p[1], &p[2], Some(&mask))?),
            &[&q, &k, &v]
        );
    }
    println!("M7 f64 finite differences: elements={elements}, rtol=1e-6 atol=1e-9, max_abs_error={max_abs:.3e}, max_relative_error={max_rel:.3e}");
}
#[test]
fn convolution_matches_scalar_reference_strides_padding_views_and_empty() {
    let mut rng = Rng::new(7);
    for dtype in [DType::F32, DType::F64] {
        for stride in [1, 2] {
            for padding in [0, 1, 2] {
                for b in [0, 1, 2] {
                    for ci in [0, 1, 3] {
                        let x = random(&[b, 4, 5, ci], &mut rng)
                            .cast(dtype)
                            .unwrap()
                            .slice(&[
                                Idx::All,
                                Idx::Range {
                                    start: None,
                                    end: None,
                                    step: -1,
                                },
                            ])
                            .unwrap();
                        let w = random(&[3, 2, ci, 2], &mut rng).cast(dtype).unwrap();
                        let bias = t(&[0.2, -0.3], &[2]).cast(dtype).unwrap();
                        let out = x.conv2d(&w, Some(&bias), stride, padding).unwrap();
                        let sh = out.shape();
                        for batch in 0..b {
                            for oy in 0..sh[1] {
                                for ox in 0..sh[2] {
                                    for co in 0..2 {
                                        let mut value = bias.get(&[co]).unwrap();
                                        for ky in 0..3 {
                                            for kx in 0..2 {
                                                for ch in 0..ci {
                                                    let iy = oy * stride + ky;
                                                    let ix = ox * stride + kx;
                                                    if iy >= padding
                                                        && iy - padding < 4
                                                        && ix >= padding
                                                        && ix - padding < 5
                                                    {
                                                        value += x
                                                            .get(&[
                                                                batch,
                                                                iy - padding,
                                                                ix - padding,
                                                                ch,
                                                            ])
                                                            .unwrap()
                                                            * w.get(&[ky, kx, ch, co]).unwrap();
                                                    }
                                                }
                                            }
                                        }
                                        assert!(
                                            (out.get(&[batch, oy, ox, co]).unwrap() - value).abs()
                                                < if dtype == DType::F32 { 1e-5 } else { 1e-12 }
                                        );
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    let x = Tensor::zeros_dtype(&[1, 2, 2, 1], DType::F64);
    let w = Tensor::ones_dtype(&[3, 3, 1, 1], DType::F64);
    assert_eq!(x.conv2d(&w, None, 1, 0).unwrap().shape(), &[1, 0, 0, 1]);
    let (_, gs) = grad(|p| p[0].conv2d(&p[1], None, 1, 0)?.sum(), &[&x, &w]).unwrap();
    assert!(gs.iter().all(|g| g.to_f64_vec().iter().all(|&x| x == 0.0)));
}
#[test]
fn pool_ties_overlaps_and_embedding_accumulate() {
    let x = t(
        &[1.0, 1.0, 0.0, 1.0, 2.0, 0.0, 0.0, 0.0, 0.0],
        &[1, 3, 3, 1],
    );
    let (_, g) = grad(|p| p[0].max_pool2d(2, Some(1))?.sum(), &[&x]).unwrap();
    assert_eq!(
        g[0].to_f64_vec(),
        vec![0.0, 0.0, 0.0, 0.0, 4.0, 0.0, 0.0, 0.0, 0.0]
    );
    let x = t(&[1.0, 1.0, 1.0, 1.0], &[1, 2, 2, 1]);
    let (_, g) = grad(|p| p[0].max_pool2d(2, None)?.sum(), &[&x]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![1.0, 0.0, 0.0, 0.0]);
    let w = t(&[1.0; 6], &[3, 2]);
    let ids = Tensor::from_vec(vec![2i64, 2, 0], &[3]).unwrap();
    let (_, g) = grad(|p| p[0].embedding(&ids)?.sum(), &[&w]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![1.0, 1.0, 0.0, 0.0, 2.0, 2.0]);
    assert_eq!(
        w.embedding(&Tensor::from_vec(vec![-1i64], &[1]).unwrap())
            .unwrap_err()
            .diag_code(),
        "R205"
    );
    assert_eq!(
        w.embedding(&Tensor::from_vec(vec![3i32], &[1]).unwrap())
            .unwrap_err()
            .diag_code(),
        "R205"
    );
}
#[test]
fn attention_masks_stability_and_repeated_use() {
    for dt in [DType::F32, DType::F64] {
        let q = t(&[1.0, 0.0, 0.0, 1.0], &[2, 2]).cast(dt).unwrap();
        let v = t(&[2.0, 3.0, 5.0, 7.0], &[2, 2]).cast(dt).unwrap();
        let m = Tensor::from_vec(vec![true, false, false, false], &[2, 2]).unwrap();
        let y = q.attention(&q, &v, Some(&m)).unwrap();
        assert_eq!(y.to_f64_vec(), vec![2.0, 3.0, 0.0, 0.0]);
        let (_, g) = grad(|p| p[0].attention(&p[0], &p[1], Some(&m))?.sum(), &[&q, &v]).unwrap();
        assert_eq!(g[0].to_f64_vec(), vec![0.0; 4]);
        assert_eq!(g[1].to_f64_vec(), vec![1.0, 1.0, 0.0, 0.0]);
        let m = t(
            &[0.0, f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY],
            &[2, 2],
        )
        .cast(dt)
        .unwrap();
        assert_eq!(
            q.attention(&q, &v, Some(&m)).unwrap().to_f64_vec(),
            y.to_f64_vec()
        );
        let q = t(&[100.0, 100.0], &[1, 2]).cast(dt).unwrap();
        assert!(
            q.attention(&q, &t(&[5.0], &[1, 1]).cast(dt).unwrap(), None)
                .unwrap()
                .item()
                .unwrap()
                == 5.0
        );
        let k = Tensor::zeros_dtype(&[0, 2], dt);
        let v = Tensor::zeros_dtype(&[0, 3], dt);
        assert_eq!(
            q.attention(&k, &v, None).unwrap().to_f64_vec(),
            vec![0.0; 3]
        );
    }
}
#[test]
fn dropout_identity_mask_and_rng_consumption() {
    let x = t(&[1.0; 8], &[8]);
    for (p, train) in [(0.0, true), (0.5, false), (1.0, true)] {
        let mut draws = 0;
        let y = ptl_tensor::dropout_with(&x, p, train, || {
            draws += 1;
            0.8
        })
        .unwrap();
        assert_eq!(draws, 0);
        assert_eq!(
            y.to_f64_vec(),
            vec![if p == 1.0 && train { 0.0 } else { 1.0 }; 8]
        );
    }
    let (_, g) = grad(
        |p| {
            let mut i = 0;
            ptl_tensor::dropout_with(&p[0], 0.5, true, || {
                i += 1;
                if i % 2 == 0 {
                    0.8
                } else {
                    0.2
                }
            })?
            .sum()
        },
        &[&x],
    )
    .unwrap();
    assert_eq!(
        g[0].to_f64_vec(),
        vec![0.0, 2.0, 0.0, 2.0, 0.0, 2.0, 0.0, 2.0]
    );
}
#[test]
fn arguments_nonfinite_and_snapshots() {
    let x = t(&[1.0; 4], &[1, 2, 2, 1]);
    let w = t(&[2.0], &[1, 1, 1, 1]);
    let snap = x.clone();
    assert_eq!(x.conv2d(&w, None, 0, 0).unwrap_err().diag_code(), "R206");
    assert_eq!(
        x.conv2d(&w, None, 1, usize::MAX).unwrap_err().diag_code(),
        "X400"
    );
    assert_eq!(
        x.conv2d(&w.cast(DType::F32).unwrap(), None, 1, 0)
            .unwrap_err()
            .diag_code(),
        "X403"
    );
    assert!(x.dropout(-0.1, true).is_err());
    assert!(x.dropout(f64::NAN, false).is_err());
    assert!(x.layer_norm(None, None, 0.0).is_err());
    let bad = t(&[f64::MAX], &[1, 1, 1, 1]);
    assert_eq!(bad.conv2d(&w, None, 1, 0).unwrap_err().diag_code(), "X406");
    let q = t(&[f64::MAX], &[1, 1]);
    assert_eq!(
        q.attention(&q, &t(&[1.0], &[1, 1]), None)
            .unwrap_err()
            .diag_code(),
        "X406"
    );
    assert_eq!(snap.to_f64_vec(), x.to_f64_vec());
}

#[test]
fn nonfinite_in_other_rows_cannot_hide_new_model_faults() {
    // A finite row's affine overflow must be attributed to layer_norm even
    // when another row propagates infinity. Normalization itself stays finite.
    let x = t(
        &[f64::INFINITY, 0.0, -2.0, -1.0, 0.0, 1.0, 2.0, 3.0],
        &[2, 4],
    );
    let w = t(&[f64::MAX; 4], &[4]);
    assert_eq!(
        x.layer_norm(Some(&w), None, 1e-5).unwrap_err().diag_code(),
        "X406"
    );
    // Finite addition overflowing towards -inf is not an intentional mask.
    let q = t(&[-(f32::MAX as f64)], &[1, 1]).cast(DType::F32).unwrap();
    let k = t(&[1.0], &[1, 1]).cast(DType::F32).unwrap();
    let v = k.clone();
    let mask = q.clone();
    assert_eq!(
        q.attention(&k, &v, Some(&mask)).unwrap_err().diag_code(),
        "X406"
    );
    let _allow = ptl_tensor::allow_nonfinite(true);
    assert!(q.attention(&k, &v, Some(&mask)).is_ok());
}
#[test]
fn saved_model_values_are_immutable_under_cow_writes() {
    let x = t(&[1.0, 2.0, 3.0, 4.0], &[1, 2, 2, 1]);
    let w = t(&[2.0], &[1, 1, 1, 1]);
    let tape = ptl_tensor::GradTape::start().unwrap();
    let x = tape.watch(&x).unwrap();
    let mut ww = tape.watch(&w).unwrap();
    let original = ww.clone();
    let y = x.conv2d(&ww, None, 1, 0).unwrap();
    ww.fill(100.0);
    let g = tape.gradient(&y.sum().unwrap(), &[&x, &original]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![2.0; 4]);
    assert_eq!(g[1].item().unwrap(), 10.0);
    assert_eq!(original.item().unwrap(), 2.0);
}
