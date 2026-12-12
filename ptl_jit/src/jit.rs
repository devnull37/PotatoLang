//! Lowering IR to Cranelift and JIT-compiling it in memory.
//!
//! Values are lowered as sequences of slots (see [`crate::abi`]). Reference-counted slots
//! (lists, handles, tensors) follow one rule: every expression result is *owned* (+1), except
//! where an operand is only inspected (`len`, indexing, field reads, comparisons, host
//! arguments): there a local is *borrowed* without touching its count. Expressions never
//! change locals, so a borrowed local stays valid until the operation ends.

use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::time::{Duration, Instant};
use std::borrow::Cow;
use crate::cache::{Artifact, Blob, DiskCache, SharedCode};
use cranelift_module::DataId;
use std::path::PathBuf;
use cranelift_codegen::inline::{Inline, InlineCommand};

use cranelift_codegen::ir::condcodes::{FloatCC, IntCC};
use cranelift_codegen::ir::{
    self, types, AbiParam, BlockArg, InstBuilder, MemFlagsData, Signature, StackSlotData, StackSlotKind, UserFuncName,
};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{default_libcall_names, Linkage, Module as ClifModule};

use crate::abi::{self, ElemInfo, HandleFn, ListHdr, SlotKind, TensorDesc, LIST_CAP, LIST_DATA, LIST_LEN, LIST_RC};
use crate::abi::{TENSOR_DATA, TENSOR_RC, TENSOR_SHAPE, TENSOR_STRIDES};
use crate::error::{CallError, ErrorKind, JitError, RuntimeError};
use crate::ir::*;
use crate::layout::{self, Slot};
use crate::range::{Facts, Range};
use crate::runtime::{self, RtCtx, OFF_DEPTH, OFF_HAS_ERROR, OFF_STACK_LIMIT};
use crate::verify::{type_of, verify};

type V = ir::Value;

/// Speed-tier policy: two rounds (each one level), at most 512 added CLIF instructions per
/// caller per round, and at most 160 instructions per callee. Keep loop continuation entries out
/// of inlining; their function address identifies the replacement tier.
struct Inlining<'a> {
    bodies: &'a HashMap<u32, ir::Function>,
    budget: usize,
}
impl Inline for Inlining<'_> {
    fn inline(&mut self, caller: &ir::Function, _: ir::Inst, _: ir::Opcode,
        callee: ir::FuncRef, _: &[V]) -> InlineCommand<'_> {
        let ir::ExternalName::User(name) = caller.dfg.ext_funcs[callee].name else {
            return InlineCommand::KeepCall;
        };
        let name = &caller.params.user_named_funcs()[name];
        if name.namespace != 0 { return InlineCommand::KeepCall; }
        let Some(body) = self.bodies.get(&name.index) else { return InlineCommand::KeepCall; };
        let size = body.layout.blocks().map(|b| body.layout.block_insts(b).count()).sum::<usize>();
        if size > self.budget { return InlineCommand::KeepCall; }
        self.budget -= size;
        InlineCommand::Inline { callee: Cow::Borrowed(body), visit_callee: false }
    }
}
/// Does `pred` hold for `e` or any sub-expression?
fn any_expr(e: &Expr, pred: &mut impl FnMut(&Expr) -> bool) -> bool {
    use ExprKind::*;
    if pred(e) { return true; }
    match &e.kind {
        Unary(_, a) | Some(_, a) | IsNone(a) | Unwrap(a) | Field(a, _) | Len(a) => any_expr(a, pred),
        Binary(_, a, b) | ListRepeat(_, a, b) | Index(a, b) | TensorDim(a, b) => any_expr(a, pred) || any_expr(b, pred),
        Cond(c, a, b) => any_expr(c, pred) || any_expr(a, pred) || any_expr(b, pred),
        Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => args.iter().any(|e| any_expr(e, pred)),
        TensorGet(e, args) => any_expr(e, pred) || args.iter().any(|e| any_expr(e, pred)),
        I64(_) | F64(_) | Bool(_) | Local(_) | NoneOf(_) | Static(..) => false,
    }
}
fn any_place_expr(p: &Place, pred: &mut impl FnMut(&Expr) -> bool) -> bool {
    p.path.iter().any(|el| matches!(el, PlaceElem::Index(e) if any_expr(e, pred)))
}
fn any_stmt_expr(s: &Stmt, pred: &mut impl FnMut(&Expr) -> bool) -> bool {
    match &s.kind {
        StmtKind::Set(_, e) | StmtKind::Expr(e) | StmtKind::Return(Some(e)) => any_expr(e, pred),
        StmtKind::Assign(p, e) | StmtKind::Push(p, e) => any_expr(e, pred) || any_place_expr(p, pred),
        StmtKind::Pop(p, _) => any_place_expr(p, pred),
        StmtKind::If(c, a, b) => any_expr(c, pred) || a.iter().chain(b).any(|s| any_stmt_expr(s, pred)),
        StmtKind::While(c, body) => any_expr(c, pred) || body.iter().any(|s| any_stmt_expr(s, pred)),
        StmtKind::ForRange { start, end, step, body, .. } => any_expr(start, pred) || any_expr(end, pred)
            || step.as_ref().is_some_and(|e| any_expr(e, pred)) || body.iter().any(|s| any_stmt_expr(s, pred)),
        StmtKind::Break | StmtKind::Continue | StmtKind::Return(None) => false,
    }
}
/// A function that calls neither IR functions nor host functions cannot recurse or re-enter
/// the embedder, so its frame is small and bounded and the call-depth counter is unobservable.
fn is_leaf(f: &Function) -> bool {
    !f.body.iter().any(|s| any_stmt_expr(s, &mut |e| matches!(e.kind, ExprKind::Call(..) | ExprKind::CallHost(..))))
}

fn expr_size(e: &Expr) -> usize {
    let mut n = 0;
    any_expr(e, &mut |_| { n += 1; false });
    n
}

fn has_loop(body: &[Stmt]) -> bool {
    body.iter().any(|s| match &s.kind {
        StmtKind::While(..) | StmtKind::ForRange { .. } => true,
        StmtKind::If(_, yes, no) => has_loop(yes) || has_loop(no),
        _ => false,
    })
}
fn is_strip_mineable(body: &[Stmt]) -> bool {
    !has_loop(body)
        && !body.iter().any(|s| {
            any_stmt_expr(s, &mut |e| {
                matches!(e.kind, ExprKind::Call(..) | ExprKind::CallHost(..))
            })
        })
}
fn has_break_or_continue(body: &[Stmt]) -> bool {
    body.iter().any(|s| match &s.kind {
        StmtKind::Break | StmtKind::Continue => true,
        StmtKind::If(_, y, n) => has_break_or_continue(y) || has_break_or_continue(n),
        _ => false,
    })
}
fn stmt_count(body: &[Stmt]) -> usize {
    body.iter().map(|s| 1 + match &s.kind {
        StmtKind::If(_, y, n) => stmt_count(y) + stmt_count(n),
        StmtKind::While(_, b) | StmtKind::ForRange { body: b, .. } => stmt_count(b),
        _ => 0,
    }).sum()
}
fn writes_local(body: &[Stmt], local: LocalId) -> bool {
    body.iter().any(|s| match &s.kind {
        StmtKind::Set(l, _) => *l == local,
        StmtKind::Assign(p, _) | StmtKind::Push(p, _) => p.local == local,
        StmtKind::Pop(p, dest) => p.local == local || *dest == Some(local),
        StmtKind::If(_, yes, no) => writes_local(yes, local) || writes_local(no, local),
        StmtKind::While(_, body) => writes_local(body, local),
        StmtKind::ForRange { var, body, .. } => *var == local || writes_local(body, local),
        _ => false,
    })
}

fn expr_locals(e: &Expr, visit: &mut impl FnMut(LocalId, bool)) {
    use ExprKind::*;
    match &e.kind {
        Local(l) => visit(*l, false),
        Unary(_, e) | Some(_, e) | IsNone(e) | Unwrap(e) | Field(e, _) | Len(e) => expr_locals(e, visit),
        Binary(_, a, b) | ListRepeat(_, a, b) | Index(a, b) | TensorDim(a, b) => { expr_locals(a, visit); expr_locals(b, visit); }
        Cond(c, a, b) => { expr_locals(c, visit); expr_locals(a, visit); expr_locals(b, visit); }
        Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => for e in args { expr_locals(e, visit); },
        TensorGet(e, args) => { expr_locals(e, visit); for e in args { expr_locals(e, visit); } }
        I64(_) | F64(_) | Bool(_) | NoneOf(_) | Static(..) => {}
    }
}
fn stmt_locals(s: &Stmt, visit: &mut impl FnMut(LocalId, bool)) {
    fn place(p: &Place, visit: &mut impl FnMut(LocalId, bool)) {
        visit(p.local, false); visit(p.local, true);
        for e in &p.path { if let PlaceElem::Index(e) = e { expr_locals(e, visit); } }
    }
    use StmtKind::*;
    match &s.kind {
        Set(l, e) => { expr_locals(e, visit); visit(*l, true); }
        Assign(p, e) | Push(p, e) => { expr_locals(e, visit); place(p, visit); }
        Pop(p, dest) => { place(p, visit); if let Some(l) = dest { visit(*l, true); } }
        Expr(e) | Return(Some(e)) => expr_locals(e, visit),
        If(e, yes, no) => { expr_locals(e, visit); for s in yes.iter().chain(no) { stmt_locals(s, visit); } }
        While(e, body) => { expr_locals(e, visit); for s in body { stmt_locals(s, visit); } }
        ForRange { var, start, end, step, body } => {
            visit(*var, true); expr_locals(start, visit); expr_locals(end, visit);
            if let Some(e) = step { expr_locals(e, visit); }
            for s in body { stmt_locals(s, visit); }
        }
        Break | Continue | Return(None) => {}
    }
}
fn local_accesses(f: &Function) -> Vec<(usize, usize)> {
    let mut counts = vec![(0, 0); f.locals.len()];
    for s in &f.body { stmt_locals(s, &mut |l, write| {
        if write { counts[l.0 as usize].1 += 1; } else { counts[l.0 as usize].0 += 1; }
    }); }
    counts
}

/// RC-bearing parameters that are never written in `f` (plus single-assignment `$tmp`
/// snapshot views whose entire lifetime precedes any write to their source local) can be
/// borrowed without retain/release traffic. Returning or escaping a borrowed value still
/// retains via `Lower::owned`.
fn compute_borrowed(m: &Module, f: &Function, accesses: &[(usize, usize)]) -> HashSet<LocalId> {
    let mut result: HashSet<LocalId> = (0..f.n_params)
        .filter(|&k| m.has_rc(f.locals[k].ty) && accesses[k].1 == 0)
        .map(|k| LocalId(k as u32))
        .collect();
    let mut immutable_borrowed = result.clone();
    fn aliases(ss: &[Stmt], edges: &mut Vec<(LocalId, LocalId)>) {
        for s in ss {
            match &s.kind {
                StmtKind::Set(a, Expr { kind: ExprKind::Local(b), .. }) => edges.push((*a, *b)),
                StmtKind::If(_, a, b) => { aliases(a, edges); aliases(b, edges); }
                StmtKind::While(_, b) | StmtKind::ForRange { body: b, .. } => aliases(b, edges),
                _ => {}
            }
        }
    }
    let mut edges = Vec::new();
    aliases(&f.body, &mut edges);
    fn views(ss: &[Stmt], m: &Module, f: &Function, accesses: &[(usize, usize)], result: &mut HashSet<LocalId>) {
        for (def, s) in ss.iter().enumerate() {
            if let StmtKind::Set(a, Expr { kind: ExprKind::Local(b), .. }) = &s.kind {
                let ak = a.0 as usize;
                if m.has_rc(f.locals[ak].ty) && f.locals[ak].name.starts_with("$tmp") && accesses[ak].1 == 1 {
                    let mut uses = 0usize;
                    let mut last = def;
                    for (n, st) in ss.iter().enumerate() {
                        stmt_locals(st, &mut |l, write| if l == *a && !write { uses += 1; last = n; });
                    }
                    let safe = uses > 0
                        && uses == accesses[ak].0
                        && last > def
                        && ss[def + 1..=last].iter().enumerate().all(|(n, st)| {
                            let mut changes = false;
                            stmt_locals(st, &mut |l, write| if l == *b && write { changes = true; });
                            !changes || (def + 1 + n == last && matches!(&st.kind, StmtKind::Assign(p, _) if p.local == *b && !p.path.is_empty()))
                        });
                    if safe { result.insert(*a); }
                }
            }
            match &s.kind {
                StmtKind::If(_, a, b) => { views(a, m, f, accesses, result); views(b, m, f, accesses, result); }
                StmtKind::While(_, b) | StmtKind::ForRange { body: b, .. } => views(b, m, f, accesses, result),
                _ => {}
            }
        }
    }
    views(&f.body, m, f, accesses, &mut result);
    loop {
        let old = immutable_borrowed.len();
        for &(a, b) in &edges {
            let ak = a.0 as usize;
            if m.has_rc(f.locals[ak].ty) && accesses[ak].1 == 1 && immutable_borrowed.contains(&b) {
                immutable_borrowed.insert(a);
                result.insert(a);
            }
        }
        if immutable_borrowed.len() == old { break; }
    }
    result
}

/// Owned locals that back a borrowed view in `f` must not be released early in `block_body`.
fn compute_owners(f: &Function, borrowed: &HashSet<LocalId>) -> HashSet<LocalId> {
    let mut owners = HashSet::new();
    fn visit(ss: &[Stmt], borrowed: &HashSet<LocalId>, owners: &mut HashSet<LocalId>) {
        for s in ss {
            match &s.kind {
                StmtKind::Set(a, Expr { kind: ExprKind::Local(b), .. })
                    if borrowed.contains(a) && !borrowed.contains(b) => { owners.insert(*b); }
                StmtKind::If(_, a, b) => { visit(a, borrowed, owners); visit(b, borrowed, owners); }
                StmtKind::While(_, b) | StmtKind::ForRange { body: b, .. } => visit(b, borrowed, owners),
                _ => {}
            }
        }
    }
    visit(&f.body, borrowed, &mut owners);
    owners
}

fn borrowed_params_of(m: &Module) -> Vec<Vec<bool>> {
    m.funcs.iter().map(|f| {
        let accesses = local_accesses(f);
        (0..f.n_params)
            .map(|k| m.has_rc(f.locals[k].ty) && accesses[k].1 == 0)
            .collect()
    }).collect()
}

/// Cranelift optimization level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OptLevel {
    None,
    Speed,
    SpeedAndSize,
}

#[derive(Clone, Debug)]
struct HostFn {
    params: Vec<Ty>,
    ret: Option<Ty>,
    ptr: usize,
    uniform: bool,
}

/// The JIT: a registry of host functions and handle types plus compile settings. Cheap to keep
/// around; every `compile` produces an independent `CompiledModule` that owns its machine code.
#[derive(Clone)]
pub struct Jit {
    hosts: HashMap<String, HostFn>,
    handles: HashMap<String, (HandleFn, HandleFn)>,
    opt_level: OptLevel,
    /// Default stack budget (bytes below the caller's stack pointer) for calls.
    pub stack_budget: usize,
    /// Run the Cranelift IR verifier (on by default in debug builds).
    pub verify_clif: bool,
    /// If set, entering an IR function when this many IR frames are active is a
    /// `StackOverflow` error (exact call-depth parity with an interpreter's recursion limit).
    /// The byte-based stack guard stays on either way.
    pub max_call_depth: Option<u32>,
    /// Print the Cranelift IR and the machine code of every function to stderr
    /// (also enabled by the `PTL_JIT_DUMP` environment variable).
    pub dump: bool,
    /// Enable countdown profiling and replaceable internal calls for the cold tier.
    pub tiered: bool,
    /// Emit ownership-transferring loop continuation entries for tier replacement.
    pub osr: bool,
    /// P10 count only the bounds checks that survive the range proof.
    pub profiling: bool,
    /// Sandbox metering: every function entry and loop back-edge decrements an inline fuel
    /// counter on the context and calls the `CallOptions::fuel` refill when it runs out, so no
    /// native loop can outrun a fuel or wall-time budget. Off by default (no code emitted).
    pub fuel_checks: bool,
    entry_guards: HashMap<u32, unsafe extern "C" fn(*mut RtCtx, u32, *const u64)>,
    /// Optional persistent cache. The CLI enables the user-cache default.
    pub cache_dir: Option<PathBuf>,
    /// Process-local in-memory artifact cache (never touches disk; isolates metered/unmetered via key).
    pub memory_cache: bool,
    cache_only: bool,
    /// Semantic identity for opaque static values (addresses alone cannot key a cache).
    pub static_keys: HashMap<usize, String>,
}

impl Default for Jit {
    fn default() -> Self {
        Jit::new()
    }
}

/// The machine class of a single-slot type at the host ABI.
fn abi_class(t: Ty) -> u8 {
    match t {
        Ty::I64 => 0,
        Ty::F64 => 1,
        Ty::Bool => 2,
        _ => 3,
    }
}

impl Jit {
    /// A JIT for the host ISA at `opt_level = speed`, with the built-in hosts
    /// `print_i64(i64)`, `print_f64(f64)` and `print_bool(bool)` registered.
    pub fn new() -> Jit {
        let mut j = Jit {
            hosts: HashMap::new(),
            handles: HashMap::new(),
            opt_level: OptLevel::Speed,
            stack_budget: 1 << 20,
            verify_clif: cfg!(debug_assertions),
            dump: std::env::var_os("PTL_JIT_DUMP").is_some(),
            tiered: false,
            osr: false,
            profiling: false,
            fuel_checks: false,
            entry_guards: HashMap::new(),
            cache_dir: None,
            memory_cache: false,
            cache_only: false,
            static_keys: HashMap::new(),
            max_call_depth: None,
        };
        unsafe {
            j.register_host("print_i64", &[Ty::I64], None, runtime::host_print_i64 as *const () as *const u8);
            j.register_host("print_f64", &[Ty::F64], None, runtime::host_print_f64 as *const () as *const u8);
            j.register_host("print_bool", &[Ty::Bool], None, runtime::host_print_bool as *const () as *const u8);
        }
        j
    }

    pub fn with_opt_level(mut self, level: OptLevel) -> Jit {
        self.opt_level = level;
        self
    }

    /// Register a host function callable from IR via `Module::import_host`.
    ///
    /// Signatures are matched by machine class: `i64`, `f64`, `bool`, or pointer (lists,
    /// handles and tensors, whose element/handle types the module declares).
    ///
    /// # Safety
    /// `ptr` must be an `extern "C" fn(*mut RtCtx, <params>...) -> <ret>` where `i64` is `i64`,
    /// `f64` is `f64`, `bool` is `u8` (0 or 1) and lists/handles/tensors are pointers (borrowed
    /// arguments, owned result), and it must stay valid while compiled code that uses it can
    /// run. To fail, call `RtCtx::raise` and return any value. A returned `f64` must not be NaN.
    /// W-FFI imports named `ptl_rt::ffi.direct|...` instead use the ordinary SysV C ABI,
    /// without RtCtx; narrow integers occupy the low bits of the IR's i64 slots.
    pub unsafe fn register_host(&mut self, name: &str, params: &[Ty], ret: Option<Ty>, ptr: *const u8) {
        self.hosts.insert(name.to_string(), HostFn { params: params.to_vec(), ret, ptr: ptr as usize, uniform: false });
    }
    /// Register a signature-independent adapter: borrowed input slots, owned output slot.
    ///
    /// # Safety
    /// The adapter must decode the verified import `id` and honor its ownership/type ABI.
    pub unsafe fn register_uniform_host(&mut self, name: &str, params: &[Ty], ret: Option<Ty>,
        ptr: unsafe extern "C" fn(*mut RtCtx, u32, *const u64) -> u64) {
        self.hosts.insert(name.into(), HostFn { params: params.to_vec(), ret, ptr: ptr as usize, uniform: true });
    }
    /// Attach a guard to one native function entry, including direct native calls.
    ///
    /// # Safety
    /// The callback borrows flattened parameter slots and must not retain their address.
    /// It must decode that function's verified signature and raise through `ctx` on error.
    pub unsafe fn register_entry_guard(&mut self, id: FuncId,
        guard: unsafe extern "C" fn(*mut RtCtx, u32, *const u64)) {
        self.entry_guards.insert(id.0, guard);
    }

    /// Register the reference-counting functions of a handle type (`Module::handle_type`).
    ///
    /// # Safety
    /// `retain` and `release` must accept every handle of this type the compiled code can see
    /// and stay valid while such code can run.
    pub unsafe fn register_handle(&mut self, name: &str, retain: HandleFn, release: HandleFn) {
        self.handles.insert(name.to_string(), (retain, release));
    }

    /// Load a compatible artifact without starting code generation on a miss.
    pub fn load_cached(&self, m: &Module) -> Result<Option<CompiledModule>, JitError> {
        self.load_cached_with_key(m, None)
    }

    fn load_cached_with_key(&self, m: &Module, key: Option<&Option<Vec<u8>>>) -> Result<Option<CompiledModule>, JitError> {
        if self.cache_dir.is_none() && !self.memory_cache { return Ok(None); }
        let mut only = self.clone(); only.cache_only = true;
        match only.compile_impl(m, key) {
            Ok(code) => Ok(Some(code)),
            Err(JitError::Codegen(msg)) if msg == "code cache miss" => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Prefer an already cached speed tier; otherwise compile/load this tier.
    /// The immutable borrowed module's structural key is built only once, and
    /// compile_time includes that work and the unsuccessful preferred probe.
    pub fn compile_with_cached_speed(&self, m: &Module) -> Result<(CompiledModule, bool), JitError> {
        if (self.cache_dir.is_none() && !self.memory_cache) || self.dump {
            return self.compile(m).map(|code| (code,false));
        }
        let start = Instant::now();
        let key = (!self.dump && (self.cache_dir.is_some() || self.memory_cache))
            .then(|| crate::cache::ir_key(m, &self.static_keys));
        if std::env::var_os("PTL_JIT_CACHE_TRACE").is_some() {
            eprintln!("jit-cache structural key: {:?}", start.elapsed());
        }
        let mut preferred = self.clone().with_opt_level(OptLevel::Speed);
        preferred.tiered = false;
        // Entry-only code is never a target for a live cold-frame transfer.
        // On the first warm process, derive and persist it from the same IR;
        // keep the OSR-capable artifact for cold-to-speed replacements.
        // The measured win is in floating-list kernels with heavy OSR joins.
        // Small scalar loops retain their original allocation/layout: removing
        // their dispatch saved instructions but regressed some cycle samples.
        let entry_only = self.osr && m.funcs.iter().any(|f| has_loop(&f.body)
            && f.locals.iter().any(|l| l.ty == Ty::F64 || m.elem_of(l.ty) == Some(Ty::F64)));
        if entry_only { preferred.osr = false; }
        let mut warm = preferred.load_cached_with_key(m, key.as_ref())?;
        if warm.is_none() && entry_only {
            let mut replacement = preferred.clone(); replacement.osr = true;
            if let Some(osr_code) = replacement.load_cached_with_key(m, key.as_ref())? {
                warm = Some(preferred.compile_impl(m, key.as_ref()).unwrap_or(osr_code));
            }
        }
        let probe_time = start.elapsed();
        let already_speed = warm.is_some();
        let mut code = match warm {
            Some(code) => code,
            None => self.compile_impl(m, key.as_ref())?,
        };
        code.compile_time = start.elapsed();
        if !already_speed { code.cache_probe_time = probe_time; }
        Ok((code, already_speed))
    }

    /// Verify and compile a module to machine code.
    pub fn compile(&self, m: &Module) -> Result<CompiledModule, JitError> {
        self.compile_impl(m, None)
    }

    fn compile_impl(&self, m: &Module, ir_key: Option<&Option<Vec<u8>>>) -> Result<CompiledModule, JitError> {
        let t0 = Instant::now();
        let trace = std::env::var_os("PTL_JIT_CACHE_TRACE").is_some();
        let mut stage = t0;
        macro_rules! stage {
            ($name:expr) => { if trace { let now = Instant::now(); eprintln!("jit-cache {}: {:?}", $name, now.duration_since(stage)); stage = now; } };
        }
        crate::verify::check_types(m)?;
        stage!("type tables");
        let mut handle_fns = Vec::with_capacity(m.handles.len());
        for h in &m.handles {
            match self.handles.get(h) {
                Some(f) => handle_fns.push(*f),
                None => return Err(JitError::UnknownHandle(h.clone())),
            }
        }
        let mut host_ptrs = Vec::with_capacity(m.hosts.len());
        let mut uniform_hosts = Vec::with_capacity(m.hosts.len());
        for h in &m.hosts {
            let Some(reg) = self.hosts.get(&h.name) else {
                return Err(JitError::UnknownHost(h.name.clone()));
            };
            let cls = |ts: &[Ty]| ts.iter().map(|t| abi_class(*t)).collect::<Vec<_>>();
            if cls(&reg.params) != cls(&h.params) || reg.ret.map(abi_class) != h.ret.map(abi_class) {
                return Err(JitError::HostSignature {
                    name: h.name.clone(),
                    msg: format!("registered as {:?} -> {:?}, imported as {:?} -> {:?}", reg.params, reg.ret, h.params, h.ret),
                });
            }
            host_ptrs.push(reg.ptr);
            uniform_hosts.push(reg.uniform);
        }
        // Boundary conversion and runtime symbol binding need only type tables,
        // never function bodies. Keep the original IR borrowed by lowering.
        let tys = Types { m: Module {
            funcs: vec![], hosts: m.hosts.clone(), records: m.records.clone(),
            types: m.types.clone(), handles: m.handles.clone(),
        }, handles: handle_fns };
        stage!("runtime types");

        let cg = |e: &dyn std::fmt::Display| JitError::Codegen(e.to_string());
        let opt = match self.opt_level {
            OptLevel::None => "none",
            OptLevel::Speed => "speed",
            OptLevel::SpeedAndSize => "speed_and_size",
        };
        let verifier = if self.verify_clif { "true" } else { "false" };
        let mut flags = settings::builder();
        flags.set("opt_level", opt).map_err(|e| cg(&e))?;
        flags.set("enable_verifier", verifier).map_err(|e| cg(&e))?;
        flags.set("use_colocated_libcalls", "false").map_err(|e| cg(&e))?;
        flags.set("enable_multi_ret_implicit_sret", "true").map_err(|e| cg(&e))?;
        if !self.dump {
            flags.set("unwind_info", "false").map_err(|e| cg(&e))?;
        }
        // Keep Cranelift's native JIT ABI/code model. Symbol addresses still
        // have relocations, including absolute relocations rebound on loading.
        flags.set("is_pic", "false").map_err(|e| cg(&e))?;
        // The cold tier is compiled for latency and replaced once hot: use the fast allocator.
        if self.opt_level == OptLevel::None {
            flags.set("regalloc_algorithm", "single_pass").map_err(|e| cg(&e))?;
        }
        let shared_flags_key = flags.state_for("shared").to_vec();
        // Host ISA with its CPU features (SSE4.1/AVX/BMI... when present).
        let isa_builder = cranelift_native::builder().map_err(|e| JitError::Codegen(e.to_string()))?;
        let isa = isa_builder.finish(settings::Flags::new(flags)).map_err(|e| cg(&e))?;
        let mut symbols = Symbols::new(self, &tys);
        // Register opaque pointers without reading or retaining their values.
        let mut static_entries = self.static_keys.iter().collect::<Vec<_>>();
        static_entries.sort_by(|a,b| a.1.cmp(b.1));
        for (ptr,name) in static_entries { symbols.add(format!("static:{name}"), *ptr); }
        stage!("isa/symbols");
        let min_align = (isa.function_alignment().minimum as u64).max(isa.symbol_alignment());
        let cache_key = (!self.dump && (self.cache_dir.is_some() || self.memory_cache)).then(|| {
            let mut guards = self.entry_guards.keys().copied().collect::<Vec<_>>(); guards.sort();
            let mut key = format!("{}|{:?}|{opt}|{}|{}|{:?}|{:?}|{:?}|{:?}|fuel={}",
                env!("PTL_JIT_BUILD"), isa.triple(),
                self.tiered, self.osr, self.max_call_depth, guards, uniform_hosts, symbols.names,
                self.fuel_checks).into_bytes();
            // Raw settings retain every flag without formatting dozens of
            // separately allocated CPU-feature strings on each tier probe.
            use std::hash::Hash;
            struct FlagWriter<'a>(&'a mut Vec<u8>);
            impl std::hash::Hasher for FlagWriter<'_> {
                fn finish(&self) -> u64 { 0 } // serialization only
                fn write(&mut self, bytes: &[u8]) {
                    self.0.extend_from_slice(&(bytes.len() as u64).to_le_bytes());
                    self.0.extend_from_slice(bytes);
                }
            }
            key.extend_from_slice(&(shared_flags_key.len() as u64).to_le_bytes());
            key.extend_from_slice(&shared_flags_key);
            isa.isa_flags_hash_key().hash(&mut FlagWriter(&mut key));
            key.extend_from_slice(if self.profiling { b"profile=1" } else { b"profile=0" });
            match ir_key {
                Some(key_ir) => key.extend_from_slice(key_ir.as_ref()?),
                None => key.extend(crate::cache::ir_key(m, &self.static_keys)?),
            }
            Some(key)
        }).flatten();
        stage!("key");
        if self.memory_cache {
            if let Some(ref key) = cache_key {
                if let Some((shared, code_size)) = crate::cache::mem_load(
                    key, m.funcs.len(), &symbols.names, &symbols.addresses, min_align,
                ) {
                    stage!("memory cache hit");
                    let _ = stage;
                    let addrs = shared.addresses();
                    return Ok(CompiledModule {
                        module: None,
                        entries: addrs[m.funcs.len()..].to_vec(),
                        functions: addrs[..m.funcs.len()].to_vec(),
                        _cached_memory: Some(shared),
                        names: std::sync::OnceLock::new(),
                        sigs: Signatures::new(m),
                        borrowed_params: borrowed_params_of(m),
                        func_names: m.funcs.iter().map(|f| f.name.clone()).collect(),
                        compile_time: t0.elapsed(), cache_probe_time: Duration::ZERO,
                        cache_hit: true,
                        code_size,
                        stack_budget: self.stack_budget, tys, requires_tier: self.tiered,
                    });
                }
            }
        }
        let cache = self.cache_dir.as_ref().zip(cache_key.as_ref())
            .map(|(dir, key)| DiskCache::new(dir, key.clone()));
        // Standalone callers may use unkeyed statics; retain correctness with
        // ordinary in-process compilation while disabling their cache.
        if cache_key.is_none() {
            for f in &m.funcs { crate::cache::inspect_block(&f.body,&mut |e| {
                if let ExprKind::Static(_,p) = &e.kind { symbols.add(format!("unkeyed:{}",symbols.names.len()),*p as usize); }
            }); }
        }
        let mut cached = cache.as_ref().and_then(|c| c.load(m.funcs.len()))
            .filter(|a| a.data == symbols.names);
        let cache_hit = cached.is_some();
        // A published artifact records a successful verification of this exact
        // structural key by this compiler. Recheck mutable host bindings above,
        // but do not verify every statement again on a validated hit.
        if !cache_hit && self.cache_only { return Err(JitError::Codegen("code cache miss".into())); }
        if !cache_hit { verify(m)?; }
        stage!("lookup/verify");
        if let Some(artifact) = &mut cached {
            if let Some(memory) = artifact.link(&symbols.addresses, min_align) {
                stage!("direct link");
                let _ = stage;
                let shared = std::sync::Arc::new(SharedCode(memory));
                let addrs = shared.addresses();
                return Ok(CompiledModule {
                    module: None,
                    entries: addrs[m.funcs.len()..].to_vec(),
                    functions: addrs[..m.funcs.len()].to_vec(),
                    _cached_memory: Some(shared),
                    names: std::sync::OnceLock::new(),
                    sigs: Signatures::new(m),
                    borrowed_params: borrowed_params_of(m),
                    func_names: m.funcs.iter().map(|f| f.name.clone()).collect(),
                    compile_time: t0.elapsed(), cache_probe_time: Duration::ZERO,
                    cache_hit: true,
                    code_size: artifact.blobs[..m.funcs.len()].iter().map(|b| b.len()).sum(),
                    stack_budget: self.stack_budget, tys, requires_tier: self.tiered,
                });
            }
        }
        let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
        for (name, address) in symbols.names.iter().zip(&symbols.addresses) { builder.symbol(name, *address as *const u8); }
        let mut module = JITModule::new(builder);
        let ptr_ty = module.target_config().pointer_type();

        // Declare IR functions and their entry trampolines.
        let has_depth = self.max_call_depth.is_some();
        let all_accesses: Vec<Vec<(usize, usize)>> = m.funcs.iter().map(local_accesses).collect();
        let all_borrowed: Vec<HashSet<LocalId>> = m.funcs.iter().zip(&all_accesses)
            .map(|(f, acc)| compute_borrowed(m, f, acc))
            .collect();
        let borrowed_params = borrowed_params_of(m);
        let mut clif_ids = Vec::with_capacity(m.funcs.len());
        let mut sigs = Vec::with_capacity(m.funcs.len());
        for (i, f) in m.funcs.iter().enumerate() {
            let sig = internal_sig(&module, &tys, ptr_ty, has_loop(&f.body), has_depth, &f.param_types(), f.ret);
            let id = module.declare_function(&format!("f{i}"), Linkage::Local, &sig).map_err(|e| cg(&e))?;
            clif_ids.push(id);
            sigs.push(sig);
        }
        let mut entry_ids = Vec::with_capacity(m.funcs.len());
        let mut entry_sig = module.make_signature();
        for _ in 0..3 {
            entry_sig.params.push(AbiParam::new(ptr_ty));
        }
        for i in 0..m.funcs.len() {
            let id = module.declare_function(&format!("entry{i}"), Linkage::Local, &entry_sig).map_err(|e| cg(&e))?;
            entry_ids.push(id);
        }

        for name in &symbols.names {
            let id = module.declare_data(name, Linkage::Import, false, false).map_err(|e| cg(&e))?;
            assert_eq!(id.as_u32() as usize, symbols.declared);
            symbols.declared += 1;
        }
        stage!("declarations");
        let mut artifact = Artifact { data: symbols.names.clone(), blobs: vec![], memory: None };
        let cached_code_size = cached.as_ref().map(|a| a.blobs[..m.funcs.len()].iter().map(|b| b.len()).sum()).unwrap_or(0);
        if let Some(artifact) = cached {
            for blob in &artifact.blobs {
                module.define_function_bytes(cranelift_module::FuncId::from_u32(blob.id), blob.align, artifact.code(blob), &blob.relocs)
                    .map_err(|e| cg(&e))?;
            }
        }
        stage!("install");
        let mut ctx = module.make_context();
        let mut fctx = FunctionBuilderContext::new();
        let mut code_size = cached_code_size;
        let mut bodies = Vec::new();

        if !cache_hit {
        let entry_guard_ids: HashSet<u32> = self.entry_guards.keys().copied().collect();
        let lower_one = |i: usize, f: &Function, skip_sp_check: bool, module: &mut JITModule, ctx: &mut cranelift_codegen::Context, fctx: &mut FunctionBuilderContext| {
            ctx.func.signature = sigs[i].clone();
            ctx.func.name = UserFuncName::user(0, clif_ids[i].as_u32());
            // Cranelift's inliner clones Symbol global values without remapping
            // their UserExternalNameRef. Reserve the same data-name prefix in
            // every body, so a callee's runtime/static symbols retain their
            // meaning when its globals are copied into a caller.
            for id in 0..symbols.names.len() {
                ctx.func.declare_imported_user_function(ir::UserExternalName {
                    namespace: 1, index: id as u32,
                });
            }
            {
                let b = FunctionBuilder::new(&mut ctx.func, fctx);
                let borrowed_here = all_borrowed[i].clone();
                let owners = compute_owners(f, &borrowed_here);
                let l = Lower {
                    b,
                    module,
                    m,
                    tys: &tys,
                    f,
                    fidx: i as u32,
                    ptr_ty,
                    ctx: V::from_u32(0),
                    vars: Vec::new(),
                    clif_ids: &clif_ids,
                    func_refs: HashMap::new(),
                    symbols: &symbols,
                    host_ptrs: &host_ptrs,
                    uniform_hosts: &uniform_hosts,
                    opt_level: self.opt_level,
                    tiered: self.tiered,
                    osr: self.osr,
                    profiling: self.profiling,
                    fuel_checks: self.fuel_checks,
                    fuel: None,
                    strip_fuel: None,
                    sig_preserve_all: None,
                    resume: None,
                    resume_dispatch: None,
                    resume_sites: Vec::new(),
                    loop_state: Vec::new(),
                    active_state: Vec::new(),
                    aliases: HashMap::new(),
                    range_proofs: Vec::new(),
                    plus1_proofs: Vec::new(),
                    rev_proofs: Vec::new(),
                    integer_facts: Facts::analyze(m, f),
                    list_facts: HashMap::new(),
                    active_facts: Vec::new(),
                    assigned: (0..f.n_params as u32).map(|n| (LocalId(n), 0)).collect(),
                    depth: 0,
                    nonneg: Vec::new(),
                    inductions: Vec::new(),
                    local_accesses: all_accesses[i].clone(),
                    borrowed_funcs: &all_borrowed,
                    borrowed_here,
                    owners,
                    deferred_overflow: false,
                    pending_overflow: None,
                    entry_guard: self.entry_guards.get(&(i as u32)).copied(),
                    entry_guard_ids: &entry_guard_ids,
                    sig_refs: HashMap::new(),
                    err_block: None,
                    prop_block: None,
                    loops: Vec::new(),
                    max_depth: self.max_call_depth,
                    entry_depth: None,
                    call_depth: None,
                    skip_sp_check,
                    version_depth: 0,
                    const_locals: HashMap::new(),
                    promoted_lists: HashMap::new(),
                    loop_finite_sticky: None,
                };
                l.lower_function();
            }
            let out = ctx.func.clone();
            module.clear_context(ctx);
            out
        };
        for (i, f) in m.funcs.iter().enumerate() {
            bodies.push(lower_one(i, f, false, &mut module, &mut ctx, &mut fctx));
        }
        // Inlined callees run inside the caller's already-checked stack frame, so their
        // inlined bodies omit redundant `sp < stack_limit` checks while keeping exact
        // logical call-depth and fuel checks.
        let mut candidates = HashMap::new();
        let mut skip_inline: HashSet<usize> = HashSet::new();
        if !self.tiered && self.opt_level != OptLevel::None {
            for (i, body) in bodies.iter().enumerate() {
                let specialized_rec = crate::opt::match_array_tree_check(m, i as u32, &m.funcs[i]).is_some()
                    || crate::opt::match_pure_binary_rec(i as u32, &m.funcs[i]).is_some();
                if specialized_rec {
                    skip_inline.insert(i);
                    continue;
                }
                let size = body.layout.blocks().map(|b| body.layout.block_insts(b).count()).sum::<usize>();
                if !has_loop(&m.funcs[i].body) && size <= 160 {
                    let inline_body = lower_one(i, &m.funcs[i], true, &mut module, &mut ctx, &mut fctx);
                    candidates.insert(clif_ids[i].as_u32(), inline_body);
                }
            }
        }
        for (i, body) in bodies.into_iter().enumerate() {
            ctx.func = body;
            if !self.tiered && self.opt_level != OptLevel::None && !skip_inline.contains(&i) {
                // Up to three rounds for small recursive helpers,
                // each round bounded by its instruction budget.
                for _ in 0..3 {
                    ctx.inline(Inlining { bodies: &candidates, budget: 640 }).map_err(|e| cg(&e))?;
                }
            }
            if self.dump {
                eprintln!("=== {} (clif before opt)\n{}", m.funcs[i].name, ctx.func.display());
                ctx.set_disasm(true);
            }
            module.define_function(clif_ids[i], &mut ctx).map_err(|e| JitError::Codegen(format!("{e:?}")))?;
            if self.dump {
                if let Some(cc) = ctx.compiled_code() {
                    eprintln!("=== {} (machine code)\n{}", m.funcs[i].name, cc.vcode.as_deref().unwrap_or("?"));
                }
            }
            if cache_key.is_some() { artifact.blobs.push(Blob::from_context(clif_ids[i], &ctx)); }
            code_size += ctx.compiled_code().map(|c| c.code_info().total_size as usize).unwrap_or(0);
            module.clear_context(&mut ctx);
        }

        for (i, f) in m.funcs.iter().enumerate() {
            ctx.func.signature = entry_sig.clone();
            ctx.func.name = UserFuncName::user(1, entry_ids[i].as_u32());
            {
                let mut b = FunctionBuilder::new(&mut ctx.func, &mut fctx);
                let blk = b.create_block();
                b.append_block_params_for_function_params(blk);
                b.switch_to_block(blk);
                let rctx = b.block_params(blk)[0];
                let argp = b.block_params(blk)[1];
                let outp = b.block_params(blk)[2];
                let mut args = vec![rctx];
                if has_loop(&f.body) {
                    let zero = b.ins().iconst(ptr_ty, 0);
                    args.push(zero);
                }
                if has_depth {
                    let d = b.ins().load(types::I32, MemFlagsData::trusted(), rctx, OFF_DEPTH);
                    args.push(d);
                }
                let mut k = 0;
                for t in f.param_types() {
                    for s in layout::slots(m, t) {
                        args.push(b.ins().load(clif_slot(s, ptr_ty), MemFlagsData::trusted(), argp, (8 * k) as i32));
                        k += 1;
                    }
                }
                let fref = module.declare_func_in_func(clif_ids[i], b.func);
                let inst = b.ins().call(fref, &args);
                let res = b.inst_results(inst).to_vec();
                for (k, v) in res[..res.len() - 1].iter().enumerate() {
                    let v = if b.func.dfg.value_type(*v) == types::I8 { b.ins().uextend(types::I64, *v) } else { *v };
                    b.ins().store(MemFlagsData::trusted(), v, outp, (8 * k) as i32);
                }
                b.ins().return_(&[]);
                b.seal_all_blocks();
                b.finalize(module.target_config());
            }
            module.define_function(entry_ids[i], &mut ctx).map_err(|e| JitError::Codegen(format!("{e:?}")))?;
            if cache_key.is_some() { artifact.blobs.push(Blob::from_context(entry_ids[i], &ctx)); }
            module.clear_context(&mut ctx);
        }
        }

        module.finalize_definitions().map_err(|e| cg(&e))?;
        stage!("codegen/finalize");
        let _ = stage;
        let entries = entry_ids.iter().map(|id| module.get_finalized_function(*id) as usize).collect();
        let functions = clif_ids.iter().map(|id| module.get_finalized_function(*id) as usize).collect();
        // Atomic publication after the whole module is successfully finalized.
        artifact.blobs.sort_by_key(|b| b.id);
        if !cache_hit {
            if let Some(cache) = &cache { cache.save(&artifact); }
            if self.memory_cache {
                if let Some(key) = cache_key {
                    crate::cache::mem_save(key, artifact);
                }
            }
        }
        Ok(CompiledModule {
            module: Some(module),
            _cached_memory: None,
            entries,
            functions,
            names: std::sync::OnceLock::new(),
            sigs: Signatures::new(m),
            borrowed_params,
            func_names: m.funcs.iter().map(|f| f.name.clone()).collect(),
            compile_time: t0.elapsed(),
            cache_probe_time: Duration::ZERO,
            cache_hit,
            code_size,
            stack_budget: self.stack_budget,
            tys,
            requires_tier: self.tiered,
        })
    }
}

