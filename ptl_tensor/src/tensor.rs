//! The `Tensor` type: shared storage plus a shape/stride/offset view.

use crate::autograd::NodeRef;
use crate::dtype::{DType, Elem};
use crate::error::{bail, Result};
use crate::shape::{at, contiguous_strides_small, numel, walk, SmallDims};
use crate::storage::{ABuf, Storage};
use std::fmt;
use std::sync::Arc;

/// Run `$body` with `$T` bound to the Rust type of dtype `$dt`.
macro_rules! with_dtype {
    ($dt:expr, $T:ident => $body:expr) => {
        match $dt {
            $crate::dtype::DType::F32 => {
                type $T = f32;
                $body
            }
            $crate::dtype::DType::F64 => {
                type $T = f64;
                $body
            }
            $crate::dtype::DType::I32 => {
                type $T = i32;
                $body
            }
            $crate::dtype::DType::I64 => {
                type $T = i64;
                $body
            }
            $crate::dtype::DType::Bool => {
                type $T = bool;
                $body
            }
        }
    };
}
pub(crate) use with_dtype;

/// An n-dimensional array.
///
/// The descriptor is `{storage, dtype, rank, shape, strides, offset}` (see
/// [`Tensor::desc`]). Storage is a 64-byte aligned buffer shared through an
/// atomic reference count; cloning a tensor is O(rank). Slices, transposes,
/// broadcasts and contiguous reshapes are views on the same storage. Writes
/// through the `&mut self` methods copy first when the storage is shared
/// (copy-on-write), so every `Tensor` behaves as a value.
///
/// A tensor may carry an autodiff node while a [`crate::GradTape`] records.
#[derive(Clone)]
pub struct Tensor {
    pub(crate) storage: Arc<Storage>,
    pub(crate) shape: SmallDims<usize>,
    pub(crate) strides: SmallDims<isize>,
    pub(crate) offset: usize,
    pub(crate) node: Option<NodeRef>,
}

/// Read-only view of a tensor descriptor, for kernels and the JIT.
#[derive(Clone, Copy, Debug)]
pub struct Desc<'a> {
    /// Address of storage element 0 (64-byte aligned).
    pub data: *const u8,
    pub dtype: DType,
    pub shape: &'a [usize],
    /// Signed strides in elements (0 on broadcast axes).
    pub strides: &'a [isize],
    /// Offset of the view's first element, in elements from `data`.
    pub offset: usize,
}

impl Desc<'_> {
    pub fn rank(&self) -> usize {
        self.shape.len()
    }
}

/// One index entry for [`Tensor::slice`] (Python/NumPy basic indexing).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Idx {
    /// Select one position and drop the axis (negative counts from the end).
    At(isize),
    /// `start:end:step` with Python rules: negative indices wrap, bounds
    /// clamp, `step` may be negative (not 0), `None` means the default end.
    Range { start: Option<isize>, end: Option<isize>, step: isize },
    /// The whole axis (`:`).
    All,
    /// Insert a size-1 axis (`None` / `np.newaxis`).
    NewAxis,
    /// As many `:` as needed (`...`); at most one per index.
    Ellipsis,
}

impl Idx {
    /// `start:end`
    pub fn range(start: isize, end: isize) -> Idx {
        Idx::Range { start: Some(start), end: Some(end), step: 1 }
    }
    /// `start:`
    pub fn from(start: isize) -> Idx {
        Idx::Range { start: Some(start), end: None, step: 1 }
    }
    /// `:end`
    pub fn to(end: isize) -> Idx {
        Idx::Range { start: None, end: Some(end), step: 1 }
    }
    /// `::step`
    pub fn step(step: isize) -> Idx {
        Idx::Range { start: None, end: None, step }
    }
}

/// Python's `PySlice_AdjustIndices`: (start, step, len) for axis length `d`.
pub(crate) fn slice_indices(d: usize, start: Option<isize>, end: Option<isize>, step: isize) -> Result<(isize, isize, usize)> {
    if step == 0 {
        bail!(Value, "slice step cannot be zero")
    }
    let d = d as isize;
    let adjust = |v: isize| -> isize {
        if v < 0 {
            let v = v + d;
            if v < 0 {
                if step < 0 { -1 } else { 0 }
            } else {
                v
            }
        } else if v >= d {
            if step < 0 { d - 1 } else { d }
        } else {
            v
        }
    };
    let s = match start {
        Some(v) => adjust(v),
        None => {
            if step < 0 { d - 1 } else { 0 }
        }
    };
    let e = match end {
        Some(v) => adjust(v),
        None => {
            if step < 0 { -1 } else { d }
        }
    };
    let len = if step < 0 {
        if e < s { (s - e - 1) / (-step) + 1 } else { 0 }
    } else if s < e {
        (e - s - 1) / step + 1
    } else {
        0
    };
    Ok((s, step, len as usize))
}

impl Tensor {
    // ------------------------------------------------------------ construction

    pub(crate) fn from_buf<T: Elem>(buf: ABuf<T>, shape: impl Into<SmallDims<usize>>) -> Tensor {
        let shape = shape.into();
        debug_assert_eq!(buf.len(), numel(&shape));
        let strides = contiguous_strides_small(&shape);
        Tensor { storage: Arc::new(T::wrap(buf)), shape, strides, offset: 0, node: None }
    }

    pub(crate) fn from_storage(storage: Storage, shape: impl Into<SmallDims<usize>>) -> Tensor {
        let shape = shape.into();
        debug_assert_eq!(storage.len(), numel(&shape));
        let strides = contiguous_strides_small(&shape);
        Tensor { storage: Arc::new(storage), shape, strides, offset: 0, node: None }
    }

