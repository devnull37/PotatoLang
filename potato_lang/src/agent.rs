//! A2: Yukon outline/show and atomic guarded edits (DESIGN-YUKON §3.6).
//! All selectors and ranges refer to the original snapshot. Hashes are the first six hex
//! digits of stable FNV-1a/64 over canonical symbol text (including its final newline).
//! Only touched symbols are formatted; unrelated source remains byte-for-byte intact.
mod json;
/// A3: guarded automatic diagnostic repairs.
pub mod fix;
// F5's AST printer is internal. Compile its existing source as an A2 adapter instead of
// editing F5-owned files or reparsing/reformatting an already parsed program repeatedly.
#[path = "fmt/printer.rs"]
mod printer;
#[path = "fmt/canonical.rs"]
mod canonical;
#[path = "fmt/walk.rs"]
mod positions;
use crate::fmt::foreign;

use crate::error::{Diag, Span};
use crate::error::render::{json_list, Obj};
use crate::yukon::{self, ast::{Program, StmtKind, Target}};
use std::collections::{BTreeMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub type AgentResult<T> = Result<T, Vec<Diag>>;

#[derive(Debug, Clone)]
pub struct Symbol {
    pub sym: String,
    pub kind: String,
    pub at: Span,
    pub sig: String,
    pub hash: String,
    pub doc: Option<String>,
    start: usize,
    end: usize,
}
impl Symbol {
    fn to_json(&self) -> String {
        Obj::new().str("sym", &self.sym).str("kind", &self.kind).str("at", &self.at.render())
            .str("sig", &self.sig).str("hash", &self.hash)
            .raw("doc", &self.doc.as_ref().map(|d| crate::error::json_str(d)).unwrap_or_else(|| "null".into())).finish()
    }
}
#[derive(Debug, Clone)]
pub struct Outline { pub file: String, pub items: Vec<Symbol> }
impl Outline {
    pub fn to_json(&self) -> String {
        self.to_json_with_max(20)
    }
    pub fn to_json_with_max(&self, max: usize) -> String {
        let mut out = Obj::new().str("schema", "ptl.outline/2").str("file", &self.file)
            .raw("items", &json_list(self.items.iter().take(max).map(Symbol::to_json)));
        if self.items.len() > max {
            out = out.raw("truncated", &Obj::new().num("omitted", self.items.len() - max)
                .str("hint", &format!("use --max-items {} or --filter TEXT to narrow the outline", self.items.len())).finish());
        }
        out.finish()
    }
}
#[derive(Debug, Clone)]
pub struct Show { pub sym: String, pub at: Span, pub hash: String, pub source: String }
impl Show {
    pub fn to_json(&self) -> String {
        self.to_json_with_max(8000)
    }
    pub fn to_json_with_max(&self, max: usize) -> String {
        let count = self.source.chars().count();
        let mut out = Obj::new().str("schema", "ptl.show/2").str("sym", &self.sym).str("at", &self.at.render())
            .str("hash", &self.hash).str("source", &self.source.chars().take(max).collect::<String>());
        if count > max {
            out = out.raw("truncated", &Obj::new().num("omitted", count - max)
                .str("hint", &format!("use --max-source {count} to retrieve the complete symbol")).finish());
        }
        out.finish()
    }
}

fn error(code: &str, msg: impl Into<String>) -> Vec<Diag> { vec![Diag::new(code, msg)] }
fn path_key(path: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for c in Path::new(path).components() {
        match c { Component::CurDir => {}, Component::ParentDir if out.file_name().is_some_and(|s| s != "..") => { out.pop(); }, _ => out.push(c.as_os_str()) }
    }
    out
}
fn same_file(a: &str, b: &str) -> bool {
    path_key(a) == path_key(b) || match (fs::canonicalize(a), fs::canonicalize(b)) { (Ok(a), Ok(b)) => a == b, _ => false }
}
fn selector_parts(text: &str) -> (Option<&str>, &str) {
    // Separators inside quoted test names belong to the name, not a path prefix.
    if ["fn ", "test ", "type ", "let ", "var "].iter().any(|k| text.starts_with(k)) { return (None, text); }
    match text.split_once("::") { Some((p, s)) => (Some(p), s), None => (None, text) }
}
/// Validate and canonicalize a selector. A path prefix must identify the request's file.
pub fn selector(text: &str, file: &str) -> AgentResult<String> {
    let (prefix, text) = selector_parts(text);
    if prefix.is_some_and(|p| p.is_empty() || !same_file(p, file)) {
        return Err(error("A606", "selector path must identify the request file"));
    }
    if let Some(name) = text.strip_prefix("test ") {
        let value = json::parse(name).map_err(|_| error("A606", "test selector must be `test \"NAME\"`"))?;
        let name = value.string().map_err(|_| error("A606", "test selector needs a quoted name"))?;
        return Ok(format!("test {}", crate::error::json_str(name)));
    }
    for kind in ["fn", "type", "let", "var"] {
        if let Some(name) = text.strip_prefix(&format!("{kind} ")) {
            let mut chars = name.chars();
            if chars.next().is_some_and(|c| c == '_' || c.is_alphabetic()) && chars.all(|c| c == '_' || c.is_alphanumeric())
                && !yukon::lexer::KEYWORDS.iter().any(|(word, _)| *word == name) {
                return Ok(format!("{kind} {name}"));
            }
        }
    }
    Err(error("A606", format!("bad selector `{text}`; use fn NAME, test \"NAME\", type NAME, let NAME or var NAME")))
}

struct Lines<'a> { source: &'a str, starts: Vec<usize> }
impl<'a> Lines<'a> {
    fn new(source: &'a str) -> Self {
        let mut starts = vec![0];
        starts.extend(source.bytes().enumerate().filter_map(|(i, b)| (b == b'\n').then_some(i + 1)));
        Self { source, starts }
    }
    fn start(&self, line: u32) -> usize { self.starts[(line - 1) as usize] }
    fn end(&self, line: u32) -> usize {
        let start = self.start(line);
        start + self.source[start..].find('\n').unwrap_or(self.source.len() - start)
    }
    fn text(&self, line: u32) -> &'a str { self.source[self.start(line)..self.end(line)].trim_end_matches('\r') }
    fn doc(&self, line: u32) -> Option<String> {
        let mut lines = Vec::new();
        let mut line = line;
        while line > 1 {
            line -= 1;
            let Some(text) = self.text(line).strip_prefix('#') else { break };
            lines.push(text.trim_start().to_string());
        }
        lines.reverse();
        (!lines.is_empty()).then(|| lines.join("\n"))
    }
}
fn names(target: &Target, out: &mut Vec<String>) {
    match target { Target::Name(n, _) => out.push(n.clone()), Target::Tuple(ts, _) => for t in ts { names(t, out); } }
}
fn raw_symbols(program: &Program, source: &str, file: &str) -> Vec<Symbol> {
    let lines = Lines::new(source);
    let mut items = Vec::new();
    for stmt in &program.body {
        let (kind, ns) = match &stmt.kind {
            StmtKind::Fn { name, .. } => ("fn", vec![name.clone()]),
            StmtKind::Test { name, .. } => ("test", vec![crate::error::json_str(name)]),
            StmtKind::Record { name, .. } => ("type", vec![name.clone()]),
            StmtKind::Bind { mutable, target, .. } => {
                let mut ns = Vec::new(); names(target, &mut ns); (if *mutable { "var" } else { "let" }, ns)
            }
            _ => continue,
        };
        let start = lines.start(stmt.pos.line);
        let end = lines.end(stmt.pos.end_line);
        for name in ns {
            items.push(Symbol { sym: format!("{kind} {name}"), kind: kind.into(),
                at: Span::new(file, stmt.pos.line as usize, 1, stmt.pos.end_line as usize, lines.text(stmt.pos.end_line).chars().count() + 1),
                sig: lines.text(stmt.pos.line).to_string(), hash: String::new(), doc: lines.doc(stmt.pos.line), start, end });
        }
    }
    items
}
fn content_hash(source: &str) -> String {
    let mut h = 0xcbf29ce484222325u64;
    for b in source.bytes() { h ^= b as u64; h = h.wrapping_mul(0x100000001b3); }
    format!("{h:016x}")[..6].into()
}
/// Print one declaration in its original canonical context. Unrelated function bodies
/// cannot affect this declaration; keep only the function names it mentions and the
/// preceding top-level statements that determine tensor receiver facts.
fn symbol_text(program: &Program, source: &str, item: &Symbol) -> String {
    let fragment = &source[item.start..item.end];
    // Foreign rewrites can remove physical lines inside a declaration. In those cases,
    // use F5's complete formatter so the hash also includes its exact blank-line choices.
    if !foreign::normalize(fragment, &item.at.file).diags.is_empty() {
        if let Ok(canonical) = crate::fmt::format_yukon(source, &item.at.file) {
            let (p, _) = yukon::parser::parse_program(&canonical, &item.at.file);
            let prior = raw_symbols(program, source, &item.at.file).iter()
                .filter(|s| s.sym == item.sym && s.start < item.start).count();
            if let Some(s) = raw_symbols(&p, &canonical, &item.at.file).iter().filter(|s| s.sym == item.sym).nth(prior) {
                return format!("{}\n", &canonical[s.start..s.end]);
            }
        }
    }
    fn token_names(tokens: &[yukon::lexer::Token], used: &mut HashSet<String>) {
        for token in tokens { match &token.tok {
            yukon::lexer::Tok::Name(n) => { used.insert(n.clone()); },
            yukon::lexer::Tok::FStr(parts, _) => part_names(parts, used), _ => {},
        } }
    }
    fn part_names(parts: &[yukon::lexer::FTokPart], used: &mut HashSet<String>) {
        for part in parts { if let yukon::lexer::FTokPart::Field(field) = part {
            token_names(&field.tokens, used); if let Some(parts) = &field.spec { part_names(parts, used); }
        } }
    }
    let mut used = HashSet::new();
    token_names(&yukon::lexer::lex(&source[item.start..item.end], "symbol.ptl").tokens, &mut used);
    let line = item.at.line as u32;
    let mut context = Program::default();
    for stmt in &program.body {
        if stmt.pos.line == line { context.body.push(stmt.clone()); }
        else { match &stmt.kind {
            StmtKind::Fn { name, .. } if used.contains(name) => {
                let mut stub = stmt.clone();
                if let StmtKind::Fn { params, body, .. } = &mut stub.kind { params.clear(); body.clear(); }
                context.body.push(stub);
            }
            StmtKind::Fn { .. } | StmtKind::Test { .. } => {},
            _ if stmt.pos.line < line => context.body.push(stmt.clone()),
            _ => {},
        } }
    }
    canonical::program(&mut context);
    let stmt = context.body.into_iter().find(|s| s.pos.line == line).expect("symbol has a declaration");
    let mut one = Program { body: vec![stmt] };
    positions::program(&mut one, &mut |p| { p.line -= line - 1; p.end_line -= line - 1; });
    printer::program(&one, &source[item.start..item.end])
}
/// Hash and signature are derived from the printer's whole-program canonical form, so
/// contextual rewrites (e.g. tensor method forms) agree with `potato fmt`.
pub fn outline_source(source: &str, file: &str) -> AgentResult<Outline> {
    Ok(index_source(source, file)?.0)
}
fn index_source(source: &str, file: &str) -> AgentResult<(Outline, String, Vec<Symbol>)> {
    let (program, diags) = yukon::parse_program(source, file);
    if diags.iter().any(Diag::is_error) { return Err(diags); }
    let canonical = if diags.is_empty() { None } else { Some(crate::fmt::format_yukon(source, file)?) };
    index_program(&program, source, file, canonical)
}
fn index_program(program: &Program, source: &str, file: &str, printed: Option<String>) -> AgentResult<(Outline, String, Vec<Symbol>)> {
    let canonical = printed.unwrap_or_else(|| {
        let mut normalized = program.clone(); canonical::program(&mut normalized); printer::program(&normalized, source)
    });
    let (formatted, diags) = yukon::parser::parse_program(&canonical, file);
    if diags.iter().any(Diag::is_error) { return Err(diags); }
    let printed = raw_symbols(&formatted, &canonical, file);
    let mut items = raw_symbols(program, source, file);
    // Keep duplicate selectors in source order; show/edit refuse ambiguous targets.
    let mut by_name = BTreeMap::<&str, Vec<&Symbol>>::new();
    for item in &printed { by_name.entry(&item.sym).or_default().push(item); }
    let mut occurrences = BTreeMap::<String, usize>::new();
    for item in &mut items {
        let n = occurrences.entry(item.sym.clone()).or_default();
        if let Some(p) = by_name.get(item.sym.as_str()).and_then(|v| v.get(*n)) {
            item.sig = p.sig.clone();
            item.hash = content_hash(&format!("{}\n", &canonical[p.start..p.end]));
        } else {
            return Err(error("I799", format!("canonical printer lost symbol {}", item.sym)));
        }
        *n += 1;
    }
    Ok((Outline { file: file.replace('\\', "/"), items }, canonical, printed))
}
fn find<'a>(items: &'a [Symbol], sym: &str) -> AgentResult<&'a Symbol> {
    let matches: Vec<_> = items.iter().filter(|i| i.sym == sym).collect();
    match matches.as_slice() {
        [item] => Ok(*item),
        [] => {
            let closest = crate::error::suggest(sym, items.iter().map(|i| i.sym.as_str()));
            let mut d = Diag::new("A600", format!("target `{sym}` not found")).sym(sym);
            d.hint = Some(closest.map(|s| format!("did you mean `{s}`?")).unwrap_or_else(|| "use potato outline FILE --json to list selectors".into()));
            Err(vec![d])
        }
        _ => Err(error("A606", format!("selector `{sym}` identifies {} declarations; use unique symbol names", matches.len()))),
    }
}
pub fn show_source(source: &str, file: &str, text: &str) -> AgentResult<Show> {
    let sym = selector(text, file)?;
    let outline = outline_source(source, file)?;
    let item = find(&outline.items, &sym)?;
    Ok(Show { sym, at: item.at.clone(), hash: item.hash.clone(), source: source[item.start..item.end].into() })
}
pub fn outline_file(file: &str) -> AgentResult<Outline> { outline_source(&read(file)?, file) }
pub fn show_file(file: &str, symbol: &str) -> AgentResult<Show> { show_source(&read(file)?, file, symbol) }
fn read(file: &str) -> AgentResult<String> {
    fs::read_to_string(file).map_err(|e| error("A600", format!("cannot read `{file}`: {e}")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Require { Parse, Check }
#[derive(Debug, Clone)]
pub enum Operation {
    ReplaceSymbol { symbol: String, if_hash: Option<String>, with: String },
    InsertAfter { symbol: String, if_hash: Option<String>, text: String },
    DeleteSymbol { symbol: String, if_hash: Option<String> },
    ReplaceText { old_text: String, new_text: String, scope: Option<String>, all: bool, if_hash: Option<String> },
}
#[derive(Debug, Clone)]
pub struct EditRequest { pub file: String, pub require: Require, pub edits: Vec<Operation> }
impl EditRequest {
    pub fn from_json(source: &str) -> AgentResult<Self> {
        decode_request(source).map_err(|msg| error("A606", msg))
    }
}
fn field<'a>(o: &'a BTreeMap<String, json::Json>, key: &str) -> Result<&'a str, String> {
    o.get(key).ok_or_else(|| format!("missing `{key}`"))?.string()
}
fn optional(o: &BTreeMap<String, json::Json>, key: &str) -> Result<Option<String>, String> {
    o.get(key).map(|v| v.string().map(str::to_string)).transpose()
}
fn decode_request(source: &str) -> Result<EditRequest, String> {
    let value = json::parse(source)?;
    let o = value.object()?;
    if field(o, "schema")? != "ptl.edit/2" { return Err("schema must be ptl.edit/2".into()); }
    let file = field(o, "file")?.to_string();
    if file.is_empty() { return Err("file must not be empty".into()); }
    let require = match o.get("require").map(|v| v.string()).transpose()?.unwrap_or("parse") {
        "parse" => Require::Parse, "check" => Require::Check, _ => return Err("require must be parse or check".into()),
    };
    let Some(json::Json::Array(items)) = o.get("edits") else { return Err("edits must be an array".into()) };
    let mut edits = Vec::new();
    for item in items {
        let o = item.object()?;
        let keys = ["replace_symbol", "insert_after", "delete_symbol", "old_text"];
        if keys.iter().filter(|k| o.contains_key(**k)).count() != 1 { return Err("each edit needs exactly one operation".into()); }
        let if_hash = optional(o, "if_hash")?;
        if if_hash.as_ref().is_some_and(|h| h.len() != 6 || !h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))) {
            return Err("if_hash must be six lowercase hexadecimal digits".into());
        }
        edits.push(if o.contains_key("replace_symbol") {
            Operation::ReplaceSymbol { symbol: field(o, "replace_symbol")?.into(), if_hash, with: field(o, "with")?.into() }
        } else if o.contains_key("insert_after") {
            Operation::InsertAfter { symbol: field(o, "insert_after")?.into(), if_hash, text: field(o, "text")?.into() }
        } else if o.contains_key("delete_symbol") {
            Operation::DeleteSymbol { symbol: field(o, "delete_symbol")?.into(), if_hash }
        } else {
            let all = match o.get("all") { None => false, Some(json::Json::Bool(b)) => *b, _ => return Err("all must be a boolean".into()) };
            let scope = optional(o, "in")?;
            if scope.is_none() && if_hash.is_some() { return Err("if_hash on a text edit requires an in selector".into()); }
            Operation::ReplaceText { old_text: field(o, "old_text")?.into(), new_text: field(o, "new_text")?.into(), scope, all, if_hash }
        });
    }
    Ok(EditRequest { file, require, edits })
}

