//! Shared semantic handlers; no source metadata or VM state on the happy path.
use crate::bytecode::{Binary, Compare, Unary};
use ptl_rt::{
    num::{Number, NumericFault},
    *,
};
use std::cmp::Ordering;
/// Ordinary generic integer handler. Unsupported/overflow cases use the full semantic path.
#[inline]
pub fn int_binary(op: Binary, x: i64, y: i64) -> Option<i64> {
    use Binary::*;
    match op {
        Add => x.checked_add(y),
        Sub => x.checked_sub(y),
        Mul => x.checked_mul(y),
        BitAnd => Some(x & y),
        BitOr => Some(x | y),
        BitXor => Some(x ^ y),
        Mod if y != 0 && !(x == i64::MIN && y == -1) => {
            let r = x % y;
            Some(if r != 0 && (r < 0) != (y < 0) {
                r + y
            } else {
                r
            })
        }
        FloorDiv if y != 0 && !(x == i64::MIN && y == -1) => {
            let q = x / y;
            let r = x % y;
            Some(if r != 0 && (r < 0) != (y < 0) {
                q - 1
            } else {
                q
            })
        }
        _ => None,
    }
}
#[inline]
pub fn int_compare(op: Compare, x: i64, y: i64) -> Option<bool> {
    use Compare::*;
    match op {
        Eq => Some(x == y),
        Ne => Some(x != y),
        Lt => Some(x < y),
        Le => Some(x <= y),
        Gt => Some(x > y),
        Ge => Some(x >= y),
        _ => None,
    }
}
/// Results at least this big are checked against a sandbox memory budget.
pub const LARGE: usize = 1 << 16;

