//! The tree-walking interpreter: the source of truth for what PotatoLang programs do.

/// R3: Yukon reference semantics on the shared runtime. The legacy walker remains available
/// for phase-1 backend parity tests.
pub mod yukon;
pub mod yukon_cli;

use std::collections::HashMap;
use std::rc::Rc;

use crate::ast::*;
use crate::error::{suggest, PResult, PotatoError};
use crate::facts;
use crate::value::{values_equal, Rng, Value};

/// Everything the interpreter needs from the outside world.
pub trait Io {
    fn print(&mut self, text: &str);
    /// One line of input without the trailing newline, or `None` when input has run out.
    fn read_line(&mut self) -> Option<String>;
    fn sleep(&mut self, ms: u64);
    fn now_ms(&mut self) -> f64;
}

/// A problem found by an operation, before we know where in the source it happened.
pub struct Oops {
    pub msg: String,
    pub hint: Option<String>,
}

pub type OResult<T> = Result<T, Oops>;

pub fn oops<T>(msg: impl Into<String>) -> OResult<T> {
    Err(Oops { msg: msg.into(), hint: None })
}

pub(crate) fn oops_hint<T>(msg: impl Into<String>, hint: impl Into<String>) -> OResult<T> {
    Err(Oops { msg: msg.into(), hint: Some(hint.into()) })
}

pub(crate) fn too_big<T>() -> OResult<T> {
    oops_hint("That number got too big for a potato.", "Whole numbers can go up to 9223372036854775807. Use a float (like 1.0) for bigger, rougher numbers.")
}

pub(crate) fn check_float(f: f64) -> OResult<Value> {
    if f.is_finite() {
        Ok(Value::Float(f))
    } else {
        too_big()
    }
}

// ---------------------------------------------------------------------------------------------
// Operators
// ---------------------------------------------------------------------------------------------

pub fn op_add(a: &Value, b: &Value) -> OResult<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.checked_add(*y).map(Value::Int).map_or_else(too_big, Ok),
        (Value::Text(_), _) | (_, Value::Text(_)) => Ok(Value::text(format!("{}{}", a, b))),
        (Value::List(x), Value::List(y)) => {
            let mut v = x.borrow().clone();
            v.extend(y.borrow().iter().cloned());
            Ok(Value::list(v))
        }
        _ if a.is_number() && b.is_number() => check_float(a.as_f64().unwrap() + b.as_f64().unwrap()),
        _ => oops(format!("I can't add {} and {}.", a.describe(), b.describe())),
    }
}

pub fn op_sub(a: &Value, b: &Value) -> OResult<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.checked_sub(*y).map(Value::Int).map_or_else(too_big, Ok),
        _ if a.is_number() && b.is_number() => check_float(a.as_f64().unwrap() - b.as_f64().unwrap()),
        (Value::Text(_), _) => oops_hint(format!("I can't take {} away from {}.", b.describe(), a.describe()), "Text can be joined with +, but not subtracted. Try replace(text, \"old\", \"\")."),
        _ => oops(format!("I can't subtract {} from {}.", b.describe(), a.describe())),
    }
}

pub fn op_mul(a: &Value, b: &Value) -> OResult<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.checked_mul(*y).map(Value::Int).map_or_else(too_big, Ok),
        (Value::Text(s), Value::Int(n)) | (Value::Int(n), Value::Text(s)) => {
            if *n < 0 {
                return oops("I can't repeat text a negative number of times.");
            }
            if (*n as u128) * (s.len() as u128) > 100_000_000 {
                return oops("That much repeated text would fill the whole potato field.");
            }
            Ok(Value::text(s.repeat(*n as usize)))
        }
        _ if a.is_number() && b.is_number() => check_float(a.as_f64().unwrap() * b.as_f64().unwrap()),
        _ => oops(format!("I can't multiply {} by {}.", a.describe(), b.describe())),
    }
}

pub fn op_div(a: &Value, b: &Value) -> OResult<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => {
            if *y == 0 {
                return oops_hint("You divided by zero.", "No potato can be split into zero pieces.");
            }
            x.checked_div(*y).map(Value::Int).map_or_else(too_big, Ok)
        }
        _ if a.is_number() && b.is_number() => {
            let d = b.as_f64().unwrap();
            if d == 0.0 {
                return oops_hint("You divided by zero.", "No potato can be split into zero pieces.");
            }
            check_float(a.as_f64().unwrap() / d)
        }
        _ => oops(format!("I can't divide {} by {}.", a.describe(), b.describe())),
    }
}

pub fn op_mod(a: &Value, b: &Value) -> OResult<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => {
            if *y == 0 {
                return oops("You asked for the remainder after dividing by zero.");
            }
            Ok(Value::Int(x.wrapping_rem(*y)))
        }
        _ if a.is_number() && b.is_number() => {
            let d = b.as_f64().unwrap();
            if d == 0.0 {
                return oops("You asked for the remainder after dividing by zero.");
            }
            check_float(a.as_f64().unwrap() % d)
        }
        _ => oops(format!("I can't do {} % {}.", a.describe(), b.describe())),
    }
}

