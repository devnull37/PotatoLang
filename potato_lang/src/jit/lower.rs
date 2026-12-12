use crate::yukon::{
    ast as a,
    hir::{Hir, Ty as H},
    resolver::{BindingId, BindingKind},
    TypedProgram,
};
use ptl_jit::{ir as i, ir::build as b};
use std::collections::{HashMap, HashSet, VecDeque};
use std::{fmt, rc::Rc};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LowerError {
    pub at: a::Pos,
    pub reason: String,
}
impl fmt::Display for LowerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.at.line, self.at.col, self.reason)
    }
}
impl std::error::Error for LowerError {}
type R<T> = Result<T, LowerError>;
fn unsupported<T>(at: a::Pos, reason: impl Into<String>) -> R<T> {
    Err(LowerError {
        at,
        reason: reason.into(),
    })
}

#[derive(Debug, Clone)]
pub struct Fallback {
    pub binding: BindingId,
    pub name: String,
    pub error: LowerError,
}
/// A concrete typed runtime import. Its machine signature is `module.hosts[id]`.
#[derive(Debug, Clone)]
pub struct HostBinding {
    pub id: i::HostId,
    pub operation: String,
    /// M6 resolves tensor imports before execution; hot hosts bypass builtin lookup.
    pub tensor: Option<super::tensors::TensorPlan>,
}
/// Entry metadata, separate from the typed body: direct native calls do no tag checking.
#[derive(Debug, Clone)]
pub struct EntryStub {
    pub function: i::FuncId,
    pub binding: BindingId,
    pub name: String,
    pub at: a::Pos,
    pub params: Vec<(String, H, a::Pos)>,
    pub returns: H,
    /// F9 entry contracts projected onto native parameter indices.
    pub shape_guards: Vec<(usize, crate::yukon::shapes::ShapeGuard)>,
    pub(crate) record_types: Rc<HashMap<i::RecId, Vec<H>>>,
}
#[derive(Debug)]
pub struct Lowered {
    pub module: i::Module,
    pub entries: Vec<EntryStub>,
    pub fallback: Vec<Fallback>,
    pub hosts: Vec<HostBinding>,
    /// Runtime-owned string constants: these must live as long as the compiled code.
    pub constants: boundary::Constants,
}
use super::boundary;
impl Lowered {
    pub fn entry(&self, name: &str) -> Option<&EntryStub> {
        self.entries.iter().find(|e| e.name == name)
    }
    pub fn coverage(&self) -> (usize, usize) {
        (self.entries.len(), self.entries.len() + self.fallback.len())
    }
}
/// Refuse an invalid checked program; warnings do not inhibit native compilation.
pub fn lower_checked(checked: &TypedProgram) -> R<Lowered> {
    if let Some(d) = checked.diags.iter().find(|d| d.is_error()) {
        return unsupported(
            a::Pos::default(),
            format!("cannot lower an invalid program: {} {}", d.code, d.msg),
        );
    }
    lower_hir(&checked.hir)
}

struct Types<'h> {
    hir: &'h Hir,
    module: i::Module,
    records: HashMap<String, i::Ty>,
    building: HashSet<String>,
    definitions: HashMap<&'h str, &'h [a::Param]>,
    tuples: HashMap<Vec<i::Ty>, i::Ty>,
    none_ty: Option<i::Ty>,
    record_types: HashMap<i::RecId, Vec<H>>,
    hosts: Vec<HostBinding>,
    constants: boundary::Constants,
    globals: HashMap<BindingId, &'h a::Expr>,
}
impl<'h> Types<'h> {
    fn new(hir: &'h Hir) -> Self {
        let mut definitions = HashMap::new();
        let mut globals = HashMap::new();
        for s in &hir.program.body {
            match &s.kind {
                a::StmtKind::Record { name, fields, .. } => {
                    definitions.insert(name.as_str(), fields.as_slice());
                }
                a::StmtKind::Bind {
                    mutable: false,
                    target: a::Target::Name(_, p),
                    value,
                    ..
                } if literal(value) => {
                    if let Some(&id) = hir.resolution.references.get(p) {
                        globals.insert(id, value);
                    }
                }
                _ => {}
            }
        }
        Self {
            hir,
            module: i::Module::new(),
            records: HashMap::new(),
            building: HashSet::new(),
            definitions,
            tuples: HashMap::new(),
            none_ty: None,
            record_types: HashMap::new(),
            hosts: Vec::new(),
            constants: boundary::Constants::default(),
            globals,
        }
    }
    fn ty(&mut self, t: &H, at: a::Pos) -> R<i::Ty> {
        Ok(match t {
            H::Int => i::Ty::I64,
            H::Float => i::Ty::F64,
            H::Bool => i::Ty::Bool,
            H::None => match self.none_ty {
                Some(t) => t,
                None => {
                    let t = self.module.record_type("$none", &[]);
                    self.none_ty = Some(t);
                    t
                }
            },
            H::List(el) => {
                let e = self.ty(el, at)?;
                self.module.list_of(e)
            }
            H::Optional(el) => {
                let e = self.ty(el, at)?;
                self.module.opt_of(e)
            }
            H::Tuple(ts) => self.tuple(ts, at)?,
            H::Record(n) => {
                if let Some(t) = self.records.get(n) {
                    return Ok(*t);
                }
                if !self.building.insert(n.clone()) {
                    return unsupported(
                        at,
                        "recursive record layouts require P3 forward record IDs",
                    );
                }
                let result: R<i::Ty> = (|| {
                    let Some(&fields) = self.definitions.get(n.as_str()) else {
                        return unsupported(at, format!("unknown record {n}"));
                    };
                    let mut fs = Vec::new();
                    let mut hs = Vec::new();
                    for p in fields {
                        let h = p.annotation.as_ref().map(annotation).unwrap_or(H::Any);
                        fs.push((p.name.as_str(), self.ty(&h, p.pos)?));
                        hs.push(h);
                    }
                    let t = self.module.record_type(n, &fs);
                    if let i::Ty::Rec(r) = t {
                        self.record_types.insert(r, hs);
                    }
                    Ok(t)
                })();
                self.building.remove(n);
                let t = result?;
                self.records.insert(n.clone(), t);
                t
            }
            H::Str => self.module.handle_type("str"),
            H::Dict(k, v) if k.is_concrete() && v.is_concrete() => {
                self.ty(k, at)?;
                self.ty(v, at)?;
                self.module.handle_type(&t.to_string())
            }
            H::Set(e) if e.is_concrete() => {
                self.ty(e, at)?;
                self.module.handle_type(&t.to_string())
            }
            H::Tensor {
                dtype: Some(d),
                shape: Some(ds),
            } if ds.len() <= 8 && !ds.iter().any(|d| matches!(d.kind, a::DimKind::Ellipsis)) => {
                let dtype = match d.as_str() {
                    "f32" => i::DType::F32,
                    "f64" => i::DType::F64,
                    "i32" => i::DType::I32,
                    "i64" => i::DType::I64,
                    "bool" => i::DType::Bool,
                    _ => return unsupported(at, "unknown tensor dtype"),
                };
                i::Ty::Tensor(dtype, ds.len() as u8)
            }
            _ => return unsupported(at, format!("type {t} has no fully typed P3 representation")),
        })
    }
    fn tuple(&mut self, ts: &[H], at: a::Pos) -> R<i::Ty> {
        let fields = ts.iter().map(|t| self.ty(t, at)).collect::<R<Vec<_>>>()?;
        if let Some(t) = self.tuples.get(&fields) {
            return Ok(*t);
        }
        let names = (0..fields.len()).map(|i| i.to_string()).collect::<Vec<_>>();
        let fs = names
            .iter()
            .zip(&fields)
            .map(|(n, t)| (n.as_str(), *t))
            .collect::<Vec<_>>();
        let t = self
            .module
            .record_type(&format!("$tuple{}", self.tuples.len()), &fs);
        self.tuples.insert(fields, t);
        Ok(t)
    }
    fn host(&mut self, op: &str, args: &[i::Ty], ret: Option<i::Ty>, at: a::Pos) -> R<i::HostId> {
        if !args
            .iter()
            .chain(ret.iter())
            .all(|t| !matches!(t, i::Ty::Rec(_) | i::Ty::Opt(_)))
        {
            return unsupported(
                at,
                format!("runtime call {op} needs a multi-slot host ABI (P3 supports single slots)"),
            );
        }
        let name = format!(
            "ptl_rt::{op}({})->{}",
            args.iter()
                .map(|t| self.module.ty_name(*t))
                .collect::<Vec<_>>()
                .join(","),
            ret.map(|t| self.module.ty_name(t))
                .unwrap_or_else(|| "None".into())
        );
        let id = self.module.import_host(&name, args, ret);
        if self.hosts.len() <= id.0 as usize {
            self.hosts.push(HostBinding {
                id,
                operation: op.into(),
                tensor: None,
            });
        }
        Ok(id)
    }
}
fn literal(e: &a::Expr) -> bool {
    match &e.kind {
        a::ExprKind::Int(_)
        | a::ExprKind::Float(_)
        | a::ExprKind::Bool(_)
        | a::ExprKind::Str { .. }
        | a::ExprKind::None => true,
        a::ExprKind::Tuple(es) | a::ExprKind::List(es) => es.iter().all(literal),
        a::ExprKind::Unary { operand, .. } => literal(operand),
        _ => false,
    }
}
fn annotation(t: &a::Type) -> H {
    match &t.kind {
        a::TypeKind::Name(n) => match n.as_str() {
            "int" => H::Int,
            "float" => H::Float,
            "bool" => H::Bool,
            "str" => H::Str,
            "Any" => H::Any,
            "None" => H::None,
            _ => H::Record(n.clone()),
        },
        a::TypeKind::None => H::None,
        a::TypeKind::Apply { name, args } => {
            let ts = args.iter().map(annotation).collect::<Vec<_>>();
            match (name.as_str(), ts.as_slice()) {
                ("list", [t]) => H::list(t.clone()),
                ("dict", [k, v]) => H::Dict(Box::new(k.clone()), Box::new(v.clone())),
                ("set", [t]) => H::Set(Box::new(t.clone())),
                ("tuple", _) => H::Tuple(ts),
                _ => H::Any,
            }
        }
        a::TypeKind::Union(ts) if ts.len() == 2 => H::optional(
            ts.iter()
                .map(annotation)
                .find(|t| *t != H::None)
                .unwrap_or(H::None),
        ),
        a::TypeKind::Tensor { dtype, shape } => H::Tensor {
            dtype: dtype.as_ref().and_then(|t| {
                if let a::TypeKind::Name(n) = &t.kind {
                    Some(n.clone())
                } else {
                    None
                }
            }),
            shape: shape.clone(),
        },
        _ => H::Any,
    }
}

