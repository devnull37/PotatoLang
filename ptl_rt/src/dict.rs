//! `dict[K, V]` (DESIGN-YUKON §2.6): insertion-ordered, copy-on-write.
//!
//! Two representations behind `Rc<DictStorage>`:
//! - `Compact`: CPython-style compact dict with an `entries` vector in insertion order and an
//!   open-addressing `indices` table. Deleted entries use `hash == HOLE` (`-1`, which CPython's
//!   hash functions never produce) so `Entry` avoids an `Option` tag (40 B vs 48 B). Small dicts
//!   (up to `SMALL = 8` entries) skip `indices` and scan `entries`.
//! - `Split`: shape-shared dict for homogeneous records (CSV rows, JSON objects). Every row shares
//!   one `Rc<DictShape>` holding keys, cached hashes, and (if > `SMALL`) an index table; each dict
//!   stores only `Box<[Value]>`. Mutating an existing key stays `Split`; inserting a new key or
//!   deleting a key demotes seamlessly to `Compact` while preserving COW isolation.

use std::rc::Rc;

use crate::error::{Fault, RtResult};
use crate::hash::spread;
use crate::nest::{drop_all, owns_values};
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
            // Fast linear scan over contiguous 8-byte `Str`s (fits in 1 cache line for <= 8 keys).
            // For inline SSO-7 keys `k == key` is a single u64 compare (no hashing needed).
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
        // In Python, only a `str` can equal a `str`.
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

#[derive(Clone)]
enum DictStorage {
    Compact(CompactDict),
    Split {
        shape: Rc<DictShape>,
        values: Box<[Value]>,
    },
}

impl Default for DictStorage {
    #[inline]
    fn default() -> Self {
        DictStorage::Compact(CompactDict::default())
    }
}

