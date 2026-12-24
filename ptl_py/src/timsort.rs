//! CPython's list sort (timsort with powersort merges), for keys that need the
//! VM to compare them. It asks `<` in the same order as CPython 3.13, so an
//! inconsistent order (NaN), an error and a `__lt__` with side effects all give
//! what CPython gives. One exception: when tuples have first items of one class
//! and its `__lt__` answers NotImplemented, CPython asks it twice and this once.
//! It sorts positions, and they stay a permutation of the input when a
//! comparison fails.

use crate::sym::s;
use crate::val::Val;
use crate::vm::{Vm, R};
use std::rc::Rc;

const MIN_GALLOP: usize = 7;

struct Run { base: usize, len: usize, power: u32 }

struct Sorter<'a, 'h> {
    vm: &'a mut Vm<'h>,
    keys: &'a [Val],
    a: &'a mut [u32],
    tmp: Vec<u32>,
    runs: Vec<Run>,
    min_gallop: usize,
    /// All keys are instances of one class.
    one: bool,
}

/// Sort the positions in `a` by their keys. Stable.
pub fn sort(vm: &mut Vm, keys: &[Val], a: &mut [u32]) -> R<()> {
    let n = a.len();
    if n < 2 { return Ok(()) }
    let one = if let Val::Inst(x) = &keys[0] { let c = x.cls(); keys.iter().all(|k| matches!(k, Val::Inst(y) if Rc::ptr_eq(&y.cls(), &c))) } else { false };
    let mut s = Sorter { vm, keys, a, tmp: vec![], runs: vec![], min_gallop: MIN_GALLOP, one };
    // a short run is extended to this length
    let (mut m, mut odd) = (n, 0);
    while m >= 64 { odd |= m & 1; m >>= 1 }
    let minrun = m + odd;
    let mut lo = 0;
    while lo < n {
        let left = n - lo;
        let mut len = s.count_run(lo, left)?;
        if len < minrun {
            let force = left.min(minrun);
            s.insertion(lo, force, len)?;
            len = force;
        }
        s.new_run(len)?;
        s.runs.push(Run { base: lo, len, power: 0 });
        lo += len;
    }
    while s.runs.len() > 1 {
        let mut i = s.runs.len() - 2;
        if i > 0 && s.runs[i - 1].len < s.runs[i + 1].len { i -= 1 }
        s.merge_at(i)?;
    }
    Ok(())
}

/// The depth of the merge tree at which two runs next to each other meet.
fn power(s1: usize, n1: usize, n2: usize, n: usize) -> u32 {
    let mut a = 2 * s1 + n1;
    let mut b = a + n1 + n2;
    let mut p = 0;
    loop {
        p += 1;
        if a >= n { a -= n; b -= n } else if b >= n { return p }
        a <<= 1;
        b <<= 1;
    }
}

impl Sorter<'_, '_> {
    /// Is the key at position `x` less than the one at position `y`?
    fn lt(&mut self, x: u32, y: u32) -> R<bool> {
        self.vm.tick(1)?;
        let (x, y) = (&self.keys[x as usize], &self.keys[y as usize]);
        // CPython asks the method of the one class first, and all over again after NotImplemented
        if self.one { if let Some(r) = self.vm.call_dunder(x, s::__lt__, std::slice::from_ref(y))? { if !matches!(r, Val::NotImpl) { return self.vm.truth(&r) } } }
        self.vm.lt(x, y)
    }