/// Type information needed at run time (value conversion at the call boundary).
struct Types {
    m: Module,
    handles: Vec<(HandleFn, HandleFn)>,
}

impl Types {
    fn slots(&self, t: Ty) -> Vec<Slot> {
        layout::slots(&self.m, t)
    }
    fn kind(&self, s: Slot) -> SlotKind {
        layout::slot_kinds(&[s], &|h| self.handle_kind(h))[0]
    }
    fn handle_kind(&self, h: HandleTy) -> SlotKind {
        let (retain, release) = self.handles[h.0 as usize];
        SlotKind::Handle { retain, release }
    }
    /// The interned element descriptor of `list[elem]`.
    fn info(&self, elem: Ty) -> &'static ElemInfo {
        let kinds = layout::slot_kinds(&self.slots(elem), &|h| self.handle_kind(h));
        abi::elem_info(&kinds)
    }
}

fn clif_slot(s: Slot, ptr_ty: ir::Type) -> ir::Type {
    match s {
        Slot::I64 => types::I64,
        Slot::F64 => types::F64,
        Slot::Bool | Slot::Tag => types::I8,
        Slot::List(_) | Slot::Handle(_) | Slot::Tensor => ptr_ty,
    }
}

/// Internal ABI: `(ctx, [resume if has_osr], [depth: i32], param slots...) -> (ret slots..., status: i8)`.
/// A non-zero status means an error is pending in `ctx` and the caller must unwind.
fn internal_sig(module: &JITModule, tys: &Types, ptr_ty: ir::Type, has_osr: bool, has_depth: bool, params: &[Ty], ret: Option<Ty>) -> Signature {
    let mut s = module.make_signature();
    s.params.push(AbiParam::new(ptr_ty));
    if has_osr {
        // Null on ordinary entry; otherwise an owned frame snapshot for OSR.
        s.params.push(AbiParam::new(ptr_ty));
    }
    if has_depth {
        s.params.push(AbiParam::new(types::I32));
    }
    for p in params {
        for sl in tys.slots(*p) {
            s.params.push(AbiParam::new(clif_slot(sl, ptr_ty)));
        }
    }
    if let Some(r) = ret {
        for sl in tys.slots(r) {
            s.returns.push(AbiParam::new(clif_slot(sl, ptr_ty)));
        }
    }
    s.returns.push(AbiParam::new(types::I8));
    s
}

/// An f64-valued arithmetic expression (handled by `Lower::fexpr`).
fn is_fop(m: &Module, f: &Function, e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Binary(op, a, _) => {
            matches!(
                op,
                BinOp::Add
                    | BinOp::Sub
                    | BinOp::Mul
                    | BinOp::Div
                    | BinOp::FloorDiv
                    | BinOp::Mod
                    | BinOp::Pow
                    | BinOp::Min
                    | BinOp::Max
                    | BinOp::Atan2
                    | BinOp::Hypot
            ) && type_of(m, f, a) == Some(Ty::F64)
        }
        ExprKind::Unary(op, a) => match op {
            UnOp::IntToFloat => true,
            UnOp::Not | UnOp::FloatToInt | UnOp::Round | UnOp::BitNot => false,
            _ => type_of(m, f, a) == Some(Ty::F64),
        },
        _ => false,
    }
}

/// Evaluating `e` can neither fail nor have effects.
fn cannot_fail(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::I64(_) | ExprKind::F64(_) | ExprKind::Bool(_) | ExprKind::Local(_) => true,
        ExprKind::Unary(UnOp::IntToFloat | UnOp::Not, a) => cannot_fail(a),
        _ => false,
    }
}

/// Evaluating `e` can at most fail with `FloatRange` on `line` (no other fault or side effect),
/// so a sibling float check on the same `line` may be coalesced into their parent op.
fn same_line_float_only(m: &Module, f: &Function, e: &Expr, line: Line) -> bool {
    if cannot_fail(e) {
        return true;
    }
    if e.line != line {
        return false;
    }
    match &e.kind {
        ExprKind::Unary(UnOp::Neg | UnOp::Abs | UnOp::Floor | UnOp::Ceil | UnOp::Sqrt, a) => {
            same_line_float_only(m, f, a, line)
        }
        ExprKind::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Min | BinOp::Max, a, b)
            if type_of(m, f, a) == Some(Ty::F64) && type_of(m, f, b) == Some(Ty::F64) =>
        {
            same_line_float_only(m, f, a, line) && same_line_float_only(m, f, b, line)
        }
        _ => false,
    }
}

/// True if `body` (and optional `cond`) is a pure scalar/promoted-list numeric loop suitable
/// for branchless sticky finite-check hoisting (no calls, no non-local exits, no heap list
/// float reads that might carry pre-existing `Inf` without entry verification).
fn is_pure_scalar_float_loop(
    m: &Module,
    f: &Function,
    cond: Option<&Expr>,
    body: &[Stmt],
    promoted: &HashMap<LocalId, (Ty, Vec<Variable>)>,
) -> bool {
    let mut has_float_op = false;
    let mut bad_expr = |e: &Expr| -> bool {
        if is_fop(m, f, e) {
            has_float_op = true;
        }
        match &e.kind {
            ExprKind::Call(..) | ExprKind::CallHost(..) | ExprKind::TensorGet(..) => true,
            ExprKind::Index(obj, _) if type_of(m, f, e) == Some(Ty::F64) => {
                !matches!(obj.kind, ExprKind::Local(l) if promoted.contains_key(&l))
            }
            ExprKind::Field(..) if type_of(m, f, e) == Some(Ty::F64) => true,
            _ => false,
        }
    };
    if let Some(c) = cond {
        if any_expr(c, &mut bad_expr) {
            return false;
        }
    }
    fn walk_stmts(ss: &[Stmt], bad_expr: &mut impl FnMut(&Expr) -> bool) -> bool {
        for s in ss {
            match &s.kind {
                StmtKind::Break | StmtKind::Continue | StmtKind::Return(_) | StmtKind::Push(..) | StmtKind::Pop(..) => {
                    return true;
                }
                StmtKind::Set(_, e) | StmtKind::Expr(e) => {
                    if any_expr(e, bad_expr) { return true; }
                }
                StmtKind::Assign(p, e) => {
                    if any_expr(e, bad_expr) { return true; }
                    for el in &p.path {
                        if let PlaceElem::Index(i) = el {
                            if any_expr(i, bad_expr) { return true; }
                        }
                    }
                }
                StmtKind::If(c, y, n) => {
                    if any_expr(c, bad_expr) || walk_stmts(y, bad_expr) || walk_stmts(n, bad_expr) {
                        return true;
                    }
                }
                StmtKind::While(c, b) => {
                    if any_expr(c, bad_expr) || walk_stmts(b, bad_expr) {
                        return true;
                    }
                }
                StmtKind::ForRange { start, end, step, body: b, .. } => {
                    if any_expr(start, bad_expr)
                        || any_expr(end, bad_expr)
                        || step.as_ref().is_some_and(|st| any_expr(st, bad_expr))
                        || walk_stmts(b, bad_expr)
                    {
                        return true;
                    }
                }
            }
        }
        false
    }
    !walk_stmts(body, &mut bad_expr) && has_float_op
}
fn checked_tree(e: &Expr, line: Line) -> bool {
    if e.line != line { return false; }
    match &e.kind {
        ExprKind::I64(_) | ExprKind::Local(_) => true,
        ExprKind::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul, a, b) => checked_tree(a, line) && checked_tree(b, line),
        ExprKind::Unary(UnOp::Neg, a) => checked_tree(a, line),
        _ => false,
    }
}

/// Host ABI parameter: `bool` is zero-extended, because Rust/C callees assume the caller
/// extended sub-32-bit integer arguments (reading garbage high bits otherwise breaks `bool`).
fn host_param(t: Ty, ptr_ty: ir::Type) -> AbiParam {
    match t {
        Ty::Bool => AbiParam::new(types::I8).uext(),
        Ty::I64 => AbiParam::new(types::I64),
        Ty::F64 => AbiParam::new(types::F64),
        _ => AbiParam::new(ptr_ty),
    }
}

/// A list local that is only indexed (never reassigned, appended to or copied) in a loop:
/// its length is invariant and, when written, it is made unique once before the loop.
#[derive(Clone, Copy)]
struct ListFact {
    len: Variable,
    unique: bool,
}

/// A remainder of a counted loop's variable kept up to date across iterations
/// (induction-variable strength reduction): `r == (var * k) % c` for `for var in range(n)`
/// (start 0, step 1, `var` never written in the body), with `0 <= k` and `1 <= c <= 2^31`.
#[derive(Clone, Copy)]
struct Induction {
    var: LocalId,
    counter: Variable,
    k: i64,
    c: i64,
    r: Variable,
}

/// Largest modulus an [`Induction`] takes: its recomputation on a resumed continuation
/// multiplies two remainders, which must stay below 2^63.
const INDUCTION_MAX_C: i64 = 1 << 31;

/// `(k, c)` when `e` is `var % c` or `(var * k) % c` (either operand order of the product)
/// with literal `k >= 0` and `1 <= c <= INDUCTION_MAX_C`. A power-of-two `c` with `k == 1`
/// is left alone (a single `and` beats a loop-carried remainder).
fn induction_mod(e: &Expr, var: LocalId) -> Option<(i64, i64)> {
    let ExprKind::Binary(BinOp::Mod, a, b) = &e.kind else { return None };
    let ExprKind::I64(c) = b.kind else { return None };
    if !(1..=INDUCTION_MAX_C).contains(&c) {
        return None;
    }
    let k = match &a.kind {
        ExprKind::Local(l) if *l == var => 1,
        ExprKind::Binary(BinOp::Mul, x, y) => match (&x.kind, &y.kind) {
            (ExprKind::Local(l), ExprKind::I64(k)) | (ExprKind::I64(k), ExprKind::Local(l)) if *l == var && *k >= 0 => *k,
            _ => return None,
        },
        _ => return None,
    };
    if k == 1 && c & (c - 1) == 0 {
        return None;
    }
    Some((k, c))
}

#[derive(Default, Clone, Copy)]
struct ListUse {
    bad: bool,
    writes: bool,
    uses: bool,
}

fn scan_list_expr(e: &Expr, u: &mut HashMap<LocalId, ListUse>) {
    use ExprKind::*;
    match &e.kind {
        Index(a, b) => {
            match &a.kind {
                Local(l) => u.entry(*l).or_default().uses = true,
                _ => scan_list_expr(a, u),
            }
            scan_list_expr(b, u);
        }
        Len(a) => match &a.kind {
            Local(l) => u.entry(*l).or_default().uses = true,
            _ => scan_list_expr(a, u),
        },
        Local(l) => u.entry(*l).or_default().bad = true,
        Unary(_, e) | Some(_, e) | IsNone(e) | Unwrap(e) | Field(e, _) => scan_list_expr(e, u),
        Binary(_, a, b) | ListRepeat(_, a, b) | TensorDim(a, b) => { scan_list_expr(a, u); scan_list_expr(b, u); }
        Cond(c, a, b) => { scan_list_expr(c, u); scan_list_expr(a, u); scan_list_expr(b, u); }
        Call(_, args) | CallHost(_, args) | Record(_, args) | List(_, args) => for e in args { scan_list_expr(e, u); },
        TensorGet(e, args) => { scan_list_expr(e, u); for e in args { scan_list_expr(e, u); } }
        I64(_) | F64(_) | Bool(_) | NoneOf(_) | Static(..) => {}
    }
}

fn scan_list_stmt(s: &Stmt, u: &mut HashMap<LocalId, ListUse>) {
    fn path(p: &Place, u: &mut HashMap<LocalId, ListUse>) {
        for e in &p.path { if let PlaceElem::Index(e) = e { scan_list_expr(e, u); } }
    }
    use StmtKind::*;
    match &s.kind {
        Set(l, e) => { scan_list_expr(e, u); u.entry(*l).or_default().bad = true; }
        Assign(p, e) => {
            scan_list_expr(e, u);
            path(p, u);
            let e = u.entry(p.local).or_default();
            if matches!(p.path.as_slice(), [PlaceElem::Index(_)]) { e.uses = true; e.writes = true; } else { e.bad = true; }
        }
        Push(p, e) => { scan_list_expr(e, u); path(p, u); u.entry(p.local).or_default().bad = true; }
        Pop(p, dest) => {
            path(p, u);
            u.entry(p.local).or_default().bad = true;
            if let Some(d) = dest { u.entry(*d).or_default().bad = true; }
        }
        Expr(e) | Return(Some(e)) => scan_list_expr(e, u),
        If(c, a, b) => { scan_list_expr(c, u); for s in a.iter().chain(b) { scan_list_stmt(s, u); } }
        While(c, body) => { scan_list_expr(c, u); for s in body { scan_list_stmt(s, u); } }
        ForRange { var, start, end, step, body } => {
            u.entry(*var).or_default().bad = true;
            scan_list_expr(start, u);
            scan_list_expr(end, u);
            if let Some(e) = step { scan_list_expr(e, u); }
            for s in body { scan_list_stmt(s, u); }
        }
        Break | Continue | Return(None) => {}
    }
}

/// A float result whose finite-rule check is still pending, with its operands.
struct FCheck {
    res: V,
    ops: Vec<V>,
}

/// Where an assignment target lives while a place is resolved.
#[derive(Clone)]
enum Cur {
    /// Slots `start..` of a local's variables.
    Vars { local: usize, start: usize },
    /// Slots `start..` of an element at `base` whose slot offsets are `offs`.
    Mem { base: V, offs: std::rc::Rc<Vec<usize>>, start: usize },
}

macro_rules! fnptr {
    ($f:expr) => {
        $f as *const () as usize
    };
}

struct Lower<'a, 'b> {
    b: FunctionBuilder<'b>,
    module: &'a mut JITModule,
    m: &'a Module,
    tys: &'a Types,
    f: &'a Function,
    fidx: u32,
    ptr_ty: ir::Type,
    ctx: V,
    /// One variable per slot of each local.
    vars: Vec<Vec<Variable>>,
    clif_ids: &'a [cranelift_module::FuncId],
    func_refs: HashMap<u32, ir::FuncRef>,
    symbols: &'a Symbols,
    host_ptrs: &'a [usize],
    uniform_hosts: &'a [bool],
    opt_level: OptLevel,
    tiered: bool,
    osr: bool,
    profiling: bool,
    fuel_checks: bool,
    /// With `fuel_checks`: the function's fuel counter, kept in a register. `ctx.fuel` is
    /// exact only at sync points: it is stored before every call and return (and reloaded
    /// after every call), so callees, refills and the embedder see the precise count.
    fuel: Option<Variable>,
    /// Active strip-mined loop fuel state: `(f0_var, c0_var, counter_var)`.
    /// Inside the inner chunk, exact fuel is `f0 - (counter - c0)`.
    strip_fuel: Option<(Variable, Variable, Variable)>,
    sig_preserve_all: Option<ir::SigRef>,
    resume: Option<V>,
    resume_dispatch: Option<ir::Block>,
    resume_sites: Vec<(ir::Block, Vec<usize>)>,
    loop_state: Vec<Variable>,
    active_state: Vec<usize>,
    aliases: HashMap<LocalId, Expr>,
    range_proofs: Vec<(LocalId, LocalId)>,
    /// Hoisted `(list, var)` pairs where `0 <= var < var + 1 < len(list)` is guarded.
    plus1_proofs: Vec<(LocalId, LocalId)>,
    /// Hoisted `(list, k, var)` triples where `0 <= var <= k < len(list)` is guarded.
    rev_proofs: Vec<(LocalId, LocalId, LocalId)>,
    integer_facts: Facts,
    /// Loop-invariant facts about list locals in the loops being lowered.
    list_facts: HashMap<LocalId, ListFact>,
    /// Hoisted lists, innermost last (their lengths travel in the OSR snapshot).
    active_facts: Vec<LocalId>,
    /// Locals definitely assigned here, with the block depth of the assignment.
    assigned: Vec<(LocalId, u32)>,
    depth: u32,
    /// Integer locals known to be non-negative (counted-loop variables).
    nonneg: Vec<LocalId>,
    /// Loop-carried remainders of the counted loops being lowered, innermost last.
    inductions: Vec<Induction>,
    local_accesses: Vec<(usize, usize)>,
    borrowed_funcs: &'a [HashSet<LocalId>],
    borrowed_here: HashSet<LocalId>,
    owners: HashSet<LocalId>,
    deferred_overflow: bool,
    pending_overflow: Option<(V, Line)>,
    entry_guard: Option<unsafe extern "C" fn(*mut RtCtx, u32, *const u64)>,
    entry_guard_ids: &'a HashSet<u32>,
    sig_refs: HashMap<(Vec<ir::Type>, Vec<ir::Type>, bool), ir::SigRef>,
    err_block: Option<ir::Block>,
    prop_block: Option<ir::Block>,
    /// (continue target, break target)
    loops: Vec<(ir::Block, ir::Block)>,
    max_depth: Option<u32>,
    /// The depth value passed in a register on entry (forwarded to OSR continuations).
    entry_depth: Option<V>,
    /// `entry_depth + 1` passed in a register to IR callees.
    call_depth: Option<V>,
    /// True when lowering an inlining candidate whose caller already checked `sp < stack_limit`.
    skip_sp_check: bool,
    /// Current loop-versioning nesting depth (capped to avoid exponential code growth).
    version_depth: u8,
    /// Compile-time constant loop indices while unrolling tiny constant-trip `for_range` loops.
    const_locals: HashMap<LocalId, i64>,
    /// Fixed-length non-escaping scalar lists promoted directly to Cranelift SSA variables.
    promoted_lists: HashMap<LocalId, (Ty, Vec<Variable>)>,
    /// Inside a pure scalar/promoted-list float loop whose inputs were guarded finite on entry,
    /// finite-rule checks fold branchlessly into this sticky `f64` accumulator (`0.0` or `NaN`),
    /// checked once on loop exit.
    loop_finite_sticky: Option<Variable>,
}