#[derive(Clone, Default)]
pub struct Dict(Rc<DictStorage>);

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

    /// [`CompactDict::find`] for a `str` key: skips hashing on small inline-key lookups,
    /// otherwise compares cached hash and `Str::eq`. Tombstones hold `Value::None` so they never
    /// match `Value::Str`.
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
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = self.indices[i];
            if ix == EMPTY {
                return None;
            }
            let e = &self.entries[ix as usize];
            if e.hash == hash && matches!(&e.key, Value::Str(k) if k == key) {
                return Some(ix as usize);
            }
            i = (i + 1) & mask;
        }
    }

    /// Probe once for a `str` key in a hashed table: returns `Ok(entry_ix)` if found or
    /// `Err(empty_table_slot)` if absent.
    #[inline]
    fn probe_str_hashed(&self, hash: i64, key: &Str) -> Result<usize, usize> {
        debug_assert!(!self.indices.is_empty());
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = self.indices[i];
            if ix == EMPTY {
                return Err(i);
            }
            let e = &self.entries[ix as usize];
            if e.hash == hash && matches!(&e.key, Value::Str(k) if k == key) {
                return Ok(ix as usize);
            }
            i = (i + 1) & mask;
        }
    }

    /// Rebuild `indices` for at least `min_len` live entries, dropping holes.
    fn rebuild(&mut self, min_len: usize) {
        if self.entries.len() != self.len {
            self.entries.retain(|e| e.hash != HOLE);
        }
        let mut size = 8;
        while size * 3 < (min_len + 1) * 4 {
            size *= 2;
        }
        // Keep room so the next inserts do not rebuild right away.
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
        // Every entry (live or hole) owns one index slot; keep the table at most 3/4 full.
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

impl DictStorage {
    fn into_compact(&mut self) -> &mut CompactDict {
        if let DictStorage::Split { shape, values } = self {
            let n = shape.len();
            let mut entries = Vec::with_capacity(n);
            for i in 0..n {
                entries.push(Entry {
                    hash: shape.hashes[i],
                    key: shape.key_values[i].clone(),
                    value: std::mem::replace(&mut values[i], Value::None),
                });
            }
            let indices = shape.indices.to_vec();
            *self = DictStorage::Compact(CompactDict {
                entries,
                indices,
                len: n,
            });
        }
        match self {
            DictStorage::Compact(c) => c,
            DictStorage::Split { .. } => unreachable!(),
        }
    }
}

impl Dict {
    #[inline]
    pub fn new() -> Dict {
        Dict::default()
    }

    /// Build a split-table dict sharing `shape` (CSV rows, JSON objects).
    #[inline]
    pub fn from_shape(shape: Rc<DictShape>, values: Box<[Value]>) -> Dict {
        debug_assert_eq!(shape.len(), values.len());
        Dict(Rc::new(DictStorage::Split { shape, values }))
    }

    /// Build a split-table dict from a pre-sized `Vec<Value>` (zero realloc when `len == cap`).
    #[inline]
    pub fn from_shape_vec(shape: Rc<DictShape>, values: Vec<Value>) -> Dict {
        debug_assert_eq!(shape.len(), values.len());
        Dict(Rc::new(DictStorage::Split {
            shape,
            values: values.into_boxed_slice(),
        }))
    }

    /// Shape and values slice if this dict is split-table (used by VM shape inline caches).
    #[inline]
    pub fn split_parts(&self) -> Option<(&Rc<DictShape>, &[Value])> {
        match &*self.0 {
            DictStorage::Split { shape, values } => Some((shape, values)),
            DictStorage::Compact(_) => None,
        }
    }

    /// Shape-cached lookup: 1 pointer compare + 1 slice load on hit.
    #[inline]
    pub fn get_by_shape(&self, shape: &Rc<DictShape>, slot: usize) -> Option<&Value> {
        if let DictStorage::Split { shape: s, values } = &*self.0 {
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
        Dict(Rc::new(DictStorage::Compact(inner)))
    }

    /// `d[k] = v` with `hash == k.py_hash()` already known (callers that reuse one key for
    /// many dicts hash it once). Returns the old value.
    pub fn insert_hashed(&mut self, hash: i64, key: Value, value: Value) -> Option<Value> {
        debug_assert_eq!(key.py_hash().ok(), Some(hash));
        let storage = self.make_mut();
        if let DictStorage::Split { shape, values } = storage {
            if let Some(ix) = shape.find(&key) {
                return Some(std::mem::replace(&mut values[ix], value));
            }
        }
        let inner = storage.into_compact();
        if let Some(ix) = inner.find(hash, &key) {
            return Some(std::mem::replace(&mut inner.entries[ix].value, value));
        }
        inner.insert_new(hash, key, value);
        None
    }

    /// A dict of `(hash, key, value)` triples whose keys are pairwise distinct (no two equal
    /// in Python) and whose hashes are `key.py_hash()`: no lookups while it is built.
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
        Dict(Rc::new(DictStorage::Compact(inner)))
    }

    pub fn from_pairs(pairs: impl IntoIterator<Item = (Value, Value)>) -> RtResult<Dict> {
        let mut d = Dict::new();
        for (k, v) in pairs {
            d.insert(k, v)?;
        }
        Ok(d)
    }

    #[inline]
    fn make_mut(&mut self) -> &mut DictStorage {
        Rc::make_mut(&mut self.0)
    }

    #[inline]
    pub fn ptr_eq(a: &Dict, b: &Dict) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    #[inline]
    pub fn is_unique(&self) -> bool {
        Rc::strong_count(&self.0) == 1
    }

    #[inline]
    pub fn len(&self) -> usize {
        match &*self.0 {
            DictStorage::Compact(c) => c.len,
            DictStorage::Split { values, .. } => values.len(),
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// `d.get(k)`: `None` when absent. R206 if `k` is unhashable.
    pub fn get(&self, key: &Value) -> RtResult<Option<&Value>> {
        let h = key.py_hash()?;
        Ok(match &*self.0 {
            DictStorage::Compact(c) => c.find(h, key).map(|ix| &c.entries[ix].value),
            DictStorage::Split { shape, values } => shape.find(key).map(|ix| &values[ix]),
        })
    }

    /// `d.get(k)` for a `str` key (never fails: a `str` is hashable).
    #[inline]
    pub fn get_str(&self, key: &Str) -> Option<&Value> {
        match &*self.0 {
            DictStorage::Compact(c) => c.find_str(key).map(|ix| &c.entries[ix].value),
            DictStorage::Split { shape, values } => shape.find_str(key).map(|ix| &values[ix]),
        }
    }

    /// `d[k] = v` for a `str` key, in place when this dict is the only owner. Returns the old
    /// value.
    #[inline]
    pub fn insert_str(&mut self, key: &Str, value: Value) -> Option<Value> {
        let storage = self.make_mut();
        if let DictStorage::Split { shape, values } = storage {
            if let Some(ix) = shape.find_str(key) {
                return Some(std::mem::replace(&mut values[ix], value));
            }
        }
        let inner = storage.into_compact();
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
        let storage = self.make_mut();
        if let DictStorage::Split { shape, values } = storage {
            if let Some(ix) = shape.find_str(key) {
                let new_v = f(Some(&values[ix]))?;
                values[ix] = new_v;
                return Ok(());
            }
            let new_v = f(None)?;
            let inner = storage.into_compact();
            let hash = key.py_hash();
            inner.insert_new(hash, Value::Str(key.clone()), new_v);
            return Ok(());
        }
        let inner = match storage {
            DictStorage::Compact(c) => c,
            DictStorage::Split { .. } => unreachable!(),
        };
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
        self.get(key)?.ok_or_else(|| Fault::missing_key("key is not in the dict"))
    }

    /// `k in d`.
    pub fn contains(&self, key: &Value) -> RtResult<bool> {
        let h = key.py_hash()?;
        Ok(match &*self.0 {
            DictStorage::Compact(c) => c.find(h, key).is_some(),
            DictStorage::Split { shape, .. } => shape.find(key).is_some(),
        })
    }

    /// `d[k] = v`. Returns the old value.
    pub fn insert(&mut self, key: Value, value: Value) -> RtResult<Option<Value>> {
        let h = key.py_hash()?;
        let storage = self.make_mut();
        if let DictStorage::Split { shape, values } = storage {
            if let Some(ix) = shape.find(&key) {
                return Ok(Some(std::mem::replace(&mut values[ix], value)));
            }
        }
        let inner = storage.into_compact();
        if let Some(ix) = inner.find(h, &key) {
            return Ok(Some(std::mem::replace(&mut inner.entries[ix].value, value)));
        }
        inner.insert_new(h, key, value);
        Ok(None)
    }

    /// `d.pop(k)` / `del d[k]`: the value, or `None` when absent.
    pub fn remove(&mut self, key: &Value) -> RtResult<Option<Value>> {
        let h = key.py_hash()?;
        let found = match &*self.0 {
            DictStorage::Compact(c) => c.find(h, key),
            DictStorage::Split { shape, .. } => shape.find(key),
        };
        match found {
            None => Ok(None),
            Some(ix) => Ok(Some(self.make_mut().into_compact().remove_at(ix).value)),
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
        let ix = match &*self.0 {
            DictStorage::Compact(c) => c.entries.iter().rposition(|e| e.hash != HOLE),
            DictStorage::Split { values, .. } => values.len().checked_sub(1),
        };
        let Some(ix) = ix else {
            return Err(Fault::missing_key("popitem(): dictionary is empty"));
        };
        let e = self.make_mut().into_compact().remove_at(ix);
        Ok((e.key, e.value))
    }

    /// `d.setdefault(k, default)`: the value now stored for `k`.
    pub fn setdefault(&mut self, key: Value, default: Value) -> RtResult<Value> {
        let h = key.py_hash()?;
        match &*self.0 {
            DictStorage::Compact(c) => {
                if let Some(ix) = c.find(h, &key) {
                    return Ok(c.entries[ix].value.clone());
                }
            }
            DictStorage::Split { shape, values } => {
                if let Some(ix) = shape.find(&key) {
                    return Ok(values[ix].clone());
                }
            }
        }
        self.make_mut().into_compact().insert_new(h, key, default.clone());
        Ok(default)
    }

    /// `d.update(other)`.
    pub fn update(&mut self, other: &Dict) {
        if Dict::ptr_eq(self, other) {
            return;
        }
        match &*other.0 {
            DictStorage::Compact(o) => {
                for e in o.entries.iter().filter(|e| e.hash != HOLE) {
                    self.insert_hashed(e.hash, e.key.clone(), e.value.clone());
                }
            }
            DictStorage::Split { shape, values } => {
                for i in 0..values.len() {
                    self.insert_hashed(shape.hashes[i], shape.key_values[i].clone(), values[i].clone());
                }
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Dict::new();
    }

    /// Pairs in insertion order.
    pub fn iter(&self) -> DictIter<'_> {
        DictIter(match &*self.0 {
            DictStorage::Compact(c) => DictIterInner::Compact(c.entries.iter()),
            DictStorage::Split { shape, values } => DictIterInner::Split {
                keys: shape.key_values.iter(),
                values: values.iter(),
            },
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
        DictHashedKeys(match &*self.0 {
            DictStorage::Compact(c) => DictHashedKeysInner::Compact(c.entries.iter()),
            DictStorage::Split { shape, .. } => DictHashedKeysInner::Split {
                hashes: shape.hashes.iter(),
                keys: shape.key_values.iter(),
            },
        })
    }

    /// The pair at raw position `pos` and the next position to look at (for owned iterators
    /// that survive writes to other copies). `None` at the end.
    pub(crate) fn entry_from(&self, mut pos: usize) -> Option<(usize, &Value, &Value)> {
        match &*self.0 {
            DictStorage::Compact(c) => {
                while pos < c.entries.len() {
                    let e = &c.entries[pos];
                    if e.hash != HOLE {
                        return Some((pos + 1, &e.key, &e.value));
                    }
                    pos += 1;
                }
                None
            }
            DictStorage::Split { shape, values } => {
                if pos < values.len() {
                    Some((pos + 1, &shape.key_values[pos], &values[pos]))
                } else {
                    None
                }
            }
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
    pub(crate) fn queue_eq<'a>(&'a self, other: &'a Dict, pending: &mut Vec<(&'a Value, &'a Value)>) -> bool {
        if Dict::ptr_eq(self, other) {
            return true;
        }
        if self.len() != other.len() {
            return false;
        }
        if let (
            DictStorage::Split { shape: s1, values: v1 },
            DictStorage::Split { shape: s2, values: v2 },
        ) = (&*self.0, &*other.0)
        {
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
        match &*self.0 {
            DictStorage::Compact(c) => c.find(hash, key).map(|ix| &c.entries[ix].value),
            DictStorage::Split { shape, values } => shape.find(key).map(|ix| &values[ix]),
        }
    }

    fn iter_hashed(&self) -> impl Iterator<Item = (i64, &Value, &Value)> {
        self.hashed_keys().zip(self.values()).map(|((h, k), v)| (h, k, v))
    }

    /// Move the keys and values to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(storage) = Rc::get_mut(&mut self.0) {
            match storage {
                DictStorage::Compact(inner) => {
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
                DictStorage::Split { values, .. } => {
                    // Keys in a DictShape are always Str (never containers).
                    for v in values.iter_mut() {
                        if owns_values(v) {
                            out.push(std::mem::replace(v, Value::None));
                        }
                    }
                }
            }
        }
    }
}

/// Nested values are dropped from a work list, never by recursion (see `nest`).
impl Drop for Dict {
    fn drop(&mut self) {
        let nested = Rc::get_mut(&mut self.0).is_some_and(|storage| match storage {
            DictStorage::Compact(inner) => inner
                .entries
                .iter()
                .any(|e| e.hash != HOLE && (owns_values(&e.value) || owns_values(&e.key))),
            DictStorage::Split { values, .. } => values.iter().any(owns_values),
        });
        if nested {
            let mut items = Vec::new();
            self.take_owned(&mut items);
            drop_all(items);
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
        if let (
            DictStorage::Split { shape: s1, values: v1 },
            DictStorage::Split { shape: s2, values: v2 },
        ) = (&*self.0, &*other.0)
        {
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
            // Mixed keys: an int key never matches a str lookup.
            a.insert(Value::Int(7), Value::Int(-1)).unwrap();
            assert!(a.get_str(&Str::from("7")).is_none());
            for i in 0..n + 2 {
                let k = Str::from(format!("key{i}"));
                let want = b.get(&Value::Str(k.clone())).unwrap().cloned();
                assert_eq!(
                    a.get_str(&k).cloned().map(|v| v.py_eq(&want.clone().unwrap())),
                    want.as_ref().map(|_| true)
                );
            }
            // Replacing keeps the first key and the order; a shared copy is not touched.
            let copy = a.clone();
            if n > 0 {
                let old = a.insert_str(&Str::from("key0"), Value::Int(100));
                assert!(matches!(old, Some(Value::Int(0))));
                assert!(matches!(copy.get_str(&Str::from("key0")), Some(Value::Int(0))));
                assert!(matches!(a.get_str(&Str::from("key0")), Some(Value::Int(100))));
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
        assert!(d.get_str(&Str::new("region")).unwrap().py_eq(&Value::str("north")));
        assert!(d.get(&Value::Int(1)).unwrap().is_none());

        // COW clone: updating an existing key keeps both Split and isolates the copy.
        let copy = d.clone();
        let old = d.insert_str(&Str::new("qty"), Value::Int(9));
        assert!(old.unwrap().py_eq(&Value::Int(3)));
        assert!(d.split_parts().is_some());
        assert!(copy.get_str(&Str::new("qty")).unwrap().py_eq(&Value::Int(3)));
        assert!(d.get_str(&Str::new("qty")).unwrap().py_eq(&Value::Int(9)));
        assert_ne!(d, copy);

        // Inserting a new key demotes cleanly to Compact while preserving order & copy.
        d.insert_str(&Str::new("extra"), Value::Bool(true));
        assert!(d.split_parts().is_none());
        assert_eq!(d.len(), 6);
        assert_eq!(copy.len(), 5);
        let keys: Vec<&str> = d.keys().map(|k| if let Value::Str(s) = k { s.as_str() } else { "" }).collect();
        assert_eq!(keys, vec!["order_id", "region", "status", "qty", "price", "extra"]);

        // Removing from a split dict also demotes cleanly and preserves copy.
        let mut d2 = copy.clone();
        let removed = d2.remove(&Value::str("status")).unwrap();
        assert!(removed.unwrap().py_eq(&Value::str("paid")));
        assert_eq!(d2.len(), 4);
        assert_eq!(copy.len(), 5);
        assert!(copy.get_str(&Str::new("status")).unwrap().py_eq(&Value::str("paid")));

        // Large split dict (> SMALL = 8) uses the shape's hash table.
        let big_shape = DictShape::from_distinct_strs((0..16).map(|i| Str::from(format!("col_{i}"))).collect());
        let big = Dict::from_shape_vec(big_shape.clone(), (0..16).map(|i| Value::Int(i)).collect());
        for i in 0..16 {
            assert!(big.get_str(&Str::from(format!("col_{i}"))).unwrap().py_eq(&Value::Int(i)));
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
        let keys: Vec<i64> = d.keys().map(|k| if let Value::Int(i) = k { *i } else { 0 }).collect();
        assert_eq!(keys, vec![90, 91, 92, 93, 94, 95, 96, 97, 98, 99, 5]);
        let DictStorage::Compact(c) = &*d.0 else { panic!("expected compact") };
        assert!(c.entries.len() < 40);
        assert_eq!(d.popitem().unwrap().0.py_eq(&Value::Int(5)), true);
        assert_eq!(d.index(&Value::Int(5)).unwrap_err().code, "R214");
        assert_eq!(d.insert(Value::list(vec![]), Value::None).unwrap_err().code, "R206");
    }
}
