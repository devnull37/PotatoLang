//! 64-byte aligned owned buffers, the buffer cache, and the dtype-tagged
//! storage enum.
//!
//! Large buffers (>= [`CACHE_MIN_BYTES`]) are returned to a process-wide
//! cache when dropped and reused by the next allocation of the same size, so a
//! training loop that makes the same temporaries every step does not pay page
//! faults again. Fresh allocations come from `calloc`, so big buffers start as
//! lazily zeroed pages instead of being cleared with `memset`.

use crate::dtype::{DType, Pod};
use std::alloc::{alloc, alloc_zeroed, dealloc, handle_alloc_error, Layout};
use std::marker::PhantomData;
use std::mem::MaybeUninit;
use std::ops::{Deref, DerefMut};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

/// Buffer alignment in bytes (one cache line; one AVX-512 register).
pub const ALIGN: usize = 64;

/// Buffers at least this big are cached on drop.
pub const CACHE_MIN_BYTES: usize = 64 * 1024;

/// Default cap on bytes held by the cache (`PTL_BUFFER_CACHE_MB` overrides).
const CACHE_DEFAULT_LIMIT: usize = 256 << 20;

/// Base allocation granularity of `calloc` on the platforms we support.
const MALLOC_ALIGN: usize = 16;

struct Block {
    /// Pointer returned by the allocator (freed with `layout`).
    base: NonNull<u8>,
    layout: Layout,
}
unsafe impl Send for Block {}

impl Block {
    /// Bytes usable after aligning `base` up to `ALIGN`.
    fn aligned(&self) -> NonNull<u8> {
        let p = self.base.as_ptr() as usize;
        let a = (p + ALIGN - 1) & !(ALIGN - 1);
        // SAFETY: a lies inside the allocation (we over-allocate by ALIGN).
        unsafe { NonNull::new_unchecked(a as *mut u8) }
    }
    fn alloc_zeroed_block(bytes: usize) -> Block {
        let layout = Layout::from_size_align(bytes + ALIGN, MALLOC_ALIGN).expect("tensor too large");
        // SAFETY: non-zero size. `alloc_zeroed` with a small alignment is
        // `calloc`, which hands out lazily zeroed pages for big sizes.
        let p = unsafe { alloc_zeroed(layout) };
        let base = NonNull::new(p).unwrap_or_else(|| handle_alloc_error(layout));
        Block { base, layout }
    }
    fn alloc_uninit_block(bytes: usize) -> Block {
        let layout = Layout::from_size_align(bytes + ALIGN, MALLOC_ALIGN).expect("tensor too large");
        // SAFETY: non-zero size. Goes through GlobalAlloc so sandbox memory
        // metering (`crate::budget::track`) sees the exact same byte count.
        let p = unsafe { alloc(layout) };
        let base = NonNull::new(p).unwrap_or_else(|| handle_alloc_error(layout));
        Block { base, layout }
    }
    fn free(self) {
        // SAFETY: base/layout come from `alloc`.
        unsafe { dealloc(self.base.as_ptr(), self.layout) }
    }
}

struct Cache {
    blocks: Vec<(usize, Block)>, // (bytes requested, block); most recent last
    held: usize,
}

static CACHE: Mutex<Cache> = Mutex::new(Cache { blocks: Vec::new(), held: 0 });
static CACHE_LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);

fn cache_limit() -> usize {
    let l = CACHE_LIMIT.load(Ordering::Relaxed);
    if l != usize::MAX {
        return l;
    }
    let l = std::env::var("PTL_BUFFER_CACHE_MB")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .map(|mb| mb << 20)
        .unwrap_or(CACHE_DEFAULT_LIMIT);
    CACHE_LIMIT.store(l, Ordering::Relaxed);
    l
}

/// Set the buffer cache cap in bytes (0 turns caching off and frees the cache).
pub fn set_buffer_cache_limit(bytes: usize) {
    CACHE_LIMIT.store(bytes, Ordering::Relaxed);
    trim_cache(bytes);
    if bytes == 0 {
        drain_thread_pool();
    }
}

/// Bytes currently held by the buffer cache.
pub fn buffer_cache_bytes() -> usize {
    CACHE.lock().unwrap_or_else(|e| e.into_inner()).held
}

fn trim_cache(limit: usize) {
    let mut freed = Vec::new();
    {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        while c.held > limit && !c.blocks.is_empty() {
            let (bytes, b) = c.blocks.remove(0);
            c.held -= bytes;
            freed.push(b);
        }
    }
    freed.into_iter().for_each(Block::free);
}

