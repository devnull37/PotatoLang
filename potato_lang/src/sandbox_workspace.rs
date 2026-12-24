//! Stateful, transactional sandbox workspaces with copy-on-write snapshots.
//!
//! A [`SandboxWorkspace`] runs one program ("turn") after another and keeps what each
//! successful turn leaves at the top level: variables (scalars, strings, lists, dicts, sets,
//! tuples, records, tensors), functions, record types (`type`, `@dataclass`), imports and the
//! virtual filesystem. A turn that fails (compile error, runtime error, R222-R226, `exit(n)`
//! with `n != 0`) changes nothing: the workspace stays exactly as it was before the turn.
//!
//! ```no_run
//! use potatolang::sandbox::Sandbox;
//!
//! let mut ws = Sandbox::strict_python().with_virtual_text("data.csv", "a\n1\n2\n").workspace();
//! assert!(ws.eval("rows = csv.read_dicts(\"data.csv\")").ok);
//! assert!(ws.eval("def count(xs): return len(xs)").ok);
//! let snap = ws.snapshot(); // O(1): shares every value, file and definition
//! let mut branch = snap.fork(); // an independent workspace
//! assert!(branch.eval("rows.append({\"a\": \"3\"})").ok);
//! assert_eq!(branch.eval("count(rows)").result_json, "3");
//! assert_eq!(ws.eval("count(rows)").result_json, "2"); // untouched
//! ```
//!
//! How a turn runs: the turn's program is checked after a typed prelude that re-declares the
//! state (the inputs, then every kept definition as Yukon text, then one `var name: T` per kept
//! variable, `T` from the type the checker gave it). The variable declarations are checked but
//! not compiled: the VM starts with their global slots already holding the kept values. So the
//! values are never copied or serialized; PotatoLang values are reference counted and copied on
//! the first write, which is what makes snapshots and forks O(1) and isolated, and what keeps
//! the old values intact for a rollback. Each turn gets fresh fuel, wall-time, output and
//! memory budgets under the same policy, capabilities and tools.
//!
//! Limits: a variable that holds a function value (a lambda) is not kept; a variable whose
//! values are records of a type that a later turn redefines is dropped by that turn.

use super::*;
use crate::py_dialect::PyClass;
use crate::yukon::ast::{StmtKind, Target};
use crate::yukon::hir::Ty;
use crate::yukon::resolver::BindingKind;
use ptl_rt::builtins::rng::Philox;
use ptl_rt::FuncKind;
use std::collections::HashSet;

/// One kept top-level variable.
#[derive(Clone)]
struct Var {
    name: String,
    /// Its type as a Yukon annotation.
    ann: String,
    value: Value,
}

/// One kept top-level definition, as checked Yukon text.
#[derive(Clone)]
struct Def {
    name: String,
    record: bool,
    text: String,
}

/// Everything a turn can change. Every part is shared (`Rc`), so a clone is O(1).
#[derive(Clone)]
struct State {
    vfs: Rc<VirtualFs>,
    vars: Rc<Vec<Var>>,
    defs: Rc<Vec<Def>>,
    aliases: Rc<Vec<(String, String)>>,
    imported: Rc<Vec<(String, String)>>,
    classes: Rc<Vec<PyClass>>,
    rng: Philox,
    turns: u64,
    /// What Python turns keep: a whole interpreter state, never changed once it is here (a
    /// turn runs on a copy).
    python: Option<Rc<ptl_py::Session>>,
    /// The variables as the last Python turn left them, for the PotatoLang turns after it.
    seen: Rc<Vec<Var>>,
    /// The dialect of the last successful turn: its side has the newest variables.
    last: Option<Dialect>,
}

/// What every workspace forked from one sandbox shares: inputs, host tools, the initial state.
struct Shared {
    inputs: Vec<(String, String)>,
    input_error: Option<SandboxError>,
    tools: Tools,
    initial: State,
}