    /// A view on the same storage (no autodiff node).
    pub(crate) fn view_raw(
        &self,
        shape: impl Into<SmallDims<usize>>,
        strides: impl Into<SmallDims<isize>>,
        offset: usize,
    ) -> Tensor {
        Tensor {
            storage: self.storage.clone(),
            shape: shape.into(),
            strides: strides.into(),
            offset,
            node: None,
        }
    }

    /// Build a tensor from a vector in row-major order.
    pub fn from_vec<T: Elem>(data: Vec<T>, shape: &[usize]) -> Result<Tensor> {
        Self::from_slice(&data, shape)
    }

    /// Build a tensor from a slice in row-major order.
    pub fn from_slice<T: Elem>(data: &[T], shape: &[usize]) -> Result<Tensor> {
        if data.len() != numel(shape) {
            bail!(Reshape, "{} values do not fill shape {:?} ({} elements)", data.len(), shape, numel(shape))
        }
        Ok(Self::from_buf(ABuf::from_slice(data), shape.to_vec()))
    }

    /// Build a tensor of any dtype from f64 values (row-major). Values are
    /// converted like [`Tensor::cast`] (ints truncate toward zero, saturating).
    pub fn from_f64s(data: &[f64], shape: &[usize], dtype: DType) -> Result<Tensor> {
        if data.len() != numel(shape) {
            bail!(Reshape, "{} values do not fill shape {:?} ({} elements)", data.len(), shape, numel(shape))
        }
        Ok(match dtype {
            DType::F64 => Self::from_buf(ABuf::from_slice(data), shape),
            DType::F32 => {
                let b = unsafe {
                    ABuf::<f32>::from_uninit_fn(data.len(), |dst| {
                        for (i, &v) in data.iter().enumerate() {
                            dst.add(i).write(v as f32);
                        }
                    })
                };
                Self::from_buf(b, shape)
            }
            DType::I32 => {
                let b = unsafe {
                    ABuf::<i32>::from_uninit_fn(data.len(), |dst| {
                        for (i, &v) in data.iter().enumerate() {
                            dst.add(i).write(v as i32);
                        }
                    })
                };
                Self::from_buf(b, shape)
            }
            DType::I64 => {
                let b = unsafe {
                    ABuf::<i64>::from_uninit_fn(data.len(), |dst| {
                        for (i, &v) in data.iter().enumerate() {
                            dst.add(i).write(v as i64);
                        }
                    })
                };
                Self::from_buf(b, shape)
            }
            DType::Bool => {
                let mut b = ABuf::<bool>::zeroed(data.len());
                for (o, &v) in b.iter_mut().zip(data) {
                    *o = v != 0.0;
                }
                Self::from_buf(b, shape)
            }
        })
    }

    /// 0-d f32 tensor.
    pub fn scalar(v: f32) -> Tensor {
        Self::from_buf(ABuf::from_slice(&[v]), &[][..])
    }

    /// 0-d tensor of any dtype.
    pub fn scalar_dtype(v: f64, dtype: DType) -> Tensor {
        Self::full_dtype(&[], v, dtype)
    }

    /// Tensor filled with `v` (converted to `dtype`).
    pub fn full_dtype(shape: &[usize], v: f64, dtype: DType) -> Tensor {
        let n = numel(shape);
        with_dtype!(dtype, T => Self::from_buf(ABuf::<T>::filled(n, T::from_f64(v)), shape))
    }

    /// f32 tensor filled with `v`.
    pub fn full(shape: &[usize], v: f32) -> Tensor {
        Self::from_buf(ABuf::filled(numel(shape), v), shape)
    }

    /// f32 zeros.
    pub fn zeros(shape: &[usize]) -> Tensor {
        Self::zeros_dtype(shape, DType::F32)
    }
    pub fn zeros_dtype(shape: &[usize], dtype: DType) -> Tensor {
        let n = numel(shape);
        with_dtype!(dtype, T => Self::from_buf(ABuf::<T>::zeroed(n), shape))
    }
    /// f32 ones.
    pub fn ones(shape: &[usize]) -> Tensor {
        Self::full_dtype(shape, 1.0, DType::F32)
    }
    pub fn ones_dtype(shape: &[usize], dtype: DType) -> Tensor {
        Self::full_dtype(shape, 1.0, dtype)
    }
    pub fn zeros_like(&self) -> Tensor {
        Self::zeros_dtype(&self.shape, self.dtype())
    }
    pub fn ones_like(&self) -> Tensor {
        Self::ones_dtype(&self.shape, self.dtype())
    }
    pub fn full_like(&self, v: f64) -> Tensor {
        Self::full_dtype(&self.shape, v, self.dtype())
    }

