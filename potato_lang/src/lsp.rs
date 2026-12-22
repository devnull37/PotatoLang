//! W-TOOL: `potato lsp`, a Language Server Protocol server on stdio.
//!
//! Hand-written JSON-RPC 2.0 with `Content-Length` framing, no dependencies. Every answer comes
//! from the code the CLI already uses: the resolver and type checker (`check_typed_with_loader`)
//! for diagnostics, hover, definition and completion; `agent::outline_source` for symbols;
//! `fmt::format_yukon` for formatting; the diagnostics' own `Fix` edits and `agent::fix` for code
//! actions. Open buffers overlay the disk, so imports see unsaved edits. Positions follow LSP
//! (0-based line, UTF-16 units) and are converted to Yukon's 1-based line and scalar column.
#[allow(dead_code)]
#[path = "mcp/json.rs"]
mod json;

use crate::error::diag::{App, Diag, Edit, Severity, Span};
use crate::error::json_str;
use crate::error::render::{json_list, Obj};
use crate::yukon::{self, ast::Pos, hir::Ty, resolver::BindingKind, TypedProgram};
use json::{parse, Json};
use std::collections::{BTreeMap, HashMap};
use std::io::{self, BufRead, Write};
use std::sync::OnceLock;

struct Doc {
    uri: String,
    text: String,
}

pub struct Server {
    docs: BTreeMap<String, Doc>,
    initialized: bool,
    shutdown: bool,
    exit: Option<i32>,
}

impl Default for Server {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------------------------
// Builtin documentation (builtins.toml)

struct BuiltinDoc {
    name: String,
    receiver: String,
    signature: String,
    doc: String,
}

fn builtin_docs() -> &'static Vec<BuiltinDoc> {
    static DOCS: OnceLock<Vec<BuiltinDoc>> = OnceLock::new();
    DOCS.get_or_init(|| {
        include_str!("../../builtins.toml")
            .split("[[builtin]]")
            .skip(1)
            .map(|block| {
                let field = |key: &str| {
                    block
                        .lines()
                        .find_map(|l| {
                            let (k, v) = l.split_once('=')?;
                            (k.trim() == key).then(|| v.trim())
                        })
                        .map(|v| v.trim_matches('"').replace("\\\"", "\"").replace("\\\\", "\\"))
                        .unwrap_or_default()
                };
                BuiltinDoc { name: field("name"), receiver: field("receiver"), signature: field("signature"), doc: field("doc") }
            })
            .collect()
    })
}

// ---------------------------------------------------------------------------------------------
// Positions

fn line_of(text: &str, line0: usize) -> &str {
    text.split('\n').nth(line0).map(|l| l.strip_suffix('\r').unwrap_or(l)).unwrap_or("")
}

/// LSP (line, UTF-16 character) to Yukon (1-based line, 1-based scalar column).
fn to_ptl(text: &str, line: u32, character: u32) -> (u32, u32) {
    let mut units = 0u32;
    let mut col = 1u32;
    for c in line_of(text, line as usize).chars() {
        if units >= character {
            break;
        }
        units += c.len_utf16() as u32;
        col += 1;
    }
    (line + 1, col)
}

/// Yukon (1-based line, 1-based scalar column) to LSP (0-based line, UTF-16 character).
fn to_lsp(text: &str, line: usize, col: usize) -> (usize, usize) {
    let line0 = line.saturating_sub(1);
    let units = line_of(text, line0).chars().take(col.saturating_sub(1)).map(char::len_utf16).sum();
    (line0, units)
}

fn range_json(text: &str, s: &Span) -> String {
    let (l0, c0) = to_lsp(text, s.line, s.col);
    let (mut l1, mut c1) = to_lsp(text, s.end_line, s.end_col);
    if (l1, c1) <= (l0, c0) {
        // A zero-width span is invisible in editors: widen it to the next character.
        l1 = l0;
        let width = line_of(text, l0).chars().nth(s.col.saturating_sub(1)).map(char::len_utf16).unwrap_or(0);
        c1 = c0 + width.max(if line_of(text, l0).is_empty() { 0 } else { 1 });
    }
    range4(l0, c0, l1, c1)
}

fn range4(l0: usize, c0: usize, l1: usize, c1: usize) -> String {
    format!("{{\"start\":{{\"line\":{l0},\"character\":{c0}}},\"end\":{{\"line\":{l1},\"character\":{c1}}}}}")
}

fn pos_range(text: &str, p: Pos, file: &str) -> String {
    range_json(text, &p.span(file))
}

fn contains(p: Pos, line: u32, col: u32) -> bool {
    (p.line, p.col) <= (line, col) && (line, col) < (p.end_line, p.end_col)
}

fn extent(p: Pos) -> (u32, u32) {
    (p.end_line - p.line, if p.line == p.end_line { p.end_col - p.col } else { p.end_col })
}

// ---------------------------------------------------------------------------------------------
// URIs