/// A stateful, transactional sandbox: each [`SandboxWorkspace::eval`] continues from the state
/// the last successful one left (see the module docs). Not `Send`: values are reference counted.
pub struct SandboxWorkspace {
    shared: Rc<Shared>,
    policy: Rc<SandboxPolicy>,
    state: State,
}

/// The complete state of a workspace at one moment ([`SandboxWorkspace::snapshot`]). Taking,
/// cloning and forking one is O(1): it shares values, files and definitions with the workspace,
/// and the first write on either side copies only what it writes.
#[derive(Clone)]
pub struct WorkspaceSnapshot {
    shared: Rc<Shared>,
    policy: Rc<SandboxPolicy>,
    state: State,
}

impl Sandbox {
    /// A stateful workspace with this sandbox's policy (its dialect is the default for every
    /// turn), virtual files, inputs and host tools. See [`SandboxWorkspace`].
    pub fn workspace(self) -> SandboxWorkspace {
        let initial = State {
            vfs: Rc::new(self.vfs),
            vars: Rc::default(),
            defs: Rc::default(),
            aliases: Rc::default(),
            imported: Rc::default(),
            classes: Rc::default(),
            rng: Philox::new(self.policy.seed),
            turns: 0,
            python: None,
            seen: Rc::default(),
            last: None,
        };
        let shared = Shared { inputs: self.inputs, input_error: self.input_error, tools: self.tools, initial: initial.clone() };
        SandboxWorkspace { shared: Rc::new(shared), policy: Rc::new(self.policy), state: initial }
    }
}

impl SandboxWorkspace {
    /// `Sandbox::new(policy).workspace()`.
    pub fn new(policy: SandboxPolicy) -> Self {
        Sandbox::new(policy).workspace()
    }

    /// Run one turn in the policy's dialect. See [`SandboxWorkspace::eval_with_dialect`].
    pub fn eval(&mut self, code: &str) -> ExecutionReceipt {
        let dialect = self.policy.dialect;
        self.eval_with_dialect(code, dialect)
    }

