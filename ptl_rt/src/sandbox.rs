//! Sandbox: deny-by-default capabilities and hard resource budgets shared by every tier.
//!
//! One [`SandboxState`] describes one sandboxed execution. [`enter`] installs it on the current
//! thread; while it is installed:
//!
//! - every builtin call passes [`check_builtin`] (from `Runtime::call_with`), so an effect that
//!   the [`CapabilityPolicy`] does not grant fails with **R222** before it touches the host;
//! - the VM and the JIT meter work with [`grant`]/[`refund`] (fuel, **R223**) and poll the
//!   memory (**R224**) and wall-time (**R225**) budgets at every fuel refill and builtin return;
//! - [`SandboxHost`] serves files from an in-memory [`VirtualFs`], caps output (**R226**),
//!   virtualizes the clock in deterministic mode and forwards `tool_call` to the embedder.
//!
//! Memory is measured by [`TrackingAllocator`] (`ptl_tensor::profile::Allocator`, which the
//! `potato` binary installs as its global allocator; embedders install it with
//! `#[global_allocator]`): it counts the live heap bytes of each sandboxed thread. Large single
//! allocations (`"a" * n`, list repetition, tensor constructors, virtual file writes) are
//! refused up front with [`reserve`], so they fail with R224 instead of asking the OS for the
//! memory. A budget fault is sticky: once tripped, every later check fails with the same fault.

use crate::builtins::host::Host;
use crate::builtins::Keywords;
use crate::{Fault, RtResult, Value};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, AtomicUsize, Ordering};
use ptl_tensor::budget;
use std::sync::{Arc, Mutex, OnceLock};
use crate::clock::Instant;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Capability denied (a side effect the policy does not grant).
pub const CAPABILITY_DENIED: &str = "R222";
/// The fuel budget (VM instructions on back-edges and calls, JIT loop/call ticks) ran out.
pub const FUEL_EXHAUSTED: &str = "R223";
/// The live heap of the sandboxed execution passed its memory budget.
pub const MEMORY_EXCEEDED: &str = "R224";
/// The execution ran longer than its wall-time budget (or its virtual sleep budget).
pub const TIME_EXCEEDED: &str = "R225";
/// The program printed more than its output budget.
pub const OUTPUT_EXCEEDED: &str = "R226";

/// True for the budget codes, which exit with code 4 (limit) like I700-I702.
pub fn is_limit_code(code: &str) -> bool {
    matches!(code, FUEL_EXHAUSTED | MEMORY_EXCEEDED | TIME_EXCEEDED | OUTPUT_EXCEEDED)
}

// ---------------------------------------------------------------------------------------------
// policy

/// One class of ambient authority. Everything not listed is pure or virtualized.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Capability {
    /// The real host filesystem (paths outside the virtual filesystem, directory listing,
    /// probing, copying, temp directories, the current directory).
    Filesystem,
    /// Environment variables.
    Env,
    /// `subprocess.run`.
    Subprocess,
    /// `requests.*` (all hosts, or the hosts in `allowed_http_hosts`).
    Network,
    /// `py_import`, `py_eval`, `extern` FFI declarations and calls, `ffi_*` buffers.
    Native,
    /// `spawn`, `par_map`, `par_for`.
    Threads,
    /// An effectful builtin without a sandbox classification (always denied).
    Unclassified,
}

impl Capability {
    pub fn name(self) -> &'static str {
        match self {
            Capability::Filesystem => "filesystem",
            Capability::Env => "env",
            Capability::Subprocess => "subprocess",
            Capability::Network => "network",
            Capability::Native => "native",
            Capability::Threads => "threads",
            Capability::Unclassified => "unclassified",
        }
    }
}

/// Which ambient authority a sandboxed program has. The default denies everything.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CapabilityPolicy {
    pub filesystem: bool,
    pub env: bool,
    pub subprocess: bool,
    /// Any HTTP(S) host. When false, `allowed_http_hosts` still grants the hosts it lists.
    pub network: bool,
    /// Exact host names (`api.example.com`) or wildcard suffixes (`*.example.com`).
    pub allowed_http_hosts: Vec<String>,
    pub native: bool,
    /// Threads inherit the sandbox and share its budgets.
    pub threads: bool,
}

impl CapabilityPolicy {
    pub fn deny_all() -> Self {
        Self::default()
    }
    pub fn allow_all() -> Self {
        CapabilityPolicy {
            filesystem: true,
            env: true,
            subprocess: true,
            network: true,
            allowed_http_hosts: vec![],
            native: true,
            threads: true,
        }
    }
    pub fn grants(&self, c: Capability) -> bool {
        match c {
            Capability::Filesystem => self.filesystem,
            Capability::Env => self.env,
            Capability::Subprocess => self.subprocess,
            Capability::Network => self.network,
            Capability::Native => self.native,
            Capability::Threads => self.threads,
            Capability::Unclassified => false,
        }
    }
    /// Whether an HTTP request to `url` is allowed (scheme must be http or https).
    pub fn allows_url(&self, url: &str) -> bool {
        let Some(host) = url_host(url) else { return false };
        if self.network {
            return true;
        }
        self.allowed_http_hosts.iter().any(|pattern| {
            let pattern = pattern.trim().to_ascii_lowercase();
            match pattern.strip_prefix("*.") {
                Some(suffix) => host.len() > suffix.len() && host.ends_with(&format!(".{suffix}")),
                None => host == pattern,
            }
        })
    }
}

/// The lower-cased host of an `http://` or `https://` URL (no user info, no port).
///
/// The parse is strict, so no HTTP client can read another host out of a URL this accepts:
/// `None` for control characters, spaces or `\` anywhere (WHATWG parsers drop tabs and
/// newlines and read `\` as `/`), a non-ASCII authority, more than one `@`, user info with
/// characters outside RFC 3986, a port that is not 0-65535, an IPv6 literal with anything but
/// a port after it, or a host name with an empty label (`a..b`, a trailing dot), a label over
/// 63 bytes or characters other than letters, digits, `-` and `_` (so no `%` escapes).
pub fn url_host(url: &str) -> Option<String> {
    if url.bytes().any(|b| b <= b' ' || b == 0x7f || b == b'\\') {
        return None;
    }
    let scheme = |prefix: &str| url.get(..prefix.len()).filter(|p| p.eq_ignore_ascii_case(prefix)).map(|_| &url[prefix.len()..]);
    let rest = scheme("https://").or_else(|| scheme("http://"))?;
    let authority = &rest[..rest.find(['/', '?', '#']).unwrap_or(rest.len())];
    if !authority.is_ascii() {
        return None;
    }
    let host_port = match authority.split_once('@') {
        Some((userinfo, host_port)) => {
            let ok = |b: u8| b.is_ascii_alphanumeric() || b"-._~%!$&'()*+,;=:".contains(&b);
            if !userinfo.bytes().all(ok) {
                return None; // a second `@` among them
            }
            host_port
        }
        None => authority,
    };
    let (host, port) = match host_port.strip_prefix('[') {
        Some(v6) => {
            let (addr, after) = v6.split_once(']')?;
            addr.parse::<std::net::Ipv6Addr>().ok()?;
            let port = if after.is_empty() { None } else { Some(after.strip_prefix(':')?) };
            (addr, port)
        }
        None => {
            let (host, port) = match host_port.split_once(':') {
                Some((h, p)) => (h, Some(p)),
                None => (host_port, None),
            };
            let label_ok = |l: &str| (1..=63).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            if host.len() > 253 || !host.split('.').all(label_ok) {
                return None;
            }
            (host, port)
        }
    };
    // `host:` (empty port) means the default port.
    if let Some(p) = port {
        if !p.is_empty() && !(p.len() <= 5 && p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u32>().is_ok_and(|n| n <= 65535)) {
            return None;
        }
    }
    Some(host.to_ascii_lowercase())
}

