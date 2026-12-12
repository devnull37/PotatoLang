//! Element types: the `DType` tag and the traits kernels are generic over.

use crate::storage::{ABuf, Storage};
use std::fmt;

/// Tensor element type. `F32` is the default for ML.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DType {
    F32,
    F64,
    I32,
    I64,
    Bool,
}

/// Every dtype, in a fixed order.
pub const ALL_DTYPES: [DType; 5] = [DType::F32, DType::F64, DType::I32, DType::I64, DType::Bool];

impl DType {
    /// Bytes per element.
    pub fn size_of(self) -> usize {
        match self {
            DType::F32 | DType::I32 => 4,
            DType::F64 | DType::I64 => 8,
            DType::Bool => 1,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            DType::F32 => "f32",
            DType::F64 => "f64",
            DType::I32 => "i32",
            DType::I64 => "i64",
            DType::Bool => "bool",
        }
    }
    pub fn is_float(self) -> bool {
        matches!(self, DType::F32 | DType::F64)
    }
    pub fn is_int(self) -> bool {
        matches!(self, DType::I32 | DType::I64)
    }
    /// True for dtypes that support arithmetic (`f32`, `f64`, `i32`, `i64`).
    pub fn is_numeric(self) -> bool {
        !matches!(self, DType::Bool)
    }
    /// Parse a dtype name. Canonical: `f32 f64 i32 i64 bool`; NumPy/PyTorch
    /// spellings (`float32`, `int64`, ...) are accepted. `float` is f64 and
    /// `int` is i64, as in NumPy.
    pub fn parse(s: &str) -> Option<DType> {
        match s {
            "f32" | "float32" => Some(DType::F32),
            "f64" | "float64" | "float" | "double" => Some(DType::F64),
            "i32" | "int32" => Some(DType::I32),
            "i64" | "int64" | "int" | "long" => Some(DType::I64),
            "bool" => Some(DType::Bool),
            _ => None,
        }
    }
}

impl fmt::Display for DType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for f32 {}
    impl Sealed for f64 {}
    impl Sealed for i32 {}
    impl Sealed for i64 {}
    impl Sealed for bool {}
}

/// A Rust type that can be stored in a tensor: `f32`, `f64`, `i32`, `i64`, `bool`.
pub trait Elem:
    sealed::Sealed + Copy + Send + Sync + PartialEq + PartialOrd + Default + fmt::Debug + 'static
{
    const DTYPE: DType;
    fn to_f64(self) -> f64;
    fn from_f64(v: f64) -> Self;
    #[doc(hidden)]
    fn buf(s: &Storage) -> Option<&ABuf<Self>>;
    #[doc(hidden)]
    fn buf_mut(s: &mut Storage) -> Option<&mut ABuf<Self>>;
    #[doc(hidden)]
    fn wrap(b: ABuf<Self>) -> Storage;
    /// Output buffer whose every element the caller overwrites.
    #[doc(hidden)]
    fn out_buf(len: usize) -> ABuf<Self>;
}

macro_rules! impl_elem {
    ($t:ty, $dt:ident, $to:expr, $from:expr, $out:path) => {
        impl Elem for $t {
            const DTYPE: DType = DType::$dt;
            #[inline(always)]
            fn to_f64(self) -> f64 {
                ($to)(self)
            }
            #[inline(always)]
            fn from_f64(v: f64) -> Self {
                ($from)(v)
            }
            fn buf(s: &Storage) -> Option<&ABuf<Self>> {
                match s {
                    Storage::$dt(b) => Some(b),
                    _ => None,
                }
            }
            fn buf_mut(s: &mut Storage) -> Option<&mut ABuf<Self>> {
                match s {
                    Storage::$dt(b) => Some(b),
                    _ => None,
                }
            }
            fn wrap(b: ABuf<Self>) -> Storage {
                Storage::$dt(b)
            }
            #[inline]
            fn out_buf(len: usize) -> ABuf<Self> {
                $out(len)
            }
        }
    };
}

