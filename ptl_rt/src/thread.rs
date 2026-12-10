//! W-THREAD: isolate-style threads (DESIGN-YUKON, WP note "W-THREAD — Threads").
//!
//! The value model stays single-threaded: `Rc` counts are never atomic. A thread is a separate
//! VM that owns every value it touches. A value crossing the boundary becomes a [`Packet`]
//! (`Send`): lists are moved when uniquely owned (RC == 1) and copied otherwise, text is copied
//! once into an atomic frozen `Arc<str>`, tensor storage is already atomic and is shared
//! read-only (a write copies first). So no data race can exist, and single-threaded code pays
//! nothing: this module is only entered by `spawn`, `par_map`, `chan` and their methods.
//!
//! The tier supplies a [`Runner`] (it knows how to build a VM from the program); `ptl_rt` only
//! moves values, counts permits (`PTL_THREADS`) and owns channels.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use crate::builtins::Caller;
use crate::error::{Fault, RtResult};
use crate::{Dict, List, Range, Record, RecordType, Set, Str, Tuple, Value};

/// A fault that happened inside a thread, with its full JSON diagnostic.
#[derive(Clone, Debug)]
pub struct ThreadFault {
    pub code: String,
    pub msg: String,
    pub json: String,
}

impl ThreadFault {
    pub fn plain(code: &str, msg: &str) -> ThreadFault {
        let q = |t: &str| crate::builtins::json::dumps_default(&Value::str(t)).unwrap_or_default();
        let json = format!("{{\"code\":{},\"message\":{}}}", q(code), q(msg));
        ThreadFault { code: code.into(), msg: msg.into(), json }
    }

    fn into_fault(self) -> Fault {
        Fault::new("R220", format!("thread faulted with {}: {}", self.code, self.msg))
            .with_hint(self.json)
    }
}

/// A tensor made read-only for sharing: its storage is an `Arc`, a write copies first.
#[derive(Clone)]
pub struct Frozen(ptl_tensor::Tensor);
// SAFETY: the tensor has no autodiff node (`detach`), its storage is atomic, and a shared
// storage is copied before any write, so concurrent holders only ever read.
unsafe impl Send for Frozen {}
unsafe impl Sync for Frozen {}

/// A thread-safe image of a value.
#[derive(Clone)]
pub enum Packet {
    None,
    Int(i64),
    Float(f64),
    Bool(bool),
    Str(Arc<str>),
    List(Vec<Packet>),
    Tuple(Vec<Packet>),
    Dict(Vec<(Packet, Packet)>),
    Set(Vec<Packet>),
    Record(Arc<str>, Vec<Arc<str>>, Vec<Packet>),
    Func(crate::FuncKind, Arc<str>, Vec<Packet>),
    Range(i64, i64, i64),
    Tensor(Frozen),
    /// Thread, sender or receiver handle: kind index and registry id.
    Handle(u8, u64),
}

const KINDS: [&str; 3] = ["Thread", "Sender", "Receiver"];

thread_local! {
    static HANDLE_RT: [Rc<RecordType>; 3] = [
        RecordType::new(KINDS[0], &["id"]),
        RecordType::new(KINDS[1], &["id"]),
        RecordType::new(KINDS[2], &["id"]),
    ];
}

fn handle_kind(v: &Value) -> Option<(u8, u64)> {
    let Value::Record(r) = v else { return None };
    let k = KINDS.iter().position(|k| *k == r.type_name())?;
    let ours = HANDLE_RT.with(|t| Rc::ptr_eq(&t[k], r.ty()));
    match (ours, r.values()) {
        (true, [Value::Int(id)]) => Some((k as u8, *id as u64)),
        _ => None,
    }
}

/// True for the thread, sender and receiver records made by this module.
pub fn is_handle(v: &Value) -> bool {
    handle_kind(v).is_some()
}

fn make_handle(kind: u8, id: u64) -> Value {
    let ty = HANDLE_RT.with(|t| t[kind as usize].clone());
    Value::Record(Record::new(ty, vec![Value::Int(id as i64)]).expect("handle record"))
}

