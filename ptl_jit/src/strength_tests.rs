//! Loop-carried remainders (induction-variable strength reduction) and the register fuel
//! counter, against the reference interpreter.

use crate::ir::{build::*, Function, Module, Ty, Value};
use crate::{CallOptions, Jit, OptLevel, RtCtx};

fn jits() -> Vec<Jit> {
    vec![Jit::new(), Jit::new().with_opt_level(OptLevel::None)]
}

/// The JIT gives the reference interpreter's value, or the same error kind and line.
fn same(m: &Module, code: &crate::CompiledModule, name: &str, args: &[i64]) {
    let vals: Vec<Value> = args.iter().map(|v| Value::I64(*v)).collect();
    let want = crate::refinterp::run(m, name, &vals).0;
    let got = code.call(name, &vals);
    match (want, got) {
        (Ok(Value::I64(w)), Ok(Value::I64(g))) => assert_eq!(g, w, "{name}{args:?}"),
        (Err(w), Err(g)) => {
            let g = g.runtime().expect("a runtime error").clone();
            assert_eq!((g.kind, g.line), (w.kind, w.line), "{name}{args:?}");
        }
        (w, g) => panic!("{name}{args:?}: reference {w:?}, jit {g:?}"),
    }
}

/// `sum((i * k) % c for i in range(n))` and `sum(i % c ...)` for many `k` and `c`.
#[test]
fn counted_loop_remainders_match_the_reference() {
    let ks: &[i64] = &[0, 1, 2, 3, 7, 16, 17, 31, 100, 1023, 1 << 20, 1 << 40];
    let cs: &[i64] = &[1, 2, 3, 7, 8, 16, 17, 1000, 1024, 1000003, (1 << 31) - 1, 1 << 31, (1 << 31) + 1, 1 << 40];
    let mut m = Module::new();
    let mut names = Vec::new();
    for &k in ks {
        for &c in cs {
            for (tag, prod) in [("ik", 0), ("ki", 1)] {
                let name = format!("{tag}_{k}_{c}");
                let mut f = Function::new(&name, &[("n", Ty::I64)], Some(Ty::I64));
                let n = f.param(0);
                let t = f.local("t", Ty::I64);
                let i = f.local("i", Ty::I64);
                let p = if prod == 0 { mul(var(i), int(k)) } else { mul(int(k), var(i)) };
                let p = if k == 1 { var(i) } else { p };
                f.body = vec![
                    set(t, int(0)).at(2),
                    for_range(i, int(0), var(n), vec![set(t, add(var(t), rem(p.at(4), int(c)).at(4)).at(4)).at(4)]).at(3),
                    ret(var(t)).at(5),
                ];
                m.add(f);
                names.push(name);
            }
        }
    }
    for jit in jits() {
        let code = jit.compile(&m).unwrap();
        for name in &names {
            for n in [0, 1, 2, 3, 6, 7, 8, 17, 18, 1000, 20_000] {
                same(&m, &code, name, &[n]);
            }
            // Negative and huge bounds: no iteration, or `i * k` overflow (IntOverflow, line 4).
            same(&m, &code, name, &[-5]);
        }
        // `i * (1 << 40)` overflows at i = 2^23: the error, not a remainder.
        same(&m, &code, "ik_1099511627776_7", &[1 << 24]);
        same(&m, &code, "ki_1099511627776_1000003", &[(1 << 23) + 1]);
    }
}