    /// Run one turn in `dialect`. On success the workspace keeps what the turn left; on any
    /// failure it stays exactly as it was. The receipt is the one [`Sandbox::eval`] gives for
    /// the turn (its own fuel, time, output and memory, tool calls, denials, written files).
    pub fn eval_with_dialect(&mut self, code: &str, dialect: Dialect) -> ExecutionReceipt {
        if stack::inline_ok() {
            return self.turn(code, dialect);
        }
        // Too little stack here: run the turn on a worker thread with a large stack while this
        // thread waits. Only one thread touches the workspace (and its reference counts) at a
        // time, so moving the pointer and the receipt across is sound.
        struct Unsync<T>(T);
        // SAFETY: see above; the owner thread is blocked in `join` while the worker runs.
        unsafe impl<T> Send for Unsync<T> {}
        let me = Unsync(self as *mut SandboxWorkspace);
        // Python values belong to registries of this thread: they move to the worker and come
        // back in every case, also when the worker panics or never starts.
        let mut registry = ptl_py::swap_thread(Default::default());
        let lent = Unsync(&mut registry as *mut ptl_py::ThreadState);
        let deterministic = self.policy.deterministic;
        let receipt = std::thread::scope(|s| {
            let spawned = std::thread::Builder::new().name("potato-sandbox".into()).stack_size(stack::WORKER_BYTES).spawn_scoped(s, move || {
                let (me, lent) = (me, lent);
                // SAFETY: `registry` outlives the scope and only this thread uses it until `join`.
                let slot = unsafe { &mut *lent.0 };
                let own = ptl_py::swap_thread(std::mem::take(slot));
                // SAFETY: `self` is borrowed mutably for the whole scope and used by this thread only.
                let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe { (*me.0).turn(code, dialect) }));
                *slot = ptl_py::swap_thread(own);
                Unsync(r)
            });
            match spawned {
                Ok(h) => h.join().and_then(|r| r.0).unwrap_or_else(|_| {
                    ExecutionReceipt::failed(code, deterministic, SandboxError::new("I799", "the sandbox stopped without a result"))
                }),
                Err(e) => ExecutionReceipt::failed(code, deterministic, SandboxError::new("R221", format!("cannot start the sandbox thread: {e}"))),
            }
        });
        ptl_py::swap_thread(registry);
        receipt
    }

    /// The workspace's state now, in O(1) (see [`WorkspaceSnapshot`]).
    pub fn snapshot(&self) -> WorkspaceSnapshot {
        WorkspaceSnapshot { shared: self.shared.clone(), policy: self.policy.clone(), state: self.state.clone() }
    }

    /// Rewind to `snap` (variables, definitions, imports, files, RNG). The policy stays.
    pub fn restore(&mut self, snap: &WorkspaceSnapshot) {
        self.shared = snap.shared.clone();
        self.state = snap.state.clone();
    }

    /// Back to the state the workspace was made with (only its mounted files and inputs).
    pub fn reset(&mut self) {
        self.state = self.shared.initial.clone();
    }

    /// The names of the kept variables, in declaration order (internal `__` names left out).
    pub fn variables(&self) -> Vec<String> {
        self.state.variables()
    }

    /// The names of the kept functions, record types, classes and (in PotatoLang) imports, in
    /// definition order.
    pub fn definitions(&self) -> Vec<String> {
        if let (Some(Dialect::Python), Some(p)) = (self.state.last, &self.state.python) {
            return p.definitions();
        }
        self.state.defs.iter().filter(|d| !d.name.starts_with("__")).map(|d| d.name.clone()).collect()
    }

    /// The value of a kept variable (shared, O(1)).
    pub fn get(&self, name: &str) -> Option<Value> {
        self.state.get(name)
    }

    /// The virtual filesystem as the last successful turn left it.
    pub fn virtual_fs(&self) -> &VirtualFs {
        &self.state.vfs
    }

    /// The virtual filesystem, to add, replace or remove files between turns (kept like a
    /// turn's writes; snapshots taken before are not affected).
    pub fn virtual_fs_mut(&mut self) -> &mut VirtualFs {
        Rc::make_mut(&mut self.state.vfs)
    }

    /// Successful turns so far (since the last reset).
    pub fn turns(&self) -> u64 {
        self.state.turns
    }

    pub fn policy(&self) -> &SandboxPolicy {
        &self.policy
    }

    /// Change the policy of later turns (this workspace only; snapshots keep theirs).
    pub fn policy_mut(&mut self) -> &mut SandboxPolicy {
        Rc::make_mut(&mut self.policy)
    }

    /// Register a synchronous host tool. Workspaces forked from one sandbox share their tools.
    pub fn register_tool(
        &mut self,
        name: &str,
        handler: impl FnMut(&[Value], &[(String, Value)]) -> Result<Value, String> + 'static,
    ) -> &mut Self {
        self.shared.tools.borrow_mut().insert(name.into(), Box::new(handler));
        self
    }

    /// One turn on this thread.
    fn turn(&mut self, code: &str, dialect: Dialect) -> ExecutionReceipt {
        let mut policy = (*self.policy).clone();
        policy.dialect = dialect;
        let deterministic = policy.deterministic;
        let fail = |e: SandboxError| ExecutionReceipt::failed(code, deterministic, e);
        if let Some(e) = &self.shared.input_error {
            return fail(e.clone());
        }
        if dialect == Dialect::Python {
            return self.python_turn(code, &policy);
        }
        let st = &self.state;
        // a turn that fails changes nothing, so these wait for the commit
        let after_python = st.last == Some(Dialect::Python);
        let kept = if after_python { Rc::new(st.python_vars()) } else { st.vars.clone() };
        let inputs: HashSet<&str> = self.shared.inputs.iter().map(|(n, _)| n.as_str()).collect();

        // What the turn declares at top level replaces the kept thing of that name.
        let declared: HashSet<String> = top_level_names(code);
        // A redefined record (or Python class) replaces its old methods and constructor too.
        let mut declared = declared;
        let records: Vec<String> = st.defs.iter().filter(|d| d.record && declared.contains(&d.name)).map(|d| d.name.clone()).collect();
        for d in st.defs.iter() {
            if records.iter().any(|r| d.name == format!("__init_{r}") || d.name.starts_with(&format!("{r}__"))) {
                declared.insert(d.name.clone());
            }
        }
        let redefined: HashSet<&str> = records.iter().map(String::as_str).collect();

        // The prelude: inputs, kept definitions, then the typed declarations of kept variables.
        let mut prelude: String = self.shared.inputs.iter().map(|(n, v)| format!("let {n} = {v}\n")).collect();
        for d in st.defs.iter().filter(|d| !declared.contains(&d.name)) {
            prelude.push_str(&d.text);
        }
        let first_var = prelude.matches('\n').count() + 1;
        let mut seeded: Vec<&Var> = Vec::new();
        for v in kept.iter() {
            if declared.contains(&v.name) || inputs.contains(v.name.as_str()) || (!redefined.is_empty() && holds_record(&v.value, &redefined, 0)) {
                continue;
            }
            prelude.push_str(&format!("var {}: {} = json.loads(\"0\")\n", v.name, v.ann));
            seeded.push(v);
        }
        let prelude_lines = prelude.matches('\n').count();
        let job = Job {
            source: code.into(),
            prelude,
            prelude_lines,
            inputs: self.shared.inputs.clone(),
            policy: policy.clone(),
            vfs: (*st.vfs).clone(),
            known: None,
            skip: (first_var <= prelude_lines).then_some((first_var, prelude_lines)),
        };
        let (inner, mut local) = match compile_job(&job) {
            Ok(x) => x,
            Err(e) => return fail(e),
        };

        // The global slots of the main module's top-level bindings (the last ones; imported
        // modules come first).
        let res = &local.hir.resolution;
        let main: Vec<usize> = (0..res.bindings.len()).filter(|&i| res.bindings[i].scope == 0).collect();
        let base = local.program.globals.len().saturating_sub(main.len());
        if main.iter().enumerate().any(|(k, &id)| local.program.globals.get(base + k) != Some(&res.bindings[id].name)) {
            return fail(SandboxError::new("I799", "the workspace could not map its variables to the program's globals"));
        }
        let mut io = GlobalIo::default();
        let mut captured: Vec<(String, Ty)> = Vec::new();
        for (k, &id) in main.iter().enumerate() {
            let b = &res.bindings[id];
            let line = b.pos.line as usize;
            if (first_var..=prelude_lines).contains(&line) && b.kind == BindingKind::Var {
                if let Some(v) = seeded.iter().find(|v| v.name == b.name) {
                    io.seed.push((base + k, v.value.clone()));
                }
            }
            // Internal names (`__sandbox_result`, the Python lowering's temporaries) are not kept.
            if matches!(b.kind, BindingKind::Let | BindingKind::Var | BindingKind::Loop) && !b.name.starts_with("__") && !inputs.contains(b.name.as_str()) {
                io.capture.push(base + k);
                captured.push((b.name.clone(), local.hir.bindings[id].clone()));
            }
        }
        // A kept `result` is not this turn's result unless the turn names it.
        if !inner.capture && !mentions(code, "result") {
            local.result_slot = None;
        }

        let (r, mut runtime) = self.run_turn(&policy, &inner.source_sha256, |state, runtime| {
            if let Err(error) = inner.facts.check(&policy.capabilities, inner.offset, inner.map.as_deref()) {
                return Run { error: Some(error), ..Run::failed() };
            }
            run_program(&policy, &inner, &local, state, runtime, None, true, true, Some(&mut io))
        });
        if !r.ok {
            return r;
        }

        // Commit.
        let mut vars: Vec<Var> = Vec::with_capacity(captured.len());
        for ((name, ty), value) in captured.into_iter().zip(std::mem::take(&mut io.out)) {
            let (Some(value), Some(ann)) = (value, annotation(&ty)) else { continue };
            if may_hold_fn(&ty) && holds_user_fn(&value, 0) {
                continue;
            }
            vars.retain(|v| v.name != name);
            vars.push(Var { name, ann, value });
        }
        let mut defs: Vec<Def> = st.defs.iter().filter(|d| !declared.contains(&d.name)).cloned().collect();
        let new_defs = definitions_in(&inner.text, &local.hir.program.body, prelude_lines);
        defs.retain(|d| !new_defs.iter().any(|n| n.name == d.name));
        defs.extend(new_defs);
        let (aliases, imported, classes) = match &inner.map {
            Some(m) => (Rc::new(m.aliases.clone()), Rc::new(m.imported.clone()), Rc::new(m.classes.clone())),
            None => {
                // A Yukon turn that redefines a record drops the Python class of that name.
                let classes: Vec<PyClass> = st.classes.iter().filter(|c| !declared.contains(&c.name)).cloned().collect();
                (st.aliases.clone(), st.imported.clone(), Rc::new(classes))
            }
        };
        let turns = st.turns + 1;
        let mut vfs = std::mem::take(&mut runtime.host.inner.vfs);
        vfs.mark_clean();
        self.state = State {
            vfs: Rc::new(vfs),
            vars: Rc::new(vars),
            defs: Rc::new(defs),
            aliases,
            imported,
            classes,
            rng: runtime.rng.clone(),
            turns,
            python: st.python.clone(),
            seen: if after_python { kept.clone() } else { st.seen.clone() },
            last: Some(Dialect::Yukon),
        };
        r
    }

    /// Run `f` as a fresh sandbox would, from the kept files and RNG, and make its receipt.
    fn run_turn(
        &self,
        policy: &SandboxPolicy,
        source_sha256: &str,
        f: impl FnOnce(&Arc<SandboxState>, &mut Runtime<ObservedHost>) -> Run,
    ) -> (ExecutionReceipt, Runtime<ObservedHost>) {
        let state = SandboxState::new(policy.config());
        let records: Rc<RefCell<Vec<ToolCallRecord>>> = Rc::default();
        let mut vfs = (*self.state.vfs).clone();
        vfs.mark_clean();
        let mut host = SandboxHost::new(&state.config, vfs).with_stdin(&policy.stdin);
        host.tools = Some(inline_tool(self.shared.tools.clone(), policy.suspend_tools.clone(), records.clone(), Rc::new(Cell::new(1))));
        let mut runtime = Runtime::new(ObservedHost { inner: host, view: None }, policy.seed);
        runtime.rng = self.state.rng.clone();
        let run = catch_unwind(AssertUnwindSafe(|| {
            let _guard = rt_sandbox::attach(state.clone());
            f(&state, &mut runtime)
        }));
        let records = std::mem::take(&mut *records.borrow_mut());
        let Ok(run) = run else {
            let mut r = receipt(&state, Outcome::default(), records, source_sha256, policy.deterministic);
            r.ok = false;
            r.exit_code = 70;
            r.error = Some(SandboxError::new("I799", "the sandbox stopped without a result"));
            return (r, runtime);
        };
        let host = &mut runtime.host.inner;
        let written = host.vfs.written();
        let files = written.iter().filter_map(|n| host.vfs.get(n).map(|b| (n.clone(), b.to_vec()))).collect();
        let outcome = Outcome {
            exit_code: run.exit_code,
            result: run.result.and_then(|v| pack(v).ok()),
            result_json: run.result_json,
            stdout: std::mem::take(&mut host.stdout),
            stderr: run.stderr,
            error: run.error,
            elapsed: run.elapsed,
            written,
            files,
            native_calls: run.native_calls,
        };
        (receipt(&state, outcome, records, source_sha256, policy.deterministic), runtime)
    }

    /// One Python turn: on a copy of the kept interpreter state, which replaces it on success.
    fn python_turn(&mut self, code: &str, policy: &SandboxPolicy) -> ExecutionReceipt {
        let st = &self.state;
        let sha = rt_sandbox::sha256_hex(code.as_bytes());
        let mut kept = None;
        let (r, mut runtime) = self.run_turn(policy, &sha, |state, runtime| {
            let copied = match &st.python {
                Some(s) => s.copy(),
                None => {
                    let mut s = ptl_py::Session::new();
                    s.set_seed(policy.seed);
                    Some(s)
                }
            };
            let Some(mut session) = copied else {
                return Run { error: Some(SandboxError::new("R221", "the workspace holds values that are nested too deeply to keep")), ..Run::failed() };
            };
            // the inputs, and what PotatoLang turns changed since the last Python turn
            let mut given = if st.python.is_none() { self.shared.inputs.clone() } else { vec![] };
            if st.last == Some(Dialect::Yukon) {
                // a variable that has the value Python gave it is still the Python object
                let same = |name: &str, l: &str| st.seen.iter().any(|v| v.name == name && literal(&v.value).is_ok_and(|x| x == l));
                given.extend(st.vars.iter().filter_map(|v| literal(&v.value).ok().map(|l| (v.name.clone(), l))).filter(|(n, l)| !same(n, l)));
            }
            if let Err(e) = session.set_inputs(&given, &mut runtime.host) {
                return Run { error: Some(python_syntax_error(&e)), ..Run::failed() };
            }
            rt_sandbox::again();
            state.start_clock();
            let was = ptl_py::allow_jit(policy.jit);
            let done = session.eval(code, &mut runtime.host);
            ptl_py::allow_jit(was);
            let run = match done {
                Ok(o) => python_run(o, state.elapsed()),
                Err(e) => Run { error: Some(python_syntax_error(&e)), ..Run::failed() },
            };
            kept = Some(session);
            run
        });
        if !r.ok {
            return r;
        }
        let mut vfs = std::mem::take(&mut runtime.host.inner.vfs);
        vfs.mark_clean();
        self.state.vfs = Rc::new(vfs);
        self.state.python = kept.map(Rc::new);
        self.state.last = Some(Dialect::Python);
        self.state.turns += 1;
        r
    }
}