fn cannot_cross(v: &Value) -> Fault {
    Fault::new("R221", format!("a {} cannot cross a thread boundary", v.type_name()))
        .with_hint("send ints, floats, bools, text, lists, tuples, dicts, sets, records, tensors, functions and channel ends")
}

/// Move a value out of this thread. Uniquely owned lists are taken apart; shared ones are copied.
pub fn pack(v: Value) -> RtResult<Packet> {
    let _level = match &v {
        Value::List(_) | Value::Tuple(_) | Value::Dict(_) | Value::Set(_) | Value::Record(_) | Value::Func(_) => Some(crate::nest::level()?),
        _ => None,
    };
    Ok(match v {
        Value::None => Packet::None,
        Value::Int(i) => Packet::Int(i),
        Value::Float(f) => Packet::Float(f),
        Value::Bool(b) => Packet::Bool(b),
        Value::Str(s) => Packet::Str(Arc::from(s.as_str())),
        Value::List(l) => {
            let items = if l.is_unique() { l.into_vec() } else { l.as_slice().to_vec() };
            Packet::List(items.into_iter().map(pack).collect::<RtResult<_>>()?)
        }
        Value::Tuple(t) => Packet::Tuple(t.iter().cloned().map(pack).collect::<RtResult<_>>()?),
        Value::Dict(d) => Packet::Dict(
            d.iter().map(|(k, v)| Ok((pack(k.clone())?, pack(v.clone())?))).collect::<RtResult<_>>()?,
        ),
        Value::Set(s) => Packet::Set(s.iter().cloned().map(pack).collect::<RtResult<_>>()?),
        Value::Range(r) => Packet::Range(r.start(), r.stop(), r.step()),
        Value::Tensor(t) => Packet::Tensor(Frozen(t.raw().detach())),
        Value::Func(f) => Packet::Func(
            f.kind(),
            Arc::from(f.name().as_str()),
            f.captures().iter().cloned().map(pack).collect::<RtResult<_>>()?,
        ),
        ref r @ Value::Record(_) => {
            if let Some((k, id)) = handle_kind(r) {
                return Ok(Packet::Handle(k, id));
            }
            if crate::py::is_handle(r) {
                return Err(cannot_cross(r));
            }
            let Value::Record(r) = r else { unreachable!() };
            Packet::Record(
                Arc::from(r.type_name()),
                r.ty().fields.iter().map(|f| Arc::from(f.as_str())).collect(),
                r.values().iter().cloned().map(pack).collect::<RtResult<_>>()?,
            )
        }
    })
}

/// Rebuild a value inside this thread.
pub fn unpack(p: Packet) -> Value {
    match p {
        Packet::None => Value::None,
        Packet::Int(i) => Value::Int(i),
        Packet::Float(f) => Value::Float(f),
        Packet::Bool(b) => Value::Bool(b),
        Packet::Str(s) => Value::Str(Str::new(&s)),
        Packet::List(v) => Value::List(List::from_vec(v.into_iter().map(unpack).collect())),
        Packet::Tuple(v) => Value::Tuple(Tuple::new(v.into_iter().map(unpack).collect())),
        Packet::Dict(v) => Value::Dict(
            Dict::from_pairs(v.into_iter().map(|(k, v)| (unpack(k), unpack(v)))).expect("keys were hashable"),
        ),
        Packet::Set(v) => Value::Set(Set::from_values(v.into_iter().map(unpack)).expect("items were hashable")),
        Packet::Range(a, b, c) => Value::Range(Range::new(a, b, c).expect("range step was valid")),
        Packet::Tensor(t) => Value::Tensor(crate::Tensor::new(t.0)),
        Packet::Func(kind, name, caps) => {
            Value::Func(crate::Func::new(kind, &name, caps.into_iter().map(unpack).collect()))
        }
        Packet::Record(name, fields, values) => {
            let fields: Vec<&str> = fields.iter().map(|f| &**f).collect();
            let ty = RecordType::new(&name, &fields);
            Value::Record(Record::new(ty, values.into_iter().map(unpack).collect()).expect("record arity"))
        }
        Packet::Handle(k, id) => make_handle(k, id),
    }
}

