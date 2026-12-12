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
/// `o[i] = f(a[i])` writing directly to a raw (possibly uninitialized) output pointer.
#[inline(always)]
unsafe fn map1_ptr_impl<T: Copy, U: Copy, F: Fn(T) -> U>(o: *mut U, a: *const T, n: usize, f: F) {
    for i in 0..n {
        o.add(i).write(f(*a.add(i)));
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn map1_ptr_avx2<T: Copy, U: Copy, F: Fn(T) -> U>(o: *mut U, a: *const T, n: usize, f: F) {
    map1_ptr_impl(o, a, n, f)
}
#[inline]
pub(crate) unsafe fn map1_ptr<T: Copy, U: Copy, F: Fn(T) -> U>(o: *mut U, a: *const T, n: usize, f: F) {
    #[cfg(target_arch = "x86_64")]
    {
        if has_avx2_fma() {
            return map1_ptr_avx2(o, a, n, f);
        }
    }
    map1_ptr_impl(o, a, n, f)
}

/// `o[i] = f(a[i], b[i])` writing directly to a raw (possibly uninitialized) output pointer.
#[inline(always)]
unsafe fn map2_ptr_impl<T: Copy, U: Copy, F: Fn(T, T) -> U>(o: *mut U, a: *const T, b: *const T, n: usize, f: F) {
    for i in 0..n {
        o.add(i).write(f(*a.add(i), *b.add(i)));
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn map2_ptr_avx2<T: Copy, U: Copy, F: Fn(T, T) -> U>(o: *mut U, a: *const T, b: *const T, n: usize, f: F) {
    map2_ptr_impl(o, a, b, n, f)
}
#[inline]
pub(crate) unsafe fn map2_ptr<T: Copy, U: Copy, F: Fn(T, T) -> U>(o: *mut U, a: *const T, b: *const T, n: usize, f: F) {
    #[cfg(target_arch = "x86_64")]
    {
        if has_avx2_fma() {
            return map2_ptr_avx2(o, a, b, n, f);
        }
    }
    map2_ptr_impl(o, a, b, n, f)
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
#[inline(always)]
fn map1_inplace_impl<T: Copy, F: Fn(T) -> T>(v: &mut [T], f: F) {
    for x in v.iter_mut() {
        *x = f(*x);
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn map1_inplace_avx2<T: Copy, F: Fn(T) -> T>(v: &mut [T], f: F) {
    map1_inplace_impl(v, f)
}
/// `v[i] = f(v[i])` in place.
#[inline]
pub(crate) fn map1_inplace<T: Copy, F: Fn(T) -> T>(v: &mut [T], f: F) {
    dispatch!(map1_inplace_impl, map1_inplace_avx2, (v, f))
}

/// Lane-parallel fold; `init` must be an identity of `f` (0 for sum, -inf for max).
#[inline]
pub(crate) fn fold<T: Copy, F: Fn(T, T) -> T>(x: &[T], init: T, f: F) -> T {
    dispatch!(fold_impl, fold_avx2, (x, init, f))
}

// ---------------------------------------------------------------- reductions (4-YMM AVX2)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn hsum_ps(v: __m256) -> f32 {
    let hi = _mm256_extractf128_ps(v, 1);
    let lo = _mm256_castps256_ps128(v);
    let s = _mm_add_ps(lo, hi);
    let s = _mm_add_ps(s, _mm_movehdup_ps(s));
    _mm_cvtss_f32(_mm_add_ss(s, _mm_movehl_ps(s, s)))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn hsum_pd(v: __m256d) -> f64 {
    let hi = _mm256_extractf128_pd(v, 1);
    let lo = _mm256_castpd256_pd128(v);
    let s = _mm_add_pd(lo, hi);
    _mm_cvtsd_f64(_mm_add_sd(s, _mm_unpackhi_pd(s, s)))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sum_f32_avx2(x: &[f32]) -> f32 {
    let n = x.len();
    let p = x.as_ptr();
    let (mut s0, mut s1, mut s2, mut s3) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps());
    let mut i = 0;
    while i + 32 <= n {
        s0 = _mm256_add_ps(s0, _mm256_loadu_ps(p.add(i)));
        s1 = _mm256_add_ps(s1, _mm256_loadu_ps(p.add(i + 8)));
        s2 = _mm256_add_ps(s2, _mm256_loadu_ps(p.add(i + 16)));
        s3 = _mm256_add_ps(s3, _mm256_loadu_ps(p.add(i + 24)));
        i += 32;
    }
    while i + 8 <= n {
        s0 = _mm256_add_ps(s0, _mm256_loadu_ps(p.add(i)));
        i += 8;
    }
    let mut r = hsum_ps(_mm256_add_ps(_mm256_add_ps(s0, s1), _mm256_add_ps(s2, s3)));
    while i < n {
        r += *p.add(i);
        i += 1;
    }
    r
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sum_f64_avx2(x: &[f64]) -> f64 {
    let n = x.len();
    let p = x.as_ptr();
    let (mut s0, mut s1, mut s2, mut s3) = (_mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd());
    let mut i = 0;
    while i + 16 <= n {
        s0 = _mm256_add_pd(s0, _mm256_loadu_pd(p.add(i)));
        s1 = _mm256_add_pd(s1, _mm256_loadu_pd(p.add(i + 4)));
        s2 = _mm256_add_pd(s2, _mm256_loadu_pd(p.add(i + 8)));
        s3 = _mm256_add_pd(s3, _mm256_loadu_pd(p.add(i + 12)));
        i += 16;
    }
    while i + 4 <= n {
        s0 = _mm256_add_pd(s0, _mm256_loadu_pd(p.add(i)));
        i += 4;
    }
    let mut r = hsum_pd(_mm256_add_pd(_mm256_add_pd(s0, s1), _mm256_add_pd(s2, s3)));
    while i < n {
        r += *p.add(i);
        i += 1;
    }
    r
}

fn sum_f32_scalar(x: &[f32]) -> f32 {
    fold_impl(x, 0.0f32, |a, b| a + b)
}
fn sum_f64_scalar(x: &[f64]) -> f64 {
    fold_impl(x, 0.0f64, |a, b| a + b)
}
pub(crate) fn sum_f32(x: &[f32]) -> f32 {
    dispatch!(sum_f32_scalar, sum_f32_avx2, (x))
}
pub(crate) fn sum_f64(x: &[f64]) -> f64 {
    dispatch!(sum_f64_scalar, sum_f64_avx2, (x))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sum_sq_f32_avx2(x: &[f32]) -> f32 {
    let n = x.len();
    let p = x.as_ptr();
    let (mut s0, mut s1, mut s2, mut s3) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps());
    let mut i = 0;
    while i + 32 <= n {
        let v0 = _mm256_loadu_ps(p.add(i));
        let v1 = _mm256_loadu_ps(p.add(i + 8));
        let v2 = _mm256_loadu_ps(p.add(i + 16));
        let v3 = _mm256_loadu_ps(p.add(i + 24));
        s0 = _mm256_fmadd_ps(v0, v0, s0);
        s1 = _mm256_fmadd_ps(v1, v1, s1);
        s2 = _mm256_fmadd_ps(v2, v2, s2);
        s3 = _mm256_fmadd_ps(v3, v3, s3);
        i += 32;
    }
    while i + 8 <= n {
        let v0 = _mm256_loadu_ps(p.add(i));
        s0 = _mm256_fmadd_ps(v0, v0, s0);
        i += 8;
    }
    let mut r = hsum_ps(_mm256_add_ps(_mm256_add_ps(s0, s1), _mm256_add_ps(s2, s3)));
    while i < n {
        let v = *p.add(i);
        r = v.mul_add(v, r);
        i += 1;
    }
    r
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sum_sq_f64_avx2(x: &[f64]) -> f64 {
    let n = x.len();
    let p = x.as_ptr();
    let (mut s0, mut s1, mut s2, mut s3) = (_mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd());
    let mut i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_pd(p.add(i));
        let v1 = _mm256_loadu_pd(p.add(i + 4));
        let v2 = _mm256_loadu_pd(p.add(i + 8));
        let v3 = _mm256_loadu_pd(p.add(i + 12));
        s0 = _mm256_fmadd_pd(v0, v0, s0);
        s1 = _mm256_fmadd_pd(v1, v1, s1);
        s2 = _mm256_fmadd_pd(v2, v2, s2);
        s3 = _mm256_fmadd_pd(v3, v3, s3);
        i += 16;
    }
    while i + 4 <= n {
        let v0 = _mm256_loadu_pd(p.add(i));
        s0 = _mm256_fmadd_pd(v0, v0, s0);
        i += 4;
    }
    let mut r = hsum_pd(_mm256_add_pd(_mm256_add_pd(s0, s1), _mm256_add_pd(s2, s3)));
    while i < n {
        let v = *p.add(i);
        r = v.mul_add(v, r);
        i += 1;
    }
    r
}

fn sum_sq_f32_scalar(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |a, &v| a + v * v)
}
fn sum_sq_f64_scalar(x: &[f64]) -> f64 {
    x.iter().fold(0.0f64, |a, &v| a + v * v)
}
pub(crate) fn sum_sq_f32(x: &[f32]) -> f32 {
    dispatch!(sum_sq_f32_scalar, sum_sq_f32_avx2, (x))
}
pub(crate) fn sum_sq_f64(x: &[f64]) -> f64 {
    dispatch!(sum_sq_f64_scalar, sum_sq_f64_avx2, (x))
}

/// Exact NaN-propagating 4-YMM max/min for f32.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn ext_f32_avx2<const MAX: bool>(x: &[f32], init: f32) -> f32 {
    if init.is_nan() {
        return init;
    }
    let n = x.len();
    let p = x.as_ptr();
    let iv = _mm256_set1_ps(init);
    let (mut m0, mut m1, mut m2, mut m3) = (iv, iv, iv, iv);
    let mut nan = _mm256_setzero_ps();
    let mut i = 0;
    while i + 32 <= n {
        let v0 = _mm256_loadu_ps(p.add(i));
        let v1 = _mm256_loadu_ps(p.add(i + 8));
        let v2 = _mm256_loadu_ps(p.add(i + 16));
        let v3 = _mm256_loadu_ps(p.add(i + 24));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v0, v0, _CMP_UNORD_Q));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v1, v1, _CMP_UNORD_Q));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v2, v2, _CMP_UNORD_Q));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v3, v3, _CMP_UNORD_Q));
        if MAX {
            m0 = _mm256_max_ps(m0, v0);
            m1 = _mm256_max_ps(m1, v1);
            m2 = _mm256_max_ps(m2, v2);
            m3 = _mm256_max_ps(m3, v3);
        } else {
            m0 = _mm256_min_ps(m0, v0);
            m1 = _mm256_min_ps(m1, v1);
            m2 = _mm256_min_ps(m2, v2);
            m3 = _mm256_min_ps(m3, v3);
        }
        i += 32;
    }
    while i + 8 <= n {
        let v0 = _mm256_loadu_ps(p.add(i));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v0, v0, _CMP_UNORD_Q));
        m0 = if MAX { _mm256_max_ps(m0, v0) } else { _mm256_min_ps(m0, v0) };
        i += 8;
    }
    if _mm256_movemask_ps(nan) != 0 {
        return f32::NAN;
    }
    let m01 = if MAX { _mm256_max_ps(m0, m1) } else { _mm256_min_ps(m0, m1) };
    let m23 = if MAX { _mm256_max_ps(m2, m3) } else { _mm256_min_ps(m2, m3) };
    let m = if MAX { _mm256_max_ps(m01, m23) } else { _mm256_min_ps(m01, m23) };
    let mut lanes = [0f32; 8];
    _mm256_storeu_ps(lanes.as_mut_ptr(), m);
    let mut r = init;
    for v in lanes {
        r = if MAX {
            if r != r || r > v { r } else { v }
        } else if r != r || r < v {
            r
        } else {
            v
        };
    }
    while i < n {
        let v = *p.add(i);
        if v.is_nan() {
            return f32::NAN;
        }
        r = if MAX {
            if r > v { r } else { v }
        } else if r < v {
            r
        } else {
            v
        };
        i += 1;
    }
    r
}

