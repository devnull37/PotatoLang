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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub use crate::py_dialect::Dialect;
pub use workspace::{SandboxWorkspace, WorkspaceSnapshot};

/// For hosts that move a workspace (with all its forks and snapshots) between threads: Python
/// values refer to registries of the thread that made them, which must move with them.
#[doc(hidden)]
pub mod python_thread {
    pub use ptl_py::{swap_thread, ThreadState};
}
#[path = "sandbox_workspace.rs"]
mod workspace;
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
    /// Python's traceback text, for an exception that a Python program did not catch.
    pub traceback: Option<String>,
}

impl SandboxError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        SandboxError { code: code.into(), message: message.into(), hint: None, line: 0, col: 0, symbol: None, traceback: None }
    }
    fn from_diag(d: &Diag, line_offset: usize) -> Self {
        let (line, col) = match &d.at {
            Some(s) if s.line > line_offset => (s.line - line_offset, s.col),
            _ => (0, 0),
        };
        SandboxError { code: d.code.clone(), message: d.msg.clone(), hint: d.hint.clone(), line, col, symbol: d.sym.clone(), traceback: None }
    }
    fn from_fault(f: &Fault) -> Self {
        SandboxError { code: f.code.into(), message: f.msg.clone(), hint: f.hint.clone(), line: 0, col: 0, symbol: None, traceback: None }
    }
    /// True for the capability fault (R222).
    pub fn is_capability_denied(&self) -> bool {
        self.code == rt_sandbox::CAPABILITY_DENIED
    }
    /// True for the budget faults (R223-R226).
    pub fn is_limit(&self) -> bool {
        rt_sandbox::is_limit_code(&self.code)
    }
    /// The error as one JSON object (`code`, `message`, `hint`, `line`, `col`, `symbol`, and
    /// `traceback` when Python has one).
    pub fn to_json(&self) -> String {
        let mut o = String::new();
        self.push_json(&mut o);
        o
    }
    fn push_json(&self, o: &mut String) {
        use std::fmt::Write;
        let text = |o: &mut String, t: Option<&str>| match t {
            Some(t) => push_jstr(o, t),
            None => o.push_str("null"),
        };
        o.push_str("{\"code\":");
        push_jstr(o, &self.code);
        o.push_str(",\"message\":");
        push_jstr(o, &self.message);
        o.push_str(",\"hint\":");
        text(o, self.hint.as_deref());
        let _ = write!(o, ",\"line\":{},\"col\":{},\"symbol\":", self.line, self.col);
        text(o, self.symbol.as_deref());
        if let Some(t) = &self.traceback {
            o.push_str(",\"traceback\":");
            push_jstr(o, t);
        }
        o.push('}');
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
    /// SHA-256 of the JSON array of the arguments (repr for non-JSON values; keyword
    /// arguments are one object at the end).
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
    /// What a Python program wrote to `sys.stderr` (in `to_json` only when not empty).
    pub stderr: String,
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
    /// The result and its JSON, as [`SandboxRunner::run_value_json`] gives them.
    pub fn into_value(self) -> (Value, Option<String>) {
        match self.result {
            None => (Value::None, None),
            Some(v @ (Value::None | Value::Bool(_) | Value::Int(_))) => (v, None),
            Some(v) => (v, Some(self.result_json)),
        }
    }

    fn failed(source: &str, deterministic: bool, error: SandboxError) -> Self {
        let exit_code = if error.is_limit() { 4 } else { 1 };
        ExecutionReceipt {
            ok: false,
            exit_code,
            result: None,
            result_json: "null".into(),
            stdout: String::new(),
            stderr: String::new(),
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
        use std::fmt::Write;
        let mut o = String::with_capacity(384 + self.stdout.len() + self.result_json.len());
        o.push_str("{\"schema\":\"ptl.receipt/1\",\"ok\":");
        o.push_str(if self.ok { "true" } else { "false" });
        let _ = write!(o, ",\"exit_code\":{}", self.exit_code);
        o.push_str(",\"result\":");
        o.push_str(&self.result_json);
        o.push_str(",\"stdout\":");
        push_jstr(&mut o, &self.stdout);
        o.push_str(",\"error\":");
        match &self.error {
            None => o.push_str("null"),
            Some(e) => e.push_json(&mut o),
        }
        if !self.stderr.is_empty() {
            o.push_str(",\"stderr\":");
            push_jstr(&mut o, &self.stderr);
        }
        let _ = write!(
            o,
            ",\"fuel_used\":{},\"memory_peak_bytes\":{},\"elapsed_ms\":",
            self.fuel_used, self.memory_peak_bytes
        );
        if self.elapsed_ms.is_finite() {
            let _ = write!(o, "{:.3}", self.elapsed_ms);
        } else {
            o.push_str("null");
        }
        o.push_str(",\"deterministic\":");
        o.push_str(if self.deterministic { "true" } else { "false" });
        o.push_str(",\"source_sha256\":");
        push_jstr(&mut o, &self.source_sha256);
        o.push_str(",\"tool_calls\":[");
        for (i, c) in self.tool_calls.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            let _ = write!(o, "{{\"call_id\":{},\"name\":", c.call_id);
            push_jstr(&mut o, &c.name);
            o.push_str(",\"args_sha256\":");
            push_jstr(&mut o, &c.args_sha256);
            o.push_str(",\"result_sha256\":");
            push_jstr(&mut o, &c.result_sha256);
            o.push_str(",\"ok\":");
            o.push_str(if c.ok { "true" } else { "false" });
            o.push_str(",\"suspended\":");
            o.push_str(if c.suspended { "true" } else { "false" });
            o.push('}');
        }
        o.push_str("],\"capabilities_denied\":[");
        for (i, s) in self.capabilities_denied.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            push_jstr(&mut o, s);
        }
        o.push_str("],\"virtual_files_written\":[");
        for (i, s) in self.virtual_files_written.iter().enumerate() {
            if i > 0 {
                o.push(',');
            }
            push_jstr(&mut o, s);
        }
        let _ = write!(o, "],\"native_calls\":{}}}", self.native_calls);
        o
    }
}

fn push_jstr(o: &mut String, s: &str) {
    use std::fmt::Write;
    o.push('"');
    let bytes = s.as_bytes();
    let mut start = 0;
    for (i, &b) in bytes.iter().enumerate() {
        if b < 0x20 || b == b'"' || b == b'\\' {
            if i > start {
                o.push_str(&s[start..i]);
            }
            match b {
                b'"' => o.push_str("\\\""),
                b'\\' => o.push_str("\\\\"),
                b'\n' => o.push_str("\\n"),
                b'\r' => o.push_str("\\r"),
                b'\t' => o.push_str("\\t"),
                _ => {
                    let _ = write!(o, "\\u{:04x}", b as u32);
                }
            }
            start = i + 1;
        }
    }
    if start < bytes.len() {
        o.push_str(&s[start..]);
    }
    o.push('"');
}

fn jstr(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    push_jstr(&mut o, s);
    o
}

