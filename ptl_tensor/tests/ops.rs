//! Forward-value tests for tensor ops, views, dtypes and errors.

use ptl_tensor::{concat, manual_seed, num_threads, onehot, stack, where_, DType, Idx, Rng, Tensor};

fn t32(v: &[f32], shape: &[usize]) -> Tensor {
    Tensor::from_slice(v, shape).unwrap()
}
fn v32(t: &Tensor) -> Vec<f32> {
    t.to_vec::<f32>().unwrap()
}

#[test]
fn construction_and_metadata() {
    let z = Tensor::zeros(&[2, 3]);
    assert_eq!((z.shape(), z.dtype(), z.numel(), z.ndim()), (&[2usize, 3][..], DType::F32, 6, 2));
    assert_eq!(Tensor::ones_dtype(&[2], DType::I32).to_vec::<i32>().unwrap(), vec![1, 1]);
    assert_eq!(v32(&Tensor::arange(0.0, 5.0, 2.0).unwrap()), vec![0.0, 2.0, 4.0]);
    assert_eq!(Tensor::arange_dtype(3.0, 0.0, -1.0, DType::I32).unwrap().to_vec::<i32>().unwrap(), vec![3, 2, 1]);
    assert_eq!(Tensor::scalar(2.5).item().unwrap(), 2.5);
    assert!(Tensor::from_vec(vec![1.0f32; 5], &[2, 3]).is_err());
    assert_eq!(Tensor::full(&[2], 7.0).to_f64_vec(), vec![7.0, 7.0]);
    manual_seed(5);
    let a = Tensor::randn(&[10]);
    manual_seed(5);
    let b = Tensor::randn(&[10]);
    assert_eq!(v32(&a), v32(&b));
    let u = Tensor::rand_with(&[1000], &mut Rng::new(1));
    assert!(v32(&u).iter().all(|&x| (0.0..1.0).contains(&x)));
    let s = format!("{}", t32(&[1.0, 2.5, -3.0, 4.0], &[2, 2]));
    assert_eq!(s, "tensor([[1.0, 2.5], [-3.0, 4.0]], f32)");
    assert_eq!(format!("{}", Tensor::from_vec(vec![true, false], &[2]).unwrap()), "tensor([True, False], bool)");
    assert_eq!(format!("{}", Tensor::zeros(&[0, 3])), "tensor([], f32, shape=(0, 3))");
    assert_eq!(format!("{}", Tensor::scalar_dtype(1e-5, DType::F64)), "tensor(1e-05, f64)");
    let big = format!("{}", Tensor::zeros(&[2000]));
    assert!(big.contains("..."));
}