// ---------------------------------------------------------------------------------------------
// tier hook

/// Global values of the spawning VM, by slot, taken when the thread starts.
pub struct Globals {
    pub values: Vec<Packet>,
    pub live: Vec<bool>,
}

/// One execution context owned by one thread. A tier may share immutable machine code,
/// but its values, host state and mutable tier counters belong to this isolate.
pub trait Isolate {
    fn call(&mut self, f: &Value, args: &[Value]) -> Result<Value, ThreadFault>;
    /// Text the isolate printed since the last call. It reaches the parent's output at join,
    /// in a fixed order, so output never interleaves.
    fn take_output(&mut self) -> String;
}

/// Supplied by the tier: enters an isolate over the same program on the calling worker.
/// Implementations may retain worker-local VMs and share finalized code. Only Packets and
/// thread-safe code/cache metadata may cross this boundary; runtime Rc values never do.
pub trait Runner: Send + Sync {
    fn start(&self, globals: Option<&Globals>, work: &mut dyn FnMut(&mut dyn Isolate));
    /// Opt into the native tier without replacing this program's runner or thread group.
    fn enable_native(&self) {}
}

thread_local! {
    static RUNNER: RefCell<Option<Arc<dyn Runner>>> = const { RefCell::new(None) };
    static GROUP: RefCell<Option<Arc<Group>>> = const { RefCell::new(None) };
    static HOLDS: Cell<bool> = const { Cell::new(false) };
}

/// The tier installs its runner on the thread that runs the program (and workers inherit it).
/// This also starts a new thread group: the program's main thread is its one live thread.
pub fn install(r: Arc<dyn Runner>) {
    RUNNER.with(|c| *c.borrow_mut() = Some(r));
    GROUP.with(|g| *g.borrow_mut() = Some(Arc::new(Group::new())));
}

/// Embedded native executors use the same runner as CLI execution.
pub fn enable_native() {
    RUNNER.with(|r| {
        if let Some(r) = r.borrow().as_ref() { r.enable_native(); }
    });
}

/// A pool worker takes on the runner and group of the program whose job it runs.
fn install_in(r: Arc<dyn Runner>, g: Arc<Group>) {
    RUNNER.with(|c| *c.borrow_mut() = Some(r));
    GROUP.with(|c| *c.borrow_mut() = Some(g));
}

fn group() -> Arc<Group> {
    GROUP.with(|g| g.borrow().clone()).expect("thread group")
}

// ---------------------------------------------------------------------------------------------
// deadlock detection
//
// A group is the threads of one program. Every thread that exists (running, queued or blocked)
// is `live`. A thread that waits in `recv`, `join` or a `par_map` registers what it waits for.
// When every live thread is waiting and none of the things it waits for can happen (queue empty
// and open, thread unfinished), nothing can ever wake anyone: that is a deadlock (R221).

type Ready = Box<dyn Fn() -> bool + Send + Sync>;

struct GroupState {
    live: usize,
    waiters: HashMap<u64, Ready>,
}
struct Group {
    state: Mutex<GroupState>,
}

/// How often a blocked thread looks for a deadlock.
const POLL: Duration = Duration::from_millis(20);

impl Group {
    fn new() -> Group {
        Group { state: Mutex::new(GroupState { live: 1, waiters: HashMap::new() }) }
    }
    fn add_live(&self, n: usize) {
        self.state.lock().unwrap().live += n;
    }
    fn exit(&self) {
        self.state.lock().unwrap().live -= 1;
    }
    fn wait_for(self: &Arc<Self>, ready: Ready) -> Waiting {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.state.lock().unwrap().waiters.insert(id, ready);
        Waiting(self.clone(), id)
    }
    fn deadlocked(&self) -> bool {
        let g = self.state.lock().unwrap();
        g.waiters.len() >= g.live && !g.waiters.values().any(|r| r())
    }
}
struct Waiting(Arc<Group>, u64);
impl Drop for Waiting {
    fn drop(&mut self) {
        self.0.state.lock().unwrap().waiters.remove(&self.1);
    }
}

