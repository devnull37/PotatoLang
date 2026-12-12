//! `str`: immutable UTF-8 text (DESIGN-YUKON §2.5).
//!
//! - `Str` is always 8 bytes (so `Value` stays 16 bytes on both 64-bit and wasm32).
//! - Strings of 0..=7 UTF-8 bytes are stored inline in the 8-byte word (SSO-7, tag bit 0 = 1):
//!   zero heap allocations, zero reference counting, thread-safe by construction, and 1-instruction
//!   `u64` equality.
//! - Flat strings of >= 8 bytes live in a single heap allocation (`FlatHeader` followed directly by
//!   the UTF-8 bytes) with a thin pointer (tag bit 0 = 0).
//! - `a + b` on long text (>= 64 bytes) makes a hidden rope node in O(1). Flattening and dropping
//!   walk the rope with an explicit stack, so a rope of any depth is safe.
//! - `len` counts Unicode scalars in O(1); indexing ASCII is O(1) and non-ASCII builds a lazy
//!   stride table on first use. The hash is cached on heap strings and computed inline for SSO-7.

use std::alloc::{self, Layout};
use std::cell::{Cell, OnceCell};
use std::cmp::Ordering;
use std::fmt;
use std::ptr;

use crate::error::{Fault, RtResult};
use crate::hash;
use crate::list::slice_indices;

/// Maximum UTF-8 byte length stored inline in `Str`.
const INLINE_MAX: usize = 7;
/// Results shorter than this (in bytes) are copied flat instead of making a rope node.
const ROPE_MIN: usize = 64;
/// Distance (in scalars) between two entries of the stride table.
const STRIDE: usize = 32;
const HASH_UNSET: i64 = -1;

const _: () = assert!(cfg!(target_endian = "little"));

#[repr(C, align(8))]
struct FlatHeader {
    rc: Cell<usize>,
    byte_len: usize,
    char_len: usize,
    hash: Cell<i64>,
    /// Byte offset of scalar `k * STRIDE` (non-ASCII text only, built on first index).
    stride: OnceCell<Box<[usize]>>,
    /// False for single-allocation flat strings; true for `RopeStr` (whose first field is this header).
    is_rope: bool,
}

#[repr(C, align(8))]
struct RopeStr {
    header: FlatHeader,
    /// The bytes. Set on first read for a rope node (or at creation for large owned `String`s).
    data: OnceCell<Box<str>>,
    /// The two halves of a rope node that has not been flattened yet.
    rope: Cell<Option<Box<(Str, Str)>>>,
}

const FLAT_ALIGN: usize = std::mem::align_of::<FlatHeader>();
const FLAT_HEADER_SIZE: usize = std::mem::size_of::<FlatHeader>();
const _: () = assert!(FLAT_ALIGN >= 8);
const _: () = assert!(FLAT_HEADER_SIZE % FLAT_ALIGN == 0);

#[inline]
fn flat_layout(byte_len: usize) -> Layout {
    let size = FLAT_HEADER_SIZE
        .checked_add(byte_len)
        .expect("str allocation size overflow");
    Layout::from_size_align(size, FLAT_ALIGN).expect("valid flat str layout")
}

#[cfg(target_pointer_width = "64")]
#[derive(Clone, Copy)]
#[repr(C)]
struct HeapPtr(*const FlatHeader);

#[cfg(target_pointer_width = "32")]
#[derive(Clone, Copy)]
#[repr(C)]
struct HeapPtr(*const FlatHeader, u32);

impl HeapPtr {
    #[inline]
    fn new(p: *const FlatHeader) -> Self {
        #[cfg(target_pointer_width = "64")]
        {
            HeapPtr(p)
        }
        #[cfg(target_pointer_width = "32")]
        {
            HeapPtr(p, 0)
        }
    }

    #[inline]
    fn get(self) -> *const FlatHeader {
        self.0
    }
}

