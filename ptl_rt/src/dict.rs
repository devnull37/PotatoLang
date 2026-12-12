//! `dict[K, V]` (DESIGN-YUKON §2.6): insertion-ordered, copy-on-write.
//!
//! Single-word thin pointer (`NonNull<DictHeader>`, keeping `Value` = 16 bytes) to two layouts
//! backed by `crate::slab` for small dicts:
//! - `Compact`: CPython-style compact dict with an `entries` vector in insertion order and an
//!   open-addressing `indices` table. Deleted entries use `hash == HOLE` (`-1`, which CPython's
//!   hash functions never produce) so `Entry` avoids an `Option` tag (40 B vs 48 B). Small dicts
//!   (up to `SMALL = 8` entries) skip `indices` and scan `entries`.
//! - `Split`: single-allocation shape-shared dict for homogeneous records (CSV rows, JSON
//!   objects). `SplitNode` stores the shared `Rc<DictShape>` and its trailing `[Value]` inline
//!   in ONE allocation (halving alloc/free traffic and removing a pointer indirection on every
//!   lookup). Mutating an existing key stays `Split`; inserting a new key or deleting a key
//!   demotes seamlessly to `Compact` while preserving COW isolation.

use std::alloc::Layout;
use std::cell::{Cell, UnsafeCell};
use std::ptr::{self, NonNull};
use std::rc::Rc;

use crate::error::{Fault, RtResult};
use crate::hash::spread;
use crate::nest::{drop_all, owns_values};
use crate::slab;
use crate::string::Str;
use crate::value::Value;

const EMPTY: u32 = u32::MAX;
/// Tombstone hash for a removed `CompactDict` entry (a Python hash is never -1).
const HOLE: i64 = -1;
/// Dicts with at most this many entries (live or holes) have no index table: a linear scan of
/// a few entries beats probing, and saves an allocation per dict.
const SMALL: usize = 8;

/// Shared key layout for split-table dicts (CSV rows, JSON objects of identical shape).
#[derive(Debug)]
pub struct DictShape {
    keys: Box<[Str]>,
    hashes: Box<[i64]>,
    /// Open-addressing table into `keys` when `keys.len() > SMALL`; empty otherwise.
    indices: Box<[u32]>,
    /// Pre-boxed `Value::Str` keys so `iter()` / `keys()` / `entry_from()` return `&Value`.
    key_values: Box<[Value]>,
}

impl DictShape {
    /// Build a shared shape from pairwise-distinct `Str` keys.
    pub fn from_distinct_strs(keys: Vec<Str>) -> Rc<DictShape> {
        let n = keys.len();
        let mut hashes = Vec::with_capacity(n);
        let mut key_values = Vec::with_capacity(n);
        for k in &keys {
            hashes.push(k.py_hash());
            key_values.push(Value::Str(k.clone()));
        }
        debug_assert!(keys.iter().enumerate().all(|(i, a)| keys[..i].iter().all(|b| a != b)));
        let indices = if n > SMALL {
            let mut size = 8;
            while size * 3 < (n + 1) * 4 {
                size *= 2;
            }
            let size = size.max(8) * 2;
            let mut idx = vec![EMPTY; size];
            let mask = size - 1;
            for (ix, &h) in hashes.iter().enumerate() {
                let mut i = (spread(h) >> 32) as usize & mask;
                while idx[i] != EMPTY {
                    i = (i + 1) & mask;
                }
                idx[i] = ix as u32;
            }
            idx.into_boxed_slice()
        } else {
            Box::new([])
        };
        Rc::new(DictShape {
            keys: keys.into_boxed_slice(),
            hashes: hashes.into_boxed_slice(),
            indices,
            key_values: key_values.into_boxed_slice(),
        })
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    #[inline]
    pub fn keys(&self) -> &[Str] {
        &self.keys
    }

    #[inline]
    pub fn key_values(&self) -> &[Value] {
        &self.key_values
    }

    /// Find the slot of a `str` key in this shape.
    #[inline]
    pub fn find_str(&self, key: &Str) -> Option<usize> {
        if self.indices.is_empty() {
            if key.is_inline() {
                for (ix, k) in self.keys.iter().enumerate() {
                    if k == key {
                        return Some(ix);
                    }
                }
                return None;
            }
            for (ix, k) in self.keys.iter().enumerate() {
                if Str::ptr_eq(k, key) {
                    return Some(ix);
                }
            }
            let hash = key.py_hash();
            for (ix, (&h, k)) in self.hashes.iter().zip(self.keys.iter()).enumerate() {
                if h == hash && k == key {
                    return Some(ix);
                }
            }
            return None;
        }
        let hash = key.py_hash();
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = self.indices[i];
            if ix == EMPTY {
                return None;
            }
            let ix = ix as usize;
            if self.hashes[ix] == hash && self.keys[ix] == *key {
                return Some(ix);
            }
            i = (i + 1) & mask;
        }
    }

    #[inline]
    fn find(&self, key: &Value) -> Option<usize> {
        match key {
            Value::Str(k) => self.find_str(k),
            _ => None,
        }
    }
}

#[derive(Clone)]
struct Entry {
    hash: i64,
    key: Value,
    value: Value,
}

#[derive(Clone, Default)]
struct CompactDict {
    entries: Vec<Entry>,
    /// Power-of-two table of entry positions (`EMPTY` = free). Empty until > SMALL entries.
    indices: Vec<u32>,
    len: usize,
}

#[repr(C, align(8))]
struct DictHeader {
    rc: Cell<usize>,
    len: u32,
    is_split: bool,
}

#[repr(C, align(8))]
struct SplitNode {
    header: DictHeader,
    shape: Rc<DictShape>,
}

#[repr(C, align(8))]
struct CompactNode {
    header: DictHeader,
    inner: UnsafeCell<CompactDict>,
}

const DICT_ALIGN: usize = 8;
const SPLIT_VALUES_OFFSET: usize = std::mem::size_of::<SplitNode>();
const _: () = assert!(std::mem::align_of::<DictHeader>() <= DICT_ALIGN);
const _: () = assert!(std::mem::align_of::<SplitNode>() <= DICT_ALIGN);
const _: () = assert!(std::mem::align_of::<CompactNode>() <= DICT_ALIGN);
const _: () = assert!(SPLIT_VALUES_OFFSET % DICT_ALIGN == 0);
const _: () = assert!(std::mem::align_of::<Value>() <= DICT_ALIGN);

#[inline(always)]
fn split_layout(len: usize) -> Layout {
    let bytes = len
        .checked_mul(std::mem::size_of::<Value>())
        .and_then(|b| SPLIT_VALUES_OFFSET.checked_add(b))
        .expect("split dict allocation size overflow");
    Layout::from_size_align(bytes, DICT_ALIGN).expect("valid split dict layout")
}

#[inline(always)]
fn compact_layout() -> Layout {
    Layout::new::<CompactNode>()
}

