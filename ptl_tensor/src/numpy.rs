//! High-value NumPy & linear-algebra operations on `Tensor` (std only, AVX2-accelerated).

use crate::dtype::DType;
use crate::error::{bail, Result};
use crate::ops::concat;
use crate::shape::{norm_axis, numel};
use crate::simd;
use crate::storage::ABuf;
use crate::tensor::{with_dtype, Tensor};

impl Tensor {
    /// Vector or Frobenius matrix norm (`ord = None` -> L2 / Frobenius, `Some(1.0)` -> L1,
    /// `Some(2.0)` -> L2, `Some(f64::INFINITY)` -> max abs). Uses 4-YMM AVX2 kernels.
    pub fn norm(&self, ord: Option<f64>) -> Result<Tensor> {
        if !self.dtype().is_float() {
            bail!(DType, "norm needs a float tensor, got {}", self.dtype())
        }
        let p = ord.unwrap_or(2.0);
        let xc = self.contiguous();
        let val = match self.dtype() {
            DType::F32 => {
                let s = xc.contig_slice::<f32>();
                if p == 2.0 {
                    let am = simd::abs_max_f32(s) as f64;
                    if am == 0.0 || !am.is_finite() {
                        am
                    } else if am > 1e-15 && am < 1e15 {
                        (simd::sum_sq_f32(s) as f64).sqrt()
                    } else {
                        let inv = 1.0 / am;
                        am * s.iter().map(|&v| ((v as f64) * inv).powi(2)).sum::<f64>().sqrt()
                    }
                } else if p == 1.0 {
                    s.iter().map(|&v| (v as f64).abs()).sum::<f64>()
                } else if p == f64::INFINITY {
                    simd::abs_max_f32(s) as f64
                } else if p > 0.0 && p.is_finite() {
                    s.iter().map(|&v| (v as f64).abs().powf(p)).sum::<f64>().powf(1.0 / p)
                } else {
                    bail!(Value, "norm: unsupported ord {p}")
                }
            }
            DType::F64 => {
                let s = xc.contig_slice::<f64>();
                if p == 2.0 {
                    let am = simd::abs_max_f64(s);
                    if am == 0.0 || !am.is_finite() {
                        am
                    } else if am > 1e-100 && am < 1e100 {
                        simd::sum_sq_f64(s).sqrt()
                    } else {
                        let inv = 1.0 / am;
                        am * s.iter().map(|&v| (v * inv).powi(2)).sum::<f64>().sqrt()
                    }
                } else if p == 1.0 {
                    s.iter().map(|&v| v.abs()).sum::<f64>()
                } else if p == f64::INFINITY {
                    simd::abs_max_f64(s)
                } else if p > 0.0 && p.is_finite() {
                    s.iter().map(|&v| v.abs().powf(p)).sum::<f64>().powf(1.0 / p)
                } else {
                    bail!(Value, "norm: unsupported ord {p}")
                }
            }
            _ => unreachable!(),
        };
        Ok(Tensor::scalar_dtype(val, self.dtype()))
    }

    /// Sum of diagonal elements of a 2-D matrix (`np.trace`).
    pub fn trace(&self) -> Result<Tensor> {
        if self.ndim() != 2 {
            bail!(Shape, "trace expects a 2-D tensor, got {:?}", self.shape())
        }
        if !self.dtype().is_numeric() {
            bail!(DType, "trace needs a numeric tensor, got {}", self.dtype())
        }
        let n = self.shape()[0].min(self.shape()[1]);
        let (r0, c0) = (self.strides()[0], self.strides()[1]);
        let step = r0 + c0;
        let off = self.offset();
        Ok(match self.dtype() {
            DType::F32 => {
                let d = self.data::<f32>();
                let mut s = 0.0f32;
                for i in 0..n {
                    s += d[off.wrapping_add_signed(i as isize * step)];
                }
                Tensor::from_buf(ABuf::from_slice(&[s]), &[][..])
            }
            DType::F64 => {
                let d = self.data::<f64>();
                let mut s = 0.0f64;
                for i in 0..n {
                    s += d[off.wrapping_add_signed(i as isize * step)];
                }
                Tensor::from_buf(ABuf::from_slice(&[s]), &[][..])
            }
            DType::I32 => {
                let d = self.data::<i32>();
                let mut s = 0i32;
                for i in 0..n {
                    s = s.wrapping_add(d[off.wrapping_add_signed(i as isize * step)]);
                }
                Tensor::from_buf(ABuf::from_slice(&[s]), &[][..])
            }
            DType::I64 => {
                let d = self.data::<i64>();
                let mut s = 0i64;
                for i in 0..n {
                    s = s.wrapping_add(d[off.wrapping_add_signed(i as isize * step)]);
                }
                Tensor::from_buf(ABuf::from_slice(&[s]), &[][..])
            }
            DType::Bool => unreachable!(),
        })
    }