#[derive(Debug, Clone)]
pub struct EditResult {
    pub ok: bool,
    pub changed: Vec<String>,
    pub hashes: BTreeMap<String, String>,
    pub diags: Vec<Diag>,
}
impl EditResult {
    fn rejected(diags: Vec<Diag>) -> Self { Self { ok: false, changed: vec![], hashes: BTreeMap::new(), diags } }
    pub fn to_json(&self) -> String {
        let mut hashes = Obj::new();
        for (sym, hash) in &self.hashes { hashes = hashes.str(sym, hash); }
        let bounded = crate::error::envelope::Check::new(1, self.diags.clone());
        let mut out = Obj::new().str("schema", "ptl.edit-result/2").bool("ok", self.ok)
            .raw("changed", &json_list(self.changed.iter().map(|s| crate::error::json_str(s))))
            .raw("hashes", &hashes.finish()).raw("diags", &json_list(bounded.diags.iter().map(Diag::to_json)));
        if let Some(t) = bounded.truncated { out = out.raw("truncated", &Obj::new().num("omitted", t.omitted).str("hint", &t.hint).finish()); }
        out.finish()
    }
}
#[derive(Debug, Clone)]
pub struct PreparedEdit { pub source: String, pub result: EditResult }
#[derive(Debug)]
struct Replacement { start: usize, end: usize, new: String }
fn guard(outline: &Outline, text: &str, hash: &Option<String>, source: &str, program: &Program) -> AgentResult<Symbol> {
    let sym = selector(text, &outline.file)?;
    let mut item = find(&outline.items, &sym)?.clone();
    if hash.is_some() { item.hash = content_hash(&symbol_text(program, source, &item)); }
    if hash.as_ref().is_some_and(|h| h != &item.hash) {
        return Err(vec![Diag::new("A602", format!("stale hash for `{sym}`; file unchanged")).sym(sym)
            .at(item.at.clone()).expected(&item.hash).found(hash.as_ref().unwrap()).hint("show the symbol again and retry with its current hash")]);
    }
    Ok(item)
}
fn add_changed(changed: &mut Vec<String>, sym: &str) {
    if !changed.iter().any(|s| s == sym) { changed.push(sym.into()); }
}
fn apply(source: &str, mut ranges: Vec<Replacement>) -> AgentResult<String> {
    ranges.sort_by_key(|r| (r.start, r.end));
    for pair in ranges.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if b.start < a.end || (a.start == b.start && a.start == a.end) {
            return Err(error("A605", "edits overlap; file unchanged"));
        }
    }
    let mut out = source.to_string();
    for r in ranges.into_iter().rev() { out.replace_range(r.start..r.end, &r.new); }
    Ok(out)
}
/// Normalized bytes map back to original byte offsets, preserving Unicode and CRLF spans.
fn normalized(source: &str) -> (String, Vec<usize>) {
    let mut out = String::new(); let mut map = Vec::new(); let mut offset = 0;
    for line in source.split_inclusive('\n') {
        let body = line.trim_end_matches('\n').trim_end_matches([' ', '\t', '\r']);
        out.push_str(body); map.extend(offset..offset + body.len());
        if line.ends_with('\n') { out.push('\n'); map.push(offset + line.len() - 1); }
        offset += line.len();
    }
    map.push(source.len()); (out, map)
}
fn parse_guard(source: &str, file: &str) -> AgentResult<(Program, Vec<Diag>)> {
    let (program, diags) = yukon::parse_program(source, file);
    if diags.iter().any(Diag::is_error) {
        let mut rejected = error("A603", "result does not parse; file unchanged");
        rejected.extend(diags); Err(rejected)
    } else { Ok((program, diags)) }
}
/// Reuse the parsed tree through F7/F8. Fall back to the complete checking entry point
/// whenever fixes need publication verification; the common clean path has no such fixes.
fn check_ast(program: &Program, parsing: &[Diag], source: &str, file: &str) -> Vec<Diag> {
    let resolution = yukon::resolve_program(program, source, file);
    let (_, types) = yukon::infer_program(program, &resolution, source, file);
    let ml = yukon::ml::warnings(program, &resolution, source, file);
    let mut diags = parsing.to_vec(); diags.extend(resolution.diags); diags.extend(ml); diags.extend(types);
    if diags.iter().any(|d| !d.fixes.is_empty()) { return yukon::check_typed_program(source, file).diags; }
    crate::error::diag::sort_diags(&mut diags); diags
}
/// Prepare, format only changed symbols, and check the result without writing anything.
pub fn prepare_edit(source: &str, request: &EditRequest) -> AgentResult<PreparedEdit> {
    let file = request.file.as_str();
    let (original_program, original_diags) = yukon::parse_program(source, file);
    if original_diags.iter().any(Diag::is_error) {
        let mut out = error("A603", "original file does not parse; file unchanged"); out.extend(original_diags); return Err(out);
    }
    let outline = Outline { file: file.into(), items: raw_symbols(&original_program, source, file) };
    let mut ranges = Vec::new();
    let mut changed = Vec::new();
    for edit in &request.edits {
        match edit {
            Operation::ReplaceSymbol { symbol, if_hash, with } => {
                let item = guard(&outline, symbol, if_hash, source, &original_program)?;
                ranges.push(Replacement { start: item.start, end: item.end, new: with.trim_end_matches(['\r', '\n']).into() });
                for alias in &outline.items { if alias.start == item.start && alias.end == item.end { add_changed(&mut changed, &alias.sym); } }
            }
            Operation::DeleteSymbol { symbol, if_hash } => {
                let item = guard(&outline, symbol, if_hash, source, &original_program)?;
                let end = if source.as_bytes().get(item.end) == Some(&b'\n') { item.end + 1 } else { item.end };
                ranges.push(Replacement { start: item.start, end, new: String::new() });
                for alias in &outline.items { if alias.start == item.start && alias.end == item.end { add_changed(&mut changed, &alias.sym); } }
            }
            Operation::InsertAfter { symbol, if_hash, text } => {
                let item = guard(&outline, symbol, if_hash, source, &original_program)?;
                let text = text.trim_matches(['\r', '\n']);
                if text.is_empty() { return Err(error("A606", "insert_after text must not be empty")); }
                ranges.push(Replacement { start: item.end, end: item.end, new: format!("\n\n{text}") });
            }
            Operation::ReplaceText { old_text, new_text, scope, all, if_hash } => {
                let scoped = scope.as_ref().map(|s| guard(&outline, s, if_hash, source, &original_program)).transpose()?;
                if scoped.is_none() && if_hash.is_some() { return Err(error("A606", "if_hash requires a symbol scope")); }
                let (start, end) = scoped.as_ref().map(|s| (s.start, s.end)).unwrap_or((0, source.len()));
                let (text, map) = normalized(&source[start..end]);
                let (old, _) = normalized(old_text);
                if old.is_empty() { return Err(error("A606", "old_text must not be empty after trailing-space normalization")); }
                let matches: Vec<_> = text.char_indices().filter_map(|(i, _)| text[i..].starts_with(&old).then_some(i)).collect();
                if matches.is_empty() { return Err(error("A600", "old_text was not found in its scope")); }
                if matches.len() > 1 && !all {
                    let mut syms = Vec::new();
                    for i in &matches {
                        let offset = start + map[*i];
                        for item in &outline.items { if item.start <= offset && offset < item.end { add_changed(&mut syms, &item.sym); } }
                    }
                    return Err(vec![Diag::new("A601", format!("old_text matches {} times in {}", matches.len(), if syms.is_empty() { "top-level code".into() } else { syms.join(", ") }))
                        .found(matches.len().to_string()).hint("narrow with an in selector, or set all to true")]);
                }
                for i in matches {
                    let a = start + map[i]; let b = start + map[i + old.len()];
                    ranges.push(Replacement { start: a, end: b, new: new_text.clone() });
                    for item in &outline.items { if a < item.end && item.start < b { add_changed(&mut changed, &item.sym); } }
                }
            }
        }
    }
    let edited = apply(source, ranges)?;
    let (program, parsing) = parse_guard(&edited, file)?;
    let raw_after = raw_symbols(&program, &edited, file);
    let after = Outline { file: file.into(), items: raw_after.clone() };
    for item in &after.items {
        if !outline.items.iter().any(|old| old.sym == item.sym && source[old.start..old.end] == edited[item.start..item.end]) { add_changed(&mut changed, &item.sym); }
    }
    let touched: HashSet<_> = changed.iter().map(String::as_str).collect();
    let mut formatted = Vec::new(); let mut seen = HashSet::new();
    for item in &raw_after {
        if touched.contains(item.sym.as_str()) && seen.insert((item.start, item.end)) {
            let text = symbol_text(&program, &edited, item);
            let text = text.trim_end_matches('\n');
            if text != &edited[item.start..item.end] {
                formatted.push(Replacement { start: item.start, end: item.end, new: text.into() });
            }
        }
    }
    let result_source = apply(&edited, formatted)?;
    let (final_program, final_parsing, final_outline) = if result_source == edited { (program, parsing, after) }
        else { let (p, ds) = parse_guard(&result_source, file)?; let outline = Outline { file: file.into(), items: raw_symbols(&p, &result_source, file) }; (p, ds, outline) };
    let checked = check_ast(&final_program, &final_parsing, &result_source, file);
    if request.require == Require::Check && checked.iter().any(Diag::is_error) {
        let before = check_ast(&original_program, &original_diags, source, file);
        // Compare identities, not spans: inserting a symbol may move every later diagnostic.
        // Consume a multiset, so adding a second instance of an existing error is still rejected.
        let mut existing: Vec<_> = before.iter().filter(|d| d.is_error()).collect();
        let mut new_errors = Vec::new();
        for d in checked.iter().filter(|d| d.is_error()) {
            if let Some(i) = existing.iter().position(|old| old.code == d.code && old.sym == d.sym && old.msg == d.msg) { existing.remove(i); }
            else { new_errors.push(d.clone()); }
        }
        if !new_errors.is_empty() {
            let mut ds = error("A604", "result introduces check errors; file unchanged"); ds.extend(new_errors); return Err(ds);
        }
    }
    // Drop no-op edits from the result, but retain changed spelling even when its hash is equal.
    changed.retain(|sym| {
        match (outline.items.iter().find(|i| &i.sym == sym), final_outline.items.iter().find(|i| &i.sym == sym)) {
            (Some(a), Some(b)) => source[a.start..a.end] != result_source[b.start..b.end],
            (None, None) => false, _ => true,
        }
    });
    let hashes = final_outline.items.iter().filter(|i| changed.contains(&i.sym))
        .map(|i| (i.sym.clone(), content_hash(&symbol_text(&final_program, &result_source, i)))).collect();
    Ok(PreparedEdit { source: result_source, result: EditResult { ok: true, changed, hashes, diags: checked } })
}