pub fn op_pow(a: &Value, b: &Value) -> OResult<Value> {
    match (a, b) {
        (Value::Int(x), Value::Int(y)) if *y >= 0 => {
            if *y > u32::MAX as i64 {
                return if *x == 0 || *x == 1 { Ok(Value::Int(*x)) } else if *x == -1 { Ok(Value::Int(if y % 2 == 0 { 1 } else { -1 })) } else { too_big() };
            }
            x.checked_pow(*y as u32).map(Value::Int).map_or_else(too_big, Ok)
        }
        _ if a.is_number() && b.is_number() => {
            let r = a.as_f64().unwrap().powf(b.as_f64().unwrap());
            if r.is_nan() {
                return oops("That power doesn't have a real answer.");
            }
            check_float(r)
        }
        _ => oops(format!("I can't raise {} to the power of {}.", a.describe(), b.describe())),
    }
}

pub fn op_neg(a: &Value) -> OResult<Value> {
    match a {
        Value::Int(x) => x.checked_neg().map(Value::Int).map_or_else(too_big, Ok),
        Value::Float(f) => Ok(Value::Float(-f)),
        _ => oops(format!("I can't put a minus sign in front of {}.", a.describe())),
    }
}

pub fn op_cmp(op: BinOp, a: &Value, b: &Value) -> OResult<Value> {
    let ord = match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        _ if a.is_number() && b.is_number() => a.as_f64().unwrap().partial_cmp(&b.as_f64().unwrap()).unwrap_or(std::cmp::Ordering::Equal),
        (Value::Text(x), Value::Text(y)) => x.cmp(y),
        _ => return oops(format!("I can't compare {} with {} using '{}'.", a.describe(), b.describe(), op.symbol())),
    };
    use std::cmp::Ordering::*;
    Ok(Value::Bool(match op {
        BinOp::Lt => ord == Less,
        BinOp::Gt => ord == Greater,
        BinOp::Le => ord != Greater,
        _ => ord != Less,
    }))
}

pub fn op_in(a: &Value, b: &Value) -> OResult<bool> {
    match b {
        Value::List(l) => Ok(l.borrow().iter().any(|x| values_equal(x, a))),
        Value::Text(t) => match a {
            Value::Text(s) => Ok(t.contains(&**s)),
            _ => oops(format!("I can only look for text inside text, not {}.", a.describe())),
        },
        _ => oops(format!("I can't look inside {}. 'in' works with lists and text.", b.describe())),
    }
}

pub fn binary(op: BinOp, a: &Value, b: &Value) -> OResult<Value> {
    match op {
        BinOp::Add => op_add(a, b),
        BinOp::Sub => op_sub(a, b),
        BinOp::Mul => op_mul(a, b),
        BinOp::Div => op_div(a, b),
        BinOp::Mod => op_mod(a, b),
        BinOp::Pow => op_pow(a, b),
        BinOp::Eq => Ok(Value::Bool(values_equal(a, b))),
        BinOp::Ne => Ok(Value::Bool(!values_equal(a, b))),
        BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => op_cmp(op, a, b),
        BinOp::In => op_in(a, b).map(Value::Bool),
        BinOp::NotIn => op_in(a, b).map(|x| Value::Bool(!x)),
    }
}

fn resolve_index(len: usize, idx: &Value, what: &str) -> OResult<usize> {
    let i = match idx {
        Value::Int(i) => *i,
        other => return oops(format!("Positions have to be whole numbers, not {}.", other.describe())),
    };
    let real = if i < 0 { len as i64 + i } else { i };
    if real < 0 || real >= len as i64 {
        if len == 0 {
            return oops(format!("This {} is empty, so there is nothing at position {}.", what, i));
        }
        return oops_hint(
            format!("This {} only has {} item{}, so there is nothing at position {}.", what, len, if len == 1 { "" } else { "s" }, i),
            format!("Positions start at 0, so the last one is {}. You can also use -1 for the last one.", len - 1),
        );
    }
    Ok(real as usize)
}

pub fn index_get(x: &Value, idx: &Value) -> OResult<Value> {
    match x {
        Value::List(l) => {
            let l = l.borrow();
            let i = resolve_index(l.len(), idx, "list")?;
            Ok(l[i].clone())
        }
        Value::Text(t) => {
            let n = t.chars().count();
            let i = resolve_index(n, idx, "text")?;
            Ok(Value::text(t.chars().nth(i).unwrap().to_string()))
        }
        other => oops(format!("I can only use [ ] on lists and text, not on {}.", other.describe())),
    }
}

pub fn index_set(x: &Value, idx: &Value, v: Value) -> OResult<()> {
    match x {
        Value::List(l) => {
            let len = l.borrow().len();
            let i = resolve_index(len, idx, "list")?;
            l.borrow_mut()[i] = v;
            Ok(())
        }
        Value::Text(_) => oops_hint("Text can't be changed one letter at a time.", "Build new text instead, for example with slice() and +."),
        other => oops(format!("I can only use [ ] on lists, not on {}.", other.describe())),
    }
}

/// The smart `add x to y`: numbers add, text joins, lists grow.
pub fn add_to(current: &Value, v: Value) -> OResult<Value> {
    match current {
        Value::List(l) => {
            l.borrow_mut().push(v);
            Ok(current.clone())
        }
        _ => op_add(current, &v),
    }
}

