//! C ABI for the PotatoLang sandbox (`libptl_sandbox_c`).
//!
//! Every entry point takes and returns JSON text, so any language with a C FFI (Python
//! `ctypes`, Go `cgo`, Ruby, C#, ...) can run untrusted Python 3 or PotatoLang code under hard
//! budgets and get a `ptl.receipt/1` receipt back. See `include/ptl_sandbox.h` for the contract.
//!
//! Memory rules (no allocator is ever shared across the boundary):
//! - Strings this library returns are freed with [`ptl_sandbox_free_string`], never `free`.
//! - Programs from [`ptl_sandbox_compile`] are freed with [`ptl_sandbox_free_program`].
//! - A host tool answers through the `reply` function it is handed; the library copies the text
//!   before `reply` returns, so the caller keeps ownership of its own buffer.
//!
//! No Rust panic crosses the boundary: each entry point catches unwinds and turns them into an
//! error receipt (code `I799`).

use potatolang::sandbox::{value_json, CompiledProgram, Dialect, ExecutionReceipt, Sandbox, SandboxError, SandboxRunner};
use potatolang::sandbox_cli::PolicyArgs;
use ptl_rt::builtins::json::loads;
use ptl_rt::Value;
use std::collections::{BTreeMap, HashMap};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Live heap metering for every program this library runs (memory budgets, R224).
/// It lives in this cdylib only, so it never meets the allocator of `potato` or its tests.
#[global_allocator]
static ALLOC: ptl_rt::sandbox::TrackingAllocator = ptl_rt::sandbox::TrackingAllocator;

/// Code for a malformed request (as `potato code-mode` uses for invalid tool arguments).
const BAD_REQUEST: &str = "A606";
const MAX_MB: u64 = 1 << 20;

/// An opaque compiled program (`PtlCompiledProgram*` in C).
pub struct PtlCompiledProgram {
    program: CompiledProgram,
    sha256: CString,
}

/// An opaque reusable runner (`PtlRunner*` in C): a policy, files, inputs and tools parsed
/// once, plus the sandbox state, host and VM storage that every run resets in place.
pub struct PtlRunner {
    /// Set while a call runs: a second, concurrent (or re-entrant) call is refused instead of
    /// racing, so `inner` has one user at a time.
    busy: AtomicBool,
    inner: std::cell::UnsafeCell<RunnerInner>,
}

struct RunnerInner {
    request: Request,
    runner: SandboxRunner,
    dialect: Dialect,
    cb: PtlToolCallback,
    user_data: *mut c_void,
}

/// `reply(reply_ctx, json_or_message, is_error)`: the one way a host tool answers.
pub type PtlToolReply = Option<unsafe extern "C" fn(reply_ctx: *mut c_void, text: *const c_char, is_error: c_int)>;

/// `cb(user_data, tool_name, args_json, reply, reply_ctx)`: a host tool call.
pub type PtlToolCallback = Option<
    unsafe extern "C" fn(user_data: *mut c_void, tool_name: *const c_char, args_json: *const c_char, reply: PtlToolReply, reply_ctx: *mut c_void),
>;

// ---------------------------------------------------------------------------------------------
// requests

/// One parsed request.
struct Request {
    code: Option<String>,
    dialect: Option<Dialect>,
    policy: PolicyArgs,
    inputs: Vec<(String, Value)>,
    files: Vec<(String, String)>,
    read_only_files: Vec<(String, String)>,
    tools: Vec<String>,
}

fn bad(msg: impl Into<String>) -> SandboxError {
    SandboxError::new(BAD_REQUEST, msg)
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.as_str().to_string()),
        _ => None,
    }
}

fn whole(key: &str, v: &Value, min: u64, max: u64) -> Result<u64, SandboxError> {
    match v {
        Value::Int(n) if *n >= min as i64 && (*n as u64) <= max => Ok(*n as u64),
        _ => Err(bad(format!("`{key}` must be a whole number in {min}..={max}"))),
    }
}

fn flag(key: &str, v: &Value) -> Result<bool, SandboxError> {
    match v {
        Value::Bool(b) => Ok(*b),
        _ => Err(bad(format!("`{key}` must be true or false"))),
    }
}

