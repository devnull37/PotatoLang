//! `Value`: one Yukon value in 16 bytes (DESIGN-YUKON §2.3, §4.2, §4.6).
//!
//! Layout: `#[repr(u64)]`, so a value is a `u64` tag followed by an 8-byte payload, like the asm
//! ABI (`backends/asm/ABI.md` §3). Scalars are inline; every big value is one thin `Rc` pointer.
//! Tags 0–5 keep their asm ABI numbers; 6 (`TAG_UNSET`) is never a value.
//!
//! Value semantics: `clone` is the Yukon copy (O(1), storage shared); a write through a
//! container's `make_mut` copies shared storage first, so no write is ever seen through another
//! value. There is no identity and no cycle, so plain reference counting frees everything.
//!
//! Python rules kept here: `==` is structural and `1 == 1.0 == True`; `<` works on numbers, `str`,
//! and lexicographically on lists and tuples, anything else is R206; hashes follow CPython.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::dict::Dict;
use crate::error::{Fault, RtResult};
use crate::hash;
use crate::list::{norm_index, slice_indices, List, Tuple};
use crate::record::Record;
use crate::set::Set;
use crate::string::Str;

#[derive(Clone)]
#[repr(u64)]
pub enum Value {
    None = 0,
    Int(i64) = 1,
    /// Never NaN (DESIGN-YUKON §2.4); `inf` is allowed.
    Float(f64) = 2,
    Str(Str) = 3,
    Bool(bool) = 4,
    List(List) = 5,
    // 6 = TAG_UNSET in the asm ABI: not a value.
    Tuple(Tuple) = 7,
    Dict(Dict) = 8,
    Set(Set) = 9,
    Record(Record) = 10,
    Func(Func) = 11,
    Range(Range) = 12,
    Tensor(crate::Tensor) = 13,
}

pub const TAG_NONE: u64 = 0;
pub const TAG_INT: u64 = 1;
pub const TAG_FLOAT: u64 = 2;
pub const TAG_STR: u64 = 3;
pub const TAG_BOOL: u64 = 4;
pub const TAG_LIST: u64 = 5;
pub const TAG_UNSET: u64 = 6;
pub const TAG_TUPLE: u64 = 7;
pub const TAG_DICT: u64 = 8;
pub const TAG_SET: u64 = 9;
pub const TAG_RECORD: u64 = 10;
pub const TAG_FUNC: u64 = 11;
pub const TAG_RANGE: u64 = 12;
pub const TAG_TENSOR: u64 = 13;

const _: () = assert!(std::mem::size_of::<Value>() == 16);

// ---------------------------------------------------------------------------------------------
// functions

/// What a function value calls: a user function (by index in the program) or a builtin (by
/// index in the builtin table). The tiers own both tables.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FuncKind {
    User(u32),
    Builtin(u32),
}

#[derive(Debug)]
pub struct FuncObj {
    pub kind: FuncKind,
    pub name: Str,
    /// Values captured when a `lambda` was made (closures capture values, not variables).
    pub captures: Vec<Value>,
}

/// A function value (`key=len`, `lambda x: x + k`, `grad(loss)` ...).
#[derive(Clone, Debug)]
pub struct Func(pub Rc<FuncObj>);

impl Func {
    pub fn new(kind: FuncKind, name: &str, captures: Vec<Value>) -> Func {
        Func(Rc::new(FuncObj { kind, name: Str::new(name), captures }))
    }

    pub fn kind(&self) -> FuncKind {
        self.0.kind
    }

    pub fn name(&self) -> &Str {
        &self.0.name
    }

    pub fn captures(&self) -> &[Value] {
        &self.0.captures
    }
}

impl Func {
    /// Move the captures to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(obj) = Rc::get_mut(&mut self.0) {
            out.append(&mut obj.captures);
        }
    }
}

/// Nested captures are dropped from a work list, never by recursion (see `nest`).
impl Drop for FuncObj {
    fn drop(&mut self) {
        if self.captures.iter().any(crate::nest::owns_values) {
            crate::nest::drop_all(std::mem::take(&mut self.captures));
        }
    }
}

impl PartialEq for Func {
    fn eq(&self, other: &Func) -> bool {
        Rc::ptr_eq(&self.0, &other.0) || (self.0.kind == other.0.kind && seq_eq(&self.0.captures, &other.0.captures))
    }
}

