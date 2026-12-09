use ptl_rt::builtins::{CallResult, Runtime, host::MemoryHost, rng::Philox};
use ptl_rt::{Dict, Fault, List, Value};
fn value(r: &mut Runtime<MemoryHost>, name: &str, args: &[Value]) -> Value {
    match r.call(name, args, &[]).unwrap() {
        CallResult::Value(v) => v,
        _ => panic!(),
    }
}
#[test]
fn philox_known_vector_and_scheduling_independence() {
    let known = [0x6627e8d5, 0xe169c58d, 0xbc57ac4c, 0x9b00dbd8];
    for (i, word) in known.into_iter().enumerate() {
        assert_eq!(Philox::word_at(0, i as u128), word);
    }
    for seed in [0, 1, u64::MAX, 0x123456789abcdef] {
        let expected = (0..100_000)
            .map(|i| Philox::word_at(seed, i))
            .collect::<Vec<_>>();
        for threads in [1, 2, 3, 8] {
            let jobs = (0..threads)
                .rev()
                .map(|worker| {
                    std::thread::spawn(move || {
                        (worker..100_000)
                            .step_by(threads)
                            .map(|i| (i, Philox::word_at(seed, i as u128)))
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>();
            let mut actual = vec![0; 100_000];
            for job in jobs {
                for (i, word) in job.join().unwrap() {
                    actual[i] = word;
                }
            }
            assert_eq!(actual, expected);
        }
        let mut serial = Philox::new(seed);
        let start = serial.reserve(99_996).unwrap();
        assert_eq!(start, 0);
        for &v in &expected[99_996..] {
            assert_eq!(serial.next_word().unwrap(), v);
        }
        serial.seed(seed);
        assert_eq!(serial.next_word().unwrap(), expected[0]);
    }
}
#[test]
fn random_api_repeatability_and_boundaries() {
    let mut a = Runtime::new(MemoryHost::default(), 123);
    let mut b = Runtime::new(MemoryHost::default(), 123);
    for _ in 0..1000 {
        for (name, args) in [
            ("random.random", vec![]),
            (
                "random.randint",
                vec![Value::Int(i64::MIN), Value::Int(i64::MAX)],
            ),
            ("random.gauss", vec![]),
            (
                "random.uniform",
                vec![Value::Float(-3.0), Value::Float(7.0)],
            ),
            (
                "random.choice",
                vec![Value::tuple(vec![Value::Int(1), Value::Int(2)])],
            ),
            (
                "random.sample",
                vec![
                    Value::list((0..10).map(Value::Int).collect()),
                    Value::Int(3),
                ],
            ),
            ("potato", vec![]),
            ("potato_fact", vec![]),
        ] {
            assert_eq!(value(&mut a, name, &args), value(&mut b, name, &args));
        }
        let mut xs = Value::list((0..20).map(Value::Int).collect());
        let original = xs.clone();
        a.shuffle(&mut xs).unwrap();
        assert_eq!(original, Value::list((0..20).map(Value::Int).collect()));
        let mut ys = original;
        b.shuffle(&mut ys).unwrap();
        assert_eq!(xs, ys);
    }
    a.rng.gauss(0.0, 1.0).unwrap();
    a.rng.seed(9);
    let x = a.rng.gauss(0.0, 1.0).unwrap();
    a.rng.seed(9);
    assert_eq!(x, a.rng.gauss(0.0, 1.0).unwrap());
    let before = a.rng.position();
    assert_eq!(a.rng.reserve(u128::MAX).unwrap_err().code, "R202");
    assert_eq!(before, a.rng.position());
}
#[test]
fn io_effects_and_exit_are_embeddable() {
    let mut r = Runtime::new(MemoryHost::new("  preserved  \nsecond\n"), 0);
    assert_eq!(
        value(&mut r, "input", &[Value::str("prompt:")]),
        Value::str("  preserved  ")
    );
    assert_eq!(
        value(&mut r, "read_lines", &[]),
        Value::list(vec![Value::str("second")])
    );
    assert_eq!(r.call("input", &[], &[]).unwrap_err().code, "R210");
    assert_eq!(r.host.output, "prompt:");
    assert_eq!(value(&mut r, "read_all", &[]), Value::str(""));
    assert_eq!(
        r.call("exit", &[Value::Int(23)], &[]).unwrap(),
        CallResult::Exit(23)
    );
    assert_eq!(value(&mut r, "spud", &[]), Value::str("🥔"));
    value(&mut r, "draw potato", &[]);
    assert!(r.host.output.contains("(o o)"));
    value(&mut r, "clear", &[]);
    assert!(r.host.output.ends_with("\x1b[2J\x1b[H"));
    value(&mut r, "time.sleep", &[Value::Float(2.5)]);
    assert_eq!(value(&mut r, "time.time", &[]), Value::Float(2.5));
    assert_eq!(value(&mut r, "time.perf_counter", &[]), Value::Float(2.5));
    assert_eq!(
        r.call("fail", &[Value::str("on purpose")], &[])
            .unwrap_err(),
        Fault::new("R216", "on purpose")
    );
    let path = std::env::temp_dir().join(format!("ptl-r2-{}", std::process::id()));
    let path = Value::str(path.to_str().unwrap());
    value(&mut r, "write_file", &[path.clone(), Value::str("é\n🥔")]);
    assert_eq!(
        value(&mut r, "read_file", std::slice::from_ref(&path)),
        Value::str("é\n🥔")
    );
    if let Value::Str(p) = path {
        std::fs::remove_file(p.as_str()).unwrap();
        assert_eq!(
            r.call("read_file", &[Value::Str(p)], &[]).unwrap_err().code,
            "R218"
        );
    }
}
#[test]
fn yukon_faults_and_optional_conversions() {
    let mut r = Runtime::new(MemoryHost::default(), 0);
    for (name, args, code) in [
        ("abs", vec![Value::Int(i64::MIN)], "R202"),
        (
            "sum",
            vec![Value::list(vec![Value::Int(i64::MAX), Value::Int(1)])],
            "R202",
        ),
        (
            "sum",
            vec![Value::list(vec![Value::Float(1e308), Value::Float(1e308)])],
            "R202",
        ),
        ("math.exp", vec![Value::Float(1000.0)], "R202"),
        ("float", vec![Value::str("nan")], "R202"),
        ("int", vec![Value::str("9223372036854775808")], "R202"),
        ("divmod", vec![Value::Int(1), Value::Int(0)], "R201"),
        ("any", vec![Value::list(vec![Value::Int(1)])], "R207"),
        ("all", vec![Value::list(vec![Value::None])], "R207"),
        ("chr", vec![Value::Int(0xd800)], "R202"),
        ("random.choice", vec![Value::list(vec![])], "R212"),
        ("math.sqrt", vec![Value::Float(-1.0)], "R213"),
        ("json.loads", vec![Value::str("[1,]")], "R219"),
    ] {
        assert_eq!(r.call(name, &args, &[]).unwrap_err().code, code, "{name}");
    }
    for s in ["", "abc", "9223372036854775808", "1.5", "1__0"] {
        assert_eq!(value(&mut r, "parse_int", &[Value::str(s)]), Value::None);
    }
    for s in ["", "abc", "nan", "1e999", "1__0"] {
        assert_eq!(value(&mut r, "parse_float", &[Value::str(s)]), Value::None);
    }
    assert_eq!(
        value(&mut r, "parse_int", &[Value::str(" -１２٣ ")]),
        Value::Int(-123)
    );
    assert_eq!(
        value(&mut r, "parse_float", &[Value::str("inf")]),
        Value::Float(f64::INFINITY)
    );
    assert_eq!(
        value(&mut r, "parse_float", &[Value::str(" -１２.٥ ")]),
        Value::Float(-12.5)
    );
}
#[test]
fn arguments_are_checked_and_methods_keep_value_semantics() {
    let mut r = Runtime::new(MemoryHost::default(), 0);
    for (name, args, kw) in [
        ("len", vec![], vec![]),
        ("len", vec![Value::str("x"), Value::Int(1)], vec![]),
        (
            "sum",
            vec![Value::list(vec![]), Value::Int(2)],
            vec![("start".into(), Value::Int(3))],
        ),
        (
            "sorted",
            vec![Value::list(vec![])],
            vec![("nope".into(), Value::Int(0))],
        ),
        (
            "print",
            vec![],
            vec![
                ("sep".into(), Value::str("!")),
                ("sep".into(), Value::str("?")),
            ],
        ),
    ] {
        assert_eq!(r.call(name, &args, &kw).unwrap_err().code, "R206");
    }
    let mut xs = Value::List(List::from_vec(vec![Value::Int(1)]));
    let old = xs.clone();
    r.method(&mut xs, "append", &[Value::Int(2)], &[]).unwrap();
    assert_eq!(old, Value::list(vec![Value::Int(1)]));
    let mut d = Value::Dict(Dict::new());
    let old = d.clone();
    r.method(
        &mut d,
        "setdefault",
        &[Value::str("a"), Value::list(vec![])],
        &[],
    )
    .unwrap();
    assert_eq!(old, Value::Dict(Dict::new()));
    let mut d = Value::Dict(Dict::new());
    assert_eq!(
        r.method(&mut d, "pop", &[Value::str("missing"), Value::None], &[])
            .unwrap(),
        Value::None
    );
}

#[test]
fn registry_constants_defaults_and_mutating_function_dispatch() {
    use ptl_rt::builtins::{constant, function, lookup};
    assert_eq!(
        constant("math.pi"),
        Some(Value::Float(std::f64::consts::PI))
    );
    assert_eq!(constant("math.inf"), Some(Value::Float(f64::INFINITY)));
    assert_eq!(constant("inf"), constant("math.inf"));
    assert!(function("math.pi").is_none());
    assert!(function("int").is_some());
    let mut a = Runtime::<MemoryHost>::default();
    let mut b = Runtime::new(MemoryHost::default(), 0);
    assert_eq!(
        value(&mut a, "random.random", &[]),
        value(&mut b, "random.random", &[])
    );
    let mut xs = Value::list(vec![Value::Int(1), Value::Int(2)]);
    assert_eq!(
        a.call_mut("random.shuffle", &mut xs, &[], &[]).unwrap(),
        CallResult::Value(Value::None)
    );
    assert_eq!(
        a.call_mut("random.shuffle", &mut xs, &[Value::None], &[])
            .unwrap_err()
            .code,
        "R206"
    );
    assert_eq!(a.call("math.pi", &[], &[]).unwrap_err().code, "R206");
    for b in ptl_rt::builtins::BUILTINS {
        assert!(!b.overloads.is_empty());
        assert!(!b.doc.is_empty());
        assert_eq!(lookup(b.receiver, b.name).unwrap().signature, b.signature);
    }
}

#[test]
fn excessive_format_sizes_fault_without_panicking() {
    let mut r = Runtime::<MemoryHost>::default();
    assert_eq!(
        r.call(
            "json.dumps",
            &[Value::list(vec![Value::Int(1)])],
            &[("indent".into(), Value::Int(i64::MAX))]
        )
        .unwrap_err()
        .code,
        "R202"
    );
    let mut s = Value::str("x");
    assert_eq!(
        r.method(&mut s, "center", &[Value::Int(i64::MAX)], &[])
            .unwrap_err()
            .code,
        "R202"
    );
}

#[test]
fn nested_callbacks_share_runtime_effects_and_builtin_callbacks_work_directly() {
    use ptl_rt::builtins::{BuiltinContext, Caller, function};
    struct Nested;
    impl Caller for Nested {
        fn call_in(
            &mut self,
            ctx: &mut dyn BuiltinContext,
            _f: &Value,
            args: &[Value],
        ) -> ptl_rt::RtResult<Value> {
            ctx.call("print", args, &[])?;
            match ctx.call("random.random", &[], &[])? {
                CallResult::Value(v) => Ok(v),
                CallResult::Exit(_) => panic!(),
            }
        }
    }
    let mut r = Runtime::<MemoryHost>::default();
    let f = Value::Func(ptl_rt::Func::new(
        ptl_rt::FuncKind::User(0),
        "nested",
        vec![],
    ));
    let result = r
        .call_with(
            "map",
            &[f, Value::list(vec![Value::Int(1), Value::Int(2)])],
            &[],
            &mut Nested,
        )
        .unwrap();
    let mut expected = Runtime::<MemoryHost>::default();
    let a = value(&mut expected, "random.random", &[]);
    let b = value(&mut expected, "random.random", &[]);
    assert_eq!(result, CallResult::Value(Value::list(vec![a, b])));
    assert_eq!(r.host.output, "1\n2\n");
    assert_eq!(r.rng.position(), expected.rng.position());
    assert_eq!(
        value(
            &mut r,
            "map",
            &[
                function("len").unwrap(),
                Value::list(vec![Value::str("abc"), Value::str("é")])
            ]
        ),
        Value::list(vec![Value::Int(3), Value::Int(1)])
    );
}
