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
//! Every program runs on its own worker thread (a large stack, the sandbox installed, the heap
//! metered) through the Yukon checker, the bytecode VM and, when the policy allows, the
//! fuel-metered JIT. A host tool call parks the worker thread at the exact call; resuming
//! hands the value back and the program continues where it stopped.
//!
//! Faults: R222 capability denied, R223 fuel, R224 memory, R225 wall time (or cancelled),
//! R226 output. Budget faults exit with code 4, the others with 1.

use crate::error::Diag;
use ptl_rt::builtins::{host::Host, json, Runtime};
use ptl_rt::sandbox::{self as rt_sandbox, SandboxConfig, SandboxHost, SandboxState, VirtualFs};
use ptl_rt::thread::{pack, unpack, Packet};
use ptl_rt::{Fault, Value};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

pub use crate::py_dialect::Dialect;
pub use ptl_rt::sandbox::{Capability, CapabilityPolicy, SandboxLimits};

/// The file name diagnostics use for sandboxed programs.
pub const SANDBOX_FILE: &str = "sandbox.ptl";
const RESULT_NAME: &str = "__sandbox_result";
const STACK_BYTES: usize = 256 << 20;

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
    /// Bind `name` to `value` as a top-level `let` the checker sees with its precise type.
    /// Values must be data: None, bool, int, float, str, list, tuple, dict, set, range.
    pub fn with_input(mut self, name: &str, value: Value) -> Self {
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
    pub fn eval(&mut self, source: &str) -> ExecutionReceipt {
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

    /// Check and compile `source` on a new worker thread; the program starts at the first
    /// [`SandboxSession::step`]. A program that does not compile gives its receipt as `Err`.
    pub fn start_session(&mut self, source: &str) -> Result<SandboxSession, ExecutionReceipt> {
        let deterministic = self.policy.deterministic;
        if let Some(e) = &self.input_error {
            return Err(ExecutionReceipt::failed(source, deterministic, e.clone()));
        }
        let prelude: String = self.inputs.iter().map(|(n, v)| format!("let {n} = {v}\n")).collect();
        let job = Job {
            source: source.into(),
            prelude_lines: self.inputs.len(),
            prelude,
            policy: self.policy.clone(),
            vfs: self.vfs.clone(),
        };
        let state = SandboxState::new(self.policy.config());
        let (event_tx, event_rx) = channel::<Event>();
        let (command_tx, command_rx) = channel::<Command>();
        let worker_state = state.clone();
        let spawned = std::thread::Builder::new()
            .name("potato-sandbox".into())
            .stack_size(STACK_BYTES)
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
        let u = self.state.usage();
        let result = o.result.map(unpack);
        let result_json = result.as_ref().map_or("null".into(), value_json);
        let error = o.error;
        let exit_code = match &error {
            Some(e) if e.is_limit() => 4,
            Some(_) => 1,
            None => o.exit_code,
        };
        let r = ExecutionReceipt {
            ok: error.is_none() && exit_code == 0,
            exit_code,
            result,
            result_json,
            stdout: o.stdout,
            error,
            fuel_used: u.fuel_used,
            memory_peak_bytes: u.memory_peak_bytes,
            elapsed_ms: o.elapsed.as_secs_f64() * 1000.0,
            deterministic: self.deterministic,
            source_sha256: self.source_sha256.clone(),
            tool_calls: std::mem::take(&mut self.records),
            capabilities_denied: u.capabilities_denied,
            virtual_files_written: o.written,
            files: o.files,
            native_calls: o.native_calls,
        };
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
// the worker thread

struct Job {
    source: String,
    prelude: String,
    prelude_lines: usize,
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
    let outcome = match prepare(&job) {
        Err(error) => Outcome { exit_code: 1, error: Some(error), ..Default::default() },
        Ok(prepared) => {
            if events.send(Event::Ready).is_err() {
                return;
            }
            match commands.recv() {
                Ok(Command::Start) => {}
                _ => return,
            }
            execute(&job, prepared, &state, &events, commands)
        }
    };
    let _ = events.send(Event::Done(Box::new(outcome)));
}

struct Prepared {
    checked: crate::yukon::TypedProgram,
    source: String,
    capture: bool,
    /// Python dialect: the lowering, which maps positions back to the Python source.
    map: Option<Rc<crate::py_dialect::Lowering>>,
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

/// Check the program (with inputs, result capture and static capability checks).
fn prepare(job: &Job) -> Result<Prepared, SandboxError> {
    let offset = job.prelude_lines;
    let vfs = job.vfs.clone();
    let real_fs = job.policy.capabilities.filesystem;
    let mut loader = move |p: &std::path::Path| -> Result<String, String> {
        let path = p.to_string_lossy();
        if let Some(b) = vfs.get(&path) {
            return String::from_utf8(b.to_vec()).map_err(|_| format!("{path} is not UTF-8"));
        }
        if real_fs {
            return std::fs::read_to_string(p).map_err(|e| e.to_string());
        }
        Err(format!("R222 capability denied: import of {path} (not in the virtual filesystem)"))
    };
    let check = |text: &str, loader: &mut dyn FnMut(&std::path::Path) -> Result<String, String>| {
        crate::yukon::check_typed_with_loader(text, SANDBOX_FILE, loader)
    };
    let (body, map) = match job.policy.dialect {
        Dialect::Yukon => (job.source.clone(), None),
        Dialect::Python => {
            let mut check_text = |text: &str| crate::yukon::check_typed_unverified(&format!("{}{}", job.prelude, text), SANDBOX_FILE, &mut loader);
            match crate::py_dialect::lower_checked(&job.source, SANDBOX_FILE, offset, &mut check_text) {
                Ok((lowering, _)) => (lowering.text.clone(), Some(Rc::new(lowering))),
                Err(diags) => {
                    let d = diags.iter().find(|d| d.is_error()).cloned().unwrap_or_else(|| Diag::new("E100", "invalid Python program"));
                    return Err(SandboxError::from_diag(&d, 0));
                }
            }
        }
    };
    let plain = format!("{}{}", job.prelude, body);
    let captured = capture_last_expression(&body).map(|s| format!("{}{}", job.prelude, s));
    let python = map.is_some();
    let check = |text: &str, loader: &mut dyn FnMut(&std::path::Path) -> Result<String, String>| {
        if python { crate::yukon::check_typed_unverified(text, SANDBOX_FILE, loader) } else { check(text, loader) }
    };
    let (checked, source, capture) = match captured {
        Some(text) => {
            let c = check(&text, &mut loader);
            if c.ok() {
                (c, text, true)
            } else {
                (check(&plain, &mut loader), plain, false)
            }
        }
        None => (check(&plain, &mut loader), plain, false),
    };
    if let Some(d) = checked.diags.iter().find(|d| d.is_error()) {
        return Err(sandbox_error(d, offset, map.as_deref()));
    }
    static_capabilities(&checked, &job.policy.capabilities, offset, map.as_deref())?;
    Ok(Prepared { checked, source, capture, map })
}

/// Effects a program declares rather than calls: `extern` FFI and `os.environ`.
fn static_capabilities(
    checked: &crate::yukon::TypedProgram,
    policy: &CapabilityPolicy,
    offset: usize,
    map: Option<&crate::py_dialect::Lowering>,
) -> Result<(), SandboxError> {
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
        for s in &checked.hir.program.body {
            if let Some(sig) = crate::ffi::declared(s) {
                let f = rt_sandbox::deny(Capability::Native, &format!("extern fn {}", sig.symbol));
                return Err(at(s.pos, f));
            }
        }
    }
    if !policy.env {
        let mut names: Vec<_> = checked.hir.resolution.builtins.iter().filter(|(_, n)| **n == "os.environ").map(|(p, _)| *p).collect();
        names.sort_by_key(|p| (p.line, p.col));
        if let Some(pos) = names.first() {
            return Err(at(*pos, rt_sandbox::deny(Capability::Env, "os.environ")));
        }
    }
    Ok(())
}

/// Rewrite the last top-level expression statement into `let __sandbox_result = <expr>`.
fn capture_last_expression(source: &str) -> Option<String> {
    use crate::yukon::ast::StmtKind;
    let (program, diags) = crate::yukon::parse_program(source, SANDBOX_FILE);
    if diags.iter().any(Diag::is_error) {
        return None;
    }
    let stmt = program.body.last()?;
    if !matches!(stmt.kind, StmtKind::Expr(_)) || stmt.pos.col != 1 {
        return None;
    }
    let line = stmt.pos.line as usize;
    let offset: usize = source.split_inclusive('\n').take(line - 1).map(str::len).sum();
    let mut text = source.to_string();
    text.insert_str(offset, &format!("let {RESULT_NAME} = "));
    Some(text)
}

fn execute(job: &Job, p: Prepared, state: &Arc<SandboxState>, events: &Sender<Event>, commands: Receiver<Command>) -> Outcome {
    let offset = job.prelude_lines;
    let program = match crate::vm::yukon::compile_hir(&p.checked.hir, &p.source, SANDBOX_FILE) {
        Ok(prog) => prog,
        Err(d) => return Outcome { exit_code: 1, error: Some(sandbox_error(&d, offset, p.map.as_deref())), ..Default::default() },
    };
    if job.policy.capabilities.threads {
        crate::vm::threads::install(&p.source, SANDBOX_FILE);
    }
    let mut host = SandboxHost::new(&state.config, job.vfs.clone()).with_stdin(&job.policy.stdin);
    // Tool calls park this thread until the session answers.
    let tool_events = events.clone();
    let stdout_view: Rc<RefCell<String>> = Rc::default();
    let view = stdout_view.clone();
    host.tools = Some(Box::new(move |name, args, kwargs| {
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
        if tool_events.send(Event::Tool { name: name.into(), args, stdout }).is_err() {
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
    }));
    let mut runtime = Runtime::new(ObservedHost { inner: host, view: stdout_view }, job.policy.seed);
    let paused_before = state.usage().elapsed;
    // Count the program's own heap and fuel, not the compiler's.
    rt_sandbox::reset_memory();
    #[allow(unused_mut)]
    let mut native_calls = 0u64;
    let (run, result) = {
        let mut vm = ptl_vm::Vm::new(&program);
        vm.max_depth = 1000;
        vm.truthy = job.policy.dialect == Dialect::Python;
        #[cfg(feature = "jit")]
        let stats = job.policy.jit.then(|| {
            let tier = crate::jit::tier::Tiered::new(&program, &p.checked.hir).with_background(false).with_cache_dir(None);
            let stats = tier.stats.clone();
            vm.native = Some(Box::new(tier));
            stats
        });
        let run = vm.run(&mut runtime);
        let wanted = if p.capture { RESULT_NAME } else { "result" };
        let result = program.globals.iter().position(|n| n == wanted).and_then(|slot| vm.global(slot).cloned());
        #[cfg(feature = "jit")]
        if let Some(stats) = stats {
            native_calls = stats.borrow().native_calls as u64;
        }
        (run, result)
    };
    let elapsed = state.usage().elapsed.saturating_sub(paused_before);
    let error_from = |e: ptl_vm::VmFault| {
        let d = crate::vm::yukon::diagnostic(e, &p.source);
        sandbox_error(&d, offset, p.map.as_deref())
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

/// The sandbox host plus a view of its output for suspended receipts.
struct ObservedHost {
    inner: SandboxHost,
    view: Rc<RefCell<String>>,
}

impl Host for ObservedHost {
    fn write(&mut self, text: &str) -> ptl_rt::RtResult<()> {
        let r = self.inner.write(text);
        let mut v = self.view.borrow_mut();
        v.clear();
        v.push_str(&self.inner.stdout);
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