impl<'a, 'b> Lower<'a, 'b> {
    fn lower_function(mut self) {
        let entry = self.b.create_block();
        self.b.append_block_params_for_function_params(entry);
        self.b.switch_to_block(entry);
        let params = self.b.block_params(entry).to_vec();
        self.ctx = params[0];
        let mut k = 1;
        if has_loop(&self.f.body) {
            self.resume = Some(params[k]);
            k += 1;
        }
        if self.max_depth.is_some() {
            let d = params[k];
            self.entry_depth = Some(d);
            self.call_depth = Some(self.b.ins().iadd_imm_u(d, 1));
            k += 1;
        }
        if self.fuel_checks {
            let fuel = self.b.declare_var(types::I64);
            let n = self.b.ins().load(types::I64, MemFlagsData::trusted(), self.ctx, runtime::OFF_FUEL);
            self.b.def_var(fuel, n);
            self.fuel = Some(fuel);
        }
        for (i, loc) in self.f.locals.iter().enumerate() {
            let mut vs = Vec::new();
            for s in self.slots(loc.ty) {
                let v = self.b.declare_var(clif_slot(s, self.ptr_ty));
                let init = if i < self.f.n_params {
                    k += 1;
                    params[k - 1]
                } else {
                    self.zero_slot(s)
                };
                self.b.def_var(v, init);
                vs.push(v);
            }
            self.vars.push(vs);
        }
        // Promote non-escaping fixed-size scalar lists (1..=8 elements) to Cranelift SSA
        // variables. When OSR is active in Tier-1, emit a promoted non-OSR fast path on
        // normal entry (`resume == 0`) and a cold OSR-only copy for `resume != 0` so both
        // warm calls and OSR transfers stay 1-to-1 with Tier-0 snapshots.
        let mut promo: Vec<(LocalId, usize)> = if !self.tiered && self.opt_level != OptLevel::None {
            let mut p: Vec<(LocalId, usize)> = crate::opt::promotable_lists(self.m, self.f).into_iter().collect();
            p.sort_by_key(|(l, _)| l.0);
            p
        } else {
            Vec::new()
        };
        let split_osr_promo = !self.tiered
            && self.osr
            && self.opt_level != OptLevel::None
            && !promo.is_empty()
            && has_loop(&self.f.body);
        if !self.osr && !promo.is_empty() {
            for (l, n) in promo.drain(..) {
                let elem = self.m.elem_of(self.f.local_ty(l)).expect("verified");
                let slot = self.slots(elem)[0];
                let ty = clif_slot(slot, self.ptr_ty);
                let mut elem_vars = Vec::with_capacity(n);
                for _ in 0..n {
                    let v = self.b.declare_var(ty);
                    let z = self.zero_slot(slot);
                    self.b.def_var(v, z);
                    elem_vars.push(v);
                }
                self.promoted_lists.insert(l, (elem, elem_vars));
            }
        }
        // Leaf functions only test the call depth (a caller already tested its own stack).
        let leaf = self.max_depth.is_some() && is_leaf(self.f);
        if self.osr && has_loop(&self.f.body) {
            let normal = self.b.create_block();
            let dispatch = self.b.create_block();
            let resuming = self.b.ins().icmp_imm_u(IntCC::NotEqual, params[1], 0);
            self.b.ins().brif(resuming, dispatch, &[], normal, &[]);
            self.resume_dispatch = Some(dispatch);
            self.b.switch_to_block(normal);
        }
        // Stack guard: sp < ctx.stack_limit -> StackOverflow (omitted in inlined callee copies).
        if !leaf && !self.skip_sp_check {
            let sp = self.b.ins().get_stack_pointer(self.ptr_ty);
            let limit = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), self.ctx, OFF_STACK_LIMIT);
            let below = self.b.ins().icmp(IntCC::UnsignedLessThan, sp, limit);
            self.fail_if(below, ErrorKind::StackOverflow, self.f.line);
        }
        if let Some(max) = self.max_depth {
            let d = self.entry_depth.unwrap();
            let full = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, d, max as i64);
            self.fail_if(full, ErrorKind::StackOverflow, self.f.line);
        }

        let body = &self.f.body;
        if let Some(guard) = self.entry_guard {
            let count: usize = self.f.param_types().iter().map(|t| self.slots(*t).len()).sum();
            let ss = self.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, (count.max(1) * 8) as u32, 3));
            let addr = self.b.ins().stack_addr(self.ptr_ty, ss, 0);
            let mut k = 0;
            for n in 0..self.f.n_params {
                for v in self.use_local(LocalId(n as u32)) {
                    let v = match self.b.func.dfg.value_type(v) {
                        types::I8 => self.b.ins().uextend(types::I64, v),
                        types::F64 => self.b.ins().bitcast(types::I64, MemFlagsData::new(), v),
                        _ => v,
                    };
                    self.b.ins().store(MemFlagsData::trusted(), v, addr, (k * 8) as i32);
                    k += 1;
                }
            }
            let id = self.b.ins().iconst(types::I32, self.fidx as i64);
            self.call_rt(fnptr!(guard), &[self.ptr_ty, types::I32, self.ptr_ty], &[], &[self.ctx, id, addr]);
            self.check_flag(self.f.line);
        }
        self.tier_tick(false);
        self.fuel_tick(self.f.line);
        // Specialized fast paths for self-recursive array-tree traversals (P1-5) and
        // pure binary-recursive additive functions (P1-6), keeping exact depth, overflow,
        // bounds, and sandbox fuel semantics.
        if split_osr_promo {
            for (l, n) in promo {
                let elem = self.m.elem_of(self.f.local_ty(l)).expect("verified");
                let slot = self.slots(elem)[0];
                let ty = clif_slot(slot, self.ptr_ty);
                let mut elem_vars = Vec::with_capacity(n);
                for _ in 0..n {
                    let v = self.b.declare_var(ty);
                    let z = self.zero_slot(slot);
                    self.b.def_var(v, z);
                    elem_vars.push(v);
                }
                self.promoted_lists.insert(l, (elem, elem_vars));
            }
            self.osr = false;
            self.block(body);
            self.release_locals();
            self.emit_return(None);

            // Cold OSR-only copy: matches Tier-0's loop_state and resume_sites 1-to-1.
            let osr_cold = self.b.create_block();
            self.b.set_cold_block(osr_cold);
            self.b.switch_to_block(osr_cold);
            self.osr = true;
            self.promoted_lists.clear();
            self.loop_state.clear();
            self.active_state.clear();
            self.aliases.clear();
            self.range_proofs.clear();
            self.plus1_proofs.clear();
            self.rev_proofs.clear();
            self.list_facts.clear();
            self.active_facts.clear();
            self.nonneg.clear();
            self.const_locals.clear();
            self.assigned = (0..self.f.n_params as u32).map(|n| (LocalId(n), 0)).collect();
            self.depth = 0;
            self.block(body);
            self.release_locals();
            self.emit_return(None);
        } else if !self.tiered && self.opt_level != OptLevel::None && !self.skip_sp_check && self.entry_guard.is_none() {
            if let Some(atc) = crate::opt::match_array_tree_check(self.m, self.fidx, self.f) {
                self.emit_array_tree_check(&atc);
            } else if let Some(pbr) = crate::opt::match_pure_binary_rec(self.fidx, self.f) {
                self.emit_pure_binary_rec(&pbr);
            } else {
                self.block(body);
                self.release_locals();
                self.emit_return(None);
            }
        } else {
            self.block(body);
            // Falling off the end (only reachable for unit functions; otherwise dead code).
            self.release_locals();
            self.emit_return(None);
        }

        // Each target starts at a latch: neither the prefix nor the completed
        // iteration is re-executed. Snapshot slots transfer ownership without RC.
        if let Some(dispatch) = self.resume_dispatch {
            self.b.switch_to_block(dispatch);
            let addr = self.resume.unwrap();
            let site = self.b.ins().load(types::I64, MemFlagsData::trusted(), addr, 0);
            let mut offset = 8;
            for (local, decl) in self.vars.clone().into_iter().zip(&self.f.locals) {
                for (var, slot) in local.into_iter().zip(self.slots(decl.ty)) {
                    let ty = clif_slot(slot, self.ptr_ty);
                    let value = self.b.ins().load(ty, MemFlagsData::trusted(), addr, offset);
                    self.b.def_var(var, value);
                    offset += 8;
                }
            }
            for (id, (target, active)) in self.resume_sites.clone().into_iter().enumerate() {
                let restore = self.b.create_block();
                let next = self.b.create_block();
                let matches = self.b.ins().icmp_imm_u(IntCC::Equal, site, id as i64);
                self.b.ins().brif(matches, restore, &[], next, &[]);
                self.b.switch_to_block(restore);
                for index in active {
                    let value = self.b.ins().load(types::I64, MemFlagsData::trusted(), addr, offset + index as i32 * 8);
                    self.b.def_var(self.loop_state[index], value);
                }
                self.b.ins().jump(target, &[]);
                self.b.switch_to_block(next);
            }
            // Only private generated code can supply a continuation pointer.
            self.return_status(1);
        }

        if let Some(eb) = self.err_block {
            self.b.switch_to_block(eb);
            let ps = self.b.block_params(eb).to_vec();
            let fi = self.b.ins().iconst(types::I32, self.fidx as i64);
            let args = [self.ctx, ps[0], ps[1], fi];
            self.call_rt(fnptr!(runtime::rt_error), &[self.ptr_ty, types::I32, types::I32, types::I32], &[], &args);
            self.return_status(1);
        }
        if let Some(pb) = self.prop_block {
            self.b.switch_to_block(pb);
            self.return_status(1);
        }
        self.b.seal_all_blocks();
        let tc = self.module.target_config();
        self.b.finalize(tc);
    }

    /// Helper: emit a direct self-call to `self.fidx` (which has no loops / no `osr_ptr`)
    /// returning a single `i64` result and propagating any error status.
    fn call_self_i64(&mut self, depth_val: Option<V>, user_args: &[V]) -> V {
        let fref = match self.func_refs.get(&self.fidx) {
            Some(&r) => r,
            None => {
                let r = self.module.declare_func_in_func(self.clif_ids[self.fidx as usize], self.b.func);
                self.func_refs.insert(self.fidx, r);
                r
            }
        };
        let mut vals = Vec::with_capacity(2 + user_args.len());
        vals.push(self.ctx);
        if let Some(d) = depth_val {
            vals.push(d);
        }
        vals.extend_from_slice(user_args);
        self.fuel_out();
        let inst = self.b.ins().call(fref, &vals);
        let res = self.b.inst_results(inst).to_vec();
        self.fuel_in();
        let val = res[0];
        let status = res[1];
        let pb = self.prop_block();
        let cont = self.b.create_block();
        self.b.ins().brif(status, pb, &[], cont, &[]);
        self.b.switch_to_block(cont);
        val
    }

    /// P1-5: Specialized fast path for array-indexed binary-tree checks (`binary-trees::check`).
    fn emit_array_tree_check(&mut self, atc: &crate::opt::ArrayTreeCheck) {
        let tree_v = self.use_local(LocalId(atc.list_param as u32))[0];
        let idx_v = self.use_local(LocalId(atc.idx_param as u32))[0];
        let neg_blk = self.b.create_block();
        let fast_blk = self.b.create_block();
        self.b.set_cold_block(neg_blk);
        let is_neg = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, idx_v, 0);
        self.b.ins().brif(is_neg, neg_blk, &[], fast_blk, &[]);

        // Cold negative-index fallback: exact original semantics.
        self.b.switch_to_block(neg_blk);
        self.block(&self.f.body);
        self.release_locals();
        self.emit_return(None);

        // Fast non-negative path (`idx_v >= 0`).
        self.b.switch_to_block(fast_blk);
        let len_v = self.b.ins().load(types::I64, MemFlagsData::trusted(), tree_v, LIST_LEN);
        let oob_entry = self.b.ins().icmp(IntCC::SignedGreaterThanOrEqual, idx_v, len_v);
        let ret_zero = self.b.create_block();
        let loop_enter = self.b.create_block();
        self.b.ins().brif(oob_entry, ret_zero, &[], loop_enter, &[]);

        self.b.switch_to_block(ret_zero);
        let z0 = self.b.ins().iconst(types::I64, 0);
        self.release_locals();
        self.emit_return(Some(vec![z0]));

        self.b.switch_to_block(loop_enter);
        // Ultra-fast iterative explicit-stack DFS + height-1 fast path (zero recursive calls,
        // exact `(tree[i] + check(left)) + check(right)` overflow order) when unmetered,
        // `off1 <= off2`, `len <= 2^36`, and `entry_depth + 40 < max_depth`.
        let rec_fallback = self.b.create_block();
        if !self.fuel_checks && atc.off1 <= atc.off2 {
            let iter_enter = self.b.create_block();
            let mut can_iter = self.b.ins().icmp_imm_s(IntCC::SignedLessThanOrEqual, len_v, 1i64 << 36);
            if let (Some(max), Some(ed)) = (self.max_depth, self.entry_depth) {
                let d_limit = max.saturating_sub(40) as i64;
                let d_ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, ed, d_limit);
                can_iter = self.b.ins().band(can_iter, d_ok);
            }
            self.b.set_cold_block(rec_fallback);
            self.b.ins().brif(can_iter, iter_enter, &[], rec_fallback, &[]);

            self.b.switch_to_block(iter_enter);
            let st_right = self.b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                64 * 8,
                3,
            ));
            let st_val = self.b.create_sized_stack_slot(StackSlotData::new(
                StackSlotKind::ExplicitSlot,
                64 * 8,
                3,
            ));
            let right_base = self.b.ins().stack_addr(self.ptr_ty, st_right, 0);
            let val_base = self.b.ins().stack_addr(self.ptr_ty, st_val, 0);
            let data_base = self.b.ins().iadd_imm_s(tree_v, LIST_DATA as i64);

            let cur_i = self.b.declare_var(types::I64);
            let sp_var = self.b.declare_var(types::I64);
            let sub_var = self.b.declare_var(types::I64);
            let zero = self.b.ins().iconst(types::I64, 0);
            self.b.def_var(cur_i, idx_v);
            self.b.def_var(sp_var, zero);
            self.b.def_var(sub_var, zero);

            let descend = self.b.create_block();
            let not_leaf = self.b.create_block();
            let h1_blk = self.b.create_block();
            let h1_has_r = self.b.create_block();
            let push_blk = self.b.create_block();
            let ascend = self.b.create_block();
            let asc_ret = self.b.create_block();
            let asc_pop = self.b.create_block();
            let asc_phase0 = self.b.create_block();
            let asc_go_right = self.b.create_block();

            self.b.ins().jump(descend, &[]);

            self.b.switch_to_block(descend);
            let iv = self.b.use_var(cur_i);
            let off_b = self.b.ins().ishl_imm_u(iv, 3);
            let nptr = self.b.ins().iadd(data_base, off_b);
            let nval = self.b.ins().load(types::I64, MemFlagsData::trusted(), nptr, 0);
            let scaled = if atc.scale == 2 {
                self.b.ins().iadd(iv, iv)
            } else {
                self.b.ins().imul_imm_s(iv, atc.scale)
            };
            let left_i = self.b.ins().iadd_imm_s(scaled, atc.off1);
            let left_in = self.b.ins().icmp(IntCC::SignedLessThan, left_i, len_v);
            self.b.def_var(sub_var, nval);
            self.b.ins().brif(left_in, not_leaf, &[], ascend, &[]);

            self.b.switch_to_block(not_leaf);
            let l_scaled = if atc.scale == 2 {
                self.b.ins().iadd(left_i, left_i)
            } else {
                self.b.ins().imul_imm_s(left_i, atc.scale)
            };
            let ll_i = self.b.ins().iadd_imm_s(l_scaled, atc.off1);
            let ll_in = self.b.ins().icmp(IntCC::SignedLessThan, ll_i, len_v);
            self.b.ins().brif(ll_in, push_blk, &[], h1_blk, &[]);

            // Height-1 fast path: left_i is a leaf, and right_i (if < len) is also a leaf (off1 <= off2).
            self.b.switch_to_block(h1_blk);
            let loff = self.b.ins().ishl_imm_u(left_i, 3);
            let lptr = self.b.ins().iadd(data_base, loff);
            let lval = self.b.ins().load(types::I64, MemFlagsData::trusted(), lptr, 0);
            let (t1, of1) = self.b.ins().sadd_overflow(nval, lval);
            self.fail_if(of1, ErrorKind::IntOverflow, atc.line);
            self.b.def_var(sub_var, t1);
            let right_i_h1 = self.b.ins().iadd_imm_s(scaled, atc.off2);
            let right_in_h1 = self.b.ins().icmp(IntCC::SignedLessThan, right_i_h1, len_v);
            self.b.ins().brif(right_in_h1, h1_has_r, &[], ascend, &[]);

            self.b.switch_to_block(h1_has_r);
            let roff = self.b.ins().ishl_imm_u(right_i_h1, 3);
            let rptr = self.b.ins().iadd(data_base, roff);
            let rval = self.b.ins().load(types::I64, MemFlagsData::trusted(), rptr, 0);
            let (t2, of2) = self.b.ins().sadd_overflow(t1, rval);
            self.fail_if(of2, ErrorKind::IntOverflow, atc.line);
            self.b.def_var(sub_var, t2);
            self.b.ins().jump(ascend, &[]);

            // Internal node of height >= 2: push (right_i, nval) and descend left.
            self.b.switch_to_block(push_blk);
            let right_i = self.b.ins().iadd_imm_s(scaled, atc.off2);
            let sp = self.b.use_var(sp_var);
            let r_slot = self.b.ins().iadd(right_base, sp);
            let v_slot = self.b.ins().iadd(val_base, sp);
            self.b.ins().store(MemFlagsData::trusted(), right_i, r_slot, 0);
            self.b.ins().store(MemFlagsData::trusted(), nval, v_slot, 0);
            let sp_next = self.b.ins().iadd_imm_s(sp, 8);
            self.b.def_var(sp_var, sp_next);
            self.b.def_var(cur_i, left_i);
            self.b.ins().jump(descend, &[]);

            // Ascend: combine `sub_var` with top of stack.
            self.b.switch_to_block(ascend);
            let sp_cur = self.b.use_var(sp_var);
            let empty = self.b.ins().icmp_imm_u(IntCC::Equal, sp_cur, 0);
            self.b.ins().brif(empty, asc_ret, &[], asc_pop, &[]);

            self.b.switch_to_block(asc_ret);
            let res = self.b.use_var(sub_var);
            self.release_locals();
            self.emit_return(Some(vec![res]));

            self.b.switch_to_block(asc_pop);
            let sp_prev = self.b.ins().iadd_imm_s(sp_cur, -8);
            self.b.def_var(sp_var, sp_prev);
            let v_slot = self.b.ins().iadd(val_base, sp_prev);
            let r_slot = self.b.ins().iadd(right_base, sp_prev);
            let p_val = self.b.ins().load(types::I64, MemFlagsData::trusted(), v_slot, 0);
            let p_right = self.b.ins().load(types::I64, MemFlagsData::trusted(), r_slot, 0);
            let sv = self.b.use_var(sub_var);
            let (sum, of) = self.b.ins().sadd_overflow(p_val, sv);
            self.fail_if(of, ErrorKind::IntOverflow, atc.line);
            self.b.def_var(sub_var, sum);
            let is_phase1 = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, p_right, 0);
            self.b.ins().brif(is_phase1, ascend, &[], asc_phase0, &[]);

            self.b.switch_to_block(asc_phase0);
            let r_in = self.b.ins().icmp(IntCC::SignedLessThan, p_right, len_v);
            self.b.ins().brif(r_in, asc_go_right, &[], ascend, &[]);

            self.b.switch_to_block(asc_go_right);
            let neg1 = self.b.ins().iconst(types::I64, -1);
            self.b.ins().store(MemFlagsData::trusted(), sum, v_slot, 0);
            self.b.ins().store(MemFlagsData::trusted(), neg1, r_slot, 0);
            self.b.def_var(sp_var, sp_cur);
            self.b.def_var(cur_i, p_right);
            self.b.ins().jump(descend, &[]);

            self.b.switch_to_block(rec_fallback);
        } else {
            self.b.ins().jump(rec_fallback, &[]);
            self.b.switch_to_block(rec_fallback);
        }

        let cur_i = self.b.declare_var(types::I64);
        let acc_v = self.b.declare_var(types::I64);
        let cur_d = self.max_depth.map(|_| self.b.declare_var(types::I32));
        let z = self.b.ins().iconst(types::I64, 0);
        self.b.def_var(cur_i, idx_v);
        self.b.def_var(acc_v, z);
        if let (Some(dv), Some(ed)) = (cur_d, self.entry_depth) {
            self.b.def_var(dv, ed);
        }

        let loop_hdr = self.b.create_block();
        let do_left = self.b.create_block();
        let leaf_left = self.b.create_block();
        let after_left = self.b.create_block();
        let do_right = self.b.create_block();
        let leaf_right = self.b.create_block();
        let left_res_var = self.b.declare_var(types::I64);
        self.b.def_var(left_res_var, z);
        self.b.ins().jump(loop_hdr, &[]);

        self.b.switch_to_block(loop_hdr);
        let i_val = self.b.use_var(cur_i);
        let off_bytes = self.b.ins().ishl_imm_u(i_val, 3);
        let elem_ptr = self.b.ins().iadd(tree_v, off_bytes);
        let node_val = self.b.ins().load(types::I64, MemFlagsData::trusted(), elem_ptr, LIST_DATA);

        let scaled = if atc.scale == 2 {
            self.b.ins().iadd(i_val, i_val)
        } else {
            self.b.ins().imul_imm_s(i_val, atc.scale)
        };
        let left_i = self.b.ins().iadd_imm_s(scaled, atc.off1);
        let right_i = self.b.ins().iadd_imm_s(scaled, atc.off2);
        let next_d = cur_d.map(|dv| {
            let d = self.b.use_var(dv);
            self.b.ins().iadd_imm_u(d, 1)
        });

        let left_in = self.b.ins().icmp(IntCC::SignedLessThan, left_i, len_v);
        self.b.ins().brif(left_in, do_left, &[], leaf_left, &[]);

        self.b.switch_to_block(do_left);
        let args = if atc.list_param == 0 { [tree_v, left_i] } else { [left_i, tree_v] };
        let lsum = self.call_self_i64(next_d, &args);
        self.b.def_var(left_res_var, lsum);
        self.b.ins().jump(after_left, &[]);

        self.b.switch_to_block(leaf_left);
        if let (Some(max), Some(nd)) = (self.max_depth, next_d) {
            let full = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, nd, max as i64);
            self.fail_if(full, ErrorKind::StackOverflow, self.f.line);
        }
        self.fuel_tick(self.f.line);
        let zl = self.b.ins().iconst(types::I64, 0);
        self.b.def_var(left_res_var, zl);
        self.b.ins().jump(after_left, &[]);

        self.b.switch_to_block(after_left);
        let lval = self.b.use_var(left_res_var);
        let (t1, of1) = self.b.ins().sadd_overflow(node_val, lval);
        let old_acc = self.b.use_var(acc_v);
        let (new_acc, of2) = self.b.ins().sadd_overflow(old_acc, t1);
        let of = self.b.ins().bor(of1, of2);
        self.fail_if(of, ErrorKind::IntOverflow, atc.line);
        self.b.def_var(acc_v, new_acc);

        let right_in = self.b.ins().icmp(IntCC::SignedLessThan, right_i, len_v);
        self.b.ins().brif(right_in, do_right, &[], leaf_right, &[]);

        self.b.switch_to_block(do_right);
        if let (Some(max), Some(nd), Some(dv)) = (self.max_depth, next_d, cur_d) {
            let full = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, nd, max as i64);
            self.fail_if(full, ErrorKind::StackOverflow, self.f.line);
            self.b.def_var(dv, nd);
        }
        self.fuel_tick(self.f.line);
        self.b.def_var(cur_i, right_i);
        self.b.ins().jump(loop_hdr, &[]);

        self.b.switch_to_block(leaf_right);
        if let (Some(max), Some(nd)) = (self.max_depth, next_d) {
            let full = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, nd, max as i64);
            self.fail_if(full, ErrorKind::StackOverflow, self.f.line);
        }
        self.fuel_tick(self.f.line);
        let final_acc = self.b.use_var(acc_v);
        self.release_locals();
        self.emit_return(Some(vec![final_acc]));
    }

    /// P1-6: Specialized fast path for pure binary-recursive additive functions (`fib(n)` etc.).
    fn emit_pure_binary_rec(&mut self, pbr: &crate::opt::PureBinaryRec) {
        let n_val = self.use_local(LocalId(0))[0];
        let base_blk = self.b.create_block();
        let rec_blk = self.b.create_block();
        let is_base = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, n_val, pbr.base_lt);
        self.b.ins().brif(is_base, base_blk, &[], rec_blk, &[]);

        self.b.switch_to_block(base_blk);
        let bv = match pbr.base_const {
            Some(k) => self.b.ins().iconst(types::I64, k),
            None => n_val,
        };
        self.release_locals();
        self.emit_return(Some(vec![bv]));

        self.b.switch_to_block(rec_blk);
        if !self.fuel_checks && pbr.d2 == 2 * pbr.d1 {
            // Mode A: IR-level pure-call CSE (`f(n) = (f(n-2d1) + f(n-3d1)) + f(n-2d1)`),
            // passing `depth + 2` (max depth of merged paths) for exact `max_depth` semantics.
            let one_step_blk = self.b.create_block();
            let cse_blk = self.b.create_block();
            let threshold = pbr.base_lt + pbr.d1;
            let is_one_step = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, n_val, threshold);
            self.b.ins().brif(is_one_step, one_step_blk, &[], cse_blk, &[]);

            self.b.switch_to_block(one_step_blk);
            let n1 = self.b.ins().iadd_imm_s(n_val, -pbr.d1);
            let n2 = self.b.ins().iadd_imm_s(n_val, -pbr.d2);
            let r1 = self.call_self_i64(self.call_depth, &[n1]);
            let r2 = self.call_self_i64(self.call_depth, &[n2]);
            let (r, of) = self.b.ins().sadd_overflow(r1, r2);
            self.fail_if(of, ErrorKind::IntOverflow, pbr.line);
            self.release_locals();
            self.emit_return(Some(vec![r]));

            self.b.switch_to_block(cse_blk);
            let d2_val = if let (Some(max), Some(d1)) = (self.max_depth, self.call_depth) {
                let full = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, d1, max as i64);
                self.fail_if(full, ErrorKind::StackOverflow, self.f.line);
                Some(self.b.ins().iadd_imm_u(d1, 1))
            } else {
                None
            };
            let n_2d = self.b.ins().iadd_imm_s(n_val, -(2 * pbr.d1));
            let n_3d = self.b.ins().iadd_imm_s(n_val, -(3 * pbr.d1));
            let shared = self.call_self_i64(d2_val, &[n_2d]);
            let other = self.call_self_i64(d2_val, &[n_3d]);
            let (t1, of1) = self.b.ins().sadd_overflow(shared, other);
            self.fail_if(of1, ErrorKind::IntOverflow, pbr.line);
            let (t2, of2) = self.b.ins().sadd_overflow(t1, shared);
            self.fail_if(of2, ErrorKind::IntOverflow, pbr.line);
            self.release_locals();
            self.emit_return(Some(vec![t2]));
        } else if pbr.base_lt >= 0 && pbr.base_const.is_none_or(|k| k >= 0) {
            // Mode B: Right-recursive associative-add tail-loop (exact fuel + exact depth).
            let cur_n = self.b.declare_var(types::I64);
            let acc = self.b.declare_var(types::I64);
            let cur_d = self.max_depth.map(|_| self.b.declare_var(types::I32));
            let z = self.b.ins().iconst(types::I64, 0);
            self.b.def_var(cur_n, n_val);
            self.b.def_var(acc, z);
            if let (Some(dv), Some(ed)) = (cur_d, self.entry_depth) {
                self.b.def_var(dv, ed);
            }
            let loop_hdr = self.b.create_block();
            let loop_exit = self.b.create_block();
            self.b.ins().jump(loop_hdr, &[]);

            self.b.switch_to_block(loop_hdr);
            let nv = self.b.use_var(cur_n);
            let next_d = cur_d.map(|dv| {
                let d = self.b.use_var(dv);
                self.b.ins().iadd_imm_u(d, 1)
            });
            let left_arg = self.b.ins().iadd_imm_s(nv, -pbr.d1);
            let left_res = self.call_self_i64(next_d, &[left_arg]);
            let old_acc = self.b.use_var(acc);
            let (new_acc, of) = self.b.ins().sadd_overflow(old_acc, left_res);
            self.fail_if(of, ErrorKind::IntOverflow, pbr.line);
            self.b.def_var(acc, new_acc);

            if let (Some(max), Some(nd), Some(dv)) = (self.max_depth, next_d, cur_d) {
                let full = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, nd, max as i64);
                self.fail_if(full, ErrorKind::StackOverflow, self.f.line);
                self.b.def_var(dv, nd);
            }
            self.fuel_tick(self.f.line);
            let next_n = self.b.ins().iadd_imm_s(nv, -pbr.d2);
            self.b.def_var(cur_n, next_n);
            let again = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThanOrEqual, next_n, pbr.base_lt);
            self.b.ins().brif(again, loop_hdr, &[], loop_exit, &[]);

            self.b.switch_to_block(loop_exit);
            let tail_n = self.b.use_var(cur_n);
            let tail_b = match pbr.base_const {
                Some(k) => self.b.ins().iconst(types::I64, k),
                None => tail_n,
            };
            let final_acc = self.b.use_var(acc);
            let (total, of_end) = self.b.ins().sadd_overflow(final_acc, tail_b);
            self.fail_if(of_end, ErrorKind::IntOverflow, pbr.line);
            self.release_locals();
            self.emit_return(Some(vec![total]));
        } else {
            self.block(&self.f.body);
            self.release_locals();
            self.emit_return(None);
        }
    }

    // ---- types and slots ----

    fn slots(&self, t: Ty) -> Vec<Slot> {
        layout::slots(self.m, t)
    }

    fn ty(&self, e: &Expr) -> Ty {
        type_of(self.m, self.f, e).expect("verified: value expression")
    }

    fn zero_slot(&mut self, s: Slot) -> V {
        match s {
            Slot::F64 => self.b.ins().f64const(0.0),
            _ => {
                let t = clif_slot(s, self.ptr_ty);
                self.b.ins().iconst(t, 0)
            }
        }
    }

    fn zeros(&mut self, t: Ty) -> Vec<V> {
        self.slots(t).into_iter().map(|s| self.zero_slot(s)).collect()
    }

    /// Slot range `(start, count)` of field `i` inside a record of type `t`.
    fn field_range(&self, t: Ty, i: u32) -> (usize, usize, Ty) {
        let fs = self.m.fields(t);
        let start = fs[..i as usize].iter().map(|ft| self.slots(*ft).len()).sum();
        let ft = fs[i as usize];
        (start, self.slots(ft).len(), ft)
    }

    fn use_local(&mut self, l: LocalId) -> Vec<V> {
        let vs = self.vars[l.0 as usize].clone();
        vs.iter().map(|v| self.b.use_var(*v)).collect()
    }

    fn def_local(&mut self, l: LocalId, vals: &[V]) {
        let vs = self.vars[l.0 as usize].clone();
        for (var, v) in vs.iter().zip(vals) {
            self.b.def_var(*var, *v);
        }
    }

    // ---- runtime calls ----

    fn sig_ref(&mut self, params: &[ir::Type], rets: &[ir::Type], uext_params: bool) -> ir::SigRef {
        let key = (params.to_vec(), rets.to_vec(), uext_params);
        if let Some(s) = self.sig_refs.get(&key) {
            return *s;
        }
        let mut sig = self.module.make_signature();
        for p in params {
            let mut a = AbiParam::new(*p);
            if uext_params && *p == types::I8 {
                a = a.uext();
            }
            sig.params.push(a);
        }
        for r in rets {
            sig.returns.push(AbiParam::new(*r));
        }
        let r = self.b.import_signature(sig);
        self.sig_refs.insert(key, r);
        r
    }

    fn address(&mut self, ptr: usize) -> V {
        let id = self.symbols.ids[&ptr];
        let global = self.module.declare_data_in_func(id, self.b.func);
        self.b.ins().symbol_value(self.ptr_ty, global)
    }

    /// Call an `extern "C"` helper by address.
    fn call_rt(&mut self, fptr: usize, params: &[ir::Type], rets: &[ir::Type], args: &[V]) -> Vec<V> {
        self.fuel_out();
        let r = self.call_rt_raw(fptr, params, rets, args);
        self.fuel_in();
        r
    }

    /// [`Lower::call_rt`] without the fuel sync (the refill itself).
    fn call_rt_raw(&mut self, fptr: usize, params: &[ir::Type], rets: &[ir::Type], args: &[V]) -> Vec<V> {
        let sig = self.sig_ref(params, rets, false);
        let p = self.address(fptr);
        let inst = self.b.ins().call_indirect(sig, p, args);
        self.b.inst_results(inst).to_vec()
    }

    /// Call a void 1-arg cold helper (`fn(*mut RtCtx)`) using `CallConv::PreserveAll` on x86_64 Linux
    /// so Cranelift never spills hot loop variables across the cold branch.
    fn call_preserve_all(&mut self, fptr: usize, arg: V) {
        let sig = match self.sig_preserve_all {
            Some(s) => s,
            None => {
                #[cfg(all(target_arch = "x86_64", target_os = "linux"))]
                let mut sig = Signature::new(cranelift_codegen::isa::CallConv::PreserveAll);
                #[cfg(not(all(target_arch = "x86_64", target_os = "linux")))]
                let mut sig = self.module.make_signature();
                sig.params.push(AbiParam::new(self.ptr_ty));
                let r = self.b.import_signature(sig);
                self.sig_preserve_all = Some(r);
                r
            }
        };
        let p = self.address(fptr);
        self.b.ins().call_indirect(sig, p, &[arg]);
    }

    /// After a call that may raise on the context: unwind if the error flag is set.
    fn check_flag(&mut self, line: Line) {
        let flag = self.b.ins().load(types::I8, MemFlagsData::trusted(), self.ctx, OFF_HAS_ERROR);
        self.fail_if(flag, ErrorKind::Host, line);
    }

    // ---- reference counting ----

    fn retain(&mut self, t: Ty, vals: &[V]) {
        for (s, v) in self.slots(t).into_iter().zip(vals) {
            if s.is_rc() {
                self.retain_slot(s, *v);
            }
        }
    }

    fn release(&mut self, t: Ty, vals: &[V]) {
        for (s, v) in self.slots(t).into_iter().zip(vals) {
            if s.is_rc() {
                self.release_slot(s, *v);
            }
        }
    }

    fn release_later(&mut self, rel: Option<(Ty, Vec<V>)>) {
        if let Some((t, vals)) = rel {
            self.release(t, &vals);
        }
    }

    /// `if p != 0 { body }`
    fn if_nonnull(&mut self, p: V, body: impl FnOnce(&mut Self)) {
        let yes = self.b.create_block();
        let done = self.b.create_block();
        self.b.ins().brif(p, yes, &[], done, &[]);
        self.b.switch_to_block(yes);
        body(self);
        self.b.ins().jump(done, &[]);
        self.b.switch_to_block(done);
    }

    fn retain_slot(&mut self, s: Slot, p: V) {
        let fl = MemFlagsData::trusted();
        match s {
            Slot::List(_) | Slot::Tensor => self.if_nonnull(p, |l| {
                let off = if s == Slot::Tensor { TENSOR_RC } else { LIST_RC };
                let rc = l.b.ins().load(types::I64, fl, p, off);
                let rc1 = l.b.ins().iadd_imm_u(rc, 1);
                l.b.ins().store(fl, rc1, p, off);
            }),
            Slot::Handle(h) => {
                let retain = self.tys.handles[h.0 as usize].0 as usize;
                let pt = self.ptr_ty;
                self.if_nonnull(p, |l| {
                    l.call_rt(retain, &[pt], &[], &[p]);
                });
            }
            _ => {}
        }
    }

    fn release_slot(&mut self, s: Slot, p: V) {
        let fl = MemFlagsData::trusted();
        let pt = self.ptr_ty;
        match s {
            Slot::List(_) | Slot::Tensor => self.if_nonnull(p, |l| {
                let (off, free) = if s == Slot::Tensor {
                    (TENSOR_RC, fnptr!(abi::rt_tensor_drop))
                } else {
                    (LIST_RC, fnptr!(abi::rt_list_free))
                };
                let rc = l.b.ins().load(types::I64, fl, p, off);
                let rc1 = l.b.ins().iadd_imm_s(rc, -1);
                l.b.ins().store(fl, rc1, p, off);
                let dead = l.b.ins().icmp_imm_s(IntCC::Equal, rc1, 0);
                let free_b = l.b.create_block();
                l.b.set_cold_block(free_b);
                let done = l.b.create_block();
                l.b.ins().brif(dead, free_b, &[], done, &[]);
                l.b.switch_to_block(free_b);
                l.call_rt(free, &[pt], &[], &[p]);
                l.b.ins().jump(done, &[]);
                l.b.switch_to_block(done);
            }),
            Slot::Handle(h) => {
                let release = self.tys.handles[h.0 as usize].1 as usize;
                self.if_nonnull(p, |l| {
                    l.call_rt(release, &[pt], &[], &[p]);
                });
            }
            _ => {}
        }
    }

    fn release_locals(&mut self) {
        for (i, loc) in self.f.locals.iter().enumerate() {
            let id = LocalId(i as u32);
            if self.m.has_rc(loc.ty) && !self.borrowed_here.contains(&id) && !self.promoted_lists.contains_key(&id) {
                let vals = self.use_local(id);
                self.release(loc.ty, &vals);
            }
        }
    }

    // ---- returns and errors ----

    /// Return `(dummy, status)`.
    fn return_status(&mut self, status: i64) {
        self.fuel_out();
        let st = self.b.ins().iconst(types::I8, status);
        let mut vals = match self.f.ret {
            Some(t) => self.zeros(t),
            None => Vec::new(),
        };
        vals.push(st);
        self.b.ins().return_(&vals);
    }

    fn emit_return(&mut self, v: Option<Vec<V>>) {
        self.fuel_out();
        match (v, self.f.ret) {
            (Some(mut v), Some(_)) => {
                let st = self.b.ins().iconst(types::I8, 0);
                v.push(st);
                self.b.ins().return_(&v);
            }
            _ => self.return_status(0),
        }
        self.fresh_block();
    }

    /// Start a new (possibly unreachable) block after a terminator.
    fn fresh_block(&mut self) {
        let nb = self.b.create_block();
        self.b.switch_to_block(nb);
    }

    fn err_block(&mut self) -> ir::Block {
        if let Some(b) = self.err_block {
            return b;
        }
        let b = self.b.create_block();
        self.b.append_block_param(b, types::I32);
        self.b.append_block_param(b, types::I32);
        self.b.set_cold_block(b);
        self.err_block = Some(b);
        b
    }

    fn prop_block(&mut self) -> ir::Block {
        if let Some(b) = self.prop_block {
            return b;
        }
        let b = self.b.create_block();
        self.b.set_cold_block(b);
        self.prop_block = Some(b);
        b
    }

    /// Jump to the error exit with `kind` at `line` (from the current block).
    fn raise(&mut self, kind: ErrorKind, line: Line) {
        let k = self.b.ins().iconst(types::I32, kind as i64);
        let l = self.b.ins().iconst(types::I32, line as i64);
        let eb = self.err_block();
        self.b.ins().jump(eb, &[BlockArg::Value(k), BlockArg::Value(l)]);
    }

    /// If `cond` (i8) is non-zero, raise `kind` at `line`.
    fn fail_if(&mut self, cond: V, kind: ErrorKind, line: Line) {
        self.fail_branch(cond, kind, line, false)
    }

    /// If `cond` (i8) is zero, raise `kind` at `line`.
    fn fail_unless(&mut self, cond: V, kind: ErrorKind, line: Line) {
        self.fail_branch(cond, kind, line, true)
    }

    fn fail_branch(&mut self, cond: V, kind: ErrorKind, line: Line, invert: bool) {
        let site = self.b.create_block();
        self.b.set_cold_block(site);
        let cont = self.b.create_block();
        if invert {
            self.b.ins().brif(cond, cont, &[], site, &[]);
        } else {
            self.b.ins().brif(cond, site, &[], cont, &[]);
        }
        self.b.switch_to_block(site);
        self.sync_strip_fuel();
        self.raise(kind, line);
        self.b.switch_to_block(cont);
    }

    /// If `ok` (i8) is zero: call the error helper `fptr(ctx, args...)` (which raises with a
    /// detailed message) and unwind.
    fn fail_unless_with(&mut self, ok: V, line: Line, fptr: usize, args: &[V]) {
        let site = self.b.create_block();
        self.b.set_cold_block(site);
        let cont = self.b.create_block();
        self.b.ins().brif(ok, cont, &[], site, &[]);
        self.b.switch_to_block(site);
        self.sync_strip_fuel();
        let mut all = vec![self.ctx];
        all.extend_from_slice(args);
        let mut params = vec![self.ptr_ty];
        params.extend(std::iter::repeat_n(types::I64, args.len()));
        self.call_rt(fptr, &params, &[], &all);
        self.raise(ErrorKind::Host, line);
        self.b.switch_to_block(cont);
    }

    fn is_nonfinite(&mut self, v: V) -> V {
        // v - v is NaN exactly when v is inf or NaN; no constants needed.
        let d = self.b.ins().fsub(v, v);
        self.b.ins().fcmp(FloatCC::Unordered, d, d)
    }

    /// The finite rule for pending checks that all belong to `line`, given the final value
    /// `v` of the expression they feed (a non-finite intermediate result always makes `v`
    /// non-finite, so only that case needs the exact test, in a cold block).
    fn emit_fchecks(&mut self, v: V, checks: Vec<FCheck>, line: Line) {
        if checks.is_empty() {
            return;
        }
        if let Some(sticky) = self.loop_finite_sticky {
            let d = self.b.ins().fsub(v, v);
            let cur = self.b.use_var(sticky);
            let next = self.b.ins().fadd(cur, d);
            self.b.def_var(sticky, next);
            return;
        }
        let bad = self.is_nonfinite(v);
        let slow = self.b.create_block();
        self.b.set_cold_block(slow);
        let cont = self.b.create_block();
        self.b.ins().brif(bad, slow, &[], cont, &[]);
        self.b.switch_to_block(slow);
        let inf = self.b.ins().f64const(f64::INFINITY);
        let mut any = self.b.ins().iconst(types::I8, 0);
        for c in &checks {
            let nan = self.b.ins().fcmp(FloatCC::Unordered, c.res, c.res);
            let ra = self.b.ins().fabs(c.res);
            let mut e = self.b.ins().fcmp(FloatCC::Equal, ra, inf);
            for o in &c.ops {
                let oa = self.b.ins().fabs(*o);
                let fin = self.b.ins().fcmp(FloatCC::LessThan, oa, inf);
                e = self.b.ins().band(e, fin);
            }
            let e = self.b.ins().bor(e, nan);
            any = self.b.ins().bor(any, e);
        }
        self.fail_if(any, ErrorKind::FloatRange, line);
        self.b.ins().jump(cont, &[]);
        self.b.switch_to_block(cont);
    }

    // ---- statements ----

    fn block(&mut self, stmts: &[Stmt]) {
        self.depth += 1;
        self.block_body(stmts);
        self.depth -= 1;
        let depth = self.depth;
        self.assigned.retain(|(_, d)| *d <= depth);
    }

    fn block_body(&mut self, stmts: &[Stmt]) {
        // Compiler temporaries have one syntactic definition. Release their
        // references at the last use when every use is inside this block.
        // Source locals and iterator snapshots keep their normal lifetime.
        let mut reads = vec![0usize; self.f.locals.len()];
        let mut last = HashMap::new();
        let mut definitions = HashMap::new();
        for (n, s) in stmts.iter().enumerate() {
            if let StmtKind::Set(l, _) = s.kind { definitions.insert(l, n); }
            stmt_locals(s, &mut |l, write| { if !write { reads[l.0 as usize] += 1; last.insert(l, n); } });
        }
        let mut dead = vec![Vec::new(); stmts.len()];
        for (l, definition) in definitions {
            let k = l.0 as usize;
            if self.f.locals[k].name.starts_with("$tmp") && self.m.has_rc(self.f.local_ty(l))
                && !self.borrowed_here.contains(&l) && !self.owners.contains(&l)
                && !self.promoted_lists.contains_key(&l)
                && self.local_accesses[k] == (reads[k], 1) {
                dead[*last.get(&l).unwrap_or(&definition)].push(l);
            }
        }
        for (n, s) in stmts.iter().enumerate() {
            self.stmt(s);
            if !matches!(s.kind, StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue) {
                for l in &dead[n] {
                    let ty = self.f.local_ty(*l);
                    let old = self.use_local(*l);
                    let zero = self.zeros(ty);
                    self.def_local(*l, &zero);
                    self.release(ty, &old);
                }
            }
        }
        self.flush_overflow();
    }

    fn flush_overflow(&mut self) {
        if let Some((flag, line)) = self.pending_overflow.take() {
            self.fail_if(flag, ErrorKind::IntOverflow, line);
        }
    }

    /// Materialize the exact fuel counter on a cold/early exit from a strip-mined loop.
    fn sync_strip_fuel(&mut self) {
        if let (Some(fuel), Some((f0_var, c0_var, counter))) = (self.fuel, self.strip_fuel) {
            let f0 = self.b.use_var(f0_var);
            let c0 = self.b.use_var(c0_var);
            let c = self.b.use_var(counter);
            let used = self.b.ins().isub(c, c0);
            let cur = self.b.ins().isub(f0, used);
            self.b.def_var(fuel, cur);
        }
    }

    /// Sandbox fuel: `fuel -= 1` (in a register), and below zero call the refill (which may
    /// raise). The refill sets `ctx.fuel` to the new grant minus this step.
    fn fuel_tick(&mut self, line: Line) {
        let Some(fuel) = self.fuel else { return };
        let n = self.b.use_var(fuel);
        let n = self.b.ins().iadd_imm_s(n, -1);
        self.b.def_var(fuel, n);
        let empty = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, n, 0);
        let refill = self.b.create_block();
        let next = self.b.create_block();
        self.b.set_cold_block(refill);
        self.b.ins().brif(empty, refill, &[], next, &[]);
        self.b.switch_to_block(refill);
        self.call_preserve_all(fnptr!(runtime::ptl_rt_fuel_preserve_all), self.ctx);
        self.fuel_in();
        self.check_flag(line);
        self.b.ins().jump(next, &[]);
        self.b.switch_to_block(next);
    }

    /// Store the register fuel counter to `ctx.fuel` (before a call or a return).
    fn fuel_out(&mut self) {
        if let Some(fuel) = self.fuel {
            let n = if let Some((f0_var, c0_var, counter)) = self.strip_fuel {
                let f0 = self.b.use_var(f0_var);
                let c0 = self.b.use_var(c0_var);
                let c = self.b.use_var(counter);
                let used = self.b.ins().isub(c, c0);
                self.b.ins().isub(f0, used)
            } else {
                self.b.use_var(fuel)
            };
            self.b.ins().store(MemFlagsData::trusted(), n, self.ctx, runtime::OFF_FUEL);
        }
    }

    /// Reload the register fuel counter from `ctx.fuel` (after a call).
    fn fuel_in(&mut self) {
        if self.strip_fuel.is_some() {
            return;
        }
        if let Some(fuel) = self.fuel {
            let n = self.b.ins().load(types::I64, MemFlagsData::trusted(), self.ctx, runtime::OFF_FUEL);
            self.b.def_var(fuel, n);
        }
    }

    fn tier_tick(&mut self, loops: bool) {
        if !self.tiered { return; }
        let tier = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), self.ctx, runtime::OFF_TIER);
        let counters = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), tier,
            if loops { runtime::TIER_LOOPS } else { runtime::TIER_CALLS });
        let offset = (self.fidx * 4) as i32;
        let n = self.b.ins().load(types::I32, MemFlagsData::trusted(), counters, offset);
        let enabled = self.b.ins().icmp_imm_u(IntCC::NotEqual, n, 0);
        let tick = self.b.create_block();
        let hot = self.b.create_block();
        let next = self.b.create_block();
        self.b.ins().brif(enabled, tick, &[], next, &[]);
        self.b.switch_to_block(tick);
        let n = self.b.ins().iadd_imm_s(n, -1);
        self.b.ins().store(MemFlagsData::trusted(), n, counters, offset);
        self.b.ins().brif(n, next, &[], hot, &[]);
        self.b.switch_to_block(hot);
        self.b.set_cold_block(hot);
        self.fuel_out();
        self.call_preserve_all(fnptr!(runtime::ptl_rt_tier_hot_preserve_all), self.ctx);
        self.fuel_in();
        self.b.ins().jump(next, &[]);
        self.b.switch_to_block(next);
    }

    /// Register a continuation entry for this loop and, in the cold tier, emit the
    /// transfer to replacement code. Returns the block a resumed continuation enters:
    /// it must repeat the loop's step (a copy, so the ordinary latch keeps one predecessor
    /// and no register shuffling for the resume path).
    fn loop_osr(&mut self) -> Option<ir::Block> {
        if !self.osr { return None; }
        let site = self.resume_sites.len();
        let resume = self.b.create_block();
        self.b.set_cold_block(resume);
        self.resume_sites.push((resume, self.active_state.clone()));
        if !self.tiered { return Some(resume); }
        let fref = self.module.declare_func_in_func(self.clif_ids[self.fidx as usize], self.b.func);
        let current = self.b.ins().func_addr(self.ptr_ty, fref);
        let tier = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), self.ctx, runtime::OFF_TIER);
        let table = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), tier, runtime::TIER_FUNCTIONS);
        let target = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), table, (self.fidx * 8) as i32);
        let changed = self.b.ins().icmp(IntCC::NotEqual, current, target);
        let transfer = self.b.create_block();
        let next = self.b.create_block();
        self.b.ins().brif(changed, transfer, &[], next, &[]);
        self.b.switch_to_block(transfer);
        self.call_rt(fnptr!(runtime::rt_tier_osr), &[self.ptr_ty], &[], &[self.ctx]);
        let count: usize = self.vars.iter().map(Vec::len).sum();
        let ss = self.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot,
            ((1 + count + self.loop_state.len()) * 8) as u32, 3));
        let addr = self.b.ins().stack_addr(self.ptr_ty, ss, 0);
        let id = self.b.ins().iconst(types::I64, site as i64);
        self.b.ins().store(MemFlagsData::trusted(), id, addr, 0);
        let mut offset = 8;
        for local in self.vars.clone() {
            for var in local {
                let value = self.b.use_var(var);
                self.b.ins().store(MemFlagsData::trusted(), value, addr, offset);
                offset += 8;
            }
        }
        for index in self.active_state.clone() {
            let value = self.b.use_var(self.loop_state[index]);
            self.b.ins().store(MemFlagsData::trusted(), value, addr, offset + index as i32 * 8);
        }
        let mut args = vec![self.ctx, addr];
        if let Some(d) = self.entry_depth {
            args.push(d);
        }
        for ty in self.f.param_types() { args.extend(self.zeros(ty)); }
        let sig = internal_sig(self.module, self.tys, self.ptr_ty, true, self.max_depth.is_some(), &self.f.param_types(), self.f.ret);
        let sig = self.b.import_signature(sig);
        self.fuel_out();
        let call = self.b.ins().call_indirect(sig, target, &args);
        let values = self.b.inst_results(call).to_vec();
        // The continuation owns all locals and restores the original depth.
        // The abandoned cold frame must neither retain nor release them.
        self.b.ins().return_(&values);
        self.b.switch_to_block(next);
        Some(resume)
    }

    fn stmt(&mut self, s: &Stmt) {
        let line = s.line;
        let arithmetic = match &s.kind {
            StmtKind::Set(_, e) | StmtKind::Expr(e) | StmtKind::Return(Some(e)) => Some(e),
            StmtKind::Assign(p, e) if p.path.is_empty() => Some(e),
            _ => None,
        }.is_some_and(|e| type_of(self.m, self.f, e) == Some(Ty::I64) && checked_tree(e, line));
        if !arithmetic || self.pending_overflow.is_some_and(|(_, at)| at != line) { self.flush_overflow(); }
        self.deferred_overflow = arithmetic && matches!(&s.kind,
            StmtKind::Set(l, _) if self.f.locals[l.0 as usize].name.starts_with("$tmp"));
        match &s.kind {
            StmtKind::Set(l, e) => {
                if let Some((_, vars)) = self.promoted_lists.get(l).cloned() {
                    match &e.kind {
                        ExprKind::List(_, args) => {
                            let vals: Vec<V> = args.iter().map(|a| self.scalar(a)).collect();
                            for (var, val) in vars.into_iter().zip(vals) {
                                self.b.def_var(var, val);
                            }
                        }
                        ExprKind::ListRepeat(_, a, _) => {
                            let val = self.scalar(a);
                            for var in vars {
                                self.b.def_var(var, val);
                            }
                        }
                        _ => unreachable!("promoted list initializer"),
                    }
                    self.assigned.push((*l, self.depth));
                } else {
                    if self.borrowed_here.contains(l) {
                        let ExprKind::Local(src) = e.kind else {
                            unreachable!("borrowed non-param set must copy a local");
                        };
                        let v = self.use_local(src);
                        self.def_local(*l, &v);
                    } else {
                        let v = self.owned(e);
                        self.set_local(*l, v);
                    }
                    self.assigned.push((*l, self.depth));
                    if self.f.locals[l.0 as usize].name.starts_with("$tmp") {
                        self.aliases.insert(*l, e.clone());
                    }
                }
            }
            StmtKind::Assign(p, e) => {
                if let Some((_, vars)) = self.promoted_lists.get(&p.local).cloned() {
                    let v = self.scalar(e);
                    let [PlaceElem::Index(idx_e)] = p.path.as_slice() else {
                        unreachable!("promoted list assign");
                    };
                    let n = vars.len();
                    if let Some(k) = self.const_eval_i64(idx_e).filter(|&k| k >= 0 && (k as usize) < n) {
                        self.b.def_var(vars[k as usize], v);
                    } else {
                        let iv = self.scalar(idx_e);
                        let nv = self.b.ins().iconst(types::I64, n as i64);
                        let nonneg = self.is_nonneg(idx_e);
                        let j = if self.integer_facts.place_index_safe(p, idx_e) { iv }
                            else { self.checked_index(iv, nv, line, fnptr!(abi::rt_index_error), &[], nonneg) };
                        for (k, var) in vars.into_iter().enumerate() {
                            let old = self.b.use_var(var);
                            let eq = self.b.ins().icmp_imm_u(IntCC::Equal, j, k as i64);
                            let next = self.b.ins().select(eq, v, old);
                            self.b.def_var(var, next);
                        }
                    }
                } else {
                    let v = self.owned(e);
                    if p.path.is_empty() {
                        self.set_local(p.local, v);
                        self.assigned.push((p.local, self.depth));
                    } else {
                        let (cur, t) = self.navigate(p, line);
                        self.write_cur(&cur, t, &v);
                    }
                }
            }
            StmtKind::Push(p, e) => {
                let v = self.owned(e);
                self.push(p, v, line);
            }
            StmtKind::Pop(p, dest) => self.pop(p, *dest, line),
            StmtKind::Expr(e) => {
                let v = self.owned(e);
                if !v.is_empty() {
                    let t = self.ty(e);
                    self.release(t, &v);
                }
            }
            StmtKind::If(c, t, e) => {
                let cv = self.scalar(c);
                let tb = self.b.create_block();
                let eb = self.b.create_block();
                let merge = self.b.create_block();
                self.b.ins().brif(cv, tb, &[], eb, &[]);
                self.b.switch_to_block(tb);
                self.block(t);
                self.b.ins().jump(merge, &[]);
                self.b.switch_to_block(eb);
                self.block(e);
                self.b.ins().jump(merge, &[]);
                self.b.switch_to_block(merge);
            }
            StmtKind::While(c, body) => {
                // Hoist finite checks out of pure scalar/promoted-list float `while` loops:
                // verify live float inputs are finite once on entry, fold checks branchlessly
                // into a sticky register inside the loop, and test once at exit.
                if !self.tiered
                    && !self.osr
                    && self.opt_level != OptLevel::None
                    && self.loop_finite_sticky.is_none()
                    && is_pure_scalar_float_loop(self.m, self.f, Some(c), body, &self.promoted_lists)
                {
                    let bad_in = self.loop_inputs_nonfinite(Some(c), body);
                    let fast_blk = self.b.create_block();
                    let slow_blk = self.b.create_block();
                    let done_blk = self.b.create_block();
                    self.b.set_cold_block(slow_blk);
                    self.b.ins().brif(bad_in, slow_blk, &[], fast_blk, &[]);

                    self.b.switch_to_block(fast_blk);
                    let sticky = self.b.declare_var(types::F64);
                    let z = self.b.ins().f64const(0.0);
                    self.b.def_var(sticky, z);
                    self.loop_finite_sticky = Some(sticky);
                    self.lower_while_loop(c, body, line);
                    self.loop_finite_sticky = None;
                    let sv = self.b.use_var(sticky);
                    let bad = self.b.ins().fcmp(FloatCC::Unordered, sv, sv);
                    self.fail_if(bad, ErrorKind::FloatRange, line);
                    self.b.ins().jump(done_blk, &[]);

                    self.b.switch_to_block(slow_blk);
                    self.lower_while_loop(c, body, line);
                    self.b.ins().jump(done_blk, &[]);

                    self.b.switch_to_block(done_blk);
                } else {
                    self.lower_while_loop(c, body, line);
                }
            }
            StmtKind::ForRange { var, start, end, step, body } => self.for_range(*var, start, end, step.as_ref(), body, line),
            StmtKind::Break => {
                let (_, brk) = *self.loops.last().expect("verified");
                self.b.ins().jump(brk, &[]);
                self.fresh_block();
            }
            StmtKind::Continue => {
                let (cont, _) = *self.loops.last().expect("verified");
                self.b.ins().jump(cont, &[]);
                self.fresh_block();
            }
            StmtKind::Return(v) => {
                let v = v.as_ref().map(|e| self.owned(e));
                self.sync_strip_fuel();
                self.release_locals();
                self.emit_return(v);
            }
        }
        self.deferred_overflow = false;
    }

    fn lower_while_loop(&mut self, c: &Expr, body: &[Stmt], line: Line) {
        // A small condition without calls is repeated at the bottom of the loop
        // (loop rotation: one taken branch per iteration instead of three).
        let rotate = !any_expr(c, &mut |e| matches!(e.kind, ExprKind::Call(..) | ExprKind::CallHost(..)))
            && expr_size(c) <= 48;
        let header = self.b.create_block();
        let bb = self.b.create_block();
        let latch = self.b.create_block();
        let exit = self.b.create_block();
        let hoisted = self.enter_lists(Some(c), body, line);
        self.b.ins().jump(header, &[]);
        self.b.switch_to_block(header);
        let cv = self.scalar(c);
        self.b.ins().brif(cv, bb, &[], exit, &[]);
        self.b.switch_to_block(bb);
        self.loops.push((latch, exit));
        self.block(body);
        self.loops.pop();
        self.b.ins().jump(latch, &[]);
        self.b.switch_to_block(latch);
        self.tier_tick(true);
        self.fuel_tick(line);
        let resume = self.loop_osr();
        if rotate {
            let cv = self.scalar(c);
            self.b.ins().brif(cv, bb, &[], exit, &[]);
        } else {
            self.b.ins().jump(header, &[]);
        }
        if let Some(resume) = resume {
            self.b.switch_to_block(resume);
            self.b.ins().jump(header, &[]);
        }
        self.b.switch_to_block(exit);
        self.leave_lists(hoisted);
    }

    fn set_local(&mut self, l: LocalId, v: Vec<V>) {
        let t = self.f.local_ty(l);
        if self.m.has_rc(t) {
            let old = self.use_local(l);
            self.def_local(l, &v);
            self.release(t, &old);
        } else {
            self.def_local(l, &v);
        }
    }

    fn const_eval_i64(&self, e: &Expr) -> Option<i64> {
        match &self.resolve(e).kind {
            ExprKind::I64(n) => Some(*n),
            ExprKind::Local(l) => self.const_locals.get(l).copied(),
            ExprKind::Unary(UnOp::Neg, a) => self.const_eval_i64(a)?.checked_neg(),
            ExprKind::Binary(BinOp::Add, a, b) => self.const_eval_i64(a)?.checked_add(self.const_eval_i64(b)?),
            ExprKind::Binary(BinOp::Sub, a, b) => self.const_eval_i64(a)?.checked_sub(self.const_eval_i64(b)?),
            ExprKind::Binary(BinOp::Mul, a, b) => self.const_eval_i64(a)?.checked_mul(self.const_eval_i64(b)?),
            _ => None,
        }
    }

    /// Evaluate a proven-safe pure integer sub-expression for one step of a 4x unrolled
    /// `mod_accumulate` loop, substituting `var -> c_val` and induction remainders from `ind_vals`.
    fn eval_mod4_term(&mut self, e: &Expr, var: LocalId, c_val: V, ind_vals: &HashMap<(i64, i64), V>) -> V {
        if let Some(kc) = induction_mod(e, var) {
            if let Some(&rv) = ind_vals.get(&kc) {
                return rv;
            }
        }
        match &e.kind {
            ExprKind::I64(n) => self.b.ins().iconst(types::I64, *n),
            ExprKind::Local(l) if *l == var => c_val,
            ExprKind::Local(l) => self.use_local(*l)[0],
            ExprKind::Unary(UnOp::Neg, a) => {
                let x = self.eval_mod4_term(a, var, c_val, ind_vals);
                self.b.ins().ineg(x)
            }
            ExprKind::Binary(BinOp::Add, a, b) => {
                let x = self.eval_mod4_term(a, var, c_val, ind_vals);
                let y = self.eval_mod4_term(b, var, c_val, ind_vals);
                self.b.ins().iadd(x, y)
            }
            ExprKind::Binary(BinOp::Sub, a, b) => {
                let x = self.eval_mod4_term(a, var, c_val, ind_vals);
                let y = self.eval_mod4_term(b, var, c_val, ind_vals);
                self.b.ins().isub(x, y)
            }
            ExprKind::Binary(BinOp::Mul, a, b) => {
                let x = self.eval_mod4_term(a, var, c_val, ind_vals);
                let y = self.eval_mod4_term(b, var, c_val, ind_vals);
                self.b.ins().imul(x, y)
            }
            ExprKind::Binary(BinOp::Mod, a, b) => {
                let x = self.eval_mod4_term(a, var, c_val, ind_vals);
                let ExprKind::I64(k) = b.kind else { unreachable!("verified mod4 const") };
                if k & (k - 1) == 0 {
                    self.b.ins().band_imm_s(x, k - 1)
                } else {
                    let q = self.udiv_const(x, k);
                    let back = self.b.ins().imul_imm_s(q, k);
                    self.b.ins().isub(x, back)
                }
            }
            ExprKind::Binary(BinOp::FloorDiv, a, b) => {
                let x = self.eval_mod4_term(a, var, c_val, ind_vals);
                let ExprKind::I64(k) = b.kind else { unreachable!("verified mod4 const") };
                if k & (k - 1) == 0 {
                    self.b.ins().sshr_imm_u(x, k.trailing_zeros() as i64)
                } else {
                    self.udiv_const(x, k)
                }
            }
            _ => unreachable!("verified mod4 pure int expr"),
        }
    }

    fn step_ind_val(&mut self, r: V, step: i64, c: i64) -> V {
        if step == 0 {
            return r;
        }
        let n = self.b.ins().iadd_imm_s(r, step);
        let wrap = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThanOrEqual, n, c);
        let down = self.b.ins().iadd_imm_s(n, -c);
        self.b.ins().select(wrap, down, n)
    }

    /// Emit a Kx-unrolled (`K` in `{4, 8}`) modular accumulation loop covering `[counter, stop)`
    /// in steps of `K`, branching to `tail_check` for the final `0..K-1` iterations.
    fn emit_mod_accum_kx(
        &mut self,
        ma: &crate::opt::ModAccumKx,
        var: LocalId,
        counter: Variable,
        stop_val: V,
        inductions_start: usize,
        tail_check: ir::Block,
    ) {
        let k = ma.unroll;
        debug_assert!(k == 4 || k == 8);
        let loopk = self.b.create_block();
        let c_start = self.b.use_var(counter);
        let rem0 = self.b.ins().isub(stop_val, c_start);
        let has_k = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem0, k as i64);
        self.b.ins().brif(has_k, loopk, &[], tail_check, &[]);

        self.b.switch_to_block(loopk);
        let c0 = self.b.use_var(counter);
        let mut cs = Vec::with_capacity(k);
        cs.push(c0);
        for lane in 1..k {
            cs.push(self.b.ins().iadd_imm_s(c0, lane as i64));
        }
        let inds = self.inductions[inductions_start..].to_vec();
        let mut ind_maps: Vec<HashMap<(i64, i64), V>> = vec![HashMap::new(); k];
        let mut ind_next: Vec<(Variable, V)> = Vec::with_capacity(inds.len());
        for ind in &inds {
            let step = ind.k % ind.c;
            let mut r = self.b.use_var(ind.r);
            for lane in 0..k {
                ind_maps[lane].insert((ind.k, ind.c), r);
                r = self.step_ind_val(r, step, ind.c);
            }
            ind_next.push((ind.r, r));
        }
        // Factor constant multipliers on cyclic induction terms across all `K` lanes:
        // `sum_lane (ind * m)` == `m * sum_lane ind` (1 multiply instead of `K`).
        let mut factored: Vec<(i64, (i64, i64))> = Vec::new();
        let mut per_lane_terms: Vec<&Expr> = Vec::new();
        for term in &ma.terms {
            let mut matched_factor = None;
            if let ExprKind::Binary(BinOp::Mul, a, b) = &term.kind {
                if let (Some(kc), ExprKind::I64(m)) = (induction_mod(a, var), &b.kind) {
                    if *m >= 0 && ind_maps[0].contains_key(&kc) {
                        matched_factor = Some((*m, kc));
                    }
                } else if let (ExprKind::I64(m), Some(kc)) = (&a.kind, induction_mod(b, var)) {
                    if *m >= 0 && ind_maps[0].contains_key(&kc) {
                        matched_factor = Some((*m, kc));
                    }
                }
            }
            if let Some(f) = matched_factor {
                factored.push(f);
            } else {
                per_lane_terms.push(term);
            }
        }
        let mut lane_sums: Vec<V> = Vec::with_capacity(k);
        for lane in 0..k {
            let mut lane_sum: Option<V> = None;
            for term in &per_lane_terms {
                let tv = self.eval_mod4_term(term, var, cs[lane], &ind_maps[lane]);
                lane_sum = Some(match lane_sum {
                    None => tv,
                    Some(prev) => self.b.ins().iadd(prev, tv),
                });
            }
            if let Some(s) = lane_sum {
                lane_sums.push(s);
            }
        }
        // Balanced binary-tree reduction for ILP.
        let mut sk: Option<V> = if lane_sums.is_empty() {
            None
        } else {
            let mut level = lane_sums;
            while level.len() > 1 {
                let mut next = Vec::with_capacity(level.len() / 2);
                for pair in level.chunks(2) {
                    next.push(self.b.ins().iadd(pair[0], pair[1]));
                }
                level = next;
            }
            Some(level[0])
        };
        for (m, kc) in factored {
            let mut r_level: Vec<V> = (0..k).map(|lane| ind_maps[lane][&kc]).collect();
            while r_level.len() > 1 {
                let mut next = Vec::with_capacity(r_level.len() / 2);
                for pair in r_level.chunks(2) {
                    next.push(self.b.ins().iadd(pair[0], pair[1]));
                }
                r_level = next;
            }
            let prod = if m == 1 { r_level[0] } else { self.b.ins().imul_imm_s(r_level[0], m) };
            sk = Some(match sk {
                None => prod,
                Some(prev) => self.b.ins().iadd(prev, prod),
            });
        }
        let sk = sk.expect("mod_accum_kx has at least one term");
        let c = ma.modulus;
        let remk = if c & (c - 1) == 0 {
            self.b.ins().band_imm_s(sk, c - 1)
        } else {
            let q = self.udiv_const(sk, c);
            let back = self.b.ins().imul_imm_s(q, c);
            self.b.ins().isub(sk, back)
        };
        let tv = self.use_local(ma.acc)[0];
        let u = self.b.ins().iadd(tv, remk);
        let wrap = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThanOrEqual, u, c);
        let down = self.b.ins().iadd_imm_s(u, -c);
        let next_t = self.b.ins().select(wrap, down, u);
        self.def_local(ma.acc, &[next_t]);
        let vv = self.vars[var.0 as usize][0];
        self.b.def_var(vv, cs[k - 1]);
        let next_c = self.b.ins().iadd_imm_s(c0, k as i64);
        self.b.def_var(counter, next_c);
        for (rv, rk) in ind_next {
            self.b.def_var(rv, rk);
        }
        let rem_after = self.b.ins().isub(stop_val, next_c);
        let more_k = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem_after, k as i64);
        self.b.ins().brif(more_k, loopk, &[], tail_check, &[]);
    }

    // ---- Cranelift 128-bit F64X2 SIMD emitters (P0-4) ----

    fn pack_f64x2(&mut self, a: V, b: V) -> V {
        let v0 = self.b.ins().scalar_to_vector(types::F64X2, a);
        self.b.ins().insertlane(v0, b, 1)
    }

    fn eval_simd_int(&mut self, e: &Expr, var: LocalId, c_val: V) -> V {
        match &e.kind {
            ExprKind::I64(n) => self.b.ins().iconst(types::I64, *n),
            ExprKind::Local(l) if *l == var => c_val,
            ExprKind::Local(l) => self.use_local(*l)[0],
            ExprKind::Unary(UnOp::Neg, a) => {
                let x = self.eval_simd_int(a, var, c_val);
                self.b.ins().ineg(x)
            }
            ExprKind::Binary(BinOp::Add, a, b) => {
                let x = self.eval_simd_int(a, var, c_val);
                let y = self.eval_simd_int(b, var, c_val);
                self.b.ins().iadd(x, y)
            }
            ExprKind::Binary(BinOp::Sub, a, b) => {
                let x = self.eval_simd_int(a, var, c_val);
                let y = self.eval_simd_int(b, var, c_val);
                self.b.ins().isub(x, y)
            }
            ExprKind::Binary(BinOp::Mul, a, b) => {
                let x = self.eval_simd_int(a, var, c_val);
                let y = self.eval_simd_int(b, var, c_val);
                self.b.ins().imul(x, y)
            }
            ExprKind::Binary(BinOp::FloorDiv, a, b) => {
                let x = self.eval_simd_int(a, var, c_val);
                let ExprKind::I64(k) = b.kind else { unreachable!("verified simd int const") };
                if k & (k - 1) == 0 {
                    self.b.ins().sshr_imm_u(x, k.trailing_zeros() as i64)
                } else {
                    self.udiv_const(x, k)
                }
            }
            ExprKind::Binary(BinOp::Mod, a, b) => {
                let x = self.eval_simd_int(a, var, c_val);
                let ExprKind::I64(k) = b.kind else { unreachable!("verified simd int const") };
                if k & (k - 1) == 0 {
                    self.b.ins().band_imm_s(x, k - 1)
                } else {
                    let q = self.udiv_const(x, k);
                    let back = self.b.ins().imul_imm_s(q, k);
                    self.b.ins().isub(x, back)
                }
            }
            _ => unreachable!("verified simd int expr"),
        }
    }

    fn eval_vec_f64x2(
        &mut self,
        e: &Expr,
        var: LocalId,
        c0: V,
        c1: V,
        vec_env: &HashMap<LocalId, V>,
        list_ptrs: &HashMap<LocalId, V>,
        line: Line,
    ) -> V {
        match &e.kind {
            ExprKind::F64(k) => {
                let s = self.b.ins().f64const(*k);
                self.b.ins().splat(types::F64X2, s)
            }
            ExprKind::Local(l) => {
                if let Some(&v) = vec_env.get(l) {
                    v
                } else {
                    let s = self.use_local(*l)[0];
                    self.b.ins().splat(types::F64X2, s)
                }
            }
            ExprKind::Index(obj, idx) => {
                let ExprKind::Local(l) = obj.kind else { unreachable!("verified simd list") };
                debug_assert!(matches!(idx.kind, ExprKind::Local(iv) if iv == var));
                let p = list_ptrs[&l];
                let off = self.b.ins().ishl_imm_u(c0, 3);
                let addr = self.b.ins().iadd(p, off);
                self.b.ins().load(types::F64X2, MemFlagsData::trusted(), addr, LIST_DATA)
            }
            ExprKind::Unary(UnOp::IntToFloat, a) => {
                let i0 = self.eval_simd_int(a, var, c0);
                let i1 = self.eval_simd_int(a, var, c1);
                let f0 = self.b.ins().fcvt_from_sint(types::F64, i0);
                let f1 = self.b.ins().fcvt_from_sint(types::F64, i1);
                self.pack_f64x2(f0, f1)
            }
            ExprKind::Unary(op, a) => {
                let x = self.eval_vec_f64x2(a, var, c0, c1, vec_env, list_ptrs, line);
                match op {
                    UnOp::Neg => self.b.ins().fneg(x),
                    UnOp::Abs => self.b.ins().fabs(x),
                    UnOp::Floor => self.b.ins().floor(x),
                    UnOp::Ceil => self.b.ins().ceil(x),
                    UnOp::Sqrt => self.b.ins().sqrt(x),
                    _ => unreachable!("verified simd unary f64"),
                }
            }
            ExprKind::Binary(op, a, b) => {
                let x = self.eval_vec_f64x2(a, var, c0, c1, vec_env, list_ptrs, line);
                let y = self.eval_vec_f64x2(b, var, c0, c1, vec_env, list_ptrs, line);
                match op {
                    BinOp::Add => self.b.ins().fadd(x, y),
                    BinOp::Sub => self.b.ins().fsub(x, y),
                    BinOp::Mul => self.b.ins().fmul(x, y),
                    BinOp::Div => self.b.ins().fdiv(x, y),
                    _ => unreachable!("verified simd binary f64"),
                }
            }
            _ => unreachable!("verified simd f64 expr"),
        }
    }

    /// Emit a 2x-unrolled 2-wide (`4` lanes/step) + 2-wide `F64X2` float reduction loop
    /// covering `[counter, stop)` with bit-exact left-to-right horizontal accumulation,
    /// branching to `tail_check` for `0..1`.
    fn emit_float_reduce_2x(
        &mut self,
        fr: &crate::simd::FloatReduce2x,
        var: LocalId,
        counter: Variable,
        stop_val: V,
        tail_check: ir::Block,
        line: Line,
    ) {
        let check4 = self.b.create_block();
        let loop4 = self.b.create_block();
        let check2 = self.b.create_block();
        let loop2 = self.b.create_block();
        let after2 = self.b.create_block();
        let c_start = self.b.use_var(counter);
        let rem0 = self.b.ins().isub(stop_val, c_start);
        let has2 = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem0, 2);
        let mut list_ptrs: HashMap<LocalId, V> = HashMap::new();
        for &l in &fr.lists {
            let p = self.use_local(l)[0];
            list_ptrs.insert(l, p);
        }
        let acc_init = self.use_local(fr.acc)[0];
        self.b.ins().brif(has2, check4, &[], tail_check, &[]);

        self.b.switch_to_block(check4);
        let has4 = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem0, 4);
        self.b.ins().brif(has4, loop4, &[], loop2, &[]);

        // 4-lane main loop (two independent F64X2 vectors in flight to overlap vdivpd/vsqrtpd latency).
        self.b.switch_to_block(loop4);
        let c0 = self.b.use_var(counter);
        let c1 = self.b.ins().iadd_imm_s(c0, 1);
        let c2 = self.b.ins().iadd_imm_s(c0, 2);
        let c3 = self.b.ins().iadd_imm_s(c0, 3);
        let empty_env = HashMap::new();
        let v_a = self.eval_vec_f64x2(&fr.term, var, c0, c1, &empty_env, &list_ptrs, line);
        let v_b = self.eval_vec_f64x2(&fr.term, var, c2, c3, &empty_env, &list_ptrs, line);
        let t0 = self.b.ins().extractlane(v_a, 0);
        let t1 = self.b.ins().extractlane(v_a, 1);
        let t2 = self.b.ins().extractlane(v_b, 0);
        let t3 = self.b.ins().extractlane(v_b, 1);
        let cur = self.use_local(fr.acc)[0];
        let acc1 = if fr.is_sub { self.b.ins().fsub(cur, t0) } else { self.b.ins().fadd(cur, t0) };
        let acc2 = if fr.is_sub { self.b.ins().fsub(acc1, t1) } else { self.b.ins().fadd(acc1, t1) };
        let acc3 = if fr.is_sub { self.b.ins().fsub(acc2, t2) } else { self.b.ins().fadd(acc2, t2) };
        let acc4 = if fr.is_sub { self.b.ins().fsub(acc3, t3) } else { self.b.ins().fadd(acc3, t3) };
        self.def_local(fr.acc, &[acc4]);
        let vv = self.vars[var.0 as usize][0];
        self.b.def_var(vv, c3);
        let next_c4 = self.b.ins().iadd_imm_s(c0, 4);
        self.b.def_var(counter, next_c4);
        let rem_after4 = self.b.ins().isub(stop_val, next_c4);
        let more4 = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem_after4, 4);
        self.b.ins().brif(more4, loop4, &[], check2, &[]);

        self.b.switch_to_block(check2);
        let c_mid = self.b.use_var(counter);
        let rem_mid = self.b.ins().isub(stop_val, c_mid);
        let more2_mid = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem_mid, 2);
        self.b.ins().brif(more2_mid, loop2, &[], after2, &[]);

        self.b.switch_to_block(loop2);
        let c0 = self.b.use_var(counter);
        let c1 = self.b.ins().iadd_imm_s(c0, 1);
        let v_term = self.eval_vec_f64x2(&fr.term, var, c0, c1, &empty_env, &list_ptrs, line);
        let t0 = self.b.ins().extractlane(v_term, 0);
        let t1 = self.b.ins().extractlane(v_term, 1);
        let cur = self.use_local(fr.acc)[0];
        let acc1 = if fr.is_sub { self.b.ins().fsub(cur, t0) } else { self.b.ins().fadd(cur, t0) };
        let acc2 = if fr.is_sub { self.b.ins().fsub(acc1, t1) } else { self.b.ins().fadd(acc1, t1) };
        self.def_local(fr.acc, &[acc2]);
        self.b.def_var(vv, c1);
        let next_c = self.b.ins().iadd_imm_s(c0, 2);
        self.b.def_var(counter, next_c);
        let rem_after = self.b.ins().isub(stop_val, next_c);
        let more2 = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem_after, 2);
        self.b.ins().brif(more2, loop2, &[], after2, &[]);

        self.b.switch_to_block(after2);
        // Single exit finite check: only enters cold block on actual NaN/Inf.
        let acc_end = self.use_local(fr.acc)[0];
        let bad = self.is_nonfinite(acc_end);
        let cold = self.b.create_block();
        self.b.set_cold_block(cold);
        self.b.ins().brif(bad, cold, &[], tail_check, &[]);

        self.b.switch_to_block(cold);
        // NaN always traps `FloatRange`. For `Inf`, trap iff initial acc and all input list
        // elements in `[c_start, next_c)` were finite.
        let is_nan = self.b.ins().fcmp(FloatCC::Unordered, acc_end, acc_end);
        self.fail_if(is_nan, ErrorKind::FloatRange, line);
        let init_bad = self.is_nonfinite(acc_init);
        let mut any_in_bad = init_bad;
        if !fr.lists.is_empty() {
            let scan_var = self.b.declare_var(types::I64);
            let bad_var = self.b.declare_var(types::I8);
            self.b.def_var(scan_var, c_start);
            self.b.def_var(bad_var, any_in_bad);
            let scan_hdr = self.b.create_block();
            let scan_body = self.b.create_block();
            let scan_done = self.b.create_block();
            self.b.ins().jump(scan_hdr, &[]);
            self.b.switch_to_block(scan_hdr);
            let idx = self.b.use_var(scan_var);
            let end_c = self.b.use_var(counter);
            let more = self.b.ins().icmp(IntCC::SignedLessThan, idx, end_c);
            self.b.ins().brif(more, scan_body, &[], scan_done, &[]);
            self.b.switch_to_block(scan_body);
            let mut bcur = self.b.use_var(bad_var);
            for &l in &fr.lists {
                let p = list_ptrs[&l];
                let off = self.b.ins().ishl_imm_u(idx, 3);
                let addr = self.b.ins().iadd(p, off);
                let elem = self.b.ins().load(types::F64, MemFlagsData::trusted(), addr, LIST_DATA);
                let eb = self.is_nonfinite(elem);
                bcur = self.b.ins().bor(bcur, eb);
            }
            self.b.def_var(bad_var, bcur);
            let nxt = self.b.ins().iadd_imm_s(idx, 1);
            self.b.def_var(scan_var, nxt);
            self.b.ins().jump(scan_hdr, &[]);
            self.b.switch_to_block(scan_done);
            any_in_bad = self.b.use_var(bad_var);
        }
        let one = self.b.ins().iconst(types::I8, 1);
        let all_in_finite = self.b.ins().bxor(any_in_bad, one);
        self.fail_if(all_in_finite, ErrorKind::FloatRange, line);
        self.b.ins().jump(tail_check, &[]);
    }

    /// Emit 2-lane `F64X2` lockstep vectorization for an outer counted loop wrapping a bounded
    /// pure-float `while` loop (e.g. mandelbrot), processing `(x, x+1)` in parallel.
    fn emit_lockstep_while_2x(
        &mut self,
        lw: &crate::simd::LockstepWhile2x,
        var: LocalId,
        counter: Variable,
        stop_val: V,
        tail_check: ir::Block,
        line: Line,
    ) {
        let loop2 = self.b.create_block();
        let after2 = self.b.create_block();
        let c_start = self.b.use_var(counter);
        let rem0 = self.b.ins().isub(stop_val, c_start);
        let has2 = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem0, 2);
        // Check invariant float locals finite once before entering 2-wide loop.
        let mut inv_acc = self.b.ins().f64const(0.0);
        for &l in &lw.inv_floats {
            let v = self.use_local(l)[0];
            let d = self.b.ins().fsub(v, v);
            inv_acc = self.b.ins().fadd(inv_acc, d);
        }
        let inv_ok = self.b.ins().fcmp(FloatCC::Ordered, inv_acc, inv_acc);
        let can_run = self.b.ins().band(has2, inv_ok);

        // Also check any `Div` denominator in `pre_floats` is non-zero before dividing.
        let sticky_v = self.b.declare_var(types::F64X2);
        let z0 = self.b.ins().f64const(0.0);
        let z_vec = self.b.ins().splat(types::F64X2, z0);
        self.b.def_var(sticky_v, z_vec);
        let empty_lists = HashMap::new();

        // Pre-declare `F64X2` variables for each lane-local in `pre_floats`.
        let mut lane_vars: HashMap<LocalId, Variable> = HashMap::new();
        for &(l, _) in &lw.pre_floats {
            lane_vars.entry(l).or_insert_with(|| {
                let v = self.b.declare_var(types::F64X2);
                self.b.def_var(v, z_vec);
                v
            });
        }
        let k_iter = self.b.declare_var(types::I64);
        let k_lanes = self.b.declare_var(types::I64X2);
        let active_var = self.b.declare_var(types::I64X2);
        let last_pl_var = self.b.declare_var(types::F64X2);
        let i0_const = self.b.ins().iconst(types::I64, 0);
        let zero_i64x2 = self.b.ins().splat(types::I64X2, i0_const);
        self.b.def_var(k_iter, i0_const);
        self.b.def_var(k_lanes, zero_i64x2);
        self.b.def_var(active_var, zero_i64x2);
        self.b.def_var(last_pl_var, z_vec);

        self.b.ins().brif(can_run, loop2, &[], tail_check, &[]);

        self.b.switch_to_block(loop2);
        let c0 = self.b.use_var(counter);
        let c1 = self.b.ins().iadd_imm_s(c0, 1);

        // Check any division-by-zero in `pre_floats` before evaluating.
        let mut setup_env: HashMap<LocalId, V> = HashMap::new();
        for &(l, ref expr) in &lw.pre_floats {
            let v = self.eval_vec_f64x2_checked_div(expr, var, c0, c1, &setup_env, &empty_lists, line);
            setup_env.insert(l, v);
            self.b.def_var(lane_vars[&l], v);
        }
        let m1 = self.b.ins().iconst(types::I64, -1);
        let all_active = self.b.ins().splat(types::I64X2, m1);
        let z_i64 = self.b.ins().iconst(types::I64, 0);
        let z_i64x2 = self.b.ins().splat(types::I64X2, z_i64);
        let z_f64 = self.b.ins().f64const(0.0);
        let z_f64x2 = self.b.ins().splat(types::F64X2, z_f64);
        self.b.def_var(k_iter, z_i64);
        self.b.def_var(k_lanes, z_i64x2);
        self.b.def_var(active_var, all_active);
        self.b.def_var(last_pl_var, z_f64x2);

        let w_hdr = self.b.create_block();
        let w_body = self.b.create_block();
        let w_done = self.b.create_block();
        self.b.ins().jump(w_hdr, &[]);

        self.b.switch_to_block(w_hdr);
        let mut cur_env: HashMap<LocalId, V> = HashMap::new();
        for (&l, &vr) in &lane_vars {
            cur_env.insert(l, self.b.use_var(vr));
        }
        let pl = self.eval_vec_f64x2(&lw.pred_lhs, var, c0, c1, &cur_env, &empty_lists, line);
        let pr = self.eval_vec_f64x2(&lw.pred_rhs, var, c0, c1, &cur_env, &empty_lists, line);
        self.b.def_var(last_pl_var, pl);
        let cc = match lw.pred_cc {
            BinOp::Le => FloatCC::LessThanOrEqual,
            BinOp::Lt => FloatCC::LessThan,
            BinOp::Ge => FloatCC::GreaterThanOrEqual,
            BinOp::Gt => FloatCC::GreaterThan,
            _ => unreachable!("verified pred_cc"),
        };
        let cond_mask = self.b.ins().fcmp(cc, pl, pr);
        let prev_active = self.b.use_var(active_var);
        let active = self.b.ins().band(prev_active, cond_mask);
        self.b.def_var(active_var, active);
        let any = self.b.ins().vany_true(active);
        self.b.ins().brif(any, w_body, &[], w_done, &[]);

        self.b.switch_to_block(w_body);
        let active_f = self.b.ins().bitcast(types::F64X2, MemFlagsData::new(), active);
        let mut step_env = cur_env.clone();
        for &(l, ref expr) in &lw.body_floats {
            let new_v = self.eval_vec_f64x2(expr, var, c0, c1, &step_env, &empty_lists, line);
            step_env.insert(l, new_v);
        }
        for (&l, &vr) in &lane_vars {
            if let Some(&new_v) = step_env.get(&l) {
                let old_v = cur_env[&l];
                let masked = self.b.ins().bitselect(active_f, new_v, old_v);
                self.b.def_var(vr, masked);
            }
        }
        // True lane is `-1` in `active`: `k_lanes - active` adds +1 to active lanes, +0 to inactive!
        let kl = self.b.use_var(k_lanes);
        let kl_next = self.b.ins().isub(kl, active);
        self.b.def_var(k_lanes, kl_next);
        let ki = self.b.use_var(k_iter);
        let ki_next = self.b.ins().iadd_imm_s(ki, 1);
        self.b.def_var(k_iter, ki_next);
        let more_k = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, ki_next, lw.max_k);
        self.b.ins().brif(more_k, w_hdr, &[], w_done, &[]);

        self.b.switch_to_block(w_done);
        // Fold final lane float state + exit predicate value into sticky `F64X2` (0 ops inside `while`!).
        let mut sv = self.b.use_var(sticky_v);
        let lpl = self.b.use_var(last_pl_var);
        let d_pl = self.b.ins().fsub(lpl, lpl);
        sv = self.b.ins().fadd(sv, d_pl);
        for &vr in lane_vars.values() {
            let fv = self.b.use_var(vr);
            let d = self.b.ins().fsub(fv, fv);
            sv = self.b.ins().fadd(sv, d);
        }
        self.b.def_var(sticky_v, sv);

        let kl_end = self.b.use_var(k_lanes);
        let k0 = self.b.ins().extractlane(kl_end, 0);
        let k1 = self.b.ins().extractlane(kl_end, 1);
        if let Some(acc_l) = lw.post_inc {
            let hit0 = self.b.ins().icmp_imm_s(IntCC::Equal, k0, lw.max_k);
            let hit1 = self.b.ins().icmp_imm_s(IntCC::Equal, k1, lw.max_k);
            let h0 = self.b.ins().uextend(types::I64, hit0);
            let h1 = self.b.ins().uextend(types::I64, hit1);
            let delta = self.b.ins().iadd(h0, h1);
            let cur_acc = self.use_local(acc_l)[0];
            let (next_acc, of) = self.b.ins().sadd_overflow(cur_acc, delta);
            self.fail_if(of, ErrorKind::IntOverflow, line);
            self.def_local(acc_l, &[next_acc]);
        }
        // Keep last-iteration locals synchronized (lane 1 = `c1`).
        self.def_local(lw.k_local, &[k1]);
        for (&l, &vr) in &lane_vars {
            let fv = self.b.use_var(vr);
            let s1 = self.b.ins().extractlane(fv, 1);
            self.def_local(l, &[s1]);
        }
        let vv = self.vars[var.0 as usize][0];
        self.b.def_var(vv, c1);
        let next_c = self.b.ins().iadd_imm_s(c0, 2);
        self.b.def_var(counter, next_c);
        let rem_after = self.b.ins().isub(stop_val, next_c);
        let more2 = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, rem_after, 2);
        self.b.ins().brif(more2, loop2, &[], after2, &[]);

        self.b.switch_to_block(after2);
        let sv_end = self.b.use_var(sticky_v);
        let s0 = self.b.ins().extractlane(sv_end, 0);
        let s1 = self.b.ins().extractlane(sv_end, 1);
        let s_sum = self.b.ins().fadd(s0, s1);
        let bad = self.b.ins().fcmp(FloatCC::Unordered, s_sum, s_sum);
        self.fail_if(bad, ErrorKind::FloatRange, line);
        self.b.ins().jump(tail_check, &[]);
    }

    fn eval_vec_f64x2_checked_div(
        &mut self,
        e: &Expr,
        var: LocalId,
        c0: V,
        c1: V,
        vec_env: &HashMap<LocalId, V>,
        list_ptrs: &HashMap<LocalId, V>,
        line: Line,
    ) -> V {
        if let ExprKind::Binary(BinOp::Div, a, b) = &e.kind {
            let x = self.eval_vec_f64x2_checked_div(a, var, c0, c1, vec_env, list_ptrs, line);
            let y = self.eval_vec_f64x2_checked_div(b, var, c0, c1, vec_env, list_ptrs, line);
            if !self.is_proven_nonzero_float(b) {
                let z0 = self.b.ins().f64const(0.0);
                let z = self.b.ins().splat(types::F64X2, z0);
                let eq = self.b.ins().fcmp(FloatCC::Equal, y, z);
                let any0 = self.b.ins().vany_true(eq);
                self.fail_if(any0, ErrorKind::DivByZero, line);
            }
            return self.b.ins().fdiv(x, y);
        }
        match &e.kind {
            ExprKind::Binary(op, a, b) => {
                let x = self.eval_vec_f64x2_checked_div(a, var, c0, c1, vec_env, list_ptrs, line);
                let y = self.eval_vec_f64x2_checked_div(b, var, c0, c1, vec_env, list_ptrs, line);
                match op {
                    BinOp::Add => self.b.ins().fadd(x, y),
                    BinOp::Sub => self.b.ins().fsub(x, y),
                    BinOp::Mul => self.b.ins().fmul(x, y),
                    _ => unreachable!("verified setup op"),
                }
            }
            _ => self.eval_vec_f64x2(e, var, c0, c1, vec_env, list_ptrs, line),
        }
    }

    fn eval_pair_f64x2(
        &mut self,
        e: &Expr,
        i_var: LocalId,
        j_var: LocalId,
        p0: (i64, i64),
        p1: (i64, i64),
        vec_env: &HashMap<LocalId, V>,
        line: Line,
    ) -> V {
        match &e.kind {
            ExprKind::F64(k) => {
                let s = self.b.ins().f64const(*k);
                self.b.ins().splat(types::F64X2, s)
            }
            ExprKind::Local(l) => {
                if let Some(&v) = vec_env.get(l) {
                    v
                } else {
                    let s = self.use_local(*l)[0];
                    self.b.ins().splat(types::F64X2, s)
                }
            }
            ExprKind::Index(obj, idx) => {
                let ExprKind::Local(l) = obj.kind else { unreachable!("verified pair list") };
                let ExprKind::Local(iv) = idx.kind else { unreachable!("verified pair idx") };
                let (_, vars) = self.promoted_lists.get(&l).cloned().expect("promoted");
                let (k0, k1) = if iv == i_var { (p0.0 as usize, p1.0 as usize) } else {
                    debug_assert_eq!(iv, j_var);
                    (p0.1 as usize, p1.1 as usize)
                };
                let v0 = self.b.use_var(vars[k0]);
                let v1 = self.b.use_var(vars[k1]);
                self.pack_f64x2(v0, v1)
            }
            ExprKind::Unary(op, a) => {
                let x = self.eval_pair_f64x2(a, i_var, j_var, p0, p1, vec_env, line);
                match op {
                    UnOp::Neg => self.b.ins().fneg(x),
                    UnOp::Abs => self.b.ins().fabs(x),
                    UnOp::Sqrt => self.b.ins().sqrt(x),
                    _ => unreachable!("verified pair unary"),
                }
            }
            ExprKind::Binary(op, a, b) => {
                let x = self.eval_pair_f64x2(a, i_var, j_var, p0, p1, vec_env, line);
                let y = self.eval_pair_f64x2(b, i_var, j_var, p0, p1, vec_env, line);
                match op {
                    BinOp::Add => self.b.ins().fadd(x, y),
                    BinOp::Sub => self.b.ins().fsub(x, y),
                    BinOp::Mul => self.b.ins().fmul(x, y),
                    BinOp::Div => {
                        if !self.is_proven_nonzero_float(b) {
                            let z0 = self.b.ins().f64const(0.0);
                            let z = self.b.ins().splat(types::F64X2, z0);
                            let eq = self.b.ins().fcmp(FloatCC::Equal, y, z);
                            let any0 = self.b.ins().vany_true(eq);
                            self.fail_if(any0, ErrorKind::DivByZero, line);
                        }
                        self.b.ins().fdiv(x, y)
                    }
                    _ => unreachable!("verified pair binop"),
                }
            }
            _ => unreachable!("verified pair expr"),
        }
    }

    /// Emit 2-pair `F64X2` vectorized unrolling for a small triangular pair loop (`nbody`).
    fn emit_pairwise_2x(&mut self, pb: &crate::simd::PairwiseBody2x, line: Line) {
        let vi = self.vars[pb.i_var.0 as usize][0];
        let vj = self.vars[pb.j_var.0 as usize][0];
        let prev_i = self.const_locals.remove(&pb.i_var);
        let prev_j = self.const_locals.remove(&pb.j_var);

        let mut idx = 0;
        while idx + 1 < pb.pairs.len() {
            let p0 = pb.pairs[idx];
            let p1 = pb.pairs[idx + 1];
            let mut vec_env: HashMap<LocalId, V> = HashMap::new();
            for &(l, ref expr) in &pb.compute_stmts {
                let v = self.eval_pair_f64x2(expr, pb.i_var, pb.j_var, p0, p1, &vec_env, line);
                vec_env.insert(l, v);
            }
            // Fold finite checks for the vectorized compute results into sticky (in SIMD) or check directly.
            if let Some(sticky) = self.loop_finite_sticky {
                let mut v_acc: Option<V> = None;
                for &(l, _) in &pb.compute_stmts {
                    let v = vec_env[&l];
                    let dv = self.b.ins().fsub(v, v);
                    v_acc = Some(match v_acc {
                        None => dv,
                        Some(prev) => self.b.ins().fadd(prev, dv),
                    });
                }
                if let Some(va) = v_acc {
                    let s0 = self.b.ins().extractlane(va, 0);
                    let s1 = self.b.ins().extractlane(va, 1);
                    let cur = self.b.use_var(sticky);
                    let n1 = self.b.ins().fadd(cur, s0);
                    let n2 = self.b.ins().fadd(n1, s1);
                    self.b.def_var(sticky, n2);
                }
            } else {
                for &(l, _) in &pb.compute_stmts {
                    let v = vec_env[&l];
                    let s0 = self.b.ins().extractlane(v, 0);
                    let s1 = self.b.ins().extractlane(v, 1);
                    let b0 = self.is_nonfinite(s0);
                    let b1 = self.is_nonfinite(s1);
                    let bad = self.b.ins().bor(b0, b1);
                    self.fail_if(bad, ErrorKind::FloatRange, line);
                }
            }
            // Apply updates for pair 0, then pair 1, in exact original order.
            for (lane, &(ki, kj)) in [p0, p1].iter().enumerate() {
                for &(l, _) in &pb.compute_stmts {
                    let s = self.b.ins().extractlane(vec_env[&l], lane as u8);
                    self.def_local(l, &[s]);
                }
                let kiv = self.b.ins().iconst(types::I64, ki);
                let kjv = self.b.ins().iconst(types::I64, kj);
                self.b.def_var(vi, kiv);
                self.b.def_var(vj, kjv);
                self.const_locals.insert(pb.i_var, ki);
                self.const_locals.insert(pb.j_var, kj);
                self.block(&pb.update_stmts);
            }
            idx += 2;
        }
        // Odd tail pair (if any): scalar execution.
        if idx < pb.pairs.len() {
            let (ki, kj) = pb.pairs[idx];
            let kiv = self.b.ins().iconst(types::I64, ki);
            let kjv = self.b.ins().iconst(types::I64, kj);
            self.b.def_var(vi, kiv);
            self.b.def_var(vj, kjv);
            self.const_locals.insert(pb.i_var, ki);
            self.const_locals.insert(pb.j_var, kj);
            for &(l, ref expr) in &pb.compute_stmts {
                let s = self.scalar(expr);
                self.def_local(l, &[s]);
            }
            self.block(&pb.update_stmts);
        }

        match prev_i {
            Some(old) => { self.const_locals.insert(pb.i_var, old); }
            None => { self.const_locals.remove(&pb.i_var); }
        }
        match prev_j {
            Some(old) => { self.const_locals.insert(pb.j_var, old); }
            None => { self.const_locals.remove(&pb.j_var); }
        }
    }

    fn for_range(&mut self, var: LocalId, start: &Expr, end: &Expr, step: Option<&Expr>, body: &[Stmt], line: Line) {
        // Loop unswitching: hoist a loop-invariant `if bool_local:` out of counted loops
        // (e.g. `if transpose:` in spectral-norm), enabling clean inner loops and SIMD.
        if !self.tiered
            && !self.osr
            && self.opt_level != OptLevel::None
            && self.version_depth < 2
            && stmt_count(body) <= 32
        {
            if let Some(cond_l) = crate::opt::find_unswitch_cond(self.f, body) {
                let cv = self.use_local(cond_l)[0];
                let t_body = crate::opt::specialize_bool_cond(body, cond_l, true);
                let f_body = crate::opt::specialize_bool_cond(body, cond_l, false);
                self.integer_facts.alias_loop_entry(body, &t_body);
                self.integer_facts.alias_loop_entry(body, &f_body);
                let tb = self.b.create_block();
                let fb = self.b.create_block();
                let merge = self.b.create_block();
                self.b.ins().brif(cv, tb, &[], fb, &[]);
                self.version_depth += 1;
                self.b.switch_to_block(tb);
                self.for_range(var, start, end, step, &t_body, line);
                self.b.ins().jump(merge, &[]);
                self.b.switch_to_block(fb);
                self.for_range(var, start, end, step, &f_body, line);
                self.b.ins().jump(merge, &[]);
                self.version_depth -= 1;
                self.b.switch_to_block(merge);
                return;
            }
        }
        // Hoist finite checks out of pure scalar/promoted-list float `for` loops (e.g. nbody).
        if !self.tiered
            && !self.osr
            && self.opt_level != OptLevel::None
            && self.loop_finite_sticky.is_none()
            && self.const_locals.is_empty()
            && is_pure_scalar_float_loop(self.m, self.f, None, body, &self.promoted_lists)
        {
            let bad_in = self.loop_inputs_nonfinite(None, body);
            let fast_blk = self.b.create_block();
            let slow_blk = self.b.create_block();
            let done_blk = self.b.create_block();
            self.b.set_cold_block(slow_blk);
            self.b.ins().brif(bad_in, slow_blk, &[], fast_blk, &[]);

            self.b.switch_to_block(fast_blk);
            let sticky = self.b.declare_var(types::F64);
            let z = self.b.ins().f64const(0.0);
            self.b.def_var(sticky, z);
            self.loop_finite_sticky = Some(sticky);
            self.for_range_inner(var, start, end, step, body, line);
            self.loop_finite_sticky = None;
            let sv = self.b.use_var(sticky);
            let bad = self.b.ins().fcmp(FloatCC::Unordered, sv, sv);
            self.fail_if(bad, ErrorKind::FloatRange, line);
            self.b.ins().jump(done_blk, &[]);

            self.b.switch_to_block(slow_blk);
            self.for_range_inner(var, start, end, step, body, line);
            self.b.ins().jump(done_blk, &[]);

            self.b.switch_to_block(done_blk);
            return;
        }
        self.for_range_inner(var, start, end, step, body, line);
    }

    fn for_range_inner(&mut self, var: LocalId, start: &Expr, end: &Expr, step: Option<&Expr>, body: &[Stmt], line: Line) {
        let const_step = match step {
            None => Some(1),
            Some(Expr { kind: ExprKind::I64(k), .. }) if *k != 0 => Some(*k),
            _ => None,
        };
        // Full unroll / pairwise F64X2 SIMD of tiny constant-trip unit-step loops (e.g. nbody):
        // exposes constant array indices so promoted scalar lists stay 100% in registers.
        if !self.tiered
            && !self.osr
            && !self.fuel_checks
            && self.opt_level != OptLevel::None
            && const_step == Some(1)
            && !writes_local(body, var)
            && !has_break_or_continue(body)
            && stmt_count(body) <= 24
        {
            if let (Some(s), Some(e)) = (self.const_eval_i64(start), self.const_eval_i64(end)) {
                if let Some(trips) = e.checked_sub(s) {
                    if (0..=16).contains(&trips) {
                        let promoted_f64: HashSet<LocalId> = self.promoted_lists.iter()
                            .filter_map(|(&l, (t, _))| (*t == Ty::F64).then_some(l))
                            .collect();
                        if !promoted_f64.is_empty() {
                            if let Some(pb) = crate::simd::match_pairwise_2x(
                                self.m, self.f, var, s, e, body, &promoted_f64,
                            ) {
                                self.emit_pairwise_2x(&pb, line);
                                return;
                            }
                        }
                        let vv = self.vars[var.0 as usize][0];
                        let prev_const = self.const_locals.remove(&var);
                        for k in s..e {
                            let kv = self.b.ins().iconst(types::I64, k);
                            self.b.def_var(vv, kv);
                            self.const_locals.insert(var, k);
                            self.block(body);
                        }
                        match prev_const {
                            Some(old) => { self.const_locals.insert(var, old); }
                            None => { self.const_locals.remove(&var); }
                        }
                        return;
                    }
                }
            }
        }
        let proof = if matches!(self.resolve(start).kind, ExprKind::I64(0))
            && step.map_or(true, |e| matches!(self.resolve(e).kind, ExprKind::I64(1))) {
            match &self.resolve(end).kind {
                ExprKind::Len(list) => match self.resolve(list).kind {
                    ExprKind::Local(list) if !writes_local(body, list) && !writes_local(body, var) => Some((list, var)),
                    _ => None,
                },
                _ => None,
            }
        } else { None };
        let sv = self.scalar(start);
        let ev = self.scalar(end);
        let stv = match step {
            None => self.b.ins().iconst(types::I64, 1),
            Some(e) => self.scalar(e),
        };
        if const_step.is_none() {
            let z = self.b.ins().icmp_imm_s(IntCC::Equal, stv, 0);
            self.fail_if(z, ErrorKind::StepZero, line);
        }
        // A literal bound or step stays an immediate: the OSR snapshot variables would
        // otherwise hold it in a register for the whole loop.
        let const_end = match self.resolve(end).kind { ExprKind::I64(k) => Some(k), _ => None };
        let counter = self.b.declare_var(types::I64);
        self.b.def_var(counter, sv);
        let bound = self.b.declare_var(types::I64);
        self.b.def_var(bound, ev);
        let stride = self.b.declare_var(types::I64);
        self.b.def_var(stride, stv);
        // Remainders `(var * k) % c` of the body become loop-carried registers: start at 0,
        // and each step adds `k % c` and subtracts `c` once when the sum reaches it.
        let zero_start = matches!(self.resolve(start).kind, ExprKind::I64(0));
        let inductions_start = self.inductions.len();
        if zero_start && const_step == Some(1) && !writes_local(body, var) {
            let mut found: Vec<(i64, i64)> = Vec::new();
            for s in body {
                any_stmt_expr(s, &mut |e| {
                    if let Some(kc) = induction_mod(e, var) {
                        if !found.contains(&kc) { found.push(kc); }
                    }
                    false
                });
            }
            for (k, c) in found {
                let r = self.b.declare_var(types::I64);
                let zero = self.b.ins().iconst(types::I64, 0);
                self.b.def_var(r, zero);
                self.inductions.push(Induction { var, counter, k, c, r });
            }
        }
        let pushed_state = self.osr;
        if pushed_state {
            let state_start = self.loop_state.len();
            self.loop_state.extend([counter, bound, stride]);
            self.active_state.extend(state_start..state_start + 3);
        }
        let exit = self.b.create_block();
        let hoisted = self.enter_lists(None, body, line);
        let nonneg = const_step.is_some_and(|k| k > 0) && self.is_nonneg(start) && !writes_local(body, var);

        // Loop versioning: guard `ev <= safe_hi`, `ev <= len(xs)` for indexed hoisted lists,
        // and `call_depth < max_depth` (for pure-leaf IR inlining). The fast copy runs with
        // narrowed interval facts and proven bounds (and optional 4x modular accumulation);
        // the slow copy preserves full generic checks and any OSR resume site.
        let mut versioned = false;
        if !self.tiered
            && self.opt_level != OptLevel::None
            && self.version_depth < 3
            && zero_start
            && const_step == Some(1)
            && !writes_local(body, var)
        {
            let inlined_body = if !self.fuel_checks {
                crate::opt::inline_pure_in_body(self.m, self.fidx, body, self.entry_guard_ids)
            } else {
                None
            };
            let fast_body_ref: &[Stmt] = inlined_body.as_deref().unwrap_or(body);
            let base_unsafe = crate::opt::count_unsafe_int_ops(self.m, self.f, body, &self.integer_facts);
            let mut best_arith: Option<(i64, Facts, usize)> = None;
            let want_arith = base_unsafe > 0 || inlined_body.is_some();
            if want_arith {
                let candidates: &[i64] = if let Some(k) = const_end.filter(|&k| k > 0) {
                    &[k]
                } else {
                    &[1_000_000_000, 1_500_000_000, 1_000_000, 30_000]
                };
                for &b_hi in candidates {
                    if let Some(spec) = self.integer_facts.specialize_loop_body(
                        self.m,
                        self.f,
                        var,
                        Range { lo: 0, hi: b_hi - 1 },
                        body,
                        fast_body_ref,
                    ) {
                        let u = crate::opt::count_unsafe_int_ops(self.m, self.f, fast_body_ref, &spec);
                        let better = match &best_arith {
                            None => u < base_unsafe || inlined_body.is_some(),
                            Some((_, _, prev_u)) => u < *prev_u,
                        };
                        if better {
                            best_arith = Some((b_hi, spec, u));
                        }
                    }
                }
            }
            let hoisted_set: HashSet<LocalId> = self.list_facts.keys().copied().collect();
            let mut cur_proofs = self.range_proofs.clone();
            if let Some(p) = proof { cur_proofs.push(p); }
            let extra_lists = crate::opt::indexed_hoisted_lists(
                fast_body_ref,
                var,
                &hoisted_set,
                &cur_proofs,
                &self.integer_facts,
            );
            let (plus1_lists, rev_lists) = crate::opt::extra_affine_hoisted_lists(
                self.f,
                fast_body_ref,
                var,
                &hoisted_set,
            );
            let check_facts = best_arith.as_ref().map(|(_, f, _)| f).unwrap_or(&self.integer_facts);
            let vr_fast = best_arith
                .as_ref()
                .map(|(hi, _, _)| Range { lo: 0, hi: hi - 1 })
                .or_else(|| const_end.filter(|&k| k > 0).map(|k| Range { lo: 0, hi: k - 1 }))
                .unwrap_or(Range { lo: 0, hi: i64::MAX });
            let modk_cand = if is_strip_mineable(fast_body_ref) {
                crate::opt::match_mod_accum_kx(self.f, var, vr_fast, fast_body_ref, check_facts, &self.local_accesses)
            } else {
                None
            };
            let proven_for_var: HashSet<LocalId> = cur_proofs
                .iter()
                .filter_map(|&(l, v)| (v == var).then_some(l))
                .chain(extra_lists.iter().copied())
                .collect();
            let fr2_cand = if modk_cand.is_none() && is_strip_mineable(fast_body_ref) {
                crate::simd::match_float_reduce_2x(
                    self.m, self.f, var, vr_fast, fast_body_ref, check_facts, &self.local_accesses, &proven_for_var,
                )
            } else {
                None
            };
            let lw2_cand = if modk_cand.is_none() && fr2_cand.is_none() && !self.fuel_checks {
                crate::simd::match_lockstep_while_2x(self.m, self.f, var, fast_body_ref)
            } else {
                None
            };
            if best_arith.is_some()
                || !extra_lists.is_empty()
                || !plus1_lists.is_empty()
                || !rev_lists.is_empty()
                || inlined_body.is_some()
                || modk_cand.is_some()
                || fr2_cand.is_some()
                || lw2_cand.is_some()
            {
                versioned = true;
                let version_check = self.b.create_block();
                let fast_blk = self.b.create_block();
                let slow_blk = self.b.create_block();
                self.b.set_cold_block(slow_blk);
                self.b.ins().jump(version_check, &[]);

                // Version guard block: reads `bound` (which is restored by OSR) so OSR resume
                // from `slow_blk` can also test the guard and enter `fast_blk`!
                self.b.switch_to_block(version_check);
                let ev_cur = match const_end {
                    Some(k) => self.b.ins().iconst(types::I64, k),
                    None => self.b.use_var(bound),
                };
                let mut ok = self.b.ins().iconst(types::I8, 1);
                if let Some((b_hi, _, _)) = &best_arith {
                    if const_end.is_none_or(|k| k > *b_hi) {
                        let le = self.b.ins().icmp_imm_s(IntCC::SignedLessThanOrEqual, ev_cur, *b_hi);
                        ok = self.b.ins().band(ok, le);
                    }
                }
                for &l in &extra_lists {
                    let lv = self.b.use_var(self.list_facts[&l].len);
                    let le = self.b.ins().icmp(IntCC::SignedLessThanOrEqual, ev_cur, lv);
                    ok = self.b.ins().band(ok, le);
                }
                for &l in &plus1_lists {
                    let lv = self.b.use_var(self.list_facts[&l].len);
                    let lt = self.b.ins().icmp(IntCC::SignedLessThan, ev_cur, lv);
                    ok = self.b.ins().band(ok, lt);
                }
                for &(l, k) in &rev_lists {
                    let lv = self.b.use_var(self.list_facts[&l].len);
                    let kv = self.use_local(k)[0];
                    let k_in = self.b.ins().icmp(IntCC::UnsignedLessThan, kv, lv);
                    let k1 = self.b.ins().iadd_imm_s(kv, 1);
                    let ev_ok = self.b.ins().icmp(IntCC::SignedLessThanOrEqual, ev_cur, k1);
                    ok = self.b.ins().band(ok, k_in);
                    ok = self.b.ins().band(ok, ev_ok);
                }
                if inlined_body.is_some() {
                    if let (Some(max), Some(d1)) = (self.max_depth, self.call_depth) {
                        let d_ok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, d1, max as i64);
                        ok = self.b.ins().band(ok, d_ok);
                    }
                }
                if let Some(ma) = &modk_cand {
                    let acc_v = self.use_local(ma.acc)[0];
                    let in_mod = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, acc_v, ma.modulus);
                    ok = self.b.ins().band(ok, in_mod);
                }
                self.b.ins().brif(ok, fast_blk, &[], slow_blk, &[]);

                // Fast version: disable OSR so resume_sites stay 1-to-1 with cold tier on slow_blk.
                self.b.switch_to_block(fast_blk);
                let saved_osr = self.osr;
                self.osr = false;
                self.version_depth += 1;
                let saved_facts = best_arith.map(|(_, spec, _)| std::mem::replace(&mut self.integer_facts, spec));
                for &l in &extra_lists {
                    self.range_proofs.push((l, var));
                }
                for &l in &plus1_lists {
                    self.plus1_proofs.push((l, var));
                }
                for &(l, k) in &rev_lists {
                    self.rev_proofs.push((l, k, var));
                }
                self.lower_for_range_body(
                    var, zero_start, ev_cur, counter, bound, stride, const_step, const_end,
                    proof, nonneg, inductions_start, fast_body_ref, line, exit,
                    modk_cand.as_ref(), fr2_cand.as_ref(), lw2_cand.as_ref(), None,
                );
                for _ in &rev_lists {
                    self.rev_proofs.pop();
                }
                for _ in &plus1_lists {
                    self.plus1_proofs.pop();
                }
                for _ in &extra_lists {
                    self.range_proofs.pop();
                }
                if let Some(old_facts) = saved_facts {
                    self.integer_facts = old_facts;
                }
                self.version_depth -= 1;
                self.osr = saved_osr;

                // Generic fallback version (retains OSR resume_site and all runtime checks).
                // Route OSR resume through `version_check` when all checked values are OSR-restored.
                let osr_target = (extra_lists.is_empty()
                    && plus1_lists.is_empty()
                    && rev_lists.is_empty()
                    && inlined_body.is_none())
                .then_some(version_check);
                self.b.switch_to_block(slow_blk);
                self.lower_for_range_body(
                    var, zero_start, ev_cur, counter, bound, stride, const_step, const_end,
                    proof, nonneg, inductions_start, body, line, exit, None, None, None, osr_target,
                );
            }
        }
        if !versioned {
            let (modk_cand, fr2_cand, lw2_cand) = if !self.tiered
                && !self.osr
                && self.opt_level != OptLevel::None
                && zero_start
                && const_step == Some(1)
                && !writes_local(body, var)
            {
                let vr = const_end.filter(|&k| k > 0).map(|k| Range { lo: 0, hi: k - 1 }).unwrap_or(Range { lo: 0, hi: i64::MAX });
                let mk = if is_strip_mineable(body) {
                    crate::opt::match_mod_accum_kx(self.f, var, vr, body, &self.integer_facts, &self.local_accesses)
                } else {
                    None
                };
                let proven_for_var: HashSet<LocalId> = self.range_proofs
                    .iter()
                    .chain(proof.iter())
                    .filter_map(|&(l, v)| (v == var).then_some(l))
                    .collect();
                let fr2 = if mk.is_none() && is_strip_mineable(body) {
                    crate::simd::match_float_reduce_2x(
                        self.m, self.f, var, vr, body, &self.integer_facts, &self.local_accesses, &proven_for_var,
                    )
                } else {
                    None
                };
                let lw2 = if mk.is_none() && fr2.is_none() && !self.fuel_checks {
                    crate::simd::match_lockstep_while_2x(self.m, self.f, var, body)
                } else {
                    None
                };
                (mk, fr2, lw2)
            } else {
                (None, None, None)
            };
            self.lower_for_range_body(
                var, zero_start, ev, counter, bound, stride, const_step, const_end,
                proof, nonneg, inductions_start, body, line, exit,
                modk_cand.as_ref(), fr2_cand.as_ref(), lw2_cand.as_ref(), None,
            );
        }
        self.inductions.truncate(inductions_start);
        self.b.switch_to_block(exit);
        self.leave_lists(hoisted);
        if pushed_state {
            self.active_state.truncate(self.active_state.len() - 3);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn lower_for_range_body(
        &mut self,
        var: LocalId,
        zero_start: bool,
        ev: V,
        counter: Variable,
        bound: Variable,
        stride: Variable,
        const_step: Option<i64>,
        const_end: Option<i64>,
        proof: Option<(LocalId, LocalId)>,
        nonneg: bool,
        inductions_start: usize,
        body: &[Stmt],
        line: Line,
        exit: ir::Block,
        modk: Option<&crate::opt::ModAccumKx>,
        fr2: Option<&crate::simd::FloatReduce2x>,
        lw2: Option<&crate::simd::LockstepWhile2x>,
        osr_target: Option<ir::Block>,
    ) {
        let header = self.b.create_block();
        let bb = self.b.create_block();
        let latch = self.b.create_block();

        // Guarded closed-form affine reduction (`total += a * i + b`) for unmetered loops:
        // skips iterations `0..n-1` in O(1) and jumps straight into `bb` for the final iteration.
        let affine_shortcut = if !self.fuel_checks
            && !self.tiered
            && self.opt_level != OptLevel::None
            && zero_start
            && const_step == Some(1)
            && !writes_local(body, var)
        {
            crate::opt::match_affine(self.m, self.f, var, body, &self.integer_facts)
        } else {
            None
        };
        if let Some(aff) = affine_shortcut {
            let init = self.use_local(aff.local)[0];
            let c0 = self.b.use_var(counter);
            let at_zero = self.b.ins().icmp_imm_s(IntCC::Equal, c0, 0);
            let pos = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, ev, 0);
            let n_ok = self.b.ins().icmp_imm_s(IntCC::SignedLessThanOrEqual, ev, aff.max_n);
            let i_lo = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThanOrEqual, init, 0);
            let i_hi = self.b.ins().icmp_imm_s(IntCC::SignedLessThanOrEqual, init, aff.max_init);
            let ok1 = self.b.ins().band(pos, n_ok);
            let ok2 = self.b.ins().band(i_lo, i_hi);
            let ok3 = self.b.ins().band(ok1, ok2);
            let fast = self.b.ins().band(at_zero, ok3);
            let aff_blk = self.b.create_block();
            self.b.ins().brif(fast, aff_blk, &[], header, &[]);
            self.b.switch_to_block(aff_blk);
            let last = self.b.ins().iadd_imm_s(ev, -1);
            let prev = self.b.ins().iadd_imm_s(ev, -2);
            let prod = self.b.ins().imul(last, prev);
            let tri = self.b.ins().sshr_imm_u(prod, 1);
            let term_a = self.b.ins().imul_imm_s(tri, aff.a);
            let term_b = self.b.ins().imul_imm_s(last, aff.b);
            let delta = self.b.ins().iadd(term_a, term_b);
            let sum_before = self.b.ins().iadd(init, delta);
            self.def_local(aff.local, &[sum_before]);
            self.b.def_var(counter, last);
            self.b.ins().jump(bb, &[]);
        } else {
            self.b.ins().jump(header, &[]);
        }

        let strip_mine = self.fuel.is_some()
            && !self.tiered
            && !self.osr
            && const_step == Some(1)
            && self.strip_fuel.is_none()
            && is_strip_mineable(body);
        if strip_mine {
            let fuel_var = self.fuel.unwrap();
            let chunk_setup = self.b.create_block();
            let chunk_exit = self.b.create_block();
            let refill = self.b.create_block();
            self.b.set_cold_block(refill);
            let chunk_cont = self.b.create_block();
            let break_exit = self.b.create_block();
            self.b.set_cold_block(break_exit);
            let c0_var = self.b.declare_var(types::I64);
            let f0_var = self.b.declare_var(types::I64);
            let stop_var = self.b.declare_var(types::I64);

            self.b.switch_to_block(header);
            let zero = self.b.ins().iconst(types::I64, 0);
            self.b.def_var(c0_var, zero);
            self.b.def_var(f0_var, zero);
            self.b.def_var(stop_var, zero);
            let cond = self.range_cond(counter, bound, stride, const_step, const_end);
            self.b.ins().brif(cond, chunk_setup, &[], exit, &[]);

            self.b.switch_to_block(chunk_setup);
            let c = self.b.use_var(counter);
            let ev_cur = match const_end {
                Some(k) => self.b.ins().iconst(types::I64, k),
                None => self.b.use_var(bound),
            };
            let f0 = self.b.use_var(fuel_var);
            let rem_u = self.b.ins().isub(ev_cur, c);
            let f0_pos = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, f0, 0);
            let one = self.b.ins().iconst(types::I64, 1);
            let budget = self.b.ins().select(f0_pos, f0, one);
            let use_rem = self.b.ins().icmp(IntCC::UnsignedLessThan, rem_u, budget);
            let chunk = self.b.ins().select(use_rem, rem_u, budget);
            let stop_val = self.b.ins().iadd(c, chunk);
            self.b.def_var(c0_var, c);
            self.b.def_var(f0_var, f0);
            self.b.def_var(stop_var, stop_val);
            if let Some(ma) = modk {
                let tail_check = self.b.create_block();
                self.emit_mod_accum_kx(ma, var, counter, stop_val, inductions_start, tail_check);
                self.b.switch_to_block(tail_check);
                let c_tail = self.b.use_var(counter);
                let more_tail = self.b.ins().icmp(IntCC::SignedLessThan, c_tail, stop_val);
                self.b.ins().brif(more_tail, bb, &[], chunk_exit, &[]);
            } else if let Some(fr) = fr2 {
                let tail_check = self.b.create_block();
                self.emit_float_reduce_2x(fr, var, counter, stop_val, tail_check, line);
                self.b.switch_to_block(tail_check);
                let c_tail = self.b.use_var(counter);
                let more_tail = self.b.ins().icmp(IntCC::SignedLessThan, c_tail, stop_val);
                self.b.ins().brif(more_tail, bb, &[], chunk_exit, &[]);
            } else {
                self.b.ins().jump(bb, &[]);
            }

            self.b.switch_to_block(bb);
            let c = self.b.use_var(counter);
            let vv = self.vars[var.0 as usize][0];
            self.b.def_var(vv, c);
            self.loops.push((latch, break_exit));
            self.strip_fuel = Some((f0_var, c0_var, counter));
            if let Some(proof) = proof { self.range_proofs.push(proof); }
            if nonneg { self.nonneg.push(var); }
            self.block(body);
            if nonneg { self.nonneg.pop(); }
            if proof.is_some() { self.range_proofs.pop(); }
            self.strip_fuel = None;
            self.loops.pop();
            self.b.ins().jump(latch, &[]);

            self.b.switch_to_block(latch);
            let c = self.b.use_var(counter);
            let next = self.b.ins().iadd_imm_s(c, 1);
            self.b.def_var(counter, next);
            for ind in self.inductions[inductions_start..].to_vec() {
                let step = ind.k % ind.c;
                if step != 0 {
                    let r = self.b.use_var(ind.r);
                    let next_r = self.step_ind_val(r, step, ind.c);
                    self.b.def_var(ind.r, next_r);
                }
            }
            let stop = self.b.use_var(stop_var);
            let again = self.b.ins().icmp(IntCC::SignedLessThan, next, stop);
            self.b.ins().brif(again, bb, &[], chunk_exit, &[]);

            self.b.switch_to_block(chunk_exit);
            let c_now = self.b.use_var(counter);
            let c0 = self.b.use_var(c0_var);
            let f0 = self.b.use_var(f0_var);
            let used = self.b.ins().isub(c_now, c0);
            let new_fuel = self.b.ins().isub(f0, used);
            self.b.def_var(fuel_var, new_fuel);
            let empty = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, new_fuel, 0);
            self.b.ins().brif(empty, refill, &[], chunk_cont, &[]);

            self.b.switch_to_block(refill);
            self.call_preserve_all(fnptr!(runtime::ptl_rt_fuel_preserve_all), self.ctx);
            self.fuel_in();
            self.check_flag(line);
            self.b.ins().jump(chunk_cont, &[]);

            self.b.switch_to_block(chunk_cont);
            let more = self.range_cond(counter, bound, stride, const_step, const_end);
            self.b.ins().brif(more, chunk_setup, &[], exit, &[]);

            self.b.switch_to_block(break_exit);
            let c_now = self.b.use_var(counter);
            let c0 = self.b.use_var(c0_var);
            let f0 = self.b.use_var(f0_var);
            let used = self.b.ins().isub(c_now, c0);
            let new_fuel = self.b.ins().isub(f0, used);
            self.b.def_var(fuel_var, new_fuel);
            self.b.ins().jump(exit, &[]);
        } else {
            // Rotated loop: the entry (and a resumed continuation) tests at `header`; each
            // iteration then tests again at its bottom and branches straight back to the body,
            // so the loop-invariant bound and stride do not become phis of the body.
            self.b.switch_to_block(header);
            let cond = self.range_cond(counter, bound, stride, const_step, const_end);
            if let Some(ma) = modk {
                let enter_k = self.b.create_block();
                let tail_check = self.b.create_block();
                self.b.ins().brif(cond, enter_k, &[], exit, &[]);
                self.b.switch_to_block(enter_k);
                let stop_val = match const_end {
                    Some(k) => self.b.ins().iconst(types::I64, k),
                    None => self.b.use_var(bound),
                };
                self.emit_mod_accum_kx(ma, var, counter, stop_val, inductions_start, tail_check);
                self.b.switch_to_block(tail_check);
                let c_tail = self.b.use_var(counter);
                let more_tail = self.b.ins().icmp(IntCC::SignedLessThan, c_tail, stop_val);
                self.b.ins().brif(more_tail, bb, &[], exit, &[]);
            } else if let Some(fr) = fr2 {
                let enter2 = self.b.create_block();
                let tail_check = self.b.create_block();
                self.b.ins().brif(cond, enter2, &[], exit, &[]);
                self.b.switch_to_block(enter2);
                let stop_val = match const_end {
                    Some(k) => self.b.ins().iconst(types::I64, k),
                    None => self.b.use_var(bound),
                };
                self.emit_float_reduce_2x(fr, var, counter, stop_val, tail_check, line);
                self.b.switch_to_block(tail_check);
                let c_tail = self.b.use_var(counter);
                let more_tail = self.b.ins().icmp(IntCC::SignedLessThan, c_tail, stop_val);
                self.b.ins().brif(more_tail, bb, &[], exit, &[]);
            } else if let Some(lw) = lw2 {
                let enter2 = self.b.create_block();
                let tail_check = self.b.create_block();
                self.b.ins().brif(cond, enter2, &[], exit, &[]);
                self.b.switch_to_block(enter2);
                let stop_val = match const_end {
                    Some(k) => self.b.ins().iconst(types::I64, k),
                    None => self.b.use_var(bound),
                };
                self.emit_lockstep_while_2x(lw, var, counter, stop_val, tail_check, line);
                self.b.switch_to_block(tail_check);
                let c_tail = self.b.use_var(counter);
                let more_tail = self.b.ins().icmp(IntCC::SignedLessThan, c_tail, stop_val);
                self.b.ins().brif(more_tail, bb, &[], exit, &[]);
            } else {
                self.b.ins().brif(cond, bb, &[], exit, &[]);
            }

            self.b.switch_to_block(bb);
            let c = self.b.use_var(counter);
            let vv = self.vars[var.0 as usize][0];
            self.b.def_var(vv, c);
            self.loops.push((latch, exit));
            if let Some(proof) = proof { self.range_proofs.push(proof); }
            if nonneg { self.nonneg.push(var); }
            self.block(body);
            if nonneg { self.nonneg.pop(); }
            if proof.is_some() { self.range_proofs.pop(); }
            self.loops.pop();
            self.b.ins().jump(latch, &[]);

            self.b.switch_to_block(latch);
            self.tier_tick(true);
            self.fuel_tick(line);
            let resume = self.loop_osr();
            self.range_advance(counter, stride, const_step, exit);
            for ind in self.inductions[inductions_start..].to_vec() {
                let step = ind.k % ind.c;
                if step != 0 {
                    let r = self.b.use_var(ind.r);
                    let next = self.step_ind_val(r, step, ind.c);
                    self.b.def_var(ind.r, next);
                }
            }
            let again = self.range_cond(counter, bound, stride, const_step, const_end);
            self.b.ins().brif(again, bb, &[], exit, &[]);
            if let Some(resume) = resume {
                self.b.switch_to_block(resume);
                self.range_advance(counter, stride, const_step, exit);
                // A resumed continuation restores the counters, not the remainders: recompute
                // every active one (enclosing loops too) from its counter (>= 0 here).
                for ind in self.inductions.clone() {
                    let i = self.b.use_var(ind.counter);
                    let r = self.b.ins().urem_imm_u(i, ind.c);
                    let r = self.b.ins().imul_imm_s(r, ind.k % ind.c);
                    let r = self.b.ins().urem_imm_u(r, ind.c);
                    self.b.def_var(ind.r, r);
                }
                self.b.ins().jump(osr_target.unwrap_or(header), &[]);
            }
        }
    }

    /// Is a counted loop still running?
    fn range_cond(&mut self, counter: Variable, bound: Variable, stride: Variable, const_step: Option<i64>, const_end: Option<i64>) -> V {
        let c = self.b.use_var(counter);
        let ev = match const_end {
            Some(k) => self.b.ins().iconst(types::I64, k),
            None => self.b.use_var(bound),
        };
        match const_step {
            Some(k) if k > 0 => self.b.ins().icmp(IntCC::SignedLessThan, c, ev),
            Some(_) => self.b.ins().icmp(IntCC::SignedGreaterThan, c, ev),
            None => {
                let stv = self.b.use_var(stride);
                let pos = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, stv, 0);
                let lt = self.b.ins().icmp(IntCC::SignedLessThan, c, ev);
                let gt = self.b.ins().icmp(IntCC::SignedGreaterThan, c, ev);
                self.b.ins().select(pos, lt, gt)
            }
        }
    }

    /// Advance a counted loop's counter (leaving the loop on overflow).
    fn range_advance(&mut self, counter: Variable, stride: Variable, const_step: Option<i64>, exit: ir::Block) {
        let c = self.b.use_var(counter);
        let stv = match const_step {
            Some(k) => self.b.ins().iconst(types::I64, k),
            None => self.b.use_var(stride),
        };
        if matches!(const_step, Some(1) | Some(-1)) {
            // c < end (or c > end) so c +/- 1 cannot overflow.
            let next = self.b.ins().iadd(c, stv);
            self.b.def_var(counter, next);
        } else {
            let (next, of) = self.b.ins().sadd_overflow(c, stv);
            let cont = self.b.create_block();
            self.b.ins().brif(of, exit, &[], cont, &[]);
            self.b.switch_to_block(cont);
            self.b.def_var(counter, next);
        }
    }

    // ---- lists and places ----

    fn resolve<'e>(&'e self, mut e: &'e Expr) -> &'e Expr {
        for _ in 0..32 {
            if let ExprKind::Local(l) = e.kind {
                if let Some(value) = self.aliases.get(&l) { e = value; continue; }
            }
            break;
        }
        e
    }
    /// Length of list `p` (the value of expression `v`), from the loop-invariant cache if known.
    fn list_len(&mut self, v: &Expr, p: V) -> V {
        if let ExprKind::Local(l) = v.kind {
            if let Some(f) = self.list_facts.get(&l).copied() {
                return self.b.use_var(f.len);
            }
        }
        self.b.ins().load(types::I64, MemFlagsData::trusted(), p, LIST_LEN)
    }

    /// `e` is provably non-negative (a counted-loop variable, a literal, a length ...).
    fn is_nonneg(&self, e: &Expr) -> bool {
        match &self.resolve(e).kind {
            ExprKind::I64(k) => *k >= 0,
            ExprKind::Local(l) => self.nonneg.contains(l),
            ExprKind::Len(_) => true,
            ExprKind::Binary(BinOp::Add | BinOp::Mul, a, b) => self.is_nonneg(a) && self.is_nonneg(b),
            ExprKind::Binary(BinOp::Mod, _, b) => matches!(self.resolve(b).kind, ExprKind::I64(k) if k > 0),
            ExprKind::Binary(BinOp::FloorDiv, a, b) =>
                matches!(self.resolve(b).kind, ExprKind::I64(k) if k > 0) && self.is_nonneg(a),
            _ => false,
        }
    }

    /// Before a loop: make a written list unique and load its length once (null-safe: a
    /// list local that is not assigned yet has length zero and is never indexed).
    fn hoist_list(&mut self, l: LocalId, writes: bool, len: Variable, line: Line) {
        let p = self.use_local(l)[0];
        if self.assigned.iter().any(|(a, _)| *a == l) {
            let q = if writes { self.make_unique(p, line) } else { p };
            if writes { self.def_local(l, &[q]); }
            let n = self.b.ins().load(types::I64, MemFlagsData::trusted(), q, LIST_LEN);
            self.b.def_var(len, n);
            return;
        }
        let nz = self.b.ins().icmp_imm_u(IntCC::NotEqual, p, 0);
        let load = self.b.create_block();
        let merge = self.b.create_block();
        let p_out = self.b.append_block_param(merge, self.ptr_ty);
        let n_out = self.b.append_block_param(merge, types::I64);
        let zero = self.b.ins().iconst(types::I64, 0);
        self.b.ins().brif(nz, load, &[], merge, &[BlockArg::Value(p), BlockArg::Value(zero)]);
        self.b.switch_to_block(load);
        let q = if writes { self.make_unique(p, line) } else { p };
        let n = self.b.ins().load(types::I64, MemFlagsData::trusted(), q, LIST_LEN);
        self.b.ins().jump(merge, &[BlockArg::Value(q), BlockArg::Value(n)]);
        self.b.switch_to_block(merge);
        if writes { self.def_local(l, &[p_out]); }
        self.b.def_var(len, n_out);
    }

    /// Loop preheader: find the lists the loop only indexes and hoist their invariants.
    fn enter_lists(&mut self, cond: Option<&Expr>, body: &[Stmt], line: Line) -> (usize, bool) {
        let mut uses = HashMap::new();
        if let Some(c) = cond { scan_list_expr(c, &mut uses); }
        for s in body { scan_list_stmt(s, &mut uses); }
        let mut ids = uses.into_iter().filter(|(_, u)| u.uses && !u.bad).collect::<Vec<_>>();
        ids.sort_by_key(|(l, _)| l.0);
        let mut added = 0;
        let track_osr = self.osr;
        for (l, u) in ids {
            if self.list_facts.contains_key(&l) || self.promoted_lists.contains_key(&l) { continue; }
            let Some(elem) = self.m.elem_of(self.f.local_ty(l)) else { continue; };
            if self.m.has_rc(elem) { continue; }
            let len = self.b.declare_var(types::I64);
            self.hoist_list(l, u.writes, len, line);
            self.list_facts.insert(l, ListFact { len, unique: u.writes });
            if track_osr {
                // The length (and the unique pointer, a local) is restored from an OSR snapshot.
                self.active_state.push(self.loop_state.len());
                self.loop_state.push(len);
            }
            self.active_facts.push(l);
            added += 1;
        }
        (added, track_osr)
    }

    fn leave_lists(&mut self, (n, track_osr): (usize, bool)) {
        for _ in 0..n {
            let l = self.active_facts.pop().expect("hoisted list");
            self.list_facts.remove(&l);
            if track_osr {
                self.active_state.pop();
            }
        }
    }

    fn place_index_proven(&self, list: LocalId, index: &Expr) -> bool {
        match &self.resolve(index).kind {
            ExprKind::Local(v) => {
                self.range_proofs.contains(&(list, *v)) || self.plus1_proofs.contains(&(list, *v))
            }
            ExprKind::Binary(BinOp::Add, a, b) => match (&self.resolve(a).kind, &self.resolve(b).kind) {
                (ExprKind::Local(v), ExprKind::I64(1)) | (ExprKind::I64(1), ExprKind::Local(v)) => {
                    self.plus1_proofs.contains(&(list, *v))
                }
                _ => false,
            },
            ExprKind::Binary(BinOp::Sub, a, b) => match (&self.resolve(a).kind, &self.resolve(b).kind) {
                (ExprKind::Local(k), ExprKind::Local(v)) => self.rev_proofs.contains(&(list, *k, *v)),
                _ => false,
            },
            _ => false,
        }
    }

    fn index_proven(&self, list: &Expr, index: &Expr) -> bool {
        match &self.resolve(list).kind {
            ExprKind::Local(l) => self.place_index_proven(*l, index),
            _ => false,
        }
    }

    fn proven_int_bin_safe(&self, op: BinOp, a: &Expr, b: &Expr) -> bool {
        match op {
            BinOp::Sub => match (&self.resolve(a).kind, &self.resolve(b).kind) {
                (ExprKind::Local(k), ExprKind::Local(v)) => {
                    self.rev_proofs.iter().any(|&(_, pk, pv)| pk == *k && pv == *v)
                }
                _ => false,
            },
            BinOp::Add => match (&self.resolve(a).kind, &self.resolve(b).kind) {
                (ExprKind::Local(v), ExprKind::I64(1)) | (ExprKind::I64(1), ExprKind::Local(v)) => {
                    self.plus1_proofs.iter().any(|&(_, pv)| pv == *v)
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn elem_layout(&self, elem: Ty) -> (Vec<Slot>, std::rc::Rc<Vec<usize>>, usize) {
        let sl = self.slots(elem);
        let (offs, size) = layout::mem_layout(&sl);
        (sl, std::rc::Rc::new(offs), size)
    }

    fn info_ptr(&mut self, elem: Ty) -> V {
        let info = self.tys.info(elem) as *const ElemInfo as usize;
        self.address(info)
    }

    fn load_slots(&mut self, slots: &[Slot], base: V, offs: &[usize]) -> Vec<V> {
        let fl = MemFlagsData::trusted();
        slots.iter().zip(offs).map(|(s, o)| self.b.ins().load(clif_slot(*s, self.ptr_ty), fl, base, *o as i32)).collect()
    }

    fn store_slots(&mut self, vals: &[V], base: V, offs: &[usize]) {
        let fl = MemFlagsData::trusted();
        for (v, o) in vals.iter().zip(offs) {
            self.b.ins().store(fl, *v, base, *o as i32);
        }
    }

    /// Address of element `j` (already in range) of list `p`.
    fn elem_addr(&mut self, p: V, j: V, size: usize) -> V {
        let off = self.b.ins().imul_imm_s(j, size as i64);
        let a = self.b.ins().iadd(p, off);
        self.b.ins().iadd_imm_s(a, LIST_DATA as i64)
    }

    /// Wrap index `i` for length `n` and check it; returns the index in `0..n`.
    fn checked_index(&mut self, i: V, n: V, line: Line, fptr: usize, extra: &[V], nonneg: bool) -> V {
        if self.profiling { self.call_rt(fnptr!(crate::profiling::bounds), &[], &[], &[]); }
        let j = if nonneg { i } else {
            let neg = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, i, 0);
            let wrapped = self.b.ins().iadd(i, n);
            self.b.ins().select(neg, wrapped, i)
        };
        let ok = self.b.ins().icmp(IntCC::UnsignedLessThan, j, n);
        let mut args = vec![i];
        args.extend_from_slice(extra);
        if extra.is_empty() {
            args.push(n);
        }
        self.fail_unless_with(ok, line, fptr, &args);
        j
    }

    /// Make list `p` unique (copy-on-write). Returns the (possibly new) pointer.
    fn make_unique(&mut self, p: V, line: Line) -> V {
        let rc = self.b.ins().load(types::I64, MemFlagsData::trusted(), p, LIST_RC);
        let one = self.b.ins().icmp_imm_s(IntCC::Equal, rc, 1);
        let slow = self.b.create_block();
        self.b.set_cold_block(slow);
        let merge = self.b.create_block();
        let r = self.b.append_block_param(merge, self.ptr_ty);
        self.b.ins().brif(one, merge, &[BlockArg::Value(p)], slow, &[]);
        self.b.switch_to_block(slow);
        let q = self.call_rt(fnptr!(abi::rt_list_unique), &[self.ptr_ty, self.ptr_ty], &[self.ptr_ty], &[self.ctx, p])[0];
        self.check_flag(line);
        self.b.ins().jump(merge, &[BlockArg::Value(q)]);
        self.b.switch_to_block(merge);
        r
    }

    fn load_cur(&mut self, cur: &Cur, slots: &[Slot]) -> Vec<V> {
        match cur {
            Cur::Vars { local, start } => {
                let vs = self.vars[*local][*start..*start + slots.len()].to_vec();
                vs.iter().map(|v| self.b.use_var(*v)).collect()
            }
            Cur::Mem { base, offs, start } => {
                let offs = offs[*start..*start + slots.len()].to_vec();
                self.load_slots(slots, *base, &offs)
            }
        }
    }

    fn store_cur(&mut self, cur: &Cur, vals: &[V]) {
        match cur {
            Cur::Vars { local, start } => {
                let vs = self.vars[*local][*start..*start + vals.len()].to_vec();
                for (var, v) in vs.iter().zip(vals) {
                    self.b.def_var(*var, *v);
                }
            }
            Cur::Mem { base, offs, start } => {
                let offs = offs[*start..*start + vals.len()].to_vec();
                self.store_slots(vals, *base, &offs);
            }
        }
    }

    /// Replace the value at `cur` (of type `t`) with `vals`, releasing the old value.
    fn write_cur(&mut self, cur: &Cur, t: Ty, vals: &[V]) {
        let slots = self.slots(t);
        let rc = self.m.has_rc(t);
        let old = if rc { self.load_cur(cur, &slots) } else { Vec::new() };
        self.store_cur(cur, vals);
        if rc {
            self.release(t, &old);
        }
    }

    /// Resolve a place for writing: every list on the way is made unique and stored back.
    fn navigate(&mut self, p: &Place, line: Line) -> (Cur, Ty) {
        let mut cur = Cur::Vars { local: p.local.0 as usize, start: 0 };
        let mut t = self.f.local_ty(p.local);
        for el in &p.path {
            match el {
                PlaceElem::Field(i) => {
                    let (s, _, ft) = self.field_range(t, *i);
                    cur = match cur {
                        Cur::Vars { local, start } => Cur::Vars { local, start: start + s },
                        Cur::Mem { base, offs, start } => Cur::Mem { base, offs, start: start + s },
                    };
                    t = ft;
                }
                PlaceElem::Index(e) => {
                    let elem = self.m.elem_of(t).expect("verified");
                    let i = self.scalar(e);
                    let nonneg = self.is_nonneg(e);
                    let fact = match &cur {
                        Cur::Vars { local, start: 0 } if p.path.len() == 1 =>
                            self.list_facts.get(&LocalId(*local as u32)).copied().filter(|f| f.unique),
                        _ => None,
                    };
                    // (Slot::Tensor stands for "one pointer slot" here.)
                    let pv = self.load_cur(&cur, &[Slot::Tensor])[0];
                    let (pv, n) = match fact {
                        // Made unique, with its length loaded, before the loop.
                        Some(f) => (pv, self.b.use_var(f.len)),
                        None => {
                            let pv = self.make_unique(pv, line);
                            self.store_cur(&cur, &[pv]);
                            (pv, self.b.ins().load(types::I64, MemFlagsData::trusted(), pv, LIST_LEN))
                        }
                    };
                    let j = if p.path.len() == 1
                        && (self.integer_facts.place_index_safe(p, e) || self.place_index_proven(p.local, e))
                    {
                        i
                    } else {
                        self.checked_index(i, n, line, fnptr!(abi::rt_index_error), &[], nonneg)
                    };
                    let (_, offs, size) = self.elem_layout(elem);
                    let base = self.elem_addr(pv, j, size);
                    cur = Cur::Mem { base, offs, start: 0 };
                    t = elem;
                }
            }
        }
        (cur, t)
    }

    fn push(&mut self, p: &Place, v: Vec<V>, line: Line) {
        let (cur, t) = self.navigate(p, line);
        let elem = self.m.elem_of(t).expect("verified");
        let fl = MemFlagsData::trusted();
        let pv = self.load_cur(&cur, &[Slot::Tensor])[0];
        // Fast path: unique with spare capacity.
        let rc = self.b.ins().load(types::I64, fl, pv, LIST_RC);
        let len = self.b.ins().load(types::I64, fl, pv, LIST_LEN);
        let cap = self.b.ins().load(types::I64, fl, pv, LIST_CAP);
        let uniq = self.b.ins().icmp_imm_s(IntCC::Equal, rc, 1);
        let room = self.b.ins().icmp(IntCC::SignedLessThan, len, cap);
        let fast = self.b.ins().band(uniq, room);
        let slow = self.b.create_block();
        self.b.set_cold_block(slow);
        let merge = self.b.create_block();
        let q = self.b.append_block_param(merge, self.ptr_ty);
        self.b.ins().brif(fast, merge, &[BlockArg::Value(pv)], slow, &[]);
        self.b.switch_to_block(slow);
        let g = self.call_rt(fnptr!(abi::rt_list_grow), &[self.ptr_ty, self.ptr_ty], &[self.ptr_ty], &[self.ctx, pv])[0];
        self.check_flag(line);
        self.b.ins().jump(merge, &[BlockArg::Value(g)]);
        self.b.switch_to_block(merge);
        self.store_cur(&cur, &[q]);
        let (_, offs, size) = self.elem_layout(elem);
        let addr = self.elem_addr(q, len, size);
        self.store_slots(&v, addr, &offs);
        let len1 = self.b.ins().iadd_imm_u(len, 1);
        self.b.ins().store(fl, len1, q, LIST_LEN);
    }

    fn pop(&mut self, p: &Place, dest: Option<LocalId>, line: Line) {
        let (cur, t) = self.navigate(p, line);
        let elem = self.m.elem_of(t).expect("verified");
        let fl = MemFlagsData::trusted();
        let pv = self.load_cur(&cur, &[Slot::Tensor])[0];
        let q = self.make_unique(pv, line);
        self.store_cur(&cur, &[q]);
        let len = self.b.ins().load(types::I64, fl, q, LIST_LEN);
        let empty = self.b.ins().icmp_imm_s(IntCC::Equal, len, 0);
        self.fail_if(empty, ErrorKind::EmptyPop, line);
        let n1 = self.b.ins().iadd_imm_s(len, -1);
        self.b.ins().store(fl, n1, q, LIST_LEN);
        let (sl, offs, size) = self.elem_layout(elem);
        let addr = self.elem_addr(q, n1, size);
        let vals = self.load_slots(&sl, addr, &offs);
        match dest {
            Some(d) => self.set_local(d, vals),
            None => self.release(elem, &vals),
        }
    }

    // ---- expressions ----

    /// A scalar-typed expression.
    fn scalar(&mut self, e: &Expr) -> V {
        let v = self.owned(e);
        debug_assert_eq!(v.len(), 1, "scalar expression");
        v[0]
    }

    /// Evaluate `e` for inspection. Returns its slots and what to release when done.
    fn borrowed(&mut self, e: &Expr) -> (Vec<V>, Option<(Ty, Vec<V>)>) {
        match &e.kind {
            ExprKind::Local(l) => (self.use_local(*l), None),
            ExprKind::Static(_, p) => (vec![self.address(*p as usize)], None),
            ExprKind::Field(v, i) => {
                let (vals, rel) = self.borrowed(v);
                let (s, n, _) = self.field_range(self.ty(v), *i);
                (vals[s..s + n].to_vec(), rel)
            }
            ExprKind::Index(v, i) => {
                if let ExprKind::Local(l) = v.kind {
                    if let Some((_, vars)) = self.promoted_lists.get(&l).cloned() {
                        let n = vars.len();
                        if let Some(k) = self.const_eval_i64(i).filter(|&k| k >= 0 && (k as usize) < n) {
                            return (vec![self.b.use_var(vars[k as usize])], None);
                        }
                        let iv = self.scalar(i);
                        let nv = self.b.ins().iconst(types::I64, n as i64);
                        let nonneg = self.is_nonneg(i);
                        let j = if self.index_proven(v, i) || self.integer_facts.index_safe(v, i) { iv }
                            else { self.checked_index(iv, nv, e.line, fnptr!(abi::rt_index_error), &[], nonneg) };
                        let mut acc = self.b.use_var(vars[0]);
                        for (k, var) in vars.into_iter().enumerate().skip(1) {
                            let val = self.b.use_var(var);
                            let eq = self.b.ins().icmp_imm_u(IntCC::Equal, j, k as i64);
                            acc = self.b.ins().select(eq, val, acc);
                        }
                        return (vec![acc], None);
                    }
                }
                let (vals, rel) = self.borrowed(v);
                let elem = self.ty(e);
                let iv = self.scalar(i);
                let p = vals[0];
                let j = if self.index_proven(v, i) || self.integer_facts.index_safe(v, i) { iv } else {
                    let n = self.list_len(v, p);
                    let nonneg = self.is_nonneg(i);
                    self.checked_index(iv, n, e.line, fnptr!(abi::rt_index_error), &[], nonneg)
                };
                let (sl, offs, size) = self.elem_layout(elem);
                let addr = self.elem_addr(p, j, size);
                (self.load_slots(&sl, addr, &offs), rel)
            }
            _ => {
                let vals = self.owned(e);
                let t = self.ty(e);
                if self.m.has_rc(t) {
                    (vals.clone(), Some((t, vals)))
                } else {
                    (vals, None)
                }
            }
        }
    }

    /// Evaluate `e` to owned slots (empty for a unit host call).
    fn owned(&mut self, e: &Expr) -> Vec<V> {
        let line = e.line;
        if type_of(self.m, self.f, e) == Some(Ty::I64) && checked_tree(e, line) {
            let (value, overflow) = self.integer_tree(e);
            let overflow = match (self.pending_overflow.take(), overflow) {
                (Some((a, _)), Some(b)) => Some(self.b.ins().bor(a, b)),
                (Some((a, _)), None) => Some(a),
                (None, b) => b,
            };
            if let Some(overflow) = overflow {
                if self.deferred_overflow { self.pending_overflow = Some((overflow, line)); }
                else { self.fail_if(overflow, ErrorKind::IntOverflow, line); }
            }
            return vec![value];
        }
        if is_fop(self.m, self.f, e) {
            let (v, checks) = self.fexpr(e);
            self.emit_fchecks(v, checks, line);
            return vec![v];
        }
        if let ExprKind::Binary(BinOp::Mod, a, b) = &e.kind {
            if let Some(v) = self.induction_rem(a, b) {
                return vec![v];
            }
            if let Some(v) = self.mod_accumulate(a, b, line) {
                return vec![v];
            }
        }
        let fl = MemFlagsData::trusted();
        match &e.kind {
            ExprKind::I64(v) => vec![self.b.ins().iconst(types::I64, *v)],
            ExprKind::F64(v) => vec![self.b.ins().f64const(*v)],
            ExprKind::Bool(v) => vec![self.b.ins().iconst(types::I8, *v as i64)],
            ExprKind::Local(l) => {
                let vals = self.use_local(*l);
                let t = self.f.local_ty(*l);
                self.retain(t, &vals);
                vals
            }
            ExprKind::Unary(op, a) => {
                let t = self.ty(a);
                let v = self.scalar(a);
                vec![self.unary(*op, t, v, line)]
            }
            ExprKind::Binary(BinOp::And, a, b) => vec![self.short_circuit(true, a, b)],
            ExprKind::Binary(BinOp::Or, a, b) => vec![self.short_circuit(false, a, b)],
            ExprKind::Binary(op, a, b) if op.is_compare() => vec![self.compare(*op, a, b)],
            ExprKind::Binary(op, a, b) => {
                let x = self.scalar(a);
                let y = self.scalar(b);
                let const_rhs = match self.resolve(b).kind {
                    ExprKind::I64(k) => Some(k),
                    _ => None,
                };
                let ranges = if self.proven_int_bin_safe(*op, a, b) {
                    (Range::point(0), Range::point(0))
                } else {
                    (self.integer_facts.get(a), self.integer_facts.get(b))
                };
                vec![self.binary_int(*op, x, y, const_rhs, ranges, line)]
            }
            ExprKind::Cond(c, a, b) => {
                let t = self.ty(e);
                let cv = self.scalar(c);
                let tb = self.b.create_block();
                let eb = self.b.create_block();
                let merge = self.b.create_block();
                let res: Vec<V> =
                    self.slots(t).into_iter().map(|s| self.b.append_block_param(merge, clif_slot(s, self.ptr_ty))).collect();
                self.b.ins().brif(cv, tb, &[], eb, &[]);
                for (blk, x) in [(tb, a), (eb, b)] {
                    self.b.switch_to_block(blk);
                        let vals = self.owned(x);
                    let args: Vec<BlockArg> = vals.into_iter().map(BlockArg::Value).collect();
                    self.b.ins().jump(merge, &args);
                }
                self.b.switch_to_block(merge);
                res
            }
            ExprKind::Call(id, args) => {
                let mut vals = vec![self.ctx];
                if has_loop(&self.m.func(*id).body) {
                    let zero = self.b.ins().iconst(self.ptr_ty, 0);
                    vals.push(zero);
                }
                if let Some(d1) = self.call_depth {
                    vals.push(d1);
                }
                let mut rels = Vec::new();
                for (k, a) in args.iter().enumerate() {
                    if self.borrowed_funcs[id.0 as usize].contains(&LocalId(k as u32)) {
                        let (v, rel) = self.borrowed(a);
                        vals.extend(v);
                        rels.push(rel);
                    } else {
                        vals.extend(self.owned(a));
                    }
                }
                let fref = match self.func_refs.get(&id.0) {
                    Some(r) => *r,
                    None => {
                        let r = self.module.declare_func_in_func(self.clif_ids[id.0 as usize], self.b.func);
                        self.func_refs.insert(id.0, r);
                        r
                    }
                };
                self.fuel_out();
                let inst = if self.tiered {
                    let tier = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), self.ctx, runtime::OFF_TIER);
                    let table = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), tier, runtime::TIER_FUNCTIONS);
                    let ptr = self.b.ins().load(self.ptr_ty, MemFlagsData::trusted(), table, (id.0 * 8) as i32);
                    let sig = internal_sig(self.module, self.tys, self.ptr_ty, has_loop(&self.m.func(*id).body), self.max_depth.is_some(), &self.m.func(*id).param_types(), self.m.func(*id).ret);
                    let sref = self.b.import_signature(sig);
                    self.b.ins().call_indirect(sref, ptr, &vals)
                } else { self.b.ins().call(fref, &vals) };
                let mut res = self.b.inst_results(inst).to_vec();
                self.fuel_in();
                for rel in rels {
                    self.release_later(rel);
                }
                let status = res.pop().expect("status");
                let pb = self.prop_block();
                let cont = self.b.create_block();
                self.b.ins().brif(status, pb, &[], cont, &[]);
                self.b.switch_to_block(cont);
                res
            }
            ExprKind::CallHost(id, args) => {
                let h = &self.m.hosts[id.0 as usize];
                let mut vals = vec![self.ctx];
                let mut rels = Vec::new();
                for a in args {
                    let (v, rel) = self.borrowed(a);
                    vals.extend(v);
                    rels.push(rel);
                }
                let res = if self.uniform_hosts[id.0 as usize] {
                    let ss = self.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, (h.params.len().max(1) * 8) as u32, 3));
                    let addr = self.b.ins().stack_addr(self.ptr_ty, ss, 0);
                    for (k, v) in vals[1..].iter().enumerate() {
                        let v = match self.b.func.dfg.value_type(*v) {
                            types::I8 => self.b.ins().uextend(types::I64, *v),
                            types::F64 => self.b.ins().bitcast(types::I64, MemFlagsData::new(), *v),
                            _ => *v,
                        };
                        self.b.ins().store(MemFlagsData::trusted(), v, addr, (k * 8) as i32);
                    }
                    let host = self.b.ins().iconst(types::I32, id.0 as i64);
                    let result = self.call_rt(self.host_ptrs[id.0 as usize], &[self.ptr_ty, types::I32, self.ptr_ty], &[types::I64], &[self.ctx, host, addr])[0];
                    match h.ret {
                        None => vec![],
                        Some(Ty::F64) => vec![self.b.ins().bitcast(types::F64, MemFlagsData::new(), result)],
                        Some(Ty::Bool) => vec![self.b.ins().ireduce(types::I8, result)],
                        _ => vec![result],
                    }
                } else {
                    let mut sig = self.module.make_signature();
                    // W-FFI: a resolved C symbol uses the platform ABI without RtCtx.
                    let foreign = h.name.starts_with("ptl_rt::ffi.direct|");
                    if !foreign { sig.params.push(AbiParam::new(self.ptr_ty)); }
                    for p in &h.params { sig.params.push(host_param(*p, self.ptr_ty)); }
                    if let Some(r) = h.ret { sig.returns.push(host_param(r, self.ptr_ty)); }
                    let sref = self.b.import_signature(sig);
                    let fptr = self.address(self.host_ptrs[id.0 as usize]);
                    self.fuel_out();
                    let inst = self.b.ins().call_indirect(sref, fptr, if foreign { &vals[1..] } else { &vals });
                    let res = self.b.inst_results(inst).to_vec();
                    self.fuel_in();
                    res
                };
                for rel in rels {
                    self.release_later(rel);
                }
                self.check_flag(line);
                if h.ret == Some(Ty::F64) && !h.name.starts_with("ptl_rt::ffi.direct|") {
                    let nan = self.b.ins().fcmp(FloatCC::Unordered, res[0], res[0]);
                    self.fail_if(nan, ErrorKind::FloatRange, line);
                }
                res
            }
            ExprKind::NoneOf(t) => {
                let inner = self.m.inner_of(*t).expect("verified");
                let mut v = vec![self.b.ins().iconst(types::I8, 0)];
                v.extend(self.zeros(inner));
                v
            }
            ExprKind::Some(_, x) => {
                let mut v = vec![self.b.ins().iconst(types::I8, 1)];
                v.extend(self.owned(x));
                v
            }
            ExprKind::IsNone(x) => {
                let (vals, rel) = self.borrowed(x);
                let r = self.b.ins().icmp_imm_s(IntCC::Equal, vals[0], 0);
                self.release_later(rel);
                vec![r]
            }
            ExprKind::Unwrap(x) => {
                let vals = self.owned(x);
                self.fail_unless(vals[0], ErrorKind::NoneValue, line);
                vals[1..].to_vec()
            }
            ExprKind::Record(_, xs) => {
                let mut v = Vec::new();
                for x in xs {
                    v.extend(self.owned(x));
                }
                v
            }
            ExprKind::Field(..) | ExprKind::Index(..) => {
                let (vals, rel) = self.borrowed(e);
                let t = self.ty(e);
                self.retain(t, &vals);
                self.release_later(rel);
                vals
            }
            ExprKind::List(t, xs) => {
                let elem = self.m.elem_of(*t).expect("verified");
                let mut items = Vec::with_capacity(xs.len());
                for x in xs {
                    items.push(self.owned(x));
                }
                let info = self.info_ptr(elem);
                let n = self.b.ins().iconst(types::I64, xs.len() as i64);
                let pt = self.ptr_ty;
                let p = self.call_rt(fnptr!(abi::rt_list_new), &[pt, pt, types::I64], &[pt], &[self.ctx, info, n])[0];
                self.check_flag(line);
                let (_, offs, size) = self.elem_layout(elem);
                for (k, item) in items.iter().enumerate() {
                    let base = self.b.ins().iadd_imm_s(p, LIST_DATA as i64 + (k * size) as i64);
                    self.store_slots(item, base, &offs);
                }
                vec![p]
            }
            ExprKind::ListRepeat(t, x, n) => {
                let elem = self.m.elem_of(*t).expect("verified");
                let v = self.owned(x);
                let nv = self.scalar(n);
                let (_, offs, size) = self.elem_layout(elem);
                let ss = self.b.create_sized_stack_slot(StackSlotData::new(StackSlotKind::ExplicitSlot, size as u32, 3));
                let addr = self.b.ins().stack_addr(self.ptr_ty, ss, 0);
                self.store_slots(&v, addr, &offs);
                let info = self.info_ptr(elem);
                let pt = self.ptr_ty;
                let p = self.call_rt(fnptr!(abi::rt_list_repeat), &[pt, pt, pt, types::I64], &[pt], &[self.ctx, info, addr, nv])[0];
                self.check_flag(line);
                self.release(elem, &v);
                vec![p]
            }
            ExprKind::Len(x) => {
                if let ExprKind::Local(l) = x.kind {
                    if let Some((_, vars)) = self.promoted_lists.get(&l) {
                        return vec![self.b.ins().iconst(types::I64, vars.len() as i64)];
                    }
                }
                let (vals, rel) = self.borrowed(x);
                let n = self.b.ins().load(types::I64, fl, vals[0], LIST_LEN);
                self.release_later(rel);
                vec![n]
            }
            ExprKind::TensorDim(x, k) => {
                let Ty::Tensor(_, rank) = self.ty(x) else { unreachable!("verified") };
                let (vals, rel) = self.borrowed(x);
                let kv = self.scalar(k);
                let r = self.b.ins().iconst(types::I64, rank as i64);
                let j = self.checked_index(kv, r, line, fnptr!(abi::rt_axis_error), &[], false);
                let shape = self.b.ins().load(self.ptr_ty, fl, vals[0], TENSOR_SHAPE);
                let off = self.b.ins().ishl_imm_s(j, 3);
                let a = self.b.ins().iadd(shape, off);
                let d = self.b.ins().load(types::I64, fl, a, 0);
                self.release_later(rel);
                vec![d]
            }
            ExprKind::TensorGet(x, ix) => {
                let Ty::Tensor(dt, _) = self.ty(x) else { unreachable!("verified") };
                let (vals, rel) = self.borrowed(x);
                let idx: Vec<V> = ix.iter().map(|i| self.scalar(i)).collect();
                let t = vals[0];
                let shape = self.b.ins().load(self.ptr_ty, fl, t, TENSOR_SHAPE);
                let strides = self.b.ins().load(self.ptr_ty, fl, t, TENSOR_STRIDES);
                let mut off = self.b.ins().iconst(types::I64, 0);
                for (axis, i) in idx.into_iter().enumerate() {
                    let n = self.b.ins().load(types::I64, fl, shape, (axis * 8) as i32);
                    let ax = self.b.ins().iconst(types::I64, axis as i64);
                    let j = self.checked_index(i, n, line, fnptr!(abi::rt_tensor_index_error), &[ax, n], false);
                    let st = self.b.ins().load(types::I64, fl, strides, (axis * 8) as i32);
                    let d = self.b.ins().imul(j, st);
                    off = self.b.ins().iadd(off, d);
                }
                let data = self.b.ins().load(self.ptr_ty, fl, t, TENSOR_DATA);
                let bytes = self.b.ins().imul_imm_s(off, dt.size() as i64);
                let a = self.b.ins().iadd(data, bytes);
                let v = match dt {
                    DType::F32 => {
                        let x = self.b.ins().load(types::F32, fl, a, 0);
                        self.b.ins().fpromote(types::F64, x)
                    }
                    DType::F64 => self.b.ins().load(types::F64, fl, a, 0),
                    DType::I32 => self.b.ins().sload32(fl, a, 0),
                    DType::I64 => self.b.ins().load(types::I64, fl, a, 0),
                    DType::Bool => {
                        let x = self.b.ins().load(types::I8, fl, a, 0);
                        let nz = self.b.ins().icmp_imm_u(IntCC::NotEqual, x, 0);
                        nz
                    }
                };
                if matches!(dt, DType::F32 | DType::F64) {
                    let nan = self.b.ins().fcmp(FloatCC::Unordered, v, v);
                    self.fail_if(nan, ErrorKind::FloatRange, line);
                }
                self.release_later(rel);
                vec![v]
            }
            ExprKind::Static(t, p) => {
                let v = self.address(*p as usize);
                self.retain(*t, &[v]);
                vec![v]
            }
        }
    }

    /// Defer overflow branches through pure same-line integer arithmetic.
    /// Keep every flag (including an overflow later cancelled by subtraction).
    /// Effectful or differently faulting expressions use the ordinary path.
    /// `x + k` and its overflow flag as a plain comparison (which fuses with a branch).
    fn add_const(&mut self, x: V, k: i64) -> (V, V) {
        let r = self.b.ins().iadd_imm_s(x, k);
        // x + k wrapped below x (k > 0) or above x (k < 0): no 64-bit constants needed.
        let of = if k >= 0 {
            self.b.ins().icmp(IntCC::SignedLessThan, r, x)
        } else {
            self.b.ins().icmp(IntCC::SignedGreaterThan, r, x)
        };
        (r, of)
    }

    /// Keep checks as comparisons when an operand's sign is known. On x86
    /// these compare/branch pairs fuse, unlike signed add's seto/test sequence.
    fn integer_op(&mut self, op: BinOp, x: V, y: V, rhs: Option<i64>, ranges: (Range, Range)) -> (V, Option<V>) {
        let (a, b) = ranges;
        if a.safe(op, b) {
            let r = match op { BinOp::Add => self.b.ins().iadd(x, y),
                BinOp::Sub => self.b.ins().isub(x, y), _ => self.b.ins().imul(x, y) };
            return (r, None);
        }
        if matches!(op, BinOp::Add | BinOp::Sub)
            && matches!(rhs, Some(k) if op == BinOp::Add || k != i64::MIN) {
            let k = rhs.unwrap();
            let (r, of) = self.add_const(x, if op == BinOp::Add { k } else { -k });
            return (r, Some(of));
        }
        if matches!(op, BinOp::Add | BinOp::Sub)
            && (b.lo >= 0 || b.hi <= 0) {
            let r = if op == BinOp::Add { self.b.ins().iadd(x, y) } else { self.b.ins().isub(x, y) };
            let below = (op == BinOp::Add) == (b.lo >= 0);
            let of = self.b.ins().icmp(if below { IntCC::SignedLessThan } else { IntCC::SignedGreaterThan }, r, x);
            return (r, Some(of));
        }
        // A non-negative input times a positive constant needs one upper bound
        // and a shift/lea/immediate multiply, without RAX/RDX clobbers. The
        // two-sided guard for unrestricted inputs was measured and rejected.
        if op == BinOp::Mul && a.lo >= 0 {
            if let Some(k) = rhs.filter(|k| *k > 0) {
                let of = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, x, i64::MAX / k);
                let r = self.b.ins().imul_imm_s(x, k);
                return (r, Some(of));
            }
        }
        let (r, of) = match op { BinOp::Add => self.b.ins().sadd_overflow(x, y),
            BinOp::Sub => self.b.ins().ssub_overflow(x, y), _ => self.b.ins().smul_overflow(x, y) };
        (r, Some(of))
    }

    fn integer_tree(&mut self, e: &Expr) -> (V, Option<V>) {
        match &e.kind {
            ExprKind::Binary(op @ (BinOp::Add | BinOp::Sub | BinOp::Mul), a, b) => {
                let ranges = if self.proven_int_bin_safe(*op, a, b) {
                    (Range::point(0), Range::point(0))
                } else {
                    (self.integer_facts.get(a), self.integer_facts.get(b))
                };
                let rhs = match b.kind { ExprKind::I64(k) => Some(k), _ => None };
                let (x, left) = self.integer_tree(a);
                let (y, right) = self.integer_tree(b);
                let (value, mut overflow) = self.integer_op(*op, x, y, rhs, ranges);
                for flag in [left, right].into_iter().flatten() {
                    overflow = Some(match overflow { Some(of) => self.b.ins().bor(of, flag), None => flag });
                }
                (value, overflow)
            }
            ExprKind::Unary(UnOp::Neg, a) => {
                let range = self.integer_facts.get(a);
                let (a, flag) = self.integer_tree(a);
                let zero = self.b.ins().iconst(types::I64, 0);
                let (value, mut overflow) = self.integer_op(BinOp::Sub, zero, a, None,
                    (Range { lo: 0, hi: 0 }, range));
                if let Some(flag) = flag {
                    overflow = Some(match overflow { Some(of) => self.b.ins().bor(of, flag), None => flag });
                }
                (value, overflow)
            }
            ExprKind::I64(n) => (self.b.ins().iconst(types::I64, *n), None),
            ExprKind::Local(l) => (self.use_local(*l)[0], None),
            _ => unreachable!("checked integer tree"),
        }
    }

    /// Lower an f64-valued arithmetic expression. Returns the value and its pending
    /// finite-rule checks (the caller emits them, or defers them further).
    ///
    /// Deferral keeps the exact error semantics: checks are only deferred into a parent that
    /// propagates non-finite values (`+ - *`, `neg abs floor ceil sqrt`), on the same source
    /// line, with no operation that could fail or have effects in between. So the first error
    /// is still `FloatRange` at the same line, just detected a few instructions later.
    /// Compute `is_nonfinite` across all scalar and promoted-list `F64` locals read in `cond`/`body`
    /// that may be live on loop entry (excluding `$tmp` locals written before read in the loop).
    fn loop_inputs_nonfinite(&mut self, cond: Option<&Expr>, body: &[Stmt]) -> V {
        let mut read_locals = HashSet::new();
        let mut mark = |e: &Expr| -> bool {
            if let ExprKind::Local(l) = e.kind {
                read_locals.insert(l);
            }
            false
        };
        if let Some(c) = cond { any_expr(c, &mut mark); }
        for s in body { any_stmt_expr(s, &mut mark); }
        let mut sorted: Vec<LocalId> = read_locals.into_iter().collect();
        sorted.sort_by_key(|l| l.0);
        let mut acc = self.b.ins().f64const(0.0);
        for l in sorted {
            if self.f.local_ty(l) == Ty::F64 {
                if self.assigned.iter().any(|(a, _)| *a == l) {
                    let v = self.use_local(l)[0];
                    let d = self.b.ins().fsub(v, v);
                    acc = self.b.ins().fadd(acc, d);
                }
            } else if let Some((Ty::F64, vars)) = self.promoted_lists.get(&l).cloned() {
                for var in vars {
                    let v = self.b.use_var(var);
                    let d = self.b.ins().fsub(v, v);
                    acc = self.b.ins().fadd(acc, d);
                }
            }
        }
        self.b.ins().fcmp(FloatCC::Unordered, acc, acc)
    }

    fn is_proven_nonneg_float(&self, e: &Expr) -> bool {
        let e = self.resolve(e);
        match &e.kind {
            ExprKind::F64(k) => *k >= 0.0 && k.is_finite(),
            ExprKind::Unary(UnOp::Abs | UnOp::Sqrt, _) => true,
            ExprKind::Unary(UnOp::IntToFloat, a) => self.integer_facts.get(a).lo >= 0,
            ExprKind::Binary(BinOp::Mul, a, b) => {
                matches!((&self.resolve(a).kind, &self.resolve(b).kind),
                    (ExprKind::Local(x), ExprKind::Local(y)) if x == y)
                    || (self.is_proven_nonneg_float(a) && self.is_proven_nonneg_float(b))
            }
            ExprKind::Binary(BinOp::Add, a, b) => {
                self.is_proven_nonneg_float(a) && self.is_proven_nonneg_float(b)
            }
            _ => false,
        }
    }

    fn is_proven_pos_float(&self, e: &Expr) -> bool {
        let e = self.resolve(e);
        match &e.kind {
            ExprKind::F64(k) => *k > 0.0 && k.is_finite(),
            ExprKind::Unary(UnOp::IntToFloat, a) => self.integer_facts.get(a).lo >= 1,
            ExprKind::Unary(UnOp::Sqrt, a) => self.is_proven_pos_float(a),
            ExprKind::Binary(BinOp::Add, a, b) => {
                (self.is_proven_pos_float(a) && self.is_proven_nonneg_float(b))
                    || (self.is_proven_nonneg_float(a) && self.is_proven_pos_float(b))
            }
            ExprKind::Binary(BinOp::Mul, a, b) => {
                self.is_proven_pos_float(a) && self.is_proven_pos_float(b)
            }
            _ => false,
        }
    }

    fn is_proven_nonzero_int_float(&self, e: &Expr) -> bool {
        if let ExprKind::Unary(UnOp::IntToFloat, a) = &self.resolve(e).kind {
            let r = self.integer_facts.get(a);
            r.lo >= 1 || r.hi <= -1
        } else {
            false
        }
    }

    fn is_proven_nonzero_float(&self, e: &Expr) -> bool {
        let e = self.resolve(e);
        match &e.kind {
            ExprKind::F64(k) => *k != 0.0 && k.is_finite(),
            _ => self.is_proven_nonzero_int_float(e) || self.is_proven_pos_float(e),
        }
    }

    fn fexpr(&mut self, e: &Expr) -> (V, Vec<FCheck>) {
        let line = e.line;
        match &e.kind {
            ExprKind::Binary(op, a, b) => {
                let prop = matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul);
                let (x, cx) = if prop
                    && a.line == line
                    && (cannot_fail(b) || same_line_float_only(self.m, self.f, b, line))
                {
                    self.fchild(a)
                } else {
                    (self.scalar(a), vec![])
                };
                let (y, cy) = if prop && b.line == line { self.fchild(b) } else { (self.scalar(b), vec![]) };
                let mut checks = cx;
                checks.extend(cy);
                let r = match op {
                    BinOp::Add => self.b.ins().fadd(x, y),
                    BinOp::Sub => self.b.ins().fsub(x, y),
                    BinOp::Mul => self.b.ins().fmul(x, y),
                    BinOp::Div | BinOp::FloorDiv | BinOp::Mod => {
                        if !self.is_proven_nonzero_float(b) {
                            let z = self.b.ins().f64const(0.0);
                            let is0 = self.b.ins().fcmp(FloatCC::Equal, y, z);
                            let kind = if *op == BinOp::Mod { ErrorKind::ModByZero } else { ErrorKind::DivByZero };
                            self.fail_if(is0, kind, line);
                        }
                        if *op == BinOp::Div {
                            // `finite_const / IntToFloat(nonzero_int)` has `|r| <= |const|` and cannot
                            // overflow or become NaN: no finite check needed!
                            if self.is_proven_nonzero_int_float(b)
                                && matches!(self.resolve(a).kind, ExprKind::F64(k) if k.is_finite() && k.abs() <= 1e150)
                            {
                                let r = self.b.ins().fdiv(x, y);
                                return (r, checks);
                            }
                            if let Some(sticky) = self.loop_finite_sticky {
                                if !self.is_proven_nonzero_int_float(b) {
                                    let dy = self.b.ins().fsub(y, y);
                                    let cur = self.b.use_var(sticky);
                                    let next = self.b.ins().fadd(cur, dy);
                                    self.b.def_var(sticky, next);
                                }
                            }
                            self.b.ins().fdiv(x, y)
                        } else if *op == BinOp::FloorDiv {
                            self.f2(fnptr!(runtime::rt_py_floordiv), x, y)
                        } else {
                            self.f2(fnptr!(runtime::rt_py_fmod), x, y)
                        }
                    }
                    BinOp::Pow => {
                        let pt = self.ptr_ty;
                        let r = self.call_rt(fnptr!(runtime::rt_float_pow), &[pt, types::F64, types::F64], &[types::F64], &[self.ctx, x, y])[0];
                        self.check_flag(line);
                        r
                    }
                    BinOp::Atan2 => self.f2(fnptr!(runtime::rt_atan2), x, y),
                    BinOp::Hypot => self.f2(fnptr!(runtime::rt_hypot), x, y),
                    BinOp::Min => {
                        let c = self.b.ins().fcmp(FloatCC::LessThan, y, x);
                        return (self.b.ins().select(c, y, x), checks);
                    }
                    BinOp::Max => {
                        let c = self.b.ins().fcmp(FloatCC::GreaterThan, y, x);
                        return (self.b.ins().select(c, y, x), checks);
                    }
                    _ => unreachable!("not an f64-valued op"),
                };
                checks.push(FCheck { res: r, ops: vec![x, y] });
                (r, checks)
            }
            ExprKind::Unary(op, a) => {
                let prop = matches!(op, UnOp::Neg | UnOp::Abs | UnOp::Floor | UnOp::Ceil | UnOp::Sqrt);
                let (x, mut checks) = if prop && a.line == line { self.fchild(a) } else { (self.scalar(a), vec![]) };
                // neg/abs/floor/ceil cannot turn finite into non-finite: no check of their own.
                let r = match op {
                    UnOp::Neg => return (self.b.ins().fneg(x), checks),
                    UnOp::Abs => return (self.b.ins().fabs(x), checks),
                    UnOp::Floor => return (self.b.ins().floor(x), checks),
                    UnOp::Ceil => return (self.b.ins().ceil(x), checks),
                    UnOp::IntToFloat => return (self.b.ins().fcvt_from_sint(types::F64, x), checks),
                    UnOp::Sqrt => self.b.ins().sqrt(x),
                    UnOp::Sin => self.f1(fnptr!(runtime::rt_sin), x),
                    UnOp::Cos => self.f1(fnptr!(runtime::rt_cos), x),
                    UnOp::Tan => self.f1(fnptr!(runtime::rt_tan), x),
                    UnOp::Exp => self.f1(fnptr!(runtime::rt_exp), x),
                    UnOp::Ln => self.f1(fnptr!(runtime::rt_ln), x),
                    UnOp::Log2 => self.f1(fnptr!(runtime::rt_log2), x),
                    UnOp::Log10 => self.f1(fnptr!(runtime::rt_log10), x),
                    _ => unreachable!("not an f64-valued op"),
                };
                checks.push(FCheck { res: r, ops: vec![x] });
                (r, checks)
            }
            _ => unreachable!("not an f64 op"),
        }
    }

    fn f1(&mut self, fptr: usize, x: V) -> V {
        self.call_rt(fptr, &[types::F64], &[types::F64], &[x])[0]
    }

    fn f2(&mut self, fptr: usize, x: V, y: V) -> V {
        self.call_rt(fptr, &[types::F64, types::F64], &[types::F64], &[x, y])[0]
    }

    fn fchild(&mut self, a: &Expr) -> (V, Vec<FCheck>) {
        if is_fop(self.m, self.f, a) {
            self.fexpr(a)
        } else {
            (self.scalar(a), vec![])
        }
    }

    fn short_circuit(&mut self, is_and: bool, a: &Expr, b: &Expr) -> V {
        // A constant left operand decides statically (the front end emits `true and cond`).
        if let ExprKind::Bool(k) = self.resolve(a).kind {
            return if k == is_and { self.scalar(b) } else { self.b.ins().iconst(types::I8, k as i64) };
        }
        let x = self.scalar(a);
        let rhs = self.b.create_block();
        let merge = self.b.create_block();
        let r = self.b.append_block_param(merge, types::I8);
        if is_and {
            self.b.ins().brif(x, rhs, &[], merge, &[BlockArg::Value(x)]);
        } else {
            self.b.ins().brif(x, merge, &[BlockArg::Value(x)], rhs, &[]);
        }
        self.b.switch_to_block(rhs);
        let y = self.scalar(b);
        self.b.ins().jump(merge, &[BlockArg::Value(y)]);
        self.b.switch_to_block(merge);
        r
    }

    fn compare(&mut self, op: BinOp, a: &Expr, b: &Expr) -> V {
        let (ta, tb) = (self.ty(a), self.ty(b));
        match (ta, tb) {
            (Ty::I64, Ty::F64) => {
                let x = self.scalar(a);
                let y = self.scalar(b);
                self.mixed_cmp(op, x, y)
            }
            (Ty::F64, Ty::I64) => {
                let x = self.scalar(a);
                let y = self.scalar(b);
                let mirrored = match op {
                    BinOp::Lt => BinOp::Gt,
                    BinOp::Le => BinOp::Ge,
                    BinOp::Gt => BinOp::Lt,
                    BinOp::Ge => BinOp::Le,
                    o => o,
                };
                self.mixed_cmp(mirrored, y, x)
            }
            (Ty::F64, Ty::F64) => {
                let x = self.scalar(a);
                let y = self.scalar(b);
                self.b.ins().fcmp(float_cc(op), x, y)
            }
            (Ty::I64, Ty::I64) | (Ty::Bool, Ty::Bool) => {
                let x = self.scalar(a);
                let y = self.scalar(b);
                self.b.ins().icmp(int_cc(op), x, y)
            }
            _ => {
                // Structural == / != on compound values.
                let (xa, ra) = self.borrowed(a);
                let (xb, rb) = self.borrowed(b);
                let slots = self.slots(ta);
                let mut acc = self.b.ins().iconst(types::I8, 1);
                for (k, s) in slots.iter().enumerate() {
                    let e = match s {
                        Slot::F64 => self.b.ins().fcmp(FloatCC::Equal, xa[k], xb[k]),
                        Slot::List(_) => {
                            let pt = self.ptr_ty;
                            self.call_rt(fnptr!(abi::rt_list_eq), &[pt, pt], &[types::I8], &[xa[k], xb[k]])[0]
                        }
                        _ => self.b.ins().icmp(IntCC::Equal, xa[k], xb[k]),
                    };
                    acc = self.b.ins().band(acc, e);
                }
                self.release_later(ra);
                self.release_later(rb);
                if op == BinOp::Ne {
                    acc = self.b.ins().bxor_imm_u(acc, 1);
                }
                acc
            }
        }
    }

    /// Exact `i op f` for an int `i` and a float `f`.
    fn mixed_cmp(&mut self, op: BinOp, i: V, f: V) -> V {
        let fi = self.b.ins().fcvt_from_sint(types::F64, i);
        let ne = self.b.ins().fcmp(FloatCC::NotEqual, fi, f);
        let by_float = self.b.ins().fcmp(float_cc(op), fi, f);
        let big = self.b.ins().f64const(crate::num::TWO_63);
        let is_big = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, f, big);
        let ft = self.b.ins().fcvt_to_sint_sat(types::I64, f);
        let by_int = self.b.ins().icmp(int_cc(op), i, ft);
        // f >= 2**63 > every i64: i < f.
        let big_res = self.b.ins().iconst(types::I8, matches!(op, BinOp::Lt | BinOp::Le | BinOp::Ne) as i64);
        let exact = self.b.ins().select(is_big, big_res, by_int);
        self.b.ins().select(ne, by_float, exact)
    }

    /// Non-f64-valued unary ops (f64-valued ones go through `fexpr`).
    fn unary(&mut self, op: UnOp, t: Ty, v: V, line: Line) -> V {
        match (op, t) {
            (UnOp::Neg, Ty::I64) => {
                let z = self.b.ins().iconst(types::I64, 0);
                let (r, of) = self.b.ins().ssub_overflow(z, v);
                self.fail_if(of, ErrorKind::IntOverflow, line);
                r
            }
            (UnOp::Abs, Ty::I64) => {
                let is_min = self.b.ins().icmp_imm_s(IntCC::Equal, v, i64::MIN);
                self.fail_if(is_min, ErrorKind::IntOverflow, line);
                self.b.ins().iabs(v)
            }
            (UnOp::BitNot, _) => self.b.ins().bnot(v),
            (UnOp::Not, _) => self.b.ins().bxor_imm_u(v, 1),
            (UnOp::FloatToInt | UnOp::Round, _) => {
                let v = if op == UnOp::Round { self.b.ins().nearest(v) } else { v };
                let lo = self.b.ins().f64const(-crate::num::TWO_63);
                let hi = self.b.ins().f64const(crate::num::TWO_63);
                let a = self.b.ins().fcmp(FloatCC::GreaterThanOrEqual, v, lo);
                let b = self.b.ins().fcmp(FloatCC::LessThan, v, hi);
                let ok = self.b.ins().band(a, b);
                self.fail_unless(ok, ErrorKind::IntOverflow, line);
                self.b.ins().fcvt_to_sint_sat(types::I64, v)
            }
            _ => unreachable!("f64-valued unary ops are lowered by fexpr"),
        }
    }

    /// `(t + e1 + ... + en) % c` where the range facts prove `0 <= t < c` for a local `t` and
    /// `e1..en >= 0`: an accumulator kept below a modulus (`total = (total + x) % c`). Then
    /// `(e1 + ... + en) % c` does not depend on `t`, and the result is `t + that`, minus `c`
    /// when it reaches `c`: the expensive remainder leaves the loop-carried chain through `t`.
    /// The checks stay exact: with non-negative terms every partial sum of the original is at
    /// most the full sum, so it overflows exactly when `e1 + ... + en` or `t + (e1 + ... + en)`
    /// does (IntOverflow at the same line, as before); the terms are pure integer arithmetic of
    /// this line, evaluated in their original order. `None`: not this pattern.
    fn mod_accumulate(&mut self, a: &Expr, b: &Expr, line: Line) -> Option<V> {
        let ExprKind::I64(c) = self.resolve(b).kind else { return None };
        // t + (s % c) < 2c must fit, and a modulus of 1 or less is not worth it.
        if c < 2 || c > i64::MAX / 2 || type_of(self.m, self.f, a) != Some(Ty::I64) {
            return None;
        }
        fn terms<'e>(e: &'e Expr, line: Line, out: &mut Vec<&'e Expr>) {
            match &e.kind {
                ExprKind::Binary(BinOp::Add, x, y) if e.line == line => {
                    terms(x, line, out);
                    terms(y, line, out);
                }
                _ => out.push(e),
            }
        }
        let mut leaves = Vec::new();
        terms(a, line, &mut leaves);
        if leaves.len() < 2 {
            return None;
        }
        let facts = &self.integer_facts;
        let acc = leaves.iter().position(|l| matches!(l.kind, ExprKind::Local(_)) && {
            let r = facts.get(l);
            r.lo >= 0 && r.hi < c
        })?;
        let ExprKind::Local(t) = leaves[acc].kind else { return None };
        if self.f.local_ty(t) != Ty::I64 || !leaves.iter().all(|l| facts.get(l).lo >= 0 && self.pure_int(l, line)) {
            return None;
        }
        // s = e1 + ... + en, in order, overflow-checked.
        let mut flag: Option<V> = None;
        let mut sum: Option<(V, Range)> = None;
        for (k, l) in leaves.iter().enumerate() {
            if k == acc {
                continue;
            }
            let r = self.integer_facts.get(l);
            let v = self.scalar(l);
            sum = Some(match sum {
                None => (v, r),
                Some((sv, sr)) => {
                    let (nv, of) = self.integer_op(BinOp::Add, sv, v, None, (sr, r));
                    if let Some(of) = of {
                        flag = Some(match flag { Some(f) => self.b.ins().bor(f, of), None => of });
                    }
                    (nv, Range { lo: sr.lo.saturating_add(r.lo), hi: sr.hi.saturating_add(r.hi) })
                }
            });
        }
        let (sv, sr) = sum?;
        let tv = self.use_local(t)[0];
        let tr = self.integer_facts.get(leaves[acc]);
        let (_, of) = self.integer_op(BinOp::Add, tv, sv, None, (tr, sr));
        for f in [of].into_iter().flatten() {
            flag = Some(match flag { Some(g) => self.b.ins().bor(g, f), None => f });
        }
        if let Some(f) = flag {
            self.fail_if(f, ErrorKind::IntOverflow, line);
        }
        // s % c (s >= 0): off the chain through t.
        let rem = if sr.hi < c {
            sv
        } else if c & (c - 1) == 0 {
            self.b.ins().band_imm_s(sv, c - 1)
        } else {
            let q = self.udiv_const(sv, c);
            let back = self.b.ins().imul_imm_s(q, c);
            self.b.ins().isub(sv, back)
        };
        let u = self.b.ins().iadd(tv, rem);
        let wrap = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThanOrEqual, u, c);
        let down = self.b.ins().iadd_imm_s(u, -c);
        Some(self.b.ins().select(wrap, down, u))
    }

    /// `a % b` read from a loop-carried remainder ([`Induction`]) of an enclosing counted loop.
    /// The product `var * k` is not computed, but its overflow check is kept exactly: it
    /// overflows iff `var > i64::MAX / k` (`var >= 0`), with the same deferral as `owned`
    /// gives the operand (IntOverflow at the operand's line).
    fn induction_rem(&mut self, a: &Expr, b: &Expr) -> Option<V> {
        let ExprKind::I64(c) = self.resolve(b).kind else { return None };
        let a = self.resolve(a);
        let (l, k, x) = match &a.kind {
            ExprKind::Local(l) => (*l, 1, a),
            ExprKind::Binary(BinOp::Mul, x, y) => match (&self.resolve(x).kind, &self.resolve(y).kind) {
                (ExprKind::Local(l), ExprKind::I64(k)) => (*l, *k, &**x),
                (ExprKind::I64(k), ExprKind::Local(l)) => (*l, *k, &**y),
                _ => return None,
            },
            _ => return None,
        };
        let ind = *self.inductions.iter().rev().find(|d| d.var == l && d.k == k && d.c == c)?;
        // The operand `var * k` of `owned`: same overflow flag, same pending-flag handling.
        let line = a.line;
        if !checked_tree(a, line) {
            return None;
        }
        let flag = if k >= 2 && self.integer_facts.get(x).hi > i64::MAX / k {
            let v = self.use_local(l)[0];
            Some(self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, v, i64::MAX / k))
        } else {
            None
        };
        let overflow = match (self.pending_overflow.take(), flag) {
            (Some((p, _)), Some(f)) => Some(self.b.ins().bor(p, f)),
            (Some((p, _)), None) => Some(p),
            (None, f) => f,
        };
        if let Some(overflow) = overflow {
            if self.deferred_overflow { self.pending_overflow = Some((overflow, line)); }
            else { self.fail_if(overflow, ErrorKind::IntOverflow, line); }
        }
        Some(self.b.use_var(ind.r))
    }

    /// `e` is integer arithmetic of `line` that can fail only with IntOverflow: literals, int
    /// locals, `+ - *`, negation, and `%`/`//` by positive constants.
    fn pure_int(&self, e: &Expr, line: Line) -> bool {
        if e.line != line {
            return false;
        }
        match &e.kind {
            ExprKind::I64(_) => true,
            ExprKind::Local(l) => self.f.local_ty(*l) == Ty::I64,
            ExprKind::Binary(BinOp::Add | BinOp::Sub | BinOp::Mul, x, y) => self.pure_int(x, line) && self.pure_int(y, line),
            ExprKind::Binary(BinOp::Mod | BinOp::FloorDiv, x, y) => {
                matches!(self.resolve(y).kind, ExprKind::I64(k) if k > 0) && self.pure_int(x, line)
            }
            ExprKind::Unary(UnOp::Neg, x) => self.pure_int(x, line),
            _ => false,
        }
    }

    /// `x / k` for a dividend proven non-negative and a constant `k >= 2` that is not a power
    /// of two: one multiply-high and one shift (no division, no zero or sign checks).
    fn udiv_const(&mut self, x: V, k: i64) -> V {
        let m = crate::divmagic::UMagic::new(k as u64, 63);
        debug_assert!(!m.add);
        let mul = self.b.ins().iconst(types::I64, m.mul as i64);
        let t = self.b.ins().umulhi(x, mul);
        if m.shift == 0 { t } else { self.b.ins().ushr_imm_u(t, m.shift as i64) }
    }

    /// Int-valued binary ops on i64 (and `i64 / i64 -> f64`).
    fn binary_int(&mut self, op: BinOp, x: V, y: V, const_rhs: Option<i64>, ranges: (Range, Range), line: Line) -> V {
        let safe_divisor = matches!(const_rhs, Some(k) if k != 0 && k != -1);
        let pt = self.ptr_ty;
        match op {
            BinOp::Add | BinOp::Sub | BinOp::Mul => {
                let (r, of) = self.integer_op(op, x, y, const_rhs, ranges);
                if let Some(of) = of { self.fail_if(of, ErrorKind::IntOverflow, line); }
                r
            }
            BinOp::Div => {
                if const_rhs.is_none_or(|k| k == 0) {
                    let z = self.b.ins().icmp_imm_s(IntCC::Equal, y, 0);
                    self.fail_if(z, ErrorKind::DivByZero, line);
                }
                // Both in [-2**53, 2**53]: one f64 division is exact-then-rounded.
                let lim = 1i64 << 53;
                let xs = self.b.ins().iadd_imm_s(x, lim);
                let ys = self.b.ins().iadd_imm_s(y, lim);
                let xok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThanOrEqual, xs, 2 * lim);
                let yok = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThanOrEqual, ys, 2 * lim);
                let fast = self.b.ins().band(xok, yok);
                let fb = self.b.create_block();
                let sb = self.b.create_block();
                self.b.set_cold_block(sb);
                let merge = self.b.create_block();
                let r = self.b.append_block_param(merge, types::F64);
                self.b.ins().brif(fast, fb, &[], sb, &[]);
                self.b.switch_to_block(fb);
                let fx = self.b.ins().fcvt_from_sint(types::F64, x);
                let fy = self.b.ins().fcvt_from_sint(types::F64, y);
                let q = self.b.ins().fdiv(fx, fy);
                self.b.ins().jump(merge, &[BlockArg::Value(q)]);
                self.b.switch_to_block(sb);
                let q = self.call_rt(fnptr!(runtime::rt_int_truediv), &[types::I64, types::I64], &[types::F64], &[x, y])[0];
                self.b.ins().jump(merge, &[BlockArg::Value(q)]);
                self.b.switch_to_block(merge);
                r
            }
            BinOp::FloorDiv if matches!(const_rhs, Some(k) if k > 0) => {
                let k = const_rhs.unwrap();
                if k & (k - 1) != 0 && ranges.0.lo >= 0 {
                    // A non-negative dividend: the unsigned quotient is the floored one.
                    self.udiv_const(x, k)
                } else if k & (k - 1) == 0 {
                    // Floor division by 2**s is an arithmetic shift.
                    self.b.ins().sshr_imm_u(x, k.trailing_zeros() as i64)
                } else {
                    // Truncating quotient (a multiply by a constant), corrected when the
                    // remainder is negative.
                    let q = self.b.ins().sdiv_imm_s(x, k);
                    let back = self.b.ins().imul_imm_s(q, k);
                    let r = self.b.ins().isub(x, back);
                    let adj = self.b.ins().sshr_imm_u(r, 63);
                    self.b.ins().iadd(q, adj)
                }
            }
            BinOp::Mod if matches!(const_rhs, Some(k) if k > 0) => {
                let k = const_rhs.unwrap();
                if k & (k - 1) != 0 && ranges.0.lo >= 0 {
                    // A non-negative dividend: the remainder is already Python's (no sign fix).
                    let q = self.udiv_const(x, k);
                    let back = self.b.ins().imul_imm_s(q, k);
                    self.b.ins().isub(x, back)
                } else if k & (k - 1) == 0 {
                    self.b.ins().band_imm_s(x, k - 1)
                } else {
                    let q = self.b.ins().sdiv_imm_s(x, k);
                    let back = self.b.ins().imul_imm_s(q, k);
                    let r = self.b.ins().isub(x, back);
                    let neg = self.b.ins().sshr_imm_u(r, 63);
                    let add = self.b.ins().band_imm_s(neg, k);
                    self.b.ins().iadd(r, add)
                }
            }
            BinOp::FloorDiv => {
                if !safe_divisor {
                    let z = self.b.ins().icmp_imm_s(IntCC::Equal, y, 0);
                    self.fail_if(z, ErrorKind::DivByZero, line);
                    let a = self.b.ins().icmp_imm_s(IntCC::Equal, x, i64::MIN);
                    let b = self.b.ins().icmp_imm_s(IntCC::Equal, y, -1);
                    let both = self.b.ins().band(a, b);
                    self.fail_if(both, ErrorKind::IntOverflow, line);
                }
                let q = self.b.ins().sdiv(x, y);
                let r = self.b.ins().srem(x, y);
                // Round toward -inf: q - 1 when the remainder is non-zero and signs differ.
                let s = self.b.ins().bxor(r, y);
                let neg = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, s, 0);
                let nz = self.b.ins().icmp_imm_s(IntCC::NotEqual, r, 0);
                let adj = self.b.ins().band(neg, nz);
                let adj = self.b.ins().uextend(types::I64, adj);
                self.b.ins().isub(q, adj)
            }
            BinOp::Mod => {
                let r = if safe_divisor {
                    self.b.ins().srem(x, y)
                } else {
                    let z = self.b.ins().icmp_imm_s(IntCC::Equal, y, 0);
                    self.fail_if(z, ErrorKind::ModByZero, line);
                    // x % -1 == 0 (avoids the MIN % -1 hardware fault).
                    let m1 = self.b.ins().icmp_imm_s(IntCC::Equal, y, -1);
                    let one = self.b.ins().iconst(types::I64, 1);
                    let d = self.b.ins().select(m1, one, y);
                    self.b.ins().srem(x, d)
                };
                // Sign of the divisor: r + y when the remainder is non-zero and signs differ.
                let s = self.b.ins().bxor(r, y);
                let neg = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, s, 0);
                let nz = self.b.ins().icmp_imm_s(IntCC::NotEqual, r, 0);
                let adj = self.b.ins().band(neg, nz);
                let ry = self.b.ins().iadd(r, y);
                self.b.ins().select(adj, ry, r)
            }
            BinOp::Pow | BinOp::Shl => {
                let f = if op == BinOp::Pow { fnptr!(runtime::rt_int_pow) } else { fnptr!(runtime::rt_int_shl) };
                let r = self.call_rt(f, &[pt, types::I64, types::I64], &[types::I64], &[self.ctx, x, y])[0];
                self.check_flag(line);
                r
            }
            BinOp::Shr => {
                let neg = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, y, 0);
                self.fail_if(neg, ErrorKind::NegativeShift, line);
                let big = self.b.ins().icmp_imm_s(IntCC::SignedGreaterThan, y, 63);
                let c63 = self.b.ins().iconst(types::I64, 63);
                let amt = self.b.ins().select(big, c63, y);
                self.b.ins().sshr(x, amt)
            }
            BinOp::BitAnd => self.b.ins().band(x, y),
            BinOp::BitOr => self.b.ins().bor(x, y),
            BinOp::BitXor => self.b.ins().bxor(x, y),
            BinOp::Min => {
                let c = self.b.ins().icmp(IntCC::SignedLessThan, y, x);
                self.b.ins().select(c, y, x)
            }
            BinOp::Max => {
                let c = self.b.ins().icmp(IntCC::SignedGreaterThan, y, x);
                self.b.ins().select(c, y, x)
            }
            _ => unreachable!("verified: {op:?} is not an int-valued op"),
        }
    }
}

