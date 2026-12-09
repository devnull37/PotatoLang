//! The register bytecode VM: the default engine for `potato run`, `potato test` and the REPL.
//!
//! `compile.rs` turns the AST into compact register instructions (`op.rs`), resolving every
//! name to a register, a global slot, a function index or a built-in id. This file runs them.
//!
//! The tree walker (`interp.rs`) stays the reference: the VM reuses its operators and
//! built-ins for everything but the hot int/float cases, evaluates in the same order, and gives
//! every error the same message, hint, code and span. `potato run --tree` runs the tree walker,
//! and the tests compare the two on every test program.
//!
//! Layout: one register stack (`Vec<Value>`). Global slot N is stack[N]; the top level runs
//! with its frame at 0, so its registers 0..G *are* the globals. A call's arguments are built in
//! consecutive registers of the caller, and the callee's frame starts right there.

pub mod compile;
pub mod op;
#[cfg(feature = "vm-profile")]
pub mod profile;

pub mod yukon;
pub mod yukon_cli;
pub mod threads;

use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;

use crate::ast::{BinOp, Expr, FuncDef, Program, TestDef};
use crate::builtins::BUILTINS;
use crate::error::{suggest, PResult, PotatoError};
use crate::interp::{self, call_builtin, index_get, index_set, op_add, op_cmp, op_div, op_in, op_mod, op_mul, op_neg, op_pow, op_sub, parse_number, remove_from, truth, want_int, Io, Oops};
use crate::value::{values_equal, Rng, Value};

use compile::{Env, Globals, Proto};
use op::*;

struct Frame {
    proto: *const Proto,
    /// Where to continue in the caller.
    ip: *const Op,
    base: usize,
    /// Absolute stack index for the callee's result.
    dst: usize,
}

/// How a run of compiled code ended.
pub enum Outcome {
    /// Reached its end (or `ret`): the value given back.
    Done(Value),
    /// The program called `exit(code)`.
    Exit(i32),
}

fn builtin_id(name: &str) -> u8 {
    BUILTINS.iter().position(|b| b.name == name).expect("missing built-in") as u8
}

pub struct Vm<'io> {
    pub io: &'io mut dyn Io,
    pub rng: Rng,
    pub no_sleep: bool,
    pub max_depth: usize,
    /// When an `assert a == b` style check fails, say what both sides were (`potato test`).
    pub assert_details: bool,
    globals: Globals,
    /// How many global slots have been set up on the stack (as Unset).
    globals_ready: usize,
    funcs: Vec<Rc<Proto>>,
    func_index: HashMap<String, u16>,
    func_defs: Vec<Rc<FuncDef>>,
    tests: HashMap<*const FuncDef, Rc<Proto>>,
    stack: Vec<Value>,
    frames: Vec<Frame>,
    text_buf: String,
    id_ask: u8,
    id_ask_num: u8,
    id_time: u8,
    id_len: u8,
}

/// A `Vm` error that says the program can't be compiled for the VM (it is too big, say).
/// `run_program` then falls back to the tree walker.
#[derive(Debug)]
pub struct CompileError(pub String);

macro_rules! cold_err {
    ($e:expr) => {{
        #[cold]
        #[inline(never)]
        fn cold<T>(x: T) -> T {
            x
        }
        cold($e)
    }};
}

impl<'io> Vm<'io> {
    pub fn new(io: &'io mut dyn Io, seed: Option<u64>) -> Self {
        let seed = match seed {
            Some(s) => s,
            None => io.now_ms() as u64 ^ 0x5DEECE66D,
        };
        Vm {
            io,
            rng: Rng::new(seed),
            no_sleep: false,
            max_depth: 3000,
            assert_details: false,
            globals: Globals::default(),
            globals_ready: 0,
            funcs: Vec::new(),
            func_index: HashMap::new(),
            func_defs: Vec::new(),
            tests: HashMap::new(),
            stack: Vec::new(),
            frames: Vec::new(),
            text_buf: String::new(),
            id_ask: builtin_id("ask"),
            id_ask_num: builtin_id("ask_num"),
            id_time: builtin_id("time"),
            id_len: builtin_id("len"),
        }
    }

    // -----------------------------------------------------------------------------------------
    // Loading programs
    // -----------------------------------------------------------------------------------------

    /// Make sure every name used by the program has a global slot (or is a local).
    fn collect_globals(&mut self, prog: &Program) -> Result<(), CompileError> {
        let mut names = Vec::new();
        compile::stmt_names(&prog.stmts, &mut names);
        for f in prog.funcs.iter().chain(prog.tests.iter().map(|t| &t.func)) {
            let mut inner = Vec::new();
            compile::stmt_names(&f.body, &mut inner);
            names.extend(inner.into_iter().filter(|n| !f.locals.contains(n)));
        }
        self.globals.frozen = false;
        for n in &names {
            self.globals.slot(n).map_err(CompileError)?;
        }
        self.globals.frozen = true;
        self.ready_globals();
        Ok(())
    }

    /// New global slots start with no value.
    fn ready_globals(&mut self) {
        let g = self.globals.names.len();
        if self.stack.len() < g {
            self.stack.resize(g, Value::Unset);
        }
        for i in self.globals_ready..g {
            self.stack[i] = Value::Unset;
        }
        self.globals_ready = self.globals_ready.max(g);
    }