pub fn remove_from(current: &Value, v: &Value) -> OResult<()> {
    match current {
        Value::List(l) => {
            let pos = l.borrow().iter().position(|x| values_equal(x, v));
            match pos {
                Some(p) => {
                    l.borrow_mut().remove(p);
                    Ok(())
                }
                None => oops(format!("I can't remove {} because it isn't in the list.", v.describe())),
            }
        }
        other => oops(format!("I can only remove things from lists, not from {}.", other.describe())),
    }
}

pub fn truth(v: &Value) -> OResult<bool> {
    match v {
        Value::Bool(b) => Ok(*b),
        other => oops_hint(format!("This needs to be true or false, but it was {}.", other.describe()), "Compare it to something, like:  x > 0  or  name == \"Spud\""),
    }
}

/// Parse text into an int or a float, the PotatoLang way.
pub fn parse_number(s: &str) -> Option<Value> {
    let t = s.trim();
    let body = t.strip_prefix('-').or_else(|| t.strip_prefix('+')).unwrap_or(t);
    if !body.is_empty() && body.chars().all(|c| c.is_ascii_digit()) {
        return t.parse::<i64>().ok().map(Value::Int);
    }
    // digits '.' digits, optional exponent
    let (mant, exp) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let mant_ok = {
        let parts: Vec<&str> = mant.split('.').collect();
        match parts.len() {
            1 => !parts[0].is_empty() && parts[0].chars().all(|c| c.is_ascii_digit()),
            2 => (!parts[0].is_empty() || !parts[1].is_empty()) && parts[0].chars().all(|c| c.is_ascii_digit()) && parts[1].chars().all(|c| c.is_ascii_digit()),
            _ => false,
        }
    };
    let exp_ok = match exp {
        None => true,
        Some(e) => {
            let e = e.strip_prefix('-').or_else(|| e.strip_prefix('+')).unwrap_or(e);
            !e.is_empty() && e.chars().all(|c| c.is_ascii_digit())
        }
    };
    if mant_ok && exp_ok {
        let f: f64 = t.parse().ok()?;
        if f.is_finite() {
            return Some(Value::Float(f));
        }
    }
    None
}

// ---------------------------------------------------------------------------------------------
// Builtins
// ---------------------------------------------------------------------------------------------

fn want_text<'a>(v: &'a Value, fname: &str) -> OResult<&'a str> {
    match v {
        Value::Text(s) => Ok(s),
        other => oops(format!("'{}' wants text, but got {}.", fname, other.describe())),
    }
}

fn want_list(v: &Value, fname: &str) -> OResult<Vec<Value>> {
    match v {
        Value::List(l) => Ok(l.borrow().clone()),
        other => oops(format!("'{}' wants a list, but got {}.", fname, other.describe())),
    }
}

pub(crate) fn want_int(v: &Value, fname: &str) -> OResult<i64> {
    match v {
        Value::Int(n) => Ok(*n),
        other => oops(format!("'{}' wants a whole number, but got {}.", fname, other.describe())),
    }
}

fn want_number(v: &Value, fname: &str) -> OResult<f64> {
    v.as_f64().map_or_else(|| oops(format!("'{}' wants a number, but got {}.", fname, v.describe())), Ok)
}

fn float_to_int(f: f64) -> OResult<Value> {
    if f.is_finite() && f >= -9.223372036854776e18 && f < 9.223372036854776e18 {
        Ok(Value::Int(f as i64))
    } else {
        too_big()
    }
}

/// How many numbers `range(lo, hi, step)` has (step is not 0).
pub fn range_len(lo: i64, hi: i64, step: i64) -> u64 {
    let (lo, hi, step) = (lo as i128, hi as i128, step as i128);
    let n = if step > 0 { (hi - lo + step - 1).div_euclid(step) } else { (lo - hi + (-step) - 1).div_euclid(-step) };
    n.max(0) as u64
}

fn slice_bounds(len: usize, from: i64, to: i64) -> (usize, usize) {
    let fix = |i: i64| -> usize {
        let r = if i < 0 { len as i64 + i } else { i };
        r.clamp(0, len as i64) as usize
    };
    let a = fix(from);
    let b = fix(to);
    if a > b {
        (a, a)
    } else {
        (a, b)
    }
}

fn sort_values(mut v: Vec<Value>) -> OResult<Vec<Value>> {
    // All whole numbers (the common case): sort plain i64s. Equal ints can't be told apart, so
    // an unstable sort gives exactly the same list.
    if v.iter().all(|x| matches!(x, Value::Int(_))) {
        let mut ns: Vec<i64> = v.iter().map(|x| if let Value::Int(n) = x { *n } else { 0 }).collect();
        ns.sort_unstable();
        return Ok(ns.into_iter().map(Value::Int).collect());
    }
    let all_num = v.iter().all(|x| x.is_number());
    let all_text = v.iter().all(|x| matches!(x, Value::Text(_)));
    if !all_num && !all_text {
        return oops("'sort' needs a list of only numbers or only text.");
    }
    v.sort_by(|a, b| match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::Text(x), Value::Text(y)) => x.cmp(y),
        _ => a.as_f64().unwrap().partial_cmp(&b.as_f64().unwrap()).unwrap_or(std::cmp::Ordering::Equal),
    });
    Ok(v)
}