/// Hard budgets. `None` means unlimited.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SandboxLimits {
    /// VM back-edges/calls plus JIT loop iterations/calls.
    pub fuel: Option<u64>,
    /// Active execution time (time spent suspended in a host tool is not counted).
    pub wall_time: Option<Duration>,
    /// Live heap bytes of the execution (peak is reported).
    pub memory_bytes: Option<usize>,
    /// Bytes written by `print` and friends.
    pub output_bytes: Option<usize>,
}

/// Everything one sandboxed execution needs to know.
#[derive(Clone, Debug, PartialEq)]
pub struct SandboxConfig {
    pub capabilities: CapabilityPolicy,
    pub limits: SandboxLimits,
    /// Fixed RNG seed, virtual clock, `time.sleep` advances the virtual clock.
    pub deterministic: bool,
    /// Total virtual seconds `time.sleep` may advance in deterministic mode.
    pub max_virtual_sleep: f64,
}

impl Default for SandboxConfig {
    fn default() -> Self {
        SandboxConfig {
            capabilities: CapabilityPolicy::deny_all(),
            limits: SandboxLimits::default(),
            deterministic: true,
            max_virtual_sleep: 60.0,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// state

/// The shared, thread-safe state of one sandboxed execution.
#[derive(Debug)]
pub struct SandboxState {
    pub config: SandboxConfig,
    /// The start of the wall clock in [`mono_ns`] (0: not started), and `coarse_ns()` at the
    /// same moment. The clock starts lazily, at the first poll, pause, elapsed-time read or
    /// explicit [`SandboxState::start_clock`] after `new`/`reset`, so a short run that never
    /// polls reads no clock at all (see [`grant_initial`] for the one poll that does not start
    /// it). Plain atomics, not a `OnceLock`: starting the clock is on every timed run's path.
    start_ns: AtomicU64,
    coarse_start: AtomicU64,
    /// Total paused time and the start of the current pause (guarded writes; `elapsed` reads
    /// the two mirrors below without locking).
    paused: Mutex<(Duration, Option<Instant>)>,
    /// Nanoseconds paused before the current pause.
    paused_total_ns: AtomicU64,
    /// Nanoseconds since `start` when the current pause began (`NOT_PAUSED` when running).
    paused_since_ns: AtomicU64,
    /// Set once `tripped` holds a fault (so `poll` locks nothing on the fast path).
    has_tripped: AtomicBool,
    /// Set once `denied` is non-empty (so `counters` skips the `denied` mutex on clean runs).
    has_denied: AtomicBool,
    fuel_used: AtomicU64,
    output_bytes: AtomicUsize,
    memory_peak: AtomicUsize,
    tripped: Mutex<Option<Fault>>,
    denied: Mutex<Vec<String>>,
    cancelled: AtomicBool,
    log_level: AtomicU8,
    /// Compiled regular expressions of this execution: their memory counts for it, whatever
    /// other programs in the process used before.
    patterns: Mutex<HashMap<String, regex::Regex>>,
}

/// A snapshot of what an execution used so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub fuel_used: u64,
    pub memory_peak_bytes: usize,
    pub output_bytes: usize,
    pub elapsed: Duration,
    pub capabilities_denied: Vec<String>,
}

impl SandboxState {
    pub fn new(config: SandboxConfig) -> Arc<Self> {
        Arc::new(SandboxState {
            config,
            start_ns: AtomicU64::new(0),
            coarse_start: AtomicU64::new(0),
            paused: Mutex::new((Duration::ZERO, None)),
            paused_total_ns: AtomicU64::new(0),
            paused_since_ns: AtomicU64::new(NOT_PAUSED),
            has_tripped: AtomicBool::new(false),
            has_denied: AtomicBool::new(false),
            fuel_used: AtomicU64::new(0),
            output_bytes: AtomicUsize::new(0),
            memory_peak: AtomicUsize::new(0),
            tripped: Mutex::new(None),
            denied: Mutex::new(Vec::new()),
            cancelled: AtomicBool::new(false),
            log_level: AtomicU8::new(30),
            patterns: Mutex::new(HashMap::new()),
        })
    }
    /// Start a new execution on this state, in place: clocks, fuel, output, memory peak,
    /// sticky fault, denied capabilities, cancellation and log level are exactly as
    /// [`SandboxState::new`] leaves them; the config stays. Reusing a state saves the
    /// allocation of a new one. Needs exclusive access (`Arc::get_mut`), so no thread or
    /// guard of an earlier execution can still see it.
    pub fn reset(&mut self) {
        *self.start_ns.get_mut() = 0;
        *self.coarse_start.get_mut() = 0;
        *self.paused.get_mut().unwrap_or_else(|p| p.into_inner()) = (Duration::ZERO, None);
        *self.paused_total_ns.get_mut() = 0;
        *self.paused_since_ns.get_mut() = NOT_PAUSED;
        *self.has_tripped.get_mut() = false;
        let had_denied = *self.has_denied.get_mut();
        *self.has_denied.get_mut() = false;
        *self.fuel_used.get_mut() = 0;
        *self.output_bytes.get_mut() = 0;
        *self.memory_peak.get_mut() = 0;
        *self.patterns.get_mut().unwrap_or_else(|p| p.into_inner()) = HashMap::new();
        *self.tripped.get_mut().unwrap_or_else(|p| p.into_inner()) = None;
        if had_denied {
            self.denied.get_mut().unwrap_or_else(|p| p.into_inner()).clear();
        }
        *self.cancelled.get_mut() = false;
        *self.log_level.get_mut() = 30;
    }
    /// Start the wall clock now unless it already runs (receipts that report the elapsed time
    /// start it before the program runs).
    #[inline]
    pub fn start_clock(&self) {
        self.clock();
    }
    /// Whether the wall clock runs.
    #[inline]
    fn clock_started(&self) -> bool {
        self.start_ns.load(Ordering::Acquire) != 0
    }
    /// `(start in mono_ns, coarse_ns at the start)`, starting the clock now if needed.
    #[inline]
    fn clock(&self) -> (u64, u64) {
        let start = self.start_ns.load(Ordering::Acquire);
        if start != 0 {
            return (start, self.coarse_start.load(Ordering::Acquire));
        }
        self.start_clock_now()
    }
    #[cold]
    fn start_clock_now(&self) -> (u64, u64) {
        let coarse = coarse_ns();
        let now = mono_ns();
        // The first thread to start it wins. A reader that sees the start before the coarse
        // start gets 0 there: its coarse check then confirms with the precise clock.
        match self.start_ns.compare_exchange(0, now, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                self.coarse_start.store(coarse, Ordering::Release);
                (now, coarse)
            }
            Err(start) => (start, self.coarse_start.load(Ordering::Acquire)),
        }
    }
    /// Active time: wall time since the start, minus the time spent paused.
    pub fn elapsed(&self) -> Duration {
        let start = self.clock().0;
        let now = Duration::from_nanos(mono_ns().saturating_sub(start));
        let now_ns = now.as_nanos() as u64;
        let since = self.paused_since_ns.load(Ordering::Acquire);
        let mut paused = self.paused_total_ns.load(Ordering::Acquire);
        if since != NOT_PAUSED {
            paused += now_ns.saturating_sub(since);
        }
        now.saturating_sub(Duration::from_nanos(paused))
    }
    /// Stop the wall-time clock (the execution waits for its host).
    pub fn pause(&self) {
        let mut p = self.paused.lock().unwrap();
        if p.1.is_none() {
            let start = self.clock().0;
            let now = Instant::now();
            p.1 = Some(now);
            self.paused_since_ns.store(mono_ns().saturating_sub(start), Ordering::Release);
        }
    }
    pub fn resume(&self) {
        let mut p = self.paused.lock().unwrap();
        if let Some(since) = p.1.take() {
            p.0 += since.elapsed();
            self.paused_total_ns.store(p.0.as_nanos() as u64, Ordering::Release);
            self.paused_since_ns.store(NOT_PAUSED, Ordering::Release);
        }
    }
    /// Ask the execution to stop: every later check fails.
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn usage(&self) -> Usage {
        Usage { elapsed: self.elapsed(), ..self.counters() }
    }
    /// [`SandboxState::usage`] without the clock read (`elapsed` is zero).
    pub fn counters(&self) -> Usage {
        let capabilities_denied = if self.has_denied.load(Ordering::Acquire) {
            self.denied.lock().unwrap().clone()
        } else {
            Vec::new()
        };
        Usage {
            fuel_used: self.fuel_used.load(Ordering::SeqCst),
            memory_peak_bytes: self.memory_peak.load(Ordering::SeqCst),
            output_bytes: self.output_bytes.load(Ordering::SeqCst),
            elapsed: Duration::ZERO,
            capabilities_denied,
        }
    }
    /// The first budget or capability fault, if any (sticky).
    pub fn tripped(&self) -> Option<Fault> {
        if !self.has_tripped.load(Ordering::Acquire) {
            return None;
        }
        self.tripped.lock().unwrap().clone()
    }
    /// Record a sticky fault and return it (the first one wins).
    pub fn trip(&self, f: Fault) -> Fault {
        let mut t = self.tripped.lock().unwrap();
        let f = t.get_or_insert(f).clone();
        self.has_tripped.store(true, Ordering::Release);
        f
    }
    fn deny(&self, c: Capability, what: &str) -> Fault {
        let entry = format!("{}:{what}", c.name());
        {
            let mut d = self.denied.lock().unwrap();
            if !d.contains(&entry) {
                d.push(entry);
            }
            self.has_denied.store(true, Ordering::Release);
        }
        let hint = match c {
            Capability::Unclassified => "this builtin has no sandbox classification and is always denied".to_string(),
            _ => format!("the sandbox policy does not grant the `{}` capability", c.name()),
        };
        Fault::new(CAPABILITY_DENIED, format!("capability denied: {what} needs {}", c.name())).with_hint(hint)
    }
    fn note_peak(&self, peak: usize) {
        if peak > self.memory_peak.load(Ordering::Relaxed) {
            self.memory_peak.fetch_max(peak, Ordering::SeqCst);
        }
    }
    fn poll(&self) -> RtResult<()> {
        self.poll_budgets()?;
        if let Some(limit) = self.config.limits.wall_time {
            // The coarse clock is several times cheaper than `Instant::now` (polls run after
            // every builtin call); a coarse hit is confirmed with the precise clock.
            let coarse = Duration::from_nanos(coarse_ns().saturating_sub(self.clock().1))
                .saturating_sub(Duration::from_nanos(self.paused_total_ns.load(Ordering::Acquire)));
            if coarse + COARSE_SLACK > limit && self.elapsed() > limit {
                return Err(self.trip(
                    Fault::new(TIME_EXCEEDED, format!("wall-time limit of {} ms exceeded", limit.as_millis()))
                        .with_hint("bound the loop, or raise the sandbox timeout deliberately"),
                ));
            }
        }
        Ok(())
    }
    /// [`SandboxState::poll`] without the wall-time check: sticky faults, cancellation, memory.
    fn poll_budgets(&self) -> RtResult<()> {
        if let Some(f) = self.tripped() {
            return Err(f);
        }
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(self.trip(Fault::new(TIME_EXCEEDED, "the sandboxed execution was cancelled by its host")));
        }
        let meter = budget::read();
        self.note_peak(meter.peak);
        if meter.over {
            return Err(self.trip(memory_fault(self.config.limits.memory_bytes.unwrap_or(0), meter.peak)));
        }
        Ok(())
    }
}

