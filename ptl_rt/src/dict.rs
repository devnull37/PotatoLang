//! `dict[K, V]` (DESIGN-YUKON §2.6): insertion-ordered, copy-on-write.
//!
//! Layout follows CPython's compact dict: an `entries` vector in insertion order and an open
//! addressing `indices` table that points into it. A removed entry leaves a hole (`None`) that
//! iteration skips; the table is rebuilt (holes dropped, order kept) when holes pile up.
//! Keys that are equal in Python are the same key (`1`, `1.0`, `True`); the first key stays and
//! only the value is replaced, as in Python. Small dicts (up to 8 entries) skip the table and
//! scan their entries.

use std::rc::Rc;

use crate::error::{Fault, RtResult};
use crate::hash::spread;
use crate::nest::{drop_all, owns_values};
use crate::string::Str;
use crate::value::Value;

const EMPTY: u32 = u32::MAX;
/// Dicts with at most this many entries (live or holes) have no index table: a linear scan of
/// a few cached hashes beats probing, and saves an allocation per dict.
const SMALL: usize = 8;

#[derive(Clone)]
struct Entry {
    hash: i64,
    key: Value,
    value: Value,
}

#[derive(Clone, Default)]
struct DictInner {
    entries: Vec<Option<Entry>>,
    /// Power-of-two table of entry positions (`EMPTY` = free). Empty until the first insert.
    indices: Vec<u32>,
    len: usize,
}

#[derive(Clone, Default)]
pub struct Dict(Rc<DictInner>);

impl DictInner {
    fn find(&self, hash: i64, key: &Value) -> Option<usize> {
        if self.indices.is_empty() {
            // Small dicts have no table: scan the entries.
            return self.entries.iter().position(|e| e.as_ref().is_some_and(|e| e.hash == hash && e.key.py_eq(key)));
        }
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = self.indices[i];
            if ix == EMPTY {
                return None;
            }
            if let Some(e) = &self.entries[ix as usize] {
                if e.hash == hash && e.key.py_eq(key) {
                    return Some(ix as usize);
                }
            }
            i = (i + 1) & mask;
        }
    }

    /// [`DictInner::find`] for a `str` key: the cached hash, then pointer equality (keys shared
    /// by CSV/JSON rows and literals), then the bytes. Only a `str` key equals a `str`.
    #[inline]
    fn find_str(&self, key: &Str) -> Option<usize> {
        let hash = key.py_hash();
        let hit = |e: &Entry| e.hash == hash && matches!(&e.key, Value::Str(k) if k == key);
        if self.indices.is_empty() {
            return self.entries.iter().position(|e| e.as_ref().is_some_and(hit));
        }
        let mask = self.indices.len() - 1;
        let mut i = (spread(hash) >> 32) as usize & mask;
        loop {
            let ix = self.indices[i];
            if ix == EMPTY {
                return None;
            }
            if self.entries[ix as usize].as_ref().is_some_and(hit) {
                return Some(ix as usize);
            }
            i = (i + 1) & mask;
        }
    }

    /// Rebuild `indices` for at least `min_len` live entries, dropping the holes.
    fn rebuild(&mut self, min_len: usize) {
        if self.entries.len() != self.len {
            self.entries.retain(|e| e.is_some());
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
            let e = e.as_ref().expect("holes were dropped");
            let mut i = (spread(e.hash) >> 32) as usize & mask;
            while self.indices[i] != EMPTY {
                i = (i + 1) & mask;
            }
            self.indices[i] = ix as u32;
        }
    }

    fn insert_new(&mut self, hash: i64, key: Value, value: Value) {
        if self.indices.is_empty() && self.entries.len() < SMALL {
            self.entries.push(Some(Entry { hash, key, value }));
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
        self.entries.push(Some(Entry { hash, key, value }));
        self.len += 1;
    }

    fn remove_at(&mut self, ix: usize) -> Entry {
        let e = self.entries[ix].take().expect("live entry");
        self.len -= 1;
        if self.len == 0 {
            self.entries.clear();
            self.indices.clear();
        } else if self.entries.len() > 16 && self.len * 2 < self.entries.len() {
            self.rebuild(self.len);
        }
        e
    }
}

impl Dict {
    pub fn new() -> Dict {
        Dict::default()
    }

