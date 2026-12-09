//! Differential testing: random well-typed IR programs run on the JIT and on the reference
//! interpreter must produce the same value (bit-exact), the same error (kind, line, function,
//! message) and the same printed output. After every successful JIT call no list block, mock
//! handle or tensor reference may be leaked.
//!
//! Programs use the whole IR v2: Yukon numerics, records (one holding a list), lists of
//! scalars/records/lists, optionals, a mock handle type with host functions, tensor
//! descriptors (static views), places (`q.xs[i] = v`, `ll[i][j] = v`), `append` and `pop`.
//!
//! `PTL_JIT_FUZZ_N` sets the number of programs (default 3000), `PTL_JIT_FUZZ_SEED` the seed.

use std::cell::Cell;
use std::ffi::c_void;

use ptl_jit::abi::{live_lists, TensorDesc};
use ptl_jit::ir::build::*;
use ptl_jit::ir::*;
use ptl_jit::{refinterp, CallError, CallOptions, Jit, OptLevel, RtCtx};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        // xorshift64*
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545F4914F6CDD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
    fn pick<T: Copy>(&mut self, xs: &[T]) -> T {
        xs[self.below(xs.len() as u64) as usize]
    }
}

// ---- the mock handle type: an immutable boxed i64 with a reference count ----

#[repr(C)]
struct MockH {
    rc: i64,
    val: i64,
}

thread_local! {
    static LIVE_H: Cell<i64> = const { Cell::new(0) };
}

fn new_h(val: i64, counted: bool) -> *mut MockH {
    if counted {
        LIVE_H.with(|c| c.set(c.get() + 1));
    }
    Box::into_raw(Box::new(MockH { rc: if counted { 1 } else { 1 << 40 }, val }))
}

unsafe extern "C" fn h_retain(p: *mut c_void) {
    (*(p as *mut MockH)).rc += 1;
}
unsafe extern "C" fn h_release(p: *mut c_void) {
    let h = p as *mut MockH;
    (*h).rc -= 1;
    if (*h).rc == 0 {
        drop(Box::from_raw(h));
        LIVE_H.with(|c| c.set(c.get() - 1));
    }
}
fn h_val(p: usize) -> i64 {
    unsafe { (*(p as *const MockH)).val }
}
fn cat_val(a: i64, b: i64) -> Result<i64, String> {
    let v = a.wrapping_mul(31).wrapping_add(b);
    if v.rem_euclid(7) == 0 {
        Err(format!("h_cat refuses {v}"))
    } else {
        Ok(v)
    }
}
extern "C" fn host_h_new(_: *mut RtCtx, v: i64) -> *mut MockH {
    new_h(v, true)
}
extern "C" fn host_h_get(_: *mut RtCtx, h: *mut MockH) -> i64 {
    unsafe { (*h).val }
}
extern "C" fn host_h_cat(ctx: *mut RtCtx, a: *mut MockH, b: *mut MockH) -> *mut MockH {
    match cat_val(unsafe { (*a).val }, unsafe { (*b).val }) {
        Ok(v) => new_h(v, true),
        Err(msg) => {
            unsafe { (*ctx).raise(msg) };
            std::ptr::null_mut()
        }
    }
}

fn ref_hosts(name: &str, args: &[Value]) -> Option<Result<Value, String>> {
    Some(match (name, args) {
        ("h_new", [Value::I64(v)]) => Ok(Value::Handle(new_h(*v, false) as usize)),
        ("h_get", [Value::Handle(p)]) => Ok(Value::I64(h_val(*p))),
        ("h_cat", [Value::Handle(a), Value::Handle(b)]) => cat_val(h_val(*a), h_val(*b)).map(|v| Value::Handle(new_h(v, false) as usize)),
        _ => return None,
    })
}

fn make_jit(level: OptLevel) -> Jit {
    let mut jit = Jit::new().with_opt_level(level);
    let h = Ty::Handle(HandleTy(0));
    unsafe {
        jit.register_handle("hstr", h_retain, h_release);
        jit.register_host("h_new", &[Ty::I64], Some(h), host_h_new as *const u8);
        jit.register_host("h_get", &[h], Some(Ty::I64), host_h_get as *const u8);
        jit.register_host("h_cat", &[h, h], Some(h), host_h_cat as *const u8);
    }
    jit
}

// ---- static values: immortal handles and tensor views ----

struct Statics {
    handles: Vec<usize>,
    /// (descriptor, type)
    tensors: Vec<(usize, Ty)>,
}

fn leak<T>(v: Vec<T>) -> *mut T {
    Box::leak(v.into_boxed_slice()).as_mut_ptr()
}

fn tensor(dtype: DType, rank: u8, data: *mut u8, shape: Vec<i64>, strides: Vec<i64>) -> (usize, Ty) {
    let d = Box::new(TensorDesc {
        rc: 1 << 40,
        dtype: dtype as u32,
        rank: rank as u32,
        data,
        shape: leak(shape),
        strides: leak(strides),
        drop: None,
        owner: std::ptr::null_mut(),
    });
    (Box::into_raw(d) as usize, Ty::Tensor(dtype, rank))
}

