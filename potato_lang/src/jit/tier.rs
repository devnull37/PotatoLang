//! Lazy cold compilation of a reachable call graph, with replacement by the speed tier.
use super::{boundary, hosts, walk, Lowered};
use crate::{error::Diag, yukon::{self, ast as a, hir::Hir}};
use ptl_jit::{
    ir as i, runtime::TierState, CallOptions, Jit, OptLevel,
    RtCtx,
};
use ptl_rt::{
    builtins::{BuiltinContext, Runtime, host::Host},
    Value,
};
use ptl_vm::{NativeExecutor, Outcome, Proto, VmFault};
use std::{
    cell::RefCell, collections::{HashMap, HashSet},
    ptr::NonNull, rc::Rc, time::Duration,
};

#[derive(Debug,Default,Clone)]
pub struct Stats {
    pub cold_compiles: usize,
    pub speed_compiles: usize,
    pub native_calls: usize,
    pub osr_transfers: usize,
    pub fallback: Vec<String>,
    pub compile_time: Duration,
    pub cache_hits: usize,
    /// Included in compile_time, reported separately to distinguish loading from codegen.
    pub cache_load_time: Duration,
    pub background_submitted: usize,
    pub background_pending: usize,
    /// Included in compile_time; elapsed compiler-worker time for completed jobs.
    pub background_time: Duration,
}
pub type SharedStats = Rc<RefCell<Stats>>;