fn entries(key: &str, v: &Value) -> Result<Vec<(String, Value)>, SandboxError> {
    let Value::Dict(d) = v else { return Err(bad(format!("`{key}` must be an object"))) };
    d.iter()
        .map(|(k, v)| text_of(k).map(|k| (k, v.clone())).ok_or_else(|| bad(format!("`{key}` keys must be strings"))))
        .collect()
}

fn text_files(key: &str, v: &Value) -> Result<Vec<(String, String)>, SandboxError> {
    entries(key, v)?
        .into_iter()
        .map(|(path, text)| {
            let text = text_of(&text).ok_or_else(|| bad(format!("{key}.{path} must be a string")))?;
            let normal = ptl_rt::sandbox::normalize_path(&path);
            if normal.is_empty() {
                return Err(bad(format!("{key}: the path `{path}` is empty")));
            }
            Ok((normal, text))
        })
        .collect()
}

fn strings(key: &str, v: &Value) -> Result<Vec<String>, SandboxError> {
    let items = match v {
        Value::List(_) | Value::Tuple(_) => v.iter().map_err(|_| bad(format!("`{key}` must be an array")))?.collect::<Vec<_>>(),
        _ => return Err(bad(format!("`{key}` must be an array of strings"))),
    };
    items.iter().map(|s| text_of(s).ok_or_else(|| bad(format!("`{key}` must be an array of strings")))).collect()
}

fn identifier(name: &str) -> bool {
    name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 64
}

fn parse_request(text: &str) -> Result<Request, SandboxError> {
    let doc = loads(text).map_err(|f| bad(format!("the request is not JSON: {}", f.msg)))?;
    let fields = entries("request", &doc)?;
    let mut r = Request {
        code: None,
        dialect: None,
        policy: PolicyArgs::default(),
        inputs: vec![],
        files: vec![],
        read_only_files: vec![],
        tools: vec![],
    };
    for (key, v) in fields {
        // `null` means "the default".
        if v == Value::None {
            continue;
        }
        let p = &mut r.policy;
        match key.as_str() {
            "code" => r.code = Some(text_of(&v).ok_or_else(|| bad("`code` must be a string"))?),
            "dialect" => {
                let d = text_of(&v).ok_or_else(|| bad("`dialect` must be \"py\" or \"ptl\""))?;
                r.dialect = Some(Dialect::parse(&d).ok_or_else(|| bad(format!("dialect must be py or ptl, got `{d}`")))?);
            }
            "fuel" => p.fuel = whole(&key, &v, 1, i64::MAX as u64)?,
            "memory_mb" => p.memory_mb = whole(&key, &v, 1, MAX_MB)? as usize,
            "timeout_ms" => p.timeout_ms = whole(&key, &v, 1, i64::MAX as u64)?,
            "output_kb" => p.output_kb = whole(&key, &v, 1, MAX_MB)? as usize,
            "jit" => p.jit = flag(&key, &v)?,
            "deterministic" => p.deterministic = flag(&key, &v)?,
            "seed" => p.seed = whole(&key, &v, 0, i64::MAX as u64)?,
            "inputs" => {
                for (name, value) in entries(&key, &v)? {
                    if !identifier(&name) {
                        return Err(bad(format!("input name `{name}` is not an identifier")));
                    }
                    r.inputs.push((name, value));
                }
            }
            "files" => r.files = text_files(&key, &v)?,
            "read_only_files" => r.read_only_files = text_files(&key, &v)?,
            "allow_hosts" => {
                for host in strings(&key, &v)? {
                    let host = host.trim().to_ascii_lowercase();
                    let bare = host.strip_prefix("*.").unwrap_or(&host);
                    if bare.is_empty() || bare.contains(['/', ':', '@', '*', ' ', '?', '#']) {
                        return Err(bad(format!("allow_hosts needs domains like api.example.com or *.example.com, got `{host}`")));
                    }
                    p.allow_hosts.push(host);
                }
            }
            "tools" => {
                for name in strings(&key, &v)? {
                    if !identifier(&name) {
                        return Err(bad(format!("tool name `{name}` must be an identifier of at most 64 characters")));
                    }
                    if !r.tools.contains(&name) {
                        r.tools.push(name);
                    }
                }
            }
            _ => return Err(bad(format!("unknown request field `{key}`"))),
        }
    }
    Ok(r)
}

