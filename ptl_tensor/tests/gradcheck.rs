//! Finite-difference gradient checks (f64) for every differentiable op.

use ptl_tensor::{concat, grad, manual_seed, no_grad, stack, where_, DType, GradTape, Idx, Result, Rng, Tensor};

fn randn64(shape: &[usize], rng: &mut Rng) -> Tensor {
    Tensor::randn_with(shape, rng).cast(DType::F64).unwrap()
}

/// Positive values in [0.5, 2.0).
fn pos64(shape: &[usize], rng: &mut Rng) -> Tensor {
    let v: Vec<f64> = (0..shape.iter().product::<usize>()).map(|_| 0.5 + 1.5 * rng.uniform()).collect();
    Tensor::from_vec(v, shape).unwrap()
}

/// Check d f / d params against central differences. `f` may return any
/// shape; it is reduced to a scalar with fixed random weights.
fn check<F>(name: &str, params: &[Tensor], f: F)
where
    F: Fn(&[Tensor]) -> Result<Tensor>,
{
    let mut rng = Rng::new(99);
    let probe = no_grad(|| f(params)).unwrap();
    let w = randn64(probe.shape(), &mut rng).cast(probe.dtype()).unwrap();
    let scalar = |p: &[Tensor]| -> Result<Tensor> { f(p)?.mul(&w)?.sum() };
    let refs: Vec<&Tensor> = params.iter().collect();
    let report = ptl_tensor::assert_grad_close(scalar, &refs,
        ptl_tensor::GradCheckOptions { rtol: 1e-6, atol: 1e-9 })
        .unwrap_or_else(|e| panic!("{name}: {e}"));
    println!("{name}: {} elements, max_abs={:.3e}, max_rel={:.3e}",
        report.elements, report.max_abs_error, report.max_relative_error);
}

#[test]
fn grad_binary_ops_with_broadcasting() {
    let mut r = Rng::new(1);
    // Equal-rank broadcasting (size-1 axes on both sides).
    let a = randn64(&[3, 1, 4], &mut r);
    let b = randn64(&[1, 2, 4], &mut r);
    check("add", &[a.clone(), b.clone()], |p| p[0].add(&p[1]));
    check("sub", &[a.clone(), b.clone()], |p| p[0].sub(&p[1]));
    check("mul", &[a.clone(), b.clone()], |p| p[0].mul(&p[1]));
    let d = pos64(&[1, 2, 4], &mut r);
    check("div", &[a.clone(), d.clone()], |p| p[0].div(&p[1]));
    let base = pos64(&[3, 1, 4], &mut r);
    check("pow", &[base, b.clone()], |p| p[0].pow(&p[1]));
    let s = randn64(&[], &mut r);
    check("scalar-broadcast", &[a.clone(), s], |p| p[0].mul(&p[1])?.add_scalar(2.0));
    check("scalar helpers", &[a.clone()], |p| p[0].mul_scalar(3.0)?.rsub_scalar(1.0)?.div_scalar(2.0)?.add_scalar(0.5));
    check("rdiv/pow_scalar", &[d.clone()], |p| p[0].rdiv_scalar(2.0)?.add(&p[0].pow_scalar(1.5)?));
    // Bias rule: (B, N) + (N).
    let m = randn64(&[5, 4], &mut r);
    let bias = randn64(&[4], &mut r);
    check("bias add", &[m.clone(), bias.clone()], |p| p[0].add(&p[1]));
    check("bias mul", &[m.clone(), bias.clone()], |p| p[1].mul(&p[0]));
    // Python % and //, maximum/minimum, clip.
    check("rem", &[a.clone(), d.clone()], |p| p[0].rem(&p[1]));
    check("floor_div (zero grad)", &[a.clone(), d.clone()], |p| p[0].floor_div(&p[1])?.add(&p[0]));
    check("maximum", &[a.clone(), b.clone()], |p| p[0].maximum(&p[1]));
    check("minimum", &[a.clone(), b.clone()], |p| p[0].minimum(&p[1]));
    check("clip", &[m.clone()], |p| p[0].clip(Some(-0.5), Some(0.7)));
}