    /// `[start, start+step, ...)` below `end` (f32). Use `arange_dtype` for others.
    pub fn arange(start: f64, end: f64, step: f64) -> Result<Tensor> {
        Self::arange_dtype(start, end, step, DType::F32)
    }
    /// Direct integer `arange` writing straight into an uninitialized aligned buffer
    /// using AVX2 vector fills (zero intermediate `Vec`, zero redundant `calloc` zeroing).
    pub fn arange_int(start: i64, step: i64, n: usize, dtype: DType) -> Result<Tensor> {
        match dtype {
            DType::I64 => {
                let b = unsafe {
                    ABuf::<i64>::from_uninit_fn(n, |dst| {
                        crate::simd::arange_i64(dst, n, start, step);
                    })
                };
                Ok(Self::from_buf(b, [n]))
            }
            DType::I32 => {
                let b = unsafe {
                    ABuf::<i32>::from_uninit_fn(n, |dst| {
                        crate::simd::arange_i32(dst, n, start as i32, step as i32);
                    })
                };
                Ok(Self::from_buf(b, [n]))
            }
            _ => bail!(DType, "arange_int requires i32 or i64, got {}", dtype),
        }
    }
    pub fn arange_dtype(start: f64, end: f64, step: f64, dtype: DType) -> Result<Tensor> {
        if step == 0.0 || !step.is_finite() || !start.is_finite() || !end.is_finite() {
            bail!(Value, "arange needs finite start/end and a non-zero step")
        }
        if dtype == DType::Bool {
            bail!(DType, "arange does not make bool tensors")
        }
        let n = ((end - start) / step).ceil().max(0.0) as usize;
        Ok(match dtype {
            DType::F32 => {
                let b = unsafe {
                    ABuf::<f32>::from_uninit_fn(n, |dst| {
                        crate::simd::arange_f32(dst, n, start, step);
                    })
                };
                Self::from_buf(b, [n])
            }
            DType::F64 => {
                let b = unsafe {
                    ABuf::<f64>::from_uninit_fn(n, |dst| {
                        crate::simd::arange_f64(dst, n, start, step);
                    })
                };
                Self::from_buf(b, [n])
            }
            DType::I32 => {
                let end_val = start + step * n.saturating_sub(1) as f64;
                if start.fract() == 0.0
                    && step.fract() == 0.0
                    && start >= i32::MIN as f64
                    && start <= i32::MAX as f64
                    && step >= i32::MIN as f64
                    && step <= i32::MAX as f64
                    && end_val >= i32::MIN as f64
                    && end_val <= i32::MAX as f64
                {
                    let b = unsafe {
                        ABuf::<i32>::from_uninit_fn(n, |dst| {
                            crate::simd::arange_i32(dst, n, start as i32, step as i32);
                        })
                    };
                    Self::from_buf(b, [n])
                } else {
                    let b = unsafe {
                        ABuf::<i32>::from_uninit_fn(n, |dst| {
                            for i in 0..n {
                                dst.add(i).write((start + step * i as f64) as i32);
                            }
                        })
                    };
                    Self::from_buf(b, [n])
                }
            }
            DType::I64 => {
                let end_val = start + step * n.saturating_sub(1) as f64;
                let lim = (1i64 << 52) as f64;
                if start.fract() == 0.0
                    && step.fract() == 0.0
                    && start.abs() <= lim
                    && step.abs() <= lim
                    && end_val.abs() <= lim
                {
                    let b = unsafe {
                        ABuf::<i64>::from_uninit_fn(n, |dst| {
                            crate::simd::arange_i64(dst, n, start as i64, step as i64);
                        })
                    };
                    Self::from_buf(b, [n])
                } else {
                    let b = unsafe {
                        ABuf::<i64>::from_uninit_fn(n, |dst| {
                            for i in 0..n {
                                dst.add(i).write((start + step * i as f64) as i64);
                            }
                        })
                    };
                    Self::from_buf(b, [n])
                }
            }
            DType::Bool => unreachable!(),
        })
    }

    /// `n` evenly spaced values from `start` to `end` inclusive (NumPy
    /// `linspace`), as a float tensor of `dtype`.
    pub fn linspace(start: f64, end: f64, n: usize, dtype: DType) -> Result<Tensor> {
        if !dtype.is_float() {
            bail!(DType, "linspace makes float tensors, got {}", dtype)
        }
        let step = if n > 1 { (end - start) / (n - 1) as f64 } else { 0.0 };
        Ok(match dtype {
            DType::F32 => {
                let b = unsafe {
                    ABuf::<f32>::from_uninit_fn(n, |dst| {
                        for i in 0..n {
                            let val = if i + 1 == n && n > 1 { end } else { start + step * i as f64 };
                            dst.add(i).write(val as f32);
                        }
                    })
                };
                Self::from_buf(b, [n])
            }
            DType::F64 => {
                let b = unsafe {
                    ABuf::<f64>::from_uninit_fn(n, |dst| {
                        for i in 0..n {
                            let val = if i + 1 == n && n > 1 { end } else { start + step * i as f64 };
                            dst.add(i).write(val);
                        }
                    })
                };
                Self::from_buf(b, [n])
            }
            _ => unreachable!(),
        })
    }

    /// `n x m` matrix with ones on the diagonal (NumPy `eye`).
    pub fn eye(n: usize, m: Option<usize>, dtype: DType) -> Tensor {
        let m = m.unwrap_or(n);
        let mut t = Self::zeros_dtype(&[n, m], dtype);
        let k = n.min(m);
        if k > 0 {
            with_dtype!(dtype, T => {
                let buf = t.data_mut::<T>().expect("unique");
                let one = T::from_f64(1.0);
                for i in 0..k {
                    buf[i * m + i] = one;
                }
            });
        }
        t
    }

