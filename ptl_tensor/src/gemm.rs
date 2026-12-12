//! Blocked, packed GEMM (`C = A * B`) in the Goto/BLIS style.
//!
//! Loop nest per output tile (`mc x nc`): for each `kc` slice of K, pack a
//! `kc x nc` block of B into `NR`-wide panels and an `mc x kc` block of A into
//! `MR`-tall panels, then run the register-tiled microkernel over the panels.
//! f32 uses a hand-written AVX2+FMA 6x16 microkernel when the CPU has it;
//! everything else uses a portable kernel (auto-vectorised for AVX2 when
//! available). Output tiles are spread over the thread pool.

#[cfg(target_arch = "x86_64")]
use crate::cpu::has_avx2_fma;
use crate::dtype::Num;
use crate::pool;
use crate::storage::{ABuf, SyncPtr};
use std::cell::RefCell;

/// Activation applied after the complete matrix product and optional bias.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GemmActivation {
    None,
    Relu,
}

/// Column bias and activation for a GEMM output tile. Bias is added once,
/// after the final K panel; multiply/add rounding remains the M1 GEMM order.
#[derive(Clone, Copy, Debug)]
pub struct GemmEpilogue<'a, T> {
    pub bias: Option<&'a [T]>,
    pub activation: GemmActivation,
}

impl<T: Num> GemmEpilogue<'_, T> {
    fn at_column(self, j: usize) -> Self {
        Self {
            bias: self.bias.map(|b| &b[j..]),
            activation: self.activation,
        }
    }
    #[inline(always)]
    fn value(self, v: T, j: usize) -> T {
        let v = if let Some(b) = self.bias { v.add(b[j]) } else { v };
        match self.activation {
            GemmActivation::None => v,
            GemmActivation::Relu => {
                if v > T::zero() {
                    v
                } else {
                    T::zero()
                }
            }
        }
    }
    unsafe fn tile(self, c: *mut T, ldc: usize, mr: usize, nr: usize) {
        for i in 0..mr {
            for j in 0..nr {
                let cp = c.add(i * ldc + j);
                *cp = self.value(*cp, j);
            }
        }
    }
}

/// A strided read-only matrix: element (i, j) is at `ptr + i*rs + j*cs`
/// (signed strides, in elements).
#[derive(Clone, Copy)]
pub struct MatRef<T> {
    pub ptr: *const T,
    pub rs: isize,
    pub cs: isize,
}

impl<T> MatRef<T> {
    #[inline(always)]
    unsafe fn at(&self, i: usize, j: usize) -> *const T {
        self.ptr.offset(i as isize * self.rs + j as isize * self.cs)
    }
}
unsafe impl<T> Send for MatRef<T> {}
unsafe impl<T> Sync for MatRef<T> {}

/// Element types with a GEMM microkernel.
pub trait GemmElem: Num {
    const MR: usize;
    const NR: usize;
    const KC: usize;
    const MC: usize;
    const NC: usize;
    /// `C[0..mr, 0..nr] (+)= Apanel * Bpanel` for a `kc`-deep product.
    ///
    /// # Safety
    /// `a` holds `kc*MR` packed values, `b` holds `kc*NR`, `c` is valid for
    /// an `mr x nr` tile with row stride `ldc`.
    #[allow(clippy::too_many_arguments)]
    unsafe fn kernel(kc: usize, a: *const Self, b: *const Self, c: *mut Self, ldc: usize, accumulate: bool, mr: usize, nr: usize);

    /// Microkernel with an optional final epilogue. Float AVX2 implementations
    /// apply it to registers before the final stores; other types use a tile pass.
    ///
    /// # Safety
    /// Same buffer contract as `kernel`; bias holds at least `nr` values and
    /// does not alias C. Only pass an epilogue on the final K panel.
    #[allow(clippy::too_many_arguments)]
    unsafe fn kernel_epilogue(
        kc: usize,
        a: *const Self,
        b: *const Self,
        c: *mut Self,
        ldc: usize,
        accumulate: bool,
        mr: usize,
        nr: usize,
        epilogue: Option<GemmEpilogue<'_, Self>>,
    ) {
        Self::kernel(kc, a, b, c, ldc, accumulate, mr, nr);
        if let Some(ep) = epilogue {
            ep.tile(c, ldc, mr, nr);
        }
    }

    /// Try the optional system BLAS (cargo feature `blas`). Returns false
    /// when it is off, not loaded, or the layout does not fit.
    ///
    /// # Safety
    /// Same contract as [`gemm`].
    #[doc(hidden)]
    #[allow(unused_variables)]
    unsafe fn try_blas(m: usize, n: usize, k: usize, a: MatRef<Self>, b: MatRef<Self>, c: *mut Self, ldc: usize) -> bool {
        false
    }

    /// Try a zero-pack fast path (dot, GEMV, or small row-major GEMM). Returns
    /// true when handled.
    ///
    /// # Safety
    /// Same contract as [`gemm`].
    #[doc(hidden)]
    #[allow(unused_variables, clippy::too_many_arguments)]
    unsafe fn try_fast_path(
        m: usize,
        n: usize,
        k: usize,
        a: MatRef<Self>,
        b: MatRef<Self>,
        c: *mut Self,
        ldc: usize,
        epilogue: Option<GemmEpilogue<'_, Self>>,
    ) -> bool {
        false
    }

    /// Pack `mc x kc` of A into MR-tall panels (override for SIMD transpose packing).
    ///
    /// # Safety
    /// `dst` must hold `mc.div_ceil(MR) * MR * kc` elements.
    #[doc(hidden)]
    unsafe fn pack_a_fast(a: MatRef<Self>, i0: usize, mc: usize, pc: usize, kc: usize, dst: *mut Self) {
        pack_a(a, i0, mc, pc, kc, dst)
    }

    /// Resolve microkernel function pointer once per macro-panel (hoists CPU feature dispatch).
    #[doc(hidden)]
    fn resolve_kernel() -> unsafe fn(usize, *const Self, *const Self, *mut Self, usize, bool, usize, usize, Option<GemmEpilogue<'_, Self>>) {
        Self::kernel_epilogue
    }
}

macro_rules! portable_kernel {
    ($name:ident, $t:ty, $mr:expr, $nr:expr) => {
        #[inline(always)]
        #[allow(clippy::too_many_arguments)]
        unsafe fn $name(kc: usize, a: *const $t, b: *const $t, c: *mut $t, ldc: usize, accumulate: bool, mr: usize, nr: usize) {
            let mut acc = [[<$t as Num>::zero(); $nr]; $mr];
            for p in 0..kc {
                let ap = a.add(p * $mr);
                let bp = b.add(p * $nr);
                let mut bv = [<$t as Num>::zero(); $nr];
                for j in 0..$nr {
                    bv[j] = *bp.add(j);
                }
                for i in 0..$mr {
                    let av = *ap.add(i);
                    for j in 0..$nr {
                        acc[i][j] = acc[i][j].add(av.mul(bv[j]));
                    }
                }
            }
            for i in 0..mr {
                for j in 0..nr {
                    let cp = c.add(i * ldc + j);
                    *cp = if accumulate { (*cp).add(acc[i][j]) } else { acc[i][j] };
                }
            }
        }
    };
}

portable_kernel!(kernel_f32_portable, f32, 6, 16);
portable_kernel!(kernel_f64_portable, f64, 6, 8);
portable_kernel!(kernel_i32_portable, i32, 4, 8);
portable_kernel!(kernel_i64_portable, i64, 4, 4);

