//! Embeddable, deny-by-default sandbox for PotatoLang programs.
//!
//! ```no_run
//! use potatolang::sandbox::{Sandbox, SandboxPolicy, SessionStep};
//! use ptl_rt::Value;
//!
//! let mut sb = Sandbox::new(SandboxPolicy::strict())
//!     .with_virtual_text("data/prices.csv", "item,price\nspud,2\n")
//!     .with_input("ids", Value::list(vec![Value::Int(1), Value::Int(2)]));
//! sb.register_tool("double", |args, _kw| match args.first() {
//!     Some(Value::Int(n)) => Ok(Value::Int(n * 2)),
//!     _ => Err("double needs an int".into()),
//! });
//! let receipt = sb.eval("var total = 0\nfor i in ids\n    total += tool_call(\"double\", i)\nend\ntotal\n");
//! assert!(receipt.ok);
//! assert_eq!(receipt.result_json, "6");
//!
//! // Tools without a handler suspend the session; the host resumes it with the result.
//! let mut session = sb.start_session("let p = tool_call(\"price\", 7)\np * 2\n").unwrap();
//! let SessionStep::Suspended { call_id, tool_name, .. } = session.step() else { panic!() };
//! assert_eq!(tool_name, "price");
//! let SessionStep::Completed(r) = session.resume(Value::Int(21)) else { panic!() };
//! assert_eq!((call_id, r.result_json.as_str()), (1, "42"));
//! ```
//!
//! Programs run through the Yukon checker, the bytecode VM and, when the policy allows, the
//! fuel-metered JIT, with the sandbox installed and the heap metered. [`Sandbox::eval`] runs on
//! the calling thread (a worker thread only when the caller's stack is too small);
//! [`Sandbox::compile`] + [`Sandbox::eval_compiled`] skip parsing and checking on later runs. A
//! session runs on its own worker thread: a host tool call parks it at the exact call;
//! resuming hands the value back and the program continues where it stopped.
//!
//! Faults: R222 capability denied, R223 fuel, R224 memory, R225 wall time (or cancelled),
//! R226 output. Budget faults exit with code 4, the others with 1.

use crate::error::Diag;
use ptl_rt::builtins::{host::Host, json, Runtime};
use ptl_rt::sandbox::{self as rt_sandbox, SandboxConfig, SandboxHost, SandboxState, ToolHandler, VirtualFs};
use ptl_rt::thread::{pack, unpack, Packet};
use ptl_rt::{Fault, Value};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

pub use crate::py_dialect::Dialect;
pub use ptl_rt::sandbox::{Capability, CapabilityPolicy, SandboxLimits};

/// The file name diagnostics use for sandboxed programs.
pub const SANDBOX_FILE: &str = "sandbox.ptl";
const RESULT_NAME: &str = "__sandbox_result";

// ---------------------------------------------------------------------------------------------
// policy

/// What a sandboxed program may do and how much it may use.
#[derive(Clone, Debug, PartialEq)]
pub struct SandboxPolicy {
    /// Ambient authority (all denied by default).
    pub capabilities: CapabilityPolicy,
    /// Hard budgets (fuel, wall time, memory, output).
    pub limits: SandboxLimits,
    /// Fixed RNG seed, virtual clock, virtual `time.sleep`.
    pub deterministic: bool,
    /// RNG seed (used in both modes; deterministic receipts need a fixed one).
    pub seed: u64,
    /// Total virtual seconds `time.sleep` may advance in deterministic mode.
    pub max_virtual_sleep: f64,
    /// Run typed functions natively (fuel-metered Cranelift code). The VM runs everything else.
    pub jit: bool,
    /// Tools that always suspend the session, even when a handler is registered.
    pub suspend_tools: Vec<String>,
    /// Text that `input()`, `read_all()` and `read_lines()` read.
    pub stdin: String,
    /// The surface syntax of submitted programs (Yukon by default; Python 3 with
    /// [`Dialect::Python`]). Both run under exactly the same capabilities and budgets.
    pub dialect: Dialect,
}

impl SandboxPolicy {
    /// Deny every external effect; fuel 1,000,000; memory 32 MiB; timeout 2 s; output 64 KiB;
    /// deterministic; JIT on.
    pub fn strict() -> Self {
        SandboxPolicy {
            capabilities: CapabilityPolicy::deny_all(),
            limits: SandboxLimits {
                fuel: Some(1_000_000),
                wall_time: Some(Duration::from_secs(2)),
                memory_bytes: Some(32 << 20),
                output_bytes: Some(64 << 10),
            },
            deterministic: true,
            seed: 0,
            max_virtual_sleep: 60.0,
            jit: true,
            suspend_tools: Vec::new(),
            stdin: String::new(),
            dialect: Dialect::Yukon,
        }
    }
    /// [`SandboxPolicy::strict`] for programs written in Python 3 syntax.
    pub fn strict_python() -> Self {
        Self::strict().with_dialect(Dialect::Python)
    }
    pub fn with_dialect(mut self, dialect: Dialect) -> Self {
        self.dialect = dialect;
        self
    }
    pub fn with_fuel(mut self, fuel: Option<u64>) -> Self {
        self.limits.fuel = fuel;
        self
    }
    pub fn with_timeout(mut self, wall_time: Option<Duration>) -> Self {
        self.limits.wall_time = wall_time;
        self
    }
    pub fn with_memory(mut self, bytes: Option<usize>) -> Self {
        self.limits.memory_bytes = bytes;
        self
    }
    pub fn with_output(mut self, bytes: Option<usize>) -> Self {
        self.limits.output_bytes = bytes;
        self
    }
    pub fn with_capabilities(mut self, capabilities: CapabilityPolicy) -> Self {
        self.capabilities = capabilities;
        self
    }
    pub fn with_jit(mut self, jit: bool) -> Self {
        self.jit = jit;
        self
    }
    pub fn with_deterministic(mut self, deterministic: bool) -> Self {
        self.deterministic = deterministic;
        self
    }
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }
    pub fn with_stdin(mut self, text: &str) -> Self {
        self.stdin = text.into();
        self
    }
    /// Make `tool` always suspend the session (the host answers it with `resume`).
    pub fn with_suspending_tool(mut self, tool: &str) -> Self {
        self.suspend_tools.push(tool.into());
        self
    }
    fn config(&self) -> SandboxConfig {
        SandboxConfig {
            capabilities: self.capabilities.clone(),
            limits: self.limits.clone(),
            deterministic: self.deterministic,
            max_virtual_sleep: self.max_virtual_sleep,
        }
    }
}

impl Default for SandboxPolicy {
    fn default() -> Self {
        Self::strict()
    }
}

// ---------------------------------------------------------------------------------------------
// receipts

/// Where and why a sandboxed program failed.
#[derive(Clone, Debug, PartialEq)]
pub struct SandboxError {
    /// Stable diagnostic code (`R222`, `R223`, `E107`, ...). `potato explain CODE` explains it.
    pub code: String,
    pub message: String,
    pub hint: Option<String>,
    /// 1-based position in the submitted source (0 when the fault has no source position).
    pub line: usize,
    pub col: usize,
    /// The enclosing symbol (`fn spin`), when known.
    pub symbol: Option<String>,
}

impl SandboxError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        SandboxError { code: code.into(), message: message.into(), hint: None, line: 0, col: 0, symbol: None }
    }
    fn from_diag(d: &Diag, line_offset: usize) -> Self {
        let (line, col) = match &d.at {
            Some(s) if s.line > line_offset => (s.line - line_offset, s.col),
            _ => (0, 0),
        };
        SandboxError { code: d.code.clone(), message: d.msg.clone(), hint: d.hint.clone(), line, col, symbol: d.sym.clone() }
    }
    fn from_fault(f: &Fault) -> Self {
        SandboxError { code: f.code.into(), message: f.msg.clone(), hint: f.hint.clone(), line: 0, col: 0, symbol: None }
    }
    /// True for the capability fault (R222).
    pub fn is_capability_denied(&self) -> bool {
        self.code == rt_sandbox::CAPABILITY_DENIED
    }
    /// True for the budget faults (R223-R226).
    pub fn is_limit(&self) -> bool {
        rt_sandbox::is_limit_code(&self.code)
    }
    fn to_json(&self) -> String {
        format!(
            "{{\"code\":{},\"message\":{},\"hint\":{},\"line\":{},\"col\":{},\"symbol\":{}}}",
            jstr(&self.code),
            jstr(&self.message),
            self.hint.as_deref().map_or("null".into(), jstr),
            self.line,
            self.col,
            self.symbol.as_deref().map_or("null".into(), jstr)
        )
    }
}

