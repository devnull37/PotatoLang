use crate::{
    bytecode::*,
    fuse::{RhsSource, DEAD_A, DEAD_B, GUARD_FLOAT, GUARD_INT, GUARD_NONE},
    ops,
    quicken::{Adaptive, Profile},
};
use ptl_rt::tensor::Idx;
use ptl_rt::{
    builtins::{BuiltinContext, CallResult, Caller, Keywords, BUILTINS},
    *,
};
#[derive(Debug, Clone)]
pub struct TraceFrame {
    pub symbol: String,
    pub file: String,
    pub span: Span,
}
#[derive(Debug, Clone)]
pub struct VmFault {
    pub fault: Fault,
    pub file: String,
    pub source: String,
    pub span: Span,
    pub stack: Vec<TraceFrame>,
    pub locals: Vec<(String, String)>,
    pub left: Option<String>,
    pub right: Option<String>,
}
#[derive(Debug)]
pub enum Outcome {
    Value(Value),
    Exit(i32),
}
/// Optional native tier. Arguments have already been bound and defaults evaluated.
/// A missing entry keeps running the same bytecode frame. Native faults may carry
/// a replayed bytecode trace, including the failing native callee's locals.
pub trait NativeExecutor {
    fn call(&mut self, proto: &Proto, args: &[Value], globals: &[Value], live: &[bool],
        runtime: &mut dyn BuiltinContext, depth: usize, max_depth: usize) -> Result<Option<Outcome>, VmFault>;
}
/// An active Python-dialect `try` (pushed by `TryBegin`, popped by `TryEnd` or unwinding).
struct Handler {
    /// `frames.len()` when the handler was pushed (its frame is `frames[depth - 1]`).
    depth: usize,
    base: usize,
    pc: usize,
    filter: u32,
    slot: u32,
}
struct IntRange {
    reg: usize,
    next: i64,
    step: i64,
    left: usize,
}
struct Frame<'p> {
    proto: &'p Proto,
    adaptive: Option<&'p Adaptive>,
    base: usize,
    pc: usize,
    dst: Option<usize>,
    supplied: u64,
    heap: bool,
}
/// One contiguous Value vector and one frame vector. User recursion consumes no Rust stack.
pub struct Vm<'p> {
    pub program: &'p Program,
    pub max_depth: usize,
    pub allow_nonfinite: bool,
    /// Disable for parity/benchmark comparisons; the reference bytecode is retained.
    pub quickening: bool,
    /// Python dialect: conditions, `not`, `and`/`or` and `assert` use Python truthiness for
    /// non-bool values (Yukon requires a bool: R207).
    pub truthy: bool,
    /// Opt-in only: normal execution performs no profile hash-table updates.
    pub profile: Option<Profile>,
    sampler: Option<crate::sampling::Sampler>,
    pub native: Option<Box<dyn NativeExecutor + 'p>>,
    regs: Vec<Value>,
    live: Vec<bool>,
    frames: Vec<Frame<'p>>,
    iterators: Vec<(usize, ValueIter)>,
    int_ranges: Vec<IntRange>,
    handlers: Vec<Handler>,
    fault: Option<VmFault>,
    pending_exit: Option<i32>,
    // An immediately following method write-back whose annotation is preserved.
    checked_writeback: Option<(usize, usize)>,
    /// Sandbox fuel granted to this VM and not used yet. Every backward or frame-changing
    /// transfer (loop back-edges, calls, returns into earlier code) uses one unit.
    fuel_left: u64,
    /// This VM took a grant already (its first one does not start the sandbox clock).
    refueled: bool,
}
/// `PTL_VM_QUICKEN=0` turns quickening off (read once: an environment lookup per VM cost
/// more than a whole small sandboxed run).
fn quickening_default() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("PTL_VM_QUICKEN").is_none_or(|v| v != "0"))
}
/// Fuel units the VM asks for at a time (a sandbox checks its budgets at every refill).
const FUEL_BATCH: u64 = 1024;
/// The storage of a finished VM (register file, frame stack, iterator table), empty, kept to
/// start the next VM without allocating ([`Vm::with_buffers`], [`Vm::into_buffers`]).
#[derive(Default)]
pub struct VmBuffers {
    regs: Vec<Value>,
    live: Vec<bool>,
    frames: Vec<Frame<'static>>,
    iterators: Vec<(usize, ValueIter)>,
    int_ranges: Vec<IntRange>,
}
impl<'p> Vm<'p> {
    pub fn new(program: &'p Program) -> Self {
        Self::with_buffers(program, VmBuffers::default())
    }
    /// [`Vm::new`] on the storage of an earlier VM. Nothing of that VM is left: every
    /// register is `None` and every frame, iterator and handler is gone.
    pub fn with_buffers(program: &'p Program, buffers: VmBuffers) -> Self {
        let n = program.globals.len();
        let VmBuffers { mut regs, mut live, mut frames, mut iterators, mut int_ranges } = buffers;
        regs.clear();
        regs.resize(n, Value::None);
        live.clear();
        live.resize(n, false);
        frames.clear();
        frames.reserve(64);
        iterators.clear();
        int_ranges.clear();
        Self {
            program,
            max_depth: 1000,
            allow_nonfinite: false,
            truthy: false,
            quickening: quickening_default(),
            profile: None,
            sampler: ptl_tensor::profile::enabled().then(Default::default),
            native: None,
            regs,
            live,
            // `Frame` is covariant in its lifetime: the empty `'static` stack serves `'p`.
            frames,
            iterators,
            int_ranges,
            handlers: Vec::new(),
            fault: None,
            pending_exit: None,
            checked_writeback: None,
            fuel_left: 0,
            refueled: false,
        }
    }
    /// Drop every value this VM holds and keep its storage for [`Vm::with_buffers`].
    pub fn into_buffers(mut self) -> VmBuffers {
        self.regs.clear();
        self.live.clear();
        self.iterators.clear();
        self.int_ranges.clear();
        let mut frames = std::mem::take(&mut self.frames);
        frames.clear();
        // Same layout (only the lifetime differs): collecting the empty stack in place keeps
        // its allocation.
        let frames: Vec<Frame<'static>> = frames.into_iter().map(|_| unreachable!("the frame stack is empty")).collect();
        VmBuffers {
            regs: std::mem::take(&mut self.regs),
            live: std::mem::take(&mut self.live),
            frames,
            iterators: std::mem::take(&mut self.iterators),
            int_ranges: std::mem::take(&mut self.int_ranges),
        }
    }
    /// Take a new fuel grant from the sandbox (or a large one outside a sandbox).
    #[cold]
    #[inline(never)]
    fn refuel(&mut self) -> RtResult<()> {
        self.fuel_left = if ptl_rt::sandbox::active() {
            if std::mem::replace(&mut self.refueled, true) {
                ptl_rt::sandbox::grant(FUEL_BATCH)?
            } else {
                ptl_rt::sandbox::grant_initial(FUEL_BATCH)?
            }
        } else {
            1 << 20
        };
        Ok(())
    }
    #[inline]
    fn ensure(&mut self, n: usize) {
        if self.regs.len() < n {
            self.regs.resize(n, Value::None);
            self.live.resize(n, false);
        }
    }
    /// `int(x)`, `float(x)`, `len(x)` or `str(x)` of one small scalar (a number, a bool,
    /// `None`, or a str of at most 64 bytes) with a scalar result, straight from the register:
    /// no argument vectors. The work is as small as one instruction's, so, like one, it needs
    /// no budget poll of its own (the next fuel grant polls); a pure builtin needs no
    /// capability, and a scalar result needs no finite-result check (only tensor results
    /// fail it). Faults take the generic path, which reports them. `None`: the generic path.
    #[inline]
    fn scalar_builtin(&self, c: &crate::bytecode::Call, base: usize) -> Option<Value> {
        let Callee::Builtin(name) = &c.callee else { return None };
        let [(r, false)] = c.args[..] else { return None };
        if !c.kwargs.is_empty() || self.profile.is_some() {
            return None;
        }
        let x = &self.regs[base + r as usize];
        let small = match x {
            Value::None | Value::Int(_) | Value::Float(_) | Value::Bool(_) => true,
            Value::Str(s) => s.byte_len() <= 64,
            _ => false,
        };
        if !small {
            return None;
        }
        match ptl_rt::builtins::fast_builtin(name, std::slice::from_ref(x), &[])? {
            Ok(v @ (Value::Int(_) | Value::Float(_) | Value::Str(_))) => Some(v),
            _ => None,
        }
    }

    /// `d.get(k)` / `d.get(k, default)` on a dict with a str key and a plain (non-container)
    /// result, without the generic method call: no argument vectors, keyword parsing or
    /// method lookup. Such a result cannot be a new non-finite value, and the call allocates
    /// nothing, so the finite-result check and the budget poll of the generic path have
    /// nothing to find. `None` means: take the generic path.
    #[inline]
    fn dict_get(&self, c: &crate::bytecode::Call, base: usize) -> Option<Value> {
        let Callee::Method { receiver, name } = &c.callee else { return None };
        if name != "get" || !c.kwargs.is_empty() || self.profile.is_some() {
            return None;
        }
        let default = match c.args[..] {
            [(_, false)] => None,
            [(_, false), (r, false)] => Some(r),
            _ => return None,
        };
        let Value::Dict(m) = &self.regs[base + *receiver as usize] else {
            return None;
        };
        let found = match &self.regs[base + c.args[0].0 as usize] {
            Value::Str(k) => m.get_str(k),
            Value::Int(n) => m.get_int(*n),
            _ => return None,
        };
        let v = match (found, default) {
            (Some(v), _) => v,
            (None, Some(r)) => &self.regs[base + r as usize],
            (None, None) => return Some(Value::None),
        };
        matches!(v, Value::None | Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Str(_)).then(|| clone_val(v))
    }

    #[inline(always)]
    fn get_iter_mut(&mut self, reg: usize) -> Option<&mut ValueIter> {
        if self.iterators.last().is_some_and(|(r, _)| *r == reg) {
            return self.iterators.last_mut().map(|(_, it)| it);
        }
        self.iterators
            .iter_mut()
            .rev()
            .find(|(r, _)| *r == reg)
            .map(|(_, it)| it)
    }

    #[inline]
    fn set_iter(&mut self, reg: usize, it: ValueIter) {
        if let Some((_, slot)) = self.iterators.iter_mut().rev().find(|(r, _)| *r == reg) {
            *slot = it;
        } else {
            self.iterators.push((reg, it));
        }
    }

    #[inline(always)]
    fn pop_iter_if_last(&mut self, reg: usize) {
        if self.iterators.last().is_some_and(|(r, _)| *r == reg) {
            self.iterators.pop();
        }
    }

    #[inline(always)]
    fn get_int_range_mut(&mut self, reg: usize) -> Option<&mut IntRange> {
        if self.int_ranges.last().is_some_and(|r| r.reg == reg) {
            return self.int_ranges.last_mut();
        }
        self.int_ranges.iter_mut().rev().find(|r| r.reg == reg)
    }

    #[inline(always)]
    fn set_int_range(&mut self, reg: usize, next: i64, step: i64, left: usize) {
        if let Some(slot) = self.int_ranges.last_mut().filter(|r| r.reg == reg) {
            slot.next = next;
            slot.step = step;
            slot.left = left;
            return;
        }
        if let Some(slot) = self.int_ranges.iter_mut().rev().find(|r| r.reg == reg) {
            slot.next = next;
            slot.step = step;
            slot.left = left;
        } else {
            self.int_ranges.push(IntRange { reg, next, step, left });
        }
    }

    #[inline(always)]
    fn pop_int_range_if_last(&mut self, reg: usize) {
        if self.int_ranges.last().is_some_and(|r| r.reg == reg) {
            self.int_ranges.pop();
        }
    }

    #[inline(always)]
    fn drop_iters_from(&mut self, base: usize) {
        if !self.iterators.is_empty() {
            while self.iterators.last().is_some_and(|(r, _)| *r >= base) {
                self.iterators.pop();
            }
            if !self.iterators.is_empty() {
                self.iterators.retain(|(r, _)| *r < base);
            }
        }
        if !self.int_ranges.is_empty() {
            while self.int_ranges.last().is_some_and(|r| r.reg >= base) {
                self.int_ranges.pop();
            }
            if !self.int_ranges.is_empty() {
                self.int_ranges.retain(|r| r.reg < base);
            }
        }
    }

    #[inline(always)]
    fn put(&mut self, r: usize, v: Value) {
        if is_heap(&v) {
            if let Some(f) = self.frames.last_mut() {
                if r >= f.base && r < f.base + f.proto.nregs {
                    f.heap = true;
                }
            }
        }
        store_val(&mut self.regs[r], v);
        self.live[r] = true;
    }

