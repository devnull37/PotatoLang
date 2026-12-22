//! F8: whole-program inference and static checking. Parameters are inferred from all call sites;
//! an incompatible call-site join becomes Any. Locals, returns and annotations remain checked.
use super::ast::*;
use super::fx::{FxHashMap, FxHashSet};
use super::hir::{accepts, join, BoundaryGuard, FunctionType, Hir, Ty};
use super::resolver::{self, BindingId, BindingKind, Resolution, ScopeId};
use super::signatures::{registry, GenericVars, Pattern, Signature};
use crate::error::diag::{sort_diags, App, Diag, Fix};
use std::collections::{HashMap, HashSet};
use std::path::Path;

/// Options controlling fast sandbox checking.
#[derive(Clone, Copy, Debug, Default)]
pub struct SandboxCheckOpts {
    /// Input is already canonical Yukon (e.g., emitted by `py_dialect`): skip `fmt::foreign`.
    pub canonical: bool,
    /// Python dialect semantics: truthy conditions, `int -> float` / `None -> Optional` widening,
    /// empty container `Any` fallback, strict `str + non-str` rejection, truthy `filter`.
    pub python: bool,
    /// If set, rewrite the last top-level expression statement (after this line) into
    /// `let __sandbox_result = <expr>` in the AST without reparsing.
    pub capture_after_line: Option<usize>,
    /// Skip warning-only passes (`W507`, resolver unused warnings).
    pub skip_warnings: bool,
}

