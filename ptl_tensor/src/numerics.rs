//! M5 numerical policy. The guard is thread-local and restores the caller's policy.
use crate::{DType, ErrorKind, Result, Tensor, TensorError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::{cell::Cell, marker::PhantomData, rc::Rc};

thread_local! { static ALLOW: Cell<bool> = const { Cell::new(false) }; }

pub struct NonfiniteGuard {
    previous: bool,
    _thread: PhantomData<Rc<()>>,
}
impl Drop for NonfiniteGuard {
    fn drop(&mut self) {
        ALLOW.with(|p| p.set(self.previous));
    }
}
pub fn allow_nonfinite(allow: bool) -> NonfiniteGuard {
    NonfiniteGuard {
        previous: ALLOW.with(|p| p.replace(allow)),
        _thread: PhantomData,
    }
}
pub fn nonfinite_allowed() -> bool {
    ALLOW.with(Cell::get)
}

pub(crate) fn bad(t: &Tensor) -> bool {
    match t.dtype() {
        DType::F32 => t
            .as_slice::<f32>()
            .map(bad_f32_slice)
            .unwrap_or_else(|_| t.to_f64_vec().iter().any(|x| !x.is_finite())),
        DType::F64 => t
            .as_slice::<f64>()
            .map(bad_f64_slice)
            .unwrap_or_else(|_| t.to_f64_vec().iter().any(|x| !x.is_finite())),
        _ => false,
    }
}

/// Check the result before recording its VJP. Propagated non-finite operands remain legal.
/// Elementwise checks inspect the corresponding broadcast operands on the fault path.
pub(crate) fn checked(
    out: Tensor,
    inputs: &[&Tensor],
    op: &str,
    elementwise: bool,
) -> Result<Tensor> {
    if nonfinite_allowed() || !bad(&out) {
        return Ok(out);
    }
    checked_fault(out, inputs, op, elementwise)
}

/// Fast path when the producing kernel already fused non-finite detection into its write pass.
/// When `!any_bad`, skips the full output scan completely; when `any_bad`, runs exact fault attribution.
#[inline]
pub(crate) fn checked_if(
    out: Tensor,
    any_bad: bool,
    inputs: &[&Tensor],
    op: &str,
    elementwise: bool,
) -> Result<Tensor> {
    if !any_bad || nonfinite_allowed() {
        return Ok(out);
    }
    checked_fault(out, inputs, op, elementwise)
}

#[cold]
#[inline(never)]
fn checked_fault(
    out: Tensor,
    inputs: &[&Tensor],
    op: &str,
    elementwise: bool,
) -> Result<Tensor> {
    let created = if elementwise {
        let args = inputs
            .iter()
            .map(|t| t.broadcast_raw(out.shape()).map(|t| t.to_f64_vec()))
            .collect::<Result<Vec<_>>>()?;
        out.to_f64_vec()
            .iter()
            .enumerate()
            .any(|(i, x)| !x.is_finite() && args.iter().all(|a| a[i].is_finite()))
    } else if op == "matmul" && inputs.len() == 2 && out.ndim() >= 2 {
        let (a, b) = (inputs[0], inputs[1]);
        let rank = out.ndim();
        let (m, n, k) = (
            out.shape()[rank - 2],
            out.shape()[rank - 1],
            a.shape()[a.ndim() - 1],
        );
        let mut ashape = out.shape()[..rank - 2].to_vec();
        ashape.extend([m, k]);
        let mut bshape = out.shape()[..rank - 2].to_vec();
        bshape.extend([k, n]);
        let av = a.broadcast_raw(&ashape)?.to_f64_vec();
        let bv = b.broadcast_raw(&bshape)?.to_f64_vec();
        out.to_f64_vec().iter().enumerate().any(|(i, v)| {
            let batch = i / (m * n);
            let row = (i / n) % m;
            let col = i % n;
            !v.is_finite()
                && (0..k).all(|j| {
                    av[(batch * m + row) * k + j].is_finite()
                        && bv[(batch * k + j) * n + col].is_finite()
                })
        })
    } else {
        inputs.iter().all(|t| !bad(t))
    };
    if created {
        Err(TensorError::new(
            ErrorKind::Nonfinite,
            format!("{op} created NaN or infinity from finite inputs"),
        ))
    } else {
        Ok(out)
    }
}

/// Axis reductions and softmax must inspect each input group independently:
/// a propagated infinity in another row cannot hide a new overflow.
pub(crate) fn checked_reduction(
    out: Tensor,
    input: &Tensor,
    axis: Option<usize>,
    op: &str,
) -> Result<Tensor> {
    if nonfinite_allowed() || !bad(&out) {
        return Ok(out);
    }
    let (outer, n, inner, _) = crate::kernels::split_axis(input.shape(), axis);
    let source = input.to_f64_vec();
    let created = out.to_f64_vec().iter().enumerate().any(|(j, v)| {
        let o = j / inner;
        let i = j % inner;
        !v.is_finite() && (0..n).all(|k| source[(o * n + k) * inner + i].is_finite())
    });
    let _ = outer;
    if created {
        Err(TensorError::new(
            ErrorKind::Nonfinite,
            format!("{op} created NaN or infinity from finite inputs"),
        ))
    } else {
        Ok(out)
    }
}

#[inline]
pub(crate) fn checked_softmax_if(
    out: Tensor,
    any_bad: bool,
    input: &Tensor,
    op: &str,
) -> Result<Tensor> {
    if !any_bad || nonfinite_allowed() {
        return Ok(out);
    }
    checked_softmax_fault(out, input, op)
}

#[cold]
#[inline(never)]
fn checked_softmax_fault(out: Tensor, input: &Tensor, op: &str) -> Result<Tensor> {
    let n = *input.shape().last().unwrap();
    let source = input.to_f64_vec();
    let output = out.to_f64_vec();
    let created = source
        .chunks(n)
        .zip(output.chunks(n))
        .any(|(a, b)| a.iter().all(|v| v.is_finite()) && b.iter().any(|v| !v.is_finite()));
    if created {
        Err(TensorError::new(
            ErrorKind::Nonfinite,
            format!("{op} created NaN or infinity from finite inputs"),
        ))
    } else {
        Ok(out)
    }
}

#[inline]
fn bad_f32_chunk(values: &[f32]) -> bool {
    #[cfg(target_arch = "x86_64")]
    if crate::has_avx2_fma() {
        return unsafe { bad_f32_avx2(values) };
    }
    values.iter().fold(0u32, |flag, x| {
        flag | u32::from((x.to_bits() & 0x7f800000) == 0x7f800000)
    }) != 0
}

#[inline]
fn bad_f64_chunk(values: &[f64]) -> bool {
    #[cfg(target_arch = "x86_64")]
    if crate::has_avx2_fma() {
        return unsafe { bad_f64_avx2(values) };
    }
    values.iter().fold(0u64, |flag, x| {
        flag | u64::from((x.to_bits() & 0x7ff0000000000000) == 0x7ff0000000000000)
    }) != 0
}

/// Parallel + 4-YMM AVX2 non-finite check for contiguous `f32` slices.
pub(crate) fn bad_f32_slice(values: &[f32]) -> bool {
    let n = values.len();
    if n >= crate::pool::par_min_elems() * 2 && !crate::budget::is_active() && crate::pool::num_threads() > 1 {
        let hit = AtomicBool::new(false);
        crate::pool::par_range_aligned(n, crate::pool::par_min_elems(), 64, |s, e| {
            if !hit.load(Ordering::Relaxed) && bad_f32_chunk(&values[s..e]) {
                hit.store(true, Ordering::Relaxed);
            }
        });
        return hit.load(Ordering::Relaxed);
    }
    bad_f32_chunk(values)
}

/// Parallel + 4-YMM AVX2 non-finite check for contiguous `f64` slices.
pub(crate) fn bad_f64_slice(values: &[f64]) -> bool {
    let n = values.len();
    if n >= crate::pool::par_min_elems() && !crate::budget::is_active() && crate::pool::num_threads() > 1 {
        let hit = AtomicBool::new(false);
        crate::pool::par_range_aligned(n, crate::pool::par_min_elems() / 2, 64, |s, e| {
            if !hit.load(Ordering::Relaxed) && bad_f64_chunk(&values[s..e]) {
                hit.store(true, Ordering::Relaxed);
            }
        });
        return hit.load(Ordering::Relaxed);
    }
    bad_f64_chunk(values)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn bad_f32_avx2(v: &[f32]) -> bool {
    use std::arch::x86_64::*;
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let (mut b0, mut b1, mut b2, mut b3) = (
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
    );
    let p = v.as_ptr();
    let n = v.len();
    let mut i = 0;
    while i + 32 <= n {
        b0 = _mm256_or_ps(b0, _mm256_cmp_ps(_mm256_andnot_ps(sign, _mm256_loadu_ps(p.add(i))), inf, _CMP_NLT_UQ));
        b1 = _mm256_or_ps(b1, _mm256_cmp_ps(_mm256_andnot_ps(sign, _mm256_loadu_ps(p.add(i + 8))), inf, _CMP_NLT_UQ));
        b2 = _mm256_or_ps(b2, _mm256_cmp_ps(_mm256_andnot_ps(sign, _mm256_loadu_ps(p.add(i + 16))), inf, _CMP_NLT_UQ));
        b3 = _mm256_or_ps(b3, _mm256_cmp_ps(_mm256_andnot_ps(sign, _mm256_loadu_ps(p.add(i + 24))), inf, _CMP_NLT_UQ));
        i += 32;
    }
    while i + 8 <= n {
        b0 = _mm256_or_ps(b0, _mm256_cmp_ps(_mm256_andnot_ps(sign, _mm256_loadu_ps(p.add(i))), inf, _CMP_NLT_UQ));
        i += 8;
    }
    let b = _mm256_or_ps(_mm256_or_ps(b0, b1), _mm256_or_ps(b2, b3));
    _mm256_movemask_ps(b) != 0 || v[i..].iter().any(|x| !x.is_finite())
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn bad_f64_avx2(v: &[f64]) -> bool {
    use std::arch::x86_64::*;
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let (mut b0, mut b1, mut b2, mut b3) = (
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
    );
    let p = v.as_ptr();
    let n = v.len();
    let mut i = 0;
    while i + 16 <= n {
        b0 = _mm256_or_pd(b0, _mm256_cmp_pd(_mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i))), inf, _CMP_NLT_UQ));
        b1 = _mm256_or_pd(b1, _mm256_cmp_pd(_mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i + 4))), inf, _CMP_NLT_UQ));
        b2 = _mm256_or_pd(b2, _mm256_cmp_pd(_mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i + 8))), inf, _CMP_NLT_UQ));
        b3 = _mm256_or_pd(b3, _mm256_cmp_pd(_mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i + 12))), inf, _CMP_NLT_UQ));
        i += 16;
    }
    while i + 4 <= n {
        b0 = _mm256_or_pd(b0, _mm256_cmp_pd(_mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i))), inf, _CMP_NLT_UQ));
        i += 4;
    }
    let b = _mm256_or_pd(_mm256_or_pd(b0, b1), _mm256_or_pd(b2, b3));
    _mm256_movemask_pd(b) != 0 || v[i..].iter().any(|x| !x.is_finite())
}