impl std::fmt::Debug for SandboxWorkspace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SandboxWorkspace").field("variables", &self.variables()).field("definitions", &self.definitions()).field("turns", &self.state.turns).finish()
    }
}

impl WorkspaceSnapshot {
    /// A new, independent workspace that starts from this snapshot (O(1)). Its turns never
    /// change this snapshot, the workspace it came from, or any other fork. Host tools are
    /// shared with the original workspace.
    pub fn fork(&self) -> SandboxWorkspace {
        SandboxWorkspace { shared: self.shared.clone(), policy: self.policy.clone(), state: self.state.clone() }
    }
    /// The names of the variables in this snapshot.
    pub fn variables(&self) -> Vec<String> {
        self.state.variables()
    }
    /// The value of a variable in this snapshot.
    pub fn get(&self, name: &str) -> Option<Value> {
        self.state.get(name)
    }
    /// The virtual filesystem in this snapshot.
    pub fn virtual_fs(&self) -> &VirtualFs {
        &self.state.vfs
    }
}

impl std::fmt::Debug for WorkspaceSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkspaceSnapshot").field("variables", &self.variables()).field("turns", &self.state.turns).finish()
    }
}

impl State {
    /// The plain data that Python turns left, as variables for a PotatoLang turn.
    fn python_vars(&self) -> Vec<Var> {
        let Some(p) = &self.python else { return vec![] };
        p.variables().into_iter().filter_map(|name| p.get(&name).map(|value| Var { ann: value_annotation(&value), name, value })).collect()
    }
    fn variables(&self) -> Vec<String> {
        if let (Some(Dialect::Python), Some(p)) = (self.last, &self.python) {
            return p.variables();
        }
        self.vars.iter().filter(|v| !v.name.starts_with("__")).map(|v| v.name.clone()).collect()
    }
    fn get(&self, name: &str) -> Option<Value> {
        if let (Some(Dialect::Python), Some(p)) = (self.last, &self.python) {
            return p.get(name);
        }
        self.vars.iter().find(|v| v.name == name).map(|v| v.value.clone())
    }
}

