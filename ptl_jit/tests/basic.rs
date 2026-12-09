use ptl_jit::ir::build::*;
use ptl_jit::ir::*;
use ptl_jit::{refinterp, CallError, CallOptions, ErrorKind, Jit, JitError, RtCtx};

fn fib_module() -> Module {
    let mut m = Module::new();
    let fib = m.add(Function::new("fib", &[("n", Ty::I64)], Some(Ty::I64)));
    let f = m.func_mut(fib);
    let n = f.param(0);
    f.body = vec![
        if_(lt(var(n), int(2)), vec![ret(var(n))], vec![]),
        ret(add(call(fib, vec![sub(var(n), int(1))]), call(fib, vec![sub(var(n), int(2))])).at(4)),
    ];
    m
}

fn runtime_err(r: Result<impl std::fmt::Debug, CallError>) -> ptl_jit::RuntimeError {
    match r {
        Err(CallError::Runtime(e)) => e,
        other => panic!("expected runtime error, got {other:?}"),
    }
}

#[test]
fn fib_recursion() {
    let m = fib_module();
    let code = Jit::new().compile(&m).unwrap();
    assert_eq!(code.call_i64("fib", &[0]).unwrap(), 0);
    assert_eq!(code.call_i64("fib", &[1]).unwrap(), 1);
    assert_eq!(code.call_i64("fib", &[20]).unwrap(), 6765);
    assert_eq!(code.call_i64("fib", &[30]).unwrap(), 832040);
    assert_eq!(refinterp::run(&m, "fib", &[Value::I64(20)]).0.unwrap(), Value::I64(6765));
}

