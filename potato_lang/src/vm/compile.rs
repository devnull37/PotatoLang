//! AST -> register bytecode.
//!
//! Names are resolved here, once: a function's parameters and locals become registers 0..n of
//! its frame, globals become fixed slots, and calls go straight to a function index or a
//! built-in id. Nothing is looked up by name while the program runs.
//!
//! The compiler keeps the tree walker's order of evaluation exactly (it is the reference), and
//! gives every instruction the source span the tree walker would use for an error there.

use std::collections::HashMap;

use super::op::*;
use crate::ast::*;
use crate::builtins;
use crate::value::Value;

#[derive(Clone, Copy, Debug, Default)]
pub struct Span {
    pub line: u32,
    pub col: u32,
    pub len: u32,
}

/// One compiled function (or the top level, or a test).
#[derive(Debug, Default)]
pub struct Proto {
    pub name: String,
    pub nparams: usize,
    /// Parameters + locals (registers 0..nlocals).
    pub nlocals: usize,
    /// Every register the frame uses.
    pub nregs: usize,
    pub code: Vec<Op>,
    pub spans: Vec<Span>,
    pub consts: Vec<Value>,
    /// The name of each local register (for error messages).
    pub local_names: Vec<String>,
    pub is_main: bool,
}

impl Proto {
    /// A readable listing: one instruction per line with its source line.
    pub fn disassemble(&self) -> String {
        let mut out = format!("== {} (params {}, locals {}, registers {})\n", self.name, self.nparams, self.nlocals, self.nregs);
        for (i, (op, sp)) in self.code.iter().zip(&self.spans).enumerate() {
            let mut text = format!("{:?}", op);
            if let Op::LoadConst { k, .. } | Op::PrintConst { k } | Op::AssertFail { k } = op {
                text += &format!("    ; {}", self.consts[*k as usize].repr().replace('\n', "\\n"));
            }
            out += &format!("{:>5}  line {:<4} {}\n", i, sp.line, text);
        }
        out
    }
}

/// The global variables: name <-> slot. Slots never move, so code compiled earlier (in the
/// REPL) stays valid when later code adds globals.
#[derive(Default, Debug)]
pub struct Globals {
    pub names: Vec<String>,
    pub index: HashMap<String, Reg>,
    /// While code is being compiled no new globals may appear (the top level's temporaries
    /// sit right after the last global). The VM collects every name first.
    pub frozen: bool,
}

impl Globals {
    pub fn slot(&mut self, name: &str) -> Result<Reg, String> {
        if let Some(&s) = self.index.get(name) {
            return Ok(s);
        }
        if self.frozen {
            return Err(format!("the global '{}' was not collected before compiling", name));
        }
        if self.names.len() >= Reg::MAX as usize - 1024 {
            return Err("too many global variables for the VM".into());
        }
        let s = self.names.len() as Reg;
        self.names.push(name.to_string());
        self.index.insert(name.to_string(), s);
        Ok(s)
    }
}

pub type CResult<T> = Result<T, String>;

/// Everything a function body compiles against.
pub struct Env<'a> {
    pub globals: &'a mut Globals,
    pub funcs: &'a HashMap<String, u16>,
    /// `potato test`: failed `assert a == b` style checks show both sides.
    pub assert_details: bool,
}

// ---------------------------------------------------------------------------------------------
// Finding every global name up front (so the top level's temporaries can start after them)
// ---------------------------------------------------------------------------------------------

fn expr_names(e: &Expr, out: &mut Vec<String>) {
    match &e.kind {
        ExprKind::Var(n) => out.push(n.clone()),
        ExprKind::List(xs) | ExprKind::Interp(xs) | ExprKind::Call(_, xs) => xs.iter().for_each(|x| expr_names(x, out)),
        ExprKind::Neg(a) | ExprKind::Not(a) => expr_names(a, out),
        ExprKind::Binary(_, a, b) | ExprKind::And(a, b) | ExprKind::Or(a, b) | ExprKind::Index(a, b) => {
            expr_names(a, out);
            expr_names(b, out);
        }
        _ => {}
    }
}

fn target_names(t: &Target, out: &mut Vec<String>) {
    out.push(t.name.clone());
    t.indexes.iter().for_each(|x| expr_names(x, out));
}

/// Every name a block mentions (reads, writes, declarations).
pub fn stmt_names(stmts: &[Stmt], out: &mut Vec<String>) {
    for s in stmts {
        match &s.kind {
            StmtKind::Print { args, .. } => args.iter().for_each(|x| expr_names(x, out)),
            StmtKind::NewVar { name, value, .. } => {
                out.push(name.clone());
                expr_names(value, out);
            }
            StmtKind::Assign { target, value } | StmtKind::Compound { target, value, .. } | StmtKind::Remove { target, value } => {
                target_names(target, out);
                expr_names(value, out);
            }
            StmtKind::If { branches, otherwise } => {
                for (c, b) in branches {
                    expr_names(c, out);
                    stmt_names(b, out);
                }
                if let Some(b) = otherwise {
                    stmt_names(b, out);
                }
            }
            StmtKind::While { cond, body } => {
                expr_names(cond, out);
                stmt_names(body, out);
            }
            StmtKind::Repeat { times, body } => {
                expr_names(times, out);
                stmt_names(body, out);
            }
            StmtKind::Count { var, from, to, body } => {
                out.push(var.clone());
                expr_names(from, out);
                expr_names(to, out);
                stmt_names(body, out);
            }
            StmtKind::ForEach { var, iter, body } => {
                out.push(var.clone());
                expr_names(iter, out);
                stmt_names(body, out);
            }
            StmtKind::Return(Some(e)) | StmtKind::Call(e) | StmtKind::Exit(Some(e)) => expr_names(e, out),
            StmtKind::Assert { cond, .. } => expr_names(cond, out),
            StmtKind::Sleep { amount } => expr_names(amount, out),
            _ => {}
        }
    }
}

