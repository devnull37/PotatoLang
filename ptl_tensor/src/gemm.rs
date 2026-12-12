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
use std::sync::atomic::{AtomicBool, Ordering};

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
    /// Target multiply-adds (`m*n*k`) per active worker thread when scaling parallelism.
    const PAR_WORK_PER_THREAD: usize = 2 * 1024 * 1024;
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

    /// Microkernel with an optional final epilogue and optional in-register
    /// non-finite tracking (`bad_out = Some(&mut flag)` sets `*flag = true` if
    /// any stored element is NaN or infinite).
    ///
    /// # Safety
    /// Same buffer contract as `kernel_epilogue`.
    #[doc(hidden)]
    #[allow(clippy::too_many_arguments)]
    unsafe fn kernel_epilogue_checked(
        kc: usize,
        a: *const Self,
        b: *const Self,
        c: *mut Self,
        ldc: usize,
        accumulate: bool,
        mr: usize,
        nr: usize,
        epilogue: Option<GemmEpilogue<'_, Self>>,
        bad_out: Option<&mut bool>,
    ) {
        Self::kernel_epilogue(kc, a, b, c, ldc, accumulate, mr, nr, epilogue);
        if let Some(flag) = bad_out {
            if !*flag {
                for i in 0..mr {
                    for j in 0..nr {
                        if !(*c.add(i * ldc + j)).to_f64().is_finite() {
                            *flag = true;
                            return;
                        }
                    }
                }
            }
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
    /// `Some(any_nonfinite)` when handled (`any_nonfinite` is only computed when
    /// `check_finite` is true), or `None` when not handled.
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
        check_finite: bool,
    ) -> Option<bool> {
        None
    }

    /// Pack `mc x kc` of A into MR-tall panels (override for SIMD transpose packing).
    ///
    /// # Safety
    /// `dst` must hold `mc.div_ceil(MR) * MR * kc` elements.
    #[doc(hidden)]
    unsafe fn pack_a_fast(a: MatRef<Self>, i0: usize, mc: usize, pc: usize, kc: usize, dst: *mut Self) {
        pack_a(a, i0, mc, pc, kc, dst)
    }

    /// Pack one NR-wide panel of B (override for SIMD contiguous copy & transpose packing).
    ///
    /// # Safety
    /// `dst` must hold `kc * NR` elements.
    #[doc(hidden)]
    unsafe fn pack_b_panel_fast(b: MatRef<Self>, pc: usize, kc: usize, col0: usize, nre: usize, dst: *mut Self) {
        pack_b_panel(b, pc, kc, col0, nre, dst)
    }

    /// Resolve microkernel function pointer once per macro-panel (hoists CPU feature dispatch).
    #[doc(hidden)]
    fn resolve_kernel() -> unsafe fn(usize, *const Self, *const Self, *mut Self, usize, bool, usize, usize, Option<GemmEpilogue<'_, Self>>, Option<&mut bool>) {
        Self::kernel_epilogue_checked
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
/// software prefetching (A, B, and C rows), hoisted bias loads, fused finite
/// checking, and zero-spill partial-row stores.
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
    bad_out: Option<&mut bool>,
) {
    use std::arch::x86_64::*;
    // Prefetch output C rows to hide write-allocate misses when C exceeds L2.
    for i in 0..mr {
        _mm_prefetch(c.add(i * ldc) as *const i8, _MM_HINT_T0);
    }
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
    macro_rules! step_f64_off {
        ($aoff:expr, $boff:expr) => {{
            let b0 = _mm256_load_pd(bp.add($boff));
            let b1 = _mm256_load_pd(bp.add($boff + 4));
            let a0 = _mm256_broadcast_sd(&*ap.add($aoff));
            c00 = _mm256_fmadd_pd(a0, b0, c00);
            c01 = _mm256_fmadd_pd(a0, b1, c01);
            let a1 = _mm256_broadcast_sd(&*ap.add($aoff + 1));
            c10 = _mm256_fmadd_pd(a1, b0, c10);
            c11 = _mm256_fmadd_pd(a1, b1, c11);
            let a2 = _mm256_broadcast_sd(&*ap.add($aoff + 2));
            c20 = _mm256_fmadd_pd(a2, b0, c20);
            c21 = _mm256_fmadd_pd(a2, b1, c21);
            let a3 = _mm256_broadcast_sd(&*ap.add($aoff + 3));
            c30 = _mm256_fmadd_pd(a3, b0, c30);
            c31 = _mm256_fmadd_pd(a3, b1, c31);
            let a4 = _mm256_broadcast_sd(&*ap.add($aoff + 4));
            c40 = _mm256_fmadd_pd(a4, b0, c40);
            c41 = _mm256_fmadd_pd(a4, b1, c41);
            let a5 = _mm256_broadcast_sd(&*ap.add($aoff + 5));
            c50 = _mm256_fmadd_pd(a5, b0, c50);
            c51 = _mm256_fmadd_pd(a5, b1, c51);
        }};
    }
    let mut p = 0;
    while p + 4 <= kc {
        _mm_prefetch(bp.add(8 * 8) as *const i8, _MM_HINT_T0);
        _mm_prefetch(bp.add(8 * 10) as *const i8, _MM_HINT_T0);
        _mm_prefetch(ap.add(6 * 8) as *const i8, _MM_HINT_T0);
        step_f64_off!(0, 0);
        step_f64_off!(6, 8);
        step_f64_off!(12, 16);
        step_f64_off!(18, 24);
        ap = ap.add(24);
        bp = bp.add(32);
        p += 4;
    }
    while p < kc {
        step_f64_off!(0, 0);
        ap = ap.add(6);
        bp = bp.add(8);
        p += 1;
    }
    if mr == 6 && nr == 8 {
        let bias_vecs = epilogue.and_then(|ep| ep.bias).map(|bias| {
            (_mm256_loadu_pd(bias.as_ptr()), _mm256_loadu_pd(bias.as_ptr().add(4)))
        });
        let do_relu = epilogue.is_some_and(|ep| ep.activation == GemmActivation::Relu);
        let zero = _mm256_setzero_pd();
        let sign = _mm256_set1_pd(-0.0);
        let inf = _mm256_set1_pd(f64::INFINITY);
        let mut bad_v = _mm256_setzero_pd();
        let check = bad_out.is_some();
        let mut cp = c;
        macro_rules! store_row_f64 {
            ($r0:expr, $r1:expr) => {{
                let mut v0 = if accumulate { _mm256_add_pd(_mm256_loadu_pd(cp), $r0) } else { $r0 };
                let mut v1 = if accumulate { _mm256_add_pd(_mm256_loadu_pd(cp.add(4)), $r1) } else { $r1 };
                if let Some((bv0, bv1)) = bias_vecs {
                    v0 = _mm256_add_pd(v0, bv0);
                    v1 = _mm256_add_pd(v1, bv1);
                }
                if do_relu {
                    v0 = _mm256_and_pd(v0, _mm256_cmp_pd(v0, zero, _CMP_GT_OQ));
                    v1 = _mm256_and_pd(v1, _mm256_cmp_pd(v1, zero, _CMP_GT_OQ));
                }
                if check {
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, v0), inf, _CMP_NLT_UQ));
                    bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, v1), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_pd(cp, v0);
                _mm256_storeu_pd(cp.add(4), v1);
            }};
        }
        store_row_f64!(c00, c01);
        cp = cp.add(ldc);
        store_row_f64!(c10, c11);
        cp = cp.add(ldc);
        store_row_f64!(c20, c21);
        cp = cp.add(ldc);
        store_row_f64!(c30, c31);
        cp = cp.add(ldc);
        store_row_f64!(c40, c41);
        cp = cp.add(ldc);
        store_row_f64!(c50, c51);
        if let Some(flag) = bad_out {
            if _mm256_movemask_pd(bad_v) != 0 {
                *flag = true;
            }
        }
        return;
    }
    let rows = [[c00, c01], [c10, c11], [c20, c21], [c30, c31], [c40, c41], [c50, c51]];
    if nr == 8 {
        let bias_vecs = epilogue.and_then(|ep| ep.bias).map(|bias| {
            (_mm256_loadu_pd(bias.as_ptr()), _mm256_loadu_pd(bias.as_ptr().add(4)))
        });
        let do_relu = epilogue.is_some_and(|ep| ep.activation == GemmActivation::Relu);
        let zero = _mm256_setzero_pd();
        let sign = _mm256_set1_pd(-0.0);
        let inf = _mm256_set1_pd(f64::INFINITY);
        let mut bad_v = _mm256_setzero_pd();
        let check = bad_out.is_some();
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
            if check {
                bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, v0), inf, _CMP_NLT_UQ));
                bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, v1), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_pd(cp, v0);
            _mm256_storeu_pd(cp.add(4), v1);
        }
        if let Some(flag) = bad_out {
            if _mm256_movemask_pd(bad_v) != 0 {
                *flag = true;
            }
        }
    } else {
        let mut tmp = [0f64; 48];
        for (i, r) in rows.iter().enumerate().take(mr) {
            _mm256_storeu_pd(tmp.as_mut_ptr().add(i * 8), r[0]);
            if nr > 4 {
                _mm256_storeu_pd(tmp.as_mut_ptr().add(i * 8 + 4), r[1]);
            }
        }
        let mut any_bad = false;
        let check = bad_out.is_some();
        for i in 0..mr {
            for j in 0..nr {
                let cp = c.add(i * ldc + j);
                let v = if accumulate { *cp + tmp[i * 8 + j] } else { tmp[i * 8 + j] };
                let out = if let Some(ep) = epilogue { ep.value(v, j) } else { v };
                if check && !out.is_finite() {
                    any_bad = true;
                }
                *cp = out;
            }
        }
        if let Some(flag) = bad_out {
            if any_bad {
                *flag = true;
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
/// broadcasts of A per k step, C-row prefetching, and fused finite checking.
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
    bad_out: Option<&mut bool>,
) {
    use std::arch::x86_64::*;
    for i in 0..mr {
        _mm_prefetch(c.add(i * ldc) as *const i8, _MM_HINT_T0);
    }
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
    macro_rules! step_off {
        ($aoff:expr, $boff:expr) => {{
            let b0 = _mm256_load_ps(bp.add($boff));
            let b1 = _mm256_load_ps(bp.add($boff + 8));
            let a0 = _mm256_broadcast_ss(&*ap.add($aoff));
            c00 = _mm256_fmadd_ps(a0, b0, c00);
            c01 = _mm256_fmadd_ps(a0, b1, c01);
            let a1 = _mm256_broadcast_ss(&*ap.add($aoff + 1));
            c10 = _mm256_fmadd_ps(a1, b0, c10);
            c11 = _mm256_fmadd_ps(a1, b1, c11);
            let a2 = _mm256_broadcast_ss(&*ap.add($aoff + 2));
            c20 = _mm256_fmadd_ps(a2, b0, c20);
            c21 = _mm256_fmadd_ps(a2, b1, c21);
            let a3 = _mm256_broadcast_ss(&*ap.add($aoff + 3));
            c30 = _mm256_fmadd_ps(a3, b0, c30);
            c31 = _mm256_fmadd_ps(a3, b1, c31);
            let a4 = _mm256_broadcast_ss(&*ap.add($aoff + 4));
            c40 = _mm256_fmadd_ps(a4, b0, c40);
            c41 = _mm256_fmadd_ps(a4, b1, c41);
            let a5 = _mm256_broadcast_ss(&*ap.add($aoff + 5));
            c50 = _mm256_fmadd_ps(a5, b0, c50);
            c51 = _mm256_fmadd_ps(a5, b1, c51);
        }};
    }
    let mut p = 0;
    while p + 4 <= kc {
        _mm_prefetch(bp.add(16 * 8) as *const i8, _MM_HINT_T0);
        _mm_prefetch(bp.add(16 * 10) as *const i8, _MM_HINT_T0);
        _mm_prefetch(ap.add(6 * 8) as *const i8, _MM_HINT_T0);
        step_off!(0, 0);
        step_off!(6, 16);
        step_off!(12, 32);
        step_off!(18, 48);
        ap = ap.add(24);
        bp = bp.add(64);
        p += 4;
    }
    while p < kc {
        step_off!(0, 0);
        ap = ap.add(6);
        bp = bp.add(16);
        p += 1;
    }
    if mr == 6 && nr == 16 {
        let bias_vecs = epilogue.and_then(|ep| ep.bias).map(|bias| {
            (_mm256_loadu_ps(bias.as_ptr()), _mm256_loadu_ps(bias.as_ptr().add(8)))
        });
        let do_relu = epilogue.is_some_and(|ep| ep.activation == GemmActivation::Relu);
        let zero = _mm256_setzero_ps();
        let sign = _mm256_set1_ps(-0.0);
        let inf = _mm256_set1_ps(f32::INFINITY);
        let mut bad_v = _mm256_setzero_ps();
        let check = bad_out.is_some();
        let mut cp = c;
        macro_rules! store_row_f32 {
            ($r0:expr, $r1:expr) => {{
                let mut v0 = if accumulate { _mm256_add_ps(_mm256_loadu_ps(cp), $r0) } else { $r0 };
                let mut v1 = if accumulate { _mm256_add_ps(_mm256_loadu_ps(cp.add(8)), $r1) } else { $r1 };
                if let Some((bv0, bv1)) = bias_vecs {
                    v0 = _mm256_add_ps(v0, bv0);
                    v1 = _mm256_add_ps(v1, bv1);
                }
                if do_relu {
                    v0 = _mm256_and_ps(v0, _mm256_cmp_ps(v0, zero, _CMP_GT_OQ));
                    v1 = _mm256_and_ps(v1, _mm256_cmp_ps(v1, zero, _CMP_GT_OQ));
                }
                if check {
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, v0), inf, _CMP_NLT_UQ));
                    bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, v1), inf, _CMP_NLT_UQ));
                }
                _mm256_storeu_ps(cp, v0);
                _mm256_storeu_ps(cp.add(8), v1);
            }};
        }
        store_row_f32!(c00, c01);
        cp = cp.add(ldc);
        store_row_f32!(c10, c11);
        cp = cp.add(ldc);
        store_row_f32!(c20, c21);
        cp = cp.add(ldc);
        store_row_f32!(c30, c31);
        cp = cp.add(ldc);
        store_row_f32!(c40, c41);
        cp = cp.add(ldc);
        store_row_f32!(c50, c51);
        if let Some(flag) = bad_out {
            if _mm256_movemask_ps(bad_v) != 0 {
                *flag = true;
            }
        }
        return;
    }
    let rows = [[c00, c01], [c10, c11], [c20, c21], [c30, c31], [c40, c41], [c50, c51]];
    if nr == 16 {
        let bias_vecs = epilogue.and_then(|ep| ep.bias).map(|bias| {
            (_mm256_loadu_ps(bias.as_ptr()), _mm256_loadu_ps(bias.as_ptr().add(8)))
        });
        let do_relu = epilogue.is_some_and(|ep| ep.activation == GemmActivation::Relu);
        let zero = _mm256_setzero_ps();
        let sign = _mm256_set1_ps(-0.0);
        let inf = _mm256_set1_ps(f32::INFINITY);
        let mut bad_v = _mm256_setzero_ps();
        let check = bad_out.is_some();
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
            if check {
                bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, v0), inf, _CMP_NLT_UQ));
                bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, v1), inf, _CMP_NLT_UQ));
            }
            _mm256_storeu_ps(cp, v0);
            _mm256_storeu_ps(cp.add(8), v1);
        }
        if let Some(flag) = bad_out {
            if _mm256_movemask_ps(bad_v) != 0 {
                *flag = true;
            }
        }
    } else {
        let mut tmp = [0f32; 96];
        for (i, r) in rows.iter().enumerate().take(mr) {
            _mm256_storeu_ps(tmp.as_mut_ptr().add(i * 16), r[0]);
            if nr > 8 {
                _mm256_storeu_ps(tmp.as_mut_ptr().add(i * 16 + 8), r[1]);
            }
        }
        let mut any_bad = false;
        let check = bad_out.is_some();
        for i in 0..mr {
            for j in 0..nr {
                let cp = c.add(i * ldc + j);
                let v = if accumulate { *cp + tmp[i * 16 + j] } else { tmp[i * 16 + j] };
                let out = if let Some(ep) = epilogue { ep.value(v, j) } else { v };
                if check && !out.is_finite() {
                    any_bad = true;
                }
                *cp = out;
            }
        }
        if let Some(flag) = bad_out {
            if any_bad {
                *flag = true;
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
unsafe fn gemv_matvec_f64_range(i0: usize, i1: usize, k: usize, a: MatRef<f64>, b: *const f64, c: *mut f64, ldc: usize, check_finite: bool) -> bool {
    use std::arch::x86_64::*;
    let mut bad = false;
    let mut i = i0;
    while i + 4 <= i1 {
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
        if check_finite && !(t0.is_finite() && t1.is_finite() && t2.is_finite() && t3.is_finite()) {
            bad = true;
        }
        *c.add(i * ldc) = t0;
        *c.add((i + 1) * ldc) = t1;
        *c.add((i + 2) * ldc) = t2;
        *c.add((i + 3) * ldc) = t3;
        i += 4;
    }
    while i < i1 {
        let r0 = a.ptr.offset(i as isize * a.rs);
        let t = dot_f64_avx2(r0, b, k);
        if check_finite && !t.is_finite() {
            bad = true;
        }
        *c.add(i * ldc) = t;
        i += 1;
    }
    bad
}

#[cfg(target_arch = "x86_64")]
unsafe fn gemv_matvec_f64_avx2(m: usize, k: usize, a: MatRef<f64>, b: *const f64, c: *mut f64, ldc: usize, check_finite: bool) -> bool {
    if m.saturating_mul(k) >= 65_536 && m >= 16 && !crate::budget::is_active() && pool::num_threads() > 1 {
        let bad = AtomicBool::new(false);
        let cptr = SyncPtr(c);
        let bptr = SyncPtr(b as *mut f64);
        pool::par_range_aligned(m, 16, 4, |s, e| {
            if gemv_matvec_f64_range(s, e, k, a, bptr.get() as *const f64, cptr.get(), ldc, check_finite) {
                bad.store(true, Ordering::Relaxed);
            }
        });
        return bad.load(Ordering::Relaxed);
    }
    gemv_matvec_f64_range(0, m, k, a, b, c, ldc, check_finite)
}

/// AVX2+FMA GEMV: `c[0..m] = A (m x k, cs=1) @ x (k, rs=1)` for f32.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gemv_matvec_f32_range(i0: usize, i1: usize, k: usize, a: MatRef<f32>, b: *const f32, c: *mut f32, ldc: usize, check_finite: bool) -> bool {
    use std::arch::x86_64::*;
    let mut bad = false;
    let mut i = i0;
    while i + 4 <= i1 {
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
        if check_finite && !(t0.is_finite() && t1.is_finite() && t2.is_finite() && t3.is_finite()) {
            bad = true;
        }
        *c.add(i * ldc) = t0;
        *c.add((i + 1) * ldc) = t1;
        *c.add((i + 2) * ldc) = t2;
        *c.add((i + 3) * ldc) = t3;
        i += 4;
    }
    while i < i1 {
        let r0 = a.ptr.offset(i as isize * a.rs);
        let t = dot_f32_avx2(r0, b, k);
        if check_finite && !t.is_finite() {
            bad = true;
        }
        *c.add(i * ldc) = t;
        i += 1;
    }
    bad
}

#[cfg(target_arch = "x86_64")]
unsafe fn gemv_matvec_f32_avx2(m: usize, k: usize, a: MatRef<f32>, b: *const f32, c: *mut f32, ldc: usize, check_finite: bool) -> bool {
    if m.saturating_mul(k) >= 131_072 && m >= 16 && !crate::budget::is_active() && pool::num_threads() > 1 {
        let bad = AtomicBool::new(false);
        let cptr = SyncPtr(c);
        let bptr = SyncPtr(b as *mut f32);
        pool::par_range_aligned(m, 16, 4, |s, e| {
            if gemv_matvec_f32_range(s, e, k, a, bptr.get() as *const f32, cptr.get(), ldc, check_finite) {
                bad.store(true, Ordering::Relaxed);
            }
        });
        return bad.load(Ordering::Relaxed);
    }
    gemv_matvec_f32_range(0, m, k, a, b, c, ldc, check_finite)
}

/// AVX2+FMA vec-mat: `c[j0..j1] = x (1 x k) @ B (k x n, cs=1)` for f64.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gemv_vecmat_f64_range(j0: usize, j1: usize, k: usize, a: MatRef<f64>, b: MatRef<f64>, c: *mut f64, check_finite: bool) -> bool {
    use std::arch::x86_64::*;
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let mut bad_v = _mm256_setzero_pd();
    let mut bad_s = false;
    let mut j = j0;
    while j + 16 <= j1 {
        let (mut c0, mut c1, mut c2, mut c3) = (_mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd());
        let mut p = 0;
        while p + 4 <= k {
            for u in 0..4 {
                let pu = p + u;
                let av = _mm256_broadcast_sd(&*a.ptr.offset(pu as isize * a.cs));
                let bp = b.ptr.offset(pu as isize * b.rs).add(j);
                c0 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp), c0);
                c1 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(4)), c1);
                c2 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(8)), c2);
                c3 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(12)), c3);
            }
            p += 4;
        }
        while p < k {
            let av = _mm256_broadcast_sd(&*a.ptr.offset(p as isize * a.cs));
            let bp = b.ptr.offset(p as isize * b.rs).add(j);
            c0 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp), c0);
            c1 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(4)), c1);
            c2 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(8)), c2);
            c3 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp.add(12)), c3);
            p += 1;
        }
        if check_finite {
            bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, c0), inf, _CMP_NLT_UQ));
            bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, c1), inf, _CMP_NLT_UQ));
            bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, c2), inf, _CMP_NLT_UQ));
            bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, c3), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_pd(c.add(j), c0);
        _mm256_storeu_pd(c.add(j + 4), c1);
        _mm256_storeu_pd(c.add(j + 8), c2);
        _mm256_storeu_pd(c.add(j + 12), c3);
        j += 16;
    }
    while j + 4 <= j1 {
        let mut c0 = _mm256_setzero_pd();
        for p in 0..k {
            let av = _mm256_broadcast_sd(&*a.ptr.offset(p as isize * a.cs));
            let bp = b.ptr.offset(p as isize * b.rs).add(j);
            c0 = _mm256_fmadd_pd(av, _mm256_loadu_pd(bp), c0);
        }
        if check_finite {
            bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, c0), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_pd(c.add(j), c0);
        j += 4;
    }
    while j < j1 {
        let mut s = 0.0f64;
        for p in 0..k {
            s += *a.ptr.offset(p as isize * a.cs) * *b.ptr.offset(p as isize * b.rs).add(j);
        }
        if check_finite && !s.is_finite() {
            bad_s = true;
        }
        *c.add(j) = s;
        j += 1;
    }
    check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0)
}

