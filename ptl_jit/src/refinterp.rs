//! A tiny reference interpreter for the IR. It defines the semantics the JIT must match and is
//! the oracle for differential tests. It is deliberately simple, not fast: values are plain
//! Rust values (value semantics by cloning), integer arithmetic is done in `i128` and checked
//! against the `i64` range, and handles/tensors are opaque pointers (no reference counting).

use std::cmp::Ordering;

use crate::abi::TensorDesc;
use crate::error::{ErrorKind, RuntimeError};
use crate::ir::*;
use crate::num;
use crate::runtime::{format_bool, format_f64};
use crate::verify::type_of;

/// Recursion depth at which the interpreter reports `StackOverflow`.
pub const MAX_DEPTH: usize = 2_000;

/// A host function implementation: `(name, args) -> None` if unknown, else the result or an
/// error message. The built-in `print_i64`, `print_f64`, `print_bool` are handled first.
pub type Hosts<'h> = dyn FnMut(&str, &[Value]) -> Option<Result<Value, String>> + 'h;

enum Flow {
    Normal,
    Break,
    Continue,
    Return(Value),
}

struct Interp<'a, 'h> {
    m: &'a Module,
    output: Vec<String>,
    depth: usize,
    /// Statement budget (for fuzzing: skip programs that run too long).
    fuel: u64,
    out_of_fuel: bool,
    hosts: &'a mut Hosts<'h>,
}

type R<T> = Result<T, RuntimeError>;

/// Run `name` with `args`; returns the result (or error) and the printed lines.
/// Only the built-in print hosts are supported.
pub fn run(m: &Module, name: &str, args: &[Value]) -> (Result<Value, RuntimeError>, Vec<String>) {
    run_with_fuel(m, name, args, u64::MAX).expect("fuel")
}

/// Like `run`, but gives up (returns `None`) after `fuel` executed statements.
pub fn run_with_fuel(m: &Module, name: &str, args: &[Value], fuel: u64) -> Option<(Result<Value, RuntimeError>, Vec<String>)> {
    run_with_hosts(m, name, args, fuel, &mut |_, _| None)
}

/// Like `run_with_fuel`, with extra host functions.
pub fn run_with_hosts(
    m: &Module,
    name: &str,
    args: &[Value],
    fuel: u64,
    hosts: &mut Hosts<'_>,
) -> Option<(Result<Value, RuntimeError>, Vec<String>)> {
    let mut it = Interp { m, output: Vec::new(), depth: 0, fuel, out_of_fuel: false, hosts };
    let id = m.find(name).expect("no such function");
    let r = it.call(id, args.to_vec());
    if it.out_of_fuel {
        return None;
    }
    Some((r, it.output))
}

fn err<T>(f: &Function, kind: ErrorKind, line: Line) -> R<T> {
    Err(RuntimeError { kind, line, func: f.name.clone(), message: kind.message().to_string() })
}

fn err_msg<T>(f: &Function, kind: ErrorKind, line: Line, msg: String) -> R<T> {
    Err(RuntimeError { kind, line, func: f.name.clone(), message: msg })
}

fn ck<T>(f: &Function, line: Line, r: Result<T, ErrorKind>) -> R<T> {
    r.or_else(|k| err(f, k, line))
}

fn fl(f: &Function, line: Line, r: f64, ops: &[f64]) -> R<Value> {
    ck(f, line, num::float_check(r, ops)).map(Value::F64)
}

fn int_of(r: i128, f: &Function, line: Line) -> R<Value> {
    match i64::try_from(r) {
        Ok(v) => Ok(Value::I64(v)),
        Err(_) => err(f, ErrorKind::IntOverflow, line),
    }
}

/// Python `==` on values of one IR type (or `i64` against `f64`).
pub fn values_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::I64(x), Value::F64(y)) => num::cmp_int_float(*x, *y) == Ordering::Equal,
        (Value::F64(x), Value::I64(y)) => num::cmp_int_float(*y, *x) == Ordering::Equal,
        (Value::F64(x), Value::F64(y)) => x == y,
        (Value::Rec(x), Value::Rec(y)) | (Value::List(x), Value::List(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| values_eq(p, q))
        }
        (Value::Opt(x), Value::Opt(y)) => match (x, y) {
            (None, None) => true,
            (Some(p), Some(q)) => values_eq(p, q),
            _ => false,
        },
        _ => a == b,
    }
}