impl std::fmt::Display for SandboxError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.line > 0 {
            write!(f, "{}:{}:{} ", SANDBOX_FILE, self.line, self.col)?;
        }
        write!(f, "{} {}", self.code, self.message)?;
        if let Some(h) = &self.hint {
            write!(f, "; hint: {h}")?;
        }
        Ok(())
    }
}

/// One host tool call, hashed so receipts stay small and comparable.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolCallRecord {
    pub call_id: u64,
    pub name: String,
    /// SHA-256 of the JSON array of the arguments (repr for non-JSON values).
    pub args_sha256: String,
    /// SHA-256 of the JSON result, or of the error message when `ok` is false.
    pub result_sha256: String,
    pub ok: bool,
    /// Whether the session suspended for it (no handler, or a suspending tool).
    pub suspended: bool,
}

/// The structured outcome of one sandboxed execution.
#[derive(Clone, Debug, PartialEq)]
pub struct ExecutionReceipt {
    /// No fault and exit code 0.
    pub ok: bool,
    /// 0, `exit(n)`, 1 for a fault, 4 for a budget fault (R223-R226).
    pub exit_code: i32,
    /// The value of the last top-level expression statement, else of a global `result`.
    pub result: Option<Value>,
    /// `result` as JSON (`null` when absent; a JSON string of its repr when not JSON data).
    pub result_json: String,
    pub stdout: String,
    pub error: Option<SandboxError>,
    pub fuel_used: u64,
    pub memory_peak_bytes: usize,
    /// Active execution time (suspended time excluded).
    pub elapsed_ms: f64,
    pub deterministic: bool,
    pub source_sha256: String,
    pub tool_calls: Vec<ToolCallRecord>,
    /// `capability:what` for every denied effect, in order, without repeats.
    pub capabilities_denied: Vec<String>,
    /// Virtual files the program wrote, sorted.
    pub virtual_files_written: Vec<String>,
    /// Contents of the written virtual files (not part of `to_json`).
    pub files: BTreeMap<String, Vec<u8>>,
    /// Calls that ran as fuel-metered native (JIT) code.
    pub native_calls: u64,
}

impl ExecutionReceipt {
    fn failed(source: &str, deterministic: bool, error: SandboxError) -> Self {
        let exit_code = if error.is_limit() { 4 } else { 1 };
        ExecutionReceipt {
            ok: false,
            exit_code,
            result: None,
            result_json: "null".into(),
            stdout: String::new(),
            error: Some(error),
            fuel_used: 0,
            memory_peak_bytes: 0,
            elapsed_ms: 0.0,
            deterministic,
            source_sha256: rt_sandbox::sha256_hex(source.as_bytes()),
            tool_calls: vec![],
            capabilities_denied: vec![],
            virtual_files_written: vec![],
            files: BTreeMap::new(),
            native_calls: 0,
        }
    }

    /// The receipt as one JSON object (schema `ptl.receipt/1`), dependency-free.
    pub fn to_json(&self) -> String {
        let mut o = String::from("{\"schema\":\"ptl.receipt/1\"");
        let mut field = |k: &str, v: String| {
            o.push_str(",\"");
            o.push_str(k);
            o.push_str("\":");
            o.push_str(&v);
        };
        field("ok", self.ok.to_string());
        field("exit_code", self.exit_code.to_string());
        field("result", self.result_json.clone());
        field("stdout", jstr(&self.stdout));
        field("error", self.error.as_ref().map_or("null".into(), SandboxError::to_json));
        field("fuel_used", self.fuel_used.to_string());
        field("memory_peak_bytes", self.memory_peak_bytes.to_string());
        field("elapsed_ms", jnum(self.elapsed_ms));
        field("deterministic", self.deterministic.to_string());
        field("source_sha256", jstr(&self.source_sha256));
        let calls = self
            .tool_calls
            .iter()
            .map(|c| {
                format!(
                    "{{\"call_id\":{},\"name\":{},\"args_sha256\":{},\"result_sha256\":{},\"ok\":{},\"suspended\":{}}}",
                    c.call_id,
                    jstr(&c.name),
                    jstr(&c.args_sha256),
                    jstr(&c.result_sha256),
                    c.ok,
                    c.suspended
                )
            })
            .collect::<Vec<_>>();
        field("tool_calls", format!("[{}]", calls.join(",")));
        field("capabilities_denied", jarr(&self.capabilities_denied));
        field("virtual_files_written", jarr(&self.virtual_files_written));
        field("native_calls", self.native_calls.to_string());
        o.push('}');
        o
    }
}