/// Call `f` on every expression in a block (sub-expressions too).
fn each_expr(stmts: &[Stmt], f: &mut dyn FnMut(&Expr)) {
    fn ex(e: &Expr, f: &mut dyn FnMut(&Expr)) {
        f(e);
        match &e.kind {
            ExprKind::List(xs) | ExprKind::Interp(xs) | ExprKind::Call(_, xs) => xs.iter().for_each(|x| ex(x, f)),
            ExprKind::Neg(a) | ExprKind::Not(a) => ex(a, f),
            ExprKind::Binary(_, a, b) | ExprKind::And(a, b) | ExprKind::Or(a, b) | ExprKind::Index(a, b) => {
                ex(a, f);
                ex(b, f);
            }
            _ => {}
        }
    }
    for s in stmts {
        let t = |t: &Target, f: &mut dyn FnMut(&Expr)| t.indexes.iter().for_each(|x| ex(x, f));
        match &s.kind {
            StmtKind::Print { args, .. } => args.iter().for_each(|x| ex(x, f)),
            StmtKind::NewVar { value, .. } => ex(value, f),
            StmtKind::Assign { target, value } | StmtKind::Compound { target, value, .. } | StmtKind::Remove { target, value } => {
                t(target, f);
                ex(value, f);
            }
            StmtKind::If { branches, otherwise } => {
                for (c, b) in branches {
                    ex(c, f);
                    each_expr(b, f);
                }
                if let Some(b) = otherwise {
                    each_expr(b, f);
                }
            }
            StmtKind::While { cond, body } => {
                ex(cond, f);
                each_expr(body, f);
            }
            StmtKind::Repeat { times, body } => {
                ex(times, f);
                each_expr(body, f);
            }
            StmtKind::Count { from, to, body, .. } => {
                ex(from, f);
                ex(to, f);
                each_expr(body, f);
            }
            StmtKind::ForEach { iter, body, .. } => {
                ex(iter, f);
                each_expr(body, f);
            }
            StmtKind::Return(Some(e)) | StmtKind::Call(e) | StmtKind::Exit(Some(e)) => ex(e, f),
            StmtKind::Assert { cond, .. } => ex(cond, f),
            StmtKind::Sleep { amount } => ex(amount, f),
            _ => {}
        }
    }
}

fn expr_has_user_call(e: &Expr, funcs: &HashMap<String, u16>) -> bool {
    match &e.kind {
        ExprKind::Call(n, xs) => funcs.contains_key(n) || xs.iter().any(|x| expr_has_user_call(x, funcs)),
        ExprKind::List(xs) | ExprKind::Interp(xs) => xs.iter().any(|x| expr_has_user_call(x, funcs)),
        ExprKind::Neg(a) | ExprKind::Not(a) => expr_has_user_call(a, funcs),
        ExprKind::Binary(_, a, b) | ExprKind::And(a, b) | ExprKind::Or(a, b) | ExprKind::Index(a, b) => expr_has_user_call(a, funcs) || expr_has_user_call(b, funcs),
        _ => false,
    }
}

/// Does this statement (not counting nested blocks) call a user function? Such a call can
/// change a global, so top-level code must copy globals it reads before the call happens.
fn stmt_has_user_call(s: &Stmt, funcs: &HashMap<String, u16>) -> bool {
    let f = |e: &Expr| expr_has_user_call(e, funcs);
    let t = |t: &Target| t.indexes.iter().any(f);
    match &s.kind {
        StmtKind::Print { args, .. } => args.iter().any(f),
        StmtKind::NewVar { value, .. } => f(value),
        StmtKind::Assign { target, value } | StmtKind::Compound { target, value, .. } | StmtKind::Remove { target, value } => t(target) || f(value),
        StmtKind::Repeat { times, .. } => f(times),
        StmtKind::Count { from, to, .. } => f(from) || f(to),
        StmtKind::ForEach { iter, .. } => f(iter),
        StmtKind::Return(Some(e)) | StmtKind::Call(e) | StmtKind::Exit(Some(e)) => f(e),
        StmtKind::Assert { cond, .. } => f(cond),
        StmtKind::Sleep { amount } => f(amount),
        // Conditions of if/while are compiled with their own check (see `cond_snapshot`).
        _ => false,
    }
}

// ---------------------------------------------------------------------------------------------
// The function compiler
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy)]
enum Place {
    /// A register of this frame: a local, or (in the top level) a global.
    Reg(Reg),
    /// A global seen from inside a function.
    Global(Reg),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Label(usize);

struct LoopLabels {
    brk: Label,
    cont: Label,
}

pub struct Compiler<'e, 'g> {
    env: &'e mut Env<'g>,
    is_main: bool,
    locals: HashMap<String, Reg>,
    code: Vec<Op>,
    spans: Vec<Span>,
    consts: Vec<Value>,
    text_consts: HashMap<String, u32>,
    next: usize,
    max: usize,
    /// Registers that surely hold a value at this point of the code.
    defined: Vec<bool>,
    def_log: Vec<usize>,
    loops: Vec<LoopLabels>,
    labels: Vec<Option<u32>>,
    fixups: Vec<(usize, Label)>,
    /// Top level only: copy globals into temporaries when they are read (a user call in the
    /// same statement could change them before they are used).
    snapshot: bool,
    first_temp: usize,
    /// Float literals live in registers loaded once when the frame starts (they are never
    /// written), so arithmetic reads them directly instead of loading them every time.
    float_regs: HashMap<u64, Reg>,
}

fn span(e: &Expr) -> Span {
    Span { line: e.line as u32, col: e.col as u32, len: e.len as u32 }
}

fn span3(line: usize, col: usize, len: usize) -> Span {
    Span { line: line as u32, col: col as u32, len: len as u32 }
}

fn small_int(e: &Expr) -> Option<i32> {
    match e.kind {
        ExprKind::Int(n) if n >= i32::MIN as i64 && n <= i32::MAX as i64 => Some(n as i32),
        _ => None,
    }
}

impl<'e, 'g> Compiler<'e, 'g> {
    fn new(env: &'e mut Env<'g>, is_main: bool, first_temp: usize) -> Self {
        Compiler {
            env,
            is_main,
            locals: HashMap::new(),
            code: Vec::new(),
            spans: Vec::new(),
            consts: Vec::new(),
            text_consts: HashMap::new(),
            next: first_temp,
            max: first_temp,
            defined: vec![false; first_temp],
            def_log: Vec::new(),
            loops: Vec::new(),
            labels: Vec::new(),
            fixups: Vec::new(),
            snapshot: false,
            first_temp,
            float_regs: HashMap::new(),
        }
    }

