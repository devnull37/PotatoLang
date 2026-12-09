//! `str`: immutable UTF-8 text (DESIGN-YUKON §2.5).
//!
//! - `len` counts Unicode scalars and is O(1) (stored at creation).
//! - Indexing by scalar is amortized O(1): ASCII text indexes bytes directly; other text builds a
//!   lazy stride table (the byte offset of every `STRIDE`-th scalar) on first use.
//! - `a + b` on long text makes a hidden rope node in O(1). The rope flattens the first time the
//!   bytes are read, so a `s = s + chunk` loop is linear, never quadratic. Flattening and
//!   dropping walk the rope with an explicit stack, so a rope of any depth is safe.
//! - The hash is computed once and cached.

use std::cell::{Cell, OnceCell};
use std::cmp::Ordering;
use std::fmt;
use std::rc::Rc;

use crate::error::{Fault, RtResult};
use crate::hash;
use crate::list::slice_indices;

/// Results shorter than this (in bytes) are copied flat instead of making a rope node.
const ROPE_MIN: usize = 64;
/// Distance (in scalars) between two entries of the stride table.
const STRIDE: usize = 32;
const HASH_UNSET: i64 = -1;

#[derive(Clone)]
pub struct Str(Rc<StrNode>);

struct StrNode {
    byte_len: usize,
    char_len: usize,
    hash: Cell<i64>,
    /// The bytes. Set at creation for flat text, on first read for a rope node.
    data: OnceCell<Box<str>>,
    /// The two halves of a rope node that has not been flattened yet.
    rope: Cell<Option<Box<(Str, Str)>>>,
    /// Byte offset of scalar `k * STRIDE` (non-ASCII text only, built on first index).
    stride: OnceCell<Box<[usize]>>,
}

fn count_scalars(s: &str) -> usize {
    s.bytes().filter(|b| (b & 0xC0) != 0x80).count()
}

/// Byte length of the UTF-8 sequence that starts with `b`.
#[inline]
fn utf8_width(b: u8) -> usize {
    match b {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    }
}

thread_local! {
    static EMPTY: Str = Str::flat(String::new().into_boxed_str(), 0);
    static ASCII: [Str; 128] = std::array::from_fn(|i| {
        let s = ((i as u8) as char).to_string();
        Str::flat(s.into_boxed_str(), 1)
    });
}

impl Str {
    fn flat(data: Box<str>, char_len: usize) -> Str {
        Str(Rc::new(StrNode {
            byte_len: data.len(),
            char_len,
            hash: Cell::new(HASH_UNSET),
            data: OnceCell::from(data),
            rope: Cell::new(None),
            stride: OnceCell::new(),
        }))
    }

    pub fn new(s: &str) -> Str {
        Str::from(s.to_owned())
    }

    pub fn empty() -> Str {
        EMPTY.with(|e| e.clone())
    }

    /// A one-scalar string (shared for ASCII).
    pub fn from_char(c: char) -> Str {
        if c.is_ascii() {
            ASCII.with(|t| t[c as usize].clone())
        } else {
            Str::flat(c.to_string().into_boxed_str(), 1)
        }
    }

    /// The text. Flattens a rope node on first call.
    pub fn as_str(&self) -> &str {
        self.0.data.get_or_init(|| self.0.flatten())
    }

    /// Number of Unicode scalars (Python `len`).
    #[inline]
    pub fn len(&self) -> usize {
        self.0.char_len
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.byte_len == 0
    }

    #[inline]
    pub fn byte_len(&self) -> usize {
        self.0.byte_len
    }

    #[inline]
    pub fn is_ascii(&self) -> bool {
        self.0.byte_len == self.0.char_len
    }

    /// True if this node is an unflattened rope (for tests and the profiler).
    pub fn is_rope(&self) -> bool {
        self.0.data.get().is_none()
    }

    pub fn ptr_eq(a: &Str, b: &Str) -> bool {
        Rc::ptr_eq(&a.0, &b.0)
    }

    /// `a + b`.
    pub fn concat(a: &Str, b: &Str) -> Str {
        if b.is_empty() {
            return a.clone();
        }
        if a.is_empty() {
            return b.clone();
        }
        let byte_len = a.byte_len() + b.byte_len();
        let char_len = a.len() + b.len();
        if byte_len < ROPE_MIN {
            let mut s = String::with_capacity(byte_len);
            s.push_str(a.as_str());
            s.push_str(b.as_str());
            return Str::flat(s.into_boxed_str(), char_len);
        }
        Str(Rc::new(StrNode {
            byte_len,
            char_len,
            hash: Cell::new(HASH_UNSET),
            data: OnceCell::new(),
            rope: Cell::new(Some(Box::new((a.clone(), b.clone())))),
            stride: OnceCell::new(),
        }))
    }