#[inline(always)]
unsafe fn split_values_ptr(p: *mut SplitNode) -> *mut Value {
    unsafe { (p as *mut u8).add(SPLIT_VALUES_OFFSET) as *mut Value }
}

/// Thin single-word pointer to `SplitNode` or `CompactNode`.
#[repr(transparent)]
pub struct Dict(NonNull<DictHeader>);

const _: () = assert!(std::mem::size_of::<Dict>() == std::mem::size_of::<usize>());

impl Clone for Dict {
    #[inline]
    fn clone(&self) -> Dict {
        let h = unsafe { self.0.as_ref() };
        let rc = h.rc.get();
        if rc == usize::MAX {
            std::process::abort();
        }
        h.rc.set(rc + 1);
        Dict(self.0)
    }
}

impl Default for Dict {
    #[inline]
    fn default() -> Dict {
        Dict::from_compact(CompactDict::default())
    }
}

impl Drop for Dict {
    #[inline]
    fn drop(&mut self) {
        let h = unsafe { self.0.as_ref() };
        let rc = h.rc.get();
        if rc > 1 {
            h.rc.set(rc - 1);
            return;
        }
        unsafe { drop_dict_slow(self.0.as_ptr()) };
    }
}

#[cold]
#[inline(never)]
unsafe fn drop_dict_slow(ptr: *mut DictHeader) {
    if unsafe { (*ptr).is_split } {
        let split = ptr as *mut SplitNode;
        let len = unsafe { (*split).header.len as usize };
        let vals_ptr = unsafe { split_values_ptr(split) };
        let vals = unsafe { std::slice::from_raw_parts_mut(vals_ptr, len) };
        if vals.iter().any(owns_values) {
            let mut work = Vec::with_capacity(len);
            for v in vals.iter_mut() {
                if owns_values(v) {
                    work.push(std::mem::replace(v, Value::None));
                }
            }
            drop_all(work);
        }
        for i in 0..len {
            unsafe { ptr::drop_in_place(vals_ptr.add(i)) };
        }
        unsafe {
            ptr::drop_in_place(&mut (*split).shape);
            slab::dealloc(ptr as *mut u8, split_layout(len));
        }
    } else {
        let compact = ptr as *mut CompactNode;
        let inner = unsafe { &mut *(*compact).inner.get() };
        let nested = inner
            .entries
            .iter()
            .any(|e| e.hash != HOLE && (owns_values(&e.value) || owns_values(&e.key)));
        if nested {
            let mut work = Vec::new();
            for e in inner.entries.drain(..) {
                if e.hash == HOLE {
                    continue;
                }
                if owns_values(&e.key) {
                    work.push(e.key);
                }
                if owns_values(&e.value) {
                    work.push(e.value);
                }
            }
            inner.indices.clear();
            inner.len = 0;
            drop_all(work);
        }
        unsafe {
            ptr::drop_in_place(compact);
            slab::dealloc(ptr as *mut u8, compact_layout());
        }
    }
}

impl CompactDict {
    fn find(&self, hash: i64, key: &Value) -> Option<usize> {
        if self.indices.is_empty() {
            return self
                .entries
                .iter()
                .position(|e| e.hash == hash && e.key.py_eq(key));
        }
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = self.indices[i];
            if ix == EMPTY {
                return None;
            }
            let e = &self.entries[ix as usize];
            if e.hash == hash && e.key.py_eq(key) {
                return Some(ix as usize);
            }
            i = (i + 1) & mask;
        }
    }

    #[inline]
    fn find_str(&self, key: &Str) -> Option<usize> {
        if self.indices.is_empty() {
            if key.is_inline() {
                for (ix, e) in self.entries.iter().enumerate() {
                    if matches!(&e.key, Value::Str(k) if k == key) {
                        return Some(ix);
                    }
                }
                return None;
            }
            let hash = key.py_hash();
            for (ix, e) in self.entries.iter().enumerate() {
                if e.hash == hash && matches!(&e.key, Value::Str(k) if k == key) {
                    return Some(ix);
                }
            }
            return None;
        }
        let hash = key.py_hash();
        self.find_str_hashed(hash, key)
    }

    #[inline]
    fn find_str_hashed(&self, hash: i64, key: &Str) -> Option<usize> {
        debug_assert!(!self.indices.is_empty());
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = unsafe { *self.indices.get_unchecked(i) };
            if ix == EMPTY {
                return None;
            }
            let e = unsafe { self.entries.get_unchecked(ix as usize) };
            if e.hash == hash && matches!(&e.key, Value::Str(k) if k == key) {
                return Some(ix as usize);
            }
            i = (i + 1) & mask;
        }
    }

    #[inline]
    fn probe_str_hashed(&self, hash: i64, key: &Str) -> Result<usize, usize> {
        debug_assert!(!self.indices.is_empty());
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = unsafe { *self.indices.get_unchecked(i) };
            if ix == EMPTY {
                return Err(i);
            }
            let e = unsafe { self.entries.get_unchecked(ix as usize) };
            if e.hash == hash && matches!(&e.key, Value::Str(k) if k == key) {
                return Ok(ix as usize);
            }
            i = (i + 1) & mask;
        }
    }

    #[inline(always)]
    fn key_eq_int(k: &Value, key: i64) -> bool {
        match k {
            Value::Int(n) => *n == key,
            Value::Bool(b) => i64::from(*b) == key,
            Value::Float(f) => Value::Float(*f).py_eq(&Value::Int(key)),
            _ => false,
        }
    }

    #[inline]
    fn find_int(&self, hash: i64, key: i64) -> Option<usize> {
        if self.indices.is_empty() {
            for (ix, e) in self.entries.iter().enumerate() {
                if e.hash == hash && Self::key_eq_int(&e.key, key) {
                    return Some(ix);
                }
            }
            return None;
        }
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = unsafe { *self.indices.get_unchecked(i) };
            if ix == EMPTY {
                return None;
            }
            let e = unsafe { self.entries.get_unchecked(ix as usize) };
            if e.hash == hash && Self::key_eq_int(&e.key, key) {
                return Some(ix as usize);
            }
            i = (i + 1) & mask;
        }
    }

    #[inline]
    fn probe_int_hashed(&self, hash: i64, key: i64) -> Result<usize, usize> {
        debug_assert!(!self.indices.is_empty());
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = unsafe { *self.indices.get_unchecked(i) };
            if ix == EMPTY {
                return Err(i);
            }
            let e = unsafe { self.entries.get_unchecked(ix as usize) };
            if e.hash == hash && Self::key_eq_int(&e.key, key) {
                return Ok(ix as usize);
            }
            i = (i + 1) & mask;
        }
    }

    fn rebuild(&mut self, min_len: usize) {
        if self.entries.len() != self.len {
            self.entries.retain(|e| e.hash != HOLE);
        }
        let mut size = 8;
        while size * 3 < (min_len + 1) * 4 {
            size *= 2;
        }
        let size = size.max(8) * 2;
        self.indices.clear();
        self.indices.resize(size, EMPTY);
        let mask = size - 1;
        for (ix, e) in self.entries.iter().enumerate() {
            let mut i = (spread(e.hash) >> 32) as usize & mask;
            while self.indices[i] != EMPTY {
                i = (i + 1) & mask;
            }
            self.indices[i] = ix as u32;
        }
    }

    fn insert_new(&mut self, hash: i64, key: Value, value: Value) {
        if self.indices.is_empty() && self.entries.len() < SMALL {
            self.entries.push(Entry { hash, key, value });
            self.len += 1;
            return;
        }
        if (self.entries.len() + 1) * 4 > self.indices.len() * 3 {
            self.rebuild(self.len + 1);
        }
        assert!(self.entries.len() < EMPTY as usize, "dict too large");
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        while self.indices[i] != EMPTY {
            i = (i + 1) & mask;
        }
        self.indices[i] = self.entries.len() as u32;
        self.entries.push(Entry { hash, key, value });
        self.len += 1;
    }

    fn remove_at(&mut self, ix: usize) -> Entry {
        let mut removed = Entry {
            hash: HOLE,
            key: Value::None,
            value: Value::None,
        };
        std::mem::swap(&mut self.entries[ix], &mut removed);
        debug_assert_ne!(removed.hash, HOLE);
        self.len -= 1;
        if self.len == 0 {
            self.entries.clear();
            self.indices.clear();
        } else if self.entries.len() > 16 && self.len * 2 < self.entries.len() {
            self.rebuild(self.len);
        }
        removed
    }
}

