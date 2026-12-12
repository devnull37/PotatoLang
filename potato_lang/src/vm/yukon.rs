//! P1: resolved Yukon syntax -> lazy `ptl_vm` register bytecode.
//! Bytecode consumes the resolved syntax; written annotations guard dynamic boundaries.
use crate::{
    error::diag::{Diag, Frame},
    yukon::{
        ast::*,
        fx::FxHashMap,
        resolver::{BindingKind, CheckedProgram, Resolution},
    },
};
use ptl_rt::{builtins, Fault, Func, FuncKind, Value};
use ptl_vm::bytecode as bc;
use std::{cell::OnceCell, ops::Deref, rc::Rc};

#[derive(Clone)]
enum ResRef<'a> {
    Borrowed(&'a Resolution),
    Owned(Rc<Resolution>),
}
impl Deref for ResRef<'_> {
    type Target = Resolution;
    #[inline]
    fn deref(&self) -> &Resolution {
        match self {
            ResRef::Borrowed(r) => r,
            ResRef::Owned(r) => r,
        }
    }
}

#[derive(Clone)]
enum SrcRef<'a> {
    Borrowed(&'a str),
    Owned(Rc<String>),
}
impl Deref for SrcRef<'_> {
    type Target = str;
    #[inline]
    fn deref(&self) -> &str {
        match self {
            SrcRef::Borrowed(s) => s,
            SrcRef::Owned(s) => s.as_str(),
        }
    }
}

#[derive(Clone)]
enum Unit {
    Fn(Stmt),
    Lambda(Expr),
}
#[derive(Clone)]
struct Context<'a> {
    resolution: ResRef<'a>,
    globals: FxHashMap<usize, u32>,
    functions: FxHashMap<usize, u32>,
    lambdas: FxHashMap<Pos, u32>,
    frame_scopes: Vec<usize>,
    imports: FxHashMap<String, Rc<Context<'static>>>,
    import_entries: FxHashMap<String, u32>,
    file: String,
    source: SrcRef<'a>,
}
struct Build {
    functions: Vec<bc::Function>,
    globals: Vec<String>,
    tests: Vec<(String, u32)>,
}
/// Compile only the entry now. Function bodies remain untranslated until the first call.
pub fn compile(checked: &CheckedProgram, source: &str, file: &str) -> Result<bc::Program, Diag> {
    if let Some(d) = checked.diags.iter().find(|d| d.is_error()) {
        return Err(d.clone());
    }
    compile_resolved(&checked.program, &checked.resolution, source, file)
}
/// P1's HIR entry point. Type tables remain available to later quickening/JIT packages;
/// tier 0 lowers resolved syntax and keeps dynamic values in the shared runtime format.
pub fn compile_hir(
    hir: &crate::yukon::hir::Hir,
    source: &str,
    file: &str,
) -> Result<bc::Program, Diag> {
    compile_resolved(&hir.program, &hir.resolution, source, file)
}
fn compile_resolved(
    ast: &Program,
    resolution: &Resolution,
    source: &str,
    file: &str,
) -> Result<bc::Program, Diag> {
    super::threads::install(source, file);
    compile_resolved_untracked(ast, resolution, source, file)
}
/// `compile_hir` without (re)installing the thread runner: used by the runner itself and the sandbox.
pub(crate) fn compile_hir_untracked(
    hir: &crate::yukon::hir::Hir,
    source: &str,
    file: &str,
) -> Result<bc::Program, Diag> {
    compile_resolved_untracked(&hir.program, &hir.resolution, source, file)
}
fn compile_resolved_untracked(
    ast: &Program,
    resolution: &Resolution,
    source: &str,
    file: &str,
) -> Result<bc::Program, Diag> {
    let mut build = Build {
        functions: vec![],
        globals: vec![],
        tests: vec![],
    };
    let entry = build
        .root_module(ast, resolution, source, file)
        .map_err(|f| Diag::new(f.code, f.msg))?;
    let program = bc::Program {
        functions: build.functions,
        globals: build.globals,
        entry,
        tests: build.tests,
    };
    program.functions[entry as usize]
        .get()
        .map_err(|f| Diag::new(f.code, f.msg))?;
    Ok(program)
}
impl Build {
    /// Compile the root module without cloning `Resolution`, `source`, or `program.body` when
    /// there are no deferred functions, lambdas, or imported modules.
    fn root_module(
        &mut self,
        program: &Program,
        resolution: &Resolution,
        source: &str,
        file: &str,
    ) -> Result<u32, Fault> {
        let has_nested = !resolution.modules.is_empty()
            || program.body.iter().any(|s| {
                matches!(
                    s.kind,
                    StmtKind::Fn { .. } | StmtKind::Record { .. } | StmtKind::Test { .. }
                )
            })
            || has_lambda(&program.body);
        if !has_nested {
            let mut globals = FxHashMap::default();
            for (id, b) in resolution
                .bindings
                .iter()
                .enumerate()
                .filter(|(_, b)| b.scope == 0)
            {
                let slot = self.globals.len() as u32;
                self.globals.push(b.name.clone());
                globals.insert(id, slot);
            }
            let entry = self.functions.len() as u32;
            let ctx = Context {
                resolution: ResRef::Borrowed(resolution),
                globals,
                functions: FxHashMap::default(),
                lambdas: FxHashMap::default(),
                frame_scopes: vec![0],
                imports: FxHashMap::default(),
                import_entries: FxHashMap::default(),
                file: file.into(),
                source: SrcRef::Borrowed(source),
            };
            let proto = Compiler::new(&ctx, 0).module_body(&program.body)?;
            self.functions.push(bc::Function {
                name: "<module>".into(),
                file: file.into(),
                code: OnceCell::from(Rc::new(proto)),
                compile: Box::new(|| Err(Fault::new("I799", "entry already compiled"))),
            });
            return Ok(entry);
        }
        let (_, entry) = self.module(program, resolution, source, file)?;
        Ok(entry)
    }

