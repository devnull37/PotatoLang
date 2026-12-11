//! A monotonic `Instant` that also works on `wasm32-unknown-unknown`, where
//! `std::time::Instant::now` panics. Native targets use `std::time::Instant` itself; WebAssembly
//! reads a millisecond clock its embedder installs with [`set_wasm_clock`] (until then, time
//! stands still: wall-time budgets never trip, fuel still does).

#[cfg(not(target_arch = "wasm32"))]
pub use std::time::Instant;

#[cfg(target_arch = "wasm32")]
pub use wasm::{set_wasm_clock, Instant};

#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    static SOURCE: AtomicUsize = AtomicUsize::new(0);

    /// Install the embedder's clock: milliseconds since any fixed moment (`performance.now()`
    /// or `Date.now()`).
    pub fn set_wasm_clock(now_ms: fn() -> f64) {
        SOURCE.store(now_ms as usize, Ordering::Relaxed);
    }

    fn now_ns() -> u64 {
        let f = SOURCE.load(Ordering::Relaxed);
        if f == 0 {
            return 0;
        }
        // SAFETY: only `set_wasm_clock` stores here, and it stores a `fn() -> f64`.
        let f: fn() -> f64 = unsafe { std::mem::transmute::<usize, fn() -> f64>(f) };
        let ms = f();
        if ms.is_finite() && ms > 0.0 { (ms * 1e6) as u64 } else { 0 }
    }

    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub struct Instant(u64);

    impl Instant {
        pub fn now() -> Instant {
            Instant(now_ns())
        }
        pub fn elapsed(&self) -> Duration {
            Instant::now().saturating_duration_since(*self)
        }
        pub fn duration_since(&self, earlier: Instant) -> Duration {
            self.saturating_duration_since(earlier)
        }
        pub fn saturating_duration_since(&self, earlier: Instant) -> Duration {
            Duration::from_nanos(self.0.saturating_sub(earlier.0))
        }
        pub fn checked_add(&self, d: Duration) -> Option<Instant> {
            self.0.checked_add(d.as_nanos() as u64).map(Instant)
        }
    }

    impl std::ops::Add<Duration> for Instant {
        type Output = Instant;
        fn add(self, d: Duration) -> Instant {
            Instant(self.0.saturating_add(d.as_nanos() as u64))
        }
    }

    impl std::ops::Sub<Instant> for Instant {
        type Output = Duration;
        fn sub(self, other: Instant) -> Duration {
            self.saturating_duration_since(other)
        }
    }
}
