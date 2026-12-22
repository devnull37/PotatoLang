//! Per-thread live-heap meter for sandboxed execution (`ptl_rt::sandbox`).
//!
//! [`crate::profile::Allocator`] reports every allocation, reallocation and release here. While
//! a meter is started on a thread, that thread's net heap bytes, their peak, and whether the
//! peak passed the limit are kept in constant-initialized thread-locals (no allocation, no
//! destructor, so they are safe to touch from inside the allocator). Outside a meter the cost
//! is one relaxed atomic load per allocation.

use std::alloc::{GlobalAlloc, Layout};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct Cells {
    active: Cell<bool>,
    live: Cell<isize>,
    peak: Cell<isize>,
    limit: Cell<isize>,
    over: Cell<bool>,
    /// Free small blocks of this thread, one list per size class (see [`small`]).
    free: [Cell<*mut u8>; CLASSES],
    /// Bytes in `free`.
    kept: Cell<usize>,
}

/// Small blocks: class `c` holds requests of up to `16 c + 8` bytes, the sizes a block of the
/// system allocator has room for.
const CLASSES: usize = 33;
/// Most bytes a thread keeps in its free lists: during a run, and after it.
const KEEP: usize = 1 << 20;
const KEEP_IDLE: usize = 32 << 10;

/// The size class of a layout, when it is small.
#[inline]
pub(crate) fn class(l: Layout) -> Option<usize> {
    (l.size() <= 16 * CLASSES - 8 && l.align() <= 8).then(|| ((l.size() + 7) >> 4).max(1))
}
#[inline]
fn block(class: usize) -> Layout {
    // SAFETY: a small size and a power of two.
    unsafe { Layout::from_size_align_unchecked(16 * class + 8, 8) }
}

/// A small block. During a run it comes from the free list of its class when there is one.
///
/// # Safety
/// `class` comes from [`class`], and `size` is not 0.
#[inline]
pub(crate) unsafe fn small_alloc<A: GlobalAlloc>(a: &A, class: usize, size: usize) -> *mut u8 {
    if HOOKS_ACTIVE.load(Ordering::Relaxed) != 0 {
        let p = METER.try_with(|m| {
            if !m.active.get() {
                return std::ptr::null_mut();
            }
            m.add(size as isize);
            let p = m.free[class].get();
            if !p.is_null() {
                // SAFETY: a block in the list holds the address of the next one.
                m.free[class].set(unsafe { p.cast::<*mut u8>().read() });
                m.kept.set(m.kept.get() - block(class).size());
            }
            p
        });
        if let Ok(p) = p {
            if !p.is_null() {
                return p;
            }
        }
    }
    unsafe { a.alloc(block(class)) }
}

/// Free a block of [`small_alloc`] that was asked for with `size`.
///
/// # Safety
/// `p` is such a block with this `class`, and nothing uses it any more.
#[inline]
pub(crate) unsafe fn small_free<A: GlobalAlloc>(a: &A, p: *mut u8, class: usize, size: usize) {
    if HOOKS_ACTIVE.load(Ordering::Relaxed) != 0 {
        let kept = METER.try_with(|m| {
            if !m.active.get() {
                return false;
            }
            m.add(-(size as isize));
            let kept = m.kept.get() + block(class).size();
            if kept > KEEP {
                return false;
            }
            m.kept.set(kept);
            // SAFETY: the block is free, at least 24 bytes long and aligned to 8.
            unsafe { p.cast::<*mut u8>().write(m.free[class].get()) };
            m.free[class].set(p);
            true
        });
        if kept == Ok(true) {
            return;
        }
    }
    unsafe { a.dealloc(p, block(class)) }
}

/// Give the free small blocks of this thread back to the global allocator's own allocator.
fn release() {
    let _ = METER.try_with(|m| {
        // `active` is off here, so these frees do not come back to the lists
        for class in 1..CLASSES {
            let mut p = m.free[class].replace(std::ptr::null_mut());
            while !p.is_null() {
                // SAFETY: each block of the list came from the global allocator with a layout of
                // this class, holds the address of the next one, and is not in use.
                unsafe {
                    let next = p.cast::<*mut u8>().read();
                    std::alloc::dealloc(p, block(class));
                    p = next;
                }
            }
        }
        m.kept.set(0);
    });
}

/// Empties the free lists when the thread ends.
struct AtExit;
impl Drop for AtExit {
    fn drop(&mut self) {
        release();
    }
}
thread_local! {
    static AT_EXIT: AtExit = const { AtExit };
}

impl Cells {
    #[inline]
    fn add(&self, delta: isize) {
        let live = self.live.get().wrapping_add(delta);
        self.live.set(live);
        if live > self.peak.get() {
            self.peak.set(live);
            if live > self.limit.get() {
                self.over.set(true);
            }
        }
    }
}

thread_local! {
    static METER: Cells = const {
        Cells {
            active: Cell::new(false),
            live: Cell::new(0),
            peak: Cell::new(0),
            limit: Cell::new(isize::MAX),
            over: Cell::new(false),
            free: [const { Cell::new(std::ptr::null_mut()) }; CLASSES],
            kept: Cell::new(0),
        }
    };
}