fn int_cc(op: BinOp) -> IntCC {
    match op {
        BinOp::Eq => IntCC::Equal,
        BinOp::Ne => IntCC::NotEqual,
        BinOp::Lt => IntCC::SignedLessThan,
        BinOp::Le => IntCC::SignedLessThanOrEqual,
        BinOp::Gt => IntCC::SignedGreaterThan,
        BinOp::Ge => IntCC::SignedGreaterThanOrEqual,
        _ => unreachable!("not a comparison"),
    }
}

fn float_cc(op: BinOp) -> FloatCC {
    match op {
        BinOp::Eq => FloatCC::Equal,
        BinOp::Ne => FloatCC::NotEqual,
        BinOp::Lt => FloatCC::LessThan,
        BinOp::Le => FloatCC::LessThanOrEqual,
        BinOp::Gt => FloatCC::GreaterThan,
        BinOp::Ge => FloatCC::GreaterThanOrEqual,
        _ => unreachable!("not a comparison"),
    }
}

/// Options for one call.
pub struct CallOptions {
    /// Capture `print_*` output into `output` instead of writing to stdout.
    pub capture_output: bool,
    pub output: Vec<String>,
    /// Passed to host functions as `RtCtx::user`.
    pub user: *mut c_void,
    /// Bytes of stack the call may use below the current stack pointer (`None`: the Jit default).
    pub stack_budget: Option<usize>,
    /// Initial depth for a call from a VM frame.
    pub initial_depth: u32,
    /// Optional cold-tier state. It must cover every function and outlive this call.
    pub tier: Option<std::ptr::NonNull<runtime::TierState>>,
    /// Sandbox fuel refill for code compiled with `Jit::fuel_checks` (`None`: unmetered).
    pub fuel: Option<runtime::FuelRefill>,
    /// Out: fuel left over from the last grant when the call returned (refund it).
    pub fuel_left: i64,
}

