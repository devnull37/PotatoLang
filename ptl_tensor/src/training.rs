//! M5 functional optimizers and aligned minibatches. Updates never retain an AD tape.
use crate::{no_grad, DType, ErrorKind, Idx, Result, Rng, Tensor, TensorError};
use crate::storage::ABuf;
#[derive(Clone, Debug)]
pub struct AdamState {
    pub step: u64,
    pub m: Tensor,
    pub v: Tensor,
}
#[derive(Clone, Copy, Debug)]
pub struct AdamOptions {
    pub lr: f64,
    pub beta1: f64,
    pub beta2: f64,
    pub eps: f64,
}
impl Default for AdamOptions {
    fn default() -> Self {
        Self {
            lr: 1e-3,
            beta1: 0.9,
            beta2: 0.999,
            eps: 1e-8,
        }
    }
}
fn invalid(msg: &str) -> TensorError {
    TensorError::new(ErrorKind::Value, msg)
}
fn pair(p: &Tensor, g: &Tensor) -> Result<()> {
    if !p.dtype().is_float() || p.dtype() != g.dtype() {
        return Err(TensorError::new(
            ErrorKind::DType,
            "optimizer leaves must have the same floating dtype",
        ));
    }
    if p.shape() != g.shape() {
        return Err(TensorError::new(
            ErrorKind::Shape,
            "optimizer parameter/gradient shapes differ",
        )
        .with_shapes(p.shape(), g.shape()));
    }
    Ok(())
}
pub fn sgd(p: &Tensor, g: &Tensor, lr: f64) -> Result<Tensor> {
    pair(p, g)?;
    if !lr.is_finite() || lr < 0.0 {
        return Err(invalid("lr must be finite and nonnegative"));
    }
    no_grad(|| p.detach().sub(&g.detach().mul_scalar(lr)?))
}
pub fn adam_state(p: &Tensor) -> Result<AdamState> {
    if !p.dtype().is_float() {
        return Err(TensorError::new(
            ErrorKind::DType,
            "adam parameters must be floating",
        ));
    }
    Ok(AdamState {
        step: 0,
        m: p.zeros_like(),
        v: p.zeros_like(),
    })
}
pub fn adam(
    p: &Tensor,
    g: &Tensor,
    state: &AdamState,
    o: AdamOptions,
) -> Result<(Tensor, AdamState)> {
    let _profile_timer = crate::profile::kernel(|| "adam".into(), p.numel() as u64 * 20);
    pair(p, g)?;
    pair(p, &state.m)?;
    pair(p, &state.v)?;
    if !o.lr.is_finite()
        || o.lr < 0.0
        || !(0.0..1.0).contains(&o.beta1)
        || !(0.0..1.0).contains(&o.beta2)
        || !o.eps.is_finite()
        || o.eps <= 0.0
    {
        return Err(invalid(
            "Adam requires finite lr>=0, 0<=beta1,beta2<1, and eps>0",
        ));
    }
    let step = state
        .step
        .checked_add(1)
        .ok_or_else(|| invalid("Adam step overflow"))?;
    let (c1, c2) = (
        1.0 - o.beta1.powf(step as f64),
        1.0 - o.beta2.powf(step as f64),
    );
    no_grad(|| {
        // One traversal per leaf, native output dtype, no intermediate tensor allocations.
        macro_rules! update {
            ($t:ty) => {{
                // Borrow dense inputs and write aligned outputs directly. Views
                // materialize only when needed; functional snapshots stay intact.
                let (pc, gc, mc, vc) = (p.contiguous(), g.contiguous(),
                    state.m.contiguous(), state.v.contiguous());
                let (pv, gv, mv, vv) = (pc.as_slice::<$t>()?, gc.as_slice::<$t>()?,
                    mc.as_slice::<$t>()?, vc.as_slice::<$t>()?);
                let mut out = ABuf::<$t>::for_overwrite(pv.len());
                let mut m = ABuf::<$t>::for_overwrite(pv.len());
                let mut v = ABuf::<$t>::for_overwrite(pv.len());
                adam_update(pv, gv, mv, vv, &mut out, &mut m, &mut v, o, c1, c2);
                (
                    Tensor::from_buf(out, p.shape().to_vec()),
                    Tensor::from_buf(m, p.shape().to_vec()),
                    Tensor::from_buf(v, p.shape().to_vec()),
                )
            }};
        }
        let (out, m, v) = match p.dtype() {
            DType::F32 => update!(f32),
            DType::F64 => update!(f64),
            _ => unreachable!(),
        };
        let out = crate::numerics::checked(out, &[p, g, &state.m, &state.v], "adam", true)?;
        let m = crate::numerics::checked(m, &[g, &state.m], "adam first moment", true)?;
        let v = crate::numerics::checked(v, &[g, &state.v], "adam second moment", true)?;
        Ok((out, AdamState { step, m, v }))
    })
}

