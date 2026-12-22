//! F7: Yukon name resolution and value-semantics binding checks.
//!
//! Top level, functions and tests have separate scopes. Each `if`/`elif`/`else`/`for`/`while` body
//! is a block: the names it makes (and a `for` target) end with it, so a sibling block may reuse a
//! name (E6). A name still cannot repeat in one block or hide an enclosing block's name (E108).
//! Every declaration keeps its own binding ID and slot, so the execution tiers see no change. Lambdas and comprehensions have private scopes and capture values. Resolution records
//! binding IDs at every name occurrence, so F8 and the execution tiers need no string lookup.
//! `check_program` combines parsing, resolution and compiler verification of published fixes.
use super::ast::*;
use super::fx::{FxHashMap, FxHashSet};
use super::parse_program;
use crate::fmt::foreign::parse_program_unverified;
use crate::error::diag::{sort_diags, App, Diag, Fix, Span};
use crate::error::suggest;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

pub type BindingId = usize;
pub type ScopeId = usize;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingKind { Let, Var, Param, MutableParam, Loop, Function, Record, Import }

#[derive(Debug, Clone)]
pub struct Binding {
    pub name: String,
    pub kind: BindingKind,
    pub scope: ScopeId,
    pub slot: usize,
    pub pos: Pos,
    pub declaration: Pos,
    pub symbol: Option<String>,
    pub reads: usize,
    pub writes: usize,
    /// A direct copied value (`var b = a`), including a mutable parameter's local copy.
    pub copied: bool,
    pub last_mutation: Option<Pos>,
    pub annotation: Option<Type>,
    /// A builtin function copied into a binding; retains keyword and mutation metadata.
    pub builtin_alias: Option<&'static str>,
    /// Known function/record/lambda parameter names and whether each has a default.
    pub callable: Option<Vec<(String, bool)>>,
    /// The following fields are private resolver bookkeeping, not runtime state.
    last_read: usize,
    mutation_event: usize,
    receiver: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Scope {
    pub parent: Option<ScopeId>,
    pub symbol: Option<String>,
    pub bindings: Vec<BindingId>,
    /// IDs captured by value by this lambda. Order is first use, deterministic.
    pub captures: Vec<BindingId>,
    names: FxHashMap<String, BindingId>,
    lambda: bool,
}
impl Scope {
    pub fn binding(&self, name: &str) -> Option<BindingId> { self.names.get(name).copied() }
}

#[derive(Debug, Clone, Default)]
pub struct Resolution {
    pub bindings: Vec<Binding>,
    pub scopes: Vec<Scope>,
    /// Function/test/lambda/comprehension node span to its private scope.
    pub scope_at: HashMap<Pos, ScopeId>,
    pub references: HashMap<Pos, BindingId>,
    /// Builtin references are their registry names (including module prefixes).
    pub builtins: HashMap<Pos, &'static str>,
    pub modules: HashMap<String, Module>,
    pub diags: Vec<Diag>,
    /// W-EDIT: the edition this file was compiled under (header, else potato.toml, else current).
    pub edition: String,
}

#[derive(Debug, Clone)]
pub struct Module {
    pub file: String,
    pub source: String,
    pub program: Program,
    pub resolution: Box<Resolution>,
}

#[derive(Debug, Clone)]
pub struct CheckedProgram {
    pub program: Program,
    pub resolution: Resolution,
    pub diags: Vec<Diag>,
}
impl CheckedProgram {
    pub fn ok(&self) -> bool { self.diags.iter().all(|d| !d.is_error()) }
}

/// Check source with sibling imports loaded from disk. This is the entry point for F8/R3/P1.
pub fn check_program(source: &str, file: &str) -> CheckedProgram {
    check_with_loader_impl(source, file, &mut |path| std::fs::read_to_string(path).map_err(|e| e.to_string()), true, true)
}

/// Check an in-memory project. The loader receives sibling `.ptl` paths; callers can provide an
/// editor overlay instead of disk. Imports are cached per check; cycles are E130, never recursion.
pub fn check_with_loader(source: &str, file: &str, loader: &mut dyn FnMut(&Path) -> Result<String, String>) -> CheckedProgram {
    check_with_loader_impl(source, file, loader, true, false)
}

/// [`check_with_loader`] with every pass but fix verification: the same program, resolution
/// and diagnostics (warnings included), with fixes left unchecked. For front ends that drop
/// the fixes (the Python dialect's repair rounds).
pub fn check_with_loader_unverified(source: &str, file: &str, loader: &mut dyn FnMut(&Path) -> Result<String, String>) -> CheckedProgram {
    check_with_loader_impl(source, file, loader, false, false)
}

pub(super) fn check_with_loader_impl(source: &str, file: &str, loader: &mut dyn FnMut(&Path) -> Result<String, String>, verified: bool, host_fs: bool) -> CheckedProgram {
    // `host_fs`: may read `potato.lock`, `potato.toml` and the package cache (never for sandboxed programs)
    let mut ctx = Project { loader, active: HashSet::new(), cache: HashMap::new(), fast: !verified, skip_warnings: false, canonical: false, host_fs };
    let mut checked = ctx.check(source, file);
    // M5 owns this additive diagnostic pass; inference remains in F8.
    let ml = super::ml::warnings(&checked.program, &checked.resolution, source, file);
    checked.resolution.diags.extend(ml.clone());
    checked.diags.extend(ml);
    // R4 test-specific diagnostics are additive to the resolver checks.
    let tests = crate::testing::warnings::warnings(&checked.program, &checked.resolution, source, file);
    checked.resolution.diags.extend(tests.clone());
    checked.diags.extend(tests);
    if !verified {
        return checked;
    }
    verify(&mut checked.diags, source, file, &mut ctx);
    // Semantic diagnostics carry the same verified fixes as the aggregate diagnostics.
    for d in &mut checked.resolution.diags {
        if let Some(verified) = checked.diags.iter().find(|v| v.code == d.code && v.at == d.at && v.msg == d.msg) {
            d.fixes = verified.fixes.clone();
        }
    }
    checked
}

/// [`check_with_loader`] for callers that only need the program, its resolution and its
/// errors (the sandbox): no fix verification (it checks the program again per fix) and no
/// warning-only passes.
pub fn check_with_loader_fast(source: &str, file: &str, loader: &mut dyn FnMut(&Path) -> Result<String, String>) -> CheckedProgram {
    let mut ctx = Project { loader, active: HashSet::new(), cache: HashMap::new(), fast: true, skip_warnings: true, canonical: false, host_fs: false };
    ctx.check(source, file)
}

/// Fast sandbox check with optional canonical-only parsing (skips foreign normalizer for
/// machine-generated Yukon) and optional in-place AST capture of the last top-level expression.
pub(crate) fn check_with_loader_sandbox(
    source: &str,
    file: &str,
    canonical: bool,
    capture_after_line: Option<usize>,
    loader: &mut dyn FnMut(&Path) -> Result<String, String>,
) -> (CheckedProgram, bool) {
    let mut ctx = Project { loader, active: HashSet::new(), cache: HashMap::new(), fast: true, skip_warnings: true, canonical, host_fs: false };
    ctx.check_with_capture(source, file, capture_after_line)
}

/// Resolve an already parsed AST. Syntax diagnostics belong to `parse_program`; use
/// `check_program` to publish fixes (it verifies them against both stages).
pub fn resolve_program(program: &Program, source: &str, file: &str) -> Resolution {
    let mut loader = |path: &Path| std::fs::read_to_string(path).map_err(|e| e.to_string());
    let mut ctx = Project { loader: &mut loader, active: HashSet::new(), cache: HashMap::new(), fast: false, skip_warnings: false, canonical: false, host_fs: true };
    ctx.active.insert(PathBuf::from(file));
    let mut result = Resolver::new(source, file, &mut ctx).run(program);
    verify(&mut result.diags, source, file, &mut ctx);
    result
}

struct Project<'a> {
    loader: &'a mut dyn FnMut(&Path) -> Result<String, String>,
    active: HashSet<PathBuf>,
    cache: HashMap<PathBuf, Result<Module, String>>,
    /// Parse without fix verification (callers that drop fixes, and fix verification itself).
    fast: bool,
    /// Skip warning-only resolver work (unused bindings, E109 let/var count pass).
    skip_warnings: bool,
    /// Source is already canonical Yukon (skip `fmt::foreign` normalizer).
    canonical: bool,
    /// True only when imports come from the real host filesystem (never for sandbox loaders).
    host_fs: bool,
}
impl Project<'_> {
    fn check(&mut self, source: &str, file: &str) -> CheckedProgram {
        self.check_with_capture(source, file, None).0
    }
    fn check_with_capture(&mut self, source: &str, file: &str, capture_after_line: Option<usize>) -> (CheckedProgram, bool) {
        let (mut program, mut diags) = if self.canonical {
            super::parser::parse_program_unverified(source, file)
        } else if self.fast {
            parse_program_unverified(source, file)
        } else {
            parse_program(source, file)
        };
        let captured = match capture_after_line {
            Some(after_line) if !diags.iter().any(Diag::is_error) => try_capture_last(&mut program, after_line),
            _ => false,
        };
        let path = PathBuf::from(file);
        let inserted = self.active.insert(path.clone());
        let resolution = Resolver::new(source, file, self).run(&program);
        if inserted { self.active.remove(&path); }
        diags.extend(resolution.diags.iter().cloned());
        sort_diags(&mut diags);
        (CheckedProgram { program, resolution, diags }, captured)
    }
    fn import(&mut self, path: &Path) -> Result<Module, String> {
        if self.active.contains(path) { return Err("cyclic import".into()); }
        if self.active.len() >= 100 { return Err("import nesting exceeds 100 modules".into()); }
        if let Some(module) = self.cache.get(path) { return module.clone(); }
        let was_canonical = self.canonical;
        // Imported user modules may use non-canonical Yukon syntax.
        self.canonical = false;
        let result = (self.loader)(path).and_then(|source| {
            let file = path.to_string_lossy().replace('\\', "/");
            let checked = self.check(&source, &file);
            if let Some(error) = checked.diags.iter().find(|d| d.is_error()) {
                Err(format!("{}: {}", error.at.as_ref().map(Span::render).unwrap_or(file), error.msg))
            } else {
                Ok(Module { file, source, program: checked.program, resolution: Box::new(checked.resolution) })
            }
        });
        self.canonical = was_canonical;
        self.cache.insert(path.to_path_buf(), result.clone());
        result
    }
}