static TEMP_ID: AtomicU64 = AtomicU64::new(0);
struct Temporary(PathBuf);
impl Drop for Temporary { fn drop(&mut self) { let _ = fs::remove_file(&self.0); } }
fn atomic_write(file: &str, original: &str, source: &str) -> AgentResult<()> {
    // Follow symlinks to their target rather than replacing the link itself.
    let target = fs::canonicalize(file).map_err(|e| error("A600", format!("cannot locate `{file}`: {e}")))?;
    let metadata = fs::metadata(&target).map_err(|e| error("A600", e.to_string()))?;
    let parent = target.parent().unwrap();
    let mut attempt = 0;
    let (temporary, mut handle) = loop {
        let id = TEMP_ID.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".potato-edit-{}-{id}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(f) => break (Temporary(path), f),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 16 => { attempt += 1; }
            Err(e) => return Err(error("R218", format!("cannot stage edit of `{file}`: {e}"))),
        }
    };
    handle.write_all(source.as_bytes()).and_then(|_| handle.set_permissions(metadata.permissions()))
        .and_then(|_| handle.sync_all()).map_err(|e| error("R218", format!("cannot stage edit of `{file}`: {e}")))?;
    drop(handle);
    if read(file)? != original || fs::canonicalize(file).ok().as_ref() != Some(&target) {
        return Err(error("A602", "file changed while preparing edit; file unchanged by this request"));
    }
    fs::rename(&temporary.0, &target).map_err(|e| error("R218", format!("cannot write `{file}`: {e}")))?;
    // The rename is the commit point. A directory-sync failure cannot turn a committed edit
    // into a reported rejection; best-effort sync only affects crash durability.
    if let Ok(directory) = fs::File::open(parent) { let _ = directory.sync_all(); }
    Ok(())
}
pub fn edit_file(request: &EditRequest) -> EditResult {
    let result = (|| {
        let original = read(&request.file)?;
        let prepared = prepare_edit(&original, request)?;
        if original != prepared.source { atomic_write(&request.file, &original, &prepared.source)?; }
        Ok(prepared.result)
    })();
    result.unwrap_or_else(EditResult::rejected)
}
pub fn edit_json(request: &str) -> EditResult {
    match EditRequest::from_json(request) { Ok(request) => edit_file(&request), Err(diags) => EditResult::rejected(diags) }
}

