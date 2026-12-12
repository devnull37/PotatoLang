//! Forward kernels on tensors. No autodiff here; see `ops.rs`.
//!
//! Elementwise kernels walk any strided layout (no copies for views) and split
//! the flat output range over the thread pool above `par_min_elems()`.
//! Contiguous and broadcast-scalar runs go through the SIMD helpers.

use crate::dtype::{DType, Elem, Float, Num};
use crate::error::{bail, bail_shapes, Result};
use crate::gemm::{gemm_checked, GemmElem, MatRef};
use crate::pool::{num_threads, par_min_elems, par_range, par_range_aligned, parallel_for};
use crate::shape::{at, broadcast_yukon, contiguous_strides, numel, walk, walk_range};
use crate::simd::{self, ArithOp};
use crate::storage::{ABuf, SyncPtr};
use crate::tensor::{with_dtype, Idx, Tensor};
use std::sync::atomic::{AtomicBool, Ordering};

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

/// Parallel range for compute-heavy transcendentals (`exp`, `gelu`, `log`, `tanh`, `sigmoid`),
/// which have a lower parallel crossover than simple add/mul (~8k elements per chunk).
#[inline]
fn par_heavy_elems(n: usize, f: impl Fn(usize, usize) + Sync) {
    par_range_aligned(n, (par_min_elems() / 4).max(4096), 64, f)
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

#[inline]
fn to_arith_op(op: BinOp) -> Option<ArithOp> {
    match op {
        BinOp::Add => Some(ArithOp::Add),
        BinOp::Sub => Some(ArithOp::Sub),
        BinOp::Mul => Some(ArithOp::Mul),
        BinOp::Div => Some(ArithOp::Div),
        _ => None,
    }
}

/// Direct tensor-scalar binary op with fused finite checking.
/// Returns `(output, any_nonfinite)`.
pub(crate) fn binary_scalar_checked(
    x: &Tensor,
    s: f64,
    op: BinOp,
    swap: bool,
    check_finite: bool,
) -> Result<(Tensor, bool)> {
    let _profile_timer = crate::profile::kernel(|| format!("binary_scalar.{op:?}"), x.numel() as u64);
    macro_rules! int_case {
        ($t:ty) => {{
            let sv = <$t as Elem>::from_f64(s);
            match op {
                BinOp::Div => {
                    let xf = cast(x, DType::F64);
                    return Ok(bin_scalar_f64_checked(&xf, s, BinOp::Div, swap, check_finite));
                }
                BinOp::FloorDiv | BinOp::Mod => {
                    if (!swap && sv == 0) || (swap && any_elem::<$t>(x, |v| v == 0)) {
                        bail!(ZeroDivision, "integer division or modulo by zero")
                    }
                    Ok((bin_scalar_typed::<$t>(x, sv, op, swap), false))
                }
                BinOp::Pow => {
                    if (!swap && sv < 0) || (swap && any_elem::<$t>(x, |v| v < 0)) {
                        bail!(Value, "integers to negative integer powers are not allowed; use a float tensor")
                    }
                    Ok((bin_scalar_typed::<$t>(x, sv, op, swap), false))
                }
                _ => Ok((bin_scalar_typed::<$t>(x, sv, op, swap), false)),
            }
        }};
    }
    match x.dtype() {
        DType::F32 => Ok(bin_scalar_f32_checked(x, s as f32, op, swap, check_finite)),
        DType::F64 => Ok(bin_scalar_f64_checked(x, s, op, swap, check_finite)),
        DType::I32 => int_case!(i32),
        DType::I64 => int_case!(i64),
        DType::Bool => bail!(DType, "arithmetic on bool tensors; use astype(f32) or astype(i64) first"),
    }
}

fn bin_scalar_f64_checked(
    x: &Tensor,
    s: f64,
    op: BinOp,
    swap: bool,
    check_finite: bool,
) -> (Tensor, bool) {
    // Mathematically impossible to create non-finite from finite inputs:
    // finite * s with |s| <= 1, or finite / s with |s| >= 1.
    let no_new_nonfinite = (op == BinOp::Mul && s.is_finite() && s.abs() <= 1.0)
        || (op == BinOp::Div && !swap && s.is_finite() && s.abs() >= 1.0);
    let eff_check = check_finite && !no_new_nonfinite;
    if x.is_contiguous() {
        if let Some(aop) = to_arith_op(op) {
            let n = x.numel();
            let xd = x.data::<f64>();
            let base = x.offset();
            let any_bad = AtomicBool::new(false);
            let out = unsafe {
                ABuf::<f64>::from_uninit_fn(n, |optr| {
                    let optr_s = SyncPtr(optr);
                    par_elems(n, |st, en| {
                        let bad = simd::arith_scalar_f64_checked(
                            aop,
                            optr_s.get().add(st),
                            xd.as_ptr().add(base + st),
                            en - st,
                            s,
                            swap,
                            eff_check,
                        );
                        if bad {
                            any_bad.store(true, Ordering::Relaxed);
                        }
                    });
                })
            };
            return (Tensor::from_buf(out, x.shape()), any_bad.load(Ordering::Relaxed));
        }
        if op == BinOp::Pow && !swap {
            let n = x.numel();
            let xd = x.data::<f64>();
            let base = x.offset();
            let any_bad = AtomicBool::new(false);
            let out = unsafe {
                ABuf::<f64>::from_uninit_fn(n, |optr| {
                    let optr_s = SyncPtr(optr);
                    par_elems(n, |st, en| {
                        let bad = simd::pow_scalar_f64_checked(
                            optr_s.get().add(st),
                            xd.as_ptr().add(base + st),
                            en - st,
                            s,
                            eff_check,
                        );
                        if bad {
                            any_bad.store(true, Ordering::Relaxed);
                        }
                    });
                })
            };
            return (Tensor::from_buf(out, x.shape()), any_bad.load(Ordering::Relaxed));
        }
    }
    let out = bin_scalar_typed::<f64>(x, s, op, swap);
    let bad = eff_check && crate::numerics::bad(&out);
    (out, bad)
}

fn bin_scalar_f32_checked(
    x: &Tensor,
    s: f32,
    op: BinOp,
    swap: bool,
    check_finite: bool,
) -> (Tensor, bool) {
    let no_new_nonfinite = (op == BinOp::Mul && s.is_finite() && s.abs() <= 1.0)
        || (op == BinOp::Div && !swap && s.is_finite() && s.abs() >= 1.0);
    let eff_check = check_finite && !no_new_nonfinite;
    if x.is_contiguous() {
        if let Some(aop) = to_arith_op(op) {
            let n = x.numel();
            let xd = x.data::<f32>();
            let base = x.offset();
            let any_bad = AtomicBool::new(false);
            let out = unsafe {
                ABuf::<f32>::from_uninit_fn(n, |optr| {
                    let optr_s = SyncPtr(optr);
                    par_elems(n, |st, en| {
                        let bad = simd::arith_scalar_f32_checked(
                            aop,
                            optr_s.get().add(st),
                            xd.as_ptr().add(base + st),
                            en - st,
                            s,
                            swap,
                            eff_check,
                        );
                        if bad {
                            any_bad.store(true, Ordering::Relaxed);
                        }
                    });
                })
            };
            return (Tensor::from_buf(out, x.shape()), any_bad.load(Ordering::Relaxed));
        }
        if op == BinOp::Pow && !swap {
            let n = x.numel();
            let xd = x.data::<f32>();
            let base = x.offset();
            let any_bad = AtomicBool::new(false);
            let out = unsafe {
                ABuf::<f32>::from_uninit_fn(n, |optr| {
                    let optr_s = SyncPtr(optr);
                    par_elems(n, |st, en| {
                        let bad = simd::pow_scalar_f32_checked(
                            optr_s.get().add(st),
                            xd.as_ptr().add(base + st),
                            en - st,
                            s,
                            eff_check,
                        );
                        if bad {
                            any_bad.store(true, Ordering::Relaxed);
                        }
                    });
                })
            };
            return (Tensor::from_buf(out, x.shape()), any_bad.load(Ordering::Relaxed));
        }
    }
    let out = bin_scalar_typed::<f32>(x, s, op, swap);
    let bad = eff_check && crate::numerics::bad(&out);
    (out, bad)
}

fn bin_scalar_typed<T: Num>(x: &Tensor, s: T, op: BinOp, swap: bool) -> Tensor {
    let n = x.numel();
    let xd = x.data::<T>();
    if x.is_contiguous() {
        let base = x.offset();
        let out = unsafe {
            ABuf::<T>::from_uninit_fn(n, |optr| {
                let optr_s = SyncPtr(optr);
                par_elems(n, |st, en| {
                    let len = en - st;
                    let dst = optr_s.get().add(st);
                    let src = xd.as_ptr().add(base + st);
                    bin_scalar_ptr(op, dst, src, len, s, swap);
                });
            })
        };
        return Tensor::from_buf(out, x.shape());
    }
    let os = crate::shape::contiguous_strides_small(x.shape());
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(n, |optr| {
            let optr_s = SyncPtr(optr);
            par_elems(n, |st, en| {
                walk_range(
                    x.shape(),
                    [&os, x.strides()],
                    [0, x.offset()],
                    st,
                    en,
                    |off, len, stride| {
                        let dst = optr_s.get().add(off[0]);
                        if stride[1] == 1 {
                            bin_scalar_ptr(op, dst, xd.as_ptr().add(off[1]), len, s, swap);
                        } else {
                            for i in 0..len {
                                let v = xd[at(off[1], i, stride[1])];
                                let (a, b) = if swap { (s, v) } else { (v, s) };
                                dst.add(i).write(eval_bin(op, a, b));
                            }
                        }
                    },
                );
            });
        })
    };
    Tensor::from_buf(out, x.shape())
}