#[test]
fn while_and_for_loops() {
    let mut m = Module::new();
    // sum_to(n): s = 0; for i in 0..n: s += i; return s
    let mut f = Function::new("sum_to", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let s = f.local("s", Ty::I64);
    let i = f.local("i", Ty::I64);
    f.body = vec![set(s, int(0)), for_range(i, int(0), var(n), vec![set(s, add(var(s), var(i)))]), ret(var(s))];
    m.add(f);
    // countdown(n): c = 0; while n > 0: n -= 1; if n % 2 == 0: continue; c += 1; if c == 10: break
    let mut g = Function::new("odd_count", &[("n", Ty::I64)], Some(Ty::I64));
    let n = g.param(0);
    let c = g.local("c", Ty::I64);
    g.body = vec![
        while_(
            gt(var(n), int(0)),
            vec![
                set(n, sub(var(n), int(1))),
                if_(eq(rem(var(n), int(2)), int(0)), vec![cont()], vec![]),
                set(c, add(var(c), int(1))),
                if_(eq(var(c), int(10)), vec![brk()], vec![]),
            ],
        ),
        ret(var(c)),
    ];
    m.add(g);
    // stepped(): sum of range(10, -10, -3) plus last loop var
    let mut h = Function::new("stepped", &[], Some(Ty::I64));
    let s = h.local("s", Ty::I64);
    let i = h.local("i", Ty::I64);
    h.body = vec![
        for_range_step(i, int(10), int(-10), int(-3), vec![set(s, add(var(s), var(i))), set(i, int(1000))]),
        ret(add(mul(var(s), int(10000)), var(i))),
    ];
    m.add(h);
    // near_max(): for i in MAX-3..MAX step 2 -> must not overflow the counter
    let mut k = Function::new("near_max", &[], Some(Ty::I64));
    let c = k.local("c", Ty::I64);
    let i = k.local("i", Ty::I64);
    k.body = vec![
        for_range_step(i, int(i64::MAX - 3), int(i64::MAX), int(2), vec![set(c, add(var(c), int(1)))]),
        ret(var(c)),
    ];
    m.add(k);

    let code = Jit::new().compile(&m).unwrap();
    assert_eq!(code.call_i64("sum_to", &[100]).unwrap(), 4950);
    assert_eq!(code.call_i64("sum_to", &[-5]).unwrap(), 0);
    assert_eq!(code.call_i64("odd_count", &[7]).unwrap(), 3);
    assert_eq!(code.call_i64("odd_count", &[1000]).unwrap(), 10);
    // range(10,-10,-3) = 10,7,4,1,-2,-5,-8 -> sum 7; the body sets i = 1000 last.
    assert_eq!(code.call_i64("stepped", &[]).unwrap(), 7 * 10000 + 1000);
    assert_eq!(code.call_i64("near_max", &[]).unwrap(), 2);
    for (name, args) in [("sum_to", vec![Value::I64(100)]), ("stepped", vec![]), ("near_max", vec![])] {
        assert_eq!(refinterp::run(&m, name, &args).0.unwrap(), code.call(name, &args).unwrap());
    }
}

#[test]
fn nested_calls_and_bools() {
    let mut m = Module::new();
    let mut sq = Function::new("sq", &[("x", Ty::I64)], Some(Ty::I64));
    let x = sq.param(0);
    sq.body = vec![ret(mul(var(x), var(x)))];
    let sq = m.add(sq);
    let mut hyp = Function::new("hyp2", &[("a", Ty::I64), ("b", Ty::I64)], Some(Ty::I64));
    let (a, b) = (hyp.param(0), hyp.param(1));
    hyp.body = vec![ret(add(call(sq, vec![var(a)]), call(sq, vec![var(b)])))];
    let hyp = m.add(hyp);
    let mut is_pyth = Function::new("is_pyth", &[("a", Ty::I64), ("b", Ty::I64), ("c", Ty::I64)], Some(Ty::Bool));
    let (a, b, c) = (is_pyth.param(0), is_pyth.param(1), is_pyth.param(2));
    is_pyth.body = vec![ret(bin(
        BinOp::And,
        gt(var(c), int(0)),
        eq(call(hyp, vec![var(a), var(b)]), call(sq, vec![var(c)])),
    ))];
    m.add(is_pyth);
    let code = Jit::new().compile(&m).unwrap();
    assert_eq!(code.call("is_pyth", &[Value::I64(3), Value::I64(4), Value::I64(5)]).unwrap(), Value::Bool(true));
    assert_eq!(code.call("is_pyth", &[Value::I64(3), Value::I64(4), Value::I64(6)]).unwrap(), Value::Bool(false));
    assert_eq!(code.call_i64("hyp2", &[5, 12]).unwrap(), 169);
}

#[test]
fn overflow_reports_line_and_function() {
    let mut m = Module::new();
    let mut f = Function::new("grow", &[("x", Ty::I64)], Some(Ty::I64));
    let x = f.param(0);
    f.body = vec![
        while_(boolean(true), vec![set(x, mul(var(x), int(3)).at(17)).at(17)]).at(16),
        ret(var(x)),
    ];
    let grow = m.add(f);
    let mut g = Function::new("outer", &[], Some(Ty::I64));
    g.body = vec![ret(add(call(grow, vec![int(1)]).at(30), int(1)).at(30))];
    m.add(g);
    let code = Jit::new().compile(&m).unwrap();
    let e = runtime_err(code.call_i64("outer", &[]));
    assert_eq!(e.kind, ErrorKind::IntOverflow);
    assert_eq!(e.line, 17);
    assert_eq!(e.func, "grow");
    let (r, _) = refinterp::run(&m, "outer", &[]);
    assert_eq!(r.unwrap_err(), e);

    // add/sub/neg/abs/div edge cases
    let mut m = Module::new();
    let cases: Vec<(&str, Expr)> = vec![
        ("add", add(int(i64::MAX), int(1))),
        ("sub", sub(int(i64::MIN), int(1))),
        ("neg", un(UnOp::Neg, int(i64::MIN))),
        ("abs", un(UnOp::Abs, int(i64::MIN))),
        ("div", floordiv(int(i64::MIN), int(-1))),
        ("f2i", un(UnOp::FloatToInt, float(1e19))),
    ];
    for (name, e) in cases {
        let mut f = Function::new(name, &[], Some(Ty::I64));
        f.body = vec![ret(e.at(5))];
        m.add(f);
    }
    let code = Jit::new().compile(&m).unwrap();
    for name in ["add", "sub", "neg", "abs", "div", "f2i"] {
        let e = runtime_err(code.call_i64(name, &[]));
        assert_eq!((e.kind, e.line), (ErrorKind::IntOverflow, 5), "{name}");
    }
}

#[test]
fn division_semantics() {
    let mut m = Module::new();
    let mut f = Function::new("idiv", &[("a", Ty::I64), ("b", Ty::I64)], Some(Ty::I64));
    let (a, b) = (f.param(0), f.param(1));
    f.body = vec![ret(floordiv(var(a), var(b)).at(2))];
    m.add(f);
    let mut f = Function::new("tdiv", &[("a", Ty::I64), ("b", Ty::I64)], Some(Ty::F64));
    let (a, b) = (f.param(0), f.param(1));
    f.body = vec![ret(div(var(a), var(b)).at(6))];
    m.add(f);
    let mut f = Function::new("imod", &[("a", Ty::I64), ("b", Ty::I64)], Some(Ty::I64));
    let (a, b) = (f.param(0), f.param(1));
    f.body = vec![ret(rem(var(a), var(b)).at(3))];
    m.add(f);
    let mut f = Function::new("fdiv", &[("a", Ty::F64), ("b", Ty::F64)], Some(Ty::F64));
    let (a, b) = (f.param(0), f.param(1));
    f.body = vec![ret(div(var(a), var(b)).at(4))];
    m.add(f);
    let mut f = Function::new("fmod", &[("a", Ty::F64), ("b", Ty::F64)], Some(Ty::F64));
    let (a, b) = (f.param(0), f.param(1));
    f.body = vec![ret(rem(var(a), var(b)).at(5))];
    m.add(f);
    let code = Jit::new().compile(&m).unwrap();
    // Python: floor division, floor modulo (sign of the divisor), true division.
    assert_eq!(code.call_i64("idiv", &[-7, 2]).unwrap(), -4);
    assert_eq!(code.call_i64("idiv", &[7, -2]).unwrap(), -4);
    assert_eq!(code.call_i64("imod", &[-7, 2]).unwrap(), 1);
    assert_eq!(code.call_i64("imod", &[7, -3]).unwrap(), -2);
    assert_eq!(code.call_i64("imod", &[i64::MIN, -1]).unwrap(), 0);
    assert_eq!(code.call("tdiv", &[Value::I64(7), Value::I64(2)]).unwrap(), Value::F64(3.5));
    assert_eq!(code.call("tdiv", &[Value::I64(i64::MAX), Value::I64(3)]).unwrap(), Value::F64(3074457345618258602.0));
    assert_eq!(runtime_err(code.call("tdiv", &[Value::I64(1), Value::I64(0)])).kind, ErrorKind::DivByZero);
    assert_eq!(runtime_err(code.call_i64("idiv", &[1, 0])).kind, ErrorKind::DivByZero);
    assert_eq!(runtime_err(code.call_i64("imod", &[1, 0])).kind, ErrorKind::ModByZero);
    assert_eq!(code.call_f64("fdiv", &[1.0, 4.0]).unwrap(), 0.25);
    assert_eq!(code.call_f64("fmod", &[7.5, 2.0]).unwrap(), 1.5);
    let e = runtime_err(code.call_f64("fdiv", &[1.0, 0.0]));
    assert_eq!((e.kind, e.line), (ErrorKind::DivByZero, 4));
    assert_eq!(runtime_err(code.call_f64("fdiv", &[1e300, 1e-300])).kind, ErrorKind::FloatRange);
    assert_eq!(runtime_err(code.call_f64("fmod", &[1.0, -0.0])).kind, ErrorKind::ModByZero);
    assert_eq!(code.call_f64("fmod", &[-7.5, 2.0]).unwrap(), 0.5);
    // inf is a value: it propagates, but finite operands may not overflow.
    assert_eq!(code.call_f64("fdiv", &[f64::INFINITY, 2.0]).unwrap(), f64::INFINITY);
    assert_eq!(code.call_f64("fdiv", &[1.0, f64::INFINITY]).unwrap(), 0.0);
    assert_eq!(code.call_f64("fmod", &[-5.0, f64::INFINITY]).unwrap(), f64::INFINITY);
    assert_eq!(runtime_err(code.call_f64("fdiv", &[f64::INFINITY, f64::INFINITY])).kind, ErrorKind::FloatRange);
}

#[test]
fn float_math() {
    let mut m = Module::new();
    // Leibniz pi with n terms.
    let mut f = Function::new("pi", &[("n", Ty::I64)], Some(Ty::F64));
    let n = f.param(0);
    let s = f.local("s", Ty::F64);
    let sign = f.local("sign", Ty::F64);
    let i = f.local("i", Ty::I64);
    f.body = vec![
        set(sign, float(1.0)),
        for_range(
            i,
            int(0),
            var(n),
            vec![
                set(s, add(var(s), div(var(sign), add(mul(float(2.0), to_float(var(i))), float(1.0))))),
                set(sign, un(UnOp::Neg, var(sign))),
            ],
        ),
        ret(mul(float(4.0), var(s))),
    ];
    m.add(f);
    let mut g = Function::new("mix", &[("x", Ty::F64)], Some(Ty::F64));
    let x = g.param(0);
    g.body = vec![ret(add(
        add(un(UnOp::Sqrt, un(UnOp::Abs, var(x))), un(UnOp::Floor, var(x))),
        add(
            add(un(UnOp::Sin, var(x)), un(UnOp::Exp, un(UnOp::Cos, var(x)))),
            add(bin(BinOp::Pow, un(UnOp::Abs, var(x)), float(0.5)), bin(BinOp::Max, var(x), un(UnOp::Ceil, var(x)))),
        ),
    ))];
    m.add(g);
    let mut h = Function::new("bad_ln", &[("x", Ty::F64)], Some(Ty::F64));
    let x = h.param(0);
    h.body = vec![ret(un(UnOp::Ln, var(x)).at(9))];
    m.add(h);
    let code = Jit::new().compile(&m).unwrap();
    let pi = match code.call("pi", &[Value::I64(1_000_000)]).unwrap() { Value::F64(v) => v, v => panic!("{v:?}") };
    assert!((pi - std::f64::consts::PI).abs() < 1e-5, "{pi}");
    for x in [-2.5, -0.0, 0.3, 7.0, 123.456] {
        let want = refinterp::run(&m, "mix", &[Value::F64(x)]).0.unwrap();
        let got = code.call("mix", &[Value::F64(x)]).unwrap();
        assert!(want.same(&got), "{x}: {want:?} vs {got:?}");
    }
    assert!((code.call_f64("bad_ln", &[std::f64::consts::E]).unwrap() - 1.0).abs() < 1e-15);
    let e = runtime_err(code.call_f64("bad_ln", &[0.0]));
    assert_eq!((e.kind, e.line), (ErrorKind::FloatRange, 9));
    assert_eq!(runtime_err(code.call_f64("bad_ln", &[-1.0])).kind, ErrorKind::FloatRange);
}

#[test]
fn print_capture_and_order() {
    let mut m = Module::new();
    let pi = m.import_host("print_i64", &[Ty::I64], None);
    let pf = m.import_host("print_f64", &[Ty::F64], None);
    let pb = m.import_host("print_bool", &[Ty::Bool], None);
    let mut f = Function::new("main", &[], None);
    let i = f.local("i", Ty::I64);
    f.body = vec![
        for_range(i, int(0), int(3), vec![expr(host(pi, vec![var(i)]))]),
        expr(host(pf, vec![float(0.5)])),
        expr(host(pb, vec![lt(int(1), int(2))])),
        expr(host(pi, vec![floordiv(int(1), var(i)).at(8)])), // i == 2 -> 0
        expr(host(pi, vec![floordiv(int(1), sub(var(i), int(2))).at(9)])),
        expr(host(pi, vec![int(99)])),
    ];
    m.add(f);
    let code = Jit::new().compile(&m).unwrap();
    let mut opts = CallOptions::capture();
    let e = runtime_err(code.call_with("main", &[], &mut opts));
    assert_eq!((e.kind, e.line), (ErrorKind::DivByZero, 9));
    assert_eq!(opts.output, vec!["0", "1", "2", "0.5", "True", "0"]);
    let (r, out) = refinterp::run(&m, "main", &[]);
    assert_eq!(r.unwrap_err(), e);
    assert_eq!(out, opts.output);
}

extern "C" fn host_checked_sqrt(ctx: *mut RtCtx, x: i64) -> i64 {
    let ctx = unsafe { &mut *ctx };
    if x < 0 {
        ctx.raise(format!("isqrt of negative {x}"));
        return 0;
    }
    (x as f64).sqrt() as i64
}

extern "C" fn host_counter(ctx: *mut RtCtx) -> i64 {
    let ctx = unsafe { &mut *ctx };
    let c = unsafe { &mut *(ctx.user as *mut i64) };
    *c += 1;
    *c
}

#[test]
fn host_functions_and_errors() {
    let mut jit = Jit::new();
    unsafe {
        jit.register_host("isqrt", &[Ty::I64], Some(Ty::I64), host_checked_sqrt as *const u8);
        jit.register_host("tick", &[], Some(Ty::I64), host_counter as *const u8);
    }
    let mut m = Module::new();
    let isqrt = m.import_host("isqrt", &[Ty::I64], Some(Ty::I64));
    let tick = m.import_host("tick", &[], Some(Ty::I64));
    let mut f = Function::new("f", &[("x", Ty::I64)], Some(Ty::I64));
    let x = f.param(0);
    f.body = vec![ret(add(host(isqrt, vec![var(x)]).at(12), host(tick, vec![])))];
    m.add(f);
    let code = jit.compile(&m).unwrap();
    let mut counter = 0i64;
    let mut opts = CallOptions { user: &mut counter as *mut i64 as *mut _, ..Default::default() };
    assert_eq!(code.call_with("f", &[Value::I64(81)], &mut opts).unwrap(), Value::I64(10));
    assert_eq!(code.call_with("f", &[Value::I64(16)], &mut opts).unwrap(), Value::I64(6));
    let e = runtime_err(code.call_with("f", &[Value::I64(-4)], &mut opts));
    assert_eq!((e.kind, e.line, e.func.as_str(), e.message.as_str()), (ErrorKind::Host, 12, "f", "isqrt of negative -4"));
    assert_eq!(counter, 2, "tick must not run after isqrt failed");

    // Missing or mismatched host registrations are compile errors.
    let mut m2 = Module::new();
    let h = m2.import_host("nope", &[], None);
    let mut g = Function::new("g", &[], None);
    g.body = vec![expr(host(h, vec![]))];
    m2.add(g);
    assert!(matches!(jit.compile(&m2), Err(JitError::UnknownHost(_))));
    let mut m3 = Module::new();
    let h = m3.import_host("isqrt", &[Ty::F64], Some(Ty::I64));
    let mut g = Function::new("g", &[], Some(Ty::I64));
    g.body = vec![ret(host(h, vec![float(1.0)]))];
    m3.add(g);
    assert!(matches!(jit.compile(&m3), Err(JitError::HostSignature { .. })));
}

#[test]
fn deep_recursion_is_an_error_not_a_crash() {
    let mut m = Module::new();
    let d = m.add(Function::new("down", &[("n", Ty::I64)], Some(Ty::I64)));
    let f = m.func_mut(d);
    f.line = 40;
    let n = f.param(0);
    f.body = vec![
        if_(eq(var(n), int(0)), vec![ret(int(0))], vec![]),
        ret(add(call(d, vec![sub(var(n), int(1))]), int(1))),
    ];
    let code = Jit::new().compile(&m).unwrap();
    assert_eq!(code.call_i64("down", &[10_000]).unwrap(), 10_000);
    let e = runtime_err(code.call_i64("down", &[100_000_000]));
    assert_eq!((e.kind, e.line, e.func.as_str()), (ErrorKind::StackOverflow, 40, "down"));
    // The module is still usable afterwards.
    assert_eq!(code.call_i64("down", &[5]).unwrap(), 5);
}

#[test]
fn verifier_rejects_bad_ir() {
    let jit = Jit::new();
    let mut m = Module::new();
    let mut f = Function::new("f", &[("x", Ty::I64)], Some(Ty::I64));
    let x = f.param(0);
    f.body = vec![ret(add(var(x), float(1.0)).at(7))];
    m.add(f);
    match jit.compile(&m) {
        Err(JitError::Verify { line, .. }) => assert_eq!(line, 7),
        other => panic!("{:?}", other.err()),
    }
    let mut m = Module::new();
    let mut f = Function::new("f", &[("x", Ty::I64)], Some(Ty::I64));
    let x = f.param(0);
    f.body = vec![if_(lt(var(x), int(0)), vec![ret(int(1))], vec![])];
    m.add(f);
    assert!(matches!(jit.compile(&m), Err(JitError::Verify { .. })), "missing return");
    let mut m = Module::new();
    let mut f = Function::new("f", &[], None);
    f.body = vec![brk()];
    m.add(f);
    assert!(matches!(jit.compile(&m), Err(JitError::Verify { .. })), "break outside loop");
}

#[test]
fn call_api_checks_arguments() {
    let code = Jit::new().compile(&fib_module()).unwrap();
    assert!(matches!(code.call_i64("nope", &[]), Err(CallError::NoSuchFunction(_))));
    assert!(matches!(code.call_i64("fib", &[]), Err(CallError::BadArguments(_))));
    assert!(matches!(code.call("fib", &[Value::F64(1.0)]), Err(CallError::BadArguments(_))));
    assert!(code.compile_time().as_nanos() > 0);
    assert!(code.code_size() > 0);
}

#[test]
fn exact_call_depth_limit_matches_reference() {
    // The reference interpreter recurses natively: give it room.
    std::thread::Builder::new().stack_size(256 << 20).spawn(depth_limit_body).unwrap().join().unwrap();
}

fn depth_limit_body() {
    let mut m = Module::new();
    let d = m.add(Function::new("down", &[("n", Ty::I64)], Some(Ty::I64)));
    let f = m.func_mut(d);
    f.line = 50;
    let n = f.param(0);
    f.body = vec![
        if_(eq(var(n), int(0)), vec![ret(int(0))], vec![]),
        ret(add(call(d, vec![sub(var(n), int(1))]), int(1))),
    ];
    let mut jit = Jit::new();
    jit.max_call_depth = Some(refinterp::MAX_DEPTH as u32);
    let code = jit.compile(&m).unwrap();
    let max = refinterp::MAX_DEPTH as i64;
    // down(n) needs n + 1 frames.
    for n in [0, 10, max - 1, max, max + 5] {
        let want = refinterp::run(&m, "down", &[Value::I64(n)]).0;
        let got = code.call("down", &[Value::I64(n)]).map_err(|e| e.runtime().cloned().unwrap());
        assert_eq!(want, got, "n = {n}");
    }
    assert!(code.call_i64("down", &[max - 1]).is_ok());
    assert_eq!(runtime_err(code.call_i64("down", &[max])).kind, ErrorKind::StackOverflow);
    // Depth is restored after returns: repeated calls keep working.
    for _ in 0..3 {
        assert_eq!(code.call_i64("down", &[max - 1]).unwrap(), max - 1);
    }
}