    /// Give the float literals of `body` registers (right after the locals) and load them.
    fn pin_floats(&mut self, body: &[Stmt]) -> CResult<()> {
        let mut seen: Vec<f64> = Vec::new();
        each_expr(body, &mut |e| {
            if let ExprKind::Float(f) = e.kind {
                if seen.len() < 64 && !seen.iter().any(|x| x.to_bits() == f.to_bits()) {
                    seen.push(f);
                }
            }
        });
        for f in seen {
            let r = self.temp()?;
            let k = self.konst(Value::Float(f));
            self.emit(Op::LoadConst { dst: r, k }, Span::default());
            self.float_regs.insert(f.to_bits(), r);
        }
        self.first_temp = self.next;
        self.defined.resize(self.next, false);
        Ok(())
    }

    // ----- registers -----

    fn temp(&mut self) -> CResult<Reg> {
        let r = self.next;
        self.next += 1;
        if self.next > self.max {
            self.max = self.next;
        }
        if r >= Reg::MAX as usize {
            return Err("this function needs too many registers for the VM".into());
        }
        Ok(r as Reg)
    }

    fn temps(&mut self, n: usize) -> CResult<Reg> {
        let first = self.next;
        for _ in 0..n {
            self.temp()?;
        }
        Ok(first as Reg)
    }

    fn free_to(&mut self, mark: usize) {
        self.next = mark;
    }

    fn is_defined(&self, r: Reg) -> bool {
        self.defined.get(r as usize).copied().unwrap_or(false)
    }

    fn define(&mut self, r: Reg) {
        let r = r as usize;
        if r >= self.defined.len() {
            self.defined.resize(r + 1, false);
        }
        if !self.defined[r] {
            self.defined[r] = true;
            self.def_log.push(r);
        }
    }

    fn def_mark(&self) -> usize {
        self.def_log.len()
    }

    fn def_restore(&mut self, mark: usize) {
        while self.def_log.len() > mark {
            let r = self.def_log.pop().unwrap();
            self.defined[r] = false;
        }
    }

    // ----- code -----

    fn emit(&mut self, op: Op, sp: Span) -> usize {
        self.code.push(op);
        self.spans.push(sp);
        self.code.len() - 1
    }

    fn label(&mut self) -> Label {
        self.labels.push(None);
        Label(self.labels.len() - 1)
    }

    fn place(&mut self, l: Label) {
        self.labels[l.0] = Some(self.code.len() as u32);
    }

    /// Emit a jump-like op whose target is a label (patched at the end).
    fn emit_jump(&mut self, op: Op, l: Label, sp: Span) {
        let at = self.emit(op, sp);
        self.fixups.push((at, l));
    }

    fn konst(&mut self, v: Value) -> u32 {
        if let Value::Text(t) = &v {
            if let Some(&k) = self.text_consts.get(&**t) {
                return k;
            }
            self.text_consts.insert(t.to_string(), self.consts.len() as u32);
        }
        self.consts.push(v);
        (self.consts.len() - 1) as u32
    }

    fn resolve(&mut self, name: &str) -> CResult<Place> {
        if let Some(&r) = self.locals.get(name) {
            return Ok(Place::Reg(r));
        }
        let slot = self.env.globals.slot(name)?;
        Ok(if self.is_main { Place::Reg(slot) } else { Place::Global(slot) })
    }


    fn finish(mut self, name: String, nparams: usize, nlocals: usize, local_names: Vec<String>) -> Proto {
        for (at, l) in std::mem::take(&mut self.fixups) {
            let t = self.labels[l.0].expect("a label was never placed");
            self.code[at].set_target(t);
        }
        // Jump threading: a jump to an unconditional jump goes straight to its target (the end
        // of an `if` inside a loop, say). Bounded, in case of a cycle.
        for i in 0..self.code.len() {
            let mut op = self.code[i];
            if let Some(t) = op.target_mut() {
                let mut hops = 0;
                while let Some(Op::Jump { t: next }) = self.code.get(*t as usize) {
                    if hops > 8 || *next == *t {
                        break;
                    }
                    *t = *next;
                    hops += 1;
                }
                self.code[i] = op;
            }
        }
        Proto { name, nparams, nlocals, nregs: self.max.max(nlocals), code: self.code, spans: self.spans, consts: self.consts, local_names, is_main: self.is_main }
    }

    // ----- expressions -----