fn min_max(args: &[Value], want_max: bool, fname: &str) -> OResult<Value> {
    let items: Vec<Value> = if args.len() == 1 {
        match &args[0] {
            Value::List(l) => l.borrow().clone(),
            other => vec![other.clone()],
        }
    } else {
        args.to_vec()
    };
    if items.is_empty() {
        return oops(format!("'{}' needs at least one value, but the list is empty.", fname));
    }
    let mut best = items[0].clone();
    for x in &items[1..] {
        let better = op_cmp(if want_max { BinOp::Gt } else { BinOp::Lt }, x, &best)?;
        if let Value::Bool(true) = better {
            best = x.clone();
        }
    }
    Ok(best)
}

pub fn call_builtin(name: &str, args: &[Value], rng: &mut Rng, now_ms: f64) -> OResult<Value> {
    let a = |i: usize| &args[i];
    match name {
        "len" => match a(0) {
            Value::List(l) => Ok(Value::Int(l.borrow().len() as i64)),
            Value::Text(t) => Ok(Value::Int(t.chars().count() as i64)),
            other => oops(format!("'{}' works on lists and text, not {}.", name, other.describe())),
        },
        "upper" => Ok(Value::text(want_text(a(0), name)?.to_uppercase())),
        "lower" => Ok(Value::text(want_text(a(0), name)?.to_lowercase())),
        "trim" => Ok(Value::text(want_text(a(0), name)?.trim())),
        "peel" => Ok(Value::text(want_text(a(0), name)?.trim_matches(|c: char| c.is_whitespace() || c.is_ascii_punctuation()))),
        "split" => {
            let t = want_text(a(0), name)?;
            let parts: Vec<Value> = if args.len() == 1 {
                t.split_whitespace().map(Value::text).collect()
            } else {
                let sep = want_text(a(1), name)?;
                if sep.is_empty() {
                    t.chars().map(|c| Value::text(c.to_string())).collect()
                } else {
                    t.split(sep).map(Value::text).collect()
                }
            };
            Ok(Value::list(parts))
        }
        "join" | "mash" => {
            let items = want_list(a(0), name)?;
            let sep = if args.len() > 1 { want_text(a(1), name)?.to_string() } else { String::new() };
            Ok(Value::text(items.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(&sep)))
        }
        "contains" => op_in(a(1), a(0)).map(Value::Bool),
        "replace" => Ok(Value::text(want_text(a(0), name)?.replace(want_text(a(1), name)?, want_text(a(2), name)?))),
        "starts_with" => Ok(Value::Bool(want_text(a(0), name)?.starts_with(want_text(a(1), name)?))),
        "ends_with" => Ok(Value::Bool(want_text(a(0), name)?.ends_with(want_text(a(1), name)?))),
        "chars" => Ok(Value::list(want_text(a(0), name)?.chars().map(|c| Value::text(c.to_string())).collect())),
        "index_of" => match a(0) {
            Value::List(l) => Ok(Value::Int(l.borrow().iter().position(|x| values_equal(x, a(1))).map(|p| p as i64).unwrap_or(-1))),
            Value::Text(t) => {
                let needle = want_text(a(1), name)?;
                Ok(Value::Int(match t.find(needle) {
                    Some(byte) => t[..byte].chars().count() as i64,
                    None => -1,
                }))
            }
            other => oops(format!("'index_of' works on lists and text, not {}.", other.describe())),
        },
        "slice" => {
            let from = want_int(a(1), name)?;
            match a(0) {
                Value::List(l) => {
                    let l = l.borrow();
                    let to = if args.len() > 2 { want_int(a(2), name)? } else { l.len() as i64 };
                    let (s, e) = slice_bounds(l.len(), from, to);
                    Ok(Value::list(l[s..e].to_vec()))
                }
                Value::Text(t) => {
                    let cs: Vec<char> = t.chars().collect();
                    let to = if args.len() > 2 { want_int(a(2), name)? } else { cs.len() as i64 };
                    let (s, e) = slice_bounds(cs.len(), from, to);
                    Ok(Value::text(cs[s..e].iter().collect::<String>()))
                }
                other => oops(format!("'slice' works on lists and text, not {}.", other.describe())),
            }
        }
        "number" => match a(0) {
            v @ (Value::Int(_) | Value::Float(_)) => Ok(v.clone()),
            Value::Text(t) => parse_number(t).map_or_else(|| oops(format!("I can't turn \"{}\" into a number.", t)), Ok),
            other => oops(format!("I can't turn {} into a number.", other.describe())),
        },
        "int" => match a(0) {
            Value::Int(n) => Ok(Value::Int(*n)),
            Value::Float(f) => float_to_int(f.trunc()),
            Value::Text(t) => match parse_number(t) {
                Some(Value::Int(n)) => Ok(Value::Int(n)),
                Some(Value::Float(f)) => float_to_int(f.trunc()),
                _ => oops(format!("I can't turn \"{}\" into a whole number.", t)),
            },
            other => oops(format!("I can't turn {} into a whole number.", other.describe())),
        },
        "float" => match a(0) {
            Value::Int(n) => Ok(Value::Float(*n as f64)),
            Value::Float(f) => Ok(Value::Float(*f)),
            Value::Text(t) => match parse_number(t) {
                Some(v) => Ok(Value::Float(v.as_f64().unwrap())),
                None => oops(format!("I can't turn \"{}\" into a number.", t)),
            },
            other => oops(format!("I can't turn {} into a number.", other.describe())),
        },
        "text" => Ok(Value::text(a(0).to_string())),
        "round" | "floor" | "ceil" => match a(0) {
            Value::Int(n) => Ok(Value::Int(*n)),
            Value::Float(f) => float_to_int(match name {
                "round" => f.round(),
                "floor" => f.floor(),
                _ => f.ceil(),
            }),
            other => oops(format!("'{}' wants a number, but got {}.", name, other.describe())),
        },
        "abs" => match a(0) {
            Value::Int(n) => n.checked_abs().map(Value::Int).map_or_else(too_big, Ok),
            Value::Float(f) => Ok(Value::Float(f.abs())),
            other => oops(format!("'abs' wants a number, but got {}.", other.describe())),
        },
        "sqrt" => {
            let f = want_number(a(0), name)?;
            if f < 0.0 {
                return oops("Negative numbers don't have a real square root.");
            }
            Ok(Value::Float(f.sqrt()))
        }
        "min" => min_max(args, false, name),
        "max" => min_max(args, true, name),
        "random" => {
            if args.is_empty() {
                return Ok(Value::Float(rng.float()));
            }
            if args.len() == 1 {
                return oops("'random' wants two numbers (a smallest and a biggest), or none at all.");
            }
            let lo = want_int(a(0), name)?;
            let hi = want_int(a(1), name)?;
            if lo > hi {
                return oops(format!("random({}, {}) is backwards: the first number has to be the smaller one.", lo, hi));
            }
            Ok(Value::Int(rng.range(lo, hi)))
        }
        "time" => Ok(Value::Int(now_ms as i64)),
        "range" => {
            let lo = want_int(a(0), name)?;
            let hi = want_int(a(1), name)?;
            let step = if args.len() > 2 { want_int(a(2), name)? } else { 1 };
            if step == 0 {
                return oops("range's step can't be 0.");
            }
            let n = range_len(lo, hi, step);
            if n > 10_000_000 {
                return oops("That range is too big. A potato sack only holds ten million things.");
            }
            Ok(Value::list((0..n).map(|k| Value::Int((lo as i128 + k as i128 * step as i128) as i64)).collect()))
        }
        "sort" => Ok(Value::list(sort_values(want_list(a(0), name)?)?)),
        "reverse" => match a(0) {
            Value::List(l) => Ok(Value::list(l.borrow().iter().rev().cloned().collect())),
            Value::Text(t) => Ok(Value::text(t.chars().rev().collect::<String>())),
            other => oops(format!("'reverse' works on lists and text, not {}.", other.describe())),
        },
        "copy" => match a(0) {
            Value::List(l) => Ok(Value::list(l.borrow().clone())),
            other => Ok(other.clone()),
        },
        "pop" => match a(0) {
            Value::List(l) => l.borrow_mut().pop().map_or_else(|| oops("I can't pop from an empty list."), Ok),
            other => oops(format!("'pop' wants a list, but got {}.", other.describe())),
        },
        "pick" => {
            let items = want_list(a(0), name)?;
            if items.is_empty() {
                return oops("I can't pick from an empty list.");
            }
            let i = rng.range(0, items.len() as i64 - 1);
            Ok(items[i as usize].clone())
        }
        "shuffle" => {
            let mut items = want_list(a(0), name)?;
            let mut i = items.len();
            while i > 1 {
                i -= 1;
                let j = rng.range(0, i as i64) as usize;
                items.swap(i, j);
            }
            Ok(Value::list(items))
        }
        "sum" => {
            let items = want_list(a(0), name)?;
            let mut total = Value::Int(0);
            for x in &items {
                if !x.is_number() {
                    return oops(format!("'sum' needs a list of numbers, but it has {} in it.", x.describe()));
                }
                total = op_add(&total, x)?;
            }
            Ok(total)
        }
        "type_of" => Ok(Value::text(a(0).type_name())),
        "potato" => Ok(Value::text(facts::VARIETIES[rng.range(0, facts::VARIETIES.len() as i64 - 1) as usize])),
        "potato_fact" => Ok(Value::text(facts::FACTS[rng.range(0, facts::FACTS.len() as i64 - 1) as usize])),
        "spud" => Ok(Value::text("🥔")),
        _ => oops(format!("There is no function called '{}'.", name)),
    }
}

