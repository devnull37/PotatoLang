//! Forward kernels on tensors. No autodiff here; see `ops.rs`.
//!
//! Elementwise kernels walk any strided layout (no copies for views) and split
//! the flat output range over the thread pool above `par_min_elems()`.
//! Contiguous and broadcast-scalar runs go through the SIMD helpers.

use crate::dtype::{DType, Elem, Float, Num};
use crate::error::{bail, bail_shapes, Result};
use crate::gemm::{gemm, GemmElem, MatRef};
use crate::pool::{num_threads, par_min_elems, par_range, par_range_aligned, parallel_for};
use crate::shape::{at, broadcast_yukon, contiguous_strides, numel, walk, walk_range};
use crate::simd;
use crate::storage::{ABuf, SyncPtr};
use crate::tensor::{with_dtype, Idx, Tensor};

/// Elementwise binary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BinOp {
    Add,
    Sub,
    Mul,
    /// True division (`/`): ints give f64.
    Div,
    /// Python `//`.
    FloorDiv,
    /// Python `%`.
    Mod,
    Pow,
    Maximum,
    Minimum,
}

/// Elementwise comparison operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CmpOp {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum UnOp {
    Neg,
    Abs,
    Exp,
    Log,
    Tanh,
    Sigmoid,
    Relu,
    Sqrt,
    Gelu,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RedOp {
    Sum,
    Prod,
    Max,
    Min,
}

#[inline(always)]
unsafe fn out_slice<'a, T>(p: SyncPtr<T>, start: usize, len: usize) -> &'a mut [T] {
    std::slice::from_raw_parts_mut(p.get().add(start), len)
}

/// Run `f(start, end)` over `0..n`, in parallel when `n` is large enough.
#[inline]
fn par_elems(n: usize, f: impl Fn(usize, usize) + Sync) {
    par_range_aligned(n, par_min_elems() / 2, 64, f)
}

/// True if any element satisfies `pred` (typed scan, no allocation).
fn any_elem<T: Elem>(t: &Tensor, pred: impl Fn(T) -> bool) -> bool {
    let d = t.data::<T>();
    let mut hit = false;
    walk(t.shape(), [t.strides()], [t.offset()], |off, len, st| {
        if !hit {
            hit = (0..len).any(|i| pred(d[at(off[0], i, st[0])]));
        }
    });
    hit
}

// ------------------------------------------------------------------ binary

/// A big operand whose innermost axis is strided (e.g. `x.T`) is copied to
/// a contiguous buffer first (tiled copy), because gathering it element by
/// element in row-major output order misses the cache on every read.
fn gather_friendly(t: &Tensor) -> Tensor {
    let nd = t.ndim();
    if nd >= 2
        && t.numel() >= 4096
        && t.strides()[nd - 1].unsigned_abs() > 1
        && t.strides()[nd - 2] == 1
    {
        t.contiguous()
    } else {
        t.clone()
    }
}

pub(crate) fn binary(a: &Tensor, b: &Tensor, op: BinOp) -> Result<Tensor> {
    let _profile_timer = crate::profile::kernel(|| format!("binary.{op:?}"), a.numel().max(b.numel()) as u64);
    if a.dtype() != b.dtype() {
        bail_shapes!(
            DType,
            a.shape(),
            b.shape(),
            "{:?}: dtype mismatch ({} vs {}); use astype",
            op,
            a.dtype(),
            b.dtype()
        )
    }
    let shape = broadcast_yukon(a.shape(), b.shape())?;
    let (a, b) = (&gather_friendly(a), &gather_friendly(b));
    let ae = a.broadcast_raw(&shape)?;
    let be = b.broadcast_raw(&shape)?;
    macro_rules! int_case {
        ($t:ty) => {{
            match op {
                BinOp::Div => {
                    // NumPy true division of ints gives f64.
                    let (af, bf) = (cast(&ae, DType::F64), cast(&be, DType::F64));
                    return Ok(bin_typed::<f64>(&af, &bf, &shape, BinOp::Div));
                }
                BinOp::FloorDiv | BinOp::Mod if any_elem::<$t>(&be, |v| v == 0) => {
                    bail!(ZeroDivision, "integer division or modulo by zero")
                }
                BinOp::Pow if any_elem::<$t>(&be, |v| v < 0) => {
                    bail!(
                        Value,
                        "integers to negative integer powers are not allowed; use a float tensor"
                    )
                }
                _ => Ok(bin_typed::<$t>(&ae, &be, &shape, op)),
            }
        }};
    }
    match a.dtype() {
        DType::F32 => Ok(bin_typed::<f32>(&ae, &be, &shape, op)),
        DType::F64 => Ok(bin_typed::<f64>(&ae, &be, &shape, op)),
        DType::I32 => int_case!(i32),
        DType::I64 => int_case!(i64),
        DType::Bool => bail!(
            DType,
            "arithmetic on bool tensors; use astype(f32) or astype(i64) first"
        ),
    }
}

