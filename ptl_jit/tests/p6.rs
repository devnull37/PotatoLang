use ptl_jit::{ir::{*, build::*}, Jit, RtCtx, CallError, ErrorKind};
use std::{alloc::{GlobalAlloc, Layout, System}, cell::Cell};

struct Counted;
thread_local! {
    static ACTIVE: Cell<bool> = const { Cell::new(false) };
    static ALLOCS: Cell<usize> = const { Cell::new(0) };
}
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if ACTIVE.try_with(Cell::get).unwrap_or(false) { ALLOCS.with(|n| n.set(n.get() + 1)); }
        System.alloc(layout)
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if ACTIVE.try_with(Cell::get).unwrap_or(false) { ALLOCS.with(|n| n.set(n.get() + 1)); }
        System.alloc_zeroed(layout)
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        if ACTIVE.try_with(Cell::get).unwrap_or(false) { ALLOCS.with(|n| n.set(n.get() + 1)); }
        System.realloc(ptr, layout, size)
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) { System.dealloc(ptr, layout) }
}
#[global_allocator] static ALLOCATOR: Counted = Counted;
extern "C" fn begin(_: *mut RtCtx) { ALLOCS.with(|n| n.set(0)); ACTIVE.with(|n| n.set(true)); }
extern "C" fn end(_: *mut RtCtx) -> i64 { ACTIVE.with(|n| n.set(false)); ALLOCS.with(Cell::get) as i64 }

#[test]
fn points_records_tuples_and_ranges_allocate_nothing_in_the_hot_loop() {
    let mut m = Module::new();
    let point = m.record_type("Point", &[("x", Ty::I64), ("y", Ty::I64)]);
    let pair = m.record_type("$tuple", &[("0", Ty::I64), ("1", Ty::I64)]);
    let begin_id = m.import_host("begin", &[], None);
    let end_id = m.import_host("end", &[], Some(Ty::I64));
    let mut f = Function::new("points", &[("n", Ty::I64)], Some(Ty::I64));
    let n = f.param(0);
    let i = f.local("i", Ty::I64);
    let p = f.local("point", point);
    let t = f.local("pair", pair);
    let total = f.local("total", Ty::I64);
    f.body = vec![expr(host(begin_id, vec![])), for_range(i, int(0), var(n), vec![
        set(p, record(point, vec![var(i), mul(var(i), int(2))])),
        set(t, record(pair, vec![field(var(p), 0), field(var(p), 1)])),
        set(total, add(var(total), add(field(var(t), 0), field(var(t), 1)))),
    ]), expr(host(end_id, vec![])), ret(var(total))];
    m.add(f);
    let mut jit = Jit::new();
    unsafe {
        jit.register_host("begin", &[], None, begin as *const u8);
        jit.register_host("end", &[], Some(Ty::I64), end as *const u8);
    }
    let code = jit.compile(&m).unwrap();
    assert_eq!(code.call_i64("points", &[10_000_000]).unwrap(), 149_999_985_000_000);
    assert_eq!(ALLOCS.with(Cell::get), 0);
}

fn line(e: &mut Expr, at: u32) {
    e.line = at;
    match &mut e.kind {
        ExprKind::Unary(_, a) => line(a, at),
        ExprKind::Binary(_, a, b) => { line(a, at); line(b, at); }
        _ => {}
    }
}
#[test]
fn overflow_cancellation_still_traps() {
    let mut m = Module::new();
    let mut f = Function::new("overflow", &[("x", Ty::I64)], Some(Ty::I64));
    let mut value = sub(add(var(f.param(0)), int(1)), int(1));
    line(&mut value, 8);
    f.body = vec![ret(value)];
    m.add(f);
    let mut f = Function::new("staged", &[("x", Ty::I64)], Some(Ty::I64));
    let temp = f.local("$tmp", Ty::I64);
    let mut first = add(var(f.param(0)), int(1)); line(&mut first, 8);
    let mut last = sub(var(temp), int(1)); line(&mut last, 8);
    f.body = vec![set(temp, first).at(8), ret(last).at(8)];
    m.add(f);
    let code = Jit::new().compile(&m).unwrap();
    assert_eq!(code.call_i64("overflow", &[41]).unwrap(), 41);
    let Err(CallError::Runtime(error)) = code.call_i64("overflow", &[i64::MAX]) else { panic!("missing overflow"); };
    assert_eq!((error.kind, error.line), (ErrorKind::IntOverflow, 8));
    assert_eq!(code.call_i64("staged", &[41]).unwrap(), 41);
    assert!(matches!(code.call_i64("staged", &[i64::MAX]), Err(CallError::Runtime(e)) if e.kind == ErrorKind::IntOverflow && e.line == 8));
}

#[test]
fn bounds_proofs_require_unchanged_lists_and_indices() {
    let mut m = Module::new();
    let list = m.list_of(Ty::I64);
    let mut f = Function::new("sum", &[("xs", list)], Some(Ty::I64));
    let xs = f.param(0);
    let i = f.local("i", Ty::I64);
    let total = f.local("total", Ty::I64);
    f.body = vec![for_range(i, int(0), len(var(xs)), vec![set(total, add(var(total), index(var(xs), var(i))))]), ret(var(total))];
    m.add(f);
    let mut f = Function::new("bad", &[("xs", list)], Some(Ty::I64));
    let xs = f.param(0);
    let i = f.local("i", Ty::I64);
    let total = f.local("total", Ty::I64);
    f.body = vec![for_range(i, int(0), len(var(xs)), vec![set(i, int(99)), set(total, index(var(xs), var(i)).at(9))]), ret(var(total))];
    m.add(f);
    let code = Jit::new().compile(&m).unwrap();
    let values = vec![Value::I64(3), Value::I64(5)];
    assert_eq!(code.call("sum", &[Value::List(values.clone())]).unwrap(), Value::I64(8));
    assert!(matches!(code.call("bad", &[Value::List(values)]), Err(CallError::Runtime(e)) if e.kind == ErrorKind::IndexOutOfRange));
}