#[test]
fn grad_unary_ops() {
    let mut r = Rng::new(2);
    let x = randn64(&[4, 5], &mut r);
    let p = pos64(&[4, 5], &mut r);
    check("exp", &[x.clone()], |p| p[0].exp());
    check("log", &[p.clone()], |p| p[0].log());
    check("tanh", &[x.clone()], |p| p[0].tanh());
    check("sigmoid", &[x.clone()], |p| p[0].sigmoid());
    check("relu", &[x.clone()], |p| p[0].relu());
    check("sqrt", &[p.clone()], |p| p[0].sqrt());
    check("abs", &[x.clone()], |p| p[0].abs());
    check("neg", &[x.clone()], |p| p[0].neg());
    check("gelu", &[x.clone()], |p| p[0].gelu());
}

#[test]
fn grad_reductions() {
    let mut r = Rng::new(3);
    let x = randn64(&[3, 4, 5], &mut r);
    check("sum all", &[x.clone()], |p| p[0].sum());
    for ax in [0isize, 1, 2, -1] {
        for keep in [false, true] {
            check("sum axis", &[x.clone()], |p| p[0].sum_axis(ax, keep));
            check("mean axis", &[x.clone()], |p| p[0].mean_axis(ax, keep));
            check("max axis", &[x.clone()], |p| p[0].max_axis(ax, keep));
            check("min axis", &[x.clone()], |p| p[0].min_axis(ax, keep));
        }
    }
    check("prod all", &[x.clone()], |p| p[0].prod());
    check("min all", &[x.clone()], |p| p[0].min());
    for ax in [0isize, 1, 2, -1] {
        for keep in [false, true] {
            check("prod axis", &[x.clone()], |p| p[0].prod_opt(Some(ax), keep));
            check("var axis", &[x.clone()], |p| p[0].var_opt(Some(ax), keep, 0));
            check("std axis", &[x.clone()], |p| p[0].std_opt(Some(ax), keep, 0));
        }
    }
    check("mean all", &[x.clone()], |p| p[0].mean());
    check("max all", &[x.clone()], |p| p[0].max());
    check("var all", &[x.clone()], |p| p[0].var());
    check("std axis", &[x.clone()], |p| p[0].std_axis(1, false));
    check("var ddof", &[x.clone()], |p| p[0].var_opt(Some(-1), true, 1));
    check("logsumexp all", &[x.clone()], |p| p[0].logsumexp());
    check("logsumexp axis", &[x.clone()], |p| p[0].logsumexp_axis(1, false));
    check("logsumexp keepdims", &[x.clone()], |p| p[0].logsumexp_axis(-1, true));
}

#[test]
fn grad_matmul() {
    let mut r = Rng::new(4);
    let a = randn64(&[5, 7], &mut r);
    let b = randn64(&[7, 3], &mut r);
    check("matmul 2d", &[a.clone(), b.clone()], |p| p[0].matmul(&p[1]));
    let v = randn64(&[7], &mut r);
    check("matmul mat@vec", &[a.clone(), v.clone()], |p| p[0].matmul(&p[1]));
    let u = randn64(&[5], &mut r);
    check("matmul vec@mat", &[u.clone(), a.clone()], |p| p[0].matmul(&p[1]));
    check("matmul dot", &[v.clone(), v.clone()], |p| p[0].matmul(&p[1]));
    let ba = randn64(&[2, 1, 4, 3], &mut r);
    let bb = randn64(&[3, 3, 2], &mut r);
    check("matmul batched broadcast", &[ba, bb], |p| p[0].matmul(&p[1]));
    // Transposed (strided) operand.
    check("matmul a^T", &[a.clone(), randn64(&[5, 2], &mut r)], |p| p[0].t()?.matmul(&p[1]));
}

