//! P10 opt-in cooperative wall-clock sampling and allocation attribution.
//! Safe points are VM instructions and instrumented native statements/back-edges.
//! Long kernels are timed independently. No signal handler walks Rust/RC state.
use crate::budget::{class, small_alloc, small_free};
use std::{sync::atomic::{AtomicUsize, Ordering}, alloc::{GlobalAlloc, Layout, System}, cell::{Cell, RefCell}, collections::HashMap, time::{Duration, Instant}};

#[derive(Clone, Debug)]
pub struct Site { pub sym: String, pub file: String, pub line: usize, pub col: usize }
#[derive(Clone, Debug)]
pub struct Sample { pub stack: Vec<usize>, pub ns: u64 }
#[derive(Clone, Debug, Default)]
pub struct Cost { pub calls: u64, pub bytes: u64, pub ns: u64 }
#[derive(Debug)]
pub struct Data {
    pub sites: Vec<Site>, pub samples: Vec<Sample>,
    pub allocations: HashMap<usize, u64>, pub calls: HashMap<usize, u64>,
    pub kernels: HashMap<(usize, String), Cost>,
    pub effects: HashMap<(usize, &'static str), Cost>,
    pub elapsed: Duration,
    pub arguments: HashMap<(String, String), std::collections::BTreeSet<String>>,
    start: Instant, last: Instant, current: usize, stack: Vec<usize>, ticks: u32,
    interval: Duration, paused: usize, native_depth: usize, native_base: Vec<usize>,
}
static ACTIVE: AtomicUsize = AtomicUsize::new(0);
thread_local! {
    static DATA: RefCell<Option<Data>> = const { RefCell::new(None) };
    static QUIET: Cell<usize> = const { Cell::new(0) };
}
pub struct Metadata;
pub fn metadata() -> Metadata { QUIET.with(|v| v.set(v.get()+1)); Metadata }
impl Drop for Metadata { fn drop(&mut self) { QUIET.with(|v| v.set(v.get()-1)); } }
pub fn enabled() -> bool { ACTIVE.load(Ordering::Relaxed) != 0 && DATA.with(|d| d.borrow().is_some()) }
/// Owns the thread-local collector and always disables it on error/unwind.
pub struct Session { _private: () }
impl Session {
    pub fn start(interval: Duration) -> Self {
        DATA.with(|d| {
            assert!(d.borrow().is_none(), "nested profile session");
            let now = Instant::now();
            *d.borrow_mut() = Some(Data { sites: vec![Site { sym: "<startup>".into(), file: String::new(), line: 1, col: 1 }],
                samples: vec![], allocations: HashMap::new(), calls: HashMap::new(), kernels: HashMap::new(), effects: HashMap::new(),
                arguments: HashMap::new(), elapsed: Duration::ZERO, start: now, last: now, current: 0, stack: vec![0], ticks: 0,
                interval, paused: 0, native_depth: 0, native_base: vec![] });
        });
        ACTIVE.fetch_add(1, Ordering::Relaxed);
        crate::budget::hook_add();
        Self { _private: () }
    }
    pub fn finish(self) -> Data {
        DATA.with(|d| {
            let mut slot = d.borrow_mut();
            let data = slot.as_mut().unwrap();
            data.flush(Instant::now()); data.elapsed = data.start.elapsed();
            slot.take().unwrap()
        })
    }
}
impl Drop for Session { fn drop(&mut self) { DATA.with(|d| { d.borrow_mut().take(); }); crate::budget::hook_sub(); ACTIVE.fetch_sub(1, Ordering::Relaxed); } }
impl Data {
    fn flush(&mut self, now: Instant) {
        let ns = now.duration_since(self.last).as_nanos().min(u64::MAX as u128) as u64;
        self.last = now;
        if self.paused != 0 || ns == 0 { return; }
        if let Some(last) = self.samples.last_mut().filter(|s| s.stack == self.stack) { last.ns += ns; }
        else { self.samples.push(Sample { stack: self.stack.clone(), ns }); }
    }
}
pub fn register(site: Site) -> usize {
    DATA.with(|d| { let mut slot = d.borrow_mut(); let Some(d) = slot.as_mut() else { return 0; };
        let id = d.sites.len(); d.sites.push(site); id })
}
/// Sets attribution at every safe point; checks the clock only every 128 points.
pub fn at(id: usize) {
    DATA.with(|d| { let mut slot = d.borrow_mut(); if let Some(d) = slot.as_mut() {
        d.current = id;
        if let Some(last) = d.stack.last_mut() { *last = id; } else { d.stack.push(id); }
        d.ticks = d.ticks.wrapping_add(1);
        if d.ticks & 127 == 0 { let now = Instant::now(); if now.duration_since(d.last) >= d.interval { d.flush(now); } }
    }});
}
pub fn stack(ids: &[usize]) { DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() { d.stack.clear(); d.stack.extend_from_slice(ids); } }); }
pub fn native_enter(id: usize) {
    DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() {
        if d.native_depth == 0 { d.native_base = d.stack.clone(); d.stack.pop(); }
        else { *d.calls.entry(id).or_default() += 1; }
        d.native_depth += 1; d.stack.push(id); d.current = id;
    }});
}
pub fn native_leave() {
    DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() {
        let now = Instant::now();
        if now.duration_since(d.last) >= d.interval { d.flush(now); }
        d.stack.pop(); d.native_depth = d.native_depth.saturating_sub(1);
        if d.native_depth == 0 { d.stack = std::mem::take(&mut d.native_base); }
        d.current = d.stack.last().copied().unwrap_or(0);
    }});
}
pub fn call(id: usize) { DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() { *d.calls.entry(id).or_default() += 1; } }); }
pub fn argument(sym: &str, name: &str, ty: &str) { DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() { d.arguments.entry((sym.into(), name.into())).or_default().insert(ty.into()); } }); }
pub fn effect(kind: &'static str, bytes: usize) {
    if ACTIVE.load(Ordering::Relaxed) == 0 { return; }
    DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() {
        if d.paused != 0 { return; }
        let cost = d.effects.entry((d.current, kind)).or_default(); cost.calls += 1; cost.bytes += bytes as u64;
    }});
}
/// Excludes compiler/collector allocations and time from execution attribution.
pub struct Pause;
pub fn pause() -> Pause { DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() { d.flush(Instant::now()); d.paused += 1; } }); Pause }
impl Drop for Pause { fn drop(&mut self) { DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() { d.paused -= 1; d.last = Instant::now(); } }); } }
/// Inclusive kernel wall time (the caller thread waits for all workers).
pub struct Timer(Option<(Instant, usize, String, u64)>);
pub fn kernel(op: impl FnOnce() -> String, flops: u64) -> Timer {
    if ACTIVE.load(Ordering::Relaxed) == 0 { return Timer(None); }
    DATA.with(|d| { let mut slot = d.borrow_mut(); Timer(slot.as_mut().filter(|d| d.paused == 0).map(|d| {
        let now = Instant::now(); d.flush(now); (now, d.current, op(), flops)
    })) })
}
impl Drop for Timer {
    fn drop(&mut self) { if let Some((start, site, op, flops)) = self.0.take() {
        let now = Instant::now();
        DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() {
            let ns = now.duration_since(start).as_nanos() as u64;
            let c = d.kernels.entry((site, op)).or_default(); c.calls += 1; c.ns += ns; c.bytes += flops;
            d.current = site; if let Some(last) = d.stack.last_mut() { *last = site; }
            d.flush(now);
        }});
    }}
}
/// Generic metering/profiling allocator wrapper around any `GlobalAlloc` (e.g. `System` or `MiMalloc`).
/// Keeps exact `Layout` byte accounting for both `profile` and `crate::budget`.
pub struct TrackingAlloc<A>(pub A);

