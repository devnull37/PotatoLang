//! Runtime CPU feature detection and kernel-set dispatch.
//!
//! Every SIMD kernel exists in two builds: the baseline build (SSE2 on
//! x86-64, which the compiler auto-vectorises) and an AVX2+FMA build
//! (`#[target_feature]` wrappers plus hand-written intrinsics for GEMM,
//! `exp` and `sigmoid`). The choice is made once per process:
//!
//! * `PTL_SIMD=baseline` (or the legacy `PTL_NO_SIMD=1`) forces the baseline;
//! * `PTL_SIMD=avx2` asks for AVX2+FMA (ignored when the CPU lacks it);
//! * otherwise the best supported set is used.
//!
//! AVX-512 and NEON kernel sets are planned; [`KernelSet`] is
//! `#[non_exhaustive]` for them.

use std::sync::atomic::{AtomicU8, Ordering};

/// CPU features relevant to the kernels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CpuFeatures {
    pub sse2: bool,
    pub avx2: bool,
    pub fma: bool,
    pub avx512f: bool,
}

/// Detect CPU features at runtime.
pub fn cpu_features() -> CpuFeatures {
    #[cfg(target_arch = "x86_64")]
    {
        CpuFeatures {
            sse2: is_x86_feature_detected!("sse2"),
            avx2: is_x86_feature_detected!("avx2"),
            fma: is_x86_feature_detected!("fma"),
            avx512f: is_x86_feature_detected!("avx512f"),
        }
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        CpuFeatures { sse2: false, avx2: false, fma: false, avx512f: false }
    }
}

/// A set of kernels compiled for one instruction-set level.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KernelSet {
    /// Portable code for the target baseline (SSE2 on x86-64).
    Baseline,
    /// AVX2 + FMA (x86-64, Haswell and later).
    Avx2Fma,
}

impl KernelSet {
    pub fn name(self) -> &'static str {
        match self {
            KernelSet::Baseline => {
                if cfg!(target_arch = "x86_64") {
                    "sse2"
                } else {
                    "portable"
                }
            }
            KernelSet::Avx2Fma => "avx2+fma",
        }
    }
    /// True when this CPU can run the set.
    pub fn supported(self) -> bool {
        match self {
            KernelSet::Baseline => true,
            KernelSet::Avx2Fma => {
                let f = cpu_features();
                f.avx2 && f.fma
            }
        }
    }
}

const UNKNOWN: u8 = 0;
const BASELINE: u8 = 1;
const AVX2: u8 = 2;

static ACTIVE: AtomicU8 = AtomicU8::new(UNKNOWN);

fn detect() -> u8 {
    let env = std::env::var("PTL_SIMD").unwrap_or_default();
    let legacy_off = std::env::var("PTL_NO_SIMD").map(|v| v == "1").unwrap_or(false);
    let want_baseline = legacy_off || matches!(env.as_str(), "baseline" | "scalar" | "sse2" | "off" | "0");
    if !want_baseline && KernelSet::Avx2Fma.supported() {
        AVX2
    } else {
        BASELINE
    }
}

#[inline(always)]
fn active_code() -> u8 {
    match ACTIVE.load(Ordering::Relaxed) {
        UNKNOWN => {
            let c = detect();
            ACTIVE.store(c, Ordering::Relaxed);
            c
        }
        c => c,
    }
}

/// The kernel set in use.
pub fn kernel_set() -> KernelSet {
    if active_code() == AVX2 {
        KernelSet::Avx2Fma
    } else {
        KernelSet::Baseline
    }
}

/// Switch kernel sets at runtime (for tests and benchmarks). Returns false,
/// and changes nothing, when the CPU cannot run `set`. Results of the two sets
/// agree within floating-point tolerance, not bit for bit.
pub fn set_kernel_set(set: KernelSet) -> bool {
    if !set.supported() {
        return false;
    }
    ACTIVE.store(if set == KernelSet::Avx2Fma { AVX2 } else { BASELINE }, Ordering::Relaxed);
    true
}

/// True when the AVX2+FMA kernels are in use.
#[inline]
pub fn has_avx2_fma() -> bool {
    active_code() == AVX2
}

/// Name of the active kernel set: `"avx2+fma"` or `"sse2"`.
pub fn kernel_name() -> &'static str {
    kernel_set().name()
}
