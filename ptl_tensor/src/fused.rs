//! Bounded, target-neutral elementwise tile programs (Yukon M2).
//!
//! Programs use SSA temporaries and at most 32 arithmetic instructions. Float
//! chains execute in L1 tiles without full-size intermediates; integer chains
//! and tracked autodiff inputs use the existing ops as a semantic fallback.
//! Shapes are checked at every instruction using the frozen Yukon rule.

use crate::dtype::{Float, Num};
use crate::error::{bail, Result};
use crate::pool::{par_min_elems, par_range_aligned};
use crate::shape::{broadcast_yukon, numel};
use crate::storage::SyncPtr;
use crate::{simd, DType, Tensor};
use std::sync::atomic::{AtomicUsize, Ordering};

pub const MAX_TILE_OPS: usize = 32;
/// 32 f64 temporaries occupy 32 KiB; inputs are read directly when contiguous.
pub const TILE_ELEMS: usize = 128;
const RED_LEAF: usize = 1024;

/// A program input, earlier instruction result, or scalar of the input dtype.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileValue {
    Input(usize),
    Temp(usize),
    Scalar(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileBinary {
    Add,
    Sub,
    Mul,
    Div,
    FloorDiv,
    Rem,
    Pow,
    Maximum,
    Minimum,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileUnary {
    Neg,
    Abs,
    Exp,
    Log,
    Sqrt,
    Tanh,
    Sigmoid,
    Relu,
    Gelu,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum TileOp {
    Unary(TileUnary, TileValue),
    Binary(TileBinary, TileValue, TileValue),
}
/// Optional final reduction over all elements, in the M1 deterministic order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TileReduction {
    Sum,
    Prod,
    Max,
    Min,
}

/// Validated reusable program. Sizes and strides are bound at evaluation time.
#[derive(Clone, Debug)]
pub struct TileProgram {
    inputs: usize,
    ops: Vec<TileOp>,
    output: TileValue,
    reduction: Option<TileReduction>,
}

impl TileProgram {
    pub fn new(inputs: usize, ops: Vec<TileOp>, output: TileValue) -> Result<Self> {
        if inputs == 0 || inputs > MAX_TILE_OPS || ops.len() > MAX_TILE_OPS {
            bail!(Value, "tile program needs 1..=32 inputs and at most 32 ops")
        }
        let valid = |v: TileValue, before: usize| match v {
            TileValue::Input(i) => i < inputs,
            TileValue::Temp(i) => i < before,
            TileValue::Scalar(_) => true,
        };
        for (i, op) in ops.iter().enumerate() {
            let ok = match *op {
                TileOp::Unary(_, x) => valid(x, i),
                TileOp::Binary(_, x, y) => valid(x, i) && valid(y, i),
            };
            if !ok {
                bail!(
                    Value,
                    "tile op {i} refers to an invalid input or non-earlier temporary"
                )
            }
        }
        if !valid(output, ops.len()) {
            bail!(Value, "tile output refers to an invalid value")
        }
        Ok(Self {
            inputs,
            ops,
            output,
            reduction: None,
        })
    }

    pub fn with_reduction(mut self, reduction: TileReduction) -> Self {
        self.reduction = Some(reduction);
        self
    }
    pub fn ops(&self) -> &[TileOp] {
        &self.ops
    }
    pub fn output(&self) -> TileValue {
        self.output
    }
    pub fn reduction(&self) -> Option<TileReduction> {
        self.reduction
    }

    /// `relu(a + b * c)`, preserving multiply/add rounding independently.
    pub fn relu_add_mul() -> Self {
        use TileValue::{Input, Temp};
        Self::new(
            3,
            vec![
                TileOp::Binary(TileBinary::Mul, Input(1), Input(2)),
                TileOp::Binary(TileBinary::Add, Input(0), Temp(0)),
                TileOp::Unary(TileUnary::Relu, Temp(1)),
            ],
            Temp(2),
        )
        .unwrap()
    }

    fn output_shape(&self, inputs: &[&Tensor]) -> Result<Vec<usize>> {
        let mut shapes = Vec::with_capacity(self.ops.len());
        for &op in &self.ops {
            let shape = match op {
                TileOp::Unary(_, x) => value_shape(x, inputs, &shapes).to_vec(),
                TileOp::Binary(_, x, y) => broadcast_yukon(
                    value_shape(x, inputs, &shapes),
                    value_shape(y, inputs, &shapes),
                )?,
            };
            shapes.push(shape);
        }
        Ok(value_shape(self.output, inputs, &shapes).to_vec())
    }

    /// Evaluate without changing the inputs. Tracked inputs retain the M1 tape
    /// behavior by executing the unfused operations (M4/M6 can replace this).
    pub fn evaluate(&self, inputs: &[&Tensor]) -> Result<Tensor> {
        let _profile_timer = crate::profile::kernel(|| "fused tile".into(), (inputs.first().map_or(0, |x| x.numel()) * self.ops.len()) as u64);
        if inputs.len() != self.inputs {
            bail!(
                Value,
                "tile program expects {} inputs, got {}",
                self.inputs,
                inputs.len()
            )
        }
        let dtype = inputs[0].dtype();
        if inputs.iter().any(|x| x.dtype() != dtype) {
            bail!(DType, "tile inputs must have the same dtype; use astype")
        }
        let shape = self.output_shape(inputs)?;
        if !dtype.is_float() || crate::autograd::needs_record(inputs) {
            return self.evaluate_unfused(inputs);
        }
        // Instructions outside the output's dependency graph can have unrelated
        // shapes. Keep their semantics, but do not force them into its tile grid.
        if self.live_ops().iter().any(|&live| !live) {
            return self.evaluate_unfused(inputs);
        }
        let expanded = match inputs
            .iter()
            .map(|x| x.broadcast_raw(&shape))
            .collect::<Result<Vec<_>>>()
        {
            Ok(expanded) => expanded,
            Err(_) => return self.evaluate_unfused(inputs), // unused inputs need not fit
        };
        match dtype {
            DType::F32 => self.run::<f32>(&expanded, &shape),
            DType::F64 => self.run::<f64>(&expanded, &shape),
            _ => unreachable!(),
        }
    }

    fn live_ops(&self) -> Vec<bool> {
        let mut live = vec![false; self.ops.len()];
        if let TileValue::Temp(i) = self.output {
            live[i] = true;
        }
        for i in (0..self.ops.len()).rev() {
            if live[i] {
                let mut mark = |v| {
                    if let TileValue::Temp(j) = v {
                        live[j] = true;
                    }
                };
                match self.ops[i] {
                    TileOp::Unary(_, x) => mark(x),
                    TileOp::Binary(_, x, y) => {
                        mark(x);
                        mark(y);
                    }
                }
            }
        }
        live
    }

    /// Reference path using the frozen ops, also useful for differential tests.
    pub fn evaluate_unfused(&self, inputs: &[&Tensor]) -> Result<Tensor> {
        if inputs.len() != self.inputs {
            bail!(Value, "tile program input count mismatch")
        }
        let mut temps = Vec::with_capacity(self.ops.len());
        for &op in &self.ops {
            let out = match op {
                TileOp::Unary(op, x) => unary_tensor(op, &value_tensor(x, inputs, &temps)),
                TileOp::Binary(op, x, y) => binary_tensor(
                    op,
                    &value_tensor(x, inputs, &temps),
                    &value_tensor(y, inputs, &temps),
                ),
            }?;
            temps.push(out);
        }
        let out = value_tensor(self.output, inputs, &temps);
        match self.reduction {
            None => Ok(out),
            Some(TileReduction::Sum) => out.sum(),
            Some(TileReduction::Prod) => out.prod(),
            Some(TileReduction::Max) => out.max(),
            Some(TileReduction::Min) => out.min(),
        }
    }

    fn run<T: Float>(&self, inputs: &[Tensor], shape: &[usize]) -> Result<Tensor> {
        let check = !crate::nonfinite_allowed();
        let bad = AtomicUsize::new(usize::MAX);
        let n = numel(shape);
        if let Some(reduction) = self.reduction {
            if n == 0 && matches!(reduction, TileReduction::Max | TileReduction::Min) {
                bail!(Empty, "max/min of an empty tile output")
            }
            let mut parts = T::out_buf(n.div_ceil(RED_LEAF).max(1));
            let pp = SyncPtr(parts.as_mut_ptr());
            // Max/min leaves share the first output as their initial value,
            // exactly as M1 tree_fold (including signed zero and NaN ordering).
            let mut first = [T::zero(); 1];
            if n > 0 {
                self.run_range(inputs, 0, &mut first, check, &bad);
            }
            let init = match reduction {
                TileReduction::Sum => T::zero(),
                TileReduction::Prod => T::one(),
                _ => first[0],
            };
            par_range_aligned(
                parts.len(),
                (par_min_elems() / RED_LEAF / 2).max(1),
                1,
                |s, e| {
                    let mut leaf = [T::zero(); RED_LEAF];
                    for i in s..e {
                        let start = i * RED_LEAF;
                        let len = RED_LEAF.min(n.saturating_sub(start));
                        self.run_range(inputs, start, &mut leaf[..len], check, &bad);
                        let v = match reduction {
                            TileReduction::Sum => T::simd_sum(&leaf[..len]),
                            TileReduction::Max => T::simd_max(&leaf[..len], init),
                            TileReduction::Min => T::simd_min(&leaf[..len], init),
                            TileReduction::Prod => {
                                simd::fold(&leaf[..len], init, |a, b| reduce_value(reduction, a, b))
                            }
                        };
                        unsafe {
                            *pp.get().add(i) = v;
                        }
                    }
                },
            );
            let v = pairwise(&parts, reduction);
            self.nonfinite_fault(&bad)?;
            return crate::numerics::checked(
                Tensor::from_slice(&[v], &[])?,
                &inputs.iter().collect::<Vec<_>>(),
                "fused reduction",
                false,
            );
        }
        let mut out = T::out_buf(n);
        let pp = SyncPtr(out.as_mut_ptr());
        par_range_aligned(n, (par_min_elems() / 2).max(1), 64, |s, e| {
            // SAFETY: pool ranges are disjoint; buffers outlive the joined job.
            let out = unsafe { std::slice::from_raw_parts_mut(pp.get().add(s), e - s) };
            self.run_range(inputs, s, out, check, &bad);
        });
        self.nonfinite_fault(&bad)?;
        Ok(Tensor::from_buf(out, shape.to_vec()))
    }

    fn nonfinite_fault(&self, bad: &AtomicUsize) -> Result<()> {
        let i = bad.load(Ordering::Relaxed);
        if i != usize::MAX {
            return Err(crate::TensorError::new(
                crate::ErrorKind::Nonfinite,
                format!(
                    "fused operation {i} ({:?}) created NaN or infinity from finite inputs",
                    self.ops[i]
                ),
            ));
        }
        Ok(())
    }

    fn run_range<T: Float>(
        &self,
        inputs: &[Tensor],
        start: usize,
        out: &mut [T],
        check: bool,
        bad: &AtomicUsize,
    ) {
        if matches!(
            self.ops.as_slice(),
            [
                TileOp::Binary(TileBinary::Mul, TileValue::Input(1), TileValue::Input(2)),
                TileOp::Binary(TileBinary::Add, TileValue::Input(0), TileValue::Temp(0)),
                TileOp::Unary(TileUnary::Relu, TileValue::Temp(1))
            ]
        ) && self.output == TileValue::Temp(2)
            && inputs.iter().all(Tensor::is_contiguous)
        {
            let a = inputs[0].data::<T>();
            let b = inputs[1].data::<T>();
            let c = inputs[2].data::<T>();
            map3(
                out,
                &a[inputs[0].offset() + start..],
                &b[inputs[1].offset() + start..],
                &c[inputs[2].offset() + start..],
                check,
                bad,
            );
            return;
        }
        let mut scratch = T::out_buf(self.ops.len() * TILE_ELEMS);
        let mut left = [T::zero(); TILE_ELEMS];
        let mut right = [T::zero(); TILE_ELEMS];
        for (tile, dst) in out.chunks_mut(TILE_ELEMS).enumerate() {
            let s = start + tile * TILE_ELEMS;
            let len = dst.len();
            for (i, &op) in self.ops.iter().enumerate() {
                let (done, rest) = scratch.split_at_mut(i * TILE_ELEMS);
                let dest = &mut rest[..len];
                let created = match op {
                    TileOp::Unary(op, x) => {
                        let a = resolve(x, inputs, done, s, len, &mut left);
                        unary_run(op, dest, a);
                        check
                            && dest
                                .iter()
                                .zip(a)
                                .any(|(o, a)| !o.to_f64().is_finite() && a.to_f64().is_finite())
                    }
                    TileOp::Binary(op, x, y) => {
                        let a = resolve(x, inputs, done, s, len, &mut left);
                        if op == TileBinary::Pow {
                            if let TileValue::Scalar(sc) = y {
                                pow_scalar_run(dest, a, T::from_f64(sc));
                                if check {
                                    let sv = T::from_f64(sc);
                                    if sv.to_f64().is_finite()
                                        && dest.iter().zip(a).any(|(o, a)| !o.to_f64().is_finite() && a.to_f64().is_finite())
                                    {
                                        bad.fetch_min(i, Ordering::Relaxed);
                                    }
                                }
                                continue;
                            }
                        }
                        let b = resolve(y, inputs, done, s, len, &mut right);
                        binary_run(op, dest, a, b);
                        check
                            && dest.iter().zip(a).zip(b).any(|((o, a), b)| {
                                !o.to_f64().is_finite()
                                    && a.to_f64().is_finite()
                                    && b.to_f64().is_finite()
                            })
                    }
                };
                if created {
                    bad.fetch_min(i, Ordering::Relaxed);
                }
            }
            dst.copy_from_slice(resolve(self.output, inputs, &scratch, s, len, &mut left));
        }
    }
}

fn value_shape<'a>(v: TileValue, inputs: &'a [&Tensor], temps: &'a [Vec<usize>]) -> &'a [usize] {
    match v {
        TileValue::Input(i) => inputs[i].shape(),
        TileValue::Temp(i) => &temps[i],
        TileValue::Scalar(_) => &[],
    }
}
fn value_tensor(v: TileValue, inputs: &[&Tensor], temps: &[Tensor]) -> Tensor {
    match v {
        TileValue::Input(i) => inputs[i].clone(),
        TileValue::Temp(i) => temps[i].clone(),
        TileValue::Scalar(v) => Tensor::scalar_dtype(v, inputs[0].dtype()),
    }
}
fn resolve<'a, T: Float>(
    v: TileValue,
    inputs: &'a [Tensor],
    scratch: &'a [T],
    start: usize,
    len: usize,
    buf: &'a mut [T],
) -> &'a [T] {
    match v {
        TileValue::Temp(i) => &scratch[i * TILE_ELEMS..i * TILE_ELEMS + len],
        TileValue::Scalar(v) => {
            buf[..len].fill(T::from_f64(v));
            &buf[..len]
        }
        TileValue::Input(i) => {
            let t = &inputs[i];
            let data = t.data::<T>();
            if t.is_contiguous() {
                return &data[t.offset() + start..t.offset() + start + len];
            }
            for (j, v) in buf[..len].iter_mut().enumerate() {
                let mut flat = start + j;
                let mut off = t.offset() as isize;
                for (&dim, &stride) in t.shape().iter().zip(t.strides()).rev() {
                    off += (flat % dim) as isize * stride;
                    flat /= dim;
                }
                *v = data[off as usize];
            }
            &buf[..len]
        }
    }
}
fn unary_run<T: Float>(op: TileUnary, out: &mut [T], x: &[T]) {
    match op {
        TileUnary::Exp => T::exp_slice(x, out),
        TileUnary::Sigmoid => T::sigmoid_slice(x, out),
        TileUnary::Log => T::log_slice(x, out),
        TileUnary::Tanh => T::tanh_slice(x, out),
        TileUnary::Gelu => T::gelu_slice(x, out),
        TileUnary::Neg => simd::map1(out, x, |v| v.neg()),
        TileUnary::Abs => simd::map1(out, x, |v| v.abs()),
        TileUnary::Sqrt => simd::map1(out, x, |v| v.sqrt()),
        TileUnary::Relu => simd::map1(out, x, |v| if v > T::zero() { v } else { T::zero() }),
    }
}
fn pow_scalar_run<T: Float>(out: &mut [T], x: &[T], s: T) {
    use std::any::TypeId;
    unsafe {
        if TypeId::of::<T>() == TypeId::of::<f32>() {
            let sv: f32 = std::mem::transmute_copy(&s);
            simd::pow_scalar_f32_checked(out.as_mut_ptr() as *mut f32, x.as_ptr() as *const f32, out.len(), sv, false);
        } else {
            let sv: f64 = std::mem::transmute_copy(&s);
            simd::pow_scalar_f64_checked(out.as_mut_ptr() as *mut f64, x.as_ptr() as *const f64, out.len(), sv, false);
        }
    }
}
fn binary_run<T: Float>(op: TileBinary, out: &mut [T], x: &[T], y: &[T]) {
    use std::any::TypeId;
    match op {
        TileBinary::Add => simd::map2(out, x, y, |a, b| a.add(b)),
        TileBinary::Sub => simd::map2(out, x, y, |a, b| a.sub(b)),
        TileBinary::Mul => simd::map2(out, x, y, |a, b| a.mul(b)),
        TileBinary::Div => simd::map2(out, x, y, |a, b| a.div(b)),
        TileBinary::FloorDiv => simd::map2(out, x, y, |a, b| a.floor_div(b)),
        TileBinary::Rem => simd::map2(out, x, y, |a, b| a.floor_mod(b)),
        TileBinary::Pow => unsafe {
            if TypeId::of::<T>() == TypeId::of::<f32>() {
                simd::pow_contig_f32_checked(
                    out.as_mut_ptr() as *mut f32,
                    x.as_ptr() as *const f32,
                    y.as_ptr() as *const f32,
                    out.len(),
                    false,
                );
            } else {
                simd::pow_contig_f64_checked(
                    out.as_mut_ptr() as *mut f64,
                    x.as_ptr() as *const f64,
                    y.as_ptr() as *const f64,
                    out.len(),
                    false,
                );
            }
        },
        TileBinary::Maximum => simd::map2(out, x, y, |a, b| if a != a || a > b { a } else { b }),
        TileBinary::Minimum => simd::map2(out, x, y, |a, b| if a != a || a < b { a } else { b }),
    }
}
fn unary_tensor(op: TileUnary, x: &Tensor) -> Result<Tensor> {
    match op {
        TileUnary::Neg => x.neg(),
        TileUnary::Abs => x.abs(),
        TileUnary::Exp => x.exp(),
        TileUnary::Log => x.log(),
        TileUnary::Sqrt => x.sqrt(),
        TileUnary::Tanh => x.tanh(),
        TileUnary::Sigmoid => x.sigmoid(),
        TileUnary::Relu => x.relu(),
        TileUnary::Gelu => x.gelu(),
    }
}
fn binary_tensor(op: TileBinary, x: &Tensor, y: &Tensor) -> Result<Tensor> {
    match op {
        TileBinary::Add => x.add(y),
        TileBinary::Sub => x.sub(y),
        TileBinary::Mul => x.mul(y),
        TileBinary::Div => x.div(y),
        TileBinary::FloorDiv => x.floor_div(y),
        TileBinary::Rem => x.rem(y),
        TileBinary::Pow => x.pow(y),
        TileBinary::Maximum => crate::maximum(x, y),
        TileBinary::Minimum => crate::minimum(x, y),
    }
}
fn reduce_value<T: Num>(op: TileReduction, a: T, b: T) -> T {
    match op {
        TileReduction::Sum => a.add(b),
        TileReduction::Prod => a.mul(b),
        TileReduction::Max => {
            if a != a || a > b {
                a
            } else {
                b
            }
        }
        TileReduction::Min => {
            if a != a || a < b {
                a
            } else {
                b
            }
        }
    }
}
fn pairwise<T: Num>(p: &[T], op: TileReduction) -> T {
    if p.len() == 1 {
        return p[0];
    }
    let mid = p.len().div_ceil(2);
    reduce_value(op, pairwise(&p[..mid], op), pairwise(&p[mid..], op))
}
#[inline(always)]
fn map3_impl<T: Float>(out: &mut [T], a: &[T], b: &[T], c: &[T], check: bool, bad: &AtomicUsize) {
    let (mut product_bad, mut sum_bad) = (false, false);
    for i in 0..out.len() {
        let product = b[i].mul(c[i]);
        let sum = a[i].add(product);
        if check {
            product_bad |= !product.to_f64().is_finite()
                && b[i].to_f64().is_finite()
                && c[i].to_f64().is_finite();
            sum_bad |= !sum.to_f64().is_finite()
                && a[i].to_f64().is_finite()
                && product.to_f64().is_finite();
        }
        out[i] = if sum > T::zero() { sum } else { T::zero() };
    }
    if product_bad {
        bad.fetch_min(0, Ordering::Relaxed);
    }
    if sum_bad {
        bad.fetch_min(1, Ordering::Relaxed);
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn map3_avx2<T: Float>(
    out: &mut [T],
    a: &[T],
    b: &[T],
    c: &[T],
    check: bool,
    bad: &AtomicUsize,
) {
    // Large fresh outputs will not fit in cache. Streaming stores avoid the
    // read-for-ownership traffic; each worker fences before the pool joins.
    // Small/reduction tiles use normal stores because their output is reused.
    if out.len() < 262_144 || (out.as_ptr() as usize) % 32 != 0 {
        return map3_impl(out, a, b, c, check, bad);
    }
    use std::arch::x86_64::*;
    let mut i = 0;
    let (mut product_bad, mut sum_bad) = (0, 0);
    // SAFETY: Float inherits sealed Elem, so T is f32 or f64. The caller
    // supplies inputs at least out.len() long and a fresh disjoint output.
    // Streaming stores require the 32-byte alignment checked above.
    if T::DTYPE == DType::F32 {
        let (a, b, c) = (
            a.as_ptr() as *const f32,
            b.as_ptr() as *const f32,
            c.as_ptr() as *const f32,
        );
        let dst = out.as_mut_ptr() as *mut f32;
        let zero = _mm256_setzero_ps();
        while i + 32 <= out.len() {
            for lane in [0, 8, 16, 24] {
                let j = i + lane;
                let av = _mm256_loadu_ps(a.add(j));
                let bv = _mm256_loadu_ps(b.add(j));
                let cv = _mm256_loadu_ps(c.add(j));
                let product = _mm256_mul_ps(bv, cv);
                let sum = _mm256_add_ps(av, product);
                if check {
                    let sign = _mm256_set1_ps(-0.0);
                    let inf = _mm256_set1_ps(f32::INFINITY);
                    let finite = |x| _mm256_cmp_ps(_mm256_andnot_ps(sign, x), inf, _CMP_LT_OQ);
                    let pf = finite(product);
                    product_bad |= _mm256_movemask_ps(_mm256_andnot_ps(
                        pf,
                        _mm256_and_ps(finite(bv), finite(cv)),
                    ));
                    sum_bad |= _mm256_movemask_ps(_mm256_andnot_ps(
                        finite(sum),
                        _mm256_and_ps(finite(av), pf),
                    ));
                }
                _mm256_stream_ps(dst.add(j), _mm256_max_ps(sum, zero));
            }
            i += 32;
        }
    } else {
        let (a, b, c) = (
            a.as_ptr() as *const f64,
            b.as_ptr() as *const f64,
            c.as_ptr() as *const f64,
        );
        let dst = out.as_mut_ptr() as *mut f64;
        let zero = _mm256_setzero_pd();
        while i + 16 <= out.len() {
            for lane in [0, 4, 8, 12] {
                let j = i + lane;
                let av = _mm256_loadu_pd(a.add(j));
                let bv = _mm256_loadu_pd(b.add(j));
                let cv = _mm256_loadu_pd(c.add(j));
                let product = _mm256_mul_pd(bv, cv);
                let sum = _mm256_add_pd(av, product);
                if check {
                    let sign = _mm256_set1_pd(-0.0);
                    let inf = _mm256_set1_pd(f64::INFINITY);
                    let finite = |x| _mm256_cmp_pd(_mm256_andnot_pd(sign, x), inf, _CMP_LT_OQ);
                    let pf = finite(product);
                    product_bad |= _mm256_movemask_pd(_mm256_andnot_pd(
                        pf,
                        _mm256_and_pd(finite(bv), finite(cv)),
                    ));
                    sum_bad |= _mm256_movemask_pd(_mm256_andnot_pd(
                        finite(sum),
                        _mm256_and_pd(finite(av), pf),
                    ));
                }
                _mm256_stream_pd(dst.add(j), _mm256_max_pd(sum, zero));
            }
            i += 16;
        }
    }
    map3_impl(&mut out[i..], &a[i..], &b[i..], &c[i..], check, bad);
    if product_bad != 0 {
        bad.fetch_min(0, Ordering::Relaxed);
    }
    if sum_bad != 0 {
        bad.fetch_min(1, Ordering::Relaxed);
    }
    _mm_sfence();
}
fn map3<T: Float>(out: &mut [T], a: &[T], b: &[T], c: &[T], check: bool, bad: &AtomicUsize) {
    #[cfg(target_arch = "x86_64")]
    if crate::has_avx2_fma() {
        return unsafe { map3_avx2(out, a, b, c, check, bad) };
    }
    map3_impl(out, a, b, c, check, bad)
}