impl Dict {
    #[inline]
    fn from_compact(inner: CompactDict) -> Dict {
        let raw = unsafe { slab::alloc(compact_layout()) };
        let node = raw as *mut CompactNode;
        unsafe {
            ptr::write(
                node,
                CompactNode {
                    header: DictHeader {
                        rc: Cell::new(1),
                        len: 0,
                        is_split: false,
                    },
                    inner: UnsafeCell::new(inner),
                },
            );
            Dict(NonNull::new_unchecked(node as *mut DictHeader))
        }
    }

    #[inline]
    fn alloc_split_from_iter(shape: Rc<DictShape>, iter: impl ExactSizeIterator<Item = Value>) -> Dict {
        let len = shape.len();
        debug_assert_eq!(len, iter.len());
        let raw = unsafe { slab::alloc(split_layout(len)) };
        let node = raw as *mut SplitNode;
        unsafe {
            ptr::write(
                node,
                SplitNode {
                    header: DictHeader {
                        rc: Cell::new(1),
                        len: len as u32,
                        is_split: true,
                    },
                    shape,
                },
            );
            let dst = split_values_ptr(node);
            for (i, v) in iter.enumerate() {
                ptr::write(dst.add(i), v);
            }
            Dict(NonNull::new_unchecked(node as *mut DictHeader))
        }
    }

    #[inline(always)]
    fn is_split(&self) -> bool {
        unsafe { self.0.as_ref().is_split }
    }

    #[inline(always)]
    fn as_compact(&self) -> &CompactDict {
        debug_assert!(!self.is_split());
        let node = self.0.as_ptr() as *const CompactNode;
        unsafe { &*(*node).inner.get() }
    }

    #[inline(always)]
    fn as_split(&self) -> (&Rc<DictShape>, &[Value]) {
        debug_assert!(self.is_split());
        let node = self.0.as_ptr() as *mut SplitNode;
        unsafe {
            let len = (*node).header.len as usize;
            let vals = std::slice::from_raw_parts(split_values_ptr(node), len);
            (&(*node).shape, vals)
        }
    }

    /// Ensure this dict is uniquely owned (`rc == 1`), cloning if shared.
    #[inline]
    fn ensure_unique(&mut self) {
        let h = unsafe { self.0.as_ref() };
        if h.rc.get() == 1 {
            return;
        }
        self.clone_unique_slow();
    }

    #[cold]
    #[inline(never)]
    fn clone_unique_slow(&mut self) {
        let fresh = if self.is_split() {
            let (shape, vals) = self.as_split();
            Self::alloc_split_from_iter(shape.clone(), vals.iter().cloned())
        } else {
            Self::from_compact(self.as_compact().clone())
        };
        *self = fresh;
    }

    /// Ensure unique ownership and compact representation, demoting a `Split` dict if needed.
    #[inline]
    fn ensure_compact_mut(&mut self) -> &mut CompactDict {
        if !self.is_split() {
            self.ensure_unique();
            let node = self.0.as_ptr() as *mut CompactNode;
            return unsafe { &mut *(*node).inner.get() };
        }
        self.demote_to_compact_slow()
    }

    #[cold]
    #[inline(never)]
    fn demote_to_compact_slow(&mut self) -> &mut CompactDict {
        let ptr = self.0.as_ptr();
        let split = ptr as *mut SplitNode;
        let rc = unsafe { (*split).header.rc.get() };
        let len = unsafe { (*split).header.len as usize };
        let vals_ptr = unsafe { split_values_ptr(split) };
        let shape = unsafe { &(*split).shape };
        let mut entries = Vec::with_capacity(len);
        let indices = shape.indices.to_vec();
        if rc == 1 {
            for i in 0..len {
                let v = unsafe { ptr::read(vals_ptr.add(i)) };
                entries.push(Entry {
                    hash: shape.hashes[i],
                    key: shape.key_values[i].clone(),
                    value: v,
                });
            }
            unsafe {
                ptr::drop_in_place(&mut (*split).shape);
                slab::dealloc(ptr as *mut u8, split_layout(len));
            }
            let fresh = Self::from_compact(CompactDict {
                entries,
                indices,
                len,
            });
            // Replace raw pointer directly without running `Drop` on the already-freed SplitNode.
            self.0 = fresh.0;
            std::mem::forget(fresh);
        } else {
            for i in 0..len {
                let v = unsafe { (*vals_ptr.add(i)).clone() };
                entries.push(Entry {
                    hash: shape.hashes[i],
                    key: shape.key_values[i].clone(),
                    value: v,
                });
            }
            *self = Self::from_compact(CompactDict {
                entries,
                indices,
                len,
            });
        }
        let node = self.0.as_ptr() as *mut CompactNode;
        unsafe { &mut *(*node).inner.get() }
    }

    #[inline]
    pub fn new() -> Dict {
        Dict::default()
    }

    /// Build a split-table dict sharing `shape` (CSV rows, JSON objects).
    #[inline]
    pub fn from_shape(shape: Rc<DictShape>, values: Box<[Value]>) -> Dict {
        Self::from_shape_vec(shape, values.into_vec())
    }

    /// Build a single-allocation split-table dict from a `Vec<Value>`.
    #[inline]
    pub fn from_shape_vec(shape: Rc<DictShape>, mut values: Vec<Value>) -> Dict {
        Self::from_shape_drain(shape, &mut values)
    }