/// Nested loops (the outer remainder is read in the inner body), `break` and `continue`,
/// a remainder used twice, and the bench kernels (`kernel.py`, `concurrent.py`).
#[test]
fn remainders_in_nested_loops_with_break_and_continue() {
    let mut m = Module::new();
    // nested(n, p): for i in range(n): for j in range(p): t += (i*3) % 11 + (j*5) % 13 + i % 7
    let mut f = Function::new("nested", &[("n", Ty::I64), ("p", Ty::I64)], Some(Ty::I64));
    let (n, p) = (f.param(0), f.param(1));
    let (t, i, j) = (f.local("t", Ty::I64), f.local("i", Ty::I64), f.local("j", Ty::I64));
    f.body = vec![
        set(t, int(0)).at(2),
        for_range(i, int(0), var(n), vec![
            set(t, add(var(t), rem(mul(var(i), int(3)), int(11)))).at(4),
            for_range(j, int(0), var(p), vec![
                set(t, add(add(add(var(t), rem(mul(var(i), int(3)), int(11))), rem(mul(var(j), int(5)), int(13))), rem(var(i), int(7)))).at(6),
            ]).at(5),
        ]).at(3),
        ret(var(t)).at(7),
    ];
    m.add(f);
    // flow(n): skip i % 5 == 3, stop once (i * 9) % 23 == 22 after i > 40.
    let mut g = Function::new("flow", &[("n", Ty::I64)], Some(Ty::I64));
    let n = g.param(0);
    let (t, i) = (g.local("t", Ty::I64), g.local("i", Ty::I64));
    g.body = vec![
        set(t, int(0)).at(2),
        for_range(i, int(0), var(n), vec![
            if_(eq(rem(var(i), int(5)), int(3)), vec![cont().at(4)], vec![]).at(4),
            if_(and(gt(var(i), int(40)), eq(rem(mul(var(i), int(9)), int(23)), int(22))), vec![brk().at(5)], vec![]).at(5),
            set(t, add(mul(var(t), int(3)), rem(mul(var(i), int(9)), int(23)))).at(6),
            set(t, rem(var(t), int(1000003))).at(7),
        ]).at(3),
        ret(add(mul(var(t), int(1000)), var(i))).at(8),
    ];
    m.add(g);
    // kernel(n): t = (t + i*i + (i % 7) * 3) % 1000003
    let mut h = Function::new("kernel", &[("n", Ty::I64)], Some(Ty::I64));
    let n = h.param(0);
    let (t, i) = (h.local("t", Ty::I64), h.local("i", Ty::I64));
    h.body = vec![
        set(t, int(0)).at(2),
        for_range(i, int(0), var(n), vec![
            set(t, rem(add(add(var(t), mul(var(i), var(i))), mul(rem(var(i), int(7)), int(3))), int(1000003))).at(4),
        ]).at(3),
        ret(var(t)).at(5),
    ];
    m.add(h);
    // score(n): t += (i * 31) % 17
    let mut s = Function::new("score", &[("n", Ty::I64)], Some(Ty::I64));
    let n = s.param(0);
    let (t, i) = (s.local("t", Ty::I64), s.local("i", Ty::I64));
    s.body = vec![
        set(t, int(0)).at(2),
        for_range(i, int(0), var(n), vec![set(t, add(var(t), rem(mul(var(i), int(31)), int(17)))).at(4)]).at(3),
        ret(var(t)).at(5),
    ];
    m.add(s);
    // A loop variable written in the body, and a start other than 0: the general path.
    let mut w = Function::new("written", &[("n", Ty::I64)], Some(Ty::I64));
    let n = w.param(0);
    let (t, i, k) = (w.local("t", Ty::I64), w.local("i", Ty::I64), w.local("k", Ty::I64));
    w.body = vec![
        set(t, int(0)).at(2),
        for_range(i, int(3), var(n), vec![set(t, add(var(t), rem(mul(var(i), int(5)), int(9)))).at(4)]).at(3),
        for_range(k, int(0), var(n), vec![set(k, add(var(k), int(1))).at(6), set(t, add(var(t), rem(var(k), int(9)))).at(6)]).at(5),
        ret(var(t)).at(7),
    ];
    m.add(w);
    for jit in jits() {
        let code = jit.compile(&m).unwrap();
        for n in [0, 1, 2, 5, 13, 40, 41, 100, 777] {
            for p in [0, 1, 2, 12, 13, 50] {
                same(&m, &code, "nested", &[n, p]);
            }
            same(&m, &code, "flow", &[n]);
            same(&m, &code, "kernel", &[n]);
            same(&m, &code, "score", &[n]);
            same(&m, &code, "written", &[n]);
        }
        assert_eq!(code.call_i64("kernel", &[1_000_000]).unwrap(), 999953);
        same(&m, &code, "score", &[20_000]);
        same(&m, &code, "kernel", &[200_000]);
    }
}

/// Refill callback for the fuel tests: `user` points at a [`Meter`].
struct Meter {
    batch: i64,
    limit: i64,
    granted: i64,
    refills: u64,
}

unsafe extern "C" fn refill(ctx: *mut RtCtx) -> i64 {
    let m = unsafe { &mut *((*ctx).user as *mut Meter) };
    m.refills += 1;
    let g = m.batch.min(m.limit - m.granted);
    if g <= 0 {
        return 0;
    }
    m.granted += g;
    g
}

