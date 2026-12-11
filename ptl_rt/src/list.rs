//! `list` and `tuple` (DESIGN-YUKON §2.6), and Python slice arithmetic.
//!
//! Both are reference-counted vectors with copy-on-write: `clone` is O(1) and shares storage;
//! the first write to a shared list copies it (`Rc::make_mut`), so a write never changes
//! another value. A list that nobody else holds is updated in place.

use std::cmp::Ordering;
use std::rc::Rc;

use crate::error::{Fault, RtResult};
use crate::nest::{drop_all, owns_values};
use crate::value::{seq_cmp, seq_eq, Value};

/// A resolved slice: `count` items at `start, start + step, ...`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SliceIdx {
    pub start: i64,
    pub step: i64,
    pub count: usize,
}

impl SliceIdx {
    pub fn iter(self) -> impl Iterator<Item = usize> {
        (0..self.count).map(move |k| (self.start + k as i64 * self.step) as usize)
    }
}

/// CPython's `PySlice_Unpack` + `PySlice_AdjustIndices` for a sequence of length `len`.
pub fn slice_indices(len: usize, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<SliceIdx> {
    let step = match step.unwrap_or(1) {
        0 => return Err(Fault::slice("slice step cannot be zero")),
        i64::MIN => -i64::MAX,
        s => s,
    };
    let len = len as i64;
    let adjust = |v: Option<i64>, default: i64| -> i64 {
        match v {
            None => default,
            Some(mut v) => {
                if v < 0 {
                    v += len;
                    if v < 0 {
                        v = if step < 0 { -1 } else { 0 };
                    }
                } else if v >= len {
                    v = if step < 0 { len - 1 } else { len };
                }
                v
            }
        }
    };
    let (start, stop) = if step > 0 {
        (adjust(start, 0), adjust(stop, len))
    } else {
        (adjust(start, len - 1), adjust(stop, -1))
    };
    let count = if step < 0 {
        if stop < start { ((start - stop - 1) / (-step) + 1) as usize } else { 0 }
    } else if start < stop {
        ((stop - start - 1) / step + 1) as usize
    } else {
        0
    };
    Ok(SliceIdx { start, step, count })
}

/// Python index normalization: `-1` is the last item. `None` when out of range.
#[inline]
pub fn norm_index(i: i64, len: usize) -> Option<usize> {
    let j = if i < 0 { i.checked_add(len as i64)? } else { i };
    if j >= 0 && (j as u64) < len as u64 { Some(j as usize) } else { None }
}

fn repeat_items(items: &[Value], n: i64) -> RtResult<Vec<Value>> {
    if n <= 0 || items.is_empty() {
        return Ok(Vec::new());
    }
    let total = items
        .len()
        .checked_mul(n as usize)
        .filter(|&t| t <= isize::MAX as usize / std::mem::size_of::<Value>())
        .ok_or_else(|| Fault::out_of_range("repeated sequence is too long"))?;
    crate::sandbox::reserve(total * std::mem::size_of::<Value>())?;
    let mut out = Vec::with_capacity(total);
    for _ in 0..n {
        out.extend_from_slice(items);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// list

#[derive(Clone, Default)]
pub struct List(Rc<Vec<Value>>);

impl List {
    pub fn new() -> List {
        List(Rc::new(Vec::new()))
    }

    pub fn from_vec(v: Vec<Value>) -> List {
        List(Rc::new(v))
    }

    pub fn as_slice(&self) -> &[Value] {
        &self.0
    }

    /// Write access; copies the storage first if another value shares it.
    pub fn make_mut(&mut self) -> &mut Vec<Value> {
        let _profile_timer = (!self.is_unique()).then(|| ptl_tensor::profile::operation("P801"));
        if !self.is_unique() {
            ptl_tensor::profile::effect("P801", self.len() * std::mem::size_of::<Value>());
        }
        Rc::make_mut(&mut self.0)
    }

    /// The vector, without a copy when this value is the only owner.
    pub fn into_vec(mut self) -> Vec<Value> {
        match Rc::get_mut(&mut self.0) {
            Some(items) => std::mem::take(items),
            None => self.0.to_vec(),
        }
    }

    /// Move the items to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(items) = Rc::get_mut(&mut self.0) {
            // Flat items drop with their vector (no recursion): only containers go on the list.
            if items.iter().any(owns_values) {
                out.append(items);
            }
        }
    }

    pub fn ptr_eq(a: &List, b: &List) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    /// True if no other value shares the storage (a write happens in place).
    pub fn is_unique(&self) -> bool {
        Rc::strong_count(&self.0) == 1
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Value> {
        self.0.iter()
    }

    /// `xs[i]`.
    pub fn get(&self, i: i64) -> RtResult<&Value> {
        ptl_tensor::profile::effect("P804", 0);
        norm_index(i, self.len()).map(|j| &self.0[j]).ok_or_else(|| Fault::index("list", i, self.len()))
    }

    /// `xs[i] = v`.
    pub fn set(&mut self, i: i64, v: Value) -> RtResult<()> {
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("list", i, self.len()))?;
        self.make_mut()[j] = v;
        Ok(())
    }

    /// `xs[a:b:c]`.
    pub fn slice(&self, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<List> {
        let ix = slice_indices(self.len(), start, stop, step)?;
        if ix.step == 1 && ix.count == self.len() {
            return Ok(self.clone());
        }
        Ok(List::from_vec(ix.iter().map(|k| self.0[k].clone()).collect()))
    }

    /// `xs[a:b:c] = items`. With step 1 the lengths may differ; otherwise they must match.
    pub fn set_slice(&mut self, start: Option<i64>, stop: Option<i64>, step: Option<i64>, items: Vec<Value>) -> RtResult<()> {
        let ix = slice_indices(self.len(), start, stop, step)?;
        if ix.step == 1 {
            let a = ix.start as usize;
            let b = a + ix.count;
            self.make_mut().splice(a..b, items);
            return Ok(());
        }
        if items.len() != ix.count {
            return Err(Fault::slice(format!(
                "attempt to assign sequence of size {} to extended slice of size {}",
                items.len(),
                ix.count
            )));
        }
        let v = self.make_mut();
        for (k, item) in ix.iter().zip(items) {
            v[k] = item;
        }
        Ok(())
    }

    /// `del xs[i]`.
    pub fn del(&mut self, i: i64) -> RtResult<()> {
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("list", i, self.len()))?;
        self.make_mut().remove(j);
        Ok(())
    }

    /// `del xs[a:b:c]`.
    pub fn del_slice(&mut self, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<()> {
        let ix = slice_indices(self.len(), start, stop, step)?;
        if ix.count == 0 {
            return Ok(());
        }
        let mut drop_mask = vec![false; self.len()];
        for k in ix.iter() {
            drop_mask[k] = true;
        }
        let mut k = 0;
        self.make_mut().retain(|_| {
            k += 1;
            !drop_mask[k - 1]
        });
        Ok(())
    }

    pub fn append(&mut self, v: Value) {
        let growth = !self.0.is_empty() && self.0.len() == self.0.capacity();
        let _profile_timer = growth.then(|| ptl_tensor::profile::operation("P803"));
        if growth { ptl_tensor::profile::effect("P803", self.len() * std::mem::size_of::<Value>()); }
        self.make_mut().push(v);
    }

    pub fn extend(&mut self, items: impl IntoIterator<Item = Value>) {
        self.make_mut().extend(items);
    }

    /// `xs.insert(i, v)`: Python clamps `i` into `0..=len`.
    pub fn insert(&mut self, i: i64, v: Value) {
        let len = self.len() as i64;
        let j = if i < 0 { (i + len).max(0) } else { i.min(len) };
        self.make_mut().insert(j as usize, v);
    }

    /// `xs.pop()` / `xs.pop(i)`.
    pub fn pop(&mut self, i: Option<i64>) -> RtResult<Value> {
        if self.is_empty() {
            return Err(Fault::empty("pop from empty list"));
        }
        let i = i.unwrap_or(-1);
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("pop", i, self.len()))?;
        Ok(self.make_mut().remove(j))
    }

    /// `xs.index(v)` (R211 when absent).
    pub fn index_of(&self, v: &Value) -> RtResult<usize> {
        self.0.iter().position(|x| x.py_eq(v)).ok_or_else(|| Fault::not_in_list("list"))
    }

    /// `xs.remove(v)`: removes the first equal item (R211 when absent).
    pub fn remove(&mut self, v: &Value) -> RtResult<()> {
        let j = self.index_of(v)?;
        self.make_mut().remove(j);
        Ok(())
    }

    pub fn count(&self, v: &Value) -> usize {
        self.0.iter().filter(|x| x.py_eq(v)).count()
    }

    pub fn contains(&self, v: &Value) -> bool {
        self.0.iter().any(|x| x.py_eq(v))
    }

    pub fn reverse(&mut self) {
        self.make_mut().reverse();
    }

    pub fn clear(&mut self) {
        if self.is_unique() {
            self.make_mut().clear();
        } else {
            *self = List::new();
        }
    }

    /// `xs + ys`.
    pub fn concat(&self, other: &List) -> List {
        let _profile_timer = ptl_tensor::profile::operation("P803");
        ptl_tensor::profile::effect("P803", (self.len() + other.len()) * std::mem::size_of::<Value>());
        let mut v = Vec::with_capacity(self.len() + other.len());
        v.extend_from_slice(&self.0);
        v.extend_from_slice(&other.0);
        List::from_vec(v)
    }

    /// `xs * n`.
    pub fn repeat(&self, n: i64) -> RtResult<List> {
        Ok(List::from_vec(repeat_items(&self.0, n)?))
    }

    /// `xs.sort()` with Python's `<` (stable). R206 when two items cannot be compared.
    pub fn sort(&mut self, reverse: bool) -> RtResult<()> {
        self.sort_by(reverse, |a, b| a.py_cmp(b))
    }

    /// `xs.sort(key=...)`: the caller computes `keys[i]` for `self[i]` (Python calls `key` once
    /// per item, in order), then the list is sorted by the keys (stable).
    pub fn sort_by_keys(&mut self, keys: Vec<Value>, reverse: bool) -> RtResult<()> {
        assert_eq!(keys.len(), self.len(), "one key per item");
        let mut pairs: Vec<(Value, Value)> = keys.into_iter().zip(self.0.iter().cloned()).collect();
        stable_sort(&mut pairs, |a, b| a.0.py_cmp(&b.0), reverse)?;
        *self.make_mut() = pairs.into_iter().map(|p| p.1).collect();
        Ok(())
    }

    /// Stable sort with a fallible comparison; the first error stops the sort and the list is
    /// left unchanged.
    pub fn sort_by(&mut self, reverse: bool, cmp: impl FnMut(&Value, &Value) -> RtResult<Ordering>) -> RtResult<()> {
        if self.len() < 2 {
            return Ok(());
        }
        let mut v: Vec<Value> = self.0.as_ref().clone();
        stable_sort(&mut v, cmp, reverse)?;
        *self.make_mut() = v;
        Ok(())
    }
}

/// Stable merge sort with a fallible comparison. `reverse` keeps equal items in their original
/// order, like Python's `sort(reverse=True)`.
pub fn stable_sort<T: Clone>(v: &mut Vec<T>, mut cmp: impl FnMut(&T, &T) -> RtResult<Ordering>, reverse: bool) -> RtResult<()> {
    let n = v.len();
    if n < 2 {
        return Ok(());
    }
    // `before(a, b)`: must `b` be placed before `a`? (strictly, so equal items keep their order)
    let mut before = |a: &T, b: &T| -> RtResult<bool> {
        let o = cmp(b, a)?;
        Ok(if reverse { o == Ordering::Greater } else { o == Ordering::Less })
    };
    // Insertion sort small runs, then merge bottom-up.
    const RUN: usize = 16;
    for lo in (0..n).step_by(RUN) {
        let hi = (lo + RUN).min(n);
        for i in lo + 1..hi {
            let mut j = i;
            while j > lo && before(&v[j - 1], &v[j])? {
                v.swap(j - 1, j);
                j -= 1;
            }
        }
    }
    let mut width = RUN;
    let mut buf: Vec<T> = Vec::with_capacity(n);
    while width < n {
        buf.clear();
        let mut lo = 0;
        while lo < n {
            let mid = (lo + width).min(n);
            let hi = (lo + 2 * width).min(n);
            let (mut i, mut j) = (lo, mid);
            while i < mid && j < hi {
                if before(&v[i], &v[j])? {
                    buf.push(v[j].clone());
                    j += 1;
                } else {
                    buf.push(v[i].clone());
                    i += 1;
                }
            }
            buf.extend_from_slice(&v[i..mid]);
            buf.extend_from_slice(&v[j..hi]);
            lo = hi;
        }
        std::mem::swap(v, &mut buf);
        width *= 2;
    }
    Ok(())
}

/// Nested items are dropped from a work list, never by recursion (see `nest`).
impl Drop for List {
    fn drop(&mut self) {
        if let Some(items) = Rc::get_mut(&mut self.0) {
            if items.iter().any(owns_values) {
                drop_all(std::mem::take(items));
            }
        }
    }
}

impl PartialEq for List {
    fn eq(&self, other: &List) -> bool {
        List::ptr_eq(self, other) || seq_eq(&self.0, &other.0)
    }
}

impl List {
    /// Lexicographic order (Python `<` on lists).
    pub fn py_cmp(&self, other: &List) -> RtResult<Ordering> {
        let _level = crate::nest::level()?;
        seq_cmp(&self.0, &other.0)
    }
}

impl FromIterator<Value> for List {
    fn from_iter<I: IntoIterator<Item = Value>>(iter: I) -> List {
        List::from_vec(iter.into_iter().collect())
    }
}

impl std::fmt::Debug for List {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.0.iter()).finish()
    }
}

