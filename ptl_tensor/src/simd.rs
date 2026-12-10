//! Runtime-dispatched elementwise helpers.
//!
//! Generic loops are compiled twice: once for the baseline target and once
//! inside a `#[target_feature(enable = "avx2,fma")]` wrapper, so LLVM emits
//! 8-lane AVX2 code for them. `exp` / `sigmoid` for f32 use hand-written AVX2.

#[cfg(target_arch = "x86_64")]
use crate::cpu::has_avx2_fma;

#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::*;

macro_rules! dispatch {
    ($impl_fn:ident, $avx_fn:ident, ($($arg:ident),*)) => {{
        #[cfg(target_arch = "x86_64")]
        {
            if has_avx2_fma() {
                return unsafe { $avx_fn($($arg),*) };
            }
        }
        $impl_fn($($arg),*)
    }};
}

#[inline(always)]
fn map1_impl<T: Copy, U: Copy, F: Fn(T) -> U>(o: &mut [U], a: &[T], f: F) {
    let n = o.len().min(a.len());
    let (o, a) = (&mut o[..n], &a[..n]);
    for i in 0..n {
        o[i] = f(a[i]);
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn map1_avx2<T: Copy, U: Copy, F: Fn(T) -> U>(o: &mut [U], a: &[T], f: F) {
    map1_impl(o, a, f)
}
/// `o[i] = f(a[i])`
#[inline]
pub(crate) fn map1<T: Copy, U: Copy, F: Fn(T) -> U>(o: &mut [U], a: &[T], f: F) {
    dispatch!(map1_impl, map1_avx2, (o, a, f))
}

#[inline(always)]
fn map2_impl<T: Copy, U: Copy, F: Fn(T, T) -> U>(o: &mut [U], a: &[T], b: &[T], f: F) {
    let n = o.len().min(a.len()).min(b.len());
    let (o, a, b) = (&mut o[..n], &a[..n], &b[..n]);
    for i in 0..n {
        o[i] = f(a[i], b[i]);
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn map2_avx2<T: Copy, U: Copy, F: Fn(T, T) -> U>(o: &mut [U], a: &[T], b: &[T], f: F) {
    map2_impl(o, a, b, f)
}
/// `o[i] = f(a[i], b[i])`
#[inline]
pub(crate) fn map2<T: Copy, U: Copy, F: Fn(T, T) -> U>(o: &mut [U], a: &[T], b: &[T], f: F) {
    dispatch!(map2_impl, map2_avx2, (o, a, b, f))
}

#[inline(always)]
fn acc_impl<T: Copy, F: Fn(T, T) -> T>(o: &mut [T], a: &[T], f: F) {
    let n = o.len().min(a.len());
    let (o, a) = (&mut o[..n], &a[..n]);
    for i in 0..n {
        o[i] = f(o[i], a[i]);
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn acc_avx2<T: Copy, F: Fn(T, T) -> T>(o: &mut [T], a: &[T], f: F) {
    acc_impl(o, a, f)
}
/// `o[i] = f(o[i], a[i])`
#[inline]
pub(crate) fn acc<T: Copy, F: Fn(T, T) -> T>(o: &mut [T], a: &[T], f: F) {
    dispatch!(acc_impl, acc_avx2, (o, a, f))
}

#[inline(always)]
fn fold_impl<T: Copy, F: Fn(T, T) -> T>(x: &[T], init: T, f: F) -> T {
    // 16 independent lanes so LLVM can vectorize without reassociation.
    let mut lanes = [init; 16];
    let chunks = x.chunks_exact(16);
    let rem = chunks.remainder();
    for c in chunks {
        for i in 0..16 {
            lanes[i] = f(lanes[i], c[i]);
        }
    }
    let mut r = init;
    for v in lanes {
        r = f(r, v);
    }
    for &v in rem {
        r = f(r, v);
    }
    r
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn fold_avx2<T: Copy, F: Fn(T, T) -> T>(x: &[T], init: T, f: F) -> T {
    fold_impl(x, init, f)
}
/// Lane-parallel fold; `init` must be an identity of `f` (0 for sum, -inf for max).
#[inline]
pub(crate) fn fold<T: Copy, F: Fn(T, T) -> T>(x: &[T], init: T, f: F) -> T {
    dispatch!(fold_impl, fold_avx2, (x, init, f))
}

// ---------------------------------------------------------------- exp (f32)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn exp_ps(x0: __m256) -> __m256 {
    // Cephes-style: exp(x) = 2^n * p(r), r = x - n ln2, |r| <= ln2/2.
    let x = _mm256_min_ps(_mm256_max_ps(x0, _mm256_set1_ps(-87.336_55)), _mm256_set1_ps(88.722_83));
    let fx = _mm256_round_ps(
        _mm256_mul_ps(x, _mm256_set1_ps(std::f32::consts::LOG2_E)),
        _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC,
    );
    let r = _mm256_fnmadd_ps(fx, _mm256_set1_ps(0.693_359_4), x);
    let r = _mm256_fnmadd_ps(fx, _mm256_set1_ps(-2.121_944_4e-4), r);
    let mut y = _mm256_set1_ps(1.987_569_1e-4);
    y = _mm256_fmadd_ps(y, r, _mm256_set1_ps(1.398_199_9e-3));
    y = _mm256_fmadd_ps(y, r, _mm256_set1_ps(8.333_452e-3));
    y = _mm256_fmadd_ps(y, r, _mm256_set1_ps(4.166_579_6e-2));
    y = _mm256_fmadd_ps(y, r, _mm256_set1_ps(1.666_666_5e-1));
    y = _mm256_fmadd_ps(y, r, _mm256_set1_ps(5.000_000_1e-1));
    let r2 = _mm256_mul_ps(r, r);
    y = _mm256_fmadd_ps(y, r2, r);
    y = _mm256_add_ps(y, _mm256_set1_ps(1.0));
    // 2^n as 2^n1 * 2^n2 so both factors stay normal for n in [-126, 128].
    let n = _mm256_cvtps_epi32(fx);
    let n1 = _mm256_srai_epi32(n, 1);
    let n2 = _mm256_sub_epi32(n, n1);
    let bias = _mm256_set1_epi32(127);
    let e1 = _mm256_castsi256_ps(_mm256_slli_epi32(_mm256_add_epi32(n1, bias), 23));
    let e2 = _mm256_castsi256_ps(_mm256_slli_epi32(_mm256_add_epi32(n2, bias), 23));
    let y = _mm256_mul_ps(_mm256_mul_ps(y, e1), e2);
    // Underflow -> 0.
    let under = _mm256_cmp_ps(x0, _mm256_set1_ps(-87.336_55), _CMP_LT_OQ);
    let y = _mm256_blendv_ps(y, _mm256_setzero_ps(), under);
    // Overflow -> inf, NaN -> NaN.
    let over = _mm256_cmp_ps(x0, _mm256_set1_ps(88.722_83), _CMP_GT_OQ);
    let y = _mm256_blendv_ps(y, _mm256_set1_ps(f32::INFINITY), over);
    let nan = _mm256_cmp_ps(x0, x0, _CMP_UNORD_Q);
    _mm256_blendv_ps(y, x0, nan)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_f32_avx2_ptr(x: *const f32, out: *mut f32, n: usize) {
    let mut i = 0;
    while i + 8 <= n {
        let v = _mm256_loadu_ps(x.add(i));
        _mm256_storeu_ps(out.add(i), exp_ps(v));
        i += 8;
    }
    if i < n {
        let mut buf = [0f32; 8];
        std::ptr::copy_nonoverlapping(x.add(i), buf.as_mut_ptr(), n - i);
        let mut res = [0f32; 8];
        _mm256_storeu_ps(res.as_mut_ptr(), exp_ps(_mm256_loadu_ps(buf.as_ptr())));
        std::ptr::copy_nonoverlapping(res.as_ptr(), out.add(i), n - i);
    }
}
#[cfg(target_arch = "x86_64")]
unsafe fn exp_f32_avx2(x: &[f32], out: &mut [f32]) {
    exp_f32_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
}
#[cfg(target_arch = "x86_64")]
unsafe fn exp_f32_inplace_avx2(v: &mut [f32]) {
    exp_f32_avx2_ptr(v.as_ptr(), v.as_mut_ptr(), v.len())
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sigmoid_f32_avx2(x: &[f32], out: &mut [f32]) {
    let n = x.len().min(out.len());
    let one = _mm256_set1_ps(1.0);
    let sign = _mm256_set1_ps(-0.0);
    let mut i = 0;
    let go = |v: __m256| -> __m256 {
        let e = exp_ps(_mm256_xor_ps(v, sign));
        _mm256_div_ps(one, _mm256_add_ps(one, e))
    };
    while i + 8 <= n {
        let v = _mm256_loadu_ps(x.as_ptr().add(i));
        _mm256_storeu_ps(out.as_mut_ptr().add(i), go(v));
        i += 8;
    }
    if i < n {
        let mut buf = [0f32; 8];
        buf[..n - i].copy_from_slice(&x[i..n]);
        let mut res = [0f32; 8];
        _mm256_storeu_ps(res.as_mut_ptr(), go(_mm256_loadu_ps(buf.as_ptr())));
        out[i..n].copy_from_slice(&res[..n - i]);
    }
}

fn exp_f32_scalar(x: &[f32], out: &mut [f32]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = v.exp();
    }
}
fn sigmoid_f32_scalar(x: &[f32], out: &mut [f32]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = 1.0 / (1.0 + (-v).exp());
    }
}

/// `out = exp(x)` for f32.
pub(crate) fn exp_f32(x: &[f32], out: &mut [f32]) {
    dispatch!(exp_f32_scalar, exp_f32_avx2, (x, out))
}
fn exp_f32_inplace_scalar(v: &mut [f32]) {
    for x in v.iter_mut() {
        *x = x.exp();
    }
}
/// `v = exp(v)` for f32.
pub(crate) fn exp_f32_inplace(v: &mut [f32]) {
    dispatch!(exp_f32_inplace_scalar, exp_f32_inplace_avx2, (v))
}
/// `out = sigmoid(x)` for f32.
pub(crate) fn sigmoid_f32(x: &[f32], out: &mut [f32]) {
    dispatch!(sigmoid_f32_scalar, sigmoid_f32_avx2, (x, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn simd_exp_matches_scalar() {
        let xs: Vec<f32> = (0..2003).map(|i| -100.0 + i as f32 * 0.1).chain([f32::NAN, 0.0, -0.0, 89.0, -1e-7, 1e-7]).collect();
        let mut a = vec![0f32; xs.len()];
        let mut b = vec![0f32; xs.len()];
        exp_f32(&xs, &mut a);
        exp_f32_scalar(&xs, &mut b);
        for i in 0..xs.len() {
            let (x, y) = (a[i], b[i]);
            if y.is_nan() {
                assert!(x.is_nan());
            } else if y.is_infinite() {
                assert!(x.is_infinite(), "x={} got {x}", xs[i]);
            } else if y < 1.2e-38 {
                assert!(x < 1.2e-37);
            } else {
                assert!(((x - y) / y).abs() < 3e-7, "exp({}) = {x} vs {y}", xs[i]);
            }
        }
        let mut s = vec![0f32; xs.len()];
        let mut t = vec![0f32; xs.len()];
        sigmoid_f32(&xs, &mut s);
        sigmoid_f32_scalar(&xs, &mut t);
        for i in 0..xs.len() - 6 {
            assert!((s[i] - t[i]).abs() < 1e-6);
        }
    }

    #[test]
    fn fold_and_maps() {
        let x: Vec<f32> = (0..1000).map(|i| i as f32).collect();
        assert_eq!(fold(&x, 0.0, |a, b| a + b), 499500.0);
        assert_eq!(fold(&x, f32::NEG_INFINITY, f32::max), 999.0);
        let mut o = vec![0f32; 1000];
        map2(&mut o, &x, &x, |a, b| a * b);
        assert_eq!(o[31], 961.0);
        acc(&mut o, &x, |a, b| a - b);
        assert_eq!(o[3], 6.0);
        map1(&mut o, &x, |a| a + 1.0);
        assert_eq!(o[999], 1000.0);
    }
}
