//! `numpy` arrays: the native core (module `_np`). Composites live in `pylib/numpy*.py`.
use crate::ast::{BinOp, CmpOp, UnOp};
use crate::numfmt;
use crate::sym::{s, Sym};
use crate::val::*;
use crate::vm::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

mod funcs;
mod index;
mod linalg;
mod print;
mod rand;
mod reduce;
mod shape;
mod svd;
mod ufunc;
mod zig;
pub use funcs::FUNCS;

pub type C = (f64, f64);
pub const MAX_DIMS: usize = 64;
pub const MAX_SIZE: usize = 1 << 31;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Dt { Bool, I8, I16, I32, I64, U8, U16, U32, U64, F32, F64, C128, Str(u32), Obj }

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind { B, I, U, F, C, S, O }

impl Dt {
    pub fn kind(self) -> Kind {
        match self { Dt::Bool => Kind::B, Dt::I8 | Dt::I16 | Dt::I32 | Dt::I64 => Kind::I, Dt::U8 | Dt::U16 | Dt::U32 | Dt::U64 => Kind::U, Dt::F32 | Dt::F64 => Kind::F, Dt::C128 => Kind::C, Dt::Str(_) => Kind::S, Dt::Obj => Kind::O }
    }
    pub fn size(self) -> usize {
        match self { Dt::Bool | Dt::I8 | Dt::U8 => 1, Dt::I16 | Dt::U16 => 2, Dt::I32 | Dt::U32 | Dt::F32 => 4, Dt::I64 | Dt::U64 | Dt::F64 => 8, Dt::C128 => 16, Dt::Str(n) => (n as usize).saturating_mul(4), Dt::Obj => 8 }
    }
    /// Bytes this engine holds per element.
    pub fn mem(self) -> usize { match self { Dt::Str(n) => 24 + n as usize, Dt::Obj => 16, d => d.size() } }
    pub fn name(self) -> String {
        match self {
            Dt::Bool => "bool".into(), Dt::I8 => "int8".into(), Dt::I16 => "int16".into(), Dt::I32 => "int32".into(), Dt::I64 => "int64".into(),
            Dt::U8 => "uint8".into(), Dt::U16 => "uint16".into(), Dt::U32 => "uint32".into(), Dt::U64 => "uint64".into(),
            Dt::F32 => "float32".into(), Dt::F64 => "float64".into(), Dt::C128 => "complex128".into(), Dt::Str(n) => format!("<U{n}"), Dt::Obj => "object".into(),
        }
    }
    pub fn code(self) -> usize {
        match self { Dt::Bool => 0, Dt::I8 => 1, Dt::I16 => 2, Dt::I32 => 3, Dt::I64 => 4, Dt::U8 => 5, Dt::U16 => 6, Dt::U32 => 7, Dt::U64 => 8, Dt::F32 => 9, Dt::F64 => 10, Dt::C128 => 11, Dt::Str(_) => 12, Dt::Obj => 13 }
    }
    pub fn from_code(c: i64) -> Option<Dt> {
        Some(match c { 0 => Dt::Bool, 1 => Dt::I8, 2 => Dt::I16, 3 => Dt::I32, 4 => Dt::I64, 5 => Dt::U8, 6 => Dt::U16, 7 => Dt::U32, 8 => Dt::U64, 9 => Dt::F32, 10 => Dt::F64, 11 => Dt::C128, 12 => Dt::Str(0), 13 => Dt::Obj, _ => return None })
    }
    pub fn parse(t: &str) -> Option<Dt> {
        let t = t.trim_start_matches(['<', '>', '=', '|']);
        Some(match t {
            "bool" | "?" | "b1" | "bool_" => Dt::Bool,
            "int8" | "i1" | "b" | "byte" => Dt::I8, "int16" | "i2" | "h" | "short" => Dt::I16, "int32" | "i4" | "i" | "intc" => Dt::I32,
            "int64" | "i8" | "int" | "int_" | "l" | "q" | "long" | "longlong" | "intp" => Dt::I64,
            "uint8" | "u1" | "B" | "ubyte" => Dt::U8, "uint16" | "u2" | "H" | "ushort" => Dt::U16, "uint32" | "u4" | "I" | "uintc" => Dt::U32,
            "uint64" | "u8" | "uint" | "L" | "Q" | "uintp" | "ulong" => Dt::U64,
            "float32" | "f4" | "f" | "single" | "float16" | "f2" | "e" | "half" => Dt::F32,
            "float64" | "f8" | "float" | "d" | "double" | "float_" | "longdouble" | "float128" | "g" => Dt::F64,
            "complex128" | "c16" | "complex" | "D" | "complex64" | "c8" | "F" | "cdouble" => Dt::C128,
            "str" | "U" | "str_" => Dt::Str(0),
            "object" | "O" | "object_" => Dt::Obj,
            _ => { if let Some(n) = t.strip_prefix('U').or_else(|| t.strip_prefix('S')) { return n.parse().ok().filter(|n| *n <= 1 << 20).map(Dt::Str) } return None }
        })
    }
    pub fn is_int(self) -> bool { matches!(self.kind(), Kind::I | Kind::U) }
    pub fn numeric(self) -> bool { !matches!(self.kind(), Kind::S | Kind::O) }
    /// The range of an integer dtype.
    pub fn bounds(self) -> (i128, i128) {
        match self {
            Dt::Bool => (0, 1), Dt::I8 => (i8::MIN as i128, i8::MAX as i128), Dt::I16 => (i16::MIN as i128, i16::MAX as i128), Dt::I32 => (i32::MIN as i128, i32::MAX as i128),
            Dt::U8 => (0, u8::MAX as i128), Dt::U16 => (0, u16::MAX as i128), Dt::U32 => (0, u32::MAX as i128), Dt::U64 => (0, u64::MAX as i128), _ => (i64::MIN as i128, i64::MAX as i128),
        }
    }
}

/// numpy's `promote_types`.
pub fn promote(a: Dt, b: Dt) -> Dt {
    use Kind::*;
    if a == b { return a }
    match (a.kind(), b.kind()) {
        (O, _) | (_, O) => Dt::Obj,
        (S, S) => Dt::Str(a.size().max(b.size()) as u32 / 4),
        (S, _) => Dt::Str((a.size() as u32 / 4).max(str_width(b))),
        (_, S) => Dt::Str((b.size() as u32 / 4).max(str_width(a))),
        (B, _) => b,
        (_, B) => a,
        (C, _) | (_, C) => Dt::C128,
        (F, F) => Dt::F64,
        (F, _) => if a == Dt::F32 && b.size() <= 2 { Dt::F32 } else { Dt::F64 },
        (_, F) => if b == Dt::F32 && a.size() <= 2 { Dt::F32 } else { Dt::F64 },
        (x, y) if x == y => if a.size() >= b.size() { a } else { b },
        (x, _) => {
            let (i, u) = if x == I { (a, b) } else { (b, a) };
            if i.size() > u.size() { i } else { match u.size() { 1 => Dt::I16, 2 => Dt::I32, 4 => Dt::I64, _ => Dt::F64 } }
        }
    }
}
fn str_width(d: Dt) -> u32 {
    match d { Dt::Bool => 5, Dt::I8 => 4, Dt::I16 => 6, Dt::I32 => 11, Dt::I64 => 21, Dt::U8 => 3, Dt::U16 => 5, Dt::U32 => 10, Dt::U64 => 20, Dt::F32 | Dt::F64 => 32, Dt::C128 => 64, _ => 1 }
}

