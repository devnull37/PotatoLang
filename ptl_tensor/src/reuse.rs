//! M6: reuse consumed, unique floating temporaries without changing tape values.
use crate::{fused::TileUnary, DType, ErrorKind, Result, Tensor, TensorError};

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
    /// (`op` in `Add | Sub | Mul | Div`). Declines shared/view/tracked tensors.
    pub fn try_binary_scalar_in_place(&mut self, op: crate::fused::TileBinary, s: f64) -> Result<bool> {
        use crate::fused::TileBinary;
        if !self.is_unique()
            || !self.is_contiguous()
            || self.is_tracked()
            || self.offset != 0
            || self.storage.len() != self.numel()
            || !self.dtype().is_float()
            || !matches!(op, TileBinary::Add | TileBinary::Sub | TileBinary::Mul | TileBinary::Div)
        {
            return Ok(false);
        }
        if !crate::nonfinite_allowed() {
            if !s.is_finite() || (self.dtype() == DType::F32 && !(s as f32).is_finite()) {
                return Ok(false);
            }
            if op == TileBinary::Div && s == 0.0 {
                return Ok(false);
            }
        }
        macro_rules! run {
            ($t:ty) => {{
                let sv = s as $t;
                let data = self.data_mut::<$t>()?;
                match op {
                    TileBinary::Add => map_in_place(data, |x: $t| x + sv),
                    TileBinary::Sub => map_in_place(data, |x: $t| x - sv),
                    TileBinary::Mul => map_in_place(data, |x: $t| x * sv),
                    TileBinary::Div => map_in_place(data, |x: $t| x / sv),
                    _ => unreachable!(),
                }
            }};
        }
        match self.dtype() {
            DType::F32 => run!(f32),
            DType::F64 => run!(f64),
            _ => unreachable!(),
        }
        if !crate::nonfinite_allowed() && crate::numerics::bad(self) {
            return Err(TensorError::new(
                ErrorKind::Nonfinite,
                format!("{op:?} created NaN or infinity from finite inputs"),
            ));
        }
        Ok(true)
    }
}