    /// Build a single-allocation split-table dict by moving all elements out of `values`,
    /// leaving `values` empty with its allocation intact for reuse across rows!
    #[inline]
    pub fn from_shape_drain(shape: Rc<DictShape>, values: &mut Vec<Value>) -> Dict {
        Self::from_shape_drain_tail(shape, values, 0)
    }

    /// Build a single-allocation split-table dict by moving `values[base..]` directly into the
    /// trailing `SplitNode` buffer and truncating `values` back to `base` (supports nested parsing
    /// with a single reusable scratch `Vec`).
    #[inline]
    pub fn from_shape_drain_tail(
        shape: Rc<DictShape>,
        values: &mut Vec<Value>,
        base: usize,
    ) -> Dict {
        let len = shape.len();
        debug_assert_eq!(len, values.len() - base);
        let raw = unsafe { slab::alloc(split_layout(len)) };
        let node = raw as *mut SplitNode;
        unsafe {
            ptr::write(
                node,
                SplitNode {
                    header: DictHeader {
                        rc: Cell::new(1),
                        len: len as u32,
                        is_split: true,
                    },
                    shape,
                },
            );
            let dst = split_values_ptr(node);
            ptr::copy_nonoverlapping(values.as_ptr().add(base), dst, len);
            values.set_len(base);
            Dict(NonNull::new_unchecked(node as *mut DictHeader))
        }
    }

    /// Shape and values slice if this dict is split-table (used by VM shape inline caches).
    #[inline(always)]
    pub fn split_parts(&self) -> Option<(&Rc<DictShape>, &[Value])> {
        if self.is_split() {
            Some(self.as_split())
        } else {
            None
        }
    }

    /// Shape-cached lookup: 1 pointer compare + 1 slice load on hit.
    #[inline(always)]
    pub fn get_by_shape(&self, shape: &Rc<DictShape>, slot: usize) -> Option<&Value> {
        if self.is_split() {
            let (s, values) = self.as_split();
            if Rc::ptr_eq(s, shape) {
                return values.get(slot);
            }
        }
        None
    }

    /// An empty dict with room for `n` entries (no table rebuild until it holds more).
    pub fn with_capacity(n: usize) -> Dict {
        let mut inner = CompactDict {
            entries: Vec::with_capacity(n),
            indices: Vec::new(),
            len: 0,
        };
        if n > SMALL {
            inner.rebuild(n);
        }
        Dict::from_compact(inner)
    }

    /// `d[k] = v` with `hash == k.py_hash()` already known. Returns the old value.
    pub fn insert_hashed(&mut self, hash: i64, key: Value, value: Value) -> Option<Value> {
        debug_assert_eq!(key.py_hash().ok(), Some(hash));
        if self.is_split() {
            let found = self.as_split().0.find(&key);
            if let Some(ix) = found {
                self.ensure_unique();
                let node = self.0.as_ptr() as *mut SplitNode;
                let slot = unsafe { &mut *split_values_ptr(node).add(ix) };
                return Some(std::mem::replace(slot, value));
            }
        }
        let inner = self.ensure_compact_mut();
        if let Some(ix) = inner.find(hash, &key) {
            return Some(std::mem::replace(&mut inner.entries[ix].value, value));
        }
        inner.insert_new(hash, key, value);
        None
    }

    #[allow(dead_code)]
    pub(crate) fn from_distinct_hashed(items: impl ExactSizeIterator<Item = (i64, Value, Value)>) -> Dict {
        let n = items.len();
        let mut inner = CompactDict {
            entries: Vec::with_capacity(n),
            indices: Vec::new(),
            len: 0,
        };
        inner.entries.extend(items.map(|(hash, key, value)| {
            debug_assert_eq!(key.py_hash().ok(), Some(hash));
            Entry { hash, key, value }
        }));
        inner.len = inner.entries.len();
        if inner.len > SMALL {
            inner.rebuild(inner.len);
        }
        debug_assert!(inner.entries.iter().enumerate().all(|(i, a)| inner.entries[..i]
            .iter()
            .all(|b| !a.key.py_eq(&b.key))));
        Dict::from_compact(inner)
    }

    pub fn from_pairs(pairs: impl IntoIterator<Item = (Value, Value)>) -> RtResult<Dict> {
        let mut d = Dict::new();
        for (k, v) in pairs {
            d.insert(k, v)?;
        }
        Ok(d)
    }

    #[inline]
    pub fn ptr_eq(a: &Dict, b: &Dict) -> bool {
        a.0 == b.0
    }

    #[inline]
    pub fn is_unique(&self) -> bool {
        unsafe { self.0.as_ref().rc.get() == 1 }
    }

