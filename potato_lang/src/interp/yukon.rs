//! R3 reference tree walker. Names use F7 binding IDs; all language values and effects use
//! `ptl_rt`. The evaluator is also the reentrant Caller for higher-order runtime builtins.
use crate::error::{diag::{clip, Frame, MAX_LOCAL}, Diag, SourceMap};
use crate::yukon::{ast::*, resolver::{BindingId, BindingKind, CheckedProgram, Resolution}, check_typed_program};
use ptl_rt::{builtins::{self, BuiltinContext, Caller, CallResult, Runtime, Purity, host::Host},
    num::Number, fmt, tensor::Idx, Dict, Fault, Func, FuncKind, Record, RecordType, RtResult, Set, Str, Value};
use std::{collections::{BTreeMap, HashMap}, rc::Rc};

#[path = "yukon_repl.rs"]
pub mod repl;

#[derive(Clone, Debug)]
pub struct Options {
    pub seed: u64,
    pub max_depth: usize,
    pub allow_nonfinite: bool,
}
impl Default for Options {
    fn default() -> Self { Self { seed: 0, max_depth: 1000, allow_nonfinite: false } }
}

/// An independently embeddable Yukon session; the host keeps I/O and clocks deterministic in tests.
pub struct Interpreter<H: Host> {
    pub runtime: Runtime<H>,
    state: State,
}
impl<H: Host> Interpreter<H> {
    pub fn new(host: H, options: Options) -> Self {
        let mut state=State::new(options.max_depth);
        state.allow_nonfinite=options.allow_nonfinite;
        Self { runtime: Runtime::new(host, options.seed), state }
    }
    /// Parse and resolve before executing anything. Test bodies run only via `run_test`.
    pub fn run(&mut self, source: &str, file: &str) -> Result<i32, Diag> {
        self.run_checked(checked_source(source, file), source, file)
    }
    pub fn run_checked(&mut self, checked: CheckedProgram, source: &str, file: &str) -> Result<i32, Diag> {
        let allow_nonfinite=self.state.allow_nonfinite;
        let _numerics=ptl_tensor::allow_nonfinite(allow_nonfinite);
        self.state = State::new(self.state.max_depth);
        self.state.allow_nonfinite=allow_nonfinite;
        self.state.sources.add(file,source);
        if let Some(d) = checked.diags.iter().find(|d| d.is_error()) { return Err(d.clone()); }
        let module = self.state.add_module(checked.program, checked.resolution, source, file);
        let result = self.state.initialize(module, &mut self.runtime);
        self.state.finish(result)
    }
    pub fn sources(&self) -> &SourceMap { &self.state.sources }
    /// R4 may run selected tests after successful top-level initialization.
    pub fn run_test(&mut self, name: &str) -> Result<(), Diag> {
        let _numerics=ptl_tensor::allow_nonfinite(self.state.allow_nonfinite);
        let stmt = self.state.modules.first().and_then(|m| m.program.body.iter()
            .find(|s| matches!(&s.kind, StmtKind::Test { name: n, .. } if n == name))).cloned()
            .ok_or_else(|| Diag::new("A600", format!("test {name:?} does not exist")))?;
        let StmtKind::Test { body, .. } = &stmt.kind else { unreachable!() };
        self.state.diagnostic = None;
        self.state.exit = None;
        self.state.frames.push(EvalFrame { module: 0, sym: format!("test {name:?}"), pos: stmt.pos, values: BTreeMap::new(), test: true });
        let result = self.state.block(body, &mut self.runtime);
        self.state.frames.pop();
        match result { Ok(_) => Ok(()), Err(Signal::Exit(code)) => if code==0 {Ok(())} else {Err(Diag::new("R200",format!("test called exit({code})")).at(stmt.pos.span(&self.state.modules[0].file)))}, Err(e) => self.state.finish(Err(e)).map(|_| ()) }
    }
}

/// Convenience API for the CLI and differential runners.
pub fn run<H: Host>(source: &str, file: &str, runtime: &mut Runtime<H>, max_depth: usize) -> Result<i32, Diag> {
    let _numerics=ptl_tensor::allow_nonfinite(false);
    let checked = checked_source(source, file);
    if let Some(d) = checked.diags.iter().find(|d| d.is_error()) { return Err(d.clone()); }
    let mut state = State::new(max_depth);
    let module = state.add_module(checked.program, checked.resolution, source, file);
    let result = state.initialize(module, runtime);
    state.finish(result)
}

fn checked_source(source: &str, file: &str) -> CheckedProgram {
    let typed = check_typed_program(source, file);
    CheckedProgram { program: typed.hir.program, resolution: typed.hir.resolution, diags: typed.diags }
}

