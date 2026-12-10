//! `set[T]` (DESIGN-YUKON §2.6), copy-on-write.
//!
//! Python prints a set in hash-table order, and agents compare output with Python. So this is a
//! faithful port of CPython 3.13's `setobject.c` table: same hashes (`hash.rs`), same probe
//! sequence (9 linear probes, then perturbation), same dummy reuse (the last dummy passed), same resize points, and the
//! same algorithms for `| & - ^` and `copy`. For keys whose CPython hash is deterministic (int,
//! float, bool, None, tuples and records of those) the iteration order equals CPython's.

use std::rc::Rc;

use crate::dict::Dict;
use crate::error::{Fault, RtResult};
use crate::nest::{drop_all, owns_values};
use crate::value::Value;

const MINSIZE: usize = 8;
const LINEAR_PROBES: usize = 9;
const PERTURB_SHIFT: u32 = 5;

#[derive(Clone)]
enum Slot {
    Empty,
    Dummy,
    Active(i64, Value),
}

#[derive(Clone)]
struct SetInner {
    /// Empty until the first insert (then `MINSIZE` slots, like CPython's small table).
    table: Vec<Slot>,
    /// Active + dummy slots.
    fill: usize,
    /// Active slots.
    used: usize,
    /// Where `pop` starts looking.
    finger: usize,
}

impl Default for SetInner {
    fn default() -> Self {
        SetInner { table: Vec::new(), fill: 0, used: 0, finger: 0 }
    }
}

fn insert_clean(table: &mut [Slot], key: Value, hash: i64) {
    let mask = table.len() - 1;
    let mut perturb = hash as u64;
    let mut i = (hash as u64 as usize) & mask;
    loop {
        if matches!(table[i], Slot::Empty) {
            table[i] = Slot::Active(hash, key);
            return;
        }
        if i + LINEAR_PROBES <= mask {
            for j in i + 1..=i + LINEAR_PROBES {
                if matches!(table[j], Slot::Empty) {
                    table[j] = Slot::Active(hash, key);
                    return;
                }
            }
        }
        perturb >>= PERTURB_SHIFT;
        i = i.wrapping_mul(5).wrapping_add(1).wrapping_add(perturb as usize) & mask;
    }
}

impl SetInner {
    fn mask(&self) -> usize {
        self.table.len().max(MINSIZE) - 1
    }

    fn ensure_table(&mut self) {
        if self.table.is_empty() {
            self.table = vec![Slot::Empty; MINSIZE];
        }
    }

    /// `set_lookkey`: the slot holding `key`.
    fn lookup(&self, key: &Value, hash: i64) -> Option<usize> {
        if self.used == 0 {
            return None;
        }
        let mask = self.mask();
        let mut perturb = hash as u64;
        let mut i = (hash as u64 as usize) & mask;
        loop {
            let probes = if i + LINEAR_PROBES <= mask { LINEAR_PROBES } else { 0 };
            for j in i..=i + probes {
                match &self.table[j] {
                    Slot::Empty => return None,
                    Slot::Active(h, k) if *h == hash && k.py_eq(key) => return Some(j),
                    _ => {}
                }
            }
            perturb >>= PERTURB_SHIFT;
            i = i.wrapping_mul(5).wrapping_add(1).wrapping_add(perturb as usize) & mask;
        }
    }