/// The names a Yukon program declares at top level (bindings, functions, records, imports).
fn top_level_names(text: &str) -> HashSet<String> {
    fn target(t: &Target, out: &mut HashSet<String>) {
        match t {
            Target::Name(n, _) => {
                out.insert(n.clone());
            }
            Target::Tuple(ts, _) => ts.iter().for_each(|t| target(t, out)),
        }
    }
    let (program, _) = crate::yukon::parse_program_unverified(text, SANDBOX_FILE);
    let mut out = HashSet::new();
    for s in &program.body {
        match &s.kind {
            StmtKind::Bind { target: t, .. } => target(t, &mut out),
            StmtKind::Fn { name, .. } | StmtKind::Record { name, .. } | StmtKind::Import { name, .. } => {
                out.insert(name.clone());
            }
            _ => {}
        }
    }
    out
}

/// The text of the functions, records and imports a turn defined (after the prelude).
fn definitions_in(text: &str, body: &[crate::yukon::ast::Stmt], prelude_lines: usize) -> Vec<Def> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, s) in body.iter().enumerate() {
        let start = s.pos.line as usize;
        if start <= prelude_lines {
            continue;
        }
        let (name, record) = match &s.kind {
            StmtKind::Fn { name, .. } | StmtKind::Import { name, .. } => (name, false),
            StmtKind::Record { name, .. } => (name, true),
            // The Python lowering's try/except state, which kept functions read: declared
            // again (not kept as a value) in every later turn.
            StmtKind::Bind { target: Target::Name(name, _), .. } if crate::py_dialect::is_lowering_state(name) => (name, false),
            _ => continue,
        };
        // To the line before the next top-level statement (blank lines dropped).
        let next = body.get(i + 1).map_or(lines.len() + 1, |n| n.pos.line as usize);
        let mut end = next.saturating_sub(1).min(lines.len()).max(start);
        while end > start && lines[end - 1].trim().is_empty() {
            end -= 1;
        }
        let mut def = lines[start - 1..end].join("\n");
        def.push('\n');
        out.retain(|d: &Def| d.name != *name);
        out.push(Def { name: name.clone(), record, text: def });
    }
    out
}