impl Default for CallOptions {
    fn default() -> Self {
        CallOptions { capture_output: false, output: Vec::new(), user: std::ptr::null_mut(), stack_budget: None, initial_depth: 0, tier: None, fuel: None, fuel_left: 0 }
    }
}

impl CallOptions {
    pub fn capture() -> CallOptions {
        CallOptions { capture_output: true, ..Default::default() }
    }
}

/// Machine code for one module. Dropping it frees the code.
struct Signatures {
    params: Vec<Ty>,
    entries: Vec<(std::ops::Range<usize>,Option<Ty>)>,
}
impl Signatures {
    fn new(module: &Module) -> Self {
        let mut params=Vec::with_capacity(module.funcs.iter().map(|f| f.n_params).sum());
        let entries=module.funcs.iter().map(|f| {
            let start=params.len(); params.extend(f.locals[..f.n_params].iter().map(|local| local.ty));
            (start..params.len(),f.ret)
        }).collect();
        Self { params,entries }
    }
    fn get(&self, id: usize) -> (&[Ty],&Option<Ty>) {
        let (range,ret)=&self.entries[id]; (&self.params[range.clone()],ret)
    }
}

pub struct CompiledModule {
    module: Option<JITModule>,
    _cached_memory: Option<std::sync::Arc<crate::cache::SharedCode>>,
    entries: Vec<usize>,
    functions: Vec<usize>,
    names: std::sync::OnceLock<HashMap<String, usize>>,
    sigs: Signatures,
    borrowed_params: Vec<Vec<bool>>,
    func_names: Vec<String>,
    compile_time: Duration,
    cache_probe_time: Duration,
    cache_hit: bool,
    code_size: usize,
    stack_budget: usize,
    tys: Types,
    requires_tier: bool,
}