// ---------------------------------------------------------------------------------------------
// The interpreter
// ---------------------------------------------------------------------------------------------

pub enum Flow {
    Normal,
    Break,
    Continue,
    Return(Value),
    Exit(i32),
}

struct Frame {
    func: Rc<FuncDef>,
    locals: HashMap<String, Value>,
}

pub struct Interp<'io> {
    pub io: &'io mut dyn Io,
    pub globals: HashMap<String, Value>,
    frames: Vec<Frame>,
    pub funcs: HashMap<String, Rc<FuncDef>>,
    pub rng: Rng,
    pub no_sleep: bool,
    pub max_depth: usize,
    /// When an `assert a == b` style check fails, say what both sides were (in the hint).
    /// `potato test` turns this on; plain runs leave it off so they match the baked programs.
    pub assert_details: bool,
}

impl<'io> Interp<'io> {
    pub fn new(io: &'io mut dyn Io, seed: Option<u64>) -> Self {
        let seed = match seed {
            Some(s) => s,
            None => io.now_ms() as u64 ^ 0x5DEECE66D,
        };
        Interp { io, globals: HashMap::new(), frames: Vec::new(), funcs: HashMap::new(), rng: Rng::new(seed), no_sleep: false, max_depth: 3000, assert_details: false }
    }

