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
unsafe fn sum_leaves_f64_avx2(x: &[f64], block: usize, out: &mut [f64]) {
    for (i, dst) in out.iter_mut().enumerate() {
        let s = i * block;
        *dst = sum_f64_avx2(&x[s..(s + block).min(x.len())]);
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sum_leaves_f32_avx2(x: &[f32], block: usize, out: &mut [f32]) {
    for (i, dst) in out.iter_mut().enumerate() {
        let s = i * block;
        *dst = sum_f32_avx2(&x[s..(s + block).min(x.len())]);
    }
}
/// Compute `RED_BLOCK` leaves in one hoisted AVX2 entry (bit-identical to per-block `sum_f64`).
pub(crate) fn sum_leaves_f64(x: &[f64], block: usize, out: &mut [f64]) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        unsafe { sum_leaves_f64_avx2(x, block, out) };
        return;
    }
    for (i, dst) in out.iter_mut().enumerate() {
        let s = i * block;
        *dst = sum_f64_scalar(&x[s..(s + block).min(x.len())]);
    }
}
/// Compute `RED_BLOCK` leaves in one hoisted AVX2 entry (bit-identical to per-block `sum_f32`).
pub(crate) fn sum_leaves_f32(x: &[f32], block: usize, out: &mut [f32]) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        unsafe { sum_leaves_f32_avx2(x, block, out) };
        return;
    }
    for (i, dst) in out.iter_mut().enumerate() {
        let s = i * block;
        *dst = sum_f32_scalar(&x[s..(s + block).min(x.len())]);
    }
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
    // Every `a_k = |v_k|` is non-negative (>= +0.0, +inf, or +NaN), so summing them can never
    // form `inf - inf` and turns NaN iff at least one input lane is NaN.
    let mut nan_acc = _mm256_setzero_pd();
    let mut i = 0;
    while i + 16 <= n {
        let a0 = _mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i)));
        let a1 = _mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i + 4)));
        let a2 = _mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i + 8)));
        let a3 = _mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i + 12)));
        m0 = _mm256_max_pd(m0, a0);
        m1 = _mm256_max_pd(m1, a1);
        m2 = _mm256_max_pd(m2, a2);
        m3 = _mm256_max_pd(m3, a3);
        nan_acc = _mm256_add_pd(nan_acc, _mm256_add_pd(_mm256_add_pd(a0, a1), _mm256_add_pd(a2, a3)));
        i += 16;
    }
    while i + 4 <= n {
        let a0 = _mm256_andnot_pd(sign, _mm256_loadu_pd(p.add(i)));
        m0 = _mm256_max_pd(m0, a0);
        nan_acc = _mm256_add_pd(nan_acc, a0);
        i += 4;
    }
    if _mm256_movemask_pd(_mm256_cmp_pd(nan_acc, nan_acc, _CMP_UNORD_Q)) != 0 {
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
    // Non-negative IEEE-754 f32 bit patterns are strictly order-preserving as u32:
    // +0.0 (0) < subnormals < normals < +inf (0x7f800000) < NaNs (0x7f800001..0x7fffffff).
    // Thus `_mm256_max_epu32` computes exact max(|x|) AND propagates +inf/NaN in 1 instruction!
    let n = x.len();
    let p = x.as_ptr();
    let abs_mask = _mm256_set1_epi32(0x7fff_ffff_u32 as i32);
    let (mut m0, mut m1, mut m2, mut m3) = (
        _mm256_setzero_si256(),
        _mm256_setzero_si256(),
        _mm256_setzero_si256(),
        _mm256_setzero_si256(),
    );
    let mut i = 0;
    while i + 32 <= n {
        let a0 = _mm256_and_si256(_mm256_loadu_si256(p.add(i) as *const __m256i), abs_mask);
        let a1 = _mm256_and_si256(_mm256_loadu_si256(p.add(i + 8) as *const __m256i), abs_mask);
        let a2 = _mm256_and_si256(_mm256_loadu_si256(p.add(i + 16) as *const __m256i), abs_mask);
        let a3 = _mm256_and_si256(_mm256_loadu_si256(p.add(i + 24) as *const __m256i), abs_mask);
        m0 = _mm256_max_epu32(m0, a0);
        m1 = _mm256_max_epu32(m1, a1);
        m2 = _mm256_max_epu32(m2, a2);
        m3 = _mm256_max_epu32(m3, a3);
        i += 32;
    }
    while i + 8 <= n {
        let a0 = _mm256_and_si256(_mm256_loadu_si256(p.add(i) as *const __m256i), abs_mask);
        m0 = _mm256_max_epu32(m0, a0);
        i += 8;
    }
    let m = _mm256_max_epu32(_mm256_max_epu32(m0, m1), _mm256_max_epu32(m2, m3));
    let mut lanes = [0u32; 8];
    _mm256_storeu_si256(lanes.as_mut_ptr() as *mut __m256i, m);
    let mut max_bits = 0u32;
    for b in lanes {
        if b > max_bits {
            max_bits = b;
        }
    }
    let mut r = f32::from_bits(max_bits);
    if r.is_nan() {
        return f32::NAN;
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

/// Bit-exact AVX2 `i64 -> f64` conversion: fast 4x-unrolled bit-blend when lanes
/// lie in `[-2^51, 2^51)`, automatic exact scalar fallback for extreme 64-bit ints.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cast_i64_to_f64_avx2(a: &[i64], o: &mut [f64]) {
    let n = a.len().min(o.len());
    cast_i64_to_f64_avx2_ptr(a.as_ptr(), o.as_mut_ptr(), n);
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

/// Fast Estrin degree-7 `exp(x)` for `|x| < 87.0` (single-shift exponent scaling, < 1 ULP).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn exp_ps_inrange(x: __m256) -> __m256 {
    let fx = _mm256_round_ps(
        _mm256_mul_ps(x, _mm256_set1_ps(std::f32::consts::LOG2_E)),
        _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC,
    );
    let r = _mm256_fnmadd_ps(fx, _mm256_set1_ps(0.693_359_375), x);
    let r = _mm256_fnmadd_ps(fx, _mm256_set1_ps(-2.121_944_4e-4), r);
    let r2 = _mm256_mul_ps(r, r);
    let q0 = _mm256_fmadd_ps(r, _mm256_set1_ps(1.666_666_7e-1), _mm256_set1_ps(0.5));
    let q1 = _mm256_fmadd_ps(r, _mm256_set1_ps(8.333_334e-3), _mm256_set1_ps(4.166_666_8e-2));
    let q2 = _mm256_fmadd_ps(r, _mm256_set1_ps(1.984_127e-4), _mm256_set1_ps(1.388_888_9e-3));
    let hi = _mm256_fmadd_ps(r2, q2, q1);
    let tail = _mm256_fmadd_ps(r2, _mm256_fmadd_ps(r2, hi, q0), r);
    let p = _mm256_add_ps(tail, _mm256_set1_ps(1.0));
    let n = _mm256_cvtps_epi32(fx);
    let scale = _mm256_castsi256_ps(_mm256_slli_epi32(_mm256_add_epi32(n, _mm256_set1_epi32(127)), 23));
    _mm256_mul_ps(p, scale)
}

/// Branchless Estrin `exp(z)` specialized for `z <= 0` (softmax, attention, gelu).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn exp_neg_ps(z: __m256) -> __m256 {
    let zc = _mm256_max_ps(z, _mm256_set1_ps(-87.0));
    let y = exp_ps_inrange(zc);
    let under = _mm256_cmp_ps(z, _mm256_set1_ps(-87.336_55), _CMP_LT_OQ);
    _mm256_andnot_ps(under, y)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn exp_ps(x0: __m256) -> __m256 {
    let sign = _mm256_set1_ps(-0.0);
    let in_range = _mm256_cmp_ps(_mm256_andnot_ps(sign, x0), _mm256_set1_ps(87.0), _CMP_LT_OQ);
    if _mm256_movemask_ps(in_range) == 0xFF {
        return exp_ps_inrange(x0);
    }
    // Edge path: handles underflow, overflow, subnormals, +-inf, NaN.
    let x = _mm256_min_ps(_mm256_max_ps(x0, _mm256_set1_ps(-87.336_55)), _mm256_set1_ps(88.722_83));
    let fx = _mm256_round_ps(
        _mm256_mul_ps(x, _mm256_set1_ps(std::f32::consts::LOG2_E)),
        _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC,
    );
    let r = _mm256_fnmadd_ps(fx, _mm256_set1_ps(0.693_359_375), x);
    let r = _mm256_fnmadd_ps(fx, _mm256_set1_ps(-2.121_944_4e-4), r);
    let r2 = _mm256_mul_ps(r, r);
    let q0 = _mm256_fmadd_ps(r, _mm256_set1_ps(1.666_666_7e-1), _mm256_set1_ps(0.5));
    let q1 = _mm256_fmadd_ps(r, _mm256_set1_ps(8.333_334e-3), _mm256_set1_ps(4.166_666_8e-2));
    let q2 = _mm256_fmadd_ps(r, _mm256_set1_ps(1.984_127e-4), _mm256_set1_ps(1.388_888_9e-3));
    let hi = _mm256_fmadd_ps(r2, q2, q1);
    let tail = _mm256_fmadd_ps(r2, _mm256_fmadd_ps(r2, hi, q0), r);
    let y = _mm256_add_ps(tail, _mm256_set1_ps(1.0));
    let n = _mm256_cvtps_epi32(fx);
    let n1 = _mm256_srai_epi32(n, 1);
    let n2 = _mm256_sub_epi32(n, n1);
    let bias = _mm256_set1_epi32(127);
    let e1 = _mm256_castsi256_ps(_mm256_slli_epi32(_mm256_add_epi32(n1, bias), 23));
    let e2 = _mm256_castsi256_ps(_mm256_slli_epi32(_mm256_add_epi32(n2, bias), 23));
    let y = _mm256_mul_ps(_mm256_mul_ps(y, e1), e2);
    let under = _mm256_cmp_ps(x0, _mm256_set1_ps(-87.336_55), _CMP_LT_OQ);
    let y = _mm256_blendv_ps(y, _mm256_setzero_ps(), under);
    let over = _mm256_cmp_ps(x0, _mm256_set1_ps(88.722_83), _CMP_GT_OQ);
    let y = _mm256_blendv_ps(y, _mm256_set1_ps(f32::INFINITY), over);
    let nan = _mm256_cmp_ps(x0, x0, _CMP_UNORD_Q);
    _mm256_blendv_ps(y, x0, nan)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_f32_avx2_checked(x: *const f32, out: *mut f32, n: usize, check_finite: bool) -> bool {
    let sign = _mm256_set1_ps(-0.0);
    let limit = _mm256_set1_ps(87.0);
    let mut bad = false;
    let mut i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_ps(x.add(i));
        let v1 = _mm256_loadu_ps(x.add(i + 8));
        let ok0 = _mm256_cmp_ps(_mm256_andnot_ps(sign, v0), limit, _CMP_LT_OQ);
        let ok1 = _mm256_cmp_ps(_mm256_andnot_ps(sign, v1), limit, _CMP_LT_OQ);
        if _mm256_movemask_ps(_mm256_and_ps(ok0, ok1)) == 0xFF {
            // Fast path: all 16 lanes in (-87, 87) => guaranteed finite, single-shift scale.
            _mm256_storeu_ps(out.add(i), exp_ps_inrange(v0));
            _mm256_storeu_ps(out.add(i + 8), exp_ps_inrange(v1));
        } else {
            for k in 0..16 {
                let y = (*x.add(i + k)).exp();
                if check_finite && !y.is_finite() {
                    bad = true;
                }
                out.add(i + k).write(y);
            }
        }
        i += 16;
    }
    while i + 8 <= n {
        let v = _mm256_loadu_ps(x.add(i));
        let ok = _mm256_cmp_ps(_mm256_andnot_ps(sign, v), limit, _CMP_LT_OQ);
        if _mm256_movemask_ps(ok) == 0xFF {
            _mm256_storeu_ps(out.add(i), exp_ps_inrange(v));
        } else {
            for k in 0..8 {
                let y = (*x.add(i + k)).exp();
                if check_finite && !y.is_finite() {
                    bad = true;
                }
                out.add(i + k).write(y);
            }
        }
        i += 8;
    }
    while i < n {
        let y = (*x.add(i)).exp();
        if check_finite && !y.is_finite() {
            bad = true;
        }
        out.add(i).write(y);
        i += 1;
    }
    bad
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_f32_avx2_ptr(x: *const f32, out: *mut f32, n: usize) {
    let _ = exp_f32_avx2_checked(x, out, n, false);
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
unsafe fn sigmoid_f32_avx2_checked(x: *const f32, out: *mut f32, n: usize, check_finite: bool) -> bool {
    let one = _mm256_set1_ps(1.0);
    let sign = _mm256_set1_ps(-0.0);
    let mut nan_v = _mm256_setzero_ps();
    let mut bad_s = false;
    let mut i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_ps(x.add(i));
        let v1 = _mm256_loadu_ps(x.add(i + 8));
        if check_finite {
            nan_v = _mm256_or_ps(nan_v, _mm256_cmp_ps(v0, v0, _CMP_UNORD_Q));
            nan_v = _mm256_or_ps(nan_v, _mm256_cmp_ps(v1, v1, _CMP_UNORD_Q));
        }
        let e0 = exp_ps(_mm256_xor_ps(v0, sign));
        let e1 = exp_ps(_mm256_xor_ps(v1, sign));
        _mm256_storeu_ps(out.add(i), _mm256_div_ps(one, _mm256_add_ps(one, e0)));
        _mm256_storeu_ps(out.add(i + 8), _mm256_div_ps(one, _mm256_add_ps(one, e1)));
        i += 16;
    }
    while i + 8 <= n {
        let v = _mm256_loadu_ps(x.add(i));
        if check_finite {
            nan_v = _mm256_or_ps(nan_v, _mm256_cmp_ps(v, v, _CMP_UNORD_Q));
        }
        let e = exp_ps(_mm256_xor_ps(v, sign));
        _mm256_storeu_ps(out.add(i), _mm256_div_ps(one, _mm256_add_ps(one, e)));
        i += 8;
    }
    while i < n {
        let y = 1.0 / (1.0 + (-(*x.add(i))).exp());
        if check_finite && !y.is_finite() {
            bad_s = true;
        }
        out.add(i).write(y);
        i += 1;
    }
    check_finite && (bad_s || _mm256_movemask_ps(nan_v) != 0)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sigmoid_f32_avx2_ptr(x: *const f32, out: *mut f32, n: usize) {
    let _ = sigmoid_f32_avx2_checked(x, out, n, false);
}

#[cfg(target_arch = "x86_64")]
unsafe fn sigmoid_f32_avx2(x: &[f32], out: &mut [f32]) {
    sigmoid_f32_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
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
pub(crate) unsafe fn exp_f32_checked_ptr(x: *const f32, out: *mut f32, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return exp_f32_avx2_checked(x, out, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let y = (*x.add(i)).exp();
        if check_finite && !y.is_finite() {
            bad = true;
        }
        out.add(i).write(y);
    }
    bad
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
pub(crate) unsafe fn sigmoid_f32_checked_ptr(x: *const f32, out: *mut f32, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return sigmoid_f32_avx2_checked(x, out, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let y = 1.0 / (1.0 + (-(*x.add(i))).exp());
        if check_finite && !y.is_finite() {
            bad = true;
        }
        out.add(i).write(y);
    }
    bad
}

// ---------------------------------------------------------------- exp/sigmoid (f64)

/// Fast Estrin degree-12 `exp(x)` for `|x| < 707.5` (Cody-Waite reduction, single-shift scale, < 1 ULP).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
#[allow(clippy::excessive_precision)]
unsafe fn exp_pd_inrange(x: __m256d) -> __m256d {
    let fx = _mm256_round_pd(
        _mm256_mul_pd(x, _mm256_set1_pd(std::f64::consts::LOG2_E)),
        _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC,
    );
    let r = _mm256_fnmadd_pd(fx, _mm256_set1_pd(6.931_471_803_691_238_164_90e-01), x);
    let r = _mm256_fnmadd_pd(fx, _mm256_set1_pd(1.908_214_929_270_587_700_02e-10), r);
    let r2 = _mm256_mul_pd(r, r);
    let r4 = _mm256_mul_pd(r2, r2);
    let q0 = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 6.0), _mm256_set1_pd(0.5));
    let q1 = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 120.0), _mm256_set1_pd(1.0 / 24.0));
    let q2 = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 5_040.0), _mm256_set1_pd(1.0 / 720.0));
    let q3 = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 362_880.0), _mm256_set1_pd(1.0 / 40_320.0));
    let q4_hi = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 6_227_020_800.0), _mm256_set1_pd(1.0 / 479_001_600.0));
    let q4_lo = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 39_916_800.0), _mm256_set1_pd(1.0 / 3_628_800.0));
    let q4 = _mm256_fmadd_pd(r2, q4_hi, q4_lo);
    let p1 = _mm256_fmadd_pd(r2, q2, q1);
    let p2 = _mm256_fmadd_pd(r2, q4, q3);
    let tail = _mm256_fmadd_pd(r2, _mm256_fmadd_pd(r2, _mm256_fmadd_pd(r4, p2, p1), q0), r);
    let p = _mm256_add_pd(tail, _mm256_set1_pd(1.0));
    let n32 = _mm256_cvtpd_epi32(fx);
    let scale = _mm256_castsi256_pd(_mm256_slli_epi64(
        _mm256_add_epi64(_mm256_cvtepi32_epi64(n32), _mm256_set1_epi64x(1023)),
        52,
    ));
    _mm256_mul_pd(p, scale)
}

/// Branchless Estrin `exp(z)` specialized for `z <= 0` (softmax, attention).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn exp_neg_pd(z: __m256d) -> __m256d {
    let zc = _mm256_max_pd(z, _mm256_set1_pd(-707.5));
    let y = exp_pd_inrange(zc);
    let under = _mm256_cmp_pd(z, _mm256_set1_pd(-708.396_418_532_264_1), _CMP_LT_OQ);
    _mm256_andnot_pd(under, y)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