struct Decl<'h> {
    binding: BindingId,
    stmt: &'h a::Stmt,
    params: &'h [a::Param],
    body: &'h [a::Stmt],
    signature: &'h crate::yukon::hir::FunctionType,
}
/// Lower all fully typed top-level functions. A rejected callee rejects its callers transitively,
/// but unrelated functions still compile. The caller owns VM fallback and host registration.
/// A lowered Python-dialect `try` (only the VM can catch faults).
fn has_py_try(body: &[a::Stmt]) -> bool {
    body.iter().any(|s| match &s.kind {
        a::StmtKind::If { arms, otherwise } => {
            crate::vm::yukon::py_try_filter(arms).is_some()
                || arms.iter().any(|arm| has_py_try(&arm.body))
                || otherwise.as_deref().is_some_and(has_py_try)
        }
        a::StmtKind::While { body, .. } | a::StmtKind::For { body, .. } => has_py_try(body),
        _ => false,
    })
}
pub fn lower_hir(hir: &Hir) -> R<Lowered> {
    let mut types = Types::new(hir);
    let count = hir
        .program
        .body
        .iter()
        .filter(|s| matches!(s.kind, a::StmtKind::Fn { .. }))
        .count();
    types.module.funcs.reserve(count);
    let mut decls = Vec::with_capacity(count);
    let mut ids = HashMap::with_capacity(count);
    let mut fallback = Vec::new();
    for s in &hir.program.body {
        if let a::StmtKind::Fn {
            name,
            name_pos,
            params,
            body,
            ..
        } = &s.kind
        {
            let Some(&binding) = hir.resolution.references.get(name_pos) else {
                return unsupported(*name_pos, "missing resolved function binding");
            };
            let H::Function(sig) = &hir.bindings[binding] else {
                return unsupported(*name_pos, "missing function type");
            };
            let header = (|| {
                if has_py_try(body) {
                    return unsupported(s.pos, "Python try/except runs on the VM");
                }
                let mut f = i::Function::new(name, &[], None);
                f.n_params = params.len();
                f.locals.reserve(params.len());
                for (p, t) in params.iter().zip(&sig.params) {
                    f.locals.push(i::Local {
                        name: p.name.clone(),
                        ty: types.ty(t, p.pos)?,
                    });
                }
                f.ret = if sig.returns == H::None {
                    None
                } else {
                    Some(types.ty(&sig.returns, s.pos)?)
                };
                f.line = s.pos.line;
                Ok(f)
            })();
            match header {
                Ok(f) => {
                    let id = types.module.add(f);
                    ids.insert(binding, id);
                    decls.push(Decl {
                        binding,
                        stmt: s,
                        params,
                        body,
                        signature: sig,
                    });
                }
                Err(error) => fallback.push(Fallback {
                    binding,
                    name: name.clone(),
                    error,
                }),
            }
        }
    }
    let mut errors = vec![None; decls.len()];
    let mut deps = vec![Vec::new(); decls.len()];
    for (idx, d) in decls.iter().enumerate() {
        let id = i::FuncId(idx as u32);
        // Calls only need the predeclared signature while this body is under construction.
        // Move the real header instead of cloning its parameter names for each small function.
        let header = types.module.func(id);
        let signature = i::Function {
            name: String::new(),
            n_params: header.n_params,
            ret: header.ret,
            line: header.line,
            locals: header.locals[..header.n_params]
                .iter()
                .map(|l| i::Local {
                    name: String::new(),
                    ty: l.ty,
                })
                .collect(),
            body: Vec::new(),
        };
        let mut f = std::mem::replace(&mut types.module.funcs[idx], signature);
        let result = (|| {
            let scope = hir
                .resolution
                .scope_at
                .get(&d.stmt.pos)
                .copied()
                .ok_or_else(|| LowerError {
                    at: d.stmt.pos,
                    reason: "missing resolved function scope".into(),
                })?;
            let mut locals = Locals::default();
            for (k, p) in d.params.iter().enumerate() {
                let bid =
                    *hir.resolution
                        .references
                        .get(&p.name_pos)
                        .ok_or_else(|| LowerError {
                            at: p.pos,
                            reason: "missing parameter binding".into(),
                        })?;
                locals.insert(bid, i::LocalId(k as u32));
            }
            // Comprehension variables belong to child scopes, but their native
            // storage belongs to this function's frame too.
            for (bid, binding) in hir.resolution.bindings.iter().enumerate() {
                let mut owner = binding.scope;
                while owner != scope && owner != 0 {
                    owner = hir.resolution.scopes[owner].parent.unwrap_or(0);
                }
                if owner != scope { continue; }
                if locals.contains_key(&bid) {
                    continue;
                }
                // Function aliases are resolved directly at calls, not loaded as native values.
                if matches!(hir.bindings[bid], H::Function(_) | H::Builtin { .. }) {
                    continue;
                }
                let t = types.ty(&hir.bindings[bid], binding.pos)?;
                locals.insert(bid, f.local(&binding.name, t));
            }
            let mut cx = FunctionCx {
                types: &mut types,
                f: &mut f,
                locals,
                ids: &ids,
                decls: &decls,
                deps: &mut deps[idx],
                non_null: HashSet::new(),
            };
            let mut body = cx.block(d.body)?;
            if d.signature.returns == H::None {
                body.push(b::ret_unit().at(d.stmt.pos.end_line));
            } else if let H::Optional(_) = d.signature.returns {
                body.push(b::ret(b::none(cx.f.ret.unwrap())).at(d.stmt.pos.end_line));
            }
            cx.f.body = body;
            Ok(())
        })();
        types.module.funcs[idx] = f;
        if let Err(e) = result {
            errors[idx] = Some(e);
        }
    }
    // Propagation is O(functions + call edges), including mutually recursive components.
    let mut callers = vec![Vec::new(); decls.len()];
    for (caller, ds) in deps.iter().enumerate() {
        for callee in ds {
            callers[callee.0 as usize].push(caller);
        }
    }
    let mut queue = errors
        .iter()
        .enumerate()
        .filter_map(|(k, e)| e.as_ref().map(|_| k))
        .collect::<VecDeque<_>>();
    while let Some(callee) = queue.pop_front() {
        for &caller in &callers[callee] {
            if errors[caller].is_none() {
                errors[caller] = Some(LowerError {
                    at: decls[caller].stmt.pos,
                    reason: format!(
                        "callee {} requires VM fallback",
                        types.module.funcs[callee].name
                    ),
                });
                queue.push_back(caller);
            }
        }
    }
    let mut remap = vec![None; decls.len()];
    let mut next = 0;
    for (k, error) in errors.iter().enumerate() {
        if error.is_none() {
            remap[k] = Some(i::FuncId(next));
            next += 1;
        }
    }
    let needs_remap = errors.iter().any(Option::is_some);
    let mut guards = HashMap::<usize, Vec<&crate::yukon::shapes::ShapeGuard>>::new();
    for guard in &hir.shapes.entry_guards {
        guards.entry(guard.scope).or_default().push(guard);
    }
    let mut entries = Vec::with_capacity(next as usize);
    let record_types = Rc::new(types.record_types.clone());
    let funcs = std::mem::take(&mut types.module.funcs);
    types.module.funcs.reserve(next as usize);
    for (k, mut f) in funcs.into_iter().enumerate() {
        let d = &decls[k];
        if let Some(error) = errors[k].take() {
            fallback.push(Fallback {
                binding: d.binding,
                name: f.name,
                error,
            });
        } else {
            if needs_remap {
                remap_block(&mut f.body, &remap);
            }
            entries.push(EntryStub {
                function: remap[k].unwrap(),
                binding: d.binding,
                name: f.name.clone(),
                at: d.stmt.pos,
                params: d
                    .params
                    .iter()
                    .zip(&d.signature.params)
                    .map(|(p, t)| (p.name.clone(), t.clone(), p.name_pos))
                    .collect(),
                returns: d.signature.returns.clone(),
                shape_guards: guards
                    .get(&hir.resolution.scope_at[&d.stmt.pos])
                    .into_iter()
                    .flatten()
                    .map(|g| {
                        let k = d
                            .params
                            .iter()
                            .position(|p| {
                                hir.resolution.references.get(&p.name_pos) == Some(&g.binding)
                            })
                            .expect("F9 entry guard binding must be a parameter");
                        (k, (*g).clone())
                    })
                    .collect(),
                record_types: record_types.clone(),
            });
            types.module.funcs.push(f);
        }
    }
    // With no rejected bodies all generated imports are used. Avoid two full IR walks on
    // the common all-native path (especially the 20k-line compile benchmark).
    let hosts = if !needs_remap {
        std::mem::take(&mut types.hosts)
    } else {
        let mut used = HashSet::new();
        for f in &mut types.module.funcs {
            visit_block(&mut f.body, &mut |e| {
                if let i::ExprKind::CallHost(id, _) = e.kind {
                    used.insert(id);
                }
            });
        }
        let mut host_map = vec![None; types.module.hosts.len()];
        let mut hosts = Vec::new();
        let imports = std::mem::take(&mut types.module.hosts);
        for (k, h) in imports.into_iter().enumerate() {
            if used.contains(&i::HostId(k as u32)) {
                let id = i::HostId(types.module.hosts.len() as u32);
                host_map[k] = Some(id);
                let op = types.hosts[k].operation.clone();
                hosts.push(HostBinding { id, operation: op, tensor: None });
                types.module.hosts.push(h);
            }
        }
        for f in &mut types.module.funcs {
            visit_block(&mut f.body, &mut |e| {
                if let i::ExprKind::CallHost(ref mut id, _) = e.kind {
                    *id = host_map[id.0 as usize].unwrap();
                }
            });
        }
        hosts
    };
    ptl_jit::verify(&types.module).map_err(|e| LowerError {
        at: a::Pos::default(),
        reason: format!("lowered IR failed verification: {e}"),
    })?;
    fallback.sort_by_key(|f| f.binding);
    let mut lowered = Lowered {
        module: types.module,
        entries,
        fallback,
        hosts,
        constants: types.constants,
    };
    super::tensors::optimize(&mut lowered);
    ptl_jit::verify(&lowered.module).map_err(|e| LowerError {
        at: a::Pos::default(), reason: format!("M6 tensor IR failed verification: {e}"),
    })?;
    Ok(lowered)
}

// Most kernels have only a few source bindings. Avoid a heap hash table for those;
// larger functions retain constant-time lookups in the overflow table.
#[derive(Default)]
struct Locals {
    inline: [Option<(BindingId, i::LocalId)>; 4],
    overflow: HashMap<BindingId, i::LocalId>,
}
impl Locals {
    fn get(&self, id: &BindingId) -> Option<&i::LocalId> {
        self.inline
            .iter()
            .flatten()
            .find_map(|(k, v)| (k == id).then_some(v))
            .or_else(|| self.overflow.get(id))
    }
    fn contains_key(&self, id: &BindingId) -> bool {
        self.get(id).is_some()
    }
    fn insert(&mut self, id: BindingId, value: i::LocalId) {
        for slot in &mut self.inline {
            match slot {
                Some((k, v)) if *k == id => {
                    *v = value;
                    return;
                }
                None => {
                    *slot = Some((id, value));
                    return;
                }
                _ => {}
            }
        }
        self.overflow.insert(id, value);
    }
}

