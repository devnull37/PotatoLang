//! `list` and `tuple` (DESIGN-YUKON §2.6), and Python slice arithmetic.
//!
//! Both are reference-counted vectors with copy-on-write: `clone` is O(1) and shares storage;
//! the first write to a shared list copies it (`Rc::make_mut`), so a write never changes
//! another value. A list that nobody else holds is updated in place.
//!
//! `List` stores homogeneous `int` and `float` lists unboxed (`Vec<i64>` / `Vec<f64>` — 8 bytes
//! per item instead of 16 bytes) and promotes transparently to `Vec<Value>` on heterogeneous
//! writes. Exact Python equality (`1 == 1.0 == True`), ordering, COW semantics, and `Value` = 16B
//! are preserved.

use std::cell::OnceCell;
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
pub fn slice_indices(
    len: usize,
    start: Option<i64>,
    stop: Option<i64>,
    step: Option<i64>,
) -> RtResult<SliceIdx> {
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
        if stop < start {
            ((start - stop - 1) / (-step) + 1) as usize
        } else {
            0
        }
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
    if j >= 0 && (j as u64) < len as u64 {
        Some(j as usize)
    } else {
        None
    }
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

fn repeat_prim<T: Copy>(items: &[T], n: i64) -> RtResult<Vec<T>> {
    if n <= 0 || items.is_empty() {
        return Ok(Vec::new());
    }
    let total = items
        .len()
        .checked_mul(n as usize)
        .filter(|&t| t <= isize::MAX as usize / std::mem::size_of::<T>())
        .ok_or_else(|| Fault::out_of_range("repeated sequence is too long"))?;
    crate::sandbox::reserve(total * std::mem::size_of::<T>())?;
    if items.len() == 1 {
        return Ok(vec![items[0]; total]);
    }
    let mut out = Vec::with_capacity(total);
    for _ in 0..n {
        out.extend_from_slice(items);
    }
    Ok(out)
}

// ---------------------------------------------------------------------------------------------
// list

#[derive(Clone, Default)]
enum ListData {
    #[default]
    Empty,
    Ints(Vec<i64>),
    Floats(Vec<f64>),
    Values(Vec<Value>),
}

impl ListData {
    #[inline]
    fn len(&self) -> usize {
        match self {
            ListData::Empty => 0,
            ListData::Ints(v) => v.len(),
            ListData::Floats(v) => v.len(),
            ListData::Values(v) => v.len(),
        }
    }

    #[inline]
    fn capacity(&self) -> usize {
        match self {
            ListData::Empty => 0,
            ListData::Ints(v) => v.capacity(),
            ListData::Floats(v) => v.capacity(),
            ListData::Values(v) => v.capacity(),
        }
    }

    #[inline]
    fn elem_size(&self) -> usize {
        match self {
            ListData::Empty => 0,
            ListData::Ints(_) => std::mem::size_of::<i64>(),
            ListData::Floats(_) => std::mem::size_of::<f64>(),
            ListData::Values(_) => std::mem::size_of::<Value>(),
        }
    }

    fn promote_to_values(&mut self) -> &mut Vec<Value> {
        match self {
            ListData::Values(v) => v,
            ListData::Empty => {
                *self = ListData::Values(Vec::new());
                match self {
                    ListData::Values(v) => v,
                    _ => unreachable!(),
                }
            }
            ListData::Ints(xs) => {
                let mut v = Vec::with_capacity(xs.len() + 1);
                for &n in xs.iter() {
                    v.push(Value::Int(n));
                }
                *self = ListData::Values(v);
                match self {
                    ListData::Values(v) => v,
                    _ => unreachable!(),
                }
            }
            ListData::Floats(xs) => {
                let mut v = Vec::with_capacity(xs.len() + 1);
                for &f in xs.iter() {
                    v.push(Value::Float(f));
                }
                *self = ListData::Values(v);
                match self {
                    ListData::Values(v) => v,
                    _ => unreachable!(),
                }
            }
        }
    }

    #[inline]
    fn to_values_vec(&self) -> Vec<Value> {
        match self {
            ListData::Empty => Vec::new(),
            ListData::Ints(xs) => xs.iter().map(|&n| Value::Int(n)).collect(),
            ListData::Floats(xs) => xs.iter().map(|&f| Value::Float(f)).collect(),
            ListData::Values(v) => v.clone(),
        }
    }

    #[inline]
    fn into_values_vec(self) -> Vec<Value> {
        match self {
            ListData::Empty => Vec::new(),
            ListData::Ints(xs) => xs.into_iter().map(Value::Int).collect(),
            ListData::Floats(xs) => xs.into_iter().map(Value::Float).collect(),
            ListData::Values(v) => v,
        }
    }
}

#[derive(Default)]
struct ListInner {
    data: ListData,
    /// Lazy boxed view populated only when legacy callers request `&[Value]` on an `Ints`/`Floats` list.
    boxed: OnceCell<Box<[Value]>>,
}

impl Clone for ListInner {
    fn clone(&self) -> Self {
        ListInner {
            data: self.data.clone(),
            boxed: OnceCell::new(),
        }
    }
}

#[derive(Clone, Default)]
pub struct List(Rc<ListInner>);

const _: () = assert!(std::mem::size_of::<List>() == std::mem::size_of::<usize>());

impl List {
    #[inline]
    pub fn new() -> List {
        List(Rc::new(ListInner::default()))
    }

    #[inline]
    pub fn from_ints(v: Vec<i64>) -> List {
        let data = if v.is_empty() {
            ListData::Empty
        } else {
            ListData::Ints(v)
        };
        List(Rc::new(ListInner {
            data,
            boxed: OnceCell::new(),
        }))
    }

    #[inline]
    pub fn from_floats(v: Vec<f64>) -> List {
        let data = if v.is_empty() {
            ListData::Empty
        } else {
            ListData::Floats(v)
        };
        List(Rc::new(ListInner {
            data,
            boxed: OnceCell::new(),
        }))
    }

    pub fn from_vec(v: Vec<Value>) -> List {
        let data = match v.first() {
            None => ListData::Empty,
            Some(Value::Int(_)) if v.iter().all(|x| matches!(x, Value::Int(_))) => {
                let mut ints = Vec::with_capacity(v.len());
                for x in v {
                    if let Value::Int(n) = x {
                        ints.push(n);
                    }
                }
                ListData::Ints(ints)
            }
            Some(Value::Float(_)) if v.iter().all(|x| matches!(x, Value::Float(_))) => {
                let mut floats = Vec::with_capacity(v.len());
                for x in v {
                    if let Value::Float(f) = x {
                        floats.push(f);
                    }
                }
                ListData::Floats(floats)
            }
            _ => ListData::Values(v),
        };
        List(Rc::new(ListInner {
            data,
            boxed: OnceCell::new(),
        }))
    }

    /// True if storage holds only unboxed scalars (`Empty`, `Ints`, or `Floats`) and therefore
    /// cannot contain any nested container, tensor, or non-finite value.
    #[inline]
    pub fn is_primitive(&self) -> bool {
        !matches!(self.0.data, ListData::Values(_))
    }

    /// Unboxed `i64` slice when stored as `Ints` (or empty slice for `Empty`).
    #[inline]
    pub fn as_ints(&self) -> Option<&[i64]> {
        match &self.0.data {
            ListData::Empty => Some(&[]),
            ListData::Ints(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    /// Unboxed `f64` slice when stored as `Floats` (or empty slice for `Empty`).
    #[inline]
    pub fn as_floats(&self) -> Option<&[f64]> {
        match &self.0.data {
            ListData::Empty => Some(&[]),
            ListData::Floats(v) => Some(v.as_slice()),
            _ => None,
        }
    }

    /// Stable identity address of this list's storage (without forcing materialization).
    #[inline]
    pub fn storage_ptr(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }

    /// Borrow as `&[Value]`. Zero-cost for `Values`/`Empty`; lazily caches a boxed view for `Ints`/`Floats`.
    #[inline]
    pub fn as_slice(&self) -> &[Value] {
        match &self.0.data {
            ListData::Empty => &[],
            ListData::Values(v) => v.as_slice(),
            ListData::Ints(xs) => self
                .0
                .boxed
                .get_or_init(|| xs.iter().map(|&n| Value::Int(n)).collect()),
            ListData::Floats(xs) => self
                .0
                .boxed
                .get_or_init(|| xs.iter().map(|&f| Value::Float(f)).collect()),
        }
    }

    #[inline]
    fn data_mut(&mut self) -> &mut ListData {
        if ptl_tensor::profile::enabled() && !self.is_unique() {
            let _timer = ptl_tensor::profile::operation("P801");
            ptl_tensor::profile::effect("P801", self.len() * self.0.data.elem_size());
        }
        let inner = Rc::make_mut(&mut self.0);
        inner.boxed.take();
        &mut inner.data
    }

    /// Write access as `&mut Vec<Value>`; promotes primitive storage and copies if shared.
    pub fn make_mut(&mut self) -> &mut Vec<Value> {
        self.data_mut().promote_to_values()
    }

    /// The vector of `Value`s, without a copy when this value is the only owner of `Values`.
    pub fn into_vec(mut self) -> Vec<Value> {
        match Rc::get_mut(&mut self.0) {
            Some(inner) => {
                inner.boxed.take();
                std::mem::take(&mut inner.data).into_values_vec()
            }
            None => self.0.data.to_values_vec(),
        }
    }

    /// Move the items to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(inner) = Rc::get_mut(&mut self.0) {
            inner.boxed.take();
            if let ListData::Values(items) = &mut inner.data {
                if items.iter().any(owns_values) {
                    out.append(items);
                }
            }
        }
    }

    #[inline]
    pub fn ptr_eq(a: &List, b: &List) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    /// True if no other value shares the storage (a write happens in place).
    #[inline]
    pub fn is_unique(&self) -> bool {
        Rc::strong_count(&self.0) == 1
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.0.data.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    pub fn iter(&self) -> std::slice::Iter<'_, Value> {
        self.as_slice().iter()
    }

    /// `xs[i]` returning `&Value` (for legacy callers; prefer [`List::get_value`] on hot paths).
    #[inline]
    pub fn get(&self, i: i64) -> RtResult<&Value> {
        if ptl_tensor::profile::enabled() {
            ptl_tensor::profile::effect("P804", 0);
        }
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("list", i, self.len()))?;
        Ok(&self.as_slice()[j])
    }

    /// `xs[i]` returning an owned `Value` without materializing primitive storage.
    #[inline]
    pub fn get_value(&self, i: i64) -> RtResult<Value> {
        if ptl_tensor::profile::enabled() {
            ptl_tensor::profile::effect("P804", 0);
        }
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("list", i, self.len()))?;
        Ok(self.get_unchecked_val(j))
    }

    #[inline]
    pub(crate) fn get_unchecked_val(&self, j: usize) -> Value {
        match &self.0.data {
            ListData::Empty => unreachable!(),
            ListData::Ints(v) => Value::Int(v[j]),
            ListData::Floats(v) => Value::Float(v[j]),
            ListData::Values(v) => v[j].clone(),
        }
    }

    /// Fast unboxed `int` read when stored as `Ints` and `i` is in bounds.
    #[inline]
    pub fn get_int(&self, i: i64) -> Option<i64> {
        let ListData::Ints(v) = &self.0.data else { return None };
        let j = norm_index(i, v.len())?;
        Some(v[j])
    }

    /// Fast unboxed `float` read when stored as `Floats` and `i` is in bounds.
    #[inline]
    pub fn get_float(&self, i: i64) -> Option<f64> {
        let ListData::Floats(v) = &self.0.data else { return None };
        let j = norm_index(i, v.len())?;
        Some(v[j])
    }

    /// Fast unboxed `xs[i] = v` for an `i64`.
    #[inline]
    pub fn set_int(&mut self, i: i64, v: i64) -> RtResult<()> {
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("list", i, self.len()))?;
        match self.data_mut() {
            ListData::Ints(xs) => xs[j] = v,
            other => other.promote_to_values()[j] = Value::Int(v),
        }
        Ok(())
    }

    /// Fast unboxed `xs[i] = v` for an `f64`.
    #[inline]
    pub fn set_float(&mut self, i: i64, v: f64) -> RtResult<()> {
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("list", i, self.len()))?;
        match self.data_mut() {
            ListData::Floats(xs) => xs[j] = v,
            other => other.promote_to_values()[j] = Value::Float(v),
        }
        Ok(())
    }

    /// `xs[i] = v`.
    #[inline]
    pub fn set(&mut self, i: i64, v: Value) -> RtResult<()> {
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("list", i, self.len()))?;
        match (self.data_mut(), v) {
            (ListData::Ints(xs), Value::Int(n)) => xs[j] = n,
            (ListData::Floats(xs), Value::Float(f)) => xs[j] = f,
            (other, val) => other.promote_to_values()[j] = val,
        }
        Ok(())
    }

    /// Swap two elements in place without promoting primitive storage.
    #[inline]
    pub fn swap(&mut self, a: usize, b: usize) {
        match self.data_mut() {
            ListData::Empty => {}
            ListData::Ints(v) => v.swap(a, b),
            ListData::Floats(v) => v.swap(a, b),
            ListData::Values(v) => v.swap(a, b),
        }
    }

    /// `xs[a:b:c]`.
    pub fn slice(&self, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<List> {
        let ix = slice_indices(self.len(), start, stop, step)?;
        if ix.step == 1 && ix.count == self.len() {
            return Ok(self.clone());
        }
        if ix.count == 0 {
            return Ok(List::new());
        }
        Ok(match &self.0.data {
            ListData::Empty => List::new(),
            ListData::Ints(v) => {
                if ix.step == 1 {
                    let s = ix.start as usize;
                    List::from_ints(v[s..s + ix.count].to_vec())
                } else {
                    List::from_ints(ix.iter().map(|k| v[k]).collect())
                }
            }
            ListData::Floats(v) => {
                if ix.step == 1 {
                    let s = ix.start as usize;
                    List::from_floats(v[s..s + ix.count].to_vec())
                } else {
                    List::from_floats(ix.iter().map(|k| v[k]).collect())
                }
            }
            ListData::Values(v) => List::from_vec(ix.iter().map(|k| v[k].clone()).collect()),
        })
    }

    /// `xs[a:b:c] = items`. With step 1 the lengths may differ; otherwise they must match.
    pub fn set_slice(
        &mut self,
        start: Option<i64>,
        stop: Option<i64>,
        step: Option<i64>,
        items: Vec<Value>,
    ) -> RtResult<()> {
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
        match self.data_mut() {
            ListData::Empty => unreachable!(),
            ListData::Ints(v) => {
                v.remove(j);
            }
            ListData::Floats(v) => {
                v.remove(j);
            }
            ListData::Values(v) => {
                v.remove(j);
            }
        }
        Ok(())
    }

    /// `del xs[a:b:c]`.
    pub fn del_slice(
        &mut self,
        start: Option<i64>,
        stop: Option<i64>,
        step: Option<i64>,
    ) -> RtResult<()> {
        let ix = slice_indices(self.len(), start, stop, step)?;
        if ix.count == 0 {
            return Ok(());
        }
        let mut drop_mask = vec![false; self.len()];
        for k in ix.iter() {
            drop_mask[k] = true;
        }
        let mut k = 0;
        match self.data_mut() {
            ListData::Empty => {}
            ListData::Ints(v) => v.retain(|_| {
                k += 1;
                !drop_mask[k - 1]
            }),
            ListData::Floats(v) => v.retain(|_| {
                k += 1;
                !drop_mask[k - 1]
            }),
            ListData::Values(v) => v.retain(|_| {
                k += 1;
                !drop_mask[k - 1]
            }),
        }
        Ok(())
    }

    /// Fast unboxed `xs.append(n)` for an `i64`.
    #[inline]
    pub fn push_int(&mut self, n: i64) {
        if ptl_tensor::profile::enabled()
            && self.len() > 0
            && self.len() == self.0.data.capacity()
        {
            let _timer = ptl_tensor::profile::operation("P803");
            ptl_tensor::profile::effect("P803", self.len() * self.0.data.elem_size());
        }
        match self.data_mut() {
            ListData::Empty => *self.data_mut() = ListData::Ints(vec![n]),
            ListData::Ints(v) => v.push(n),
            other => other.promote_to_values().push(Value::Int(n)),
        }
    }

    /// Fast unboxed `xs.append(f)` for an `f64`.
    #[inline]
    pub fn push_float(&mut self, f: f64) {
        if ptl_tensor::profile::enabled()
            && self.len() > 0
            && self.len() == self.0.data.capacity()
        {
            let _timer = ptl_tensor::profile::operation("P803");
            ptl_tensor::profile::effect("P803", self.len() * self.0.data.elem_size());
        }
        match self.data_mut() {
            ListData::Empty => *self.data_mut() = ListData::Floats(vec![f]),
            ListData::Floats(v) => v.push(f),
            other => other.promote_to_values().push(Value::Float(f)),
        }
    }

    #[inline]
    pub fn append(&mut self, v: Value) {
        if ptl_tensor::profile::enabled()
            && self.len() > 0
            && self.len() == self.0.data.capacity()
        {
            let _timer = ptl_tensor::profile::operation("P803");
            ptl_tensor::profile::effect("P803", self.len() * self.0.data.elem_size());
        }
        let data = self.data_mut();
        match (data, v) {
            (d @ ListData::Empty, Value::Int(n)) => *d = ListData::Ints(vec![n]),
            (d @ ListData::Empty, Value::Float(f)) => *d = ListData::Floats(vec![f]),
            (d @ ListData::Empty, val) => *d = ListData::Values(vec![val]),
            (ListData::Ints(xs), Value::Int(n)) => xs.push(n),
            (ListData::Floats(xs), Value::Float(f)) => xs.push(f),
            (d, val) => d.promote_to_values().push(val),
        }
    }

    pub fn extend(&mut self, items: impl IntoIterator<Item = Value>) {
        for v in items {
            self.append(v);
        }
    }

    /// `xs.insert(i, v)`: Python clamps `i` into `0..=len`.
    pub fn insert(&mut self, i: i64, v: Value) {
        let len = self.len() as i64;
        let j = if i < 0 { (i + len).max(0) } else { i.min(len) } as usize;
        let data = self.data_mut();
        match (data, v) {
            (d @ ListData::Empty, Value::Int(n)) => *d = ListData::Ints(vec![n]),
            (d @ ListData::Empty, Value::Float(f)) => *d = ListData::Floats(vec![f]),
            (d @ ListData::Empty, val) => *d = ListData::Values(vec![val]),
            (ListData::Ints(xs), Value::Int(n)) => xs.insert(j, n),
            (ListData::Floats(xs), Value::Float(f)) => xs.insert(j, f),
            (d, val) => d.promote_to_values().insert(j, val),
        }
    }

    /// `xs.pop()` / `xs.pop(i)`.
    pub fn pop(&mut self, i: Option<i64>) -> RtResult<Value> {
        if self.is_empty() {
            return Err(Fault::empty("pop from empty list"));
        }
        let i = i.unwrap_or(-1);
        let j = norm_index(i, self.len()).ok_or_else(|| Fault::index("pop", i, self.len()))?;
        Ok(match self.data_mut() {
            ListData::Empty => unreachable!(),
            ListData::Ints(v) => Value::Int(if j == v.len() - 1 {
                v.pop().unwrap()
            } else {
                v.remove(j)
            }),
            ListData::Floats(v) => Value::Float(if j == v.len() - 1 {
                v.pop().unwrap()
            } else {
                v.remove(j)
            }),
            ListData::Values(v) => {
                if j == v.len() - 1 {
                    v.pop().unwrap()
                } else {
                    v.remove(j)
                }
            }
        })
    }

    /// `xs.index(v, start, stop)` without boxing primitive lists.
    pub fn index_in_range(
        &self,
        v: &Value,
        start: Option<i64>,
        stop: Option<i64>,
    ) -> RtResult<usize> {
        let ix = slice_indices(self.len(), start, stop, None)?;
        if ix.count == 0 {
            return Err(Fault::not_in_list("sequence"));
        }
        let lo = ix.start as usize;
        let hi = lo + ix.count;
        let found = match &self.0.data {
            ListData::Empty => None,
            ListData::Ints(xs) => match v {
                Value::Int(n) => xs[lo..hi].iter().position(|&x| x == *n).map(|p| lo + p),
                Value::Bool(b) => {
                    let n = i64::from(*b);
                    xs[lo..hi].iter().position(|&x| x == n).map(|p| lo + p)
                }
                Value::Float(_) => xs[lo..hi]
                    .iter()
                    .position(|&x| Value::Int(x).py_eq(v))
                    .map(|p| lo + p),
                _ => None,
            },
            ListData::Floats(xs) => match v {
                Value::Float(f) => xs[lo..hi].iter().position(|&x| x == *f).map(|p| lo + p),
                Value::Int(_) | Value::Bool(_) => xs[lo..hi]
                    .iter()
                    .position(|&x| Value::Float(x).py_eq(v))
                    .map(|p| lo + p),
                _ => None,
            },
            ListData::Values(xs) => xs[lo..hi].iter().position(|x| x.py_eq(v)).map(|p| lo + p),
        };
        found.ok_or_else(|| Fault::not_in_list("sequence"))
    }

    /// `xs.index(v)` (R211 when absent).
    pub fn index_of(&self, v: &Value) -> RtResult<usize> {
        self.index_in_range(v, None, None)
            .map_err(|_| Fault::not_in_list("list"))
    }

    /// `xs.remove(v)`: removes the first equal item (R211 when absent).
    pub fn remove(&mut self, v: &Value) -> RtResult<()> {
        let j = self.index_of(v)?;
        self.del(j as i64)
    }

    pub fn count(&self, v: &Value) -> usize {
        match &self.0.data {
            ListData::Empty => 0,
            ListData::Ints(xs) => match v {
                Value::Int(n) => xs.iter().filter(|&&x| x == *n).count(),
                Value::Bool(b) => {
                    let n = i64::from(*b);
                    xs.iter().filter(|&&x| x == n).count()
                }
                Value::Float(_) => xs.iter().filter(|&&x| Value::Int(x).py_eq(v)).count(),
                _ => 0,
            },
            ListData::Floats(xs) => match v {
                Value::Float(f) => xs.iter().filter(|&&x| x == *f).count(),
                Value::Int(_) | Value::Bool(_) => {
                    xs.iter().filter(|&&x| Value::Float(x).py_eq(v)).count()
                }
                _ => 0,
            },
            ListData::Values(xs) => xs.iter().filter(|x| x.py_eq(v)).count(),
        }
    }

    pub fn contains(&self, v: &Value) -> bool {
        match &self.0.data {
            ListData::Empty => false,
            ListData::Ints(xs) => match v {
                Value::Int(n) => xs.contains(n),
                Value::Bool(b) => xs.contains(&i64::from(*b)),
                Value::Float(_) => xs.iter().any(|&x| Value::Int(x).py_eq(v)),
                _ => false,
            },
            ListData::Floats(xs) => match v {
                Value::Float(f) => xs.contains(f),
                Value::Int(_) | Value::Bool(_) => xs.iter().any(|&x| Value::Float(x).py_eq(v)),
                _ => false,
            },
            ListData::Values(xs) => xs.iter().any(|x| x.py_eq(v)),
        }
    }

    pub fn reverse(&mut self) {
        match self.data_mut() {
            ListData::Empty => {}
            ListData::Ints(v) => v.reverse(),
            ListData::Floats(v) => v.reverse(),
            ListData::Values(v) => v.reverse(),
        }
    }

    pub fn clear(&mut self) {
        if self.is_unique() {
            match self.data_mut() {
                ListData::Empty => {}
                ListData::Ints(v) => v.clear(),
                ListData::Floats(v) => v.clear(),
                ListData::Values(v) => v.clear(),
            }
        } else {
            *self = List::new();
        }
    }

    /// `xs + ys`.
    pub fn concat(&self, other: &List) -> List {
        if ptl_tensor::profile::enabled() {
            let _timer = ptl_tensor::profile::operation("P803");
            ptl_tensor::profile::effect(
                "P803",
                self.len() * self.0.data.elem_size() + other.len() * other.0.data.elem_size(),
            );
        }
        if self.is_empty() {
            return other.clone();
        }
        if other.is_empty() {
            return self.clone();
        }
        match (&self.0.data, &other.0.data) {
            (ListData::Ints(a), ListData::Ints(b)) => {
                let mut v = Vec::with_capacity(a.len() + b.len());
                v.extend_from_slice(a);
                v.extend_from_slice(b);
                List::from_ints(v)
            }
            (ListData::Floats(a), ListData::Floats(b)) => {
                let mut v = Vec::with_capacity(a.len() + b.len());
                v.extend_from_slice(a);
                v.extend_from_slice(b);
                List::from_floats(v)
            }
            _ => {
                let mut v = Vec::with_capacity(self.len() + other.len());
                v.extend_from_slice(self.as_slice());
                v.extend_from_slice(other.as_slice());
                List(Rc::new(ListInner {
                    data: ListData::Values(v),
                    boxed: OnceCell::new(),
                }))
            }
        }
    }

    /// `xs * n`.
    pub fn repeat(&self, n: i64) -> RtResult<List> {
        if n <= 0 || self.is_empty() {
            return Ok(List::new());
        }
        Ok(match &self.0.data {
            ListData::Empty => List::new(),
            ListData::Ints(v) => List::from_ints(repeat_prim(v, n)?),
            ListData::Floats(v) => List::from_floats(repeat_prim(v, n)?),
            ListData::Values(v) => List(Rc::new(ListInner {
                data: ListData::Values(repeat_items(v, n)?),
                boxed: OnceCell::new(),
            })),
        })
    }

    /// `xs.sort()` with Python's `<` (stable). R206 when two items cannot be compared.
    pub fn sort(&mut self, reverse: bool) -> RtResult<()> {
        if self.len() < 2 {
            return Ok(());
        }
        match &self.0.data {
            ListData::Empty => Ok(()),
            ListData::Ints(_) => {
                let ListData::Ints(v) = self.data_mut() else {
                    unreachable!()
                };
                if reverse {
                    v.sort_unstable_by(|a, b| b.cmp(a));
                } else {
                    v.sort_unstable();
                }
                Ok(())
            }
            ListData::Floats(_) => {
                let ListData::Floats(v) = self.data_mut() else {
                    unreachable!()
                };
                // Yukon floats are never NaN; `sort_by` is stable (preserving -0.0 vs +0.0 order).
                if reverse {
                    v.sort_by(|a, b| b.partial_cmp(a).unwrap_or(Ordering::Equal));
                } else {
                    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
                }
                Ok(())
            }
            ListData::Values(_) => self.sort_by(reverse, |a, b| a.py_cmp(b)),
        }
    }

    /// Return a new sorted `List` (single copy for `sorted(xs)` without `key=`).
    pub fn clone_sorted(&self, reverse: bool) -> RtResult<List> {
        match &self.0.data {
            ListData::Empty => Ok(List::new()),
            ListData::Ints(xs) => {
                let mut v = xs.clone();
                if v.len() >= 2 {
                    if reverse {
                        v.sort_unstable_by(|a, b| b.cmp(a));
                    } else {
                        v.sort_unstable();
                    }
                }
                Ok(List::from_ints(v))
            }
            ListData::Floats(xs) => {
                let mut v = xs.clone();
                if v.len() >= 2 {
                    if reverse {
                        v.sort_by(|a, b| b.partial_cmp(a).unwrap_or(Ordering::Equal));
                    } else {
                        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
                    }
                }
                Ok(List::from_floats(v))
            }
            ListData::Values(xs) => {
                let mut v = xs.clone();
                stable_sort(&mut v, |a, b| a.py_cmp(b), reverse)?;
                Ok(List(Rc::new(ListInner {
                    data: ListData::Values(v),
                    boxed: OnceCell::new(),
                })))
            }
        }
    }

    /// `xs.sort(key=...)`: the caller computes `keys[i]` for `self[i]` (Python calls `key` once
    /// per item, in order), then the list is sorted by the keys (stable).
    pub fn sort_by_keys(&mut self, keys: Vec<Value>, reverse: bool) -> RtResult<()> {
        assert_eq!(keys.len(), self.len(), "one key per item");
        let vals = self.0.data.to_values_vec();
        let mut pairs: Vec<(Value, Value)> = keys.into_iter().zip(vals).collect();
        stable_sort(&mut pairs, |a, b| a.0.py_cmp(&b.0), reverse)?;
        let sorted: Vec<Value> = pairs.into_iter().map(|p| p.1).collect();
        *self = List::from_vec(sorted);
        Ok(())
    }

    /// Stable sort with a fallible comparison; the first error stops the sort and the list is
    /// left unchanged.
    pub fn sort_by(
        &mut self,
        reverse: bool,
        cmp: impl FnMut(&Value, &Value) -> RtResult<Ordering>,
    ) -> RtResult<()> {
        if self.len() < 2 {
            return Ok(());
        }
        let mut v: Vec<Value> = self.0.data.to_values_vec();
        stable_sort(&mut v, cmp, reverse)?;
        *self = List::from_vec(v);
        Ok(())
    }

    /// Fast equality helper for `Value::py_eq` (`eq_step`) that avoids materializing primitive lists.
    pub(crate) fn queue_eq<'a>(
        &'a self,
        other: &'a List,
        pending: &mut Vec<(&'a Value, &'a Value)>,
    ) -> bool {
        if List::ptr_eq(self, other) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        match (&self.0.data, &other.0.data) {
            (ListData::Empty, ListData::Empty) => true,
            (ListData::Ints(a), ListData::Ints(b)) => a == b,
            (ListData::Floats(a), ListData::Floats(b)) => a == b,
            (ListData::Ints(a), ListData::Floats(b)) => {
                a.iter().zip(b).all(|(&x, &y)| Value::Int(x).py_eq(&Value::Float(y)))
            }
            (ListData::Floats(a), ListData::Ints(b)) => {
                a.iter().zip(b).all(|(&x, &y)| Value::Float(x).py_eq(&Value::Int(y)))
            }
            (ListData::Ints(a), ListData::Values(b)) => {
                a.iter().zip(b).all(|(&x, y)| Value::Int(x).py_eq(y))
            }
            (ListData::Values(a), ListData::Ints(b)) => {
                a.iter().zip(b).all(|(x, &y)| x.py_eq(&Value::Int(y)))
            }
            (ListData::Floats(a), ListData::Values(b)) => {
                a.iter().zip(b).all(|(&x, y)| Value::Float(x).py_eq(y))
            }
            (ListData::Values(a), ListData::Floats(b)) => {
                a.iter().zip(b).all(|(x, &y)| x.py_eq(&Value::Float(y)))
            }
            (ListData::Values(a), ListData::Values(b)) => crate::value::queue_seq_pub(a, b, pending),
            _ => unreachable!(),
        }
    }
}