    /// Run one `test` block (after the program's top level has run). Returns Some(code) if the
    /// test called `exit`.
    pub fn run_test(&mut self, t: &TestDef) -> PResult<Option<i32>> {
        self.frames.push(Frame { func: t.func.clone(), locals: HashMap::new() });
        let r = self.block(&t.func.body);
        self.frames.pop();
        match r {
            Ok(Flow::Exit(code)) => Ok(Some(code)),
            Ok(_) => Ok(None),
            Err(e) if e.line == 0 && e.message.starts_with("__exit__") => Ok(Some(e.message[8..].parse().unwrap_or(0))),
            Err(e) => Err(e),
        }
    }

    /// Run a parsed program. Returns the exit code the program asked for (0 if it just ended).
    pub fn run(&mut self, prog: &Program) -> PResult<i32> {
        for f in &prog.funcs {
            self.funcs.insert(f.name.clone(), f.clone());
        }
        match self.block(&prog.stmts) {
            Ok(Flow::Exit(code)) => Ok(code),
            Ok(_) => Ok(0),
            // `exit` inside a function that was called from an expression.
            Err(e) if e.line == 0 && e.message.starts_with("__exit__") => Ok(e.message[8..].parse().unwrap_or(0)),
            Err(e) => Err(e),
        }
    }

    fn rt(&self, line: usize, col: usize, len: usize, o: Oops) -> PotatoError {
        PotatoError::runtime(line, col, len, o.msg).maybe_hint(o.hint)
    }

    fn at<T>(&self, e: &Expr, r: OResult<T>) -> PResult<T> {
        r.map_err(|o| self.rt(e.line, e.col, e.len, o))
    }

    fn is_local(&self, name: &str) -> bool {
        self.frames.last().map(|f| f.func.locals.iter().any(|n| n == name)).unwrap_or(false)
    }

    fn get_var(&self, name: &str, line: usize, col: usize, len: usize) -> PResult<Value> {
        if self.is_local(name) {
            return match self.frames.last().unwrap().locals.get(name) {
                Some(v) => Ok(v.clone()),
                None => Err(PotatoError::runtime(line, col, len, format!("'{}' is used before it gets a value.", name))
                    .with_hint(format!("In this function, '{}' gets its value later with 'let' or 'var'. Move that line up.", name))),
            };
        }
        match self.globals.get(name) {
            Some(v) => Ok(v.clone()),
            None => {
                let mut names: Vec<&str> = self.globals.keys().map(|s| s.as_str()).collect();
                if let Some(f) = self.frames.last() {
                    names.extend(f.locals.keys().map(|s| s.as_str()));
                }
                let hint = match suggest(name, names) {
                    Some(s) => format!("Did you mean '{}'?", s),
                    None => format!("Make it first with:  var {} = ...", name),
                };
                Err(PotatoError::runtime(line, col, len, format!("There is no variable called '{}'.", name)).with_hint(hint))
            }
        }
    }

    /// `let`, `var` and loop variables: make (or replace) a variable in the current scope.
    fn declare(&mut self, name: &str, v: Value) {
        if let Some(f) = self.frames.last_mut() {
            f.locals.insert(name.to_string(), v);
        } else {
            self.globals.insert(name.to_string(), v);
        }
    }

    /// Plain assignment: the variable must already exist.
    fn assign(&mut self, name: &str, v: Value, line: usize, col: usize, len: usize) -> PResult<()> {
        if self.is_local(name) {
            self.frames.last_mut().unwrap().locals.insert(name.to_string(), v);
            return Ok(());
        }
        if let Some(slot) = self.globals.get_mut(name) {
            *slot = v;
            return Ok(());
        }
        Err(PotatoError::runtime(line, col, len, format!("There is no variable called '{}' to change yet.", name)).with_hint(format!("Make it first with:  var {} = ...", name)))
    }