    /// Standard normal samples (f32) from the thread's seeded generator.
    pub fn randn(shape: &[usize]) -> Tensor {
        crate::rng::with_rng(|r| Self::randn_with(shape, r))
    }
    /// Standard normal samples (f32) from an explicit generator.
    pub fn randn_with(shape: &[usize], rng: &mut crate::rng::Rng) -> Tensor {
        let n = numel(shape);
        let b = unsafe {
            ABuf::<f32>::from_uninit_fn(n, |dst| {
                for i in 0..n {
                    dst.add(i).write(rng.normal() as f32);
                }
            })
        };
        Self::from_buf(b, shape)
    }
    /// Uniform `[0, 1)` samples (f32) from the thread's seeded generator.
    pub fn rand(shape: &[usize]) -> Tensor {
        crate::rng::with_rng(|r| Self::rand_with(shape, r))
    }
    pub fn rand_with(shape: &[usize], rng: &mut crate::rng::Rng) -> Tensor {
        let n = numel(shape);
        let b = unsafe {
            ABuf::<f32>::from_uninit_fn(n, |dst| {
                for i in 0..n {
                    dst.add(i).write(rng.uniform() as f32);
                }
            })
        };
        Self::from_buf(b, shape)
    }
    /// Uniform integers in `[low, high)` (i64), NumPy `randint`.
    pub fn randint(low: i64, high: i64, shape: &[usize]) -> Result<Tensor> {
        crate::rng::with_rng(|r| Self::randint_with(low, high, shape, r))
    }
    pub fn randint_with(low: i64, high: i64, shape: &[usize], rng: &mut crate::rng::Rng) -> Result<Tensor> {
        if high <= low {
            bail!(Value, "randint needs low < high, got [{}, {})", low, high)
        }
        let span = high.wrapping_sub(low) as u64;
        let n = numel(shape);
        let b = unsafe {
            ABuf::<i64>::from_uninit_fn(n, |dst| {
                for i in 0..n {
                    dst.add(i).write(low.wrapping_add(rng.below(span) as i64));
                }
            })
        };
        Ok(Self::from_buf(b, shape))
    }

    // ------------------------------------------------------------ metadata

