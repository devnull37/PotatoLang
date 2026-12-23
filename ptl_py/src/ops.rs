//! Operators and protocols: equality, order, hashing, arithmetic, text, items, iteration.
use crate::ast::{BinOp, CmpOp, UnOp};
use crate::bigint::BigInt;
use crate::numfmt;
use crate::obj::{bt, bt_class};
use crate::sym::{s, Sym};
use crate::val::*;
use crate::vm::*;
use std::cmp::Ordering;
use std::rc::Rc;

pub fn op_text(op: BinOp) -> &'static str {
    match op { BinOp::Add => "+", BinOp::Sub => "-", BinOp::Mul => "*", BinOp::Div => "/", BinOp::FloorDiv => "//", BinOp::Mod => "%", BinOp::Pow => "**", BinOp::MatMul => "@", BinOp::And => "&", BinOp::Or => "|", BinOp::Xor => "^", BinOp::Shl => "<<", BinOp::Shr => ">>" }
}
pub fn dunders(op: BinOp) -> (Sym, Sym, Sym) {
    match op {
        BinOp::Add => (s::__add__, s::__radd__, s::__iadd__), BinOp::Sub => (s::__sub__, s::__rsub__, s::__isub__), BinOp::Mul => (s::__mul__, s::__rmul__, s::__imul__),
        BinOp::Div => (s::__truediv__, s::__rtruediv__, s::__itruediv__), BinOp::FloorDiv => (s::__floordiv__, s::__rfloordiv__, s::__ifloordiv__), BinOp::Mod => (s::__mod__, s::__rmod__, s::__imod__),
        BinOp::Pow => (s::__pow__, s::__rpow__, s::__ipow__), BinOp::MatMul => (s::__matmul__, s::__rmatmul__, s::__imatmul__), BinOp::And => (s::__and__, s::__rand__, s::__iand__),
        BinOp::Or => (s::__or__, s::__ror__, s::__ior__), BinOp::Xor => (s::__xor__, s::__rxor__, s::__ixor__), BinOp::Shl => (s::__lshift__, s::__rlshift__, s::__ilshift__), BinOp::Shr => (s::__rshift__, s::__rrshift__, s::__irshift__),
    }
}
/// Whether `n` is the method of an operator or a comparison.
pub fn is_operator(n: Sym) -> bool { matches!(n, s::__eq__ | s::__ne__ | s::__lt__ | s::__le__ | s::__gt__ | s::__ge__) || dunder_op(n).is_some() }
/// The operator of a dunder name: (operator, reflected).
pub fn dunder_op(n: Sym) -> Option<(BinOp, bool)> {
    const OPS: [BinOp; 13] = [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::FloorDiv, BinOp::Mod, BinOp::Pow, BinOp::MatMul, BinOp::And, BinOp::Or, BinOp::Xor, BinOp::Shl, BinOp::Shr];
    OPS.iter().find_map(|o| { let d = dunders(*o); if d.0 == n || d.2 == n { Some((*o, false)) } else if d.1 == n { Some((*o, true)) } else { None } })
}
pub fn cmp_dunder(op: CmpOp) -> (Sym, Sym, &'static str) {
    match op { CmpOp::Lt => (s::__lt__, s::__gt__, "<"), CmpOp::Le => (s::__le__, s::__ge__, "<="), CmpOp::Gt => (s::__gt__, s::__lt__, ">"), CmpOp::Ge => (s::__ge__, s::__le__, ">="), CmpOp::Eq => (s::__eq__, s::__eq__, "=="), _ => (s::__ne__, s::__ne__, "!=") }
}
pub fn ord_ok(op: CmpOp, o: Ordering) -> bool {
    match op { CmpOp::Lt => o.is_lt(), CmpOp::Le => o.is_le(), CmpOp::Gt => o.is_gt(), CmpOp::Ge => o.is_ge(), CmpOp::Eq => o.is_eq(), _ => o.is_ne() }
}
pub fn num_cmp(a: &Num, b: &Num) -> Option<Ordering> {
    match (a, b) {
        (Num::I(a), Num::I(b)) => Some(a.cmp(b)), (Num::F(a), Num::F(b)) => a.partial_cmp(b), (Num::B(a), Num::B(b)) => Some(a.cmp(b)),
        (Num::I(i), Num::F(f)) => int_float_cmp(*i, *f), (Num::F(f), Num::I(i)) => int_float_cmp(*i, *f).map(Ordering::reverse),
        (Num::B(b), Num::F(f)) => b.cmp_f64(*f), (Num::F(f), Num::B(b)) => b.cmp_f64(*f).map(Ordering::reverse),
        (Num::I(i), Num::B(b)) => Some(BigInt::from_i64(*i).cmp(b)), (Num::B(b), Num::I(i)) => Some((*b).cmp(&BigInt::from_i64(*i))),
    }
}
const P: u64 = (1 << 61) - 1;
const HASH_P5: u64 = 2870177450012600261;
#[inline]
pub fn int_hash(n: i64) -> i64 { if (0..P as i64).contains(&n) { return n } let h = (n.unsigned_abs() % P) as i64; let h = if n < 0 { -h } else { h }; if h == -1 { -2 } else { h } }
pub fn to_big(n: &Num) -> BigInt { match n { Num::I(i) => BigInt::from_i64(*i), Num::B(b) => (*b).clone(), Num::F(f) => BigInt::from_f64(*f).unwrap_or_else(|| BigInt::from_i64(0)) } }

/// Slice bounds over `n` items: (start, step, count).
pub fn slice_span(n: usize, a: Option<i64>, b: Option<i64>, step: i64) -> (i64, i64, usize) {
    let (start, stop) = slice_ends(n as i64, a, b, step);
    let count = if step > 0 { if start < stop { (stop - start - 1) / step + 1 } else { 0 } } else if start > stop { (start - stop - 1) / step.saturating_neg() + 1 } else { 0 };
    (start, step, count as usize)
}
/// The first position of a slice of `n` items and the one it stops before.
fn slice_ends(n: i64, a: Option<i64>, b: Option<i64>, step: i64) -> (i64, i64) {
    let clamp = |v: i64, lo: i64, hi: i64| { let v = if v < 0 { v.saturating_add(n) } else { v }; v.clamp(lo, hi) };
    if step > 0 { (a.map_or(0, |v| clamp(v, 0, n)), b.map_or(n, |v| clamp(v, 0, n))) } else { (a.map_or(n - 1, |v| clamp(v, -1, n - 1)), b.map_or(-1, |v| clamp(v, -1, n - 1))) }
}
/// What CPython says about a bad bound of a slice.
pub const BAD_BOUND: &str = "slice indices must be integers or None or have an __index__ method";
pub fn take_span<T: Clone>(v: &[T], (start, step, count): (i64, i64, usize)) -> Vec<T> {
    if step == 1 { return v[start as usize..start as usize + count].to_vec() }
    if step == -1 && count > 0 { return v[start as usize + 1 - count..=start as usize].iter().rev().cloned().collect() }
    (0..count).map(|i| v[(start + i as i64 * step) as usize].clone()).collect()
}

/// Steps for the product of numbers of `p` and `q` words: by hand, or Karatsuba for big ones.
pub fn mul_cost(p: u64, q: u64) -> u64 {
    let (p, q) = (p.max(q), p.min(q));
    let fast = p as f64 * (q as f64).powf(0.585) / 4.0;
    (p.saturating_mul(q) / 16).min(fast as u64)
}

/// Python's `repr` of a string.
pub fn repr_str(t: &str) -> String {
    let q = if t.contains('\'') && !t.contains('"') { '"' } else { '\'' };
    let mut b = String::with_capacity(t.len() + 2);
    b.push(q);
    for c in t.chars() {
        match c {
            '\\' => b.push_str("\\\\"), '\n' => b.push_str("\\n"), '\r' => b.push_str("\\r"), '\t' => b.push_str("\\t"),
            c if c == q => { b.push('\\'); b.push(c) }
            c if (c as u32) < 32 || c as u32 == 127 => b.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) < 127 => b.push(c),
            c if printable(c) => b.push(c),
            c if (c as u32) < 256 => b.push_str(&format!("\\x{:02x}", c as u32)),
            c if (c as u32) < 65536 => b.push_str(&format!("\\u{:04x}", c as u32)),
            c => b.push_str(&format!("\\U{:08x}", c as u32)),
        }
    }
    b.push(q);
    b
}
pub fn printable(c: char) -> bool {
    let n = c as u32;
    if n < 127 { return n >= 32 }
    if c.is_control() || (c.is_whitespace() && c != ' ') { return false }
    !matches!(n, 0xad | 0x600..=0x605 | 0x61c | 0x6dd | 0x70f | 0x180e | 0x200b..=0x200f | 0x2028..=0x202e | 0x2060..=0x206f | 0xd800..=0xf8ff | 0xfeff | 0xfff0..=0xfffb | 0xfffe | 0xffff | 0xe0000..=0x10ffff)
}
pub fn repr_bytes(b: &[u8]) -> String {
    let q = if b.contains(&b'\'') && !b.contains(&b'"') { b'"' } else { b'\'' };
    let mut o = String::with_capacity(b.len() + 3);
    o.push('b');
    o.push(q as char);
    for &c in b {
        match c { b'\\' => o.push_str("\\\\"), b'\n' => o.push_str("\\n"), b'\r' => o.push_str("\\r"), b'\t' => o.push_str("\\t"), c if c == q => { o.push('\\'); o.push(c as char) } 32..=126 => o.push(c as char), c => o.push_str(&format!("\\x{c:02x}")) }
    }
    o.push(q as char);
    o
}