fn jstr(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn jarr(xs: &[String]) -> String {
    format!("[{}]", xs.iter().map(|s| jstr(s)).collect::<Vec<_>>().join(","))
}

fn jnum(x: f64) -> String {
    if x.is_finite() { format!("{x:.3}") } else { "null".into() }
}

/// JSON for a value (`null` for None; a JSON string of the repr for non-JSON values).
pub fn value_json(v: &Value) -> String {
    json::dumps_default(v).unwrap_or_else(|_| jstr(&ptl_rt::fmt::repr(v)))
}

fn values_sha256(values: &[Value]) -> String {
    let parts = values.iter().map(value_json).collect::<Vec<_>>();
    rt_sandbox::sha256_hex(format!("[{}]", parts.join(",")).as_bytes())
}


// ---------------------------------------------------------------------------------------------
// the sandbox

/// A synchronous host tool: positional arguments, keyword arguments, result or error message.
pub type ToolFn = Box<dyn FnMut(&[Value], &[(String, Value)]) -> Result<Value, String>>;
type Tools = Rc<RefCell<BTreeMap<String, ToolFn>>>;

/// An embeddable PotatoLang sandbox: a policy, virtual files, typed inputs and host tools.
pub struct Sandbox {
    policy: SandboxPolicy,
    vfs: VirtualFs,
    inputs: Vec<(String, String)>,
    input_error: Option<SandboxError>,
    tools: Tools,
}

impl Sandbox {
    pub fn new(policy: SandboxPolicy) -> Self {
        Sandbox { policy, vfs: VirtualFs::new(), inputs: vec![], input_error: None, tools: Rc::default() }
    }
    /// `Sandbox::new(SandboxPolicy::strict())`.
    pub fn strict() -> Self {
        Self::new(SandboxPolicy::strict())
    }
    /// `Sandbox::new(SandboxPolicy::strict_python())`: strict, with Python 3 syntax.
    pub fn strict_python() -> Self {
        Self::new(SandboxPolicy::strict_python())
    }
    pub fn policy(&self) -> &SandboxPolicy {
        &self.policy
    }
    pub fn policy_mut(&mut self) -> &mut SandboxPolicy {
        &mut self.policy
    }
    /// Add a read-write virtual file.
    pub fn with_virtual_file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.vfs.insert(path, bytes.into(), false);
        self
    }
    /// Add a read-write virtual text file.
    pub fn with_virtual_text(self, path: &str, text: &str) -> Self {
        self.with_virtual_file(path, text.as_bytes().to_vec())
    }
    /// Add a read-only virtual file (writes fail with R222).
    pub fn with_read_only_file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.vfs.insert(path, bytes.into(), true);
        self
    }
    /// The virtual filesystem the next execution starts from.
    pub fn virtual_fs(&self) -> &VirtualFs {
        &self.vfs
    }
    /// The virtual filesystem the next execution starts from, to add, replace or remove files
    /// between executions.
    pub fn virtual_fs_mut(&mut self) -> &mut VirtualFs {
        &mut self.vfs
    }
    /// Bind `name` to `value` as a top-level `let` the checker sees with its precise type.
    /// Values must be data: None, bool, int, float, str, list, tuple, dict, set, range.
    pub fn with_input(mut self, name: &str, value: Value) -> Self {
        self.set_input(name, value);
        self
    }
    /// [`Sandbox::with_input`] on an existing sandbox (replaces an earlier input of that name).
    pub fn set_input(&mut self, name: &str, value: Value) -> &mut Self {
        let valid = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        match literal(&value) {
            _ if !valid => {
                self.input_error.get_or_insert(SandboxError::new("R206", format!("input name `{name}` is not an identifier")));
            }
            Ok(text) => {
                self.inputs.retain(|(n, _)| n != name);
                self.inputs.push((name.into(), text));
            }
            Err(e) => {
                self.input_error.get_or_insert(SandboxError::new("R206", format!("input `{name}`: {e}")));
            }
        }
        self
    }
    /// Register a synchronous host tool. Scripts call it with `tool_call("name", args...)`.
    pub fn register_tool(
        &mut self,
        name: &str,
        handler: impl FnMut(&[Value], &[(String, Value)]) -> Result<Value, String> + 'static,
    ) -> &mut Self {
        self.tools.borrow_mut().insert(name.into(), Box::new(handler));
        self
    }
    /// Builder form of [`Sandbox::register_tool`].
    pub fn with_tool(
        mut self,
        name: &str,
        handler: impl FnMut(&[Value], &[(String, Value)]) -> Result<Value, String> + 'static,
    ) -> Self {
        self.register_tool(name, handler);
        self
    }

    /// Check, compile and run `source` to completion. Tool calls without a handler fail with
    /// R222 (use [`Sandbox::start_session`] to answer them asynchronously).
    ///
    /// The program runs on the calling thread, on a large per-thread sandbox stack (no thread
    /// is started), where the platform supports it; elsewhere on a worker thread with the same
    /// stack size. Both give the same receipt.
    pub fn eval(&mut self, source: &str) -> ExecutionReceipt {
        match stack::run(|| match self.compile_parts(source) {
            Ok((compiled, local)) => self.run_inline(&compiled, &local),
            Err(r) => r,
        }) {
            Some(r) => r,
            None => self.eval_on_worker(source),
        }
    }

    /// Parse, check and compile `source` once for this sandbox's dialect and inputs. Run it
    /// any number of times with [`Sandbox::eval_compiled`], on this or any other sandbox and
    /// thread: every run gets a fresh VM, heap, host and budget under the running sandbox's
    /// policy. A program that does not compile gives its receipt as `Err`.
    pub fn compile(&self, source: &str) -> Result<CompiledProgram, ExecutionReceipt> {
        // The parser and checker recurse: give them the sandbox stack too.
        let (inner, local) = stack::run(|| self.compile_parts(source)).unwrap_or_else(|| self.compile_parts(source))?;
        cache::insert(inner.id, Rc::new(local));
        Ok(CompiledProgram { inner })
    }

    /// Run a program from [`Sandbox::compile`] to completion under this sandbox's policy,
    /// virtual files, inputs and tools. The receipt is the one [`Sandbox::eval`] gives for the
    /// same source. A program compiled for other inputs (by name or type), another dialect, or
    /// against other imported virtual files is compiled again first.
    pub fn eval_compiled(&mut self, program: &CompiledProgram) -> ExecutionReceipt {
        let inner = &program.inner;
        if !self.compatible(inner) {
            return self.eval(&inner.source);
        }
        let run = stack::run(|| {
            let local = match cache::get(inner.id) {
                Some(l) => l,
                None => match rebuild(inner) {
                    Ok(l) => {
                        let l = Rc::new(l);
                        cache::insert(inner.id, l.clone());
                        l
                    }
                    Err(e) => return ExecutionReceipt::failed(&inner.source, self.policy.deterministic, e),
                },
            };
            self.run_inline(inner, &local)
        });
        match run {
            Some(r) => r,
            None => self.eval_on_worker(&inner.source),
        }
    }

    /// The old (and fallback) path: compile and run on a worker thread with a large stack.
    fn eval_on_worker(&mut self, source: &str) -> ExecutionReceipt {
        let mut session = match self.start_session(source) {
            Ok(s) => s,
            Err(r) => return r,
        };
        session.answer_unknown = true;
        match session.step() {
            SessionStep::Completed(r) => r,
            SessionStep::Suspended { .. } => unreachable!("eval answers every tool call"),
        }
    }

    /// Whether [`Sandbox::eval_compiled`] runs `program` as compiled (same dialect, inputs and
    /// imported virtual files), without compiling it again first.
    pub fn runs_compiled(&self, program: &CompiledProgram) -> bool {
        self.compatible(&program.inner)
    }

    fn compatible(&self, c: &CompiledInner) -> bool {
        self.input_error.is_none()
            && c.dialect == self.policy.dialect
            && c.inputs == self.inputs
            && !c.real_imports
            && c.imports.iter().all(|(path, bytes)| self.vfs.get(path) == Some(bytes.as_slice()))
    }

    fn job(&self, source: &str) -> Job {
        Job {
            source: source.into(),
            prelude_lines: self.inputs.len(),
            prelude: self.inputs.iter().map(|(n, v)| format!("let {n} = {v}\n")).collect(),
            inputs: self.inputs.clone(),
            policy: self.policy.clone(),
            vfs: self.vfs.clone(),
        }
    }

    /// Check and compile `source` on this thread.
    fn compile_parts(&self, source: &str) -> Result<(Arc<CompiledInner>, Local), ExecutionReceipt> {
        let fail = |e: SandboxError| ExecutionReceipt::failed(source, self.policy.deterministic, e);
        if let Some(e) = &self.input_error {
            return Err(fail(e.clone()));
        }
        compile_job(&self.job(source)).map_err(fail)
    }

    /// Run a compiled program on this thread with the sandbox installed around it.
    fn run_inline(&mut self, c: &Arc<CompiledInner>, local: &Local) -> ExecutionReceipt {
        let state = SandboxState::new(self.policy.config());
        let records: Rc<RefCell<Vec<ToolCallRecord>>> = Rc::default();
        let run = catch_unwind(AssertUnwindSafe(|| {
            let _guard = rt_sandbox::attach(state.clone());
            if let Err(error) = c.facts.check(&self.policy.capabilities, c.offset, c.map.as_deref()) {
                return Outcome { exit_code: 1, error: Some(error), ..Default::default() };
            }
            let tool = inline_tool(self.tools.clone(), self.policy.suspend_tools.clone(), records.clone());
            execute(&self.policy, &self.vfs, c, local, &state, tool, None)
        }));
        let records = std::mem::take(&mut *records.borrow_mut());
        match run {
            Ok(outcome) => receipt(&state, outcome, records, &c.source_sha256, self.policy.deterministic),
            Err(_) => {
                let mut r = receipt(&state, Outcome::default(), records, &c.source_sha256, self.policy.deterministic);
                r.ok = false;
                r.exit_code = 70;
                r.error = Some(SandboxError::new("I799", "the sandbox stopped without a result"));
                r
            }
        }
    }

    /// Check and compile `source` on a new worker thread; the program starts at the first
    /// [`SandboxSession::step`]. A program that does not compile gives its receipt as `Err`.
    pub fn start_session(&mut self, source: &str) -> Result<SandboxSession, ExecutionReceipt> {
        let deterministic = self.policy.deterministic;
        if let Some(e) = &self.input_error {
            return Err(ExecutionReceipt::failed(source, deterministic, e.clone()));
        }
        let job = self.job(source);
        let state = SandboxState::new(self.policy.config());
        let (event_tx, event_rx) = channel::<Event>();
        let (command_tx, command_rx) = channel::<Command>();
        let worker_state = state.clone();
        let spawned = std::thread::Builder::new()
            .name("potato-sandbox".into())
            .stack_size(stack::WORKER_BYTES)
            .spawn(move || worker(job, worker_state, event_tx, command_rx));
        if let Err(e) = spawned {
            return Err(ExecutionReceipt::failed(source, deterministic, SandboxError::new("R221", format!("cannot start the sandbox thread: {e}"))));
        }
        let mut session = SandboxSession {
            events: event_rx,
            commands: command_tx,
            state,
            tools: self.tools.clone(),
            suspend: self.policy.suspend_tools.iter().cloned().collect(),
            records: vec![],
            pending: None,
            done: None,
            started: false,
            answer_unknown: false,
            next_id: 1,
            source_sha256: rt_sandbox::sha256_hex(source.as_bytes()),
            deterministic,
            stdout_so_far: String::new(),
        };
        match session.events.recv() {
            Ok(Event::Ready) => Ok(session),
            Ok(Event::Done(outcome)) => Err(session.finish(*outcome)),
            Ok(Event::Tool { .. }) | Err(_) => Err(ExecutionReceipt::failed(
                source,
                deterministic,
                SandboxError::new("I799", "the sandbox worker stopped before the program started"),
            )),
        }
    }
}