fn statics() -> Statics {
    let handles = vec![new_h(3, false) as usize, new_h(-40, false) as usize, new_h(1 << 50, false) as usize];
    // f64 2x3 contiguous, with an inf.
    let f = leak(vec![1.5f64, -2.0, 0.25, f64::INFINITY, 1e300, -0.0]) as *mut u8;
    // i32 view of 4 elements with stride 2 over 8.
    let i = leak(vec![5i32, 99, -7, 99, i32::MAX, 99, i32::MIN, 99]) as *mut u8;
    // f32 transposed 3x2 view of a 2x3 buffer.
    let g = leak(vec![0.5f32, 1e30, -3.0, 7.0, 0.1, 2.0]) as *mut u8;
    let tensors = vec![
        tensor(DType::F64, 2, f, vec![2, 3], vec![3, 1]),
        tensor(DType::I32, 1, i, vec![4], vec![2]),
        tensor(DType::F32, 2, g, vec![3, 2], vec![1, 3]),
    ];
    Statics { handles, tensors }
}

// ---- the type universe ----

#[derive(Clone)]
struct Univ {
    p: Ty,
    q: Ty,
    li: Ty,
    lf: Ty,
    lb: Ty,
    lp: Ty,
    lli: Ty,
    oi: Ty,
    op: Ty,
    oli: Ty,
    h: Ty,
    lq: Ty,
    loi: Ty,
    all: Vec<Ty>,
}

fn universe(m: &mut Module, st: &Statics) -> Univ {
    let h = m.handle_type("hstr");
    let p = m.record_type("P", &[("x", Ty::F64), ("n", Ty::I64)]);
    let li = m.list_of(Ty::I64);
    // `ok` first: element memory must align the f64 after it.
    let q = m.record_type("Q", &[("ok", Ty::Bool), ("p", p), ("xs", li)]);
    let lf = m.list_of(Ty::F64);
    let lb = m.list_of(Ty::Bool);
    let lp = m.list_of(p);
    let lli = m.list_of(li);
    let oi = m.opt_of(Ty::I64);
    let op = m.opt_of(p);
    let oli = m.opt_of(li);
    let lq = m.list_of(q);
    let loi = m.list_of(oi);
    let mut all = vec![Ty::I64, Ty::F64, Ty::Bool, Ty::I64, Ty::F64, Ty::Bool, p, q, li, lf, lb, lp, lli, oi, op, oli, h, lq, loi];
    all.extend(st.tensors.iter().map(|t| t.1));
    Univ { p, q, li, lf, lb, lp, lli, oi, op, oli, h, lq, loi, all }
}

const TYS: [Ty; 3] = [Ty::I64, Ty::F64, Ty::Bool];

struct Gen<'a> {
    rng: &'a mut Rng,
    u: Univ,
    st: &'a Statics,
    m: &'a Module,
    /// Signatures of the functions this one may call (all earlier ones: no recursion).
    callees: Vec<(FuncId, Vec<Ty>, Option<Ty>)>,
    prints: [HostId; 3],
    hosts: [HostId; 3],
    line: u32,
    /// Locals that loop scaffolding owns (never assigned by random statements).
    reserved: Vec<LocalId>,
    /// Locals that may be read (reference-counted locals become readable once assigned).
    ready: Vec<bool>,
    loop_depth: usize,
}

impl<'a> Gen<'a> {
    fn line(&mut self) -> u32 {
        self.line += 1;
        self.line
    }

    fn locals_of(&self, f: &Function, t: Ty) -> Vec<LocalId> {
        (0..f.locals.len() as u32)
            .map(LocalId)
            .filter(|l| f.locals[l.0 as usize].ty == t && self.ready.get(l.0 as usize).copied().unwrap_or(false))
            .collect()
    }

    fn int_const(&mut self) -> i64 {
        match self.rng.below(20) {
            0 => i64::MAX,
            1 => i64::MIN,
            2 => i64::MAX / 2 + self.rng.below(3) as i64,
            3 => -(1 << 32) + self.rng.below(5) as i64,
            4 => 3_037_000_499 + self.rng.below(3) as i64, // ~sqrt(MAX)
            5 => -1,
            6 => 0,
            7 => (1 << 53) + self.rng.below(3) as i64,
            _ => self.rng.below(41) as i64 - 20,
        }
    }

    fn float_const(&mut self) -> f64 {
        match self.rng.below(20) {
            0 => 1e300,
            1 => -1e300,
            2 => -0.0,
            3 => 0.0,
            4 => 1e-300,
            5 => 9.3e18,
            6 => 0.1,
            7 => f64::INFINITY,
            8 => f64::NEG_INFINITY,
            9 => 2.5,
            10 => 9007199254740992.0,
            11 => self.rng.pick(&[9.223372036854775808e18, -9.223372036854775808e18, 9007199254740994.0]),
            _ => (self.rng.below(2001) as f64 - 1000.0) / 8.0,
        }
    }