#[inline(always)]
fn eval_bin<T: Num>(op: BinOp, x: T, y: T) -> T {
    match op {
        BinOp::Add => x.add(y),
        BinOp::Sub => x.sub(y),
        BinOp::Mul => x.mul(y),
        BinOp::Div => x.div(y),
        BinOp::FloorDiv => x.floor_div(y),
        BinOp::Mod => x.floor_mod(y),
        BinOp::Pow => x.pow(y),
        BinOp::Maximum => if x != x || x > y { x } else { y },
        BinOp::Minimum => if x != x || x < y { x } else { y },
    }
}

#[inline]
unsafe fn bin_scalar_ptr<T: Num>(op: BinOp, o: *mut T, a: *const T, n: usize, s: T, swap: bool) {
    macro_rules! go {
        ($f:expr) => {{
            let f = $f;
            if swap {
                simd::map1_ptr(o, a, n, move |v| f(s, v))
            } else {
                simd::map1_ptr(o, a, n, move |v| f(v, s))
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
        BinOp::Maximum => go!(|x: T, y: T| if x != x || x > y { x } else { y }),
        BinOp::Minimum => go!(|x: T, y: T| if x != x || x < y { x } else { y }),
    }
}

#[inline]
unsafe fn bin_contig_ptr<T: Num>(op: BinOp, o: *mut T, a: *const T, b: *const T, n: usize) {
    match op {
        BinOp::Add => simd::map2_ptr(o, a, b, n, |x: T, y: T| x.add(y)),
        BinOp::Sub => simd::map2_ptr(o, a, b, n, |x: T, y: T| x.sub(y)),
        BinOp::Mul => simd::map2_ptr(o, a, b, n, |x: T, y: T| x.mul(y)),
        BinOp::Div => simd::map2_ptr(o, a, b, n, |x: T, y: T| x.div(y)),
        BinOp::FloorDiv => simd::map2_ptr(o, a, b, n, |x: T, y: T| x.floor_div(y)),
        BinOp::Mod => simd::map2_ptr(o, a, b, n, |x: T, y: T| x.floor_mod(y)),
        BinOp::Pow => simd::map2_ptr(o, a, b, n, |x: T, y: T| x.pow(y)),
        BinOp::Maximum => simd::map2_ptr(o, a, b, n, |x: T, y: T| if x != x || x > y { x } else { y }),
        BinOp::Minimum => simd::map2_ptr(o, a, b, n, |x: T, y: T| if x != x || x < y { x } else { y }),
    }
}

pub(crate) fn binary(a: &Tensor, b: &Tensor, op: BinOp) -> Result<Tensor> {
    binary_checked(a, b, op, false).map(|(t, _)| t)
}

pub(crate) fn binary_checked(
    a: &Tensor,
    b: &Tensor,
    op: BinOp,
    check_finite: bool,
) -> Result<(Tensor, bool)> {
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
    // Fast path: 0-d scalar operand (skips gather_friendly, broadcast_raw, walk_range).
    if b.ndim() == 0 && a.dtype().is_float() {
        let s = match a.dtype() {
            DType::F32 => b.data::<f32>()[b.offset()] as f64,
            DType::F64 => b.data::<f64>()[b.offset()],
            _ => unreachable!(),
        };
        return binary_scalar_checked(a, s, op, false, check_finite);
    }
    if a.ndim() == 0 && b.dtype().is_float() {
        let s = match b.dtype() {
            DType::F32 => a.data::<f32>()[a.offset()] as f64,
            DType::F64 => a.data::<f64>()[a.offset()],
            _ => unreachable!(),
        };
        return binary_scalar_checked(b, s, op, true, check_finite);
    }
    // Fast path: equal shape and both contiguous (skips broadcast_yukon/gather_friendly/walk_range).
    if a.shape() == b.shape() && a.is_contiguous() && b.is_contiguous() {
        macro_rules! int_fast {
            ($t:ty) => {{
                match op {
                    BinOp::Div => {
                        let (af, bf) = (cast(a, DType::F64), cast(b, DType::F64));
                        return Ok(bin_contig_f64_checked(&af, &bf, BinOp::Div, check_finite));
                    }
                    BinOp::FloorDiv | BinOp::Mod if b.contig_slice::<$t>().iter().any(|&v| v == 0) => {
                        bail!(ZeroDivision, "integer division or modulo by zero")
                    }
                    BinOp::Pow if b.contig_slice::<$t>().iter().any(|&v| v < 0) => {
                        bail!(Value, "integers to negative integer powers are not allowed; use a float tensor")
                    }
                    _ => Ok((bin_contig_typed::<$t>(a, b, op), false)),
                }
            }};
        }
        return match a.dtype() {
            DType::F32 => Ok(bin_contig_f32_checked(a, b, op, check_finite)),
            DType::F64 => Ok(bin_contig_f64_checked(a, b, op, check_finite)),
            DType::I32 => int_fast!(i32),
            DType::I64 => int_fast!(i64),
            DType::Bool => bail!(DType, "arithmetic on bool tensors; use astype(f32) or astype(i64) first"),
        };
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
                    let out = bin_typed::<f64>(&af, &bf, &shape, BinOp::Div);
                    let bad = check_finite && crate::numerics::bad(&out);
                    return Ok((out, bad));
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
                _ => Ok((bin_typed::<$t>(&ae, &be, &shape, op), false)),
            }
        }};
    }
    match a.dtype() {
        DType::F32 => {
            let out = bin_typed::<f32>(&ae, &be, &shape, op);
            let bad = check_finite && crate::numerics::bad(&out);
            Ok((out, bad))
        }
        DType::F64 => {
            let out = bin_typed::<f64>(&ae, &be, &shape, op);
            let bad = check_finite && crate::numerics::bad(&out);
            Ok((out, bad))
        }
        DType::I32 => int_case!(i32),
        DType::I64 => int_case!(i64),
        DType::Bool => bail!(
            DType,
            "arithmetic on bool tensors; use astype(f32) or astype(i64) first"
        ),
    }
}