impl<A> TrackingAlloc<A> {
    pub const fn new(inner: A) -> Self {
        Self(inner)
    }
}

#[inline]
fn track_alloc_event(alloc_bytes: usize, delta: isize) {
    if !crate::budget::any_hook_active() {
        return;
    }
    track_alloc_event_slow(alloc_bytes, delta);
}

#[inline(never)]
fn track_alloc_event_slow(alloc_bytes: usize, delta: isize) {
    if ACTIVE.load(Ordering::Relaxed) != 0 && alloc_bytes != 0 {
        allocated_slow(alloc_bytes);
    }
    crate::budget::track(delta);
}

/// Report an allocation to a running profile.
#[inline]
fn profiled(bytes: usize) {
    if crate::budget::any_hook_active() && ACTIVE.load(Ordering::Relaxed) != 0 {
        allocated_slow(bytes);
    }
}

// Small blocks go through the free lists of `crate::budget` (which also meter them); the layout
// the inner allocator sees for them is always that of their size class.
unsafe impl<A: GlobalAlloc> GlobalAlloc for TrackingAlloc<A> {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if let Some(c) = class(l) {
            profiled(l.size());
            return unsafe { small_alloc(&self.0, c, l.size()) };
        }
        let p = unsafe { self.0.alloc(l) };
        if !p.is_null() {
            track_alloc_event(l.size(), l.size() as isize);
        }
        p
    }
    #[inline]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if class(l).is_some() {
            let p = unsafe { self.alloc(l) };
            if !p.is_null() {
                unsafe { p.write_bytes(0, l.size()) };
            }
            return p;
        }
        let p = unsafe { self.0.alloc_zeroed(l) };
        if !p.is_null() {
            track_alloc_event(l.size(), l.size() as isize);
        }
        p
    }
    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if let Some(c) = class(l) {
            return unsafe { small_free(&self.0, p, c, l.size()) };
        }
        unsafe { self.0.dealloc(p, l) };
        crate::budget::track(-(l.size() as isize));
    }
    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        let new = unsafe { Layout::from_size_align_unchecked(n, l.align()) };
        match (class(l), class(new)) {
            (None, None) => {
                let q = unsafe { self.0.realloc(p, l, n) };
                if !q.is_null() {
                    track_alloc_event(n, n as isize - l.size() as isize);
                }
                q
            }
            // the block has room for the new size
            (Some(a), Some(b)) if a == b => {
                track_alloc_event(n, n as isize - l.size() as isize);
                p
            }
            _ => unsafe {
                let q = self.alloc(new);
                if !q.is_null() {
                    std::ptr::copy_nonoverlapping(p, q, l.size().min(n));
                    self.dealloc(p, l);
                }
                q
            },
        }
    }
}

