//! A small persistent thread pool (no external crates).
//!
//! `parallel_for(n, f)` runs `f(0..n)` across the workers and the calling
//! thread, and returns when every task has finished. Nested calls from inside
//! a task run serially, so there is no oversubscription.
//!
//! Hot-path dispatch and join are lock-free: workers spin briefly on a
//! generation counter and enter the active job via a single atomic gate CAS,
//! avoiding mutex contention on back-to-back GEMM / elementwise jobs. Workers
//! park on a condvar only after spinning out.
//!
//! The global pool is sized once (`PTL_THREADS`, else the CPU count);
//! [`set_num_threads`] lowers the number of threads that take part in later
//! jobs without restarting the pool. Elementwise kernels go parallel only
//! above [`par_min_elems`] elements (measured crossover; see
//! `benches/kernels.rs`).

use std::cell::Cell;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;

type TaskFn = dyn Fn(usize) + Sync;

#[repr(align(64))]
struct CachePadded<T>(T);

/// Packed `gate` layout:
/// - bits 32..64: low 32 bits of `generation` (prevents ABA between jobs)
/// - bit 31: `OPEN_BIT` (1 while workers may enter the current job)
/// - bits 0..31: active worker count currently executing the job
const OPEN_BIT: u64 = 1u64 << 31;
const ACTIVE_MASK: u64 = OPEN_BIT - 1;
const WORKER_SPIN_ITERS: u32 = 24_000;
const CALLER_SPIN_ITERS: u32 = 16_000;

struct Job {
    f: *const TaskFn,
    n: usize,
    next: CachePadded<AtomicUsize>,
    panicked: AtomicBool,
}

struct Shared {
    /// Monotonic job generation. Incremented by the caller after publishing `job_ptr`/`gate`.
    generation: CachePadded<AtomicU64>,
    /// Packed `(gen_lo32 << 32) | OPEN_BIT | active_workers`.
    gate: CachePadded<AtomicU64>,
    /// Current `*const Job` (valid whenever `OPEN_BIT` is set or `active_workers > 0`).
    job_ptr: CachePadded<AtomicUsize>,
    /// Workers with `index >= max_workers` skip the current job.
    max_workers: CachePadded<AtomicUsize>,
    /// Count of workers currently parked (or entering park) on `work_cv`.
    parked: CachePadded<AtomicUsize>,
    /// True while the caller is parked (or entering park) on `done_cv`.
    caller_parked: CachePadded<AtomicBool>,
    /// Set on `ThreadPool::drop`.
    shutdown: AtomicBool,
    /// Cold-path lock for sleeping/waking workers and the caller.
    park_lock: Mutex<()>,
    work_cv: Condvar,
    done_cv: Condvar,
}

/// Persistent worker pool.
pub struct ThreadPool {
    shared: Arc<Shared>,
    workers: usize,
    run_lock: Mutex<()>,
}

thread_local! {
    static IN_POOL: Cell<bool> = const { Cell::new(false) };
}

#[inline]
fn run_tasks(job: &Job) {
    loop {
        let i = job.next.0.fetch_add(1, Ordering::Relaxed);
        if i >= job.n {
            break;
        }
        // SAFETY: the caller of parallel_for keeps `f` alive until all workers exit `gate`.
        let f = unsafe { &*job.f };
        if catch_unwind(AssertUnwindSafe(|| f(i))).is_err() {
            job.panicked.store(true, Ordering::Relaxed);
        }
    }
}

