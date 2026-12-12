//! F9 symbolic tensor analysis. All guards belong to a function entry, never a loop/op.
pub mod solver;
mod rearrange;
mod guards;
pub use guards::validate_entry;
use solver::{Dimension as D, DimSolver, Proof};
use super::{ast::*, fx::FxHashMap, hir::{Hir, Ty}, resolver::{BindingId, BindingKind, ScopeId}};
use crate::error::diag::{Diag, Fix, sort_diags};
use ptl_rt::builtins::tensors::{self, ShapeRule};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TensorShape {
    pub dtype: Option<String>,
    pub dims: Option<Vec<D>>,
}
impl TensorShape {
    pub fn display(&self) -> String {
        self.dims.as_ref().map(|ds| format!("({})", ds.iter().map(ToString::to_string).collect::<Vec<_>>().join(", "))).unwrap_or_else(|| "(...)".into())
    }
    fn unknown() -> Self { Self { dtype: None, dims: None } }
    fn ty(&self, pos: Pos) -> Ty {
        Ty::Tensor { dtype: self.dtype.clone(), shape: self.dims.as_ref().map(|ds| ds.iter().map(|d| Dim { pos, kind: match d {
            D::Fixed(n) => DimKind::Fixed(*n), D::Unknown => DimKind::Any, D::Leading => DimKind::Ellipsis,
            _ => DimKind::Name(d.to_string()),
        }}).collect()) }
    }
}
/// Lowerers check this descriptor at entry and share one dimension environment per invocation.
/// `path` addresses tensor fields of a record/tuple parameter. Named dims correlate guards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShapeGuard {
    pub scope: ScopeId,
    pub at: Pos,
    pub binding: BindingId,
    pub path: Vec<String>,
    pub expected: TensorShape,
}
#[derive(Debug, Clone, Default)]
pub struct ShapeAnalysis {
    pub bindings: HashMap<BindingId, TensorShape>,
    pub expressions: HashMap<Pos, TensorShape>,
    pub entry_guards: Vec<ShapeGuard>,
    /// Axis-expression span -> canonical integer; HIR syntax is rewritten with the same span.
    pub named_axes: HashMap<Pos, i64>,
}
#[derive(Debug, Clone, PartialEq)]
enum Value {
    Plain(Ty), Tensor(TensorShape), Tuple(Vec<Value>), List(Vec<Value>),
    Record(String, BTreeMap<String, Value>),
}
impl Value {
    fn has_tensor(&self) -> bool { match self { Self::Tensor(_) => true, Self::Tuple(v) | Self::List(v) => v.iter().any(Self::has_tensor), Self::Record(_,v) => v.values().any(Self::has_tensor), _ => false } }
    fn tensor(&self) -> Option<&TensorShape> { if let Self::Tensor(t) = self { Some(t) } else { None } }
    fn ty(&self, p: Pos) -> Ty {
        match self {
            Self::Plain(t) => t.clone(), Self::Tensor(t) => t.ty(p),
            Self::Tuple(v) => Ty::Tuple(v.iter().map(|v| v.ty(p)).collect()),
            Self::List(v) => Ty::list(v.iter().fold(Ty::Unknown, |a, b| super::hir::join(&a, &b.ty(p)))),
            Self::Record(n, _) => Ty::Record(n.clone()),
        }
    }
}
#[derive(Clone, Copy)]
struct Function<'a> { params: &'a [Param], returns: Option<&'a Type>, body: &'a [Stmt], scope: ScopeId, pos: Pos }
#[derive(Clone)]
struct View { parent: BindingId, init: Pos, written: Option<Pos> }

/// A capitalized axis is syntax for a dimension, not an ordinary runtime identifier.
/// Resolver uses this only in the axis slot of an M3 op (ordinary user calls retain E123).
pub fn named_axis(e: &Expr) -> bool {
    matches!(&e.kind, ExprKind::Name(n) if n.chars().next().is_some_and(char::is_uppercase))
}
fn ty_has_tensor(t: &Ty) -> bool {
    match t {
        Ty::Tensor { .. } => true,
        Ty::List(e) | Ty::Set(e) | Ty::TupleOf(e) | Ty::Optional(e) => ty_has_tensor(e),
        Ty::Dict(k, v) => ty_has_tensor(k) || ty_has_tensor(v),
        Ty::Tuple(ts) => ts.iter().any(ty_has_tensor),
        Ty::Function(f) => f.params.iter().any(ty_has_tensor) || ty_has_tensor(&f.returns),
        _ => false,
    }
}

fn has_tensors(hir: &Hir) -> bool {
    hir.bindings.iter().any(ty_has_tensor)
        || hir.expressions.values().any(ty_has_tensor)
        || hir.resolution.builtins.values().any(|b| {
            tensors::signature(b).is_some()
                || matches!(*b, "rearrange" | "tensor" | "zeros" | "ones" | "randn" | "rand" | "empty" | "arange" | "linspace" | "eye" | "full")
        })
}

