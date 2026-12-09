//! A4: opt-in MCP 2025-06-18, hand-written newline-delimited JSON-RPC on stdio.
//! CLI adapters remain the source of truth for envelopes and guarded operations.
pub(crate) mod json;
pub(crate) mod schema;
mod tools;
mod resources;

use crate::error::{Diag, envelope::Usage, render::Obj};
use json::{Json, parse};
use std::{collections::BTreeMap, io::{self, BufRead, Write}, path::PathBuf};

pub const PROTOCOL_VERSION: &str = "2025-06-18";
pub const INSTRUCTIONS: &str = "Read `ptl_spec` once. Then: outline/show → edit → check → test → profile. Apply `machine` fixes with `ptl_fix`.";
pub const TOOL_DEFINITIONS: &str = include_str!("mcp/tools.json");
const MAX_REQUEST: usize = 1024 * 1024;
const MAX_SESSIONS: usize = 32;

pub struct Server {
    executable: PathBuf,
    initialized: bool,
    ready: bool,
    catalog: Json,
    sessions: BTreeMap<String, crate::interp::yukon::repl::Session>,
}
impl Server {
    pub fn new(executable: PathBuf) -> Self {
        Self {executable, initialized:false, ready:false, catalog:parse(TOOL_DEFINITIONS).expect("checked MCP schemas"), sessions:BTreeMap::new()}
    }
    /// Notifications have no response. Malformed documents and invalid requests do.
    pub fn handle(&mut self, line: &str) -> Option<String> {
        handle_line(self, line)
    }
    fn request(&mut self, method: &str, params: &Json) -> Result<String, (i32, String)> {
        if method == "ping" {return Ok("{}".into());}
        if method == "initialize" {
            check_initialize(self.initialized, params)?;
            self.initialized = true;
            return Ok(Obj::new().str("protocolVersion", PROTOCOL_VERSION)
                .raw("capabilities", "{\"tools\":{\"listChanged\":false},\"resources\":{\"subscribe\":false,\"listChanged\":false}}")
                .raw("serverInfo", &Obj::new().str("name", "potato").str("version", crate::VERSION).finish())
                .str("instructions", INSTRUCTIONS).finish());
        }
        if !self.ready {return Err((-32000, "initialize and send notifications/initialized first".into()));}
        match method {
            "tools/list" => { no_cursor(params)?; Ok(self.catalog.dump()) },
            "tools/call" => {
                let name = params.get("name").and_then(Json::text).ok_or((-32602, "tools/call needs a name".into()))?;
                let definition = self.catalog.get("tools").and_then(Json::array).unwrap().iter().find(|t| t.get("name").and_then(Json::text) == Some(name)).cloned().ok_or((-32602, format!("unknown tool `{name}`")))?;
                let empty = Json::Object(BTreeMap::new());
                let args = params.get("arguments").unwrap_or(&empty);
                let (raw, is_error) = match schema::validate(args, definition.get("inputSchema").unwrap()) {
                    Ok(()) => self.call(name, args),
                    Err(msg) => tool_error("A606", &msg),
                };
                Ok(Obj::new().raw("content", &format!("[{}]", Obj::new().str("type", "text").str("text", &raw).finish()))
                    .raw("structuredContent", &raw).bool("isError", is_error).finish())
            }
            "resources/list" => { no_cursor(params)?; Ok(resources::list()) },
            "resources/templates/list" => { no_cursor(params)?; Ok(resources::templates()) },
            "resources/read" => {
                let uri = params.get("uri").and_then(Json::text).ok_or((-32602, "resources/read needs uri".into()))?;
                resources::read(uri).ok_or((-32002, format!("resource not found: {uri}")))
            }
            _ => Err((-32601, format!("unknown method `{method}`"))),
        }
    }
}
impl Rpc for Server {
    fn notify(&mut self, method: &str) {
        if method == "notifications/initialized" && self.initialized { self.ready = true; }
    }
    fn request(&mut self, method: &str, params: &Json) -> Result<String, (i32, String)> {
        Server::request(self, method, params)
    }
}

/// One stdio JSON-RPC server: `potato mcp` and `potato code-mode` share the framing below.
pub(crate) trait Rpc {
    fn notify(&mut self, method: &str);
    fn request(&mut self, method: &str, params: &Json) -> Result<String, (i32, String)>;
}

/// Decode one JSON-RPC 2.0 line, route it, and encode the reply. Notifications and responses
/// to server messages get none; malformed documents and invalid requests do.
pub(crate) fn handle_line(server: &mut impl Rpc, line: &str) -> Option<String> {
    let request = match parse(line) {Ok(v) => v, Err(e) => return Some(rpc_error("null", -32700, &e))};
    let object = match request.object() {Ok(v) => v, Err(_) => return Some(rpc_error("null", -32600, "one JSON-RPC object is required; batches are not supported"))};
    let id = match object.get("id") {
        None => None,
        Some(Json::String(_)) => object.get("id").map(Json::dump),
        Some(Json::Number(n)) if !n.contains(['.', 'e', 'E']) => object.get("id").map(Json::dump),
        _ => return Some(rpc_error("null", -32600, "id must be a string or integer")),
    };
    if !object.contains_key("method") && (object.contains_key("result") || object.contains_key("error")) {return None;}
    if request.get("jsonrpc").and_then(Json::text) != Some("2.0") || request.get("method").and_then(Json::text).is_none() {
        return Some(rpc_error(id.as_deref().unwrap_or("null"), -32600, "expected jsonrpc 2.0 and a method string"));
    }
    let method = request.get("method").and_then(Json::text).unwrap();
    let Some(id) = id else { server.notify(method); return None; };
    let empty = Json::Object(BTreeMap::new());
    let params = request.get("params").unwrap_or(&empty);
    if params.object().is_err() {return Some(rpc_error(&id, -32602, "params must be an object"));}
    Some(match server.request(method, params) {
        Ok(raw) => Obj::new().str("jsonrpc", "2.0").raw("id", &id).raw("result", &raw).finish(),
        Err((code, msg)) => rpc_error(&id, code, &msg),
    })
}