    /// Extract a diagonal (for 2-D input) or construct a diagonal 2-D matrix (for 1-D input).
    pub fn diag(&self, k: isize) -> Result<Tensor> {
        match self.ndim() {
            1 => {
                let n = self.shape()[0];
                let abs_k = k.unsigned_abs();
                let side = n + abs_k;
                let xc = self.contiguous();
                Ok(with_dtype!(self.dtype(), T => {
                    let src = xc.contig_slice::<T>();
                    let mut out = ABuf::<T>::zeroed(side * side);
                    let (r0, c0) = if k >= 0 { (0, abs_k) } else { (abs_k, 0) };
                    for i in 0..n {
                        out[(r0 + i) * side + (c0 + i)] = src[i];
                    }
                    Tensor::from_buf(out, [side, side])
                }))
            }
            2 => {
                let (rows, cols) = (self.shape()[0], self.shape()[1]);
                let (r0, c0) = if k >= 0 {
                    (0usize, k as usize)
                } else {
                    ((-k) as usize, 0usize)
                };
                let len = if r0 >= rows || c0 >= cols {
                    0
                } else {
                    (rows - r0).min(cols - c0)
                };
                let (rs, cs) = (self.strides()[0], self.strides()[1]);
                let base = self.offset();
                Ok(with_dtype!(self.dtype(), T => {
                    let src = self.data::<T>();
                    let mut out = ABuf::<T>::zeroed(len);
                    for i in 0..len {
                        let idx = base
                            .wrapping_add_signed((r0 + i) as isize * rs)
                            .wrapping_add_signed((c0 + i) as isize * cs);
                        out[i] = src[idx];
                    }
                    Tensor::from_buf(out, [len])
                }))
            }
            _ => bail!(Shape, "diag expects a 1-D or 2-D tensor, got {:?}", self.shape()),
        }
    }

    /// Lower triangle of a >= 2-D tensor (elements above the `k`-th diagonal zeroed).
    pub fn tril(&self, k: isize) -> Result<Tensor> {
        tri_mask(self, k, true)
    }

    /// Upper triangle of a >= 2-D tensor (elements below the `k`-th diagonal zeroed).
    pub fn triu(&self, k: isize) -> Result<Tensor> {
        tri_mask(self, k, false)
    }

    /// Cumulative sum along `axis` (None = flattened 1-D result).
    pub fn cumsum(&self, axis: Option<isize>) -> Result<Tensor> {
        if !self.dtype().is_numeric() {
            bail!(DType, "cumsum needs a numeric tensor, got {}", self.dtype())
        }
        let xc = self.contiguous();
        let (outer, n, inner, out_shape) = match axis {
            None => (1, xc.numel(), 1, vec![xc.numel()]),
            Some(ax) => {
                let ax = norm_axis(ax, xc.ndim())?;
                let outer = numel(&xc.shape()[..ax]);
                let inner = numel(&xc.shape()[ax + 1..]);
                (outer, xc.shape()[ax], inner, xc.shape().to_vec())
            }
        };
        macro_rules! go {
            ($t:ty, $zero:expr, $add:expr) => {{
                let src = xc.contig_slice::<$t>();
                let mut out = ABuf::<$t>::zeroed(src.len());
                if inner == 1 {
                    for o in 0..outer {
                        let mut acc: $t = $zero;
                        let base = o * n;
                        for j in 0..n {
                            acc = $add(acc, src[base + j]);
                            out[base + j] = acc;
                        }
                    }
                } else {
                    for o in 0..outer {
                        let base = o * n * inner;
                        if n > 0 {
                            out[base..base + inner].copy_from_slice(&src[base..base + inner]);
                            for j in 1..n {
                                let prev = base + (j - 1) * inner;
                                let cur = base + j * inner;
                                for i in 0..inner {
                                    out[cur + i] = $add(out[prev + i], src[cur + i]);
                                }
                            }
                        }
                    }
                }
                Tensor::from_buf(out, out_shape)
            }};
        }
        Ok(match self.dtype() {
            DType::F32 => go!(f32, 0.0, |a: f32, b: f32| a + b),
            DType::F64 => go!(f64, 0.0, |a: f64, b: f64| a + b),
            DType::I32 => go!(i32, 0, |a: i32, b: i32| a.wrapping_add(b)),
            DType::I64 => go!(i64, 0, |a: i64, b: i64| a.wrapping_add(b)),
            DType::Bool => unreachable!(),
        })
    }