    #[inline]
    pub fn len(&self) -> usize {
        if self.is_split() {
            unsafe { self.0.as_ref().len as usize }
        } else {
            self.as_compact().len
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `d.get(k)`: `None` when absent. R206 if `k` is unhashable.
    #[inline]
    pub fn get(&self, key: &Value) -> RtResult<Option<&Value>> {
        match key {
            Value::Str(s) => return Ok(self.get_str(s)),
            Value::Int(n) => return Ok(self.get_int(*n)),
            _ => {}
        }
        let h = key.py_hash()?;
        Ok(if self.is_split() {
            let (shape, values) = self.as_split();
            shape.find(key).map(|ix| &values[ix])
        } else {
            let c = self.as_compact();
            c.find(h, key).map(|ix| &c.entries[ix].value)
        })
    }

    /// `d.get(k)` for a `str` key (never fails: a `str` is hashable).
    #[inline]
    pub fn get_str(&self, key: &Str) -> Option<&Value> {
        if self.is_split() {
            let (shape, values) = self.as_split();
            shape.find_str(key).map(|ix| &values[ix])
        } else {
            let c = self.as_compact();
            c.find_str(key).map(|ix| &c.entries[ix].value)
        }
    }

    /// `k in d` for a `str` key.
    #[inline]
    pub fn contains_str(&self, key: &Str) -> bool {
        self.get_str(key).is_some()
    }

    /// `d.get(k)` for an `int` key (never fails; preserves Python `1 == 1.0 == True` equality).
    #[inline]
    pub fn get_int(&self, key: i64) -> Option<&Value> {
        if self.is_split() {
            // Split dicts only ever hold `str` keys, which never equal an `int`.
            return None;
        }
        let c = self.as_compact();
        let hash = crate::hash::int(key);
        c.find_int(hash, key).map(|ix| &c.entries[ix].value)
    }

    /// `k in d` for an `int` key.
    #[inline]
    pub fn contains_int(&self, key: i64) -> bool {
        self.get_int(key).is_some()
    }

    /// `d[k] = v` for an `int` key, in place when this dict is the only owner. Returns the old value.
    #[inline]
    pub fn insert_int(&mut self, key: i64, value: Value) -> Option<Value> {
        let hash = crate::hash::int(key);
        let inner = self.ensure_compact_mut();
        if inner.indices.is_empty() {
            if let Some(ix) = inner.find_int(hash, key) {
                return Some(std::mem::replace(&mut inner.entries[ix].value, value));
            }
            inner.insert_new(hash, Value::Int(key), value);
            return None;
        }
        match inner.probe_int_hashed(hash, key) {
            Ok(ix) => Some(std::mem::replace(&mut inner.entries[ix].value, value)),
            Err(slot) => {
                if (inner.entries.len() + 1) * 4 <= inner.indices.len() * 3 {
                    assert!(inner.entries.len() < EMPTY as usize, "dict too large");
                    inner.indices[slot] = inner.entries.len() as u32;
                    inner.entries.push(Entry {
                        hash,
                        key: Value::Int(key),
                        value,
                    });
                    inner.len += 1;
                } else {
                    inner.insert_new(hash, Value::Int(key), value);
                }
                None
            }
        }
    }

    /// `d[k] = v` for an owned `str` key (avoids cloning `key` on new inserts).
    #[inline]
    pub fn insert_str_owned(&mut self, key: Str, value: Value) -> Option<Value> {
        if self.is_split() {
            let found = self.as_split().0.find_str(&key);
            if let Some(ix) = found {
                self.ensure_unique();
                let node = self.0.as_ptr() as *mut SplitNode;
                let slot = unsafe { &mut *split_values_ptr(node).add(ix) };
                return Some(std::mem::replace(slot, value));
            }
        }
        let inner = self.ensure_compact_mut();
        if inner.indices.is_empty() {
            if let Some(ix) = inner.find_str(&key) {
                return Some(std::mem::replace(&mut inner.entries[ix].value, value));
            }
            let hash = key.py_hash();
            inner.insert_new(hash, Value::Str(key), value);
            return None;
        }
        let hash = key.py_hash();
        match inner.probe_str_hashed(hash, &key) {
            Ok(ix) => Some(std::mem::replace(&mut inner.entries[ix].value, value)),
            Err(slot) => {
                if (inner.entries.len() + 1) * 4 <= inner.indices.len() * 3 {
                    assert!(inner.entries.len() < EMPTY as usize, "dict too large");
                    inner.indices[slot] = inner.entries.len() as u32;
                    inner.entries.push(Entry {
                        hash,
                        key: Value::Str(key),
                        value,
                    });
                    inner.len += 1;
                } else {
                    inner.insert_new(hash, Value::Str(key), value);
                }
                None
            }
        }
    }

    /// Single-probe update of `d[key]` for an `int` key (`d[i] = d.get(i, default) + rhs`).
    #[inline]
    pub fn update_int_with<E>(
        &mut self,
        key: i64,
        f: impl FnOnce(Option<&Value>) -> Result<Value, E>,
    ) -> Result<(), E> {
        let hash = crate::hash::int(key);
        if self.is_split() {
            let new_v = f(None)?;
            let inner = self.ensure_compact_mut();
            inner.insert_new(hash, Value::Int(key), new_v);
            return Ok(());
        }
        let inner = self.ensure_compact_mut();
        if inner.indices.is_empty() {
            if let Some(ix) = inner.find_int(hash, key) {
                let new_v = f(Some(&inner.entries[ix].value))?;
                inner.entries[ix].value = new_v;
                return Ok(());
            }
            let new_v = f(None)?;
            inner.insert_new(hash, Value::Int(key), new_v);
            return Ok(());
        }
        match inner.probe_int_hashed(hash, key) {
            Ok(ix) => {
                let new_v = f(Some(&inner.entries[ix].value))?;
                inner.entries[ix].value = new_v;
            }
            Err(slot) => {
                let new_v = f(None)?;
                if (inner.entries.len() + 1) * 4 <= inner.indices.len() * 3 {
                    assert!(inner.entries.len() < EMPTY as usize, "dict too large");
                    inner.indices[slot] = inner.entries.len() as u32;
                    inner.entries.push(Entry {
                        hash,
                        key: Value::Int(key),
                        value: new_v,
                    });
                    inner.len += 1;
                } else {
                    inner.insert_new(hash, Value::Int(key), new_v);
                }
            }
        }
        Ok(())
    }

    /// `d[k] = v` for a `str` key, in place when this dict is the only owner. Returns the old value.
    #[inline]
    pub fn insert_str(&mut self, key: &Str, value: Value) -> Option<Value> {
        if self.is_split() {
            let found = self.as_split().0.find_str(key);
            if let Some(ix) = found {
                self.ensure_unique();
                let node = self.0.as_ptr() as *mut SplitNode;
                let slot = unsafe { &mut *split_values_ptr(node).add(ix) };
                return Some(std::mem::replace(slot, value));
            }
        }
        let inner = self.ensure_compact_mut();
        if inner.indices.is_empty() {
            if let Some(ix) = inner.find_str(key) {
                return Some(std::mem::replace(&mut inner.entries[ix].value, value));
            }
            let hash = key.py_hash();
            inner.insert_new(hash, Value::Str(key.clone()), value);
            return None;
        }
        let hash = key.py_hash();
        match inner.probe_str_hashed(hash, key) {
            Ok(ix) => Some(std::mem::replace(&mut inner.entries[ix].value, value)),
            Err(slot) => {
                if (inner.entries.len() + 1) * 4 <= inner.indices.len() * 3 {
                    assert!(inner.entries.len() < EMPTY as usize, "dict too large");
                    inner.indices[slot] = inner.entries.len() as u32;
                    inner.entries.push(Entry {
                        hash,
                        key: Value::Str(key.clone()),
                        value,
                    });
                    inner.len += 1;
                } else {
                    inner.insert_new(hash, Value::Str(key.clone()), value);
                }
                None
            }
        }
    }

    /// Single-probe update of `d[key]` for patterns like `d[k] = d.get(k, default) + rhs`.
    /// Calls `f(current_value_opt)` to compute the new value; on `Err`, `d` is unchanged.
    #[inline]
    pub fn update_str_with<E>(
        &mut self,
        key: &Str,
        f: impl FnOnce(Option<&Value>) -> Result<Value, E>,
    ) -> Result<(), E> {
        if self.is_split() {
            let found = self.as_split().0.find_str(key);
            if let Some(ix) = found {
                let new_v = f(Some(&self.as_split().1[ix]))?;
                self.ensure_unique();
                let node = self.0.as_ptr() as *mut SplitNode;
                unsafe {
                    *split_values_ptr(node).add(ix) = new_v;
                }
                return Ok(());
            }
            let new_v = f(None)?;
            let inner = self.ensure_compact_mut();
            let hash = key.py_hash();
            inner.insert_new(hash, Value::Str(key.clone()), new_v);
            return Ok(());
        }
        let inner = self.ensure_compact_mut();
        if inner.indices.is_empty() {
            if let Some(ix) = inner.find_str(key) {
                let new_v = f(Some(&inner.entries[ix].value))?;
                inner.entries[ix].value = new_v;
                return Ok(());
            }
            let new_v = f(None)?;
            let hash = key.py_hash();
            inner.insert_new(hash, Value::Str(key.clone()), new_v);
            return Ok(());
        }
        let hash = key.py_hash();
        match inner.probe_str_hashed(hash, key) {
            Ok(ix) => {
                let new_v = f(Some(&inner.entries[ix].value))?;
                inner.entries[ix].value = new_v;
            }
            Err(slot) => {
                let new_v = f(None)?;
                if (inner.entries.len() + 1) * 4 <= inner.indices.len() * 3 {
                    assert!(inner.entries.len() < EMPTY as usize, "dict too large");
                    inner.indices[slot] = inner.entries.len() as u32;
                    inner.entries.push(Entry {
                        hash,
                        key: Value::Str(key.clone()),
                        value: new_v,
                    });
                    inner.len += 1;
                } else {
                    inner.insert_new(hash, Value::Str(key.clone()), new_v);
                }
            }
        }
        Ok(())
    }

    /// `d[k]`: R214 when absent.
    pub fn index(&self, key: &Value) -> RtResult<&Value> {
        self.get(key)?
            .ok_or_else(|| Fault::missing_key("key is not in the dict"))
    }

    /// `k in d`.
    #[inline]
    pub fn contains(&self, key: &Value) -> RtResult<bool> {
        match key {
            Value::Str(s) => return Ok(self.contains_str(s)),
            Value::Int(n) => return Ok(self.contains_int(*n)),
            _ => {}
        }
        let h = key.py_hash()?;
        Ok(if self.is_split() {
            self.as_split().0.find(key).is_some()
        } else {
            self.as_compact().find(h, key).is_some()
        })
    }

    /// `d[k] = v`. Returns the old value.
    #[inline]
    pub fn insert(&mut self, key: Value, value: Value) -> RtResult<Option<Value>> {
        match key {
            Value::Str(s) => return Ok(self.insert_str_owned(s, value)),
            Value::Int(n) => return Ok(self.insert_int(n, value)),
            other => {
                let h = other.py_hash()?;
                if self.is_split() {
                    let found = self.as_split().0.find(&other);
                    if let Some(ix) = found {
                        self.ensure_unique();
                        let node = self.0.as_ptr() as *mut SplitNode;
                        let slot = unsafe { &mut *split_values_ptr(node).add(ix) };
                        return Ok(Some(std::mem::replace(slot, value)));
                    }
                }
                let inner = self.ensure_compact_mut();
                if let Some(ix) = inner.find(h, &other) {
                    return Ok(Some(std::mem::replace(&mut inner.entries[ix].value, value)));
                }
                inner.insert_new(h, other, value);
                Ok(None)
            }
        }
    }

    /// `d.pop(k)` / `del d[k]`: the value, or `None` when absent.
    pub fn remove(&mut self, key: &Value) -> RtResult<Option<Value>> {
        let h = key.py_hash()?;
        let found = if self.is_split() {
            self.as_split().0.find(key)
        } else {
            self.as_compact().find(h, key)
        };
        match found {
            None => Ok(None),
            Some(ix) => Ok(Some(self.ensure_compact_mut().remove_at(ix).value)),
        }
    }

    /// `del d[k]`: R214 when absent.
    pub fn del(&mut self, key: &Value) -> RtResult<()> {
        match self.remove(key)? {
            Some(_) => Ok(()),
            None => Err(Fault::missing_key("key is not in the dict")),
        }
    }

    /// `d.popitem()`: removes the last inserted pair (R214 on an empty dict, like Python's KeyError).
    pub fn popitem(&mut self) -> RtResult<(Value, Value)> {
        let ix = if self.is_split() {
            self.len().checked_sub(1)
        } else {
            self.as_compact().entries.iter().rposition(|e| e.hash != HOLE)
        };
        let Some(ix) = ix else {
            return Err(Fault::missing_key("popitem(): dictionary is empty"));
        };
        let e = self.ensure_compact_mut().remove_at(ix);
        Ok((e.key, e.value))
    }

    /// `d.setdefault(k, default)`: the value now stored for `k`.
    pub fn setdefault(&mut self, key: Value, default: Value) -> RtResult<Value> {
        let h = key.py_hash()?;
        if self.is_split() {
            let (shape, values) = self.as_split();
            if let Some(ix) = shape.find(&key) {
                return Ok(values[ix].clone());
            }
        } else {
            let c = self.as_compact();
            if let Some(ix) = c.find(h, &key) {
                return Ok(c.entries[ix].value.clone());
            }
        }
        self.ensure_compact_mut()
            .insert_new(h, key, default.clone());
        Ok(default)
    }

    /// `d.update(other)`.
    pub fn update(&mut self, other: &Dict) {
        if Dict::ptr_eq(self, other) {
            return;
        }
        if other.is_split() {
            let (shape, values) = other.as_split();
            for i in 0..values.len() {
                self.insert_hashed(
                    shape.hashes[i],
                    shape.key_values[i].clone(),
                    values[i].clone(),
                );
            }
        } else {
            let o = other.as_compact();
            for e in o.entries.iter().filter(|e| e.hash != HOLE) {
                self.insert_hashed(e.hash, e.key.clone(), e.value.clone());
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Dict::new();
    }

    /// Pairs in insertion order.
    pub fn iter(&self) -> DictIter<'_> {
        DictIter(if self.is_split() {
            let (shape, values) = self.as_split();
            DictIterInner::Split {
                keys: shape.key_values.iter(),
                values: values.iter(),
            }
        } else {
            DictIterInner::Compact(self.as_compact().entries.iter())
        })
    }

    pub fn keys(&self) -> impl Iterator<Item = &Value> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.iter().map(|(_, v)| v)
    }

    /// Keys with their stored hashes (used by `set(d)`).
    pub(crate) fn hashed_keys(&self) -> DictHashedKeys<'_> {
        DictHashedKeys(if self.is_split() {
            let (shape, _) = self.as_split();
            DictHashedKeysInner::Split {
                hashes: shape.hashes.iter(),
                keys: shape.key_values.iter(),
            }
        } else {
            DictHashedKeysInner::Compact(self.as_compact().entries.iter())
        })
    }

    /// The pair at raw position `pos` and the next position to look at (for owned iterators
    /// that survive writes to other copies). `None` at the end.
    pub(crate) fn entry_from(&self, mut pos: usize) -> Option<(usize, &Value, &Value)> {
        if self.is_split() {
            let (shape, values) = self.as_split();
            if pos < values.len() {
                Some((pos + 1, &shape.key_values[pos], &values[pos]))
            } else {
                None
            }
        } else {
            let c = self.as_compact();
            while pos < c.entries.len() {
                let e = &c.entries[pos];
                if e.hash != HOLE {
                    return Some((pos + 1, &e.key, &e.value));
                }
                pos += 1;
            }
            None
        }
    }
}

pub struct DictIter<'a>(DictIterInner<'a>);