fn deadlock() -> Fault {
    Fault::new("R221", "deadlock: every live thread is blocked in recv or join, so nothing can wake them")
        .with_hint("close the channel (tx.close()) or send before you recv; join only threads that can finish")
}

/// Wait on `cv` until `take` yields a value; raise R221 when the whole group is deadlocked.
fn wait_on<S, T>(
    group: &Arc<Group>,
    lock: &Mutex<S>,
    cv: &Condvar,
    ready: Ready,
    mut take: impl FnMut(&mut S) -> Option<T>,
) -> RtResult<T> {
    let _waiting = group.wait_for(ready);
    let mut st: MutexGuard<S> = lock.lock().unwrap();
    loop {
        if let Some(v) = take(&mut st) {
            return Ok(v);
        }
        let (g, t) = cv.wait_timeout(st, POLL).unwrap();
        st = g;
        if t.timed_out() {
            drop(st);
            if group.deadlocked() {
                return Err(deadlock());
            }
            st = lock.lock().unwrap();
        }
    }
}

// ---------------------------------------------------------------------------------------------
// worker pool: threads live on after their job, so the tier can keep a warm VM per worker

type Job = Box<dyn FnOnce() + Send>;
struct PoolState {
    queue: VecDeque<Job>,
    idle: usize,
}
struct Pool {
    state: Mutex<PoolState>,
    cv: Condvar,
}
static POOL: Pool = Pool { state: Mutex::new(PoolState { queue: VecDeque::new(), idle: 0 }), cv: Condvar::new() };

fn worker_loop() {
    let mut g = POOL.state.lock().unwrap();
    loop {
        if let Some(job) = g.queue.pop_front() {
            drop(g);
            job();
            g = POOL.state.lock().unwrap();
        } else {
            g.idle += 1;
            g = POOL.cv.wait(g).unwrap();
            g.idle -= 1;
        }
    }
}

/// Run `job` on an idle pool worker, or on a new one (so blocked workers never starve it).
fn submit(job: Job) -> RtResult<()> {
    // A sandboxed program's threads inherit its sandbox (policy and shared budgets).
    let job: Job = match crate::sandbox::current() {
        Some(state) => Box::new(move || {
            let _sandbox = crate::sandbox::attach(state);
            job()
        }),
        None => job,
    };
    let mut g = POOL.state.lock().unwrap();
    g.queue.push_back(job);
    if g.queue.len() > g.idle {
        if let Err(e) = std::thread::Builder::new().stack_size(worker_stack()).spawn(worker_loop) {
            if g.idle == 0 {
                g.queue.pop_back();
                return Err(Fault::new("R221", format!("cannot start a thread: {e}")));
            }
        }
    }
    POOL.cv.notify_one();
    Ok(())
}

fn runner() -> RtResult<Arc<dyn Runner>> {
    RUNNER.with(|c| c.borrow().clone()).ok_or_else(|| {
        Fault::new("R221", "threads need the vm or jit tier").with_hint("run with `potato run f.ptl` (default tier)")
    })
}

// ---------------------------------------------------------------------------------------------
// permits (PTL_THREADS)