    /// Compile `e`. The result ends up in `dst` when given; otherwise in the returned register,
    /// which may be a variable's own register (never write to it) or a fresh temporary.
    fn expr(&mut self, e: &Expr, dst: Option<Reg>) -> CResult<Reg> {
        let sp = span(e);
        macro_rules! out {
            () => {
                match dst {
                    Some(d) => d,
                    None => self.temp()?,
                }
            };
        }
        match &e.kind {
            ExprKind::Int(n) => {
                let d = out!();
                if let Some(v) = small_int(e) {
                    self.emit(Op::LoadInt { dst: d, v }, sp);
                } else {
                    let k = self.konst(Value::Int(*n));
                    self.emit(Op::LoadConst { dst: d, k }, sp);
                }
                Ok(d)
            }
            ExprKind::Float(f) => {
                if let (None, Some(&r)) = (dst, self.float_regs.get(&f.to_bits())) {
                    return Ok(r);
                }
                let d = out!();
                let k = self.konst(Value::Float(*f));
                self.emit(Op::LoadConst { dst: d, k }, sp);
                Ok(d)
            }
            ExprKind::Text(s) => {
                let d = out!();
                let k = self.konst(Value::text(s.as_str()));
                self.emit(Op::LoadConst { dst: d, k }, sp);
                Ok(d)
            }
            ExprKind::Bool(b) => {
                let d = out!();
                self.emit(Op::LoadBool { dst: d, v: *b }, sp);
                Ok(d)
            }
            ExprKind::Nothing => {
                let d = out!();
                self.emit(Op::LoadNothing { dst: d }, sp);
                Ok(d)
            }
            ExprKind::List(items) | ExprKind::Interp(items) => {
                let mark = self.next;
                let start = self.temps(items.len())?;
                for (i, it) in items.iter().enumerate() {
                    self.expr(it, Some(start + i as Reg))?;
                }
                self.free_to(mark);
                let d = out!();
                let n = items.len() as u16;
                if matches!(e.kind, ExprKind::List(_)) {
                    self.emit(Op::NewList { dst: d, start, n }, sp);
                } else {
                    self.emit(Op::Concat { dst: d, start, n }, sp);
                }
                Ok(d)
            }
            ExprKind::Var(name) => self.read_var(name, sp, dst),
            ExprKind::Neg(inner) => {
                let mark = self.next;
                let r = self.expr(inner, None)?;
                self.free_to(mark);
                let d = out!();
                self.emit(Op::Neg { dst: d, src: r }, sp);
                Ok(d)
            }
            ExprKind::Not(inner) => {
                let mark = self.next;
                let r = self.expr(inner, None)?;
                self.free_to(mark);
                let d = out!();
                self.emit(Op::Not { dst: d, src: r }, span(inner));
                Ok(d)
            }
            ExprKind::And(a, b) | ExprKind::Or(a, b) => {
                let is_and = matches!(e.kind, ExprKind::And(..));
                let d = out!();
                let mark = self.next;
                let end = self.label();
                let ra = self.expr(a, None)?;
                if is_and {
                    self.emit_jump(Op::AndJump { r: ra, dst: d, t: 0 }, end, span(a));
                } else {
                    self.emit_jump(Op::OrJump { r: ra, dst: d, t: 0 }, end, span(a));
                }
                self.free_to(mark);
                let dm = self.def_mark();
                let rb = self.expr(b, None)?;
                self.def_restore(dm);
                self.emit(Op::ToBool { dst: d, src: rb }, span(b));
                self.free_to(mark);
                self.place(end);
                Ok(d)
            }
            ExprKind::Binary(op, a, b) => self.binary(*op, a, b, sp, dst),
            ExprKind::Index(x, i) => {
                let mark = self.next;
                let rx = self.expr(x, None)?;
                let ri = self.expr(i, None)?;
                self.free_to(mark);
                let d = out!();
                self.emit(Op::IndexGet { dst: d, x: rx, i: ri }, sp);
                Ok(d)
            }
            ExprKind::Call(name, args) => self.call(name, args, sp, dst),
        }
    }

    fn read_var(&mut self, name: &str, sp: Span, dst: Option<Reg>) -> CResult<Reg> {
        match self.resolve(name)? {
            Place::Reg(r) => {
                if !self.is_defined(r) {
                    if !self.is_main {
                        self.emit(Op::CheckLocal { r }, sp);
                    } else {
                        self.emit(Op::CheckGlobal { r }, sp);
                    }
                    self.define(r);
                }
                match dst {
                    Some(d) => {
                        if d != r {
                            self.emit(Op::Move { dst: d, src: r }, sp);
                        }
                        Ok(d)
                    }
                    None if self.snapshot => {
                        let d = self.temp()?;
                        self.emit(Op::Move { dst: d, src: r }, sp);
                        Ok(d)
                    }
                    None => Ok(r),
                }
            }
            Place::Global(slot) => {
                let d = match dst {
                    Some(d) => d,
                    None => self.temp()?,
                };
                self.emit(Op::GetGlobal { dst: d, slot }, sp);
                Ok(d)
            }
        }
    }

