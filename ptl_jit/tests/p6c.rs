//! P6c: constant divisors, overflow-by-comparison, non-negative indexes and loop-invariant lists.
use ptl_jit::{ir::{*, build::*}, CallError, ErrorKind, Jit};

fn floor_div(x: i64, k: i64) -> i64 {
    let (q, r) = (x.wrapping_div(k), x.wrapping_rem(k));
    if r != 0 && ((r < 0) != (k < 0)) { q - 1 } else { q }
}
fn floor_mod(x: i64, k: i64) -> i64 {
    let r = x.wrapping_rem(k);
    if r != 0 && ((r < 0) != (k < 0)) { r + k } else { r }
}

#[test]
fn constant_divisors_match_floor_semantics() {
    let divisors = [1i64, 2, 3, 7, 8, 1000003, 1 << 40, -1, -3, -8];
    let mut m = Module::new();
    for k in divisors {
        let mut f = Function::new(format!("div{k}"), &[("x", Ty::I64)], Some(Ty::I64));
        f.body = vec![ret(floordiv(var(f.param(0)), int(k))).at(2)];
        m.add(f);
        let mut f = Function::new(format!("mod{k}"), &[("x", Ty::I64)], Some(Ty::I64));
        f.body = vec![ret(rem(var(f.param(0)), int(k))).at(2)];
        m.add(f);
    }
    for opt in [ptl_jit::OptLevel::None, ptl_jit::OptLevel::Speed] {
        let code = Jit::new().with_opt_level(opt).compile(&m).unwrap();
        let inputs = [0i64, 1, -1, 2, -2, 5, -5, 7, -7, 8, -8, 9, -9, 1000002, 1000003, -1000003, -1000004,
            i64::MAX, i64::MIN, i64::MIN + 1, i64::MAX - 1, 1 << 62, -(1 << 62), 123456789012345, -123456789012345];
        for k in divisors {
            for x in inputs {
                if k == -1 && x == i64::MIN {
                    assert!(matches!(code.call_i64(&format!("div{k}"), &[x]), Err(CallError::Runtime(e)) if e.kind == ErrorKind::IntOverflow));
                } else {
                    assert_eq!(code.call_i64(&format!("div{k}"), &[x]).unwrap(), floor_div(x, k), "{x} // {k}");
                }
                assert_eq!(code.call_i64(&format!("mod{k}"), &[x]).unwrap(), floor_mod(x, k), "{x} % {k}");
            }
        }
    }
}

#[test]
fn constant_operand_overflow_boundaries() {
    let mut m = Module::new();
    for (name, k, sub_) in [("add5", 5i64, false), ("addm5", -5, false), ("sub5", 5, true), ("subm5", -5, true), ("submin", i64::MIN, true)] {
        let mut f = Function::new(name, &[("x", Ty::I64)], Some(Ty::I64));
        let x = var(f.param(0));
        f.body = vec![ret(if sub_ { sub(x, int(k)) } else { add(x, int(k)) }).at(3)];
        m.add(f);
        // The same operation after a statement boundary (non-tree path).
        let mut f = Function::new(format!("{name}_nest"), &[("x", Ty::I64)], Some(Ty::I64));
        let x = var(f.param(0));
        let t = f.local("t", Ty::I64);
        f.body = vec![set(t, x).at(3), ret(if sub_ { sub(var(t), int(k)) } else { add(var(t), int(k)) }).at(4)];
        m.add(f);
    }
    let code = Jit::new().compile(&m).unwrap();
    let ovf = |name: &str, x: i64| matches!(code.call_i64(name, &[x]), Err(CallError::Runtime(e)) if e.kind == ErrorKind::IntOverflow);
    for suffix in ["", "_nest"] {
        let n = |s: &str| format!("{s}{suffix}");
        assert_eq!(code.call_i64(&n("add5"), &[i64::MAX - 5]).unwrap(), i64::MAX);
        assert!(ovf(&n("add5"), i64::MAX - 4));
        assert_eq!(code.call_i64(&n("addm5"), &[i64::MIN + 5]).unwrap(), i64::MIN);
        assert!(ovf(&n("addm5"), i64::MIN + 4));
        assert_eq!(code.call_i64(&n("sub5"), &[i64::MIN + 5]).unwrap(), i64::MIN);
        assert!(ovf(&n("sub5"), i64::MIN + 4));
        assert_eq!(code.call_i64(&n("subm5"), &[i64::MAX - 5]).unwrap(), i64::MAX);
        assert!(ovf(&n("subm5"), i64::MAX - 4));
        assert_eq!(code.call_i64(&n("submin"), &[-1]).unwrap(), i64::MAX);
        assert!(ovf(&n("submin"), 0));
    }
}