struct FunctionCx<'t, 'h> {
    types: &'t mut Types<'h>,
    f: &'t mut i::Function,
    locals: Locals,
    ids: &'t HashMap<BindingId, i::FuncId>,
    decls: &'t [Decl<'h>],
    deps: &'t mut Vec<i::FuncId>,
    // Preserve F8 guard proofs even when a later shape pass refreshes a name's type.
    non_null: HashSet<BindingId>,
}
impl FunctionCx<'_, '_> {
    fn id(&self, p: a::Pos) -> R<BindingId> {
        self.types
            .hir
            .resolution
            .references
            .get(&p)
            .copied()
            .ok_or_else(|| LowerError {
                at: p,
                reason: "missing resolved binding".into(),
            })
    }
    fn local(&self, p: a::Pos) -> R<i::LocalId> {
        let id = self.id(p)?;
        self.locals.get(&id).copied().ok_or_else(|| LowerError {
            at: p,
            reason: format!(
                "{} is not a native local (global state or function value)",
                self.types.hir.resolution.bindings[id].name
            ),
        })
    }
    fn hty(&self, e: &a::Expr) -> R<H> {
        let t = self
            .types
            .hir
            .expression_type(e.pos)
            .cloned()
            .ok_or_else(|| LowerError {
                at: e.pos,
                reason: "missing inferred expression type".into(),
            })?;
        if let H::Optional(inner) = &t {
            if matches!(e.kind, a::ExprKind::Name(_))
                && self.id(e.pos).is_ok_and(|id| self.non_null.contains(&id))
            {
                return Ok((**inner).clone());
            }
        }
        Ok(t)
    }
    fn narrow(&mut self, e: &a::Expr, yes: bool) {
        match &e.kind {
            a::ExprKind::Compare { first, ops, rest }
                if ops.len() == 1
                    && matches!(rest[0].kind, a::ExprKind::None)
                    && matches!(ops[0], a::CmpOp::Is | a::CmpOp::IsNot) =>
            {
                if let Ok(id) = self.id(first.pos) {
                    if yes == (ops[0] == a::CmpOp::IsNot) {
                        self.non_null.insert(id);
                    } else {
                        self.non_null.remove(&id);
                    }
                }
            }
            a::ExprKind::Unary {
                op: a::UnaryOp::Not,
                operand,
            } => self.narrow(operand, !yes),
            a::ExprKind::BoolOp { op, values }
                if (*op == a::BoolOp::And && yes) || (*op == a::BoolOp::Or && !yes) =>
            {
                for e in values {
                    self.narrow(e, yes);
                }
            }
            _ => {}
        }
    }
    fn is_module(&self, e: &a::Expr, module: &str) -> bool {
        matches!(self.types.hir.expression_type(e.pos), Some(H::Module(n)) if n == module)
            || (matches!(&e.kind, a::ExprKind::Name(n) if n == module)
                && !self.types.hir.resolution.references.contains_key(&e.pos))
    }
    #[inline]
    fn ety(&self, e: &i::Expr) -> R<i::Ty> {
        match &e.kind {
            i::ExprKind::I64(_) => return Ok(i::Ty::I64),
            i::ExprKind::F64(_) => return Ok(i::Ty::F64),
            i::ExprKind::Bool(_) => return Ok(i::Ty::Bool),
            i::ExprKind::Local(l) => return Ok(self.f.local_ty(*l)),
            _ => {}
        }
        ptl_jit::verify::type_of(&self.types.module, self.f, e).ok_or_else(|| LowerError {
            at: a::Pos::default(),
            reason: "unit expression used as value".into(),
        })
    }
    fn temp(&mut self, e: i::Expr, out: &mut Vec<i::Stmt>) -> R<i::Expr> {
        let ty = self.ety(&e)?;
        let line = e.line;
        let id = self.f.local("$tmp", ty);
        out.push(b::set(id, e).at(line));
        Ok(b::var(id).at(line))
    }
    fn coerce(&mut self, e: i::Expr, ty: i::Ty, at: a::Pos) -> R<i::Expr> {
        let from = self.ety(&e)?;
        if from == ty {
            return Ok(e);
        }
        if from == i::Ty::I64 && ty == i::Ty::F64 {
            return Ok(b::to_float(e).at(at.line));
        }
        if let Some(inner) = self.types.module.inner_of(ty) {
            let e = self.coerce(e, inner, at)?;
            return Ok(b::some(ty, e).at(at.line));
        }
        unsupported(
            at,
            format!(
                "cannot lower conversion from {} to {}",
                self.types.module.ty_name(from),
                self.types.module.ty_name(ty)
            ),
        )
    }
    fn expected(&mut self, e: &a::Expr, ty: i::Ty, out: &mut Vec<i::Stmt>) -> R<i::Expr> {
        if matches!(e.kind, a::ExprKind::None) {
            return if matches!(ty, i::Ty::Opt(_)) {
                Ok(b::none(ty).at(e.pos.line))
            } else if matches!(self.types.hir.expression_type(e.pos), Some(H::None)) {
                Ok(b::record(ty, vec![]).at(e.pos.line))
            } else {
                unsupported(e.pos, "None cannot enter this native type")
            };
        }
        if let a::ExprKind::IfExp { cond, then, other } = &e.kind {
            return self.conditional(cond, then, other, ty, e.pos, out);
        }
        // Empty lists get their type from the binding/parameter, not the unconstrained literal.
        if let a::ExprKind::List(xs) = &e.kind {
            if let Some(el) = self.types.module.elem_of(ty) {
                let mut vals = Vec::new();
                for x in xs {
                    let e = self.expected(x, el, out)?;
                    vals.push(self.temp(e, out)?);
                }
                return Ok(b::list(ty, vals).at(e.pos.line));
            }
        }
        let v = self.expr(e, out)?;
        self.coerce(v, ty, e.pos)
    }
    fn conditional(
        &mut self,
        cond: &a::Expr,
        then: &a::Expr,
        other: &a::Expr,
        ty: i::Ty,
        at: a::Pos,
        out: &mut Vec<i::Stmt>,
    ) -> R<i::Expr> {
        let c = self.expr(cond, out)?;
        let result = self.f.local("$cond", ty);
        let flow = self.non_null.clone();
        self.narrow(cond, true);
        let mut yes = Vec::new();
        let x = self.expected(then, ty, &mut yes)?;
        yes.push(b::set(result, x).at(then.pos.line));
        self.non_null = flow.clone();
        self.narrow(cond, false);
        let mut no = Vec::new();
        let x = self.expected(other, ty, &mut no)?;
        no.push(b::set(result, x).at(other.pos.line));
        self.non_null = flow;
        out.push(b::if_(c, yes, no).at(at.line));
        Ok(b::var(result).at(at.line))
    }
    fn pair(
        &mut self,
        left: &a::Expr,
        right: &a::Expr,
        out: &mut Vec<i::Stmt>,
    ) -> R<(i::Expr, i::Expr)> {
        let l = self.expr(left, out)?;
        let mut tail = Vec::new();
        let r = self.expr(right, &mut tail)?;
        let l = if tail.is_empty() {
            l
        } else {
            self.temp(l, out)?
        };
        out.extend(tail);
        Ok((l, r))
    }
    fn native_bin(
        &mut self,
        op: i::BinOp,
        mut l: i::Expr,
        mut r: i::Expr,
        at: a::Pos,
    ) -> R<i::Expr> {
        let mut lt = self.ety(&l)?;
        let mut rt = self.ety(&r)?;
        // Boolean equality follows Python while integer/float comparison stays exact.
        if matches!(op, i::BinOp::Eq | i::BinOp::Ne) && lt != rt {
            if lt == i::Ty::Bool && matches!(rt, i::Ty::I64 | i::Ty::F64) {
                l = b::cond(l, b::int(1), b::int(0)).at(at.line);
                lt = i::Ty::I64;
            }
            if rt == i::Ty::Bool && matches!(lt, i::Ty::I64 | i::Ty::F64) {
                r = b::cond(r, b::int(1), b::int(0)).at(at.line);
                rt = i::Ty::I64;
            }
        }
        if op.is_compare() {
            let numeric =
                matches!(lt, i::Ty::I64 | i::Ty::F64) && matches!(rt, i::Ty::I64 | i::Ty::F64);
            let equality = matches!(op, i::BinOp::Eq | i::BinOp::Ne)
                && lt == rt
                && !self.types.module.has_opaque(lt);
            if !numeric && !equality {
                return unsupported(at, "comparison has no matching native representation");
            }
        } else if matches!(
            op,
            i::BinOp::Add
                | i::BinOp::Sub
                | i::BinOp::Mul
                | i::BinOp::Div
                | i::BinOp::FloorDiv
                | i::BinOp::Mod
                | i::BinOp::Pow
                | i::BinOp::Min
                | i::BinOp::Max
                | i::BinOp::Atan2
                | i::BinOp::Hypot
        ) {
            if !matches!(lt, i::Ty::I64 | i::Ty::F64) || !matches!(rt, i::Ty::I64 | i::Ty::F64) {
                return unsupported(at, "compound arithmetic needs runtime lowering");
            }
        }
        // Comparison keeps integers exact; arithmetic explicitly promotes mixed operands.
        if !op.is_compare()
            && lt != rt
            && matches!(
                (lt, rt),
                (i::Ty::I64, i::Ty::F64) | (i::Ty::F64, i::Ty::I64)
            )
        {
            l = self.coerce(l, i::Ty::F64, at)?;
            r = self.coerce(r, i::Ty::F64, at)?;
        }
        Ok(b::bin(op, l, r).at(at.line))
    }
    fn expr(&mut self, e: &a::Expr, out: &mut Vec<i::Stmt>) -> R<i::Expr> {
        use a::ExprKind as E;
        let line = e.pos.line;
        let v = match &e.kind {
            E::Int(n) => b::int(*n),
            E::Float(n) => b::float(*n),
            E::Bool(v) => b::boolean(*v),
            E::None => {
                let t = self.types.ty(&H::None, e.pos)?;
                b::record(t, vec![])
            }
            E::Str { value, .. } => {
                let t = self.types.ty(&H::Str, e.pos)?;
                let p = self.types.constants.string(value);
                b::static_ptr(t, p as u64)
            }
            E::FStr { parts, .. } => self.fparts(parts, out, e.pos)?,
            E::Comp { kind: a::CompKind::List | a::CompKind::Gen, elt, gens } => {
                let ty = self.types.ty(&self.hty(e)?, e.pos)?;
                let result = self.f.local("$comprehension", ty);
                out.push(b::set(result, b::list(ty, vec![])).at(line));
                out.extend(self.comprehension(gens, 0, result, elt, e.pos)?);
                b::var(result)
            }
            E::Name(n) => {
                if let Some(&id) = self.types.hir.resolution.references.get(&e.pos) {
                    if let Some(&l) = self.locals.get(&id) {
                        let v = b::var(l);
                        let h = self.hty(e)?;
                        if matches!(self.f.local_ty(l), i::Ty::Opt(_))
                            && !matches!(h, H::Optional(_) | H::None)
                        {
                            b::unwrap(v)
                        } else {
                            v
                        }
                    } else if let Some(g) = self.types.globals.get(&id).copied() {
                        self.expr(g, out)?
                    } else {
                        return unsupported(
                            e.pos,
                            format!("global or callable value {n} requires VM access"),
                        );
                    }
                } else {
                    match n.as_str() {
                        "inf" => b::float(f64::INFINITY),
                        "pi" => b::float(std::f64::consts::PI),
                        _ => {
                            return unsupported(
                                e.pos,
                                format!("builtin {n} used as a native value"),
                            )
                        }
                    }
                }
            }
            E::Unary { op, operand } => {
                let x = self.expr(operand, out)?;
                if *op == a::UnaryOp::Neg && matches!(self.ety(&x)?, i::Ty::Tensor(..)) {
                    return self.host_expr("unary.-", vec![x], Some(self.hty(e)?), e.pos);
                }
                match op {
                    a::UnaryOp::Pos => x,
                    a::UnaryOp::Neg => b::un(i::UnOp::Neg, x),
                    a::UnaryOp::Invert => b::un(i::UnOp::BitNot, x),
                    a::UnaryOp::Not => b::not(x),
                }
            }
            E::Binary { op, left, right } => {
                // List repetition is allocation, not integer multiplication.
                if *op == a::BinOp::Mul {
                    let (lit, count) = match (&left.kind, &right.kind) {
                        (E::List(xs), _) if xs.len() == 1 => (Some(&xs[0]), Some(right.as_ref())),
                        (_, E::List(xs)) if xs.len() == 1 => (Some(&xs[0]), Some(left.as_ref())),
                        _ => (None, None),
                    };
                    if let (Some(x), Some(n)) = (lit, count) {
                        let h = self.hty(e)?;
                        let t = self.types.ty(&h, e.pos)?;
                        let el = self.types.module.elem_of(t).ok_or_else(|| LowerError {
                            at: e.pos,
                            reason: "list repetition without a list type".into(),
                        })?;
                        let (val, cnt) = if matches!(left.kind, E::List(_)) {
                            let v = self.expected(x, el, out)?;
                            let v = self.temp(v, out)?;
                            let c = self.expr(n, out)?;
                            (v, c)
                        } else {
                            let c = self.expr(n, out)?;
                            let c = self.temp(c, out)?;
                            let v = self.expected(x, el, out)?;
                            (v, c)
                        };
                        return Ok(b::list_repeat(t, val, cnt).at(line));
                    }
                }
                let (l, r) = self.pair(left, right, out)?;
                if matches!(self.ety(&l)?, i::Ty::Tensor(..) | i::Ty::Handle(_))
                    || matches!(self.ety(&r)?, i::Ty::Tensor(..) | i::Ty::Handle(_))
                {
                    self.host_expr(
                        &format!("binary.{}", op.symbol()),
                        vec![l, r],
                        Some(self.hty(e)?),
                        e.pos,
                    )?
                } else {
                    let op = binop(*op).ok_or_else(|| LowerError {
                        at: e.pos,
                        reason: "matrix multiplication requires tensor runtime".into(),
                    })?;
                    let target = self.hty(e)?;
                    // A typed return expectation may refresh Any to int, but the operation
                    // remains polymorphic when an integer exponent's sign is unknown.
                    if op == i::BinOp::Pow
                        && self.ety(&l)? == i::Ty::I64
                        && self.ety(&r)? == i::Ty::I64
                        && int_constant(right).is_none()
                    {
                        return unsupported(
                            e.pos,
                            "dynamic arithmetic result requires VM fallback",
                        );
                    }
                    if matches!(target, H::Any | H::Unknown) {
                        return unsupported(
                            e.pos,
                            "dynamic arithmetic result requires VM fallback",
                        );
                    }
                    // Constant negative integer powers have a statically float result.
                    let (l, r) = if op == i::BinOp::Pow && target == H::Float {
                        (
                            self.coerce(l, i::Ty::F64, e.pos)?,
                            self.coerce(r, i::Ty::F64, e.pos)?,
                        )
                    } else {
                        (l, r)
                    };
                    self.native_bin(op, l, r, e.pos)?
                }
            }
            E::BoolOp { op, values } => {
                let Some(first) = values.first() else {
                    return unsupported(e.pos, "empty boolean expression");
                };
                let flow = self.non_null.clone();
                let first_cond = first;
                let first = self.expr(first, out)?;
                self.narrow(first_cond, *op == a::BoolOp::And);
                let result = self.f.local("$bool", i::Ty::Bool);
                out.push(b::set(result, first).at(line));
                for v in &values[1..] {
                    let mut branch = Vec::new();
                    let x = self.expr(v, &mut branch)?;
                    branch.push(b::set(result, x).at(v.pos.line));
                    let cond = if *op == a::BoolOp::And {
                        b::var(result)
                    } else {
                        b::not(b::var(result))
                    };
                    out.push(b::if_(cond, branch, vec![]).at(v.pos.line));
                    self.narrow(v, *op == a::BoolOp::And);
                }
                self.non_null = flow;
                b::var(result)
            }
            E::Compare { first, ops, rest } => {
                // None tests read the discriminant even when a prior guard narrowed the name.
                let x = if ops.len() == 1
                    && matches!(rest[0].kind, E::None)
                    && matches!(first.kind, E::Name(_))
                {
                    if let Ok(local) = self.local(first.pos) {
                        b::var(local).at(first.pos.line)
                    } else {
                        self.expr(first, out)?
                    }
                } else {
                    self.expr(first, out)?
                };
                let mut previous = self.temp(x, out)?;
                let result = self.f.local("$cmp", i::Ty::Bool);
                out.push(b::set(result, b::boolean(true)).at(line));
                let mut chain = Vec::new();
                for (op, rhs) in ops.iter().zip(rest) {
                    let mut branch = Vec::new();
                    let rhs_v = if matches!(rhs.kind, E::None) {
                        None
                    } else {
                        let v = self.expr(rhs, &mut branch)?;
                        Some(self.temp(v, &mut branch)?)
                    };
                    let comparison = if matches!(op, a::CmpOp::Is | a::CmpOp::IsNot)
                        || (rhs_v.is_none() && matches!(op, a::CmpOp::Eq | a::CmpOp::Ne))
                    {
                        let value = if self.types.module.inner_of(self.ety(&previous)?).is_some() {
                            b::is_none(previous.clone())
                        } else {
                            b::boolean(
                                matches!(self.ety(&previous)?, i::Ty::Rec(r) if self.types.module.record(r).name=="$none"),
                            )
                        };
                        if matches!(op, a::CmpOp::IsNot | a::CmpOp::Ne) {
                            b::not(value)
                        } else {
                            value
                        }
                    } else if let Some(rhs_v) = &rhs_v {
                        if matches!(op, a::CmpOp::In | a::CmpOp::NotIn) {
                            let value = self.host_expr("compare.In", vec![previous.clone(), rhs_v.clone()], Some(H::Bool), e.pos)?;
                            if *op == a::CmpOp::NotIn { b::not(value) } else { value }
                        } else {
                        let op = cmpop(*op).ok_or_else(|| LowerError {
                            at: e.pos,
                            reason: "membership comparison requires runtime lowering".into(),
                        })?;
                        if self.types.module.has_opaque(self.ety(&previous)?)
                            || self.types.module.has_opaque(self.ety(rhs_v)?)
                        {
                            self.host_expr(
                                &format!("compare.{op:?}"),
                                vec![previous.clone(), rhs_v.clone()],
                                Some(H::Bool),
                                e.pos,
                            )?
                        } else {
                            self.native_bin(op, previous.clone(), rhs_v.clone(), e.pos)?
                        }
                        }
                    } else {
                        return unsupported(e.pos, "unsupported comparison with None");
                    };
                    branch.push(b::set(result, comparison.at(line)).at(line));
                    chain.push(branch);
                    if let Some(v) = rhs_v {
                        previous = v;
                    }
                }
                // A single comparison is the expression itself: no `$cmp` flag, so a branch on
                // it compiles to one compare-and-jump instead of materializing a boolean.
                if chain.len() == 1 {
                    let single = matches!(out.last(), Some(s) if matches!(&s.kind, i::StmtKind::Set(l, _) if *l == result))
                        && matches!(chain[0].last(), Some(s) if matches!(&s.kind, i::StmtKind::Set(l, _) if *l == result));
                    if single {
                        out.pop();
                        let mut branch = chain.pop().unwrap();
                        let Some(i::Stmt { kind: i::StmtKind::Set(_, comparison), .. }) = branch.pop() else { unreachable!() };
                        out.extend(branch);
                        return Ok(comparison);
                    }
                    let _ = &mut chain;
                }
                // Nest the later comparisons under the preceding one. RC-bearing middle
                // temporaries are assigned only on this path, so definite assignment is explicit.
                let mut tail = Vec::new();
                for mut branch in chain.into_iter().rev() {
                    branch.extend(tail);
                    tail = vec![b::if_(b::var(result), branch, vec![]).at(line)];
                }
                out.extend(tail);
                b::var(result)
            }
            E::IfExp { cond, then, other } => {
                let h = self.hty(e)?;
                let t = self.types.ty(&h, e.pos)?;
                self.conditional(cond, then, other, t, e.pos, out)?
            }
            E::Call { func, args, kwargs } => self.call(func, args, kwargs, e, out)?,
            E::Tuple(xs) => {
                let h = self.hty(e)?;
                let t = self.types.ty(&h, e.pos)?;
                let fs = self.types.module.fields(t);
                let mut vals = Vec::new();
                for (x, t) in xs.iter().zip(fs) {
                    let v = self.expected(x, t, out)?;
                    vals.push(self.temp(v, out)?);
                }
                b::record(t, vals)
            }
            E::List(_) => {
                let h = self.hty(e)?;
                let t = self.types.ty(&h, e.pos)?;
                return self.expected(e, t, out);
            }
            E::Attr { obj, name, .. } => {
                if self.is_module(obj, "math") && (name == "inf" || name == "pi") {
                    b::float(if name == "inf" {
                        f64::INFINITY
                    } else {
                        std::f64::consts::PI
                    })
                } else {
                    let v = self.expr(obj, out)?;
                    let t = self.ety(&v)?;
                    if let i::Ty::Rec(r) = t {
                        let index = self
                            .types
                            .module
                            .record(r)
                            .fields
                            .iter()
                            .position(|(n, _)| n == name)
                            .ok_or_else(|| LowerError {
                                at: e.pos,
                                reason: format!("record has no field {name}"),
                            })?;
                        b::field(v, index as u32)
                    } else {
                        return unsupported(
                            e.pos,
                            "tensor attributes need a direct shape index or runtime call",
                        );
                    }
                }
            }
            E::Index { obj, index } => {
                if matches!(self.hty(obj)?, H::Tensor { .. }) && matches!(self.hty(e)?, H::Tensor { .. }) {
                    let value = self.expr(obj, out)?;
                    let mut args = vec![self.temp(value, out)?];
                    let parts = match &index.kind { E::Tuple(xs) => xs.as_slice(), _ => std::slice::from_ref(index.as_ref()) };
                    let mut codes = Vec::new();
                    for part in parts {
                        match &part.kind {
                            E::None => codes.push("n".to_string()), E::Ellipsis => codes.push("e".to_string()),
                            E::Slice { lo, hi, step } => {
                                let mut code = String::from("r");
                                for bound in [lo, hi, step] {
                                    code.push(if bound.is_some() { '1' } else { '0' });
                                    if let Some(bound) = bound {
                                        let value = self.expr(bound, out)?;
                                        args.push(self.temp(value, out)?);
                                    }
                                }
                                codes.push(code);
                            }
                            _ if self.hty(part)? == H::Int => {
                                let value = self.expr(part, out)?;
                                args.push(self.temp(value, out)?); codes.push("a".to_string());
                            }
                            _ => return unsupported(part.pos, "tensor gather requires dynamic dispatch"),
                        }
                    }
                    return self.host_expr(&format!("ptl_m6::slice:{}", codes.join(";")), args, Some(self.hty(e)?), e.pos);
                }
                if let E::Attr {
                    obj: tensor, name, ..
                } = &obj.kind
                {
                    if name == "shape" && matches!(self.hty(tensor)?, H::Tensor { .. }) {
                        let (t, k) = self.pair(tensor, index, out)?;
                        return Ok(b::tensor_dim(t, k).at(line));
                    }
                }
                let (v, k) = self.pair(obj, index, out)?;
                match self.ety(&v)? {
                    i::Ty::List(_) => b::index(v, k),
                    i::Ty::Rec(r) => {
                        let E::Int(n) = index.kind else {
                            return unsupported(
                                index.pos,
                                "tuple native indexing needs a constant index",
                            );
                        };
                        let len = self.types.module.record(r).fields.len() as i64;
                        let n = if n < 0 { len + n } else { n };
                        if n < 0 || n >= len {
                            return unsupported(index.pos, "constant tuple index out of range");
                        }
                        b::field(v, n as u32)
                    }
                    i::Ty::Tensor(_, 1) => b::tensor_get(v, vec![k]),
                    i::Ty::Tensor(_, rank) => {
                        let E::Tuple(items) = &index.kind else {
                            return unsupported(
                                index.pos,
                                "tensor native index must supply every axis",
                            );
                        };
                        if items.len() != rank as usize {
                            return unsupported(
                                index.pos,
                                "tensor slice requires M6 runtime lowering",
                            );
                        }
                        let i::Ty::Rec(_) = self.ety(&k)? else {
                            return unsupported(
                                index.pos,
                                "tensor index tuple missing native layout",
                            );
                        };
                        b::tensor_get(
                            v,
                            (0..items.len())
                                .map(|j| b::field(k.clone(), j as u32))
                                .collect(),
                        )
                    }
                    i::Ty::Handle(_) => {
                        self.host_expr("index", vec![v, k], Some(self.hty(e)?), e.pos)?
                    }
                    _ => return unsupported(e.pos, "unsupported native index"),
                }
            }
            _ => {
                return unsupported(
                    e.pos,
                    format!(
                        "expression form requires VM or a later lowering: {}",
                        expr_name(&e.kind)
                    ),
                )
            }
        };
        Ok(v.at(line))
    }
    fn host_expr(
        &mut self,
        op: &str,
        args: Vec<i::Expr>,
        ret: Option<H>,
        at: a::Pos,
    ) -> R<i::Expr> {
        let ts = args.iter().map(|e| self.ety(e)).collect::<R<Vec<_>>>()?;
        let ret = ret
            .filter(|t| *t != H::None)
            .map(|t| self.types.ty(&t, at))
            .transpose()?;
        let h = self.types.host(op, &ts, ret, at)?;
        Ok(b::host(h, args).at(at.line))
    }
    fn text(&mut self, value: &str, at: a::Pos) -> R<i::Expr> {
        let ty = self.types.ty(&H::Str, at)?;
        let ptr = self.types.constants.string(value);
        Ok(b::static_ptr(ty, ptr as u64).at(at.line))
    }
    fn eval_fparts(
        &mut self,
        parts: &[a::FPart],
        out: &mut Vec<i::Stmt>,
        at: a::Pos,
    ) -> R<Vec<(Option<i::Expr>, Option<(i::Expr, a::Pos)>, Option<(String, a::Pos)>)>> {
        // Each item is one of: (Some(str_expr), None, None) | (None, Some((int_expr, pos)), None) | (None, None, Some((lit, pos)))
        let mut items = Vec::with_capacity(parts.len());
        for part in parts {
            match part {
                a::FPart::Lit(s) => {
                    if !s.is_empty() {
                        items.push((None, None, Some((s.clone(), at))));
                    }
                }
                a::FPart::Field(field) => {
                    if let Some(debug) = &field.debug {
                        if !debug.is_empty() {
                            items.push((None, None, Some((debug.clone(), field.pos))));
                        }
                    }
                    let value = self.expr(&field.expr, out)?;
                    let ety = self.ety(&value)?;
                    let plain_fmt = field.spec.is_none()
                        && matches!(field.conv, None | Some('s'))
                        && field.debug.is_none();
                    if plain_fmt && ety == i::Ty::I64 {
                        let v = self.temp(value, out)?;
                        items.push((None, Some((v, field.pos)), None));
                    } else if plain_fmt && self.hty(&field.expr)? == H::Str && matches!(ety, i::Ty::Handle(_)) {
                        let v = self.temp(value, out)?;
                        items.push((Some(v), None, None));
                    } else {
                        let value = self.temp(value, out)?;
                        let spec = match &field.spec {
                            Some(a::FSpec::Static(spec)) => self.text(&spec.text(), field.pos)?,
                            Some(a::FSpec::Dynamic(parts)) => self.fparts(parts, out, field.pos)?,
                            None => self.text("", field.pos)?,
                        };
                        let conv = field
                            .conv
                            .or_else(|| (field.debug.is_some() && field.spec.is_none()).then_some('r'))
                            .unwrap_or('\0');
                        let formatted = self.host_expr(
                            "format",
                            vec![value, spec, b::int(conv as i64)],
                            Some(H::Str),
                            field.pos,
                        )?;
                        let formatted = self.temp(formatted, out)?;
                        items.push((Some(formatted), None, None));
                    }
                }
            }
        }
        Ok(items)
    }
    fn fparts(&mut self, parts: &[a::FPart], out: &mut Vec<i::Stmt>, at: a::Pos) -> R<i::Expr> {
        let items = self.eval_fparts(parts, out, at)?;
        if items.is_empty() {
            return self.text("", at);
        }
        let mut iter = items.into_iter();
        let first = iter.next().unwrap();
        let mut result = match first {
            (Some(sv), _, _) => sv,
            (_, Some((iv, pos)), _) => self.host_expr("str", vec![iv], Some(H::Str), pos)?,
            (_, _, Some((lit, pos))) => self.text(&lit, pos)?,
            _ => unreachable!(),
        };
        let rest: Vec<_> = iter.collect();
        if rest.is_empty() {
            return Ok(result);
        }
        // Fast 2-part case (e.g. `f"item_{i}"`): single non-mutating host call without a temp local.
        if rest.len() == 1 {
            let item = rest.into_iter().next().unwrap();
            return match item {
                (Some(sv), _, _) => self.host_expr("binary.+", vec![result, sv], Some(H::Str), at),
                (_, Some((iv, pos)), _) => self.host_expr("ptl_str::concat_int", vec![result, iv], Some(H::Str), pos),
                (_, _, Some((lit, pos))) => {
                    let t = self.text(&lit, pos)?;
                    self.host_expr("binary.+", vec![result, t], Some(H::Str), pos)
                }
                _ => unreachable!(),
            };
        }
        let ty = self.ety(&result)?;
        let acc = self.f.local("$tmp", ty);
        out.push(b::set(acc, result).at(at.line));
        for item in rest {
            let next = match item {
                (Some(sv), _, _) => self.host_expr("ptl_str::append_inplace", vec![b::var(acc).at(at.line), sv], Some(H::Str), at)?,
                (_, Some((iv, pos)), _) => self.host_expr("ptl_str::append_int", vec![b::var(acc).at(pos.line), iv], Some(H::Str), pos)?,
                (_, _, Some((lit, pos))) => {
                    let t = self.text(&lit, pos)?;
                    self.host_expr("ptl_str::append_inplace", vec![b::var(acc).at(pos.line), t], Some(H::Str), pos)?
                }
                _ => unreachable!(),
            };
            out.push(b::set(acc, next).at(at.line));
        }
        result = b::var(acc).at(at.line);
        Ok(result)
    }
    fn lower_str_append(
        &mut self,
        target: i::LocalId,
        value: &a::Expr,
        out: &mut Vec<i::Stmt>,
        at: a::Pos,
    ) -> R<()> {
        match &value.kind {
            a::ExprKind::Call { func, args, kwargs }
                if args.len() == 1
                    && kwargs.is_empty()
                    && self
                        .types
                        .hir
                        .resolution
                        .builtins
                        .get(&func.pos)
                        .map(|s| s.as_ref())
                        == Some("str") =>
            {
                let arg = self.expr(&args[0], out)?;
                if self.ety(&arg)? == i::Ty::I64 {
                    let v = self.host_expr(
                        "ptl_str::append_int",
                        vec![b::var(target).at(at.line), arg],
                        Some(H::Str),
                        at,
                    )?;
                    out.push(b::set(target, v).at(at.line));
                    return Ok(());
                }
                let s_val = self.host_expr("str", vec![arg], Some(H::Str), value.pos)?;
                let v = self.host_expr(
                    "ptl_str::append_inplace",
                    vec![b::var(target).at(at.line), s_val],
                    Some(H::Str),
                    at,
                )?;
                out.push(b::set(target, v).at(at.line));
                return Ok(());
            }
            a::ExprKind::FStr { parts, .. } => {
                // Evaluate all field expressions in left-to-right order before mutating `target`.
                let items = self.eval_fparts(parts, out, value.pos)?;
                for item in items {
                    let next = match item {
                        (Some(sv), _, _) => self.host_expr(
                            "ptl_str::append_inplace",
                            vec![b::var(target).at(at.line), sv],
                            Some(H::Str),
                            at,
                        )?,
                        (_, Some((iv, pos)), _) => self.host_expr(
                            "ptl_str::append_int",
                            vec![b::var(target).at(pos.line), iv],
                            Some(H::Str),
                            pos,
                        )?,
                        (_, _, Some((lit, pos))) => {
                            let t = self.text(&lit, pos)?;
                            self.host_expr(
                                "ptl_str::append_inplace",
                                vec![b::var(target).at(pos.line), t],
                                Some(H::Str),
                                pos,
                            )?
                        }
                        _ => unreachable!(),
                    };
                    out.push(b::set(target, next).at(at.line));
                }
                return Ok(());
            }
            _ => {}
        }
        let rhs = self.expr(value, out)?;
        let v = self.host_expr(
            "ptl_str::append_inplace",
            vec![b::var(target).at(at.line), rhs],
            Some(H::Str),
            at,
        )?;
        out.push(b::set(target, v).at(at.line));
        Ok(())
    }
    fn comprehension(&mut self, gens: &[a::CompFor], index: usize, result: i::LocalId,
        elt: &a::Expr, at: a::Pos) -> R<Vec<i::Stmt>> {
        if index == gens.len() {
            let mut out = vec![];
            let ty = self.types.module.elem_of(self.f.local_ty(result)).unwrap();
            let value = self.expected(elt, ty, &mut out)?;
            out.push(b::push(i::Place { local: result, path: vec![] }, value).at(at.line));
            return Ok(out);
        }
        let gen = &gens[index];
        let mut body = self.comprehension(gens, index + 1, result, elt, at)?;
        for cond in gen.conds.iter().rev() {
            let mut prefix = vec![];
            let value = self.expr(cond, &mut prefix)?;
            prefix.push(b::if_(value, body, vec![]).at(cond.pos.line));
            body = prefix;
        }
        let mut out = vec![];
        self.for_loop_ir(&gen.target, &gen.iter, body, &mut out, at)?;
        Ok(out)
    }
    fn call(
        &mut self,
        func: &a::Expr,
        args: &[a::Expr],
        kwargs: &[a::Keyword],
        whole: &a::Expr,
        out: &mut Vec<i::Stmt>,
    ) -> R<i::Expr> {
        let at = whole.pos;
        if matches!(&func.kind, a::ExprKind::Name(n) if n == "__ffi$call") {
            return self.foreign(args, at, out);
        }
        if let Some(&bid) = self.types.hir.resolution.references.get(&func.pos) {
            let binding = &self.types.hir.resolution.bindings[bid];
            if binding.kind == BindingKind::Record {
                let name = binding.name.clone();
                let t = self.types.ty(&H::Record(name.clone()), at)?;
                let params = self.types.definitions[name.as_str()];
                let ts = self.types.module.fields(t);
                let vals = self.arguments(args, kwargs, params, &ts, out, at)?;
                return Ok(b::record(t, vals).at(at.line));
            }
            let callee = if let Some(&id) = self.ids.get(&bid) {
                Some(id)
            } else if let H::Function(f) = &self.types.hir.bindings[bid] {
                if binding.writes > 0 {
                    return unsupported(at, "mutable function aliases require VM dispatch");
                }
                f.origin.and_then(|scope| {
                    self.decls
                        .iter()
                        .position(|d| d.signature.origin == Some(scope))
                        .map(|k| i::FuncId(k as u32))
                })
            } else {
                None
            };
            if let Some(id) = callee {
                let d = &self.decls[id.0 as usize];
                let params = d.params;
                let ts = self.types.module.func(id).param_types();
                let vals = self.arguments(args, kwargs, params, &ts, out, at)?;
                self.deps.push(id);
                return Ok(b::call(id, vals).at(at.line));
            }
            if matches!(binding.kind, BindingKind::Function) {
                return unsupported(
                    at,
                    format!(
                        "callee {} is dynamic or lacks a native signature",
                        binding.name
                    ),
                );
            }
        }
        if let Some(&id) = self.types.hir.resolution.references.get(&func.pos) {
            if self.types.hir.resolution.bindings[id].writes > 0 {
                return unsupported(at, "mutable callable aliases require VM dispatch");
            }
        }
        let name = if let Some(n) = self.types.hir.resolution.builtins.get(&func.pos) {
            n.to_string()
        } else if let H::Builtin { name, .. } = self.hty(func)? {
            name
        } else if let a::ExprKind::Attr { obj, name, .. } = &func.kind {
            if let a::ExprKind::Name(module) = &obj.kind {
                if matches!(module.as_str(), "math" | "json" | "time" | "random" | "csv" | "re" | "os" | "glob" | "sys" | "requests" | "subprocess" | "datetime" | "plot" | "hashlib" | "base64" | "uuid" | "logging" | "shutil" | "tempfile" | "collections" | "itertools" | "statistics" | "functools" | "heapq" | "bisect" | "operator") {
                    format!("{module}.{name}")
                } else {
                    name.clone()
                }
            } else {
                name.clone()
            }
        } else {
            return unsupported(at, "indirect function call requires VM dispatch");
        };
        let short = name.strip_prefix("math.").unwrap_or(&name);
        // Receiver first, then explicit arguments in source order.
        let receiver = if let a::ExprKind::Attr { obj, .. } = &func.kind {
            if ["math", "random", "json", "time", "csv", "re", "os", "glob", "sys", "requests", "subprocess", "datetime", "plot", "hashlib", "base64", "uuid", "logging", "shutil", "tempfile", "collections", "itertools", "statistics", "functools", "heapq", "bisect", "operator"]
                .iter()
                .any(|m| self.is_module(obj, m))
                || (name.contains('.') && self.types.hir.resolution.builtins.contains_key(&func.pos))
            {
                None
            } else {
                Some(obj.as_ref())
            }
        } else {
            None
        };
        if let Some(receiver) = receiver {
            if short == "pop"
                && args.is_empty()
                && kwargs.is_empty()
                && matches!(self.hty(receiver)?, H::List(_))
            {
                let place = self.place(receiver, out)?;
                let ty = ptl_jit::verify::place_type(&self.types.module, self.f, &place);
                let el = self.types.module.elem_of(ty).unwrap();
                let dest = self.f.local("$pop", el);
                out.push(b::pop(place, Some(dest)).at(at.line));
                return Ok(b::var(dest).at(at.line));
            }
            if short == "copy" && args.is_empty() && kwargs.is_empty() {
                return self.expr(receiver, out);
            }
        }
        if short == "reshape" && kwargs.is_empty() {
            let (tensor, shape) = match receiver {
                Some(r) if args.len() == 1 => (Some(r), args.first()),
                None if args.len() == 2 => (args.first(), args.get(1)),
                _ => (None, None),
            };
            if let (Some(tensor), Some(shape)) = (tensor, shape) {
                if let a::ExprKind::Tuple(dimensions) = &shape.kind {
                    if matches!(self.hty(tensor)?, H::Tensor { .. }) {
                        let value = self.expr(tensor, out)?;
                        let mut values = vec![self.temp(value, out)?];
                        for dimension in dimensions {
                            let value = self.expr(dimension, out)?;
                            values.push(self.temp(value, out)?);
                        }
                        return self.host_expr("ptl_m6::reshape", values, Some(self.types.hir.expression_type(at).cloned().ok_or_else(|| LowerError { at, reason: "reshape result lacks tensor type".into() })?), at);
                    }
                }
            }
        }
        let mut vals = Vec::new();
        if let Some(r) = receiver {
            let v = self.expr(r, out)?;
            vals.push(self.temp(v, out)?);
        }
        for a in args {
            let v = self.expr(a, out)?;
            vals.push(self.temp(v, out)?);
        }
        if !kwargs.is_empty() {
            // Host adapters get keyword names in their manifest; numeric builtins have no kwargs.
            for k in kwargs {
                let v = self.expr(&k.value, out)?;
                vals.push(self.temp(v, out)?);
            }
        }
        if kwargs.is_empty() {
            let un = match short {
                "abs" => Some(i::UnOp::Abs),
                "sqrt" => Some(i::UnOp::Sqrt),
                "sin" => Some(i::UnOp::Sin),
                "cos" => Some(i::UnOp::Cos),
                "tan" => Some(i::UnOp::Tan),
                "exp" => Some(i::UnOp::Exp),
                "log" if vals.len() == 1 => Some(i::UnOp::Ln),
                "log2" => Some(i::UnOp::Log2),
                "log10" => Some(i::UnOp::Log10),
                _ => None,
            };
            if vals.len() == 1 {
                let v = vals[0].clone();
                let t = self.ety(&v)?;
                if t.is_scalar() {
                    if let Some(op) = un {
                        let v = if op == i::UnOp::Abs {
                            v
                        } else {
                            self.coerce(v, i::Ty::F64, at)?
                        };
                        return Ok(b::un(op, v).at(at.line));
                    }
                    match short {
                        "float" => return self.coerce(v, i::Ty::F64, at),
                        "int" => {
                            return Ok(if t == i::Ty::F64 {
                                b::un(i::UnOp::FloatToInt, v).at(at.line)
                            } else if t == i::Ty::I64 {
                                v
                            } else {
                                return unsupported(at, "bool to int needs a conversion host");
                            })
                        }
                        "round" => {
                            return Ok(if t == i::Ty::F64 {
                                b::un(i::UnOp::Round, v).at(at.line)
                            } else {
                                v
                            })
                        }
                        "floor" | "ceil" => {
                            if t == i::Ty::I64 {
                                return Ok(v);
                            }
                            let op = if short == "floor" {
                                i::UnOp::Floor
                            } else {
                                i::UnOp::Ceil
                            };
                            return Ok(b::un(i::UnOp::FloatToInt, b::un(op, v)).at(at.line));
                        }
                        _ => {}
                    }
                }
                if short == "len" {
                    match t {
                        i::Ty::List(_) => return Ok(b::len(v).at(at.line)),
                        i::Ty::Tensor(_, rank) if rank > 0 => {
                            return Ok(b::tensor_dim(v, b::int(0)).at(at.line))
                        }
                        i::Ty::Rec(r) => {
                            return Ok(
                                b::int(self.types.module.record(r).fields.len() as i64).at(at.line)
                            )
                        }
                        _ => {}
                    }
                }
                if short == "list" && matches!(t, i::Ty::List(_)) {
                    return Ok(v);
                }
            }
            if vals.len() == 2 && vals.iter().all(|v| self.ety(v).is_ok_and(i::Ty::is_scalar)) {
                let op = match short {
                    "min" => Some(i::BinOp::Min),
                    "max" => Some(i::BinOp::Max),
                    "pow" => Some(i::BinOp::Pow),
                    "atan2" => Some(i::BinOp::Atan2),
                    "hypot" => Some(i::BinOp::Hypot),
                    _ => None,
                };
                if let Some(op) = op {
                    if op == i::BinOp::Pow
                        && self.hty(whole)? != H::Float
                        && args.get(1).is_none_or(|e| int_constant(e).is_none())
                    {
                        return unsupported(at, "dynamic arithmetic result requires VM fallback");
                    }
                    let mut l = vals[0].clone();
                    let mut r = vals[1].clone();
                    if matches!(op, i::BinOp::Atan2 | i::BinOp::Hypot)
                        || op == i::BinOp::Pow && self.hty(whole)? == H::Float
                    {
                        l = self.coerce(l, i::Ty::F64, at)?;
                        r = self.coerce(r, i::Ty::F64, at)?;
                    }
                    return self.native_bin(op, l, r, at);
                }
            }
        }
        let op = if let Some(r) = receiver {
            format!("{}.{}", self.hty(r)?.receiver().unwrap_or("value"), short)
        } else {
            name
        };
        let op = if kwargs.is_empty() {
            op
        } else {
            format!(
                "{op}[{}]",
                kwargs
                    .iter()
                    .map(|k| k.name.as_deref().unwrap_or("**"))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        };
        self.host_expr(&op, vals, Some(self.hty(whole)?), at)
    }
    fn arguments(
        &mut self,
        args: &[a::Expr],
        kwargs: &[a::Keyword],
        params: &[a::Param],
        ts: &[i::Ty],
        out: &mut Vec<i::Stmt>,
        at: a::Pos,
    ) -> R<Vec<i::Expr>> {
        let mut slots = vec![None; params.len()];
        if args.len() > slots.len() {
            return unsupported(at, "too many native call arguments");
        }
        for (k, a) in args.iter().enumerate() {
            let v = self.expected(a, ts[k], out)?;
            slots[k] = Some(self.temp(v, out)?);
        }
        for kw in kwargs {
            let k = params
                .iter()
                .position(|p| Some(&p.name) == kw.name.as_ref())
                .ok_or_else(|| LowerError {
                    at: kw.pos,
                    reason: "unknown or expanded keyword argument".into(),
                })?;
            if slots[k].is_some() {
                return unsupported(kw.pos, "duplicate native argument");
            }
            let v = self.expected(&kw.value, ts[k], out)?;
            slots[k] = Some(self.temp(v, out)?);
        }
        for (k, p) in params.iter().enumerate() {
            if slots[k].is_none() {
                let Some(default) = &p.default else {
                    return unsupported(at, format!("missing argument {}", p.name));
                };
                let v = self.expected(default, ts[k], out)?;
                slots[k] = Some(self.temp(v, out)?);
            }
        }
        Ok(slots.into_iter().map(Option::unwrap).collect())
    }
    fn place(&mut self, e: &a::Expr, out: &mut Vec<i::Stmt>) -> R<i::Place> {
        match &e.kind {
            a::ExprKind::Name(_) => Ok(b::place(self.local(e.pos)?, vec![])),
            a::ExprKind::Attr { obj, name, .. } => {
                let mut p = self.place(obj, out)?;
                let t = ptl_jit::verify::place_type(&self.types.module, self.f, &p);
                let i::Ty::Rec(r) = t else {
                    return unsupported(e.pos, "field mutation requires a native record");
                };
                let k = self
                    .types
                    .module
                    .record(r)
                    .fields
                    .iter()
                    .position(|(n, _)| n == name)
                    .ok_or_else(|| LowerError {
                        at: e.pos,
                        reason: "unknown field in assignment".into(),
                    })?;
                p.path.push(b::pf(k as u32));
                Ok(p)
            }
            a::ExprKind::Index { obj, index } => {
                let mut p = self.place(obj, out)?;
                if !matches!(
                    ptl_jit::verify::place_type(&self.types.module, self.f, &p),
                    i::Ty::List(_)
                ) {
                    return unsupported(e.pos, "native indexed mutation requires a list");
                }
                let k = self.expr(index, out)?;
                let k = self.temp(k, out)?;
                p.path.push(b::pi(k));
                Ok(p)
            }
            _ => unsupported(e.pos, "unsupported native assignment place"),
        }
    }
    fn read_place(p: &i::Place) -> i::Expr {
        let mut e = b::var(p.local);
        for path in &p.path {
            e = match path {
                i::PlaceElem::Field(k) => b::field(e, *k),
                i::PlaceElem::Index(k) => b::index(e, k.clone()),
            };
        }
        e
    }
    fn bind_target(
        &mut self,
        t: &a::Target,
        v: i::Expr,
        out: &mut Vec<i::Stmt>,
        at: a::Pos,
    ) -> R<()> {
        match t {
            a::Target::Name(_, p) => {
                let l = self.local(*p)?;
                self.non_null.remove(&self.id(*p)?);
                let v = self.coerce(v, self.f.local_ty(l), at)?;
                out.push(b::set(l, v).at(at.line));
            }
            a::Target::Tuple(ts, _) => {
                let v = self.temp(v, out)?;
                for (k, t) in ts.iter().enumerate() {
                    self.bind_target(t, b::field(v.clone(), k as u32).at(at.line), out, at)?;
                }
            }
        }
        Ok(())
    }
    fn assign_expr(
        &mut self,
        t: &a::Expr,
        v: i::Expr,
        out: &mut Vec<i::Stmt>,
        at: a::Pos,
    ) -> R<()> {
        if let a::ExprKind::Tuple(ts) | a::ExprKind::List(ts) = &t.kind {
            let v = self.temp(v, out)?;
            for (k, t) in ts.iter().enumerate() {
                self.assign_expr(t, b::field(v.clone(), k as u32).at(at.line), out, at)?;
            }
        } else {
            let p = self.place(t, out)?;
            if matches!(t.kind, a::ExprKind::Name(_)) {
                self.non_null.remove(&self.id(t.pos)?);
            }
            let ty = ptl_jit::verify::place_type(&self.types.module, self.f, &p);
            let v = self.coerce(v, ty, at)?;
            out.push(b::assign(p, v).at(at.line));
        }
        Ok(())
    }
    fn block(&mut self, body: &[a::Stmt]) -> R<Vec<i::Stmt>> {
        let mut out = Vec::with_capacity(body.len());
        for s in body {
            self.stmt(s, &mut out)?;
            if stops(s) {
                break;
            }
        }
        Ok(out)
    }
    fn stmt(&mut self, s: &a::Stmt, out: &mut Vec<i::Stmt>) -> R<()> {
        use a::StmtKind as S;
        let at = s.pos;
        match &s.kind {
            S::Bind { value: a::Expr { kind: a::ExprKind::Str { value, .. }, .. }, .. }
                if value.starts_with(crate::ffi::EXPORT_MARKER) => {}
            S::Bind { target, value, .. } => {
                // Named function aliases retain F8's origin and never create a dynamic local.
                if matches!(
                    self.types.hir.expression_type(value.pos),
                    Some(H::Function(_) | H::Builtin { .. })
                ) {
                    return Ok(());
                }
                let v = if let a::Target::Name(_, p) = target {
                    let l = self.local(*p)?;
                    self.expected(value, self.f.local_ty(l), out)?
                } else {
                    self.expr(value, out)?
                };
                self.bind_target(target, v, out, at)?;
            }
            S::Assign { target, value } => {
                if matches!(target.kind, a::ExprKind::Name(_)) {
                    let l = self.local(target.pos)?;
                    if matches!(self.f.local_ty(l), i::Ty::Handle(_)) {
                        if let a::ExprKind::Binary { op: a::BinOp::Add, left, right } = &value.kind {
                            if matches!(left.kind, a::ExprKind::Name(_))
                                && self.local(left.pos).ok() == Some(l)
                                && self.hty(left).ok() == Some(H::Str)
                                && self.hty(right).ok() == Some(H::Str)
                            {
                                self.non_null.remove(&self.id(target.pos)?);
                                self.lower_str_append(l, right, out, at)?;
                                return Ok(());
                            }
                        }
                    }
                }
                let v = if matches!(target.kind, a::ExprKind::Name(_)) {
                    let l = self.local(target.pos)?;
                    self.expected(value, self.f.local_ty(l), out)?
                } else {
                    self.expr(value, out)?
                };
                // RHS precedes evaluation of assignment indexes, including calls and pop.
                let v = self.temp(v, out)?;
                self.assign_expr(target, v, out, at)?;
            }
            S::AugAssign { target, op, value } => {
                if matches!(target.kind, a::ExprKind::Name(_))
                    && *op == a::BinOp::Add
                    && self.hty(target).ok() == Some(H::Str)
                    && self.hty(value).ok() == Some(H::Str)
                {
                    let l = self.local(target.pos)?;
                    if matches!(self.f.local_ty(l), i::Ty::Handle(_)) {
                        self.lower_str_append(l, value, out, at)?;
                        return Ok(());
                    }
                }
                // Augmented assignment evaluates and reads its place before its RHS.
                let p = self.place(target, out)?;
                let mut old = Self::read_place(&p).at(at.line);
                if matches!(self.ety(&old)?, i::Ty::Opt(_))
                    && !matches!(self.hty(target)?, H::Optional(_) | H::None)
                {
                    old = b::unwrap(old).at(at.line);
                }
                let mut rhs_pre = Vec::new();
                let rhs = self.expr(value, &mut rhs_pre)?;
                let old = if rhs_pre.is_empty() {
                    old
                } else {
                    self.temp(old, out)?
                };
                out.extend(rhs_pre);
                let op = binop(*op).ok_or_else(|| LowerError {
                    at,
                    reason: "tensor augmented assignment requires runtime".into(),
                })?;
                let v = if self.hty(target)? == H::Str && matches!(op, i::BinOp::Add | i::BinOp::Mul) {
                    let operation = if op == i::BinOp::Add { "binary.+" } else { "binary.*" };
                    self.host_expr(operation, vec![old, rhs], Some(H::Str), at)?
                } else { self.native_bin(op, old, rhs, at)? };
                let t = ptl_jit::verify::place_type(&self.types.module, self.f, &p);
                let v = self.coerce(v, t, at)?;
                out.push(b::assign(p, v).at(at.line));
            }
            S::Return(v) => match (v, self.f.ret) {
                (None, None) => out.push(b::ret_unit().at(at.line)),
                (Some(e), None) if matches!(e.kind, a::ExprKind::None) => {
                    out.push(b::ret_unit().at(at.line))
                }
                (Some(e), None) => {
                    let v = self.expr(e, out)?;
                    out.push(b::expr(v).at(at.line));
                    out.push(b::ret_unit().at(at.line));
                }
                (Some(e), Some(t)) => {
                    let v = self.expected(e, t, out)?;
                    out.push(b::ret(v).at(at.line));
                }
                (None, Some(t)) if matches!(t, i::Ty::Opt(_)) => {
                    out.push(b::ret(b::none(t)).at(at.line))
                }
                _ => return unsupported(at, "return does not match native signature"),
            },
            S::If { arms, otherwise } => {
                let mut lowered = Vec::new();
                let mut live = Vec::new();
                for arm in arms {
                    let mut pre = Vec::new();
                    let c = self.expr(&arm.cond, &mut pre)?;
                    let flow = self.non_null.clone();
                    self.narrow(&arm.cond, true);
                    let yes = self.block(&arm.body)?;
                    if !block_stops(&arm.body) {
                        live.push(self.non_null.clone());
                    }
                    lowered.push((pre, c, yes, arm.pos));
                    self.non_null = flow;
                    self.narrow(&arm.cond, false);
                }
                let mut tail = if let Some(body) = otherwise {
                    let tail = self.block(body)?;
                    if !block_stops(body) {
                        live.push(self.non_null.clone());
                    }
                    tail
                } else {
                    live.push(self.non_null.clone());
                    Vec::new()
                };
                self.non_null = live.pop().unwrap_or_default();
                for flow in live {
                    self.non_null.retain(|id| flow.contains(id));
                }
                for (mut pre, c, yes, pos) in lowered.into_iter().rev() {
                    pre.push(b::if_(c, yes, tail).at(pos.line));
                    tail = pre;
                }
                out.extend(tail);
            }
            S::While { cond, body } => {
                // A loop may execute zero times or revisit a mutable optional after an assignment.
                self.non_null.clear();
                let mut pre = Vec::new();
                let c = self.expr(cond, &mut pre)?;
                let flow = self.non_null.clone();
                self.narrow(cond, true);
                let mut body = self.block(body)?;
                self.non_null.retain(|id| flow.contains(id));
                if pre.is_empty() {
                    out.push(b::while_(c, body).at(at.line));
                } else {
                    pre.push(b::if_(b::not(c), vec![b::brk().at(at.line)], vec![]).at(at.line));
                    pre.append(&mut body);
                    out.push(b::while_(b::boolean(true), pre).at(at.line));
                }
            }
            S::For { target, iter, body } => {
                self.non_null.clear();
                let flow = self.non_null.clone();
                self.for_loop(target, iter, body, out, at)?;
                self.non_null.retain(|id| flow.contains(id));
            }
            S::Break => out.push(b::brk().at(at.line)),
            S::Continue => out.push(b::cont().at(at.line)),
            S::Pass => {}
            S::Expr(e) => {
                if let a::ExprKind::Call { func, args, kwargs } = &e.kind {
                    if let a::ExprKind::Attr { obj, name, .. } = &func.kind {
                        if name == "append"
                            && args.len() == 1
                            && kwargs.is_empty()
                            && matches!(self.hty(obj)?, H::List(_))
                        {
                            // Methods evaluate receiver indexes before the item argument.
                            let p = self.place(obj, out)?;
                            let t = ptl_jit::verify::place_type(&self.types.module, self.f, &p);
                            let el = self.types.module.elem_of(t).unwrap();
                            let v = self.expected(&args[0], el, out)?;
                            out.push(b::push(p, v).at(at.line));
                            return Ok(());
                        }
                    }
                }
                let v = self.expr(e, out)?;
                out.push(b::expr(v).at(at.line));
            }
            _ => {
                return unsupported(
                    at,
                    "statement requires VM fallback (assert/fail/import/del or unsupported syntax)",
                )
            }
        }
        Ok(())
    }
    fn for_loop(
        &mut self,
        target: &a::Target,
        iter: &a::Expr,
        body: &[a::Stmt],
        out: &mut Vec<i::Stmt>,
        at: a::Pos,
    ) -> R<()> {
        let body = self.block(body)?;
        self.for_loop_ir(target, iter, body, out, at)
    }
    fn for_loop_ir(&mut self, target: &a::Target, iter: &a::Expr,
        body: Vec<i::Stmt>, out: &mut Vec<i::Stmt>, at: a::Pos) -> R<()> {
        if let a::ExprKind::Call { func, args, kwargs } = &iter.kind {
            if matches!(func.kind,a::ExprKind::Name(ref n) if n=="range")
                && self
                    .types
                    .hir
                    .resolution
                    .references
                    .get(&func.pos)
                    .is_none()
                && kwargs.is_empty()
                && (1..=3).contains(&args.len())
            {
                let a::Target::Name(_, p) = target else {
                    return unsupported(target.pos(), "range destructuring is not valid");
                };
                let var = self.local(*p)?;
                let mut vals = Vec::new();
                for e in args {
                    let v = self.expr(e, out)?;
                    vals.push(self.temp(v, out)?);
                }
                let (start, end, step) = match vals.as_slice() {
                    [end] => (b::int(0), end.clone(), None),
                    [start, end] => (start.clone(), end.clone(), None),
                    [start, end, step] => (start.clone(), end.clone(), Some(step.clone())),
                    _ => unreachable!(),
                };
                out.push(i::Stmt {
                    kind: i::StmtKind::ForRange {
                        var,
                        start,
                        end,
                        step,
                        body,
                    },
                    line: at.line,
                });
                return Ok(());
            }
        }
        let v = self.expr(iter, out)?;
        let t = self.ety(&v)?;
        let i::Ty::List(_) = t else {
            return unsupported(
                iter.pos,
                "native iteration currently needs a range or typed list",
            );
        };
        // Value-semantics snapshot: writes to the source cannot alter this iteration.
        let seq = self.temp(v, out)?;
        let counter = self.f.local("$index", i::Ty::I64);
        let mut loop_body = Vec::new();
        self.bind_target(
            target,
            b::index(seq.clone(), b::var(counter)).at(at.line),
            &mut loop_body,
            at,
        )?;
        loop_body.extend(body);
        out.push(b::for_range(counter, b::int(0), b::len(seq), loop_body).at(at.line));
        Ok(())
    }
}
fn block_stops(body: &[a::Stmt]) -> bool {
    body.iter().any(stops)
}
fn stops(s: &a::Stmt) -> bool {
    match &s.kind {
        a::StmtKind::Return(_) | a::StmtKind::Break | a::StmtKind::Continue => true,
        a::StmtKind::If {
            arms,
            otherwise: Some(other),
        } => arms.iter().all(|a| block_stops(&a.body)) && block_stops(other),
        _ => false,
    }
}
fn int_constant(e: &a::Expr) -> Option<i64> {
    match &e.kind {
        a::ExprKind::Int(n) => Some(*n),
        a::ExprKind::Unary {
            op: a::UnaryOp::Pos,
            operand,
        } => int_constant(operand),
        a::ExprKind::Unary {
            op: a::UnaryOp::Neg,
            operand,
        } => int_constant(operand)?.checked_neg(),
        _ => None,
    }
}
fn binop(op: a::BinOp) -> Option<i::BinOp> {
    Some(match op {
        a::BinOp::Add => i::BinOp::Add,
        a::BinOp::Sub => i::BinOp::Sub,
        a::BinOp::Mul => i::BinOp::Mul,
        a::BinOp::Div => i::BinOp::Div,
        a::BinOp::FloorDiv => i::BinOp::FloorDiv,
        a::BinOp::Mod => i::BinOp::Mod,
        a::BinOp::Pow => i::BinOp::Pow,
        a::BinOp::BitAnd => i::BinOp::BitAnd,
        a::BinOp::BitOr => i::BinOp::BitOr,
        a::BinOp::BitXor => i::BinOp::BitXor,
        a::BinOp::Shl => i::BinOp::Shl,
        a::BinOp::Shr => i::BinOp::Shr,
        a::BinOp::MatMul => return None,
    })
}
fn cmpop(op: a::CmpOp) -> Option<i::BinOp> {
    Some(match op {
        a::CmpOp::Eq => i::BinOp::Eq,
        a::CmpOp::Ne => i::BinOp::Ne,
        a::CmpOp::Lt => i::BinOp::Lt,
        a::CmpOp::Le => i::BinOp::Le,
        a::CmpOp::Gt => i::BinOp::Gt,
        a::CmpOp::Ge => i::BinOp::Ge,
        _ => return None,
    })
}
fn expr_name(e: &a::ExprKind) -> &'static str {
    match e {
        a::ExprKind::Comp { .. } => "comprehension",
        a::ExprKind::Lambda { .. } => "lambda",
        a::ExprKind::Dict(_) => "dict literal",
        a::ExprKind::Set(_) => "set literal",
        a::ExprKind::FStr { .. } => "f-string",
        a::ExprKind::Slice { .. } => "slice",
        _ => "unsupported",
    }
}
fn remap_block(body: &mut [i::Stmt], map: &[Option<i::FuncId>]) {
    visit_block(body, &mut |e| {
        if let i::ExprKind::Call(ref mut id, _) = e.kind {
            *id = map[id.0 as usize].expect("retained callee");
        }
    });
}
fn visit_block(body: &mut [i::Stmt], f: &mut impl FnMut(&mut i::Expr)) {
    for s in body {
        match &mut s.kind {
            i::StmtKind::Set(_, e) | i::StmtKind::Expr(e) => visit_expr(e, f),
            i::StmtKind::Assign(p, e) | i::StmtKind::Push(p, e) => {
                for path in &mut p.path {
                    if let i::PlaceElem::Index(e) = path {
                        visit_expr(e, f);
                    }
                }
                visit_expr(e, f);
            }
            i::StmtKind::Pop(p, _) => {
                for path in &mut p.path {
                    if let i::PlaceElem::Index(e) = path {
                        visit_expr(e, f);
                    }
                }
            }
            i::StmtKind::If(e, yes, no) => {
                visit_expr(e, f);
                visit_block(yes, f);
                visit_block(no, f);
            }
            i::StmtKind::While(e, body) => {
                visit_expr(e, f);
                visit_block(body, f);
            }
            i::StmtKind::ForRange {
                start,
                end,
                step,
                body,
                ..
            } => {
                visit_expr(start, f);
                visit_expr(end, f);
                if let Some(e) = step {
                    visit_expr(e, f);
                }
                visit_block(body, f);
            }
            i::StmtKind::Return(Some(e)) => visit_expr(e, f),
            _ => {}
        }
    }
}
fn visit_expr(e: &mut i::Expr, f: &mut impl FnMut(&mut i::Expr)) {
    match &mut e.kind {
        i::ExprKind::Unary(_, a)
        | i::ExprKind::IsNone(a)
        | i::ExprKind::Unwrap(a)
        | i::ExprKind::Some(_, a)
        | i::ExprKind::Field(a, _)
        | i::ExprKind::Len(a) => visit_expr(a, f),
        i::ExprKind::Binary(_, a, b)
        | i::ExprKind::Index(a, b)
        | i::ExprKind::TensorDim(a, b)
        | i::ExprKind::ListRepeat(_, a, b) => {
            visit_expr(a, f);
            visit_expr(b, f);
        }
        i::ExprKind::Cond(c, a, b) => {
            visit_expr(c, f);
            visit_expr(a, f);
            visit_expr(b, f);
        }
        i::ExprKind::Call(_, args)
        | i::ExprKind::CallHost(_, args)
        | i::ExprKind::Record(_, args)
        | i::ExprKind::List(_, args) => {
            for a in args {
                visit_expr(a, f);
            }
        }
        i::ExprKind::TensorGet(a, ix) => {
            visit_expr(a, f);
            for k in ix {
                visit_expr(k, f);
            }
        }
        _ => {}
    }
    f(e);
}

#[path="../ffi/lower.rs"]
mod ffi;
