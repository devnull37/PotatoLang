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

/// AVX2+FMA 6x8 f64 microkernel: 12 ymm accumulators (4 doubles each).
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
    let mut acc = [[_mm256_setzero_pd(); 2]; 6];
    let mut ap = a;
    let mut bp = b;
    for _ in 0..kc {
        let b0 = _mm256_load_pd(bp);
        let b1 = _mm256_load_pd(bp.add(4));
        for (i, row) in acc.iter_mut().enumerate() {
            let av = _mm256_broadcast_sd(&*ap.add(i));
            row[0] = _mm256_fmadd_pd(av, b0, row[0]);
            row[1] = _mm256_fmadd_pd(av, b1, row[1]);
        }
        ap = ap.add(6);
        bp = bp.add(8);
    }
    if mr == 6 && nr == 8 {
        for (i, r) in acc.iter().enumerate() {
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
            if let Some(ep) = epilogue {
                if let Some(bias) = ep.bias {
                    v0 = _mm256_add_pd(v0, _mm256_loadu_pd(bias.as_ptr()));
                    v1 = _mm256_add_pd(v1, _mm256_loadu_pd(bias.as_ptr().add(4)));
                }
                if ep.activation == GemmActivation::Relu {
                    let zero = _mm256_setzero_pd();
                    v0 = _mm256_and_pd(v0, _mm256_cmp_pd(v0, zero, _CMP_GT_OQ));
                    v1 = _mm256_and_pd(v1, _mm256_cmp_pd(v1, zero, _CMP_GT_OQ));
                }
            }
            _mm256_storeu_pd(cp, v0);
            _mm256_storeu_pd(cp.add(4), v1);
        }
    } else {
        let mut tmp = [0f64; 48];
        for (i, r) in acc.iter().enumerate() {
            _mm256_storeu_pd(tmp.as_mut_ptr().add(i * 8), r[0]);
            _mm256_storeu_pd(tmp.as_mut_ptr().add(i * 8 + 4), r[1]);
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
    if mr == 6 && nr == 16 {
        for (i, r) in rows.iter().enumerate() {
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
            if let Some(ep) = epilogue {
                if let Some(bias) = ep.bias {
                    v0 = _mm256_add_ps(v0, _mm256_loadu_ps(bias.as_ptr()));
                    v1 = _mm256_add_ps(v1, _mm256_loadu_ps(bias.as_ptr().add(8)));
                }
                if ep.activation == GemmActivation::Relu {
                    let zero = _mm256_setzero_ps();
                    v0 = _mm256_and_ps(v0, _mm256_cmp_ps(v0, zero, _CMP_GT_OQ));
                    v1 = _mm256_and_ps(v1, _mm256_cmp_ps(v1, zero, _CMP_GT_OQ));
                }
            }
            _mm256_storeu_ps(cp, v0);
            _mm256_storeu_ps(cp.add(8), v1);
        }
    } else {
        let mut tmp = [0f32; 96];
        for (i, r) in rows.iter().enumerate() {
            _mm256_storeu_ps(tmp.as_mut_ptr().add(i * 16), r[0]);
            _mm256_storeu_ps(tmp.as_mut_ptr().add(i * 16 + 8), r[1]);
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
        kernel_f32_portable(kc, a, b, c, ldc, acc, mr, nr);
        if let Some(ep) = ep {
            ep.tile(c, ldc, mr, nr);
        }
    }
    #[cfg(feature = "blas")]
    unsafe fn try_blas(m: usize, n: usize, k: usize, a: MatRef<Self>, b: MatRef<Self>, c: *mut Self, ldc: usize) -> bool {
        crate::blas::sgemm(m, n, k, a, b, c, ldc)
    }
    const MR: usize = 6;
    const NR: usize = 16;
    const KC: usize = 192;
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
        kernel_f64_portable(kc, a, b, c, ldc, acc, mr, nr);
        if let Some(ep) = ep {
            ep.tile(c, ldc, mr, nr);
        }
    }
    #[cfg(feature = "blas")]
    unsafe fn try_blas(m: usize, n: usize, k: usize, a: MatRef<Self>, b: MatRef<Self>, c: *mut Self, ldc: usize) -> bool {
        crate::blas::dgemm(m, n, k, a, b, c, ldc)
    }
    const MR: usize = 6;
    const NR: usize = 8;
    const KC: usize = 256;
    const MC: usize = 96;
    const NC: usize = 256;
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
    static SCRATCH: RefCell<ABuf<u8>> = RefCell::new(ABuf::zeroed(0));
}

fn with_scratch<R>(bytes: usize, f: impl FnOnce(*mut u8) -> R) -> R {
    SCRATCH.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() < bytes {
            *s = ABuf::zeroed(bytes.next_power_of_two());
        }
        f(s.as_mut_ptr())
    })
}

