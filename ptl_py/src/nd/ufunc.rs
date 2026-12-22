//! Element-wise operations with broadcasting and numpy 2 type promotion.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bin { Add, Sub, Mul, Div, FloorDiv, Mod, Fmod, Pow, FloatPow, Max, Min, Fmax, Fmin, Atan2, Hypot, Copysign, Logaddexp, Logaddexp2, Nextafter, Heaviside, Gcd, Lcm, And, Or, Xor, Shl, Shr, LogicalAnd, LogicalOr, LogicalXor, Eq, Ne, Lt, Le, Gt, Ge }

pub const BINS: &[(&str, Bin)] = &[("add", Bin::Add), ("subtract", Bin::Sub), ("multiply", Bin::Mul), ("divide", Bin::Div), ("floor_divide", Bin::FloorDiv), ("remainder", Bin::Mod), ("fmod", Bin::Fmod), ("power", Bin::Pow), ("float_power", Bin::FloatPow),
    ("maximum", Bin::Max), ("minimum", Bin::Min), ("fmax", Bin::Fmax), ("fmin", Bin::Fmin), ("arctan2", Bin::Atan2), ("hypot", Bin::Hypot), ("copysign", Bin::Copysign), ("logaddexp", Bin::Logaddexp), ("logaddexp2", Bin::Logaddexp2), ("nextafter", Bin::Nextafter), ("heaviside", Bin::Heaviside), ("gcd", Bin::Gcd), ("lcm", Bin::Lcm),
    ("bitwise_and", Bin::And), ("bitwise_or", Bin::Or), ("bitwise_xor", Bin::Xor), ("left_shift", Bin::Shl), ("right_shift", Bin::Shr), ("logical_and", Bin::LogicalAnd), ("logical_or", Bin::LogicalOr), ("logical_xor", Bin::LogicalXor),
    ("equal", Bin::Eq), ("not_equal", Bin::Ne), ("less", Bin::Lt), ("less_equal", Bin::Le), ("greater", Bin::Gt), ("greater_equal", Bin::Ge)];

impl Bin {
    pub fn name(self) -> &'static str { BINS.iter().find(|x| x.1 == self).map_or("?", |x| x.0) }
    pub fn of(op: BinOp) -> Bin {
        match op { BinOp::Add => Bin::Add, BinOp::Sub => Bin::Sub, BinOp::Mul | BinOp::MatMul => Bin::Mul, BinOp::Div => Bin::Div, BinOp::FloorDiv => Bin::FloorDiv, BinOp::Mod => Bin::Mod, BinOp::Pow => Bin::Pow, BinOp::And => Bin::And, BinOp::Or => Bin::Or, BinOp::Xor => Bin::Xor, BinOp::Shl => Bin::Shl, BinOp::Shr => Bin::Shr }
    }
    pub fn of_cmp(op: CmpOp) -> Bin {
        match op { CmpOp::Eq | CmpOp::Is | CmpOp::In => Bin::Eq, CmpOp::Ne | CmpOp::IsNot | CmpOp::NotIn => Bin::Ne, CmpOp::Lt => Bin::Lt, CmpOp::Le => Bin::Le, CmpOp::Gt => Bin::Gt, CmpOp::Ge => Bin::Ge }
    }
    pub fn is_cmp(self) -> bool { matches!(self, Bin::Eq | Bin::Ne | Bin::Lt | Bin::Le | Bin::Gt | Bin::Ge) }
    fn is_logical(self) -> bool { matches!(self, Bin::LogicalAnd | Bin::LogicalOr | Bin::LogicalXor) }
    fn floating(self) -> bool { matches!(self, Bin::Atan2 | Bin::Hypot | Bin::Copysign | Bin::Logaddexp | Bin::Logaddexp2 | Bin::Nextafter | Bin::Heaviside | Bin::FloatPow) }
    fn py(self) -> Option<BinOp> {
        Some(match self { Bin::Add => BinOp::Add, Bin::Sub => BinOp::Sub, Bin::Mul => BinOp::Mul, Bin::Div => BinOp::Div, Bin::FloorDiv => BinOp::FloorDiv, Bin::Mod => BinOp::Mod, Bin::Pow => BinOp::Pow, Bin::And => BinOp::And, Bin::Or => BinOp::Or, Bin::Xor => BinOp::Xor, Bin::Shl => BinOp::Shl, Bin::Shr => BinOp::Shr, _ => return None })
    }
}