/// AVX2+FMA 6x8 f64 microkernel: 12 explicit ymm accumulators, 4x K-unroll,
/// software prefetching, hoisted bias loads, and zero-spill partial-row stores.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn kernel_f64_avx2(
    kc: usize,
    a: *const f64,
    b: *const f64,
    c: *mut f64,
    ldc: usize,
    accumulate: bool,
    mr: usize,
    nr: usize,
    epilogue: Option<GemmEpilogue<'_, f64>>,
) {
    use std::arch::x86_64::*;
    let mut c00 = _mm256_setzero_pd();
    let mut c01 = _mm256_setzero_pd();
    let mut c10 = _mm256_setzero_pd();
    let mut c11 = _mm256_setzero_pd();
    let mut c20 = _mm256_setzero_pd();
    let mut c21 = _mm256_setzero_pd();
    let mut c30 = _mm256_setzero_pd();
    let mut c31 = _mm256_setzero_pd();
    let mut c40 = _mm256_setzero_pd();
    let mut c41 = _mm256_setzero_pd();
    let mut c50 = _mm256_setzero_pd();
    let mut c51 = _mm256_setzero_pd();
    let mut ap = a;
    let mut bp = b;
    macro_rules! step_f64 {
        () => {{
            let b0 = _mm256_load_pd(bp);
            let b1 = _mm256_load_pd(bp.add(4));
            let a0 = _mm256_broadcast_sd(&*ap);
            c00 = _mm256_fmadd_pd(a0, b0, c00);
            c01 = _mm256_fmadd_pd(a0, b1, c01);
            let a1 = _mm256_broadcast_sd(&*ap.add(1));
            c10 = _mm256_fmadd_pd(a1, b0, c10);
            c11 = _mm256_fmadd_pd(a1, b1, c11);
            let a2 = _mm256_broadcast_sd(&*ap.add(2));
            c20 = _mm256_fmadd_pd(a2, b0, c20);
            c21 = _mm256_fmadd_pd(a2, b1, c21);
            let a3 = _mm256_broadcast_sd(&*ap.add(3));
            c30 = _mm256_fmadd_pd(a3, b0, c30);
            c31 = _mm256_fmadd_pd(a3, b1, c31);
            let a4 = _mm256_broadcast_sd(&*ap.add(4));
            c40 = _mm256_fmadd_pd(a4, b0, c40);
            c41 = _mm256_fmadd_pd(a4, b1, c41);
            let a5 = _mm256_broadcast_sd(&*ap.add(5));
            c50 = _mm256_fmadd_pd(a5, b0, c50);
            c51 = _mm256_fmadd_pd(a5, b1, c51);
            ap = ap.add(6);
            bp = bp.add(8);
        }};
    }
    let mut p = 0;
    while p + 4 <= kc {
        _mm_prefetch(bp.add(8 * 8) as *const i8, _MM_HINT_T0);
        _mm_prefetch(ap.add(6 * 8) as *const i8, _MM_HINT_T0);
        step_f64!();
        step_f64!();
        step_f64!();
        step_f64!();
        p += 4;
    }
    while p < kc {
        step_f64!();
        p += 1;
    }
    let rows = [[c00, c01], [c10, c11], [c20, c21], [c30, c31], [c40, c41], [c50, c51]];
    if nr == 8 {
        let bias_vecs = epilogue.and_then(|ep| ep.bias).map(|bias| {
            (_mm256_loadu_pd(bias.as_ptr()), _mm256_loadu_pd(bias.as_ptr().add(4)))
        });
        let do_relu = epilogue.is_some_and(|ep| ep.activation == GemmActivation::Relu);
        let zero = _mm256_setzero_pd();
        for (i, r) in rows.iter().enumerate().take(mr) {
            let cp = c.add(i * ldc);
            let mut v0 = if accumulate {
                _mm256_add_pd(_mm256_loadu_pd(cp), r[0])
            } else {
                r[0]
            };
            let mut v1 = if accumulate {
                _mm256_add_pd(_mm256_loadu_pd(cp.add(4)), r[1])
            } else {
                r[1]
            };
            if let Some((bv0, bv1)) = bias_vecs {
                v0 = _mm256_add_pd(v0, bv0);
                v1 = _mm256_add_pd(v1, bv1);
            }
            if do_relu {
                v0 = _mm256_and_pd(v0, _mm256_cmp_pd(v0, zero, _CMP_GT_OQ));
                v1 = _mm256_and_pd(v1, _mm256_cmp_pd(v1, zero, _CMP_GT_OQ));
            }
            _mm256_storeu_pd(cp, v0);
            _mm256_storeu_pd(cp.add(4), v1);
        }
    } else {
        let mut tmp = [0f64; 48];
        for (i, r) in rows.iter().enumerate().take(mr) {
            _mm256_storeu_pd(tmp.as_mut_ptr().add(i * 8), r[0]);
            if nr > 4 {
                _mm256_storeu_pd(tmp.as_mut_ptr().add(i * 8 + 4), r[1]);
            }
        }
        for i in 0..mr {
            for j in 0..nr {
                let cp = c.add(i * ldc + j);
                let v = if accumulate { *cp + tmp[i * 8 + j] } else { tmp[i * 8 + j] };
                *cp = if let Some(ep) = epilogue { ep.value(v, j) } else { v };
            }
        }
    }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn kernel_i32_avx2(kc: usize, a: *const i32, b: *const i32, c: *mut i32, ldc: usize, acc: bool, mr: usize, nr: usize) {
    kernel_i32_portable(kc, a, b, c, ldc, acc, mr, nr)
}

/// AVX2+FMA 6x16 f32 microkernel: 12 ymm accumulators, 2 B loads and 6
/// broadcasts of A per k step.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn kernel_f32_avx2(
    kc: usize,
    a: *const f32,
    b: *const f32,
    c: *mut f32,
    ldc: usize,
    accumulate: bool,
    mr: usize,
    nr: usize,
    epilogue: Option<GemmEpilogue<'_, f32>>,
) {
    use std::arch::x86_64::*;
    let mut c00 = _mm256_setzero_ps();
    let mut c01 = _mm256_setzero_ps();
    let mut c10 = _mm256_setzero_ps();
    let mut c11 = _mm256_setzero_ps();
    let mut c20 = _mm256_setzero_ps();
    let mut c21 = _mm256_setzero_ps();
    let mut c30 = _mm256_setzero_ps();
    let mut c31 = _mm256_setzero_ps();
    let mut c40 = _mm256_setzero_ps();
    let mut c41 = _mm256_setzero_ps();
    let mut c50 = _mm256_setzero_ps();
    let mut c51 = _mm256_setzero_ps();
    let mut ap = a;
    let mut bp = b;
    macro_rules! step {
        () => {{
            let b0 = _mm256_load_ps(bp);
            let b1 = _mm256_load_ps(bp.add(8));
            let a0 = _mm256_broadcast_ss(&*ap);
            c00 = _mm256_fmadd_ps(a0, b0, c00);
            c01 = _mm256_fmadd_ps(a0, b1, c01);
            let a1 = _mm256_broadcast_ss(&*ap.add(1));
            c10 = _mm256_fmadd_ps(a1, b0, c10);
            c11 = _mm256_fmadd_ps(a1, b1, c11);
            let a2 = _mm256_broadcast_ss(&*ap.add(2));
            c20 = _mm256_fmadd_ps(a2, b0, c20);
            c21 = _mm256_fmadd_ps(a2, b1, c21);
            let a3 = _mm256_broadcast_ss(&*ap.add(3));
            c30 = _mm256_fmadd_ps(a3, b0, c30);
            c31 = _mm256_fmadd_ps(a3, b1, c31);
            let a4 = _mm256_broadcast_ss(&*ap.add(4));
            c40 = _mm256_fmadd_ps(a4, b0, c40);
            c41 = _mm256_fmadd_ps(a4, b1, c41);
            let a5 = _mm256_broadcast_ss(&*ap.add(5));
            c50 = _mm256_fmadd_ps(a5, b0, c50);
            c51 = _mm256_fmadd_ps(a5, b1, c51);
            ap = ap.add(6);
            bp = bp.add(16);
        }};
    }
    let mut p = 0;
    while p + 4 <= kc {
        _mm_prefetch(bp.add(16 * 8) as *const i8, _MM_HINT_T0);
        _mm_prefetch(ap.add(6 * 8) as *const i8, _MM_HINT_T0);
        step!();
        step!();
        step!();
        step!();
        p += 4;
    }
    while p < kc {
        step!();
        p += 1;
    }
    let rows = [[c00, c01], [c10, c11], [c20, c21], [c30, c31], [c40, c41], [c50, c51]];
    if nr == 16 {
        let bias_vecs = epilogue.and_then(|ep| ep.bias).map(|bias| {
            (_mm256_loadu_ps(bias.as_ptr()), _mm256_loadu_ps(bias.as_ptr().add(8)))
        });
        let do_relu = epilogue.is_some_and(|ep| ep.activation == GemmActivation::Relu);
        let zero = _mm256_setzero_ps();
        for (i, r) in rows.iter().enumerate().take(mr) {
            let cp = c.add(i * ldc);
            let mut v0 = if accumulate {
                _mm256_add_ps(_mm256_loadu_ps(cp), r[0])
            } else {
                r[0]
            };
            let mut v1 = if accumulate {
                _mm256_add_ps(_mm256_loadu_ps(cp.add(8)), r[1])
            } else {
                r[1]
            };
            if let Some((bv0, bv1)) = bias_vecs {
                v0 = _mm256_add_ps(v0, bv0);
                v1 = _mm256_add_ps(v1, bv1);
            }
            if do_relu {
                v0 = _mm256_and_ps(v0, _mm256_cmp_ps(v0, zero, _CMP_GT_OQ));
                v1 = _mm256_and_ps(v1, _mm256_cmp_ps(v1, zero, _CMP_GT_OQ));
            }
            _mm256_storeu_ps(cp, v0);
            _mm256_storeu_ps(cp.add(8), v1);
        }
    } else {
        let mut tmp = [0f32; 96];
        for (i, r) in rows.iter().enumerate().take(mr) {
            _mm256_storeu_ps(tmp.as_mut_ptr().add(i * 16), r[0]);
            if nr > 8 {
                _mm256_storeu_ps(tmp.as_mut_ptr().add(i * 16 + 8), r[1]);
            }
        }
        for i in 0..mr {
            for j in 0..nr {
                let cp = c.add(i * ldc + j);
                let v = if accumulate { *cp + tmp[i * 16 + j] } else { tmp[i * 16 + j] };
                *cp = if let Some(ep) = epilogue { ep.value(v, j) } else { v };
            }
        }
    }
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn hsum256_pd(v: std::arch::x86_64::__m256d) -> f64 {
    use std::arch::x86_64::*;
    let hi = _mm256_extractf128_pd(v, 1);
    let lo = _mm256_castpd256_pd128(v);
    let s = _mm_add_pd(lo, hi);
    let shuf = _mm_unpackhi_pd(s, s);
    _mm_cvtsd_f64(_mm_add_sd(s, shuf))
}

#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[inline]
unsafe fn hsum256_ps(v: std::arch::x86_64::__m256) -> f32 {
    use std::arch::x86_64::*;
    let hi = _mm256_extractf128_ps(v, 1);
    let lo = _mm256_castps256_ps128(v);
    let s = _mm_add_ps(lo, hi);
    let shuf = _mm_movehdup_ps(s);
    let s = _mm_add_ps(s, shuf);
    let shuf = _mm_movehl_ps(s, s);
    _mm_cvtss_f32(_mm_add_ss(s, shuf))
}

/// Public 1D dot product (4-YMM AVX2+FMA pipeline on x86_64).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
pub(crate) unsafe fn dot_f64_avx2(a: *const f64, b: *const f64, n: usize) -> f64 {
    use std::arch::x86_64::*;
    let mut s0 = _mm256_setzero_pd();
    let mut s1 = _mm256_setzero_pd();
    let mut s2 = _mm256_setzero_pd();
    let mut s3 = _mm256_setzero_pd();
    let mut i = 0;
    while i + 16 <= n {
        s0 = _mm256_fmadd_pd(_mm256_loadu_pd(a.add(i)), _mm256_loadu_pd(b.add(i)), s0);
        s1 = _mm256_fmadd_pd(_mm256_loadu_pd(a.add(i + 4)), _mm256_loadu_pd(b.add(i + 4)), s1);
        s2 = _mm256_fmadd_pd(_mm256_loadu_pd(a.add(i + 8)), _mm256_loadu_pd(b.add(i + 8)), s2);
        s3 = _mm256_fmadd_pd(_mm256_loadu_pd(a.add(i + 12)), _mm256_loadu_pd(b.add(i + 12)), s3);
        i += 16;
    }
    while i + 4 <= n {
        s0 = _mm256_fmadd_pd(_mm256_loadu_pd(a.add(i)), _mm256_loadu_pd(b.add(i)), s0);
        i += 4;
    }
    let mut acc = hsum256_pd(_mm256_add_pd(_mm256_add_pd(s0, s1), _mm256_add_pd(s2, s3)));
    while i < n {
        acc += *a.add(i) * *b.add(i);
        i += 1;
    }
    acc
}

/// Public 1D dot product (4-YMM AVX2+FMA pipeline on x86_64).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
pub(crate) unsafe fn dot_f32_avx2(a: *const f32, b: *const f32, n: usize) -> f32 {
    use std::arch::x86_64::*;
    let mut s0 = _mm256_setzero_ps();
    let mut s1 = _mm256_setzero_ps();
    let mut s2 = _mm256_setzero_ps();
    let mut s3 = _mm256_setzero_ps();
    let mut i = 0;
    while i + 32 <= n {
        s0 = _mm256_fmadd_ps(_mm256_loadu_ps(a.add(i)), _mm256_loadu_ps(b.add(i)), s0);
        s1 = _mm256_fmadd_ps(_mm256_loadu_ps(a.add(i + 8)), _mm256_loadu_ps(b.add(i + 8)), s1);
        s2 = _mm256_fmadd_ps(_mm256_loadu_ps(a.add(i + 16)), _mm256_loadu_ps(b.add(i + 16)), s2);
        s3 = _mm256_fmadd_ps(_mm256_loadu_ps(a.add(i + 24)), _mm256_loadu_ps(b.add(i + 24)), s3);
        i += 32;
    }
    while i + 8 <= n {
        s0 = _mm256_fmadd_ps(_mm256_loadu_ps(a.add(i)), _mm256_loadu_ps(b.add(i)), s0);
        i += 8;
    }
    let mut acc = hsum256_ps(_mm256_add_ps(_mm256_add_ps(s0, s1), _mm256_add_ps(s2, s3)));
    while i < n {
        acc += *a.add(i) * *b.add(i);
        i += 1;
    }
    acc
}

/// AVX2+FMA GEMV: `c[0..m] = A (m x k, cs=1) @ x (k, rs=1)`. Processes 4 rows per load of x.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gemv_matvec_f64_avx2(m: usize, k: usize, a: MatRef<f64>, b: *const f64, c: *mut f64, ldc: usize) {
    use std::arch::x86_64::*;
    let mut i = 0;
    while i + 4 <= m {
        let r0 = a.ptr.offset(i as isize * a.rs);
        let r1 = a.ptr.offset((i + 1) as isize * a.rs);
        let r2 = a.ptr.offset((i + 2) as isize * a.rs);
        let r3 = a.ptr.offset((i + 3) as isize * a.rs);
        let (mut s0, mut s1, mut s2, mut s3) = (_mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd());
        let mut p = 0;
        while p + 4 <= k {
            let bv = _mm256_loadu_pd(b.add(p));
            s0 = _mm256_fmadd_pd(_mm256_loadu_pd(r0.add(p)), bv, s0);
            s1 = _mm256_fmadd_pd(_mm256_loadu_pd(r1.add(p)), bv, s1);
            s2 = _mm256_fmadd_pd(_mm256_loadu_pd(r2.add(p)), bv, s2);
            s3 = _mm256_fmadd_pd(_mm256_loadu_pd(r3.add(p)), bv, s3);
            p += 4;
        }
        let (mut t0, mut t1, mut t2, mut t3) = (hsum256_pd(s0), hsum256_pd(s1), hsum256_pd(s2), hsum256_pd(s3));
        while p < k {
            let bv = *b.add(p);
            t0 += *r0.add(p) * bv;
            t1 += *r1.add(p) * bv;
            t2 += *r2.add(p) * bv;
            t3 += *r3.add(p) * bv;
            p += 1;
        }
        *c.add(i * ldc) = t0;
        *c.add((i + 1) * ldc) = t1;
        *c.add((i + 2) * ldc) = t2;
        *c.add((i + 3) * ldc) = t3;
        i += 4;
    }
    while i < m {
        let r0 = a.ptr.offset(i as isize * a.rs);
        *c.add(i * ldc) = dot_f64_avx2(r0, b, k);
        i += 1;
    }
}