    fn small_index(&mut self, f: &Function) -> Expr {
        if self.rng.chance(80) {
            int(self.rng.pick(&[0, 0, 0, 0, -1, -1, 1, 1, 2, -2, 3, -4]))
        } else {
            let l = self.line();
            rem(self.expr(f, Ty::I64, 1), int(5)).at(l)
        }
    }

    fn count(&mut self, f: &Function) -> Expr {
        if self.rng.chance(60) {
            int(self.rng.below(5) as i64)
        } else {
            let l = self.line();
            rem(self.expr(f, Ty::I64, 1), int(4)).at(l)
        }
    }

    fn tensors_of(&self, t: Ty) -> Vec<usize> {
        self.st.tensors.iter().filter(|x| x.1 == t).map(|x| x.0).collect()
    }

    /// A leaf of type `t` that does not read unassigned locals.
    fn leaf(&mut self, f: &Function, t: Ty) -> Expr {
        let locs = self.locals_of(f, t);
        if !locs.is_empty() && self.rng.chance(60) {
            return var(self.rng.pick(&locs));
        }
        let u = self.u.clone();
        match t {
            Ty::I64 => int(self.int_const()),
            Ty::F64 => float(self.float_const()),
            Ty::Bool => boolean(self.rng.chance(50)),
            _ if t == u.p => record(u.p, vec![float(self.float_const()), int(self.int_const())]),
            _ if t == u.q => {
                let p = self.leaf(f, u.p);
                let xs = self.leaf(f, u.li);
                record(u.q, vec![boolean(self.rng.chance(50)), p, xs])
            }
            Ty::List(e) => {
                let el = self.m.ty(e);
                let n = if self.rng.chance(15) { 0 } else { self.rng.below(3) as usize + 1 };
                let items = (0..n).map(|_| self.leaf(f, el)).collect();
                list(t, items)
            }
            Ty::Opt(e) => {
                if self.rng.chance(40) {
                    none(t)
                } else {
                    let el = self.m.ty(e);
                    some(t, self.leaf(f, el))
                }
            }
            Ty::Handle(_) => {
                if self.rng.chance(50) {
                    static_ptr(t, self.rng.pick(&self.st.handles) as u64)
                } else {
                    host(self.hosts[0], vec![int(self.int_const())])
                }
            }
            Ty::Tensor(..) => {
                let ts = self.tensors_of(t);
                static_ptr(t, self.rng.pick(&ts) as u64)
            }
            _ => unreachable!(),
        }
    }

    fn expr(&mut self, f: &Function, t: Ty, depth: u32) -> Expr {
        // Half the time share the parent's line, like a real one-line expression (this
        // exercises the JIT's deferred float checks, which only apply within one line).
        let line = if self.rng.chance(50) { self.line } else { self.line() };
        let e = if depth == 0 || self.rng.chance(25) { self.leaf(f, t) } else { self.node(f, t, depth - 1) };
        e.at(line)
    }