#[inline]
pub fn binary(op: Binary, a: &Value, b: &Value) -> RtResult<Value> {
    use Binary::*;
    if let (Value::Int(x), Value::Int(y)) = (a, b) {
        let result = match op {
            Add => x.checked_add(*y),
            Sub => x.checked_sub(*y),
            Mul => x.checked_mul(*y),
            BitAnd => Some(x & y),
            BitOr => Some(x | y),
            BitXor => Some(x ^ y),
            Mod if *y != 0 && !(*x == i64::MIN && *y == -1) => {
                let r = x % y;
                Some(if r != 0 && (r < 0) != (*y < 0) {
                    r + y
                } else {
                    r
                })
            }
            FloorDiv if *y != 0 && !(*x == i64::MIN && *y == -1) => {
                let q = x / y;
                let r = x % y;
                Some(if r != 0 && (r < 0) != (*y < 0) {
                    q - 1
                } else {
                    q
                })
            }
            _ => return numeric_binary(op, a, b),
        };
        return result
            .map(Value::Int)
            .ok_or_else(|| NumericFault::OutOfRange.into_fault(op.text(), true));
    }
    numeric_binary(op, a, b)
}
#[inline]
fn numeric_binary(op: Binary, a: &Value, b: &Value) -> RtResult<Value> {
    use Binary::*;

    if (matches!(a, Value::Record(_)) || matches!(b, Value::Record(_))) && (py::is_handle(a) || py::is_handle(b)) {
        return py::binary(op.text(), a, b);
    }
    if matches!(a, Value::Tensor(_)) || matches!(b, Value::Tensor(_)) {
        return tensor::binary(op.text(), a, b);
    }
    if op == Add {
        // Sandbox memory budget: refuse huge concatenations before they exist (R224).
        let n = match (a, b) {
            (Value::Str(x), Value::Str(y)) => x.byte_len() + y.byte_len(),
            (Value::List(x), Value::List(y)) => (x.len() + y.len()) * std::mem::size_of::<Value>(),
            (Value::Tuple(x), Value::Tuple(y)) => (x.len() + y.len()) * std::mem::size_of::<Value>(),
            _ => 0,
        };
        if n >= LARGE {
            ptl_rt::sandbox::reserve(n)?;
        }
    }
    match (op, a, b) {
        (Add, Value::Str(x), Value::Str(y)) => return Ok(Value::Str(Str::concat(x, y))),
        (Add, Value::Str(x), y) => return Ok(Value::Str(Str::concat(x, &Str::new(&fmt::str(y))))),
        (Add, x, Value::Str(y)) => return Ok(Value::Str(Str::concat(&Str::new(&fmt::str(x)), y))),
        (Add, Value::List(x), Value::List(y)) => return Ok(Value::List(x.concat(y))),
        (Add, Value::Tuple(x), Value::Tuple(y)) => return Ok(Value::Tuple(x.concat(y))),
        (Mul, Value::Str(x), Value::Int(n)) | (Mul, Value::Int(n), Value::Str(x)) => {
            return x.repeat(*n).map(Value::Str)
        }
        (Mul, Value::List(x), Value::Int(n)) | (Mul, Value::Int(n), Value::List(x)) => {
            return x.repeat(*n).map(Value::List)
        }
        (Mul, Value::Tuple(x), Value::Int(n)) | (Mul, Value::Int(n), Value::Tuple(x)) => {
            return x.repeat(*n).map(Value::Tuple)
        }
        (BitOr, Value::Set(x), Value::Set(y)) => return Ok(Value::Set(x.union(y))),
        (BitAnd, Value::Set(x), Value::Set(y)) => return Ok(Value::Set(x.intersection(y))),
        (Sub, Value::Set(x), Value::Set(y)) => return Ok(Value::Set(x.difference(y))),
        (BitXor, Value::Set(x), Value::Set(y)) => return Ok(Value::Set(x.symmetric_difference(y))),
        _ => {}
    }
    if a.is_none() || b.is_none() {
        return Err(Fault::new("R215", "None used in an operation")
            .with_hint("check `is None` before using the value"));
    }
    let int = matches!((a, b), (Value::Int(_), Value::Int(_)));
    let x = Number::from_value(a).map_err(|e| e.into_fault(op.text(), int))?;
    let y = Number::from_value(b).map_err(|e| e.into_fault(op.text(), int))?;
    let v = match op {
        Add => x.add(y),
        Sub => x.sub(y),
        Mul => x.mul(y),
        Div => x.true_div(y),
        FloorDiv => x.floor_div(y),
        Mod => x.modulo(y),
        Pow => x.pow(y),
        BitAnd => x.bit_and(y),
        BitOr => x.bit_or(y),
        BitXor => x.bit_xor(y),
        Shl => x.shl(y),
        Shr => x.shr(y),
        MatMul => return Err(Fault::wrong_type("@ requires tensors")),
    };
    v.map(Number::into_value)
        .map_err(|e| e.into_fault(op.text(), matches!((a, b), (Value::Int(_), Value::Int(_)))))
}
#[inline]
pub fn unary(op: Unary, v: &Value) -> RtResult<Value> {
    if op == Unary::Not {
        return v.as_bool().map(|x| Value::Bool(!x));
    }
    if py::is_handle(v) {
        return py::unary(
            match op {
                Unary::Neg => "-",
                Unary::Pos => "+",
                _ => "~",
            },
            v,
        );
    }
    if matches!(v, Value::Tensor(_)) {
        return tensor::unary(
            match op {
                Unary::Neg => "-",
                Unary::Pos => "+",
                _ => "~",
            },
            v,
        );
    }
    if v.is_none() {
        return Err(Fault::new("R215", "None used in a numeric operation"));
    }
    let text = match op {
        Unary::Neg => "-",
        Unary::Pos => "+",
        Unary::Invert => "~",
        Unary::Not => "not",
    };
    let n = Number::from_value(v).map_err(|e| e.into_fault(text, matches!(v, Value::Int(_))))?;
    match op {
        Unary::Neg => n.neg(),
        Unary::Pos => Ok(n),
        Unary::Invert => n.bit_not(),
        Unary::Not => unreachable!(),
    }
    .map(Number::into_value)
    .map_err(|e: NumericFault| e.into_fault(text, matches!(v, Value::Int(_))))
}
#[inline]
pub fn compare(op: Compare, a: &Value, b: &Value) -> RtResult<Value> {
    use Compare::*;
    if let (Value::Int(a), Value::Int(b)) = (a, b) {
        let r = match op {
            Eq => Some(a == b),
            Ne => Some(a != b),
            Lt => Some(a < b),
            Le => Some(a <= b),
            Gt => Some(a > b),
            Ge => Some(a >= b),
            _ => None,
        };
        if let Some(r) = r {
            return Ok(Value::Bool(r));
        }
    }
    if matches!(op, Eq | Ne | Lt | Le | Gt | Ge)
        && (matches!(a, Value::Record(_)) || matches!(b, Value::Record(_)))
        && (py::is_handle(a) || py::is_handle(b))
    {
        let name = match op {
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            _ => ">=",
        };
        return py::compare(name, a, b);
    }
    if matches!(a, Value::Tensor(_)) || matches!(b, Value::Tensor(_)) {
        let name = match op {
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            _ => "",
        };
        if !name.is_empty() {
            return tensor::binary(name, a, b);
        }
    }
    if let (Value::Set(x), Value::Set(y)) = (a, b) {
        let r = match op {
            Compare::Lt => Some(x.len() < y.len() && x.is_subset(y)),
            Compare::Le => Some(x.is_subset(y)),
            Compare::Gt => Some(x.len() > y.len() && x.is_superset(y)),
            Compare::Ge => Some(x.is_superset(y)),
            _ => None,
        };
        if let Some(r) = r {
            return Ok(Value::Bool(r));
        }
    }
    let r = match op {
        Eq => a.py_eq(b),
        Ne => !a.py_eq(b),
        Is => a.is_none() && b.is_none(),
        IsNot => !(a.is_none() && b.is_none()),
        In => b.contains(a)?,
        NotIn => !b.contains(a)?,
        Lt => a.py_cmp(b)? == Ordering::Less,
        Le => a.py_cmp(b)? != Ordering::Greater,
        Gt => a.py_cmp(b)? == Ordering::Greater,
        Ge => a.py_cmp(b)? != Ordering::Less,
    };
    if let Some(f) = ptl_rt::sandbox::tripped() {
        return Err(f);
    }
    Ok(Value::Bool(r))
}
pub fn integer(v: &Value) -> RtResult<i64> {
    match v {
        Value::Int(i) => Ok(*i),
        Value::Bool(b) => Ok(i64::from(*b)),
        _ => Err(Fault::wrong_type("index or slice bound must be int")),
    }
}
pub fn bound(v: &Value) -> RtResult<Option<i64>> {
    if v.is_none() {
        Ok(None)
    } else {
        integer(v).map(Some)
    }
}
pub fn attr(v: &Value, n: &str) -> RtResult<Value> {
    match v {
        Value::Record(_) if ptl_rt::py::is_handle(v) => ptl_rt::py::getattr(v, n),
        Value::Record(r) => r.get(n).cloned(),
        Value::Tensor(t) => t.attribute(n),
        Value::None => Err(Fault::new("R215", "None has no attributes")),
        _ => Err(Fault::wrong_type(format!(
            "{} has no attribute {n}",
            v.type_name()
        ))),
    }
}
pub fn set_attr(v: &mut Value, n: &str, x: Value) -> RtResult<()> {
    match v {
        Value::Record(r) => r.set(n, x),
        _ => Err(Fault::wrong_type("field assignment requires a record")),
    }
}
pub fn del_index(v: &mut Value, i: &Value) -> RtResult<()> {
    match v {
        Value::List(x) => x.del(integer(i)?),
        Value::Dict(d) => d.del(i),
        _ => Err(Fault::wrong_type("del requires a list or dict")),
    }
}
pub fn set_slice(v: &mut Value, a: &Value, b: &Value, c: &Value, x: &Value) -> RtResult<()> {
    match v {
        Value::List(xs) => xs.set_slice(bound(a)?, bound(b)?, bound(c)?, x.iter()?.collect()),
        _ => Err(Fault::wrong_type("slice assignment requires a list")),
    }
}
pub fn del_slice(v: &mut Value, a: &Value, b: &Value, c: &Value) -> RtResult<()> {
    match v {
        Value::List(xs) => xs.del_slice(bound(a)?, bound(b)?, bound(c)?),
        _ => Err(Fault::wrong_type("slice deletion requires a list")),
    }
}

