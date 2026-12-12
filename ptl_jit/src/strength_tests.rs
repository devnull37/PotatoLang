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

#[test]
fn memory_cache_isolates_metered_and_unmetered_and_reuses_code() {
    let mut m = Module::new();
    let mut f = Function::new("mem_cache_kernel_unique", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let (t, i) = (f.local("t", Ty::I64), f.local("i", Ty::I64));
    f.body = vec![
        set(t, int(0)).at(2),
        for_range(i, int(0), var(n), vec![
            set(t, rem(add(var(t), add(mul(var(i), var(i)), int(1))), int(1000003))).at(4),
        ]).at(3),
        ret(var(t)).at(5),
    ];
    m.add(f);

    let mut metered_jit = Jit::new();
    metered_jit.fuel_checks = true;
    metered_jit.memory_cache = true;
    let c1 = metered_jit.compile(&m).unwrap();
    assert!(!c1.cache_hit(), "first metered compile should miss memory cache");
    let c2 = metered_jit.compile(&m).unwrap();
    assert!(c2.cache_hit(), "second metered compile should hit memory cache");
    let (r, used) = metered(&c2, "mem_cache_kernel_unique", &[500], 64, 100);
    assert!(r.is_err(), "cached metered artifact must still enforce fuel limit");
    assert_eq!(used, 100);
    let (r, used) = metered(&c2, "mem_cache_kernel_unique", &[500], 64, 10_000);
    assert_eq!(r.unwrap(), crate::refinterp::run(&m, "mem_cache_kernel_unique", &[Value::I64(500)]).0.unwrap());
    assert_eq!(used, 501);

    // Unmetered compile of the exact same IR must NOT reuse the metered artifact.
    let mut unmetered_jit = Jit::new();
    unmetered_jit.fuel_checks = false;
    unmetered_jit.memory_cache = true;
    let u1 = unmetered_jit.compile(&m).unwrap();
    assert!(!u1.cache_hit(), "unmetered compile must not collide with metered memory cache");
    let u2 = unmetered_jit.compile(&m).unwrap();
    assert!(u2.cache_hit(), "second unmetered compile should hit memory cache");
    assert_eq!(
        u2.call_i64("mem_cache_kernel_unique", &[500]).unwrap(),
        match crate::refinterp::run(&m, "mem_cache_kernel_unique", &[Value::I64(500)]).0.unwrap() {
            Value::I64(v) => v,
            _ => unreachable!(),
        }
    );
}

#[test]
fn fuel_strip_mining_and_mod4_are_exact_on_edges_and_overflows() {
    let mut m = Module::new();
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

    // Loop that overflows when n > 2^23 via `i * (1 << 40)`.
    let mut ov = Function::new("ov_kernel", &[("n", Ty::I64)], Some(Ty::I64));
    let n = ov.param(0);
    let (t, i) = (ov.local("t", Ty::I64), ov.local("i", Ty::I64));
    ov.body = vec![
        set(t, int(0)).at(2),
        for_range(i, int(0), var(n), vec![
            set(t, rem(add(var(t), mul(var(i), int(1 << 40)).at(4)).at(4), int(1000003)).at(4)).at(4),
        ]).at(3),
        ret(var(t)).at(5),
    ];
    m.add(ov);

    let mut jit = Jit::new();
    jit.fuel_checks = true;
    let code = jit.compile(&m).unwrap();
    for n in [0i64, 1, 2, 3, 4, 5, 7, 8, 9, 63, 64, 65, 4095, 4096, 4097] {
        let want = crate::refinterp::run(&m, "kernel", &[Value::I64(n)]).0.unwrap();
        for batch in [1, 2, 3, 4, 5, 7, 64, 4096] {
            let (r, used) = metered(&code, "kernel", &[n], batch, i64::MAX);
            assert_eq!(r.unwrap(), want, "kernel({n}) batch {batch}");
            assert_eq!(used, 1 + n, "kernel({n}) batch {batch}");
            if n > 0 {
                let (r, used) = metered(&code, "kernel", &[n], batch, n);
                assert!(r.is_err(), "kernel({n}) batch {batch} limit {n}");
                assert_eq!(used, n, "kernel({n}) batch {batch} limit {n}");
            }
        }
    }
    let (r, _) = metered(&code, "kernel", &[1_000_000], 4096, 5_000_000);
    assert_eq!(r.unwrap(), Value::I64(999953));

    // Overflow must still trap at line 4 with exact fuel spent before the faulting iteration.
    let (r, used) = metered(&code, "ov_kernel", &[(1 << 23) + 5], 4096, 100_000_000);
    let err = r.unwrap_err();
    let rt = err.runtime().unwrap();
    assert_eq!((rt.kind, rt.line), (crate::ErrorKind::IntOverflow, 4));
    assert_eq!(used, 1 + (1 << 23));
}

#[test]
fn borrowed_list_params_and_loop_versioning_bounds_stay_sound() {
    let mut m = Module::new();
    let li = m.list_of(Ty::I64);
    // Recursive tree check (borrowed list param + register call depth).
    let check_id = m.add(Function::new("check", &[("tree", li), ("i", Ty::I64)], Some(Ty::I64)));
    {
        let f = m.func_mut(check_id);
        let (tree, i) = (f.param(0), f.param(1));
        f.body = vec![
            if_(ge(var(i), len(var(tree))), vec![ret(int(0)).at(3)], vec![]).at(2),
            ret(add(
                add(index(var(tree), var(i)).at(4), call(check_id, vec![var(tree), add(mul(var(i), int(2)), int(1))]).at(4)),
                call(check_id, vec![var(tree), add(mul(var(i), int(2)), int(2))]).at(4),
            )).at(4),
        ];
    }
    // Identity returning a borrowed list param (must retain on return).
    let mut idf = Function::new("id_list", &[("xs", li)], Some(li));
    let xs = idf.param(0);
    idf.body = vec![ret(var(xs)).at(2)];
    m.add(idf);
    // Versioned loop indexing `xs[i]` for `range(n)`, plus post-loop `xs[n]` check.
    let mut sumf = Function::new("sum_n", &[("xs", li), ("n", Ty::I64)], Some(Ty::I64));
    let (xs, n) = (sumf.param(0), sumf.param(1));
    let (tot, i) = (sumf.local("tot", Ty::I64), sumf.local("i", Ty::I64));
    sumf.body = vec![
        set(tot, int(0)).at(2),
        for_range(i, int(0), var(n), vec![
            set(tot, add(var(tot), index(var(xs), var(i)).at(4)).at(4)).at(4),
        ]).at(3),
        ret(var(tot)).at(5),
    ];
    m.add(sumf);

    let mut post_oob = Function::new("post_oob", &[("xs", li)], Some(Ty::I64));
    let xs = post_oob.param(0);
    let (tot, i) = (post_oob.local("tot", Ty::I64), post_oob.local("i", Ty::I64));
    post_oob.body = vec![
        set(tot, int(0)).at(2),
        for_range(i, int(0), len(var(xs)), vec![
            set(tot, add(var(tot), index(var(xs), var(i)).at(4)).at(4)).at(4),
        ]).at(3),
        ret(add(var(tot), index(var(xs), len(var(xs))).at(6))).at(6),
    ];
    m.add(post_oob);

    let mut jit = Jit::new();
    jit.max_call_depth = Some(1001);
    let code = jit.compile(&m).unwrap();
    let tree = Value::List((0..127).map(|_| Value::I64(1)).collect());
    assert_eq!(code.call("check", &[tree.clone(), Value::I64(0)]).unwrap(), Value::I64(127));
    assert_eq!(code.call("id_list", &[tree.clone()]).unwrap(), tree);

    let xs = Value::List((1..=10).map(Value::I64).collect());
    assert_eq!(code.call("sum_n", &[xs.clone(), Value::I64(10)]).unwrap(), Value::I64(55));
    assert_eq!(code.call("sum_n", &[xs.clone(), Value::I64(5)]).unwrap(), Value::I64(15));
    let err = code.call("sum_n", &[xs.clone(), Value::I64(11)]).unwrap_err();
    assert_eq!((err.runtime().unwrap().kind, err.runtime().unwrap().line), (crate::ErrorKind::IndexOutOfRange, 4));
    let err = code.call("post_oob", &[xs]).unwrap_err();
    assert_eq!((err.runtime().unwrap().kind, err.runtime().unwrap().line), (crate::ErrorKind::IndexOutOfRange, 6));
}

#[test]
fn promoted_lists_affine_and_loop_inlined_depth_stay_exact() {
    let mut m = Module::new();
    let lf = m.list_of(Ty::F64);
    let pt = m.record_type("Pt", &[("x", Ty::I64), ("y", Ty::I64)]);
    // Small 5-element promoted float list in unrolled constant-trip loops (nbody pattern).
    let mut nb = Function::new("mini_nbody", &[("steps", Ty::I64)], Some(Ty::F64));
    let steps = nb.param(0);
    let (x, k, i, j, s) = (
        nb.local("x", lf),
        nb.local("k", Ty::I64),
        nb.local("i", Ty::I64),
        nb.local("j", Ty::I64),
        nb.local("s", Ty::F64),
    );
    nb.body = vec![
        set(x, list(lf, vec![float(1.0), float(2.0), float(3.0), float(4.0), float(5.0)])).at(2),
        for_range(k, int(0), var(steps), vec![
            for_range(i, int(0), int(5), vec![
                for_range(j, add(var(i), int(1)), int(5), vec![
                    assign(place(x, vec![crate::ir::PlaceElem::Index(var(i))]), add(index(var(x), var(i)), mul(index(var(x), var(j)), float(0.001)))).at(5),
                ]).at(4),
            ]).at(3),
        ]).at(2),
        set(s, float(0.0)).at(6),
        for_range(i, int(0), int(5), vec![
            set(s, add(var(s), index(var(x), var(i)))).at(7),
        ]).at(6),
        ret(var(s)).at(8),
    ];
    m.add(nb);

    // Affine reduction over records (`points` pattern).
    let mut pts = Function::new("pts", &[("n", Ty::I64)], Some(Ty::I64));
    let n = pts.param(0);
    let (tot, i, p) = (pts.local("tot", Ty::I64), pts.local("i", Ty::I64), pts.local("p", pt));
    pts.body = vec![
        set(tot, int(0)).at(2),
        for_range(i, int(0), var(n), vec![
            set(p, record(pt, vec![var(i), mul(var(i), int(2))])).at(4),
            set(tot, add(var(tot), add(field(var(p), 0), field(var(p), 1)))).at(5),
        ]).at(3),
        ret(var(tot)).at(6),
    ];
    m.add(pts);

    // Pure leaf helper called inside a loop: must still fault at exact call-depth limit!
    let mut helper = Function::new("a_elem", &[("i", Ty::I64), ("j", Ty::I64)], Some(Ty::F64));
    let (hi, hj) = (helper.param(0), helper.param(1));
    let hn = helper.local("n", Ty::I64);
    helper.body = vec![
        set(hn, add(var(hi), var(hj))).at(10),
        ret(div(float(1.0), un(crate::ir::UnOp::IntToFloat, add(add(floordiv(mul(var(hn), add(var(hn), int(1))), int(2)), var(hi)), int(1))))).at(11),
    ];
    let aid = m.add(helper);
    let mut spec = Function::new("spec_row", &[("n", Ty::I64)], Some(Ty::F64));
    let sn = spec.param(0);
    let (si, sj, ssum) = (spec.local("i", Ty::I64), spec.local("j", Ty::I64), spec.local("s", Ty::F64));
    spec.body = vec![
        set(ssum, float(0.0)).at(20),
        for_range(si, int(0), var(sn), vec![
            for_range(sj, int(0), var(sn), vec![
                set(ssum, add(var(ssum), call(aid, vec![var(si), var(sj)]))).at(22),
            ]).at(21),
        ]).at(20),
        ret(var(ssum)).at(23),
    ];
    m.add(spec);

    let mut jit = Jit::new();
    jit.max_call_depth = Some(10);
    let code = jit.compile(&m).unwrap();

    for steps in [0, 1, 5, 20] {
        let want = crate::refinterp::run(&m, "mini_nbody", &[Value::I64(steps)]).0.unwrap();
        let got = code.call("mini_nbody", &[Value::I64(steps)]).unwrap();
        assert_eq!(got, want, "mini_nbody({steps})");
    }
    for n in [-1, 0, 1, 2, 10, 1000] {
        same(&m, &code, "pts", &[n]);
    }
    // Huge `n` must NOT overflow silently via affine closed form.
    assert_eq!(
        code.call_i64("pts", &[3_000_000_000]).unwrap_err().runtime().unwrap().kind,
        crate::ErrorKind::IntOverflow
    );

    // Pure leaf inlined inside loop matches reference at normal depth...
    let want = crate::refinterp::run(&m, "spec_row", &[Value::I64(8)]).0.unwrap();
    assert_eq!(code.call("spec_row", &[Value::I64(8)]).unwrap(), want);
    // ...and STILL faults with StackOverflow when invoked at `initial_depth == max_depth - 1`!
    let mut opts = CallOptions { initial_depth: 9, ..Default::default() };
    let err = code.call_with("spec_row", &[Value::I64(2)], &mut opts).unwrap_err();
    assert_eq!(err.runtime().unwrap().kind, crate::ErrorKind::StackOverflow);
    // Zero-iteration loop at `initial_depth == max_depth - 1` never calls `a_elem`, so it succeeds!
    let mut opts0 = CallOptions { initial_depth: 9, ..Default::default() };
    assert_eq!(code.call_with("spec_row", &[Value::I64(0)], &mut opts0).unwrap(), Value::F64(0.0));
}

fn metered_vals(code: &crate::CompiledModule, name: &str, vals: &[Value], batch: i64, limit: i64) -> (Result<Value, crate::CallError>, i64) {
    let mut meter = Meter { batch, limit, granted: 0, refills: 0 };
    let mut opts = CallOptions { user: &mut meter as *mut Meter as *mut std::ffi::c_void, fuel: Some(refill), ..CallOptions::default() };
    let r = code.call_with(name, vals, &mut opts);
    (r, meter.granted - opts.fuel_left)
}

#[test]
fn mod8_and_osr_fast_path_exact_on_edges_and_fuel() {
    let mut m = Module::new();
    let mut f = Function::new("kernel8", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let (acc, i) = (f.local("acc", Ty::I64), f.local("i", Ty::I64));
    f.body = vec![
        set(acc, int(0)).at(1),
        for_range(i, int(0), var(n), vec![
            set(
                acc,
                rem(
                    add(add(var(acc), mul(var(i), var(i))), mul(rem(var(i), int(7)), int(3))),
                    int(1_000_003),
                ),
            ).at(3),
        ]).at(2),
        ret(var(acc)).at(4),
    ];
    m.add(f);

    let speed = Jit::new().compile(&m).unwrap();
    let mut osr_jit = Jit::new();
    osr_jit.osr = true;
    let osr_code = osr_jit.compile(&m).unwrap();
    let mut metered_jit = Jit::new();
    metered_jit.fuel_checks = true;
    let metered_code = metered_jit.compile(&m).unwrap();

    for k in [0i64, 1, 2, 7, 8, 9, 15, 16, 17, 63, 64, 65, 250] {
        same(&m, &speed, "kernel8", &[k]);
        same(&m, &osr_code, "kernel8", &[k]);
        let (res, used) = metered(&metered_code, "kernel8", &[k], 17, 10_000);
        let want = crate::refinterp::run(&m, "kernel8", &[Value::I64(k)]).0.unwrap();
        assert_eq!(res.unwrap(), want, "metered kernel8({k})");
        assert_eq!(used, k + 1, "exact fuel for kernel8({k})");
    }
}

#[test]
fn f64x2_simd_bit_exact_ieee754_parity() {
    let mut m = Module::new();
    let lf = m.list_of(Ty::F64);

    // 1. FloatReduce2x + loop unswitching (spectral-norm multiply pattern).
    let mut a_fn = Function::new("a", &[("i", Ty::I64), ("j", Ty::I64)], Some(Ty::F64));
    let (ai, aj) = (a_fn.param(0), a_fn.param(1));
    let an = a_fn.local("n", Ty::I64);
    a_fn.body = vec![
        set(an, add(var(ai), var(aj))).at(1),
        ret(div(
            float(1.0),
            un(crate::ir::UnOp::IntToFloat, add(add(floordiv(mul(var(an), add(var(an), int(1))), int(2)), var(ai)), int(1))),
        )).at(2),
    ];
    let a_id = m.add(a_fn);

    let mut mult = Function::new("mult_row", &[("u", lf), ("tr", Ty::Bool)], Some(Ty::F64));
    let (u, tr) = (mult.param(0), mult.param(1));
    let (mi, mj, ms, mtot) = (
        mult.local("i", Ty::I64),
        mult.local("j", Ty::I64),
        mult.local("s", Ty::F64),
        mult.local("tot", Ty::F64),
    );
    mult.body = vec![
        set(mtot, float(0.0)).at(10),
        for_range(mi, int(0), len(var(u)), vec![
            set(ms, float(0.0)).at(11),
            for_range(mj, int(0), len(var(u)), vec![
                if_(
                    var(tr),
                    vec![set(ms, add(var(ms), mul(call(a_id, vec![var(mj), var(mi)]), index(var(u), var(mj))))).at(13)],
                    vec![set(ms, add(var(ms), mul(call(a_id, vec![var(mi), var(mj)]), index(var(u), var(mj))))).at(15)],
                ).at(12),
            ]).at(11),
            set(mtot, add(var(mtot), var(ms))).at(16),
        ]).at(10),
        ret(var(mtot)).at(17),
    ];
    m.add(mult);

    // 2. LockstepWhile2x (mandelbrot pattern).
    let mut mand = Function::new("mandel", &[("n", Ty::I64)], Some(Ty::I64));
    let mn = mand.param(0);
    let (my, mx, mci, mcr, mzr, mzi, mk, mnr, mchk) = (
        mand.local("y", Ty::I64),
        mand.local("x", Ty::I64),
        mand.local("ci", Ty::F64),
        mand.local("cr", Ty::F64),
        mand.local("zr", Ty::F64),
        mand.local("zi", Ty::F64),
        mand.local("k", Ty::I64),
        mand.local("nr", Ty::F64),
        mand.local("chk", Ty::I64),
    );
    mand.body = vec![
        set(mchk, int(0)).at(20),
        for_range(my, int(0), var(mn), vec![
            set(mci, sub(div(mul(float(2.0), un(crate::ir::UnOp::IntToFloat, var(my))), un(crate::ir::UnOp::IntToFloat, var(mn))), float(1.0))).at(21),
            for_range(mx, int(0), var(mn), vec![
                set(mcr, sub(div(mul(float(2.0), un(crate::ir::UnOp::IntToFloat, var(mx))), un(crate::ir::UnOp::IntToFloat, var(mn))), float(1.5))).at(22),
                set(mzr, float(0.0)).at(23),
                set(mzi, float(0.0)).at(24),
                set(mk, int(0)).at(25),
                while_(
                    bin(crate::ir::BinOp::And, lt(var(mk), int(50)), le(add(mul(var(mzr), var(mzr)), mul(var(mzi), var(mzi))), float(4.0))),
                    vec![
                        set(mnr, add(sub(mul(var(mzr), var(mzr)), mul(var(mzi), var(mzi))), var(mcr))).at(27),
                        set(mzi, add(mul(mul(float(2.0), var(mzr)), var(mzi)), var(mci))).at(28),
                        set(mzr, var(mnr)).at(29),
                        set(mk, add(var(mk), int(1))).at(30),
                    ],
                ).at(26),
                if_(eq(var(mk), int(50)), vec![set(mchk, add(var(mchk), int(1))).at(32)], vec![]).at(31),
            ]).at(22),
        ]).at(21),
        ret(var(mchk)).at(33),
    ];
    m.add(mand);

    // 3. PairwiseBody2x (nbody sqrt+div pattern).
    let mut nb = Function::new("nbody_simd", &[("steps", Ty::I64)], Some(Ty::F64));
    let nsteps = nb.param(0);
    let (nx, ny, nvx, nvy, nk, ni, nj, ndx, ndy, nd2, nmag, ne) = (
        nb.local("x", lf),
        nb.local("y", lf),
        nb.local("vx", lf),
        nb.local("vy", lf),
        nb.local("k", Ty::I64),
        nb.local("i", Ty::I64),
        nb.local("j", Ty::I64),
        nb.local("dx", Ty::F64),
        nb.local("dy", Ty::F64),
        nb.local("d2", Ty::F64),
        nb.local("mag", Ty::F64),
        nb.local("e", Ty::F64),
    );
    nb.body = vec![
        set(nx, list(lf, vec![float(0.0), float(1.0), float(-1.0), float(0.0), float(0.0)])).at(40),
        set(ny, list(lf, vec![float(0.0), float(0.0), float(0.0), float(1.0), float(-1.0)])).at(41),
        set(nvx, list(lf, vec![float(0.0), float(0.0), float(0.0), float(-0.5), float(0.5)])).at(42),
        set(nvy, list(lf, vec![float(0.0), float(0.5), float(-0.5), float(0.0), float(0.0)])).at(43),
        for_range(nk, int(0), var(nsteps), vec![
            for_range(ni, int(0), int(5), vec![
                for_range(nj, add(var(ni), int(1)), int(5), vec![
                    set(ndx, sub(index(var(nx), var(ni)), index(var(nx), var(nj)))).at(46),
                    set(ndy, sub(index(var(ny), var(ni)), index(var(ny), var(nj)))).at(47),
                    set(nd2, add(add(mul(var(ndx), var(ndx)), mul(var(ndy), var(ndy))), float(0.01))).at(48),
                    set(nmag, div(float(0.001), mul(var(nd2), un(crate::ir::UnOp::Sqrt, var(nd2))))).at(49),
                    assign(place(nvx, vec![crate::ir::PlaceElem::Index(var(ni))]), sub(index(var(nvx), var(ni)), mul(var(ndx), var(nmag)))).at(50),
                    assign(place(nvx, vec![crate::ir::PlaceElem::Index(var(nj))]), add(index(var(nvx), var(nj)), mul(var(ndx), var(nmag)))).at(51),
                    assign(place(nvy, vec![crate::ir::PlaceElem::Index(var(ni))]), sub(index(var(nvy), var(ni)), mul(var(ndy), var(nmag)))).at(52),
                    assign(place(nvy, vec![crate::ir::PlaceElem::Index(var(nj))]), add(index(var(nvy), var(nj)), mul(var(ndy), var(nmag)))).at(53),
                ]).at(45),
            ]).at(44),
            for_range(ni, int(0), int(5), vec![
                assign(place(nx, vec![crate::ir::PlaceElem::Index(var(ni))]), add(index(var(nx), var(ni)), mul(float(0.001), index(var(nvx), var(ni))))).at(55),
                assign(place(ny, vec![crate::ir::PlaceElem::Index(var(ni))]), add(index(var(ny), var(ni)), mul(float(0.001), index(var(nvy), var(ni))))).at(56),
            ]).at(54),
        ]).at(44),
        set(ne, float(0.0)).at(57),
        for_range(ni, int(0), int(5), vec![
            set(ne, add(var(ne), add(mul(index(var(nx), var(ni)), index(var(nx), var(ni))), mul(index(var(ny), var(ni)), index(var(ny), var(ni)))))).at(58),
        ]).at(57),
        ret(var(ne)).at(59),
    ];
    m.add(nb);

    let code = Jit::new().compile(&m).unwrap();

    // Check bit-exact IEEE-754 parity for FloatReduce2x (even & odd lengths, both transpose modes).
    for len_u in [0usize, 1, 2, 3, 7, 8, 17] {
        let xs = Value::List((0..len_u).map(|k| Value::F64((k as f64) * 0.37 + 1.0)).collect());
        for tr_v in [false, true] {
            let want = crate::refinterp::run(&m, "mult_row", &[xs.clone(), Value::Bool(tr_v)]).0.unwrap();
            let got = code.call("mult_row", &[xs.clone(), Value::Bool(tr_v)]).unwrap();
            assert_eq!(got, want, "mult_row(len={len_u}, tr={tr_v})");
        }
    }
    // Pre-existing `Inf` in input list stays `Inf` (no false FloatRange trap).
    let inf_xs = Value::List(vec![Value::F64(f64::INFINITY), Value::F64(1.0), Value::F64(2.0)]);
    assert_eq!(code.call("mult_row", &[inf_xs, Value::Bool(false)]).unwrap(), Value::F64(f64::INFINITY));

    // Check bit-exact parity for LockstepWhile2x (odd & even grid sizes).
    for n in [1i64, 2, 3, 7, 16, 17] {
        same(&m, &code, "mandel", &[n]);
    }

    // Check bit-exact IEEE-754 parity for PairwiseBody2x (`nbody`).
    for steps in [0i64, 1, 5, 20] {
        let want = crate::refinterp::run(&m, "nbody_simd", &[Value::I64(steps)]).0.unwrap();
        let got = code.call("nbody_simd", &[Value::I64(steps)]).unwrap();
        assert_eq!(got, want, "nbody_simd({steps})");
    }
}

#[test]
fn array_tree_check_and_pure_rec_cse_exact_depth_overflow_and_fuel() {
    let mut m = Module::new();
    let li = m.list_of(Ty::I64);

    // Array-indexed binary tree check (`binary-trees` pattern).
    let mut chk = Function::new("check", &[("tree", li), ("i", Ty::I64)], Some(Ty::I64));
    let (tree, i) = (chk.param(0), chk.param(1));
    let cid = crate::ir::FuncId(0);
    chk.body = vec![
        if_(ge(var(i), len(var(tree))), vec![ret(int(0)).at(2)], vec![]).at(1),
        ret(add(
            add(index(var(tree), var(i)), call(cid, vec![var(tree), add(mul(var(i), int(2)), int(1))])),
            call(cid, vec![var(tree), add(mul(var(i), int(2)), int(2))]),
        )).at(3),
    ];
    m.add(chk);

    // Pure binary recursion (`fib` pattern).
    let mut fib = Function::new("fib", &[("n", Ty::I64)], Some(Ty::I64));
    let fn_n = fib.param(0);
    let fid = crate::ir::FuncId(1);
    fib.body = vec![
        if_(lt(var(fn_n), int(2)), vec![ret(var(fn_n)).at(11)], vec![]).at(10),
        ret(add(call(fid, vec![sub(var(fn_n), int(1))]), call(fid, vec![sub(var(fn_n), int(2))]))).at(12),
    ];
    m.add(fib);

    let mut jit = Jit::new();
    jit.max_call_depth = Some(10);
    let code = jit.compile(&m).unwrap();

    // `check`: exact values across tree sizes + negative index + depth limit.
    for sz in [0usize, 1, 3, 7, 15, 31] {
        let t = Value::List((0..sz).map(|k| Value::I64((k as i64) + 1)).collect());
        let want = crate::refinterp::run(&m, "check", &[t.clone(), Value::I64(0)]).0.unwrap();
        assert_eq!(code.call("check", &[t, Value::I64(0)]).unwrap(), want, "check(sz={sz})");
    }
    // Negative index out of range must still fault with IndexOutOfRange!
    let small = Value::List(vec![Value::I64(1), Value::I64(2)]);
    assert_eq!(
        code.call("check", &[small.clone(), Value::I64(-10)]).unwrap_err().runtime().unwrap().kind,
        crate::ErrorKind::IndexOutOfRange
    );
    // Depth limit on `check` must fault identically at exact boundary.
    let mut opts = CallOptions { initial_depth: 9, ..Default::default() };
    assert_eq!(
        code.call_with("check", &[small, Value::I64(0)], &mut opts).unwrap_err().runtime().unwrap().kind,
        crate::ErrorKind::StackOverflow
    );

    // `fib` unmetered (Mode A pure-call CSE): exact results + exact depth + exact overflow!
    for n in [0i64, 1, 2, 3, 4, 5, 10] {
        same(&m, &code, "fib", &[n]);
    }
    // With `max_call_depth = 10` and `initial_depth = 7`:
    // `fib(3)` reaches max depth 7+2=9 (< 10, succeeds); `fib(4)` reaches 7+3=10 (>= 10, StackOverflow!).
    let mut ok_d = CallOptions { initial_depth: 7, ..Default::default() };
    assert_eq!(code.call_with("fib", &[Value::I64(3)], &mut ok_d).unwrap(), Value::I64(2));
    let mut bad_d = CallOptions { initial_depth: 7, ..Default::default() };
    assert_eq!(
        code.call_with("fib", &[Value::I64(4)], &mut bad_d).unwrap_err().runtime().unwrap().kind,
        crate::ErrorKind::StackOverflow
    );
    // `fib(35)` runs cleanly and matches exact value via 1-level pure-call CSE.
    let mut big_jit = Jit::new();
    big_jit.max_call_depth = Some(200);
    let big_code = big_jit.compile(&m).unwrap();
    assert_eq!(big_code.call_i64("fib", &[35]).unwrap(), 9_227_465);

    // Overflowing pure binary recursion must trap IntOverflow (never wrap!).
    let mut ovf_m = Module::new();
    let mut ovf_f = Function::new("fib_ovf", &[("n", Ty::I64)], Some(Ty::I64));
    let on = ovf_f.param(0);
    let ofid = crate::ir::FuncId(0);
    ovf_f.body = vec![
        if_(lt(var(on), int(2)), vec![ret(int(i64::MAX / 2)).at(11)], vec![]).at(10),
        ret(add(call(ofid, vec![sub(var(on), int(1))]), call(ofid, vec![sub(var(on), int(2))]))).at(12),
    ];
    ovf_m.add(ovf_f);
    let ovf_code = Jit::new().compile(&ovf_m).unwrap();
    assert_eq!(
        ovf_code.call_i64("fib_ovf", &[6]).unwrap_err().runtime().unwrap().kind,
        crate::ErrorKind::IntOverflow
    );

    // Metered mode (`fuel_checks = true`): pure-call CSE MUST be disabled so fuel is 100% exact!
    let mut mjit = Jit::new();
    mjit.fuel_checks = true;
    mjit.max_call_depth = Some(100);
    let mcode = mjit.compile(&m).unwrap();
    // fib(n) makes `2 * fib(n + 1) - 1` calls; for n = 8: 2 * 34 - 1 = 67 calls = 67 fuel ticks!
    let (res, used) = metered(&mcode, "fib", &[8], 10, 1000);
    assert_eq!(res.unwrap(), Value::I64(21));
    assert_eq!(used, 67, "metered fib(8) must charge exact call count (67 ticks)");
    // And `check` on 7-node tree visits 7 internal + 8 leaves = 15 calls = 15 fuel ticks!
    let t7 = Value::List(vec![Value::I64(1); 7]);
    let (cres, cused) = metered_vals(&mcode, "check", &[t7, Value::I64(0)], 5, 1000);
    assert_eq!(cres.unwrap(), Value::I64(7));
    assert_eq!(cused, 15, "metered check(7-node tree) must charge exact 15 ticks");
    assert_eq!(crate::abi::live_lists(), 0, "zero leaked lists after pooled/unpooled calls");
}

#[test]
fn wave3_simd_osr_tree_overflow_and_affine_bounds_exact() {
    use crate::ir::{Expr, ExprKind, Place, PlaceElem};
    // 1. Adversarial iterative array_tree_check overflow order:
    //    `[-1, i64::MAX, 0, 1, 0]` MUST overflow inside left subtree `(MAX + 1)`!
    let mut tm = Module::new();
    let li = tm.list_of(Ty::I64);
    let mut chk = Function::new("check", &[("tree", li), ("i", Ty::I64)], Some(Ty::I64));
    let (tree, ci) = (chk.param(0), chk.param(1));
    let cid = crate::ir::FuncId(0);
    chk.body = vec![
        if_(ge(var(ci), len(var(tree))), vec![ret(int(0)).at(2)], vec![]).at(1),
        ret(add(
            add(index(var(tree), var(ci)), call(cid, vec![var(tree), add(mul(var(ci), int(2)), int(1))])),
            call(cid, vec![var(tree), add(mul(var(ci), int(2)), int(2))]),
        )).at(3),
    ];
    tm.add(chk);
    let mut tjit = Jit::new();
    tjit.max_call_depth = Some(1000);
    let tcode = tjit.compile(&tm).unwrap();
    // Exact values across incomplete & complete tree sizes (height 0..5).
    for sz in [0usize, 1, 2, 3, 4, 5, 6, 7, 10, 14, 15, 31, 63] {
        let t = Value::List((0..sz).map(|k| Value::I64((k as i64) * 3 - 5)).collect());
        let want = crate::refinterp::run(&tm, "check", &[t.clone(), Value::I64(0)]).0.unwrap();
        assert_eq!(tcode.call("check", &[t, Value::I64(0)]).unwrap(), want, "iter check(sz={sz})");
    }
    let adv = Value::List(vec![Value::I64(-1), Value::I64(i64::MAX), Value::I64(0), Value::I64(1), Value::I64(0)]);
    assert_eq!(
        tcode.call("check", &[adv, Value::I64(0)]).unwrap_err().runtime().unwrap().kind,
        crate::ErrorKind::IntOverflow,
        "iterative array_tree_check must preserve exact subtree overflow order"
    );

    // 2. FloatReduce 4-wide/2-wide with `$tmp`-copied callee args (spectral-norm lowering shape).
    let mut sm = Module::new();
    let lf = sm.list_of(Ty::F64);
    let mut af = Function::new("a", &[("i", Ty::I64), ("j", Ty::I64)], Some(Ty::F64));
    let (ai, aj) = (af.param(0), af.param(1));
    let an = af.local("n", Ty::I64);
    af.body = vec![
        set(an, add(var(ai), var(aj))).at(1),
        ret(div(
            float(1.0),
            un(crate::ir::UnOp::IntToFloat, add(add(floordiv(mul(var(an), add(var(an), int(1))), int(2)), var(ai)), int(1))),
        )).at(2),
    ];
    let aid = sm.add(af);
    let mut mf = Function::new("row", &[("u", lf), ("tr", Ty::Bool)], Some(Ty::F64));
    let (mu, mtr) = (mf.param(0), mf.param(1));
    let (mi, mj, ms, mtot) = (
        mf.local("i", Ty::I64), mf.local("j", Ty::I64), mf.local("s", Ty::F64), mf.local("tot", Ty::F64),
    );
    let (t_i1, t_j1, t_a1, t_s1) = (
        mf.local("$tmp", Ty::I64), mf.local("$tmp", Ty::I64), mf.local("$tmp", Ty::F64), mf.local("$tmp", Ty::F64),
    );
    let (t_i2, t_j2, t_a2, t_s2) = (
        mf.local("$tmp", Ty::I64), mf.local("$tmp", Ty::I64), mf.local("$tmp", Ty::F64), mf.local("$tmp", Ty::F64),
    );
    mf.body = vec![
        set(mtot, float(0.0)).at(10),
        for_range(mi, int(0), len(var(mu)), vec![
            set(ms, float(0.0)).at(11),
            for_range(mj, int(0), len(var(mu)), vec![
                if_(
                    var(mtr),
                    vec![
                        set(t_s1, var(ms)).at(13),
                        set(t_j1, var(mj)).at(13),
                        set(t_i1, var(mi)).at(13),
                        set(t_a1, call(aid, vec![var(t_j1), var(t_i1)])).at(13),
                        set(ms, add(var(t_s1), mul(var(t_a1), index(var(mu), var(mj))))).at(13),
                    ],
                    vec![
                        set(t_s2, var(ms)).at(15),
                        set(t_i2, var(mi)).at(15),
                        set(t_j2, var(mj)).at(15),
                        set(t_a2, call(aid, vec![var(t_i2), var(t_j2)])).at(15),
                        set(ms, add(var(t_s2), mul(var(t_a2), index(var(mu), var(mj))))).at(15),
                    ],
                ).at(12),
            ]).at(11),
            set(mtot, add(var(mtot), var(ms))).at(16),
        ]).at(10),
        ret(var(mtot)).at(17),
    ];
    sm.add(mf);
    let mut sjit = Jit::new();
    sjit.osr = true;
    sjit.max_call_depth = Some(1000);
    let scode = sjit.compile(&sm).unwrap();
    for len_u in [0usize, 1, 2, 3, 4, 5, 7, 13] {
        let u = Value::List((0..len_u).map(|k| Value::F64(1.0 + 0.125 * k as f64)).collect());
        for tr in [false, true] {
            let want = crate::refinterp::run(&sm, "row", &[u.clone(), Value::Bool(tr)]).0.unwrap();
            let got = scode.call("row", &[u.clone(), Value::Bool(tr)]).unwrap();
            assert_eq!(got, want, "4-wide FloatReduce parity len={len_u} tr={tr}");
        }
    }

    // 3. PairwiseBody2x + split-OSR promoted_lists (`$tmp` bounds for inner `range(i + 1, 5)`).
    let mut nm = Module::new();
    let lfn = nm.list_of(Ty::F64);
    let mut nf = Function::new("pair_osr", &[("steps", Ty::I64)], Some(Ty::F64));
    let nsteps = nf.param(0);
    let (nx, nvx, nk, ni, nj, nt_s, nt_e, ndx, nmag, nsum) = (
        nf.local("x", lfn), nf.local("vx", lfn), nf.local("k", Ty::I64), nf.local("i", Ty::I64),
        nf.local("j", Ty::I64), nf.local("$tmp", Ty::I64), nf.local("$tmp", Ty::I64),
        nf.local("dx", Ty::F64), nf.local("mag", Ty::F64), nf.local("sum", Ty::F64),
    );
    nf.body = vec![
        set(nx, Expr { kind: ExprKind::List(lfn, vec![float(0.0), float(1.0), float(-1.0), float(0.5), float(-0.5)]), line: 1 }).at(1),
        set(nvx, Expr { kind: ExprKind::List(lfn, vec![float(0.0); 5]), line: 2 }).at(2),
        for_range(nk, int(0), var(nsteps), vec![
            for_range(ni, int(0), int(5), vec![
                set(nt_s, add(var(ni), int(1))).at(4),
                set(nt_e, int(5)).at(4),
                for_range(nj, var(nt_s), var(nt_e), vec![
                    set(ndx, sub(index(var(nx), var(ni)), index(var(nx), var(nj)))).at(5),
                    set(nmag, div(float(0.001), un(crate::ir::UnOp::Sqrt, add(mul(var(ndx), var(ndx)), float(0.01))))).at(6),
                    assign(Place { local: nvx, path: vec![PlaceElem::Index(var(ni))] }, sub(index(var(nvx), var(ni)), mul(var(ndx), var(nmag)))).at(7),
                    assign(Place { local: nvx, path: vec![PlaceElem::Index(var(nj))] }, add(index(var(nvx), var(nj)), mul(var(ndx), var(nmag)))).at(8),
                ]).at(4),
            ]).at(3),
        ]).at(3),
        set(nsum, float(0.0)).at(9),
        for_range(ni, int(0), int(5), vec![
            set(nsum, add(var(nsum), mul(index(var(nvx), var(ni)), index(var(nvx), var(ni))))).at(10),
        ]).at(9),
        ret(var(nsum)).at(11),
    ];
    nm.add(nf);
    let mut njit = Jit::new();
    njit.osr = true;
    njit.max_call_depth = Some(1000);
    let ncode = njit.compile(&nm).unwrap();
    for steps in [0i64, 1, 5, 20] {
        let want = crate::refinterp::run(&nm, "pair_osr", &[Value::I64(steps)]).0.unwrap();
        let got = ncode.call("pair_osr", &[Value::I64(steps)]).unwrap();
        assert_eq!(got, want, "pair_osr({steps})");
    }

    // 4. Affine reverse-swap (`p[k - j]`) and shift-left (`p[j] = p[j + 1]`) hoisting + exact OOB traps.
    let mut fm = Module::new();
    let lfi = fm.list_of(Ty::I64);
    let mut ff = Function::new("rev_rot", &[("p", lfi), ("k", Ty::I64), ("r", Ty::I64)], Some(Ty::I64));
    let (fp, fk, fr) = (ff.param(0), ff.param(1), ff.param(2));
    let (fj, ftmp, ffirst) = (ff.local("j", Ty::I64), ff.local("tmp", Ty::I64), ff.local("first", Ty::I64));
    ff.body = vec![
        for_range(fj, int(0), floordiv(add(var(fk), int(1)), int(2)), vec![
            set(ftmp, index(var(fp), var(fj))).at(1),
            assign(Place { local: fp, path: vec![PlaceElem::Index(var(fj))] }, index(var(fp), sub(var(fk), var(fj)))).at(2),
            assign(Place { local: fp, path: vec![PlaceElem::Index(sub(var(fk), var(fj)))] }, var(ftmp)).at(3),
        ]).at(1),
        set(ffirst, index(var(fp), int(0))).at(4),
        for_range(fj, int(0), var(fr), vec![
            assign(Place { local: fp, path: vec![PlaceElem::Index(var(fj))] }, index(var(fp), add(var(fj), int(1)))).at(5),
        ]).at(5),
        assign(Place { local: fp, path: vec![PlaceElem::Index(var(fr))] }, var(ffirst)).at(6),
        ret(index(var(fp), int(0))).at(7),
    ];
    fm.add(ff);
    let fcode = Jit::new().compile(&fm).unwrap();
    let list6 = Value::List(vec![Value::I64(10), Value::I64(20), Value::I64(30), Value::I64(40), Value::I64(50), Value::I64(60)]);
    let live_before = crate::abi::live_lists();
    for (k, r) in [(0, 0), (3, 4), (5, 5), (4, 2)] {
        let want = crate::refinterp::run(&fm, "rev_rot", &[list6.clone(), Value::I64(k), Value::I64(r)]).0.unwrap();
        let got = fcode.call("rev_rot", &[list6.clone(), Value::I64(k), Value::I64(r)]).unwrap();
        assert_eq!(got, want, "rev_rot(k={k}, r={r})");
    }
    assert_eq!(crate::abi::live_lists(), live_before, "zero leaked lists across non-faulting calls");
    // Out-of-range k or r must still trap IndexOutOfRange via slow version!
    assert_eq!(
        fcode.call("rev_rot", &[list6.clone(), Value::I64(6), Value::I64(1)]).unwrap_err().runtime().unwrap().kind,
        crate::ErrorKind::IndexOutOfRange
    );
    assert_eq!(
        fcode.call("rev_rot", &[list6, Value::I64(2), Value::I64(6)]).unwrap_err().runtime().unwrap().kind,
        crate::ErrorKind::IndexOutOfRange
    );
}