const NOT_PAUSED: u64 = u64::MAX;
/// More than the resolution of the coarse clock (one kernel tick, at most 10 ms).
const COARSE_SLACK: Duration = Duration::from_millis(20);

/// A cheap monotonic clock in nanoseconds (`CLOCK_MONOTONIC_COARSE` on Linux: a vDSO read with
/// no timer access, at tick resolution). Only differences are meaningful.
#[cfg(all(target_os = "linux", target_pointer_width = "64"))]
fn coarse_ns() -> u64 {
    #[repr(C)]
    struct Timespec {
        sec: i64,
        nsec: i64,
    }
    unsafe extern "C" {
        fn clock_gettime(clock: i32, tp: *mut Timespec) -> i32;
    }
    const CLOCK_MONOTONIC_COARSE: i32 = 6;
    let mut t = Timespec { sec: 0, nsec: 0 };
    // SAFETY: `t` is a valid, writable timespec for this target.
    if unsafe { clock_gettime(CLOCK_MONOTONIC_COARSE, &mut t) } != 0 {
        return fallback_ns();
    }
    (t.sec as u64).wrapping_mul(1_000_000_000).wrapping_add(t.nsec as u64)
}

#[cfg(not(all(target_os = "linux", target_pointer_width = "64")))]
fn coarse_ns() -> u64 {
    fallback_ns()
}

/// The precise monotonic clock (`Instant`) in nanoseconds since a process-wide epoch, plus 1
/// (so 0 never names a moment).
fn mono_ns() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
}

fn fallback_ns() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH.get_or_init(Instant::now).elapsed().as_nanos() as u64
}

fn memory_fault(limit: usize, used: usize) -> Fault {
    Fault::new(MEMORY_EXCEEDED, format!("memory budget of {limit} bytes exceeded (needs at least {used} bytes)"))
        .with_hint("process smaller pieces, or raise the sandbox memory limit deliberately")
}

thread_local! {
    /// Raw pointer to the currently active `SandboxState` on this thread (null when outside a
    /// sandbox). Every non-null pointer is kept alive by an owning `Arc<SandboxState>` inside a
    /// live `SandboxGuard` or `SandboxRefGuard` on this thread's stack.
    static CURRENT: Cell<*const SandboxState> = const { Cell::new(std::ptr::null()) };
}