    fn node(&mut self, f: &Function, t: Ty, d: u32) -> Expr {
        let u = self.u.clone();
        // Calls to earlier functions returning t.
        let cands: Vec<_> = self.callees.iter().filter(|c| c.2 == Some(t)).cloned().collect();
        if !cands.is_empty() && self.rng.chance(10) {
            let (id, params, _) = cands[self.rng.below(cands.len() as u64) as usize].clone();
            let args = params.iter().map(|p| self.expr(f, *p, d.min(1))).collect();
            return call(id, args);
        }
        if self.rng.chance(6) {
            let c = self.expr(f, Ty::Bool, d.min(1));
            return cond(c, self.expr(f, t, d), self.expr(f, t, d));
        }
        match t {
            Ty::I64 => match self.rng.below(24) {
                0 => un(self.rng.pick(&[UnOp::Neg, UnOp::Abs, UnOp::BitNot]), self.expr(f, Ty::I64, d)),
                1 => un(self.rng.pick(&[UnOp::FloatToInt, UnOp::Round]), self.expr(f, Ty::F64, d)),
                2 => {
                    let lt = self.rng.pick(&[u.li, u.lf, u.lb, u.lp, u.lli, u.lq, u.loi]);
                    len(self.expr(f, lt, d))
                }
                3 => {
                    let i = self.small_index(f);
                    index(self.expr(f, u.li, d), i)
                }
                4 => field(self.expr(f, u.p, d), 1),
                5 => unwrap(self.expr(f, u.oi, d)),
                6 => host(self.hosts[1], vec![self.expr(f, u.h, d)]),
                7 => {
                    let (_, tt) = self.st.tensors[self.rng.below(self.st.tensors.len() as u64) as usize];
                    let ax = int(self.rng.below(5) as i64 - 2);
                    tensor_dim(self.expr(f, tt, d), ax)
                }
                8 => {
                    let tt = self.st.tensors[1].1;
                    let i = self.small_index(f);
                    tensor_get(self.expr(f, tt, d), vec![i])
                }
                9 => {
                    let b = int(self.rng.below(5) as i64 - 1);
                    let b = if self.rng.chance(80) { b } else { self.expr(f, Ty::I64, d) };
                    pow(self.expr(f, Ty::I64, d), b)
                }
                10 | 11 => {
                    let op = self.rng.pick(&[BinOp::BitAnd, BinOp::BitOr, BinOp::BitXor, BinOp::Shl, BinOp::Shr]);
                    let a = self.expr(f, Ty::I64, d);
                    let b = if matches!(op, BinOp::Shl | BinOp::Shr) && self.rng.chance(70) {
                        int(self.rng.below(70) as i64 - 3)
                    } else {
                        self.expr(f, Ty::I64, d)
                    };
                    bin(op, a, b)
                }
                _ => {
                    let op = self.rng.pick(&[
                        BinOp::Add,
                        BinOp::Sub,
                        BinOp::Mul,
                        BinOp::FloorDiv,
                        BinOp::Mod,
                        BinOp::Min,
                        BinOp::Max,
                        BinOp::Add,
                        BinOp::Mul,
                    ]);
                    let a = self.expr(f, Ty::I64, d);
                    let b = if matches!(op, BinOp::FloorDiv | BinOp::Mod) && self.rng.chance(60) {
                        // Mostly non-zero constant divisors (the JIT's fast path), incl. -1.
                        int(self.rng.pick(&[1, -1, 2, 3, -7, 10, 1 << 40, i64::MIN]))
                    } else {
                        self.expr(f, Ty::I64, d)
                    };
                    bin(op, a, b)
                }
            },
            Ty::F64 => match self.rng.below(16) {
                0 | 1 => {
                    let op = self.rng.pick(&[
                        UnOp::Neg,
                        UnOp::Abs,
                        UnOp::Sqrt,
                        UnOp::Floor,
                        UnOp::Ceil,
                        UnOp::Sin,
                        UnOp::Cos,
                        UnOp::Tan,
                        UnOp::Exp,
                        UnOp::Ln,
                        UnOp::Log2,
                        UnOp::Log10,
                    ]);
                    un(op, self.expr(f, Ty::F64, d))
                }
                2 => un(UnOp::IntToFloat, self.expr(f, Ty::I64, d)),
                3 => div(self.expr(f, Ty::I64, d), self.expr(f, Ty::I64, d)),
                4 => field(self.expr(f, u.p, d), 0),
                5 => {
                    let i = self.small_index(f);
                    index(self.expr(f, u.lf, d), i)
                }
                6 => {
                    let k = self.rng.below(2) as usize * 2;
                    let tt = self.st.tensors[k].1;
                    let (i, j) = (self.small_index(f), self.small_index(f));
                    tensor_get(self.expr(f, tt, d), vec![i, j])
                }
                _ => {
                    let op = self.rng.pick(&[
                        BinOp::Add,
                        BinOp::Sub,
                        BinOp::Mul,
                        BinOp::Div,
                        BinOp::FloorDiv,
                        BinOp::Mod,
                        BinOp::Pow,
                        BinOp::Min,
                        BinOp::Max,
                        BinOp::Atan2,
                        BinOp::Hypot,
                        BinOp::Add,
                        BinOp::Mul,
                    ]);
                    bin(op, self.expr(f, Ty::F64, d), self.expr(f, Ty::F64, d))
                }
            },
            Ty::Bool => match self.rng.below(12) {
                0 => not(self.expr(f, Ty::Bool, d)),
                1 | 2 => {
                    let op = self.rng.pick(&[BinOp::And, BinOp::Or]);
                    bin(op, self.expr(f, Ty::Bool, d), self.expr(f, Ty::Bool, d))
                }
                3 => {
                    let ot = self.rng.pick(&[u.p, u.q, u.li, u.lp, u.lli, u.oi, u.op, u.oli, u.lb, u.lf, u.lq, u.loi]);
                    let op = self.rng.pick(&[BinOp::Eq, BinOp::Ne]);
                    bin(op, self.expr(f, ot, d), self.expr(f, ot, d))
                }
                4 => {
                    let ot = self.rng.pick(&[u.oi, u.op, u.oli]);
                    is_none(self.expr(f, ot, d))
                }
                5 => {
                    let i = self.small_index(f);
                    index(self.expr(f, u.lb, d), i)
                }
                6 => field(self.expr(f, u.q, d), 0),
                7 => {
                    // Exact int/float comparison where converting the int would round.
                    let i = self.rng.pick(&[1 << 53, (1 << 53) + 1, -(1 << 53) - 1, i64::MAX, i64::MIN, i64::MAX - 1]);
                    let x = self.rng.pick(&[9007199254740992.0, -9007199254740992.0, 9.223372036854775808e18, -9.223372036854775808e18]);
                    let op = self.rng.pick(&[BinOp::Eq, BinOp::Ne, BinOp::Lt, BinOp::Le, BinOp::Gt, BinOp::Ge]);
                    let (a, b) = if self.rng.chance(50) { (int(i), self.expr(f, Ty::F64, d)) } else { (self.expr(f, Ty::I64, d), float(x)) };
                    if self.rng.chance(50) {
                        bin(op, a, b)
                    } else {
                        bin(op, b, a)
                    }
                }
                _ => {
                    let ta = self.rng.pick(&TYS);
                    let tb = if ta == Ty::Bool { Ty::Bool } else { self.rng.pick(&[Ty::I64, Ty::F64]) };
                    let op = if ta == Ty::Bool {
                        self.rng.pick(&[BinOp::Eq, BinOp::Ne])
                    } else {
                        self.rng.pick(&[BinOp::Eq, BinOp::Ne, BinOp::Lt, BinOp::Le, BinOp::Gt, BinOp::Ge])
                    };
                    bin(op, self.expr(f, ta, d), self.expr(f, tb, d))
                }
            },
            _ if t == u.p => match self.rng.below(5) {
                0 => field(self.expr(f, u.q, d), 1),
                1 => {
                    let i = self.small_index(f);
                    index(self.expr(f, u.lp, d), i)
                }
                2 => unwrap(self.expr(f, u.op, d)),
                _ => record(u.p, vec![self.expr(f, Ty::F64, d), self.expr(f, Ty::I64, d)]),
            },
            _ if t == u.q => match self.rng.below(4) {
                0 => {
                    let i = self.small_index(f);
                    index(self.expr(f, u.lq, d), i)
                }
                _ => record(u.q, vec![self.expr(f, Ty::Bool, d), self.expr(f, u.p, d), self.expr(f, u.li, d)]),
            },
            Ty::List(e) => {
                let el = self.m.ty(e);
                match self.rng.below(6) {
                    0 if t == u.li => field(self.expr(f, u.q, d), 2),
                    1 if t == u.li => {
                        let i = self.small_index(f);
                        index(self.expr(f, u.lli, d), i)
                    }
                    2 if t == u.li => unwrap(self.expr(f, u.oli, d)),
                    3 => {
                        let c = self.count(f);
                        list_repeat(t, self.expr(f, el, d), c)
                    }
                    _ => {
                        let n = if self.rng.chance(15) { 0 } else { self.rng.below(4) as usize + 1 };
                        let items = (0..n).map(|_| self.expr(f, el, d)).collect();
                        list(t, items)
                    }
                }
            }
            Ty::Opt(e) => {
                let el = self.m.ty(e);
                if t == u.oi && self.rng.chance(30) {
                    let i = self.small_index(f);
                    index(self.expr(f, u.loi, d), i)
                } else if self.rng.chance(30) {
                    none(t)
                } else {
                    some(t, self.expr(f, el, d))
                }
            }
            Ty::Handle(_) => match self.rng.below(3) {
                0 => host(self.hosts[2], vec![self.expr(f, t, d), self.expr(f, t, d)]),
                _ => host(self.hosts[0], vec![self.expr(f, Ty::I64, d)]),
            },
            _ => self.leaf(f, t),
        }
    }