impl_elem!(f32, F32, |x: f32| x as f64, |v: f64| v as f32, ABuf::for_overwrite);
impl_elem!(f64, F64, |x: f64| x, |v: f64| v, ABuf::for_overwrite);
impl_elem!(i32, I32, |x: i32| x as f64, |v: f64| v as i32, ABuf::for_overwrite);
impl_elem!(i64, I64, |x: i64| x as f64, |v: f64| v as i64, ABuf::for_overwrite);
impl_elem!(bool, Bool, |x: bool| if x { 1.0 } else { 0.0 }, |v: f64| v != 0.0, ABuf::zeroed);

/// Numeric element (`f32`, `f64`, `i32`, `i64`). Integer ops wrap on
/// overflow (NumPy behaviour for tensors).
pub trait Num: Elem + Pod {
    fn zero() -> Self;
    fn one() -> Self;
    fn add(self, o: Self) -> Self;
    fn sub(self, o: Self) -> Self;
    fn mul(self, o: Self) -> Self;
    /// Float: IEEE division. Int: truncating (internal use only; the public
    /// `/` on int tensors is true division to f64).
    fn div(self, o: Self) -> Self;
    /// Python `//` (floor division). Callers check integer zero beforehand.
    fn floor_div(self, o: Self) -> Self;
    /// Python `%` (floor modulo: sign of the divisor).
    fn floor_mod(self, o: Self) -> Self;
    /// Power. Callers check negative integer exponents beforehand.
    fn pow(self, o: Self) -> Self;
    fn neg(self) -> Self;
    fn abs(self) -> Self;
    fn max_of(self, o: Self) -> Self;
    fn min_of(self, o: Self) -> Self;
}

macro_rules! impl_num_float {
    ($t:ty) => {
        impl Num for $t {
            #[inline(always)]
            fn zero() -> Self { 0.0 }
            #[inline(always)]
            fn one() -> Self { 1.0 }
            #[inline(always)]
            fn add(self, o: Self) -> Self { self + o }
            #[inline(always)]
            fn sub(self, o: Self) -> Self { self - o }
            #[inline(always)]
            fn mul(self, o: Self) -> Self { self * o }
            #[inline(always)]
            fn div(self, o: Self) -> Self { self / o }
            #[inline(always)]
            fn floor_div(self, o: Self) -> Self { py_divmod(self, o).0 }
            #[inline(always)]
            fn floor_mod(self, o: Self) -> Self { py_divmod(self, o).1 }
            #[inline(always)]
            fn pow(self, o: Self) -> Self { self.powf(o) }
            #[inline(always)]
            fn neg(self) -> Self { -self }
            #[inline(always)]
            fn abs(self) -> Self { <$t>::abs(self) }
            #[inline(always)]
            fn max_of(self, o: Self) -> Self { if o > self || self.is_nan() { o } else { self } }
            #[inline(always)]
            fn min_of(self, o: Self) -> Self { if o < self || self.is_nan() { o } else { self } }
        }
    };
}
impl_num_float!(f32);
impl_num_float!(f64);