/// An operand: an array, or a Python number whose type gives way to the other side's.
pub enum Opnd { Arr(Nd), Weak(Kind, Val) }
impl Opnd {
    fn shape(&self) -> &[usize] { match self { Opnd::Arr(a) => &a.shape, _ => &[] } }
}
pub fn operand(vm: &mut Vm, v: &Val) -> R<Option<Opnd>> {
    if let Some(a) = as_nd(v) { return Ok(Some(Opnd::Arr(a.clone()))) }
    if let Some((d, x)) = np_scalar(vm, v) { return Ok(Some(Opnd::Arr(Nd::scalar(d, one(d, &x))))) }
    Ok(Some(match v {
        Val::Bool(_) => Opnd::Weak(Kind::B, v.clone()),
        Val::Int(_) | Val::Big(_) => Opnd::Weak(Kind::I, v.clone()),
        Val::Float(_) => Opnd::Weak(Kind::F, v.clone()),
        Val::List(_) | Val::Tuple(_) | Val::Range(_) => Opnd::Arr(from_val(vm, v, None)?),
        Val::Str(t) => Opnd::Arr(Nd::scalar(Dt::Str(t.len().min(1 << 20) as u32), Data::Str(vec![Rc::from(t.s.as_str())]))),
        Val::None => Opnd::Arr(Nd::scalar(Dt::Obj, Data::Obj(vec![Val::None]))),
        Val::Other(o) if matches!(o.o, Other::Complex(..)) => Opnd::Weak(Kind::C, v.clone()),
        Val::Inst(i) => match &i.load { Load::Val(x @ (Val::Int(_) | Val::Float(_) | Val::Big(_) | Val::Bool(_))) => { let x = x.clone(); return operand(vm, &x) } _ => return Ok(None) },
        _ => return Ok(None),
    }))
}
/// The dtype two operands meet in.
fn meet(vm: &mut Vm, op: Bin, x: &Opnd, y: &Opnd) -> R<Dt> {
    Ok(match (x, y) {
        // compared as Python integers: no float dtype holds all values of both
        (Opnd::Arr(a), Opnd::Arr(b)) if op.is_cmp() && a.dt.is_int() && b.dt.is_int() && promote(a.dt, b.dt) == Dt::F64 => Dt::Obj,
        (Opnd::Arr(a), Opnd::Arr(b)) => promote(a.dt, b.dt),
        (Opnd::Arr(a), Opnd::Weak(k, v)) | (Opnd::Weak(k, v), Opnd::Arr(a)) => {
            let d = a.dt;
            match k {
                Kind::B => d,
                Kind::I => match d.kind() {
                    Kind::B => Dt::I64,
                    Kind::I | Kind::U => {
                        let n = match v.num() { Some(Num::I(n)) => n as i128, Some(Num::B(b)) => if b.is_negative() { i128::MIN } else { b.to_f64().map_or(i128::MAX, |f| f as i128) }, _ => 0 };
                        let (lo, hi) = d.bounds();
                        if n < lo || n > hi {
                            if op.is_cmp() { Dt::Obj } else if op == Bin::Div || op.floating() || op.is_logical() { Dt::F64 } else { let r = vm.repr(v)?; return vm.err(s::OverflowError, format!("Python integer {r} out of bounds for {}", d.name())) }
                        } else { d }
                    }
                    _ => d,
                },
                Kind::F => match d.kind() { Kind::B | Kind::I | Kind::U => Dt::F64, Kind::S => Dt::Obj, _ => d },
                _ => match d.kind() { Kind::O => d, _ => Dt::C128 },
            }
        }
        (Opnd::Weak(k, _), Opnd::Weak(l, _)) => {
            let d = |k: &Kind| match k { Kind::B => Dt::Bool, Kind::I => Dt::I64, Kind::F => Dt::F64, _ => Dt::C128 };
            promote(d(k), d(l))
        }
    })
}
pub fn broadcast_shapes(vm: &mut Vm, shapes: &[&[usize]]) -> R<Vec<usize>> {
    let n = shapes.iter().map(|s| s.len()).max().unwrap_or(0);
    let mut out = vec![1usize; n];
    for sh in shapes {
        for (i, d) in sh.iter().enumerate() {
            let j = n - sh.len() + i;
            if *d == 1 { continue }
            if out[j] == 1 { out[j] = *d } else if out[j] != *d {
                let all: String = shapes.iter().map(|s| shape_text(s) + " ").collect();
                return vm.value_err(format!("operands could not be broadcast together with shapes {all}"));
            }
        }
    }
    Ok(out)
}
/// `a` seen with a larger shape (which it must broadcast to).
pub fn broadcast_view(a: &Nd, shape: &[usize]) -> Nd {
    let n = shape.len();
    let k = a.ndim();
    let mut st = vec![0isize; n];
    for i in 0..k.min(n) {
        let (j, l) = (n - 1 - i, k - 1 - i);
        if a.shape[l] == shape[j] { st[j] = a.strides[l] }
    }
    a.view_of(shape.to_vec(), st, a.offset)
}
/// Materialise an operand for a loop over `shape`: one element when it has only one.
fn spread(a: &Nd, shape: &[usize]) -> Nd { if a.size() == 1 { a.view_of(vec![], vec![], a.offset) } else { broadcast_view(a, shape) } }

fn zip<T: Clone, U: Clone>(x: &[T], y: &[T], n: usize, f: impl Fn(&T, &T) -> U) -> Vec<U> {
    if x.len() == n && y.len() == n { x.iter().zip(y).map(|(a, b)| f(a, b)).collect() }
    else if y.len() == 1 { x.iter().map(|a| f(a, &y[0])).collect() }
    else if x.len() == 1 { y.iter().map(|b| f(&x[0], b)).collect() }
    else { vec![] }
}