/// Exact NaN-propagating 4-YMM max/min for f64.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn ext_f64_avx2<const MAX: bool>(x: &[f64], init: f64) -> f64 {
    if init.is_nan() {
        return init;
    }
    let n = x.len();
    let p = x.as_ptr();
    let iv = _mm256_set1_pd(init);
    let (mut m0, mut m1, mut m2, mut m3) = (iv, iv, iv, iv);
    let mut nan = _mm256_setzero_pd();
    let mut i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_pd(p.add(i));
        let v1 = _mm256_loadu_pd(p.add(i + 4));
        let v2 = _mm256_loadu_pd(p.add(i + 8));
        let v3 = _mm256_loadu_pd(p.add(i + 12));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v0, v0, _CMP_UNORD_Q));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v1, v1, _CMP_UNORD_Q));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v2, v2, _CMP_UNORD_Q));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v3, v3, _CMP_UNORD_Q));
        if MAX {
            m0 = _mm256_max_pd(m0, v0);
            m1 = _mm256_max_pd(m1, v1);
            m2 = _mm256_max_pd(m2, v2);
            m3 = _mm256_max_pd(m3, v3);
        } else {
            m0 = _mm256_min_pd(m0, v0);
            m1 = _mm256_min_pd(m1, v1);
            m2 = _mm256_min_pd(m2, v2);
            m3 = _mm256_min_pd(m3, v3);
        }
        i += 16;
    }
    while i + 4 <= n {
        let v0 = _mm256_loadu_pd(p.add(i));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v0, v0, _CMP_UNORD_Q));
        m0 = if MAX { _mm256_max_pd(m0, v0) } else { _mm256_min_pd(m0, v0) };
        i += 4;
    }
    if _mm256_movemask_pd(nan) != 0 {
        return f64::NAN;
    }
    let m01 = if MAX { _mm256_max_pd(m0, m1) } else { _mm256_min_pd(m0, m1) };
    let m23 = if MAX { _mm256_max_pd(m2, m3) } else { _mm256_min_pd(m2, m3) };
    let m = if MAX { _mm256_max_pd(m01, m23) } else { _mm256_min_pd(m01, m23) };
    let mut lanes = [0f64; 4];
    _mm256_storeu_pd(lanes.as_mut_ptr(), m);
    let mut r = init;
    for v in lanes {
        r = if MAX {
            if r != r || r > v { r } else { v }
        } else if r != r || r < v {
            r
        } else {
            v
        };
    }
    while i < n {
        let v = *p.add(i);
        if v.is_nan() {
            return f64::NAN;
        }
        r = if MAX {
            if r > v { r } else { v }
        } else if r < v {
            r
        } else {
            v
        };
        i += 1;
    }
    r
}