    #[inline(always)]
    fn try_list_append(&mut self, c: &Call, proto: &Proto, base: usize, pc: &mut usize) -> bool {
        let Callee::Method { receiver, name } = &c.callee else {
            return false;
        };
        if name != "append" || !c.kwargs.is_empty() {
            return false;
        }
        let [(arg_r, false)] = c.args[..] else {
            return false;
        };
        let Some(Op::PlaceSet(p_idx, r)) = proto.code.get(*pc).copied() else {
            return false;
        };
        if r != *receiver {
            return false;
        }
        let p = &proto.places[p_idx as usize];
        if !p.parts.is_empty() || p.guard.is_some() {
            return false;
        }
        let root = if p.global { p.root as usize } else { base + p.root as usize };
        if !self.live[root] {
            return false;
        }
        let recv_slot = base + *receiver as usize;
        let arg_val = &self.regs[base + arg_r as usize];
        if !self.allow_nonfinite && matches!(arg_val, Value::Tensor(_)) {
            return false;
        }
        let same = matches!(
            (&self.regs[recv_slot], &self.regs[root]),
            (Value::List(a), Value::List(b)) if ptl_rt::List::ptr_eq(a, b)
        );
        if !same {
            return false;
        }
        let elem = clone_val(arg_val);
        // Drop PlaceGet temporary snapshot so `regs[root]` is the sole owner (in-place append).
        drop_and_store(&mut self.regs[recv_slot], Value::None);
        if let Value::List(l) = &mut self.regs[root] {
            l.append(elem);
        }
        *pc += 1;
        if matches!(proto.code.get(*pc), Some(Op::Clear(s, e)) if *s == *receiver && *e == *receiver + 1) {
            *pc += 1;
        }
        let dst = base + c.dst as usize;
        store_val(&mut self.regs[dst], Value::None);
        self.live[dst] = true;
        true
    }
    pub fn global(&self, slot: usize) -> Option<&Value> {
        self.live
            .get(slot)
            .copied()
            .unwrap_or(false)
            .then(|| &self.regs[slot])
    }
    /// Seed an isolated diagnostic replay with the caller's current globals.
    pub fn restore_globals(&mut self, values: &[Value], live: &[bool]) {
        let n = self.program.globals.len();
        self.regs[..n].clone_from_slice(&values[..n]);
        self.live[..n].copy_from_slice(&live[..n]);
    }
    pub fn run(&mut self, runtime: &mut dyn BuiltinContext) -> Result<i32, VmFault> {
        match self.call_entry(self.program.entry, &[], runtime)? {
            Outcome::Value(_) => Ok(0),
            Outcome::Exit(c) => Ok(c),
        }
    }
    pub fn call_entry(
        &mut self,
        id: u32,
        args: &[Value],
        runtime: &mut dyn BuiltinContext,
    ) -> Result<Outcome, VmFault> {
        self.call_entry_with(id, &[], args, runtime)
    }
    /// W-THREAD: call a function value (user or builtin, with its captures) on this VM.
    pub fn call_value(
        &mut self,
        f: &Value,
        args: &[Value],
        runtime: &mut dyn BuiltinContext,
    ) -> Result<Outcome, VmFault> {
        match f {
            Value::Func(fo) => match fo.kind() {
                FuncKind::User(id) => self.call_entry_with(id, fo.captures(), args, runtime),
                FuncKind::Builtin(id) => match runtime.call_with(BUILTINS[id as usize].name, args, &[], self) {
                    Ok(CallResult::Value(v)) => Ok(Outcome::Value(v)),
                    Ok(CallResult::Exit(c)) => Ok(Outcome::Exit(c)),
                    Err(e) => Err(self.trace(e, None, None)),
                },
            },
            _ => Err(self.trace(Fault::wrong_type("not a function"), None, None)),
        }
    }
    fn call_entry_with(
        &mut self,
        id: u32,
        captures: &[Value],
        args: &[Value],
        runtime: &mut dyn BuiltinContext,
    ) -> Result<Outcome, VmFault> {
        let _numerics = (self.allow_nonfinite || ptl_tensor::nonfinite_allowed())
            .then(|| ptl_tensor::allow_nonfinite(self.allow_nonfinite));
        if let Some(profile) = &mut self.profile { profile.boundary(); }
        self.fault = None;
        self.pending_exit = None;
        self.checked_writeback = None;
        let result = self.invoke(id, captures, args, &[], runtime);
        match result {
            Ok(v) => {
                if matches!(v, Outcome::Exit(_)) {
                    self.reset_frames();
                }
                Ok(v)
            }
            Err(f) => {
                let error = self
                    .fault
                    .take()
                    .unwrap_or_else(|| self.trace(f, None, None));
                self.reset_frames();
                Err(error)
            }
        }
    }
    fn reset_frames(&mut self) {
        let n = self.program.globals.len();
        for v in &mut self.regs[n..] {
            *v = Value::None;
        }
        self.live[n..].fill(false);
        self.frames.clear();
        self.iterators.clear();
        self.int_ranges.clear();
        self.handlers.clear();
    }
    fn trace(&self, fault: Fault, left: Option<String>, right: Option<String>) -> VmFault {
        let mut stack = Vec::new();
        for f in self.frames.iter().rev() {
            let span = if f.pc == 0 {
                f.proto.definition
            } else {
                f.proto.spans.get(f.pc - 1).copied().unwrap_or_default()
            };
            stack.push(TraceFrame {
                symbol: f.proto.name.clone(),
                file: f.proto.file.clone(),
                span,
            });
        }
        let (file, span) = stack
            .first()
            .map(|f| (f.file.clone(), f.span))
            .unwrap_or_default();
        let locals = self
            .frames
            .last()
            .map(|f| {
                if f.proto.name == "<module>" {
                    f.proto
                        .globals
                        .iter()
                        .filter(|(_, r)| self.live[*r as usize])
                        .map(|(n, r)| (n.clone(), fmt::repr(&self.regs[*r as usize])))
                        .collect()
                } else {
                    f.proto
                        .locals
                        .iter()
                        .filter(|(_, r)| self.live[f.base + *r as usize])
                        .map(|(n, r)| (n.clone(), fmt::repr(&self.regs[f.base + *r as usize])))
                        .collect()
                }
            })
            .unwrap_or_default();
        VmFault {
            fault,
            file,
            source: self
                .frames
                .last()
                .map(|f| f.proto.source.clone())
                .unwrap_or_default(),
            span,
            stack,
            locals,
            left,
            right,
        }
    }
    fn remember(&mut self, f: Fault, left: Option<String>, right: Option<String>) -> Fault {
        if self.fault.is_none() {
            self.fault = Some(self.trace(f.clone(), left, right));
        }
        f
    }
    #[inline]
    fn base(&self) -> usize {
        self.frames
            .last()
            .map(|f| f.base + f.proto.nregs)
            .unwrap_or(self.program.globals.len())
    }
    fn enter(
        &mut self,
        id: u32,
        captures: &[Value],
        args: &[Value],
        kwargs: &Keywords,
        dst: Option<usize>,
    ) -> RtResult<()> {
        if self.frames.len() > self.max_depth {
            return Err(Fault::new("R208", "maximum call depth exceeded")
                .with_hint("reduce recursion or use an iterative algorithm"));
        }
        let function = self.program.functions.get(id as usize)
            .ok_or_else(|| Fault::wrong_type("invalid function index"))?;
        let proto = if self.sampler.is_some() && function.code.get().is_none() {
            let _pause = ptl_tensor::profile::pause();
            function.get_ref()?
        } else { function.get_ref()? };
        if args.len() > proto.params.len() {
            return Err(Fault::wrong_type(format!(
                "{} expects at most {} arguments, got {}",
                function_name(&proto.name),
                proto.params.len(),
                args.len()
            )));
        }
        let base = self.base();
        self.ensure(base + proto.nregs);
        self.live[base..base + proto.nregs].fill(false);
        let mut supplied = 0u64;
        for (i, v) in args.iter().enumerate() {
            self.put(base + i, v.clone());
            if i < 64 {
                supplied |= 1 << i;
            }
        }
        for (n, v) in kwargs {
            let i = proto
                .params
                .iter()
                .position(|p| p == n)
                .ok_or_else(|| Fault::wrong_type(format!("unknown keyword '{n}'")))?;
            if self.live[base + i] {
                return Err(Fault::wrong_type(format!("duplicate argument '{n}'")));
            }
            self.put(base + i, v.clone());
            if i < 64 {
                supplied |= 1 << i;
            }
        }
        for (r, v) in proto.capture_slots.iter().zip(captures) {
            self.put(base + *r as usize, v.clone());
        }
        let adaptive = self
            .quickening
            .then(|| adaptive_of(proto));
        let pc = if self.native.is_none()
            && self.sampler.is_none()
            && adaptive.map_or_else(
                || matches!(proto.code.first(), Some(Op::Native)),
                |a| a.starts_with_native(),
            ) {
            1
        } else {
            0
        };
        self.frames.push(Frame {
            proto,
            adaptive,
            base,
            pc,
            dst,
            supplied,
            heap: args.iter().any(is_heap)
                || kwargs.iter().any(|(_, v)| is_heap(v))
                || captures.iter().any(is_heap),
        });
        self.check_required(base)
    }
    // Positional direct calls never allocate an argument array or hash a function name.
    #[inline(always)]
    fn enter_direct<const QUICKEN: bool>(
        &mut self,
        id: u32,
        args: &[(Reg, bool)],
        caller_base: usize,
        dst: usize,
    ) -> RtResult<()> {
        if self.frames.len() > self.max_depth {
            return Err(Fault::new("R208", "maximum call depth exceeded")
                .with_hint("reduce recursion or use an iterative algorithm"));
        }
        let function = &self.program.functions[id as usize];
        let proto = if self.sampler.is_some() && function.code.get().is_none() {
            let _pause = ptl_tensor::profile::pause(); function.get_ref()?
        } else { function.get_ref()? };
        if args.len() > proto.params.len() {
            return Err(Fault::wrong_type(format!(
                "{} expects at most {} arguments, got {}",
                function_name(&proto.name),
                proto.params.len(),
                args.len()
            )));
        }
        let missing = args.len() < proto.required;
        let adaptive = if QUICKEN {
            Some(adaptive_of(proto))
        } else {
            None
        };
        let base = self.base();
        self.ensure(base + proto.nregs);
        let clear_end = if let Some(a) = adaptive {
            a.live_clear_end()
        } else {
            proto.nregs
        };
        if clear_end > args.len() {
            self.live[base + args.len()..base + clear_end].fill(false);
        }
        let mut heap = false;
        for (i, &(r, _)) in args.iter().enumerate() {
            let v = clone_val(&self.regs[caller_base + r as usize]);
            if is_heap(&v) {
                heap = true;
            }
            store_val(&mut self.regs[base + i], v);
            self.live[base + i] = true;
        }
        let supplied = if args.len() >= 64 {
            u64::MAX
        } else {
            (1u64 << args.len()) - 1
        };
        let pc = if self.native.is_none()
            && self.sampler.is_none()
            && adaptive.map_or_else(
                || matches!(proto.code.first(), Some(Op::Native)),
                |a| a.starts_with_native(),
            ) {
            1
        } else {
            0
        };
        self.frames.push(Frame {
            proto,
            adaptive,
            base,
            pc,
            dst: Some(dst),
            supplied,
            heap,
        });
        if missing {
            self.check_required(base)
        } else {
            Ok(())
        }
    }
    fn check_required(&mut self, base: usize) -> RtResult<()> {
        let p = &self.frames.last().unwrap().proto;
        for i in 0..p.required {
            if !self.live[base + i] {
                let f = Fault::wrong_type(format!(
                    "missing argument {} for {}",
                    p.params[i],
                    function_name(&p.name)
                ));
                return Err(self.remember(f, None, None));
            }
        }
        Ok(())
    }
    fn invoke(
        &mut self,
        id: u32,
        captures: &[Value],
        args: &[Value],
        kwargs: &Keywords,
        runtime: &mut dyn BuiltinContext,
    ) -> RtResult<Outcome> {
        // Callbacks (`sorted(key=f)`, `map`, tools, the JIT) re-enter the VM here, one native
        // dispatch loop per level: stop with R208 before the native stack runs out, whatever
        // stack the host gave this thread.
        if ptl_rt::stack::low(NATIVE_RED_ZONE) {
            return Err(Fault::new("R208", "maximum call depth exceeded (callbacks nest too deep for the native stack)")
                .with_hint("reduce recursion through callbacks, or run on a thread with a larger stack"));
        }
        let depth = self.frames.len();
        self.enter(id, captures, args, kwargs, None)?;
        self.dispatch(runtime, depth)
    }
    fn arguments(&self, call: &Call, base: usize) -> RtResult<(Vec<Value>, Vec<(String, Value)>)> {
        let mut args = Vec::new();
        for (r, spread) in &call.args {
            let v = &self.regs[base + *r as usize];
            if *spread {
                args.extend(v.iter()?);
            } else {
                args.push(v.clone());
            }
        }
        let mut kwargs = Vec::new();
        for (n, r) in &call.kwargs {
            let v = &self.regs[base + *r as usize];
            if let Some(n) = n {
                kwargs.push((n.clone(), v.clone()));
            } else if let Value::Dict(d) = v {
                for (k, v) in d.iter() {
                    if let Value::Str(n) = k {
                        kwargs.push((n.as_str().to_string(), v.clone()));
                    } else {
                        return Err(Fault::wrong_type("keyword names must be strings"));
                    }
                }
            } else {
                return Err(Fault::wrong_type("keyword expansion requires a dict"));
            }
        }
        Ok((args, kwargs))
    }
    fn dispatch(&mut self, runtime: &mut dyn BuiltinContext, stop: usize) -> RtResult<Outcome> {
        loop {
            let profiled = self.profile.is_some() || self.sampler.is_some();
            let res = match (profiled, self.quickening) {
                (false, true) => self.dispatch_frames::<false, true>(runtime, stop),
                (false, false) => self.dispatch_frames::<false, false>(runtime, stop),
                (true, true) => self.dispatch_frames::<true, true>(runtime, stop),
                (true, false) => self.dispatch_frames::<true, false>(runtime, stop),
            };
            match res {
                Err(e) if !self.handlers.is_empty() && self.catch(&e, stop) => continue,
                other => return other,
            }
        }
    }
    /// A condition's value: a bool in Yukon, Python truthiness in the Python dialect.
    #[inline]
    fn truth(&self, v: &Value) -> RtResult<bool> {
        if self.truthy { ptl_rt::builtins::truth(v) } else { v.as_bool() }
    }
    /// Drop the `try` handlers of frames that have returned.
    #[inline]
    fn drop_handlers(&mut self) {
        let n = self.frames.len();
        while self.handlers.last().is_some_and(|h| h.depth > n) {
            self.handlers.pop();
        }
    }
    /// Python-dialect `try`: unwind to the innermost handler of this dispatch level whose
    /// filter matches `fault`. Sandbox enforcement faults (R222-R226, or any fault after a
    /// budget tripped), internal faults and pending exits are never caught.
    #[cold]
    #[inline(never)]
    fn catch(&mut self, fault: &Fault, stop: usize) -> bool {
        if self.pending_exit.is_some() || !catchable(fault) {
            return false;
        }
        let (class, text) = fault_class(fault);
        while let Some(h) = self.handlers.pop() {
            if h.depth <= stop {
                // Belongs to an outer dispatch level: it decides there.
                self.handlers.push(h);
                return false;
            }
            let Some(frame) = self.frames.get(h.depth - 1) else { continue };
            if frame.base != h.base {
                continue;
            }
            let filter = match frame.proto.constants.get(h.filter as usize) {
                Some(Value::Str(s)) => s.as_str().to_string(),
                _ => "*".into(),
            };
            if !filter_matches(&filter, fault.code, class) {
                continue;
            }
            while self.frames.len() > h.depth {
                let f = self.frames.pop().unwrap();
                let end = (f.base + f.proto.nregs).min(self.regs.len());
                self.regs[f.base..end].fill(Value::None);
                self.live[f.base..end].fill(false);
            }
            let top = self.frames.last_mut().unwrap();
            top.pc = h.pc;
            let end = top.base + top.proto.nregs;
            self.drop_iters_from(end);
            let caught = Value::tuple(vec![
                Value::str(fault.code),
                Value::str(text),
                Value::str(class),
                Value::str(&fault.msg),
            ]);
            self.ensure(h.slot as usize + 1);
            self.regs[h.slot as usize] = caught;
            self.live[h.slot as usize] = true;
            self.fault = None;
            self.checked_writeback = None;
            return true;
        }
        false
    }
    fn dispatch_frames<const PROFILED: bool, const QUICKEN: bool>(
        &mut self,
        runtime: &mut dyn BuiltinContext,
        stop: usize,
    ) -> RtResult<Outcome> {
        macro_rules! tick_fuel {
            ($target_pc:expr) => {
                if self.fuel_left == 0 {
                    if let Err(e) = self.refuel() {
                        if let Some(f) = self.frames.last_mut() {
                            f.pc = ($target_pc) + 1;
                        }
                        return Err(self.remember(e, None, None));
                    }
                }
                self.fuel_left -= 1;
            };
        }
        macro_rules! put_local {
            ($base:expr, $r:expr, $v:expr, $heap:expr) => {{
                let idx = $base + ($r as usize);
                let val = $v;
                if is_heap(&val) {
                    $heap = true;
                }
                store_val(&mut self.regs[idx], val);
                self.live[idx] = true;
            }};
        }
        macro_rules! put_local_scalar {
            ($base:expr, $r:expr, $v:expr) => {{
                let idx = $base + ($r as usize);
                let val = $v;
                store_val(&mut self.regs[idx], val);
                self.live[idx] = true;
            }};
        }
        macro_rules! put_global {
            ($g:expr, $v:expr) => {{
                let idx = $g as usize;
                let val = $v;
                store_val(&mut self.regs[idx], val);
                self.live[idx] = true;
            }};
        }

        let top = self.frames.last().unwrap();
        let mut proto = top.proto;
        let mut base = top.base;
        // 0 (or 1 when skipping Native) for a new frame; the handler pc after a caught fault.
        let mut pc = top.pc;
        let mut frame_heap = top.heap;
        let mut adaptive: Option<&'p Adaptive> = if QUICKEN {
            Some(
                top.adaptive
                    .unwrap_or_else(|| adaptive_of(proto)),
            )
        } else {
            None
        };
        // Entry into dispatch always counts one fuel unit (equivalent to `site <= usize::MAX`).
        tick_fuel!(pc);