/// Stable merge sort with a fallible comparison. `reverse` keeps equal items in their original
/// order, like Python's `sort(reverse=True)`.
pub fn stable_sort<T: Clone>(
    v: &mut Vec<T>,
    mut cmp: impl FnMut(&T, &T) -> RtResult<Ordering>,
    reverse: bool,
) -> RtResult<()> {
    let n = v.len();
    if n < 2 {
        return Ok(());
    }
    let mut before = |a: &T, b: &T| -> RtResult<bool> {
        let o = cmp(b, a)?;
        Ok(if reverse {
            o == Ordering::Greater
        } else {
            o == Ordering::Less
        })
    };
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
        if let Some(inner) = Rc::get_mut(&mut self.0) {
            if let ListData::Values(items) = &mut inner.data {
                if items.iter().any(owns_values) {
                    drop_all(std::mem::take(items));
                }
            }
        }
    }
}

impl PartialEq for List {
    fn eq(&self, other: &List) -> bool {
        if List::ptr_eq(self, other) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        match (&self.0.data, &other.0.data) {
            (ListData::Empty, ListData::Empty) => true,
            (ListData::Ints(a), ListData::Ints(b)) => a == b,
            (ListData::Floats(a), ListData::Floats(b)) => a == b,
            (ListData::Values(a), ListData::Values(b)) => seq_eq(a, b),
            _ => (0..self.len()).all(|i| self.get_unchecked_val(i).py_eq(&other.get_unchecked_val(i))),
        }
    }
}