// P4's destructuring IR uses record fields. A list-shaped source must stay in
// bytecode until P4 grows list-unpacking lowering; do not send it to type_of.
fn unpack_target(target: &a::Target, ty: Option<&yukon::hir::Ty>) -> bool {
    match target {
        a::Target::Name(..) => true,
        a::Target::Tuple(xs, _) => match ty {
            Some(yukon::hir::Ty::Tuple(ts)) if xs.len() == ts.len() =>
                xs.iter().zip(ts).all(|(x, t)| unpack_target(x, Some(t))),
            _ => false,
        },
    }
}
fn unpack_expr(target: &a::Expr, ty: Option<&yukon::hir::Ty>) -> bool {
    match &target.kind {
        a::ExprKind::Tuple(xs) | a::ExprKind::List(xs) => match ty {
            Some(yukon::hir::Ty::Tuple(ts)) if xs.len() == ts.len() =>
                xs.iter().zip(ts).all(|(x, t)| unpack_expr(x, Some(t))),
            _ => false,
        },
        _ => true,
    }
}
fn unsupported_unpack(hir: &Hir, body: &[a::Stmt]) -> Option<a::Pos> {
    use a::StmtKind as S;
    for s in body {
        match &s.kind {
            S::Bind { target, value, .. } if !unpack_target(target, hir.expression_type(value.pos)) => return Some(s.pos),
            S::Assign { target, value } if !unpack_expr(target, hir.expression_type(value.pos)) => return Some(s.pos),
            S::For { target, iter, body } => {
                let el = match hir.expression_type(iter.pos) {
                    Some(yukon::hir::Ty::List(t)) => Some(t.as_ref()),
                    _ => None,
                };
                if !unpack_target(target, el) { return Some(s.pos); }
                if let Some(p) = unsupported_unpack(hir, body) { return Some(p); }
            }
            S::While { body, .. } | S::Fn { body, .. } | S::Test { body, .. } => {
                if let Some(p) = unsupported_unpack(hir, body) { return Some(p); }
            }
            S::If { arms, otherwise } => {
                for arm in arms {
                    if let Some(p) = unsupported_unpack(hir, &arm.body) { return Some(p); }
                }
                if let Some(p) = otherwise.as_deref().and_then(|b| unsupported_unpack(hir, b)) { return Some(p); }
            }
            _ => {}
        }
    }
    None
}
pub(crate) fn lower_safe(hir: &Hir) -> Result<Lowered, super::LowerError> {
    let specialized = super::specialize::narrow(hir);
    let hir = specialized.as_ref().unwrap_or(hir);
    let rejected = hir.program.body.iter().filter_map(|s| match &s.kind {
        a::StmtKind::Fn { name, body, .. } => unsupported_unpack(hir, body)
            .map(|p| (name.clone(), (p, "list destructuring requires VM fallback")))
            .or_else(|| super::semantics::function(hir, s).map(|p|
                (name.clone(), (p, "numeric representation requires VM fallback")))),
        _ => None,
    }).collect::<HashMap<_, _>>();
    if rejected.is_empty() { return super::lower_hir(hir); }
    let mut candidate = hir.clone();
    for s in &mut candidate.program.body {
        if let a::StmtKind::Fn { name, body, .. } = &mut s.kind {
            if let Some((pos, _)) = rejected.get(name) {
                *body = vec![a::Stmt { pos: *pos, kind: a::StmtKind::Error }];
            }
        }
    }
    let mut lowered = super::lower_hir(&candidate)?;
    for f in &mut lowered.fallback {
        if let Some((_, reason)) = rejected.get(&f.name) { f.error.reason = (*reason).into(); }
    }
    Ok(lowered)
}
pub(super) struct HotState {
    module: std::sync::Arc<i::Module>,
    jit: Jit,
    speed: Option<crate::vm::threads::Code>,
    calls: Vec<u32>,
    loops: Vec<u32>,
    functions: Vec<usize>,
    stats: SharedStats,
    background: bool,
    pending: Option<ptl_jit::background::Pending>,
    requested: bool,
}
struct Group {
    module: std::sync::Arc<i::Module>,
    cold: crate::vm::threads::Code,
    hot: Box<HotState>,
    state: Box<TierState>,
    entries: Vec<usize>,
}
impl Group {
    fn compile(lower: &Lowered, root: i::FuncId, stats: SharedStats,
        background: bool, cache_dir: Option<std::path::PathBuf>, file: &str)
        -> Result<Self, String> {
        let mut seen = HashSet::new();
        let mut todo = vec![root];
        while let Some(id) = todo.pop() {
            if seen.insert(id) {
                ptl_jit::cache::inspect_block(&lower.module.func(id).body,
                    &mut |e|
                            if let i::ExprKind::Call(id, _) = e.kind {
                                todo.push(id);
                            });
            }
        }
        let mut entries =
            seen.into_iter().map(|id| id.0 as usize).collect::<Vec<_>>();
        entries.sort();
        let mut module =
            i::Module {
                funcs: vec![],
                hosts: lower.module.hosts.clone(),
                records: lower.module.records.clone(),
                types: lower.module.types.clone(),
                handles: lower.module.handles.clone(),
            };
        let mut remap = vec![None;lower.module.funcs.len()];
        for (new, old) in entries.iter().enumerate() {
            remap[*old] = Some(i::FuncId(new as u32));
        }
        module.funcs =
            entries.iter().map(|k|
                        {
                            let mut f = lower.module.funcs[*k].clone();
                            walk::remap_block(&mut f.body, &remap);
                            f
                        }).collect();
        // Keep host IDs stable; only imports used by this group need adapters.
        let mut used = HashSet::new();
        for f in &mut module.funcs {
            walk::visit_block(&mut f.body,
                &mut |e|
                        if let i::ExprKind::CallHost(id, _) = e.kind {
                            used.insert(id.0 as usize);
                        });
        }
        for k in &used {
            let name = lower.hosts[*k].operation.split('[').next().unwrap();
            if module.hosts[*k].ret == Some(i::Ty::F64)
                && lower.hosts[*k].tensor.is_none()
                && !(name == "float" || name.starts_with("math.")
                    || name.starts_with("random.") || name.starts_with("time.")) {
                return Err(format!("{name}: runtime numeric representation requires VM fallback"));
            }
            if !hosts::supported(&lower.hosts[*k].operation) {
                return Err(format!("{} needs mutable host write-back",lower.hosts[*k].operation));
            }
        }
        if ptl_tensor::profile::enabled() { super::profiling::instrument(&mut module, file); }
        let mut jit = Jit::new().with_opt_level(OptLevel::None);
        // Sandboxed code is metered (fuel ticks on entries and back-edges) and never shares
        // the persistent disk code cache with unmetered runs. It uses the bounded process-local
        // in-memory artifact cache (keyed by fuel=true + ISA + structural IR) and compiles
        // straight to the speed tier (no redundant cold compile or OSR overhead).
        let sandboxed = ptl_rt::sandbox::active();
        let direct_speed = sandboxed && !background && std::env::var_os("PTL_TIER_AFTER").is_none();
        jit.fuel_checks = sandboxed;
        jit.cache_dir = if sandboxed { None } else { cache_dir };
        jit.memory_cache = sandboxed;
        jit.max_call_depth = Some(1001);
        jit.tiered = !direct_speed;
        jit.osr = !direct_speed;
        if direct_speed {
            jit = jit.with_opt_level(OptLevel::Speed);
        }
        jit.profiling = ptl_tensor::profile::enabled();
        lower.constants.configure(&mut jit, &module);
        for (id, old) in entries.iter().enumerate() {
            if !lower.entries[*old].shape_guards.is_empty() {
                unsafe {
                    jit.register_entry_guard(i::FuncId(id as u32),
                        hosts::guard);
                }
            }
        }
        for h in &module.hosts {
            if crate::ffi::jit::configure(&mut jit,h)? { continue; }
            unsafe {
                jit.register_uniform_host(&h.name, &h.params, h.ret,
                    if h.name == super::profiling::HOST { super::profiling::sample }
                    else if h.name.starts_with("$thread_constant:") { crate::vm::threads::constant }
                    else { hosts::invoke });
            }
        }
        // A warm speed artifact can enter directly, without loading the cold
        // artifact or scheduling a redundant optimization job.
        let mut speed_jit = jit.clone().with_opt_level(OptLevel::Speed);
        speed_jit.tiered = false;
        let (cold, already_speed) = if direct_speed {
            (crate::vm::threads::compile_speed(&speed_jit, &module).map_err(|e| e.to_string())?, true)
        } else {
            crate::vm::threads::compile_cold(&jit, &module).map_err(|e| e.to_string())?
        };
        {
            let mut s = stats.borrow_mut();
            if cold.cache_hit() {
                s.cache_hits += 1;
                s.cache_load_time += cold.compile_time();
            } else if already_speed { s.speed_compiles += 1; }
            else { s.cold_compiles += 1; }
            s.compile_time += cold.compile_time();
            if !cold.cache_hit() { s.cache_load_time += cold.cache_probe_time(); }
        }
        let n = module.funcs.len();
        // Testing aid: `PTL_TIER_AFTER=calls,loops` forces early tier-up and loop transfer.
        let budgets = std::env::var("PTL_TIER_AFTER").ok().and_then(|v| {
            let (c, l) = v.split_once(',')?;
            Some((c.trim().parse::<u32>().ok()?.max(1), l.trim().parse::<u32>().ok()?.max(1)))
        }).unwrap_or((1000, 10000));
        let module = std::sync::Arc::new(module);
        let mut hot =
            Box::new(HotState {
                    module: module.clone(),
                    jit: speed_jit,
                    speed: None,
                    calls: vec![budgets.0;n],
                    loops: vec![budgets.1;n],
                    functions: cold.function_addresses().to_vec(),
                    stats,
                    background,
                    pending: None,
                    requested: already_speed,
                });
        hot.jit.tiered = false;
        let state =
            Box::new(TierState {
                    calls: hot.calls.as_mut_ptr(),
                    loops: hot.loops.as_mut_ptr(),
                    functions: hot.functions.as_ptr(),
                    hot: tier_up,
                    osr: record_osr,
                });
        Ok(Self { module, cold, hot, state, entries })
    }
}
/// Sandbox fuel for native code: one grant per refill; a budget fault stops the call.
unsafe extern "C" fn fuel_refill(ctx: *mut RtCtx) -> i64 {
    match ptl_rt::sandbox::grant(4096) {
        Ok(n) => n as i64,
        Err(fault) => {
            let state = &mut *((*ctx).user.cast::<hosts::HostState<'_>>());
            (*ctx).raise(fault.msg.clone());
            state.fault = Some(fault);
            0
        }
    }
}
unsafe extern "C" fn record_osr(ctx: *mut RtCtx) {
    let state = &*((*ctx).user.cast::<hosts::HostState<'_>>());
    (&*state.hot).stats.borrow_mut().osr_transfers += 1;
}
unsafe extern "C" fn tier_up(ctx: *mut RtCtx) {
    // Only HotState is mutated. The executing cold code, module and host runtime
    // are separate allocations and remain live throughout compilation and unwinding.
    let state = &*((*ctx).user.cast::<hosts::HostState<'_>>());
    let hot = &mut *state.hot;
    hot.poll();
    if hot.speed.is_some() { return; }
    if hot.pending.is_some() {
        hot.calls.fill(256);
        hot.loops.fill(256);
        return;
    }
    if hot.requested { return; }
    hot.requested = true;
    hot.calls.fill(0);
    hot.loops.fill(0);
    if hot.background {
        hot.pending = ptl_jit::background::submit(hot.jit.clone(), (*hot.module).clone());
        if hot.pending.is_some() {
            let mut stats = hot.stats.borrow_mut();
            stats.background_submitted += 1;
            stats.background_pending += 1;
            hot.calls.fill(256);
            hot.loops.fill(256);
        } else {
            hot.stats.borrow_mut().fallback.push("background compiler queue unavailable; keeping cold code".into());
        }
        return;
    }
    let _profile_pause = ptl_tensor::profile::pause();
    hot.install(crate::vm::threads::compile_speed(&hot.jit, &hot.module), false);
}
impl HotState {
    fn poll(&mut self) {
        if let Some(result) = self.pending.as_ref().and_then(|p| p.poll()) {
            self.pending = None;
            self.stats.borrow_mut().background_pending -= 1;
            self.install(result.map(crate::vm::threads::Code::local), true);
        }
    }
    fn install(&mut self, result: Result<crate::vm::threads::Code, ptl_jit::JitError>, background: bool) {
    self.calls.fill(0);
    self.loops.fill(0);
    match result {
        Ok(speed) => {
            self.functions.copy_from_slice(speed.function_addresses());
            {
                let mut s = self.stats.borrow_mut();
                if speed.cache_hit() {
                    s.cache_hits += 1;
                    s.cache_load_time += speed.compile_time();
                } else { s.speed_compiles += 1; }
                s.compile_time += speed.compile_time();
                if background { s.background_time += speed.compile_time(); }
            }
            self.speed = Some(speed);
        }
        Err(e) =>
            self.stats.borrow_mut().fallback.push(format!("speed tier: {e}")),
    }
    }
}
pub struct Tiered<'p> {
    program: &'p ptl_vm::Program,
    hir: &'p Hir,
    lower: Option<Lowered>,
    attempted: bool,
    groups: Vec<Group>,
    entries: HashMap<String, (usize, usize)>,
    rejected: HashSet<String>,
    pub stats: SharedStats,
    pub allow_nonfinite: bool,
    background: bool,
    cache_dir: Option<std::path::PathBuf>,
}
impl<'p> Tiered<'p> {
    pub fn new(program: &'p ptl_vm::Program, hir: &'p Hir) -> Self {
        ptl_rt::thread::enable_native();
        Self {
            program,
            hir,
            lower: None,
            attempted: false,
            groups: vec![],
            entries: HashMap::new(),
            rejected: HashSet::new(),
            stats: Default::default(),
            allow_nonfinite: false,
            background: false,
            cache_dir: None,
        }
    }
    /// Embedded callers may choose deterministic synchronous tier-up (the
    /// constructor's compatibility default). CLI execution enables one worker.
    pub fn with_background(mut self, enabled: bool) -> Self {
        self.background = enabled;
        self
    }
    pub fn with_cache_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.cache_dir = dir;
        self
    }
    fn entry(&mut self, name: &str) -> Option<(usize, usize)> {
        let _profile_pause = ptl_tensor::profile::pause();
        if self.rejected.contains(name) { return None; }
        if !self.attempted {
            self.attempted = true;
            match lower_safe(self.hir) {
                Ok(mut l) => {
                    crate::vm::threads::prepare_lower(&mut l);
                    self.stats.borrow_mut().fallback.extend(l.fallback.iter().map(|f|
                                format!("{}: {}",f.name,f.error.reason)));
                    self.lower = Some(l);
                }
                Err(e) =>
                    self.stats.borrow_mut().fallback.push(e.to_string()),
            }
        }
        if let Some(e) = self.entries.get(name) { return Some(*e); }
        let lower = self.lower.as_ref()?;
        let k = lower.entries.iter().position(|e| e.name == name)?;
        match Group::compile(lower, lower.entries[k].function,
                self.stats.clone(), self.background, self.cache_dir.clone(), &self.program.functions[self.program.entry as usize].file) {
            Ok(g) => {
                let group = self.groups.len();
                for &old in &g.entries {
                    let e = &lower.entries[old];
                    self.entries.insert(e.name.clone(), (group, old));
                }
                self.groups.push(g);
                self.entries.get(name).copied()
            }
            Err(e) => {
                self.rejected.insert(name.into());
                self.stats.borrow_mut().fallback.push(format!("{name}: {e}"));
                None
            }
        }
    }
}
pub(super) fn tracked(v: &Value) -> bool {
    match v {
        Value::Tensor(t) => t.raw().is_tracked(),
        Value::List(v) => v.iter().any(tracked),
        Value::Tuple(v) => v.iter().any(tracked),
        Value::Record(v) => v.values().iter().any(tracked),
        Value::Dict(v) => v.iter().any(|(k,v)|tracked(&k)||tracked(&v)),
        Value::Set(v) => v.iter().any(|v|tracked(&v)),
        _ => false,
    }
}
struct ShapeOnly<'a> {
    entries: &'a [super::EntryStub],
}
fn shape_fault(proto: &Proto, args: &[Value], e: super::LowerError)
    -> VmFault {
    let (code, msg) = e.reason.split_once(' ').unwrap_or(("R206", &e.reason));
    let code =
        match code {
            "X400" => "X400",
            "X403" => "X403",
            "X408" => "X408",
            "R208" => "R208",
            _ => "R206",
        };
    VmFault {
        fault: ptl_rt::Fault::new(code, msg),
        file: proto.file.clone(),
        source: proto.source.clone(),
        span: proto.definition,
        stack: vec![ptl_vm::TraceFrame{symbol:proto.name.clone(),file:proto.file.clone(),span:proto.definition}],
        locals: args.iter().zip(&proto.params).map(|(v, n)|
                    (n.clone(), ptl_rt::fmt::repr(v))).collect(),
        left: None,
        right: None,
    }
}
impl NativeExecutor for ShapeOnly<'_> {
    fn call(&mut self, p: &Proto, args: &[Value], _: &[Value], _: &[bool],
        _: &mut dyn BuiltinContext, _: usize, _: usize)
        -> Result<Option<Outcome>, VmFault> {
        if let Some(e) =
                self.entries.iter().find(|e|
                        Some(e.name.as_str()) == p.name.strip_prefix("fn ")) {
            e.validate_shapes(args).map_err(|e| shape_fault(p, args, e))?;
        }
        Ok(None)
    }
}
impl NativeExecutor for Tiered<'_> {
    fn call(&mut self, proto: &Proto, args: &[Value], globals: &[Value],
        live: &[bool], runtime: &mut dyn BuiltinContext, depth: usize, max_depth: usize)
        -> Result<Option<Outcome>, VmFault> {
        // P3's scalar finite checks are unconditional; the opt-out stays in the VM.
        if self.allow_nonfinite || max_depth != 1000
            || proto.file != self.program.functions[self.program.entry as usize].file { return Ok(None); }
        let name = proto.name.strip_prefix("fn ").unwrap_or(&proto.name);
        // The program keeps the compiled code, so no single run pays for its memory.
        let Some((g, k)) = ptl_rt::sandbox::uncounted(|| self.entry(name)) else { return Ok(None); };
        let lower = self.lower.as_ref().unwrap();
        let stub = &lower.entries[k];
        let group = &mut self.groups[g];
        group.hot.poll();
        // Lowered entries are source ordered but IDs in a reachable group are remapped.
        let mut stub = stub.clone();
        stub.function =
            i::FuncId(group.entries.iter().position(|old| *old == k).unwrap()
                    as u32);
        if args.iter().any(tracked) && !super::tensors::ad_safe(&group.module, &lower.hosts, stub.function) {
            return Ok(None);
        }
        if group.module.func(stub.function).param_types().iter().zip(args)
            .any(|(ty, v)| super::semantics::argument(&group.module, *ty, v)) {
            return Ok(None);
        }
        let prepared =
            match stub.prepare(&group.module, args) {
                Ok(v) => v,
                Err(e) => {
                    if e.reason.starts_with("R206") { return Ok(None); }
                    return Err(shape_fault(proto, args, e));
                }
            };
        let mut host =
            hosts::HostState {
                runtime,
                module: &group.module,
                hosts: &lower.hosts,
                fault: None,
                exit: None,
                events: Default::default(),
                hot: &mut *group.hot,
                allow_nonfinite: self.allow_nonfinite,
                entries: &lower.entries,
                entry_ids: &group.entries,
                prepared_entry: Some(stub.function.0),
            };
        let sandboxed = ptl_rt::sandbox::active();
        let mut opts =
            CallOptions {
                user: (&mut host as *mut hosts::HostState<'_>).cast(),
                initial_depth: depth.saturating_sub(1) as u32,
                tier: Some(NonNull::from(&mut *group.state)),
                fuel: sandboxed.then_some(fuel_refill as ptl_jit::runtime::FuelRefill),
                // Native frames stop (R208) before the thread's real stack ends.
                stack_budget: ptl_rt::stack::remaining().map(|r| r.saturating_sub(256 << 10).min(1 << 20)),
                ..Default::default()
            };
        self.stats.borrow_mut().native_calls += 1;
        let code = group.hot.speed.as_ref().unwrap_or(&group.cold);
        let result = code.call_with(name, prepared.values(), &mut opts);
        if sandboxed {
            ptl_rt::sandbox::refund(opts.fuel_left as u64);
        }
        group.hot.poll();
        if let Some(exit) = host.exit {
            return Ok(Some(Outcome::Exit(exit)));
        }
        // A tripped sandbox budget is final: report it at the native entry, never replay the
        // (possibly endless) invocation in bytecode.
        if result.is_err() {
            if let Some(fault) = ptl_rt::sandbox::tripped() {
                return Err(VmFault {
                    fault,
                    file: proto.file.clone(),
                    source: proto.source.clone(),
                    span: proto.definition,
                    stack: vec![ptl_vm::TraceFrame { symbol: proto.name.clone(), file: proto.file.clone(), span: proto.definition }],
                    locals: vec![],
                    left: None,
                    right: None,
                });
            }
        }
        match result {
            Ok(v) => {
                let t = group.module.func(stub.function).ret;
                Ok(Some(Outcome::Value(unsafe {
                                boundary::take_result(&group.module, t, v)
                            })))
            }
            Err(_) => {
                // Re-execute only the failed native invocation, against its bound inputs
                // and recorded host responses. This yields the VM's exact span/stack/locals.
                let id =
                    self.program.functions.iter().position(|f|
                                    f.name == proto.name && f.file == proto.file).unwrap() as
                        u32;
                let mut replay = ptl_vm::Vm::new(self.program);
                replay.restore_globals(globals, live);
                replay.max_depth = 1000usize.saturating_sub(depth - 1);
                replay.allow_nonfinite = self.allow_nonfinite;
                replay.native =
                    Some(Box::new(ShapeOnly { entries: &lower.entries }));
                let mut rt =
                    hosts::Replay {
                        events: std::mem::take(&mut host.events),
                        pure: Runtime::new(ptl_rt::builtins::host::MemoryHost::default(), 0),
                    };
                match replay.call_entry(id, args, &mut rt) {
                    Err(e) => Err(e),
                    Ok(_) => {
                        // A lowering/runtime mismatch must never be reported as success.
                        Err(VmFault {
                                fault: host.fault.unwrap_or_else(||
                                        ptl_rt::Fault::new("I799",
                                            "native fault did not reproduce in bytecode")),
                                file: proto.file.clone(),
                                source: proto.source.clone(),
                                span: proto.definition,
                                stack: vec![],
                                locals: vec![],
                                left: None,
                                right: None,
                            })
                    }
                }
            }
        }
    }
}

