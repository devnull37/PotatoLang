//! Tensor entry point for GEMM column-bias/activation epilogues (M2).

use crate::dtype::Num;
use crate::error::{bail, bail_shapes, Result};
use crate::gemm::{gemm_epilogue_checked, GemmActivation, GemmElem, GemmEpilogue, MatRef};
use crate::shape::{at, broadcast_shapes, broadcast_yukon, numel, walk};
use crate::{DType, Tensor};

impl Tensor {
    /// Matrix product followed by optional scalar/column bias and activation.
    /// Float/integer matrix products use register/tile GEMM epilogues; vector
    /// RHS products and tracked inputs retain the frozen ops as a fallback.
    /// Inputs are never mutated. Optional BLAS is bypassed by the fused kernel.
    pub fn matmul_epilogue(
        &self,
        other: &Tensor,
        bias: Option<&Tensor>,
        activation: GemmActivation,
    ) -> Result<Tensor> {
        if self.dtype() != other.dtype() {
            bail_shapes!(
                DType,
                self.shape(),
                other.shape(),
                "matmul epilogue: dtype mismatch"
            )
        }
        if let Some(bias) = bias {
            if bias.dtype() != self.dtype() {
                bail!(DType, "matmul epilogue bias dtype mismatch; use astype")
            }
        }
        let inputs = [Some(self), Some(other), bias]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        if self.ndim() == 0 || other.ndim() < 2 || crate::autograd::needs_record(&inputs) {
            let out = self.matmul(other)?;
            let out = if let Some(bias) = bias {
                out.add(bias)?
            } else {
                out
            };
            return match activation {
                GemmActivation::None => Ok(out),
                GemmActivation::Relu => out.relu(),
            };
        }
        // Check the pre-activation value so ReLU cannot hide negative overflow.
        let checked_relu = !crate::nonfinite_allowed() && activation == GemmActivation::Relu;
        let activation = if !crate::nonfinite_allowed() && activation == GemmActivation::Relu {
            GemmActivation::None
        } else {
            activation
        };
        let vector = self.ndim() == 1;
        let a = if vector {
            self.unsqueeze(0)?
        } else {
            self.clone()
        };
        let (na, nb) = (a.ndim(), other.ndim());
        let (m, k, n) = (a.shape()[na - 2], a.shape()[na - 1], other.shape()[nb - 1]);
        if k != other.shape()[nb - 2] {
            bail_shapes!(
                Matmul,
                self.shape(),
                other.shape(),
                "matmul epilogue: inner dimensions differ"
            )
        }
        let batch = broadcast_shapes(&a.shape()[..na - 2], &other.shape()[..nb - 2])?;
        let mut shape = batch.clone();
        if !vector {
            shape.push(m);
        }
        shape.push(n);
        if let Some(bias) = bias {
            // A general matrix bias remains valid but is a fusion boundary.
            if broadcast_yukon(&shape, bias.shape())? != shape || bias.ndim() > 1 {
                let out = self.matmul(other)?.add(bias)?;
                return match if checked_relu {
                    GemmActivation::Relu
                } else {
                    activation
                } {
                    GemmActivation::None => Ok(out),
                    GemmActivation::Relu => out.relu(),
                };
            }
        }
        let mut ashape = batch.clone();
        ashape.extend([m, k]);
        let mut bshape = batch.clone();
        bshape.extend([k, n]);
        let a = a.broadcast_raw(&ashape)?;
        let b = other.broadcast_raw(&bshape)?;
        let check_finite = !crate::nonfinite_allowed();
        let (out, any_bad) = match self.dtype() {
            DType::F32 => execute::<f32>(&a, &b, bias, &batch, m, n, k, activation, check_finite),
            DType::F64 => execute::<f64>(&a, &b, bias, &batch, m, n, k, activation, check_finite),
            DType::I32 => execute::<i32>(&a, &b, bias, &batch, m, n, k, activation, false),
            DType::I64 => execute::<i64>(&a, &b, bias, &batch, m, n, k, activation, false),
            DType::Bool => bail!(DType, "matmul on bool tensors; use astype first"),
        };
        let out = crate::numerics::checked_if(
            out.view_raw(shape.clone(), crate::shape::contiguous_strides(&shape), 0),
            any_bad,
            &inputs,
            "matmul epilogue",
            false,
        )?;
        if checked_relu {
            out.relu()
        } else {
            Ok(out)
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn execute<T: GemmElem + Num>(
    a: &Tensor,
    b: &Tensor,
    bias: Option<&Tensor>,
    batch: &[usize],
    m: usize,
    n: usize,
    k: usize,
    activation: GemmActivation,
    check_finite: bool,
) -> (Tensor, bool) {
    let nb = batch.len();
    let total = numel(batch) * m * n;
    // Bias is only O(n). Packing absorbs stepped and negative bias strides.
    let bias = bias.map(|bias| {
        if bias.ndim() == 0 {
            vec![bias.data::<T>()[bias.offset()]; n]
        } else {
            bias.to_vec::<T>().expect("validated bias dtype")
        }
    });
    let ep = GemmEpilogue {
        bias: bias.as_deref(),
        activation,
    };
    let (ad, bd) = (a.data::<T>(), b.data::<T>());
    let mut any_bad = false;
    let out = unsafe {
        crate::storage::ABuf::<T>::from_uninit_fn(total, |optr| {
            let mut bi = 0;
            walk(
                batch,
                [&a.strides()[..nb], &b.strides()[..nb]],
                [a.offset(), b.offset()],
                |off, len, st| {
                    for i in 0..len {
                        let bad = gemm_epilogue_checked(
                            m,
                            n,
                            k,
                            MatRef {
                                ptr: ad.as_ptr().wrapping_add(at(off[0], i, st[0])),
                                rs: a.strides()[nb],
                                cs: a.strides()[nb + 1],
                            },
                            MatRef {
                                ptr: bd.as_ptr().wrapping_add(at(off[1], i, st[1])),
                                rs: b.strides()[nb],
                                cs: b.strides()[nb + 1],
                            },
                            optr.wrapping_add(bi * m * n),
                            n,
                            ep,
                            check_finite,
                        );
                        any_bad |= bad;
                        bi += 1;
                    }
                },
            );
        })
    };
    let mut shape = crate::shape::SmallDims::from_slice(batch);
    shape.extend_from_slice(&[m, n]);
    (Tensor::from_buf(out, shape), any_bad)
}