/// 8-byte tagged representation:
/// - `inline[0] & 1 == 1`: inline SSO-7 string.
///   `inline[0] = ((byte_len as u8) << 4) | ((char_len as u8) << 1) | 1`.
///   `inline[1..1 + byte_len]` holds the UTF-8 bytes; trailing bytes are zeroed.
/// - `inline[0] & 1 == 0`: thin pointer to `FlatHeader` (aligned >= 8, so LSB is always 0).
///   Every byte of `HeapPtr` is initialized on both 64-bit and 32-bit targets.
#[derive(Clone, Copy)]
#[repr(C, align(8))]
union StrRepr {
    ptr: HeapPtr,
    inline: [u8; 8],
    bits: u64,
}

#[repr(transparent)]
pub struct Str(StrRepr);

const _: () = assert!(std::mem::size_of::<Str>() == 8);
const _: () = assert!(std::mem::align_of::<Str>() == 8);

#[inline]
fn count_scalars(s: &str) -> usize {
    if s.is_ascii() {
        return s.len();
    }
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

#[inline]
fn dec_ref(ptr: *const FlatHeader) -> bool {
    let h = unsafe { &*ptr };
    let rc = h.rc.get();
    if rc == 1 {
        true
    } else {
        h.rc.set(rc - 1);
        false
    }
}

unsafe fn dealloc_flat(ptr: *const FlatHeader) {
    let byte_len = unsafe { (*ptr).byte_len };
    let layout = flat_layout(byte_len);
    unsafe {
        ptr::drop_in_place(ptr as *mut FlatHeader);
        alloc::dealloc(ptr as *mut u8, layout);
    }
}

#[cold]
#[inline(never)]
unsafe fn drop_heap(ptr: *const FlatHeader) {
    if !dec_ref(ptr) {
        return;
    }
    if !unsafe { (*ptr).is_rope } {
        unsafe { dealloc_flat(ptr) };
        return;
    }
    // Drop a deep rope without recursion: unlink the halves of every node that dies here.
    let mut root = unsafe { Box::from_raw(ptr as *mut RopeStr) };
    let Some(first) = root.rope.get_mut().take() else {
        return;
    };
    let mut stack = vec![first];
    while let Some(halves) = stack.pop() {
        let (a, b) = *halves;
        for s in [a, b] {
            if !s.is_inline() {
                let p = s.heap_ptr();
                std::mem::forget(s);
                if dec_ref(p) {
                    if unsafe { (*p).is_rope } {
                        let mut child = unsafe { Box::from_raw(p as *mut RopeStr) };
                        if let Some(h) = child.rope.get_mut().take() {
                            stack.push(h);
                        }
                    } else {
                        unsafe { dealloc_flat(p) };
                    }
                }
            }
        }
    }
}

impl Clone for Str {
    #[inline]
    fn clone(&self) -> Str {
        if !self.is_inline() {
            let h = unsafe { &*self.heap_ptr() };
            let rc = h.rc.get();
            if rc == usize::MAX {
                std::process::abort();
            }
            h.rc.set(rc + 1);
        }
        Str(self.0)
    }
}

impl Drop for Str {
    #[inline]
    fn drop(&mut self) {
        if !self.is_inline() {
            unsafe { drop_heap(self.heap_ptr()) };
        }
    }
}

impl Str {
    /// True when stored inline in the 8-byte `Str` value (no heap allocation, no refcounting).
    #[inline]
    pub fn is_inline(&self) -> bool {
        (unsafe { self.0.inline[0] } & 1) != 0
    }

    #[inline]
    fn heap_ptr(&self) -> *const FlatHeader {
        debug_assert!(!self.is_inline());
        unsafe { self.0.ptr.get() }
    }

    #[inline]
    fn from_inline_parts(s: &str, char_len: usize) -> Str {
        debug_assert!(s.len() <= INLINE_MAX);
        debug_assert!(char_len <= INLINE_MAX);
        let bytes = s.as_bytes();
        let mut buf = [0u8; 8];
        buf[0] = ((bytes.len() as u8) << 4) | ((char_len as u8) << 1) | 1;
        buf[1..1 + bytes.len()].copy_from_slice(bytes);
        Str(StrRepr { inline: buf })
    }

    #[inline]
    fn from_short(s: &str) -> Str {
        debug_assert!(s.len() <= INLINE_MAX);
        let bytes = s.as_bytes();
        let mut buf = [0u8; 8];
        buf[1..1 + bytes.len()].copy_from_slice(bytes);
        let mut bits = u64::from_le_bytes(buf);
        let char_len = if (bits & 0x8080_8080_8080_8000) == 0 {
            bytes.len()
        } else {
            bytes.iter().filter(|&&b| (b & 0xC0) != 0x80).count()
        };
        bits |= ((bytes.len() as u64) << 4) | ((char_len as u64) << 1) | 1;
        Str(StrRepr { bits })
    }

    fn alloc_flat(bytes: &[u8], char_len: usize) -> Str {
        debug_assert!(bytes.len() > INLINE_MAX);
        let layout = flat_layout(bytes.len());
        let raw = unsafe { alloc::alloc(layout) };
        if raw.is_null() {
            alloc::handle_alloc_error(layout);
        }
        let header = raw as *mut FlatHeader;
        unsafe {
            ptr::write(
                header,
                FlatHeader {
                    rc: Cell::new(1),
                    byte_len: bytes.len(),
                    char_len,
                    hash: Cell::new(HASH_UNSET),
                    stride: OnceCell::new(),
                    is_rope: false,
                },
            );
            ptr::copy_nonoverlapping(bytes.as_ptr(), raw.add(FLAT_HEADER_SIZE), bytes.len());
        }
        Str(StrRepr { ptr: HeapPtr::new(header) })
    }

    fn alloc_flat_pair(a: &[u8], b: &[u8], char_len: usize) -> Str {
        let byte_len = a.len() + b.len();
        debug_assert!(byte_len > INLINE_MAX);
        let layout = flat_layout(byte_len);
        let raw = unsafe { alloc::alloc(layout) };
        if raw.is_null() {
            alloc::handle_alloc_error(layout);
        }
        let header = raw as *mut FlatHeader;
        unsafe {
            ptr::write(
                header,
                FlatHeader {
                    rc: Cell::new(1),
                    byte_len,
                    char_len,
                    hash: Cell::new(HASH_UNSET),
                    stride: OnceCell::new(),
                    is_rope: false,
                },
            );
            let dst = raw.add(FLAT_HEADER_SIZE);
            ptr::copy_nonoverlapping(a.as_ptr(), dst, a.len());
            ptr::copy_nonoverlapping(b.as_ptr(), dst.add(a.len()), b.len());
        }
        Str(StrRepr { ptr: HeapPtr::new(header) })
    }

    fn from_boxed_large(data: Box<str>, char_len: usize) -> Str {
        let byte_len = data.len();
        debug_assert!(byte_len > INLINE_MAX);
        let node = Box::new(RopeStr {
            header: FlatHeader {
                rc: Cell::new(1),
                byte_len,
                char_len,
                hash: Cell::new(HASH_UNSET),
                stride: OnceCell::new(),
                is_rope: true,
            },
            data: OnceCell::from(data),
            rope: Cell::new(None),
        });
        let raw = Box::into_raw(node) as *const FlatHeader;
        Str(StrRepr { ptr: HeapPtr::new(raw) })
    }

    fn from_slice_parts(s: &str, char_len: usize) -> Str {
        if s.len() <= INLINE_MAX {
            Str::from_inline_parts(s, char_len)
        } else {
            Str::alloc_flat(s.as_bytes(), char_len)
        }
    }

    #[inline]
    pub fn new(s: &str) -> Str {
        if s.len() <= INLINE_MAX {
            Str::from_short(s)
        } else {
            Str::alloc_flat(s.as_bytes(), count_scalars(s))
        }
    }

    /// Build a `Str` from an ASCII slice (avoids UTF-8 scalar counting).
    #[inline]
    pub fn from_ascii(s: &str) -> Str {
        debug_assert!(s.is_ascii());
        if s.len() <= INLINE_MAX {
            Str::from_inline_parts(s, s.len())
        } else {
            Str::alloc_flat(s.as_bytes(), s.len())
        }
    }

    #[inline]
    pub fn empty() -> Str {
        Str(StrRepr { bits: 1 })
    }

    /// A one-scalar string: always stored inline (zero heap allocation, 100% thread-safe).
    #[inline]
    pub fn from_char(c: char) -> Str {
        let mut buf = [0u8; 8];
        let n = c.encode_utf8(&mut buf[1..5]).len();
        buf[0] = ((n as u8) << 4) | (1 << 1) | 1;
        Str(StrRepr { inline: buf })
    }

    /// The text. Flattens a rope node on first call.
    #[inline]
    pub fn as_str(&self) -> &str {
        if self.is_inline() {
            let len = (unsafe { self.0.inline[0] } >> 4) as usize;
            // SAFETY: inline[1..1+len] always holds valid UTF-8 with len <= 7.
            unsafe { std::str::from_utf8_unchecked(self.0.inline.get_unchecked(1..1 + len)) }
        } else {
            self.as_str_heap()
        }
    }

    #[inline]
    fn as_str_heap(&self) -> &str {
        let ptr = self.heap_ptr();
        let h = unsafe { &*ptr };
        if !h.is_rope {
            unsafe {
                let bytes = std::slice::from_raw_parts((ptr as *const u8).add(FLAT_HEADER_SIZE), h.byte_len);
                std::str::from_utf8_unchecked(bytes)
            }
        } else {
            let rope = unsafe { &*(ptr as *const RopeStr) };
            rope.data.get_or_init(|| rope.flatten())
        }
    }

    /// Number of Unicode scalars (Python `len`).
    #[inline]
    pub fn len(&self) -> usize {
        if self.is_inline() {
            ((unsafe { self.0.inline[0] } >> 1) & 7) as usize
        } else {
            unsafe { (*self.heap_ptr()).char_len }
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        unsafe { self.0.bits == 1 }
    }

    #[inline]
    pub fn byte_len(&self) -> usize {
        if self.is_inline() {
            (unsafe { self.0.inline[0] } >> 4) as usize
        } else {
            unsafe { (*self.heap_ptr()).byte_len }
        }
    }

    #[inline]
    pub fn is_ascii(&self) -> bool {
        self.byte_len() == self.len()
    }

    /// True if this node is an unflattened rope (for tests and the profiler).
    pub fn is_rope(&self) -> bool {
        if self.is_inline() {
            return false;
        }
        let ptr = self.heap_ptr();
        if !unsafe { (*ptr).is_rope } {
            return false;
        }
        let rope = unsafe { &*(ptr as *const RopeStr) };
        rope.data.get().is_none()
    }

    #[inline]
    pub fn ptr_eq(a: &Str, b: &Str) -> bool {
        unsafe { a.0.bits == b.0.bits }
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
        if byte_len <= INLINE_MAX {
            let ab = a.as_str().as_bytes();
            let bb = b.as_str().as_bytes();
            let mut buf = [0u8; 8];
            buf[0] = ((byte_len as u8) << 4) | ((char_len as u8) << 1) | 1;
            buf[1..1 + ab.len()].copy_from_slice(ab);
            buf[1 + ab.len()..1 + byte_len].copy_from_slice(bb);
            return Str(StrRepr { inline: buf });
        }
        if byte_len < ROPE_MIN {
            return Str::alloc_flat_pair(a.as_str().as_bytes(), b.as_str().as_bytes(), char_len);
        }
        let node = Box::new(RopeStr {
            header: FlatHeader {
                rc: Cell::new(1),
                byte_len,
                char_len,
                hash: Cell::new(HASH_UNSET),
                stride: OnceCell::new(),
                is_rope: true,
            },
            data: OnceCell::new(),
            rope: Cell::new(Some(Box::new((a.clone(), b.clone())))),
        });
        let raw = Box::into_raw(node) as *const FlatHeader;
        Str(StrRepr { ptr: HeapPtr::new(raw) })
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
        let char_len = self.len() * n;
        if byte_len <= INLINE_MAX {
            let src = self.as_str().as_bytes();
            let mut buf = [0u8; 8];
            buf[0] = ((byte_len as u8) << 4) | ((char_len as u8) << 1) | 1;
            for i in 0..n {
                let off = 1 + i * src.len();
                buf[off..off + src.len()].copy_from_slice(src);
            }
            return Ok(Str(StrRepr { inline: buf }));
        }
        let repeated = self.as_str().repeat(n);
        Ok(Str::from_owned_with_chars(repeated, char_len))
    }

    fn from_owned_with_chars(s: String, char_len: usize) -> Str {
        if s.len() <= INLINE_MAX {
            return Str::from_inline_parts(&s, char_len);
        }
        if s.len() >= 4096 {
            return Str::from_boxed_large(s.into_boxed_str(), char_len);
        }
        Str::alloc_flat(s.as_bytes(), char_len)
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
        if self.is_inline() {
            let mut b = 0;
            for _ in 0..ci {
                b += utf8_width(s[b]);
            }
            return b;
        }
        let h = unsafe { &*self.heap_ptr() };
        let table = h.stride.get_or_init(|| {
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
            return Ok(Str::from_slice_parts(&self.as_str()[a..b], ix.count));
        }
        if self.is_ascii() && ix.count <= INLINE_MAX {
            let bytes = self.as_str().as_bytes();
            let mut buf = [0u8; 8];
            buf[0] = ((ix.count as u8) << 4) | ((ix.count as u8) << 1) | 1;
            for (dst, k) in ix.iter().enumerate() {
                buf[1 + dst] = bytes[k];
            }
            return Ok(Str(StrRepr { inline: buf }));
        }
        let mut out = String::with_capacity(ix.count);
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
        Ok(Str::from_owned_with_chars(out, ix.count))
    }

    /// `needle in s` (substring test).
    pub fn contains(&self, needle: &Str) -> bool {
        needle.is_empty() || self.as_str().contains(needle.as_str())
    }

    /// Each scalar as a one-scalar `Str`.
    pub fn chars(&self) -> impl Iterator<Item = Str> + '_ {
        self.as_str().chars().map(Str::from_char)
    }

    /// The hash used by `dict` and `set` (computed inline for SSO-7, cached for heap strings).
    #[inline]
    pub fn py_hash(&self) -> i64 {
        if self.is_inline() {
            return self.inline_hash();
        }
        self.heap_hash()
    }

    #[inline]
    fn inline_hash(&self) -> i64 {
        let bits = unsafe { self.0.bits };
        let len = ((bits & 0xff) >> 4) as u64;
        const K: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ len.wrapping_mul(K);
        if len != 0 {
            let w = bits >> 8;
            h = (h ^ w).wrapping_mul(K);
            h ^= h >> 32;
        }
        h ^= h >> 29;
        h = h.wrapping_mul(0xbf58_476d_1ce4_e5b9);
        h ^= h >> 32;
        let h = h as i64;
        if h == -1 { -2 } else { h }
    }

    #[inline]
    fn heap_hash(&self) -> i64 {
        let h = unsafe { &*self.heap_ptr() };
        let cached = h.hash.get();
        if cached != HASH_UNSET {
            return cached;
        }
        let val = hash::str(self.as_str_heap().as_bytes());
        h.hash.set(val);
        val
    }

    #[cold]
    #[inline(never)]
    fn eq_heap_slow(&self, other: &Str) -> bool {
        let a = unsafe { &*self.heap_ptr() };
        let b = unsafe { &*other.heap_ptr() };
        if a.byte_len != b.byte_len || a.char_len != b.char_len {
            return false;
        }
        let (h1, h2) = (a.hash.get(), b.hash.get());
        if h1 != HASH_UNSET && h2 != HASH_UNSET && h1 != h2 {
            return false;
        }
        self.as_str_heap() == other.as_str_heap()
    }
}

impl RopeStr {
    /// Collect the bytes of a rope node into one buffer, then let go of the halves.
    fn flatten(&self) -> Box<str> {
        let halves = self.rope.take().expect("a rope str has either data or rope halves");
        let mut out = String::with_capacity(self.header.byte_len);
        let mut stack: Vec<Str> = vec![halves.1.clone(), halves.0.clone()];
        while let Some(s) = stack.pop() {
            if s.is_inline() {
                out.push_str(s.as_str());
                continue;
            }
            let ptr = s.heap_ptr();
            if !unsafe { (*ptr).is_rope } {
                out.push_str(s.as_str_heap());
                continue;
            }
            let node = unsafe { &*(ptr as *const RopeStr) };
            if let Some(d) = node.data.get() {
                out.push_str(d);
                continue;
            }
            let h = node.rope.take().expect("a rope str has either data or rope halves");
            stack.push(h.1.clone());
            stack.push(h.0.clone());
            node.rope.set(Some(h));
        }
        drop(halves);
        out.into_boxed_str()
    }
}

impl From<String> for Str {
    fn from(s: String) -> Str {
        if s.len() <= INLINE_MAX {
            return Str::from_short(&s);
        }
        let n = count_scalars(&s);
        Str::from_owned_with_chars(s, n)
    }
}

impl From<&str> for Str {
    #[inline]
    fn from(s: &str) -> Str {
        Str::new(s)
    }
}

impl PartialEq for Str {
    #[inline]
    fn eq(&self, other: &Str) -> bool {
        let a = unsafe { self.0.bits };
        let b = unsafe { other.0.bits };
        if a == b {
            return true;
        }
        // Canonical invariant: len <= 7 is always inline, len >= 8 is always heap.
        // Thus if either is inline and bits differ, they cannot be equal.
        if ((a | b) & 1) != 0 {
            return false;
        }
        self.eq_heap_slow(other)
    }
}

impl Eq for Str {}

impl PartialEq<str> for Str {
    #[inline]
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Str {
    #[inline]
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

impl Ord for Str {
    /// Byte order of UTF-8 is code-point order, which is Python's `str` order.
    #[inline]
    fn cmp(&self, other: &Str) -> Ordering {
        self.as_str().cmp(other.as_str())
    }
}

impl PartialOrd for Str {
    #[inline]
    fn partial_cmp(&self, other: &Str) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl std::hash::Hash for Str {
    #[inline]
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
    #[inline]
    fn default() -> Str {
        Str::empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sso7_invariants_and_hash_parity() {
        assert_eq!(std::mem::size_of::<Str>(), 8);
        assert!(Str::empty().is_inline());
        assert!(Str::empty().is_empty());
        assert_eq!(Str::empty().as_str(), "");
        assert_eq!(Str::empty().len(), 0);
        assert_eq!(Str::empty().byte_len(), 0);

        let samples = [
            "", "a", "é", "🥔", "qty", "paid", "price", "region", "central", "1234567",
            "order_id", "refunded", "héllo!!", "héllo!!!", "a€b", "🥔🥔", "0123456789abcdef",
        ];
        for &s in &samples {
            let st = Str::new(s);
            assert_eq!(st.is_inline(), s.len() <= INLINE_MAX, "inline mismatch for {s:?}");
            assert_eq!(st.as_str(), s);
            assert_eq!(st.byte_len(), s.len());
            assert_eq!(st.len(), s.chars().count());
            assert_eq!(st.is_ascii(), s.is_ascii());
            assert_eq!(st.py_hash(), hash::str(s.as_bytes()), "hash mismatch for {s:?}");
            let st2 = Str::from(s.to_owned());
            assert_eq!(st, st2);
            assert_eq!(st.py_hash(), st2.py_hash());
            for (i, ch) in s.chars().enumerate() {
                assert_eq!(st.char_at_unchecked(i), ch);
                let one = st.get(i as i64).unwrap();
                assert!(one.is_inline());
                assert_eq!(one.as_str(), ch.to_string());
            }
        }
        // Inline vs heap inequality.
        assert_ne!(Str::new("1234567"), Str::new("12345678"));
        assert_ne!(Str::new("central"), Str::new("centrals"));
        assert_eq!(Str::concat(&Str::new("ab"), &Str::new("cde")), Str::new("abcde"));
        assert!(Str::concat(&Str::new("ab"), &Str::new("cde")).is_inline());
        assert_eq!(Str::concat(&Str::new("abcd"), &Str::new("efgh")), Str::new("abcdefgh"));
        assert!(!Str::concat(&Str::new("abcd"), &Str::new("efgh")).is_inline());
    }

    #[test]
    fn sso7_cross_thread_empty_and_single_char_safe() {
        let handles: Vec<_> = (0..8)
            .map(|t| {
                std::thread::spawn(move || {
                    let mut v = Vec::with_capacity(2000);
                    for i in 0..1000 {
                        v.push(Str::empty());
                        v.push(Str::from_char(char::from_u32(0x20 + ((i + t) % 95) as u32).unwrap()));
                        v.push(Str::new("paid"));
                        v.push(Str::new("central"));
                    }
                    assert!(v.iter().all(|s| s.is_inline()));
                    drop(v);
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
    }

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