    fn env(&mut self) -> (Env<'_>, ()) {
        (Env { globals: &mut self.globals, funcs: &self.func_index, assert_details: self.assert_details }, ())
    }

    /// Compile a whole program: its functions, its tests, and its top level.
    pub fn load(&mut self, prog: &Program) -> Result<Rc<Proto>, CompileError> {
        for f in &prog.funcs {
            if !self.func_index.contains_key(&f.name) {
                if self.funcs.len() >= u16::MAX as usize {
                    return Err(CompileError("too many functions for the VM".into()));
                }
                self.func_index.insert(f.name.clone(), self.funcs.len() as u16);
                self.funcs.push(Rc::new(Proto::default()));
                self.func_defs.push(f.clone());
            }
        }
        self.collect_globals(prog)?;
        for f in &prog.funcs {
            let idx = self.func_index[&f.name] as usize;
            let (mut env, _) = self.env();
            let p = compile::compile_function(&mut env, f).map_err(CompileError)?;
            self.funcs[idx] = Rc::new(p);
            self.func_defs[idx] = f.clone();
        }
        for t in &prog.tests {
            let (mut env, _) = self.env();
            let p = compile::compile_function(&mut env, &t.func).map_err(CompileError)?;
            self.tests.insert(Rc::as_ptr(&t.func), Rc::new(p));
        }
        let (mut env, _) = self.env();
        let main = compile::compile_main(&mut env, &prog.stmts).map_err(CompileError)?;
        Ok(Rc::new(main))
    }

    /// The bytecode of a program (`potato run --bytecode`).
    pub fn disassemble(&mut self, prog: &Program) -> Result<String, CompileError> {
        let main = self.load(prog)?;
        let mut out = main.disassemble();
        for f in &self.funcs {
            out += "\n";
            out += &f.disassemble();
        }
        let mut tests: Vec<&Rc<Proto>> = self.tests.values().collect();
        tests.sort_by(|a, b| a.name.cmp(&b.name));
        for t in tests {
            out += "\n";
            out += &t.disassemble();
        }
        Ok(out)
    }

    /// Run a parsed program. Returns the exit code the program asked for (0 if it just ended).
    pub fn run(&mut self, prog: &Program) -> PResult<i32> {
        let main = self.load(prog).map_err(|e| PotatoError::runtime(0, 0, 0, format!("The VM couldn't compile this program: {}", e.0)))?;
        self.run_main(&main)
    }

    /// Run a top level compiled by `load`.
    pub fn run_main(&mut self, main: &Rc<Proto>) -> PResult<i32> {
        match self.exec(main, 0, 0)? {
            Outcome::Exit(code) => Ok(code),
            Outcome::Done(_) => Ok(0),
        }
    }

    /// Run one `test` block (after the program's top level has run). Returns Some(code) if
    /// the test called `exit`.
    pub fn run_test(&mut self, t: &TestDef) -> PResult<Option<i32>> {
        let proto = match self.tests.get(&Rc::as_ptr(&t.func)) {
            Some(p) => p.clone(),
            None => {
                let (mut env, _) = self.env();
                env.globals.frozen = false;
                let p = compile::compile_function(&mut env, &t.func).map_err(|e| PotatoError::runtime(t.line, 0, 0, e));
                self.globals.frozen = true;
                self.ready_globals();
                Rc::new(p?)
            }
        };
        let base = self.globals.names.len();
        self.ensure_stack(base + proto.nregs);
        for i in 0..proto.nlocals {
            self.stack[base + i] = Value::Unset;
        }
        match self.exec(&proto, base, 1)? {
            Outcome::Exit(code) => Ok(Some(code)),
            Outcome::Done(_) => Ok(None),
        }
    }

    /// Work out one expression in the top level (the REPL). `Err(code)` inside means the
    /// expression called a function that called `exit`.
    pub fn eval(&mut self, e: &Expr) -> PResult<Result<Value, i32>> {
        let mut names = Vec::new();
        compile::stmt_names(&[crate::ast::Stmt { kind: crate::ast::StmtKind::Call(e.clone()), line: e.line, col: e.col }], &mut names);
        self.globals.frozen = false;
        for n in &names {
            self.globals.slot(n).map_err(|m| PotatoError::runtime(e.line, e.col, e.len, m))?;
        }
        self.globals.frozen = true;
        self.ready_globals();
        let (mut env, _) = self.env();
        let p = compile::compile_eval(&mut env, e).map_err(|m| PotatoError::runtime(e.line, e.col, e.len, m))?;
        Ok(match self.exec(&Rc::new(p), 0, 0)? {
            Outcome::Done(v) => Ok(v),
            Outcome::Exit(c) => Err(c),
        })
    }

    // -----------------------------------------------------------------------------------------
    // The REPL's view of the state
    // -----------------------------------------------------------------------------------------

    /// Every global that has a value, sorted by name.
    pub fn global_values(&self) -> Vec<(String, Value)> {
        let mut v: Vec<(String, Value)> = self
            .globals
            .names
            .iter()
            .enumerate()
            .filter(|(i, _)| !matches!(self.stack.get(*i), None | Some(Value::Unset)))
            .map(|(i, n)| (n.clone(), self.stack[i].clone()))
            .collect();
        v.sort_by(|a, b| a.0.cmp(&b.0));
        v
    }

