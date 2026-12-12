//! M6: reuse consumed, unique floating temporaries without changing tape values.
use crate::{fused::TileUnary, DType, ErrorKind, Result, Tensor, TensorError};
use std::sync::Arc;

#[inline(always)]
fn map_base<T: Copy, F: Fn(T) -> T>(data: &mut [T], f: F) {
    for x in data { *x = f(*x); }
}
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2,fma")]
unsafe fn map_avx2<T: Copy, F: Fn(T) -> T>(data: &mut [T], f: F) { map_base(data, f); }
fn map_in_place<T: Copy, F: Fn(T) -> T>(data: &mut [T], f: F) {
    #[cfg(target_arch = "x86_64")]
    if crate::cpu::has_avx2_fma() { unsafe { map_avx2(data, f) }; return; }
    map_base(data, f);
}

impl Tensor {
    /// The caller has consumed this value. Shared buffers, views and tape values
    /// decline reuse, so aliases and VJP snapshots always retain their contents.
    pub fn try_unary_in_place(&mut self, op: TileUnary) -> Result<bool> {
        if !self.is_unique() || !self.is_contiguous() || self.is_tracked()
            || self.offset != 0 || self.storage.len() != self.numel()
            || !self.dtype().is_float() || !matches!(op, TileUnary::Neg | TileUnary::Abs | TileUnary::Relu | TileUnary::Tanh | TileUnary::Sqrt | TileUnary::Log) {
            return Ok(false);
        }
        let check = !crate::nonfinite_allowed();
        macro_rules! run {
            ($t:ty) => {{
                let data = self.data_mut::<$t>()?;
                // Validate first: a fault does not partially overwrite the value.
                if check && matches!(op, TileUnary::Sqrt | TileUnary::Log)
                    && data.iter().any(|&x| x.is_finite() && match op {
                    TileUnary::Sqrt => x < 0.0, TileUnary::Log => x <= 0.0, _ => false,
                }) {
                    return Err(TensorError::new(ErrorKind::Nonfinite,
                        format!("{op:?} created NaN or infinity from finite inputs")));
                }
                match op {
                    TileUnary::Neg => map_in_place(data, |x: $t| -x),
                    TileUnary::Abs => map_in_place(data, |x: $t| x.abs()),
                    TileUnary::Relu => map_in_place(data, |x: $t| if x > 0.0 { x } else { 0.0 }),
                    TileUnary::Tanh => map_in_place(data, |x: $t| x.tanh()),
                    TileUnary::Sqrt => map_in_place(data, |x: $t| x.sqrt()),
                    TileUnary::Log => map_in_place(data, |x: $t| x.ln()),
                    _ => unreachable!(),
                }
            }};
        }
        match self.dtype() { DType::F32 => run!(f32), DType::F64 => run!(f64), _ => unreachable!() }
        Ok(true)
    }

    /// In-place `self = self op s` on a consumed, unique contiguous float tensor
    /// (`op` in `Add | Sub | Mul | Div`). Uses 4-YMM AVX2 with fused finite checks
    /// (skipping finite checks altogether when `Mul` has `|s| <= 1.0` or `Div` has
    /// `|s| >= 1.0`, since finite floats can mathematically never overflow).
    /// Declines shared/view/tracked tensors (and potentially overflowing ops when
    /// `require_no_overflow_risk` is true so named variables are never mutated on fault).
    pub fn try_binary_scalar_in_place(&mut self, op: crate::fused::TileBinary, s: f64) -> Result<bool> {
        self.try_binary_scalar_in_place_opts(op, s, false)
    }

    /// Like [`Tensor::try_binary_scalar_in_place`], but when `preserve_on_fault` is true
    /// (for named-variable reassignments like `c = c / m`), declines reuse unless the
    /// operation is guaranteed not to overflow finite inputs (e.g. `Mul` with `|s| <= 1`
    /// or `Div` with `|s| >= 1`), preserving exact rollback semantics on `try/except`.
    pub fn try_binary_scalar_in_place_opts(
        &mut self,
        op: crate::fused::TileBinary,
        s: f64,
        preserve_on_fault: bool,
    ) -> Result<bool> {
        use crate::fused::TileBinary;
        use crate::simd::ArithOp;
        if !self.is_unique()
            || !self.is_contiguous()
            || self.is_tracked()
            || self.offset != 0
            || self.storage.len() != self.numel()
            || !self.dtype().is_float()
        {
            return Ok(false);
        }
        let aop = match op {
            TileBinary::Add => ArithOp::Add,
            TileBinary::Sub => ArithOp::Sub,
            TileBinary::Mul => ArithOp::Mul,
            TileBinary::Div => ArithOp::Div,
            _ => return Ok(false),
        };
        let check = !crate::nonfinite_allowed();
        if check {
            if !s.is_finite() || (self.dtype() == DType::F32 && !(s as f32).is_finite()) {
                return Ok(false);
            }
            if aop == ArithOp::Div && s == 0.0 {
                return Ok(false);
            }
        }
        // Mathematically impossible to create non-finite from finite inputs when:
        // - Mul with |s| <= 1.0 (|x * s| <= |x|)
        // - Div with |s| >= 1.0 (|x / s| <= |x|)
        let cannot_overflow = match aop {
            ArithOp::Mul => s.is_finite() && s.abs() <= 1.0,
            ArithOp::Div => s.is_finite() && s.abs() >= 1.0,
            _ => false,
        };
        if check && preserve_on_fault && !cannot_overflow {
            return Ok(false);
        }
        let need_scan = check && !cannot_overflow;
        let created_bad = match self.dtype() {
            DType::F64 => {
                let data = self.data_mut::<f64>()?;
                let n = data.len();
                let ptr = data.as_mut_ptr();
                if need_scan {
                    unsafe { crate::simd::arith_scalar_inplace_f64_created(aop, ptr, n, s) }
                } else {
                    unsafe { crate::simd::arith_scalar_f64_checked(aop, ptr, ptr, n, s, false, false) }
                }
            }
            DType::F32 => {
                let data = self.data_mut::<f32>()?;
                let n = data.len();
                let ptr = data.as_mut_ptr();
                if need_scan {
                    unsafe { crate::simd::arith_scalar_inplace_f32_created(aop, ptr, n, s as f32) }
                } else {
                    unsafe { crate::simd::arith_scalar_f32_checked(aop, ptr, ptr, n, s as f32, false, false) }
                }
            }
            _ => unreachable!(),
        };
        if need_scan && created_bad {
            return Err(TensorError::new(
                ErrorKind::Nonfinite,
                format!("{op:?} created NaN or infinity from finite inputs"),
            ));
        }
        Ok(true)
    }