#[derive(Debug)]
enum Signal { Fault(Fault), Exit(i32) }
impl From<Fault> for Signal { fn from(f: Fault) -> Self { Self::Fault(f) } }
type Eval<T> = Result<T, Signal>;
enum Flow { Next, Return(Value), Break, Continue }
struct ModuleState {
    file: String,
    program: Program,
    resolution: Resolution,
    globals: BTreeMap<BindingId, Value>,
    imports: HashMap<String, usize>,
    initialized: bool,
}
struct EvalFrame {
    module: usize,
    sym: String,
    pos: Pos,
    values: BTreeMap<BindingId, Value>,
    test: bool,
}
#[derive(Clone)]
struct Function {
    module: usize,
    name: String,
    params: Vec<Param>,
    body: Block,
    expr: Option<Expr>,
    captures: Vec<BindingId>,
    record: Option<Rc<RecordType>>,
    pos: Pos,
    returns: Option<Type>,
}
struct State {
    modules: Vec<ModuleState>,
    functions: Vec<Function>,
    frames: Vec<EvalFrame>,
    sources: SourceMap,
    diagnostic: Option<Diag>,
    exit: Option<i32>,
    max_depth: usize,
    allow_nonfinite: bool,
}
impl State {
    fn new(max_depth: usize) -> Self {
        Self { modules: vec![], functions: vec![], frames: vec![], sources: SourceMap::new(), diagnostic: None, exit: None,
            max_depth: if max_depth == 0 { 1000 } else { max_depth }, allow_nonfinite: false }
    }
    fn add_module(&mut self, program: Program, resolution: Resolution, source: &str, file: &str) -> usize {
        if let Some(index)=self.modules.iter().position(|m|m.file==file) {return index;}
        let index = self.modules.len();
        self.sources.add(file, source);
        let children = resolution.modules.clone();
        self.modules.push(ModuleState { file: file.into(), program: program.clone(), resolution,
            globals: BTreeMap::new(), imports: HashMap::new(), initialized: false });
        // Definitions are callable before their source line. Defaults stay unevaluated until each call.
        for stmt in &program.body {
            let (name, pos, params, body, record) = match &stmt.kind {
                StmtKind::Fn { name, name_pos, params, body, .. } => (name, name_pos, params.clone(), body.clone(), None),
                StmtKind::Record { name, name_pos, fields } => (name, name_pos, fields.clone(), vec![],
                    Some(RecordType::new(name, &fields.iter().map(|p| p.name.as_str()).collect::<Vec<_>>()))),
                _ => continue,
            };
            let id = self.functions.len() as u32;
            let returns=match &stmt.kind {StmtKind::Fn {returns,..}=>returns.clone(),_=>None};
            self.functions.push(Function { module: index, name: name.clone(), params, body, expr: None, captures: vec![], record, pos: stmt.pos, returns });
            if let Some(binding) = self.modules[index].resolution.references.get(pos).copied() {
                self.modules[index].globals.insert(binding, Value::Func(Func::new(FuncKind::User(id), name, vec![])));
            }
        }
        // Sort to keep function IDs and import execution deterministic.
        let mut children: Vec<_> = children.into_iter().collect();
        children.sort_by(|a,b| a.0.cmp(&b.0));
        for (name, child) in children {
            let child_source = std::fs::read_to_string(&child.file).unwrap_or_default();
            let id = self.add_module(child.program, *child.resolution, &child_source, &child.file);
            self.modules[index].imports.insert(name, id);
        }
        index
    }
    fn module(&self) -> usize { self.frames.last().unwrap().module }
    fn resolution(&self) -> &Resolution { &self.modules[self.module()].resolution }
    fn initialize(&mut self, module: usize, rt: &mut dyn BuiltinContext) -> Eval<Flow> {
        if self.modules[module].initialized { return Ok(Flow::Next); }
        self.modules[module].initialized = true;
        let body = self.modules[module].program.body.clone();
        self.frames.push(EvalFrame { module, sym: "<module>".into(), pos: Pos::new(1,1,1,1), values: BTreeMap::new(), test: false });
        let result = self.block(&body, rt);
        self.frames.pop();
        result
    }
    fn finish(&mut self, result: Eval<Flow>) -> Result<i32, Diag> {
        match result {
            Ok(_) => Ok(0),
            Err(Signal::Exit(code)) => Ok(code),
            Err(Signal::Fault(f)) => {
                if let Some(code) = self.exit.take() { return Ok(code); }
                Err(self.diagnostic.take().unwrap_or_else(|| Diag::new(f.code, f.msg)))
            }
        }
    }
    fn locate<T>(&mut self, pos: Pos, result: Eval<T>) -> Eval<T> {
        if let Err(Signal::Fault(f)) = &result {
            if self.diagnostic.is_none() && self.exit.is_none() {
                let module = &self.modules[self.module()];
                let mut d = Diag::new(f.code, &f.msg).at(pos.span(&module.file));
                d.hint = f.hint.clone();
                if let Some((a,b)) = &f.shapes { d.shapes = Some((format!("{a:?}"), format!("{b:?}"))); }
                if let Some(source) = self.sources.get(&module.file) { d = d.with_source(source); }
                for (i, frame) in self.frames.iter().rev().enumerate() {
                    d.stack.push(Frame { sym: frame.sym.clone(), at: (if i == 0 {pos} else {frame.pos}).span(&self.modules[frame.module].file) });
                }
                let frame = self.frames.last().unwrap();
                let values = if frame.sym == "<module>" { &module.globals } else { &frame.values };
                for (&id, v) in values {
                    d.locals.push((module.resolution.bindings[id].name.clone(), clip(&fmt::repr(v), MAX_LOCAL)));
                }
                self.diagnostic = Some(d);
            }
        }
        result
    }
    fn read(&self, id: BindingId) -> RtResult<Value> {
        let frame = self.frames.last().unwrap();
        frame.values.get(&id).or_else(|| self.modules[frame.module].globals.get(&id)).cloned()
            .ok_or_else(|| Fault::wrong_type(format!("`{}` has no value on this execution path", self.resolution().bindings[id].name)))
    }
    fn put(&mut self, id: BindingId, value: Value) {
        let module = self.module();
        // A captured global belongs to the closure's snapshot, not the live module globals.
        if self.resolution().bindings[id].scope == 0 && !self.frames.last().unwrap().values.contains_key(&id) {
            self.modules[module].globals.insert(id, value);
        } else { self.frames.last_mut().unwrap().values.insert(id, value); }
    }
    fn binding(&self, pos: Pos) -> RtResult<BindingId> {
        self.resolution().references.get(&pos).copied().ok_or_else(|| Fault::new("I799", "unresolved binding in executable AST"))
    }
    fn bind(&mut self, target: &Target, value: Value) -> Eval<()> {
        match target {
            Target::Name(_, pos) => { let id = self.binding(*pos)?; self.put(id, value); }
            Target::Tuple(ts, _) => {
                let values = unpack(value, ts.len())?;
                for (t,v) in ts.iter().zip(values) { self.bind(t, v)?; }
            }
        }
        Ok(())
    }
    fn block(&mut self, body: &[Stmt], rt: &mut dyn BuiltinContext) -> Eval<Flow> {
        for stmt in body {
            repl::checkpoint()?;
            self.frames.last_mut().unwrap().pos = stmt.pos;
            let result = self.statement(stmt, rt);
            match self.locate(stmt.pos, result)? { Flow::Next => {}, flow => return Ok(flow) }
        }
        Ok(Flow::Next)
    }
    fn statement(&mut self, stmt: &Stmt, rt: &mut dyn BuiltinContext) -> Eval<Flow> {
        match &stmt.kind {
            StmtKind::Bind { target, value, annotation, .. } => {
                let v = self.eval(value,rt)?;
                if let Some(ty)=annotation {check_annotation(&v,ty)?;}
                self.bind(target,v)?;
            }
            StmtKind::Assign { target, value } => {
                let value = self.eval(value,rt)?;
                self.assign(target,value,rt)?;
            }
            StmtKind::AugAssign { target, op, value } => {
                let path = self.path(target,rt)?;
                let left = self.path_read(&path)?;
                let right = self.eval(value,rt)?;
                let result = binary(*op,&left,&right)?;
                self.finite_result(&result,&[&left,&right])?;
                self.path_write(&path,result)?;
            }
            StmtKind::Del(target) => { let path = self.path(target,rt)?; self.path_delete(&path)?; }
            StmtKind::Expr(e) => { self.eval(e,rt)?; }
            StmtKind::Fail(e) => { let v = self.eval(e,rt)?; return Err(Fault::new("R216",fmt::str(&v)).into()); }
            StmtKind::Assert { cond, message } => {
                // Keep failed equality sides without evaluating either operand twice.
                let (success,sides) = if let ExprKind::Compare { first, ops, rest } = &cond.kind {
                    if ops.as_slice() == [CmpOp::Eq] {
                        let a = self.eval(first,rt)?; let b = self.eval(&rest[0],rt)?;
                        (a.py_eq(&b),Some((fmt::repr(&a),fmt::repr(&b))))
                    } else { (self.eval(cond,rt)?.as_bool()?,None) }
                } else { (self.eval(cond,rt)?.as_bool()?,None) };
                if !success {
                    let msg = match message { Some(e) => fmt::str(&self.eval(e,rt)?), None => "assertion failed".into() };
                    let result: Eval<()> = Err(Fault::new("R209",msg).into());
                    let result = self.locate(stmt.pos,result);
                    if let (Some(d),Some((a,b))) = (&mut self.diagnostic,sides) { *d = d.clone().sides(a,b); }
                    result?;
                }
            }
            StmtKind::Return(e) => return Ok(Flow::Return(match e { Some(e) => self.eval(e,rt)?, None => Value::None })),
            StmtKind::Break => return Ok(Flow::Break),
            StmtKind::Continue => return Ok(Flow::Continue),
            StmtKind::If { arms, otherwise } => {
                for arm in arms { if self.eval(&arm.cond,rt)?.as_bool()? { return self.block(&arm.body,rt); } }
                if let Some(body) = otherwise { return self.block(body,rt); }
            }
            StmtKind::While { cond, body } => {
                while self.eval(cond,rt)?.as_bool()? {
                    match self.block(body,rt)? { Flow::Break => break, Flow::Return(v) => return Ok(Flow::Return(v)), _ => {} }
                }
            }
            StmtKind::For { target, iter, body } => {
                let values = self.eval(iter,rt)?.iter()?;
                for value in values {
                    self.bind(target,value)?;
                    match self.block(body,rt)? { Flow::Break => break, Flow::Return(v) => return Ok(Flow::Return(v)), _ => {} }
                }
            }
            StmtKind::Import { name, .. } => {
                if let Some(&module) = self.modules[self.module()].imports.get(name) { self.initialize(module,rt)?; }
            }
            StmtKind::DrawPotato => { rt.call("draw potato", &[], &[])?; }
            StmtKind::Fn { .. } | StmtKind::Record { .. } | StmtKind::Test { .. } | StmtKind::Pass => {},
            StmtKind::Error => return Err(Fault::new("I799","recovered syntax cannot execute").into()),
        }
        Ok(Flow::Next)
    }
    fn eval(&mut self, expr: &Expr, rt: &mut dyn BuiltinContext) -> Eval<Value> {
        repl::checkpoint()?;
        self.frames.last_mut().unwrap().pos = expr.pos;
        let result = self.expression(expr,rt);
        self.locate(expr.pos,result)
    }
    fn expression(&mut self, e: &Expr, rt: &mut dyn BuiltinContext) -> Eval<Value> {
        Ok(match &e.kind {
            ExprKind::Int(n) => Value::Int(*n), ExprKind::Float(f) => Value::Float(*f),
            ExprKind::Bool(b) => Value::Bool(*b), ExprKind::None => Value::None,
            ExprKind::Str { value, .. } => Value::str(value),
            ExprKind::Name(n) => {
                if let Some(&id) = self.resolution().references.get(&e.pos) { self.read(id)? }
                else { builtins::constant(n).or_else(|| builtins::function(n)).ok_or_else(|| Fault::new("E123",format!("unknown name `{n}`")))? }
            }
            ExprKind::FStr { parts, .. } => Value::str(&self.fparts(parts,rt)?),
            ExprKind::Unary { op, operand } => { let v = self.eval(operand,rt)?; unary(*op,&v)? }
            ExprKind::Binary { op, left, right } => {
                let a = self.eval(left,rt)?; let b = self.eval(right,rt)?;
                let result=binary(*op,&a,&b)?;
                self.finite_result(&result,&[&a,&b])?;
                result
            }
            ExprKind::BoolOp { op, values } => {
                let mut b = *op == BoolOp::And;
                for e in values { b = self.eval(e,rt)?.as_bool()?; if b != (*op == BoolOp::And) { break; } }
                Value::Bool(b)
            }
            ExprKind::Compare { first, ops, rest } => {
                let mut a = self.eval(first,rt)?; let mut success = true;
                for (op,e) in ops.iter().zip(rest) {
                    let b = self.eval(e,rt)?;
                    if matches!(a,Value::Tensor(_)) || matches!(b,Value::Tensor(_)) {
                        if matches!(op,CmpOp::Eq|CmpOp::Ne|CmpOp::Lt|CmpOp::Le|CmpOp::Gt|CmpOp::Ge) {
                            let mask=ptl_rt::tensor::binary(op.symbol(),&a,&b)?;
                            if ops.len()==1 {return Ok(mask);}
                            mask.as_bool()?;
                        }
                    }
                    if !compare(*op,&a,&b)? {success=false;break;} a=b;
                }
                Value::Bool(success)
            }
            ExprKind::IfExp { cond, then, other } => { if self.eval(cond,rt)?.as_bool()? { self.eval(then,rt)? } else { self.eval(other,rt)? } }
            ExprKind::Tuple(xs) => Value::tuple(self.elements(xs,rt)?),
            ExprKind::List(xs) => Value::list(self.elements(xs,rt)?),
            ExprKind::Set(xs) => {
                let constant = xs.iter().all(literal_constant);
                Value::Set(Set::from_literal(self.elements(xs,rt)?,constant)?)
            }
            ExprKind::Dict(items) => {
                let mut d = Dict::new();
                for item in items { match item {
                    DictItem::Pair(k,v) => { let k=self.eval(k,rt)?; let v=self.eval(v,rt)?; d.insert(k,v)?; }
                    DictItem::Spread(e) => { let v=self.eval(e,rt)?; let Value::Dict(other)=v else { return Err(Fault::wrong_type("dict spread needs a dict").into()); }; d.update(&other); }
                } }
                Value::Dict(d)
            }
            ExprKind::Index { obj, index } => {
                let obj=self.eval(obj,rt)?;
                let index=self.object_index(&obj,index,rt)?;
                get_segment(&obj,&index)?
            }
            ExprKind::Attr { obj, name, .. } => {
                if let Some(v) = self.qualified(e) { v? }
                else { let obj=self.eval(obj,rt)?; attribute(&obj,name)? }
            }
            ExprKind::Lambda { params, body } => {
                let scope = self.resolution().scope_at[&e.pos];
                let mut ids = self.resolution().scopes[scope].captures.clone();
                // Lambda defaults are resolved in the enclosing scope. Keep their referenced
                // values as well, so a returned lambda never reaches its caller's locals.
                for p in params {
                    if let Some(default)=&p.default {
                        let mut referenced: Vec<_>=self.resolution().references.iter()
                            .filter(|(pos,_)| (pos.line,pos.col)>=(default.pos.line,default.pos.col)
                                && (pos.end_line,pos.end_col)<=(default.pos.end_line,default.pos.end_col))
                            .map(|(pos,&id)|(*pos,id)).collect();
                        referenced.sort_by_key(|(pos,_)|*pos);
                        for (_,id) in referenced {if !ids.contains(&id) {ids.push(id);}}
                    }
                }
                let captures=ids.iter().map(|&id|self.read(id)).collect::<RtResult<Vec<_>>>()?;
                let id=self.functions.len() as u32;
                self.functions.push(Function { module:self.module(), name:"<lambda>".into(),
                    params:params.iter().map(|p| Param { name:p.name.clone(),name_pos:p.pos,mutable:false,annotation:None,default:p.default.clone(),pos:p.pos }).collect(),
                    body:vec![],expr:Some(*body.clone()),captures:ids,record:None,pos:e.pos,returns:None });
                Value::Func(Func::new(FuncKind::User(id),"<lambda>",captures))
            }
            ExprKind::Call { func, args, kwargs } => self.call_expr(e,func,args,kwargs,rt)?,
            ExprKind::Comp { kind, elt, gens } => {
                let mut values=vec![]; self.comprehension(gens,0,elt,None,&mut values,rt)?;
                if *kind==CompKind::Set { Value::Set(Set::from_values(values)?) } else { Value::list(values) }
            }
            ExprKind::DictComp { key, value, gens } => {
                let mut values=vec![]; self.comprehension(gens,0,key,Some(value),&mut values,rt)?;
                let mut dict=Dict::new();
                for value in values { let Value::Tuple(t)=value else {unreachable!()}; dict.insert(t.as_slice()[0].clone(),t.as_slice()[1].clone())?; }
                Value::Dict(dict)
            }
            ExprKind::Error => return Err(Fault::new("I799","recovered expression cannot execute").into()),
            ExprKind::Slice { .. } | ExprKind::Starred(_) | ExprKind::Ellipsis => return Err(Fault::wrong_type("slice, spread or ellipsis outside its supported context").into()),
        })
    }
    fn elements(&mut self, expressions: &[Expr], rt: &mut dyn BuiltinContext) -> Eval<Vec<Value>> {
        let mut out=vec![];
        for e in expressions { if let ExprKind::Starred(e)=&e.kind { out.extend(self.eval(e,rt)?.iter()?); } else {out.push(self.eval(e,rt)?);} }
        Ok(out)
    }
    fn fparts(&mut self, parts: &[FPart], rt: &mut dyn BuiltinContext) -> Eval<String> {
        let mut out=String::new();
        for part in parts { match part {
            FPart::Lit(s) => out.push_str(s),
            FPart::Field(f) => {
                let mut value=self.eval(&f.expr,rt)?;
                if let Some(debug)=&f.debug {out.push_str(debug);}
                let conversion=f.conv.or_else(|| if f.debug.is_some() && f.spec.is_none() {Some('r')} else {None});
                match conversion {
                    Some('s')=>value=Value::str(&fmt::str(&value)),
                    Some('a')=>value=Value::str(&ascii_repr(&fmt::repr(&value))),
                    _=>{},
                }
                let spec=match &f.spec {None=>String::new(),Some(FSpec::Static(s))=>s.text(),Some(FSpec::Dynamic(parts))=>self.fparts(parts,rt)?};
                let text=fmt::format(&value,&spec,conversion==Some('r')).map_err(|err|Fault::new(err.code(),format!("invalid format spec {spec:?}: {err:?}")))?;
                out.push_str(&text);
            }
        } }
        Ok(out)
    }
    fn qualified(&self, e: &Expr) -> Option<RtResult<Value>> {
        let ExprKind::Attr { obj,name,.. }=&e.kind else {return None};
        if let ExprKind::Attr{..}=&obj.kind {
            // B1: dotted builtins such as `os.path.join`.
            fn dotted(e:&Expr)->Option<(String,&Expr)>{match &e.kind{ExprKind::Name(n)=>Some((n.clone(),e)),ExprKind::Attr{obj,name,..}=>{let(p,root)=dotted(obj)?;Some((format!("{p}.{name}"),root))},_=>None}}
            let (full,root)=dotted(e)?;
            if self.resolution().references.contains_key(&root.pos) {return None;}
            return builtins::constant(&full).or_else(||builtins::function(&full)).map(Ok);
        }
        let ExprKind::Name(base)=&obj.kind else {return None};
        if let Some(&module)=self.modules[self.module()].imports.get(base) {
            let m=&self.modules[module];
            return Some(m.resolution.scopes[0].binding(name).and_then(|id|m.globals.get(&id)).cloned()
                .ok_or_else(||Fault::wrong_type(format!("module {base} has no initialized member {name}"))));
        }
        if self.resolution().references.contains_key(&obj.pos) {return None;}
        let full=format!("{base}.{name}");
        builtins::constant(&full).or_else(||builtins::function(&full)).map(Ok)
    }
    fn arguments(&mut self, args: &[Expr], kwargs: &[Keyword], rt: &mut dyn BuiltinContext) -> Eval<(Vec<Value>, Vec<(String,Value)>)> {
        let args=self.elements(args,rt)?; let mut kw=vec![];
        for k in kwargs {
            let v=self.eval(&k.value,rt)?;
            if let Some(name)=&k.name { push_keyword(&mut kw,name.clone(),v)?; }
            else {
                let Value::Dict(d)=v else {return Err(Fault::wrong_type("**kwargs needs a dict").into());};
                for (k,v) in d.iter() { let Value::Str(name)=k else {return Err(Fault::wrong_type("keyword names must be str").into());}; push_keyword(&mut kw,name.as_str().into(),v.clone())?; }
            }
        }
        Ok((args,kw))
    }
    fn call_expr(&mut self, call: &Expr, func: &Expr, args: &[Expr], kwargs: &[Keyword], rt: &mut dyn BuiltinContext) -> Eval<Value> {
        if matches!(&func.kind,ExprKind::Name(n) if n=="fails") && !self.resolution().references.contains_key(&func.pos) {
            if !self.frames.iter().any(|f|f.test) {return Err(Fault::wrong_type("fails is only allowed inside a test").into());}
            if !(1..=2).contains(&args.len()) || !kwargs.is_empty() {return Err(Fault::wrong_type("fails expects an expression and optional code").into());}
            let previous=self.diagnostic.take();
            let result=self.eval(&args[0],rt);
            self.diagnostic=previous;
            if let Some(code)=self.exit.take() {return Err(Signal::Exit(code));}
            let expected=if args.len()==2 {Some(fmt::str(&self.eval(&args[1],rt)?))} else {None};
            return match result {
                // Sandbox enforcement (R222-R226) is never an expected fault: it always unwinds.
                Err(Signal::Fault(f)) if !ptl_vm::catchable(&f)=>Err(Signal::Fault(f)),
                Err(Signal::Fault(f))=>Ok(Value::Bool(expected.is_none_or(|code|code==f.code))),
                Err(exit @ Signal::Exit(_))=>Err(exit),
                Ok(_)=>Ok(Value::Bool(false)),
            };
        }
        // Qualified module functions are evaluated like any other callable.
        if let ExprKind::Attr {obj,name,..}=&func.kind {
            if self.qualified(func).is_none() {
                let path=if is_place(obj) && self.binding_place(obj) {
                    let result=self.path(obj,rt);
                    Some(self.locate(obj.pos,result)?)
                } else {None};
                let mut receiver=match &path {
                    Some(p)=>{let result=self.path_read(p).map_err(Signal::from);self.locate(obj.pos,result)?},
                    None=>self.eval(obj,rt)?,
                };
                let (a,k)=self.arguments(args,kwargs,rt)?;
                if let Value::Record(record)=&receiver {
                    let function=record.get(name)?.clone();
                    self.frames.last_mut().unwrap().pos=call.pos;
                    return self.invoke(&function,&a,&k,rt);
                }
                let mutable=builtins::lookup(receiver.type_name(),name).is_some_and(|s|s.purity==Purity::Mutates);
                if mutable { if let Some(p)=&path {self.mutable(p)?;} }
                self.frames.last_mut().unwrap().pos=call.pos;
                let result=rt.method_with(&mut receiver,name,&a,&k,self)?;
                let mut inputs=vec![&receiver];inputs.extend(a.iter());inputs.extend(k.iter().map(|(_,v)|v));
                self.finite_result(&result,&inputs)?;
                if mutable {if let Some(p)=&path {self.path_write(p,receiver)?;}}
                return Ok(result);
            }
        }
        let function=self.eval(func,rt)?;
        // Keep the receiver place and its value from one evaluation. Evaluating an indexed
        // receiver again would repeat side effects in its index expression.
        if matches!(&function,Value::Func(f) if f.name().as_str()=="random.shuffle") {
            if let Some(e)=args.first().filter(|e|is_place(e)) {
                let path=self.path(e,rt)?;self.mutable(&path)?;
                let mut receiver=self.path_read(&path)?;
                let (a,k)=self.arguments(&args[1..],kwargs,rt)?;
                self.frames.last_mut().unwrap().pos=call.pos;
                let result=rt.call_mut("random.shuffle",&mut receiver,&a,&k)?;
                self.path_write(&path,receiver)?;
                return call_result(result);
            }
            if args.is_empty() {
                if let Some((index,keyword))=kwargs.iter().enumerate().find(|(_,k)|k.name.as_deref()==Some("x") && is_place(&k.value)) {
                    let path=self.path(&keyword.value,rt)?;self.mutable(&path)?;
                    let mut receiver=self.path_read(&path)?;
                    let remaining:Vec<_>=kwargs.iter().enumerate().filter(|(i,_)|*i!=index).map(|(_,k)|k.clone()).collect();
                    let (a,k)=self.arguments(&[],&remaining,rt)?;
                    self.frames.last_mut().unwrap().pos=call.pos;
                    let result=rt.call_mut("random.shuffle",&mut receiver,&a,&k)?;
                    self.path_write(&path,receiver)?;
                    return call_result(result);
                }
            }
        }
        let (a,k)=self.arguments(args,kwargs,rt)?;
        self.frames.last_mut().unwrap().pos=call.pos;
        self.invoke(&function,&a,&k,rt)
    }
    fn invoke(&mut self, value: &Value, args: &[Value], kwargs: &[(String,Value)], rt: &mut dyn BuiltinContext) -> Eval<Value> {
        if let Some(value) = ptl_rt::autograd::call_transformed(rt,value,args,kwargs,self)? {
            return Ok(value);
        }
        let Value::Func(func)=value else {return Err(Fault::wrong_type(format!("{} is not callable",value.type_name())).into());};
        match func.kind() {
            FuncKind::Builtin(id)=> {
                let spec=builtins::BUILTINS.get(id as usize).ok_or_else(||Fault::new("I799","unknown builtin ID"))?;
                if spec.name=="assert_close" {
                    let result=crate::testing::assertions::assert_close(args,kwargs).map_err(Signal::from);
                    let pos=self.frames.last().unwrap().pos;
                    let result=self.locate(pos,result);
                    let left=args.first().or_else(||kwargs.iter().find(|(n,_)|n=="a").map(|(_,v)|v));
                    let right=args.get(1).or_else(||kwargs.iter().find(|(n,_)|n=="b").map(|(_,v)|v));
                    if let (Some(d),Some(left),Some(right))=(&mut self.diagnostic,left,right){if d.code=="R209"{*d=d.clone().sides(fmt::repr(left),fmt::repr(right));}}
                    return result;
                }
                let result=call_result(rt.call_with(spec.name,args,kwargs,self)?)?;
                let mut inputs:Vec<_>=args.iter().collect();inputs.extend(kwargs.iter().map(|(_,v)|v));
                self.finite_result(&result,&inputs)?;
                Ok(result)
            }
            FuncKind::User(id)=> {
                if self.frames.len()>self.max_depth {return Err(Fault::new("R208","maximum call depth exceeded").with_hint("reduce recursion or use an iterative algorithm").into());}
                let def=self.functions.get(id as usize).cloned().ok_or_else(||Fault::new("I799","unknown function ID"))?;
                if args.len()>def.params.len() {return Err(Fault::wrong_type(format!("{} expects at most {} arguments, got {}",def.name,def.params.len(),args.len())).into());}
                let mut supplied=vec![None;def.params.len()];
                for (slot,value) in supplied.iter_mut().zip(args) {*slot=Some(value.clone());}
                for (name,value) in kwargs {
                    let index=def.params.iter().position(|p|p.name==*name).ok_or_else(||Fault::new("E127",format!("{} has no parameter {name}",def.name)))?;
                    if supplied[index].is_some() {return Err(Fault::wrong_type(format!("multiple values for argument {name}")).into());}
                    supplied[index]=Some(value.clone());
                }
                // Defaults resolve in the defining module, never in the caller's locals.
                let captured: BTreeMap<_,_>=def.captures.iter().copied().zip(func.captures().iter().cloned()).collect();
                self.frames.push(EvalFrame {module:def.module,sym:if def.record.is_some(){format!("type {}",def.name)}else{format!("fn {}",def.name)},pos:def.pos,values:captured,test:false});
                let result=(|| {
                    let mut values=vec![];
                    for (p,supplied) in def.params.iter().zip(supplied) {
                        let v=match supplied {Some(v)=>v,None=>match &p.default {Some(e)=>self.eval(e,rt)?,None=>return Err(Fault::wrong_type(format!("missing argument {} for {}",p.name,def.name)).into())}};
                        if let Some(ty)=&p.annotation {check_annotation(&v,ty)?;}
                        if def.record.is_none() { let binding=self.binding(p.name_pos)?; self.put(binding,v.clone()); }
                        values.push(v);
                    }
                    if let Some(ty)=&def.record {return Ok(Value::Record(Record::new(ty.clone(),values)?));}
                    let value=if let Some(expr)=&def.expr {self.eval(expr,rt)?}
                    else {match self.block(&def.body,rt)? {Flow::Return(v)=>v,_=>Value::None}};
                    if let Some(ty)=&def.returns {check_annotation(&value,ty)?;}
                    Ok(value)
                })();
                let result=self.locate(def.pos,result);
                self.frames.pop();
                result
            }
        }
    }
    fn comprehension(&mut self, gens: &[CompFor], level: usize, elt: &Expr, value: Option<&Expr>, out: &mut Vec<Value>, rt: &mut dyn BuiltinContext) -> Eval<()> {
        if level==gens.len() {
            let key=self.eval(elt,rt)?;
            out.push(if let Some(v)=value {Value::tuple(vec![key,self.eval(v,rt)?])}else{key});
            return Ok(());
        }
        let g=&gens[level];
        let items=self.eval(&g.iter,rt)?.iter()?;
        // Scoped bindings must disappear when a comprehension finishes, including on failure.
        let mut ids=vec![]; target_ids(&g.target,self.resolution(),&mut ids);
        let saved:Vec<_>=ids.iter().map(|id|(*id,self.frames.last_mut().unwrap().values.remove(id))).collect();
        let result=(|| {
            for item in items {
                self.bind(&g.target,item)?;
                let mut accept=true;
                for c in &g.conds {if !self.eval(c,rt)?.as_bool()? {accept=false;break;}}
                if accept {self.comprehension(gens,level+1,elt,value,out,rt)?;}
            }
            Ok(())
        })();
        for (id,value) in saved {if let Some(value)=value {self.frames.last_mut().unwrap().values.insert(id,value);}else{self.frames.last_mut().unwrap().values.remove(&id);}}
        result
    }
}