    /// `set_add_entry`. True if the key was new.
    fn add_entry(&mut self, key: Value, hash: i64) -> bool {
        self.ensure_table();
        let mask = self.mask();
        let mut perturb = hash as u64;
        let mut i = (hash as u64 as usize) & mask;
        let mut freeslot: Option<usize> = None;
        loop {
            let probes = if i + LINEAR_PROBES <= mask { LINEAR_PROBES } else { 0 };
            for j in i..=i + probes {
                match &self.table[j] {
                    Slot::Empty => {
                        if let Some(f) = freeslot {
                            self.table[f] = Slot::Active(hash, key);
                            self.used += 1;
                            return true;
                        }
                        self.table[j] = Slot::Active(hash, key);
                        self.fill += 1;
                        self.used += 1;
                        if self.fill * 5 < mask * 3 {
                            return true;
                        }
                        let minused = if self.used > 50000 { self.used * 2 } else { self.used * 4 };
                        self.resize(minused);
                        return true;
                    }
                    Slot::Active(h, k) => {
                        if *h == hash && k.py_eq(&key) {
                            return false;
                        }
                    }
                    // CPython 3.13 keeps the last dummy it passes, not the first.
                    Slot::Dummy => freeslot = Some(j),
                }
            }
            perturb >>= PERTURB_SHIFT;
            i = i.wrapping_mul(5).wrapping_add(1).wrapping_add(perturb as usize) & mask;
        }
    }

    /// `set_table_resize`: rehash the active slots, in table order, into a fresh table.
    fn resize(&mut self, minused: usize) {
        let mut newsize = MINSIZE;
        while newsize <= minused {
            newsize <<= 1;
        }
        let old = std::mem::replace(&mut self.table, vec![Slot::Empty; newsize]);
        self.fill = self.used;
        for slot in old {
            if let Slot::Active(h, k) = slot {
                insert_clean(&mut self.table, k, h);
            }
        }
    }

    /// `set_discard_entry`. True if the key was there.
    fn discard_entry(&mut self, key: &Value, hash: i64) -> bool {
        match self.lookup(key, hash) {
            Some(j) => {
                self.table[j] = Slot::Dummy;
                self.used -= 1;
                true
            }
            None => false,
        }
    }

    fn clear(&mut self) {
        self.table = Vec::new();
        self.fill = 0;
        self.used = 0;
    }

    fn active(&self) -> impl Iterator<Item = (i64, &Value)> {
        self.table.iter().filter_map(|s| match s {
            Slot::Active(h, k) => Some((*h, k)),
            _ => None,
        })
    }

    /// `set_merge`: add every item of `other`.
    fn merge(&mut self, other: &SetInner) {
        if other.used == 0 {
            return;
        }
        let mask = self.mask();
        if (self.fill + other.used) * 5 >= mask * 3 {
            self.resize((self.used + other.used) * 2);
        }
        self.ensure_table();
        let other_mask = other.mask();
        if self.fill == 0 && self.mask() == other_mask && other.fill == other.used {
            // Same size, no dummies: copy slot by slot.
            for (j, slot) in other.table.iter().enumerate() {
                if let Slot::Active(h, k) = slot {
                    self.table[j] = Slot::Active(*h, k.clone());
                }
            }
            self.fill = other.fill;
            self.used = other.used;
            return;
        }
        if self.fill == 0 {
            self.fill = other.used;
            self.used = other.used;
            for (h, k) in other.active() {
                insert_clean(&mut self.table, k.clone(), h);
            }
            return;
        }
        for (h, k) in other.active() {
            self.add_entry(k.clone(), h);
        }
    }
}

#[derive(Clone, Default)]
pub struct Set(Rc<SetInner>);

impl Set {
    pub fn new() -> Set {
        Set::default()
    }

    /// `{a, b, c}`, `set(xs)`, `{x for ...}`: items added one by one, in order.
    pub fn from_values(items: impl IntoIterator<Item = Value>) -> RtResult<Set> {
        let mut s = Set::new();
        for v in items {
            s.add(v)?;
        }
        Ok(s)
    }

    /// A set display `{a, b, c}`. CPython 3.13 compiles a display of more than 2 items that are
    /// all constants (literals, negated literals, tuples of those) to a frozenset constant
    /// merged into a new set; any other display adds its items one by one. The front end says
    /// which case applies, so the order matches CPython in both.
    pub fn from_literal(items: Vec<Value>, all_constant: bool) -> RtResult<Set> {
        let n = items.len();
        let s = Set::from_values(items)?;
        if !(all_constant && n > 2) {
            return Ok(s);
        }
        // The compiler builds the frozenset from the items, rebuilds it from its own iteration
        // order when it merges constants, and the display merges that into a new set.
        let rebuilt = Set::from_values(s.iter().cloned())?;
        Ok(rebuilt.py_copy())
    }

