use ptl_rt::{
    Value,
    builtins::{CallResult, Runtime},
    tensor,
};
use ptl_tensor::{DType, Tensor};
fn t(v: &[f64], s: &[usize]) -> Value {
    tensor::wrap(Tensor::from_vec(v.to_vec(), s).unwrap())
}
fn call(rt: &mut Runtime, name: &str, a: &[Value], kw: &[(String, Value)]) -> Value {
    let CallResult::Value(v) = rt.call(name, a, kw).unwrap() else {
        panic!()
    };
    v
}
#[test]
fn builtin_dispatch_keywords_and_validation() {
    let mut rt = Runtime::default();
    let x = t(&[1.0, 2.0, 3.0, 4.0], &[1, 2, 2, 1]);
    let w = t(&[2.0], &[1, 1, 1, 1]);
    let b = t(&[3.0], &[1]);
    let y = call(
        &mut rt,
        "conv2d",
        &[x.clone(), w.clone()],
        &[("bias".into(), b)],
    );
    assert_eq!(
        tensor::expect(&y).unwrap().to_f64_vec(),
        vec![5.0, 7.0, 9.0, 11.0]
    );
    let pool = call(
        &mut rt,
        "max_pool2d",
        &[y],
        &[("kernel".into(), Value::Int(2))],
    );
    assert_eq!(tensor::expect(&pool).unwrap().to_f64_vec(), vec![11.0]);
    let x = t(&[1.0, 3.0], &[1, 2]);
    let ln = call(
        &mut rt,
        "layer_norm",
        &[x.clone()],
        &[("eps".into(), Value::Float(1e-5))],
    );
    let v = tensor::expect(&ln).unwrap().to_f64_vec();
    assert!((v[0] + v[1]).abs() < 1e-12);
    let ids = tensor::wrap(Tensor::from_vec(vec![1i64, 1], &[2]).unwrap());
    let table = t(&[1.0, 2.0, 3.0, 4.0], &[2, 2]);
    let y = call(&mut rt, "embedding", &[table, ids], &[]);
    assert_eq!(
        tensor::expect(&y).unwrap().to_f64_vec(),
        vec![3.0, 4.0, 3.0, 4.0]
    );
    let q = t(&[1.0], &[1, 1]);
    let v = t(&[8.0, 9.0], &[1, 2]);
    let y = call(&mut rt, "attention", &[q.clone(), q, v], &[]);
    assert_eq!(tensor::expect(&y).unwrap().to_f64_vec(), vec![8.0, 9.0]);
    assert!(
        rt.call("conv2d", &[x.clone(), w], &[("x".into(), x.clone())])
            .is_err()
    );
    assert!(
        rt.call(
            "dropout",
            &[x.clone(), Value::Float(0.2)],
            &[("oops".into(), Value::Int(3))]
        )
        .is_err()
    );
    assert!(rt.call("layer_norm", &[], &[]).is_err());
    assert!(
        rt.call("dropout", &[x, Value::Float(0.2), Value::Int(1)], &[])
            .is_err()
    );
}
#[test]
fn dropout_consumes_the_shared_philox_stream_and_reseeds() {
    let mut rt = Runtime::default();
    let x = tensor::wrap(Tensor::ones_dtype(&[16], DType::F32));
    let mut reference = ptl_rt::builtins::rng::Philox::new(0);
    let mask = (0..16)
        .map(|_| {
            if reference.random().unwrap() < 0.4 {
                0.0
            } else {
                (1.0 / 0.6) as f32 as f64
            }
        })
        .collect::<Vec<_>>();
    let y = call(&mut rt, "dropout", &[x.clone(), Value::Float(0.4)], &[]);
    assert_eq!(tensor::expect(&y).unwrap().to_f64_vec(), mask);
    assert_eq!(rt.rng.position(), reference.position());
    let next = call(&mut rt, "random.random", &[], &[]);
    assert_eq!(next, Value::Float(reference.random().unwrap()));
    let pos = rt.rng.position();
    for (p, train) in [(0.0, true), (1.0, true), (0.5, false)] {
        call(
            &mut rt,
            "dropout",
            &[x.clone(), Value::Float(p)],
            &[("train".into(), Value::Bool(train))],
        );
    }
    assert_eq!(rt.rng.position(), pos);
    assert!(
        rt.call("dropout", &[x.clone(), Value::Float(-0.1)], &[])
            .is_err()
    );
    assert_eq!(rt.rng.position(), pos);
    call(&mut rt, "random.seed", &[Value::Int(0)], &[]);
    let z = call(&mut rt, "dropout", &[x, Value::Float(0.4)], &[]);
    assert_eq!(tensor::expect(&z).unwrap().to_f64_vec(), mask);
}