#[allow(clippy::excessive_precision)]
unsafe fn exp_pd(x0: __m256d) -> __m256d {
    let sign = _mm256_set1_pd(-0.0);
    let in_range = _mm256_cmp_pd(_mm256_andnot_pd(sign, x0), _mm256_set1_pd(707.5), _CMP_LT_OQ);
    if _mm256_movemask_pd(in_range) == 0xF {
        return exp_pd_inrange(x0);
    }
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
    let r2 = _mm256_mul_pd(r, r);
    let r4 = _mm256_mul_pd(r2, r2);
    let q0 = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 6.0), _mm256_set1_pd(0.5));
    let q1 = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 120.0), _mm256_set1_pd(1.0 / 24.0));
    let q2 = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 5_040.0), _mm256_set1_pd(1.0 / 720.0));
    let q3 = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 362_880.0), _mm256_set1_pd(1.0 / 40_320.0));
    let q4_hi = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 6_227_020_800.0), _mm256_set1_pd(1.0 / 479_001_600.0));
    let q4_lo = _mm256_fmadd_pd(r, _mm256_set1_pd(1.0 / 39_916_800.0), _mm256_set1_pd(1.0 / 3_628_800.0));
    let q4 = _mm256_fmadd_pd(r2, q4_hi, q4_lo);
    let p1 = _mm256_fmadd_pd(r2, q2, q1);
    let p2 = _mm256_fmadd_pd(r2, q4, q3);
    let tail = _mm256_fmadd_pd(r2, _mm256_fmadd_pd(r2, _mm256_fmadd_pd(r4, p2, p1), q0), r);
    let y = _mm256_add_pd(tail, _mm256_set1_pd(1.0));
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
unsafe fn exp_f64_avx2_checked(x: *const f64, out: *mut f64, n: usize, check_finite: bool) -> bool {
    let sign = _mm256_set1_pd(-0.0);
    let limit = _mm256_set1_pd(707.5);
    let mut bad = false;
    let mut i = 0;
    while i + 8 <= n {
        let v0 = _mm256_loadu_pd(x.add(i));
        let v1 = _mm256_loadu_pd(x.add(i + 4));
        let ok0 = _mm256_cmp_pd(_mm256_andnot_pd(sign, v0), limit, _CMP_LT_OQ);
        let ok1 = _mm256_cmp_pd(_mm256_andnot_pd(sign, v1), limit, _CMP_LT_OQ);
        if _mm256_movemask_pd(_mm256_and_pd(ok0, ok1)) == 0xF {
            // Fast path: all 8 lanes in (-707.5, 707.5) => guaranteed finite, single-shift scale.
            _mm256_storeu_pd(out.add(i), exp_pd_inrange(v0));
            _mm256_storeu_pd(out.add(i + 4), exp_pd_inrange(v1));
        } else {
            for k in 0..8 {
                let y = (*x.add(i + k)).exp();
                if check_finite && !y.is_finite() {
                    bad = true;
                }
                out.add(i + k).write(y);
            }
        }
        i += 8;
    }
    while i + 4 <= n {
        let v = _mm256_loadu_pd(x.add(i));
        let ok = _mm256_cmp_pd(_mm256_andnot_pd(sign, v), limit, _CMP_LT_OQ);
        if _mm256_movemask_pd(ok) == 0xF {
            _mm256_storeu_pd(out.add(i), exp_pd_inrange(v));
        } else {
            for k in 0..4 {
                let y = (*x.add(i + k)).exp();
                if check_finite && !y.is_finite() {
                    bad = true;
                }
                out.add(i + k).write(y);
            }
        }
        i += 4;
    }
    while i < n {
        let y = (*x.add(i)).exp();
        if check_finite && !y.is_finite() {
            bad = true;
        }
        out.add(i).write(y);
        i += 1;
    }
    bad
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_f64_avx2_ptr(x: *const f64, out: *mut f64, n: usize) {
    let _ = exp_f64_avx2_checked(x, out, n, false);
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
pub(crate) unsafe fn exp_f64_checked_ptr(x: *const f64, out: *mut f64, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return exp_f64_avx2_checked(x, out, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let y = (*x.add(i)).exp();
        if check_finite && !y.is_finite() {
            bad = true;
        }
        out.add(i).write(y);
    }
    bad
}
pub(crate) fn exp_f64_inplace(v: &mut [f64]) {
    dispatch!(exp_f64_inplace_scalar, exp_f64_inplace_avx2, (v))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sigmoid_f64_avx2_checked(x: *const f64, out: *mut f64, n: usize, check_finite: bool) -> bool {
    let one = _mm256_set1_pd(1.0);
    let sign = _mm256_set1_pd(-0.0);
    let mut nan_v = _mm256_setzero_pd();
    let mut bad_s = false;
    let mut i = 0;
    while i + 8 <= n {
        let v0 = _mm256_loadu_pd(x.add(i));
        let v1 = _mm256_loadu_pd(x.add(i + 4));
        if check_finite {
            nan_v = _mm256_or_pd(nan_v, _mm256_cmp_pd(v0, v0, _CMP_UNORD_Q));
            nan_v = _mm256_or_pd(nan_v, _mm256_cmp_pd(v1, v1, _CMP_UNORD_Q));
        }
        let e0 = exp_pd(_mm256_xor_pd(v0, sign));
        let e1 = exp_pd(_mm256_xor_pd(v1, sign));
        _mm256_storeu_pd(out.add(i), _mm256_div_pd(one, _mm256_add_pd(one, e0)));
        _mm256_storeu_pd(out.add(i + 4), _mm256_div_pd(one, _mm256_add_pd(one, e1)));
        i += 8;
    }
    while i + 4 <= n {
        let v = _mm256_loadu_pd(x.add(i));
        if check_finite {
            nan_v = _mm256_or_pd(nan_v, _mm256_cmp_pd(v, v, _CMP_UNORD_Q));
        }
        let e = exp_pd(_mm256_xor_pd(v, sign));
        _mm256_storeu_pd(out.add(i), _mm256_div_pd(one, _mm256_add_pd(one, e)));
        i += 4;
    }
    while i < n {
        let y = 1.0 / (1.0 + (-(*x.add(i))).exp());
        if check_finite && !y.is_finite() {
            bad_s = true;
        }
        out.add(i).write(y);
        i += 1;
    }
    check_finite && (bad_s || _mm256_movemask_pd(nan_v) != 0)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn sigmoid_f64_avx2_ptr(x: *const f64, out: *mut f64, n: usize) {
    let _ = sigmoid_f64_avx2_checked(x, out, n, false);
}
#[cfg(target_arch = "x86_64")]
unsafe fn sigmoid_f64_avx2(x: &[f64], out: &mut [f64]) {
    sigmoid_f64_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
}
fn sigmoid_f64_scalar(x: &[f64], out: &mut [f64]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = 1.0 / (1.0 + (-v).exp());
    }
}
pub(crate) fn sigmoid_f64(x: &[f64], out: &mut [f64]) {
    dispatch!(sigmoid_f64_scalar, sigmoid_f64_avx2, (x, out))
}
pub(crate) unsafe fn sigmoid_f64_checked_ptr(x: *const f64, out: *mut f64, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return sigmoid_f64_avx2_checked(x, out, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let y = 1.0 / (1.0 + (-(*x.add(i))).exp());
        if check_finite && !y.is_finite() {
            bad = true;
        }
        out.add(i).write(y);
    }
    bad
}

// ---------------------------------------------------------------- fused softmax exp_sub_sum

/// Fused pass: `out[i] = exp(x[i] - m)` and returns `sum(out)`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_sub_sum_f32_avx2_ptr(x: *const f32, out: *mut f32, n: usize, m: f32) -> f32 {
    let mv = _mm256_set1_ps(m);
    let (mut acc0, mut acc1) = (_mm256_setzero_ps(), _mm256_setzero_ps());
    let mut i = 0;
    if m.is_finite() {
        while i + 16 <= n {
            let e0 = exp_neg_ps(_mm256_sub_ps(_mm256_loadu_ps(x.add(i)), mv));
            let e1 = exp_neg_ps(_mm256_sub_ps(_mm256_loadu_ps(x.add(i + 8)), mv));
            _mm256_storeu_ps(out.add(i), e0);
            _mm256_storeu_ps(out.add(i + 8), e1);
            acc0 = _mm256_add_ps(acc0, e0);
            acc1 = _mm256_add_ps(acc1, e1);
            i += 16;
        }
        while i + 8 <= n {
            let e = exp_neg_ps(_mm256_sub_ps(_mm256_loadu_ps(x.add(i)), mv));
            _mm256_storeu_ps(out.add(i), e);
            acc0 = _mm256_add_ps(acc0, e);
            i += 8;
        }
    } else {
        while i + 16 <= n {
            let e0 = exp_ps(_mm256_sub_ps(_mm256_loadu_ps(x.add(i)), mv));
            let e1 = exp_ps(_mm256_sub_ps(_mm256_loadu_ps(x.add(i + 8)), mv));
            _mm256_storeu_ps(out.add(i), e0);
            _mm256_storeu_ps(out.add(i + 8), e1);
            acc0 = _mm256_add_ps(acc0, e0);
            acc1 = _mm256_add_ps(acc1, e1);
            i += 16;
        }
        while i + 8 <= n {
            let e = exp_ps(_mm256_sub_ps(_mm256_loadu_ps(x.add(i)), mv));
            _mm256_storeu_ps(out.add(i), e);
            acc0 = _mm256_add_ps(acc0, e);
            i += 8;
        }
    }
    let mut s = hsum_ps(_mm256_add_ps(acc0, acc1));
    while i < n {
        let e = (*x.add(i) - m).exp();
        out.add(i).write(e);
        s += e;
        i += 1;
    }
    s
}
#[cfg(target_arch = "x86_64")]
unsafe fn exp_sub_sum_f32_avx2(x: &[f32], out: &mut [f32], m: f32) -> f32 {
    exp_sub_sum_f32_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()), m)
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

/// Fused pass for attention: `out[i] = exp(x[i] * scale - m)` and returns `sum(out)`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_scale_sub_sum_f32_avx2(x: *const f32, out: *mut f32, n: usize, scale: f32, m: f32) -> f32 {
    let sv = _mm256_set1_ps(scale);
    let mv = _mm256_set1_ps(m);
    let (mut acc0, mut acc1) = (_mm256_setzero_ps(), _mm256_setzero_ps());
    let mut i = 0;
    if m.is_finite() && scale.is_finite() {
        while i + 16 <= n {
            let e0 = exp_neg_ps(_mm256_fmsub_ps(_mm256_loadu_ps(x.add(i)), sv, mv));
            let e1 = exp_neg_ps(_mm256_fmsub_ps(_mm256_loadu_ps(x.add(i + 8)), sv, mv));
            _mm256_storeu_ps(out.add(i), e0);
            _mm256_storeu_ps(out.add(i + 8), e1);
            acc0 = _mm256_add_ps(acc0, e0);
            acc1 = _mm256_add_ps(acc1, e1);
            i += 16;
        }
        while i + 8 <= n {
            let e = exp_neg_ps(_mm256_fmsub_ps(_mm256_loadu_ps(x.add(i)), sv, mv));
            _mm256_storeu_ps(out.add(i), e);
            acc0 = _mm256_add_ps(acc0, e);
            i += 8;
        }
    } else {
        while i + 16 <= n {
            let e0 = exp_ps(_mm256_fmsub_ps(_mm256_loadu_ps(x.add(i)), sv, mv));
            let e1 = exp_ps(_mm256_fmsub_ps(_mm256_loadu_ps(x.add(i + 8)), sv, mv));
            _mm256_storeu_ps(out.add(i), e0);
            _mm256_storeu_ps(out.add(i + 8), e1);
            acc0 = _mm256_add_ps(acc0, e0);
            acc1 = _mm256_add_ps(acc1, e1);
            i += 16;
        }
        while i + 8 <= n {
            let e = exp_ps(_mm256_fmsub_ps(_mm256_loadu_ps(x.add(i)), sv, mv));
            _mm256_storeu_ps(out.add(i), e);
            acc0 = _mm256_add_ps(acc0, e);
            i += 8;
        }
    }
    let mut s = hsum_ps(_mm256_add_ps(acc0, acc1));
    while i < n {
        let e = (*x.add(i) * scale - m).exp();
        out.add(i).write(e);
        s += e;
        i += 1;
    }
    s
}
pub(crate) unsafe fn exp_scale_sub_sum_f32_ptr(x: *const f32, out: *mut f32, n: usize, scale: f32, m: f32) -> f32 {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return exp_scale_sub_sum_f32_avx2(x, out, n, scale, m);
    }
    let mut s = 0.0f32;
    for i in 0..n {
        let e = (*x.add(i) * scale - m).exp();
        out.add(i).write(e);
        s += e;
    }
    s
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_sub_sum_f64_avx2_ptr(x: *const f64, out: *mut f64, n: usize, m: f64) -> f64 {
    let mv = _mm256_set1_pd(m);
    let (mut acc0, mut acc1) = (_mm256_setzero_pd(), _mm256_setzero_pd());
    let mut i = 0;
    if m.is_finite() {
        while i + 8 <= n {
            let e0 = exp_neg_pd(_mm256_sub_pd(_mm256_loadu_pd(x.add(i)), mv));
            let e1 = exp_neg_pd(_mm256_sub_pd(_mm256_loadu_pd(x.add(i + 4)), mv));
            _mm256_storeu_pd(out.add(i), e0);
            _mm256_storeu_pd(out.add(i + 4), e1);
            acc0 = _mm256_add_pd(acc0, e0);
            acc1 = _mm256_add_pd(acc1, e1);
            i += 8;
        }
        while i + 4 <= n {
            let e = exp_neg_pd(_mm256_sub_pd(_mm256_loadu_pd(x.add(i)), mv));
            _mm256_storeu_pd(out.add(i), e);
            acc0 = _mm256_add_pd(acc0, e);
            i += 4;
        }
    } else {
        while i + 8 <= n {
            let e0 = exp_pd(_mm256_sub_pd(_mm256_loadu_pd(x.add(i)), mv));
            let e1 = exp_pd(_mm256_sub_pd(_mm256_loadu_pd(x.add(i + 4)), mv));
            _mm256_storeu_pd(out.add(i), e0);
            _mm256_storeu_pd(out.add(i + 4), e1);
            acc0 = _mm256_add_pd(acc0, e0);
            acc1 = _mm256_add_pd(acc1, e1);
            i += 8;
        }
        while i + 4 <= n {
            let e = exp_pd(_mm256_sub_pd(_mm256_loadu_pd(x.add(i)), mv));
            _mm256_storeu_pd(out.add(i), e);
            acc0 = _mm256_add_pd(acc0, e);
            i += 4;
        }
    }
    let mut s = hsum_pd(_mm256_add_pd(acc0, acc1));
    while i < n {
        let e = (*x.add(i) - m).exp();
        out.add(i).write(e);
        s += e;
        i += 1;
    }
    s
}
#[cfg(target_arch = "x86_64")]
unsafe fn exp_sub_sum_f64_avx2(x: &[f64], out: &mut [f64], m: f64) -> f64 {
    exp_sub_sum_f64_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()), m)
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

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn exp_scale_sub_sum_f64_avx2(x: *const f64, out: *mut f64, n: usize, scale: f64, m: f64) -> f64 {
    let sv = _mm256_set1_pd(scale);
    let mv = _mm256_set1_pd(m);
    let (mut acc0, mut acc1) = (_mm256_setzero_pd(), _mm256_setzero_pd());
    let mut i = 0;
    if m.is_finite() && scale.is_finite() {
        while i + 8 <= n {
            let e0 = exp_neg_pd(_mm256_fmsub_pd(_mm256_loadu_pd(x.add(i)), sv, mv));
            let e1 = exp_neg_pd(_mm256_fmsub_pd(_mm256_loadu_pd(x.add(i + 4)), sv, mv));
            _mm256_storeu_pd(out.add(i), e0);
            _mm256_storeu_pd(out.add(i + 4), e1);
            acc0 = _mm256_add_pd(acc0, e0);
            acc1 = _mm256_add_pd(acc1, e1);
            i += 8;
        }
        while i + 4 <= n {
            let e = exp_neg_pd(_mm256_fmsub_pd(_mm256_loadu_pd(x.add(i)), sv, mv));
            _mm256_storeu_pd(out.add(i), e);
            acc0 = _mm256_add_pd(acc0, e);
            i += 4;
        }
    } else {
        while i + 8 <= n {
            let e0 = exp_pd(_mm256_fmsub_pd(_mm256_loadu_pd(x.add(i)), sv, mv));
            let e1 = exp_pd(_mm256_fmsub_pd(_mm256_loadu_pd(x.add(i + 4)), sv, mv));
            _mm256_storeu_pd(out.add(i), e0);
            _mm256_storeu_pd(out.add(i + 4), e1);
            acc0 = _mm256_add_pd(acc0, e0);
            acc1 = _mm256_add_pd(acc1, e1);
            i += 8;
        }
        while i + 4 <= n {
            let e = exp_pd(_mm256_fmsub_pd(_mm256_loadu_pd(x.add(i)), sv, mv));
            _mm256_storeu_pd(out.add(i), e);
            acc0 = _mm256_add_pd(acc0, e);
            i += 4;
        }
    }
    let mut s = hsum_pd(_mm256_add_pd(acc0, acc1));
    while i < n {
        let e = (*x.add(i) * scale - m).exp();
        out.add(i).write(e);
        s += e;
        i += 1;
    }
    s
}
pub(crate) unsafe fn exp_scale_sub_sum_f64_ptr(x: *const f64, out: *mut f64, n: usize, scale: f64, m: f64) -> f64 {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return exp_scale_sub_sum_f64_avx2(x, out, n, scale, m);
    }
    let mut s = 0.0f64;
    for i in 0..n {
        let e = (*x.add(i) * scale - m).exp();
        out.add(i).write(e);
        s += e;
    }
    s
}

/// Fused AVX2 softmax / log_softmax over `rows` contiguous rows of length `n`,
/// eliminating per-row CPU feature dispatch and redundant output finite scans.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn softmax_rows_f32_avx2(x: *const f32, out: *mut f32, rows: usize, n: usize, log: bool, check_finite: bool) -> bool {
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let mut any_bad = false;
    for r in 0..rows {
        let xr = x.add(r * n);
        let or = out.add(r * n);
        let row = std::slice::from_raw_parts(xr, n);
        let m_raw = ext_f32_avx2::<true>(row, *xr);
        let m = if m_raw == f32::NEG_INFINITY { 0.0 } else { m_raw };
        let s = exp_sub_sum_f32_avx2_ptr(xr, or, n, m);
        if log {
            let logsum = s.ln();
            let mv = _mm256_set1_ps(m);
            let lsv = _mm256_set1_ps(logsum);
            let mut bad_v = _mm256_setzero_ps();
            let mut i = 0;
            while i + 32 <= n {
                let y0 = _mm256_sub_ps(_mm256_sub_ps(_mm256_loadu_ps(xr.add(i)), mv), lsv);
                let y1 = _mm256_sub_ps(_mm256_sub_ps(_mm256_loadu_ps(xr.add(i + 8)), mv), lsv);
                let y2 = _mm256_sub_ps(_mm256_sub_ps(_mm256_loadu_ps(xr.add(i + 16)), mv), lsv);
                let y3 = _mm256_sub_ps(_mm256_sub_ps(_mm256_loadu_ps(xr.add(i + 24)), mv), lsv);
                if check_finite {
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, y0), inf, _CMP_NLT_UQ));
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, y1), inf, _CMP_NLT_UQ));
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, y2), inf, _CMP_NLT_UQ));
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, y3), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(or.add(i), y0);
                _mm256_storeu_ps(or.add(i + 8), y1);
                _mm256_storeu_ps(or.add(i + 16), y2);
                _mm256_storeu_ps(or.add(i + 24), y3);
                i += 32;
            }
            while i + 8 <= n {
                let y0 = _mm256_sub_ps(_mm256_sub_ps(_mm256_loadu_ps(xr.add(i)), mv), lsv);
                if check_finite {
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, y0), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(or.add(i), y0);
                i += 8;
            }
            while i < n {
                let y = (*xr.add(i) - m) - logsum;
                if check_finite && !y.is_finite() {
                    any_bad = true;
                }
                or.add(i).write(y);
                i += 1;
            }
            if check_finite && _mm256_movemask_ps(bad_v) != 0 {
                any_bad = true;
            }
        } else {
            let inv = 1.0f32 / s;
            let inv_v = _mm256_set1_ps(inv);
            // When m_raw is finite and inv is finite, every exp(x - m) is in [0, 1] and
            // inv is in (0, 1], so every output is mathematically guaranteed finite!
            let row_guaranteed_finite = m_raw.is_finite() && inv.is_finite();
            let mut i = 0;
            while i + 32 <= n {
                _mm256_storeu_ps(or.add(i), _mm256_mul_ps(_mm256_loadu_ps(or.add(i)), inv_v));
                _mm256_storeu_ps(or.add(i + 8), _mm256_mul_ps(_mm256_loadu_ps(or.add(i + 8)), inv_v));
                _mm256_storeu_ps(or.add(i + 16), _mm256_mul_ps(_mm256_loadu_ps(or.add(i + 16)), inv_v));
                _mm256_storeu_ps(or.add(i + 24), _mm256_mul_ps(_mm256_loadu_ps(or.add(i + 24)), inv_v));
                i += 32;
            }
            while i + 8 <= n {
                _mm256_storeu_ps(or.add(i), _mm256_mul_ps(_mm256_loadu_ps(or.add(i)), inv_v));
                i += 8;
            }
            while i < n {
                let v = *or.add(i) * inv;
                or.add(i).write(v);
                i += 1;
            }
            if check_finite && !row_guaranteed_finite {
                if crate::numerics::bad_f32_slice(std::slice::from_raw_parts(or, n)) {
                    any_bad = true;
                }
            }
        }
    }
    any_bad
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn softmax_rows_f64_avx2(x: *const f64, out: *mut f64, rows: usize, n: usize, log: bool, check_finite: bool) -> bool {
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let mut any_bad = false;
    for r in 0..rows {
        let xr = x.add(r * n);
        let or = out.add(r * n);
        let row = std::slice::from_raw_parts(xr, n);
        let m_raw = ext_f64_avx2::<true>(row, *xr);
        let m = if m_raw == f64::NEG_INFINITY { 0.0 } else { m_raw };
        let s = exp_sub_sum_f64_avx2_ptr(xr, or, n, m);
        if log {
            let logsum = s.ln();
            let mv = _mm256_set1_pd(m);
            let lsv = _mm256_set1_pd(logsum);
            let mut bad_v = _mm256_setzero_pd();
            let mut i = 0;
            while i + 16 <= n {
                let y0 = _mm256_sub_pd(_mm256_sub_pd(_mm256_loadu_pd(xr.add(i)), mv), lsv);
                let y1 = _mm256_sub_pd(_mm256_sub_pd(_mm256_loadu_pd(xr.add(i + 4)), mv), lsv);
                let y2 = _mm256_sub_pd(_mm256_sub_pd(_mm256_loadu_pd(xr.add(i + 8)), mv), lsv);
                let y3 = _mm256_sub_pd(_mm256_sub_pd(_mm256_loadu_pd(xr.add(i + 12)), mv), lsv);
                if check_finite {
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, y0), inf, _CMP_NLT_UQ));
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, y1), inf, _CMP_NLT_UQ));
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, y2), inf, _CMP_NLT_UQ));
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, y3), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(or.add(i), y0);
                _mm256_storeu_pd(or.add(i + 4), y1);
                _mm256_storeu_pd(or.add(i + 8), y2);
                _mm256_storeu_pd(or.add(i + 12), y3);
                i += 16;
            }
            while i + 4 <= n {
                let y0 = _mm256_sub_pd(_mm256_sub_pd(_mm256_loadu_pd(xr.add(i)), mv), lsv);
                if check_finite {
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, y0), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(or.add(i), y0);
                i += 4;
            }
            while i < n {
                let y = (*xr.add(i) - m) - logsum;
                if check_finite && !y.is_finite() {
                    any_bad = true;
                }
                or.add(i).write(y);
                i += 1;
            }
            if check_finite && _mm256_movemask_pd(bad_v) != 0 {
                any_bad = true;
            }
        } else {
            let inv = 1.0f64 / s;
            let inv_v = _mm256_set1_pd(inv);
            let row_guaranteed_finite = m_raw.is_finite() && inv.is_finite();
            let mut i = 0;
            while i + 16 <= n {
                _mm256_storeu_pd(or.add(i), _mm256_mul_pd(_mm256_loadu_pd(or.add(i)), inv_v));
                _mm256_storeu_pd(or.add(i + 4), _mm256_mul_pd(_mm256_loadu_pd(or.add(i + 4)), inv_v));
                _mm256_storeu_pd(or.add(i + 8), _mm256_mul_pd(_mm256_loadu_pd(or.add(i + 8)), inv_v));
                _mm256_storeu_pd(or.add(i + 12), _mm256_mul_pd(_mm256_loadu_pd(or.add(i + 12)), inv_v));
                i += 16;
            }
            while i + 4 <= n {
                _mm256_storeu_pd(or.add(i), _mm256_mul_pd(_mm256_loadu_pd(or.add(i)), inv_v));
                i += 4;
            }
            while i < n {
                let v = *or.add(i) * inv;
                or.add(i).write(v);
                i += 1;
            }
            if check_finite && !row_guaranteed_finite {
                if crate::numerics::bad_f64_slice(std::slice::from_raw_parts(or, n)) {
                    any_bad = true;
                }
            }
        }
    }
    any_bad
}