type EntryFn = unsafe extern "C" fn(*mut RtCtx, *const u64, *mut u64);

impl CompiledModule {
    /// Internal ABI addresses, for a tier table whose code owners remain live.
    pub fn function_addresses(&self) -> &[usize] { &self.functions }
    pub fn cache_hit(&self) -> bool { self.cache_hit }
    /// Wall time of `Jit::compile` (verify + lower + Cranelift codegen + finalize).
    pub fn compile_time(&self) -> Duration {
        self.compile_time
    }
    /// Included in compile_time: an unsuccessful preferred-tier cache probe.
    pub fn cache_probe_time(&self) -> Duration { self.cache_probe_time }

    /// Bytes of machine code for the IR functions (excluding entry trampolines).
    pub fn code_size(&self) -> usize {
        self.code_size
    }

    pub fn call(&self, name: &str, args: &[Value]) -> Result<Value, CallError> {
        self.call_with(name, args, &mut CallOptions::default())
    }

    /// Call a function. Arguments are copied in (lists are built, handles and tensors are
    /// retained); the result is copied out (a returned handle or tensor carries one reference
    /// that the caller owns).
    pub fn call_with(&self, name: &str, args: &[Value], opts: &mut CallOptions) -> Result<Value, CallError> {
        if self.requires_tier && opts.tier.is_none() { return Err(CallError::BadArguments("cold tier requires a live TierState".into())); }
        let names=self.names.get_or_init(|| self.func_names.iter().enumerate().map(|(id,name)| (name.clone(),id)).collect());
        let idx = *names.get(name).ok_or_else(|| CallError::NoSuchFunction(name.to_string()))?;
        let (params, ret) = self.sigs.get(idx);
        if params.len() != args.len() {
            return Err(CallError::BadArguments(format!("'{name}' takes {} arguments, got {}", params.len(), args.len())));
        }
        let m = &self.tys.m;
        for (i, (p, a)) in params.iter().zip(args).enumerate() {
            let ok = a.has_type(m, *p) && self.args_ok(*p, a);
            if !ok {
                return Err(CallError::BadArguments(format!(
                    "argument {} of '{name}' must be a {} (finite or inf floats, non-null handles), got {a:?}",
                    i + 1,
                    m.ty_name(*p)
                )));
            }
        }
        let mut raw = Vec::new();
        for (p, a) in params.iter().zip(args) {
            if let Err(e) = self.to_slots(*p, a, &mut raw) {
                // Release what was built so far.
                let mut k = 0;
                for q in params {
                    let n = self.tys.slots(*q).len();
                    if k + n > raw.len() {
                        break;
                    }
                    unsafe { self.release_raw(*q, &raw[k..k + n]) };
                    k += n;
                }
                return Err(CallError::BadArguments(e));
            }
        }
        let nret = ret.map(|t| self.tys.slots(t).len()).unwrap_or(0);
        let mut out = vec![0u64; nret.max(1)];
        let budget = opts.stack_budget.unwrap_or(self.stack_budget);
        let limit = runtime::approx_sp().saturating_sub(budget);
        let mut ctx = RtCtx::new(limit, opts.capture_output, opts.user);
        ctx.depth = opts.initial_depth;
        ctx.tier = opts.tier.map_or(std::ptr::null_mut(), |p| p.as_ptr());
        if let Some(refill) = opts.fuel {
            ctx.fuel = 0;
            ctx.fuel_refill = Some(refill);
        }
        let f: EntryFn = unsafe { std::mem::transmute(self.entries[idx]) };
        struct PoolGuard(Option<bool>);
        impl Drop for PoolGuard {
            fn drop(&mut self) {
                if let Some(prev) = self.0 {
                    abi::set_list_pool_enabled(prev);
                }
            }
        }
        let _pool_guard = PoolGuard(opts.fuel.is_some().then(|| abi::set_list_pool_enabled(false)));
        unsafe { f(&mut ctx, raw.as_ptr(), out.as_mut_ptr()) };
        let mut k = 0;
        for (p, &is_borrowed) in params.iter().zip(&self.borrowed_params[idx]) {
            let n = self.tys.slots(*p).len();
            if is_borrowed {
                unsafe { self.release_raw(*p, &raw[k..k + n]) };
            }
            k += n;
        }
        opts.fuel_left = if opts.fuel.is_some() { ctx.fuel.max(0) } else { 0 };
        if let Some(o) = ctx.output.take() {
            opts.output.extend(o);
        }
        if ctx.has_error != 0 {
            let kind = ErrorKind::from_code(ctx.err_kind);
            return Err(CallError::Runtime(RuntimeError {
                kind,
                line: ctx.err_line,
                func: self.func_names.get(ctx.err_func as usize).cloned().unwrap_or_default(),
                message: ctx.host_msg.take().unwrap_or_else(|| kind.message().to_string()),
            }));
        }
        Ok(match ret {
            None => Value::Unit,
            Some(t) => {
                let v = unsafe { self.from_slots(*t, &out[..nret]) };
                unsafe { self.release_raw(*t, &out[..nret]) };
                v
            }
        })
    }