/// While alive, the sandbox stays installed on this thread.
pub struct SandboxGuard {
    previous: *const SandboxState,
    previous_meter: Option<budget::Saved>,
    state: Arc<SandboxState>,
}

/// Borrowed guard for inline reusable runners (avoids `Arc::clone` / `Arc::drop` atomics).
pub struct SandboxRefGuard<'a> {
    previous: *const SandboxState,
    previous_meter: Option<budget::Saved>,
    state: &'a Arc<SandboxState>,
}

/// Install a new sandbox on the current thread.
pub fn enter(config: SandboxConfig) -> SandboxGuard {
    let state = SandboxState::new(config);
    state.start_clock();
    attach(state)
}

/// Install an existing sandbox on the current thread (a child thread of a sandboxed program).
/// Each thread meters its own live heap against the shared memory limit.
pub fn attach(state: Arc<SandboxState>) -> SandboxGuard {
    let previous_meter = Some(budget::start(state.config.limits.memory_bytes.unwrap_or(usize::MAX)));
    ptl_tensor::storage::set_thread_cache_bypass(true);
    let previous = CURRENT.with(|c| c.replace(Arc::as_ptr(&state)));
    SandboxGuard { previous, previous_meter, state }
}

/// Install a borrowed `Arc<SandboxState>` on the current thread without `Arc` refcount traffic.
#[inline]
pub fn attach_ref(state: &Arc<SandboxState>) -> SandboxRefGuard<'_> {
    let previous_meter = Some(budget::start(state.config.limits.memory_bytes.unwrap_or(usize::MAX)));
    ptl_tensor::storage::set_thread_cache_bypass(true);
    let previous = CURRENT.with(|c| c.replace(Arc::as_ptr(state)));
    SandboxRefGuard { previous, previous_meter, state }
}

impl SandboxGuard {
    pub fn state(&self) -> &Arc<SandboxState> {
        &self.state
    }
}

impl SandboxRefGuard<'_> {
    #[inline]
    pub fn state(&self) -> &Arc<SandboxState> {
        self.state
    }
}

impl Drop for SandboxGuard {
    fn drop(&mut self) {
        let restore_bypass = !self.previous.is_null();
        CURRENT.with(|c| c.set(self.previous));
        if let Some(saved) = self.previous_meter.take() {
            self.state.note_peak(budget::stop(saved).peak);
        }
        ptl_tensor::storage::set_thread_cache_bypass(restore_bypass);
    }
}

impl Drop for SandboxRefGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        let restore_bypass = !self.previous.is_null();
        CURRENT.with(|c| c.set(self.previous));
        if let Some(saved) = self.previous_meter.take() {
            self.state.note_peak(budget::stop(saved).peak);
        }
        ptl_tensor::storage::set_thread_cache_bypass(restore_bypass);
    }
}

/// Run host code (an embedder's tool handler) from inside a sandboxed execution on this
/// thread: until `f` returns, no sandbox is installed and the sandbox's heap meter is paused,
/// so host work is neither denied nor counted. Both come back afterwards, also on a panic.
pub fn outside<R>(f: impl FnOnce() -> R) -> R {
    struct Restore {
        state: *const SandboxState,
        meter: Option<budget::Saved>,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(saved) = self.meter.take() {
                budget::stop(saved);
            }
            CURRENT.with(|c| c.set(self.state));
            ptl_tensor::storage::set_thread_cache_bypass(true);
        }
    }
    let state = CURRENT.with(|c| c.replace(std::ptr::null()));
    if state.is_null() {
        return f();
    }
    // A fresh, unlimited meter; stopping it restores the sandbox's meter exactly.
    let _restore = Restore { state, meter: Some(budget::start(usize::MAX)) };
    ptl_tensor::storage::set_thread_cache_bypass(false);
    f()
}

/// Run work whose result outlives this run (compiled code that the program keeps) without
/// counting its memory. The sandbox stays installed, so code generation still sees its limits.
pub fn uncounted<R>(f: impl FnOnce() -> R) -> R {
    struct Restore(Option<budget::Saved>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(saved) = self.0.take() {
                budget::stop(saved);
            }
        }
    }
    if CURRENT.with(|c| c.get()).is_null() {
        return f();
    }
    let _restore = Restore(Some(budget::start(usize::MAX)));
    f()
}

/// The sandbox installed on this thread, if any.
pub fn current() -> Option<Arc<SandboxState>> {
    let ptr = CURRENT.with(Cell::get);
    if ptr.is_null() {
        return None;
    }
    // SAFETY: every non-null `CURRENT` pointer comes from a live `Arc<SandboxState>` held by
    // an active `SandboxGuard`/`SandboxRefGuard` on this thread's stack.
    unsafe {
        Arc::increment_strong_count(ptr);
        Some(Arc::from_raw(ptr))
    }
}

/// Whether a sandbox is installed on this thread.
#[inline(always)]
pub fn active() -> bool {
    !CURRENT.with(Cell::get).is_null()
}

#[inline(always)]
fn with<R>(f: impl FnOnce(&SandboxState) -> R) -> Option<R> {
    let ptr = CURRENT.with(Cell::get);
    if ptr.is_null() {
        None
    } else {
        // SAFETY: pointer is live for the duration of the active guard on this thread.
        Some(f(unsafe { &*ptr }))
    }
}

/// Runs `f` with the regular expressions of the installed sandbox; `None` without one.
pub(crate) fn with_patterns<R>(f: impl FnOnce(&Mutex<HashMap<String, regex::Regex>>) -> R) -> Option<R> {
    with(|s| f(&s.patterns))
}

/// Whether the installed sandbox (if any) runs deterministically.
pub fn deterministic() -> bool {
    with(|s| s.config.deterministic).unwrap_or(false)
}

/// The capability policy of the installed sandbox (`None` outside a sandbox).
pub fn policy() -> Option<CapabilityPolicy> {
    with(|s| s.config.capabilities.clone())
}

/// Fail with R222 unless the installed sandbox grants `c` (no-op outside a sandbox).
pub fn require(c: Capability, what: &str) -> RtResult<()> {
    match with(|s| (!s.config.capabilities.grants(c)).then(|| s.deny(c, what))) {
        Some(Some(f)) => Err(f),
        _ => Ok(()),
    }
}

/// Check memory, time, cancellation and sticky faults (no-op outside a sandbox).
#[inline]
pub fn poll() -> RtResult<()> {
    with(|s| s.poll()).unwrap_or(Ok(()))
}

/// The sticky fault of the installed sandbox, if one tripped.
pub fn tripped() -> Option<Fault> {
    with(|s| s.tripped()).flatten()
}

/// Reserve up to `want` units of fuel. Returns the granted amount (>= 1), or R223 when none is
/// left, or another budget fault. Outside a sandbox it grants `want` without bookkeeping.
pub fn grant(want: u64) -> RtResult<u64> {
    grant_with(want, false)
}

/// [`grant`] for the first fuel an interpreter takes when it starts a program, before the
/// program did any work: it checks every budget except the wall clock, and does not start
/// the clock when no one started it yet. The clock then starts at the next poll (the next
/// grant, or the poll after any builtin call), so the time not counted is at most one fuel
/// grant of builtin-free straight-line code, and a run that ends inside its first grant
/// reads no clock at all. Once the clock runs, this is exactly [`grant`].
pub fn grant_initial(want: u64) -> RtResult<u64> {
    grant_with(want, true)
}