macro_rules! impl_num_int {
    ($t:ty) => {
        impl Num for $t {
            #[inline(always)]
            fn zero() -> Self { 0 }
            #[inline(always)]
            fn one() -> Self { 1 }
            #[inline(always)]
            fn add(self, o: Self) -> Self { self.wrapping_add(o) }
            #[inline(always)]
            fn sub(self, o: Self) -> Self { self.wrapping_sub(o) }
            #[inline(always)]
            fn mul(self, o: Self) -> Self { self.wrapping_mul(o) }
            #[inline(always)]
            fn div(self, o: Self) -> Self { if o == 0 { 0 } else { self.wrapping_div(o) } }
            #[inline(always)]
            fn floor_div(self, o: Self) -> Self {
                if o == 0 {
                    return 0;
                }
                let q = self.wrapping_div(o);
                if (self % o != 0) && ((self < 0) != (o < 0)) { q.wrapping_sub(1) } else { q }
            }
            #[inline(always)]
            fn floor_mod(self, o: Self) -> Self {
                if o == 0 {
                    return 0;
                }
                let r = self.wrapping_rem(o);
                if r != 0 && ((r < 0) != (o < 0)) { r.wrapping_add(o) } else { r }
            }
            #[inline(always)]
            fn pow(self, o: Self) -> Self {
                if o < 0 { 0 } else { self.wrapping_pow((o as i64).min(u32::MAX as i64) as u32) }
            }
            #[inline(always)]
            fn neg(self) -> Self { self.wrapping_neg() }
            #[inline(always)]
            fn abs(self) -> Self { self.wrapping_abs() }
            #[inline(always)]
            fn max_of(self, o: Self) -> Self { if o > self { o } else { self } }
            #[inline(always)]
            fn min_of(self, o: Self) -> Self { if o < self { o } else { self } }
        }
    };
}
impl_num_int!(i32);
impl_num_int!(i64);

/// Python's float `divmod` (CPython `float_divmod`): floor quotient and a
/// remainder with the sign of the divisor. Division by zero gives the IEEE
/// quotient and a NaN remainder (NumPy behaviour).
#[inline(always)]
pub(crate) fn py_divmod<T: Float>(a: T, b: T) -> (T, T) {
    let (af, bf) = (a.to_f64(), b.to_f64());
    if bf == 0.0 {
        return (T::from_f64(af / bf), T::from_f64(f64::NAN));
    }
    let (q, r) = py_divmod_f64(af, bf);
    // f32 inputs are exact in f64; the f64 result rounds once to f32.
    (T::from_f64(q), T::from_f64(r))
}

#[inline(always)]
fn py_divmod_f64(a: f64, b: f64) -> (f64, f64) {
    let mut m = a % b;
    let mut div = (a - m) / b;
    if m != 0.0 {
        if (b < 0.0) != (m < 0.0) {
            m += b;
            div -= 1.0;
        }
    } else {
        m = 0f64.copysign(b);
    }
    if div != 0.0 {
        let mut fl = div.floor();
        if div - fl > 0.5 {
            fl += 1.0;
        }
        div = fl;
    } else {
        div = 0f64.copysign(a / b);
    }
    (div, m)
}

/// Floating element (`f32`, `f64`).
pub trait Float: Num {
    fn exp(self) -> Self;
    fn ln(self) -> Self;
    fn tanh(self) -> Self;
    fn sqrt(self) -> Self;
    fn is_nan(self) -> bool;
    fn neg_infinity() -> Self;
    fn from_usize(n: usize) -> Self;
    /// Error function (fdlibm algorithm, computed in f64).
    fn erf(self) -> Self;
    /// `out[i] = exp(x[i])`; SIMD when available.
    fn exp_slice(x: &[Self], out: &mut [Self]);
    /// `v[i] = exp(v[i])` in place.
    fn exp_inplace(v: &mut [Self]);
    /// `out[i] = 1 / (1 + exp(-x[i]))`.
    fn sigmoid_slice(x: &[Self], out: &mut [Self]);
    /// `out[i] = ln(x[i])`.
    fn log_slice(x: &[Self], out: &mut [Self]);
    /// `out[i] = tanh(x[i])`.
    fn tanh_slice(x: &[Self], out: &mut [Self]);
    /// `out[i] = gelu(x[i])`.
    fn gelu_slice(x: &[Self], out: &mut [Self]);
    /// Fused `out[i] = exp(x[i] - m)` returning `sum(out)`.
    fn exp_sub_sum(x: &[Self], out: &mut [Self], m: Self) -> Self;
    /// Pointer-based uninit-safe transcendentals (used with `ABuf::from_uninit_fn`).
    unsafe fn exp_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool;
    unsafe fn sigmoid_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool;
    unsafe fn log_ptr(x: *const Self, out: *mut Self, n: usize);
    unsafe fn tanh_ptr(x: *const Self, out: *mut Self, n: usize);
    unsafe fn gelu_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool;
    unsafe fn softmax_rows_checked(x: *const Self, out: *mut Self, rows: usize, n: usize, log: bool, check_finite: bool) -> bool;
    unsafe fn exp_scale_sub_sum_ptr(x: *const Self, out: *mut Self, n: usize, scale: Self, m: Self) -> Self;
    #[allow(clippy::too_many_arguments)]
    unsafe fn layer_norm_row_checked(
        x: *const Self,
        w: Option<*const Self>,
        b: Option<*const Self>,
        out: *mut Self,
        norm_out: Option<*mut Self>,
        n: usize,
        eps: Self,
        check_finite: bool,
    ) -> (Self, bool);
    /// 4-YMM sum reduction.
    fn simd_sum(x: &[Self]) -> Self;
    /// 4-YMM max reduction (NaN-propagating).
    fn simd_max(x: &[Self], init: Self) -> Self;
    /// 4-YMM min reduction (NaN-propagating).
    fn simd_min(x: &[Self], init: Self) -> Self;
    /// 4-YMM sum of squares.
    fn simd_sum_sq(x: &[Self]) -> Self;
    /// 4-YMM max(|x|).
    fn simd_abs_max(x: &[Self]) -> Self;
    /// Fast AVX2 non-finite check on a contiguous slice.
    fn simd_bad_slice(x: &[Self]) -> bool;
}

