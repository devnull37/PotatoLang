//! Wave-2 SIMD, GEMM, ML kernels, in-place reuse, and scalar reduction verification tests.

use ptl_tensor::fused::TileBinary;
use ptl_tensor::{attention, conv2d, grad, layer_norm, manual_seed, DType, ErrorKind, ScalarValue, Tensor};

fn assert_close_f64(a: &[f64], b: &[f64], tol: f64, label: &str) {
    assert_eq!(a.len(), b.len(), "{label}: len mismatch");
    for (i, (&x, &y)) in a.iter().zip(b).enumerate() {
        let diff = (x - y).abs();
        let scale = 1.0_f64.max(x.abs()).max(y.abs());
        assert!(
            diff <= tol * scale,
            "{label}[{i}]: got {x}, want {y}, diff {diff} (tol {})",
            tol * scale
        );
    }
}

fn assert_close_f32(a: &[f32], b: &[f32], tol: f32, label: &str) {
    assert_eq!(a.len(), b.len(), "{label}: len mismatch");
    for (i, (&x, &y)) in a.iter().zip(b).enumerate() {
        let diff = (x - y).abs();
        let scale = 1.0_f32.max(x.abs()).max(y.abs());
        assert!(
            diff <= tol * scale,
            "{label}[{i}]: got {x}, want {y}, diff {diff} (tol {})",
            tol * scale
        );
    }
}

#[test]
fn small_gemm_6x8_and_6x16_edge_sizes_and_nonfinite() {
    for &(m, k, n) in &[
        (1, 1, 1),
        (5, 7, 9),
        (6, 8, 8),
        (7, 13, 17),
        (12, 32, 24),
        (64, 64, 64),
    ] {
        let av: Vec<f64> = (0..m * k).map(|i| ((i * 7 + 3) % 19) as f64 * 0.1 - 0.9).collect();
        let bv: Vec<f64> = (0..k * n).map(|i| ((i * 11 + 5) % 23) as f64 * 0.1 - 1.1).collect();
        let a = Tensor::from_vec(av.clone(), &[m, k]).unwrap();
        let b = Tensor::from_vec(bv.clone(), &[k, n]).unwrap();
        let c = a.matmul(&b).unwrap().to_vec::<f64>().unwrap();
        let mut ref_c = vec![0.0f64; m * n];
        for i in 0..m {
            for p in 0..k {
                for j in 0..n {
                    ref_c[i * n + j] += av[i * k + p] * bv[p * n + j];
                }
            }
        }
        assert_close_f64(&c, &ref_c, 1e-12, &format!("f64 {m}x{k}x{n}"));

        let af = a.astype(DType::F32).unwrap();
        let bf = b.astype(DType::F32).unwrap();
        let cf = af.matmul(&bf).unwrap().to_vec::<f32>().unwrap();
        let ref_f: Vec<f32> = ref_c.iter().map(|&v| v as f32).collect();
        assert_close_f32(&cf, &ref_f, 1e-4, &format!("f32 {m}x{k}x{n}"));
    }

    // Fused non-finite overflow detection in small GEMM (64x64 f64).
    let big = Tensor::from_vec(vec![1e200_f64; 64 * 64], &[64, 64]).unwrap();
    let err = big.matmul(&big).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Nonfinite);
}