fn max_f32_scalar(x: &[f32], init: f32) -> f32 {
    fold_impl(x, init, |a, b| if a != a || a > b { a } else if b != b || b > a { b } else { a })
}
fn min_f32_scalar(x: &[f32], init: f32) -> f32 {
    fold_impl(x, init, |a, b| if a != a || a < b { a } else if b != b || b < a { b } else { a })
}
fn max_f64_scalar(x: &[f64], init: f64) -> f64 {
    fold_impl(x, init, |a, b| if a != a || a > b { a } else if b != b || b > a { b } else { a })
}
fn min_f64_scalar(x: &[f64], init: f64) -> f64 {
    fold_impl(x, init, |a, b| if a != a || a < b { a } else if b != b || b < a { b } else { a })
}
#[cfg(target_arch = "x86_64")]
unsafe fn max_f32_avx2(x: &[f32], init: f32) -> f32 { ext_f32_avx2::<true>(x, init) }
#[cfg(target_arch = "x86_64")]
unsafe fn min_f32_avx2(x: &[f32], init: f32) -> f32 { ext_f32_avx2::<false>(x, init) }
#[cfg(target_arch = "x86_64")]
unsafe fn max_f64_avx2(x: &[f64], init: f64) -> f64 { ext_f64_avx2::<true>(x, init) }
#[cfg(target_arch = "x86_64")]
unsafe fn min_f64_avx2(x: &[f64], init: f64) -> f64 { ext_f64_avx2::<false>(x, init) }

pub(crate) fn max_f32(x: &[f32], init: f32) -> f32 {
    dispatch!(max_f32_scalar, max_f32_avx2, (x, init))
}
pub(crate) fn min_f32(x: &[f32], init: f32) -> f32 {
    dispatch!(min_f32_scalar, min_f32_avx2, (x, init))
}
pub(crate) fn max_f64(x: &[f64], init: f64) -> f64 {
    dispatch!(max_f64_scalar, max_f64_avx2, (x, init))
}
pub(crate) fn min_f64(x: &[f64], init: f64) -> f64 {
    dispatch!(min_f64_scalar, min_f64_avx2, (x, init))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn abs_max_f64_avx2(x: &[f64]) -> f64 {
    let n = x.len();
    let p = x.as_ptr();
    let sign = _mm256_set1_pd(-0.0);
    let (mut m0, mut m1, mut m2, mut m3) = (_mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd());
    let mut nan = _mm256_setzero_pd();
    let mut i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_pd(p.add(i));
        let v1 = _mm256_loadu_pd(p.add(i + 4));
        let v2 = _mm256_loadu_pd(p.add(i + 8));
        let v3 = _mm256_loadu_pd(p.add(i + 12));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v0, v0, _CMP_UNORD_Q));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v1, v1, _CMP_UNORD_Q));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v2, v2, _CMP_UNORD_Q));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v3, v3, _CMP_UNORD_Q));
        m0 = _mm256_max_pd(m0, _mm256_andnot_pd(sign, v0));
        m1 = _mm256_max_pd(m1, _mm256_andnot_pd(sign, v1));
        m2 = _mm256_max_pd(m2, _mm256_andnot_pd(sign, v2));
        m3 = _mm256_max_pd(m3, _mm256_andnot_pd(sign, v3));
        i += 16;
    }
    while i + 4 <= n {
        let v0 = _mm256_loadu_pd(p.add(i));
        nan = _mm256_or_pd(nan, _mm256_cmp_pd(v0, v0, _CMP_UNORD_Q));
        m0 = _mm256_max_pd(m0, _mm256_andnot_pd(sign, v0));
        i += 4;
    }
    if _mm256_movemask_pd(nan) != 0 {
        return f64::NAN;
    }
    let m = _mm256_max_pd(_mm256_max_pd(m0, m1), _mm256_max_pd(m2, m3));
    let mut lanes = [0f64; 4];
    _mm256_storeu_pd(lanes.as_mut_ptr(), m);
    let mut r = lanes[0].max(lanes[1]).max(lanes[2].max(lanes[3]));
    while i < n {
        let v = (*p.add(i)).abs();
        if v.is_nan() {
            return f64::NAN;
        }
        if v > r {
            r = v;
        }
        i += 1;
    }
    r
}

fn abs_max_f64_scalar(x: &[f64]) -> f64 {
    x.iter().fold(0.0f64, |acc, &v| {
        let a = v.abs();
        if acc.is_nan() || a.is_nan() { f64::NAN } else if a > acc { a } else { acc }
    })
}
pub(crate) fn abs_max_f64(x: &[f64]) -> f64 {
    dispatch!(abs_max_f64_scalar, abs_max_f64_avx2, (x))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn abs_max_f32_avx2(x: &[f32]) -> f32 {
    let n = x.len();
    let p = x.as_ptr();
    let sign = _mm256_set1_ps(-0.0);
    let (mut m0, mut m1, mut m2, mut m3) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps());
    let mut nan = _mm256_setzero_ps();
    let mut i = 0;
    while i + 32 <= n {
        let v0 = _mm256_loadu_ps(p.add(i));
        let v1 = _mm256_loadu_ps(p.add(i + 8));
        let v2 = _mm256_loadu_ps(p.add(i + 16));
        let v3 = _mm256_loadu_ps(p.add(i + 24));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v0, v0, _CMP_UNORD_Q));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v1, v1, _CMP_UNORD_Q));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v2, v2, _CMP_UNORD_Q));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v3, v3, _CMP_UNORD_Q));
        m0 = _mm256_max_ps(m0, _mm256_andnot_ps(sign, v0));
        m1 = _mm256_max_ps(m1, _mm256_andnot_ps(sign, v1));
        m2 = _mm256_max_ps(m2, _mm256_andnot_ps(sign, v2));
        m3 = _mm256_max_ps(m3, _mm256_andnot_ps(sign, v3));
        i += 32;
    }
    while i + 8 <= n {
        let v0 = _mm256_loadu_ps(p.add(i));
        nan = _mm256_or_ps(nan, _mm256_cmp_ps(v0, v0, _CMP_UNORD_Q));
        m0 = _mm256_max_ps(m0, _mm256_andnot_ps(sign, v0));
        i += 8;
    }
    if _mm256_movemask_ps(nan) != 0 {
        return f32::NAN;
    }
    let m = _mm256_max_ps(_mm256_max_ps(m0, m1), _mm256_max_ps(m2, m3));
    let mut lanes = [0f32; 8];
    _mm256_storeu_ps(lanes.as_mut_ptr(), m);
    let mut r = 0.0f32;
    for v in lanes {
        if v > r {
            r = v;
        }
    }
    while i < n {
        let v = (*p.add(i)).abs();
        if v.is_nan() {
            return f32::NAN;
        }
        if v > r {
            r = v;
        }
        i += 1;
    }
    r
}
fn abs_max_f32_scalar(x: &[f32]) -> f32 {
    x.iter().fold(0.0f32, |acc, &v| {
        let a = v.abs();
        if acc.is_nan() || a.is_nan() { f32::NAN } else if a > acc { a } else { acc }
    })
}
pub(crate) fn abs_max_f32(x: &[f32]) -> f32 {
    dispatch!(abs_max_f32_scalar, abs_max_f32_avx2, (x))
}

