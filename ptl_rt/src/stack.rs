//! How much native stack the current thread has left.
//!
//! Runtimes that recurse on the native stack (VM re-entry through callbacks, walks over nested
//! values) check this before they go deeper, and stop with a fault instead of overflowing. The
//! thread's stack bottom is queried once per thread via `stacker` and cached in a `const`-init
//! TLS `Cell<usize>`, turning every subsequent check into a single pointer subtraction.

#[cfg(not(target_arch = "wasm32"))]
use std::cell::Cell;

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    /// Cached stack bottom address for this thread:
    /// - `usize::MAX`: not queried yet
    /// - `0`: platform could not determine stack bounds
    /// - other: lower bound address of this thread's stack
    static STACK_BOTTOM: Cell<usize> = const { Cell::new(usize::MAX) };
}

#[cfg(not(target_arch = "wasm32"))]
#[cold]
#[inline(never)]
fn init_bottom(sp: usize) -> usize {
    let computed = match stacker::remaining_stack() {
        Some(rem) => sp.saturating_sub(rem).max(1),
        None => 0,
    };
    STACK_BOTTOM.with(|b| b.set(computed));
    computed
}

/// Bytes of native stack left on this thread, when the platform can tell.
#[cfg(not(target_arch = "wasm32"))]
#[inline]
pub fn remaining() -> Option<usize> {
    let local = 0usize;
    let sp = (&local as *const usize) as usize;
    let bottom = STACK_BOTTOM.with(Cell::get);
    let bottom = if bottom == usize::MAX {
        init_bottom(sp)
    } else {
        bottom
    };
    if bottom == 0 {
        return None;
    }
    if sp >= bottom {
        Some(sp - bottom)
    } else {
        // Fallback if execution switched to an alternate/non-contiguous stack.
        stacker::remaining_stack()
    }
}

/// Bytes of native stack left on this thread, when the platform can tell.
#[cfg(target_arch = "wasm32")]
#[inline]
pub fn remaining() -> Option<usize> {
    None
}

/// The lowest address of this thread's stack, when the platform can tell.
pub fn bottom() -> Option<usize> {
    let left = remaining()?;
    let local = 0usize;
    Some(((&local as *const usize) as usize).saturating_sub(left))
}

/// Whether fewer than `bytes` of native stack are left (never, when the platform cannot tell).
#[inline]
pub fn low(bytes: usize) -> bool {
    remaining().is_some_and(|r| r < bytes)
}