pub fn float_floor_div(a: f64, b: f64) -> (f64, f64) {
    let mut m = a % b;
    if b == 0.0 { return (a / b, m) }
    let mut div = (a - m) / b;
    if m != 0.0 { if (b < 0.0) != (m < 0.0) { m += b; div -= 1.0 } } else { m = 0.0f64.copysign(b) }
    let fd = if div != 0.0 { let mut f = div.floor(); if div - f > 0.5 { f += 1.0 } f } else { 0.0f64.copysign(a / b) };
    (fd, m)
}
fn logaddexp(a: f64, b: f64, two: bool) -> f64 {
    if a == b { return a + if two { 1.0 } else { std::f64::consts::LN_2 } }
    let t = a - b;
    let k = if two { std::f64::consts::LOG2_E } else { 1.0 };
    if t > 0.0 { a + k * (if two { (-t).exp2() } else { (-t).exp() }).ln_1p() } else if t <= 0.0 { b + k * (if two { t.exp2() } else { t.exp() }).ln_1p() } else { t }
}
fn f64_op(op: Bin) -> fn(f64, f64) -> f64 {
    match op {
        Bin::Add => |a, b| a + b, Bin::Sub => |a, b| a - b, Bin::Mul => |a, b| a * b, Bin::Div => |a, b| a / b,
        Bin::FloorDiv => |a, b| float_floor_div(a, b).0, Bin::Mod => |a, b| float_floor_div(a, b).1, Bin::Fmod => |a, b| a % b,
        Bin::Pow | Bin::FloatPow => |a, b| if b == 2.0 { a * a } else if b == 0.5 { a.sqrt() } else if b == -1.0 { 1.0 / a } else { a.powf(b) },
        Bin::Max => |a, b| if a >= b || a.is_nan() { a } else { b }, Bin::Min => |a, b| if a <= b || a.is_nan() { a } else { b },
        Bin::Fmax => |a, b| if a >= b || b.is_nan() { a } else { b }, Bin::Fmin => |a, b| if a <= b || b.is_nan() { a } else { b },
        Bin::Atan2 => |a, b| a.atan2(b), Bin::Hypot => |a, b| a.hypot(b), Bin::Copysign => |a, b| a.copysign(b),
        Bin::Logaddexp => |a, b| logaddexp(a, b, false), Bin::Logaddexp2 => |a, b| logaddexp(a, b, true),
        Bin::Nextafter => |x, y| if x.is_nan() || y.is_nan() { f64::NAN } else if x == y { y } else if x == 0.0 { f64::from_bits(1).copysign(y) } else { let b = x.to_bits(); f64::from_bits(if (y > x) == (x > 0.0) { b + 1 } else { b - 1 }) },
        Bin::Heaviside => |a, b| if a.is_nan() { a } else if a == 0.0 { b } else if a < 0.0 { 0.0 } else { 1.0 },
        _ => |_, _| 0.0,
    }
}
fn ipow(a: i64, b: i64) -> i64 {
    let (mut b, mut x, mut r) = (b as u64, a, 1i64);
    while b > 0 { if b & 1 == 1 { r = r.wrapping_mul(x) } b >>= 1; if b > 0 { x = x.wrapping_mul(x) } }
    r
}
fn gcd(a: u64, b: u64) -> u64 { let (mut a, mut b) = (a, b); while b != 0 { let t = a % b; a = b; b = t } a }
fn i64_op(op: Bin) -> fn(i64, i64) -> i64 {
    match op {
        Bin::Add => |a, b| a.wrapping_add(b), Bin::Sub => |a, b| a.wrapping_sub(b), Bin::Mul => |a, b| a.wrapping_mul(b),
        Bin::FloorDiv => |a, b| if b == 0 { 0 } else { let q = a.wrapping_div(b); if a.wrapping_rem(b) != 0 && (a < 0) != (b < 0) { q.wrapping_sub(1) } else { q } },
        Bin::Mod => |a, b| if b == 0 { 0 } else { let r = a.wrapping_rem(b); if r != 0 && (r < 0) != (b < 0) { r.wrapping_add(b) } else { r } },
        Bin::Fmod => |a, b| if b == 0 { 0 } else { a.wrapping_rem(b) },
        Bin::Pow => ipow,
        Bin::Max | Bin::Fmax => |a, b| a.max(b), Bin::Min | Bin::Fmin => |a, b| a.min(b),
        Bin::Gcd => |a, b| gcd(a.unsigned_abs(), b.unsigned_abs()) as i64,
        Bin::Lcm => |a, b| { let (a, b) = (a.unsigned_abs(), b.unsigned_abs()); if a == 0 || b == 0 { 0 } else { (a / gcd(a, b)).wrapping_mul(b) as i64 } },
        Bin::And => |a, b| a & b, Bin::Or => |a, b| a | b, Bin::Xor => |a, b| a ^ b,
        Bin::Shl => |a, b| if (0..64).contains(&b) { a << b } else { 0 }, Bin::Shr => |a, b| if (0..64).contains(&b) { a >> b } else if a < 0 { -1 } else { 0 },
        _ => |_, _| 0,
    }
}
fn u64_op(op: Bin) -> fn(u64, u64) -> u64 {
    match op {
        Bin::Add => |a, b| a.wrapping_add(b), Bin::Sub => |a, b| a.wrapping_sub(b), Bin::Mul => |a, b| a.wrapping_mul(b),
        Bin::FloorDiv => |a, b| a.checked_div(b).unwrap_or(0), Bin::Mod | Bin::Fmod => |a, b| a.checked_rem(b).unwrap_or(0),
        Bin::Pow => |a, b| ipow(a as i64, b as i64) as u64,
        Bin::Max | Bin::Fmax => |a, b| a.max(b), Bin::Min | Bin::Fmin => |a, b| a.min(b), Bin::Gcd => gcd,
        Bin::Lcm => |a, b| if a == 0 || b == 0 { 0 } else { (a / gcd(a, b)).wrapping_mul(b) },
        Bin::And => |a, b| a & b, Bin::Or => |a, b| a | b, Bin::Xor => |a, b| a ^ b,
        Bin::Shl => |a, b| if b < 64 { a << b } else { 0 }, Bin::Shr => |a, b| if b < 64 { a >> b } else { 0 },
        _ => |_, _| 0,
    }
}
pub fn cmul(a: C, b: C) -> C { (a.0 * b.0 - a.1 * b.1, a.0 * b.1 + a.1 * b.0) }
pub fn cdiv(a: C, b: C) -> C {
    let (br, bi) = (b.0.abs(), b.1.abs());
    if br >= bi {
        if br == 0.0 && bi == 0.0 { return (a.0 / br, a.1 / bi) }
        let r = b.1 / b.0; let s = 1.0 / (b.0 + b.1 * r);
        ((a.0 + a.1 * r) * s, (a.1 - a.0 * r) * s)
    } else {
        let r = b.0 / b.1; let s = 1.0 / (b.1 + b.0 * r);
        ((a.0 * r + a.1) * s, (a.1 * r - a.0) * s)
    }
}
fn c_op(op: Bin) -> fn(C, C) -> C {
    match op {
        Bin::Add => |a, b| (a.0 + b.0, a.1 + b.1), Bin::Sub => |a, b| (a.0 - b.0, a.1 - b.1), Bin::Mul => cmul, Bin::Div => cdiv,
        Bin::Pow | Bin::FloatPow => |a, b| if a == (0.0, 0.0) { if b == (0.0, 0.0) { (1.0, 0.0) } else if b.0 > 0.0 { (0.0, 0.0) } else { (f64::NAN, f64::NAN) } } else { crate::cplx::pow(a, b).unwrap_or((f64::INFINITY, f64::NAN)) },
        Bin::Max | Bin::Fmax => |a, b| if a.0 > b.0 || (a.0 == b.0 && a.1 >= b.1) { a } else { b },
        Bin::Min | Bin::Fmin => |a, b| if a.0 < b.0 || (a.0 == b.0 && a.1 <= b.1) { a } else { b },
        _ => |_, _| (0.0, 0.0),
    }
}
fn cmp_op<T: PartialOrd>(op: Bin) -> fn(&T, &T) -> bool {
    match op { Bin::Eq => |a, b| a == b, Bin::Ne => |a, b| a != b, Bin::Lt => |a, b| a < b, Bin::Le => |a, b| a <= b, Bin::Gt => |a, b| a > b, _ => |a, b| a >= b }
}

