//! Bounded thread-local intrusive small-object freelist for fixed-size runtime nodes (`Dict`, `Record`).
//!
//! Freed blocks store the intrusive next pointer in their first word (every size class is >= 64B,
//! align 8), so the pool itself performs ZERO metadata allocations and never touches `GlobalAlloc`.
//! Underlying blocks come from `std::alloc::System` and every `alloc`/`dealloc` reports exact
//! size-class byte deltas through `ptl_tensor::budget::track(+size)` / `track(-size)`, keeping
//! sandbox live/peak memory limits (R224) byte-exact and 100% `wasm32`-compatible.

use std::alloc::{self, GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;

const CLASSES: [usize; 4] = [64, 80, 112, 160];
const MAX_CLASS: usize = 160;
const ALIGN: usize = 8;
const MAX_PER_CLASS: u16 = 1024;

struct FreeList {
    head: Cell<*mut u8>,
    len: Cell<u16>,
}

impl FreeList {
    const fn new() -> Self {
        Self {
            head: Cell::new(ptr::null_mut()),
            len: Cell::new(0),
        }
    }
}

struct Pools {
    classes: [FreeList; 4],
}

impl Pools {
    const fn new() -> Self {
        Self {
            classes: [
                FreeList::new(),
                FreeList::new(),
                FreeList::new(),
                FreeList::new(),
            ],
        }
    }
}

impl Drop for Pools {
    fn drop(&mut self) {
        for (idx, list) in self.classes.iter().enumerate() {
            let layout = class_layout(idx);
            let mut cur = list.head.replace(ptr::null_mut());
            list.len.set(0);
            while !cur.is_null() {
                // SAFETY: `cur` came from `System.alloc(layout)` with `size >= 64, align == 8`.
                let next = unsafe { ptr::read(cur as *const *mut u8) };
                unsafe { System.dealloc(cur, layout) };
                cur = next;
            }
        }
    }
}

thread_local! {
    static POOLS: Pools = const { Pools::new() };
}

#[inline(always)]
fn class_index(size: usize) -> Option<usize> {
    if size <= 64 {
        Some(0)
    } else if size <= 80 {
        Some(1)
    } else if size <= 112 {
        Some(2)
    } else if size <= MAX_CLASS {
        Some(3)
    } else {
        None
    }
}

#[inline(always)]
fn class_layout(idx: usize) -> Layout {
    // SAFETY: `CLASSES[idx]` is a non-zero multiple of `ALIGN` (8).
    unsafe { Layout::from_size_align_unchecked(CLASSES[idx], ALIGN) }
}

/// Allocate a block matching `layout` (alignment <= 8).
/// Small blocks (`size <= 160`) come from the bounded TLS freelist and report exact byte deltas
/// to `ptl_tensor::budget::track`; larger blocks delegate to `std::alloc::alloc`.
#[inline]
pub(crate) unsafe fn alloc(layout: Layout) -> *mut u8 {
    debug_assert!(layout.align() <= ALIGN);
    let size = layout.size();
    if let Some(idx) = class_index(size) {
        let class_size = CLASSES[idx];
        let recycled = POOLS
            .try_with(|p| {
                let list = &p.classes[idx];
                let head = list.head.get();
                if !head.is_null() {
                    let next = unsafe { ptr::read(head as *const *mut u8) };
                    list.head.set(next);
                    list.len.set(list.len.get() - 1);
                    Some(head)
                } else {
                    None
                }
            })
            .ok()
            .flatten();
        let ptr = match recycled {
            Some(p) => p,
            None => {
                let cl = class_layout(idx);
                let p = unsafe { System.alloc(cl) };
                if p.is_null() {
                    alloc::handle_alloc_error(cl);
                }
                p
            }
        };
        ptl_tensor::budget::track(class_size as isize);
        ptr
    } else {
        let p = unsafe { alloc::alloc(layout) };
        if p.is_null() {
            alloc::handle_alloc_error(layout);
        }
        p
    }
}

/// Free a block previously returned by [`alloc`] with the exact same `layout`.
#[inline]
pub(crate) unsafe fn dealloc(ptr: *mut u8, layout: Layout) {
    debug_assert!(layout.align() <= ALIGN);
    let size = layout.size();
    if let Some(idx) = class_index(size) {
        let class_size = CLASSES[idx];
        ptl_tensor::budget::track(-(class_size as isize));
        let kept = POOLS
            .try_with(|p| {
                let list = &p.classes[idx];
                let len = list.len.get();
                if len < MAX_PER_CLASS {
                    let old_head = list.head.get();
                    unsafe { ptr::write(ptr as *mut *mut u8, old_head) };
                    list.head.set(ptr);
                    list.len.set(len + 1);
                    true
                } else {
                    false
                }
            })
            .unwrap_or(false);
        if !kept {
            unsafe { System.dealloc(ptr, class_layout(idx)) };
        }
    } else {
        unsafe { alloc::dealloc(ptr, layout) };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slab_recycles_and_meters_exact_bytes() {
        let saved = ptl_tensor::budget::start(1024 * 1024);
        let layout = Layout::from_size_align(104, 8).unwrap(); // class 2 = 112B
        let p1 = unsafe { alloc(layout) };
        let r1 = ptl_tensor::budget::read();
        assert_eq!(r1.live, 112);
        assert_eq!(r1.peak, 112);
        unsafe { dealloc(p1, layout) };
        let r2 = ptl_tensor::budget::read();
        assert_eq!(r2.live, 0);
        assert_eq!(r2.peak, 112);
        // Re-allocating pops from TLS freelist AND still accounts +112B to budget!
        let p2 = unsafe { alloc(layout) };
        assert_eq!(p1, p2);
        let r3 = ptl_tensor::budget::read();
        assert_eq!(r3.live, 112);
        unsafe { dealloc(p2, layout) };
        let r4 = ptl_tensor::budget::read();
        assert_eq!(r4.live, 0);
        ptl_tensor::budget::stop(saved);
    }

    #[test]
    fn slab_trips_memory_budget_limit() {
        let saved = ptl_tensor::budget::start(200);
        let layout = Layout::from_size_align(104, 8).unwrap(); // 112B each
        let p1 = unsafe { alloc(layout) };
        assert!(!ptl_tensor::budget::read().over);
        let p2 = unsafe { alloc(layout) };
        assert!(ptl_tensor::budget::read().over);
        unsafe {
            dealloc(p1, layout);
            dealloc(p2, layout);
        }
        ptl_tensor::budget::stop(saved);
    }
}