impl Vm<'_> {
    // -------------------------------------------------------------------------- truth, equality

    pub fn truth(&mut self, v: &Val) -> R<bool> {
        Ok(match v {
            Val::Bool(b) => b.get(), Val::None | Val::Unbound => false, Val::Int(n) => *n != 0, Val::Float(f) => f.get() != 0.0, Val::Str(t) => !t.s.is_empty(), Val::List(l) => !l.v.borrow().is_empty(),
            Val::Tuple(t) => !t.is_empty(), Val::Dict(d) => d.d.borrow().live > 0, Val::Set(x) => x.t.borrow().used > 0, Val::Bytes(b) => !b.is_empty(), Val::Range(r) => r.len() > 0,
            Val::Inst(i) => {
                if let Some(r) = self.call_dunder(v, s::__bool__, &[])? { return match r { Val::Bool(b) => Ok(b.get()), r => { let t = self.type_name(&r); self.type_err(format!("__bool__ should return bool, returned {t}")) } } }
                if let Some(r) = self.call_dunder(v, s::__len__, &[])? { return Ok(self.len_value(&r)? != 0) }
                if let Load::Val(x) = &i.load { let x = x.clone(); return self.truth(&x) }
                true
            }
            Val::Other(o) => match &o.o { Other::Complex(a, b) => *a != 0.0 || *b != 0.0, Other::Deque(d, _) => !d.borrow().is_empty(), Other::ByteArray(b) => !b.borrow().is_empty(), Other::Memory(m) => m.len > 0, Other::View(_, d) => d.d.borrow().live > 0, Other::Nd(_) => return crate::nd::truth(self, v), Other::Proxy(d) => { let d = d.clone(); return self.truth(&d) } _ => true },
            Val::Class(_) => { if let Some(r) = self.call_dunder(v, s::__bool__, &[])? { return self.truth(&r) } if let Some(r) = self.call_dunder(v, s::__len__, &[])? { return self.truth(&r) } true }
            _ => true,
        })
    }

    /// Equality of container items: an item is equal to itself (also a NaN).
    #[inline]
    pub fn eq(&mut self, a: &Val, b: &Val) -> R<bool> {
        match (a, b) {
            (Val::Int(x), Val::Int(y)) => return Ok(x == y),
            (Val::Str(x), Val::Str(y)) if x.brief(y) => return Ok(Rc::ptr_eq(x, y) || x.s == y.s),
            _ => {}
        }
        self.eq_any(a, b)
    }
    fn eq_any(&mut self, a: &Val, b: &Val) -> R<bool> {
        if a.is(b) { return Ok(true) }
        let r = self.rich_eq(a, b)?;
        if let Val::Bool(b) = r { return Ok(b.get()) }
        self.truth(&r)
    }
    /// `a == b` as a value (arrays and user classes return what they like).
    pub fn rich_eq(&mut self, a: &Val, b: &Val) -> R<Val> { self.rich_eq_from(a, b, false) }
    /// `second`: `a.__eq__` was asked and answered NotImplemented.
    fn rich_eq_from(&mut self, a: &Val, b: &Val, second: bool) -> R<Val> {
        if matches!(a, Val::Inst(_) | Val::Other(_)) || matches!(b, Val::Inst(_) | Val::Other(_)) {
            if let Some(v) = crate::nd::compare_hook(self, CmpOp::Eq, a, b)? { return Ok(v) }
        }
        if let (Val::Inst(_) | Val::Class(_), _) | (_, Val::Inst(_) | Val::Class(_)) = (a, b) {
            let (first, other) = if self.subclass_first(a, b, s::__eq__) { (b, a) } else { (a, b) };
            for (x, y) in [(first, other), (other, first)].into_iter().skip(second as usize) {
                if let Some(r) = self.call_dunder(x, s::__eq__, std::slice::from_ref(y))? { if !matches!(r, Val::NotImpl) { return Ok(r) } } else if self.native_knows(x, y) { break }
            }
            let (x, y) = (a.base(), b.base());
            // (what a class says itself stands for the method of the type below it)
            let said = self.dunder(a, s::__eq__).is_some() && self.dunder(b, s::__eq__).is_some();
            if said || matches!(x, Val::Inst(_) | Val::Class(_)) || matches!(y, Val::Inst(_) | Val::Class(_)) { return Ok(Val::bool(a.is(b))) }
            let (x, y) = (x.clone(), y.clone());
            return self.rich_eq(&x, &y);
        }
        if let (Val::Other(x), _) | (_, Val::Other(x)) = (a, b) { if matches!(x.o, Other::Nd(_)) { return crate::nd::compare(self, CmpOp::Eq, a, b) } }
        self.native_eq(a, b).map(Val::bool)
    }
    /// `x` is made from a built-in type that can compare itself with `y`, so nobody else is asked.
    fn native_knows(&self, x: &Val, y: &Val) -> bool {
        let (p, q) = (x.base(), y.base());
        if !matches!(x, Val::Inst(_)) && !matches!(y, Val::Inst(_)) || matches!(p, Val::Inst(_) | Val::Class(_)) || matches!(q, Val::Inst(_) | Val::Class(_)) { return false }
        match (p.num(), q.num()) { (Some(Num::F(_)), Some(_)) => true, (Some(_), Some(Num::F(_))) => false, (Some(_), Some(_)) => true, (None, None) => bt(p) == bt(q), _ => false }
    }
    /// Whether the reflected method `n` of `b` is asked before the method of `a`.
    pub fn right_first(&mut self, a: &Val, b: &Val, n: Sym) -> bool {
        (self.reflected_first(a, b, n) || matches!((a, b), (x, Val::Inst(y)) if !matches!(x, Val::Inst(_)) && matches!(&y.load, Load::Val(v) if bt(v) == bt(x)))) && self.dunder(b, n).is_some()
    }
    fn reflected_first(&self, a: &Val, b: &Val, n: Sym) -> bool {
        let (Val::Inst(x), Val::Inst(y)) = (a, b) else { return false };
        let (x, y) = (x.cls(), y.cls());
        if Rc::ptr_eq(&x, &y) || !y.is_sub(&x) { return false }
        // only when the subclass has a reflected method of its own
        match (self.class_get(&x, n), self.class_get(&y, n)) { (Some(a), Some(b)) => !a.is(&b), (None, Some(_)) => true, _ => false }
    }
    /// The same for comparisons: also when the subclass inherits the method.
    fn subclass_first(&self, a: &Val, b: &Val, n: Sym) -> bool {
        let (x, y) = match (a, b) {
            (Val::Inst(x), Val::Inst(y)) => (x.cls(), y.cls()),
            // (a class made from the type of a plain value)
            (x, Val::Inst(y)) => return matches!(&y.load, Load::Val(v) if bt(v) == bt(x)) && self.class_get(&y.cls(), n).is_some(),
            _ => return false,
        };
        !Rc::ptr_eq(&x, &y) && y.is_sub(&x) && self.class_get(&y, n).is_some()
    }
    /// `a != b` where a class has a say: each side is asked for `__ne__`, or else for the opposite
    /// of its `__eq__`.
    fn rich_ne(&mut self, a: &Val, b: &Val, second: bool) -> R<Val> {
        let (first, other) = if self.subclass_first(a, b, s::__ne__) || self.subclass_first(a, b, s::__eq__) { (b, a) } else { (a, b) };
        for (x, y) in [(first, other), (other, first)].into_iter().skip(second as usize) {
            if self.dunder(x, s::__ne__).is_some() {
                if let Some(r) = self.call_dunder(x, s::__ne__, std::slice::from_ref(y))? { if !matches!(r, Val::NotImpl) { return Ok(r) } }
                continue;
            }
            // (a class made from a builtin one has the `__ne__` of that)
            if matches!(x, Val::Inst(i) if matches!(i.load, Load::Val(_))) { continue }
            if let Some(r) = self.call_dunder(x, s::__eq__, std::slice::from_ref(y))? { if !matches!(r, Val::NotImpl) { return Ok(Val::bool(!self.truth(&r)?)) } }
        }
        let (x, y) = (a.base(), b.base());
        if matches!(x, Val::Inst(_) | Val::Class(_)) || matches!(y, Val::Inst(_) | Val::Class(_)) { return Ok(Val::bool(!a.is(b))) }
        let (x, y) = (x.clone(), y.clone());
        self.compare(CmpOp::Ne, &x, &y)
    }
    fn native_eq(&mut self, a: &Val, b: &Val) -> R<bool> {
        if let (Some(x), Some(y)) = (a.num(), b.num()) { return Ok(num_eq(&x, &y)) }
        let c = match (crate::cplx::is(a), crate::cplx::is(b)) { (Some(c), _) => Some((c, b)), (_, Some(c)) => Some((c, a)), _ => None };
        if let Some((c, o)) = c { return Ok(match (crate::cplx::is(o), o.num()) { (Some(d), _) => c == d, (_, Some(n)) => c.1 == 0.0 && num_eq(&Num::F(c.0), &n), _ => false }) }
        Ok(match (a, b) {
            (Val::Str(a), Val::Str(b)) => { if a.s.len() == b.s.len() && !a.brief(b) { self.toil(a.s.len())? } a.s == b.s }
            (Val::List(x), Val::List(y)) => {
                if Rc::ptr_eq(x, y) { return Ok(true) }
                if x.v.borrow().len() != y.v.borrow().len() { return Ok(false) }
                let (x, y) = (x.clone(), y.clone());
                self.nested(|vm| {
                    let mut i = 0;
                    loop {
                        let (Some(p), Some(q)) = (x.v.borrow().get(i).cloned(), y.v.borrow().get(i).cloned()) else { return Ok(x.v.borrow().len() == y.v.borrow().len()) };
                        vm.tick(1)?;
                        if !vm.eq(&p, &q)? { return Ok(false) }
                        i += 1;
                    }
                })?
            }
            (Val::Tuple(x), Val::Tuple(y)) => {
                if x.len() != y.len() { return Ok(false) }
                let (x, y) = (x.clone(), y.clone());
                self.nested(|vm| { for (p, q) in x.iter().zip(y.iter()) { vm.tick(1)?; if !vm.eq(p, q)? { return Ok(false) } } Ok(true) })?
            }
            (Val::Dict(x), Val::Dict(y)) => {
                if Rc::ptr_eq(x, y) { return Ok(true) }
                if x.d.borrow().live != y.d.borrow().live { return Ok(false) }
                let es: Vec<Entry> = x.d.borrow().iter().cloned().collect();
                let y = y.clone();
                self.nested(|vm| { for e in &es { vm.tick(2)?; match vm.dict_find(&y, e.h, &e.k)? { Some(v) => if !vm.eq(&e.v, &v)? { return Ok(false) }, None => return Ok(false) } } Ok(true) })?
            }
            (Val::Set(x), Val::Set(y)) => { if x.t.borrow().used != y.t.borrow().used { return Ok(false) } self.subset(x, y)? }
            (Val::Bytes(a), Val::Bytes(b)) => { self.tick(a.len().min(b.len()) as u64 / 256)?; a == b }
            (Val::Range(a), Val::Range(b)) => { let (n, m) = (a.len(), b.len()); n == m && (n == 0 || a.start == b.start && (n == 1 || a.step == b.step)) }
            (Val::Slice(x), Val::Slice(y)) => { let (x, y) = (x.clone(), y.clone()); self.nested(|vm| { vm.tick(1)?; Ok(vm.eq(&x.a, &y.a)? && vm.eq(&x.b, &y.b)? && vm.eq(&x.c, &y.c)?) })? }
            (Val::Bound(x), Val::Bound(y)) => x.f.is(&y.f) && x.me.is(&y.me),
            (Val::Other(x), Val::Other(y)) => match (&x.o, &y.o) {
                (Other::Deque(p, _), Other::Deque(q, _)) => { let (p, q): (Vec<Val>, Vec<Val>) = (p.borrow().iter().cloned().collect(), q.borrow().iter().cloned().collect()); return self.native_eq(&Val::tuple(p), &Val::tuple(q)) }
                (Other::ByteArray(p), Other::ByteArray(q)) => { self.tick(p.borrow().len() as u64 / 256)?; *p.borrow() == *q.borrow() }
                (Other::Memory(_), Other::Memory(_) | Other::ByteArray(_)) | (Other::ByteArray(_), Other::Memory(_)) => self.bytes_of(a) == self.bytes_of(b),
                (Other::View(..), Other::View(..)) => { let (p, q) = (self.to_set(a)?, self.to_set(b)?); return self.native_eq(&Val::Set(p), &Val::Set(q)) }
                (Other::Proxy(p), Other::Proxy(q)) => { let (p, q) = (p.clone(), q.clone()); return self.nested(|vm| vm.eq(&p, &q)) }
                (Other::Alias { origin: o1, args: a1 }, Other::Alias { origin: o2, args: a2 }) => { let (o1, a1, o2, a2) = (o1.clone(), a1.clone(), o2.clone(), a2.clone()); return Ok(o1.is(&o2) && self.eq(&Val::tuple(a1), &Val::tuple(a2))?) }
                (Other::Union(p), Other::Union(q)) => { self.tick((p.len() * q.len()) as u64)?; p.len() == q.len() && p.iter().all(|x| q.iter().any(|y| x.is(y))) }
                (Other::Regex(p, t), Other::Regex(q, u)) => p.flags == q.flags && p.bytes == q.bytes && t.s == u.s,
                (Other::Dtype(p), Other::Dtype(q)) => p == q,
                _ => Rc::ptr_eq(x, y),
            },
            (Val::Other(x), y) | (y, Val::Other(x)) => match (&x.o, y) {
                (Other::ByteArray(p), Val::Bytes(q)) => { self.tick(q.len() as u64 / 256)?; *p.borrow() == **q }
                (Other::Memory(m), Val::Bytes(q)) => !m.released.get() && { self.room(q.len())?; m.bytes() == **q },
                (Other::View(..), Val::Set(q)) => { let q = q.clone(); let p = self.to_set(&Val::Other(x.clone()))?; return self.native_eq(&Val::Set(p), &Val::Set(q)) }
                (Other::Proxy(p), _) => { let p = p.clone(); return self.nested(|vm| vm.eq(&p, y)) }
                (Other::Dtype(_), _) => { let r = crate::nd::dtype_eq(self, a, b)?; return self.truth(&r) }
                _ => false,
            },
            _ => a.is(b),
        })
    }
    fn subset(&mut self, x: &Rc<SetObj>, y: &Rc<SetObj>) -> R<bool> {
        let ks: Vec<(i64, Val)> = x.t.borrow().iter().cloned().collect();
        for (h, k) in &ks { self.tick(1)?; if self.set_find(y, *h, k)?.is_none() { return Ok(false) } }
        Ok(true)
    }

    /// `a op b` after the method of `a` answered NotImplemented.
    pub fn compare_rest(&mut self, op: CmpOp, a: &Val, b: &Val) -> R<Val> {
        if op == CmpOp::Eq { return self.rich_eq_from(a, b, true) }
        if op == CmpOp::Ne { return self.rich_ne(a, b, true) }
        let (_, rd, _) = cmp_dunder(op);
        if let Some(r) = self.call_dunder(b, rd, std::slice::from_ref(a))? { if !matches!(r, Val::NotImpl) { return Ok(r) } }
        self.native_order(op, a, b)
    }
    /// The order of the built-in values below `a` and `b`, when no class said something.
    fn native_order(&mut self, op: CmpOp, a: &Val, b: &Val) -> R<Val> {
        let (d, rd, text) = cmp_dunder(op);
        let (x, y) = (a.base(), b.base());
        let said = self.dunder(a, d).is_some() && self.dunder(b, rd).is_some();
        if said || matches!(x, Val::Inst(_) | Val::Class(_)) || matches!(y, Val::Inst(_) | Val::Class(_)) { return self.no_order(text, a, b) }
        let (x, y) = (x.clone(), y.clone());
        let r = self.compare(op, &x, &y);
        // (the text names the classes, not the built-in types below them)
        if let Err(e) = &r { if std::mem::discriminant(&x) != std::mem::discriminant(&y) && self.is_exc(e, s::TypeError) { return self.no_order(text, a, b) } }
        r
    }
    pub fn compare(&mut self, op: CmpOp, a: &Val, b: &Val) -> R<Val> {
        if matches!(op, CmpOp::Ne | CmpOp::Lt | CmpOp::Le | CmpOp::Gt | CmpOp::Ge) && (matches!(a, Val::Inst(_) | Val::Other(_)) || matches!(b, Val::Inst(_) | Val::Other(_))) {
            if let Some(v) = crate::nd::compare_hook(self, op, a, b)? { return Ok(v) }
        }
        match op {
            CmpOp::Is => return Ok(Val::bool(a.is(b))),
            CmpOp::IsNot => return Ok(Val::bool(!a.is(b))),
            CmpOp::In => return self.contains(b, a).map(Val::bool),
            CmpOp::NotIn => return self.contains(b, a).map(|x| Val::bool(!x)),
            CmpOp::Eq => return self.rich_eq(a, b),
            CmpOp::Ne => {
                if let (Val::Other(x), _) | (_, Val::Other(x)) = (a, b) { if matches!(x.o, Other::Nd(_)) {
                    if matches!(a, Val::Inst(_)) { if let Some(r) = self.call_dunder(a, s::__ne__, std::slice::from_ref(b))? { if !matches!(r, Val::NotImpl) { return Ok(r) } } }
                    return crate::nd::compare(self, op, a, b);
                } }
                if let (Val::Inst(_) | Val::Class(_), _) | (_, Val::Inst(_) | Val::Class(_)) = (a, b) { return self.rich_ne(a, b, false) }
                let r = self.rich_eq(a, b)?;
                return Ok(Val::bool(!Flag::new(self.truth(&r)?).get()));
            }
            _ => {}
        }
        if let (Some(x), Some(y)) = (a.num(), b.num()) { if !matches!((a, b), (Val::Inst(_), _) | (_, Val::Inst(_))) { return Ok(Val::bool(num_cmp(&x, &y).is_some_and(|o| ord_ok(op, o)))) } }
        let (d, rd, _) = cmp_dunder(op);
        if let (Val::Inst(_) | Val::Class(_), _) | (_, Val::Inst(_) | Val::Class(_)) = (a, b) {
            let swap = self.subclass_first(a, b, rd);
            let tries = if swap { [(b, rd, a), (a, d, b)] } else { [(a, d, b), (b, rd, a)] };
            for (x, n, y) in tries { if let Some(r) = self.call_dunder(x, n, std::slice::from_ref(y))? { if !matches!(r, Val::NotImpl) { return Ok(r) } } else if self.native_knows(x, y) { break } }
            return self.native_order(op, a, b);
        }
        match (a, b) {
            (Val::Str(x), Val::Str(y)) => { if !x.brief(y) { self.toil(x.s.len().min(y.s.len()))? } return Ok(Val::bool(ord_ok(op, x.s.cmp(&y.s)))) }
            (Val::List(x), Val::List(y)) => { let (x, y) = (x.v.borrow().clone(), y.v.borrow().clone()); return self.nested(|vm| vm.seq_cmp(op, &x, &y)) }
            (Val::Tuple(x), Val::Tuple(y)) => { let (x, y) = (x.clone(), y.clone()); return self.nested(|vm| vm.seq_cmp(op, &x, &y)) }
            (Val::Bytes(x), Val::Bytes(y)) => return Ok(Val::bool(ord_ok(op, x.cmp(y)))),
            (Val::Set(x), Val::Set(y)) => {
                let (n, m) = (x.t.borrow().used, y.t.borrow().used);
                return Ok(Val::Bool(match op { CmpOp::Le => Flag::new(n <= m && self.subset(x, y)?), CmpOp::Lt => Flag::new(n < m && self.subset(x, y)?), CmpOp::Ge => Flag::new(m <= n && self.subset(y, x)?), _ => Flag::new(m < n && self.subset(y, x)?) }));
            }
            (Val::Other(x), _) | (_, Val::Other(x)) => match &x.o {
                Other::Nd(_) => return crate::nd::compare(self, op, a, b),
                Other::View(Bt::Keys | Bt::Items, _) => { let (p, q) = (self.to_set(a)?, self.to_set(b)?); return self.compare(op, &Val::Set(p), &Val::Set(q)) }
                Other::Deque(..) if matches!((bt(a), bt(b)), (Bt::Deque, Bt::Deque)) => { let (x, y) = (self.collect(a)?, self.collect(b)?); return self.nested(|vm| vm.seq_cmp(op, &x, &y)) }
                Other::ByteArray(_) => { let (x, y) = (self.bytes_of(a), self.bytes_of(b)); if let (Some(x), Some(y)) = (x, y) { return Ok(Val::bool(ord_ok(op, x.cmp(&y)))) } }
                _ => {}
            },
            _ => {}
        }
        self.no_order(cmp_dunder(op).2, a, b)
    }
    fn no_order<T>(&mut self, op: &str, a: &Val, b: &Val) -> R<T> { let (x, y) = (self.tp_name(a), self.tp_name(b)); self.type_err(format!("'{op}' not supported between instances of '{x}' and '{y}'")) }
    fn seq_cmp(&mut self, op: CmpOp, x: &[Val], y: &[Val]) -> R<Val> {
        for (p, q) in x.iter().zip(y) { self.tick(1)?; if !self.eq(p, q)? { return self.compare(op, p, q) } }
        Ok(Val::bool(ord_ok(op, x.len().cmp(&y.len()))))
    }
    /// The same as `compare` for tuples, without a step into the general code for numbers and texts.
    fn tuple_lt(&mut self, x: &TupObj, y: &TupObj) -> R<bool> {
        for (p, q) in x.iter().zip(y.iter()) {
            self.tick(1)?;
            match (p, q) {
                (Val::Int(a), Val::Int(b)) => if a != b { return Ok(a < b) },
                (Val::Str(a), Val::Str(b)) if a.brief(b) => if !Rc::ptr_eq(a, b) && a.s != b.s { return Ok(a.s < b.s) },
                (Val::Float(a), Val::Float(b)) if !a.get().is_nan() && !b.get().is_nan() => if a.get() != b.get() { return Ok(a.get() < b.get()) },
                _ => if !self.nested(|vm| vm.eq(p, q))? { return self.nested(|vm| { let r = vm.compare(CmpOp::Lt, p, q)?; vm.truth(&r) }) },
            }
        }
        Ok(x.len() < y.len())
    }
    /// `a < b` as a bool (sorting, heaps, min/max).
    #[inline]
    pub fn lt(&mut self, a: &Val, b: &Val) -> R<bool> {
        match (a, b) {
            (Val::Int(x), Val::Int(y)) => Ok(x < y),
            (Val::Float(x), Val::Float(y)) => Ok(x.get() < y.get()),
            (Val::Str(x), Val::Str(y)) if x.brief(y) => Ok(x.s < y.s),
            (Val::Tuple(x), Val::Tuple(y)) => self.tuple_lt(x, y),
            _ => { let r = self.compare(CmpOp::Lt, a, b)?; if let Val::Bool(b) = r { Ok(b.get()) } else { self.truth(&r) } }
        }
    }

    /// `a > b` as a bool (`max`).
    #[inline]
    pub fn gt(&mut self, a: &Val, b: &Val) -> R<bool> {
        match (a, b) {
            (Val::Int(x), Val::Int(y)) => Ok(x > y),
            (Val::Float(x), Val::Float(y)) => Ok(x.get() > y.get()),
            (Val::Str(x), Val::Str(y)) if x.brief(y) => Ok(x.s > y.s),
            _ => { let r = self.compare(CmpOp::Gt, a, b)?; if let Val::Bool(b) = r { Ok(b.get()) } else { self.truth(&r) } }
        }
    }

    // ---------------------------------------------------------------------------------- hashing

    pub fn hash(&mut self, v: &Val) -> R<i64> {
        Ok(match v {
            Val::Str(t) => t.hash(),
            Val::Int(n) => int_hash(*n),
            Val::Bool(b) => b.get() as i64,
            Val::None | Val::Unbound => 0xfca86420,
            Val::Float(f) => if f.get().is_nan() { 0 } else { numfmt::float_hash(f.get()) },
            Val::Big(b) => b.py_hash(),
            Val::Tuple(t) => {
                let t = t.clone();
                let acc = self.hash_items(&t)?.wrapping_add(t.len() as u64 ^ (HASH_P5 ^ 3527539));
                if acc == u64::MAX { 1546275796 } else { acc as i64 }
            }
            // as a tuple, but without the length
            Val::Slice(x) => { let acc = self.hash_items(&[x.a.clone(), x.b.clone(), x.c.clone()])?; if acc == u64::MAX { 1546275796 } else { acc as i64 } }
            Val::Bytes(b) => { self.tick(b.len() as u64 / 128)?; str_hash(b) ^ 0x55 }
            Val::Other(o) if matches!(o.o, Other::Complex(..)) => crate::cplx::hash(crate::cplx::is(v).unwrap_or_default()),
            Val::Set(x) if x.frozen => {
                let mut h: u64 = 0;
                for (e, _) in x.t.borrow().iter() { let e = *e as u64; h ^= (e ^ 89869747 ^ (e << 16)).wrapping_mul(3644798167) }
                h ^= (x.t.borrow().used as u64 + 1).wrapping_mul(1927868237);
                h ^= (h >> 11) ^ (h >> 25);
                h = h.wrapping_mul(69069).wrapping_add(907133923);
                if h == u64::MAX { 590923713 } else { h as i64 }
            }
            Val::Inst(i) => {
                let c = i.cls();
                let fl = self.flags(&c);
                if fl.unhashable { let t = self.class_name(&c); return self.type_err(format!("unhashable type: '{t}'")) }
                if fl.hash {
                    if let Some(r) = self.call_dunder(v, s::__hash__, &[])? {
                        return match r.num() { Some(Num::I(n)) => Ok(if n == -1 { -2 } else { n }), Some(Num::B(b)) => Ok(b.py_hash()), _ => self.type_err("__hash__ method should return an integer") };
                    }
                }
                match &i.load { Load::Val(x) => { let x = x.clone(); return self.hash(&x) } _ => i.id as i64 }
            }
            Val::Range(r) => { let t = Val::tuple(vec![Val::Int(r.len()), if r.len() > 0 { Val::Int(r.start) } else { Val::None }, if r.len() > 1 { Val::Int(r.step) } else { Val::None }]); return self.hash(&t) }
            Val::List(_) | Val::Dict(_) | Val::Set(_) => { let t = self.type_name(v); return self.type_err(format!("unhashable type: '{t}'")) }
            Val::Bound(b) => { let (f, me) = (b.f.clone(), self.id_of(&b.me)); self.hash(&f)? ^ me }
            Val::Other(o) => match &o.o {
                Other::Deque(..) | Other::ByteArray(_) | Other::View(..) | Other::Nd(_) | Other::Proxy(_) => { let t = self.type_name(v); return self.type_err(format!("unhashable type: '{t}'")) }
                Other::Alias { origin, args } => { let t = Val::tuple(std::iter::once(origin.clone()).chain(args.iter().cloned()).collect()); return self.hash(&t) }
                Other::Union(a) => { let mut h = 0; for x in a.clone() { h ^= self.hash(&x)? } h }
                Other::Regex(r, p) => p.hash() ^ r.flags as i64,
                Other::Memory(m) => { if !m.readonly() { return self.value_err("cannot hash writable memoryview object") } let b = Val::bytes(m.bytes()); return self.hash(&b) }
                _ => o.id as i64,
            },
            Val::Class(c) => { if let Some(r) = self.call_dunder(v, s::__hash__, &[])? { if let Some(n) = r.small() { return Ok(n) } } c.id as i64 }
            v => self.id_of(v) >> 4,
        })
    }

    fn hash_items(&mut self, t: &[Val]) -> R<u64> {
        self.nested(|vm| {
            // before the walk: a tuple of shared tuples has exponentially many paths
            vm.tick(1 + t.len() as u64 / 4)?;
            let mut acc = HASH_P5;
            for x in t { let lane = vm.hash(x)? as u64; acc = acc.wrapping_add(lane.wrapping_mul(14029467366897019727)).rotate_left(31).wrapping_mul(11400714785074694791) }
            Ok(acc)
        })
    }

    // ------------------------------------------------------------------------- dicts and sets

    /// Position of `k` (its hash is `h`) in a dict.
    pub fn dict_pos(&mut self, d: &Rc<DictObj>, h: i64, k: &Val) -> R<Option<usize>> {
        let mut skip: Vec<usize> = vec![];
        loop {
            let r = d.d.borrow().find(h, k, &skip);
            match r {
                Look::Found(i) => return Ok(Some(i)),
                Look::Missing => return Ok(None),
                Look::Ask(i) => {
                    let c = d.d.borrow().e[i].k.clone();
                    self.tick(2 + skip.len() as u64 / 8)?;
                    let same = self.eq(&c, k)?;
                    // `__eq__` may have changed the dict: then look again
                    if !d.d.borrow().e.get(i).is_some_and(|e| e.k.is(&c)) { skip.clear(); continue }
                    if same { return Ok(Some(i)) }
                    skip.push(i)
                }
            }
        }
    }
    pub fn dict_find(&mut self, d: &Rc<DictObj>, h: i64, k: &Val) -> R<Option<Val>> { Ok(self.dict_pos(d, h, k)?.and_then(|i| d.d.borrow().e.get(i).map(|e| e.v.clone()))) }
    #[inline]
    pub fn dict_get(&mut self, d: &Rc<DictObj>, k: &Val) -> R<Option<Val>> {
        if let Val::Str(t) = k { self.st.fuel -= t.s.len() as i64 / 256; let b = d.d.borrow(); if !b.odd { return Ok(b.find_str(t.hash(), &t.s).map(|i| b.e[i].v.clone())) } }
        let h = self.hash(k)?;
        self.dict_find(d, h, k)
    }
    /// `d.setdefault(k, v)`: one hash, as in CPython.
    pub fn dict_default(&mut self, d: &Rc<DictObj>, k: &Val, v: Val) -> R<Val> {
        if matches!(k, Val::Str(_)) || d.names.get() { return Ok(match self.dict_get(d, k)? { Some(v) => v, None => { self.dict_set(d, k.clone(), v.clone())?; v } }) }
        let h = self.hash(k)?;
        if let Some(v) = self.dict_find(d, h, k)? { return Ok(v) }
        d.note(&v);
        d.note(k);
        d.d.borrow_mut().push(h, k.clone(), v.clone());
        Ok(v)
    }
    #[inline]
    pub fn dict_set(&mut self, d: &Rc<DictObj>, k: Val, v: Val) -> R<()> {
        d.note(&v);
        if d.names.get() { self.write_globals(d, &k, &v) }
        let odd = d.d.borrow().odd;
        if let (Val::Str(t), false) = (&k, odd) {
            self.st.fuel -= t.s.len() as i64 / 256;
            let h = t.hash();
            let mut b = d.d.borrow_mut();
            match b.find_str(h, &t.s) { Some(i) => { let old = std::mem::replace(&mut b.e[i].v, v); drop(b); drop(old) } None => b.push(h, k, v) }
            return Ok(());
        }
        let h = self.hash(&k)?;
        self.dict_put(d, h, k, v)
    }
    /// `d[k] = v` when the hash of `k` is known: CPython does not call `__hash__` again.
    pub fn dict_put(&mut self, d: &Rc<DictObj>, h: i64, k: Val, v: Val) -> R<()> {
        d.note(&v);
        match self.dict_pos(d, h, &k)? {
            Some(i) => { let old = std::mem::replace(&mut d.d.borrow_mut().e[i].v, v); drop(old) }
            None => { d.note(&k); d.d.borrow_mut().push(h, k, v) }
        }
        Ok(())
    }
    /// The keys of a plain dict or set with the hashes they have.
    pub fn hashed_keys(&self, v: &Val) -> Option<Vec<(i64, Val)>> {
        match v { Val::Dict(d) if !d.isdefault => Some(d.d.borrow().iter().map(|e| (e.h, e.k.clone())).collect()), Val::Set(x) => Some(x.t.borrow().iter().cloned().collect()), _ => None }
    }
    #[cold]
    pub fn write_globals(&mut self, d: &Rc<DictObj>, k: &Val, v: &Val) {
        let m = self.st.mods.iter().position(|m| m.dict.as_ref().is_some_and(|x| Rc::ptr_eq(x, d)));
        if let (Some(m), Some(t)) = (m, k.as_str()) { let n = self.st.names.sym(&t.s); self.st.mods[m].set(n, v.clone()) }
    }
    pub fn dict_del(&mut self, d: &Rc<DictObj>, k: &Val) -> R<Option<Val>> {
        let h = self.hash(k)?;
        let p = self.dict_pos(d, h, k)?;
        if d.names.get() && p.is_some() { self.write_globals(d, k, &Val::Unbound) }
        Ok(p.map(|i| d.d.borrow_mut().remove(i).1))
    }
    pub fn set_find(&mut self, o: &Rc<SetObj>, h: i64, k: &Val) -> R<Option<usize>> {
        self.long_key(k)?;
        let mut skip: Vec<usize> = vec![];
        loop {
            let r = o.t.borrow().find(h, k, &skip);
            match r {
                Look::Found(i) => return Ok(Some(i)),
                Look::Missing => return Ok(None),
                Look::Ask(i) => {
                    let c = o.t.borrow().t[i].1.clone();
                    self.tick(2 + skip.len() as u64 / 8)?;
                    let same = self.eq(&c, k)?;
                    if !o.t.borrow().t.get(i).is_some_and(|e| e.1.is(&c)) { skip.clear(); continue }
                    if same { return Ok(Some(i)) }
                    skip.push(i)
                }
            }
        }
    }
    /// Add an item; `false` when it was there.
    pub fn set_add(&mut self, o: &Rc<SetObj>, k: Val) -> R<bool> {
        let h = self.hash(&k)?;
        if self.set_find(o, h, &k)?.is_some() { return Ok(false) }
        o.note(&k);
        o.t.borrow_mut().push(h, k);
        Ok(true)
    }
    pub fn set_has(&mut self, o: &Rc<SetObj>, k: &Val) -> R<bool> { let h = self.hash(k)?; Ok(self.set_find(o, h, k)?.is_some()) }
    pub fn set_update(&mut self, o: &Rc<SetObj>, v: &Val) -> R<()> {
        match v.base() {
            Val::Set(x) => {
                if Rc::ptr_eq(x, o) { return Ok(()) }
                let n = x.t.borrow().used;
                self.tick(n as u64)?;
                if o.t.borrow().fresh() { let c = SetTable::copy_of(&x.t.borrow()); if c.t.iter().any(|e| e.1.nests()) { o.note(&Val::tuple(vec![])) } *o.t.borrow_mut() = c; return Ok(()) }
                if !o.t.borrow().t.is_empty() { o.t.borrow_mut().presize(n) }
                let left = {
                    let (from, mut to) = (x.t.borrow(), o.t.borrow_mut());
                    let mut items = from.iter();
                    let mut left = vec![];
                    for (h, k) in items.by_ref() {
                        self.long_key(k)?;
                        match to.find(*h, k, &[]) { Look::Found(_) => {} Look::Missing => { o.note(k); to.push(*h, k.clone()) } Look::Ask(_) => { left.push((*h, k.clone())); break } }
                    }
                    left.extend(items.cloned());
                    left
                };
                // from the first key that needs `__eq__`, on a copy: the sets may change
                for (h, k) in left { if self.set_find(o, h, &k)?.is_none() { o.note(&k); o.t.borrow_mut().push(h, k) } }
            }
            // (a subclass and a defaultdict: as any iterable)
            Val::Dict(d) if !d.isdefault && !matches!(v, Val::Inst(_)) => {
                let ks = self.hashed_keys(v).unwrap_or_default();
                o.t.borrow_mut().presize(ks.len());
                self.tick(ks.len() as u64)?;
                for (h, k) in ks { if self.set_find(o, h, &k)?.is_none() { o.note(&k); o.t.borrow_mut().push(h, k) } }
            }
            Val::List(l) if !matches!(v, Val::Inst(_)) => {
                let mut i = 0;
                loop {
                    // ints and strs need no user code: a run of them goes in one borrow
                    let k = {
                        let (xs, mut t) = (l.v.borrow(), o.t.borrow_mut());
                        loop {
                            let Some(k) = xs.get(i) else { break None };
                            i += 1;
                            self.tick(1)?;
                            let h = match k { Val::Int(n) => int_hash(*n), Val::Str(x) => { self.long_key(k)?; x.hash() } _ => break Some(k.clone()) };
                            match t.find(h, k, &[]) { Look::Found(_) => {} Look::Missing => t.push(h, k.clone()), Look::Ask(_) => break Some(k.clone()) }
                        }
                    };
                    let Some(k) = k else { break };
                    self.set_add(o, k)?;
                }
            }
            _ => { let it = self.iter(v)?; while let Some(k) = self.next(&it)? { self.tick(1)?; self.set_add(o, k)?; } }
        }
        Ok(())
    }
    pub fn to_set(&mut self, v: &Val) -> R<Rc<SetObj>> {
        if let Val::Set(x) = v.base() { return Ok(x.clone()) }
        let o = SetObj::new(SetTable::default(), false);
        self.set_update(&o, v)?;
        Ok(o)
    }
    /// Comparing a long str key with its equal costs its length.
    #[inline]
    fn long_key(&mut self, k: &Val) -> R<()> {
        match k { Val::Str(t) if t.s.len() >= 256 => self.tick(t.s.len() as u64 / 256), _ => Ok(()) }
    }
    /// Put into `out` (empty) the keys of `from` that are in `other`, or those
    /// that are not.
    fn set_filter(&mut self, out: &Rc<SetObj>, from: &Rc<SetObj>, other: &Rc<SetObj>, keep: bool) -> R<()> {
        let left = {
            let (src, look, mut to) = (from.t.borrow(), other.t.borrow(), out.t.borrow_mut());
            let mut items = src.iter();
            let mut left = vec![];
            for (h, k) in items.by_ref() {
                self.long_key(k)?;
                match look.find(*h, k, &[]) {
                    Look::Ask(_) => { left.push((*h, k.clone())); break }
                    r => if matches!(r, Look::Found(_)) == keep { out.note(k); to.push(*h, k.clone()) }
                }
            }
            left.extend(items.cloned());
            left
        };
        // from the first key that needs `__eq__`, on a copy: the sets may change
        for (h, k) in left { if self.set_find(other, h, &k)?.is_some() == keep { out.note(&k); out.t.borrow_mut().push(h, k) } }
        Ok(())
    }
    /// `& | - ^` on sets. The result has the type of `a`.
    pub fn set_op(&mut self, op: BinOp, a: &Rc<SetObj>, b: &Rc<SetObj>, frozen: bool) -> R<Val> {
        let out = SetObj::new(SetTable::default(), frozen);
        self.tick((a.t.borrow().used + b.t.borrow().used) as u64)?;
        // (the same set twice: a copy)
        if Rc::ptr_eq(a, b) && matches!(op, BinOp::And | BinOp::Or) { self.set_update(&out, &Val::Set(a.clone()))?; return Ok(Val::Set(out)) }
        match op {
            BinOp::Or => { self.set_update(&out, &Val::Set(a.clone()))?; self.set_update(&out, &Val::Set(b.clone()))? }
            BinOp::And => {
                let (big, small) = if b.t.borrow().used > a.t.borrow().used { (b, a) } else { (a, b) };
                self.set_filter(&out, small, big, true)?
            }
            // few keys go: from a copy. The way decides the order, so it is CPython's.
            BinOp::Sub if a.t.borrow().used >> 2 > b.t.borrow().used => { self.set_update(&out, &Val::Set(a.clone()))?; self.set_change(op, &out, b)? }
            BinOp::Sub => self.set_filter(&out, a, b, false)?,
            // symmetric difference: a copy of `b` toggled with the items of `a`
            _ => { self.set_update(&out, &Val::Set(b.clone()))?; self.set_change(op, &out, a)? }
        }
        Ok(Val::Set(out))
    }
    /// The keys of `v`, in its order, that are in `x`.
    pub fn set_common(&mut self, x: &Rc<SetObj>, v: &Val, frozen: bool) -> R<Rc<SetObj>> {
        let out = SetObj::new(SetTable::default(), frozen);
        let it = self.iter(v)?;
        while let Some(k) = self.next(&it)? {
            self.tick(1)?;
            let h = self.hash(&k)?;
            if self.set_find(x, h, &k)?.is_some() && self.set_find(&out, h, &k)?.is_none() { out.note(&k); out.t.borrow_mut().push(h, k) }
        }
        Ok(out)
    }
    /// `& | - ^` where a side is a view of a dict: CPython changes a set of the left keys.
    fn view_op(&mut self, op: BinOp, a: &Val, b: &Val) -> R<Val> {
        if op == BinOp::And {
            // the view is asked for the items of the other side (the longer view when both are)
            let view = |v: &Val| matches!(v, Val::Other(o) if matches!(o.o, Other::View(..)));
            let (v, o) = if view(a) && !(view(b) && self.len(b)? > self.len(a)?) { (a, b) } else { (b, a) };
            let v = self.to_set(v)?;
            return self.set_common(&v, o, false).map(Val::Set);
        }
        let out = SetObj::new(SetTable::default(), false);
        // (the keys of a dict come from the dict itself)
        let left = match a { Val::Other(o) => match &o.o { Other::View(Bt::Keys, d) if !d.isdefault => Val::Dict(d.clone()), _ => a.clone() }, _ => a.clone() };
        self.set_update(&out, &left)?;
        if op == BinOp::Or { self.set_update(&out, b)?; return Ok(Val::Set(out)) }
        let y = self.to_set(b)?;
        let n = y.t.borrow().used;
        self.tick(n as u64)?;
        self.set_change(op, &out, &y)?;
        Ok(Val::Set(out))
    }
    /// `x -= y` or `x ^= y` in the table that `x` has, as in CPython: its free slots decide the
    /// order. The caller pays.
    pub fn set_change(&mut self, op: BinOp, x: &Rc<SetObj>, y: &Rc<SetObj>) -> R<()> {
        if Rc::ptr_eq(x, y) { let t = std::mem::take(&mut *x.t.borrow_mut()); drop(t); return Ok(()) }
        // a much longer `y`: only its keys that are in `x`
        let part = SetObj::new(SetTable::default(), false);
        let few = op == BinOp::Sub && y.t.borrow().used >> 3 > x.t.borrow().used;
        if few { self.set_filter(&part, x, y, true)? }
        let ks: Vec<(i64, Val)> = (if few { &part } else { y }).t.borrow().iter().cloned().collect();
        self.set_toggle(op, x, ks)
    }
    pub fn set_toggle(&mut self, op: BinOp, x: &Rc<SetObj>, ks: Vec<(i64, Val)>) -> R<()> {
        for (h, k) in ks {
            match self.set_find(x, h, &k)? {
                Some(i) => { let old = x.t.borrow_mut().remove(i); drop(old) }
                None => if op == BinOp::Xor { x.note(&k); x.t.borrow_mut().push(h, k) }
            }
        }
        if op == BinOp::Sub { x.t.borrow_mut().clean() }
        Ok(())
    }
    /// Key/value pairs of a mapping (`None` when it is not one).
    pub fn mapping_items(&mut self, v: &Val) -> R<Option<Vec<(Val, Val)>>> {
        if let Val::Other(o) = v { if let Other::Proxy(d) = &o.o { let d = d.clone(); return self.mapping_items(&d) } }
        if let Val::Dict(d) = v.base() { if !matches!(v, Val::Inst(_)) || self.dunder(v, s::__iter__).is_none() { let n = d.d.borrow().live; self.tick(n as u64)?; return Ok(Some(d.d.borrow().iter().map(|e| (e.k.clone(), e.v.clone())).collect())) } }
        if !self.has_method(v, s::keys) { return Ok(None) }
        let ks = self.method(v, s::keys, &[])?;
        let mut out = vec![];
        for k in self.collect(&ks)? { let x = self.getitem(v, &k)?; out.push((k, x)) }
        Ok(Some(out))
    }
    /// Fill an empty dict from a plain one in one step. False: not that case.
    pub fn dict_copy(&mut self, d: &Rc<DictObj>, v: &Val) -> R<bool> {
        let Val::Dict(x) = v else { return Ok(false) };
        if Rc::ptr_eq(x, d) || d.names.get() || !d.d.borrow().e.is_empty() { return Ok(false) }
        let n = x.d.borrow().live;
        self.tick(n as u64)?;
        self.room(n * 40)?;
        let t = x.d.borrow().compacted();
        if let Some(e) = t.e.iter().find(|e| e.v.nests() || e.k.nests()) { d.note(if e.v.nests() { &e.v } else { &e.k }) }
        *d.d.borrow_mut() = t;
        Ok(true)
    }
    /// Put a plain dict into another one with the hashes it has. False: not
    /// that case. The source is copied first: a `__eq__` may change it.
    pub fn dict_merge(&mut self, d: &Rc<DictObj>, v: &Val) -> R<bool> {
        let Val::Dict(x) = v else { return Ok(false) };
        if Rc::ptr_eq(x, d) || d.names.get() { return Ok(false) }
        let n = x.d.borrow().live;
        self.tick(n as u64)?;
        self.room(n * 40)?;
        let items: Vec<(i64, Val, Val)> = x.d.borrow().iter().map(|e| (e.h, e.k.clone(), e.v.clone())).collect();
        for (h, k, v) in items {
            self.long_key(&k)?;
            let at = d.d.borrow().find(h, &k, &[]);
            match at {
                Look::Found(i) => { d.note(&v); let old = std::mem::replace(&mut d.d.borrow_mut().e[i].v, v); drop(old) }
                Look::Missing => { d.note(&k); d.note(&v); d.d.borrow_mut().push(h, k, v) }
                Look::Ask(_) => {
                    let was = { let t = x.d.borrow(); (t.live, t.end) };
                    self.dict_put(d, h, k, v)?;
                    if was != { let t = x.d.borrow(); (t.live, t.end) } { return self.err(s::RuntimeError, "dict mutated during update") }
                }
            }
        }
        Ok(true)
    }
    /// `d.update(v)` for a mapping or pairs.
    pub fn dict_update(&mut self, d: &Rc<DictObj>, v: &Val) -> R<()> {
        if self.dict_copy(d, v)? || self.dict_merge(d, v)? { return Ok(()) }
        if let Some(items) = self.mapping_items(v)? { for (k, x) in items { self.dict_set(d, k, x)? } return Ok(()) }
        let it = self.iter(v)?;
        let mut i = 0;
        // `zip`, `items()` and `enumerate` give their pairs without a tuple
        if let Val::Iter(z) = &it {
            while let Pair::Two(k, x) = self.pair(z) { self.tick(2)?; self.dict_set(d, k, x)?; i += 1 }
        }
        while let Some(p) = self.next(&it)? {
            self.tick(2)?;
            if !self.is_iterable(&p) { return self.type_err(format!("cannot convert dictionary update sequence element #{i} to a sequence")) }
            let kv = self.collect(&p)?;
            if kv.len() != 2 { return self.value_err(format!("dictionary update sequence element #{i} has length {}; 2 is required", kv.len())) }
            let mut kv = kv.into_iter();
            if let (Some(k), Some(x)) = (kv.next(), kv.next()) { self.dict_set(d, k, x)? }
            i += 1;
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------- arithmetic

    pub fn binop(&mut self, op: BinOp, a: &Val, b: &Val, inplace: bool) -> R<Val> {
        if let (Val::Inst(_), _) | (_, Val::Inst(_)) = (a, b) {
            if let Some(v) = crate::nd::binop_inst(self, op, a, b, inplace)? { return Ok(v) }
            return self.inst_binop(op, a, b, inplace)
        }
        let class = matches!(a, Val::Class(c) if c.meta.is_some()) || matches!(b, Val::Class(c) if c.meta.is_some());
        if !class { if let Some(v) = self.native_binop(op, a, b, inplace)? { return Ok(v) } }
        if class {
            let (d, r, _) = dunders(op);
            if let Some(v) = self.call_dunder(a, d, std::slice::from_ref(b))? { if !matches!(v, Val::NotImpl) { return Ok(v) } }
            if let Some(v) = self.call_dunder(b, r, std::slice::from_ref(a))? { if !matches!(v, Val::NotImpl) { return Ok(v) } }
            // (`C | None` makes a type)
            if let Some(v) = self.native_binop(op, a, b, inplace)? { return Ok(v) }
        }
        self.bad_operands(op, a, b, inplace)
    }
    fn tp_name(&mut self, v: &Val) -> String {
        match v {
            Val::Inst(i) => {
                let c = i.cls();
                let module = c.dict.borrow().get(&s::__module__).and_then(|m| m.as_str().map(|t| t.s.clone()));
                match module.as_deref() { Some(m @ ("datetime" | "decimal")) => format!("{m}.{}", self.class_name(&c)), _ => self.class_name(&c) }
            }
            Val::Other(_) | Val::Dict(_) => self.class_of(v).name.borrow().s.clone(),
            v => self.type_name(v),
        }
    }
    fn bad_operands<T>(&mut self, op: BinOp, a: &Val, b: &Val, inplace: bool) -> R<T> {
        let (x, y) = (self.type_name(a), self.type_name(b));
        // (a method of the class itself was asked: the text of the built-in type is not for it)
        let own = matches!(a, Val::Inst(_)) && self.dunder(a, dunders(op).0).is_some();
        if op == BinOp::Add && !own {
            match a.base() {
                Val::Str(_) if !inplace || true => return self.type_err(format!("can only concatenate str (not \"{y}\") to str")),
                Val::List(_) if !inplace => return self.type_err(format!("can only concatenate list (not \"{y}\") to list")),
                Val::Tuple(_) => return self.type_err(format!("can only concatenate tuple (not \"{y}\") to tuple")),
                Val::Bytes(_) => return self.type_err(format!("can't concat {y} to bytes")),
                Val::Other(o) if matches!(o.o, Other::Deque(..)) => return self.type_err(format!("can only concatenate deque (not \"{y}\") to deque")),
                _ => {}
            }
        }
        if op == BinOp::Mul { for (p, q) in [(a, &y), (b, &x)].into_iter().skip(own as usize) { if matches!(p.base(), Val::Str(_) | Val::List(_) | Val::Tuple(_) | Val::Bytes(_)) { return self.type_err(format!("can't multiply sequence by non-int of type '{q}'")) } } }
        let t = if op == BinOp::Pow { "** or pow()".to_string() } else { op_text(op).to_string() };
        let (x, y) = (self.tp_name(a), self.tp_name(b));
        let eq = if inplace { if op == BinOp::Pow { return self.type_err(format!("unsupported operand type(s) for **=: '{x}' and '{y}'")) } "=" } else { "" };
        self.type_err(format!("unsupported operand type(s) for {t}{eq}: '{x}' and '{y}'"))
    }
    fn inst_binop(&mut self, op: BinOp, a: &Val, b: &Val, inplace: bool) -> R<Val> { self.inst_binop_from(op, a, b, inplace, 0) }
    /// The same after the first methods answered NotImplemented: 1: `a.__iadd__`, 2: `a.__add__` too.
    pub fn inst_binop_from(&mut self, op: BinOp, a: &Val, b: &Val, inplace: bool, from: u8) -> R<Val> {
        let (d, r, i) = dunders(op);
        if inplace && from == 0 { if let Some(v) = self.call_dunder(a, i, std::slice::from_ref(b))? { if !matches!(v, Val::NotImpl) { return Ok(v) } } }
        let same = match (a, b) { (Val::Inst(x), Val::Inst(y)) => Rc::ptr_eq(&x.cls(), &y.cls()), _ => false };
        // a subclass on the right goes first
        let first = from < 2 && !same && self.right_first(a, b, r);
        let (own, other) = (self.dunder(a, d).is_some(), self.dunder(b, r).is_some());
        // a list, set or dict class without an in-place method of its own has the one of the type
        if inplace && matches!(a, Val::Inst(_)) && self.dunder(a, i).is_none() && from == 0 && match a.base() { Val::List(_) | Val::Set(_) | Val::Dict(_) => true, Val::Other(o) => matches!(o.o, Other::Deque(..) | Other::ByteArray(_)), _ => false } && !matches!(b.base(), Val::Inst(_)) {
            let (x, y) = (a.base().clone(), b.base().clone());
            if let Some(v) = self.native_binop(op, &x, &y, true)? { return Ok(if v.is(&x) { a.clone() } else { v }) }
        }
        if first { if let Some(v) = self.call_dunder(b, r, std::slice::from_ref(a))? { if !matches!(v, Val::NotImpl) { return Ok(v) } } }
        if from < 2 { if let Some(v) = self.call_dunder(a, d, std::slice::from_ref(b))? { if !matches!(v, Val::NotImpl) { return Ok(v) } } }
        // the operator of the type below `a` comes before the right side
        // (but a sequence joins and repeats only after every method was asked)
        let seq = matches!(op, BinOp::Add | BinOp::Mul) && a.base().num().is_none();
        let early = !own && other && !first && !seq && !(op == BinOp::Mul && b.base().num().is_none()) && !matches!(a.base(), Val::Inst(_));
        if early { if let Some(v) = self.inst_native(op, a, b, inplace)? { return Ok(v) } }
        if !first && !same { if let Some(v) = self.call_dunder(b, r, std::slice::from_ref(a))? { if !matches!(v, Val::NotImpl) { return Ok(v) } } }
        // (a method that answered NotImplemented stands for the one of the type)
        if !early && !(own && (same || other || seq)) { if let Some(v) = self.inst_native(op, a, b, inplace)? { return Ok(v) } }
        self.bad_operands(op, a, b, inplace)
    }
    /// The operator of the built-in values below `a` and `b`.
    fn inst_native(&mut self, op: BinOp, a: &Val, b: &Val, inplace: bool) -> R<Option<Val>> {
        let (mut x, mut y) = (a.base().clone(), b.base().clone());
        let seq = |v: &Val| matches!(v, Val::Str(_) | Val::List(_) | Val::Tuple(_) | Val::Bytes(_)) || matches!(v, Val::Other(o) if matches!(o.o, Other::ByteArray(_) | Other::Deque(..)));
        if op == BinOp::Mul && seq(&x) && matches!(y, Val::Inst(_)) && self.dunder(b, s::__index__).is_some() { y = Val::Int(self.index(b)?) }
        if op == BinOp::Mul && seq(&y) && matches!(x, Val::Inst(_)) && self.dunder(a, s::__index__).is_some() { x = Val::Int(self.index(a)?) }
        if !matches!(x, Val::Inst(_)) && (!matches!(y, Val::Inst(_)) || (op == BinOp::Mod && matches!(x, Val::Str(_) | Val::Bytes(_)))) {
            if let Some(v) = self.native_binop(op, &x, &y, inplace)? {
                // an in-place change of a list/set/dict subclass keeps the object
                if inplace && v.is(&x) && !matches!(x, Val::Int(_) | Val::Str(_) | Val::Float(_) | Val::Tuple(_)) { return Ok(Some(a.clone())) }
                return Ok(Some(v));
            }
        }
        Ok(None)
    }

    /// Binary operators of native values. `None`: not defined for these types.
    pub fn native_binop(&mut self, op: BinOp, a: &Val, b: &Val, inplace: bool) -> R<Option<Val>> {
        if op == BinOp::Or && !inplace {
            // (a read-only view stands for its mapping)
            let under = |v: &Val| match v { Val::Other(o) => match &o.o { Other::Proxy(p) => Some(p.clone()), _ => None }, _ => None };
            let (p, q) = (under(a), under(b));
            if p.is_some() || q.is_some() { return self.nested(|vm| vm.binop(op, p.as_ref().unwrap_or(a), q.as_ref().unwrap_or(b), false)).map(Some) }
        }
        if let (Val::Other(x), _) | (_, Val::Other(x)) = (a, b) { if matches!(x.o, Other::Nd(_)) { return crate::nd::binop(self, op, a, b, inplace) } }
        if crate::cplx::is(a).is_some() || crate::cplx::is(b).is_some() { return crate::cplx::binop(self, op, a, b) }
        if let (Some(x), Some(y)) = (a.num(), b.num()) {
            if let (Val::Bool(p), Val::Bool(q)) = (a, b) { match op { BinOp::And => return Ok(Some(Val::bool(p.get() & q.get()))), BinOp::Or => return Ok(Some(Val::bool(p.get() | q.get()))), BinOp::Xor => return Ok(Some(Val::bool(p.get() ^ q.get()))), _ => {} } }
            return self.num_op(op, x, y);
        }
        Ok(Some(match (op, a, b) {
            // (the price of `x += y` is the same whether `x` can grow in place or not)
            (BinOp::Add, Val::Str(x), Val::Str(y)) if inplace => { let n = x.s.len(); self.longer(n, y.s.len())?; if n >= LONG { ptl_rt::sandbox::reserve(n + y.s.len())?; self.toil(n)? } Val::Str(Rc::new(x.plus(y))) }
            (BinOp::Add, Val::Str(x), Val::Str(y)) => { self.room(x.s.len() + y.s.len())?; let mut t = String::with_capacity(x.s.len() + y.s.len()); t.push_str(&x.s); t.push_str(&y.s); Val::string(t) }
            (BinOp::Add, Val::List(x), y) if inplace => { let xs = self.collect(y)?; self.grow(x, xs)?; a.clone() }
            (BinOp::Add, Val::List(x), Val::List(y)) => { let n = x.v.borrow().len() + y.v.borrow().len(); self.room(n * 16)?; let mut v = Vec::with_capacity(n); v.extend(x.v.borrow().iter().cloned()); v.extend(y.v.borrow().iter().cloned()); Val::list(v) }
            (BinOp::Add, Val::Tuple(x), Val::Tuple(y)) => { self.room((x.len() + y.len()) * 16)?; Val::tuple(x.iter().chain(y.iter()).cloned().collect()) }
            (BinOp::Add, Val::Bytes(x), Val::Bytes(y)) => { self.room(x.len() + y.len())?; Val::bytes([&x[..], &y[..]].concat()) }
            (BinOp::Add, Val::Bytes(_), _) | (BinOp::Add, Val::Other(_), _) if self.bytes_of(a).is_some() && self.bytes_of(b).is_some() => {
                let (Some(mut x), Some(y)) = (self.bytes_of(a), self.bytes_of(b)) else { return Ok(None) };
                self.room(x.len() + y.len())?;
                if let (true, Val::Other(o)) = (inplace, a) { if let Other::ByteArray(v) = &o.o { v.borrow_mut().extend(y); return Ok(Some(a.clone())) } }
                x.extend(y);
                if matches!(a, Val::Bytes(_)) { Val::bytes(x) } else { Val::other(Other::ByteArray(x.into())) }
            }
            (BinOp::Mul, _, Val::Int(_) | Val::Bool(_)) => { let n = b.small().unwrap_or(0); return self.repeat(a, n, inplace) }
            (BinOp::Mul, Val::Int(_) | Val::Bool(_), _) => { let n = a.small().unwrap_or(0); return self.repeat(b, n, false) }
            (BinOp::Mul, Val::Big(_), Val::Str(_) | Val::List(_) | Val::Tuple(_)) | (BinOp::Mul, Val::Str(_) | Val::List(_) | Val::Tuple(_), Val::Big(_)) => return self.err(s::OverflowError, "cannot fit 'int' into an index-sized integer"),
            (BinOp::Mod, Val::Str(t), _) => { let t = t.clone(); return self.percent(&t.s, b, false).map(|t| Some(Val::string(t))) }
            (BinOp::Mod, Val::Bytes(t), _) => { let t: String = t.iter().map(|b| *b as char).collect(); let r = self.percent(&t, b, true)?; Val::bytes(r.chars().map(|c| c as u8).collect()) }
            (BinOp::Mod, Val::Other(o), _) if matches!(o.o, Other::ByteArray(..)) => { let t: String = self.bytes_of(a).unwrap_or_default().iter().map(|b| *b as char).collect(); let r = self.percent(&t, b, true)?; Val::other(Other::ByteArray(r.chars().map(|c| c as u8).collect::<Vec<u8>>().into())) }
            (BinOp::And | BinOp::Or | BinOp::Sub | BinOp::Xor, Val::Set(x), Val::Set(y)) => {
                if inplace && !x.frozen {
                    match op {
                        BinOp::Or => self.set_update(x, b)?,
                        BinOp::Sub | BinOp::Xor => { let n = x.t.borrow().used + y.t.borrow().used; self.tick(n as u64)?; self.set_change(op, x, y)? }
                        _ => { let r = self.set_op(op, x, y, false)?; if let Val::Set(r) = r { if r.t.borrow().iter().any(|e| e.1.nests()) { x.note(&Val::tuple(vec![])) } let t = std::mem::take(&mut *r.t.borrow_mut()); let old = std::mem::replace(&mut *x.t.borrow_mut(), t); drop(old) } }
                    }
                    return Ok(Some(a.clone()));
                }
                return self.set_op(op, x, y, x.frozen).map(Some);
            }
            (BinOp::And | BinOp::Or | BinOp::Sub | BinOp::Xor, _, _) if self.view_set(a, b) => return self.view_op(op, a, b).map(Some),
            (BinOp::Or, Val::Dict(x), Val::Dict(_)) => {
                if inplace { self.dict_update(x, b)?; return Ok(Some(a.clone())) }
                let t = x.d.borrow().clone();
                self.tick(t.live as u64)?;
                let d = if x.isdefault { DictObj::with_factory(t, x.factory.borrow().clone()) } else { DictObj::new(t) };
                self.dict_update(&d, b)?;
                Val::Dict(d)
            }
            (BinOp::Or, Val::Dict(x), _) if inplace => { self.dict_update(x, b)?; a.clone() }
            (BinOp::Or, Val::Class(_) | Val::None | Val::Other(_), Val::Class(_) | Val::None | Val::Other(_) | Val::Str(_)) if self.typeish(a) && (self.typeish(b) || matches!((a, b), (Val::Other(_), Val::Str(_)))) && !(a.is_none() && b.is_none()) => {
                let mut v = vec![];
                for x in [a, b] { match x { Val::Other(o) => if let Other::Union(u) = &o.o { v.extend(u.iter().cloned()) } else { v.push(x.clone()) }, Val::None => v.push(Val::Class(bt_class(Bt::None))), x => v.push(x.clone()) } }
                let mut u: Vec<Val> = vec![];
                for x in v { if !u.iter().any(|y| y.is(&x)) { u.push(x) } }
                if u.len() == 1 { u.remove(0) } else { Val::other(Other::Union(u)) }
            }
            (BinOp::Add, Val::Other(x), Val::Other(y)) => match (&x.o, &y.o) {
                (Other::Deque(p, max), Other::Deque(q, _)) => {
                    if inplace { let q: Vec<Val> = q.borrow().iter().cloned().collect(); for v in q { crate::types::deque_push(x, v, false) } return Ok(Some(a.clone())) }
                    let mut v: std::collections::VecDeque<Val> = p.borrow().iter().chain(q.borrow().iter()).cloned().collect();
                    if let Some(m) = max { while v.len() > *m { v.pop_front(); } }
                    Val::other(Other::Deque(v.into(), *max))
                }
                _ => return Ok(None),
            },
            (BinOp::Add, Val::Other(x), _) if inplace && matches!(x.o, Other::Deque(..)) => { for v in self.collect(b)? { crate::types::deque_push(x, v, false) } a.clone() }
            _ => return Ok(None),
        }))
    }
    fn view_set(&self, a: &Val, b: &Val) -> bool {
        let view = |v: &Val| matches!(v, Val::Other(o) if matches!(o.o, Other::View(Bt::Keys | Bt::Items, _)));
        (view(a) && matches!(b.base(), Val::Set(_) | Val::Other(_) | Val::List(_) | Val::Tuple(_) | Val::Dict(_) | Val::Str(_) | Val::Iter(_) | Val::Gen(_))) || (view(b) && matches!(a.base(), Val::Set(_) | Val::Other(_)))
    }
    fn typeish(&self, v: &Val) -> bool { match v { Val::Class(_) | Val::None => true, Val::Other(o) => matches!(o.o, Other::Union(_) | Other::Alias { .. } | Other::TypeVar(_)), _ => false } }
    /// Append items to a list.
    pub fn grow(&mut self, l: &Rc<ListObj>, xs: Vec<Val>) -> R<()> {
        self.room(xs.len() * 16)?;
        if let Some(x) = xs.iter().find(|x| x.nests()) { l.note(x) }
        l.v.borrow_mut().extend(xs);
        Ok(())
    }
    fn repeat(&mut self, a: &Val, n: i64, inplace: bool) -> R<Option<Val>> {
        let n = crate::val::us(n.max(0));
        let len = match a { Val::Str(t) => t.s.len(), Val::List(l) => l.v.borrow().len() * 16, Val::Tuple(t) => t.len() * 16, Val::Bytes(b) => b.len(), Val::Other(o) => match &o.o { Other::ByteArray(b) => b.borrow().len(), Other::Deque(d, _) => d.borrow().len() * 16, _ => return Ok(None) }, _ => return Ok(None) };
        let Some(total) = len.checked_mul(n) else { return self.err(s::MemoryError, "") };
        self.room(total)?;
        Ok(Some(match a {
            Val::Str(t) => Val::string(t.s.repeat(n)),
            Val::List(l) => {
                let src = l.v.borrow().clone();
                // (an empty list keeps some room: `sort` sees by it that the list was in use)
                let mut v = Vec::with_capacity((src.len() * n).max(if inplace { l.v.borrow().capacity().min(1) } else { 0 }));
                for _ in 0..if src.is_empty() { 0 } else { n } { v.extend(src.iter().cloned()) }
                if inplace { *l.v.borrow_mut() = v; return Ok(Some(a.clone())) }
                Val::list(v)
            }
            Val::Tuple(t) => { let mut v = Vec::with_capacity(t.len() * n); for _ in 0..if t.is_empty() { 0 } else { n } { v.extend(t.iter().cloned()) } Val::tuple(v) }
            Val::Bytes(b) => Val::bytes(b.repeat(n)),
            Val::Other(o) => match &o.o {
                Other::ByteArray(b) => { let v = b.borrow().repeat(n); if inplace { *b.borrow_mut() = v; return Ok(Some(a.clone())) } Val::other(Other::ByteArray(v.into())) }
                Other::Deque(d, m) => {
                    let src: Vec<Val> = d.borrow().iter().cloned().collect();
                    let r = if inplace { let old = std::mem::take(&mut *d.borrow_mut()); drop(old); o.clone() } else { OtherObj::new(Other::Deque(Default::default(), *m)) };
                    for _ in 0..if src.is_empty() { 0 } else { n } { for x in &src { crate::types::deque_push(&r, x.clone(), false) } }
                    Val::Other(r)
                }
                _ => return Ok(None),
            },
            _ => return Ok(None),
        }))
    }

    pub fn big_val(&mut self, b: BigInt) -> Val { Val::big(b) }
    fn num_op(&mut self, op: BinOp, x: Num, y: Num) -> R<Option<Val>> {
        if let (Num::F(_), _) | (_, Num::F(_)) = (&x, &y) {
            if matches!(op, BinOp::And | BinOp::Or | BinOp::Xor | BinOp::Shl | BinOp::Shr | BinOp::MatMul) { return Ok(None) }
            let f = |n: &Num| match n { Num::F(f) => Some(*f), Num::I(i) => Some(*i as f64), Num::B(b) => b.to_f64() };
            let (Some(x), Some(y)) = (f(&x), f(&y)) else { return self.err(s::OverflowError, "int too large to convert to float") };
            return self.float_op(op, x, y).map(Some);
        }
        if let (Num::I(x), Num::I(y)) = (&x, &y) {
            let (x, y) = (*x, *y);
            let r = match op {
                BinOp::Add => x.checked_add(y), BinOp::Sub => x.checked_sub(y), BinOp::Mul => x.checked_mul(y), BinOp::And => Some(x & y), BinOp::Or => Some(x | y), BinOp::Xor => Some(x ^ y),
                BinOp::FloorDiv | BinOp::Mod if y == 0 => { return self.err(s::ZeroDivisionError, if op == BinOp::Mod { "integer modulo by zero" } else { "integer division or modulo by zero" }) }
                BinOp::FloorDiv => x.checked_div_euclid(y).map(|q| if y < 0 && x.rem_euclid(y) != 0 { q - 1 } else { q }),
                BinOp::Mod => Some(if y == -1 { 0 } else { let r = x % y; if r != 0 && (r < 0) != (y < 0) { r + y } else { r } }),
                BinOp::Div => { if y == 0 { return self.err(s::ZeroDivisionError, "division by zero") } if x.unsigned_abs() < 1 << 53 && y.unsigned_abs() < 1 << 53 { return Ok(Some(Val::float(x as f64 / y as f64))) } None }
                BinOp::Pow if y >= 0 => match u32::try_from(y) { Ok(e) => x.checked_pow(e), Err(_) => match x { 0 | 1 => Some(x), -1 => Some(if y % 2 == 0 { 1 } else { -1 }), _ => None } },
                BinOp::Shr if y >= 0 => Some(x >> y.min(63)),
                BinOp::Shl if (0..63).contains(&y) => { let r = x << y; if r >> y == x { Some(r) } else { None } }
                BinOp::MatMul => return Ok(None),
                _ => None,
            };
            if let Some(r) = r { return Ok(Some(Val::Int(r))) }
        }
        let (a, b) = (to_big(&x), to_big(&y));
        let bits = a.bit_length().max(b.bit_length());
        self.tick(bits / 256 + 1)?;
        Ok(Some(match op {
            BinOp::Add => Val::big(a.add(&b)), BinOp::Sub => Val::big(a.sub(&b)),
            BinOp::Mul => { let (p, q) = (a.bit_length() / 64 + 1, b.bit_length() / 64 + 1); self.room(crate::val::us(p + q).saturating_mul(8))?; self.tick(mul_cost(p, q))?; Val::big(a.mul(&b)) }
            BinOp::FloorDiv | BinOp::Mod => {
                let (p, q) = (a.bit_length() / 64 + 1, b.bit_length() / 64 + 1);
                self.tick(p.saturating_sub(q).saturating_add(1).saturating_mul(q) / 16)?;
                match a.divmod_floor(&b) { Some((q, r)) => Val::big(if op == BinOp::Mod { r } else { q }), None => return self.err(s::ZeroDivisionError, if op == BinOp::Mod { "integer modulo by zero" } else { "integer division or modulo by zero" }) }
            }
            BinOp::Div => { if b.is_zero() { return self.err(s::ZeroDivisionError, "division by zero") } match a.true_div(&b) { Some(f) => Val::float(f), None => return self.err(s::OverflowError, "integer division result too large for a float") } }
            BinOp::And => Val::big(a.and(&b)), BinOp::Or => Val::big(a.or(&b)), BinOp::Xor => Val::big(a.xor(&b)),
            BinOp::Shl | BinOp::Shr => {
                if b.is_negative() { return self.value_err("negative shift count") }
                let Some(n) = b.to_i64() else { if a.is_zero() || op == BinOp::Shr { return Ok(Some(Val::Int(if a.is_negative() { -1 } else { 0 }))) } return self.err(s::OverflowError, "too many digits in integer") };
                if op == BinOp::Shr { return Ok(Some(Val::big(a.shr(n as u64)))) }
                self.room(crate::val::us(n / 8).saturating_add(a.size_bytes()))?;
                match a.checked_shl(n as u64) { Some(v) => Val::big(v), None => return self.err(s::MemoryError, "") }
            }
            BinOp::Pow => {
                if b.is_negative() {
                    let (Some(x), Some(y)) = (a.to_f64(), b.to_f64()) else { return self.err(s::OverflowError, "int too large to convert to float") };
                    return self.float_op(op, x, y).map(Some);
                }
                let e = b.to_i64().and_then(|e| u32::try_from(e).ok());
                let bits = e.map(|e| a.bit_length().saturating_mul(e as u64));
                let (Some(e), Some(bits)) = (e, bits) else { return self.err(s::MemoryError, "") };
                self.room(crate::val::us(bits / 8))?;
                let limbs = bits / 64 + 1;
                self.tick(limbs.saturating_mul(limbs.min(400)) / 16)?;
                match a.checked_pow(e) { Some(v) => Val::big(v), None => return self.err(s::MemoryError, "") }
            }
            BinOp::MatMul => return Ok(None),
        }))
    }
    pub fn float_op(&mut self, op: BinOp, x: f64, y: f64) -> R<Val> {
        Ok(Val::Float(match op {
            BinOp::Add => Real::new(x + y), BinOp::Sub => Real::new(x - y), BinOp::Mul => Real::new(x * y),
            BinOp::Div => { if y == 0.0 { return self.err(s::ZeroDivisionError, "float division by zero") } Real::new(x / y) }
            BinOp::FloorDiv | BinOp::Mod => {
                if y == 0.0 { return self.err(s::ZeroDivisionError, if op == BinOp::Mod { "float modulo by zero" } else { "float floor division by zero" }) }
                let (q, r) = float_divmod(x, y);
                if op == BinOp::Mod { Real::new(r) } else { Real::new(q) }
            }
            BinOp::Pow => {
                if x == 0.0 && y < 0.0 { return self.err(s::ZeroDivisionError, "0.0 cannot be raised to a negative power") }
                if x < 0.0 && x.is_finite() && y.is_finite() && y.fract() != 0.0 { let r = crate::cplx::pow((x, 0.0), (y, 0.0)).unwrap_or((0.0, 0.0)); return Ok(crate::cplx::new(r.0, r.1)) }
                let r = if x == 1.0 || y == 0.0 { 1.0 } else { x.powf(y) };
                if r.is_infinite() && x.is_finite() && y.is_finite() { let e = self.exc(s::OverflowError, vec![Val::Int(34), Val::str("Numerical result out of range")]); return Err(Box::new(Er::Exc(e))) }
                Real::new(r)
            }
            _ => return self.type_err("unsupported operand type(s)"),
        }))
    }
    pub fn unary(&mut self, op: UnOp, v: &Val) -> R<Val> {
        let (n, text) = match op { UnOp::Neg => (s::__neg__, "-"), UnOp::Pos => (s::__pos__, "+"), _ => (s::__invert__, "~") };
        if let Val::Inst(_) | Val::Class(_) = v { if let Some(r) = self.call_dunder(v, n, &[])? { return Ok(r) } }
        if let Val::Other(o) = v { if matches!(o.o, Other::Nd(_)) { return crate::nd::unary(self, op, v) } }
        if let Some(r) = crate::cplx::is(v).and_then(|c| crate::cplx::unary(op, c)) { return Ok(r) }
        match (op, v.num()) {
            (UnOp::Neg, Some(Num::I(n))) => return Ok(Val::i128(-(n as i128))),
            (UnOp::Neg, Some(Num::F(f))) => return Ok(Val::float(-f)),
            (UnOp::Neg, Some(Num::B(b))) => return Ok(Val::big(b.neg())),
            (UnOp::Pos, Some(Num::I(n))) => return Ok(Val::Int(n)),
            (UnOp::Pos, Some(Num::F(f))) => return Ok(Val::float(f)),
            (UnOp::Pos, Some(Num::B(b))) => return Ok(Val::big(b.clone())),
            (UnOp::Inv, Some(Num::I(n))) => return Ok(Val::Int(!n)),
            (UnOp::Inv, Some(Num::B(b))) => return Ok(Val::big(b.not())),
            _ => {}
        }
        let t = self.type_name(v);
        self.type_err(format!("bad operand type for unary {text}: '{t}'"))
    }

    // ------------------------------------------------------------------------------------- text

    pub fn str(&mut self, v: &Val) -> R<Rc<PStr>> {
        match v {
            Val::Str(t) => Ok(t.clone()),
            Val::Int(n) => { let mut b = String::with_capacity(20); push_int(&mut b, *n); Ok(Rc::new(PStr::new(b))) }
            Val::Inst(i) => {
                if let Some(r) = self.call_dunder(v, s::__str__, &[])? {
                    return match r.as_str() { Some(t) => Ok(t.clone()), None => { let t = self.type_name(&r); self.type_err(format!("__str__ returned non-string (type {t})")) } };
                }
                if let Load::Exc(_) = &i.load { return Ok(Rc::new(PStr::new(self.exc_text(v)?))) }
                if self.dunder(v, s::__repr__).is_none() { if let Load::Val(x) = &i.load { if !matches!(x, Val::List(_) | Val::Dict(_) | Val::Set(_) | Val::Tuple(_)) { let x = x.clone(); return self.str(&x) } } }
                Ok(Rc::new(PStr::new(self.repr(v)?)))
            }
            Val::Other(o) if matches!(o.o, Other::Nd(_)) => Ok(Rc::new(PStr::new(crate::nd::text(self, v, true)?))),
            Val::Other(o) if matches!(o.o, Other::Proxy(_)) => { let Other::Proxy(d) = &o.o else { return Ok(Rc::new(PStr::new(String::new()))) }; let d = d.clone(); self.nested(|vm| vm.str(&d)) }
            Val::Other(o) if matches!(o.o, Other::Dtype(_)) => Ok(Rc::new(PStr::new(crate::nd::text(self, v, true)?))),
            _ => Ok(Rc::new(PStr::new(self.repr(v)?))),
        }
    }
    /// `str()` of an exception.
    pub fn exc_text(&mut self, v: &Val) -> R<String> { self.nested(|vm| vm.exc_text_here(v)) }
    fn exc_text_here(&mut self, v: &Val) -> R<String> {
        let Val::Inst(i) = v else { return Ok(String::new()) };
        let Load::Exc(d) = &i.load else { return Ok(String::new()) };
        let args = d.borrow().args.clone();
        let c = i.cls();
        let is = |t: Sym| c.sym == t || c.mro.iter().any(|m| m.sym == t);
        if is(s::KeyError) && args.len() == 1 { return self.repr(&args[0]) }
        if is(s::UnicodeError) && (args.len() == 5 || args.len() == 4) {
            let n = args.len();
            if let (Val::Int(a), Val::Int(b)) = (&args[n - 3], &args[n - 2]) {
                let (a, b) = (*a, *b);
                let why = self.str(&args[n - 1])?.s.clone();
                let bad = if b != a.saturating_add(1) || a < 0 { None } else {
                    match &args[n - 4] {
                        Val::Str(t) => t.s.chars().nth(a as usize).map(|c| { let c = c as u32; if c < 256 { format!("character '\\x{c:02x}'") } else if c < 65536 { format!("character '\\u{c:04x}'") } else { format!("character '\\U{c:08x}'") } }),
                        v => self.bytes_of(v).and_then(|x| x.get(a as usize).map(|c| format!("byte 0x{c:02x}"))),
                    }
                };
                let at = match bad { Some(x) => format!("{x} in position {a}"), None => format!("{} in position {a}-{}", if is(s::UnicodeDecodeError) { "bytes" } else { "characters" }, b.saturating_sub(1)) };
                if n == 4 { return Ok(format!("can't translate {at}: {why}")) }
                let enc = self.str(&args[0])?.s.clone();
                return Ok(format!("'{enc}' codec can't {} {at}: {why}", if is(s::UnicodeDecodeError) { "decode" } else { "encode" }));
            }
        }
        if is(s::OSError) && args.len() >= 2 {
            let (no, t) = (self.str(&args[0])?, self.str(&args[1])?);
            if args.len() > 5 { return self.repr(&Val::tuple(args)) }
            let mut text = format!("[Errno {}] {}", no.s, t.s);
            for (name, sep) in [(s::filename, ": "), (s::filename2, " -> ")] {
                let Some(f) = self.own_attr(i, name).filter(|f| !f.is_none()) else { break };
                text.push_str(sep);
                text.push_str(&self.repr(&f)?);
            }
            return Ok(text);
        }
        if is(s::SyntaxError) && args.len() == 2 {
            let m = self.str(&args[0])?.s.clone();
            if let Val::Tuple(t) = &args[1] { if t.len() >= 2 { let (f, l) = (self.str(&t[0])?, self.str(&t[1])?); return Ok(format!("{m} ({}, line {})", f.s, l.s)) } }
        }
        if is(s::BaseExceptionGroup) && args.len() == 2 { let (m, n) = (self.str(&args[0])?, self.len(&args[1])?); return Ok(format!("{} ({n} sub-exception{})", m.s, if n == 1 { "" } else { "s" })) }
        match args.len() { 0 => Ok(String::new()), 1 => Ok(self.str(&args[0])?.s.clone()), _ => self.repr(&Val::tuple(args)) }
    }

    /// Refuse the decimal text of a number over the digit limit, and pay for it otherwise.
    fn may_print(&mut self, b: &BigInt) -> R<()> {
        let (n, max) = (b.bit_length() / 64, self.st.max_digits);
        if max != 0 && b.bit_length() as f64 * 0.30103 > max as f64 + 2.0 { return self.digits_err() }
        self.tick((n * n / 16) as u64)
    }
    fn digits_err<T>(&mut self) -> R<T> { let t = format!("Exceeds the limit ({} digits) for integer string conversion; use sys.set_int_max_str_digits() to increase the limit", self.st.max_digits); self.value_err(t) }

    pub fn repr(&mut self, v: &Val) -> R<String> { if v.nests() { self.nested(|vm| vm.repr_here(v)) } else { self.repr_here(v) } }
    fn repr_here(&mut self, v: &Val) -> R<String> {
        Ok(match v {
            Val::None => "None".into(), Val::Unbound => "<unbound>".into(), Val::NotImpl => "NotImplemented".into(), Val::Ellipsis => "Ellipsis".into(), Val::Bool(b) => if b.get() { "True" } else { "False" }.into(),
            Val::Int(n) => n.to_string(), Val::Float(f) => numfmt::float_repr(f.get()), Val::Str(t) => { self.tick(t.s.len() as u64 / 32)?; repr_str(&t.s) }, Val::Bytes(b) => { self.tick(b.len() as u64 / 32)?; repr_bytes(b) }
            Val::Big(b) => { self.may_print(b)?; let max = self.st.max_digits; let t = b.to_string_radix(10); if max != 0 && t.len() - usize::from(t.starts_with('-')) > max { return self.digits_err() } t }
            Val::List(_) | Val::Tuple(_) | Val::Dict(_) | Val::Set(_) => return self.repr_container(v),
            Val::Range(r) => if r.step == 1 { format!("range({}, {})", r.start, r.stop) } else { format!("range({}, {}, {})", r.start, r.stop, r.step) },
            Val::Slice(x) => { let x = x.clone(); format!("slice({}, {}, {})", self.repr(&x.a)?, self.repr(&x.b)?, self.repr(&x.c)?) }
            Val::Func(f) => format!("<function {} at {:#x}>", self.func_qualname(f), self.id_of(v)),
            Val::NFunc(i) => { let (_, n, _) = crate::builtins::FUNCS[*i as usize]; format!("<built-in function {n}>") }
            Val::NMethod(m) => format!("<method '{}' of '{}' objects>", self.nm(m.name()), crate::obj::bt_name(m.of())),
            Val::Bound(b) => {
                let b = b.clone();
                match &b.f {
                    Val::NMethod(m) => { let id = self.id_of(&b.me); format!("<built-in method {} of {} object at {id:#x}>", self.nm(m.name()), self.type_name(&b.me)) }
                    Val::Func(f) => { let q = self.func_qualname(f); let me = self.repr(&b.me)?; format!("<bound method {q} of {me}>") }
                    f => { let q = self.repr(f)?; let me = self.repr(&b.me)?; format!("<bound method {q} of {me}>") }
                }
            }
            Val::Class(c) => {
                if let Some(r) = self.call_dunder(v, s::__repr__, &[])? { if let Some(t) = r.as_str() { return Ok(t.s.clone()) } }
                format!("<class '{}'>", self.full_name(c))
            }
            Val::Module(m) => { let md = &self.st.mods[*m as usize]; if md.native { format!("<module '{}' (built-in)>", md.name) } else { format!("<module '{}' from '{}.py'>", md.name, md.name) } }
            Val::Iter(i) => {
                let n = i.name;
                let shown = match i.k.try_borrow().as_deref() { Ok(It::Count(a, b)) => Some((a.clone(), (!matches!(b, Val::Int(1))).then(|| b.clone()))), Ok(It::Repeat(a, k)) => Some((a.clone(), (*k >= 0).then_some(Val::Int(*k)))), _ => None };
                match shown {
                    Some((a, b)) => { let mut t = format!("{n}({}", self.repr(&a)?); if let Some(b) = b { t.push_str(", "); t.push_str(&self.repr(&b)?) } t.push(')'); t }
                    None => format!("<{n} object at {:#x}>", self.id_of(v)),
                }
            }
            Val::Gen(g) => format!("<{} object {} at {:#x}>", gen_word(g.kind).replace(' ', "_"), g.code.code().qualname, self.id_of(v)),
            Val::Cell(_) => format!("<cell at {:#x}>", self.id_of(v)),
            Val::Inst(i) => {
                if let Some(r) = self.call_dunder(v, s::__repr__, &[])? {
                    return match r.as_str() { Some(t) => Ok(t.s.clone()), None => { let t = self.type_name(&r); self.type_err(format!("__repr__ returned non-string (type {t})")) } };
                }
                self.default_repr(v, i)?
            }
            Val::Other(o) => return self.repr_other(v, &o.clone()),
        })
    }
    /// `repr` without a user `__repr__`.
    pub fn default_repr(&mut self, v: &Val, i: &Rc<InstObj>) -> R<String> {
        let c = i.cls();
        match &i.load {
            Load::Val(x) => {
                let x = x.clone();
                let r = self.repr(&x)?;
                Ok(match &x { Val::Set(_) => { let n = self.class_name(&c); match r.find('{') { Some(p) if !r.starts_with('{') || true => { let body = &r[p..r.rfind('}').map_or(r.len(), |e| e + 1)]; format!("{n}({body})") } _ => format!("{n}()") } } Val::Other(_) | Val::Dict(_) if x_is_named(&x) => r.replacen(&self.type_name(&x), &self.class_name(&c), 1), _ => r })
            }
            Load::Exc(d) => {
                let args = d.borrow().args.clone();
                let n = self.class_name(&c);
                if args.len() == 1 { let a = self.repr(&args[0])?; return Ok(format!("{n}({a})")) }
                if args.is_empty() { return Ok(format!("{n}()")) }
                let t = self.repr(&Val::tuple(args))?;
                Ok(format!("{n}{t}"))
            }
            Load::None => { let n = self.full_name(&c); let id = self.id_of(v); Ok(format!("<{n} object at {id:#x}>")) }
        }
    }
    /// `module.QualName` (builtins without the module).
    pub fn full_name(&mut self, c: &Rc<ClassObj>) -> String {
        if c.builtin { return c.name.borrow().s.clone() }
        let get = |n: Sym| c.dict.borrow().get(&n).and_then(|v| v.as_str().map(|t| t.s.clone()));
        let q = match get(s::__qualname__) { Some(q) if q.rsplit('.').next() == Some(&*c.name.borrow().s) => q, _ => c.name.borrow().s.clone() };
        match get(s::__module__) { Some(m) if m != "builtins" => format!("{m}.{q}"), _ => q }
    }
    fn repr_container(&mut self, v: &Val) -> R<String> {
        let p = match v { Val::List(x) => Rc::as_ptr(x) as usize, Val::Dict(x) => Rc::as_ptr(x) as usize, Val::Tuple(x) => Rc::as_ptr(x) as usize, Val::Set(x) => Rc::as_ptr(x) as usize, _ => 0 };
        if self.st.busy.contains(&p) { return Ok(match v { Val::List(_) => "[...]", Val::Dict(_) => "{...}", Val::Tuple(_) => "(...)", _ => "set(...)" }.into()) }
        self.st.busy.push(p);
        let r = self.nested(|vm| vm.repr_items(v));
        self.st.busy.retain(|x| *x != p);
        r
    }
    fn repr_items(&mut self, v: &Val) -> R<String> {
        let mut b = String::new();
        let mut seen = 0;
        macro_rules! item { ($x:expr) => {{ let t = self.repr($x)?; self.tick(1 + t.len() as u64 / 32)?; b.push_str(&t); if b.len() > seen + 65536 { seen = b.len(); self.room(b.len())? } }}; }
        match v {
            Val::List(l) => {
                b.push('[');
                let mut i = 0;
                loop { let Some(x) = l.v.borrow().get(i).cloned() else { break }; if i > 0 { b.push_str(", ") } item!(&x); i += 1 }
                b.push(']');
            }
            Val::Tuple(t) => { b.push('('); for (i, x) in t.iter().enumerate() { if i > 0 { b.push_str(", ") } item!(x) } if t.len() == 1 { b.push(',') } b.push(')') }
            Val::Dict(d) => {
                if d.isdefault { let f = d.factory.borrow().clone().unwrap_or(Val::None); b.push_str("defaultdict("); item!(&f); b.push_str(", ") }
                b.push('{');
                let es: Vec<Entry> = d.d.borrow().iter().cloned().collect();
                for (i, e) in es.iter().enumerate() { if i > 0 { b.push_str(", ") } item!(&e.k); b.push_str(": "); item!(&e.v) }
                b.push('}');
                if d.isdefault { b.push(')') }
            }
            Val::Set(x) => {
                let ks: Vec<Val> = x.t.borrow().iter().map(|e| e.1.clone()).collect();
                if ks.is_empty() { return Ok(if x.frozen { "frozenset()" } else { "set()" }.into()) }
                if x.frozen { b.push_str("frozenset(") }
                b.push('{');
                for (i, k) in ks.iter().enumerate() { if i > 0 { b.push_str(", ") } item!(k) }
                b.push('}');
                if x.frozen { b.push(')') }
            }
            _ => {}
        }
        Ok(b)
    }
    /// A type in an annotation or alias: its bare name.
    pub fn type_text(&mut self, v: &Val) -> R<String> { if v.nests() { self.nested(|vm| vm.type_text_here(v)) } else { self.type_text_here(v) } }
    fn type_text_here(&mut self, v: &Val) -> R<String> {
        Ok(match v { Val::Class(c) if c.native == Bt::None => "None".into(), Val::Class(c) => self.full_name(c), Val::Ellipsis => "...".into(), Val::List(l) => { let xs = l.v.borrow().clone(); let mut o = vec![]; for x in &xs { o.push(self.type_text(x)?) } format!("[{}]", o.join(", ")) } v => self.repr(v)? })
    }
    fn repr_other(&mut self, v: &Val, o: &Rc<OtherObj>) -> R<String> {
        Ok(match &o.o {
            Other::Deque(d, max) => {
                let p = Rc::as_ptr(o) as usize;
                if self.st.busy.contains(&p) { return Ok("[...]".into()) }
                self.st.busy.push(p);
                let xs: Vec<Val> = d.borrow().iter().cloned().collect();
                let r = self.repr(&Val::list(xs));
                self.st.busy.pop();
                let r = r?;
                match max { Some(m) => format!("deque({r}, maxlen={m})"), None => format!("deque({r})") }
            }
            Other::Complex(a, b) => crate::cplx::repr((*a, *b)),
            Other::ByteArray(b) => { let t = repr_bytes(&b.borrow()); format!("bytearray({})", if t.starts_with("b\"") { t.replace('\'', "\\'") } else { t }) }
            Other::Memory(m) => format!("<{}memory at {:#x}>", if m.released.get() { "released " } else { "" }, self.id_of(v)),
            Other::View(k, d) => {
                let d = d.clone();
                let (n, xs) = match k { Bt::Keys => ("dict_keys", d.d.borrow().iter().map(|e| e.k.clone()).collect::<Vec<_>>()), Bt::Values => ("dict_values", d.d.borrow().iter().map(|e| e.v.clone()).collect()), _ => ("dict_items", d.d.borrow().iter().map(|e| Val::tuple(vec![e.k.clone(), e.v.clone()])).collect()) };
                let r = self.repr(&Val::list(xs))?;
                format!("{n}({r})")
            }
            Other::Regex(r, p) => { let names = [(2, "re.IGNORECASE"), (4, "re.LOCALE"), (8, "re.MULTILINE"), (16, "re.DOTALL"), (64, "re.VERBOSE"), (256, "re.ASCII")]; let f: Vec<&str> = names.iter().filter(|n| r.flags & n.0 != 0).map(|n| n.1).collect(); let t = if r.bytes { repr_bytes(&p.s.chars().map(|c| c as u8).collect::<Vec<_>>()) } else { repr_str(&p.s) }; let t: String = t.chars().take(200).collect(); if f.is_empty() { format!("re.compile({t})") } else { format!("re.compile({t}, {})", f.join("|")) } }
            Other::Match(m) => { let (a, b) = (m.caps[0], m.caps[1]); let x = &m.text.s[a..b]; let t = if matches!(&m.re.o, Other::Regex(r, _) if r.bytes) { repr_bytes(&x.chars().map(|c| c as u8).collect::<Vec<_>>()) } else { repr_str(x) }; let t: String = t.chars().take(50).collect(); format!("<re.Match object; span=({}, {}), match={t}>", m.text.char_at_byte(a), m.text.char_at_byte(b)) }
            Other::Partial { f, args, kw, .. } => {
                let (f, args, kw) = (f.clone(), args.clone(), kw.clone());
                let mut p = vec![self.repr(&f)?];
                for a in &args { p.push(self.repr(a)?) }
                for (k, x) in &kw { let x = self.repr(x)?; p.push(format!("{}={x}", self.nm(*k))) }
                format!("functools.partial({})", p.join(", "))
            }
            Other::Proxy(d) => { let d = d.clone(); format!("mappingproxy({})", self.repr(&d)?) }
            Other::Alias { origin, args } => { let (g, a) = (origin.clone(), args.clone()); let mut p = vec![]; for x in &a { p.push(self.type_text(x)?) } let of = self.type_text(&g)?; if of == "collections.abc.Callable" && a.len() > 0 && !(a.len() == 2 && (matches!(a[0], Val::Ellipsis) || self.is_type_var(&a[0], true) || p[0].starts_with("typing.Concatenate["))) { let r = p.pop().unwrap_or_default(); return Ok(format!("{of}[[{}], {r}]", p.join(", ")).into()) } format!("{of}[{}]", if a.is_empty() { "()".into() } else { p.join(", ") }) }
            Other::Union(a) => { let a = a.clone(); let mut p = vec![]; for x in &a { p.push(self.type_text(x)?) } p.join(" | ") }
            Other::TypeVar(n) => self.nm(*n).to_string(),
            Other::Lru { f, .. } => { let f = f.clone(); let r = self.getattr(&f, s::__qualname__)?; let r = self.str(&r)?; let id = self.id_of(v); format!("<functools._lru_cache_wrapper object {} at {id:#x}>", r.s).replace("object ", "object at ").replace(&format!("at {} at", r.s), "at") }
            Other::Super { cls, me, .. } => { let (c, me) = (cls.clone(), me.clone()); format!("<super: <class '{}'>, <{} object>>", self.class_name(&c), self.type_name(&me)) }
            Other::Hash { alg, .. } => { let a = alg.split(':').next().unwrap_or(alg).to_string(); let id = self.id_of(v); format!("<{a} _hashlib.HASH object @ {id:#x}>") }
            Other::File(f) => { let f = f.borrow(); if f.binary { format!("<_io.BufferedReader name={}>", repr_str(&f.path)) } else { format!("<_io.TextIOWrapper name={} mode={} encoding={}>", repr_str(&f.path), repr_str(&f.mode), repr_str(f.encoding.as_ref().map_or("UTF-8", |e| e.0.as_str()))) } }
            Other::Stream(k) => format!("<_io.TextIOWrapper name={} mode={} encoding='utf-8'>", ["'<stdin>'", "'<stdout>'", "'<stderr>'"][(*k as usize).min(2)], if *k == 0 { "'r'" } else { "'w'" }),
            Other::ItemGetter(a) => { let a = a.clone(); let mut p = vec![]; for x in &a { p.push(self.repr(x)?) } format!("operator.itemgetter({})", p.join(", ")) }
            Other::AttrGetter(a) => format!("operator.attrgetter({})", a.iter().map(|x| repr_str(x)).collect::<Vec<_>>().join(", ")),
            Other::Nd(_) | Other::Dtype(_) => return crate::nd::text(self, v, false),
            _ => { let c = self.class_of(v); let n = self.full_name(&c); let id = self.id_of(v); format!("<{n} object at {id:#x}>") }
        })
    }

    pub fn ascii(&mut self, v: &Val) -> R<String> {
        let t = self.repr(v)?;
        if t.is_ascii() { return Ok(t) }
        let mut b = String::new();
        for c in t.chars() { let n = c as u32; if n < 128 { b.push(c) } else if n < 256 { b.push_str(&format!("\\x{n:02x}")) } else if n < 65536 { b.push_str(&format!("\\u{n:04x}")) } else { b.push_str(&format!("\\U{n:08x}")) } }
        Ok(b)
    }
    pub fn format_conv(&mut self, v: &Val, spec: &Val, conv: u8) -> R<Val> {
        let v = match conv { b'r' => Val::string(self.repr(v)?), b's' => Val::Str(self.str(v)?), b'a' => Val::string(self.ascii(v)?), _ => v.clone() };
        let Val::Str(p) = spec else { return self.type_err("format() argument 2 must be str") };
        let p = p.clone();
        self.format(&v, &p.s)
    }
    /// `format(v, spec)`.
    pub fn format(&mut self, v: &Val, spec: &str) -> R<Val> {
        if let Val::Inst(_) | Val::Class(_) = v { if let Some(r) = self.call_dunder(v, s::__format__, &[Val::str(spec)])? { return if r.as_str().is_some() { Ok(r) } else { let t = self.type_name(&r); self.type_err(format!("__format__ must return a str, not {t}")) } } }
        if spec.is_empty() { return self.str(v).map(Val::Str) }
        if let Val::Other(o) = v { if matches!(o.o, Other::Nd(_)) { return crate::nd::format(self, v, spec) } }
        let own = v;
        let v = if matches!(v, Val::Inst(i) if matches!(i.load, Load::Val(Val::Str(_)))) && self.dunder(v, s::__str__).is_some() { Val::Str(self.str(v)?) } else { v.base().clone() };
        if let Some(c) = crate::cplx::is(&v) { return crate::cplx::format(self, c, spec) }
        if !matches!(v, Val::Int(_) | Val::Bool(_) | Val::Float(_) | Val::Big(_) | Val::Str(_)) { let t = self.type_name(own); return self.type_err(format!("unsupported format string passed to {t}.__format__")) }
        let sp = match numfmt::parse_spec_with(spec, &|| self.type_name(own)) { Ok(p) => p, Err(m) => return self.err(crate::obj::class_sym(numfmt::error_kind(&m)).unwrap_or(s::ValueError), m) };
        self.room(sp.width.saturating_add(sp.precision.unwrap_or(0)))?;
        let float_ty = matches!(sp.ty, Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%'));
        let r = match &v {
            Val::Str(t) => numfmt::format_str(&t.s, &sp),
            Val::Float(f) => numfmt::format_float(f.get(), &sp),
            Val::Int(_) | Val::Bool(_) | Val::Big(_) if float_ty => match self.to_f64(&v)? { f => numfmt::format_float(f, &sp) },
            Val::Int(n) => numfmt::format_i64(*n, &sp),
            Val::Bool(b) => numfmt::format_i64(b.get() as i64, &sp),
            Val::Big(b) => {
                if matches!(sp.ty, None | Some('d' | 'n')) { self.may_print(b)? } else { self.room(b.bit_length() as usize / 3)? }
                numfmt::format_int(b, &sp)
            }
            _ => Err("bad format".into()),
        };
        match r {
            Ok(t) => Ok(Val::string(t)),
            Err(mut m) => {
                // the message names the type of the value: `bool`, or a subclass
                if m.starts_with("Unknown format code") { if let Some(i) = m.rfind(" type '") { m.truncate(i + 7); m += &self.type_name(own); m.push('\'') } }
                self.err(crate::obj::class_sym(numfmt::error_kind(&m)).unwrap_or(s::ValueError), m)
            }
        }
    }
    /// `fmt % args`; for `bytes` the text and the result hold one byte in each char.
    pub fn percent(&mut self, fmt: &str, args: &Val, bytes: bool) -> R<String> {
        let tuple: Option<Rc<TupObj>> = if let Val::Tuple(t) = args.base() { Some(t.clone()) } else { None };
        // CPython counts all with `x[key]` as a mapping, but not a tuple or a text
        let mapping = match args.base() {
            Val::Dict(_) | Val::List(_) | Val::Range(_) => true,
            Val::Tuple(_) | Val::Str(_) => false,
            Val::Bytes(_) => !bytes,
            Val::Other(o) if matches!(o.o, Other::ByteArray(_)) => !bytes,
            Val::Other(o) if matches!(o.o, Other::Memory(_) | Other::Proxy(_) | Other::Match(_) | Other::Alias { .. } | Other::Union(_)) => true,
            _ => matches!(args, Val::Inst(_)) && self.has_method(args, s::__getitem__),
        };
        let (mut at, one) = (0, tuple.is_none());
        let mut used_map = false;
        let mut out = String::with_capacity(fmt.len() + 16);
        let c: Vec<char> = fmt.chars().collect();
        let mut i = 0;
        macro_rules! arg { () => {{ let v = match &tuple { Some(t) => t.get(at).cloned(), None => if at == 0 { Some(args.clone()) } else { None } }; at += 1; match v { Some(v) => v, None => return self.type_err("not enough arguments for format string") } }}; }
        while i < c.len() {
            if c[i] != '%' { out.push(c[i]); i += 1; continue }
            i += 1;
            if c.get(i) == Some(&'%') { out.push('%'); i += 1; continue }
            let mut key = None;
            if c.get(i) == Some(&'(') {
                let mut d = 1;
                let mut k = String::new();
                i += 1;
                while i < c.len() { if c[i] == '(' { d += 1 } if c[i] == ')' { d -= 1; if d == 0 { break } } k.push(c[i]); i += 1 }
                if i >= c.len() { return self.value_err("incomplete format key") }
                i += 1;
                if !mapping { return self.type_err("format requires a mapping") }
                used_map = true;
                let k = if bytes { Val::bytes(k.chars().map(|c| c as u8).collect()) } else { Val::string(k) };
                key = Some(self.getitem(args, &k)?);
                // (the item is the only argument now)
                if one { at = 1 }
            }
            let mut flags = String::new();
            while i < c.len() && matches!(c[i], '-' | '+' | ' ' | '#' | '0') { flags.push(c[i]); i += 1 }
            let mut width = None;
            if c.get(i) == Some(&'*') { let v = arg!(); let Some(n) = v.small() else { return self.type_err("* wants int") }; if n < 0 { flags.push('-') } width = Some(n.unsigned_abs() as usize); i += 1 }
            else { while i < c.len() && c[i].is_ascii_digit() { width = Some(width.unwrap_or(0usize).saturating_mul(10).saturating_add(c[i] as usize - 48)); i += 1 } }
            let mut prec = None;
            if c.get(i) == Some(&'.') {
                i += 1;
                if c.get(i) == Some(&'*') { let v = arg!(); let Some(n) = v.small() else { return self.type_err("* wants int") }; prec = Some(n.max(0) as usize); i += 1 }
                else { prec = Some(0); while i < c.len() && c[i].is_ascii_digit() { prec = Some(prec.unwrap_or(0usize).saturating_mul(10).saturating_add(c[i] as usize - 48)); i += 1 } }
            }
            while i < c.len() && matches!(c[i], 'l' | 'h' | 'L') { i += 1 }
            let Some(&k) = c.get(i) else { return self.value_err("incomplete format") };
            i += 1;
            let v = match key { Some(v) => v, None => arg!() };
            if !matches!(k, 'd' | 'i' | 'u' | 'o' | 'x' | 'X' | 'e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'c' | 'r' | 's' | 'a') && !(bytes && k == 'b') { return self.value_err(format!("unsupported format character '{k}' ({:#x}) at index {}", k as u32, i - 1)) }
            self.room(width.unwrap_or(0).saturating_add(prec.unwrap_or(0)))?;
            let r = match k {
                's' | 'b' if bytes => {
                    let data = match self.bytes_of(&v) { Some(x) => Some(x), None => self.call_dunder(&v, s::__bytes__, &[])?.and_then(|r| self.bytes_of(&r)) };
                    let Some(data) = data else { let t = self.type_name(&v); return self.type_err(format!("%b requires a bytes-like object, or an object that implements __bytes__, not '{t}'")) };
                    let t: String = data.iter().map(|b| *b as char).collect();
                    numfmt::format_percent_one(&flags, width, prec, 's', numfmt::PctArg::Str(&t))
                }
                'r' if bytes => { let t = self.ascii(&v)?; numfmt::format_percent_one(&flags, width, prec, 's', numfmt::PctArg::Str(&t)) }
                'c' if bytes => {
                    let byte = match self.bytes_of(&v) {
                        Some(b) if b.len() == 1 => b[0],
                        Some(_) => return self.type_err("%c requires an integer in range(256) or a single byte"),
                        None => match self.int_value(&v) {
                            Ok(n) => match n.to_i64().and_then(|n| u8::try_from(n).ok()) { Some(b) => b, None => return self.err(s::OverflowError, "%c arg not in range(256)") },
                            Err(e) if self.is_exc(&e, s::TypeError) => return self.type_err("%c requires an integer in range(256) or a single byte"),
                            Err(e) => return Err(e),
                        },
                    };
                    numfmt::format_percent_one(&flags, width, prec, 'c', numfmt::PctArg::Str(&(byte as char).to_string()))
                }
                's' | 'r' | 'a' => { let t = match k { 's' => self.str(&v)?.s.clone(), 'r' => self.repr(&v)?, _ => self.ascii(&v)? }; numfmt::format_percent_one(&flags, width, prec, k, numfmt::PctArg::Str(&t)) }
                'c' => match v.base() {
                    Val::Str(t) if t.len() == 1 => numfmt::format_percent_one(&flags, width, prec, k, numfmt::PctArg::Str(&t.s)),
                    Val::Str(_) => return self.type_err("%c requires int or char"),
                    _ => match self.int_value(&v) {
                        Ok(n) => numfmt::format_percent_one(&flags, width, prec, k, numfmt::PctArg::Int(&n)),
                        Err(e) if self.is_exc(&e, s::TypeError) => return self.type_err("%c requires int or char"),
                        Err(e) => return Err(e),
                    },
                },
                'd' | 'i' | 'u' | 'o' | 'x' | 'X' => {
                    let b = match v.num() {
                        Some(Num::F(f)) if matches!(k, 'd' | 'i' | 'u') => match BigInt::from_f64(f) { Some(b) => b, None => return self.err(if f.is_nan() { s::ValueError } else { s::OverflowError }, format!("cannot convert float {} to integer", if f.is_nan() { "NaN" } else { "infinity" })) },
                        Some(Num::F(_)) | None => {
                            if let Some(x) = self.call_dunder(&v, s::__index__, &[])? { to_big(&x.num().unwrap_or(Num::I(0))) }
                            else if let (true, Some(x)) = (matches!(k, 'd' | 'i' | 'u'), self.call_dunder(&v, s::__int__, &[])?) { to_big(&x.num().unwrap_or(Num::I(0))) }
                            else { let t = self.type_name(&v); return self.type_err(format!("%{k} format: {} is required, not {t}", if matches!(k, 'd' | 'i' | 'u') { "a real number" } else { "an integer" })) }
                        }
                        Some(n) => to_big(&n),
                    };
                    if matches!(k, 'd' | 'i' | 'u') { self.may_print(&b)? } else { self.room(b.bit_length() as usize / 3)? }
                    numfmt::format_percent_one(&flags, width, prec, k, numfmt::PctArg::Int(&b))
                }
                _ => { let f = match self.to_f64(&v) { Err(e) if self.is_exc(&e, s::TypeError) => { let t = self.type_name(&v); return self.type_err(format!("must be real number, not {t}")) } r => r? }; numfmt::format_percent_one(&flags, width, prec, k, numfmt::PctArg::Float(f)) }
            };
            match r { Ok(t) => out.push_str(&t), Err(m) => return self.err(crate::obj::class_sym(numfmt::error_kind(&m)).unwrap_or(s::ValueError), m) }
        }
        let left = match &tuple { Some(t) => at < t.len(), None => at == 0 && !mapping };
        if left && !used_map { return self.type_err(if bytes { "not all arguments converted during bytes formatting" } else { "not all arguments converted during string formatting" }) }
        Ok(out)
    }

    // ------------------------------------------------------------------------------ conversions

    pub fn to_f64(&mut self, v: &Val) -> R<f64> {
        match v.num() {
            Some(Num::F(f)) => return Ok(f), Some(Num::I(n)) => return Ok(n as f64),
            Some(Num::B(b)) => return match b.to_f64() { Some(f) => Ok(f), None => self.err(s::OverflowError, "int too large to convert to float") },
            None => {}
        }
        if let Some(r) = self.call_dunder(v, s::__float__, &[])? { if let Val::Float(f) = r.base() { return Ok(f.get()) } let (a, b) = (self.type_name(v), self.type_name(&r)); return self.type_err(format!("{a}.__float__ returned non-float (type {b})")) }
        if let Some(r) = self.call_dunder(v, s::__index__, &[])? { return self.to_f64(&r) }
        if let Val::Other(o) = v { if matches!(o.o, Other::Nd(_)) { let x = crate::nd::item(self, v)?; return self.to_f64(&x) } }
        let t = self.type_name(v);
        self.type_err(format!("must be real number, not {t}"))
    }
    /// An index: `__index__`, never a float.
    pub fn index(&mut self, v: &Val) -> R<i64> {
        match v.num() { Some(Num::I(n)) => return Ok(n), Some(Num::B(_)) => return self.err(s::OverflowError, "Python int too large to convert to C ssize_t"), _ => {} }
        if let Some(r) = self.call_dunder(v, s::__index__, &[])? { return self.index(&r) }
        if let Val::Other(o) = v { if matches!(o.o, Other::Nd(_)) { return crate::nd::index_of(self, v) } }
        let t = self.type_name(v);
        self.type_err(format!("'{t}' object cannot be interpreted as an integer"))
    }
    /// A bound of a slice: as `index`, but a number out of range is the end on its side.
    pub fn clamp_index(&mut self, v: &Val, bad: &str) -> R<i64> {
        let near = |b: &BigInt| if b.is_negative() { i64::MIN } else { i64::MAX };
        match v.num() { Some(Num::I(n)) => return Ok(n), Some(Num::B(b)) => return Ok(near(b)), _ => {} }
        if let Some(r) = self.call_dunder(v, s::__index__, &[])? { if let Some(Num::B(b)) = r.num() { return Ok(near(b)) } return self.index(&r) }
        if let Val::Other(o) = v { if matches!(o.o, Other::Nd(_)) { return self.index(v) } }
        self.type_err(bad)
    }
    /// An integer value of any size.
    pub fn int_value(&mut self, v: &Val) -> R<BigInt> {
        match v.num() { Some(Num::F(_)) | None => {} Some(n) => return Ok(to_big(&n)) }
        if let Some(r) = self.call_dunder(v, s::__index__, &[])? { if let Some(Num::B(b)) = r.num() { return Ok(b.clone()) } return self.index(&r).map(BigInt::from_i64) }
        self.index(v).map(BigInt::from_i64)
    }
    /// A copy of the bytes of a bytes-like object; the copy is paid at the next check.
    pub fn bytes_of(&mut self, v: &Val) -> Option<Vec<u8>> {
        let r = Self::bytes_in(v);
        if let Some(b) = &r { self.st.fuel -= b.len() as i64 / 128 }
        r
    }
    fn bytes_in(v: &Val) -> Option<Vec<u8>> {
        match v.base() { Val::Bytes(b) => Some(b.to_vec()), Val::Other(o) => match &o.o { Other::ByteArray(b) => Some(b.borrow().clone()), Other::Memory(m) if !m.released.get() => Some(m.bytes()), _ => None }, _ => None }
    }
    pub fn want_str(&mut self, v: &Val, what: &str) -> R<Rc<PStr>> {
        match v.as_str() { Some(t) => Ok(t.clone()), None => { let t = self.type_name(v); self.type_err(format!("{what} must be str, not {t}")) } }
    }
    fn len_value(&mut self, r: &Val) -> R<usize> {
        match r.num() { Some(Num::I(n)) if n >= 0 => Ok(n as usize), Some(Num::I(_)) => self.value_err("__len__() should return >= 0"), _ => { let t = self.type_name(r); self.type_err(format!("'{t}' object cannot be interpreted as an integer")) } }
    }
    pub fn len(&mut self, v: &Val) -> R<usize> {
        Ok(match v {
            Val::Str(t) => t.len(), Val::List(l) => l.v.borrow().len(), Val::Tuple(t) => t.len(), Val::Dict(d) => d.d.borrow().live, Val::Set(x) => x.t.borrow().used, Val::Bytes(b) => b.len(), Val::Range(r) => r.len() as usize,
            Val::Inst(i) => {
                if let Some(r) = self.call_dunder(v, s::__len__, &[])? { return self.len_value(&r) }
                if let Load::Val(x) = &i.load { let x = x.clone(); return self.len(&x) }
                let t = self.type_name(v);
                return self.type_err(format!("object of type '{t}' has no len()"));
            }
            Val::Class(_) if self.dunder(v, s::__len__).is_some() => { let r = self.call_dunder(v, s::__len__, &[])?.unwrap_or(Val::None); return self.len_value(&r) }
            Val::Other(o) => match &o.o { Other::Deque(d, _) => d.borrow().len(), Other::ByteArray(b) => b.borrow().len(), Other::Memory(m) => m.len, Other::View(_, d) => d.d.borrow().live, Other::Proxy(d) => { let d = d.clone(); return self.len(&d) } Other::Nd(_) => return crate::nd::len(self, v), _ => { let t = self.type_name(v); return self.type_err(format!("object of type '{t}' has no len()")) } },
            _ => { let t = self.type_name(v); return self.type_err(format!("object of type '{t}' has no len()")) }
        })
    }

    // ------------------------------------------------------------------------------------ items

    fn slice_args(&mut self, x: &SliceObj) -> R<(Option<i64>, Option<i64>, i64)> {
        let g = |vm: &mut Self, v: &Val| -> R<Option<i64>> {
            if v.is_none() { return Ok(None) }
            vm.clamp_index(v, BAD_BOUND).map(Some)
        };
        let (a, b, c) = (g(self, &x.a)?, g(self, &x.b)?, g(self, &x.c)?.unwrap_or(1));
        if c == 0 { return self.value_err("slice step cannot be zero") }
        Ok((a, b, c))
    }
    pub fn span(&mut self, x: &SliceObj, n: usize) -> R<(i64, i64, usize)> { let (a, b, c) = self.slice_args(x)?; Ok(slice_span(n, a, b, c)) }
    /// What `i.__index__()` answered, as a position.
    fn fit_index(&mut self, i: &Val, r: &Val) -> R<i64> {
        if let Some(Num::B(_)) = r.num() { let t = self.type_name(i); return self.err(s::IndexError, format!("cannot fit '{t}' into an index-sized integer")) }
        self.index(r)
    }
    fn seq_index(&mut self, i: &Val, n: usize, what: &str, verb: &str) -> R<usize> {
        let k = match i.num() {
            Some(Num::I(k)) => k,
            Some(Num::B(_)) => return self.err(s::IndexError, "cannot fit 'int' into an index-sized integer"),
            _ => match self.call_dunder(i, s::__index__, &[])? { Some(r) => self.fit_index(i, &r)?, None => { if let Val::Other(o) = i { if matches!(o.o, Other::Nd(_)) { let k = self.index(i)?; return self.seq_index(&Val::Int(k), n, what, verb) } } let t = self.type_name(i); return self.type_err(if what == "string" { format!("string indices must be integers, not '{t}'") } else { format!("{} indices must be integers or slices, not {t}", if what == "range object" { "range" } else { what }) }) } },
        };
        let p = if k < 0 { k + n as i64 } else { k };
        if p < 0 || p >= n as i64 { return self.err(s::IndexError, format!("{what} {verb}index out of range")) }
        Ok(p as usize)
    }
    /// The key of a sequence with plain numbers in it. User code (`__index__`) runs here, before
    /// anything looks at the length: it may change the sequence.
    fn plain_key(&mut self, o: &Val, i: &Val) -> R<Option<Val>> {
        if !match o { Val::List(_) => true, Val::Other(x) => matches!(x.o, Other::Deque(..) | Other::ByteArray(_) | Other::Memory(_)), _ => false } { return Ok(None) }
        let user = |v: &Val| matches!(v, Val::Inst(_) | Val::Class(_));
        match i {
            Val::Inst(_) if i.num().is_none() => match self.call_dunder(i, s::__index__, &[])? { Some(r) => self.fit_index(i, &r).map(|k| Some(Val::Int(k))), None => Ok(None) },
            Val::Slice(x) if user(&x.a) || user(&x.b) || user(&x.c) => {
                let mut one = |v: &Val| -> R<Val> { if !user(v) || v.num().is_some() { return Ok(v.base().clone()) } Ok(match self.call_dunder(v, s::__index__, &[])? { Some(r) if r.num().is_some() => r.base().clone(), _ => return self.type_err(BAD_BOUND) }) };
                let (a, b, c) = (one(&x.a)?, one(&x.b)?, one(&x.c)?);
                Ok(Some(Val::Slice(Rc::new(SliceObj { a, b, c }))))
            }
            _ => Ok(None),
        }
    }
    /// The part `sp` (from `span`) of a list, tuple, string or bytes.
    pub fn cut(&mut self, o: &Val, sp: (i64, i64, usize)) -> R<Val> {
        Ok(match o {
            Val::List(l) => { self.room(sp.2 * 16)?; let v = take_span(&l.v.borrow(), sp); Val::list(v) }
            Val::Tuple(t) => { if sp == (0, 1, t.len()) { return Ok(o.clone()) } Val::tuple(take_span(t, sp)) }
            Val::Bytes(b) => Val::bytes(take_span(b, sp)),
            Val::Str(t) => {
                self.room(sp.2)?;
                if t.ascii() {
                    if sp.1 == 1 { return Ok(Val::str(&t.s[sp.0 as usize..sp.0 as usize + sp.2])) }
                    let b = t.s.as_bytes();
                    return Ok(Val::string((0..sp.2).map(|k| b[(sp.0 + k as i64 * sp.1) as usize] as char).collect()));
                }
                if sp.1 == 1 {
                    // the index of a long text is made once; then only the slice costs
                    self.tick(sp.2 as u64 / 16 + if t.indexed() { 1 } else { t.s.len() as u64 / 64 })?;
                    let (a, b) = (t.offset(sp.0 as usize), t.offset(sp.0 as usize + sp.2));
                    return Ok(Val::str(&t.s[a..b]));
                }
                self.tick(t.s.len() as u64 / 16)?;
                let c: Vec<char> = t.s.chars().collect();
                Val::string(take_span(&c, sp).into_iter().collect())
            }
            _ => Val::None,
        })
    }
    /// `paste` of as many items as before, from a list that ends after this: the two change places.
    /// `None`: not that case.
    pub fn paste_last(&mut self, l: &Rc<ListObj>, n: usize, (start, step, count): (i64, i64, usize), from: &Rc<ListObj>) -> Option<R<()>> {
        if step != 1 || Rc::strong_count(from) != 1 || Rc::weak_count(from) != 0 { return None }
        let (mut to, mut xs) = (l.v.try_borrow_mut().ok()?, from.v.try_borrow_mut().ok()?);
        if xs.len() != count || xs.iter().any(|x| x.nests()) || to[start as usize..start as usize + count].iter().any(|x| x.nests()) { return None }
        if let Err(e) = self.room(count * 16).and_then(|()| self.tick(n as u64 / 64)) { return Some(Err(e)) }
        to[start as usize..start as usize + count].swap_with_slice(&mut xs);
        Some(Ok(()))
    }
    /// The part `sp` of a list of `n` items becomes `xs`.
    pub fn paste(&mut self, l: &Rc<ListObj>, n: usize, (start, step, count): (i64, i64, usize), mut xs: Vec<Val>) -> R<()> {
        self.room(xs.len() * 16)?;
        self.tick(n as u64 / 64)?;
        if let Some(x) = xs.iter().find(|x| x.nests()) { l.note(x) }
        if step == 1 {
            let a = start as usize;
            // (the old items go when the list is free again)
            if xs.len() == count { l.v.borrow_mut()[a..a + count].swap_with_slice(&mut xs); return Ok(()) }
            let old: Vec<Val> = l.v.borrow_mut().splice(a..a + count, xs).collect();
            drop(old);
            return Ok(());
        }
        if xs.len() != count { return self.value_err(format!("attempt to assign sequence of size {} to extended slice of size {count}", xs.len())) }
        for (k, x) in xs.into_iter().enumerate() { let old = std::mem::replace(&mut l.v.borrow_mut()[(start + k as i64 * step) as usize], x); drop(old) }
        Ok(())
    }
    pub fn getitem(&mut self, o: &Val, i: &Val) -> R<Val> {
        if let Val::Inst(_) | Val::Slice(_) = i { if let Some(k) = self.plain_key(o, i)? { return self.getitem(o, &k) } }
        Ok(match (o, i) {
            (Val::Dict(d), _) => {
                match self.dict_get(d, i)? {
                    Some(v) => v,
                    None => {
                        let f = d.factory.borrow().clone();
                        match f { Some(f) => { let v = self.nested(|vm| vm.call(&f, &[], NO_KW))?; self.dict_set(d, i.clone(), v.clone())?; v } None => return self.key_err(i) }
                    }
                }
            }
            (Val::List(l), Val::Slice(x)) => { let n = l.v.borrow().len(); let sp = self.span(x, n)?; self.cut(o, sp)? }
            (Val::List(l), _) => { let n = l.v.borrow().len(); let k = self.seq_index(i, n, "list", "")?; let v = l.v.borrow()[k].clone(); v }
            (Val::Tuple(t), Val::Slice(x)) => { let sp = self.span(x, t.len())?; self.cut(o, sp)? }
            (Val::Tuple(t), _) => { let k = self.seq_index(i, t.len(), "tuple", "")?; t[k].clone() }
            (Val::Str(t), Val::Slice(x)) => { let sp = self.span(x, t.len())?; self.cut(o, sp)? }
            (Val::Str(t), _) => {
                let k = self.seq_index(i, t.len(), "string", "")?;
                if t.ascii() { let c = t.s.as_bytes()[k] as char; return Ok(self.chr(c)) }
                self.tick(if t.indexed() { 1 } else { t.s.len() as u64 / 64 })?;
                let c = t.s[t.offset(k)..].chars().next().unwrap_or(' ');
                self.chr(c)
            }
            (Val::Range(r), Val::Slice(x)) => { let (a, b, c) = self.slice_args(x)?; let (a, b) = slice_ends(r.len(), a, b, c); let at = |i: i64| (r.start as i128 + i as i128 * r.step as i128).clamp(i64::MIN as i128, i64::MAX as i128) as i64; Val::Range(Rc::new(RangeObj { start: at(a), stop: at(b), step: r.step.saturating_mul(c) })) }
            (Val::Range(r), _) => {
                let r = r.clone();
                let k = match self.seq_index(i, r.len() as usize, "range object", "") { Err(e) if self.is_exc(&e, s::IndexError) => return self.err(s::IndexError, "range object index out of range"), k => k? };
                Val::Int(r.at(k as i64))
            }
            (Val::Bytes(b), Val::Slice(x)) => { let sp = self.span(x, b.len())?; self.cut(o, sp)? }
            (Val::Bytes(b), _) => { let k = match self.seq_index(i, b.len(), "byte", "") { Err(e) if self.is_exc(&e, s::IndexError) => return self.err(s::IndexError, "index out of range"), r => r? }; Val::Int(b[k] as i64) }
            (Val::Inst(x), _) => {
                if let Some(v) = self.call_dunder(o, s::__getitem__, std::slice::from_ref(i))? { return Ok(v) }
                if let Load::Val(v) = &x.load {
                    if let Val::Dict(d) = v {
                        if let Some(v) = self.dict_get(d, i)? { return Ok(v) }
                        if let Some(v) = self.call_dunder(o, s::__missing__, std::slice::from_ref(i))? { return Ok(v) }
                    }
                    let v = v.clone();
                    return self.getitem(&v, i);
                }
                let t = self.type_name(o);
                return self.type_err(format!("'{t}' object is not subscriptable"));
            }
            (Val::Class(c), _) => {
                if let Some(v) = self.call_dunder(o, s::__getitem__, std::slice::from_ref(i))? { return Ok(v) }
                if let Some(f) = self.class_get(c, s::__class_getitem__) { let f = match &f { Val::Other(x) => if let Other::ClassM(g) = &x.o { g.clone() } else { f }, _ => f }; return self.nested(|vm| vm.call(&f, &[o.clone(), i.clone()], NO_KW)) }
                let ok = matches!(c.native, Bt::List | Bt::Dict | Bt::Tuple | Bt::Set | Bt::FrozenSet | Bt::Type | Bt::Deque | Bt::DefaultDict | Bt::Enumerate | Bt::Pattern | Bt::Match | Bt::Generator | Bt::Iter | Bt::MapProxy | Bt::Partial) || self.class_get(c, s::__type_params__).is_some() || (c.is_exc() && c.is_sub(&crate::obj::builtin_class(s::BaseExceptionGroup)));
                if !ok { let t = self.class_name(c); return self.type_err(format!("type '{t}' is not subscriptable")) }
                let args = if let Val::Tuple(t) = i { t.v.clone() } else { vec![i.clone()] };
                let args = args.into_iter().map(|a| if a.is_none() { Val::Class(bt_class(Bt::None)) } else { a }).collect();
                Val::other(Other::Alias { origin: o.clone(), args })
            }
            (Val::Other(x), _) => match &x.o {
                Other::Deque(d, _) => { if let Val::Slice(_) = i { return self.type_err("sequence index must be integer, not 'slice'") } let n = d.borrow().len(); let k = match self.seq_index(i, n, "deque", "") { Err(e) if self.is_exc(&e, s::TypeError) => { let t = self.type_name(i); return self.type_err(format!("sequence index must be integer, not '{t}'")) } r => r? }; let v = d.borrow()[k].clone(); v }
                Other::ByteArray(b) => { let n = b.borrow().len(); if let Val::Slice(x) = i { let sp = self.span(x, n)?; let v = take_span(&b.borrow(), sp); return Ok(Val::other(Other::ByteArray(v.into()))) } let k = self.seq_index(i, n, "bytearray", "")?; let v = b.borrow()[k]; Val::Int(v as i64) }
                Other::Match(_) => return crate::types::match_group(self, x, i),
                Other::Memory(m) => {
                    if m.released.get() { return self.value_err("operation forbidden on released memoryview object") }
                    let m = m.clone();
                    if let Val::Slice(x) = i {
                        let (start, step, count) = self.span(x, m.len)?;
                        let first = if count == 0 { 0 } else { m.at(start as usize) };
                        return Ok(Val::other(Other::Memory(MemView { start: first, len: count, step: m.step.saturating_mul(step as isize), ..m })));
                    }
                    let k = match i.num() {
                        Some(Num::I(k)) => { let p = if k < 0 { k.saturating_add(m.len as i64) } else { k }; if p < 0 || p >= m.len as i64 { return self.err(s::IndexError, "index out of bounds on dimension 1") } p as usize }
                        _ => return self.type_err("memoryview: invalid slice key"),
                    };
                    let b = match &m.base { Val::Bytes(b) => b.get(m.at(k)).copied(), Val::Other(o) => if let Other::ByteArray(b) = &o.o { b.borrow().get(m.at(k)).copied() } else { None }, _ => None };
                    match b { Some(b) => Val::Int(b as i64), None => return self.err(s::IndexError, "index out of bounds on dimension 1") }
                }
                Other::Proxy(d) => { let d = d.clone(); return self.getitem(&d, i) }
                Other::Alias { args, .. } | Other::Union(args) => { let a = args.clone(); return self.type_given(o, &a, i) }
                Other::Nd(_) => return crate::nd::getitem(self, o, i),
                _ => { let t = self.type_name(o); return self.type_err(format!("'{t}' object is not subscriptable")) }
            },
            _ => { let t = self.type_name(o); return self.type_err(format!("'{t}' object is not subscriptable")) }
        })
    }
    /// Whether `v` is a type variable (`spec`: a ParamSpec).
    fn is_type_var(&mut self, v: &Val, spec: bool) -> bool {
        match v {
            Val::Other(o) => !spec && matches!(o.o, Other::TypeVar(_)),
            Val::Inst(i) => { let c = i.cls(); let n = self.full_name(&c); n == "typing.ParamSpec" || (!spec && (n == "typing.TypeVar" || n == "typing.TypeVarTuple")) }
            _ => false,
        }
    }
    fn is_var_tuple(&mut self, v: &Val) -> bool { if let Val::Inst(i) = v { let c = i.cls(); self.full_name(&c) == "typing.TypeVarTuple" } else { false } }
    /// The type variables in the arguments of an alias, each one time.
    pub fn type_vars(&mut self, args: &[Val], out: &mut Vec<Val>) -> R<()> {
        self.tick(args.len() as u64)?;
        for a in args {
            if self.is_type_var(a, false) { if !out.iter().any(|x| x.is(a)) { out.push(a.clone()) } continue }
            let more = match a {
                Val::Other(o) => match &o.o { Other::Alias { args, .. } | Other::Union(args) => args.clone(), _ => continue },
                Val::List(l) => l.v.borrow().clone(),
                Val::Inst(_) => match self.getattr_opt(a, s::__parameters__)? { Some(Val::Tuple(t)) => t.v.clone(), _ => continue },
                _ => continue,
            };
            self.nested(|vm| vm.type_vars(&more, out))?;
        }
        Ok(())
    }
    /// `alias[i]`: the alias with values for its type variables.
    fn type_given(&mut self, o: &Val, args: &[Val], i: &Val) -> R<Val> {
        let mut vars = vec![];
        self.type_vars(args, &mut vars)?;
        if vars.is_empty() { let t = self.repr(o)?; return self.type_err(format!("{t} is not a generic class")) }
        let mut xs = if let Val::Tuple(t) = i { t.v.clone() } else { vec![i.clone()] };
        for x in &mut xs { if x.is_none() { *x = Val::Class(bt_class(Bt::None)) } }
        if vars.len() == 1 && self.is_type_var(&vars[0], true) && !(xs.len() == 1 && matches!(xs[0], Val::List(_) | Val::Ellipsis | Val::Inst(_))) { xs = vec![Val::list(xs)] }
        // `*Ts` takes what the others leave
        let mut many = None;
        for (k, v) in vars.iter().enumerate() { if self.is_var_tuple(v) { many = Some(k); break } }
        if let Some(k) = many.filter(|_| xs.len() + 1 >= vars.len()) { let end = xs.len() + 1 - (vars.len() - k); let some: Vec<Val> = xs.drain(k..end).collect(); xs.insert(k, Val::tuple(some)) }
        if xs.len() != vars.len() {
            let (t, w) = (self.repr(o)?, if xs.len() > vars.len() { "many" } else { "few" });
            return self.type_err(format!("Too {w} arguments for {t}; actual {}, expected {}{}", xs.len(), if xs.len() < vars.len() { "at least " } else { "" }, vars.len()));
        }
        self.type_with(o, &vars, &xs)
    }
    fn type_with(&mut self, o: &Val, vars: &[Val], xs: &[Val]) -> R<Val> {
        self.tick(1)?;
        let Val::Other(x) = o else { return Ok(o.clone()) };
        match &x.o {
            Other::Alias { origin, args } => { let args = self.nested(|vm| vm.types_with(args, vars, xs))?; Ok(Val::other(Other::Alias { origin: origin.clone(), args })) }
            Other::Union(args) => {
                let args = self.nested(|vm| vm.types_with(args, vars, xs))?;
                let mut all = args.into_iter();
                let mut u = all.next().unwrap_or(Val::None);
                for x in all { u = self.binop(BinOp::Or, &u, &x, false)? }
                Ok(u)
            }
            _ => Ok(o.clone()),
        }
    }
    fn types_with(&mut self, args: &[Val], vars: &[Val], xs: &[Val]) -> R<Vec<Val>> {
        let mut out = vec![];
        for a in args {
            if let Some(k) = vars.iter().position(|v| v.is(a)) {
                match &xs[k] { Val::Tuple(t) => out.extend(t.v.iter().cloned()), Val::List(l) => out.extend(l.v.borrow().iter().cloned()), x => out.push(x.clone()) }
                continue;
            }
            match a {
                Val::Other(_) => { let v = self.type_with(a, vars, xs)?; out.push(v) }
                Val::List(l) => { let l = l.v.borrow().clone(); let v = self.nested(|vm| vm.types_with(&l, vars, xs))?; out.push(Val::list(v)) }
                Val::Inst(_) => {
                    let Some(Val::Tuple(mine)) = self.getattr_opt(a, s::__parameters__)? else { out.push(a.clone()); continue };
                    if mine.v.is_empty() { out.push(a.clone()); continue }
                    let mut given = vec![];
                    for m in &mine.v { match vars.iter().position(|v| v.is(m)).map(|k| &xs[k]) { Some(Val::Tuple(t)) => given.extend(t.v.iter().cloned()), Some(x) => given.push(x.clone()), None => given.push(m.clone()) } }
                    let spread = match self.getattr_opt(a, s::__origin__)? { Some(g) => self.is_var_tuple(&mine.v[0]) && self.repr(&g)? == "typing.Unpack", None => false };
                    if spread { out.extend(given) } else { let v = self.getitem(a, &Val::tuple(given))?; out.push(v) }
                }
                _ => out.push(a.clone()),
            }
        }
        Ok(out)
    }
    pub fn setitem(&mut self, o: &Val, i: &Val, v: Val) -> R<()> {
        if let Val::Inst(_) | Val::Slice(_) = i { if let Some(k) = self.plain_key(o, i)? { return self.setitem(o, &k, v) } }
        match (o, i) {
            (Val::Dict(d), _) => return self.dict_set(d, i.clone(), v),
            (Val::List(l), Val::Slice(x)) => {
                let xs = if let Val::List(y) = &v { y.v.borrow().clone() } else { if !self.is_iterable(&v) { return self.type_err("can only assign an iterable") } self.collect(&v)? };
                let n = l.v.borrow().len();
                let sp = self.span(x, n)?;
                return self.paste(l, n, sp, xs);
            }
            (Val::List(l), _) => { let n = l.v.borrow().len(); let k = self.seq_index(i, n, "list", "assignment ")?; l.note(&v); let old = std::mem::replace(&mut l.v.borrow_mut()[k], v); drop(old); return Ok(()) }
            (Val::Inst(x), _) => {
                if self.call_dunder(o, s::__setitem__, &[i.clone(), v.clone()])?.is_some() { return Ok(()) }
                if let Load::Val(b) = &x.load { let b = b.clone(); return self.setitem(&b, i, v) }
            }
            (Val::Class(_), _) => if self.call_dunder(o, s::__setitem__, &[i.clone(), v.clone()])?.is_some() { return Ok(()) },
            (Val::Other(x), _) => match &x.o {
                Other::Deque(d, _) => { let n = d.borrow().len(); let k = self.seq_index(i, n, "deque", "")?; x.note(&v); let old = std::mem::replace(&mut d.borrow_mut()[k], v); drop(old); return Ok(()) }
                Other::ByteArray(b) => {
                    
                    if let Val::Slice(sl) = i {
                        let y = match self.bytes_of(&v) { Some(y) => y, None => if v.num().is_some() { return self.type_err("can assign only bytes, buffers, or iterables of ints in range(0, 256)") } else { self.byte_list(&v)? } };
                        let (a, st, c) = self.span(sl, b.borrow().len())?;
                        self.room(y.len())?;
                        if st == 1 { b.borrow_mut().splice(a as usize..a as usize + c, y); return Ok(()) }
                        if y.len() != c { return self.value_err(format!("attempt to assign bytes of size {} to extended slice of size {c}", y.len())) }
                        let mut b = b.borrow_mut();
                        for (k, x) in y.into_iter().enumerate() { if let Some(slot) = b.get_mut((a + k as i64 * st) as usize) { *slot = x } }
                        return Ok(());
                    }
                    let y = self.index(&v)?;
                    let k = self.seq_index(i, b.borrow().len(), "bytearray", "")?;
                    if !(0..256).contains(&y) { return self.value_err("byte must be in range(0, 256)") }
                    b.borrow_mut()[k] = y as u8;
                    return Ok(());
                }
                Other::Memory(m) => {
                    if m.released.get() { return self.value_err("operation forbidden on released memoryview object") }
                    if m.readonly() { return self.type_err("cannot modify read-only memory") }
                    let m = m.clone();
                    let Val::Other(base) = &m.base else { return self.type_err("cannot modify read-only memory") };
                    let Other::ByteArray(b) = &base.o else { return self.type_err("cannot modify read-only memory") };
                    let puts: Vec<(usize, u8)> = if let Val::Slice(sl) = i {
                        let (start, step, count) = self.span(sl, m.len)?;
                        let Some(y) = self.bytes_of(&v) else { let t = self.type_name(&v); return self.type_err(format!("a bytes-like object is required, not '{t}'")) };
                        if y.len() != count { return self.value_err("memoryview assignment: lvalue and rvalue have different structures") }
                        self.tick(count as u64 / 16)?;
                        y.into_iter().enumerate().map(|(k, x)| (m.at((start + k as i64 * step) as usize), x)).collect()
                    } else {
                        let k = self.seq_index(i, m.len, "index", "")?;
                        let y = self.index(&v)?;
                        if !(0..256).contains(&y) { return self.value_err("memoryview: invalid value for format 'B'") }
                        vec![(m.at(k), y as u8)]
                    };
                    let mut b = b.borrow_mut();
                    for (p, x) in puts { if let Some(slot) = b.get_mut(p) { *slot = x } }
                    return Ok(());
                }
                Other::Nd(_) => return crate::nd::setitem(self, o, i, v),
                _ => {}
            },
            _ => {}
        }
        let t = self.type_name(o);
        self.type_err(format!("'{t}' object does not support item assignment"))
    }
    pub fn delitem(&mut self, o: &Val, i: &Val) -> R<()> {
        if let Val::Inst(_) | Val::Slice(_) = i { if let Some(k) = self.plain_key(o, i)? { return self.delitem(o, &k) } }
        match (o, i) {
            (Val::Dict(d), _) => return match self.dict_del(d, i)? { Some(_) => Ok(()), None => self.key_err(i) },
            (Val::List(l), Val::Slice(x)) => {
                let n = l.v.borrow().len();
                let (start, step, count) = self.span(x, n)?;
                self.tick(n as u64 / 16)?;
                if step == 1 { let a = start as usize; let old: Vec<Val> = l.v.borrow_mut().drain(a..a + count).collect(); drop(old); return Ok(()) }
                let mut dead = vec![false; n];
                for k in 0..count { dead[(start + k as i64 * step) as usize] = true }
                let old = std::mem::take(&mut *l.v.borrow_mut());
                let mut keep = Vec::with_capacity((n - count).max(old.capacity().min(1)));
                keep.extend(old.iter().zip(&dead).filter(|x| !x.1).map(|x| x.0.clone()));
                *l.v.borrow_mut() = keep;
                return Ok(());
            }
            (Val::List(l), _) => { let n = l.v.borrow().len(); let k = self.seq_index(i, n, "list", "assignment ")?; self.tick((n - k) as u64 / 64)?; let old = l.v.borrow_mut().remove(k); drop(old); return Ok(()) }
            (Val::Inst(x), _) => {
                if self.call_dunder(o, s::__delitem__, std::slice::from_ref(i))?.is_some() { return Ok(()) }
                if let Load::Val(b) = &x.load { let b = b.clone(); return self.delitem(&b, i) }
            }
            (Val::Other(x), _) => match &x.o {
                Other::Deque(d, _) => { let n = d.borrow().len(); let k = self.seq_index(i, n, "deque", "")?; let old = d.borrow_mut().remove(k); self.st.fuel -= n as i64 / 256; drop(old); return Ok(()) }
                Other::ByteArray(b) => {
                    let n = b.borrow().len();
                    if let Val::Slice(sl) = i {
                        let (a, st, c) = self.span(sl, n)?;
                        self.tick(n as u64 / 64)?;
                        if st == 1 { b.borrow_mut().drain(a as usize..a as usize + c); return Ok(()) }
                        let mut dead = vec![false; n];
                        for k in 0..c { if let Some(d) = dead.get_mut((a + k as i64 * st) as usize) { *d = true } }
                        let mut k = 0;
                        b.borrow_mut().retain(|_| { k += 1; !dead.get(k - 1).copied().unwrap_or(false) });
                        return Ok(());
                    }
                    let k = self.seq_index(i, n, "bytearray", "")?; b.borrow_mut().remove(k); return Ok(())
                }
                _ => {}
            },
            _ => {}
        }
        let t = self.type_name(o);
        self.type_err(format!("'{t}' object doesn't support item deletion"))
    }
    /// Bytes from an iterable of integers.
    pub fn byte_list(&mut self, v: &Val) -> R<Vec<u8>> {
        let mut out = vec![];
        for x in self.collect(v)? { let n = self.index(&x)?; if !(0..256).contains(&n) { return self.value_err("bytes must be in range(0, 256)") } out.push(n as u8) }
        Ok(out)
    }

    /// Where an object with an `__eq__` of its own is in a range.
    pub fn range_find(&mut self, r: &RangeObj, x: &Val) -> R<Option<i64>> {
        if self.dunder(x, s::__eq__).is_none() { return Ok(None) }
        for i in 0..r.len() { self.tick(1)?; if self.eq(&Val::Int(r.at(i)), x)? { return Ok(Some(i)) } }
        Ok(None)
    }
    pub fn contains(&mut self, o: &Val, x: &Val) -> R<bool> {
        match o {
            Val::Dict(d) => { if let Val::Str(t) = x { let b = d.d.borrow(); if !b.odd { return Ok(b.find_str(t.hash(), &t.s).is_some()) } } let h = self.hash(x)?; return Ok(self.dict_pos(d, h, x)?.is_some()) }
            Val::Set(t) => { if let Val::Set(k) = x.base() { if !k.frozen { let f = SetObj::new(k.t.borrow().clone(), true); return self.set_has(t, &Val::Set(f)) } } return self.set_has(t, x) }
            Val::Str(t) => { let Some(y) = x.as_str() else { let n = self.type_name(x); return self.type_err(format!("'in <string>' requires string as left operand, not {n}")) }; let n = t.s.len() as u64; let r = t.s.contains(&y.s); self.tick(n / 32)?; return Ok(r) }
            Val::List(l) => {
                let l = l.clone();
                let mut i = 0;
                loop {
                    let hit = { let b = l.v.borrow(); match b.get(i) { None => return Ok(false), Some(y) => match key_eq(y, x) { Some(r) => r && !matches!((y, x), (Val::Float(a), Val::Float(_)) if a.get().is_nan() && !y.is(x)), None => { let y = y.clone(); drop(b); self.eq(&y, x)? } } } };
                    if hit { return Ok(true) }
                    i += 1;
                    if i & 15 == 0 { self.tick(16)? }
                }
            }
            Val::Tuple(t) => { let t = t.clone(); for y in t.iter() { self.tick(1)?; if self.eq(y, x)? { return Ok(true) } } return Ok(false) }
            Val::Range(r) if matches!(x, Val::Inst(_)) && x.num().is_none() => { let r = r.clone(); return Ok(self.range_find(&r, x)?.is_some()) }
            Val::Range(r) => return Ok(match x.num() { Some(Num::I(n)) => { let d = n as i128 - r.start as i128; let inside = if r.step > 0 { n >= r.start && n < r.stop } else { n <= r.start && n > r.stop }; inside && d % (r.step as i128) == 0 } Some(Num::F(f)) if f.fract() == 0.0 && f.abs() < 9e18 => { let n = Val::Int(f as i64); return self.contains(o, &n) } _ => false }),
            Val::Bytes(b) => { let b = b.clone(); return self.bytes_has(&b, x) }
            Val::Inst(i) => {
                if let Some(r) = self.call_dunder(o, s::__contains__, std::slice::from_ref(x))? { return self.truth(&r) }
                if self.dunder(o, s::__iter__).is_none() { if let Load::Val(b) = &i.load { let b = b.clone(); return self.contains(&b, x) } }
            }
            Val::Class(_) => if let Some(r) = self.call_dunder(o, s::__contains__, std::slice::from_ref(x))? { return self.truth(&r) },
            Val::Other(k) => match &k.o {
                Other::View(Bt::Keys, d) => { let d = Val::Dict(d.clone()); return self.contains(&d, x) }
                Other::View(Bt::Items, d) => { if let Val::Tuple(t) = x { if t.len() == 2 { let d = d.clone(); return Ok(match self.dict_get(&d, &t[0])? { Some(v) => self.eq(&v, &t[1])?, None => false }) } } return Ok(false) }
                Other::ByteArray(_) | Other::Memory(_) => if let Some(b) = self.bytes_of(o) { return self.bytes_has(&b, x) },
                Other::Proxy(d) => { let d = d.clone(); return self.contains(&d, x) }
                Other::Nd(_) => return crate::nd::contains(self, o, x),
                _ => {}
            },
            _ => {}
        }
        if !self.is_iterable(o) { let t = self.type_name(o); return self.type_err(format!("argument of type '{t}' is not iterable")) }
        let it = self.iter(o)?;
        while let Some(y) = self.next(&it)? { self.tick(1)?; if self.eq(&y, x)? { return Ok(true) } }
        Ok(false)
    }
    fn bytes_has(&mut self, b: &[u8], x: &Val) -> R<bool> {
        self.tick(b.len() as u64 / 64)?;
        if let Some(n) = x.small() { return Ok(b.iter().any(|c| *c as i64 == n)) }
        match self.bytes_of(x) { Some(y) => Ok(crate::types::find_bytes(b, &y, false).is_some()), None => { let t = self.type_name(x); self.type_err(format!("a bytes-like object is required, not '{t}'")) } }
    }

    // -------------------------------------------------------------------------------- iteration

    pub fn is_iterable(&mut self, v: &Val) -> bool {
        match v {
            Val::Str(_) | Val::List(_) | Val::Tuple(_) | Val::Dict(_) | Val::Set(_) | Val::Range(_) | Val::Bytes(_) | Val::Iter(_) => true,
            Val::Gen(g) => g.kind == Bt::Generator,
            Val::Inst(i) => { if let Some(m) = self.dunder(v, s::__iter__) { return !m.is_none() } self.dunder(v, s::__getitem__).is_some() || matches!(&i.load, Load::Val(b) if matches!(b, Val::Str(_) | Val::List(_) | Val::Tuple(_) | Val::Dict(_) | Val::Set(_) | Val::Bytes(_) | Val::Other(_))) }
            Val::Class(_) => self.dunder(v, s::__iter__).is_some() || self.dunder(v, s::__getitem__).is_some(),
            Val::Other(o) => match &o.o { Other::Deque(..) | Other::ByteArray(_) | Other::Memory(_) | Other::View(..) | Other::StringIO(_) | Other::BytesIO(_) | Other::File(_) | Other::Proxy(_) | Other::Stream(0 | 3) => true, Other::Nd(_) => crate::nd::iterable(self, v), _ => false },
            _ => false,
        }
    }
    pub fn iter(&mut self, v: &Val) -> R<Val> {
        Ok(match v {
            Val::List(l) => Val::iter(It::List(l.clone(), 0)), Val::Tuple(t) => Val::iter(It::Tuple(t.clone(), 0)), Val::Str(t) => Val::iter(It::Str(t.clone(), 0)),
            Val::Range(r) => Val::iter(It::Range(r.start, r.step, r.len())), Val::Dict(d) => { let n = d.d.borrow().live; Val::iter(It::Dict(d.clone(), 0, Bt::Keys, n, n)) } Val::Set(x) => Val::iter(It::Set(x.clone(), 0, x.t.borrow().used)),
            Val::Bytes(b) => Val::iter(It::Bytes(b.clone(), 0)), Val::Iter(_) => v.clone(), Val::Gen(g) if g.kind == Bt::Generator => v.clone(),
            Val::Inst(i) => {
                if let Some(m) = self.dunder(v, s::__iter__) {
                    if !m.is_none() {
                        let r = self.call_dunder(v, s::__iter__, &[])?.unwrap_or(Val::None);
                        let ok = match &r { Val::Iter(_) | Val::Gen(_) => true, r => self.has_method(r, s::__next__) };
                        if !ok { let t = self.type_name(&r); return self.type_err(format!("iter() returned non-iterator of type '{t}'")) }
                        return Ok(r);
                    }
                } else if let Load::Val(b @ (Val::Dict(_) | Val::List(_) | Val::Tuple(_) | Val::Str(_) | Val::Set(_) | Val::Bytes(_))) = &i.load { let b = b.clone(); return self.iter(&b) }
                else if self.dunder(v, s::__getitem__).is_some() { return Ok(Val::iter(It::Index(v.clone(), 0))) }
                else if let Load::Val(b) = &i.load { let b = b.clone(); return self.iter(&b) }
                let t = self.type_name(v);
                return self.type_err(format!("'{t}' object is not iterable"));
            }
            Val::Class(_) if self.dunder(v, s::__iter__).is_some() => return Ok(self.call_dunder(v, s::__iter__, &[])?.unwrap_or(Val::None)),
            Val::Class(_) if self.dunder(v, s::__getitem__).is_some() => Val::iter(It::Index(v.clone(), 0)),
            Val::Other(o) => match &o.o {
                Other::Deque(d, _) => Val::iter(It::Deque(o.clone(), 0, d.borrow().len())),
                Other::ByteArray(_) => Val::iter(It::ByteArray(o.clone(), 0)),
                Other::Memory(_) => { let Some(b) = self.bytes_of(v) else { return self.value_err("operation forbidden on released memoryview object") }; return self.iter(&Val::bytes(b)) }
                Other::View(k, d) => { let n = d.d.borrow().live; Val::iter(It::Dict(d.clone(), 0, *k, n, n)) }
                Other::Proxy(d) => { let d = d.clone(); return self.iter(&d) }
                Other::StringIO(_) | Other::BytesIO(_) | Other::File(_) | Other::Stream(0 | 3) => Val::iter(It::Lines(o.clone())),
                Other::Nd(_) => return crate::nd::iter(self, v),
                _ => { let t = self.type_name(v); return self.type_err(format!("'{t}' object is not iterable")) }
            },
            _ => { let t = self.type_name(v); return self.type_err(format!("'{t}' object is not iterable")) }
        })
    }

    /// The next item, or `None` at the end (`self.retval` has a generator's return value).
    pub fn next(&mut self, it: &Val) -> R<Option<Val>> {
        match self.next_raw(it) { Err(e) if self.is_exc(&e, s::StopIteration) => { self.st.retval = self.stop_value(&e); Ok(None) } r => r }
    }
    pub fn next_raw(&mut self, it: &Val) -> R<Option<Val>> {
        match it {
            Val::Gen(g) => { let g = g.clone(); self.resume(&g, Ok(Val::None)) }
            Val::Iter(i) => { let r = self.iter_step(i); if let Ok(None) = r { self.st.retval = Val::None; if !matches!(i.k.try_borrow().as_deref(), Ok(It::Tee(..) | It::Call(..))) { if let Ok(mut k) = i.k.try_borrow_mut() { let old = std::mem::replace(&mut *k, It::Done); drop(k); drop(old) } } } r }
            Val::Inst(_) => match self.call_dunder(it, s::__next__, &[])? { Some(v) => Ok(Some(v)), None => { let t = self.type_name(it); self.type_err(format!("'{t}' object is not an iterator")) } },
            Val::Other(o) if matches!(o.o, Other::File(_) | Other::StringIO(_) | Other::BytesIO(_) | Other::Stream(0 | 3)) => { let o = o.clone(); crate::types::next_line(self, &o) }
            _ => { let t = self.type_name(it); self.type_err(format!("'{t}' object is not an iterator")) }
        }
    }
    /// The next item of a native iterator that needs no user code (`None`: use `next`).
    /// At the end it leaves the iterator for `next` to finish.
    pub fn quick(&mut self, v: &Val) -> Option<Option<Val>> {
        let Val::Iter(i) = v else { return None };
        let mut k = i.k.try_borrow_mut().ok()?;
        Some(match &mut *k {
            It::List(l, p) => { let v = l.v.borrow().get(*p).cloned(); *p += v.is_some() as usize; v }
            It::Tuple(t, p) => { let v = t.get(*p).cloned(); *p += v.is_some() as usize; v }
            It::Range(c, st, left) => if *left <= 0 { None } else { let v = *c; *left -= 1; *c = c.wrapping_add(*st); Some(Val::Int(v)) },
            It::Str(t, p) => { let c = t.s[*p..].chars().next(); if let Some(c) = c { *p += c.len_utf8() } drop(k); c.map(|c| self.chr(c)) }
            It::ListRev(l, p) => if *p == 0 { None } else { *p -= 1; l.v.borrow().get(*p).cloned() },
            It::Bytes(b, p) => { let v = b.get(*p).map(|b| Val::Int(*b as i64)); *p += v.is_some() as usize; v }
            It::ByteArray(o, p) => { let v = if let Other::ByteArray(b) = &o.o { b.borrow().get(*p).map(|b| Val::Int(*b as i64)) } else { None }; *p += v.is_some() as usize; v }
            It::Set(x, p, n) => { let t = x.t.borrow(); if t.used != *n { return None } t.next(*p).map(|j| { *p = j + 1; t.t[j].1.clone() }) }
            It::Deque(o, p, n) => { let Other::Deque(d, _) = &o.o else { return None }; let d = d.borrow(); if d.len() != *n { return None } let v = d.get(*p).cloned(); *p += v.is_some() as usize; v }
            It::Dict(d, p, kind, n, left) => {
                let t = d.d.borrow();
                if t.live != *n { return None }
                let j = t.next(*p);
                if j.is_some() && *left == 0 { return None }
                j.map(|j| { *p = j + 1; *left -= 1; let e = &t.e[j]; match kind { Bt::Keys => e.k.clone(), Bt::Values => e.v.clone(), _ => Val::tuple(vec![e.k.clone(), e.v.clone()]) } })
            }
            _ => return None,
        })
    }
    fn is_quick(v: &Val) -> bool {
        let Val::Iter(i) = v else { return false };
        i.k.try_borrow().is_ok_and(|k| match &*k { It::List(..) | It::Tuple(..) | It::Range(..) | It::Str(..) | It::ListRev(..) | It::Bytes(..) | It::ByteArray(..) => true, It::Dict(d, p, _, n, left) => { let t = d.d.borrow(); t.live == *n && (*left > 0 || t.next(*p).is_none()) } It::Set(x, _, n) => x.t.borrow().used == *n, It::Deque(o, _, n) => matches!(&o.o, Other::Deque(d, _) if d.borrow().len() == *n), _ => false })
    }
    /// `pair` would give a pair, without a change before it is sure of that.
    pub fn pair_ready(&self, i: &Rc<IterObj>) -> bool {
        i.k.try_borrow().is_ok_and(|k| match &*k { It::Dict(..) | It::List(..) | It::Tuple(..) => true, It::Enumerate(x, n) => *n < i64::MAX && Self::is_quick(x), It::Zip(x, false) => x.len() == 2 && x.iter().all(Self::is_quick), _ => false })
    }
    /// The next pair of `items()`, `enumerate` or a `zip` of two, without its tuple.
    pub fn pair(&mut self, i: &Rc<IterObj>) -> Pair {
        let Ok(mut k) = i.k.try_borrow_mut() else { return Pair::Slow };
        match &mut *k {
            It::Dict(d, p, Bt::Items, n, left) => {
                let t = d.d.borrow();
                if t.live != *n || *left == 0 { return Pair::Slow }
                match t.next(*p) { Some(j) => { *p = j + 1; *left -= 1; let e = &t.e[j]; Pair::Two(e.k.clone(), e.v.clone()) } None => Pair::Slow }
            }
            It::List(l, p) => match l.v.borrow().get(*p) { Some(Val::Tuple(t)) if t.len() == 2 => { *p += 1; Pair::Two(t[0].clone(), t[1].clone()) } _ => Pair::Slow },
            It::Tuple(l, p) => match l.get(*p) { Some(Val::Tuple(t)) if t.len() == 2 => { *p += 1; Pair::Two(t[0].clone(), t[1].clone()) } _ => Pair::Slow },
            // (the last number of an i64: `step` goes on with big ones)
            It::Enumerate(it, n) if *n < i64::MAX => match self.quick(it) {
                Some(Some(v)) => { let at = *n; *n += 1; self.st.fuel -= 1; Pair::Two(Val::Int(at), v) }
                _ => Pair::Slow,
            },
            It::Zip(its, false) if its.len() == 2 && Self::is_quick(&its[0]) && Self::is_quick(&its[1]) => {
                let Some(Some(a)) = self.quick(&its[0]) else { return Pair::Slow };
                self.st.fuel -= 1;
                if let Some(Some(b)) = self.quick(&its[1]) { return Pair::Two(a, b) }
                // the second one is at its end: the first item is lost, as in CPython
                let old = std::mem::replace(&mut *k, It::Done);
                drop(k);
                if let It::Zip(its, _) = &old { if let Val::Iter(j) = &its[1] { if let Ok(mut x) = j.k.try_borrow_mut() { let was = std::mem::replace(&mut *x, It::Done); drop(x); drop(was) } } }
                self.st.retval = Val::None;
                Pair::End
            }
            _ => Pair::Slow,
        }
    }
    fn iter_step(&mut self, i: &Rc<IterObj>) -> R<Option<Val>> {
        // native sources first: no user code runs while the state is borrowed
        enum Go { V(Option<Val>), Changed(&'static str), Slow }
        let go = {
            let Ok(mut k) = i.k.try_borrow_mut() else { return self.value_err("iterator already executing") };
            match &mut *k {
                It::Done => Go::V(None),
                It::List(l, p) => { let v = l.v.borrow().get(*p).cloned(); *p += 1; Go::V(v) }
                It::ListRev(l, p) => { let v = if *p == 0 { None } else { *p -= 1; l.v.borrow().get(*p).cloned() }; Go::V(v) }
                It::Tuple(t, p) => { let v = t.get(*p).cloned(); *p += 1; Go::V(v) }
                It::Str(t, p) => { let c = t.s[*p..].chars().next(); if let Some(c) = c { *p += c.len_utf8() } drop(k); return Ok(c.map(|c| self.chr(c))) }
                It::Bytes(b, p) => { let v = b.get(*p).map(|b| Val::Int(*b as i64)); *p += 1; Go::V(v) }
                It::ByteArray(o, p) => { let v = if let Other::ByteArray(b) = &o.o { b.borrow().get(*p).map(|b| Val::Int(*b as i64)) } else { None }; *p += 1; Go::V(v) }
                It::Range(c, st, left) => if *left <= 0 { Go::V(None) } else { let v = *c; *left -= 1; *c = c.wrapping_add(*st); Go::V(Some(Val::Int(v))) },
                It::Dict(d, p, kind, n, left) => {
                    let t = d.d.borrow();
                    if t.live != *n { Go::Changed("dictionary changed size during iteration") } else {
                        match t.next(*p) { Some(_) if *left == 0 => Go::Changed("dictionary keys changed during iteration"), Some(j) => { *p = j + 1; *left -= 1; let e = &t.e[j]; Go::V(Some(match kind { Bt::Keys => e.k.clone(), Bt::Values => e.v.clone(), _ => Val::tuple(vec![e.k.clone(), e.v.clone()]) })) } None => Go::V(None) }
                    }
                }
                It::DictRev(d, _, _, n) if d.d.borrow().live != *n => Go::Changed("dictionary changed size during iteration"),
                It::DictRev(d, p, kind, _) => {
                    let t = d.d.borrow();
                    let mut r = None;
                    while *p > 0 { *p -= 1; if let Some(e) = t.e.get(*p) { if !e.k.unbound() { r = Some(match kind { Bt::Keys => e.k.clone(), Bt::Values => e.v.clone(), _ => Val::tuple(vec![e.k.clone(), e.v.clone()]) }); break } } }
                    Go::V(r)
                }
                It::Set(x, p, n) => { let t = x.t.borrow(); if t.used != *n { Go::Changed("Set changed size during iteration") } else { match t.next(*p) { Some(j) => { *p = j + 1; Go::V(Some(t.t[j].1.clone())) } None => Go::V(None) } } }
                It::Deque(o, p, n) => if let Other::Deque(d, _) = &o.o { let d = d.borrow(); if d.len() != *n { Go::Changed("deque mutated during iteration") } else { let v = d.get(*p).cloned(); *p += 1; Go::V(v) } } else { Go::V(None) },
                It::DequeRev(o, p, n) => if let Other::Deque(d, _) = &o.o { let d = d.borrow(); if *p == 0 { Go::V(None) } else if d.len() != *n { Go::Changed("deque mutated during iteration") } else { *p -= 1; Go::V(d.get(*p).cloned()) } } else { Go::V(None) },
                It::Vals(v) => Go::V(v.next()),
                It::Enumerate(..) | It::Zip(..) => { drop(k); match self.pair(i) { Pair::Two(a, b) => return Ok(Some(Val::tuple(vec![a, b]))), Pair::End => Go::V(None), Pair::Slow => Go::Slow } }
                It::Repeat(v, n) => if *n == 0 { Go::V(None) } else { if *n > 0 { *n -= 1 } Go::V(Some(v.clone())) },
                // `filter(None, list)`: the truth of plain items needs no user code
                It::Filter(f, Val::Iter(src)) if f.is_none() => {
                    let mut found = None;
                    if let Ok(mut inner) = src.k.try_borrow_mut() {
                        if let It::List(l, p) = &mut *inner {
                            let items = l.v.borrow();
                            while let Some(x) = items.get(*p) {
                                let keep = match x { Val::Int(n) => *n != 0, Val::Str(t) => !t.s.is_empty(), Val::None => false, Val::Bool(b) => b.get(), _ => break };
                                *p += 1;
                                self.tick(1)?;
                                if keep { self.tick(1)?; found = Some(x.clone()); break }
                            }
                        }
                    }
                    match found { Some(v) => Go::V(Some(v)), None => Go::Slow }
                }
                It::Tee(t, p) => { let j = *p - t.base.get(); if let Some(v) = t.buf.borrow().get(j).cloned() { *p += 1; Go::V(Some(v)) } else { Go::Slow } }
                // itertools whose sources run no user code: stepped in place
                It::Count(c, st) => match (&*c, &*st) {
                    (Val::Int(a), Val::Int(b)) => match a.checked_add(*b) { Some(n) => { let v = Val::Int(*a); *c = Val::Int(n); self.tick(1)?; Go::V(Some(v)) } None => Go::Slow },
                    _ => Go::Slow,
                },
                It::Chain(_, Some(cur)) => match self.quick(cur) { Some(Some(v)) => { self.tick(1)?; Go::V(Some(v)) } _ => Go::Slow },
                // (a long skip takes the slow path, which looks at the budget for each item)
                It::ISlice(src, at, next, stop, step) if (*stop < 0 || *next < *stop) && *next - *at <= 64 => {
                    let mut ok = true;
                    while *at < *next { if let Some(Some(_)) = self.quick(src) { *at += 1; self.tick(1)? } else { ok = false; break } }
                    if !ok { Go::Slow } else { match self.quick(src) { Some(Some(v)) => { *at += 1; *next = next.saturating_add(*step); self.tick(1)?; Go::V(Some(v)) } _ => Go::Slow } }
                }
                It::Cycle(src, seen, at) => if src.unbound() {
                    if seen.is_empty() { Go::V(None) } else { let v = seen[*at % seen.len()].clone(); *at = (*at + 1) % seen.len(); self.tick(1)?; Go::V(Some(v)) }
                } else { match self.quick(src) { Some(Some(v)) => { seen.push(v.clone()); self.tick(1)?; Go::V(Some(v)) } _ => Go::Slow } },
                It::Product(pools, idx, st) => {
                    let mut go = true;
                    if *st == 0 { if pools.iter().any(|p| p.is_empty()) { go = false } } else {
                        let mut j = pools.len();
                        loop { if j == 0 { go = false; break } j -= 1; idx[j] += 1; if idx[j] < pools[j].len() { break } idx[j] = 0 }
                    }
                    if !go { Go::V(None) } else {
                        self.room(pools.len() * 16)?;
                        self.tick(1 + pools.len() as u64)?;
                        *st = 1;
                        Go::V(Some(Val::tuple(pools.iter().zip(idx.iter()).map(|(p, k)| p[*k].clone()).collect())))
                    }
                }
                It::Perms(pool, idx, cyc, r, st) => {
                    let (n, r) = (pool.len(), *r);
                    let mut go = true;
                    if *st == 0 { if r > n { go = false } } else {
                        let mut j = r;
                        loop {
                            if j == 0 { go = false; break }
                            j -= 1;
                            cyc[j] -= 1;
                            if cyc[j] == 0 { self.tick(((n - j) / 8) as u64)?; let x = idx.remove(j); idx.push(x); cyc[j] = n - j } else { let k = cyc[j]; idx.swap(j, n - k); break }
                        }
                    }
                    if !go { Go::V(None) } else {
                        self.room(r * 16)?;
                        self.tick(1 + r as u64)?;
                        *st = 1;
                        Go::V(Some(Val::tuple(idx[..r].iter().map(|k| pool[*k].clone()).collect())))
                    }
                }
                It::Combs(pool, idx, st, rep) => {
                    let (n, r, rep) = (pool.len(), idx.len(), *rep);
                    let mut go = true;
                    if *st == 0 { if if rep { n == 0 && r > 0 } else { r > n } { go = false } } else {
                        let mut j = r;
                        loop {
                            if j == 0 { go = false; break }
                            j -= 1;
                            if rep { if idx[j] != n - 1 { let k = idx[j] + 1; for x in &mut idx[j..] { *x = k } break } }
                            else if idx[j] != j + n - r { idx[j] += 1; for k in j + 1..r { idx[k] = idx[k - 1] + 1 } break }
                        }
                    }
                    if !go { Go::V(None) } else {
                        self.room(r * 16)?;
                        self.tick(1 + r as u64)?;
                        *st = 1;
                        Go::V(Some(Val::tuple(idx.iter().map(|k| pool[*k].clone()).collect())))
                    }
                }
                _ => Go::Slow,
            }
        };
        match go { Go::V(v) => Ok(v), Go::Changed(m) => self.err(s::RuntimeError, m), Go::Slow => self.nested(|vm| crate::iters::step(vm, i)) }
    }

    /// Every item of an iterable.
    pub fn collect(&mut self, v: &Val) -> R<Vec<Val>> {
        match v {
            Val::List(l) => { let n = l.v.borrow().len(); self.room(n * 16)?; return Ok(l.v.borrow().clone()) }
            Val::Tuple(t) => { self.room(t.len() * 16)?; return Ok(t.v.clone()) }
            Val::Str(t) => { let n = t.len(); self.room(n * 16)?; self.tick(n as u64)?; return Ok(t.s.chars().map(|c| self.chr(c)).collect()) }
            Val::Range(r) => { let n = r.len(); self.room(crate::val::us(n).saturating_mul(16))?; self.tick(n as u64 / 4)?; return Ok((0..n).map(|i| Val::Int(r.at(i))).collect()) }
            _ => if let Some(out) = self.collect_bulk(v)? { return Ok(out) }
        }
        let it = self.iter(v)?;
        let mut out = vec![];
        while let Some(x) = self.next(&it)? { self.tick(1)?; out.push(x) }
        Ok(out)
    }
    /// The items of a dict, a set, a dict view or a native iterator, copied
    /// in one pass. No user code runs here, so nothing can change under it.
    /// A step of an iterator costs one tick, an item of a container one more.
    fn collect_bulk(&mut self, v: &Val) -> R<Option<Vec<Val>>> {
        Ok(Some(match v {
            Val::Dict(d) => self.dict_column(d, Bt::Keys)?,
            Val::Set(x) => {
                let n = x.t.borrow().used;
                self.room(n * 16)?;
                self.tick(n as u64)?;
                x.t.borrow().iter().map(|e| e.1.clone()).collect()
            }
            Val::Other(o) => match &o.o { Other::View(kind, d) => self.dict_column(d, *kind)?, _ => return Ok(None) },
            Val::Iter(i) => {
                let n = {
                    let Ok(k) = i.k.try_borrow() else { return Ok(None) };
                    match &*k {
                        It::List(l, p) => l.v.borrow().len().saturating_sub(*p),
                        It::ListRev(l, p) => if *p <= l.v.borrow().len() { *p } else { return Ok(None) },
                        It::Tuple(t, p) => t.len().saturating_sub(*p),
                        It::Range(_, _, left) => crate::val::us((*left).max(0)),
                        _ => return Ok(None),
                    }
                };
                self.room(n.saturating_mul(16))?;
                self.tick(n as u64)?;
                let Ok(mut k) = i.k.try_borrow_mut() else { return Ok(None) };
                let used = std::mem::replace(&mut *k, It::Done);
                drop(k);
                match &used {
                    It::List(l, p) => l.v.borrow().get(*p..).map(|a| a.to_vec()).unwrap_or_default(),
                    It::ListRev(l, p) => l.v.borrow().get(..*p).map(|a| a.iter().rev().cloned().collect()).unwrap_or_default(),
                    It::Tuple(t, p) => t.v.get(*p..).map(|a| a.to_vec()).unwrap_or_default(),
                    It::Range(c, st, left) => (0..(*left).max(0)).map(|j| Val::Int(c.wrapping_add(st.wrapping_mul(j)))).collect(),
                    _ => vec![],
                }
            }
            _ => return Ok(None),
        }))
    }
    /// The keys, values or items of a dict.
    fn dict_column(&mut self, d: &Rc<DictObj>, kind: Bt) -> R<Vec<Val>> {
        let n = d.d.borrow().live;
        self.room(n * if matches!(kind, Bt::Items) { 56 } else { 16 })?;
        self.tick(n as u64)?;
        let t = d.d.borrow();
        Ok(match kind {
            Bt::Keys => t.iter().map(|e| e.k.clone()).collect(),
            Bt::Values => t.iter().map(|e| e.v.clone()).collect(),
            _ => t.iter().map(|e| Val::tuple(vec![e.k.clone(), e.v.clone()])).collect(),
        })
    }
    pub fn unpack(&mut self, v: &Val, n: usize) -> R<Vec<Val>> {
        if let Val::List(_) | Val::Tuple(_) | Val::Dict(_) = v {
            let got = self.len(v)?;
            if got != n {
                if got < n { return self.value_err(format!("not enough values to unpack (expected {n}, got {got})")) }
                return self.value_err(format!("too many values to unpack (expected {n})"));
            }
            return self.collect(v);
        }
        if !self.is_iterable(v) { let t = self.type_name(v); return self.type_err(format!("cannot unpack non-iterable {t} object")) }
        let it = self.iter(v)?;
        let mut out = vec![];
        while out.len() < n { match self.next(&it)? { Some(x) => out.push(x), None => { let got = out.len(); return self.value_err(format!("not enough values to unpack (expected {n}, got {got})")) } } }
        if self.next(&it)?.is_some() { return self.value_err(format!("too many values to unpack (expected {n})")) }
        Ok(out)
    }
    pub fn collect_unpack(&mut self, v: &Val) -> R<Vec<Val>> {
        if !self.is_iterable(v) { let t = self.type_name(v); return self.type_err(format!("cannot unpack non-iterable {t} object")) }
        self.collect(v)
    }
}
/// Whether stepping this iterator runs no Python code.
#[cfg(feature = "jit")]
pub fn calm(v: &Val, deep: u32) -> bool {
    let Val::Iter(i) = v else { return false };
    let Ok(k) = i.k.try_borrow() else { return false };
    if deep > 4 { return false }
    let on = |v: &Val| calm(v, deep + 1);
    let number = |v: &Val| matches!(v, Val::Int(_) | Val::Float(_) | Val::Big(_));
    match &*k {
        It::Done | It::List(..) | It::ListRev(..) | It::Tuple(..) | It::Str(..) | It::Bytes(..) | It::ByteArray(..) | It::Range(..) | It::Dict(..) | It::DictRev(..) | It::Set(..) | It::Deque(..) | It::DequeRev(..) | It::Vals(..) | It::Repeat(..) | It::Product(..) | It::Perms(..) | It::Combs(..) => true,
        It::Enumerate(x, _) | It::EnumBig(x, _) | It::ISlice(x, ..) | It::Pairwise(x, _) => on(x),
        It::Zip(xs, _) | It::ZipLongest(xs, _) => xs.len() <= 8 && xs.iter().all(on),
        It::Count(a, b) => number(a) && number(b),
        It::Cycle(x, ..) => x.unbound() || on(x),
        It::Chain(x, now) => {
            let whole = |v: &Val| matches!(v, Val::List(_) | Val::Tuple(_) | Val::Str(_) | Val::Range(_) | Val::Set(_) | Val::Bytes(_)) || on(v);
            now.as_ref().is_none_or(on) && matches!(x, Val::Iter(s) if match s.k.try_borrow().as_deref() { Ok(It::Tuple(t, p)) => t.len() <= p + 8 && t.iter().skip(*p).all(whole), Ok(It::Vals(v)) => v.len() <= 8 && v.as_slice().iter().all(whole), _ => false })
        }
        _ => false,
    }
}
/// Whether each item of this iterator is a tuple of two.
#[cfg(feature = "jit")]
pub fn gives_pairs(i: &Rc<IterObj>) -> bool {
    i.k.try_borrow().is_ok_and(|k| match &*k { It::Enumerate(..) | It::EnumBig(..) | It::Pairwise(..) => true, It::Zip(xs, _) | It::ZipLongest(xs, _) => xs.len() == 2, It::Product(p, ..) => p.len() == 2, It::Combs(_, n, ..) => n.len() == 2, _ => false })
}
/// A comparison (`op`: its number) of numbers, texts and None: 0, 1, or 2 for anything else.
#[cfg(feature = "jit")]
pub fn plain_order(op: u64, a: &Val, b: &Val) -> u64 {
    let op = match op { 0 => CmpOp::Lt, 1 => CmpOp::Le, 2 => CmpOp::Gt, 3 => CmpOp::Ge, 4 => CmpOp::Eq, 5 => CmpOp::Ne, _ => return 2 };
    let eq = matches!(op, CmpOp::Eq | CmpOp::Ne);
    let number = |v: &Val| matches!(v, Val::Int(_) | Val::Float(_) | Val::Bool(_) | Val::Big(_));
    let r = match (a, b) {
        (Val::Int(x), Val::Int(y)) => ord_ok(op, x.cmp(y)),
        (Val::Str(x), Val::Str(y)) if x.brief(y) => ord_ok(op, x.s.cmp(&y.s)),
        (Val::Str(_), Val::Str(_)) => return 2,
        _ if number(a) && number(b) => { let (Some(x), Some(y)) = (a.num(), b.num()) else { return 2 }; if eq { num_eq(&x, &y) == (op == CmpOp::Eq) } else { num_cmp(&x, &y).is_some_and(|o| ord_ok(op, o)) } }
        (Val::None, Val::None) if eq => op == CmpOp::Eq,
        _ if eq && [a, b].iter().all(|v| number(v) || matches!(v, Val::Str(_) | Val::None)) => op == CmpOp::Ne,
        _ => return 2,
    };
    r as u64
}
fn x_is_named(v: &Val) -> bool { match v { Val::Dict(d) => d.isdefault, Val::Other(o) => matches!(o.o, Other::Deque(..) | Other::ByteArray(_)), _ => false } }
pub fn float_divmod(x: f64, y: f64) -> (f64, f64) {
    let mut m = x % y;
    let mut d = (x - m) / y;
    if m != 0.0 { if (y < 0.0) != (m < 0.0) { m += y; d -= 1.0 } } else { m = 0f64.copysign(y) }
    let q = if d != 0.0 { let f = d.floor(); if d - f > 0.5 { f + 1.0 } else { f } } else { 0f64.copysign(x / y) };
    (q, m)
}