    /// Take a global's value away (it no longer exists afterwards).
    pub fn take_global(&mut self, name: &str) -> Option<Value> {
        let &s = self.globals.index.get(name)?;
        match std::mem::replace(&mut self.stack[s as usize], Value::Unset) {
            Value::Unset => None,
            v => Some(v),
        }
    }

    /// Every function: (name, parameters).
    pub fn functions(&self) -> Vec<(String, Vec<String>)> {
        self.func_defs.iter().map(|f| (f.name.clone(), f.params.clone())).collect()
    }

    /// Forget every variable and function.
    pub fn reset(&mut self) {
        self.globals = Globals::default();
        self.globals_ready = 0;
        self.funcs.clear();
        self.func_index.clear();
        self.func_defs.clear();
        self.tests.clear();
        self.stack.clear();
        self.frames.clear();
    }

    // -----------------------------------------------------------------------------------------
    // Errors (kept out of the hot loop)
    // -----------------------------------------------------------------------------------------

    fn ensure_stack(&mut self, n: usize) {
        if self.stack.len() < n {
            let want = n.max(self.stack.len() * 2).max(256);
            self.stack.resize(want, Value::Unset);
        }
    }

    #[cold]
    #[inline(never)]
    fn fail(&self, p: *const Proto, ip: *const Op, o: Oops) -> PotatoError {
        // `ip` already points past the failing instruction.
        let pc = unsafe { ip.offset_from((*p).code.as_ptr()) as usize };
        let sp = unsafe { (&(*p).spans)[pc - 1] };
        PotatoError::runtime(sp.line as usize, sp.col as usize, sp.len as usize, o.msg).maybe_hint(o.hint)
    }

    #[cold]
    #[inline(never)]
    fn fail_msg(&self, p: *const Proto, ip: *const Op, msg: String, hint: Option<String>) -> PotatoError {
        self.fail(p, ip, Oops { msg, hint })
    }

    /// "There is no variable called 'x'." with a suggestion from what exists right now.
    #[cold]
    #[inline(never)]
    fn no_variable(&self, p: *const Proto, ip: *const Op, slot: usize, base: usize) -> PotatoError {
        let name = &self.globals.names[slot];
        let mut names: Vec<&str> = self.globals.names.iter().enumerate().filter(|(i, _)| !matches!(self.stack[*i], Value::Unset)).map(|(_, n)| n.as_str()).collect();
        let proto = unsafe { &*p };
        if !proto.is_main {
            for (i, n) in proto.local_names.iter().enumerate() {
                if !matches!(self.stack[base + i], Value::Unset) {
                    names.push(n.as_str());
                }
            }
        }
        let hint = match suggest(name, names) {
            Some(s) => format!("Did you mean '{}'?", s),
            None => format!("Make it first with:  var {} = ...", name),
        };
        self.fail_msg(p, ip, format!("There is no variable called '{}'.", name), Some(hint))
    }

    #[cold]
    #[inline(never)]
    fn no_variable_to_change(&self, p: *const Proto, ip: *const Op, slot: usize) -> PotatoError {
        let name = &self.globals.names[slot];
        self.fail_msg(p, ip, format!("There is no variable called '{}' to change yet.", name), Some(format!("Make it first with:  var {} = ...", name)))
    }

    #[cold]
    #[inline(never)]
    fn used_before(&self, p: *const Proto, ip: *const Op, r: usize) -> PotatoError {
        let name = unsafe { &(&(*p).local_names)[r] };
        self.fail_msg(p, ip, format!("'{}' is used before it gets a value.", name), Some(format!("In this function, '{}' gets its value later with 'let' or 'var'. Move that line up.", name)))
    }

    /// `ask(prompt)` and `ask_num(prompt)`: print the prompt, read a line.
    fn input(&mut self, number: bool, prompt: Option<&Value>) -> Result<Value, Oops> {
        let prompt_text = prompt.map(|p| p.to_string()).unwrap_or_default();
        loop {
            self.io.print(&prompt_text);
            let raw = match self.io.read_line() {
                Some(l) => l,
                None => {
                    return Err(Oops {
                        msg: "The program asked for input, but there is no more.".into(),
                        hint: Some("If you piped input in, add one more line. In the playground, use the input box.".into()),
                    })
                }
            };
            let t = raw.trim();
            if !number {
                return Ok(Value::text(t));
            }
            match parse_number(t) {
                Some(v) => return Ok(v),
                None => self.io.print("🥔 That's not a number. Try again!\n"),
            }
        }
    }

    // -----------------------------------------------------------------------------------------
    // The interpreter loop
    // -----------------------------------------------------------------------------------------

    /// Run `proto` with its frame at `base` (the caller sets up its locals). `depth` is how
    /// many calls deep this code already is (1 for a test, which counts like a call).
    pub fn exec(&mut self, proto: &Rc<Proto>, base: usize, depth: usize) -> PResult<Outcome> {
        let entry = self.frames.len();
        self.ensure_stack(base + proto.nregs);
        let r = unsafe { self.run_loop(Rc::as_ptr(proto), base, entry, depth) };
        self.frames.truncate(entry);
        #[cfg(feature = "vm-profile")]
        profile::dump();
        r
    }