// ---------------------------------------------------------------------------------------------
// ranges

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RangeObj {
    pub start: i64,
    pub stop: i64,
    pub step: i64,
    len: u64,
}

/// `range(start, stop, step)`: an immutable arithmetic sequence (no list is built).
#[derive(Clone, Debug)]
pub struct Range(Rc<RangeObj>);

impl Range {
    /// R206 for step 0 (Python raises ValueError).
    pub fn new(start: i64, stop: i64, step: i64) -> RtResult<Range> {
        if step == 0 {
            return Err(Fault::wrong_type("range() arg 3 must not be zero"));
        }
        let (s, e, st) = (start as i128, stop as i128, step as i128);
        let len = if st > 0 && s < e {
            (e - s - 1) / st + 1
        } else if st < 0 && s > e {
            (s - e - 1) / (-st) + 1
        } else {
            0
        };
        Ok(Range(Rc::new(RangeObj { start, stop, step, len: len as u64 })))
    }

    pub fn start(&self) -> i64 {
        self.0.start
    }

    pub fn stop(&self) -> i64 {
        self.0.stop
    }

    pub fn step(&self) -> i64 {
        self.0.step
    }

    pub fn len(&self) -> usize {
        self.0.len as usize
    }

    pub fn is_empty(&self) -> bool {
        self.0.len == 0
    }

    /// Item `k` (`0 <= k < len`).
    pub fn at(&self, k: usize) -> i64 {
        (self.0.start as i128 + k as i128 * self.0.step as i128) as i64
    }

    pub fn get(&self, i: i64) -> RtResult<i64> {
        norm_index(i, self.len()).map(|k| self.at(k)).ok_or_else(|| Fault::index("range", i, self.len()))
    }

    pub fn contains_int(&self, n: i64) -> bool {
        let (s, st, n) = (self.0.start as i128, self.0.step as i128, n as i128);
        let in_bounds = if st > 0 { n >= s && n < self.0.stop as i128 } else { n <= s && n > self.0.stop as i128 };
        in_bounds && (n - s) % st == 0
    }

    /// `r[a:b:c]` is another range (Python).
    pub fn slice(&self, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<Range> {
        let ix = slice_indices(self.len(), start, stop, step)?;
        let first = self.0.start as i128 + ix.start as i128 * self.0.step as i128;
        let step = self.0.step as i128 * ix.step as i128;
        let last = first + step * ix.count as i128;
        let clamp = |v: i128| v.clamp(i64::MIN as i128, i64::MAX as i128) as i64;
        let r = Range::new(clamp(first), clamp(last), clamp(step))?;
        Ok(r)
    }

    pub fn py_hash(&self) -> i64 {
        hash::range(self.0.len, self.0.start, self.0.step)
    }
}

impl PartialEq for Range {
    /// Python compares ranges as sequences: `range(0) == range(2, 2)`.
    fn eq(&self, other: &Range) -> bool {
        let (a, b) = (&*self.0, &*other.0);
        a.len == b.len && (a.len == 0 || (a.start == b.start && (a.len == 1 || a.step == b.step)))
    }
}

// ---------------------------------------------------------------------------------------------
// sequence helpers (shared by list, tuple, record)

/// One step of `py_eq`: compare `a` and `b` themselves and queue their nested pairs.
fn eq_step<'a>(a: &'a Value, b: &'a Value, pending: &mut Vec<(&'a Value, &'a Value)>) -> bool {
    match (a, b) {
        (Value::List(x), Value::List(y)) => x.queue_eq(y, pending),
        (Value::Tuple(x), Value::Tuple(y)) => Tuple::ptr_eq(x, y) || queue_seq(x.as_slice(), y.as_slice(), pending),
        (Value::Record(x), Value::Record(y)) => {
            Record::ptr_eq(x, y) || (Record::same_type(x, y) && queue_seq(x.values(), y.values(), pending))
        }
        (Value::Func(x), Value::Func(y)) => {
            Rc::ptr_eq(&x.0, &y.0) || (x.kind() == y.kind() && queue_seq(x.captures(), y.captures(), pending))
        }
        (Value::Dict(x), Value::Dict(y)) => x.queue_eq(y, pending),
        (Value::Set(x), Value::Set(y)) => x == y,
        (Value::List(_) | Value::Tuple(_) | Value::Record(_) | Value::Func(_) | Value::Dict(_) | Value::Set(_), _) => false,
        _ => a.flat_eq(b),
    }
}