enum DictIterInner<'a> {
    Compact(std::slice::Iter<'a, Entry>),
    Split {
        keys: std::slice::Iter<'a, Value>,
        values: std::slice::Iter<'a, Value>,
    },
}

impl<'a> Iterator for DictIter<'a> {
    type Item = (&'a Value, &'a Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.0 {
            DictIterInner::Compact(it) => {
                for e in it.by_ref() {
                    if e.hash != HOLE {
                        return Some((&e.key, &e.value));
                    }
                }
                None
            }
            DictIterInner::Split { keys, values } => Some((keys.next()?, values.next()?)),
        }
    }
}

pub(crate) struct DictHashedKeys<'a>(DictHashedKeysInner<'a>);

enum DictHashedKeysInner<'a> {
    Compact(std::slice::Iter<'a, Entry>),
    Split {
        hashes: std::slice::Iter<'a, i64>,
        keys: std::slice::Iter<'a, Value>,
    },
}

impl<'a> Iterator for DictHashedKeys<'a> {
    type Item = (i64, &'a Value);

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match &mut self.0 {
            DictHashedKeysInner::Compact(it) => {
                for e in it.by_ref() {
                    if e.hash != HOLE {
                        return Some((e.hash, &e.key));
                    }
                }
                None
            }
            DictHashedKeysInner::Split { hashes, keys } => Some((*hashes.next()?, keys.next()?)),
        }
    }
}