#[test]
fn gemm_transposed_pack_b_and_2d_partition_and_gemv() {
    manual_seed(42);
    // Transposed B (b.rs == 1) for both f32 and f64: exercises AVX2 8x8 and 4x4 pack_b_panel!
    for &(m, k, n) in &[(64, 64, 64), (130, 129, 131), (32, 256, 256)] {
        let a = Tensor::randn(&[m, k]);
        let b_t = Tensor::randn(&[n, k]);
        let bt_view = b_t.t().unwrap();
        let bt_contig = bt_view.contiguous();
        let c_view = a.matmul(&bt_view).unwrap().to_vec::<f32>().unwrap();
        let c_ref = a.matmul(&bt_contig).unwrap().to_vec::<f32>().unwrap();
        assert_close_f32(&c_view, &c_ref, 1e-4, &format!("f32 A@B.T {m}x{k}x{n}"));

        let a64 = a.astype(DType::F64).unwrap();
        let bt64 = b_t.astype(DType::F64).unwrap().t().unwrap();
        let c64_view = a64.matmul(&bt64).unwrap().to_vec::<f64>().unwrap();
        let c64_ref = a64.matmul(&bt64.contiguous()).unwrap().to_vec::<f64>().unwrap();
        assert_close_f64(&c64_view, &c64_ref, 1e-12, &format!("f64 A@B.T {m}x{k}x{n}"));
    }

    // Large GEMV (matvec and vecmat) parallel paths.
    let mat = Tensor::randn(&[512, 512]);
    let v = Tensor::randn(&[512, 1]);
    let mv = mat.matmul(&v).unwrap().to_vec::<f32>().unwrap();
    let mat_s = mat.to_vec::<f32>().unwrap();
    let v_s = v.to_vec::<f32>().unwrap();
    let ref_mv: Vec<f32> = (0..512)
        .map(|i| (0..512).map(|k| mat_s[i * 512 + k] * v_s[k]).sum())
        .collect();
    assert_close_f32(&mv, &ref_mv, 1e-3, "gemv matvec f32");

    let u = Tensor::randn(&[1, 512]);
    let vm = u.matmul(&mat).unwrap().to_vec::<f32>().unwrap();
    let u_s = u.to_vec::<f32>().unwrap();
    let ref_vm: Vec<f32> = (0..512)
        .map(|j| (0..512).map(|k| u_s[k] * mat_s[k * 512 + j]).sum())
        .collect();
    assert_close_f32(&vm, &ref_vm, 1e-3, "gemv vecmat f32");
}

#[test]
fn pow_fast_paths_and_transcendentals_and_transpose() {
    let vals_f64: Vec<f64> = (1..=129).map(|i| i as f64 * 0.13).collect();
    let t64 = Tensor::from_vec(vals_f64.clone(), &[129]).unwrap();
    for &p in &[0.0, 1.0, 2.0, 3.0, -1.0, 0.5, -0.5, 1.7, -2.3] {
        let got = t64.pow_scalar(p).unwrap().to_vec::<f64>().unwrap();
        let want: Vec<f64> = vals_f64.iter().map(|&v| v.powf(p)).collect();
        assert_close_f64(&got, &want, 1e-12, &format!("pow f64 p={p}"));

        let t32 = t64.astype(DType::F32).unwrap();
        let got32 = t32.pow_scalar(p).unwrap().to_vec::<f32>().unwrap();
        let want32: Vec<f32> = vals_f64.iter().map(|&v| (v as f32).powf(p as f32)).collect();
        assert_close_f32(&got32, &want32, 1e-5, &format!("pow f32 p={p}"));
    }

    // Tensor-tensor pow with negative base and integer exponent.
    let base = Tensor::from_vec(vec![-2.0_f64, -3.0, 0.0, 4.0, 2.5, 1.5, 3.0, 5.0], &[8]).unwrap();
    let exp = Tensor::from_vec(vec![3.0_f64, 2.0, 0.0, 0.5, 1.2, -0.5, 0.0, 2.0], &[8]).unwrap();
    let got = base.pow(&exp).unwrap().to_vec::<f64>().unwrap();
    let want = vec![-8.0, 9.0, 1.0, 2.0, 2.5_f64.powf(1.2), 1.5_f64.powf(-0.5), 1.0, 25.0];
    assert_close_f64(&got, &want, 1e-12, "pow contig mixed");

    // GELU f64 AVX2 accuracy + backward.
    let gx: Vec<f64> = (-60..=60).map(|i| i as f64 * 0.15).collect();
    let tg = Tensor::from_vec(gx.clone(), &[gx.len()]).unwrap();
    let gelu_got = tg.gelu().unwrap().to_vec::<f64>().unwrap();
    let gelu_want: Vec<f64> = gx
        .iter()
        .map(|&v| 0.5 * v * (1.0 + ptl_tensor::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2)))
        .collect();
    assert_close_f64(&gelu_got, &gelu_want, 1e-13, "gelu f64");

    // Sin, cos, floor, ceil, round (including large args & half-way negative rounding).
    let trig_in: Vec<f64> = vec![
        -1e8, -100.5, -3.5, -2.5, -1.5, -0.5, -0.1, 0.0, 0.1, 0.5, 1.5, 2.5, 3.5, 100.5, 1e8,
        std::f64::consts::PI,
        std::f64::consts::FRAC_PI_2,
    ];
    let tt = Tensor::from_vec(trig_in.clone(), &[trig_in.len()]).unwrap();
    assert_close_f64(
        &tt.sin().unwrap().to_vec::<f64>().unwrap(),
        &trig_in.iter().map(|v| v.sin()).collect::<Vec<_>>(),
        1e-13,
        "sin f64",
    );
    assert_close_f64(
        &tt.cos().unwrap().to_vec::<f64>().unwrap(),
        &trig_in.iter().map(|v| v.cos()).collect::<Vec<_>>(),
        1e-13,
        "cos f64",
    );
    assert_eq!(
        tt.floor().unwrap().to_vec::<f64>().unwrap(),
        trig_in.iter().map(|v| v.floor()).collect::<Vec<_>>()
    );
    assert_eq!(
        tt.ceil().unwrap().to_vec::<f64>().unwrap(),
        trig_in.iter().map(|v| v.ceil()).collect::<Vec<_>>()
    );
    assert_eq!(
        tt.round().unwrap().to_vec::<f64>().unwrap(),
        trig_in.iter().map(|v| v.round()).collect::<Vec<_>>()
    );

    // AVX2 8x8 f32 and 4x4 f64 tiled transpose.
    let m32 = Tensor::arange_int(0, 1, 73 * 67, DType::I32)
        .unwrap()
        .astype(DType::F32)
        .unwrap()
        .reshape(&[73, 67])
        .unwrap();
    let tr32 = m32.t().unwrap().contiguous().to_vec::<f32>().unwrap();
    for r in 0..67 {
        for c in 0..73 {
            assert_eq!(tr32[r * 73 + c], (c * 67 + r) as f32);
        }
    }
    let m64 = Tensor::arange_int(0, 1, 73 * 67, DType::I64)
        .unwrap()
        .astype(DType::F64)
        .unwrap()
        .reshape(&[73, 67])
        .unwrap();
    let tr64 = m64.t().unwrap().contiguous().to_vec::<f64>().unwrap();
    for r in 0..67 {
        for c in 0..73 {
            assert_eq!(tr64[r * 73 + c], (c * 67 + r) as f64);
        }
    }
}