fn uri_to_path(uri: &str) -> String {
    let rest = uri.strip_prefix("file://").unwrap_or(uri);
    let bytes = rest.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
            if let Some(v) = hex {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn path_to_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~' | b':') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------
// The server

impl Server {
    pub fn new() -> Self {
        Self { docs: BTreeMap::new(), initialized: false, shutdown: false, exit: None }
    }

    /// `Some(code)` once the client sent `exit`.
    pub fn exit_code(&self) -> Option<i32> {
        self.exit
    }

    /// Handle one JSON-RPC message; returns the messages to send (a response and/or
    /// notifications such as `publishDiagnostics`).
    pub fn handle(&mut self, message: &str) -> Vec<String> {
        let request = match parse(message) {
            Ok(v) => v,
            Err(e) => return vec![rpc_error("null", -32700, &e)],
        };
        let Some(method) = request.get("method").and_then(Json::text) else {
            return Vec::new(); // a response to a server request (we send none) or junk
        };
        let id = request.get("id").map(Json::dump);
        let empty = Json::Object(BTreeMap::new());
        let params = request.get("params").unwrap_or(&empty);
        let mut out = Vec::new();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.dispatch(method, params, id.is_some(), &mut out)));
        let result = match outcome {
            Ok(r) => r,
            Err(_) => Err((-32603, "internal error while handling the request".to_string())),
        };
        if let Some(id) = id {
            out.push(match result {
                Ok(raw) => Obj::new().str("jsonrpc", "2.0").raw("id", &id).raw("result", &raw).finish(),
                Err((code, msg)) => rpc_error(&id, code, &msg),
            });
        }
        out
    }

    fn dispatch(&mut self, method: &str, params: &Json, is_request: bool, out: &mut Vec<String>) -> Result<String, (i32, String)> {
        if !self.initialized && method != "initialize" && method != "exit" {
            return if is_request { Err((-32002, "server is not initialized".into())) } else { Ok("null".into()) };
        }
        if self.shutdown && is_request && method != "shutdown" {
            return Err((-32600, "server is shutting down".into()));
        }
        match method {
            "initialize" => {
                self.initialized = true;
                Ok(Obj::new()
                    .raw("capabilities", &capabilities())
                    .raw("serverInfo", &Obj::new().str("name", "potato lsp").str("version", crate::VERSION).finish())
                    .finish())
            }
            "initialized" | "$/cancelRequest" | "$/setTrace" | "workspace/didChangeConfiguration" | "textDocument/didSave" => Ok("null".into()),
            "shutdown" => {
                self.shutdown = true;
                Ok("null".into())
            }
            "exit" => {
                self.exit = Some(if self.shutdown { 0 } else { 1 });
                Ok("null".into())
            }
            "textDocument/didOpen" => {
                let td = params.get("textDocument").ok_or((-32602, "textDocument required".into()))?;
                let uri = td.get("uri").and_then(Json::text).ok_or((-32602, "uri required".into()))?;
                let text = td.get("text").and_then(Json::text).unwrap_or("");
                self.docs.insert(uri_to_path(uri), Doc { uri: uri.into(), text: text.into() });
                out.push(self.diagnostics_notification(&uri_to_path(uri)));
                Ok("null".into())
            }
            "textDocument/didChange" => {
                let (uri, path) = self.target(params)?;
                // Full sync: the last change carries the whole text.
                if let Some(text) = params.get("contentChanges").and_then(Json::array).and_then(|c| c.last()).and_then(|c| c.get("text")).and_then(Json::text) {
                    self.docs.insert(path.clone(), Doc { uri, text: text.into() });
                }
                out.push(self.diagnostics_notification(&path));
                Ok("null".into())
            }
            "textDocument/didClose" => {
                let (uri, path) = self.target(params)?;
                self.docs.remove(&path);
                out.push(notification("textDocument/publishDiagnostics", &Obj::new().str("uri", &uri).raw("diagnostics", "[]").finish()));
                Ok("null".into())
            }
            "textDocument/hover" => self.with_doc(params, |s, path, text| s.hover(params, path, text)),
            "textDocument/definition" => self.with_doc(params, |s, path, text| s.definition(params, path, text)),
            "textDocument/documentSymbol" => self.with_doc(params, |s, path, text| Ok(s.document_symbols(path, text))),
            "textDocument/formatting" => self.with_doc(params, |_, path, text| Ok(formatting(path, text))),
            "textDocument/completion" => self.with_doc(params, |s, path, text| s.completion(params, path, text)),
            "textDocument/codeAction" => self.with_doc(params, |s, path, text| s.code_actions(params, path, text)),
            "textDocument/signatureHelp" => self.with_doc(params, |s, path, text| s.signature_help(params, path, text)),
            "textDocument/references" => self.with_doc(params, |s, path, text| s.references(params, path, text)),
            "textDocument/rename" => self.with_doc(params, |s, path, text| s.rename(params, path, text)),
            _ if is_request => Err((-32601, format!("method `{method}` is not supported"))),
            _ => Ok("null".into()),
        }
    }

    fn target(&self, params: &Json) -> Result<(String, String), (i32, String)> {
        let uri = params.get("textDocument").and_then(|t| t.get("uri")).and_then(Json::text).ok_or((-32602, "textDocument.uri required".to_string()))?;
        Ok((uri.to_string(), uri_to_path(uri)))
    }

    fn with_doc(&self, params: &Json, f: impl FnOnce(&Server, &str, &str) -> Result<String, (i32, String)>) -> Result<String, (i32, String)> {
        let (_, path) = self.target(params)?;
        let text = match self.docs.get(&path) {
            Some(d) => d.text.clone(),
            None => std::fs::read_to_string(&path).map_err(|e| (-32602, format!("document {path} is not open: {e}")))?,
        };
        f(self, &path, &text)
    }

    fn is_python(path: &str) -> bool {
        crate::py_dialect::Dialect::for_path(path) == crate::py_dialect::Dialect::Python
    }

    fn analyze(&self, path: &str, text: &str) -> TypedProgram {
        let docs = &self.docs;
        yukon::check_typed_on_host(text, path, &mut |p| {
            let key = p.to_string_lossy();
            match docs.get(key.as_ref()) {
                Some(d) => Ok(d.text.clone()),
                None => std::fs::read_to_string(p).map_err(|e| e.to_string()),
            }
        })
    }

    fn analyze_python(&self, path: &str, text: &str) -> Result<(crate::py_dialect::Lowering, TypedProgram), Vec<Diag>> {
        let docs = &self.docs;
        let mut loader = |p: &std::path::Path| {
            let key = p.to_string_lossy();
            match docs.get(key.as_ref()) {
                Some(d) => Ok(d.text.clone()),
                None => std::fs::read_to_string(p).map_err(|e| e.to_string()),
            }
        };
        let mut check = |lowered: &str| yukon::check_typed_unverified(lowered, path, &mut loader);
        crate::py_dialect::lower_checked(text, path, 0, &mut check)
    }

    fn diagnostics_notification(&self, path: &str) -> String {
        let doc = &self.docs[path];
        let diags_vec: Vec<Diag> = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if Self::is_python(path) {
                // The same rules as `potato check`: Python decides what is valid.
                let docs = &self.docs;
                crate::py_dialect::check_with_loader(&doc.text, path, crate::py_dialect::Dialect::Python, &mut |p| match docs.get(p.to_string_lossy().as_ref()) {
                    Some(d) => Ok(d.text.clone()),
                    None => std::fs::read_to_string(p).map_err(|e| e.to_string()),
                })
            } else {
                self.analyze(path, &doc.text).diags
            }
        }))
        .unwrap_or_default();
        let diags: Vec<String> = diags_vec
            .iter()
            .filter(|d| d.at.as_ref().is_none_or(|a| a.file == path))
            .map(|d| diag_json(d, &doc.text))
            .collect();
        notification("textDocument/publishDiagnostics", &Obj::new().str("uri", &doc.uri).raw("diagnostics", &json_list(diags)).finish())
    }

    // -- hover ------------------------------------------------------------------------------

    fn hover(&self, params: &Json, path: &str, text: &str) -> Result<String, (i32, String)> {
        let (line, col) = cursor(params, text);
        if Self::is_python(path) {
            let (word, start) = word_at(text, line, col);
            if word.is_empty() {
                return Ok("null".into());
            }
            let pos = Pos::new(line, start, line, start + word.chars().count() as u32);
            let mut found: Option<String> = None;
            let after_dot = start > 1 && line_of(text, line as usize - 1).chars().nth(start as usize - 2) == Some('.');
            if !after_dot {
                if let Ok((_, checked)) = self.analyze_python(path, text) {
                    let hir = &checked.hir;
                    if let Some((id, b)) = hir.resolution.bindings.iter().enumerate().find(|(_, b)| b.name == word) {
                        let ty = &hir.bindings[id];
                        let head = match b.kind {
                            BindingKind::Function => format!("def {}: {}", b.name, ty),
                            BindingKind::Record => format!("class {}", b.name),
                            _ => format!("{}: {}", b.name, ty),
                        };
                        found = Some(format!("```python\n{head}\n```"));
                    }
                }
                if found.is_none() {
                    if let Some(d) = builtin_docs().iter().find(|d| d.name == word && d.receiver.is_empty()) {
                        found = Some(format!("```python\n{}\n```\n\n{}", d.signature, d.doc));
                    }
                }
            } else if let Some(d) = builtin_docs().iter().find(|d| d.name == word && !d.receiver.is_empty()) {
                found = Some(format!("```python\n{}\n```\n\n{}", d.signature, d.doc));
            }
            return Ok(match found {
                Some(md) => Obj::new()
                    .raw("contents", &Obj::new().str("kind", "markdown").str("value", &md).finish())
                    .raw("range", &pos_range(text, pos, path))
                    .finish(),
                None => "null".into(),
            });
        }
        let checked = self.analyze(path, text);
        let hir = &checked.hir;
        let res = &hir.resolution;
        let mut found: Option<(Pos, String)> = None;

        let by_ref = res.references.iter().filter(|(p, _)| contains(**p, line, col)).min_by_key(|(p, _)| extent(**p)).map(|(p, id)| (*p, *id));
        let by_decl = res.bindings.iter().enumerate().filter(|(_, b)| contains(b.pos, line, col)).map(|(i, b)| (b.pos, i)).next();
        if let Some((pos, id)) = by_ref.or(by_decl) {
            let b = &res.bindings[id];
            let kind = match b.kind {
                BindingKind::Let => "let",
                BindingKind::Var => "var",
                BindingKind::Param | BindingKind::MutableParam => "param",
                BindingKind::Loop => "loop",
                BindingKind::Function => "fn",
                BindingKind::Record => "type",
                BindingKind::Import => "import",
            };
            let ty = &hir.bindings[id];
            let head = match b.kind {
                BindingKind::Function => format!("fn {}: {}", b.name, ty),
                BindingKind::Record => format!("type {}", b.name),
                BindingKind::Import => format!("import {}", b.name),
                _ => format!("{kind} {}: {}", b.name, ty),
            };
            let mut body = fenced(&head);
            if matches!(b.kind, BindingKind::Function | BindingKind::Record) {
                if let Ok(outline) = crate::agent::outline_source(text, path) {
                    let sym = format!("{} {}", kind, b.name);
                    if let Some(doc) = outline.items.iter().find(|i| i.sym == sym).and_then(|i| i.doc.clone()) {
                        body.push_str(&format!("\n\n{doc}"));
                    }
                }
            }
            found = Some((pos, body));
        } else if let Some((pos, name)) = res.builtins.iter().filter(|(p, _)| contains(**p, line, col)).min_by_key(|(p, _)| extent(**p)).map(|(p, n)| (*p, *n)) {
            if let Some(d) = builtin_docs().iter().find(|d| d.name == name && d.receiver.is_empty()) {
                found = Some((pos, format!("{}\n\n{}", fenced(&d.signature), d.doc)));
            }
        }
        if found.is_none() {
            // A method name after a dot, e.g. `s.upper`.
            let (word, start) = word_at(text, line, col);
            if !word.is_empty() && start > 1 && line_of(text, line as usize - 1).chars().nth(start as usize - 2) == Some('.') {
                if let Some(d) = builtin_docs().iter().find(|d| d.name == word && !d.receiver.is_empty()) {
                    found = Some((Pos::new(line, start, line, start + word.chars().count() as u32), format!("{}\n\n{}", fenced(&d.signature), d.doc)));
                }
            }
        }
        if found.is_none() {
            let best = hir.expressions.iter().filter(|(p, _)| contains(**p, line, col)).min_by_key(|(p, _)| extent(**p));
            if let Some((p, ty)) = best {
                if *ty != Ty::Any {
                    found = Some((*p, fenced(&ty.to_string())));
                }
            }
        }
        Ok(match found {
            Some((pos, md)) => Obj::new()
                .raw("contents", &Obj::new().str("kind", "markdown").str("value", &md).finish())
                .raw("range", &pos_range(text, pos, path))
                .finish(),
            None => "null".into(),
        })
    }

    // -- definition -------------------------------------------------------------------------

    fn definition(&self, params: &Json, path: &str, text: &str) -> Result<String, (i32, String)> {
        let (line, col) = cursor(params, text);
        let location = |file: &str, body: &str, pos: Pos| Obj::new().str("uri", &self.uri_for(file)).raw("range", &pos_range(body, pos, file)).finish();
        if Self::is_python(path) {
            let (word, _) = word_at(text, line, col);
            if !word.is_empty() {
                if let Ok((lowering, checked)) = self.analyze_python(path, text) {
                    if let Some(b) = checked.hir.resolution.bindings.iter().find(|b| b.name == word) {
                        let (pl, pc) = lowering.python_pos(b.pos.line as usize, b.pos.col as usize);
                        let p = Pos::new(pl as u32, pc as u32, pl as u32, (pc + word.chars().count()) as u32);
                        return Ok(location(path, text, p));
                    }
                }
            }
            return Ok("null".into());
        }
        let checked = self.analyze(path, text);
        let res = &checked.hir.resolution;
        let read = |file: &str| self.docs.get(file).map(|d| d.text.clone()).or_else(|| std::fs::read_to_string(file).ok()).unwrap_or_default();

        let by_ref = res.references.iter().filter(|(p, _)| contains(**p, line, col)).min_by_key(|(p, _)| extent(**p)).map(|(_, id)| *id);
        if let Some(id) = by_ref {
            let b = &res.bindings[id];
            if b.kind == BindingKind::Import {
                if let Some(m) = res.modules.get(&b.name) {
                    return Ok(Obj::new().str("uri", &self.uri_for(&m.file)).raw("range", &range4(0, 0, 0, 0)).finish());
                }
            }
            return Ok(location(path, text, b.pos));
        }
        // `module.member`
        let (word, start) = word_at(text, line, col);
        if !word.is_empty() && start > 1 {
            let before: Vec<char> = line_of(text, line as usize - 1).chars().take(start as usize - 1).collect();
            if before.last() == Some(&'.') {
                let module: String = before[..before.len() - 1].iter().rev().take_while(|c| c.is_alphanumeric() || **c == '_').collect::<Vec<_>>().into_iter().rev().collect();
                if let Some(m) = res.modules.get(&module) {
                    if let Some(id) = m.resolution.scopes.first().and_then(|s| s.binding(&word)) {
                        let b = &m.resolution.bindings[id];
                        return Ok(location(&m.file, &read(&m.file), b.pos));
                    }
                }
            }
        }
        // A declaration's own name resolves to itself.
        if let Some(b) = res.bindings.iter().find(|b| contains(b.pos, line, col)) {
            return Ok(location(path, text, b.pos));
        }
        Ok("null".into())
    }

    fn uri_for(&self, file: &str) -> String {
        self.docs.get(file).map(|d| d.uri.clone()).unwrap_or_else(|| {
            let abs = std::fs::canonicalize(file).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| file.to_string());
            path_to_uri(&abs)
        })
    }

    // -- completion -------------------------------------------------------------------------

    fn completion(&self, params: &Json, path: &str, text: &str) -> Result<String, (i32, String)> {
        let (line, col) = cursor(params, text);
        let line_text = line_of(text, line as usize - 1);
        let chars: Vec<char> = line_text.chars().collect();
        let upto = (col as usize - 1).min(chars.len());
        let mut word_start = upto;
        while word_start > 0 && (chars[word_start - 1].is_alphanumeric() || chars[word_start - 1] == '_') {
            word_start -= 1;
        }
        let item = |label: &str, kind: u32, detail: &str, doc: &str| {
            let mut o = Obj::new().str("label", label).num("kind", kind).str("detail", detail);
            if !doc.is_empty() {
                o = o.raw("documentation", &Obj::new().str("kind", "markdown").str("value", doc).finish());
            }
            o.finish()
        };
        let mut items: Vec<String> = Vec::new();

        if Self::is_python(path) {
            if word_start > 0 && chars[word_start - 1] == '.' {
                let mut seen = std::collections::HashSet::new();
                for d in builtin_docs().iter().filter(|d| !d.receiver.is_empty()) {
                    if seen.insert(d.name.clone()) {
                        items.push(item(&d.name, 2, &d.signature, &d.doc));
                    }
                }
            } else {
                let mut seen = std::collections::HashSet::new();
                if let Ok((_, checked)) = self.analyze_python(path, text) {
                    for (id, b) in checked.hir.resolution.bindings.iter().enumerate() {
                        if b.name.starts_with("__") || !seen.insert(b.name.clone()) {
                            continue;
                        }
                        let kind = match b.kind {
                            BindingKind::Function => 3,
                            BindingKind::Record => 7,
                            _ => 6,
                        };
                        items.push(item(&b.name, kind, &checked.hir.bindings[id].to_string(), ""));
                    }
                }
                for d in builtin_docs().iter().filter(|d| d.receiver.is_empty() && !d.name.contains('.')) {
                    if seen.insert(d.name.clone()) {
                        items.push(item(&d.name, 3, &d.signature, &d.doc));
                    }
                }
                for kw in ["def", "class", "return", "if", "elif", "else", "for", "in", "while", "break", "continue", "pass", "import", "from", "as", "try", "except", "finally", "with", "lambda", "and", "or", "not", "is", "None", "True", "False", "assert", "del", "raise"] {
                    items.push(item(kw, 14, "keyword", ""));
                }
            }
            return Ok(Obj::new().bool("isIncomplete", false).raw("items", &json_list(items)).finish());
        }

        if word_start > 0 && chars[word_start - 1] == '.' {
            // Member completion: drop `.word` so the object expression parses and ends at the dot.
            let dot_col = word_start as u32; // 1-based column of the dot
            let stripped: String = text
                .split('\n')
                .enumerate()
                .map(|(i, l)| if i + 1 == line as usize { l.chars().take(word_start - 1).chain(l.chars().skip(upto)).collect::<String>() } else { l.to_string() })
                .collect::<Vec<_>>()
                .join("\n");
            let checked = self.analyze(path, &stripped);
            let hir = &checked.hir;
            let object: String = chars[..word_start - 1].iter().rev().take_while(|c| c.is_alphanumeric() || **c == '_').collect::<Vec<_>>().into_iter().rev().collect();
            let res = &hir.resolution;
            let mut done = false;
            if let Some(m) = res.modules.get(&object) {
                let top = &m.resolution.scopes[0];
                for id in &top.bindings {
                    let b = &m.resolution.bindings[*id];
                    let kind = match b.kind {
                        BindingKind::Function => 3,
                        BindingKind::Record => 22,
                        _ => 6,
                    };
                    items.push(item(&b.name, kind, "module member", ""));
                }
                done = true;
            } else if !object.is_empty() && res.scopes.first().is_some_and(|s| s.binding(&object).is_none()) && builtin_docs().iter().any(|d| d.receiver.is_empty() && d.name.starts_with(&format!("{object}."))) {
                let prefix = format!("{object}.");
                for d in builtin_docs().iter().filter(|d| d.receiver.is_empty() && d.name.starts_with(&prefix)) {
                    items.push(item(&d.name[prefix.len()..], 3, &d.signature, &d.doc));
                }
                done = !items.is_empty();
            }
            if !done {
                let ty = hir.expressions.iter().filter(|(p, _)| p.end_line == line && p.end_col == dot_col).max_by_key(|(p, _)| extent(**p)).map(|(_, t)| t.clone());
                if let Some(Ty::Record(name)) = &ty {
                    if let Some(fields) = res.bindings.iter().find(|b| b.kind == BindingKind::Record && &b.name == name).and_then(|b| b.callable.as_ref()) {
                        for (f, _) in fields {
                            items.push(item(f, 5, "field", ""));
                        }
                    }
                }
                let receiver = ty.as_ref().and_then(Ty::receiver);
                let mut seen = std::collections::HashSet::new();
                let mut methods: Vec<&BuiltinDoc> = builtin_docs().iter().filter(|d| !d.receiver.is_empty() && receiver.is_none_or(|r| d.receiver == r)).collect();
                if methods.is_empty() {
                    methods = builtin_docs().iter().filter(|d| !d.receiver.is_empty()).collect();
                }
                for d in methods {
                    if seen.insert((d.receiver.clone(), d.name.clone())) {
                        items.push(item(&d.name, 2, &d.signature, &d.doc));
                    }
                }
            }
        } else {
            let checked = self.analyze(path, text);
            let docs: HashMap<&str, &BuiltinDoc> = builtin_docs().iter().filter(|d| d.receiver.is_empty()).map(|d| (d.name.as_str(), d)).collect();
            let view = yukon::type_query::type_at(&checked.hir, path, line, col);
            for n in &view.names {
                let kind = match n.kind.as_str() {
                    "fn" | "builtin" => 3,
                    "type" => 22,
                    "module" => 9,
                    "param" => 6,
                    _ => 6,
                };
                let doc = docs.get(n.name.as_str()).map(|d| format!("{}\n\n{}", fenced(&d.signature), d.doc)).unwrap_or_default();
                items.push(item(&n.name, kind, &format!("{} : {}", n.kind, n.ty), &doc));
            }
            for kw in ["fn", "let", "var", "if", "elif", "else", "for", "in", "while", "break", "continue", "return", "end", "test", "assert", "type", "and", "or", "not", "is", "lambda", "None", "True", "False", "del", "import", "pass"] {
                items.push(item(kw, 14, "keyword", ""));
            }
        }
        Ok(Obj::new().bool("isIncomplete", false).raw("items", &json_list(items)).finish())
    }

    // -- code actions -----------------------------------------------------------------------

    fn code_actions(&self, params: &Json, path: &str, text: &str) -> Result<String, (i32, String)> {
        if Self::is_python(path) {
            return Ok("[]".into());
        }
        let uri = self.target(params)?.0;
        let range = params.get("range");
        let num = |j: Option<&Json>, key: &str| match j.and_then(|r| r.get(key)) {
            Some(Json::Number(n)) => n.parse::<u32>().unwrap_or(0),
            _ => 0,
        };
        let start = range.and_then(|r| r.get("start"));
        let end = range.and_then(|r| r.get("end"));
        let (sl, sc) = to_ptl(text, num(start, "line"), num(start, "character"));
        let (el, ec) = to_ptl(text, num(end, "line"), num(end, "character"));
        let checked = self.analyze(path, text);
        let mut actions = Vec::new();
        for d in &checked.diags {
            let Some(at) = d.at.as_ref().filter(|a| a.file == path) else { continue };
            // Overlap test on [start, end] with the diagnostic's span (touching counts).
            if (at.line, at.col) > (el as usize, ec as usize) || (at.end_line, at.end_col) < (sl as usize, sc as usize) {
                continue;
            }
            for (i, fix) in d.fixes.iter().enumerate() {
                if fix.app == App::Placeholder || fix.edits.is_empty() || fix.edits.iter().any(|e| e.at.file != path) {
                    continue;
                }
                actions.push(
                    Obj::new()
                        .str("title", &fix.title)
                        .str("kind", "quickfix")
                        .raw("diagnostics", &json_list([diag_json(d, text)]))
                        .bool("isPreferred", i == 0 && fix.app == App::Machine)
                        .raw("edit", &workspace_edit(&uri, text, &fix.edits))
                        .finish(),
                );
            }
        }
        // Every machine fix at once, through the same guarded loop as `potato fix`.
        if checked.diags.iter().any(|d| d.fixes.iter().any(|f| f.app == App::Machine)) {
            let mut sources = BTreeMap::new();
            sources.insert(path.to_string(), text.to_string());
            let prepared = crate::agent::fix::prepare(&sources, &crate::agent::fix::Options::default());
            if let Some(new) = prepared.sources.get(path).filter(|n| n.as_str() != text) {
                actions.push(
                    Obj::new()
                        .str("title", "Apply all machine fixes")
                        .str("kind", "source.fixAll")
                        .raw("edit", &full_replace(&uri, text, new))
                        .finish(),
                );
            }
        }
        Ok(json_list(actions))
    }

    // -- document symbols -------------------------------------------------------------------

    fn document_symbols(&self, path: &str, text: &str) -> String {
        if Self::is_python(path) {
            let Ok((lowering, checked)) = self.analyze_python(path, text) else {
                return "[]".into();
            };
            let mut out = Vec::new();
            for (id, b) in checked.hir.resolution.bindings.iter().enumerate() {
                if b.name.starts_with("__") || b.scope != 0 {
                    continue;
                }
                let kind = match b.kind {
                    BindingKind::Function => 12,
                    BindingKind::Record => 5,
                    BindingKind::Let | BindingKind::Var => 13,
                    _ => continue,
                };
                let (pl, pc) = lowering.python_pos(b.pos.line as usize, b.pos.col as usize);
                let sp = Span::on_line(path, pl, pc, pc + b.name.chars().count());
                let range = range_json(text, &sp);
                out.push(
                    Obj::new()
                        .str("name", &b.name)
                        .str("detail", &checked.hir.bindings[id].to_string())
                        .num("kind", kind)
                        .raw("range", &range)
                        .raw("selectionRange", &range)
                        .finish(),
                );
            }
            return json_list(out);
        }
        document_symbols(path, text)
    }

    // -- signature help ---------------------------------------------------------------------

    fn signature_help(&self, params: &Json, path: &str, text: &str) -> Result<String, (i32, String)> {
        let (line, col) = cursor(params, text);
        let Some((callee, after_dot, active_param)) = enclosing_call(text, line, col) else {
            return Ok("null".into());
        };
        let mut sigs: Vec<String> = Vec::new();
        let make_sig = |label: &str, doc: &str, param_labels: &[String]| {
            let ps = json_list(param_labels.iter().map(|p| Obj::new().str("label", p).finish()));
            let mut o = Obj::new().str("label", label).raw("parameters", &ps);
            if !doc.is_empty() {
                o = o.raw("documentation", &Obj::new().str("kind", "markdown").str("value", doc).finish());
            }
            o.finish()
        };

        // 1. User-defined functions and records in this file.
        if !after_dot {
            let checked = if Self::is_python(path) {
                self.analyze_python(path, text).ok().map(|(_, c)| c)
            } else {
                Some(self.analyze(path, text))
            };
            if let Some(checked) = checked {
                let hir = &checked.hir;
                for (id, b) in hir.resolution.bindings.iter().enumerate() {
                    if b.name != callee {
                        continue;
                    }
                    if matches!(b.kind, BindingKind::Function | BindingKind::Record) {
                        if let Ty::Function(ft) = &hir.bindings[id] {
                            let param_labels: Vec<String> = ft
                                .names
                                .iter()
                                .enumerate()
                                .map(|(idx, pname)| {
                                    let pty = ft.params.get(idx).map(ToString::to_string).unwrap_or_else(|| "Any".into());
                                    format!("{pname}: {pty}")
                                })
                                .collect();
                            let kw = if Self::is_python(path) { "def" } else { "fn" };
                            let label = format!("{kw} {}({}) -> {}", b.name, param_labels.join(", "), ft.returns);
                            sigs.push(make_sig(&label, "", &param_labels));
                        } else if let Some(callable) = &b.callable {
                            let param_labels: Vec<String> = callable.iter().map(|(n, _)| n.clone()).collect();
                            let label = format!("{}({})", b.name, param_labels.join(", "));
                            sigs.push(make_sig(&label, "", &param_labels));
                        }
                    }
                }
            }
        }

        // 2. Builtin functions and methods.
        if sigs.is_empty() {
            let matches: Vec<&BuiltinDoc> = if after_dot {
                builtin_docs().iter().filter(|d| !d.receiver.is_empty() && d.name == callee).collect()
            } else {
                builtin_docs().iter().filter(|d| d.receiver.is_empty() && d.name == callee).collect()
            };
            for d in matches {
                let params_list = split_signature_params(&d.signature);
                sigs.push(make_sig(&d.signature, &d.doc, &params_list));
            }
        }

        if sigs.is_empty() {
            return Ok("null".into());
        }
        Ok(Obj::new()
            .raw("signatures", &json_list(sigs))
            .num("activeSignature", 0)
            .num("activeParameter", active_param)
            .finish())
    }

    // -- references -------------------------------------------------------------------------

    fn references(&self, params: &Json, path: &str, text: &str) -> Result<String, (i32, String)> {
        if Self::is_python(path) {
            return Ok("[]".into());
        }
        let (line, col) = cursor(params, text);
        let include_decl = params
            .get("context")
            .and_then(|c| c.get("includeDeclaration"))
            .and_then(|v| match v {
                Json::Bool(b) => Some(*b),
                _ => None,
            })
            .unwrap_or(true);
        let checked = self.analyze(path, text);
        let res = &checked.hir.resolution;
        let by_ref = res.references.iter().filter(|(p, _)| contains(**p, line, col)).min_by_key(|(p, _)| extent(**p)).map(|(_, id)| *id);
        let by_decl = res.bindings.iter().enumerate().find(|(_, b)| contains(b.pos, line, col)).map(|(i, _)| i);
        let Some(id) = by_ref.or(by_decl) else {
            return Ok("[]".into());
        };
        let uri = self.uri_for(path);
        let mut spans: Vec<Pos> = res.references.iter().filter(|(_, bid)| **bid == id).map(|(p, _)| *p).collect();
        if include_decl {
            spans.push(res.bindings[id].pos);
        }
        spans.sort_by_key(|p| (p.line, p.col, p.end_line, p.end_col));
        spans.dedup();
        let locs: Vec<String> = spans
            .into_iter()
            .map(|p| Obj::new().str("uri", &uri).raw("range", &pos_range(text, p, path)).finish())
            .collect();
        Ok(json_list(locs))
    }

    // -- rename -----------------------------------------------------------------------------

    fn rename(&self, params: &Json, path: &str, text: &str) -> Result<String, (i32, String)> {
        if Self::is_python(path) {
            return Ok("null".into());
        }
        let new_name = params
            .get("newName")
            .and_then(Json::text)
            .ok_or((-32602, "newName required".to_string()))?;
        let valid_ident = !new_name.is_empty()
            && new_name.chars().next().is_some_and(|c| c.is_alphabetic() || c == '_')
            && new_name.chars().all(|c| c.is_alphanumeric() || c == '_');
        if !valid_ident {
            return Err((-32602, format!("`{new_name}` is not a valid identifier")));
        }
        let (line, col) = cursor(params, text);
        let checked = self.analyze(path, text);
        let res = &checked.hir.resolution;
        let by_ref = res.references.iter().filter(|(p, _)| contains(**p, line, col)).min_by_key(|(p, _)| extent(**p)).map(|(_, id)| *id);
        let by_decl = res.bindings.iter().enumerate().find(|(_, b)| contains(b.pos, line, col)).map(|(i, _)| i);
        let Some(id) = by_ref.or(by_decl) else {
            return Ok("null".into());
        };
        let uri = self.uri_for(path);
        let mut spans: Vec<Pos> = res.references.iter().filter(|(_, bid)| **bid == id).map(|(p, _)| *p).collect();
        spans.push(res.bindings[id].pos);
        spans.sort_by_key(|p| (p.line, p.col, p.end_line, p.end_col));
        spans.dedup();
        let edits: Vec<Edit> = spans
            .into_iter()
            .map(|p| Edit { at: p.span(path), new: new_name.to_string() })
            .collect();
        Ok(workspace_edit(&uri, text, &edits))
    }
}