fn bin_typed<T: Num>(a: &Tensor, b: &Tensor, shape: &[usize], op: BinOp) -> Tensor {
    let n = numel(shape);
    let mut out = T::out_buf(n);
    let (ad, bd) = (a.data::<T>(), b.data::<T>());
    let optr = SyncPtr(out.as_mut_ptr());
    let os = contiguous_strides(shape);
    par_elems(n, |s, e| {
        walk_range(
            shape,
            [&os, a.strides(), b.strides()],
            [0, a.offset(), b.offset()],
            s,
            e,
            |off, len, st| {
                let o = unsafe { out_slice(optr, off[0], len) };
                bin_run(op, o, ad, off[1], st[1], bd, off[2], st[2]);
            },
        );
    });
    Tensor::from_buf(out, shape.to_vec())
}

#[allow(clippy::too_many_arguments)]
fn bin_run<T: Num>(
    op: BinOp,
    o: &mut [T],
    a: &[T],
    ao: usize,
    sa: isize,
    b: &[T],
    bo: usize,
    sb: isize,
) {
    let n = o.len();
    macro_rules! go {
        ($f:expr) => {{
            let f = $f;
            if sa == 1 && sb == 1 {
                simd::map2(o, &a[ao..ao + n], &b[bo..bo + n], f)
            } else if sa == 1 && sb == 0 {
                let s = b[bo];
                simd::map1(o, &a[ao..ao + n], move |x| f(x, s))
            } else if sa == 0 && sb == 1 {
                let s = a[ao];
                simd::map1(o, &b[bo..bo + n], move |y| f(s, y))
            } else {
                for i in 0..n {
                    o[i] = f(a[at(ao, i, sa)], b[at(bo, i, sb)]);
                }
            }
        }};
    }
    match op {
        BinOp::Add => go!(|x: T, y: T| x.add(y)),
        BinOp::Sub => go!(|x: T, y: T| x.sub(y)),
        BinOp::Mul => go!(|x: T, y: T| x.mul(y)),
        BinOp::Div => go!(|x: T, y: T| x.div(y)),
        BinOp::FloorDiv => go!(|x: T, y: T| x.floor_div(y)),
        BinOp::Mod => go!(|x: T, y: T| x.floor_mod(y)),
        BinOp::Pow => go!(|x: T, y: T| x.pow(y)),
        // NumPy maximum/minimum propagate NaN.
        BinOp::Maximum => go!(|x: T, y: T| if x != x || x > y { x } else { y }),
        BinOp::Minimum => go!(|x: T, y: T| if x != x || x < y { x } else { y }),
    }
}

// ------------------------------------------------------------------ compare / where

pub(crate) fn compare(a: &Tensor, b: &Tensor, op: CmpOp) -> Result<Tensor> {
    if a.dtype() != b.dtype() {
        bail_shapes!(
            DType,
            a.shape(),
            b.shape(),
            "{:?}: dtype mismatch ({} vs {}); use astype",
            op,
            a.dtype(),
            b.dtype()
        )
    }
    let shape = broadcast_yukon(a.shape(), b.shape())?;
    let ae = a.broadcast_raw(&shape)?;
    let be = b.broadcast_raw(&shape)?;
    Ok(with_dtype!(a.dtype(), T => cmp_typed::<T>(&ae, &be, &shape, op)))
}

fn cmp_typed<T: Elem>(a: &Tensor, b: &Tensor, shape: &[usize], op: CmpOp) -> Tensor {
    let n = numel(shape);
    let mut out = ABuf::<bool>::zeroed(n);
    let (ad, bd) = (a.data::<T>(), b.data::<T>());
    let os = contiguous_strides(shape);
    let f: fn(T, T) -> bool = match op {
        CmpOp::Eq => |x: T, y: T| x == y,
        CmpOp::Ne => |x: T, y: T| x != y,
        CmpOp::Lt => |x: T, y: T| x < y,
        CmpOp::Le => |x: T, y: T| x <= y,
        CmpOp::Gt => |x: T, y: T| x > y,
        CmpOp::Ge => |x: T, y: T| x >= y,
    };
    let optr = SyncPtr(out.as_mut_ptr());
    par_elems(n, |s, e| {
        walk_range(
            shape,
            [&os, a.strides(), b.strides()],
            [0, a.offset(), b.offset()],
            s,
            e,
            |off, len, st| {
                let o = unsafe { out_slice(optr, off[0], len) };
                for (i, v) in o.iter_mut().enumerate() {
                    *v = f(ad[at(off[1], i, st[1])], bd[at(off[2], i, st[2])]);
                }
            },
        );
    });
    Tensor::from_buf(out, shape.to_vec())
}

