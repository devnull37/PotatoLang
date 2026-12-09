use ptl_rt::{
    RtResult, Tensor, Value,
    builtins::{
        self, CallResult, Runtime,
        host::{Host, MemoryHost},
        rng::Philox,
    },
    fmt,
    tensor::{self, Idx},
};
use ptl_tensor::{DType, Tensor as K};
fn call<H: Host>(r: &mut Runtime<H>, n: &str, a: &[Value], kw: &[(String, Value)]) -> Value {
    match r.call(n, a, kw).unwrap() {
        CallResult::Value(v) => v,
        _ => panic!(),
    }
}
fn t(v: &Value) -> &Tensor {
    if let Value::Tensor(t) = v {
        t
    } else {
        panic!("expected tensor")
    }
}
fn ints(xs: &[i64]) -> Value {
    Value::list(xs.iter().map(|&n| Value::Int(n)).collect())
}
#[test]
fn thin_value_cow_views_and_nested_containers() {
    assert_eq!(std::mem::size_of::<Value>(), 16);
    let original = tensor::wrap(K::from_vec(vec![1i64, 2, 3, 4], &[2, 2]).unwrap());
    assert_eq!(original.tag(), 13);
    let snapshot = original.clone();
    let mut copy = original.clone();
    let view = t(&original)
        .slice(&[
            Idx::All,
            Idx::Range {
                start: None,
                end: None,
                step: -1,
            },
        ])
        .unwrap();
    copy.set_item(
        Value::tuple(vec![Value::Int(0), Value::Int(1)]),
        Value::Int(99),
    )
    .unwrap();
    assert_eq!(
        t(&snapshot).tolist().unwrap(),
        Value::list(vec![ints(&[1, 2]), ints(&[3, 4])])
    );
    assert_eq!(
        t(&copy).tolist().unwrap(),
        Value::list(vec![ints(&[1, 99]), ints(&[3, 4])])
    );
    assert_eq!(
        t(&view).tolist().unwrap(),
        Value::list(vec![ints(&[2, 1]), ints(&[4, 3])])
    );
    let mut view_copy = view.clone();
    view_copy
        .set_item(
            Value::Int(0),
            tensor::wrap(K::from_vec(vec![8i64, 9], &[2]).unwrap()),
        )
        .unwrap();
    assert_eq!(
        t(&view).tolist().unwrap(),
        Value::list(vec![ints(&[2, 1]), ints(&[4, 3])])
    );
    assert_eq!(
        t(&view_copy).tolist().unwrap(),
        Value::list(vec![ints(&[8, 9]), ints(&[4, 3])])
    );
    let mut nested = Value::list(vec![snapshot.clone()]);
    let other = nested.clone();
    if let Value::List(l) = &mut nested {
        l.make_mut()[0]
            .set_item(
                Value::Int(1),
                tensor::wrap(K::from_vec(vec![5i64, 6], &[2]).unwrap()),
            )
            .unwrap();
    }
    assert_eq!(other.get_item(&Value::Int(0)).unwrap(), snapshot);
    assert_eq!(original.py_hash().unwrap_err().code, "R206");
    assert_eq!(original.as_bool().unwrap_err().code, "R207");
    let iter = original.iter().unwrap();
    assert_eq!(iter.collect::<Vec<_>>().len(), 2);
}
#[test]
fn exact_i64_construction_index_assignment_and_printing() {
    let nums = [i64::MIN, 9_007_199_254_740_993, i64::MAX];
    let v = Value::Tensor(Tensor::from_value(&ints(&nums), None).unwrap());
    assert_eq!(t(&v).raw().to_vec::<i64>().unwrap(), nums);
    assert_eq!(v.get_item(&Value::Int(1)).unwrap(), Value::Int(nums[1]));
    assert_eq!(t(&v).tolist().unwrap(), ints(&nums));
    assert_eq!(
        fmt::repr(&v),
        format!("tensor([{}, {}, {}], i64)", nums[0], nums[1], nums[2])
    );
    let mut dest = tensor::wrap(K::zeros_dtype(&[3], DType::I64));
    dest.set_item(Value::Int(1), Value::Int(nums[1])).unwrap();
    assert_eq!(dest.get_item(&Value::Int(1)).unwrap(), Value::Int(nums[1]));
    assert_eq!(
        tensor::binary("+", &dest, &Value::Int(1))
            .unwrap()
            .get_item(&Value::Int(1))
            .unwrap(),
        Value::Int(nums[1] + 1)
    );
}
#[test]
fn strict_broadcast_faults_retain_shapes_and_fixes() {
    for (a, b) in [
        (vec![3], vec![3, 1]),
        (vec![3, 1], vec![3]),
        (vec![2, 3, 4], vec![3, 4]),
        (vec![2, 3], vec![1]),
        (vec![2, 1], vec![2]),
    ] {
        let va = tensor::wrap(K::zeros(&a));
        let vb = tensor::wrap(K::zeros(&b));
        for op in [
            "+", "-", "*", "/", "//", "%", "**", "==", "maximum", "minimum",
        ] {
            let f = tensor::binary(op, &va, &vb).unwrap_err();
            assert_eq!(f.code, "X402", "{op}");
            assert_eq!(f.shapes, Some((a.clone(), b.clone())));
            assert!(f.hint.unwrap().contains("[:, None]"));
        }
    }
    for (a, b, sh) in [
        (vec![2, 3], vec![3], vec![2, 3]),
        (vec![1, 3], vec![2, 1], vec![2, 3]),
        (vec![], vec![2, 3], vec![2, 3]),
        (vec![0, 3], vec![1, 3], vec![0, 3]),
    ] {
        let v = tensor::binary(
            "+",
            &tensor::wrap(K::zeros(&a)),
            &tensor::wrap(K::zeros(&b)),
        )
        .unwrap();
        assert_eq!(t(&v).raw().shape(), sh);
    }
}
#[test]
fn kwargs_methods_scalar_overloads_and_dtype_constants() {
    let mut r = Runtime::<MemoryHost>::default();
    let x = call(
        &mut r,
        "tensor",
        &[],
        &[
            ("data".into(), ints(&[1, 2, 3])),
            ("dtype".into(), builtins::constant("f64").unwrap()),
        ],
    );
    let f = call(
        &mut r,
        "sum",
        std::slice::from_ref(&x),
        &[
            ("axis".into(), Value::Int(0)),
            ("keepdims".into(), Value::Bool(true)),
        ],
    );
    let m = r
        .method(
            &mut x.clone(),
            "sum",
            &[Value::Int(0), Value::Bool(true)],
            &[],
        )
        .unwrap();
    assert_eq!(f, m);
    assert_eq!(call(&mut r, "sum", &[ints(&[1, 2, 3])], &[]), Value::Int(6));
    assert_eq!(call(&mut r, "abs", &[Value::Int(-2)], &[]), Value::Int(2));
    for (name, args, kw) in [
        (
            "zeros",
            vec![Value::Int(2)],
            vec![("shape".into(), Value::Int(3))],
        ),
        (
            "mean",
            vec![x.clone()],
            vec![("axix".into(), Value::Int(0))],
        ),
        (
            "reshape",
            vec![x.clone(), Value::Int(3)],
            vec![("shape".into(), Value::Int(3))],
        ),
        (
            "mean",
            vec![x.clone()],
            vec![
                ("axis".into(), Value::Int(0)),
                ("axis".into(), Value::Int(0)),
            ],
        ),
        (
            "tensor",
            vec![Value::list(vec![ints(&[1]), ints(&[1, 2])])],
            vec![],
        ),
        ("zeros", vec![Value::Int(-1)], vec![]),
        (
            "full",
            vec![
                Value::tuple(vec![Value::Int(i64::MAX), Value::Int(8)]),
                Value::Float(1.0),
            ],
            vec![],
        ),
    ] {
        assert!(r.call(name, &args, &kw).is_err(), "{name}");
    }
    assert_eq!(
        r.call("mean", &[x], &[("axis".into(), Value::str("B"))])
            .unwrap_err()
            .code,
        "X404"
    );
    let bo = call(
        &mut r,
        "tensor",
        &[ints(&[0, 1])],
        &[("dtype".into(), builtins::function("bool").unwrap())],
    );
    assert_eq!(t(&bo).raw().dtype(), DType::Bool);
}
#[test]
fn philox_is_shared_with_scalar_rng_and_reseeding() {
    let mut r = Runtime::<MemoryHost>::default();
    let mut oracle = Philox::new(0);
    let x = call(
        &mut r,
        "rand",
        &[Value::Int(7)],
        &[("dtype".into(), Value::str("f64"))],
    );
    let expected = (0..7).map(|_| oracle.random().unwrap()).collect::<Vec<_>>();
    assert_eq!(t(&x).raw().to_vec::<f64>().unwrap(), expected);
    assert_eq!(
        call(&mut r, "random.random", &[], &[]),
        Value::Float(oracle.random().unwrap())
    );
    let x = call(
        &mut r,
        "randn",
        &[Value::Int(9)],
        &[("dtype".into(), Value::str("f64"))],
    );
    let expected = (0..9)
        .map(|_| oracle.gauss(0.0, 1.0).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(t(&x).raw().to_vec::<f64>().unwrap(), expected);
    assert_eq!(
        call(&mut r, "random.gauss", &[], &[]),
        Value::Float(oracle.gauss(0.0, 1.0).unwrap())
    );
    call(&mut r, "random.seed", &[Value::Int(0)], &[]);
    let mut o = Philox::new(0);
    let expected = (0..7).map(|_| o.random().unwrap()).collect::<Vec<_>>();
    assert_eq!(
        t(&call(
            &mut r,
            "rand",
            &[Value::Int(7)],
            &[("dtype".into(), Value::str("f64"))]
        ))
        .raw()
        .to_vec::<f64>()
        .unwrap(),
        expected
    );
    let a = call(
        &mut r,
        "randint",
        &[
            Value::Int(-2),
            Value::Int(3),
            Value::tuple(vec![Value::Int(100)]),
        ],
        &[],
    );
    assert!(
        t(&a)
            .raw()
            .to_vec::<i64>()
            .unwrap()
            .iter()
            .all(|&n| (-2..3).contains(&n))
    );
}
#[derive(Default)]
struct Files {
    memory: MemoryHost,
    files: std::collections::BTreeMap<String, Vec<u8>>,
}
impl Host for Files {
    fn write(&mut self, s: &str) -> RtResult<()> {
        self.memory.write(s)
    }
    fn read_line(&mut self) -> RtResult<Option<String>> {
        self.memory.read_line()
    }
    fn read_all(&mut self) -> RtResult<String> {
        self.memory.read_all()
    }
    fn perf_counter(&mut self) -> RtResult<f64> {
        Ok(0.0)
    }
    fn read_bytes(&mut self, p: &str) -> RtResult<Vec<u8>> {
        self.files
            .get(p)
            .cloned()
            .ok_or_else(|| ptl_rt::Fault::new("R218", "missing file"))
    }
    fn write_bytes(&mut self, p: &str, b: &[u8]) -> RtResult<()> {
        self.files.insert(p.into(), b.into());
        Ok(())
    }
    fn read_file(&mut self, p: &str) -> RtResult<String> {
        String::from_utf8(self.read_bytes(p)?).map_err(|_| ptl_rt::Fault::new("R218", "not UTF8"))
    }
}
#[test]
fn loaders_use_injected_host_and_roundtrip_views_all_dtypes() {
    let mut r = Runtime::new(Files::default(), 0);
    for d in ptl_tensor::ALL_DTYPES {
        let x = tensor::wrap(
            K::from_f64s(&[1., 2., 3., 4., 5., 6.], &[2, 3], d)
                .unwrap()
                .transpose_all()
                .unwrap(),
        );
        call(
            &mut r,
            "save_npy",
            &[Value::str("array.npy"), x.clone()],
            &[],
        );
        assert_eq!(call(&mut r, "load_npy", &[Value::str("array.npy")], &[]), x);
    }
    r.host
        .files
        .insert("data.csv".into(), b"a,b\n1,2\n3,4\n".to_vec());
    let x = call(
        &mut r,
        "load_csv",
        &[Value::str("data.csv")],
        &[("dtype".into(), Value::str("f64"))],
    );
    assert_eq!(t(&x).raw().shape(), [2, 2]);
    r.host.files.insert(
        "data.json".into(),
        b"{\"labels\":[1,2],\"ok\":true}".to_vec(),
    );
    assert!(matches!(
        call(&mut r, "load_json", &[Value::str("data.json")], &[]),
        Value::Dict(_)
    ));
    r.host.files.insert("bad.json".into(), b"[1,]".to_vec());
    assert_eq!(
        r.call("load_json", &[Value::str("bad.json")], &[])
            .unwrap_err()
            .code,
        "R219"
    );
    assert_eq!(
        r.call("load_npy", &[Value::str("missing.npy")], &[])
            .unwrap_err()
            .code,
        "R218"
    );
    r.host.files.insert("bad.npy".into(), b"not npy".to_vec());
    assert_eq!(
        r.call("load_npy", &[Value::str("bad.npy")], &[])
            .unwrap_err()
            .code,
        "R218"
    );
}
#[test]
fn bounded_printing_and_method_metadata() {
    let v = tensor::wrap(K::arange_dtype(0., 1_000_000., 1., DType::I64).unwrap());
    let s = fmt::repr(&v);
    assert!(s.len() < 100);
    assert!(s.contains("..."));
    for op in builtins::tensors::OP_SIGNATURES {
        assert!(builtins::lookup("", op.name).is_some(), "{}", op.name);
        if op.method {
            assert!(builtins::lookup("tensor", op.name).is_some(), "{}", op.name);
        }
    }
}
#[test]
fn scalar_losses_full_reductions_and_probability_ops() {
    let mut r = Runtime::<MemoryHost>::default();
    let x = call(
        &mut r,
        "tensor",
        &[Value::list(vec![ints(&[1, 2]), ints(&[3, 4])])],
        &[("dtype".into(), Value::str("f64"))],
    );
    assert_eq!(
        call(&mut r, "sum", std::slice::from_ref(&x), &[]),
        Value::Float(10.0)
    );
    assert_eq!(
        r.method(&mut x.clone(), "mean", &[], &[]).unwrap(),
        Value::Float(2.5)
    );
    assert_eq!(
        call(&mut r, "max", std::slice::from_ref(&x), &[]),
        Value::Float(4.0)
    );
    assert_eq!(
        call(&mut r, "argmax", std::slice::from_ref(&x), &[]),
        Value::Int(3)
    );
    let y = call(&mut r, "tensor", &[ints(&[1, 0])], &[]);
    let ce = call(
        &mut r,
        "cross_entropy",
        &[],
        &[("logits".into(), x.clone()), ("labels".into(), y.clone())],
    );
    let Value::Float(ce) = ce else { panic!() };
    assert!((ce - (1.0 + (-1.0f64).exp()).ln() - 0.5).abs() < 1e-12);
    assert_eq!(
        call(&mut r, "mse", &[x.clone(), x.clone()], &[]),
        Value::Float(0.0)
    );
    let oh = call(&mut r, "one_hot", &[y, Value::Int(3)], &[]);
    assert_eq!(t(&oh).raw().shape(), [2, 3]);
    let sf = call(&mut r, "softmax", std::slice::from_ref(&x), &[]);
    let lf = call(&mut r, "log_softmax", &[x.clone()], &[]);
    let sf = t(&sf).raw().to_vec::<f64>().unwrap();
    let lf = t(&lf).raw().to_vec::<f64>().unwrap();
    assert!((sf[0] + sf[1] - 1.0).abs() < 1e-12);
    assert!(sf.iter().zip(lf).all(|(a, b)| (a.ln() - b).abs() < 1e-12));
    assert_eq!(
        t(&x).slice(&[Idx::At(0), Idx::At(1)]).unwrap(),
        Value::Float(2.0)
    );
    let mut c = x.clone();
    t(&c).raw();
    if let Value::Tensor(t) = &mut c {
        t.assign_slice(
            &[Idx::At(0), Idx::All],
            &Value::list(vec![Value::Float(8.), Value::Float(9.)]),
        )
        .unwrap();
    }
    assert_eq!(
        c.get_item(&Value::tuple(vec![Value::Int(0), Value::Int(1)]))
            .unwrap(),
        Value::Float(9.0)
    );
    assert_eq!(
        x.get_item(&Value::tuple(vec![Value::Int(0), Value::Int(1)]))
            .unwrap(),
        Value::Float(2.0)
    );
}
#[test]
fn integer_arange_is_exact_past_binary64_precision() {
    let mut r = Runtime::<MemoryHost>::default();
    let start = 9_007_199_254_740_993;
    let x = call(
        &mut r,
        "arange",
        &[Value::Int(start), Value::Int(start + 4)],
        &[],
    );
    assert_eq!(
        t(&x).raw().to_vec::<i64>().unwrap(),
        [start, start + 1, start + 2, start + 3]
    );
    let y = call(
        &mut r,
        "arange",
        &[Value::Int(start + 4), Value::Int(start), Value::Int(-1)],
        &[],
    );
    assert_eq!(
        t(&y).raw().to_vec::<i64>().unwrap(),
        [start + 4, start + 3, start + 2, start + 1]
    );
    assert_eq!(
        call(
            &mut r,
            "isinstance",
            &[x, builtins::function("tensor").unwrap()],
            &[]
        ),
        Value::Bool(true)
    );
}