impl List {
    /// Lexicographic order (Python `<` on lists).
    pub fn py_cmp(&self, other: &List) -> RtResult<Ordering> {
        let _level = crate::nest::level()?;
        match (&self.0.data, &other.0.data) {
            (ListData::Empty, ListData::Empty) => Ok(Ordering::Equal),
            (ListData::Ints(a), ListData::Ints(b)) => {
                crate::sandbox::charge(1)?;
                Ok(a.cmp(b))
            }
            (ListData::Floats(a), ListData::Floats(b)) => {
                crate::sandbox::charge(1)?;
                for (&x, &y) in a.iter().zip(b) {
                    if x != y {
                        return Ok(x.partial_cmp(&y).unwrap_or(Ordering::Equal));
                    }
                }
                Ok(a.len().cmp(&b.len()))
            }
            (ListData::Values(a), ListData::Values(b)) => seq_cmp(a, b),
            _ => {
                crate::sandbox::charge(1)?;
                let n = self.len().min(other.len());
                for i in 0..n {
                    let x = self.get_unchecked_val(i);
                    let y = other.get_unchecked_val(i);
                    if !x.py_eq(&y) {
                        if let Some(f) = crate::sandbox::tripped() {
                            return Err(f);
                        }
                        return x.py_cmp(&y);
                    }
                }
                Ok(self.len().cmp(&other.len()))
            }
        }
    }
}