    /// An empty dict with room for `n` entries (no table rebuild until it holds more).
    pub fn with_capacity(n: usize) -> Dict {
        let mut inner = DictInner { entries: Vec::with_capacity(n), indices: Vec::new(), len: 0 };
        if n > SMALL {
            inner.rebuild(n);
        }
        Dict(Rc::new(inner))
    }

    /// `d[k] = v` with `hash == k.py_hash()` already known (callers that reuse one key for
    /// many dicts hash it once). Returns the old value.
    pub fn insert_hashed(&mut self, hash: i64, key: Value, value: Value) -> Option<Value> {
        debug_assert_eq!(key.py_hash().ok(), Some(hash));
        let inner = self.make_mut();
        if let Some(ix) = inner.find(hash, &key) {
            let e = inner.entries[ix].as_mut().unwrap();
            return Some(std::mem::replace(&mut e.value, value));
        }
        inner.insert_new(hash, key, value);
        None
    }

    /// A dict of `(hash, key, value)` triples whose keys are pairwise distinct (no two equal
    /// in Python) and whose hashes are `key.py_hash()`: no lookups while it is built (CSV rows
    /// under a header of distinct names).
    pub(crate) fn from_distinct_hashed(items: impl ExactSizeIterator<Item = (i64, Value, Value)>) -> Dict {
        let n = items.len();
        let mut inner = DictInner { entries: Vec::with_capacity(n), indices: Vec::new(), len: 0 };
        inner.entries.extend(items.map(|(hash, key, value)| {
            debug_assert_eq!(key.py_hash().ok(), Some(hash));
            Some(Entry { hash, key, value })
        }));
        inner.len = inner.entries.len();
        if inner.len > SMALL {
            inner.rebuild(inner.len);
        }
        debug_assert!(inner.entries.iter().enumerate().all(|(i, a)| inner.entries[..i]
            .iter()
            .all(|b| !a.as_ref().unwrap().key.py_eq(&b.as_ref().unwrap().key))));
        Dict(Rc::new(inner))
    }

    pub fn from_pairs(pairs: impl IntoIterator<Item = (Value, Value)>) -> RtResult<Dict> {
        let mut d = Dict::new();
        for (k, v) in pairs {
            d.insert(k, v)?;
        }
        Ok(d)
    }

    fn make_mut(&mut self) -> &mut DictInner {
        Rc::make_mut(&mut self.0)
    }

    pub fn ptr_eq(a: &Dict, b: &Dict) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    pub fn is_unique(&self) -> bool {
        Rc::strong_count(&self.0) == 1
    }

    pub fn len(&self) -> usize {
        self.0.len
    }

    pub fn is_empty(&self) -> bool {
        self.0.len == 0
    }

    /// `d.get(k)`: `None` when absent. R206 if `k` is unhashable.
    pub fn get(&self, key: &Value) -> RtResult<Option<&Value>> {
        let h = key.py_hash()?;
        Ok(self.0.find(h, key).map(|ix| &self.0.entries[ix].as_ref().unwrap().value))
    }

    /// `d.get(k)` for a `str` key (never fails: a `str` is hashable, its hash is cached).
    #[inline]
    pub fn get_str(&self, key: &Str) -> Option<&Value> {
        self.0.find_str(key).map(|ix| &self.0.entries[ix].as_ref().unwrap().value)
    }

    /// `d[k] = v` for a `str` key, in place when this dict is the only owner. Returns the old
    /// value.
    #[inline]
    pub fn insert_str(&mut self, key: &Str, value: Value) -> Option<Value> {
        let inner = self.make_mut();
        if let Some(ix) = inner.find_str(key) {
            let e = inner.entries[ix].as_mut().unwrap();
            return Some(std::mem::replace(&mut e.value, value));
        }
        let hash = key.py_hash();
        inner.insert_new(hash, Value::Str(key.clone()), value);
        None
    }

    /// `d[k]`: R214 when absent.
    pub fn index(&self, key: &Value) -> RtResult<&Value> {
        self.get(key)?.ok_or_else(|| Fault::missing_key("key is not in the dict"))
    }

    /// `k in d`.
    pub fn contains(&self, key: &Value) -> RtResult<bool> {
        let h = key.py_hash()?;
        Ok(self.0.find(h, key).is_some())
    }

    /// `d[k] = v`. Returns the old value.
    pub fn insert(&mut self, key: Value, value: Value) -> RtResult<Option<Value>> {
        let h = key.py_hash()?;
        let inner = self.make_mut();
        if let Some(ix) = inner.find(h, &key) {
            let e = inner.entries[ix].as_mut().unwrap();
            return Ok(Some(std::mem::replace(&mut e.value, value)));
        }
        inner.insert_new(h, key, value);
        Ok(None)
    }

