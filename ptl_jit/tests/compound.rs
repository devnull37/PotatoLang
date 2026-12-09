//! IR v2 features with known answers: records, lists (copy-on-write, append/pop, nested
//! places), optionals, handles, tensors, the verifier's new rules, and reference counts.

use std::cell::Cell;
use std::ffi::c_void;

use ptl_jit::abi::{live_lists, TensorDesc};
use ptl_jit::ir::build::*;
use ptl_jit::ir::*;
use ptl_jit::{refinterp, CallError, CallOptions, ErrorKind, Jit, JitError, RtCtx};

fn both(m: &Module, name: &str, args: &[Value]) -> Result<Value, ptl_jit::RuntimeError> {
    let code = Jit::new().compile(m).unwrap();
    let before = live_lists();
    let got = code.call(name, args).map_err(|e| match e {
        CallError::Runtime(r) => r,
        e => panic!("{e}"),
    });
    if got.is_ok() {
        assert_eq!(live_lists(), before, "{name}: leaked list blocks");
    }
    let want = refinterp::run(m, name, args).0;
    match (&want, &got) {
        (Ok(a), Ok(b)) => assert!(a.same(b), "{name}: ref {a:?} vs jit {b:?}"),
        _ => assert_eq!(want, got, "{name}"),
    }
    got
}

fn ints(xs: &[i64]) -> Value {
    Value::List(xs.iter().map(|x| Value::I64(*x)).collect())
}

#[test]
fn records_inline() {
    let mut m = Module::new();
    let pt = m.record_type("Point", &[("x", Ty::F64), ("y", Ty::F64)]);
    let seg = m.record_type("Seg", &[("closed", Ty::Bool), ("a", pt), ("b", pt)]);
    // fn len2(s: Seg) -> float: dx = s.b.x - s.a.x ...
    let mut f = Function::new("len2", &[("s", seg)], Some(Ty::F64));
    let s = f.param(0);
    let dx = sub(field(field(var(s), 2), 0), field(field(var(s), 1), 0));
    let dy = sub(field(field(var(s), 2), 1), field(field(var(s), 1), 1));
    f.body = vec![ret(add(mul(dx.clone(), dx), mul(dy.clone(), dy)))];
    let len2 = m.add(f);
    // fn moved(s: Seg) -> Seg: var t = s; t.b.y = 10.0; return t  (s unchanged)
    let mut g = Function::new("moved", &[("s", seg)], Some(seg));
    let s = g.param(0);
    let t = g.local("t", seg);
    g.body = vec![set(t, var(s)), assign(place(t, vec![pf(2), pf(1)]), float(10.0)), ret(var(t))];
    m.add(g);
    let mut h = Function::new("main", &[], Some(Ty::F64));
    let p = |x: f64, y: f64| record(pt, vec![float(x), float(y)]);
    h.body = vec![ret(call(len2, vec![record(seg, vec![boolean(false), p(1.0, 1.0), p(4.0, 5.0)])]))];
    m.add(h);
    assert_eq!(both(&m, "main", &[]).unwrap(), Value::F64(25.0));
    let sv = Value::Rec(vec![
        Value::Bool(true),
        Value::Rec(vec![Value::F64(0.0), Value::F64(0.0)]),
        Value::Rec(vec![Value::F64(3.0), Value::F64(4.0)]),
    ]);
    let r = both(&m, "moved", &[sv]).unwrap();
    assert_eq!(
        r,
        Value::Rec(vec![
            Value::Bool(true),
            Value::Rec(vec![Value::F64(0.0), Value::F64(0.0)]),
            Value::Rec(vec![Value::F64(3.0), Value::F64(10.0)])
        ])
    );
}