    /// `set(d)` for a dict `d` (CPython sizes the table first, then adds the keys).
    pub fn from_dict_keys(d: &Dict) -> Set {
        let mut s = Set::new();
        let inner = s.make_mut();
        if (inner.fill + d.len()) * 5 >= inner.mask() * 3 {
            inner.resize((inner.used + d.len()) * 2);
        }
        for (h, k) in d.hashed_keys() {
            inner.add_entry(k.clone(), h);
        }
        s
    }

    /// `s.copy()` / `set(s)`: a new table (CPython may lay it out differently from `s`).
    /// A plain `clone` is the value copy of `t = s` and keeps the layout.
    pub fn py_copy(&self) -> Set {
        let mut s = Set::new();
        s.make_mut().merge(&self.0);
        s
    }

    fn make_mut(&mut self) -> &mut SetInner {
        Rc::make_mut(&mut self.0)
    }

    pub fn ptr_eq(a: &Set, b: &Set) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    pub fn is_unique(&self) -> bool {
        Rc::strong_count(&self.0) == 1
    }

    pub fn len(&self) -> usize {
        self.0.used
    }

    pub fn is_empty(&self) -> bool {
        self.0.used == 0
    }

    /// Items in table order (Python's iteration order).
    pub fn iter(&self) -> impl Iterator<Item = &Value> {
        self.0.active().map(|(_, k)| k)
    }

    /// The item at raw slot `pos` or later, with the next slot to look at.
    pub(crate) fn item_from(&self, mut pos: usize) -> Option<(usize, &Value)> {
        while pos < self.0.table.len() {
            if let Slot::Active(_, k) = &self.0.table[pos] {
                return Some((pos + 1, k));
            }
            pos += 1;
        }
        None
    }

    pub fn contains(&self, v: &Value) -> RtResult<bool> {
        let h = v.py_hash()?;
        Ok(self.0.lookup(v, h).is_some())
    }

    fn contains_hashed(&self, v: &Value, h: i64) -> bool {
        self.0.lookup(v, h).is_some()
    }

    /// `s.add(v)`. True if `v` was new.
    pub fn add(&mut self, v: Value) -> RtResult<bool> {
        let h = v.py_hash()?;
        if self.contains_hashed(&v, h) {
            return Ok(false); // no write, so no copy of shared storage
        }
        Ok(self.make_mut().add_entry(v, h))
    }

    /// `s.discard(v)`. True if `v` was there.
    pub fn discard(&mut self, v: &Value) -> RtResult<bool> {
        let h = v.py_hash()?;
        if !self.contains_hashed(v, h) {
            return Ok(false);
        }
        Ok(self.make_mut().discard_entry(v, h))
    }

    /// `s.remove(v)`: R214 when absent (Python's KeyError).
    pub fn remove(&mut self, v: &Value) -> RtResult<()> {
        if self.discard(v)? { Ok(()) } else { Err(Fault::missing_key("item is not in the set")) }
    }

    /// `s.pop()`: CPython's order (a moving finger over the table). R212 when empty.
    pub fn pop(&mut self) -> RtResult<Value> {
        if self.is_empty() {
            return Err(Fault::empty("pop from an empty set"));
        }
        let inner = self.make_mut();
        let mask = inner.mask();
        let mut j = inner.finger & mask;
        while !matches!(inner.table[j], Slot::Active(..)) {
            j = if j == mask { 0 } else { j + 1 };
        }
        let Slot::Active(_, k) = std::mem::replace(&mut inner.table[j], Slot::Dummy) else { unreachable!() };
        inner.used -= 1;
        inner.finger = j + 1;
        Ok(k)
    }

