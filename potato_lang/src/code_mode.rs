//! `potato code-mode`: a "Code Mode" MCP server on stdio.
//!
//! Instead of one MCP tool per host operation, the agent gets three small tools and writes a
//! short Python (or PotatoLang) program that does the work: loops, joins, filtering and
//! arithmetic run inside the capability sandbox, and only the final result comes back. Host
//! operations the operator chooses to expose (a declarative `--tools-manifest`) are callable
//! from the program as `tools.NAME(...)`.
//!
//! Tools: `run_code` (a `ptl.receipt/1` receipt), `check_code` (diagnostics) and
//! `sandbox_info` (policy, modules, host tools). A caller can tighten the server's budgets
//! for one call but never raise them.
//!
//! Agents often run the same script again (a retry, a poll, the same report on new data in
//! the same files). `run_code` keeps the last [`CACHE_CAPACITY`] compiled programs, keyed by
//! (source SHA-256, dialect, input names and values, virtual file names): a repeated call skips
//! parsing, checking and compiling and runs the bytecode directly. Every run still gets a fresh
//! VM, heap, virtual filesystem and budget, so cached runs share no state.
//!
//! Stateful sessions: `run_code` with a `session_id` runs in a named [`SandboxWorkspace`]
//! (made on first use with the server's policy, mounts and tools) that keeps variables,
//! functions and virtual files across calls and rolls a failed call back. `session_manage`
//! takes O(1) snapshots and forks, restores, resets, deletes and lists them, within fixed
//! caps ([`MAX_SESSIONS`], [`MAX_SNAPSHOTS`]) so callers cannot exhaust the server's memory.

use crate::error::render::{fix_json, json_list, Obj};
use crate::mcp::json::{parse, Json};
use crate::mcp::{check_initialize, no_cursor, schema, serve_with, Rpc};
use crate::sandbox::{CompiledProgram, Dialect, SandboxWorkspace, WorkspaceSnapshot};
use crate::sandbox_cli::{flag_name, flag_value, json_value, PolicyArgs};
use ptl_rt::sandbox::{normalize_path, CapabilityPolicy};
use ptl_rt::Value;
use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::time::Duration;

/// `check_code` verifies fixes (one whole-program check each) only up to this many.
const MAX_VERIFIED_FIXES: usize = 32;

pub const USAGE: &str = "\
potato code-mode: a Code Mode MCP server on stdio (newline-delimited JSON-RPC)

Usage: potato code-mode [flags]

Agents get four tools: run_code (Python 3 or PotatoLang in the sandbox; returns a
ptl.receipt/1 receipt; with session_id it keeps state across calls), check_code
(diagnostics without running), session_manage (snapshot, fork, restore, reset, delete,
list sessions) and sandbox_info.
Calls may lower the budgets below these server maximums, never raise them.

  --fuel N                  max fuel per call (default 1000000)
  --memory-mb N             max live heap per call (default 32)
  --timeout-ms N            max wall time per call (default 2000)
  --output-kb N             max captured stdout per call (default 64)
  --no-jit                  run everything on the bytecode VM
  --mount VPATH=HOST        read-only virtual file for every call (copied at start)
  --mount-rw VPATH=HOST     writable virtual file for every call (never written back)
  --allow-host DOMAIN       allow requests.* to DOMAIN (exact, or *.example.com)
  --tools-manifest FILE     host tools as JSON (kinds: static, echo, http_get)
  -h, --help                this help