/// Combined count of active budget meters + profile sessions so `GlobalAlloc`,
/// `budget::is_active`, and `budget::track` check ONE atomic.
static HOOKS_ACTIVE: AtomicUsize = AtomicUsize::new(0);
/// Set once the metering allocator has seen an allocation on a metered thread.
static INSTALLED: AtomicBool = AtomicBool::new(false);

#[inline]
pub(crate) fn hook_add() {
    HOOKS_ACTIVE.fetch_add(1, Ordering::Relaxed);
}
#[inline]
pub(crate) fn hook_sub() {
    HOOKS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
}
#[inline]
pub(crate) fn any_hook_active() -> bool {
    HOOKS_ACTIVE.load(Ordering::Relaxed) != 0
}

/// Run `f` without updating this thread's live-heap meter (used when freeing
/// already-accounted blocks evicted from the thread-local buffer pool).
#[inline]
pub(crate) fn without_metering<R>(f: impl FnOnce() -> R) -> R {
    if HOOKS_ACTIVE.load(Ordering::Relaxed) == 0 {
        return f();
    }
    let was = METER.try_with(|m| m.active.replace(false)).unwrap_or(false);
    let r = f();
    if was {
        let _ = METER.try_with(|m| m.active.set(true));
    }
    r
}

/// The saved meter of a thread (restored when a nested meter stops).
#[derive(Clone, Copy, Debug)]
pub struct Saved {
    active: bool,
    live: isize,
    peak: isize,
    limit: isize,
    over: bool,
}

/// What the meter of this thread has seen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub live: usize,
    pub peak: usize,
    pub limit: usize,
    pub over: bool,
}

/// Start metering this thread from zero against `limit` live bytes.
pub fn start(limit: usize) -> Saved {
    let limit = limit.min(isize::MAX as usize) as isize;
    let _ = AT_EXIT.try_with(|_| ());
    let saved = METER.with(|m| {
        let saved = Saved {
            active: m.active.get(),
            live: m.live.get(),
            peak: m.peak.get(),
            limit: m.limit.get(),
            over: m.over.get(),
        };
        m.live.set(0);
        m.peak.set(0);
        m.limit.set(limit);
        m.over.set(false);
        m.active.set(true);
        saved
    });
    // Single Relaxed RMW: `METER` is thread-local, so program order on the calling
    // thread guarantees visibility to `track()`/`is_active()` without `SeqCst`.
    HOOKS_ACTIVE.fetch_add(1, Ordering::Relaxed);
    saved
}

/// Stop metering this thread and restore what was there before `start`.
pub fn stop(saved: Saved) -> Reading {
    let reading = read();
    let kept = METER.with(|m| {
        m.active.set(saved.active);
        m.live.set(saved.live);
        m.peak.set(saved.peak);
        m.limit.set(saved.limit);
        m.over.set(saved.over);
        m.kept.get()
    });
    HOOKS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
    if kept > KEEP_IDLE && !saved.active {
        release();
    }
    reading
}

/// Restart the live/peak counts at zero (keeps the limit), e.g. after compilation.
pub fn reset() {
    METER.with(|m| {
        if m.active.get() {
            m.live.set(0);
            m.peak.set(0);
            m.over.set(false);
        }
    });
}

/// The meter of this thread (all zero when it is not metered).
pub fn read() -> Reading {
    METER.with(|m| {
        if !m.active.get() {
            return Reading::default();
        }
        Reading {
            live: m.live.get().max(0) as usize,
            peak: m.peak.get().max(0) as usize,
            limit: m.limit.get().max(0) as usize,
            over: m.over.get(),
        }
    })
}

/// Whether this thread's meter saw more live bytes than its limit.
#[inline]
pub fn over() -> bool {
    HOOKS_ACTIVE.load(Ordering::Relaxed) != 0 && METER.with(|m| m.active.get() && m.over.get())
}

/// Whether `bytes` more would pass the limit of this thread's meter.
pub fn would_exceed(bytes: usize) -> Option<Reading> {
    if HOOKS_ACTIVE.load(Ordering::Relaxed) == 0 {
        return None;
    }
    let active = METER.with(|m| m.active.get());
    let r = read();
    (active && r.live.saturating_add(bytes) > r.limit).then_some(r)
}

/// True when the calling thread is inside a started sandbox memory meter.
#[inline]
pub fn is_active() -> bool {
    if HOOKS_ACTIVE.load(Ordering::Relaxed) == 0 {
        return false;
    }
    METER.try_with(|m| m.active.get()).unwrap_or(false)
}

/// Whether the metering allocator is the global allocator (seen working on a metered thread).
pub fn installed() -> bool {
    INSTALLED.load(Ordering::Relaxed)
}

/// Record a change of `delta` heap bytes on this thread (called by the allocator).
#[inline]
pub fn track(delta: isize) {
    if HOOKS_ACTIVE.load(Ordering::Relaxed) == 0 {
        return;
    }
    track_slow(delta);
}

#[inline(never)]
fn track_slow(delta: isize) {
    let _ = METER.try_with(|m| {
        if !m.active.get() {
            return;
        }
        if !INSTALLED.load(Ordering::Relaxed) {
            INSTALLED.store(true, Ordering::Relaxed);
        }
        m.add(delta);
    });
}