impl State {
    // Reference checks deliberately scan values. Optimized tiers can move this check into
    // kernels; keeping it here makes the required fault observable at the producing AST op.
    fn finite_result(&self, result: &Value, inputs: &[&Value]) -> RtResult<()> {
        if !self.allow_nonfinite && (has_tensor(result) || inputs.iter().any(|v|has_tensor(v)))
            && !finite_value(result)? && inputs.iter().map(|v|finite_value(v)).collect::<RtResult<Vec<_>>>()?.into_iter().all(|b|b) {
            return Err(Fault::new("X406","tensor operation created NaN or infinity from finite inputs")
                .with_hint("check the operation's domain and input scale; --allow-nonfinite permits non-finite tensor results"));
        }
        Ok(())
    }
}
fn has_tensor(value: &Value) -> bool {
    match value {Value::Tensor(_)=>true,Value::List(xs)=>xs.iter().any(has_tensor),Value::Tuple(xs)=>xs.iter().any(has_tensor),Value::Record(r)=>r.values().iter().any(has_tensor),_=>false}
}
fn finite_value(value: &Value) -> RtResult<bool> {
    Ok(match value {
        Value::Float(n)=>n.is_finite(),
        Value::Tensor(t)=>match t.raw().dtype().name() {
            "f32"=>t.raw().to_vec::<f32>()?.into_iter().all(f32::is_finite),
            "f64"=>t.raw().to_vec::<f64>()?.into_iter().all(f64::is_finite),_=>true,
        },
        Value::List(xs)=>xs.iter().map(finite_value).collect::<RtResult<Vec<_>>>()?.into_iter().all(|b|b),
        Value::Tuple(xs)=>xs.iter().map(finite_value).collect::<RtResult<Vec<_>>>()?.into_iter().all(|b|b),
        Value::Record(r)=>r.values().iter().map(finite_value).collect::<RtResult<Vec<_>>>()?.into_iter().all(|b|b),
        _=>true,
    })
}
impl Caller for State {
    fn call_in(&mut self, rt: &mut dyn BuiltinContext, function: &Value, args: &[Value]) -> RtResult<Value> {
        match self.invoke(function,args,&[],rt) {
            Ok(v)=>Ok(v), Err(Signal::Fault(f))=>Err(f),
            Err(Signal::Exit(code))=>{self.exit=Some(code);Err(Fault::new("R200","callback requested exit"))}
        }
    }
}