#[cfg(target_arch = "x86_64")]
unsafe fn gemv_vecmat_f64_avx2(n: usize, k: usize, a: MatRef<f64>, b: MatRef<f64>, c: *mut f64, check_finite: bool) -> bool {
    if k.saturating_mul(n) >= 65_536 && n >= 64 && !crate::budget::is_active() && pool::num_threads() > 1 {
        let bad = AtomicBool::new(false);
        let cptr = SyncPtr(c);
        pool::par_range_aligned(n, 32, 16, |s, e| {
            if gemv_vecmat_f64_range(s, e, k, a, b, cptr.get(), check_finite) {
                bad.store(true, Ordering::Relaxed);
            }
        });
        return bad.load(Ordering::Relaxed);
    }
    gemv_vecmat_f64_range(0, n, k, a, b, c, check_finite)
}

/// AVX2+FMA vec-mat: `c[j0..j1] = x (1 x k) @ B (k x n, cs=1)` for f32.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn gemv_vecmat_f32_range(j0: usize, j1: usize, k: usize, a: MatRef<f32>, b: MatRef<f32>, c: *mut f32, check_finite: bool) -> bool {
    use std::arch::x86_64::*;
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let mut bad_v = _mm256_setzero_ps();
    let mut bad_s = false;
    let mut j = j0;
    while j + 32 <= j1 {
        let (mut c0, mut c1, mut c2, mut c3) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps());
        let mut p = 0;
        while p + 4 <= k {
            for u in 0..4 {
                let pu = p + u;
                let av = _mm256_broadcast_ss(&*a.ptr.offset(pu as isize * a.cs));
                let bp = b.ptr.offset(pu as isize * b.rs).add(j);
                c0 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp), c0);
                c1 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(8)), c1);
                c2 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(16)), c2);
                c3 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(24)), c3);
            }
            p += 4;
        }
        while p < k {
            let av = _mm256_broadcast_ss(&*a.ptr.offset(p as isize * a.cs));
            let bp = b.ptr.offset(p as isize * b.rs).add(j);
            c0 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp), c0);
            c1 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(8)), c1);
            c2 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(16)), c2);
            c3 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp.add(24)), c3);
            p += 1;
        }
        if check_finite {
            bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, c0), inf, _CMP_NLT_UQ));
            bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, c1), inf, _CMP_NLT_UQ));
            bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, c2), inf, _CMP_NLT_UQ));
            bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, c3), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_ps(c.add(j), c0);
        _mm256_storeu_ps(c.add(j + 8), c1);
        _mm256_storeu_ps(c.add(j + 16), c2);
        _mm256_storeu_ps(c.add(j + 24), c3);
        j += 32;
    }
    while j + 8 <= j1 {
        let mut c0 = _mm256_setzero_ps();
        for p in 0..k {
            let av = _mm256_broadcast_ss(&*a.ptr.offset(p as isize * a.cs));
            let bp = b.ptr.offset(p as isize * b.rs).add(j);
            c0 = _mm256_fmadd_ps(av, _mm256_loadu_ps(bp), c0);
        }
        if check_finite {
            bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, c0), inf, _CMP_NLT_UQ));
        }
        _mm256_storeu_ps(c.add(j), c0);
        j += 8;
    }
    while j < j1 {
        let mut s = 0.0f32;
        for p in 0..k {
            s += *a.ptr.offset(p as isize * a.cs) * *b.ptr.offset(p as isize * b.rs).add(j);
        }
        if check_finite && !s.is_finite() {
            bad_s = true;
        }
        *c.add(j) = s;
        j += 1;
    }
    check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0)
}