    pub fn dtype(&self) -> DType {
        self.storage.dtype()
    }
    pub fn shape(&self) -> &[usize] {
        &self.shape
    }
    /// Signed strides in elements.
    pub fn strides(&self) -> &[isize] {
        &self.strides
    }
    /// Offset of the first element, in elements from the storage start.
    pub fn offset(&self) -> usize {
        self.offset
    }
    pub fn ndim(&self) -> usize {
        self.shape.len()
    }
    pub fn numel(&self) -> usize {
        numel(&self.shape)
    }
    /// Python `len(x)`: size of the first axis (error on a 0-d tensor).
    pub fn len(&self) -> Result<usize> {
        match self.shape.first() {
            Some(&d) => Ok(d),
            None => bail!(DType, "len() of a 0-d tensor"),
        }
    }
    /// True when the tensor has no elements.
    pub fn is_empty(&self) -> bool {
        self.numel() == 0
    }
    /// True if every element is finite (integer/bool tensors are always finite).
    /// Dense tensors are scanned in their native dtype without copying storage.
    pub fn all_finite(&self) -> bool {
        !crate::numerics::bad(self)
    }
    /// Size of one axis (negative counts from the end).
    pub fn dim(&self, axis: isize) -> Result<usize> {
        Ok(self.shape[crate::shape::norm_axis(axis, self.ndim())?])
    }
    /// The descriptor (storage pointer, dtype, shape, strides, offset).
    pub fn desc(&self) -> Desc<'_> {
        Desc { data: self.storage.as_ptr(), dtype: self.dtype(), shape: &self.shape, strides: &self.strides, offset: self.offset }
    }
    /// True when the view covers a dense row-major block of its buffer.
    pub fn is_contiguous(&self) -> bool {
        let mut expect = 1isize;
        for i in (0..self.shape.len()).rev() {
            if self.shape[i] != 1 {
                if self.strides[i] != expect {
                    return false;
                }
                expect *= self.shape[i] as isize;
            }
        }
        true
    }
    /// True when this tensor is the only owner of its storage (a write needs
    /// no copy).
    pub fn is_unique(&self) -> bool {
        Arc::strong_count(&self.storage) == 1 && Arc::weak_count(&self.storage) == 0
    }
    /// True when this tensor is tracked by the active gradient tape.
    pub fn is_tracked(&self) -> bool {
        crate::autograd::is_tracked(self)
    }
    /// Same values, cut off from the autodiff graph.
    pub fn detach(&self) -> Tensor {
        let mut t = self.clone();
        t.node = None;
        t
    }
    /// True when both tensors share one buffer.
    pub fn shares_storage(&self, other: &Tensor) -> bool {
        Arc::ptr_eq(&self.storage, &other.storage)
    }

    // ------------------------------------------------------------ data access

    /// The whole underlying buffer (ignores the view). Panics on dtype mismatch.
    pub(crate) fn data<T: Elem>(&self) -> &[T] {
        T::buf(&self.storage).expect("dtype mismatch in kernel")
    }

    /// The elements of a contiguous view as a slice.
    pub(crate) fn contig_slice<T: Elem>(&self) -> &[T] {
        debug_assert!(self.is_contiguous());
        &self.data::<T>()[self.offset..self.offset + self.numel()]
    }

    /// Elements of a contiguous tensor as a slice (no copy). Errors on a
    /// dtype mismatch or a non-contiguous view; see [`Tensor::contiguous`].
    pub fn as_slice<T: Elem>(&self) -> Result<&[T]> {
        if self.dtype() != T::DTYPE {
            bail!(DType, "as_slice::<{}> on a {} tensor", T::DTYPE, self.dtype())
        }
        if !self.is_contiguous() {
            bail!(Value, "as_slice on a non-contiguous view; call contiguous() first")
        }
        Ok(self.contig_slice::<T>())
    }

    /// Elements in row-major order. The dtype must match `T`.
    pub fn to_vec<T: Elem>(&self) -> Result<Vec<T>> {
        if self.dtype() != T::DTYPE {
            bail!(DType, "to_vec::<{}> on a {} tensor", T::DTYPE, self.dtype())
        }
        crate::copies::record("to_vec", "owned host copy", self.numel() * self.dtype().size_of());
        Ok(self.contiguous().contig_slice::<T>().to_vec())
    }

    /// Elements in row-major order, converted to f64.
    pub fn to_f64_vec(&self) -> Vec<f64> {
        crate::copies::record("to_f64_vec", "owned host copy", self.numel() * 8);
        let c = self.contiguous();
        with_dtype!(self.dtype(), T => c.contig_slice::<T>().iter().map(|v| v.to_f64()).collect())
    }

    /// Elements in row-major order, converted to f32.
    pub fn to_f32_vec(&self) -> Vec<f32> {
        self.to_f64_vec().into_iter().map(|v| v as f32).collect()
    }

    /// Value of a one-element tensor (direct offset read, zero heap allocation).
    pub fn item(&self) -> Result<f64> {
        if self.numel() != 1 {
            bail!(Shape, "item() needs exactly one element, tensor has shape {:?}", self.shape())
        }
        Ok(with_dtype!(self.dtype(), T => self.data::<T>()[self.offset].to_f64()))
    }

    /// Direct typed read of a single-element tensor (zero heap allocation).
    pub fn item_typed<T: Elem>(&self) -> Result<T> {
        if self.dtype() != T::DTYPE {
            bail!(DType, "item_typed::<{}> on a {} tensor", T::DTYPE, self.dtype())
        }
        if self.numel() != 1 {
            bail!(Shape, "item() needs exactly one element, tensor has shape {:?}", self.shape())
        }
        Ok(self.data::<T>()[self.offset])
    }

    fn elem_offset(&self, index: &[usize]) -> Result<usize> {
        if index.len() != self.ndim() {
            bail!(Index, "index has {} entries, tensor has {} dims", index.len(), self.ndim())
        }
        let mut off = self.offset;
        for (i, (&ix, &d)) in index.iter().zip(&self.shape).enumerate() {
            if ix >= d {
                bail!(Index, "index {} out of range for axis {} of size {}", ix, i, d)
            }
            off = at(off, ix, self.strides[i]);
        }
        Ok(off)
    }

    /// Element at a full index, as f64.
    pub fn get(&self, index: &[usize]) -> Result<f64> {
        let off = self.elem_offset(index)?;
        Ok(with_dtype!(self.dtype(), T => self.data::<T>()[off].to_f64()))
    }

    /// Dense row-major copy if needed; a cheap clone if already contiguous.
    /// Keeps the autodiff node (the values are identical).
    pub fn contiguous(&self) -> Tensor {
        if self.is_contiguous() {
            return self.clone();
        }
        let mut t = with_dtype!(self.dtype(), T => Self::from_buf(self.copy_to_buf::<T>(), self.shape.clone()));
        t.node = self.node;
        t
    }

    pub(crate) fn copy_to_buf<T: Elem>(&self) -> ABuf<T> {
        self.copy_to_buf_reason::<T>(if !self.is_contiguous() { "non-contiguous view" } else { "explicit copy" })
    }

    fn copy_to_buf_reason<T: Elem>(&self, reason: &'static str) -> ABuf<T> {
        let _profile_timer = crate::profile::kernel(|| "tensor copy".into(), 0);
        let _effect_timer = crate::profile::operation(match reason {
            "non-contiguous view" => "P805", "storage is shared" => "P801", _ => "copy",
        });
        crate::copies::record("tensor materialization", reason, self.numel() * self.dtype().size_of());
        let mut out = T::out_buf(self.numel());
        let src = self.data::<T>();
        let nd = self.ndim();
        // Transposed-like views (the second-to-last axis is the contiguous
        // one): copy 64x64 tiles through a small buffer so reads and writes
        // are both contiguous runs, in parallel over tile rows.
        if nd >= 2 && self.strides[nd - 2] == 1 && self.strides[nd - 1].unsigned_abs() > 1 && self.shape[nd - 1] > 1 && self.numel() >= 1024 {
            let (r, c) = (self.shape[nd - 2], self.shape[nd - 1]);
            let sc = self.strides[nd - 1];
            const TB: usize = 64;
            let mut bases = Vec::new();
            walk(&self.shape[..nd - 2], [&self.strides[..nd - 2]], [self.offset], |off, len, st| {
                bases.extend((0..len).map(|k| at(off[0], k, st[0])));
            });
            let tile_rows = r.div_ceil(TB);
            let optr = crate::storage::SyncPtr(out.as_mut_ptr());
            let is_f32 = std::any::TypeId::of::<T>() == std::any::TypeId::of::<f32>();
            let is_f64 = std::any::TypeId::of::<T>() == std::any::TypeId::of::<f64>();
            crate::pool::par_range(bases.len() * tile_rows, (crate::pool::par_min_elems() / (TB * c)).max(1), |s, e| {
                #[cfg(target_arch = "x86_64")]
                let avx2 = crate::cpu::has_avx2_fma();
                let mut tmp = vec![[T::default(); TB]; TB];
                for t in s..e {
                    let (plane, ti) = (t / tile_rows, t % tile_rows);
                    let (i0, i1) = (ti * TB, ((ti + 1) * TB).min(r));
                    let dst = plane * r * c;
                    let base_p = bases[plane];
                    #[cfg(target_arch = "x86_64")]
                    if avx2 && is_f32 {
                        let sp = src.as_ptr() as *const f32;
                        let dp = optr.get() as *mut f32;
                        let mut j0 = 0;
                        while j0 < c {
                            let j1 = (j0 + TB).min(c);
                            let mut i = i0;
                            while i + 8 <= i1 {
                                let mut j = j0;
                                while j + 8 <= j1 {
                                    unsafe {
                                        let src_blk = sp.add(at(base_p, j, sc) + i);
                                        let dst_blk = dp.add(dst + i * c + j);
                                        crate::simd::transpose_8x8_f32_avx2(src_blk, sc, dst_blk, c);
                                    }
                                    j += 8;
                                }
                                while j < j1 {
                                    let col = at(base_p, j, sc);
                                    for ii in i..i + 8 {
                                        unsafe { *dp.add(dst + ii * c + j) = *sp.add(col + ii) };
                                    }
                                    j += 1;
                                }
                                i += 8;
                            }
                            while i < i1 {
                                for j in j0..j1 {
                                    let col = at(base_p, j, sc);
                                    unsafe { *dp.add(dst + i * c + j) = *sp.add(col + i) };
                                }
                                i += 1;
                            }
                            j0 += TB;
                        }
                        continue;
                    }
                    #[cfg(target_arch = "x86_64")]
                    if avx2 && is_f64 {
                        let sp = src.as_ptr() as *const f64;
                        let dp = optr.get() as *mut f64;
                        let mut j0 = 0;
                        while j0 < c {
                            let j1 = (j0 + TB).min(c);
                            let mut i = i0;
                            while i + 4 <= i1 {
                                let mut j = j0;
                                while j + 4 <= j1 {
                                    unsafe {
                                        let src_blk = sp.add(at(base_p, j, sc) + i);
                                        let dst_blk = dp.add(dst + i * c + j);
                                        crate::simd::transpose_4x4_f64_avx2(src_blk, sc, dst_blk, c);
                                    }
                                    j += 4;
                                }
                                while j < j1 {
                                    let col = at(base_p, j, sc);
                                    for ii in i..i + 4 {
                                        unsafe { *dp.add(dst + ii * c + j) = *sp.add(col + ii) };
                                    }
                                    j += 1;
                                }
                                i += 4;
                            }
                            while i < i1 {
                                for j in j0..j1 {
                                    let col = at(base_p, j, sc);
                                    unsafe { *dp.add(dst + i * c + j) = *sp.add(col + i) };
                                }
                                i += 1;
                            }
                            j0 += TB;
                        }
                        continue;
                    }
                    let _ = (is_f32, is_f64);
                    for j0 in (0..c).step_by(TB) {
                        let j1 = (j0 + TB).min(c);
                        for j in j0..j1 {
                            let col = at(base_p, j, sc);
                            for i in i0..i1 {
                                tmp[i - i0][j - j0] = src[col + i];
                            }
                        }
                        for i in i0..i1 {
                            // SAFETY: each task writes its own rows i0..i1 of its plane.
                            let row = unsafe { std::slice::from_raw_parts_mut(optr.get().add(dst + i * c + j0), j1 - j0) };
                            row.copy_from_slice(&tmp[i - i0][..j1 - j0]);
                        }
                    }
                }
            });
            return out;
        }
        let mut pos = 0;
        walk(&self.shape, [&self.strides], [self.offset], |off, len, st| {
            if st[0] == 1 {
                out[pos..pos + len].copy_from_slice(&src[off[0]..off[0] + len]);
            } else {
                for i in 0..len {
                    out[pos + i] = src[at(off[0], i, st[0])];
                }
            }
            pos += len;
        });
        out
    }

    // ------------------------------------------------------------ writes (copy-on-write)

    /// Make the storage unique (copy if shared), keeping the view layout when
    /// no copy is needed. Drops the autodiff node: a written tensor is a new
    /// value.
    pub fn make_unique(&mut self) {
        self.node = None;
        if Arc::get_mut(&mut self.storage).is_none() {
            let shape = self.shape.clone();
            *self = with_dtype!(self.dtype(), T => Self::from_buf(self.copy_to_buf_reason::<T>("storage is shared"), shape));
        }
    }

    /// Mutable elements of this tensor in row-major order. Copies first if the
    /// storage is shared or the view is not contiguous.
    pub fn data_mut<T: Elem>(&mut self) -> Result<&mut [T]> {
        if self.dtype() != T::DTYPE {
            bail!(DType, "data_mut::<{}> on a {} tensor", T::DTYPE, self.dtype())
        }
        if !self.is_contiguous() || self.storage.len() != self.numel() {
            let shape = self.shape.clone();
            *self = Self::from_buf(self.copy_to_buf::<T>(), shape);
        }
        self.make_unique();
        let (off, n) = (self.offset, self.numel());
        let buf = T::buf_mut(Arc::get_mut(&mut self.storage).expect("unique")).expect("dtype checked");
        Ok(&mut buf[off..off + n])
    }

    /// `x[index] = v` (copy-on-write).
    pub fn set(&mut self, index: &[usize], v: f64) -> Result<()> {
        self.elem_offset(index)?;
        let idx = index.iter().map(|&i| Idx::At(i as isize)).collect::<Vec<_>>();
        self.assign(&idx, &Tensor::scalar_dtype(v, self.dtype()))
    }

    /// `x[idx] = src` (copy-on-write). `src` must have the dtype of `self`
    /// and broadcast (NumPy rule) to the selected region.
    pub fn assign(&mut self, idx: &[Idx], src: &Tensor) -> Result<()> {
        if src.dtype() != self.dtype() {
            bail!(DType, "assign: dtype mismatch ({} into {}); use astype", src.dtype(), self.dtype())
        }
        // Validate before mutation. Retain the old graph for untouched elements.
        let selected = Self::slice_meta(&self.shape, &self.strides, self.offset, idx)?.0;
        src.broadcast_raw(&selected).map_err(|e| e.with_shapes(src.shape(), &selected))?;
        let before = crate::autograd::needs_record(&[self, src]).then(|| self.clone());
        self.make_unique();
        let (rshape, rstrides, roff) = Tensor::slice_meta(&self.shape, &self.strides, self.offset, idx)?;
        let srcb = src.broadcast_raw(&rshape).map_err(|e| e.with_shapes(src.shape(), &rshape))?;
        // `src` may share storage with `self` (x[1:] = x[:-1]): read a copy.
        let srcb = if srcb.shares_storage(self) { srcb.contiguous_copy() } else { srcb };
        with_dtype!(self.dtype(), T => {
            let buf = T::buf_mut(Arc::get_mut(&mut self.storage).expect("unique")).expect("dtype");
            crate::kernels::copy_into::<T>(buf, roff, &rstrides, &srcb);
        });
        if let Some(before) = before {
            let indices = idx.to_vec();
            let src_shape = src.shape.clone();
            let out = crate::autograd::record(self.clone(), &[&before, src], move |g, need| {
                let original = if need[0] {
                    let mut result = g.contiguous_copy();
                    result.assign(&indices, &Tensor::scalar_dtype(0.0, g.dtype()))?;
                    Some(result)
                } else { None };
                let source = if need[1] {
                    Some(crate::ops::sum_to_shape(&g.slice(&indices)?, &src_shape)?)
                } else { None };
                Ok(vec![original, source])
            });
            *self = out;
        }
        Ok(())
    }

    /// Set every element to `v` (copy-on-write).
    pub fn fill(&mut self, v: f64) {
        let full = Tensor::scalar_dtype(v, self.dtype());
        self.assign(&[], &full).expect("scalar broadcasts");
    }

    /// A contiguous copy that never shares storage with `self`.
    pub fn contiguous_copy(&self) -> Tensor {
        let mut out = with_dtype!(self.dtype(), T => Self::from_buf(self.copy_to_buf::<T>(), self.shape.clone()));
        out.node = self.node;
        out
    }

    // ------------------------------------------------------------ views (raw)

    /// Broadcast view to `shape` (NumPy rule; stride 0 on expanded axes). No autodiff.
    pub(crate) fn broadcast_raw(&self, shape: &[usize]) -> Result<Tensor> {
        if shape.len() < self.ndim() {
            crate::error::bail_shapes!(Shape, &self.shape, shape, "cannot broadcast {:?} to {:?}", self.shape(), shape)
        }
        let lead = shape.len() - self.ndim();
        let mut strides = SmallDims::from_elem(0isize, shape.len());
        for i in 0..self.ndim() {
            let (d, t) = (self.shape[i], shape[lead + i]);
            strides[lead + i] = if d == t {
                self.strides[i]
            } else if d == 1 {
                0
            } else {
                crate::error::bail_shapes!(Shape, &self.shape, shape, "cannot broadcast {:?} to {:?}", self.shape(), shape)
            };
        }
        Ok(self.view_raw(shape, strides, self.offset))
    }

    /// Compute the view produced by a basic-index spec. Returns (shape, strides, offset).
    pub(crate) fn slice_meta(
        shape: &[usize],
        strides: &[isize],
        offset: usize,
        idx: &[Idx],
    ) -> Result<(Vec<usize>, Vec<isize>, usize)> {
        let consuming = idx.iter().filter(|i| !matches!(i, Idx::NewAxis | Idx::Ellipsis)).count();
        let ellipses = idx.iter().filter(|i| matches!(i, Idx::Ellipsis)).count();
        if ellipses > 1 {
            bail!(Index, "an index can only have a single ellipsis ('...')")
        }
        if consuming > shape.len() {
            bail!(Index, "too many indices: {} for a tensor with {} dims", consuming, shape.len())
        }
        let mut nshape = Vec::with_capacity(shape.len() + idx.len());
        let mut nstrides = Vec::with_capacity(shape.len() + idx.len());
        let mut off = offset;
        let mut ax = 0;
        let take_axis = |ix: Idx, ax: usize, nshape: &mut Vec<usize>, nstrides: &mut Vec<isize>, off: &mut usize| -> Result<()> {
            let d = shape[ax] as isize;
            match ix {
                Idx::All => {
                    nshape.push(shape[ax]);
                    nstrides.push(strides[ax]);
                }
                Idx::At(i) => {
                    let j = if i < 0 { i + d } else { i };
                    if j < 0 || j >= d {
                        bail!(Index, "index {} out of range for axis {} of size {}", i, ax, d)
                    }
                    *off = at(*off, j as usize, strides[ax]);
                }
                Idx::Range { start, end, step } => {
                    let (s, step, len) = slice_indices(shape[ax], start, end, step)?;
                    if len > 0 {
                        *off = at(*off, s as usize, strides[ax]);
                    }
                    nshape.push(len);
                    nstrides.push(strides[ax] * step);
                }
                Idx::NewAxis | Idx::Ellipsis => unreachable!(),
            }
            Ok(())
        };
        for &ix in idx {
            match ix {
                Idx::NewAxis => {
                    nshape.push(1);
                    nstrides.push(0);
                }
                Idx::Ellipsis => {
                    let n = shape.len() - consuming;
                    for _ in 0..n {
                        take_axis(Idx::All, ax, &mut nshape, &mut nstrides, &mut off)?;
                        ax += 1;
                    }
                }
                _ => {
                    take_axis(ix, ax, &mut nshape, &mut nstrides, &mut off)?;
                    ax += 1;
                }
            }
        }
        while ax < shape.len() {
            take_axis(Idx::All, ax, &mut nshape, &mut nstrides, &mut off)?;
            ax += 1;
        }
        Ok((nshape, nstrides, off))
    }

    /// Approximate equality (same shape, |a-b| <= atol + rtol*|b|, NaN == NaN).
    pub fn allclose(&self, other: &Tensor, rtol: f64, atol: f64) -> bool {
        if self.shape != other.shape {
            return false;
        }
        self.to_f64_vec().iter().zip(other.to_f64_vec()).all(|(&a, b)| {
            (a.is_nan() && b.is_nan()) || a == b || (a - b).abs() <= atol + rtol * b.abs()
        })
    }
}

