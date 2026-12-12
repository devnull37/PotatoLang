//! Differentiable tensor operations (forward kernel + VJP recording).

use crate::autograd::{needs_record, record};
use crate::dtype::DType;
use crate::error::{bail, Result};
use crate::kernels::{self as k, BinOp, CmpOp, RedOp, UnOp};
use crate::numerics::{checked, checked_if, checked_reduction, checked_softmax_if};
use crate::shape::norm_axis;
use crate::tensor::{Idx, Tensor};

/// Zero-allocation scalar reduction result.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScalarValue {
    Float(f64),
    Int(i64),
}

macro_rules! opt {
    ($need:expr, $e:expr) => {
        if $need {
            Some($e)
        } else {
            None
        }
    };
}

/// Sum `g` down to `shape` (undo broadcasting).
pub fn sum_to_shape(g: &Tensor, shape: &[usize]) -> Result<Tensor> {
    if g.shape() == shape {
        return Ok(g.clone());
    }
    if g.ndim() < shape.len() {
        bail!(
            Shape,
            "sum_to_shape: {:?} has fewer dims than {:?}",
            g.shape(),
            shape
        )
    }
    let mut r = g.clone();
    for _ in 0..g.ndim() - shape.len() {
        r = r.sum_axis(0, false)?;
    }
    for (i, &d) in shape.iter().enumerate() {
        if d == 1 && r.shape()[i] != 1 {
            r = r.sum_axis(i as isize, true)?;
        }
    }
    if r.shape() != shape {
        bail!(
            Shape,
            "sum_to_shape: cannot reduce {:?} to {:?}",
            g.shape(),
            shape
        )
    }
    Ok(r)
}

fn axis_opt(axis: Option<isize>, ndim: usize) -> Result<Option<usize>> {
    axis.map(|a| norm_axis(a, ndim)).transpose()
}

fn drop_axis(kshape: &[usize], axis: Option<usize>) -> Vec<usize> {
    match axis {
        None => vec![],
        Some(ax) => kshape
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != ax)
            .map(|(_, &d)| d)
            .collect(),
    }
}

impl Tensor {
    // ============================================================ arithmetic