fn grant_with(want: u64, initial: bool) -> RtResult<u64> {
    let want = want.max(1);
    match with(|s| {
        if initial && !s.clock_started() {
            s.poll_budgets()?;
        } else {
            s.poll()?;
        }
        let Some(limit) = s.config.limits.fuel else {
            s.fuel_used.fetch_add(want, Ordering::SeqCst);
            return Ok(want);
        };
        let mut used = s.fuel_used.load(Ordering::SeqCst);
        loop {
            let left = limit.saturating_sub(used);
            if left == 0 {
                return Err(s.trip(
                    Fault::new(FUEL_EXHAUSTED, format!("fuel limit of {limit} steps exhausted"))
                        .with_hint("bound the loop, or raise the sandbox fuel limit deliberately"),
                ));
            }
            let g = want.min(left);
            match s.fuel_used.compare_exchange(used, used + g, Ordering::SeqCst, Ordering::SeqCst) {
                Ok(_) => return Ok(g),
                Err(now) => used = now,
            }
        }
    }) {
        Some(r) => r,
        None => Ok(want),
    }
}

/// Spend `units` of fuel on work one builtin call does on its own (R223 when the budget runs
/// out, before the work). Outside a sandbox it is free.
pub fn charge(units: u64) -> RtResult<()> {
    let mut left = units;
    while left > 0 {
        left -= grant(left)?.min(left);
    }
    Ok(())
}

/// Return fuel that was granted but not used.
pub fn refund(n: u64) {
    if n > 0 {
        with(|s| s.fuel_used.fetch_sub(n.min(s.fuel_used.load(Ordering::SeqCst)), Ordering::SeqCst));
    }
}

/// Start the counts of fuel, heap and output again: the work so far was a first attempt that
/// another engine now repeats. The wall clock goes on.
pub fn again() {
    with(|s| {
        s.fuel_used.store(0, Ordering::SeqCst);
        s.output_bytes.store(0, Ordering::SeqCst);
        s.memory_peak.store(0, Ordering::SeqCst);
    });
    reset_memory();
}

/// Whether the live heap passed the memory budget since the last check (the next [`poll`] faults).
#[inline]
pub fn over_memory() -> bool {
    ptl_tensor::budget::over()
}

/// Refuse an allocation of `bytes` that would pass the memory budget (R224).
#[inline]
pub fn reserve(bytes: usize) -> RtResult<()> {
    if !active() {
        return Ok(());
    }
    reserve_slow(bytes)
}

#[cold]
fn reserve_slow(bytes: usize) -> RtResult<()> {
    match budget::would_exceed(bytes) {
        Some(r) => {
            let f = memory_fault(r.limit, r.live.saturating_add(bytes));
            Err(with(|s| s.trip(f.clone())).unwrap_or(f))
        }
        None => Ok(()),
    }
}

/// Measure the heap from here on (live and peak restart at zero; the limit stays).
/// Sandboxes call it after compilation, so receipts count what the program itself holds.
pub fn reset_memory() {
    if active() {
        budget::reset();
    }
}

/// Count `bytes` of output against the budget. Returns how many of them still fit.
pub fn charge_output(bytes: usize) -> RtResult<usize> {
    match with(|s| {
        let before = s.output_bytes.fetch_add(bytes, Ordering::SeqCst);
        match s.config.limits.output_bytes {
            Some(limit) if before.saturating_add(bytes) > limit => {
                let fits = limit.saturating_sub(before);
                s.output_bytes.store(limit.max(before), Ordering::SeqCst);
                Err((fits, s.trip(
                    Fault::new(OUTPUT_EXCEEDED, format!("output limit of {limit} bytes exceeded"))
                        .with_hint("print a summary instead of every item, or raise the output limit deliberately"),
                )))
            }
            _ => Ok(bytes),
        }
    }) {
        Some(Ok(n)) => Ok(n),
        Some(Err((_, f))) => Err(f),
        None => Ok(bytes),
    }
}

/// How many more output bytes fit (usize::MAX when unlimited or outside a sandbox).
pub fn output_room() -> usize {
    with(|s| match s.config.limits.output_bytes {
        Some(limit) => limit.saturating_sub(s.output_bytes.load(Ordering::SeqCst)),
        None => usize::MAX,
    })
    .unwrap_or(usize::MAX)
}

/// The `logging` threshold of the installed sandbox (`logging.basicConfig` sets it).
pub fn log_level() -> Option<u8> {
    with(|s| s.log_level.load(Ordering::SeqCst))
}
pub fn set_log_level(level: u8) -> bool {
    with(|s| s.log_level.store(level, Ordering::SeqCst)).is_some()
}

// ---------------------------------------------------------------------------------------------
// builtin classification

/// Effects that are safe in a sandbox: they go through [`Host`] (virtual files, captured output,
/// virtual clock), the seeded RNG, or touch no ambient authority at all.
const SAFE_EFFECTS: &[&str] = &[
    "print", "input", "exit", "read_all", "read_lines", "clear", "draw potato", "read_file",
    "write_file", "fail", "potato", "potato_fact", "time.time", "time.perf_counter", "time.sleep",
    "time.strftime", "datetime.now", "datetime.utcnow", "datetime.today", "randn", "rand",
    "randint", "load_npy", "save_npy", "load_csv", "load_json", "batches", "dropout", "fails",
    "assert_close", "json.load", "json.dump", "csv.read", "csv.read_dicts", "csv.write",
    "csv.write_dicts", "plot.line", "uuid.uuid4", "logging.basicConfig", "logging.debug",
    "logging.info", "logging.warning", "logging.error", "tool_call", "append_file",
];

fn effect_names() -> &'static HashSet<&'static str> {
    static NAMES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| outside(|| {
        crate::builtins::BUILTINS
            .iter()
            .filter(|s| s.receiver.is_empty() && s.purity == crate::builtins::Purity::Effect)
            .map(|s| s.name)
            .collect()
    }))
}

fn pure_names() -> &'static HashSet<&'static str> {
    static NAMES: OnceLock<HashSet<&'static str>> = OnceLock::new();
    NAMES.get_or_init(|| outside(|| {
        crate::builtins::BUILTINS
            .iter()
            .filter(|s| s.receiver.is_empty() && s.purity != crate::builtins::Purity::Effect)
            .map(|s| s.name)
            .collect()
    }))
}

/// The capability a builtin needs, or `None` when it is safe inside a sandbox. Registered
/// builtins are classified once (a table lookup per call); other names on every call.
pub fn classify(name: &str) -> Option<Capability> {
    static TABLE: OnceLock<HashMap<&'static str, Option<Capability>, crate::builtins::BuildFnv>> = OnceLock::new();
    // (tables that live as long as the process are not part of the memory of a run)
    let table = TABLE.get_or_init(|| outside(|| {
        let names = crate::builtins::BUILTINS.iter().map(|s| s.name).chain(SAFE_EFFECTS.iter().copied());
        names.map(|n| (n, classify_slow(n))).collect()
    }));
    match table.get(name) {
        Some(c) => *c,
        None => classify_slow(name),
    }
}