/// The most worker threads that run at the same time: `PTL_THREADS`, else the CPU count.
pub fn limit() -> usize {
    static LIMIT: OnceLock<usize> = OnceLock::new();
    *LIMIT.get_or_init(|| {
        std::env::var("PTL_THREADS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|n| *n > 0)
            .unwrap_or_else(|| std::thread::available_parallelism().map_or(1, |n| n.get()))
    })
}

struct Permits {
    free: Mutex<Option<usize>>,
    cv: Condvar,
}
static PERMITS: Permits = Permits { free: Mutex::new(None), cv: Condvar::new() };

fn acquire() {
    let mut g = PERMITS.free.lock().unwrap();
    loop {
        let free = g.get_or_insert_with(limit);
        if *free > 0 {
            *free -= 1;
            break;
        }
        g = PERMITS.cv.wait(g).unwrap();
    }
    HOLDS.with(|h| h.set(true));
}

fn release() {
    let mut g = PERMITS.free.lock().unwrap();
    *g.get_or_insert_with(limit) += 1;
    PERMITS.cv.notify_one();
    HOLDS.with(|h| h.set(false));
}

/// Run a blocking wait without keeping a permit, so waiting never starves other threads.
fn blocking<T>(f: impl FnOnce() -> T) -> T {
    let held = HOLDS.with(|h| h.get());
    if held {
        release();
    }
    let out = f();
    if held {
        acquire();
    }
    out
}

// ---------------------------------------------------------------------------------------------
// registries

type Outcome = Result<Packet, ThreadFault>;
/// Printed text, and the value or fault.
type Done = (String, Outcome);

static NEXT: AtomicU64 = AtomicU64::new(1);
static THREADS: Mutex<Option<HashMap<u64, Arc<Slot>>>> = Mutex::new(None);

/// Where a spawned thread leaves its result.
struct Slot {
    done: Mutex<Option<Done>>,
    cv: Condvar,
}
static CHANNELS: Mutex<Option<HashMap<u64, Arc<Chan>>>> = Mutex::new(None);

struct ChanState {
    queue: VecDeque<Packet>,
    closed: bool,
}
struct Chan {
    state: Mutex<ChanState>,
    cv: Condvar,
}

fn chan_of(id: u64) -> RtResult<Arc<Chan>> {
    CHANNELS
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|m| m.get(&id).cloned())
        .ok_or_else(|| Fault::new("R221", "channel does not exist"))
}

fn panic_fault(e: Box<dyn std::any::Any + Send>) -> ThreadFault {
    let msg = e
        .downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| e.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "thread panicked".into());
    ThreadFault::plain("I799", &msg)
}

fn globals_of(caller: &mut dyn Caller) -> Option<Arc<Globals>> {
    caller.globals().map(Arc::new)
}

/// Build the global snapshot a tier takes from its VM (unsendable globals stay unset).
pub fn snapshot(values: &[Value], live: &[bool]) -> Globals {
    let mut out = Vec::with_capacity(values.len());
    let mut lv = Vec::with_capacity(values.len());
    for (v, l) in values.iter().zip(live) {
        match (*l).then(|| pack(v.clone())) {
            Some(Ok(p)) => {
                out.push(p);
                lv.push(true);
            }
            _ => {
                out.push(Packet::None);
                lv.push(false);
            }
        }
    }
    Globals { values: out, live: lv }
}

fn worker_stack() -> usize {
    32 << 20
}

// ---------------------------------------------------------------------------------------------
// builtins

pub fn handles(name: &str) -> bool {
    matches!(name, "spawn" | "chan" | "par_map")
}