    /// Indices that would sort `self` along `axis` (default `-1`), returning `i64` tensor.
    pub fn argsort(&self, axis: isize) -> Result<Tensor> {
        if self.ndim() == 0 {
            bail!(Shape, "argsort requires at least 1 dimension")
        }
        let ax = norm_axis(axis, self.ndim())?;
        let xc = self.contiguous();
        let outer = numel(&xc.shape()[..ax]);
        let n = xc.shape()[ax];
        let inner = numel(&xc.shape()[ax + 1..]);
        let mut out = ABuf::<i64>::zeroed(xc.numel());
        macro_rules! go {
            ($t:ty, $cmp:expr) => {{
                let src = xc.contig_slice::<$t>();
                let mut idx: Vec<usize> = (0..n).collect();
                for o in 0..outer {
                    for i in 0..inner {
                        for k in 0..n {
                            idx[k] = k;
                        }
                        let base = o * n * inner + i;
                        idx.sort_by(|&a, &b| $cmp(src[base + a * inner], src[base + b * inner]));
                        for (k, &pos) in idx.iter().enumerate() {
                            out[base + k * inner] = pos as i64;
                        }
                    }
                }
            }};
        }
        match self.dtype() {
            DType::F32 => go!(f32, |a: f32, b: f32| a.total_cmp(&b)),
            DType::F64 => go!(f64, |a: f64, b: f64| a.total_cmp(&b)),
            DType::I32 => go!(i32, |a: i32, b: i32| a.cmp(&b)),
            DType::I64 => go!(i64, |a: i64, b: i64| a.cmp(&b)),
            DType::Bool => go!(bool, |a: bool, b: bool| a.cmp(&b)),
        }
        Ok(Tensor::from_buf(out, xc.shape()))
    }

    /// Sort elements along `axis` (default `-1`), ascending (NaNs last).
    pub fn sort(&self, axis: isize) -> Result<Tensor> {
        if self.ndim() == 0 {
            bail!(Shape, "sort requires at least 1 dimension")
        }
        let ax = norm_axis(axis, self.ndim())?;
        let xc = self.contiguous();
        let outer = numel(&xc.shape()[..ax]);
        let n = xc.shape()[ax];
        let inner = numel(&xc.shape()[ax + 1..]);
        macro_rules! go {
            ($t:ty, $cmp:expr) => {{
                let src = xc.contig_slice::<$t>();
                let mut out = ABuf::<$t>::from_slice(src);
                if inner == 1 {
                    for o in 0..outer {
                        out[o * n..(o + 1) * n].sort_by(|a, b| $cmp(*a, *b));
                    }
                } else {
                    let mut tmp = vec![<$t>::default(); n];
                    for o in 0..outer {
                        for i in 0..inner {
                            let base = o * n * inner + i;
                            for k in 0..n {
                                tmp[k] = src[base + k * inner];
                            }
                            tmp.sort_by(|a, b| $cmp(*a, *b));
                            for k in 0..n {
                                out[base + k * inner] = tmp[k];
                            }
                        }
                    }
                }
                Tensor::from_buf(out, xc.shape())
            }};
        }
        Ok(match self.dtype() {
            DType::F32 => go!(f32, |a: f32, b: f32| a.total_cmp(&b)),
            DType::F64 => go!(f64, |a: f64, b: f64| a.total_cmp(&b)),
            DType::I32 => go!(i32, |a: i32, b: i32| a.cmp(&b)),
            DType::I64 => go!(i64, |a: i64, b: i64| a.cmp(&b)),
            DType::Bool => go!(bool, |a: bool, b: bool| a.cmp(&b)),
        })
    }