/// AVX2+FMA GEMV: `c[0..m] = A (m x k, cs=1) @ x (k, rs=1)` for f32.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gemv_matvec_f32_avx2(m: usize, k: usize, a: MatRef<f32>, b: *const f32, c: *mut f32, ldc: usize) {
    use std::arch::x86_64::*;
    let mut i = 0;
    while i + 4 <= m {
        let r0 = a.ptr.offset(i as isize * a.rs);
        let r1 = a.ptr.offset((i + 1) as isize * a.rs);
        let r2 = a.ptr.offset((i + 2) as isize * a.rs);
        let r3 = a.ptr.offset((i + 3) as isize * a.rs);
        let (mut s0, mut s1, mut s2, mut s3) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps());
        let mut p = 0;
        while p + 8 <= k {
            let bv = _mm256_loadu_ps(b.add(p));
            s0 = _mm256_fmadd_ps(_mm256_loadu_ps(r0.add(p)), bv, s0);
            s1 = _mm256_fmadd_ps(_mm256_loadu_ps(r1.add(p)), bv, s1);
            s2 = _mm256_fmadd_ps(_mm256_loadu_ps(r2.add(p)), bv, s2);
            s3 = _mm256_fmadd_ps(_mm256_loadu_ps(r3.add(p)), bv, s3);
            p += 8;
        }
        let (mut t0, mut t1, mut t2, mut t3) = (hsum256_ps(s0), hsum256_ps(s1), hsum256_ps(s2), hsum256_ps(s3));
        while p < k {
            let bv = *b.add(p);
            t0 += *r0.add(p) * bv;
            t1 += *r1.add(p) * bv;
            t2 += *r2.add(p) * bv;
            t3 += *r3.add(p) * bv;
            p += 1;
        }
        *c.add(i * ldc) = t0;
        *c.add((i + 1) * ldc) = t1;
        *c.add((i + 2) * ldc) = t2;
        *c.add((i + 3) * ldc) = t3;
        i += 4;
    }
    while i < m {
        let r0 = a.ptr.offset(i as isize * a.rs);
        *c.add(i * ldc) = dot_f32_avx2(r0, b, k);
        i += 1;
    }
}