pub(crate) fn where_raw(cond: &Tensor, a: &Tensor, b: &Tensor) -> Result<Tensor> {
    if cond.dtype() != DType::Bool {
        bail!(DType, "where: condition must be bool, got {}", cond.dtype())
    }
    if a.dtype() != b.dtype() {
        bail_shapes!(
            DType,
            a.shape(),
            b.shape(),
            "where: dtype mismatch ({} vs {})",
            a.dtype(),
            b.dtype()
        )
    }
    let shape = broadcast_yukon(&broadcast_yukon(cond.shape(), a.shape())?, b.shape())?;
    let (ce, ae, be) = (
        cond.broadcast_raw(&shape)?,
        a.broadcast_raw(&shape)?,
        b.broadcast_raw(&shape)?,
    );
    let os = contiguous_strides(&shape);
    let n = numel(&shape);
    Ok(with_dtype!(a.dtype(), T => {
        let mut out = T::out_buf(n);
        let (cd, ad, bd) = (ce.data::<bool>(), ae.data::<T>(), be.data::<T>());
        let optr = SyncPtr(out.as_mut_ptr());
        par_elems(n, |s, e| {
            walk_range(&shape, [&os, ce.strides(), ae.strides(), be.strides()], [0, ce.offset(), ae.offset(), be.offset()], s, e, |off, len, st| {
                let o = unsafe { out_slice(optr, off[0], len) };
                for (i, v) in o.iter_mut().enumerate() {
                    *v = if cd[at(off[1], i, st[1])] { ad[at(off[2], i, st[2])] } else { bd[at(off[3], i, st[3])] };
                }
            });
        });
        Tensor::from_buf(out, shape.clone())
    }))
}

// ------------------------------------------------------------------ unary / cast

/// Apply `run(out_run, in_slice_or_gathered)` over every element of `x`.
fn map_unary<S: Elem, D: Elem>(x: &Tensor, run: impl Fn(&mut [D], &[S]) + Sync) -> Tensor {
    let n = x.numel();
    let mut out = D::out_buf(n);
    let src = x.data::<S>();
    let optr = SyncPtr(out.as_mut_ptr());
    let os = contiguous_strides(x.shape());
    par_elems(n, |s, e| {
        let mut tmp: Vec<S> = Vec::new();
        walk_range(
            x.shape(),
            [&os, x.strides()],
            [0, x.offset()],
            s,
            e,
            |off, len, st| {
                let o = unsafe { out_slice(optr, off[0], len) };
                if st[1] == 1 {
                    run(o, &src[off[1]..off[1] + len]);
                } else {
                    tmp.clear();
                    tmp.extend((0..len).map(|i| src[at(off[1], i, st[1])]));
                    run(o, &tmp);
                }
            },
        );
    });
    Tensor::from_buf(out, x.shape().to_vec())
}

pub(crate) fn unary(x: &Tensor, op: UnOp) -> Result<Tensor> {
    let _profile_timer = crate::profile::kernel(|| format!("unary.{op:?}"), x.numel() as u64);
    match x.dtype() {
        DType::F32 => Ok(un_float::<f32>(x, op)),
        DType::F64 => Ok(un_float::<f64>(x, op)),
        DType::I32 => un_int::<i32>(x, op),
        DType::I64 => un_int::<i64>(x, op),
        DType::Bool => bail!(DType, "{:?} is not defined for bool tensors", op),
    }
}

fn gelu_scalar<T: Float>(v: T) -> T {
    let x = v.to_f64();
    T::from_f64(0.5 * x * (1.0 + crate::dtype::erf_f64(x * std::f64::consts::FRAC_1_SQRT_2)))
}

fn un_float<T: Float>(x: &Tensor, op: UnOp) -> Tensor {
    map_unary::<T, T>(x, move |o, a| match op {
        UnOp::Exp => T::exp_slice(a, o),
        UnOp::Sigmoid => T::sigmoid_slice(a, o),
        UnOp::Log => simd::map1(o, a, |v: T| v.ln()),
        UnOp::Tanh => simd::map1(o, a, |v: T| v.tanh()),
        UnOp::Sqrt => simd::map1(o, a, |v: T| v.sqrt()),
        UnOp::Relu => simd::map1(o, a, |v: T| if v > T::zero() { v } else { T::zero() }),
        UnOp::Neg => simd::map1(o, a, |v: T| v.neg()),
        UnOp::Abs => simd::map1(o, a, |v: T| v.abs()),
        UnOp::Gelu => simd::map1(o, a, gelu_scalar::<T>),
    })
}

fn un_int<T: Num>(x: &Tensor, op: UnOp) -> Result<Tensor> {
    Ok(match op {
        UnOp::Neg => map_unary::<T, T>(x, |o, a| simd::map1(o, a, |v: T| v.neg())),
        UnOp::Abs => map_unary::<T, T>(x, |o, a| simd::map1(o, a, |v: T| v.abs())),
        UnOp::Relu => map_unary::<T, T>(x, |o, a| {
            simd::map1(o, a, |v: T| if v > T::zero() { v } else { T::zero() })
        }),
        _ => bail!(
            DType,
            "{:?} needs a float tensor (got {}); use astype(f32) first",
            op,
            x.dtype()
        ),
    })
}