Manifest: {\"tools\": [
  {\"name\": \"lookup_item\", \"description\": \"...\", \"kind\": \"static\",
   \"responses\": {\"42\": {\"name\": \"Yukon Gold\"}}, \"default\": null},
  {\"name\": \"fetch_api\", \"description\": \"...\", \"kind\": \"http_get\",
   \"url_template\": \"https://api.example.com/items/{id}\",
   \"allowed_hosts\": [\"api.example.com\"], \"timeout_ms\": 5000}]}
";

/// MCP revisions this server speaks, newest first.
const PROTOCOL_VERSIONS: [&str; 3] = ["2025-11-25", "2025-06-18", "2025-03-26"];
const INSTRUCTIONS: &str = "Write one short program per task and call run_code; do loops, joins and filtering in code, and return only what you need as the last expression. Python 3.13 by default: classes, exceptions, generators and most of the standard library, no installed packages except numpy. Files: open(p), pathlib, csv, json, read_file(p) on virtual files. Host tools: tools.NAME(...). No real disk, network, env or subprocess (R222); budgets stop runaway code (R223-R226). Pass session_id to keep variables, functions and files across calls (a failed call changes nothing); session_manage snapshots, forks and restores sessions. check_code finds errors without running; `from ptl_verify import check` then `print(check(f))` tests an annotated function with made inputs; sandbox_info lists limits, modules and host tools.";
const MAX_HTTP_BODY: u64 = 1 << 20;
const MAX_HTTP_TIMEOUT_MS: u64 = 30_000;
/// Compiled programs `run_code` keeps (least recently used is dropped first).
pub const CACHE_CAPACITY: usize = 64;
/// Live sessions (`run_code` with `session_id`, and forks) a server holds at most.
pub const MAX_SESSIONS: usize = 32;
/// Live snapshots a server holds at most.
pub const MAX_SNAPSHOTS: usize = 64;

// ---------------------------------------------------------------------------------------------
// host tools from the manifest

#[derive(Clone, Debug)]
enum ToolKind {
    /// Answer from a fixed table (JSON texts), keyed by the argument.
    Static { responses: BTreeMap<String, String>, default: Option<String> },
    /// Return the arguments.
    Echo,
    /// GET one allow-listed URL built from a template.
    HttpGet { url_template: String, hosts: CapabilityPolicy, timeout: Duration },
}

/// One host tool a manifest declares.
#[derive(Clone, Debug)]
pub struct HostTool {
    pub name: String,
    pub description: String,
    kind: ToolKind,
}

impl HostTool {
    fn kind_name(&self) -> &'static str {
        match self.kind {
            ToolKind::Static { .. } => "static",
            ToolKind::Echo => "echo",
            ToolKind::HttpGet { .. } => "http_get",
        }
    }

    fn call(&self, args: &[Value]) -> Result<Value, String> {
        match &self.kind {
            ToolKind::Static { responses, default } => {
                let key = lookup_key(args);
                let text = responses.get(&key).or(default.as_ref()).ok_or_else(|| format!("no response for `{key}`"))?;
                json_value(text)
            }
            ToolKind::Echo => Ok(match args {
                [one] => one.clone(),
                _ => Value::list(args.to_vec()),
            }),
            ToolKind::HttpGet { url_template, hosts, timeout } => {
                let url = fill_template(url_template, args)?;
                if !hosts.allows_url(&url) {
                    return Err(format!("{url} is outside the tool's allowed hosts"));
                }
                let (status, body) = ptl_rt::builtins::http_get(&url, *timeout, MAX_HTTP_BODY).map_err(|f| f.msg)?;
                if !(200..300).contains(&status) {
                    return Err(format!("GET {url}: HTTP {status}"));
                }
                Ok(json_value(&body).unwrap_or_else(|_| Value::str(&body)))
            }
        }
    }
}

fn scalar_text(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(s.as_str().to_string()),
        Value::Int(_) | Value::Float(_) | Value::Bool(_) => Some(ptl_rt::fmt::str(v)),
        _ => None,
    }
}

/// The table key of a static tool call: the text of one scalar argument (or of the single
/// value of a one-key keyword call), else the JSON of the arguments.
fn lookup_key(args: &[Value]) -> String {
    match args {
        [] => String::new(),
        [Value::Dict(d)] if d.len() == 1 => {
            let v = d.iter().next().map(|(_, v)| v.clone()).unwrap_or(Value::None);
            scalar_text(&v).unwrap_or_else(|| crate::sandbox::value_json(&v))
        }
        [one] => scalar_text(one).unwrap_or_else(|| crate::sandbox::value_json(one)),
        many => crate::sandbox::value_json(&Value::list(many.to_vec())),
    }
}

fn percent_encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The `{name}` placeholders of a template, in order.
fn placeholders(template: &str) -> Result<Vec<String>, String> {
    let mut names = vec![];
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        let close = rest[open..].find('}').ok_or("unclosed `{` in url_template")? + open;
        let name = &rest[open + 1..close];
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            return Err(format!("bad placeholder `{{{name}}}` in url_template"));
        }
        names.push(name.to_string());
        rest = &rest[close + 1..];
    }
    if rest.contains('}') {
        return Err("unmatched `}` in url_template".into());
    }
    Ok(names)
}

/// Substitute percent-encoded arguments: by name from one keyword dict, else positionally.
fn fill_template(template: &str, args: &[Value]) -> Result<String, String> {
    let names = placeholders(template)?;
    let keyword = match args {
        [Value::Dict(d)] => Some(d),
        _ => None,
    };
    if keyword.is_none() && args.len() != names.len() {
        return Err(format!("expected {} argument(s) for {template}, got {}", names.len(), args.len()));
    }
    let mut url = template.to_string();
    for (i, name) in names.iter().enumerate() {
        let v = match keyword {
            Some(d) => d.get(&Value::str(name)).ok().flatten().cloned().ok_or_else(|| format!("missing argument `{name}`"))?,
            None => args[i].clone(),
        };
        let text = scalar_text(&v).ok_or_else(|| format!("argument `{name}` must be text or a number"))?;
        if text.is_empty() || text == "." || text == ".." {
            return Err(format!("argument `{name}` cannot be `{text}`"));
        }
        url = url.replacen(&format!("{{{name}}}"), &percent_encode(&text), 1);
    }
    Ok(url)
}

fn manifest_error(i: usize, msg: impl std::fmt::Display) -> String {
    format!("tools[{i}]: {msg}")
}