    fn binary(&mut self, op: BinOp, a: &Expr, b: &Expr, sp: Span, dst: Option<Reg>) -> CResult<Reg> {
        let mark = self.next;
        if let Some(v) = small_int(b) {
            let mk: Option<fn(Reg, Reg, i32) -> Op> = match op {
                BinOp::Add => Some(|dst, a, v| Op::AddI { dst, a, v }),
                BinOp::Sub => Some(|dst, a, v| Op::SubI { dst, a, v }),
                BinOp::Mul => Some(|dst, a, v| Op::MulI { dst, a, v }),
                BinOp::Div => Some(|dst, a, v| Op::DivI { dst, a, v }),
                BinOp::Mod => Some(|dst, a, v| Op::ModI { dst, a, v }),
                BinOp::Eq => Some(|dst, a, v| Op::EqI { dst, a, v }),
                BinOp::Ne => Some(|dst, a, v| Op::NeI { dst, a, v }),
                BinOp::Lt => Some(|dst, a, v| Op::LtI { dst, a, v }),
                BinOp::Le => Some(|dst, a, v| Op::LeI { dst, a, v }),
                BinOp::Gt => Some(|dst, a, v| Op::GtI { dst, a, v }),
                BinOp::Ge => Some(|dst, a, v| Op::GeI { dst, a, v }),
                _ => None,
            };
            if let Some(mk) = mk {
                let ra = self.expr(a, None)?;
                self.free_to(mark);
                let d = match dst {
                    Some(d) => d,
                    None => self.temp()?,
                };
                self.emit(mk(d, ra, v), sp);
                return Ok(d);
            }
        }
        if let (Some(v), BinOp::Add | BinOp::Mul) = (small_int(a), op) {
            let rb = self.expr(b, None)?;
            self.free_to(mark);
            let d = match dst {
                Some(d) => d,
                None => self.temp()?,
            };
            let ins = if op == BinOp::Add { Op::AddIL { dst: d, v, b: rb } } else { Op::MulIL { dst: d, v, b: rb } };
            self.emit(ins, sp);
            return Ok(d);
        }
        let ra = self.expr(a, None)?;
        let rb = self.expr(b, None)?;
        self.free_to(mark);
        let d = match dst {
            Some(d) => d,
            None => self.temp()?,
        };
        let (dd, a, b) = (d, ra, rb);
        let ins = match op {
            BinOp::Add => Op::Add { dst: dd, a, b },
            BinOp::Sub => Op::Sub { dst: dd, a, b },
            BinOp::Mul => Op::Mul { dst: dd, a, b },
            BinOp::Div => Op::Div { dst: dd, a, b },
            BinOp::Mod => Op::Mod { dst: dd, a, b },
            BinOp::Pow => Op::Pow { dst: dd, a, b },
            BinOp::Eq => Op::Eq { dst: dd, a, b },
            BinOp::Ne => Op::Ne { dst: dd, a, b },
            BinOp::Lt => Op::Lt { dst: dd, a, b },
            BinOp::Le => Op::Le { dst: dd, a, b },
            BinOp::Gt => Op::Gt { dst: dd, a, b },
            BinOp::Ge => Op::Ge { dst: dd, a, b },
            BinOp::In => Op::In { dst: dd, a, b },
            BinOp::NotIn => Op::NotIn { dst: dd, a, b },
        };
        self.emit(ins, sp);
        Ok(d)
    }

    fn call(&mut self, name: &str, args: &[Expr], sp: Span, dst: Option<Reg>) -> CResult<Reg> {
        let mark = self.next;
        let start = self.temps(args.len())?;
        for (i, a) in args.iter().enumerate() {
            self.expr(a, Some(start + i as Reg))?;
        }
        self.free_to(mark);
        let d = match dst {
            Some(d) => d,
            None => self.temp()?,
        };
        if let Some(&f) = self.env.funcs.get(name) {
            // The callee's frame starts at `start`; make sure this frame counts it.
            if self.max < start as usize + 1 {
                self.max = start as usize + 1;
            }
            self.emit(Op::Call { f, args: start, dst: d }, sp);
        } else {
            let id = builtins::BUILTINS.iter().position(|b| b.name == name).ok_or_else(|| format!("no function called '{}'", name))?;
            self.emit(Op::CallBuiltin { id: id as u8, args: start, n: args.len() as u16, dst: d }, sp);
        }
        Ok(d)
    }