// ---------------------------------------------------------------- casts (AVX2)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cast_i32_to_f64_avx2(a: &[i32], o: &mut [f64]) {
    let n = a.len().min(o.len());
    let mut i = 0;
    while i + 4 <= n {
        let v = _mm_loadu_si128(a.as_ptr().add(i) as *const __m128i);
        _mm256_storeu_pd(o.as_mut_ptr().add(i), _mm256_cvtepi32_pd(v));
        i += 4;
    }
    while i < n {
        *o.get_unchecked_mut(i) = *a.get_unchecked(i) as f64;
        i += 1;
    }
}
fn cast_i32_to_f64_scalar(a: &[i32], o: &mut [f64]) {
    let n = a.len().min(o.len());
    for i in 0..n {
        o[i] = a[i] as f64;
    }
}
pub(crate) fn cast_i32_to_f64(a: &[i32], o: &mut [f64]) {
    dispatch!(cast_i32_to_f64_scalar, cast_i32_to_f64_avx2, (a, o))
}

/// Bit-exact AVX2 `i64 -> f64` conversion: fast 4-lane bit-blend when all 4 lanes
/// lie in `[-2^51, 2^51)`, automatic exact scalar fallback for extreme 64-bit ints.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cast_i64_to_f64_avx2(a: &[i64], o: &mut [f64]) {
    let n = a.len().min(o.len());
    // Magic constant 2^52 + 2^51 = 0x4338_0000_0000_0000.
    // Adding 2^51 maps [-2^51, 2^51) -> [0, 2^52), fitting cleanly in the 52-bit mantissa!
    let offset_i = _mm256_set1_epi64x(1i64 << 51);
    let mask_hi = _mm256_set1_epi64x(!((1i64 << 52) - 1));
    let magic_bits = _mm256_set1_epi64x(0x4330_0000_0000_0000u64 as i64);
    let magic_sub = _mm256_set1_pd(f64::from_bits(0x4338_0000_0000_0000));
    let mut i = 0;
    while i + 4 <= n {
        let v = _mm256_loadu_si256(a.as_ptr().add(i) as *const __m256i);
        let biased = _mm256_add_epi64(v, offset_i);
        if _mm256_testz_si256(biased, mask_hi) != 0 {
            let f = _mm256_sub_pd(_mm256_castsi256_pd(_mm256_or_si256(biased, magic_bits)), magic_sub);
            _mm256_storeu_pd(o.as_mut_ptr().add(i), f);
        } else {
            for k in 0..4 {
                *o.get_unchecked_mut(i + k) = *a.get_unchecked(i + k) as f64;
            }
        }
        i += 4;
    }
    while i < n {
        *o.get_unchecked_mut(i) = *a.get_unchecked(i) as f64;
        i += 1;
    }
}
fn cast_i64_to_f64_scalar(a: &[i64], o: &mut [f64]) {
    let n = a.len().min(o.len());
    for i in 0..n {
        o[i] = a[i] as f64;
    }
}
pub(crate) fn cast_i64_to_f64(a: &[i64], o: &mut [f64]) {
    dispatch!(cast_i64_to_f64_scalar, cast_i64_to_f64_avx2, (a, o))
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

// ---------------------------------------------------------------- exp/sigmoid (f64)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn exp_pd(x0: __m256d) -> __m256d {
    let x = _mm256_min_pd(
        _mm256_max_pd(x0, _mm256_set1_pd(-708.396_418_532_264_1)),
        _mm256_set1_pd(709.782_712_893_384),
    );
    let fx = _mm256_round_pd(
        _mm256_mul_pd(x, _mm256_set1_pd(std::f64::consts::LOG2_E)),
        _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC,
    );
    let r = _mm256_fnmadd_pd(fx, _mm256_set1_pd(6.931_471_803_691_238_164_90e-01), x);
    let r = _mm256_fnmadd_pd(fx, _mm256_set1_pd(1.908_214_929_270_587_700_02e-10), r);
    let mut y = _mm256_set1_pd(1.0 / 6_227_020_800.0); // 1/13!
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 479_001_600.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 39_916_800.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 3_628_800.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 362_880.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 40_320.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 5_040.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 720.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 120.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 24.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(1.0 / 6.0));
    y = _mm256_fmadd_pd(y, r, _mm256_set1_pd(0.5));
    let r2 = _mm256_mul_pd(r, r);
    y = _mm256_fmadd_pd(y, r2, r);
    y = _mm256_add_pd(y, _mm256_set1_pd(1.0));
    // 2^n as 2^n1 * 2^n2 so both stay normal for n in [-1022, 1024].
    let n32 = _mm256_cvtpd_epi32(fx);
    let n1 = _mm_srai_epi32(n32, 1);
    let n2 = _mm_sub_epi32(n32, n1);
    let bias = _mm256_set1_epi64x(1023);
    let e1 = _mm256_castsi256_pd(_mm256_slli_epi64(_mm256_add_epi64(_mm256_cvtepi32_epi64(n1), bias), 52));
    let e2 = _mm256_castsi256_pd(_mm256_slli_epi64(_mm256_add_epi64(_mm256_cvtepi32_epi64(n2), bias), 52));
    let y = _mm256_mul_pd(_mm256_mul_pd(y, e1), e2);
    let under = _mm256_cmp_pd(x0, _mm256_set1_pd(-708.396_418_532_264_1), _CMP_LT_OQ);
    let y = _mm256_blendv_pd(y, _mm256_setzero_pd(), under);
    let over = _mm256_cmp_pd(x0, _mm256_set1_pd(709.782_712_893_384), _CMP_GT_OQ);
    let y = _mm256_blendv_pd(y, _mm256_set1_pd(f64::INFINITY), over);
    let nan = _mm256_cmp_pd(x0, x0, _CMP_UNORD_Q);
    _mm256_blendv_pd(y, x0, nan)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_f64_avx2_ptr(x: *const f64, out: *mut f64, n: usize) {
    let mut i = 0;
    while i + 4 <= n {
        let v = _mm256_loadu_pd(x.add(i));
        _mm256_storeu_pd(out.add(i), exp_pd(v));
        i += 4;
    }
    while i < n {
        *out.add(i) = (*x.add(i)).exp();
        i += 1;
    }
}
#[cfg(target_arch = "x86_64")]
unsafe fn exp_f64_avx2(x: &[f64], out: &mut [f64]) {
    exp_f64_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
}
#[cfg(target_arch = "x86_64")]
unsafe fn exp_f64_inplace_avx2(v: &mut [f64]) {
    exp_f64_avx2_ptr(v.as_ptr(), v.as_mut_ptr(), v.len())
}
fn exp_f64_scalar(x: &[f64], out: &mut [f64]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = v.exp();
    }
}
fn exp_f64_inplace_scalar(v: &mut [f64]) {
    for x in v.iter_mut() {
        *x = x.exp();
    }
}
pub(crate) fn exp_f64(x: &[f64], out: &mut [f64]) {
    dispatch!(exp_f64_scalar, exp_f64_avx2, (x, out))
}
pub(crate) fn exp_f64_inplace(v: &mut [f64]) {
    dispatch!(exp_f64_inplace_scalar, exp_f64_inplace_avx2, (v))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sigmoid_f64_avx2(x: &[f64], out: &mut [f64]) {
    let n = x.len().min(out.len());
    let one = _mm256_set1_pd(1.0);
    let sign = _mm256_set1_pd(-0.0);
    let mut i = 0;
    while i + 4 <= n {
        let v = _mm256_loadu_pd(x.as_ptr().add(i));
        let e = exp_pd(_mm256_xor_pd(v, sign));
        _mm256_storeu_pd(out.as_mut_ptr().add(i), _mm256_div_pd(one, _mm256_add_pd(one, e)));
        i += 4;
    }
    while i < n {
        *out.get_unchecked_mut(i) = 1.0 / (1.0 + (-*x.get_unchecked(i)).exp());
        i += 1;
    }
}
fn sigmoid_f64_scalar(x: &[f64], out: &mut [f64]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = 1.0 / (1.0 + (-v).exp());
    }
}
pub(crate) fn sigmoid_f64(x: &[f64], out: &mut [f64]) {
    dispatch!(sigmoid_f64_scalar, sigmoid_f64_avx2, (x, out))
}