fn classify_slow(name: &str) -> Option<Capability> {
    if SAFE_EFFECTS.contains(&name) || name.starts_with("random.") {
        return None;
    }
    let explicit = if name.starts_with("subprocess.") {
        Some(Capability::Subprocess)
    } else if name.starts_with("requests.") {
        Some(Capability::Network)
    } else if matches!(name, "py_import" | "py_eval") || name.starts_with("py.") || name.starts_with("ffi_")
        || name.starts_with("__ffi$")
    {
        Some(Capability::Native)
    } else if matches!(name, "spawn" | "par_map" | "par_for" | "chan") {
        Some(Capability::Threads)
    } else if matches!(name, "os.getenv" | "os.environ" | "os.putenv" | "os.unsetenv") {
        Some(Capability::Env)
    } else if name.starts_with("os.") || name.starts_with("glob.") || name.starts_with("shutil.")
        || name.starts_with("tempfile.")
    {
        Some(Capability::Filesystem)
    } else {
        None
    };
    match explicit {
        // Pure path arithmetic (`os.path.join`, `basename`, ...) stays allowed.
        Some(Capability::Filesystem) if pure_names().contains(name) => None,
        Some(c) => Some(c),
        None if effect_names().contains(name) => Some(Capability::Unclassified),
        None => None,
    }
}

/// The capability gate for one builtin call (called by `Runtime::call_with`).
pub fn check_builtin(name: &str, args: &[Value]) -> RtResult<()> {
    let Some(c) = classify(name) else { return Ok(()) };
    match with(|s| {
        let p = &s.config.capabilities;
        if c == Capability::Network {
            let url = match args.first() {
                Some(Value::Str(u)) => u.as_str().to_string(),
                _ => String::new(),
            };
            if p.allows_url(&url) {
                return Ok(());
            }
            return Err(s.deny(c, &format!("{name} {url}")));
        }
        if p.grants(c) {
            return Ok(());
        }
        let what = match args.first() {
            Some(Value::Str(a)) if matches!(c, Capability::Filesystem | Capability::Env) => {
                format!("{name} {}", a.as_str())
            }
            _ => name.to_string(),
        };
        Err(s.deny(c, &what))
    }) {
        Some(r) => r,
        None => Ok(()),
    }
}

/// Deny a capability by name (used for static checks such as `extern` declarations).
pub fn deny(c: Capability, what: &str) -> Fault {
    with(|s| s.deny(c, what)).unwrap_or_else(|| {
        Fault::new(CAPABILITY_DENIED, format!("capability denied: {what} needs {}", c.name()))
    })
}

// ---------------------------------------------------------------------------------------------
// memory accounting

/// The metering global allocator (`ptl_tensor::profile::Allocator`). Install it with
/// `#[global_allocator] static A: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;`
/// to enforce memory budgets on the live heap; without it only the up-front [`reserve`]
/// checks apply.
pub use ptl_tensor::profile::Allocator as TrackingAllocator;

/// Whether [`TrackingAllocator`] has been seen metering (it is the global allocator).
pub fn memory_tracking_installed() -> bool {
    budget::installed()
}

/// Live heap bytes of this thread since its sandbox started (0 outside one).
pub fn live_bytes() -> usize {
    budget::read().live
}

// ---------------------------------------------------------------------------------------------
// virtual filesystem and host

/// An in-memory filesystem. Paths are normalized lexically (`./a//b/../c` is `a/c`).
#[derive(Clone, Debug, Default)]
pub struct VirtualFs {
    /// Contents are shared (cheap clones per execution) and copied on write.
    files: BTreeMap<String, Arc<[u8]>>,
    read_only: BTreeSet<String>,
    written: BTreeSet<String>,
    removed: bool,
}

/// Lexical path normalization shared by every virtual file operation.
pub fn normalize_path(path: &str) -> String {
    let absolute = path.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split(['/', '\\']) {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else if !absolute {
                    parts.push("..");
                }
            }
            p => parts.push(p),
        }
    }
    let joined = parts.join("/");
    if absolute { format!("/{joined}") } else { joined }
}

impl VirtualFs {
    pub fn new() -> Self {
        Self::default()
    }
    /// Add (or replace) a file. Read-only files reject writes with R222.
    pub fn insert(&mut self, path: &str, bytes: Vec<u8>, read_only: bool) {
        let p = normalize_path(path);
        if read_only {
            self.read_only.insert(p.clone());
        } else {
            self.read_only.remove(&p);
        }
        self.files.insert(p, bytes.into());
    }
    pub fn get(&self, path: &str) -> Option<&[u8]> {
        self.files.get(&normalize_path(path)).map(|b| &b[..])
    }
    pub fn contains(&self, path: &str) -> bool {
        self.files.contains_key(&normalize_path(path))
    }
    pub fn is_read_only(&self, path: &str) -> bool {
        self.read_only.contains(&normalize_path(path))
    }
    /// Write a file (counted against the memory budget). Returns R222 for read-only files.
    pub fn write(&mut self, path: &str, bytes: &[u8]) -> RtResult<()> {
        let p = normalize_path(path);
        if self.read_only.contains(&p) {
            return Err(deny(Capability::Filesystem, &format!("write to read-only virtual file {p}")));
        }
        reserve(bytes.len())?;
        self.files.insert(p.clone(), bytes.into());
        self.written.insert(p);
        Ok(())
    }
    /// Remove a file. Returns R222 for read-only files and R218 for missing ones.
    pub fn remove(&mut self, path: &str) -> RtResult<()> {
        let p = normalize_path(path);
        if self.read_only.contains(&p) {
            return Err(deny(Capability::Filesystem, &format!("remove read-only virtual file {p}")));
        }
        if self.files.remove(&p).is_none() {
            return Err(Fault::new("R218", format!("no such file: {path}")));
        }
        self.written.remove(&p);
        self.removed = true;
        Ok(())
    }
    /// Whether a program wrote any file (so the files differ from how they started).
    pub fn is_dirty(&self) -> bool {
        self.removed || !self.written.is_empty()
    }
    /// Forget which files were written (the current contents become the new starting point,
    /// as a stateful workspace does after a turn it keeps).
    pub fn mark_clean(&mut self) {
        self.removed = false;
        self.written.clear();
    }
    /// Paths written during the execution, sorted.
    pub fn written(&self) -> Vec<String> {
        self.written.iter().cloned().collect()
    }
    /// Every file, sorted by path.
    pub fn files(&self) -> impl Iterator<Item = (&str, &[u8])> {
        self.files.iter().map(|(p, b)| (p.as_str(), &b[..]))
    }
    pub fn into_files(self) -> BTreeMap<String, Vec<u8>> {
        self.files.into_iter().map(|(p, b)| (p, b.to_vec())).collect()
    }
}

/// The embedder callback behind `tool_call(name, *args, **kwargs)`.
pub type ToolHandler = Box<dyn FnMut(&str, &[Value], &Keywords) -> RtResult<Value>>;