    /// Tensor arguments must match the declared dtype and rank.
    fn args_ok(&self, t: Ty, v: &Value) -> bool {
        let m = &self.tys.m;
        match (t, v) {
            (Ty::Tensor(d, r), Value::Tensor(p)) => {
                *p != 0 && {
                    let desc = unsafe { &*(*p as *const TensorDesc) };
                    desc.dtype == d as u32 && desc.rank == r as u32
                }
            }
            (Ty::Handle(_), Value::Handle(p)) => *p != 0,
            (Ty::Rec(_), Value::Rec(vs)) => m.fields(t).iter().zip(vs).all(|(ft, fv)| self.args_ok(*ft, fv)),
            (Ty::List(e), Value::List(vs)) => vs.iter().all(|x| self.args_ok(m.ty(e), x)),
            (Ty::Opt(e), Value::Opt(Some(x))) => self.args_ok(m.ty(e), x),
            _ => true,
        }
    }

    /// Append the owned slots of `v` (of type `t`) to `out`.
    fn to_slots(&self, t: Ty, v: &Value, out: &mut Vec<u64>) -> Result<(), String> {
        let m = &self.tys.m;
        match (t, v) {
            (Ty::I64, Value::I64(x)) => out.push(*x as u64),
            (Ty::F64, Value::F64(x)) => out.push(x.to_bits()),
            (Ty::Bool, Value::Bool(x)) => out.push(*x as u64),
            (Ty::Rec(_), Value::Rec(vs)) => {
                for (ft, fv) in m.fields(t).iter().zip(vs) {
                    self.to_slots(*ft, fv, out)?;
                }
            }
            (Ty::List(e), Value::List(vs)) => {
                let elem = m.ty(e);
                let info = self.tys.info(elem);
                let p = abi::list_alloc(info, vs.len());
                if p.is_null() {
                    return Err("list too big".into());
                }
                let sl = self.tys.slots(elem);
                let (offs, _) = layout::mem_layout(&sl);
                for (k, x) in vs.iter().enumerate() {
                    let mut tmp = Vec::new();
                    self.to_slots(elem, x, &mut tmp)?;
                    unsafe {
                        let base = abi::elem_ptr(p, k);
                        for ((s, o), bits) in sl.iter().zip(&offs).zip(&tmp) {
                            if s.size() == 1 {
                                *base.add(*o) = *bits as u8;
                            } else {
                                *(base.add(*o) as *mut u64) = *bits;
                            }
                        }
                    }
                }
                out.push(p as u64);
            }
            (Ty::Opt(e), Value::Opt(x)) => match x {
                None => {
                    out.push(0);
                    out.extend(std::iter::repeat_n(0, self.tys.slots(m.ty(e)).len()));
                }
                Some(x) => {
                    out.push(1);
                    self.to_slots(m.ty(e), x, out)?;
                }
            },
            (Ty::Handle(h), Value::Handle(p)) => {
                unsafe { abi::retain_slot(self.tys.handle_kind(h), *p as *mut c_void) };
                out.push(*p as u64);
            }
            (Ty::Tensor(..), Value::Tensor(p)) => {
                unsafe { abi::retain_slot(SlotKind::Tensor, *p as *mut c_void) };
                out.push(*p as u64);
            }
            _ => return Err(format!("{v:?} is not a {}", m.ty_name(t))),
        }
        Ok(())
    }