#[test]
fn elementwise_and_broadcasting() {
    let a = t32(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], &[2, 3]);
    let b = t32(&[10.0, 20.0, 30.0], &[3]);
    let col = t32(&[1.0, 2.0], &[2, 1]);
    assert_eq!(v32(&a.add(&b).unwrap()), vec![11.0, 22.0, 33.0, 14.0, 25.0, 36.0]);
    assert_eq!(v32(&a.sub(&col).unwrap()), vec![0.0, 1.0, 2.0, 2.0, 3.0, 4.0]);
    assert_eq!(v32(&a.mul(&col).unwrap()), vec![1.0, 2.0, 3.0, 8.0, 10.0, 12.0]);
    assert_eq!(v32(&b.div(&a).unwrap())[0], 10.0);
    // Yukon rule: (2,1)+(3) is refused (NumPy would give (2,3)); (2,1)+(1,3) works.
    assert_eq!(col.add(&b).unwrap_err().diag_code(), "X402");
    assert_eq!(v32(&col.add(&b.unsqueeze(0).unwrap()).unwrap()).len(), 6);
    assert_eq!(v32(&a.pow_scalar(2.0).unwrap())[2], 9.0);
    assert_eq!(v32(&(&a * 2.0 + 1.0))[0], 3.0);
    assert_eq!(v32(&(1.0 - &a))[1], -1.0);
    assert_eq!(v32(&-&a)[0], -1.0);
    assert!(a.add(&t32(&[1.0, 2.0], &[2])).is_err());
    let e = a.add(&Tensor::zeros_dtype(&[3], DType::F64)).unwrap_err();
    assert_eq!(e.code(), "tensor.dtype");

    let x = t32(&[-1.0, 0.0, 1.0, 2.0], &[4]);
    let close = |t: Tensor, want: &[f32]| {
        for (a, b) in v32(&t).iter().zip(want) {
            assert!((a - b).abs() < 1e-6, "{a} vs {b}");
        }
    };
    close(x.exp().unwrap(), &[(-1f32).exp(), 1.0, 1f32.exp(), 2f32.exp()]);
    close(x.relu().unwrap(), &[0.0, 0.0, 1.0, 2.0]);
    close(x.sigmoid().unwrap(), &[0.268_941_43, 0.5, 0.731_058_6, 0.880_797_1]);
    close(x.tanh().unwrap(), &[(-1f32).tanh(), 0.0, 1f32.tanh(), 2f32.tanh()]);
    close(x.abs().unwrap(), &[1.0, 0.0, 1.0, 2.0]);
    close(x.add_scalar(2.0).unwrap().log().unwrap(), &[0.0, 2f32.ln(), 3f32.ln(), 4f32.ln()]);
    close(x.relu().unwrap().sqrt().unwrap(), &[0.0, 0.0, 1.0, 2f32.sqrt()]);
}

#[test]
fn int_and_bool_dtypes() {
    let a = Tensor::from_vec(vec![7i32, -8, 9], &[3]).unwrap();
    let b = Tensor::from_vec(vec![2i32, 3, -4], &[3]).unwrap();
    assert_eq!(a.add(&b).unwrap().to_vec::<i32>().unwrap(), vec![9, -5, 5]);
    // `/` on ints is true division (f64), `//` and `%` follow Python.
    assert_eq!(a.div(&b).unwrap().to_vec::<f64>().unwrap(), vec![3.5, -8.0 / 3.0, -2.25]);
    assert_eq!(a.floor_div(&b).unwrap().to_vec::<i32>().unwrap(), vec![3, -3, -3]);
    assert_eq!(a.rem(&b).unwrap().to_vec::<i32>().unwrap(), vec![1, 1, -3]);
    assert_eq!(a.mul(&b).unwrap().matmul(&b).unwrap().item().unwrap(), (14 * 2 - 24 * 3 - 36 * -4) as f64);
    let z = Tensor::zeros_dtype(&[3], DType::I32);
    assert_eq!(a.floor_div(&z).unwrap_err().diag_code(), "R201");
    assert_eq!(a.rem(&z).unwrap_err().diag_code(), "R201");
    assert_eq!(a.div(&z).unwrap_err().diag_code(), "X406");
    let _policy = ptl_tensor::allow_nonfinite(true);
    assert!(a.div(&z).unwrap().to_vec::<f64>().unwrap()[0].is_infinite()); // explicit NumPy/IEEE mode
    assert_eq!(a.exp().unwrap_err().code(), "tensor.dtype");
    assert_eq!(a.abs().unwrap().to_vec::<i32>().unwrap(), vec![7, 8, 9]);
    assert_eq!(a.sum().unwrap().item().unwrap(), 8.0);
    assert!(a.mean().is_err());
    let m = a.gt(&b).unwrap();
    assert_eq!(m.dtype(), DType::Bool);
    assert_eq!(m.to_vec::<bool>().unwrap(), vec![true, false, true]);
    assert!(m.add(&m).is_err());
    assert_eq!(m.cast(DType::F32).unwrap().to_vec::<f32>().unwrap(), vec![1.0, 0.0, 1.0]);
    let f = t32(&[1.7, -1.7, 3e10], &[3]);
    assert_eq!(f.cast(DType::I32).unwrap().to_vec::<i32>().unwrap(), vec![1, -1, i32::MAX]);
    assert_eq!(f.cast(DType::Bool).unwrap().to_vec::<bool>().unwrap(), vec![true, true, true]);
    let picked = where_(&m, &a, &b).unwrap();
    assert_eq!(picked.to_vec::<i32>().unwrap(), vec![7, 3, 9]);
    assert_eq!(a.eq(&a).unwrap().to_vec::<bool>().unwrap(), vec![true; 3]);
    assert_eq!(a.le(&b).unwrap().to_vec::<bool>().unwrap(), vec![false, true, false]);
}