    /// Jump to `l` when the condition's truth equals `when`; fall through otherwise.
    fn cond_jump(&mut self, e: &Expr, when: bool, l: Label) -> CResult<()> {
        let sp = span(e);
        match &e.kind {
            ExprKind::Bool(b) => {
                if *b == when {
                    self.emit_jump(Op::Jump { t: 0 }, l, sp);
                }
                Ok(())
            }
            ExprKind::Not(inner) => self.cond_jump(inner, !when, l),
            ExprKind::And(a, b) => {
                if !when {
                    self.cond_jump(a, false, l)?;
                    let dm = self.def_mark();
                    self.cond_jump(b, false, l)?;
                    self.def_restore(dm);
                } else {
                    let skip = self.label();
                    self.cond_jump(a, false, skip)?;
                    let dm = self.def_mark();
                    self.cond_jump(b, true, l)?;
                    self.def_restore(dm);
                    self.place(skip);
                }
                Ok(())
            }
            ExprKind::Or(a, b) => {
                if when {
                    self.cond_jump(a, true, l)?;
                    let dm = self.def_mark();
                    self.cond_jump(b, true, l)?;
                    self.def_restore(dm);
                } else {
                    let skip = self.label();
                    self.cond_jump(a, true, skip)?;
                    let dm = self.def_mark();
                    self.cond_jump(b, false, l)?;
                    self.def_restore(dm);
                    self.place(skip);
                }
                Ok(())
            }
            // `x % m == 0` and `x % m != 0`: one instruction (errors belong to the `%`).
            ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne), lhs, z) if matches!(z.kind, ExprKind::Int(0)) && matches!(&lhs.kind, ExprKind::Binary(BinOp::Mod, _, m) if small_int(m).is_some()) => {
                let (x, m) = match &lhs.kind {
                    ExprKind::Binary(_, x, m) => (x, small_int(m).unwrap()),
                    _ => unreachable!(),
                };
                let mark = self.next;
                let rx = self.expr(x, None)?;
                self.free_to(mark);
                let divisible = (*op == BinOp::Eq) == when;
                let ins = if divisible { Op::JDivI { a: rx, m, t: 0 } } else { Op::JNDivI { a: rx, m, t: 0 } };
                self.emit_jump(ins, l, span(lhs));
                Ok(())
            }
            ExprKind::Binary(op @ (BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Le | BinOp::Gt | BinOp::Ge), a, b) => {
                let mark = self.next;
                if let Some(v) = small_int(b) {
                    let ra = self.expr(a, None)?;
                    self.free_to(mark);
                    let t = 0;
                    let ins = match (op, when) {
                        (BinOp::Eq, true) | (BinOp::Ne, false) => Op::JEqI { a: ra, v, t },
                        (BinOp::Ne, true) | (BinOp::Eq, false) => Op::JNeI { a: ra, v, t },
                        (BinOp::Lt, true) => Op::JLtI { a: ra, v, t },
                        (BinOp::Lt, false) => Op::JNLtI { a: ra, v, t },
                        (BinOp::Le, true) => Op::JLeI { a: ra, v, t },
                        (BinOp::Le, false) => Op::JNLeI { a: ra, v, t },
                        (BinOp::Gt, true) => Op::JGtI { a: ra, v, t },
                        (BinOp::Gt, false) => Op::JNGtI { a: ra, v, t },
                        (BinOp::Ge, true) => Op::JGeI { a: ra, v, t },
                        _ => Op::JNGeI { a: ra, v, t },
                    };
                    self.emit_jump(ins, l, sp);
                    return Ok(());
                }
                let ra = self.expr(a, None)?;
                let rb = self.expr(b, None)?;
                self.free_to(mark);
                let (a, b, t) = (ra, rb, 0);
                let ins = match (op, when) {
                    (BinOp::Eq, true) | (BinOp::Ne, false) => Op::JEq { a, b, t },
                    (BinOp::Ne, true) | (BinOp::Eq, false) => Op::JNe { a, b, t },
                    (BinOp::Lt, true) => Op::JLt { a, b, t },
                    (BinOp::Lt, false) => Op::JNLt { a, b, t },
                    (BinOp::Le, true) => Op::JLe { a, b, t },
                    (BinOp::Le, false) => Op::JNLe { a, b, t },
                    (BinOp::Gt, true) => Op::JGt { a, b, t },
                    (BinOp::Gt, false) => Op::JNGt { a, b, t },
                    (BinOp::Ge, true) => Op::JGe { a, b, t },
                    _ => Op::JNGe { a, b, t },
                };
                self.emit_jump(ins, l, sp);
                Ok(())
            }
            _ => {
                let mark = self.next;
                let r = self.expr(e, None)?;
                self.free_to(mark);
                if when {
                    self.emit_jump(Op::JumpIf { r, t: 0 }, l, sp);
                } else {
                    self.emit_jump(Op::JumpIfNot { r, t: 0 }, l, sp);
                }
                Ok(())
            }
        }
    }

    // ----- statements -----

    fn block(&mut self, stmts: &[Stmt]) -> CResult<()> {
        let dm = self.def_mark();
        for s in stmts {
            self.stmt(s)?;
        }
        self.def_restore(dm);
        Ok(())
    }

    /// Read a target's variable (for `x += ...`, `remove(x, ...)`, `x[i] = ...`).
    fn target_var(&mut self, t: &Target, line: usize) -> CResult<Reg> {
        self.read_var(&t.name, span3(line, t.col, t.len), None)
    }

    /// `x[i][j]`: follow every index; the value ends up in a register.
    fn target_value(&mut self, t: &Target, line: usize) -> CResult<Reg> {
        let mut r = self.target_var(t, line)?;
        for idx in &t.indexes {
            let ri = self.expr(idx, None)?;
            let d = self.temp()?;
            self.emit(Op::IndexGet { dst: d, x: r, i: ri }, span(idx));
            r = d;
        }
        Ok(r)
    }

    /// Store `v` into a target with indexes (the tree walker's `store`).
    fn store_indexed(&mut self, t: &Target, v: Reg, line: usize) -> CResult<()> {
        let mut c = self.target_var(t, line)?;
        let n = t.indexes.len();
        for idx in &t.indexes[..n - 1] {
            let ri = self.expr(idx, None)?;
            let d = self.temp()?;
            self.emit(Op::IndexGet { dst: d, x: c, i: ri }, span(idx));
            c = d;
        }
        let last = &t.indexes[n - 1];
        let ri = self.expr(last, None)?;
        self.emit(Op::IndexSet { x: c, i: ri, v }, span(last));
        Ok(())
    }

    /// Store `v` (a register) into a plain variable (the tree walker's `assign`).
    fn assign_var(&mut self, t: &Target, v: Reg, line: usize) -> CResult<()> {
        let sp = span3(line, t.col, t.len);
        match self.resolve(&t.name)? {
            Place::Reg(r) => {
                if self.is_main && !self.is_defined(r) {
                    self.emit(Op::CheckAssign { r }, sp);
                }
                if r != v {
                    self.emit(Op::Move { dst: r, src: v }, sp);
                }
                self.define(r);
            }
            Place::Global(slot) => {
                self.emit(Op::SetGlobal { slot, src: v }, sp);
            }
        }
        Ok(())
    }

    fn stmt(&mut self, s: &Stmt) -> CResult<()> {
        let line = s.line;
        let mark = self.next;
        self.snapshot = self.is_main && stmt_has_user_call(s, self.env.funcs);
        let r = self.stmt_inner(s, line);
        self.snapshot = false;
        self.free_to(mark);
        r
    }

    fn stmt_inner(&mut self, s: &Stmt, line: usize) -> CResult<()> {
        let lsp = span3(line, 0, 0);
        match &s.kind {
            StmtKind::Print { args, style } => {
                let start = self.temps(args.len())?;
                for (i, a) in args.iter().enumerate() {
                    self.expr(a, Some(start + i as Reg))?;
                }
                self.emit(Op::Print { start, n: args.len() as u16, nl: *style != PrintStyle::NoNewline }, lsp);
            }
            StmtKind::NewVar { name, value, .. } => {
                let r = match self.resolve(name)? {
                    Place::Reg(r) => r,
                    Place::Global(_) => return Err("a declaration resolved to a global".into()),
                };
                self.expr(value, Some(r))?;
                self.define(r);
            }
            StmtKind::Assign { target, value } => {
                if target.indexes.is_empty() {
                    match self.resolve(&target.name)? {
                        // Straight into the variable's register when nothing can go wrong
                        // between computing the value and storing it.
                        Place::Reg(r) if !self.is_main || self.is_defined(r) => {
                            self.expr(value, Some(r))?;
                            self.define(r);
                        }
                        _ => {
                            let v = self.expr(value, None)?;
                            self.assign_var(target, v, line)?;
                        }
                    }
                } else {
                    let v = self.expr(value, None)?;
                    // The value must not change while the indexes are worked out.
                    let v = self.pin(v)?;
                    self.store_indexed(target, v, line)?;
                }
            }
            StmtKind::Compound { target, op, value } => {
                if target.indexes.is_empty() {
                    match self.resolve(&target.name)? {
                        Place::Reg(r) => {
                            let cur = self.target_var(target, line)?;
                            self.compound_op(*op, r, cur, value)?;
                            self.define(r);
                        }
                        Place::Global(slot) => {
                            let cur = self.target_var(target, line)?;
                            self.compound_op(*op, cur, cur, value)?;
                            self.emit(Op::SetGlobal { slot, src: cur }, span3(line, target.col, target.len));
                        }
                    }
                } else {
                    let cur = self.target_value(target, line)?;
                    let cur = self.pin(cur)?;
                    self.compound_op(*op, cur, cur, value)?;
                    self.store_indexed(target, cur, line)?;
                }
            }
            StmtKind::Remove { value, target } => {
                let cur = self.target_value(target, line)?;
                let cur = self.pin(cur)?;
                let v = self.expr(value, None)?;
                self.emit(Op::Remove { x: cur, v }, span(value));
            }
            StmtKind::If { branches, otherwise } => {
                let end = self.label();
                let dm = self.def_mark();
                for (c, body) in branches {
                    let next = self.label();
                    self.cond_snapshot(c);
                    self.cond_jump(c, false, next)?;
                    self.snapshot = false;
                    self.block(body)?;
                    self.emit_jump(Op::Jump { t: 0 }, end, lsp);
                    self.place(next);
                }
                if let Some(body) = otherwise {
                    self.block(body)?;
                }
                self.def_restore(dm);
                self.place(end);
            }
            StmtKind::While { cond, body } => {
                let (top, cont, brk) = (self.label(), self.label(), self.label());
                self.emit_jump(Op::Jump { t: 0 }, cont, lsp);
                self.place(top);
                self.loops.push(LoopLabels { brk, cont });
                self.block(body)?;
                self.loops.pop();
                self.place(cont);
                self.cond_snapshot(cond);
                let dm = self.def_mark();
                self.cond_jump(cond, true, top)?;
                self.def_restore(dm);
                self.snapshot = false;
                self.place(brk);
            }
            StmtKind::Repeat { times, body } => {
                let c = self.temp()?;
                self.expr(times, Some(c))?;
                self.emit(Op::CheckRepeat { r: c }, span3(line, times.col, times.len));
                let (top, cont, brk) = (self.label(), self.label(), self.label());
                self.emit_jump(Op::RepeatPrep { c, t: 0 }, brk, lsp);
                self.place(top);
                self.loops.push(LoopLabels { brk, cont });
                self.block(body)?;
                self.loops.pop();
                self.place(cont);
                self.emit_jump(Op::RepeatStep { c, t: 0 }, top, lsp);
                self.place(brk);
            }
            StmtKind::Count { var, from, to, body } => {
                let c = self.temps(2)?;
                self.expr(from, Some(c))?;
                self.emit(Op::CheckInt { r: c, what: WANT_FOR }, span(from));
                self.expr(to, Some(c + 1))?;
                self.emit(Op::CheckInt { r: c + 1, what: WANT_FOR }, span(to));
                let v = match self.resolve(var)? {
                    Place::Reg(r) => r,
                    Place::Global(_) => return Err("a loop variable resolved to a global".into()),
                };
                let (top, cont, brk) = (self.label(), self.label(), self.label());
                self.emit_jump(Op::ForPrep { c, var: v, t: 0 }, brk, lsp);
                self.place(top);
                let dm = self.def_mark();
                self.define(v);
                self.loops.push(LoopLabels { brk, cont });
                self.block(body)?;
                self.loops.pop();
                self.def_restore(dm);
                self.place(cont);
                self.emit_jump(Op::ForStep { c, var: v, t: 0 }, top, lsp);
                self.place(brk);
            }
            StmtKind::ForEach { var, iter, body } => {
                let it = self.temps(2)?;
                self.expr(iter, Some(it))?;
                self.emit(Op::IterPrep { it }, span3(line, iter.col, iter.len));
                let v = match self.resolve(var)? {
                    Place::Reg(r) => r,
                    Place::Global(_) => return Err("a loop variable resolved to a global".into()),
                };
                let (top, brk) = (self.label(), self.label());
                self.place(top);
                self.emit_jump(Op::IterNext { it, var: v, t: 0 }, brk, lsp);
                let dm = self.def_mark();
                self.define(v);
                self.loops.push(LoopLabels { brk, cont: top });
                self.block(body)?;
                self.loops.pop();
                self.def_restore(dm);
                self.emit_jump(Op::Jump { t: 0 }, top, lsp);
                self.place(brk);
            }
            StmtKind::Break => {
                let l = self.loops.last().ok_or("break outside a loop")?.brk;
                self.emit_jump(Op::Jump { t: 0 }, l, lsp);
            }
            StmtKind::Continue => {
                let l = self.loops.last().ok_or("continue outside a loop")?.cont;
                self.emit_jump(Op::Jump { t: 0 }, l, lsp);
            }
            StmtKind::Return(e) => match e {
                Some(e) => {
                    let r = self.expr(e, None)?;
                    self.emit(Op::Ret { src: r }, lsp);
                }
                None => {
                    self.emit(Op::RetNothing, lsp);
                }
            },
            StmtKind::Call(e) => {
                self.expr(e, None)?;
            }
            StmtKind::Assert { cond, src } => {
                let k = self.konst(Value::text(src.as_str()));
                let csp = span(cond);
                let fail_sp = span3(line, cond.col, cond.len);
                if let (true, ExprKind::Binary(op, a, b)) = (self.env.assert_details, &cond.kind) {
                    if matches!(op, BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge | BinOp::In | BinOp::NotIn) {
                        let x = self.expr(a, None)?;
                        let x = self.pin(x)?;
                        let y = self.expr(b, None)?;
                        let opn = [BinOp::Eq, BinOp::Ne, BinOp::Lt, BinOp::Gt, BinOp::Le, BinOp::Ge, BinOp::In, BinOp::NotIn].iter().position(|o| o == op).unwrap() as u8;
                        self.emit(Op::AssertCmp { op: opn, x, y, k }, csp);
                        return Ok(());
                    }
                }
                let ok = self.label();
                self.cond_jump(cond, true, ok)?;
                self.emit(Op::AssertFail { k }, fail_sp);
                self.place(ok);
            }
            StmtKind::Sleep { amount } => {
                let r = self.expr(amount, None)?;
                self.emit(Op::Sleep { r }, span3(line, amount.col, amount.len));
            }
            StmtKind::ClearScreen => {
                let k = self.konst(Value::text("\x1b[2J\x1b[H"));
                self.emit(Op::PrintConst { k }, lsp);
            }
            StmtKind::DrawPotato => {
                let k = self.konst(Value::text(crate::facts::SPUD.trim_start_matches('\n')));
                self.emit(Op::PrintConst { k }, lsp);
            }
            StmtKind::Exit(e) => match e {
                Some(e) => {
                    let r = self.expr(e, None)?;
                    self.emit(Op::CheckInt { r, what: WANT_EXIT }, span(e));
                    self.emit(Op::Halt { r }, lsp);
                }
                None => {
                    self.emit(Op::HaltZero, lsp);
                }
            },
        }
        Ok(())
    }

    /// Conditions of if/while are compiled outside `stmt`'s snapshot rule: turn it on when
    /// the condition itself calls a user function.
    fn cond_snapshot(&mut self, c: &Expr) -> bool {
        self.snapshot = self.is_main && expr_has_user_call(c, self.env.funcs);
        self.snapshot
    }

    /// Make sure a value lives in a temporary (not a variable's register), so later code in
    /// the same statement can't change it.
    fn pin(&mut self, r: Reg) -> CResult<Reg> {
        if r as usize >= self.first_temp() {
            return Ok(r);
        }
        let d = self.temp()?;
        self.emit(Op::Move { dst: d, src: r }, Span::default());
        Ok(d)
    }

    fn first_temp(&self) -> usize {
        self.first_temp
    }

    /// `dst = cur <op> value` for `+= -= *= /=`; errors point at the value.
    fn compound_op(&mut self, op: CompoundOp, dst: Reg, cur: Reg, value: &Expr) -> CResult<()> {
        let sp = span(value);
        // In the top level a user call in `value` may change the variable: work on a copy.
        let cur = if self.snapshot { self.pin(cur)? } else { cur };
        if let Some(v) = small_int(value) {
            let ins = match op {
                CompoundOp::AddTo => Op::AddToI { dst, a: cur, v },
                CompoundOp::Sub => Op::SubI { dst, a: cur, v },
                CompoundOp::Mul => Op::MulI { dst, a: cur, v },
                CompoundOp::Div => Op::DivI { dst, a: cur, v },
            };
            self.emit(ins, sp);
            return Ok(());
        }
        let b = self.expr(value, None)?;
        let ins = match op {
            CompoundOp::AddTo => Op::AddTo { dst, a: cur, b },
            CompoundOp::Sub => Op::Sub { dst, a: cur, b },
            CompoundOp::Mul => Op::Mul { dst, a: cur, b },
            CompoundOp::Div => Op::Div { dst, a: cur, b },
        };
        self.emit(ins, sp);
        Ok(())
    }
}