    /// The length of the run at `lo`, made ascending.
    fn count_run(&mut self, lo: usize, left: usize) -> R<usize> {
        let mut n = 1;
        while n < left && !self.lt(self.a[lo + n], self.a[lo + n - 1])? { n += 1 }
        if n == left { return Ok(n) }
        // the next item is smaller: the run can go on only as a descending one
        if n > 1 {
            if self.lt(self.a[lo], self.a[lo + n - 1])? { return Ok(n) }
            self.a[lo..lo + n].reverse();
        }
        n += 1;
        // equal items inside a descending run keep their order
        let mut equal = 0;
        while n < left {
            if self.lt(self.a[lo + n], self.a[lo + n - 1])? {
                if equal > 0 { self.a[lo + n - equal - 1..lo + n].reverse(); equal = 0 }
            } else if self.lt(self.a[lo + n - 1], self.a[lo + n])? {
                break;
            } else {
                equal += 1;
            }
            n += 1;
        }
        if equal > 0 { self.a[lo + n - equal - 1..lo + n].reverse() }
        self.a[lo..lo + n].reverse();
        // after the turn, an ascending run may go on
        while n < left && !self.lt(self.a[lo + n], self.a[lo + n - 1])? { n += 1 }
        Ok(n)
    }

    /// Binary insertion sort of `a[lo..lo + n]`, the first `ok` of which are sorted.
    fn insertion(&mut self, lo: usize, n: usize, ok: usize) -> R<()> {
        for i in ok.max(1)..n {
            let x = self.a[lo + i];
            let (mut l, mut r) = (0, i);
            while l < r {
                let m = (l + r) >> 1;
                if self.lt(x, self.a[lo + m])? { r = m } else { l = m + 1 }
            }
            self.a.copy_within(lo + l..lo + i, lo + l + 1);
            self.a[lo + l] = x;
        }
        Ok(())
    }

    /// Merge the runs that must go before the run of length `len` is pushed.
    fn new_run(&mut self, len: usize) -> R<()> {
        let Some(top) = self.runs.last() else { return Ok(()) };
        let p = power(top.base, top.len, len, self.a.len());
        while self.runs.len() > 1 && self.runs[self.runs.len() - 2].power > p {
            let i = self.runs.len() - 2;
            self.merge_at(i)?;
        }
        if let Some(top) = self.runs.last_mut() { top.power = p }
        Ok(())
    }

    fn merge_at(&mut self, i: usize) -> R<()> {
        let (mut base_a, mut na) = (self.runs[i].base, self.runs[i].len);
        let (base_b, mut nb) = (self.runs[i + 1].base, self.runs[i + 1].len);
        self.runs[i].len = na + nb;
        self.runs.remove(i + 1);
        // the items of the first run that are before the second one stay
        let k = self.gallop_right(self.a[base_b], false, base_a, na, 0)?;
        base_a += k;
        na -= k;
        if na == 0 { return Ok(()) }
        // and so do those of the second run that are after the first one
        nb = self.gallop_left(self.a[base_a + na - 1], false, base_b, nb, nb - 1)?;
        if nb == 0 { return Ok(()) }
        if na <= nb { self.merge_lo(base_a, na, base_b, nb) } else { self.merge_hi(base_a, na, base_b, nb) }
    }

    fn at(&self, in_tmp: bool, i: usize) -> u32 { if in_tmp { self.tmp[i] } else { self.a[i] } }

    /// Where `key` goes in the sorted run of `n` at `base`, before equal items.
    /// The search starts at `hint`.
    fn gallop_left(&mut self, key: u32, in_tmp: bool, base: usize, n: usize, hint: usize) -> R<usize> {
        let (mut last, mut ofs) = (0usize, 1usize);
        let (lo, hi);
        let v = self.at(in_tmp, base + hint);
        if self.lt(v, key)? {
            let max = n - hint;
            while ofs < max {
                let v = self.at(in_tmp, base + hint + ofs);
                if !self.lt(v, key)? { break }
                last = ofs;
                ofs = (ofs << 1) + 1;
            }
            (lo, hi) = (hint + last + 1, hint + ofs.min(max));
        } else {
            let max = hint + 1;
            while ofs < max {
                let v = self.at(in_tmp, base + hint - ofs);
                if self.lt(v, key)? { break }
                last = ofs;
                ofs = (ofs << 1) + 1;
            }
            // `hint - ofs` may be -1
            (lo, hi) = ((hint + 1).saturating_sub(ofs.min(max)), hint - last);
        }
        let (mut lo, mut hi) = (lo, hi);
        while lo < hi {
            let m = lo + ((hi - lo) >> 1);
            let v = self.at(in_tmp, base + m);
            if self.lt(v, key)? { lo = m + 1 } else { hi = m }
        }
        Ok(hi)
    }