    /// Elementwise `self + other` with broadcasting.
    pub fn add(&self, other: &Tensor) -> Result<Tensor> {
        let (raw, any_bad) = k::binary_checked(self, other, BinOp::Add, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self, other], stringify!(BinOp::Add), true)?;
        if !needs_record(&[self, other]) {
            return Ok(out);
        }
        let (sa, sb) = (self.shape.clone(), other.shape.clone());
        Ok(record(out, &[self, other], move |g, need| {
            Ok(vec![
                opt!(need[0], sum_to_shape(g, &sa)?),
                opt!(need[1], sum_to_shape(g, &sb)?),
            ])
        }))
    }

    /// Elementwise `self - other` with broadcasting.
    pub fn sub(&self, other: &Tensor) -> Result<Tensor> {
        let (raw, any_bad) = k::binary_checked(self, other, BinOp::Sub, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self, other], stringify!(BinOp::Sub), true)?;
        if !needs_record(&[self, other]) {
            return Ok(out);
        }
        let (sa, sb) = (self.shape.clone(), other.shape.clone());
        Ok(record(out, &[self, other], move |g, need| {
            Ok(vec![
                opt!(need[0], sum_to_shape(g, &sa)?),
                opt!(need[1], sum_to_shape(&g.neg()?, &sb)?),
            ])
        }))
    }

    /// Elementwise `self * other` with broadcasting.
    pub fn mul(&self, other: &Tensor) -> Result<Tensor> {
        let (raw, any_bad) = k::binary_checked(self, other, BinOp::Mul, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self, other], stringify!(BinOp::Mul), true)?;
        if !needs_record(&[self, other]) {
            return Ok(out);
        }
        let (a, b) = (self.detach(), other.detach());
        Ok(record(out, &[self, other], move |g, need| {
            Ok(vec![
                opt!(need[0], sum_to_shape(&g.mul(&b)?, a.shape())?),
                opt!(need[1], sum_to_shape(&g.mul(&a)?, b.shape())?),
            ])
        }))
    }

    /// Elementwise `self / other` with broadcasting.
    pub fn div(&self, other: &Tensor) -> Result<Tensor> {
        let (raw, any_bad) = k::binary_checked(self, other, BinOp::Div, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self, other], stringify!(BinOp::Div), true)?;
        if !needs_record(&[self, other]) {
            return Ok(out);
        }
        let (a, b, o) = (self.detach(), other.detach(), out.detach());
        Ok(record(out, &[self, other], move |g, need| {
            Ok(vec![
                opt!(need[0], sum_to_shape(&g.div(&b)?, a.shape())?),
                opt!(
                    need[1],
                    sum_to_shape(&g.mul(&o)?.div(&b)?.neg()?, b.shape())?
                ),
            ])
        }))
    }

    /// Elementwise `self ** other`. Ints: a negative exponent is an error.
    pub fn pow(&self, other: &Tensor) -> Result<Tensor> {
        let (raw, any_bad) = k::binary_checked(self, other, BinOp::Pow, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self, other], stringify!(BinOp::Pow), true)?;
        if !needs_record(&[self, other]) {
            return Ok(out);
        }
        let (a, b, o) = (self.detach(), other.detach(), out.detach());
        Ok(record(out, &[self, other], move |g, need| {
            let ga = opt!(need[0], {
                // x**0 has derivative zero, including at x=0. Avoid 0*inf.
                let zero = b.eq(&b.scalar_like(0.0))?;
                let exponent = where_(&zero, &b.zeros_like(), &b.sub_scalar(1.0)?)?;
                sum_to_shape(&g.mul(&b)?.mul(&a.pow(&exponent)?)?, a.shape())?
            });
            let gb = opt!(need[1], {
                // d/db a^b = a^b ln a, defined as 0 where a <= 0.
                let pos = a.gt(&Tensor::scalar_dtype(0.0, a.dtype()))?;
                let safe_a = where_(&pos, &a, &Tensor::scalar_dtype(1.0, a.dtype()))?;
                let t = g.mul(&o)?.mul(&safe_a.log()?)?;
                sum_to_shape(&t, b.shape())?
            });
            Ok(vec![ga, gb])
        }))
    }

    /// Python `//` (floor division) with broadcasting. Ints: zero divisor is
    /// an error. The gradient is zero almost everywhere.
    pub fn floor_div(&self, other: &Tensor) -> Result<Tensor> {
        let (raw, any_bad) = k::binary_checked(self, other, BinOp::FloorDiv, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self, other], stringify!(BinOp::FloorDiv), true)?;
        Ok(record(out, &[self, other], |_, _| Ok(vec![None, None])))
    }

    /// Python `%` (floor modulo; the result has the divisor's sign).
    pub fn rem(&self, other: &Tensor) -> Result<Tensor> {
        let (raw, any_bad) = k::binary_checked(self, other, BinOp::Mod, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self, other], stringify!(BinOp::Mod), true)?;
        if !needs_record(&[self, other]) {
            return Ok(out);
        }
        let (a, b) = (self.detach(), other.detach());
        Ok(record(out, &[self, other], move |g, need| {
            Ok(vec![
                opt!(need[0], sum_to_shape(g, a.shape())?),
                opt!(
                    need[1],
                    sum_to_shape(&g.mul(&a.floor_div(&b)?)?.neg()?, b.shape())?
                ),
            ])
        }))
    }

    fn extremum(&self, other: &Tensor, max: bool) -> Result<Tensor> {
        let out = k::binary(
            self,
            other,
            if max { BinOp::Maximum } else { BinOp::Minimum },
        )?;
        if !needs_record(&[self, other]) {
            return Ok(out);
        }
        let (a, b) = (self.detach(), other.detach());
        Ok(record(out, &[self, other], move |g, need| {
            // The larger (smaller) input gets the gradient; ties split it.
            let (wa, wb) = {
                let (gt, eq) = if max {
                    (a.gt(&b)?, a.eq(&b)?)
                } else {
                    (a.lt(&b)?, a.eq(&b)?)
                };
                let (gt, eq) = (gt.cast(g.dtype())?, eq.cast(g.dtype())?.mul_scalar(0.5)?);
                let wa = gt.add(&eq)?;
                (wa.clone(), wa.rsub_scalar(1.0)?)
            };
            Ok(vec![
                opt!(need[0], sum_to_shape(&g.mul(&wa)?, a.shape())?),
                opt!(need[1], sum_to_shape(&g.mul(&wb)?, b.shape())?),
            ])
        }))
    }
    /// Elementwise maximum (NaN propagates).
    pub fn maximum(&self, other: &Tensor) -> Result<Tensor> {
        self.extremum(other, true)
    }
    /// Elementwise minimum (NaN propagates).
    pub fn minimum(&self, other: &Tensor) -> Result<Tensor> {
        self.extremum(other, false)
    }
    /// NumPy `clip(x, lo, hi)` = `minimum(maximum(x, lo), hi)`; `None` skips a side.
    pub fn clip(&self, lo: Option<f64>, hi: Option<f64>) -> Result<Tensor> {
        let mut r = self.clone();
        if let Some(lo) = lo {
            r = r.maximum(&self.scalar_like(lo))?;
        }
        if let Some(hi) = hi {
            r = r.minimum(&self.scalar_like(hi))?;
        }
        Ok(r)
    }

    fn scalar_like(&self, s: f64) -> Tensor {
        Tensor::scalar_dtype(s, self.dtype())
    }
    fn checked_scalar(&self, s: f64) -> Result<Tensor> {
        if self.dtype() == DType::F32
            && s.is_finite()
            && !(s as f32).is_finite()
            && !crate::nonfinite_allowed()
        {
            return Err(crate::TensorError::new(
                crate::ErrorKind::Nonfinite,
                "scalar cast to f32 created infinity from a finite input",
            ));
        }
        Ok(Tensor::scalar_dtype(s, self.dtype()))
    }

    fn scalar_op_fast(&self, s: f64, op: BinOp, swap: bool, name: &str) -> Result<Tensor> {
        let check_finite = !crate::nonfinite_allowed();
        if self.dtype() == DType::F32
            && s.is_finite()
            && !(s as f32).is_finite()
            && check_finite
        {
            return Err(crate::TensorError::new(
                crate::ErrorKind::Nonfinite,
                "scalar cast to f32 created infinity from a finite input",
            ));
        }
        let (out, any_bad) = k::binary_scalar_checked(self, s, op, swap, check_finite)?;
        if !any_bad {
            return Ok(out);
        }
        let sc = Tensor::scalar_dtype(s, self.dtype());
        let inputs: [&Tensor; 2] = if swap { [&sc, self] } else { [self, &sc] };
        checked_if(out, true, &inputs, name, true)
    }

    /// `self + s`
    pub fn add_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::Add, false, "BinOp::Add");
        }
        self.add(&self.checked_scalar(s)?)
    }
    /// `self - s`
    pub fn sub_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::Sub, false, "BinOp::Sub");
        }
        self.sub(&self.checked_scalar(s)?)
    }
    /// `s - self`
    pub fn rsub_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::Sub, true, "BinOp::Sub");
        }
        self.checked_scalar(s)?.sub(self)
    }
    /// `self * s`
    pub fn mul_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::Mul, false, "BinOp::Mul");
        }
        self.mul(&self.checked_scalar(s)?)
    }
    /// `self / s`
    pub fn div_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::Div, false, "BinOp::Div");
        }
        self.div(&self.checked_scalar(s)?)
    }
    /// `s / self`
    pub fn rdiv_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::Div, true, "BinOp::Div");
        }
        self.checked_scalar(s)?.div(self)
    }
    /// `self // s`
    pub fn floor_div_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::FloorDiv, false, "BinOp::FloorDiv");
        }
        self.floor_div(&self.checked_scalar(s)?)
    }
    /// `self % s`
    pub fn rem_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::Mod, false, "BinOp::Mod");
        }
        self.rem(&self.checked_scalar(s)?)
    }
    /// `self ** s`
    pub fn pow_scalar(&self, s: f64) -> Result<Tensor> {
        if !needs_record(&[self]) {
            return self.scalar_op_fast(s, BinOp::Pow, false, "BinOp::Pow");
        }
        self.pow(&self.checked_scalar(s)?)
    }

    // ============================================================ unary

    /// `-self` (cannot create non-finite values from finite inputs)
    pub fn neg(&self) -> Result<Tensor> {
        let out = k::unary(self, UnOp::Neg)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        Ok(record(out, &[self], |g, _| Ok(vec![Some(g.neg()?)])))
    }
    /// `|self|` (cannot create non-finite values from finite inputs)
    pub fn abs(&self) -> Result<Tensor> {
        let out = k::unary(self, UnOp::Abs)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let x = self.detach();
        Ok(record(out, &[self], move |g, _| {
            let z = x.scalar_like(0.0);
            let sign = x
                .gt(&z)?
                .cast(x.dtype())?
                .sub(&x.lt(&z)?.cast(x.dtype())?)?;
            Ok(vec![Some(g.mul(&sign)?)])
        }))
    }
    pub fn exp(&self) -> Result<Tensor> {
        let (raw, any_bad) = k::unary_checked(self, UnOp::Exp, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self], stringify!(UnOp::Exp), true)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let o = out.detach();
        Ok(record(out, &[self], move |g, _| Ok(vec![Some(g.mul(&o)?)])))
    }
    /// Natural log.
    pub fn log(&self) -> Result<Tensor> {
        let (raw, any_bad) = k::unary_checked(self, UnOp::Log, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self], stringify!(UnOp::Log), true)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let x = self.detach();
        Ok(record(out, &[self], move |g, _| Ok(vec![Some(g.div(&x)?)])))
    }
    pub fn tanh(&self) -> Result<Tensor> {
        let (raw, any_bad) = k::unary_checked(self, UnOp::Tanh, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self], stringify!(UnOp::Tanh), true)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let o = out.detach();
        Ok(record(out, &[self], move |g, _| {
            Ok(vec![Some(g.mul(&o.mul(&o)?.rsub_scalar(1.0)?)?)])
        }))
    }
    pub fn sigmoid(&self) -> Result<Tensor> {
        let (raw, any_bad) = k::unary_checked(self, UnOp::Sigmoid, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self], stringify!(UnOp::Sigmoid), true)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let o = out.detach();
        Ok(record(out, &[self], move |g, _| {
            Ok(vec![Some(g.mul(&o)?.mul(&o.rsub_scalar(1.0)?)?)])
        }))
    }
    /// `max(self, 0)` (cannot create non-finite values from finite inputs)
    pub fn relu(&self) -> Result<Tensor> {
        let out = k::unary(self, UnOp::Relu)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let x = self.detach();
        Ok(record(out, &[self], move |g, _| {
            let mask = x.gt(&x.scalar_like(0.0))?;
            Ok(vec![Some(where_(&mask, g, &g.scalar_like(0.0))?)])
        }))
    }
    pub fn sqrt(&self) -> Result<Tensor> {
        let (raw, any_bad) = k::unary_checked(self, UnOp::Sqrt, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self], stringify!(UnOp::Sqrt), true)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let o = out.detach();
        Ok(record(out, &[self], move |g, _| {
            Ok(vec![Some(g.div(&o.mul_scalar(2.0)?)?)])
        }))
    }

    /// GELU, exact form `x * Phi(x)` with the Gaussian CDF (PyTorch default).
    pub fn gelu(&self) -> Result<Tensor> {
        let (raw, any_bad) = k::unary_checked(self, UnOp::Gelu, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self], stringify!(UnOp::Gelu), true)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let x = self.detach();
        Ok(record(out, &[self], move |g, _| {
            // d/dx = Phi(x) + x * phi(x), computed in native dtype without Vec<f64> copy.
            let xc = x.contiguous();
            let n = xc.numel();
            let inv_sqrt2pi = 1.0 / (2.0 * std::f64::consts::PI).sqrt();
            let d = match xc.dtype() {
                DType::F32 => {
                    let xs = xc.contig_slice::<f32>();
                    let buf = unsafe {
                        crate::storage::ABuf::<f32>::from_uninit_fn(n, |optr| {
                            let op = crate::storage::SyncPtr(optr);
                            crate::pool::par_range_aligned(n, crate::pool::par_min_elems() / 2, 64, |s, e| {
                                for i in s..e {
                                    let v = xs[i] as f64;
                                    let cdf = 0.5 * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2));
                                    let pdf = (-0.5 * v * v).exp() * inv_sqrt2pi;
                                    op.get().add(i).write((cdf + v * pdf) as f32);
                                }
                            });
                        })
                    };
                    Tensor::from_buf(buf, x.shape())
                }
                DType::F64 => {
                    let xs = xc.contig_slice::<f64>();
                    let buf = unsafe {
                        crate::storage::ABuf::<f64>::from_uninit_fn(n, |optr| {
                            let op = crate::storage::SyncPtr(optr);
                            crate::pool::par_range_aligned(n, crate::pool::par_min_elems() / 2, 64, |s, e| {
                                for i in s..e {
                                    let v = xs[i];
                                    let cdf = 0.5 * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2));
                                    let pdf = (-0.5 * v * v).exp() * inv_sqrt2pi;
                                    op.get().add(i).write(cdf + v * pdf);
                                }
                            });
                        })
                    };
                    Tensor::from_buf(buf, x.shape())
                }
                _ => unreachable!(),
            };
            Ok(vec![Some(g.mul(&d)?)])
        }))
    }

    /// NumPy `astype` (same as [`Tensor::cast`]).
    pub fn astype(&self, dtype: DType) -> Result<Tensor> {
        self.cast(dtype)
    }

    /// Convert to another dtype. Float-to-float casts are differentiable;
    /// float-to-int truncates toward zero (saturating, NaN -> 0); to bool is
    /// `!= 0`; bool to number is 0/1.
    pub fn cast(&self, dtype: DType) -> Result<Tensor> {
        let src = self.dtype();
        if dtype == src {
            return Ok(self.clone());
        }
        // Only f64 -> f32 can overflow a finite value into infinity.
        let raw = k::cast(self, dtype);
        let out = if src == DType::F64 && dtype == DType::F32 {
            checked(raw, &[self], "astype", true)?
        } else {
            raw
        };
        if !needs_record(&[self]) {
            return Ok(out);
        }
        Ok(record(out, &[self], move |g, _| {
            Ok(vec![Some(g.cast(src)?)])
        }))
    }

    // ============================================================ comparisons

    /// Elementwise comparison with broadcasting; returns a bool tensor.
    pub fn compare(&self, other: &Tensor, op: CmpOp) -> Result<Tensor> {
        k::compare(self, other, op)
    }
    pub fn eq(&self, other: &Tensor) -> Result<Tensor> {
        k::compare(self, other, CmpOp::Eq)
    }
    pub fn ne(&self, other: &Tensor) -> Result<Tensor> {
        k::compare(self, other, CmpOp::Ne)
    }
    pub fn lt(&self, other: &Tensor) -> Result<Tensor> {
        k::compare(self, other, CmpOp::Lt)
    }
    pub fn le(&self, other: &Tensor) -> Result<Tensor> {
        k::compare(self, other, CmpOp::Le)
    }
    pub fn gt(&self, other: &Tensor) -> Result<Tensor> {
        k::compare(self, other, CmpOp::Gt)
    }
    pub fn ge(&self, other: &Tensor) -> Result<Tensor> {
        k::compare(self, other, CmpOp::Ge)
    }

    // ============================================================ reductions

    /// Sum over `axis` (None = all elements).
    pub fn sum_opt(&self, axis: Option<isize>, keepdim: bool) -> Result<Tensor> {
        let ax = axis_opt(axis, self.ndim())?;
        let kept = checked_reduction(k::reduce(self, ax, RedOp::Sum)?, self, ax, "sum")?;
        let out = if keepdim {
            kept
        } else {
            kept.view_raw(drop_axis(kept.shape(), ax), vec![], 0)
                .fix_strides()
        };
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let in_shape = self.shape.clone();
        let kshape = k::split_axis(&in_shape, ax).3;
        Ok(record(out, &[self], move |g, _| {
            let gk = g.contiguous().reshape_usize(&kshape)?;
            Ok(vec![Some(gk.broadcast_raw(&in_shape)?)])
        }))
    }
    /// Sum of all elements (0-d result).
    pub fn sum(&self) -> Result<Tensor> {
        self.sum_opt(None, false)
    }
    /// Sum over one axis.
    pub fn sum_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.sum_opt(Some(axis), keepdim)
    }

    /// Mean over `axis` (None = all). Float tensors only.
    pub fn mean_opt(&self, axis: Option<isize>, keepdim: bool) -> Result<Tensor> {
        if !self.dtype().is_float() {
            bail!(
                DType,
                "mean needs a float tensor, got {}; cast first",
                self.dtype()
            )
        }
        let ax = axis_opt(axis, self.ndim())?;
        let n = k::split_axis(&self.shape, ax).1;
        if ax.is_none() && !keepdim && !needs_record(&[self]) && n > 0 {
            let s = self.sum_opt(None, false)?;
            return match self.dtype() {
                DType::F64 => {
                    let v = s.data::<f64>()[s.offset()] / n as f64;
                    Ok(Tensor::from_buf(crate::storage::ABuf::from_slice(&[v]), &[][..]))
                }
                DType::F32 => {
                    let v = s.data::<f32>()[s.offset()] / n as f32;
                    Ok(Tensor::from_buf(crate::storage::ABuf::from_slice(&[v]), &[][..]))
                }
                _ => unreachable!(),
            };
        }
        self.sum_opt(axis, keepdim)?.div_scalar(n as f64)
    }
    pub fn mean(&self) -> Result<Tensor> {
        self.mean_opt(None, false)
    }
    pub fn mean_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.mean_opt(Some(axis), keepdim)
    }

    fn minmax(&self, axis: Option<isize>, keepdim: bool, op: RedOp) -> Result<Tensor> {
        let ax = axis_opt(axis, self.ndim())?;
        let kept = checked_reduction(k::reduce(self, ax, op)?, self, ax, "reduction")?;
        let out = if keepdim {
            kept
        } else {
            kept.view_raw(drop_axis(kept.shape(), ax), vec![], 0)
                .fix_strides()
        };
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let x = self.detach();
        Ok(record(out, &[self], move |g, _| {
            // Gradient flows to the first extreme element only.
            let idx = k::argext(&x, ax, op == RedOp::Max)?;
            let gk = g.contiguous().reshape_usize(idx.shape())?;
            Ok(vec![Some(k::scatter_axis(&gk, &idx, x.shape(), ax))])
        }))
    }
    /// Maximum over `axis` (None = all).
    pub fn max_opt(&self, axis: Option<isize>, keepdim: bool) -> Result<Tensor> {
        self.minmax(axis, keepdim, RedOp::Max)
    }
    pub fn max(&self) -> Result<Tensor> {
        self.max_opt(None, false)
    }
    pub fn max_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.max_opt(Some(axis), keepdim)
    }
    /// Minimum over `axis` (None = all).
    pub fn min_opt(&self, axis: Option<isize>, keepdim: bool) -> Result<Tensor> {
        self.minmax(axis, keepdim, RedOp::Min)
    }
    pub fn min(&self) -> Result<Tensor> {
        self.min_opt(None, false)
    }
    pub fn min_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.min_opt(Some(axis), keepdim)
    }

    #[inline]
    fn check_scalar_finite(&self, v: f64, op: &str) -> Result<f64> {
        if v.is_finite() || crate::nonfinite_allowed() || crate::numerics::bad(self) {
            return Ok(v);
        }
        Err(crate::TensorError::new(
            crate::ErrorKind::Nonfinite,
            format!("{op} produced non-finite value from finite inputs"),
        ))
    }

    /// Zero-allocation full sum returning a typed scalar (no 0-d Tensor allocation).
    pub fn sum_scalar(&self) -> Result<ScalarValue> {
        let n = self.numel();
        let owned;
        let xc = if self.is_contiguous() {
            self
        } else {
            owned = self.contiguous();
            &owned
        };
        match self.dtype() {
            DType::F64 => {
                let s = if n == 0 {
                    0.0
                } else {
                    k::tree_fold_op(xc.contig_slice::<f64>(), 0.0f64, RedOp::Sum)
                };
                Ok(ScalarValue::Float(self.check_scalar_finite(s, "sum")?))
            }
            DType::F32 => {
                let s = if n == 0 {
                    0.0f32
                } else {
                    k::tree_fold_op(xc.contig_slice::<f32>(), 0.0f32, RedOp::Sum)
                };
                Ok(ScalarValue::Float(self.check_scalar_finite(s as f64, "sum")?))
            }
            DType::I64 => {
                let s = if n == 0 {
                    0i64
                } else {
                    k::tree_fold_op(xc.contig_slice::<i64>(), 0i64, RedOp::Sum)
                };
                Ok(ScalarValue::Int(s))
            }
            DType::I32 => {
                let s = if n == 0 {
                    0i32
                } else {
                    k::tree_fold_op(xc.contig_slice::<i32>(), 0i32, RedOp::Sum)
                };
                Ok(ScalarValue::Int(s as i64))
            }
            DType::Bool => bail!(DType, "reductions need a numeric tensor; use astype(i64) first"),
        }
    }

    /// Zero-allocation full mean returning `f64` (float tensors only).
    pub fn mean_scalar(&self) -> Result<f64> {
        if !self.dtype().is_float() {
            bail!(
                DType,
                "mean needs a float tensor, got {}; cast first",
                self.dtype()
            )
        }
        let n = self.numel();
        if n == 0 {
            return self.check_scalar_finite(0.0 / 0.0, "mean");
        }
        let owned;
        let xc = if self.is_contiguous() {
            self
        } else {
            owned = self.contiguous();
            &owned
        };
        match self.dtype() {
            DType::F64 => {
                let s = k::tree_fold_op(xc.contig_slice::<f64>(), 0.0f64, RedOp::Sum);
                if !s.is_finite() {
                    let _ = self.check_scalar_finite(s, "sum")?;
                }
                self.check_scalar_finite(s / n as f64, "mean")
            }
            DType::F32 => {
                let s = k::tree_fold_op(xc.contig_slice::<f32>(), 0.0f32, RedOp::Sum);
                if !s.is_finite() {
                    let _ = self.check_scalar_finite(s as f64, "sum")?;
                }
                let m = s / n as f32;
                self.check_scalar_finite(m as f64, "mean")
            }
            _ => unreachable!(),
        }
    }

    /// Zero-allocation full max returning a typed scalar.
    pub fn max_scalar(&self) -> Result<ScalarValue> {
        self.minmax_scalar(RedOp::Max)
    }

    /// Zero-allocation full min returning a typed scalar.
    pub fn min_scalar(&self) -> Result<ScalarValue> {
        self.minmax_scalar(RedOp::Min)
    }

    fn minmax_scalar(&self, op: RedOp) -> Result<ScalarValue> {
        let n = self.numel();
        if !self.dtype().is_numeric() {
            bail!(DType, "reductions need a numeric tensor; use astype(i64) first")
        }
        if n == 0 {
            bail!(Empty, "max/min of an empty axis (zero-size reduction has no identity)")
        }
        let owned;
        let xc = if self.is_contiguous() {
            self
        } else {
            owned = self.contiguous();
            &owned
        };
        match self.dtype() {
            DType::F64 => {
                let s = xc.contig_slice::<f64>();
                let v = k::tree_fold_op(s, s[0], op);
                Ok(ScalarValue::Float(self.check_scalar_finite(v, "reduction")?))
            }
            DType::F32 => {
                let s = xc.contig_slice::<f32>();
                let v = k::tree_fold_op(s, s[0], op);
                Ok(ScalarValue::Float(self.check_scalar_finite(v as f64, "reduction")?))
            }
            DType::I64 => {
                let s = xc.contig_slice::<i64>();
                Ok(ScalarValue::Int(k::tree_fold_op(s, s[0], op)))
            }
            DType::I32 => {
                let s = xc.contig_slice::<i32>();
                Ok(ScalarValue::Int(k::tree_fold_op(s, s[0], op) as i64))
            }
            DType::Bool => unreachable!(),
        }
    }

    /// Zero-allocation fused `max(abs(self))` in a single 4-YMM AVX2 pass (parallel above `par_min_elems`).
    pub fn abs_max_scalar(&self) -> Result<ScalarValue> {
        let n = self.numel();
        if !self.dtype().is_numeric() {
            bail!(DType, "reductions need a numeric tensor; use astype(i64) first")
        }
        if n == 0 {
            bail!(Empty, "max/min of an empty axis (zero-size reduction has no identity)")
        }
        let owned;
        let xc = if self.is_contiguous() {
            self
        } else {
            owned = self.contiguous();
            &owned
        };
        match self.dtype() {
            DType::F64 => {
                let s = xc.contig_slice::<f64>();
                let v = k::par_abs_max_f64(s);
                Ok(ScalarValue::Float(self.check_scalar_finite(v, "abs_max")?))
            }
            DType::F32 => {
                let s = xc.contig_slice::<f32>();
                let v = k::par_abs_max_f32(s);
                Ok(ScalarValue::Float(self.check_scalar_finite(v as f64, "abs_max")?))
            }
            DType::I64 => {
                let s = xc.contig_slice::<i64>();
                let mut best = s[0].wrapping_abs();
                for &v in &s[1..] {
                    let a = v.wrapping_abs();
                    if a > best {
                        best = a;
                    }
                }
                Ok(ScalarValue::Int(best))
            }
            DType::I32 => {
                let s = xc.contig_slice::<i32>();
                let mut best = s[0].wrapping_abs();
                for &v in &s[1..] {
                    let a = v.wrapping_abs();
                    if a > best {
                        best = a;
                    }
                }
                Ok(ScalarValue::Int(best as i64))
            }
            DType::Bool => unreachable!(),
        }
    }

    /// Index of the first maximum (i64, NumPy). `axis = None` indexes the
    /// flattened tensor.
    pub fn argmax_opt(&self, axis: Option<isize>, keepdim: bool) -> Result<Tensor> {
        self.argext(axis, keepdim, true)
    }
    pub fn argmax(&self) -> Result<Tensor> {
        self.argmax_opt(None, false)
    }
    pub fn argmax_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.argmax_opt(Some(axis), keepdim)
    }
    /// Index of the first minimum (i64).
    pub fn argmin_opt(&self, axis: Option<isize>, keepdim: bool) -> Result<Tensor> {
        self.argext(axis, keepdim, false)
    }
    pub fn argmin(&self) -> Result<Tensor> {
        self.argmin_opt(None, false)
    }
    pub fn argmin_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.argmin_opt(Some(axis), keepdim)
    }
    fn argext(&self, axis: Option<isize>, keepdim: bool, max: bool) -> Result<Tensor> {
        let ax = axis_opt(axis, self.ndim())?;
        let kept = k::argext(self, ax, max)?;
        Ok(if keepdim {
            kept
        } else {
            kept.view_raw(drop_axis(kept.shape(), ax), vec![], 0)
                .fix_strides()
        })
    }

    /// Product over `axis` (None = all). Prefix/suffix products make the VJP
    /// linear in input size and correct with one or several zero elements.
    pub fn prod_opt(&self, axis: Option<isize>, keepdim: bool) -> Result<Tensor> {
        let ax = axis_opt(axis, self.ndim())?;
        let kept = checked_reduction(k::reduce(self, ax, RedOp::Prod)?, self, ax, "prod")?;
        let out = if keepdim {
            kept
        } else {
            kept.view_raw(drop_axis(kept.shape(), ax), vec![], 0)
                .fix_strides()
        };
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let x = self.detach();
        Ok(record(out, &[self], move |g, _| {
            let (outer, n, inner, _) = k::split_axis(x.shape(), ax);
            let values = x.to_f64_vec();
            let weights = g.to_f64_vec();
            let mut derivative = vec![0.0; values.len()];
            for o in 0..outer {
                for i in 0..inner {
                    let at = |j| (o * n + j) * inner + i;
                    let mut prefix = 1.0;
                    for j in 0..n {
                        derivative[at(j)] = prefix;
                        prefix *= values[at(j)];
                    }
                    let mut suffix = weights[o * inner + i];
                    for j in (0..n).rev() {
                        derivative[at(j)] *= suffix;
                        suffix *= values[at(j)];
                    }
                }
            }
            Ok(vec![Some(Tensor::from_f64s(
                &derivative,
                x.shape(),
                x.dtype(),
            )?)])
        }))
    }
    pub fn prod(&self) -> Result<Tensor> {
        self.prod_opt(None, false)
    }
    pub fn prod_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.prod_opt(Some(axis), keepdim)
    }

    /// Variance over `axis` (None = all) with `ddof` delta degrees of freedom
    /// (NumPy default 0). Float tensors only.
    pub fn var_opt(&self, axis: Option<isize>, keepdim: bool, ddof: usize) -> Result<Tensor> {
        if !self.dtype().is_float() {
            bail!(
                DType,
                "var needs a float tensor, got {}; use astype(f32) first",
                self.dtype()
            )
        }
        let ax = axis_opt(axis, self.ndim())?;
        let n = k::split_axis(&self.shape, ax).1;
        let d = self.sub(&self.mean_opt(axis, true)?.broadcast_to(&self.shape)?)?;
        let ss = d.mul(&d)?.sum_opt(axis, keepdim)?;
        ss.div_scalar(n.saturating_sub(ddof) as f64)
    }
    pub fn var(&self) -> Result<Tensor> {
        self.var_opt(None, false, 0)
    }
    pub fn var_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.var_opt(Some(axis), keepdim, 0)
    }
    /// Standard deviation (`sqrt(var)`).
    pub fn std_opt(&self, axis: Option<isize>, keepdim: bool, ddof: usize) -> Result<Tensor> {
        self.var_opt(axis, keepdim, ddof)?.sqrt()
    }
    pub fn std(&self) -> Result<Tensor> {
        self.std_opt(None, false, 0)
    }
    pub fn std_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.std_opt(Some(axis), keepdim, 0)
    }

    /// `log(sum(exp(x)))` over `axis` (None = all), numerically stable.
    /// Native-dtype AVX2 implementation (zero `to_f64_vec()` overhead).
    pub fn logsumexp_opt(&self, axis: Option<isize>, keepdim: bool) -> Result<Tensor> {
        if !self.dtype().is_float() {
            bail!(
                DType,
                "logsumexp needs a float tensor, got {}",
                self.dtype()
            )
        }
        if self.numel() == 0 && axis.is_none() {
            return Ok(Tensor::scalar_dtype(f64::NEG_INFINITY, self.dtype()));
        }
        let ax = axis_opt(axis, self.ndim())?;
        let (outer, n, inner, kshape) = k::split_axis(self.shape(), ax);
        if n == 0 {
            bail!(Empty, "logsumexp of an empty axis")
        }
        let outshape = if keepdim {
            kshape.clone()
        } else {
            drop_axis(&kshape, ax)
        };
        let recording = needs_record(&[self]);
        fn lse_typed<T: crate::dtype::Float>(
            x: &Tensor,
            outer: usize,
            n: usize,
            inner: usize,
            outshape: &[usize],
            recording: bool,
        ) -> (Tensor, Option<Tensor>) {
            let xc = x.contiguous();
            let vals = xc.contig_slice::<T>();
            let mut result = crate::storage::ABuf::<T>::zeroed(outer * inner);
            let mut probs = if recording {
                crate::storage::ABuf::<T>::zeroed(vals.len())
            } else {
                crate::storage::ABuf::<T>::zeroed(0)
            };
            if inner == 1 {
                let mut tmp = vec![T::zero(); n];
                for o in 0..outer {
                    let row = &vals[o * n..(o + 1) * n];
                    let m = T::simd_max(row, row[0]);
                    if m.to_f64().is_infinite() || m.is_nan() {
                        result[o] = m;
                        if recording {
                            let s = T::exp_sub_sum(row, &mut tmp, m);
                            let inv = T::one().div(s);
                            crate::simd::map1(&mut probs[o * n..(o + 1) * n], &tmp, |v: T| v.mul(inv));
                        }
                    } else {
                        let s = T::exp_sub_sum(row, &mut tmp, m);
                        result[o] = m.add(s.ln());
                        if recording {
                            let inv = T::one().div(s);
                            crate::simd::map1(&mut probs[o * n..(o + 1) * n], &tmp, |v: T| v.mul(inv));
                        }
                    }
                }
            } else {
                let mut col = vec![T::zero(); n];
                let mut tmp = vec![T::zero(); n];
                for o in 0..outer {
                    for i in 0..inner {
                        for j in 0..n {
                            col[j] = vals[(o * n + j) * inner + i];
                        }
                        let m = T::simd_max(&col, col[0]);
                        let s = T::exp_sub_sum(&col, &mut tmp, m);
                        result[o * inner + i] = if m.to_f64().is_infinite() || m.is_nan() { m } else { m.add(s.ln()) };
                        if recording {
                            let inv = T::one().div(s);
                            for j in 0..n {
                                probs[(o * n + j) * inner + i] = tmp[j].mul(inv);
                            }
                        }
                    }
                }
            }
            let out = Tensor::from_buf(result, outshape);
            let w = recording.then(|| Tensor::from_buf(probs, x.shape()));
            (out, w)
        }
        let (raw, weights) = match self.dtype() {
            DType::F32 => lse_typed::<f32>(self, outer, n, inner, &outshape, recording),
            DType::F64 => lse_typed::<f64>(self, outer, n, inner, &outshape, recording),
            _ => unreachable!(),
        };
        let out = checked_reduction(raw, self, ax, "logsumexp")?;
        let Some(weights) = weights else {
            return Ok(out);
        };
        Ok(record(out, &[self], move |g, _| {
            let g = g.reshape_usize(&kshape)?;
            Ok(vec![Some(weights.mul(&g)?)])
        }))
    }

    pub fn logsumexp(&self) -> Result<Tensor> {
        self.logsumexp_opt(None, false)
    }
    pub fn logsumexp_axis(&self, axis: isize, keepdim: bool) -> Result<Tensor> {
        self.logsumexp_opt(Some(axis), keepdim)
    }

    // ============================================================ shape / views

    fn fix_strides(mut self) -> Tensor {
        self.strides = crate::shape::contiguous_strides_small(&self.shape);
        self
    }

    fn reshape_usize(&self, shape: &[usize]) -> Result<Tensor> {
        let s: Vec<isize> = shape.iter().map(|&d| d as isize).collect();
        self.reshape(&s)
    }

    /// Reshape; one entry may be -1. A view when contiguous, else a copy.
    pub fn reshape(&self, shape: &[isize]) -> Result<Tensor> {
        let n = self.numel();
        let mut infer = None;
        let mut known = 1usize;
        let mut new_shape = crate::shape::SmallDims::<usize>::new();
        for (i, &d) in shape.iter().enumerate() {
            if d == -1 {
                if infer.is_some() {
                    bail!(Reshape, "reshape: only one -1 allowed in {:?}", shape)
                }
                infer = Some(i);
                new_shape.push(0);
            } else if d < 0 {
                bail!(Reshape, "reshape: bad dim {} in {:?}", d, shape)
            } else {
                known *= d as usize;
                new_shape.push(d as usize);
            }
        }
        if let Some(i) = infer {
            if known == 0 || n % known != 0 {
                bail!(
                    Reshape,
                    "reshape: cannot infer -1 for {} elements into {:?}",
                    n,
                    shape
                )
            }
            new_shape[i] = n / known;
        } else if known != n {
            bail!(
                Reshape,
                "reshape: {:?} ({} elements) cannot become {:?}",
                self.shape,
                n,
                shape
            )
        }
        if new_shape.as_slice() == self.shape.as_slice() {
            return Ok(self.clone());
        }
        let owned;
        let c = if self.is_contiguous() {
            self
        } else {
            owned = self.contiguous();
            &owned
        };
        let new_strides = crate::shape::contiguous_strides_small(&new_shape);
        let out = c.view_raw(new_shape, new_strides, c.offset);
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let in_shape = self.shape.clone();
        Ok(record(out, &[self], move |g, _| {
            Ok(vec![Some(g.reshape_usize(&in_shape)?)])
        }))
    }

    /// Flatten to 1-D.
    pub fn flatten(&self) -> Result<Tensor> {
        self.reshape(&[-1])
    }

    /// NumPy `expand_dims` (same as [`Tensor::unsqueeze`]).
    pub fn expand_dims(&self, axis: isize) -> Result<Tensor> {
        self.unsqueeze(axis)
    }

    /// Remove every size-1 axis (NumPy `squeeze()` without an axis).
    pub fn squeeze_all(&self) -> Result<Tensor> {
        let s: Vec<usize> = self.shape.iter().copied().filter(|&d| d != 1).collect();
        self.reshape_usize(&s)
    }

    /// NumPy `.T`: reverse all axes (a view). For a matrix this is the
    /// transpose; see [`Tensor::t`] for "swap the last two axes".
    pub fn transpose_all(&self) -> Result<Tensor> {
        let perm: Vec<usize> = (0..self.ndim()).rev().collect();
        self.permute(&perm)
    }

    /// einops-style `rearrange`, e.g. `"B C H W -> B (C H W)"` or
    /// `"(B N) D -> B N D"` with `sizes = [("N", 4)]`. See [`crate::rearrange`].
    pub fn rearrange(&self, pattern: &str, sizes: &[(&str, usize)]) -> Result<Tensor> {
        crate::rearrange::rearrange(self, pattern, sizes)
    }

    /// NumPy `take(x, indices, axis)`: gather along `axis` with an integer
    /// tensor of indices (negative indices count from the end). The result
    /// shape is `x.shape[:axis] + indices.shape + x.shape[axis+1:]`.
    pub fn take(&self, indices: &Tensor, axis: isize) -> Result<Tensor> {
        let ax = norm_axis(axis, self.ndim())?;
        let idx = k::index_values(indices, self.shape[ax])?;
        let out = k::take_raw(self, &idx, indices.shape(), ax);
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let in_shape = self.shape.clone();
        let nidx = idx.len();
        Ok(record(out, &[self], move |g, _| {
            // Collapse the index dims of g to one axis, then scatter-add.
            let mut gs: Vec<usize> = in_shape[..ax].to_vec();
            gs.push(nidx);
            gs.extend_from_slice(&in_shape[ax + 1..]);
            let gc = g.contiguous().reshape_usize(&gs)?;
            Ok(vec![Some(k::index_add_raw(&gc, &idx, &in_shape, ax))])
        }))
    }

    /// NumPy boolean-mask indexing `x[mask]`. `mask` is bool with the shape of
    /// the leading `mask.ndim()` axes of `x`; the result has shape
    /// `(count,) + x.shape[mask.ndim():]`.
    pub fn masked_select(&self, mask: &Tensor) -> Result<Tensor> {
        if mask.dtype() != DType::Bool {
            bail!(
                DType,
                "a mask index must be a bool tensor, got {}",
                mask.dtype()
            )
        }
        let md = mask.ndim();
        if md > self.ndim() || mask.shape() != &self.shape[..md] {
            crate::error::bail_shapes!(
                Shape,
                mask.shape(),
                &self.shape,
                "mask shape {:?} must equal the leading axes of {:?}",
                mask.shape(),
                self.shape
            )
        }
        let pos = k::mask_positions(mask);
        let lead = crate::shape::numel(&self.shape[..md]);
        let rest = self.shape[md..].to_vec();
        let mut flat_shape = vec![lead];
        flat_shape.extend_from_slice(&rest);
        let flat = self.contiguous().reshape_usize(&flat_shape)?;
        let idx = Tensor::from_vec(
            pos.iter().map(|&p| p as i64).collect::<Vec<_>>(),
            &[pos.len()],
        )?;
        flat.take(&idx, 0)
    }

    /// Insert a size-1 axis at `axis` (may be `ndim`, or negative).
    pub fn unsqueeze(&self, axis: isize) -> Result<Tensor> {
        let ax = norm_axis(axis, self.ndim() + 1)?;
        let mut s = self.shape.clone();
        s.insert(ax, 1);
        self.reshape_usize(&s)
    }

    /// Remove a size-1 axis.
    pub fn squeeze(&self, axis: isize) -> Result<Tensor> {
        let ax = norm_axis(axis, self.ndim())?;
        if self.shape[ax] != 1 {
            bail!(
                Shape,
                "squeeze: axis {} has size {}, not 1",
                axis,
                self.shape[ax]
            )
        }
        let mut s = self.shape.clone();
        s.remove(ax);
        self.reshape_usize(&s)
    }

    /// Reorder axes (a view).
    pub fn permute(&self, perm: &[usize]) -> Result<Tensor> {
        let nd = self.ndim();
        let mut seen = vec![false; nd];
        if perm.len() != nd
            || perm
                .iter()
                .any(|&p| p >= nd || std::mem::replace(&mut seen[p], true))
        {
            bail!(
                Shape,
                "permute: {:?} is not a permutation of {} axes",
                perm,
                nd
            )
        }
        let shape: crate::shape::SmallDims<usize> = perm.iter().map(|&p| self.shape[p]).collect();
        let strides: crate::shape::SmallDims<isize> = perm.iter().map(|&p| self.strides[p]).collect();
        let out = self.view_raw(shape, strides, self.offset);
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let mut inv = vec![0; nd];
        for (i, &p) in perm.iter().enumerate() {
            inv[p] = i;
        }
        Ok(record(out, &[self], move |g, _| {
            Ok(vec![Some(g.permute(&inv)?)])
        }))
    }

    /// Swap two axes (a view).
    pub fn transpose(&self, a: isize, b: isize) -> Result<Tensor> {
        let (a, b) = (norm_axis(a, self.ndim())?, norm_axis(b, self.ndim())?);
        let mut perm: Vec<usize> = (0..self.ndim()).collect();
        perm.swap(a, b);
        self.permute(&perm)
    }

    /// Swap the last two axes (matrix transpose). 1-D and 0-D tensors are returned unchanged.
    pub fn t(&self) -> Result<Tensor> {
        if self.ndim() < 2 {
            return Ok(self.clone());
        }
        self.transpose(-2, -1)
    }

    /// Strided slice view, e.g. `t.slice(&[Idx::range(0, 32), Idx::All])` for `t[0:32, :]`.
    pub fn slice(&self, idx: &[Idx]) -> Result<Tensor> {
        let (shape, strides, off) =
            Tensor::slice_meta(&self.shape, &self.strides, self.offset, idx)?;
        let out = self.view_raw(shape, strides, off);
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let in_shape = self.shape.clone();
        let idx = idx.to_vec();
        Ok(record(out, &[self], move |g, _| {
            Ok(vec![Some(k::scatter_slice(g, &in_shape, &idx)?)])
        }))
    }

    /// `len` entries of `axis` starting at `start`.
    pub fn narrow(&self, axis: isize, start: usize, len: usize) -> Result<Tensor> {
        let ax = norm_axis(axis, self.ndim())?;
        if start + len > self.shape[ax] {
            bail!(
                Index,
                "narrow: {}..{} out of range for axis of size {}",
                start,
                start + len,
                self.shape[ax]
            )
        }
        let mut idx = vec![Idx::All; ax + 1];
        idx[ax] = Idx::range(start as isize, (start + len) as isize);
        self.slice(&idx)
    }

    /// Broadcast to `shape` (a view with stride 0 on expanded axes).
    pub fn broadcast_to(&self, shape: &[usize]) -> Result<Tensor> {
        let out = self.broadcast_raw(shape)?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let in_shape = self.shape.clone();
        Ok(record(out, &[self], move |g, _| {
            Ok(vec![Some(sum_to_shape(g, &in_shape)?)])
        }))
    }

    // ============================================================ linear algebra

    /// Matrix product with NumPy rules: 1-D operands are promoted and the
    /// promoted axis removed; batch dims (ndim > 2) broadcast.
    pub fn matmul(&self, other: &Tensor) -> Result<Tensor> {
        match (self.ndim(), other.ndim()) {
            (0, _) | (_, 0) => bail!(
                Shape,
                "matmul needs at least 1-D operands, got {:?} @ {:?}",
                self.shape(),
                other.shape()
            ),
            (1, 1) => {
                if !needs_record(&[self, other]) {
                    return checked(k::dot_raw(self, other)?, &[self, other], "matmul", false);
                }
                self.unsqueeze(0)?
                    .matmul_nd(&other.unsqueeze(1)?)?
                    .reshape(&[])
            }
            (1, _) => self.unsqueeze(0)?.matmul_nd(other)?.squeeze(-2),
            (_, 1) => self.matmul_nd(&other.unsqueeze(1)?)?.squeeze(-1),
            _ => self.matmul_nd(other),
        }
    }

    fn matmul_nd(&self, other: &Tensor) -> Result<Tensor> {
        let (raw, any_bad) = k::matmul_raw_checked(self, other, !crate::nonfinite_allowed())?;
        let out = checked_if(raw, any_bad, &[self, other], "matmul", false)?;
        if !needs_record(&[self, other]) {
            return Ok(out);
        }
        let (a, b) = (self.detach(), other.detach());
        Ok(record(out, &[self, other], move |g, need| {
            Ok(vec![
                opt!(need[0], sum_to_shape(&g.matmul_nd(&b.t()?)?, a.shape())?),
                opt!(need[1], sum_to_shape(&a.t()?.matmul_nd(g)?, b.shape())?),
            ])
        }))
    }

    // ============================================================ ML ops

    /// Numerically stable softmax over `axis`.
    pub fn softmax(&self, axis: isize) -> Result<Tensor> {
        let ax = norm_axis(axis, self.ndim().max(1))?;
        if self.ndim() > 0 && ax + 1 != self.ndim() {
            return self
                .transpose(ax as isize, -1)?
                .softmax(-1)?
                .transpose(ax as isize, -1);
        }
        let (raw, any_bad) = k::softmax_last_checked(self, false, !crate::nonfinite_allowed())?;
        let out = checked_softmax_if(raw, any_bad, self, "softmax")?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let s = out.detach();
        Ok(record(out, &[self], move |g, _| {
            let dot = g.mul(&s)?.sum_axis(-1, true)?;
            Ok(vec![Some(s.mul(&g.sub(&dot)?)?)])
        }))
    }

    /// Numerically stable log-softmax over `axis`.
    pub fn log_softmax(&self, axis: isize) -> Result<Tensor> {
        let ax = norm_axis(axis, self.ndim().max(1))?;
        if self.ndim() > 0 && ax + 1 != self.ndim() {
            return self
                .transpose(ax as isize, -1)?
                .log_softmax(-1)?
                .transpose(ax as isize, -1);
        }
        let (raw, any_bad) = k::softmax_last_checked(self, true, !crate::nonfinite_allowed())?;
        let out = checked_softmax_if(raw, any_bad, self, "log_softmax")?;
        if !needs_record(&[self]) {
            return Ok(out);
        }
        let ls = out.detach();
        Ok(record(out, &[self], move |g, _| {
            let gs = g.sum_axis(-1, true)?;
            Ok(vec![Some(g.sub(&ls.exp()?.mul(&gs)?)?)])
        }))
    }

    /// Mean cross-entropy, fused from raw logits (classes on the last axis).
    ///
    /// `target` is either class indices (i64 or i32, shape = logits shape without the
    /// last axis) or probabilities / one-hot rows (same shape and dtype as the
    /// logits). Returns a 0-d tensor.
    pub fn cross_entropy(&self, target: &Tensor) -> Result<Tensor> {
        if !self.dtype().is_float() {
            bail!(
                DType,
                "cross_entropy needs float logits, got {}",
                self.dtype()
            )
        }
        if self.ndim() == 0 {
            bail!(Shape, "cross_entropy needs logits with a class axis")
        }
        let c = *self.shape.last().unwrap();
        if c == 0 {
            bail!(Shape, "cross_entropy needs a nonempty class axis")
        }
        let rows = self.numel() / c;
        let indexed = target.dtype().is_int();
        if indexed {
            if target.shape() != &self.shape[..self.ndim() - 1] {
                crate::error::bail_shapes!(
                    Shape,
                    self.shape(),
                    target.shape(),
                    "cross_entropy labels must have the logits shape without its class axis"
                )
            }
        } else if target.dtype() != self.dtype() {
            crate::error::bail_shapes!(
                DType,
                self.shape(),
                target.shape(),
                "cross_entropy dense labels must have the logits dtype"
            )
        } else if target.shape() != self.shape() {
            crate::error::bail_shapes!(
                Shape,
                self.shape(),
                target.shape(),
                "cross_entropy dense labels must have the logits shape"
            )
        }
        let recording = needs_record(&[self, target]);
        fn ce_typed<T: crate::dtype::Float>(
            logits: &Tensor,
            target: &Tensor,
            rows: usize,
            c: usize,
            indexed: bool,
            recording: bool,
        ) -> Result<(f64, Option<Tensor>, Option<Tensor>)> {
            let xc = logits.contiguous();
            let xv = xc.contig_slice::<T>();
            let tc = target.contiguous();
            let mut probs = if recording {
                crate::storage::ABuf::<T>::zeroed(xv.len())
            } else {
                crate::storage::ABuf::<T>::zeroed(0)
            };
            let mut logp = if recording && !indexed {
                crate::storage::ABuf::<T>::zeroed(xv.len())
            } else {
                crate::storage::ABuf::<T>::zeroed(0)
            };
            let mut tmp = vec![T::zero(); c];
            let mut loss = 0.0f64;
            for r in 0..rows {
                let row = &xv[r * c..(r + 1) * c];
                let maximum = T::simd_max(row, row[0]);
                let sum = T::exp_sub_sum(row, &mut tmp, maximum);
                let logsum = sum.to_f64().ln();
                if indexed {
                    let y = match tc.dtype() {
                        DType::I64 => tc.contig_slice::<i64>()[r],
                        DType::I32 => tc.contig_slice::<i32>()[r] as i64,
                        _ => unreachable!(),
                    };
                    if y < 0 || y >= c as i64 {
                        bail!(Index, "cross_entropy: class {y} out of range 0..{c}")
                    }
                    loss += logsum - (row[y as usize].to_f64() - maximum.to_f64());
                } else {
                    let trow = &tc.contig_slice::<T>()[r * c..(r + 1) * c];
                    for j in 0..c {
                        let lp = (row[j].to_f64() - maximum.to_f64()) - logsum;
                        let tv = trow[j].to_f64();
                        if tv != 0.0 {
                            loss -= tv * lp;
                        }
                        if recording {
                            logp[r * c + j] = T::from_f64(lp);
                        }
                    }
                }
                if recording {
                    let inv = T::one().div(sum);
                    crate::simd::map1(&mut probs[r * c..(r + 1) * c], &tmp, |v: T| v.mul(inv));
                }
            }
            let p_t = recording.then(|| Tensor::from_buf(probs, logits.shape()));
            let lp_t = (recording && !indexed).then(|| Tensor::from_buf(logp, logits.shape()));
            Ok((loss, p_t, lp_t))
        }
        let (loss, probs_opt, logp) = match self.dtype() {
            DType::F32 => ce_typed::<f32>(self, target, rows, c, indexed, recording)?,
            DType::F64 => ce_typed::<f64>(self, target, rows, c, indexed, recording)?,
            _ => unreachable!(),
        };
        let out = checked(
            Tensor::scalar_dtype(loss / rows.max(1) as f64, self.dtype()),
            &[self, target],
            "cross_entropy",
            false,
        )?;
        let Some(probs) = probs_opt else {
            return Ok(out);
        };
        let tgt = target.detach();
        let inv = 1.0 / rows.max(1) as f64;
        Ok(record(out, &[self, target], move |g, need| {
            let scale = g.mul_scalar(inv)?;
            let t = if indexed {
                tgt.onehot(c)?.cast(probs.dtype())?
            } else {
                tgt.clone()
            };
            let gl = opt!(
                need[0],
                probs.mul(&t.sum_axis(-1, true)?)?.sub(&t)?.mul(&scale)?
            );
            let gt = if need[1] {
                logp.as_ref().map(|lp| lp.neg()?.mul(&scale)).transpose()?
            } else {
                None
            };
            Ok(vec![gl, gt])
        }))
    }

    /// NumPy-style name for [`Tensor::onehot`].
    pub fn one_hot(&self, classes: usize) -> Result<Tensor> {
        self.onehot(classes)
    }

    /// One-hot encode integer labels: shape `[..., classes]`, f32.
    /// Float labels must hold whole numbers.
    pub fn onehot(&self, classes: usize) -> Result<Tensor> {
        if self.dtype() == DType::Bool {
            bail!(DType, "onehot needs integer labels")
        }
        let v = self.to_f64_vec();
        let mut out = vec![0f32; v.len() * classes];
        for (i, &y) in v.iter().enumerate() {
            if y.fract() != 0.0 || y < 0.0 || y >= classes as f64 {
                bail!(Index, "onehot: label {} not in 0..{}", y, classes)
            }
            out[i * classes + y as usize] = 1.0;
        }
        let mut shape = self.shape.clone();
        shape.push(classes);
        Tensor::from_vec(out, &shape)
    }
}