/// Convert to `dt`: float -> int truncates toward zero (saturating, NaN -> 0);
/// anything -> bool is `!= 0`; bool -> number is 0/1.
pub(crate) fn cast(x: &Tensor, dt: DType) -> Tensor {
    if x.dtype() == dt {
        return x.detach();
    }
    with_dtype!(x.dtype(), S => with_dtype!(dt, D => {
        map_unary::<S, D>(x, |o, a| cast_run::<S, D>(o, a))
    }))
}

#[inline]
fn cast_run<S: Elem, D: Elem>(o: &mut [D], a: &[S]) {
    use std::any::TypeId;
    // i64 <-> i64-range conversions must not round-trip through f64.
    if TypeId::of::<S>() == TypeId::of::<i64>() && TypeId::of::<D>() == TypeId::of::<i32>() {
        let a: &[i64] = unsafe { &*(a as *const [S] as *const [i64]) };
        let o: &mut [i32] = unsafe { &mut *(o as *mut [D] as *mut [i32]) };
        simd::map1(o, a, |v: i64| v as i32);
    } else if TypeId::of::<S>() == TypeId::of::<i32>() && TypeId::of::<D>() == TypeId::of::<i64>() {
        let a: &[i32] = unsafe { &*(a as *const [S] as *const [i32]) };
        let o: &mut [i64] = unsafe { &mut *(o as *mut [D] as *mut [i64]) };
        simd::map1(o, a, |v: i32| v as i64);
    } else {
        simd::map1(o, a, |v: S| D::from_f64(v.to_f64()));
    }
}

// ------------------------------------------------------------------ reductions

/// (outer, n, inner, keepdim shape) for reducing `axis` (None = all).
pub(crate) fn split_axis(
    shape: &[usize],
    axis: Option<usize>,
) -> (usize, usize, usize, Vec<usize>) {
    match axis {
        None => (1, numel(shape), 1, vec![1; shape.len()]),
        Some(ax) => {
            let outer = numel(&shape[..ax]);
            let inner = numel(&shape[ax + 1..]);
            let mut ks = shape.to_vec();
            ks[ax] = 1;
            (outer, shape[ax], inner, ks)
        }
    }
}

/// Elements per leaf of the sum/product tree.
const RED_BLOCK: usize = 1024;

/// Deterministic tree reduction of a contiguous run: leaves of `RED_BLOCK`
/// elements are folded with 16 lanes, leaves are combined pairwise. The
/// order depends only on `x.len()`, never on the thread count.
fn tree_fold<T: Num>(x: &[T], init: T, f: impl Fn(T, T) -> T + Copy + Sync) -> T {
    let nb = x.len().div_ceil(RED_BLOCK).max(1);
    let leaf = |i: usize| {
        let s = i * RED_BLOCK;
        simd::fold(&x[s..(s + RED_BLOCK).min(x.len())], init, f)
    };
    if nb == 1 {
        return leaf(0);
    }
    let mut parts = vec![init; nb];
    if x.len() >= par_min_elems() && num_threads() > 1 {
        let pp = SyncPtr(parts.as_mut_ptr());
        let per = nb.div_ceil(num_threads() * 2).max(1);
        parallel_for(nb.div_ceil(per), &|c| {
            for i in c * per..((c + 1) * per).min(nb) {
                unsafe { *pp.get().add(i) = leaf(i) };
            }
        });
    } else {
        for (i, p) in parts.iter_mut().enumerate() {
            *p = leaf(i);
        }
    }
    pairwise(&parts, f)
}

fn pairwise<T: Copy>(p: &[T], f: impl Fn(T, T) -> T + Copy) -> T {
    if p.len() == 1 {
        return p[0];
    }
    let mid = p.len().div_ceil(2);
    f(pairwise(&p[..mid], f), pairwise(&p[mid..], f))
}

/// `dst = rows[0] (f) rows[1] (f) ...`, combined as a balanced tree.
fn pairwise_rows<T: Copy>(rows: &[&[T]], dst: &mut [T], f: impl Fn(T, T) -> T + Copy) {
    if rows.len() == 1 {
        dst.copy_from_slice(rows[0]);
        return;
    }
    let mid = rows.len().div_ceil(2);
    pairwise_rows(&rows[..mid], dst, f);
    let mut tmp = rows[mid].to_vec();
    pairwise_rows(&rows[mid..], &mut tmp, f);
    simd::acc(dst, &tmp, f);
}

/// Reduce over `axis` (None = all). Result has the keepdim shape.
pub(crate) fn reduce(x: &Tensor, axis: Option<usize>, op: RedOp) -> Result<Tensor> {
    let _profile_timer = crate::profile::kernel(|| format!("reduce.{op:?}"), x.numel() as u64);
    match x.dtype() {
        DType::F32 => red_typed::<f32>(x, axis, op),
        DType::F64 => red_typed::<f64>(x, axis, op),
        DType::I32 => red_typed::<i32>(x, axis, op),
        DType::I64 => red_typed::<i64>(x, axis, op),
        DType::Bool => bail!(
            DType,
            "reductions need a numeric tensor; use astype(i64) first"
        ),
    }
}