    /// Where `key` goes in the sorted run of `n` at `base`, after equal items.
    fn gallop_right(&mut self, key: u32, in_tmp: bool, base: usize, n: usize, hint: usize) -> R<usize> {
        let (mut last, mut ofs) = (0usize, 1usize);
        let (lo, hi);
        let v = self.at(in_tmp, base + hint);
        if self.lt(key, v)? {
            let max = hint + 1;
            while ofs < max {
                let v = self.at(in_tmp, base + hint - ofs);
                if !self.lt(key, v)? { break }
                last = ofs;
                ofs = (ofs << 1) + 1;
            }
            (lo, hi) = ((hint + 1).saturating_sub(ofs.min(max)), hint - last);
        } else {
            let max = n - hint;
            while ofs < max {
                let v = self.at(in_tmp, base + hint + ofs);
                if self.lt(key, v)? { break }
                last = ofs;
                ofs = (ofs << 1) + 1;
            }
            (lo, hi) = (hint + last + 1, hint + ofs.min(max));
        }
        let (mut lo, mut hi) = (lo, hi);
        while lo < hi {
            let m = lo + ((hi - lo) >> 1);
            let v = self.at(in_tmp, base + m);
            if self.lt(key, v)? { hi = m } else { lo = m + 1 }
        }
        Ok(hi)
    }

    /// Merge from the front, the first (shorter) run held aside.
    fn merge_lo(&mut self, base_a: usize, mut na: usize, base_b: usize, mut nb: usize) -> R<()> {
        self.tmp.clear();
        self.tmp.extend_from_slice(&self.a[base_a..base_a + na]);
        let (mut d, mut i, mut j) = (base_a, 0, base_b);
        let r = self.merge_lo_run(&mut d, &mut i, &mut j, &mut na, &mut nb);
        if r.is_ok() && na == 1 && nb > 0 {
            // the last item of the first run is the largest
            self.a.copy_within(j..j + nb, d);
            self.a[d + nb] = self.tmp[i];
        } else {
            // the end, or a failure: what is held aside goes back
            self.a[d..d + na].copy_from_slice(&self.tmp[i..i + na]);
        }
        r
    }

    fn merge_lo_run(&mut self, d: &mut usize, i: &mut usize, j: &mut usize, na: &mut usize, nb: &mut usize) -> R<()> {
        macro_rules! take_b { () => {{ self.a[*d] = self.a[*j]; *d += 1; *j += 1; *nb -= 1; }} }
        macro_rules! take_a { () => {{ self.a[*d] = self.tmp[*i]; *d += 1; *i += 1; *na -= 1; }} }
        take_b!();
        if *nb == 0 || *na == 1 { return Ok(()) }
        let mut min_gallop = self.min_gallop;
        loop {
            let (mut wins_a, mut wins_b) = (0, 0);
            loop {
                if self.lt(self.a[*j], self.tmp[*i])? {
                    take_b!();
                    wins_b += 1;
                    wins_a = 0;
                    if *nb == 0 { return Ok(()) }
                    if wins_b >= min_gallop { break }
                } else {
                    take_a!();
                    wins_a += 1;
                    wins_b = 0;
                    if *na == 1 { return Ok(()) }
                    if wins_a >= min_gallop { break }
                }
            }
            min_gallop += 1;
            loop {
                min_gallop -= usize::from(min_gallop > 1);
                self.min_gallop = min_gallop;
                let k = self.gallop_right(self.a[*j], true, *i, *na, 0)?;
                wins_a = k;
                if k > 0 {
                    self.a[*d..*d + k].copy_from_slice(&self.tmp[*i..*i + k]);
                    *d += k;
                    *i += k;
                    *na -= k;
                    // (no items are left only when the order is not consistent)
                    if *na <= 1 { return Ok(()) }
                }
                take_b!();
                if *nb == 0 { return Ok(()) }
                let k = self.gallop_left(self.tmp[*i], false, *j, *nb, 0)?;
                wins_b = k;
                if k > 0 {
                    self.a.copy_within(*j..*j + k, *d);
                    *d += k;
                    *j += k;
                    *nb -= k;
                    if *nb == 0 { return Ok(()) }
                }
                take_a!();
                if *na == 1 { return Ok(()) }
                if wins_a < MIN_GALLOP && wins_b < MIN_GALLOP { break }
            }
            min_gallop += 1;
            self.min_gallop = min_gallop;
        }
    }