#[derive(Clone)]
pub enum Data {
    Bool(Vec<bool>), I8(Vec<i8>), I16(Vec<i16>), I32(Vec<i32>), I64(Vec<i64>), U8(Vec<u8>), U16(Vec<u16>), U32(Vec<u32>), U64(Vec<u64>),
    F32(Vec<f32>), F64(Vec<f64>), C128(Vec<C>), Str(Vec<Rc<str>>), Obj(Vec<Val>),
}
/// Apply one expression to whatever vector a `Data` holds, rebuilding the same variant.
macro_rules! each {
    ($d:expr, $v:ident => $e:expr) => {
        match $d { Data::Bool($v) => Data::Bool($e), Data::I8($v) => Data::I8($e), Data::I16($v) => Data::I16($e), Data::I32($v) => Data::I32($e), Data::I64($v) => Data::I64($e),
            Data::U8($v) => Data::U8($e), Data::U16($v) => Data::U16($e), Data::U32($v) => Data::U32($e), Data::U64($v) => Data::U64($e),
            Data::F32($v) => Data::F32($e), Data::F64($v) => Data::F64($e), Data::C128($v) => Data::C128($e), Data::Str($v) => Data::Str($e), Data::Obj($v) => Data::Obj($e) }
    };
}
macro_rules! both {
    ($d:expr, $src:expr, $v:ident, $w:ident => $e:expr) => {
        match ($d, $src) { (Data::Bool($v), Data::Bool($w)) => $e, (Data::I8($v), Data::I8($w)) => $e, (Data::I16($v), Data::I16($w)) => $e, (Data::I32($v), Data::I32($w)) => $e, (Data::I64($v), Data::I64($w)) => $e,
            (Data::U8($v), Data::U8($w)) => $e, (Data::U16($v), Data::U16($w)) => $e, (Data::U32($v), Data::U32($w)) => $e, (Data::U64($v), Data::U64($w)) => $e,
            (Data::F32($v), Data::F32($w)) => $e, (Data::F64($v), Data::F64($w)) => $e, (Data::C128($v), Data::C128($w)) => $e, (Data::Str($v), Data::Str($w)) => $e, (Data::Obj($v), Data::Obj($w)) => $e,
            _ => {} }
    };
}

/// Read every element at `ix` as a number of type `$t`.
macro_rules! numbers {
    ($d:expr, $ix:expr, $t:ty, $f:expr, $c:expr, $s:expr) => {
        match $d {
            Data::Bool(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(false) as u8)).collect::<Vec<$t>>(),
            Data::I8(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0))).collect(), Data::I16(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0))).collect(),
            Data::I32(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0))).collect(), Data::I64(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0))).collect(),
            Data::U8(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0))).collect(), Data::U16(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0))).collect(),
            Data::U32(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0))).collect(), Data::U64(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0))).collect(),
            Data::F32(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0.0))).collect(), Data::F64(v) => $ix.map(|i| $f(v.get(i).copied().unwrap_or(0.0))).collect(),
            Data::C128(v) => $ix.map(|i| $c(v.get(i).copied().unwrap_or((0.0, 0.0)))).collect(),
            Data::Str(v) => $ix.map(|i| $s(v.get(i).map(|x| &**x).unwrap_or(""))).collect(),
            Data::Obj(v) => $ix.map(|i| match v.get(i).map(|x| x.num()) { Some(Some(Num::I(n))) => $f(n), Some(Some(Num::F(x))) => $f(x), Some(Some(Num::B(b))) => $f(b.to_f64().unwrap_or(f64::INFINITY)), _ => $f(0u8) }).collect(),
        }
    };
}

