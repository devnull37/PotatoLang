//! # ptl_tensor
//!
//! Tensors, fast CPU kernels and reverse-mode autodiff for PotatoLang 2.0
//! ("Yukon"). Standard library only. The public surface is frozen for the
//! Yukon runtime; see `API.md` ([`API_VERSION`]).
//!
//! * [`Tensor`]: dtypes `f32` (default), `f64`, `i32`, `i64`, `bool`;
//!   descriptor `{storage, dtype, shape, strides (signed), offset}`; 64-byte
//!   aligned, reference-counted buffers with copy-on-write writes; views for
//!   slices (any step), transposes, broadcasts and contiguous reshapes.
//! * Elementwise ops use the Yukon broadcast rule ([`broadcast_yukon`]).
//! * Ops return [`Result`]; [`TensorError::diag_code`] gives the Yukon code
//!   (`X400`..`X409`, `R201`, ...). The `+ - * /` operators on `&Tensor`
//!   panic on error (for Rust callers).
//! * Kernels: runtime dispatch between the baseline set (SSE2) and AVX2+FMA
//!   ([`KernelSet`]); packed GEMM with 6x16 f32 / 6x8 f64 microkernels;
//!   persistent thread pool with a measured threshold; deterministic tree
//!   reductions; optional system BLAS (feature `blas`).
//! * Autodiff: [`grad`] / [`GradTape`] record a Wengert list; [`no_grad`].
//!
//! ```
//! use ptl_tensor::{grad, Tensor, manual_seed};
//! manual_seed(0);
//! let x = Tensor::randn(&[64, 784]);
//! let labels = Tensor::from_vec((0..64).map(|i| i % 10).collect::<Vec<i32>>(), &[64]).unwrap();
//! let mut w = Tensor::randn(&[784, 10]).mul_scalar(0.01).unwrap();
//! for _ in 0..3 {
//!     let (loss, g) = grad(|p| x.matmul(&p[0])?.cross_entropy(&labels), &[&w]).unwrap();
//!     w = w.sub(&g[0].mul_scalar(0.1).unwrap()).unwrap();
//!     assert!(loss.item().unwrap().is_finite());
//! }
//! ```

mod error;
mod epilogue;

pub mod autograd;
#[cfg(feature = "blas")]
pub mod blas;
pub mod cpu;
pub mod dtype;
pub mod fused;
pub mod gemm;
pub mod io;
mod kernels;
mod ops;
pub mod model;
pub mod numerics;
pub mod numpy;
pub mod training;
pub mod pool;
pub mod rearrange;
pub mod rng;
pub mod shape;
pub mod simd;
pub mod storage;
/// Per-thread live-heap meter behind sandbox memory budgets.
pub mod budget;
mod tensor;
pub mod copies;
mod reuse;

pub use autograd::{assert_grad_close, grad, value_and_grad, is_grad_enabled, no_grad, GradCheckOptions, GradCheckReport, GradTape, NoGradGuard};
pub use cpu::{cpu_features, has_avx2_fma, kernel_name, kernel_set, set_kernel_set, CpuFeatures, KernelSet};
pub use model::{attention, conv2d, dropout, dropout_with, embedding, layer_norm, max_pool2d};
pub use numerics::{allow_nonfinite, nonfinite_allowed, NonfiniteGuard};
pub use training::{sgd, adam, adam_state, clip_grad_norm, batches, AdamState, AdamOptions};
pub use dtype::{DType, Elem, ALL_DTYPES};
pub use error::{ErrorKind, Result, TensorError};
pub use io::{load_csv, load_csv_with, load_npy, parse_csv, read_npy, save_npy, write_npy, CsvOptions};
pub use kernels::CmpOp;
pub use ops::{concat, concatenate, cross_entropy, maximum, minimum, mse, onehot, stack, sum_to_shape, where_, ScalarValue};
pub use numpy::{hstack, vstack};
pub use pool::{num_threads, par_min_elems, set_num_threads, set_par_min_elems};
pub use rng::{manual_seed, Rng};
pub use shape::{broadcast_shapes, broadcast_yukon};
pub use storage::{buffer_cache_bytes, set_buffer_cache_limit};
pub use tensor::{py_float_repr, Desc, Idx, Tensor};

/// API version of this crate's frozen surface (see `API.md`).
pub const API_VERSION: &str = "yukon-m1";

// ------------------------------------------------------------ operators

macro_rules! impl_binop {
    ($tr:ident, $f:ident, $m:ident) => {
        impl std::ops::$tr<&Tensor> for &Tensor {
            type Output = Tensor;
            fn $f(self, rhs: &Tensor) -> Tensor {
                Tensor::$m(self, rhs).unwrap_or_else(|e| panic!("{e}"))
            }
        }
        impl std::ops::$tr<Tensor> for Tensor {
            type Output = Tensor;
            fn $f(self, rhs: Tensor) -> Tensor {
                Tensor::$m(&self, &rhs).unwrap_or_else(|e| panic!("{e}"))
            }
        }
        impl std::ops::$tr<&Tensor> for Tensor {
            type Output = Tensor;
            fn $f(self, rhs: &Tensor) -> Tensor {
                Tensor::$m(&self, rhs).unwrap_or_else(|e| panic!("{e}"))
            }
        }
        impl std::ops::$tr<Tensor> for &Tensor {
            type Output = Tensor;
            fn $f(self, rhs: Tensor) -> Tensor {
                Tensor::$m(self, &rhs).unwrap_or_else(|e| panic!("{e}"))
            }
        }
        impl std::ops::$tr<f64> for &Tensor {
            type Output = Tensor;
            fn $f(self, rhs: f64) -> Tensor {
                Tensor::$m(self, &Tensor::scalar_dtype(rhs, self.dtype())).unwrap_or_else(|e| panic!("{e}"))
            }
        }
        impl std::ops::$tr<f64> for Tensor {
            type Output = Tensor;
            fn $f(self, rhs: f64) -> Tensor {
                Tensor::$m(&self, &Tensor::scalar_dtype(rhs, self.dtype())).unwrap_or_else(|e| panic!("{e}"))
            }
        }
        impl std::ops::$tr<&Tensor> for f64 {
            type Output = Tensor;
            fn $f(self, rhs: &Tensor) -> Tensor {
                Tensor::$m(&Tensor::scalar_dtype(self, rhs.dtype()), rhs).unwrap_or_else(|e| panic!("{e}"))
            }
        }
        impl std::ops::$tr<Tensor> for f64 {
            type Output = Tensor;
            fn $f(self, rhs: Tensor) -> Tensor {
                Tensor::$m(&Tensor::scalar_dtype(self, rhs.dtype()), &rhs).unwrap_or_else(|e| panic!("{e}"))
            }
        }
    };
}
impl_binop!(Add, add, add);
impl_binop!(Sub, sub, sub);
impl_binop!(Mul, mul, mul);
impl_binop!(Div, div, div);

impl std::ops::Neg for &Tensor {
    type Output = Tensor;
    fn neg(self) -> Tensor {
        Tensor::neg(self).unwrap_or_else(|e| panic!("{e}"))
    }
}
impl std::ops::Neg for Tensor {
    type Output = Tensor;
    fn neg(self) -> Tensor {
        Tensor::neg(&self).unwrap_or_else(|e| panic!("{e}"))
    }
}

/// P10 opt-in profiler shared by runtime and execution tiers.
pub mod profile;