impl FromIterator<Value> for List {
    fn from_iter<I: IntoIterator<Item = Value>>(iter: I) -> List {
        let mut list = List::new();
        list.extend(iter);
        list
    }
}

impl std::fmt::Debug for List {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut d = f.debug_list();
        match &self.0.data {
            ListData::Empty => {}
            ListData::Ints(v) => {
                for &n in v {
                    d.entry(&Value::Int(n));
                }
            }
            ListData::Floats(v) => {
                for &x in v {
                    d.entry(&Value::Float(x));
                }
            }
            ListData::Values(v) => {
                d.entries(v.iter());
            }
        }
        d.finish()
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

    #[inline]
    pub fn get(&self, i: i64) -> RtResult<&Value> {
        if ptl_tensor::profile::enabled() {
            ptl_tensor::profile::effect("P804", 0);
        }
        norm_index(i, self.len())
            .map(|j| &self.0[j])
            .ok_or_else(|| Fault::index("tuple", i, self.len()))
    }

    pub fn slice(
        &self,
        start: Option<i64>,
        stop: Option<i64>,
        step: Option<i64>,
    ) -> RtResult<Tuple> {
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
        self.0
            .iter()
            .position(|x| x.py_eq(v))
            .ok_or_else(|| Fault::not_in_list("tuple"))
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
        let hashes = self
            .0
            .iter()
            .map(|v| v.py_hash())
            .collect::<RtResult<Vec<i64>>>()?;
        Ok(crate::hash::tuple(hashes.into_iter()))
    }
}