#[test]
fn grad_softmax_family() {
    let mut r = Rng::new(5);
    let x = randn64(&[4, 6], &mut r);
    check("softmax -1", &[x.clone()], |p| p[0].softmax(-1));
    check("softmax 0", &[x.clone()], |p| p[0].softmax(0));
    check("log_softmax -1", &[x.clone()], |p| p[0].log_softmax(-1));
    check("log_softmax 0", &[x.clone()], |p| p[0].log_softmax(0));
    let labels = Tensor::from_vec(vec![0i32, 5, 2, 2], &[4]).unwrap();
    check("cross_entropy idx", &[x.clone()], |p| p[0].cross_entropy(&labels));
    let t = randn64(&[4, 6], &mut r).softmax(-1).unwrap();
    let dense = pos64(&[4, 6], &mut r);
    check("cross_entropy unnormalized dense", &[x.clone(), dense], |p| p[0].cross_entropy(&p[1]));
    check("mse", &[x.clone(), t.clone()], |p| ptl_tensor::mse(&p[0], &p[1]));
    check("cross_entropy dense (both)", &[x.clone(), t], |p| p[0].cross_entropy(&p[1]));
    let x3 = randn64(&[2, 3, 5], &mut r);
    let l3 = Tensor::from_vec(vec![0i32, 4, 1, 3, 2, 2], &[2, 3]).unwrap();
    check("cross_entropy 3d", &[x3], |p| p[0].cross_entropy(&l3));
}

#[test]
fn grad_shape_ops() {
    let mut r = Rng::new(6);
    let x = randn64(&[3, 4, 5], &mut r);
    check("reshape", &[x.clone()], |p| p[0].reshape(&[4, -1])?.exp());
    check("flatten", &[x.clone()], |p| p[0].flatten());
    check("permute", &[x.clone()], |p| p[0].permute(&[2, 0, 1])?.mul(&p[0].permute(&[2, 0, 1])?));
    check("transpose+reshape(copy)", &[x.clone()], |p| p[0].transpose(0, 2)?.reshape(&[-1]));
    check("slice", &[x.clone()], |p| {
        p[0].slice(&[Idx::Range { start: Some(-2), end: None, step: 1 }, Idx::At(1), Idx::Range { start: Some(0), end: Some(5), step: 2 }])
    });
    check("narrow", &[x.clone()], |p| p[0].narrow(2, 1, 3));
    check("broadcast_to", &[randn64(&[4, 1], &mut r)], |p| p[0].broadcast_to(&[2, 4, 3]));
    check("unsqueeze/squeeze", &[x.clone()], |p| p[0].unsqueeze(1)?.squeeze(1)?.unsqueeze(-1));
    let y = randn64(&[3, 2, 5], &mut r);
    check("concat", &[x.clone(), y.clone()], |p| concat(&[&p[0], &p[1], &p[0]], 1));
    let z = randn64(&[3, 4, 5], &mut r);
    check("stack", &[x.clone(), z.clone()], |p| stack(&[&p[0], &p[1]], 1));
    let cond = x.gt(&z).unwrap();
    check("where", &[x.clone(), randn64(&[5], &mut r)], |p| where_(&cond, &p[0], &p[1]));
    check("copy", &[x.clone()], |p| p[0].t()?.contiguous_copy().sigmoid());
    check("astype f64", &[x.clone()], |p| p[0].astype(DType::F64));
    check("contiguous", &[x.clone()], |p| p[0].t()?.contiguous().sigmoid());
    check("slice neg step + newaxis", &[x.clone()], |p| {
        p[0].slice(&[Idx::step(-1), Idx::NewAxis, Idx::Ellipsis, Idx::Range { start: Some(4), end: Some(0), step: -2 }])
    });
    let idx = Tensor::from_vec(vec![2i64, 0, 2, -1], &[2, 2]).unwrap();
    check("take (repeated idx)", &[x.clone()], |p| p[0].take(&idx, 1));
    let mask = Tensor::from_vec(vec![true, false, true], &[3]).unwrap();
    check("masked_select", &[x.clone()], |p| p[0].masked_select(&mask));
    check("rearrange", &[x.clone()], |p| p[0].rearrange("a b c -> c (a b)", &[]));
    check("rearrange split", &[x.clone()], |p| p[0].rearrange("a (b1 b2) c -> b2 a b1 c", &[("b1", 2)]));
    check("transpose_all/expand_dims/squeeze_all", &[x.clone()], |p| p[0].transpose_all()?.expand_dims(0)?.squeeze_all());
}