// ------------------------------------------------------------ printing

/// Python `repr` of a float (shortest round trip; `1e+20`, `1e-05`, `inf`, `nan`).
pub fn py_float_repr(v: f64, f32_value: bool) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v > 0.0 { "inf".into() } else { "-inf".into() };
    }
    let s = if f32_value { format!("{:?}", v as f32) } else { format!("{v:?}") };
    match s.find('e') {
        None => s,
        Some(i) => {
            let (mant, exp) = s.split_at(i);
            let exp = &exp[1..];
            let (sign, digits) = match exp.strip_prefix('-') {
                Some(d) => ('-', d),
                None => ('+', exp),
            };
            let mant = mant.strip_suffix(".0").unwrap_or(mant);
            format!("{mant}e{sign}{digits:0>2}")
        }
    }
}

fn fmt_val(v: f64, dtype: DType) -> String {
    match dtype {
        DType::Bool => (if v != 0.0 { "True" } else { "False" }).to_string(),
        DType::I32 | DType::I64 => format!("{}", v as i64),
        DType::F32 => py_float_repr(v, true),
        DType::F64 => py_float_repr(v, false),
    }
}

impl Tensor {
    fn fmt_rec(&self, f: &mut String, dim: usize, off: usize, summarize: bool) {
        let dt = self.dtype();
        if dim == self.ndim() {
            let v = with_dtype!(dt, T => self.data::<T>()[off].to_f64());
            f.push_str(&fmt_val(v, dt));
            return;
        }
        let n = self.shape[dim];
        f.push('[');
        let edge = 3;
        let mut i = 0;
        while i < n {
            if summarize && n > 2 * edge && i == edge {
                f.push_str("..., ");
                i = n - edge;
                continue;
            }
            if i > 0 && !f.ends_with(", ") {
                f.push_str(", ");
            }
            self.fmt_rec(f, dim + 1, at(off, i, self.strides[dim]), summarize);
            i += 1;
        }
        f.push(']');
    }
}