    /// A random place (a local plus a path of up to 3 steps) whose type satisfies `want`.
    fn place(&mut self, f: &Function, want: &dyn Fn(Ty) -> bool) -> Option<(Place, Ty)> {
        let cands: Vec<LocalId> = (0..f.locals.len() as u32)
            .map(LocalId)
            .filter(|l| !self.reserved.contains(l) && self.ready[l.0 as usize])
            .collect();
        for _ in 0..8 {
            let l = self.rng.pick(&cands);
            let mut t = f.locals[l.0 as usize].ty;
            let mut path = Vec::new();
            for _ in 0..3 {
                if want(t) && self.rng.chance(50) {
                    break;
                }
                match t {
                    Ty::Rec(r) => {
                        let n = self.m.record(r).fields.len() as u64;
                        let i = self.rng.below(n) as u32;
                        path.push(pf(i));
                        t = self.m.fields(t)[i as usize];
                    }
                    Ty::List(e) => {
                        let i = self.small_index(f);
                        path.push(pi(i));
                        t = self.m.ty(e);
                    }
                    _ => break,
                }
            }
            if want(t) {
                return Some((place(l, path), t));
            }
        }
        None
    }

    fn block(&mut self, f: &mut Function, depth: u32, n: usize) -> Vec<Stmt> {
        (0..n).map(|_| self.stmt(f, depth)).collect()
    }