#[cfg(target_arch = "x86_64")]
unsafe fn gemv_vecmat_f32_avx2(n: usize, k: usize, a: MatRef<f32>, b: MatRef<f32>, c: *mut f32, check_finite: bool) -> bool {
    if k.saturating_mul(n) >= 131_072 && n >= 64 && !crate::budget::is_active() && pool::num_threads() > 1 {
        let bad = AtomicBool::new(false);
        let cptr = SyncPtr(c);
        pool::par_range_aligned(n, 64, 32, |s, e| {
            if gemv_vecmat_f32_range(s, e, k, a, b, cptr.get(), check_finite) {
                bad.store(true, Ordering::Relaxed);
            }
        });
        return bad.load(Ordering::Relaxed);
    }
    gemv_vecmat_f32_range(0, n, k, a, b, c, check_finite)
}

/// Zero-pack direct AVX2+FMA 6x8 f64 GEMM for small row-major matrices (m, n, k <= 64).
/// Uses 12 YMM accumulators (cutting B loads by 33% vs 4x8), 4x K-unroll, clean 4x8 + 1x8
/// row tails, and optional fused in-register non-finite checking during store.
#[cfg(target_arch = "x86_64")]
#[repr(align(64))]
#[allow(dead_code)]
struct StackB64([f64; 96 * 8]);

#[cfg(target_arch = "x86_64")]
#[repr(align(64))]
#[allow(dead_code)]
struct StackB32([f32; 96 * 16]);