    fn block(&mut self, stmts: &[Stmt]) -> PResult<Flow> {
        for s in stmts {
            match self.stmt(s)? {
                Flow::Normal => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Normal)
    }

    /// Run a loop body; returns Some(flow) if the loop should end with that flow.
    fn loop_body(&mut self, body: &[Stmt]) -> PResult<Option<Flow>> {
        match self.block(body)? {
            Flow::Normal | Flow::Continue => Ok(None),
            Flow::Break => Ok(Some(Flow::Normal)),
            other => Ok(Some(other)),
        }
    }

    fn cond(&mut self, e: &Expr) -> PResult<bool> {
        let v = self.eval(e)?;
        self.at(e, truth(&v))
    }

    fn target_value(&mut self, t: &Target, line: usize) -> PResult<Value> {
        let mut v = self.get_var(&t.name, line, t.col, t.len)?;
        for idx in &t.indexes {
            let i = self.eval(idx)?;
            v = self.at(idx, index_get(&v, &i))?;
        }
        Ok(v)
    }

    fn store(&mut self, t: &Target, value: Value, line: usize) -> PResult<()> {
        if t.indexes.is_empty() {
            return self.assign(&t.name, value, line, t.col, t.len);
        }
        let mut container = self.get_var(&t.name, line, t.col, t.len)?;
        for idx in &t.indexes[..t.indexes.len() - 1] {
            let i = self.eval(idx)?;
            container = self.at(idx, index_get(&container, &i))?;
        }
        let last = t.indexes.last().unwrap();
        let i = self.eval(last)?;
        self.at(last, index_set(&container, &i, value))
    }

    fn print(&mut self, s: &str) {
        self.io.print(s);
    }

    fn stmt(&mut self, s: &Stmt) -> PResult<Flow> {
        let line = s.line;
        match &s.kind {
            StmtKind::Print { args, style } => {
                // Evaluate everything first, then turn it into text (like the baked programs do).
                let mut vals = Vec::with_capacity(args.len());
                for a in args {
                    vals.push(self.eval(a)?);
                }
                let mut text = vals.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(" ");
                if *style != PrintStyle::NoNewline {
                    text.push('\n');
                }
                self.print(&text);
            }
            StmtKind::NewVar { name, value, .. } => {
                let v = self.eval(value)?;
                self.declare(name, v);
            }
            StmtKind::Assign { target, value } => {
                let v = self.eval(value)?;
                self.store(target, v, line)?;
            }
            StmtKind::Compound { target, op, value } => {
                let cur = self.target_value(target, line)?;
                let v = self.eval(value)?;
                let r = match op {
                    CompoundOp::AddTo => add_to(&cur, v),
                    CompoundOp::Sub => op_sub(&cur, &v),
                    CompoundOp::Mul => op_mul(&cur, &v),
                    CompoundOp::Div => op_div(&cur, &v),
                };
                let new = self.at(value, r)?;
                self.store(target, new, line)?;
            }
            StmtKind::Remove { value, target } => {
                let cur = self.target_value(target, line)?;
                let v = self.eval(value)?;
                self.at(value, remove_from(&cur, &v))?;
            }
            StmtKind::If { branches, otherwise } => {
                for (c, body) in branches {
                    if self.cond(c)? {
                        return self.block(body);
                    }
                }
                if let Some(body) = otherwise {
                    return self.block(body);
                }
            }
            StmtKind::While { cond, body } => {
                while self.cond(cond)? {
                    if let Some(f) = self.loop_body(body)? {
                        return Ok(f);
                    }
                }
            }
            StmtKind::Repeat { times, body } => {
                let n = self.eval(times)?;
                let n = match n {
                    Value::Int(n) => n,
                    other => return Err(self.rt(line, times.col, times.len, Oops { msg: format!("'repeat' needs a whole number of times, not {}.", other.describe()), hint: None })),
                };
                for _ in 0..n.max(0) {
                    if let Some(f) = self.loop_body(body)? {
                        return Ok(f);
                    }
                }
            }
            StmtKind::Count { var, from, to, body } => {
                let a = self.eval(from)?;
                let a = self.at(from, want_int(&a, "for"))?;
                let b = self.eval(to)?;
                let b = self.at(to, want_int(&b, "for"))?;
                let mut c = a;
                while c < b {
                    self.declare(var, Value::Int(c));
                    if let Some(f) = self.loop_body(body)? {
                        return Ok(f);
                    }
                    c += 1;
                }
            }
            StmtKind::ForEach { var, iter, body } => {
                let v = self.eval(iter)?;
                let items: Vec<Value> = match &v {
                    Value::List(l) => l.borrow().clone(),
                    Value::Text(t) => t.chars().map(|c| Value::text(c.to_string())).collect(),
                    other => return Err(self.rt(line, iter.col, iter.len, Oops { msg: format!("'for' needs a list or text, not {}.", other.describe()), hint: None })),
                };
                for item in items {
                    self.declare(var, item);
                    if let Some(f) = self.loop_body(body)? {
                        return Ok(f);
                    }
                }
            }
            StmtKind::Break => return Ok(Flow::Break),
            StmtKind::Continue => return Ok(Flow::Continue),
            StmtKind::Return(e) => {
                let v = match e {
                    Some(e) => self.eval(e)?,
                    None => Value::Nothing,
                };
                return Ok(Flow::Return(v));
            }
            StmtKind::Call(e) => {
                if let ExprKind::Call(name, args) = &e.kind {
                    match self.call(name, args, e)? {
                        Ok(_) => {}
                        Err(code) => return Ok(Flow::Exit(code)),
                    }
                }
            }
            StmtKind::Assert { cond, src } => {
                let fail = || PotatoError::runtime(line, cond.col, cond.len, format!("This assert failed: {}", src));
                if let (true, ExprKind::Binary(op, a, b)) = (self.assert_details, &cond.kind) {
                    if matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge | BinOp::In | BinOp::NotIn) {
                        let x = self.eval(a)?;
                        let y = self.eval(b)?;
                        let r = self.at(cond, binary(*op, &x, &y))?;
                        if !self.at(cond, truth(&r))? {
                            return Err(fail().with_hint(format!("The left side was {} and the right side was {}.", x.repr(), y.repr())));
                        }
                        return Ok(Flow::Normal);
                    }
                }
                if !self.cond(cond)? {
                    return Err(fail());
                }
            }
            StmtKind::Sleep { amount } => {
                let v = self.eval(amount)?;
                let ms = match v {
                    Value::Int(n) => n.max(0) as f64,
                    Value::Float(f) => f.max(0.0),
                    other => return Err(self.rt(line, amount.col, amount.len, Oops { msg: format!("'sleep' needs a number, not {}.", other.describe()), hint: None })),
                };
                if !self.no_sleep {
                    self.io.sleep(ms as u64);
                }
            }
            StmtKind::ClearScreen => self.print("\x1b[2J\x1b[H"),
            StmtKind::DrawPotato => {
                let art = facts::SPUD.trim_start_matches('\n').to_string();
                self.print(&art);
            }
            StmtKind::Exit(e) => {
                let code = match e {
                    Some(e) => {
                        let v = self.eval(e)?;
                        self.at(e, want_int(&v, "exit"))? as i32
                    }
                    None => 0,
                };
                return Ok(Flow::Exit(code));
            }
        }
        Ok(Flow::Normal)
    }