pub(crate) fn queue_seq_pub<'a>(a: &'a [Value], b: &'a [Value], pending: &mut Vec<(&'a Value, &'a Value)>) -> bool {
    queue_seq(a, b, pending)
}

/// Same length; flat items equal now, nested ones queued.
fn queue_seq<'a>(a: &'a [Value], b: &'a [Value], pending: &mut Vec<(&'a Value, &'a Value)>) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mark = pending.len();
    for (x, y) in a.iter().zip(b) {
        if crate::nest::owns_values(x) || crate::nest::owns_values(y) {
            pending.push((x, y));
        } else if !x.flat_eq(y) {
            return false;
        }
    }
    // Compare in order: the first nested pair is popped first.
    pending[mark..].reverse();
    true
}

pub(crate) fn seq_eq(a: &[Value], b: &[Value]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.py_eq(y))
}

/// Python's sequence order: the first pair that is not `==` decides with `<`; else the length.
pub(crate) fn seq_cmp(a: &[Value], b: &[Value]) -> RtResult<Ordering> {
    crate::sandbox::charge(1)?;
    for (x, y) in a.iter().zip(b) {
        if !x.py_eq(y) {
            if let Some(f) = crate::sandbox::tripped() {
                return Err(f);
            }
            return x.py_cmp(y);
        }
        if let Some(f) = crate::sandbox::tripped() {
            return Err(f);
        }
    }
    Ok(a.len().cmp(&b.len()))
}

/// Exact `int == float` (no rounding of the int).
fn int_float_eq(i: i64, f: f64) -> bool {
    f.fract() == 0.0 && (-9.223372036854775808e18..9.223372036854775808e18).contains(&f) && f as i64 == i
}

/// Exact `int <=> float`.
fn int_float_cmp(i: i64, f: f64) -> Ordering {
    if f >= 9.223372036854775808e18 {
        return Ordering::Less;
    }
    if f < -9.223372036854775808e18 {
        return Ordering::Greater;
    }
    let t = f.trunc();
    match i.cmp(&(t as i64)) {
        Ordering::Equal => 0.0.partial_cmp(&(f - t)).unwrap_or(Ordering::Equal),
        o => o,
    }
}

/// A number view for comparisons: bools count as ints (Python).
enum Num {
    I(i64),
    F(f64),
}

impl Value {
    // ---- constructors ----

    pub fn str(s: &str) -> Value {
        Value::Str(Str::new(s))
    }

    pub fn list(v: Vec<Value>) -> Value {
        Value::List(List::from_vec(v))
    }

    pub fn tuple(v: Vec<Value>) -> Value {
        Value::Tuple(Tuple::new(v))
    }

    // ---- inspection ----

    /// The ABI tag (see the `TAG_*` constants).
    pub fn tag(&self) -> u64 {
        match self {
            Value::None => TAG_NONE,
            Value::Int(_) => TAG_INT,
            Value::Float(_) => TAG_FLOAT,
            Value::Str(_) => TAG_STR,
            Value::Bool(_) => TAG_BOOL,
            Value::List(_) => TAG_LIST,
            Value::Tuple(_) => TAG_TUPLE,
            Value::Dict(_) => TAG_DICT,
            Value::Set(_) => TAG_SET,
            Value::Record(_) => TAG_RECORD,
            Value::Func(_) => TAG_FUNC,
            Value::Range(_) => TAG_RANGE,
            Value::Tensor(_) => TAG_TENSOR,
        }
    }

    /// The Python type name (`type(x).__name__`); a record gives its declared name.
    pub fn type_name(&self) -> &str {
        match self {
            Value::None => "NoneType",
            Value::Int(_) => "int",
            Value::Float(_) => "float",
            Value::Str(_) => "str",
            Value::Bool(_) => "bool",
            Value::List(_) => "list",
            Value::Tuple(_) => "tuple",
            Value::Dict(_) => "dict",
            Value::Set(_) => "set",
            Value::Record(r) => r.type_name(),
            Value::Func(_) => "function",
            Value::Range(_) => "range",
            Value::Tensor(_) => "tensor",
        }
    }

    pub fn is_none(&self) -> bool {
        matches!(self, Value::None)
    }