// ---------------------------------------------------------------------------------------------
// Stateless handlers

fn capabilities() -> String {
    Obj::new()
        .raw("textDocumentSync", "{\"openClose\":true,\"change\":1}")
        .bool("hoverProvider", true)
        .bool("definitionProvider", true)
        .bool("referencesProvider", true)
        .bool("renameProvider", true)
        .bool("documentSymbolProvider", true)
        .bool("documentFormattingProvider", true)
        .raw("completionProvider", "{\"triggerCharacters\":[\".\"]}")
        .raw("signatureHelpProvider", "{\"triggerCharacters\":[\"(\",\",\"]}")
        .raw("codeActionProvider", "{\"codeActionKinds\":[\"quickfix\",\"source.fixAll\"]}")
        .finish()
}

/// Find the enclosing function call `(callee, after_dot, active_parameter)` at 1-based `(line, col)`.
fn enclosing_call(text: &str, line: u32, col: u32) -> Option<(String, bool, usize)> {
    let mut prefix = String::new();
    for (idx, l) in text.split('\n').enumerate() {
        let ln = idx as u32 + 1;
        if ln < line {
            prefix.push_str(l);
            prefix.push('\n');
        } else if ln == line {
            let take: String = l.chars().take(col.saturating_sub(1) as usize).collect();
            prefix.push_str(&take);
            break;
        }
    }
    let chars: Vec<char> = prefix.chars().collect();
    let mut depth = 0i32;
    let mut commas = 0usize;
    let mut open_idx: Option<usize> = None;
    let mut i = chars.len();
    while i > 0 {
        i -= 1;
        match chars[i] {
            ')' | ']' | '}' => depth += 1,
            '[' | '{' => depth -= 1,
            '(' => {
                if depth == 0 {
                    open_idx = Some(i);
                    break;
                }
                depth -= 1;
            }
            ',' if depth == 0 => commas += 1,
            _ => {}
        }
    }
    let open = open_idx?;
    let mut end = open;
    while end > 0 && chars[end - 1].is_whitespace() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && (chars[start - 1].is_alphanumeric() || chars[start - 1] == '_') {
        start -= 1;
    }
    if start == end {
        return None;
    }
    let name: String = chars[start..end].iter().collect();
    // Check for `mod.fn` or `obj.method`.
    if start > 0 && chars[start - 1] == '.' {
        let mut mstart = start - 1;
        while mstart > 0 && (chars[mstart - 1].is_alphanumeric() || chars[mstart - 1] == '_') {
            mstart -= 1;
        }
        let prefix_word: String = chars[mstart..start - 1].iter().collect();
        let qualified = format!("{prefix_word}.{name}");
        if builtin_docs().iter().any(|d| d.receiver.is_empty() && d.name == qualified) {
            return Some((qualified, false, commas));
        }
        return Some((name, true, commas));
    }
    Some((name, false, commas))
}