fn no_loop<T>(vm: &mut Vm, name: &str) -> R<T> {
    vm.type_err(format!("ufunc '{name}' not supported for the input types, and the inputs could not be safely coerced to any supported types according to the casting rule ''safe''"))
}
fn no_types<T>(vm: &mut Vm, name: &str, a: Dt, b: Dt) -> R<T> {
    let code = |d: Dt| match d { Dt::Str(n) => format!("dtype('<U{n}')"), d => format!("dtype('{}')", d.name()) };
    let (x, y) = (code(a), code(b));
    raise_np(vm, "_UFuncNoLoopError", &format!("ufunc '{name}' did not contain a loop with signature matching types ({x}, {y}) -> None"))
}

/// `op` applied over the broadcast of two operands.
pub fn binary(vm: &mut Vm, op: Bin, x: Opnd, y: Opnd) -> R<Nd> {
    let dx = match &x { Opnd::Arr(a) => Some(a.dt), _ => None };
    let dy = match &y { Opnd::Arr(a) => Some(a.dt), _ => None };
    let mut dt = meet(vm, op, &x, &y)?;
    let strs = matches!(dt, Dt::Str(_));
    if strs && !matches!(op, Bin::Eq | Bin::Ne | Bin::Lt | Bin::Le | Bin::Gt | Bin::Ge | Bin::Add) {
        if op.is_logical() {} else { return no_types(vm, op.name(), dx.unwrap_or(Dt::I64), dy.unwrap_or(Dt::I64)) }
    }
    if strs && (dx.is_some_and(|d| !matches!(d, Dt::Str(_))) || dy.is_some_and(|d| !matches!(d, Dt::Str(_))) || dx.is_none() || dy.is_none()) {
        // strings and numbers never compare equal and cannot be added
        let shape = broadcast_shapes(vm, &[x.shape(), y.shape()])?;
        let n = checked_size(vm, &shape)?;
        if matches!(op, Bin::Eq | Bin::Ne) { budget(vm, Dt::Bool, n)?; return Ok(Nd::new(Dt::Bool, shape, Data::Bool(vec![op == Bin::Ne; n]))) }
        return no_types(vm, op.name(), dx.unwrap_or(Dt::I64), dy.unwrap_or(Dt::I64));
    }
    if dt.kind() != Kind::O {
        if op.floating() { dt = match dt.kind() { Kind::F => dt, Kind::C => return no_loop(vm, op.name()), _ => if dt.size() <= 2 && dt != Dt::Bool { Dt::F32 } else { Dt::F64 } } }
        match op {
            Bin::Div => dt = match dt.kind() { Kind::B | Kind::I | Kind::U => Dt::F64, _ => dt },
            Bin::Sub if dt == Dt::Bool => return vm.type_err("numpy boolean subtract, the `-` operator, is not supported, use the bitwise_xor, the `^` operator, or the logical_xor function instead."),
            Bin::FloorDiv | Bin::Mod | Bin::Fmod | Bin::Pow | Bin::Shl | Bin::Shr | Bin::Gcd | Bin::Lcm if dt == Dt::Bool => dt = Dt::I8,
            _ => {}
        }
        if matches!(op, Bin::And | Bin::Or | Bin::Xor | Bin::Shl | Bin::Shr | Bin::Gcd | Bin::Lcm) && !matches!(dt.kind(), Kind::B | Kind::I | Kind::U) { return no_loop(vm, op.name()) }
        if matches!(op, Bin::FloorDiv | Bin::Mod | Bin::Fmod) && dt.kind() == Kind::C { return no_loop(vm, op.name()) }
    }
    let shape = broadcast_shapes(vm, &[x.shape(), y.shape()])?;
    let n = checked_size(vm, &shape)?;
    let out = if op.is_cmp() || op.is_logical() { Dt::Bool } else { match (dt, op) { (Dt::Str(_), Bin::Add) => Dt::Str((dx.map_or(0, |d| d.size()) + dy.map_or(0, |d| d.size())) as u32 / 4), _ => dt } };
    budget(vm, out, n)?;
    // bring both sides to the loop dtype
    let into = if op.is_logical() { Dt::Bool } else { dt };
    let prep = |vm: &mut Vm, o: Opnd| -> R<Nd> {
        let a = match o {
            Opnd::Arr(a) => spread(&a, &shape),
            Opnd::Weak(_, v) => {
                let to = if into == Dt::Obj { Dt::Obj } else { into };
                let d = fill(vm, to, &[v])?;
                Nd::scalar(to, d)
            }
        };
        if a.dt == into || matches!(into, Dt::Str(_)) { return Ok(a) }
        if into == Dt::Bool && !a.dt.numeric() { return cast(vm, &a, Dt::Bool) }
        if into == Dt::Obj && a.dt != Dt::Obj { return cast(vm, &a, Dt::Obj) }
        Ok(a)
    };
    let (a, b) = (prep(vm, x)?, prep(vm, y)?);
    // signed against unsigned 64-bit compares exactly
    if op.is_cmp() && a.dt.is_int() && b.dt.is_int() && into.kind() == Kind::F {
        let wide = |vm: &mut Vm, a: &Nd| -> R<Vec<i128>> { vm.room(a.size().saturating_mul(16))?; Ok(if a.dt.kind() == Kind::U { a.u(vm)?.into_iter().map(|x| x as i128).collect() } else { a.i(vm)?.into_iter().map(|x| x as i128).collect() }) };
        let f = cmp_op::<i128>(op);
        return Ok(Nd::new(Dt::Bool, shape, Data::Bool(zip(&wide(vm, &a)?, &wide(vm, &b)?, n, f))));
    }
    let data = match into.kind() {
        Kind::B => {
            let (p, q) = (a.b(vm)?, b.b(vm)?);
            let f: fn(&bool, &bool) -> bool = match op {
                Bin::Add | Bin::Or | Bin::LogicalOr | Bin::Max | Bin::Fmax => |a, b| *a || *b,
                Bin::Mul | Bin::And | Bin::LogicalAnd | Bin::Min | Bin::Fmin => |a, b| *a && *b,
                Bin::Xor | Bin::LogicalXor => |a, b| a != b,
                op if op.is_cmp() => cmp_op::<bool>(op),
                _ => return no_loop(vm, op.name()),
            };
            Data::Bool(zip(&p, &q, n, f))
        }
        Kind::F => {
            let (p, q) = (a.f(vm)?, b.f(vm)?);
            if op.is_cmp() { let f = cmp_op::<f64>(op); Data::Bool(zip(&p, &q, n, f)) }
            else {
                let f = f64_op(op);
                let r = match op {
                    Bin::Add => zip(&p, &q, n, |a, b| a + b), Bin::Sub => zip(&p, &q, n, |a, b| a - b), Bin::Mul => zip(&p, &q, n, |a, b| a * b), Bin::Div => zip(&p, &q, n, |a, b| a / b),
                    _ => zip(&p, &q, n, |a, b| f(*a, *b)),
                };
                if out == Dt::F32 {
                    if op == Bin::Pow { Data::F32(zip(&p, &q, n, |a, b| (*a as f32).powf(*b as f32))) } else { Data::F32(r.into_iter().map(|x| x as f32).collect()) }
                } else { Data::F64(r) }
            }
        }
        Kind::I => {
            let (p, q) = (a.i(vm)?, b.i(vm)?);
            if op.is_cmp() { let f = cmp_op::<i64>(op); Data::Bool(zip(&p, &q, n, f)) }
            else {
                if op == Bin::Pow && q.iter().any(|x| *x < 0) { return vm.value_err("Integers to negative integer powers are not allowed.") }
                let f = i64_op(op);
                let r = match op { Bin::Add => zip(&p, &q, n, |a, b| a.wrapping_add(*b)), _ => zip(&p, &q, n, |a, b| f(*a, *b)) };
                Nd::new(Dt::I64, vec![r.len()], Data::I64(r)).converted(vm, out)?
            }
        }
        Kind::U => {
            let (p, q) = (a.u(vm)?, b.u(vm)?);
            if op.is_cmp() { let f = cmp_op::<u64>(op); Data::Bool(zip(&p, &q, n, f)) }
            else { let f = u64_op(op); let r = zip(&p, &q, n, |a, b| f(*a, *b)); Nd::new(Dt::U64, vec![r.len()], Data::U64(r)).converted(vm, out)? }
        }
        Kind::C => {
            let (p, q) = (a.c(vm)?, b.c(vm)?);
            if op.is_cmp() {
                let f: fn(&C, &C) -> bool = match op { Bin::Eq => |a, b| a == b, Bin::Ne => |a, b| a != b, Bin::Lt => |a, b| a < b, Bin::Le => |a, b| a <= b, Bin::Gt => |a, b| a > b, _ => |a, b| a >= b };
                Data::Bool(zip(&p, &q, n, f))
            } else { let f = c_op(op); Data::C128(zip(&p, &q, n, |a, b| f(*a, *b))) }
        }
        Kind::S => {
            let s = |vm: &mut Vm, a: &Nd| -> R<Vec<Rc<str>>> { Ok(match a.data(vm)? { Data::Str(v) => v, _ => vec![] }) };
            let (p, q) = (s(vm, &a)?, s(vm, &b)?);
            if op == Bin::Add {
                let sum = |v: &[Rc<str>]| v.iter().map(|t| t.len()).sum::<usize>().saturating_mul(n / v.len().max(1));
                vm.room(sum(&p).saturating_add(sum(&q)))?;
            }
            if op == Bin::Add { Data::Str(zip(&p, &q, n, |a, b| Rc::from(format!("{a}{b}").as_str()))) }
            else if op.is_logical() { let f: fn(bool, bool) -> bool = match op { Bin::LogicalAnd => |a, b| a && b, Bin::LogicalOr => |a, b| a || b, _ => |a, b| a != b }; Data::Bool(zip(&p, &q, n, |a, b| f(!a.is_empty(), !b.is_empty()))) }
            else { let f = cmp_op::<Rc<str>>(op); Data::Bool(zip(&p, &q, n, f)) }
        }
        Kind::O => {
            let o = |vm: &mut Vm, a: &Nd| -> R<Vec<Val>> { vm.room(a.size().saturating_mul(esize(Dt::Obj)))?; Ok(match a.data(vm)? { Data::Obj(v) => v, d => elements(vm, &d)? }) };
            let (p, q) = (o(vm, &a)?, o(vm, &b)?);
            let r = vm.nested(|vm| {
            let mut r = Vec::with_capacity(n);
            for i in 0..n {
                vm.tick(1)?;
                let (x, y) = (&p[i.min(p.len().saturating_sub(1))], &q[i.min(q.len().saturating_sub(1))]);
                let v = if let Some(k) = op.py() { vm.binop(k, x, y, false)? }
                else if op.is_cmp() {
                    let c = match op { Bin::Eq => CmpOp::Eq, Bin::Ne => CmpOp::Ne, Bin::Lt => CmpOp::Lt, Bin::Le => CmpOp::Le, Bin::Gt => CmpOp::Gt, _ => CmpOp::Ge };
                    let v = vm.compare(c, x, y)?;
                    Val::bool(vm.truth(&v)?)
                } else if op.is_logical() {
                    let (s, t) = (vm.truth(x)?, vm.truth(y)?);
                    Val::Bool(match op { Bin::LogicalAnd => Flag::new(s && t), Bin::LogicalOr => Flag::new(s || t), _ => Flag::new(s != t) })
                } else if matches!(op, Bin::Max | Bin::Fmax | Bin::Min | Bin::Fmin) {
                    let c = if matches!(op, Bin::Max | Bin::Fmax) { CmpOp::Ge } else { CmpOp::Le };
                    let v = vm.compare(c, x, y)?;
                    if vm.truth(&v)? { x.clone() } else { y.clone() }
                } else { return no_loop(vm, op.name()) };
                r.push(v);
            }
            Ok(r)
            })?;
            if out == Dt::Bool { Data::Bool(r.iter().map(|x| matches!(x, Val::Bool(Flag::T))).collect()) } else { Data::Obj(r) }
        }
    };
    Ok(Nd::new(out, shape, data))
}
/// `op(a, b)` for Python values; scalars in, scalar out. `None`: not array-like.
pub fn binary_vals(vm: &mut Vm, op: Bin, a: &Val, b: &Val) -> R<Option<Val>> {
    let Some(x) = operand(vm, a)? else { return Ok(None) };
    let Some(y) = operand(vm, b)? else { return Ok(None) };
    let r = binary(vm, op, x, y)?;
    r.ret(vm).map(Some)
}
fn rank(d: Dt) -> u8 { match d.kind() { Kind::B => 0, Kind::U => 1, Kind::I => 2, Kind::F => 3, Kind::C => 4, Kind::S => 5, Kind::O => 6 } }
/// numpy's `same_kind` casting rule.
pub fn can_cast(from: Dt, to: Dt) -> bool { from == to || to == Dt::Obj || rank(from) <= rank(to) && from != Dt::Obj }
pub fn cast_error<T>(vm: &mut Vm, name: &str, from: Dt, to: Dt) -> R<T> {
    raise_np(vm, "_UFuncOutputCastingError", &format!("Cannot cast ufunc '{name}' output from dtype('{}') to dtype('{}') with casting rule 'same_kind'", from.name(), to.name()))
}
/// `x op= b`. `false`: `b` is not array-like.
pub fn inplace(vm: &mut Vm, op: Bin, x: &Nd, b: &Val) -> R<bool> {
    x.writable(vm)?;
    let Some(y) = operand(vm, b)? else { return Ok(false) };
    let r = binary(vm, op, Opnd::Arr(x.clone()), y)?;
    write_out(vm, op.name(), &r, x, None)?;
    Ok(true)
}
/// Store a ufunc result into an `out=` array (where `mask` is true).
pub fn write_out(vm: &mut Vm, name: &str, r: &Nd, out: &Nd, mask: Option<&Nd>) -> R<()> {
    out.writable(vm)?;
    let s = broadcast_shapes(vm, &[&r.shape, &out.shape])?;
    if s != out.shape { return vm.value_err(format!("non-broadcastable output operand with shape {} doesn't match the broadcast shape {}", shape_text(&out.shape), shape_text(&s))) }
    if !can_cast(r.dt, out.dt) { return cast_error(vm, name, r.dt, out.dt) }
    let v = broadcast_view(r, &out.shape);
    let v = if v.dt == out.dt { v.data(vm)? } else { let a = v.copy(vm)?; cast(vm, &a, out.dt)?.data(vm)? };
    match mask {
        None => out.buf.borrow_mut().scatter(out.offsets(), &v),
        Some(m) => {
            let m = broadcast_view(m, &out.shape).b(vm)?;
            vm.room(m.len().saturating_mul(16))?;
            let ix: Vec<usize> = out.offsets().zip(&m).filter(|x| *x.1).map(|x| x.0).collect();
            let src = v.gather(m.iter().enumerate().filter(|x| *x.1).map(|x| x.0));
            out.buf.borrow_mut().scatter(ix.into_iter(), &src);
        }
    }
    Ok(())
}