impl Dict {
    /// `==` for `Value::py_eq`: same length and keys now, the value pairs queued.
    pub(crate) fn queue_eq<'a>(
        &'a self,
        other: &'a Dict,
        pending: &mut Vec<(&'a Value, &'a Value)>,
    ) -> bool {
        if Dict::ptr_eq(self, other) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        if let (Some((s1, v1)), Some((s2, v2))) = (self.split_parts(), other.split_parts()) {
            if Rc::ptr_eq(s1, s2) {
                for (a, b) in v1.iter().zip(v2.iter()) {
                    pending.push((a, b));
                }
                return true;
            }
        }
        for (h, k, v) in self.iter_hashed() {
            match other.get_by_hash(h, k) {
                Some(ov) => pending.push((v, ov)),
                None => return false,
            }
        }
        true
    }

    fn get_by_hash(&self, hash: i64, key: &Value) -> Option<&Value> {
        if self.is_split() {
            let (shape, values) = self.as_split();
            shape.find(key).map(|ix| &values[ix])
        } else {
            let c = self.as_compact();
            c.find(hash, key).map(|ix| &c.entries[ix].value)
        }
    }

    fn iter_hashed(&self) -> impl Iterator<Item = (i64, &Value, &Value)> {
        self.hashed_keys().zip(self.values()).map(|((h, k), v)| (h, k, v))
    }

    /// Move the keys and values to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if !self.is_unique() {
            return;
        }
        if self.is_split() {
            let node = self.0.as_ptr() as *mut SplitNode;
            let len = unsafe { (*node).header.len as usize };
            let vals = unsafe { std::slice::from_raw_parts_mut(split_values_ptr(node), len) };
            for v in vals.iter_mut() {
                if owns_values(v) {
                    out.push(std::mem::replace(v, Value::None));
                }
            }
        } else {
            let node = self.0.as_ptr() as *mut CompactNode;
            let inner = unsafe { &mut *(*node).inner.get() };
            for e in inner.entries.drain(..) {
                if e.hash == HOLE {
                    continue;
                }
                if owns_values(&e.key) {
                    out.push(e.key);
                }
                if owns_values(&e.value) {
                    out.push(e.value);
                }
            }
            inner.indices.clear();
            inner.len = 0;
        }
    }
}

impl PartialEq for Dict {
    /// Same keys with equal values; order does not matter (Python).
    fn eq(&self, other: &Dict) -> bool {
        if Dict::ptr_eq(self, other) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        if let (Some((s1, v1)), Some((s2, v2))) = (self.split_parts(), other.split_parts()) {
            if Rc::ptr_eq(s1, s2) {
                return v1.iter().zip(v2.iter()).all(|(a, b)| a.py_eq(b));
            }
        }
        self.iter_hashed()
            .all(|(h, k, v)| other.get_by_hash(h, k).is_some_and(|ov| ov.py_eq(v)))
    }
}