#[test]
fn lists_copy_on_write() {
    let mut m = Module::new();
    let li = m.list_of(Ty::I64);
    // ys = xs; ys[0] = 99; ys.append(7); return xs + [len(ys)] semantics via a record
    let res = m.record_type("R", &[("xs", li), ("ys", li)]);
    let mut f = Function::new("cow", &[("xs", li)], Some(res));
    let xs = f.param(0);
    let ys = f.local("ys", li);
    f.body = vec![
        set(ys, var(xs)),
        assign(place(ys, vec![pi(int(0))]), int(99)),
        push(place(ys, vec![]), int(7)),
        ret(record(res, vec![var(xs), var(ys)])),
    ];
    m.add(f);
    let r = both(&m, "cow", &[ints(&[1, 2, 3])]).unwrap();
    assert_eq!(r, Value::Rec(vec![ints(&[1, 2, 3]), ints(&[99, 2, 3, 7])]));

    // A callee mutating its parameter copy does not change the caller's list.
    let mut g = Function::new("bump", &[("v", li)], Some(Ty::I64));
    let v = g.param(0);
    g.body = vec![assign(place(v, vec![pi(int(-1))]), int(0)), ret(index(var(v), int(-1)))];
    let bump = m.add(g);
    let mut h = Function::new("caller", &[], Some(li));
    let a = h.local("a", li);
    let z = h.local("z", Ty::I64);
    h.body = vec![set(a, list(li, vec![int(5), int(6)])), set(z, call(bump, vec![var(a)])), push(place(a, vec![]), var(z)), ret(var(a))];
    m.add(h);
    assert_eq!(both(&m, "caller", &[]).unwrap(), ints(&[5, 6, 0]));
}