/// The tool handler of an inline run: answers every call right here, as `eval` always did
/// (a registered handler, or R222 for unknown and suspending tools).
fn inline_tool(tools: Tools, suspend: Vec<String>, records: Rc<RefCell<Vec<ToolCallRecord>>>) -> ToolHandler {
    let next_id = Cell::new(1u64);
    Box::new(move |name, args, kwargs| {
        if !kwargs.is_empty() {
            return Err(Fault::wrong_type("tool_call takes positional arguments only"));
        }
        let args = args
            .iter()
            .cloned()
            .map(|v| pack(v).map(unpack))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|f| Fault::new("R221", format!("tool `{name}`: {}", f.msg)).with_hint("pass plain data (numbers, text, lists, dicts) to host tools"))?;
        let call_id = next_id.get();
        next_id.set(call_id + 1);
        // The host's own work is neither metered nor sandboxed.
        let (args_sha256, reply) = rt_sandbox::outside(|| {
            let args_sha256 = values_sha256(&args);
            let mut tools = tools.borrow_mut();
            let reply = match tools.get_mut(name) {
                Some(f) if !suspend.iter().any(|s| s == name) => f(&args, &[]).map_err(|m| ("R218", m)),
                _ => Err((rt_sandbox::CAPABILITY_DENIED, format!("capability denied: no host tool `{name}` is registered"))),
            };
            (args_sha256, reply)
        });
        let (ok, result_sha256) = match &reply {
            Ok(v) => (true, rt_sandbox::sha256_hex(value_json(v).as_bytes())),
            Err((_, m)) => (false, rt_sandbox::sha256_hex(m.as_bytes())),
        };
        records.borrow_mut().push(ToolCallRecord { call_id, name: name.into(), args_sha256, result_sha256, ok, suspended: false });
        match reply {
            Ok(v) => pack(v)
                .map(unpack)
                .map_err(|f| Fault::new("R221", format!("tool `{name}` returned a value that cannot enter the sandbox: {}", f.msg))),
            Err(("R218", m)) => Err(Fault::new("R218", format!("tool `{name}` failed: {m}"))),
            Err((code, msg)) => Err(Fault::new(code, msg)),
        }
    })
}

/// The receipt of a finished execution.
fn receipt(state: &SandboxState, o: Outcome, tool_calls: Vec<ToolCallRecord>, source_sha256: &str, deterministic: bool) -> ExecutionReceipt {
    let u = state.usage();
    let result = o.result.map(unpack);
    let result_json = result.as_ref().map_or("null".into(), value_json);
    let error = o.error;
    let exit_code = match &error {
        Some(e) if e.is_limit() => 4,
        Some(_) => 1,
        None => o.exit_code,
    };
    ExecutionReceipt {
        ok: error.is_none() && exit_code == 0,
        exit_code,
        result,
        result_json,
        stdout: o.stdout,
        error,
        fuel_used: u.fuel_used,
        memory_peak_bytes: u.memory_peak_bytes,
        elapsed_ms: o.elapsed.as_secs_f64() * 1000.0,
        deterministic,
        source_sha256: source_sha256.into(),
        tool_calls,
        capabilities_denied: u.capabilities_denied,
        virtual_files_written: o.written,
        files: o.files,
        native_calls: o.native_calls,
    }
}

// ---------------------------------------------------------------------------------------------
// compiled programs

/// A program parsed, type-checked and compiled to bytecode once (see [`Sandbox::compile`]).
///
/// Cheap to clone (`Arc`), `Send` and `Sync`: share one across threads and sandboxes. The
/// checked program is thread-independent text plus facts; each thread keeps its own bytecode
/// (and JIT code) for it in a small cache, built on that thread's first run.
#[derive(Clone)]
pub struct CompiledProgram {
    inner: Arc<CompiledInner>,
}

impl CompiledProgram {
    /// SHA-256 of the submitted source (as in every receipt).
    pub fn source_sha256(&self) -> &str {
        &self.inner.source_sha256
    }
    /// The submitted source.
    pub fn source(&self) -> &str {
        &self.inner.source
    }
    pub fn dialect(&self) -> Dialect {
        self.inner.dialect
    }
}

impl std::fmt::Debug for CompiledProgram {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompiledProgram").field("dialect", &self.inner.dialect).field("source_sha256", &self.inner.source_sha256).finish()
    }
}

struct CompiledInner {
    id: u64,
    source: String,
    source_sha256: String,
    dialect: Dialect,
    /// The inputs (name, literal) the program was checked with.
    inputs: Vec<(String, String)>,
    /// The checked Yukon text: input prelude + program (last expression captured).
    text: String,
    offset: usize,
    capture: bool,
    map: Option<Arc<crate::py_dialect::Lowering>>,
    /// Virtual files the program imports, as they were when it was checked.
    imports: Vec<(String, Vec<u8>)>,
    /// It imports host files (filesystem capability): always check again.
    real_imports: bool,
    facts: StaticFacts,
}

impl Drop for CompiledInner {
    fn drop(&mut self) {
        cache::remove(self.id);
    }
}

/// What a thread needs to run a compiled program: the typed HIR, its bytecode and (once a
/// run asks for it) its JIT tier.
struct Local {
    // Declared first so it drops before the program and HIR it borrows.
    #[cfg(feature = "jit")]
    tier: RefCell<Option<crate::jit::tier::Tiered<'static>>>,
    program: Box<ptl_vm::Program>,
    #[cfg_attr(not(feature = "jit"), allow(dead_code))]
    hir: Box<crate::yukon::hir::Hir>,
}

impl Local {
    fn new(hir: crate::yukon::hir::Hir, program: ptl_vm::Program) -> Self {
        Local {
            #[cfg(feature = "jit")]
            tier: RefCell::new(None),
            program: Box::new(program),
            hir: Box::new(hir),
        }
    }
}

/// Check and compile the stored text again on this thread (no repair rounds).
fn rebuild(c: &CompiledInner) -> Result<Local, SandboxError> {
    let imports = &c.imports;
    let mut loader = |p: &std::path::Path| -> Result<String, String> {
        let path = rt_sandbox::normalize_path(&p.to_string_lossy());
        match imports.iter().find(|(n, _)| *n == path) {
            Some((_, b)) => String::from_utf8(b.clone()).map_err(|_| format!("{path} is not UTF-8")),
            None => Err(format!("R222 capability denied: import of {path} (not in the virtual filesystem)")),
        }
    };
    let checked = crate::yukon::check_typed_fast(&c.text, SANDBOX_FILE, &mut loader);
    if let Some(d) = checked.diags.iter().find(|d| d.is_error()) {
        return Err(sandbox_error(d, c.offset, c.map.as_deref()));
    }
    let program = crate::vm::yukon::compile_hir(&checked.hir, &c.text, SANDBOX_FILE).map_err(|d| sandbox_error(&d, c.offset, c.map.as_deref()))?;
    Ok(Local::new(checked.hir, program))
}

/// Per-thread bytecode of recently run compiled programs (bytecode holds `Rc`s, so each
/// thread builds its own). Small and most-recent-first; a dropped program leaves the cache
/// of the thread that drops it.
mod cache {
    use super::Local;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU64, Ordering};

    // As large as the `potato code-mode` compiled cache, so its hits never rebuild bytecode.
    const CAPACITY: usize = 64;

    thread_local! {
        static LOCALS: RefCell<Vec<(u64, Rc<Local>)>> = const { RefCell::new(Vec::new()) };
    }

    pub(super) fn next_id() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }
    pub(super) fn get(id: u64) -> Option<Rc<Local>> {
        LOCALS.with(|c| {
            let mut c = c.borrow_mut();
            let i = c.iter().position(|(k, _)| *k == id)?;
            let e = c.remove(i);
            let l = e.1.clone();
            c.insert(0, e);
            Some(l)
        })
    }
    pub(super) fn insert(id: u64, local: Rc<Local>) {
        let evicted = LOCALS.with(|c| {
            let mut c = c.borrow_mut();
            c.retain(|(k, _)| *k != id);
            c.insert(0, (id, local));
            if c.len() > CAPACITY { c.pop() } else { None }
        });
        drop(evicted);
    }
    pub(super) fn remove(id: u64) {
        let removed = LOCALS.try_with(|c| c.try_borrow_mut().ok().and_then(|mut c| {
            let i = c.iter().position(|(k, _)| *k == id)?;
            Some(c.remove(i))
        }));
        drop(removed);
    }
}