    /// `s.clear()`. Like every in-place op, it keeps the `pop` finger (CPython never resets it).
    pub fn clear(&mut self) {
        if self.is_unique() {
            self.make_mut().clear();
        } else {
            self.replace_body(Set::new());
        }
    }

    /// Take the table of `body` but keep this set's `pop` finger (CPython's `set_swap_bodies`).
    fn replace_body(&mut self, mut body: Set) {
        let finger = self.0.finger;
        if finger != body.0.finger {
            body.make_mut().finger = finger;
        }
        *self = body;
    }

    // ---- set algebra (CPython's algorithms, so results iterate in CPython's order) ----

    /// `s | t`, `s.union(t)`.
    pub fn union(&self, other: &Set) -> Set {
        let mut r = self.py_copy();
        if !Set::ptr_eq(self, other) {
            r.update(other);
        }
        r
    }

    /// `s.union(iterable)`.
    pub fn union_iter(&self, items: impl IntoIterator<Item = Value>) -> RtResult<Set> {
        let mut r = self.py_copy();
        for v in items {
            r.add(v)?;
        }
        Ok(r)
    }

    /// `s |= t`, `s.update(t)`.
    pub fn update(&mut self, other: &Set) {
        if other.is_empty() || Set::ptr_eq(self, other) {
            return;
        }
        let other = other.clone();
        self.make_mut().merge(&other.0);
    }

    /// `s & t`, `s.intersection(t)`: walks the smaller set.
    pub fn intersection(&self, other: &Set) -> Set {
        if Set::ptr_eq(self, other) {
            return self.py_copy();
        }
        let (big, small) = if other.len() > self.len() { (other, self) } else { (self, other) };
        let mut r = Set::new();
        let inner = r.make_mut();
        for (h, k) in small.0.active() {
            if big.contains_hashed(k, h) {
                inner.add_entry(k.clone(), h);
            }
        }
        r
    }

    /// `s.intersection(iterable)`.
    pub fn intersection_iter(&self, items: impl IntoIterator<Item = Value>) -> RtResult<Set> {
        let mut r = Set::new();
        for v in items {
            let h = v.py_hash()?;
            if self.contains_hashed(&v, h) {
                r.make_mut().add_entry(v, h);
                if r.len() >= self.len() {
                    break; // CPython stops once every item of `self` was found
                }
            }
        }
        Ok(r)
    }

    /// `s &= t`.
    pub fn intersection_update(&mut self, other: &Set) {
        let body = self.intersection(other);
        self.replace_body(body);
    }

    /// `s - t`, `s.difference(t)`.
    pub fn difference(&self, other: &Set) -> Set {
        if (self.len() >> 2) > other.len() {
            let mut r = self.py_copy();
            r.difference_update(other);
            return r;
        }
        let mut r = Set::new();
        let inner = r.make_mut();
        for (h, k) in self.0.active() {
            if !other.contains_hashed(k, h) {
                inner.add_entry(k.clone(), h);
            }
        }
        r
    }

    /// `s.difference(iterable)`.
    pub fn difference_iter(&self, items: impl IntoIterator<Item = Value>) -> RtResult<Set> {
        let mut r = self.py_copy();
        {
            let inner = r.make_mut();
            for v in items {
                let h = v.py_hash()?;
                inner.discard_entry(&v, h);
            }
        }
        r.shrink_dummies();
        Ok(r)
    }

    /// `s -= t`.
    pub fn difference_update(&mut self, other: &Set) {
        if Set::ptr_eq(self, other) {
            self.clear();
            return;
        }
        let other = if (other.len() >> 3) > self.len() { self.intersection(other) } else { other.clone() };
        {
            let inner = self.make_mut();
            for (h, k) in other.0.active() {
                inner.discard_entry(k, h);
            }
        }
        self.shrink_dummies();
    }