    /// `s * n` (`n <= 0` gives `""`).
    pub fn repeat(&self, n: i64) -> RtResult<Str> {
        if n <= 0 || self.is_empty() {
            return Ok(Str::empty());
        }
        if n == 1 {
            return Ok(self.clone());
        }
        let n = n as usize;
        let byte_len = self.byte_len().checked_mul(n).filter(|&b| b <= isize::MAX as usize);
        let Some(byte_len) = byte_len else {
            return Err(Fault::out_of_range("repeated str is too long"));
        };
        crate::sandbox::reserve(byte_len)?;
        Ok(Str::flat(self.as_str().repeat(n).into_boxed_str(), self.len() * n))
    }

    /// Byte offset of scalar `ci` (`ci <= len`).
    pub fn byte_offset(&self, ci: usize) -> usize {
        debug_assert!(ci <= self.len());
        if self.is_ascii() {
            return ci;
        }
        if ci == self.len() {
            return self.byte_len();
        }
        let s = self.as_str().as_bytes();
        let table = self.0.stride.get_or_init(|| {
            let mut t = Vec::with_capacity(self.len() / STRIDE + 1);
            let mut k = 0usize;
            for (b, &byte) in s.iter().enumerate() {
                if (byte & 0xC0) != 0x80 {
                    if k % STRIDE == 0 {
                        t.push(b);
                    }
                    k += 1;
                }
            }
            t.into_boxed_slice()
        });
        let mut b = table[ci / STRIDE];
        for _ in 0..ci % STRIDE {
            b += utf8_width(s[b]);
        }
        b
    }

    /// The scalar at index `ci` (`ci < len`) as a `char`.
    pub fn char_at_unchecked(&self, ci: usize) -> char {
        let b = self.byte_offset(ci);
        self.as_str()[b..].chars().next().expect("index inside the text")
    }

    /// `s[i]` with Python's negative indices. R205 when out of range.
    pub fn get(&self, i: i64) -> RtResult<Str> {
        let len = self.len() as i64;
        let j = if i < 0 { i + len } else { i };
        if j < 0 || j >= len {
            return Err(Fault::index("str", i, self.len()));
        }
        Ok(Str::from_char(self.char_at_unchecked(j as usize)))
    }

    /// `s[start:stop:step]` (Python-exact).
    pub fn slice(&self, start: Option<i64>, stop: Option<i64>, step: Option<i64>) -> RtResult<Str> {
        let ix = slice_indices(self.len(), start, stop, step)?;
        if ix.count == 0 {
            return Ok(Str::empty());
        }
        if ix.count == self.len() && ix.step == 1 {
            return Ok(self.clone());
        }
        if ix.step == 1 {
            let a = self.byte_offset(ix.start as usize);
            let b = self.byte_offset(ix.start as usize + ix.count);
            return Ok(Str::flat(self.as_str()[a..b].into(), ix.count));
        }
        let mut out = String::new();
        if self.is_ascii() {
            let bytes = self.as_str().as_bytes();
            for k in ix.iter() {
                out.push(bytes[k] as char);
            }
        } else {
            let chars: Vec<char> = self.as_str().chars().collect();
            for k in ix.iter() {
                out.push(chars[k]);
            }
        }
        Ok(Str::flat(out.into_boxed_str(), ix.count))
    }

    /// `needle in s` (substring test).
    pub fn contains(&self, needle: &Str) -> bool {
        needle.is_empty() || self.as_str().contains(needle.as_str())
    }

    /// Each scalar as a one-scalar `Str`.
    pub fn chars(&self) -> impl Iterator<Item = Str> + '_ {
        self.as_str().chars().map(Str::from_char)
    }

    /// The hash used by `dict` and `set` (cached).
    pub fn py_hash(&self) -> i64 {
        let h = self.0.hash.get();
        if h != HASH_UNSET {
            return h;
        }
        let h = hash::str(self.as_str().as_bytes());
        self.0.hash.set(h);
        h
    }
}

impl StrNode {
    /// Collect the bytes of a rope node into one buffer, then let go of the halves.
    fn flatten(&self) -> Box<str> {
        let halves = self.rope.take().expect("a str has either data or rope halves");
        let mut out = String::with_capacity(self.byte_len);
        let mut stack: Vec<Str> = vec![halves.1.clone(), halves.0.clone()];
        while let Some(s) = stack.pop() {
            if let Some(d) = s.0.data.get() {
                out.push_str(d);
                continue;
            }
            let h = s.0.rope.take().expect("a str has either data or rope halves");
            stack.push(h.1.clone());
            stack.push(h.0.clone());
            s.0.rope.set(Some(h));
        }
        drop(halves);
        out.into_boxed_str()
    }
}