// ---------------------------------------------------------------------------------------------
// tuple

/// An immutable sequence. Hashable when every item is.
#[derive(Clone, Default)]
pub struct Tuple(Rc<Vec<Value>>);

impl Tuple {
    pub fn new(v: Vec<Value>) -> Tuple {
        Tuple(Rc::new(v))
    }

    pub fn empty() -> Tuple {
        Tuple::new(Vec::new())
    }

    pub fn as_slice(&self) -> &[Value] {
        &self.0
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn iter(&self) -> std::slice::Iter<'_, Value> {
        self.0.iter()
    }

    pub fn ptr_eq(a: &Tuple, b: &Tuple) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    pub fn get(&self, i: i64) -> RtResult<&Value> {
        ptl_tensor::profile::effect("P804", 0);
        norm_index(i, self.len()).map(|j| &self.0[j]).ok_or_else(|| Fault::index("tuple", i, self.len()))
    }

    pub fn slice(&self, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<Tuple> {
        let ix = slice_indices(self.len(), start, stop, step)?;
        if ix.step == 1 && ix.count == self.len() {
            return Ok(self.clone());
        }
        Ok(Tuple::new(ix.iter().map(|k| self.0[k].clone()).collect()))
    }

    pub fn concat(&self, other: &Tuple) -> Tuple {
        let mut v = Vec::with_capacity(self.len() + other.len());
        v.extend_from_slice(&self.0);
        v.extend_from_slice(&other.0);
        Tuple::new(v)
    }

    pub fn repeat(&self, n: i64) -> RtResult<Tuple> {
        Ok(Tuple::new(repeat_items(&self.0, n)?))
    }

    pub fn index_of(&self, v: &Value) -> RtResult<usize> {
        self.0.iter().position(|x| x.py_eq(v)).ok_or_else(|| Fault::not_in_list("tuple"))
    }

    pub fn count(&self, v: &Value) -> usize {
        self.0.iter().filter(|x| x.py_eq(v)).count()
    }

    pub fn contains(&self, v: &Value) -> bool {
        self.0.iter().any(|x| x.py_eq(v))
    }

    pub fn py_cmp(&self, other: &Tuple) -> RtResult<Ordering> {
        let _level = crate::nest::level()?;
        seq_cmp(&self.0, &other.0)
    }

    pub fn py_hash(&self) -> RtResult<i64> {
        let _level = crate::nest::level()?;
        let hashes = self.0.iter().map(|v| v.py_hash()).collect::<RtResult<Vec<i64>>>()?;
        Ok(crate::hash::tuple(hashes.into_iter()))
    }
}

impl Tuple {
    /// Move the items to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(items) = Rc::get_mut(&mut self.0) {
            // Flat items drop with their vector (no recursion): only containers go on the list.
            if items.iter().any(owns_values) {
                out.append(items);
            }
        }
    }
}