// ----------------------------------------------------------------------------------------- unary

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Un { Negative, Positive, Abs, Fabs, Sign, Exp, Exp2, Expm1, Log, Log2, Log10, Log1p, Sqrt, Cbrt, Square, Reciprocal, Sin, Cos, Tan, Asin, Acos, Atan, Sinh, Cosh, Tanh, Asinh, Acosh, Atanh, Floor, Ceil, Trunc, Rint, IsNan, IsInf, IsFinite, IsPosInf, IsNegInf, Signbit, LogicalNot, Invert, Conj, Degrees, Radians, Real, Imag, Spacing, Erf, Erfc, Lgamma }

pub const UNS: &[(&str, Un)] = &[("negative", Un::Negative), ("positive", Un::Positive), ("absolute", Un::Abs), ("fabs", Un::Fabs), ("sign", Un::Sign), ("exp", Un::Exp), ("exp2", Un::Exp2), ("expm1", Un::Expm1), ("log", Un::Log), ("log2", Un::Log2), ("log10", Un::Log10), ("log1p", Un::Log1p),
    ("sqrt", Un::Sqrt), ("cbrt", Un::Cbrt), ("square", Un::Square), ("reciprocal", Un::Reciprocal), ("sin", Un::Sin), ("cos", Un::Cos), ("tan", Un::Tan), ("arcsin", Un::Asin), ("arccos", Un::Acos), ("arctan", Un::Atan), ("sinh", Un::Sinh), ("cosh", Un::Cosh), ("tanh", Un::Tanh), ("arcsinh", Un::Asinh), ("arccosh", Un::Acosh), ("arctanh", Un::Atanh),
    ("floor", Un::Floor), ("ceil", Un::Ceil), ("trunc", Un::Trunc), ("rint", Un::Rint), ("isnan", Un::IsNan), ("isinf", Un::IsInf), ("isfinite", Un::IsFinite), ("isposinf", Un::IsPosInf), ("isneginf", Un::IsNegInf), ("signbit", Un::Signbit), ("logical_not", Un::LogicalNot), ("invert", Un::Invert), ("conjugate", Un::Conj), ("degrees", Un::Degrees), ("radians", Un::Radians), ("real", Un::Real), ("imag", Un::Imag), ("spacing", Un::Spacing), ("_erf", Un::Erf), ("_erfc", Un::Erfc), ("_lgamma", Un::Lgamma)];