    /// In-place same-width cast on a consumed, unique contiguous tensor:
    /// converts `i64 <-> f64` or `i32 <-> f32` directly in the existing 64B-aligned buffer
    /// (zero heap allocation, zero `Arc` re-allocation, L1d-hot write-over). Declines
    /// shared/view/tracked tensors or other dtype pairs.
    pub fn try_cast_same_width_in_place(&mut self, dst: DType) -> bool {
        let src = self.dtype();
        if src == dst {
            return true;
        }
        if !matches!(
            (src, dst),
            (DType::I64, DType::F64)
                | (DType::F64, DType::I64)
                | (DType::I32, DType::F32)
                | (DType::F32, DType::I32)
        ) || !self.is_unique()
            || !self.is_contiguous()
            || self.is_tracked()
            || self.offset != 0
            || self.storage.len() != self.numel()
        {
            return false;
        }
        // Mutate the unique Arc<Storage> in-place with zero heap allocations!
        let Some(slot) = Arc::get_mut(&mut self.storage) else {
            return false;
        };
        let old_storage = std::mem::replace(slot, crate::storage::Storage::Bool(crate::storage::ABuf::empty()));
        *slot = match (old_storage, dst) {
            (crate::storage::Storage::I64(mut buf), DType::F64) => {
                let n = buf.len();
                unsafe {
                    crate::simd::cast_i64_to_f64_inplace(buf.as_mut_ptr(), n);
                    crate::storage::Storage::F64(buf.into_transmuted::<f64>())
                }
            }
            (crate::storage::Storage::F64(mut buf), DType::I64) => {
                let n = buf.len();
                unsafe {
                    crate::simd::cast_f64_to_i64_inplace(buf.as_mut_ptr(), n);
                    crate::storage::Storage::I64(buf.into_transmuted::<i64>())
                }
            }
            (crate::storage::Storage::I32(mut buf), DType::F32) => {
                let n = buf.len();
                unsafe {
                    crate::simd::cast_i32_to_f32_inplace(buf.as_mut_ptr(), n);
                    crate::storage::Storage::F32(buf.into_transmuted::<f32>())
                }
            }
            (crate::storage::Storage::F32(mut buf), DType::I32) => {
                let n = buf.len();
                unsafe {
                    crate::simd::cast_f32_to_i32_inplace(buf.as_mut_ptr(), n);
                    crate::storage::Storage::I32(buf.into_transmuted::<i32>())
                }
            }
            _ => unreachable!(),
        };
        true
    }

    /// Reshape a consumed, unique contiguous untracked tensor in-place (mutating only
    /// inline `shape`/`strides` with zero heap allocations and zero `Arc` refcount traffic).
    /// Falls back to [`Tensor::reshape`] if shared, non-contiguous, or tracked.
    pub fn reshape_owned(mut self, shape: &[isize]) -> Result<Tensor> {
        if !self.is_unique() || !self.is_contiguous() || self.is_tracked() {
            return self.reshape(shape);
        }
        let n = self.numel();
        let mut infer = None;
        let mut known = 1usize;
        let mut new_shape = crate::shape::SmallDims::<usize>::new();
        for (i, &d) in shape.iter().enumerate() {
            if d == -1 {
                if infer.is_some() {
                    crate::error::bail!(Reshape, "reshape: only one -1 allowed in {:?}", shape)
                }
                infer = Some(i);
                new_shape.push(0);
            } else if d < 0 {
                crate::error::bail!(Reshape, "reshape: bad dim {} in {:?}", d, shape)
            } else {
                known *= d as usize;
                new_shape.push(d as usize);
            }
        }
        if let Some(i) = infer {
            if known == 0 || n % known != 0 {
                crate::error::bail!(
                    Reshape,
                    "reshape: cannot infer -1 for {} elements into {:?}",
                    n,
                    shape
                )
            }
            new_shape[i] = n / known;
        } else if known != n {
            crate::error::bail!(
                Reshape,
                "reshape: {:?} ({} elements) cannot become {:?}",
                self.shape,
                n,
                shape
            )
        }
        if new_shape.as_slice() != self.shape.as_slice() {
            self.strides = crate::shape::contiguous_strides_small(&new_shape);
            self.shape = new_shape;
        }
        Ok(self)
    }
}