fn red_typed<T: Num>(x: &Tensor, axis: Option<usize>, op: RedOp) -> Result<Tensor> {
    let (outer, n, inner, kshape) = split_axis(x.shape(), axis);
    if n == 0 && matches!(op, RedOp::Max | RedOp::Min) {
        bail!(
            Empty,
            "max/min of an empty axis (zero-size reduction has no identity)"
        )
    }
    let xc = x.contiguous();
    let src = xc.contig_slice::<T>();
    let mut out = T::out_buf(outer * inner);
    let optr = SyncPtr(out.as_mut_ptr());
    macro_rules! with_f {
        ($f:ident => $body:expr) => {
            match op {
                RedOp::Sum => {
                    let $f = |a: T, b: T| a.add(b);
                    $body
                }
                RedOp::Prod => {
                    let $f = |a: T, b: T| a.mul(b);
                    $body
                }
                RedOp::Max => {
                    let $f = |a: T, b: T| if a != a || a > b { a } else { b };
                    $body
                }
                RedOp::Min => {
                    let $f = |a: T, b: T| if a != a || a < b { a } else { b };
                    $body
                }
            }
        };
    }
    let ident = match op {
        RedOp::Sum => T::zero(),
        RedOp::Prod => T::one(),
        _ => T::zero(), // unused: max/min start from the first element
    };
    let init_of = |row: &[T]| {
        if matches!(op, RedOp::Sum | RedOp::Prod) {
            ident
        } else {
            row[0]
        }
    };
    if n == 0 {
        out.fill(ident);
    } else if inner == 1 {
        if outer == 1 {
            out[0] = with_f!(f => tree_fold(src, init_of(src), f));
        } else {
            par_range(outer, (par_min_elems() / n).max(1), |s, e| {
                for o in s..e {
                    let row = &src[o * n..(o + 1) * n];
                    let v = with_f!(f => tree_fold(row, init_of(row), f));
                    unsafe { *optr.get().add(o) = v };
                }
            });
        }
    } else {
        // Reduce over a strided axis: fixed blocks of RB rows give partial
        // rows (streaming reads, parallel even when outer == 1); partials
        // combine pairwise. The order depends only on the shape.
        const RB: usize = 64;
        let nb = n.div_ceil(RB);
        let ic = 1024.min(inner).max(1);
        let chunks = inner.div_ceil(ic);
        let mut part = T::out_buf(outer * nb * inner);
        let pptr = SyncPtr(part.as_mut_ptr());
        par_range(
            outer * nb * chunks,
            (par_min_elems() / (RB * ic)).max(1),
            |s, e| {
                for t in s..e {
                    let (ob, c) = (t / chunks, t % chunks);
                    let (o, b) = (ob / nb, ob % nb);
                    let (i0, i1) = (c * ic, ((c + 1) * ic).min(inner));
                    let dst = unsafe { out_slice(pptr, (o * nb + b) * inner + i0, i1 - i0) };
                    let base = o * n * inner;
                    let (j0, j1) = (b * RB, ((b + 1) * RB).min(n));
                    dst.copy_from_slice(&src[base + j0 * inner + i0..base + j0 * inner + i1]);
                    for j in j0 + 1..j1 {
                        let row = &src[base + j * inner + i0..base + j * inner + i1];
                        with_f!(f => simd::acc(dst, row, f));
                    }
                }
            },
        );
        let part = &part[..];
        par_range(
            outer * chunks,
            (par_min_elems() / (n.div_ceil(RB) * ic)).max(1),
            |s, e| {
                for t in s..e {
                    let (o, c) = (t / chunks, t % chunks);
                    let (i0, i1) = (c * ic, ((c + 1) * ic).min(inner));
                    let dst = unsafe { out_slice(optr, o * inner + i0, i1 - i0) };
                    let rows: Vec<&[T]> = (0..nb)
                        .map(|b| &part[(o * nb + b) * inner + i0..(o * nb + b) * inner + i1])
                        .collect();
                    with_f!(f => pairwise_rows(&rows, dst, f));
                }
            },
        );
    }
    Ok(Tensor::from_buf(out, kshape))
}