    /// `d.pop(k)` / `del d[k]`: the value, or `None` when absent (the caller picks the fault or
    /// the default).
    pub fn remove(&mut self, key: &Value) -> RtResult<Option<Value>> {
        let h = key.py_hash()?;
        match self.0.find(h, key) {
            None => Ok(None),
            Some(ix) => Ok(Some(self.make_mut().remove_at(ix).value)),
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
        let Some(ix) = self.0.entries.iter().rposition(|e| e.is_some()) else {
            return Err(Fault::missing_key("popitem(): dictionary is empty"));
        };
        let e = self.make_mut().remove_at(ix);
        Ok((e.key, e.value))
    }

    /// `d.setdefault(k, default)`: the value now stored for `k`.
    pub fn setdefault(&mut self, key: Value, default: Value) -> RtResult<Value> {
        let h = key.py_hash()?;
        if let Some(ix) = self.0.find(h, &key) {
            return Ok(self.0.entries[ix].as_ref().unwrap().value.clone());
        }
        self.make_mut().insert_new(h, key, default.clone());
        Ok(default)
    }

    /// `d.update(other)`.
    pub fn update(&mut self, other: &Dict) {
        if Dict::ptr_eq(self, other) {
            return;
        }
        for e in other.0.entries.iter().flatten() {
            let inner = self.make_mut();
            match inner.find(e.hash, &e.key) {
                Some(ix) => inner.entries[ix].as_mut().unwrap().value = e.value.clone(),
                None => inner.insert_new(e.hash, e.key.clone(), e.value.clone()),
            }
        }
    }

    pub fn clear(&mut self) {
        *self = Dict::new();
    }

    /// Pairs in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (&Value, &Value)> {
        self.0.entries.iter().flatten().map(|e| (&e.key, &e.value))
    }

    pub fn keys(&self) -> impl Iterator<Item = &Value> {
        self.iter().map(|(k, _)| k)
    }

    pub fn values(&self) -> impl Iterator<Item = &Value> {
        self.iter().map(|(_, v)| v)
    }

    /// Keys with their stored hashes (used by `set(d)`).
    pub(crate) fn hashed_keys(&self) -> impl Iterator<Item = (i64, &Value)> {
        self.0.entries.iter().flatten().map(|e| (e.hash, &e.key))
    }

    /// The pair at raw position `pos` and the next position to look at (for owned iterators
    /// that survive writes to other copies). `None` at the end.
    pub(crate) fn entry_from(&self, mut pos: usize) -> Option<(usize, &Value, &Value)> {
        while pos < self.0.entries.len() {
            if let Some(e) = &self.0.entries[pos] {
                return Some((pos + 1, &e.key, &e.value));
            }
            pos += 1;
        }
        None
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
        for e in self.0.entries.iter().flatten() {
            match other.0.find(e.hash, &e.key) {
                Some(ix) => pending.push((&e.value, &other.0.entries[ix].as_ref().unwrap().value)),
                None => return false,
            }
        }
        true
    }

    /// Move the keys and values to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(inner) = Rc::get_mut(&mut self.0) {
            // Flat keys and values drop right here (no recursion): only containers go on the list.
            for e in inner.entries.drain(..).flatten() {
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

/// Nested values are dropped from a work list, never by recursion (see `nest`).
impl Drop for Dict {
    fn drop(&mut self) {
        let nested = Rc::get_mut(&mut self.0)
            .is_some_and(|inner| inner.entries.iter().flatten().any(|e| owns_values(&e.value) || owns_values(&e.key)));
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
        self.0.entries.iter().flatten().all(|e| match other.0.find(e.hash, &e.key) {
            Some(ix) => other.0.entries[ix].as_ref().unwrap().value.py_eq(&e.value),
            None => false,
        })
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
                assert_eq!(a.get_str(&k).cloned().map(|v| v.py_eq(&want.clone().unwrap())), want.as_ref().map(|_| true));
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
        assert!(d.0.entries.len() < 40);
        assert_eq!(d.popitem().unwrap().0.py_eq(&Value::Int(5)), true);
        assert_eq!(d.index(&Value::Int(5)).unwrap_err().code, "R214");
        assert_eq!(d.insert(Value::list(vec![]), Value::None).unwrap_err().code, "R206");
    }
}