    /// Read a value from slots without consuming them (handles/tensors are retained for the
    /// returned value).
    unsafe fn from_slots(&self, t: Ty, s: &[u64]) -> Value {
        let m = &self.tys.m;
        match t {
            Ty::I64 => Value::I64(s[0] as i64),
            Ty::F64 => Value::F64(f64::from_bits(s[0])),
            Ty::Bool => Value::Bool(s[0] & 0xff != 0),
            Ty::Rec(_) => {
                let mut k = 0;
                let mut vs = Vec::new();
                for ft in m.fields(t) {
                    let n = self.tys.slots(ft).len();
                    vs.push(self.from_slots(ft, &s[k..k + n]));
                    k += n;
                }
                Value::Rec(vs)
            }
            Ty::List(e) => {
                let elem = m.ty(e);
                let p = s[0] as *mut ListHdr;
                let sl = self.tys.slots(elem);
                let (offs, _) = layout::mem_layout(&sl);
                let mut vs = Vec::with_capacity((*p).len as usize);
                for k in 0..(*p).len as usize {
                    let base = abi::elem_ptr(p, k);
                    let bits: Vec<u64> = sl
                        .iter()
                        .zip(&offs)
                        .map(|(sk, o)| if sk.size() == 1 { *base.add(*o) as u64 } else { *(base.add(*o) as *const u64) })
                        .collect();
                    vs.push(self.from_slots(elem, &bits));
                }
                Value::List(vs)
            }
            Ty::Opt(e) => {
                if s[0] & 0xff == 0 {
                    Value::Opt(None)
                } else {
                    Value::Opt(Some(Box::new(self.from_slots(m.ty(e), &s[1..]))))
                }
            }
            Ty::Handle(h) => {
                abi::retain_slot(self.tys.handle_kind(h), s[0] as *mut c_void);
                Value::Handle(s[0] as usize)
            }
            Ty::Tensor(..) => {
                abi::retain_slot(SlotKind::Tensor, s[0] as *mut c_void);
                Value::Tensor(s[0] as usize)
            }
        }
    }

    /// Release the references held by raw slots of type `t`.
    unsafe fn release_raw(&self, t: Ty, s: &[u64]) {
        for (sl, bits) in self.tys.slots(t).iter().zip(s) {
            if sl.is_rc() {
                abi::release_slot(self.tys.kind(*sl), *bits as *mut c_void);
            }
        }
    }

    /// Call a function whose parameters are all `i64` and that returns `i64`.
    pub fn call_i64(&self, name: &str, args: &[i64]) -> Result<i64, CallError> {
        let vals: Vec<Value> = args.iter().map(|v| Value::I64(*v)).collect();
        match self.call(name, &vals)? {
            Value::I64(v) => Ok(v),
            other => Err(CallError::BadArguments(format!("'{name}' returned {other:?}, not i64"))),
        }
    }

    /// Call a function whose parameters are all `f64` and that returns `f64`.
    pub fn call_f64(&self, name: &str, args: &[f64]) -> Result<f64, CallError> {
        let vals: Vec<Value> = args.iter().map(|v| Value::F64(*v)).collect();
        match self.call(name, &vals)? {
            Value::F64(v) => Ok(v),
            other => Err(CallError::BadArguments(format!("'{name}' returned {other:?}, not f64"))),
        }
    }
}

impl Drop for CompiledModule {
    fn drop(&mut self) {
        if let Some(m) = self.module.take() {
            // Safe: no function pointer from this module escapes `call_with`.
            unsafe { m.free_memory() };
        }
    }
}

struct Symbols {
    ids: HashMap<usize, DataId>, names: Vec<String>, addresses: Vec<usize>, declared: usize,
}
impl Symbols {
    fn add(&mut self, name: String, address: usize) {
        if self.ids.contains_key(&address) { return; }
        self.ids.insert(address, DataId::from_u32(self.names.len() as u32));
        self.names.push(name); self.addresses.push(address);
    }
    fn new(jit: &Jit, tys: &Types) -> Self {
        let mut s = Self { ids: HashMap::new(), names: vec![], addresses: vec![], declared: 0 };
        if jit.profiling { s.add("profile::bounds".into(), crate::profiling::bounds as *const () as usize); }
        s.add("abi::rt_axis_error".into(), abi::rt_axis_error as *const () as usize);
        s.add("abi::rt_index_error".into(), abi::rt_index_error as *const () as usize);
        s.add("abi::rt_list_eq".into(), abi::rt_list_eq as *const () as usize);
        s.add("abi::rt_list_free".into(), abi::rt_list_free as *const () as usize);
        s.add("abi::rt_list_grow".into(), abi::rt_list_grow as *const () as usize);
        s.add("abi::rt_list_new".into(), abi::rt_list_new as *const () as usize);
        s.add("abi::rt_list_repeat".into(), abi::rt_list_repeat as *const () as usize);
        s.add("abi::rt_list_unique".into(), abi::rt_list_unique as *const () as usize);
        s.add("abi::rt_tensor_drop".into(), abi::rt_tensor_drop as *const () as usize);
        s.add("abi::rt_tensor_index_error".into(), abi::rt_tensor_index_error as *const () as usize);
        s.add("runtime::rt_atan2".into(), runtime::rt_atan2 as *const () as usize);
        s.add("runtime::rt_cos".into(), runtime::rt_cos as *const () as usize);
        s.add("runtime::rt_error".into(), runtime::rt_error as *const () as usize);
        s.add("runtime::rt_exp".into(), runtime::rt_exp as *const () as usize);
        s.add("runtime::rt_float_pow".into(), runtime::rt_float_pow as *const () as usize);
        s.add("runtime::rt_hypot".into(), runtime::rt_hypot as *const () as usize);
        s.add("runtime::rt_int_pow".into(), runtime::rt_int_pow as *const () as usize);
        s.add("runtime::rt_int_shl".into(), runtime::rt_int_shl as *const () as usize);
        s.add("runtime::rt_int_truediv".into(), runtime::rt_int_truediv as *const () as usize);
        s.add("runtime::rt_ln".into(), runtime::rt_ln as *const () as usize);
        s.add("runtime::rt_log10".into(), runtime::rt_log10 as *const () as usize);
        s.add("runtime::rt_log2".into(), runtime::rt_log2 as *const () as usize);
        s.add("runtime::rt_py_floordiv".into(), runtime::rt_py_floordiv as *const () as usize);
        s.add("runtime::rt_py_fmod".into(), runtime::rt_py_fmod as *const () as usize);
        s.add("runtime::rt_sin".into(), runtime::rt_sin as *const () as usize);
        s.add("runtime::rt_tan".into(), runtime::rt_tan as *const () as usize);
        s.add("runtime::rt_tier_hot".into(), runtime::rt_tier_hot as *const () as usize);
        s.add("runtime::rt_tier_osr".into(), runtime::rt_tier_osr as *const () as usize);
        s.add("runtime::rt_fuel".into(), runtime::rt_fuel as *const () as usize);
        s.add("runtime::ptl_rt_fuel_preserve_all".into(), runtime::ptl_rt_fuel_preserve_all as *const () as usize);
        s.add("runtime::ptl_rt_tier_hot_preserve_all".into(), runtime::ptl_rt_tier_hot_preserve_all as *const () as usize);
        for (id, h) in tys.m.hosts.iter().enumerate() { s.add(format!("host:{id}"), jit.hosts[&h.name].ptr); }
        for (id, (retain, release)) in tys.handles.iter().enumerate() {
            s.add(format!("retain:{id}"), *retain as usize); s.add(format!("release:{id}"), *release as usize);
        }
        let mut guards = jit.entry_guards.iter().collect::<Vec<_>>(); guards.sort_by_key(|(id,_)| **id);
        for (id, ptr) in guards { s.add(format!("guard:{id}"), *ptr as usize); }
        for (id, ty) in tys.m.types.iter().enumerate() {
            s.add(format!("info:{id}"), tys.info(*ty) as *const ElemInfo as usize);
        }
        s
    }
}