/// Index of the first maximum (or minimum) along `axis` (None = flattened).
/// i64, keepdim shape. A NaN counts as the extreme (NumPy).
pub(crate) fn argext(x: &Tensor, axis: Option<usize>, max: bool) -> Result<Tensor> {
    if !x.dtype().is_numeric() {
        bail!(DType, "argmax/argmin need a numeric tensor")
    }
    let (outer, n, inner, kshape) = split_axis(x.shape(), axis);
    if n == 0 {
        bail!(Empty, "argmax/argmin of an empty axis")
    }
    let xc = x.contiguous();
    let mut out = ABuf::<i64>::for_overwrite(outer * inner);
    let optr = SyncPtr(out.as_mut_ptr());
    with_dtype!(x.dtype(), T => {
        let src = xc.contig_slice::<T>();
        let better = |v: T, best: T| if max { v > best } else { v < best };
        if inner == 1 {
            // Two vectorised passes per row: the extreme value (NaN wins),
            // then the first position holding it.
            par_range(outer, (par_min_elems() / n).max(1), |s, e| {
                for o in s..e {
                    let row = &src[o * n..(o + 1) * n];
                    let ext = if max {
                        simd::fold(row, row[0], |a: T, b: T| if a != a || a > b { a } else if b != b || b > a { b } else { a })
                    } else {
                        simd::fold(row, row[0], |a: T, b: T| if a != a || a < b { a } else if b != b || b < a { b } else { a })
                    };
                    let bi = if ext != ext { row.iter().position(|&v| v != v) } else { row.iter().position(|&v| v == ext) };
                    unsafe { *optr.get().add(o) = bi.unwrap_or(0) as i64 };
                }
            });
        } else {
            par_range(outer, (par_min_elems() / (n * inner).max(1)).max(1), |s, e| {
                let mut best: Vec<T> = Vec::with_capacity(inner);
                let mut done: Vec<bool> = Vec::with_capacity(inner);
                for o in s..e {
                    let dst = unsafe { out_slice(optr, o * inner, inner) };
                    let base = o * n * inner;
                    // Row j = 0 starts every column; a NaN wins and stops the column.
                    best.clear();
                    best.extend_from_slice(&src[base..base + inner]);
                    done.clear();
                    done.extend(best.iter().map(|&v| v != v));
                    dst.fill(0);
                    for j in 1..n {
                        let row = &src[base + j * inner..base + (j + 1) * inner];
                        for i in 0..inner {
                            if done[i] {
                                continue;
                            }
                            let v = row[i];
                            if v != v {
                                done[i] = true;
                                dst[i] = j as i64;
                            } else if better(v, best[i]) {
                                best[i] = v;
                                dst[i] = j as i64;
                            }
                        }
                    }
                }
            });
        }
    });
    Ok(Tensor::from_buf(out, kshape))
}

/// Place `g` (keepdim shape) at the `idx` positions along `axis` of a zero
/// tensor with `in_shape`.
pub(crate) fn scatter_axis(
    g: &Tensor,
    idx: &Tensor,
    in_shape: &[usize],
    axis: Option<usize>,
) -> Tensor {
    let (outer, n, inner, _) = split_axis(in_shape, axis);
    let gc = g.contiguous();
    let ic = idx.contiguous();
    let iv = ic.contig_slice::<i64>();
    with_dtype!(g.dtype(), T => {
        let gs = gc.contig_slice::<T>();
        let mut out = ABuf::<T>::zeroed(numel(in_shape));
        for o in 0..outer {
            for i in 0..inner {
                let j = iv[o * inner + i] as usize;
                out[o * n * inner + j * inner + i] = gs[o * inner + i];
            }
        }
        Tensor::from_buf(out, in_shape.to_vec())
    })
}

// ------------------------------------------------------------------ softmax

/// Softmax (or log-softmax) over the last axis, numerically stable.
pub(crate) fn softmax_last(x: &Tensor, log: bool) -> Result<Tensor> {
    let _profile_timer = crate::profile::kernel(|| if log { "log_softmax" } else { "softmax" }.into(), (x.numel() * 5) as u64);
    if x.ndim() == 0 {
        bail!(Axis, "softmax needs at least one dimension")
    }
    match x.dtype() {
        DType::F32 => Ok(softmax_typed::<f32>(x, log)),
        DType::F64 => Ok(softmax_typed::<f64>(x, log)),
        dt => bail!(DType, "softmax needs a float tensor, got {}", dt),
    }
}

fn softmax_typed<T: Float>(x: &Tensor, log: bool) -> Tensor {
    let n = *x.shape().last().unwrap();
    let xc = x.contiguous();
    let src = xc.contig_slice::<T>();
    let mut out = T::out_buf(src.len());
    if n > 0 {
        let rows = src.len() / n;
        let optr = SyncPtr(out.as_mut_ptr());
        par_range(rows, (par_min_elems() / 8 / n).max(1), |s, e| {
            for r in s..e {
                let o = unsafe { out_slice(optr, r * n, n) };
                softmax_row(&src[r * n..(r + 1) * n], o, log);
            }
        });
    }
    Tensor::from_buf(out, x.shape().to_vec())
}

fn softmax_row<T: Float>(x: &[T], o: &mut [T], log: bool) {
    let mut m = simd::fold(x, x[0], |a: T, b: T| a.max_of(b));
    if m == T::neg_infinity() {
        m = T::zero();
    }
    simd::map1(o, x, |v: T| v.sub(m));
    T::exp_inplace(o);
    let s = simd::fold(o, T::zero(), |a: T, b: T| a.add(b));
    if log {
        let logsum = s.ln();
        simd::map1(o, x, |v: T| v.sub(m).sub(logsum));
    } else {
        let inv = T::one().div(s);
        for v in o.iter_mut() {
            *v = v.mul(inv);
        }
    }
}