    fn module(
        &mut self,
        program: &Program,
        resolution: &Resolution,
        source: &str,
        file: &str,
    ) -> Result<(Rc<Context<'static>>, u32), Fault> {
        let mut ctx = Context {
            resolution: ResRef::Owned(Rc::new(resolution.clone())),
            globals: FxHashMap::default(),
            functions: FxHashMap::default(),
            lambdas: FxHashMap::default(),
            frame_scopes: vec![],
            imports: FxHashMap::default(),
            import_entries: FxHashMap::default(),
            file: file.into(),
            source: SrcRef::Owned(Rc::new(source.into())),
        };
        let mut names: Vec<_> = resolution.modules.keys().cloned().collect();
        names.sort();
        for name in names {
            let m = &resolution.modules[&name];
            let (c, e) = self.module(&m.program, &m.resolution, &m.source, &m.file)?;
            ctx.imports.insert(name.clone(), c);
            ctx.import_entries.insert(name, e);
        }
        for (id, b) in resolution
            .bindings
            .iter()
            .enumerate()
            .filter(|(_, b)| b.scope == 0)
        {
            let slot = self.globals.len() as u32;
            self.globals.push(b.name.clone());
            ctx.globals.insert(id, slot);
        }
        let entry = self.functions.len() as u32;
        // Reserve entries before collecting lambda indices.
        self.functions.push(dummy());
        let mut units: Vec<(u32, Unit, usize)> = Vec::new();
        let mut frame_scopes = vec![0usize];
        for s in &program.body {
            match &s.kind {
                StmtKind::Fn { name_pos, .. } | StmtKind::Record { name_pos, .. } => {
                    let id = self.functions.len() as u32;
                    self.functions.push(dummy());
                    if let Some(b) = resolution.references.get(name_pos) {
                        ctx.functions.insert(*b, id);
                    }
                    let scope = resolution.scope_at.get(&s.pos).copied().unwrap_or(0);
                    frame_scopes.push(scope);
                    units.push((id, Unit::Fn(s.clone()), scope));
                }
                StmtKind::Test { name, .. } => {
                    let id = self.functions.len() as u32;
                    self.functions.push(dummy());
                    self.tests.push((name.clone(), id));
                    let scope = resolution.scope_at[&s.pos];
                    frame_scopes.push(scope);
                    units.push((id, Unit::Fn(s.clone()), scope));
                }
                _ => {}
            }
        }
        let mut lambdas = Vec::new();
        visit_block(&program.body, &mut |e| {
            if matches!(e.kind, ExprKind::Lambda { .. }) {
                lambdas.push(e.clone())
            }
        });
        for e in lambdas {
            let id = self.functions.len() as u32;
            self.functions.push(dummy());
            ctx.lambdas.insert(e.pos, id);
            let scope = resolution.scope_at[&e.pos];
            frame_scopes.push(scope);
            units.push((id, Unit::Lambda(e), scope));
        }
        ctx.frame_scopes = frame_scopes;
        let ctx = Rc::new(ctx);
        // Compile `<module>` eagerly by borrowing `&program.body` (zero AST clones).
        let entry_proto = Compiler::new(&ctx, 0).module_body(&program.body)?;
        self.functions[entry as usize] = bc::Function {
            name: "<module>".into(),
            file: file.into(),
            code: OnceCell::from(Rc::new(entry_proto)),
            compile: Box::new(|| Err(Fault::new("I799", "entry already compiled"))),
        };
        for (id, unit, scope) in units {
            let c = ctx.clone();
            let name = match &unit {
                Unit::Fn(s) => match &s.kind {
                    StmtKind::Fn { name, .. } => format!("fn {name}"),
                    StmtKind::Record { name, .. } => format!("type {name}"),
                    StmtKind::Test { name, .. } => format!("test \"{name}\""),
                    _ => unreachable!(),
                },
                Unit::Lambda(_) => "fn <lambda>".into(),
            };
            self.functions[id as usize] = bc::Function {
                name,
                file: file.into(),
                code: OnceCell::new(),
                compile: Box::new(move || Compiler::new(&c, scope).unit(&unit)),
            };
        }
        Ok((ctx, entry))
    }
}

fn has_lambda(body: &[Stmt]) -> bool {
    let mut found = false;
    visit_block(body, &mut |e| {
        if matches!(e.kind, ExprKind::Lambda { .. }) {
            found = true;
        }
    });
    found
}
fn dummy() -> bc::Function {
    bc::Function {
        name: String::new(),
        file: String::new(),
        code: OnceCell::new(),
        compile: Box::new(|| Err(Fault::new("I799", "uninitialized bytecode function"))),
    }
}
struct Loop {
    start: u32,
    breaks: Vec<usize>,
    continues: Vec<usize>,
    /// Python-dialect `try` bodies open when the loop started.
    tries: u32,
}
struct Compiler<'c, 'a> {
    ctx: &'c Context<'a>,
    scope: usize,
    p: bc::Proto,
    slots: FxHashMap<usize, u32>,
    next: u32,
    loops: Vec<Loop>,
    /// Python-dialect `try` bodies open at this point of the function.
    tries: u32,
    statement: Pos,
    returns: Option<Type>,
}
impl<'c, 'a> Compiler<'c, 'a> {
    fn new(ctx: &'c Context<'a>, scope: usize) -> Self {
        Self {
            p: bc::Proto {
                file: ctx.file.clone(),
                ..Default::default()
            },
            ctx,
            scope,
            slots: FxHashMap::default(),
            next: 0,
            loops: vec![],
            tries: 0,
            statement: Pos::default(),
            returns: None,
        }
    }
    fn reg(&mut self) -> u32 {
        let r = self.next;
        self.next += 1;
        self.p.nregs = self.p.nregs.max(self.next as usize);
        r
    }
    fn slot(&mut self, id: usize) -> u32 {
        if let Some(r) = self.slots.get(&id) {
            return *r;
        }
        let r = self.reg();
        self.slots.insert(id, r);
        self.p
            .locals
            .push((self.ctx.resolution.bindings[id].name.clone(), r));
        r
    }
    fn emit(&mut self, op: bc::Op, pos: Pos) -> usize {
        let i = self.p.code.len();
        self.p.code.push(op);
        self.p.spans.push(span(pos));
        self.p.statement_spans.push(span(self.statement));
        i
    }
    fn patch(&mut self, i: usize) {
        let n = self.p.code.len() as u32;
        self.p.code[i].patch(n);
    }
    fn constant(&mut self, v: Value, pos: Pos) -> u32 {
        let r = self.reg();
        let k = self.p.constants.len() as u32;
        self.p.constants.push(v);
        self.emit(bc::Op::Const(r, k), pos);
        r
    }
    fn named(&mut self, n: &str) -> u32 {
        if let Some(i) = self.p.names.iter().position(|s| s == n) {
            i as u32
        } else {
            let i = self.p.names.len() as u32;
            self.p.names.push(n.into());
            i
        }
    }
    fn module_body(mut self, body: &[Stmt]) -> Result<bc::Proto, Fault> {
        self.p.name = "<module>".into();
        self.compile_body(Pos::default(), &[], body, None, None)
    }

    fn unit(mut self, u: &Unit) -> Result<bc::Proto, Fault> {
        if let Unit::Fn(Stmt {
            kind: StmtKind::Fn { returns, .. },
            ..
        }) = u
        {
            self.returns = returns.clone();
        }
        match u {
            Unit::Fn(s) => match &s.kind {
                StmtKind::Fn {
                    name, params, body, ..
                } => {
                    self.p.name = format!("fn {name}");
                    self.compile_body(s.pos, params, body, None, None)
                }
                StmtKind::Test { name, body, .. } => {
                    self.p.name = format!("test \"{name}\"");
                    self.compile_body(s.pos, &[], body, None, None)
                }
                StmtKind::Record { name, fields, .. } => {
                    self.p.name = format!("type {name}");
                    self.compile_body(s.pos, fields, &[], None, Some(name.as_str()))
                }
                _ => unreachable!(),
            },
            Unit::Lambda(e) => {
                let ExprKind::Lambda { params, body } = &e.kind else {
                    unreachable!()
                };
                self.p.name = "fn <lambda>".into();
                let owned_params: Vec<Param> = params
                    .iter()
                    .map(|p| Param {
                        name: p.name.clone(),
                        name_pos: p.pos,
                        pos: p.pos,
                        default: p.default.clone(),
                        mutable: false,
                        annotation: None,
                    })
                    .collect();
                self.compile_body(e.pos, &owned_params, &[], Some(body.as_ref()), None)
            }
        }
    }