impl std::fmt::Debug for Dict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_map().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_numbers_are_one_key() {
        let mut d = Dict::new();
        d.insert(Value::Int(1), Value::str("a")).unwrap();
        d.insert(Value::Float(1.0), Value::str("b")).unwrap();
        d.insert(Value::Bool(true), Value::str("c")).unwrap();
        assert_eq!(d.len(), 1);
        let (k, v) = d.iter().next().unwrap();
        assert!(matches!(k, Value::Int(1)));
        assert!(v.py_eq(&Value::str("c")));
    }

    #[test]
    fn str_paths_match_the_generic_ones() {
        for n in [0usize, 3, 8, 9, 40] {
            let mut a = Dict::new();
            let mut b = Dict::new();
            for i in 0..n {
                let k = Str::from(format!("key{i}"));
                assert!(a.insert_str(&k, Value::Int(i as i64)).is_none());
                b.insert(Value::Str(k), Value::Int(i as i64)).unwrap();
            }
            a.insert(Value::Int(7), Value::Int(-1)).unwrap();
            assert!(a.get_str(&Str::from("7")).is_none());
            for i in 0..n + 2 {
                let k = Str::from(format!("key{i}"));
                let want = b.get(&Value::Str(k.clone())).unwrap().cloned();
                assert_eq!(
                    a.get_str(&k)
                        .cloned()
                        .map(|v| v.py_eq(&want.clone().unwrap())),
                    want.as_ref().map(|_| true)
                );
            }
            let copy = a.clone();
            if n > 0 {
                let old = a.insert_str(&Str::from("key0"), Value::Int(100));
                assert!(matches!(old, Some(Value::Int(0))));
                assert!(matches!(
                    copy.get_str(&Str::from("key0")),
                    Some(Value::Int(0))
                ));
                assert!(matches!(
                    a.get_str(&Str::from("key0")),
                    Some(Value::Int(100))
                ));
                assert_eq!(a.len(), n + 1);
            }
        }
    }

    #[test]
    fn split_dict_cow_and_demotion() {
        let shape = DictShape::from_distinct_strs(vec![
            Str::new("order_id"),
            Str::new("region"),
            Str::new("status"),
            Str::new("qty"),
            Str::new("price"),
        ]);
        let mut d = Dict::from_shape_vec(
            shape.clone(),
            vec![
                Value::str("1"),
                Value::str("north"),
                Value::str("paid"),
                Value::Int(3),
                Value::Float(12.5),
            ],
        );
        assert!(d.split_parts().is_some());
        assert_eq!(d.len(), 5);
        assert!(d.get_by_shape(&shape, 3).unwrap().py_eq(&Value::Int(3)));
        assert!(d
            .get_str(&Str::new("region"))
            .unwrap()
            .py_eq(&Value::str("north")));
        assert!(d.get(&Value::Int(1)).unwrap().is_none());

        let copy = d.clone();
        let old = d.insert_str(&Str::new("qty"), Value::Int(9));
        assert!(old.unwrap().py_eq(&Value::Int(3)));
        assert!(d.split_parts().is_some());
        assert!(copy
            .get_str(&Str::new("qty"))
            .unwrap()
            .py_eq(&Value::Int(3)));
        assert!(d.get_str(&Str::new("qty")).unwrap().py_eq(&Value::Int(9)));
        assert_ne!(d, copy);

        d.insert_str(&Str::new("extra"), Value::Bool(true));
        assert!(d.split_parts().is_none());
        assert_eq!(d.len(), 6);
        assert_eq!(copy.len(), 5);
        let keys: Vec<&str> = d
            .keys()
            .map(|k| if let Value::Str(s) = k { s.as_str() } else { "" })
            .collect();
        assert_eq!(
            keys,
            vec!["order_id", "region", "status", "qty", "price", "extra"]
        );

        let mut d2 = copy.clone();
        let removed = d2.remove(&Value::str("status")).unwrap();
        assert!(removed.unwrap().py_eq(&Value::str("paid")));
        assert_eq!(d2.len(), 4);
        assert_eq!(copy.len(), 5);
        assert!(copy
            .get_str(&Str::new("status"))
            .unwrap()
            .py_eq(&Value::str("paid")));

        let big_shape = DictShape::from_distinct_strs(
            (0..16).map(|i| Str::from(format!("col_{i}"))).collect(),
        );
        let big = Dict::from_shape_vec(big_shape.clone(), (0..16).map(Value::Int).collect());
        for i in 0..16 {
            assert!(big
                .get_str(&Str::from(format!("col_{i}")))
                .unwrap()
                .py_eq(&Value::Int(i)));
        }
        assert!(big.get_str(&Str::new("missing")).is_none());
    }

    #[test]
    fn update_str_with_single_probe() {
        let mut d = Dict::new();
        for n in 0..40 {
            let k = Str::from(format!("k{n}"));
            d.update_str_with::<()>(&k, |cur| {
                let base = match cur {
                    Some(Value::Int(x)) => *x,
                    _ => 0,
                };
                Ok(Value::Int(base + 1))
            })
            .unwrap();
        }
        for n in 0..40 {
            let k = Str::from(format!("k{n}"));
            d.update_str_with::<()>(&k, |cur| {
                let base = match cur {
                    Some(Value::Int(x)) => *x,
                    _ => 0,
                };
                Ok(Value::Int(base + 5))
            })
            .unwrap();
        }
        for n in 0..40 {
            let k = Str::from(format!("k{n}"));
            assert!(d.get_str(&k).unwrap().py_eq(&Value::Int(6)));
        }
    }

    #[test]
    fn reinsert_moves_to_end_and_holes_compact() {
        let mut d = Dict::new();
        for i in 0..100 {
            d.insert(Value::Int(i), Value::Int(i * i)).unwrap();
        }
        for i in 0..90 {
            d.del(&Value::Int(i)).unwrap();
        }
        d.insert(Value::Int(5), Value::Int(0)).unwrap();
        let keys: Vec<i64> = d
            .keys()
            .map(|k| if let Value::Int(i) = k { *i } else { 0 })
            .collect();
        assert_eq!(keys, vec![90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 5]);
        assert!(!d.is_split());
        assert!(d.as_compact().entries.len() < 40);
        assert!(d.popitem().unwrap().0.py_eq(&Value::Int(5)));
        assert_eq!(d.index(&Value::Int(5)).unwrap_err().code, "R214");
        assert_eq!(
            d.insert(Value::list(vec![]), Value::None).unwrap_err().code,
            "R206"
        );
    }

    #[test]
    fn single_alloc_split_dict_slab_metering() {
        let shape = DictShape::from_distinct_strs(vec![
            Str::new("id"),
            Str::new("kind"),
            Str::new("ms"),
        ]);
        let saved = ptl_tensor::budget::start(1024 * 1024);
        let mut scratch = Vec::with_capacity(8);
        {
            scratch.push(Value::Int(1));
            scratch.push(Value::str("click"));
            scratch.push(Value::Int(42));
            let d = Dict::from_shape_drain_tail(shape.clone(), &mut scratch, 0);
            assert!(scratch.is_empty());
            assert!(d.split_parts().is_some());
            assert!(d.get_str(&Str::new("ms")).unwrap().py_eq(&Value::Int(42)));
            assert!(ptl_tensor::budget::read().live > 0);
        }
        assert_eq!(ptl_tensor::budget::read().live, 0);
        ptl_tensor::budget::stop(saved);
    }

    #[test]
    fn int_key_and_owned_str_fast_paths_and_cow() {
        let mut d = Dict::new();
        for i in -20..100i64 {
            assert!(d.insert_int(i, Value::Int(i * 3)).is_none());
        }
        for i in -20..100i64 {
            assert!(d.contains_int(i));
            assert!(d.get_int(i).unwrap().py_eq(&Value::Int(i * 3)));
        }
        assert!(!d.contains_int(999));

        // Python numeric key equivalence: 1 == 1.0 == True, 0 == 0.0 == False.
        let mut eq_d = Dict::new();
        eq_d.insert(Value::Float(1.0), Value::str("f")).unwrap();
        assert!(eq_d.contains_int(1));
        assert!(eq_d.get_int(1).unwrap().py_eq(&Value::str("f")));
        assert!(eq_d.insert_int(1, Value::str("i")).unwrap().py_eq(&Value::str("f")));
        assert_eq!(eq_d.len(), 1);
        eq_d.insert(Value::Bool(false), Value::Int(10)).unwrap();
        eq_d.update_int_with::<()>(0, |cur| {
            let base = match cur { Some(Value::Int(x)) => *x, _ => 0 };
            Ok(Value::Int(base + 5))
        }).unwrap();
        assert!(eq_d.get_int(0).unwrap().py_eq(&Value::Int(15)));

        // COW isolation on insert_int and insert_str_owned.
        let snap = d.clone();
        d.insert_int(5, Value::Int(-777));
        d.insert_str_owned(Str::new("heap_key_01234567"), Value::Int(42));
        assert!(snap.get_int(5).unwrap().py_eq(&Value::Int(15)));
        assert!(!snap.contains_str(&Str::new("heap_key_01234567")));
        assert!(d.get_int(5).unwrap().py_eq(&Value::Int(-777)));
        assert!(d.contains_str(&Str::new("heap_key_01234567")));

        // Split dict returns None for int keys and demotes cleanly on insert_int.
        let shape = DictShape::from_distinct_strs(vec![Str::new("1"), Str::new("k")]);
        let mut sd = Dict::from_shape_vec(shape, vec![Value::Int(10), Value::Int(20)]);
        assert!(sd.get_int(1).is_none());
        assert!(!sd.contains_int(1));
        sd.insert_int(1, Value::Int(99));
        assert!(sd.split_parts().is_none());
        assert!(sd.get_int(1).unwrap().py_eq(&Value::Int(99)));
        assert!(sd.get_str(&Str::new("1")).unwrap().py_eq(&Value::Int(10)));
    }
}