/// A Yukon annotation for a kept variable's type (`None`: not kept).
fn annotation(t: &Ty) -> Option<String> {
    Some(match t {
        Ty::Unknown | Ty::Any | Ty::Range => "Any".into(),
        Ty::Int => "int".into(),
        Ty::Float => "float".into(),
        Ty::Bool => "bool".into(),
        Ty::Str => "str".into(),
        Ty::None => "None".into(),
        Ty::List(e) => format!("list[{}]", annotation(e)?),
        Ty::Set(e) => format!("set[{}]", annotation(e)?),
        Ty::Dict(k, v) => format!("dict[{}, {}]", annotation(k)?, annotation(v)?),
        Ty::Tuple(ts) if ts.is_empty() => "tuple".into(),
        Ty::Tuple(ts) => format!("tuple[{}]", ts.iter().map(annotation).collect::<Option<Vec<_>>>()?.join(", ")),
        Ty::TupleOf(_) => "tuple".into(),
        Ty::Optional(t) => match annotation(t)? {
            a if a == "Any" || a == "None" => a,
            a => format!("{a} | None"),
        },
        Ty::Record(n) => n.clone(),
        Ty::Tensor { .. } => "tensor".into(),
        Ty::Function(_) | Ty::Builtin { .. } | Ty::Module(_) | Ty::Dtype | Ty::Type => return None,
    })
}