/// Python ordering of two numbers.
fn num_cmp(a: &Value, b: &Value) -> Ordering {
    match (a, b) {
        (Value::I64(x), Value::I64(y)) => x.cmp(y),
        (Value::F64(x), Value::F64(y)) => x.partial_cmp(y).expect("no NaN"),
        (Value::I64(x), Value::F64(y)) => num::cmp_int_float(*x, *y),
        (Value::F64(x), Value::I64(y)) => num::cmp_int_float(*y, *x).reverse(),
        _ => panic!("ordering of {a:?} and {b:?} (unverified IR?)"),
    }
}

/// `i` wrapped for a container of length `n`, or `None` if out of range.
fn wrap(i: i64, n: i64) -> Option<usize> {
    let j = if i < 0 { i.checked_add(n)? } else { i };
    if (0..n).contains(&j) {
        Some(j as usize)
    } else {
        None
    }
}

fn list_index_error<T>(f: &Function, line: Line, i: i64, n: usize) -> R<T> {
    err_msg(f, ErrorKind::IndexOutOfRange, line, format!("index {i} is out of range for a list of length {n}"))
}

impl<'a, 'h> Interp<'a, 'h> {
    fn call(&mut self, id: FuncId, args: Vec<Value>) -> R<Value> {
        let m = self.m;
        let f = m.func(id);
        if self.depth >= MAX_DEPTH {
            return err(f, ErrorKind::StackOverflow, f.line);
        }
        self.depth += 1;
        let mut locals: Vec<Value> = f.locals.iter().map(|l| Value::zero(m, l.ty)).collect();
        for (slot, a) in locals.iter_mut().zip(args) {
            *slot = a;
        }
        let r = self.block(f, &mut locals, &f.body);
        self.depth -= 1;
        match r? {
            Flow::Return(v) => Ok(v),
            _ => Ok(Value::Unit),
        }
    }