/// Effects a program declares rather than calls, found once at compile time and checked
/// against the policy of every run: `extern` FFI and `os.environ`.
#[derive(Default)]
struct StaticFacts {
    /// (position, symbol) of the first `extern` declaration.
    extern_fn: Option<(crate::yukon::ast::Pos, String)>,
    /// The first use of `os.environ`.
    environ: Option<crate::yukon::ast::Pos>,
}

impl StaticFacts {
    fn of(checked: &crate::yukon::TypedProgram) -> Self {
        let extern_fn = checked.hir.program.body.iter().find_map(|s| crate::ffi::declared(s).map(|sig| (s.pos, sig.symbol.to_string())));
        let mut names: Vec<_> = checked.hir.resolution.builtins.iter().filter(|(_, n)| **n == "os.environ").map(|(p, _)| *p).collect();
        names.sort_by_key(|p| (p.line, p.col));
        StaticFacts { extern_fn, environ: names.first().copied() }
    }

    fn check(&self, policy: &CapabilityPolicy, offset: usize, map: Option<&crate::py_dialect::Lowering>) -> Result<(), SandboxError> {
        let at = |pos: crate::yukon::ast::Pos, f: Fault| {
            let mut e = SandboxError::from_fault(&f);
            e.line = (pos.line as usize).saturating_sub(offset);
            e.col = pos.col as usize;
            if let (Some(m), true) = (map, e.line > 0) {
                (e.line, e.col) = m.python_pos(e.line, e.col);
            }
            e
        };
        if !policy.native {
            if let Some((pos, symbol)) = &self.extern_fn {
                return Err(at(*pos, rt_sandbox::deny(Capability::Native, &format!("extern fn {symbol}"))));
            }
        }
        if !policy.env {
            if let Some(pos) = self.environ {
                return Err(at(pos, rt_sandbox::deny(Capability::Env, "os.environ")));
            }
        }
        Ok(())
    }
}

/// The stack sandboxed programs run on. Deep recursion (VM re-entry through builtins, JIT
/// frames, nested data walked by `repr`, `==` or JSON) must never overflow the host's stack, so
/// every program runs on a 256 MiB stack, as the worker threads always did. On x86-64 Linux
/// the calling thread switches to its own reserved stack (mapped once per thread, committed
/// only as it is touched) for the run and back: no thread is started. Elsewhere `run` returns
/// `None` and the caller uses a worker thread.
mod stack {
    /// The stack of worker threads and of the per-thread sandbox stack.
    pub(super) const WORKER_BYTES: usize = 256 << 20;

    /// Run `f` on this thread's sandbox stack (directly when already on it).
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    pub(super) fn run<R>(f: impl FnOnce() -> R) -> Option<R> {
        use std::cell::{Cell, RefCell};
        use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
        thread_local! {
            static STACK: RefCell<Option<Stack>> = const { RefCell::new(None) };
            static ON_STACK: Cell<bool> = const { Cell::new(false) };
        }
        if ON_STACK.with(Cell::get) {
            return Some(f());
        }
        let top = STACK.with(|s| {
            let mut s = s.borrow_mut();
            if s.is_none() {
                *s = Stack::map(WORKER_BYTES);
            }
            s.as_ref().map(Stack::top)
        })?;
        struct Leave;
        impl Drop for Leave {
            fn drop(&mut self) {
                ON_STACK.with(|c| c.set(false));
            }
        }
        ON_STACK.with(|c| c.set(true));
        let _leave = Leave;
        let mut f = Some(f);
        let mut out = None;
        // Panics are caught on the sandbox stack and resumed here: nothing unwinds across the
        // switch.
        let mut call = || out = Some(catch_unwind(AssertUnwindSafe(|| (f.take().expect("called once"))())));
        let mut dyn_call: &mut dyn FnMut() = &mut call;
        // SAFETY: `top` is the 16-byte aligned end of a live mapping owned by this thread (it
        // outlives the call), and the trampoline never unwinds.
        unsafe { switch(top, &mut dyn_call) };
        match out.expect("the sandbox stack ran the closure") {
            Ok(r) => Some(r),
            Err(panic) => resume_unwind(panic),
        }
    }

    #[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
    pub(super) fn run<R>(_: impl FnOnce() -> R) -> Option<R> {
        None
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    unsafe extern "C" fn trampoline(data: *mut u8) {
        // SAFETY: `switch` passes a pointer to a live `&mut dyn FnMut()`.
        let f = unsafe { &mut *(data as *mut &mut dyn FnMut()) };
        f();
    }

    /// Call `*f` with the stack pointer at `top`, then return to the current stack.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    unsafe fn switch(top: usize, f: &mut &mut dyn FnMut()) {
        // SAFETY (caller): `top` is valid, aligned stack memory. The old stack pointer is saved
        // on the new stack; the call is made with a 16-byte aligned stack (SysV ABI).
        unsafe {
            std::arch::asm!(
                "mov rax, rsp",
                "mov rsp, rsi",
                "push rax",
                "sub rsp, 8",
                "call {tramp}",
                "add rsp, 8",
                "pop rsp",
                tramp = sym trampoline,
                in("rdi") f as *mut &mut dyn FnMut() as *mut u8,
                in("rsi") top,
                clobber_abi("C"),
            );
        }
    }