impl Request {
    fn sandbox(&self, dialect: Dialect) -> Sandbox {
        let mut sb = self.policy.sandbox(dialect);
        for (path, text) in &self.files {
            sb = sb.with_virtual_text(path, text);
        }
        for (path, text) in &self.read_only_files {
            sb = sb.with_read_only_file(path, text.as_bytes().to_vec());
        }
        for (name, value) in &self.inputs {
            sb.set_input(name, value.clone());
        }
        sb
    }
}

// ---------------------------------------------------------------------------------------------
// host tools

/// Replies of the tool calls in flight, by token. A `reply` for a token that is not in flight
/// (late, repeated or forged) is ignored, so a misbehaving caller cannot corrupt memory.
fn replies() -> &'static Mutex<HashMap<u64, Option<Result<String, String>>>> {
    static REPLIES: OnceLock<Mutex<HashMap<u64, Option<Result<String, String>>>>> = OnceLock::new();
    REPLIES.get_or_init(Default::default)
}

unsafe extern "C" fn reply(reply_ctx: *mut c_void, text: *const c_char, is_error: c_int) {
    let _ = catch_unwind(|| {
        let token = reply_ctx as usize as u64;
        let text = if text.is_null() {
            None
        } else {
            // SAFETY: the caller passes a NUL-terminated string valid for this call.
            Some(unsafe { CStr::from_ptr(text) }.to_string_lossy().into_owned())
        };
        let mut map = replies().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot @ None) = map.get_mut(&token) {
            *slot = Some(if is_error != 0 { Err(text.unwrap_or_else(|| "the host tool failed".into())) } else { Ok(text.unwrap_or_else(|| "null".into())) });
        }
    });
}