/// Parse and strictly validate a tools manifest.
pub fn load_manifest(text: &str) -> Result<Vec<HostTool>, String> {
    let doc = parse(text)?;
    let top = doc.object().map_err(|_| "the manifest must be a JSON object")?;
    if let Some(k) = top.keys().find(|k| *k != "tools") {
        return Err(format!("unknown manifest key `{k}`"));
    }
    let list = top.get("tools").and_then(Json::array).ok_or("the manifest needs a `tools` array")?;
    let mut tools: Vec<HostTool> = vec![];
    for (i, t) in list.iter().enumerate() {
        let o = t.object().map_err(|_| manifest_error(i, "each tool must be an object"))?;
        let kind = o.get("kind").and_then(Json::text).ok_or_else(|| manifest_error(i, "needs a `kind` string"))?;
        let allowed: &[&str] = match kind {
            "static" => &["name", "description", "kind", "responses", "default"],
            "echo" => &["name", "description", "kind"],
            "http_get" => &["name", "description", "kind", "url_template", "allowed_hosts", "timeout_ms"],
            _ => return Err(manifest_error(i, format!("unknown kind `{kind}` (use static, echo or http_get)"))),
        };
        if let Some(k) = o.keys().find(|k| !allowed.contains(&k.as_str())) {
            return Err(manifest_error(i, format!("unknown key `{k}` for kind {kind}")));
        }
        let name = o.get("name").and_then(Json::text).ok_or_else(|| manifest_error(i, "needs a `name` string"))?;
        let ident = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && name.len() <= 64;
        if !ident {
            return Err(manifest_error(i, format!("name `{name}` must be an identifier of at most 64 characters")));
        }
        if tools.iter().any(|t| t.name == name) {
            return Err(manifest_error(i, format!("duplicate tool `{name}`")));
        }
        let description = o.get("description").and_then(Json::text).ok_or_else(|| manifest_error(i, "needs a `description` string"))?;
        if description.chars().count() > 512 {
            return Err(manifest_error(i, "description is longer than 512 characters"));
        }
        let data = |v: &Json, what: &str| -> Result<String, String> {
            let text = v.dump();
            json_value(&text).map_err(|e| manifest_error(i, format!("{what}: {e}")))?;
            Ok(text)
        };
        let kind = match kind {
            "static" => {
                let table = o.get("responses").and_then(|r| r.object().ok()).ok_or_else(|| manifest_error(i, "static tools need a `responses` object"))?;
                let responses = table.iter().map(|(k, v)| Ok((k.clone(), data(v, &format!("responses.{k}"))?))).collect::<Result<_, String>>()?;
                let default = o.get("default").filter(|v| **v != Json::Null).map(|v| data(v, "default")).transpose()?;
                ToolKind::Static { responses, default }
            }
            "echo" => ToolKind::Echo,
            _ => {
                let url_template = o.get("url_template").and_then(Json::text).ok_or_else(|| manifest_error(i, "http_get tools need a `url_template` string"))?;
                let hosts: Vec<String> = o
                    .get("allowed_hosts")
                    .and_then(Json::array)
                    .filter(|a| !a.is_empty())
                    .ok_or_else(|| manifest_error(i, "http_get tools need a non-empty `allowed_hosts` array"))?
                    .iter()
                    .map(|h| h.text().map(|h| h.trim().to_ascii_lowercase()).filter(|h| !h.is_empty() && !h.contains(['/', ':', '@', ' '])))
                    .collect::<Option<_>>()
                    .ok_or_else(|| manifest_error(i, "allowed_hosts must hold domain names"))?;
                let scheme_end = url_template.find("://").map(|n| n + 3);
                let scheme_ok = url_template.starts_with("https://") || url_template.starts_with("http://");
                let authority = scheme_end.map(|n| url_template[n..].split(['/', '?', '#']).next().unwrap_or("")).unwrap_or("");
                if !scheme_ok || authority.is_empty() || authority.contains(['{', '}', '@']) {
                    return Err(manifest_error(i, "url_template must be http(s)://HOST/... with placeholders only after the host"));
                }
                placeholders(url_template).map_err(|e| manifest_error(i, e))?;
                let hosts = CapabilityPolicy { allowed_http_hosts: hosts, ..CapabilityPolicy::deny_all() };
                if !hosts.allows_url(url_template) {
                    return Err(manifest_error(i, "the url_template host is not in allowed_hosts"));
                }
                let ms = match o.get("timeout_ms") {
                    None => 5_000,
                    Some(Json::Number(n)) => n.parse::<u64>().ok().filter(|n| (1..=MAX_HTTP_TIMEOUT_MS).contains(n)).ok_or_else(|| {
                        manifest_error(i, format!("timeout_ms must be 1..={MAX_HTTP_TIMEOUT_MS}"))
                    })?,
                    Some(_) => return Err(manifest_error(i, "timeout_ms must be a number")),
                };
                ToolKind::HttpGet { url_template: url_template.to_string(), hosts, timeout: Duration::from_millis(ms) }
            }
        };
        tools.push(HostTool { name: name.into(), description: description.into(), kind });
    }
    Ok(tools)
}

// ---------------------------------------------------------------------------------------------
// compiled-program cache

/// What a compiled program depends on. Inputs are part of the program text (typed `let`
/// bindings), so their values are in the key; virtual files are read at run time, so only
/// their names are.
#[derive(Clone, Debug, PartialEq, Eq)]
struct CacheKey {
    source_sha256: String,
    dialect: &'static str,
    /// (name, JSON) sorted by name.
    inputs: Vec<(String, String)>,
    /// Sorted virtual file names of the call.
    files: Vec<String>,
}

/// A small LRU of compiled programs, most recent first.
#[derive(Default)]
struct CompileCache {
    entries: VecDeque<(CacheKey, CompiledProgram)>,
    hits: u64,
    misses: u64,
}