    /// No truthiness in Yukon: `if`/`while`/`and`/`or`/`not` need a bool (R207 otherwise).
    pub fn as_bool(&self) -> RtResult<bool> {
        match self {
            Value::Bool(b) => Ok(*b),
            v => Err(Fault::new("R207", format!("expected a bool, found {}", v.type_name()))
                .with_hint("compare explicitly, e.g. `len(xs) > 0` or `x is not None`")),
        }
    }

    fn as_num(&self) -> Option<Num> {
        match self {
            Value::Int(i) => Some(Num::I(*i)),
            Value::Bool(b) => Some(Num::I(*b as i64)),
            Value::Float(f) => Some(Num::F(*f)),
            _ => None,
        }
    }

    // ---- equality, order, hash ----

    /// `==` (structural, Python rules). Nested containers are compared from a work list, so
    /// values of any depth compare without deep recursion.
    pub fn py_eq(&self, other: &Value) -> bool {
        let mut pending = Vec::new();
        if !eq_step(self, other, &mut pending) {
            return false;
        }
        let mut steps: usize = 0;
        while let Some((a, b)) = pending.pop() {
            steps += 1;
            if steps & 63 == 0 && crate::sandbox::charge(64).is_err() {
                return false;
            }
            if !eq_step(a, b, &mut pending) {
                return false;
            }
        }
        true
    }

    /// `==` for values that do not contain other values (containers are compared by `py_eq`).
    fn flat_eq(&self, other: &Value) -> bool {
        use Value::*;
        match (self, other) {
            (None, None) => true,
            (Str(a), Str(b)) => a == b,
            (Range(a), Range(b)) => a == b,
            (Tensor(a), Tensor(b)) => a.structural_eq(b),
            _ => match (self.as_num(), other.as_num()) {
                (Some(Num::I(a)), Some(Num::I(b))) => a == b,
                (Some(Num::F(a)), Some(Num::F(b))) => a == b,
                (Some(Num::I(a)), Some(Num::F(b))) | (Some(Num::F(b)), Some(Num::I(a))) => int_float_eq(a, b),
                _ => false,
            },
        }
    }

    /// Order for `<`, `<=`, `>`, `>=`, `sorted`, `min`, `max`. R206 for mixed or unordered kinds.
    pub fn py_cmp(&self, other: &Value) -> RtResult<Ordering> {
        use Value::*;
        match (self, other) {
            (Str(a), Str(b)) => Ok(a.cmp(b)),
            (List(a), List(b)) => a.py_cmp(b),
            (Tuple(a), Tuple(b)) => a.py_cmp(b),
            _ => match (self.as_num(), other.as_num()) {
                (Some(Num::I(a)), Some(Num::I(b))) => Ok(a.cmp(&b)),
                (Some(Num::F(a)), Some(Num::F(b))) => Ok(a.partial_cmp(&b).unwrap_or(Ordering::Equal)),
                (Some(Num::I(a)), Some(Num::F(b))) => Ok(int_float_cmp(a, b)),
                (Some(Num::F(a)), Some(Num::I(b))) => Ok(int_float_cmp(b, a).reverse()),
                _ => Err(Fault::wrong_type(format!(
                    "'<' is not supported between {} and {}",
                    self.type_name(),
                    other.type_name()
                ))),
            },
        }
    }

    /// `hash(x)` (CPython's for numbers, None, bool, tuple, record, range). R206 if unhashable.
    pub fn py_hash(&self) -> RtResult<i64> {
        match self {
            Value::None => Ok(hash::NONE),
            Value::Int(i) => Ok(hash::int(*i)),
            Value::Bool(b) => Ok(hash::bool(*b)),
            Value::Float(f) => Ok(hash::float(*f)),
            Value::Str(s) => Ok(s.py_hash()),
            Value::Tuple(t) => {
                crate::sandbox::charge(1)?;
                t.py_hash()
            }
            Value::Record(r) => {
                crate::sandbox::charge(1)?;
                r.py_hash()
            }
            Value::Range(r) => Ok(r.py_hash()),
            Value::Func(f) => {
                let _level = crate::nest::level()?;
                let k = match f.kind() {
                    FuncKind::User(i) => i as i64,
                    FuncKind::Builtin(i) => -(i as i64) - 2,
                };
                let caps = f.captures().iter().map(|v| v.py_hash()).collect::<RtResult<Vec<_>>>()?;
                Ok(hash::tuple([k, hash::tuple(caps.into_iter())].into_iter()))
            }
            Value::List(_) | Value::Dict(_) | Value::Set(_) | Value::Tensor(_) => Err(Fault::unhashable(self.type_name())),
        }
    }

