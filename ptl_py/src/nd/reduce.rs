//! Reductions, cumulative operations, sorting and counting.
use super::*;
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq)]
pub enum Red { Sum, Prod, Mean, Var, Std, Min, Max, ArgMin, ArgMax, Any, All, CountNonzero, Median, Ptp }

impl Red {
    /// The name numpy uses in the "no identity" message.
    fn ufunc(self) -> &'static str { match self { Red::Min => "minimum", Red::Max | Red::Ptp => "maximum", _ => "add" } }
}

/// The elements regrouped so that each output is one run of `inner` consecutive values.
pub struct Lanes { pub data: Data, pub outer: usize, pub inner: usize, pub chunk: usize, pub shape: Vec<usize>, pub kept: Vec<usize> }

pub fn lanes(vm: &mut Vm, a: &Nd, axes: Option<&[usize]>) -> R<Lanes> {
    let nd = a.ndim();
    let reduced: Vec<bool> = (0..nd).map(|d| axes.is_none_or(|x| x.contains(&d))).collect();
    // numpy walks memory, so reduced axes are taken from the widest stride to the narrowest
    let mut order: Vec<usize> = (0..nd).collect();
    order.sort_by_key(|&d| std::cmp::Reverse(a.strides[d].unsigned_abs()));
    let mut chunk = 1;
    for &d in order.iter().rev() {
        if reduced[d] { chunk *= a.shape[d].max(1) } else if a.shape[d] > 1 { break }
    }
    let kept: Vec<usize> = (0..nd).filter(|&d| !reduced[d]).collect();
    let mut perm = kept.clone();
    perm.extend(order.iter().copied().filter(|&d| reduced[d]));
    let v = a.view_of(perm.iter().map(|&d| a.shape[d]).collect(), perm.iter().map(|&d| a.strides[d]).collect(), a.offset);
    let inner = (0..nd).filter(|&d| reduced[d]).map(|d| a.shape[d]).product();
    let outer = kept.iter().map(|&d| a.shape[d]).product();
    budget(vm, a.dt, a.size())?;
    let shape = a.shape.iter().enumerate().map(|(d, &n)| if reduced[d] { 1 } else { n }).collect();
    Ok(Lanes { data: v.data(vm)?, outer, inner, chunk, shape, kept })
}
impl Lanes {
    /// The result shape, with or without the reduced axes.
    pub fn out_shape(&self, keepdims: bool) -> Vec<usize> { if keepdims { self.shape.clone() } else { self.kept.iter().map(|&d| self.shape[d]).collect() } }
}