/// Rewrite the last top-level expression statement into `let __sandbox_result = <expr>` in place,
/// preserving exact source positions without reparsing.
fn try_capture_last(program: &mut Program, after_line: usize) -> bool {
    let Some(last) = program.body.last() else { return false };
    let StmtKind::Expr(e) = &last.kind else { return false };
    if last.pos.col != 1 || (last.pos.line as usize) <= after_line {
        return false;
    }
    if matches!(&e.kind, ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Name(n) if matches!(n.as_str(), "print" | "exit" | "fail"))) {
        return false;
    }
    let Some(stmt) = program.body.last_mut() else { return false };
    let pos = stmt.pos;
    let StmtKind::Expr(value) = std::mem::replace(&mut stmt.kind, StmtKind::Error) else {
        unreachable!()
    };
    stmt.kind = StmtKind::Bind {
        mutable: false,
        target: Target::Name("__sandbox_result".into(), Pos::new(0, 0, 0, 0)),
        annotation: None,
        value,
    };
    stmt.pos = pos;
    true
}

fn verify(diags: &mut [Diag], source: &str, file: &str, ctx: &mut Project<'_>) {
    if diags.iter().all(|d| d.fixes.is_empty()) {
        return;
    }
    let baseline: HashMap<String, usize> = counts(diags);
    // Re-checks read only codes and counts: they skip verifying their own fixes.
    let was_fast = std::mem::replace(&mut ctx.fast, true);
    let original_errors = parse_program_unverified(source, file).1.iter().filter(|d| d.is_error()).count();
    for diag in diags {
        let own = baseline.get(&diag.code).copied().unwrap_or(0);
        diag.fixes.retain(|fix| {
            if fix.app == App::Placeholder { return true; }
            if fix.files() != [file] { return false; }
            let Ok(fixed) = fix.apply(file, source) else { return false; };
            let after = ctx.check(&fixed, file);
            // Every fix must parse, even if other independent syntax problems exist.
            let (_, parser_diags) = parse_program_unverified(&fixed, file);
            if parser_diags.iter().filter(|d| d.is_error()).count() > original_errors { return false; }
            if fix.app == App::Maybe { return true; }
            after.diags.iter().filter(|d| d.code == diag.code).count() < own
                && after.diags.iter().filter(|d| d.is_error()).all(|d| after.diags.iter().filter(|v| v.code == d.code).count() <= baseline.get(&d.code).copied().unwrap_or(0))
        });
    }
    ctx.fast = was_fast;
}
fn counts(diags: &[Diag]) -> HashMap<String, usize> {
    let mut counts = HashMap::new();
    for d in diags.iter().filter(|d| d.is_error()) { *counts.entry(d.code.clone()).or_insert(0) += 1; }
    // Warnings participate in their own-code clearing but must not block another warning's fix.
    for d in diags.iter().filter(|d| !d.is_error()) { counts.entry(d.code.clone()).or_insert_with(|| diags.iter().filter(|v| v.code == d.code).count()); }
    counts
}

#[derive(Clone, Default)]
struct Builtin { name: &'static str, receiver: &'static str, purity: &'static str, keywords: std::borrow::Cow<'static, [&'static str]>, tensor: bool }
use std::borrow::Cow;
include!(concat!(env!("OUT_DIR"), "/res_registry.rs"));
/// Static tables generated by build.rs from builtins.toml (S1: nothing is parsed at startup).
struct Registry;
impl Registry {
    fn function(&self, name: &str) -> Option<&'static Builtin> {
        FUNCTIONS.binary_search_by(|b| b.name.cmp(name)).ok().map(|i| &FUNCTIONS[i])
    }
    fn names<'a>(&self) -> impl Iterator<Item = &'a str> { FUNCTIONS.iter().map(|b| b.name) }
    fn methods(&self, name: &str) -> Option<&'static [Builtin]> {
        METHODS.binary_search_by(|m| m.0.cmp(name)).ok().map(|i| METHODS[i].1)
    }
}
fn registry() -> &'static Registry { static R: Registry = Registry; &R }

/// Static O(log N) check whether `name` is a registered builtin function or method (zero startup parsing).
pub(crate) fn is_builtin_name(name: &str) -> bool {
    FUNCTIONS.binary_search_by(|b| b.name.cmp(name)).is_ok()
        || METHODS.binary_search_by(|m| m.0.cmp(name)).is_ok()
}

/// Static O(log N) check whether any builtin named `name` accepts keyword argument `kw`.
pub(crate) fn builtin_has_keyword(name: &str, kw: &str) -> bool {
    if let Ok(i) = FUNCTIONS.binary_search_by(|b| b.name.cmp(name)) {
        if FUNCTIONS[i].keywords.iter().any(|k| *k == kw) {
            return true;
        }
    }
    if let Ok(i) = METHODS.binary_search_by(|m| m.0.cmp(name)) {
        if METHODS[i].1.iter().any(|b| b.keywords.iter().any(|k| *k == kw)) {
            return true;
        }
    }
    false
}

/// Remaining Python/phase-1 aliases. Receiver forms get whole-call, verified rewrites.
const ALIASES: &[(&str, &str)] = &[
    ("length", "len"), ("sort", "sorted"), ("reverse", "reversed"), ("text", "str"),
    ("ask", "input"), ("ask_num", "float(input(...))"), ("number", "int"),
    ("upper", ".upper()"), ("lower", ".lower()"), ("trim", ".strip()"), ("split", ".split()"),
    ("join", ".join()"), ("replace", ".replace()"), ("starts_with", ".startswith()"),
    ("ends_with", ".endswith()"), ("chars", "list"), ("index_of", ".find()"),
    ("slice", "[a:b]"), ("contains", "in"), ("copy", ".copy()"), ("pop", ".pop()"),
    ("pick", "random.choice"), ("shuffle", "random.shuffle"), ("remove", ".remove()"),
    ("type_of", "isinstance"), ("time", "time.time"), ("sleep", "time.sleep"),
];