fn list_module() -> Module {
    let mut m = Module::new();
    let list = m.list_of(Ty::I64);
    // Writes through an index into a shared list must leave the other owner untouched.
    let mut f = Function::new("cow", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let a = f.local("a", list);
    let b = f.local("b", list);
    let i = f.local("i", Ty::I64);
    let s = f.local("s", Ty::I64);
    f.body = vec![
        set(a, list_repeat(list, int(1), var(n))),
        set(b, var(a)),
        for_range(i, int(0), len(var(a)), vec![assign(place(a, vec![pi(var(i))]), mul(var(i), int(2)))]),
        for_range(i, int(0), len(var(a)), vec![set(s, add(var(s), add(index(var(a), var(i)), mul(int(1000), index(var(b), var(i))))))]),
        ret(var(s)),
    ];
    m.add(f);
    // Negative indexes keep counting from the end; the loop variable is not provably non-negative.
    let mut f = Function::new("neg", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let a = f.local("a", list);
    let i = f.local("i", Ty::I64);
    let s = f.local("s", Ty::I64);
    f.body = vec![
        set(a, list_repeat(list, int(3), var(n))),
        assign(place(a, vec![pi(int(-1))]), int(100)),
        for_range(i, int(-3), int(0), vec![set(s, add(var(s), index(var(a), var(i))))]),
        ret(var(s)),
    ];
    m.add(f);
    // One step past the end must still fault inside the loop.
    let mut f = Function::new("past", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let a = f.local("a", list);
    let i = f.local("i", Ty::I64);
    let s = f.local("s", Ty::I64);
    f.body = vec![
        set(a, list_repeat(list, int(3), var(n))),
        for_range(i, int(0), add(var(n), int(1)), vec![assign(place(a, vec![pi(var(i))]).clone(), int(1)).at(9)]),
        ret(var(s)),
    ];
    m.add(f);
    // A loop that also appends keeps the conservative path.
    let mut f = Function::new("grow", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let a = f.local("a", list);
    let i = f.local("i", Ty::I64);
    let s = f.local("s", Ty::I64);
    f.body = vec![
        set(a, list_repeat(list, int(1), int(1))),
        for_range(i, int(0), var(n), vec![push(place(a, vec![]), var(i)), assign(place(a, vec![pi(var(i))]), mul(var(i), int(3))),
            set(s, add(var(s), index(var(a), var(i))))]),
        ret(add(var(s), len(var(a)))),
    ];
    m.add(f);
    // A while loop over a list never assigned before the loop is entered.
    let mut f = Function::new("while_sum", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let a = f.local("a", list);
    let i = f.local("i", Ty::I64);
    let s = f.local("s", Ty::I64);
    f.body = vec![
        set(a, list_repeat(list, int(2), var(n))),
        while_(lt(var(i), len(var(a))), vec![assign(place(a, vec![pi(var(i))]), add(index(var(a), var(i)), var(i))),
            set(s, add(var(s), index(var(a), var(i)))), set(i, add(var(i), int(1)))]),
        ret(var(s)),
    ];
    m.add(f);
    m
}

#[test]
fn loop_invariant_lists_keep_semantics() {
    let m = list_module();
    for opt in [ptl_jit::OptLevel::None, ptl_jit::OptLevel::Speed] {
        let code = Jit::new().with_opt_level(opt).compile(&m).unwrap();
        // a[i] = 2i; b stays all ones.
        assert_eq!(code.call_i64("cow", &[6]).unwrap(), (0..6).map(|i| 2 * i + 1000).sum::<i64>());
        assert_eq!(code.call_i64("cow", &[0]).unwrap(), 0);
        assert_eq!(code.call_i64("neg", &[5]).unwrap(), 3 + 3 + 100);
        assert!(matches!(code.call_i64("past", &[4]), Err(CallError::Runtime(e)) if e.kind == ErrorKind::IndexOutOfRange && e.line == 9));
        assert_eq!(code.call_i64("grow", &[5]).unwrap(), (0..5).map(|i| 3 * i).sum::<i64>() + 6);
        assert_eq!(code.call_i64("while_sum", &[5]).unwrap(), (0..5).map(|i| 2 + i).sum::<i64>());
    }
}

#[test]
fn leaf_callee_at_the_depth_limit_still_faults() {
    std::thread::Builder::new().stack_size(64 << 20).spawn(|| {
        let mut m = Module::new();
        let mut leaf = Function::new("leaf", &[("x", Ty::I64)], Some(Ty::I64));
        leaf.line = 7;
        leaf.body = vec![ret(add(var(leaf.param(0)), int(1))).at(8)];
        let l = m.add(leaf);
        let d = m.add(Function::new("down", &[("n", Ty::I64)], Some(Ty::I64)));
        let f = m.func_mut(d);
        let n = f.param(0);
        f.body = vec![
            if_(eq(var(n), int(0)), vec![ret(call(l, vec![int(41)]))], vec![]),
            ret(call(d, vec![sub(var(n), int(1))])),
        ];
        for opt in [ptl_jit::OptLevel::None, ptl_jit::OptLevel::Speed] {
            let mut jit = Jit::new().with_opt_level(opt);
            jit.max_call_depth = Some(100);
            let code = jit.compile(&m).unwrap();
            // down(n) uses n + 1 frames and the leaf one more.
            assert_eq!(code.call_i64("down", &[98]).unwrap(), 42);
            assert!(matches!(code.call_i64("down", &[99]), Err(CallError::Runtime(e)) if e.kind == ErrorKind::StackOverflow));
            // Depth stays balanced across repeated calls.
            for _ in 0..3 { assert_eq!(code.call_i64("down", &[98]).unwrap(), 42); }
        }
    }).unwrap().join().unwrap();
}