    pub fn is_hashable(&self) -> bool {
        self.py_hash().is_ok()
    }

    // ---- containers ----

    /// `len(x)`. R206 for values without a length.
    pub fn len(&self) -> RtResult<usize> {
        match self {
            Value::Str(s) => Ok(s.len()),
            Value::List(l) => Ok(l.len()),
            Value::Tuple(t) => Ok(t.len()),
            Value::Dict(d) => Ok(d.len()),
            Value::Set(s) => Ok(s.len()),
            Value::Range(r) => Ok(r.len()),
            Value::Tensor(t) => t.raw().len().map_err(Into::into),
            v if crate::py::is_handle(v) => crate::py::to_items(v).map(|x| x.len()),
            v => Err(Fault::wrong_type(format!("{} has no len()", v.type_name()))),
        }
    }

    /// `item in self`.
    pub fn contains(&self, item: &Value) -> RtResult<bool> {
        match self {
            Value::Str(s) => match item {
                Value::Str(n) => Ok(s.contains(n)),
                v => Err(Fault::wrong_type(format!("'in <str>' needs a str on the left, found {}", v.type_name()))),
            },
            Value::List(l) => {
                let found = l.contains(item);
                if let Some(f) = crate::sandbox::tripped() { return Err(f); }
                Ok(found)
            }
            Value::Tuple(t) => {
                let found = t.contains(item);
                if let Some(f) = crate::sandbox::tripped() { return Err(f); }
                Ok(found)
            }
            Value::Dict(d) => d.contains(item),
            Value::Set(s) => s.contains(item),
            Value::Range(r) => Ok(match item {
                Value::Int(i) => r.contains_int(*i),
                Value::Bool(b) => r.contains_int(*b as i64),
                Value::Float(f) if f.fract() == 0.0 && f.abs() < 9.2e18 => r.contains_int(*f as i64),
                _ => false,
            }),
            v if crate::py::is_handle(v) => crate::py::contains(v, item),
            v => Err(Fault::wrong_type(format!("'in' needs a container on the right, found {}", v.type_name()))),
        }
    }

    /// `self[index]` for sequences (int index) and dicts (key).
    pub fn get_item(&self, index: &Value) -> RtResult<Value> {
        if let Value::Tensor(t) = self { return t.index(index); }
        if crate::py::is_handle(self) { return crate::py::get_item(self, index); }
        if let Value::Dict(d) = self {
            return d.index(index).cloned();
        }
        let i = match index {
            Value::Int(i) => *i,
            Value::Bool(b) => *b as i64,
            v => {
                return Err(Fault::wrong_type(format!(
                    "{} indices must be int, found {}",
                    self.type_name(),
                    v.type_name()
                )));
            }
        };
        match self {
            Value::List(l) => l.get_value(i),
            Value::Tuple(t) => t.get(i).cloned(),
            Value::Str(s) => s.get(i).map(Value::Str),
            Value::Range(r) => r.get(i).map(Value::Int),
            v => Err(Fault::wrong_type(format!("{} cannot be indexed", v.type_name()))),
        }
    }

    /// `self[index] = v` on a list or dict (the caller checks that `self` is a `var`).
    pub fn set_item(&mut self, index: Value, v: Value) -> RtResult<()> {
        match self {
            Value::Tensor(t) => t.assign_index(&index, &v),
            Value::Dict(d) => d.insert(index, v).map(|_| ()),
            Value::List(l) => match index {
                Value::Int(i) => l.set(i, v),
                Value::Bool(b) => l.set(b as i64, v),
                k => Err(Fault::wrong_type(format!("list indices must be int, found {}", k.type_name()))),
            },
            Value::Str(_) => Err(Fault::wrong_type("str is immutable").with_hint("build a new str: s[:i] + c + s[i+1:]")),
            other => Err(Fault::wrong_type(format!("{} does not support item assignment", other.type_name()))),
        }
    }