impl CompileCache {
    fn get(&mut self, key: &CacheKey) -> Option<CompiledProgram> {
        let i = self.entries.iter().position(|(k, _)| k == key)?;
        let entry = self.entries.remove(i)?;
        let program = entry.1.clone();
        self.entries.push_front(entry);
        Some(program)
    }

    fn put(&mut self, key: CacheKey, program: CompiledProgram) {
        self.entries.retain(|(k, _)| *k != key);
        self.entries.push_front((key, program));
        self.entries.truncate(CACHE_CAPACITY);
    }

    fn json(&self) -> String {
        Obj::new().num("capacity", CACHE_CAPACITY).num("entries", self.entries.len()).num("hits", self.hits).num("misses", self.misses).finish()
    }
}

// ---------------------------------------------------------------------------------------------
// sessions

struct Session {
    ws: SandboxWorkspace,
    /// The dialect of calls that name none.
    dialect: Dialect,
}

#[derive(Default)]
struct Sessions {
    live: BTreeMap<String, Session>,
    snapshots: BTreeMap<String, (WorkspaceSnapshot, Dialect)>,
}

/// Session and snapshot ids: 1-64 letters, digits, `-`, `_` or `.`.
fn session_name<'a>(args: &'a Json, key: &str) -> Result<Option<&'a str>, String> {
    match args.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(v) => {
            let id = v.text().ok_or_else(|| format!("`{key}` must be a string"))?;
            if id.is_empty() || id.len() > 64 || !id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')) {
                return Err(format!("`{key}` must be 1-64 letters, digits, `-`, `_` or `.`"));
            }
            Ok(Some(id))
        }
    }
}

fn need<'a>(id: Option<&'a str>, key: &str, action: &str) -> Result<&'a str, String> {
    id.ok_or_else(|| format!("session_manage {action} needs `{key}`"))
}

fn dialect_name(d: Dialect) -> &'static str {
    if d == Dialect::Python { "py" } else { "ptl" }
}

// ---------------------------------------------------------------------------------------------
// the server

/// The Code Mode MCP server: a policy ceiling, host tools and the MCP lifecycle.
pub struct CodeMode {
    policy: PolicyArgs,
    tools: Vec<HostTool>,
    catalog: Json,
    initialized: bool,
    ready: bool,
    cache: RefCell<CompileCache>,
    sessions: RefCell<Sessions>,
}