// ------------------------------------------------------------------ copies and gathers

/// Copy `src` into `dst` at a strided region (offset/strides in `dst`).
pub(crate) fn copy_into<T: Elem>(
    dst: &mut [T],
    dst_off: usize,
    dst_strides: &[isize],
    src: &Tensor,
) {
    crate::copies::record("tensor region copy", "assemble or replace tensor region", src.numel() * src.dtype().size_of());
    let sd = src.data::<T>();
    walk(
        src.shape(),
        [dst_strides, src.strides()],
        [dst_off, src.offset()],
        |off, len, st| {
            if st[0] == 1 && st[1] == 1 {
                dst[off[0]..off[0] + len].copy_from_slice(&sd[off[1]..off[1] + len]);
            } else {
                for i in 0..len {
                    dst[at(off[0], i, st[0])] = sd[at(off[1], i, st[1])];
                }
            }
        },
    );
}

/// Zeros of `in_shape` with `g` written into the region selected by `idx`.
pub(crate) fn scatter_slice(g: &Tensor, in_shape: &[usize], idx: &[Idx]) -> Result<Tensor> {
    let cs = contiguous_strides(in_shape);
    let (rshape, rstrides, roff) = Tensor::slice_meta(in_shape, &cs, 0, idx)?;
    if rshape.as_slice() != g.shape() {
        bail!(
            Shape,
            "internal: slice grad shape {:?} vs region {:?}",
            g.shape(),
            rshape
        )
    }
    Ok(with_dtype!(g.dtype(), T => {
        let mut out = ABuf::<T>::zeroed(numel(in_shape));
        copy_into::<T>(&mut out, roff, &rstrides, g);
        Tensor::from_buf(out, in_shape.to_vec())
    }))
}

/// Concatenate along `axis` (already normalised).
pub(crate) fn concat_raw(ts: &[&Tensor], axis: usize) -> Result<Tensor> {
    let first = ts[0];
    let mut shape = first.shape().to_vec();
    let mut total = 0;
    for t in ts {
        if t.dtype() != first.dtype() {
            bail!(
                DType,
                "concatenate: dtype mismatch ({} vs {})",
                first.dtype(),
                t.dtype()
            )
        }
        if t.ndim() != first.ndim()
            || t.shape()
                .iter()
                .enumerate()
                .any(|(i, &d)| i != axis && d != first.shape()[i])
        {
            bail_shapes!(
                Shape,
                first.shape(),
                t.shape(),
                "concatenate: shapes {:?} and {:?} differ outside axis {}",
                first.shape(),
                t.shape(),
                axis
            )
        }
        total += t.shape()[axis];
    }
    shape[axis] = total;
    let os = contiguous_strides(&shape);
    Ok(with_dtype!(first.dtype(), T => {
        let mut out = T::out_buf(numel(&shape));
        let mut cum = 0;
        for t in ts {
            copy_into::<T>(&mut out, cum * os[axis] as usize, &os, t);
            cum += t.shape()[axis];
        }
        Tensor::from_buf(out, shape.clone())
    }))
}

/// Integer index values of `idx` (i32/i64), wrapped (negative counts from the
/// end) and range-checked against `d`.
pub(crate) fn index_values(idx: &Tensor, d: usize) -> Result<Vec<usize>> {
    if !idx.dtype().is_int() {
        bail!(
            DType,
            "indices must be an integer tensor, got {}",
            idx.dtype()
        )
    }
    let raw: Vec<i64> = match idx.dtype() {
        DType::I64 => idx.to_vec::<i64>()?,
        _ => idx.to_vec::<i32>()?.into_iter().map(|v| v as i64).collect(),
    };
    raw.into_iter()
        .map(|v| {
            let j = if v < 0 { v + d as i64 } else { v };
            if j < 0 || j >= d as i64 {
                bail!(Index, "index {} out of range for axis of size {}", v, d)
            }
            Ok(j as usize)
        })
        .collect()
}

/// NumPy `take(x, idx, axis)`: shape `x[:axis] + idx.shape + x[axis+1:]`.
pub(crate) fn take_raw(x: &Tensor, idx: &[usize], idx_shape: &[usize], axis: usize) -> Tensor {
    let (outer, _n, inner, _) = split_axis(x.shape(), Some(axis));
    crate::copies::record("take", "gather indexed tensor rows", outer * idx.len() * inner * x.dtype().size_of());
    let mut shape = x.shape()[..axis].to_vec();
    shape.extend_from_slice(idx_shape);
    shape.extend_from_slice(&x.shape()[axis + 1..]);
    let xc = x.contiguous();
    let n = x.shape()[axis];
    with_dtype!(x.dtype(), T => {
        let src = xc.contig_slice::<T>();
        let mut out = T::out_buf(outer * idx.len() * inner);
        let mut p = 0;
        for o in 0..outer {
            for &j in idx {
                let s = (o * n + j) * inner;
                out[p..p + inner].copy_from_slice(&src[s..s + inner]);
                p += inner;
            }
        }
        Tensor::from_buf(out, shape)
    })
}