/// C `cvttsd2si`: what numpy does with out-of-range floats.
pub fn f2i(x: f64) -> i64 { if x >= -9.223372036854775e18 && x < 9.223372036854775e18 { x as i64 } else { i64::MIN } }
pub trait Cast: Copy { fn i(self) -> i64; fn u(self) -> u64; fn f(self) -> f64; fn nz(self) -> bool; }
macro_rules! cast_int { ($($t:ty),*) => { $(impl Cast for $t { #[inline] fn i(self) -> i64 { self as i64 } #[inline] fn u(self) -> u64 { self as u64 } #[inline] fn f(self) -> f64 { self as f64 } #[inline] fn nz(self) -> bool { self != 0 } })* }; }
cast_int!(u8, i8, i16, i32, i64, u16, u32, u64);
macro_rules! cast_float { ($($t:ty),*) => { $(impl Cast for $t { #[inline] fn i(self) -> i64 { f2i(self as f64) } #[inline] fn u(self) -> u64 { let x = self as f64; if x >= 9.223372036854775e18 { x as u64 } else { f2i(x) as u64 } } #[inline] fn f(self) -> f64 { self as f64 } #[inline] fn nz(self) -> bool { self != 0.0 } })* }; }
cast_float!(f32, f64);

impl Data {
    pub fn len(&self) -> usize {
        match self { Data::Bool(v) => v.len(), Data::I8(v) => v.len(), Data::I16(v) => v.len(), Data::I32(v) => v.len(), Data::I64(v) => v.len(), Data::U8(v) => v.len(), Data::U16(v) => v.len(), Data::U32(v) => v.len(), Data::U64(v) => v.len(), Data::F32(v) => v.len(), Data::F64(v) => v.len(), Data::C128(v) => v.len(), Data::Str(v) => v.len(), Data::Obj(v) => v.len() }
    }
    pub fn zeros(dt: Dt, n: usize) -> Data {
        match dt {
            Dt::Bool => Data::Bool(vec![false; n]), Dt::I8 => Data::I8(vec![0; n]), Dt::I16 => Data::I16(vec![0; n]), Dt::I32 => Data::I32(vec![0; n]), Dt::I64 => Data::I64(vec![0; n]),
            Dt::U8 => Data::U8(vec![0; n]), Dt::U16 => Data::U16(vec![0; n]), Dt::U32 => Data::U32(vec![0; n]), Dt::U64 => Data::U64(vec![0; n]),
            Dt::F32 => Data::F32(vec![0.0; n]), Dt::F64 => Data::F64(vec![0.0; n]), Dt::C128 => Data::C128(vec![(0.0, 0.0); n]), Dt::Str(_) => Data::Str(vec![Rc::from(""); n]), Dt::Obj => Data::Obj(vec![Val::Int(0); n]),
        }
    }
    pub fn gather(&self, ix: impl Iterator<Item = usize>) -> Data { each!(self, v => ix.filter_map(|i| v.get(i).cloned()).collect()) }
    /// Store `src[k % len]` at the k-th position of `ix` (same variant).
    pub fn scatter(&mut self, ix: impl Iterator<Item = usize>, src: &Data) {
        let n = src.len();
        if n == 0 { return }
        both!(self, src, v, w => for (k, i) in ix.enumerate() { if let (Some(t), Some(x)) = (v.get_mut(i), w.get(k % n)) { *t = x.clone() } })
    }
    pub fn append(&mut self, src: &Data) { both!(self, src, v, w => v.extend_from_slice(w)) }
}

/// An array: shared storage and a strided view of it.
/// `lock` 1: read-only, as the result of `broadcast_to` or after `flags.writeable = False`. 2: a copy
/// where numpy has a view, so a write would be lost: it is refused. 3: made from `bytes`, never writable.
#[derive(Clone)]
pub struct Nd { pub buf: Rc<RefCell<Data>>, pub shape: Vec<usize>, pub strides: Vec<isize>, pub offset: usize, pub dt: Dt, pub view: bool, pub lock: Cell<u8> }

/// Drop the objects an object array holds (the cycle collector at the end of a run).
pub fn clear(n: &Nd) {
    let v = n.buf.try_borrow_mut().map(|mut d| if let Data::Obj(v) = &mut *d { std::mem::take(v) } else { Vec::new() });
    drop(v)
}

pub struct Offsets<'a> { shape: &'a [usize], strides: &'a [isize], idx: [usize; MAX_DIMS], cur: isize, left: usize, inner: usize, step: isize }
impl Iterator for Offsets<'_> {
    type Item = usize;
    #[inline]
    fn next(&mut self) -> Option<usize> {
        if self.left == 0 { return None }
        self.left -= 1;
        let r = self.cur as usize;
        let n = self.shape.len();
        if n == 0 { return Some(r) }
        self.inner += 1;
        self.cur += self.step;
        if self.inner == self.shape[n - 1] {
            self.inner = 0;
            self.cur -= self.step * self.shape[n - 1] as isize;
            let mut d = n - 1;
            while d > 0 {
                d -= 1;
                self.idx[d] += 1;
                self.cur += self.strides[d];
                if self.idx[d] < self.shape[d] { break }
                self.cur -= self.strides[d] * self.shape[d] as isize;
                self.idx[d] = 0;
            }
        }
        Some(r)
    }
    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) { (self.left, Some(self.left)) }
}
impl ExactSizeIterator for Offsets<'_> {}

pub fn c_strides(shape: &[usize]) -> Vec<isize> {
    let mut s = vec![0isize; shape.len()];
    let mut n = 1isize;
    for i in (0..shape.len()).rev() { s[i] = n; n = n.saturating_mul(shape[i].max(1) as isize) }
    s
}
/// `(2,3)` as numpy's error messages write it.
pub fn shape_text(s: &[usize]) -> String {
    match s.len() { 1 => format!("({},)", s[0]), _ => format!("({})", s.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",")) }
}
/// `(2, 3)` as Python writes it.
pub fn shape_repr(s: &[usize]) -> String {
    match s.len() { 1 => format!("({},)", s[0]), _ => format!("({})", s.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(", ")) }
}
/// The element count of a shape, refusing absurd ones.
pub fn checked_size(vm: &mut Vm, shape: &[usize]) -> R<usize> {
    if shape.len() > MAX_DIMS { return vm.value_err(format!("maximum supported dimension for an ndarray is currently 64, found {}", shape.len())) }
    let mut n = 1usize;
    let mut zero = false;
    for d in shape {
        if *d == 0 { zero = true; continue }
        n = match n.checked_mul(*d) { Some(x) if x <= isize::MAX as usize / 16 => x, _ => return vm.value_err("array is too big; `arr.size * arr.dtype.itemsize` is larger than the maximum possible size.") };
    }
    if !zero && n > MAX_SIZE { return vm.err(s::MemoryError, format!("Unable to allocate an array with shape {} ({n} elements)", shape_repr(shape))) }
    Ok(if zero { 0 } else { n })
}
/// Meter the allocation of `n` elements of `dt`, plus the work to fill them.
pub fn budget(vm: &mut Vm, dt: Dt, n: usize) -> R<()> {
    let bytes = n.saturating_mul(dt.mem().max(1));
    if bytes as u64 > 1 << 33 { return vm.err(s::MemoryError, format!("Unable to allocate {} for an array with {n} elements and data type {}", human(bytes), dt.name())) }
    vm.tick(n as u64 / 8 + 1)?;
    vm.room(bytes)
}
fn human(b: usize) -> String {
    let mut x = b as f64;
    let mut u = 0;
    while x >= 1024.0 && u < 4 { x /= 1024.0; u += 1 }
    let t = if x >= 1000.0 { format!("{x:.0}") } else if x >= 100.0 { format!("{x:.0}.") } else if x >= 10.0 { format!("{x:.1}") } else { format!("{x:.2}") };
    format!("{t} {}", ["bytes", "KiB", "MiB", "GiB", "TiB"][u])
}

impl Nd {
    pub fn new(dt: Dt, shape: Vec<usize>, data: Data) -> Nd {
        let strides = c_strides(&shape);
        Nd { buf: Rc::new(RefCell::new(data)), shape, strides, offset: 0, dt, view: false, lock: Cell::new(0) }
    }
    pub fn zeros(vm: &mut Vm, dt: Dt, shape: Vec<usize>) -> R<Nd> {
        let n = checked_size(vm, &shape)?;
        budget(vm, dt, n)?;
        Ok(Nd::new(dt, shape, Data::zeros(dt, n)))
    }
    pub fn scalar(dt: Dt, data: Data) -> Nd { Nd::new(dt, vec![], data) }
    pub fn ndim(&self) -> usize { self.shape.len() }
    pub fn size(&self) -> usize { self.shape.iter().fold(1usize, |a, b| a.saturating_mul(*b)) }
    pub fn contiguous(&self) -> bool {
        let mut n = 1isize;
        for i in (0..self.shape.len()).rev() {
            if self.shape[i] != 1 && self.strides[i] != n { return self.size() == 0 }
            n = n.saturating_mul(self.shape[i] as isize);
        }
        true
    }
    pub fn offsets(&self) -> Offsets<'_> {
        let n = self.ndim().min(MAX_DIMS);
        let (inner_step, size) = (if n == 0 { 0 } else { self.strides[n - 1] }, self.size());
        Offsets { shape: &self.shape, strides: &self.strides, idx: [0; MAX_DIMS], cur: self.offset as isize, left: size, inner: 0, step: inner_step }
    }
    /// Bytes a copy of the elements takes.
    pub fn bytes(&self) -> usize { self.size().saturating_mul(esize(self.dt)) }
    /// A contiguous copy of the elements in C order.
    pub fn data(&self, vm: &mut Vm) -> R<Data> {
        vm.room(self.bytes())?;
        Ok(self.buf.borrow().gather(self.offsets()))
    }
    pub fn copy(&self, vm: &mut Vm) -> R<Nd> {
        budget(vm, self.dt, self.size())?;
        Ok(Nd::new(self.dt, self.shape.clone(), self.data(vm)?))
    }
    pub fn view_of(&self, shape: Vec<usize>, strides: Vec<isize>, offset: usize) -> Nd { Nd { buf: self.buf.clone(), shape, strides, offset, dt: self.dt, view: true, lock: self.lock.clone() } }
    pub fn locked(self, lock: u8) -> Nd { self.lock.set(self.lock.get().max(lock)); self }
    /// Refuse a write to an array that cannot take one.
    pub fn writable(&self, vm: &mut Vm) -> R<()> {
        match self.lock.get() {
            0 => Ok(()),
            1 | 3 => vm.value_err("assignment destination is read-only"),
            _ => vm.value_err("assignment destination is read-only: here it is a copy, so the write would not reach the original array; assign to the array itself"),
        }
    }
    pub fn shared(&self, o: &Nd) -> bool { Rc::ptr_eq(&self.buf, &o.buf) }
    pub fn f(&self, vm: &mut Vm) -> R<Vec<f64>> { vm.room(self.size().saturating_mul(8))?; Ok(numbers!(&*self.buf.borrow(), self.offsets(), f64, |x| Cast::f(x), |c: C| c.0, |s: &str| s.trim().parse().unwrap_or(f64::NAN))) }
    pub fn i(&self, vm: &mut Vm) -> R<Vec<i64>> { vm.room(self.size().saturating_mul(8))?; Ok(numbers!(&*self.buf.borrow(), self.offsets(), i64, |x| Cast::i(x), |c: C| f2i(c.0), |s: &str| s.trim().parse().unwrap_or(0))) }
    pub fn u(&self, vm: &mut Vm) -> R<Vec<u64>> { vm.room(self.size().saturating_mul(8))?; Ok(numbers!(&*self.buf.borrow(), self.offsets(), u64, |x| Cast::u(x), |c: C| f2i(c.0) as u64, |s: &str| s.trim().parse().unwrap_or(0))) }
    pub fn b(&self, vm: &mut Vm) -> R<Vec<bool>> { vm.room(self.size())?; Ok(numbers!(&*self.buf.borrow(), self.offsets(), bool, |x| Cast::nz(x), |c: C| c.0 != 0.0 || c.1 != 0.0, |s: &str| !s.is_empty())) }
    pub fn c(&self, vm: &mut Vm) -> R<Vec<C>> {
        vm.room(self.size().saturating_mul(16))?;
        let b = self.buf.borrow();
        if let Data::C128(v) = &*b { return Ok(self.offsets().map(|i| v.get(i).copied().unwrap_or((0.0, 0.0))).collect()) }
        if let Data::Obj(v) = &*b { return Ok(self.offsets().map(|i| v.get(i).map_or((0.0, 0.0), |x| crate::cplx::is(x).unwrap_or_else(|| (match x.num() { Some(Num::I(n)) => n as f64, Some(Num::F(f)) => f, _ => 0.0 }, 0.0)))).collect()) }
        drop(b);
        Ok(self.f(vm)?.into_iter().map(|x| (x, 0.0)).collect())
    }
    /// The elements converted to another dtype (numeric sources; see `cast` for objects).
    pub fn converted(&self, vm: &mut Vm, to: Dt) -> R<Data> {
        if to == self.dt { return self.data(vm) }
        vm.room(self.size().saturating_mul(esize(to)))?;
        Ok(match to {
            Dt::Bool => Data::Bool(self.b(vm)?),
            Dt::I8 => Data::I8(self.i(vm)?.into_iter().map(|x| x as i8).collect()), Dt::I16 => Data::I16(self.i(vm)?.into_iter().map(|x| x as i16).collect()),
            Dt::I32 => Data::I32(self.i(vm)?.into_iter().map(|x| x as i32).collect()), Dt::I64 => Data::I64(self.i(vm)?),
            Dt::U8 => Data::U8(self.u(vm)?.into_iter().map(|x| x as u8).collect()), Dt::U16 => Data::U16(self.u(vm)?.into_iter().map(|x| x as u16).collect()),
            Dt::U32 => Data::U32(self.u(vm)?.into_iter().map(|x| x as u32).collect()), Dt::U64 => Data::U64(self.u(vm)?),
            Dt::F32 => Data::F32(self.f(vm)?.into_iter().map(|x| x as f32).collect()), Dt::F64 => Data::F64(self.f(vm)?),
            Dt::C128 => Data::C128(self.c(vm)?),
            Dt::Str(_) | Dt::Obj => self.data(vm)?,
        })
    }
    /// The Python object for the element at buffer position `i`.
    pub fn py_at(&self, i: usize) -> Val { data_val(&self.buf.borrow(), i) }
    /// Element at buffer position `i` as numpy gives it back: a numpy scalar.
    pub fn scalar_at(&self, vm: &mut Vm, i: usize) -> R<Val> {
        let v = element(vm, &self.buf.borrow(), i)?;
        if self.dt == Dt::Obj { return Ok(v) }
        mk_scalar(vm, self.dt, v)
    }
    /// An object array from `empty` holds None, not zeros.
    pub fn blank(&self) { if let Data::Obj(v) = &mut *self.buf.borrow_mut() { v.iter_mut().for_each(|x| *x = Val::None) } }
    pub fn val(self) -> Val {
        if self.dt != Dt::Obj { return Val::other(Other::Nd(self)) }
        // an object array can hold itself: the end of the run empties it
        let o = crate::val::OtherObj::new(Other::Nd(self));
        o.note(&Val::tuple(vec![]));
        Val::Other(o)
    }
    /// The array, or its element as a scalar when it has no dimensions.
    pub fn ret(self, vm: &mut Vm) -> R<Val> {
        if self.shape.is_empty() { return self.scalar_at(vm, self.offset) }
        Ok(self.val())
    }
}

/// Bytes one element of `dt` takes in a buffer.
pub fn esize(dt: Dt) -> usize {
    match dt { Dt::Str(_) => 16, Dt::Obj => std::mem::size_of::<Val>(), d => d.size() }
}

/// The plain Python value of an element.
pub fn data_val(d: &Data, i: usize) -> Val {
    let r = match d {
        Data::Bool(v) => v.get(i).map(|x| Val::bool(*x)), Data::I8(v) => v.get(i).map(|x| Val::Int(*x as i64)), Data::I16(v) => v.get(i).map(|x| Val::Int(*x as i64)), Data::I32(v) => v.get(i).map(|x| Val::Int(*x as i64)),
        Data::I64(v) => v.get(i).map(|x| Val::Int(*x)), Data::U8(v) => v.get(i).map(|x| Val::Int(*x as i64)), Data::U16(v) => v.get(i).map(|x| Val::Int(*x as i64)), Data::U32(v) => v.get(i).map(|x| Val::Int(*x as i64)),
        Data::U64(v) => v.get(i).map(|x| Val::i128(*x as i128)), Data::F32(v) => v.get(i).map(|x| Val::float(*x as f64)), Data::F64(v) => v.get(i).map(|x| Val::float(*x)),
        Data::C128(v) => v.get(i).map(|x| crate::cplx::new(x.0, x.1)), Data::Str(v) => v.get(i).map(|x| Val::str(x)), Data::Obj(v) => v.get(i).cloned(),
    };
    r.unwrap_or(Val::None)
}

/// `data_val` for many elements: what one of them takes counts before the next is made.
pub fn element(vm: &mut Vm, d: &Data, i: usize) -> R<Val> {
    match d {
        Data::Str(v) => text_room(vm, v.get(i).map_or(0, |t| t.len()))?,
        Data::C128(_) | Data::U64(_) => text_room(vm, 0)?,
        _ => {}
    }
    Ok(data_val(d, i))
}
pub fn elements(vm: &mut Vm, d: &Data) -> R<Vec<Val>> {
    vm.room(d.len().saturating_mul(esize(Dt::Obj)))?;
    (0..d.len()).map(|i| element(vm, d, i)).collect()
}
/// Room for one more text of `len` bytes, among many.
pub fn text_room(vm: &mut Vm, len: usize) -> R<()> {
    vm.room(len)?;
    vm.tick(len as u64 / 64)?;
    if ptl_rt::sandbox::over_memory() { ptl_rt::sandbox::poll()? }
    Ok(())
}

// ------------------------------------------------------------------------------------ the module

/// A name in the loaded `numpy` module.
pub fn np_global(vm: &mut Vm, name: &str) -> R<Val> {
    let m = vm.load("numpy")?;
    let n = vm.sym(name);
    match vm.st.mods[m as usize].get(n) { Some(v) => Ok(v.clone()), None => { let m = Val::Module(m as u64); vm.getattr(&m, n) } }
}
/// Raise an exception class defined in `numpy` (or a submodule).
pub fn raise_np<T>(vm: &mut Vm, class: &str, msg: &str) -> R<T> {
    let c = np_global(vm, class)?;
    let e = vm.call(&c, &[Val::str(msg)], NO_KW)?;
    Err(Box::new(Er::Exc(e)))
}
/// A numpy scalar: an instance of the dtype's class that carries the plain value.
pub fn mk_scalar(vm: &mut Vm, dt: Dt, v: Val) -> R<Val> {
    let types = np_global(vm, "_sct")?;
    let Val::Tuple(t) = &types else { return vm.type_err("numpy types are not initialised") };
    let Some(Val::Class(c)) = t.get(dt.code()) else { return Ok(v) };
    Ok(Val::Inst(InstObj::new(c.clone(), Load::Val(v))))
}
/// The dtype of a numpy scalar class.
pub fn class_dtype(vm: &mut Vm, c: &Rc<ClassObj>) -> Option<Dt> {
    if c.builtin { return None }
    let k = vm.sym("_np_code");
    let v = vm.class_get(c, k)?;
    Dt::from_code(v.small()?)
}
/// The dtype and plain value of a numpy scalar.
pub fn np_scalar(vm: &mut Vm, v: &Val) -> Option<(Dt, Val)> {
    let Val::Inst(i) = v else { return None };
    let Load::Val(x) = &i.load else { return None };
    let c = i.cls();
    let d = class_dtype(vm, &c)?;
    let d = if let (Dt::Str(_), Val::Str(t)) = (d, x) { Dt::Str(t.len().min(1 << 20) as u32) } else { d };
    Some((d, x.clone()))
}
pub fn as_nd(v: &Val) -> Option<&Nd> { match v { Val::Other(o) => match &o.o { Other::Nd(a) => Some(a), _ => None }, _ => None } }

// ------------------------------------------------------------------------------------ conversion

/// What `np.array` finds while walking nested sequences.
struct Walk { shape: Vec<usize>, leaves: Vec<Val>, arrays: bool, leaf_depth: Option<usize> }
fn seq_items(vm: &mut Vm, v: &Val) -> R<Option<Vec<Val>>> {
    Ok(match v {
        Val::List(l) => Some(l.v.borrow().clone()),
        Val::Tuple(t) => Some(t.v.clone()),
        Val::Range(r) => { let n = r.len() as usize; budget(vm, Dt::Obj, n)?; Some((0..n as i64).map(|i| Val::Int(r.at(i))).collect()) }
        Val::Other(o) => match &o.o { Other::Deque(d, _) => Some(d.borrow().iter().cloned().collect()), Other::Nd(a) if !a.shape.is_empty() => Some(split_first(vm, a)?), _ => None },
        Val::Inst(i) => match &i.load {
            Load::Val(x @ (Val::List(_) | Val::Tuple(_))) => { let x = x.clone(); seq_items(vm, &x)? }
            Load::Val(_) => None,
            _ => if vm.has_method(v, s::__len__) && vm.has_method(v, s::__getitem__) { Some(vm.collect(v)?) } else { None },
        },
        _ => None,
    })
}
/// The sub-arrays (or scalars) along the first axis.
pub fn split_first(vm: &mut Vm, a: &Nd) -> R<Vec<Val>> {
    let n = a.shape.first().copied().unwrap_or(0);
    budget(vm, Dt::Obj, n)?;
    vm.room(n.saturating_mul(160))?;
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let off = (a.offset as isize + i as isize * a.strides[0]) as usize;
        out.push(if a.ndim() == 1 { a.scalar_at(vm, off)? } else { vm.tick(1)?; a.view_of(a.shape[1..].to_vec(), a.strides[1..].to_vec(), off).val() });
    }
    Ok(out)
}
fn ragged<T>(vm: &mut Vm, shape: &[usize], depth: usize) -> R<T> {
    vm.value_err(format!("setting an array element with a sequence. The requested array has an inhomogeneous shape after {depth} dimensions. The detected shape was {} + inhomogeneous part.", shape_repr(&shape[..depth.min(shape.len())])))
}
/// The shape an object array gets from nested sequences: `deep` is the number of levels that fit.
fn levels(vm: &mut Vm, v: &Val, depth: usize, shape: &mut Vec<usize>, deep: &mut usize) -> R<()> {
    vm.tick(1)?;
    if depth >= *deep { return Ok(()) }
    let Some(items) = seq_items(vm, v)? else { *deep = depth; return Ok(()) };
    if shape.len() == depth { shape.push(items.len()) } else if shape[depth] != items.len() { *deep = depth; return Ok(()) }
    for x in &items { if depth + 1 >= *deep { break } vm.nested(|vm| levels(vm, x, depth + 1, shape, deep))? }
    Ok(())
}
fn objects(vm: &mut Vm, v: &Val, levels: usize, out: &mut Vec<Val>) -> R<()> {
    vm.tick(1)?;
    if levels == 0 {
        if out.len() % 4096 == 0 { vm.room(4096 * 16)? }
        out.push(v.clone());
        return Ok(());
    }
    if let Some(a) = as_nd(v) {
        // the elements of an array go in as Python values
        if a.ndim() == levels { let a = a.clone(); vm.tick(a.size() as u64)?; vm.room(a.size().saturating_mul(16))?; for o in a.offsets() { out.push(a.py_at(o)) } return Ok(()) }
    }
    for x in &seq_items(vm, v)?.unwrap_or_default() { vm.nested(|vm| objects(vm, x, levels - 1, out))? }
    Ok(())
}
fn walk(vm: &mut Vm, v: &Val, depth: usize, w: &mut Walk) -> R<()> {
    vm.tick(1)?;
    if depth >= MAX_DIMS { return vm.value_err("object too deep for desired array") }
    if as_nd(v).is_some_and(|a| !a.shape.is_empty()) { w.arrays = true }
    match seq_items(vm, v)? {
        Some(items) => {
            if w.shape.len() == depth {
                if w.leaf_depth.is_some() { return ragged(vm, &w.shape, depth) }
                w.shape.push(items.len());
            } else if w.shape[depth] != items.len() {
                return ragged(vm, &w.shape, depth);
            }
            for x in &items { vm.nested(|vm| walk(vm, x, depth + 1, w))? }
        }
        None => {
            match w.leaf_depth {
                None => { if w.shape.len() > depth { return ragged(vm, &w.shape, depth) } w.leaf_depth = Some(depth) }
                Some(d) => if d != depth { return ragged(vm, &w.shape, depth.min(d)) }
            }
            if w.leaves.len() >= MAX_SIZE { return vm.value_err("array is too big") }
            if w.leaves.len() % 4096 == 0 { vm.room(4096 * 16)? }
            w.leaves.push(v.clone());
        }
    }
    Ok(())
}
/// The dtype a leaf suggests.
fn leaf_dtype(vm: &mut Vm, v: &Val) -> Dt {
    if let Some((d, _)) = np_scalar(vm, v) { return d }
    if let Some(a) = as_nd(v) { return a.dt }
    match v {
        Val::Bool(_) => Dt::Bool, Val::Int(_) => Dt::I64, Val::Float(_) => Dt::F64,
        Val::Big(b) => if b.to_i64().is_some() { Dt::I64 } else if !b.is_negative() && b.bit_length() <= 64 { Dt::U64 } else { Dt::Obj },
        Val::Str(t) => Dt::Str(t.len().min(1 << 20) as u32),
        Val::Other(o) if matches!(o.o, Other::Complex(..)) => Dt::C128,
        Val::Inst(i) => match &i.load { Load::Val(x @ (Val::Int(_) | Val::Float(_) | Val::Str(_) | Val::Bool(_))) => leaf_dtype(vm, &x.clone()), _ => Dt::Obj },
        _ => Dt::Obj,
    }
}
/// `np.asarray(v, dtype)`.
pub fn from_val(vm: &mut Vm, v: &Val, dt: Option<Dt>) -> R<Nd> {
    if let Some(a) = as_nd(v) {
        let a = a.clone();
        return match dt { Some(d) if d != a.dt && !(matches!(d, Dt::Str(0)) && matches!(a.dt, Dt::Str(_))) => cast(vm, &a, d), _ => Ok(a) };
    }
    if let Some((d, x)) = np_scalar(vm, v) {
        let a = Nd::scalar(d, one(d, &x));
        return match dt { Some(t) if t != d && t != Dt::Str(0) => cast(vm, &a, t), _ => Ok(a) };
    }
    let object = dt == Some(Dt::Obj);
    let mut w = Walk { shape: vec![], leaves: vec![], arrays: false, leaf_depth: None };
    if let Some(n) = fast_list(vm, v, dt)? { return Ok(n) }
    if object {
        // as many levels as all items have, with one length per level: the rest stay objects
        let mut deep = MAX_DIMS;
        levels(vm, v, 0, &mut w.shape, &mut deep)?;
        w.shape.truncate(deep);
        checked_size(vm, &w.shape)?;
        objects(vm, v, w.shape.len(), &mut w.leaves)?;
    } else { walk(vm, v, 0, &mut w)? }
    let shape = w.shape;
    let n = checked_size(vm, &shape)?;
    if n != w.leaves.len() { return ragged(vm, &shape, 1) }
    let dt = match dt {
        Some(Dt::Str(0)) => { let mut m = 0; for x in &w.leaves { m = m.max(vm.str(x)?.len()) } Dt::Str(m.clamp(1, 1 << 20) as u32) }
        Some(d) => d,
        None => {
            let mut r: Option<Dt> = None;
            for x in &w.leaves { let d = leaf_dtype(vm, x); r = Some(match r { None => d, Some(p) => promote(p, d) }) }
            match r { Some(Dt::Str(0)) => Dt::Str(1), Some(d) => d, None => Dt::F64 }
        }
    };
    budget(vm, dt, n)?;
    let data = fill(vm, dt, &w.leaves)?;
    Ok(Nd::new(dt, shape, data))
}
/// Lists of plain numbers, without the general walk.
fn fast_list(vm: &mut Vm, v: &Val, dt: Option<Dt>) -> R<Option<Nd>> {
    let Val::List(l) = v else { return Ok(None) };
    let data = {
        let xs = l.v.borrow();
        if xs.is_empty() { return Ok(None) }
        let n = xs.len();
        vm.tick(n as u64 / 4)?;
        vm.room(n * 8)?;
        match (dt, &xs[0]) {
            (None | Some(Dt::F64), Val::Float(_)) => { let mut o = Vec::with_capacity(n); for x in xs.iter() { match x { Val::Float(f) => o.push(f.get()), Val::Int(i) => o.push(*i as f64), _ => return Ok(None) } } Data::F64(o) }
            (None, Val::Int(_)) | (Some(Dt::I64), Val::Int(_)) => { let mut o = Vec::with_capacity(n); for x in xs.iter() { match x { Val::Int(i) => o.push(*i), _ => return Ok(None) } } Data::I64(o) }
            (Some(Dt::F64), Val::Int(_)) => { let mut o = Vec::with_capacity(n); for x in xs.iter() { match x { Val::Float(f) => o.push(f.get()), Val::Int(i) => o.push(*i as f64), _ => return Ok(None) } } Data::F64(o) }
            _ => return Ok(None),
        }
    };
    let d = if matches!(data, Data::F64(_)) { Dt::F64 } else { Dt::I64 };
    Ok(Some(Nd::new(d, vec![data.len()], data)))
}
/// One plain value of dtype `d` (the value already has that type).
pub fn one(d: Dt, x: &Val) -> Data {
    let f = || match x.num() { Some(Num::F(f)) => f, Some(Num::I(n)) => n as f64, Some(Num::B(b)) => b.to_f64().unwrap_or(f64::INFINITY), None => 0.0 };
    let i = || match x.num() { Some(Num::I(n)) => n, Some(Num::F(f)) => f2i(f), Some(Num::B(b)) => b.to_i64().unwrap_or_else(|| if b.is_negative() { i64::MIN } else { b.to_f64().unwrap_or(0.0) as u64 as i64 }), None => 0 };
    let u = || match x.num() { Some(Num::B(b)) => b.to_string().parse::<u64>().unwrap_or(0), _ => i() as u64 };
    match d {
        Dt::Bool => Data::Bool(vec![i() != 0]), Dt::I8 => Data::I8(vec![i() as i8]), Dt::I16 => Data::I16(vec![i() as i16]), Dt::I32 => Data::I32(vec![i() as i32]), Dt::I64 => Data::I64(vec![i()]),
        Dt::U8 => Data::U8(vec![i() as u8]), Dt::U16 => Data::U16(vec![i() as u16]), Dt::U32 => Data::U32(vec![i() as u32]), Dt::U64 => Data::U64(vec![u()]),
        Dt::F32 => Data::F32(vec![f() as f32]), Dt::F64 => Data::F64(vec![f()]), Dt::C128 => Data::C128(vec![crate::cplx::is(x).unwrap_or_else(|| (f(), 0.0))]),
        Dt::Str(_) => Data::Str(vec![Rc::from(x.as_str().map_or("", |t| &t.s))]), Dt::Obj => Data::Obj(vec![x.clone()]),
    }
}
/// Convert Python values to elements of `dt`, with CPython's errors.
pub fn fill(vm: &mut Vm, dt: Dt, xs: &[Val]) -> R<Data> {
    let mut plain: Vec<Val> = Vec::new();
    let xs: &[Val] = if xs.iter().any(|x| matches!(x, Val::Other(o) if matches!(&o.o, Other::Nd(a) if a.shape.is_empty())) ) {
        plain.extend(xs.iter().map(|x| match as_nd(x) { Some(a) => a.py_at(a.offset), None => x.clone() }));
        &plain
    } else { xs };
    let n = xs.len();
    Ok(match dt {
        Dt::Obj => Data::Obj(xs.iter().map(|x| match x { Val::Inst(_) => np_scalar(vm, x).map_or_else(|| x.clone(), |_| x.clone()), _ => x.clone() }).collect()),
        Dt::Str(w) => { let mut o = Vec::with_capacity(n); for x in xs { let t = vm.str(x)?; text_room(vm, t.s.len().min((w as usize).saturating_mul(4)))?; o.push(if t.len() > w as usize { Rc::from(t.s.chars().take(w as usize).collect::<String>().as_str()) } else { Rc::from(t.s.as_str()) }) } Data::Str(o) }
        Dt::Bool => { let mut o = Vec::with_capacity(n); for x in xs { o.push(vm.truth(x)?) } Data::Bool(o) }
        Dt::F64 | Dt::F32 => {
            let mut o = Vec::with_capacity(n);
            for x in xs { o.push(to_float(vm, x)?) }
            if dt == Dt::F32 { Data::F32(o.into_iter().map(|x| x as f32).collect()) } else { Data::F64(o) }
        }
        Dt::C128 => { let mut o = Vec::with_capacity(n); for x in xs { o.push(match crate::cplx::is(x.base()) { Some(c) => c, None => (to_float(vm, x)?, 0.0) }) } Data::C128(o) }
        _ => {
            let (lo, hi) = dt.bounds();
            let mut o: Vec<i64> = Vec::with_capacity(n);
            for x in xs {
                let v: i128 = match x.num() {
                    Some(Num::I(i)) => i as i128,
                    Some(Num::F(f)) => { if matches!(x, Val::Float(_)) { if f.is_nan() { return vm.value_err("cannot convert float NaN to integer") } if f.is_infinite() { return vm.err(s::OverflowError, "cannot convert float infinity to integer") } } f2i(f) as i128 }
                    Some(Num::B(b)) => match b.to_i64() { Some(i) => i as i128, None => if dt == Dt::U64 && !b.is_negative() && b.bit_length() <= 64 { b.to_string().parse::<u64>().unwrap_or(0) as i128 } else { return vm.err(s::OverflowError, "Python int too large to convert to C long") } },
                    None => match x.as_str() {
                        Some(t) => { let r = t.s.trim().replace('_', "").parse::<i128>(); match r { Ok(v) => v, Err(_) => { let t = crate::ops::repr_str(&t.s); return vm.value_err(format!("invalid literal for int() with base 10: {t}")) } } }
                        None => { if x.is_none() { return vm.type_err("int() argument must be a string, a bytes-like object or a real number, not 'NoneType'") } let c = crate::obj::builtin_class(s::int); let v = vm.construct(&c, std::slice::from_ref(x), NO_KW)?; vm.index(&v)? as i128 }
                    },
                };
                if (v < lo || v > hi) && matches!(x, Val::Int(_) | Val::Big(_)) { return vm.err(s::OverflowError, format!("Python integer {v} out of bounds for {}", dt.name())) }
                o.push(v as i64);
            }
            match dt {
                Dt::I8 => Data::I8(o.into_iter().map(|x| x as i8).collect()), Dt::I16 => Data::I16(o.into_iter().map(|x| x as i16).collect()), Dt::I32 => Data::I32(o.into_iter().map(|x| x as i32).collect()),
                Dt::U8 => Data::U8(o.into_iter().map(|x| x as u8).collect()), Dt::U16 => Data::U16(o.into_iter().map(|x| x as u16).collect()), Dt::U32 => Data::U32(o.into_iter().map(|x| x as u32).collect()),
                Dt::U64 => Data::U64(o.into_iter().map(|x| x as u64).collect()), _ => Data::I64(o),
            }
        }
    })
}
fn to_float(vm: &mut Vm, x: &Val) -> R<f64> {
    if let Val::Float(f) = x { return Ok(f.get()) }
    if x.is_none() { return Ok(f64::NAN) }
    if let Some(t) = x.as_str() { return match numfmt::parse_float(&t.s) { Some(f) => Ok(f), None => { let t = crate::ops::repr_str(&t.s); vm.value_err(format!("could not convert string to float: {t}")) } } }
    if crate::cplx::is(x.base()).is_some() { return vm.type_err("float() argument must be a string or a real number, not 'complex'") }
    if x.num().is_none() && seq_like(x) { return vm.value_err("setting an array element with a sequence.") }
    vm.to_f64(x)
}
fn seq_like(x: &Val) -> bool { matches!(x, Val::List(_) | Val::Tuple(_)) || as_nd(x).is_some() }
/// `a.astype(to)` into a new array.
pub fn cast(vm: &mut Vm, a: &Nd, to: Dt) -> R<Nd> {
    let n = a.size();
    let to = match to {
        Dt::Str(0) => match a.dt {
            Dt::Str(w) => Dt::Str(w),
            Dt::Obj => { let d = a.data(vm)?; let mut m = 1; if let Data::Obj(v) = &d { for x in v { m = m.max(vm.str(x)?.len()) } } Dt::Str(m.min(1 << 20) as u32) }
            d => Dt::Str(str_width(d)),
        },
        t => t,
    };
    budget(vm, to, n)?;
    let data = match (a.dt.kind(), to.kind()) {
        (Kind::S | Kind::O, _) => { let d = a.data(vm)?; let xs = elements(vm, &d)?; fill(vm, to, &xs)? }
        (_, Kind::S) => {
            let d = a.data(vm)?;
            let Dt::Str(w) = to else { return vm.type_err("bad string dtype") };
            let mut o = Vec::with_capacity(n);
            for i in 0..n { let t = print::scalar_str(vm, a.dt, &data_val(&d, i))?; o.push(Rc::from(t.chars().take(w as usize).collect::<String>().as_str())) }
            Data::Str(o)
        }
        (_, Kind::O) => { let d = a.data(vm)?; Data::Obj(elements(vm, &d)?) }
        _ => a.converted(vm, to)?,
    };
    Ok(Nd::new(to, a.shape.clone(), data))
}

/// The dtype a user gave: a class, a name, a dtype object.
pub fn to_dtype(vm: &mut Vm, v: &Val) -> R<Dt> {
    if let Val::Other(o) = v { if let Other::Dtype(d) = &o.o { return Ok(*d) } }
    if let Val::Class(c) = v {
        if c.builtin {
            return Ok(match c.sym { s::float => Dt::F64, s::int => Dt::I64, s::bool_ => Dt::Bool, s::complex => Dt::C128, s::str_ => Dt::Str(0), _ => Dt::Obj });
        }
        if let Some(d) = class_dtype(vm, c) { return Ok(d) }
        let k = vm.sym("_np_abstract");
        if let Some(x) = vm.class_get(c, k) { if let Some(d) = x.small().and_then(Dt::from_code) { return Ok(d) } }
        return Ok(Dt::Obj);
    }
    if let Some(t) = v.as_str() {
        if let Some(d) = Dt::parse(&t.s) { return Ok(d) }
        let t = crate::ops::repr_str(&t.s);
        return vm.type_err(format!("data type {t} not understood"));
    }
    let t = vm.repr(v)?;
    vm.type_err(format!("Cannot interpret '{t}' as a data type"))
}
pub fn opt_dtype(vm: &mut Vm, v: Option<&Val>) -> R<Option<Dt>> {
    match v { Some(v) if !v.is_none() => to_dtype(vm, v).map(Some), _ => Ok(None) }
}
pub fn dtype_val(d: Dt) -> Val { Val::other(Other::Dtype(d)) }

// ------------------------------------------------------------------------------------ engine hooks

pub const METHODS: &[&[Sym]] = &[];

/// Comparison operators with an array on either side.
pub fn compare(vm: &mut Vm, op: CmpOp, a: &Val, b: &Val) -> R<Val> {
    let k = ufunc::Bin::of_cmp(op);
    match ufunc::binary_vals(vm, k, a, b)? { Some(v) => Ok(v), None => Ok(Val::bool(matches!(op, CmpOp::Ne))) }
}
/// A float64 or int64 scalar, or a Python number: (value, is it a float, integer value).
fn quick_side(np: Option<&(Dt, Val)>, v: &Val) -> Option<(f64, Option<()>, i64)> {
    let v = match np { Some((Dt::F64 | Dt::I64, x)) => x, Some(_) => return None, None => v };
    match v { Val::Float(f) => Some((f.get(), Some(()), 0)), Val::Int(i) => Some((*i as f64, None, *i)), _ => None }
}
/// `==`, `!=`, `<` ... where numpy scalars or dtypes are involved. `None`: not ours.
pub fn compare_hook(vm: &mut Vm, op: CmpOp, a: &Val, b: &Val) -> R<Option<Val>> {
    let dtype = |v: &Val| matches!(v, Val::Other(o) if matches!(o.o, Other::Dtype(_)));
    if matches!(op, CmpOp::Eq | CmpOp::Ne) && (dtype(a) || dtype(b)) {
        let (d, o) = if dtype(a) { (a, b) } else { (b, a) };
        let r = dtype_eq(vm, d, o)?;
        let r = vm.truth(&r)?;
        return Ok(Some(Val::bool(r == (op == CmpOp::Eq))));
    }
    let (x, y) = (np_scalar(vm, a), np_scalar(vm, b));
    if x.is_none() && y.is_none() { return Ok(None) }
    if let (Some(p), Some(q)) = (quick_side(x.as_ref(), a), quick_side(y.as_ref(), b)) {
        let order = if p.1.is_some() || q.1.is_some() { p.0.partial_cmp(&q.0) } else { Some(p.2.cmp(&q.2)) };
        let r = match op {
            CmpOp::Eq => order.is_some_and(|o| o.is_eq()), CmpOp::Ne => !order.is_some_and(|o| o.is_eq()), CmpOp::Lt => order.is_some_and(|o| o.is_lt()), CmpOp::Le => order.is_some_and(|o| o.is_le()),
            CmpOp::Gt => order.is_some_and(|o| o.is_gt()), _ => order.is_some_and(|o| o.is_ge()),
        };
        return mk_scalar(vm, Dt::Bool, Val::bool(r)).map(Some);
    }
    ufunc::binary_vals(vm, ufunc::Bin::of_cmp(op), a, b)
}
pub fn truth(vm: &mut Vm, v: &Val) -> R<bool> {
    let Some(a) = as_nd(v) else { return Ok(true) };
    match a.size() {
        1 => { let x = a.data(vm)?; let x = data_val(&x, 0); vm.nested(|vm| vm.truth(&x)) }
        0 => vm.value_err("The truth value of an empty array is ambiguous. Use `array.size > 0` to check that an array is not empty."),
        _ => vm.value_err("The truth value of an array with more than one element is ambiguous. Use a.any() or a.all()"),
    }
}
/// Arithmetic with an array on either side. `None`: not defined for these operands.
pub fn binop(vm: &mut Vm, op: BinOp, a: &Val, b: &Val, inplace: bool) -> R<Option<Val>> {
    if op == BinOp::Mod && matches!(a, Val::Str(_)) { let one = Val::tuple(vec![b.clone()]); return vm.native_binop(op, a, &one, false) }
    if op == BinOp::MatMul {
        let r = linalg::matmul_vals(vm, a, b)?;
        if inplace { if let Some(x) = as_nd(a) { let x = x.clone(); let y = from_val(vm, &r, None)?; index::assign_all(vm, &x, &y)?; return Ok(Some(a.clone())) } }
        return Ok(Some(r));
    }
    let k = ufunc::Bin::of(op);
    if inplace { if let Some(x) = as_nd(a) { let x = x.clone(); if !ufunc::inplace(vm, k, &x, b)? { return Ok(None) } return Ok(Some(a.clone())) } }
    ufunc::binary_vals(vm, k, a, b)
}
/// Arithmetic where one side is an instance: numpy scalars with numbers, arrays or lists.
pub fn binop_inst(vm: &mut Vm, op: BinOp, a: &Val, b: &Val, inplace: bool) -> R<Option<Val>> {
    // `"%r" % scalar` is string formatting: the string on the left decides, and sees the object
    // itself. A scalar is always one value; another object may be a mapping or a tuple.
    if op == BinOp::Mod && matches!(a, Val::Str(_) | Val::Bytes(_)) {
        let one = if np_scalar(vm, b).is_some() { Val::tuple(vec![b.clone()]) } else { b.clone() };
        return vm.native_binop(op, a, &one, false);
    }
    let (x, y) = (np_scalar(vm, a), np_scalar(vm, b));
    if x.is_none() && y.is_none() { return Ok(None) }
    // `float64 * float` and friends without building arrays: the common case in loops
    if let (Some(p), Some(q)) = (quick_side(x.as_ref(), a), quick_side(y.as_ref(), b)) {
        let float = p.1.is_some() || q.1.is_some();
        let r = match op {
            BinOp::Add if float => Some((Dt::F64, Val::float(p.0 + q.0))), BinOp::Sub if float => Some((Dt::F64, Val::float(p.0 - q.0))), BinOp::Mul if float => Some((Dt::F64, Val::float(p.0 * q.0))),
            BinOp::Div => Some((Dt::F64, Val::float(p.0 / q.0))),
            BinOp::Add => Some((Dt::I64, Val::Int(p.2.wrapping_add(q.2)))), BinOp::Sub => Some((Dt::I64, Val::Int(p.2.wrapping_sub(q.2)))), BinOp::Mul => Some((Dt::I64, Val::Int(p.2.wrapping_mul(q.2)))),
            _ => None,
        };
        if let Some((d, v)) = r { return mk_scalar(vm, d, v).map(Some) }
    }
    let other = if x.is_some() { b } else { a };
    if op == BinOp::Mul && matches!(other, Val::List(_) | Val::Tuple(_) | Val::Str(_)) {
        // `[0] * n` with an integer scalar repeats the sequence
        let n = x.clone().or(y.clone()).filter(|p| p.0.is_int() || p.0 == Dt::Bool);
        if let Some((_, n)) = n { return vm.native_binop(op, other, &n, false) }
    }
    if matches!(other, Val::Inst(_)) && x.as_ref().or(y.as_ref()).is_some() && (x.is_none() || y.is_none()) { return Ok(None) }
    if other.is_none() || matches!(other, Val::Dict(_) | Val::Set(_) | Val::Class(_) | Val::Func(_)) { return Ok(None) }
    if x.as_ref().is_some_and(|p| matches!(p.0, Dt::Str(_))) || y.as_ref().is_some_and(|p| matches!(p.0, Dt::Str(_))) { if as_nd(other).is_none() { let p = a.base().clone(); let q = b.base().clone(); return vm.native_binop(op, &p, &q, false) } }
    binop(vm, op, a, b, inplace)
}
pub fn unary(vm: &mut Vm, op: UnOp, v: &Val) -> R<Val> {
    let k = match op { UnOp::Neg => ufunc::Un::Negative, UnOp::Pos => ufunc::Un::Positive, _ => ufunc::Un::Invert };
    ufunc::unary_val(vm, k, v)
}
pub fn abs(vm: &mut Vm, v: &Val) -> R<Val> { ufunc::unary_val(vm, ufunc::Un::Abs, v) }
pub fn round(vm: &mut Vm, v: &Val, nd: Option<&Val>) -> R<Val> {
    let n = match nd { Some(n) => vm.index(n)?, None => 0 };
    let a = from_val(vm, v, None)?;
    ufunc::round(vm, &a, n)?.ret(vm)
}
pub fn item(vm: &mut Vm, v: &Val) -> R<Val> {
    let Some(a) = as_nd(v) else { return Ok(v.base().clone()) };
    if a.ndim() != 0 { return vm.type_err("only 0-dimensional arrays can be converted to Python scalars") }
    // an object array can hold itself, and `float()` of it comes back here
    if a.dt == Dt::Obj && ptl_rt::stack::low(200 << 10) { return vm.recursion() }
    let d = a.data(vm)?;
    Ok(data_val(&d, 0))
}
/// `__index__` of an array: only an integer array without dimensions has one.
pub fn index_of(vm: &mut Vm, v: &Val) -> R<i64> {
    if as_nd(v).is_some_and(|a| a.shape.is_empty() && a.dt.is_int()) { let x = item(vm, v)?; return vm.index(&x) }
    vm.type_err("only integer scalar arrays can be converted to a scalar index")
}
/// `format(a, spec)` with a spec: only an array without dimensions has one.
pub fn format(vm: &mut Vm, v: &Val, spec: &str) -> R<Val> {
    if as_nd(v).is_some_and(|a| a.shape.is_empty()) { let x = item(vm, v)?; return vm.format(&x, spec) }
    vm.type_err("unsupported format string passed to numpy.ndarray.__format__")
}
pub fn len(vm: &mut Vm, v: &Val) -> R<usize> {
    match as_nd(v).and_then(|a| a.shape.first().copied()) { Some(n) => Ok(n), None => vm.type_err("len() of unsized object") }
}
pub fn iterable(_: &mut Vm, v: &Val) -> bool { as_nd(v).is_some_and(|a| !a.shape.is_empty()) }
pub fn iter(vm: &mut Vm, v: &Val) -> R<Val> {
    if !iterable(vm, v) { return vm.type_err("iteration over a 0-d array") }
    // items are made as they are read, so a `break` costs nothing
    Ok(Val::iter(It::Index(v.clone(), 0)))
}
pub fn contains(vm: &mut Vm, o: &Val, x: &Val) -> R<bool> {
    let r = compare(vm, CmpOp::Eq, o, x)?;
    match as_nd(&r) { Some(a) => Ok(a.b(vm)?.iter().any(|x| *x)), None => vm.truth(&r) }
}
pub fn getitem(vm: &mut Vm, o: &Val, i: &Val) -> R<Val> {
    let Some(a) = as_nd(o) else { return vm.type_err("not an array") };
    let a = a.clone();
    index::getitem(vm, &a, i)
}
pub fn setitem(vm: &mut Vm, o: &Val, i: &Val, v: Val) -> R<()> {
    let Some(a) = as_nd(o) else { return vm.type_err("not an array") };
    let a = a.clone();
    index::setitem(vm, &a, i, &v)
}
pub fn dtype_eq(vm: &mut Vm, a: &Val, b: &Val) -> R<Val> {
    let (d, o) = match (a, b) { (Val::Other(x), o) if matches!(x.o, Other::Dtype(_)) => (x, o), (o, Val::Other(x)) if matches!(x.o, Other::Dtype(_)) => (x, o), _ => return Ok(Val::Bool(Flag::F)) };
    let Other::Dtype(d) = d.o else { return Ok(Val::Bool(Flag::F)) };
    let other = match o {
        Val::Other(y) => if let Other::Dtype(e) = y.o { Some(e) } else { None },
        Val::Str(t) => Dt::parse(&t.s),
        Val::Class(c) => if c.builtin { match c.sym { s::float => Some(Dt::F64), s::int => Some(Dt::I64), s::bool_ => Some(Dt::Bool), s::complex => Some(Dt::C128), s::str_ => Some(Dt::Str(0)), s::object => Some(Dt::Obj), _ => None } } else { class_dtype(vm, c) },
        _ => None,
    };
    Ok(Val::bool(other == Some(d) || matches!((d, other), (Dt::Str(_), Some(Dt::Str(0))))))
}
pub fn construct(vm: &mut Vm, t: Bt, a: &[Val], kw: Kw) -> R<Val> {
    if t == Bt::Dtype {
        let Some(v) = a.first() else { return vm.type_err("function missing required argument 'dtype' (pos 1)") };
        return Ok(dtype_val(to_dtype(vm, v)?));
    }
    // `np.ndarray(shape, dtype=float)`
    let Some(shape) = a.first() else { return vm.type_err("function missing required argument 'shape' (pos 1)") };
    let shape = shape::shape_arg(vm, shape)?;
    let dt = opt_dtype(vm, a.get(1).or_else(|| kw.iter().find(|k| k.0 == s::dtype).map(|k| &k.1)))?.unwrap_or(Dt::F64);
    let z = Nd::zeros(vm, dt, shape)?;
    z.blank();
    Ok(z.val())
}
pub fn text(vm: &mut Vm, v: &Val, is_str: bool) -> R<String> {
    if let Val::Other(o) = v { if let Other::Dtype(d) = &o.o { return Ok(print::dtype_text(*d, is_str)) } }
    let Some(a) = as_nd(v) else { return vm.type_err("not an array") };
    let a = a.clone();
    print::array_text(vm, &a, is_str)
}
pub fn method(vm: &mut Vm, _: &Val, _: Sym, _: &[Val], _: Kw) -> R<Option<Val>> { let _ = vm; Ok(None) }
pub fn getattr(vm: &mut Vm, o: &Val, n: Sym) -> R<Option<Val>> { funcs::getattr(vm, o, n) }
pub fn setattr(vm: &mut Vm, o: &Val, n: Sym, v: Val) -> R<()> {
    if let Some(a) = as_nd(o) {
        let a = a.clone();
        let name = vm.nm(n).to_string();
        match name.as_str() {
            "real" | "imag" if a.dt == Dt::C128 => {
                a.writable(vm)?;
                let y = from_val(vm, &v, Some(Dt::F64))?;
                let y = index::fit(vm, &y, &a.shape)?;
                let Data::F64(y) = y else { return vm.type_err("the part of a complex array takes real numbers") };
                let mut z = a.c(vm)?;
                let k = y.len().max(1);
                for (i, z) in z.iter_mut().enumerate() { let x = y.get(i % k).copied().unwrap_or(0.0); if name == "real" { z.0 = x } else { z.1 = x } }
                a.buf.borrow_mut().scatter(a.offsets(), &Data::C128(z));
                return Ok(());
            }
            "real" => { let y = from_val(vm, &v, None)?; return index::assign_all(vm, &a, &y) }
            "imag" => return vm.type_err("cannot set imaginary part of a real array"),
            "flat" => { a.writable(vm)?; let y = from_val(vm, &v, Some(a.dt))?; let d = y.data(vm)?; a.buf.borrow_mut().scatter(a.offsets(), &d); return Ok(()) }
            "shape" | "dtype" | "strides" => { let t = format!("the {name} of an array cannot be set here: use {} to get a new array", if name == "dtype" { "astype() or view()" } else { "reshape()" }); return vm.err(s::AttributeError, t) }
            _ => {}
        }
    }
    let t = format!("'numpy.ndarray' object has no attribute '{}'", vm.nm(n));
    vm.err(s::AttributeError, t)
}
/// numpy scalars that are not Python numbers must not serialise as JSON.
pub fn json_rejects(vm: &mut Vm, v: &Val) -> bool {
    np_scalar(vm, v).is_some_and(|(d, _)| !matches!(d, Dt::F64 | Dt::Str(_) | Dt::Obj))
}