/// A [`Host`] for sandboxed execution: captured output with a byte cap, in-memory stdin, a
/// virtual filesystem, a virtual clock in deterministic mode, and embedder tools.
pub struct SandboxHost {
    pub vfs: VirtualFs,
    pub stdout: String,
    pub stdin: std::io::Cursor<Vec<u8>>,
    /// Real disk access for paths outside the virtual filesystem (needs `filesystem`).
    pub real_fs: bool,
    pub deterministic: bool,
    /// Virtual seconds since the Unix epoch at the start (deterministic mode).
    pub epoch: f64,
    /// Virtual seconds elapsed (deterministic mode).
    pub virtual_elapsed: f64,
    pub max_virtual_sleep: f64,
    pub wall_time: Option<Duration>,
    pub tools: Option<ToolHandler>,
    start: Instant,
}

impl SandboxHost {
    pub fn new(config: &SandboxConfig, vfs: VirtualFs) -> Self {
        SandboxHost {
            vfs,
            stdout: String::new(),
            stdin: std::io::Cursor::new(Vec::new()),
            real_fs: config.capabilities.filesystem,
            deterministic: config.deterministic,
            epoch: 1_700_000_000.0,
            virtual_elapsed: 0.0,
            max_virtual_sleep: config.max_virtual_sleep,
            wall_time: config.limits.wall_time,
            tools: None,
            start: Instant::now(),
        }
    }
    pub fn with_stdin(mut self, text: &str) -> Self {
        self.stdin = std::io::Cursor::new(text.as_bytes().to_vec());
        self
    }
    /// Prepare this host for a new execution under `config`, in place: empty output, stdin
    /// rewound, the virtual clock at zero, and the virtual files restored from `pristine`
    /// when the last execution wrote any (a host that only read them keeps its copy).
    pub fn reset(&mut self, config: &SandboxConfig, pristine: &VirtualFs) {
        // A new buffer (not `clear`): output grows the metered heap exactly as in a new host.
        self.stdout = String::new();
        self.stdin.set_position(0);
        if self.vfs.is_dirty() {
            self.vfs = pristine.clone();
        }
        self.real_fs = config.capabilities.filesystem;
        self.deterministic = config.deterministic;
        self.epoch = 1_700_000_000.0;
        self.virtual_elapsed = 0.0;
        self.max_virtual_sleep = config.max_virtual_sleep;
        self.wall_time = config.limits.wall_time;
        // Only real (non-deterministic) clocks read `start`.
        if !self.deterministic {
            self.start = Instant::now();
        }
    }
    fn missing(&self, path: &str) -> Fault {
        if self.real_fs {
            Fault::new("R218", format!("no such file: {path}"))
        } else {
            deny(Capability::Filesystem, &format!("read {path} (not in the virtual filesystem)"))
        }
    }
}

impl Host for SandboxHost {
    fn write(&mut self, text: &str) -> RtResult<()> {
        let room = output_room();
        if text.len() > room {
            let mut cut = room.min(text.len());
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            self.stdout.push_str(&text[..cut]);
            charge_output(text.len())?;
            return Ok(());
        }
        reserve(text.len())?;
        charge_output(text.len())?;
        self.stdout.push_str(text);
        Ok(())
    }
    fn read_line(&mut self) -> RtResult<Option<String>> {
        use std::io::BufRead;
        let mut s = String::new();
        let n = self.stdin.read_line(&mut s).map_err(crate::builtins::host::io_fault)?;
        Ok((n != 0).then_some(s))
    }
    fn read_all(&mut self) -> RtResult<String> {
        use std::io::Read;
        let mut s = String::new();
        self.stdin.read_to_string(&mut s).map_err(crate::builtins::host::io_fault)?;
        Ok(s)
    }
    fn read_file(&mut self, path: &str) -> RtResult<String> {
        let bytes = self.read_bytes(path)?;
        String::from_utf8(bytes).map_err(|_| Fault::new("R218", format!("{path} is not UTF-8 text")))
    }
    fn with_file_str<R>(&mut self, path: &str, f: impl FnOnce(&str) -> RtResult<R>) -> RtResult<R>
    where
        Self: Sized,
    {
        if let Some(b) = self.vfs.get(path) {
            let s = std::str::from_utf8(b)
                .map_err(|_| Fault::new("R218", format!("{path} is not UTF-8 text")))?;
            return f(s);
        }
        let s = self.read_file(path)?;
        f(&s)
    }
    fn write_file(&mut self, path: &str, text: &str) -> RtResult<()> {
        self.write_bytes(path, text.as_bytes())
    }
    /// Appends follow the same rules as writes: virtual files (read-only ones deny with R222),
    /// new files only inside the virtual workspace, the real disk only with `filesystem`.
    fn append_file(&mut self, path: &str, text: &str) -> RtResult<()> {
        if let Some(old) = self.vfs.get(path) {
            if self.vfs.is_read_only(path) {
                return self.vfs.write(path, &[]);
            }
            reserve(old.len().saturating_add(text.len()))?;
            let mut bytes = Vec::with_capacity(old.len() + text.len());
            bytes.extend_from_slice(old);
            bytes.extend_from_slice(text.as_bytes());
            return self.vfs.write(path, &bytes);
        }
        if self.real_fs {
            use std::io::Write;
            let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).map_err(crate::builtins::host::io_fault)?;
            return f.write_all(text.as_bytes()).map_err(crate::builtins::host::io_fault);
        }
        self.write_bytes(path, text.as_bytes())
    }
    fn read_bytes(&mut self, path: &str) -> RtResult<Vec<u8>> {
        if let Some(b) = self.vfs.get(path) {
            reserve(b.len())?;
            return Ok(b.to_vec());
        }
        if !self.real_fs {
            return Err(self.missing(path));
        }
        let meta = std::fs::metadata(path).map_err(crate::builtins::host::io_fault)?;
        reserve(meta.len() as usize)?;
        std::fs::read(path).map_err(crate::builtins::host::io_fault)
    }
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> RtResult<()> {
        if self.vfs.contains(path) {
            return self.vfs.write(path, bytes);
        }
        if self.real_fs {
            return std::fs::write(path, bytes).map_err(crate::builtins::host::io_fault);
        }
        // Without the filesystem capability, new files may only appear in the virtual
        // workspace: relative paths that stay inside it. Host-looking paths are denied.
        let p = normalize_path(path);
        let host_like = p.starts_with('/') || p.starts_with("..") || path.as_bytes().get(1) == Some(&b':');
        if host_like {
            return Err(deny(Capability::Filesystem, &format!("write {path} (outside the virtual filesystem)")));
        }
        self.vfs.write(path, bytes)
    }
    fn virtual_files(&mut self) -> Option<Vec<String>> {
        Some(self.vfs.files().map(|(p, _)| p.to_string()).collect())
    }
    fn remove_virtual(&mut self, path: &str) -> RtResult<()> {
        self.vfs.remove(path)
    }
    fn time(&mut self) -> RtResult<f64> {
        if self.deterministic {
            return Ok(self.epoch + self.virtual_elapsed);
        }
        Ok(SystemTime::now().duration_since(UNIX_EPOCH).map_err(crate::builtins::host::io_fault)?.as_secs_f64())
    }
    fn perf_counter(&mut self) -> RtResult<f64> {
        if self.deterministic {
            return Ok(self.virtual_elapsed);
        }
        Ok(self.start.elapsed().as_secs_f64())
    }
    fn sleep(&mut self, seconds: f64) -> RtResult<()> {
        let d = Duration::try_from_secs_f64(seconds)
            .map_err(|_| Fault::out_of_range("sleep length must be finite and nonnegative"))?;
        if self.deterministic {
            if self.virtual_elapsed + seconds > self.max_virtual_sleep {
                let f = Fault::new(
                    TIME_EXCEEDED,
                    format!("virtual sleep budget of {} s exceeded", self.max_virtual_sleep),
                )
                .with_hint("sleep less; deterministic sandboxes advance a virtual clock");
                return Err(with(|s| s.trip(f.clone())).unwrap_or(f));
            }
            self.virtual_elapsed += seconds;
            return poll();
        }
        // A real sleep never outlives the wall-time budget.
        if let (Some(limit), Some(state)) = (self.wall_time, current()) {
            if state.elapsed() + d > limit {
                std::thread::sleep(limit.saturating_sub(state.elapsed()));
                return poll().and(Err(state.trip(Fault::new(
                    TIME_EXCEEDED,
                    format!("wall-time limit of {} ms exceeded", limit.as_millis()),
                ))));
            }
        }
        std::thread::sleep(d);
        poll()
    }
    fn tool_call(&mut self, name: &str, args: &[Value], kwargs: &Keywords) -> RtResult<Value> {
        poll()?;
        let Some(tools) = &mut self.tools else {
            return Err(Fault::new(CAPABILITY_DENIED, format!("capability denied: no host tool `{name}` is available"))
                .with_hint("the embedder registers tools with Sandbox::register_tool"));
        };
        let state = current();
        if let Some(s) = &state {
            s.pause();
        }
        let r = tools(name, args, kwargs);
        if let Some(s) = &state {
            s.resume();
        }
        let v = r?;
        poll()?;
        Ok(v)
    }
}