    fn block(&mut self, f: &Function, locals: &mut Vec<Value>, b: &[Stmt]) -> R<Flow> {
        for s in b {
            match self.stmt(f, locals, s)? {
                Flow::Normal => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal)
    }

    /// Evaluate a place's indexes in order (checking each against the value it indexes) and
    /// return the resolved path.
    fn resolve(&mut self, f: &Function, locals: &[Value], p: &Place, line: Line) -> R<Vec<usize>> {
        let mut path = Vec::with_capacity(p.path.len());
        for (k, el) in p.path.iter().enumerate() {
            match el {
                PlaceElem::Field(i) => path.push(*i as usize),
                PlaceElem::Index(e) => {
                    let i = self.int(f, locals, e)?;
                    let cur = get_path(&locals[p.local.0 as usize], &path[..k]);
                    let Value::List(xs) = cur else { panic!("index into {cur:?} (unverified IR?)") };
                    match wrap(i, xs.len() as i64) {
                        Some(j) => path.push(j),
                        None => return list_index_error(f, line, i, xs.len()),
                    }
                }
            }
        }
        Ok(path)
    }

    fn stmt(&mut self, f: &Function, locals: &mut Vec<Value>, s: &Stmt) -> R<Flow> {
        if self.fuel == 0 {
            self.out_of_fuel = true;
            return err(f, ErrorKind::Host, 0);
        }
        self.fuel -= 1;
        match &s.kind {
            StmtKind::Set(l, e) => {
                locals[l.0 as usize] = self.expr(f, locals, e)?;
            }
            StmtKind::Assign(p, e) => {
                let v = self.expr(f, locals, e)?;
                let path = self.resolve(f, locals, p, s.line)?;
                *get_path_mut(&mut locals[p.local.0 as usize], &path) = v;
            }
            StmtKind::Push(p, e) => {
                let v = self.expr(f, locals, e)?;
                let path = self.resolve(f, locals, p, s.line)?;
                let target = get_path_mut(&mut locals[p.local.0 as usize], &path);
                let Value::List(xs) = target else { panic!("append to {target:?}") };
                xs.push(v);
            }
            StmtKind::Pop(p, dest) => {
                let path = self.resolve(f, locals, p, s.line)?;
                let target = get_path_mut(&mut locals[p.local.0 as usize], &path);
                let Value::List(xs) = target else { panic!("pop from {target:?}") };
                let Some(v) = xs.pop() else {
                    return err(f, ErrorKind::EmptyPop, s.line);
                };
                if let Some(d) = dest {
                    locals[d.0 as usize] = v;
                }
            }
            StmtKind::Expr(e) => {
                self.expr(f, locals, e)?;
            }
            StmtKind::If(c, t, e) => {
                let b = self.expr(f, locals, c)? == Value::Bool(true);
                return self.block(f, locals, if b { t } else { e });
            }
            StmtKind::While(c, body) => loop {
                if self.expr(f, locals, c)? != Value::Bool(true) {
                    break;
                }
                match self.block(f, locals, body)? {
                    Flow::Break => break,
                    Flow::Return(v) => return Ok(Flow::Return(v)),
                    _ => {}
                }
            },
            StmtKind::ForRange { var, start, end, step, body } => {
                let st = self.int(f, locals, start)?;
                let en = self.int(f, locals, end)?;
                let sp = match step {
                    Some(e) => self.int(f, locals, e)?,
                    None => 1,
                };
                if sp == 0 {
                    return err(f, ErrorKind::StepZero, s.line);
                }
                let mut c = st as i128;
                while if sp > 0 { c < en as i128 } else { c > en as i128 } {
                    locals[var.0 as usize] = Value::I64(c as i64);
                    match self.block(f, locals, body)? {
                        Flow::Break => break,
                        Flow::Return(v) => return Ok(Flow::Return(v)),
                        _ => {}
                    }
                    c += sp as i128;
                }
            }
            StmtKind::Break => return Ok(Flow::Break),
            StmtKind::Continue => return Ok(Flow::Continue),
            StmtKind::Return(v) => {
                let v = match v {
                    Some(e) => self.expr(f, locals, e)?,
                    None => Value::Unit,
                };
                return Ok(Flow::Return(v));
            }
        }
        Ok(Flow::Normal)
    }

    fn int(&mut self, f: &Function, locals: &[Value], e: &Expr) -> R<i64> {
        match self.expr(f, locals, e)? {
            Value::I64(v) => Ok(v),
            v => panic!("expected i64, got {v:?} (unverified IR?)"),
        }
    }

    fn exprs(&mut self, f: &Function, locals: &[Value], es: &[Expr]) -> R<Vec<Value>> {
        let mut vals = Vec::with_capacity(es.len());
        for a in es {
            vals.push(self.expr(f, locals, a)?);
        }
        Ok(vals)
    }

    fn expr(&mut self, f: &Function, locals: &[Value], e: &Expr) -> R<Value> {
        let line = e.line;
        let m = self.m;
        Ok(match &e.kind {
            ExprKind::I64(v) => Value::I64(*v),
            ExprKind::F64(v) => Value::F64(*v),
            ExprKind::Bool(v) => Value::Bool(*v),
            ExprKind::Local(l) => locals[l.0 as usize].clone(),
            ExprKind::Unary(op, a) => {
                let v = self.expr(f, locals, a)?;
                unary(f, *op, v, line)?
            }
            ExprKind::Binary(BinOp::And, a, b) => {
                if self.expr(f, locals, a)? == Value::Bool(false) {
                    Value::Bool(false)
                } else {
                    self.expr(f, locals, b)?
                }
            }
            ExprKind::Binary(BinOp::Or, a, b) => {
                if self.expr(f, locals, a)? == Value::Bool(true) {
                    Value::Bool(true)
                } else {
                    self.expr(f, locals, b)?
                }
            }
            ExprKind::Binary(op, a, b) => {
                let x = self.expr(f, locals, a)?;
                let y = self.expr(f, locals, b)?;
                binary(f, *op, x, y, line)?
            }
            ExprKind::Cond(c, a, b) => {
                if self.expr(f, locals, c)? == Value::Bool(true) {
                    self.expr(f, locals, a)?
                } else {
                    self.expr(f, locals, b)?
                }
            }
            ExprKind::Call(id, args) => {
                let vals = self.exprs(f, locals, args)?;
                self.call(*id, vals)?
            }
            ExprKind::CallHost(id, args) => {
                let vals = self.exprs(f, locals, args)?;
                let h = &m.hosts[id.0 as usize];
                match (h.name.as_str(), vals.as_slice()) {
                    ("print_i64", [Value::I64(v)]) => self.output.push(v.to_string()),
                    ("print_f64", [Value::F64(v)]) => self.output.push(format_f64(*v)),
                    ("print_bool", [Value::Bool(v)]) => self.output.push(format_bool(*v)),
                    _ => match (self.hosts)(&h.name, &vals) {
                        None => panic!("reference interpreter does not know host '{}'", h.name),
                        Some(Err(msg)) => return err_msg(f, ErrorKind::Host, line, msg),
                        Some(Ok(Value::F64(v))) if v.is_nan() => return err(f, ErrorKind::FloatRange, line),
                        Some(Ok(v)) => return Ok(v),
                    },
                }
                Value::Unit
            }
            ExprKind::NoneOf(_) => Value::Opt(None),
            ExprKind::Some(_, v) => Value::Opt(Some(Box::new(self.expr(f, locals, v)?))),
            ExprKind::IsNone(v) => Value::Bool(self.expr(f, locals, v)? == Value::Opt(None)),
            ExprKind::Unwrap(v) => match self.expr(f, locals, v)? {
                Value::Opt(Some(x)) => *x,
                Value::Opt(None) => return err(f, ErrorKind::NoneValue, line),
                v => panic!("unwrap of {v:?}"),
            },
            ExprKind::Record(_, xs) => Value::Rec(self.exprs(f, locals, xs)?),
            ExprKind::Field(v, i) => match self.expr(f, locals, v)? {
                Value::Rec(mut fs) => fs.swap_remove(*i as usize),
                v => panic!("field of {v:?}"),
            },
            ExprKind::List(t, xs) => {
                let vals = self.exprs(f, locals, xs)?;
                if crate::layout::list_too_big(m, m.elem_of(*t).expect("list type"), vals.len()) {
                    return err(f, ErrorKind::Memory, line);
                }
                Value::List(vals)
            }
            ExprKind::ListRepeat(t, v, n) => {
                let x = self.expr(f, locals, v)?;
                let n = self.int(f, locals, n)?.max(0) as usize;
                if crate::layout::list_too_big(m, m.elem_of(*t).expect("list type"), n) {
                    return err(f, ErrorKind::Memory, line);
                }
                Value::List(vec![x; n])
            }
            ExprKind::Len(v) => match self.expr(f, locals, v)? {
                Value::List(xs) => Value::I64(xs.len() as i64),
                v => panic!("len of {v:?}"),
            },
            ExprKind::Index(v, i) => {
                let xs = self.expr(f, locals, v)?;
                let i = self.int(f, locals, i)?;
                let Value::List(mut xs) = xs else { panic!("index into {xs:?}") };
                match wrap(i, xs.len() as i64) {
                    Some(j) => xs.swap_remove(j),
                    None => return list_index_error(f, line, i, xs.len()),
                }
            }
            ExprKind::TensorDim(t, k) => {
                let Value::Tensor(p) = self.expr(f, locals, t)? else { panic!("tensor") };
                let k = self.int(f, locals, k)?;
                let Ty::Tensor(_, rank) = type_of(m, f, t).expect("typed") else { panic!("tensor type") };
                let d = unsafe { &*(p as *const TensorDesc) };
                match wrap(k, rank as i64) {
                    Some(j) => Value::I64(unsafe { *d.shape.add(j) }),
                    None => {
                        let msg = format!("axis {k} is out of range for a tensor of rank {rank}");
                        return err_msg(f, ErrorKind::IndexOutOfRange, line, msg);
                    }
                }
            }
            ExprKind::TensorGet(t, ix) => {
                let Value::Tensor(p) = self.expr(f, locals, t)? else { panic!("tensor") };
                let idx: Vec<i64> = ix.iter().map(|e| self.int(f, locals, e)).collect::<R<_>>()?;
                let Ty::Tensor(dt, _) = type_of(m, f, t).expect("typed") else { panic!("tensor type") };
                let d = unsafe { &*(p as *const TensorDesc) };
                let mut off = 0i64;
                for (axis, i) in idx.iter().enumerate() {
                    let n = unsafe { *d.shape.add(axis) };
                    let Some(j) = wrap(*i, n) else {
                        let msg = format!("index {i} is out of range for axis {axis} with size {n}");
                        return err_msg(f, ErrorKind::IndexOutOfRange, line, msg);
                    };
                    off += j as i64 * unsafe { *d.strides.add(axis) };
                }
                let base = d.data as usize;
                let at = |sz: usize| (base as isize + off as isize * sz as isize) as usize;
                let v = unsafe {
                    match dt {
                        DType::F32 => Value::F64(*(at(4) as *const f32) as f64),
                        DType::F64 => Value::F64(*(at(8) as *const f64)),
                        DType::I32 => Value::I64(*(at(4) as *const i32) as i64),
                        DType::I64 => Value::I64(*(at(8) as *const i64)),
                        DType::Bool => Value::Bool(*(at(1) as *const u8) != 0),
                    }
                };
                if let Value::F64(x) = v {
                    if x.is_nan() {
                        return err(f, ErrorKind::FloatRange, line);
                    }
                }
                v
            }
            ExprKind::Static(t, p) => match t {
                Ty::Tensor(..) => Value::Tensor(*p as usize),
                _ => Value::Handle(*p as usize),
            },
        })
    }
}

fn get_path<'v>(v: &'v Value, path: &[usize]) -> &'v Value {
    let mut cur = v;
    for i in path {
        cur = match cur {
            Value::Rec(xs) | Value::List(xs) => &xs[*i],
            _ => panic!("bad place path"),
        };
    }
    cur
}