#[test]
fn views_slicing_reshape_transpose() {
    let x = Tensor::arange(0.0, 24.0, 1.0).unwrap().reshape(&[2, 3, 4]).unwrap();
    // reshape of a contiguous tensor is a view
    assert!(x.shares_storage(&x.reshape(&[6, -1]).unwrap()));
    let s = x.slice(&[Idx::At(1), Idx::range(0, 3), Idx::Range { start: Some(1), end: None, step: 2 }]).unwrap();
    assert_eq!(s.shape(), &[3, 2]);
    assert_eq!(v32(&s), vec![13.0, 15.0, 17.0, 19.0, 21.0, 23.0]);
    assert!(s.shares_storage(&x));
    assert!(!s.is_contiguous());
    let neg = x.slice(&[Idx::At(-1), Idx::At(-1)]).unwrap();
    assert_eq!(v32(&neg), vec![20.0, 21.0, 22.0, 23.0]);
    assert!(x.slice(&[Idx::At(2)]).is_err());
    let empty = x.slice(&[Idx::range(5, 9)]).unwrap();
    assert_eq!(empty.shape(), &[0, 3, 4]);
    // transpose is a view; reshape of it copies
    let t = x.transpose(0, 2).unwrap();
    assert_eq!(t.shape(), &[4, 3, 2]);
    assert_eq!(t.get(&[3, 2, 1]).unwrap(), x.get(&[1, 2, 3]).unwrap());
    let flat = t.reshape(&[-1]).unwrap();
    assert!(!flat.shares_storage(&x));
    assert_eq!(v32(&flat)[..4], [0.0, 12.0, 4.0, 16.0]);
    assert_eq!(v32(&x.permute(&[1, 2, 0]).unwrap().contiguous()).len(), 24);
    assert!(x.permute(&[0, 0, 1]).is_err());
    assert_eq!(x.unsqueeze(0).unwrap().shape(), &[1, 2, 3, 4]);
    assert_eq!(x.unsqueeze(-1).unwrap().shape(), &[2, 3, 4, 1]);
    assert!(x.squeeze(0).is_err());
    let b = t32(&[1.0, 2.0], &[2, 1]).broadcast_to(&[2, 3]).unwrap();
    assert_eq!(b.strides(), &[1, 0]);
    assert_eq!(v32(&b), vec![1.0, 1.0, 1.0, 2.0, 2.0, 2.0]);
    // elementwise on non-contiguous views
    let tv = x.t().unwrap(); // (2,4,3)
    let sum = tv.add(&tv).unwrap();
    assert_eq!(sum.get(&[1, 3, 2]).unwrap(), 2.0 * x.get(&[1, 2, 3]).unwrap());
    assert_eq!(x.narrow(-1, 1, 2).unwrap().shape(), &[2, 3, 2]);
}