    fn stmt(&mut self, f: &mut Function, depth: u32) -> Stmt {
        let line = self.line();
        let k = self.rng.below(100);
        let s = if depth == 0 || k < 30 {
            let assignable: Vec<LocalId> =
                (0..f.locals.len() as u32).map(LocalId).filter(|l| !self.reserved.contains(l)).collect();
            let l = self.rng.pick(&assignable);
            let t = f.locals[l.0 as usize].ty;
            let s = set(l, self.expr(f, t, 3));
            // Assigned on this path only; stay conservative: readable only if it already was.
            s
        } else if k < 34 {
            return self.alias_mutate(f, line);
        } else if k < 40 {
            match self.place(f, &|_| true) {
                Some((p, t)) => {
                    let v = self.expr(f, t, 2);
                    assign(p, v)
                }
                None => expr(host(self.prints[0], vec![int(1)])),
            }
        } else if k < 46 {
            match self.place(f, &|t| matches!(t, Ty::List(_))) {
                Some((p, t)) => {
                    let el = self.m.elem_of(t).unwrap();
                    let v = self.expr(f, el, 2);
                    push(p, v)
                }
                None => expr(host(self.prints[0], vec![int(2)])),
            }
        } else if k < 50 {
            match self.place(f, &|t| matches!(t, Ty::List(_))) {
                Some((p, t)) => {
                    let el = self.m.elem_of(t).unwrap();
                    let dests: Vec<LocalId> = (0..f.locals.len() as u32)
                        .map(LocalId)
                        .filter(|l| !self.reserved.contains(l) && f.locals[l.0 as usize].ty == el && self.ready[l.0 as usize])
                        .collect();
                    let d = if !dests.is_empty() && self.rng.chance(70) { Some(self.rng.pick(&dests)) } else { None };
                    pop(p, d)
                }
                None => expr(host(self.prints[0], vec![int(3)])),
            }
        } else if k < 57 {
            let t = self.rng.pick(&TYS);
            let h = self.prints[TYS.iter().position(|x| *x == t).unwrap()];
            if t == Ty::I64 && self.rng.chance(30) {
                let hv = self.expr(f, self.u.h, 1);
                expr(host(h, vec![host(self.hosts[1], vec![hv])]))
            } else {
                expr(host(h, vec![self.expr(f, t, 2)]))
            }
        } else if k < 67 {
            let c = self.expr(f, Ty::Bool, 2);
            let a = self.rng.below(3) as usize + 1;
            let b = self.rng.below(3) as usize;
            let t = self.block(f, depth - 1, a);
            let e = self.block(f, depth - 1, b);
            if_(c, t, e)
        } else if k < 75 && self.loop_depth < 2 {
            // for v in a..b [step s]
            let v = f.local(format!("r{line}"), Ty::I64);
            self.ready.push(true);
            let a = self.bound(f);
            let b = self.bound(f);
            let step = match self.rng.below(6) {
                0 => Some(int(-1)),
                1 => Some(int(2)),
                2 => Some(int(-3)),
                3 => {
                    let l = self.line();
                    Some(rem(self.expr(f, Ty::I64, 1), int(3)).at(l)) // may be 0 -> StepZero
                }
                _ => None,
            };
            self.loop_depth += 1;
            let n = self.rng.below(3) as usize + 1;
            let body = self.block(f, depth - 1, n);
            self.loop_depth -= 1;
            match step {
                Some(st) => for_range_step(v, a, b, st, body),
                None => for_range(v, a, b, body),
            }
        } else if k < 82 && self.loop_depth < 2 {
            // w = 0; while w < K and cond: w += 1; body
            let w = f.local(format!("w{line}"), Ty::I64);
            self.ready.push(true);
            self.reserved.push(w);
            let lim = self.rng.below(6) as i64;
            let c = self.expr(f, Ty::Bool, 2);
            self.loop_depth += 1;
            let n = self.rng.below(3) as usize + 1;
            let mut body = vec![set(w, add(var(w), int(1)))];
            body.extend(self.block(f, depth - 1, n));
            self.loop_depth -= 1;
            let l = self.line();
            return if_(boolean(true), vec![set(w, int(0)), while_(and(lt(var(w), int(lim)), c).at(l), body).at(line)], vec![])
                .at(line);
        } else if k < 90 && self.loop_depth > 0 {
            let c = self.expr(f, Ty::Bool, 1);
            let s = if self.rng.chance(50) { brk() } else { cont() };
            if_(c, vec![s.at(line)], vec![])
        } else {
            let c = self.expr(f, Ty::Bool, 1);
            let r = match f.ret {
                Some(t) => ret(self.expr(f, t, 2)),
                None => ret_unit(),
            };
            if_(c, vec![r.at(line)], vec![])
        };
        s.at(line)
    }