/// `cond ? a : b` elementwise with broadcasting.
pub fn where_(cond: &Tensor, a: &Tensor, b: &Tensor) -> Result<Tensor> {
    let out = k::where_raw(cond, a, b)?;
    if !needs_record(&[a, b]) {
        return Ok(out);
    }
    let (c, sa, sb) = (cond.detach(), a.shape.clone(), b.shape.clone());
    Ok(record(out, &[a, b], move |g, need| {
        let z = Tensor::scalar_dtype(0.0, g.dtype());
        Ok(vec![
            opt!(need[0], sum_to_shape(&where_(&c, g, &z)?, &sa)?),
            opt!(need[1], sum_to_shape(&where_(&c, &z, g)?, &sb)?),
        ])
    }))
}

/// Concatenate tensors along `axis`.
pub fn concat(ts: &[&Tensor], axis: isize) -> Result<Tensor> {
    if ts.is_empty() {
        bail!(Value, "concat needs at least one tensor")
    }
    let ax = norm_axis(axis, ts[0].ndim())?;
    let out = k::concat_raw(ts, ax)?;
    if !needs_record(ts) {
        return Ok(out);
    }
    let sizes: Vec<usize> = ts.iter().map(|t| t.shape()[ax]).collect();
    Ok(record(out, ts, move |g, need| {
        let mut res = Vec::with_capacity(sizes.len());
        let mut start = 0;
        for (i, &len) in sizes.iter().enumerate() {
            res.push(opt!(
                need[i],
                g.narrow(ax as isize, start, len)?.contiguous()
            ));
            start += len;
        }
        Ok(res)
    }))
}