/// Fuel used by one call: granted minus refunded (what a sandbox receipt reports).
fn metered(code: &crate::CompiledModule, name: &str, args: &[i64], batch: i64, limit: i64) -> (Result<Value, crate::CallError>, i64) {
    let mut meter = Meter { batch, limit, granted: 0, refills: 0 };
    let mut opts = CallOptions { user: &mut meter as *mut Meter as *mut std::ffi::c_void, fuel: Some(refill), ..CallOptions::default() };
    let vals: Vec<Value> = args.iter().map(|v| Value::I64(*v)).collect();
    let r = code.call_with(name, &vals, &mut opts);
    (r, meter.granted - opts.fuel_left)
}

/// With the fuel counter in a register, every entry and back-edge still costs exactly one
/// unit, across calls, for every refill batch size; an exhausted budget stops the program
/// (infinite loops and unbounded recursion included) with every granted unit spent.
#[test]
fn register_fuel_is_exact_across_calls_and_refills() {
    let mut m = Module::new();
    // inner(p): for j in range(p): t += j % 3
    let mut g = Function::new("inner", &[("p", Ty::I64)], Some(Ty::I64));
    let p = g.param(0);
    let (t, j) = (g.local("t", Ty::I64), g.local("j", Ty::I64));
    g.body = vec![set(t, int(0)).at(2), for_range(j, int(0), var(p), vec![set(t, add(var(t), rem(var(j), int(3)))).at(4)]).at(3), ret(var(t)).at(5)];
    let inner = m.add(g);
    // outer(n, p): for i in range(n): t += inner(p) + (i * 5) % 7
    let mut f = Function::new("outer", &[("n", Ty::I64), ("p", Ty::I64)], Some(Ty::I64));
    let (n, p) = (f.param(0), f.param(1));
    let (t, i) = (f.local("t", Ty::I64), f.local("i", Ty::I64));
    f.body = vec![
        set(t, int(0)).at(2),
        for_range(i, int(0), var(n), vec![set(t, add(add(var(t), call(inner, vec![var(p)])), rem(mul(var(i), int(5)), int(7)))).at(4)]).at(3),
        ret(var(t)).at(5),
    ];
    m.add(f);
    // spin(): while true: x = (x + 1) % 5
    let mut s = Function::new("spin", &[], Some(Ty::I64));
    let x = s.local("x", Ty::I64);
    s.body = vec![set(x, int(0)).at(2), while_(boolean(true), vec![set(x, rem(add(var(x), int(1)), int(5))).at(4)]).at(3), ret(var(x)).at(5)];
    m.add(s);
    // deep(n): deep(n + 1) forever (the depth limit is off: fuel must stop it before the
    // stack guard, so its limit stays well below the test thread's stack depth).
    let deep = m.add(Function::new("deep", &[("n", Ty::I64)], Some(Ty::I64)));
    let d = m.func_mut(deep);
    let dn = d.param(0);
    d.body = vec![ret(call(deep, vec![add(var(dn), int(1))])).at(2)];
    for jit in jits() {
        let mut jit = jit;
        jit.fuel_checks = true;
        let code = jit.compile(&m).unwrap();
        for (n, pp) in [(0i64, 0i64), (1, 0), (0, 5), (3, 4), (10, 10), (50, 3), (200, 37)] {
            // One unit per entry and per back-edge: outer 1 + n, each inner call 1 + p.
            let want = 1 + n + n * (1 + pp);
            let value = crate::refinterp::run(&m, "outer", &[Value::I64(n), Value::I64(pp)]).0.unwrap();
            for batch in [1, 2, 3, 7, 64, 1024] {
                let (r, used) = metered(&code, "outer", &[n, pp], batch, i64::MAX);
                assert_eq!(r.unwrap(), value, "outer({n}, {pp}) batch {batch}");
                assert_eq!(used, want, "outer({n}, {pp}) batch {batch}");
                // One unit short: the program stops, having spent all it was granted.
                if want > 1 {
                    let (r, used) = metered(&code, "outer", &[n, pp], batch, want - 1);
                    assert!(r.is_err(), "outer({n}, {pp}) batch {batch} limit {}", want - 1);
                    assert_eq!(used, want - 1);
                }
            }
        }
        for batch in [1, 5, 1024] {
            for limit in [1, 2, 1000, 50_000] {
                let (r, used) = metered(&code, "spin", &[], batch, limit);
                assert!(r.is_err(), "spin batch {batch} limit {limit}");
                assert_eq!(used, limit, "spin batch {batch} limit {limit}");
                let (r, used) = metered(&code, "deep", &[0], batch, limit.min(1000));
                assert!(r.is_err(), "deep batch {batch} limit {limit}");
                assert_eq!(used, limit.min(1000), "deep batch {batch} limit {limit}");
            }
        }
    }
}