/// AVX2+FMA vec-mat: `c[0..n] = x (1 x k) @ B (k x n, cs=1)` for f64.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gemv_vecmat_f64_avx2(n: usize, k: usize, a: MatRef<f64>, b: MatRef<f64>, c: *mut f64) {
    use std::arch::x86_64::*;
    let mut j = 0;
    while j + 16 <= n {
        let (mut c0, mut c1, mut c2, mut c3) = (_mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd());
        for p in 0..k {
            let av = _mm256_broadcast_sd(&*a.ptr.offset(p as isize * a.cs));
            let bp = b.ptr.offset(p as isize * b.rs).add(j);
            c0 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp), c0);
            c1 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(4)), c1);
            c2 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(8)), c2);
            c3 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(12)), c3);
        }
        _mm256_storeu_pd(c.add(j), c0);
        _mm256_storeu_pd(c.add(j + 4), c1);
        _mm256_storeu_pd(c.add(j + 8), c2);
        _mm256_storeu_pd(c.add(j + 12), c3);
        j += 16;
    }
    while j + 4 <= n {
        let mut c0 = _mm256_setzero_pd();
        for p in 0..k {
            let av = _mm256_broadcast_sd(&*a.ptr.offset(p as isize * a.cs));
            let bp = b.ptr.offset(p as isize * b.rs).add(j);
            c0 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp), c0);
        }
        _mm256_storeu_pd(c.add(j), c0);
        j += 4;
    }
    while j < n {
        let mut s = 0.0f64;
        for p in 0..k {
            s += *a.ptr.offset(p as isize * a.cs) * *b.ptr.offset(p as isize * b.rs).add(j);
        }
        *c.add(j) = s;
        j += 1;
    }
}

/// AVX2+FMA vec-mat: `c[0..n] = x (1 x k) @ B (k x n, cs=1)` for f32.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gemv_vecmat_f32_avx2(n: usize, k: usize, a: MatRef<f32>, b: MatRef<f32>, c: *mut f32) {
    use std::arch::x86_64::*;
    let mut j = 0;
    while j + 32 <= n {
        let (mut c0, mut c1, mut c2, mut c3) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps());
        for p in 0..k {
            let av = _mm256_broadcast_ss(&*a.ptr.offset(p as isize * a.cs));
            let bp = b.ptr.offset(p as isize * b.rs).add(j);
            c0 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp), c0);
            c1 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(8)), c1);
            c2 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(16)), c2);
            c3 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(24)), c3);
        }
        _mm256_storeu_ps(c.add(j), c0);
        _mm256_storeu_ps(c.add(j + 8), c1);
        _mm256_storeu_ps(c.add(j + 16), c2);
        _mm256_storeu_ps(c.add(j + 24), c3);
        j += 32;
    }
    while j + 8 <= n {
        let mut c0 = _mm256_setzero_ps();
        for p in 0..k {
            let av = _mm256_broadcast_ss(&*a.ptr.offset(p as isize * a.cs));
            let bp = b.ptr.offset(p as isize * b.rs).add(j);
            c0 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp), c0);
        }
        _mm256_storeu_ps(c.add(j), c0);
        j += 8;
    }
    while j < n {
        let mut s = 0.0f32;
        for p in 0..k {
            s += *a.ptr.offset(p as isize * a.cs) * *b.ptr.offset(p as isize * b.rs).add(j);
        }
        *c.add(j) = s;
        j += 1;
    }
}

/// Zero-pack direct AVX2+FMA 4x8 f64 GEMM for small row-major matrices (m, n, k <= 64).
/// Eliminates scratch TLS lookup, A/B packing copies, and edge-tile stack spills
/// (4 divides 64 cleanly; B's k x 8 strip stays L1d-resident across all row strips).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn gemm_small_f64_avx2(m: usize, n: usize, k: usize, a: MatRef<f64>, b: MatRef<f64>, c: *mut f64, ldc: usize) {
    use std::arch::x86_64::*;
    let ars = a.rs;
    let brs = b.rs;
    let mut j = 0;
    while j + 8 <= n {
        let mut i = 0;
        while i + 4 <= m {
            let a0 = a.ptr.offset(i as isize * ars);
            let a1 = a.ptr.offset((i + 1) as isize * ars);
            let a2 = a.ptr.offset((i + 2) as isize * ars);
            let a3 = a.ptr.offset((i + 3) as isize * ars);
            let mut bp = b.ptr.add(j);
            let (mut c00, mut c01) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c10, mut c11) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c20, mut c21) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c30, mut c31) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            macro_rules! step_s64 {
                ($p:expr) => {{
                    let b0 = _mm256_loadu_pd(bp);
                    let b1 = _mm256_loadu_pd(bp.add(4));
                    let v0 = _mm256_broadcast_sd(&*a0.add($p));
                    c00 = _mm256_fmadd_pd(v0, b0, c00);
                    c01 = _mm256_fmadd_pd(v0, b1, c01);
                    let v1 = _mm256_broadcast_sd(&*a1.add($p));
                    c10 = _mm256_fmadd_pd(v1, b0, c10);
                    c11 = _mm256_fmadd_pd(v1, b1, c11);
                    let v2 = _mm256_broadcast_sd(&*a2.add($p));
                    c20 = _mm256_fmadd_pd(v2, b0, c20);
                    c21 = _mm256_fmadd_pd(v2, b1, c21);
                    let v3 = _mm256_broadcast_sd(&*a3.add($p));
                    c30 = _mm256_fmadd_pd(v3, b0, c30);
                    c31 = _mm256_fmadd_pd(v3, b1, c31);
                    bp = bp.offset(brs);
                }};
            }
            let mut p = 0;
            while p + 4 <= k {
                step_s64!(p);
                step_s64!(p + 1);
                step_s64!(p + 2);
                step_s64!(p + 3);
                p += 4;
            }
            while p < k {
                step_s64!(p);
                p += 1;
            }
            _mm256_storeu_pd(c.add(i * ldc + j), c00);
            _mm256_storeu_pd(c.add(i * ldc + j + 4), c01);
            _mm256_storeu_pd(c.add((i + 1) * ldc + j), c10);
            _mm256_storeu_pd(c.add((i + 1) * ldc + j + 4), c11);
            _mm256_storeu_pd(c.add((i + 2) * ldc + j), c20);
            _mm256_storeu_pd(c.add((i + 2) * ldc + j + 4), c21);
            _mm256_storeu_pd(c.add((i + 3) * ldc + j), c30);
            _mm256_storeu_pd(c.add((i + 3) * ldc + j + 4), c31);
            i += 4;
        }
        while i < m {
            let a0 = a.ptr.offset(i as isize * ars);
            let mut bp = b.ptr.add(j);
            let (mut c00, mut c01) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            for p in 0..k {
                let v0 = _mm256_broadcast_sd(&*a0.add(p));
                c00 = _mm256_fmadd_pd(v0, _mm256_loadu_pd(bp), c00);
                c01 = _mm256_fmadd_pd(v0, _mm256_loadu_pd(bp.add(4)), c01);
                bp = bp.offset(brs);
            }
            _mm256_storeu_pd(c.add(i * ldc + j), c00);
            _mm256_storeu_pd(c.add(i * ldc + j + 4), c01);
            i += 1;
        }
        j += 8;
    }
    if j + 4 <= n {
        let mut i = 0;
        while i + 4 <= m {
            let a0 = a.ptr.offset(i as isize * ars);
            let a1 = a.ptr.offset((i + 1) as isize * ars);
            let a2 = a.ptr.offset((i + 2) as isize * ars);
            let a3 = a.ptr.offset((i + 3) as isize * ars);
            let mut bp = b.ptr.add(j);
            let (mut c0, mut c1, mut c2, mut c3) = (_mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd());
            for p in 0..k {
                let b0 = _mm256_loadu_pd(bp);
                c0 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a0.add(p)), b0, c0);
                c1 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a1.add(p)), b0, c1);
                c2 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a2.add(p)), b0, c2);
                c3 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a3.add(p)), b0, c3);
                bp = bp.offset(brs);
            }
            _mm256_storeu_pd(c.add(i * ldc + j), c0);
            _mm256_storeu_pd(c.add((i + 1) * ldc + j), c1);
            _mm256_storeu_pd(c.add((i + 2) * ldc + j), c2);
            _mm256_storeu_pd(c.add((i + 3) * ldc + j), c3);
            i += 4;
        }
        while i < m {
            let a0 = a.ptr.offset(i as isize * ars);
            let mut bp = b.ptr.add(j);
            let mut c0 = _mm256_setzero_pd();
            for p in 0..k {
                c0 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a0.add(p)), _mm256_loadu_pd(bp), c0);
                bp = bp.offset(brs);
            }
            _mm256_storeu_pd(c.add(i * ldc + j), c0);
            i += 1;
        }
        j += 4;
    }
    while j < n {
        for i in 0..m {
            let a0 = a.ptr.offset(i as isize * ars);
            let mut bp = b.ptr.add(j);
            let mut s = 0.0f64;
            for p in 0..k {
                s = (*a0.add(p)).mul_add(*bp, s);
                bp = bp.offset(brs);
            }
            *c.add(i * ldc + j) = s;
        }
        j += 1;
    }
}