/// Removes the token of a finished call even when the callback unwinds.
struct InFlight(u64);
impl Drop for InFlight {
    fn drop(&mut self) {
        replies().lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

fn call_tool(cb: PtlToolCallback, user_data: *mut c_void, name: &str, args: &[Value]) -> Result<Value, String> {
    let Some(cb) = cb else { return Err(format!("no host callback for tool `{name}`")) };
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let token = NEXT.fetch_add(1, Ordering::Relaxed);
    replies().lock().unwrap_or_else(|e| e.into_inner()).insert(token, None);
    let in_flight = InFlight(token);
    let args_json = format!("[{}]", args.iter().map(value_json).collect::<Vec<_>>().join(","));
    let c_name = CString::new(name).map_err(|_| "bad tool name".to_string())?;
    let c_args = CString::new(args_json).map_err(|_| "tool arguments hold a NUL byte".to_string())?;
    // SAFETY: the callback contract (ptl_sandbox.h); every pointer is valid for the call.
    unsafe { cb(user_data, c_name.as_ptr(), c_args.as_ptr(), Some(reply), token as usize as *mut c_void) };
    let answer = replies().lock().unwrap_or_else(|e| e.into_inner()).get_mut(&token).and_then(Option::take);
    drop(in_flight);
    match answer {
        None => Err(format!("tool `{name}` returned without calling reply")),
        Some(Err(msg)) => Err(msg),
        Some(Ok(json)) => loads(&json).map_err(|f| format!("tool `{name}` replied with invalid JSON: {}", f.msg)),
    }
}

fn register_tools(sb: &mut Sandbox, names: &[String], cb: PtlToolCallback, user_data: *mut c_void) {
    for name in names {
        let n = name.clone();
        sb.register_tool(name, move |args, _kwargs| call_tool(cb, user_data, &n, args));
    }
}

// ---------------------------------------------------------------------------------------------
// receipts and strings

/// A receipt for a request that never ran.
fn refused(source: &str, error: SandboxError) -> ExecutionReceipt {
    ExecutionReceipt {
        ok: false,
        exit_code: if error.is_limit() { 4 } else { 1 },
        result: None,
        result_json: "null".into(),
        stdout: String::new(),
        error: Some(error),
        fuel_used: 0,
        memory_peak_bytes: 0,
        elapsed_ms: 0.0,
        deterministic: true,
        source_sha256: ptl_rt::sandbox::sha256_hex(source.as_bytes()),
        tool_calls: vec![],
        capabilities_denied: vec![],
        virtual_files_written: vec![],
        files: BTreeMap::new(),
        native_calls: 0,
    }
}

fn jstr(s: &str) -> String {
    value_json(&Value::str(s))
}

/// `ptl.receipt/1` plus `files`: the text of every virtual file the program wrote.
fn receipt_json(r: &ExecutionReceipt) -> String {
    let mut json = r.to_json();
    json.pop();
    let files = r.files.iter().map(|(p, b)| format!("{}:{}", jstr(p), jstr(&String::from_utf8_lossy(b)))).collect::<Vec<_>>();
    json.push_str(&format!(",\"files\":{{{}}}}}", files.join(",")));
    json
}

fn out(s: String) -> *mut c_char {
    match CString::new(s) {
        Ok(c) => c.into_raw(),
        Err(e) => {
            let text = String::from_utf8_lossy(&e.into_vec()).replace('\0', "\\u0000");
            CString::new(text).unwrap_or_default().into_raw()
        }
    }
}

/// # Safety
/// `p` is NULL or a NUL-terminated string valid for the call.
unsafe fn arg(p: *const c_char) -> Option<String> {
    if p.is_null() {
        None
    } else {
        Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
    }
}

/// Run `f`, turning a panic into an `I799` receipt.
fn guarded(f: impl FnOnce() -> String) -> *mut c_char {
    let json = catch_unwind(AssertUnwindSafe(f))
        .unwrap_or_else(|_| receipt_json(&refused("", SandboxError::new("I799", "the sandbox library stopped without a result"))));
    out(json)
}

// ---------------------------------------------------------------------------------------------
// entry points

/// The library version, e.g. `"2.0.0"` (static; never free it).
#[no_mangle]
pub extern "C" fn ptl_sandbox_version() -> *const c_char {
    static VERSION: OnceLock<CString> = OnceLock::new();
    VERSION.get_or_init(|| CString::new(potatolang::VERSION).unwrap_or_default()).as_ptr()
}

fn eval_request(request_json: Option<String>, cb: PtlToolCallback, user_data: *mut c_void) -> String {
    let Some(text) = request_json else { return receipt_json(&refused("", bad("the request is NULL"))) };
    let req = match parse_request(&text) {
        Ok(r) => r,
        Err(e) => return receipt_json(&refused("", e)),
    };
    let Some(code) = req.code.clone() else { return receipt_json(&refused("", bad("the request needs `code`"))) };
    if cb.is_none() && !req.tools.is_empty() {
        return receipt_json(&refused(&code, bad("`tools` needs ptl_sandbox_eval_with_tools_json and a callback")));
    }
    let mut sb = req.sandbox(req.dialect.unwrap_or(Dialect::Python));
    register_tools(&mut sb, &req.tools, cb, user_data);
    receipt_json(&sb.eval(&code))
}

/// Run `request_json.code` once. Returns a `ptl.receipt/1` JSON string (free it with
/// `ptl_sandbox_free_string`). Never NULL.
///
/// # Safety
/// `request_json` is NULL or a NUL-terminated UTF-8 string.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_eval_json(request_json: *const c_char) -> *mut c_char {
    let text = unsafe { arg(request_json) };
    guarded(|| eval_request(text, None, std::ptr::null_mut()))
}

/// [`ptl_sandbox_eval_json`] with host tools: the program's `tools.NAME(...)` calls for the
/// names in `request_json.tools` go to `cb` on the calling thread.
///
/// # Safety
/// `request_json` is NULL or a NUL-terminated UTF-8 string; `cb` follows the header contract.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_eval_with_tools_json(request_json: *const c_char, cb: PtlToolCallback, user_data: *mut c_void) -> *mut c_char {
    let text = unsafe { arg(request_json) };
    guarded(|| eval_request(text, cb, user_data))
}

fn compile_request(req: &Request, err_json_out: *mut *mut c_char) -> *mut PtlCompiledProgram {
    let set_err = |json: String| {
        if !err_json_out.is_null() {
            // SAFETY: the caller passes NULL or a writable `char**`.
            unsafe { *err_json_out = out(json) };
        }
    };
    let Some(code) = &req.code else {
        set_err(receipt_json(&refused("", bad("the request needs `code`"))));
        return std::ptr::null_mut();
    };
    let sb = req.sandbox(req.dialect.unwrap_or(Dialect::Python));
    match sb.compile(code) {
        Ok(program) => {
            let sha256 = CString::new(program.source_sha256()).unwrap_or_default();
            Box::into_raw(Box::new(PtlCompiledProgram { program, sha256 }))
        }
        Err(r) => {
            set_err(receipt_json(&r));
            std::ptr::null_mut()
        }
    }
}