impl Tuple {
    /// Move the items to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(items) = Rc::get_mut(&mut self.0) {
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
        List::from_ints(v.to_vec())
    }

    fn as_ints(l: &List) -> Vec<i64> {
        (0..l.len())
            .map(|i| match l.get_value(i as i64).unwrap() {
                Value::Int(x) => x,
                _ => panic!(),
            })
            .collect()
    }

    #[test]
    fn slice_indices_match_python() {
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
        l.set_slice(Some(1), Some(3), None, vec![Value::Int(9); 4])
            .unwrap();
        assert_eq!(as_ints(&l), vec![0, 9, 9, 9, 9, 3, 4, 5]);
        l.set_slice(Some(5), Some(2), None, vec![Value::Int(7)])
            .unwrap();
        assert_eq!(as_ints(&l), vec![0, 9, 9, 9, 9, 7, 3, 4, 5]);
        l.set_slice(
            None,
            None,
            Some(4),
            vec![Value::Int(1), Value::Int(2), Value::Int(3)],
        )
        .unwrap();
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
        let mut l: List = vec![
            Value::Int(1),
            Value::Float(1.0),
            Value::Bool(true),
            Value::Int(0),
        ]
        .into_iter()
        .collect();
        l.sort(false).unwrap();
        assert!(matches!(
            l.as_slice(),
            [Value::Int(0), Value::Int(1), Value::Float(_), Value::Bool(true)]
        ));
        l.sort(true).unwrap();
        assert!(matches!(
            l.as_slice(),
            [Value::Int(1), Value::Float(_), Value::Bool(true), Value::Int(0)]
        ));
        let mut bad: List = vec![Value::Int(1), Value::str("a")].into_iter().collect();
        assert_eq!(bad.sort(false).unwrap_err().code, "R206");
    }

    #[test]
    fn unboxed_ints_and_floats_cow_and_promotion() {
        // Empty -> Ints -> COW -> promote on mixed write
        let mut a = List::new();
        assert!(a.is_primitive());
        for i in 0..100 {
            a.append(Value::Int(100 - i));
        }
        assert!(a.as_ints().is_some());
        assert_eq!(a.get_int(0), Some(100));
        assert_eq!(a.get_int(-1), Some(1));
        assert!(a.contains(&Value::Bool(true))); // 1 == True
        assert!(a.contains(&Value::Float(50.0))); // 50 == 50.0
        assert!(!a.contains(&Value::str("50")));

        // COW clone keeps Ints unboxed and isolates mutations
        let b = a.clone();
        a.set_int(0, -5).unwrap();
        assert_eq!(a.get_int(0), Some(-5));
        assert_eq!(b.get_int(0), Some(100));
        assert!(a.as_ints().is_some());
        assert!(b.as_ints().is_some());

        // Fast clone_sorted preserves original and sorts unboxed
        let s = b.clone_sorted(false).unwrap();
        assert!(s.as_ints().is_some());
        assert_eq!(s.get_int(0), Some(1));
        assert_eq!(s.get_int(-1), Some(100));
        assert_eq!(b.get_int(0), Some(100));

        // Mixed write promotes transparently to Values while COW copy stays Ints
        let c = s.clone();
        let mut m = s;
        m.append(Value::str("hi"));
        assert!(m.as_ints().is_none());
        assert!(!m.is_primitive());
        assert!(c.as_ints().is_some());
        assert_eq!(m.len(), 101);
        assert_eq!(c.len(), 100);

        // Floats: -0.0 and +0.0 stability in sort
        let mut f = List::from_floats(vec![0.0, -0.0, -1.5, 2.5]);
        assert!(f.as_floats().is_some());
        assert_eq!(f, List::from_vec(vec![Value::Int(0), Value::Int(0), Value::Float(-1.5), Value::Float(2.5)]));
        f.sort(false).unwrap();
        let fl = f.as_floats().unwrap();
        assert_eq!(fl[0], -1.5);
        assert!(fl[1].is_sign_positive() && fl[1] == 0.0);
        assert!(fl[2].is_sign_negative() && fl[2] == 0.0);
        assert_eq!(fl[3], 2.5);

        // Bool is never coerced into Ints
        let mut bools = List::new();
        bools.append(Value::Int(1));
        bools.append(Value::Bool(true));
        assert!(bools.as_ints().is_none());
        assert!(matches!(bools.get_value(1).unwrap(), Value::Bool(true)));
    }
}