impl Float for f32 {
    #[inline(always)]
    fn exp(self) -> Self { f32::exp(self) }
    #[inline(always)]
    fn ln(self) -> Self { f32::ln(self) }
    #[inline(always)]
    fn tanh(self) -> Self { f32::tanh(self) }
    #[inline(always)]
    fn sqrt(self) -> Self { f32::sqrt(self) }
    #[inline(always)]
    fn is_nan(self) -> bool { f32::is_nan(self) }
    fn neg_infinity() -> Self { f32::NEG_INFINITY }
    fn from_usize(n: usize) -> Self { n as f32 }
    fn erf(self) -> Self { erf_f64(self as f64) as f32 }
    fn exp_slice(x: &[Self], out: &mut [Self]) { crate::simd::exp_f32(x, out) }
    fn exp_inplace(v: &mut [Self]) { crate::simd::exp_f32_inplace(v) }
    fn sigmoid_slice(x: &[Self], out: &mut [Self]) { crate::simd::sigmoid_f32(x, out) }
    fn log_slice(x: &[Self], out: &mut [Self]) { crate::simd::log_f32(x, out) }
    fn tanh_slice(x: &[Self], out: &mut [Self]) { crate::simd::tanh_f32(x, out) }
    fn gelu_slice(x: &[Self], out: &mut [Self]) { crate::simd::gelu_f32(x, out) }
    fn exp_sub_sum(x: &[Self], out: &mut [Self], m: Self) -> Self { crate::simd::exp_sub_sum_f32(x, out, m) }
    unsafe fn exp_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool {
        crate::simd::exp_f32_checked_ptr(x, out, n, check_finite)
    }
    unsafe fn sigmoid_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool {
        crate::simd::sigmoid_f32_checked_ptr(x, out, n, check_finite)
    }
    unsafe fn log_ptr(x: *const Self, out: *mut Self, n: usize) { crate::simd::log_f32_ptr(x, out, n) }
    unsafe fn tanh_ptr(x: *const Self, out: *mut Self, n: usize) { crate::simd::tanh_f32_ptr(x, out, n) }
    unsafe fn gelu_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool {
        crate::simd::gelu_f32_checked_ptr(x, out, n, check_finite)
    }
    unsafe fn softmax_rows_checked(x: *const Self, out: *mut Self, rows: usize, n: usize, log: bool, check_finite: bool) -> bool {
        crate::simd::softmax_rows_f32_checked(x, out, rows, n, log, check_finite)
    }
    unsafe fn exp_scale_sub_sum_ptr(x: *const Self, out: *mut Self, n: usize, scale: Self, m: Self) -> Self {
        crate::simd::exp_scale_sub_sum_f32_ptr(x, out, n, scale, m)
    }
    unsafe fn layer_norm_row_checked(
        x: *const Self,
        w: Option<*const Self>,
        b: Option<*const Self>,
        out: *mut Self,
        norm_out: Option<*mut Self>,
        n: usize,
        eps: Self,
        check_finite: bool,
    ) -> (Self, bool) {
        crate::simd::layer_norm_row_f32_checked(x, w, b, out, norm_out, n, eps, check_finite)
    }
    fn simd_sum(x: &[Self]) -> Self { crate::simd::sum_f32(x) }
    fn simd_max(x: &[Self], init: Self) -> Self { crate::simd::max_f32(x, init) }
    fn simd_min(x: &[Self], init: Self) -> Self { crate::simd::min_f32(x, init) }
    fn simd_sum_sq(x: &[Self]) -> Self { crate::simd::sum_sq_f32(x) }
    fn simd_abs_max(x: &[Self]) -> Self { crate::simd::abs_max_f32(x) }
    fn simd_bad_slice(x: &[Self]) -> bool { crate::numerics::bad_f32_slice(x) }
}