fn compile_guarded(req: Result<Request, SandboxError>, err_json_out: *mut *mut c_char) -> *mut PtlCompiledProgram {
    if !err_json_out.is_null() {
        // SAFETY: as in `compile_request`.
        unsafe { *err_json_out = std::ptr::null_mut() };
    }
    let run = catch_unwind(AssertUnwindSafe(|| match req {
        Ok(r) => compile_request(&r, err_json_out),
        Err(e) => {
            if !err_json_out.is_null() {
                unsafe { *err_json_out = out(receipt_json(&refused("", e))) };
            }
            std::ptr::null_mut()
        }
    }));
    run.unwrap_or_else(|_| {
        if !err_json_out.is_null() {
            unsafe { *err_json_out = out(receipt_json(&refused("", SandboxError::new("I799", "the sandbox library stopped without a result")))) };
        }
        std::ptr::null_mut()
    })
}

/// Parse, check and compile `source` once (`dialect`: `"py"` (default when NULL) or `"ptl"`).
/// On failure returns NULL and, when `err_json_out` is not NULL, stores the error receipt there
/// (free it with `ptl_sandbox_free_string`).
///
/// # Safety
/// `source`/`dialect` are NULL or NUL-terminated; `err_json_out` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_compile(source: *const c_char, dialect: *const c_char, err_json_out: *mut *mut c_char) -> *mut PtlCompiledProgram {
    let source = unsafe { arg(source) };
    let dialect = unsafe { arg(dialect) };
    let req = (|| {
        let mut r = parse_request("{}")?;
        r.code = Some(source.ok_or_else(|| bad("the source is NULL"))?);
        if let Some(d) = dialect {
            r.dialect = Some(Dialect::parse(&d).ok_or_else(|| bad(format!("dialect must be py or ptl, got `{d}`")))?);
        }
        Ok(r)
    })();
    compile_guarded(req, err_json_out)
}

/// [`ptl_sandbox_compile`] from a request (`code`, `dialect`, `inputs`, `files`,
/// `read_only_files`): compile against the inputs later runs bind, so they run compiled.
///
/// # Safety
/// `request_json` is NULL or NUL-terminated; `err_json_out` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_compile_json(request_json: *const c_char, err_json_out: *mut *mut c_char) -> *mut PtlCompiledProgram {
    let text = unsafe { arg(request_json) };
    let req = text.ok_or_else(|| bad("the request is NULL")).and_then(|t| parse_request(&t));
    compile_guarded(req, err_json_out)
}

fn eval_compiled_request(prog: *const PtlCompiledProgram, request_json: Option<String>, cb: PtlToolCallback, user_data: *mut c_void) -> String {
    if prog.is_null() {
        return receipt_json(&refused("", bad("the program is NULL")));
    }
    // SAFETY: a live program from ptl_sandbox_compile (header contract).
    let program = unsafe { &(*prog).program };
    let source = program.source();
    let req = match parse_request(request_json.as_deref().unwrap_or("{}")) {
        Ok(r) => r,
        Err(e) => return receipt_json(&refused(source, e)),
    };
    if req.code.is_some() {
        return receipt_json(&refused(source, bad("a compiled run takes no `code`")));
    }
    if req.dialect.is_some_and(|d| d != program.dialect()) {
        return receipt_json(&refused(source, bad("`dialect` differs from the compiled program's")));
    }
    if cb.is_none() && !req.tools.is_empty() {
        return receipt_json(&refused(source, bad("`tools` needs ptl_sandbox_eval_compiled_with_tools_json and a callback")));
    }
    let mut sb = req.sandbox(program.dialect());
    register_tools(&mut sb, &req.tools, cb, user_data);
    receipt_json(&sb.eval_compiled(program))
}