/// Install in the executable. Counts actual allocation/reallocation requests on the
/// profiled thread, including native arrays. Collector recursion is ignored via try_borrow.
/// Worker scratch and retained/live bytes are deliberately outside this metric.
pub struct Allocator;
#[inline(never)]
fn allocated_slow(bytes: usize) {
    if QUIET.try_with(|v|v.get()!=0).unwrap_or(true) { return; }
    let _ = DATA.try_with(|d| { if let Ok(mut slot) = d.try_borrow_mut() {
        if let Some(d) = slot.as_mut().filter(|d| d.paused == 0) { *d.allocations.entry(d.current).or_default() += bytes as u64; }
    }});
}
// It also feeds the sandbox live-heap meter (`crate::budget`).
unsafe impl GlobalAlloc for Allocator {
    #[inline]
    unsafe fn alloc(&self, l: Layout) -> *mut u8 { unsafe { TrackingAlloc(System).alloc(l) } }
    #[inline]
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 { unsafe { TrackingAlloc(System).alloc_zeroed(l) } }
    #[inline]
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { unsafe { TrackingAlloc(System).dealloc(p, l) } }
    #[inline]
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 { unsafe { TrackingAlloc(System).realloc(p, l, n) } }
}

/// Timed root-cause work. Its byte/count event is recorded separately by the
/// runtime, so nested materialization doesn't invent additional copies.
pub struct EffectTimer(Option<(Instant, usize, &'static str)>);
pub fn operation(kind: &'static str) -> EffectTimer {
    if ACTIVE.load(Ordering::Relaxed) == 0 { return EffectTimer(None); }
    DATA.with(|d| { let mut slot = d.borrow_mut(); EffectTimer(slot.as_mut().filter(|d| d.paused == 0).map(|d| {
        let now = Instant::now(); d.flush(now); (now, d.current, kind)
    })) })
}
impl Drop for EffectTimer {
    fn drop(&mut self) { if let Some((start, site, kind)) = self.0.take() {
        let now = Instant::now(); DATA.with(|d| { if let Some(d) = d.borrow_mut().as_mut() {
            d.effects.entry((site,kind)).or_default().ns += now.duration_since(start).as_nanos() as u64;
            d.current = site; if let Some(last) = d.stack.last_mut() { *last = site; } d.flush(now);
        }});
    }}
}

/// Native ABI cost callback; allocation requests are counted by Allocator separately.
pub fn native_cost(kind: &'static str, bytes: usize, ns: u64) {
    DATA.with(|d| { if let Some(d)=d.borrow_mut().as_mut().filter(|d|d.paused==0) {
        let cost=d.effects.entry((d.current,kind)).or_default();
        cost.calls+=1; cost.bytes+=bytes as u64; cost.ns+=ns;
    }});
}