    #[allow(clippy::cognitive_complexity)]
    unsafe fn run_loop(&mut self, proto: *const Proto, base0: usize, entry: usize, depth0: usize) -> PResult<Outcome> {
        let mut p: *const Proto = proto;
        let mut code: *const Op = (*p).code.as_ptr();
        let mut ip: *const Op = code;
        let mut base: usize = base0;
        let mut regs: *mut Value = self.stack.as_mut_ptr().add(base);

        macro_rules! reg {
            ($i:expr) => {
                (*regs.add($i as usize))
            };
        }
        macro_rules! fail {
            ($o:expr) => {
                return Err(self.fail(p, ip, $o))
            };
        }
        macro_rules! check {
            ($r:expr) => {
                match $r {
                    Ok(v) => v,
                    Err(o) => fail!(o),
                }
            };
        }
        macro_rules! big {
            () => {
                fail!(cold_err!(interp::too_big::<()>().unwrap_err()))
            };
        }
        macro_rules! float {
            ($f:expr) => {{
                let f: f64 = $f;
                if f.is_finite() {
                    Value::Float(f)
                } else {
                    big!()
                }
            }};
        }
        // Compare two registers: inline int and float cases, the tree walker's op_cmp else.
        macro_rules! cmp {
            ($a:expr, $b:expr, $op:tt, $binop:expr) => {{
                match (&$a, &$b) {
                    (Value::Int(x), Value::Int(y)) => x $op y,
                    (Value::Float(x), Value::Float(y)) => x $op y,
                    (x, y) => match op_cmp($binop, x, y) {
                        Ok(Value::Bool(b)) => b,
                        Ok(_) => unreachable!(),
                        Err(o) => fail!(o),
                    },
                }
            }};
        }
        macro_rules! cmp_i {
            ($a:expr, $v:expr, $op:tt, $binop:expr) => {{
                match &$a {
                    Value::Int(x) => *x $op ($v as i64),
                    x => match op_cmp($binop, x, &Value::Int($v as i64)) {
                        Ok(Value::Bool(b)) => b,
                        Ok(_) => unreachable!(),
                        Err(o) => fail!(o),
                    },
                }
            }};
        }

        #[cfg(feature = "vm-profile")]
        let mut prev: Option<Op> = None;
        loop {
            let cur = ip;
            ip = ip.add(1);
            #[cfg(feature = "vm-profile")]
            {
                profile::record(prev, *cur);
                prev = Some(*cur);
            }
            match *cur {
                Op::Move { dst, src } => {
                    let v = reg!(src).clone();
                    reg!(dst) = v;
                }
                Op::LoadInt { dst, v } => reg!(dst) = Value::Int(v as i64),
                Op::LoadConst { dst, k } => reg!(dst) = (&(*p).consts).get_unchecked(k as usize).clone(),
                Op::LoadNothing { dst } => reg!(dst) = Value::Nothing,
                Op::LoadBool { dst, v } => reg!(dst) = Value::Bool(v),

                Op::CheckLocal { r } => {
                    if let Value::Unset = reg!(r) {
                        return Err(self.used_before(p, ip, r as usize));
                    }
                }
                Op::CheckGlobal { r } => {
                    if let Value::Unset = reg!(r) {
                        return Err(self.no_variable(p, ip, r as usize, base));
                    }
                }
                Op::CheckAssign { r } => {
                    if let Value::Unset = reg!(r) {
                        return Err(self.no_variable_to_change(p, ip, r as usize));
                    }
                }
                Op::GetGlobal { dst, slot } => {
                    let g = &*self.stack.as_ptr().add(slot as usize);
                    if let Value::Unset = g {
                        return Err(self.no_variable(p, ip, slot as usize, base));
                    }
                    let v = g.clone();
                    reg!(dst) = v;
                }
                Op::SetGlobal { slot, src } => {
                    let g = self.stack.as_mut_ptr().add(slot as usize);
                    if let Value::Unset = *g {
                        return Err(self.no_variable_to_change(p, ip, slot as usize));
                    }
                    *g = reg!(src).clone();
                }

                Op::Add { dst, a, b } => {
                    let v = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) => match x.checked_add(*y) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        (Value::Float(x), Value::Float(y)) => float!(x + y),
                        _ => {
                            if dst == a && a != b && append_in_place(&mut reg!(a), &*regs.add(b as usize)) {
                                continue;
                            }
                            check!(op_add(&reg!(a), &reg!(b)))
                        }
                    };
                    reg!(dst) = v;
                }
                Op::AddI { dst, a, v } => {
                    let r = match &reg!(a) {
                        Value::Int(x) => match x.checked_add(v as i64) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        Value::Float(x) => float!(x + v as f64),
                        x => check!(op_add(x, &Value::Int(v as i64))),
                    };
                    reg!(dst) = r;
                }
                Op::AddTo { dst, a, b } => {
                    let v = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) => match x.checked_add(*y) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        (Value::Float(x), Value::Float(y)) => float!(x + y),
                        (Value::List(l), y) if dst == a => {
                            let y = y.clone();
                            l.borrow_mut().push(y);
                            continue;
                        }
                        _ => {
                            if dst == a && a != b && append_in_place(&mut reg!(a), &*regs.add(b as usize)) {
                                continue;
                            }
                            check!(interp::add_to(&reg!(a), reg!(b).clone()))
                        }
                    };
                    reg!(dst) = v;
                }
                Op::AddToI { dst, a, v } => {
                    let r = match &reg!(a) {
                        Value::Int(x) => match x.checked_add(v as i64) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        x => check!(interp::add_to(x, Value::Int(v as i64))),
                    };
                    reg!(dst) = r;
                }
                Op::Sub { dst, a, b } => {
                    let v = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) => match x.checked_sub(*y) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        (Value::Float(x), Value::Float(y)) => float!(x - y),
                        (x, y) => check!(op_sub(x, y)),
                    };
                    reg!(dst) = v;
                }
                Op::SubI { dst, a, v } => {
                    let r = match &reg!(a) {
                        Value::Int(x) => match x.checked_sub(v as i64) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        Value::Float(x) => float!(x - v as f64),
                        x => check!(op_sub(x, &Value::Int(v as i64))),
                    };
                    reg!(dst) = r;
                }
                Op::Mul { dst, a, b } => {
                    let v = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) => match x.checked_mul(*y) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        (Value::Float(x), Value::Float(y)) => float!(x * y),
                        (x, y) => check!(op_mul(x, y)),
                    };
                    reg!(dst) = v;
                }
                Op::MulI { dst, a, v } => {
                    let r = match &reg!(a) {
                        Value::Int(x) => match x.checked_mul(v as i64) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        Value::Float(x) => float!(x * v as f64),
                        x => check!(op_mul(x, &Value::Int(v as i64))),
                    };
                    reg!(dst) = r;
                }
                Op::Div { dst, a, b } => {
                    let v = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) if *y != 0 && !(*y == -1 && *x == i64::MIN) => Value::Int(x / y),
                        (Value::Float(x), Value::Float(y)) if *y != 0.0 => float!(x / y),
                        (x, y) => check!(op_div(x, y)),
                    };
                    reg!(dst) = v;
                }
                Op::DivI { dst, a, v } => {
                    let r = match &reg!(a) {
                        Value::Int(x) if v != 0 && v != -1 => Value::Int(x / v as i64),
                        x => check!(op_div(x, &Value::Int(v as i64))),
                    };
                    reg!(dst) = r;
                }
                Op::Mod { dst, a, b } => {
                    let v = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) if *y != 0 => Value::Int(x.wrapping_rem(*y)),
                        (x, y) => check!(op_mod(x, y)),
                    };
                    reg!(dst) = v;
                }
                Op::ModI { dst, a, v } => {
                    let r = match &reg!(a) {
                        Value::Int(x) if v != 0 => Value::Int(x.wrapping_rem(v as i64)),
                        x => check!(op_mod(x, &Value::Int(v as i64))),
                    };
                    reg!(dst) = r;
                }
                Op::AddIL { dst, v, b } => {
                    let r = match &reg!(b) {
                        Value::Int(y) => match (v as i64).checked_add(*y) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        y => check!(op_add(&Value::Int(v as i64), y)),
                    };
                    reg!(dst) = r;
                }
                Op::MulIL { dst, v, b } => {
                    let r = match &reg!(b) {
                        Value::Int(y) => match (v as i64).checked_mul(*y) {
                            Some(z) => Value::Int(z),
                            None => big!(),
                        },
                        y => check!(op_mul(&Value::Int(v as i64), y)),
                    };
                    reg!(dst) = r;
                }
                Op::Pow { dst, a, b } => {
                    let v = check!(op_pow(&reg!(a), &reg!(b)));
                    reg!(dst) = v;
                }
                Op::Neg { dst, src } => {
                    let v = match &reg!(src) {
                        Value::Int(x) if *x != i64::MIN => Value::Int(-x),
                        Value::Float(f) => Value::Float(-f),
                        x => check!(op_neg(x)),
                    };
                    reg!(dst) = v;
                }
                Op::Not { dst, src } => {
                    let b = match reg!(src) {
                        Value::Bool(b) => b,
                        ref x => check!(truth(x)),
                    };
                    reg!(dst) = Value::Bool(!b);
                }
                Op::ToBool { dst, src } => {
                    let b = match reg!(src) {
                        Value::Bool(b) => b,
                        ref x => check!(truth(x)),
                    };
                    reg!(dst) = Value::Bool(b);
                }

                Op::Eq { dst, a, b } => {
                    let r = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) => x == y,
                        (x, y) => values_equal(x, y),
                    };
                    reg!(dst) = Value::Bool(r);
                }
                Op::Ne { dst, a, b } => {
                    let r = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) => x != y,
                        (x, y) => !values_equal(x, y),
                    };
                    reg!(dst) = Value::Bool(r);
                }
                Op::Lt { dst, a, b } => {
                    let r = cmp!(reg!(a), reg!(b), <, BinOp::Lt);
                    reg!(dst) = Value::Bool(r);
                }
                Op::Le { dst, a, b } => {
                    let r = cmp!(reg!(a), reg!(b), <=, BinOp::Le);
                    reg!(dst) = Value::Bool(r);
                }
                Op::Gt { dst, a, b } => {
                    let r = cmp!(reg!(a), reg!(b), >, BinOp::Gt);
                    reg!(dst) = Value::Bool(r);
                }
                Op::Ge { dst, a, b } => {
                    let r = cmp!(reg!(a), reg!(b), >=, BinOp::Ge);
                    reg!(dst) = Value::Bool(r);
                }
                Op::EqI { dst, a, v } => {
                    let r = match &reg!(a) {
                        Value::Int(x) => *x == v as i64,
                        x => values_equal(x, &Value::Int(v as i64)),
                    };
                    reg!(dst) = Value::Bool(r);
                }
                Op::NeI { dst, a, v } => {
                    let r = match &reg!(a) {
                        Value::Int(x) => *x != v as i64,
                        x => !values_equal(x, &Value::Int(v as i64)),
                    };
                    reg!(dst) = Value::Bool(r);
                }
                Op::LtI { dst, a, v } => {
                    let r = cmp_i!(reg!(a), v, <, BinOp::Lt);
                    reg!(dst) = Value::Bool(r);
                }
                Op::LeI { dst, a, v } => {
                    let r = cmp_i!(reg!(a), v, <=, BinOp::Le);
                    reg!(dst) = Value::Bool(r);
                }
                Op::GtI { dst, a, v } => {
                    let r = cmp_i!(reg!(a), v, >, BinOp::Gt);
                    reg!(dst) = Value::Bool(r);
                }
                Op::GeI { dst, a, v } => {
                    let r = cmp_i!(reg!(a), v, >=, BinOp::Ge);
                    reg!(dst) = Value::Bool(r);
                }
                Op::In { dst, a, b } => {
                    let r = check!(op_in(&reg!(a), &reg!(b)));
                    reg!(dst) = Value::Bool(r);
                }
                Op::NotIn { dst, a, b } => {
                    let r = check!(op_in(&reg!(a), &reg!(b)));
                    reg!(dst) = Value::Bool(!r);
                }

                Op::Jump { t } => ip = code.add(t as usize),
                Op::JumpIf { r, t } => match reg!(r) {
                    Value::Bool(true) => ip = code.add(t as usize),
                    Value::Bool(false) => {}
                    ref x => {
                        let _ = check!(truth(x));
                    }
                },
                Op::JumpIfNot { r, t } => match reg!(r) {
                    Value::Bool(false) => ip = code.add(t as usize),
                    Value::Bool(true) => {}
                    ref x => {
                        let _ = check!(truth(x));
                    }
                },
                Op::AndJump { r, dst, t } => match reg!(r) {
                    Value::Bool(false) => {
                        reg!(dst) = Value::Bool(false);
                        ip = code.add(t as usize);
                    }
                    Value::Bool(true) => {}
                    ref x => {
                        let _ = check!(truth(x));
                    }
                },
                Op::OrJump { r, dst, t } => match reg!(r) {
                    Value::Bool(true) => {
                        reg!(dst) = Value::Bool(true);
                        ip = code.add(t as usize);
                    }
                    Value::Bool(false) => {}
                    ref x => {
                        let _ = check!(truth(x));
                    }
                },

                Op::JEq { a, b, t } => {
                    let r = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) => x == y,
                        (x, y) => values_equal(x, y),
                    };
                    if r {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNe { a, b, t } => {
                    let r = match (&reg!(a), &reg!(b)) {
                        (Value::Int(x), Value::Int(y)) => x == y,
                        (x, y) => values_equal(x, y),
                    };
                    if !r {
                        ip = code.add(t as usize);
                    }
                }
                Op::JLt { a, b, t } => {
                    if cmp!(reg!(a), reg!(b), <, BinOp::Lt) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNLt { a, b, t } => {
                    if !cmp!(reg!(a), reg!(b), <, BinOp::Lt) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JLe { a, b, t } => {
                    if cmp!(reg!(a), reg!(b), <=, BinOp::Le) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNLe { a, b, t } => {
                    if !cmp!(reg!(a), reg!(b), <=, BinOp::Le) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JGt { a, b, t } => {
                    if cmp!(reg!(a), reg!(b), >, BinOp::Gt) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNGt { a, b, t } => {
                    if !cmp!(reg!(a), reg!(b), >, BinOp::Gt) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JGe { a, b, t } => {
                    if cmp!(reg!(a), reg!(b), >=, BinOp::Ge) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNGe { a, b, t } => {
                    if !cmp!(reg!(a), reg!(b), >=, BinOp::Ge) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JEqI { a, v, t } => {
                    let r = match &reg!(a) {
                        Value::Int(x) => *x == v as i64,
                        x => values_equal(x, &Value::Int(v as i64)),
                    };
                    if r {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNeI { a, v, t } => {
                    let r = match &reg!(a) {
                        Value::Int(x) => *x == v as i64,
                        x => values_equal(x, &Value::Int(v as i64)),
                    };
                    if !r {
                        ip = code.add(t as usize);
                    }
                }
                Op::JLtI { a, v, t } => {
                    if cmp_i!(reg!(a), v, <, BinOp::Lt) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNLtI { a, v, t } => {
                    if !cmp_i!(reg!(a), v, <, BinOp::Lt) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JLeI { a, v, t } => {
                    if cmp_i!(reg!(a), v, <=, BinOp::Le) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNLeI { a, v, t } => {
                    if !cmp_i!(reg!(a), v, <=, BinOp::Le) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JGtI { a, v, t } => {
                    if cmp_i!(reg!(a), v, >, BinOp::Gt) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNGtI { a, v, t } => {
                    if !cmp_i!(reg!(a), v, >, BinOp::Gt) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JGeI { a, v, t } => {
                    if cmp_i!(reg!(a), v, >=, BinOp::Ge) {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNGeI { a, v, t } => {
                    if !cmp_i!(reg!(a), v, >=, BinOp::Ge) {
                        ip = code.add(t as usize);
                    }
                }

                Op::JDivI { a, m, t } => {
                    let zero = match &reg!(a) {
                        Value::Int(x) if m != 0 => x.wrapping_rem(m as i64) == 0,
                        x => values_equal(&check!(op_mod(x, &Value::Int(m as i64))), &Value::Int(0)),
                    };
                    if zero {
                        ip = code.add(t as usize);
                    }
                }
                Op::JNDivI { a, m, t } => {
                    let zero = match &reg!(a) {
                        Value::Int(x) if m != 0 => x.wrapping_rem(m as i64) == 0,
                        x => values_equal(&check!(op_mod(x, &Value::Int(m as i64))), &Value::Int(0)),
                    };
                    if !zero {
                        ip = code.add(t as usize);
                    }
                }
                Op::Call { f, args, dst } => {
                    let callee: *const Proto = Rc::as_ptr(self.funcs.get_unchecked(f as usize));
                    if self.frames.len() - entry + depth0 >= self.max_depth {
                        let msg = format!("'{}' went {} calls deep and I ran out of room.", (*callee).name, self.max_depth);
                        return Err(self.fail_msg(p, ip, msg, Some("A function that calls itself needs an 'if' that makes it stop.".into())));
                    }
                    self.frames.push(Frame { proto: p, ip, base, dst: base + dst as usize });
                    base += args as usize;
                    let need = base + (*callee).nregs;
                    if need > self.stack.len() {
                        self.ensure_stack(need);
                    }
                    regs = self.stack.as_mut_ptr().add(base);
                    for i in (*callee).nparams..(*callee).nlocals {
                        reg!(i) = Value::Unset;
                    }
                    p = callee;
                    code = (*p).code.as_ptr();
                    ip = code;
                }
                Op::Ret { src } => {
                    let v = std::mem::replace(&mut reg!(src), Value::Unset);
                    if self.frames.len() == entry {
                        return Ok(Outcome::Done(v));
                    }
                    let fr = self.frames.pop().unwrap_unchecked();
                    p = fr.proto;
                    code = (*p).code.as_ptr();
                    ip = fr.ip;
                    base = fr.base;
                    regs = self.stack.as_mut_ptr().add(base);
                    *self.stack.as_mut_ptr().add(fr.dst) = v;
                }
                Op::RetNothing => {
                    if self.frames.len() == entry {
                        return Ok(Outcome::Done(Value::Nothing));
                    }
                    let fr = self.frames.pop().unwrap_unchecked();
                    p = fr.proto;
                    code = (*p).code.as_ptr();
                    ip = fr.ip;
                    base = fr.base;
                    regs = self.stack.as_mut_ptr().add(base);
                    *self.stack.as_mut_ptr().add(fr.dst) = Value::Nothing;
                }
                Op::CallBuiltin { id, args, n, dst } => {
                    let argv: &[Value] = std::slice::from_raw_parts(regs.add(args as usize), n as usize);
                    let v = if id == self.id_len {
                        match &argv[0] {
                            Value::List(l) => Value::Int(l.borrow().len() as i64),
                            Value::Text(t) => Value::Int(if t.is_ascii() { t.len() } else { t.chars().count() } as i64),
                            _ => check!(call_builtin("len", argv, &mut self.rng, 0.0)),
                        }
                    } else if id == self.id_ask || id == self.id_ask_num {
                        let prompt = argv.first().cloned();
                        check!(self.input(id == self.id_ask_num, prompt.as_ref()))
                    } else {
                        let now = if id == self.id_time { self.io.now_ms() } else { 0.0 };
                        check!(call_builtin(BUILTINS.get_unchecked(id as usize).name, argv, &mut self.rng, now))
                    };
                    reg!(dst) = v;
                }
                Op::Halt { r } => {
                    let code = match reg!(r) {
                        Value::Int(n) => n as i32,
                        _ => 0,
                    };
                    return Ok(Outcome::Exit(code));
                }
                Op::HaltZero => return Ok(Outcome::Exit(0)),

                Op::ForPrep { c, var, t } => {
                    if let (Value::Int(i), Value::Int(end)) = (&reg!(c), &reg!(c + 1)) {
                        if i < end {
                            let i = *i;
                            reg!(var) = Value::Int(i);
                        } else {
                            ip = code.add(t as usize);
                        }
                    }
                }
                Op::ForStep { c, var, t } => {
                    if let (Value::Int(i), Value::Int(end)) = (&mut reg!(c), &reg!(c + 1)) {
                        *i += 1;
                        if *i < *end {
                            let i = *i;
                            reg!(var) = Value::Int(i);
                            ip = code.add(t as usize);
                        }
                    }
                }
                Op::RepeatPrep { c, t } => {
                    if let Value::Int(n) = reg!(c) {
                        if n <= 0 {
                            ip = code.add(t as usize);
                        }
                    }
                }
                Op::RepeatStep { c, t } => {
                    if let Value::Int(n) = &mut reg!(c) {
                        *n -= 1;
                        if *n > 0 {
                            ip = code.add(t as usize);
                        }
                    }
                }
                Op::IterPrep { it } => {
                    let v = std::mem::replace(&mut reg!(it), Value::Nothing);
                    let items = match v {
                        // Nobody else holds this list (a fresh range(), say): no copy needed.
                        Value::List(l) if Rc::strong_count(&l) == 1 && Rc::weak_count(&l) == 0 => Value::List(l),
                        Value::List(l) => Value::list(l.borrow().clone()),
                        Value::Text(t) => Value::list(t.chars().map(|c| Value::text(c.to_string())).collect()),
                        other => fail!(Oops { msg: format!("'for' needs a list or text, not {}.", other.describe()), hint: None }),
                    };
                    reg!(it) = items;
                    reg!(it + 1) = Value::Int(0);
                }
                Op::IterNext { it, var, t } => {
                    let i = match reg!(it + 1) {
                        Value::Int(i) => i as usize,
                        _ => unreachable!(),
                    };
                    let item = match &reg!(it) {
                        Value::List(l) => l.borrow().get(i).cloned(),
                        _ => unreachable!(),
                    };
                    match item {
                        Some(v) => {
                            reg!(var) = v;
                            reg!(it + 1) = Value::Int(i as i64 + 1);
                        }
                        None => ip = code.add(t as usize),
                    }
                }
                Op::CheckInt { r, what } => {
                    if !matches!(reg!(r), Value::Int(_)) {
                        let name = if what == WANT_FOR { "for" } else { "exit" };
                        let _ = check!(want_int(&reg!(r), name));
                    }
                }
                Op::CheckRepeat { r } => {
                    if !matches!(reg!(r), Value::Int(_)) {
                        let msg = format!("'repeat' needs a whole number of times, not {}.", reg!(r).describe());
                        fail!(Oops { msg, hint: None });
                    }
                }

                Op::NewList { dst, start, n } => {
                    let items: Vec<Value> = std::slice::from_raw_parts(regs.add(start as usize), n as usize).to_vec();
                    reg!(dst) = Value::list(items);
                }
                Op::Concat { dst, start, n } => {
                    let mut s = String::new();
                    for v in std::slice::from_raw_parts(regs.add(start as usize), n as usize) {
                        push_display(&mut s, v);
                    }
                    reg!(dst) = Value::text(s);
                }
                Op::IndexGet { dst, x, i } => {
                    let v = match (&reg!(x), &reg!(i)) {
                        (Value::List(l), Value::Int(ix)) => {
                            let l = l.borrow();
                            let n = l.len() as i64;
                            let j = if *ix < 0 { n + ix } else { *ix };
                            if j >= 0 && j < n {
                                l[j as usize].clone()
                            } else {
                                drop(l);
                                check!(index_get(&reg!(x), &reg!(i)))
                            }
                        }
                        (x, i) => check!(index_get(x, i)),
                    };
                    reg!(dst) = v;
                }
                Op::IndexSet { x, i, v } => {
                    let val = reg!(v).clone();
                    check!(index_set(&reg!(x), &reg!(i), val));
                }
                Op::Remove { x, v } => {
                    check!(remove_from(&reg!(x), &reg!(v)));
                }

                Op::Print { start, n, nl } => {
                    let mut s = std::mem::take(&mut self.text_buf);
                    s.clear();
                    for (k, v) in std::slice::from_raw_parts(regs.add(start as usize), n as usize).iter().enumerate() {
                        if k > 0 {
                            s.push(' ');
                        }
                        push_display(&mut s, v);
                    }
                    if nl {
                        s.push('\n');
                    }
                    self.io.print(&s);
                    self.text_buf = s;
                }
                Op::PrintConst { k } => {
                    if let Value::Text(t) = &(&(*p).consts)[k as usize] {
                        self.io.print(t);
                    }
                }
                Op::Sleep { r } => {
                    let ms = match reg!(r) {
                        Value::Int(n) => n.max(0) as f64,
                        Value::Float(f) => f.max(0.0),
                        ref other => fail!(Oops { msg: format!("'sleep' needs a number, not {}.", other.describe()), hint: None }),
                    };
                    if !self.no_sleep {
                        self.io.sleep(ms as u64);
                    }
                }
                Op::AssertFail { k } => {
                    let src = (&(*p).consts)[k as usize].to_string();
                    fail!(Oops { msg: format!("This assert failed: {}", src), hint: None });
                }
                Op::AssertCmp { op, x, y, k } => {
                    const OPS: [BinOp; 8] = [BinOp::Eq, BinOp::Ne, BinOp::Lt, BinOp::Gt, BinOp::Le, BinOp::Ge, BinOp::In, BinOp::NotIn];
                    let (xv, yv) = (&reg!(x), &reg!(y));
                    let r = check!(interp::binary(OPS[op as usize], xv, yv));
                    if !check!(truth(&r)) {
                        let src = (&(*p).consts)[k as usize].to_string();
                        let hint = format!("The left side was {} and the right side was {}.", xv.repr(), yv.repr());
                        fail!(Oops { msg: format!("This assert failed: {}", src), hint: Some(hint) });
                    }
                }
            }
        }
    }
}

/// Append how a value prints (like `Display`, without the formatting machinery for the
/// common cases).
#[inline]
fn push_display(s: &mut String, v: &Value) {
    match v {
        Value::Text(t) => s.push_str(t),
        Value::Int(n) => {
            let _ = write!(s, "{}", n);
        }
        other => {
            let _ = write!(s, "{}", other);
        }
    }
}

/// `text += y` / `text = text + y` when this register holds the only reference to the text:
/// grow it in place (O(1) amortised instead of copying the whole text every time).
#[inline]
fn append_in_place(slot: &mut Value, y: &Value) -> bool {
    if let Value::Text(t) = slot {
        if let Some(s) = Rc::get_mut(t) {
            push_display(s, y);
            return true;
        }
    }
    false
}