    /// True if all elements are non-zero / true.
    pub fn all(&self) -> bool {
        let xc = self.contiguous();
        match self.dtype() {
            DType::Bool => xc.contig_slice::<bool>().iter().all(|&v| v),
            DType::I32 => xc.contig_slice::<i32>().iter().all(|&v| v != 0),
            DType::I64 => xc.contig_slice::<i64>().iter().all(|&v| v != 0),
            DType::F32 => xc.contig_slice::<f32>().iter().all(|&v| v != 0.0),
            DType::F64 => xc.contig_slice::<f64>().iter().all(|&v| v != 0.0),
        }
    }

    /// True if any element is non-zero / true.
    pub fn any(&self) -> bool {
        let xc = self.contiguous();
        match self.dtype() {
            DType::Bool => xc.contig_slice::<bool>().iter().any(|&v| v),
            DType::I32 => xc.contig_slice::<i32>().iter().any(|&v| v != 0),
            DType::I64 => xc.contig_slice::<i64>().iter().any(|&v| v != 0),
            DType::F32 => xc.contig_slice::<f32>().iter().any(|&v| v != 0.0),
            DType::F64 => xc.contig_slice::<f64>().iter().any(|&v| v != 0.0),
        }
    }

    /// Outer product of two 1-D (or flattened) tensors: `out[i, j] = a[i] * b[j]`.
    pub fn outer(&self, other: &Tensor) -> Result<Tensor> {
        let a = self.flatten()?.unsqueeze(1)?;
        let b = other.flatten()?.unsqueeze(0)?;
        a.mul(&b)
    }

    /// Elementwise `sin(x)` (float tensors, AVX2 Cody-Waite + parallel).
    pub fn sin(&self) -> Result<Tensor> {
        float_map_ptr(self, simd::sin_f32_ptr, simd::sin_f64_ptr)
    }
    /// Elementwise `cos(x)` (float tensors, AVX2 Cody-Waite + parallel).
    pub fn cos(&self) -> Result<Tensor> {
        float_map_ptr(self, simd::cos_f32_ptr, simd::cos_f64_ptr)
    }
    /// Elementwise `floor(x)` (float tensors, AVX2 + parallel).
    pub fn floor(&self) -> Result<Tensor> {
        float_map_ptr(self, simd::floor_f32_ptr, simd::floor_f64_ptr)
    }
    /// Elementwise `ceil(x)` (float tensors, AVX2 + parallel).
    pub fn ceil(&self) -> Result<Tensor> {
        float_map_ptr(self, simd::ceil_f32_ptr, simd::ceil_f64_ptr)
    }
    /// Elementwise `round(x)` (float tensors, AVX2 + parallel).
    pub fn round(&self) -> Result<Tensor> {
        float_map_ptr(self, simd::round_f32_ptr, simd::round_f64_ptr)
    }
    /// Elementwise sign (`-1`, `0`, `+1`, preserving NaN).
    pub fn sign(&self) -> Result<Tensor> {
        let xc = self.contiguous();
        Ok(match self.dtype() {
            DType::F32 => {
                let s = xc.contig_slice::<f32>();
                let out = unsafe {
                    ABuf::<f32>::from_uninit_fn(s.len(), |optr| {
                        simd::map1_ptr(optr, s.as_ptr(), s.len(), |v: f32| {
                            if v.is_nan() { v } else if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 }
                        });
                    })
                };
                Tensor::from_buf(out, xc.shape())
            }
            DType::F64 => {
                let s = xc.contig_slice::<f64>();
                let out = unsafe {
                    ABuf::<f64>::from_uninit_fn(s.len(), |optr| {
                        simd::map1_ptr(optr, s.as_ptr(), s.len(), |v: f64| {
                            if v.is_nan() { v } else if v > 0.0 { 1.0 } else if v < 0.0 { -1.0 } else { 0.0 }
                        });
                    })
                };
                Tensor::from_buf(out, xc.shape())
            }
            DType::I32 => {
                let s = xc.contig_slice::<i32>();
                let out = unsafe {
                    ABuf::<i32>::from_uninit_fn(s.len(), |optr| {
                        simd::map1_ptr(optr, s.as_ptr(), s.len(), |v: i32| v.signum());
                    })
                };
                Tensor::from_buf(out, xc.shape())
            }
            DType::I64 => {
                let s = xc.contig_slice::<i64>();
                let out = unsafe {
                    ABuf::<i64>::from_uninit_fn(s.len(), |optr| {
                        simd::map1_ptr(optr, s.as_ptr(), s.len(), |v: i64| v.signum());
                    })
                };
                Tensor::from_buf(out, xc.shape())
            }
            DType::Bool => bail!(DType, "sign is not defined for bool tensors"),
        })
    }

    /// Determinant of a 2-D square float matrix via LU decomposition with partial pivoting.
    pub fn det(&self) -> Result<Tensor> {
        if !self.dtype().is_float() {
            bail!(DType, "det needs a float matrix, got {}", self.dtype())
        }
        if self.ndim() != 2 || self.shape()[0] != self.shape()[1] {
            bail!(Shape, "det needs a square 2-D matrix, got {:?}", self.shape())
        }
        let n = self.shape()[0];
        let mut lu = self.to_f64_vec();
        let (_, sign, singular) = lu_factor(&mut lu, n);
        let d = if singular {
            0.0
        } else {
            let mut p = sign;
            for i in 0..n {
                p *= lu[i * n + i];
            }
            p
        };
        Ok(Tensor::scalar_dtype(d, self.dtype()))
    }

    /// Solve `A @ X = B` for square float matrix `A` (`n x n`) and `B` (`n` or `n x k`).
    pub fn solve(&self, b: &Tensor) -> Result<Tensor> {
        if !self.dtype().is_float() || self.dtype() != b.dtype() {
            bail!(DType, "solve needs float tensors of matching dtype")
        }
        if self.ndim() != 2 || self.shape()[0] != self.shape()[1] {
            bail!(Shape, "solve needs a square 2-D matrix A, got {:?}", self.shape())
        }
        let n = self.shape()[0];
        if b.ndim() != 1 && b.ndim() != 2 || b.shape()[0] != n {
            bail!(Shape, "solve: B shape {:?} incompatible with A {:?}", b.shape(), self.shape())
        }
        let nrhs = if b.ndim() == 1 { 1 } else { b.shape()[1] };
        let mut lu = self.to_f64_vec();
        let (piv, _, singular) = lu_factor(&mut lu, n);
        if singular {
            bail!(Value, "solve: singular matrix")
        }
        let bv = b.to_f64_vec();
        let x = lu_solve(&lu, &piv, &bv, n, nrhs);
        Tensor::from_f64s(&x, b.shape(), self.dtype())
    }

    /// Matrix inverse `A^{-1}` for a square float matrix `A` (`n x n`).
    pub fn inv(&self) -> Result<Tensor> {
        if !self.dtype().is_float() {
            bail!(DType, "inv needs a float matrix, got {}", self.dtype())
        }
        if self.ndim() != 2 || self.shape()[0] != self.shape()[1] {
            bail!(Shape, "inv needs a square 2-D matrix, got {:?}", self.shape())
        }
        let n = self.shape()[0];
        let eye = Tensor::eye(n, Some(n), self.dtype());
        self.solve(&eye)
    }
}

