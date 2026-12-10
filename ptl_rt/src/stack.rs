//! How much native stack the current thread has left.
//!
//! Runtimes that recurse on the native stack (VM re-entry through callbacks, walks over nested
//! values) check this before they go deeper, and stop with a fault instead of overflowing. The
//! limit comes from the thread itself (`stacker`), so no thread needs a special stack.

/// Bytes of native stack left on this thread, when the platform can tell.
#[cfg(not(target_arch = "wasm32"))]
pub fn remaining() -> Option<usize> {
    stacker::remaining_stack()
}

/// Bytes of native stack left on this thread, when the platform can tell.
#[cfg(target_arch = "wasm32")]
pub fn remaining() -> Option<usize> {
    None
}

/// Whether fewer than `bytes` of native stack are left (never, when the platform cannot tell).
#[inline]
pub fn low(bytes: usize) -> bool {
    remaining().is_some_and(|r| r < bytes)
}