impl Un { pub fn name(self) -> &'static str { UNS.iter().find(|x| x.1 == self).map_or("?", |x| x.0) } }

fn f_un(op: Un) -> fn(f64) -> f64 {
    match op {
        Un::Negative => |x| -x, Un::Positive => |x| x, Un::Abs | Un::Fabs => f64::abs, Un::Sign => |x| if x > 0.0 { 1.0 } else if x < 0.0 { -1.0 } else if x == 0.0 { 0.0 } else { x },
        Un::Exp => f64::exp, Un::Exp2 => f64::exp2, Un::Expm1 => f64::exp_m1, Un::Log => f64::ln, Un::Log2 => f64::log2, Un::Log10 => f64::log10, Un::Log1p => f64::ln_1p, Un::Sqrt => f64::sqrt, Un::Cbrt => f64::cbrt,
        Un::Square => |x| x * x, Un::Reciprocal => |x| 1.0 / x, Un::Sin => f64::sin, Un::Cos => f64::cos, Un::Tan => f64::tan, Un::Asin => f64::asin, Un::Acos => f64::acos, Un::Atan => f64::atan,
        Un::Sinh => f64::sinh, Un::Cosh => f64::cosh, Un::Tanh => f64::tanh, Un::Asinh => f64::asinh, Un::Acosh => f64::acosh, Un::Atanh => f64::atanh,
        Un::Floor => f64::floor, Un::Ceil => f64::ceil, Un::Trunc => f64::trunc, Un::Rint => f64::round_ties_even,
        Un::Degrees => |x| x * (180.0 / std::f64::consts::PI), Un::Radians => |x| x * (std::f64::consts::PI / 180.0),
        Un::Spacing => |x| if x.is_infinite() || x.is_nan() { f64::NAN } else { let b = x.to_bits(); f64::from_bits(b + 1) - x },
        Un::Erf => libm::erf, Un::Erfc => libm::erfc, Un::Lgamma => libm::lgamma,
        _ => |x| x,
    }
}
fn c_sqrt((a, b): C) -> C {
    if a == 0.0 && b == 0.0 { return (0.0, b) }
    let m = a.hypot(b);
    if a >= 0.0 { let r = ((m + a) * 0.5).sqrt(); (r, b / (2.0 * r)) } else { let i = ((m - a) * 0.5).sqrt().copysign(b); (b / (2.0 * i), i) }
}
fn c_reciprocal((a, b): C) -> C {
    if b.abs() <= a.abs() { let r = b / a; let d = a + b * r; (1.0 / d, -r / d) } else { let r = a / b; let d = a * r + b; (r / d, -1.0 / d) }
}
fn c_exp((a, b): C) -> C { let e = a.exp(); if b == 0.0 { (e, b) } else { (e * b.cos(), e * b.sin()) } }
fn c_log((a, b): C) -> C { (a.hypot(b).ln(), b.atan2(a)) }

/// A ufunc of one input, keeping the shape.
pub fn unary(vm: &mut Vm, op: Un, a: &Nd) -> R<Nd> {
    use Un::*;
    let n = a.size();
    let d = a.dt;
    let out = |vm: &mut Vm, t: Dt| budget(vm, t, n);
    let shape = a.shape.clone();
    let done = |t: Dt, data: Data| Ok(Nd::new(t, shape.clone(), data));
    if d == Dt::Obj {
        out(vm, Dt::Obj)?;
        let v = match a.data(vm)? { Data::Obj(v) => v, _ => vec![] };
        if matches!(op, Negative | Positive | Invert | Abs) {
            let mut r = Vec::with_capacity(n);
            vm.nested(|vm| { for x in &v { vm.tick(1)?; r.push(match op { Negative => vm.unary(UnOp::Neg, x)?, Positive => vm.unary(UnOp::Pos, x)?, Invert => vm.unary(UnOp::Inv, x)?, _ => { let f = crate::builtins::native_func("builtins", "abs"); match f { Some(f) => vm.call(&f, std::slice::from_ref(x), NO_KW)?, None => x.clone() } } }) } Ok(()) })?;
            return done(Dt::Obj, Data::Obj(r));
        }
        if op == LogicalNot { let mut r = vec![]; for x in &v { r.push(!vm.nested(|vm| vm.truth(x))?) } return done(Dt::Bool, Data::Bool(r)) }
        let t = v.first().map_or("float".to_string(), |x| vm.type_name(x));
        if matches!(op, IsNan | IsInf | IsFinite) { return no_loop(vm, op.name()) }
        return vm.type_err(format!("loop of ufunc does not support argument 0 of type {t} which has no callable {} method", op.name()));
    }
    if matches!(d, Dt::Str(_)) { return no_loop(vm, op.name()) }
    match op {
        IsNan | IsInf | IsFinite | IsPosInf | IsNegInf | Signbit => {
            out(vm, Dt::Bool)?;
            let r = if d.kind() == Kind::C {
                a.c(vm)?.into_iter().map(|x| match op { IsNan => x.0.is_nan() || x.1.is_nan(), IsInf => x.0.is_infinite() || x.1.is_infinite(), IsFinite => x.0.is_finite() && x.1.is_finite(), _ => false }).collect()
            } else {
                let f: fn(f64) -> bool = match op { IsNan => f64::is_nan, IsInf => f64::is_infinite, IsFinite => f64::is_finite, IsPosInf => |x| x == f64::INFINITY, IsNegInf => |x| x == f64::NEG_INFINITY, _ => f64::is_sign_negative };
                a.f(vm)?.into_iter().map(f).collect()
            };
            done(Dt::Bool, Data::Bool(r))
        }
        LogicalNot => { out(vm, Dt::Bool)?; done(Dt::Bool, Data::Bool(a.b(vm)?.into_iter().map(|x| !x).collect())) }
        Real | Imag if d.kind() != Kind::C => {
            out(vm, d)?;
            if op == Real { done(d, a.data(vm)?) } else { done(d, Data::zeros(d, n)) }
        }
        Real => { out(vm, Dt::F64)?; done(Dt::F64, Data::F64(a.c(vm)?.into_iter().map(|x| x.0).collect())) }
        Imag => { out(vm, Dt::F64)?; done(Dt::F64, Data::F64(a.c(vm)?.into_iter().map(|x| x.1).collect())) }
        _ if d.kind() == Kind::C => {
            let v = a.c(vm)?;
            match op {
                Abs => { out(vm, Dt::F64)?; done(Dt::F64, Data::F64(v.into_iter().map(|x| x.0.hypot(x.1)).collect())) }
                Negative | Positive | Conj | Exp | Log | Log2 | Log10 | Sqrt | Square | Reciprocal | Sign | Rint | Sin | Cos => {
                    out(vm, Dt::C128)?;
                    let f: fn(C) -> C = match op {
                        Negative => |x| (-x.0, -x.1), Positive => |x| x, Conj => |x| (x.0, -x.1), Exp => c_exp, Log => c_log,
                        Log2 => |x| { let l = c_log(x); (l.0 / std::f64::consts::LN_2, l.1 / std::f64::consts::LN_2) }, Log10 => |x| { let l = c_log(x); (l.0 / std::f64::consts::LN_10, l.1 / std::f64::consts::LN_10) },
                        Sqrt => c_sqrt, Square => |x| cmul(x, x), Reciprocal => c_reciprocal, Sign => |x| { let m = x.0.hypot(x.1); if m == 0.0 { (0.0, 0.0) } else { (x.0 / m, x.1 / m) } },
                        Rint => |x| (x.0.round_ties_even(), x.1.round_ties_even()),
                        Sin => |x| (x.0.sin() * x.1.cosh(), x.0.cos() * x.1.sinh()), _ => |x| (x.0.cos() * x.1.cosh(), -(x.0.sin() * x.1.sinh())),
                    };
                    done(Dt::C128, Data::C128(v.into_iter().map(f).collect()))
                }
                _ => no_loop(vm, op.name()),
            }
        }
        Invert => match d.kind() {
            Kind::B => { out(vm, d)?; done(d, Data::Bool(a.b(vm)?.into_iter().map(|x| !x).collect())) }
            Kind::I | Kind::U => { out(vm, d)?; let r = Nd::new(Dt::I64, vec![n], Data::I64(a.i(vm)?.into_iter().map(|x| !x).collect())).converted(vm, d)?; done(d, r) }
            _ => no_loop(vm, "invert"),
        },
        Negative | Positive | Abs | Sign | Square | Floor | Ceil | Trunc | Conj | Rint | Reciprocal if d.kind() != Kind::F && !(op == Rint) => {
            if d == Dt::Bool {
                if op == Conj { out(vm, Dt::I8)?; return done(Dt::I8, a.converted(vm, Dt::I8)?) }
                if op == Negative { return vm.type_err("The numpy boolean negative, the `-` operator, is not supported, use the `~` operator or the logical_not function instead.") }
                if matches!(op, Sign | Positive) { return raise_np(vm, "_UFuncNoLoopError", &format!("ufunc '{}' did not contain a loop with signature matching types <class 'numpy.dtypes.BoolDType'> -> None", op.name())) }
                let t = if matches!(op, Square | Reciprocal) { Dt::I8 } else { d };
                out(vm, t)?;
                return done(t, a.converted(vm, t)?);
            }
            out(vm, d)?;
            let f: fn(i64) -> i64 = match op { Negative => |x| x.wrapping_neg(), Abs => |x| x.wrapping_abs(), Sign => |x| x.signum(), Square => |x| x.wrapping_mul(x), Reciprocal => |x| if x == 1 || x == -1 { x } else { 0 }, _ => |x| x };
            // 1/0 gives the smallest value of the two widest signed types, as the hardware does
            let zero = match d { Dt::I32 => i32::MIN as i64, Dt::I64 => i64::MIN, _ => 0 };
            let r = if d.kind() == Kind::U { let v = a.u(vm)?.into_iter().map(|x| f(x as i64) as u64).collect::<Vec<_>>(); Nd::new(Dt::U64, vec![n], Data::U64(if matches!(op, Abs) { a.u(vm)? } else if op == Reciprocal { a.u(vm)?.into_iter().map(|x| (x == 1) as u64).collect() } else if op == Sign { a.u(vm)?.into_iter().map(|x| (x > 0) as u64).collect() } else { v })).converted(vm, d)? }
            else { Nd::new(Dt::I64, vec![n], Data::I64(a.i(vm)?.into_iter().map(|x| if x == 0 && op == Reciprocal { zero } else { f(x) }).collect())).converted(vm, d)? };
            done(d, r)
        }
        _ => {
            // float loops: small integers and bools use single precision
            let t = match d.kind() { Kind::F => d, _ => if d.size() <= 2 && d != Dt::Bool { Dt::F32 } else { Dt::F64 } };
            out(vm, t)?;
            let f = f_un(op);
            let v = a.f(vm)?;
            if t == Dt::F32 {
                let g: Option<fn(f32) -> f32> = match op { Exp => Some(f32::exp), Log => Some(f32::ln), Sin => Some(f32::sin), Cos => Some(f32::cos), Tanh => Some(f32::tanh), _ => None };
                return done(t, Data::F32(match g { Some(g) => v.into_iter().map(|x| g(x as f32)).collect(), None => v.into_iter().map(|x| f(x) as f32).collect() }));
            }
            let r: Vec<f64> = match op { Sqrt => v.into_iter().map(f64::sqrt).collect(), _ => v.into_iter().map(f).collect() };
            done(t, Data::F64(r))
        }
    }
}
/// A ufunc of one input for a Python value.
pub fn unary_val(vm: &mut Vm, op: Un, v: &Val) -> R<Val> {
    let a = from_val(vm, v, None)?;
    unary(vm, op, &a)?.ret(vm)
}
/// `np.round(a, decimals)`.
pub fn round(vm: &mut Vm, a: &Nd, decimals: i64) -> R<Nd> {
    let n = a.size();
    match a.dt.kind() {
        Kind::F | Kind::C => {}
        Kind::B if decimals == 0 => return unary(vm, Un::Rint, a),
        Kind::B => return cast_error(vm, if decimals > 0 { "multiply" } else { "divide" }, Dt::F64, Dt::Bool),
        Kind::I | Kind::U if decimals >= 0 => return a.copy(vm),
        Kind::I | Kind::U => {
            budget(vm, a.dt, n)?;
            let p = 10f64.powi((-decimals).min(400) as i32);
            let r = a.i(vm)?.into_iter().map(|x| f2i((x as f64 / p).round_ties_even() * p)).collect();
            let d = Nd::new(Dt::I64, vec![n], Data::I64(r)).converted(vm, a.dt)?;
            return Ok(Nd::new(a.dt, a.shape.clone(), d));
        }
        _ => return no_loop(vm, "rint"),
    }
    budget(vm, a.dt, n)?;
    let d = decimals.clamp(-400, 400) as i32;
    let p = 10f64.powi(d.unsigned_abs() as i32);
    let r = |x: f64| if d == 0 { x.round_ties_even() } else if d > 0 { (x * p).round_ties_even() / p } else { (x / p).round_ties_even() * p };
    let data = match a.dt {
        Dt::C128 => Data::C128(a.c(vm)?.into_iter().map(|x| (r(x.0), r(x.1))).collect()),
        Dt::F32 => { let p = p as f32; Data::F32(a.f(vm)?.into_iter().map(|x| { let x = x as f32; if d == 0 { x.round_ties_even() } else if d > 0 { (x * p).round_ties_even() / p } else { (x / p).round_ties_even() * p } }).collect()) }
        _ => Data::F64(a.f(vm)?.into_iter().map(r).collect()),
    };
    Ok(Nd::new(a.dt, a.shape.clone(), data))
}