const TLS_POOL_MIN_BYTES: usize = 4 * 1024;
const TLS_POOL_MAX_BYTES: usize = 256 * 1024;
const TLS_POOL_CAP: usize = 4;

struct TlsPool {
    blocks: Vec<(usize, Block)>,
}

impl Drop for TlsPool {
    fn drop(&mut self) {
        let blocks = std::mem::take(&mut self.blocks);
        crate::budget::without_metering(|| {
            for (_, b) in blocks {
                b.free();
            }
        });
    }
}

thread_local! {
    static BYPASS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static TLS_POOL: std::cell::RefCell<TlsPool> = const { std::cell::RefCell::new(TlsPool { blocks: Vec::new() }) };
}

/// Drain this thread's small-buffer pool (freeing retained blocks without disturbing the budget meter).
pub fn drain_thread_pool() {
    let _ = TLS_POOL.try_with(|p| {
        let blocks = std::mem::take(&mut p.borrow_mut().blocks);
        if !blocks.is_empty() {
            crate::budget::without_metering(|| {
                for (_, b) in blocks {
                    b.free();
                }
            });
        }
    });
}

/// Make this thread neither take buffers from nor return buffers to the process-wide cache.
/// Sandboxes use it so their memory accounting sees every tensor allocation and release.
pub fn set_thread_cache_bypass(on: bool) {
    BYPASS.with(|b| b.set(on));
    if !on {
        drain_thread_pool();
    }
}

fn bypass() -> bool {
    BYPASS.try_with(|b| b.get()).unwrap_or(false)
}

fn tls_take(bytes: usize) -> Option<Block> {
    if !(TLS_POOL_MIN_BYTES..=TLS_POOL_MAX_BYTES).contains(&bytes) || crate::profile::enabled() {
        return None;
    }
    let blk = TLS_POOL.try_with(|p| {
        let mut pool = p.borrow_mut();
        let i = pool.blocks.iter().rposition(|(b, _)| *b == bytes)?;
        Some(pool.blocks.swap_remove(i).1)
    }).ok()??;
    crate::budget::track(blk.layout.size() as isize);
    Some(blk)
}

fn tls_put(bytes: usize, blk: Block) -> Option<Block> {
    if !(TLS_POOL_MIN_BYTES..=TLS_POOL_MAX_BYTES).contains(&bytes)
        || cache_limit() == 0
        || crate::profile::enabled()
    {
        return Some(blk);
    }
    let layout_size = blk.layout.size() as isize;
    let mut slot = Some(blk);
    let stored = TLS_POOL
        .try_with(|p| {
            let mut pool = p.borrow_mut();
            if pool.blocks.len() >= TLS_POOL_CAP {
                let (_, ev) = pool.blocks.remove(0);
                crate::budget::without_metering(|| ev.free());
            }
            if let Some(b) = slot.take() {
                pool.blocks.push((bytes, b));
            }
        })
        .is_ok()
        && slot.is_none();
    if stored {
        crate::budget::track(-layout_size);
        None
    } else {
        slot
    }
}

fn cache_take(bytes: usize) -> Option<Block> {
    if let Some(blk) = tls_take(bytes) {
        return Some(blk);
    }
    if bytes < CACHE_MIN_BYTES || bypass() {
        return None;
    }
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let i = c.blocks.iter().rposition(|(b, _)| *b == bytes)?;
    let (_, blk) = c.blocks.swap_remove(i);
    c.held -= bytes;
    Some(blk)
}

fn cache_put(bytes: usize, blk: Block) {
    let Some(blk) = tls_put(bytes, blk) else {
        return;
    };
    let limit = cache_limit();
    if bytes < CACHE_MIN_BYTES || bytes > limit || bypass() {
        blk.free();
        return;
    }
    {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        c.blocks.push((bytes, blk));
        c.held += bytes;
    }
    trim_cache(limit);
}

/// Owned, 64-byte aligned buffer of `len` elements.
///
/// Only instantiated (crate-internally) for `f32`, `f64`, `i32`, `i64`,
/// `bool` and `u8`, for which the all-zero bit pattern is valid.
pub struct ABuf<T: Copy> {
    ptr: NonNull<T>,
    len: usize,
    block: Option<Block>,
    _m: PhantomData<T>,
}

unsafe impl<T: Copy + Send> Send for ABuf<T> {}
unsafe impl<T: Copy + Sync> Sync for ABuf<T> {}

impl<T: Copy> ABuf<T> {
    fn bytes(len: usize) -> usize {
        len.checked_mul(std::mem::size_of::<T>()).expect("tensor too large")
    }

    pub(crate) fn empty() -> Self {
        ABuf { ptr: NonNull::dangling(), len: 0, block: None, _m: PhantomData }
    }

