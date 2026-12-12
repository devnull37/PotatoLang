//! Shape helpers: strides, the broadcast rules, axis normalisation and the
//! strided walker.
//!
//! Strides are signed element counts (`isize`): negative strides come from
//! reversed slices (`x[::-1]`), zero strides from broadcasting.

use crate::error::{bail, bail_shapes, Result};

/// Stack-inline small vector for tensor shapes and strides (up to rank 6 inline,
/// zero heap allocation for all common 0D..6D tensors).
pub const INLINE_RANK: usize = 6;

#[derive(Clone, Debug)]
pub(crate) enum SmallDims<T: Copy> {
    Inline { buf: [T; INLINE_RANK], len: u8 },
    Heap(Vec<T>),
}

impl<T: Copy + Default> SmallDims<T> {
    #[inline]
    pub(crate) fn new() -> Self {
        Self::Inline {
            buf: [T::default(); INLINE_RANK],
            len: 0,
        }
    }
    #[inline]
    pub(crate) fn from_slice(s: &[T]) -> Self {
        if s.len() <= INLINE_RANK {
            let mut buf = [T::default(); INLINE_RANK];
            buf[..s.len()].copy_from_slice(s);
            Self::Inline {
                buf,
                len: s.len() as u8,
            }
        } else {
            Self::Heap(s.to_vec())
        }
    }
    #[inline]
    pub(crate) fn from_elem(v: T, n: usize) -> Self {
        if n <= INLINE_RANK {
            Self::Inline {
                buf: [v; INLINE_RANK],
                len: n as u8,
            }
        } else {
            Self::Heap(vec![v; n])
        }
    }
    #[inline]
    pub(crate) fn push(&mut self, v: T) {
        match self {
            Self::Inline { buf, len } if (*len as usize) < INLINE_RANK => {
                buf[*len as usize] = v;
                *len += 1;
            }
            Self::Inline { buf, len } => {
                let mut vec = Vec::with_capacity(*len as usize + 1);
                vec.extend_from_slice(&buf[..*len as usize]);
                vec.push(v);
                *self = Self::Heap(vec);
            }
            Self::Heap(vec) => vec.push(v),
        }
    }
    #[inline]
    pub(crate) fn as_slice(&self) -> &[T] {
        match self {
            Self::Inline { buf, len } => &buf[..*len as usize],
            Self::Heap(vec) => vec.as_slice(),
        }
    }
    #[inline]
    pub(crate) fn as_mut_slice(&mut self) -> &mut [T] {
        match self {
            Self::Inline { buf, len } => &mut buf[..*len as usize],
            Self::Heap(vec) => vec.as_mut_slice(),
        }
    }
    #[inline]
    pub(crate) fn insert(&mut self, idx: usize, v: T) {
        match self {
            Self::Inline { buf, len } if (*len as usize) < INLINE_RANK => {
                let l = *len as usize;
                buf.copy_within(idx..l, idx + 1);
                buf[idx] = v;
                *len += 1;
            }
            Self::Inline { buf, len } => {
                let mut vec = Vec::with_capacity(*len as usize + 1);
                vec.extend_from_slice(&buf[..*len as usize]);
                vec.insert(idx, v);
                *self = Self::Heap(vec);
            }
            Self::Heap(vec) => vec.insert(idx, v),
        }
    }
    #[inline]
    pub(crate) fn remove(&mut self, idx: usize) -> T {
        match self {
            Self::Inline { buf, len } => {
                let l = *len as usize;
                let v = buf[idx];
                buf.copy_within(idx + 1..l, idx);
                *len -= 1;
                v
            }
            Self::Heap(vec) => vec.remove(idx),
        }
    }
    #[inline]
    pub(crate) fn extend_from_slice(&mut self, s: &[T]) {
        for &v in s {
            self.push(v);
        }
    }
}

impl<T: Copy + Default> From<&[T]> for SmallDims<T> {
    #[inline]
    fn from(s: &[T]) -> Self {
        Self::from_slice(s)
    }
}