/// Zero-pack direct AVX2+FMA 4x16 f32 GEMM for small row-major matrices (m, n, k <= 64).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn gemm_small_f32_avx2(m: usize, n: usize, k: usize, a: MatRef<f32>, b: MatRef<f32>, c: *mut f32, ldc: usize) {
    use std::arch::x86_64::*;
    let ars = a.rs;
    let brs = b.rs;
    let mut j = 0;
    while j + 16 <= n {
        let mut i = 0;
        while i + 4 <= m {
            let a0 = a.ptr.offset(i as isize * ars);
            let a1 = a.ptr.offset((i + 1) as isize * ars);
            let a2 = a.ptr.offset((i + 2) as isize * ars);
            let a3 = a.ptr.offset((i + 3) as isize * ars);
            let mut bp = b.ptr.add(j);
            let (mut c00, mut c01) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c10, mut c11) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c20, mut c21) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c30, mut c31) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            macro_rules! step_s32 {
                ($p:expr) => {{
                    let b0 = _mm256_loadu_ps(bp);
                    let b1 = _mm256_loadu_ps(bp.add(8));
                    let v0 = _mm256_broadcast_ss(&*a0.add($p));
                    c00 = _mm256_fmadd_ps(v0, b0, c00);
                    c01 = _mm256_fmadd_ps(v0, b1, c01);
                    let v1 = _mm256_broadcast_ss(&*a1.add($p));
                    c10 = _mm256_fmadd_ps(v1, b0, c10);
                    c11 = _mm256_fmadd_ps(v1, b1, c11);
                    let v2 = _mm256_broadcast_ss(&*a2.add($p));
                    c20 = _mm256_fmadd_ps(v2, b0, c20);
                    c21 = _mm256_fmadd_ps(v2, b1, c21);
                    let v3 = _mm256_broadcast_ss(&*a3.add($p));
                    c30 = _mm256_fmadd_ps(v3, b0, c30);
                    c31 = _mm256_fmadd_ps(v3, b1, c31);
                    bp = bp.offset(brs);
                }};
            }
            let mut p = 0;
            while p + 4 <= k {
                step_s32!(p);
                step_s32!(p + 1);
                step_s32!(p + 2);
                step_s32!(p + 3);
                p += 4;
            }
            while p < k {
                step_s32!(p);
                p += 1;
            }
            _mm256_storeu_ps(c.add(i * ldc + j), c00);
            _mm256_storeu_ps(c.add(i * ldc + j + 8), c01);
            _mm256_storeu_ps(c.add((i + 1) * ldc + j), c10);
            _mm256_storeu_ps(c.add((i + 1) * ldc + j + 8), c11);
            _mm256_storeu_ps(c.add((i + 2) * ldc + j), c20);
            _mm256_storeu_ps(c.add((i + 2) * ldc + j + 8), c21);
            _mm256_storeu_ps(c.add((i + 3) * ldc + j), c30);
            _mm256_storeu_ps(c.add((i + 3) * ldc + j + 8), c31);
            i += 4;
        }
        while i < m {
            let a0 = a.ptr.offset(i as isize * ars);
            let mut bp = b.ptr.add(j);
            let (mut c00, mut c01) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            for p in 0..k {
                let v0 = _mm256_broadcast_ss(&*a0.add(p));
                c00 = _mm256_fmadd_ps(v0, _mm256_loadu_ps(bp), c00);
                c01 = _mm256_fmadd_ps(v0, _mm256_loadu_ps(bp.add(8)), c01);
                bp = bp.offset(brs);
            }
            _mm256_storeu_ps(c.add(i * ldc + j), c00);
            _mm256_storeu_ps(c.add(i * ldc + j + 8), c01);
            i += 1;
        }
        j += 16;
    }
    if j + 8 <= n {
        let mut i = 0;
        while i + 4 <= m {
            let a0 = a.ptr.offset(i as isize * ars);
            let a1 = a.ptr.offset((i + 1) as isize * ars);
            let a2 = a.ptr.offset((i + 2) as isize * ars);
            let a3 = a.ptr.offset((i + 3) as isize * ars);
            let mut bp = b.ptr.add(j);
            let (mut c0, mut c1, mut c2, mut c3) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps());
            for p in 0..k {
                let b0 = _mm256_loadu_ps(bp);
                c0 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a0.add(p)), b0, c0);
                c1 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a1.add(p)), b0, c1);
                c2 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a2.add(p)), b0, c2);
                c3 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a3.add(p)), b0, c3);
                bp = bp.offset(brs);
            }
            _mm256_storeu_ps(c.add(i * ldc + j), c0);
            _mm256_storeu_ps(c.add((i + 1) * ldc + j), c1);
            _mm256_storeu_ps(c.add((i + 2) * ldc + j), c2);
            _mm256_storeu_ps(c.add((i + 3) * ldc + j), c3);
            i += 4;
        }
        while i < m {
            let a0 = a.ptr.offset(i as isize * ars);
            let mut bp = b.ptr.add(j);
            let mut c0 = _mm256_setzero_ps();
            for p in 0..k {
                c0 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a0.add(p)), _mm256_loadu_ps(bp), c0);
                bp = bp.offset(brs);
            }
            _mm256_storeu_ps(c.add(i * ldc + j), c0);
            i += 1;
        }
        j += 8;
    }
    while j < n {
        for i in 0..m {
            let a0 = a.ptr.offset(i as isize * ars);
            let mut bp = b.ptr.add(j);
            let mut s = 0.0f32;
            for p in 0..k {
                s = (*a0.add(p)).mul_add(*bp, s);
                bp = bp.offset(brs);
            }
            *c.add(i * ldc + j) = s;
        }
        j += 1;
    }
}

/// AVX2 6x4 transpose-packing for row-major `f64` A panels (MR = 6).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn pack_a_f64_avx2(a: MatRef<f64>, i0: usize, mc: usize, pc: usize, kc: usize, dst: *mut f64) {
    use std::arch::x86_64::*;
    if a.cs != 1 {
        return pack_a(a, i0, mc, pc, kc, dst);
    }
    let mut d = dst;
    let mut ir = 0;
    while ir + 6 <= mc {
        let r0 = a.at(i0 + ir, pc);
        let r1 = a.at(i0 + ir + 1, pc);
        let r2 = a.at(i0 + ir + 2, pc);
        let r3 = a.at(i0 + ir + 3, pc);
        let r4 = a.at(i0 + ir + 4, pc);
        let r5 = a.at(i0 + ir + 5, pc);
        let mut p = 0;
        while p + 4 <= kc {
            // Transpose 4x4 block of rows 0..4 in registers.
            let v0 = _mm256_loadu_pd(r0.add(p));
            let v1 = _mm256_loadu_pd(r1.add(p));
            let v2 = _mm256_loadu_pd(r2.add(p));
            let v3 = _mm256_loadu_pd(r3.add(p));
            let t0 = _mm256_unpacklo_pd(v0, v1); // [a00, a10, a02, a12]
            let t1 = _mm256_unpackhi_pd(v0, v1); // [a01, a11, a03, a13]
            let t2 = _mm256_unpacklo_pd(v2, v3); // [a20, a30, a22, a32]
            let t3 = _mm256_unpackhi_pd(v2, v3); // [a21, a31, a23, a33]
            let c0 = _mm256_permute2f128_pd(t0, t2, 0x20); // [a00, a10, a20, a30]
            let c1 = _mm256_permute2f128_pd(t1, t3, 0x20); // [a01, a11, a21, a31]
            let c2 = _mm256_permute2f128_pd(t0, t2, 0x31); // [a02, a12, a22, a32]
            let c3 = _mm256_permute2f128_pd(t1, t3, 0x31); // [a03, a13, a23, a33]
            let v4 = _mm256_loadu_pd(r4.add(p));
            let v5 = _mm256_loadu_pd(r5.add(p));
            let u0 = _mm256_unpacklo_pd(v4, v5); // [a40, a50, a42, a52]
            let u1 = _mm256_unpackhi_pd(v4, v5); // [a41, a51, a43, a53]
            _mm256_storeu_pd(d, c0);
            _mm_storeu_pd(d.add(4), _mm256_castpd256_pd128(u0));
            _mm256_storeu_pd(d.add(6), c1);
            _mm_storeu_pd(d.add(10), _mm256_castpd256_pd128(u1));
            _mm256_storeu_pd(d.add(12), c2);
            _mm_storeu_pd(d.add(16), _mm256_extractf128_pd(u0, 1));
            _mm256_storeu_pd(d.add(18), c3);
            _mm_storeu_pd(d.add(22), _mm256_extractf128_pd(u1, 1));
            d = d.add(24);
            p += 4;
        }
        while p < kc {
            *d = *r0.add(p);
            *d.add(1) = *r1.add(p);
            *d.add(2) = *r2.add(p);
            *d.add(3) = *r3.add(p);
            *d.add(4) = *r4.add(p);
            *d.add(5) = *r5.add(p);
            d = d.add(6);
            p += 1;
        }
        ir += 6;
    }
    if ir < mc {
        pack_a(a, i0 + ir, mc - ir, pc, kc, d);
    }
}