    fn from_block(block: Block, len: usize) -> Self {
        ABuf { ptr: block.aligned().cast(), len, block: Some(block), _m: PhantomData }
    }

    /// Allocate `len` zeroed elements.
    pub(crate) fn zeroed(len: usize) -> Self {
        let bytes = Self::bytes(len);
        if bytes == 0 {
            return Self::empty();
        }
        if let Some(b) = cache_take(bytes) {
            // SAFETY: the block holds at least `bytes` bytes past `aligned()`.
            unsafe { std::ptr::write_bytes(b.aligned().as_ptr(), 0, bytes) };
            return Self::from_block(b, len);
        }
        Self::from_block(Block::alloc_zeroed_block(bytes), len)
    }

    pub(crate) fn from_slice(s: &[T]) -> Self {
        let bytes = Self::bytes(s.len());
        crate::copies::record("buffer import", "copy from host slice", bytes);
        if bytes == 0 {
            return Self::empty();
        }
        let b = cache_take(bytes).unwrap_or_else(|| Block::alloc_uninit_block(bytes));
        // SAFETY: `b.aligned()` holds at least `s.len()` elements of `T`, non-overlapping with `s`.
        unsafe {
            std::ptr::copy_nonoverlapping(s.as_ptr(), b.aligned().as_ptr().cast::<T>(), s.len());
        }
        Self::from_block(b, s.len())
    }

    pub(crate) fn filled(len: usize, v: T) -> Self {
        let bytes = Self::bytes(len);
        if bytes == 0 {
            return Self::empty();
        }
        let b = cache_take(bytes).unwrap_or_else(|| Block::alloc_uninit_block(bytes));
        let dst = b.aligned().as_ptr().cast::<MaybeUninit<T>>();
        // SAFETY: `dst` is valid for `len` uninitialized `T` elements; every element is written
        // before creating the initialized `ABuf`.
        unsafe {
            let slice = std::slice::from_raw_parts_mut(dst, len);
            slice.fill(MaybeUninit::new(v));
        }
        Self::from_block(b, len)
    }

    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Uninitialized, 64-byte aligned buffer for `Pod` elements.
///
/// Allocated via `std::alloc::alloc` (no redundant `calloc` zeroing on `< 128 KiB`
/// temporaries) while still going through `GlobalAlloc` so sandbox memory limits
/// (`crate::budget::track`) account for every byte identically.
pub(crate) struct ABufUninit<T: Pod> {
    ptr: NonNull<MaybeUninit<T>>,
    len: usize,
    block: Option<Block>,
}

impl<T: Pod> ABufUninit<T> {
    #[inline]
    pub(crate) fn new(len: usize) -> Self {
        let bytes = ABuf::<T>::bytes(len);
        if bytes == 0 {
            return Self {
                ptr: NonNull::dangling(),
                len: 0,
                block: None,
            };
        }
        let b = cache_take(bytes).unwrap_or_else(|| Block::alloc_uninit_block(bytes));
        Self {
            ptr: b.aligned().cast(),
            len,
            block: Some(b),
        }
    }

    #[inline]
    pub(crate) fn as_mut_ptr(&mut self) -> *mut T {
        self.ptr.as_ptr().cast::<T>()
    }

    /// Promote to an initialized `ABuf<T>`.
    ///
    /// # Safety
    /// Every element in `0..self.len` must have been initialized.
    #[inline]
    pub(crate) unsafe fn assume_init(mut self) -> ABuf<T> {
        let ptr = self.ptr.cast::<T>();
        let len = self.len;
        let block = self.block.take();
        ABuf {
            ptr,
            len,
            block,
            _m: PhantomData,
        }
    }
}

impl<T: Pod> Drop for ABufUninit<T> {
    fn drop(&mut self) {
        if let Some(b) = self.block.take() {
            cache_put(ABuf::<T>::bytes(self.len), b);
        }
    }
}

impl<T: Pod> ABuf<T> {
    /// Allocate `len` elements whose values are unspecified (zeros or stale
    /// values from a reused buffer). The caller overwrites every element.
    pub(crate) fn for_overwrite(len: usize) -> Self {
        let bytes = Self::bytes(len);
        if bytes == 0 {
            return Self::empty();
        }
        match cache_take(bytes) {
            Some(b) => Self::from_block(b, len),
            None => Self::from_block(Block::alloc_zeroed_block(bytes), len),
        }
    }