#[test]
fn grad_composite_mlp_and_reuse() {
    let mut r = Rng::new(7);
    let x = randn64(&[6, 5], &mut r);
    let w1 = randn64(&[5, 4], &mut r);
    let b1 = randn64(&[4], &mut r);
    let w2 = randn64(&[4, 3], &mut r);
    let labels = Tensor::from_vec(vec![0i32, 1, 2, 1, 0, 2], &[6]).unwrap();
    check("mlp", &[w1, b1, w2], |p| {
        let h = x.matmul(&p[0])?.add(&p[1])?.tanh()?;
        h.matmul(&p[2])?.cross_entropy(&labels)
    });
    // Same tensor used several times: gradients accumulate.
    let a = randn64(&[3], &mut r);
    check("reuse", &[a.clone()], |p| p[0].mul(&p[0])?.add(&p[0])?.mul(&p[0].exp()?));
}

#[test]
fn grad_api_behaviour() {
    manual_seed(11);
    let w = Tensor::randn(&[3]);
    let unused = Tensor::randn(&[2, 2]);
    let (loss, g) = grad(|p| p[0].mul_scalar(2.0)?.sum(), &[&w, &unused]).unwrap();
    assert!(loss.item().is_ok());
    assert_eq!(g[0].to_vec::<f32>().unwrap(), vec![2.0; 3]);
    assert_eq!(g[1].to_vec::<f32>().unwrap(), vec![0.0; 4]);

    // no_grad inside the closure cuts the graph.
    let (_, g) = grad(|p| no_grad(|| p[0].mul_scalar(5.0))?.add(&p[0])?.sum(), &[&w]).unwrap();
    assert_eq!(g[0].to_vec::<f32>().unwrap(), vec![1.0; 3]);

    // Nested tapes are rejected; a failed closure releases the tape.
    let err = grad(|p| {
        let _ = grad(|q| q[0].sum(), &[&p[0]])?;
        p[0].sum()
    }, &[&w]);
    assert_eq!(err.unwrap_err().code(), "tensor.autograd");
    let err = grad(|p| p[0].matmul(&Tensor::zeros(&[5, 5])), &[&w]);
    assert_eq!(err.unwrap_err().diag_code(), "X401");
    // M4 provides a product VJP.
    assert!(grad(|p| p[0].prod(), &[&w]).is_ok());
    assert!(grad(|p| p[0].sum(), &[&w]).is_ok());

    // Non-scalar loss is an error.
    assert!(grad(|p| p[0].exp(), &[&w]).is_err());
    // Int params are rejected.
    assert!(grad(|p| p[0].sum(), &[&Tensor::zeros_dtype(&[2], DType::I32)]).is_err());

    // GradTape: gradient w.r.t. an intermediate, f32/f64 cast is differentiable.
    let tape = GradTape::start().unwrap();
    let x = tape.watch(&Tensor::from_vec(vec![1.0f32, 2.0], &[2]).unwrap()).unwrap();
    let h = x.cast(DType::F64).unwrap().mul_scalar(3.0).unwrap();
    assert!(h.is_tracked());
    let y = h.mul(&h).unwrap().sum().unwrap();
    let g = tape.gradient(&y, &[&x, &h]).unwrap();
    assert_eq!(g[0].dtype(), DType::F32);
    assert_eq!(g[0].to_vec::<f32>().unwrap(), vec![18.0, 36.0]);
    assert_eq!(g[1].to_vec::<f64>().unwrap(), vec![6.0, 12.0]);
    assert!(!ptl_tensor::is_grad_enabled());
}