    /// `self[a:b:c]`.
    pub fn get_slice(&self, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<Value> {
        match self {
            Value::List(l) => l.slice(start, stop, step).map(Value::List),
            Value::Tuple(t) => t.slice(start, stop, step).map(Value::Tuple),
            Value::Str(s) => s.slice(start, stop, step).map(Value::Str),
            Value::Range(r) => r.slice(start, stop, step).map(Value::Range),
            Value::Tensor(t) => t.slice(&[ptl_tensor::Idx::Range { start: start.map(|n| n as isize), end: stop.map(|n| n as isize), step: step.unwrap_or(1) as isize }]),
            v if crate::py::is_handle(v) => crate::py::get_slice(v, start, stop, step),
            v => Err(Fault::wrong_type(format!("{} cannot be sliced", v.type_name()))),
        }
    }

    /// `for x in self`: an owned iterator over a snapshot (later writes to the variable copy the
    /// storage, so the loop never sees them). Dicts give their keys.
    pub fn iter(&self) -> RtResult<ValueIter> {
        Ok(match self {
            Value::Tensor(t) => { t.raw().len().map_err(Fault::from)?; ValueIter::Tensor { t: t.clone(), pos: 0 } },
            Value::List(l) => ValueIter::List { items: l.clone(), pos: 0 },
            Value::Tuple(t) => ValueIter::Tuple { items: t.clone(), pos: 0 },
            Value::Str(s) => ValueIter::Str { s: s.clone(), pos: 0 },
            Value::Dict(d) => ValueIter::DictKeys { d: d.clone(), pos: 0 },
            Value::Set(s) => ValueIter::Set { s: s.clone(), pos: 0 },
            Value::Range(r) => ValueIter::Range { next: r.start(), step: r.step(), left: r.len() },
            v if crate::py::is_handle(v) => ValueIter::List { items: List::from_vec(crate::py::to_items(v)?), pos: 0 },
            v => return Err(Fault::wrong_type(format!("{} is not iterable", v.type_name()))),
        })
    }
}

impl PartialEq for Value {
    /// Python `==`.
    fn eq(&self, other: &Value) -> bool {
        self.py_eq(other)
    }
}

impl From<i64> for Value {
    fn from(i: i64) -> Value {
        Value::Int(i)
    }
}

impl From<bool> for Value {
    fn from(b: bool) -> Value {
        Value::Bool(b)
    }
}

impl From<&str> for Value {
    fn from(s: &str) -> Value {
        Value::str(s)
    }
}

impl From<Str> for Value {
    fn from(s: Str) -> Value {
        Value::Str(s)
    }
}

/// A rough, Python-like view for Rust tests and debugging. Program output uses `fmt.rs` (R1b).
impl std::fmt::Debug for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::None => f.write_str("None"),
            Value::Int(i) => write!(f, "{i}"),
            Value::Float(x) => write!(f, "{x:?}"),
            Value::Str(s) => write!(f, "{s:?}"),
            Value::Bool(b) => f.write_str(if *b { "True" } else { "False" }),
            Value::List(l) => write!(f, "{l:?}"),
            Value::Tuple(t) => write!(f, "{t:?}"),
            Value::Dict(d) => write!(f, "{d:?}"),
            Value::Set(s) => write!(f, "{s:?}"),
            Value::Record(r) => write!(f, "{r:?}"),
            Value::Func(x) => write!(f, "<function {}>", x.name()),
            Value::Range(r) => write!(f, "range({}, {}, {})", r.start(), r.stop(), r.step()),
            Value::Tensor(t) => f.write_str(&t.repr()),
        }
    }
}

// ---------------------------------------------------------------------------------------------
// iteration

/// Owned iterator for `for` loops. It holds its own copy of the container.
pub enum ValueIter {
    Tensor { t: crate::Tensor, pos: usize },
    List { items: List, pos: usize },
    Tuple { items: Tuple, pos: usize },
    Str { s: Str, pos: usize },
    DictKeys { d: Dict, pos: usize },
    Set { s: Set, pos: usize },
    Range { next: i64, step: i64, left: usize },
}

impl Iterator for ValueIter {
    type Item = Value;