trait AdamElem: crate::dtype::Elem {
    #[allow(clippy::too_many_arguments)]
    fn vector_update(p: &[Self], g: &[Self], old_m: &[Self], old_v: &[Self],
        out: &mut [Self], m: &mut [Self], v: &mut [Self], o: AdamOptions, c1: f64, c2: f64) -> usize;
}

// Four f64 lanes preserve the scalar optimizer's operation order, including
// rounding each moment to the storage dtype before bias correction. No FMA or
// reciprocal approximations: vector division/sqrt obey the existing tolerances.
macro_rules! adam_vector {
    ($t:ty, $name:ident, $load:ident, $store:ident, $round:ident) => {
        impl AdamElem for $t {
            fn vector_update(p: &[Self], g: &[Self], old_m: &[Self], old_v: &[Self],
                out: &mut [Self], m: &mut [Self], v: &mut [Self], o: AdamOptions, c1: f64, c2: f64) -> usize {
                #[cfg(target_arch = "x86_64")]
                if crate::has_avx2_fma() {
                    // SAFETY: the caller supplies equally sized, nonaliasing outputs;
                    // the AVX2 CPU feature is checked and every load/store has four lanes.
                    return unsafe { $name(p, g, old_m, old_v, out, m, v, o, c1, c2) };
                }
                // No vector unit here: the scalar loop does every element.
                #[cfg(not(target_arch = "x86_64"))]
                let _ = (p, g, old_m, old_v, out, m, v, o, c1, c2);
                0
            }
        }
        #[cfg(target_arch = "x86_64")]
        #[target_feature(enable = "avx2")]
        #[allow(clippy::too_many_arguments)]
        unsafe fn $name(p: &[$t], g: &[$t], old_m: &[$t], old_v: &[$t],
            out: &mut [$t], m: &mut [$t], v: &mut [$t], o: AdamOptions, c1: f64, c2: f64) -> usize {
            use std::arch::x86_64::*;
            let (b1, b2) = (_mm256_set1_pd(o.beta1), _mm256_set1_pd(o.beta2));
            let (b1c, b2c) = (_mm256_set1_pd(1.0-o.beta1), _mm256_set1_pd(1.0-o.beta2));
            let (c1, c2, lr, eps) = (_mm256_set1_pd(c1), _mm256_set1_pd(c2),
                _mm256_set1_pd(o.lr), _mm256_set1_pd(o.eps));
            let mut i = 0;
            while i + 4 <= p.len() {
                let gi = $load(g.as_ptr().add(i));
                let mi = $round(_mm256_add_pd(_mm256_mul_pd(b1, $load(old_m.as_ptr().add(i))),
                    _mm256_mul_pd(b1c, gi)));
                let vi = $round(_mm256_add_pd(_mm256_mul_pd(b2, $load(old_v.as_ptr().add(i))),
                    _mm256_mul_pd(_mm256_mul_pd(b2c, gi), gi)));
                let delta = _mm256_div_pd(_mm256_mul_pd(lr, _mm256_div_pd(mi, c1)),
                    _mm256_add_pd(_mm256_sqrt_pd(_mm256_div_pd(vi, c2)), eps));
                $store(out.as_mut_ptr().add(i), _mm256_sub_pd($load(p.as_ptr().add(i)), delta));
                $store(m.as_mut_ptr().add(i), mi);
                $store(v.as_mut_ptr().add(i), vi);
                i += 4;
            }
            i
        }
    }
}
#[cfg(target_arch = "x86_64")]
use std::arch::x86_64::{__m256d, _mm_loadu_ps, _mm_storeu_ps, _mm256_cvtps_pd, _mm256_cvtpd_ps};
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn load_f32(p: *const f32) -> __m256d { _mm256_cvtps_pd(_mm_loadu_ps(p)) }
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn store_f32(p: *mut f32, x: __m256d) { _mm_storeu_ps(p, _mm256_cvtpd_ps(x)); }
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn round_f32(x: __m256d) -> __m256d { _mm256_cvtps_pd(_mm256_cvtpd_ps(x)) }
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn round_f64(x: __m256d) -> __m256d { x }
adam_vector!(f32, adam_f32_avx2, load_f32, store_f32, round_f32);
adam_vector!(f64, adam_f64_avx2, _mm256_loadu_pd, _mm256_storeu_pd, round_f64);