/// AVX2 6x4 transpose-packing for row-major `f32` A panels (MR = 6).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn pack_a_f32_avx2(a: MatRef<f32>, i0: usize, mc: usize, pc: usize, kc: usize, dst: *mut f32) {
    use std::arch::x86_64::*;
    if a.cs != 1 {
        return pack_a(a, i0, mc, pc, kc, dst);
    }
    let mut d = dst;
    let mut ir = 0;
    while ir + 6 <= mc {
        let r0 = a.at(i0 + ir, pc);
        let r1 = a.at(i0 + ir + 1, pc);
        let r2 = a.at(i0 + ir + 2, pc);
        let r3 = a.at(i0 + ir + 3, pc);
        let r4 = a.at(i0 + ir + 4, pc);
        let r5 = a.at(i0 + ir + 5, pc);
        let mut p = 0;
        while p + 4 <= kc {
            let v0 = _mm_loadu_ps(r0.add(p));
            let v1 = _mm_loadu_ps(r1.add(p));
            let v2 = _mm_loadu_ps(r2.add(p));
            let v3 = _mm_loadu_ps(r3.add(p));
            let t0 = _mm_unpacklo_ps(v0, v1);
            let t1 = _mm_unpackhi_ps(v0, v1);
            let t2 = _mm_unpacklo_ps(v2, v3);
            let t3 = _mm_unpackhi_ps(v2, v3);
            let c0 = _mm_movelh_ps(t0, t2);
            let c1 = _mm_movehl_ps(t2, t0);
            let c2 = _mm_movelh_ps(t1, t3);
            let c3 = _mm_movehl_ps(t3, t1);
            _mm_storeu_ps(d, c0);
            *d.add(4) = *r4.add(p);
            *d.add(5) = *r5.add(p);
            _mm_storeu_ps(d.add(6), c1);
            *d.add(10) = *r4.add(p + 1);
            *d.add(11) = *r5.add(p + 1);
            _mm_storeu_ps(d.add(12), c2);
            *d.add(16) = *r4.add(p + 2);
            *d.add(17) = *r5.add(p + 2);
            _mm_storeu_ps(d.add(18), c3);
            *d.add(22) = *r4.add(p + 3);
            *d.add(23) = *r5.add(p + 3);
            d = d.add(24);
            p += 4;
        }
        while p < kc {
            *d = *r0.add(p);
            *d.add(1) = *r1.add(p);
            *d.add(2) = *r2.add(p);
            *d.add(3) = *r3.add(p);
            *d.add(4) = *r4.add(p);
            *d.add(5) = *r5.add(p);
            d = d.add(6);
            p += 1;
        }
        ir += 6;
    }
    if ir < mc {
        pack_a(a, i0 + ir, mc - ir, pc, kc, d);
    }
}

unsafe fn kernel_f32_portable_ep(
    kc: usize,
    a: *const f32,
    b: *const f32,
    c: *mut f32,
    ldc: usize,
    acc: bool,
    mr: usize,
    nr: usize,
    ep: Option<GemmEpilogue<'_, f32>>,
) {
    kernel_f32_portable(kc, a, b, c, ldc, acc, mr, nr);
    if let Some(ep) = ep {
        ep.tile(c, ldc, mr, nr);
    }
}

unsafe fn kernel_f64_portable_ep(
    kc: usize,
    a: *const f64,
    b: *const f64,
    c: *mut f64,
    ldc: usize,
    acc: bool,
    mr: usize,
    nr: usize,
    ep: Option<GemmEpilogue<'_, f64>>,
) {
    kernel_f64_portable(kc, a, b, c, ldc, acc, mr, nr);
    if let Some(ep) = ep {
        ep.tile(c, ldc, mr, nr);
    }
}

impl GemmElem for f32 {
    unsafe fn kernel_epilogue(
        kc: usize,
        a: *const Self,
        b: *const Self,
        c: *mut Self,
        ldc: usize,
        acc: bool,
        mr: usize,
        nr: usize,
        ep: Option<GemmEpilogue<'_, Self>>,
    ) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f32_avx2(kc, a, b, c, ldc, acc, mr, nr, ep);
        }
        kernel_f32_portable_ep(kc, a, b, c, ldc, acc, mr, nr, ep);
    }
    fn resolve_kernel() -> unsafe fn(usize, *const Self, *const Self, *mut Self, usize, bool, usize, usize, Option<GemmEpilogue<'_, Self>>) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f32_avx2;
        }
        kernel_f32_portable_ep
    }
    unsafe fn pack_a_fast(a: MatRef<Self>, i0: usize, mc: usize, pc: usize, kc: usize, dst: *mut Self) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return pack_a_f32_avx2(a, i0, mc, pc, kc, dst);
        }
        pack_a(a, i0, mc, pc, kc, dst);
    }
    #[allow(unused_variables)]
    unsafe fn try_fast_path(
        m: usize,
        n: usize,
        k: usize,
        a: MatRef<Self>,
        b: MatRef<Self>,
        c: *mut Self,
        ldc: usize,
        epilogue: Option<GemmEpilogue<'_, Self>>,
    ) -> bool {
        if epilogue.is_some() {
            return false;
        }
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            if m == 1 && n == 1 && a.cs == 1 && b.rs == 1 {
                *c = dot_f32_avx2(a.ptr, b.ptr, k);
                return true;
            }
            if n == 1 && a.cs == 1 && b.rs == 1 {
                gemv_matvec_f32_avx2(m, k, a, b.ptr, c, ldc);
                return true;
            }
            if m == 1 && b.cs == 1 {
                gemv_vecmat_f32_avx2(n, k, a, b, c);
                return true;
            }
            if m <= 64 && n <= 64 && k <= 64 && a.cs == 1 && b.cs == 1 {
                gemm_small_f32_avx2(m, n, k, a, b, c, ldc);
                return true;
            }
        }
        false
    }
    #[cfg(feature = "blas")]
    unsafe fn try_blas(m: usize, n: usize, k: usize, a: MatRef<Self>, b: MatRef<Self>, c: *mut Self, ldc: usize) -> bool {
        crate::blas::sgemm(m, n, k, a, b, c, ldc)
    }
    const MR: usize = 6;
    const NR: usize = 16;
    const KC: usize = 256;
    const MC: usize = 144;
    const NC: usize = 2048;
    #[inline]
    unsafe fn kernel(kc: usize, a: *const f32, b: *const f32, c: *mut f32, ldc: usize, acc: bool, mr: usize, nr: usize) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f32_avx2(kc, a, b, c, ldc, acc, mr, nr, None);
        }
        kernel_f32_portable(kc, a, b, c, ldc, acc, mr, nr)
    }
}

impl GemmElem for f64 {
    unsafe fn kernel_epilogue(
        kc: usize,
        a: *const Self,
        b: *const Self,
        c: *mut Self,
        ldc: usize,
        acc: bool,
        mr: usize,
        nr: usize,
        ep: Option<GemmEpilogue<'_, Self>>,
    ) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f64_avx2(kc, a, b, c, ldc, acc, mr, nr, ep);
        }
        kernel_f64_portable_ep(kc, a, b, c, ldc, acc, mr, nr, ep);
    }
    fn resolve_kernel() -> unsafe fn(usize, *const Self, *const Self, *mut Self, usize, bool, usize, usize, Option<GemmEpilogue<'_, Self>>) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f64_avx2;
        }
        kernel_f64_portable_ep
    }
    unsafe fn pack_a_fast(a: MatRef<Self>, i0: usize, mc: usize, pc: usize, kc: usize, dst: *mut Self) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return pack_a_f64_avx2(a, i0, mc, pc, kc, dst);
        }
        pack_a(a, i0, mc, pc, kc, dst);
    }
    #[allow(unused_variables)]
    unsafe fn try_fast_path(
        m: usize,
        n: usize,
        k: usize,
        a: MatRef<Self>,
        b: MatRef<Self>,
        c: *mut Self,
        ldc: usize,
        epilogue: Option<GemmEpilogue<'_, Self>>,
    ) -> bool {
        if epilogue.is_some() {
            return false;
        }
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            if m == 1 && n == 1 && a.cs == 1 && b.rs == 1 {
                *c = dot_f64_avx2(a.ptr, b.ptr, k);
                return true;
            }
            if n == 1 && a.cs == 1 && b.rs == 1 {
                gemv_matvec_f64_avx2(m, k, a, b.ptr, c, ldc);
                return true;
            }
            if m == 1 && b.cs == 1 {
                gemv_vecmat_f64_avx2(n, k, a, b, c);
                return true;
            }
            if m <= 64 && n <= 64 && k <= 64 && a.cs == 1 && b.cs == 1 {
                gemm_small_f64_avx2(m, n, k, a, b, c, ldc);
                return true;
            }
        }
        false
    }
    #[cfg(feature = "blas")]
    unsafe fn try_blas(m: usize, n: usize, k: usize, a: MatRef<Self>, b: MatRef<Self>, c: *mut Self, ldc: usize) -> bool {
        crate::blas::dgemm(m, n, k, a, b, c, ldc)
    }
    const MR: usize = 6;
    const NR: usize = 8;
    const KC: usize = 256;
    const MC: usize = 96;
    const NC: usize = 1024;
    #[inline]
    unsafe fn kernel(kc: usize, a: *const f64, b: *const f64, c: *mut f64, ldc: usize, acc: bool, mr: usize, nr: usize) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f64_avx2(kc, a, b, c, ldc, acc, mr, nr, None);
        }
        kernel_f64_portable(kc, a, b, c, ldc, acc, mr, nr)
    }
}