/// Compile a function or test body.
pub fn compile_function(env: &mut Env, f: &FuncDef) -> CResult<Proto> {
    let mut c = Compiler::new(env, false, f.locals.len());
    for (i, n) in f.locals.iter().enumerate() {
        c.locals.insert(n.clone(), i as Reg);
    }
    for i in 0..f.params.len() {
        c.define(i as Reg);
    }
    c.pin_floats(&f.body)?;
    c.block(&f.body)?;
    c.emit(Op::RetNothing, Span { line: f.line as u32, col: 0, len: 0 });
    let nlocals = f.locals.len();
    Ok(c.finish(f.name.clone(), f.params.len(), nlocals, f.locals.clone()))
}

/// Compile the top level. `defined` lists global slots known to hold a value already.
pub fn compile_main(env: &mut Env, stmts: &[Stmt]) -> CResult<Proto> {
    let g = env.globals.names.len();
    let mut c = Compiler::new(env, true, g);
    c.pin_floats(stmts)?;
    c.block(stmts)?;
    c.emit(Op::HaltZero, Span::default());
    Ok(c.finish("the top level".into(), 0, 0, Vec::new()))
}

/// Compile one expression as a tiny top-level program that gives back its value (the REPL).
pub fn compile_eval(env: &mut Env, e: &Expr) -> CResult<Proto> {
    let g = env.globals.names.len();
    let mut c = Compiler::new(env, true, g);
    c.snapshot = expr_has_user_call(e, c.env.funcs);
    let r = c.expr(e, None)?;
    // `Ret` moves the value out of its register: never hand it a variable's own register.
    let r = c.pin(r)?;
    c.emit(Op::Ret { src: r }, Span::default());
    Ok(c.finish("the REPL".into(), 0, 0, Vec::new()))
}