/// Run a compiled program with a fresh VM, heap, virtual filesystem and budget. The request
/// takes every field except `code`; NULL means `{}`. Programs may be shared across threads.
///
/// # Safety
/// `prog` is NULL or a live program; `request_json` is NULL or NUL-terminated.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_eval_compiled_json(prog: *const PtlCompiledProgram, request_json: *const c_char) -> *mut c_char {
    let text = unsafe { arg(request_json) };
    guarded(|| eval_compiled_request(prog, text, None, std::ptr::null_mut()))
}

/// [`ptl_sandbox_eval_compiled_json`] with host tools (see `ptl_sandbox_eval_with_tools_json`).
///
/// # Safety
/// As [`ptl_sandbox_eval_compiled_json`]; `cb` follows the header contract.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_eval_compiled_with_tools_json(
    prog: *const PtlCompiledProgram,
    request_json: *const c_char,
    cb: PtlToolCallback,
    user_data: *mut c_void,
) -> *mut c_char {
    let text = unsafe { arg(request_json) };
    guarded(|| eval_compiled_request(prog, text, cb, user_data))
}

// ---------------------------------------------------------------------------------------------
// runners

fn runner_new(request_json: Option<String>, cb: PtlToolCallback, user_data: *mut c_void, err_json_out: *mut *mut c_char) -> *mut PtlRunner {
    let set_err = |e: SandboxError| {
        if !err_json_out.is_null() {
            // SAFETY: the caller passes NULL or a writable `char**`.
            unsafe { *err_json_out = out(receipt_json(&refused("", e))) };
        }
    };
    let req = match parse_request(request_json.as_deref().unwrap_or("{}")) {
        Ok(r) => r,
        Err(e) => {
            set_err(e);
            return std::ptr::null_mut();
        }
    };
    if req.code.is_some() {
        set_err(bad("a runner takes no `code` (compile programs with ptl_sandbox_compile)"));
        return std::ptr::null_mut();
    }
    if cb.is_none() && !req.tools.is_empty() {
        set_err(bad("`tools` needs ptl_sandbox_runner_new_with_tools and a callback"));
        return std::ptr::null_mut();
    }
    let dialect = req.dialect.unwrap_or(Dialect::Python);
    let mut sb = req.sandbox(dialect);
    register_tools(&mut sb, &req.tools, cb, user_data);
    let runner = sb.into_runner();
    let inner = RunnerInner { request: req, runner, dialect, cb, user_data };
    Box::into_raw(Box::new(PtlRunner { busy: AtomicBool::new(false), inner: std::cell::UnsafeCell::new(inner) }))
}

fn runner_new_guarded(text: Option<String>, cb: PtlToolCallback, user_data: *mut c_void, err_json_out: *mut *mut c_char) -> *mut PtlRunner {
    if !err_json_out.is_null() {
        // SAFETY: the caller passes NULL or a writable `char**`.
        unsafe { *err_json_out = std::ptr::null_mut() };
    }
    catch_unwind(AssertUnwindSafe(|| runner_new(text, cb, user_data, err_json_out))).unwrap_or_else(|_| {
        if !err_json_out.is_null() {
            unsafe { *err_json_out = out(receipt_json(&refused("", SandboxError::new("I799", "the sandbox library stopped without a result")))) };
        }
        std::ptr::null_mut()
    })
}

/// Make a reusable runner from a request without `code` (`dialect`, budgets, `inputs`,
/// `files`, `read_only_files`, `allow_hosts`; NULL means `{}`). Each run of a compiled program
/// on it is as isolated as `ptl_sandbox_eval_compiled_json` with the same request, without
/// parsing the request or building a sandbox again. On failure returns NULL and, when
/// `err_json_out` is not NULL, stores an error receipt there (free it with
/// `ptl_sandbox_free_string`). Free the runner with `ptl_sandbox_runner_free`.
///
/// # Safety
/// `request_json` is NULL or NUL-terminated; `err_json_out` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_runner_new(request_json: *const c_char, err_json_out: *mut *mut c_char) -> *mut PtlRunner {
    let text = unsafe { arg(request_json) };
    runner_new_guarded(text, None, std::ptr::null_mut(), err_json_out)
}