// ---------------------------------------------------------------- fused softmax exp_sub_sum

/// Fused pass: `out[i] = exp(x[i] - m)` and returns `sum(out)`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_sub_sum_f32_avx2(x: &[f32], out: &mut [f32], m: f32) -> f32 {
    let n = x.len().min(out.len());
    let mv = _mm256_set1_ps(m);
    let mut acc = _mm256_setzero_ps();
    let mut i = 0;
    while i + 8 <= n {
        let e = exp_ps(_mm256_sub_ps(_mm256_loadu_ps(x.as_ptr().add(i)), mv));
        _mm256_storeu_ps(out.as_mut_ptr().add(i), e);
        acc = _mm256_add_ps(acc, e);
        i += 8;
    }
    let mut s = hsum_ps(acc);
    while i < n {
        let e = (*x.get_unchecked(i) - m).exp();
        *out.get_unchecked_mut(i) = e;
        s += e;
        i += 1;
    }
    s
}
fn exp_sub_sum_f32_scalar(x: &[f32], out: &mut [f32], m: f32) -> f32 {
    let mut s = 0.0f32;
    for (o, &v) in out.iter_mut().zip(x) {
        let e = (v - m).exp();
        *o = e;
        s += e;
    }
    s
}
pub(crate) fn exp_sub_sum_f32(x: &[f32], out: &mut [f32], m: f32) -> f32 {
    dispatch!(exp_sub_sum_f32_scalar, exp_sub_sum_f32_avx2, (x, out, m))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_sub_sum_f64_avx2(x: &[f64], out: &mut [f64], m: f64) -> f64 {
    let n = x.len().min(out.len());
    let mv = _mm256_set1_pd(m);
    let mut acc = _mm256_setzero_pd();
    let mut i = 0;
    while i + 4 <= n {
        let e = exp_pd(_mm256_sub_pd(_mm256_loadu_pd(x.as_ptr().add(i)), mv));
        _mm256_storeu_pd(out.as_mut_ptr().add(i), e);
        acc = _mm256_add_pd(acc, e);
        i += 4;
    }
    let mut s = hsum_pd(acc);
    while i < n {
        let e = (*x.get_unchecked(i) - m).exp();
        *out.get_unchecked_mut(i) = e;
        s += e;
        i += 1;
    }
    s
}
fn exp_sub_sum_f64_scalar(x: &[f64], out: &mut [f64], m: f64) -> f64 {
    let mut s = 0.0f64;
    for (o, &v) in out.iter_mut().zip(x) {
        let e = (v - m).exp();
        *o = e;
        s += e;
    }
    s
}
pub(crate) fn exp_sub_sum_f64(x: &[f64], out: &mut [f64], m: f64) -> f64 {
    dispatch!(exp_sub_sum_f64_scalar, exp_sub_sum_f64_avx2, (x, out, m))
}

// ---------------------------------------------------------------- log (f32, f64)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn log_ps(x0: __m256) -> __m256 {
    let min_norm = _mm256_set1_ps(f32::MIN_POSITIVE);
    let is_sub = _mm256_and_ps(
        _mm256_cmp_ps(x0, min_norm, _CMP_LT_OQ),
        _mm256_cmp_ps(x0, _mm256_setzero_ps(), _CMP_GT_OQ),
    );
    let x = _mm256_blendv_ps(x0, _mm256_mul_ps(x0, _mm256_set1_ps(16_777_216.0)), is_sub);
    let sub_adj = _mm256_blendv_ps(_mm256_setzero_ps(), _mm256_set1_ps(-24.0), is_sub);

    let xi = _mm256_castps_si256(x);
    let exp_i = _mm256_sub_epi32(_mm256_srli_epi32(xi, 23), _mm256_set1_epi32(127));
    let mut e = _mm256_add_ps(_mm256_cvtepi32_ps(exp_i), sub_adj);
    let mant_mask = _mm256_set1_epi32(0x007f_ffff);
    let one_bits = _mm256_set1_epi32(0x3f80_0000);
    let mut m = _mm256_castsi256_ps(_mm256_or_si256(_mm256_and_si256(xi, mant_mask), one_bits));

    let gt_sqrt2 = _mm256_cmp_ps(m, _mm256_set1_ps(std::f32::consts::SQRT_2), _CMP_GT_OQ);
    m = _mm256_blendv_ps(m, _mm256_mul_ps(m, _mm256_set1_ps(0.5)), gt_sqrt2);
    e = _mm256_add_ps(e, _mm256_and_ps(gt_sqrt2, _mm256_set1_ps(1.0)));

    let one = _mm256_set1_ps(1.0);
    let s = _mm256_div_ps(_mm256_sub_ps(m, one), _mm256_add_ps(m, one));
    let s2 = _mm256_mul_ps(s, s);
    let mut p = _mm256_set1_ps(2.0 / 9.0);
    p = _mm256_fmadd_ps(p, s2, _mm256_set1_ps(2.0 / 7.0));
    p = _mm256_fmadd_ps(p, s2, _mm256_set1_ps(2.0 / 5.0));
    p = _mm256_fmadd_ps(p, s2, _mm256_set1_ps(2.0 / 3.0));
    p = _mm256_fmadd_ps(p, s2, _mm256_set1_ps(2.0));
    let y = _mm256_fmadd_ps(e, _mm256_set1_ps(std::f32::consts::LN_2), _mm256_mul_ps(s, p));

    let is_zero = _mm256_cmp_ps(x0, _mm256_setzero_ps(), _CMP_EQ_OQ);
    let is_inf = _mm256_cmp_ps(x0, _mm256_set1_ps(f32::INFINITY), _CMP_EQ_OQ);
    let is_bad = _mm256_or_ps(
        _mm256_cmp_ps(x0, _mm256_setzero_ps(), _CMP_LT_OQ),
        _mm256_cmp_ps(x0, x0, _CMP_UNORD_Q),
    );
    let y = _mm256_blendv_ps(y, _mm256_set1_ps(f32::NEG_INFINITY), is_zero);
    let y = _mm256_blendv_ps(y, _mm256_set1_ps(f32::INFINITY), is_inf);
    _mm256_blendv_ps(y, _mm256_set1_ps(f32::NAN), is_bad)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn log_pd(x0: __m256d) -> __m256d {
    let min_norm = _mm256_set1_pd(f64::MIN_POSITIVE);
    let is_sub = _mm256_and_pd(
        _mm256_cmp_pd(x0, min_norm, _CMP_LT_OQ),
        _mm256_cmp_pd(x0, _mm256_setzero_pd(), _CMP_GT_OQ),
    );
    let x = _mm256_blendv_pd(x0, _mm256_mul_pd(x0, _mm256_set1_pd(18_014_398_509_481_984.0)), is_sub); // 2^54
    let sub_adj = _mm256_blendv_pd(_mm256_setzero_pd(), _mm256_set1_pd(-54.0), is_sub);

    let xi = _mm256_castpd_si256(x);
    let exp_raw = _mm256_srli_epi64(xi, 52);
    // Extract 4 unbiased exponents into f64 using 2^52 magic bias (exp_raw is in [0, 2047]).
    let exp_f = _mm256_sub_pd(
        _mm256_castsi256_pd(_mm256_or_si256(exp_raw, _mm256_set1_epi64x(0x4330_0000_0000_0000u64 as i64))),
        _mm256_set1_pd(f64::from_bits(0x4330_0000_0000_0000) + 1023.0),
    );
    let mut e = _mm256_add_pd(exp_f, sub_adj);
    let mant_mask = _mm256_set1_epi64x(0x000f_ffff_ffff_ffffu64 as i64);
    let one_bits = _mm256_set1_epi64x(0x3ff0_0000_0000_0000u64 as i64);
    let mut m = _mm256_castsi256_pd(_mm256_or_si256(_mm256_and_si256(xi, mant_mask), one_bits));

    let gt_sqrt2 = _mm256_cmp_pd(m, _mm256_set1_pd(std::f64::consts::SQRT_2), _CMP_GT_OQ);
    m = _mm256_blendv_pd(m, _mm256_mul_pd(m, _mm256_set1_pd(0.5)), gt_sqrt2);
    e = _mm256_add_pd(e, _mm256_and_pd(gt_sqrt2, _mm256_set1_pd(1.0)));

    let one = _mm256_set1_pd(1.0);
    let s = _mm256_div_pd(_mm256_sub_pd(m, one), _mm256_add_pd(m, one));
    let s2 = _mm256_mul_pd(s, s);
    let mut p = _mm256_set1_pd(2.0 / 17.0);
    p = _mm256_fmadd_pd(p, s2, _mm256_set1_pd(2.0 / 15.0));
    p = _mm256_fmadd_pd(p, s2, _mm256_set1_pd(2.0 / 13.0));
    p = _mm256_fmadd_pd(p, s2, _mm256_set1_pd(2.0 / 11.0));
    p = _mm256_fmadd_pd(p, s2, _mm256_set1_pd(2.0 / 9.0));
    p = _mm256_fmadd_pd(p, s2, _mm256_set1_pd(2.0 / 7.0));
    p = _mm256_fmadd_pd(p, s2, _mm256_set1_pd(2.0 / 5.0));
    p = _mm256_fmadd_pd(p, s2, _mm256_set1_pd(2.0 / 3.0));
    p = _mm256_fmadd_pd(p, s2, _mm256_set1_pd(2.0));
    let poly = _mm256_mul_pd(s, p);
    let y = _mm256_fmadd_pd(
        e,
        _mm256_set1_pd(6.931_471_803_691_238_164_90e-01),
        _mm256_fmadd_pd(e, _mm256_set1_pd(1.908_214_929_270_587_700_02e-10), poly),
    );

    let is_zero = _mm256_cmp_pd(x0, _mm256_setzero_pd(), _CMP_EQ_OQ);
    let is_inf = _mm256_cmp_pd(x0, _mm256_set1_pd(f64::INFINITY), _CMP_EQ_OQ);
    let is_bad = _mm256_or_pd(
        _mm256_cmp_pd(x0, _mm256_setzero_pd(), _CMP_LT_OQ),
        _mm256_cmp_pd(x0, x0, _CMP_UNORD_Q),
    );
    let y = _mm256_blendv_pd(y, _mm256_set1_pd(f64::NEG_INFINITY), is_zero);
    let y = _mm256_blendv_pd(y, _mm256_set1_pd(f64::INFINITY), is_inf);
    _mm256_blendv_pd(y, _mm256_set1_pd(f64::NAN), is_bad)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn log_f32_avx2(x: &[f32], out: &mut [f32]) {
    let n = x.len().min(out.len());
    let mut i = 0;
    while i + 8 <= n {
        _mm256_storeu_ps(out.as_mut_ptr().add(i), log_ps(_mm256_loadu_ps(x.as_ptr().add(i))));
        i += 8;
    }
    while i < n {
        *out.get_unchecked_mut(i) = (*x.get_unchecked(i)).ln();
        i += 1;
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn log_f64_avx2(x: &[f64], out: &mut [f64]) {
    let n = x.len().min(out.len());
    let mut i = 0;
    while i + 4 <= n {
        _mm256_storeu_pd(out.as_mut_ptr().add(i), log_pd(_mm256_loadu_pd(x.as_ptr().add(i))));
        i += 4;
    }
    while i < n {
        *out.get_unchecked_mut(i) = (*x.get_unchecked(i)).ln();
        i += 1;
    }
}
fn log_f32_scalar(x: &[f32], out: &mut [f32]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = v.ln();
    }
}
fn log_f64_scalar(x: &[f64], out: &mut [f64]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = v.ln();
    }
}
pub(crate) fn log_f32(x: &[f32], out: &mut [f32]) {
    dispatch!(log_f32_scalar, log_f32_avx2, (x, out))
}
pub(crate) fn log_f64(x: &[f64], out: &mut [f64]) {
    dispatch!(log_f64_scalar, log_f64_avx2, (x, out))
}

// ---------------------------------------------------------------- tanh (f32, f64)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn tanh_ps(x0: __m256) -> __m256 {
    let sign_mask = _mm256_set1_ps(-0.0);
    let sign = _mm256_and_ps(x0, sign_mask);
    let ax = _mm256_andnot_ps(sign_mask, x0);
    let one = _mm256_set1_ps(1.0);
    // Large branch: (1 - exp(-2|x|)) / (1 + exp(-2|x|))
    let e = exp_ps(_mm256_mul_ps(ax, _mm256_set1_ps(-2.0)));
    let large = _mm256_div_ps(_mm256_sub_ps(one, e), _mm256_add_ps(one, e));
    // Small branch (|x| < 0.25): ax * (1 - x^2/3 + 2x^4/15 - 17x^6/315 + 62x^8/2835)
    let x2 = _mm256_mul_ps(ax, ax);
    let mut small = _mm256_set1_ps(62.0 / 2835.0);
    small = _mm256_fmadd_ps(small, x2, _mm256_set1_ps(-17.0 / 315.0));
    small = _mm256_fmadd_ps(small, x2, _mm256_set1_ps(2.0 / 15.0));
    small = _mm256_fmadd_ps(small, x2, _mm256_set1_ps(-1.0 / 3.0));
    small = _mm256_fmadd_ps(small, x2, one);
    small = _mm256_mul_ps(small, ax);
    let is_small = _mm256_cmp_ps(ax, _mm256_set1_ps(0.25), _CMP_LT_OQ);
    let mag = _mm256_blendv_ps(large, small, is_small);
    let y = _mm256_or_ps(mag, sign);
    let nan = _mm256_cmp_ps(x0, x0, _CMP_UNORD_Q);
    _mm256_blendv_ps(y, x0, nan)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn tanh_pd(x0: __m256d) -> __m256d {
    let sign_mask = _mm256_set1_pd(-0.0);
    let sign = _mm256_and_pd(x0, sign_mask);
    let ax = _mm256_andnot_pd(sign_mask, x0);
    let one = _mm256_set1_pd(1.0);
    let e = exp_pd(_mm256_mul_pd(ax, _mm256_set1_pd(-2.0)));
    let large = _mm256_div_pd(_mm256_sub_pd(one, e), _mm256_add_pd(one, e));
    let x2 = _mm256_mul_pd(ax, ax);
    let mut small = _mm256_set1_pd(21_844.0 / 6_081_075.0); // x^12
    small = _mm256_fmadd_pd(small, x2, _mm256_set1_pd(-1382.0 / 155_925.0));
    small = _mm256_fmadd_pd(small, x2, _mm256_set1_pd(62.0 / 2835.0));
    small = _mm256_fmadd_pd(small, x2, _mm256_set1_pd(-17.0 / 315.0));
    small = _mm256_fmadd_pd(small, x2, _mm256_set1_pd(2.0 / 15.0));
    small = _mm256_fmadd_pd(small, x2, _mm256_set1_pd(-1.0 / 3.0));
    small = _mm256_fmadd_pd(small, x2, one);
    small = _mm256_mul_pd(small, ax);
    let is_small = _mm256_cmp_pd(ax, _mm256_set1_pd(0.125), _CMP_LT_OQ);
    let mag = _mm256_blendv_pd(large, small, is_small);
    let y = _mm256_or_pd(mag, sign);
    let nan = _mm256_cmp_pd(x0, x0, _CMP_UNORD_Q);
    _mm256_blendv_pd(y, x0, nan)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn tanh_f32_avx2(x: &[f32], out: &mut [f32]) {
    let n = x.len().min(out.len());
    let mut i = 0;
    while i + 8 <= n {
        _mm256_storeu_ps(out.as_mut_ptr().add(i), tanh_ps(_mm256_loadu_ps(x.as_ptr().add(i))));
        i += 8;
    }
    while i < n {
        *out.get_unchecked_mut(i) = (*x.get_unchecked(i)).tanh();
        i += 1;
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn tanh_f64_avx2(x: &[f64], out: &mut [f64]) {
    let n = x.len().min(out.len());
    let mut i = 0;
    while i + 4 <= n {
        _mm256_storeu_pd(out.as_mut_ptr().add(i), tanh_pd(_mm256_loadu_pd(x.as_ptr().add(i))));
        i += 4;
    }
    while i < n {
        *out.get_unchecked_mut(i) = (*x.get_unchecked(i)).tanh();
        i += 1;
    }
}
fn tanh_f32_scalar(x: &[f32], out: &mut [f32]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = v.tanh();
    }
}
fn tanh_f64_scalar(x: &[f64], out: &mut [f64]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = v.tanh();
    }
}
pub(crate) fn tanh_f32(x: &[f32], out: &mut [f32]) {
    dispatch!(tanh_f32_scalar, tanh_f32_avx2, (x, out))
}
pub(crate) fn tanh_f64(x: &[f64], out: &mut [f64]) {
    dispatch!(tanh_f64_scalar, tanh_f64_avx2, (x, out))
}

// ---------------------------------------------------------------- gelu (f32)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gelu_f32_avx2(x: &[f32], out: &mut [f32]) {
    let n = x.len().min(out.len());
    let inv_sqrt2 = _mm256_set1_ps(std::f32::consts::FRAC_1_SQRT_2);
    let sign_mask = _mm256_set1_ps(-0.0);
    let one = _mm256_set1_ps(1.0);
    let half = _mm256_set1_ps(0.5);
    let p_c = _mm256_set1_ps(0.3275911);
    let a1 = _mm256_set1_ps(0.254829592);
    let a2 = _mm256_set1_ps(-0.284496736);
    let a3 = _mm256_set1_ps(1.421413741);
    let a4 = _mm256_set1_ps(-1.453152027);
    let a5 = _mm256_set1_ps(1.061405429);
    let mut i = 0;
    while i + 8 <= n {
        let xv = _mm256_loadu_ps(x.as_ptr().add(i));
        let u = _mm256_mul_ps(xv, inv_sqrt2);
        let sgn = _mm256_and_ps(u, sign_mask);
        let au = _mm256_andnot_ps(sign_mask, u);
        let t = _mm256_div_ps(one, _mm256_fmadd_ps(p_c, au, one));
        let poly = _mm256_fmadd_ps(a5, t, a4);
        let poly = _mm256_fmadd_ps(poly, t, a3);
        let poly = _mm256_fmadd_ps(poly, t, a2);
        let poly = _mm256_fmadd_ps(poly, t, a1);
        let poly = _mm256_mul_ps(poly, t);
        let em = exp_ps(_mm256_xor_ps(_mm256_mul_ps(au, au), sign_mask));
        let erf_abs = _mm256_fnmadd_ps(poly, em, one);
        let erf_u = _mm256_or_ps(erf_abs, sgn);
        let y = _mm256_mul_ps(_mm256_mul_ps(half, xv), _mm256_add_ps(one, erf_u));
        let nan = _mm256_cmp_ps(xv, xv, _CMP_UNORD_Q);
        _mm256_storeu_ps(out.as_mut_ptr().add(i), _mm256_blendv_ps(y, xv, nan));
        i += 8;
    }
    while i < n {
        let v = *x.get_unchecked(i) as f64;
        *out.get_unchecked_mut(i) = (0.5 * v * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2))) as f32;
        i += 1;
    }
}
fn gelu_f32_scalar(x: &[f32], out: &mut [f32]) {
    for (o, &v) in out.iter_mut().zip(x) {
        let v = v as f64;
        *o = (0.5 * v * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2))) as f32;
    }
}
pub(crate) fn gelu_f32(x: &[f32], out: &mut [f32]) {
    dispatch!(gelu_f32_scalar, gelu_f32_avx2, (x, out))
}