impl GemmElem for i32 {
    const MR: usize = 4;
    const NR: usize = 8;
    const KC: usize = 256;
    const MC: usize = 96;
    const NC: usize = 256;
    #[inline]
    unsafe fn kernel(kc: usize, a: *const i32, b: *const i32, c: *mut i32, ldc: usize, acc: bool, mr: usize, nr: usize) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_i32_avx2(kc, a, b, c, ldc, acc, mr, nr);
        }
        kernel_i32_portable(kc, a, b, c, ldc, acc, mr, nr)
    }
}

impl GemmElem for i64 {
    const MR: usize = 4;
    const NR: usize = 4;
    const KC: usize = 256;
    const MC: usize = 96;
    const NC: usize = 256;
    #[inline]
    unsafe fn kernel(kc: usize, a: *const i64, b: *const i64, c: *mut i64, ldc: usize, acc: bool, mr: usize, nr: usize) {
        kernel_i64_portable(kc, a, b, c, ldc, acc, mr, nr)
    }
}

thread_local! {
    static SCRATCH_A: RefCell<ABuf<u8>> = RefCell::new(ABuf::zeroed(0));
    static SCRATCH_B: RefCell<ABuf<u8>> = RefCell::new(ABuf::zeroed(0));
}

fn with_scratch_a<R>(bytes: usize, f: impl FnOnce(*mut u8) -> R) -> R {
    SCRATCH_A.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() < bytes {
            *s = ABuf::zeroed(bytes.next_power_of_two());
        }
        f(s.as_mut_ptr())
    })
}

fn with_scratch_b<R>(bytes: usize, f: impl FnOnce(*mut u8) -> R) -> R {
    SCRATCH_B.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() < bytes {
            *s = ABuf::zeroed(bytes.next_power_of_two());
        }
        f(s.as_mut_ptr())
    })
}

/// Pack one NR-wide panel of B (rows `pc..pc+kc`, cols `j0 + jr..j0 + jr + nre`).
#[inline(always)]
unsafe fn pack_b_panel<T: GemmElem>(b: MatRef<T>, pc: usize, kc: usize, col0: usize, nre: usize, dst: *mut T) {
    let nr = T::NR;
    let mut d = dst;
    if b.cs == 1 && nre == nr {
        for p in 0..kc {
            let src = b.at(pc + p, col0);
            std::ptr::copy_nonoverlapping(src, d, nr);
            d = d.add(nr);
        }
    } else {
        for p in 0..kc {
            let src = b.at(pc + p, col0);
            for j in 0..nre {
                *d.add(j) = *src.offset(j as isize * b.cs);
            }
            for j in nre..nr {
                *d.add(j) = T::zero();
            }
            d = d.add(nr);
        }
    }
}

/// Pack `kc x nc` of B (rows `pc..`, cols `j0..`) into NR-wide panels, zero padded.
unsafe fn pack_b<T: GemmElem>(b: MatRef<T>, pc: usize, kc: usize, j0: usize, nc: usize, dst: *mut T) {
    let nr = T::NR;
    let mut jr = 0;
    while jr < nc {
        let nre = nr.min(nc - jr);
        pack_b_panel(b, pc, kc, j0 + jr, nre, dst.add(jr * kc));
        jr += nr;
    }
}

/// Pack `mc x kc` of A (rows `i0..`, cols `pc..`) into MR-tall panels, zero padded.
unsafe fn pack_a<T: GemmElem>(a: MatRef<T>, i0: usize, mc: usize, pc: usize, kc: usize, dst: *mut T) {
    let mr = T::MR;
    let mut d = dst;
    let mut ir = 0;
    while ir < mc {
        let mre = mr.min(mc - ir);
        if a.cs == 1 {
            for i in 0..mre {
                let src = a.at(i0 + ir + i, pc);
                for p in 0..kc {
                    *d.add(p * mr + i) = *src.add(p);
                }
            }
            for i in mre..mr {
                for p in 0..kc {
                    *d.add(p * mr + i) = T::zero();
                }
            }
        } else {
            for p in 0..kc {
                let src = a.at(i0 + ir, pc + p);
                for i in 0..mr {
                    *d.add(p * mr + i) = if i < mre { *src.offset(i as isize * a.rs) } else { T::zero() };
                }
            }
        }
        d = d.add(mr * kc);
        ir += mr;
    }
}