/// Pack `kc x nc` of B (rows `pc..`, cols `j0..`) into NR-wide panels, zero padded.
unsafe fn pack_b<T: GemmElem>(b: MatRef<T>, pc: usize, kc: usize, j0: usize, nc: usize, dst: *mut T) {
    let nr = T::NR;
    let mut d = dst;
    let mut jr = 0;
    while jr < nc {
        let nre = nr.min(nc - jr);
        for p in 0..kc {
            let src = b.at(pc + p, j0 + jr);
            if b.cs == 1 && nre == nr {
                std::ptr::copy_nonoverlapping(src, d, nr);
            } else {
                for j in 0..nre {
                    *d.add(j) = *src.offset(j as isize * b.cs);
                }
                for j in nre..nr {
                    *d.add(j) = T::zero();
                }
            }
            d = d.add(nr);
        }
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

#[allow(clippy::too_many_arguments)]
unsafe fn macro_tile<T: GemmElem>(
    k: usize,
    a: MatRef<T>,
    b: MatRef<T>,
    c: *mut T,
    ldc: usize,
    i0: usize,
    mc: usize,
    j0: usize,
    nc: usize,
    epilogue: Option<GemmEpilogue<'_, T>>,
) {
    let (mr, nr) = (T::MR, T::NR);
    let kcmax = T::KC.min(k);
    let a_elems = mc.div_ceil(mr) * mr * kcmax;
    let b_elems = nc.div_ceil(nr) * nr * kcmax;
    let sz = std::mem::size_of::<T>();
    let a_bytes = (a_elems * sz).div_ceil(64) * 64;
    with_scratch(a_bytes + b_elems * sz + 64, |base| {
        let ap = base as *mut T;
        let bp = base.add(a_bytes) as *mut T;
        let mut pc = 0;
        while pc < k {
            let kc = T::KC.min(k - pc);
            pack_b(b, pc, kc, j0, nc, bp);
            pack_a(a, i0, mc, pc, kc, ap);
            let mut jr = 0;
            while jr < nc {
                let nre = nr.min(nc - jr);
                let mut ir = 0;
                while ir < mc {
                    let mre = mr.min(mc - ir);
                    let ep = if pc + kc == k {
                        epilogue.map(|ep| ep.at_column(j0 + jr))
                    } else {
                        None
                    };
                    T::kernel_epilogue(
                        kc,
                        ap.add(ir * kc),
                        bp.add(jr * kc),
                        c.add((i0 + ir) * ldc + j0 + jr),
                        ldc,
                        pc > 0,
                        mre,
                        nre,
                        ep,
                    );
                    ir += mr;
                }
                jr += nr;
            }
            pc += kc;
        }
    })
}

/// Work (m*n*k) above which GEMM uses the thread pool. A 64x64x64 product takes tens of
/// microseconds on one core, about what waking and joining the pool costs; on a busy machine
/// the pool made it 1.5x-3x slower (bench/sandbox `tensor`, December 2026), so products up to
/// 96^3 stay on the calling thread.
const PAR_GEMM: usize = 96 * 96 * 96;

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
    if epilogue.is_none() && T::try_blas(m, n, k, a, b, c, ldc) {
        return;
    }
    let threads = pool::num_threads();
    let par = threads > 1 && m.saturating_mul(n).saturating_mul(k) >= PAR_GEMM;
    let mut mc = T::MC.min(m.div_ceil(T::MR) * T::MR);
    let mut nc = T::NC.min(n.div_ceil(T::NR) * T::NR);
    if par {
        // Give each thread a tile before subdividing further. Oversplitting
        // small batches repacks the same A/B panels and leaves partial MR/NR
        // tiles, often costing more than it saves in load balancing.
        loop {
            let tasks = m.div_ceil(mc) * n.div_ceil(nc);
            if tasks >= threads {
                break;
            }
            if nc > 4 * T::NR && nc >= mc {
                nc = (nc / 2).div_ceil(T::NR) * T::NR;
            } else if mc > 4 * T::MR {
                mc = (mc / 2).div_ceil(T::MR) * T::MR;
            } else if nc > 4 * T::NR {
                nc = (nc / 2).div_ceil(T::NR) * T::NR;
            } else {
                break;
            }
        }
    }
    let tm = m.div_ceil(mc);
    let tn = n.div_ceil(nc);
    let cptr = SyncPtr(c);
    let task = |t: usize| {
        let (ti, tj) = (t / tn, t % tn);
        let i0 = ti * mc;
        let j0 = tj * nc;
        let mce = mc.min(m - i0);
        let nce = nc.min(n - j0);
        macro_tile(k, a, b, cptr.get(), ldc, i0, mce, j0, nce, epilogue);
    };
    if par && tm * tn > 1 {
        pool::parallel_for(tm * tn, &task);
    } else {
        for t in 0..tm * tn {
            task(t);
        }
    }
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