pub fn analyze(hir: &mut Hir, source: &str, file: &str) -> Vec<Diag> {
    if !has_tensors(hir) {
        return Vec::new();
    }
    let mut pass = Check::new(hir, source, file);
    // Shapes flow across forward function calls. Skip the fixpoint loop when no functions exist.
    if !pass.functions.is_empty() {
        for _ in 0..16 {
            let before_results = pass.results.clone();
            let before_observed = pass.observed.clone();
            pass.env.clear(); pass.block(&hir.program.body);
            if pass.results == before_results && pass.observed == before_observed { break; }
        }
        pass.env.clear();
        pass.views.clear();
    }
    pass.report = true;
    pass.block(&hir.program.body);
    let has_fns = !pass.functions.is_empty();
    let Check { mut analysis, refined: types, expression_types, results, param_types, mut diags, .. } = pass;
    for (id, t) in types { hir.bindings[id] = t; }
    for (p, t) in expression_types { hir.expressions.insert(p, t); }
    if has_fns {
        let original_types = hir.bindings.clone();
        for (id, b) in hir.resolution.bindings.iter().enumerate() {
            if b.kind == BindingKind::Function {
                if let Ty::Function(f) = &mut hir.bindings[id] {
                    if let Some(result) = f.origin.and_then(|s| results.get(&s)).filter(|v| v.has_tensor()) { f.returns = result.ty(b.pos); }
                    if let Some(scope) = f.origin {
                        f.params = hir.resolution.scopes[scope].bindings.iter()
                            .filter(|id| matches!(hir.resolution.bindings[**id].kind, BindingKind::Param | BindingKind::MutableParam))
                            .map(|id| param_types.get(id).cloned().unwrap_or_else(|| original_types[*id].clone())).collect();
                    }
                }
            }
        }
    }
    analysis.entry_guards.sort_by_key(|g| (g.scope, g.binding, g.path.clone()));
    analysis.entry_guards.dedup();
    if !analysis.named_axes.is_empty() {
        rewrite_block(&mut hir.program.body, &analysis.named_axes);
    }
    hir.shapes = analysis;
    sort_diags(&mut diags);
    diags.dedup_by(|a, b| a.code == b.code && a.at == b.at);
    diags
}
struct Check<'a> {
    hir: &'a Hir, source: &'a str, file: &'a str,
    records: FxHashMap<String, &'a [Param]>, functions: FxHashMap<BindingId, Function<'a>>,
    results: FxHashMap<ScopeId, Value>, env: FxHashMap<BindingId, Value>,
    observed: FxHashMap<BindingId, Value>,
    constants: FxHashMap<BindingId, i64>, views: FxHashMap<BindingId, View>,
    refined: FxHashMap<BindingId, Ty>, expression_types: FxHashMap<Pos, Ty>, param_types: FxHashMap<BindingId, Ty>,
    analysis: ShapeAnalysis, diags: Vec<Diag>, report: bool, scope: ScopeId,
    expected_return: Option<Value>, returned: Option<Value>, solver: DimSolver,
    statement: Option<&'a Expr>,
}
impl<'a> Check<'a> {
    fn new(hir: &'a Hir, source: &'a str, file: &'a str) -> Self {
        let mut c = Self { hir, source, file, records: FxHashMap::default(), functions: FxHashMap::default(),
            results: FxHashMap::default(), env: FxHashMap::default(), observed: FxHashMap::default(), constants: FxHashMap::default(), views: FxHashMap::default(),
            refined: FxHashMap::default(), expression_types: FxHashMap::default(), param_types: FxHashMap::default(),
            analysis: ShapeAnalysis::default(), diags: Vec::new(), report: false, scope: 0,
            expected_return: None, returned: None, solver: DimSolver::default(), statement: None };
        for s in &hir.program.body {
            match &s.kind {
                StmtKind::Record { name, fields, .. } => { c.records.insert(name.clone(), fields.as_slice()); }
                StmtKind::Fn { params, returns, body, .. } => {
                    if let Some(id) = hir.resolution.bindings.iter().position(|b| b.declaration == s.pos && b.kind == BindingKind::Function) {
                        c.functions.insert(id, Function { params: params.as_slice(), returns: returns.as_ref(), body: body.as_slice(), scope: hir.resolution.scope_at[&s.pos], pos: s.pos });
                    }
                }
                _ => {}
            }
        }
        c
    }
    fn id(&self, pos: Pos) -> Option<BindingId> { self.hir.resolution.references.get(&pos).copied() }
    fn fallback(&self, e: &Expr) -> Value { self.from_ty(self.hir.expressions.get(&e.pos).unwrap_or(&Ty::Any)) }
    fn from_ty(&self, t: &Ty) -> Value {
        match t {
            Ty::Tensor { dtype, shape } => Value::Tensor(TensorShape { dtype: dtype.clone(), dims: shape.as_ref().map(|ds| ds.iter().map(|d| match &d.kind {
                DimKind::Name(n) => D::Symbol(n.clone()), DimKind::Fixed(n) => D::Fixed(*n), DimKind::Any => D::Unknown, DimKind::Ellipsis => D::Leading,
            }).collect()) }),
            Ty::Tuple(ts) => Value::Tuple(ts.iter().map(|t| self.from_ty(t)).collect()),
            Ty::Record(n) => Value::Record(n.clone(), self.records.get(n).map(|ps| ps.iter().map(|p| (p.name.clone(), p.annotation.as_ref().map(|t| self.annotation(t)).unwrap_or(Value::Plain(Ty::Any)))).collect()).unwrap_or_default()),
            _ => Value::Plain(t.clone()),
        }
    }
    fn annotation(&self, t: &Type) -> Value {
        match &t.kind {
            TypeKind::Tensor { dtype, shape } => self.from_ty(&Ty::Tensor { dtype: dtype.as_ref().and_then(|t| if let TypeKind::Name(n) = &t.kind { Some(n.clone()) } else { None }), shape: shape.clone() }),
            TypeKind::Name(n) if n == "tensor" => Value::Tensor(TensorShape::unknown()),
            TypeKind::Name(n) if self.records.contains_key(n) => self.from_ty(&Ty::Record(n.clone())),
            TypeKind::Apply { name, args } if name == "tuple" => Value::Tuple(args.iter().map(|t| self.annotation(t)).collect()),
            _ => Value::Plain(Ty::Any),
        }
    }
    fn remember(&mut self, id: BindingId, v: Value, p: Pos) {
        if self.report {
            let ty = v.ty(p);
            if v.has_tensor() || matches!(self.hir.bindings[id],Ty::Tensor{..}) && !matches!(&v, Value::Plain(Ty::Any)) { self.refined.insert(id, ty); }
            if let Some(t) = v.tensor() { self.analysis.bindings.insert(id, t.clone()); }
        }
        self.env.insert(id, v);
    }
    fn target(&mut self, t: &Target, v: Value) {
        match t {
            Target::Name(_, p) => if let Some(id) = self.id(*p) { self.remember(id, v, *p); },
            Target::Tuple(ts, _) => {
                let vs = if let Value::Tuple(vs) = v { vs } else { vec![Value::Plain(Ty::Any); ts.len()] };
                for (t, v) in ts.iter().zip(vs) { self.target(t, v); }
            }
        }
    }
    fn block(&mut self, body: &'a [Stmt]) {
        for s in body {
            self.statement = match &s.kind { StmtKind::Bind {value,..}|StmtKind::Assign{value,..}|StmtKind::AugAssign{value,..}|StmtKind::Expr(value)|StmtKind::Fail(value) => Some(value), StmtKind::Return(e) => e.as_ref(), _ => None };
            match &s.kind {
            StmtKind::Bind { target, annotation, value, .. } => {
                let mut v = self.expr(value);
                if let Some(t) = annotation {
                    let expected = self.annotation(t);
                    let good = self.compatible(&expected, &v, value.pos, "X400", false);
                    if self.report && !good {
                        if let Some(found) = v.tensor().filter(|t|t.dims.as_ref().is_some_and(|ds|ds.iter().all(|d|matches!(d,D::Fixed(_))))) {
                            let fix = self.fix("X400",t.pos,found.ty(t.pos).to_string(),"align the annotation with the constructed tensor");
                            if let Some(d) = self.diags.iter_mut().rev().find(|d|d.code=="X400" && d.fixes.is_empty()) { d.fixes.push(fix); }
                        }
                    }
                    if matches!(v, Value::Tensor(TensorShape { dims: None, .. })) { v = expected; }
                    if let Target::Name(_,p) = target {if let Some(id)=self.id(*p){if !v.has_tensor(){v=self.from_ty(&self.hir.bindings[id]);}}}
                }
                if let Target::Name(_, p) = target {
                    if let Some(id) = self.id(*p) {
                        if let Some(n) = self.integer(value) { self.constants.insert(id, n); }
                        if v.tensor().is_some() { if let Some(parent) = self.view_parent(value) { self.views.insert(id, View { parent, init: value.pos, written: None }); } }
                        if self.report && annotation.is_none() && matches!(&v,Value::Plain(t) if *t != Ty::Any) && self.expression_types.contains_key(&value.pos) {self.refined.insert(id,v.ty(*p));}
                    }
                }
                self.target(target, v);
            }
            StmtKind::Assign { target, value } => {
                let v = self.expr(value); self.write(target);
                if let ExprKind::Name(_) = target.kind {
                    if let Some(id) = self.id(target.pos) {
                        if let Some(a) = &self.hir.resolution.bindings[id].annotation { let e = self.annotation(a); self.compatible(&e, &v, value.pos, "X400", false); }
                        self.constants.remove(&id); self.views.remove(&id); self.remember(id, v, target.pos);
                    }
                } else if let ExprKind::Tuple(ts) | ExprKind::List(ts) = &target.kind {
                    if let Value::Tuple(vs) = v { for (t, v) in ts.iter().zip(vs) { if let Some(id) = self.id(t.pos) { self.remember(id, v, t.pos); } } }
                } else {
                    let expected = self.expr(target); self.compatible(&expected, &v, value.pos, "X400", false);
                }
            }
            StmtKind::AugAssign { target, op, value } => {
                let a = self.expr(target); let b = self.expr(value); let v = self.binary(*op, &a, &b, target, value, s.pos);
                self.write(target); if let Some(id) = self.id(target.pos) { self.remember(id, v, target.pos); self.constants.remove(&id); }
            }
            StmtKind::Expr(e) | StmtKind::Fail(e) | StmtKind::Del(e) => { self.expr(e); }
            StmtKind::Assert { cond, message } => { self.expr(cond); if let Some(e) = message { self.expr(e); } }
            StmtKind::Return(e) => {
                let v = e.as_ref().map(|e| self.expr(e)).unwrap_or(Value::Plain(Ty::None));
                if let Some(expected) = self.expected_return.clone() { self.compatible(&expected, &v, e.as_ref().map(|e| e.pos).unwrap_or(s.pos), "X400", false); }
                self.returned = Some(match self.returned.take() { Some(old) if old != v => self.merge(old, v), _ => v });
            }
            StmtKind::Fn { .. } => {
                if let Some(&f) = self.functions.values().find(|f| f.pos == s.pos) { self.function(f); }
            }
            StmtKind::Record { fields, .. } => for p in fields { if let Some(e) = &p.default { self.expr(e); } },
            StmtKind::Test { body, .. } => {
                let saved = self.env.clone(); let scope = self.scope;
                self.scope = self.hir.resolution.scope_at.get(&s.pos).copied().unwrap_or(scope); self.block(body); self.env = saved; self.scope = scope;
            }
            StmtKind::If { arms, otherwise } => {
                let start = self.env.clone(); let mut joined = None;
                for arm in arms { self.env = start.clone(); self.expr(&arm.cond); self.block(&arm.body); joined = Some(self.merge_env(joined.unwrap_or_else(|| self.env.clone()), self.env.clone())); }
                self.env = start; if let Some(body) = otherwise { self.block(body); }
                self.env = self.merge_env(joined.unwrap_or_default(), self.env.clone());
            }
            StmtKind::While { cond, body } => { self.expr(cond); let start = self.env.clone(); self.block(body); self.env = self.merge_env(start, self.env.clone()); }
            StmtKind::For { target, iter, body } => {
                let v = self.expr(iter);
                let element = match v { Value::List(v) if !v.is_empty() => v[0].clone(), _ => self.id(target.pos()).map(|id| self.from_ty(&self.hir.bindings[id])).unwrap_or(Value::Plain(Ty::Any)) };
                self.target(target, element); let start = self.env.clone(); self.block(body); self.env = self.merge_env(start, self.env.clone());
            }
            _ => {}
        }}
    }
    fn merge(&self, a: Value, b: Value) -> Value {
        if a == b { return a; }
        match (a, b) {
            (Value::Tensor(a), Value::Tensor(b)) => Value::Tensor(TensorShape {
                dtype: if a.dtype == b.dtype { a.dtype } else { None },
                dims: match (a.dims, b.dims) { (Some(a), Some(b)) if a.len() == b.len() => Some(a.into_iter().zip(b).map(|(a, b)| if a == b { a } else { D::Unknown }).collect()), _ => None },
            }),
            (Value::Tuple(a), Value::Tuple(b)) if a.len() == b.len() => Value::Tuple(a.into_iter().zip(b).map(|(a, b)| self.merge(a, b)).collect()),
            (a, b) => Value::Plain(super::hir::join(&a.ty(Pos::default()), &b.ty(Pos::default()))),
        }
    }
    fn merge_env(&self, a: FxHashMap<BindingId, Value>, b: FxHashMap<BindingId, Value>) -> FxHashMap<BindingId, Value> {
        a.into_iter().map(|(id, a)| { let v = b.get(&id).map(|b| self.merge(a.clone(), b.clone())).unwrap_or(a); (id, v) }).collect()
    }
    fn function(&mut self, f: Function<'a>) {
        let (env, constants, views, scope, expected, returned, solver) = (self.env.clone(), self.constants.clone(), self.views.clone(), self.scope, self.expected_return.take(), self.returned.take(), self.solver.clone());
        self.scope = f.scope; self.solver = DimSolver::default(); self.views.clear();
        for p in f.params {
            if let Some(id) = self.id(p.name_pos) {
                let v = if p.annotation.is_none() { self.observed.get(&id).cloned().unwrap_or_else(|| self.from_ty(&self.hir.bindings[id])) } else { self.from_ty(&self.hir.bindings[id]) };
                let v = scope_records(&v, &format!("$value:{id}::"));
                if self.report { self.param_types.insert(id, v.ty(p.pos)); self.guards(id, &v, Vec::new(), f); }
                self.remember(id, v, p.name_pos);
            }
            if let Some(e) = &p.default { self.expr(e); }
        }
        self.expected_return = f.returns.map(|t| self.annotation(t));
        self.block(f.body);
        self.results.insert(f.scope, self.returned.take().unwrap_or(Value::Plain(Ty::None)));
        self.env = env; self.constants = constants; self.views = views; self.scope = scope;
        self.expected_return = expected; self.returned = returned; self.solver = solver;
    }
    fn guards(&mut self, id: BindingId, v: &Value, path: Vec<String>, f: Function<'a>) {
        match v {
            Value::Tensor(t) => self.analysis.entry_guards.push(ShapeGuard { scope: f.scope, at: f.pos.start(), binding: id, path, expected: t.clone() }),
            Value::Record(_, fs) => for (n, v) in fs { let mut path = path.clone(); path.push(n.clone()); self.guards(id, v, path, f); },
            Value::Tuple(vs) => for (i, v) in vs.iter().enumerate() { let mut path = path.clone(); path.push(i.to_string()); self.guards(id, v, path, f); },
            _ => {}
        }
    }
    fn emit(&mut self, code: &str, p: Pos, what: &str, a: &TensorShape, b: &TensorShape, fix: Option<Fix>) {
        if !self.report { return; }
        let (left, right) = (a.display(), b.display());
        let mut d = Diag::new(code, format!("{what}: {left} and {right}"))
            .at(p.span(self.file)).shapes(&left, &right).expected(left).found(right).with_source(self.source);
        if let Some(sym) = self.hir.resolution.scopes.get(self.scope).and_then(|s| s.symbol.clone()) { d.sym = Some(sym); }
        if let Some(fix) = fix { d = d.fix(fix); }
        self.diags.push(d);
    }
    fn text(&self, p: Pos) -> String {
        let offset = |line: u32, col: u32| {
            let start: usize = self.source.split_inclusive('\n').take(line.saturating_sub(1) as usize).map(str::len).sum();
            start + self.source[start..].char_indices().nth(col.saturating_sub(1) as usize).map(|(i, _)| i).unwrap_or(self.source.len() - start)
        };
        self.source.get(offset(p.line, p.col)..offset(p.end_line, p.end_col)).unwrap_or("").to_string()
    }
    fn fix(&self, code: &str, p: Pos, new: impl Into<String>, title: &str) -> Fix {
        Fix::maybe(format!("{code}.shape"), title).edit(p.span(self.file), new)
    }
    fn integer(&self, e: &Expr) -> Option<i64> {
        match &e.kind {
            ExprKind::Int(n) => Some(*n), ExprKind::Name(_) => self.id(e.pos).and_then(|id| self.constants.get(&id).copied()),
            ExprKind::Unary { op: UnaryOp::Neg, operand } => self.integer(operand)?.checked_neg(),
            ExprKind::Binary { op, left, right } => { let (a, b) = (self.integer(left)?, self.integer(right)?); match op { BinOp::Add => a.checked_add(b), BinOp::Sub => a.checked_sub(b), BinOp::Mul => a.checked_mul(b), _ => None } },
            _ => None,
        }
    }
    fn dims(&mut self, e: &Expr) -> Option<Vec<D>> {
        match &e.kind {
            ExprKind::Tuple(es) | ExprKind::List(es) => Some(es.iter().map(|e| self.dimension(e)).collect()),
            ExprKind::Attr { obj, name, .. } if name == "shape" => self.expr(obj).tensor().and_then(|t| t.dims.clone()),
            _ => Some(vec![self.dimension(e)]),
        }
    }
    fn dimension(&mut self, e: &Expr) -> D {
        if let Some(n) = self.integer(e) { return D::Fixed(n); }
        if let ExprKind::Index { obj, index } = &e.kind {
            if let ExprKind::Attr { obj, name, .. } = &obj.kind {
                if name == "shape" { if let (Some(ds), Some(i)) = (self.expr(obj).tensor().and_then(|t| t.dims.clone()), self.integer(index)) { return ds.get(if i < 0 { (ds.len() as i64 + i) as usize } else { i as usize }).cloned().unwrap_or(D::Unknown); } }
            }
        }
        D::Unknown
    }
    fn dtype(&self, e: Option<&Expr>, default: &str) -> String {
        e.and_then(|e| match &e.kind { ExprKind::Name(n) | ExprKind::Str { value: n, .. } => Some(n.clone()), _ => None }).unwrap_or_else(|| default.into())
    }
    fn expr(&mut self, e: &Expr) -> Value {
        let v = match &e.kind {
            ExprKind::Name(_) => {
                if let Some(id) = self.id(e.pos) {
                    if let Some(view) = self.views.get(&id).filter(|v| v.written.is_some()).cloned() {
                        let a = self.env.get(&id).and_then(Value::tensor).cloned().unwrap_or_else(TensorShape::unknown);
                        let b = self.env.get(&view.parent).and_then(Value::tensor).cloned().unwrap_or_else(TensorShape::unknown);
                        self.emit("X407", e.pos, "view used after its parent was written", &a, &b,
                            Some(self.fix("X407", view.init, format!("({}).copy()", self.text(view.init)), "copy the view before changing its parent")));
                    }
                    self.env.get(&id).cloned().unwrap_or_else(|| self.from_ty(&self.hir.bindings[id]))
                } else { self.fallback(e) }
            }
            ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => { let v = self.expr(operand); if v.tensor().is_some() { v } else { self.fallback(e) } },
            ExprKind::Binary { op, left, right } => {
                let a = self.expr(left); let b = self.expr(right);
                if a.tensor().is_some() || b.tensor().is_some() { self.binary(*op, &a, &b, left, right, e.pos) }
                else if matches!((&a,&b),(Value::Plain(Ty::Int|Ty::Float),Value::Plain(Ty::Int|Ty::Float))) {
                    Value::Plain(if *op==BinOp::Div || *op==BinOp::Pow && self.integer(right).is_some_and(|n|n<0) {Ty::Float}else{super::hir::join(&a.ty(e.pos),&b.ty(e.pos))})
                } else { self.fallback(e) }
            }
            ExprKind::Compare { first, ops, rest } => {
                let mut a = self.expr(first); let mut prev = first.as_ref(); let mut result = self.fallback(e);
                for (op, b) in ops.iter().zip(rest) {
                    let bv = self.expr(b);
                    if !matches!(op, CmpOp::In | CmpOp::NotIn | CmpOp::Is | CmpOp::IsNot) && (a.tensor().is_some() || bv.tensor().is_some()) {
                        result = self.binary(BinOp::Add, &a, &bv, prev, b, e.pos);
                        if let Value::Tensor(t) = &mut result { t.dtype = Some("bool".into()); }
                    }
                    a = bv; prev = b;
                }
                result
            }
            ExprKind::Call { func, args, kwargs } => self.call(e, func, args, kwargs),
            ExprKind::Attr { obj, name, .. } => {
                let v = self.expr(obj);
                match v {
                    Value::Tensor(mut t) if name == "T" => { if let Some(ds) = &mut t.dims { ds.reverse(); } Value::Tensor(t) }
                    Value::Record(_, fs) => fs.get(name).cloned().unwrap_or_else(|| self.fallback(e)),
                    _ => self.fallback(e),
                }
            }
            ExprKind::Index { obj, index } => {
                let v = self.expr(obj); let iv = self.expr(index);
                match v {
                    Value::Tensor(t) => self.index(&t, index, &iv, e.pos),
                    Value::Tuple(v) | Value::List(v) => self.integer(index).and_then(|i| v.get(if i < 0 { (v.len() as i64 + i) as usize } else { i as usize })).cloned().unwrap_or_else(|| self.fallback(e)),
                    _ => self.fallback(e),
                }
            }
            ExprKind::Tuple(es) => Value::Tuple(es.iter().map(|e| self.expr(e)).collect()),
            ExprKind::List(es) => Value::List(es.iter().map(|e| self.expr(e)).collect()),
            ExprKind::IfExp { cond, then, other } => { self.expr(cond); let a = self.expr(then); let b = self.expr(other); self.merge(a, b) }
            ExprKind::Lambda { body, .. } => { self.expr(body); self.fallback(e) }
            ExprKind::Comp { elt, gens, .. } => { for g in gens { self.expr(&g.iter); for e in &g.conds { self.expr(e); } } self.expr(elt); self.fallback(e) }
            ExprKind::DictComp { key, value, gens } => { for g in gens { self.expr(&g.iter); for e in &g.conds { self.expr(e); } } self.expr(key); self.expr(value); self.fallback(e) }
            ExprKind::Dict(es) => { for e in es { match e { DictItem::Pair(a, b) => { self.expr(a); self.expr(b); }, DictItem::Spread(e) => { self.expr(e); } } } self.fallback(e) }
            ExprKind::BoolOp { values, .. } | ExprKind::Set(values) => { for e in values { self.expr(e); } self.fallback(e) }
            ExprKind::Slice { lo, hi, step } => { for e in [lo, hi, step].into_iter().flatten() { self.expr(e); } self.fallback(e) }
            ExprKind::FStr { parts, .. } => { self.fparts(parts); self.fallback(e) }
            _ => self.fallback(e),
        };
        if self.report {
            if let Some(t) = v.tensor() { self.analysis.expressions.insert(e.pos, t.clone()); }
            if v.has_tensor() || matches!(&v,Value::Plain(t) if *t != Ty::Any && *t != self.hir.expressions.get(&e.pos).cloned().unwrap_or(Ty::Any)) { self.expression_types.insert(e.pos, v.ty(e.pos)); }
        }
        v
    }
    fn fparts(&mut self, ps: &[FPart]) { for p in ps { if let FPart::Field(f) = p { self.expr(&f.expr); if let Some(FSpec::Dynamic(ps)) = &f.spec { self.fparts(ps); } } } }
    fn write(&mut self, e: &Expr) {
        if let Some(id) = self.root(e) { for view in self.views.values_mut().filter(|v| v.parent == id) { view.written = Some(e.pos); } }
    }
    fn root(&self, e: &Expr) -> Option<BindingId> {
        match &e.kind { ExprKind::Name(_) => self.id(e.pos), ExprKind::Attr { obj, .. } | ExprKind::Index { obj, .. } => self.root(obj), _ => None }
    }
    fn view_parent(&self, e: &Expr) -> Option<BindingId> {
        match &e.kind {
            ExprKind::Index { obj, index } if !self.tensor_index(index) => self.root(obj),
            ExprKind::Attr { obj, name, .. } if name == "T" => self.root(obj),
            ExprKind::Call { func, args, .. } => match &func.kind {
                ExprKind::Attr { obj, name, .. } if matches!(name.as_str(), "reshape" | "transpose" | "squeeze" | "expand_dims" | "rearrange") => self.root(obj),
                ExprKind::Name(n) if matches!(n.as_str(), "reshape" | "transpose" | "squeeze" | "expand_dims" | "rearrange") => args.first().and_then(|e| self.root(e)),
                _ => None,
            },
            _ => None,
        }.filter(|id| self.env.get(id).and_then(Value::tensor).is_some())
    }
    fn tensor_index(&self, e: &Expr) -> bool {
        self.analysis.expressions.contains_key(&e.pos)
            || self.id(e.pos).and_then(|id| self.env.get(&id)).and_then(Value::tensor).is_some()
            || matches!(self.hir.expressions.get(&e.pos), Some(Ty::Tensor {..}))
            || matches!(&e.kind, ExprKind::Tuple(es) if es.iter().any(|e| self.tensor_index(e)))
    }
    fn binary(&mut self, op: BinOp, a: &Value, b: &Value, left: &Expr, right: &Expr, p: Pos) -> Value {
        match (a.tensor(), b.tensor()) {
            (Some(a), Some(b)) => {
                self.check_dtype(a, b, right, p);
                let mut t = if op == BinOp::MatMul { self.matmul(a, b, left, right, p) } else { self.broadcast(a, b, left, right, p) };
                if op == BinOp::Div && matches!(t.dtype.as_deref(), Some("i32" | "i64")) { t.dtype = Some("f64".into()); }
                Value::Tensor(t)
            }
            (Some(tensor), None) | (None, Some(tensor)) => {
                let scalar = if b.tensor().is_some() { left } else { right };
                let ty = if b.tensor().is_some() { a.ty(p) } else { b.ty(p) };
                if matches!(ty, Ty::Float) && matches!(tensor.dtype.as_deref(), Some("i32" | "i64" | "bool")) {
                    self.emit("X403", p, "float scalar cannot promote an integer tensor", tensor, &TensorShape { dtype: Some("f64".into()), dims: Some(vec![]) }, Some(self.fix("X403", if b.tensor().is_some() { right.pos } else { left.pos }, format!("({}).astype(f64)", self.text(if b.tensor().is_some() { right.pos } else { left.pos })), "cast the tensor explicitly")));
                }
                // An `Any` operand (a record field, a dict value) may be a tensor: checked at run time.
                if op == BinOp::MatMul && matches!(ty, Ty::Any | Ty::Unknown) { return Value::Tensor(TensorShape::unknown()); }
                if op == BinOp::MatMul { self.emit("X401", p, "matmul needs two tensors of rank at least one", tensor, &TensorShape { dtype: None, dims: Some(vec![]) }, Some(self.fix("X401", scalar.pos, format!("tensor([{}])", self.text(scalar.pos)), "make a tensor operand"))); return Value::Tensor(TensorShape::unknown()); }
                let mut t = tensor.clone(); if op == BinOp::Div && matches!(t.dtype.as_deref(), Some("i32" | "i64")) { t.dtype = Some("f64".into()); } Value::Tensor(t)
            }
            _ => {
                let (a, b) = (a.ty(p), b.ty(p));
                if matches!(a, Ty::Int | Ty::Float) && matches!(b, Ty::Int | Ty::Float) {
                    self.from_ty(&if op == BinOp::Div || op == BinOp::Pow && self.integer(right).is_some_and(|n| n < 0) { Ty::Float } else { super::hir::join(&a, &b) })
                } else {
                    self.from_ty(self.hir.expressions.get(&p).unwrap_or(&super::hir::join(&a, &b)))
                }
            },
        }
    }
    fn check_dtype(&mut self, a: &TensorShape, b: &TensorShape, right: &Expr, p: Pos) {
        if let (Some(x), Some(y)) = (&a.dtype, &b.dtype) { if x != y {
            self.emit("X403", p, &format!("dtype mismatch ({x} vs {y})"), a, b, Some(self.fix("X403", right.pos, format!("({}).astype({x})", self.text(right.pos)), "cast the right operand explicitly")));
        }}
    }
    fn broadcast(&mut self, a: &TensorShape, b: &TensorShape, left: &Expr, right: &Expr, p: Pos) -> TensorShape {
        let dtype = a.dtype.clone().or_else(|| b.dtype.clone());
        let (Some(x), Some(y)) = (&a.dims, &b.dims) else { return TensorShape { dtype, dims: None }; };
        if x.contains(&D::Leading) || y.contains(&D::Leading) { return TensorShape { dtype, dims: None }; }
        if x.is_empty() { return TensorShape { dtype, dims: Some(y.clone()) }; }
        if y.is_empty() { return TensorShape { dtype, dims: Some(x.clone()) }; }
        if x.len() == y.len() {
            let mut out = Vec::new();
            for (x, y) in x.iter().zip(y) {
                if x == &D::Fixed(1) { out.push(y.clone()); }
                else if y == &D::Fixed(1) { out.push(x.clone()); }
                else { match self.solver.prove(x, y) { Proof::Equal => out.push(x.clone()), Proof::Unknown => out.push(D::Unknown), Proof::Different => return self.broadcast_error(a, b, left, right, p) } }
            }
            return TensorShape { dtype, dims: Some(out) };
        }
        let (small, large) = if x.len() == 1 { (x, y) } else if y.len() == 1 { (y, x) } else { return self.broadcast_error(a, b, left, right, p); };
        if small[0] != D::Fixed(1) && !large.contains(&D::Fixed(1)) {
            match self.solver.prove(&small[0], large.last().unwrap()) {
                Proof::Equal => return TensorShape { dtype, dims: Some(large.clone()) },
                Proof::Unknown => return TensorShape { dtype, dims: None },
                Proof::Different => {}
            }
        }
        self.broadcast_error(a, b, left, right, p)
    }
    fn broadcast_error(&mut self, a: &TensorShape, b: &TensorShape, left: &Expr, right: &Expr, p: Pos) -> TensorShape {
        let (x, y) = (a.dims.as_ref().unwrap(), b.dims.as_ref().unwrap());
        let (target, suffix) = if x.len() == 2 && x[1] == D::Fixed(1) && y.len() == 1 { (left, "[:, 0]") }
            else if y.len() == 2 && y[1] == D::Fixed(1) && x.len() == 1 { (right, "[:, 0]") }
            else if x.len() == 1 { (left, "[None, :]") } else { (right, "[:, None]") };
        // A reduction of the last axis commonly planted as axis=1 needs the feature axis.
        let fix = self.reduction_axis_fix(left, right).unwrap_or_else(|| self.fix("X402", target.pos, format!("({}){suffix}", self.text(target.pos)), "make the intended dimensions explicit"));
        self.emit("X402", p, "broadcast refused", a, b, Some(fix));
        TensorShape { dtype: a.dtype.clone(), dims: None }
    }
    fn reduction_axis_fix(&self, left: &Expr, right: &Expr) -> Option<Fix> {
        let mut axes = Vec::new();
        for e in self.statement.map(|e|vec![e]).unwrap_or_else(||vec![left,right]) { self.reduction_axes(e,&mut axes); }
        if axes.is_empty() { return None; }
        let mut fix = Fix::maybe("X402.reduction-axis","reduce feature statistics over the batch axis");
        for p in axes { fix = fix.edit(p.span(self.file),"0"); }
        Some(fix)
    }
    fn reduction_axes(&self, e: &Expr, out: &mut Vec<Pos>) {
        match &e.kind {
            ExprKind::Call {func,args,kwargs} => {
                let name = self.hir.resolution.builtins.get(&func.pos).copied().or_else(|| if let ExprKind::Attr {obj,name,..} = &func.kind { if matches!(self.hir.expressions.get(&obj.pos),Some(Ty::Tensor{..})) {Some(name.as_str())}else{None} }else{None});
                if name.and_then(tensors::signature).is_some_and(|s|s.shape==ShapeRule::Reduce) { for k in kwargs { if k.name.as_deref()==Some("axis") && self.integer(&k.value)==Some(1) {out.push(k.value.pos);} } }
                for e in args {self.reduction_axes(e,out);} self.reduction_axes(func,out); for k in kwargs {self.reduction_axes(&k.value,out);}
            }
            ExprKind::Binary{left,right,..} => {self.reduction_axes(left,out);self.reduction_axes(right,out);}
            ExprKind::Unary{operand,..}|ExprKind::Starred(operand) => self.reduction_axes(operand,out),
            ExprKind::Attr{obj,..}|ExprKind::Index{obj,..} => self.reduction_axes(obj,out),
            _=>{}
        }
    }
    fn matmul(&mut self, a: &TensorShape, b: &TensorShape, _left: &Expr, right: &Expr, p: Pos) -> TensorShape {
        let unknown = TensorShape { dtype: a.dtype.clone(), dims: None };
        let (Some(x), Some(y)) = (&a.dims, &b.dims) else { return unknown; };
        if x.contains(&D::Leading) || y.contains(&D::Leading) { return unknown; }
        let bad = x.is_empty() || y.is_empty() || self.solver.prove(x.last().unwrap_or(&D::Unknown), y.get(if y.len() == 1 { 0 } else { y.len().saturating_sub(2) }).unwrap_or(&D::Unknown)) == Proof::Different;
        if bad { self.emit("X401", p, "matmul inner dimensions differ", a, b, Some(self.fix("X401", right.pos, format!("({}).T", self.text(right.pos)), "transpose the weight"))); return unknown; }
        let xb = if x.len() > 2 { &x[..x.len()-2] } else { &[] };
        let yb = if y.len() > 2 { &y[..y.len()-2] } else { &[] };
        let mut batch = Vec::new();
        for i in 0..xb.len().max(yb.len()) {
            let a = xb.len().checked_sub(i+1).map(|i| &xb[i]).unwrap_or(&D::Fixed(1));
            let b = yb.len().checked_sub(i+1).map(|i| &yb[i]).unwrap_or(&D::Fixed(1));
            if a == &D::Fixed(1) { batch.push(b.clone()); } else if b == &D::Fixed(1) || self.solver.prove(a,b) == Proof::Equal { batch.push(a.clone()); }
            else if self.solver.prove(a,b) == Proof::Unknown { batch.push(D::Unknown); }
            else { self.emit("X400", p, "matmul batch dimensions differ", &TensorShape { dtype: None, dims: Some(x.clone()) }, &TensorShape { dtype: None, dims: Some(y.clone()) }, None); return unknown; }
        }
        batch.reverse(); if x.len() > 1 { batch.push(x[x.len()-2].clone()); } if y.len() > 1 { batch.push(y[y.len()-1].clone()); }
        TensorShape { dtype: a.dtype.clone(), dims: Some(batch) }
    }
    fn compatible(&mut self, expected: &Value, found: &Value, p: Pos, code: &str, bind: bool) -> bool {
        match (expected, found) {
            (Value::Tensor(a), Value::Tensor(b)) => {
                let mut good = true;
                if let (Some(x), Some(y)) = (&a.dtype, &b.dtype) {
                    if x != y { self.emit("X403", p, &format!("dtype mismatch ({x} vs {y})"), a, b, Some(self.fix("X403", p, format!("({}).astype({x})", self.text(p)), "cast the tensor explicitly"))); good = false; }
                }
                if let (Some(xs), Some(ys)) = (&a.dims, &b.dims) {
                    let mut x = xs.as_slice(); let mut y = ys.as_slice();
                    if x.first() == Some(&D::Leading) { x = &x[1..]; if y.len() >= x.len() { y = &y[y.len()-x.len()..]; } }
                    if y.contains(&D::Leading) { return good; }
                    let different = x.len() != y.len() || x.iter().zip(y).any(|(x, y)| {
                        if bind { self.solver.bind(x, y) == Proof::Different } else { self.solver.prove(x, y) == Proof::Different }
                    });
                    if different {
                        let fix = if x.len() == 1 && y.len() == 2 && y.last() == Some(&D::Fixed(1)) {
                            Some(self.fix(code, p, format!("({})[:, 0]", self.text(p)), "remove the trailing singleton dimension"))
                        } else if x.len() == 2 && y.len() == 2 && self.solver.prove(&x[0], &y[1]) == Proof::Equal && self.solver.prove(&x[1], &y[0]) == Proof::Equal {
                            Some(self.fix(code, p, format!("({}).T", self.text(p)), "transpose to the expected layout"))
                        } else { None };
                        self.emit(code, p, "tensor shape mismatch", a, b, fix); good = false;
                    }
                }
                good
            }
            (Value::Record(a, x), Value::Record(b, y)) if a == b => {
                let saved = self.solver.clone();
                // Each record has its own dim binders; fields of that value share them.
                let mut ok = true;
                for (k,a) in x { if let Some(b) = y.get(k) { ok &= self.compatible(&namespace(a,"$fields:"),b,p,code,true); } }
                if !bind { self.solver = saved; }
                ok
            },
            (Value::Tuple(x), Value::Tuple(y)) => x.iter().zip(y).all(|(a,b)| self.compatible(a,b,p,code,bind)),
            _ => true,
        }
    }
    fn call(&mut self, whole: &Expr, func: &Expr, args: &[Expr], kwargs: &[Keyword]) -> Value {
        let mut av: Vec<_> = args.iter().map(|e| self.expr(e)).collect();
        let kv: HashMap<_,_> = kwargs.iter().filter_map(|k| k.name.as_ref().map(|n| (n.as_str(), self.expr(&k.value)))).collect();
        if let ExprKind::Name(n) = &func.kind {
            if let Some(fields) = self.records.get(n).cloned() {
                let mut values = BTreeMap::new(); let saved = self.solver.clone(); self.solver = DimSolver::default();
                for (i, p) in fields.iter().enumerate() {
                    if let Some(v) = kv.get(p.name.as_str()).or_else(|| av.get(i)) {
                        if let Some(t) = &p.annotation { let expected = namespace(&self.annotation(t), "$record:"); let found = namespace(v, "$actual:"); self.compatible(&expected, &found, args.get(i).map(|e| e.pos).unwrap_or(whole.pos), "X400", true); }
                        values.insert(p.name.clone(), v.clone());
                    } else if let Some(default) = &p.default { values.insert(p.name.clone(), self.expr(default)); }
                }
                self.solver = saved;
                return Value::Record(n.clone(), values);
            }
        }
        if let Some(id) = self.id(func.pos) {
            if let Some(f) = self.functions.get(&id).cloned() {
                let saved = self.solver.clone(); self.solver = DimSolver::default();
                for (i,p) in f.params.iter().enumerate() {
                    if let Some(v) = kv.get(p.name.as_str()).or_else(|| av.get(i)) {
                        if let Some(t) = &p.annotation {
                            let expected_value = scope_records(&self.annotation(t), &format!("$value:{}::",self.id(p.name_pos).unwrap_or(0)));
                            let expected = namespace(&expected_value, "$call:"); let actual = namespace(v, "$actual:");
                            let pos = kwargs.iter().find(|k| k.name.as_deref() == Some(p.name.as_str())).map(|k| k.value.pos).or_else(|| args.get(i).map(|e| e.pos)).unwrap_or(whole.pos);
                            self.compatible(&expected, &actual, pos, "X400", true);
                        } else if v.has_tensor() {
                            if let Some(id) = self.id(p.name_pos) {
                                let old = self.observed.get(&id).cloned();
                                self.observed.insert(id, old.map(|old| self.merge(old, v.clone())).unwrap_or_else(|| v.clone()));
                            }
                        }
                    }
                }
                let v = f.returns.as_ref().map(|t| self.annotation(t)).filter(Value::has_tensor)
                    .or_else(|| self.results.get(&f.scope).filter(|v| v.has_tensor()).cloned())
                    .unwrap_or_else(|| self.fallback(whole));
                let v = substitute(&namespace(&v, "$call:"), &self.solver);
                self.solver = saved;
                return v;
            }
        }
        let builtin = self.hir.resolution.builtins.get(&func.pos).copied();
        let mut expressions: Vec<&Expr> = args.iter().collect();
        let name = if let ExprKind::Attr { obj, name, .. } = &func.kind {
            let v = self.expr(obj);
            if v.tensor().is_some() { av.insert(0, v); expressions.insert(0, obj); Some(name.as_str()) } else { builtin }
        } else { builtin };
        let Some(name) = name else {
            // AD factories preserve the first argument's record/tensor shape.
            if let ExprKind::Call { func, .. } = &func.kind {
                if let Some(n) = self.hir.resolution.builtins.get(&func.pos) {
                    if *n == "value_and_grad" && !av.is_empty() { return Value::Tuple(vec![Value::Plain(Ty::Float), av[0].clone()]); }
                    if *n == "grad" && !av.is_empty() { return av[0].clone(); }
                }
            }
            self.expr(func); return self.fallback(whole);
        };
        if matches!(name, "grad" | "value_and_grad") {
            if let Some(first) = args.first() {
                if let Some(id) = self.id(first.pos) {
                    if let Some(f) = self.functions.get(&id) {
                        if let Some(Value::Tensor(t)) = self.results.get(&f.scope).cloned().or_else(|| f.returns.as_ref().map(|t| self.annotation(t))) {
                            if t.dims.as_ref().is_some_and(|d| !d.is_empty()) {
                                self.emit("X405", first.pos, "grad requires a scalar loss", &TensorShape { dtype: t.dtype.clone(), dims: Some(vec![]) }, &t,
                                    Some(self.fix("X405", first.pos, format!("lambda p: sum({}(p))", self.text(first.pos)), "reduce the loss to a scalar")));
                            }
                        }
                    }
                }
            }
            return self.fallback(whole);
        }
        if matches!(name, "sgd" | "adam" | "clip_grad_norm" | "adam_state") && !av.is_empty() {
            if name == "adam_state" {return self.fallback(whole);}
            return if name == "adam" { Value::Tuple(vec![av[0].clone(), av.get(2).cloned().unwrap_or(Value::Plain(Ty::Any))]) } else { av[0].clone() };
        }
        if name == "batches" {
            let size = kwargs.iter().find(|k| k.name.as_deref() == Some("size")).map(|k| self.dimension(&k.value)).unwrap_or(D::Fixed(64));
            let vs = av.iter().take(2).map(|v| if let Value::Tensor(t) = v {
                let mut t = t.clone(); if let Some(ds) = &mut t.dims { if !ds.is_empty() { ds[0] = size.clone(); } } Value::Tensor(t)
            } else { v.clone() }).collect();
            return Value::List(vec![Value::Tuple(vs)]);
        }
        let Some(sig) = tensors::signature(name) else { return self.fallback(whole); };
        // Tensor/scalar overload selection is driven by the resolved receiver and first argument.
        if matches!(name, "sum" | "min" | "max" | "abs") && av.first().or_else(|| kv.get("x")).and_then(Value::tensor).is_none() { return self.fallback(whole); }
        let get = |i: usize| -> Option<&Expr> { kwargs.iter().find(|k| k.name.as_deref() == sig.params.get(i).copied()).map(|k| &k.value).or_else(|| expressions.get(i).copied()) };
        let value = |i: usize| -> Option<&Value> { sig.params.get(i).and_then(|k| kv.get(k)).or_else(|| av.get(i)) };
        let x = value(0).and_then(Value::tensor).cloned().unwrap_or_else(TensorShape::unknown);
        let y = value(1).and_then(Value::tensor).cloned().unwrap_or_else(TensorShape::unknown);
        let mut out = x.clone();
        match sig.shape {
            ShapeRule::Construct => {
                let float_arange = name == "arange" && (0..3).any(|i| matches!(value(i), Some(Value::Plain(Ty::Float))));
                let default_dtype = match name { "arange" if float_arange => "f32", "randint" | "arange" => "i64", "tensor" => args.first().map(literal_dtype).unwrap_or("f32"), _ => "f32" };
                out.dtype = Some(self.dtype(kwargs.iter().find(|k| k.name.as_deref() == Some("dtype")).map(|k| &k.value).or_else(|| if !matches!(name, "zeros" | "ones" | "rand" | "randn") { sig.params.iter().position(|p| *p == "dtype").and_then(get) } else { None }), default_dtype));
                out.dims = match name {
                    "tensor" => get(0).and_then(|e| self.literal_shape(e)),
                    "zeros" | "ones" | "rand" | "randn" => {
                        if args.len() > 1 { Some(args.iter().map(|e| self.dimension(e)).collect()) } else { get(0).and_then(|e| self.dims(e)) }
                    }
                    "full" => get(0).and_then(|e| self.dims(e)),
                    "randint" => get(2).and_then(|e| self.dims(e)),
                    "eye" => get(0).map(|n| vec![self.dimension(n), get(1).filter(|e| !matches!(e.kind, ExprKind::None)).map(|m| self.dimension(m)).unwrap_or_else(|| self.dimension(n))]),
                    "linspace" => Some(vec![get(2).map(|e| self.dimension(e)).unwrap_or(D::Fixed(50))]),
                    "arange" => {
                        let start = get(1).map(|_| get(0).and_then(|e| self.integer(e))).unwrap_or(Some(0));
                        let stop = get(1).or_else(|| get(0)).and_then(|e| self.integer(e));
                        let step = get(2).map(|e| self.integer(e)).unwrap_or(Some(1));
                        Some(vec![match (start, stop, step) { (Some(a), Some(b), Some(s)) if s != 0 => D::Fixed(range_len(a, b, s)), _ => D::Unknown }])
                    }
                    _ => None,
                };
                if out.dims.as_ref().is_some_and(|ds| ds.iter().any(|d| matches!(d, D::Fixed(n) if *n < 0))) { self.emit("X400", whole.pos, "negative constructor dimension", &out, &TensorShape { dtype: out.dtype.clone(), dims: Some(vec![D::Unknown]) }, None); out.dims = None; }
            }
            ShapeRule::Preserve | ShapeRule::Cast => {
                if matches!(name, "softmax" | "log_softmax") { if let Some(ds) = &x.dims { self.axis(get(1), ds, false, whole.pos, -1); } }
                if name == "astype" { out.dtype = Some(self.dtype(get(1), "f32")); }
                if name == "tolist" { return self.fallback(whole); }
            }
            ShapeRule::Broadcast | ShapeRule::Matmul => {
                let offset = usize::from(name == "where");
                let a = value(offset).cloned().unwrap_or(Value::Tensor(x));
                let b = value(offset+1).cloned().unwrap_or(Value::Tensor(y));
                let l = get(offset).unwrap_or(whole); let r = get(offset+1).unwrap_or(whole);
                let result = self.binary(if sig.shape == ShapeRule::Matmul { BinOp::MatMul } else { BinOp::Add }, &a, &b, l, r, whole.pos);
                if name == "where" { if let Some(c) = value(0).and_then(Value::tensor) { if let Some(t) = result.tensor() { let mut c = c.clone(); c.dtype = t.dtype.clone(); self.broadcast(&c, t, get(0).unwrap_or(whole), l, whole.pos); } } }
                return result;
            }
            ShapeRule::Reduce => {
                let keep = get(2).is_some_and(|e| matches!(e.kind, ExprKind::Bool(true)));
                let full = get(1).is_none_or(|e| matches!(e.kind, ExprKind::None));
                let dtype = if matches!(name, "argmax" | "argmin") { "i64" } else { x.dtype.as_deref().unwrap_or("f32") };
                if full && !keep { return Value::Plain(if matches!(dtype, "i32" | "i64" | "bool") { Ty::Int } else { Ty::Float }); }
                out.dtype = Some(dtype.into());
                out.dims = if let Some(ds) = &x.dims {
                    if full { Some(vec![D::Fixed(1); ds.len()]) }
                    else { self.axis(get(1), ds, false, whole.pos, 0).map(|axis| { let mut ds = ds.clone(); if keep { ds[axis] = D::Fixed(1); } else { ds.remove(axis); } ds }) }
                } else { None };
            }
            ShapeRule::Reshape => {
                out.dims = if expressions.len() > 2 && !matches!(get(1).map(|e| &e.kind), Some(ExprKind::Tuple(_) | ExprKind::List(_))) { Some(expressions[1..].iter().map(|e| self.dimension(e)).collect()) } else { get(1).and_then(|e| self.dims(e)) };
                if let (Some(old), Some(new)) = (&x.dims, &mut out.dims) {
                    let infer = new.iter().filter(|d| **d == D::Fixed(-1)).count();
                    let mut bad = infer > 1 || new.iter().any(|d| matches!(d, D::Fixed(n) if *n < -1));
                    if infer == 1 {
                        let total = D::product(old.clone()); let known = D::product(new.iter().filter(|d| **d != D::Fixed(-1)).cloned());
                        let dim = quotient(&total, &known);
                        if dim.is_none() && matches!((&total, &known), (D::Fixed(_), D::Fixed(_))) { bad = true; }
                        if let Some(i) = new.iter().position(|d| *d == D::Fixed(-1)) { new[i] = dim.unwrap_or(D::Unknown); }
                    } else { bad |= self.solver.equate_product(D::product(new.clone()), D::product(old.clone())) == Proof::Different; }
                    if bad {
                        self.emit("X408", whole.pos, "reshape changes the element count", &x, &out, get(1).map(|e| self.fix("X408", e.pos, "(-1,)", "infer the flattened size"))); out.dims = None;
                    }
                }
            }
            ShapeRule::Transpose => {
                if let Some(ds) = &x.dims {
                    if let Some(e) = get(1).filter(|e| !matches!(e.kind, ExprKind::None)) {
                        let axes = match &e.kind { ExprKind::Tuple(es) | ExprKind::List(es) => Some(es.iter().map(|e| self.axis(Some(e), ds, false, whole.pos, 0)).collect::<Option<Vec<_>>>()), _ => None }.flatten();
                        if let Some(axes) = axes.filter(|v| v.len() == ds.len() && { let mut v = v.clone(); v.sort(); v.dedup(); v.len() == ds.len() }) { out.dims = Some(axes.iter().map(|i| ds[*i].clone()).collect()); }
                        else { self.emit("X404", e.pos, "transpose axes must be a permutation", &x, &TensorShape { dtype: None, dims: Some(vec![]) }, Some(self.fix("X404", e.pos, format!("({})", (0..ds.len()).rev().map(|i| i.to_string()).collect::<Vec<_>>().join(", ")), "reverse the axes"))); out.dims = None; }
                    } else { let mut ds = ds.clone(); ds.reverse(); out.dims = Some(ds); }
                }
            }
            ShapeRule::Squeeze | ShapeRule::ExpandDims => {
                if let Some(ds) = &x.dims {
                    let mut new = ds.clone();
                    if sig.shape == ShapeRule::ExpandDims {
                        if let Some(axis) = self.axis(get(1), ds, true, whole.pos, 0) { new.insert(axis, D::Fixed(1)); out.dims = Some(new); } else { out.dims = None; }
                    } else if get(1).is_none_or(|e| matches!(e.kind, ExprKind::None)) { out.dims = Some(new.into_iter().filter(|d| *d != D::Fixed(1)).collect()); }
                    else if let Some(axis) = self.axis(get(1), ds, false, whole.pos, 0) {
                        if !matches!(ds[axis], D::Fixed(1) | D::Unknown) { self.emit("X400", whole.pos, "squeeze axis is not singleton", &x, &TensorShape { dtype: None, dims: Some(vec![D::Fixed(1)]) }, get(1).map(|e| self.fix("X400", e.pos, "None", "squeeze only singleton dimensions"))); out.dims = None; }
                        else { new.remove(axis); out.dims = Some(new); }
                    }
                }
            }
            ShapeRule::Concatenate | ShapeRule::Stack => {
                let xs = match value(0) { Some(Value::List(v) | Value::Tuple(v)) => v.clone(), _ => Vec::new() };
                if let Some(first) = xs.first().and_then(Value::tensor) {
                    out = first.clone();
                    if let Some(ds) = &first.dims {
                        if let Some(axis) = self.axis(get(1), ds, sig.shape == ShapeRule::Stack, whole.pos, 0) {
                            let mut dims = ds.clone(); let mut sizes = Vec::new(); let mut bad = false;
                            for v in &xs { if let Some(t) = v.tensor() {
                                self.check_dtype(first, t, get(0).unwrap_or(whole), whole.pos);
                                if let Some(other) = &t.dims {
                                    bad |= ds.len() != other.len() || ds.iter().zip(other).enumerate().any(|(i,(a,b))| (sig.shape == ShapeRule::Stack || i != axis) && self.solver.prove(a,b) == Proof::Different);
                                    if sig.shape == ShapeRule::Concatenate { sizes.push(other.get(axis).cloned().unwrap_or(D::Unknown)); }
                                } else { bad = true; }
                                if bad { self.emit("X400", whole.pos, "container tensor shapes differ", first, t, None); }
                            }}
                            if bad { out.dims = None; } else {
                                if sig.shape == ShapeRule::Stack { dims.insert(axis, D::Fixed(xs.len() as i64)); }
                                else { dims[axis] = sizes.iter().try_fold(0i64, |a,d| if let D::Fixed(n) = d { a.checked_add(*n) } else { None }).map(D::Fixed).unwrap_or(D::Unknown); }
                                out.dims = Some(dims);
                            }
                        }
                    }
                }
            }
            ShapeRule::Rearrange => {
                if let (Some(ds), Some(pattern)) = (&x.dims, get(1)) {
                    if let ExprKind::Str { value, .. } = &pattern.kind {
                        let sizes: BTreeMap<String,D> = kwargs.iter().filter_map(|k| k.name.as_ref().filter(|n| !sig.params.contains(&n.as_str())).map(|n| (n.clone(), self.dimension(&k.value)))).collect();
                        match rearrange::infer(ds, value, &sizes, &mut self.solver) {
                            Ok(ds) => out.dims = Some(ds),
                            Err(msg) => {
                                let target = TensorShape { dtype: x.dtype.clone(), dims: Some(vec![D::Symbol(value.clone())]) };
                                let identity = (0..ds.len()).map(|i| format!("D{i}")).collect::<Vec<_>>().join(" ");
                                self.emit("X409", pattern.pos, &msg, &x, &target, Some(self.fix("X409", pattern.pos, format!("\"{identity} -> {identity}\""), "use each axis once"))); out.dims = None;
                            }
                        }
                    }
                }
            }
            ShapeRule::Scalar => {
                if name == "mse" {
                    self.check_dtype(&x, &y, get(1).unwrap_or(whole), whole.pos);
                    self.broadcast(&x, &y, get(0).unwrap_or(whole), get(1).unwrap_or(whole), whole.pos);
                } else if name == "cross_entropy" {
                    if let (Some(ds), Some(labels)) = (&x.dims, &y.dims) {
                        let expected = if matches!(y.dtype.as_deref(), Some("i32" | "i64")) { ds.get(..ds.len().saturating_sub(1)).unwrap_or(&[]).to_vec() } else { ds.clone() };
                        if ds.is_empty() || labels.len() != expected.len() || expected.iter().zip(labels).any(|(a,b)| self.solver.prove(a,b) == Proof::Different) {
                            self.emit("X400", whole.pos, "cross_entropy logits and labels have incompatible shapes", &x, &y, None);
                        }
                    }
                } else if name == "item" && x.dims.as_ref().is_some_and(|d| matches!(D::product(d.clone()), D::Fixed(n) if n != 1)) {
                    self.emit("X400", whole.pos, "item requires one element", &x, &TensorShape { dtype: x.dtype.clone(), dims: Some(vec![]) }, Some(self.fix("X400", whole.pos, format!("sum({})", self.text(get(0).unwrap_or(whole).pos)), "reduce to a scalar")));
                }
                return Value::Plain(if name == "item" && matches!(x.dtype.as_deref(), Some("i32" | "i64" | "bool")) { Ty::Int } else { Ty::Float });
            }
            ShapeRule::OneHot => {
                out.dtype = Some("f32".into());
                if let Some(ds) = &mut out.dims { ds.push(get(1).map(|e| self.dimension(e)).unwrap_or(D::Unknown)); }
            }
            ShapeRule::Load => {
                if name == "save_npy" { return Value::Plain(Ty::None); }
                if name == "load_json" { return self.fallback(whole); }
                out = TensorShape { dtype: if name == "load_csv" { Some(self.dtype(get(1), "f32")) } else { None }, dims: None };
            }
        }
        Value::Tensor(out)
    }
    fn axis(&mut self, e: Option<&Expr>, ds: &[D], insert: bool, p: Pos, default: i64) -> Option<usize> {
        if ds.contains(&D::Leading) { return None; }
        let rank = ds.len() as i64 + i64::from(insert);
        let n = if let Some(e) = e {
            if let ExprKind::Name(name) | ExprKind::Str { value: name, .. } = &e.kind {
                if let Some(i) = ds.iter().position(|d| matches!(d, D::Symbol(_) if d.to_string() == *name)) {
                    if ds.iter().filter(|d| matches!(d, D::Symbol(_) if d.to_string() == *name)).count() == 1 {
                        if self.report { self.analysis.named_axes.insert(e.pos, i as i64); }
                        return Some(i);
                    }
                }
                if named_axis(e) || matches!(e.kind, ExprKind::Str { .. }) {
                    self.emit("X404", e.pos, &format!("unknown or ambiguous axis `{name}`"), &TensorShape { dtype: None, dims: Some(ds.to_vec()) }, &TensorShape { dtype: None, dims: Some(vec![D::Symbol(name.clone())]) }, Some(self.fix("X404", e.pos, "0", "select a valid axis"))); return None;
                }
            }
            self.integer(e)?
        } else { default };
        let i = if n < 0 { rank + n } else { n };
        if i < 0 || i >= rank {
            self.emit("X404", e.map(|e| e.pos).unwrap_or(p), "axis outside tensor rank", &TensorShape { dtype: None, dims: Some(ds.to_vec()) }, &TensorShape { dtype: None, dims: Some(vec![D::Fixed(n)]) }, e.map(|e| self.fix("X404", e.pos, "0", "select a valid axis"))); None
        } else { Some(i as usize) }
    }
    fn literal_shape(&mut self, e: &Expr) -> Option<Vec<D>> {
        match &e.kind {
            ExprKind::List(es) | ExprKind::Tuple(es) => {
                let mut out = vec![D::Fixed(es.len() as i64)];
                let mut inner: Option<Vec<D>> = None;
                for e in es {
                    let shape = self.literal_shape(e)?;
                    if let Some(old) = &inner {
                        if *old != shape {
                            self.emit("X400", e.pos, "ragged tensor literal", &TensorShape { dtype: None, dims: Some(old.clone()) }, &TensorShape { dtype: None, dims: Some(shape) }, None); return None;
                        }
                    } else { inner = Some(shape); }
                }
                out.extend(inner.unwrap_or_default()); Some(out)
            }
            ExprKind::Comp { elt, gens, .. } => {
                let mut ds = Vec::new();
                for g in gens {
                    let len = if let ExprKind::Call { func, args, .. } = &g.iter.kind {
                        if matches!(&func.kind, ExprKind::Name(n) if n == "range") {
                            let (a,b,s) = match args.as_slice() { [b] => (Some(0), self.integer(b), Some(1)), [a,b] => (self.integer(a), self.integer(b), Some(1)), [a,b,s] => (self.integer(a), self.integer(b), self.integer(s)), _ => (None,None,None) };
                            match (a,b,s) { (Some(a),Some(b),Some(s)) if s != 0 => D::Fixed(range_len(a,b,s)), _ => D::Unknown }
                        } else { D::Unknown }
                    } else { D::Unknown };
                    ds.push(if g.conds.is_empty() { len } else { D::Unknown });
                }
                ds.extend(self.literal_shape(elt).unwrap_or_default()); Some(ds)
            }
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::Unary { .. } | ExprKind::Binary { .. } => Some(vec![]),
            _ => match self.expr(e) {
                Value::Tensor(t) => t.dims,
                Value::Plain(t) => type_literal_shape(&t),
                Value::List(vs) => { let mut ds = vec![D::Fixed(vs.len() as i64)]; if let Some(v) = vs.first() { ds.extend(type_literal_shape(&v.ty(e.pos))?); } Some(ds) },
                Value::Tuple(vs) => { let mut ds = vec![D::Fixed(vs.len() as i64)]; if let Some(v) = vs.first() { ds.extend(type_literal_shape(&v.ty(e.pos))?); } Some(ds) },
                _ => None,
            },
        }
    }
    fn index(&mut self, t: &TensorShape, index: &Expr, iv: &Value, p: Pos) -> Value {
        let Some(ds) = &t.dims else { return Value::Tensor(t.clone()); };
        if ds.contains(&D::Leading) { return Value::Tensor(TensorShape { dtype: t.dtype.clone(), dims: None }); }
        if let Some(it) = iv.tensor() {
            if it.dtype.as_deref() == Some("bool") {
                if let Some(mask) = &it.dims {
                    let whole = mask.len() == ds.len();
                    let expected = if whole {ds.as_slice()} else {&ds[..ds.len().min(1)]};
                    if mask.len() != expected.len() || mask.iter().zip(expected).any(|(a,b)|self.solver.prove(a,b)==Proof::Different) {self.emit("X400",p,"boolean mask shape differs from indexed tensor",t,it,None);return Value::Tensor(TensorShape::unknown());}
                    let mut dims=vec![D::Unknown]; if !whole {dims.extend_from_slice(&ds[1..]);}
                    return Value::Tensor(TensorShape{dtype:t.dtype.clone(),dims:Some(dims)});
                }
            } else if let Some(indices)=&it.dims {
                let mut dims=indices.clone(); dims.extend_from_slice(&ds[ds.len().min(1)..]);
                return Value::Tensor(TensorShape{dtype:t.dtype.clone(),dims:Some(dims)});
            }
            return Value::Tensor(TensorShape{dtype:t.dtype.clone(),dims:None});
        }
        let mut indices = match &index.kind { ExprKind::Tuple(es) => es.iter().collect::<Vec<_>>(), _ => vec![index] };
        let consuming = indices.iter().filter(|e| !matches!(e.kind, ExprKind::None | ExprKind::Ellipsis)).count();
        if consuming > ds.len() { self.emit("X400", p, "too many tensor indices", t, &TensorShape { dtype: None, dims: Some(vec![D::Unknown; consuming]) }, None); return Value::Tensor(TensorShape::unknown()); }
        if let Some(i) = indices.iter().position(|e| matches!(e.kind, ExprKind::Ellipsis)) {
            if indices.iter().filter(|e| matches!(e.kind, ExprKind::Ellipsis)).count() > 1 { self.emit("X400", p, "multiple indexing ellipses", t, t, None); return Value::Tensor(TensorShape::unknown()); }
            let count = ds.len() - consuming;
            indices.splice(i..i+1, std::iter::repeat_n(&SLICE, count));
        }
        let mut out = Vec::new(); let mut axis = 0;
        for e in indices {
            if matches!(e.kind, ExprKind::None) { out.push(D::Fixed(1)); continue; }
            let d = ds.get(axis).cloned().unwrap_or(D::Unknown); axis += 1;
            match &e.kind {
                ExprKind::Slice { lo, hi, step } => {
                    let s = step.as_ref().map(|e| self.integer(e)).unwrap_or(Some(1));
                    if s == Some(0) { self.emit("X404", e.pos, "slice step cannot be zero", t, t, step.as_ref().map(|e| self.fix("X404", e.pos, "1", "use a nonzero slice step"))); out.push(D::Unknown); }
                    else if lo.is_none() && hi.is_none() && matches!(s,Some(1)|Some(-1)) { out.push(d); }
                    else if let (D::Fixed(n),Some(s)) = (&d,s) {
                        let lo_v = lo.as_ref().map(|e| self.integer(e)); let hi_v = hi.as_ref().map(|e| self.integer(e));
                        if lo_v == Some(None) || hi_v == Some(None) { out.push(D::Unknown); }
                        else { out.push(D::Fixed(slice_len(*n, lo_v.flatten(), hi_v.flatten(), s))); }
                    } else { out.push(D::Unknown); }
                }
                _ => {
                    if let Some(it) = self.hir.expressions.get(&e.pos).and_then(|t| if let Ty::Tensor { shape, .. } = t { Some(shape) } else { None }) {
                        out.push(D::Unknown); if it.as_ref().is_some_and(|s| s.len() > 1) { out.extend(std::iter::repeat_n(D::Unknown, it.as_ref().unwrap().len()-1)); }
                    }
                }
            }
        }
        out.extend_from_slice(&ds[axis.min(ds.len())..]);
        if out.is_empty() { Value::Plain(match t.dtype.as_deref() { Some("i32" | "i64") => Ty::Int, Some("bool") => Ty::Bool, _ => Ty::Float }) }
        else { Value::Tensor(TensorShape { dtype: t.dtype.clone(), dims: Some(out) }) }
    }
}
static SLICE: Expr = Expr { kind: ExprKind::Slice { lo: None, hi: None, step: None }, pos: Pos { line:0, col:0, end_line:0, end_col:0 } };
fn range_len(a: i64, b: i64, s: i64) -> i64 {
    let (a,b,s) = (i128::from(a),i128::from(b),i128::from(s));
    let n = if s > 0 { ((b-a+s-1)/s).max(0) } else { ((a-b-s-1)/(-s)).max(0) };
    n.try_into().unwrap_or(i64::MAX)
}
fn slice_len(n: i64, lo: Option<i64>, hi: Option<i64>, step: i64) -> i64 {
    let clamp = |i: i64| { let i = if i < 0 { i.saturating_add(n) } else { i }; i.clamp(if step < 0 {-1} else {0}, if step < 0 {n-1} else {n}) };
    range_len(lo.map(clamp).unwrap_or(if step < 0 {n-1} else {0}), hi.map(clamp).unwrap_or(if step < 0 {-1} else {n}), step)
}
fn literal_dtype(e: &Expr) -> &'static str {
    match &e.kind { ExprKind::List(es) | ExprKind::Tuple(es) => { if es.iter().any(|e| literal_dtype(e) == "f32") { "f32" } else if es.iter().all(|e| literal_dtype(e) == "bool") { "bool" } else { "i64" } }, ExprKind::Int(_) => "i64", ExprKind::Bool(_) => "bool", _ => "f32" }
}
fn type_literal_shape(t: &Ty) -> Option<Vec<D>> {
    match t {
        Ty::List(t) | Ty::TupleOf(t) => { let mut ds = vec![D::Unknown]; ds.extend(type_literal_shape(t)?); Some(ds) },
        Ty::Tuple(ts) => { let mut ds = vec![D::Fixed(ts.len() as i64)]; if let Some(t) = ts.first() { ds.extend(type_literal_shape(t)?); } Some(ds) },
        Ty::Int | Ty::Float | Ty::Bool => Some(vec![]),
        _ => None,
    }
}
fn namespace(v: &Value, prefix: &str) -> Value { map_dims(v, &|d| match d { D::Symbol(n) => D::Symbol(format!("{prefix}{n}")), D::Product(ds) => D::product(ds.iter().map(|d| ns_dim(d,prefix))), _ => d.clone() }) }
fn scope_records(v: &Value, prefix: &str) -> Value {
    match v {
        Value::Record(n,fs) => Value::Record(n.clone(),fs.iter().map(|(n,v)| (n.clone(),if matches!(v,Value::Record(..)|Value::Tuple(_)) { scope_records(v,&format!("{prefix}{n}::")) } else { namespace(v,prefix) })).collect()),
        Value::Tuple(vs) => Value::Tuple(vs.iter().enumerate().map(|(i,v)|scope_records(v,&format!("{prefix}{i}::"))).collect()),
        _ => v.clone(),
    }
}
fn ns_dim(d: &D, prefix: &str) -> D { match d { D::Symbol(n) => D::Symbol(format!("{prefix}{n}")), D::Product(ds) => D::product(ds.iter().map(|d| ns_dim(d,prefix))), _ => d.clone() } }
fn substitute(v: &Value, solver: &DimSolver) -> Value { map_dims(v, &|d| clean_dim(&solver.resolve(d))) }
fn clean_dim(d: &D) -> D { match d { D::Symbol(n) => D::Symbol(n.strip_prefix("$actual:").or_else(|| n.strip_prefix("$call:")).unwrap_or(n).into()), D::Product(ds) => D::product(ds.iter().map(clean_dim)), _ => d.clone() } }
fn map_dims(v: &Value, f: &impl Fn(&D)->D) -> Value {
    match v { Value::Tensor(t) => Value::Tensor(TensorShape { dtype: t.dtype.clone(), dims: t.dims.as_ref().map(|ds| ds.iter().map(f).collect()) }), Value::Record(n,fs) => Value::Record(n.clone(),fs.iter().map(|(n,v)| (n.clone(),map_dims(v,f))).collect()), Value::Tuple(vs) => Value::Tuple(vs.iter().map(|v| map_dims(v,f)).collect()), _ => v.clone() }
}
fn quotient(a: &D, b: &D) -> Option<D> {
    if a == b && *b != D::Fixed(0) { return Some(D::Fixed(1)); }
    if let (D::Fixed(a), D::Fixed(b)) = (a,b) { return if *b != 0 && a % b == 0 { Some(D::Fixed(a/b)) } else { None }; }
    let mut as_ = if let D::Product(ds) = a { ds.clone() } else { vec![a.clone()] };
    let bs = if let D::Product(ds) = b { ds.clone() } else { vec![b.clone()] };
    for d in bs { if d == D::Fixed(1) { continue; } let i = as_.iter().position(|a| *a == d)?; as_.remove(i); }
    Some(D::product(as_))
}
fn rewrite_block(body: &mut [Stmt], axes: &HashMap<Pos,i64>) {
    for s in body { match &mut s.kind {
        StmtKind::Bind { value, .. } | StmtKind::Expr(value) | StmtKind::Del(value) | StmtKind::Fail(value) => rewrite_expr(value,axes),
        StmtKind::Assign { target, value } | StmtKind::AugAssign { target, value, .. } => { rewrite_expr(target,axes); rewrite_expr(value,axes); },
        StmtKind::Return(Some(e)) => rewrite_expr(e,axes),
        StmtKind::Assert { cond, message } => { rewrite_expr(cond,axes); if let Some(e) = message { rewrite_expr(e,axes); } },
        StmtKind::Fn { params, body, .. } => { for p in params { if let Some(e) = &mut p.default { rewrite_expr(e,axes); } } rewrite_block(body,axes); },
        StmtKind::Record { fields, .. } => for p in fields { if let Some(e) = &mut p.default { rewrite_expr(e,axes); } },
        StmtKind::Test { body, .. } => rewrite_block(body,axes),
        StmtKind::For { iter, body, .. } => { rewrite_expr(iter,axes); rewrite_block(body,axes); },
        StmtKind::While { cond, body } => { rewrite_expr(cond,axes); rewrite_block(body,axes); },
        StmtKind::If { arms, otherwise } => { for arm in arms { rewrite_expr(&mut arm.cond,axes); rewrite_block(&mut arm.body,axes); } if let Some(body) = otherwise { rewrite_block(body,axes); } },
        _ => {}
    }}
}
fn rewrite_expr(e: &mut Expr, axes: &HashMap<Pos,i64>) {
    if let Some(n) = axes.get(&e.pos) { e.kind = ExprKind::Int(*n); return; }
    match &mut e.kind {
        ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => rewrite_expr(operand,axes),
        ExprKind::Binary { left, right, .. } => { rewrite_expr(left,axes); rewrite_expr(right,axes); },
        ExprKind::Call { func, args, kwargs } => { rewrite_expr(func,axes); for e in args { rewrite_expr(e,axes); } for k in kwargs { rewrite_expr(&mut k.value,axes); } },
        ExprKind::Attr { obj, .. } => rewrite_expr(obj,axes),
        ExprKind::Index { obj, index } => { rewrite_expr(obj,axes); rewrite_expr(index,axes); },
        ExprKind::Tuple(es) | ExprKind::List(es) | ExprKind::Set(es) | ExprKind::BoolOp { values: es, .. } => for e in es { rewrite_expr(e,axes); },
        ExprKind::Compare { first, rest, .. } => { rewrite_expr(first,axes); for e in rest { rewrite_expr(e,axes); } },
        ExprKind::IfExp { cond, then, other } => { rewrite_expr(cond,axes); rewrite_expr(then,axes); rewrite_expr(other,axes); },
        ExprKind::Lambda { params, body } => { for p in params { if let Some(e) = &mut p.default { rewrite_expr(e,axes); } } rewrite_expr(body,axes); },
        ExprKind::Slice { lo, hi, step } => for e in [lo,hi,step].into_iter().flatten() { rewrite_expr(e,axes); },
        ExprKind::Dict(es) => for e in es { match e { DictItem::Pair(a,b) => { rewrite_expr(a,axes); rewrite_expr(b,axes); }, DictItem::Spread(e) => rewrite_expr(e,axes) } },
        ExprKind::Comp { elt, gens, .. } => { rewrite_expr(elt,axes); rewrite_gens(gens,axes); },
        ExprKind::DictComp { key, value, gens } => { rewrite_expr(key,axes); rewrite_expr(value,axes); rewrite_gens(gens,axes); },
        ExprKind::FStr { parts, .. } => rewrite_fparts(parts,axes),
        _ => {}
    }
}
fn rewrite_gens(gens: &mut [CompFor], axes: &HashMap<Pos,i64>) { for g in gens { rewrite_expr(&mut g.iter,axes); for e in &mut g.conds { rewrite_expr(e,axes); } } }
fn rewrite_fparts(ps: &mut [FPart], axes: &HashMap<Pos,i64>) { for p in ps { if let FPart::Field(f) = p { rewrite_expr(&mut f.expr,axes); if let Some(FSpec::Dynamic(ps)) = &mut f.spec { rewrite_fparts(ps,axes); } } } }