/// The annotation that fits a plain value.
fn value_annotation(v: &Value) -> String {
    let all = |xs: &mut dyn Iterator<Item = &Value>| {
        let mut kinds: Vec<String> = xs.map(value_annotation).collect();
        kinds.sort();
        kinds.dedup();
        if kinds.len() == 1 { kinds.remove(0) } else { "Any".into() }
    };
    match v {
        Value::Int(_) => "int".into(),
        Value::Float(_) => "float".into(),
        Value::Bool(_) => "bool".into(),
        Value::Str(_) => "str".into(),
        Value::List(xs) => format!("list[{}]", all(&mut xs.iter())),
        Value::Dict(d) => format!("dict[{}, {}]", all(&mut d.iter().map(|(k, _)| k)), all(&mut d.iter().map(|(_, v)| v))),
        Value::Tuple(_) => "tuple".into(),
        _ => "Any".into(),
    }
}

/// Whether a value of this type could hold a function value somewhere inside.
fn may_hold_fn(t: &Ty) -> bool {
    match t {
        Ty::Unknown | Ty::Any | Ty::Record(_) | Ty::Function(_) | Ty::Builtin { .. } => true,
        Ty::List(e) | Ty::Set(e) | Ty::TupleOf(e) | Ty::Optional(e) => may_hold_fn(e),
        Ty::Dict(k, v) => may_hold_fn(k) || may_hold_fn(v),
        Ty::Tuple(ts) => ts.iter().any(may_hold_fn),
        _ => false,
    }
}