pub(crate) unsafe fn softmax_rows_f32_checked(x: *const f32, out: *mut f32, rows: usize, n: usize, log: bool, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return softmax_rows_f32_avx2(x, out, rows, n, log, check_finite);
    }
    let mut any_bad = false;
    for r in 0..rows {
        let xr = std::slice::from_raw_parts(x.add(r * n), n);
        let or = out.add(r * n);
        let m_raw = max_f32_scalar(xr, xr[0]);
        let m = if m_raw == f32::NEG_INFINITY { 0.0 } else { m_raw };
        let mut s = 0.0f32;
        for i in 0..n {
            let e = (xr[i] - m).exp();
            or.add(i).write(e);
            s += e;
        }
        if log {
            let logsum = s.ln();
            for i in 0..n {
                let y = (xr[i] - m) - logsum;
                if check_finite && !y.is_finite() { any_bad = true; }
                or.add(i).write(y);
            }
        } else {
            let inv = 1.0f32 / s;
            for i in 0..n {
                let y = *or.add(i) * inv;
                if check_finite && !y.is_finite() { any_bad = true; }
                or.add(i).write(y);
            }
        }
    }
    any_bad
}

pub(crate) unsafe fn softmax_rows_f64_checked(x: *const f64, out: *mut f64, rows: usize, n: usize, log: bool, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return softmax_rows_f64_avx2(x, out, rows, n, log, check_finite);
    }
    let mut any_bad = false;
    for r in 0..rows {
        let xr = std::slice::from_raw_parts(x.add(r * n), n);
        let or = out.add(r * n);
        let m_raw = max_f64_scalar(xr, xr[0]);
        let m = if m_raw == f64::NEG_INFINITY { 0.0 } else { m_raw };
        let mut s = 0.0f64;
        for i in 0..n {
            let e = (xr[i] - m).exp();
            or.add(i).write(e);
            s += e;
        }
        if log {
            let logsum = s.ln();
            for i in 0..n {
                let y = (xr[i] - m) - logsum;
                if check_finite && !y.is_finite() { any_bad = true; }
                or.add(i).write(y);
            }
        } else {
            let inv = 1.0f64 / s;
            for i in 0..n {
                let y = *or.add(i) * inv;
                if check_finite && !y.is_finite() { any_bad = true; }
                or.add(i).write(y);
            }
        }
    }
    any_bad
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
unsafe fn log_f32_avx2_ptr(x: *const f32, out: *mut f32, n: usize) {
    let mut i = 0;
    while i + 16 <= n {
        _mm256_storeu_ps(out.add(i), log_ps(_mm256_loadu_ps(x.add(i))));
        _mm256_storeu_ps(out.add(i + 8), log_ps(_mm256_loadu_ps(x.add(i + 8))));
        i += 16;
    }
    while i + 8 <= n {
        _mm256_storeu_ps(out.add(i), log_ps(_mm256_loadu_ps(x.add(i))));
        i += 8;
    }
    while i < n {
        out.add(i).write((*x.add(i)).ln());
        i += 1;
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn log_f64_avx2_ptr(x: *const f64, out: *mut f64, n: usize) {
    let mut i = 0;
    while i + 8 <= n {
        _mm256_storeu_pd(out.add(i), log_pd(_mm256_loadu_pd(x.add(i))));
        _mm256_storeu_pd(out.add(i + 4), log_pd(_mm256_loadu_pd(x.add(i + 4))));
        i += 8;
    }
    while i + 4 <= n {
        _mm256_storeu_pd(out.add(i), log_pd(_mm256_loadu_pd(x.add(i))));
        i += 4;
    }
    while i < n {
        out.add(i).write((*x.add(i)).ln());
        i += 1;
    }
}
#[cfg(target_arch = "x86_64")]
unsafe fn log_f32_avx2(x: &[f32], out: &mut [f32]) {
    log_f32_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
}
#[cfg(target_arch = "x86_64")]
unsafe fn log_f64_avx2(x: &[f64], out: &mut [f64]) {
    log_f64_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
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
pub(crate) unsafe fn log_f32_ptr(x: *const f32, out: *mut f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return log_f32_avx2_ptr(x, out, n);
    }
    for i in 0..n {
        out.add(i).write((*x.add(i)).ln());
    }
}
pub(crate) unsafe fn log_f64_ptr(x: *const f64, out: *mut f64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return log_f64_avx2_ptr(x, out, n);
    }
    for i in 0..n {
        out.add(i).write((*x.add(i)).ln());
    }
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
unsafe fn tanh_f32_avx2_ptr(x: *const f32, out: *mut f32, n: usize) {
    let mut i = 0;
    while i + 16 <= n {
        _mm256_storeu_ps(out.add(i), tanh_ps(_mm256_loadu_ps(x.add(i))));
        _mm256_storeu_ps(out.add(i + 8), tanh_ps(_mm256_loadu_ps(x.add(i + 8))));
        i += 16;
    }
    while i + 8 <= n {
        _mm256_storeu_ps(out.add(i), tanh_ps(_mm256_loadu_ps(x.add(i))));
        i += 8;
    }
    while i < n {
        out.add(i).write((*x.add(i)).tanh());
        i += 1;
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn tanh_f64_avx2_ptr(x: *const f64, out: *mut f64, n: usize) {
    let mut i = 0;
    while i + 8 <= n {
        _mm256_storeu_pd(out.add(i), tanh_pd(_mm256_loadu_pd(x.add(i))));
        _mm256_storeu_pd(out.add(i + 4), tanh_pd(_mm256_loadu_pd(x.add(i + 4))));
        i += 8;
    }
    while i + 4 <= n {
        _mm256_storeu_pd(out.add(i), tanh_pd(_mm256_loadu_pd(x.add(i))));
        i += 4;
    }
    while i < n {
        out.add(i).write((*x.add(i)).tanh());
        i += 1;
    }
}
#[cfg(target_arch = "x86_64")]
unsafe fn tanh_f32_avx2(x: &[f32], out: &mut [f32]) {
    tanh_f32_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
}
#[cfg(target_arch = "x86_64")]
unsafe fn tanh_f64_avx2(x: &[f64], out: &mut [f64]) {
    tanh_f64_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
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
pub(crate) unsafe fn tanh_f32_ptr(x: *const f32, out: *mut f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return tanh_f32_avx2_ptr(x, out, n);
    }
    for i in 0..n {
        out.add(i).write((*x.add(i)).tanh());
    }
}
pub(crate) unsafe fn tanh_f64_ptr(x: *const f64, out: *mut f64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return tanh_f64_avx2_ptr(x, out, n);
    }
    for i in 0..n {
        out.add(i).write((*x.add(i)).tanh());
    }
}

// ---------------------------------------------------------------- gelu (f32)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gelu_f32_avx2_checked<const CHECK: bool>(x: *const f32, out: *mut f32, n: usize) -> bool {
    let inv_sqrt2 = _mm256_set1_ps(std::f32::consts::FRAC_1_SQRT_2);
    let sign_mask = _mm256_set1_ps(-0.0);
    let one = _mm256_set1_ps(1.0);
    let two = _mm256_set1_ps(2.0);
    let half = _mm256_set1_ps(0.5);
    let clamp_u = _mm256_set1_ps(10.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let p_c = _mm256_set1_ps(0.3275911);
    let a1 = _mm256_set1_ps(0.254829592);
    let a2 = _mm256_set1_ps(-0.284496736);
    let a3 = _mm256_set1_ps(1.421413741);
    let a4 = _mm256_set1_ps(-1.453152027);
    let a5 = _mm256_set1_ps(1.061405429);
    let mut bad_v = _mm256_setzero_ps();
    let mut bad_s = false;
    macro_rules! eval_gelu {
        ($xv:expr) => {{
            let xv = $xv;
            let u = _mm256_mul_ps(xv, inv_sqrt2);
            let sgn = _mm256_and_ps(u, sign_mask);
            let au = _mm256_andnot_ps(sign_mask, u);
            // Clamp |u| <= 10.0 so d = 1 + p_c * au_c stays in [1, 4.28] (safe for +inf/NaN),
            // and erfc(10) < 2e-45 so erf(10) == 1.0 in f32.
            let au_c = _mm256_min_ps(au, clamp_u);
            let d = _mm256_fmadd_ps(p_c, au_c, one);
            // Fast 1-NR-step reciprocal (~24-bit accuracy, 3.3x faster than vdivps).
            let r0 = _mm256_rcp_ps(d);
            let t = _mm256_mul_ps(r0, _mm256_fnmadd_ps(d, r0, two));
            // Estrin evaluation of A&S 7.1.26 polynomial (depth 3 instead of 5).
            let t2 = _mm256_mul_ps(t, t);
            let t4 = _mm256_mul_ps(t2, t2);
            let p0 = _mm256_fmadd_ps(a2, t, a1);
            let p1 = _mm256_fmadd_ps(a4, t, a3);
            let poly = _mm256_mul_ps(t, _mm256_fmadd_ps(t4, a5, _mm256_fmadd_ps(t2, p1, p0)));
            let em = exp_neg_ps(_mm256_xor_ps(_mm256_mul_ps(au_c, au_c), sign_mask));
            let erf_abs = _mm256_fnmadd_ps(poly, em, one);
            let erf_u = _mm256_or_ps(erf_abs, sgn);
            let y = _mm256_mul_ps(_mm256_mul_ps(half, xv), _mm256_add_ps(one, erf_u));
            if CHECK {
                bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign_mask, y), inf, _CMP_NLT_UQ));
            }
            y
        }};
    }
    let mut i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_ps(x.add(i));
        let v1 = _mm256_loadu_ps(x.add(i + 8));
        _mm256_storeu_ps(out.add(i), eval_gelu!(v0));
        _mm256_storeu_ps(out.add(i + 8), eval_gelu!(v1));
        i += 16;
    }
    while i + 8 <= n {
        let xv = _mm256_loadu_ps(x.add(i));
        _mm256_storeu_ps(out.add(i), eval_gelu!(xv));
        i += 8;
    }
    while i < n {
        let v = *x.add(i) as f64;
        let y = (0.5 * v * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2))) as f32;
        if CHECK && !y.is_finite() {
            bad_s = true;
        }
        out.add(i).write(y);
        i += 1;
    }
    CHECK && (bad_s || _mm256_movemask_ps(bad_v) != 0)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gelu_f32_avx2_ptr(x: *const f32, out: *mut f32, n: usize) {
    let _ = gelu_f32_avx2_checked::<false>(x, out, n);
}
#[cfg(target_arch = "x86_64")]
unsafe fn gelu_f32_avx2(x: &[f32], out: &mut [f32]) {
    gelu_f32_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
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
pub(crate) unsafe fn gelu_f32_checked_ptr(x: *const f32, out: *mut f32, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return if check_finite {
            gelu_f32_avx2_checked::<true>(x, out, n)
        } else {
            gelu_f32_avx2_checked::<false>(x, out, n)
        };
    }
    let mut bad = false;
    for i in 0..n {
        let v = *x.add(i) as f64;
        let y = (0.5 * v * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2))) as f32;
        if check_finite && !y.is_finite() {
            bad = true;
        }
        out.add(i).write(y);
    }
    bad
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