        loop {
            let site = pc;
            if PROFILED {
                if let Some(sampler) = &mut self.sampler {
                    if pc == 0 {
                        for (i, name) in proto.params.iter().enumerate() {
                            ptl_tensor::profile::argument(
                                &proto.name,
                                name,
                                self.regs[base + i].type_name(),
                            );
                        }
                    }
                    sampler.observe(proto, pc, self.frames.iter().map(|f| (f.proto, f.pc)));
                }
            }
            let op = if QUICKEN {
                // SAFETY: QUICKEN == true guarantees `adaptive` is `Some`.
                unsafe { adaptive.unwrap_unchecked() }.exec_op(pc)
            } else {
                ExecOp::from_op(proto.code[pc])
            };
            if PROFILED {
                if let Some(profile) = &mut self.profile {
                    profile.record(proto, pc, op.to_op(proto.code[pc]));
                }
            }
            pc += 1;
            // Keep the frequent, infallible handlers in the small 16-byte `ExecOp` dispatch loop.
            // Rich container/builtin handlers and diagnostic construction remain cold.
            use ExecOp::*;
            match op {
                Cold => {}
                Native => {
                    if let Some(mut native) = self.native.take() {
                        // Native code meters its own fuel: hand back this VM's unused grant.
                        ptl_rt::sandbox::refund(std::mem::take(&mut self.fuel_left));
                        {
                            let f = self.frames.last_mut().unwrap();
                            f.pc = pc;
                            f.heap = frame_heap;
                        }
                        let args = self.regs[base..base + proto.params.len()].to_vec();
                        let n = self.program.globals.len();
                        let result = native.call(
                            proto,
                            &args,
                            &self.regs[..n],
                            &self.live[..n],
                            runtime,
                            self.frames.len(),
                            self.max_depth,
                        );
                        self.native = Some(native);
                        match result {
                            Ok(None) => {}
                            Ok(Some(Outcome::Exit(code))) => return Ok(Outcome::Exit(code)),
                            Ok(Some(Outcome::Value(value))) => {
                                let frame = self.frames.pop().unwrap();
                                if !self.handlers.is_empty() {
                                    self.drop_handlers();
                                }
                                if frame_heap {
                                    clear_regs(&mut self.regs[base..base + proto.nregs]);
                                }
                                self.drop_iters_from(base);
                                if self.frames.len() == stop {
                                    return Ok(Outcome::Value(value));
                                }
                                if let Some(dst) = frame.dst {
                                    if is_heap(&value) {
                                        let f = self.frames.last_mut().unwrap();
                                        if dst >= f.base && dst < f.base + f.proto.nregs {
                                            f.heap = true;
                                        }
                                    }
                                    store_val(&mut self.regs[dst], value);
                                    self.live[dst] = true;
                                }
                                let f = self.frames.last().unwrap();
                                proto = f.proto;
                                base = f.base;
                                pc = f.pc;
                                frame_heap = f.heap;
                                adaptive = f.adaptive;
                                if pc <= site {
                                    tick_fuel!(pc);
                                }
                            }
                            Err(mut error) => {
                                // The replay already includes the native entry frame.
                                let trace = self.trace(error.fault.clone(), None, None);
                                error.stack.extend(trace.stack.into_iter().skip(1));
                                let fault = error.fault.clone();
                                self.fault = Some(error);
                                return Err(fault);
                            }
                        }
                    }
                    continue;
                }
                Const(d, k) => {
                    put_local!(base, d, clone_val(&proto.constants[k as usize]), frame_heap);
                    continue;
                }
                Move(d, s) => {
                    let v = clone_val(&self.regs[base + s as usize]);
                    put_local!(base, d, v, frame_heap);
                    continue;
                }
                GlobalGet(d, s) if self.live[s as usize] => {
                    if QUICKEN {
                        let a = unsafe { adaptive.unwrap_unchecked() };
                        if a.ready(site) {
                            a.install(site, GlobalCached(d, s));
                        }
                    }
                    let v = clone_val(&self.regs[s as usize]);
                    put_local!(base, d, v, frame_heap);
                    continue;
                }
                GlobalSet(s, r) => {
                    let v = clone_val(&self.regs[base + r as usize]);
                    put_global!(s, v);
                    continue;
                }
                Check(r) if self.live[base + r as usize] => continue,
                Jump(t) => {
                    let target = t as usize;
                    if target <= site {
                        tick_fuel!(target);
                    }
                    pc = target;
                    continue;
                }
                Branch(r, w, t) => {
                    if let Value::Bool(truth) = self.regs[base + r as usize] {
                        if truth == w {
                            let target = t as usize;
                            if target <= site {
                                tick_fuel!(target);
                            }
                            pc = target;
                        }
                        continue;
                    }
                }
                // --- Fused superinstructions ---
                CallScalar1(d, arg, builtin) => {
                    let x = &self.regs[base + arg as usize];
                    if let Some(Ok(v)) = ptl_rt::builtins::call_scalar_builtin(builtin, x) {
                        put_local!(base, d, v, frame_heap);
                        continue;
                    }
                }
                NextGlobal(g, it, t) => {
                    if let Some(iter) = self.get_iter_mut(base + it as usize) {
                        match iter.next() {
                            Some(v) => {
                                put_global!(g, v);
                                pc = site + 2;
                            }
                            None => {
                                self.pop_iter_if_last(base + it as usize);
                                let target = t as usize;
                                if target <= site {
                                    tick_fuel!(target);
                                }
                                pc = target;
                            }
                        }
                        continue;
                    }
                }
                NextLocal(d, it, t) => {
                    if let Some(iter) = self.get_iter_mut(base + it as usize) {
                        match iter.next() {
                            Some(v) => {
                                put_local!(base, d, v, frame_heap);
                                pc = site + 2;
                            }
                            None => {
                                self.pop_iter_if_last(base + it as usize);
                                let target = t as usize;
                                if target <= site {
                                    tick_fuel!(target);
                                }
                                pc = target;
                            }
                        }
                        continue;
                    }
                }
                ForRangeInit(plan_idx) => {
                    if QUICKEN {
                        let plan = *unsafe { adaptive.unwrap_unchecked() }.range_plan(plan_idx);
                        let parsed = match plan.nargs {
                            1 => match self.regs[base + plan.args[0] as usize] {
                                Value::Int(stop) => Some((0i64, stop, 1i64)),
                                _ => None,
                            },
                            2 => match (
                                &self.regs[base + plan.args[0] as usize],
                                &self.regs[base + plan.args[1] as usize],
                            ) {
                                (Value::Int(start), Value::Int(stop)) => Some((*start, *stop, 1i64)),
                                _ => None,
                            },
                            3 => match (
                                &self.regs[base + plan.args[0] as usize],
                                &self.regs[base + plan.args[1] as usize],
                                &self.regs[base + plan.args[2] as usize],
                            ) {
                                (Value::Int(start), Value::Int(stop), Value::Int(step))
                                    if *step != 0 =>
                                {
                                    Some((*start, *stop, *step))
                                }
                                _ => None,
                            },
                            _ => None,
                        };
                        if let Some((start, stop, step)) = parsed {
                            let left_opt = if step == 1 {
                                if start < stop {
                                    usize::try_from(stop as i128 - start as i128).ok()
                                } else {
                                    Some(0)
                                }
                            } else if step > 0 {
                                if start < stop {
                                    usize::try_from(
                                        (stop as i128 - start as i128 - 1) / (step as i128) + 1,
                                    )
                                    .ok()
                                } else {
                                    Some(0)
                                }
                            } else if start > stop {
                                usize::try_from(
                                    (start as i128 - stop as i128 - 1) / (-(step as i128)) + 1,
                                )
                                .ok()
                            } else {
                                Some(0)
                            };
                            if let Some(left) = left_opt {
                                self.set_int_range(
                                    base + plan.iter_reg as usize,
                                    start,
                                    step,
                                    left,
                                );
                                pc = site + plan.skip as usize;
                                continue;
                            }
                        }
                    }
                }
                ForRangeNextGlobal(g, it, t) => {
                    if let Some(r) = self.get_int_range_mut(base + it as usize) {
                        if r.left > 0 {
                            let v = r.next;
                            r.left -= 1;
                            if r.left > 0 {
                                r.next += r.step;
                            }
                            put_global!(g, Value::Int(v));
                            pc = site + 2;
                        } else {
                            self.pop_int_range_if_last(base + it as usize);
                            let target = t as usize;
                            if target <= site {
                                tick_fuel!(target);
                            }
                            pc = target;
                        }
                        continue;
                    }
                }
                ForRangeNextLocal(d, it, t) => {
                    if let Some(r) = self.get_int_range_mut(base + it as usize) {
                        if r.left > 0 {
                            let v = r.next;
                            r.left -= 1;
                            if r.left > 0 {
                                r.next += r.step;
                            }
                            put_local_scalar!(base, d, Value::Int(v));
                            pc = site + 2;
                        } else {
                            self.pop_int_range_if_last(base + it as usize);
                            let target = t as usize;
                            if target <= site {
                                tick_fuel!(target);
                            }
                            pc = target;
                        }
                        continue;
                    }
                }
                IndexGlobalConst(d, g, k, skip) => {
                    if QUICKEN && self.live[g as usize] {
                        if let (Value::Dict(m), Value::Str(key)) =
                            (&self.regs[g as usize], &proto.constants[k as usize])
                        {
                            let cache = unsafe { adaptive.unwrap_unchecked() };
                            if let Some(val) = lookup_dict_const(m, key, cache, site) {
                                let v = clone_val(val);
                                put_local!(base, d, v, frame_heap);
                                pc = site + skip as usize;
                                continue;
                            }
                        }
                    }
                }
                IndexLocalConst(d, l, k, skip) => {
                    let slot = base + l as usize;
                    if QUICKEN && self.live[slot] {
                        if let (Value::Dict(m), Value::Str(key)) =
                            (&self.regs[slot], &proto.constants[k as usize])
                        {
                            let cache = unsafe { adaptive.unwrap_unchecked() };
                            if let Some(val) = lookup_dict_const(m, key, cache, site) {
                                let v = clone_val(val);
                                put_local!(base, d, v, frame_heap);
                                pc = site + skip as usize;
                                continue;
                            }
                        }
                    }
                }
                IndexGlobalConstScalar(d, g, k, builtin, skip) => {
                    if QUICKEN && self.live[g as usize] {
                        if let (Value::Dict(m), Value::Str(key)) =
                            (&self.regs[g as usize], &proto.constants[k as usize])
                        {
                            let cache = unsafe { adaptive.unwrap_unchecked() };
                            if let Some(val) = lookup_dict_const(m, key, cache, site) {
                                if let Some(Ok(v)) = ptl_rt::builtins::call_scalar_builtin(builtin, val) {
                                    put_local!(base, d, v, frame_heap);
                                    pc = site + skip as usize;
                                    continue;
                                }
                            }
                        }
                    }
                }
                IndexLocalConstScalar(d, l, k, builtin, skip) => {
                    let slot = base + l as usize;
                    if QUICKEN && self.live[slot] {
                        if let (Value::Dict(m), Value::Str(key)) =
                            (&self.regs[slot], &proto.constants[k as usize])
                        {
                            let cache = unsafe { adaptive.unwrap_unchecked() };
                            if let Some(val) = lookup_dict_const(m, key, cache, site) {
                                if let Some(Ok(v)) = ptl_rt::builtins::call_scalar_builtin(builtin, val) {
                                    put_local!(base, d, v, frame_heap);
                                    pc = site + skip as usize;
                                    continue;
                                }
                            }
                        }
                    }
                }
                IndexConstCmpBranch(plan_idx) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        let plan = *cache.index_cmp(plan_idx);
                        let slot = if plan.obj_global {
                            plan.obj_slot as usize
                        } else {
                            base + plan.obj_slot as usize
                        };
                        if self.live[slot] {
                            if let (Value::Dict(m), Value::Str(key)) =
                                (&self.regs[slot], &proto.constants[plan.key_k as usize])
                            {
                                if let Some(val) = lookup_dict_const(m, key, cache, site) {
                                    if let Some(res) = compare_fast(
                                        plan.cmp,
                                        val,
                                        &proto.constants[plan.cmp_k as usize],
                                    ) {
                                        if res == plan.want {
                                            let t = plan.target as usize;
                                            if t <= site {
                                                tick_fuel!(t);
                                            }
                                            pc = t;
                                        } else {
                                            pc = site + plan.skip as usize;
                                        }
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                }
                IndexGlobalInt(d, g, i, skip) => {
                    let g_slot = g as usize;
                    let i_slot = base + i as usize;
                    if self.live[g_slot] && self.live[i_slot] {
                        let v = match (&self.regs[g_slot], &self.regs[i_slot]) {
                            (Value::List(l), Value::Int(n)) => l.get_value(*n).ok(),
                            (Value::Dict(m), Value::Str(k)) => m.get_str(k).map(clone_val),
                            (Value::Dict(m), Value::Int(n)) => m.get_int(*n).map(clone_val),
                            _ => None,
                        };
                        if let Some(v) = v {
                            put_local!(base, d, v, frame_heap);
                            pc = site + skip as usize;
                            continue;
                        }
                    }
                }
                IndexGlobalIntGlobal(d, g, ig, skip) => {
                    let g_slot = g as usize;
                    let i_slot = ig as usize;
                    if self.live[g_slot] && self.live[i_slot] {
                        let v = match (&self.regs[g_slot], &self.regs[i_slot]) {
                            (Value::List(l), Value::Int(n)) => l.get_value(*n).ok(),
                            (Value::Dict(m), Value::Str(k)) => m.get_str(k).map(clone_val),
                            (Value::Dict(m), Value::Int(n)) => m.get_int(*n).map(clone_val),
                            _ => None,
                        };
                        if let Some(v) = v {
                            put_local!(base, d, v, frame_heap);
                            pc = site + skip as usize;
                            continue;
                        }
                    }
                }
                IndexLocalInt(d, l, i, skip) => {
                    let l_slot = base + l as usize;
                    let i_slot = base + i as usize;
                    if self.live[l_slot] && self.live[i_slot] {
                        let v = match (&self.regs[l_slot], &self.regs[i_slot]) {
                            (Value::List(xs), Value::Int(n)) => xs.get_value(*n).ok(),
                            (Value::Dict(m), Value::Str(k)) => m.get_str(k).map(clone_val),
                            (Value::Dict(m), Value::Int(n)) => m.get_int(*n).map(clone_val),
                            _ => None,
                        };
                        if let Some(v) = v {
                            put_local!(base, d, v, frame_heap);
                            pc = site + skip as usize;
                            continue;
                        }
                    }
                }
                StoreIndexGlobalInt(g, i, v_reg, skip) => {
                    let root = g as usize;
                    let i_slot = base + i as usize;
                    if self.live[root] && self.live[i_slot] {
                        match (&self.regs[root], &self.regs[i_slot]) {
                            (Value::List(_), Value::Int(n)) => {
                                let idx = *n;
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                if let Value::List(xs) = &mut self.regs[root] {
                                    if xs.set(idx, val).is_ok() {
                                        pc = site + skip as usize;
                                        continue;
                                    }
                                }
                            }
                            (Value::Dict(_), Value::Str(_)) => {
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                // `root` is a global (< base <= i_slot), so disjoint borrow needs no key clone.
                                let (lo, hi) = self.regs.split_at_mut(i_slot);
                                if let (Value::Dict(m), Value::Str(key)) = (&mut lo[root], &hi[0]) {
                                    m.insert_str(key, val);
                                    pc = site + skip as usize;
                                    continue;
                                }
                            }
                            (Value::Dict(_), Value::Int(n)) => {
                                let idx = *n;
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                if let Value::Dict(m) = &mut self.regs[root] {
                                    m.insert_int(idx, val);
                                    pc = site + skip as usize;
                                    continue;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                StoreIndexGlobalGlobal(g, ig, v_reg, skip) => {
                    let root = g as usize;
                    let i_slot = ig as usize;
                    if self.live[root] && self.live[i_slot] && root != i_slot {
                        match (&self.regs[root], &self.regs[i_slot]) {
                            (Value::List(_), Value::Int(n)) => {
                                let idx = *n;
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                if let Value::List(xs) = &mut self.regs[root] {
                                    if xs.set(idx, val).is_ok() {
                                        pc = site + skip as usize;
                                        continue;
                                    }
                                }
                            }
                            (Value::Dict(_), Value::Str(_)) => {
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                if root < i_slot {
                                    let (lo, hi) = self.regs.split_at_mut(i_slot);
                                    if let (Value::Dict(m), Value::Str(key)) = (&mut lo[root], &hi[0]) {
                                        m.insert_str(key, val);
                                        pc = site + skip as usize;
                                        continue;
                                    }
                                } else {
                                    let (lo, hi) = self.regs.split_at_mut(root);
                                    if let (Value::Dict(m), Value::Str(key)) = (&mut hi[0], &lo[i_slot]) {
                                        m.insert_str(key, val);
                                        pc = site + skip as usize;
                                        continue;
                                    }
                                }
                            }
                            (Value::Dict(_), Value::Int(n)) => {
                                let idx = *n;
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                if let Value::Dict(m) = &mut self.regs[root] {
                                    m.insert_int(idx, val);
                                    pc = site + skip as usize;
                                    continue;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                StoreIndexLocalInt(l, i, v_reg, skip) => {
                    let root = base + l as usize;
                    let i_slot = base + i as usize;
                    if self.live[root] && self.live[i_slot] {
                        match (&self.regs[root], &self.regs[i_slot]) {
                            (Value::List(_), Value::Int(n)) => {
                                let idx = *n;
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                if is_heap(&val) {
                                    frame_heap = true;
                                }
                                if let Value::List(xs) = &mut self.regs[root] {
                                    if xs.set(idx, val).is_ok() {
                                        pc = site + skip as usize;
                                        continue;
                                    }
                                }
                            }
                            (Value::Dict(_), Value::Str(_)) => {
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                if is_heap(&val) {
                                    frame_heap = true;
                                }
                                if root != i_slot {
                                    let (dict_val, key_val) = if root < i_slot {
                                        let (lo, hi) = self.regs.split_at_mut(i_slot);
                                        (&mut lo[root], &hi[0])
                                    } else {
                                        let (lo, hi) = self.regs.split_at_mut(root);
                                        (&mut hi[0], &lo[i_slot])
                                    };
                                    if let (Value::Dict(m), Value::Str(key)) = (dict_val, key_val) {
                                        m.insert_str(key, val);
                                        pc = site + skip as usize;
                                        continue;
                                    }
                                } else {
                                    let key = match &self.regs[i_slot] {
                                        Value::Str(s) => s.clone(),
                                        _ => unreachable!(),
                                    };
                                    if let Value::Dict(m) = &mut self.regs[root] {
                                        m.insert_str(&key, val);
                                        pc = site + skip as usize;
                                        continue;
                                    }
                                }
                            }
                            (Value::Dict(_), Value::Int(n)) => {
                                let idx = *n;
                                let val = clone_val(&self.regs[base + v_reg as usize]);
                                if is_heap(&val) {
                                    frame_heap = true;
                                }
                                if let Value::Dict(m) = &mut self.regs[root] {
                                    m.insert_int(idx, val);
                                    pc = site + skip as usize;
                                    continue;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                AppendGlobal(g, recv, arg, dst, guard_kind, skip) => {
                    let root = g as usize;
                    if self.live[root] {
                        let arg_val = &self.regs[base + arg as usize];
                        let guard_ok = match guard_kind {
                            GUARD_NONE => self.allow_nonfinite || !matches!(arg_val, Value::Tensor(_)),
                            GUARD_INT => matches!(arg_val, Value::Int(_)),
                            GUARD_FLOAT => matches!(arg_val, Value::Int(_) | Value::Float(_)),
                            _ => false,
                        };
                        if guard_ok {
                            let recv_ok = if recv == u16::MAX {
                                matches!(&self.regs[root], Value::List(_))
                            } else {
                                matches!(
                                    (&self.regs[base + recv as usize], &self.regs[root]),
                                    (Value::List(a), Value::List(b)) if ptl_rt::List::ptr_eq(a, b)
                                )
                            };
                            if recv_ok {
                                let elem = clone_val(arg_val);
                                if recv != u16::MAX {
                                    drop_and_store(&mut self.regs[base + recv as usize], Value::None);
                                }
                                if let Value::List(l) = &mut self.regs[root] {
                                    l.append(elem);
                                }
                                put_local_scalar!(base, dst, Value::None);
                                pc = site + skip as usize;
                                continue;
                            }
                        }
                    }
                }
                AppendLocal(l, recv, arg, dst, guard_kind, skip) => {
                    let root = base + l as usize;
                    if self.live[root] {
                        let arg_val = &self.regs[base + arg as usize];
                        let guard_ok = match guard_kind {
                            GUARD_NONE => self.allow_nonfinite || !matches!(arg_val, Value::Tensor(_)),
                            GUARD_INT => matches!(arg_val, Value::Int(_)),
                            GUARD_FLOAT => matches!(arg_val, Value::Int(_) | Value::Float(_)),
                            _ => false,
                        };
                        if guard_ok {
                            let recv_ok = if recv == u16::MAX {
                                matches!(&self.regs[root], Value::List(_))
                            } else {
                                matches!(
                                    (&self.regs[base + recv as usize], &self.regs[root]),
                                    (Value::List(a), Value::List(b)) if ptl_rt::List::ptr_eq(a, b)
                                )
                            };
                            if recv_ok {
                                let elem = clone_val(arg_val);
                                if recv != u16::MAX {
                                    drop_and_store(&mut self.regs[base + recv as usize], Value::None);
                                }
                                if let Value::List(xs) = &mut self.regs[root] {
                                    xs.append(elem);
                                }
                                put_local_scalar!(base, dst, Value::None);
                                pc = site + skip as usize;
                                continue;
                            }
                        }
                    }
                }
                CompareConstBranch(o, r, k, target, want, skip) => {
                    if let Some(res) = compare_fast(
                        o,
                        &self.regs[base + r as usize],
                        &proto.constants[k as usize],
                    ) {
                        if res == want {
                            let t = target as usize;
                            if t <= site {
                                tick_fuel!(t);
                            }
                            pc = t;
                        } else {
                            pc = site + skip as usize;
                        }
                        continue;
                    }
                }
                CompareGlobalConstBranch(o, g, k, target, want, skip) => {
                    if self.live[g as usize] {
                        if let Some(res) =
                            compare_fast(o, &self.regs[g as usize], &proto.constants[k as usize])
                        {
                            if res == want {
                                let t = target as usize;
                                if t <= site {
                                    tick_fuel!(t);
                                }
                                pc = t;
                            } else {
                                pc = site + skip as usize;
                            }
                            continue;
                        }
                    }
                }
                CompareLocalConstBranch(o, l, k, target, want, skip) => {
                    let slot = base + l as usize;
                    if self.live[slot] {
                        if let Some(res) =
                            compare_fast(o, &self.regs[slot], &proto.constants[k as usize])
                        {
                            if res == want {
                                let t = target as usize;
                                if t <= site {
                                    tick_fuel!(t);
                                }
                                pc = t;
                            } else {
                                pc = site + skip as usize;
                            }
                            continue;
                        }
                    }
                }
                IncGlobalConst(g, delta, skip) => {
                    let slot = g as usize;
                    if self.live[slot] {
                        if let Value::Int(x) = self.regs[slot] {
                            if let Some(n) = x.checked_add(delta as i64) {
                                self.regs[slot] = Value::Int(n);
                                pc = site + skip as usize;
                                continue;
                            }
                        }
                    }
                }
                IncLocalConst(l, delta, skip) => {
                    let slot = base + l as usize;
                    if self.live[slot] {
                        if let Value::Int(x) = self.regs[slot] {
                            if let Some(n) = x.checked_add(delta as i64) {
                                self.regs[slot] = Value::Int(n);
                                pc = site + skip as usize;
                                continue;
                            }
                        }
                    }
                }
                DictAccum(plan_idx) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        let plan = *cache.accum(plan_idx);
                        let dict_root = if plan.dict_global {
                            plan.dict_slot as usize
                        } else {
                            base + plan.dict_slot as usize
                        };
                        let key_root = if plan.key_global {
                            plan.key_slot as usize
                        } else {
                            base + plan.key_slot as usize
                        };
                        let rhs_val: Option<Value> = match plan.rhs {
                            RhsSource::Const(k) => Some(clone_val(&proto.constants[k as usize])),
                            RhsSource::Global(g) if self.live[g as usize] => {
                                let v = &self.regs[g as usize];
                                matches!(v, Value::Int(_) | Value::Float(_)).then(|| clone_val(v))
                            }
                            RhsSource::Local(l) if self.live[base + l as usize] => {
                                let v = &self.regs[base + l as usize];
                                matches!(v, Value::Int(_) | Value::Float(_)).then(|| clone_val(v))
                            }
                            _ => None,
                        };
                        if let Some(rhs_v) = rhs_val {
                            if self.live[dict_root] && self.live[key_root] {
                                match (&self.regs[dict_root], &self.regs[key_root]) {
                                    (Value::Dict(_), Value::Str(k)) => {
                                        let key = k.clone();
                                        let def_v = &proto.constants[plan.default_k as usize];
                                        let mut dv =
                                            std::mem::replace(&mut self.regs[dict_root], Value::None);
                                        let ok = if let Value::Dict(m) = &mut dv {
                                            m.update_str_with(&key, |cur| {
                                                fast_accum_arith(
                                                    plan.bin_op,
                                                    cur.unwrap_or(def_v),
                                                    &rhs_v,
                                                )
                                            })
                                            .is_ok()
                                        } else {
                                            false
                                        };
                                        self.regs[dict_root] = dv;
                                        if ok {
                                            pc = site + plan.skip as usize;
                                            continue;
                                        }
                                    }
                                    (Value::Dict(_), Value::Int(n)) => {
                                        let key_n = *n;
                                        let def_v = &proto.constants[plan.default_k as usize];
                                        let mut dv =
                                            std::mem::replace(&mut self.regs[dict_root], Value::None);
                                        let ok = if let Value::Dict(m) = &mut dv {
                                            m.update_int_with(key_n, |cur| {
                                                fast_accum_arith(
                                                    plan.bin_op,
                                                    cur.unwrap_or(def_v),
                                                    &rhs_v,
                                                )
                                            })
                                            .is_ok()
                                        } else {
                                            false
                                        };
                                        self.regs[dict_root] = dv;
                                        if ok {
                                            pc = site + plan.skip as usize;
                                            continue;
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
                DictGet(plan_idx) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        let plan = *cache.dict_get(plan_idx);
                        let dict_root = if plan.dict_global {
                            plan.dict_slot as usize
                        } else {
                            base + plan.dict_slot as usize
                        };
                        let key_root = if plan.key_global {
                            plan.key_slot as usize
                        } else {
                            base + plan.key_slot as usize
                        };
                        if self.live[dict_root] && self.live[key_root] {
                            if let Value::Dict(m) = &self.regs[dict_root] {
                                let found = match &self.regs[key_root] {
                                    Value::Str(k) => Some(m.get_str(k)),
                                    Value::Int(n) => Some(m.get_int(*n)),
                                    _ => None,
                                };
                                if let Some(entry) = found {
                                    let val_opt = match entry {
                                        Some(v) => Some(clone_val(v)),
                                        None => match plan.default {
                                            None => Some(Value::None),
                                            Some(RhsSource::Const(k)) => {
                                                Some(clone_val(&proto.constants[k as usize]))
                                            }
                                            Some(RhsSource::Global(g)) if self.live[g as usize] => {
                                                Some(clone_val(&self.regs[g as usize]))
                                            }
                                            Some(RhsSource::Local(l))
                                                if self.live[base + l as usize] =>
                                            {
                                                Some(clone_val(&self.regs[base + l as usize]))
                                            }
                                            _ => None,
                                        },
                                    };
                                    if let Some(v) = val_opt {
                                        put_local!(base, plan.dst, v, frame_heap);
                                        pc = site + plan.skip as usize;
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                }
                ConstTuple(d, idx, skip) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        let v = clone_val(cache.const_tuple(idx));
                        put_local!(base, d, v, frame_heap);
                        pc = site + skip as usize;
                        continue;
                    }
                }
                Binary(o, d, a, b) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        cache.binary(
                            proto,
                            site,
                            o,
                            d,
                            a,
                            b,
                            &self.regs[base + a as usize],
                            &self.regs[base + b as usize],
                        );
                    }
                    let a_slot = base + a as usize;
                    let b_slot = base + b as usize;
                    let (x, y) = (&self.regs[a_slot], &self.regs[b_slot]);
                    if let (Value::Int(x), Value::Int(y)) = (x, y) {
                        if let Some(n) = ops::int_binary(o, *x, *y) {
                            put_local_scalar!(base, d, Value::Int(n));
                            continue;
                        }
                    }
                    if let Some(v) = mixed_number(o, x, y) {
                        put_local_scalar!(base, d, v);
                        continue;
                    }
                    let tensor_lhs = matches!(x, Value::Tensor(_));
                    let tensor_rhs = matches!(y, Value::Tensor(_));
                    if (tensor_lhs || tensor_rhs)
                        && !matches!(x, Value::Record(_))
                        && !matches!(y, Value::Record(_))
                    {
                        let dead = if QUICKEN {
                            unsafe { adaptive.unwrap_unchecked() }.dead_bits(site)
                        } else {
                            0
                        };
                        // Reassignment in-place fast path (`c = c / m`, `c = c * s`):
                        // check BEFORE dead-temp move so `regs[root]` sees `rc == 1` once `a_slot` drops.
                        if a != b
                            && tensor_lhs
                            && !tensor_rhs
                            && (dead & DEAD_A) != 0
                            && matches!(y, Value::Int(_) | Value::Float(_) | Value::Bool(_))
                        {
                            let root_opt = match proto.code.get(pc).copied() {
                                Some(Op::GlobalSet(g, s)) if s == d as Reg => Some(g as usize),
                                Some(Op::PlaceSet(pi, s)) if s == d as Reg => {
                                    let p = &proto.places[pi as usize];
                                    if p.parts.is_empty() && p.guard.is_none() {
                                        Some(if p.global {
                                            p.root as usize
                                        } else {
                                            base + p.root as usize
                                        })
                                    } else {
                                        None
                                    }
                                }
                                _ => None,
                            };
                            if let Some(root) = root_opt {
                                if root != a_slot
                                    && self.live[root]
                                    && matches!(
                                        (&self.regs[root], &self.regs[a_slot]),
                                        (Value::Tensor(t1), Value::Tensor(t2))
                                            if std::ptr::eq(t1.raw() as *const _, t2.raw() as *const _)
                                    )
                                {
                                    let rhs = clone_val(&self.regs[b_slot]);
                                    drop_and_store(&mut self.regs[a_slot], Value::None);
                                    match ptl_rt::tensor::try_binary_scalar_in_place_value(
                                        o.text(),
                                        &mut self.regs[root],
                                        &rhs,
                                        true,
                                    ) {
                                        Ok(true) => {
                                            let v = clone_val(&self.regs[root]);
                                            put_local!(base, d, v, frame_heap);
                                            continue;
                                        }
                                        Ok(false) => {
                                            match ptl_rt::tensor::binary(
                                                o.text(),
                                                &self.regs[root],
                                                &rhs,
                                            ) {
                                                Ok(v) => {
                                                    put_local!(base, d, v, frame_heap);
                                                    continue;
                                                }
                                                Err(e) => {
                                                    self.frames.last_mut().unwrap().pc = pc;
                                                    return Err(self.remember(e, None, None));
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            self.frames.last_mut().unwrap().pc = pc;
                                            return Err(self.remember(e, None, None));
                                        }
                                    }
                                }
                            }
                            let rhs = clone_val(&self.regs[b_slot]);
                            let lhs = std::mem::replace(&mut self.regs[a_slot], Value::None);
                            match ptl_rt::tensor::binary_owned(o.text(), lhs, rhs) {
                                Ok(v) => {
                                    put_local!(base, d, v, frame_heap);
                                    continue;
                                }
                                Err(e) => {
                                    self.frames.last_mut().unwrap().pc = pc;
                                    return Err(self.remember(e, None, None));
                                }
                            }
                        }
                        if a != b
                            && tensor_rhs
                            && !tensor_lhs
                            && (dead & DEAD_B) != 0
                            && matches!(
                                o,
                                crate::bytecode::Binary::Add | crate::bytecode::Binary::Mul
                            )
                            && matches!(x, Value::Int(_) | Value::Float(_) | Value::Bool(_))
                        {
                            let lhs = clone_val(&self.regs[a_slot]);
                            let rhs = std::mem::replace(&mut self.regs[b_slot], Value::None);
                            match ptl_rt::tensor::binary_owned(o.text(), lhs, rhs) {
                                Ok(v) => {
                                    put_local!(base, d, v, frame_heap);
                                    continue;
                                }
                                Err(e) => {
                                    self.frames.last_mut().unwrap().pc = pc;
                                    return Err(self.remember(e, None, None));
                                }
                            }
                        }
                        match ptl_rt::tensor::binary(
                            o.text(),
                            &self.regs[a_slot],
                            &self.regs[b_slot],
                        ) {
                            Ok(v) => {
                                put_local!(base, d, v, frame_heap);
                                continue;
                            }
                            Err(e) => {
                                self.frames.last_mut().unwrap().pc = pc;
                                return Err(self.remember(e, None, None));
                            }
                        }
                    }
                }
                Compare(o, d, a, b) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        cache.compare(
                            site,
                            o,
                            d,
                            a,
                            b,
                            &self.regs[base + a as usize],
                            &self.regs[base + b as usize],
                        );
                    }
                    let v = match (o, &self.regs[base + a as usize], &self.regs[base + b as usize]) {
                        (_, Value::Int(x), Value::Int(y)) => ops::int_compare(o, *x, *y),
                        (_, Value::Str(x), Value::Str(y)) => text_compare(o, x, y),
                        (
                            crate::bytecode::Compare::In | crate::bytecode::Compare::NotIn,
                            Value::Str(k),
                            Value::Dict(m),
                        ) => Some((o == crate::bytecode::Compare::In) == m.contains_str(k)),
                        (
                            crate::bytecode::Compare::In | crate::bytecode::Compare::NotIn,
                            Value::Int(n),
                            Value::Dict(m),
                        ) => Some((o == crate::bytecode::Compare::In) == m.contains_int(*n)),
                        _ => None,
                    };
                    if let Some(v) = v {
                        put_local_scalar!(base, d, Value::Bool(v));
                        continue;
                    }
                }
                GlobalCached(d, s) if self.live[s as usize] => {
                    let v = clone_val(&self.regs[s as usize]);
                    put_local!(base, d, v, frame_heap);
                    continue;
                }
                IntAdd(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if let Some(n) = x.checked_add(*y) {
                            put_local_scalar!(base, d, Value::Int(n));
                            continue;
                        }
                    }
                }
                IntSub(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if let Some(n) = x.checked_sub(*y) {
                            put_local_scalar!(base, d, Value::Int(n));
                            continue;
                        }
                    }
                }
                IntMul(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if let Some(n) = x.checked_mul(*y) {
                            put_local_scalar!(base, d, Value::Int(n));
                            continue;
                        }
                    }
                }
                IntFloorDiv(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if let Some(n) = ops::int_binary(crate::bytecode::Binary::FloorDiv, *x, *y)
                        {
                            put_local_scalar!(base, d, Value::Int(n));
                            continue;
                        }
                    }
                }
                IntMod(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if let Some(n) = ops::int_binary(crate::bytecode::Binary::Mod, *x, *y) {
                            put_local_scalar!(base, d, Value::Int(n));
                            continue;
                        }
                    }
                }
                IntBitAnd(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        put_local_scalar!(base, d, Value::Int(*x & *y));
                        continue;
                    }
                }
                IntBitOr(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        put_local_scalar!(base, d, Value::Int(*x | *y));
                        continue;
                    }
                }
                IntBitXor(d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        put_local_scalar!(base, d, Value::Int(*x ^ *y));
                        continue;
                    }
                }
                FloatAdd(d, a, b) => {
                    if let (Value::Float(x), Value::Float(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        let r = *x + *y;
                        if r.is_finite() {
                            put_local_scalar!(base, d, Value::Float(r));
                            continue;
                        }
                    }
                }
                FloatSub(d, a, b) => {
                    if let (Value::Float(x), Value::Float(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        let r = *x - *y;
                        if r.is_finite() {
                            put_local_scalar!(base, d, Value::Float(r));
                            continue;
                        }
                    }
                }
                FloatMul(d, a, b) => {
                    if let (Value::Float(x), Value::Float(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        let r = *x * *y;
                        if r.is_finite() {
                            put_local_scalar!(base, d, Value::Float(r));
                            continue;
                        }
                    }
                }
                FloatDiv(d, a, b) => {
                    if let (Value::Float(x), Value::Float(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        let r = *x / *y;
                        if r.is_finite() {
                            put_local_scalar!(base, d, Value::Float(r));
                            continue;
                        }
                    }
                }
                FloatMixedAdd(d, a, b) => {
                    if let Some((x, y)) =
                        mixed_pair(&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        let r = x + y;
                        if r.is_finite() {
                            put_local_scalar!(base, d, Value::Float(r));
                            continue;
                        }
                    }
                }
                FloatMixedSub(d, a, b) => {
                    if let Some((x, y)) =
                        mixed_pair(&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        let r = x - y;
                        if r.is_finite() {
                            put_local_scalar!(base, d, Value::Float(r));
                            continue;
                        }
                    }
                }
                FloatMixedMul(d, a, b) => {
                    if let Some((x, y)) =
                        mixed_pair(&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        let r = x * y;
                        if r.is_finite() {
                            put_local_scalar!(base, d, Value::Float(r));
                            continue;
                        }
                    }
                }
                FloatMixedDiv(d, a, b) => {
                    if let Some((x, y)) =
                        mixed_pair(&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        let r = x / y;
                        if r.is_finite() {
                            put_local_scalar!(base, d, Value::Float(r));
                            continue;
                        }
                    }
                }
                FloatFloorDiv(d, a, b) => {
                    if let (Value::Float(x), Value::Float(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if !x.is_nan() && !y.is_nan() {
                            if let Ok(n) = ptl_rt::num::Number::Float(*x)
                                .floor_div(ptl_rt::num::Number::Float(*y))
                            {
                                put_local_scalar!(base, d, n.into_value());
                                continue;
                            }
                        }
                    }
                }
                FloatMod(d, a, b) => {
                    if let (Value::Float(x), Value::Float(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if !x.is_nan() && !y.is_nan() {
                            if let Ok(n) = ptl_rt::num::Number::Float(*x)
                                .modulo(ptl_rt::num::Number::Float(*y))
                            {
                                put_local_scalar!(base, d, n.into_value());
                                continue;
                            }
                        }
                    }
                }
                FloatPow(d, a, b) => {
                    if let (Value::Float(x), Value::Float(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if !x.is_nan() && !y.is_nan() {
                            if let Ok(n) =
                                ptl_rt::num::Number::Float(*x).pow(ptl_rt::num::Number::Float(*y))
                            {
                                put_local_scalar!(base, d, n.into_value());
                                continue;
                            }
                        }
                    }
                }
                TextAdd(d, a, b) => {
                    if let (Value::Str(x), Value::Str(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if x.byte_len() + y.byte_len() >= ops::LARGE && ptl_rt::sandbox::active() {
                            // The checked slow path enforces the sandbox memory budget.
                        } else {
                            let v = Str::concat(x, y);
                            put_local!(base, d, Value::Str(v), frame_heap);
                            continue;
                        }
                    }
                }
                StrAddStoreGlobal(g, a, b) => {
                    let root = g as usize;
                    let a_slot = base + a as usize;
                    let b_slot = base + b as usize;
                    if self.live[root] {
                        let can = matches!(
                            (&self.regs[root], &self.regs[a_slot], &self.regs[b_slot]),
                            (Value::Str(s1), Value::Str(s2), Value::Str(_)) if Str::ptr_eq(s1, s2)
                        );
                        if can {
                            let rhs = match &self.regs[b_slot] {
                                Value::Str(s) => s.clone(),
                                _ => unreachable!(),
                            };
                            // Release the dead temp copy so `self.regs[root]` can mutate in place (`rc == 1`).
                            self.regs[a_slot] = Value::None;
                            if let Value::Str(target) = &mut self.regs[root] {
                                if target.append_in_place(&rhs).is_ok() {
                                    pc = site + 2;
                                    continue;
                                }
                                // Restore `a_slot` so the slow path raises the exact fault/try-except.
                                self.regs[a_slot] = Value::Str(target.clone());
                            }
                        }
                    }
                }
                StrAddStoreLocal(loc, a, b) => {
                    let root = base + loc as usize;
                    let a_slot = base + a as usize;
                    let b_slot = base + b as usize;
                    if self.live[root] {
                        let can = matches!(
                            (&self.regs[root], &self.regs[a_slot], &self.regs[b_slot]),
                            (Value::Str(s1), Value::Str(s2), Value::Str(_)) if Str::ptr_eq(s1, s2)
                        );
                        if can {
                            let rhs = match &self.regs[b_slot] {
                                Value::Str(s) => s.clone(),
                                _ => unreachable!(),
                            };
                            self.regs[a_slot] = Value::None;
                            if let Value::Str(target) = &mut self.regs[root] {
                                if target.append_in_place(&rhs).is_ok() {
                                    frame_heap = true;
                                    pc = site + 2;
                                    continue;
                                }
                                self.regs[a_slot] = Value::Str(target.clone());
                            }
                        }
                    }
                }
                TensorAbsMax(d, x, skip, clear_x) => {
                    let x_slot = base + x as usize;
                    if matches!(&self.regs[x_slot], Value::Tensor(_)) {
                        if let Ok(v) = ptl_rt::builtins::tensors::abs_max_scalar(&self.regs[x_slot]) {
                            if clear_x {
                                drop_and_store(&mut self.regs[x_slot], Value::None);
                            }
                            put_local!(base, d, v, frame_heap);
                            pc = site + skip as usize;
                            continue;
                        }
                    }
                }
                CompareInt(o, d, a, b) => {
                    if let (Value::Int(x), Value::Int(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if let Some(v) = ops::int_compare(o, *x, *y) {
                            put_local_scalar!(base, d, Value::Bool(v));
                            continue;
                        }
                    }
                }
                CompareFloat(o, d, a, b) => {
                    if let (Value::Float(x), Value::Float(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if !x.is_nan() && !y.is_nan() {
                            if let Some(v) = scalar_compare(o, x.partial_cmp(y).unwrap()) {
                                put_local_scalar!(base, d, Value::Bool(v));
                                continue;
                            }
                        }
                    }
                }
                CompareText(o, d, a, b) => {
                    if let (Value::Str(x), Value::Str(y)) =
                        (&self.regs[base + a as usize], &self.regs[base + b as usize])
                    {
                        if let Some(v) = text_compare(o, x, y) {
                            put_local_scalar!(base, d, Value::Bool(v));
                            continue;
                        }
                    }
                }
                Attr(d, s, n) | SetAttr(s, n, d) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        if cache.ready(site) {
                            if let Value::Record(r) = &self.regs[base + s as usize] {
                                if cache.cache_field(site, r.ty(), &proto.names[n as usize]) {
                                    cache.install(
                                        site,
                                        if matches!(op, Attr(..)) {
                                            AttrCached(d, s, n)
                                        } else {
                                            SetAttrCached(s, n, d)
                                        },
                                    );
                                }
                            }
                        }
                    }
                }
                AttrCached(d, s, _) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        if let Value::Record(r) = &self.regs[base + s as usize] {
                            if let Some(index) = cache.field(site, r.ty()) {
                                let value = clone_val(r.get_index(index));
                                put_local!(base, d, value, frame_heap);
                                continue;
                            }
                        }
                    }
                }
                SetAttrCached(s, _, v) => {
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        if let Value::Record(r) = &self.regs[base + s as usize] {
                            if let Some(index) = cache.field(site, r.ty()) {
                                let value = clone_val(&self.regs[base + v as usize]);
                                if let Value::Record(r) = &mut self.regs[base + s as usize] {
                                    r.set_index(index, value);
                                }
                                continue;
                            }
                        }
                    }
                }
                CallDirect(i, id) | CallUser(i, id) => {
                    let c = &proto.calls[i as usize];
                    let valid = match (&c.callee, op) {
                        (Callee::Direct(_), CallDirect(..)) => true,
                        (Callee::Value(r), CallUser(..)) => {
                            matches!(&self.regs[base + *r as usize], Value::Func(f) if f.kind() == FuncKind::User(id) && f.captures().is_empty())
                        }
                        _ => false,
                    };
                    if valid {
                        {
                            let f = self.frames.last_mut().unwrap();
                            f.pc = pc;
                            f.heap = frame_heap;
                        }
                        if PROFILED {
                            if let Some(profile) = &mut self.profile {
                                profile.boundary();
                            }
                        }
                        if let Err(e) =
                            self.enter_direct::<QUICKEN>(id, &c.args, base, base + c.dst as usize)
                        {
                            return Err(self.remember(e, None, None));
                        }
                        let f = self.frames.last().unwrap();
                        proto = f.proto;
                        base = f.base;
                        pc = f.pc;
                        frame_heap = f.heap;
                        adaptive = f.adaptive;
                        tick_fuel!(0);
                        continue;
                    }
                }
                Index(d, s, i) => {
                    let v = match (&self.regs[base + s as usize], &self.regs[base + i as usize]) {
                        (Value::Dict(m), Value::Str(k)) => m.get_str(k).map(clone_val),
                        (Value::Dict(m), Value::Int(n)) => m.get_int(*n).map(clone_val),
                        (Value::List(l), Value::Int(n)) => l.get_value(*n).ok(),
                        _ => None,
                    };
                    if let Some(v) = v {
                        put_local!(base, d, v, frame_heap);
                        continue;
                    }
                }
                SetIndex(s, i, v) => match (
                    &self.regs[base + s as usize],
                    &self.regs[base + i as usize],
                ) {
                    (Value::Dict(_), Value::Str(k)) => {
                        let k = k.clone();
                        let val = clone_val(&self.regs[base + v as usize]);
                        if let Value::Dict(m) = &mut self.regs[base + s as usize] {
                            m.insert_str(&k, val);
                        }
                        continue;
                    }
                    (Value::Dict(_), Value::Int(n)) => {
                        let idx = *n;
                        let val = clone_val(&self.regs[base + v as usize]);
                        if let Value::Dict(m) = &mut self.regs[base + s as usize] {
                            m.insert_int(idx, val);
                        }
                        continue;
                    }
                    (Value::List(_), Value::Int(n)) => {
                        let idx = *n;
                        let val = clone_val(&self.regs[base + v as usize]);
                        if let Value::List(xs) = &mut self.regs[base + s as usize] {
                            if xs.set(idx, val).is_ok() {
                                continue;
                            }
                        }
                    }
                    _ => {}
                },
                Format(d, s, spec, conv) => {
                    if conv == 0
                        && matches!(&self.regs[base + spec as usize], Value::Str(sp) if sp.is_empty())
                    {
                        let formatted = match &self.regs[base + s as usize] {
                            Value::Int(n) => Some(Value::Str(ptl_rt::builtins::int_to_str(*n))),
                            Value::Str(st) => Some(Value::Str(st.clone())),
                            Value::Bool(b) => Some(Value::Str(Str::from_ascii(if *b {
                                "True"
                            } else {
                                "False"
                            }))),
                            Value::None => Some(Value::Str(Str::from_ascii("None"))),
                            _ => None,
                        };
                        if let Some(v) = formatted {
                            put_local!(base, d, v, frame_heap);
                            continue;
                        }
                    }
                }
                Concat(d, s) => {
                    if d != s {
                        let d_slot = base + d as usize;
                        let s_slot = base + s as usize;
                        if let (Value::Str(x), Value::Str(y)) =
                            (&self.regs[d_slot], &self.regs[s_slot])
                        {
                            if x.byte_len() + y.byte_len() < ops::LARGE
                                || !ptl_rt::sandbox::active()
                            {
                                let (lo, hi) = if d_slot < s_slot {
                                    let (a, b) = self.regs.split_at_mut(s_slot);
                                    (&mut a[d_slot], &b[0])
                                } else {
                                    let (a, b) = self.regs.split_at_mut(d_slot);
                                    (&mut b[0], &a[s_slot])
                                };
                                if let (Value::Str(dst_s), Value::Str(rhs_s)) = (lo, hi) {
                                    if dst_s.append_in_place(rhs_s).is_ok() {
                                        if !dst_s.is_inline() {
                                            frame_heap = true;
                                        }
                                        self.live[d_slot] = true;
                                        continue;
                                    }
                                }
                            }
                        }
                    }
                }
                Bool(d, s) => {
                    if let Value::Bool(v) = self.regs[base + s as usize] {
                        put_local_scalar!(base, d, Value::Bool(v));
                        continue;
                    }
                }
                Next(d, i, t) => {
                    if let Some(it) = self.get_iter_mut(base + i as usize) {
                        match it.next() {
                            Some(v) => put_local!(base, d, v, frame_heap),
                            None => {
                                self.pop_iter_if_last(base + i as usize);
                                let target = t as usize;
                                if target <= site {
                                    tick_fuel!(target);
                                }
                                pc = target;
                            }
                        }
                        continue;
                    }
                }
                Clear(start, end) => {
                    if frame_heap {
                        clear_regs(&mut self.regs[base + start as usize..base + end as usize]);
                    }
                    continue;
                }
                PlaceGet(d, i) => {
                    let p = &proto.places[i as usize];
                    let root = if p.global {
                        p.root as usize
                    } else {
                        base + p.root as usize
                    };
                    if self.live[root] {
                        if p.parts.is_empty() {
                            let v = clone_val(&self.regs[root]);
                            put_local!(base, d, v, frame_heap);
                            continue;
                        }
                        if let [Segment::Item(k)] = &p.parts[..] {
                            let v = match (&self.regs[root], &self.regs[base + *k as usize]) {
                                (Value::List(l), Value::Int(n)) => l.get_value(*n).ok(),
                                (Value::Dict(m), Value::Str(key)) => m.get_str(key).map(clone_val),
                                (Value::Dict(m), Value::Int(n)) => m.get_int(*n).map(clone_val),
                                _ => None,
                            };
                            if let Some(v) = v {
                                put_local!(base, d, v, frame_heap);
                                continue;
                            }
                        }
                    }
                }
                PlaceSet(i, r) => {
                    let p = &proto.places[i as usize];
                    let root = if p.global {
                        p.root as usize
                    } else {
                        base + p.root as usize
                    };
                    let checked = self.checked_writeback.take() == Some((root, base + r as usize));
                    if p.parts.is_empty() && (p.guard.is_none() || checked) && self.live[root] {
                        let v = clone_val(&self.regs[base + r as usize]);
                        if p.global {
                            put_global!(root, v);
                        } else {
                            if is_heap(&v) {
                                frame_heap = true;
                            }
                            store_val(&mut self.regs[root], v);
                            self.live[root] = true;
                        }
                        continue;
                    }
                    // `d[k] = v` (str/int key) or `xs[i] = v` (int index) in place on unguarded binding.
                    if let ([Segment::Item(k)], None, true) =
                        (&p.parts[..], p.guard, self.live[root])
                    {
                        let k_slot = base + *k as usize;
                        match (&self.regs[root], &self.regs[k_slot]) {
                            (Value::Dict(_), Value::Str(_)) => {
                                let value = clone_val(&self.regs[base + r as usize]);
                                if !p.global && is_heap(&value) {
                                    frame_heap = true;
                                }
                                if root != k_slot {
                                    let (dict_val, key_val) = if root < k_slot {
                                        let (lo, hi) = self.regs.split_at_mut(k_slot);
                                        (&mut lo[root], &hi[0])
                                    } else {
                                        let (lo, hi) = self.regs.split_at_mut(root);
                                        (&mut hi[0], &lo[k_slot])
                                    };
                                    if let (Value::Dict(m), Value::Str(key)) = (dict_val, key_val) {
                                        m.insert_str(key, value);
                                    }
                                } else {
                                    let key = match &self.regs[k_slot] {
                                        Value::Str(s) => s.clone(),
                                        _ => unreachable!(),
                                    };
                                    if let Value::Dict(m) = &mut self.regs[root] {
                                        m.insert_str(&key, value);
                                    }
                                }
                                self.live[root] = true;
                                continue;
                            }
                            (Value::Dict(_), Value::Int(idx)) => {
                                let idx = *idx;
                                let value = clone_val(&self.regs[base + r as usize]);
                                if !p.global && is_heap(&value) {
                                    frame_heap = true;
                                }
                                if let Value::Dict(m) = &mut self.regs[root] {
                                    m.insert_int(idx, value);
                                }
                                self.live[root] = true;
                                continue;
                            }
                            (Value::List(_), Value::Int(idx)) => {
                                let idx = *idx;
                                let value = clone_val(&self.regs[base + r as usize]);
                                if !p.global && is_heap(&value) {
                                    frame_heap = true;
                                }
                                if let Value::List(xs) = &mut self.regs[root] {
                                    if xs.set(idx, value).is_ok() {
                                        continue;
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Call(i) => {
                    let c = &proto.calls[i as usize];
                    if !PROFILED {
                        if let Some(v) = self.scalar_builtin(c, base) {
                            put_local!(base, c.dst, v, frame_heap);
                            continue;
                        }
                        if let Some(v) = self.dict_get(c, base) {
                            if let Callee::Method { receiver, .. } = &c.callee {
                                if matches!(proto.code.get(pc), Some(Op::PlaceSet(_, r)) if r == receiver)
                                {
                                    pc += 1;
                                }
                            }
                            put_local!(base, c.dst, v, frame_heap);
                            continue;
                        }
                        if self.try_list_append(c, proto, base, &mut pc) {
                            continue;
                        }
                        if c.kwargs.is_empty() {
                            match (&c.callee, &c.args[..]) {
                                (Callee::Method { receiver, name }, [(arg_r, false)])
                                    if name == "join"
                                        && matches!(&self.regs[base + *receiver as usize], Value::Str(_)) =>
                                {
                                    let recv_slot = base + *receiver as usize;
                                    let arg_slot = base + *arg_r as usize;
                                    if let Value::Str(sep) = &self.regs[recv_slot] {
                                        if let Ok(joined) = sep.join_value(&self.regs[arg_slot]) {
                                            if ptl_rt::sandbox::active() {
                                                if let Err(e) = ptl_rt::sandbox::poll() {
                                                    self.frames.last_mut().unwrap().pc = pc;
                                                    return Err(self.remember(e, None, None));
                                                }
                                            }
                                            if matches!(proto.code.get(pc), Some(Op::PlaceSet(_, r)) if r == receiver)
                                            {
                                                pc += 1;
                                            }
                                            put_local!(base, c.dst, Value::Str(joined), frame_heap);
                                            continue;
                                        }
                                    }
                                }
                                (Callee::Builtin(name), [(a0, false), (a1, false)])
                                    if name == "round" =>
                                {
                                    if let (Value::Float(f), Value::Int(n)) = (
                                        &self.regs[base + *a0 as usize],
                                        &self.regs[base + *a1 as usize],
                                    ) {
                                        let nd = (*n).clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                                        if let Ok(num) = ptl_rt::num::round_digits(
                                            ptl_rt::num::Number::Float(*f),
                                            nd,
                                        ) {
                                            put_local_scalar!(base, c.dst, num.into_value());
                                            continue;
                                        }
                                    }
                                }
                                (Callee::Builtin(name), [(a0, false)]) => {
                                    if let Some(res) = ptl_rt::builtins::tensors::try_call_fast(
                                        name,
                                        &self.regs[base + *a0 as usize],
                                    ) {
                                        if let Ok(v) = res {
                                            if ptl_rt::sandbox::active() {
                                                if let Err(e) = ptl_rt::sandbox::poll() {
                                                    self.frames.last_mut().unwrap().pc = pc;
                                                    return Err(self.remember(e, None, None));
                                                }
                                            }
                                            put_local!(base, c.dst, v, frame_heap);
                                            continue;
                                        }
                                    }
                                }
                                (Callee::Method { receiver, name }, args_spec)
                                    if args_spec.len() <= 1
                                        && args_spec.iter().all(|(_, s)| !*s)
                                        && matches!(
                                            &self.regs[base + *receiver as usize],
                                            Value::Tensor(_)
                                        ) =>
                                {
                                    let at = base + *receiver as usize;
                                    let dead = QUICKEN
                                        && (unsafe { adaptive.unwrap_unchecked() }.dead_bits(site)
                                            & DEAD_A)
                                            != 0;
                                    if dead {
                                        let inp_f64 = name == "astype"
                                            && matches!(
                                                &self.regs[at],
                                                Value::Tensor(t)
                                                    if t.raw().dtype() == ptl_tensor::DType::F64
                                            );
                                        let v = std::mem::replace(&mut self.regs[at], Value::None);
                                        let arg0 = args_spec
                                            .first()
                                            .map(|(r, _)| &self.regs[base + *r as usize]);
                                        match ptl_rt::builtins::tensors::try_method_owned_fast(
                                            v, name, arg0,
                                        ) {
                                            Ok(Ok(res)) => {
                                                if !self.allow_nonfinite
                                                    && inp_f64
                                                    && matches!(
                                                        &res,
                                                        Value::Tensor(t)
                                                            if t.raw().dtype()
                                                                == ptl_tensor::DType::F32
                                                                && !t.raw().all_finite()
                                                    )
                                                {
                                                    if let Err(e) = ops::finite_result(
                                                        &res,
                                                        std::iter::empty(),
                                                    ) {
                                                        self.frames.last_mut().unwrap().pc = pc;
                                                        return Err(self.remember(e, None, None));
                                                    }
                                                }
                                                if ptl_rt::sandbox::active() {
                                                    if let Err(e) = ptl_rt::sandbox::poll() {
                                                        self.frames.last_mut().unwrap().pc = pc;
                                                        return Err(self.remember(e, None, None));
                                                    }
                                                }
                                                if matches!(proto.code.get(pc), Some(Op::PlaceSet(_, r)) if r == receiver)
                                                {
                                                    pc += 1;
                                                }
                                                put_local!(base, c.dst, res, frame_heap);
                                                continue;
                                            }
                                            Ok(Err(e)) => {
                                                self.frames.last_mut().unwrap().pc = pc;
                                                return Err(self.remember(e, None, None));
                                            }
                                            Err(v) => {
                                                self.regs[at] = v;
                                            }
                                        }
                                    } else if args_spec.is_empty()
                                        && matches!(name.as_str(), "sum" | "mean" | "max" | "min")
                                    {
                                        if let Some(Ok(res)) =
                                            ptl_rt::builtins::tensors::try_call_fast(
                                                name,
                                                &self.regs[at],
                                            )
                                        {
                                            if ptl_rt::sandbox::active() {
                                                if let Err(e) = ptl_rt::sandbox::poll() {
                                                    self.frames.last_mut().unwrap().pc = pc;
                                                    return Err(self.remember(e, None, None));
                                                }
                                            }
                                            if matches!(proto.code.get(pc), Some(Op::PlaceSet(_, r)) if r == receiver)
                                            {
                                                pc += 1;
                                            }
                                            put_local!(base, c.dst, res, frame_heap);
                                            continue;
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if QUICKEN {
                        let cache = unsafe { adaptive.unwrap_unchecked() };
                        if cache.ready(site)
                            && c.kwargs.is_empty()
                            && c.args.iter().all(|(_, spread)| !*spread)
                        {
                            match c.callee {
                                Callee::Direct(id) => cache.install(site, CallDirect(i, id)),
                                Callee::Value(r) => {
                                    if let Value::Func(f) = &self.regs[base + r as usize] {
                                        if let FuncKind::User(id) = f.kind() {
                                            if f.captures().is_empty() {
                                                cache.install(site, CallUser(i, id));
                                            }
                                        }
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    if let Callee::Direct(id) = c.callee {
                        if c.kwargs.is_empty() && c.args.iter().all(|(_, spread)| !*spread) {
                            if PROFILED {
                                if let Some(profile) = &mut self.profile {
                                    profile.boundary();
                                }
                            }
                            {
                                let f = self.frames.last_mut().unwrap();
                                f.pc = pc;
                                f.heap = frame_heap;
                            }
                            if let Err(e) =
                                self.enter_direct::<QUICKEN>(id, &c.args, base, base + c.dst as usize)
                            {
                                return Err(self.remember(e, None, None));
                            }
                            let f = self.frames.last().unwrap();
                            proto = f.proto;
                            base = f.base;
                            pc = f.pc;
                            frame_heap = f.heap;
                            adaptive = f.adaptive;
                            tick_fuel!(0);
                            continue;
                        }
                    }
                }
                Return(r) => {
                    if PROFILED {
                        if let Some(profile) = &mut self.profile {
                            profile.boundary();
                        }
                    }
                    let value =
                        std::mem::replace(&mut self.regs[base + r as usize], Value::None);
                    let frame = self.frames.pop().unwrap();
                    if !self.handlers.is_empty() {
                        self.drop_handlers();
                    }
                    if frame_heap {
                        clear_regs(&mut self.regs[base..base + proto.nregs]);
                    }
                    self.drop_iters_from(base);
                    if self.frames.len() == stop {
                        return Ok(Outcome::Value(value));
                    }
                    if let Some(d) = frame.dst {
                        if is_heap(&value) {
                            let f = self.frames.last_mut().unwrap();
                            if d >= f.base && d < f.base + f.proto.nregs {
                                f.heap = true;
                            }
                        }
                        store_val(&mut self.regs[d], value);
                        self.live[d] = true;
                    }
                    let f = self.frames.last().unwrap();
                    proto = f.proto;
                    base = f.base;
                    pc = f.pc;
                    frame_heap = f.heap;
                    adaptive = f.adaptive;
                    if pc <= site {
                        tick_fuel!(pc);
                    }
                    continue;
                }
                GlobalGet(..) | GlobalCached(..) | Check(..) => {}
            }
            let slow_op = if QUICKEN && op.is_specialized() {
                let cache = unsafe { adaptive.unwrap_unchecked() };
                cache.deopt(proto, site)
            } else {
                proto.code[site]
            };
            // Sync cached `frame_heap` before calling into cold `step()`.
            self.frames.last_mut().unwrap().heap = frame_heap;
            if PROFILED {
                if matches!(slow_op, Op::Call(_)) {
                    if let Some(profile) = &mut self.profile {
                        profile.boundary();
                    }
                }
            }
            let result = self.step(slow_op, proto, base, &mut pc, runtime, stop);
            if let Some(code) = self.pending_exit.take() {
                return Ok(Outcome::Exit(code));
            }
            match result {
                Err(e) => {
                    if let Some(f) = self.frames.last_mut() {
                        f.pc = pc;
                    }
                    return Err(self.remember(e, None, None));
                }
                Ok(Some(out)) => return Ok(out),
                Ok(None) => {}
            }
            // Reload frame state if a call/return changed the active frame, or refresh `frame_heap`.
            if matches!(slow_op, Op::Call(_) | Op::Return(_)) {
                let f = self.frames.last().unwrap();
                if f.base != base {
                    proto = f.proto;
                    base = f.base;
                    pc = f.pc;
                    frame_heap = f.heap;
                    adaptive = if QUICKEN {
                        Some(
                            f.adaptive.unwrap_or_else(|| {
                                adaptive_of(proto)
                            }),
                        )
                    } else {
                        None
                    };
                    if pc <= site {
                        tick_fuel!(pc);
                    }
                    continue;
                }
            }
            frame_heap = self.frames.last().unwrap().heap;
            if pc <= site {
                tick_fuel!(pc);
            }
        }
    }
    #[inline(never)]
    fn step(
        &mut self,
        op: Op,
        proto: &Proto,
        base: usize,
        pc: &mut usize,
        runtime: &mut dyn BuiltinContext,
        stop: usize,
    ) -> RtResult<Option<Outcome>> {
        use Op::*;
        match op {
            Native => {},
            Clear(start, end) => {
                if self.frames.last().unwrap().heap {
                    for v in &mut self.regs[base + start as usize..base + end as usize] {
                        *v = Value::None;
                    }
                }
            }
            Const(d, k) => self.put(base + d as usize, proto.constants[k as usize].clone()),
            Move(d, s) => self.put(base + d as usize, self.regs[base + s as usize].clone()),
            GlobalGet(d, s) => {
                let s = s as usize;
                if !self.live[s] {
                    return Err(Fault::wrong_type(format!(
                        "`{}` has no value on this execution path",
                        self.program.globals[s]
                    )));
                }
                self.put(base + d as usize, self.regs[s].clone());
            }
            GlobalSet(s, r) => self.put(s as usize, self.regs[base + r as usize].clone()),
            Check(r) => {
                if !self.live[base + r as usize] {
                    return Err(Fault::wrong_type(format!(
                        "`{}` has no value on this execution path",
                        proto
                            .locals
                            .iter()
                            .find(|(_, s)| *s == r)
                            .map(|(n, _)| n.as_str())
                            .unwrap_or("local")
                    )));
                }
            }
            Guard(r, i, param) => {
                let v = &self.regs[base + r as usize];
                let (ty, expected) = &proto.guards[i as usize];
                if !ty.matches(v) {
                    let f = Fault::new(
                        if v.is_none() { "R215" } else { "R206" },
                        format!(
                            "typed boundary expected {expected}, found {}",
                            v.type_name()
                        ),
                    )
                    .with_hint("validate dynamic data before passing it to typed code");
                    if param {
                        self.live[base + r as usize..base + proto.params.len()].fill(false);
                    }
                    return Err(f);
                }
            }
            Provided(r, t) => {
                let f = self.frames.last().unwrap();
                if (r < 64 && f.supplied & (1u64 << r) != 0)
                    || (r >= 64 && self.live[base + r as usize])
                {
                    *pc = t as usize;
                }
            }
            Binary(o, d, a, b) => {
                let a_slot = base + a as usize;
                let b_slot = base + b as usize;
                let tensor_lhs = matches!(&self.regs[a_slot], Value::Tensor(_));
                let tensor_rhs = matches!(&self.regs[b_slot], Value::Tensor(_));
                if tensor_lhs || tensor_rhs {
                    // Case 1: `a` is an unnamed temporary cleared immediately after this op
                    // (e.g. `np.arange(4096).astype(np.float64).reshape((64, 64)) * 0.001`).
                    let a_cleared = a != b
                        && tensor_lhs
                        && !tensor_rhs
                        && matches!(proto.code.get(*pc), Some(Op::Clear(cs, ce)) if (*cs..*ce).contains(&a))
                        && !proto.locals.iter().any(|(_, r)| *r == a);
                    if a_cleared {
                        let rhs = clone_val(&self.regs[b_slot]);
                        let lhs = std::mem::replace(&mut self.regs[a_slot], Value::None);
                        let v = ptl_rt::tensor::binary_owned(o.text(), lhs, rhs)?;
                        self.put(base + d as usize, v);
                        return Ok(None);
                    }
                    // Case 2: safe-scalar in-place overwrite `c = c / m` or `c = c * s` where
                    // `GlobalSet`/`PlaceSet` immediately writes `d` back to the same tensor root.
                    let safe_scalar = match (o, &self.regs[b_slot]) {
                        (crate::bytecode::Binary::Mul, Value::Float(f)) => f.is_finite() && f.abs() <= 1.0,
                        (crate::bytecode::Binary::Div, Value::Float(f)) => f.is_finite() && f.abs() >= 1.0,
                        _ => false,
                    };
                    if a != b && tensor_lhs && safe_scalar {
                        let root_opt = match proto.code.get(*pc).copied() {
                            Some(Op::GlobalSet(g, s)) if s == d => Some(g as usize),
                            Some(Op::PlaceSet(pi, s)) if s == d => {
                                let p = &proto.places[pi as usize];
                                if p.parts.is_empty() && p.guard.is_none() {
                                    Some(if p.global { p.root as usize } else { base + p.root as usize })
                                } else {
                                    None
                                }
                            }
                            _ => None,
                        };
                        if let Some(root) = root_opt {
                            let same = self.live[root]
                                && matches!(
                                    (&self.regs[root], &self.regs[a_slot]),
                                    (Value::Tensor(t1), Value::Tensor(t2))
                                        if std::ptr::eq(t1.raw() as *const _, t2.raw() as *const _)
                                )
                                && matches!(proto.code.get(*pc + 1), Some(Op::Clear(cs, ce)) if (*cs..*ce).contains(&a))
                                && !proto.locals.iter().any(|(_, r)| *r == a);
                            if same {
                                let rhs = clone_val(&self.regs[b_slot]);
                                self.regs[a_slot] = Value::None;
                                let lhs = std::mem::replace(&mut self.regs[root], Value::None);
                                let v = ptl_rt::tensor::binary_owned(o.text(), lhs, rhs)?;
                                self.put(base + d as usize, v);
                                return Ok(None);
                            }
                        }
                    }
                }
                let lhs = &self.regs[a_slot];
                let rhs = &self.regs[b_slot];
                let v = ops::binary(o, lhs, rhs)?;
                if !self.allow_nonfinite
                    && !(matches!(&v, Value::Tensor(_)) && (tensor_lhs || tensor_rhs))
                {
                    ops::finite_result(&v, [lhs, rhs])?;
                }
                self.put(base + d as usize, v);
            }
            Unary(crate::bytecode::Unary::Not, d, s) if self.truthy => {
                let v = !self.truth(&self.regs[base + s as usize])?;
                self.put(base + d as usize, Value::Bool(v));
            }
            Unary(o, d, s) => {
                let src = &self.regs[base + s as usize];
                let v = ops::unary(o, src)?;
                if !self.allow_nonfinite
                    && !(matches!(&v, Value::Tensor(_)) && matches!(src, Value::Tensor(_)))
                {
                    ops::finite_result(&v, [src])?;
                }
                self.put(base + d as usize, v);
            }
            Compare(o, d, a, b) => {
                let v = ops::compare(
                    o,
                    &self.regs[base + a as usize],
                    &self.regs[base + b as usize],
                )?;
                self.put(base + d as usize, v);
            }
            Jump(t) => *pc = t as usize,
            Branch(r, w, t) => {
                if self.truth(&self.regs[base + r as usize])? == w {
                    *pc = t as usize;
                }
            }
            Bool(d, s) => {
                let v = self.truth(&self.regs[base + s as usize])?;
                self.put(base + d as usize, Value::Bool(v));
            }
            Call(i) => {
                self.frames.last_mut().unwrap().pc = *pc;
                let c = &proto.calls[i as usize];
                let dst = base + c.dst as usize;
                if let Callee::Direct(id) = c.callee {
                    if c.kwargs.is_empty() && c.args.iter().all(|(_, s)| !*s) {
                        if self.quickening {
                            self.enter_direct::<true>(id, &c.args, base, dst)?;
                        } else {
                            self.enter_direct::<false>(id, &c.args, base, dst)?;
                        }
                        return Ok(None);
                    }
                }
                let (args, kwargs) = self.arguments(c, base)?;
                match &c.callee {
                    Callee::Direct(id) => self.enter(*id, &[], &args, &kwargs, Some(dst))?,
                    Callee::Value(r) => {
                        let v = self.regs[base + *r as usize].clone();
                        if let Some(value) =
                            ptl_rt::autograd::call_transformed(runtime, &v, &args, &kwargs, self)?
                        {
                            self.put(dst, value);
                        } else {
                            match v {
                                Value::Func(f) => match f.kind() {
                                    FuncKind::User(id) => {
                                        self.enter(id, f.captures(), &args, &kwargs, Some(dst))?
                                    }
                                    FuncKind::Builtin(id) => {
                                        let bname = BUILTINS[id as usize].name;
                                        let v = runtime.call_with(
                                            bname,
                                            &args,
                                            &kwargs,
                                            self,
                                        )?;
                                        match v {
                                            CallResult::Value(v) => {
                                                if !self.allow_nonfinite
                                                    && !(matches!(&v, Value::Tensor(_))
                                                        && tensor_builtin_checked(bname))
                                                {
                                                    ops::finite_result(
                                                        &v,
                                                        args.iter()
                                                            .chain(kwargs.iter().map(|(_, v)| v)),
                                                    )?;
                                                }
                                                self.put(dst, v)
                                            }
                                            CallResult::Exit(c) => {
                                                return Ok(Some(Outcome::Exit(c)))
                                            }
                                        }
                                    }
                                },
                                Value::Record(_) if ptl_rt::py::is_handle(&v) => {
                                    let r = ptl_rt::py::with_caller(&mut *runtime, self, || {
                                        ptl_rt::py::call(&v, &args, &kwargs)
                                    })?;
                                    self.put(dst, r)
                                }
                                other => {
                                    return Err(Fault::wrong_type(format!(
                                        "{} is not callable",
                                        other.type_name()
                                    )))
                                }
                            }
                        }
                    }
                    Callee::Builtin(n) => {
                        let v = runtime.call_with(n, &args, &kwargs, self)?;
                        match v {
                            CallResult::Value(v) => {
                                if !self.allow_nonfinite
                                    && !(matches!(&v, Value::Tensor(_))
                                        && tensor_builtin_checked(n))
                                {
                                    ops::finite_result(
                                        &v,
                                        args.iter().chain(kwargs.iter().map(|(_, v)| v)),
                                    )?;
                                }
                                self.put(dst, v)
                            }
                            CallResult::Exit(c) => return Ok(Some(Outcome::Exit(c))),
                        }
                    }
                    Callee::Method { receiver, name } => {
                        let at = base + *receiver as usize;
                        // Fast owned tensor method path when receiver is a dead unnamed temporary
                        // (e.g. `.astype(np.float64)` / `.reshape((64, 64))` chains): avoids clone & copy.
                        let dead_recv = proto
                            .adaptive
                            .get()
                            .is_some_and(|a| (*pc > 0) && (a.dead_bits(*pc - 1) & DEAD_A) != 0)
                            || (!proto.locals.iter().any(|(_, r)| r == receiver)
                                && matches!(proto.code.get(*pc), Some(Op::Clear(cs, ce)) if (*cs..*ce).contains(receiver)));
                        if matches!(&self.regs[at], Value::Tensor(_)) && dead_recv {
                            let v = std::mem::replace(&mut self.regs[at], Value::None);
                            match ptl_rt::builtins::tensors::try_method_owned(v, name, &args, &kwargs) {
                                Ok(res) => {
                                    let result = res?;
                                    if !self.allow_nonfinite
                                        && name == "astype"
                                        && matches!(&result, Value::Tensor(t) if !t.raw().all_finite())
                                    {
                                        ops::finite_result(&result, std::iter::empty())?;
                                    }
                                    self.put(dst, result);
                                    return Ok(None);
                                }
                                Err(v) => {
                                    self.regs[at] = v;
                                }
                            }
                        }
                        let mutable = ptl_rt::builtins::lookup(self.regs[at].type_name(), name)
                            .is_some_and(|s| s.purity == ptl_rt::builtins::Purity::Mutates);
                        let mut v = std::mem::replace(&mut self.regs[at], Value::None);
                        // PlaceGet captured the receiver before evaluating arguments.
                        // Its matching write-back still owns that same list, but this
                        // is an implementation temporary, not a language-level copy.
                        // Drop that owner during non-callback list methods. Real copies
                        // (including arguments and iterator snapshots) remain owners.
                        // Callback methods such as sort must keep globals readable.
                        let reuse = if matches!(name.as_str(), "append" | "extend" | "insert" | "pop" | "remove" | "reverse" | "clear") {
                            match proto.code.get(*pc).copied() {
                                Some(Op::PlaceSet(i, r)) if r == *receiver => {
                                    let p = &proto.places[i as usize];
                                    let root = if p.global { p.root as usize } else { base + p.root as usize };
                                    let preserves = p.guard.is_none_or(|g| list_method_preserves(&proto.guards[g as usize].0, name, &args, &kwargs));
                                    // A popped tensor may fail the finite-result check
                                    // after mutation; retain the old binding in that case.
                                    let finite = name != "pop" || self.allow_nonfinite || finite_pop(&v, &args, &kwargs);
                                    if p.parts.is_empty() && preserves && finite && matches!((&v, &self.regs[root]),
                                        (Value::List(a), Value::List(b)) if ptl_rt::List::ptr_eq(a, b)) {
                                        self.regs[root] = Value::None;
                                        Some(root)
                                    } else { None }
                                }
                                _ => None,
                            }
                        } else { None };
                        let result = runtime.method_with(&mut v, name, &args, &kwargs, self);
                        if let Some(root) = reuse { self.regs[root] = v.clone(); }
                        // Restore the receiver even on faults, for exact locals.
                        self.regs[at] = v;
                        let result = result?;
                        if !self.allow_nonfinite && !tensor_method_result_checked(&self.regs[at], name, &result) {
                            ops::finite_result(
                                &result,
                                std::iter::once(&self.regs[at])
                                    .chain(args.iter())
                                    .chain(kwargs.iter().map(|(_, v)| v)),
                            )?;
                        }
                        if let Some(root) = reuse { self.checked_writeback = Some((root, at)); }
                        // The compiler captures a place before the receiver's type is
                        // known. Only mutating methods write that snapshot back.
                        // Writing a read-only indexed/sliced str is invalid, and a
                        // read-only callback must not undo changes to its root.
                        if !mutable && matches!(proto.code.get(*pc), Some(Op::PlaceSet(_, r)) if r == receiver) {
                            *pc += 1;
                        }
                        self.put(dst, result);
                    }
                    Callee::MutBuiltin { receiver, name } => {
                        let at = base + *receiver as usize;
                        let mut v = std::mem::replace(&mut self.regs[at], Value::None);
                        let result = runtime.call_mut(name, &mut v, &args, &kwargs);
                        self.regs[at] = v;
                        match result? {
                            CallResult::Value(v) => {
                                if !self.allow_nonfinite {
                                    ops::finite_result(
                                        &v,
                                        args.iter().chain(kwargs.iter().map(|(_, v)| v)),
                                    )?;
                                }
                                self.put(dst, v)
                            }
                            CallResult::Exit(c) => return Ok(Some(Outcome::Exit(c))),
                        }
                    }
                }
            }
            Return(r) => {
                let value = std::mem::replace(&mut self.regs[base + r as usize], Value::None);
                let frame = self.frames.pop().unwrap();
                if !self.handlers.is_empty() { self.drop_handlers(); }
                if frame.heap {
                    clear_regs(&mut self.regs[base..base + proto.nregs]);
                }
                self.drop_iters_from(base);
                if let Some(d) = frame.dst {
                    self.put(d, value.clone());
                }
                if self.frames.len() == stop {
                    return Ok(Some(Outcome::Value(value)));
                }
            }
            List(d) => self.put(base + d as usize, Value::list(vec![])),
            Tuple(d) => {
                let v = std::mem::replace(&mut self.regs[base + d as usize], Value::None);
                let Value::List(l) = v else {
                    return Err(Fault::wrong_type("invalid tuple construction"));
                };
                self.put(base + d as usize, Value::tuple(l.into_vec()));
            }
            Set(d) => self.put(base + d as usize, Value::Set(ptl_rt::Set::new())),
            Dict(d) => self.put(base + d as usize, Value::Dict(ptl_rt::Dict::new())),
            Append(d, s) => {
                let v = self.regs[base + s as usize].clone();
                match &mut self.regs[base + d as usize] {
                    Value::List(l) => l.append(v),
                    Value::Set(s) => {
                        s.add(v)?;
                    }
                    _ => return Err(Fault::wrong_type("invalid comprehension destination")),
                }
            }
            DictInsert(d, k, v) => {
                let k = self.regs[base + k as usize].clone();
                let v = self.regs[base + v as usize].clone();
                if let Value::Dict(d) = &mut self.regs[base + d as usize] {
                    d.insert(k, v)?;
                } else {
                    return Err(Fault::wrong_type("invalid dict destination"));
                }
            }
            Extend(d, s) => {
                let values: Vec<_> = self.regs[base + s as usize].iter()?.collect();
                match &mut self.regs[base + d as usize] {
                    Value::List(l) => l.extend(values),
                    Value::Set(s) => {
                        for v in values {
                            s.add(v)?;
                        }
                    }
                    _ => return Err(Fault::wrong_type("invalid expansion")),
                }
            }
            DictUpdate(d, s) => {
                let Value::Dict(other) = self.regs[base + s as usize].clone() else {
                    return Err(Fault::wrong_type("dict expansion requires a dict"));
                };
                if let Value::Dict(d) = &mut self.regs[base + d as usize] {
                    d.update(&other);
                }
            }
            PlaceGet(d, i) => {
                let place = &proto.places[i as usize];
                let root = if place.global {
                    place.root as usize
                } else {
                    base + place.root as usize
                };
                if !self.live[root] {
                    return Err(Fault::wrong_type(format!(
                        "`{}` has no value on this execution path",
                        place.name
                    )));
                }
                let mut v = self.regs[root].clone();
                for part in &place.parts {
                    v = get_segment(&v, part, &self.regs, base)?;
                }
                self.put(base + d as usize, v);
            }
            PlaceSet(i, _) | PlaceDel(i) => {
                let place = &proto.places[i as usize];
                let root = if place.global {
                    place.root as usize
                } else {
                    base + place.root as usize
                };
                if !self.live[root] {
                    return Err(Fault::wrong_type(format!(
                        "`{}` has no value on this execution path",
                        place.name
                    )));
                }
                let value = if let PlaceSet(_, s) = op {
                    Some(self.regs[base + s as usize].clone())
                } else {
                    None
                };
                let prior = self.checked_writeback.take();
                let checked = matches!(op, PlaceSet(_, s) if prior == Some((root, base + s as usize)));
                let preserves = place.guard.is_none_or(|g| list_write_preserves(&proto.guards[g as usize].0, &self.regs[root], &place.parts, value.as_ref()));
                let guard_preserved = preserves || checked;
                let mut v = if guard_preserved {
                    std::mem::replace(&mut self.regs[root], Value::None)
                } else { self.regs[root].clone() };
                let updated = update_path(&mut v, &place.parts, value, &self.regs, base);
                if let Err(error) = updated {
                    if guard_preserved { self.regs[root] = v; }
                    return Err(error);
                }
                if matches!(op, PlaceSet(..)) {
                    if let Some(i) = place.guard.filter(|_| !guard_preserved) {
                        let (ty, expected) = &proto.guards[i as usize];
                        if !ty.matches(&v) {
                            return Err(boundary_fault(&v, expected));
                        }
                    }
                }
                self.put(root, v);
            }
            TensorIndex(d, s, i) => {
                let indices = tensor_indices(&proto.indices[i as usize], &self.regs, base)?;
                let obj = &self.regs[base + s as usize];
                let v = if let Value::Tensor(t) = obj {
                    t.slice(&indices)?
                } else {
                    obj.get_item(&tuple_index(&proto.indices[i as usize], &self.regs, base)?)?
                };
                self.put(base + d as usize, v);
            }
            SetLiteral(d, constant) => {
                let values = self.regs[base + d as usize].iter()?.collect();
                self.put(
                    base + d as usize,
                    Value::Set(ptl_rt::Set::from_literal(values, constant)?),
                );
            }
            Attr(d, s, n) => {
                let v = ops::attr(&self.regs[base + s as usize], &proto.names[n as usize])?;
                self.put(base + d as usize, v);
            }
            Index(d, s, i) => {
                let v = self.regs[base + s as usize].get_item(&self.regs[base + i as usize])?;
                self.put(base + d as usize, v);
            }
            Slice(d, s, a, b, c) => {
                let v = self.regs[base + s as usize].get_slice(
                    ops::bound(&self.regs[base + a as usize])?,
                    ops::bound(&self.regs[base + b as usize])?,
                    ops::bound(&self.regs[base + c as usize])?,
                )?;
                self.put(base + d as usize, v);
            }
            SetIndex(s, i, v) => {
                let i = self.regs[base + i as usize].clone();
                let v = self.regs[base + v as usize].clone();
                self.regs[base + s as usize].set_item(i, v)?;
            }
            SetAttr(s, n, v) => {
                let v = self.regs[base + v as usize].clone();
                ops::set_attr(
                    &mut self.regs[base + s as usize],
                    &proto.names[n as usize],
                    v,
                )?;
            }
            SetSlice(s, a, b, c, v) => {
                let (a, b, c, v) = (
                    self.regs[base + a as usize].clone(),
                    self.regs[base + b as usize].clone(),
                    self.regs[base + c as usize].clone(),
                    self.regs[base + v as usize].clone(),
                );
                ops::set_slice(&mut self.regs[base + s as usize], &a, &b, &c, &v)?;
            }
            DelIndex(s, i) => {
                let i = self.regs[base + i as usize].clone();
                ops::del_index(&mut self.regs[base + s as usize], &i)?;
            }
            DelSlice(s, a, b, c) => {
                let (a, b, c) = (
                    self.regs[base + a as usize].clone(),
                    self.regs[base + b as usize].clone(),
                    self.regs[base + c as usize].clone(),
                );
                ops::del_slice(&mut self.regs[base + s as usize], &a, &b, &c)?;
            }
            Iter(i, s) => {
                let v = self.regs[base + s as usize].iter()?;
                self.set_iter(base + i as usize, v);
            }
            Next(d, i, t) => {
                let v = self.get_iter_mut(base + i as usize).unwrap().next();
                if let Some(v) = v {
                    self.put(base + d as usize, v);
                } else {
                    self.pop_iter_if_last(base + i as usize);
                    *pc = t as usize;
                }
            }
            Unpack(s, i) => {
                let values: Vec<_> = self.regs[base + s as usize].iter()?.collect();
                let targets = &proto.unpacks[i as usize];
                if values.len() != targets.len() {
                    return Err(Fault::wrong_type(format!(
                        "unpacking requires {} values",
                        targets.len()
                    )));
                }
                for (r, v) in targets.iter().zip(values) {
                    self.put(base + *r as usize, v);
                }
            }
            Record(d, start, n) => {
                let ty = proto
                    .record
                    .clone()
                    .ok_or_else(|| Fault::wrong_type("missing record type"))?;
                let v = ptl_rt::Record::from_slice(
                    ty,
                    &self.regs[base + start as usize..base + start as usize + n as usize],
                )?;
                self.put(base + d as usize, Value::Record(v));
            }
            Closure(d, i) => {
                let c = &proto.closures[i as usize];
                let captures = c
                    .captures
                    .iter()
                    .map(|r| self.regs[base + *r as usize].clone())
                    .collect();
                self.put(
                    base + d as usize,
                    Value::Func(Func::new(
                        FuncKind::User(c.function),
                        function_name(&self.program.functions[c.function as usize].name),
                        captures,
                    )),
                );
            }
            Format(d, s, spec, conv) => {
                let spec = fmt::str(&self.regs[base + spec as usize]);
                let original = &self.regs[base + s as usize];
                let converted = match conv {
                    b's' => Some(Value::str(&fmt::str(original))),
                    b'a' => Some(Value::str(&ascii_repr(original))),
                    _ => None,
                };
                let value = converted.as_ref().unwrap_or(original);
                let text = fmt::format(value, &spec, conv == b'r').map_err(|e| {
                    Fault::new(e.code(), format!("invalid format spec {spec:?}: {e:?}"))
                })?;
                if let Some(f) = ptl_rt::sandbox::tripped() {
                    return Err(f);
                }
                self.put(base + d as usize, Value::str(&text));
            }
            Concat(d, s) => {
                let a = std::mem::replace(&mut self.regs[base + d as usize], Value::None);
                let Value::Str(mut a) = a else {
                    return Err(Fault::wrong_type("invalid f-string"));
                };
                if let Value::Str(b) = &self.regs[base + s as usize] {
                    let b = b.clone();
                    a.append_in_place(&b)?;
                    self.put(base + d as usize, Value::Str(a));
                } else {
                    let b = Str::new(&fmt::str(&self.regs[base + s as usize]));
                    if let Some(f) = ptl_rt::sandbox::tripped() {
                        return Err(f);
                    }
                    a.append_in_place(&b)?;
                    self.put(base + d as usize, Value::Str(a));
                }
            }
            Assert(r, i) => {
                if !self.truth(&self.regs[base + r as usize])? {
                    self.frames.last_mut().unwrap().pc = *pc;
                    let a = &proto.assertions[i as usize];
                    let msg = a
                        .message
                        .map(|r| fmt::str(&self.regs[base + r as usize]))
                        .unwrap_or_else(|| "assertion failed".into());
                    let (left, right) = a
                        .sides
                        .map(|(l, r)| {
                            (
                                Some(fmt::repr(&self.regs[base + l as usize])),
                                Some(fmt::repr(&self.regs[base + r as usize])),
                            )
                        })
                        .unwrap_or_default();
                    return Err(self.remember(Fault::new("R209", msg), left, right));
                }
            }
            Fail(r) => return Err(Fault::new("R216", fmt::str(&self.regs[base + r as usize]))),
            TryBegin(handler, filter, slot) => self.handlers.push(Handler {
                depth: self.frames.len(),
                base,
                pc: handler as usize,
                filter,
                slot,
            }),
            TryEnd => {
                let depth = self.frames.len();
                if self.handlers.last().is_some_and(|h| h.depth == depth && h.base == base) {
                    self.handlers.pop();
                }
            }
            _ => unreachable!("specialized instruction escaped dispatch"),
        }
        Ok(None)
    }
}
/// Native stack a VM re-entry keeps free: enough for one more dispatch loop and the builtin
/// that called it, in debug builds too.
const NATIVE_RED_ZONE: usize = 256 << 10;

impl Drop for Vm<'_> {
    fn drop(&mut self) {
        // Granted but unused fuel goes back, so receipts count exactly the steps taken.
        ptl_rt::sandbox::refund(std::mem::take(&mut self.fuel_left));
    }
}
impl Caller for Vm<'_> {
    fn globals(&mut self) -> Option<ptl_rt::thread::Globals> {
        let n = self.program.globals.len();
        Some(ptl_rt::thread::snapshot(&self.regs[..n], &self.live[..n]))
    }
    fn call_in(
        &mut self,
        runtime: &mut dyn BuiltinContext,
        function: &Value,
        args: &[Value],
    ) -> RtResult<Value> {
        let Value::Func(f) = function else {
            return Err(Fault::wrong_type("callback is not callable"));
        };
        if let Some(v) = ptl_rt::autograd::call_transformed(runtime, function, args, &[], self)? {
            return Ok(v);
        }
        let outcome = match f.kind() {
            FuncKind::User(id) => self.invoke(id, f.captures(), args, &[], runtime)?,
            FuncKind::Builtin(id) => {
                match runtime.call_with(BUILTINS[id as usize].name, args, &[], self)? {
                    CallResult::Value(v) => Outcome::Value(v),
                    CallResult::Exit(c) => Outcome::Exit(c),
                }
            }
        };
        match outcome {
            Outcome::Value(v) => Ok(v),
            Outcome::Exit(c) => {
                self.pending_exit = Some(c);
                Err(Fault::new("I799", "non-local callback exit"))
            }
        }
    }
}
/// Whether a Python-dialect `try` may catch `fault`. Sandbox enforcement (R222 capability,
/// R223-R226 budgets, anything after a budget tripped) and internal faults always unwind.
pub fn catchable(fault: &Fault) -> bool {
    let code = fault.code;
    !(code == ptl_rt::sandbox::CAPABILITY_DENIED
        || ptl_rt::sandbox::is_limit_code(code)
        || code.starts_with('I')
        || ptl_rt::sandbox::tripped().is_some())
}
/// `raise ValueError("bad")` lowers to `fail("ValueError: bad")` (R216): split the class off.
fn fault_class(fault: &Fault) -> (&str, &str) {
    if fault.code != "R216" {
        return ("", &fault.msg);
    }
    let (head, rest) = match fault.msg.split_once(": ") {
        Some((h, r)) => (h, r),
        None => (fault.msg.as_str(), ""),
    };
    let ident = head.chars().next().is_some_and(|c| c.is_ascii_uppercase())
        && head.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && (head.ends_with("Error") || head.ends_with("Exception"));
    if ident { (head, rest) } else { ("", &fault.msg) }
}
/// A `try` filter: comma-separated `*` (any catchable fault), code prefixes (`R201`, `X4`) and
/// `=Class` entries for raised Python exception classes.
fn filter_matches(filter: &str, code: &str, class: &str) -> bool {
    filter.split(',').map(str::trim).any(|item| {
        item == "*" || item.strip_prefix('=').map_or(!item.is_empty() && code.starts_with(item), |c| !class.is_empty() && c == class)
    })
}
fn ascii_repr(value: &Value) -> String {
    let mut out = String::new();
    for c in fmt::repr(value).chars() {
        if c.is_ascii() {
            out.push(c)
        } else if c as u32 <= 255 {
            out.push_str(&format!("\\x{:02x}", c as u32))
        } else if c as u32 <= 65535 {
            out.push_str(&format!("\\u{:04x}", c as u32))
        } else {
            out.push_str(&format!("\\U{:08x}", c as u32))
        }
    }
    out
}

fn tensor_indices(parts: &[Segment], regs: &[Value], base: usize) -> RtResult<Vec<Idx>> {
    let mut out = vec![];
    for p in parts {
        match p {
            Segment::Item(r) => {
                let v = &regs[base + *r as usize];
                out.push(if v.is_none() {
                    Idx::NewAxis
                } else {
                    Idx::At(ops::integer(v)? as isize)
                });
            }
            Segment::Slice(a, b, c) => out.push(Idx::Range {
                start: ops::bound(&regs[base + *a as usize])?.map(|n| n as isize),
                end: ops::bound(&regs[base + *b as usize])?.map(|n| n as isize),
                step: ops::bound(&regs[base + *c as usize])?.unwrap_or(1) as isize,
            }),
            Segment::Ellipsis => out.push(Idx::Ellipsis),
            Segment::Tensor(ps) => out.extend(tensor_indices(ps, regs, base)?),
            _ => return Err(Fault::wrong_type("invalid tensor index")),
        }
    }
    Ok(out)
}
fn get_segment(v: &Value, p: &Segment, regs: &[Value], base: usize) -> RtResult<Value> {
    match p {
        Segment::Item(r) => v.get_item(&regs[base + *r as usize]),
        Segment::Slice(a, b, c) => v.get_slice(
            ops::bound(&regs[base + *a as usize])?,
            ops::bound(&regs[base + *b as usize])?,
            ops::bound(&regs[base + *c as usize])?,
        ),
        Segment::Field(n) => ops::attr(v, n),
        Segment::Tensor(ps) => match v {
            Value::Tensor(t) => t.slice(&tensor_indices(ps, regs, base)?),
            _ => v.get_item(&tuple_index(ps, regs, base)?),
        },
        Segment::Ellipsis => match v {
            Value::Tensor(t) => t.slice(&[Idx::Ellipsis]),
            _ => Err(Fault::wrong_type(
                "multidimensional indexing needs a tensor",
            )),
        },
    }
}
fn update_path(
    v: &mut Value,
    parts: &[Segment],
    value: Option<Value>,
    regs: &[Value],
    base: usize,
) -> RtResult<()> {
    if parts.is_empty() {
        *v = value.ok_or_else(|| Fault::wrong_type("cannot delete a binding"))?;
        return Ok(());
    }
    let p = &parts[0];
    if parts.len() > 1 {
        let mut child = get_segment(v, p, regs, base)?;
        update_path(&mut child, &parts[1..], value, regs, base)?;
        return set_segment(v, p, child, regs, base);
    }
    if let Some(x) = value {
        set_segment(v, p, x, regs, base)
    } else {
        match p {
            Segment::Item(i) => ops::del_index(v, &regs[base + *i as usize]),
            Segment::Slice(a, b, c) => ops::del_slice(
                v,
                &regs[base + *a as usize],
                &regs[base + *b as usize],
                &regs[base + *c as usize],
            ),
            _ => Err(Fault::wrong_type("invalid deletion target")),
        }
    }
}
// Existing elements passed the binding's annotation guard. Validate only new
// elements for these callback-free methods, rather than rescan a growing list.
fn list_method_preserves(guard: &TypeSpec, name: &str, args: &[Value], kwargs: &Keywords) -> bool {
    match guard {
        TypeSpec::Name(n) if matches!(n.as_str(), "Any" | "list") => true,
        TypeSpec::Apply(n, ts) if n == "list" && ts.len() == 1 => {
            let item = &ts[0];
            match name {
                "append" if kwargs.is_empty() && args.len() == 1 => item.matches(&args[0]),
                "insert" if kwargs.is_empty() && args.len() == 2 => item.matches(&args[1]),
                "extend" if kwargs.is_empty() && args.len() == 1 => args[0].iter().is_ok_and(|mut xs| xs.all(|v| item.matches(&v))),
                "pop" | "remove" | "reverse" | "clear" => true,
                _ => false,
            }
        }
        _ => false,
    }
}
fn finite_pop(value: &Value, args: &[Value], kwargs: &Keywords) -> bool {
    let Value::List(xs) = value else { return false; };
    if !kwargs.is_empty() { return false; }
    let index = match args {
        [] => -1,
        [Value::Int(n)] => *n,
        _ => return false,
    };
    xs.get(index).is_ok_and(|v| ops::finite_result(v, std::iter::empty()).is_ok())
}
fn list_write_preserves(guard: &TypeSpec, root: &Value, parts: &[Segment], value: Option<&Value>) -> bool {
    if !matches!(root, Value::List(_)) { return false; }
    let item = match guard {
        TypeSpec::Name(n) if matches!(n.as_str(), "Any" | "list") => None,
        TypeSpec::Apply(n, ts) if n == "list" && ts.len() == 1 => Some(&ts[0]),
        _ => return false,
    };
    match parts {
        [Segment::Item(_)] => value.is_none_or(|v| item.is_none_or(|t| t.matches(v))),
        [Segment::Slice(..)] => value.is_none_or(|v| item.is_none_or(|t| v.iter().is_ok_and(|mut xs| xs.all(|v| t.matches(&v))))),
        _ => false,
    }
}
fn set_segment(v: &mut Value, p: &Segment, x: Value, regs: &[Value], base: usize) -> RtResult<()> {
    match p {
        Segment::Item(i) => v.set_item(regs[base + *i as usize].clone(), x),
        Segment::Field(n) => ops::set_attr(v, n, x),
        Segment::Slice(a, b, c) => {
            if let Value::Tensor(t) = v {
                t.assign_slice(&tensor_indices(std::slice::from_ref(p), regs, base)?, &x)
            } else {
                ops::set_slice(
                    v,
                    &regs[base + *a as usize],
                    &regs[base + *b as usize],
                    &regs[base + *c as usize],
                    &x,
                )
            }
        }
        Segment::Tensor(ps) => {
            if let Value::Tensor(t) = v {
                t.assign_slice(&tensor_indices(ps, regs, base)?, &x)
            } else {
                v.set_item(tuple_index(ps, regs, base)?, x)
            }
        }
        Segment::Ellipsis => {
            if let Value::Tensor(t) = v {
                t.assign_slice(&[Idx::Ellipsis], &x)
            } else {
                Err(Fault::wrong_type(
                    "multidimensional assignment needs a tensor",
                ))
            }
        }
    }
}

fn function_name(name: &str) -> &str {
    name.strip_prefix("fn ")
        .or_else(|| name.strip_prefix("type "))
        .unwrap_or(name)
}

fn tuple_index(parts: &[Segment], regs: &[Value], base: usize) -> RtResult<Value> {
    let mut values = Vec::with_capacity(parts.len());
    for p in parts {
        if let Segment::Item(r) = p {
            values.push(regs[base + *r as usize].clone());
        } else {
            return Err(Fault::wrong_type("invalid index for a non-tensor"));
        }
    }
    Ok(Value::tuple(values))
}

#[inline(always)]
fn is_heap(value: &Value) -> bool {
    match value {
        Value::None | Value::Int(_) | Value::Float(_) | Value::Bool(_) => false,
        Value::Str(s) => !s.is_inline(),
        _ => true,
    }
}

#[inline(always)]
fn clone_val(v: &Value) -> Value {
    match v {
        Value::None => Value::None,
        Value::Int(n) => Value::Int(*n),
        Value::Float(f) => Value::Float(*f),
        Value::Bool(b) => Value::Bool(*b),
        Value::Str(s) if s.is_inline() => Value::Str(s.clone()),
        _ => clone_heap_val(v),
    }
}

#[cold]
#[inline(never)]
fn clone_heap_val(v: &Value) -> Value {
    v.clone()
}

#[inline(always)]
fn store_val(slot: &mut Value, v: Value) {
    if !is_heap(slot) {
        // SAFETY: non-heap values (None/Int/Float/Bool/inline Str) have no Drop side effects.
        unsafe {
            std::ptr::write(slot, v);
        }
    } else {
        drop_and_store(slot, v);
    }
}

#[cold]
#[inline(never)]
fn drop_and_store(slot: &mut Value, v: Value) {
    *slot = v;
}

#[inline(always)]
fn clear_regs(slice: &mut [Value]) {
    for v in slice {
        if is_heap(v) {
            drop_and_store(v, Value::None);
        }
    }
}

/// Fast shape-cached `dict[str-const]` lookup: 1 pointer compare + 1 slice load on hit.
#[inline(always)]
fn lookup_dict_const<'a>(
    m: &'a Dict,
    key: &Str,
    cache: &Adaptive,
    site: usize,
) -> Option<&'a Value> {
    let cached = cache.shape_ptr(site);
    if !cached.is_null() {
        if let Some((shape, vals)) = m.split_parts() {
            if std::rc::Rc::as_ptr(shape) == cached {
                return vals.get(cache.shape_slot(site));
            }
        }
    }
    lookup_dict_const_slow(m, key, cache, site)
}

#[cold]
#[inline(never)]
fn lookup_dict_const_slow<'a>(
    m: &'a Dict,
    key: &Str,
    cache: &Adaptive,
    site: usize,
) -> Option<&'a Value> {
    if let Some((shape, vals)) = m.split_parts() {
        if let Some(slot) = shape.find_str(key) {
            cache.set_shape(site, shape, slot);
            return vals.get(slot);
        }
        return None;
    }
    m.get_str(key)
}

#[inline(always)]
fn compare_fast(op: Compare, x: &Value, y: &Value) -> Option<bool> {
    match (x, y) {
        (Value::Int(a), Value::Int(b)) => ops::int_compare(op, *a, *b),
        (Value::Str(a), Value::Str(b)) => text_compare(op, a, b),
        (Value::Float(a), Value::Float(b)) if !a.is_nan() && !b.is_nan() => {
            scalar_compare(op, a.partial_cmp(b).unwrap())
        }
        _ => None,
    }
}

#[inline(always)]
fn fast_accum_arith(op: Binary, base_v: &Value, rhs_v: &Value) -> Result<Value, ()> {
    use ptl_rt::num::Number;
    match (base_v, rhs_v) {
        (Value::Int(a), Value::Int(b)) => ops::int_binary(op, *a, *b).map(Value::Int).ok_or(()),
        (Value::Float(a), Value::Float(b)) if !a.is_nan() && !b.is_nan() => {
            let r = match op {
                Binary::Add => Number::Float(*a).add(Number::Float(*b)),
                Binary::Sub => Number::Float(*a).sub(Number::Float(*b)),
                Binary::Mul => Number::Float(*a).mul(Number::Float(*b)),
                _ => return Err(()),
            };
            r.map(Number::into_value).map_err(|_| ())
        }
        _ => mixed_number(op, base_v, rhs_v).ok_or(()),
    }
}

fn boundary_fault(v: &Value, expected: &str) -> Fault {
    Fault::new(
        if v.is_none() { "R215" } else { "R206" },
        format!(
            "typed boundary expected {expected}, found {}",
            v.type_name()
        ),
    )
    .with_hint("validate dynamic data before passing it to typed code")
}

#[inline(always)]
fn mixed_pair(x: &Value, y: &Value) -> Option<(f64, f64)> {
    match (x, y) {
        (Value::Int(a), Value::Float(b)) => Some((*a as f64, *b)),
        (Value::Float(a), Value::Int(b)) => Some((*a, *b as f64)),
        (Value::Float(a), Value::Float(b)) => Some((*a, *b)),
        _ => None,
    }
}

/// Builtins whose `Value::Tensor` outputs either preserve existing elements or already enforce
/// exact `!ptl_tensor::nonfinite_allowed()` checking inside `ptl_tensor`, so the VM does not
/// need to re-scan the entire output buffer via `ops::finite_result`.
#[inline]
fn tensor_builtin_checked(name: &str) -> bool {
    let bare = name.strip_prefix("np.").unwrap_or(name);
    matches!(
        bare,
        "arange"
            | "zeros"
            | "ones"
            | "zeros_like"
            | "ones_like"
            | "full"
            | "full_like"
            | "eye"
            | "abs"
            | "relu"
            | "exp"
            | "log"
            | "sqrt"
            | "tanh"
            | "sigmoid"
            | "gelu"
            | "softmax"
            | "log_softmax"
            | "sum"
            | "mean"
            | "max"
            | "min"
            | "argmax"
            | "argmin"
            | "matmul"
            | "dot"
            | "reshape"
            | "transpose"
            | "squeeze"
            | "unsqueeze"
            | "concatenate"
            | "cat"
            | "stack"
            | "vstack"
            | "hstack"
            | "split"
            | "clip"
            | "where"
            | "maximum"
            | "minimum"
            | "layer_norm"
            | "batch_norm"
            | "linear"
            | "conv2d"
            | "attention"
            | "scaled_dot_product_attention"
            | "dropout"
            | "cross_entropy"
            | "mse_loss"
            | "embedding"
            | "adam_step"
            | "sgd_step"
            | "clip_grad_norm"
    )
}

/// True when a tensor method's `Value::Tensor` result is already guaranteed finite (or already
/// checked by `ptl_tensor`), eliminating redundant full-buffer `all_finite()` scans.
#[inline]
fn tensor_method_result_checked(receiver: &Value, name: &str, result: &Value) -> bool {
    let (Value::Tensor(inp), Value::Tensor(out)) = (receiver, result) else {
        return false;
    };
    if name == "astype" {
        return !(inp.raw().dtype() == ptl_tensor::DType::F64
            && out.raw().dtype() == ptl_tensor::DType::F32);
    }
    matches!(
        name,
        "reshape"
            | "view"
            | "transpose"
            | "contiguous"
            | "squeeze"
            | "unsqueeze"
            | "flatten"
            | "slice"
            | "copy"
            | "clone"
            | "abs"
            | "relu"
            | "neg"
            | "exp"
            | "log"
            | "sqrt"
            | "tanh"
            | "sigmoid"
            | "gelu"
            | "softmax"
            | "log_softmax"
            | "sum"
            | "mean"
            | "max"
            | "min"
            | "argmax"
            | "argmin"
            | "matmul"
            | "cat"
            | "stack"
            | "split"
            | "chunk"
            | "clip"
            | "clamp"
            | "triu"
            | "tril"
            | "repeat"
            | "expand"
            | "flip"
            | "roll"
            | "pad"
            | "gather"
            | "index_select"
            | "where"
            | "topk"
            | "sort"
            | "argsort"
    )
}

/// `x op y` for `+ - * /` of an int and a float (either order) as the generic numeric path
/// computes it; `None` for other operands and on a fault (the generic path reports it). A
/// scalar result needs no finite-result check (only tensor results fail it).
#[inline]
fn mixed_number(op: crate::bytecode::Binary, x: &Value, y: &Value) -> Option<Value> {
    use crate::bytecode::Binary::*;
    let (a, b) = match (x, y) {
        (Value::Int(a), Value::Float(b)) => (*a as f64, *b),
        (Value::Float(a), Value::Int(b)) => (*a, *b as f64),
        _ => return None,
    };
    let r = match op {
        Add => a + b,
        Sub => a - b,
        Mul => a * b,
        Div => a / b,
        _ => return None,
    };
    r.is_finite().then_some(Value::Float(r))
}
/// `==`/`!=` on two str values by `Str::eq` (pointer, length and cached hash before the
/// bytes); the orderings by byte order (code-point order, as in Python).
#[inline]
fn text_compare(op: Compare, x: &Str, y: &Str) -> Option<bool> {
    match op {
        Compare::Eq => Some(x == y),
        Compare::Ne => Some(x != y),
        _ => scalar_compare(op, x.as_str().cmp(y.as_str())),
    }
}
#[inline]
fn scalar_compare(op: Compare, ordering: std::cmp::Ordering) -> Option<bool> {
    use std::cmp::Ordering::*;
    Some(match op {
        Compare::Eq => ordering == Equal, Compare::Ne => ordering != Equal,
        Compare::Lt => ordering == Less, Compare::Le => ordering != Greater,
        Compare::Gt => ordering == Greater, Compare::Ge => ordering != Less,
        _ => return None,
    })
}

/// The adaptive code of a function. The program keeps it, so no single run pays for its memory.
#[inline]
fn adaptive_of(proto: &Proto) -> &Adaptive {
    match proto.adaptive.get() {
        Some(a) => a,
        None => ptl_rt::sandbox::outside(|| proto.adaptive.get_or_init(|| Adaptive::new(proto))),
    }
}