// ---------------------------------------------------------------- compare & where (AVX2)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cmp_f32_avx2<const IMM: i32>(a: &[f32], b: &[f32], o: &mut [bool]) {
    let n = o.len().min(a.len()).min(b.len());
    let mut i = 0;
    while i + 8 <= n {
        let va = _mm256_loadu_ps(a.as_ptr().add(i));
        let vb = _mm256_loadu_ps(b.as_ptr().add(i));
        let m = _mm256_movemask_ps(_mm256_cmp_ps(va, vb, IMM)) as u32;
        let dp = o.as_mut_ptr().add(i);
        for k in 0..8 {
            *dp.add(k) = ((m >> k) & 1) != 0;
        }
        i += 8;
    }
    while i < n {
        let (x, y) = (*a.get_unchecked(i), *b.get_unchecked(i));
        *o.get_unchecked_mut(i) = match IMM {
            _CMP_EQ_OQ => x == y,
            _CMP_NEQ_UQ => x != y,
            _CMP_LT_OQ => x < y,
            _CMP_LE_OQ => x <= y,
            _CMP_GT_OQ => x > y,
            _CMP_GE_OQ => x >= y,
            _ => unreachable!(),
        };
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cmp_f64_avx2<const IMM: i32>(a: &[f64], b: &[f64], o: &mut [bool]) {
    let n = o.len().min(a.len()).min(b.len());
    let mut i = 0;
    while i + 4 <= n {
        let va = _mm256_loadu_pd(a.as_ptr().add(i));
        let vb = _mm256_loadu_pd(b.as_ptr().add(i));
        let m = _mm256_movemask_pd(_mm256_cmp_pd(va, vb, IMM)) as u32;
        let dp = o.as_mut_ptr().add(i);
        *dp = (m & 1) != 0;
        *dp.add(1) = ((m >> 1) & 1) != 0;
        *dp.add(2) = ((m >> 2) & 1) != 0;
        *dp.add(3) = ((m >> 3) & 1) != 0;
        i += 4;
    }
    while i < n {
        let (x, y) = (*a.get_unchecked(i), *b.get_unchecked(i));
        *o.get_unchecked_mut(i) = match IMM {
            _CMP_EQ_OQ => x == y,
            _CMP_NEQ_UQ => x != y,
            _CMP_LT_OQ => x < y,
            _CMP_LE_OQ => x <= y,
            _CMP_GT_OQ => x > y,
            _CMP_GE_OQ => x >= y,
            _ => unreachable!(),
        };
        i += 1;
    }
}

pub(crate) fn cmp_f32_contig(a: &[f32], b: &[f32], o: &mut [bool], op: crate::kernels::CmpOp) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        unsafe {
            match op {
                crate::kernels::CmpOp::Eq => cmp_f32_avx2::<_CMP_EQ_OQ>(a, b, o),
                crate::kernels::CmpOp::Ne => cmp_f32_avx2::<_CMP_NEQ_UQ>(a, b, o),
                crate::kernels::CmpOp::Lt => cmp_f32_avx2::<_CMP_LT_OQ>(a, b, o),
                crate::kernels::CmpOp::Le => cmp_f32_avx2::<_CMP_LE_OQ>(a, b, o),
                crate::kernels::CmpOp::Gt => cmp_f32_avx2::<_CMP_GT_OQ>(a, b, o),
                crate::kernels::CmpOp::Ge => cmp_f32_avx2::<_CMP_GE_OQ>(a, b, o),
            }
        }
        return;
    }
    let n = o.len().min(a.len()).min(b.len());
    for i in 0..n {
        o[i] = match op {
            crate::kernels::CmpOp::Eq => a[i] == b[i],
            crate::kernels::CmpOp::Ne => a[i] != b[i],
            crate::kernels::CmpOp::Lt => a[i] < b[i],
            crate::kernels::CmpOp::Le => a[i] <= b[i],
            crate::kernels::CmpOp::Gt => a[i] > b[i],
            crate::kernels::CmpOp::Ge => a[i] >= b[i],
        };
    }
}