fn catalog(tools: &[HostTool]) -> String {
    let dialect = r#"{"type":"string","enum":["py","ptl"]}"#;
    let mut run = String::from("Run a Python 3 (or ptl) program in a deny-by-default sandbox with hard budgets. The last expression is the result. Returns a ptl.receipt/1 receipt.");
    if !tools.is_empty() {
        let names = tools.iter().map(|t| format!("tools.{}", t.name)).collect::<Vec<_>>().join(", ");
        run.push_str(&format!(" Host tools: {names} (see sandbox_info)."));
    }
    let id = r#"{"type":"string"}"#;
    let run_schema = format!(
        r#"{{"type":"object","properties":{{"code":{{"type":"string"}},"dialect":{dialect},"session_id":{{"type":"string","description":"keep variables, functions and files across calls (a failed call changes nothing)"}},"inputs":{{"type":"object","description":"name -> JSON value, bound before the code runs"}},"files":{{"type":"object","description":"virtual path -> text"}},"fuel":{{"type":"integer","minimum":1}},"memory_mb":{{"type":"integer","minimum":1}},"timeout_ms":{{"type":"integer","minimum":1}},"seed":{{"type":"integer","minimum":0}}}},"required":["code"],"additionalProperties":false}}"#
    );
    let manage_schema = format!(
        r#"{{"type":"object","properties":{{"action":{{"type":"string","enum":["snapshot","fork","restore","reset","delete","list"]}},"session_id":{id},"snapshot_id":{id},"new_session_id":{id},"dialect":{dialect}}},"required":["action"],"additionalProperties":false}}"#
    );
    let check_schema = format!(
        r#"{{"type":"object","properties":{{"code":{{"type":"string"}},"dialect":{dialect}}},"required":["code"],"additionalProperties":false}}"#
    );
    let tool = |name: &str, description: &str, schema: &str| {
        Obj::new().str("name", name).str("description", description).raw("inputSchema", schema).finish()
    };
    let list = [
        tool("run_code", &run, &run_schema),
        tool("check_code", "Check a program without running it: errors with line, col, hint and fix.", &check_schema),
        tool(
            "session_manage",
            &format!("O(1) copy-on-write session state: snapshot (session_id, snapshot_id), fork (snapshot_id, new_session_id), restore (session_id, snapshot_id), reset, delete, list. Max {MAX_SESSIONS} sessions, {MAX_SNAPSHOTS} snapshots."),
            &manage_schema,
        ),
        tool("sandbox_info", "Budgets, capabilities, built-in modules and host tools of this sandbox.", r#"{"type":"object","properties":{},"additionalProperties":false}"#),
    ];
    format!("{{\"tools\":{}}}", json_list(list))
}

type ToolResult = Result<(String, bool), String>;

impl CodeMode {
    pub fn new(policy: PolicyArgs, tools: Vec<HostTool>) -> Self {
        let catalog = parse(&catalog(&tools)).expect("valid Code Mode tool catalog");
        CodeMode { policy, tools, catalog, initialized: false, ready: false, cache: RefCell::default(), sessions: RefCell::default() }
    }

    /// Handle one JSON-RPC line (for tests and embedders); `None` for notifications.
    pub fn handle(&mut self, line: &str) -> Option<String> {
        crate::mcp::handle_line(self, line)
    }

    fn call(&self, name: &str, args: &Json) -> ToolResult {
        match name {
            "run_code" => self.run_code(args),
            "check_code" => self.check_code(args),
            "session_manage" => self.session_manage(args),
            "sandbox_info" => Ok((self.info(), false)),
            _ => Err(format!("unknown tool `{name}`")),
        }
    }

    fn dialect(args: &Json) -> Result<Dialect, String> {
        match args.get("dialect").and_then(Json::text) {
            None => Ok(Dialect::Python),
            Some(d) => Dialect::parse(d).ok_or_else(|| format!("dialect must be py or ptl, got `{d}`")),
        }
    }

    /// The caller's budget, at most the server's.
    fn clamp(args: &Json, key: &str, max: u64) -> u64 {
        match args.get(key) {
            Some(Json::Number(n)) => match n.parse::<f64>() {
                Ok(v) if v >= 1.0 && v < max as f64 => v as u64,
                _ => max,
            },
            _ => max,
        }
    }

    fn run_code(&self, args: &Json) -> ToolResult {
        let code = args.get("code").and_then(Json::text).ok_or("run_code needs `code`")?;
        let dialect = Self::dialect(args)?;
        let mut p = self.policy.clone();
        p.fuel = Self::clamp(args, "fuel", p.fuel);
        p.memory_mb = Self::clamp(args, "memory_mb", p.memory_mb as u64) as usize;
        p.timeout_ms = Self::clamp(args, "timeout_ms", p.timeout_ms);
        if let Some(Json::Number(n)) = args.get("seed") {
            p.seed = n.parse().map_err(|_| "seed must be a whole number below 2^64")?;
        }
        if let Some(id) = session_name(args, "session_id")? {
            return self.run_in_session(id, code, args, &p);
        }
        let mut sb = p.sandbox(dialect);
        let mut key = CacheKey {
            source_sha256: ptl_rt::sandbox::sha256_hex(code.as_bytes()),
            dialect: if dialect == Dialect::Python { "py" } else { "ptl" },
            inputs: vec![],
            files: vec![],
        };
        if let Some(files) = args.get("files") {
            for (path, text) in files.object()? {
                let text = text.text().ok_or_else(|| format!("files.{path} must be a string"))?;
                let normal = normalize_path(path);
                if normal.is_empty() || self.policy.mounts.iter().any(|m| m.path == normal) {
                    return Err(format!("files.{path}: the path is empty or a server mount"));
                }
                sb = sb.with_virtual_text(&normal, text);
                key.files.push(normal);
            }
        }
        key.files.sort();
        if let Some(inputs) = args.get("inputs") {
            // A JSON object: names come sorted and `dump` is canonical.
            for (name, value) in inputs.object()? {
                let text = value.dump();
                let value = json_value(&text).map_err(|e| format!("inputs.{name}: {e}"))?;
                sb = sb.with_input(name, value);
                key.inputs.push((name.clone(), text));
            }
        }
        for tool in &self.tools {
            let tool = tool.clone();
            sb.register_tool(&tool.name.clone(), move |args, _| tool.call(args));
        }
        let (receipt, hit) = self.run_cached(&mut sb, code, key);
        let mut json = receipt.to_json();
        json.pop();
        json.push_str(&format!(",\"limits\":{},\"cache\":\"{}\"}}", p.limits_json(), if hit { "hit" } else { "miss" }));
        Ok((json, !receipt.ok))
    }

    /// The files of a call, checked (never a server mount).
    fn call_files<'a>(&self, args: &'a Json) -> Result<Vec<(String, &'a str)>, String> {
        let mut out = vec![];
        if let Some(files) = args.get("files") {
            for (path, text) in files.object()? {
                let text = text.text().ok_or_else(|| format!("files.{path} must be a string"))?;
                let normal = normalize_path(path);
                if normal.is_empty() || self.policy.mounts.iter().any(|m| m.path == normal) {
                    return Err(format!("files.{path}: the path is empty or a server mount"));
                }
                out.push((normal, text));
            }
        }
        Ok(out)
    }

    /// A new workspace with the server's mounts and tools, plus the call's inputs.
    fn new_workspace(&self, p: &PolicyArgs, dialect: Dialect, args: &Json) -> Result<SandboxWorkspace, String> {
        let mut sb = p.sandbox(dialect);
        if let Some(inputs) = args.get("inputs") {
            for (name, value) in inputs.object()? {
                let value = json_value(&value.dump()).map_err(|e| format!("inputs.{name}: {e}"))?;
                sb = sb.with_input(name, value);
            }
        }
        for tool in &self.tools {
            let tool = tool.clone();
            sb.register_tool(&tool.name.clone(), move |args, _| tool.call(args));
        }
        Ok(sb.workspace())
    }

    /// `run_code` with a `session_id`: one turn in that session (made on first use).
    fn run_in_session(&self, id: &str, code: &str, args: &Json, p: &PolicyArgs) -> ToolResult {
        let files = self.call_files(args)?;
        let mut sessions = self.sessions.borrow_mut();
        if !sessions.live.contains_key(id) {
            if sessions.live.len() >= MAX_SESSIONS {
                return Err(format!("too many sessions (at most {MAX_SESSIONS}); delete one with session_manage"));
            }
            let dialect = Self::dialect(args)?;
            let ws = self.new_workspace(p, dialect, args)?;
            sessions.live.insert(id.to_string(), Session { ws, dialect });
        } else if args.get("inputs").is_some() {
            return Err("`inputs` bind only when a call makes its session (use files or code to add data)".into());
        }
        let session = sessions.live.get_mut(id).expect("the session exists");
        let dialect = match args.get("dialect") {
            Some(_) => Self::dialect(args)?,
            None => session.dialect,
        };
        let ws = &mut session.ws;
        // The call's budgets (never above the server's) hold for this turn.
        ws.policy_mut().limits = p.policy(dialect).limits;
        for (path, text) in files {
            ws.virtual_fs_mut().insert(&path, text.as_bytes().to_vec(), false);
        }
        let receipt = ws.eval_with_dialect(code, dialect);
        let variables = json_list(ws.variables().iter().map(|v| crate::error::json_str(v)));
        let mut json = receipt.to_json();
        json.pop();
        let session = Obj::new().str("id", id).num("turns", ws.turns()).raw("variables", &variables).finish();
        json.push_str(&format!(",\"limits\":{},\"session\":{session}}}", p.limits_json()));
        Ok((json, !receipt.ok))
    }

    fn session_manage(&self, args: &Json) -> ToolResult {
        let action = args.get("action").and_then(Json::text).ok_or("session_manage needs `action`")?;
        let session_id = session_name(args, "session_id")?;
        let snapshot_id = session_name(args, "snapshot_id")?;
        let new_id = session_name(args, "new_session_id")?;
        let dialect = args.get("dialect").map(|_| Self::dialect(args)).transpose()?;
        let mut guard = self.sessions.borrow_mut();
        let s = &mut *guard;
        let unknown_session = |id: &str| format!("unknown session `{id}`");
        let unknown_snapshot = |id: &str| format!("unknown snapshot `{id}`");
        let mut out = Obj::new().str("schema", "ptl.session/1").bool("ok", true).str("action", action);
        match action {
            "snapshot" => {
                let id = need(session_id, "session_id", action)?;
                let snap_id = need(snapshot_id, "snapshot_id", action)?;
                let session = s.live.get(id).ok_or_else(|| unknown_session(id))?;
                if !s.snapshots.contains_key(snap_id) && s.snapshots.len() >= MAX_SNAPSHOTS {
                    return Err(format!("too many snapshots (at most {MAX_SNAPSHOTS}); delete one with session_manage"));
                }
                let snap = session.ws.snapshot();
                out = out.str("session_id", id).str("snapshot_id", snap_id).raw("variables", &json_list(snap.variables().iter().map(|v| crate::error::json_str(v))));
                s.snapshots.insert(snap_id.to_string(), (snap, session.dialect));
            }
            "fork" => {
                let snap_id = need(snapshot_id, "snapshot_id", action)?;
                let new = need(new_id, "new_session_id", action)?;
                let (snap, d) = s.snapshots.get(snap_id).ok_or_else(|| unknown_snapshot(snap_id))?;
                if s.live.contains_key(new) {
                    return Err(format!("session `{new}` already exists"));
                }
                if s.live.len() >= MAX_SESSIONS {
                    return Err(format!("too many sessions (at most {MAX_SESSIONS}); delete one with session_manage"));
                }
                let session = Session { ws: snap.fork(), dialect: dialect.unwrap_or(*d) };
                out = out.str("snapshot_id", snap_id).str("session_id", new).str("dialect", dialect_name(session.dialect));
                s.live.insert(new.to_string(), session);
            }
            "restore" => {
                let id = need(session_id, "session_id", action)?;
                let snap_id = need(snapshot_id, "snapshot_id", action)?;
                let (snap, _) = s.snapshots.get(snap_id).ok_or_else(|| unknown_snapshot(snap_id))?;
                let session = s.live.get_mut(id).ok_or_else(|| unknown_session(id))?;
                session.ws.restore(snap);
                out = out.str("session_id", id).str("snapshot_id", snap_id).raw("variables", &json_list(session.ws.variables().iter().map(|v| crate::error::json_str(v))));
            }
            "reset" => {
                let id = need(session_id, "session_id", action)?;
                let session = s.live.get_mut(id).ok_or_else(|| unknown_session(id))?;
                session.ws.reset();
                if let Some(d) = dialect {
                    session.dialect = d;
                }
                out = out.str("session_id", id);
            }
            "delete" => {
                if session_id.is_none() && snapshot_id.is_none() {
                    return Err("session_manage delete needs `session_id` or `snapshot_id`".into());
                }
                if let Some(id) = session_id {
                    s.live.remove(id).ok_or_else(|| unknown_session(id))?;
                    out = out.str("session_id", id);
                }
                if let Some(id) = snapshot_id {
                    s.snapshots.remove(id).ok_or_else(|| unknown_snapshot(id))?;
                    out = out.str("snapshot_id", id);
                }
            }
            "list" => {}
            other => return Err(format!("unknown action `{other}` (snapshot, fork, restore, reset, delete, list)")),
        }
        let sessions = json_list(s.live.iter().map(|(id, x)| {
            Obj::new()
                .str("id", id)
                .str("dialect", dialect_name(x.dialect))
                .num("turns", x.ws.turns())
                .raw("variables", &json_list(x.ws.variables().iter().map(|v| crate::error::json_str(v))))
                .finish()
        }));
        let snapshots = json_list(s.snapshots.keys().map(|k| crate::error::json_str(k)));
        out = out.raw("sessions", &sessions).raw("snapshots", &snapshots).num("max_sessions", MAX_SESSIONS).num("max_snapshots", MAX_SNAPSHOTS);
        Ok((out.finish(), false))
    }

    /// Run `code` from the compiled cache (`true`), or compile, cache and run it (`false`).
    /// The receipt is the one `Sandbox::eval` gives either way.
    fn run_cached(&self, sb: &mut crate::sandbox::Sandbox, code: &str, key: CacheKey) -> (crate::sandbox::ExecutionReceipt, bool) {
        let mut cache = self.cache.borrow_mut();
        if let Some(program) = cache.get(&key).filter(|p| sb.runs_compiled(p)) {
            cache.hits += 1;
            drop(cache);
            return (sb.eval_compiled(&program), true);
        }
        cache.misses += 1;
        let program = match sb.compile(code) {
            Ok(p) => p,
            // Programs that do not compile are not cached: the receipt carries the errors.
            Err(receipt) => return (receipt, false),
        };
        if sb.runs_compiled(&program) {
            cache.put(key, program.clone());
        }
        drop(cache);
        (sb.eval_compiled(&program), false)
    }

    fn check_code(&self, args: &Json) -> ToolResult {
        let code = args.get("code").and_then(Json::text).ok_or("check_code needs `code`")?;
        let dialect = Self::dialect(args)?;
        let file = if dialect == Dialect::Python { "main.py" } else { "main.ptl" };
        // Imports resolve against the server's mounts only, never the host disk.
        let vfs = self.policy.virtual_fs();
        let mut loader = |p: &std::path::Path| -> Result<String, String> {
            let path = p.to_string_lossy();
            let bytes = vfs.get(&path).ok_or_else(|| format!("R222 capability denied: import of {path} (not in the virtual filesystem)"))?;
            String::from_utf8(bytes.to_vec()).map_err(|_| format!("{path} is not UTF-8"))
        };
        // Publishing a fix verifies it by checking the whole program again, once per fix. Code
        // from an agent can carry hundreds of errors (deeply nested broken blocks), so verify
        // only when there are few fixes; otherwise report the diagnostics without fixes.
        let diags = match dialect {
            Dialect::Yukon => {
                let mut quick = crate::yukon::check_typed_unverified(code, file, &mut loader).diags;
                if quick.iter().map(|d| d.fixes.len()).sum::<usize>() <= MAX_VERIFIED_FIXES {
                    crate::py_dialect::check_with_loader(code, file, dialect, &mut loader)
                } else {
                    quick.iter_mut().for_each(|d| d.fixes.clear());
                    quick
                }
            }
            Dialect::Python => crate::py_dialect::check_with_loader(code, file, dialect, &mut loader),
        };
        let ok = !diags.iter().any(|d| d.is_error());
        let items = diags.iter().map(|d| {
            let (line, col) = d.at.as_ref().map_or((0, 0), |a| (a.line, a.col));
            Obj::new()
                .str("code", &d.code)
                .str("severity", d.sev.as_str())
                .num("line", line)
                .num("col", col)
                .str("message", &d.msg)
                .raw("hint", &d.hint.as_deref().map_or("null".into(), crate::error::json_str))
                .raw("fix", &d.fixes.first().map_or("null".into(), fix_json))
                .finish()
        });
        let out = Obj::new()
            .str("schema", "ptl.check-code/1")
            .bool("ok", ok)
            .str("dialect", if dialect == Dialect::Python { "py" } else { "ptl" })
            .raw("diagnostics", &json_list(items))
            .finish();
        Ok((out, false))
    }

    fn info(&self) -> String {
        let p = &self.policy;
        let strs = |xs: &mut dyn Iterator<Item = &str>| json_list(xs.map(crate::error::json_str));
        let network = if p.allow_hosts.is_empty() { "false".to_string() } else { strs(&mut p.allow_hosts.iter().map(String::as_str)) };
        let capabilities = Obj::new()
            .str("filesystem", "virtual only")
            .raw("network", &network)
            .bool("subprocess", false)
            .bool("env", false)
            .bool("native", false)
            .bool("threads", false)
            .finish();
        let mounts = json_list(p.mounts.iter().map(|m| {
            Obj::new().str("path", &m.path).num("bytes", m.bytes.len()).bool("writable", m.writable).finish()
        }));
        let tools = json_list(self.tools.iter().map(|t| {
            Obj::new().str("name", &t.name).str("call", &format!("tools.{}(...)", t.name)).str("kind", t.kind_name()).str("description", &t.description).finish()
        }));
        Obj::new()
            .str("schema", "ptl.code-mode-info/1")
            .str("version", crate::VERSION)
            .raw("dialects", r#"["py","ptl"]"#)
            .str("default_dialect", "py")
            .raw("limits", &p.limits_json())
            .bool("jit", p.jit)
            .bool("deterministic", p.deterministic)
            .raw("capabilities", &capabilities)
            .raw("modules", &strs(&mut ptl_py::library().into_iter()))
            .str("numpy", "import numpy as np: arrays (float64 default), broadcasting, indexing, reductions, linalg, fft, random with NumPy's own streams; no float16, complex64, datetime64 or masked arrays")
            .raw("mounts", &mounts)
            .raw("tools", &tools)
            .raw("compiled_cache", &self.cache.borrow().json())
            .raw("sessions", &{
                let s = self.sessions.borrow();
                Obj::new().num("live", s.live.len()).num("max", MAX_SESSIONS).num("snapshots", s.snapshots.len()).num("max_snapshots", MAX_SNAPSHOTS).finish()
            })
            .str("files", "open(p), pathlib, os, shutil, tempfile, csv, json; read_file(p), write_file(p, s), csv.read(p) on virtual files")
            .str("result", "the last top-level expression (else a global `result`)")
            .finish()
    }
}

impl Rpc for CodeMode {
    fn notify(&mut self, method: &str) {
        if method == "notifications/initialized" && self.initialized {
            self.ready = true;
        }
    }

    fn request(&mut self, method: &str, params: &Json) -> Result<String, (i32, String)> {
        if method == "ping" {
            return Ok("{}".into());
        }
        if method == "initialize" {
            check_initialize(self.initialized, params)?;
            self.initialized = true;
            let asked = params.get("protocolVersion").and_then(Json::text).unwrap_or("");
            let version = PROTOCOL_VERSIONS.iter().find(|v| **v == asked).unwrap_or(&PROTOCOL_VERSIONS[0]);
            return Ok(Obj::new()
                .str("protocolVersion", version)
                .raw("capabilities", r#"{"tools":{"listChanged":false}}"#)
                .raw("serverInfo", &Obj::new().str("name", "potato-code-mode").str("version", crate::VERSION).finish())
                .str("instructions", INSTRUCTIONS)
                .finish());
        }
        if !self.ready {
            return Err((-32000, "initialize and send notifications/initialized first".into()));
        }
        match method {
            "tools/list" => {
                no_cursor(params)?;
                Ok(self.catalog.dump())
            }
            "tools/call" => {
                let name = params.get("name").and_then(Json::text).ok_or((-32602, "tools/call needs a name".to_string()))?;
                let definition = self
                    .catalog
                    .get("tools")
                    .and_then(Json::array)
                    .and_then(|ts| ts.iter().find(|t| t.get("name").and_then(Json::text) == Some(name)))
                    .ok_or((-32602, format!("unknown tool `{name}`")))?;
                let empty = Json::Object(BTreeMap::new());
                let args = params.get("arguments").unwrap_or(&empty);
                let result = schema::validate(args, definition.get("inputSchema").unwrap()).and_then(|()| self.call(name, args));
                let (raw, is_error) = match result {
                    Ok(r) => r,
                    Err(msg) => (crate::mcp::tool_error("A606", &msg).0, true),
                };
                Ok(Obj::new()
                    .raw("content", &format!("[{}]", Obj::new().str("type", "text").str("text", &raw).finish()))
                    .raw("structuredContent", &raw)
                    .bool("isError", is_error)
                    .finish())
            }
            _ => Err((-32601, format!("unknown method `{method}`"))),
        }
    }
}

/// `potato code-mode ...`; `None` for other commands.
pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("code-mode") {
        return None;
    }
    let (policy, tools) = match configure(&args[1..]) {
        Ok(Some(s)) => s,
        Ok(None) => {
            print!("{USAGE}");
            return Some(0);
        }
        Err(msg) => {
            eprintln!("potato code-mode: {msg}\nTry: potato code-mode --help");
            return Some(2);
        }
    };
    Some(
        std::thread::Builder::new()
            .name("potato-code-mode".into())
            .stack_size(64 << 20)
            .spawn(move || {
                // Made on the server thread: sessions hold thread-local (`Rc`) values.
                let mut server = CodeMode::new(policy, tools);
                serve_with(&mut server, io::stdin().lock(), io::stdout().lock())
            })
            .map_or(70, |t| match t.join() {
                Ok(Ok(())) => 0,
                Ok(Err(e)) => {
                    eprintln!("code-mode I/O: {e}");
                    70
                }
                Err(_) => 70,
            }),
    )
}

/// The server's policy and host tools for these flags; `Ok(None)` for `--help`.
fn configure(args: &[String]) -> Result<Option<(PolicyArgs, Vec<HostTool>)>, String> {
    let mut policy = PolicyArgs::default();
    let mut tools = vec![];
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        match flag_name(arg) {
            "-h" | "--help" => return Ok(None),
            "--tools-manifest" => {
                let path = flag_value(args, &mut i, "--tools-manifest")?;
                let text = std::fs::read_to_string(path).map_err(|e| format!("cannot read {path}: {e}"))?;
                tools = load_manifest(&text).map_err(|e| format!("{path}: {e}"))?;
            }
            _ if policy.take(args, &mut i)? => {}
            _ => return Err(format!("unknown argument {arg}")),
        }
        i += 1;
    }
    Ok(Some((policy, tools)))
}