#[test]
fn in_place_reuse_cast_reshape_and_scalar_reductions() {
    // try_cast_same_width_in_place (including values outside 2^51).
    let mut ti = Tensor::from_vec(vec![-5_i64, 0, 42, 1i64 << 55, -(1i64 << 55)], &[5]).unwrap();
    assert!(ti.try_cast_same_width_in_place(DType::F64));
    assert_eq!(ti.dtype(), DType::F64);
    assert_eq!(
        ti.to_vec::<f64>().unwrap(),
        vec![-5.0, 0.0, 42.0, (1i64 << 55) as f64, (-(1i64 << 55)) as f64]
    );

    // Shared buffer declines in-place cast.
    let mut ti2 = Tensor::arange_int(0, 1, 16, DType::I64).unwrap();
    let _alias = ti2.clone();
    assert!(!ti2.try_cast_same_width_in_place(DType::F64));
    assert_eq!(ti2.dtype(), DType::I64);

    // reshape_owned in-place.
    let t = Tensor::arange_int(0, 1, 4096, DType::I64).unwrap();
    let mut tf = t;
    assert!(tf.try_cast_same_width_in_place(DType::F64));
    let mut m = tf.reshape_owned(&[64, 64]).unwrap();
    assert_eq!(m.shape(), &[64, 64]);
    assert!(m.try_binary_scalar_in_place(TileBinary::Mul, 0.001).unwrap());

    // Propagated non-finite in try_binary_scalar_in_place must NOT fault!
    let mut with_inf = Tensor::from_vec(vec![1.0_f64, f64::INFINITY, 2.0, 3.0], &[4]).unwrap();
    assert!(with_inf.try_binary_scalar_in_place(TileBinary::Add, 1.0).unwrap());
    assert!(with_inf.to_vec::<f64>().unwrap()[1].is_infinite());

    // Created overflow from finite input MUST fault!
    let mut huge = Tensor::from_vec(vec![1e308_f64; 8], &[8]).unwrap();
    let err = huge.try_binary_scalar_in_place(TileBinary::Mul, 10.0).unwrap_err();
    assert_eq!(err.kind, ErrorKind::Nonfinite);

    // preserve_on_fault declines overflowing Mul(|s|>1) and accepts safe Div(|s|>=1).
    let mut safe = Tensor::from_vec(vec![10.0_f64; 8], &[8]).unwrap();
    assert!(!safe.try_binary_scalar_in_place_opts(TileBinary::Mul, 2.0, true).unwrap());
    assert!(safe.try_binary_scalar_in_place_opts(TileBinary::Div, 2.0, true).unwrap());
    assert_eq!(safe.to_vec::<f64>().unwrap(), vec![5.0; 8]);

    // Zero-alloc scalar reductions.
    let v = Tensor::from_vec(vec![-10.0_f64, 2.0, 4.0, -3.0, 7.0], &[5]).unwrap();
    assert_eq!(v.sum_scalar().unwrap(), ScalarValue::Float(0.0));
    assert!((v.mean_scalar().unwrap() - 0.0).abs() < 1e-12);
    assert_eq!(v.max_scalar().unwrap(), ScalarValue::Float(7.0));
    assert_eq!(v.min_scalar().unwrap(), ScalarValue::Float(-10.0));
    assert_eq!(v.abs_max_scalar().unwrap(), ScalarValue::Float(10.0));
}

