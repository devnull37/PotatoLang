//! Optional system BLAS fast path (cargo feature `blas`).
//!
//! The library is opened at runtime with `dlopen`, so a build with the
//! feature has no link-time dependency and still runs (on the crate's own
//! GEMM) where no BLAS is installed. Search order:
//!
//! 1. `PTL_BLAS_LIB` (a path or soname),
//! 2. `libopenblas.so.0`, `libopenblas.so`, `libmkl_rt.so`, `libblis.so.4`,
//!    `libblas.so.3`.
//!
//! The library must export `cblas_sgemm`/`cblas_dgemm`. `PTL_BLAS=0` turns
//! the fast path off at startup; [`set_enabled`] toggles it at runtime (the
//! benchmarks use that to time the crate's own kernels against BLAS).
//! Matrices go to BLAS only when the work is at least [`MIN_WORK`] and both
//! operands are row- or column-major (stride 1 on one axis); broadcast or
//! oddly strided operands use the crate's GEMM.
//!
//! Note: OpenBLAS 0.3.29's CPU detection can pick an unsupported kernel on
//! some virtual CPUs; set `OPENBLAS_CORETYPE=Haswell` (or the right core)
//! before the first call if loading crashes with an illegal instruction.

use crate::gemm::MatRef;
use std::ffi::{c_char, c_int, c_void, CString};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

/// GEMMs with fewer multiply-adds than this (m*n*k) stay on the crate's kernel.
pub const MIN_WORK: usize = 32 * 32 * 32;

extern "C" {
    fn dlopen(filename: *const c_char, flag: c_int) -> *mut c_void;
    fn dlsym(handle: *mut c_void, symbol: *const c_char) -> *mut c_void;
}
const RTLD_NOW: c_int = 2;
const ROW_MAJOR: c_int = 101;
const NO_TRANS: c_int = 111;
const TRANS: c_int = 112;

type Sgemm = unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_int, c_int, f32, *const f32, c_int, *const f32, c_int, f32, *mut f32, c_int);
type Dgemm = unsafe extern "C" fn(c_int, c_int, c_int, c_int, c_int, c_int, f64, *const f64, c_int, *const f64, c_int, f64, *mut f64, c_int);
type SetThreads = unsafe extern "C" fn(c_int);

struct Lib {
    name: String,
    sgemm: Sgemm,
    dgemm: Dgemm,
    set_threads: Option<SetThreads>,
}

static LIB: OnceLock<Option<Lib>> = OnceLock::new();
static ENABLED: AtomicBool = AtomicBool::new(true);

fn load() -> Option<Lib> {
    if std::env::var("PTL_BLAS").map(|v| v == "0").unwrap_or(false) {
        ENABLED.store(false, Ordering::Relaxed);
    }
    let mut names: Vec<String> = Vec::new();
    if let Ok(p) = std::env::var("PTL_BLAS_LIB") {
        names.push(p);
    }
    names.extend(["libopenblas.so.0", "libopenblas.so", "libmkl_rt.so", "libblis.so.4", "libblas.so.3"].map(String::from));
    for name in names {
        let Ok(c) = CString::new(name.clone()) else { continue };
        // SAFETY: plain C calls with valid NUL-terminated strings.
        unsafe {
            let h = dlopen(c.as_ptr(), RTLD_NOW);
            if h.is_null() {
                continue;
            }
            let sym = |s: &str| {
                let cs = CString::new(s).unwrap();
                dlsym(h, cs.as_ptr())
            };
            let (s, d) = (sym("cblas_sgemm"), sym("cblas_dgemm"));
            if s.is_null() || d.is_null() {
                continue;
            }
            let t = sym("openblas_set_num_threads");
            let t = if t.is_null() { sym("MKL_Set_Num_Threads") } else { t };
            return Some(Lib {
                name,
                sgemm: std::mem::transmute::<*mut c_void, Sgemm>(s),
                dgemm: std::mem::transmute::<*mut c_void, Dgemm>(d),
                set_threads: if t.is_null() { None } else { Some(std::mem::transmute::<*mut c_void, SetThreads>(t)) },
            });
        }
    }
    None
}

fn lib() -> Option<&'static Lib> {
    LIB.get_or_init(load).as_ref()
}

/// Name of the loaded BLAS library, if any.
pub fn library() -> Option<&'static str> {
    lib().map(|l| l.name.as_str())
}

/// True when GEMM calls may go to the system BLAS.
pub fn enabled() -> bool {
    lib().is_some() && ENABLED.load(Ordering::Relaxed)
}

/// Turn the BLAS fast path on or off (no effect when no library loaded).
pub fn set_enabled(on: bool) {
    let _ = lib();
    ENABLED.store(on, Ordering::Relaxed);
}

/// (transpose flag, leading dimension) for a strided operand, if BLAS can read it.
fn layout<T>(m: &MatRef<T>, rows: usize, cols: usize) -> Option<(c_int, c_int)> {
    let ok = |ld: isize, min: usize| ld >= min.max(1) as isize && ld <= c_int::MAX as isize;
    if (m.cs == 1 || cols == 1) && ok(m.rs, cols) {
        Some((NO_TRANS, m.rs as c_int))
    } else if (m.rs == 1 || rows == 1) && ok(m.cs, rows) {
        Some((TRANS, m.cs as c_int))
    } else {
        None
    }
}

macro_rules! gemm_fn {
    ($name:ident, $t:ty, $field:ident) => {
        /// `C = A * B` through the system BLAS. Returns false (and does
        /// nothing) when BLAS is off or cannot take the layout.
        ///
        /// # Safety
        /// Same contract as [`crate::gemm::gemm`].
        pub unsafe fn $name(m: usize, n: usize, k: usize, a: MatRef<$t>, b: MatRef<$t>, c: *mut $t, ldc: usize) -> bool {
            if m.saturating_mul(n).saturating_mul(k) < MIN_WORK || !ENABLED.load(Ordering::Relaxed) {
                return false;
            }
            let Some(l) = lib() else { return false };
            if m.max(n).max(k).max(ldc) > c_int::MAX as usize {
                return false;
            }
            let (Some((ta, lda)), Some((tb, ldb))) = (layout(&a, m, k), layout(&b, k, n)) else { return false };
            if let Some(st) = l.set_threads {
                st(crate::pool::num_threads() as c_int);
            }
            (l.$field)(ROW_MAJOR, ta, tb, m as c_int, n as c_int, k as c_int, 1.0, a.ptr, lda, b.ptr, ldb, 0.0, c, ldc as c_int);
            true
        }
    };
}
gemm_fn!(sgemm, f32, sgemm);
gemm_fn!(dgemm, f64, dgemm);