impl Drop for StrNode {
    // Drop a deep rope without deep recursion: unlink the halves of every node that dies here.
    fn drop(&mut self) {
        let Some(first) = self.rope.get_mut().take() else { return };
        let mut stack = vec![first];
        while let Some(halves) = stack.pop() {
            let (a, b) = *halves;
            for s in [a, b] {
                if let Ok(mut node) = Rc::try_unwrap(s.0) {
                    if let Some(h) = node.rope.get_mut().take() {
                        stack.push(h);
                    }
                }
            }
        }
    }
}

impl From<String> for Str {
    fn from(s: String) -> Str {
        if s.is_empty() {
            return Str::empty();
        }
        let n = count_scalars(&s);
        if n == 1 && s.len() == 1 {
            return Str::from_char(s.as_bytes()[0] as char);
        }
        Str::flat(s.into_boxed_str(), n)
    }
}

impl From<&str> for Str {
    fn from(s: &str) -> Str {
        Str::new(s)
    }
}

impl PartialEq for Str {
    fn eq(&self, other: &Str) -> bool {
        if Rc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        if self.byte_len() != other.byte_len() || self.len() != other.len() {
            return false;
        }
        let (h1, h2) = (self.0.hash.get(), other.0.hash.get());
        if h1 != HASH_UNSET && h2 != HASH_UNSET && h1 != h2 {
            return false;
        }
        self.as_str() == other.as_str()
    }
}

impl Eq for Str {}

impl PartialEq<str> for Str {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Str {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl Ord for Str {
    /// Byte order of UTF-8 is code-point order, which is Python's `str` order.
    fn cmp(&self, other: &Str) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for Str {
    fn partial_cmp(&self, other: &Str) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl std::hash::Hash for Str {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_i64(self.py_hash());
    }
}

impl fmt::Display for Str {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl fmt::Debug for Str {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.as_str(), f)
    }
}

impl Default for Str {
    fn default() -> Str {
        Str::empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rope_flattens_and_indexes() {
        let mut s = Str::new("héllo ");
        for i in 0..200 {
            s = Str::concat(&s, &Str::from(format!("{i}é")));
        }
        assert!(s.is_rope());
        let mut want = String::from("héllo ");
        for i in 0..200 {
            want.push_str(&format!("{i}é"));
        }
        assert_eq!(s.len(), want.chars().count());
        assert_eq!(s.as_str(), want);
        assert!(!s.is_rope());
        let chars: Vec<char> = want.chars().collect();
        for (i, c) in chars.iter().enumerate() {
            assert_eq!(s.char_at_unchecked(i), *c);
        }
        assert_eq!(s.get(-1).unwrap(), "é");
        assert!(s.get(chars.len() as i64).is_err());
    }

    #[test]
    fn deep_rope_drop_does_not_overflow() {
        let chunk = Str::new("x");
        let mut s = Str::new(&"y".repeat(100));
        for _ in 0..300_000 {
            s = Str::concat(&s, &chunk);
        }
        assert_eq!(s.len(), 300_100);
        drop(s);
        let mut s = Str::new(&"y".repeat(100));
        for _ in 0..300_000 {
            s = Str::concat(&s, &chunk);
        }
        assert_eq!(s.as_str().len(), 300_100);
    }

    #[test]
    fn slices_match_python() {
        let s = Str::new("abcdefg");
        assert_eq!(s.slice(Some(1), Some(4), None).unwrap(), "bcd");
        assert_eq!(s.slice(None, None, Some(-1)).unwrap(), "gfedcba");
        assert_eq!(s.slice(None, None, Some(2)).unwrap(), "aceg");
        assert_eq!(s.slice(Some(-3), None, None).unwrap(), "efg");
        assert_eq!(s.slice(Some(5), Some(1), Some(-2)).unwrap(), "fd");
        assert_eq!(s.slice(Some(10), Some(20), None).unwrap(), "");
        assert!(s.slice(None, None, Some(0)).is_err());
        let u = Str::new("añb€c");
        assert_eq!(u.slice(Some(1), Some(4), None).unwrap(), "ñb€");
        assert_eq!(u.slice(None, None, Some(-2)).unwrap(), "cba");
        assert_eq!(u.slice(None, None, Some(-1)).unwrap(), "c€bña");
    }
}