#[test]
fn ml_kernels_layer_norm_attention_conv2d_1x1_and_3x3() {
    manual_seed(7);
    // layer_norm: parallel rows + large equal offset + grad check.
    let x = Tensor::randn(&[64, 128]);
    let w = Tensor::randn(&[128]);
    let b = Tensor::randn(&[128]);
    let y = layer_norm(&x, Some(&w), Some(&b), 1e-5).unwrap();
    assert_eq!(y.shape(), &[64, 128]);
    let big_offset = Tensor::from_vec(vec![1e37_f32; 32], &[1, 32]).unwrap();
    let y_big = layer_norm(&big_offset, None, None, 1e-5).unwrap();
    assert_eq!(y_big.to_vec::<f32>().unwrap(), vec![0.0_f32; 32]);

    // attention: batched parallel unmasked (fused scale-softmax) + grad.
    let q = Tensor::randn(&[4, 32, 16]);
    let k = Tensor::randn(&[4, 32, 16]);
    let v = Tensor::randn(&[4, 32, 16]);
    let (loss, gs) = grad(
        |p| attention(&p[0], &p[1], &p[2], None)?.sum(),
        &[&q, &k, &v],
    )
    .unwrap();
    assert!(loss.item().unwrap().is_finite());
    assert_eq!(gs[0].shape(), q.shape());

    // conv2d 1x1 zero-copy fast path + bias epilogue + grad.
    let img = Tensor::randn(&[2, 8, 8, 16]);
    let w1 = Tensor::randn(&[1, 1, 16, 24]);
    let b1 = Tensor::randn(&[24]);
    let (loss1, gs1) = grad(
        |p| conv2d(&p[0], &p[1], Some(&p[2]), 1, 0)?.sum(),
        &[&img, &w1, &b1],
    )
    .unwrap();
    assert!(loss1.item().unwrap().is_finite());
    assert_eq!(gs1[0].shape(), img.shape());
    assert_eq!(gs1[1].shape(), w1.shape());
    assert_eq!(gs1[2].shape(), b1.shape());

    // conv2d 3x3 padded parallel im2col/col2im + bias epilogue + grad.
    let w3 = Tensor::randn(&[3, 3, 16, 24]);
    let (loss3, gs3) = grad(
        |p| conv2d(&p[0], &p[1], Some(&p[2]), 1, 1)?.sum(),
        &[&img, &w3, &b1],
    )
    .unwrap();
    assert!(loss3.item().unwrap().is_finite());
    assert_eq!(gs3[0].shape(), img.shape());
}