impl Float for f64 {
    #[inline(always)]
    fn exp(self) -> Self { f64::exp(self) }
    #[inline(always)]
    fn ln(self) -> Self { f64::ln(self) }
    #[inline(always)]
    fn tanh(self) -> Self { f64::tanh(self) }
    #[inline(always)]
    fn sqrt(self) -> Self { f64::sqrt(self) }
    #[inline(always)]
    fn is_nan(self) -> bool { f64::is_nan(self) }
    fn neg_infinity() -> Self { f64::NEG_INFINITY }
    fn from_usize(n: usize) -> Self { n as f64 }
    fn erf(self) -> Self { erf_f64(self) }
    fn exp_slice(x: &[Self], out: &mut [Self]) { crate::simd::exp_f64(x, out) }
    fn exp_inplace(v: &mut [Self]) { crate::simd::exp_f64_inplace(v) }
    fn sigmoid_slice(x: &[Self], out: &mut [Self]) { crate::simd::sigmoid_f64(x, out) }
    fn log_slice(x: &[Self], out: &mut [Self]) { crate::simd::log_f64(x, out) }
    fn tanh_slice(x: &[Self], out: &mut [Self]) { crate::simd::tanh_f64(x, out) }
    fn gelu_slice(x: &[Self], out: &mut [Self]) { crate::simd::gelu_f64(x, out) }
    fn exp_sub_sum(x: &[Self], out: &mut [Self], m: Self) -> Self { crate::simd::exp_sub_sum_f64(x, out, m) }
    unsafe fn exp_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool {
        crate::simd::exp_f64_checked_ptr(x, out, n, check_finite)
    }
    unsafe fn sigmoid_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool {
        crate::simd::sigmoid_f64_checked_ptr(x, out, n, check_finite)
    }
    unsafe fn log_ptr(x: *const Self, out: *mut Self, n: usize) { crate::simd::log_f64_ptr(x, out, n) }
    unsafe fn tanh_ptr(x: *const Self, out: *mut Self, n: usize) { crate::simd::tanh_f64_ptr(x, out, n) }
    unsafe fn gelu_checked_ptr(x: *const Self, out: *mut Self, n: usize, check_finite: bool) -> bool {
        crate::simd::gelu_f64_checked_ptr(x, out, n, check_finite)
    }
    unsafe fn softmax_rows_checked(x: *const Self, out: *mut Self, rows: usize, n: usize, log: bool, check_finite: bool) -> bool {
        crate::simd::softmax_rows_f64_checked(x, out, rows, n, log, check_finite)
    }
    unsafe fn exp_scale_sub_sum_ptr(x: *const Self, out: *mut Self, n: usize, scale: Self, m: Self) -> Self {
        crate::simd::exp_scale_sub_sum_f64_ptr(x, out, n, scale, m)
    }
    unsafe fn layer_norm_row_checked(
        x: *const Self,
        w: Option<*const Self>,
        b: Option<*const Self>,
        out: *mut Self,
        norm_out: Option<*mut Self>,
        n: usize,
        eps: Self,
        check_finite: bool,
    ) -> (Self, bool) {
        crate::simd::layer_norm_row_f64_checked(x, w, b, out, norm_out, n, eps, check_finite)
    }
    fn simd_sum(x: &[Self]) -> Self { crate::simd::sum_f64(x) }
    fn simd_max(x: &[Self], init: Self) -> Self { crate::simd::max_f64(x, init) }
    fn simd_min(x: &[Self], init: Self) -> Self { crate::simd::min_f64(x, init) }
    fn simd_sum_sq(x: &[Self]) -> Self { crate::simd::sum_sq_f64(x) }
    fn simd_abs_max(x: &[Self]) -> Self { crate::simd::abs_max_f64(x) }
    fn simd_bad_slice(x: &[Self]) -> bool { crate::numerics::bad_f64_slice(x) }
}