fn worker(shared: Arc<Shared>, index: usize) {
    IN_POOL.with(|c| c.set(true));
    let mut seen = 0u64;
    loop {
        let mut gen = shared.generation.0.load(Ordering::Acquire);
        if gen == seen {
            let mut spins = 0u32;
            while spins < WORKER_SPIN_ITERS {
                if shared.shutdown.load(Ordering::Relaxed) {
                    return;
                }
                gen = shared.generation.0.load(Ordering::Acquire);
                if gen != seen {
                    break;
                }
                std::hint::spin_loop();
                spins += 1;
            }
            if gen == seen {
                let mut lk = shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
                shared.parked.0.fetch_add(1, Ordering::SeqCst);
                loop {
                    if shared.shutdown.load(Ordering::Acquire) {
                        shared.parked.0.fetch_sub(1, Ordering::Relaxed);
                        return;
                    }
                    gen = shared.generation.0.load(Ordering::SeqCst);
                    if gen != seen {
                        break;
                    }
                    lk = shared.work_cv.wait(lk).unwrap_or_else(|e| e.into_inner());
                }
                shared.parked.0.fetch_sub(1, Ordering::Relaxed);
            }
        }
        seen = gen;
        if index >= shared.max_workers.0.load(Ordering::Acquire) {
            continue;
        }
        // Try to enter the job's gate for this exact generation.
        let gen_hi = (gen as u32 as u64) << 32;
        let mut g = shared.gate.0.load(Ordering::Acquire);
        let entered = loop {
            if (g & !ACTIVE_MASK) != (gen_hi | OPEN_BIT) {
                break false;
            }
            match shared.gate.0.compare_exchange_weak(
                g,
                g + 1,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => break true,
                Err(cur) => g = cur,
            }
        };
        if !entered {
            continue;
        }
        let jobp = shared.job_ptr.0.load(Ordering::Relaxed);
        // SAFETY: `gate` holds our active ref, so the caller cannot return until we decrement it.
        run_tasks(unsafe { &*(jobp as *const Job) });

        // Leave the gate. If the caller already closed `OPEN_BIT` and we were the last worker,
        // wake the caller if it parked on `done_cv`.
        let prev = shared.gate.0.fetch_sub(1, Ordering::SeqCst);
        if (prev & OPEN_BIT) == 0 && (prev & ACTIVE_MASK) == 1 && shared.caller_parked.0.load(Ordering::SeqCst) {
            let _lk = shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
            shared.done_cv.notify_all();
        }
    }
}

impl ThreadPool {
    /// Create a pool that uses `threads` threads in total (including the caller).
    pub fn new(threads: usize) -> ThreadPool {
        let shared = Arc::new(Shared {
            generation: CachePadded(AtomicU64::new(0)),
            gate: CachePadded(AtomicU64::new(0)),
            job_ptr: CachePadded(AtomicUsize::new(0)),
            max_workers: CachePadded(AtomicUsize::new(0)),
            parked: CachePadded(AtomicUsize::new(0)),
            caller_parked: CachePadded(AtomicBool::new(false)),
            shutdown: AtomicBool::new(false),
            park_lock: Mutex::new(()),
            work_cv: Condvar::new(),
            done_cv: Condvar::new(),
        });
        let workers = threads.max(1) - 1;
        for i in 0..workers {
            let s = shared.clone();
            thread::Builder::new()
                .name(format!("ptl-tensor-{i}"))
                .spawn(move || worker(s, i))
                .expect("spawn tensor worker");
        }
        ThreadPool {
            shared,
            workers,
            run_lock: Mutex::new(()),
        }
    }

    /// Total threads that run tasks (workers + caller).
    pub fn threads(&self) -> usize {
        self.workers + 1
    }

    /// Run `f(i)` for every `i` in `0..n`, in parallel. Blocks until done.
    /// Panics in tasks are re-raised here.
    pub fn parallel_for(&self, n: usize, f: &(dyn Fn(usize) + Sync)) {
        self.parallel_for_limited(n, self.workers + 1, f)
    }