/// Values nested deeper than this are treated as unsafe to keep.
const MAX_SCAN_DEPTH: usize = 64;

/// Whether `v` holds a user function value (its code belongs to the turn's program).
fn holds_user_fn(v: &Value, depth: usize) -> bool {
    if depth > MAX_SCAN_DEPTH {
        return true;
    }
    let deeper = |x: &Value| holds_user_fn(x, depth + 1);
    match v {
        Value::Func(f) => matches!(f.kind(), FuncKind::User(_)),
        Value::List(xs) => xs.iter().any(deeper),
        Value::Tuple(xs) => xs.iter().any(deeper),
        Value::Set(xs) => xs.iter().any(deeper),
        Value::Dict(d) => d.iter().any(|(k, x)| deeper(k) || deeper(x)),
        Value::Record(r) => r.values().iter().any(deeper),
        _ => false,
    }
}

/// Whether `v` holds a record of one of the `types`.
fn holds_record(v: &Value, types: &HashSet<&str>, depth: usize) -> bool {
    if depth > MAX_SCAN_DEPTH {
        return true;
    }
    let deeper = |x: &Value| holds_record(x, types, depth + 1);
    match v {
        Value::Record(r) => types.contains(r.type_name()) || r.values().iter().any(deeper),
        Value::List(xs) => xs.iter().any(deeper),
        Value::Tuple(xs) => xs.iter().any(deeper),
        Value::Set(xs) => xs.iter().any(deeper),
        Value::Dict(d) => d.iter().any(|(k, x)| deeper(k) || deeper(x)),
        _ => false,
    }
}

/// Whether `code` contains `word` as a whole identifier.
fn mentions(code: &str, word: &str) -> bool {
    let ident = |c: char| c.is_ascii_alphanumeric() || c == '_';
    code.match_indices(word).any(|(i, _)| {
        !code[..i].chars().next_back().is_some_and(ident) && !code[i + word.len()..].chars().next().is_some_and(ident)
    })
}