/// Stack-packed AVX2+FMA 6x8 f64 GEMM for small matrices (m, n, k <= 96; a.cs == 1; b.cs == 1 or b.rs == 1).
/// Packs each k x 8 B-panel once into a 64B-aligned stack buffer (zero heap alloc, zero L1d conflict misses),
/// then sweeps all M strips with 12 YMM accumulators, 4x K-unroll, and fused finite checking.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn gemm_small_f64_avx2(m: usize, n: usize, k: usize, a: MatRef<f64>, b: MatRef<f64>, c: *mut f64, ldc: usize, check_finite: bool) -> bool {
    use std::arch::x86_64::*;
    debug_assert!(k <= 96);
    let ars = a.rs;
    let sign = _mm256_set1_pd(-0.0);
    let inf = _mm256_set1_pd(f64::INFINITY);
    let mut bad_v = _mm256_setzero_pd();
    let mut bad_s = false;
    let mut b_buf = std::mem::MaybeUninit::<StackB64>::uninit();
    let b_pack = b_buf.as_mut_ptr() as *mut f64;
    macro_rules! check_pd {
        ($v:expr) => {
            if check_finite {
                bad_v = _mm256_or_pd(bad_v, _mm256_cmp_pd(_mm256_andnot_pd(sign, $v), inf, _CMP_NLT_UQ));
            }
        };
    }
    let mut j = 0;
    while j + 8 <= n {
        pack_b_panel_f64_avx2(b, 0, k, j, 8, b_pack);
        let mut i = 0;
        while i + 6 <= m {
            let a0 = a.ptr.offset(i as isize * ars);
            let a1 = a0.offset(ars);
            let a2 = a1.offset(ars);
            let a3 = a2.offset(ars);
            let a4 = a3.offset(ars);
            let a5 = a4.offset(ars);
            let mut bp = b_pack as *const f64;
            let (mut c00, mut c01) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c10, mut c11) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c20, mut c21) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c30, mut c31) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c40, mut c41) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c50, mut c51) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            macro_rules! step_6x8 {
                ($p:expr, $boff:expr) => {{
                    let b0 = _mm256_load_pd(bp.add($boff));
                    let b1 = _mm256_load_pd(bp.add($boff + 4));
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
                    let v4 = _mm256_broadcast_sd(&*a4.add($p));
                    c40 = _mm256_fmadd_pd(v4, b0, c40);
                    c41 = _mm256_fmadd_pd(v4, b1, c41);
                    let v5 = _mm256_broadcast_sd(&*a5.add($p));
                    c50 = _mm256_fmadd_pd(v5, b0, c50);
                    c51 = _mm256_fmadd_pd(v5, b1, c51);
                }};
            }
            let mut p = 0;
            while p + 4 <= k {
                step_6x8!(p, 0);
                step_6x8!(p + 1, 8);
                step_6x8!(p + 2, 16);
                step_6x8!(p + 3, 24);
                bp = bp.add(32);
                p += 4;
            }
            while p < k {
                step_6x8!(p, 0);
                bp = bp.add(8);
                p += 1;
            }
            check_pd!(c00); check_pd!(c01);
            check_pd!(c10); check_pd!(c11);
            check_pd!(c20); check_pd!(c21);
            check_pd!(c30); check_pd!(c31);
            check_pd!(c40); check_pd!(c41);
            check_pd!(c50); check_pd!(c51);
            let mut cp = c.add(i * ldc + j);
            _mm256_storeu_pd(cp, c00); _mm256_storeu_pd(cp.add(4), c01); cp = cp.add(ldc);
            _mm256_storeu_pd(cp, c10); _mm256_storeu_pd(cp.add(4), c11); cp = cp.add(ldc);
            _mm256_storeu_pd(cp, c20); _mm256_storeu_pd(cp.add(4), c21); cp = cp.add(ldc);
            _mm256_storeu_pd(cp, c30); _mm256_storeu_pd(cp.add(4), c31); cp = cp.add(ldc);
            _mm256_storeu_pd(cp, c40); _mm256_storeu_pd(cp.add(4), c41); cp = cp.add(ldc);
            _mm256_storeu_pd(cp, c50); _mm256_storeu_pd(cp.add(4), c51);
            i += 6;
        }
        while i + 4 <= m {
            let a0 = a.ptr.offset(i as isize * ars);
            let a1 = a0.offset(ars);
            let a2 = a1.offset(ars);
            let a3 = a2.offset(ars);
            let mut bp = b_pack as *const f64;
            let (mut c00, mut c01) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c10, mut c11) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c20, mut c21) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            let (mut c30, mut c31) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            macro_rules! step_4x8 {
                ($p:expr, $boff:expr) => {{
                    let b0 = _mm256_load_pd(bp.add($boff));
                    let b1 = _mm256_load_pd(bp.add($boff + 4));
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
                }};
            }
            let mut p = 0;
            while p + 4 <= k {
                step_4x8!(p, 0);
                step_4x8!(p + 1, 8);
                step_4x8!(p + 2, 16);
                step_4x8!(p + 3, 24);
                bp = bp.add(32);
                p += 4;
            }
            while p < k {
                step_4x8!(p, 0);
                bp = bp.add(8);
                p += 1;
            }
            check_pd!(c00); check_pd!(c01);
            check_pd!(c10); check_pd!(c11);
            check_pd!(c20); check_pd!(c21);
            check_pd!(c30); check_pd!(c31);
            let mut cp = c.add(i * ldc + j);
            _mm256_storeu_pd(cp, c00); _mm256_storeu_pd(cp.add(4), c01); cp = cp.add(ldc);
            _mm256_storeu_pd(cp, c10); _mm256_storeu_pd(cp.add(4), c11); cp = cp.add(ldc);
            _mm256_storeu_pd(cp, c20); _mm256_storeu_pd(cp.add(4), c21); cp = cp.add(ldc);
            _mm256_storeu_pd(cp, c30); _mm256_storeu_pd(cp.add(4), c31);
            i += 4;
        }
        while i < m {
            let a0 = a.ptr.offset(i as isize * ars);
            let mut bp = b_pack as *const f64;
            let (mut c00, mut c01) = (_mm256_setzero_pd(), _mm256_setzero_pd());
            for p in 0..k {
                let v0 = _mm256_broadcast_sd(&*a0.add(p));
                c00 = _mm256_fmadd_pd(v0, _mm256_load_pd(bp), c00);
                c01 = _mm256_fmadd_pd(v0, _mm256_load_pd(bp.add(4)), c01);
                bp = bp.add(8);
            }
            check_pd!(c00); check_pd!(c01);
            let cp = c.add(i * ldc + j);
            _mm256_storeu_pd(cp, c00);
            _mm256_storeu_pd(cp.add(4), c01);
            i += 1;
        }
        j += 8;
    }
    if j < n {
        let rem = n - j;
        pack_b_panel_f64_avx2(b, 0, k, j, rem, b_pack);
        let mut col_off = 0;
        if rem >= 4 {
            let mut i = 0;
            while i + 4 <= m {
                let a0 = a.ptr.offset(i as isize * ars);
                let a1 = a0.offset(ars);
                let a2 = a1.offset(ars);
                let a3 = a2.offset(ars);
                let mut bp = b_pack as *const f64;
                let (mut c0, mut c1, mut c2, mut c3) = (_mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd(), _mm256_setzero_pd());
                for p in 0..k {
                    let b0 = _mm256_load_pd(bp);
                    c0 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a0.add(p)), b0, c0);
                    c1 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a1.add(p)), b0, c1);
                    c2 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a2.add(p)), b0, c2);
                    c3 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a3.add(p)), b0, c3);
                    bp = bp.add(8);
                }
                check_pd!(c0); check_pd!(c1); check_pd!(c2); check_pd!(c3);
                let mut cp = c.add(i * ldc + j);
                _mm256_storeu_pd(cp, c0); cp = cp.add(ldc);
                _mm256_storeu_pd(cp, c1); cp = cp.add(ldc);
                _mm256_storeu_pd(cp, c2); cp = cp.add(ldc);
                _mm256_storeu_pd(cp, c3);
                i += 4;
            }
            while i < m {
                let a0 = a.ptr.offset(i as isize * ars);
                let mut bp = b_pack as *const f64;
                let mut c0 = _mm256_setzero_pd();
                for p in 0..k {
                    c0 = _mm256_fmadd_pd(_mm256_broadcast_sd(&*a0.add(p)), _mm256_load_pd(bp), c0);
                    bp = bp.add(8);
                }
                check_pd!(c0);
                _mm256_storeu_pd(c.add(i * ldc + j), c0);
                i += 1;
            }
            col_off = 4;
        }
        while col_off < rem {
            for i in 0..m {
                let a0 = a.ptr.offset(i as isize * ars);
                let mut bp = (b_pack as *const f64).add(col_off);
                let mut s = 0.0f64;
                for p in 0..k {
                    s = (*a0.add(p)).mul_add(*bp, s);
                    bp = bp.add(8);
                }
                if check_finite && !s.is_finite() {
                    bad_s = true;
                }
                *c.add(i * ldc + j + col_off) = s;
            }
            col_off += 1;
        }
    }
    check_finite && (bad_s || _mm256_movemask_pd(bad_v) != 0)
}