/// `tensor([[1.0, 2.0]], f32)`; summarized (`...`) above 1,000 elements.
/// Empty tensors print their shape: `tensor([], f32, shape=(0, 3))`.
impl fmt::Display for Tensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = String::new();
        if self.numel() == 0 {
            let dims: Vec<String> = self.shape.iter().map(|d| d.to_string()).collect();
            let shape = if dims.len() == 1 { format!("({},)", dims[0]) } else { format!("({})", dims.join(", ")) };
            return write!(f, "tensor([], {}, shape={})", self.dtype(), shape);
        }
        self.fmt_rec(&mut s, 0, self.offset, self.numel() > 1000);
        write!(f, "tensor({s}, {})", self.dtype())
    }
}

impl fmt::Debug for Tensor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_slice_indices() {
        // Python: list(range(10))[a:b:c] lengths and starts.
        assert_eq!(slice_indices(10, None, None, -1).unwrap(), (9, -1, 10));
        assert_eq!(slice_indices(10, Some(-3), None, 1).unwrap(), (7, 1, 3));
        assert_eq!(slice_indices(10, Some(8), Some(2), -2).unwrap(), (8, -2, 3));
        assert_eq!(slice_indices(10, Some(100), Some(-100), -3).unwrap(), (9, -3, 4));
        assert_eq!(slice_indices(0, None, None, -1).unwrap().2, 0);
        assert_eq!(slice_indices(5, Some(3), Some(1), 1).unwrap().2, 0);
        assert!(slice_indices(5, None, None, 0).is_err());
    }

    #[test]
    fn float_repr_like_python() {
        assert_eq!(py_float_repr(1.0, false), "1.0");
        assert_eq!(py_float_repr(1e20, false), "1e+20");
        assert_eq!(py_float_repr(1e-5, false), "1e-05");
        assert_eq!(py_float_repr(1.5e-7, false), "1.5e-07");
        assert_eq!(py_float_repr(0.1, false), "0.1");
        assert_eq!(py_float_repr(0.1f32 as f64, true), "0.1");
        assert_eq!(py_float_repr(123456789.0, false), "123456789.0");
        assert_eq!(py_float_repr(f64::NEG_INFINITY, false), "-inf");
    }
}