/// The shared `initialize` checks: once only, with protocolVersion, capabilities and clientInfo.
pub(crate) fn check_initialize(already: bool, params: &Json) -> Result<(), (i32, String)> {
    if already {return Err((-32600, "server is already initialized".into()));}
    if params.get("protocolVersion").and_then(Json::text).is_none() || params.get("capabilities").is_none_or(|v| v.object().is_err()) || params.get("clientInfo").is_none_or(|v| v.get("name").and_then(Json::text).is_none() || v.get("version").and_then(Json::text).is_none()) {
        return Err((-32602, "initialize needs protocolVersion, capabilities and clientInfo {name, version}".into()));
    }
    Ok(())
}

pub(crate) fn no_cursor(params: &Json) -> Result<(), (i32, String)> {
    if params.get("cursor").is_some() {Err((-32602, "this list has one page; omit cursor".into()))} else {Ok(())}
}
pub(crate) fn rpc_error(id: &str, code: i32, msg: &str) -> String {
    Obj::new().str("jsonrpc", "2.0").raw("id", id).raw("error", &Obj::new().num("code", code).str("message", msg).finish()).finish()
}
pub(crate) fn tool_error(code: &str, msg: &str) -> (String, bool) {
    (Obj::new().str("schema", "ptl.tool-error/2").bool("ok", false).raw("diags", &format!("[{}]", Diag::new(code, msg).to_json())).finish(), true)
}
/// Bounded framing also recovers after an oversized line; stdout contains MCP only.
pub fn serve(input: impl BufRead, output: impl Write, executable: PathBuf) -> io::Result<()> {
    serve_with(&mut Server::new(executable), input, output)
}

/// Newline-delimited JSON-RPC on `input`/`output` until end of input.
pub(crate) fn serve_with(server: &mut impl Rpc, mut input: impl BufRead, mut output: impl Write) -> io::Result<()> {
    loop {
        let mut line = Vec::new();
        let mut oversized = false;
        loop {
            let buffer = input.fill_buf()?;
            if buffer.is_empty() {break;}
            let end = buffer.iter().position(|&b| b == b'\n');
            let count = end.map_or(buffer.len(), |n| n+1);
            if line.len().saturating_add(count) > MAX_REQUEST {oversized = true;}
            if !oversized {line.extend_from_slice(&buffer[..count]);}
            input.consume(count);
            if end.is_some() {break;}
        }
        if line.is_empty() && !oversized {return Ok(());}
        let reply = if oversized {Some(rpc_error("null", -32600, "request exceeds 1 MiB; split it into smaller calls"))}
            else {match std::str::from_utf8(&line) {Ok(text) => handle_line(server, text), Err(_) => Some(rpc_error("null", -32700, "request is not UTF-8"))}};
        if let Some(reply) = reply {writeln!(output, "{reply}")?; output.flush()?;}
    }
}
pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) == Some("fmt") && args.iter().any(|a| a == "--json") {
        return Some(format_dispatch(&args[1..]));
    }
    if args.first().map(String::as_str) != Some("mcp") {return None;}
    if args.len() != 1 {
        eprintln!("{}", Usage::new("mcp takes no arguments", "potato mcp (stdio)").to_text());return Some(2);
    }
    Some(std::thread::Builder::new().name("potato-mcp".into()).stack_size(64*1024*1024).spawn(|| {
        let executable = std::env::current_exe()?;
        serve(io::stdin().lock(), io::stdout().lock(), executable)
    }).map_or(70, |t| match t.join() {Ok(Ok(())) => 0, Ok(Err(e)) => {eprintln!("MCP I/O: {e}");70}, Err(_) => 70}))
}

// A4 supplies the JSON adapter missing from the text formatter, sharing its exact
// result with ptl_fmt. The existing text-formatting command is unchanged.
fn format_dispatch(args: &[String]) -> i32 {
    let mut paths = vec![];
    let mut check = false;
    for arg in args {
        match arg.as_str() {
            "--json" => {}, "--check" => check = true,
            s if s.starts_with('-') => {
                println!("{}", Usage::new(format!("unknown formatter option {s}"), "potato fmt [paths] [--check] --json").to_json());
                return 2;
            },
            path => paths.push(crate::error::json_str(path)),
        }
    }
    let request = parse(&Obj::new().raw("paths", &format!("[{}]", paths.join(","))).bool("check", check).finish()).unwrap();
    match tools::format_files(&request) {
        Ok(raw) => {
            let result = parse(&raw).unwrap();
            let failed = result.get("schema").and_then(Json::text) == Some("ptl.tool-error/2");
            let changed = result.get("changed").and_then(Json::array).is_some_and(|a| !a.is_empty());
            println!("{raw}");
            if failed {3} else if check && changed {1} else {0}
        },
        Err(msg) => {println!("{}", tool_error("A606", &msg).0);3},
    }
}