    fn next(&mut self) -> Option<Value> {
        match self {
            ValueIter::Tensor { t, pos } => {
                if *pos >= t.raw().shape()[0] { return None; }
                let out = t.index(&Value::Int(*pos as i64)).ok()?;
                *pos += 1; Some(out)
            }
            ValueIter::List { items, pos } => {
                if *pos >= items.len() {
                    return None;
                }
                let v = items.get_unchecked_val(*pos);
                *pos += 1;
                Some(v)
            }
            ValueIter::Tuple { items, pos } => {
                let v = items.as_slice().get(*pos)?.clone();
                *pos += 1;
                Some(v)
            }
            ValueIter::Str { s, pos } => {
                let c = s.as_str()[*pos..].chars().next()?;
                *pos += c.len_utf8();
                Some(Value::Str(Str::from_char(c)))
            }
            ValueIter::DictKeys { d, pos } => {
                let (next, k, _) = d.entry_from(*pos)?;
                *pos = next;
                Some(k.clone())
            }
            ValueIter::Set { s, pos } => {
                let (next, k) = s.item_from(*pos)?;
                *pos = next;
                Some(k.clone())
            }
            ValueIter::Range { next, step, left } => {
                if *left == 0 {
                    return None;
                }
                let v = *next;
                *left -= 1;
                if *left > 0 {
                    *next += *step;
                }
                Some(Value::Int(v))
            }
        }
    }
}

/// Owned iterator over `d.items()` as `(key, value)` pairs.
pub struct DictItems {
    d: Dict,
    pos: usize,
}

impl Dict {
    pub fn items_iter(&self) -> DictItems {
        DictItems { d: self.clone(), pos: 0 }
    }
}

impl Iterator for DictItems {
    type Item = (Value, Value);

    fn next(&mut self) -> Option<(Value, Value)> {
        let (next, k, v) = self.d.entry_from(self.pos)?;
        self.pos = next;
        Some((k.clone(), v.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn value_is_16_bytes() {
        assert_eq!(std::mem::size_of::<Value>(), 16);
    }

    #[test]
    fn python_equality_and_order() {
        assert!(Value::Int(1).py_eq(&Value::Float(1.0)));
        assert!(Value::Bool(true).py_eq(&Value::Int(1)));
        assert!(!Value::Int(9007199254740993).py_eq(&Value::Float(9007199254740992.0)));
        assert_eq!(Value::Int(9007199254740993).py_cmp(&Value::Float(9007199254740992.0)).unwrap(), Ordering::Greater);
        assert_eq!(Value::Int(-2).py_cmp(&Value::Float(-2.5)).unwrap(), Ordering::Greater);
        assert_eq!(Value::Int(i64::MAX).py_cmp(&Value::Float(f64::INFINITY)).unwrap(), Ordering::Less);
        assert!(!Value::list(vec![]).py_eq(&Value::tuple(vec![])));
        let a = Value::list(vec![Value::Int(1), Value::str("a")]);
        let b = Value::list(vec![Value::Int(1), Value::Int(2)]);
        assert_eq!(a.py_cmp(&b).unwrap_err().code, "R206");
        let c = Value::list(vec![Value::Int(1)]);
        assert_eq!(c.py_cmp(&b).unwrap(), Ordering::Less);
        assert_eq!(Value::str("b").py_cmp(&Value::str("ab")).unwrap(), Ordering::Greater);
        assert_eq!(Value::None.py_cmp(&Value::None).unwrap_err().code, "R206");
        assert!(Value::Range(Range::new(0, 0, 1).unwrap()).py_eq(&Value::Range(Range::new(5, 2, 3).unwrap())));
    }

    #[test]
    fn ranges_match_python() {
        let r = Range::new(10, -3, -4).unwrap();
        let items: Vec<i64> = Value::Range(r.clone()).iter().unwrap().map(|v| if let Value::Int(i) = v { i } else { 0 }).collect();
        assert_eq!(items, vec![10, 6, 2, -2]);
        assert!(r.contains_int(-2) && !r.contains_int(-3) && !r.contains_int(4));
        let s = r.slice(None, None, Some(-1)).unwrap();
        assert_eq!((s.start(), s.len(), s.step()), (-2, 4, 4));
        let big = Range::new(i64::MIN, i64::MAX, 1).unwrap();
        assert_eq!(big.len() as u64, u64::MAX);
        let mut it = Value::Range(Range::new(i64::MAX - 1, i64::MAX, 1).unwrap()).iter().unwrap();
        assert!(it.next().is_some() && it.next().is_none());
    }
}