impl Drop for Tuple {
    fn drop(&mut self) {
        if let Some(items) = Rc::get_mut(&mut self.0) {
            if items.iter().any(owns_values) {
                drop_all(std::mem::take(items));
            }
        }
    }
}

impl PartialEq for Tuple {
    fn eq(&self, other: &Tuple) -> bool {
        Tuple::ptr_eq(self, other) || seq_eq(&self.0, &other.0)
    }
}

impl FromIterator<Value> for Tuple {
    fn from_iter<I: IntoIterator<Item = Value>>(iter: I) -> Tuple {
        Tuple::new(iter.into_iter().collect())
    }
}

impl std::fmt::Debug for Tuple {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut t = f.debug_tuple("");
        for v in self.0.iter() {
            t.field(v);
        }
        t.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(v: &[i64]) -> List {
        v.iter().map(|&i| Value::Int(i)).collect()
    }

    fn as_ints(l: &List) -> Vec<i64> {
        l.iter().map(|v| if let Value::Int(i) = v { *i } else { panic!() }).collect()
    }

    #[test]
    fn slice_indices_match_python() {
        // (len, start, stop, step) -> python list(range(len))[start:stop:step]
        let r = |len, a, b, c| -> Vec<usize> { slice_indices(len, a, b, c).unwrap().iter().collect() };
        assert_eq!(r(5, None, None, Some(-1)), vec![4, 3, 2, 1, 0]);
        assert_eq!(r(5, Some(-100), Some(100), None), vec![0, 1, 2, 3, 4]);
        assert_eq!(r(5, Some(3), Some(-100), Some(-1)), vec![3, 2, 1, 0]);
        assert_eq!(r(5, Some(100), None, Some(-2)), vec![4, 2, 0]);
        assert_eq!(r(5, Some(1), Some(1), None), Vec::<usize>::new());
        assert_eq!(r(0, None, None, Some(-1)), Vec::<usize>::new());
        assert_eq!(r(10, Some(1), None, Some(i64::MIN)), vec![1]);
    }