#[derive(Debug, Clone)]
pub struct TypedProgram {
    pub hir: Hir,
    pub diags: Vec<Diag>,
}
impl TypedProgram {
    pub fn ok(&self) -> bool {
        self.diags.iter().all(|d| !d.is_error())
    }
}
pub fn check_typed_program(source: &str, file: &str) -> TypedProgram {
    check_typed_on_host(source, file, &mut |p| std::fs::read_to_string(p).map_err(|e| e.to_string()))
}
/// [`check_typed_with_loader`] for tools on the user's machine (the compiler, the editor): an
/// import without a sibling file also resolves through `potato.lock`, and `potato.toml` gives
/// the edition. Never use it for sandboxed programs: it reads the host's disk.
pub fn check_typed_on_host(
    source: &str,
    file: &str,
    loader: &mut dyn FnMut(&Path) -> Result<String, String>,
) -> TypedProgram {
    check_typed_impl(source, file, loader, true)
}
/// [`check_typed_with_loader`] without re-checking each machine fix (for front ends that
/// drop the fixes, like the Python dialect, which checks several rounds per program).
pub fn check_typed_unverified(
    source: &str,
    file: &str,
    loader: &mut dyn FnMut(&Path) -> Result<String, String>,
) -> TypedProgram {
    let checked = resolver::check_with_loader_unverified(source, file, loader);
    let mut diags = checked.diags;
    let has_extern = has_extern_fn(&checked.program);
    let (hir, mut types) = infer_program_owned(checked.program, checked.resolution, source, file, SandboxCheckOpts::default());
    diags.append(&mut types);
    if has_extern {
        diags.extend(crate::ffi::validate(&hir.program, file));
    }
    sort_diags(&mut diags);
    TypedProgram { hir, diags }
}
/// The sandbox's checker: [`check_typed_unverified`] without fix verification or warning-only
/// passes. Errors (and the typed HIR) are the same.
pub fn check_typed_fast(
    source: &str,
    file: &str,
    loader: &mut dyn FnMut(&Path) -> Result<String, String>,
) -> TypedProgram {
    check_typed_sandbox(
        source,
        file,
        SandboxCheckOpts {
            canonical: false,
            python: false,
            capture_after_line: None,
            skip_warnings: true,
        },
        loader,
    )
    .0
}
/// Fast sandbox check with optional canonical parse, Python mode, and AST-level result capture.
/// Moves `Program` and `Resolution` into `Hir` without deep-cloning.
pub fn check_typed_sandbox(
    source: &str,
    file: &str,
    opts: SandboxCheckOpts,
    loader: &mut dyn FnMut(&Path) -> Result<String, String>,
) -> (TypedProgram, bool) {
    let (checked, captured) = resolver::check_with_loader_sandbox(
        source,
        file,
        opts.canonical,
        opts.capture_after_line,
        loader,
    );
    let mut diags = checked.diags;
    let has_extern = has_extern_fn(&checked.program);
    let (hir, mut types) = infer_program_owned(checked.program, checked.resolution, source, file, opts);
    diags.append(&mut types);
    if has_extern {
        diags.extend(crate::ffi::validate(&hir.program, file));
    }
    sort_diags(&mut diags);
    (TypedProgram { hir, diags }, captured)
}
pub fn check_typed_with_loader(
    source: &str,
    file: &str,
    loader: &mut dyn FnMut(&Path) -> Result<String, String>,
) -> TypedProgram {
    check_typed_impl(source, file, loader, false)
}
fn check_typed_impl(source: &str, file: &str, loader: &mut dyn FnMut(&Path) -> Result<String, String>, host_fs: bool) -> TypedProgram {
    let checked = resolver::check_with_loader_impl(source, file, loader, true, host_fs);
    let mut diags = checked.diags;
    let has_extern = has_extern_fn(&checked.program);
    let (hir, mut types) = infer_program_owned(checked.program, checked.resolution, source, file, SandboxCheckOpts::default());
    diags.append(&mut types);
    if has_extern {
        diags.extend(crate::ffi::validate(&hir.program, file));
    }
    sort_diags(&mut diags);
    // Check fixes against the complete pipeline. No recursive fix verification is needed.
    let baseline = diags.clone();
    for d in &mut diags {
        d.fixes.retain(|f| {
            if f.app == App::Placeholder {
                return true;
            }
            let Ok(src) = f.apply(file, source) else {
                return false;
            };
            let c = resolver::check_with_loader_impl(&src, file, loader, false, host_fs);
            let (_, ts) = infer_program_owned(c.program, c.resolution, &src, file, SandboxCheckOpts { skip_warnings: true, ..Default::default() });
            let mut ds = c.diags;
            ds.extend(ts);
            if f.app == App::Maybe {
                return !ds.iter().any(|d| {
                    d.is_error()
                        && d.code.starts_with('E')
                        && !baseline.iter().any(|b| b.code == d.code)
                });
            }
            ds.iter().filter(|v| v.code == d.code).count()
                < baseline.iter().filter(|v| v.code == d.code).count()
                && ds.iter().filter(|v| v.is_error()).all(|v| {
                    ds.iter().filter(|x| x.code == v.code).count()
                        <= baseline.iter().filter(|x| x.code == v.code).count()
                })
        });
    }
    TypedProgram { hir, diags }
}
fn has_extern_fn(program: &Program) -> bool {
    program.body.iter().any(|s| crate::ffi::declared(s).is_some())
}
/// Type an already resolved AST. This API deliberately does not mutate the resolver's tables.
pub fn infer_program(
    program: &Program,
    resolution: &Resolution,
    source: &str,
    file: &str,
) -> (Hir, Vec<Diag>) {
    infer_program_owned(program.clone(), resolution.clone(), source, file, SandboxCheckOpts::default())
}
fn infer_program_owned(
    program: Program,
    resolution: Resolution,
    source: &str,
    file: &str,
    opts: SandboxCheckOpts,
) -> (Hir, Vec<Diag>) {
    // F5 whole-literal rewrites can map multiple f-string children onto the same source
    // range. If the strict source parses to the same syntax, retain its exact child spans
    // before producing HIR; expression/binding tables must address distinct nodes.
    if !opts.canonical && has_collapsed_fstring(&program.body) {
        let (strict, ds) = super::parser::parse_program_unverified(source, file);
        if !ds.iter().any(Diag::is_error) && strict.dump() == program.dump() {
            let mut resolved = resolver::resolve_program(&strict, source, file);
            resolved.modules = resolution.modules;
            let (types, expressions, expected, guards, diags, coercions) = {
                let checker = Checker::new(&strict, &resolved, source, file, opts);
                checker.run_tables()
            };
            return finish_hir(strict, resolved, source, file, types, expressions, expected, guards, diags, coercions);
        }
    }
    // Check borrows `program` and `resolution`, then moves them directly into `Hir` without cloning.
    let (types, expressions, expected, guards, diags, py_rewrites) = {
        let checker = Checker::new(&program, &resolution, source, file, opts);
        checker.run_tables()
    };
    finish_hir(program, resolution, source, file, types, expressions, expected, guards, diags, py_rewrites)
}
#[derive(Default)]
struct PyRewrites {
    truthy: FxHashMap<Pos, Ty>,
    dict_merges: FxHashSet<Pos>,
    dict_aug_merges: FxHashSet<Pos>,
    percent_formats: FxHashMap<Pos, bool>,
}
impl PyRewrites {
    fn is_empty(&self) -> bool {
        self.truthy.is_empty()
            && self.dict_merges.is_empty()
            && self.dict_aug_merges.is_empty()
            && self.percent_formats.is_empty()
    }
    fn clear(&mut self) {
        self.truthy.clear();
        self.dict_merges.clear();
        self.dict_aug_merges.clear();
        self.percent_formats.clear();
    }
}
#[derive(Debug, Clone)]
struct Function {
    params: Vec<BindingId>,
    names: Vec<String>,
    defaults: Vec<bool>,
    returns: Ty,
    binding: Option<BindingId>,
}
/// Undo-log flow-narrowing environment: avoids cloning `HashMap` on every branch/operator.
#[derive(Default)]
struct FlowEnv {
    map: FxHashMap<BindingId, Ty>,
    log: Vec<(BindingId, Option<Ty>)>,
}
impl FlowEnv {
    #[inline]
    fn get(&self, id: &BindingId) -> Option<&Ty> {
        self.map.get(id)
    }
    #[inline]
    fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    #[inline]
    fn clear(&mut self) {
        self.map.clear();
        self.log.clear();
    }
    #[inline]
    fn mark(&self) -> usize {
        self.log.len()
    }
    #[inline]
    fn insert(&mut self, id: BindingId, ty: Ty) {
        let prev = self.map.insert(id, ty);
        self.log.push((id, prev));
    }
    #[inline]
    fn remove(&mut self, id: &BindingId) {
        if let Some(prev) = self.map.remove(id) {
            self.log.push((*id, Some(prev)));
        }
    }
    #[inline]
    fn restore(&mut self, mark: usize) {
        while self.log.len() > mark {
            if let Some((id, prev)) = self.log.pop() {
                match prev {
                    Some(t) => {
                        self.map.insert(id, t);
                    }
                    None => {
                        self.map.remove(&id);
                    }
                }
            }
        }
    }
    #[inline]
    fn snapshot(&self) -> FxHashMap<BindingId, Ty> {
        self.map.clone()
    }
}
struct Checker<'a> {
    program: &'a Program,
    r: &'a Resolution,
    file: &'a str,
    lines: Vec<&'a str>,
    types: Vec<Ty>,
    annotations: Vec<Option<Ty>>,
    functions: FxHashMap<ScopeId, Function>,
    records: FxHashMap<String, Vec<(String, Ty, bool)>>,
    expressions: FxHashMap<Pos, Ty>,
    expected: FxHashMap<Pos, Ty>,
    guards: Vec<BoundaryGuard>,
    observations: FxHashMap<BindingId, Vec<(Pos, Ty)>>,
    empty: FxHashMap<BindingId, Pos>,
    growth_limits: FxHashSet<Pos>,
    py_rewrites: PyRewrites,
    flow: FlowEnv,
    scope: ScopeId,
    statement: Pos,
    diags: Vec<Diag>,
    report: bool,
    python: bool,
    skip_warnings: bool,
    widened: bool,
}
impl<'a> Checker<'a> {
    fn new(
        program: &'a Program,
        r: &'a Resolution,
        source: &'a str,
        file: &'a str,
        opts: SandboxCheckOpts,
    ) -> Self {
        let mut c = Self {
            program,
            r,
            file,
            lines: source.split('\n').collect(),
            types: vec![Ty::Unknown; r.bindings.len()],
            annotations: vec![None; r.bindings.len()],
            functions: FxHashMap::default(),
            records: FxHashMap::default(),
            expressions: FxHashMap::with_capacity_and_hasher(program.body.len() * 2, Default::default()),
            expected: FxHashMap::default(),
            guards: Vec::new(),
            observations: FxHashMap::default(),
            empty: FxHashMap::default(),
            growth_limits: FxHashSet::default(),
            py_rewrites: PyRewrites::default(),
            flow: FlowEnv::default(),
            scope: 0,
            statement: Pos::default(),
            diags: Vec::new(),
            report: false,
            python: opts.python,
            skip_warnings: opts.skip_warnings,
            widened: false,
        };
        for b in &r.bindings {
            if b.kind == BindingKind::Record {
                c.records.insert(b.name.clone(), Vec::new());
            }
        }
        for (id, b) in r.bindings.iter().enumerate() {
            if let Some(a) = &b.annotation {
                let t = c.annotation(a);
                c.annotations[id] = Some(t.clone());
                c.types[id] = t;
            }
        }
        for s in &program.body {
            match &s.kind {
                StmtKind::Record { name, fields, .. } => {
                    let fs = fields
                        .iter()
                        .map(|p| {
                            (
                                p.name.clone(),
                                p.annotation
                                    .as_ref()
                                    .map(|t| c.annotation(t))
                                    .unwrap_or(Ty::Any),
                                p.default.is_some(),
                            )
                        })
                        .collect();
                    c.records.insert(name.clone(), fs);
                }
                StmtKind::Fn {
                    params, returns, ..
                } => {
                    if let Some(&scope) = r.scope_at.get(&s.pos) {
                        let binding = r.bindings.iter().position(|b| {
                            b.declaration == s.pos && b.kind == BindingKind::Function
                        });
                        let ids = params
                            .iter()
                            .filter_map(|p| r.references.get(&p.name_pos).copied())
                            .collect();
                        let annotated_return = returns.as_ref().map(|t| c.annotation(t));
                        c.functions.insert(
                            scope,
                            Function {
                                params: ids,
                                names: params.iter().map(|p| p.name.clone()).collect(),
                                defaults: params.iter().map(|p| p.default.is_some()).collect(),
                                returns: annotated_return.clone().unwrap_or(Ty::Unknown),
                                binding,
                            },
                        );
                    }
                }
                _ => {}
            }
        }
        c
    }
    #[allow(clippy::type_complexity)]
    fn run_tables(
        mut self,
    ) -> (
        Vec<Ty>,
        HashMap<Pos, Ty>,
        HashMap<Pos, Ty>,
        Vec<BoundaryGuard>,
        Vec<Diag>,
        PyRewrites,
    ) {
        let mut converged = false;
        let mut reported = false;
        let single_pass_eligible = self.functions.is_empty()
            && !has_loops_or_lambdas(&self.program.body);
        if single_pass_eligible {
            self.report = true;
            self.widened = false;
            self.pass();
            if self.functions.is_empty() && self.empty.is_empty() && !self.widened {
                converged = true;
                reported = true;
            } else {
                // Fall back to full fixpoint convergence (e.g., empty container refined or variable widened).
                self.diags.clear();
                self.py_rewrites.clear();
                self.report = false;
            }
        }
        if !converged {
            let mut before = Vec::with_capacity(self.types.len());
            let mut results: FxHashMap<ScopeId, Ty> = FxHashMap::default();
            for iter in 0..128 {
                before.clear();
                before.extend(self.types.iter().cloned());
                results.clear();
                for (s, f) in &self.functions {
                    results.insert(*s, f.returns.clone());
                }
                // From iteration 1 onward, speculatively report during the convergence check pass:
                // if nothing changes, we already have exact diagnostics & rewrites and skip an
                // entire redundant AST walk!
                let spec_report = iter >= 1;
                self.report = spec_report;
                if spec_report {
                    self.diags.clear();
                    self.py_rewrites.clear();
                }
                self.pass();
                self.update_parameters();
                self.refresh_functions();
                if before == self.types
                    && self
                        .functions
                        .iter()
                        .all(|(s, f)| results.get(s) == Some(&f.returns))
                {
                    converged = true;
                    reported = spec_report;
                    break;
                }
            }
            if !reported {
                self.report = true;
                self.diags.clear();
                self.py_rewrites.clear();
                self.pass();
            }
        }
        if !converged {
            self.diags.push(
                self.diag(
                    "I703",
                    Pos::new(1, 1, 1, 1),
                    "type inference exceeded 128 rounds",
                )
                .hint("add parameter and return annotations to recursive functions"),
            );
        }
        if !self.python {
            for (id, pos) in &self.empty {
                if self.types[*id].has_unknown() && self.annotations[*id].is_none() {
                    let b = &self.r.bindings[*id];
                    let text = match self.types[*id] {
                        Ty::Dict(..) => "dict[str, Any]",
                        Ty::Set(_) => "set[Any]",
                        _ => "list[Any]",
                    };
                    let mut d = self
                        .diag(
                            "T307",
                            *pos,
                            "cannot infer the element type of this empty literal",
                        )
                        .hint("add an annotation or insert a typed element")
                        .expected("an element type")
                        .found(self.types[*id].to_string());
                    d.sym = b.symbol.clone();
                    d = d.fix(
                        Fix::machine("T307.annotate", "annotate the empty container")
                            .edit(b.pos.end().span(self.file), format!(": {text}")),
                    );
                    self.diags.push(d);
                }
            }
        }
        if !self.skip_warnings {
            for (id, obs) in &self.observations {
                if self.annotations[*id].is_none() && self.types[*id] == Ty::Any {
                    let b = &self.r.bindings[*id];
                    let mut d = self
                        .diag(
                            "W507",
                            b.pos,
                            format!(
                                "parameter `{}` is inferred as Any from incompatible call sites",
                                b.name
                            ),
                        )
                        .hint("add an annotation or use consistent argument types")
                        .found("Any");
                    d.sym = b.symbol.clone();
                    let mut seen = FxHashSet::default();
                    for (p, t) in obs {
                        if seen.insert(*p) {
                            d = d.related(p.span(self.file), format!("argument has type {t}"));
                        }
                    }
                    d = d.fix(
                        Fix::maybe("W507.annotate", "make the dynamic boundary explicit")
                            .edit(b.pos.end().span(self.file), ": Any"),
                    );
                    self.diags.push(d);
                }
            }
        }
        for pos in &self.growth_limits {
            self.diags.push(
                self.diag(
                    "I703",
                    *pos,
                    "recursive inference produced an expanding type",
                )
                .hint("add a return annotation to this recursive function"),
            );
        }
        sort_diags(&mut self.diags);
        self.diags.dedup_by(|a, b| a.code == b.code && a.at == b.at);
        let bindings = self.types.iter().map(Ty::finish).collect();
        let expressions = self
            .expressions
            .into_iter()
            .map(|(p, t)| (p, t.finish()))
            .collect();
        let expected = self
            .expected
            .into_iter()
            .map(|(p, t)| (p, t.finish()))
            .collect();
        let mut rewrites = self.py_rewrites;
        rewrites.truthy = rewrites
            .truthy
            .into_iter()
            .map(|(p, t)| (p, t.finish()))
            .collect();
        (bindings, expressions, expected, self.guards, self.diags, rewrites)
    }
    fn pass(&mut self) {
        self.scope = 0;
        self.flow.clear();
        self.observations.clear();
        self.expressions.clear();
        self.expected.clear();
        self.guards.clear();
        self.empty.clear();
        self.refresh_functions();
        self.block(&self.program.body);
    }
    fn refresh_functions(&mut self) {
        for (scope, f) in &self.functions {
            if let Some(id) = f.binding {
                self.types[id] = Ty::Function(Box::new(FunctionType {
                    params: f.params.iter().map(|id| self.types[*id].clone()).collect(),
                    returns: f.returns.clone(),
                    names: f.names.clone(),
                    defaults: f.defaults.clone(),
                    origin: Some(*scope),
                }));
            }
        }
        for (id, b) in self.r.bindings.iter().enumerate() {
            if b.kind == BindingKind::Record {
                self.types[id] = Ty::Type;
            }
            if b.kind == BindingKind::Import {
                self.types[id] = Ty::Module(b.name.clone());
            }
        }
    }
    fn update_parameters(&mut self) {
        for f in self.functions.values() {
            for id in &f.params {
                if self.annotations[*id].is_some() {
                    continue;
                }
                if let Some(obs) = self.observations.get(id) {
                    let t = obs
                        .iter()
                        .map(|(_, t)| t)
                        .fold(Ty::Unknown, |a, b| parameter_join(&a, b));
                    if t != Ty::Unknown {
                        self.types[*id] = t;
                    }
                }
            }
        }
    }
    fn diag(&self, code: &str, pos: Pos, msg: impl Into<String>) -> Diag {
        let mut d = Diag::new(code, msg).at(pos.span(self.file));
        if let Some(src) = self.lines.get(pos.line.saturating_sub(1) as usize) {
            d = d.src(*src);
        }
        if let Some(sym) = self
            .r
            .scopes
            .get(self.scope)
            .and_then(|s| s.symbol.as_ref())
        {
            d = d.sym(sym);
        }
        d
    }
    fn error(&mut self, code: &str, pos: Pos, msg: impl Into<String>, expected: &Ty, found: &Ty) {
        if self.report {
            self.diags.push(
                self.diag(code, pos, msg)
                    .expected(expected.to_string())
                    .found(found.to_string()),
            );
        }
    }
    fn annotation(&mut self, t: &Type) -> Ty {
        match &t.kind {
            TypeKind::Name(n) => match n.as_str() {
                "int" => Ty::Int,
                "float" => Ty::Float,
                "bool" => Ty::Bool,
                "str" => Ty::Str,
                "None" => Ty::None,
                "Any" => Ty::Any,
                "list" => Ty::list(Ty::Any),
                "dict" => Ty::Dict(Box::new(Ty::Any), Box::new(Ty::Any)),
                "set" => Ty::Set(Box::new(Ty::Any)),
                "tuple" => Ty::TupleOf(Box::new(Ty::Any)),
                "tensor" => Ty::Tensor {
                    dtype: None,
                    shape: None,
                },
                _ if self.records.contains_key(n) => Ty::Record(n.clone()),
                _ => {
                    self.error(
                        "T300",
                        t.pos,
                        format!("unknown type `{n}`"),
                        &Ty::Type,
                        &Ty::Any,
                    );
                    Ty::Any
                }
            },
            TypeKind::None => Ty::None,
            TypeKind::Apply { name, args } => {
                let ts: Vec<_> = args.iter().map(|t| self.annotation(t)).collect();
                match (name.as_str(), ts.as_slice()) {
                    ("list", [t]) => Ty::list(t.clone()),
                    ("set", [t]) => Ty::Set(Box::new(t.clone())),
                    ("dict", [k, v]) => Ty::Dict(Box::new(k.clone()), Box::new(v.clone())),
                    ("tuple", _) => Ty::Tuple(ts),
                    _ => {
                        self.error(
                            "T300",
                            t.pos,
                            format!("invalid type arguments for `{name}`"),
                            &Ty::Type,
                            &Ty::Any,
                        );
                        Ty::Any
                    }
                }
            }
            TypeKind::Union(ts) => {
                let ts: Vec<_> = ts.iter().map(|t| self.annotation(t)).collect();
                if ts.len() == 2 && ts.contains(&Ty::None) {
                    Ty::optional(ts.into_iter().find(|t| *t != Ty::None).unwrap_or(Ty::None))
                } else {
                    self.error(
                        "T305",
                        t.pos,
                        "only T | None unions are allowed",
                        &Ty::optional(Ty::Any),
                        &Ty::Any,
                    );
                    Ty::Any
                }
            }
            TypeKind::Fn { params, returns } => Ty::Function(Box::new(FunctionType {
                params: params.iter().map(|t| self.annotation(t)).collect(),
                returns: self.annotation(returns),
                names: (0..params.len()).map(|i| format!("arg{i}")).collect(),
                defaults: vec![false; params.len()],
                origin: None,
            })),
            TypeKind::Tensor { dtype, shape } => Ty::Tensor {
                dtype: dtype.as_ref().map(|t| match &t.kind {
                    TypeKind::Name(n) => n.clone(),
                    _ => "_".into(),
                }),
                shape: shape.clone(),
            },
        }
    }
    fn id(&self, p: Pos) -> Option<BindingId> {
        self.r.references.get(&p).copied()
    }
    fn name_type(&self, p: Pos) -> Ty {
        self.id(p)
            .map(|id| self.flow.get(&id).unwrap_or(&self.types[id]).clone())
            .unwrap_or(Ty::Any)
    }
    fn check_expected(&mut self, e: &Expr, expected: &Ty, found: &Ty, code: &str) {
        self.expected.insert(e.pos, expected.clone());
        if matches!(found, Ty::Optional(_))
            && !matches!(expected, Ty::Optional(_) | Ty::Any | Ty::Unknown | Ty::None)
        {
            self.require_value(e, found);
            return;
        }
        if !accepts(expected, found) {
            self.error(
                code,
                e.pos,
                format!("expected {expected}, found {found}"),
                expected,
                found,
            );
        } else {
            self.refine(e, expected);
            if *found == Ty::Any && expected.is_concrete() {
                self.guards.push(BoundaryGuard {
                    at: e.pos,
                    binding: self.id(e.pos),
                    expected: expected.clone(),
                });
            }
        }
    }
    fn refine(&mut self, e: &Expr, t: &Ty) {
        if let Some(current) = self.expressions.get(&e.pos).cloned() {
            self.expressions.insert(e.pos, fill(&current, t));
        }
        if let Some(id) = self.id(e.pos) {
            if self.annotations[id].is_none() && self.types[id].has_unknown() {
                self.types[id] = fill(&self.types[id], t);
            }
        }
        if let ExprKind::Index { obj, index } = &e.kind {
            let ot = self
                .id(obj.pos)
                .map(|id| self.types[id].clone())
                .or_else(|| self.expressions.get(&obj.pos).cloned())
                .unwrap_or(Ty::Any);
            match ot {
                Ty::Dict(k, v) => self.refine(obj, &Ty::Dict(k, Box::new(fill(&v, t)))),
                Ty::List(elt) => self.refine(
                    obj,
                    &Ty::list(if matches!(index.kind, ExprKind::Slice { .. }) {
                        fill(&elt, &t.element().unwrap_or(Ty::Any))
                    } else {
                        fill(&elt, t)
                    }),
                ),
                _ => {}
            }
        }
        match (&e.kind, t) {
            (ExprKind::List(xs), Ty::List(t)) | (ExprKind::Set(xs), Ty::Set(t)) => {
                for x in xs {
                    self.refine(x, t);
                }
            }
            (ExprKind::Dict(xs), Ty::Dict(k, v)) => {
                for x in xs {
                    if let DictItem::Pair(a, b) = x {
                        self.refine(a, k);
                        self.refine(b, v);
                    }
                }
            }
            (ExprKind::Tuple(xs), Ty::Tuple(ts)) => {
                for (x, t) in xs.iter().zip(ts) {
                    self.refine(x, t);
                }
            }
            _ => {}
        }
    }
    fn require_value(&mut self, e: &Expr, t: &Ty) -> Ty {
        match t {
            Ty::Optional(inner) => {
                if self.report {
                    let mut d = self
                        .diag(
                            "T301",
                            e.pos,
                            "this value may be None; narrow it before use",
                        )
                        .expected(inner.to_string())
                        .found(t.to_string())
                        .hint("check `is None` before using the value");
                    if let ExprKind::Name(n) = &e.kind {
                        let line = self.statement.line;
                        let indent = self
                            .lines
                            .get(line.saturating_sub(1) as usize)
                            .map(|s| s.chars().take_while(|c| *c == ' ').count())
                            .unwrap_or(0);
                        let sp = " ".repeat(indent);
                        let guard =
                            format!("{sp}if {n} is None\n{sp}    fail(\"{n} is None\")\n{sp}end\n");
                        d = d.fix(
                            Fix::machine("T301.guard", "guard the optional value")
                                .edit(Pos::new(line, 1, line, 1).span(self.file), guard),
                        );
                    }
                    self.diags.push(d);
                }
                (**inner).clone()
            }
            _ => t.clone(),
        }
    }
    fn condition(&mut self, e: &Expr) {
        let t = self.expr(e);
        if self.python {
            if !matches!(t, Ty::Bool | Ty::Unknown) && self.report {
                self.py_rewrites.truthy.insert(e.pos, t);
            }
            return;
        }
        let t = self.require_value(e, &t);
        if !matches!(t, Ty::Bool | Ty::Any | Ty::Unknown) && self.report {
            let mut d = self
                .diag(
                    "T308",
                    e.pos,
                    "condition must be bool; Yukon has no truthiness",
                )
                .expected("bool")
                .found(t.to_string());
            if let Some(text) = self.source_text(e.pos) {
                let replacement = if matches!(
                    t,
                    Ty::List(_)
                        | Ty::Set(_)
                        | Ty::Dict(..)
                        | Ty::Tuple(_)
                        | Ty::TupleOf(_)
                        | Ty::Str
                ) {
                    format!("len({text}) > 0")
                } else if matches!(t, Ty::Int | Ty::Float) {
                    format!("{text} != 0")
                } else {
                    format!("{text} is not None")
                };
                d = d.fix(
                    Fix::machine("T308.bool", "write an explicit condition")
                        .edit(e.pos.span(self.file), replacement),
                );
            }
            self.diags.push(d);
        }
    }
    fn source_text(&self, p: Pos) -> Option<String> {
        if p.line != p.end_line {
            return None;
        }
        Some(
            self.lines
                .get(p.line.checked_sub(1)? as usize)?
                .chars()
                .skip(p.col.checked_sub(1)? as usize)
                .take((p.end_col - p.col) as usize)
                .collect(),
        )
    }
    fn narrow(&mut self, e: &Expr, yes: bool) {
        match &e.kind {
            ExprKind::Compare { first, ops, rest }
                if ops.len() == 1
                    && matches!(rest[0].kind, ExprKind::None)
                    && matches!(ops[0], CmpOp::Is | CmpOp::IsNot) =>
            {
                if let Some(id) = self.id(first.pos) {
                    let t = self.flow.get(&id).unwrap_or(&self.types[id]).clone();
                    if let Ty::Optional(t) = t {
                        self.flow.insert(
                            id,
                            if yes == (ops[0] == CmpOp::Is) {
                                Ty::None
                            } else {
                                *t
                            },
                        );
                    }
                }
            }
            ExprKind::Call { func, args, .. }
                if matches!(&func.kind,ExprKind::Name(n) if n=="isinstance")
                    && args.len() == 2
                    && yes =>
            {
                if let (Some(id), ExprKind::Name(n)) = (self.id(args[0].pos), &args[1].kind) {
                    let t = match n.as_str() {
                        "int" => Ty::Int,
                        "float" => Ty::Float,
                        "str" => Ty::Str,
                        "bool" => Ty::Bool,
                        "list" => Ty::list(Ty::Any),
                        "dict" => Ty::Dict(Box::new(Ty::Any), Box::new(Ty::Any)),
                        _ => Ty::Any,
                    };
                    self.flow.insert(id, t);
                }
            }
            ExprKind::Unary {
                op: UnaryOp::Not,
                operand,
            } => self.narrow(operand, !yes),
            ExprKind::BoolOp { op, values }
                if (*op == BoolOp::And && yes) || (*op == BoolOp::Or && !yes) =>
            {
                for v in values {
                    self.narrow(v, yes);
                }
            }
            ExprKind::Name(_) if self.python && yes => {
                if let Some(id) = self.id(e.pos) {
                    let t = self.flow.get(&id).unwrap_or(&self.types[id]).clone();
                    if let Ty::Optional(inner) = t {
                        self.flow.insert(id, *inner);
                    }
                }
            }
            _ => {}
        }
    }
    fn block(&mut self, body: &[Stmt]) -> (Vec<(Pos, Ty)>, bool) {
        let mut rs = Vec::new();
        let mut stopped = false;
        for s in body {
            self.statement = s.pos;
            if stopped {
                let was_report = self.report;
                self.report = false;
                let _ = self.stmt(s);
                self.report = was_report;
                continue;
            }
            let (mut returns, stop) = self.stmt(s);
            rs.append(&mut returns);
            stopped = stop;
        }
        (rs, stopped)
    }
    fn stmt(&mut self, s: &Stmt) -> (Vec<(Pos, Ty)>, bool) {
        match &s.kind {
            StmtKind::Bind {
                target,
                annotation,
                value,
                ..
            } => {
                let t = self.expr(value);
                let t = if let Some(a) = annotation {
                    let expected = self.annotation(a);
                    self.check_expected(value, &expected, &t, "T300");
                    expected
                } else {
                    t
                };
                self.bind_target(target, &t);
                if let Target::Name(_, p) = target {
                    if let Some(id) = self.id(*p) {
                        let inferred = self.types[id].clone();
                        self.refine(value, &inferred);
                    }
                }
                if let Target::Name(_, p) = target {
                    if let Some(id) = self.id(*p) {
                        if is_empty(value) {
                            self.empty.insert(id, value.pos);
                        }
                    }
                }
            }
            StmtKind::Assign { target, value } => {
                let t = self.expr(value);
                self.assign(target, &t, value);
            }
            StmtKind::AugAssign { target, op, value } => {
                let a = self.expr(target);
                let b = self.expr(value);
                if self.python && *op == BinOp::BitOr {
                    if let (Ty::Dict(k1, v1), Ty::Dict(k2, v2)) = (&a, &b) {
                        let t = Ty::Dict(Box::new(join(k1, k2)), Box::new(join(v1, v2)));
                        self.assign(target, &t, value);
                        if self.report {
                            self.py_rewrites.dict_aug_merges.insert(s.pos);
                        }
                        return (Vec::new(), false);
                    }
                }
                let t = self.binary(*op, target, &a, value, &b, s.pos);
                self.assign(target, &t, value);
            }
            StmtKind::Del(e) => {
                self.expr(e);
            }
            StmtKind::Assert { cond, message } => {
                self.condition(cond);
                self.narrow(cond, true);
                if let Some(m) = message {
                    self.expr(m);
                }
            }
            StmtKind::Fail(e) => {
                let t = self.expr(e);
                self.check_expected(e, &Ty::Str, &t, "T303");
                return (Vec::new(), true);
            }
            StmtKind::Expr(e) => {
                self.expr(e);
                if let ExprKind::Call { func, .. } = &e.kind {
                    if self
                        .r
                        .builtins
                        .get(&func.pos)
                        .is_some_and(|n| matches!(*n, "fail" | "exit"))
                    {
                        return (Vec::new(), true);
                    }
                }
            }
            StmtKind::Return(e) => {
                return (
                    vec![(s.pos, e.as_ref().map(|e| self.expr(e)).unwrap_or(Ty::None))],
                    true,
                )
            }
            StmtKind::If { arms, otherwise } => {
                let base_mark = self.flow.mark();
                let mut live: Vec<FxHashMap<BindingId, Ty>> = Vec::new();
                let mut returns = Vec::new();
                for arm in arms {
                    self.statement = arm.pos;
                    self.condition(&arm.cond);
                    let arm_mark = self.flow.mark();
                    self.narrow(&arm.cond, true);
                    let (mut rs, stop) = self.block(&arm.body);
                    returns.append(&mut rs);
                    if !stop {
                        live.push(if self.flow.is_empty() {
                            FxHashMap::default()
                        } else {
                            self.flow.snapshot()
                        });
                    }
                    self.flow.restore(arm_mark);
                    self.narrow(&arm.cond, false);
                }
                if let Some(b) = otherwise {
                    let (mut rs, stop) = self.block(b);
                    returns.append(&mut rs);
                    if !stop {
                        live.push(if self.flow.is_empty() {
                            FxHashMap::default()
                        } else {
                            self.flow.snapshot()
                        });
                    }
                } else {
                    live.push(if self.flow.is_empty() {
                        FxHashMap::default()
                    } else {
                        self.flow.snapshot()
                    });
                }
                let stopped = live.is_empty();
                self.flow.restore(base_mark);
                if let Some(first) = live.first() {
                    if !self.flow.is_empty() {
                        let keys: Vec<BindingId> = self.flow.map.keys().copied().collect();
                        for id in keys {
                            if !first.contains_key(&id) {
                                self.flow.remove(&id);
                            }
                        }
                    }
                    for (id, t) in first {
                        if live.iter().all(|f| f.get(id) == Some(t)) {
                            if self.flow.get(id) != Some(t) {
                                self.flow.insert(*id, t.clone());
                            }
                        } else {
                            self.flow.remove(id);
                        }
                    }
                }
                return (returns, stopped);
            }
            StmtKind::While { cond, body } => {
                self.condition(cond);
                let mark = self.flow.mark();
                self.narrow(cond, true);
                let (rs, _) = self.block(body);
                self.flow.restore(mark);
                return (
                    rs,
                    matches!(cond.kind, ExprKind::Bool(true)) && !has_break(body),
                );
            }
            StmtKind::For { target, iter, body } => {
                let t = self.expr(iter);
                let t = self.require_value(iter, &t);
                let elt = t.element().unwrap_or_else(|| {
                    self.error(
                        "T300",
                        iter.pos,
                        "for needs an iterable",
                        &Ty::list(Ty::Any),
                        &t,
                    );
                    Ty::Any
                });
                self.bind_target(target, &elt);
                let mark = self.flow.mark();
                let (rs, _) = self.block(body);
                self.flow.restore(mark);
                return (rs, false);
            }
            StmtKind::Fn {
                params,
                returns,
                body,
                ..
            } => {
                let Some(&scope) = self.r.scope_at.get(&s.pos) else {
                    return (Vec::new(), false);
                };
                for p in params {
                    if let Some(a) = &p.annotation {
                        self.annotation(a);
                    }
                    if let Some(d) = &p.default {
                        let t = self.expr(d);
                        if let Some(id) = self.id(p.name_pos) {
                            if let Some(a) = self.annotations[id].clone() {
                                self.check_expected(d, &a, &t, "T300");
                            } else {
                                self.observe(id, d.pos, &t);
                            }
                        }
                    }
                }
                let old = self.scope;
                let flow = std::mem::take(&mut self.flow);
                self.scope = scope;
                let (mut rs, stop) = self.block(body);
                if !stop {
                    rs.push((s.pos.end(), Ty::None));
                }
                let annotation = returns.as_ref().map(|t| self.annotation(t));
                let mut result = Ty::Unknown;
                for (p, t) in rs {
                    if let Some(a) = &annotation {
                        if !accepts(a, &t) {
                            self.error(
                                if matches!(t, Ty::Optional(_)) {
                                    "T301"
                                } else {
                                    "T300"
                                },
                                p,
                                format!("return expected {a}, found {t}"),
                                a,
                                &t,
                            );
                        }
                        if t == Ty::Any && a.is_concrete() {
                            self.guards.push(BoundaryGuard {
                                at: p,
                                binding: None,
                                expected: a.clone(),
                            });
                        }
                    }
                    let next = join(&result, &t);
                    if next == Ty::Any
                        && !matches!(result, Ty::Any | Ty::Unknown)
                        && !matches!(t, Ty::Any | Ty::Unknown)
                    {
                        self.error(
                            "T304",
                            p,
                            format!("return types {result} and {t} cannot be joined"),
                            &result,
                            &t,
                        );
                    }
                    result = next;
                }
                if let Some(f) = self.functions.get_mut(&scope) {
                    f.returns = annotation.unwrap_or(result);
                }
                self.scope = old;
                self.flow = flow;
            }
            StmtKind::Test { body, .. } => {
                let old = self.scope;
                let flow = std::mem::take(&mut self.flow);
                self.scope = self.r.scope_at.get(&s.pos).copied().unwrap_or(old);
                self.block(body);
                self.scope = old;
                self.flow = flow;
            }
            StmtKind::Record { fields, .. } => {
                for f in fields {
                    let t = f
                        .annotation
                        .as_ref()
                        .map(|t| self.annotation(t))
                        .unwrap_or(Ty::Any);
                    if let Some(e) = &f.default {
                        let v = self.expr(e);
                        self.check_expected(e, &t, &v, "T300");
                    }
                }
            }
            StmtKind::Break | StmtKind::Continue => return (Vec::new(), true),
            _ => {}
        }
        (Vec::new(), false)
    }
    fn bind_target(&mut self, target: &Target, t: &Ty) {
        match target {
            Target::Name(_, p) => {
                if let Some(id) = self.id(*p) {
                    let t = self.annotations[id].clone().unwrap_or_else(|| {
                        let cur = &self.types[id];
                        if self.python && !matches!(cur, Ty::Unknown) {
                            if *t == Ty::Int && *cur == Ty::Float {
                                return Ty::Float;
                            }
                            if *t == Ty::None && matches!(cur, Ty::Optional(_)) {
                                return cur.clone();
                            }
                            if matches!(cur, Ty::Optional(inner) if **inner == *t || (**inner == Ty::Float && *t == Ty::Int))
                            {
                                return cur.clone();
                            }
                        }
                        fill(t, cur)
                    });
                    self.types[id] = t;
                    self.flow.remove(&id);
                }
            }
            Target::Tuple(xs, p) => {
                let ts = match t {
                    Ty::Tuple(ts) => {
                        if ts.len() != xs.len() {
                            self.error(
                                "T300",
                                *p,
                                "destructuring length mismatch",
                                &Ty::Tuple(vec![Ty::Any; xs.len()]),
                                t,
                            );
                        }
                        ts.clone()
                    }
                    _ => vec![t.element().unwrap_or(Ty::Any); xs.len()],
                };
                for (x, t) in xs.iter().zip(ts) {
                    self.bind_target(x, &t);
                }
            }
        }
    }
    fn assign(&mut self, target: &Expr, t: &Ty, value: &Expr) {
        match &target.kind {
            ExprKind::Name(_) => {
                if let Some(id) = self.id(target.pos) {
                    let old = self.types[id].clone();
                    let mut widened = None;
                    if self.python && self.annotations[id].is_none() {
                        if old == Ty::Int && *t == Ty::Float {
                            widened = Some(Ty::Float);
                        } else if old == Ty::None && !matches!(t, Ty::None | Ty::Unknown) {
                            widened = Some(Ty::optional(t.clone()));
                        } else if *t == Ty::None
                            && !matches!(old, Ty::None | Ty::Optional(_) | Ty::Any | Ty::Unknown)
                        {
                            widened = Some(Ty::optional(old.clone()));
                        } else if matches!(&old, Ty::Optional(inner) if **inner == Ty::Int)
                            && *t == Ty::Float
                        {
                            widened = Some(Ty::optional(Ty::Float));
                        }
                    }
                    if let Some(w) = widened {
                        self.types[id] = w.clone();
                        self.widened = true;
                        if matches!(
                            self.r.bindings[id].kind,
                            BindingKind::Param | BindingKind::MutableParam
                        ) {
                            self.observe(id, value.pos, &w);
                        }
                    } else {
                        self.check_expected(value, &old, t, "T300");
                        if old.has_unknown() {
                            let filled = fill(&old, t);
                            if filled != old {
                                self.types[id] = if self.python && filled.has_unknown() && filled.complexity() > 8 {
                                    match &old {
                                        Ty::List(_) => Ty::list(Ty::Any),
                                        Ty::Dict(..) => Ty::Dict(Box::new(Ty::Any), Box::new(Ty::Any)),
                                        Ty::Set(_) => Ty::Set(Box::new(Ty::Any)),
                                        _ => Ty::Any,
                                    }
                                } else {
                                    filled
                                };
                                self.widened = true;
                            }
                        }
                    }
                    if matches!(&self.types[id], Ty::Optional(_))
                        && !matches!(t, Ty::None | Ty::Optional(_) | Ty::Unknown)
                    {
                        let narrowed = match &self.types[id] {
                            Ty::Optional(inner) => fill(inner, t),
                            _ => t.clone(),
                        };
                        self.flow.insert(id, narrowed);
                    } else {
                        self.flow.remove(&id);
                    }
                }
            }
            ExprKind::Tuple(xs) | ExprKind::List(xs) => {
                let ts = match t {
                    Ty::Tuple(ts) => ts.clone(),
                    _ => vec![t.element().unwrap_or(Ty::Any); xs.len()],
                };
                if ts.len() != xs.len() {
                    self.error(
                        "T300",
                        target.pos,
                        "destructuring length mismatch",
                        &Ty::Tuple(vec![Ty::Any; xs.len()]),
                        t,
                    );
                }
                for (x, t) in xs.iter().zip(ts) {
                    self.assign(x, &t, value);
                }
            }
            ExprKind::Attr {
                obj,
                name,
                name_pos,
            } => {
                let ot = self.expr(obj);
                let ot = self.require_value(obj, &ot);
                let expected = self.field(&ot, name, *name_pos);
                self.check_expected(value, &expected, t, "T300");
            }
            ExprKind::Index { obj, index } => {
                let ot = self.expr(obj);
                let ot = self.require_value(obj, &ot);
                self.expr(index);
                match &ot {
                    Ty::Str => {
                        if self.report {
                            let mut d = self
                                .diag(
                                    "T309",
                                    target.pos,
                                    "str is immutable; build a new string instead",
                                )
                                .expected("a mutable container")
                                .found("str");
                            if let (Some(s), Some(i), Some(v)) = (
                                self.source_text(obj.pos),
                                self.source_text(index.pos),
                                self.source_text(value.pos),
                            ) {
                                if matches!(index.kind,ExprKind::Int(n) if n>=0) {
                                    d = d.fix(
                                        Fix::maybe("T309.rebuild", "rebuild the string").edit(
                                            self.statement.span(self.file),
                                            format!("{s} = {s}[:{i}] + {v} + {s}[{i}+1:]"),
                                        ),
                                    );
                                }
                            }
                            self.diags.push(d);
                        }
                    }
                    Ty::Dict(k, v) => {
                        let key = self.expressions.get(&index.pos).cloned().unwrap_or(Ty::Any);
                        self.hashable(index, &key);
                        self.check_expected(index, k, &key, "T300");
                        self.check_expected(value, v, t, "T300");
                        self.refine(
                            obj,
                            &Ty::Dict(Box::new(fill(k, &key)), Box::new(fill(v, t))),
                        );
                    }
                    Ty::List(elt) => {
                        let expected = if matches!(index.kind, ExprKind::Slice { .. }) {
                            Ty::list((**elt).clone())
                        } else {
                            (**elt).clone()
                        };
                        self.check_expected(value, &expected, t, "T300");
                        self.refine(
                            obj,
                            &Ty::list(if matches!(index.kind, ExprKind::Slice { .. }) {
                                fill(elt, &t.element().unwrap_or(Ty::Any))
                            } else {
                                fill(elt, t)
                            }),
                        );
                    }
                    Ty::Tuple(_) | Ty::TupleOf(_) => self.error(
                        "T300",
                        target.pos,
                        "tuple is immutable",
                        &Ty::list(Ty::Any),
                        &ot,
                    ),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    fn expr(&mut self, e: &Expr) -> Ty {
        let t = match &e.kind {
            ExprKind::Int(_) => Ty::Int,
            ExprKind::Float(_) => Ty::Float,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Str { .. } => Ty::Str,
            ExprKind::None => Ty::None,
            ExprKind::Name(n) => {
                if n == "inf" {
                    Ty::Float
                } else if let Some(b) = self.r.builtins.get(&e.pos) {
                    if let Some(p) = registry().get(b, None).and_then(|b| b.constant()) {
                        p.instantiate(&HashMap::new())
                    } else {
                        Ty::Builtin {
                            name: (*b).into(),
                            receiver: None,
                        }
                    }
                } else if n == "inf" {
                    Ty::Float
                } else {
                    self.name_type(e.pos)
                }
            }
            ExprKind::FStr { parts, .. } => {
                self.fparts(parts);
                Ty::Str
            }
            ExprKind::Unary { op, operand } => {
                if *op == UnaryOp::Not {
                    self.condition(operand);
                    Ty::Bool
                } else {
                    let t = self.expr(operand);
                    let t = self.require_value(operand, &t);
                    if *op == UnaryOp::Invert {
                        self.check_expected(operand, &Ty::Int, &t, "T300");
                        Ty::Int
                    } else if matches!(
                        t,
                        Ty::Int | Ty::Float | Ty::Tensor { .. } | Ty::Any | Ty::Unknown
                    ) {
                        t
                    } else {
                        self.error(
                            "T300",
                            e.pos,
                            "unary numeric operator needs a number",
                            &Ty::Float,
                            &t,
                        );
                        Ty::Any
                    }
                }
            }
            ExprKind::Binary { op, left, right } => {
                let a = self.expr(left);
                let b = self.expr(right);
                self.binary(*op, left, &a, right, &b, e.pos)
            }
            ExprKind::BoolOp { op, values } => {
                let mark = self.flow.mark();
                for v in values {
                    self.condition(v);
                    self.narrow(v, *op == BoolOp::And);
                }
                self.flow.restore(mark);
                Ty::Bool
            }
            ExprKind::Compare { first, ops, rest } => {
                let mut a = self.expr(first);
                let mut prev = first.as_ref();
                for (op, right) in ops.iter().zip(rest) {
                    let b = self.expr(right);
                    match op {
                        CmpOp::Eq | CmpOp::Ne => {}
                        CmpOp::Is | CmpOp::IsNot => {
                            if !matches!(right.kind, ExprKind::None) {
                                self.error(
                                    "T300",
                                    right.pos,
                                    "is only supports None",
                                    &Ty::None,
                                    &b,
                                );
                            }
                        }
                        CmpOp::In | CmpOp::NotIn => {
                            let bt = self.require_value(right, &b);
                            if bt.element().is_none() {
                                self.error(
                                    "T300",
                                    right.pos,
                                    "membership needs an iterable",
                                    &Ty::list(Ty::Any),
                                    &bt,
                                );
                            }
                        }
                        _ => {
                            let at = self.require_value(prev, &a);
                            let bt = self.require_value(right, &b);
                            if !ordered(&at, &bt) && !matches!(at, Ty::Tensor { .. }) && !matches!(bt, Ty::Tensor { .. }) {
                                self.error(
                                    "T300",
                                    right.pos,
                                    format!("cannot compare {at} with {bt}"),
                                    &at,
                                    &bt,
                                );
                            }
                        }
                    }
                    a = b;
                    prev = right;
                }
                Ty::Bool
            }
            ExprKind::IfExp { cond, then, other } => {
                self.condition(cond);
                let mark = self.flow.mark();
                self.narrow(cond, true);
                let a = self.expr(then);
                self.flow.restore(mark);
                self.narrow(cond, false);
                let b = self.expr(other);
                self.flow.restore(mark);
                join(&a, &b)
            }
            ExprKind::Lambda { params, body } => {
                let scope = self.r.scope_at.get(&e.pos).copied().unwrap_or(self.scope);
                let ids = params
                    .iter()
                    .filter_map(|p| self.id(p.pos))
                    .collect::<Vec<_>>();
                self.functions.entry(scope).or_insert_with(|| Function {
                    params: ids.clone(),
                    names: params.iter().map(|p| p.name.clone()).collect(),
                    defaults: params.iter().map(|p| p.default.is_some()).collect(),
                    returns: Ty::Unknown,
                    binding: None,
                });
                for (p, id) in params.iter().zip(&ids) {
                    if let Some(d) = &p.default {
                        let t = self.expr(d);
                        self.observe(*id, d.pos, &t);
                    }
                }
                let old = self.scope;
                self.scope = scope;
                let t = self.expr(body);
                self.scope = old;
                self.functions.get_mut(&scope).unwrap().returns = t.clone();
                Ty::Function(Box::new(FunctionType {
                    params: ids.iter().map(|id| self.types[*id].clone()).collect(),
                    returns: t,
                    names: params.iter().map(|p| p.name.clone()).collect(),
                    defaults: params.iter().map(|p| p.default.is_some()).collect(),
                    origin: Some(scope),
                }))
            }
            ExprKind::Call { func, args, kwargs } => self.call(e, func, args, kwargs),
            ExprKind::Attr {
                obj,
                name,
                name_pos,
            } => {
                if let Some(b) = self.r.builtins.get(&e.pos) {
                    if let Some(p) = registry().get(b, None).and_then(|b| b.constant()) {
                        p.instantiate(&HashMap::new())
                    } else {
                        Ty::Builtin {
                            name: (*b).into(),
                            receiver: None,
                        }
                    }
                } else {
                    let t = self.expr(obj);
                    let t = self.require_value(obj, &t);
                    self.field(&t, name, *name_pos)
                }
            }
            ExprKind::Index { obj, index } => {
                let t = self.expr(obj);
                let t = self.require_value(obj, &t);
                let i = self.expr(index);
                match &t {
                    Ty::Dict(k, v) => {
                        self.check_expected(index, k, &i, "T300");
                        (**v).clone()
                    }
                    Ty::Tuple(ts) if !matches!(index.kind, ExprKind::Slice { .. }) => {
                        if let Some(i) = integer(index) {
                            let n = if i < 0 { ts.len() as i64 + i } else { i };
                            ts.get(n as usize).cloned().unwrap_or(Ty::Any)
                        } else {
                            self.check_expected(index, &Ty::Int, &i, "T300");
                            t.element().unwrap_or(Ty::Any)
                        }
                    }
                    Ty::List(_) | Ty::Str | Ty::Tuple(_) | Ty::TupleOf(_) | Ty::Range => {
                        if matches!(index.kind, ExprKind::Slice { .. }) {
                            t.clone()
                        } else {
                            self.check_expected(index, &Ty::Int, &i, "T300");
                            t.element().unwrap_or(Ty::Any)
                        }
                    }
                    Ty::Tensor { .. } | Ty::Any | Ty::Unknown => t.clone(),
                    _ => {
                        self.error(
                            "T300",
                            obj.pos,
                            "value cannot be indexed",
                            &Ty::list(Ty::Any),
                            &t,
                        );
                        Ty::Any
                    }
                }
            }
            ExprKind::Slice { lo, hi, step } => {
                for part in [lo, hi, step].into_iter().flatten() {
                    let t = self.expr(part);
                    self.check_expected(part, &Ty::optional(Ty::Int), &t, "T300");
                }
                Ty::Any
            }
            ExprKind::Tuple(xs) => Ty::Tuple(xs.iter().map(|e| self.expr(e)).collect()),
            ExprKind::List(xs) => {
                let t = self.elements(xs);
                Ty::list(t)
            }
            ExprKind::Set(xs) => {
                let t = self.elements(xs);
                for x in xs {
                    let t = self.expressions.get(&x.pos).cloned().unwrap_or(Ty::Any);
                    self.hashable(x, &t);
                }
                Ty::Set(Box::new(t))
            }
            ExprKind::Dict(xs) => {
                let (mut kt, mut vt) = (Ty::Unknown, Ty::Unknown);
                for x in xs {
                    match x {
                        DictItem::Pair(k, v) => {
                            let a = self.expr(k);
                            self.hashable(k, &a);
                            let b = self.expr(v);
                            kt = join(&kt, &a);
                            vt = join(&vt, &b);
                        }
                        DictItem::Spread(e) => {
                            let t = self.expr(e);
                            if let Ty::Dict(k, v) = t {
                                kt = join(&kt, &k);
                                vt = join(&vt, &v);
                            }
                        }
                    }
                }
                Ty::Dict(Box::new(kt), Box::new(vt))
            }
            ExprKind::Starred(e) => self.expr(e),
            ExprKind::Comp { kind, elt, gens } => {
                let old = self.scope;
                let mark = self.flow.mark();
                self.scope = self.r.scope_at.get(&e.pos).copied().unwrap_or(old);
                self.generators(gens);
                let t = self.expr(elt);
                if *kind == CompKind::Set {
                    self.hashable(elt, &t);
                }
                self.scope = old;
                self.flow.restore(mark);
                if *kind == CompKind::Set {
                    Ty::Set(Box::new(t))
                } else {
                    Ty::list(t)
                }
            }
            ExprKind::DictComp { key, value, gens } => {
                let old = self.scope;
                let mark = self.flow.mark();
                self.scope = self.r.scope_at.get(&e.pos).copied().unwrap_or(old);
                self.generators(gens);
                let k = self.expr(key);
                self.hashable(key, &k);
                let v = self.expr(value);
                self.scope = old;
                self.flow.restore(mark);
                Ty::Dict(Box::new(k), Box::new(v))
            }
            ExprKind::Ellipsis | ExprKind::Error => Ty::Any,
        };
        let t = if t.complexity() > 1024 {
            self.growth_limits.insert(e.pos);
            Ty::Any
        } else {
            t
        };
        self.expressions.insert(e.pos, t.clone());
        t
    }
    fn elements(&mut self, xs: &[Expr]) -> Ty {
        xs.iter()
            .map(|x| self.expr(x))
            .fold(Ty::Unknown, |a, b| join(&a, &b))
    }
    fn generators(&mut self, gs: &[CompFor]) {
        for g in gs {
            let t = self.expr(&g.iter);
            let t = self.require_value(&g.iter, &t);
            let t = t.element().unwrap_or(Ty::Any);
            self.bind_target(&g.target, &t);
            for c in &g.conds {
                self.condition(c);
                self.narrow(c, true);
            }
        }
    }
    fn fparts(&mut self, ps: &[FPart]) {
        for p in ps {
            if let FPart::Field(f) = p {
                self.expr(&f.expr);
                if let Some(FSpec::Dynamic(ps)) = &f.spec {
                    self.fparts(ps);
                }
            }
        }
    }
    fn binary(&mut self, op: BinOp, left: &Expr, a: &Ty, right: &Expr, b: &Ty, expr_pos: Pos) -> Ty {
        let a = self.require_value(left, a);
        let b = self.require_value(right, b);
        if self.python && op == BinOp::Mod && a == Ty::Str {
            if let ExprKind::Str { value, .. } = &left.kind {
                if convert_percent_format(value).is_some() {
                    if self.report {
                        let is_tuple = matches!(b, Ty::Tuple(_) | Ty::TupleOf(_));
                        self.py_rewrites.percent_formats.insert(expr_pos, is_tuple);
                    }
                    return Ty::Str;
                }
            }
        }
        if self.python && op == BinOp::BitOr {
            if let (Ty::Dict(k1, v1), Ty::Dict(k2, v2)) = (&a, &b) {
                if self.report {
                    self.py_rewrites.dict_merges.insert(expr_pos);
                }
                return Ty::Dict(Box::new(join(k1, k2)), Box::new(join(v1, v2)));
            }
        }
        if op == BinOp::Add && (a == Ty::Str || b == Ty::Str) {
            if !self.python
                || (a == Ty::Str && b == Ty::Str)
                || matches!(a, Ty::Any | Ty::Unknown)
                || matches!(b, Ty::Any | Ty::Unknown)
            {
                return Ty::Str;
            }
            if self.report {
                let (msg, found) = if a == Ty::Str {
                    (
                        format!("can only concatenate str (not \"{b}\") to str"),
                        b.to_string(),
                    )
                } else {
                    (
                        format!("unsupported operand type(s) for +: '{a}' and 'str'"),
                        a.to_string(),
                    )
                };
                self.diags.push(
                    self.diag("T300", left.pos.to(right.pos), msg)
                        .expected("str")
                        .found(found)
                        .hint("convert with str(...) or use an f-string"),
                );
            }
            return Ty::Any;
        }
        if matches!(a, Ty::Tensor { .. }) || matches!(b, Ty::Tensor { .. }) {
            return if matches!(a, Ty::Tensor { .. }) { a } else { b };
        }
        if matches!(a, Ty::Unknown) || matches!(b, Ty::Unknown) {
            return Ty::Unknown;
        }
        if matches!(a, Ty::Any) || matches!(b, Ty::Any) {
            return Ty::Any;
        }
        if let (Ty::Set(a), Ty::Set(b)) = (&a, &b) {
            if matches!(
                op,
                BinOp::Sub | BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor
            ) {
                return Ty::Set(Box::new(join(a, b)));
            }
        }
        if op == BinOp::Add {
            match (&a, &b) {
                (Ty::List(a), Ty::List(b)) => return Ty::list(join(a, b)),
                (Ty::Tuple(a), Ty::Tuple(b)) => {
                    return Ty::Tuple(a.iter().chain(b).cloned().collect())
                }
                _ => {}
            }
        }
        if op == BinOp::Mul {
            match (&a, &b) {
                (Ty::Str, Ty::Int) | (Ty::Int, Ty::Str) => return Ty::Str,
                (Ty::List(t), Ty::Int) | (Ty::Int, Ty::List(t)) => return Ty::list((**t).clone()),
                (Ty::Tuple(ts), Ty::Int) | (Ty::Int, Ty::Tuple(ts)) => {
                    return Ty::TupleOf(Box::new(ts.iter().fold(Ty::Unknown, |a, b| join(&a, b))))
                }
                _ => {}
            }
        }
        if matches!(
            op,
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr
        ) {
            if a == Ty::Int && b == Ty::Int {
                return Ty::Int;
            }
            if self.report {
                let mut d = self
                    .diag(
                        "T300",
                        left.pos.to(right.pos),
                        format!("{} needs ints, found {a} and {b}", op.symbol()),
                    )
                    .expected("int")
                    .found(format!("{a}, {b}"));
                if op == BinOp::BitXor && (a == Ty::Float || b == Ty::Float) {
                    if let (Some(l), Some(r)) =
                        (self.source_text(left.pos), self.source_text(right.pos))
                    {
                        d = d.fix(Fix::machine("T300.power", "use ** for power").edit(
                            left.pos.to(right.pos).span(self.file),
                            format!("{l} ** {r}"),
                        ));
                    }
                }
                self.diags.push(d);
            }
            return Ty::Any;
        }
        if matches!(a, Ty::Int | Ty::Float) && matches!(b, Ty::Int | Ty::Float) {
            if op == BinOp::Pow && a == Ty::Int && b == Ty::Int && integer(right).is_none() {
                // The result changes kind when a dynamic integer exponent is negative.
                return Ty::Any;
            }
            return if op == BinOp::Div
                || a == Ty::Float
                || b == Ty::Float
                || op == BinOp::Pow && integer(right).is_some_and(|n| n < 0)
            {
                Ty::Float
            } else {
                Ty::Int
            };
        }
        if self.report {
            let mut d = self
                .diag(
                    "T300",
                    left.pos.to(right.pos),
                    format!("cannot apply {} to {a} and {b}", op.symbol()),
                )
                .expected(a.to_string())
                .found(b.to_string());
            if op == BinOp::Add && matches!(a, Ty::List(_)) {
                if let (Some(l), Some(r)) =
                    (self.source_text(left.pos), self.source_text(right.pos))
                {
                    d = d.fix(
                        Fix::maybe("T300.append", "append one item")
                            .edit(self.statement.span(self.file), format!("{l}.append({r})")),
                    );
                }
            }
            self.diags.push(d);
        }
        Ty::Any
    }
    fn field(&mut self, t: &Ty, name: &str, pos: Pos) -> Ty {
        if let Ty::Record(n) = t {
            if let Some(fields) = self.records.get(n) {
                if let Some((_, t, _)) = fields.iter().find(|(f, _, _)| f == name) {
                    return t.clone();
                }
                if self.report {
                    let mut d = self
                        .diag("T302", pos, format!("{n} has no field `{name}`"))
                        .expected(
                            fields
                                .iter()
                                .map(|(n, _, _)| n.as_str())
                                .collect::<Vec<_>>()
                                .join(", "),
                        )
                        .found(name);
                    if let Some(s) =
                        crate::error::suggest(name, fields.iter().map(|(n, _, _)| n.as_str()))
                    {
                        d = d.hint(format!("did you mean `{s}`?")).fix(
                            Fix::machine("T302.field", "use the known field")
                                .edit(pos.span(self.file), s),
                        );
                    }
                    self.diags.push(d);
                }
                return Ty::Any;
            }
        }
        if let Ty::Module(n) = t {
            if let Some(m) = self.r.modules.get(n) {
                let (hir, _) = infer_program(&m.program, &m.resolution, "", &m.file);
                if let Some((id, _)) = m
                    .resolution
                    .bindings
                    .iter()
                    .enumerate()
                    .find(|(_, b)| b.scope == 0 && b.name == name)
                {
                    let mut t = hir.bindings[id].clone();
                    if let Ty::Function(f) = &mut t {
                        f.origin = None;
                    }
                    return t;
                }
            }
            return Ty::Any;
        }
        if let Ty::Tensor { .. } = t {
            match name {
                "shape" => return Ty::TupleOf(Box::new(Ty::Int)),
                "dtype" => return Ty::Dtype,
                "T" => return t.clone(),
                _ => {}
            }
        }
        if let Some(receiver) = t.receiver() {
            if registry().get(name, Some(receiver)).is_some() {
                return Ty::Builtin {
                    name: name.into(),
                    receiver: Some(Box::new(t.clone())),
                };
            }
            if self.report {
                let mut d = self
                    .diag("T302", pos, format!("{t} has no attribute `{name}`"))
                    .expected(Ty::Any.to_string())
                    .found(t.to_string());
                let extra: &[&str] = if receiver == "Tensor" {
                    &["shape", "dtype", "T"]
                } else {
                    &[]
                };
                if let Some(s) = crate::error::suggest(
                    name,
                    registry().names_for(receiver).chain(extra.iter().copied()),
                ) {
                    d = d.hint(format!("did you mean `{s}`?"));
                }
                self.diags.push(d);
            }
            return Ty::Any;
        }
        if !matches!(t, Ty::Any | Ty::Unknown) {
            self.error(
                "T302",
                pos,
                format!("{t} has no field `{name}`"),
                &Ty::Any,
                t,
            );
        }
        Ty::Any
    }
    fn hashable(&mut self, e: &Expr, t: &Ty) {
        if !self.is_hashable(t, &mut HashSet::new()) {
            self.error(
                "T306",
                e.pos,
                format!("{t} is not hashable"),
                &Ty::TupleOf(Box::new(Ty::Any)),
                t,
            );
        }
    }
    fn is_hashable(&self, t: &Ty, seen: &mut HashSet<String>) -> bool {
        match t {
            Ty::List(_) | Ty::Dict(..) | Ty::Set(_) | Ty::Tensor { .. } => false,
            Ty::Tuple(ts) => ts.iter().all(|t| self.is_hashable(t, seen)),
            Ty::TupleOf(t) | Ty::Optional(t) => self.is_hashable(t, seen),
            Ty::Record(n) => {
                if !seen.insert(n.clone()) {
                    return true;
                }
                let ok = self
                    .records
                    .get(n)
                    .is_none_or(|fs| fs.iter().all(|(_, t, _)| self.is_hashable(t, seen)));
                seen.remove(n);
                ok
            }
            _ => true,
        }
    }
    fn observe(&mut self, id: BindingId, pos: Pos, t: &Ty) {
        if t != &Ty::Unknown {
            self.observations
                .entry(id)
                .or_default()
                .push((pos, t.clone()));
        }
    }
    fn call(&mut self, e: &Expr, func: &Expr, args: &[Expr], kwargs: &[Keyword]) -> Ty {
        let t = self.expr(func);
        let t = self.require_value(func, &t);
        let mut actuals = Vec::new();
        for a in args {
            let t = self.expr(a);
            if let ExprKind::Starred(_) = &a.kind {
                if let Ty::Tuple(ts) = t {
                    for t in ts {
                        actuals.push((None, a, t));
                    }
                } else {
                    actuals.push((None, a, t.element().unwrap_or(Ty::Any)));
                }
            } else {
                actuals.push((None, a, t));
            }
        }
        for k in kwargs {
            actuals.push((k.name.as_deref(), &k.value, self.expr(&k.value)));
        }
        if let ExprKind::Name(name) = &func.kind {
            if let Some(id) = self.id(func.pos) {
                if self.r.bindings[id].kind == BindingKind::Record {
                    if let Some(fields) = self.records.get(name).cloned() {
                        let f = FunctionType {
                            params: fields.iter().map(|(_, t, _)| t.clone()).collect(),
                            returns: Ty::Record(name.clone()),
                            names: fields.iter().map(|(n, _, _)| n.clone()).collect(),
                            defaults: fields.iter().map(|(_, _, d)| *d).collect(),
                            origin: None,
                        };
                        let def_pos = Some(self.r.bindings[id].pos);
                        return self.invoke(&f, &actuals, e.pos, "E106", Some(name.as_str()), def_pos);
                    }
                }
            }
        }
        let arity_code = if self.id(func.pos).is_some_and(|id| {
            matches!(
                self.r.bindings[id].kind,
                BindingKind::Function | BindingKind::Record
            )
        }) || self.id(func.pos).is_none()
            && !matches!(func.kind, ExprKind::Lambda { .. } | ExprKind::Call { .. })
        {
            "E106"
        } else {
            "T310"
        };
        let callee_info = match &func.kind {
            ExprKind::Name(n) => (
                Some(n.as_str()),
                self.id(func.pos).map(|id| self.r.bindings[id].pos),
            ),
            _ => (None, None),
        };
        match t {
            Ty::Function(f) => self.invoke(&f, &actuals, e.pos, arity_code, callee_info.0, callee_info.1),
            Ty::Builtin { name, receiver } => {
                let receiver_expr = if let ExprKind::Attr { obj, .. } = &func.kind {
                    receiver.as_ref().map(|_| obj.as_ref())
                } else {
                    None
                };
                self.builtin(
                    &name,
                    receiver.as_deref(),
                    receiver_expr,
                    &actuals,
                    e.pos,
                    arity_code,
                )
            }
            Ty::Any | Ty::Unknown => t,
            _ => {
                self.error(
                    "T300",
                    func.pos,
                    "value is not callable",
                    &Ty::Function(Box::new(FunctionType {
                        params: Vec::new(),
                        returns: Ty::Any,
                        names: Vec::new(),
                        defaults: Vec::new(),
                        origin: None,
                    })),
                    &t,
                );
                Ty::Any
            }
        }
    }
    fn invoke(
        &mut self,
        f: &FunctionType,
        actuals: &[(Option<&str>, &Expr, Ty)],
        pos: Pos,
        arity_code: &str,
        callee_name: Option<&str>,
        def_pos: Option<Pos>,
    ) -> Ty {
        let mut slots = vec![None; f.params.len()];
        let mut i = 0;
        let mut bad = false;
        for (name, e, t) in actuals {
            let idx = if let Some(n) = name {
                f.names.iter().position(|x| x == n)
            } else {
                let idx = i;
                i += 1;
                Some(idx)
            };
            if let Some(idx) = idx.filter(|i| *i < slots.len()) {
                slots[idx] = Some((*e, t.clone()));
            } else {
                bad = true;
            }
        }
        bad |= slots
            .iter()
            .enumerate()
            .any(|(i, a)| a.is_none() && !f.defaults.get(i).copied().unwrap_or(false));
        if bad {
            if self.report {
                let min_args = f.defaults.iter().filter(|&&d| !d).count();
                let max_args = f.params.len();
                let expected_n = if min_args == max_args {
                    format!("{max_args}")
                } else {
                    format!("{min_args} to {max_args}")
                };
                let target_label = callee_name
                    .map(|n| format!("`{n}`"))
                    .unwrap_or_else(|| "function".into());
                let mut d = self
                    .diag(
                        arity_code,
                        pos,
                        format!(
                            "{target_label} expects {expected_n} argument{}, found {}",
                            if min_args == 1 && max_args == 1 { "" } else { "s" },
                            actuals.len()
                        ),
                    )
                    .expected(Ty::Tuple(f.params.clone()).to_string())
                    .found(
                        Ty::Tuple(actuals.iter().map(|(_, _, t)| t.clone()).collect()).to_string(),
                    );
                let resolved_def = def_pos.or_else(|| {
                    f.origin
                        .and_then(|s| self.functions.get(&s))
                        .and_then(|fn_info| fn_info.binding)
                        .map(|id| self.r.bindings[id].pos)
                });
                if let Some(dp) = resolved_def {
                    let sig_name = callee_name
                        .or_else(|| {
                            f.origin
                                .and_then(|s| self.functions.get(&s))
                                .and_then(|fn_info| fn_info.binding)
                                .map(|id| self.r.bindings[id].name.as_str())
                        })
                        .unwrap_or("fn");
                    d = d.related(
                        dp.span(self.file),
                        format!("defined here as `{sig_name}({})`", f.names.join(", ")),
                    );
                }
                self.diags.push(d);
            }
            return Ty::Any;
        }
        let state = f.origin.and_then(|s| self.functions.get(&s)).cloned();
        for (i, a) in slots.into_iter().enumerate() {
            if let Some((e, t)) = a {
                if let Some(id) = state.as_ref().and_then(|f| f.params.get(i)) {
                    if self.annotations[*id].is_none() {
                        self.observe(*id, e.pos, &t);
                    } else {
                        self.check_expected(e, &f.params[i], &t, "T300");
                    }
                } else {
                    self.check_expected(e, &f.params[i], &t, "T300");
                }
                if let (Ty::Function(expected), Ty::Function(actual)) = (&f.params[i], &t) {
                    self.context_function(actual, &expected.params, e.pos);
                }
            }
        }
        state
            .map(|s| s.returns)
            .unwrap_or_else(|| f.returns.clone())
    }
    fn context_function(&mut self, f: &FunctionType, params: &[Ty], pos: Pos) -> Ty {
        if let Some(scope) = f.origin {
            if let Some(state) = self.functions.get(&scope).cloned() {
                for (id, t) in state.params.iter().zip(params) {
                    if self.annotations[*id].is_none() {
                        self.observe(*id, pos, t);
                    }
                }
                return state.returns;
            }
        }
        f.returns.clone()
    }
    fn builtin(
        &mut self,
        name: &str,
        receiver: Option<&Ty>,
        receiver_expr: Option<&Expr>,
        actuals: &[(Option<&str>, &Expr, Ty)],
        pos: Pos,
        arity_code: &str,
    ) -> Ty {
        if name == "__ffi$call" {
            if let Some(sig) = crate::ffi::foreign_call(&actuals.iter().map(|(_, e, _)| (*e).clone()).collect::<Vec<_>>()) {
                return crate::ffi::language_type(sig.ret);
            }
        }
        let Some(b) = registry().get(name, receiver.and_then(Ty::receiver)) else {
            return Ty::Any;
        };
        // F9 validates rearrange's keyword axis sizes against its pattern, rather than
        // treating those sizes as ordinary parameters of the M3 signature.
        let rearrange_actuals;
        let actuals = if name == "rearrange" {
            rearrange_actuals = actuals.iter().filter(|(n, _, _)| n.is_none() || matches!(n, Some("x" | "pattern"))).cloned().collect::<Vec<_>>();
            rearrange_actuals.as_slice()
        } else { actuals };
        let actual = |idx: usize, key: &str| {
            actuals
                .iter()
                .find(|(n, _, _)| *n == Some(key))
                .or_else(|| actuals.iter().filter(|(n, _, _)| n.is_none()).nth(idx))
        };
        // M3 constructors accept a shape sequence as well as positional dimensions.
        if receiver.is_none() && matches!(name, "zeros" | "ones" | "rand" | "randn") {
            if let Some((_, e, t)) = actual(0, "shape") {
                let sequence = match t {
                    Ty::Tuple(ts) => Some(ts.iter().all(|t| accepts(&Ty::Int, t))),
                    Ty::TupleOf(t) | Ty::List(t) => Some(accepts(&Ty::Int, t)),
                    _ => None,
                };
                if sequence == Some(true) {
                    if let Some((_, e, t)) = actual(usize::MAX, "dtype") { self.check_expected(e, &Ty::Dtype, t, "T303"); }
                    return Ty::Tensor { dtype: None, shape: None };
                }
                if sequence == Some(false) { self.error("T303",e.pos,"constructor shape must contain integers",&Ty::TupleOf(Box::new(Ty::Int)),t); return Ty::Any; }
            }
        }
        if matches!(receiver, Some(Ty::Set(_))) && matches!(name, "add" | "remove" | "discard")
            || matches!(receiver, Some(Ty::Dict(..)))
                && matches!(name, "get" | "pop" | "setdefault")
        {
            if let Some((_, e, t)) = actual(
                0,
                if matches!(receiver, Some(Ty::Dict(..))) {
                    "key"
                } else {
                    "x"
                },
            ) {
                if !self.is_hashable(t, &mut HashSet::new()) {
                    self.hashable(e, t);
                    return Ty::Any;
                }
            }
        }
        // Container mutation must preserve its element type, including an inferred one.
        // Heterogeneous literals already have Any elements and stay dynamically checked.
        if let Some(Ty::List(elt)) = receiver {
            let value = match name {
                "append" => actual(0, "x"),
                "insert" => actual(1, "x"),
                _ => None,
            };
            if let Some((_, e, t)) = value {
                self.check_expected(e, elt, t, "T303");
            }
            if name == "extend" {
                if let Some((_, e, t)) = actual(0, "x") {
                    if let Some(t) = t.element() {
                        if !accepts(elt, &t) {
                            self.error(
                                "T303",
                                e.pos,
                                "extended elements do not match the list element type",
                                elt,
                                &t,
                            );
                        }
                    }
                }
            }
        }
        let mut vars = GenericVars::default();
        if let Some(r) = receiver {
            match r {
                Ty::List(t) | Ty::Set(t) | Ty::TupleOf(t) => {
                    vars.insert("T", (**t).clone());
                }
                Ty::Tuple(ts) => {
                    vars.insert("T", ts.iter().fold(Ty::Unknown, |a, b| join(&a, b)));
                }
                Ty::Dict(k, v) => {
                    vars.insert("K", (**k).clone());
                    vars.insert("V", (**v).clone());
                }
                _ => {}
            }
        }
        if name == "setdefault"
            && matches!(receiver,Some(Ty::Dict(_,v)) if **v==Ty::Unknown)
            && actual(1, "default").is_none()
        {
            vars.insert("V", Ty::None);
        }
        // Higher-order builtin arguments supply the input types of their callbacks.
        let get = |idx: usize, key: &str| {
            actuals
                .iter()
                .find(|(n, _, _)| *n == Some(key))
                .or_else(|| actuals.iter().filter(|(n, _, _)| n.is_none()).nth(idx))
                .map(|(_, e, t)| (*e, t.clone()))
        };
        if matches!(name, "sorted" | "sort" | "min" | "max") {
            let element = receiver
                .and_then(Ty::element)
                .or_else(|| get(0, "xs").and_then(|(_, t)| t.element()))
                .unwrap_or(Ty::Unknown);
            if let Some((e, Ty::Function(f))) = get(usize::MAX, "key") {
                self.context_function(&f, &[element], e.pos);
            }
        }
        if matches!(name, "map" | "filter") {
            if let Some((e, Ty::Function(f))) = get(0, "f") {
                let ts = actuals
                    .iter()
                    .filter(|(n, _, _)| n.is_none())
                    .skip(1)
                    .map(|(_, _, t)| t.element().unwrap_or(Ty::Any))
                    .collect::<Vec<_>>();
                let ret = self.context_function(&f, &ts, e.pos);
                // In Python mode, `filter(pred, xs)` accepts any truthy predicate return type.
                if self.python && name == "filter" && actuals.len() == 2 && actuals[0].0.is_none() && actuals[1].0.is_none() {
                    if self.report && !matches!(ret, Ty::Bool | Ty::Unknown) {
                        if let ExprKind::Lambda { body, .. } = &e.kind {
                            self.py_rewrites.truthy.insert(body.pos, ret);
                        }
                    }
                    if let Some(elt) = actuals[1].2.element() {
                        return Ty::list(elt);
                    }
                }
            }
        }
        if matches!(name, "grad" | "value_and_grad") {
            if let Some((_, Ty::Function(mut f))) = get(0, "f") {
                if let Some((e, t)) = get(1, "x") {
                    self.context_function(&f, &[t.clone()], e.pos);
                    if name == "grad" {
                        return t;
                    }
                }
                let first = f.params.first().cloned().unwrap_or(Ty::Any);
                f.returns = if name == "grad" {
                    first
                } else {
                    Ty::Tuple(vec![Ty::Float, first])
                };
                f.origin = None;
                return Ty::Function(f);
            }
        }
        if name == "reshape"
            && receiver.is_some_and(|t| matches!(t, Ty::Tensor { .. }))
            && actuals.len() > 1
            && actuals
                .iter()
                .all(|(n, _, t)| n.is_none() && matches!(t, Ty::Int | Ty::Unknown | Ty::Any))
        {
            return receiver.cloned().unwrap();
        }
        let mut failure = None;
        let mut selected = None;
        for sig in b.signatures() {
            let mut substitutions = vars.clone();
            let Some(mapped) = map_signature(sig, actuals) else {
                continue;
            };
            let mut ok = true;
            for (pattern, e, t) in &mapped {
                if !pattern.matches_fast(t, &mut substitutions) {
                    failure = Some((*e, pattern.description_fast(&substitutions), t.clone()));
                    ok = false;
                    break;
                }
            }
            if ok {
                selected = Some((sig, mapped, substitutions));
                break;
            }
        }
        let Some((sig, mapped, mut vars)) = selected else {
            if let Some((e, expected, t)) = failure {
                if let Ty::Optional(_) = t {
                    self.require_value(e, &t);
                } else if self.report {
                    self.diags.push(
                        self.diag(
                            "T303",
                            e.pos,
                            format!("invalid argument to {name}: expected {expected}, found {t}"),
                        )
                        .expected(expected)
                        .found(t.to_string()),
                    );
                }
            } else {
                self.error(
                    arity_code,
                    pos,
                    format!("wrong number of arguments for {name}"),
                    &Ty::Any,
                    &Ty::Tuple(actuals.iter().map(|(_, _, t)| t.clone()).collect()),
                );
            }
            return Ty::Any;
        };
        for (p, e, t) in mapped {
            let wanted = p.instantiate_fast(&vars);
            if wanted != Ty::Any {
                self.expected.insert(e.pos, wanted.clone());
                self.refine(e, &wanted);
            }
            if t == Ty::Any && wanted.is_concrete() {
                self.guards.push(BoundaryGuard {
                    at: e.pos,
                    binding: self.id(e.pos),
                    expected: wanted,
                });
            }
        }
        if let Some(obj) = receiver_expr {
            let mut refined = receiver.cloned().unwrap_or(Ty::Any);
            match &mut refined {
                Ty::List(t) | Ty::Set(t) => {
                    if let Some(v) = vars.get("T") {
                        **t = fill(t, v);
                    }
                }
                Ty::Dict(k, v) => {
                    if let Some(t) = vars.get("K") {
                        **k = fill(k, t);
                    }
                    if let Some(t) = vars.get("V") {
                        **v = fill(v, t);
                    }
                }
                _ => {}
            }
            self.refine(obj, &refined);
        }
        let arg = |i: usize| {
            actuals
                .iter()
                .filter(|(n, _, _)| n.is_none())
                .nth(i)
                .map(|(_, _, t)| t.clone())
        };
        match (name, receiver) {
            ("dict", None) if actuals.is_empty() => {
                return Ty::Dict(Box::new(Ty::Unknown), Box::new(Ty::Unknown))
            }
            ("dict", None) if actuals.iter().all(|(n, _, _)| n.is_some()) => {
                return Ty::Dict(
                    Box::new(Ty::Str),
                    Box::new(actuals.iter().fold(Ty::Unknown, |a, (_, _, b)| join(&a, b))),
                )
            }
            ("list", None) if actuals.is_empty() => return Ty::list(Ty::Unknown),
            ("set", None) if actuals.is_empty() => return Ty::Set(Box::new(Ty::Unknown)),
            ("tuple", None) => {
                return arg(0)
                    .map(|t| match t {
                        Ty::Tuple(_) | Ty::TupleOf(_) => t,
                        _ => Ty::TupleOf(Box::new(t.element().unwrap_or(Ty::Any))),
                    })
                    .unwrap_or(Ty::Tuple(Vec::new()))
            }
            ("zip", None) => {
                return Ty::list(Ty::Tuple(
                    actuals
                        .iter()
                        .filter(|(n, _, _)| n.is_none())
                        .map(|(_, _, t)| t.element().unwrap_or(Ty::Any))
                        .collect(),
                ))
            }
            ("get", Some(Ty::Dict(_, v))) => {
                let default = arg(1).or_else(|| {
                    actuals
                        .iter()
                        .find(|(n, _, _)| *n == Some("default"))
                        .map(|(_, _, t)| t.clone())
                });
                return if let Some(t) = default {
                    join(v, &t)
                } else {
                    Ty::optional((**v).clone())
                };
            }
            ("setdefault", Some(Ty::Dict(_, v))) => return join(v, &arg(1).unwrap_or(Ty::None)),
            ("map", None) => {
                if let Some(Ty::Function(f)) = arg(0) {
                    let ret = f
                        .origin
                        .and_then(|s| self.functions.get(&s))
                        .map(|f| f.returns.clone())
                        .unwrap_or(f.returns.clone());
                    return Ty::list(ret);
                }
                if let Some(Ty::Builtin { name, .. }) = arg(0) {
                    if let Some(t) = registry()
                        .get(&name, None)
                        .and_then(|b| b.signatures().first())
                    {
                        let inputs = actuals
                            .iter()
                            .filter(|(n, _, _)| n.is_none())
                            .skip(1)
                            .map(|(_, _, t)| t.element().unwrap_or(Ty::Any))
                            .collect::<Vec<_>>();
                        if let Some(b) = registry().get(&name, None) {
                            for sig in b.signatures() {
                                let mut generics = GenericVars::default();
                                if sig.args.len() == inputs.len()
                                    && sig
                                        .args
                                        .iter()
                                        .zip(&inputs)
                                        .all(|(a, t)| a.ty.matches_fast(t, &mut generics))
                                {
                                    return Ty::list(sig.returns.instantiate_fast(&generics));
                                }
                            }
                        }
                        return Ty::list(t.returns.instantiate_fast(&vars));
                    }
                }
            }
            ("min" | "max", None) if !matches!(arg(0), Some(Ty::Tensor { .. })) => {
                let ts = actuals
                    .iter()
                    .filter(|(n, _, _)| n.is_none())
                    .map(|(_, _, t)| t.clone())
                    .collect::<Vec<_>>();
                return if ts.len() == 1 {
                    ts[0].element().unwrap_or(Ty::Any)
                } else {
                    ts.iter().fold(Ty::Unknown, |a, b| join(&a, b))
                };
            }
            (
                "sum" | "mean" | "max" | "min" | "prod" | "std" | "var" | "logsumexp" | "argmax"
                | "argmin",
                _,
            ) if receiver.is_some_and(|t| matches!(t, Ty::Tensor { .. }))
                || matches!(arg(0), Some(Ty::Tensor { .. })) =>
            {
                let axis_index = usize::from(receiver.is_none());
                let axis_present = actual(axis_index, "axis").is_some_and(|(_, e, _)| !matches!(e.kind, ExprKind::None));
                let keepdims = actual(axis_index + 1, "keepdims").is_some_and(|(_, e, _)| matches!(e.kind, ExprKind::Bool(true)));
                return if axis_present || keepdims {
                    Ty::Tensor {
                        dtype: None,
                        shape: None,
                    }
                } else if matches!(name, "argmax" | "argmin") {
                    Ty::Int
                } else {
                    Ty::Float
                }
            }
            ("pow", None) => {
                return if let (Some(a), Some(b)) = (arg(0), arg(1)) {
                    if a == Ty::Int
                        && b == Ty::Int
                        && !actuals
                            .get(1)
                            .is_some_and(|(_, e, _)| integer(e).is_some_and(|n| n < 0))
                    {
                        Ty::Int
                    } else {
                        Ty::Float
                    }
                } else {
                    Ty::Any
                }
            }
            _ => {}
        }
        // Constructor signatures with no inputs use unknown generics until later mutation.
        if matches!(name, "list" | "set") && actuals.is_empty() {
            vars.insert("T", Ty::Unknown);
        }
        let result = sig.returns.instantiate_fast(&vars);
        if receiver.is_some_and(|r| matches!(r, Ty::Set(_)))
            && matches!(name, "add" | "remove" | "discard")
        {
            if let Some((_, e, t)) = actuals.first() {
                self.hashable(e, t);
            }
        }
        if receiver.is_some_and(|r| matches!(r, Ty::Dict(..)))
            && matches!(name, "get" | "pop" | "setdefault")
        {
            if let Some((_, e, t)) = actuals.first() {
                self.hashable(e, t);
            }
        }
        result
    }
}
fn map_signature<'s, 'e>(
    sig: &'s Signature,
    actuals: &[(Option<&str>, &'e Expr, Ty)],
) -> Option<Vec<(&'s Pattern, &'e Expr, Ty)>> {
    let mut out = Vec::new();
    let mut filled = vec![false; sig.args.len()];
    let mut next = 0;
    for (name, e, t) in actuals {
        let idx = if let Some(n) = name {
            sig.args
                .iter()
                .position(|a| a.name == *n)
                .or_else(|| sig.args.iter().position(|a| a.keywords))?
        } else {
            while next < sig.args.len() && filled[next] && !sig.args[next].variadic {
                next += 1;
            }
            if next >= sig.args.len() || sig.args[next].keywords {
                return None;
            }
            next
        };
        let a = &sig.args[idx];
        filled[idx] = true;
        out.push((&a.ty, *e, t.clone()));
        if name.is_none() && !a.variadic {
            next = idx + 1;
        }
    }
    if sig
        .args
        .iter()
        .enumerate()
        .any(|(i, a)| !filled[i] && !a.optional && !a.variadic)
    {
        return None;
    }
    Some(out)
}
fn parameter_join(a: &Ty, b: &Ty) -> Ty {
    if matches!((a, b), (Ty::Int, Ty::Float) | (Ty::Float, Ty::Int)) {
        Ty::Any
    } else {
        join(a, b)
    }
}
fn fill(a: &Ty, b: &Ty) -> Ty {
    match (a, b) {
        (Ty::Unknown, b) => b.clone(),
        (Ty::List(a), Ty::List(b)) => Ty::list(fill(a, b)),
        (Ty::Set(a), Ty::Set(b)) => Ty::Set(Box::new(fill(a, b))),
        (Ty::Dict(a, b), Ty::Dict(c, d)) => Ty::Dict(Box::new(fill(a, c)), Box::new(fill(b, d))),
        (Ty::Tuple(a), Ty::Tuple(b)) if a.len() == b.len() => {
            Ty::Tuple(a.iter().zip(b).map(|(a, b)| fill(a, b)).collect())
        }
        (Ty::Optional(a), Ty::Optional(b)) => Ty::optional(fill(a, b)),
        (Ty::Optional(a), b) if !matches!(b, Ty::None) => Ty::optional(fill(a, b)),
        (Ty::TupleOf(a), Ty::TupleOf(b)) => Ty::TupleOf(Box::new(fill(a, b))),
        _ => a.clone(),
    }
}
fn ordered(a: &Ty, b: &Ty) -> bool {
    if matches!(a, Ty::Unknown | Ty::Any) || matches!(b, Ty::Unknown | Ty::Any) {
        return true;
    }
    match (a, b) {
        (Ty::Int | Ty::Float, Ty::Int | Ty::Float) | (Ty::Str, Ty::Str) => true,
        (Ty::List(a), Ty::List(b)) => ordered(a, b),
        (Ty::Tuple(a), Ty::Tuple(b)) => a.iter().zip(b).all(|(a, b)| ordered(a, b)),
        _ => false,
    }
}
fn integer(e: &Expr) -> Option<i64> {
    match &e.kind {
        ExprKind::Int(n) => Some(*n),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            operand,
        } => integer(operand)?.checked_neg(),
        _ => None,
    }
}
fn is_empty(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::List(xs) | ExprKind::Set(xs) => xs.is_empty(),
        ExprKind::Dict(xs) => xs.is_empty(),
        ExprKind::Call { func, args, kwargs } => {
            args.is_empty()
                && kwargs.is_empty()
                && matches!(&func.kind,ExprKind::Name(n) if matches!(n.as_str(),"list"|"dict"|"set"))
        }
        _ => false,
    }
}
fn has_break(body: &[Stmt]) -> bool {
    body.iter().any(|s| match &s.kind {
        StmtKind::Break => true,
        StmtKind::If { arms, otherwise } => {
            arms.iter().any(|a| has_break(&a.body))
                || otherwise.as_ref().is_some_and(|b| has_break(b))
        }
        _ => false,
    })
}

fn has_collapsed_fstring(body: &[Stmt]) -> bool {
    fn expr(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::FStr { parts, .. } => parts
                .iter()
                .any(|p| matches!(p,FPart::Field(f) if f.expr.pos==e.pos)),
            ExprKind::Call { func, args, kwargs } => {
                expr(func) || args.iter().any(expr) || kwargs.iter().any(|k| expr(&k.value))
            }
            ExprKind::Unary { operand, .. }
            | ExprKind::Starred(operand)
            | ExprKind::Attr { obj: operand, .. } => expr(operand),
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index {
                obj: left,
                index: right,
            } => expr(left) || expr(right),
            ExprKind::Tuple(xs)
            | ExprKind::List(xs)
            | ExprKind::Set(xs)
            | ExprKind::BoolOp { values: xs, .. } => xs.iter().any(expr),
            ExprKind::IfExp { cond, then, other } => expr(cond) || expr(then) || expr(other),
            ExprKind::Lambda { body, .. } => expr(body),
            ExprKind::Compare { first, rest, .. } => expr(first) || rest.iter().any(expr),
            ExprKind::Dict(xs) => xs.iter().any(|x| match x {
                DictItem::Pair(k, v) => expr(k) || expr(v),
                DictItem::Spread(e) => expr(e),
            }),
            _ => false,
        }
    }
    body.iter().any(|s| match &s.kind {
        StmtKind::Bind { value, .. }
        | StmtKind::Assign { value, .. }
        | StmtKind::AugAssign { value, .. }
        | StmtKind::Expr(value)
        | StmtKind::Fail(value)
        | StmtKind::Del(value) => expr(value),
        StmtKind::Return(e) => e.as_ref().is_some_and(expr),
        StmtKind::Assert { cond, message } => expr(cond) || message.as_ref().is_some_and(expr),
        StmtKind::Fn { body, .. }
        | StmtKind::Test { body, .. }
        | StmtKind::While { body, .. }
        | StmtKind::For { body, .. } => has_collapsed_fstring(body),
        StmtKind::If { arms, otherwise } => {
            arms.iter()
                .any(|a| expr(&a.cond) || has_collapsed_fstring(&a.body))
                || otherwise.as_ref().is_some_and(|b| has_collapsed_fstring(b))
        }
        _ => false,
    })
}

fn has_loops_or_lambdas(body: &[Stmt]) -> bool {
    fn expr(e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Lambda { .. } | ExprKind::Comp { .. } | ExprKind::DictComp { .. } => true,
            ExprKind::Call { func, args, kwargs } => {
                expr(func) || args.iter().any(expr) || kwargs.iter().any(|k| expr(&k.value))
            }
            ExprKind::Unary { operand, .. }
            | ExprKind::Starred(operand)
            | ExprKind::Attr { obj: operand, .. } => expr(operand),
            ExprKind::Binary { left, right, .. }
            | ExprKind::Index {
                obj: left,
                index: right,
            } => expr(left) || expr(right),
            ExprKind::Tuple(xs)
            | ExprKind::List(xs)
            | ExprKind::Set(xs)
            | ExprKind::BoolOp { values: xs, .. } => xs.iter().any(expr),
            ExprKind::IfExp { cond, then, other } => expr(cond) || expr(then) || expr(other),
            ExprKind::Compare { first, rest, .. } => expr(first) || rest.iter().any(expr),
            ExprKind::Dict(xs) => xs.iter().any(|x| match x {
                DictItem::Pair(k, v) => expr(k) || expr(v),
                DictItem::Spread(e) => expr(e),
            }),
            ExprKind::FStr { parts, .. } => parts.iter().any(|p| match p {
                FPart::Lit(_) => false,
                FPart::Field(f) => expr(&f.expr),
            }),
            _ => false,
        }
    }
    body.iter().any(|s| match &s.kind {
        StmtKind::While { .. } | StmtKind::For { .. } | StmtKind::Fn { .. } | StmtKind::Test { .. } => true,
        StmtKind::If { arms, otherwise } => {
            arms.iter().any(|a| expr(&a.cond) || has_loops_or_lambdas(&a.body))
                || otherwise.as_ref().is_some_and(|b| has_loops_or_lambdas(b))
        }
        StmtKind::Bind { value, .. }
        | StmtKind::Assign { value, .. }
        | StmtKind::AugAssign { value, .. }
        | StmtKind::Expr(value)
        | StmtKind::Fail(value)
        | StmtKind::Del(value) => expr(value),
        StmtKind::Return(e) => e.as_ref().is_some_and(expr),
        StmtKind::Assert { cond, message } => expr(cond) || message.as_ref().is_some_and(expr),
        _ => false,
    })
}

#[allow(clippy::too_many_arguments)]
fn finish_hir(
    program: Program,
    resolution: Resolution,
    source: &str,
    file: &str,
    bindings: Vec<Ty>,
    expressions: HashMap<Pos, Ty>,
    expected: HashMap<Pos, Ty>,
    boundary_guards: Vec<BoundaryGuard>,
    mut diags: Vec<Diag>,
    mut py_rewrites: PyRewrites,
) -> (Hir, Vec<Diag>) {
    let mut hir = Hir {
        program,
        resolution,
        bindings,
        expressions,
        expected,
        boundary_guards,
        shapes: super::shapes::ShapeAnalysis::default(),
    };
    if !py_rewrites.is_empty() {
        apply_py_rewrites(&mut hir, &mut py_rewrites);
    }
    diags.extend(super::shapes::analyze(&mut hir, source, file));
    (hir, diags)
}

/// Convert Python printf-style `%` formatting template to a `.format(...)` template.
fn convert_percent_format(template: &str) -> Option<String> {
    let bytes = template.as_bytes();
    let mut out = String::with_capacity(template.len() + 8);
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                out.push_str("{{");
                i += 1;
            }
            b'}' => {
                out.push_str("}}");
                i += 1;
            }
            b'%' => {
                i += 1;
                if i >= bytes.len() {
                    return None;
                }
                if bytes[i] == b'%' {
                    out.push('%');
                    i += 1;
                    continue;
                }
                // Named mapping `%(key)s` not lowered here.
                if bytes[i] == b'(' {
                    return None;
                }
                let mut left_align = false;
                let mut sign = None;
                let mut alt = false;
                let mut zero = false;
                while i < bytes.len() {
                    match bytes[i] {
                        b'-' => left_align = true,
                        b'+' => sign = Some('+'),
                        b' ' => {
                            if sign.is_none() {
                                sign = Some(' ');
                            }
                        }
                        b'#' => alt = true,
                        b'0' => zero = true,
                        _ => break,
                    }
                    i += 1;
                }
                let w_start = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let width = &template[w_start..i];
                let prec = if i < bytes.len() && bytes[i] == b'.' {
                    i += 1;
                    let p_start = i;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    Some(&template[p_start..i])
                } else {
                    None
                };
                if i >= bytes.len() {
                    return None;
                }
                let conv = bytes[i] as char;
                i += 1;
                let has_spec = left_align || sign.is_some() || alt || zero || !width.is_empty() || prec.is_some();
                match conv {
                    's' if !has_spec => out.push_str("{}"),
                    'r' if !has_spec => out.push_str("{!r}"),
                    's' | 'r' | 'd' | 'i' | 'u' | 'f' | 'F' | 'e' | 'E' | 'g' | 'G' | 'x' | 'X' | 'o' | 'c' => {
                        out.push('{');
                        if conv == 'r' {
                            out.push_str("!r");
                        }
                        out.push(':');
                        if left_align {
                            out.push('<');
                        } else if conv == 's' || conv == 'r' {
                            if !width.is_empty() {
                                out.push('>');
                            }
                        }
                        if let Some(s) = sign {
                            out.push(s);
                        }
                        if alt {
                            out.push('#');
                        }
                        if zero && !left_align {
                            out.push('0');
                        }
                        out.push_str(width);
                        if let Some(p) = prec {
                            out.push('.');
                            out.push_str(p);
                        }
                        let ty_char = match conv {
                            'i' | 'u' => 'd',
                            'r' => 's',
                            c => c,
                        };
                        if !(conv == 'r' && !has_spec) {
                            out.push(ty_char);
                        }
                        out.push('}');
                    }
                    _ => return None,
                }
            }
            _ => {
                let ch = template[i..].chars().next()?;
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    Some(out)
}

/// Apply Python-mode AST rewrites in place (truthy conditions, dict `|` / `|=`, `%` string format)
/// so both the VM and JIT execute them natively in a single checker round.
fn apply_py_rewrites(hir: &mut Hir, rewrites: &mut PyRewrites) {
    struct Rewriter<'a> {
        rewrites: &'a mut PyRewrites,
        builtins: &'a mut HashMap<Pos, &'static str>,
        expressions: &'a mut HashMap<Pos, Ty>,
        next_col: u32,
    }
    impl Rewriter<'_> {
        fn synth_pos(&mut self, line: u32) -> Pos {
            let c = self.next_col;
            self.next_col += 1;
            Pos::new(line, c, line, c + 1)
        }
        fn wrap_non_optional(&mut self, e: Expr, ty: &Ty) -> Expr {
            let line = e.pos.line;
            match ty {
                Ty::Bool => e,
                Ty::Int => {
                    let zero_pos = self.synth_pos(line);
                    let cmp_pos = self.synth_pos(line);
                    self.expressions.insert(zero_pos, Ty::Int);
                    self.expressions.insert(cmp_pos, Ty::Bool);
                    Expr::new(
                        ExprKind::Compare {
                            first: Box::new(e),
                            ops: vec![CmpOp::Ne],
                            rest: vec![Expr::new(ExprKind::Int(0), zero_pos)],
                        },
                        cmp_pos,
                    )
                }
                Ty::Float => {
                    let zero_pos = self.synth_pos(line);
                    let cmp_pos = self.synth_pos(line);
                    self.expressions.insert(zero_pos, Ty::Float);
                    self.expressions.insert(cmp_pos, Ty::Bool);
                    Expr::new(
                        ExprKind::Compare {
                            first: Box::new(e),
                            ops: vec![CmpOp::Ne],
                            rest: vec![Expr::new(ExprKind::Float(0.0), zero_pos)],
                        },
                        cmp_pos,
                    )
                }
                Ty::None => {
                    let none_pos = self.synth_pos(line);
                    let cmp_pos = self.synth_pos(line);
                    self.expressions.insert(none_pos, Ty::None);
                    self.expressions.insert(cmp_pos, Ty::Bool);
                    Expr::new(
                        ExprKind::Compare {
                            first: Box::new(e),
                            ops: vec![CmpOp::IsNot],
                            rest: vec![Expr::new(ExprKind::None, none_pos)],
                        },
                        cmp_pos,
                    )
                }
                Ty::List(_)
                | Ty::Dict(..)
                | Ty::Set(_)
                | Ty::Tuple(_)
                | Ty::TupleOf(_)
                | Ty::Str => {
                    let fn_pos = self.synth_pos(line);
                    let call_pos = self.synth_pos(line);
                    let zero_pos = self.synth_pos(line);
                    let cmp_pos = self.synth_pos(line);
                    self.builtins.insert(fn_pos, "len");
                    self.expressions.insert(
                        fn_pos,
                        Ty::Builtin {
                            name: "len".into(),
                            receiver: None,
                        },
                    );
                    self.expressions.insert(call_pos, Ty::Int);
                    self.expressions.insert(zero_pos, Ty::Int);
                    self.expressions.insert(cmp_pos, Ty::Bool);
                    let len_call = Expr::new(
                        ExprKind::Call {
                            func: Box::new(Expr::new(ExprKind::Name("len".into()), fn_pos)),
                            args: vec![e],
                            kwargs: Vec::new(),
                        },
                        call_pos,
                    );
                    Expr::new(
                        ExprKind::Compare {
                            first: Box::new(len_call),
                            ops: vec![CmpOp::Gt],
                            rest: vec![Expr::new(ExprKind::Int(0), zero_pos)],
                        },
                        cmp_pos,
                    )
                }
                _ => {
                    let fn_pos = self.synth_pos(line);
                    let call_pos = self.synth_pos(line);
                    self.builtins.insert(fn_pos, "bool");
                    self.expressions.insert(
                        fn_pos,
                        Ty::Builtin {
                            name: "bool".into(),
                            receiver: None,
                        },
                    );
                    self.expressions.insert(call_pos, Ty::Bool);
                    Expr::new(
                        ExprKind::Call {
                            func: Box::new(Expr::new(ExprKind::Name("bool".into()), fn_pos)),
                            args: vec![e],
                            kwargs: Vec::new(),
                        },
                        call_pos,
                    )
                }
            }
        }
        fn wrap(&mut self, e: Expr, ty: &Ty) -> Expr {
            if let Ty::Optional(inner) = ty {
                let line = e.pos.line;
                if matches!(e.kind, ExprKind::Name(_))
                    && matches!(
                        inner.as_ref(),
                        Ty::Bool
                            | Ty::Int
                            | Ty::Float
                            | Ty::Str
                            | Ty::List(_)
                            | Ty::Dict(..)
                            | Ty::Set(_)
                            | Ty::Tuple(_)
                            | Ty::TupleOf(_)
                    )
                {
                    let none_pos = self.synth_pos(line);
                    let cmp_pos = self.synth_pos(line);
                    let and_pos = self.synth_pos(line);
                    self.expressions.insert(none_pos, Ty::None);
                    self.expressions.insert(cmp_pos, Ty::Bool);
                    self.expressions.insert(and_pos, Ty::Bool);
                    let check = Expr::new(
                        ExprKind::Compare {
                            first: Box::new(e.clone()),
                            ops: vec![CmpOp::IsNot],
                            rest: vec![Expr::new(ExprKind::None, none_pos)],
                        },
                        cmp_pos,
                    );
                    let inner_cond = self.wrap_non_optional(e, inner);
                    return Expr::new(
                        ExprKind::BoolOp {
                            op: BoolOp::And,
                            values: vec![check, inner_cond],
                        },
                        and_pos,
                    );
                }
                return self.wrap_non_optional(e, &Ty::Any);
            }
            self.wrap_non_optional(e, ty)
        }
        fn rewrite_expr(&mut self, e: &mut Expr) {
            match &mut e.kind {
                ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) | ExprKind::Attr { obj: operand, .. } => {
                    self.rewrite_expr(operand);
                }
                ExprKind::Binary { left, right, .. } | ExprKind::Index { obj: left, index: right } => {
                    self.rewrite_expr(left);
                    self.rewrite_expr(right);
                }
                ExprKind::Slice { lo, hi, step } => {
                    if let Some(x) = lo { self.rewrite_expr(x); }
                    if let Some(x) = hi { self.rewrite_expr(x); }
                    if let Some(x) = step { self.rewrite_expr(x); }
                }
                ExprKind::BoolOp { values, .. }
                | ExprKind::Tuple(values)
                | ExprKind::List(values)
                | ExprKind::Set(values) => {
                    for v in values {
                        self.rewrite_expr(v);
                    }
                }
                ExprKind::Compare { first, rest, .. } => {
                    self.rewrite_expr(first);
                    for r in rest {
                        self.rewrite_expr(r);
                    }
                }
                ExprKind::IfExp { cond, then, other } => {
                    self.rewrite_expr(cond);
                    self.rewrite_expr(then);
                    self.rewrite_expr(other);
                }
                ExprKind::Lambda { params, body } => {
                    for p in params {
                        if let Some(d) = &mut p.default {
                            self.rewrite_expr(d);
                        }
                    }
                    self.rewrite_expr(body);
                }
                ExprKind::Call { func, args, kwargs } => {
                    self.rewrite_expr(func);
                    for a in args {
                        self.rewrite_expr(a);
                    }
                    for k in kwargs {
                        self.rewrite_expr(&mut k.value);
                    }
                }
                ExprKind::Dict(items) => {
                    for it in items {
                        match it {
                            DictItem::Pair(k, v) => {
                                self.rewrite_expr(k);
                                self.rewrite_expr(v);
                            }
                            DictItem::Spread(x) => self.rewrite_expr(x),
                        }
                    }
                }
                ExprKind::Comp { elt, gens, .. } => {
                    for g in gens {
                        self.rewrite_expr(&mut g.iter);
                        for c in &mut g.conds {
                            self.rewrite_expr(c);
                        }
                    }
                    self.rewrite_expr(elt);
                }
                ExprKind::DictComp { key, value, gens } => {
                    for g in gens {
                        self.rewrite_expr(&mut g.iter);
                        for c in &mut g.conds {
                            self.rewrite_expr(c);
                        }
                    }
                    self.rewrite_expr(key);
                    self.rewrite_expr(value);
                }
                ExprKind::FStr { parts, .. } => {
                    self.rewrite_fparts(parts);
                }
                _ => {}
            }
            if self.rewrites.dict_merges.remove(&e.pos) {
                let placeholder = Expr::new(ExprKind::None, e.pos);
                let orig = std::mem::replace(e, placeholder);
                if let ExprKind::Binary { left, right, .. } = orig.kind {
                    *e = Expr::new(
                        ExprKind::Dict(vec![DictItem::Spread(*left), DictItem::Spread(*right)]),
                        orig.pos,
                    );
                } else {
                    *e = orig;
                }
            }
            if let Some(is_tuple) = self.rewrites.percent_formats.remove(&e.pos) {
                let placeholder = Expr::new(ExprKind::None, e.pos);
                let orig = std::mem::replace(e, placeholder);
                let line = orig.pos.line;
                if let ExprKind::Binary { left, right, .. } = orig.kind {
                    if let ExprKind::Str { value, quote } = left.kind {
                        if let Some(converted) = convert_percent_format(&value) {
                            let str_pos = left.pos;
                            let name_pos = self.synth_pos(line);
                            let attr_pos = self.synth_pos(line);
                            self.expressions.insert(str_pos, Ty::Str);
                            self.expressions.insert(
                                attr_pos,
                                Ty::Builtin {
                                    name: "format".into(),
                                    receiver: Some(Box::new(Ty::Str)),
                                },
                            );
                            self.expressions.insert(orig.pos, Ty::Str);
                            let args = match right.kind {
                                ExprKind::Tuple(xs) => xs,
                                _ if is_tuple => {
                                    let sp = self.synth_pos(line);
                                    vec![Expr::new(ExprKind::Starred(right), sp)]
                                }
                                _ => vec![*right],
                            };
                            *e = Expr::new(
                                ExprKind::Call {
                                    func: Box::new(Expr::new(
                                        ExprKind::Attr {
                                            obj: Box::new(Expr::new(
                                                ExprKind::Str { value: converted, quote },
                                                str_pos,
                                            )),
                                            name: "format".into(),
                                            name_pos,
                                        },
                                        attr_pos,
                                    )),
                                    args,
                                    kwargs: Vec::new(),
                                },
                                orig.pos,
                            );
                        } else {
                            *e = Expr::new(ExprKind::Binary { op: BinOp::Mod, left: Box::new(Expr::new(ExprKind::Str { value, quote }, left.pos)), right }, orig.pos);
                        }
                    } else {
                        *e = Expr::new(ExprKind::Binary { op: BinOp::Mod, left, right }, orig.pos);
                    }
                } else {
                    *e = orig;
                }
            }
            if let Some(ty) = self.rewrites.truthy.remove(&e.pos) {
                let placeholder = Expr::new(ExprKind::None, e.pos);
                let orig = std::mem::replace(e, placeholder);
                *e = self.wrap(orig, &ty);
            }
        }
        fn rewrite_fparts(&mut self, parts: &mut [FPart]) {
            for p in parts {
                if let FPart::Field(f) = p {
                    self.rewrite_expr(&mut f.expr);
                    if let Some(FSpec::Dynamic(ps)) = &mut f.spec {
                        self.rewrite_fparts(ps);
                    }
                }
            }
        }
        fn rewrite_block(&mut self, body: &mut [Stmt]) {
            for s in body {
                if self.rewrites.is_empty() {
                    return;
                }
                match &mut s.kind {
                    StmtKind::Bind { value, .. }
                    | StmtKind::Expr(value)
                    | StmtKind::Fail(value)
                    | StmtKind::Del(value) => self.rewrite_expr(value),
                    StmtKind::Assign { target, value } => {
                        self.rewrite_expr(target);
                        self.rewrite_expr(value);
                    }
                    StmtKind::AugAssign { target, value, .. } => {
                        self.rewrite_expr(target);
                        self.rewrite_expr(value);
                        if self.rewrites.dict_aug_merges.remove(&s.pos) {
                            let val_pos = self.synth_pos(s.pos.line);
                            let kind = std::mem::replace(&mut s.kind, StmtKind::Pass);
                            if let StmtKind::AugAssign { target, value, .. } = kind {
                                let merged = Expr::new(
                                    ExprKind::Dict(vec![
                                        DictItem::Spread(target.clone()),
                                        DictItem::Spread(value),
                                    ]),
                                    val_pos,
                                );
                                s.kind = StmtKind::Assign { target, value: merged };
                            }
                        }
                    }
                    StmtKind::Assert { cond, message } => {
                        self.rewrite_expr(cond);
                        if let Some(m) = message {
                            self.rewrite_expr(m);
                        }
                    }
                    StmtKind::Return(Some(e)) => self.rewrite_expr(e),
                    StmtKind::If { arms, otherwise } => {
                        for arm in arms {
                            self.rewrite_expr(&mut arm.cond);
                            self.rewrite_block(&mut arm.body);
                        }
                        if let Some(b) = otherwise {
                            self.rewrite_block(b);
                        }
                    }
                    StmtKind::While { cond, body } => {
                        self.rewrite_expr(cond);
                        self.rewrite_block(body);
                    }
                    StmtKind::For { iter, body, .. } => {
                        self.rewrite_expr(iter);
                        self.rewrite_block(body);
                    }
                    StmtKind::Fn { params, body, .. } => {
                        for p in params {
                            if let Some(d) = &mut p.default {
                                self.rewrite_expr(d);
                            }
                        }
                        self.rewrite_block(body);
                    }
                    StmtKind::Test { body, .. } => self.rewrite_block(body),
                    StmtKind::Record { fields, .. } => {
                        for f in fields {
                            if let Some(d) = &mut f.default {
                                self.rewrite_expr(d);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let mut rw = Rewriter {
        rewrites,
        builtins: &mut hir.resolution.builtins,
        expressions: &mut hir.expressions,
        next_col: 1_000_000,
    };
    rw.rewrite_block(&mut hir.program.body);
}