/// Stack-packed AVX2+FMA 6x16 f32 GEMM for small matrices (m, n, k <= 96; a.cs == 1; b.cs == 1 or b.rs == 1).
/// Packs each k x 16 B-panel once into a 64B-aligned stack buffer (zero heap alloc, zero L1d conflict misses),
/// then sweeps all M strips with 12 YMM accumulators, 4x K-unroll, and fused finite checking.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
#[allow(clippy::too_many_arguments)]
unsafe fn gemm_small_f32_avx2(m: usize, n: usize, k: usize, a: MatRef<f32>, b: MatRef<f32>, c: *mut f32, ldc: usize, check_finite: bool) -> bool {
    use std::arch::x86_64::*;
    debug_assert!(k <= 96);
    let ars = a.rs;
    let sign = _mm256_set1_ps(-0.0);
    let inf = _mm256_set1_ps(f32::INFINITY);
    let mut bad_v = _mm256_setzero_ps();
    let mut bad_s = false;
    let mut b_buf = std::mem::MaybeUninit::<StackB32>::uninit();
    let b_pack = b_buf.as_mut_ptr() as *mut f32;
    macro_rules! check_ps {
        ($v:expr) => {
            if check_finite {
                bad_v = _mm256_or_ps(bad_v, _mm256_cmp_ps(_mm256_andnot_ps(sign, $v), inf, _CMP_NLT_UQ));
            }
        };
    }
    let mut j = 0;
    while j + 16 <= n {
        pack_b_panel_f32_avx2(b, 0, k, j, 16, b_pack);
        let mut i = 0;
        while i + 6 <= m {
            let a0 = a.ptr.offset(i as isize * ars);
            let a1 = a0.offset(ars);
            let a2 = a1.offset(ars);
            let a3 = a2.offset(ars);
            let a4 = a3.offset(ars);
            let a5 = a4.offset(ars);
            let mut bp = b_pack as *const f32;
            let (mut c00, mut c01) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c10, mut c11) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c20, mut c21) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c30, mut c31) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c40, mut c41) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c50, mut c51) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            macro_rules! step_6x16 {
                ($p:expr, $boff:expr) => {{
                    let b0 = _mm256_load_ps(bp.add($boff));
                    let b1 = _mm256_load_ps(bp.add($boff + 8));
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
                    let v4 = _mm256_broadcast_ss(&*a4.add($p));
                    c40 = _mm256_fmadd_ps(v4, b0, c40);
                    c41 = _mm256_fmadd_ps(v4, b1, c41);
                    let v5 = _mm256_broadcast_ss(&*a5.add($p));
                    c50 = _mm256_fmadd_ps(v5, b0, c50);
                    c51 = _mm256_fmadd_ps(v5, b1, c51);
                }};
            }
            let mut p = 0;
            while p + 4 <= k {
                step_6x16!(p, 0);
                step_6x16!(p + 1, 16);
                step_6x16!(p + 2, 32);
                step_6x16!(p + 3, 48);
                bp = bp.add(64);
                p += 4;
            }
            while p < k {
                step_6x16!(p, 0);
                bp = bp.add(16);
                p += 1;
            }
            check_ps!(c00); check_ps!(c01);
            check_ps!(c10); check_ps!(c11);
            check_ps!(c20); check_ps!(c21);
            check_ps!(c30); check_ps!(c31);
            check_ps!(c40); check_ps!(c41);
            check_ps!(c50); check_ps!(c51);
            let mut cp = c.add(i * ldc + j);
            _mm256_storeu_ps(cp, c00); _mm256_storeu_ps(cp.add(8), c01); cp = cp.add(ldc);
            _mm256_storeu_ps(cp, c10); _mm256_storeu_ps(cp.add(8), c11); cp = cp.add(ldc);
            _mm256_storeu_ps(cp, c20); _mm256_storeu_ps(cp.add(8), c21); cp = cp.add(ldc);
            _mm256_storeu_ps(cp, c30); _mm256_storeu_ps(cp.add(8), c31); cp = cp.add(ldc);
            _mm256_storeu_ps(cp, c40); _mm256_storeu_ps(cp.add(8), c41); cp = cp.add(ldc);
            _mm256_storeu_ps(cp, c50); _mm256_storeu_ps(cp.add(8), c51);
            i += 6;
        }
        while i + 4 <= m {
            let a0 = a.ptr.offset(i as isize * ars);
            let a1 = a0.offset(ars);
            let a2 = a1.offset(ars);
            let a3 = a2.offset(ars);
            let mut bp = b_pack as *const f32;
            let (mut c00, mut c01) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c10, mut c11) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c20, mut c21) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            let (mut c30, mut c31) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            macro_rules! step_4x16 {
                ($p:expr, $boff:expr) => {{
                    let b0 = _mm256_load_ps(bp.add($boff));
                    let b1 = _mm256_load_ps(bp.add($boff + 8));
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
                }};
            }
            let mut p = 0;
            while p + 4 <= k {
                step_4x16!(p, 0);
                step_4x16!(p + 1, 16);
                step_4x16!(p + 2, 32);
                step_4x16!(p + 3, 48);
                bp = bp.add(64);
                p += 4;
            }
            while p < k {
                step_4x16!(p, 0);
                bp = bp.add(16);
                p += 1;
            }
            check_ps!(c00); check_ps!(c01);
            check_ps!(c10); check_ps!(c11);
            check_ps!(c20); check_ps!(c21);
            check_ps!(c30); check_ps!(c31);
            let mut cp = c.add(i * ldc + j);
            _mm256_storeu_ps(cp, c00); _mm256_storeu_ps(cp.add(8), c01); cp = cp.add(ldc);
            _mm256_storeu_ps(cp, c10); _mm256_storeu_ps(cp.add(8), c11); cp = cp.add(ldc);
            _mm256_storeu_ps(cp, c20); _mm256_storeu_ps(cp.add(8), c21); cp = cp.add(ldc);
            _mm256_storeu_ps(cp, c30); _mm256_storeu_ps(cp.add(8), c31);
            i += 4;
        }
        while i < m {
            let a0 = a.ptr.offset(i as isize * ars);
            let mut bp = b_pack as *const f32;
            let (mut c00, mut c01) = (_mm256_setzero_ps(), _mm256_setzero_ps());
            for p in 0..k {
                let v0 = _mm256_broadcast_ss(&*a0.add(p));
                c00 = _mm256_fmadd_ps(v0, _mm256_load_ps(bp), c00);
                c01 = _mm256_fmadd_ps(v0, _mm256_load_ps(bp.add(8)), c01);
                bp = bp.add(16);
            }
            check_ps!(c00); check_ps!(c01);
            let cp = c.add(i * ldc + j);
            _mm256_storeu_ps(cp, c00);
            _mm256_storeu_ps(cp.add(8), c01);
            i += 1;
        }
        j += 16;
    }
    if j < n {
        let rem = n - j;
        pack_b_panel_f32_avx2(b, 0, k, j, rem, b_pack);
        let mut col_off = 0;
        if rem >= 8 {
            let mut i = 0;
            while i + 4 <= m {
                let a0 = a.ptr.offset(i as isize * ars);
                let a1 = a0.offset(ars);
                let a2 = a1.offset(ars);
                let a3 = a2.offset(ars);
                let mut bp = b_pack as *const f32;
                let (mut c0, mut c1, mut c2, mut c3) = (_mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps(), _mm256_setzero_ps());
                for p in 0..k {
                    let b0 = _mm256_load_ps(bp);
                    c0 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a0.add(p)), b0, c0);
                    c1 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a1.add(p)), b0, c1);
                    c2 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a2.add(p)), b0, c2);
                    c3 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a3.add(p)), b0, c3);
                    bp = bp.add(16);
                }
                check_ps!(c0); check_ps!(c1); check_ps!(c2); check_ps!(c3);
                let mut cp = c.add(i * ldc + j);
                _mm256_storeu_ps(cp, c0); cp = cp.add(ldc);
                _mm256_storeu_ps(cp, c1); cp = cp.add(ldc);
                _mm256_storeu_ps(cp, c2); cp = cp.add(ldc);
                _mm256_storeu_ps(cp, c3);
                i += 4;
            }
            while i < m {
                let a0 = a.ptr.offset(i as isize * ars);
                let mut bp = b_pack as *const f32;
                let mut c0 = _mm256_setzero_ps();
                for p in 0..k {
                    c0 = _mm256_fmadd_ps(_mm256_broadcast_ss(&*a0.add(p)), _mm256_load_ps(bp), c0);
                    bp = bp.add(16);
                }
                check_ps!(c0);
                _mm256_storeu_ps(c.add(i * ldc + j), c0);
                i += 1;
            }
            col_off = 8;
        }
        while col_off < rem {
            for i in 0..m {
                let a0 = a.ptr.offset(i as isize * ars);
                let mut bp = (b_pack as *const f32).add(col_off);
                let mut s = 0.0f32;
                for p in 0..k {
                    s = (*a0.add(p)).mul_add(*bp, s);
                    bp = bp.add(16);
                }
                if check_finite && !s.is_finite() {
                    bad_s = true;
                }
                *c.add(i * ldc + j + col_off) = s;
            }
            col_off += 1;
        }
    }
    check_finite && (bad_s || _mm256_movemask_ps(bad_v) != 0)
}

/// AVX2 6x4 transpose-packing for row-major `f64` A panels (MR = 6).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn pack_a_f64_avx2(a: MatRef<f64>, i0: usize, mc: usize, pc: usize, kc: usize, dst: *mut f64) {
    use std::arch::x86_64::*;
    if a.rs == 1 {
        // Transposed A (`A^T @ B`): 6 rows at column `pc + p` are contiguous in memory.
        let mut d = dst;
        let mut ir = 0;
        while ir + 6 <= mc {
            for p in 0..kc {
                let s = a.at(i0 + ir, pc + p);
                _mm256_storeu_pd(d, _mm256_loadu_pd(s));
                _mm_storeu_pd(d.add(4), _mm_loadu_pd(s.add(4)));
                d = d.add(6);
            }
            ir += 6;
        }
        if ir < mc {
            pack_a(a, i0 + ir, mc - ir, pc, kc, d);
        }
        return;
    }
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
    if a.rs == 1 {
        let mut d = dst;
        let mut ir = 0;
        while ir + 6 <= mc {
            for p in 0..kc {
                let s = a.at(i0 + ir, pc + p);
                _mm_storeu_ps(d, _mm_loadu_ps(s));
                *d.add(4) = *s.add(4);
                *d.add(5) = *s.add(5);
                d = d.add(6);
            }
            ir += 6;
        }
        if ir < mc {
            pack_a(a, i0 + ir, mc - ir, pc, kc, d);
        }
        return;
    }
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