pub(crate) fn lower_for_check(hir: &Hir) -> Result<super::Lowered, super::LowerError> {
    lower_safe(hir)
}

/// Normalize synthetic module/loop JIT function names back to `<module>` in error stack traces.
pub fn clean_lifted_stack_symbol(symbol: &str) -> &str {
    if symbol == "fn $p5_module" || symbol.starts_with("fn $p5_loop_") {
        "<module>"
    } else {
        symbol
    }
}

/// Lift a closed module body into a typed function so plain top-level loops get
/// native code too. Falls back to outlining individual top-level loops when imports
/// or global captures prevent whole-module lifting.
pub(crate) fn module_function(hir: &Hir, source: &str, file: &str) -> Option<Hir> {
    lift_module(hir, source, file, true, None)
        .or_else(|| super::outline::outline_top_level_loops(hir, source, file))
}

/// Lift a sandbox module's top-level loops into native JIT code while preserving
/// an optional captured result global (e.g. `RESULT_NAME` or `"result"`).
/// Falls back to per-loop outlining when imports, `try/except`, or global captures
/// prevent whole-module lifting.
pub fn sandbox_module_function(
    hir: &Hir,
    source: &str,
    file: &str,
    return_global: Option<&str>,
) -> Option<Hir> {
    lift_module(hir, source, file, true, return_global)
        .or_else(|| super::outline::outline_top_level_loops(hir, source, file))
}