#[test]
fn concat_stack_onehot() {
    let a = t32(&[1.0, 2.0, 3.0, 4.0], &[2, 2]);
    let b = t32(&[5.0, 6.0], &[1, 2]);
    assert_eq!(v32(&concat(&[&a, &b], 0).unwrap()), vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
    let c = concat(&[&a, &a.t().unwrap()], 1).unwrap();
    assert_eq!(c.shape(), &[2, 4]);
    assert_eq!(v32(&c), vec![1.0, 2.0, 1.0, 3.0, 3.0, 4.0, 2.0, 4.0]);
    assert!(concat(&[&a, &b], 1).is_err());
    let s = stack(&[&a, &a], 0).unwrap();
    assert_eq!(s.shape(), &[2, 2, 2]);
    let l = Tensor::from_vec(vec![2i32, 0], &[2]).unwrap();
    assert_eq!(v32(&onehot(&l, 3).unwrap()), vec![0.0, 0.0, 1.0, 1.0, 0.0, 0.0]);
    assert!(onehot(&l, 2).is_err());
}

#[test]
fn reductions() {
    let x = t32(&[1.0, 5.0, 3.0, 4.0, 2.0, 6.0], &[2, 3]);
    assert_eq!(x.sum().unwrap().item().unwrap(), 21.0);
    assert_eq!(x.sum().unwrap().shape(), &[] as &[usize]);
    assert_eq!(v32(&x.sum_axis(0, false).unwrap()), vec![5.0, 7.0, 9.0]);
    assert_eq!(x.sum_axis(1, true).unwrap().shape(), &[2, 1]);
    assert_eq!(v32(&x.mean_axis(-1, false).unwrap()), vec![3.0, 4.0]);
    assert_eq!(x.max().unwrap().item().unwrap(), 6.0);
    assert_eq!(v32(&x.max_axis(1, false).unwrap()), vec![5.0, 6.0]);
    assert_eq!(v32(&x.min_axis(0, false).unwrap()), vec![1.0, 2.0, 3.0]);
    assert_eq!(x.argmax().unwrap().item().unwrap(), 5.0);
    assert_eq!(x.argmax_axis(1, false).unwrap().to_vec::<i64>().unwrap(), vec![1, 2]);
    assert_eq!(x.argmax_axis(0, true).unwrap().shape(), &[1, 3]);
    assert!(Tensor::zeros(&[0]).max().is_err());
    assert_eq!(Tensor::zeros(&[0, 3]).sum_axis(0, false).unwrap().to_vec::<f32>().unwrap(), vec![0.0; 3]);
    // large reductions exercise the parallel paths
    let n = 1 << 20;
    let big = Tensor::ones(&[n]);
    assert_eq!(big.sum().unwrap().item().unwrap(), n as f64);
    let m = Tensor::ones(&[1024, 1024]);
    assert!(m.sum_axis(0, false).unwrap().to_vec::<f32>().unwrap().iter().all(|&v| v == 1024.0));
    assert!(m.sum_axis(1, false).unwrap().to_vec::<f32>().unwrap().iter().all(|&v| v == 1024.0));
    assert_eq!(m.mean().unwrap().item().unwrap(), 1.0);
}

#[test]
fn large_elementwise_parallel_matches_scalar() {
    assert!(num_threads() >= 1);
    let mut r = Rng::new(9);
    let n = (1 << 19) + 13;
    let a = Tensor::randn_with(&[n], &mut r);
    let b = Tensor::randn_with(&[n], &mut r);
    let (av, bv) = (v32(&a), v32(&b));
    let s = v32(&a.mul(&b).unwrap().add(&a).unwrap());
    let e = v32(&a.exp().unwrap());
    for i in (0..n).step_by(997) {
        assert_eq!(s[i], av[i] * bv[i] + av[i]);
        assert!((e[i] - av[i].exp()).abs() <= 1e-6 * av[i].exp().max(1.0));
    }
    // broadcast row + column over a big matrix
    let m = Tensor::randn_with(&[700, 900], &mut r);
    let row = Tensor::randn_with(&[900], &mut r);
    let out = m.add(&row).unwrap();
    assert!((out.get(&[699, 899]).unwrap() - (m.get(&[699, 899]).unwrap() + row.get(&[899]).unwrap())).abs() < 1e-6);
}

#[test]
fn matmul_values() {
    let a = t32(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], &[2, 3]);
    let b = t32(&[7.0, 8.0, 9.0, 10.0, 11.0, 12.0], &[3, 2]);
    assert_eq!(v32(&a.matmul(&b).unwrap()), vec![58.0, 64.0, 139.0, 154.0]);
    let v = t32(&[1.0, 0.0, -1.0], &[3]);
    assert_eq!(v32(&a.matmul(&v).unwrap()), vec![-2.0, -2.0]);
    assert_eq!(v.matmul(&v).unwrap().item().unwrap(), 2.0);
    assert_eq!(a.t().unwrap().matmul(&a).unwrap().shape(), &[3, 3]);
    assert!(a.matmul(&a).is_err());
    // batched, broadcast batch
    let mut r = Rng::new(1);
    let x = Tensor::randn_with(&[4, 1, 5, 6], &mut r);
    let y = Tensor::randn_with(&[3, 6, 2], &mut r);
    let z = x.matmul(&y).unwrap();
    assert_eq!(z.shape(), &[4, 3, 5, 2]);
    let xs = x.slice(&[Idx::At(2), Idx::At(0)]).unwrap();
    let ys = y.slice(&[Idx::At(1)]).unwrap();
    let want = xs.matmul(&ys).unwrap();
    let got = z.slice(&[Idx::At(2), Idx::At(1)]).unwrap();
    assert!(got.allclose(&want, 1e-5, 1e-5));
    // big GEMM vs f64 reference
    let a = Tensor::randn_with(&[257, 129], &mut r);
    let b = Tensor::randn_with(&[129, 300], &mut r);
    let c32 = a.matmul(&b).unwrap();
    let c64 = a.cast(DType::F64).unwrap().matmul(&b.cast(DType::F64).unwrap()).unwrap();
    assert!(c32.allclose(&c64, 1e-4, 1e-4));
}