#[derive(Clone)]
enum Segment { Item(Value), Slice(Option<i64>,Option<i64>,Option<i64>), Tensor(Vec<Idx>), Field(String) }
struct Place { root: BindingId, parts: Vec<Segment> }
impl State {
    fn binding_place(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Name(_)=>self.resolution().references.get(&expr.pos).is_some_and(|id|self.resolution().bindings[*id].kind!=BindingKind::Import),
            ExprKind::Attr {obj,..}|ExprKind::Index {obj,..}=>self.binding_place(obj),
            _=>false,
        }
    }
    fn object_index(&mut self, obj: &Value, e: &Expr, rt: &mut dyn BuiltinContext) -> Eval<Segment> {
        if matches!(e.kind, ExprKind::Tuple(_)) && !matches!(obj, Value::Tensor(_)) {
            Ok(Segment::Item(self.eval(e,rt)?))
        } else { self.index(e,rt) }
    }
    fn index(&mut self, e: &Expr, rt: &mut dyn BuiltinContext) -> Eval<Segment> {
        if let ExprKind::Slice {lo,hi,step}=&e.kind {
            let lo=self.slice_bound(lo,rt)?; let hi=self.slice_bound(hi,rt)?; let step=self.slice_bound(step,rt)?;
            Ok(Segment::Slice(lo,hi,step))
        } else if let ExprKind::Tuple(xs)=&e.kind {
            let mut indices=vec![];
            for x in xs {self.tensor_index(x,&mut indices,rt)?;}
            Ok(Segment::Tensor(indices))
        } else if matches!(e.kind,ExprKind::Ellipsis) {Ok(Segment::Tensor(vec![Idx::Ellipsis]))}
        else {Ok(Segment::Item(self.eval(e,rt)?))}
    }
    fn tensor_index(&mut self, e: &Expr, out: &mut Vec<Idx>, rt: &mut dyn BuiltinContext) -> Eval<()> {
        match self.index(e,rt)? {
            Segment::Slice(a,b,c)=>out.push(Idx::Range {start:a.map(|n|n as isize),end:b.map(|n|n as isize),step:c.unwrap_or(1) as isize}),
            Segment::Item(Value::None)=>out.push(Idx::NewAxis),
            Segment::Item(v)=>out.push(Idx::At(integer(&v)? as isize)),
            Segment::Tensor(xs)=>out.extend(xs), _=>unreachable!(),
        }
        Ok(())
    }
    fn slice_bound(&mut self, e: &Option<Box<Expr>>, rt: &mut dyn BuiltinContext) -> Eval<Option<i64>> {
        match e {None=>Ok(None),Some(e)=>{let v=self.eval(e,rt)?;if v.is_none(){Ok(None)}else{Ok(Some(integer(&v)?))}}}
    }
    fn path(&mut self, e: &Expr, rt: &mut dyn BuiltinContext) -> Eval<Place> {
        match &e.kind {
            ExprKind::Name(_)=>Ok(Place {root:self.binding(e.pos)?,parts:vec![]}),
            ExprKind::Attr {obj,name,..}=>{let mut p=self.path(obj,rt)?;p.parts.push(Segment::Field(name.clone()));Ok(p)}
            ExprKind::Index {obj,index}=>{
                let mut p=self.path(obj,rt)?;
                let parent=self.path_read(&p)?;
                p.parts.push(self.object_index(&parent,index,rt)?);
                Ok(p)
            }
            _=>Err(Fault::wrong_type("mutation needs a binding, field, index or slice").into()),
        }
    }
    fn mutable(&self, p: &Place) -> RtResult<()> {
        let b=&self.resolution().bindings[p.root];
        if matches!(b.kind,BindingKind::Var|BindingKind::MutableParam) {Ok(())}
        else {Err(Fault::new("E107",format!("`{}` is immutable",b.name)).with_hint("make the binding a var"))}
    }
    fn path_read(&self, p: &Place) -> RtResult<Value> {
        let mut v=self.read(p.root)?;
        for part in &p.parts {v=get_segment(&v,part)?;}
        Ok(v)
    }
    fn path_write(&mut self, p: &Place, value: Value) -> RtResult<()> {
        self.mutable(p)?;
        let root=if p.parts.is_empty() {value}else {let mut root=self.read(p.root)?;update_path(&mut root,&p.parts,Some(value))?;root};
        if let Some(ty)=&self.resolution().bindings[p.root].annotation {check_annotation(&root,ty)?;}
        self.put(p.root,root);
        Ok(())
    }
    fn path_delete(&mut self, p: &Place) -> RtResult<()> {
        self.mutable(p)?;
        let mut root=self.read(p.root)?; update_path(&mut root,&p.parts,None)?; self.put(p.root,root); Ok(())
    }
    fn assign(&mut self, target: &Expr, value: Value, rt: &mut dyn BuiltinContext) -> Eval<()> {
        match &target.kind {
            ExprKind::Tuple(ts)|ExprKind::List(ts)=>{
                let values=unpack(value,ts.len())?;
                for (t,v) in ts.iter().zip(values) {self.assign(t,v,rt)?;}
                Ok(())
            }
            _=>{let p=self.path(target,rt)?; self.path_write(&p,value)?; Ok(())}
        }
    }
}
fn get_segment(obj: &Value, part: &Segment) -> RtResult<Value> {
    match part {
        Segment::Item(i)=>obj.get_item(i), Segment::Slice(a,b,c)=>obj.get_slice(*a,*b,*c),
        Segment::Field(n)=>attribute(obj,n),
        Segment::Tensor(indices)=>{let Value::Tensor(t)=obj else {return Err(Fault::wrong_type("multidimensional indexing needs a tensor"));};t.slice(indices)}
    }
}
fn update_path(root: &mut Value, parts: &[Segment], value: Option<Value>) -> RtResult<()> {
    let (part,rest)=parts.split_first().ok_or_else(||Fault::wrong_type("cannot delete a binding"))?;
    if !rest.is_empty() {let mut child=get_segment(root,part)?;update_path(&mut child,rest,value)?;return set_segment(root,part,child);}
    if let Some(value)=value {set_segment(root,part,value)}else{match (root,part) {
        (Value::List(l),Segment::Item(i))=>l.del(integer(i)?),
        (Value::List(l),Segment::Slice(a,b,c))=>l.del_slice(*a,*b,*c),
        (Value::Dict(d),Segment::Item(i))=>d.del(i),
        _=>Err(Fault::wrong_type("del needs a list index/slice or dict key")),
    }}
}
fn set_segment(obj: &mut Value, part: &Segment, value: Value) -> RtResult<()> {
    match part {
        Segment::Item(i)=>obj.set_item(i.clone(),value),
        Segment::Slice(a,b,c)=>match obj {
            Value::List(l)=>l.set_slice(*a,*b,*c,value.iter()?.collect()),
            Value::Tensor(t)=>t.assign_slice(&[Idx::Range {start:a.map(|n|n as isize),end:b.map(|n|n as isize),step:c.unwrap_or(1) as isize}],&value),
            _=>Err(Fault::wrong_type("slice assignment needs a var list or tensor")),
        },
        Segment::Field(n)=>match obj {Value::Record(r)=>r.set(n,value),_=>Err(Fault::wrong_type("field assignment needs a record"))},
        Segment::Tensor(indices)=>match obj {Value::Tensor(t)=>t.assign_slice(indices,&value),_=>Err(Fault::wrong_type("multidimensional assignment needs a tensor"))},
    }
}
fn attribute(value: &Value, name: &str) -> RtResult<Value> {
    match value {Value::Record(r)=>r.get(name).cloned(),Value::Tensor(t)=>t.attribute(name),Value::None=>Err(Fault::new("R215","None has no attributes")),_=>Err(Fault::wrong_type(format!("{} has no attribute {name}",value.type_name())))}
}
fn integer(v: &Value) -> RtResult<i64> {
    match v {Value::Int(n)=>Ok(*n),Value::Bool(b)=>Ok(i64::from(*b)),_=>Err(Fault::wrong_type("index or slice bound must be int"))}
}
fn unpack(value: Value, count: usize) -> RtResult<Vec<Value>> {
    let mut iter=value.iter()?;let out:Vec<_>=iter.by_ref().take(count).collect();
    if out.len()!=count || iter.next().is_some() {Err(Fault::wrong_type(format!("unpacking requires {count} values")))}else{Ok(out)}
}
fn push_keyword(kw: &mut Vec<(String,Value)>,name: String,value: Value) -> RtResult<()> {
    if kw.iter().any(|(n,_)|n==&name) {return Err(Fault::wrong_type(format!("multiple values for keyword {name}")));}
    kw.push((name,value));Ok(())
}
fn is_place(e: &Expr) -> bool {
    match &e.kind {ExprKind::Name(_)=>true,ExprKind::Attr {obj,..}|ExprKind::Index {obj,..}=>is_place(obj),_=>false}
}
fn literal_constant(e: &Expr) -> bool {
    match &e.kind {ExprKind::Int(_)|ExprKind::Float(_)|ExprKind::Bool(_)|ExprKind::None|ExprKind::Str {..}=>true,ExprKind::Tuple(xs)=>xs.iter().all(literal_constant),ExprKind::Unary {operand,..}=>literal_constant(operand),_=>false}
}
fn target_ids(t: &Target,r: &Resolution,out: &mut Vec<BindingId>) {
    match t {Target::Name(_,pos)=>{if let Some(&id)=r.references.get(pos){out.push(id);}},Target::Tuple(ts,_)=>for t in ts {target_ids(t,r,out);}}
}
fn call_result(result: CallResult) -> Eval<Value> {
    match result {CallResult::Value(v)=>Ok(v),CallResult::Exit(code)=>Err(Signal::Exit(code))}
}
fn ascii_repr(s: &str) -> String {
    let mut out=String::new();
    for c in s.chars() {if c.is_ascii(){out.push(c);}else if (c as u32)<=255 {out.push_str(&format!("\\x{:02x}",c as u32));}else if (c as u32)<=65535 {out.push_str(&format!("\\u{:04x}",c as u32));}else{out.push_str(&format!("\\U{:08x}",c as u32));}}
    out
}
/// Shared operator entry point for P1 parity tests.
pub fn binary(op: BinOp,a: &Value,b: &Value) -> RtResult<Value> {
    if matches!(a,Value::Tensor(_)) || matches!(b,Value::Tensor(_)) {return ptl_rt::tensor::binary(op.symbol(),a,b);}
    match (op,a,b) {
        (BinOp::Add,Value::Str(a),Value::Str(b))=>return Ok(Value::Str(Str::concat(a,b))),
        (BinOp::Add,Value::Str(a),b)=>return Ok(Value::Str(Str::concat(a,&Str::new(&fmt::str(b))))),
        (BinOp::Add,a,Value::Str(b))=>return Ok(Value::Str(Str::concat(&Str::new(&fmt::str(a)),b))),
        (BinOp::Add,Value::List(a),Value::List(b))=>return Ok(Value::List(a.concat(b))),
        (BinOp::Add,Value::Tuple(a),Value::Tuple(b))=>return Ok(Value::Tuple(a.concat(b))),
        (BinOp::Mul,Value::Str(s),Value::Int(n))|(BinOp::Mul,Value::Int(n),Value::Str(s))=>return s.repeat(*n).map(Value::Str),
        (BinOp::Mul,Value::List(s),Value::Int(n))|(BinOp::Mul,Value::Int(n),Value::List(s))=>return s.repeat(*n).map(Value::List),
        (BinOp::Mul,Value::Tuple(s),Value::Int(n))|(BinOp::Mul,Value::Int(n),Value::Tuple(s))=>return s.repeat(*n).map(Value::Tuple),
        (op,Value::Set(a),Value::Set(b))=>return match op {
            BinOp::BitOr=>Ok(Value::Set(a.union(b))),BinOp::BitAnd=>Ok(Value::Set(a.intersection(b))),
            BinOp::Sub=>Ok(Value::Set(a.difference(b))),BinOp::BitXor=>Ok(Value::Set(a.symmetric_difference(b))),
            _=>Err(Fault::wrong_type("unsupported set operator")),
        },
        _=>{},
    }
    if matches!(a,Value::None)||matches!(b,Value::None) {return Err(Fault::new("R215","None used in an operation").with_hint("check `is None` before using the value"));}
    let int=matches!((a,b),(Value::Int(_),Value::Int(_)));
    let num=|e:ptl_rt::num::NumericFault|e.into_fault(op.symbol(),int);
    let a=Number::from_value(a).map_err(num)?;let b=Number::from_value(b).map_err(num)?;
    match op {
        BinOp::Add=>a.add(b),BinOp::Sub=>a.sub(b),BinOp::Mul=>a.mul(b),BinOp::Div=>a.true_div(b),BinOp::FloorDiv=>a.floor_div(b),BinOp::Mod=>a.modulo(b),BinOp::Pow=>a.pow(b),
        BinOp::BitAnd=>a.bit_and(b),BinOp::BitOr=>a.bit_or(b),BinOp::BitXor=>a.bit_xor(b),BinOp::Shl=>a.shl(b),BinOp::Shr=>a.shr(b),BinOp::MatMul=>return Err(Fault::wrong_type("@ requires tensors")),
    }.map(Number::into_value).map_err(num)
}
pub fn unary(op: UnaryOp,v: &Value) -> RtResult<Value> {
    if op==UnaryOp::Not {return v.as_bool().map(|b|Value::Bool(!b));}
    if matches!(v,Value::Tensor(_)) {return ptl_rt::tensor::unary(op.symbol(),v);}
    if v.is_none() {return Err(Fault::new("R215","None used in a numeric operation"));}
    let num=|e:ptl_rt::num::NumericFault|e.into_fault(op.symbol(),matches!(v,Value::Int(_)));
    let n=Number::from_value(v).map_err(num)?;
    match op {UnaryOp::Neg=>n.neg(),UnaryOp::Pos=>Ok(n),UnaryOp::Invert=>n.bit_not(),UnaryOp::Not=>unreachable!()}.map(Number::into_value).map_err(num)
}
pub fn compare(op: CmpOp,a: &Value,b: &Value) -> RtResult<bool> {
    use std::cmp::Ordering::*;
    Ok(match op {
        CmpOp::Eq=>a.py_eq(b),CmpOp::Ne=>!a.py_eq(b),CmpOp::Is=>a.is_none() && b.is_none(),CmpOp::IsNot=>!a.is_none(),
        CmpOp::In=>b.contains(a)?,CmpOp::NotIn=>!b.contains(a)?,
        op=>{
            if let (Value::Set(a),Value::Set(b))=(a,b) {match op {CmpOp::Lt=>a.len()<b.len()&&a.is_subset(b),CmpOp::Le=>a.is_subset(b),CmpOp::Gt=>a.len()>b.len()&&a.is_superset(b),CmpOp::Ge=>a.is_superset(b),_=>unreachable!()}}
            else {let order=a.py_cmp(b)?;match op {CmpOp::Lt=>order==Less,CmpOp::Le=>order!=Greater,CmpOp::Gt=>order==Greater,CmpOp::Ge=>order!=Less,_=>unreachable!()}}
        }
    })
}