fn bin_contig_f64_checked(a: &Tensor, b: &Tensor, op: BinOp, check_finite: bool) -> (Tensor, bool) {
    let n = a.numel();
    let (ad, bd) = (a.contig_slice::<f64>(), b.contig_slice::<f64>());
    if let Some(aop) = to_arith_op(op) {
        let any_bad = AtomicBool::new(false);
        let out = unsafe {
            ABuf::<f64>::from_uninit_fn(n, |optr| {
                let optr_s = SyncPtr(optr);
                par_elems(n, |s, e| {
                    let bad = simd::arith_contig_f64_checked(
                        aop,
                        optr_s.get().add(s),
                        ad.as_ptr().add(s),
                        bd.as_ptr().add(s),
                        e - s,
                        check_finite,
                    );
                    if bad {
                        any_bad.store(true, Ordering::Relaxed);
                    }
                });
            })
        };
        return (Tensor::from_buf(out, a.shape()), any_bad.load(Ordering::Relaxed));
    }
    if op == BinOp::Pow {
        let any_bad = AtomicBool::new(false);
        let out = unsafe {
            ABuf::<f64>::from_uninit_fn(n, |optr| {
                let optr_s = SyncPtr(optr);
                par_elems(n, |s, e| {
                    let bad = simd::pow_contig_f64_checked(
                        optr_s.get().add(s),
                        ad.as_ptr().add(s),
                        bd.as_ptr().add(s),
                        e - s,
                        check_finite,
                    );
                    if bad {
                        any_bad.store(true, Ordering::Relaxed);
                    }
                });
            })
        };
        return (Tensor::from_buf(out, a.shape()), any_bad.load(Ordering::Relaxed));
    }
    let out = bin_contig_typed::<f64>(a, b, op);
    let bad = check_finite && crate::numerics::bad(&out);
    (out, bad)
}

fn bin_contig_f32_checked(a: &Tensor, b: &Tensor, op: BinOp, check_finite: bool) -> (Tensor, bool) {
    let n = a.numel();
    let (ad, bd) = (a.contig_slice::<f32>(), b.contig_slice::<f32>());
    if let Some(aop) = to_arith_op(op) {
        let any_bad = AtomicBool::new(false);
        let out = unsafe {
            ABuf::<f32>::from_uninit_fn(n, |optr| {
                let optr_s = SyncPtr(optr);
                par_elems(n, |s, e| {
                    let bad = simd::arith_contig_f32_checked(
                        aop,
                        optr_s.get().add(s),
                        ad.as_ptr().add(s),
                        bd.as_ptr().add(s),
                        e - s,
                        check_finite,
                    );
                    if bad {
                        any_bad.store(true, Ordering::Relaxed);
                    }
                });
            })
        };
        return (Tensor::from_buf(out, a.shape()), any_bad.load(Ordering::Relaxed));
    }
    if op == BinOp::Pow {
        let any_bad = AtomicBool::new(false);
        let out = unsafe {
            ABuf::<f32>::from_uninit_fn(n, |optr| {
                let optr_s = SyncPtr(optr);
                par_elems(n, |s, e| {
                    let bad = simd::pow_contig_f32_checked(
                        optr_s.get().add(s),
                        ad.as_ptr().add(s),
                        bd.as_ptr().add(s),
                        e - s,
                        check_finite,
                    );
                    if bad {
                        any_bad.store(true, Ordering::Relaxed);
                    }
                });
            })
        };
        return (Tensor::from_buf(out, a.shape()), any_bad.load(Ordering::Relaxed));
    }
    let out = bin_contig_typed::<f32>(a, b, op);
    let bad = check_finite && crate::numerics::bad(&out);
    (out, bad)
}

fn bin_contig_typed<T: Num>(a: &Tensor, b: &Tensor, op: BinOp) -> Tensor {
    let n = a.numel();
    let (ad, bd) = (a.contig_slice::<T>(), b.contig_slice::<T>());
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(n, |optr| {
            let optr_s = SyncPtr(optr);
            par_elems(n, |s, e| {
                bin_contig_ptr(op, optr_s.get().add(s), ad.as_ptr().add(s), bd.as_ptr().add(s), e - s);
            });
        })
    };
    Tensor::from_buf(out, a.shape())
}

fn bin_typed<T: Num>(a: &Tensor, b: &Tensor, shape: &[usize], op: BinOp) -> Tensor {
    let n = numel(shape);
    let (ad, bd) = (a.data::<T>(), b.data::<T>());
    let os = crate::shape::contiguous_strides_small(shape);
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(n, |optr| {
            let optr_s = SyncPtr(optr);
            par_elems(n, |s, e| {
                walk_range(
                    shape,
                    [&os, a.strides(), b.strides()],
                    [0, a.offset(), b.offset()],
                    s,
                    e,
                    |off, len, st| {
                        bin_run_ptr(op, optr_s.get().add(off[0]), len, ad, off[1], st[1], bd, off[2], st[2]);
                    },
                );
            });
        })
    };
    Tensor::from_buf(out, shape)
}