/// Run micro-tiles over one packed A block (`mce x kc`) and a slice of packed B (`kc x jr_len`),
/// using a hoisted microkernel function pointer (no per-tile CPU feature check).
#[allow(clippy::too_many_arguments)]
#[inline]
unsafe fn run_gebp<T: GemmElem>(
    kc: usize,
    ap: *const T,
    bp: *const T,
    c: *mut T,
    ldc: usize,
    i0: usize,
    mce: usize,
    j0: usize,
    jr_start: usize,
    jr_end: usize,
    accumulate: bool,
    epilogue: Option<GemmEpilogue<'_, T>>,
    kfn: unsafe fn(usize, *const T, *const T, *mut T, usize, bool, usize, usize, Option<GemmEpilogue<'_, T>>),
) {
    let (mr, nr) = (T::MR, T::NR);
    let mut jr = jr_start;
    while jr < jr_end {
        let nre = nr.min(jr_end - jr);
        let ep = epilogue.map(|e| e.at_column(j0 + jr));
        let bp_panel = bp.add(jr * kc);
        let mut ir = 0;
        while ir < mce {
            let mre = mr.min(mce - ir);
            kfn(
                kc,
                ap.add(ir * kc),
                bp_panel,
                c.add((i0 + ir) * ldc + j0 + jr),
                ldc,
                accumulate,
                mre,
                nre,
                ep,
            );
            ir += mr;
        }
        jr += nr;
    }
}

/// Work (m*n*k) above which GEMM uses the thread pool. A 64x64x64 product takes tens of
/// microseconds on one core, about what waking and joining the pool costs; on a busy machine
/// the pool made it 1.5x-3x slower (bench/sandbox `tensor`, December 2026), so products up to
/// 96^3 stay on the calling thread.
pub(crate) const PAR_GEMM: usize = 96 * 96 * 96;

/// `C = A * B` where A is `m x k`, B is `k x n` (any strides) and C is a
/// row-major `m x n` buffer with row stride `ldc`. C is overwritten.
///
/// # Safety
/// The pointers must be valid for the given shapes and strides, and C must
/// not alias A or B.
#[allow(clippy::too_many_arguments)]
pub unsafe fn gemm<T: GemmElem>(m: usize, n: usize, k: usize, a: MatRef<T>, b: MatRef<T>, c: *mut T, ldc: usize) {
    gemm_execute(m, n, k, a, b, c, ldc, None)
}

/// GEMM with optional column bias and activation fused into its final stores.
/// This uses the packed kernels, bypassing optional BLAS because its API does
/// not support register epilogues.
///
/// # Safety
/// Same contract as `gemm`. Bias must have at least `n` elements and not alias C.
#[allow(clippy::too_many_arguments)]
pub unsafe fn gemm_epilogue<T: GemmElem>(
    m: usize,
    n: usize,
    k: usize,
    a: MatRef<T>,
    b: MatRef<T>,
    c: *mut T,
    ldc: usize,
    epilogue: GemmEpilogue<'_, T>,
) {
    gemm_execute(m, n, k, a, b, c, ldc, Some(epilogue))
}

#[allow(clippy::too_many_arguments)]
unsafe fn gemm_execute<T: GemmElem>(
    m: usize,
    n: usize,
    k: usize,
    a: MatRef<T>,
    b: MatRef<T>,
    c: *mut T,
    ldc: usize,
    epilogue: Option<GemmEpilogue<'_, T>>,
) {
    if m == 0 || n == 0 {
        return;
    }
    if k == 0 {
        for i in 0..m {
            for j in 0..n {
                *c.add(i * ldc + j) = epilogue.map_or(T::zero(), |ep| ep.value(T::zero(), j));
            }
        }
        return;
    }
    if T::try_fast_path(m, n, k, a, b, c, ldc, epilogue) {
        return;
    }
    if epilogue.is_none() && T::try_blas(m, n, k, a, b, c, ldc) {
        return;
    }
    let work = m.saturating_mul(n).saturating_mul(k);
    // Keep sandboxed (memory-metered) runs strictly on the calling thread so
    // every scratch allocation stays accounted to the sandbox's thread-local meter.
    let avail_threads = if crate::budget::is_active() { 1 } else { pool::num_threads() };
    let use_threads = if avail_threads > 1 && work >= PAR_GEMM {
        (work / PAR_GEMM).clamp(1, avail_threads)
    } else {
        1
    };
    let par = use_threads > 1;
    let kfn = T::resolve_kernel();
    let (mr, nr) = (T::MR, T::NR);
    let sz = std::mem::size_of::<T>();
    let nc_max = T::NC.min(n.div_ceil(nr) * nr);
    let kc_max = T::KC.min(k);
    let b_bytes = nc_max.div_ceil(nr) * nr * kc_max * sz + 64;
    let cptr = SyncPtr(c);

    // Canonical Goto/BLIS loop nest:
    //   jc (L3 N-slice) -> pc (K-slice) -> pack_b ONCE (shared in L3!)
    //   -> ic (parallel L2 M-slice, pack_a ONCE per ic) -> jr -> ir -> microkernel.
    with_scratch_b(b_bytes, |bp_raw| {
        let bp = bp_raw as *mut T;
        let bp_sync = SyncPtr(bp);
        let mut jc = 0;
        while jc < n {
            let nce = T::NC.min(n - jc);
            let mut pc = 0;
            while pc < k {
                let kce = T::KC.min(k - pc);
                let acc = pc > 0;
                let ep = if pc + kce == k { epilogue } else { None };
                // Pack B[pc..pc+kce, jc..jc+nce] ONCE for all M blocks!
                let n_panels = nce.div_ceil(nr);
                if par && n_panels >= 4 && nce * kce >= 32_768 {
                    let per = n_panels.div_ceil(use_threads).max(1);
                    let tasks = n_panels.div_ceil(per);
                    pool::global().parallel_for_limited(tasks, use_threads, &|t| {
                        let p0 = t * per;
                        let p1 = (p0 + per).min(n_panels);
                        for panel in p0..p1 {
                            let jr = panel * nr;
                            let nre = nr.min(nce - jr);
                            pack_b_panel(b, pc, kce, jc + jr, nre, bp_sync.get().add(jr * kce));
                        }
                    });
                } else {
                    pack_b(b, pc, kce, jc, nce, bp);
                }

                // Choose MC so each active thread gets at least one M block when possible.
                let mut mc = T::MC.min(m.div_ceil(mr) * mr);
                if par {
                    while m.div_ceil(mc) < use_threads && mc > 2 * mr {
                        mc = (mc / 2).div_ceil(mr) * mr;
                    }
                }
                let tm = m.div_ceil(mc);
                // When M is very small (tm < use_threads) and N has many panels, split jr across threads.
                let tn_sub = if par && tm < use_threads && n_panels >= 2 {
                    (use_threads / tm).min(n_panels)
                } else {
                    1
                };
                let total_tasks = tm * tn_sub;
                let run_task = |t: usize| {
                    let (ti, tj) = (t / tn_sub, t % tn_sub);
                    let i0 = ti * mc;
                    let mce = mc.min(m - i0);
                    let panels_per = n_panels.div_ceil(tn_sub);
                    let jr_start = (tj * panels_per * nr).min(nce);
                    let jr_end = ((tj + 1) * panels_per * nr).min(nce);
                    if jr_start >= jr_end {
                        return;
                    }
                    let a_bytes = mce.div_ceil(mr) * mr * kce * sz + 64;
                    with_scratch_a(a_bytes, |ap_raw| {
                        let ap = ap_raw as *mut T;
                        T::pack_a_fast(a, i0, mce, pc, kce, ap);
                        run_gebp(
                            kce,
                            ap,
                            bp_sync.get() as *const T,
                            cptr.get(),
                            ldc,
                            i0,
                            mce,
                            jc,
                            jr_start,
                            jr_end,
                            acc,
                            ep,
                            kfn,
                        );
                    });
                };
                if par && total_tasks > 1 {
                    pool::global().parallel_for_limited(total_tasks, use_threads, &run_task);
                } else {
                    for t in 0..total_tasks {
                        run_task(t);
                    }
                }
                pc += kce;
            }
            jc += nce;
        }
    });
}

/// Safe wrapper for contiguous row-major slices: `c = a (m x k) * b (k x n)`.
pub fn gemm_slices<T: GemmElem>(m: usize, n: usize, k: usize, a: &[T], b: &[T], c: &mut [T]) {
    assert!(
        a.len() >= m * k && b.len() >= k * n && c.len() >= m * n,
        "gemm_slices: buffer too small"
    );
    unsafe {
        gemm(
            m,
            n,
            k,
            MatRef {
                ptr: a.as_ptr(),
                rs: k as isize,
                cs: 1,
            },
            MatRef {
                ptr: b.as_ptr(),
                rs: n as isize,
                cs: 1,
            },
            c.as_mut_ptr(),
            n,
        )
    }
}

/// Safe row-major GEMM with a fused epilogue. Validates sizes before writing C.
pub fn gemm_epilogue_slices<T: GemmElem>(
    m: usize,
    n: usize,
    k: usize,
    a: &[T],
    b: &[T],
    c: &mut [T],
    epilogue: GemmEpilogue<'_, T>,
) -> crate::Result<()> {
    let fits = |x: usize, y: usize, len: usize| x.checked_mul(y).is_some_and(|size| size <= len);
    if !fits(m, k, a.len()) || !fits(k, n, b.len()) || !fits(m, n, c.len()) || epilogue.bias.is_some_and(|bias| bias.len() < n) {
        return Err(crate::TensorError::new(
            crate::ErrorKind::Shape,
            "gemm_epilogue_slices: buffer or bias too small (or size overflow)",
        ));
    }
    unsafe {
        gemm_epilogue(
            m,
            n,
            k,
            MatRef {
                ptr: a.as_ptr(),
                rs: k as isize,
                cs: 1,
            },
            MatRef {
                ptr: b.as_ptr(),
                rs: n as isize,
                cs: 1,
            },
            c.as_mut_ptr(),
            n,
            epilogue,
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn naive(m: usize, n: usize, k: usize, a: &[f64], b: &[f64]) -> Vec<f64> {
        let mut c = vec![0.0; m * n];
        for i in 0..m {
            for p in 0..k {
                for j in 0..n {
                    c[i * n + j] += a[i * k + p] * b[p * n + j];
                }
            }
        }
        c
    }

    #[test]
    fn gemm_matches_naive_many_shapes() {
        let mut rng = crate::rng::Rng::new(7);
        for &(m, n, k) in &[
            (1, 1, 1),
            (5, 7, 3),
            (6, 16, 1),
            (13, 33, 300),
            (97, 130, 257),
            (200, 70, 513),
            (0, 3, 4),
            (3, 3, 0),
        ] {
            let a: Vec<f64> = (0..m * k).map(|_| rng.normal()).collect();
            let b: Vec<f64> = (0..k * n).map(|_| rng.normal()).collect();
            let want = naive(m, n, k, &a, &b);
            let mut c64 = vec![9.0; m * n];
            gemm_slices(m, n, k, &a, &b, &mut c64);
            let af: Vec<f32> = a.iter().map(|&v| v as f32).collect();
            let bf: Vec<f32> = b.iter().map(|&v| v as f32).collect();
            let mut c32 = vec![9.0f32; m * n];
            gemm_slices(m, n, k, &af, &bf, &mut c32);
            for i in 0..m * n {
                assert!((c64[i] - want[i]).abs() < 1e-9, "f64 {m}x{n}x{k}");
                assert!(
                    (c32[i] as f64 - want[i]).abs() < 1e-3 * (k as f64).sqrt() + 1e-4,
                    "f32 {m}x{n}x{k} at {i}"
                );
            }
        }
    }

    #[test]
    fn gemm_strided_transposed() {
        // A^T stored row-major as (k x m); use strides to read it as (m x k).
        let (m, n, k) = (37, 41, 29);
        let mut rng = crate::rng::Rng::new(3);
        let at: Vec<f32> = (0..k * m).map(|_| rng.normal() as f32).collect();
        let bt: Vec<f32> = (0..n * k).map(|_| rng.normal() as f32).collect();
        let mut c = vec![0f32; m * n];
        unsafe {
            gemm(
                m,
                n,
                k,
                MatRef {
                    ptr: at.as_ptr(),
                    rs: 1,
                    cs: m as isize,
                },
                MatRef {
                    ptr: bt.as_ptr(),
                    rs: 1,
                    cs: k as isize,
                },
                c.as_mut_ptr(),
                n,
            );
        }
        for i in 0..m {
            for j in 0..n {
                let mut s = 0f64;
                for p in 0..k {
                    s += at[p * m + i] as f64 * bt[j * k + p] as f64;
                }
                assert!((c[i * n + j] as f64 - s).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn gemm_i32_exact() {
        let (m, n, k) = (9, 11, 13);
        let a: Vec<i32> = (0..m * k).map(|i| (i % 7) as i32 - 3).collect();
        let b: Vec<i32> = (0..k * n).map(|i| (i % 5) as i32 - 2).collect();
        let mut c = vec![0i32; m * n];
        gemm_slices(m, n, k, &a, &b, &mut c);
        for i in 0..m {
            for j in 0..n {
                let s: i32 = (0..k).map(|p| a[i * k + p] * b[p * n + j]).sum();
                assert_eq!(c[i * n + j], s);
            }
        }
    }
}