    /// After a difference update: if more than 1/4 of the table is dummies, rehash.
    fn shrink_dummies(&mut self) {
        let inner = &self.0;
        if inner.fill - inner.used <= inner.mask() / 4 {
            return;
        }
        let inner = self.make_mut();
        let minused = if inner.used > 50000 { inner.used * 2 } else { inner.used * 4 };
        inner.resize(minused);
    }

    /// `s ^ t`: CPython starts from a copy of `t`, then toggles the items of `s`.
    pub fn symmetric_difference(&self, other: &Set) -> Set {
        let mut r = other.py_copy();
        r.symmetric_difference_update(self);
        r
    }

    /// `s.symmetric_difference(iterable)`.
    pub fn symmetric_difference_iter(&self, items: impl IntoIterator<Item = Value>) -> RtResult<Set> {
        let mut r = Set::from_values(items)?;
        r.symmetric_difference_update(self);
        Ok(r)
    }

    /// `s ^= t`.
    pub fn symmetric_difference_update(&mut self, other: &Set) {
        if Set::ptr_eq(self, other) {
            self.clear();
            return;
        }
        let other = other.clone();
        let inner = self.make_mut();
        for (h, k) in other.0.active() {
            if !inner.discard_entry(k, h) {
                inner.add_entry(k.clone(), h);
            }
        }
    }

    /// `s <= t`.
    pub fn is_subset(&self, other: &Set) -> bool {
        self.len() <= other.len() && self.0.active().all(|(h, k)| other.contains_hashed(k, h))
    }

    /// `s >= t`.
    pub fn is_superset(&self, other: &Set) -> bool {
        other.is_subset(self)
    }

    pub fn is_disjoint(&self, other: &Set) -> bool {
        let (big, small) = if other.len() > self.len() { (other, self) } else { (self, other) };
        small.0.active().all(|(h, k)| !big.contains_hashed(k, h))
    }
}

impl Set {
    /// Move the items to `out` when this value is the only owner (iterative drop).
    pub(crate) fn take_owned(&mut self, out: &mut Vec<Value>) {
        if let Some(inner) = Rc::get_mut(&mut self.0) {
            for slot in inner.table.drain(..) {
                if let Slot::Active(_, v) = slot {
                    out.push(v);
                }
            }
            inner.fill = 0;
            inner.used = 0;
            inner.finger = 0;
        }
    }
}

/// Nested items are dropped from a work list, never by recursion (see `nest`).
impl Drop for Set {
    fn drop(&mut self) {
        let nested = Rc::get_mut(&mut self.0)
            .is_some_and(|inner| inner.table.iter().any(|s| matches!(s, Slot::Active(_, v) if owns_values(v))));
        if nested {
            let mut items = Vec::new();
            self.take_owned(&mut items);
            drop_all(items);
        }
    }
}

impl PartialEq for Set {
    fn eq(&self, other: &Set) -> bool {
        Set::ptr_eq(self, other) || (self.len() == other.len() && self.is_subset(other))
    }
}

impl std::fmt::Debug for Set {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set().entries(self.iter()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ints(s: &Set) -> Vec<i64> {
        s.iter().map(|v| if let Value::Int(i) = v { *i } else { panic!() }).collect()
    }

    fn set(v: &[i64]) -> Set {
        Set::from_values(v.iter().map(|&i| Value::Int(i))).unwrap()
    }

    #[test]
    fn order_matches_cpython() {
        // Expected orders printed by CPython 3.13.
        assert_eq!(ints(&set(&[3, 1, 2])), vec![1, 2, 3]);
        let mut s = set(&[0, 1, 2, 3]);
        s.remove(&Value::Int(1)).unwrap();
        s.add(Value::Int(9)).unwrap();
        assert_eq!(ints(&s), vec![0, 9, 2, 3]);
        assert_eq!(ints(&set(&[100, 5, -1, 8, 33])), vec![33, 100, 5, 8, -1]);
    }
}