struct Resolver<'s, 'p, 'a> {
    source: &'s str,
    file: &'s str,
    lines: Vec<&'s str>,
    project: &'p mut Project<'a>,
    result: Resolution,
    scope: ScopeId,
    event: usize,
    loops: usize,
    in_fn: bool,
    missing: FxHashSet<(ScopeId, String)>,
    /// Names made inside a block that has ended, with the declaration position (for E123 hints).
    closed: FxHashMap<(ScopeId, String), Pos>,
    /// Hoisted names (declared later in the same function or file) that an earlier block's own
    /// declaration of the same name temporarily hides; restored when that block ends.
    shadowed: Vec<(ScopeId, String, BindingId)>,
    assignment_counts: FxHashMap<(ScopeId, String), usize>,
}
impl<'s, 'p, 'a> Resolver<'s, 'p, 'a> {
    fn new(source: &'s str, file: &'s str, project: &'p mut Project<'a>) -> Self {
        let host_fs = project.host_fs;
        let mut r = Self { source, file, lines: source.split('\n').collect(), project, result: Resolution::default(), scope: 0, event: 0, loops: 0, in_fn: false, missing: FxHashSet::default(), closed: FxHashMap::default(), shadowed: Vec::new(), assignment_counts: FxHashMap::default() };
        r.scope = r.new_scope(None, None, false);
        r.result.edition = if host_fs {
            crate::pkg::edition_of(file, source)
        } else {
            crate::pkg::header_edition(source).unwrap_or_else(|| crate::pkg::CURRENT_EDITION.into())
        };
        if !crate::pkg::SUPPORTED_EDITIONS.contains(&r.result.edition.as_str()) {
            let d = r.diag("E130", Pos::new(1, 1, 1, 1), format!("unsupported edition `{}`; this compiler supports {}", r.result.edition, crate::pkg::SUPPORTED_EDITIONS.join(", ")));
            r.result.diags.push(d);
        }
        r
    }
    fn new_scope(&mut self, parent: Option<ScopeId>, symbol: Option<String>, lambda: bool) -> ScopeId {
        let id = self.result.scopes.len();
        self.result.scopes.push(Scope { parent, symbol, bindings: Vec::new(), captures: Vec::new(), names: FxHashMap::default(), lambda });
        id
    }
    fn run(mut self, program: &Program) -> Resolution {
        // Function/record declarations are visible before definition. Top-level bindings are
        // collected before functions so every body can access the complete top-level scope.
        self.result.bindings.reserve(program.body.len() / 2);
        self.result.references.reserve(program.body.len());
        self.result.builtins.reserve(program.body.len() / 2);
        self.result.scopes[0].names.reserve(program.body.len() / 2);
        self.collect(&program.body);
        if !self.project.skip_warnings {
            self.count_deep(&program.body);
        }
        self.block(&program.body);
        if !self.project.skip_warnings {
            self.warnings();
        }
        sort_diags(&mut self.result.diags);
        self.result
    }
    fn diag(&self, code: &str, pos: Pos, msg: impl Into<String>) -> Diag {
        let mut d = Diag::new(code, msg).at(pos.span(self.file));
        if let Some(line) = self.lines.get(pos.line.saturating_sub(1) as usize) { d = d.src(*line); }
        if let Some(sym) = &self.result.scopes[self.scope].symbol { d = d.sym(sym); }
        d
    }
    fn lookup(&self, name: &str) -> Option<BindingId> {
        let mut scope = Some(self.scope);
        while let Some(s) = scope {
            if let Some(id) = self.result.scopes[s].names.get(name) { return Some(*id); }
            scope = self.result.scopes[s].parent;
        }
        None
    }
    fn declare(&mut self, name: &str, pos: Pos, kind: BindingKind, declaration: Pos, copied: bool, annotation: Option<Type>, receiver: Option<String>, callable: Option<Vec<(String, bool)>>) {
        let mut hoisted_later = None;
        if let Some(previous) = self.result.scopes[self.scope].names.get(name).copied() {
            // A name made later in the source was collected early (so functions see it). It is not
            // in scope yet, so an earlier block may make its own name; the later one returns after.
            let pb = self.result.bindings[previous].pos;
            let pending = (pb.line, pb.col) > (pos.line, pos.col) && self.result.bindings[previous].scope == self.scope;
            if pending { hoisted_later = Some(previous); }
        }
        if let Some(previous) = self.result.scopes[self.scope].names.get(name).copied().filter(|_| hoisted_later.is_none()) {
            // F3/F4 own E129 for duplicate parameter names; do not cascade into E108.
            if matches!(kind, BindingKind::Param | BindingKind::MutableParam)
                && matches!(self.result.bindings[previous].kind, BindingKind::Param | BindingKind::MutableParam) {
                self.result.references.insert(pos, previous);
                return;
            }
            // Reusing a for target in this scope is not a new declaration (Python spelling).
            if kind == BindingKind::Loop && self.result.bindings[previous].scope == self.scope && self.result.bindings[previous].kind == BindingKind::Loop {
                self.result.references.insert(pos, previous); return;
            }
            let b = &self.result.bindings[previous];
            let (prev_kind, prev_pos) = (b.kind, b.pos);
            let mut d = self.diag("E108", pos, format!("`{name}` is already declared in this block or an enclosing one; a name is made once per block and cannot hide an outer one"))
                .related(prev_pos.span(self.file), "first declaration").hint("choose a different name, or assign the existing `var` (`x = ...`)");
            // `var x = ..` again for a `var` that is still in scope: the Python reflex is plain assignment.
            if prev_kind == BindingKind::Var && matches!(kind, BindingKind::Let | BindingKind::Var) {
                if let Some(line) = self.lines.get(declaration.line.saturating_sub(1) as usize) {
                    let rest: String = line.chars().skip(declaration.col.saturating_sub(1) as usize).collect();
                    let after = rest.strip_prefix("let ").or_else(|| rest.strip_prefix("var ")).map(str::trim_start);
                    if let Some(tail) = after.and_then(|t| t.strip_prefix(name)).map(str::trim_start) {
                        if tail.starts_with('=') && !tail.starts_with("==") {
                            let at = Pos::new(declaration.line, declaration.col, declaration.line, declaration.col + 4).span(self.file);
                            d = d.fix(Fix::maybe("E108.assign", format!("assign the existing `var {name}` instead")).edit(at, ""));
                        }
                    }
                }
            }
            self.result.diags.push(d);
            self.result.references.insert(pos, previous);
            return;
        }
        let id = self.result.bindings.len();
        let sc = &mut self.result.scopes[self.scope];
        let slot = sc.bindings.len();
        sc.bindings.push(id); sc.names.insert(name.into(), id);
        if let Some(previous) = hoisted_later { self.shadowed.push((self.scope, name.to_string(), previous)); }
        self.result.bindings.push(Binding { name: name.into(), kind, scope: self.scope, slot, pos, declaration, symbol: sc.symbol.clone(), reads: 0, writes: 0, copied, last_mutation: None, annotation, builtin_alias: None, last_read: 0, mutation_event: 0, receiver, callable });
                self.result.references.insert(pos, id);
    }
    fn target_decl(&mut self, target: &Target, kind: BindingKind, decl: Pos, copied: bool, annotation: &Option<Type>, receiver: &Option<String>) {
        match target {
            Target::Name(name, pos) => self.declare(name, *pos, kind, decl, copied, annotation.clone(), receiver.clone(), None),
            Target::Tuple(xs, _) => for x in xs { self.target_decl(x, kind, decl, copied, &None, &None); }
        }
    }
    fn collect(&mut self, body: &[Stmt]) {
        for stmt in body {
            match &stmt.kind {
                StmtKind::Bind { mutable, target, annotation, value } => {
                    let receiver = annotation.as_ref().and_then(type_receiver).or_else(|| self.receiver(value));
                    self.target_decl(target, if *mutable { BindingKind::Var } else { BindingKind::Let }, stmt.pos, matches!(value.kind, ExprKind::Name(_) | ExprKind::Attr { .. } | ExprKind::Index { .. }), annotation, &receiver);
                    if let Target::Name(_, pos) = target {
                      if matches!(value.kind, ExprKind::Name(_) | ExprKind::Lambda { .. } | ExprKind::Attr { .. }) {
                        if let Some(id) = self.result.references.get(pos).copied() {
                            if self.result.bindings[id].pos == *pos {
                                self.result.bindings[id].callable = self.signature(value);
                                self.result.bindings[id].builtin_alias = self.builtin(value).map(|b| b.name);
                            }
                        }
                      }
                    }
                }
                StmtKind::Fn { name, name_pos, params, .. } | StmtKind::Record { name, name_pos, fields: params } => {
                    let kind = if matches!(stmt.kind, StmtKind::Fn { .. }) { BindingKind::Function } else { BindingKind::Record };
                    self.declare(name, *name_pos, kind, stmt.pos, false, None, None, Some(params.iter().map(|p| (p.name.clone(), p.default.is_some())).collect()));
                }
                StmtKind::Import { name, name_pos } => {
                    if !is_module(name) {
                        self.declare(name, *name_pos, BindingKind::Import, stmt.pos, false, None, None, None);
                        self.load_import(name, *name_pos);
                    }
                }
                _ => {}
            }
        }
    }
    /// Assignment counts are per function (not per block): they choose `let` or `var` for E109 fixes.
    fn count_deep(&mut self, body: &[Stmt]) {
        self.count_assignments(body);
        for stmt in body {
            match &stmt.kind {
                StmtKind::For { body, .. } | StmtKind::While { body, .. } => self.count_deep(body),
                StmtKind::If { arms, otherwise } => { for arm in arms { self.count_deep(&arm.body); } if let Some(body) = otherwise { self.count_deep(body); } }
                _ => {}
            }
        }
    }
    /// Run a statement block as its own name scope; `target` is a `for` target made with the block.
    fn scoped_block(&mut self, target: Option<(&Target, Pos)>, body: &[Stmt]) -> bool {
        let scope = self.scope;
        let mark = self.result.scopes[scope].bindings.len();
        let shadow_mark = self.shadowed.len();
        if let Some((t, decl)) = target { self.target_decl(t, BindingKind::Loop, decl, false, &None, &None); }
        self.collect(body);
        let stops = self.block(body);
        let ids: Vec<BindingId> = self.result.scopes[scope].bindings[mark..].to_vec();
        for id in ids {
            let name = self.result.bindings[id].name.clone();
            if self.result.scopes[scope].names.get(&name) == Some(&id) {
                self.result.scopes[scope].names.remove(&name);
                self.closed.insert((scope, name), self.result.bindings[id].pos);
            }
        }
        while self.shadowed.len() > shadow_mark {
            let (sc, name, previous) = self.shadowed.pop().unwrap();
            self.result.scopes[sc].names.insert(name, previous);
        }
        stops
    }
    fn count_assignments(&mut self, body: &[Stmt]) {
        for stmt in body {
            // The recursive collect pass counts each nested block separately.
            match &stmt.kind {
                StmtKind::Assign { target, .. } | StmtKind::AugAssign { target, .. } | StmtKind::Del(target) => self.count_target(target),
                _ => {}
            }
            match &stmt.kind {
                StmtKind::Bind { value, .. } => self.count_mutations(value),
                StmtKind::Assign { target, value } | StmtKind::AugAssign { target, value, .. } => { self.count_mutations(target); self.count_mutations(value); }
                StmtKind::Expr(e) | StmtKind::Fail(e) | StmtKind::Del(e) => self.count_mutations(e),
                StmtKind::Assert { cond, message } => { self.count_mutations(cond); if let Some(e) = message { self.count_mutations(e); } }
                StmtKind::Return(Some(e)) => self.count_mutations(e),
                StmtKind::If { arms, .. } => for arm in arms { self.count_mutations(&arm.cond); },
                StmtKind::While { cond, .. } => self.count_mutations(cond),
                StmtKind::For { iter, .. } => self.count_mutations(iter),
                StmtKind::Fn { params, .. } | StmtKind::Record { fields: params, .. } => for p in params { if let Some(e) = &p.default { self.count_mutations(e); } },
                _ => {}
            }
        }
    }
    fn count_mutations(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Call { func, args, kwargs } => {
                if self.builtin(func).is_some_and(|b| b.purity == "mutates") {
                    if let Some(arg) = args.first().or_else(|| kwargs.iter().find(|k| k.name.as_deref() == Some("x")).map(|k| &k.value)) { self.count_target(arg); }
                } else if let ExprKind::Attr { obj, name, .. } = &func.kind {
                    if self.method(obj, name).is_some_and(|b| b.purity == "mutates") { self.count_target(obj); }
                }
                self.count_mutations(func);
                for e in args { self.count_mutations(e); }
                for k in kwargs { self.count_mutations(&k.value); }
            }
            ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => self.count_mutations(operand),
            ExprKind::Attr { obj, .. } => self.count_mutations(obj),
            ExprKind::Index { obj, index } => { self.count_mutations(obj); self.count_mutations(index); }
            ExprKind::Binary { left, right, .. } => { self.count_mutations(left); self.count_mutations(right); }
            ExprKind::Tuple(xs) | ExprKind::List(xs) | ExprKind::Set(xs) | ExprKind::BoolOp { values: xs, .. } => for x in xs { self.count_mutations(x); },
            ExprKind::Compare { first, rest, .. } => { self.count_mutations(first); for x in rest { self.count_mutations(x); } }
            ExprKind::IfExp { cond, then, other } => { self.count_mutations(cond); self.count_mutations(then); self.count_mutations(other); }
            ExprKind::Slice { lo, hi, step } => for x in [lo, hi, step].into_iter().flatten() { self.count_mutations(x); },
            ExprKind::Dict(xs) => for x in xs { match x { DictItem::Pair(k, v) => { self.count_mutations(k); self.count_mutations(v); }, DictItem::Spread(e) => self.count_mutations(e) } },
            ExprKind::Comp { elt, gens, .. } => { self.count_mutations(elt); self.count_generators(gens); }
            ExprKind::DictComp { key, value, gens } => { self.count_mutations(key); self.count_mutations(value); self.count_generators(gens); }
            ExprKind::FStr { parts, .. } => self.count_fparts(parts),
            ExprKind::Lambda { params, .. } => for p in params { if let Some(e) = &p.default { self.count_mutations(e); } },
            _ => {}
        }
    }
    fn count_generators(&mut self, gens: &[CompFor]) {
        for gen in gens { self.count_mutations(&gen.iter); for c in &gen.conds { self.count_mutations(c); } }
    }
    fn count_fparts(&mut self, parts: &[FPart]) {
        for part in parts {
            if let FPart::Field(f) = part { self.count_mutations(&f.expr); if let Some(FSpec::Dynamic(parts)) = &f.spec { self.count_fparts(parts); } }
        }
    }
    fn count_target(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Name(n) => *self.assignment_counts.entry((self.scope, n.clone())).or_default() += 1,
            ExprKind::Attr { obj, .. } | ExprKind::Index { obj, .. } => self.count_target(obj),
            ExprKind::Tuple(xs) | ExprKind::List(xs) => for x in xs { self.count_target(x); },
            _ => {}
        }
    }
    fn block(&mut self, body: &[Stmt]) -> bool {
        let mut terminated = false;
        let mut warned = false;
        for stmt in body {
            if terminated && !warned && !matches!(stmt.kind, StmtKind::Error) {
                self.result.diags.push(self.diag("W501", stmt.pos, "this statement is unreachable").hint("remove the unreachable code"));
                warned = true;
            }
            let stops = self.statement(stmt);
            terminated |= stops;
        }
        terminated
    }
    fn statement(&mut self, stmt: &Stmt) -> bool {
        match &stmt.kind {
            StmtKind::Bind { target, value, .. } => {
                // Refresh after every declaration has been collected: a function value may
                // refer to a named function defined later in the file.
                if let Target::Name(_, pos) = target {
                  if matches!(value.kind, ExprKind::Name(_) | ExprKind::Lambda { .. } | ExprKind::Attr { .. }) {
                    if let Some(id) = self.result.references.get(pos).copied() {
                        if self.result.bindings[id].pos == *pos {
                            self.result.bindings[id].callable = self.signature(value);
                            self.result.bindings[id].builtin_alias = self.builtin(value).map(|b| b.name);
                        }
                    }
                  }
                }
                self.expr(value);
            }
            StmtKind::Assign { target, value } => {
                self.expr(value);
                if self.undeclared_assignment(target, stmt) { self.target_indices(target); }
                else { self.write(target, false); }
                if let ExprKind::Name(name) = &target.kind {
                    if let Some(id) = self.lookup(name) {
                        self.result.bindings[id].callable = self.signature(value);
                        self.result.bindings[id].builtin_alias = self.builtin(value).map(|b| b.name);
                    }
                }
            }
            StmtKind::AugAssign { target, value, .. } => { self.expr(value); self.write(target, true); }
            StmtKind::Del(target) => self.write(target, false),
            StmtKind::Import { .. } => {},
            StmtKind::Fail(e) => { self.expr(e); return true; }
            StmtKind::Assert { cond, message } => { self.expr(cond); if let Some(e) = message { self.expr(e); } }
            StmtKind::Expr(e) => {
                let before = self.result.diags.len();
                self.expr(e);
                if self.pure(e) && self.result.diags[before..].iter().all(|d| !d.is_error()) {
                    let mut d = self.diag("E124", e.pos, "the result of this pure expression is unused").hint("assign or use the result");
                    if let Some(root) = pure_receiver(e) {
                        if let ExprKind::Name(name) = &root.kind {
                            if self.lookup(name).is_some_and(|id| mutable(self.result.bindings[id].kind)) {
                                d = d.fix(Fix::maybe("E124.assign", "keep the result").edit(e.pos.start().span(self.file), format!("{name} = ")));
                            } else {
                                d = d.fix(Fix::maybe("E124.bind", "keep the result in a new binding").edit(e.pos.start().span(self.file), "let result = "));
                            }
                        }
                    }
                    self.result.diags.push(d);
                }
                if let ExprKind::Call { func, .. } = &e.kind {
                    if self.builtin(func).is_some_and(|b| matches!(b.name, "fail" | "exit")) { return true; }
                }
            }
            StmtKind::Return(e) => {
                if !self.in_fn { self.result.diags.push(self.diag("E111", stmt.pos, "`return` only works inside a function").hint("move it inside a `fn`")); }
                if let Some(e) = e { self.expr(e); }
                return true;
            }
            StmtKind::Break | StmtKind::Continue => {
                if self.loops == 0 { self.result.diags.push(self.diag("E110", stmt.pos, "`break` and `continue` only work inside a loop").hint("move it inside a `for` or `while`")); }
                return true;
            }
            StmtKind::Pass => self.result.diags.push(self.diag("W518", stmt.pos, "`pass` is unnecessary").fix(Fix::machine("W518.pass", "remove `pass`").edit(stmt.pos.span(self.file), ""))),
            StmtKind::If { arms, otherwise } => {
                let mut all = otherwise.is_some();
                for arm in arms { self.expr(&arm.cond); all &= self.scoped_block(None, &arm.body); }
                if let Some(body) = otherwise { all &= self.scoped_block(None, body); }
                return all;
            }
            StmtKind::While { cond, body } => { self.expr(cond); self.loops += 1; self.scoped_block(None, body); self.loops -= 1; }
            StmtKind::For { target, iter, body } => { self.expr(iter); self.loops += 1; self.scoped_block(Some((target, stmt.pos)), body); self.loops -= 1; }
            StmtKind::Fn { name, params, body, .. } => {
                for p in params { if let Some(e) = &p.default { self.expr(e); } }
                let previous = self.scope;
                self.scope = self.new_scope(Some(0), Some(format!("fn {name}")), false);
                self.result.scope_at.insert(stmt.pos, self.scope);
                for p in params {
                    self.declare(&p.name, p.name_pos, if p.mutable { BindingKind::MutableParam } else { BindingKind::Param }, p.pos, p.mutable, p.annotation.clone(), p.annotation.as_ref().and_then(type_receiver), None);
                }
                self.collect(body);
                if !self.project.skip_warnings {
                    self.count_deep(body);
                }
                let (in_fn, loops) = (self.in_fn, self.loops);
                self.in_fn = true; self.loops = 0;
                self.block(body);
                self.in_fn = in_fn; self.loops = loops; self.scope = previous;
            }
            StmtKind::Test { name, body, .. } => {
                let previous = self.scope;
                self.scope = self.new_scope(Some(0), Some(format!("test \"{name}\"")), false);
                self.result.scope_at.insert(stmt.pos, self.scope);
                self.collect(body);
                if !self.project.skip_warnings {
                    self.count_deep(body);
                }
                let (in_fn, loops) = (self.in_fn, self.loops);
                self.in_fn = false; self.loops = 0;
                self.block(body);
                self.in_fn = in_fn; self.loops = loops; self.scope = previous;
            }
            StmtKind::Record { fields, .. } => for p in fields { if let Some(e) = &p.default { self.expr(e); } },
            StmtKind::DrawPotato | StmtKind::Error => {}
        }
        false
    }
    fn undeclared_assignment(&mut self, target: &Expr, stmt: &Stmt) -> bool {
        let mut names = Vec::new();
        fn gather<'e>(e: &'e Expr, out: &mut Vec<(&'e str, Pos)>) -> bool {
            match &e.kind {
                ExprKind::Name(n) => { out.push((n, e.pos)); true }
                ExprKind::Tuple(xs) | ExprKind::List(xs) => xs.iter().all(|x| gather(x, out)),
                _ => false,
            }
        }
        if !gather(target, &mut names) || names.is_empty() { return false; }
        let missing: Vec<_> = names.iter().filter(|(n, _)| self.lookup(n).is_none()).copied().collect();
        if missing.is_empty() { return false; }
        let all_missing = names.len() == missing.len();
        let mutable = names.iter().any(|(n, _)| self.assignment_counts.get(&(self.scope, n.to_string())).copied().unwrap_or(0) > 1);
        let mut d = self.diag("E109", missing[0].1, format!("`{}` has not been declared", missing[0].0)).expected("a declared binding").found("a new name");
        if all_missing {
            d = d.hint("declare the name before assigning it").fix(Fix::machine("E109.declare", "declare the new binding").edit(stmt.pos.start().span(self.file), if mutable { "var " } else { "let " }));
            // Recover the intended declaration so later uses do not cascade into E123.
            for (n, pos) in missing { self.declare(n, pos, if mutable { BindingKind::Var } else { BindingKind::Let }, stmt.pos, false, None, None, None); }
        } else { d = d.hint("declare each new name separately before destructuring"); }
        self.result.diags.push(d);
        true
    }
    fn use_binding(&mut self, id: BindingId, pos: Pos, read: bool) {
        self.result.references.insert(pos, id);
        if read {
            self.event += 1;
            let b = &mut self.result.bindings[id]; b.reads += 1; b.last_read = self.event;
        }
        let binding_scope = self.result.bindings[id].scope;
        let mut sc = Some(self.scope);
        while let Some(s) = sc {
            if s == binding_scope { break; }
            let scope = &mut self.result.scopes[s];
            if scope.lambda && !scope.captures.contains(&id) { scope.captures.push(id); }
            sc = scope.parent;
        }
    }
    fn name(&mut self, name: &str, pos: Pos, call: bool) {
        if let Some(id) = self.lookup(name) { self.use_binding(id, pos, true); }
        else if registry().function(name).is_some() || is_module(name) || matches!(name, "inf" | "f32" | "f64" | "i32" | "i64" | "Any") {
            let key = registry().function(name).map(|b| b.name).unwrap_or_else(|| match name {
                "math" => "math", "random" => "random", "json" => "json", "time" => "time", "csv" | "re" | "os" | "glob" | "sys" | "requests" | "subprocess" | "datetime" | "plot" | "hashlib" | "base64" | "uuid" | "logging" | "shutil" | "tempfile" | "collections" | "itertools" | "statistics" | "functools" | "heapq" | "bisect" | "operator" => batteries_module(name).unwrap(), "inf" => "inf", "f32" => "f32", "f64" => "f64", "i32" => "i32", "i64" => "i64", _ => "Any"
            });
            self.result.builtins.insert(pos, key);
        } else if !self.missing.contains(&(self.scope, name.to_string())) {
            self.missing.insert((self.scope, name.to_string()));
            let code = if call { "E105" } else { "E123" };
            let mut d = self.diag(code, pos, format!("unknown {} `{name}`", if call { "function" } else { "name" }));
            let alias = ALIASES.iter().find(|(old, _)| *old == name).map(|(_, new)| new.to_string());
            let candidates = std::iter::successors(Some(self.scope), |&s| self.result.scopes[s].parent).flat_map(|s| self.result.scopes[s].names.keys().map(String::as_str)).chain(registry().names());
            let closed_at = self.closed.get(&(self.scope, name.to_string())).copied().filter(|_| !call);
            if let Some(at) = closed_at {
                d = d.hint(format!("`{name}` was made inside a block that ended before this line (line {}); make it before that block to use it here", at.line));
            } else if let Some(new) = alias.or_else(|| suggest(name, candidates)) {
                d = d.hint(format!("did you mean `{new}`?"));
                if !new.starts_with('.') && !new.contains(['(', '[', ' ']) {
                    d = d.fix(Fix::maybe(format!("{code}.rename"), format!("use `{new}`")).edit(pos.span(self.file), new));
                }
            } else { d = d.hint(if call { "define a top-level `fn` with this name" } else { "declare it with `let` or `var`" }); }
            self.result.diags.push(d);
        }
    }
    fn target_indices(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Attr { obj, .. } => self.target_indices(obj),
            ExprKind::Index { obj, index } => { self.target_indices(obj); self.expr(index); }
            ExprKind::Tuple(xs) | ExprKind::List(xs) => for x in xs { self.target_indices(x); },
            _ => {}
        }
    }
    fn write(&mut self, e: &Expr, reads_old: bool) {
        self.target_indices(e);
        self.write_root(e, reads_old);
    }
    fn write_root(&mut self, e: &Expr, reads_old: bool) {
        match &e.kind {
            ExprKind::Name(name) => {
                let Some(id) = self.lookup(name) else {
                    if self.missing.insert((self.scope, name.clone())) {
                        self.result.diags.push(self.diag("E109", e.pos, format!("`{name}` has not been declared")).hint("declare it with `var` before changing it"));
                    }
                    return;
                };
                self.use_binding(id, e.pos, reads_old);
                let b = &self.result.bindings[id];
                let mut ancestor = Some(self.scope);
                let mut captured = false;
                while let Some(scope) = ancestor {
                    if scope == b.scope { break; }
                    captured |= self.result.scopes[scope].lambda;
                    ancestor = self.result.scopes[scope].parent;
                }
                if b.kind == BindingKind::Loop {
                    self.result.diags.push(self.diag("E120", e.pos, format!("loop variable `{name}` cannot change")).hint(format!("copy it first: `var local_{name} = {name}`")));
                } else if !mutable(b.kind) || captured {
                    let mut d = self.diag("E107", e.pos, format!("`{name}` is {}, it cannot change", if captured { "a captured value" } else if b.kind == BindingKind::Param { "a parameter" } else { "immutable" }))
                        .expected("a var binding").found(format!("{:?} {name}", b.kind)).related(b.pos.span(self.file), "binding declared here");
                    if b.kind == BindingKind::Let && !captured {
                        let at = Pos::new(b.declaration.line, b.declaration.col, b.declaration.line, b.declaration.col + 3).span(self.file);
                        d = d.hint("make it a var").fix(Fix::machine("E107.use-var", format!("change `let {name}` to `var {name}`")).edit(at, "var"));
                    } else if b.kind == BindingKind::Param && !captured {
                        d = d.hint("the caller does not see this change; return the new value")
                            .fix(Fix::machine("E107.mutable-param", "make a mutable local parameter copy").edit(b.pos.start().span(self.file), "var "));
                    } else { d = d.hint("make a local mutable copy and return the new value"); }
                    self.result.diags.push(d);
                }
                self.event += 1;
                let b = &mut self.result.bindings[id];
                b.writes += 1;
                b.last_mutation = Some(e.pos); b.mutation_event = self.event;
            }
            ExprKind::Attr { obj, .. } | ExprKind::Index { obj, .. } => self.write_root(obj, reads_old),
            ExprKind::Tuple(xs) | ExprKind::List(xs) => for x in xs { self.write_root(x, reads_old); },
            // A temporary returned by an expression can be mutated; it has no immutable root.
            _ => self.expr(e),
        }
    }
    fn expr(&mut self, e: &Expr) {
        match &e.kind {
            ExprKind::Name(n) => self.name(n, e.pos, false),
            ExprKind::FStr { parts, .. } => self.fparts(parts),
            ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => self.expr(operand),
            ExprKind::Binary { left, right, .. } => { self.expr(left); self.expr(right); }
            ExprKind::BoolOp { values, .. } | ExprKind::Tuple(values) | ExprKind::List(values) | ExprKind::Set(values) => for value in values { self.expr(value); },
            ExprKind::Compare { first, rest, .. } => { self.expr(first); for x in rest { self.expr(x); } }
            ExprKind::IfExp { cond, then, other } => { self.expr(cond); self.expr(then); self.expr(other); }
            ExprKind::Lambda { params, body } => {
                for p in params { if let Some(e) = &p.default { self.expr(e); } }
                let previous = self.scope;
                self.scope = self.new_scope(Some(previous), self.result.scopes[previous].symbol.clone(), true);
                self.result.scope_at.insert(e.pos, self.scope);
                for p in params { self.declare(&p.name, p.pos, BindingKind::Param, p.pos, false, None, None, None); }
                self.expr(body); self.scope = previous;
            }
            ExprKind::Call { func, args, kwargs } => self.call(e, func, args, kwargs),
            ExprKind::Attr { obj, name, name_pos } => {
                if let Some(q) = qualified(e) {
                    // B1: `os.path.join` is a dotted builtin; `os.path` alone is only a prefix.
                    if let Some(root) = chain_root(e).filter(|r| matches!(obj.kind, ExprKind::Attr { .. }) && batteries_module(r).is_some() && self.lookup(r).is_none() && !self.result.modules.contains_key(*r)) {
                        let _ = root;
                        if let Some(b) = registry().function(&q) { self.result.builtins.insert(e.pos, b.name); return; }
                        if registry().names().any(|k| k.starts_with(&format!("{q}."))) { return; }
                        self.unknown_member(&q, *name_pos);
                        return;
                    }
                    if let ExprKind::Name(base) = &obj.kind {
                        if is_module(base) && self.lookup(base).is_none() && !self.result.modules.contains_key(base.as_str()) {
                            if let Some(b) = registry().function(&q) { self.result.builtins.insert(e.pos, b.name); }
                            else { self.unknown_member(&q, *name_pos); }
                            return;
                        }
                        if self.import_member(base, name, *name_pos) { self.expr(obj); return; }
                    }
                }
                self.expr(obj);
            }
            ExprKind::Index { obj, index } => { self.expr(obj); self.expr(index); }
            ExprKind::Slice { lo, hi, step } => for x in [lo, hi, step].into_iter().flatten() { self.expr(x); },
            ExprKind::Dict(items) => for item in items { match item { DictItem::Pair(k, v) => { self.expr(k); self.expr(v); }, DictItem::Spread(e) => self.expr(e) } },
            ExprKind::Comp { elt, gens, .. } => { let previous = self.comprehension(gens); self.result.scope_at.insert(e.pos, self.scope); self.expr(elt); self.scope = previous; }
            ExprKind::DictComp { key, value, gens } => { let previous = self.comprehension(gens); self.result.scope_at.insert(e.pos, self.scope); self.expr(key); self.expr(value); self.scope = previous; }
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Str { .. } | ExprKind::Bool(_) | ExprKind::None | ExprKind::Ellipsis | ExprKind::Error => {}
        }
    }
    fn fparts(&mut self, parts: &[FPart]) {
        for part in parts {
            if let FPart::Field(f) = part { self.expr(&f.expr); if let Some(FSpec::Dynamic(parts)) = &f.spec { self.fparts(parts); } }
        }
    }
    fn comprehension(&mut self, gens: &[CompFor]) -> ScopeId {
        let previous = self.scope;
        // The first iterable is evaluated outside the private comprehension scope.
        if let Some(first) = gens.first() { self.expr(&first.iter); }
        self.scope = self.new_scope(Some(previous), self.result.scopes[previous].symbol.clone(), false);
        for (i, gen) in gens.iter().enumerate() {
            if i > 0 { self.expr(&gen.iter); }
            self.target_decl(&gen.target, BindingKind::Loop, gen.target.pos(), false, &None, &None);
            for cond in &gen.conds { self.expr(cond); }
        }
        previous
    }
    fn method(&self, obj: &Expr, name: &str) -> Option<Builtin> {
        if self.receiver(obj).as_deref() == Some("tensor") {
            if let Some(b) = registry().function(name).filter(|b| b.tensor) { return Some(b.clone()); }
        }
        if self.receiver(obj).as_deref() == Some("python") { return None; }
        let choices = registry().methods(name)?;
        if let Some(receiver) = self.receiver(obj) { choices.iter().find(|b| b.receiver == receiver).cloned() }
        else {
            // Until F8 resolves the receiver, only facts shared by every overload are safe.
            let mut merged = choices.first()?.clone();
            for b in choices.iter().skip(1) {
                if b.purity != merged.purity { merged.purity = "unknown"; }
                for kw in b.keywords.iter() { if !merged.keywords.contains(kw) { merged.keywords.to_mut().push(*kw); } }
            }
            Some(merged)
        }
    }
    fn receiver(&self, e: &Expr) -> Option<String> {
        match &e.kind {
            ExprKind::Str { .. } | ExprKind::FStr { .. } => Some("str".into()),
            ExprKind::List(_) | ExprKind::Comp { kind: CompKind::List | CompKind::Gen, .. } => Some("list".into()),
            ExprKind::Tuple(_) => Some("tuple".into()), ExprKind::Dict(_) | ExprKind::DictComp { .. } => Some("dict".into()),
            ExprKind::Set(_) | ExprKind::Comp { kind: CompKind::Set, .. } => Some("set".into()),
            ExprKind::Name(n) => self.lookup(n).and_then(|id| self.result.bindings[id].receiver.clone()),
            // I1: values from `py_import`/`py_eval` and anything reached through them are Python
            // objects; no ptl method table applies (`np.add(a, b)` must not read as `set.add`).
            ExprKind::Attr { obj, .. } | ExprKind::Index { obj, .. } if self.receiver(obj).as_deref() == Some("python") => Some("python".into()),
            ExprKind::Call { func, .. } if matches!(qualified(func).as_deref(), Some("py_import" | "py_eval")) => Some("python".into()),
            ExprKind::Call { func, .. } if matches!(&func.kind, ExprKind::Attr { obj, .. } if self.receiver(obj).as_deref() == Some("python")) => Some("python".into()),
            ExprKind::Call { func, .. } => match qualified(func).as_deref() {
                Some("list" | "sorted" | "reversed" | "range" | "enumerate" | "zip") => Some("list".into()),
                Some("str" | "repr" | "input" | "read_all" | "read_file") => Some("str".into()),
                Some("dict") => Some("dict".into()), Some("set") => Some("set".into()), Some("tuple") => Some("tuple".into()),
                Some("tensor" | "zeros" | "ones" | "full" | "arange" | "linspace" | "randn" | "rand" | "eye" | "load_npy") => Some("tensor".into()),
                _ => None,
            },
            _ => None,
        }
    }
    fn signature(&self, e: &Expr) -> Option<Vec<(String, bool)>> {
        match &e.kind {
            ExprKind::Name(n) => self.lookup(n).and_then(|id| self.result.bindings[id].callable.clone()),
            ExprKind::Lambda { params, .. } => Some(params.iter().map(|p| (p.name.clone(), p.default.is_some())).collect()),
            ExprKind::Attr { obj, name, .. } => {
                if let ExprKind::Name(module) = &obj.kind {
                    let m = self.result.modules.get(module)?;
                    let id = m.resolution.scopes[0].names.get(name)?;
                    m.resolution.bindings[*id].callable.clone()
                } else { None }
            }
            _ => None,
        }
    }
    fn call(&mut self, whole: &Expr, func: &Expr, args: &[Expr], kwargs: &[Keyword]) {
        let builtin = self.builtin(func);
        let method = if builtin.is_none() {
            if let ExprKind::Attr { obj, name, .. } = &func.kind { self.method(obj, name) } else { None }
        } else { None };
        let mutation = method.as_ref().is_some_and(|b| b.purity == "mutates");
        let before = self.result.diags.len();
        if mutation {
            if let ExprKind::Attr { obj, .. } = &func.kind { self.write(obj, false); }
        } else if let ExprKind::Name(name) = &func.kind { self.name(name, func.pos, true); }
        else { self.expr(func); }
        if let ExprKind::Name(name) = &func.kind {
            if self.lookup(name).is_none() {
                if let Some(fix) = self.alias_fix(name, whole, func, args, kwargs) {
                    if let Some(d) = self.result.diags[before..].iter_mut().find(|d| d.code == "E105") {
                        d.fixes = vec![fix];
                    }
                }
            }
        }
        let mut mutate_arg = None;
        if builtin.as_ref().is_some_and(|b| b.purity == "mutates") {
            mutate_arg = args.first().or_else(|| kwargs.iter().find(|k| k.name.as_deref() == Some("x")).map(|k| &k.value));
        }
        // F9 owns capitalized dimension names in the axis slot of tensor operations.
        let axis_slot = builtin.or(method.as_ref()).and_then(|b| ptl_rt::builtins::tensors::signature(&b.name))
            .and_then(|s| s.params.iter().position(|p| *p == "axis"))
            .and_then(|i| if method.is_some() { i.checked_sub(1) } else { Some(i) });
        for (i, arg) in args.iter().enumerate() {
            if axis_slot == Some(i) && super::shapes::named_axis(arg) { continue; }
            if mutate_arg.is_some_and(|v| std::ptr::eq(v, arg)) { self.write(arg, false); }
            else { self.expr(arg); }
        }
        for kw in kwargs {
            if axis_slot.is_some() && kw.name.as_deref() == Some("axis") && super::shapes::named_axis(&kw.value) { continue; }
            if mutate_arg.is_some_and(|v| std::ptr::eq(v, &kw.value)) { self.write(&kw.value, false); }
            else { self.expr(&kw.value); }
        }
        if let Some(signature) = self.signature(func) {
            for kw in kwargs {
                if let Some(name) = &kw.name {
                    if let Some(i) = signature.iter().position(|(n, _)| n == name) {
                        if i < args.len() { self.result.diags.push(self.diag("E129", kw.pos, format!("argument `{name}` is supplied both positionally and by keyword"))); }
                    } else { self.keyword(name, kw.pos, signature.iter().map(|(n, _)| n.as_str())); }
                }
            }
        } else if let Some(b) = builtin.or(method.as_ref()) {
            // dict(**values) and str.format(**values) take any keyword.
            if b.name != "dict" && b.name != "format" {
                for kw in kwargs { if let Some(name) = &kw.name { if !b.keywords.iter().any(|k| *k == name.as_str()) && b.name != "rearrange" { self.keyword(name, kw.pos, b.keywords.iter().copied()); } } }
            }
        }
        // E128 and duplicate keyword names are parser-owned; F7 checks known signatures only.
    }
    fn text(&self, pos: Pos) -> &str {
        let offset = |line: u32, col: u32| {
            let start: usize = self.source.split_inclusive('\n').take(line.saturating_sub(1) as usize).map(str::len).sum();
            start + self.source[start..].char_indices().nth(col.saturating_sub(1) as usize).map(|(i, _)| i).unwrap_or(self.source.len() - start)
        };
        &self.source[offset(pos.line, pos.col)..offset(pos.end_line, pos.end_col)]
    }
    fn alias_fix(&self, name: &str, whole: &Expr, func: &Expr, args: &[Expr], kwargs: &[Keyword]) -> Option<Fix> {
        let (_, replacement) = ALIASES.iter().find(|(old, _)| *old == name)?;
        let mut fix = Fix::machine("E105.alias", format!("use `{replacement}`"));
        if replacement.starts_with('.') {
            let receiver = args.first()?;
            if !kwargs.is_empty() || args.iter().any(|e| matches!(e.kind, ExprKind::Starred(_))) { return None; }
            let (obj, method, rest) = if name == "join" {
                if args.len() != 2 { return None; }
                (self.text(args[1].pos), "join", vec![self.text(receiver.pos)])
            } else {
                (self.text(receiver.pos), replacement.trim_start_matches('.').trim_end_matches("()"), args[1..].iter().map(|e| self.text(e.pos)).collect())
            };
            fix = fix.edit(whole.pos.span(self.file), format!("({obj}).{method}({})", rest.join(", ")));
        } else if name == "contains" && args.len() == 2 && kwargs.is_empty() {
            fix = fix.edit(whole.pos.span(self.file), format!("({} in {})", self.text(args[1].pos), self.text(args[0].pos)));
        } else if name == "slice" && args.len() == 3 && kwargs.is_empty() {
            fix = fix.edit(whole.pos.span(self.file), format!("({})[{}:{}]", self.text(args[0].pos), self.text(args[1].pos), self.text(args[2].pos)));
        } else if name == "ask_num" && args.len() == 1 && kwargs.is_empty() {
            fix = fix.edit(whole.pos.span(self.file), format!("float(input({}))", self.text(args[0].pos)));
        } else if !replacement.contains(['(', '[', ' ']) {
            fix = fix.edit(func.pos.span(self.file), *replacement);
        } else { return None; }
        Some(fix)
    }
    fn keyword<'b>(&mut self, name: &str, pos: Pos, candidates: impl Iterator<Item = &'b str>) {
        let candidates: Vec<_> = candidates.collect();
        let mut d = self.diag("E127", pos, format!("unknown keyword argument `{name}`")).expected(candidates.join(", ")).found(name);
        if let Some(new) = suggest(name, candidates) {
            let at = Pos::new(pos.line, pos.col, pos.line, pos.col + name.chars().count() as u32).span(self.file);
            d = d.hint(format!("did you mean `{new}`?"))
                .fix(Fix::maybe("E127.rename", "use the declared keyword").edit(at, new));
        } else { d = d.hint("use a declared parameter name"); }
        self.result.diags.push(d);
    }
    fn unknown_member(&mut self, q: &str, pos: Pos) {
        let mut d = self.diag("E105", pos, format!("unknown builtin `{q}`"));
        if let Some(new) = suggest(q, registry().names()) {
            d = d.hint(format!("did you mean `{new}`?"));
            if let Some((_, member)) = new.rsplit_once('.') { d = d.fix(Fix::maybe("E105.member", "use the builtin member").edit(pos.span(self.file), member)); }
        }
        self.result.diags.push(d);
    }
    fn import_member(&mut self, module: &str, name: &str, pos: Pos) -> bool {
        let Some(m) = self.result.modules.get(module) else { return false; };
        let names = &m.resolution.scopes[0].names;
        if !names.contains_key(name) {
            let mut d = self.diag("E123", pos, format!("module `{module}` has no member `{name}`"));
            if let Some(new) = suggest(name, names.keys().map(String::as_str)) {
                d = d.hint(format!("did you mean `{new}`?"));
            }
            self.result.diags.push(d);
        }
        true
    }
    fn load_import(&mut self, name: &str, pos: Pos) {
        let mut path = Path::new(self.file).parent().unwrap_or(Path::new("")).join(format!("{name}.ptl"));
        if self.project.host_fs && !path.exists() {
            // W-PKG: no sibling file, so resolve through potato.lock (hash-verified).
            match crate::pkg::resolve_import(self.file, name) {
                Some(Ok(p)) => path = p,
                Some(Err(reason)) => { self.result.diags.push(self.diag("E130", pos, format!("cannot import `{name}`: {reason}"))); return; }
                None => {}
            }
        }
        match self.project.import(&path) {
            Ok(module) => { self.result.modules.insert(name.to_string(), module); }
            Err(reason) => self.result.diags.push(self.diag("E130", pos, format!("cannot import `{name}`: {reason}")).hint(format!("provide a valid sibling file `{name}.ptl`"))),
        }
    }
    fn pure(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Call { func, args, .. } => {
                // W-THREAD: `h.join()` waits for a thread (str.join always takes one argument).
                if args.is_empty() && matches!(&func.kind, ExprKind::Attr { name, .. } if name == "join") { return false; }
                if let Some(b) = self.builtin(func) {
                    // Runtime checks and potato easter eggs intentionally have effects.
                    if matches!(b.name, "assert_close" | "assert_grad_close" | "fails" | "potato" | "potato_fact" | "spud") { return false; }
                    return b.purity == "pure";
                }
                if let ExprKind::Attr { obj, name, .. } = &func.kind { return self.method(obj, name).is_some_and(|b| b.purity == "pure"); }
                false
            }
            ExprKind::Error => false,
            // Non-call expressions can contain effects (e.g. `f() + g()`); E124 concerns the
            // discarded outer result, which still deserves an error per §2.9.
            _ => true,
        }
    }
    fn builtin(&self, func: &Expr) -> Option<&'static Builtin> {
        match &func.kind {
            ExprKind::Name(name) => {
                if let Some(id) = self.lookup(name) {
                    registry().function(self.result.bindings[id].builtin_alias?)
                } else { registry().function(name) }
            }
            ExprKind::Attr { obj, name, .. } => {
                let ExprKind::Name(module) = &obj.kind else { return None; };
                if self.lookup(module).is_some() { return None; }
                registry().function(&format!("{module}.{name}"))
            }
            _ => None,
        }
    }
    fn warnings(&mut self) {
        for b in &self.result.bindings {
            if b.name.starts_with('_') || matches!(b.kind, BindingKind::Function | BindingKind::Record | BindingKind::Import) { continue; }
            if b.reads == 0 && !(b.copied && b.writes > 0) {
                let mut d = Diag::new("W500", format!("`{}` is never read", b.name)).at(b.pos.span(self.file)).hint("remove it or prefix its name with `_`");
                if let Some(sym) = &b.symbol { d = d.sym(sym); }
                if let Some(line) = self.lines.get(b.pos.line as usize - 1) { d = d.src(*line); }
                self.result.diags.push(d);
            }
            if b.kind == BindingKind::Var && b.writes == 0 {
                let at = Pos::new(b.declaration.line, b.declaration.col, b.declaration.line, b.declaration.col + 3).span(self.file);
                let mut d = Diag::new("W504", format!("`{}` is a var but is never assigned", b.name)).at(b.pos.span(self.file))
                    .fix(Fix::machine("W504.use-let", "use `let` for a binding that never changes").edit(at, "let"));
                if let Some(sym) = &b.symbol { d = d.sym(sym); }
                if let Some(line) = self.lines.get(b.pos.line as usize - 1) { d = d.src(*line); }
                self.result.diags.push(d);
            }
            if b.copied && b.writes > 0 && b.last_read <= b.mutation_event {
                let mut d = Diag::new("W505", format!("copy `{}` is changed but the changed value is never read", b.name)).at(b.last_mutation.unwrap().span(self.file))
                    .hint("assignment copies values; read or return the changed copy to use it");
                if let Some(sym) = &b.symbol { d = d.sym(sym); }
                if let Some(line) = self.lines.get(b.last_mutation.unwrap().line as usize - 1) { d = d.src(*line); }
                self.result.diags.push(d);
            }
        }
    }
}
fn mutable(kind: BindingKind) -> bool { matches!(kind, BindingKind::Var | BindingKind::MutableParam) }
fn type_receiver(ty: &Type) -> Option<String> {
    match &ty.kind {
        TypeKind::Name(n) | TypeKind::Apply { name: n, .. } => Some(n.clone()),
        TypeKind::Tensor { .. } => Some("tensor".into()),
        _ => None,
    }
}
fn qualified(e: &Expr) -> Option<String> {
    match &e.kind {
        ExprKind::Name(n) => Some(n.clone()),
        ExprKind::Attr { obj, name, .. } => Some(format!("{}.{name}", qualified(obj)?)),
        _ => None,
    }
}
fn is_module(name: &str) -> bool { matches!(name, "math" | "random" | "json" | "time") || batteries_module(name).is_some() }
/// B1 battery modules (`re`, `os`, ...); the returned name is the same, but `'static`.
fn batteries_module(name: &str) -> Option<&'static str> {
    ["csv", "re", "os", "glob", "sys", "requests", "subprocess", "datetime", "plot", "hashlib", "base64", "uuid", "logging", "shutil", "tempfile", "collections", "itertools", "statistics", "functools", "heapq", "bisect", "operator"].into_iter().find(|m| *m == name)
}
fn chain_root(e: &Expr) -> Option<&str> {
    match &e.kind { ExprKind::Name(n) => Some(n), ExprKind::Attr { obj, .. } => chain_root(obj), _ => None }
}
fn pure_receiver(e: &Expr) -> Option<&Expr> {
    match &e.kind {
        ExprKind::Call { func, args, .. } => {
            if let ExprKind::Attr { obj, .. } = &func.kind { Some(obj) }
            else if qualified(func).as_deref() == Some("sorted") { args.first() }
            else { None }
        }
        ExprKind::Binary { left, .. } => Some(left),
        _ => None,
    }
}