/// Plain-old-data element: every bit pattern is a valid value, so a reused
/// buffer may hold stale values of the same width until it is overwritten.
///
/// # Safety
/// Implement only for types with no invalid bit patterns.
#[doc(hidden)]
pub unsafe trait Pod: Copy {}
unsafe impl Pod for f32 {}
unsafe impl Pod for f64 {}
unsafe impl Pod for i32 {}
unsafe impl Pod for i64 {}
unsafe impl Pod for u8 {}

#[allow(clippy::excessive_precision)]
/// `erf(x)`, a port of fdlibm `s_erf.c` (error < 1 ulp).
pub fn erf_f64(x: f64) -> f64 {
    // Coefficients from fdlibm s_erf.c (via the `libm` crate).
    const ERX: f64 = 8.45062911510467529297e-01;
    const EFX8: f64 = 1.02703333676410069053e+00;
    const PP: [f64; 5] = [1.28379167095512558561e-01, -3.25042107247001499370e-01, -2.84817495755985104766e-02, -5.77027029648944159157e-03, -2.37630166566501626084e-05];
    const QQ: [f64; 5] = [3.97917223959155352819e-01, 6.50222499887672944485e-02, 5.08130628187576562776e-03, 1.32494738004321644526e-04, -3.96022827877536812320e-06];
    const PA: [f64; 7] = [-2.36211856075265944077e-03, 4.14856118683748331666e-01, -3.72207876035701323847e-01, 3.18346619901161753674e-01, -1.10894694282396677476e-01, 3.54783043256182359371e-02, -2.16637559486879084300e-03];
    const QA: [f64; 6] = [1.06420880400844228286e-01, 5.40397917702171048937e-01, 7.18286544141962662868e-02, 1.26171219808761642112e-01, 1.36370839120290507362e-02, 1.19844998467991074170e-02];
    const RA: [f64; 8] = [-9.86494403484714822705e-03, -6.93858572707181764372e-01, -1.05586262253232909814e+01, -6.23753324503260060396e+01, -1.62396669462573470355e+02, -1.84605092906711035994e+02, -8.12874355063065934246e+01, -9.81432934416914548592e+00];
    const SA: [f64; 8] = [1.96512716674392571292e+01, 1.37657754143519042600e+02, 4.34565877475229228821e+02, 6.45387271733267880336e+02, 4.29008140027567833386e+02, 1.08635005541779435134e+02, 6.57024977031928170135e+00, -6.04244152148580987438e-02];
    const RB: [f64; 7] = [-9.86494292470009928597e-03, -7.99283237680523006574e-01, -1.77579549177547519889e+01, -1.60636384855821916062e+02, -6.37566443368389627722e+02, -1.02509513161107724954e+03, -4.83519191608651397019e+02];
    const SB: [f64; 7] = [3.03380607434824582924e+01, 3.25792512996573918826e+02, 1.53672958608443695994e+03, 3.19985821950859553908e+03, 2.55305040643316442583e+03, 4.74528541206955367215e+02, -2.24409524465858183362e+01];
    if x.is_nan() {
        return x;
    }
    if x.is_infinite() {
        return x.signum();
    }
    let ax = x.abs();
    if ax < 0.84375 {
        if ax < 3.725_290_298_461_914e-9 {
            return 0.125 * (8.0 * x + EFX8 * x);
        }
        let z = x * x;
        let r = PP[0] + z * (PP[1] + z * (PP[2] + z * (PP[3] + z * PP[4])));
        let s = 1.0 + z * (QQ[0] + z * (QQ[1] + z * (QQ[2] + z * (QQ[3] + z * QQ[4]))));
        return x + x * (r / s);
    }
    if ax < 1.25 {
        let s = ax - 1.0;
        let p = PA[0] + s * (PA[1] + s * (PA[2] + s * (PA[3] + s * (PA[4] + s * (PA[5] + s * PA[6])))));
        let q = 1.0 + s * (QA[0] + s * (QA[1] + s * (QA[2] + s * (QA[3] + s * (QA[4] + s * QA[5])))));
        return if x >= 0.0 { ERX + p / q } else { -ERX - p / q };
    }
    if ax >= 6.0 {
        return if x >= 0.0 { 1.0 } else { -1.0 };
    }
    let s = 1.0 / (ax * ax);
    let (r, ss) = if ax < 1.0 / 0.35 {
        (
            RA[0] + s * (RA[1] + s * (RA[2] + s * (RA[3] + s * (RA[4] + s * (RA[5] + s * (RA[6] + s * RA[7])))))),
            1.0 + s * (SA[0] + s * (SA[1] + s * (SA[2] + s * (SA[3] + s * (SA[4] + s * (SA[5] + s * (SA[6] + s * SA[7]))))))),
        )
    } else {
        (
            RB[0] + s * (RB[1] + s * (RB[2] + s * (RB[3] + s * (RB[4] + s * (RB[5] + s * RB[6]))))),
            1.0 + s * (SB[0] + s * (SB[1] + s * (SB[2] + s * (SB[3] + s * (SB[4] + s * (SB[5] + s * SB[6])))))),
        )
    };
    let z = f64::from_bits(ax.to_bits() & 0xffff_ffff_0000_0000);
    let r = (-z * z - 0.5625).exp() * ((z - ax) * (z + ax) + r / ss).exp();
    let v = 1.0 - r / ax;
    if x >= 0.0 { v } else { -v }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn erf_values() {
        // Reference values from Python's math.erf.
        for (x, want) in [
            (0.0, 0.0),
            (0.1, 0.1124629160182849),
            (0.5, 0.5204998778130465),
            (1.0, 0.8427007929497149),
            (1.5, 0.9661051464753108),
            (2.5, 0.999593047982555),
            (4.0, 0.9999999845827421),
            (-0.7, -0.6778011938374184),
            (7.0, 1.0),
        ] {
            assert!((erf_f64(x) - want).abs() <= 2e-16, "erf({x}) = {} want {want}", erf_f64(x));
        }
    }

    #[test]
    fn python_floor_div_mod() {
        assert_eq!((-7i64).floor_div(2), -4);
        assert_eq!((-7i64).floor_mod(3), 2);
        assert_eq!(7i32.floor_mod(-3), -2);
        assert_eq!(7i32.floor_div(-2), -4);
        assert_eq!((-7.0f64).floor_mod(3.0), 2.0);
        assert_eq!(1.0f64.floor_div(0.1), 9.0); // Python: 1 // 0.1 == 9.0
        assert_eq!(1.0f64.floor_mod(0.1), 0.09999999999999995);
        assert_eq!((-0.0f64).floor_mod(5.0).to_bits(), 0f64.to_bits());
    }
}