impl<T: Copy + Default, const K: usize> From<[T; K]> for SmallDims<T> {
    #[inline]
    fn from(a: [T; K]) -> Self {
        Self::from_slice(&a)
    }
}

impl<T: Copy + Default> FromIterator<T> for SmallDims<T> {
    #[inline]
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut out = Self::new();
        for v in iter {
            out.push(v);
        }
        out
    }
}

impl<'a, T: Copy + Default> IntoIterator for &'a SmallDims<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;
    #[inline]
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

impl<T: Copy + Default> std::ops::Deref for SmallDims<T> {
    type Target = [T];
    #[inline]
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T: Copy + Default> std::ops::DerefMut for SmallDims<T> {
    #[inline]
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}

impl<T: Copy + Default> From<Vec<T>> for SmallDims<T> {
    #[inline]
    fn from(v: Vec<T>) -> Self {
        if v.len() <= INLINE_RANK {
            Self::from_slice(&v)
        } else {
            Self::Heap(v)
        }
    }
}

impl<T: Copy + Default + PartialEq> PartialEq for SmallDims<T> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: Copy + Default + Eq> Eq for SmallDims<T> {}

impl<T: Copy + Default + PartialEq> PartialEq<[T]> for SmallDims<T> {
    #[inline]
    fn eq(&self, other: &[T]) -> bool {
        self.as_slice() == other
    }
}

impl<T: Copy + Default + PartialEq> PartialEq<Vec<T>> for SmallDims<T> {
    #[inline]
    fn eq(&self, other: &Vec<T>) -> bool {
        self.as_slice() == other.as_slice()
    }
}

/// Compute contiguous row-major strides into a stack-inline `SmallDims<isize>`.
#[inline]
pub(crate) fn contiguous_strides_small(shape: &[usize]) -> SmallDims<isize> {
    let mut s = SmallDims::from_elem(0isize, shape.len());
    let mut acc = 1isize;
    for i in (0..shape.len()).rev() {
        s[i] = acc;
        acc = acc.wrapping_mul(shape[i] as isize);
    }
    s
}

/// Row-major (C order) strides for `shape`, in elements.
pub fn contiguous_strides(shape: &[usize]) -> Vec<isize> {
    let mut s = vec![0isize; shape.len()];
    let mut acc = 1isize;
    for i in (0..shape.len()).rev() {
        s[i] = acc;
        acc = acc.wrapping_mul(shape[i] as isize);
    }
    s
}

/// Number of elements.
pub fn numel(shape: &[usize]) -> usize {
    shape.iter().product()
}

/// NumPy broadcasting: align trailing dims; each pair must be equal or contain a 1.
/// Used for matmul batch dims and internally; elementwise ops use
/// [`broadcast_yukon`].
pub fn broadcast_shapes(a: &[usize], b: &[usize]) -> Result<Vec<usize>> {
    let n = a.len().max(b.len());
    let mut out = vec![0; n];
    for i in 0..n {
        let da = if i + a.len() >= n { a[i + a.len() - n] } else { 1 };
        let db = if i + b.len() >= n { b[i + b.len() - n] } else { 1 };
        out[i] = if da == db {
            da
        } else if da == 1 {
            db
        } else if db == 1 {
            da
        } else {
            bail_shapes!(Shape, a, b, "cannot broadcast shapes {:?} and {:?}", a, b)
        };
    }
    Ok(out)
}

/// The Yukon elementwise broadcast rule (`DESIGN-YUKON.md` §2.12). Two
/// operands broadcast when
///
/// * (a) they have equal rank and each dim pair is equal or one side is 1, or
/// * (b) one operand is a scalar (rank 0), or
/// * (c) bias rule: one operand has rank 1, its size equals the other
///   operand's last dim and is not 1.
///
/// Everything else is an X402 error carrying both shapes. So `(B, Out) +
/// (Out)` works, while `(N) + (N, 1)` and `(B, 1) - (B)` are errors instead
/// of silent `(N, N)` / `(B, B)` results.
pub fn broadcast_yukon(a: &[usize], b: &[usize]) -> Result<Vec<usize>> {
    if a == b {
        return Ok(a.to_vec());
    }
    if a.is_empty() {
        return Ok(b.to_vec());
    }
    if b.is_empty() {
        return Ok(a.to_vec());
    }
    if a.len() == b.len() {
        let mut out = Vec::with_capacity(a.len());
        for (i, (&x, &y)) in a.iter().zip(b).enumerate() {
            out.push(if x == y {
                x
            } else if x == 1 {
                y
            } else if y == 1 {
                x
            } else {
                bail_shapes!(
                    Broadcast,
                    a,
                    b,
                    "cannot broadcast {:?} with {:?}: axis {} has sizes {} and {}",
                    a,
                    b,
                    i,
                    x,
                    y
                )
            });
        }
        return Ok(out);
    }
    let bias = |v: &[usize], m: &[usize]| v.len() == 1 && v[0] != 1 && m.last() == Some(&v[0]);
    if bias(a, b) {
        return Ok(b.to_vec());
    }
    if bias(b, a) {
        return Ok(a.to_vec());
    }
    let (lo, hi) = if a.len() < b.len() { (a, b) } else { (b, a) };
    let hint = if hi.len() == lo.len() + 1 && hi.last() == Some(&1) && hi[..hi.len() - 1] == *lo {
        "; drop the trailing size-1 axis (x[:, 0]) or add one to the other operand (v[:, None])".to_string()
    } else if lo.len() == 1 && hi.len() == 2 && hi[0] == lo[0] {
        "; to pair the rank-1 operand with the first axis write v[:, None]".to_string()
    } else {
        "; give both operands the same rank (expand_dims / x[None, :] / x[:, None])".to_string()
    };
    bail_shapes!(
        Broadcast,
        a,
        b,
        "cannot broadcast {:?} with {:?}: ranks differ and the rank-1 bias rule does not apply{}",
        a,
        b,
        hint
    )
}

/// Normalise a possibly negative axis.
pub fn norm_axis(axis: isize, ndim: usize) -> Result<usize> {
    let a = if axis < 0 { axis + ndim as isize } else { axis };
    if a < 0 || a as usize >= ndim {
        bail!(Axis, "axis {} out of range for a tensor with {} dims", axis, ndim)
    }
    Ok(a as usize)
}

/// `base + i * stride` for signed strides.
#[inline(always)]
pub(crate) fn at(base: usize, i: usize, stride: isize) -> usize {
    base.wrapping_add_signed((i as isize).wrapping_mul(stride))
}

/// Merge adjacent dims that are contiguous for every operand and drop
/// size-1 dims. Returns `(size, strides)` per remaining dim, outermost first.
fn merged_dims<const N: usize>(shape: &[usize], strides: [&[isize]; N]) -> Vec<(usize, [isize; N])> {
    let mut dims: Vec<(usize, [isize; N])> = Vec::with_capacity(shape.len());
    for i in 0..shape.len() {
        if shape[i] == 1 {
            continue;
        }
        let st: [isize; N] = std::array::from_fn(|k| strides[k][i]);
        if let Some(last) = dims.last_mut() {
            if (0..N).all(|k| last.1[k] == st[k] * shape[i] as isize) {
                last.0 *= shape[i];
                last.1 = st;
                continue;
            }
        }
        dims.push((shape[i], st));
    }
    dims
}

/// Walk `shape` in row-major order over `N` operands with the given strides
/// and base offsets. Calls `f(offsets, inner_len, inner_strides)` once per
/// innermost run. Adjacent dims that are contiguous for every operand are
/// merged, so fully contiguous operands produce one call.
pub(crate) fn walk<const N: usize>(
    shape: &[usize],
    strides: [&[isize]; N],
    base: [usize; N],
    f: impl FnMut([usize; N], usize, [isize; N]),
) {
    walk_range(shape, strides, base, 0, numel(shape), f)
}

/// Like [`walk`], restricted to the row-major element range `start..end`.
/// Splitting `0..numel` into chunks and walking each chunk visits every
/// element exactly once, so callers can parallelise over flat ranges.
/// Uses stack storage for rank <= 8 (zero heap allocations on all common tensors).
pub(crate) fn walk_range<const N: usize>(
    shape: &[usize],
    strides: [&[isize]; N],
    base: [usize; N],
    start: usize,
    end: usize,
    mut f: impl FnMut([usize; N], usize, [isize; N]),
) {
    if start >= end || shape.contains(&0) {
        return;
    }
    const STACK: usize = 8;
    if shape.len() <= STACK {
        let mut dims_buf = [(0usize, [0isize; N]); STACK];
        let mut nd = 0usize;
        for i in 0..shape.len() {
            if shape[i] == 1 {
                continue;
            }
            let st: [isize; N] = std::array::from_fn(|k| strides[k][i]);
            if nd > 0 {
                let last = &mut dims_buf[nd - 1];
                if (0..N).all(|k| last.1[k] == st[k] * shape[i] as isize) {
                    last.0 *= shape[i];
                    last.1 = st;
                    continue;
                }
            }
            dims_buf[nd] = (shape[i], st);
            nd += 1;
        }
        if nd == 0 {
            f(base, 1, [0; N]);
            return;
        }
        nd -= 1;
        let (inner_len, inner_st) = dims_buf[nd];
        let mut pos = start % inner_len;
        let mut rest = start / inner_len;
        let mut idx = [0usize; STACK];
        let mut off = base;
        for d in (0..nd).rev() {
            idx[d] = rest % dims_buf[d].0;
            rest /= dims_buf[d].0;
            for k in 0..N {
                off[k] = off[k].wrapping_add_signed(idx[d] as isize * dims_buf[d].1[k]);
            }
        }
        let mut remaining = end - start;
        loop {
            let len = (inner_len - pos).min(remaining);
            let o: [usize; N] = std::array::from_fn(|k| at(off[k], pos, inner_st[k]));
            f(o, len, inner_st);
            remaining -= len;
            if remaining == 0 {
                return;
            }
            pos = 0;
            let mut d = nd;
            loop {
                if d == 0 {
                    return;
                }
                d -= 1;
                idx[d] += 1;
                for k in 0..N {
                    off[k] = off[k].wrapping_add_signed(dims_buf[d].1[k]);
                }
                if idx[d] < dims_buf[d].0 {
                    break;
                }
                for k in 0..N {
                    off[k] = off[k].wrapping_add_signed(-(dims_buf[d].1[k] * dims_buf[d].0 as isize));
                }
                idx[d] = 0;
            }
        }
    }
    let mut dims = merged_dims(shape, strides);
    let Some((inner_len, inner_st)) = dims.pop() else {
        f(base, 1, [0; N]);
        return;
    };
    let nd = dims.len();
    // Position of `start`: inner offset plus the outer multi-index.
    let mut pos = start % inner_len;
    let mut rest = start / inner_len;
    let mut idx = vec![0usize; nd];
    let mut off = base;
    for d in (0..nd).rev() {
        idx[d] = rest % dims[d].0;
        rest /= dims[d].0;
        for k in 0..N {
            off[k] = off[k].wrapping_add_signed(idx[d] as isize * dims[d].1[k]);
        }
    }
    let mut remaining = end - start;
    loop {
        let len = (inner_len - pos).min(remaining);
        let o: [usize; N] = std::array::from_fn(|k| at(off[k], pos, inner_st[k]));
        f(o, len, inner_st);
        remaining -= len;
        if remaining == 0 {
            return;
        }
        pos = 0;
        let mut d = nd;
        loop {
            if d == 0 {
                return;
            }
            d -= 1;
            idx[d] += 1;
            for k in 0..N {
                off[k] = off[k].wrapping_add_signed(dims[d].1[k]);
            }
            if idx[d] < dims[d].0 {
                break;
            }
            for k in 0..N {
                off[k] = off[k].wrapping_add_signed(-(dims[d].1[k] * dims[d].0 as isize));
            }
            idx[d] = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numpy_broadcast_rules() {
        assert_eq!(broadcast_shapes(&[3, 1], &[4]).unwrap(), vec![3, 4]);
        assert_eq!(broadcast_shapes(&[], &[2, 2]).unwrap(), vec![2, 2]);
        assert_eq!(broadcast_shapes(&[5, 1, 7], &[6, 1]).unwrap(), vec![5, 6, 7]);
        assert!(broadcast_shapes(&[3], &[4]).is_err());
    }

    #[test]
    fn yukon_broadcast_rule() {
        let ok = |a: &[usize], b: &[usize]| broadcast_yukon(a, b).unwrap();
        let err = |a: &[usize], b: &[usize]| broadcast_yukon(a, b).unwrap_err();
        assert_eq!(ok(&[64, 10], &[10]), vec![64, 10]); // bias
        assert_eq!(ok(&[10], &[64, 10]), vec![64, 10]);
        assert_eq!(ok(&[2, 3, 10], &[10]), vec![2, 3, 10]);
        assert_eq!(ok(&[], &[4, 5]), vec![4, 5]); // scalar
        assert_eq!(ok(&[4, 1], &[1, 5]), vec![4, 5]); // equal rank
        assert_eq!(ok(&[1], &[1]), vec![1]);
        let e = err(&[5], &[5, 1]); // (N) + (N, 1)
        assert_eq!(e.diag_code(), "X402");
        assert_eq!(e.shapes, Some((vec![5], vec![5, 1])));
        assert!(e.message.contains("x[:, 0]"), "{}", e.message);
        assert!(err(&[8, 1], &[8]).message.contains("v[:, None]")); // (B, 1) - (B)
        err(&[1], &[4, 5]); // size-1 rank-1 operand is not a bias
        err(&[3, 4], &[2, 3, 4]); // NumPy rank promotion is refused
        err(&[3], &[4]);
        err(&[2, 3], &[3, 2]);
    }

    #[test]
    fn walk_merges_contiguous_and_handles_negative_strides() {
        let shape = [2, 3, 4];
        let s = contiguous_strides(&shape);
        let mut calls = 0;
        walk(&shape, [&s], [0], |off, len, st| {
            calls += 1;
            assert_eq!((off[0], len, st[0]), (0, 24, 1));
        });
        assert_eq!(calls, 1);
        // transposed view: shape (4, 3) strides (1, 4)
        let mut seen = vec![];
        walk(&[4, 3], [&[1, 4]], [0], |off, len, st| {
            for i in 0..len {
                seen.push(at(off[0], i, st[0]));
            }
        });
        assert_eq!(seen, vec![0, 4, 8, 1, 5, 9, 2, 6, 10, 3, 7, 11]);
        // reversed rows of a (2, 3): base 3, strides (-3, 1)
        let mut seen = vec![];
        walk(&[2, 3], [&[-3, 1]], [3], |off, len, st| {
            for i in 0..len {
                seen.push(at(off[0], i, st[0]));
            }
        });
        assert_eq!(seen, vec![3, 4, 5, 0, 1, 2]);
    }

    #[test]
    fn walk_range_chunks_cover_everything_once() {
        let shape = [3, 1, 4, 5];
        let st: [isize; 4] = [1, 0, 3, -12]; // arbitrary strided view
        let mut all = vec![];
        walk(&shape, [&st], [100], |off, len, s| (0..len).for_each(|i| all.push(at(off[0], i, s[0]))));
        for chunk in [1usize, 3, 7, 20, 60] {
            let mut got = vec![];
            let mut s0 = 0;
            while s0 < 60 {
                let e = (s0 + chunk).min(60);
                walk_range(&shape, [&st], [100], s0, e, |off, len, s| (0..len).for_each(|i| got.push(at(off[0], i, s[0]))));
                s0 = e;
            }
            assert_eq!(got, all, "chunk {chunk}");
        }
    }
}