/// JSON for a value (`null` for None; a JSON string of the repr for non-JSON values).
pub fn value_json(v: &Value) -> String {
    match v {
        Value::None => "null".into(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Int(n) => n.to_string(),
        Value::Float(f) if f.is_finite() => ptl_rt::fmt::float_repr(*f),
        Value::Str(s) => jstr(s.as_str()),
        _ => {
            let t = json::dumps_default(v);
            // JSON has no infinity or NaN: such a value goes out as text
            match t { Ok(t) if !(t.contains("Infinity") || t.contains("NaN")) || finite(v) => t, _ => jstr(&ptl_rt::fmt::repr(v)) }
        }
    }
}

/// Every float in plain data is finite.
fn finite(v: &Value) -> bool {
    match v {
        Value::Float(f) => f.is_finite(),
        Value::List(l) => l.iter().all(|v| finite(&v)),
        Value::Tuple(t) => t.iter().all(finite),
        Value::Dict(d) => d.iter().all(|(k, v)| finite(&k) && finite(&v)),
        Value::Record(r) => r.fields().all(|(_, v)| finite(v)),
        Value::Tensor(_) => false,
        _ => true,
    }
}

/// A tool call's arguments as one list: keyword arguments become a dict at the end.
pub fn with_keywords(mut args: Vec<Value>, kwargs: &[(String, Value)]) -> Vec<Value> {
    if !kwargs.is_empty() {
        let pairs: Vec<_> = kwargs.iter().map(|(k, v)| (Value::str(k), v.clone())).collect();
        args.push(ptl_rt::dict::Dict::from_pairs(pairs).map_or(Value::None, Value::Dict));
    }
    args
}

fn tool_args_sha256(args: &[Value], kwargs: &[(String, Value)]) -> String {
    if kwargs.is_empty() {
        return values_sha256(args);
    }
    values_sha256(&with_keywords(args.to_vec(), kwargs))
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
    /// The reusable host, runtime and state of [`Sandbox::eval_compiled`] (built on first use;
    /// dropped when the policy, files or inputs change).
    core: Option<Box<RunCore>>,
}

impl Sandbox {
    pub fn new(policy: SandboxPolicy) -> Self {
        Sandbox { policy, vfs: VirtualFs::new(), inputs: vec![], input_error: None, tools: Rc::default(), core: None }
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
        self.core = None;
        &mut self.policy
    }
    /// Add a read-write virtual file.
    pub fn with_virtual_file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.core = None;
        self.vfs.insert(path, bytes.into(), false);
        self
    }
    /// Add a read-write virtual text file.
    pub fn with_virtual_text(self, path: &str, text: &str) -> Self {
        self.with_virtual_file(path, text.as_bytes().to_vec())
    }
    /// Add a read-only virtual file (writes fail with R222).
    pub fn with_read_only_file(mut self, path: &str, bytes: impl Into<Vec<u8>>) -> Self {
        self.core = None;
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
        self.core = None;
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
        self.core = None;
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
    /// The program runs on the calling thread (no thread is started) when it has at least
    /// [`INLINE_STACK_BYTES`] of stack left; otherwise on a worker thread with an 8 MiB stack.
    /// Both give the same receipt.
    pub fn eval(&mut self, source: &str) -> ExecutionReceipt {
        if !stack::inline_ok() {
            return self.eval_on_worker(source);
        }
        if self.input_error.is_none() {
            let hash = fnv1a64(source.as_bytes());
            if let Some(core) = self.core.as_mut() {
                if let Some(hit) = core.match_fast(self.policy.dialect, hash, source, &self.inputs) {
                    let _ = hit;
                    return core.receipt_last_fast(&self.policy, &self.vfs);
                }
            }
            if let Some((compiled, local)) = cache::get_eval(self.policy.dialect, self.policy.jit, hash, source, &self.inputs, &self.vfs) {
                let core = self.core.get_or_insert_with(|| Box::new(RunCore::new(&self.policy, &self.vfs, &self.tools)));
                return core.receipt(&self.policy, &self.vfs, &compiled, &local);
            }
            // Direct single-pass bytecode compilation for simple pure expressions & straight-line scripts.
            if let Some(fast) = crate::fast_expr::try_compile(source, self.policy.dialect, &self.inputs) {
                let core = self.core.get_or_insert_with(|| Box::new(RunCore::new(&self.policy, &self.vfs, &self.tools)));
                core.set_last_fast(self.policy.dialect, hash, source, &self.inputs, fast);
                return core.receipt_last_fast(&self.policy, &self.vfs);
            }
        }
        match self.compile_parts(source) {
            Ok((compiled, local)) => {
                let local = Rc::new(local);
                if !compiled.real_imports {
                    cache::insert_eval(compiled.clone(), local.clone());
                }
                let core = self.core.get_or_insert_with(|| Box::new(RunCore::new(&self.policy, &self.vfs, &self.tools)));
                core.receipt(&self.policy, &self.vfs, &compiled, &local)
            }
            Err(r) => r,
        }
    }

    /// Parse, check and compile `source` once for this sandbox's dialect and inputs. Run it
    /// any number of times with [`Sandbox::eval_compiled`], on this or any other sandbox and
    /// thread: every run gets a fresh VM, heap, host and budget under the running sandbox's
    /// policy. A program that does not compile gives its receipt as `Err`.
    pub fn compile(&self, source: &str) -> Result<CompiledProgram, ExecutionReceipt> {
        if !stack::inline_ok() {
            // The parser and checker recurse (to a bounded depth): give them a worker's stack.
            // Bytecode holds `Rc`s and stays on the worker; runs on this thread take the worker
            // path too.
            let job = self.job(source);
            let deterministic = self.policy.deterministic;
            let input_error = self.input_error.clone();
            let fail = move |e: SandboxError| ExecutionReceipt::failed(source, deterministic, e);
            let inner = std::thread::scope(|s| {
                std::thread::Builder::new()
                    .name("potato-sandbox".into())
                    .stack_size(stack::WORKER_BYTES)
                    .spawn_scoped(s, move || match input_error {
                        Some(e) => Err(e),
                        None => compile_job_or_fast(&job).map(|(inner, _)| inner),
                    })
                    .map_err(|e| SandboxError::new("R221", format!("cannot start the sandbox thread: {e}")))?
                    .join()
                    .unwrap_or_else(|_| Err(SandboxError::new("I799", "the sandbox compiler stopped without a result")))
            })
            .map_err(fail)?;
            return Ok(CompiledProgram { inner });
        }
        let (inner, local) = self.compile_parts_or_fast(source)?;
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
        if !stack::inline_ok() {
            return self.eval_on_worker(&inner.source);
        }
        let core = self.core.get_or_insert_with(|| Box::new(RunCore::new(&self.policy, &self.vfs, &self.tools)));
        let local = match core.local_for(inner) {
            Ok(l) => l,
            Err(e) => return ExecutionReceipt::failed(&inner.source, self.policy.deterministic, e),
        };
        core.receipt(&self.policy, &self.vfs, inner, &local)
    }

    /// A reusable runner for compiled programs under this sandbox's policy, virtual files,
    /// inputs and tools (a snapshot: later changes to this sandbox do not reach it; tools
    /// registered later do). See [`SandboxRunner`].
    pub fn runner(&self) -> SandboxRunner {
        SandboxRunner {
            sandbox: Sandbox {
                policy: self.policy.clone(),
                vfs: self.vfs.clone(),
                inputs: self.inputs.clone(),
                input_error: self.input_error.clone(),
                tools: self.tools.clone(),
                core: None,
            },
        }
    }

    /// [`Sandbox::runner`] that consumes the sandbox.
    pub fn into_runner(mut self) -> SandboxRunner {
        self.core = None;
        SandboxRunner { sandbox: self }
    }

    /// The fallback path for callers with little stack: compile and run on a worker thread.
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
            known: None,
            skip: None,
        }
    }

    /// Check and compile `source` on this thread without cloning policy or VFS.
    fn compile_parts(&self, source: &str) -> Result<(Arc<CompiledInner>, Local), ExecutionReceipt> {
        let fail = |e: SandboxError| ExecutionReceipt::failed(source, self.policy.deterministic, e);
        if let Some(e) = &self.input_error {
            return Err(fail(e.clone()));
        }
        let prelude: String = self.inputs.iter().map(|(n, v)| format!("let {n} = {v}\n")).collect();
        compile_borrowed(source, &prelude, self.inputs.len(), &self.inputs, &self.policy, &self.vfs, None, None).map_err(fail)
    }

    /// Check and compile `source` on this thread, using the direct expression fast path when eligible.
    fn compile_parts_or_fast(&self, source: &str) -> Result<(Arc<CompiledInner>, Local), ExecutionReceipt> {
        let fail = |e: SandboxError| ExecutionReceipt::failed(source, self.policy.deterministic, e);
        if let Some(e) = &self.input_error {
            return Err(fail(e.clone()));
        }
        if let Some(fast) = crate::fast_expr::try_compile(source, self.policy.dialect, &self.inputs) {
            let inner = Arc::new(CompiledInner {
                id: cache::next_id(),
                source: source.into(),
                source_sha256: rt_sandbox::sha256_hex(source.as_bytes()),
                dialect: self.policy.dialect,
                inputs: self.inputs.clone(),
                text: source.into(),
                offset: 0,
                capture: fast.capture,
                map: None,
                imports: Vec::new(),
                real_imports: false,
                facts: StaticFacts::default(),
                fast: true,
                lift_jit: false,
                jit_checked: true,
                py: (self.policy.dialect == Dialect::Python).then(PyPlan::typed),
            });
            return Ok((inner, Local::from_fast(fast)));
        }
        self.compile_parts(source)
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
        // A session's wall time counts from its start, compilation on the worker included.
        state.start_clock();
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
fn inline_tool(tools: Tools, suspend: Vec<String>, records: Rc<RefCell<Vec<ToolCallRecord>>>, next_id: Rc<Cell<u64>>) -> ToolHandler {
    Box::new(move |name, args, kwargs| {
        let plain = |v: &Value| {
            pack(v.clone())
                .map(unpack)
                .map_err(|f| Fault::new("R221", format!("tool `{name}`: {}", f.msg)).with_hint("pass plain data (numbers, text, lists, dicts) to host tools"))
        };
        let args = args.iter().map(plain).collect::<Result<Vec<_>, _>>()?;
        let kwargs = kwargs.iter().map(|(k, v)| Ok((k.clone(), plain(v)?))).collect::<Result<Vec<_>, Fault>>()?;
        let call_id = next_id.get();
        next_id.set(call_id + 1);
        // The host's own work is neither metered nor sandboxed.
        let (args_sha256, reply) = rt_sandbox::outside(|| {
            let args_sha256 = tool_args_sha256(&args, &kwargs);
            let mut tools = tools.borrow_mut();
            let reply = match tools.get_mut(name) {
                Some(f) if !suspend.iter().any(|s| s == name) => f(&args, &kwargs).map_err(|m| ("R218", m)),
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

/// The bytecode of a compiled program on this thread (built on this thread's first run).
fn local_for(inner: &CompiledInner) -> Result<Rc<Local>, SandboxError> {
    if let Some(l) = cache::get(inner.id) {
        return Ok(l);
    }
    let l = Rc::new(rebuild(inner)?);
    cache::insert(inner.id, l.clone());
    Ok(l)
}

/// 64-bit FNV-1a hash for fast cache key pre-filtering.
#[inline]
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

/// 1-entry cached direct fast-expression program on `RunCore`.
struct FastSlot {
    dialect: Dialect,
    hash: u64,
    source: String,
    inputs: Vec<(String, String)>,
    fast: crate::fast_expr::FastProgram,
    source_sha256: String,
    /// Python: the program for the full engine, once the typed one met a fault.
    full: OnceLock<Result<ptl_py::Program, SandboxError>>,
}

/// The reusable parts of an inline run: the sandbox state, the host (with its tool handler)
/// and the runtime. Each run resets them in place to exactly what a new state, host and
/// runtime would be: counters, clocks, sticky fault and denials zeroed, output emptied, stdin
/// rewound, virtual files restored when the last run wrote any, the RNG reseeded, tool call
/// ids restarted. Nothing a run does reaches the next one.
struct RunCore {
    tools: Tools,
    state: Arc<SandboxState>,
    runtime: Runtime<ObservedHost>,
    records: Rc<RefCell<Vec<ToolCallRecord>>>,
    next_call: Rc<Cell<u64>>,
    /// The VM storage of the last run (emptied).
    buffers: ptl_vm::VmBuffers,
    /// 1-entry MRU local bytecode slot (avoids TLS lookup and `Rc` clone on repeated runs).
    last_local: Option<(u64, Rc<Local>)>,
    /// 1-entry direct fast-expression slot (avoids `CompiledInner`/`Local`/`Hir` on `Sandbox::eval`).
    last_fast: Option<FastSlot>,
    /// The last run panicked: build everything again before the next one.
    poisoned: bool,
}

impl RunCore {
    fn new(policy: &SandboxPolicy, vfs: &VirtualFs, tools: &Tools) -> Self {
        let state = SandboxState::new(policy.config());
        let records: Rc<RefCell<Vec<ToolCallRecord>>> = Rc::default();
        let next_call = Rc::new(Cell::new(1));
        let mut host = SandboxHost::new(&state.config, vfs.clone()).with_stdin(&policy.stdin);
        host.tools = Some(inline_tool(tools.clone(), policy.suspend_tools.clone(), records.clone(), next_call.clone()));
        let runtime = Runtime::new(ObservedHost { inner: host, view: None }, policy.seed);
        RunCore {
            tools: tools.clone(),
            state,
            runtime,
            records,
            next_call,
            buffers: Default::default(),
            last_local: None,
            last_fast: None,
            poisoned: false,
        }
    }

    #[inline]
    fn local_for(&mut self, inner: &CompiledInner) -> Result<Rc<Local>, SandboxError> {
        if let Some((id, local)) = &self.last_local {
            if *id == inner.id {
                return Ok(local.clone());
            }
        }
        let local = local_for(inner)?;
        self.last_local = Some((inner.id, local.clone()));
        Ok(local)
    }

    #[inline]
    fn match_fast(&self, dialect: Dialect, hash: u64, source: &str, inputs: &[(String, String)]) -> Option<()> {
        let s = self.last_fast.as_ref()?;
        (s.dialect == dialect && s.hash == hash && s.source == source && s.inputs == inputs).then_some(())
    }

    fn set_last_fast(
        &mut self,
        dialect: Dialect,
        hash: u64,
        source: &str,
        inputs: &[(String, String)],
        fast: crate::fast_expr::FastProgram,
    ) {
        if let Some(slot) = self.last_fast.as_mut() {
            slot.dialect = dialect;
            slot.hash = hash;
            slot.source.clear();
            slot.source.push_str(source);
            slot.inputs.clear();
            slot.inputs.extend_from_slice(inputs);
            slot.fast = fast;
            slot.source_sha256.clear();
            slot.full = OnceLock::new();
        } else {
            self.last_fast = Some(FastSlot {
                dialect,
                hash,
                source: source.to_string(),
                inputs: inputs.to_vec(),
                fast,
                source_sha256: String::new(),
                full: OnceLock::new(),
            });
        }
    }

    /// Reset everything for a new run (see the type's docs).
    fn reset(&mut self, policy: &SandboxPolicy, vfs: &VirtualFs) {
        match Arc::get_mut(&mut self.state) {
            Some(state) => state.reset(),
            // A thread of the last run still holds the old state: start a new one.
            None => self.state = SandboxState::new(policy.config()),
        }
        self.runtime.host.inner.reset(&self.state.config, vfs);
        self.runtime.rng = ptl_rt::builtins::rng::Philox::new(policy.seed);
        if self.next_call.get() != 1 {
            self.records.borrow_mut().clear();
            self.next_call.set(1);
        }
    }

    /// Run `c` inline with the sandbox installed; `None` when the run panicked.
    fn run(&mut self, policy: &SandboxPolicy, vfs: &VirtualFs, c: &CompiledInner, local: &Local, timed: bool) -> Option<Run> {
        if self.poisoned {
            *self = RunCore::new(policy, vfs, &self.tools.clone());
        }
        self.reset(policy, vfs);
        self.poisoned = true;
        let state = &self.state;
        let runtime = &mut self.runtime;
        let buffers = &mut self.buffers;
        let run = catch_unwind(AssertUnwindSafe(|| {
            let _guard = rt_sandbox::attach_ref(state);
            if let Err(error) = c.facts.check(&policy.capabilities, c.offset, c.map.as_deref()) {
                return Run { error: Some(error), ..Run::failed() };
            }
            run_program(policy, c, local, state, runtime, Some(buffers), true, timed, None)
        }))
        .ok()?;
        self.poisoned = false;
        Some(run)
    }

    /// Execute `self.last_fast` directly without `CompiledInner`/`Local`/`Hir` or JIT setup.
    fn run_last_fast(&mut self, policy: &SandboxPolicy, vfs: &VirtualFs, timed: bool) -> Option<Run> {
        if self.poisoned {
            let saved = self.last_fast.take();
            *self = RunCore::new(policy, vfs, &self.tools.clone());
            self.last_fast = saved;
        }
        self.reset(policy, vfs);
        self.poisoned = true;
        let slot = self.last_fast.as_ref().expect("last_fast populated");
        let state = &self.state;
        let runtime = &mut self.runtime;
        let buffers = &mut self.buffers;
        let program = &slot.fast.program;
        let result_slot = slot.fast.result_slot;
        let source = &slot.source;
        let truthy = slot.dialect == Dialect::Python;
        let run = catch_unwind(AssertUnwindSafe(|| {
            let _guard = rt_sandbox::attach_ref(state);
            if timed {
                state.start_clock();
            }
            let (vm_res, result) = {
                let mut vm = ptl_vm::Vm::with_buffers(program, std::mem::take(buffers));
                vm.max_depth = 1000;
                vm.truthy = truthy;
                let vm_res = vm.run(runtime);
                let result = result_slot.and_then(|s| vm.global(s).cloned());
                *buffers = vm.into_buffers();
                (vm_res, result)
            };
            let elapsed = if timed { state.elapsed() } else { Duration::ZERO };
            let (exit_code, error) = match vm_res {
                Ok(code) => (code, None),
                Err(e) => {
                    let d = crate::vm::yukon::diagnostic(e, source);
                    (1, Some(SandboxError::from_diag(&d, 0)))
                }
            };
            let tripped = if error.is_some() { rt_sandbox::tripped() } else { None };
            let error = match (error, tripped) {
                (Some(mut e), Some(t)) if e.code != t.code && (rt_sandbox::is_limit_code(t.code) || t.code == rt_sandbox::CAPABILITY_DENIED) => {
                    e.code = t.code.into();
                    e.message = t.msg;
                    e.hint = t.hint;
                    Some(e)
                }
                (e, _) => e,
            };
            if truthy && error.as_ref().is_some_and(python_decides) {
                let full = slot.full.get_or_init(|| rt_sandbox::outside(|| ptl_py::compile_with(source, &slot.inputs)).map_err(|e| python_syntax_error(&e)));
                drop(result);
                runtime.host.again();
                return match full {
                    Ok(p) => run_python(p, policy, state, &mut runtime.host, timed),
                    Err(e) => Run { error: Some(e.clone()), ..Run::failed() },
                };
            }
            let result = match (&error, result) {
                (None, Some(v)) if !v.is_none() => Some(v),
                _ => None,
            };
            Run { exit_code, error, result, result_json: None, stderr: String::new(), elapsed, native_calls: 0 }
        }))
        .ok()?;
        self.poisoned = false;
        Some(run)
    }

    fn finish_receipt(&mut self, policy: &SandboxPolicy, run: Option<Run>, sha: &str) -> ExecutionReceipt {
        let records = if self.next_call.get() != 1 { std::mem::take(&mut *self.records.borrow_mut()) } else { Vec::new() };
        let Some(run) = run else {
            let mut r = receipt(&self.state, Outcome::default(), records, sha, policy.deterministic);
            r.ok = false;
            r.exit_code = 70;
            r.error = Some(SandboxError::new("I799", "the sandbox stopped without a result"));
            return r;
        };
        let host = &mut self.runtime.host.inner;
        let (written, files) = if host.vfs.is_dirty() {
            let w = host.vfs.written();
            let f = w.iter().filter_map(|n| host.vfs.get(n).map(|b| (n.clone(), b.to_vec()))).collect();
            (w, f)
        } else {
            (Vec::new(), BTreeMap::new())
        };
        let stdout = if host.stdout.is_empty() { String::new() } else { std::mem::take(&mut host.stdout) };
        receipt_inline(&self.state, run, stdout, written, files, records, sha, policy.deterministic)
    }

    /// Run `self.last_fast` and build a full receipt.
    fn receipt_last_fast(&mut self, policy: &SandboxPolicy, vfs: &VirtualFs) -> ExecutionReceipt {
        let run = self.run_last_fast(policy, vfs, true);
        let slot = self.last_fast.as_mut().expect("last_fast populated");
        if slot.source_sha256.is_empty() {
            slot.source_sha256 = rt_sandbox::sha256_hex(slot.source.as_bytes());
        }
        let sha = slot.source_sha256.clone();
        self.finish_receipt(policy, run, &sha)
    }

    /// Run `self.last_fast` returning only the value on clean success (zero sha256/receipt/clock),
    /// or a full `ExecutionReceipt` on any error or non-zero exit.
    fn value_or_receipt_last_fast(&mut self, policy: &SandboxPolicy, vfs: &VirtualFs) -> Result<(Value, Option<String>), ExecutionReceipt> {
        let run = self.run_last_fast(policy, vfs, false);
        if let Some(ref r) = run {
            if r.error.is_none() && r.exit_code == 0 {
                return Ok(plain_result(run.unwrap()));
            }
        }
        let slot = self.last_fast.as_mut().expect("last_fast populated");
        if slot.source_sha256.is_empty() {
            slot.source_sha256 = rt_sandbox::sha256_hex(slot.source.as_bytes());
        }
        let sha = slot.source_sha256.clone();
        Err(self.finish_receipt(policy, run, &sha))
    }

    /// A full receipt (the one [`Sandbox::eval`] gives).
    fn receipt(&mut self, policy: &SandboxPolicy, vfs: &VirtualFs, c: &CompiledInner, local: &Local) -> ExecutionReceipt {
        let run = self.run(policy, vfs, c, local, true);
        self.finish_receipt(policy, run, &c.source_sha256)
    }

    /// Value on clean success (zero receipt/JSON/clock), or a full `ExecutionReceipt` on failure.
    fn value_or_receipt(&mut self, policy: &SandboxPolicy, vfs: &VirtualFs, c: &CompiledInner, local: &Local) -> Result<(Value, Option<String>), ExecutionReceipt> {
        let run = self.run(policy, vfs, c, local, false);
        if let Some(ref r) = run {
            if r.error.is_none() && r.exit_code == 0 {
                return Ok(plain_result(run.unwrap()));
            }
        }
        Err(self.finish_receipt(policy, run, &c.source_sha256))
    }

    /// Only the result value (no receipt, no JSON).
    fn value(&mut self, policy: &SandboxPolicy, vfs: &VirtualFs, c: &CompiledInner, local: &Local) -> Result<(Value, Option<String>), SandboxError> {
        let run = self.run(policy, vfs, c, local, false);
        let Some(run) = run else {
            return Err(SandboxError::new("I799", "the sandbox stopped without a result"));
        };
        if let Some(e) = run.error {
            return Err(e);
        }
        if run.exit_code != 0 {
            return Err(SandboxError::new(EXIT_CODE, format!("the program exited with code {}", run.exit_code)));
        }
        Ok(plain_result(run))
    }
}

#[inline]
fn plain_result(run: Run) -> (Value, Option<String>) {
    let v = match run.result {
        None => Value::None,
        // The receipt's result is the value as it leaves the sandbox: plain data, copied.
        Some(v @ (Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Str(_))) => v,
        Some(v) => pack(v).map(unpack).unwrap_or(Value::None),
    };
    (v, run.result_json)
}

/// [`SandboxError::code`] of [`SandboxRunner::run_value`] for a program that called `exit(n)`
/// with `n != 0` (the receipt reports it as `exit_code` without an error).
pub const EXIT_CODE: &str = "EXIT";

/// Runs compiled programs again and again on one thread with almost no setup: the sandbox
/// state, host, runtime and tool handler are made once and reset in place before every run
/// (see [`Sandbox::runner`]). Every run is as isolated as [`Sandbox::eval_compiled`]: same
/// policy, capabilities and budgets, a fresh view of the virtual files and inputs, empty
/// output, a reseeded RNG, and no globals, files, output, faults or tool records carried over.
pub struct SandboxRunner {
    sandbox: Sandbox,
}

impl SandboxRunner {
    /// The full receipt ([`Sandbox::eval_compiled`] gives the same one).
    pub fn run(&mut self, program: &CompiledProgram) -> ExecutionReceipt {
        self.sandbox.eval_compiled(program)
    }

    /// Check, compile, and run `source` on this reusable runner, returning a full receipt.
    pub fn eval(&mut self, source: &str) -> ExecutionReceipt {
        self.sandbox.eval(source)
    }

    /// Check, compile, and run `source`, returning only its result value on clean success
    /// (skipping receipt, JSON, SHA-256, and wall-clock work), or the full [`ExecutionReceipt`]
    /// on any error or non-zero exit code.
    pub fn eval_value_or_receipt(&mut self, source: &str) -> Result<Value, ExecutionReceipt> {
        self.eval_json_or_receipt(source).map(|r| r.0)
    }

    /// [`SandboxRunner::eval_value_or_receipt`] with the JSON [`SandboxRunner::run_value_json`] gives.
    pub fn eval_json_or_receipt(&mut self, source: &str) -> Result<(Value, Option<String>), ExecutionReceipt> {
        let sb = &mut self.sandbox;
        if !stack::inline_ok() || sb.input_error.is_some() {
            let r = sb.eval(source);
            return if r.ok { Ok(r.into_value()) } else { Err(r) };
        }
        let hash = fnv1a64(source.as_bytes());
        if let Some(core) = sb.core.as_mut() {
            if core.match_fast(sb.policy.dialect, hash, source, &sb.inputs).is_some() {
                return core.value_or_receipt_last_fast(&sb.policy, &sb.vfs);
            }
        }
        if let Some((compiled, local)) = cache::get_eval(sb.policy.dialect, sb.policy.jit, hash, source, &sb.inputs, &sb.vfs) {
            let core = sb.core.get_or_insert_with(|| Box::new(RunCore::new(&sb.policy, &sb.vfs, &sb.tools)));
            return core.value_or_receipt(&sb.policy, &sb.vfs, &compiled, &local);
        }
        if let Some(fast) = crate::fast_expr::try_compile(source, sb.policy.dialect, &sb.inputs) {
            let core = sb.core.get_or_insert_with(|| Box::new(RunCore::new(&sb.policy, &sb.vfs, &sb.tools)));
            core.set_last_fast(sb.policy.dialect, hash, source, &sb.inputs, fast);
            return core.value_or_receipt_last_fast(&sb.policy, &sb.vfs);
        }
        match sb.compile_parts(source) {
            Ok((compiled, local)) => {
                let local = Rc::new(local);
                if !compiled.real_imports {
                    cache::insert_eval(compiled.clone(), local.clone());
                }
                let core = sb.core.get_or_insert_with(|| Box::new(RunCore::new(&sb.policy, &sb.vfs, &sb.tools)));
                core.value_or_receipt(&sb.policy, &sb.vfs, &compiled, &local)
            }
            Err(r) => Err(r),
        }
    }

    /// Check, compile, and run `source`, returning only its result value or [`SandboxError`].
    pub fn eval_value(&mut self, source: &str) -> Result<Value, SandboxError> {
        self.eval_value_or_receipt(source).map_err(|r| match r.error {
            Some(e) => e,
            None => SandboxError::new(EXIT_CODE, format!("the program exited with code {}", r.exit_code)),
        })
    }

    /// Only the result: the value of the last top-level expression (else of a global
    /// `result`; `None` when there is neither), or the error. No receipt and no JSON are made,
    /// but every capability and budget holds exactly as in [`SandboxRunner::run`]. A program
    /// that calls `exit(n)` with `n != 0` gives an error with code [`EXIT_CODE`].
    pub fn run_value(&mut self, program: &CompiledProgram) -> Result<Value, SandboxError> {
        self.run_value_json(program).map(|r| r.0)
    }

    /// [`SandboxRunner::run_value`] with the result as JSON when that says more than the
    /// value: an integer that does not fit an `i64` is text in a [`Value`] and a number in JSON.
    pub fn run_value_json(&mut self, program: &CompiledProgram) -> Result<(Value, Option<String>), SandboxError> {
        let sb = &mut self.sandbox;
        let inner = &program.inner;
        if !sb.compatible(inner) || !stack::inline_ok() {
            let r = sb.eval_compiled(program);
            return match r.error {
                Some(e) => Err(e),
                None if r.exit_code != 0 => Err(SandboxError::new(EXIT_CODE, format!("the program exited with code {}", r.exit_code))),
                None => Ok(r.into_value()),
            };
        }
        let core = sb.core.get_or_insert_with(|| Box::new(RunCore::new(&sb.policy, &sb.vfs, &sb.tools)));
        let local = core.local_for(inner)?;
        core.value(&sb.policy, &sb.vfs, inner, &local)
    }

    /// The policy every run uses.
    pub fn policy(&self) -> &SandboxPolicy {
        self.sandbox.policy()
    }

    /// Register a synchronous host tool (as [`Sandbox::register_tool`]).
    pub fn register_tool(
        &mut self,
        name: &str,
        handler: impl FnMut(&[Value], &[(String, Value)]) -> Result<Value, String> + 'static,
    ) -> &mut Self {
        self.sandbox.register_tool(name, handler);
        self
    }
}

/// Fast inline receipt builder: avoids `pack`/`unpack` round-trip for plain scalar results.
#[allow(clippy::too_many_arguments)]
fn receipt_inline(
    state: &SandboxState,
    run: Run,
    stdout: String,
    written: Vec<String>,
    files: BTreeMap<String, Vec<u8>>,
    tool_calls: Vec<ToolCallRecord>,
    source_sha256: &str,
    deterministic: bool,
) -> ExecutionReceipt {
    let u = state.counters();
    let result = match run.result {
        None => None,
        Some(v @ (Value::Int(_) | Value::Float(_) | Value::Bool(_) | Value::Str(_))) => Some(v),
        Some(v) => pack(v).ok().map(unpack),
    };
    let result_json = run.result_json.unwrap_or_else(|| result.as_ref().map_or_else(|| "null".into(), value_json));
    let error = run.error;
    let exit_code = match &error {
        Some(e) if e.is_limit() => 4,
        Some(_) => 1,
        None => run.exit_code,
    };
    ExecutionReceipt {
        ok: error.is_none() && exit_code == 0,
        exit_code,
        result,
        result_json,
        stdout,
        stderr: run.stderr,
        error,
        fuel_used: u.fuel_used,
        memory_peak_bytes: u.memory_peak_bytes,
        elapsed_ms: run.elapsed.as_secs_f64() * 1000.0,
        deterministic,
        source_sha256: source_sha256.into(),
        tool_calls,
        capabilities_denied: u.capabilities_denied,
        virtual_files_written: written,
        files,
        native_calls: run.native_calls,
    }
}

/// The receipt of a finished execution.
fn receipt(state: &SandboxState, o: Outcome, tool_calls: Vec<ToolCallRecord>, source_sha256: &str, deterministic: bool) -> ExecutionReceipt {
    let u = state.counters();
    let result = o.result.map(unpack);
    let result_json = o.result_json.unwrap_or_else(|| result.as_ref().map_or("null".into(), value_json));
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
        stderr: o.stderr,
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
    /// Compiled via `fast_expr` (cross-thread rebuilds take the same direct path).
    fast: bool,
    /// Whether top-level loops were lifted/outlined for JIT compilation.
    #[cfg_attr(not(feature = "jit"), allow(dead_code))]
    lift_jit: bool,
    /// Policy `jit` value used when compiling this entry.
    jit_checked: bool,
    /// Python dialect: which engine runs it.
    py: Option<PyPlan>,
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
    /// The global that holds the result: the captured last expression, else `result`.
    result_slot: Option<usize>,
    /// Whether this program defines any callable user function (`program.functions.len() > 1`).
    /// When false, the JIT tier can never execute and is skipped completely.
    #[cfg_attr(not(feature = "jit"), allow(dead_code))]
    has_functions: bool,
}

impl Local {
    fn new(hir: crate::yukon::hir::Hir, program: ptl_vm::Program, capture: bool) -> Self {
        let wanted = if capture { RESULT_NAME } else { "result" };
        let result_slot = program.globals.iter().position(|n| n == wanted);
        let has_functions = program.functions.len() > 1;
        Local {
            #[cfg(feature = "jit")]
            tier: RefCell::new(None),
            program: Box::new(program),
            hir: Box::new(hir),
            result_slot,
            has_functions,
        }
    }

    /// Nothing to run on the typed engine.
    fn empty() -> Self {
        let program = ptl_vm::Program { functions: vec![], globals: vec![], entry: 0, tests: vec![] };
        Self::from_fast(crate::fast_expr::FastProgram { program, capture: false, result_slot: None })
    }

    fn from_fast(fast: crate::fast_expr::FastProgram) -> Self {
        let empty_hir = crate::yukon::hir::Hir {
            program: crate::yukon::ast::Program { body: Vec::new() },
            resolution: crate::yukon::resolver::Resolution::default(),
            bindings: Vec::new(),
            expressions: std::collections::HashMap::new(),
            expected: std::collections::HashMap::new(),
            boundary_guards: Vec::new(),
            shapes: crate::yukon::shapes::ShapeAnalysis::default(),
        };
        Local {
            #[cfg(feature = "jit")]
            tier: RefCell::new(None),
            program: Box::new(fast.program),
            hir: Box::new(empty_hir),
            result_slot: fast.result_slot,
            has_functions: false,
        }
    }
}

/// Check and compile the stored text again on this thread (no repair rounds).
fn rebuild(c: &CompiledInner) -> Result<Local, SandboxError> {
    if c.py.as_ref().is_some_and(|p| !p.typed.load(Ordering::Relaxed)) {
        return Ok(Local::empty());
    }
    if c.fast {
        if let Some(fast) = crate::fast_expr::try_compile(&c.source, c.dialect, &c.inputs) {
            return Ok(Local::from_fast(fast));
        }
    }
    let imports = &c.imports;
    let mut loader = |p: &std::path::Path| -> Result<String, String> {
        let path = rt_sandbox::normalize_path(&p.to_string_lossy());
        match imports.iter().find(|(n, _)| *n == path) {
            Some((_, b)) => String::from_utf8(b.clone()).map_err(|_| format!("{path} is not UTF-8")),
            None => Err(format!("R222 capability denied: import of {path} (not in the virtual filesystem)")),
        }
    };
    let is_py = c.dialect == Dialect::Python;
    let opts = crate::yukon::SandboxCheckOpts {
        canonical: is_py,
        python: is_py,
        capture_after_line: c.capture.then_some(c.offset),
        skip_warnings: true,
    };
    let (checked, _) = crate::yukon::check_typed_sandbox(&c.text, SANDBOX_FILE, opts, &mut loader);
    if let Some(d) = checked.diags.iter().find(|d| d.is_error()) {
        return Err(sandbox_error(d, c.offset, c.map.as_deref()));
    }
    #[cfg(feature = "jit")]
    let hir = if c.lift_jit {
        let wanted = if c.capture { RESULT_NAME } else { "result" };
        crate::jit::tier::sandbox_module_function(&checked.hir, &c.text, SANDBOX_FILE, Some(wanted))
            .unwrap_or(checked.hir)
    } else {
        checked.hir
    };
    #[cfg(not(feature = "jit"))]
    let hir = checked.hir;
    let program = crate::vm::yukon::compile_hir_untracked(&hir, &c.text, SANDBOX_FILE)
        .map_err(|d| sandbox_error(&d, c.offset, c.map.as_deref()))?;
    Ok(Local::new(hir, program, c.capture))
}

/// Per-thread bytecode of recently run compiled programs (bytecode holds `Rc`s, so each
/// thread builds its own). Small and most-recent-first; a dropped program leaves the cache
/// of the thread that drops it.
mod cache {
    use super::{fnv1a64, CompiledInner, Dialect, Local};
    use ptl_rt::sandbox::VirtualFs;
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    // As large as the `potato code-mode` compiled cache, so its hits never rebuild bytecode.
    const CAPACITY: usize = 64;
    const EVAL_CAPACITY: usize = 64;
    const EVAL_MAX_SOURCE_BYTES: usize = 256 << 10;
    const EVAL_MAX_TOTAL_BYTES: usize = 2 << 20;

    struct EvalEntry {
        hash: u64,
        compiled: Arc<CompiledInner>,
        local: Rc<Local>,
        bytes: usize,
    }

    struct EvalCache {
        entries: Vec<EvalEntry>,
        total_bytes: usize,
    }

    impl EvalCache {
        const fn new() -> Self {
            Self { entries: Vec::new(), total_bytes: 0 }
        }
    }

    thread_local! {
        static LOCALS: RefCell<Vec<(u64, Rc<Local>)>> = const { RefCell::new(Vec::new()) };
        static EVALS: RefCell<EvalCache> = const { RefCell::new(EvalCache::new()) };
    }

    pub(super) fn next_id() -> u64 {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        NEXT.fetch_add(1, Ordering::Relaxed)
    }
    pub(super) fn get(id: u64) -> Option<Rc<Local>> {
        LOCALS.with(|c| {
            let mut c = c.borrow_mut();
            let i = c.iter().position(|(k, _)| *k == id)?;
            let l = c[i].1.clone();
            if i != 0 {
                let e = c.remove(i);
                c.insert(0, e);
            }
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
    /// Source-keyed LRU lookup for `Sandbox::eval`: matches dialect, full source bytes,
    /// inputs, and exact contents of all imported virtual files (never caches host imports).
    pub(super) fn get_eval(
        dialect: Dialect,
        jit: bool,
        hash: u64,
        source: &str,
        inputs: &[(String, String)],
        vfs: &VirtualFs,
    ) -> Option<(Arc<CompiledInner>, Rc<Local>)> {
        if source.len() > EVAL_MAX_SOURCE_BYTES {
            return None;
        }
        EVALS.with(|c| {
            let mut c = c.borrow_mut();
            let i = c.entries.iter().position(|e| {
                if e.hash != hash {
                    return false;
                }
                let ci = &e.compiled;
                ci.dialect == dialect
                    && (ci.fast || ci.jit_checked == jit)
                    && ci.source.len() == source.len()
                    && ci.source == source
                    && ci.inputs == inputs
                    && !ci.real_imports
                    && ci.imports.iter().all(|(path, bytes)| vfs.get(path) == Some(bytes.as_slice()))
            })?;
            let hit = (c.entries[i].compiled.clone(), c.entries[i].local.clone());
            if i != 0 {
                let entry = c.entries.remove(i);
                c.entries.insert(0, entry);
            }
            Some(hit)
        })
    }
    pub(super) fn insert_eval(compiled: Arc<CompiledInner>, local: Rc<Local>) {
        let bytes = compiled.source.len() + compiled.text.len();
        if compiled.source.len() > EVAL_MAX_SOURCE_BYTES || bytes > EVAL_MAX_TOTAL_BYTES || compiled.real_imports {
            return;
        }
        let hash = fnv1a64(compiled.source.as_bytes());
        let mut evicted: Vec<EvalEntry> = Vec::new();
        EVALS.with(|c| {
            let mut c = c.borrow_mut();
            if let Some(i) = c.entries.iter().position(|e| {
                e.hash == hash
                    && e.compiled.dialect == compiled.dialect
                    && e.compiled.source == compiled.source
                    && e.compiled.inputs == compiled.inputs
                    && e.compiled.imports == compiled.imports
            }) {
                let old = c.entries.remove(i);
                c.total_bytes = c.total_bytes.saturating_sub(old.bytes);
                evicted.push(old);
            }
            c.total_bytes += bytes;
            c.entries.insert(0, EvalEntry { hash, compiled, local, bytes });
            while c.entries.len() > EVAL_CAPACITY || (c.total_bytes > EVAL_MAX_TOTAL_BYTES && c.entries.len() > 1) {
                if let Some(old) = c.entries.pop() {
                    c.total_bytes = c.total_bytes.saturating_sub(old.bytes);
                    evicted.push(old);
                }
            }
        });
        drop(evicted);
    }
}

/// Effects a program declares rather than calls, found once at compile time and checked
/// against the policy of every run: `extern` FFI, `os.environ`, and thread primitives.
#[derive(Default)]
struct StaticFacts {
    /// (position, symbol) of the first `extern` declaration.
    extern_fn: Option<(crate::yukon::ast::Pos, String)>,
    /// The first use of `os.environ`.
    environ: Option<crate::yukon::ast::Pos>,
    /// Whether the program references thread primitives (`spawn`, `par_map`, `par_for`).
    uses_threads: bool,
}

impl StaticFacts {
    fn of(checked: &crate::yukon::TypedProgram) -> Self {
        let extern_fn = checked.hir.program.body.iter().find_map(|s| crate::ffi::declared(s).map(|sig| (s.pos, sig.symbol.to_string())));
        let mut names: Vec<_> = checked.hir.resolution.builtins.iter().filter(|(_, n)| **n == "os.environ").map(|(p, _)| *p).collect();
        names.sort_by_key(|p| (p.line, p.col));
        let uses_threads = checked
            .hir
            .resolution
            .builtins
            .values()
            .any(|n| matches!(*n, "spawn" | "par_map" | "par_for"));
        StaticFacts { extern_fn, environ: names.first().copied(), uses_threads }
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

/// Where sandboxed programs run. Nothing a program does recurses without a bound on the native
/// stack: values drop iteratively, walks over nested values stop at `ptl_rt::nest::MAX_DEPTH`
/// levels, VM re-entry through callbacks stops with R208 before the stack runs low, and the
/// parsers stop deep expressions and blocks with E100. So [`Sandbox::eval`] runs on the caller's
/// own thread whenever it has [`INLINE_STACK_BYTES`] of stack left (a main thread; in release
/// builds any default Rust thread too); a caller with less gets a worker thread with an 8 MiB
/// stack, as sessions do. WebAssembly has no threads and cannot tell: it always runs inline.
mod stack {
    /// The stack of session and fallback worker threads.
    pub(super) const WORKER_BYTES: usize = 8 << 20;

    /// Whether this thread has room to run a program inline.
    pub(super) fn inline_ok() -> bool {
        match ptl_rt::stack::remaining() {
            Some(r) => r >= super::INLINE_STACK_BYTES,
            None => cfg!(target_arch = "wasm32"),
        }
    }
}

/// The least native stack a caller must have left for [`Sandbox::eval`] to run inline: enough
/// for the deepest source the parsers accept (100 nested blocks) and the deepest value walk.
/// Debug builds have frames several times larger.
pub const INLINE_STACK_BYTES: usize = if cfg!(debug_assertions) { 4 << 20 } else { 1 << 20 };

// ---------------------------------------------------------------------------------------------
// sessions

/// What a session did since the last call.
pub enum SessionStep {
    /// The program called a tool the host must answer with `resume` or `resume_error`.
    /// Keyword arguments, if any, are one dict at the end of `args`.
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
                Event::Tool { name, args, kwargs, stdout } => {
                    let call_id = self.next_id;
                    self.next_id += 1;
                    self.stdout_so_far = stdout;
                    let args: Vec<Value> = args.into_iter().map(unpack).collect();
                    let kwargs: Vec<(String, Value)> = kwargs.into_iter().map(|(k, v)| (k, unpack(v))).collect();
                    let args_sha256 = tool_args_sha256(&args, &kwargs);
                    self.pending = Some((call_id, name.clone(), args_sha256));
                    let has_handler = self.tools.borrow().contains_key(&name);
                    let reply = if has_handler && !self.suspend.contains(&name) {
                        let r = {
                            let mut tools = self.tools.borrow_mut();
                            let f = tools.get_mut(&name).unwrap();
                            f(&args, &kwargs)
                        };
                        r.map_err(|m| ("R218", m))
                    } else if self.answer_unknown {
                        Err((rt_sandbox::CAPABILITY_DENIED, format!("capability denied: no host tool `{name}` is registered")))
                    } else {
                        let args = with_keywords(args, &kwargs);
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
            stderr: String::new(),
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
    /// Python dialect in a workspace: the names and imports earlier turns left.
    known: Option<Arc<crate::py_dialect::Known>>,
    /// Prelude lines (1-based, inclusive) whose top-level statements are checked but not
    /// compiled: a workspace's typed declarations of variables it seeds before the run.
    skip: Option<(usize, usize)>,
}

enum Event {
    Ready,
    Tool { name: String, args: Vec<Packet>, kwargs: Vec<(String, Packet)>, stdout: String },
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
    result_json: Option<String>,
    stdout: String,
    stderr: String,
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
        let plain = |v: &Value| {
            pack(v.clone()).map_err(|f| Fault::new("R221", format!("tool `{name}`: {}", f.msg)).with_hint("pass plain data (numbers, text, lists, dicts) to host tools"))
        };
        let args = args.iter().map(plain).collect::<Result<Vec<_>, _>>()?;
        let kwargs = kwargs.iter().map(|(k, v)| Ok((k.clone(), plain(v)?))).collect::<Result<Vec<_>, Fault>>()?;
        let stdout = view.borrow().clone();
        if events.send(Event::Tool { name: name.into(), args, kwargs, stdout }).is_err() {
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

/// Check and compile a job on this thread (always builds full HIR; used by workspaces & sessions).
fn compile_job(job: &Job) -> Result<(Arc<CompiledInner>, Local), SandboxError> {
    compile_borrowed(
        &job.source,
        &job.prelude,
        job.prelude_lines,
        &job.inputs,
        &job.policy,
        &job.vfs,
        job.known.as_deref(),
        job.skip,
    )
}

/// Like `compile_job`, using the direct expression fast path when no workspace prelude/skip is active.
fn compile_job_or_fast(job: &Job) -> Result<(Arc<CompiledInner>, Local), SandboxError> {
    if job.known.is_none() && job.skip.is_none() {
        if let Some(fast) = crate::fast_expr::try_compile(&job.source, job.policy.dialect, &job.inputs) {
            let inner = Arc::new(CompiledInner {
                id: cache::next_id(),
                source: job.source.clone(),
                source_sha256: rt_sandbox::sha256_hex(job.source.as_bytes()),
                dialect: job.policy.dialect,
                inputs: job.inputs.clone(),
                text: job.source.clone(),
                offset: 0,
                capture: fast.capture,
                map: None,
                imports: Vec::new(),
                real_imports: false,
                facts: StaticFacts::default(),
                fast: true,
                lift_jit: false,
                jit_checked: true,
                py: (job.policy.dialect == Dialect::Python).then(PyPlan::typed),
            });
            return Ok((inner, Local::from_fast(fast)));
        }
    }
    compile_job(job)
}

#[allow(clippy::too_many_arguments)]
fn compile_borrowed(
    source: &str,
    prelude: &str,
    prelude_lines: usize,
    inputs: &[(String, String)],
    policy: &SandboxPolicy,
    vfs: &VirtualFs,
    known: Option<&crate::py_dialect::Known>,
    skip: Option<(usize, usize)>,
) -> Result<(Arc<CompiledInner>, Local), SandboxError> {
    if policy.dialect == Dialect::Python && known.is_none() && skip.is_none() {
        let full = ptl_py::compile_unless_typed(source, inputs).map_err(|e| python_syntax_error(&e))?;
        if let Some(p) = full {
            return Ok(full_python(source, inputs, policy, p));
        }
        // The checker knows less than Python: what it refuses runs on the full engine.
        return compile_typed(source, prelude, prelude_lines, inputs, policy, vfs, known, skip).or_else(|_| {
            let p = ptl_py::compile_with(source, inputs).map_err(|e| python_syntax_error(&e))?;
            Ok(full_python(source, inputs, policy, p))
        });
    }
    compile_typed(source, prelude, prelude_lines, inputs, policy, vfs, known, skip)
}

/// A program that only the full Python engine runs.
fn full_python(source: &str, inputs: &[(String, String)], policy: &SandboxPolicy, p: ptl_py::Program) -> (Arc<CompiledInner>, Local) {
    let inner = Arc::new(CompiledInner {
        id: cache::next_id(),
        source: source.into(),
        source_sha256: rt_sandbox::sha256_hex(source.as_bytes()),
        dialect: Dialect::Python,
        inputs: inputs.to_vec(),
        text: String::new(),
        offset: 0,
        capture: false,
        map: None,
        imports: Vec::new(),
        real_imports: false,
        facts: StaticFacts::default(),
        fast: false,
        lift_jit: false,
        jit_checked: policy.jit,
        py: Some(PyPlan::full(p)),
    });
    (inner, Local::empty())
}

#[allow(clippy::too_many_arguments)]
fn compile_typed(
    source: &str,
    prelude: &str,
    prelude_lines: usize,
    inputs: &[(String, String)],
    policy: &SandboxPolicy,
    vfs: &VirtualFs,
    known: Option<&crate::py_dialect::Known>,
    skip: Option<(usize, usize)>,
) -> Result<(Arc<CompiledInner>, Local), SandboxError> {
    let mut prepared = prepare_borrowed(source, prelude, prelude_lines, policy, vfs, known)?;
    if let Some((first, last)) = skip {
        prepared.checked.hir.program.body.retain(|s| !(first..=last).contains(&(s.pos.line as usize)));
    }
    let facts = StaticFacts::of(&prepared.checked);
    #[cfg(feature = "jit")]
    let (hir, lift_jit) = if policy.jit
        && skip.is_none()
        && known.is_none()
        && prepared.checked.hir.program.body.iter().any(|s| {
            matches!(
                s.kind,
                crate::yukon::ast::StmtKind::For { .. } | crate::yukon::ast::StmtKind::While { .. }
            )
        }) {
        let wanted = if prepared.capture { RESULT_NAME } else { "result" };
        match crate::jit::tier::sandbox_module_function(&prepared.checked.hir, &prepared.source, SANDBOX_FILE, Some(wanted)) {
            Some(lifted) => (lifted, true),
            None => (prepared.checked.hir, false),
        }
    } else {
        (prepared.checked.hir, false)
    };
    #[cfg(not(feature = "jit"))]
    let (hir, lift_jit) = (prepared.checked.hir, false);
    let program = crate::vm::yukon::compile_hir_untracked(&hir, &prepared.source, SANDBOX_FILE)
        .map_err(|d| sandbox_error(&d, prelude_lines, prepared.map.as_deref()))?;
    let inner = Arc::new(CompiledInner {
        id: cache::next_id(),
        source: source.into(),
        source_sha256: rt_sandbox::sha256_hex(source.as_bytes()),
        dialect: policy.dialect,
        inputs: inputs.to_vec(),
        text: prepared.source,
        offset: prelude_lines,
        capture: prepared.capture,
        map: prepared.map,
        imports: prepared.imports,
        real_imports: prepared.real_imports,
        facts,
        fast: false,
        lift_jit,
        jit_checked: policy.jit,
        py: (policy.dialect == Dialect::Python && known.is_none() && skip.is_none()).then(PyPlan::typed),
    });
    let capture = inner.capture;
    Ok((inner, Local::new(hir, program, capture)))
}

/// Check the program (with inputs and result capture), borrowing policy and virtual FS.
fn prepare_borrowed(
    source: &str,
    prelude: &str,
    offset: usize,
    policy: &SandboxPolicy,
    vfs: &VirtualFs,
    known: Option<&crate::py_dialect::Known>,
) -> Result<Prepared, SandboxError> {
    let real_fs = policy.capabilities.filesystem;
    let mut imports: Vec<(String, Vec<u8>)> = vec![];
    let mut real_imports = false;
    let mut loader = |p: &std::path::Path| -> Result<String, String> {
        let path = p.to_string_lossy();
        if let Some(b) = vfs.get(&path) {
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
    let (checked, text, capture, map) = match policy.dialect {
        Dialect::Yukon => {
            let opts = crate::yukon::SandboxCheckOpts {
                canonical: false,
                python: false,
                capture_after_line: Some(offset),
                skip_warnings: true,
            };
            if prelude.is_empty() {
                let (c, capture) = crate::yukon::check_typed_sandbox(source, SANDBOX_FILE, opts, &mut loader);
                (c, source.to_string(), capture, None)
            } else {
                let text = format!("{prelude}{source}");
                let (c, capture) = crate::yukon::check_typed_sandbox(&text, SANDBOX_FILE, opts, &mut loader);
                (c, text, capture, None)
            }
        }
        Dialect::Python => {
            let opts = crate::yukon::SandboxCheckOpts {
                canonical: true,
                python: true,
                capture_after_line: Some(offset),
                skip_warnings: true,
            };
            let mut last: Option<(Option<String>, bool)> = None;
            let mut check_text = |body: &str| {
                if prelude.is_empty() {
                    let (c, capture) = crate::yukon::check_typed_sandbox(body, SANDBOX_FILE, opts, &mut loader);
                    last = Some((None, capture));
                    c
                } else {
                    let text = format!("{prelude}{body}");
                    let (c, capture) = crate::yukon::check_typed_sandbox(&text, SANDBOX_FILE, opts, &mut loader);
                    last = Some((Some(text), capture));
                    c
                }
            };
            match crate::py_dialect::lower_checked_known(source, SANDBOX_FILE, offset, known, &mut check_text) {
                Ok((lowering, checked)) => {
                    let (prefixed, capture) = last.expect("lower_checked checks at least once");
                    let text = prefixed.unwrap_or_else(|| lowering.text.clone());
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
    Ok(Prepared { checked, source: text, capture, map, imports, real_imports })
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
    let mut host = SandboxHost::new(&state.config, vfs.clone()).with_stdin(&policy.stdin);
    host.tools = Some(tool);
    let mut runtime = Runtime::new(ObservedHost { inner: host, view }, policy.seed);
    let run = run_program(policy, c, local, state, &mut runtime, None, false, true, None);
    let result = run.result.and_then(|v| pack(v).ok());
    let host = runtime.host.inner;
    let written = host.vfs.written();
    let files = written.iter().filter_map(|n| host.vfs.get(n).map(|b| (n.clone(), b.to_vec()))).collect();
    Outcome { exit_code: run.exit_code, result, result_json: run.result_json, stdout: host.stdout, stderr: run.stderr, error: run.error, elapsed: run.elapsed, written, files, native_calls: run.native_calls }
}

/// What the VM decided in one run; the host keeps the output and files.
struct Run {
    exit_code: i32,
    error: Option<SandboxError>,
    /// The result value (`None` after an error, or when it is `None`).
    result: Option<Value>,
    /// `result` as JSON when the engine that made it wrote it (the full Python engine).
    result_json: Option<String>,
    stderr: String,
    elapsed: Duration,
    native_calls: u64,
}

impl Run {
    fn failed() -> Run {
        Run { exit_code: 1, error: None, result: None, result_json: None, stderr: String::new(), elapsed: Duration::ZERO, native_calls: 0 }
    }
}

/// How a program in the Python dialect runs. The typed engine runs the programs for which it
/// gives exactly Python's result (`ptl_py::route`); the full engine runs all others, and also
/// every program that ended with a fault on the typed engine, so faults, messages and big
/// integers are always Python's.
struct PyPlan {
    typed: AtomicBool,
    /// Compiled when first needed, shared between threads.
    full: OnceLock<Result<ptl_py::Program, SandboxError>>,
}

impl PyPlan {
    fn typed() -> Self {
        PyPlan { typed: AtomicBool::new(true), full: OnceLock::new() }
    }
    fn full(p: ptl_py::Program) -> Self {
        PyPlan { typed: AtomicBool::new(false), full: OnceLock::from(Ok(p)) }
    }
    fn program(&self, source: &str, inputs: &[(String, String)]) -> Result<&ptl_py::Program, SandboxError> {
        self.full.get_or_init(|| rt_sandbox::outside(|| ptl_py::compile_with(source, inputs)).map_err(|e| python_syntax_error(&e))).as_ref().map_err(Clone::clone)
    }
}

fn python_syntax_error(e: &ptl_py::CompileError) -> SandboxError {
    let mut x = SandboxError::new("E100", format!("{}: {}", e.kind, e.message));
    x.line = e.line as usize;
    x.col = e.col as usize;
    x
}

/// True when the full engine must decide what a fault of the typed engine means in Python.
fn python_decides(e: &SandboxError) -> bool {
    !e.is_limit() && !e.is_capability_denied()
}

/// Run a Python program on the full engine. The sandbox is installed on this thread.
fn run_python(p: &ptl_py::Program, policy: &SandboxPolicy, state: &SandboxState, host: &mut ObservedHost, timed: bool) -> Run {
    if timed {
        state.start_clock();
    }
    let before = if timed { state.elapsed() } else { Duration::ZERO };
    let was = ptl_py::allow_jit(policy.jit);
    let o = ptl_py::run(p, host, &[], policy.seed);
    ptl_py::allow_jit(was);
    python_run(o, if timed { state.elapsed().saturating_sub(before) } else { Duration::ZERO })
}

/// What the full engine reports, as a run.
fn python_run(o: ptl_py::Outcome, elapsed: Duration) -> Run {
    let error = o.failure.map(|f| SandboxError {
        code: f.code.into(),
        message: f.message,
        hint: f.hint,
        line: f.line as usize,
        col: f.col as usize,
        symbol: None,
        traceback: (!f.traceback.is_empty()).then_some(f.traceback),
    });
    let result_json = o.result.is_some().then_some(o.result_json);
    Run { exit_code: o.exit, error, result: o.result, result_json, stderr: o.stderr, elapsed, native_calls: 0 }
}

/// Globals a workspace turn hands to the VM before the run and takes back after it.
#[derive(Default)]
struct GlobalIo {
    /// (slot, value) to set before the program starts.
    seed: Vec<(usize, Value)>,
    /// Slots to read after the run.
    capture: Vec<usize>,
    /// The values of `capture` after the run (`None`: never assigned).
    out: Vec<Option<Value>>,
}

/// Run a compiled program on a ready host and runtime (a new VM, on `buffers` when given;
/// JIT code is reused). `fresh`: the state was reset just now, so its clock starts here.
/// `timed`: measure the run's active time (receipts report it). `io`: globals to seed and
/// capture (workspaces).
#[allow(clippy::too_many_arguments)]
fn run_program(
    policy: &SandboxPolicy,
    c: &CompiledInner,
    local: &Local,
    state: &Arc<SandboxState>,
    runtime: &mut Runtime<ObservedHost>,
    mut buffers: Option<&mut ptl_vm::VmBuffers>,
    fresh: bool,
    timed: bool,
    mut io: Option<&mut GlobalIo>,
) -> Run {
    if let Some(plan) = c.py.as_ref().filter(|p| !p.typed.load(Ordering::Relaxed)) {
        if !fresh {
            rt_sandbox::reset_memory();
        }
        return match plan.program(&c.source, &c.inputs) {
            Ok(p) => run_python(p, policy, state, &mut runtime.host, timed),
            Err(e) => Run { error: Some(e), ..Run::failed() },
        };
    }
    let offset = c.offset;
    let program: &ptl_vm::Program = &local.program;
    if policy.capabilities.threads && c.facts.uses_threads {
        crate::vm::threads::install(&c.text, SANDBOX_FILE);
    }
    // A receipt reports the run's time: start the clock now (else the first poll starts it).
    if timed {
        state.start_clock();
    }
    let paused_before = if fresh { Duration::ZERO } else { state.elapsed() };
    // Count the program's own heap and fuel, not the compiler's. When `fresh` is true,
    // `rt_sandbox::attach` just started a zeroed meter on this thread.
    if !fresh {
        rt_sandbox::reset_memory();
    }
    #[allow(unused_mut)]
    let mut native_calls = 0u64;
    // A cached tier keeps its JIT code across runs; a nested run of the same program (a host
    // tool that runs it again) gets a fresh one. Programs without callable user functions skip
    // JIT setup entirely (avoids `Tiered::new` and `Box::new(TierRef)` heap allocations).
    #[cfg(feature = "jit")]
    let use_jit = policy.jit && local.has_functions;
    #[cfg(feature = "jit")]
    let mut cached_tier = if use_jit { local.tier.try_borrow_mut().ok() } else { None };
    #[cfg(feature = "jit")]
    let mut fresh_tier = None;
    let (run, result) = {
        let mut vm = match buffers.as_deref_mut() {
            Some(b) => ptl_vm::Vm::with_buffers(program, std::mem::take(b)),
            None => ptl_vm::Vm::new(program),
        };
        vm.max_depth = 1000;
        vm.truthy = c.dialect == Dialect::Python;
        if let Some(io) = io.as_deref_mut() {
            if !io.seed.is_empty() {
                let n = program.globals.len();
                let mut values = vec![Value::None; n];
                let mut live = vec![false; n];
                for (slot, v) in std::mem::take(&mut io.seed) {
                    if slot < n {
                        values[slot] = v;
                        live[slot] = true;
                    }
                }
                vm.restore_globals(&values, &live);
            }
        }
        #[cfg(feature = "jit")]
        let stats = if !use_jit {
            None
        } else if let Some(slot) = cached_tier.as_deref_mut() {
            let tier = match slot {
                Some(t) => {
                    // Thread workers run native code only when threads are granted.
                    if policy.capabilities.threads {
                        ptl_rt::thread::enable_native();
                    }
                    t
                }
                None => {
                    // SAFETY: `local.program` and `local.hir` are boxed (stable addresses) and
                    // `Local::tier` is declared before them, so the tier drops first.
                    let (p, h): (&'static ptl_vm::Program, &'static crate::yukon::hir::Hir) =
                        unsafe { (&*(&*local.program as *const ptl_vm::Program), &*(&*local.hir as *const crate::yukon::hir::Hir)) };
                    slot.insert(rt_sandbox::uncounted(|| crate::jit::tier::Tiered::new(p, h).with_background(false).with_cache_dir(None)))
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
        let run = vm.run(runtime);
        let result = local.result_slot.and_then(|slot| vm.global(slot).cloned());
        if let Some(io) = io.as_deref_mut() {
            io.out = io.capture.iter().map(|&slot| vm.global(slot).cloned()).collect();
        }
        #[cfg(feature = "jit")]
        if let Some((stats, before)) = stats {
            native_calls = (stats.borrow().native_calls - before) as u64;
        }
        if let Some(b) = buffers {
            *b = vm.into_buffers();
        }
        (run, result)
    };
    let elapsed = if timed { state.elapsed().saturating_sub(paused_before) } else { Duration::ZERO };
    let error_from = |e: ptl_vm::VmFault| {
        let d = crate::vm::yukon::diagnostic(e, &c.text);
        sandbox_error(&d, offset, c.map.as_deref())
    };
    let (exit_code, error) = match run {
        Ok(code) => (code, None),
        Err(e) => (1, Some(error_from(e))),
    };
    // A budget fault reached while unwinding wins over the fault it caused.
    let tripped = if error.is_some() { rt_sandbox::tripped() } else { None };
    let error = match (error, tripped) {
        (Some(mut e), Some(t)) if e.code != t.code && (rt_sandbox::is_limit_code(t.code) || t.code == rt_sandbox::CAPABILITY_DENIED) => {
            e.code = t.code.into();
            e.message = t.msg;
            e.hint = t.hint;
            Some(e)
        }
        (e, _) => e,
    };
    if let (Some(plan), Some(e)) = (&c.py, &error) {
        if python_decides(e) {
            // The next runs start on the full engine at once and report the same numbers.
            plan.typed.store(false, Ordering::Relaxed);
            return match plan.program(&c.source, &c.inputs) {
                Ok(p) => {
                    drop(result);
                    runtime.host.again();
                    run_python(p, policy, state, &mut runtime.host, timed)
                }
                Err(e) => Run { error: Some(e), ..Run::failed() },
            };
        }
    }
    let result = match (&error, result) {
        (None, Some(v)) if !v.is_none() => Some(v),
        _ => None,
    };
    Run { exit_code, error, result, result_json: None, stderr: String::new(), elapsed, native_calls }
}

/// The sandbox host plus (in sessions) a view of its output for suspended receipts.
struct ObservedHost {
    inner: SandboxHost,
    view: Option<Rc<RefCell<String>>>,
}

impl ObservedHost {
    /// Forget the output and the counted work of a first attempt; the clock goes on. The typed
    /// engine runs only Python programs without other effects, so nothing else remains.
    fn again(&mut self) {
        self.inner.stdout = String::new();
        if let Some(v) = &self.view {
            v.borrow_mut().clear();
        }
        rt_sandbox::again();
    }
}

impl Host for ObservedHost {
    fn virtual_files(&mut self) -> Option<Vec<String>> {
        self.inner.virtual_files()
    }
    fn remove_virtual(&mut self, path: &str) -> ptl_rt::RtResult<()> {
        self.inner.remove_virtual(path)
    }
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
    fn with_file_str<R>(&mut self, path: &str, f: impl FnOnce(&str) -> ptl_rt::RtResult<R>) -> ptl_rt::RtResult<R> {
        self.inner.with_file_str(path, f)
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

/// One strict, JIT-free run of `source` and its `ptl.receipt/1` JSON: the browser playground's
/// entry point (`potato_sandbox` in the WebAssembly build). `files` mounts read-only virtual
/// files, given as `path\0text\0path\0text...`; `fuel` of 0 keeps the strict default.
pub fn playground_receipt(source: &str, dialect: Dialect, fuel: u64, files: &str) -> String {
    let fuel = if fuel == 0 { SandboxPolicy::strict().limits.fuel } else { Some(fuel) };
    let mut sb = Sandbox::new(SandboxPolicy::strict().with_dialect(dialect).with_fuel(fuel).with_jit(false));
    let mut parts = files.split('\0');
    while let (Some(path), Some(text)) = (parts.next(), parts.next()) {
        if !path.is_empty() {
            sb = sb.with_read_only_file(path, text.as_bytes().to_vec());
        }
    }
    sb.eval(source).to_json()
}