    /// `ask(prompt)` and `ask_num(prompt)`: print the prompt, read a line.
    fn input(&mut self, number: bool, prompt: Option<&Value>, at: &Expr) -> PResult<Value> {
        let prompt_text = prompt.map(|p| p.to_string()).unwrap_or_default();
        loop {
            self.print(&prompt_text);
            let raw = match self.io.read_line() {
                Some(l) => l,
                None => {
                    return Err(PotatoError::runtime(at.line, at.col, at.len, "The program asked for input, but there is no more.")
                        .with_hint("If you piped input in, add one more line. In the playground, use the input box."))
                }
            };
            let t = raw.trim();
            if !number {
                return Ok(Value::text(t));
            }
            match parse_number(t) {
                Some(v) => return Ok(v),
                None => self.print("🥔 That's not a number. Try again!\n"),
            }
        }
    }

    /// Call a function. Ok(Ok(value)) normally, Ok(Err(code)) if the program called `exit`.
    fn call(&mut self, name: &str, arg_exprs: &[Expr], at: &Expr) -> PResult<Result<Value, i32>> {
        let mut args = Vec::with_capacity(arg_exprs.len());
        for a in arg_exprs {
            args.push(self.eval(a)?);
        }
        if let Some(f) = self.funcs.get(name).cloned() {
            if self.frames.len() >= self.max_depth {
                return Err(PotatoError::runtime(at.line, at.col, at.len, format!("'{}' went {} calls deep and I ran out of room.", name, self.max_depth))
                    .with_hint("A function that calls itself needs an 'if' that makes it stop."));
            }
            let mut locals = HashMap::new();
            for (p, v) in f.params.iter().zip(args) {
                locals.insert(p.clone(), v);
            }
            self.frames.push(Frame { func: f.clone(), locals });
            let r = self.block(&f.body);
            self.frames.pop();
            return Ok(match r? {
                Flow::Return(v) => Ok(v),
                Flow::Exit(code) => Err(code),
                _ => Ok(Value::Nothing),
            });
        }
        if name == "ask" || name == "ask_num" {
            return Ok(Ok(self.input(name == "ask_num", args.first(), at)?));
        }
        let now = if name == "time" { self.io.now_ms() } else { 0.0 };
        let r = call_builtin(name, &args, &mut self.rng, now);
        Ok(Ok(self.at(at, r)?))
    }

    pub fn eval(&mut self, e: &Expr) -> PResult<Value> {
        match &e.kind {
            ExprKind::Int(n) => Ok(Value::Int(*n)),
            ExprKind::Float(f) => Ok(Value::Float(*f)),
            ExprKind::Text(s) => Ok(Value::text(s.as_str())),
            ExprKind::Bool(b) => Ok(Value::Bool(*b)),
            ExprKind::Nothing => Ok(Value::Nothing),
            ExprKind::List(items) => {
                let mut v = Vec::with_capacity(items.len());
                for i in items {
                    v.push(self.eval(i)?);
                }
                Ok(Value::list(v))
            }
            ExprKind::Var(name) => self.get_var(name, e.line, e.col, e.len),
            ExprKind::Interp(parts) => {
                let mut vals = Vec::with_capacity(parts.len());
                for p in parts {
                    vals.push(self.eval(p)?);
                }
                Ok(Value::text(vals.iter().map(|v| v.to_string()).collect::<String>()))
            }
            ExprKind::Neg(inner) => {
                let v = self.eval(inner)?;
                self.at(e, op_neg(&v))
            }
            ExprKind::Not(inner) => {
                let v = self.eval(inner)?;
                let b = self.at(inner, truth(&v))?;
                Ok(Value::Bool(!b))
            }
            ExprKind::And(a, b) => {
                if !self.cond(a)? {
                    return Ok(Value::Bool(false));
                }
                Ok(Value::Bool(self.cond(b)?))
            }
            ExprKind::Or(a, b) => {
                if self.cond(a)? {
                    return Ok(Value::Bool(true));
                }
                Ok(Value::Bool(self.cond(b)?))
            }
            ExprKind::Binary(op, a, b) => {
                let x = self.eval(a)?;
                let y = self.eval(b)?;
                self.at(e, binary(*op, &x, &y))
            }
            ExprKind::Index(x, i) => {
                let xv = self.eval(x)?;
                let iv = self.eval(i)?;
                self.at(e, index_get(&xv, &iv))
            }
            ExprKind::Call(name, args) => match self.call(name, args, e)? {
                Ok(v) => Ok(v),
                Err(code) => Err(PotatoError::runtime(0, 0, 0, format!("__exit__{}", code))),
            },
        }
    }
}