/// Lower-case hex SHA-256 of `bytes` (receipts hash sources and tool payloads with it).
pub fn sha256_hex(bytes: &[u8]) -> String {
    crate::builtins::sha256_hex(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn allow_list() -> CapabilityPolicy {
        CapabilityPolicy { allowed_http_hosts: vec!["api.example.com".into(), "*.potato.dev".into()], ..CapabilityPolicy::deny_all() }
    }

    /// The wall clock starts at the first poll, not at `new`/`reset`; the interpreter's first
    /// grant does not start it, every later poll does, and the limit holds from there.
    #[test]
    fn wall_clock_starts_lazily_and_still_trips() {
        let config = SandboxConfig {
            limits: SandboxLimits { wall_time: Some(Duration::from_millis(30)), fuel: Some(1 << 40), ..Default::default() },
            ..Default::default()
        };
        let mut state = SandboxState::new(config.clone());
        assert!(!state.clock_started());
        {
            let _g = attach(state.clone());
            assert_eq!(grant_initial(10).unwrap(), 10);
            assert!(!state.clock_started(), "the first grant reads no clock");
            assert_eq!(grant(10).unwrap(), 10);
            assert!(state.clock_started(), "the next grant starts the clock");
            // Once the clock runs, an initial grant is a full poll.
            std::thread::sleep(Duration::from_millis(60));
            assert_eq!(grant_initial(10).unwrap_err().code, TIME_EXCEEDED);
            assert_eq!(poll().unwrap_err().code, TIME_EXCEEDED);
        }
        // `reset` stops the clock and clears the fault.
        let st = Arc::get_mut(&mut state).unwrap();
        st.reset();
        assert!(!st.clock_started());
        assert!(st.elapsed() < Duration::from_secs(1));
        assert!(st.clock_started(), "elapsed() starts the clock");
        // `enter` starts the clock at once (callers that time the whole scope).
        let g = enter(config);
        assert!(g.state().clock_started());
        drop(g);
        // A loop of polls with no initial grant trips once the limit passes.
        let _g = attach(SandboxState::new(SandboxConfig {
            limits: SandboxLimits { wall_time: Some(Duration::from_millis(20)), ..Default::default() },
            ..Default::default()
        }));
        let t = Instant::now();
        let err = loop {
            if let Err(e) = poll() {
                break e;
            }
            assert!(t.elapsed() < Duration::from_secs(5));
        };
        assert_eq!(err.code, TIME_EXCEEDED);
        assert!(t.elapsed() >= Duration::from_millis(20));
    }

    #[test]
    fn url_hosts_parse_strictly() {
        assert_eq!(url_host("https://API.Example.com/v1?q=1").as_deref(), Some("api.example.com"));
        assert_eq!(url_host("http://user:pw@api.example.com:8080/x").as_deref(), Some("api.example.com"));
        assert_eq!(url_host("http://api.example.com:/x").as_deref(), Some("api.example.com"));
        assert_eq!(url_host("HTTP://[::1]:80/").as_deref(), Some("::1"));
        assert_eq!(url_host("https://a_b.example.com#frag").as_deref(), Some("a_b.example.com"));
        for bad in [
            "",
            "ftp://api.example.com/",
            "http:/api.example.com/",
            "http:///api.example.com/",
            " http://api.example.com/",
            "http://api.example.com/ ",
            "http://api.example.com\\@evil.com/",
            "http://evil.com\\@api.example.com/",
            "http://evil.com\\.api.example.com/",
            "http://api.example.com\r\nHost: evil.com/",
            "http://api.example.com\t/",
            "http://api.exa\nmple.com/",
            "http://api.example.com\x7f/",
            "http://api.example.com\0/",
            "http://a@b@api.example.com/",
            "http://user name@api.example.com/",
            "http://api.example.com:80:80/",
            "http://api.example.com:http/",
            "http://api.example.com:99999/",
            "http://api.example.com:-1/",
            "http://api.example.com./",
            "http://.api.example.com/",
            "http://api..example.com/",
            "http://api.example%2ecom/",
            "http://api.example.com%00.evil.com/",
            "http://evil.com%2f.api.example.com/",
            "http://ex\u{0430}mple.potato.dev/",
            "http://evil.com\u{ff0e}potato.dev/",
            "http://[::1]evil.com/",
            "http://[::1/",
            "http://[evil.com]/",
            "http://[::1%25eth0]/",
            "http://@/",
            "http://:80/",
            &format!("http://{}.example.com/", "a".repeat(64)),
        ] {
            assert_eq!(url_host(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn allow_lists_refuse_parser_differentials() {
        let p = allow_list();
        assert!(p.allows_url("https://api.example.com/v1"));
        assert!(p.allows_url("https://docs.potato.dev/"));
        for bad in [
            "http://evil.com\\@api.example.com/",
            "http://api.example.com\\@evil.com/",
            "http://evil.com#@api.example.com/",
            "http://evil.com?@api.example.com/",
            "http://evil.com/@api.example.com/",
            "http://api.example.com@evil.com/",
            "http://api.example.com:443@evil.com/",
            "http://api.example.com.evil.com/",
            "http://api.example.com\r\n.evil.com/",
            "http://evil.com\t.potato.dev/",
            "http://evil.com%2f.potato.dev/",
            "http://potato.dev./",
            "http://docs.potato.dev./",
            "https://potato.dev/",
        ] {
            assert!(!p.allows_url(bad), "{bad:?}");
        }
        // Full network access still needs a well-formed http(s) URL.
        let all = CapabilityPolicy::allow_all();
        assert!(all.allows_url("http://anything.example/"));
        assert!(!all.allows_url("http://evil.com\\@api.example.com/"));
    }
}