fn get_path_mut<'v>(v: &'v mut Value, path: &[usize]) -> &'v mut Value {
    let mut cur = v;
    for i in path {
        cur = match cur {
            Value::Rec(xs) | Value::List(xs) => &mut xs[*i],
            _ => panic!("bad place path"),
        };
    }
    cur
}

fn unary(f: &Function, op: UnOp, v: Value, line: Line) -> R<Value> {
    Ok(match (op, v) {
        (UnOp::Neg, Value::I64(x)) => return int_of(-(x as i128), f, line),
        (UnOp::Neg, Value::F64(x)) => Value::F64(-x),
        (UnOp::Abs, Value::I64(x)) => return int_of((x as i128).abs(), f, line),
        (UnOp::Abs, Value::F64(x)) => Value::F64(x.abs()),
        (UnOp::BitNot, Value::I64(x)) => Value::I64(!x),
        (UnOp::Not, Value::Bool(b)) => Value::Bool(!b),
        (UnOp::IntToFloat, Value::I64(x)) => Value::F64(x as f64),
        (UnOp::FloatToInt, Value::F64(x)) => Value::I64(ck(f, line, num::float_to_int(x))?),
        (UnOp::Round, Value::F64(x)) => Value::I64(ck(f, line, num::round_half_even(x))?),
        (UnOp::Floor, Value::F64(x)) => Value::F64(x.floor()),
        (UnOp::Ceil, Value::F64(x)) => Value::F64(x.ceil()),
        (op, Value::F64(x)) => {
            let r = match op {
                UnOp::Sqrt => x.sqrt(),
                UnOp::Sin => x.sin(),
                UnOp::Cos => x.cos(),
                UnOp::Tan => x.tan(),
                UnOp::Exp => x.exp(),
                UnOp::Ln => x.ln(),
                UnOp::Log2 => x.log2(),
                UnOp::Log10 => x.log10(),
                _ => panic!("bad unary {op:?} (unverified IR?)"),
            };
            return fl(f, line, r, &[x]);
        }
        (op, v) => panic!("bad unary {op:?} {v:?} (unverified IR?)"),
    })
}