    /// Like [`ThreadPool::parallel_for`] with at most `threads` threads
    /// (including the caller).
    pub fn parallel_for_limited(&self, n: usize, threads: usize, f: &(dyn Fn(usize) + Sync)) {
        if n == 0 {
            return;
        }
        if n == 1 || self.workers == 0 || threads <= 1 || IN_POOL.with(|c| c.get()) {
            for i in 0..n {
                f(i);
            }
            return;
        }
        let _run = self.run_lock.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: we do not return before every worker that entered `gate` has exited.
        let fp: *const (dyn Fn(usize) + Sync + '_) = f;
        let fp: *const TaskFn = unsafe { std::mem::transmute(fp) };
        let job = Job {
            f: fp,
            n,
            next: CachePadded(AtomicUsize::new(0)),
            panicked: AtomicBool::new(false),
        };
        let next_gen = self.shared.generation.0.load(Ordering::Relaxed).wrapping_add(1);
        let gen_hi = (next_gen as u32 as u64) << 32;
        let max_w = (threads - 1).min(self.workers);

        // Publish job metadata, open the gate, then bump generation (SeqCst pairs with `parked`).
        self.shared.job_ptr.0.store(&job as *const Job as usize, Ordering::Relaxed);
        self.shared.max_workers.0.store(max_w, Ordering::Relaxed);
        self.shared.gate.0.store(gen_hi | OPEN_BIT, Ordering::Release);
        self.shared.generation.0.store(next_gen, Ordering::SeqCst);

        if self.shared.parked.0.load(Ordering::SeqCst) > 0 {
            let _lk = self.shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
            self.shared.work_cv.notify_all();
        }

        IN_POOL.with(|c| c.set(true));
        run_tasks(&job);
        IN_POOL.with(|c| c.set(false));

        // Close the gate so no late worker can enter this job, then wait for active workers to finish.
        let prev = self.shared.gate.0.fetch_and(!OPEN_BIT, Ordering::SeqCst);
        let mut active = prev & ACTIVE_MASK;
        if active != 0 {
            let mut spins = 0u32;
            while active != 0 && spins < CALLER_SPIN_ITERS {
                std::hint::spin_loop();
                active = self.shared.gate.0.load(Ordering::Acquire) & ACTIVE_MASK;
                spins += 1;
            }
            if active != 0 {
                let mut lk = self.shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
                self.shared.caller_parked.0.store(true, Ordering::SeqCst);
                while (self.shared.gate.0.load(Ordering::SeqCst) & ACTIVE_MASK) != 0 {
                    lk = self.shared.done_cv.wait(lk).unwrap_or_else(|e| e.into_inner());
                }
                self.shared.caller_parked.0.store(false, Ordering::Relaxed);
            }
        }
        self.shared.job_ptr.0.store(0, Ordering::Relaxed);
        if job.panicked.load(Ordering::Relaxed) {
            panic!("a ptl_tensor parallel task panicked");
        }
    }
}

impl Drop for ThreadPool {
    fn drop(&mut self) {
        self.shared.shutdown.store(true, Ordering::SeqCst);
        let _lk = self.shared.park_lock.lock().unwrap_or_else(|e| e.into_inner());
        self.shared.work_cv.notify_all();
    }
}

static GLOBAL: OnceLock<ThreadPool> = OnceLock::new();

/// The process-wide pool. Size: `PTL_THREADS` env var, else the number of CPUs.
pub fn global() -> &'static ThreadPool {
    GLOBAL.get_or_init(|| {
        let n = std::env::var("PTL_THREADS")
            .ok()
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|&n| n > 0)
            .unwrap_or_else(|| thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
        ThreadPool::new(n.min(64))
    })
}

static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);

/// Threads that kernels use: the global pool size, lowered by
/// [`set_num_threads`].
pub fn num_threads() -> usize {
    global().threads().min(LIMIT.load(Ordering::Relaxed))
}

/// Use at most `n` threads (>= 1) in later kernels. Values above the pool
/// size (`PTL_THREADS` or the CPU count at first use) are clamped.
pub fn set_num_threads(n: usize) {
    LIMIT.store(n.max(1), Ordering::Relaxed);
}