    fn compile_body(
        mut self,
        pos: Pos,
        params: &[Param],
        body: &[Stmt],
        lambda: Option<&Expr>,
        record: Option<&str>,
    ) -> Result<bc::Proto, Fault> {
        if self.p.name.is_empty() {
            self.p.name = "<module>".into();
        }
        self.statement = pos;
        self.p.definition = span(pos);
        self.p.source = self.ctx.source.to_string();
        let mut global_ids: Vec<_> = self
            .ctx
            .globals
            .iter()
            .map(|(id, slot)| (*id, *slot))
            .collect();
        global_ids.sort();
        self.p.globals = global_ids
            .into_iter()
            .map(|(id, slot)| (self.ctx.resolution.bindings[id].name.clone(), slot))
            .collect();
        self.p.params = params.iter().map(|p| p.name.clone()).collect();
        self.p.required = params.iter().take_while(|p| p.default.is_none()).count();
        for p in params {
            let r = self.reg();
            if record.is_none() {
                let id = self.ctx.resolution.scopes[self.scope]
                    .binding(&p.name)
                    .ok_or_else(|| Fault::new("I799", "parameter missing from resolution"))?;
                self.slots.insert(id, r);
                self.p.locals.push((p.name.clone(), r));
            }
        }
        if lambda.is_some() {
            let captures = self.ctx.resolution.scopes[self.scope].captures.clone();
            for id in captures {
                let r = self.slot(id);
                self.p.capture_slots.push(r);
            }
        }
        // All bindings owned by this frame, including comprehension scopes, precede temps.
        for id in 0..self.ctx.resolution.bindings.len() {
            let b = &self.ctx.resolution.bindings[id];
            if b.scope == self.scope && self.scope != 0 {
                self.slot(id);
            }
        }
        // Reserve comprehension locals before expression/statement register reuse.
        for id in 0..self.ctx.resolution.bindings.len() {
            let mut scope = self.ctx.resolution.bindings[id].scope;
            while scope != self.scope && scope != 0 {
                if !self.ctx.frame_scopes.contains(&scope) {
                    scope = self.ctx.resolution.scopes[scope].parent.unwrap_or(0);
                } else {
                    break;
                }
            }
            if scope == self.scope && self.ctx.resolution.bindings[id].scope != 0 {
                self.slot(id);
            }
        }
        for (i, p) in params.iter().enumerate() {
            if let Some(e) = &p.default {
                let j = self.emit(bc::Op::Provided(i as u32, 0), e.pos);
                let r = self.expr(e)?;
                self.emit(bc::Op::Move(i as u32, r), e.pos);
                self.patch(j);
            }
            if let Some(ty) = &p.annotation {
                self.guard(i as u32, ty, pos, true);
            }
        }
        if let Some(name) = record {
            self.p.record = Some(ptl_rt::RecordType::new(
                name,
                &params.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(),
            ));
            let r = self.reg();
            self.emit(bc::Op::Record(r, 0, params.len() as u32), pos);
            self.emit(bc::Op::Return(r), pos);
        } else if let Some(e) = lambda {
            let r = self.expr(e)?;
            self.emit(bc::Op::Return(r), e.pos);
        } else {
            if self.scope != 0 {
                self.emit(bc::Op::Native, pos);
            }
            if self.scope == 0 {
                let mut pairs: Vec<_> = self.ctx.functions.iter().map(|(b, f)| (*b, *f)).collect();
                pairs.sort();
                for (b, f) in pairs {
                    let name = self.ctx.resolution.bindings[b].name.clone();
                    let r = self.constant(
                        Value::Func(Func::new(FuncKind::User(f), &name, vec![])),
                        pos,
                    );
                    self.emit(bc::Op::GlobalSet(self.ctx.globals[&b], r), pos);
                }
            }
            self.block(body)?;
            let r = self.constant(Value::None, pos);
            if let Some(ty) = self.returns.clone() {
                self.guard(r, &ty, pos, false);
            }
            self.emit(bc::Op::Return(r), pos);
        }
        let mut locals: Vec<_> = self
            .slots
            .iter()
            .map(|(id, r)| (*id, self.ctx.resolution.bindings[*id].name.clone(), *r))
            .collect();
        locals.sort_by_key(|(id, _, _)| *id);
        self.p.locals = locals.into_iter().map(|(_, n, r)| (n, r)).collect();
        Ok(self.p)
    }
    fn guard(&mut self, r: u32, ty: &Type, pos: Pos, param: bool) {
        let i = self.p.guards.len() as u32;
        self.p.guards.push((type_spec(ty), ty.dump()));
        self.emit(bc::Op::Guard(r, i, param), pos);
    }
    fn discard(&mut self, r: u32, pos: Pos) {
        if !self.slots.values().any(|slot| *slot == r) {
            self.emit(bc::Op::Clear(r, r + 1), pos);
        }
    }
    fn scalar_argument(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Bool(_) | ExprKind::None => true,
            ExprKind::Name(_) => self.ctx.resolution.references.get(&e.pos)
                .and_then(|id| self.ctx.resolution.bindings[*id].annotation.as_ref())
                .is_some_and(|t| matches!(&t.kind, TypeKind::Name(n) if matches!(n.as_str(), "int" | "bool" | "None"))),
            ExprKind::Unary { op, operand } => *op == UnaryOp::Not || self.scalar_argument(operand),
            ExprKind::Binary { left, right, .. } => self.scalar_argument(left) && self.scalar_argument(right),
            ExprKind::BoolOp { values, .. } => values.iter().all(|e| self.scalar_argument(e)),
            _ => false,
        }
    }
    fn read(&mut self, id: usize, pos: Pos) -> u32 {
        if let Some(r) = self.slots.get(&id).copied() {
            if self.ctx.resolution.bindings[id].kind == BindingKind::Param {
                return r;
            }
            if self.ctx.resolution.bindings[id].kind == BindingKind::Let {
                self.emit(bc::Op::Check(r), pos);
                return r;
            }
        }
        let r = self.reg();
        if let Some(s) = self.slots.get(&id).copied() {
            self.emit(bc::Op::Check(s), pos);
            self.emit(bc::Op::Move(r, s), pos);
        } else if let Some(g) = self.ctx.globals.get(&id).copied() {
            self.emit(bc::Op::GlobalGet(r, g), pos);
        } else {
            let s = self.slot(id);
            self.emit(bc::Op::Check(s), pos);
            self.emit(bc::Op::Move(r, s), pos);
        }
        r
    }
    fn write(&mut self, id: usize, r: u32, pos: Pos) {
        if let Some(ty) = self.ctx.resolution.bindings[id].annotation.clone() {
            self.guard(r, &ty, self.statement, false);
        }
        if let Some(g) = self
            .ctx
            .globals
            .get(&id)
            .copied()
            .filter(|_| !self.slots.contains_key(&id))
        {
            self.emit(bc::Op::GlobalSet(g, r), pos);
        } else {
            let s = self.slot(id);
            self.emit(bc::Op::Move(s, r), pos);
        }
    }
    fn binding(&self, pos: Pos) -> Result<usize, Fault> {
        self.ctx
            .resolution
            .references
            .get(&pos)
            .copied()
            .ok_or_else(|| {
                Fault::new(
                    "I799",
                    format!("unresolved name at {}:{}", pos.line, pos.col),
                )
            })
    }
    fn optional(&mut self, e: &Option<Box<Expr>>, pos: Pos) -> Result<u32, Fault> {
        match e {
            Some(e) => self.expr(e),
            None => Ok(self.constant(Value::None, pos)),
        }
    }
    fn expr(&mut self, e: &Expr) -> Result<u32, Fault> {
        use ExprKind::*;
        let pos = e.pos;
        Ok(match &e.kind {
            Int(v) => self.constant(Value::Int(*v), pos),
            Float(v) => self.constant(Value::Float(*v), pos),
            Str { value, .. } => self.constant(Value::str(value), pos),
            Bool(v) => self.constant(Value::Bool(*v), pos),
            None => self.constant(Value::None, pos),
            Name(_) if self.ctx.resolution.references.contains_key(&pos) => {
                let id = self.binding(pos)?;
                self.read(id, pos)
            }
            Name(_) | Attr { .. } if self.ctx.resolution.builtins.contains_key(&pos) => {
                let n = self.ctx.resolution.builtins[&pos];
                let v = builtins::constant(n)
                    .or_else(|| builtins::function(n))
                    .ok_or_else(|| Fault::wrong_type(format!("module '{n}' is not a value")))?;
                self.constant(v, pos)
            }
            Name(_) => {
                let id = self.binding(pos)?;
                self.read(id, pos)
            }
            Unary { op, operand } => {
                let a = self.expr(operand)?;
                let r = self.reg();
                self.emit(bc::Op::Unary(unary(*op), r, a), pos);
                r
            }
            Binary { op, left, right } => {
                let a = self.expr(left)?;
                let b = self.expr(right)?;
                let r = self.reg();
                self.emit(bc::Op::Binary(binary(*op), r, a, b), pos);
                r
            }
            BoolOp { op, values } => {
                let r = self.reg();
                let mut jumps = vec![];
                for (i, e) in values.iter().enumerate() {
                    let a = self.expr(e)?;
                    self.emit(bc::Op::Bool(r, a), e.pos);
                    if i + 1 < values.len() {
                        jumps.push(self.emit(
                            bc::Op::Branch(r, *op == crate::yukon::ast::BoolOp::Or, 0),
                            e.pos,
                        ));
                    }
                }
                for j in jumps {
                    self.patch(j);
                }
                r
            }
            Compare { first, ops, rest } => {
                let mut a = self.expr(first)?;
                let r = self.reg();
                let mut jumps = vec![];
                for (i, (op, e)) in ops.iter().zip(rest).enumerate() {
                    let b = self.expr(e)?;
                    self.emit(bc::Op::Compare(compare(*op), r, a, b), pos);
                    a = b;
                    if i + 1 < ops.len() {
                        jumps.push(self.emit(bc::Op::Branch(r, false, 0), pos));
                    }
                }
                for j in jumps {
                    self.patch(j);
                }
                r
            }
            IfExp { cond, then, other } => {
                let c = self.expr(cond)?;
                let r = self.reg();
                let j = self.emit(bc::Op::Branch(c, false, 0), cond.pos);
                let a = self.expr(then)?;
                self.emit(bc::Op::Move(r, a), then.pos);
                let end = self.emit(bc::Op::Jump(0), pos);
                self.patch(j);
                let b = self.expr(other)?;
                self.emit(bc::Op::Move(r, b), other.pos);
                self.patch(end);
                r
            }
            Call { func, args, kwargs } => self.call(func, args, kwargs, pos)?,
            Attr { obj, name, .. } => {
                if let ExprKind::Name(module) = &obj.kind {
                    if let Some(c) = self.ctx.imports.get(module).cloned() {
                        if let Some(id) = c.resolution.scopes[0].binding(name) {
                            let r = self.reg();
                            self.emit(bc::Op::GlobalGet(r, c.globals[&id]), pos);
                            return Ok(r);
                        }
                    }
                }
                let a = self.expr(obj)?;
                let n = self.named(name);
                let r = self.reg();
                self.emit(bc::Op::Attr(r, a, n), pos);
                r
            }
            Index { obj, index } => {
                let a = self.expr(obj)?;
                let r = self.reg();
                if let ExprKind::Slice { lo, hi, step } = &index.kind {
                    let lo = self.optional(lo, pos)?;
                    let hi = self.optional(hi, pos)?;
                    let step = self.optional(step, pos)?;
                    self.emit(bc::Op::Slice(r, a, lo, hi, step), pos);
                } else if matches!(index.kind, ExprKind::Tuple(_) | ExprKind::Ellipsis) {
                    let ps = self.index_parts(index)?;
                    let i = self.p.indices.len() as u32;
                    self.p.indices.push(ps);
                    self.emit(bc::Op::TensorIndex(r, a, i), pos);
                } else {
                    let i = self.expr(index)?;
                    self.emit(bc::Op::Index(r, a, i), pos);
                }
                self.discard(a, pos);
                r
            }
            List(xs) | Tuple(xs) | Set(xs) => {
                let r = self.reg();
                self.emit(bc::Op::List(r), pos);
                for x in xs {
                    if let Starred(x) = &x.kind {
                        let a = self.expr(x)?;
                        self.emit(bc::Op::Extend(r, a), x.pos);
                    } else {
                        let a = self.expr(x)?;
                        self.emit(bc::Op::Append(r, a), x.pos);
                    }
                }
                if matches!(e.kind, Tuple(_)) {
                    self.emit(bc::Op::Tuple(r), pos);
                }
                if matches!(e.kind, Set(_)) {
                    self.emit(bc::Op::SetLiteral(r, xs.iter().all(literal_constant)), pos);
                }
                r
            }
            Dict(items) => {
                let r = self.reg();
                self.emit(bc::Op::Dict(r), pos);
                for item in items {
                    match item {
                        DictItem::Pair(k, v) => {
                            let k = self.expr(k)?;
                            let v = self.expr(v)?;
                            self.emit(bc::Op::DictInsert(r, k, v), pos);
                        }
                        DictItem::Spread(e) => {
                            let s = self.expr(e)?;
                            self.emit(bc::Op::DictUpdate(r, s), pos);
                        }
                    }
                }
                r
            }
            Lambda { .. } => {
                let id = self.ctx.lambdas[&pos];
                let scope = self.ctx.resolution.scope_at[&pos];
                let ids = self.ctx.resolution.scopes[scope].captures.clone();
                let mut captures = vec![];
                for id in ids {
                    captures.push(self.read(id, pos));
                }
                let i = self.p.closures.len() as u32;
                self.p.closures.push(bc::Closure {
                    function: id,
                    captures,
                });
                let r = self.reg();
                self.emit(bc::Op::Closure(r, i), pos);
                r
            }
            Comp { kind, elt, gens } => {
                let r = self.reg();
                self.emit(
                    if *kind == CompKind::Set {
                        bc::Op::Set(r)
                    } else {
                        bc::Op::List(r)
                    },
                    pos,
                );
                self.comprehension(gens, 0, r, elt, Option::None)?;
                r
            }
            DictComp { key, value, gens } => {
                let r = self.reg();
                self.emit(bc::Op::Dict(r), pos);
                self.comprehension(gens, 0, r, key, Some(value))?;
                r
            }
            FStr { parts, .. } => self.fparts(parts, pos)?,
            Error | Ellipsis | Slice { .. } | Starred(_) => {
                return Err(Fault::new(
                    "I799",
                    format!("unsupported bytecode expression: {}", e.dump()),
                ))
            }
        })
    }
    fn fparts(&mut self, parts: &[FPart], pos: Pos) -> Result<u32, Fault> {
        let r = self.constant(Value::str(""), pos);
        for p in parts {
            match p {
                FPart::Lit(s) => {
                    let a = self.constant(Value::str(s), pos);
                    self.emit(bc::Op::Concat(r, a), pos);
                }
                FPart::Field(f) => {
                    if let Some(d) = &f.debug {
                        let a = self.constant(Value::str(d), f.pos);
                        self.emit(bc::Op::Concat(r, a), f.pos);
                    }
                    let a = self.expr(&f.expr)?;
                    let spec = match &f.spec {
                        Some(FSpec::Static(s)) => self.constant(Value::str(&s.text()), f.pos),
                        Some(FSpec::Dynamic(ps)) => self.fparts(ps, f.pos)?,
                        None => self.constant(Value::str(""), f.pos),
                    };
                    let v = self.reg();
                    let conv = f
                        .conv
                        .or_else(|| {
                            if f.debug.is_some() && f.spec.is_none() {
                                Some('r')
                            } else {
                                None
                            }
                        })
                        .unwrap_or('\0') as u8;
                    self.emit(bc::Op::Format(v, a, spec, conv), f.pos);
                    self.emit(bc::Op::Concat(r, v), f.pos);
                }
            }
        }
        Ok(r)
    }
    fn call(
        &mut self,
        func: &Expr,
        args: &[Expr],
        kwargs: &[Keyword],
        pos: Pos,
    ) -> Result<u32, Fault> {
        let mut writeback = None;
        let callee = if let Some(n) =
            self.ctx
                .resolution
                .builtins
                .get(&func.pos)
                .copied()
                .filter(|_| {
                    !matches!(func.kind, ExprKind::Name(_))
                        || !self.ctx.resolution.references.contains_key(&func.pos)
                }) {
            if n == "random.shuffle" {
                let receiver = args
                    .first()
                    .ok_or_else(|| Fault::wrong_type("shuffle needs a receiver"))?;
                let p = self.place(receiver)?;
                let r = self.reg();
                self.emit(bc::Op::PlaceGet(r, p), pos);
                writeback = Some((p, r));
                bc::Callee::MutBuiltin {
                    receiver: r,
                    name: n.into(),
                }
            } else {
                bc::Callee::Builtin(n.into())
            }
        } else if let ExprKind::Name(_) = &func.kind {
            let id = self.binding(func.pos)?;
            if let Some(f) = self.ctx.functions.get(&id) {
                bc::Callee::Direct(*f)
            } else {
                bc::Callee::Value(self.expr(func)?)
            }
        } else if let ExprKind::Attr { obj, name, .. } = &func.kind {
            if matches!(&obj.kind,ExprKind::Name(n) if self.ctx.imports.contains_key(n)) {
                bc::Callee::Value(self.expr(func)?)
            } else {
                let r = if self.mutable_root(obj) {
                    let p = self.place(obj)?;
                    let r = self.reg();
                    self.emit(bc::Op::PlaceGet(r, p), obj.pos);
                    writeback = Some((p, r));
                    r
                } else {
                    self.expr(obj)?
                };
                bc::Callee::Method {
                    receiver: r,
                    name: name.clone(),
                }
            }
        } else {
            bc::Callee::Value(self.expr(func)?)
        };
        let skip = usize::from(matches!(callee, bc::Callee::MutBuiltin { .. }));
        let mut regs = vec![];
        for a in args.iter().skip(skip) {
            if let ExprKind::Starred(e) = &a.kind {
                regs.push((self.expr(e)?, true));
            } else {
                regs.push((self.expr(a)?, false));
            }
        }
        let mut kw = vec![];
        for k in kwargs {
            kw.push((k.name.clone(), self.expr(&k.value)?));
        }
        let r = self.reg();
        let i = self.p.calls.len() as u32;
        self.p.calls.push(bc::Call {
            callee,
            args: regs,
            kwargs: kw,
            dst: r,
        });
        self.emit(bc::Op::Call(i), pos);
        if let Some((p, v)) = writeback {
            self.emit(bc::Op::PlaceSet(p, v), pos);
            self.discard(v, pos);
        }
        // Argument snapshots cease to be language values once the call returns.
        // Keeping them alive until the entire statement ends can force an
        // unrelated later indexed write to copy the same list.
        let used = self.p.calls[i as usize].args.iter().zip(args).filter(|(_, e)| !self.scalar_argument(e)).map(|((r, _), _)| *r)
            .chain(self.p.calls[i as usize].kwargs.iter().zip(kwargs).filter(|(_, k)| !self.scalar_argument(&k.value)).map(|((_, r), _)| *r)).collect::<Vec<_>>();
        for r in used { self.discard(r, pos); }
        Ok(r)
    }
    fn mutable_root(&self, e: &Expr) -> bool {
        match &e.kind {
            ExprKind::Name(_) => self
                .ctx
                .resolution
                .references
                .get(&e.pos)
                .is_some_and(|id| {
                    matches!(
                        self.ctx.resolution.bindings[*id].kind,
                        BindingKind::Var | BindingKind::MutableParam
                    )
                }),
            ExprKind::Index { obj, .. } | ExprKind::Attr { obj, .. } => self.mutable_root(obj),
            _ => false,
        }
    }
    fn bind(&mut self, t: &Target, r: u32) -> Result<(), Fault> {
        match t {
            Target::Name(_, pos) => {
                let id = self.binding(*pos)?;
                self.write(id, r, *pos);
            }
            Target::Tuple(ts, pos) => {
                let regs: Vec<_> = ts.iter().map(|_| self.reg()).collect();
                let i = self.p.unpacks.len() as u32;
                self.p.unpacks.push(regs.clone());
                self.emit(bc::Op::Unpack(r, i), *pos);
                for (t, r) in ts.iter().zip(regs) {
                    self.bind(t, r)?;
                }
            }
        }
        Ok(())
    }
    fn index_parts(&mut self, e: &Expr) -> Result<Vec<bc::Segment>, Fault> {
        match &e.kind {
            ExprKind::Tuple(xs) => {
                let mut ps = vec![];
                for x in xs {
                    ps.extend(self.index_parts(x)?);
                }
                Ok(ps)
            }
            ExprKind::Ellipsis => Ok(vec![bc::Segment::Ellipsis]),
            ExprKind::Slice { lo, hi, step } => Ok(vec![bc::Segment::Slice(
                self.optional(lo, e.pos)?,
                self.optional(hi, e.pos)?,
                self.optional(step, e.pos)?,
            )]),
            _ => Ok(vec![bc::Segment::Item(self.expr(e)?)]),
        }
    }
    fn path(&mut self, e: &Expr, parts: &mut Vec<bc::Segment>) -> Result<usize, Fault> {
        match &e.kind {
            ExprKind::Name(_) => self.binding(e.pos),
            ExprKind::Attr { obj, name, .. } => {
                let id = self.path(obj, parts)?;
                parts.push(bc::Segment::Field(name.clone()));
                Ok(id)
            }
            ExprKind::Index { obj, index } => {
                let id = self.path(obj, parts)?;
                let mut ps = self.index_parts(index)?;
                if matches!(index.kind, ExprKind::Tuple(_) | ExprKind::Ellipsis) {
                    parts.push(bc::Segment::Tensor(ps));
                } else {
                    parts.append(&mut ps);
                }
                Ok(id)
            }
            _ => Err(Fault::wrong_type(
                "mutation needs a binding, field, index or slice",
            )),
        }
    }
    fn place(&mut self, e: &Expr) -> Result<u32, Fault> {
        let mut parts = vec![];
        let id = self.path(e, &mut parts)?;
        let global = self.ctx.globals.contains_key(&id) && !self.slots.contains_key(&id);
        let root = if global {
            self.ctx.globals[&id]
        } else {
            self.slot(id)
        };
        let guard = self.ctx.resolution.bindings[id]
            .annotation
            .as_ref()
            .map(|ty| {
                let i = self.p.guards.len() as u32;
                self.p.guards.push((type_spec(ty), ty.dump()));
                i
            });
        let i = self.p.places.len() as u32;
        self.p.places.push(bc::Place {
            guard,
            root,
            global,
            parts,
            name: self.ctx.resolution.bindings[id].name.clone(),
        });
        Ok(i)
    }
    fn assign(&mut self, t: &Expr, r: u32) -> Result<(), Fault> {
        match &t.kind {
            ExprKind::Name(_) => {
                let id = self.binding(t.pos)?;
                self.write(id, r, t.pos);
            }
            ExprKind::Tuple(ts) | ExprKind::List(ts) => {
                let regs: Vec<_> = ts.iter().map(|_| self.reg()).collect();
                let i = self.p.unpacks.len() as u32;
                self.p.unpacks.push(regs.clone());
                self.emit(bc::Op::Unpack(r, i), t.pos);
                for (t, r) in ts.iter().zip(regs) {
                    self.assign(t, r)?;
                }
            }
            _ => {
                let place = self.place(t)?;
                self.emit(bc::Op::PlaceSet(place, r), self.statement);
            }
        }
        Ok(())
    }
    fn comprehension(
        &mut self,
        gens: &[CompFor],
        i: usize,
        out: u32,
        elt: &Expr,
        value: Option<&Expr>,
    ) -> Result<(), Fault> {
        if i == gens.len() {
            let e = self.expr(elt)?;
            if let Some(v) = value {
                let v = self.expr(v)?;
                self.emit(bc::Op::DictInsert(out, e, v), elt.pos);
            } else {
                self.emit(bc::Op::Append(out, e), elt.pos);
            }
            return Ok(());
        }
        let g = &gens[i];
        let x = self.expr(&g.iter)?;
        let it = self.reg();
        let item = self.reg();
        self.emit(bc::Op::Iter(it, x), g.iter.pos);
        let top = self.p.code.len() as u32;
        let done = self.emit(bc::Op::Next(item, it, 0), g.iter.pos);
        self.bind(&g.target, item)?;
        let mut skips = vec![];
        for cond in &g.conds {
            let c = self.expr(cond)?;
            skips.push(self.emit(bc::Op::Branch(c, false, 0), cond.pos));
        }
        self.comprehension(gens, i + 1, out, elt, value)?;
        for j in skips {
            self.patch(j);
        }
        self.emit(bc::Op::Jump(top), g.iter.pos);
        self.patch(done);
        Ok(())
    }
    fn block(&mut self, b: &[Stmt]) -> Result<(), Fault> {
        for s in b {
            let saved = self.next;
            self.stmt(s)?;
            if self.next > saved {
                self.emit(bc::Op::Clear(saved, self.next), s.pos);
            }
            self.next = saved;
        }
        Ok(())
    }
    fn stmt(&mut self, s: &Stmt) -> Result<(), Fault> {
        let pos = s.pos;
        let previous = self.statement;
        self.statement = pos;
        match &s.kind {
            StmtKind::Bind {
                target,
                value,
                annotation,
                ..
            } => {
                let r = self.expr(value)?;
                if let Some(ty) = annotation {
                    self.guard(r, ty, pos, false);
                }
                self.bind(target, r)?;
            }
            StmtKind::Assign { target, value } => {
                let r = self.expr(value)?;
                self.assign(target, r)?;
            }
            StmtKind::AugAssign { target, op, value } => {
                let place = self.place(target)?;
                let a = self.reg();
                self.emit(bc::Op::PlaceGet(a, place), pos);
                let b = self.expr(value)?;
                let r = self.reg();
                self.emit(bc::Op::Binary(binary(*op), r, a, b), pos);
                self.emit(bc::Op::PlaceSet(place, r), pos);
            }
            StmtKind::Expr(e) => {
                self.expr(e)?;
            }
            StmtKind::Return(e) => {
                let r = if let Some(e) = e {
                    self.expr(e)?
                } else {
                    self.constant(Value::None, pos)
                };
                if let Some(ty) = self.returns.clone() {
                    self.guard(r, &ty, ast_pos(self.p.definition), false);
                }
                self.emit(bc::Op::Return(r), pos);
            }
            StmtKind::If { arms, otherwise } if py_try_filter(arms).is_some() => {
                // Python dialect `try`/`except` (see `crate::py_dialect`): the arm is the body,
                // `else` the handler. The VM never catches sandbox faults (R222-R226).
                let filter = py_try_filter(arms).unwrap_or_default();
                let slot = self
                    .py_caught_slot()
                    .ok_or_else(|| Fault::new("I799", "try needs the __py_caught__ global"))?;
                let k = self.p.constants.len() as u32;
                self.p.constants.push(Value::str(&filter));
                let begin = self.emit(bc::Op::TryBegin(0, k, slot), pos);
                self.tries += 1;
                let body = self.block(&arms[0].body);
                self.tries -= 1;
                body?;
                self.emit(bc::Op::TryEnd, pos);
                let end = self.emit(bc::Op::Jump(0), pos);
                self.patch(begin);
                if let Some(b) = otherwise {
                    self.block(b)?;
                }
                self.patch(end);
            }
            StmtKind::If { arms, otherwise } => {
                let mut ends = vec![];
                for a in arms {
                    let c = self.expr(&a.cond)?;
                    let next = self.emit(bc::Op::Branch(c, false, 0), pos);
                    self.block(&a.body)?;
                    ends.push(self.emit(bc::Op::Jump(0), pos));
                    self.patch(next);
                }
                if let Some(b) = otherwise {
                    self.block(b)?;
                }
                for j in ends {
                    self.patch(j);
                }
            }
            StmtKind::While { cond, body } => {
                let start = self.p.code.len() as u32;
                let c = self.expr(cond)?;
                let exit = self.emit(bc::Op::Branch(c, false, 0), pos);
                self.loops.push(Loop {
                    start,
                    breaks: vec![exit],
                    continues: vec![],
                    tries: self.tries,
                });
                self.block(body)?;
                self.end_loop(pos);
            }
            StmtKind::For { target, iter, body } => {
                let x = self.expr(iter)?;
                let it = self.reg();
                let item = self.reg();
                self.emit(bc::Op::Iter(it, x), iter.pos);
                let start = self.p.code.len() as u32;
                let exit = self.emit(bc::Op::Next(item, it, 0), iter.pos);
                self.bind(target, item)?;
                self.loops.push(Loop {
                    start,
                    breaks: vec![exit],
                    continues: vec![],
                    tries: self.tries,
                });
                self.block(body)?;
                self.end_loop(pos);
            }
            StmtKind::Break | StmtKind::Continue => {
                let open = self.tries - self.loops.last().map_or(self.tries, |l| l.tries);
                for _ in 0..open {
                    self.emit(bc::Op::TryEnd, pos);
                }
                let j = self.emit(bc::Op::Jump(0), pos);
                let l = self
                    .loops
                    .last_mut()
                    .ok_or_else(|| Fault::new("I799", "loop control outside a loop"))?;
                if matches!(s.kind, StmtKind::Break) {
                    l.breaks.push(j);
                } else {
                    l.continues.push(j);
                }
            }
            StmtKind::Fail(e) => {
                let r = self.expr(e)?;
                self.emit(bc::Op::Fail(r), pos);
            }
            StmtKind::Assert { cond, message } => {
                let (r, sides) = if let ExprKind::Compare { first, ops, rest } = &cond.kind {
                    if ops.as_slice() == [CmpOp::Eq] {
                        let a = self.expr(first)?;
                        let b = self.expr(&rest[0])?;
                        let r = self.reg();
                        self.emit(bc::Op::Compare(compare(ops[0]), r, a, b), cond.pos);
                        (r, Some((a, b)))
                    } else {
                        (self.expr(cond)?, None)
                    }
                } else {
                    (self.expr(cond)?, None)
                };
                let msg = if let Some(e) = message {
                    let skip = self.emit(bc::Op::Branch(r, true, 0), cond.pos);
                    let m = self.expr(e)?;
                    self.patch(skip);
                    Some(m)
                } else {
                    None
                };
                let i = self.p.assertions.len() as u32;
                self.p.assertions.push(bc::Assertion {
                    text: quote(&self.ctx.source, cond.pos),
                    message: msg,
                    sides,
                });
                self.emit(bc::Op::Assert(r, i), pos);
            }
            StmtKind::Del(target) => {
                let p = self.place(target)?;
                self.emit(bc::Op::PlaceDel(p), pos);
            }
            StmtKind::Import { name, .. } => {
                let id = self.ctx.import_entries[name];
                let r = self.reg();
                let i = self.p.calls.len() as u32;
                self.p.calls.push(bc::Call {
                    callee: bc::Callee::Direct(id),
                    args: vec![],
                    kwargs: vec![],
                    dst: r,
                });
                self.emit(bc::Op::Call(i), pos);
            }
            StmtKind::DrawPotato => {
                let r = self.reg();
                let i = self.p.calls.len() as u32;
                self.p.calls.push(bc::Call {
                    callee: bc::Callee::Builtin("draw potato".into()),
                    args: vec![],
                    kwargs: vec![],
                    dst: r,
                });
                self.emit(bc::Op::Call(i), pos);
            }
            StmtKind::Fn { .. }
            | StmtKind::Test { .. }
            | StmtKind::Record { .. }
            | StmtKind::Pass => {}
            StmtKind::Error => return Err(Fault::new("I799", "recovered syntax cannot execute")),
        }
        self.statement = previous;
        Ok(())
    }
    /// The global slot that receives a caught fault (Python dialect `try`).
    fn py_caught_slot(&self) -> Option<u32> {
        let r = &self.ctx.resolution;
        r.bindings
            .iter()
            .enumerate()
            .find(|(_, b)| b.scope == 0 && b.name == PY_CAUGHT)
            .and_then(|(id, _)| self.ctx.globals.get(&id).copied())
    }
    fn end_loop(&mut self, pos: Pos) {
        let l = self.loops.pop().unwrap();
        for j in l.continues {
            self.p.code[j].patch(l.start);
        }
        self.emit(bc::Op::Jump(l.start), pos);
        for j in l.breaks {
            self.patch(j);
        }
    }
}
/// The global a Python-dialect `try` stores its caught fault in.
pub const PY_CAUGHT: &str = "__py_caught__";
/// `if __py_try__ != "<filter>"` marks a lowered Python `try` (arm = body, else = handler).
pub const PY_TRY: &str = "__py_try__";
/// The filter of a lowered Python `try`, if `arms` is one.
pub fn py_try_filter(arms: &[crate::yukon::ast::IfArm]) -> Option<String> {
    let [arm] = arms else { return None };
    let ExprKind::Compare { first, ops, rest } = &arm.cond.kind else { return None };
    match (&first.kind, ops.as_slice(), rest.as_slice()) {
        (ExprKind::Name(n), [CmpOp::Ne], [Expr { kind: ExprKind::Str { value, .. }, .. }]) if n == PY_TRY => Some(value.clone()),
        _ => None,
    }
}
fn span(p: Pos) -> bc::Span {
    bc::Span {
        line: p.line,
        col: p.col,
        end_line: p.end_line,
        end_col: p.end_col,
    }
}
fn binary(o: BinOp) -> bc::Binary {
    match o {
        BinOp::Add => bc::Binary::Add,
        BinOp::Sub => bc::Binary::Sub,
        BinOp::Mul => bc::Binary::Mul,
        BinOp::Div => bc::Binary::Div,
        BinOp::FloorDiv => bc::Binary::FloorDiv,
        BinOp::Mod => bc::Binary::Mod,
        BinOp::Pow => bc::Binary::Pow,
        BinOp::MatMul => bc::Binary::MatMul,
        BinOp::BitAnd => bc::Binary::BitAnd,
        BinOp::BitOr => bc::Binary::BitOr,
        BinOp::BitXor => bc::Binary::BitXor,
        BinOp::Shl => bc::Binary::Shl,
        BinOp::Shr => bc::Binary::Shr,
    }
}
fn unary(o: UnaryOp) -> bc::Unary {
    match o {
        UnaryOp::Neg => bc::Unary::Neg,
        UnaryOp::Pos => bc::Unary::Pos,
        UnaryOp::Invert => bc::Unary::Invert,
        UnaryOp::Not => bc::Unary::Not,
    }
}
fn compare(o: CmpOp) -> bc::Compare {
    match o {
        CmpOp::Eq => bc::Compare::Eq,
        CmpOp::Ne => bc::Compare::Ne,
        CmpOp::Lt => bc::Compare::Lt,
        CmpOp::Le => bc::Compare::Le,
        CmpOp::Gt => bc::Compare::Gt,
        CmpOp::Ge => bc::Compare::Ge,
        CmpOp::In => bc::Compare::In,
        CmpOp::NotIn => bc::Compare::NotIn,
        CmpOp::Is => bc::Compare::Is,
        CmpOp::IsNot => bc::Compare::IsNot,
    }
}
fn quote(source: &str, p: Pos) -> String {
    if p.line == p.end_line {
        source
            .lines()
            .nth(p.line.saturating_sub(1) as usize)
            .unwrap_or("")
            .chars()
            .skip(p.col.saturating_sub(1) as usize)
            .take(p.end_col.saturating_sub(p.col) as usize)
            .collect()
    } else {
        String::new()
    }
}
/// Attach the cold source/stack data only when a runtime handler faults.
pub fn diagnostic(error: ptl_vm::VmFault, source: &str) -> Diag {
    let p = error.span;
    let mut d = Diag::new(error.fault.code, error.fault.msg).at(crate::error::Span::new(
        &error.file,
        p.line as usize,
        p.col as usize,
        p.end_line as usize,
        p.end_col as usize,
    ));
    d.hint = error.fault.hint;
    d = d.with_source(if error.source.is_empty() {
        source
    } else {
        &error.source
    });
    d.stack = error
        .stack
        .into_iter()
        .map(|f| Frame {
            sym: f.symbol,
            at: crate::error::Span::new(
                f.file,
                f.span.line as usize,
                f.span.col as usize,
                f.span.end_line as usize,
                f.span.end_col as usize,
            ),
        })
        .collect();
    d.locals = error
        .locals
        .into_iter()
        .map(|(n, v)| (n, crate::error::diag::clip(&v, 80)))
        .collect();
    d.left = error.left.map(|s| crate::error::diag::clip(&s, 200));
    d.right = error.right.map(|s| crate::error::diag::clip(&s, 200));
    d.shapes = error
        .fault
        .shapes
        .map(|(a, b)| (format!("{a:?}"), format!("{b:?}")));
    d
}
fn visit_block(block: &[Stmt], f: &mut dyn FnMut(&Expr)) {
    for s in block {
        match &s.kind {
            StmtKind::Bind { value, .. }
            | StmtKind::Assign { value, .. }
            | StmtKind::AugAssign { value, .. }
            | StmtKind::Expr(value)
            | StmtKind::Del(value)
            | StmtKind::Fail(value) => visit_expr(value, f),
            StmtKind::Assert { cond, message } => {
                visit_expr(cond, f);
                if let Some(e) = message {
                    visit_expr(e, f);
                }
            }
            StmtKind::Return(Some(e)) => visit_expr(e, f),
            StmtKind::If { arms, otherwise } => {
                for a in arms {
                    visit_expr(&a.cond, f);
                    visit_block(&a.body, f);
                }
                if let Some(b) = otherwise {
                    visit_block(b, f);
                }
            }
            StmtKind::While { cond, body } => {
                visit_expr(cond, f);
                visit_block(body, f);
            }
            StmtKind::For { iter, body, .. } => {
                visit_expr(iter, f);
                visit_block(body, f);
            }
            StmtKind::Fn { params, body, .. } => {
                for p in params {
                    if let Some(e) = &p.default {
                        visit_expr(e, f);
                    }
                }
                visit_block(body, f);
            }
            StmtKind::Record { fields, .. } => {
                for p in fields {
                    if let Some(e) = &p.default {
                        visit_expr(e, f);
                    }
                }
            }
            StmtKind::Test { body, .. } => visit_block(body, f),
            _ => {}
        }
    }
}
fn visit_expr(e: &Expr, f: &mut dyn FnMut(&Expr)) {
    f(e);
    match &e.kind {
        ExprKind::Unary { operand, .. } | ExprKind::Starred(operand) => visit_expr(operand, f),
        ExprKind::Binary { left, right, .. } => {
            visit_expr(left, f);
            visit_expr(right, f);
        }
        ExprKind::BoolOp { values, .. }
        | ExprKind::Tuple(values)
        | ExprKind::List(values)
        | ExprKind::Set(values) => {
            for e in values {
                visit_expr(e, f);
            }
        }
        ExprKind::Compare { first, rest, .. } => {
            visit_expr(first, f);
            for e in rest {
                visit_expr(e, f);
            }
        }
        ExprKind::IfExp { cond, then, other } => {
            visit_expr(cond, f);
            visit_expr(then, f);
            visit_expr(other, f);
        }
        ExprKind::Lambda { params, body } => {
            for p in params {
                if let Some(e) = &p.default {
                    visit_expr(e, f);
                }
            }
            visit_expr(body, f);
        }
        ExprKind::Call { func, args, kwargs } => {
            visit_expr(func, f);
            for e in args {
                visit_expr(e, f);
            }
            for k in kwargs {
                visit_expr(&k.value, f);
            }
        }
        ExprKind::Attr { obj, .. } => visit_expr(obj, f),
        ExprKind::Index { obj, index } => {
            visit_expr(obj, f);
            visit_expr(index, f);
        }
        ExprKind::Slice { lo, hi, step } => {
            for e in [lo, hi, step].into_iter().flatten() {
                visit_expr(e, f);
            }
        }
        ExprKind::Dict(items) => {
            for i in items {
                match i {
                    DictItem::Pair(k, v) => {
                        visit_expr(k, f);
                        visit_expr(v, f);
                    }
                    DictItem::Spread(e) => visit_expr(e, f),
                }
            }
        }
        ExprKind::Comp { elt, gens, .. } => {
            visit_expr(elt, f);
            visit_gens(gens, f);
        }
        ExprKind::DictComp { key, value, gens } => {
            visit_expr(key, f);
            visit_expr(value, f);
            visit_gens(gens, f);
        }
        ExprKind::FStr { parts, .. } => visit_parts(parts, f),
        _ => {}
    }
}
fn visit_parts(parts: &[FPart], f: &mut dyn FnMut(&Expr)) {
    for p in parts {
        if let FPart::Field(v) = p {
            visit_expr(&v.expr, f);
            if let Some(FSpec::Dynamic(ps)) = &v.spec {
                visit_parts(ps, f);
            }
        }
    }
}
fn visit_gens(gens: &[CompFor], f: &mut dyn FnMut(&Expr)) {
    for g in gens {
        visit_expr(&g.iter, f);
        for e in &g.conds {
            visit_expr(e, f);
        }
    }
}

fn literal_constant(e: &Expr) -> bool {
    match &e.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::None
        | ExprKind::Str { .. } => true,
        ExprKind::Tuple(xs) => xs.iter().all(literal_constant),
        ExprKind::Unary { operand, .. } => literal_constant(operand),
        _ => false,
    }
}

fn type_spec(ty: &Type) -> bc::TypeSpec {
    match &ty.kind {
        TypeKind::Name(n) => bc::TypeSpec::Name(n.clone()),
        TypeKind::None => bc::TypeSpec::Name("None".into()),
        TypeKind::Union(ts) => bc::TypeSpec::Union(ts.iter().map(type_spec).collect()),
        TypeKind::Apply { name, args } => {
            bc::TypeSpec::Apply(name.clone(), args.iter().map(type_spec).collect())
        }
        TypeKind::Fn { .. } => bc::TypeSpec::Function,
        TypeKind::Tensor { .. } => bc::TypeSpec::Tensor,
    }
}
fn ast_pos(s: bc::Span) -> Pos {
    Pos::new(s.line, s.col, s.end_line, s.end_col)
}