// ---------------------------------------------------------------- fused-finite arithmetic (4-YMM AVX2)

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArithOp {
    Add,
    Sub,
    Mul,
    Div,
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn arith_scalar_f64_avx2<const CHECK: bool>(op: ArithOp, o: *mut f64, a: *const f64, n: usize, s: f64, swap: bool) -> bool {
    // Exact power-of-2 division `x / 2^k` is bit-identical to `x * 2^-k` (when reciprocal is normal).
    let (eff_op, eff_s) = if op == ArithOp::Div && !swap && s.is_finite() && s != 0.0 {
        let bits = s.to_bits();
        let mant = bits & ((1u64 << 52) - 1);
        let recip = 1.0 / s;
        if mant == 0 && recip.is_normal() {
            (ArithOp::Mul, recip)
        } else {
            (op, s)
        }
    } else {
        (op, s)
    };
    let sv = _mm256_set1_pd(eff_s);
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let (mut b0, mut b1, mut b2, mut b3) = (
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
    );
    macro_rules! run_loop {
        ($vec_op:expr, $sc_op:expr) => {{
            let mut i = 0;
            while i + 16 <= n {
                let r0 = ($vec_op)(_mm256_loadu_pd(a.add(i)), sv);
                let r1 = ($vec_op)(_mm256_loadu_pd(a.add(i + 4)), sv);
                let r2 = ($vec_op)(_mm256_loadu_pd(a.add(i + 8)), sv);
                let r3 = ($vec_op)(_mm256_loadu_pd(a.add(i + 12)), sv);
                if CHECK {
                    b0 = _mm256_or_pd(b0, _mm256_cmp_pd(_mm256_andnot_pd(sign, r0), inf, _CMP_NLT_UQ));
                    b1 = _mm256_or_pd(b1, _mm256_cmp_pd(_mm256_andnot_pd(sign, r1), inf, _CMP_NLT_UQ));
                    b2 = _mm256_or_pd(b2, _mm256_cmp_pd(_mm256_andnot_pd(sign, r2), inf, _CMP_NLT_UQ));
                    b3 = _mm256_or_pd(b3, _mm256_cmp_pd(_mm256_andnot_pd(sign, r3), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(o.add(i), r0);
                _mm256_storeu_pd(o.add(i + 4), r1);
                _mm256_storeu_pd(o.add(i + 8), r2);
                _mm256_storeu_pd(o.add(i + 12), r3);
                i += 16;
            }
            while i + 4 <= n {
                let r0 = ($vec_op)(_mm256_loadu_pd(a.add(i)), sv);
                if CHECK {
                    b0 = _mm256_or_pd(b0, _mm256_cmp_pd(_mm256_andnot_pd(sign, r0), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(o.add(i), r0);
                i += 4;
            }
            let mut bad_s = false;
            while i < n {
                let r = ($sc_op)(*a.add(i), eff_s);
                if CHECK && !r.is_finite() {
                    bad_s = true;
                }
                o.add(i).write(r);
                i += 1;
            }
            CHECK && (bad_s || _mm256_movemask_pd(_mm256_or_pd(_mm256_or_pd(b0, b1), _mm256_or_pd(b2, b3))) != 0)
        }};
    }
    match (eff_op, swap) {
        (ArithOp::Add, _) => run_loop!(|v, s| _mm256_add_pd(v, s), |v: f64, s: f64| v + s),
        (ArithOp::Sub, false) => run_loop!(|v, s| _mm256_sub_pd(v, s), |v: f64, s: f64| v - s),
        (ArithOp::Sub, true) => run_loop!(|v, s| _mm256_sub_pd(s, v), |v: f64, s: f64| s - v),
        (ArithOp::Mul, _) => run_loop!(|v, s| _mm256_mul_pd(v, s), |v: f64, s: f64| v * s),
        (ArithOp::Div, false) => run_loop!(|v, s| _mm256_div_pd(v, s), |v: f64, s: f64| v / s),
        (ArithOp::Div, true) => run_loop!(|v, s| _mm256_div_pd(s, v), |v: f64, s: f64| s / v),
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn arith_scalar_f32_avx2<const CHECK: bool>(op: ArithOp, o: *mut f32, a: *const f32, n: usize, s: f32, swap: bool) -> bool {
    let (eff_op, eff_s) = if op == ArithOp::Div && !swap && s.is_finite() && s != 0.0 {
        let bits = s.to_bits();
        let mant = bits & ((1u32 << 23) - 1);
        let recip = 1.0f32 / s;
        if mant == 0 && recip.is_normal() {
            (ArithOp::Mul, recip)
        } else {
            (op, s)
        }
    } else {
        (op, s)
    };
    let sv = _mm256_set1_ps(eff_s);
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let (mut b0, mut b1, mut b2, mut b3) = (
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
    );
    macro_rules! run_loop {
        ($vec_op:expr, $sc_op:expr) => {{
            let mut i = 0;
            while i + 32 <= n {
                let r0 = ($vec_op)(_mm256_loadu_ps(a.add(i)), sv);
                let r1 = ($vec_op)(_mm256_loadu_ps(a.add(i + 8)), sv);
                let r2 = ($vec_op)(_mm256_loadu_ps(a.add(i + 16)), sv);
                let r3 = ($vec_op)(_mm256_loadu_ps(a.add(i + 24)), sv);
                if CHECK {
                    b0 = _mm256_or_ps(b0, _mm256_cmp_ps(_mm256_andnot_ps(sign, r0), inf, _CMP_NLT_UQ));
                    b1 = _mm256_or_ps(b1, _mm256_cmp_ps(_mm256_andnot_ps(sign, r1), inf, _CMP_NLT_UQ));
                    b2 = _mm256_or_ps(b2, _mm256_cmp_ps(_mm256_andnot_ps(sign, r2), inf, _CMP_NLT_UQ));
                    b3 = _mm256_or_ps(b3, _mm256_cmp_ps(_mm256_andnot_ps(sign, r3), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(o.add(i), r0);
                _mm256_storeu_ps(o.add(i + 8), r1);
                _mm256_storeu_ps(o.add(i + 16), r2);
                _mm256_storeu_ps(o.add(i + 24), r3);
                i += 32;
            }
            while i + 8 <= n {
                let r0 = ($vec_op)(_mm256_loadu_ps(a.add(i)), sv);
                if CHECK {
                    b0 = _mm256_or_ps(b0, _mm256_cmp_ps(_mm256_andnot_ps(sign, r0), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(o.add(i), r0);
                i += 8;
            }
            let mut bad_s = false;
            while i < n {
                let r = ($sc_op)(*a.add(i), eff_s);
                if CHECK && !r.is_finite() {
                    bad_s = true;
                }
                o.add(i).write(r);
                i += 1;
            }
            CHECK && (bad_s || _mm256_movemask_ps(_mm256_or_ps(_mm256_or_ps(b0, b1), _mm256_or_ps(b2, b3))) != 0)
        }};
    }
    match (eff_op, swap) {
        (ArithOp::Add, _) => run_loop!(|v, s| _mm256_add_ps(v, s), |v: f32, s: f32| v + s),
        (ArithOp::Sub, false) => run_loop!(|v, s| _mm256_sub_ps(v, s), |v: f32, s: f32| v - s),
        (ArithOp::Sub, true) => run_loop!(|v, s| _mm256_sub_ps(s, v), |v: f32, s: f32| s - v),
        (ArithOp::Mul, _) => run_loop!(|v, s| _mm256_mul_ps(v, s), |v: f32, s: f32| v * s),
        (ArithOp::Div, false) => run_loop!(|v, s| _mm256_div_ps(v, s), |v: f32, s: f32| v / s),
        (ArithOp::Div, true) => run_loop!(|v, s| _mm256_div_ps(s, v), |v: f32, s: f32| s / v),
    }
}

pub(crate) unsafe fn arith_scalar_f64_checked(op: ArithOp, o: *mut f64, a: *const f64, n: usize, s: f64, swap: bool, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return if check_finite {
            arith_scalar_f64_avx2::<true>(op, o, a, n, s, swap)
        } else {
            arith_scalar_f64_avx2::<false>(op, o, a, n, s, swap)
        };
    }
    let mut bad = false;
    for i in 0..n {
        let v = *a.add(i);
        let r = match (op, swap) {
            (ArithOp::Add, _) => v + s,
            (ArithOp::Sub, false) => v - s,
            (ArithOp::Sub, true) => s - v,
            (ArithOp::Mul, _) => v * s,
            (ArithOp::Div, false) => v / s,
            (ArithOp::Div, true) => s / v,
        };
        if check_finite && !r.is_finite() {
            bad = true;
        }
        o.add(i).write(r);
    }
    bad
}

pub(crate) unsafe fn arith_scalar_f32_checked(op: ArithOp, o: *mut f32, a: *const f32, n: usize, s: f32, swap: bool, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return if check_finite {
            arith_scalar_f32_avx2::<true>(op, o, a, n, s, swap)
        } else {
            arith_scalar_f32_avx2::<false>(op, o, a, n, s, swap)
        };
    }
    let mut bad = false;
    for i in 0..n {
        let v = *a.add(i);
        let r = match (op, swap) {
            (ArithOp::Add, _) => v + s,
            (ArithOp::Sub, false) => v - s,
            (ArithOp::Sub, true) => s - v,
            (ArithOp::Mul, _) => v * s,
            (ArithOp::Div, false) => v / s,
            (ArithOp::Div, true) => s / v,
        };
        if check_finite && !r.is_finite() {
            bad = true;
        }
        o.add(i).write(r);
    }
    bad
}

/// In-place `data[i] = data[i] op s`, returning `true` ONLY if a finite input element
/// became non-finite (so propagated NaN/Inf from an already non-finite input does not fault).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn arith_scalar_inplace_f64_created_avx2(op: ArithOp, data: *mut f64, n: usize, s: f64) -> bool {
    let sv = _mm256_set1_pd(s);
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let mut bad_v = _mm256_setzero_pd();
    macro_rules! run_loop {
        ($vec_op:expr, $sc_op:expr) => {{
            let mut i = 0;
            while i + 16 <= n {
                let v0 = _mm256_loadu_pd(data.add(i));
                let v1 = _mm256_loadu_pd(data.add(i + 4));
                let v2 = _mm256_loadu_pd(data.add(i + 8));
                let v3 = _mm256_loadu_pd(data.add(i + 12));
                let r0 = ($vec_op)(v0, sv);
                let r1 = ($vec_op)(v1, sv);
                let r2 = ($vec_op)(v2, sv);
                let r3 = ($vec_op)(v3, sv);
                let c0 = _mm256_and_pd(_mm256_cmp_pd(_mm256_andnot_pd(sign, v0), inf, _CMP_LT_OQ), _mm256_cmp_pd(_mm256_andnot_pd(sign, r0), inf, _CMP_NLT_UQ));
                let c1 = _mm256_and_pd(_mm256_cmp_pd(_mm256_andnot_pd(sign, v1), inf, _CMP_LT_OQ), _mm256_cmp_pd(_mm256_andnot_pd(sign, r1), inf, _CMP_NLT_UQ));
                let c2 = _mm256_and_pd(_mm256_cmp_pd(_mm256_andnot_pd(sign, v2), inf, _CMP_LT_OQ), _mm256_cmp_pd(_mm256_andnot_pd(sign, r2), inf, _CMP_NLT_UQ));
                let c3 = _mm256_and_pd(_mm256_cmp_pd(_mm256_andnot_pd(sign, v3), inf, _CMP_LT_OQ), _mm256_cmp_pd(_mm256_andnot_pd(sign, r3), inf, _CMP_NLT_UQ));
                bad_v = _mm256_or_pd(bad_v, _mm256_or_pd(_mm256_or_pd(c0, c1), _mm256_or_pd(c2, c3)));
                _mm256_storeu_pd(data.add(i), r0);
                _mm256_storeu_pd(data.add(i + 4), r1);
                _mm256_storeu_pd(data.add(i + 8), r2);
                _mm256_storeu_pd(data.add(i + 12), r3);
                i += 16;
            }
            while i + 4 <= n {
                let v0 = _mm256_loadu_pd(data.add(i));
                let r0 = ($vec_op)(v0, sv);
                let c0 = _mm256_and_pd(_mm256_cmp_pd(_mm256_andnot_pd(sign, v0), inf, _CMP_LT_OQ), _mm256_cmp_pd(_mm256_andnot_pd(sign, r0), inf, _CMP_NLT_UQ));
                bad_v = _mm256_or_pd(bad_v, c0);
                _mm256_storeu_pd(data.add(i), r0);
                i += 4;
            }
            let mut bad_s = false;
            while i < n {
                let v = *data.add(i);
                let r = ($sc_op)(v, s);
                if v.is_finite() && !r.is_finite() {
                    bad_s = true;
                }
                *data.add(i) = r;
                i += 1;
            }
            bad_s || _mm256_movemask_pd(bad_v) != 0
        }};
    }
    match op {
        ArithOp::Add => run_loop!(|v, s| _mm256_add_pd(v, s), |v: f64, s: f64| v + s),
        ArithOp::Sub => run_loop!(|v, s| _mm256_sub_pd(v, s), |v: f64, s: f64| v - s),
        ArithOp::Mul => run_loop!(|v, s| _mm256_mul_pd(v, s), |v: f64, s: f64| v * s),
        ArithOp::Div => run_loop!(|v, s| _mm256_div_pd(v, s), |v: f64, s: f64| v / s),
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn arith_scalar_inplace_f32_created_avx2(op: ArithOp, data: *mut f32, n: usize, s: f32) -> bool {
    let sv = _mm256_set1_ps(s);
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let mut bad_v = _mm256_setzero_ps();
    macro_rules! run_loop {
        ($vec_op:expr, $sc_op:expr) => {{
            let mut i = 0;
            while i + 32 <= n {
                let v0 = _mm256_loadu_ps(data.add(i));
                let v1 = _mm256_loadu_ps(data.add(i + 8));
                let v2 = _mm256_loadu_ps(data.add(i + 16));
                let v3 = _mm256_loadu_ps(data.add(i + 24));
                let r0 = ($vec_op)(v0, sv);
                let r1 = ($vec_op)(v1, sv);
                let r2 = ($vec_op)(v2, sv);
                let r3 = ($vec_op)(v3, sv);
                let c0 = _mm256_and_ps(_mm256_cmp_ps(_mm256_andnot_ps(sign, v0), inf, _CMP_LT_OQ), _mm256_cmp_ps(_mm256_andnot_ps(sign, r0), inf, _CMP_NLT_UQ));
                let c1 = _mm256_and_ps(_mm256_cmp_ps(_mm256_andnot_ps(sign, v1), inf, _CMP_LT_OQ), _mm256_cmp_ps(_mm256_andnot_ps(sign, r1), inf, _CMP_NLT_UQ));
                let c2 = _mm256_and_ps(_mm256_cmp_ps(_mm256_andnot_ps(sign, v2), inf, _CMP_LT_OQ), _mm256_cmp_ps(_mm256_andnot_ps(sign, r2), inf, _CMP_NLT_UQ));
                let c3 = _mm256_and_ps(_mm256_cmp_ps(_mm256_andnot_ps(sign, v3), inf, _CMP_LT_OQ), _mm256_cmp_ps(_mm256_andnot_ps(sign, r3), inf, _CMP_NLT_UQ));
                bad_v = _mm256_or_ps(bad_v, _mm256_or_ps(_mm256_or_ps(c0, c1), _mm256_or_ps(c2, c3)));
                _mm256_storeu_ps(data.add(i), r0);
                _mm256_storeu_ps(data.add(i + 8), r1);
                _mm256_storeu_ps(data.add(i + 16), r2);
                _mm256_storeu_ps(data.add(i + 24), r3);
                i += 32;
            }
            while i + 8 <= n {
                let v0 = _mm256_loadu_ps(data.add(i));
                let r0 = ($vec_op)(v0, sv);
                let c0 = _mm256_and_ps(_mm256_cmp_ps(_mm256_andnot_ps(sign, v0), inf, _CMP_LT_OQ), _mm256_cmp_ps(_mm256_andnot_ps(sign, r0), inf, _CMP_NLT_UQ));
                bad_v = _mm256_or_ps(bad_v, c0);
                _mm256_storeu_ps(data.add(i), r0);
                i += 8;
            }
            let mut bad_s = false;
            while i < n {
                let v = *data.add(i);
                let r = ($sc_op)(v, s);
                if v.is_finite() && !r.is_finite() {
                    bad_s = true;
                }
                *data.add(i) = r;
                i += 1;
            }
            bad_s || _mm256_movemask_ps(bad_v) != 0
        }};
    }
    match op {
        ArithOp::Add => run_loop!(|v, s| _mm256_add_ps(v, s), |v: f32, s: f32| v + s),
        ArithOp::Sub => run_loop!(|v, s| _mm256_sub_ps(v, s), |v: f32, s: f32| v - s),
        ArithOp::Mul => run_loop!(|v, s| _mm256_mul_ps(v, s), |v: f32, s: f32| v * s),
        ArithOp::Div => run_loop!(|v, s| _mm256_div_ps(v, s), |v: f32, s: f32| v / s),
    }
}

pub(crate) unsafe fn arith_scalar_inplace_f64_created(op: ArithOp, data: *mut f64, n: usize, s: f64) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return arith_scalar_inplace_f64_created_avx2(op, data, n, s);
    }
    let mut bad = false;
    for i in 0..n {
        let v = *data.add(i);
        let r = match op {
            ArithOp::Add => v + s,
            ArithOp::Sub => v - s,
            ArithOp::Mul => v * s,
            ArithOp::Div => v / s,
        };
        if v.is_finite() && !r.is_finite() {
            bad = true;
        }
        *data.add(i) = r;
    }
    bad
}

pub(crate) unsafe fn arith_scalar_inplace_f32_created(op: ArithOp, data: *mut f32, n: usize, s: f32) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return arith_scalar_inplace_f32_created_avx2(op, data, n, s);
    }
    let mut bad = false;
    for i in 0..n {
        let v = *data.add(i);
        let r = match op {
            ArithOp::Add => v + s,
            ArithOp::Sub => v - s,
            ArithOp::Mul => v * s,
            ArithOp::Div => v / s,
        };
        if v.is_finite() && !r.is_finite() {
            bad = true;
        }
        *data.add(i) = r;
    }
    bad
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn arith_contig_f64_avx2(op: ArithOp, o: *mut f64, a: *const f64, b: *const f64, n: usize, check_finite: bool) -> bool {
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let (mut f0, mut f1, mut f2, mut f3) = (
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
    );
    macro_rules! run_loop {
        ($vec_op:expr, $sc_op:expr) => {{
            let mut i = 0;
            while i + 16 <= n {
                let r0 = ($vec_op)(_mm256_loadu_pd(a.add(i)), _mm256_loadu_pd(b.add(i)));
                let r1 = ($vec_op)(_mm256_loadu_pd(a.add(i + 4)), _mm256_loadu_pd(b.add(i + 4)));
                let r2 = ($vec_op)(_mm256_loadu_pd(a.add(i + 8)), _mm256_loadu_pd(b.add(i + 8)));
                let r3 = ($vec_op)(_mm256_loadu_pd(a.add(i + 12)), _mm256_loadu_pd(b.add(i + 12)));
                if check_finite {
                    f0 = _mm256_or_pd(f0, _mm256_cmp_pd(_mm256_andnot_pd(sign, r0), inf, _CMP_NLT_UQ));
                    f1 = _mm256_or_pd(f1, _mm256_cmp_pd(_mm256_andnot_pd(sign, r1), inf, _CMP_NLT_UQ));
                    f2 = _mm256_or_pd(f2, _mm256_cmp_pd(_mm256_andnot_pd(sign, r2), inf, _CMP_NLT_UQ));
                    f3 = _mm256_or_pd(f3, _mm256_cmp_pd(_mm256_andnot_pd(sign, r3), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(o.add(i), r0);
                _mm256_storeu_pd(o.add(i + 4), r1);
                _mm256_storeu_pd(o.add(i + 8), r2);
                _mm256_storeu_pd(o.add(i + 12), r3);
                i += 16;
            }
            while i + 4 <= n {
                let r0 = ($vec_op)(_mm256_loadu_pd(a.add(i)), _mm256_loadu_pd(b.add(i)));
                if check_finite {
                    f0 = _mm256_or_pd(f0, _mm256_cmp_pd(_mm256_andnot_pd(sign, r0), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(o.add(i), r0);
                i += 4;
            }
            let mut bad_s = false;
            while i < n {
                let r = ($sc_op)(*a.add(i), *b.add(i));
                if check_finite && !r.is_finite() {
                    bad_s = true;
                }
                o.add(i).write(r);
                i += 1;
            }
            check_finite && (bad_s || _mm256_movemask_pd(_mm256_or_pd(_mm256_or_pd(f0, f1), _mm256_or_pd(f2, f3))) != 0)
        }};
    }
    match op {
        ArithOp::Add => run_loop!(|x, y| _mm256_add_pd(x, y), |x: f64, y: f64| x + y),
        ArithOp::Sub => run_loop!(|x, y| _mm256_sub_pd(x, y), |x: f64, y: f64| x - y),
        ArithOp::Mul => run_loop!(|x, y| _mm256_mul_pd(x, y), |x: f64, y: f64| x * y),
        ArithOp::Div => run_loop!(|x, y| _mm256_div_pd(x, y), |x: f64, y: f64| x / y),
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn arith_contig_f32_avx2(op: ArithOp, o: *mut f32, a: *const f32, b: *const f32, n: usize, check_finite: bool) -> bool {
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let (mut f0, mut f1, mut f2, mut f3) = (
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
    );
    macro_rules! run_loop {
        ($vec_op:expr, $sc_op:expr) => {{
            let mut i = 0;
            while i + 32 <= n {
                let r0 = ($vec_op)(_mm256_loadu_ps(a.add(i)), _mm256_loadu_ps(b.add(i)));
                let r1 = ($vec_op)(_mm256_loadu_ps(a.add(i + 8)), _mm256_loadu_ps(b.add(i + 8)));
                let r2 = ($vec_op)(_mm256_loadu_ps(a.add(i + 16)), _mm256_loadu_ps(b.add(i + 16)));
                let r3 = ($vec_op)(_mm256_loadu_ps(a.add(i + 24)), _mm256_loadu_ps(b.add(i + 24)));
                if check_finite {
                    f0 = _mm256_or_ps(f0, _mm256_cmp_ps(_mm256_andnot_ps(sign, r0), inf, _CMP_NLT_UQ));
                    f1 = _mm256_or_ps(f1, _mm256_cmp_ps(_mm256_andnot_ps(sign, r1), inf, _CMP_NLT_UQ));
                    f2 = _mm256_or_ps(f2, _mm256_cmp_ps(_mm256_andnot_ps(sign, r2), inf, _CMP_NLT_UQ));
                    f3 = _mm256_or_ps(f3, _mm256_cmp_ps(_mm256_andnot_ps(sign, r3), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(o.add(i), r0);
                _mm256_storeu_ps(o.add(i + 8), r1);
                _mm256_storeu_ps(o.add(i + 16), r2);
                _mm256_storeu_ps(o.add(i + 24), r3);
                i += 32;
            }
            while i + 8 <= n {
                let r0 = ($vec_op)(_mm256_loadu_ps(a.add(i)), _mm256_loadu_ps(b.add(i)));
                if check_finite {
                    f0 = _mm256_or_ps(f0, _mm256_cmp_ps(_mm256_andnot_ps(sign, r0), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(o.add(i), r0);
                i += 8;
            }
            let mut bad_s = false;
            while i < n {
                let r = ($sc_op)(*a.add(i), *b.add(i));
                if check_finite && !r.is_finite() {
                    bad_s = true;
                }
                o.add(i).write(r);
                i += 1;
            }
            check_finite && (bad_s || _mm256_movemask_ps(_mm256_or_ps(_mm256_or_ps(f0, f1), _mm256_or_ps(f2, f3))) != 0)
        }};
    }
    match op {
        ArithOp::Add => run_loop!(|x, y| _mm256_add_ps(x, y), |x: f32, y: f32| x + y),
        ArithOp::Sub => run_loop!(|x, y| _mm256_sub_ps(x, y), |x: f32, y: f32| x - y),
        ArithOp::Mul => run_loop!(|x, y| _mm256_mul_ps(x, y), |x: f32, y: f32| x * y),
        ArithOp::Div => run_loop!(|x, y| _mm256_div_ps(x, y), |x: f32, y: f32| x / y),
    }
}

pub(crate) unsafe fn arith_contig_f64_checked(op: ArithOp, o: *mut f64, a: *const f64, b: *const f64, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return arith_contig_f64_avx2(op, o, a, b, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let (x, y) = (*a.add(i), *b.add(i));
        let r = match op {
            ArithOp::Add => x + y,
            ArithOp::Sub => x - y,
            ArithOp::Mul => x * y,
            ArithOp::Div => x / y,
        };
        if check_finite && !r.is_finite() {
            bad = true;
        }
        o.add(i).write(r);
    }
    bad
}

pub(crate) unsafe fn arith_contig_f32_checked(op: ArithOp, o: *mut f32, a: *const f32, b: *const f32, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return arith_contig_f32_avx2(op, o, a, b, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let (x, y) = (*a.add(i), *b.add(i));
        let r = match op {
            ArithOp::Add => x + y,
            ArithOp::Sub => x - y,
            ArithOp::Mul => x * y,
            ArithOp::Div => x / y,
        };
        if check_finite && !r.is_finite() {
            bad = true;
        }
        o.add(i).write(r);
    }
    bad
}

// ---------------------------------------------------------------- sqrt (4-YMM AVX2 + fused finite)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn sqrt_f32_avx2(o: *mut f32, a: *const f32, n: usize, check_finite: bool) -> bool {
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let (mut b0, mut b1) = (_mm256_setzero_ps(), _mm256_setzero_ps());
    let mut i = 0;
    while i + 16 <= n {
        let r0 = _mm256_sqrt_ps(_mm256_loadu_ps(a.add(i)));
        let r1 = _mm256_sqrt_ps(_mm256_loadu_ps(a.add(i + 8)));
        if check_finite {
            b0 = _mm256_or_ps(b0, _mm256_cmp_ps(_mm256_andnot_ps(sign, r0), inf, _CMP_NLT_UQ));
            b1 = _mm256_or_ps(b1, _mm256_cmp_ps(_mm256_andnot_ps(sign, r1), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_ps(o.add(i), r0);
        _mm256_storeu_ps(o.add(i + 8), r1);
        i += 16;
    }
    while i + 8 <= n {
        let r0 = _mm256_sqrt_ps(_mm256_loadu_ps(a.add(i)));
        if check_finite {
            b0 = _mm256_or_ps(b0, _mm256_cmp_ps(_mm256_andnot_ps(sign, r0), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_ps(o.add(i), r0);
        i += 8;
    }
    let mut bad_s = false;
    while i < n {
        let r = (*a.add(i)).sqrt();
        if check_finite && !r.is_finite() {
            bad_s = true;
        }
        o.add(i).write(r);
        i += 1;
    }
    check_finite && (bad_s || _mm256_movemask_ps(_mm256_or_ps(b0, b1)) != 0)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn sqrt_f64_avx2(o: *mut f64, a: *const f64, n: usize, check_finite: bool) -> bool {
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let (mut b0, mut b1) = (_mm256_setzero_pd(), _mm256_setzero_pd());
    let mut i = 0;
    while i + 8 <= n {
        let r0 = _mm256_sqrt_pd(_mm256_loadu_pd(a.add(i)));
        let r1 = _mm256_sqrt_pd(_mm256_loadu_pd(a.add(i + 4)));
        if check_finite {
            b0 = _mm256_or_pd(b0, _mm256_cmp_pd(_mm256_andnot_pd(sign, r0), inf, _CMP_NLT_UQ));
            b1 = _mm256_or_pd(b1, _mm256_cmp_pd(_mm256_andnot_pd(sign, r1), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_pd(o.add(i), r0);
        _mm256_storeu_pd(o.add(i + 4), r1);
        i += 8;
    }
    while i + 4 <= n {
        let r0 = _mm256_sqrt_pd(_mm256_loadu_pd(a.add(i)));
        if check_finite {
            b0 = _mm256_or_pd(b0, _mm256_cmp_pd(_mm256_andnot_pd(sign, r0), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_pd(o.add(i), r0);
        i += 4;
    }
    let mut bad_s = false;
    while i < n {
        let r = (*a.add(i)).sqrt();
        if check_finite && !r.is_finite() {
            bad_s = true;
        }
        o.add(i).write(r);
        i += 1;
    }
    check_finite && (bad_s || _mm256_movemask_pd(_mm256_or_pd(b0, b1)) != 0)
}

pub(crate) unsafe fn sqrt_f32_checked(o: *mut f32, a: *const f32, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return sqrt_f32_avx2(o, a, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let r = (*a.add(i)).sqrt();
        if check_finite && !r.is_finite() {
            bad = true;
        }
        o.add(i).write(r);
    }
    bad
}

pub(crate) unsafe fn sqrt_f64_checked(o: *mut f64, a: *const f64, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return sqrt_f64_avx2(o, a, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let r = (*a.add(i)).sqrt();
        if check_finite && !r.is_finite() {
            bad = true;
        }
        o.add(i).write(r);
    }
    bad
}

// ---------------------------------------------------------------- pow (AVX2 fast paths + exp(y*log(x)))

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn pow_scalar_f32_avx2(o: *mut f32, a: *const f32, n: usize, s: f32, check_finite: bool) -> bool {
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let zero = _mm256_setzero_ps();
    let one = _mm256_set1_ps(1.0);
    let mut bad_v = _mm256_setzero_ps();
    let mut bad_s = false;
    let mut i = 0;

    if s == 0.0 {
        while i + 8 <= n {
            _mm256_storeu_ps(o.add(i), one);
            i += 8;
        }
        while i < n {
            o.add(i).write(1.0);
            i += 1;
        }
        return false;
    }
    if s == 1.0 {
        while i + 8 <= n {
            let v = _mm256_loadu_ps(a.add(i));
            if check_finite {
                bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, v), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_ps(o.add(i), v);
            i += 8;
        }
        while i < n {
            let v = *a.add(i);
            if check_finite && !v.is_finite() { bad_s = true; }
            o.add(i).write(v);
            i += 1;
        }
        return check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0);
    }
    if s == 2.0 {
        while i + 8 <= n {
            let v = _mm256_loadu_ps(a.add(i));
            let r = _mm256_mul_ps(v, v);
            if check_finite {
                bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, r), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_ps(o.add(i), r);
            i += 8;
        }
        while i < n {
            let v = *a.add(i);
            let r = v * v;
            if check_finite && !r.is_finite() { bad_s = true; }
            o.add(i).write(r);
            i += 1;
        }
        return check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0);
    }
    if s == 3.0 {
        while i + 8 <= n {
            let v = _mm256_loadu_ps(a.add(i));
            let r = _mm256_mul_ps(_mm256_mul_ps(v, v), v);
            if check_finite {
                bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, r), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_ps(o.add(i), r);
            i += 8;
        }
        while i < n {
            let v = *a.add(i);
            let r = v * v * v;
            if check_finite && !r.is_finite() { bad_s = true; }
            o.add(i).write(r);
            i += 1;
        }
        return check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0);
    }
    if s == -1.0 {
        return if check_finite {
            arith_scalar_f32_avx2::<true>(ArithOp::Div, o, a, n, 1.0, true)
        } else {
            arith_scalar_f32_avx2::<false>(ArithOp::Div, o, a, n, 1.0, true)
        };
    }
    if s == 0.5 || s == -0.5 {
        let neg_half = s < 0.0;
        while i + 8 <= n {
            let v = _mm256_loadu_ps(a.add(i));
            // Exact for positive finite inputs; fallback for <= 0 or non-finite.
            let ok = _mm256_and_ps(
                _mm256_cmp_ps(v, zero, _CMP_GT_OQ),
                _mm256_cmp_ps(v, inf, _CMP_LT_OQ),
            );
            if _mm256_movemask_ps(ok) == 0xFF {
                let mut r = _mm256_sqrt_ps(v);
                if neg_half {
                    r = _mm256_div_ps(one, r);
                }
                if check_finite {
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, r), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(o.add(i), r);
            } else {
                for k in 0..8 {
                    let r = (*a.add(i + k)).powf(s);
                    if check_finite && !r.is_finite() { bad_s = true; }
                    o.add(i + k).write(r);
                }
            }
            i += 8;
        }
        while i < n {
            let r = (*a.add(i)).powf(s);
            if check_finite && !r.is_finite() { bad_s = true; }
            o.add(i).write(r);
            i += 1;
        }
        return check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0);
    }
    // General s: AVX2 exp(s * log(x)) for finite positive x, exact scalar fallback otherwise.
    if s.is_finite() {
        let sv = _mm256_set1_ps(s);
        while i + 8 <= n {
            let v = _mm256_loadu_ps(a.add(i));
            let ok = _mm256_and_ps(
                _mm256_cmp_ps(v, zero, _CMP_GT_OQ),
                _mm256_cmp_ps(v, inf, _CMP_LT_OQ),
            );
            if _mm256_movemask_ps(ok) == 0xFF {
                let r = exp_ps(_mm256_mul_ps(sv, log_ps(v)));
                if check_finite {
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, r), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(o.add(i), r);
            } else {
                for k in 0..8 {
                    let r = (*a.add(i + k)).powf(s);
                    if check_finite && !r.is_finite() { bad_s = true; }
                    o.add(i + k).write(r);
                }
            }
            i += 8;
        }
    }
    while i < n {
        let r = (*a.add(i)).powf(s);
        if check_finite && !r.is_finite() { bad_s = true; }
        o.add(i).write(r);
        i += 1;
    }
    check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn pow_scalar_f64_avx2(o: *mut f64, a: *const f64, n: usize, s: f64, check_finite: bool) -> bool {
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let zero = _mm256_setzero_pd();
    let one = _mm256_set1_pd(1.0);
    let mut bad_v = _mm256_setzero_pd();
    let mut bad_s = false;
    let mut i = 0;

    if s == 0.0 {
        while i + 4 <= n {
            _mm256_storeu_pd(o.add(i), one);
            i += 4;
        }
        while i < n {
            o.add(i).write(1.0);
            i += 1;
        }
        return false;
    }
    if s == 1.0 {
        while i + 4 <= n {
            let v = _mm256_loadu_pd(a.add(i));
            if check_finite {
                bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, v), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_pd(o.add(i), v);
            i += 4;
        }
        while i < n {
            let v = *a.add(i);
            if check_finite && !v.is_finite() { bad_s = true; }
            o.add(i).write(v);
            i += 1;
        }
        return check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0);
    }
    if s == 2.0 {
        while i + 4 <= n {
            let v = _mm256_loadu_pd(a.add(i));
            let r = _mm256_mul_pd(v, v);
            if check_finite {
                bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, r), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_pd(o.add(i), r);
            i += 4;
        }
        while i < n {
            let v = *a.add(i);
            let r = v * v;
            if check_finite && !r.is_finite() { bad_s = true; }
            o.add(i).write(r);
            i += 1;
        }
        return check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0);
    }
    if s == 3.0 {
        while i + 4 <= n {
            let v = _mm256_loadu_pd(a.add(i));
            let r = _mm256_mul_pd(_mm256_mul_pd(v, v), v);
            if check_finite {
                bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, r), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_pd(o.add(i), r);
            i += 4;
        }
        while i < n {
            let v = *a.add(i);
            let r = v * v * v;
            if check_finite && !r.is_finite() { bad_s = true; }
            o.add(i).write(r);
            i += 1;
        }
        return check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0);
    }
    if s == -1.0 {
        return if check_finite {
            arith_scalar_f64_avx2::<true>(ArithOp::Div, o, a, n, 1.0, true)
        } else {
            arith_scalar_f64_avx2::<false>(ArithOp::Div, o, a, n, 1.0, true)
        };
    }
    if s == 0.5 || s == -0.5 {
        let neg_half = s < 0.0;
        while i + 4 <= n {
            let v = _mm256_loadu_pd(a.add(i));
            let ok = _mm256_and_pd(
                _mm256_cmp_pd(v, zero, _CMP_GT_OQ),
                _mm256_cmp_pd(v, inf, _CMP_LT_OQ),
            );
            if _mm256_movemask_pd(ok) == 0xF {
                let mut r = _mm256_sqrt_pd(v);
                if neg_half {
                    r = _mm256_div_pd(one, r);
                }
                if check_finite {
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, r), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(o.add(i), r);
            } else {
                for k in 0..4 {
                    let r = (*a.add(i + k)).powf(s);
                    if check_finite && !r.is_finite() { bad_s = true; }
                    o.add(i + k).write(r);
                }
            }
            i += 4;
        }
        while i < n {
            let r = (*a.add(i)).powf(s);
            if check_finite && !r.is_finite() { bad_s = true; }
            o.add(i).write(r);
            i += 1;
        }
        return check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0);
    }
    if s.is_finite() {
        let sv = _mm256_set1_pd(s);
        while i + 4 <= n {
            let v = _mm256_loadu_pd(a.add(i));
            let ok = _mm256_and_pd(
                _mm256_cmp_pd(v, zero, _CMP_GT_OQ),
                _mm256_cmp_pd(v, inf, _CMP_LT_OQ),
            );
            if _mm256_movemask_pd(ok) == 0xF {
                let r = exp_pd(_mm256_mul_pd(sv, log_pd(v)));
                if check_finite {
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, r), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(o.add(i), r);
            } else {
                for k in 0..4 {
                    let r = (*a.add(i + k)).powf(s);
                    if check_finite && !r.is_finite() { bad_s = true; }
                    o.add(i + k).write(r);
                }
            }
            i += 4;
        }
    }
    while i < n {
        let r = (*a.add(i)).powf(s);
        if check_finite && !r.is_finite() { bad_s = true; }
        o.add(i).write(r);
        i += 1;
    }
    check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn pow_contig_f32_avx2(o: *mut f32, a: *const f32, b: *const f32, n: usize, check_finite: bool) -> bool {
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let zero = _mm256_setzero_ps();
    let mut bad_v = _mm256_setzero_ps();
    let mut bad_s = false;
    let mut i = 0;
    while i + 8 <= n {
        let va = _mm256_loadu_ps(a.add(i));
        let vb = _mm256_loadu_ps(b.add(i));
        let a_ok = _mm256_and_ps(_mm256_cmp_ps(va, zero, _CMP_GT_OQ), _mm256_cmp_ps(va, inf, _CMP_LT_OQ));
        let b_ok = _mm256_cmp_ps(_mm256_andnot_ps(sign, vb), inf, _CMP_LT_OQ);
        if _mm256_movemask_ps(_mm256_and_ps(a_ok, b_ok)) == 0xFF {
            let r = exp_ps(_mm256_mul_ps(vb, log_ps(va)));
            if check_finite {
                bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, r), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_ps(o.add(i), r);
        } else {
            for k in 0..8 {
                let r = (*a.add(i + k)).powf(*b.add(i + k));
                if check_finite && !r.is_finite() { bad_s = true; }
                o.add(i + k).write(r);
            }
        }
        i += 8;
    }
    while i < n {
        let r = (*a.add(i)).powf(*b.add(i));
        if check_finite && !r.is_finite() { bad_s = true; }
        o.add(i).write(r);
        i += 1;
    }
    check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn pow_contig_f64_avx2(o: *mut f64, a: *const f64, b: *const f64, n: usize, check_finite: bool) -> bool {
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let zero = _mm256_setzero_pd();
    let mut bad_v = _mm256_setzero_pd();
    let mut bad_s = false;
    let mut i = 0;
    while i + 4 <= n {
        let va = _mm256_loadu_pd(a.add(i));
        let vb = _mm256_loadu_pd(b.add(i));
        let a_ok = _mm256_and_pd(_mm256_cmp_pd(va, zero, _CMP_GT_OQ), _mm256_cmp_pd(va, inf, _CMP_LT_OQ));
        let b_ok = _mm256_cmp_pd(_mm256_andnot_pd(sign, vb), inf, _CMP_LT_OQ);
        if _mm256_movemask_pd(_mm256_and_pd(a_ok, b_ok)) == 0xF {
            let r = exp_pd(_mm256_mul_pd(vb, log_pd(va)));
            if check_finite {
                bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, r), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_pd(o.add(i), r);
        } else {
            for k in 0..4 {
                let r = (*a.add(i + k)).powf(*b.add(i + k));
                if check_finite && !r.is_finite() { bad_s = true; }
                o.add(i + k).write(r);
            }
        }
        i += 4;
    }
    while i < n {
        let r = (*a.add(i)).powf(*b.add(i));
        if check_finite && !r.is_finite() { bad_s = true; }
        o.add(i).write(r);
        i += 1;
    }
    check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0)
}

pub(crate) unsafe fn pow_scalar_f32_checked(o: *mut f32, a: *const f32, n: usize, s: f32, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return pow_scalar_f32_avx2(o, a, n, s, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let r = (*a.add(i)).powf(s);
        if check_finite && !r.is_finite() { bad = true; }
        o.add(i).write(r);
    }
    bad
}

pub(crate) unsafe fn pow_scalar_f64_checked(o: *mut f64, a: *const f64, n: usize, s: f64, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return pow_scalar_f64_avx2(o, a, n, s, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let r = (*a.add(i)).powf(s);
        if check_finite && !r.is_finite() { bad = true; }
        o.add(i).write(r);
    }
    bad
}

pub(crate) unsafe fn pow_contig_f32_checked(o: *mut f32, a: *const f32, b: *const f32, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return pow_contig_f32_avx2(o, a, b, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let r = (*a.add(i)).powf(*b.add(i));
        if check_finite && !r.is_finite() { bad = true; }
        o.add(i).write(r);
    }
    bad
}

pub(crate) unsafe fn pow_contig_f64_checked(o: *mut f64, a: *const f64, b: *const f64, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return pow_contig_f64_avx2(o, a, b, n, check_finite);
    }
    let mut bad = false;
    for i in 0..n {
        let r = (*a.add(i)).powf(*b.add(i));
        if check_finite && !r.is_finite() { bad = true; }
        o.add(i).write(r);
    }
    bad
}

// ---------------------------------------------------------------- gelu (f64 AVX2, fdlibm accuracy)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::excessive_precision)]
unsafe fn erf_pd_avx2(x: __m256d) -> __m256d {
    const ERX: f64 = 8.45062911510467529297e-01;
    const PP: [f64; 5] = [1.28379167095512558561e-01, -3.25042107247001499370e-01, -2.84817495755985104766e-02, -5.77027029648944159157e-03, -2.37630166566501626084e-05];
    const QQ: [f64; 5] = [3.97917223959155352819e-01, 6.50222499887672944485e-02, 5.08130628187576562776e-03, 1.32494738004321644526e-04, -3.96022827877536812320e-06];
    const PA: [f64; 7] = [-2.36211856075265944077e-03, 4.14856118683748331666e-01, -3.72207876035701323847e-01, 3.18346619901161753674e-01, -1.10894694282396677476e-01, 3.54783043256182359371e-02, -2.16637559486879084300e-03];
    const QA: [f64; 6] = [1.06420880400844228286e-01, 5.40397917702171048937e-01, 7.18286544141962662868e-02, 1.26171219808761642112e-01, 1.36370839120290507362e-02, 1.19844998467991074170e-02];
    const RA: [f64; 8] = [-9.86494403484714822705e-03, -6.93858572707181764372e-01, -1.05586262253232909814e+01, -6.23753324503260060396e+01, -1.62396669462573470355e+02, -1.84605092906711035994e+02, -8.12874355063065934246e+01, -9.81432934416914548592e+00];
    const SA: [f64; 8] = [1.96512716674392571292e+01, 1.37657754143519042600e+02, 4.34565877475229228821e+02, 6.45387271733267880336e+02, 4.29008140027567833386e+02, 1.08635005541779435134e+02, 6.57024977031928170135e+00, -6.04244152148580987438e-02];
    const RB: [f64; 7] = [-9.86494292470009928597e-03, -7.99283237680523006574e-01, -1.77579549177547519889e+01, -1.60636384855821916062e+02, -6.37566443368389627722e+02, -1.02509513161107724954e+03, -4.83519191608651397019e+02];
    const SB: [f64; 7] = [3.03380607434824582924e+01, 3.25792512996573918826e+02, 1.53672958608443695994e+03, 3.19985821950859553908e+03, 2.55305040643316442583e+03, 4.74528541206955367215e+02, -2.24409524465858183362e+01];

    let sign_mask = _mm256_set1_pd(-0.0);
    let sign = _mm256_and_pd(x, sign_mask);
    let ax = _mm256_andnot_pd(sign_mask, x);
    let one = _mm256_set1_pd(1.0);

    // Region 1: |x| < 0.84375
    let z = _mm256_mul_pd(ax, ax);
    let mut r1 = _mm256_set1_pd(PP[4]);
    r1 = _mm256_fmadd_pd(r1, z, _mm256_set1_pd(PP[3]));
    r1 = _mm256_fmadd_pd(r1, z, _mm256_set1_pd(PP[2]));
    r1 = _mm256_fmadd_pd(r1, z, _mm256_set1_pd(PP[1]));
    r1 = _mm256_fmadd_pd(r1, z, _mm256_set1_pd(PP[0]));
    let mut s1 = _mm256_set1_pd(QQ[4]);
    s1 = _mm256_fmadd_pd(s1, z, _mm256_set1_pd(QQ[3]));
    s1 = _mm256_fmadd_pd(s1, z, _mm256_set1_pd(QQ[2]));
    s1 = _mm256_fmadd_pd(s1, z, _mm256_set1_pd(QQ[1]));
    s1 = _mm256_fmadd_pd(s1, z, _mm256_set1_pd(QQ[0]));
    s1 = _mm256_fmadd_pd(s1, z, one);
    let y1 = _mm256_fmadd_pd(ax, _mm256_div_pd(r1, s1), ax);

    let lt_084 = _mm256_cmp_pd(ax, _mm256_set1_pd(0.84375), _CMP_LT_OQ);
    let mut mag = y1;
    if _mm256_movemask_pd(lt_084) != 0xF {
        // Region 2: 0.84375 <= |x| < 1.25
        let sm = _mm256_sub_pd(ax, one);
        let mut p2 = _mm256_set1_pd(PA[6]);
        p2 = _mm256_fmadd_pd(p2, sm, _mm256_set1_pd(PA[5]));
        p2 = _mm256_fmadd_pd(p2, sm, _mm256_set1_pd(PA[4]));
        p2 = _mm256_fmadd_pd(p2, sm, _mm256_set1_pd(PA[3]));
        p2 = _mm256_fmadd_pd(p2, sm, _mm256_set1_pd(PA[2]));
        p2 = _mm256_fmadd_pd(p2, sm, _mm256_set1_pd(PA[1]));
        p2 = _mm256_fmadd_pd(p2, sm, _mm256_set1_pd(PA[0]));
        let mut q2 = _mm256_set1_pd(QA[5]);
        q2 = _mm256_fmadd_pd(q2, sm, _mm256_set1_pd(QA[4]));
        q2 = _mm256_fmadd_pd(q2, sm, _mm256_set1_pd(QA[3]));
        q2 = _mm256_fmadd_pd(q2, sm, _mm256_set1_pd(QA[2]));
        q2 = _mm256_fmadd_pd(q2, sm, _mm256_set1_pd(QA[1]));
        q2 = _mm256_fmadd_pd(q2, sm, _mm256_set1_pd(QA[0]));
        q2 = _mm256_fmadd_pd(q2, sm, one);
        let y2 = _mm256_add_pd(_mm256_set1_pd(ERX), _mm256_div_pd(p2, q2));
        mag = _mm256_blendv_pd(y2, mag, lt_084);

        let lt_125 = _mm256_cmp_pd(ax, _mm256_set1_pd(1.25), _CMP_LT_OQ);
        if _mm256_movemask_pd(lt_125) != 0xF {
            // Region 3: 1.25 <= |x| < 6.0
            let ax_safe = _mm256_max_pd(ax, _mm256_set1_pd(1.25));
            let s = _mm256_div_pd(one, _mm256_mul_pd(ax_safe, ax_safe));
            let mut ra = _mm256_set1_pd(RA[7]);
            ra = _mm256_fmadd_pd(ra, s, _mm256_set1_pd(RA[6]));
            ra = _mm256_fmadd_pd(ra, s, _mm256_set1_pd(RA[5]));
            ra = _mm256_fmadd_pd(ra, s, _mm256_set1_pd(RA[4]));
            ra = _mm256_fmadd_pd(ra, s, _mm256_set1_pd(RA[3]));
            ra = _mm256_fmadd_pd(ra, s, _mm256_set1_pd(RA[2]));
            ra = _mm256_fmadd_pd(ra, s, _mm256_set1_pd(RA[1]));
            ra = _mm256_fmadd_pd(ra, s, _mm256_set1_pd(RA[0]));
            let mut sa = _mm256_set1_pd(SA[7]);
            sa = _mm256_fmadd_pd(sa, s, _mm256_set1_pd(SA[6]));
            sa = _mm256_fmadd_pd(sa, s, _mm256_set1_pd(SA[5]));
            sa = _mm256_fmadd_pd(sa, s, _mm256_set1_pd(SA[4]));
            sa = _mm256_fmadd_pd(sa, s, _mm256_set1_pd(SA[3]));
            sa = _mm256_fmadd_pd(sa, s, _mm256_set1_pd(SA[2]));
            sa = _mm256_fmadd_pd(sa, s, _mm256_set1_pd(SA[1]));
            sa = _mm256_fmadd_pd(sa, s, _mm256_set1_pd(SA[0]));
            sa = _mm256_fmadd_pd(sa, s, one);

            let mut rb = _mm256_set1_pd(RB[6]);
            rb = _mm256_fmadd_pd(rb, s, _mm256_set1_pd(RB[5]));
            rb = _mm256_fmadd_pd(rb, s, _mm256_set1_pd(RB[4]));
            rb = _mm256_fmadd_pd(rb, s, _mm256_set1_pd(RB[3]));
            rb = _mm256_fmadd_pd(rb, s, _mm256_set1_pd(RB[2]));
            rb = _mm256_fmadd_pd(rb, s, _mm256_set1_pd(RB[1]));
            rb = _mm256_fmadd_pd(rb, s, _mm256_set1_pd(RB[0]));
            let mut sb = _mm256_set1_pd(SB[6]);
            sb = _mm256_fmadd_pd(sb, s, _mm256_set1_pd(SB[5]));
            sb = _mm256_fmadd_pd(sb, s, _mm256_set1_pd(SB[4]));
            sb = _mm256_fmadd_pd(sb, s, _mm256_set1_pd(SB[3]));
            sb = _mm256_fmadd_pd(sb, s, _mm256_set1_pd(SB[2]));
            sb = _mm256_fmadd_pd(sb, s, _mm256_set1_pd(SB[1]));
            sb = _mm256_fmadd_pd(sb, s, _mm256_set1_pd(SB[0]));
            sb = _mm256_fmadd_pd(sb, s, one);

            let lt_285 = _mm256_cmp_pd(ax_safe, _mm256_set1_pd(1.0 / 0.35), _CMP_LT_OQ);
            let r_rat = _mm256_div_pd(_mm256_blendv_pd(rb, ra, lt_285), _mm256_blendv_pd(sb, sa, lt_285));
            // Split ax into high 21 bits `z_hi` + tail to preserve full f64 accuracy in exp(-ax^2).
            let z_hi = _mm256_castsi256_pd(_mm256_and_si256(
                _mm256_castpd_si256(ax_safe),
                _mm256_set1_epi64x(0xffff_ffff_0000_0000u64 as i64),
            ));
            let e1 = exp_pd(_mm256_fnmadd_pd(z_hi, z_hi, _mm256_set1_pd(-0.5625)));
            let e2 = exp_pd(_mm256_fmadd_pd(_mm256_sub_pd(z_hi, ax_safe), _mm256_add_pd(z_hi, ax_safe), r_rat));
            let y3 = _mm256_sub_pd(one, _mm256_div_pd(_mm256_mul_pd(e1, e2), ax_safe));
            let ge_6 = _mm256_cmp_pd(ax, _mm256_set1_pd(6.0), _CMP_GE_OQ);
            let y34 = _mm256_blendv_pd(y3, one, ge_6);
            mag = _mm256_blendv_pd(y34, mag, lt_125);
        }
    }
    let out = _mm256_or_pd(mag, sign);
    let nan = _mm256_cmp_pd(x, x, _CMP_UNORD_Q);
    _mm256_blendv_pd(out, x, nan)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gelu_f64_avx2_checked<const CHECK: bool>(x: *const f64, out: *mut f64, n: usize) -> bool {
    let inv_sqrt2 = _mm256_set1_pd(std::f64::consts::FRAC_1_SQRT_2);
    let half = _mm256_set1_pd(0.5);
    let one = _mm256_set1_pd(1.0);
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let mut bad_v = _mm256_setzero_pd();
    let mut bad_s = false;
    let mut i = 0;
    while i + 4 <= n {
        let xv = _mm256_loadu_pd(x.add(i));
        let e = erf_pd_avx2(_mm256_mul_pd(xv, inv_sqrt2));
        let y = _mm256_mul_pd(_mm256_mul_pd(half, xv), _mm256_add_pd(one, e));
        let nan = _mm256_cmp_pd(xv, xv, _CMP_UNORD_Q);
        let r = _mm256_blendv_pd(y, xv, nan);
        if CHECK {
            bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, r), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_pd(out.add(i), r);
        i += 4;
    }
    while i < n {
        let v = *x.add(i);
        let r = 0.5 * v * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2));
        if CHECK && !r.is_finite() {
            bad_s = true;
        }
        out.add(i).write(r);
        i += 1;
    }
    CHECK && (bad_s || _mm256_movemask_pd(bad_v) != 0)
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gelu_f64_avx2_ptr(x: *const f64, out: *mut f64, n: usize) {
    let _ = gelu_f64_avx2_checked::<false>(x, out, n);
}
#[cfg(target_arch = "x86_64")]
unsafe fn gelu_f64_avx2(x: &[f64], out: &mut [f64]) {
    gelu_f64_avx2_ptr(x.as_ptr(), out.as_mut_ptr(), x.len().min(out.len()))
}

fn gelu_f64_scalar(x: &[f64], out: &mut [f64]) {
    for (o, &v) in out.iter_mut().zip(x) {
        *o = 0.5 * v * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2));
    }
}

pub(crate) fn gelu_f64(x: &[f64], out: &mut [f64]) {
    dispatch!(gelu_f64_scalar, gelu_f64_avx2, (x, out))
}
pub(crate) unsafe fn gelu_f64_checked_ptr(x: *const f64, out: *mut f64, n: usize, check_finite: bool) -> bool {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return if check_finite {
            gelu_f64_avx2_checked::<true>(x, out, n)
        } else {
            gelu_f64_avx2_checked::<false>(x, out, n)
        };
    }
    let mut bad = false;
    for i in 0..n {
        let v = *x.add(i);
        let r = 0.5 * v * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2));
        if check_finite && !r.is_finite() {
            bad = true;
        }
        out.add(i).write(r);
    }
    bad
}

/// Fused AVX2 layer_norm row: computes `mean`, `inv_std`, writes `out[j] = ((x[j] - mean) * inv_std) * w + b`
/// (and optionally `norm_out[j] = (x[j] - mean) * inv_std`), returning `(inv_std, any_nonfinite)`.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn layer_norm_row_f32_avx2(
    x: *const f32,
    w: Option<*const f32>,
    b: Option<*const f32>,
    out: *mut f32,
    norm_out: Option<*mut f32>,
    n: usize,
    eps: f32,
    check_finite: bool,
) -> (f32, bool) {
    // Pass 1: shifted mean `x0 + sum(x - x0) / n` (prevents overflow on large equal offsets).
    let x0 = *x;
    let x0v = _mm256_set1_ps(x0);
    let (mut s0, mut s1, mut s2, mut s3) = (
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
    );
    let mut i = 0;
    while i + 32 <= n {
        s0 = _mm256_add_ps(s0, _mm256_sub_ps(_mm256_loadu_ps(x.add(i)), x0v));
        s1 = _mm256_add_ps(s1, _mm256_sub_ps(_mm256_loadu_ps(x.add(i + 8)), x0v));
        s2 = _mm256_add_ps(s2, _mm256_sub_ps(_mm256_loadu_ps(x.add(i + 16)), x0v));
        s3 = _mm256_add_ps(s3, _mm256_sub_ps(_mm256_loadu_ps(x.add(i + 24)), x0v));
        i += 32;
    }
    while i + 8 <= n {
        s0 = _mm256_add_ps(s0, _mm256_sub_ps(_mm256_loadu_ps(x.add(i)), x0v));
        i += 8;
    }
    let mut sum = hsum_ps(_mm256_add_ps(_mm256_add_ps(s0, s1), _mm256_add_ps(s2, s3)));
    while i < n {
        sum += *x.add(i) - x0;
        i += 1;
    }
    let mean = (x0 as f64 + sum as f64 / n as f64) as f32;
    let mv = _mm256_set1_ps(mean);

    // Pass 2: centered variance sum((x - mean)^2).
    let (mut v0, mut v1, mut v2, mut v3) = (
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
        _mm256_setzero_ps(),
    );
    i = 0;
    while i + 32 <= n {
        let d0 = _mm256_sub_ps(_mm256_loadu_ps(x.add(i)), mv);
        let d1 = _mm256_sub_ps(_mm256_loadu_ps(x.add(i + 8)), mv);
        let d2 = _mm256_sub_ps(_mm256_loadu_ps(x.add(i + 16)), mv);
        let d3 = _mm256_sub_ps(_mm256_loadu_ps(x.add(i + 24)), mv);
        v0 = _mm256_fmadd_ps(d0, d0, v0);
        v1 = _mm256_fmadd_ps(d1, d1, v1);
        v2 = _mm256_fmadd_ps(d2, d2, v2);
        v3 = _mm256_fmadd_ps(d3, d3, v3);
        i += 32;
    }
    while i + 8 <= n {
        let d0 = _mm256_sub_ps(_mm256_loadu_ps(x.add(i)), mv);
        v0 = _mm256_fmadd_ps(d0, d0, v0);
        i += 8;
    }
    let mut var_sum = hsum_ps(_mm256_add_ps(_mm256_add_ps(v0, v1), _mm256_add_ps(v2, v3)));
    while i < n {
        let d = *x.add(i) - mean;
        var_sum += d * d;
        i += 1;
    }
    let inv_std = 1.0f32 / (var_sum / n as f32 + eps).sqrt();
    let isv = _mm256_set1_ps(inv_std);
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let mut bad_v = _mm256_setzero_ps();
    let mut bad_s = check_finite && (!var_sum.is_finite() || !inv_std.is_finite());

    // Pass 3: normalize + affine + in-register finite check.
    i = 0;
    while i + 8 <= n {
        let nm = _mm256_mul_ps(_mm256_sub_ps(_mm256_loadu_ps(x.add(i)), mv), isv);
        if let Some(np) = norm_out {
            _mm256_storeu_ps(np.add(i), nm);
        }
        let y = match (w, b) {
            (Some(wp), Some(bp)) => _mm256_fmadd_ps(nm, _mm256_loadu_ps(wp.add(i)), _mm256_loadu_ps(bp.add(i))),
            (Some(wp), None) => _mm256_mul_ps(nm, _mm256_loadu_ps(wp.add(i))),
            (None, Some(bp)) => _mm256_add_ps(nm, _mm256_loadu_ps(bp.add(i))),
            (None, None) => nm,
        };
        if check_finite {
            bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, y), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_ps(out.add(i), y);
        i += 8;
    }
    while i < n {
        let nm = (*x.add(i) - mean) * inv_std;
        if let Some(np) = norm_out {
            np.add(i).write(nm);
        }
        let mut y = nm;
        if let Some(wp) = w {
            y *= *wp.add(i);
        }
        if let Some(bp) = b {
            y += *bp.add(i);
        }
        if check_finite && !y.is_finite() {
            bad_s = true;
        }
        out.add(i).write(y);
        i += 1;
    }
    let bad = check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0);
    (inv_std, bad)
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn layer_norm_row_f64_avx2(
    x: *const f64,
    w: Option<*const f64>,
    b: Option<*const f64>,
    out: *mut f64,
    norm_out: Option<*mut f64>,
    n: usize,
    eps: f64,
    check_finite: bool,
) -> (f64, bool) {
    let x0 = *x;
    let x0v = _mm256_set1_pd(x0);
    let (mut s0, mut s1, mut s2, mut s3) = (
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
    );
    let mut i = 0;
    while i + 16 <= n {
        s0 = _mm256_add_pd(s0, _mm256_sub_pd(_mm256_loadu_pd(x.add(i)), x0v));
        s1 = _mm256_add_pd(s1, _mm256_sub_pd(_mm256_loadu_pd(x.add(i + 4)), x0v));
        s2 = _mm256_add_pd(s2, _mm256_sub_pd(_mm256_loadu_pd(x.add(i + 8)), x0v));
        s3 = _mm256_add_pd(s3, _mm256_sub_pd(_mm256_loadu_pd(x.add(i + 12)), x0v));
        i += 16;
    }
    while i + 4 <= n {
        s0 = _mm256_add_pd(s0, _mm256_sub_pd(_mm256_loadu_pd(x.add(i)), x0v));
        i += 4;
    }
    let mut sum = hsum_pd(_mm256_add_pd(_mm256_add_pd(s0, s1), _mm256_add_pd(s2, s3)));
    while i < n {
        sum += *x.add(i) - x0;
        i += 1;
    }
    let mean = x0 + sum / n as f64;
    let mv = _mm256_set1_pd(mean);

    let (mut v0, mut v1, mut v2, mut v3) = (
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
        _mm256_setzero_pd(),
    );
    i = 0;
    while i + 16 <= n {
        let d0 = _mm256_sub_pd(_mm256_loadu_pd(x.add(i)), mv);
        let d1 = _mm256_sub_pd(_mm256_loadu_pd(x.add(i + 4)), mv);
        let d2 = _mm256_sub_pd(_mm256_loadu_pd(x.add(i + 8)), mv);
        let d3 = _mm256_sub_pd(_mm256_loadu_pd(x.add(i + 12)), mv);
        v0 = _mm256_fmadd_pd(d0, d0, v0);
        v1 = _mm256_fmadd_pd(d1, d1, v1);
        v2 = _mm256_fmadd_pd(d2, d2, v2);
        v3 = _mm256_fmadd_pd(d3, d3, v3);
        i += 16;
    }
    while i + 4 <= n {
        let d0 = _mm256_sub_pd(_mm256_loadu_pd(x.add(i)), mv);
        v0 = _mm256_fmadd_pd(d0, d0, v0);
        i += 4;
    }
    let mut var_sum = hsum_pd(_mm256_add_pd(_mm256_add_pd(v0, v1), _mm256_add_pd(v2, v3)));
    while i < n {
        let d = *x.add(i) - mean;
        var_sum += d * d;
        i += 1;
    }
    let inv_std = 1.0f64 / (var_sum / n as f64 + eps).sqrt();
    let isv = _mm256_set1_pd(inv_std);
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let mut bad_v = _mm256_setzero_pd();
    let mut bad_s = check_finite && (!var_sum.is_finite() || !inv_std.is_finite());

    i = 0;
    while i + 4 <= n {
        let nm = _mm256_mul_pd(_mm256_sub_pd(_mm256_loadu_pd(x.add(i)), mv), isv);
        if let Some(np) = norm_out {
            _mm256_storeu_pd(np.add(i), nm);
        }
        let y = match (w, b) {
            (Some(wp), Some(bp)) => _mm256_fmadd_pd(nm, _mm256_loadu_pd(wp.add(i)), _mm256_loadu_pd(bp.add(i))),
            (Some(wp), None) => _mm256_mul_pd(nm, _mm256_loadu_pd(wp.add(i))),
            (None, Some(bp)) => _mm256_add_pd(nm, _mm256_loadu_pd(bp.add(i))),
            (None, None) => nm,
        };
        if check_finite {
            bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, y), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_pd(out.add(i), y);
        i += 4;
    }
    while i < n {
        let nm = (*x.add(i) - mean) * inv_std;
        if let Some(np) = norm_out {
            np.add(i).write(nm);
        }
        let mut y = nm;
        if let Some(wp) = w {
            y *= *wp.add(i);
        }
        if let Some(bp) = b {
            y += *bp.add(i);
        }
        if check_finite && !y.is_finite() {
            bad_s = true;
        }
        out.add(i).write(y);
        i += 1;
    }
    let bad = check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0);
    (inv_std, bad)
}

#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn layer_norm_row_f32_checked(
    x: *const f32,
    w: Option<*const f32>,
    b: Option<*const f32>,
    out: *mut f32,
    norm_out: Option<*mut f32>,
    n: usize,
    eps: f32,
    check_finite: bool,
) -> (f32, bool) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return layer_norm_row_f32_avx2(x, w, b, out, norm_out, n, eps, check_finite);
    }
    let x0 = *x;
    let mut sum = 0.0f32;
    for i in 0..n { sum += *x.add(i) - x0; }
    let mean = (x0 as f64 + sum as f64 / n as f64) as f32;
    let mut var_sum = 0.0f32;
    for i in 0..n { let d = *x.add(i) - mean; var_sum += d * d; }
    let inv_std = 1.0f32 / (var_sum / n as f32 + eps).sqrt();
    let mut bad = check_finite && (!var_sum.is_finite() || !inv_std.is_finite());
    for i in 0..n {
        let nm = (*x.add(i) - mean) * inv_std;
        if let Some(np) = norm_out { np.add(i).write(nm); }
        let mut y = nm;
        if let Some(wp) = w { y *= *wp.add(i); }
        if let Some(bp) = b { y += *bp.add(i); }
        if check_finite && !y.is_finite() { bad = true; }
        out.add(i).write(y);
    }
    (inv_std, bad)
}

#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn layer_norm_row_f64_checked(
    x: *const f64,
    w: Option<*const f64>,
    b: Option<*const f64>,
    out: *mut f64,
    norm_out: Option<*mut f64>,
    n: usize,
    eps: f64,
    check_finite: bool,
) -> (f64, bool) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return layer_norm_row_f64_avx2(x, w, b, out, norm_out, n, eps, check_finite);
    }
    let x0 = *x;
    let mut sum = 0.0f64;
    for i in 0..n { sum += *x.add(i) - x0; }
    let mean = x0 + sum / n as f64;
    let mut var_sum = 0.0f64;
    for i in 0..n { let d = *x.add(i) - mean; var_sum += d * d; }
    let inv_std = 1.0f64 / (var_sum / n as f64 + eps).sqrt();
    let mut bad = check_finite && (!var_sum.is_finite() || !inv_std.is_finite());
    for i in 0..n {
        let nm = (*x.add(i) - mean) * inv_std;
        if let Some(np) = norm_out { np.add(i).write(nm); }
        let mut y = nm;
        if let Some(wp) = w { y *= *wp.add(i); }
        if let Some(bp) = b { y += *bp.add(i); }
        if check_finite && !y.is_finite() { bad = true; }
        out.add(i).write(y);
    }
    (inv_std, bad)
}

// ---------------------------------------------------------------- trig & rounding (AVX2 Cody-Waite)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn trig_f32_avx2<const COS: bool>(x: *const f32, out: *mut f32, n: usize) {
    let sign_mask = _mm256_set1_ps(-0.0);
    let max_arg = _mm256_set1_ps(1e5f32);
    let inv_pio2 = _mm256_set1_ps(std::f32::consts::FRAC_2_PI);
    // 3-part Cody-Waite pi/2 for f32.
    let pio2_1 = _mm256_set1_ps(1.570_796_370_506_286_6e+00_f32);
    let pio2_2 = _mm256_set1_ps(-4.371_138_828_673_793e-08_f32);
    let pio2_3 = _mm256_set1_ps(2.425_720_3e-15_f32);
    let one = _mm256_set1_ps(1.0);
    let half = _mm256_set1_ps(-0.5);
    let mut i = 0;
    while i + 8 <= n {
        let xv = _mm256_loadu_ps(x.add(i));
        let ax = _mm256_andnot_ps(sign_mask, xv);
        let ok = _mm256_cmp_ps(ax, max_arg, _CMP_LT_OQ);
        if _mm256_movemask_ps(ok) == 0xFF {
            let kf = _mm256_round_ps(_mm256_mul_ps(xv, inv_pio2), _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC);
            let mut r = _mm256_fnmadd_ps(kf, pio2_1, xv);
            r = _mm256_fnmadd_ps(kf, pio2_2, r);
            r = _mm256_fnmadd_ps(kf, pio2_3, r);
            let r2 = _mm256_mul_ps(r, r);

            // sin(r) ~ r + r^3 * (-1/6 + r^2 * (1/120 + r^2 * (-1/5040 + r^2/362880)))
            let mut sp = _mm256_set1_ps(2.755_731_9e-6_f32);
            sp = _mm256_fmadd_ps(sp, r2, _mm256_set1_ps(-1.984_127e-4_f32));
            sp = _mm256_fmadd_ps(sp, r2, _mm256_set1_ps(8.333_331_5e-3_f32));
            sp = _mm256_fmadd_ps(sp, r2, _mm256_set1_ps(-1.666_666_7e-1_f32));
            sp = _mm256_fmadd_ps(_mm256_mul_ps(r, r2), sp, r);

            // cos(r) ~ 1 - r^2/2 + r^4 * (1/24 + r^2 * (-1/720 + r^2 * (1/40320 - r^2/3628800)))
            let mut cp = _mm256_set1_ps(-2.755_731_4e-7_f32);
            cp = _mm256_fmadd_ps(cp, r2, _mm256_set1_ps(2.480_158_7e-5_f32));
            cp = _mm256_fmadd_ps(cp, r2, _mm256_set1_ps(-1.388_888_9e-3_f32));
            cp = _mm256_fmadd_ps(cp, r2, _mm256_set1_ps(4.166_666_8e-2_f32));
            cp = _mm256_fmadd_ps(_mm256_mul_ps(r2, r2), cp, _mm256_fmadd_ps(half, r2, one));

            let mut q = _mm256_cvtps_epi32(kf);
            if COS {
                q = _mm256_add_epi32(q, _mm256_set1_epi32(1));
            }
            let use_cos = _mm256_castsi256_ps(_mm256_slli_epi32(q, 31));
            let neg_sign = _mm256_castsi256_ps(_mm256_slli_epi32(_mm256_and_si256(q, _mm256_set1_epi32(2)), 30));
            let res = _mm256_xor_ps(_mm256_blendv_ps(sp, cp, use_cos), neg_sign);
            _mm256_storeu_ps(out.add(i), res);
        } else {
            for k in 0..8 {
                let v = *x.add(i + k);
                out.add(i + k).write(if COS { v.cos() } else { v.sin() });
            }
        }
        i += 8;
    }
    while i < n {
        let v = *x.add(i);
        out.add(i).write(if COS { v.cos() } else { v.sin() });
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::excessive_precision)]
unsafe fn trig_f64_avx2<const COS: bool>(x: *const f64, out: *mut f64, n: usize) {
    let sign_mask = _mm256_set1_pd(-0.0);
    let max_arg = _mm256_set1_pd(1e7_f64);
    let inv_pio2 = _mm256_set1_pd(std::f64::consts::FRAC_2_PI);
    // 3-part Cody-Waite pi/2 for f64 (53+53 bits precision).
    let pio2_1 = _mm256_set1_pd(1.57079632673412561417e+00_f64);
    let pio2_2 = _mm256_set1_pd(6.07710050650619224932e-11_f64);
    let pio2_3 = _mm256_set1_pd(-2.02226624879595063154e-21_f64);
    let one = _mm256_set1_pd(1.0);
    let half = _mm256_set1_pd(-0.5);
    let mut i = 0;
    while i + 4 <= n {
        let xv = _mm256_loadu_pd(x.add(i));
        let ax = _mm256_andnot_pd(sign_mask, xv);
        let ok = _mm256_cmp_pd(ax, max_arg, _CMP_LT_OQ);
        if _mm256_movemask_pd(ok) == 0xF {
            let kf = _mm256_round_pd(_mm256_mul_pd(xv, inv_pio2), _MM_FROUND_TO_NEAREST_INT | _MM_FROUND_NO_EXC);
            let mut r = _mm256_fnmadd_pd(kf, pio2_1, xv);
            r = _mm256_fnmadd_pd(kf, pio2_2, r);
            r = _mm256_fnmadd_pd(kf, pio2_3, r);
            let r2 = _mm256_mul_pd(r, r);

            // sin(r) Taylor up to r^15 (error < 1e-16 for |r| <= pi/4)
            let mut sp = _mm256_set1_pd(-7.647163731819816e-13_f64); // -1/15!
            sp = _mm256_fmadd_pd(sp, r2, _mm256_set1_pd(1.6059043836821613e-10_f64)); // 1/13!
            sp = _mm256_fmadd_pd(sp, r2, _mm256_set1_pd(-2.505210838544172e-8_f64)); // -1/11!
            sp = _mm256_fmadd_pd(sp, r2, _mm256_set1_pd(2.7557319223985893e-6_f64)); // 1/9!
            sp = _mm256_fmadd_pd(sp, r2, _mm256_set1_pd(-1.984126984126984e-4_f64)); // -1/7!
            sp = _mm256_fmadd_pd(sp, r2, _mm256_set1_pd(8.333333333333333e-3_f64)); // 1/5!
            sp = _mm256_fmadd_pd(sp, r2, _mm256_set1_pd(-1.6666666666666666e-1_f64)); // -1/3!
            sp = _mm256_fmadd_pd(_mm256_mul_pd(r, r2), sp, r);

            // cos(r) Taylor up to r^14 (error < 1e-16 for |r| <= pi/4)
            let mut cp = _mm256_set1_pd(-1.1470745597729725e-11_f64); // -1/14!
            cp = _mm256_fmadd_pd(cp, r2, _mm256_set1_pd(2.08767569878681e-9_f64)); // 1/12!
            cp = _mm256_fmadd_pd(cp, r2, _mm256_set1_pd(-2.755731922398589e-7_f64)); // -1/10!
            cp = _mm256_fmadd_pd(cp, r2, _mm256_set1_pd(2.48015873015873e-5_f64)); // 1/8!
            cp = _mm256_fmadd_pd(cp, r2, _mm256_set1_pd(-1.388888888888889e-3_f64)); // -1/6!
            cp = _mm256_fmadd_pd(cp, r2, _mm256_set1_pd(4.1666666666666664e-2_f64)); // 1/4!
            cp = _mm256_fmadd_pd(_mm256_mul_pd(r2, r2), cp, _mm256_fmadd_pd(half, r2, one));

            let mut q32 = _mm256_cvtpd_epi32(kf);
            if COS {
                q32 = _mm_add_epi32(q32, _mm_set1_epi32(1));
            }
            let q64 = _mm256_cvtepi32_epi64(q32);
            let use_cos = _mm256_castsi256_pd(_mm256_slli_epi64(q64, 63));
            let neg_sign = _mm256_castsi256_pd(_mm256_slli_epi64(_mm256_and_si256(q64, _mm256_set1_epi64x(2)), 62));
            let res = _mm256_xor_pd(_mm256_blendv_pd(sp, cp, use_cos), neg_sign);
            _mm256_storeu_pd(out.add(i), res);
        } else {
            for k in 0..4 {
                let v = *x.add(i + k);
                out.add(i + k).write(if COS { v.cos() } else { v.sin() });
            }
        }
        i += 4;
    }
    while i < n {
        let v = *x.add(i);
        out.add(i).write(if COS { v.cos() } else { v.sin() });
        i += 1;
    }
}

pub(crate) unsafe fn sin_f32_ptr(x: *const f32, o: *mut f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return trig_f32_avx2::<false>(x, o, n);
    }
    for i in 0..n {
        o.add(i).write((*x.add(i)).sin());
    }
}
pub(crate) unsafe fn cos_f32_ptr(x: *const f32, o: *mut f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return trig_f32_avx2::<true>(x, o, n);
    }
    for i in 0..n {
        o.add(i).write((*x.add(i)).cos());
    }
}
pub(crate) unsafe fn sin_f64_ptr(x: *const f64, o: *mut f64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return trig_f64_avx2::<false>(x, o, n);
    }
    for i in 0..n {
        o.add(i).write((*x.add(i)).sin());
    }
}
pub(crate) unsafe fn cos_f64_ptr(x: *const f64, o: *mut f64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return trig_f64_avx2::<true>(x, o, n);
    }
    for i in 0..n {
        o.add(i).write((*x.add(i)).cos());
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn floor_f32_avx2(x: *const f32, o: *mut f32, n: usize) {
    let mut i = 0;
    while i + 8 <= n {
        _mm256_storeu_ps(o.add(i), _mm256_floor_ps(_mm256_loadu_ps(x.add(i))));
        i += 8;
    }
    while i < n { o.add(i).write((*x.add(i)).floor()); i += 1; }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn ceil_f32_avx2(x: *const f32, o: *mut f32, n: usize) {
    let mut i = 0;
    while i + 8 <= n {
        _mm256_storeu_ps(o.add(i), _mm256_ceil_ps(_mm256_loadu_ps(x.add(i))));
        i += 8;
    }
    while i < n { o.add(i).write((*x.add(i)).ceil()); i += 1; }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn round_f32_avx2(x: *const f32, o: *mut f32, n: usize) {
    // Round half away from zero (matches Rust f32::round).
    let sign_mask = _mm256_set1_ps(-0.0);
    let half_m = _mm256_set1_ps(f32::from_bits(0x3eff_ffff)); // 0.5 - 1 ULP
    let big = _mm256_set1_ps(8_388_608.0); // 2^23
    let mut i = 0;
    while i + 8 <= n {
        let v = _mm256_loadu_ps(x.add(i));
        let ax = _mm256_andnot_ps(sign_mask, v);
        let sgn = _mm256_and_ps(v, sign_mask);
        let biased = _mm256_add_ps(v, _mm256_or_ps(half_m, sgn));
        let tr = _mm256_round_ps(biased, _MM_FROUND_TO_ZERO | _MM_FROUND_NO_EXC);
        let small = _mm256_cmp_ps(ax, big, _CMP_LT_OQ);
        _mm256_storeu_ps(o.add(i), _mm256_blendv_ps(v, tr, small));
        i += 8;
    }
    while i < n { o.add(i).write((*x.add(i)).round()); i += 1; }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn floor_f64_avx2(x: *const f64, o: *mut f64, n: usize) {
    let mut i = 0;
    while i + 4 <= n {
        _mm256_storeu_pd(o.add(i), _mm256_floor_pd(_mm256_loadu_pd(x.add(i))));
        i += 4;
    }
    while i < n { o.add(i).write((*x.add(i)).floor()); i += 1; }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn ceil_f64_avx2(x: *const f64, o: *mut f64, n: usize) {
    let mut i = 0;
    while i + 4 <= n {
        _mm256_storeu_pd(o.add(i), _mm256_ceil_pd(_mm256_loadu_pd(x.add(i))));
        i += 4;
    }
    while i < n { o.add(i).write((*x.add(i)).ceil()); i += 1; }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn round_f64_avx2(x: *const f64, o: *mut f64, n: usize) {
    let sign_mask = _mm256_set1_pd(-0.0);
    let half_m = _mm256_set1_pd(f64::from_bits(0x3fdf_ffff_ffff_ffff)); // 0.5 - 1 ULP
    let big = _mm256_set1_pd(4_503_599_627_370_496.0); // 2^52
    let mut i = 0;
    while i + 4 <= n {
        let v = _mm256_loadu_pd(x.add(i));
        let ax = _mm256_andnot_pd(sign_mask, v);
        let sgn = _mm256_and_pd(v, sign_mask);
        let biased = _mm256_add_pd(v, _mm256_or_pd(half_m, sgn));
        let tr = _mm256_round_pd(biased, _MM_FROUND_TO_ZERO | _MM_FROUND_NO_EXC);
        let small = _mm256_cmp_pd(ax, big, _CMP_LT_OQ);
        _mm256_storeu_pd(o.add(i), _mm256_blendv_pd(v, tr, small));
        i += 4;
    }
    while i < n { o.add(i).write((*x.add(i)).round()); i += 1; }
}

pub(crate) unsafe fn floor_f32_ptr(x: *const f32, o: *mut f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() { return floor_f32_avx2(x, o, n); }
    for i in 0..n { o.add(i).write((*x.add(i)).floor()); }
}
pub(crate) unsafe fn ceil_f32_ptr(x: *const f32, o: *mut f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() { return ceil_f32_avx2(x, o, n); }
    for i in 0..n { o.add(i).write((*x.add(i)).ceil()); }
}
pub(crate) unsafe fn round_f32_ptr(x: *const f32, o: *mut f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() { return round_f32_avx2(x, o, n); }
    for i in 0..n { o.add(i).write((*x.add(i)).round()); }
}
pub(crate) unsafe fn floor_f64_ptr(x: *const f64, o: *mut f64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() { return floor_f64_avx2(x, o, n); }
    for i in 0..n { o.add(i).write((*x.add(i)).floor()); }
}
pub(crate) unsafe fn ceil_f64_ptr(x: *const f64, o: *mut f64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() { return ceil_f64_avx2(x, o, n); }
    for i in 0..n { o.add(i).write((*x.add(i)).ceil()); }
}
pub(crate) unsafe fn round_f64_ptr(x: *const f64, o: *mut f64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() { return round_f64_avx2(x, o, n); }
    for i in 0..n { o.add(i).write((*x.add(i)).round()); }
}

// ---------------------------------------------------------------- arange vector fills (AVX2, 4x unrolled)

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn arange_i64_avx2(dst: *mut i64, n: usize, start: i64, step: i64) {
    let inc4 = _mm256_set1_epi64x(step.wrapping_mul(4));
    let inc16 = _mm256_set1_epi64x(step.wrapping_mul(16));
    let mut v0 = _mm256_set_epi64x(
        start.wrapping_add(step.wrapping_mul(3)),
        start.wrapping_add(step.wrapping_mul(2)),
        start.wrapping_add(step),
        start,
    );
    let mut i = 0;
    if n >= 16 {
        let mut v1 = _mm256_add_epi64(v0, inc4);
        let mut v2 = _mm256_add_epi64(v1, inc4);
        let mut v3 = _mm256_add_epi64(v2, inc4);
        while i + 16 <= n {
            _mm256_storeu_si256(dst.add(i) as *mut __m256i, v0);
            _mm256_storeu_si256(dst.add(i + 4) as *mut __m256i, v1);
            _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, v2);
            _mm256_storeu_si256(dst.add(i + 12) as *mut __m256i, v3);
            v0 = _mm256_add_epi64(v0, inc16);
            v1 = _mm256_add_epi64(v1, inc16);
            v2 = _mm256_add_epi64(v2, inc16);
            v3 = _mm256_add_epi64(v3, inc16);
            i += 16;
        }
    }
    while i + 4 <= n {
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, v0);
        v0 = _mm256_add_epi64(v0, inc4);
        i += 4;
    }
    let mut cur = start.wrapping_add(step.wrapping_mul(i as i64));
    while i < n {
        dst.add(i).write(cur);
        cur = cur.wrapping_add(step);
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn arange_i32_avx2(dst: *mut i32, n: usize, start: i32, step: i32) {
    let inc8 = _mm256_set1_epi32(step.wrapping_mul(8));
    let inc32 = _mm256_set1_epi32(step.wrapping_mul(32));
    let mut v0 = _mm256_set_epi32(
        start.wrapping_add(step.wrapping_mul(7)),
        start.wrapping_add(step.wrapping_mul(6)),
        start.wrapping_add(step.wrapping_mul(5)),
        start.wrapping_add(step.wrapping_mul(4)),
        start.wrapping_add(step.wrapping_mul(3)),
        start.wrapping_add(step.wrapping_mul(2)),
        start.wrapping_add(step),
        start,
    );
    let mut i = 0;
    if n >= 32 {
        let mut v1 = _mm256_add_epi32(v0, inc8);
        let mut v2 = _mm256_add_epi32(v1, inc8);
        let mut v3 = _mm256_add_epi32(v2, inc8);
        while i + 32 <= n {
            _mm256_storeu_si256(dst.add(i) as *mut __m256i, v0);
            _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, v1);
            _mm256_storeu_si256(dst.add(i + 16) as *mut __m256i, v2);
            _mm256_storeu_si256(dst.add(i + 24) as *mut __m256i, v3);
            v0 = _mm256_add_epi32(v0, inc32);
            v1 = _mm256_add_epi32(v1, inc32);
            v2 = _mm256_add_epi32(v2, inc32);
            v3 = _mm256_add_epi32(v3, inc32);
            i += 32;
        }
    }
    while i + 8 <= n {
        _mm256_storeu_si256(dst.add(i) as *mut __m256i, v0);
        v0 = _mm256_add_epi32(v0, inc8);
        i += 8;
    }
    let mut cur = start.wrapping_add(step.wrapping_mul(i as i32));
    while i < n {
        dst.add(i).write(cur);
        cur = cur.wrapping_add(step);
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn arange_f64_avx2(dst: *mut f64, n: usize, start: f64, step: f64) {
    let st = _mm256_set1_pd(start);
    let sp = _mm256_set1_pd(step);
    let four = _mm256_set1_pd(4.0);
    let sixteen = _mm256_set1_pd(16.0);
    let mut idx0 = _mm256_set_pd(3.0, 2.0, 1.0, 0.0);
    let mut i = 0;
    if n >= 16 {
        let mut idx1 = _mm256_set_pd(7.0, 6.0, 5.0, 4.0);
        let mut idx2 = _mm256_set_pd(11.0, 10.0, 9.0, 8.0);
        let mut idx3 = _mm256_set_pd(15.0, 14.0, 13.0, 12.0);
        while i + 16 <= n {
            _mm256_storeu_pd(dst.add(i), _mm256_fmadd_pd(idx0, sp, st));
            _mm256_storeu_pd(dst.add(i + 4), _mm256_fmadd_pd(idx1, sp, st));
            _mm256_storeu_pd(dst.add(i + 8), _mm256_fmadd_pd(idx2, sp, st));
            _mm256_storeu_pd(dst.add(i + 12), _mm256_fmadd_pd(idx3, sp, st));
            idx0 = _mm256_add_pd(idx0, sixteen);
            idx1 = _mm256_add_pd(idx1, sixteen);
            idx2 = _mm256_add_pd(idx2, sixteen);
            idx3 = _mm256_add_pd(idx3, sixteen);
            i += 16;
        }
    }
    while i + 4 <= n {
        _mm256_storeu_pd(dst.add(i), _mm256_fmadd_pd(idx0, sp, st));
        idx0 = _mm256_add_pd(idx0, four);
        i += 4;
    }
    while i < n {
        dst.add(i).write(start + step * i as f64);
        i += 1;
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn arange_f32_avx2(dst: *mut f32, n: usize, start: f64, step: f64) {
    let st = _mm256_set1_pd(start);
    let sp = _mm256_set1_pd(step);
    let eight = _mm256_set1_pd(8.0);
    let sixteen = _mm256_set1_pd(16.0);
    let mut idx0 = _mm256_set_pd(3.0, 2.0, 1.0, 0.0);
    let mut idx1 = _mm256_set_pd(7.0, 6.0, 5.0, 4.0);
    let mut i = 0;
    if n >= 16 {
        let mut idx2 = _mm256_set_pd(11.0, 10.0, 9.0, 8.0);
        let mut idx3 = _mm256_set_pd(15.0, 14.0, 13.0, 12.0);
        while i + 16 <= n {
            let lo0 = _mm256_cvtpd_ps(_mm256_fmadd_pd(idx0, sp, st));
            let hi0 = _mm256_cvtpd_ps(_mm256_fmadd_pd(idx1, sp, st));
            let lo1 = _mm256_cvtpd_ps(_mm256_fmadd_pd(idx2, sp, st));
            let hi1 = _mm256_cvtpd_ps(_mm256_fmadd_pd(idx3, sp, st));
            _mm256_storeu_ps(dst.add(i), _mm256_insertf128_ps(_mm256_castps128_ps256(lo0), hi0, 1));
            _mm256_storeu_ps(dst.add(i + 8), _mm256_insertf128_ps(_mm256_castps128_ps256(lo1), hi1, 1));
            idx0 = _mm256_add_pd(idx0, sixteen);
            idx1 = _mm256_add_pd(idx1, sixteen);
            idx2 = _mm256_add_pd(idx2, sixteen);
            idx3 = _mm256_add_pd(idx3, sixteen);
            i += 16;
        }
    }
    while i + 8 <= n {
        let lo = _mm256_cvtpd_ps(_mm256_fmadd_pd(idx0, sp, st));
        let hi = _mm256_cvtpd_ps(_mm256_fmadd_pd(idx1, sp, st));
        _mm256_storeu_ps(dst.add(i), _mm256_insertf128_ps(_mm256_castps128_ps256(lo), hi, 1));
        idx0 = _mm256_add_pd(idx0, eight);
        idx1 = _mm256_add_pd(idx1, eight);
        i += 8;
    }
    while i < n {
        dst.add(i).write((start + step * i as f64) as f32);
        i += 1;
    }
}

pub(crate) unsafe fn arange_i64(dst: *mut i64, n: usize, start: i64, step: i64) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return arange_i64_avx2(dst, n, start, step);
    }
    let mut v = start;
    for i in 0..n {
        dst.add(i).write(v);
        v = v.wrapping_add(step);
    }
}

pub(crate) unsafe fn arange_i32(dst: *mut i32, n: usize, start: i32, step: i32) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return arange_i32_avx2(dst, n, start, step);
    }
    let mut v = start;
    for i in 0..n {
        dst.add(i).write(v);
        v = v.wrapping_add(step);
    }
}

pub(crate) unsafe fn arange_f64(dst: *mut f64, n: usize, start: f64, step: f64) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return arange_f64_avx2(dst, n, start, step);
    }
    for i in 0..n {
        dst.add(i).write(start + step * i as f64);
    }
}

pub(crate) unsafe fn arange_f32(dst: *mut f32, n: usize, start: f64, step: f64) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return arange_f32_avx2(dst, n, start, step);
    }
    for i in 0..n {
        dst.add(i).write((start + step * i as f64) as f32);
    }
}

// ---------------------------------------------------------------- AVX2 8x8 f32 / 4x4 f64 transpose

/// Transpose an `8x8` block of `f32` from `src` (row stride `s_rs` along output cols, contiguous along output rows)
/// into `dst` (row stride `d_rs`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub(crate) unsafe fn transpose_8x8_f32_avx2(src: *const f32, s_rs: isize, dst: *mut f32, d_rs: usize) {
    let r0 = _mm256_loadu_ps(src);
    let r1 = _mm256_loadu_ps(src.offset(s_rs));
    let r2 = _mm256_loadu_ps(src.offset(2 * s_rs));
    let r3 = _mm256_loadu_ps(src.offset(3 * s_rs));
    let r4 = _mm256_loadu_ps(src.offset(4 * s_rs));
    let r5 = _mm256_loadu_ps(src.offset(5 * s_rs));
    let r6 = _mm256_loadu_ps(src.offset(6 * s_rs));
    let r7 = _mm256_loadu_ps(src.offset(7 * s_rs));

    let t0 = _mm256_unpacklo_ps(r0, r1);
    let t1 = _mm256_unpackhi_ps(r0, r1);
    let t2 = _mm256_unpacklo_ps(r2, r3);
    let t3 = _mm256_unpackhi_ps(r2, r3);
    let t4 = _mm256_unpacklo_ps(r4, r5);
    let t5 = _mm256_unpackhi_ps(r4, r5);
    let t6 = _mm256_unpacklo_ps(r6, r7);
    let t7 = _mm256_unpackhi_ps(r6, r7);

    let s0 = _mm256_shuffle_ps(t0, t2, 0x44);
    let s1 = _mm256_shuffle_ps(t0, t2, 0xEE);
    let s2 = _mm256_shuffle_ps(t1, t3, 0x44);
    let s3 = _mm256_shuffle_ps(t1, t3, 0xEE);
    let s4 = _mm256_shuffle_ps(t4, t6, 0x44);
    let s5 = _mm256_shuffle_ps(t4, t6, 0xEE);
    let s6 = _mm256_shuffle_ps(t5, t7, 0x44);
    let s7 = _mm256_shuffle_ps(t5, t7, 0xEE);

    _mm256_storeu_ps(dst, _mm256_permute2f128_ps(s0, s4, 0x20));
    _mm256_storeu_ps(dst.add(d_rs), _mm256_permute2f128_ps(s1, s5, 0x20));
    _mm256_storeu_ps(dst.add(2 * d_rs), _mm256_permute2f128_ps(s2, s6, 0x20));
    _mm256_storeu_ps(dst.add(3 * d_rs), _mm256_permute2f128_ps(s3, s7, 0x20));
    _mm256_storeu_ps(dst.add(4 * d_rs), _mm256_permute2f128_ps(s0, s4, 0x31));
    _mm256_storeu_ps(dst.add(5 * d_rs), _mm256_permute2f128_ps(s1, s5, 0x31));
    _mm256_storeu_ps(dst.add(6 * d_rs), _mm256_permute2f128_ps(s2, s6, 0x31));
    _mm256_storeu_ps(dst.add(7 * d_rs), _mm256_permute2f128_ps(s3, s7, 0x31));
}

/// Transpose a `4x4` block of `f64` from `src` (row stride `s_rs`) into `dst` (row stride `d_rs`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
pub(crate) unsafe fn transpose_4x4_f64_avx2(src: *const f64, s_rs: isize, dst: *mut f64, d_rs: usize) {
    let v0 = _mm256_loadu_pd(src);
    let v1 = _mm256_loadu_pd(src.offset(s_rs));
    let v2 = _mm256_loadu_pd(src.offset(2 * s_rs));
    let v3 = _mm256_loadu_pd(src.offset(3 * s_rs));
    let t0 = _mm256_unpacklo_pd(v0, v1);
    let t1 = _mm256_unpackhi_pd(v0, v1);
    let t2 = _mm256_unpacklo_pd(v2, v3);
    let t3 = _mm256_unpackhi_pd(v2, v3);
    _mm256_storeu_pd(dst, _mm256_permute2f128_pd(t0, t2, 0x20));
    _mm256_storeu_pd(dst.add(d_rs), _mm256_permute2f128_pd(t1, t3, 0x20));
    _mm256_storeu_pd(dst.add(2 * d_rs), _mm256_permute2f128_pd(t0, t2, 0x31));
    _mm256_storeu_pd(dst.add(3 * d_rs), _mm256_permute2f128_pd(t1, t3, 0x31));
}

// ---------------------------------------------------------------- in-place & ptr i64<->f64 / i32<->f32 cast (4x unrolled AVX2)

/// Bit-exact 4x-unrolled AVX2 `i64 -> f64` (works for both out-of-place and in-place `src == dst`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cast_i64_to_f64_avx2_ptr(src: *const i64, dst: *mut f64, n: usize) {
    let offset_i = _mm256_set1_epi64x(1i64 << 51);
    let mask_hi = _mm256_set1_epi64x(!((1i64 << 52) - 1));
    let magic_bits = _mm256_set1_epi64x(0x4330_0000_0000_0000u64 as i64);
    let magic_sub = _mm256_set1_pd(f64::from_bits(0x4338_0000_0000_0000));
    let mut i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_si256(src.add(i) as *const __m256i);
        let v1 = _mm256_loadu_si256(src.add(i + 4) as *const __m256i);
        let v2 = _mm256_loadu_si256(src.add(i + 8) as *const __m256i);
        let v3 = _mm256_loadu_si256(src.add(i + 12) as *const __m256i);
        let b0 = _mm256_add_epi64(v0, offset_i);
        let b1 = _mm256_add_epi64(v1, offset_i);
        let b2 = _mm256_add_epi64(v2, offset_i);
        let b3 = _mm256_add_epi64(v3, offset_i);
        let comb = _mm256_or_si256(_mm256_or_si256(b0, b1), _mm256_or_si256(b2, b3));
        if _mm256_testz_si256(comb, mask_hi) != 0 {
            let f0 = _mm256_sub_pd(_mm256_castsi256_pd(_mm256_or_si256(b0, magic_bits)), magic_sub);
            let f1 = _mm256_sub_pd(_mm256_castsi256_pd(_mm256_or_si256(b1, magic_bits)), magic_sub);
            let f2 = _mm256_sub_pd(_mm256_castsi256_pd(_mm256_or_si256(b2, magic_bits)), magic_sub);
            let f3 = _mm256_sub_pd(_mm256_castsi256_pd(_mm256_or_si256(b3, magic_bits)), magic_sub);
            _mm256_storeu_pd(dst.add(i), f0);
            _mm256_storeu_pd(dst.add(i + 4), f1);
            _mm256_storeu_pd(dst.add(i + 8), f2);
            _mm256_storeu_pd(dst.add(i + 12), f3);
        } else {
            for k in 0..16 {
                let x = *src.add(i + k);
                dst.add(i + k).write(x as f64);
            }
        }
        i += 16;
    }
    while i + 4 <= n {
        let v = _mm256_loadu_si256(src.add(i) as *const __m256i);
        let biased = _mm256_add_epi64(v, offset_i);
        if _mm256_testz_si256(biased, mask_hi) != 0 {
            let f = _mm256_sub_pd(_mm256_castsi256_pd(_mm256_or_si256(biased, magic_bits)), magic_sub);
            _mm256_storeu_pd(dst.add(i), f);
        } else {
            for k in 0..4 {
                let x = *src.add(i + k);
                dst.add(i + k).write(x as f64);
            }
        }
        i += 4;
    }
    while i < n {
        let x = *src.add(i);
        dst.add(i).write(x as f64);
        i += 1;
    }
}

/// Exact saturating AVX2 `f64 -> i64` (fast vector path for `|x| < 2^31 - 1`, exact scalar fallback outside).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cast_f64_to_i64_avx2_ptr(src: *const f64, dst: *mut i64, n: usize) {
    let sign = _mm256_set1_pd(-0.0);
    let lim = _mm256_set1_pd(2_147_483_647.0);
    let mut i = 0;
    while i + 8 <= n {
        let v0 = _mm256_loadu_pd(src.add(i));
        let v1 = _mm256_loadu_pd(src.add(i + 4));
        let ok0 = _mm256_cmp_pd(_mm256_andnot_pd(sign, v0), lim, _CMP_LT_OQ);
        let ok1 = _mm256_cmp_pd(_mm256_andnot_pd(sign, v1), lim, _CMP_LT_OQ);
        if _mm256_movemask_pd(_mm256_and_pd(ok0, ok1)) == 0xF {
            let r0 = _mm256_cvtepi32_epi64(_mm256_cvttpd_epi32(v0));
            let r1 = _mm256_cvtepi32_epi64(_mm256_cvttpd_epi32(v1));
            _mm256_storeu_si256(dst.add(i) as *mut __m256i, r0);
            _mm256_storeu_si256(dst.add(i + 4) as *mut __m256i, r1);
        } else {
            for k in 0..8 {
                let x = *src.add(i + k);
                dst.add(i + k).write(x as i64);
            }
        }
        i += 8;
    }
    while i < n {
        let x = *src.add(i);
        dst.add(i).write(x as i64);
        i += 1;
    }
}

/// 4x-unrolled AVX2 `i32 -> f32` (safe for both out-of-place and in-place `src == dst`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cast_i32_to_f32_avx2_ptr(src: *const i32, dst: *mut f32, n: usize) {
    let mut i = 0;
    while i + 32 <= n {
        let v0 = _mm256_loadu_si256(src.add(i) as *const __m256i);
        let v1 = _mm256_loadu_si256(src.add(i + 8) as *const __m256i);
        let v2 = _mm256_loadu_si256(src.add(i + 16) as *const __m256i);
        let v3 = _mm256_loadu_si256(src.add(i + 24) as *const __m256i);
        _mm256_storeu_ps(dst.add(i), _mm256_cvtepi32_ps(v0));
        _mm256_storeu_ps(dst.add(i + 8), _mm256_cvtepi32_ps(v1));
        _mm256_storeu_ps(dst.add(i + 16), _mm256_cvtepi32_ps(v2));
        _mm256_storeu_ps(dst.add(i + 24), _mm256_cvtepi32_ps(v3));
        i += 32;
    }
    while i + 8 <= n {
        let v = _mm256_loadu_si256(src.add(i) as *const __m256i);
        _mm256_storeu_ps(dst.add(i), _mm256_cvtepi32_ps(v));
        i += 8;
    }
    while i < n {
        let x = *src.add(i);
        dst.add(i).write(x as f32);
        i += 1;
    }
}

/// Exact saturating AVX2 `f32 -> i32` (fast vector path for `[-2^31, 2^31 - 128]`, exact scalar fallback outside).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn cast_f32_to_i32_avx2_ptr(src: *const f32, dst: *mut i32, n: usize) {
    let lo = _mm256_set1_ps(-2_147_483_648.0f32);
    let hi = _mm256_set1_ps(2_147_483_520.0f32);
    let mut i = 0;
    while i + 16 <= n {
        let v0 = _mm256_loadu_ps(src.add(i));
        let v1 = _mm256_loadu_ps(src.add(i + 8));
        let ok0 = _mm256_and_ps(_mm256_cmp_ps(v0, lo, _CMP_GE_OQ), _mm256_cmp_ps(v0, hi, _CMP_LE_OQ));
        let ok1 = _mm256_and_ps(_mm256_cmp_ps(v1, lo, _CMP_GE_OQ), _mm256_cmp_ps(v1, hi, _CMP_LE_OQ));
        if _mm256_movemask_ps(_mm256_and_ps(ok0, ok1)) == 0xFF {
            _mm256_storeu_si256(dst.add(i) as *mut __m256i, _mm256_cvttps_epi32(v0));
            _mm256_storeu_si256(dst.add(i + 8) as *mut __m256i, _mm256_cvttps_epi32(v1));
        } else {
            for k in 0..16 {
                let x = *src.add(i + k);
                dst.add(i + k).write(x as i32);
            }
        }
        i += 16;
    }
    while i < n {
        let x = *src.add(i);
        dst.add(i).write(x as i32);
        i += 1;
    }
}

pub(crate) unsafe fn cast_i64_to_f64_ptr(src: *const i64, dst: *mut f64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return cast_i64_to_f64_avx2_ptr(src, dst, n);
    }
    for i in 0..n {
        let x = *src.add(i);
        dst.add(i).write(x as f64);
    }
}

pub(crate) unsafe fn cast_i64_to_f64_inplace(ptr: *mut i64, n: usize) {
    cast_i64_to_f64_ptr(ptr as *const i64, ptr as *mut f64, n);
}

pub(crate) unsafe fn cast_f64_to_i64_ptr(src: *const f64, dst: *mut i64, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return cast_f64_to_i64_avx2_ptr(src, dst, n);
    }
    for i in 0..n {
        let x = *src.add(i);
        dst.add(i).write(x as i64);
    }
}

pub(crate) unsafe fn cast_f64_to_i64_inplace(ptr: *mut f64, n: usize) {
    cast_f64_to_i64_ptr(ptr as *const f64, ptr as *mut i64, n);
}

pub(crate) unsafe fn cast_i32_to_f32_ptr(src: *const i32, dst: *mut f32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return cast_i32_to_f32_avx2_ptr(src, dst, n);
    }
    for i in 0..n {
        let x = *src.add(i);
        dst.add(i).write(x as f32);
    }
}

pub(crate) unsafe fn cast_i32_to_f32_inplace(ptr: *mut i32, n: usize) {
    cast_i32_to_f32_ptr(ptr as *const i32, ptr as *mut f32, n);
}

pub(crate) unsafe fn cast_f32_to_i32_ptr(src: *const f32, dst: *mut i32, n: usize) {
    #[cfg(target_arch = "x86_64")]
    if has_avx2_fma() {
        return cast_f32_to_i32_avx2_ptr(src, dst, n);
    }
    for i in 0..n {
        let x = *src.add(i);
        dst.add(i).write(x as i32);
    }
}

pub(crate) unsafe fn cast_f32_to_i32_inplace(ptr: *mut f32, n: usize) {
    cast_f32_to_i32_ptr(ptr as *const f32, ptr as *mut i32, n);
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

    #[test]
    fn exp_f64_ulp_and_edges() {
        // Sweep [-700, 700] densely and verify <= 2 ULP against libm f64::exp.
        let mut xs: Vec<f64> = (-7000..=7000).map(|i| i as f64 * 0.1).collect();
        xs.extend([
            0.0,
            -0.0,
            1e-15,
            -1e-15,
            -707.4,
            707.4,
            -708.0,
            -708.5,
            -740.0,
            -800.0,
            709.0,
            709.78,
            710.0,
            1000.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
        ]);
        let mut out = vec![0.0f64; xs.len()];
        let bad = unsafe { exp_f64_checked_ptr(xs.as_ptr(), out.as_mut_ptr(), xs.len(), true) };
        assert!(bad, "expected non-finite flag on overflow/Inf/NaN");
        for (&x, &got) in xs.iter().zip(&out) {
            let want = x.exp();
            if want.is_nan() {
                assert!(got.is_nan(), "exp(NaN) got {got}");
            } else if want.is_infinite() {
                assert!(got.is_infinite() && got.is_sign_positive(), "exp({x}) got {got}");
            } else if want == 0.0 {
                assert_eq!(got, 0.0, "exp({x}) got {got}");
            } else {
                let ulp = (got.to_bits() as i64 - want.to_bits() as i64).unsigned_abs();
                assert!(ulp <= 2, "exp({x}): got {got} vs want {want} (ulp={ulp})");
            }
        }
        // Strictly in-range array must report `bad == false`.
        let fin: Vec<f64> = (-500..=500).map(|i| i as f64 * 0.5).collect();
        let mut fout = vec![0.0f64; fin.len()];
        assert!(!unsafe { exp_f64_checked_ptr(fin.as_ptr(), fout.as_mut_ptr(), fin.len(), true) });
    }

    #[test]
    fn gelu_f32_accuracy_and_edges() {
        let mut xs: Vec<f32> = (-1200..=1200).map(|i| i as f32 * 0.01).collect();
        xs.extend([0.0, -0.0, 15.0, -15.0, 100.0, -100.0, f32::INFINITY, f32::NEG_INFINITY, f32::NAN]);
        let mut out = vec![0.0f32; xs.len()];
        let bad = unsafe { gelu_f32_checked_ptr(xs.as_ptr(), out.as_mut_ptr(), xs.len(), true) };
        assert!(bad, "expected non-finite flag for +-inf/NaN");
        for (&x, &got) in xs.iter().zip(&out) {
            let v = x as f64;
            let want = (0.5 * v * (1.0 + crate::dtype::erf_f64(v * std::f64::consts::FRAC_1_SQRT_2))) as f32;
            if want.is_nan() {
                assert!(got.is_nan(), "gelu({x}) got {got}");
            } else if want.is_infinite() {
                assert_eq!(got, want, "gelu({x}) got {got}");
            } else {
                let tol = 1e-6 + 1e-5 * want.abs();
                assert!((got - want).abs() <= tol, "gelu({x}): got {got} vs want {want}");
            }
        }
    }

    #[test]
    fn softmax_f64_and_f32_accuracy_and_finite_flag() {
        let rows = 8;
        let n = 131;
        let x64: Vec<f64> = (0..rows * n).map(|i| ((i * 37) % 101) as f64 * 0.25 - 12.0).collect();
        let mut o64 = vec![0.0f64; rows * n];
        let bad = unsafe { softmax_rows_f64_checked(x64.as_ptr(), o64.as_mut_ptr(), rows, n, false, true) };
        assert!(!bad);
        for r in 0..rows {
            let row = &x64[r * n..(r + 1) * n];
            let m = row.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let exps: Vec<f64> = row.iter().map(|&v| (v - m).exp()).collect();
            let s: f64 = exps.iter().sum();
            for j in 0..n {
                let want = exps[j] / s;
                assert!((o64[r * n + j] - want).abs() < 1e-13, "softmax f64 ({r},{j})");
            }
        }
        // Log-softmax check
        let mut lo64 = vec![0.0f64; rows * n];
        let bad_log = unsafe { softmax_rows_f64_checked(x64.as_ptr(), lo64.as_mut_ptr(), rows, n, true, true) };
        assert!(!bad_log);
        for j in 0..rows * n {
            assert!((lo64[j].exp() - o64[j]).abs() < 1e-13);
        }
        // NaN input must set bad flag
        let mut xnan = x64.clone();
        xnan[5] = f64::NAN;
        assert!(unsafe { softmax_rows_f64_checked(xnan.as_ptr(), o64.as_mut_ptr(), rows, n, false, true) });
    }

    #[test]
    fn arange_abs_max_and_inplace_casts() {
        // Test arange across vector + tail lengths
        for n in [0usize, 1, 3, 15, 16, 17, 31, 32, 33, 4096] {
            let mut bi64 = vec![0i64; n];
            unsafe { arange_i64(bi64.as_mut_ptr(), n, -7, 3) };
            for (i, &v) in bi64.iter().enumerate() {
                assert_eq!(v, -7 + 3 * i as i64);
            }
            let mut bi32 = vec![0i32; n];
            unsafe { arange_i32(bi32.as_mut_ptr(), n, 5, -2) };
            for (i, &v) in bi32.iter().enumerate() {
                assert_eq!(v, 5 - 2 * i as i32);
            }
            let mut bf64 = vec![0.0f64; n];
            unsafe { arange_f64(bf64.as_mut_ptr(), n, 0.5, 0.25) };
            for (i, &v) in bf64.iter().enumerate() {
                assert_eq!(v, 0.5 + 0.25 * i as f64);
            }
            let mut bf32 = vec![0.0f32; n];
            unsafe { arange_f32(bf32.as_mut_ptr(), n, -1.0, 0.125) };
            for (i, &v) in bf32.iter().enumerate() {
                assert_eq!(v, (-1.0 + 0.125 * i as f64) as f32);
            }
        }
        // abs_max_f64 and abs_max_f32 with negatives, +inf, -inf, NaN
        let a64 = vec![-1.0f64, 3.5, -12.25, 0.0, 4.0, -7.0, 2.0, -0.5, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, -19.5];
        assert_eq!(abs_max_f64(&a64), 19.5);
        let mut a64_inf = a64.clone();
        a64_inf[3] = f64::NEG_INFINITY;
        assert_eq!(abs_max_f64(&a64_inf), f64::INFINITY);
        let mut a64_nan = a64_inf.clone();
        a64_nan[12] = f64::NAN;
        assert!(abs_max_f64(&a64_nan).is_nan());

        let a32: Vec<f32> = a64.iter().map(|&v| v as f32).collect();
        assert_eq!(abs_max_f32(&a32), 19.5f32);
        let mut a32_inf = a32.clone();
        a32_inf[2] = f32::NEG_INFINITY;
        assert_eq!(abs_max_f32(&a32_inf), f32::INFINITY);
        let mut a32_nan = a32_inf.clone();
        a32_nan[11] = f32::NAN;
        assert!(abs_max_f32(&a32_nan).is_nan());

        // In-place f64 -> i64 and f32 -> i32 including NaN/Inf/saturation
        let f64_vals = vec![0.0f64, -3.9, 42.7, 1e12, -1e12, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 7.1];
        let mut t64 = crate::Tensor::from_slice(&f64_vals, &[f64_vals.len()]).unwrap();
        assert!(t64.try_cast_same_width_in_place(crate::DType::I64));
        let got_i64 = t64.to_vec::<i64>().unwrap();
        for (&src, &dst) in f64_vals.iter().zip(&got_i64) {
            assert_eq!(dst, src as i64);
        }
        let f32_vals = vec![0.0f32, -3.9, 42.7, 1e20, -1e20, f32::NAN, f32::INFINITY, f32::NEG_INFINITY, 7.1];
        let mut t32 = crate::Tensor::from_slice(&f32_vals, &[f32_vals.len()]).unwrap();
        assert!(t32.try_cast_same_width_in_place(crate::DType::I32));
        let got_i32 = t32.to_vec::<i32>().unwrap();
        for (&src, &dst) in f32_vals.iter().zip(&got_i32) {
            assert_eq!(dst, src as i32);
        }
    }
}
