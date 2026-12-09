use ptl_tensor::{assert_grad_close, grad, no_grad, DType, GradCheckOptions, GradTape, Tensor};

fn t(v: &[f64], sh: &[usize]) -> Tensor { Tensor::from_vec(v.to_vec(), sh).unwrap() }
#[test]
fn product_with_zeros_empty_axes_and_reversed_views() {
    for v in [vec![0.0, 2.0, 3.0], vec![0.0, 2.0, 0.0], vec![2.0, -3.0, 4.0]] {
        let x = t(&v, &[3]);
        assert_grad_close(|p| p[0].prod(), &[&x], GradCheckOptions::default()).unwrap();
    }
    let x = t(&[0.0, 2.0, 3.0, 0.0, 0.0, 4.0], &[2, 3]);
    let (_, g) = grad(|p| p[0].prod_axis(1, false)?.sum(), &[&x]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![6.0, 0.0, 0.0, 0.0, 0.0, 0.0]);
    assert_grad_close(|p| p[0].slice(&[ptl_tensor::Idx::All, ptl_tensor::Idx::step(-1)])?.prod_axis(0, true)?.sum(), &[&x], GradCheckOptions::default()).unwrap();
    let x = Tensor::zeros_dtype(&[2, 0, 3], DType::F64);
    let (loss, g) = grad(|p| p[0].prod_axis(1, false)?.sum(), &[&x]).unwrap();
    assert_eq!(loss.item().unwrap(), 6.0);
    assert_eq!(g[0].shape(), &[2, 0, 3]);
}
#[test]
fn zero_power_is_finite_and_scalar_softmax_keeps_m1_axis_fault() {
    let x = t(&[0.0, 2.0, -3.0], &[3]);
    let (_, g) = grad(|p| p[0].pow_scalar(0.0)?.sum(), &[&x]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![0.0; 3]);
    let x = t(&[2.0], &[]);
    assert_eq!(grad(|p| p[0].softmax(-1), &[&x]).unwrap_err().diag_code(), "X404");
}
#[test]
fn unused_parameters_and_duplicate_wrt_handles() {
    let tape = GradTape::start().unwrap();
    let x = tape.watch(&t(&[2.0, 3.0], &[2])).unwrap();
    let unused = tape.watch(&t(&[9.0], &[])).unwrap();
    let h = x.mul(&x).unwrap();
    let loss = h.add(&h).unwrap().add(&x).unwrap().sum().unwrap();
    let g = tape.gradient(&loss, &[&x, &x, &h, &unused]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![9.0, 13.0]);
    assert_eq!(g[1].to_f64_vec(), vec![9.0, 13.0]);
    assert_eq!(g[2].to_f64_vec(), vec![2.0, 2.0]);
    assert_eq!(g[3].item().unwrap(), 0.0);
    let x = Tensor::zeros_dtype(&[0, 3], DType::F64);
    let (_, g) = grad(|p| p[0].sum(), &[&x]).unwrap();
    assert_eq!(g[0].shape(), &[0, 3]);
    let x = Tensor::zeros_dtype(&[1, 3], DType::F64);
    let (_, g) = grad(|p| p[0].broadcast_to(&[0, 3])?.sum(), &[&x]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![0.0; 3]);
}
#[test]
fn unwinding_errors_stale_nodes_and_thread_local_tapes() {
    let x = t(&[2.0, 3.0], &[2]);
    let result = std::panic::catch_unwind(|| {
        let _ = grad(|p| {
            let _saved = p[0].exp()?;
            panic!("test callback unwind")
        }, &[&x]);
    });
    assert!(result.is_err());
    assert!(!ptl_tensor::is_grad_enabled());
    let stale = {
        let tape = GradTape::start().unwrap();
        let watched = tape.watch(&x).unwrap();
        drop(tape);
        watched
    };
    let (_, g) = grad(|p| p[0].add(&stale)?.sum(), &[&x]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![1.0, 1.0]);
    let jobs: Vec<_> = (0..4).map(|_| std::thread::spawn(|| {
        let x = t(&[2.0, 3.0], &[2]);
        let (_, g) = grad(|p| p[0].mul(&p[0])?.sum(), &[&x]).unwrap();
        assert_eq!(g[0].to_f64_vec(), vec![4.0, 6.0]);
    })).collect();
    for job in jobs { job.join().unwrap(); }
    assert!(no_grad(|| x.exp()).is_ok());
    assert_eq!(grad(|p| p[0].reshape(&[1, 2])?.sum_axis(1, false), &[&x]).unwrap_err().diag_code(), "X405");
}
#[test]
fn finite_difference_checker_f32_and_invalid_requests() {
    let x = Tensor::from_vec(vec![1.0f32, -2.0, 3.0], &[3]).unwrap();
    assert_grad_close(|p| p[0].mul(&p[0])?.mean(), &[&x], GradCheckOptions::default()).unwrap();
    let invalid = GradCheckOptions { rtol: -1.0, atol: 0.0 };
    assert!(assert_grad_close(|p| p[0].sum(), &[&x], invalid).is_err());
    let broken = assert_grad_close(|p| p[0].detach().mul(&p[0])?.sum(), &[&x], GradCheckOptions::default());
    assert!(broken.is_err());
    assert!(!ptl_tensor::is_grad_enabled());
}

#[test]
fn assignment_vjps_keep_snapshots_and_reduce_broadcast_sources() {
    let x = t(&[1.0, 2.0, 3.0, 4.0, 5.0, 6.0], &[2, 3]);
    let s = t(&[2.0, -1.0, 4.0], &[3]);
    assert_grad_close(|p| {
        let snapshot = p[0].clone();
        let mut changed = p[0].clone();
        changed.assign(&[ptl_tensor::Idx::At(1)], &p[1])?;
        changed.mul(&changed)?.sum()?.add(&snapshot.sum()?)
    }, &[&x, &s], GradCheckOptions::default()).unwrap();
    assert_grad_close(|p| {
        let mut changed = p[0].clone();
        let source = changed.slice(&[ptl_tensor::Idx::All, ptl_tensor::Idx::to(-1)])?;
        changed.assign(&[ptl_tensor::Idx::All, ptl_tensor::Idx::from(1)], &source)?;
        changed.set(&[0, 0], 5.0)?;
        changed.mul(&changed)?.sum()
    }, &[&x], GradCheckOptions::default()).unwrap();
    let (_, g) = grad(|p| {
        let mut z = Tensor::zeros_dtype(&[2, 3], DType::F64);
        z.assign(&[], &p[0])?;
        z.sum()
    }, &[&s]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![2.0; 3]);
    let (_, g) = grad(|p| {
        let mut x = p[0].clone();
        assert!(x.assign(&[ptl_tensor::Idx::At(9)], &p[1]).is_err());
        x.sum()
    }, &[&x, &s]).unwrap();
    assert_eq!(g[0].to_f64_vec(), vec![1.0; 6]);
    assert_eq!(x.to_f64_vec(), vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
}