pub trait Num1: Copy { const NEG: Self; const ZERO: Self; fn plus(self, o: Self) -> Self; }
impl Num1 for f64 { const NEG: f64 = -0.0; const ZERO: f64 = 0.0; #[inline] fn plus(self, o: f64) -> f64 { self + o } }
impl Num1 for f32 { const NEG: f32 = -0.0; const ZERO: f32 = 0.0; #[inline] fn plus(self, o: f32) -> f32 { self + o } }

/// numpy's pairwise summation.
pub fn pairwise<T: Num1>(v: &[T]) -> T {
    let n = v.len();
    if n == 0 { return T::ZERO }
    if n < 8 { return v.iter().fold(T::NEG, |s, &x| s.plus(x)) }
    if n <= 128 {
        let mut r = [v[0], v[1], v[2], v[3], v[4], v[5], v[6], v[7]];
        let mut i = 8;
        while i < n - n % 8 { for j in 0..8 { r[j] = r[j].plus(v[i + j]) } i += 8 }
        let mut res = r[0].plus(r[1]).plus(r[2].plus(r[3])).plus(r[4].plus(r[5]).plus(r[6].plus(r[7])));
        while i < n { res = res.plus(v[i]); i += 1 }
        return res;
    }
    let mut n2 = n / 2;
    n2 -= n2 % 8;
    pairwise(&v[..n2]).plus(pairwise(&v[n2..]))
}
/// Sum a lane the way numpy's iterator feeds it to the inner loop.
pub fn lane_sum<T: Num1>(v: &[T], chunk: usize) -> T {
    if v.is_empty() { return T::ZERO }
    if chunk >= v.len() { return pairwise(v) }
    let mut it = v.chunks(chunk.max(1));
    let first = it.next().map_or(T::NEG, pairwise);
    it.fold(first, |s, c| s.plus(pairwise(c)))
}

fn int_sum_dtype(d: Dt) -> Dt { match d.kind() { Kind::B | Kind::I => Dt::I64, Kind::U => Dt::U64, _ => d } }

fn zero_size<T>(vm: &mut Vm, op: Red) -> R<T> {
    match op {
        Red::ArgMax => vm.value_err("attempt to get argmax of an empty sequence"),
        Red::ArgMin => vm.value_err("attempt to get argmin of an empty sequence"),
        _ => vm.value_err(format!("zero-size array to reduction operation {} which has no identity", op.ufunc())),
    }
}

/// Is `x` a better extreme than `best`? NaN wins and then stays.
#[inline]
fn beats<T: PartialOrd + Copy>(x: T, best: T, max: bool) -> bool {
    #[allow(clippy::eq_op)]
    if x != x { return best == best }
    if max { x > best } else { x < best }
}
fn arg_ext<T: PartialOrd + Copy>(v: &[T], max: bool) -> usize {
    let mut b = 0;
    for (i, &x) in v.iter().enumerate().skip(1) { if beats(x, v[b], max) { b = i } }
    b
}
/// Index of the extreme element of each lane.
fn arg_lanes(data: &Data, inner: usize, outer: usize, max: bool) -> Vec<usize> {
    macro_rules! go { ($v:ident) => { (0..outer).map(|k| arg_ext(&$v[k * inner..(k + 1) * inner], max)).collect() } }
    match data {
        Data::Bool(v) => go!(v), Data::I8(v) => go!(v), Data::I16(v) => go!(v), Data::I32(v) => go!(v), Data::I64(v) => go!(v), Data::U8(v) => go!(v), Data::U16(v) => go!(v), Data::U32(v) => go!(v), Data::U64(v) => go!(v),
        Data::F32(v) => go!(v), Data::F64(v) => go!(v), Data::Str(v) => (0..outer).map(|k| arg_ext(&v[k * inner..(k + 1) * inner].iter().map(|x| &**x).collect::<Vec<&str>>(), max)).collect(),
        Data::C128(v) => (0..outer).map(|k| arg_ext(&v[k * inner..(k + 1) * inner], max)).collect(),
        Data::Obj(_) => vec![0; outer],
    }
}

fn floats(vm: &mut Vm, data: Data, dt: Dt) -> R<Vec<f64>> {
    let n = data.len();
    vm.room(n * 8)?;
    if matches!(dt, Dt::Obj) { let Data::Obj(v) = &data else { return Ok(vec![]) }; let mut o = Vec::with_capacity(v.len()); for x in v { o.push(vm.to_f64(x)?) } return Ok(o) }
    Ok(Nd::new(dt, vec![n], data).f(vm)?)
}
fn as_type(vm: &mut Vm, data: Data, from: Dt, to: Dt) -> R<Data> { if from == to { Ok(data) } else { let n = data.len(); Nd::new(from, vec![n], data).converted(vm, to) } }

fn obj_reduce(vm: &mut Vm, op: Red, l: &Lanes, ddof: f64) -> R<Vec<Val>> {
    vm.nested(|vm| obj_lanes(vm, op, l, ddof))
}
fn obj_lanes(vm: &mut Vm, op: Red, l: &Lanes, ddof: f64) -> R<Vec<Val>> {
    let Data::Obj(v) = &l.data else { return Ok(vec![]) };
    let mut out = Vec::with_capacity(l.outer);
    for k in 0..l.outer {
        let lane = &v[k * l.inner..(k + 1) * l.inner];
        vm.tick(lane.len() as u64 + 1)?;
        let mut acc = match lane.first() { Some(x) => x.clone(), None => match op { Red::Sum => Val::Int(0), Red::Prod => Val::Int(1), _ => return zero_size(vm, op) } };
        match op {
            Red::Sum | Red::Prod | Red::Mean | Red::Var | Red::Std => {
                let o = if op == Red::Prod { BinOp::Mul } else { BinOp::Add };
                for x in lane.iter().skip(1) { acc = vm.binop(o, &acc, x, false)? }
                if op != Red::Sum && op != Red::Prod {
                    let n = Val::Int(lane.len() as i64);
                    let mean = vm.binop(BinOp::Div, &acc, &n, false)?;
                    acc = mean.clone();
                    if op != Red::Mean {
                        let mut s = Val::Int(0);
                        for x in lane { let d = vm.binop(BinOp::Sub, x, &mean, false)?; let q = vm.binop(BinOp::Mul, &d, &d, false)?; s = vm.binop(BinOp::Add, &s, &q, false)? }
                        let n = Val::float(lane.len() as f64 - ddof);
                        acc = vm.binop(BinOp::Div, &s, &n, false)?;
                        if op == Red::Std { acc = Val::float(vm.to_f64(&acc)?.sqrt()) }
                    }
                }
            }
            Red::Min | Red::Max => { let c = if op == Red::Min { CmpOp::Lt } else { CmpOp::Gt }; for x in lane.iter().skip(1) { let r = vm.compare(c, x, &acc)?; if vm.truth(&r)? { acc = x.clone() } } }
            _ => return vm.type_err("operation is not supported for object arrays"),
        }
        out.push(acc);
    }
    Ok(out)
}

/// Elements a repeating view may have before it is reduced piece by piece.
const PIECE: usize = 1 << 20;

/// Reduce a large broadcast view in pieces along reduced axis `d`, so that no copy of it is made.
fn in_pieces(vm: &mut Vm, op: Red, a: &Nd, axes: Option<&[usize]>, d: usize, keepdims: bool, dtype: Option<Dt>) -> R<Nd> {
    let (part, join) = match op {
        Red::Prod => (Red::Prod, ufunc::Bin::Mul), Red::Min => (Red::Min, ufunc::Bin::Min), Red::Max => (Red::Max, ufunc::Bin::Max),
        Red::Any => (Red::Any, ufunc::Bin::LogicalOr), Red::All => (Red::All, ufunc::Bin::LogicalAnd),
        Red::Mean => (Red::Sum, ufunc::Bin::Add), other => (other, ufunc::Bin::Add),
    };
    let into = match op {
        Red::Mean => Some(dtype.unwrap_or(match a.dt.kind() { Kind::B | Kind::I | Kind::U => Dt::F64, _ => a.dt })),
        Red::Sum | Red::Prod => dtype,
        _ => None,
    };
    let step = (a.shape[d] / a.size().div_ceil(PIECE)).max(1);
    let mut at = 0;
    let mut acc: Option<Nd> = None;
    while at < a.shape[d] {
        let len = step.min(a.shape[d] - at);
        let mut shape = a.shape.clone();
        shape[d] = len;
        let piece = a.view_of(shape, a.strides.clone(), (a.offset as isize + at as isize * a.strides[d]).max(0) as usize);
        vm.tick(1)?;
        let r = reduce(vm, part, &piece, axes, true, 0.0, into)?;
        acc = Some(match acc { None => r, Some(p) => ufunc::binary(vm, join, ufunc::Opnd::Arr(p), ufunc::Opnd::Arr(r))? });
        at += len;
    }
    let reduced = |i: usize| axes.is_none_or(|x| x.contains(&i));
    let Some(mut r) = acc else { return vm.value_err("nothing to reduce") };
    if op == Red::Mean {
        let n: usize = (0..a.ndim()).filter(|&i| reduced(i)).map(|i| a.shape[i]).product();
        r = ufunc::binary(vm, ufunc::Bin::Div, ufunc::Opnd::Arr(r), ufunc::Opnd::Weak(Kind::F, Val::float(n as f64)))?;
    }
    if keepdims { return Ok(r) }
    let shape: Vec<usize> = (0..a.ndim()).filter(|&i| !reduced(i)).map(|i| a.shape[i]).collect();
    let strides = c_strides(&shape);
    Ok(r.view_of(shape, strides, r.offset))
}

/// `a.sum(axis)` and friends. The result is an array (0-d for a full reduction).
pub fn reduce(vm: &mut Vm, op: Red, a: &Nd, axes: Option<&[usize]>, keepdims: bool, ddof: f64, dtype: Option<Dt>) -> R<Nd> {
    let joins = matches!(op, Red::Sum | Red::Prod | Red::Mean | Red::Min | Red::Max | Red::Any | Red::All | Red::CountNonzero);
    if joins && a.dt.numeric() && a.size() > PIECE && a.size() > a.buf.borrow().len() {
        let widest = (0..a.ndim()).filter(|&d| a.shape[d] > 1 && axes.is_none_or(|x| x.contains(&d))).max_by_key(|&d| a.shape[d]);
        if let Some(d) = widest { return in_pieces(vm, op, a, axes, d, keepdims, dtype) }
    }
    let l = lanes(vm, a, axes)?;
    let shape = l.out_shape(keepdims);
    let (inner, outer) = (l.inner, l.outer);
    budget(vm, Dt::F64, outer)?;
    if matches!(a.dt.kind(), Kind::S) && !matches!(op, Red::ArgMin | Red::ArgMax | Red::Any | Red::All | Red::CountNonzero) { return raise_np(vm, "_UFuncNoLoopError", &format!("ufunc '{}' did not contain a loop with signature matching types None", op.ufunc())) }
    if a.dt == Dt::Obj && !matches!(op, Red::Any | Red::All | Red::CountNonzero) {
        if matches!(op, Red::Median | Red::Ptp | Red::ArgMin | Red::ArgMax) {
            let f = floats(vm, l.data.clone(), Dt::Obj)?;
            let x = Nd::new(Dt::F64, vec![outer, inner], Data::F64(f));
            let r = reduce(vm, op, &x, Some(&[1]), false, ddof, dtype)?;
            return Ok(Nd::new(r.dt, shape, r.data(vm)?));
        }
        let v = obj_reduce(vm, op, &l, ddof)?;
        return Ok(Nd::new(Dt::Obj, shape, Data::Obj(v)));
    }
    if inner == 0 && outer > 0 && matches!(op, Red::Min | Red::Max | Red::ArgMin | Red::ArgMax | Red::Ptp) { return zero_size(vm, op) }
    let at = |v: &[usize], k: usize| k * inner + v[k];
    let (dt, data) = match op {
        Red::Any | Red::All => {
            let b = match as_type(vm, l.data, a.dt, Dt::Bool)? { Data::Bool(b) => b, _ => vec![] };
            let all = op == Red::All;
            (Dt::Bool, Data::Bool((0..outer).map(|k| { let s = &b[k * inner..(k + 1) * inner]; if all { s.iter().all(|x| *x) } else { s.iter().any(|x| *x) } }).collect()))
        }
        Red::CountNonzero => {
            let b = if a.dt == Dt::Obj { let Data::Obj(v) = &l.data else { return vm.type_err("bad object array") }; let mut o = vec![]; for x in v { o.push(vm.truth(x)?) } o } else { match as_type(vm, l.data, a.dt, Dt::Bool)? { Data::Bool(b) => b, _ => vec![] } };
            (Dt::I64, Data::I64((0..outer).map(|k| b[k * inner..(k + 1) * inner].iter().filter(|x| **x).count() as i64).collect()))
        }
        Red::ArgMin | Red::ArgMax => {
            let ix = arg_lanes(&l.data, inner, outer, op == Red::ArgMax);
            (Dt::I64, Data::I64(ix.into_iter().map(|x| x as i64).collect()))
        }
        Red::Min | Red::Max => {
            let ix = arg_lanes(&l.data, inner, outer, op == Red::Max);
            (a.dt, l.data.gather((0..outer).map(|k| at(&ix, k))))
        }
        Red::Ptp => {
            if a.dt == Dt::Bool { return vm.type_err("numpy boolean subtract, the `-` operator, is not supported, use the bitwise_xor, the `^` operator, or the logical_xor function instead.") }
            let hi = arg_lanes(&l.data, inner, outer, true);
            let lo = arg_lanes(&l.data, inner, outer, false);
            let h = Nd::new(a.dt, vec![outer], l.data.gather((0..outer).map(|k| at(&hi, k))));
            let w = Nd::new(a.dt, vec![outer], l.data.gather((0..outer).map(|k| at(&lo, k))));
            let r = ufunc::binary(vm, ufunc::Bin::Sub, ufunc::Opnd::Arr(h), ufunc::Opnd::Arr(w))?;
            (r.dt, r.data(vm)?)
        }
        Red::Sum | Red::Prod => {
            let out = dtype.unwrap_or_else(|| int_sum_dtype(a.dt));
            let prod = op == Red::Prod;
            match out.kind() {
                Kind::F if out == Dt::F32 => {
                    let Data::F32(v) = as_type(vm, l.data, a.dt, out)? else { return vm.type_err("bad data") };
                    (out, Data::F32((0..outer).map(|k| { let s = &v[k * inner..(k + 1) * inner]; if prod { s.iter().fold(1.0, |p, x| p * x) } else { lane_sum(s, l.chunk) } }).collect()))
                }
                Kind::F => {
                    let Data::F64(v) = as_type(vm, l.data, a.dt, out)? else { return vm.type_err("bad data") };
                    let chunk = if a.dt.kind() == Kind::F { l.chunk } else { l.chunk.min(8192) };
                    (out, Data::F64((0..outer).map(|k| { let s = &v[k * inner..(k + 1) * inner]; if prod { s.iter().fold(1.0, |p, x| p * x) } else { lane_sum(s, chunk) } }).collect()))
                }
                Kind::C => {
                    let Data::C128(v) = as_type(vm, l.data, a.dt, out)? else { return vm.type_err("bad data") };
                    let r = (0..outer).map(|k| {
                        let s = &v[k * inner..(k + 1) * inner];
                        if prod { s.iter().fold((1.0, 0.0), |p: C, x| ufunc::cmul(p, *x)) } else {
                            let (re, im): (Vec<f64>, Vec<f64>) = s.iter().copied().unzip();
                            (lane_sum(&re, l.chunk), lane_sum(&im, l.chunk))
                        }
                    }).collect();
                    (out, Data::C128(r))
                }
                Kind::B => {
                    let Data::Bool(v) = as_type(vm, l.data, a.dt, out)? else { return vm.type_err("bad data") };
                    (out, Data::Bool((0..outer).map(|k| { let s = &v[k * inner..(k + 1) * inner]; if prod { s.iter().all(|x| *x) } else { s.iter().any(|x| *x) } }).collect()))
                }
                Kind::I | Kind::U => {
                    let Data::I64(v) = as_type(vm, l.data, a.dt, Dt::I64)? else { return vm.type_err("bad data") };
                    let r: Vec<i64> = (0..outer).map(|k| { let s = &v[k * inner..(k + 1) * inner]; if prod { s.iter().fold(1i64, |p, x| p.wrapping_mul(*x)) } else { s.iter().fold(0i64, |p, x| p.wrapping_add(*x)) } }).collect();
                    (out, as_type(vm, Data::I64(r), Dt::I64, out)?)
                }
                _ => return vm.type_err("unsupported dtype for this reduction"),
            }
        }
        Red::Mean => {
            let out = dtype.unwrap_or(match a.dt.kind() { Kind::B | Kind::I | Kind::U => Dt::F64, _ => a.dt });
            let n = inner as f64;
            match out {
                Dt::F32 => { let Data::F32(v) = as_type(vm, l.data, a.dt, out)? else { return vm.type_err("bad data") }; (out, Data::F32((0..outer).map(|k| (lane_sum(&v[k * inner..(k + 1) * inner], l.chunk) as f64 / n) as f32).collect())) }
                Dt::C128 => {
                    let Data::C128(v) = as_type(vm, l.data, a.dt, out)? else { return vm.type_err("bad data") };
                    (out, Data::C128((0..outer).map(|k| { let (re, im): (Vec<f64>, Vec<f64>) = v[k * inner..(k + 1) * inner].iter().copied().unzip(); (lane_sum(&re, l.chunk) * (1.0 / n), lane_sum(&im, l.chunk) * (1.0 / n)) }).collect()))
                }
                _ => {
                    let chunk = if a.dt.kind() == Kind::F { l.chunk } else { l.chunk.min(8192) };
                    let v = floats(vm, l.data, a.dt)?;
                    (Dt::F64, Data::F64((0..outer).map(|k| lane_sum(&v[k * inner..(k + 1) * inner], chunk) / n).collect()))
                }
            }
        }
        Red::Var | Red::Std => {
            let std = op == Red::Std;
            let dof = (inner as f64 - ddof).max(0.0);
            if a.dt == Dt::C128 {
                let Data::C128(v) = l.data else { return vm.type_err("bad data") };
                let r = (0..outer).map(|k| {
                    let s = &v[k * inner..(k + 1) * inner];
                    let (re, im): (Vec<f64>, Vec<f64>) = s.iter().copied().unzip();
                    let m = (lane_sum(&re, l.chunk) / inner as f64, lane_sum(&im, l.chunk) / inner as f64);
                    let d: Vec<f64> = s.iter().map(|x| (x.0 - m.0) * (x.0 - m.0) + (x.1 - m.1) * (x.1 - m.1)).collect();
                    let q = lane_sum(&d, l.chunk) / dof;
                    if std { q.sqrt() } else { q }
                }).collect();
                (Dt::F64, Data::F64(r))
            } else if a.dt == Dt::F32 {
                let Data::F32(v) = l.data else { return vm.type_err("bad data") };
                let r = (0..outer).map(|k| {
                    let s = &v[k * inner..(k + 1) * inner];
                    let m = lane_sum(s, l.chunk) / inner as f32;
                    let d: Vec<f32> = s.iter().map(|x| (x - m) * (x - m)).collect();
                    let q = (lane_sum(&d, l.chunk) as f64 / dof) as f32;
                    if std { q.sqrt() } else { q }
                }).collect();
                (Dt::F32, Data::F32(r))
            } else {
                let chunk = if a.dt.kind() == Kind::F { l.chunk } else { l.chunk.min(8192) };
                let v = floats(vm, l.data, a.dt)?;
                let r = (0..outer).map(|k| {
                    let s = &v[k * inner..(k + 1) * inner];
                    let m = lane_sum(s, chunk) / inner as f64;
                    let d: Vec<f64> = s.iter().map(|x| (x - m) * (x - m)).collect();
                    let q = lane_sum(&d, l.chunk) / dof;
                    if std { q.sqrt() } else { q }
                }).collect();
                (Dt::F64, Data::F64(r))
            }
        }
        Red::Median => {
            let q = quantile(vm, a, &[0.5], axes, keepdims, "linear", true)?;
            return Ok(Nd::new(q.dt, shape, q.data(vm)?));
        }
    };
    let r = Nd::new(dt, shape, data);
    match dtype { Some(d) if d != r.dt => cast(vm, &r, d), _ => Ok(r) }
}

/// Order of two elements of the same dtype; NaN sorts last.
pub fn cmp(a: &Data, i: usize, b: &Data, j: usize) -> Ordering {
    macro_rules! go { ($v:ident, $w:ident) => { $v.get(i).cmp(&$w.get(j)) } }
    match (a, b) {
        (Data::Bool(v), Data::Bool(w)) => go!(v, w), (Data::I8(v), Data::I8(w)) => go!(v, w), (Data::I16(v), Data::I16(w)) => go!(v, w), (Data::I32(v), Data::I32(w)) => go!(v, w), (Data::I64(v), Data::I64(w)) => go!(v, w),
        (Data::U8(v), Data::U8(w)) => go!(v, w), (Data::U16(v), Data::U16(w)) => go!(v, w), (Data::U32(v), Data::U32(w)) => go!(v, w), (Data::U64(v), Data::U64(w)) => go!(v, w),
        (Data::Str(v), Data::Str(w)) => go!(v, w),
        (Data::F32(v), Data::F32(w)) => fcmp(v.get(i).map_or(0.0, |x| *x as f64), w.get(j).map_or(0.0, |x| *x as f64)),
        (Data::F64(v), Data::F64(w)) => fcmp(v.get(i).copied().unwrap_or(0.0), w.get(j).copied().unwrap_or(0.0)),
        (Data::C128(v), Data::C128(w)) => ccmp(v.get(i).copied().unwrap_or((0.0, 0.0)), w.get(j).copied().unwrap_or((0.0, 0.0))),
        _ => Ordering::Equal,
    }
}
#[inline]
pub fn fcmp(a: f64, b: f64) -> Ordering { match a.partial_cmp(&b) { Some(o) => o, None => a.is_nan().cmp(&b.is_nan()) } }
fn ccmp(a: C, b: C) -> Ordering {
    let class = |x: C| (x.0.is_nan() as u8) * 2 + x.1.is_nan() as u8;
    class(a).cmp(&class(b)).then_with(|| fcmp(a.0, b.0)).then_with(|| fcmp(a.1, b.1))
}
fn sort_cost(vm: &mut Vm, n: usize) -> R<()> { vm.tick((n as u64).saturating_mul(n.max(2).ilog2() as u64) / 4 + 1) }

/// A stable merge sort with a comparison that may run Python code.
pub fn merge_sort(vm: &mut Vm, ix: &mut Vec<usize>, less: &mut dyn FnMut(&mut Vm, usize, usize) -> R<bool>) -> R<()> {
    let n = ix.len();
    let mut tmp = ix.clone();
    let mut w = 1;
    while w < n {
        let mut lo = 0;
        while lo < n {
            let (mid, hi) = ((lo + w).min(n), (lo + 2 * w).min(n));
            let (mut i, mut j) = (lo, mid);
            for k in lo..hi {
                vm.tick(1)?;
                if i < mid && (j >= hi || !less(vm, ix[j], ix[i])?) { tmp[k] = ix[i]; i += 1 } else { tmp[k] = ix[j]; j += 1 }
            }
            lo = hi;
        }
        std::mem::swap(ix, &mut tmp);
        w *= 2;
    }
    Ok(())
}
/// The positions `lo..lo+n` of `data` in sorted order.
pub fn order(vm: &mut Vm, data: &Data, lo: usize, n: usize) -> R<Vec<usize>> {
    sort_cost(vm, n)?;
    vm.room(n * 16)?;
    let mut ix: Vec<usize> = (lo..lo + n).collect();
    match data {
        Data::Obj(v) => merge_sort(vm, &mut ix, &mut |vm, i, j| { let r = vm.compare(CmpOp::Lt, &v[i], &v[j])?; vm.truth(&r) })?,
        Data::F64(v) => ix.sort_by(|&i, &j| fcmp(v[i], v[j])),
        Data::I64(v) => ix.sort_by_key(|&i| v[i]),
        d => ix.sort_by(|&i, &j| cmp(d, i, d, j)),
    }
    Ok(ix)
}
/// Sort every lane along `axis`, returning positions within each lane.
fn lane_orders(vm: &mut Vm, a: &Nd, axis: usize) -> R<(Lanes, Vec<usize>)> {
    let l = lanes(vm, a, Some(&[axis]))?;
    vm.room(l.data.len().saturating_mul(8))?;
    let mut all = Vec::with_capacity(l.data.len());
    for k in 0..l.outer { all.extend(order(vm, &l.data, k * l.inner, l.inner)?) }
    Ok((l, all))
}
/// The array whose lanes (axis moved last) hold `data`, viewed back in the original axis order.
fn unlane(a: &Nd, axis: usize, dt: Dt, data: Data) -> Nd {
    let mut shape: Vec<usize> = a.shape.clone();
    let n = shape.remove(axis);
    shape.push(n);
    let t = Nd::new(dt, shape, data);
    let mut s = t.shape.clone();
    let mut st = t.strides.clone();
    let (x, y) = (s.pop().unwrap_or(1), st.pop().unwrap_or(1));
    s.insert(axis, x);
    st.insert(axis, y);
    t.view_of(s, st, 0)
}
pub fn sort(vm: &mut Vm, a: &Nd, axis: usize) -> R<()> {
    a.writable(vm)?;
    let (l, ix) = lane_orders(vm, a, axis)?;
    let sorted = l.data.gather(ix.into_iter());
    let v = unlane(a, axis, a.dt, sorted);
    let d = v.data(vm)?;
    a.buf.borrow_mut().scatter(a.offsets(), &d);
    Ok(())
}
pub fn argsort(vm: &mut Vm, a: &Nd, axis: usize) -> R<Nd> {
    let (l, ix) = lane_orders(vm, a, axis)?;
    let inner = l.inner.max(1);
    let data = Data::I64(ix.into_iter().enumerate().map(|(k, p)| (p - (k / inner) * inner) as i64).collect());
    let v = unlane(a, axis, Dt::I64, data);
    v.copy(vm)
}

pub fn cumulate(vm: &mut Vm, a: &Nd, axis: usize, prod: bool, dtype: Option<Dt>) -> R<Nd> {
    let out = dtype.unwrap_or_else(|| int_sum_dtype(a.dt));
    let l = lanes(vm, a, Some(&[axis]))?;
    let (inner, total) = (l.inner.max(1), l.data.len());
    budget(vm, out, total)?;
    let data = if out == Dt::Obj {
        vm.room(total.saturating_mul(2 * esize(Dt::Obj)))?;
        let Data::Obj(mut v) = (if a.dt == Dt::Obj { l.data } else { Data::Obj(elements(vm, &l.data)?) }) else { return vm.type_err("bad data") };
        for k in 1..total { if k % inner != 0 { let p = v[k - 1].clone(); let x = v[k].clone(); v[k] = vm.binop(if prod { BinOp::Mul } else { BinOp::Add }, &p, &x, false)?; } }
        Data::Obj(v)
    } else {
        macro_rules! run { ($v:ident, $mul:expr, $add:expr) => {{ let mut v = $v; for k in 1..v.len() { if k % inner != 0 { let p = v[k - 1]; v[k] = if prod { $mul(p, v[k]) } else { $add(p, v[k]) }; } } v }} }
        match as_type(vm, l.data, a.dt, match out.kind() { Kind::I | Kind::U => Dt::I64, _ => out })? {
            Data::F64(v) => Data::F64(run!(v, |a, b| a * b, |a, b| a + b)),
            Data::F32(v) => Data::F32(run!(v, |a, b| a * b, |a, b| a + b)),
            Data::C128(v) => Data::C128(run!(v, ufunc::cmul, |a: C, b: C| (a.0 + b.0, a.1 + b.1))),
            Data::Bool(v) => Data::Bool(run!(v, |a, b| a && b, |a, b| a || b)),
            Data::I64(v) => { let r = run!(v, |a: i64, b| a.wrapping_mul(b), |a: i64, b| a.wrapping_add(b)); as_type(vm, Data::I64(r), Dt::I64, out)? }
            _ => return vm.type_err("unsupported dtype for this operation"),
        }
    };
    let v = unlane(a, axis, out, data);
    v.copy(vm)
}

/// The middle of each lane in numpy's order of complex numbers.
fn complex_median(vm: &mut Vm, a: &Nd, axes: Option<&[usize]>, keepdims: bool) -> R<Nd> {
    let l = lanes(vm, a, axes)?;
    let (inner, outer) = (l.inner, l.outer);
    let shape = l.out_shape(keepdims);
    budget(vm, Dt::C128, outer)?;
    let Data::C128(mut v) = l.data else { return vm.type_err("bad data") };
    let mut r = vec![(f64::NAN, 0.0); outer];
    for (k, x) in r.iter_mut().enumerate() {
        if inner == 0 { continue }
        sort_cost(vm, inner)?;
        let s = &mut v[k * inner..(k + 1) * inner];
        s.sort_by(|a, b| ccmp(*a, *b));
        let (m, n) = (inner / 2, s.last().copied().unwrap_or_default());
        *x = if n.0.is_nan() || n.1.is_nan() { n } else if inner % 2 == 1 { s[m] } else { ((s[m - 1].0 + s[m].0) / 2.0, (s[m - 1].1 + s[m].1) / 2.0) };
    }
    Ok(Nd::new(Dt::C128, shape, Data::C128(r)))
}

/// Quantiles `q` (in 0..=1) of each lane; the result has one leading entry per `q`.
pub fn quantile(vm: &mut Vm, a: &Nd, q: &[f64], axes: Option<&[usize]>, keepdims: bool, method: &str, median: bool) -> R<Nd> {
    if a.dt == Dt::C128 && median { return complex_median(vm, a, axes, keepdims) }
    if a.dt == Dt::C128 { return vm.type_err("a must be an array of real numbers") }
    if a.dt.kind() == Kind::S { return raise_np(vm, "_UFuncNoLoopError", "ufunc 'subtract' did not contain a loop with signature matching types None") }
    if !matches!(method, "linear" | "lower" | "higher" | "nearest" | "midpoint") { let t = crate::ops::repr_str(method); return vm.value_err(format!("{t} is not a valid method. Use one of: dict_keys(['inverted_cdf', 'averaged_inverted_cdf', 'closest_observation', 'interpolated_inverted_cdf', 'hazen', 'weibull', 'linear', 'median_unbiased', 'normal_unbiased', 'lower', 'higher', 'midpoint', 'nearest'])")) }
    let l = lanes(vm, a, axes)?;
    let (inner, outer) = (l.inner, l.outer);
    let mut shape = vec![q.len()];
    shape.extend(l.out_shape(keepdims));
    let total = checked_size(vm, &[q.len(), outer])?;
    budget(vm, Dt::F64, total)?;
    let out = if a.dt == Dt::F32 { Dt::F32 } else if !median && matches!(method, "lower" | "higher" | "nearest") { a.dt } else { Dt::F64 };
    let mut v = floats(vm, l.data, a.dt)?;
    let mut r = vec![0.0; total];
    for k in 0..outer {
        let s = &mut v[k * inner..(k + 1) * inner];
        sort_cost(vm, inner)?;
        s.sort_by(|a, b| fcmp(*a, *b));
        for (j, &p) in q.iter().enumerate() {
            vm.tick(1)?;
            r[j * outer + k] = if s.last().is_none_or(|x| x.is_nan()) { f64::NAN } else {
                let n = inner - 1;
                let vi = n as f64 * p;
                let lo = (vi.floor().max(0.0) as usize).min(n);
                let hi = (lo + 1).min(n);
                let g = vi - lo as f64;
                if median {
                    let m = inner / 2;
                    if inner % 2 == 1 { s[m] } else if out == Dt::F32 { ((s[m - 1] as f32 + s[m] as f32) / 2.0) as f64 } else { (s[m - 1] + s[m]) / 2.0 }
                } else {
                    match method {
                        "lower" => s[lo],
                        "higher" => s[(vi.ceil().max(0.0) as usize).min(n)],
                        "nearest" => s[(vi.round_ties_even().max(0.0) as usize).min(n)],
                        "midpoint" => { let c = (vi.ceil().max(0.0) as usize).min(n); s[lo] * 0.5 + s[c] * 0.5 }
                        _ => { let d = s[hi] - s[lo]; if g >= 0.5 { s[hi] - d * (1.0 - g) } else { s[lo] + d * g } }
                    }
                }
            };
        }
    }
    let data = as_type(vm, Data::F64(r), Dt::F64, out)?;
    Ok(Nd::new(out, shape, data))
}

pub struct Unique { pub values: Data, pub index: Vec<i64>, pub inverse: Vec<i64>, pub counts: Vec<i64> }
pub fn unique(vm: &mut Vm, flat: &Data) -> R<Unique> {
    let n = flat.len();
    let ix = order(vm, flat, 0, n)?;
    vm.room(n * 40)?;
    let same = |vm: &mut Vm, i: usize, j: usize| -> R<bool> {
        Ok(match flat {
            Data::Obj(v) => { let r = vm.compare(CmpOp::Eq, &v[i], &v[j])?; vm.truth(&r)? }
            d => cmp(d, i, d, j) == Ordering::Equal,
        })
    };
    let mut firsts: Vec<usize> = vec![];
    let (mut index, mut counts, mut inverse) = (Vec::new(), Vec::new(), vec![0i64; n]);
    for &i in &ix {
        let new = match firsts.last() { Some(&f) => !same(vm, f, i)?, None => true };
        if new { firsts.push(i); index.push(i as i64); counts.push(0i64) }
        if let Some(c) = counts.last_mut() { *c += 1 }
        inverse[i] = firsts.len() as i64 - 1;
    }
    Ok(Unique { values: flat.gather(firsts.into_iter()), index, inverse, counts })
}

/// Insert positions of `values` in the sorted `a` (both already of one dtype).
pub fn searchsorted(vm: &mut Vm, a: &Data, values: &Data, right: bool) -> R<Vec<i64>> {
    let (n, m) = (a.len(), values.len());
    vm.tick((m as u64).saturating_mul(n.max(2).ilog2() as u64) / 4 + 1)?;
    vm.room(m * 8)?;
    let mut out = Vec::with_capacity(m);
    for j in 0..m {
        let (mut lo, mut hi) = (0, n);
        while lo < hi {
            let mid = (lo + hi) / 2;
            let before = match (a, values) {
                (Data::Obj(x), Data::Obj(y)) => {
                    let (p, q) = if right { (&y[j], &x[mid]) } else { (&x[mid], &y[j]) };
                    let r = vm.compare(CmpOp::Lt, p, q)?;
                    vm.truth(&r)? != right
                }
                _ => { let o = cmp(a, mid, values, j); o == Ordering::Less || (right && o == Ordering::Equal) }
            };
            if before { lo = mid + 1 } else { hi = mid }
        }
        out.push(lo as i64);
    }
    Ok(out)
}