/// Typed boundaries inspect dynamic data once on entry. Tracked scalar carriers retain the
/// scalar annotation during autodiff; F9 owns tensor dtype and symbolic shape guards.
fn annotation_matches(v: &Value, ty: &Type) -> bool {
    match &ty.kind {
        TypeKind::None=>v.is_none(),
        TypeKind::Name(n)=>match n.as_str() {
            "Any"=>true,"int"=>matches!(v,Value::Int(_)),"float"=>matches!(v,Value::Int(_)|Value::Float(_))
                || matches!(v,Value::Tensor(t) if t.raw().ndim()==0 && t.raw().dtype().is_float() && t.raw().is_tracked()),
            "bool"=>matches!(v,Value::Bool(_)),"str"=>matches!(v,Value::Str(_)),"None"=>v.is_none(),
            "list"=>matches!(v,Value::List(_)),"dict"=>matches!(v,Value::Dict(_)),"set"=>matches!(v,Value::Set(_)),"tuple"=>matches!(v,Value::Tuple(_)),
            "tensor"=>matches!(v,Value::Tensor(_)),"range"=>matches!(v,Value::Range(_)),
            name=>matches!(v,Value::Record(r) if r.type_name()==name),
        },
        TypeKind::Union(ts)=>ts.iter().any(|t|annotation_matches(v,t)),
        TypeKind::Fn {..}=>matches!(v,Value::Func(_)),
        TypeKind::Tensor {..}=>matches!(v,Value::Tensor(_)),
        TypeKind::Apply {name,args}=>match (name.as_str(),v,args.as_slice()) {
            ("list",Value::List(xs),[t])=>xs.iter().all(|v|annotation_matches(v,t)),
            ("set",Value::Set(xs),[t])=>xs.iter().all(|v|annotation_matches(v,t)),
            ("dict",Value::Dict(xs),[k,t])=>xs.iter().all(|(key,v)|annotation_matches(key,k)&&annotation_matches(v,t)),
            ("tuple",Value::Tuple(xs),ts)=>xs.len()==ts.len()&&xs.iter().zip(ts).all(|(v,t)|annotation_matches(v,t)),
            _=>false,
        },
    }
}
fn check_annotation(v: &Value, ty: &Type) -> RtResult<()> {
    if annotation_matches(v,ty) {Ok(())}else {
        Err(Fault::new(if v.is_none(){"R215"}else{"R206"},format!("typed boundary expected {}, found {}",ty.dump(),v.type_name()))
            .with_hint("validate dynamic data before passing it to typed code"))
    }
}