pub(crate) fn cmp_f64_contig(a: &[f64], b: &[f64], o: &mut [bool], op: crate::kernels::CmpOp) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        unsafe {
            match op {
                crate::kernels::CmpOp::Eq => cmp_f64_avx2::<_CMP_EQ_OQ>(a, b, o),
                crate::kernels::CmpOp::Ne => cmp_f64_avx2::<_CMP_NEQ_UQ>(a, b, o),
                crate::kernels::CmpOp::Lt => cmp_f64_avx2::<_CMP_LT_OQ>(a, b, o),
                crate::kernels::CmpOp::Le => cmp_f64_avx2::<_CMP_LE_OQ>(a, b, o),
                crate::kernels::CmpOp::Gt => cmp_f64_avx2::<_CMP_GT_OQ>(a, b, o),
                crate::kernels::CmpOp::Ge => cmp_f64_avx2::<_CMP_GE_OQ>(a, b, o),
            }
        }
        return;
    }
    let n = o.len().min(a.len()).min(b.len());
    for i in 0..n {
        o[i] = match op {
            crate::kernels::CmpOp::Eq => a[i] == b[i],
            crate::kernels::CmpOp::Ne => a[i] != b[i],
            crate::kernels::CmpOp::Lt => a[i] < b[i],
            crate::kernels::CmpOp::Le => a[i] <= b[i],
            crate::kernels::CmpOp::Gt => a[i] > b[i],
            crate::kernels::CmpOp::Ge => a[i] >= b[i],
        };
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn where_f32_avx2(cond: &[bool], a: &[f32], b: &[f32], o: &mut [f32]) {
    let n = o.len().min(cond.len()).min(a.len()).min(b.len());
    let mut i = 0;
    while i + 8 <= n {
        let cb = _mm_loadl_epi64(cond.as_ptr().add(i) as *const __m128i);
        let mask = _mm256_castsi256_ps(_mm256_slli_epi32(_mm256_cvtepu8_epi32(cb), 31));
        let va = _mm256_loadu_ps(a.as_ptr().add(i));
        let vb = _mm256_loadu_ps(b.as_ptr().add(i));
        _mm256_storeu_ps(o.as_mut_ptr().add(i), _mm256_blendv_ps(vb, va, mask));
        i += 8;
    }
    while i < n {
        *o.get_unchecked_mut(i) = if *cond.get_unchecked(i) { *a.get_unchecked(i) } else { *b.get_unchecked(i) };
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn where_f64_avx2(cond: &[bool], a: &[f64], b: &[f64], o: &mut [f64]) {
    let n = o.len().min(cond.len()).min(a.len()).min(b.len());
    let mut i = 0;
    while i + 4 <= n {
        let cb = _mm_cvtsi32_si128((cond.as_ptr().add(i) as *const u32).read_unaligned() as i32);
        let mask = _mm256_castsi256_pd(_mm256_slli_epi64(_mm256_cvtepu8_epi64(cb), 63));
        let va = _mm256_loadu_pd(a.as_ptr().add(i));
        let vb = _mm256_loadu_pd(b.as_ptr().add(i));
        _mm256_storeu_pd(o.as_mut_ptr().add(i), _mm256_blendv_pd(vb, va, mask));
        i += 4;
    }
    while i < n {
        *o.get_unchecked_mut(i) = if *cond.get_unchecked(i) { *a.get_unchecked(i) } else { *b.get_unchecked(i) };
        i += 1;
    }
}

fn where_f32_scalar(cond: &[bool], a: &[f32], b: &[f32], o: &mut [f32]) {
    for i in 0..o.len().min(cond.len()).min(a.len()).min(b.len()) {
        o[i] = if cond[i] { a[i] } else { b[i] };
    }
}
fn where_f64_scalar(cond: &[bool], a: &[f64], b: &[f64], o: &mut [f64]) {
    for i in 0..o.len().min(cond.len()).min(a.len()).min(b.len()) {
        o[i] = if cond[i] { a[i] } else { b[i] };
    }
}
pub(crate) fn where_f32_contig(cond: &[bool], a: &[f32], b: &[f32], o: &mut [f32]) {
    dispatch!(where_f32_scalar, where_f32_avx2, (cond, a, b, o))
}
pub(crate) fn where_f64_contig(cond: &[bool], a: &[f64], b: &[f64], o: &mut [f64]) {
    dispatch!(where_f64_scalar, where_f64_avx2, (cond, a, b, o))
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