/// Stack tensors vertically (row-wise, NumPy `vstack`).
pub fn vstack(ts: &[&Tensor]) -> Result<Tensor> {
    if ts.is_empty() {
        bail!(Value, "vstack needs at least one tensor")
    }
    let promoted: Vec<Tensor> = ts
        .iter()
        .map(|t| match t.ndim() {
            0 => t.reshape(&[1, 1]),
            1 => t.unsqueeze(0),
            _ => Ok((*t).clone()),
        })
        .collect::<Result<_>>()?;
    let refs: Vec<&Tensor> = promoted.iter().collect();
    concat(&refs, 0)
}

/// Stack tensors horizontally (column-wise, NumPy `hstack`).
pub fn hstack(ts: &[&Tensor]) -> Result<Tensor> {
    if ts.is_empty() {
        bail!(Value, "hstack needs at least one tensor")
    }
    let promoted: Vec<Tensor> = ts
        .iter()
        .map(|t| if t.ndim() == 0 { t.reshape(&[1]) } else { Ok((*t).clone()) })
        .collect::<Result<_>>()?;
    let axis = if promoted[0].ndim() == 1 { 0 } else { 1 };
    let refs: Vec<&Tensor> = promoted.iter().collect();
    concat(&refs, axis)
}

fn float_map_ptr(
    x: &Tensor,
    f32_fn: unsafe fn(*const f32, *mut f32, usize),
    f64_fn: unsafe fn(*const f64, *mut f64, usize),
) -> Result<Tensor> {
    let xc = x.contiguous();
    let min_chunk = (crate::pool::par_min_elems() / 2).max(1);
    match x.dtype() {
        DType::F32 => {
            let s = xc.contig_slice::<f32>();
            let n = s.len();
            let out = unsafe {
                ABuf::<f32>::from_uninit_fn(n, |optr| {
                    let optr_s = crate::storage::SyncPtr(optr);
                    crate::pool::par_range_aligned(n, min_chunk, 64, |st, en| {
                        f32_fn(s.as_ptr().add(st), optr_s.get().add(st), en - st);
                    });
                })
            };
            Ok(Tensor::from_buf(out, xc.shape()))
        }
        DType::F64 => {
            let s = xc.contig_slice::<f64>();
            let n = s.len();
            let out = unsafe {
                ABuf::<f64>::from_uninit_fn(n, |optr| {
                    let optr_s = crate::storage::SyncPtr(optr);
                    crate::pool::par_range_aligned(n, min_chunk, 64, |st, en| {
                        f64_fn(s.as_ptr().add(st), optr_s.get().add(st), en - st);
                    });
                })
            };
            Ok(Tensor::from_buf(out, xc.shape()))
        }
        dt => bail!(DType, "operation needs a float tensor, got {}", dt),
    }
}