/// `parallel_for` on the global pool, using [`num_threads`] threads.
pub fn parallel_for(n: usize, f: &(dyn Fn(usize) + Sync)) {
    global().parallel_for_limited(n, num_threads(), f)
}

/// Default for [`par_min_elems`]. Measured on the dev VPS (AVX2, 8 vCPUs):
/// below ~32k f32 elements a contiguous add is faster on one thread than the
/// pool wake-up and split (see `benches/kernels.rs`, "threshold").
pub const DEFAULT_PAR_MIN_ELEMS: usize = 1 << 15;

static PAR_MIN: AtomicUsize = AtomicUsize::new(DEFAULT_PAR_MIN_ELEMS);

/// Elementwise ops with fewer elements than this stay on one thread.
pub fn par_min_elems() -> usize {
    PAR_MIN.load(Ordering::Relaxed)
}

/// Change the parallel threshold (elements); `usize::MAX` keeps every
/// elementwise op on one thread.
pub fn set_par_min_elems(n: usize) {
    PAR_MIN.store(n.max(1), Ordering::Relaxed);
}

/// Split `0..n` into chunks of at least `min_chunk` and run `f(start, end)` on each.
pub(crate) fn par_range(n: usize, min_chunk: usize, f: impl Fn(usize, usize) + Sync) {
    par_range_aligned(n, min_chunk, 1, f)
}

/// Like [`par_range`], with chunk boundaries at multiples of `align` (element
/// ranges use 64 so parallel writers never share a cache line).
pub(crate) fn par_range_aligned(n: usize, min_chunk: usize, align: usize, f: impl Fn(usize, usize) + Sync) {
    let min_chunk = min_chunk.max(1);
    if n < 2 * min_chunk || IN_POOL.with(|c| c.get()) || crate::budget::is_active() {
        f(0, n);
        return;
    }
    let threads = num_threads();
    if threads <= 1 {
        f(0, n);
        return;
    }
    let chunks = (n / min_chunk).min(threads * 2).max(1);
    let chunk = n.div_ceil(chunks);
    let chunk = chunk.div_ceil(align) * align;
    let chunks = n.div_ceil(chunk);
    parallel_for(chunks, &|i| {
        let s = i * chunk;
        let e = (s + chunk).min(n);
        if s < e {
            f(s, e)
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn runs_every_task_once_and_nests_serially() {
        let pool = ThreadPool::new(4);
        for n in [0usize, 1, 3, 100, 1000] {
            let hits: Vec<AtomicUsize> = (0..n).map(|_| AtomicUsize::new(0)).collect();
            pool.parallel_for(n, &|i| {
                hits[i].fetch_add(1, Ordering::Relaxed);
                // nested call runs inline
                pool.parallel_for(2, &|_| {});
            });
            assert!(hits.iter().all(|h| h.load(Ordering::Relaxed) == 1));
        }
    }

    #[test]
    fn task_panic_is_reraised() {
        let pool = ThreadPool::new(3);
        let r = std::panic::catch_unwind(AssertUnwindSafe(|| {
            pool.parallel_for(16, &|i| {
                if i == 7 {
                    panic!("boom");
                }
            })
        }));
        assert!(r.is_err());
        // pool still usable
        let c = AtomicUsize::new(0);
        pool.parallel_for(16, &|_| {
            c.fetch_add(1, Ordering::Relaxed);
        });
        assert_eq!(c.load(Ordering::Relaxed), 16);
    }

    #[test]
    fn limited_jobs_use_few_threads() {
        let pool = ThreadPool::new(4);
        let names = Mutex::new(std::collections::HashSet::new());
        pool.parallel_for_limited(64, 2, &|_| {
            names.lock().unwrap().insert(thread::current().id());
            std::thread::sleep(std::time::Duration::from_micros(200));
        });
        assert!(names.lock().unwrap().len() <= 2);
    }
}