pub fn call(name: &str, args: &[Value], caller: &mut dyn Caller, write: &mut dyn FnMut(&str) -> RtResult<()>) -> RtResult<Value> {
    match name {
        "chan" => {
            if !args.is_empty() {
                return Err(Fault::wrong_type("chan() takes no arguments"));
            }
            runner()?;
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let chan = Arc::new(Chan { state: Mutex::new(ChanState { queue: VecDeque::new(), closed: false }), cv: Condvar::new() });
            CHANNELS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, chan);
            Ok(Value::tuple(vec![make_handle(1, id), make_handle(2, id)]))
        }
        "spawn" => {
            let (f, rest) = args.split_first().ok_or_else(|| Fault::wrong_type("spawn needs a function"))?;
            if !matches!(f, Value::Func(_)) {
                return Err(Fault::wrong_type("spawn needs a function and its arguments"));
            }
            let runner = runner()?;
            let globals = globals_of(caller);
            let fp = pack(f.clone())?;
            let ap: Vec<Packet> = rest.iter().cloned().map(pack).collect::<RtResult<_>>()?;
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let slot = Arc::new(Slot { done: Mutex::new(None), cv: Condvar::new() });
            let group = group();
            group.add_live(1);
            let job = {
                let (slot, group) = (slot.clone(), group.clone());
                move || {
                    acquire();
                    install_in(runner.clone(), group.clone());
                    let mut out: Option<Outcome> = None;
                    let mut printed = String::new();
                    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        runner.start(globals.as_deref(), &mut |iso| {
                            let f = unpack(fp.clone());
                            let a: Vec<Value> = ap.iter().cloned().map(unpack).collect();
                            out = Some(iso.call(&f, &a).and_then(|v| {
                                pack(v).map_err(|e| ThreadFault::plain(e.code, &e.msg))
                            }));
                            printed = iso.take_output();
                        });
                    }));
                    release();
                    let done = match res {
                        Ok(()) => (printed, out.unwrap_or_else(|| Err(ThreadFault::plain("I799", "thread did not start")))),
                        Err(e) => (printed, Err(panic_fault(e))),
                    };
                    *slot.done.lock().unwrap() = Some(done);
                    slot.cv.notify_all();
                    group.exit();
                }
            };
            if let Err(e) = submit(Box::new(job)) {
                group.exit();
                return Err(e);
            }
            THREADS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, slot);
            Ok(make_handle(0, id))
        }
        "par_map" => par_map(args, caller, write),
        _ => unreachable!(),
    }
}

type Items = Vec<(usize, Done)>;
struct MapRun {
    items: Vec<Packet>,
    fp: Packet,
    next: AtomicUsize,
    first_fail: AtomicUsize,
    collected: Mutex<Items>,
    left: Mutex<usize>,
    cv: Condvar,
}

fn par_map(args: &[Value], caller: &mut dyn Caller, write: &mut dyn FnMut(&str) -> RtResult<()>) -> RtResult<Value> {
    let [f, xs] = args else {
        return Err(Fault::wrong_type("par_map takes a function and one iterable"));
    };
    if !matches!(f, Value::Func(_)) {
        return Err(Fault::wrong_type("par_map needs a function first"));
    }
    let items: Vec<Packet> = xs.iter()?.map(pack).collect::<RtResult<_>>()?;
    let n = items.len();
    if n == 0 {
        return Ok(Value::list(vec![]));
    }
    let runner = runner()?;
    let globals = globals_of(caller);
    let fp = pack(f.clone())?;
    let workers = limit().min(n);
    let run = Arc::new(MapRun {
        items,
        fp,
        next: AtomicUsize::new(0),
        first_fail: AtomicUsize::new(usize::MAX),
        collected: Mutex::new(Vec::with_capacity(n)),
        left: Mutex::new(workers),
        cv: Condvar::new(),
    });
    let group = group();
    group.add_live(workers);
    let mut started = 0;
    let mut start_err = None;
    for _ in 0..workers {
        let (run, runner, globals, group) = (run.clone(), runner.clone(), globals.clone(), group.clone());
        let job = move || {
            acquire();
            install_in(runner.clone(), group.clone());
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                runner.start(globals.as_deref(), &mut |iso| {
                    let f = unpack(run.fp.clone());
                    let mut mine: Items = vec![];
                    loop {
                        let i = run.next.fetch_add(1, Ordering::Relaxed);
                        if i >= run.items.len() || i > run.first_fail.load(Ordering::Relaxed) {
                            break;
                        }
                        let out = iso
                            .call(&f, &[unpack(run.items[i].clone())])
                            .and_then(|v| pack(v).map_err(|e| ThreadFault::plain(e.code, &e.msg)));
                        if out.is_err() {
                            run.first_fail.fetch_min(i, Ordering::Relaxed);
                        }
                        mine.push((i, (iso.take_output(), out)));
                    }
                    run.collected.lock().unwrap().extend(mine);
                });
            }));
            if let Err(e) = r {
                run.first_fail.fetch_min(0, Ordering::Relaxed);
                run.collected.lock().unwrap().push((0, (String::new(), Err(panic_fault(e)))));
            }
            release();
            *run.left.lock().unwrap() -= 1;
            run.cv.notify_all();
            group.exit();
        };
        match submit(Box::new(job)) {
            Ok(()) => started += 1,
            Err(e) => {
                start_err = Some(e);
                break;
            }
        }
    }
    if started < workers {
        // Workers that never started will never finish: forget them.
        group.state.lock().unwrap().live -= workers - started;
        *run.left.lock().unwrap() -= workers - started;
    }
    let waited = blocking(|| {
        let r = run.clone();
        wait_on(&group, &run.left, &run.cv, Box::new(move || *r.left.lock().unwrap() == 0), |left| (*left == 0).then_some(()))
    });
    if let Some(e) = start_err {
        return Err(e);
    }
    waited?;
    let collected = std::mem::take(&mut *run.collected.lock().unwrap());
    let mut done = collected;
    done.sort_by_key(|(i, _)| *i);
    let mut out = Vec::with_capacity(n);
    for (_, (printed, r)) in done {
        if !printed.is_empty() {
            write(&printed)?;
        }
        match r {
            Ok(p) => out.push(unpack(p)),
            Err(f) => return Err(f.into_fault()),
        }
    }
    Ok(Value::list(out))
}