#[allow(clippy::too_many_arguments)]
fn adam_update<T: AdamElem>(p: &[T], g: &[T], old_m: &[T], old_v: &[T],
    out: &mut [T], m: &mut [T], v: &mut [T], o: AdamOptions, c1: f64, c2: f64) {
    debug_assert!([g.len(), old_m.len(), old_v.len(), out.len(), m.len(), v.len()]
        .iter().all(|&len| len == p.len()));
    let start = T::vector_update(p, g, old_m, old_v, out, m, v, o, c1, c2);
    for i in start..p.len() {
        let gi = g[i].to_f64();
        m[i] = T::from_f64(o.beta1 * old_m[i].to_f64() + (1.0-o.beta1) * gi);
        v[i] = T::from_f64(o.beta2 * old_v[i].to_f64() + (1.0-o.beta2) * gi * gi);
        out[i] = T::from_f64(p[i].to_f64()
            - o.lr * (m[i].to_f64()/c1) / ((v[i].to_f64()/c2).sqrt()+o.eps));
    }
}
/// Global L2 norm with scaled accumulation, avoiding overflow for large gradients.
/// Uses native-dtype AVX2 `abs_max` and `sum_sq` (zero `to_f64_vec()` copies!).
pub fn clip_grad_norm(g: &[&Tensor], max_norm: f64) -> Result<Vec<Tensor>> {
    if !max_norm.is_finite() || max_norm < 0.0 {
        return Err(invalid("max_norm must be finite and nonnegative"));
    }
    let check = !crate::nonfinite_allowed();
    let mut largest = 0.0f64;
    for t in g {
        if !t.dtype().is_float() {
            return Err(TensorError::new(
                ErrorKind::DType,
                "gradient leaves must be floating",
            ));
        }
        let tc = t.contiguous();
        let am = match tc.dtype() {
            DType::F32 => crate::simd::abs_max_f32(tc.contig_slice::<f32>()) as f64,
            DType::F64 => crate::simd::abs_max_f64(tc.contig_slice::<f64>()),
            _ => unreachable!(),
        };
        if check && !am.is_finite() {
            return Err(TensorError::new(
                ErrorKind::Nonfinite,
                "clip_grad_norm received a non-finite gradient",
            ));
        }
        if am > largest {
            largest = am;
        }
    }
    let mut squares = 0.0f64;
    if largest > 0.0 {
        let safe_direct = largest > 1e-100 && largest < 1e100;
        let inv_l = 1.0 / largest;
        for t in g {
            let tc = t.contiguous();
            match tc.dtype() {
                DType::F32 => {
                    let s = tc.contig_slice::<f32>();
                    if safe_direct && largest < 1e15 && largest > 1e-15 {
                        squares += (crate::simd::sum_sq_f32(s) as f64) * (inv_l * inv_l);
                    } else {
                        for &x in s {
                            let r = (x as f64) * inv_l;
                            squares += r * r;
                        }
                    }
                }
                DType::F64 => {
                    let s = tc.contig_slice::<f64>();
                    if safe_direct {
                        squares += crate::simd::sum_sq_f64(s) * (inv_l * inv_l);
                    } else {
                        for &x in s {
                            let r = x * inv_l;
                            squares += r * r;
                        }
                    }
                }
                _ => unreachable!(),
            }
        }
    }
    // Compute the ratio without materializing a norm that may exceed f64::MAX.
    let scale = if largest == 0.0 {
        1.0
    } else {
        (max_norm / largest / squares.sqrt()).min(1.0)
    };
    no_grad(|| g.iter().map(|t| t.detach().mul_scalar(scale)).collect())
}
/// Includes the final short batch. Shuffle permutes samples, preserving x/y alignment.
pub fn batches(
    x: &Tensor,
    y: &Tensor,
    size: usize,
    shuffle: bool,
    rng: &mut Rng,
) -> Result<Vec<(Tensor, Tensor)>> {
    if size == 0 {
        return Err(invalid("batch size must be positive"));
    }
    if x.ndim() == 0 || y.ndim() == 0 || x.shape()[0] != y.shape()[0] {
        return Err(TensorError::new(
            ErrorKind::Shape,
            "batches needs equal leading sample dimensions",
        )
        .with_shapes(x.shape(), y.shape()));
    }
    let n = x.shape()[0];
    if n > isize::MAX as usize {
        return Err(invalid(
            "batch sample count is too large for tensor indexing",
        ));
    }
    let mut order = if shuffle {
        (0..n as i64).collect::<Vec<_>>()
    } else {
        Vec::new()
    };
    if shuffle {
        rng.shuffle(&mut order);
    }
    let mut out = Vec::with_capacity(n.div_ceil(size));
    for start in (0..n).step_by(size) {
        let end = start.saturating_add(size).min(n);
        out.push(if shuffle {
            let ix = Tensor::from_vec(order[start..end].to_vec(), &[end - start])?;
            (x.take(&ix, 0)?, y.take(&ix, 0)?)
        } else {
            (
                x.slice(&[Idx::range(start as isize, end as isize)])?,
                y.slice(&[Idx::range(start as isize, end as isize)])?,
            )
        });
    }
    Ok(out)
}