/// NumPy name for [`concat`].
pub fn concatenate(ts: &[&Tensor], axis: isize) -> Result<Tensor> {
    concat(ts, axis)
}

/// Elementwise maximum (free-function form).
pub fn maximum(a: &Tensor, b: &Tensor) -> Result<Tensor> {
    a.maximum(b)
}

/// Elementwise minimum (free-function form).
pub fn minimum(a: &Tensor, b: &Tensor) -> Result<Tensor> {
    a.minimum(b)
}

/// Stack tensors of equal shape along a new axis.
pub fn stack(ts: &[&Tensor], axis: isize) -> Result<Tensor> {
    if ts.is_empty() {
        bail!(Value, "stack needs at least one tensor")
    }
    let ax = norm_axis(axis, ts[0].ndim() + 1)?;
    let us: Vec<Tensor> = ts
        .iter()
        .map(|t| t.unsqueeze(ax as isize))
        .collect::<Result<_>>()?;
    let refs: Vec<&Tensor> = us.iter().collect();
    concat(&refs, ax as isize)
}

/// One-hot encode (free-function form of [`Tensor::onehot`]).
pub fn onehot(labels: &Tensor, classes: usize) -> Result<Tensor> {
    labels.onehot(classes)
}

/// Mean cross-entropy from logits (free-function form).
pub fn cross_entropy(logits: &Tensor, target: &Tensor) -> Result<Tensor> {
    logits.cross_entropy(target)
}

/// Mean squared error (float tensors, broadcasting).
pub fn mse(pred: &Tensor, target: &Tensor) -> Result<Tensor> {
    let d = pred.sub(target)?;
    d.mul(&d)?.mean()
}