/// AOT optimizes all closed module bodies, including calls with literal arguments.
pub(crate) fn aot_module_function(hir: &Hir, source: &str, file: &str) -> Option<Hir> {
    lift_module(hir, source, file, false, None)
}

fn body_defines_name(body: &[a::Stmt], name: &str) -> bool {
    fn target_has(t: &a::Target, name: &str) -> bool {
        match t {
            a::Target::Name(n, _) => n == name,
            a::Target::Tuple(ts, _) => ts.iter().any(|s| target_has(s, name)),
        }
    }
    body.iter().any(|s| match &s.kind {
        a::StmtKind::Bind { target, .. } => target_has(target, name),
        a::StmtKind::Assign { target: a::Expr { kind: a::ExprKind::Name(n), .. }, .. } => n == name,
        _ => false,
    })
}

fn lift_module(
    hir: &Hir,
    source: &str,
    file: &str,
    require_loop: bool,
    return_global: Option<&str>,
) -> Option<Hir> {
    use yukon::resolver::BindingKind;
    for (k, s) in hir.program.body.iter().enumerate() {
        if matches!(s.kind,a::StmtKind::Fn{..}|a::StmtKind::Record{..}) {
            let end =
                hir.program.body.get(k + 1).map_or(u32::MAX, |s| s.pos.line);
            if hir.resolution.references.iter().any(|(p, id)|
                        p.line >= s.pos.line && p.line < end &&
                            {
                                let b = &hir.resolution.bindings[*id];
                                b.scope == 0 &&
                                    !matches!(b.kind,BindingKind::Function|BindingKind::Record)
                            }) {
                return None;
            }
        }
    }
    if hir.program.body.iter().any(|s|
                matches!(s.kind,a::StmtKind::Import{..}|a::StmtKind::Test{..}))
        {
        return None;
    }
    let mut program = a::Program::default();
    let mut body = vec![];
    for s in &hir.program.body {
        if matches!(s.kind,a::StmtKind::Fn{..}|a::StmtKind::Record{..}) {
            program.body.push(s.clone());
        } else { body.push(s.clone()); }
    }
    if require_loop && !body.iter().any(|s|
                    matches!(s.kind,a::StmtKind::While{..}|a::StmtKind::For{..}))
        {
        return None;
    }
    let line = source.lines().count() as u32 + 2;
    let mut synth_col = 0u32;
    let mut synth_pos = |ln: u32| {
        synth_col += 1;
        a::Pos { line: ln, col: synth_col, end_line: ln, end_col: synth_col }
    };
    let name = "$p5_module";
    let ret_name = return_global.filter(|n| body_defines_name(&body, n));
    if let Some(rn) = ret_name {
        let ret_stmt_pos = synth_pos(line);
        let ret_expr_pos = synth_pos(line);
        body.push(a::Stmt {
            pos: ret_stmt_pos,
            kind: a::StmtKind::Return(Some(a::Expr {
                pos: ret_expr_pos,
                kind: a::ExprKind::Name(rn.to_string()),
            })),
        });
    }
    let fn_pos = synth_pos(line);
    let fn_name_pos = synth_pos(line);
    program.body.push(a::Stmt {
        pos: fn_pos,
        kind: a::StmtKind::Fn {
            name: name.into(),
            name_pos: fn_name_pos,
            params: vec![],
            returns: None,
            body,
        },
    });
    let call_line = line + 1;
    let call_stmt_pos = synth_pos(call_line);
    let call_expr_pos = synth_pos(call_line);
    let callee_pos = synth_pos(call_line);
    let call_expr = a::Expr {
        pos: call_expr_pos,
        kind: a::ExprKind::Call {
            func: Box::new(a::Expr {
                pos: callee_pos,
                kind: a::ExprKind::Name(name.into()),
            }),
            args: vec![],
            kwargs: vec![],
        },
    };
    if let Some(rn) = ret_name {
        let bind_name_pos = synth_pos(call_line);
        program.body.push(a::Stmt {
            pos: call_stmt_pos,
            kind: a::StmtKind::Bind {
                mutable: false,
                target: a::Target::Name(rn.to_string(), bind_name_pos),
                annotation: None,
                value: call_expr,
            },
        });
    } else {
        program.body.push(a::Stmt {
            pos: call_stmt_pos,
            kind: a::StmtKind::Expr(call_expr),
        });
    }
    let resolution = yukon::resolve_program(&program, source, file);
    if resolution.diags.iter().any(Diag::is_error) { return None; }
    let (h, ds) = yukon::infer_program(&program, &resolution, source, file);
    if ds.iter().any(Diag::is_error) { return None; }
    let lower = lower_safe(&h).ok()?;
    lower.entry(name)?;
    Some(h)
}
pub fn run<H: Host>(hir: &Hir, source: &str, file: &str,
    runtime: &mut Runtime<H>, allow_nonfinite: bool) -> Result<i32, Diag> {
    let original_hir = hir;
    let lifted = module_function(hir, source, file);
    let hir = lifted.as_ref().unwrap_or(hir);
    let program = crate::vm::yukon::compile_hir(hir, source, file)?;
    crate::vm::threads::install_jit(source, file);
    let mut vm = ptl_vm::Vm::new(&program);
    vm.allow_nonfinite = allow_nonfinite;
    let mut tier = Tiered::new(&program, hir)
        .with_background(ptl_jit::background::enabled())
        .with_cache_dir(ptl_jit::cache::default_code_cache_dir());
    tier.allow_nonfinite = allow_nonfinite;
    let stats = tier.stats.clone();
    vm.native = Some(Box::new(tier));
    let result =
        vm.run(runtime).map_err(
            // Module bindings became native locals; retain the visible function and
            // record globals in the module's diagnostic environment as well.
            |mut e|
                {
                    if lifted.is_some() {
                        if e.stack.first().is_some_and(|f|
                                    clean_lifted_stack_symbol(&f.symbol) == "<module>" && f.symbol != "<module>") {
                            for (slot, name) in program.globals.iter().enumerate() {
                                if name != "$p5_module"
                                    && !name.starts_with("$p5_loop_")
                                    && !e.locals.iter().any(|(n, _)| n == name)
                                {
                                    if let Some(v) = vm.global(slot) {
                                        e.locals.push((name.clone(), ptl_rt::fmt::repr(v)));
                                    }
                                }
                            }
                            if let Ok(original) = crate::vm::yukon::compile_hir(original_hir, source, file) {
                                e.locals.sort_by_key(|(name, _)| original.globals.iter()
                                    .position(|n| n == name).unwrap_or(usize::MAX));
                            }
                        }
                        if let Some(k) = e.stack.iter().position(|f|
                            clean_lifted_stack_symbol(&f.symbol) == "<module>" && f.symbol != "<module>")
                        {
                            e.stack[k].symbol = "<module>".into();
                            e.stack.truncate(k + 1);
                        }
                    }
                    crate::vm::yukon::diagnostic(e, source)
                });
    if std::env::var_os("PTL_JIT_STATS").is_some() {
        eprintln!("JIT {:?}",stats.borrow());
    }
    result
}