#[allow(clippy::too_many_arguments)]
unsafe fn bin_run_ptr<T: Num>(
    op: BinOp,
    o: *mut T,
    n: usize,
    a: &[T],
    ao: usize,
    sa: isize,
    b: &[T],
    bo: usize,
    sb: isize,
) {
    if sa == 1 && sb == 1 {
        bin_contig_ptr(op, o, a.as_ptr().add(ao), b.as_ptr().add(bo), n);
    } else if sa == 1 && sb == 0 {
        bin_scalar_ptr(op, o, a.as_ptr().add(ao), n, b[bo], false);
    } else if sa == 0 && sb == 1 {
        bin_scalar_ptr(op, o, b.as_ptr().add(bo), n, a[ao], true);
    } else {
        for i in 0..n {
            o.add(i).write(eval_bin(op, a[at(ao, i, sa)], b[at(bo, i, sb)]));
        }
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
    use std::any::TypeId;
    let n = numel(shape);
    let mut out = ABuf::<bool>::zeroed(n);
    let (ad, bd) = (a.data::<T>(), b.data::<T>());
    let f: fn(T, T) -> bool = match op {
        CmpOp::Eq => |x: T, y: T| x == y,
        CmpOp::Ne => |x: T, y: T| x != y,
        CmpOp::Lt => |x: T, y: T| x < y,
        CmpOp::Le => |x: T, y: T| x <= y,
        CmpOp::Gt => |x: T, y: T| x > y,
        CmpOp::Ge => |x: T, y: T| x >= y,
    };
    let optr = SyncPtr(out.as_mut_ptr());
    let run_contig = |o: &mut [bool], ao: usize, bo: usize, len: usize| {
        if TypeId::of::<T>() == TypeId::of::<f32>() {
            let a_s = unsafe { std::slice::from_raw_parts(ad.as_ptr().add(ao) as *const f32, len) };
            let b_s = unsafe { std::slice::from_raw_parts(bd.as_ptr().add(bo) as *const f32, len) };
            simd::cmp_f32_contig(a_s, b_s, o, op);
        } else if TypeId::of::<T>() == TypeId::of::<f64>() {
            let a_s = unsafe { std::slice::from_raw_parts(ad.as_ptr().add(ao) as *const f64, len) };
            let b_s = unsafe { std::slice::from_raw_parts(bd.as_ptr().add(bo) as *const f64, len) };
            simd::cmp_f64_contig(a_s, b_s, o, op);
        } else {
            simd::map2(o, &ad[ao..ao + len], &bd[bo..bo + len], f);
        }
    };
    if a.is_contiguous() && b.is_contiguous() && a.shape() == shape && b.shape() == shape {
        let (ao0, bo0) = (a.offset(), b.offset());
        par_elems(n, |s, e| {
            let o = unsafe { out_slice(optr, s, e - s) };
            run_contig(o, ao0 + s, bo0 + s, e - s);
        });
        return Tensor::from_buf(out, shape);
    }
    let os = crate::shape::contiguous_strides_small(shape);
    par_elems(n, |s, e| {
        walk_range(
            shape,
            [&os, a.strides(), b.strides()],
            [0, a.offset(), b.offset()],
            s,
            e,
            |off, len, st| {
                let o = unsafe { out_slice(optr, off[0], len) };
                if st[1] == 1 && st[2] == 1 {
                    run_contig(o, off[1], off[2], len);
                } else {
                    for (i, v) in o.iter_mut().enumerate() {
                        *v = f(ad[at(off[1], i, st[1])], bd[at(off[2], i, st[2])]);
                    }
                }
            },
        );
    });
    Tensor::from_buf(out, shape)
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
    let os = crate::shape::contiguous_strides_small(&shape);
    let n = numel(&shape);
    Ok(with_dtype!(a.dtype(), T => {
        let mut out = T::out_buf(n);
        let (cd, ad, bd) = (ce.data::<bool>(), ae.data::<T>(), be.data::<T>());
        let optr = SyncPtr(out.as_mut_ptr());
        par_elems(n, |s, e| {
            walk_range(&shape, [&os, ce.strides(), ae.strides(), be.strides()], [0, ce.offset(), ae.offset(), be.offset()], s, e, |off, len, st| {
                let o = unsafe { out_slice(optr, off[0], len) };
                if st[1] == 1 && st[2] == 1 && st[3] == 1 && std::any::TypeId::of::<T>() == std::any::TypeId::of::<f32>() {
                    let a_s = unsafe { std::slice::from_raw_parts(ad.as_ptr().add(off[2]) as *const f32, len) };
                    let b_s = unsafe { std::slice::from_raw_parts(bd.as_ptr().add(off[3]) as *const f32, len) };
                    let o_s = unsafe { std::slice::from_raw_parts_mut(o.as_mut_ptr() as *mut f32, len) };
                    simd::where_f32_contig(&cd[off[1]..off[1] + len], a_s, b_s, o_s);
                } else if st[1] == 1 && st[2] == 1 && st[3] == 1 && std::any::TypeId::of::<T>() == std::any::TypeId::of::<f64>() {
                    let a_s = unsafe { std::slice::from_raw_parts(ad.as_ptr().add(off[2]) as *const f64, len) };
                    let b_s = unsafe { std::slice::from_raw_parts(bd.as_ptr().add(off[3]) as *const f64, len) };
                    let o_s = unsafe { std::slice::from_raw_parts_mut(o.as_mut_ptr() as *mut f64, len) };
                    simd::where_f64_contig(&cd[off[1]..off[1] + len], a_s, b_s, o_s);
                } else {
                    for (i, v) in o.iter_mut().enumerate() {
                        *v = if cd[at(off[1], i, st[1])] { ad[at(off[2], i, st[2])] } else { bd[at(off[3], i, st[3])] };
                    }
                }
            });
        });
        Tensor::from_buf(out, shape.as_slice())
    }))
}

// ------------------------------------------------------------------ unary / cast

/// Apply `run(out_run, in_slice_or_gathered)` over every element of `x`.
fn map_unary<S: Elem, D: Elem>(x: &Tensor, run: impl Fn(&mut [D], &[S]) + Sync) -> Tensor {
    let n = x.numel();
    let mut out = D::out_buf(n);
    let src = x.data::<S>();
    let optr = SyncPtr(out.as_mut_ptr());
    if x.is_contiguous() {
        let base = x.offset();
        par_elems(n, |s, e| {
            let o = unsafe { out_slice(optr, s, e - s) };
            run(o, &src[base + s..base + e]);
        });
        return Tensor::from_buf(out, x.shape());
    }
    let os = crate::shape::contiguous_strides_small(x.shape());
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
    Tensor::from_buf(out, x.shape())
}

/// Zero-zeroing unary map into `ABuf::from_uninit_fn` for `D: Num` (skips `calloc` memset!).
fn map_unary_num<S: Elem, D: Num>(x: &Tensor, run_ptr: impl Fn(*mut D, &[S]) + Sync) -> Tensor {
    map_unary_num_with(x, |n, f| par_elems(n, f), run_ptr)
}

fn map_unary_num_with<S: Elem, D: Num>(
    x: &Tensor,
    par_fn: fn(usize, &(dyn Fn(usize, usize) + Sync)),
    run_ptr: impl Fn(*mut D, &[S]) + Sync,
) -> Tensor {
    let n = x.numel();
    let src = x.data::<S>();
    if x.is_contiguous() {
        let base = x.offset();
        let out = unsafe {
            ABuf::<D>::from_uninit_fn(n, |optr| {
                let optr_s = SyncPtr(optr);
                par_fn(n, &|s, e| {
                    run_ptr(optr_s.get().add(s), &src[base + s..base + e]);
                });
            })
        };
        return Tensor::from_buf(out, x.shape());
    }
    let os = crate::shape::contiguous_strides_small(x.shape());
    let out = unsafe {
        ABuf::<D>::from_uninit_fn(n, |optr| {
            let optr_s = SyncPtr(optr);
            par_fn(n, &|s, e| {
                let mut tmp: Vec<S> = Vec::new();
                walk_range(
                    x.shape(),
                    [&os, x.strides()],
                    [0, x.offset()],
                    s,
                    e,
                    |off, len, st| {
                        let o = optr_s.get().add(off[0]);
                        if st[1] == 1 {
                            run_ptr(o, &src[off[1]..off[1] + len]);
                        } else {
                            tmp.clear();
                            tmp.extend((0..len).map(|i| src[at(off[1], i, st[1])]));
                            run_ptr(o, &tmp);
                        }
                    },
                );
            });
        })
    };
    Tensor::from_buf(out, x.shape())
}

pub(crate) fn unary(x: &Tensor, op: UnOp) -> Result<Tensor> {
    unary_checked(x, op, false).map(|(t, _)| t)
}

pub(crate) fn unary_checked(x: &Tensor, op: UnOp, check_finite: bool) -> Result<(Tensor, bool)> {
    let _profile_timer = crate::profile::kernel(|| format!("unary.{op:?}"), x.numel() as u64);
    match x.dtype() {
        DType::F32 => Ok(un_float_checked::<f32>(x, op, check_finite)),
        DType::F64 => Ok(un_float_checked::<f64>(x, op, check_finite)),
        DType::I32 => un_int::<i32>(x, op).map(|t| (t, false)),
        DType::I64 => un_int::<i64>(x, op).map(|t| (t, false)),
        DType::Bool => bail!(DType, "{:?} is not defined for bool tensors", op),
    }
}

fn un_float_checked<T: Float>(x: &Tensor, op: UnOp, check_finite: bool) -> (Tensor, bool) {
    use std::any::TypeId;
    match op {
        UnOp::Neg => (
            map_unary_num::<T, T>(x, |o, a| unsafe { simd::map1_ptr(o, a.as_ptr(), a.len(), |v: T| v.neg()) }),
            false,
        ),
        UnOp::Abs => (
            map_unary_num::<T, T>(x, |o, a| unsafe { simd::map1_ptr(o, a.as_ptr(), a.len(), |v: T| v.abs()) }),
            false,
        ),
        UnOp::Relu => (
            map_unary_num::<T, T>(x, |o, a| unsafe {
                simd::map1_ptr(o, a.as_ptr(), a.len(), |v: T| if v > T::zero() { v } else { T::zero() })
            }),
            false,
        ),
        UnOp::Sqrt => {
            let any_bad = AtomicBool::new(false);
            let out = map_unary_num::<T, T>(x, |o, a| unsafe {
                let bad = if TypeId::of::<T>() == TypeId::of::<f32>() {
                    simd::sqrt_f32_checked(o as *mut f32, a.as_ptr() as *const f32, a.len(), check_finite)
                } else {
                    simd::sqrt_f64_checked(o as *mut f64, a.as_ptr() as *const f64, a.len(), check_finite)
                };
                if bad {
                    any_bad.store(true, Ordering::Relaxed);
                }
            });
            (out, any_bad.load(Ordering::Relaxed))
        }
        UnOp::Exp | UnOp::Sigmoid | UnOp::Log | UnOp::Tanh | UnOp::Gelu => {
            let any_bad = AtomicBool::new(false);
            let out = map_unary_num_with::<T, T>(
                x,
                |n, f| par_heavy_elems(n, f),
                |o, a| unsafe {
                    let bad = match op {
                        UnOp::Exp => T::exp_checked_ptr(a.as_ptr(), o, a.len(), check_finite),
                        UnOp::Sigmoid => T::sigmoid_checked_ptr(a.as_ptr(), o, a.len(), check_finite),
                        UnOp::Gelu => T::gelu_checked_ptr(a.as_ptr(), o, a.len(), check_finite),
                        UnOp::Log => {
                            T::log_ptr(a.as_ptr(), o, a.len());
                            check_finite && T::simd_bad_slice(std::slice::from_raw_parts(o, a.len()))
                        }
                        UnOp::Tanh => {
                            T::tanh_ptr(a.as_ptr(), o, a.len());
                            check_finite && T::simd_bad_slice(std::slice::from_raw_parts(o, a.len()))
                        }
                        _ => unreachable!(),
                    };
                    if bad {
                        any_bad.store(true, Ordering::Relaxed);
                    }
                },
            );
            (out, any_bad.load(Ordering::Relaxed))
        }
    }
}

fn un_int<T: Num>(x: &Tensor, op: UnOp) -> Result<Tensor> {
    Ok(match op {
        UnOp::Neg => map_unary_num::<T, T>(x, |o, a| unsafe { simd::map1_ptr(o, a.as_ptr(), a.len(), |v: T| v.neg()) }),
        UnOp::Abs => map_unary_num::<T, T>(x, |o, a| unsafe { simd::map1_ptr(o, a.as_ptr(), a.len(), |v: T| v.abs()) }),
        UnOp::Relu => map_unary_num::<T, T>(x, |o, a| unsafe {
            simd::map1_ptr(o, a.as_ptr(), a.len(), |v: T| if v > T::zero() { v } else { T::zero() })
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
    // Fast uninitialized numeric cast paths for common conversions (i64<->f64, i32<->f32, i32->f64, f32<->f64).
    match (x.dtype(), dt) {
        (DType::I64, DType::F64) => {
            return map_unary_num::<i64, f64>(x, |o, a| unsafe {
                simd::cast_i64_to_f64_ptr(a.as_ptr(), o, a.len());
            });
        }
        (DType::F64, DType::I64) => {
            return map_unary_num::<f64, i64>(x, |o, a| unsafe {
                simd::cast_f64_to_i64_ptr(a.as_ptr(), o, a.len());
            });
        }
        (DType::I32, DType::F32) => {
            return map_unary_num::<i32, f32>(x, |o, a| unsafe {
                simd::cast_i32_to_f32_ptr(a.as_ptr(), o, a.len());
            });
        }
        (DType::F32, DType::I32) => {
            return map_unary_num::<f32, i32>(x, |o, a| unsafe {
                simd::cast_f32_to_i32_ptr(a.as_ptr(), o, a.len());
            });
        }
        (DType::I32, DType::F64) => {
            return map_unary_num::<i32, f64>(x, |o, a| unsafe {
                let out = std::slice::from_raw_parts_mut(o as *mut std::mem::MaybeUninit<f64>, a.len());
                cast_i32_to_f64_uninit(a, out);
            });
        }
        (DType::F32, DType::F64) => {
            return map_unary_num::<f32, f64>(x, |o, a| unsafe { simd::map1_ptr(o, a.as_ptr(), a.len(), |v: f32| v as f64) });
        }
        (DType::F64, DType::F32) => {
            return map_unary_num::<f64, f32>(x, |o, a| unsafe { simd::map1_ptr(o, a.as_ptr(), a.len(), |v: f64| v as f32) });
        }
        _ => {}
    }
    with_dtype!(x.dtype(), S => with_dtype!(dt, D => {
        map_unary::<S, D>(x, |o, a| cast_run::<S, D>(o, a))
    }))
}

#[inline]
fn cast_i32_to_f64_uninit(a: &[i32], o: &mut [std::mem::MaybeUninit<f64>]) {
    #[cfg(target_arch = "x86_64")]
    if crate::cpu::has_avx2_fma() {
        unsafe {
            cast_i32_to_f64_avx2_ptr(a.as_ptr(), o.as_mut_ptr() as *mut f64, a.len());
        }
        return;
    }
    for (dst, &v) in o.iter_mut().zip(a) {
        dst.write(v as f64);
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cast_i32_to_f64_avx2_ptr(a: *const i32, o: *mut f64, n: usize) {
    use std::arch::x86_64::*;
    let mut i = 0;
    while i + 4 <= n {
        let v = _mm_loadu_si128(a.add(i) as *const __m128i);
        _mm256_storeu_pd(o.add(i), _mm256_cvtepi32_pd(v));
        i += 4;
    }
    while i < n {
        o.add(i).write(*a.add(i) as f64);
        i += 1;
    }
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
    } else if TypeId::of::<S>() == TypeId::of::<i64>() && TypeId::of::<D>() == TypeId::of::<f64>() {
        let a: &[i64] = unsafe { &*(a as *const [S] as *const [i64]) };
        let o: &mut [f64] = unsafe { &mut *(o as *mut [D] as *mut [f64]) };
        simd::cast_i64_to_f64(a, o);
    } else if TypeId::of::<S>() == TypeId::of::<i32>() && TypeId::of::<D>() == TypeId::of::<f64>() {
        let a: &[i32] = unsafe { &*(a as *const [S] as *const [i32]) };
        let o: &mut [f64] = unsafe { &mut *(o as *mut [D] as *mut [f64]) };
        simd::cast_i32_to_f64(a, o);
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

/// Parallel-capable `max(|x|)` for `f64` (stays on a single direct AVX2 pass below `par_min_elems`).
#[inline]
pub(crate) fn par_abs_max_f64(x: &[f64]) -> f64 {
    if x.len() < par_min_elems() || num_threads() <= 1 || crate::budget::is_active() {
        return simd::abs_max_f64(x);
    }
    tree_fold_with(x, 0.0f64, simd::abs_max_f64, |a, b| {
        if a.is_nan() || b.is_nan() { f64::NAN } else if a > b { a } else { b }
    })
}

/// Parallel-capable `max(|x|)` for `f32` (stays on a single direct AVX2 pass below `par_min_elems`).
#[inline]
pub(crate) fn par_abs_max_f32(x: &[f32]) -> f32 {
    if x.len() < par_min_elems() || num_threads() <= 1 || crate::budget::is_active() {
        return simd::abs_max_f32(x);
    }
    tree_fold_with(x, 0.0f32, simd::abs_max_f32, |a, b| {
        if a.is_nan() || b.is_nan() { f32::NAN } else if a > b { a } else { b }
    })
}

/// Deterministic tree reduction of a contiguous run: leaves of `RED_BLOCK`
/// elements are folded with SIMD, leaves are combined pairwise. Uses a stack
/// buffer for <= 64 blocks (up to 65,536 elements, zero heap allocation).
fn tree_fold_with<T: Num>(
    x: &[T],
    init: T,
    leaf_fn: impl Fn(&[T]) -> T + Sync,
    combine: impl Fn(T, T) -> T + Copy + Sync,
) -> T {
    let nb = x.len().div_ceil(RED_BLOCK).max(1);
    let leaf = |i: usize| {
        let s = i * RED_BLOCK;
        leaf_fn(&x[s..(s + RED_BLOCK).min(x.len())])
    };
    if nb == 1 {
        return leaf(0);
    }
    if nb <= 64 && (x.len() < par_min_elems() || num_threads() <= 1 || crate::budget::is_active()) {
        let mut parts = [init; 64];
        for (i, p) in parts[..nb].iter_mut().enumerate() {
            *p = leaf(i);
        }
        return pairwise(&parts[..nb], combine);
    }
    let mut parts = vec![init; nb];
    if x.len() >= par_min_elems() && num_threads() > 1 && !crate::budget::is_active() {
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
    pairwise(&parts, combine)
}

pub(crate) fn tree_fold_op<T: Num>(x: &[T], init: T, op: RedOp) -> T {
    use std::any::TypeId;
    match op {
        RedOp::Sum => {
            if TypeId::of::<T>() == TypeId::of::<f32>() {
                let xs = unsafe { &*(x as *const [T] as *const [f32]) };
                let nb = xs.len().div_ceil(RED_BLOCK).max(1);
                let r = if nb <= 64 && (xs.len() < par_min_elems() || num_threads() <= 1 || crate::budget::is_active()) {
                    let mut parts = [0.0f32; 64];
                    simd::sum_leaves_f32(xs, RED_BLOCK, &mut parts[..nb]);
                    pairwise(&parts[..nb], |a, b| a + b)
                } else {
                    tree_fold_with(xs, 0.0f32, simd::sum_f32, |a, b| a + b)
                };
                return unsafe { std::mem::transmute_copy(&r) };
            }
            if TypeId::of::<T>() == TypeId::of::<f64>() {
                let xs = unsafe { &*(x as *const [T] as *const [f64]) };
                let nb = xs.len().div_ceil(RED_BLOCK).max(1);
                let r = if nb <= 64 && (xs.len() < par_min_elems() || num_threads() <= 1 || crate::budget::is_active()) {
                    let mut parts = [0.0f64; 64];
                    simd::sum_leaves_f64(xs, RED_BLOCK, &mut parts[..nb]);
                    pairwise(&parts[..nb], |a, b| a + b)
                } else {
                    tree_fold_with(xs, 0.0f64, simd::sum_f64, |a, b| a + b)
                };
                return unsafe { std::mem::transmute_copy(&r) };
            }
            tree_fold_with(x, init, |s| simd::fold(s, init, |a, b| a.add(b)), |a, b| a.add(b))
        }
        RedOp::Prod => {
            tree_fold_with(x, init, |s| simd::fold(s, init, |a, b| a.mul(b)), |a, b| a.mul(b))
        }
        RedOp::Max => {
            let comb = |a: T, b: T| if a != a || a > b { a } else { b };
            if TypeId::of::<T>() == TypeId::of::<f32>() {
                let xs = unsafe { &*(x as *const [T] as *const [f32]) };
                let iv: f32 = unsafe { std::mem::transmute_copy(&init) };
                let r = tree_fold_with(xs, iv, |s| simd::max_f32(s, iv), |a, b| if a != a || a > b { a } else { b });
                return unsafe { std::mem::transmute_copy(&r) };
            }
            if TypeId::of::<T>() == TypeId::of::<f64>() {
                let xs = unsafe { &*(x as *const [T] as *const [f64]) };
                let iv: f64 = unsafe { std::mem::transmute_copy(&init) };
                let r = tree_fold_with(xs, iv, |s| simd::max_f64(s, iv), |a, b| if a != a || a > b { a } else { b });
                return unsafe { std::mem::transmute_copy(&r) };
            }
            tree_fold_with(x, init, |s| simd::fold(s, init, comb), comb)
        }
        RedOp::Min => {
            let comb = |a: T, b: T| if a != a || a < b { a } else { b };
            if TypeId::of::<T>() == TypeId::of::<f32>() {
                let xs = unsafe { &*(x as *const [T] as *const [f32]) };
                let iv: f32 = unsafe { std::mem::transmute_copy(&init) };
                let r = tree_fold_with(xs, iv, |s| simd::min_f32(s, iv), |a, b| if a != a || a < b { a } else { b });
                return unsafe { std::mem::transmute_copy(&r) };
            }
            if TypeId::of::<T>() == TypeId::of::<f64>() {
                let xs = unsafe { &*(x as *const [T] as *const [f64]) };
                let iv: f64 = unsafe { std::mem::transmute_copy(&init) };
                let r = tree_fold_with(xs, iv, |s| simd::min_f64(s, iv), |a, b| if a != a || a < b { a } else { b });
                return unsafe { std::mem::transmute_copy(&r) };
            }
            tree_fold_with(x, init, |s| simd::fold(s, init, comb), comb)
        }
    }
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
            out[0] = tree_fold_op(src, init_of(src), op);
        } else {
            par_range(outer, (par_min_elems() / n).max(1), |s, e| {
                for o in s..e {
                    let row = &src[o * n..(o + 1) * n];
                    let v = tree_fold_op(row, init_of(row), op);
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

/// Softmax (or log-softmax) over the last axis, numerically stable, with optional fused finite check.
pub(crate) fn softmax_last_checked(x: &Tensor, log: bool, check_finite: bool) -> Result<(Tensor, bool)> {
    let _profile_timer = crate::profile::kernel(|| if log { "log_softmax" } else { "softmax" }.into(), (x.numel() * 5) as u64);
    if x.ndim() == 0 {
        bail!(Axis, "softmax needs at least one dimension")
    }
    match x.dtype() {
        DType::F32 => Ok(softmax_typed::<f32>(x, log, check_finite)),
        DType::F64 => Ok(softmax_typed::<f64>(x, log, check_finite)),
        dt => bail!(DType, "softmax needs a float tensor, got {}", dt),
    }
}

fn softmax_typed<T: Float>(x: &Tensor, log: bool, check_finite: bool) -> (Tensor, bool) {
    let n = *x.shape().last().unwrap();
    let owned;
    let xc = if x.is_contiguous() {
        x
    } else {
        owned = x.contiguous();
        &owned
    };
    let src = xc.contig_slice::<T>();
    let any_bad = AtomicBool::new(false);
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(src.len(), |optr| {
            if n > 0 {
                let rows = src.len() / n;
                let optr_s = SyncPtr(optr);
                par_range(rows, (par_min_elems() / 4 / n).max(1), |s, e| {
                    let bad_local = T::softmax_rows_checked(
                        src.as_ptr().add(s * n),
                        optr_s.get().add(s * n),
                        e - s,
                        n,
                        log,
                        check_finite,
                    );
                    if bad_local {
                        any_bad.store(true, Ordering::Relaxed);
                    }
                });
            }
        })
    };
    (Tensor::from_buf(out, x.shape()), any_bad.load(Ordering::Relaxed))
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

/// Fast 1D dot product (zero view/broadcast allocations; uses 4-YMM AVX2+FMA on x86_64).
pub(crate) fn dot_raw(a: &Tensor, b: &Tensor) -> Result<Tensor> {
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
    let k = a.shape()[0];
    if k != b.shape()[0] {
        bail_shapes!(
            Matmul,
            a.shape(),
            b.shape(),
            "matmul: inner dims differ: {:?} @ {:?} ({} vs {})",
            a.shape(),
            b.shape(),
            k,
            b.shape()[0]
        )
    }
    let (sa, sb) = (a.strides()[0], b.strides()[0]);
    let (oa, ob) = (a.offset(), b.offset());
    match a.dtype() {
        DType::F64 => {
            let (ad, bd) = (a.data::<f64>(), b.data::<f64>());
            let v = if sa == 1 && sb == 1 {
                #[cfg(target_arch = "x86_64")]
                if crate::cpu::has_avx2_fma() {
                    unsafe { crate::gemm::dot_f64_avx2(ad.as_ptr().add(oa), bd.as_ptr().add(ob), k) }
                } else {
                    (0..k).fold(0.0f64, |acc, i| acc + ad[oa + i] * bd[ob + i])
                }
                #[cfg(not(target_arch = "x86_64"))]
                {
                    (0..k).fold(0.0f64, |acc, i| acc + ad[oa + i] * bd[ob + i])
                }
            } else {
                (0..k).fold(0.0f64, |acc, i| acc + ad[at(oa, i, sa)] * bd[at(ob, i, sb)])
            };
            Ok(Tensor::from_buf(ABuf::from_slice(&[v]), &[][..]))
        }
        DType::F32 => {
            let (ad, bd) = (a.data::<f32>(), b.data::<f32>());
            let v = if sa == 1 && sb == 1 {
                #[cfg(target_arch = "x86_64")]
                if crate::cpu::has_avx2_fma() {
                    unsafe { crate::gemm::dot_f32_avx2(ad.as_ptr().add(oa), bd.as_ptr().add(ob), k) }
                } else {
                    (0..k).fold(0.0f32, |acc, i| acc + ad[oa + i] * bd[ob + i])
                }
                #[cfg(not(target_arch = "x86_64"))]
                {
                    (0..k).fold(0.0f32, |acc, i| acc + ad[oa + i] * bd[ob + i])
                }
            } else {
                (0..k).fold(0.0f32, |acc, i| acc + ad[at(oa, i, sa)] * bd[at(ob, i, sb)])
            };
            Ok(Tensor::from_buf(ABuf::from_slice(&[v]), &[][..]))
        }
        DType::I32 => {
            let (ad, bd) = (a.data::<i32>(), b.data::<i32>());
            let v = (0..k).fold(0i32, |acc, i| acc.wrapping_add(ad[at(oa, i, sa)].wrapping_mul(bd[at(ob, i, sb)])));
            Ok(Tensor::from_buf(ABuf::from_slice(&[v]), &[][..]))
        }
        DType::I64 => {
            let (ad, bd) = (a.data::<i64>(), b.data::<i64>());
            let v = (0..k).fold(0i64, |acc, i| acc.wrapping_add(ad[at(oa, i, sa)].wrapping_mul(bd[at(ob, i, sb)])));
            Ok(Tensor::from_buf(ABuf::from_slice(&[v]), &[][..]))
        }
        DType::Bool => bail!(DType, "matmul on bool tensors; use astype first"),
    }
}

/// Batched matmul for tensors with ndim >= 2 (batch dims broadcast, NumPy rule),
/// with optional fused in-register finite check.
pub(crate) fn matmul_raw_checked(
    a: &Tensor,
    b: &Tensor,
    check_finite: bool,
) -> Result<(Tensor, bool)> {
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
    // Fast path for plain 2D @ 2D: zero broadcast Vec allocations or view clones!
    if na == 2 && nb == 2 {
        return match a.dtype() {
            DType::F32 => Ok(mm_2d::<f32>(a, b, m, n, k, check_finite)),
            DType::F64 => Ok(mm_2d::<f64>(a, b, m, n, k, check_finite)),
            DType::I32 => Ok(mm_2d::<i32>(a, b, m, n, k, false)),
            DType::I64 => Ok(mm_2d::<i64>(a, b, m, n, k, false)),
            DType::Bool => bail!(DType, "matmul on bool tensors; use astype first"),
        };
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
        DType::F32 => Ok(mm_typed::<f32>(&ae, &be, &batch, m, n, k, check_finite)),
        DType::F64 => Ok(mm_typed::<f64>(&ae, &be, &batch, m, n, k, check_finite)),
        DType::I32 => Ok(mm_typed::<i32>(&ae, &be, &batch, m, n, k, false)),
        DType::I64 => Ok(mm_typed::<i64>(&ae, &be, &batch, m, n, k, false)),
        DType::Bool => bail!(DType, "matmul on bool tensors; use astype first"),
    }
}

fn mm_2d<T: GemmElem>(
    a: &Tensor,
    b: &Tensor,
    m: usize,
    n: usize,
    k: usize,
    check_finite: bool,
) -> (Tensor, bool) {
    let (ad, bd) = (a.data::<T>(), b.data::<T>());
    let (ars, acs) = (a.strides()[0], a.strides()[1]);
    let (brs, bcs) = (b.strides()[0], b.strides()[1]);
    let mut any_bad = false;
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(m * n, |optr| {
            any_bad = gemm_checked(
                m,
                n,
                k,
                MatRef {
                    ptr: ad.as_ptr().wrapping_add(a.offset()),
                    rs: ars,
                    cs: acs,
                },
                MatRef {
                    ptr: bd.as_ptr().wrapping_add(b.offset()),
                    rs: brs,
                    cs: bcs,
                },
                optr,
                n,
                check_finite,
            );
        })
    };
    (Tensor::from_buf(out, [m, n]), any_bad)
}

fn mm_typed<T: GemmElem>(
    a: &Tensor,
    b: &Tensor,
    batch: &[usize],
    m: usize,
    n: usize,
    k: usize,
    check_finite: bool,
) -> (Tensor, bool) {
    let nb = batch.len();
    let batch_count = numel(batch);
    let (ad, bd) = (a.data::<T>(), b.data::<T>());
    let (ars, acs) = (a.strides()[nb], a.strides()[nb + 1]);
    let (brs, bcs) = (b.strides()[nb], b.strides()[nb + 1]);
    let any_bad = AtomicBool::new(false);
    let out = unsafe {
        ABuf::<T>::from_uninit_fn(batch_count * m * n, |optr| {
            let par_batches = batch_count >= 2
                && !crate::budget::is_active()
                && num_threads() > 1
                && batch_count.saturating_mul(m).saturating_mul(n).saturating_mul(k) >= crate::gemm::PAR_GEMM;
            if par_batches {
                let mut pairs: Vec<(usize, usize)> = Vec::with_capacity(batch_count);
                walk(
                    batch,
                    [&a.strides()[..nb], &b.strides()[..nb]],
                    [a.offset(), b.offset()],
                    |off, len, st| {
                        for i in 0..len {
                            pairs.push((at(off[0], i, st[0]), at(off[1], i, st[1])));
                        }
                    },
                );
                let optr_s = SyncPtr(optr);
                parallel_for(pairs.len(), &|bi| {
                    let (oa, ob) = pairs[bi];
                    let bad = gemm_checked(
                        m,
                        n,
                        k,
                        MatRef {
                            ptr: ad.as_ptr().wrapping_add(oa),
                            rs: ars,
                            cs: acs,
                        },
                        MatRef {
                            ptr: bd.as_ptr().wrapping_add(ob),
                            rs: brs,
                            cs: bcs,
                        },
                        optr_s.get().wrapping_add(bi * m * n),
                        n,
                        check_finite,
                    );
                    if bad {
                        any_bad.store(true, Ordering::Relaxed);
                    }
                });
            } else {
                let mut bi = 0;
                walk(
                    batch,
                    [&a.strides()[..nb], &b.strides()[..nb]],
                    [a.offset(), b.offset()],
                    |off, len, st| {
                        for i in 0..len {
                            let bad = gemm_checked(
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
                                check_finite,
                            );
                            if bad {
                                any_bad.store(true, Ordering::Relaxed);
                            }
                            bi += 1;
                        }
                    },
                );
            }
        })
    };
    let mut shape = crate::shape::SmallDims::from_slice(batch);
    shape.extend_from_slice(&[m, n]);
    (Tensor::from_buf(out, shape), any_bad.load(Ordering::Relaxed))
}