fn binary(f: &Function, op: BinOp, x: Value, y: Value, line: Line) -> R<Value> {
    use BinOp::*;
    match op {
        Eq => return Ok(Value::Bool(values_eq(&x, &y))),
        Ne => return Ok(Value::Bool(!values_eq(&x, &y))),
        Lt => return Ok(Value::Bool(num_cmp(&x, &y) == Ordering::Less)),
        Le => return Ok(Value::Bool(num_cmp(&x, &y) != Ordering::Greater)),
        Gt => return Ok(Value::Bool(num_cmp(&x, &y) == Ordering::Greater)),
        Ge => return Ok(Value::Bool(num_cmp(&x, &y) != Ordering::Less)),
        _ => {}
    }
    Ok(match (x, y) {
        (Value::I64(a), Value::I64(b)) => {
            let (p, q) = (a as i128, b as i128);
            match op {
                Add => return int_of(p + q, f, line),
                Sub => return int_of(p - q, f, line),
                Mul => return int_of(p * q, f, line),
                Div => {
                    if b == 0 {
                        return err(f, ErrorKind::DivByZero, line);
                    }
                    Value::F64(num::int_truediv(a, b))
                }
                FloorDiv => {
                    if b == 0 {
                        return err(f, ErrorKind::DivByZero, line);
                    }
                    let mut d = p / q;
                    if p % q != 0 && ((p < 0) != (q < 0)) {
                        d -= 1;
                    }
                    return int_of(d, f, line);
                }
                Mod => {
                    if b == 0 {
                        return err(f, ErrorKind::ModByZero, line);
                    }
                    let mut r = p % q;
                    if r != 0 && ((r < 0) != (q < 0)) {
                        r += q;
                    }
                    return int_of(r, f, line);
                }
                Pow => {
                    if b < 0 {
                        return err(f, if a == 0 { ErrorKind::DivByZero } else { ErrorKind::IntPowNegative }, line);
                    }
                    match a {
                        0 => Value::I64((b == 0) as i64),
                        1 => Value::I64(1),
                        -1 => Value::I64(if b % 2 == 0 { 1 } else { -1 }),
                        _ if b >= 64 => return err(f, ErrorKind::IntOverflow, line),
                        _ => {
                            let mut r: i128 = 1;
                            for _ in 0..b {
                                r *= p;
                                if i64::try_from(r).is_err() {
                                    return err(f, ErrorKind::IntOverflow, line);
                                }
                            }
                            Value::I64(r as i64)
                        }
                    }
                }
                Min => Value::I64(if b < a { b } else { a }),
                Max => Value::I64(if b > a { b } else { a }),
                BitAnd => Value::I64(a & b),
                BitOr => Value::I64(a | b),
                BitXor => Value::I64(a ^ b),
                Shl => {
                    if b < 0 {
                        return err(f, ErrorKind::NegativeShift, line);
                    }
                    if a == 0 {
                        return Ok(Value::I64(0));
                    }
                    if b >= 64 {
                        return err(f, ErrorKind::IntOverflow, line);
                    }
                    return int_of(p << b, f, line);
                }
                Shr => {
                    if b < 0 {
                        return err(f, ErrorKind::NegativeShift, line);
                    }
                    Value::I64(if b >= 64 { if a < 0 { -1 } else { 0 } } else { a >> b })
                }
                _ => panic!("bad int op {op:?}"),
            }
        }
        (Value::F64(a), Value::F64(b)) => match op {
            Add => return fl(f, line, a + b, &[a, b]),
            Sub => return fl(f, line, a - b, &[a, b]),
            Mul => return fl(f, line, a * b, &[a, b]),
            Div => {
                if b == 0.0 {
                    return err(f, ErrorKind::DivByZero, line);
                }
                return fl(f, line, a / b, &[a, b]);
            }
            FloorDiv => {
                if b == 0.0 {
                    return err(f, ErrorKind::DivByZero, line);
                }
                return fl(f, line, num::py_float_floordiv(a, b), &[a, b]);
            }
            Mod => {
                if b == 0.0 {
                    return err(f, ErrorKind::ModByZero, line);
                }
                return fl(f, line, num::py_float_mod(a, b), &[a, b]);
            }
            Pow => {
                let r = ck(f, line, num::py_float_pow(a, b))?;
                return fl(f, line, r, &[a, b]);
            }
            Atan2 => return fl(f, line, a.atan2(b), &[a, b]),
            Hypot => return fl(f, line, num::py_hypot(a, b), &[a, b]),
            Min => Value::F64(if b < a { b } else { a }),
            Max => Value::F64(if b > a { b } else { a }),
            _ => panic!("bad float op {op:?}"),
        },
        (x, y) => panic!("bad operands {op:?} {x:?} {y:?} (unverified IR?)"),
    })
}