/// [`ptl_sandbox_runner_new`] with host tools: the program's calls to the names in
/// `request_json.tools` go to `cb` (with `user_data`) on the calling thread, during runs.
///
/// # Safety
/// As [`ptl_sandbox_runner_new`]; `cb` follows the header contract and, with `user_data`, stays
/// valid until the runner is freed.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_runner_new_with_tools(
    request_json: *const c_char,
    cb: PtlToolCallback,
    user_data: *mut c_void,
    err_json_out: *mut *mut c_char,
) -> *mut PtlRunner {
    let text = unsafe { arg(request_json) };
    runner_new_guarded(text, cb, user_data, err_json_out)
}

/// Holds a runner for one call; `None` while another call uses it.
struct Busy<'a>(&'a PtlRunner);
impl<'a> Busy<'a> {
    fn take(runner: &'a PtlRunner) -> Option<Self> {
        runner.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).ok().map(|_| Busy(runner))
    }
    fn inner(&mut self) -> &mut RunnerInner {
        // SAFETY: `busy` is ours until this guard drops, so no other reference to `inner` lives.
        unsafe { &mut *self.0.inner.get() }
    }
}
impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.busy.store(false, Ordering::Release);
    }
}

fn concurrent() -> SandboxError {
    bad("the runner is in use by another call (use one runner per thread, or a lock)")
}

/// A run of `program` on `r` (held by the caller), as a receipt.
fn runner_receipt(r: &mut RunnerInner, program: &CompiledProgram) -> ExecutionReceipt {
    if program.dialect() != r.dialect {
        // A program of the other dialect runs as `ptl_sandbox_eval_compiled_json` runs it.
        let mut sb = r.request.sandbox(program.dialect());
        register_tools(&mut sb, &r.request.tools, r.cb, r.user_data);
        return sb.eval_compiled(program);
    }
    r.runner.run(program)
}

/// Run a compiled program on a runner. Returns its `ptl.receipt/1` JSON (as
/// `ptl_sandbox_eval_compiled_json` gives it; free it with `ptl_sandbox_free_string`). Never
/// NULL. A runner serves one call at a time: a concurrent call gets an `A606` receipt.
///
/// # Safety
/// `runner` and `prog` are NULL or live objects of this library.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_runner_run_compiled(runner: *mut PtlRunner, prog: *const PtlCompiledProgram) -> *mut c_char {
    guarded(|| {
        if runner.is_null() || prog.is_null() {
            return receipt_json(&refused("", bad(if runner.is_null() { "the runner is NULL" } else { "the program is NULL" })));
        }
        // SAFETY: live objects of this library (header contract); `Busy` keeps calls apart.
        let (r, program) = unsafe { (&*runner, &(*prog).program) };
        let Some(mut busy) = Busy::take(r) else { return receipt_json(&refused(program.source(), concurrent())) };
        receipt_json(&runner_receipt(busy.inner(), program))
    })
}

/// The result of a run on a runner, or its error.
fn runner_value(runner: *mut PtlRunner, prog: *const PtlCompiledProgram) -> Result<String, SandboxError> {
    if runner.is_null() || prog.is_null() {
        return Err(bad(if runner.is_null() { "the runner is NULL" } else { "the program is NULL" }));
    }
    // SAFETY: live objects of this library (header contract); `Busy` keeps calls apart.
    let (runner, program) = unsafe { (&*runner, &(*prog).program) };
    let Some(mut busy) = Busy::take(runner) else { return Err(concurrent()) };
    let r = busy.inner();
    if program.dialect() == r.dialect {
        return r.runner.run_value(program).map(|v| result_json(&v));
    }
    let receipt = runner_receipt(r, program);
    match receipt.error {
        Some(e) => Err(e),
        None if receipt.exit_code != 0 => {
            Err(SandboxError::new(potatolang::sandbox::EXIT_CODE, format!("the program exited with code {}", receipt.exit_code)))
        }
        None => Ok(receipt.result_json),
    }
}

/// `value_json` for a run's result. Scalars are written straight into one buffer with room
/// for the C terminator, so `out` needs no second allocation.
fn result_json(v: &Value) -> String {
    use std::fmt::Write;
    let mut s = String::with_capacity(32);
    match v {
        Value::None => s.push_str("null"),
        Value::Bool(b) => s.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => {
            let _ = write!(s, "{n}");
        }
        Value::Float(f) if f.is_finite() => s.push_str(&ptl_rt::fmt::float_repr(*f)),
        _ => return value_json(v),
    }
    s
}