#[test]
fn softmax_and_cross_entropy_values() {
    let x = t32(&[1.0, 2.0, 3.0, 1000.0, 1000.0, -1000.0], &[2, 3]);
    let s = x.softmax(-1).unwrap();
    let sv = v32(&s);
    assert!((sv[0..3].iter().sum::<f32>() - 1.0).abs() < 1e-6);
    assert!((sv[3] - 0.5).abs() < 1e-6 && sv[5] == 0.0, "stable for large logits: {sv:?}");
    let s0 = x.softmax(0).unwrap();
    assert!((s0.sum_axis(0, false).unwrap().to_vec::<f32>().unwrap()[1] - 1.0).abs() < 1e-6);
    let ls = x.log_softmax(-1).unwrap();
    assert!((v32(&ls)[2] - sv[2].ln()).abs() < 1e-5);
    let logits = t32(&[2.0, 1.0, 0.1, 0.5, 2.5, 0.3], &[2, 3]);
    let labels = Tensor::from_vec(vec![0i32, 1], &[2]).unwrap();
    let ce = logits.cross_entropy(&labels).unwrap().item().unwrap();
    let lv = v32(&logits.log_softmax(-1).unwrap());
    let want = -(lv[0] + lv[4]) as f64 / 2.0;
    assert!((ce - want).abs() < 1e-6);
    let dense = logits.cross_entropy(&labels.onehot(3).unwrap()).unwrap().item().unwrap();
    assert!((ce - dense).abs() < 1e-6);
    assert!(logits.cross_entropy(&Tensor::from_vec(vec![0i32, 3], &[2]).unwrap()).is_err());
    assert!(logits.cross_entropy(&Tensor::from_vec(vec![0i32], &[1]).unwrap()).is_err());
}

#[test]
fn errors_have_codes() {
    let e = Tensor::zeros(&[2]).reshape(&[3]).unwrap_err();
    assert_eq!((e.code(), e.diag_code()), ("tensor.reshape", "X408"));
    assert!(e.to_string().starts_with("tensor.reshape: "));
    assert_eq!(Tensor::zeros(&[2]).sum_axis(3, false).unwrap_err().diag_code(), "X404");
    assert_eq!(Tensor::zeros(&[2, 2]).get(&[2, 0]).unwrap_err().code(), "tensor.index");
}