/// Split parameter labels from a signature like `foo(a: int, b: str = "") -> bool`.
fn split_signature_params(sig: &str) -> Vec<String> {
    let Some(l) = sig.find('(') else { return Vec::new() };
    let mut depth = 0i32;
    let mut r = None;
    for (idx, c) in sig[l..].char_indices() {
        match c {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth -= 1;
                if depth == 0 && c == ')' {
                    r = Some(l + idx);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(r) = r else { return Vec::new() };
    let inner = sig[l + 1..r].trim();
    if inner.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut d = 0i32;
    for c in inner.chars() {
        match c {
            '(' | '[' | '{' => { d += 1; cur.push(c); }
            ')' | ']' | '}' => { d -= 1; cur.push(c); }
            ',' if d == 0 => {
                let t = cur.trim();
                if !t.is_empty() { out.push(t.to_string()); }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    let t = cur.trim();
    if !t.is_empty() {
        out.push(t.to_string());
    }
    out
}

fn cursor(params: &Json, text: &str) -> (u32, u32) {
    let p = params.get("position");
    let n = |k: &str| match p.and_then(|p| p.get(k)) {
        Some(Json::Number(n)) => n.parse::<u32>().unwrap_or(0),
        _ => 0,
    };
    to_ptl(text, n("line"), n("character"))
}

/// The identifier touching (line, col), with the column where it starts.
fn word_at(text: &str, line: u32, col: u32) -> (String, u32) {
    let chars: Vec<char> = line_of(text, line as usize - 1).chars().collect();
    let ident = |c: char| c.is_alphanumeric() || c == '_';
    let at = (col as usize - 1).min(chars.len());
    let mut s = at;
    while s > 0 && ident(chars[s - 1]) {
        s -= 1;
    }
    let mut e = at;
    while e < chars.len() && ident(chars[e]) {
        e += 1;
    }
    (chars[s..e].iter().collect(), s as u32 + 1)
}

fn fenced(code: &str) -> String {
    format!("```ptl\n{code}\n```")
}

fn diag_json(d: &Diag, text: &str) -> String {
    let severity = match d.sev {
        Severity::Error => 1,
        Severity::Warning => 2,
        Severity::Info => 3,
    };
    let range = match &d.at {
        Some(a) => range_json(text, a),
        None => range4(0, 0, 0, 1),
    };
    let mut message = d.msg.clone();
    if let Some(h) = &d.hint {
        message.push_str(&format!("\nhint: {h}"));
    }
    Obj::new().raw("range", &range).num("severity", severity).str("code", &d.code).str("source", "potato").str("message", &message).finish()
}

fn text_edit(text: &str, e: &Edit) -> String {
    Obj::new().raw("range", &edit_range(text, &e.at)).str("newText", &e.new).finish()
}

/// Like `range_json` but a pure insertion stays zero-width.
fn edit_range(text: &str, s: &Span) -> String {
    let (l0, c0) = to_lsp(text, s.line, s.col);
    let (l1, c1) = to_lsp(text, s.end_line, s.end_col);
    range4(l0, c0, l1, c1)
}

fn workspace_edit(uri: &str, text: &str, edits: &[Edit]) -> String {
    let list = json_list(edits.iter().map(|e| text_edit(text, e)));
    format!("{{\"changes\":{{{}:{list}}}}}", json_str(uri))
}

fn full_range(text: &str) -> String {
    let lines = text.split('\n').count();
    let last = text.split('\n').next_back().unwrap_or("").encode_utf16().count();
    range4(0, 0, lines - 1, last)
}

fn full_replace(uri: &str, old: &str, new: &str) -> String {
    let edit = Obj::new().raw("range", &full_range(old)).str("newText", new).finish();
    format!("{{\"changes\":{{{}:[{edit}]}}}}", json_str(uri))
}

fn formatting(path: &str, text: &str) -> String {
    if path.ends_with(".py") {
        return "[]".into();
    }
    match crate::fmt::format_yukon(text, path) {
        Ok(new) if new != text => format!("[{}]", Obj::new().raw("range", &full_range(text)).str("newText", &new).finish()),
        _ => "[]".into(),
    }
}

fn document_symbols(path: &str, text: &str) -> String {
    let Ok(outline) = crate::agent::outline_source(text, path) else { return "[]".into() };
    json_list(outline.items.iter().map(|s| {
        let kind = match s.kind.as_str() {
            "fn" => 12,
            "test" => 6,
            "type" => 23,
            "let" | "var" => 13,
            _ => 13,
        };
        let range = range_json(text, &s.at);
        // The name only, not the keyword: `fn tally` selects `tally`.
        let name = s.sym.split_once(' ').map(|(_, n)| n).unwrap_or(&s.sym).to_string();
        Obj::new()
            .str("name", &name)
            .str("detail", &s.sig)
            .num("kind", kind)
            .raw("range", &range)
            .raw("selectionRange", &range)
            .finish()
    }))
}

fn rpc_error(id: &str, code: i32, msg: &str) -> String {
    Obj::new().str("jsonrpc", "2.0").raw("id", id).raw("error", &Obj::new().num("code", code).str("message", msg).finish()).finish()
}

fn notification(method: &str, params: &str) -> String {
    Obj::new().str("jsonrpc", "2.0").str("method", method).raw("params", params).finish()
}

// ---------------------------------------------------------------------------------------------
// Transport

const MAX_MESSAGE: usize = 64 * 1024 * 1024;

/// Read one `Content-Length` framed message; `None` at end of input.
fn read_message(input: &mut impl BufRead) -> io::Result<Option<String>> {
    let mut length: Option<usize> = None;
    loop {
        let mut header = String::new();
        if input.read_line(&mut header)? == 0 {
            return Ok(None);
        }
        let header = header.trim_end_matches(['\r', '\n']);
        if header.is_empty() {
            if length.is_some() {
                break;
            }
            continue;
        }
        if let Some((k, v)) = header.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                length = v.trim().parse().ok();
            }
        }
    }
    let n = length.unwrap_or(0);
    if n > MAX_MESSAGE {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "message too large"));
    }
    let mut body = vec![0u8; n];
    input.read_exact(&mut body)?;
    Ok(Some(String::from_utf8_lossy(&body).into_owned()))
}

/// Serve until `exit` or end of input. Returns the process exit code.
pub fn serve(mut input: impl BufRead, mut output: impl Write) -> io::Result<i32> {
    let mut server = Server::new();
    while let Some(message) = read_message(&mut input)? {
        for reply in server.handle(&message) {
            write!(output, "Content-Length: {}\r\n\r\n{}", reply.len(), reply)?;
        }
        output.flush()?;
        if let Some(code) = server.exit_code() {
            return Ok(code);
        }
    }
    Ok(if server.shutdown { 0 } else { 1 })
}

pub fn dispatch(args: &[String]) -> Option<i32> {
    if args.first().map(String::as_str) != Some("lsp") {
        return None;
    }
    if args.len() > 2 || (args.len() == 2 && args[1] != "--stdio") {
        eprintln!("usage: potato lsp [--stdio]  (Language Server Protocol on stdin/stdout)");
        return Some(2);
    }
    Some(
        std::thread::Builder::new()
            .name("potato-lsp".into())
            .stack_size(64 * 1024 * 1024)
            .spawn(|| serve(io::stdin().lock(), io::stdout().lock()))
            .map_or(70, |t| match t.join() {
                Ok(Ok(code)) => code,
                Ok(Err(e)) => {
                    eprintln!("LSP I/O: {e}");
                    70
                }
                Err(_) => 70,
            }),
    )
}