    /// A reserved stack with a guard region at its low end.
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    struct Stack {
        base: usize,
        len: usize,
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    mod sys {
        use std::ffi::c_void;
        extern "C" {
            pub fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut c_void;
            pub fn mprotect(addr: *mut c_void, len: usize, prot: i32) -> i32;
            pub fn munmap(addr: *mut c_void, len: usize) -> i32;
        }
        pub const PROT_NONE: i32 = 0;
        pub const PROT_READ_WRITE: i32 = 1 | 2;
        pub const MAP_PRIVATE_ANON_NORESERVE_STACK: i32 = 0x02 | 0x20 | 0x4000 | 0x20000;
        pub const GUARD: usize = 1 << 20;
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    impl Stack {
        fn map(len: usize) -> Option<Stack> {
            use sys::*;
            // SAFETY: a fresh anonymous mapping; the guard region is inside it.
            unsafe {
                let p = mmap(std::ptr::null_mut(), len, PROT_READ_WRITE, MAP_PRIVATE_ANON_NORESERVE_STACK, -1, 0);
                if p as isize == -1 || p.is_null() {
                    return None;
                }
                if mprotect(p, GUARD, PROT_NONE) != 0 {
                    munmap(p, len);
                    return None;
                }
                Some(Stack { base: p as usize, len })
            }
        }
        fn top(&self) -> usize {
            (self.base + self.len) & !15
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    impl Drop for Stack {
        fn drop(&mut self) {
            // SAFETY: the mapping is ours and nothing runs on it (the thread is exiting).
            unsafe { sys::munmap(self.base as *mut std::ffi::c_void, self.len) };
        }
    }
}

// ---------------------------------------------------------------------------------------------
// sessions

/// What a session did since the last call.
pub enum SessionStep {
    /// The program called a tool the host must answer with `resume` or `resume_error`.
    Suspended { call_id: u64, tool_name: String, args: Vec<Value>, receipt_so_far: ExecutionReceipt },
    /// The program finished (or faulted). Later steps return the same receipt.
    Completed(ExecutionReceipt),
}

/// A program paused between steps. It runs only inside `step`/`resume` calls.
pub struct SandboxSession {
    events: Receiver<Event>,
    commands: Sender<Command>,
    state: Arc<SandboxState>,
    tools: Tools,
    suspend: BTreeSet<String>,
    records: Vec<ToolCallRecord>,
    pending: Option<(u64, String, String)>,
    done: Option<ExecutionReceipt>,
    started: bool,
    answer_unknown: bool,
    next_id: u64,
    source_sha256: String,
    deterministic: bool,
    stdout_so_far: String,
}

impl SandboxSession {
    /// Start (or continue) the program until it completes or suspends at a tool call.
    pub fn step(&mut self) -> SessionStep {
        if let Some(r) = &self.done {
            return SessionStep::Completed(r.clone());
        }
        if self.pending.is_some() {
            return self.resume_error("the host stepped a suspended session without answering its tool call");
        }
        if !self.started {
            self.started = true;
            if self.commands.send(Command::Start).is_err() {
                return self.lost();
            }
        }
        self.drive()
    }
    /// Answer the suspended tool call with `value` and continue.
    pub fn resume(&mut self, value: Value) -> SessionStep {
        self.answer(Ok(value), true)
    }
    /// Fail the suspended tool call (R218 in the program) and continue.
    pub fn resume_error(&mut self, msg: &str) -> SessionStep {
        self.answer(Err(("R218", msg.to_string())), true)
    }
    /// The call waiting for an answer: `(call_id, tool_name)`.
    pub fn pending_call(&self) -> Option<(u64, &str)> {
        self.pending.as_ref().map(|(id, name, _)| (*id, name.as_str()))
    }
    /// Stop the program (R225 "cancelled") and return its receipt.
    pub fn cancel(mut self) -> ExecutionReceipt {
        self.state.cancel();
        if !self.started {
            self.started = true;
            let _ = self.commands.send(Command::Start);
        }
        if self.pending.is_some() {
            if let SessionStep::Completed(r) = self.answer(Err(("R225", "cancelled by the host".into())), true) {
                return r;
            }
        }
        match self.drive() {
            SessionStep::Completed(r) => r,
            SessionStep::Suspended { .. } => self.lost_receipt(),
        }
    }

    fn answer(&mut self, reply: Result<Value, (&'static str, String)>, suspended: bool) -> SessionStep {
        if self.pending.is_none() {
            if let Some(r) = &self.done {
                return SessionStep::Completed(r.clone());
            }
            return self.step();
        }
        if !self.reply(reply, suspended) {
            return self.lost();
        }
        self.drive()
    }

    /// Record the answer to the pending call and hand it to the worker.
    fn reply(&mut self, reply: Result<Value, (&'static str, String)>, suspended: bool) -> bool {
        let Some((call_id, name, args_sha256)) = self.pending.take() else { return true };
        let (ok, result_sha256) = match &reply {
            Ok(v) => (true, rt_sandbox::sha256_hex(value_json(v).as_bytes())),
            Err((_, m)) => (false, rt_sandbox::sha256_hex(m.as_bytes())),
        };
        self.records.push(ToolCallRecord { call_id, name: name.clone(), args_sha256, result_sha256, ok, suspended });
        let packed = match reply {
            Ok(v) => pack(v).map_err(|f| ("R221", format!("tool `{name}` returned a value that cannot enter the sandbox: {}", f.msg))),
            Err(("R218", m)) => Err(("R218", format!("tool `{name}` failed: {m}"))),
            Err(e) => Err(e),
        };
        self.commands.send(Command::Reply(packed)).is_ok()
    }

    /// Run until the program completes or needs the host. Synchronous tools are answered here,
    /// in a loop (a script may call thousands of them).
    fn drive(&mut self) -> SessionStep {
        loop {
            let event = match self.events.recv() {
                Ok(e) => e,
                Err(_) => return self.lost(),
            };
            match event {
                Event::Ready => continue,
                Event::Done(outcome) => {
                    let r = self.finish(*outcome);
                    return SessionStep::Completed(r);
                }
                Event::Tool { name, args, stdout } => {
                    let call_id = self.next_id;
                    self.next_id += 1;
                    self.stdout_so_far = stdout;
                    let args: Vec<Value> = args.into_iter().map(unpack).collect();
                    let args_sha256 = values_sha256(&args);
                    self.pending = Some((call_id, name.clone(), args_sha256));
                    let has_handler = self.tools.borrow().contains_key(&name);
                    let reply = if has_handler && !self.suspend.contains(&name) {
                        let r = {
                            let mut tools = self.tools.borrow_mut();
                            let f = tools.get_mut(&name).unwrap();
                            f(&args, &[])
                        };
                        r.map_err(|m| ("R218", m))
                    } else if self.answer_unknown {
                        Err((rt_sandbox::CAPABILITY_DENIED, format!("capability denied: no host tool `{name}` is registered")))
                    } else {
                        return SessionStep::Suspended { call_id, tool_name: name, args, receipt_so_far: self.so_far() };
                    };
                    if !self.reply(reply, false) {
                        return self.lost();
                    }
                }
            }
        }
    }

    fn so_far(&self) -> ExecutionReceipt {
        let u = self.state.usage();
        ExecutionReceipt {
            ok: false,
            exit_code: 0,
            result: None,
            result_json: "null".into(),
            stdout: self.stdout_so_far.clone(),
            error: None,
            fuel_used: u.fuel_used,
            memory_peak_bytes: u.memory_peak_bytes,
            elapsed_ms: u.elapsed.as_secs_f64() * 1000.0,
            deterministic: self.deterministic,
            source_sha256: self.source_sha256.clone(),
            tool_calls: self.records.clone(),
            capabilities_denied: u.capabilities_denied,
            virtual_files_written: vec![],
            files: BTreeMap::new(),
            native_calls: 0,
        }
    }

    fn finish(&mut self, o: Outcome) -> ExecutionReceipt {
        let r = receipt(&self.state, o, std::mem::take(&mut self.records), &self.source_sha256, self.deterministic);
        self.done = Some(r.clone());
        r
    }

    fn lost_receipt(&self) -> ExecutionReceipt {
        let mut r = self.so_far();
        r.exit_code = 70;
        r.error = Some(SandboxError::new("I799", "the sandbox worker stopped without a result"));
        r
    }
    fn lost(&mut self) -> SessionStep {
        let r = self.lost_receipt();
        self.done = Some(r.clone());
        SessionStep::Completed(r)
    }
}

impl Drop for SandboxSession {
    fn drop(&mut self) {
        // The worker waits on a channel between steps; cancel it and let it unwind.
        if self.done.is_none() {
            self.state.cancel();
            let _ = self.commands.send(Command::Reply(Err(("R225", "the session was dropped".into()))));
        }
    }
}


// ---------------------------------------------------------------------------------------------
// the worker thread (sessions)

struct Job {
    source: String,
    prelude: String,
    prelude_lines: usize,
    inputs: Vec<(String, String)>,
    policy: SandboxPolicy,
    vfs: VirtualFs,
}

enum Event {
    Ready,
    Tool { name: String, args: Vec<Packet>, stdout: String },
    Done(Box<Outcome>),
}

enum Command {
    Start,
    Reply(Result<Packet, (&'static str, String)>),
}

#[derive(Default)]
struct Outcome {
    exit_code: i32,
    result: Option<Packet>,
    stdout: String,
    error: Option<SandboxError>,
    elapsed: Duration,
    written: Vec<String>,
    files: BTreeMap<String, Vec<u8>>,
    native_calls: u64,
}

fn worker(job: Job, state: Arc<SandboxState>, events: Sender<Event>, commands: Receiver<Command>) {
    let _guard = rt_sandbox::attach(state.clone());
    let compiled = compile_job(&job).and_then(|(c, local)| {
        c.facts.check(&job.policy.capabilities, c.offset, c.map.as_deref())?;
        Ok((c, local))
    });
    let outcome = match compiled {
        Err(error) => Outcome { exit_code: 1, error: Some(error), ..Default::default() },
        Ok((c, local)) => {
            if events.send(Event::Ready).is_err() {
                return;
            }
            match commands.recv() {
                Ok(Command::Start) => {}
                _ => return,
            }
            let view: Rc<RefCell<String>> = Rc::default();
            let tool = channel_tool(events.clone(), commands, view.clone());
            execute(&job.policy, &job.vfs, &c, &local, &state, tool, Some(view))
        }
    };
    let _ = events.send(Event::Done(Box::new(outcome)));
}

/// The tool handler of a session: park this thread until the session answers.
fn channel_tool(events: Sender<Event>, commands: Receiver<Command>, view: Rc<RefCell<String>>) -> ToolHandler {
    Box::new(move |name, args, kwargs| {
        if !kwargs.is_empty() {
            return Err(Fault::wrong_type("tool_call takes positional arguments only"));
        }
        let args = args
            .iter()
            .cloned()
            .map(pack)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|f| Fault::new("R221", format!("tool `{name}`: {}", f.msg)).with_hint("pass plain data (numbers, text, lists, dicts) to host tools"))?;
        let stdout = view.borrow().clone();
        if events.send(Event::Tool { name: name.into(), args, stdout }).is_err() {
            return Err(Fault::new(rt_sandbox::TIME_EXCEEDED, "the sandbox session was dropped"));
        }
        match commands.recv() {
            Ok(Command::Reply(Ok(v))) => Ok(unpack(v)),
            Ok(Command::Reply(Err((code, msg)))) => {
                let code: &'static str = code;
                let f = Fault::new(code, msg);
                Err(if code == rt_sandbox::TIME_EXCEEDED { rt_sandbox::current().map_or(f.clone(), |s| s.trip(f)) } else { f })
            }
            _ => Err(Fault::new(rt_sandbox::TIME_EXCEEDED, "the sandbox session was dropped")),
        }
    })
}

struct Prepared {
    checked: crate::yukon::TypedProgram,
    source: String,
    capture: bool,
    /// Python dialect: the lowering, which maps positions back to the Python source.
    map: Option<Arc<crate::py_dialect::Lowering>>,
    imports: Vec<(String, Vec<u8>)>,
    real_imports: bool,
}

/// A diagnostic of the checked text (prelude + program) as a sandbox error in the submitted
/// source's coordinates.
fn sandbox_error(d: &Diag, offset: usize, map: Option<&crate::py_dialect::Lowering>) -> SandboxError {
    match map {
        None => SandboxError::from_diag(d, offset),
        Some(m) => {
            let mut e = SandboxError::from_diag(&m.python_diag(d, offset), 0);
            if d.at.as_ref().is_none_or(|a| a.line <= offset) {
                e.line = 0;
                e.col = 0;
            }
            e
        }
    }
}

/// Check and compile a job on this thread.
fn compile_job(job: &Job) -> Result<(Arc<CompiledInner>, Local), SandboxError> {
    let prepared = prepare(job)?;
    let program = crate::vm::yukon::compile_hir(&prepared.checked.hir, &prepared.source, SANDBOX_FILE)
        .map_err(|d| sandbox_error(&d, job.prelude_lines, prepared.map.as_deref()))?;
    let inner = Arc::new(CompiledInner {
        id: cache::next_id(),
        source: job.source.clone(),
        source_sha256: rt_sandbox::sha256_hex(job.source.as_bytes()),
        dialect: job.policy.dialect,
        inputs: job.inputs.clone(),
        text: prepared.source,
        offset: job.prelude_lines,
        capture: prepared.capture,
        map: prepared.map,
        imports: prepared.imports,
        real_imports: prepared.real_imports,
        facts: StaticFacts::of(&prepared.checked),
    });
    Ok((inner, Local::new(prepared.checked.hir, program)))
}

/// Check the program (with inputs and result capture).
fn prepare(job: &Job) -> Result<Prepared, SandboxError> {
    let offset = job.prelude_lines;
    let real_fs = job.policy.capabilities.filesystem;
    let mut imports: Vec<(String, Vec<u8>)> = vec![];
    let mut real_imports = false;
    let mut loader = |p: &std::path::Path| -> Result<String, String> {
        let path = p.to_string_lossy();
        if let Some(b) = job.vfs.get(&path) {
            let key = rt_sandbox::normalize_path(&path);
            if !imports.iter().any(|(n, _)| *n == key) {
                imports.push((key, b.to_vec()));
            }
            return String::from_utf8(b.to_vec()).map_err(|_| format!("{path} is not UTF-8"));
        }
        if real_fs {
            real_imports = true;
            return std::fs::read_to_string(p).map_err(|e| e.to_string());
        }
        Err(format!("R222 capability denied: import of {path} (not in the virtual filesystem)"))
    };
    // Fix suggestions are not part of sandbox errors, so the checker does not verify them.
    let check = |text: &str, loader: &mut dyn FnMut(&std::path::Path) -> Result<String, String>| {
        crate::yukon::check_typed_fast(text, SANDBOX_FILE, loader)
    };
    // Check `text` with the result capture when the program ends in an expression, else (or
    // when the capture does not check) as it is. Returns the checked text and the capture flag.
    let check_body = |body: &str, loader: &mut dyn FnMut(&std::path::Path) -> Result<String, String>| {
        if let Some(captured) = capture_last_expression(body) {
            let text = format!("{}{}", job.prelude, captured);
            let c = check(&text, loader);
            if c.ok() {
                return (c, text, true);
            }
        }
        let text = format!("{}{}", job.prelude, body);
        let c = check(&text, loader);
        (c, text, false)
    };
    let (checked, source, capture, map) = match job.policy.dialect {
        Dialect::Yukon => {
            let (c, text, capture) = check_body(&job.source, &mut loader);
            (c, text, capture, None)
        }
        Dialect::Python => {
            // The repair rounds check the captured text when they can: the round that finds
            // nothing to repair is then the final check.
            let mut last: Option<(String, bool)> = None;
            let mut check_text = |text: &str| {
                let (c, text, capture) = check_body(text, &mut loader);
                last = Some((text, capture));
                c
            };
            match crate::py_dialect::lower_checked(&job.source, SANDBOX_FILE, offset, &mut check_text) {
                Ok((lowering, checked)) => {
                    let (text, capture) = last.expect("lower_checked checks at least once");
                    (checked, text, capture, Some(Arc::new(lowering)))
                }
                Err(diags) => {
                    let d = diags.iter().find(|d| d.is_error()).cloned().unwrap_or_else(|| Diag::new("E100", "invalid Python program"));
                    return Err(SandboxError::from_diag(&d, 0));
                }
            }
        }
    };
    if let Some(d) = checked.diags.iter().find(|d| d.is_error()) {
        return Err(sandbox_error(d, offset, map.as_deref()));
    }
    Ok(Prepared { checked, source, capture, map, imports, real_imports })
}

/// Rewrite the last top-level expression statement into `let __sandbox_result = <expr>`.
fn capture_last_expression(source: &str) -> Option<String> {
    use crate::yukon::ast::{ExprKind, StmtKind};
    let (program, diags) = crate::yukon::parse_program(source, SANDBOX_FILE);
    if diags.iter().any(Diag::is_error) {
        return None;
    }
    let stmt = program.body.last()?;
    let StmtKind::Expr(e) = &stmt.kind else { return None };
    if stmt.pos.col != 1 {
        return None;
    }
    // `print(...)` gives None: nothing to capture (and a check saved).
    if matches!(&e.kind, ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(n) if n == "print")) {
        return None;
    }
    let line = stmt.pos.line as usize;
    let offset: usize = source.split_inclusive('\n').take(line - 1).map(str::len).sum();
    let mut text = source.to_string();
    text.insert_str(offset, &format!("let {RESULT_NAME} = "));
    Some(text)
}

/// A borrowed JIT tier as the VM's native executor (the tier outlives the run).
#[cfg(feature = "jit")]
struct TierRef<'a, 'p>(&'a mut crate::jit::tier::Tiered<'p>);

#[cfg(feature = "jit")]
impl ptl_vm::NativeExecutor for TierRef<'_, '_> {
    fn call(
        &mut self,
        proto: &ptl_vm::Proto,
        args: &[Value],
        globals: &[Value],
        live: &[bool],
        runtime: &mut dyn ptl_rt::builtins::BuiltinContext,
        depth: usize,
        max_depth: usize,
    ) -> Result<Option<ptl_vm::Outcome>, ptl_vm::VmFault> {
        ptl_vm::NativeExecutor::call(&mut *self.0, proto, args, globals, live, runtime, depth, max_depth)
    }
}

/// Run a compiled program once: fresh host, runtime and VM; the sandbox is installed on this
/// thread by the caller.
fn execute(
    policy: &SandboxPolicy,
    vfs: &VirtualFs,
    c: &CompiledInner,
    local: &Local,
    state: &Arc<SandboxState>,
    tool: ToolHandler,
    view: Option<Rc<RefCell<String>>>,
) -> Outcome {
    let offset = c.offset;
    let program: &ptl_vm::Program = &local.program;
    if policy.capabilities.threads {
        crate::vm::threads::install(&c.text, SANDBOX_FILE);
    }
    let mut host = SandboxHost::new(&state.config, vfs.clone()).with_stdin(&policy.stdin);
    host.tools = Some(tool);
    let mut runtime = Runtime::new(ObservedHost { inner: host, view }, policy.seed);
    let paused_before = state.elapsed();
    // Count the program's own heap and fuel, not the compiler's.
    rt_sandbox::reset_memory();
    #[allow(unused_mut)]
    let mut native_calls = 0u64;
    // A cached tier keeps its JIT code across runs; a nested run of the same program (a host
    // tool that runs it again) gets a fresh one.
    #[cfg(feature = "jit")]
    let mut cached_tier = if policy.jit { local.tier.try_borrow_mut().ok() } else { None };
    #[cfg(feature = "jit")]
    let mut fresh_tier = None;
    let (run, result) = {
        let mut vm = ptl_vm::Vm::new(program);
        vm.max_depth = 1000;
        vm.truthy = c.dialect == Dialect::Python;
        #[cfg(feature = "jit")]
        let stats = if !policy.jit {
            None
        } else if let Some(slot) = cached_tier.as_deref_mut() {
            let tier = match slot {
                Some(t) => {
                    ptl_rt::thread::enable_native();
                    t
                }
                None => {
                    // SAFETY: `local.program` and `local.hir` are boxed (stable addresses) and
                    // `Local::tier` is declared before them, so the tier drops first.
                    let (p, h): (&'static ptl_vm::Program, &'static crate::yukon::hir::Hir) =
                        unsafe { (&*(&*local.program as *const ptl_vm::Program), &*(&*local.hir as *const crate::yukon::hir::Hir)) };
                    slot.insert(crate::jit::tier::Tiered::new(p, h).with_background(false).with_cache_dir(None))
                }
            };
            let stats = tier.stats.clone();
            let before = stats.borrow().native_calls;
            vm.native = Some(Box::new(TierRef(tier)));
            Some((stats, before))
        } else {
            let tier = fresh_tier.insert(crate::jit::tier::Tiered::new(program, &local.hir).with_background(false).with_cache_dir(None));
            let stats = tier.stats.clone();
            vm.native = Some(Box::new(TierRef(tier)));
            Some((stats, 0))
        };
        let run = vm.run(&mut runtime);
        let wanted = if c.capture { RESULT_NAME } else { "result" };
        let result = program.globals.iter().position(|n| n == wanted).and_then(|slot| vm.global(slot).cloned());
        #[cfg(feature = "jit")]
        if let Some((stats, before)) = stats {
            native_calls = (stats.borrow().native_calls - before) as u64;
        }
        (run, result)
    };
    let elapsed = state.elapsed().saturating_sub(paused_before);
    let error_from = |e: ptl_vm::VmFault| {
        let d = crate::vm::yukon::diagnostic(e, &c.text);
        sandbox_error(&d, offset, c.map.as_deref())
    };
    let (exit_code, error) = match run {
        Ok(code) => (code, None),
        Err(e) => (1, Some(error_from(e))),
    };
    // A budget fault reached while unwinding wins over the fault it caused.
    let error = match (error, rt_sandbox::tripped()) {
        (Some(mut e), Some(t)) if e.code != t.code && (rt_sandbox::is_limit_code(t.code) || t.code == rt_sandbox::CAPABILITY_DENIED) => {
            e.code = t.code.into();
            e.message = t.msg;
            e.hint = t.hint;
            Some(e)
        }
        (e, _) => e,
    };
    let result = match (&error, result) {
        (None, Some(v)) if !v.is_none() => pack(v).ok(),
        _ => None,
    };
    let host = runtime.host.inner;
    let written = host.vfs.written();
    let files = written.iter().filter_map(|n| host.vfs.get(n).map(|b| (n.clone(), b.to_vec()))).collect();
    Outcome { exit_code, result, stdout: host.stdout, error, elapsed, written, files, native_calls }
}

/// The sandbox host plus (in sessions) a view of its output for suspended receipts.
struct ObservedHost {
    inner: SandboxHost,
    view: Option<Rc<RefCell<String>>>,
}

impl Host for ObservedHost {
    fn write(&mut self, text: &str) -> ptl_rt::RtResult<()> {
        let before = self.inner.stdout.len();
        let r = self.inner.write(text);
        if let Some(v) = &self.view {
            v.borrow_mut().push_str(self.inner.stdout.get(before..).unwrap_or_default());
        }
        r
    }
    fn read_line(&mut self) -> ptl_rt::RtResult<Option<String>> {
        self.inner.read_line()
    }
    fn read_all(&mut self) -> ptl_rt::RtResult<String> {
        self.inner.read_all()
    }
    fn read_file(&mut self, path: &str) -> ptl_rt::RtResult<String> {
        self.inner.read_file(path)
    }
    fn write_file(&mut self, path: &str, text: &str) -> ptl_rt::RtResult<()> {
        self.inner.write_file(path, text)
    }
    fn append_file(&mut self, path: &str, text: &str) -> ptl_rt::RtResult<()> {
        self.inner.append_file(path, text)
    }
    fn read_bytes(&mut self, path: &str) -> ptl_rt::RtResult<Vec<u8>> {
        self.inner.read_bytes(path)
    }
    fn write_bytes(&mut self, path: &str, bytes: &[u8]) -> ptl_rt::RtResult<()> {
        self.inner.write_bytes(path, bytes)
    }
    fn time(&mut self) -> ptl_rt::RtResult<f64> {
        self.inner.time()
    }
    fn perf_counter(&mut self) -> ptl_rt::RtResult<f64> {
        self.inner.perf_counter()
    }
    fn sleep(&mut self, seconds: f64) -> ptl_rt::RtResult<()> {
        self.inner.sleep(seconds)
    }
    fn tool_call(&mut self, name: &str, args: &[Value], kwargs: &ptl_rt::builtins::Keywords) -> ptl_rt::RtResult<Value> {
        self.inner.tool_call(name, args, kwargs)
    }
}

// ---------------------------------------------------------------------------------------------
// input literals

/// PotatoLang source for a data value (the checker then infers its exact type).
pub fn literal(v: &Value) -> Result<String, String> {
    Ok(match v {
        Value::None => "None".into(),
        Value::Bool(b) => if *b { "True".into() } else { "False".into() },
        Value::Int(i) if *i == i64::MIN => format!("({} - 1)", i64::MIN + 1),
        Value::Int(i) => i.to_string(),
        Value::Float(f) if f.is_infinite() => if *f > 0.0 { "inf".into() } else { "(-inf)".into() },
        Value::Float(f) => {
            let r = ptl_rt::fmt::repr(v);
            if *f < 0.0 { format!("({r})") } else { r }
        }
        Value::Str(s) => quote(s.as_str()),
        Value::List(xs) => format!("[{}]", xs.iter().map(literal).collect::<Result<Vec<_>, _>>()?.join(", ")),
        Value::Tuple(xs) => {
            let parts = xs.iter().map(literal).collect::<Result<Vec<_>, _>>()?;
            match parts.len() {
                0 => "()".into(),
                1 => format!("({},)", parts[0]),
                _ => format!("({})", parts.join(", ")),
            }
        }
        Value::Dict(d) => {
            let parts = d
                .iter()
                .map(|(k, v)| Ok(format!("{}: {}", literal(k)?, literal(v)?)))
                .collect::<Result<Vec<_>, String>>()?;
            format!("{{{}}}", parts.join(", "))
        }
        Value::Set(s) if s.is_empty() => "set()".into(),
        Value::Set(s) => format!("{{{}}}", s.iter().map(literal).collect::<Result<Vec<_>, _>>()?.join(", ")),
        Value::Range(r) => format!("range({}, {}, {})", r.start(), r.stop(), r.step()),
        other => return Err(format!("a {} cannot be an input (use plain data)", other.type_name())),
    })
}

fn quote(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            '\t' => o.push_str("\\t"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}