    /// `b = a; <mutate b or a through a place>; print(a == b)`: value semantics must keep the
    /// two apart (copy-on-write).
    fn alias_mutate(&mut self, f: &mut Function, line: u32) -> Stmt {
        let shared: Vec<Ty> = vec![self.u.li, self.u.lf, self.u.lp, self.u.lli, self.u.q, self.u.lq, self.u.loi];
        let t = self.rng.pick(&shared);
        let srcs = self.locals_of(f, t);
        let fresh_a = srcs.is_empty() || self.rng.chance(30);
        let a = if fresh_a {
            let a = f.local(format!("a{line}"), t);
            self.ready.push(false);
            a
        } else {
            self.rng.pick(&srcs)
        };
        let b = f.local(format!("b{line}"), t);
        self.ready.push(false);
        let mut body = Vec::new();
        if !self.ready[a.0 as usize] {
            body.push(set(a, self.expr(f, t, 2)).at(line));
            self.ready[a.0 as usize] = true;
        }
        body.push(set(b, var(a)).at(line));
        self.ready[b.0 as usize] = true;
        let target = if self.rng.chance(50) { a } else { b };
        // A random path from the target local to a list (push/pop) or any place (assign).
        let mut path = Vec::new();
        let mut pt = t;
        for _ in 0..self.rng.below(3) {
            match pt {
                Ty::Rec(r) => {
                    let i = self.rng.below(self.m.record(r).fields.len() as u64) as u32;
                    path.push(pf(i));
                    pt = self.m.fields(pt)[i as usize];
                }
                Ty::List(e) => {
                    path.push(pi(self.small_index(f)));
                    pt = self.m.ty(e);
                }
                _ => break,
            }
        }
        let l2 = self.line();
        let mutation = match (pt, self.rng.below(3)) {
            (Ty::List(e), 0) => push(place(target, path), self.expr(f, self.m.ty(e), 1)),
            (Ty::List(_), 1) => pop(place(target, path), None),
            _ => assign(place(target, path), self.expr(f, pt, 1)),
        };
        body.push(mutation.at(l2));
        let l3 = self.line();
        body.push(expr(host(self.prints[2], vec![eq(var(a), var(b))])).at(l3));
        // Assigned inside the `if` only: not definitely assigned after it.
        self.ready[b.0 as usize] = false;
        if fresh_a {
            self.ready[a.0 as usize] = false;
        }
        if_(boolean(true), body, vec![])
    }

    /// A small i64 range bound: `e % 9` keeps loops short.
    fn bound(&mut self, f: &Function) -> Expr {
        if self.rng.chance(50) {
            int(self.rng.below(13) as i64 - 4)
        } else {
            let l = self.line();
            rem(self.expr(f, Ty::I64, 1), int(9)).at(l)
        }
    }
}

fn arg_value(rng: &mut Rng, m: &Module, st: &Statics, u: &Univ, t: Ty) -> Value {
    match t {
        Ty::I64 => Value::I64(rng.below(21) as i64 - 10),
        Ty::F64 => Value::F64((rng.below(201) as f64 - 100.0) / 4.0),
        Ty::Bool => Value::Bool(rng.chance(50)),
        Ty::Rec(_) => Value::Rec(m.fields(t).iter().map(|ft| arg_value(rng, m, st, u, *ft)).collect()),
        Ty::List(e) => Value::List((0..rng.below(4)).map(|_| arg_value(rng, m, st, u, m.ty(e))).collect()),
        Ty::Opt(e) => {
            if rng.chance(40) {
                Value::Opt(None)
            } else {
                Value::Opt(Some(Box::new(arg_value(rng, m, st, u, m.ty(e)))))
            }
        }
        Ty::Handle(_) => Value::Handle(rng.pick(&st.handles)),
        Ty::Tensor(..) => {
            let ts: Vec<usize> = st.tensors.iter().filter(|x| x.1 == t).map(|x| x.0).collect();
            Value::Tensor(rng.pick(&ts))
        }
    }
}

fn gen_module(rng: &mut Rng, st: &Statics) -> (Module, Vec<Value>) {
    let mut m = Module::new();
    let u = universe(&mut m, st);
    let prints = [
        m.import_host("print_i64", &[Ty::I64], None),
        m.import_host("print_f64", &[Ty::F64], None),
        m.import_host("print_bool", &[Ty::Bool], None),
    ];
    let hosts = [
        m.import_host("h_new", &[Ty::I64], Some(u.h)),
        m.import_host("h_get", &[u.h], Some(Ty::I64)),
        m.import_host("h_cat", &[u.h, u.h], Some(u.h)),
    ];
    let pick_ty = |rng: &mut Rng| if rng.chance(55) { rng.pick(&TYS) } else { rng.pick(&u.all) };
    let nf = rng.below(4) as usize + 1;
    let mut callees = Vec::new();
    let mut line = 0;
    for i in 0..nf {
        let np = rng.below(4) as usize;
        let params: Vec<(String, Ty)> = (0..np).map(|k| (format!("p{k}"), pick_ty(rng))).collect();
        let pref: Vec<(&str, Ty)> = params.iter().map(|(n, t)| (n.as_str(), *t)).collect();
        let rty = if rng.chance(85) { Some(pick_ty(rng)) } else { None };
        let mut f = Function::new(format!("f{i}"), &pref, rty);
        f.line = 1000 * (i as u32 + 1);
        for k in 0..rng.below(5) + 1 {
            let t = pick_ty(rng);
            f.local(format!("l{k}"), t);
        }
        let ready = f.locals.iter().enumerate().map(|(k, l)| k < np || !m.has_rc(l.ty)).collect();
        let mut g = Gen {
            rng,
            u: u.clone(),
            st,
            m: &m,
            callees: callees.clone(),
            prints,
            hosts,
            line,
            reserved: Vec::new(),
            ready,
            loop_depth: 0,
        };
        // Assign every reference-counted local first (definite assignment).
        let mut body = Vec::new();
        for k in np..f.locals.len() {
            if !g.ready[k] {
                let t = f.locals[k].ty;
                let l = g.line();
                body.push(set(LocalId(k as u32), g.expr(&f, t, 1)).at(l));
                g.ready[k] = true;
            }
        }
        let n = g.rng.below(6) as usize + 2;
        body.extend(g.block(&mut f, 3, n));
        if let Some(t) = rty {
            let l = g.line();
            body.push(ret(g.expr(&f, t, 3)).at(l));
        }
        line = g.line + 100;
        f.body = body;
        let id = m.add(f);
        callees.push((id, pref.iter().map(|p| p.1).collect(), rty));
    }
    let last = m.funcs.last().unwrap();
    let args = last.param_types().into_iter().map(|t| arg_value(rng, &m, st, &u, t)).collect();
    (m, args)
}

