use ptl_rt::builtins::{host::MemoryHost, CallResult, Runtime};
use ptl_rt::{autograd, tensor, training, Record, RecordType, Tensor, Value};
use ptl_tensor::{AdamOptions, DType, Tensor as K};
fn t(x: &[f64], shape: &[usize]) -> Value {
    Value::Tensor(Tensor::new(K::from_vec(x.to_vec(), shape).unwrap()))
}
fn tree() -> Value {
    Value::Record(
        Record::new(
            RecordType::new("Params", &["w", "nested"]),
            vec![
                t(&[1.0, -2.0], &[2]),
                Value::tuple(vec![Value::Float(3.0), t(&[4.0], &[])]),
            ],
        )
        .unwrap(),
    )
}
fn run(rt: &mut Runtime<MemoryHost>, name: &str, a: &[Value], kw: &[(String, Value)]) -> Value {
    match rt.call(name, a, kw).unwrap() {
        CallResult::Value(v) => v,
        _ => panic!(),
    }
}
#[test]
fn optimizer_tree_matches_grad_tree_and_preserves_copies() {
    let p = tree();
    let snapshot = p.clone();
    let (loss, g) = autograd::value_and_grad(
        |q| {
            let Value::Record(r) = q else { panic!() };
            let Value::Tuple(n) = r.get("nested")? else {
                panic!()
            };
            let a = tensor::binary("*", r.get("w")?, r.get("w")?)?;
            let b = tensor::binary("*", &n.as_slice()[0], &n.as_slice()[0])?;
            let c = tensor::binary("*", &n.as_slice()[1], &n.as_slice()[1])?;
            let mut rt = Runtime::<MemoryHost>::default();
            let sum = run(&mut rt, "sum", &[a], &[]);
            tensor::binary("+", &tensor::binary("+", &sum, &b)?, &c)
        },
        &p,
    )
    .unwrap();
    assert_eq!(ptl_rt::fmt::str(&loss), "30.0");
    let sgd = training::sgd(&p, &g, 0.1).unwrap();
    let Value::Record(r) = &sgd else { panic!() };
    assert_eq!(
        tensor::expect(r.get("w").unwrap()).unwrap().to_f64_vec(),
        vec![0.8, -1.6]
    );
    assert_eq!(p, snapshot);
    assert_eq!(r.type_name(), "Params");
    let initial = training::adam_state(&p).unwrap();
    let old = initial.clone();
    let (updated, state) = training::adam(&p, &g, &initial, AdamOptions::default()).unwrap();
    let Value::Record(s) = state else { panic!() };
    assert_eq!(s.get("step").unwrap(), &Value::Int(1));
    assert_eq!(initial, old);
    assert_ne!(updated, p);
    let clipped = training::clip_grad_norm(&g, 1.0).unwrap();
    let Value::Record(r) = clipped else { panic!() };
    let Value::Tuple(n) = r.get("nested").unwrap() else {
        panic!()
    };
    let norm = tensor::expect(r.get("w").unwrap())
        .unwrap()
        .to_f64_vec()
        .into_iter()
        .map(|x| x * x)
        .sum::<f64>()
        + match n.as_slice()[0] {
            Value::Float(x) => x * x,
            _ => panic!(),
        }
        + tensor::expect(&n.as_slice()[1])
            .unwrap()
            .item()
            .unwrap()
            .powi(2);
    assert!((norm - 1.0).abs() < 1e-12);
    assert!(training::sgd(&p, &Value::Float(1.0), 0.1).is_err());
    assert!(training::adam(&p, &g, &p, AdamOptions::default()).is_err());
    assert!(!ptl_tensor::is_grad_enabled());
}
#[test]
fn registry_keywords_and_shared_rng_minibatches() {
    let mut rt = Runtime::<MemoryHost>::default();
    let p = tree();
    let g = p.clone();
    let st = run(&mut rt, "adam_state", &[], &[("p".into(), p.clone())]);
    let out = run(
        &mut rt,
        "adam",
        &[p.clone(), g.clone(), st],
        &[
            ("lr".into(), Value::Float(0.02)),
            ("beta1".into(), Value::Float(0.8)),
        ],
    );
    assert!(matches!(out, Value::Tuple(_)));
    assert!(rt.call("adam", &[p.clone(), g.clone()], &[]).is_err());
    assert!(rt
        .call(
            "sgd",
            &[p.clone(), g.clone(), Value::Float(0.1)],
            &[("lr".into(), Value::Float(0.1))]
        )
        .is_err());
    assert!(rt.call("clip_grad_norm", &[g.clone()], &[]).is_err());
    let x = Value::Tensor(Tensor::new(
        K::arange_dtype(0.0, 13.0, 1.0, DType::I64)
            .unwrap()
            .reshape(&[13, 1])
            .unwrap(),
    ));
    let y = Value::Tensor(Tensor::new(
        tensor::expect(&x).unwrap().reshape(&[13]).unwrap(),
    ));
    let kw = vec![
        ("size".into(), Value::Int(5)),
        ("shuffle".into(), Value::Bool(true)),
    ];
    let before = rt.rng.position();
    let a = run(&mut rt, "batches", &[x.clone(), y.clone()], &kw);
    assert!(rt.rng.position() > before);
    run(&mut rt, "random.seed", &[Value::Int(0)], &[]);
    let b = run(&mut rt, "batches", &[x.clone(), y.clone()], &kw);
    assert_eq!(a, b);
    let Value::List(rows) = a else { panic!() };
    assert_eq!(rows.len(), 3);
    let mut all = Vec::new();
    for row in rows.iter() {
        let Value::Tuple(row) = row else { panic!() };
        let a = tensor::expect(&row.as_slice()[0]).unwrap().to_f64_vec();
        let b = tensor::expect(&row.as_slice()[1]).unwrap().to_f64_vec();
        assert_eq!(a, b);
        all.extend(b);
    }
    all.sort_by(f64::total_cmp);
    assert_eq!(all, (0..13).map(|v| v as f64).collect::<Vec<_>>());
    let before = rt.rng.position();
    run(
        &mut rt,
        "batches",
        &[x, y],
        &[("shuffle".into(), Value::Bool(false))],
    );
    assert_eq!(before, rt.rng.position());
}