/// Adjoint of [`take_raw`]: zeros of `in_shape` plus `g` rows added at `idx`.
pub(crate) fn index_add_raw(g: &Tensor, idx: &[usize], in_shape: &[usize], axis: usize) -> Tensor {
    let (outer, n, inner, _) = split_axis(in_shape, Some(axis));
    let gc = g.contiguous();
    with_dtype!(g.dtype(), T => {
        let gs = gc.contig_slice::<T>();
        let mut out = ABuf::<T>::zeroed(numel(in_shape));
        let mut p = 0;
        for o in 0..outer {
            for &j in idx {
                let d = (o * n + j) * inner;
                for k in 0..inner {
                    out[d + k] = add_elem(out[d + k], gs[p + k]);
                }
                p += inner;
            }
        }
        Tensor::from_buf(out, in_shape.to_vec())
    })
}

#[inline(always)]
fn add_elem<T: Elem>(a: T, b: T) -> T {
    T::from_f64(a.to_f64() + b.to_f64())
}

/// Row-major positions (over the mask's shape) where `mask` is true.
pub(crate) fn mask_positions(mask: &Tensor) -> Vec<usize> {
    let mc = mask.contiguous();
    mc.contig_slice::<bool>()
        .iter()
        .enumerate()
        .filter(|(_, &m)| m)
        .map(|(i, _)| i)
        .collect()
}

// ------------------------------------------------------------------ matmul

/// Batched matmul for tensors with ndim >= 2 (batch dims broadcast, NumPy rule).
pub(crate) fn matmul_raw(a: &Tensor, b: &Tensor) -> Result<Tensor> {
    let _profile_timer = crate::profile::kernel(|| "matmul".into(), (2 * a.numel() * b.shape().last().copied().unwrap_or(1)) as u64);
    if a.dtype() != b.dtype() {
        bail_shapes!(
            DType,
            a.shape(),
            b.shape(),
            "matmul: dtype mismatch ({} vs {})",
            a.dtype(),
            b.dtype()
        )
    }
    let (na, nb) = (a.ndim(), b.ndim());
    let (m, k) = (a.shape()[na - 2], a.shape()[na - 1]);
    let (k2, n) = (b.shape()[nb - 2], b.shape()[nb - 1]);
    if k != k2 {
        bail_shapes!(
            Matmul,
            a.shape(),
            b.shape(),
            "matmul: inner dims differ: {:?} @ {:?} ({} vs {})",
            a.shape(),
            b.shape(),
            k,
            k2
        )
    }
    let batch = crate::shape::broadcast_shapes(&a.shape()[..na - 2], &b.shape()[..nb - 2])
        .map_err(|e| e.with_shapes(a.shape(), b.shape()))?;
    let mut ashape = batch.clone();
    ashape.extend([m, k]);
    let mut bshape = batch.clone();
    bshape.extend([k, n]);
    let ae = a.broadcast_raw(&ashape)?;
    let be = b.broadcast_raw(&bshape)?;
    match a.dtype() {
        DType::F32 => Ok(mm_typed::<f32>(&ae, &be, &batch, m, n, k)),
        DType::F64 => Ok(mm_typed::<f64>(&ae, &be, &batch, m, n, k)),
        DType::I32 => Ok(mm_typed::<i32>(&ae, &be, &batch, m, n, k)),
        DType::I64 => Ok(mm_typed::<i64>(&ae, &be, &batch, m, n, k)),
        DType::Bool => bail!(DType, "matmul on bool tensors; use astype first"),
    }
}

fn mm_typed<T: GemmElem>(
    a: &Tensor,
    b: &Tensor,
    batch: &[usize],
    m: usize,
    n: usize,
    k: usize,
) -> Tensor {
    let nb = batch.len();
    let mut out = T::out_buf(numel(batch) * m * n);
    let (ad, bd) = (a.data::<T>(), b.data::<T>());
    let (ars, acs) = (a.strides()[nb], a.strides()[nb + 1]);
    let (brs, bcs) = (b.strides()[nb], b.strides()[nb + 1]);
    let optr = out.as_mut_ptr();
    let mut bi = 0;
    walk(
        batch,
        [&a.strides()[..nb], &b.strides()[..nb]],
        [a.offset(), b.offset()],
        |off, len, st| {
            for i in 0..len {
                unsafe {
                    gemm(
                        m,
                        n,
                        k,
                        MatRef {
                            ptr: ad.as_ptr().wrapping_add(at(off[0], i, st[0])),
                            rs: ars,
                            cs: acs,
                        },
                        MatRef {
                            ptr: bd.as_ptr().wrapping_add(at(off[1], i, st[1])),
                            rs: brs,
                            cs: bcs,
                        },
                        optr.wrapping_add(bi * m * n),
                        n,
                    );
                }
                bi += 1;
            }
        },
    );
    let mut shape = batch.to_vec();
    shape.extend([m, n]);
    Tensor::from_buf(out, shape)
}