/// AVX2 vectorized packing for one NR=8 `f64` panel of B, including 4x4 in-register
/// transpose for transposed B (`b.rs == 1`, e.g., `A @ B^T` / Attention `Q @ K^T`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn pack_b_panel_f64_avx2(b: MatRef<f64>, pc: usize, kc: usize, col0: usize, nre: usize, dst: *mut f64) {
    use std::arch::x86_64::*;
    if b.cs == 1 && nre == 8 {
        let mut d = dst;
        let mut p = 0;
        while p + 4 <= kc {
            for u in 0..4 {
                let s = b.at(pc + p + u, col0);
                _mm256_storeu_pd(d, _mm256_loadu_pd(s));
                _mm256_storeu_pd(d.add(4), _mm256_loadu_pd(s.add(4)));
                d = d.add(8);
            }
            p += 4;
        }
        while p < kc {
            let s = b.at(pc + p, col0);
            _mm256_storeu_pd(d, _mm256_loadu_pd(s));
            _mm256_storeu_pd(d.add(4), _mm256_loadu_pd(s.add(4)));
            d = d.add(8);
            p += 1;
        }
        return;
    }
    if b.rs == 1 && nre == 8 {
        // Transposed B: each column j is contiguous along p (`b.rs == 1`).
        // Transpose two 4x4 blocks per 4 p-rows in AVX2 registers.
        let c0 = b.at(pc, col0);
        let c1 = b.at(pc, col0 + 1);
        let c2 = b.at(pc, col0 + 2);
        let c3 = b.at(pc, col0 + 3);
        let c4 = b.at(pc, col0 + 4);
        let c5 = b.at(pc, col0 + 5);
        let c6 = b.at(pc, col0 + 6);
        let c7 = b.at(pc, col0 + 7);
        let mut d = dst;
        let mut p = 0;
        while p + 4 <= kc {
            let v0 = _mm256_loadu_pd(c0.add(p));
            let v1 = _mm256_loadu_pd(c1.add(p));
            let v2 = _mm256_loadu_pd(c2.add(p));
            let v3 = _mm256_loadu_pd(c3.add(p));
            let t0 = _mm256_unpacklo_pd(v0, v1);
            let t1 = _mm256_unpackhi_pd(v0, v1);
            let t2 = _mm256_unpacklo_pd(v2, v3);
            let t3 = _mm256_unpackhi_pd(v2, v3);
            let r0_lo = _mm256_permute2f128_pd(t0, t2, 0x20);
            let r1_lo = _mm256_permute2f128_pd(t1, t3, 0x20);
            let r2_lo = _mm256_permute2f128_pd(t0, t2, 0x31);
            let r3_lo = _mm256_permute2f128_pd(t1, t3, 0x31);

            let v4 = _mm256_loadu_pd(c4.add(p));
            let v5 = _mm256_loadu_pd(c5.add(p));
            let v6 = _mm256_loadu_pd(c6.add(p));
            let v7 = _mm256_loadu_pd(c7.add(p));
            let u0 = _mm256_unpacklo_pd(v4, v5);
            let u1 = _mm256_unpackhi_pd(v4, v5);
            let u2 = _mm256_unpacklo_pd(v6, v7);
            let u3 = _mm256_unpackhi_pd(v6, v7);
            let r0_hi = _mm256_permute2f128_pd(u0, u2, 0x20);
            let r1_hi = _mm256_permute2f128_pd(u1, u3, 0x20);
            let r2_hi = _mm256_permute2f128_pd(u0, u2, 0x31);
            let r3_hi = _mm256_permute2f128_pd(u1, u3, 0x31);

            _mm256_storeu_pd(d, r0_lo);
            _mm256_storeu_pd(d.add(4), r0_hi);
            _mm256_storeu_pd(d.add(8), r1_lo);
            _mm256_storeu_pd(d.add(12), r1_hi);
            _mm256_storeu_pd(d.add(16), r2_lo);
            _mm256_storeu_pd(d.add(20), r2_hi);
            _mm256_storeu_pd(d.add(24), r3_lo);
            _mm256_storeu_pd(d.add(28), r3_hi);
            d = d.add(32);
            p += 4;
        }
        while p < kc {
            *d = *c0.add(p);
            *d.add(1) = *c1.add(p);
            *d.add(2) = *c2.add(p);
            *d.add(3) = *c3.add(p);
            *d.add(4) = *c4.add(p);
            *d.add(5) = *c5.add(p);
            *d.add(6) = *c6.add(p);
            *d.add(7) = *c7.add(p);
            d = d.add(8);
            p += 1;
        }
        return;
    }
    pack_b_panel(b, pc, kc, col0, nre, dst);
}