fn tri_mask(x: &Tensor, k: isize, lower: bool) -> Result<Tensor> {
    if x.ndim() < 2 {
        bail!(Shape, "tril/triu expects at least 2 dimensions, got {:?}", x.shape())
    }
    let nd = x.ndim();
    let (rows, cols) = (x.shape()[nd - 2], x.shape()[nd - 1]);
    let batches = numel(&x.shape()[..nd - 2]);
    let xc = x.contiguous();
    Ok(with_dtype!(x.dtype(), T => {
        let src = xc.contig_slice::<T>();
        let mut out = ABuf::<T>::zeroed(src.len());
        for b in 0..batches {
            let base = b * rows * cols;
            for i in 0..rows {
                let row_off = base + i * cols;
                let (lo, hi) = if lower {
                    let end = (i as isize + k + 1).clamp(0, cols as isize) as usize;
                    (0, end)
                } else {
                    let start = (i as isize + k).clamp(0, cols as isize) as usize;
                    (start, cols)
                };
                if lo < hi {
                    out[row_off + lo..row_off + hi].copy_from_slice(&src[row_off + lo..row_off + hi]);
                }
            }
        }
        Tensor::from_buf(out, xc.shape())
    }))
}

fn lu_factor(a: &mut [f64], n: usize) -> (Vec<usize>, f64, bool) {
    let mut piv: Vec<usize> = (0..n).collect();
    let mut sign = 1.0f64;
    for k in 0..n {
        let mut max_row = k;
        let mut max_val = a[k * n + k].abs();
        for i in k + 1..n {
            let v = a[i * n + k].abs();
            if v > max_val {
                max_val = v;
                max_row = i;
            }
        }
        if max_val == 0.0 || !max_val.is_finite() {
            return (piv, 0.0, true);
        }
        if max_row != k {
            piv.swap(k, max_row);
            sign = -sign;
            for j in 0..n {
                a.swap(k * n + j, max_row * n + j);
            }
        }
        let diag = a[k * n + k];
        for i in k + 1..n {
            let factor = a[i * n + k] / diag;
            a[i * n + k] = factor;
            for j in k + 1..n {
                a[i * n + j] -= factor * a[k * n + j];
            }
        }
    }
    (piv, sign, false)
}

fn lu_solve(lu: &[f64], piv: &[usize], b: &[f64], n: usize, nrhs: usize) -> Vec<f64> {
    let mut x = vec![0.0f64; n * nrhs];
    for i in 0..n {
        let p = piv[i];
        x[i * nrhs..(i + 1) * nrhs].copy_from_slice(&b[p * nrhs..(p + 1) * nrhs]);
    }
    // Forward substitution (L * y = P * b)
    for i in 1..n {
        for k in 0..i {
            let lik = lu[i * n + k];
            for r in 0..nrhs {
                x[i * nrhs + r] -= lik * x[k * nrhs + r];
            }
        }
    }
    // Back substitution (U * x = y)
    for i in (0..n).rev() {
        let uii = lu[i * n + i];
        for k in i + 1..n {
            let uik = lu[i * n + k];
            for r in 0..nrhs {
                x[i * nrhs + r] -= uik * x[k * nrhs + r];
            }
        }
        for r in 0..nrhs {
            x[i * nrhs + r] /= uii;
        }
    }
    x
}