    /// Merge from the back, the second (shorter) run held aside.
    fn merge_hi(&mut self, base_a: usize, mut na: usize, base_b: usize, mut nb: usize) -> R<()> {
        self.tmp.clear();
        self.tmp.extend_from_slice(&self.a[base_b..base_b + nb]);
        // one past the next place to fill
        let mut end = base_b + nb;
        let r = self.merge_hi_run(base_a, &mut end, &mut na, &mut nb);
        if r.is_ok() && nb == 1 && na > 0 {
            // the first item of the second run is the smallest
            end -= na;
            self.a.copy_within(base_a..base_a + na, end);
            self.a[end - 1] = self.tmp[0];
        } else {
            self.a[end - nb..end].copy_from_slice(&self.tmp[..nb]);
        }
        r
    }

    /// What is left of the first run is `a[base_a..base_a + na]`, of the second
    /// `tmp[..nb]`.
    fn merge_hi_run(&mut self, base_a: usize, end: &mut usize, na: &mut usize, nb: &mut usize) -> R<()> {
        macro_rules! take_a { () => {{ *end -= 1; *na -= 1; self.a[*end] = self.a[base_a + *na]; }} }
        macro_rules! take_b { () => {{ *end -= 1; *nb -= 1; self.a[*end] = self.tmp[*nb]; }} }
        take_a!();
        if *na == 0 || *nb == 1 { return Ok(()) }
        let mut min_gallop = self.min_gallop;
        loop {
            let (mut wins_a, mut wins_b) = (0, 0);
            loop {
                if self.lt(self.tmp[*nb - 1], self.a[base_a + *na - 1])? {
                    take_a!();
                    wins_a += 1;
                    wins_b = 0;
                    if *na == 0 { return Ok(()) }
                    if wins_a >= min_gallop { break }
                } else {
                    take_b!();
                    wins_b += 1;
                    wins_a = 0;
                    if *nb == 1 { return Ok(()) }
                    if wins_b >= min_gallop { break }
                }
            }
            min_gallop += 1;
            loop {
                min_gallop -= usize::from(min_gallop > 1);
                self.min_gallop = min_gallop;
                let k = *na - self.gallop_right(self.tmp[*nb - 1], false, base_a, *na, *na - 1)?;
                wins_a = k;
                if k > 0 {
                    *end -= k;
                    *na -= k;
                    self.a.copy_within(base_a + *na..base_a + *na + k, *end);
                    if *na == 0 { return Ok(()) }
                }
                take_b!();
                if *nb == 1 { return Ok(()) }
                let k = *nb - self.gallop_left(self.a[base_a + *na - 1], true, 0, *nb, *nb - 1)?;
                wins_b = k;
                if k > 0 {
                    *end -= k;
                    *nb -= k;
                    self.a[*end..*end + k].copy_from_slice(&self.tmp[*nb..*nb + k]);
                    if *nb <= 1 { return Ok(()) }
                }
                take_a!();
                if *na == 0 { return Ok(()) }
                if wins_a < MIN_GALLOP && wins_b < MIN_GALLOP { break }
            }
            min_gallop += 1;
            self.min_gallop = min_gallop;
        }
    }
}