/// AVX2 vectorized packing for one NR=16 `f32` panel of B, including 8x8 in-register
/// transpose for transposed B (`b.rs == 1`, e.g., `A @ B^T` / Attention `Q @ K^T`).
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn pack_b_panel_f32_avx2(b: MatRef<f32>, pc: usize, kc: usize, col0: usize, nre: usize, dst: *mut f32) {
    use std::arch::x86_64::*;
    if b.cs == 1 && nre == 16 {
        let mut d = dst;
        let mut p = 0;
        while p + 4 <= kc {
            for u in 0..4 {
                let s = b.at(pc + p + u, col0);
                _mm256_storeu_ps(d, _mm256_loadu_ps(s));
                _mm256_storeu_ps(d.add(8), _mm256_loadu_ps(s.add(8)));
                d = d.add(16);
            }
            p += 4;
        }
        while p < kc {
            let s = b.at(pc + p, col0);
            _mm256_storeu_ps(d, _mm256_loadu_ps(s));
            _mm256_storeu_ps(d.add(8), _mm256_loadu_ps(s.add(8)));
            d = d.add(16);
            p += 1;
        }
        return;
    }
    if b.rs == 1 && nre == 16 {
        // Transposed B: transpose two 8x8 blocks per 8 p-rows in AVX2 registers.
        macro_rules! transpose_8x8_store {
            ($base_col:expr, $p:expr, $d:expr, $off:expr) => {{
                let r0 = _mm256_loadu_ps(b.at(pc + $p, col0 + $base_col));
                let r1 = _mm256_loadu_ps(b.at(pc + $p, col0 + $base_col + 1));
                let r2 = _mm256_loadu_ps(b.at(pc + $p, col0 + $base_col + 2));
                let r3 = _mm256_loadu_ps(b.at(pc + $p, col0 + $base_col + 3));
                let r4 = _mm256_loadu_ps(b.at(pc + $p, col0 + $base_col + 4));
                let r5 = _mm256_loadu_ps(b.at(pc + $p, col0 + $base_col + 5));
                let r6 = _mm256_loadu_ps(b.at(pc + $p, col0 + $base_col + 6));
                let r7 = _mm256_loadu_ps(b.at(pc + $p, col0 + $base_col + 7));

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

                _mm256_storeu_ps($d.add($off), _mm256_permute2f128_ps(s0, s4, 0x20));
                _mm256_storeu_ps($d.add(16 + $off), _mm256_permute2f128_ps(s1, s5, 0x20));
                _mm256_storeu_ps($d.add(32 + $off), _mm256_permute2f128_ps(s2, s6, 0x20));
                _mm256_storeu_ps($d.add(48 + $off), _mm256_permute2f128_ps(s3, s7, 0x20));
                _mm256_storeu_ps($d.add(64 + $off), _mm256_permute2f128_ps(s0, s4, 0x31));
                _mm256_storeu_ps($d.add(80 + $off), _mm256_permute2f128_ps(s1, s5, 0x31));
                _mm256_storeu_ps($d.add(96 + $off), _mm256_permute2f128_ps(s2, s6, 0x31));
                _mm256_storeu_ps($d.add(112 + $off), _mm256_permute2f128_ps(s3, s7, 0x31));
            }};
        }
        let mut d = dst;
        let mut p = 0;
        while p + 8 <= kc {
            transpose_8x8_store!(0, p, d, 0);
            transpose_8x8_store!(8, p, d, 8);
            d = d.add(128);
            p += 8;
        }
        while p < kc {
            for j in 0..16 {
                *d.add(j) = *b.at(pc + p, col0 + j);
            }
            d = d.add(16);
            p += 1;
        }
        return;
    }
    pack_b_panel(b, pc, kc, col0, nre, dst);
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
    bad_out: Option<&mut bool>,
) {
    kernel_f32_portable(kc, a, b, c, ldc, acc, mr, nr);
    if let Some(ep) = ep {
        ep.tile(c, ldc, mr, nr);
    }
    if let Some(flag) = bad_out {
        if !*flag {
            for i in 0..mr {
                for j in 0..nr {
                    if !(*c.add(i * ldc + j)).is_finite() {
                        *flag = true;
                        return;
                    }
                }
            }
        }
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
    bad_out: Option<&mut bool>,
) {
    kernel_f64_portable(kc, a, b, c, ldc, acc, mr, nr);
    if let Some(ep) = ep {
        ep.tile(c, ldc, mr, nr);
    }
    if let Some(flag) = bad_out {
        if !*flag {
            for i in 0..mr {
                for j in 0..nr {
                    if !(*c.add(i * ldc + j)).is_finite() {
                        *flag = true;
                        return;
                    }
                }
            }
        }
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
            return kernel_f32_avx2(kc, a, b, c, ldc, acc, mr, nr, ep, None);
        }
        kernel_f32_portable_ep(kc, a, b, c, ldc, acc, mr, nr, ep, None);
    }
    unsafe fn kernel_epilogue_checked(
        kc: usize,
        a: *const Self,
        b: *const Self,
        c: *mut Self,
        ldc: usize,
        acc: bool,
        mr: usize,
        nr: usize,
        ep: Option<GemmEpilogue<'_, Self>>,
        bad_out: Option<&mut bool>,
    ) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f32_avx2(kc, a, b, c, ldc, acc, mr, nr, ep, bad_out);
        }
        kernel_f32_portable_ep(kc, a, b, c, ldc, acc, mr, nr, ep, bad_out);
    }
    fn resolve_kernel() -> unsafe fn(usize, *const Self, *const Self, *mut Self, usize, bool, usize, usize, Option<GemmEpilogue<'_, Self>>, Option<&mut bool>) {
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
    unsafe fn pack_b_panel_fast(b: MatRef<Self>, pc: usize, kc: usize, col0: usize, nre: usize, dst: *mut Self) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return pack_b_panel_f32_avx2(b, pc, kc, col0, nre, dst);
        }
        pack_b_panel(b, pc, kc, col0, nre, dst);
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
        check_finite: bool,
    ) -> Option<bool> {
        if epilogue.is_some() {
            return None;
        }
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            if m == 1 && n == 1 && a.cs == 1 && b.rs == 1 {
                let v = dot_f32_avx2(a.ptr, b.ptr, k);
                *c = v;
                return Some(check_finite && !v.is_finite());
            }
            if n == 1 && a.cs == 1 && b.rs == 1 {
                return Some(gemv_matvec_f32_avx2(m, k, a, b.ptr, c, ldc, check_finite));
            }
            if m == 1 && b.cs == 1 {
                return Some(gemv_vecmat_f32_avx2(n, k, a, b, c, check_finite));
            }
            if m <= 96 && n <= 96 && k <= 96 && m * n * k < PAR_GEMM && a.cs == 1 && (b.cs == 1 || b.rs == 1) {
                return Some(gemm_small_f32_avx2(m, n, k, a, b, c, ldc, check_finite));
            }
        }
        None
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
    const PAR_WORK_PER_THREAD: usize = 2 * 1024 * 1024;
    #[inline]
    unsafe fn kernel(kc: usize, a: *const f32, b: *const f32, c: *mut f32, ldc: usize, acc: bool, mr: usize, nr: usize) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f32_avx2(kc, a, b, c, ldc, acc, mr, nr, None, None);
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
            return kernel_f64_avx2(kc, a, b, c, ldc, acc, mr, nr, ep, None);
        }
        kernel_f64_portable_ep(kc, a, b, c, ldc, acc, mr, nr, ep, None);
    }
    unsafe fn kernel_epilogue_checked(
        kc: usize,
        a: *const Self,
        b: *const Self,
        c: *mut Self,
        ldc: usize,
        acc: bool,
        mr: usize,
        nr: usize,
        ep: Option<GemmEpilogue<'_, Self>>,
        bad_out: Option<&mut bool>,
    ) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f64_avx2(kc, a, b, c, ldc, acc, mr, nr, ep, bad_out);
        }
        kernel_f64_portable_ep(kc, a, b, c, ldc, acc, mr, nr, ep, bad_out);
    }
    fn resolve_kernel() -> unsafe fn(usize, *const Self, *const Self, *mut Self, usize, bool, usize, usize, Option<GemmEpilogue<'_, Self>>, Option<&mut bool>) {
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
    unsafe fn pack_b_panel_fast(b: MatRef<Self>, pc: usize, kc: usize, col0: usize, nre: usize, dst: *mut Self) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return pack_b_panel_f64_avx2(b, pc, kc, col0, nre, dst);
        }
        pack_b_panel(b, pc, kc, col0, nre, dst);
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
        check_finite: bool,
    ) -> Option<bool> {
        if epilogue.is_some() {
            return None;
        }
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            if m == 1 && n == 1 && a.cs == 1 && b.rs == 1 {
                let v = dot_f64_avx2(a.ptr, b.ptr, k);
                *c = v;
                return Some(check_finite && !v.is_finite());
            }
            if n == 1 && a.cs == 1 && b.rs == 1 {
                return Some(gemv_matvec_f64_avx2(m, k, a, b.ptr, c, ldc, check_finite));
            }
            if m == 1 && b.cs == 1 {
                return Some(gemv_vecmat_f64_avx2(n, k, a, b, c, check_finite));
            }
            if m <= 96 && n <= 96 && k <= 96 && m * n * k < PAR_GEMM && a.cs == 1 && (b.cs == 1 || b.rs == 1) {
                return Some(gemm_small_f64_avx2(m, n, k, a, b, c, ldc, check_finite));
            }
        }
        None
    }
    #[cfg(feature = "blas")]
    unsafe fn try_blas(m: usize, n: usize, k: usize, a: MatRef<Self>, b: MatRef<Self>, c: *mut Self, ldc: usize) -> bool {
        crate::blas::dgemm(m, n, k, a, b, c, ldc)
    }
    const MR: usize = 6;
    const NR: usize = 8;
    const KC: usize = 256;
    const MC: usize = 72;
    const NC: usize = 1024;
    const PAR_WORK_PER_THREAD: usize = 2 * 1024 * 1024;
    #[inline]
    unsafe fn kernel(kc: usize, a: *const f64, b: *const f64, c: *mut f64, ldc: usize, acc: bool, mr: usize, nr: usize) {
        #[cfg(target_arch = "x86_64")]
        if has_avx2_fma() {
            return kernel_f64_avx2(kc, a, b, c, ldc, acc, mr, nr, None, None);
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
        T::pack_b_panel_fast(b, pc, kc, j0 + jr, nre, dst.add(jr * kc));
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
    check_finite: bool,
    kfn: unsafe fn(usize, *const T, *const T, *mut T, usize, bool, usize, usize, Option<GemmEpilogue<'_, T>>, Option<&mut bool>),
) -> bool {
    let (mr, nr) = (T::MR, T::NR);
    let mut any_bad = false;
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
                if check_finite { Some(&mut any_bad) } else { None },
            );
            ir += mr;
        }
        jr += nr;
    }
    any_bad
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
    let _ = gemm_execute(m, n, k, a, b, c, ldc, None, false);
}

/// Like [`gemm`], returning `true` if any written output element is non-finite
/// (checked in-register during the final K-panel stores when `check_finite` is true).
///
/// # Safety
/// Same contract as [`gemm`].
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn gemm_checked<T: GemmElem>(
    m: usize,
    n: usize,
    k: usize,
    a: MatRef<T>,
    b: MatRef<T>,
    c: *mut T,
    ldc: usize,
    check_finite: bool,
) -> bool {
    gemm_execute(m, n, k, a, b, c, ldc, None, check_finite)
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
    let _ = gemm_execute(m, n, k, a, b, c, ldc, Some(epilogue), false);
}

/// Like [`gemm_epilogue`], returning `true` if any written output element is non-finite.
///
/// # Safety
/// Same contract as [`gemm_epilogue`].
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn gemm_epilogue_checked<T: GemmElem>(
    m: usize,
    n: usize,
    k: usize,
    a: MatRef<T>,
    b: MatRef<T>,
    c: *mut T,
    ldc: usize,
    epilogue: GemmEpilogue<'_, T>,
    check_finite: bool,
) -> bool {
    gemm_execute(m, n, k, a, b, c, ldc, Some(epilogue), check_finite)
}