/// A small isolated CLI hook so concurrent WPs only need one insertion in main's dispatch.
pub fn dispatch(args: &[String]) -> Option<i32> {
    let command = args.first()?.as_str();
    if command == "fix" { return Some(fix::dispatch(&args[1..])); }
    if !matches!(command, "outline" | "show" | "edit") { return None; }
    let json = args.iter().any(|a| a == "--json");
    let mut positional = Vec::new(); let mut file = None; let mut filter = None;
    let mut max_items = 20; let mut max_source = 8000; let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--json" => {},
            "--filter" if command == "outline" => { i += 1; filter = args.get(i).cloned(); if filter.is_none() { return Some(usage("--filter needs text", json)); } },
            "--max-items" if command == "outline" => { i += 1; let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()).filter(|n| *n > 0) else { return Some(usage("--max-items needs a positive integer", json)) }; max_items = n; },
            "--max-source" if command == "show" => { i += 1; let Some(n) = args.get(i).and_then(|s| s.parse::<usize>().ok()).filter(|n| *n > 0) else { return Some(usage("--max-source needs a positive integer", json)) }; max_source = n; },
            "--file" if command == "show" => { i += 1; file = args.get(i).cloned(); if file.is_none() { return Some(usage("--file needs a path", json)); } },
            option if option.starts_with('-') => return Some(usage(&format!("unknown option {option}"), json)),
            value => positional.push(value.to_string()),
        }
        i += 1;
    }
    let result = match command {
        "outline" => {
            if positional.len() != 1 { return Some(usage("potato outline FILE [--json]", json)); }
            outline_file(&positional[0]).map(|mut o| {
                if let Some(filter) = &filter { o.items.retain(|i| i.sym.contains(filter)); }
                if json { o.to_json_with_max(max_items) } else {
                    let mut text = o.items.iter().take(max_items).map(|s| format!("{} {} {} {}", s.sym, s.at.render(), s.hash, s.sig)).collect::<Vec<_>>().join("\n");
                    if o.items.len() > max_items { text.push_str(&format!("\n... {} more; use --max-items {} or --filter TEXT", o.items.len() - max_items, o.items.len())); }
                    text
                }
            })
        }
        "show" => {
            if positional.is_empty() { return Some(usage("potato show [FILE::]SYMBOL [--file FILE] [--json]", json)); }
            let symbol = positional.join(" ");
            let found = if let (Some(prefix), _) = selector_parts(&symbol) {
                if file.as_ref().is_some_and(|f| !same_file(f, prefix)) { Err(error("A606", "selector path disagrees with --file")) }
                else { show_file(prefix, &symbol) }
            } else if let Some(file) = file { show_file(&file, &symbol) }
            else { show_project(&symbol) };
            found.map(|s| if json { s.to_json_with_max(max_source) } else {
                let count = s.source.chars().count();
                let mut text: String = s.source.chars().take(max_source).collect();
                if count > max_source { text.push_str(&format!("\n... {} more characters; use --max-source {count}", count - max_source)); }
                text
            })
        }
        "edit" => {
            if !positional.is_empty() || !json { return Some(usage("potato edit --json < request", json)); }
            let mut source = String::new();
            if let Err(e) = std::io::stdin().take(1024 * 1024 + 1).read_to_string(&mut source) { return Some(usage(&e.to_string(), json)); }
            let result = if source.len() > 1024 * 1024 { EditResult::rejected(error("A606", "edit request exceeds 1 MiB; split it into smaller requests")) }
                else { edit_json(&source) };
            println!("{}", result.to_json());
            return Some(if result.ok { 0 } else { 3 });
        }
        _ => unreachable!(),
    };
    Some(match result {
        Ok(text) => { println!("{text}"); 0 },
        Err(ds) => {
            if json { println!("{}", crate::error::envelope::Check::new(1, ds.clone()).to_json(crate::error::render::Format::Concise, &crate::error::SourceMap::new())); }
            else { for d in &ds { println!("{}", d.one_line()); } }
            crate::error::envelope::exit_code_for(&ds)
        }
    })
}
fn usage(msg: &str, json: bool) -> i32 {
    if json { println!("{}", Obj::new().str("schema", "ptl.usage/2").str("msg", msg).str("hint", "potato help").finish()); }
    else { println!("{msg}"); }
    2
}
fn show_project(symbol: &str) -> AgentResult<Show> {
    let symbol = selector(symbol, "main.ptl")?;
    let mut paths = Vec::new();
    fn visit(path: &Path, depth: usize, paths: &mut Vec<PathBuf>) {
        if depth > 16 || paths.len() > 4096 { return; }
        if let Ok(entries) = fs::read_dir(path) {
            for entry in entries.flatten() {
                let p = entry.path(); let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() && !entry.file_name().to_string_lossy().starts_with('.') && entry.file_name() != "target" { visit(&p, depth + 1, paths); }
                else if kind.is_file() && p.extension().is_some_and(|e| e == "ptl") { paths.push(p); }
            }
        }
    }
    visit(Path::new("."), 0, &mut paths); paths.sort();
    if paths.len() > 4096 { return Err(error("A606", "project search exceeds 4096 files; use a path:: selector or --file")); }
    let mut matches = Vec::new(); let mut available = Vec::new();
    for path in paths {
        let file = path.strip_prefix(".").unwrap_or(&path).to_string_lossy().replace('\\', "/");
        let Ok(source) = read(&file) else { continue };
        let Ok(outline) = outline_source(&source, &file) else { continue };
        for item in &outline.items {
            available.push(format!("{file}::{}", item.sym));
            if item.sym == symbol { matches.push(Show { sym: item.sym.clone(), at: item.at.clone(), hash: item.hash.clone(), source: source[item.start..item.end].into() }); }
        }
    }
    if matches.len() == 1 { return Ok(matches.remove(0)); }
    if matches.len() > 1 { return Err(error("A606", format!("selector matches {} files; use path::SYMBOL: {}", matches.len(), matches.iter().map(|s| s.at.file.as_str()).collect::<Vec<_>>().join(", ")))); }
    let closest = crate::error::suggest(&symbol, available.iter().map(|s| selector_parts(s).1));
    Err(vec![Diag::new("A600", format!("target `{symbol}` not found")).hint(closest.map(|s| format!("did you mean `{s}`?")).unwrap_or_else(|| "use --file FILE to narrow the search".into()))])
}