// ---------------------------------------------------------------------------------------------
// methods: h.join(), tx.send(v), tx.close(), rx.recv(), rx.try_recv()

pub fn method(receiver: &Value, name: &str, args: &[Value], write: &mut dyn FnMut(&str) -> RtResult<()>) -> RtResult<Value> {
    let (kind, id) = handle_kind(receiver).expect("thread handle");
    let arity = |n: usize| {
        if args.len() == n {
            Ok(())
        } else {
            Err(Fault::wrong_type(format!("{name}() takes {n} argument(s)")))
        }
    };
    match (kind, name) {
        (0, "join") => {
            arity(0)?;
            let slot = THREADS
                .lock()
                .unwrap()
                .as_mut()
                .and_then(|m| m.remove(&id))
                .ok_or_else(|| Fault::new("R221", "thread was already joined"))?;
            let waited = blocking(|| {
                let s = slot.clone();
                wait_on(&group(), &slot.done, &slot.cv, Box::new(move || s.done.lock().unwrap().is_some()), |d| d.take())
            });
            match waited {
                Ok((printed, r)) => {
                    if !printed.is_empty() {
                        write(&printed)?;
                    }
                    r.map(unpack).map_err(ThreadFault::into_fault)
                }
                Err(e) => {
                    // Still unfinished: let a later join try again.
                    THREADS.lock().unwrap().get_or_insert_with(HashMap::new).insert(id, slot);
                    Err(e)
                }
            }
        }
        (1, "send") => {
            arity(1)?;
            let p = pack(args[0].clone())?;
            let c = chan_of(id)?;
            let mut st = c.state.lock().unwrap();
            if st.closed {
                return Err(Fault::new("R221", "send on a closed channel"));
            }
            st.queue.push_back(p);
            c.cv.notify_one();
            Ok(Value::None)
        }
        (1, "close") => {
            arity(0)?;
            let c = chan_of(id)?;
            c.state.lock().unwrap().closed = true;
            c.cv.notify_all();
            Ok(Value::None)
        }
        (2, "recv") => {
            arity(0)?;
            let c = chan_of(id)?;
            let ready: Ready = {
                let c = c.clone();
                Box::new(move || {
                    let st = c.state.lock().unwrap();
                    !st.queue.is_empty() || st.closed
                })
            };
            let got = blocking(|| {
                wait_on(&group(), &c.state, &c.cv, ready, |st| match st.queue.pop_front() {
                    Some(p) => Some(Some(p)),
                    None => st.closed.then_some(None),
                })
            })?;
            Ok(got.map_or(Value::None, unpack))
        }
        (2, "try_recv") => {
            arity(0)?;
            let c = chan_of(id)?;
            let got = c.state.lock().unwrap().queue.pop_front();
            Ok(got.map_or(Value::None, unpack))
        }
        _ => Err(Fault::wrong_type(format!("{} has no method {name}", KINDS[kind as usize]))),
    }
}