    #[test]
    fn slice_assignment_and_delete() {
        let mut l = ints(&[0, 1, 2, 3, 4, 5]);
        l.set_slice(Some(1), Some(3), None, vec![Value::Int(9); 4]).unwrap();
        assert_eq!(as_ints(&l), vec![0, 9, 9, 9, 9, 3, 4, 5]);
        l.set_slice(Some(5), Some(2), None, vec![Value::Int(7)]).unwrap();
        assert_eq!(as_ints(&l), vec![0, 9, 9, 9, 9, 7, 3, 4, 5]);
        l.set_slice(None, None, Some(4), vec![Value::Int(1), Value::Int(2), Value::Int(3)]).unwrap();
        assert_eq!(as_ints(&l), vec![1, 9, 9, 9, 2, 7, 3, 4, 3]);
        assert!(l.set_slice(None, None, Some(2), vec![]).is_err());
        l.del_slice(None, None, Some(-3)).unwrap();
        assert_eq!(as_ints(&l), vec![1, 9, 9, 2, 3, 4]);
        l.insert(-100, Value::Int(0));
        l.insert(100, Value::Int(8));
        assert_eq!(as_ints(&l), vec![0, 1, 9, 9, 2, 3, 4, 8]);
    }

    #[test]
    fn sort_is_stable_and_reverse_keeps_order_of_equals() {
        let mut l: List = vec![Value::Int(1), Value::Float(1.0), Value::Bool(true), Value::Int(0)].into_iter().collect();
        l.sort(false).unwrap();
        assert!(matches!(l.as_slice(), [Value::Int(0), Value::Int(1), Value::Float(_), Value::Bool(true)]));
        l.sort(true).unwrap();
        assert!(matches!(l.as_slice(), [Value::Int(1), Value::Float(_), Value::Bool(true), Value::Int(0)]));
        let mut bad: List = vec![Value::Int(1), Value::str("a")].into_iter().collect();
        assert_eq!(bad.sort(false).unwrap_err().code, "R206");
    }
}