/// Replace handles by their payload (JIT and reference create different objects). Releases
/// the JIT's references when `owned`.
fn normalize(v: &Value, owned: bool) -> Value {
    match v {
        Value::Handle(p) => {
            let x = Value::I64(h_val(*p));
            if owned {
                unsafe { h_release(*p as *mut c_void) };
            }
            x
        }
        Value::Tensor(p) => {
            if owned {
                unsafe { ptl_jit::abi::tensor_release(*p as *mut TensorDesc) };
            }
            v.clone()
        }
        Value::Rec(xs) => Value::Rec(xs.iter().map(|x| normalize(x, owned)).collect()),
        Value::List(xs) => Value::List(xs.iter().map(|x| normalize(x, owned)).collect()),
        Value::Opt(Some(x)) => Value::Opt(Some(Box::new(normalize(x, owned)))),
        _ => v.clone(),
    }
}

struct Counts {
    lists: i64,
    handles: i64,
    rcs: Vec<i64>,
}

fn counts(st: &Statics) -> Counts {
    let mut rcs: Vec<i64> = st.handles.iter().map(|p| unsafe { (*(*p as *const MockH)).rc }).collect();
    rcs.extend(st.tensors.iter().map(|t| unsafe { (*(t.0 as *const TensorDesc)).rc }));
    Counts { lists: live_lists(), handles: LIVE_H.with(|c| c.get()), rcs }
}

fn run_fuzz(n: u64, seed: u64, levels: &[OptLevel]) {
    let st = statics();
    let jits: Vec<Jit> = levels.iter().map(|l| make_jit(*l)).collect();
    let mut rng = Rng(seed | 1);
    let (mut ok, mut errs, mut skipped) = (0, 0, 0);
    let mut kinds = std::collections::BTreeMap::new();
    for case in 0..n {
        let (m, args) = gen_module(&mut rng, &st);
        let entry = m.funcs.last().unwrap().name.clone();
        let Some((want, want_out)) = refinterp::run_with_hosts(&m, &entry, &args, 100_000, &mut ref_hosts) else {
            skipped += 1;
            continue;
        };
        let want = want.map(|v| normalize(&v, false));
        for jit in &jits {
            let code = match jit.compile(&m) {
                Ok(c) => c,
                Err(e) => panic!("case {case}: compile failed: {e}\n{m}"),
            };
            let before = counts(&st);
            let mut opts = CallOptions::capture();
            let got = code.call_with(&entry, &args, &mut opts);
            let got = got.map(|v| normalize(&v, true));
            let same = match (&want, &got) {
                (Ok(a), Ok(b)) => a.same(b),
                (Err(a), Err(CallError::Runtime(b))) => a == b,
                _ => false,
            };
            if !same || want_out != opts.output {
                panic!(
                    "case {case} (seed {seed}) differs\nref: {want:?}\njit: {got:?}\nref out: {want_out:?}\njit out: {:?}\nargs: {args:?}\n{m}",
                    opts.output
                );
            }
            if got.is_ok() {
                let after = counts(&st);
                assert!(
                    after.lists == before.lists && after.handles == before.handles && after.rcs == before.rcs,
                    "case {case}: leak: lists {} -> {}, handles {} -> {}, static rcs {:?} -> {:?}\n{m}",
                    before.lists,
                    after.lists,
                    before.handles,
                    after.handles,
                    before.rcs,
                    after.rcs
                );
            }
        }
        match want {
            Ok(_) => ok += 1,
            Err(e) => {
                errs += 1;
                *kinds.entry(format!("{:?}", e.kind)).or_insert(0) += 1;
            }
        }
    }
    eprintln!("differential: {n} programs, {ok} returned, {errs} errored {kinds:?}, {skipped} skipped (fuel)");
    assert!(ok > n / 5, "too few programs ran to completion ({ok})");
}

#[test]
fn jit_matches_reference_interpreter() {
    let n: u64 = std::env::var("PTL_JIT_FUZZ_N").ok().and_then(|s| s.parse().ok()).unwrap_or(3000);
    let seed: u64 = std::env::var("PTL_JIT_FUZZ_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(0x5eed_1234_abcd);
    run_fuzz(n, seed, &[OptLevel::Speed]);
}

#[test]
fn jit_opt_levels_agree() {
    // Same programs, unoptimized and optimized Cranelift, both against the reference.
    run_fuzz(400, 0xfeed_beef, &[OptLevel::None, OptLevel::Speed]);
}