    /// Allocate `len` uninitialized elements, populate them via `f(ptr)` without
    /// redundant zeroing, and return the initialized buffer.
    ///
    /// # Safety
    /// `f` must initialize all `len` elements at the supplied pointer before returning.
    #[inline]
    pub(crate) unsafe fn from_uninit_fn(len: usize, f: impl FnOnce(*mut T)) -> Self {
        let mut buf = ABufUninit::<T>::new(len);
        if len > 0 {
            f(buf.as_mut_ptr());
        }
        buf.assume_init()
    }

    /// Reinterpret this 64-byte aligned buffer as an `ABuf<U>` of the exact same element width.
    ///
    /// # Safety
    /// Caller must overwrite or have already written valid `U` values; `size_of::<T>() == size_of::<U>()`.
    #[inline]
    pub(crate) unsafe fn into_transmuted<U: Pod>(mut self) -> ABuf<U> {
        debug_assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<U>());
        let ptr = self.ptr.cast::<U>();
        let len = self.len;
        let block = self.block.take();
        ABuf {
            ptr,
            len,
            block,
            _m: PhantomData,
        }
    }
}

impl<T: Copy> Drop for ABuf<T> {
    fn drop(&mut self) {
        if let Some(b) = self.block.take() {
            cache_put(Self::bytes(self.len), b);
        }
    }
}

impl<T: Copy> Deref for ABuf<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }
}

impl<T: Copy> DerefMut for ABuf<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }
}

impl<T: Copy> Clone for ABuf<T> {
    fn clone(&self) -> Self {
        let bytes = Self::bytes(self.len);
        crate::copies::record("buffer clone", "owned storage copy", bytes);
        if bytes == 0 {
            return Self::empty();
        }
        let b = cache_take(bytes).unwrap_or_else(|| Block::alloc_uninit_block(bytes));
        // SAFETY: both slices are valid for `self.len` elements and disjoint.
        unsafe {
            std::ptr::copy_nonoverlapping(self.ptr.as_ptr(), b.aligned().as_ptr().cast::<T>(), self.len);
        }
        Self::from_block(b, self.len)
    }
}

/// Dtype-tagged storage shared (via `Arc`) by tensors and their views.
#[derive(Clone)]
pub enum Storage {
    F32(ABuf<f32>),
    F64(ABuf<f64>),
    I32(ABuf<i32>),
    I64(ABuf<i64>),
    Bool(ABuf<bool>),
}

impl Storage {
    pub fn dtype(&self) -> DType {
        match self {
            Storage::F32(_) => DType::F32,
            Storage::F64(_) => DType::F64,
            Storage::I32(_) => DType::I32,
            Storage::I64(_) => DType::I64,
            Storage::Bool(_) => DType::Bool,
        }
    }
    pub fn len(&self) -> usize {
        match self {
            Storage::F32(b) => b.len(),
            Storage::F64(b) => b.len(),
            Storage::I32(b) => b.len(),
            Storage::I64(b) => b.len(),
            Storage::Bool(b) => b.len(),
        }
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// Address of element 0 (for alignment checks and FFI).
    pub fn as_ptr(&self) -> *const u8 {
        match self {
            Storage::F32(b) => b.as_ptr() as *const u8,
            Storage::F64(b) => b.as_ptr() as *const u8,
            Storage::I32(b) => b.as_ptr() as *const u8,
            Storage::I64(b) => b.as_ptr() as *const u8,
            Storage::Bool(b) => b.as_ptr() as *const u8,
        }
    }
}

/// `*mut T` that may be shared with pool workers. Callers guarantee disjoint writes.
#[derive(Clone, Copy)]
pub(crate) struct SyncPtr<T>(pub *mut T);
unsafe impl<T> Send for SyncPtr<T> {}
unsafe impl<T> Sync for SyncPtr<T> {}
impl<T> SyncPtr<T> {
    #[inline(always)]
    pub fn get(self) -> *mut T {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aligned_zeroed_and_reused() {
        for n in [0usize, 1, 7, 1000, 100_000] {
            let b = ABuf::<f32>::zeroed(n);
            if n > 0 {
                assert_eq!(b.as_ptr() as usize % ALIGN, 0);
            }
            assert!(b.iter().all(|&v| v == 0.0));
        }
        // A dropped big buffer is reused, and `zeroed` clears stale values.
        let n = CACHE_MIN_BYTES; // f64: 8x the threshold
        let mut a = ABuf::<f64>::for_overwrite(n);
        a.fill(3.0);
        drop(a);
        let z = ABuf::<f64>::zeroed(n);
        assert!(z.iter().all(|&v| v == 0.0));
        let bools = ABuf::<bool>::zeroed(n * 8);
        assert!(bools.iter().all(|&v| !v));
    }
}
