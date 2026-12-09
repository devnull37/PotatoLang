use ptl_tensor::{adam, adam_state, copies, AdamOptions, DType, Idx, Tensor};

#[test]
fn adam_vector_lanes_and_tails_match_scalar_rounding_with_views_and_snapshots() {
    for dtype in [DType::F32, DType::F64] {
        for n in [0, 1, 3, 4, 5, 31, 128, 1027] {
            let cast = |x: f64| if dtype == DType::F32 { x as f32 as f64 } else { x };
            let values: Vec<f64> = (0..n).map(|i| cast((i as f64-9.0)*0.017)).collect();
            let gradients: Vec<f64> = (0..n).map(|i| cast((i as f64*0.73).sin()*0.3)).collect();
            let mut p = Tensor::from_f64s(&values, &[n], dtype).unwrap();
            // Negative-stride inputs exercise the materialization fallback.
            let g = Tensor::from_f64s(&gradients, &[n], dtype).unwrap()
                .slice(&[Idx::step(-1)]).unwrap();
            let original = p.clone();
            let mut state = adam_state(&p).unwrap();
            let old = state.clone();
            let (mut reference, mut m, mut v) = (values.clone(), vec![0.0; n], vec![0.0; n]);
            let o = AdamOptions { lr: 0.007, beta1: 0.8, beta2: 0.95, eps: 1e-6 };
            for step in 1..=7 {
                (p, state) = adam(&p, &g, &state, o).unwrap();
                for i in 0..n {
                    let gi = gradients[n-1-i];
                    m[i] = cast(o.beta1*m[i]+(1.0-o.beta1)*gi);
                    v[i] = cast(o.beta2*v[i]+(1.0-o.beta2)*gi*gi);
                    reference[i] = cast(reference[i]-o.lr*(m[i]/(1.0-o.beta1.powf(step as f64)))
                        /((v[i]/(1.0-o.beta2.powf(step as f64))).sqrt()+o.eps));
                }
                assert_eq!(p.to_f64_vec(), reference, "dtype={dtype:?} n={n} step={step}");
                assert_eq!(state.m.to_f64_vec(), m);
                assert_eq!(state.v.to_f64_vec(), v);
            }
            assert_eq!(original.to_f64_vec(), values);
            assert_eq!(old.m.to_f64_vec(), vec![0.0; n]);
            assert_eq!(old.v.to_f64_vec(), vec![0.0; n]);
        }
    }
}

#[test]
fn dense_adam_does_not_export_or_import_tensor_storage() {
    let p = Tensor::ones(&[17]);
    let g = Tensor::full(&[17], 0.25);
    let state = adam_state(&p).unwrap();
    copies::enable_copy_events(true);
    let result = adam(&p, &g, &state, AdamOptions::default());
    let events = copies::take_copy_events();
    copies::enable_copy_events(false);
    result.unwrap();
    assert!(events.is_empty(), "{events:?}");
}

#[test]
fn finite_scan_checks_only_the_view_and_never_ignores_nonfinite_values() {
    for dtype in [DType::F32, DType::F64] {
        let mut values = vec![1.0; 19];
        values[8] = f64::INFINITY;
        values[18] = f64::NAN;
        let x = Tensor::from_f64s(&values, &[19], dtype).unwrap();
        assert!(!x.all_finite());
        assert!(x.slice(&[Idx::to(8)]).unwrap().all_finite());
        assert!(!x.slice(&[Idx::step(-1)]).unwrap().all_finite());
        assert!(Tensor::zeros_dtype(&[0], dtype).all_finite());
    }
    assert!(Tensor::from_vec(vec![i64::MAX], &[1]).unwrap().all_finite());
}