/// Run a compiled program on a runner and return only its result: on success `*ok_out = 1`
/// and the JSON of the result value (`null` when there is none); on failure `*ok_out = 0` and
/// the error object (`{"code","message","hint","line","col","symbol"}`; code `EXIT` for
/// `exit(n)` with `n != 0`). No receipt is made, but every capability and budget holds as in
/// `ptl_sandbox_runner_run_compiled`. Free the string with `ptl_sandbox_free_string`. Never
/// NULL.
///
/// # Safety
/// `runner` and `prog` are NULL or live objects of this library; `ok_out` is NULL or writable.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_runner_run_compiled_value(runner: *mut PtlRunner, prog: *const PtlCompiledProgram, ok_out: *mut c_int) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| runner_value(runner, prog)))
        .unwrap_or_else(|_| Err(SandboxError::new("I799", "the sandbox library stopped without a result")));
    if !ok_out.is_null() {
        // SAFETY: the caller passes NULL or a writable `int*`.
        unsafe { *ok_out = c_int::from(result.is_ok()) };
    }
    out(match result {
        Ok(json) => json,
        Err(e) => e.to_json(),
    })
}

/// [`ptl_sandbox_runner_run_compiled_value`] that writes the JSON NUL-terminated into the
/// caller's `buf` (`cap` bytes) when it fits, and then returns NULL: no string to free (one
/// call fewer per run for bindings). A JSON that does not fit comes back as an owned string
/// (free it with `ptl_sandbox_free_string`) and `buf` is not touched.
///
/// # Safety
/// As `ptl_sandbox_runner_run_compiled_value`; `buf` is NULL with `cap == 0`, or writable for
/// `cap` bytes.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_runner_run_compiled_value_buf(
    runner: *mut PtlRunner,
    prog: *const PtlCompiledProgram,
    ok_out: *mut c_int,
    buf: *mut c_char,
    cap: usize,
) -> *mut c_char {
    let result = catch_unwind(AssertUnwindSafe(|| runner_value(runner, prog)))
        .unwrap_or_else(|_| Err(SandboxError::new("I799", "the sandbox library stopped without a result")));
    if !ok_out.is_null() {
        // SAFETY: the caller passes NULL or a writable `int*`.
        unsafe { *ok_out = c_int::from(result.is_ok()) };
    }
    let json = match result {
        Ok(json) => json,
        Err(e) => e.to_json(),
    };
    // JSON escapes every control character, so a NUL byte means: take the owned path (which
    // replaces it) rather than cut the text short.
    if !buf.is_null() && json.len() < cap && !json.as_bytes().contains(&0) {
        // SAFETY: `buf` is writable for `cap > json.len()` bytes and does not overlap `json`.
        unsafe {
            std::ptr::copy_nonoverlapping(json.as_ptr(), buf.cast::<u8>(), json.len());
            *buf.add(json.len()) = 0;
        }
        return std::ptr::null_mut();
    }
    out(json)
}

/// Free a runner (NULL is a no-op).
///
/// # Safety
/// `runner` is NULL or a runner not yet freed, and no call uses it any more.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_runner_free(runner: *mut PtlRunner) {
    if !runner.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(runner) })));
    }
}

/// SHA-256 (hex) of a compiled program's source. Owned by the program: valid until
/// `ptl_sandbox_free_program`; never free it.
///
/// # Safety
/// `prog` is NULL or a live program.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_program_sha256(prog: *const PtlCompiledProgram) -> *const c_char {
    if prog.is_null() {
        return std::ptr::null();
    }
    // SAFETY: a live program; the string lives as long as it.
    unsafe { (*prog).sha256.as_ptr() }
}

/// Free a program from `ptl_sandbox_compile` (NULL is a no-op).
///
/// # Safety
/// `prog` is NULL or a program not yet freed, and no call uses it any more.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_free_program(prog: *mut PtlCompiledProgram) {
    if !prog.is_null() {
        let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(prog) })));
    }
}

/// Free a string this library returned (NULL is a no-op).
///
/// # Safety
/// `s` is NULL or a string from this library not yet freed.
#[no_mangle]
pub unsafe extern "C" fn ptl_sandbox_free_string(s: *mut c_char) {
    if !s.is_null() {
        drop(unsafe { CString::from_raw(s) });
    }
}