#[test]
fn nested_places_push_pop() {
    let mut m = Module::new();
    let li = m.list_of(Ty::I64);
    let lli = m.list_of(li);
    // grid = [[0] * 3] * 2; grid[1][2] = 5; grid[0].append(8); x = grid[1].pop(); return grid + [[x]]
    let mut f = Function::new("grid", &[], Some(lli));
    let g = f.local("grid", lli);
    let x = f.local("x", Ty::I64);
    let row = f.local("row", li);
    f.body = vec![
        set(g, list_repeat(lli, list_repeat(li, int(0), int(3)), int(2))),
        assign(place(g, vec![pi(int(1)), pi(int(2))]), int(5)),
        push(place(g, vec![pi(int(0))]), int(8)),
        pop(place(g, vec![pi(int(1))]), Some(x)),
        set(row, list(li, vec![var(x)])),
        push(place(g, vec![]), var(row)),
        ret(var(g)),
    ];
    m.add(f);
    let r = both(&m, "grid", &[]).unwrap();
    assert_eq!(r, Value::List(vec![ints(&[0, 0, 0, 8]), ints(&[0, 0]), ints(&[5])]));

    // Many appends (growth) and pops to empty, then one too many.
    let mut f = Function::new("stack", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let s = f.local("s", li);
    let i = f.local("i", Ty::I64);
    let t = f.local("t", Ty::I64);
    let acc = f.local("acc", Ty::I64);
    f.body = vec![
        set(s, list(li, vec![])),
        for_range(i, int(0), var(n), vec![push(place(s, vec![]), mul(var(i), var(i)))]),
        while_(gt(len(var(s)), int(0)), vec![pop(place(s, vec![]), Some(t)), set(acc, add(var(acc), var(t)))]),
        pop(place(s, vec![]), None).at(42),
        ret(var(acc)),
    ];
    m.add(f);
    let e = both(&m, "stack", &[Value::I64(1000)]).unwrap_err();
    assert_eq!((e.kind, e.line, e.code()), (ErrorKind::EmptyPop, 42, "R212"));
}

#[test]
fn index_errors_name_index_and_length() {
    let mut m = Module::new();
    let li = m.list_of(Ty::I64);
    let mut f = Function::new("get", &[("xs", li), ("i", Ty::I64)], Some(Ty::I64));
    let (xs, i) = (f.param(0), f.param(1));
    f.body = vec![ret(index(var(xs), var(i)).at(3))];
    m.add(f);
    assert_eq!(both(&m, "get", &[ints(&[4, 5, 6]), Value::I64(-1)]).unwrap(), Value::I64(6));
    let e = both(&m, "get", &[ints(&[4, 5, 6]), Value::I64(3)]).unwrap_err();
    assert_eq!((e.kind, e.line, e.code()), (ErrorKind::IndexOutOfRange, 3, "R205"));
    assert_eq!(e.message, "index 3 is out of range for a list of length 3");
    let e = both(&m, "get", &[ints(&[]), Value::I64(-1)]).unwrap_err();
    assert_eq!(e.message, "index -1 is out of range for a list of length 0");
}

#[test]
fn optionals() {
    let mut m = Module::new();
    let oi = m.opt_of(Ty::I64);
    let li = m.list_of(Ty::I64);
    // fn find(xs, v) -> int | None
    let mut f = Function::new("find", &[("xs", li), ("v", Ty::I64)], Some(oi));
    let (xs, v) = (f.param(0), f.param(1));
    let i = f.local("i", Ty::I64);
    f.body = vec![
        for_range(i, int(0), len(var(xs)), vec![if_(eq(index(var(xs), var(i)), var(v)), vec![ret(some(oi, var(i)))], vec![])]),
        ret(none(oi)),
    ];
    let find = m.add(f);
    let mut g = Function::new("use", &[("v", Ty::I64)], Some(Ty::I64));
    let v = g.param(0);
    let r = g.local("r", oi);
    g.body = vec![
        set(r, call(find, vec![list(li, vec![int(7), int(8), int(9)]), var(v)])),
        if_(is_none(var(r)), vec![ret(int(-1))], vec![]),
        ret(unwrap(var(r)).at(9)),
    ];
    m.add(g);
    let mut h = Function::new("force", &[("v", Ty::I64)], Some(Ty::I64));
    let v = h.param(0);
    h.body = vec![ret(unwrap(call(find, vec![list(li, vec![int(1)]), var(v)])).at(11))];
    m.add(h);
    assert_eq!(both(&m, "use", &[Value::I64(9)]).unwrap(), Value::I64(2));
    assert_eq!(both(&m, "use", &[Value::I64(5)]).unwrap(), Value::I64(-1));
    assert_eq!(both(&m, "find", &[ints(&[3]), Value::I64(3)]).unwrap(), Value::Opt(Some(Box::new(Value::I64(0)))));
    let e = both(&m, "force", &[Value::I64(2)]).unwrap_err();
    assert_eq!((e.kind, e.line, e.code()), (ErrorKind::NoneValue, 11, "R215"));
}

#[test]
fn structural_equality() {
    let mut m = Module::new();
    let pt = m.record_type("P", &[("x", Ty::F64), ("n", Ty::I64)]);
    let lp = m.list_of(pt);
    let mut f = Function::new("same", &[("a", lp), ("b", lp)], Some(Ty::Bool));
    let (a, b) = (f.param(0), f.param(1));
    f.body = vec![ret(eq(var(a), var(b)))];
    m.add(f);
    let p = |x: f64, n: i64| Value::Rec(vec![Value::F64(x), Value::I64(n)]);
    let l = |xs: Vec<Value>| Value::List(xs);
    assert_eq!(both(&m, "same", &[l(vec![p(0.0, 1)]), l(vec![p(-0.0, 1)])]).unwrap(), Value::Bool(true));
    assert_eq!(both(&m, "same", &[l(vec![p(0.5, 1)]), l(vec![p(0.5, 2)])]).unwrap(), Value::Bool(false));
    assert_eq!(both(&m, "same", &[l(vec![]), l(vec![p(0.5, 2)])]).unwrap(), Value::Bool(false));
    // int == float is exact: 2**53 + 1 != 2.0**53.
    let mut g = Function::new("mixed", &[("i", Ty::I64), ("x", Ty::F64)], Some(Ty::Bool));
    let (i, x) = (g.param(0), g.param(1));
    g.body = vec![ret(eq(var(i), var(x)))];
    m.add(g);
    assert_eq!(both(&m, "mixed", &[Value::I64((1 << 53) + 1), Value::F64(9007199254740992.0)]).unwrap(), Value::Bool(false));
    assert_eq!(both(&m, "mixed", &[Value::I64(1 << 53), Value::F64(9007199254740992.0)]).unwrap(), Value::Bool(true));
}

// ---- handles ----

#[repr(C)]
struct Str {
    rc: i64,
    s: String,
}

thread_local! {
    static LIVE: Cell<i64> = const { Cell::new(0) };
}

unsafe extern "C" fn str_retain(p: *mut c_void) {
    (*(p as *mut Str)).rc += 1;
}
unsafe extern "C" fn str_release(p: *mut c_void) {
    let s = p as *mut Str;
    (*s).rc -= 1;
    if (*s).rc == 0 {
        drop(Box::from_raw(s));
        LIVE.with(|c| c.set(c.get() - 1));
    }
}
fn new_str(s: String) -> *mut Str {
    LIVE.with(|c| c.set(c.get() + 1));
    Box::into_raw(Box::new(Str { rc: 1, s }))
}
extern "C" fn host_concat(_: *mut RtCtx, a: *mut Str, b: *mut Str) -> *mut Str {
    unsafe { new_str(format!("{}{}", (*a).s, (*b).s)) }
}
extern "C" fn host_len(_: *mut RtCtx, a: *mut Str) -> i64 {
    unsafe { (*a).s.chars().count() as i64 }
}

#[test]
fn handles_are_reference_counted() {
    let mut jit = Jit::new();
    let mut m = Module::new();
    let st = m.handle_type("str");
    let ls = m.list_of(st);
    unsafe {
        jit.register_handle("str", str_retain, str_release);
        jit.register_host("concat", &[st, st], Some(st), host_concat as *const u8);
        jit.register_host("slen", &[st], Some(Ty::I64), host_len as *const u8);
    }
    let concat = m.import_host("concat", &[st, st], Some(st));
    let slen = m.import_host("slen", &[st], Some(Ty::I64));
    let lit = Box::leak(Box::new(Str { rc: 1 << 40, s: "ab".into() })) as *mut Str as u64;
    // s = "ab"; parts = [s] * 3; for i in 0..n: s = s + "ab"; parts.append(s); return len of last + len(parts)
    let mut f = Function::new("build", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let s = f.local("s", st);
    let parts = f.local("parts", ls);
    let i = f.local("i", Ty::I64);
    f.body = vec![
        set(s, static_ptr(st, lit)),
        set(parts, list_repeat(ls, var(s), int(3))),
        for_range(
            i,
            int(0),
            var(n),
            vec![set(s, host(concat, vec![var(s), static_ptr(st, lit)])), push(place(parts, vec![]), var(s))],
        ),
        ret(add(host(slen, vec![index(var(parts), int(-1))]), len(var(parts)))),
    ];
    m.add(f);
    let code = jit.compile(&m).unwrap();
    assert_eq!(code.call_i64("build", &[10]).unwrap(), 22 + 13);
    assert_eq!(LIVE.with(|c| c.get()), 0, "every string the JIT made was freed");
    assert_eq!(unsafe { (*(lit as *const Str)).rc }, 1 << 40, "static handle count restored");

    // A handle local must be assigned before it is read.
    let mut m2 = m.clone();
    let mut g = Function::new("bad", &[], Some(Ty::I64));
    let s = g.local("s", st);
    g.body = vec![ret(host(slen, vec![var(s).at(4)]).at(4))];
    m2.add(g);
    match jit.compile(&m2) {
        Err(JitError::Verify { line: 4, msg, .. }) => assert!(msg.contains("before it is assigned"), "{msg}"),
        other => panic!("{:?}", other.err()),
    }
    // Handles cannot be compared with ==.
    let mut m3 = m.clone();
    let mut g = Function::new("cmp", &[("a", st), ("b", st)], Some(Ty::Bool));
    let (a, b) = (g.param(0), g.param(1));
    g.body = vec![ret(eq(var(a), var(b)))];
    m3.add(g);
    assert!(matches!(jit.compile(&m3), Err(JitError::Verify { .. })));
    // Unregistered handle type.
    assert!(matches!(Jit::new().compile(&m), Err(JitError::UnknownHandle(_))));
}

// ---- tensors ----

unsafe extern "C" fn drop_desc(p: *mut TensorDesc) {
    DROPS.with(|c| c.set(c.get() + 1));
    let _ = p;
}

thread_local! {
    static DROPS: Cell<i64> = const { Cell::new(0) };
}

#[test]
fn tensor_descriptors() {
    // A 2x3 f32 tensor viewed transposed as 3x2.
    let data: Vec<f32> = vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let shape = [3i64, 2];
    let strides = [1i64, 3];
    let mut desc = TensorDesc {
        rc: 1,
        dtype: DType::F32 as u32,
        rank: 2,
        data: data.as_ptr() as *mut u8,
        shape: shape.as_ptr(),
        strides: strides.as_ptr(),
        drop: Some(drop_desc),
        owner: std::ptr::null_mut(),
    };
    let tt = Ty::Tensor(DType::F32, 2);
    let mut m = Module::new();
    // fn total(t) -> float: s = 0.0; for i in range(t.shape[0]): for j in range(t.shape[-1]): s += t[i, j] * (i + 1)
    let mut f = Function::new("total", &[("t", tt)], Some(Ty::F64));
    let t = f.param(0);
    let s = f.local("s", Ty::F64);
    let i = f.local("i", Ty::I64);
    let j = f.local("j", Ty::I64);
    let u = f.local("u", tt);
    f.body = vec![
        set(u, var(t)),
        for_range(
            i,
            int(0),
            tensor_dim(var(u), int(0)),
            vec![for_range(
                j,
                int(0),
                tensor_dim(var(t), int(-1)),
                vec![set(s, add(var(s), mul(tensor_get(var(t), vec![var(i), var(j)]), to_float(add(var(i), int(1))))))],
            )],
        ),
        ret(var(s)),
    ];
    m.add(f);
    let mut g = Function::new("at", &[("t", tt), ("i", Ty::I64), ("j", Ty::I64)], Some(Ty::F64));
    let (t, i, j) = (g.param(0), g.param(1), g.param(2));
    g.body = vec![ret(tensor_get(var(t), vec![var(i), var(j)]).at(5))];
    m.add(g);
    let p = &mut desc as *mut TensorDesc as usize;
    // transposed rows: [1,4], [2,5], [3,6] -> 5*1 + 7*2 + 9*3
    assert_eq!(both(&m, "total", &[Value::Tensor(p)]).unwrap(), Value::F64(46.0));
    assert_eq!(both(&m, "at", &[Value::Tensor(p), Value::I64(-1), Value::I64(0)]).unwrap(), Value::F64(3.0));
    assert_eq!(desc.rc, 1, "tensor count restored after calls");
    assert_eq!(DROPS.with(|c| c.get()), 0);
    // (A fault leaks the references of the unwound frames: here one tensor reference.)
    let e = both(&m, "at", &[Value::Tensor(p), Value::I64(0), Value::I64(2)]).unwrap_err();
    assert_eq!((e.kind, e.line), (ErrorKind::IndexOutOfRange, 5));
    assert_eq!(e.message, "index 2 is out of range for axis 1 with size 2");
    // A wrong rank at the boundary is rejected.
    let code = Jit::new().compile(&m).unwrap();
    unsafe { (*(p as *mut TensorDesc)).rank = 1 };
    assert!(matches!(code.call("total", &[Value::Tensor(p)]), Err(CallError::BadArguments(_))));
    drop(desc);
}

#[test]
fn verifier_rules() {
    let jit = Jit::new();
    // A record holding itself inline is rejected; through a list it is fine.
    let mut m = Module::new();
    let me = Ty::Rec(RecId(0));
    let lm = m.list_of(me);
    m.record_type("Node", &[("v", Ty::I64), ("kids", lm)]);
    let mut f = Function::new("leaf", &[("v", Ty::I64)], Some(me));
    let v = f.param(0);
    f.body = vec![ret(record(me, vec![var(v), list(lm, vec![])]))];
    m.add(f);
    let mut g = Function::new("tree", &[], Some(Ty::I64));
    let n = g.local("n", me);
    let c = g.local("c", me);
    g.body = vec![
        set(n, call(FuncId(0), vec![int(1)])),
        push(place(n, vec![pf(1)]), call(FuncId(0), vec![int(2)])),
        push(place(n, vec![pf(1), pi(int(0)), pf(1)]), call(FuncId(0), vec![int(3)])),
        // n = n.kids.pop(): the popped child replaces its parent.
        pop(place(n, vec![pf(1)]), Some(c)),
        set(n, var(c)),
        ret(add(field(var(n), 0), field(index(field(var(n), 1), int(0)), 0))),
    ];
    m.add(g);
    assert_eq!(both(&m, "tree", &[]).unwrap(), Value::I64(5));

    let mut bad = Module::new();
    let me = Ty::Rec(RecId(0));
    let om = bad.opt_of(me);
    bad.record_type("Loop", &[("next", om)]);
    assert!(matches!(jit.compile(&bad), Err(JitError::Verify { .. })));

    // NaN constants are rejected; inf is fine.
    let mut m = Module::new();
    let mut f = Function::new("f", &[], Some(Ty::F64));
    f.body = vec![ret(float(f64::NAN))];
    m.add(f);
    assert!(matches!(jit.compile(&m), Err(JitError::Verify { .. })));
    let mut m = Module::new();
    let mut f = Function::new("f", &[], Some(Ty::F64));
    f.body = vec![ret(add(float(f64::INFINITY), float(1.0)))];
    m.add(f);
    assert_eq!(jit.compile(&m).unwrap().call_f64("f", &[]).unwrap(), f64::INFINITY);

    // Python's i64 `**` with a negative exponent is not an int.
    let mut m = Module::new();
    let mut f = Function::new("p", &[("a", Ty::I64), ("b", Ty::I64)], Some(Ty::I64));
    let (a, b) = (f.param(0), f.param(1));
    f.body = vec![ret(pow(var(a), var(b)))];
    m.add(f);
    assert_eq!(both(&m, "p", &[Value::I64(-3), Value::I64(3)]).unwrap(), Value::I64(-27));
    assert_eq!(both(&m, "p", &[Value::I64(2), Value::I64(-1)]).unwrap_err().kind, ErrorKind::IntPowNegative);
}

#[test]
fn print_is_python_repr() {
    let mut m = Module::new();
    let pf = m.import_host("print_f64", &[Ty::F64], None);
    let mut f = Function::new("main", &[], None);
    f.body = [1e16, 1e-5, 0.1 + 0.2, -0.0, f64::INFINITY, 2.5, 141140488938.078125]
        .iter()
        .map(|x| expr(host(pf, vec![float(*x)])))
        .collect();
    m.add(f);
    let code = Jit::new().compile(&m).unwrap();
    let mut opts = CallOptions::capture();
    code.call_with("main", &[], &mut opts).unwrap();
    assert_eq!(opts.output, ["1e+16", "1e-05", "0.30000000000000004", "-0.0", "inf", "2.5", "141140488938.07812"]);
}