fn container_ptr(v: &Value) -> Option<usize> {
    match v {
        Value::List(xs) => Some(xs.as_slice().as_ptr() as usize ^ (xs.len().wrapping_mul(31))),
        Value::Tuple(xs) => Some(xs.as_slice().as_ptr() as usize ^ (xs.len().wrapping_mul(37)) ^ 1),
        Value::Record(r) => Some(r.values().as_ptr() as usize ^ (r.values().len().wrapping_mul(41)) ^ 2),
        _ => None,
    }
}

fn has_tensor(v: &Value) -> bool {
    match v {
        Value::Tensor(_) => return true,
        Value::List(_) | Value::Tuple(_) | Value::Record(_) => {}
        _ => return false,
    }
    let mut stack = vec![v];
    let mut seen: Option<std::collections::HashSet<usize>> = None;
    let mut steps: usize = 0;
    while let Some(cur) = stack.pop() {
        match cur {
            Value::Tensor(_) => return true,
            Value::List(xs) => {
                steps += 1;
                if steps > 64 {
                    if let Some(p) = container_ptr(cur) {
                        if !seen.get_or_insert_with(Default::default).insert(p) {
                            continue;
                        }
                    }
                    if steps & 63 == 0 && ptl_rt::sandbox::charge(64).is_err() {
                        return false;
                    }
                }
                for item in xs.iter() {
                    if matches!(item, Value::Tensor(_) | Value::List(_) | Value::Tuple(_) | Value::Record(_)) {
                        stack.push(item);
                    }
                }
            }
            Value::Tuple(xs) => {
                steps += 1;
                if steps > 64 {
                    if let Some(p) = container_ptr(cur) {
                        if !seen.get_or_insert_with(Default::default).insert(p) {
                            continue;
                        }
                    }
                    if steps & 63 == 0 && ptl_rt::sandbox::charge(64).is_err() {
                        return false;
                    }
                }
                for item in xs.iter() {
                    if matches!(item, Value::Tensor(_) | Value::List(_) | Value::Tuple(_) | Value::Record(_)) {
                        stack.push(item);
                    }
                }
            }
            Value::Record(r) => {
                steps += 1;
                if steps > 64 {
                    if let Some(p) = container_ptr(cur) {
                        if !seen.get_or_insert_with(Default::default).insert(p) {
                            continue;
                        }
                    }
                    if steps & 63 == 0 && ptl_rt::sandbox::charge(64).is_err() {
                        return false;
                    }
                }
                for item in r.values() {
                    if matches!(item, Value::Tensor(_) | Value::List(_) | Value::Tuple(_) | Value::Record(_)) {
                        stack.push(item);
                    }
                }
            }
            _ => {}
        }
    }
    false
}
#[inline]
fn finite_value(v: &Value) -> RtResult<bool> {
    match v {
        Value::Float(n) => return Ok(n.is_finite()),
        Value::Tensor(t) => return Ok(t.raw().all_finite()),
        Value::List(_) | Value::Tuple(_) | Value::Record(_) => {}
        _ => return Ok(true),
    }
    let mut stack = vec![v];
    let mut seen: Option<std::collections::HashSet<usize>> = None;
    let mut steps: usize = 0;
    while let Some(cur) = stack.pop() {
        match cur {
            Value::Float(n) => {
                if !n.is_finite() {
                    return Ok(false);
                }
            }
            Value::Tensor(t) => {
                if !t.raw().all_finite() {
                    return Ok(false);
                }
            }
            Value::List(xs) => {
                steps += 1;
                if steps > 64 {
                    if let Some(p) = container_ptr(cur) {
                        if !seen.get_or_insert_with(Default::default).insert(p) {
                            continue;
                        }
                    }
                    if steps & 63 == 0 {
                        ptl_rt::sandbox::charge(64)?;
                    }
                }
                for item in xs.iter() {
                    match item {
                        Value::Float(n) => {
                            if !n.is_finite() {
                                return Ok(false);
                            }
                        }
                        Value::Tensor(t) => {
                            if !t.raw().all_finite() {
                                return Ok(false);
                            }
                        }
                        Value::List(_) | Value::Tuple(_) | Value::Record(_) => stack.push(item),
                        _ => {}
                    }
                }
            }
            Value::Tuple(xs) => {
                steps += 1;
                if steps > 64 {
                    if let Some(p) = container_ptr(cur) {
                        if !seen.get_or_insert_with(Default::default).insert(p) {
                            continue;
                        }
                    }
                    if steps & 63 == 0 {
                        ptl_rt::sandbox::charge(64)?;
                    }
                }
                for item in xs.iter() {
                    match item {
                        Value::Float(n) => {
                            if !n.is_finite() {
                                return Ok(false);
                            }
                        }
                        Value::Tensor(t) => {
                            if !t.raw().all_finite() {
                                return Ok(false);
                            }
                        }
                        Value::List(_) | Value::Tuple(_) | Value::Record(_) => stack.push(item),
                        _ => {}
                    }
                }
            }
            Value::Record(r) => {
                steps += 1;
                if steps > 64 {
                    if let Some(p) = container_ptr(cur) {
                        if !seen.get_or_insert_with(Default::default).insert(p) {
                            continue;
                        }
                    }
                    if steps & 63 == 0 {
                        ptl_rt::sandbox::charge(64)?;
                    }
                }
                for item in r.values() {
                    match item {
                        Value::Float(n) => {
                            if !n.is_finite() {
                                return Ok(false);
                            }
                        }
                        Value::Tensor(t) => {
                            if !t.raw().all_finite() {
                                return Ok(false);
                            }
                        }
                        Value::List(_) | Value::Tuple(_) | Value::Record(_) => stack.push(item),
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(true)
}
#[inline]
pub fn finite_result<'a>(
    result: &Value,
    inputs: impl IntoIterator<Item = &'a Value>,
) -> RtResult<()> {
    if finite_value(result)? {
        return Ok(());
    }
    let mut tensor = has_tensor(result);
    for v in inputs {
        tensor |= has_tensor(v);
        if !finite_value(v)? {
            return Ok(());
        }
    }
    if tensor {
        return Err(Fault::new("X406","tensor operation created NaN or infinity from finite inputs").with_hint("check the operation's domain and input scale; --allow-nonfinite permits non-finite tensor results"));
    }
    Ok(())
}