/// Choose a balanced 2D `(tm, tn_sub)` grid for `use_threads` threads over `m_tiles` MR-strips
/// and `n_panels` NR-panels so cores do not sit idle in a partial second wave.
#[inline]
fn choose_2d_grid(m_tiles: usize, n_panels: usize, use_threads: usize) -> (usize, usize) {
    if use_threads <= 1 {
        return (1, 1);
    }
    // Prefer 1D M-partition when M has at least one MR-strip per thread (zero A-pack sharing needed).
    if m_tiles >= use_threads {
        return (use_threads, 1);
    }
    // Skinny M (m_tiles < use_threads): choose (tm, tn_sub) maximizing active threads with balanced tiles.
    let mut best_tm = m_tiles.max(1);
    let mut best_tn = (use_threads / best_tm).min(n_panels).max(1);
    let mut best_score = best_tm * best_tn;
    for tm in 1..=m_tiles.min(use_threads) {
        let tn = (use_threads / tm).min(n_panels).max(1);
        let score = tm * tn;
        if score > best_score || (score == best_score && tm > best_tm) {
            best_score = score;
            best_tm = tm;
            best_tn = tn;
        }
    }
    (best_tm, best_tn)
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
    check_finite: bool,
) -> bool {
    if m == 0 || n == 0 {
        return false;
    }
    if k == 0 {
        let mut any_bad = false;
        for i in 0..m {
            for j in 0..n {
                let v = epilogue.map_or(T::zero(), |ep| ep.value(T::zero(), j));
                if check_finite && !v.to_f64().is_finite() {
                    any_bad = true;
                }
                *c.add(i * ldc + j) = v;
            }
        }
        return any_bad;
    }
    if let Some(any_bad) = T::try_fast_path(m, n, k, a, b, c, ldc, epilogue, check_finite) {
        return any_bad;
    }
    if epilogue.is_none() && T::try_blas(m, n, k, a, b, c, ldc) {
        // System BLAS does not report finiteness; return true so caller verifies if needed.
        return check_finite;
    }
    let work = m.saturating_mul(n).saturating_mul(k);
    // Keep sandboxed (memory-metered) runs strictly on the calling thread so
    // every scratch allocation stays accounted to the sandbox's thread-local meter.
    let avail_threads = if crate::budget::is_active() { 1 } else { pool::num_threads() };
    let use_threads = if avail_threads > 1 && work >= PAR_GEMM {
        (work / T::PAR_WORK_PER_THREAD).clamp(2, avail_threads)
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
    let any_bad = AtomicBool::new(false);

    // Canonical Goto/BLIS loop nest:
    //   jc (L3 N-slice) -> pc (K-slice) -> pack_b ONCE (shared in L3!)
    //   -> balanced 2D (tm x tn_sub) M/N dispatch (pack_a ONCE per strip) -> jr -> ir -> microkernel.
    with_scratch_b(b_bytes, |bp_raw| {
        let bp = bp_raw as *mut T;
        let bp_sync = SyncPtr(bp);
        let m_tiles = m.div_ceil(mr);
        let mut jc = 0;
        while jc < n {
            let nce = T::NC.min(n - jc);
            let n_panels = nce.div_ceil(nr);
            let (tm, tn_sub) = if par {
                choose_2d_grid(m_tiles, n_panels, use_threads)
            } else {
                (1, 1)
            };
            let mut pc = 0;
            while pc < k {
                let kce = T::KC.min(k - pc);
                let acc = pc > 0;
                let is_last_k = pc + kce == k;
                let ep = if is_last_k { epilogue } else { None };
                let check_now = check_finite && is_last_k;

                // Pack B[pc..pc+kce, jc..jc+nce] ONCE for all M blocks!
                // Only pay a parallel barrier for B-packing when B exceeds 1 MiB (otherwise
                // single-threaded L2/L3 copy is faster than waking/joining workers twice).
                if par && n_panels >= 8 && nce * kce * sz >= 1_048_576 {
                    let b_threads = use_threads.min(8);
                    let tasks = n_panels.min(b_threads * 2);
                    pool::global().parallel_for_limited(tasks, b_threads, &|t| {
                        let p0 = t * n_panels / tasks;
                        let p1 = (t + 1) * n_panels / tasks;
                        for panel in p0..p1 {
                            let jr = panel * nr;
                            let nre = nr.min(nce - jr);
                            T::pack_b_panel_fast(b, pc, kce, jc + jr, nre, bp_sync.get().add(jr * kce));
                        }
                    });
                } else {
                    pack_b(b, pc, kce, jc, nce, bp);
                }

                if tn_sub == 1 {
                    // 1D dynamic work-stealing M-split: break M into ~2-3 chunks per thread
                    // (bounded by T::MC) so every row of A is still packed exactly once while
                    // minimizing load imbalance and preemption tail latency on shared hosts.
                    let max_chunk_tiles = (T::MC / mr).max(1);
                    let (chunk_tiles, n_tasks) = if par && tm > 1 {
                        let ct = (m_tiles / (use_threads * 2)).clamp(2, max_chunk_tiles);
                        (ct, m_tiles.div_ceil(ct))
                    } else {
                        (m_tiles.max(1), 1)
                    };
                    let run_m_task = |ti: usize| {
                        let t0 = ti * chunk_tiles;
                        let t1 = (t0 + chunk_tiles).min(m_tiles);
                        if t0 >= t1 {
                            return;
                        }
                        let row_start = t0 * mr;
                        let row_end = (t1 * mr).min(m);
                        let mc_cap = T::MC.min((t1 - t0) * mr);
                        let a_bytes = mc_cap.div_ceil(mr) * mr * kce * sz + 64;
                        let mut local_bad = false;
                        with_scratch_a(a_bytes, |ap_raw| {
                            let ap = ap_raw as *mut T;
                            let mut i0 = row_start;
                            while i0 < row_end {
                                let mce = mc_cap.min(row_end - i0);
                                T::pack_a_fast(a, i0, mce, pc, kce, ap);
                                if run_gebp(
                                    kce,
                                    ap,
                                    bp_sync.get() as *const T,
                                    cptr.get(),
                                    ldc,
                                    i0,
                                    mce,
                                    jc,
                                    0,
                                    nce,
                                    acc,
                                    ep,
                                    check_now,
                                    kfn,
                                ) {
                                    local_bad = true;
                                }
                                i0 += mce;
                            }
                        });
                        if local_bad {
                            any_bad.store(true, Ordering::Relaxed);
                        }
                    };
                    if par && n_tasks > 1 {
                        pool::global().parallel_for_limited(n_tasks, use_threads, &run_m_task);
                    } else {
                        run_m_task(0);
                    }
                } else {
                    // 2D split (skinny M, wide N): pack A ONCE into a shared buffer so `tn_sub`
                    // column tasks reuse the exact same packed A strip without redundant packing!
                    let total_a_bytes = m_tiles * mr * kce * sz + 64;
                    with_scratch_a(total_a_bytes, |ap_raw| {
                        let ap_all = SyncPtr(ap_raw as *mut T);
                        // Pack A across `tm` row strips in parallel (when worth it).
                        if tm > 1 && m * kce >= 8_192 {
                            pool::global().parallel_for_limited(tm, tm, &|ti| {
                                let t0 = ti * m_tiles / tm;
                                let t1 = (ti + 1) * m_tiles / tm;
                                if t0 < t1 {
                                    let i0 = t0 * mr;
                                    let mce = (t1 * mr).min(m) - i0;
                                    T::pack_a_fast(a, i0, mce, pc, kce, ap_all.get().add(t0 * mr * kce));
                                }
                            });
                        } else {
                            T::pack_a_fast(a, 0, m, pc, kce, ap_all.get());
                        }
                        let total_tasks = tm * tn_sub;
                        pool::global().parallel_for_limited(total_tasks, use_threads, &|t| {
                            let (ti, tj) = (t / tn_sub, t % tn_sub);
                            let t0 = ti * m_tiles / tm;
                            let t1 = (ti + 1) * m_tiles / tm;
                            if t0 >= t1 {
                                return;
                            }
                            let i0 = t0 * mr;
                            let mce = (t1 * mr).min(m) - i0;
                            let p0 = tj * n_panels / tn_sub;
                            let p1 = (tj + 1) * n_panels / tn_sub;
                            let jr_start = (p0 * nr).min(nce);
                            let jr_end = (p1 * nr).min(nce);
                            if jr_start >= jr_end {
                                return;
                            }
                            if run_gebp(
                                kce,
                                ap_all.get().add(t0 * mr * kce) as *const T,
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
                                check_now,
                                kfn,
                            ) {
                                any_bad.store(true, Ordering::Relaxed);
                            }
                        });
                    });
                }
                pc += kce;
            }
            jc += nce;
        }
    });
    any_bad.load(Ordering::Relaxed)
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

    #[test]
    fn gemm_f64_256_parallel_and_small_packed_transposed() {
        let mut rng = crate::rng::Rng::new(42);
        // 1. Small stack-packed GEMM (64x64 and non-multiple 67x71x65) for both A@B and A@B^T.
        for &(m, n, k) in &[(64, 64, 64), (67, 71, 65), (96, 64, 80)] {
            let a: Vec<f64> = (0..m * k).map(|_| rng.normal()).collect();
            let b: Vec<f64> = (0..k * n).map(|_| rng.normal()).collect();
            let mut bt = vec![0.0f64; n * k];
            for p in 0..k {
                for j in 0..n {
                    bt[j * k + p] = b[p * n + j];
                }
            }
            let want = naive(m, n, k, &a, &b);
            let mut c_ab = vec![0.0f64; m * n];
            let mut c_abt = vec![0.0f64; m * n];
            gemm_slices(m, n, k, &a, &b, &mut c_ab);
            unsafe {
                gemm(
                    m,
                    n,
                    k,
                    MatRef { ptr: a.as_ptr(), rs: k as isize, cs: 1 },
                    MatRef { ptr: bt.as_ptr(), rs: 1, cs: k as isize },
                    c_abt.as_mut_ptr(),
                    n,
                );
            }
            for i in 0..m * n {
                assert!((c_ab[i] - want[i]).abs() < 1e-10, "small A@B {m}x{n}x{k}");
                assert!((c_abt[i] - want[i]).abs() < 1e-10, "small A@B.T {m}x{n}x{k}");
            }
        }
        // 2. Parallel 256x256 f64 GEMM (A@B, A@B.T, A.T@B) verified against single-thread reference.
        let (m, n, k) = (256, 256, 256);
        let a: Vec<f64> = (0..m * k).map(|_| rng.normal() * 0.1).collect();
        let b: Vec<f64> = (0..k * n).map(|_| rng.normal() * 0.1).collect();
        let mut at = vec![0.0f64; k * m];
        let mut bt = vec![0.0f64; n * k];
        for i in 0..m {
            for p in 0..k {
                at[p * m + i] = a[i * k + p];
            }
        }
        for p in 0..k {
            for j in 0..n {
                bt[j * k + p] = b[p * n + j];
            }
        }
        let mut c_ab = vec![0.0f64; m * n];
        let mut c_abt = vec![0.0f64; m * n];
        let mut c_atb = vec![0.0f64; m * n];
        gemm_slices(m, n, k, &a, &b, &mut c_ab);
        unsafe {
            gemm(
                m,
                n,
                k,
                MatRef { ptr: a.as_ptr(), rs: k as isize, cs: 1 },
                MatRef { ptr: bt.as_ptr(), rs: 1, cs: k as isize },
                c_abt.as_mut_ptr(),
                n,
            );
            gemm(
                m,
                n,
                k,
                MatRef { ptr: at.as_ptr(), rs: 1, cs: m as isize },
                MatRef { ptr: b.as_ptr(), rs: n as isize, cs: 1 },
                c_atb.as_mut_ptr(),
                n,
            );
        }
        for idx in (0..m * n).step_by(17) {
            let (i, j) = (idx / n, idx % n);
            let mut want = 0.0f64;
            for p in 0..k {
                want += a[i * k + p] * b[p * n + j];
            }
            assert!((c_ab[idx] - want).abs() < 1e-11, "256x256 A@B at {idx}");
            assert!((c_abt[idx] - want).abs() < 1e-11, "256x256 A@B.T at {idx}");
            assert!((c_atb[idx] - want).abs() < 1e-11, "256x256 A.T@B at {idx}");
        }
    }
}
