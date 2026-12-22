//! Per-thread live-heap meter for sandboxed execution (`ptl_rt::sandbox`).
//!
//! [`crate::profile::Allocator`] reports every allocation, reallocation and release here. While
//! a meter is started on a thread, that thread's net heap bytes, their peak, and whether the
//! peak passed the limit are kept in constant-initialized thread-locals (no allocation, no
//! destructor, so they are safe to touch from inside the allocator). Outside a meter the cost
//! is one relaxed atomic load per allocation.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

struct Cells {
    active: Cell<bool>,
    live: Cell<isize>,
    peak: Cell<isize>,
    limit: Cell<isize>,
    over: Cell<bool>,
}

thread_local! {
    static METER: Cells = const {
        Cells {
            active: Cell::new(false),
            live: Cell::new(0),
            peak: Cell::new(0),
            limit: Cell::new(isize::MAX),
            over: Cell::new(false),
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
    METER.with(|m| {
        m.active.set(saved.active);
        m.live.set(saved.live);
        m.peak.set(saved.peak);
        m.limit.set(saved.limit);
        m.over.set(saved.over);
    });
    HOOKS_ACTIVE.fetch_sub(1, Ordering::Relaxed);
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
        let live = m.live.get().wrapping_add(delta);
        m.live.set(live);
        if live > m.peak.get() {
            m.peak.set(live);
            if live > m.limit.get() {
                m.over.set(true);
            }
        }
    });
}
