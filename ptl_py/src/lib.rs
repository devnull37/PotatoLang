//! The full Python 3 engine: a dynamic, metered interpreter for programs the typed engine does
//! not run. It has Python's object model (references, identity, classes, generators, big
//! integers) and lives inside the same budgets and capability checks as the rest of the sandbox.
#![forbid(unsafe_code)]
#![allow(clippy::type_complexity, clippy::too_many_arguments, clippy::should_implement_trait, clippy::large_enum_variant)]

pub mod ast;
pub mod bigint;
mod builtins;
pub mod comp;
mod cplx;
mod conv;
mod digest;
mod fast;
mod timsort;
mod iters;
mod json;
#[cfg(feature = "jit")]
mod jit;
mod shape;
#[cfg(not(feature = "jit"))]
#[path = "nojit.rs"]
mod jit;
pub mod lex;
mod mods;
pub mod mt;
mod nd;
pub mod numfmt;
mod obj;
mod ops;
pub mod parse;
mod prof;
pub mod regex;
pub mod route;
mod snap;
pub mod sym;
mod types;
mod val;
mod vm;

use ptl_rt::builtins::host::Host;
use ptl_rt::{sandbox, Fault, Value};
use std::rc::Rc;
use std::sync::Arc;
use sym::{s, Interner};
use val::*;
use vm::*;

/// A program that does not compile.
#[derive(Clone, Debug, PartialEq)]
pub struct CompileError { pub kind: &'static str, pub message: String, pub line: u32, pub col: u32 }
impl From<lex::SynErr> for CompileError { fn from(e: lex::SynErr) -> Self { CompileError { kind: e.kind, message: e.msg, line: e.line, col: e.col } } }

/// A compiled program; cheap to clone and safe to share between threads.
#[derive(Clone)]
pub struct Program { inputs: Option<Arc<comp::Unit>>, unit: Arc<comp::Unit>, names: Arc<Interner>, source: Arc<str> }
impl Program { pub fn source(&self) -> &str { &self.source } }

pub fn compile(source: &str) -> Result<Program, CompileError> { compile_with(source, &[]) }

/// Every module of the library by import name, internal ones too (for tests and tools).
pub fn modules() -> Vec<String> { mods::all_modules() }

/// Whether the built-in type `ty` (`str`, `list`, ...) has the attribute `name` in Python.
pub fn builtin_has(ty: &str, name: &str) -> bool {
    use val::Bt;
    let t = match ty { "str" => Bt::Str, "bytes" => Bt::Bytes, "int" => Bt::Int, "bool" => Bt::Bool, "float" => Bt::Float, "list" => Bt::List, "dict" => Bt::Dict, "set" => Bt::Set, "tuple" => Bt::Tuple, _ => return false };
    let number = matches!(t, Bt::Int | Bt::Bool | Bt::Float);
    name.starts_with("__") && name.ends_with("__") || number && matches!(name, "real" | "imag") || number && t != Bt::Float && matches!(name, "numerator" | "denominator") || sym::known(name).is_some_and(|n| types::has_method(t, n) || types::has_class_method(t, n))
}

/// The modules that a program can import, without the internal ones.
pub fn library() -> Vec<&'static str> { let mut v: Vec<_> = mods::library().collect(); v.sort_unstable(); v.dedup(); v }

/// The top-level functions of `source` that can be called without arguments.
pub fn plain_functions(source: &str) -> Result<Vec<String>, CompileError> {
    let mut names = Interner::default();
    let body = parse::parse_module(source, &mut names)?;
    Ok(body.iter().filter_map(|s| match &s.k {
        ast::Sk::Def(f) if !f.is_async && f.params.pos.iter().chain(&f.params.kwonly).all(|p| p.default.is_some()) => Some(names.name(f.name).to_string()),
        _ => None,
    }).collect())
}

/// Compile a program whose host sets `inputs` (names with literal values) before it starts.
pub fn compile_with(source: &str, inputs: &[(String, String)]) -> Result<Program, CompileError> {
    let mut names = Interner::default();
    let body = parse::parse_module(source, &mut names)?;
    finish_compile(source, &body, names, inputs)
}
fn finish_compile(source: &str, body: &[ast::S], mut names: Interner, inputs: &[(String, String)]) -> Result<Program, CompileError> {
    let (mut unit0, mut globals) = (None, vec![]);
    if !inputs.is_empty() {
        let u = input_unit(inputs, &mut names, vec![])?;
        globals = u.globals.clone();
        unit0 = Some(Arc::new(u));
    }
    let unit = comp::compile(body, &mut names, globals, comp::Opts { capture: true, ..Default::default() })?;
    Ok(Program { inputs: unit0, unit: Arc::new(unit), names: Arc::new(names), source: source.into() })
}
fn input_unit(inputs: &[(String, String)], names: &mut Interner, globals: Vec<sym::Sym>) -> Result<comp::Unit, CompileError> {
    // literals write infinity as `inf`, which Python does not have
    let text: String = inputs.iter().map(|(n, v)| if v.contains("inf") { format!("inf = 1e999\n{n} = {v}\ndel inf\n") } else { format!("{n} = {v}\n") }).collect();
    let body = parse::parse_module(&text, names)?;
    Ok(comp::compile(&body, names, globals, comp::Opts { capture: false, ..Default::default() })?)
}

/// Compile unless the typed engine may run the program: then `None`.
/// `inputs` are names with literal values that the host sets first.
pub fn compile_unless_typed(source: &str, inputs: &[(String, String)]) -> Result<Option<Program>, CompileError> {
    let mut names = Interner::default();
    let body = parse::parse_module(source, &mut names)?;
    let mut given = Vec::with_capacity(inputs.len());
    let mut known = true;
    for (n, text) in inputs {
        let n = names.sym(n);
        match parse::parse_module(text, &mut names) { Ok(b) => match b.into_iter().next().map(|s| s.k) { Some(ast::Sk::Expr(e)) => given.push((n, e)), _ => known = false }, Err(_) => known = false }
    }
    if known && route::typed_safe(source, &body, &names, &given) { return Ok(None) }
    finish_compile(source, &body, names, inputs).map(Some)
}

/// Why a program stopped early.
#[derive(Clone, Debug)]
pub struct Failure {
    /// The runtime's fault code closest to the exception.
    pub code: &'static str,
    /// `ValueError: bad input`, as Python's last traceback line.
    pub message: String,
    pub hint: Option<String>,
    /// Class name of the exception (empty for budget faults).
    pub exception: String,
    pub line: u32,
    pub col: u32,
    /// Python's traceback text (budget faults have none).
    pub traceback: String,
}
#[derive(Debug)]
pub struct Outcome {
    /// Exit code of a normal end (0) or `sys.exit(n)`.
    pub exit: i32,
    pub failure: Option<Failure>,
    /// The last expression statement, else the global `result`.
    pub result: Option<Value>,
    pub result_json: String,
    /// Text written to `sys.stderr` (bounded).
    pub stderr: String,
    pub tool_calls: u64,
}

thread_local! { static JIT: std::cell::Cell<bool> = const { std::cell::Cell::new(true) } }
/// Whether what this thread runs from now on may become machine code (the default, where the crate
/// has the `jit` feature). Results and fuel are the same either way. Returns the old setting.
pub fn allow_jit(on: bool) -> bool { JIT.replace(on) }

/// Run `p` once with fresh state. Call inside an active sandbox to have budgets.
/// `seed` starts `random` in deterministic mode.
pub fn run(p: &Program, host: &mut dyn Host, argv: &[String], seed: u64) -> Outcome {
    let mut st = State::new((*p.names).clone());
    st.seed = seed;
    if !argv.is_empty() { st.argv = argv.to_vec() }
    let mut s = Session { st: Some(st) };
    if let Some(u) = &p.inputs {
        let o = s.exec(u.clone(), "", host);
        if o.failure.is_some() { return o }
    }
    s.exec(p.unit.clone(), &p.source, host)
}

/// Python state that lives on between evaluations.
#[derive(Default)]
pub struct Session { st: Option<State> }
impl Session {
    pub fn new() -> Session { Session { st: Some(State::new(Interner::default())) } }
    /// Compile `source` against the session's names and run it.
    pub fn eval(&mut self, source: &str, host: &mut dyn Host) -> Result<Outcome, CompileError> {
        let st = self.st.get_or_insert_with(|| State::new(Interner::default()));
        let body = parse::parse_module(source, &mut st.names)?;
        let globals = st.mods[0].names.clone();
        let mut unit = comp::compile(&body, &mut st.names, globals, comp::Opts { capture: true, finals: st.fin })?;
        st.turn += 1;
        unit.turn = st.turn;
        st.sources.push(source.into());
        // a kept `result` is not this turn's result unless the turn names it
        st.named_result = source.contains("result");
        Ok(self.exec(Arc::new(unit), source, host))
    }
    fn exec(&mut self, unit: Arc<comp::Unit>, source: &str, host: &mut dyn Host) -> Outcome {
        let Some(mut st) = self.st.take() else { return Outcome { exit: 1, failure: None, result: None, result_json: "null".into(), stderr: String::new(), tool_calls: 0 } };
        st.source = source.to_string();
        st.result = Val::Unbound;
        st.trace.clear();
        st.fatal_at = None;
        st.err_text.clear();
        st.tool_calls = 0;
        #[cfg(feature = "jit")]
        { st.jit_off = st.jit_dead || !JIT.get() }
        // put the thread's registry back even when an engine bug unwinds through here
        struct Back { owner: u32, ids: u32 }
        impl Drop for Back { fn drop(&mut self) { set_owner(self.owner); swap_ids(self.ids); } }
        let _back = Back { owner: set_owner(st.id), ids: swap_ids(st.ids) };
        let mut vm = Vm::new(st, host);
        let code = vm.bind_unit(unit, 0);
        let r = vm.exec_unit(code, None).and_then(|_| mods::close_files(&mut vm)).and_then(|_| vm.last_check());
        let out = vm.finish(r);
        let mut st = vm.st;
        st.frames.clear();
        st.busy.clear();
        st.cur_exc.clear();
        st.cur_locals = None;
        st.depth = 0;
        st.nest = 0;
        #[cfg(debug_assertions)] // (tests compare single steps)
        if std::env::var_os("PTL_STEPS").is_some() { eprintln!("[steps {}]", st.fuel.rem_euclid(vm::STEPS as i64)) }
        if st.fuel > 0 { sandbox::refund(st.fuel as u64 / vm::STEPS) }
        if let Some(p) = &mut st.prof { p.granted -= st.fuel; p.finish(0) }
        st.granted -= st.fuel;
        st.fuel = 0;
        st.ids = swap_ids(0);
        self.st = Some(st);
        out
    }
    /// An independent copy. `None` when its values are nested too deeply to copy.
    pub fn copy(&self) -> Option<Session> {
        let Some(st) = &self.st else { return Some(Session::new()) };
        sandbox::outside(|| snap::copy(st)).map(|st| Session { st: Some(st) })
    }
    /// Start `random` from `seed` (before the first evaluation).
    pub fn set_seed(&mut self, seed: u64) { if let Some(st) = &mut self.st { st.seed = seed } }
    /// Set globals from literals, as the host's inputs.
    pub fn set_inputs(&mut self, inputs: &[(String, String)], host: &mut dyn Host) -> Result<(), CompileError> {
        if inputs.is_empty() { return Ok(()) }
        let st = self.st.get_or_insert_with(|| State::new(Interner::default()));
        let globals = st.mods[0].names.clone();
        let unit = input_unit(inputs, &mut st.names, globals)?;
        self.exec(Arc::new(unit), "", host);
        Ok(())
    }
    fn globals(&self) -> impl Iterator<Item = (&str, &Val)> {
        let st = self.st.as_ref();
        st.into_iter().flat_map(|st| { let m = &st.mods[0]; m.names.iter().zip(&m.g).filter(|x| !x.1.unbound()).map(|x| (st.names.name(*x.0), x.1)) }).filter(|x| !x.0.starts_with("__"))
    }
    /// The names of the variables that hold data.
    pub fn variables(&self) -> Vec<String> { self.globals().filter(|x| !definition(x.1)).map(|x| x.0.to_string()).collect() }
    /// The names of functions and classes.
    pub fn definitions(&self) -> Vec<String> { self.globals().filter(|x| definition(x.1) && !matches!(x.1, Val::Module(_))).map(|x| x.0.to_string()).collect() }
    /// The value of a variable, when it is plain data.
    pub fn get(&self, name: &str) -> Option<Value> { self.globals().find(|x| x.0 == name && !definition(x.1)).and_then(|x| snap::plain(x.1, 0)) }
    pub fn remove(&mut self, name: &str) {
        let Some(st) = &mut self.st else { return };
        let Some(n) = st.names.lookup(name) else { return };
        let m = &mut st.mods[0];
        if let Some(i) = m.map.get(&n) { let v = std::mem::take(&mut m.g[*i as usize]); drop(v) }
    }
}
fn definition(v: &Val) -> bool { matches!(v, Val::Func(_) | Val::Class(_) | Val::Module(_) | Val::NFunc(_)) }

/// What a thread keeps for all its sessions: the registry of live objects and the built-in
/// classes. Sessions hold counted references into it, so a host that runs a session on another
/// thread must move this with it (`swap_thread`), and may let only one of them run at a time.
#[derive(Default)]
pub struct ThreadState(Option<(val::Local, obj::Builtins)>);
/// Make `t` (`Default`: an empty one) the state of this thread and give back the old one.
pub fn swap_thread(mut t: ThreadState) -> ThreadState {
    let (l, c) = match t.0.take() { Some((l, c)) => (Some(l), c), None => (None, Default::default()) };
    ThreadState(Some((val::swap_local(l), obj::swap_builtins(c))))
}
impl Drop for ThreadState {
    fn drop(&mut self) {
        // its objects leave the registry they are in, not the one of this thread
        let Some((l, c)) = self.0.take() else { return };
        let own = val::swap_local(Some(l));
        val::forget_finals();
        drop(c);
        drop(val::swap_local(Some(own)));
    }
}

/// The fault code that stands for a Python exception class.
fn code_of(name: &str) -> &'static str {
    match name {
        "ZeroDivisionError" => "R201", "OverflowError" => "R202", "NameError" => "R203", "UnboundLocalError" => "R204", "IndexError" => "R205", "TypeError" | "AttributeError" => "R206", "RecursionError" => "R208", "AssertionError" => "R209", "EOFError" => "R210",
        "KeyError" => "R214", "ValueError" | "UnicodeDecodeError" | "UnicodeEncodeError" | "UnicodeError" => "R217", "OSError" | "FileNotFoundError" | "FileExistsError" | "PermissionError" | "IsADirectoryError" | "NotADirectoryError" | "ConnectionError" | "TimeoutError" => "R218", "JSONDecodeError" => "R219", "MemoryError" => "R224",
        _ => "R200",
    }
}
fn static_code(c: &str) -> Option<&'static str> {
    const CODES: &[&str] = &["R200", "R201", "R202", "R203", "R204", "R205", "R206", "R207", "R208", "R209", "R210", "R211", "R212", "R213", "R214", "R215", "R216", "R217", "R218", "R219", "R220", "R221", "R222", "R223", "R224", "R225", "R226"];
    CODES.iter().copied().find(|x| *x == c)
}
impl Vm<'_> {
    fn finish(&mut self, r: R<()>) -> Outcome {
        let mut o = Outcome { exit: 0, failure: None, result: None, result_json: "null".into(), stderr: String::new(), tool_calls: 0 };
        let r = r.and_then(|()| {
            let v = match std::mem::take(&mut self.st.result) { Val::Unbound | Val::None if !self.st.named_result => Val::None, Val::Unbound | Val::None => self.st.mods[0].get(s::result).cloned().unwrap_or(Val::None), v => v };
            if v.is_none() { return Ok(()) }
            o.result_json = match json::plain(self, &v)? { Some(t) => t, None => { let t = self.repr(&v)?; let mut q = String::new(); json::escape(&mut q, &t, false); q } };
            self.st.busy.clear();
            o.result = Some(match conv::to_value(self, &v) { Ok(v) => v, Err(e) if matches!(*e, Er::Exc(_)) => { self.st.busy.clear(); let t = self.repr(&v)?; Value::str(&t) } Err(e) => return Err(e) });
            Ok(())
        });
        if let Err(e) = r {
            o.result = None;
            o.result_json = "null".into();
            match *e {
                Er::Fatal(f) => o.failure = Some(self.fatal(f)),
                Er::Exc(e) => self.uncaught(&e, &mut o),
            }
        }
        if let Err(e) = mods::close_files(self) { if o.failure.is_none() { match *e { Er::Fatal(f) => o.failure = Some(self.fatal(f)), Er::Exc(e) => self.uncaught(&e, &mut o) } } }
        if o.failure.is_some() { o.exit = if o.failure.as_ref().is_some_and(|f| sandbox::is_limit_code(f.code)) { 4 } else { 1 } }
        o.stderr = std::mem::take(&mut self.st.err_text);
        o.tool_calls = self.st.tool_calls;
        o
    }
    fn fatal(&mut self, f: Fault) -> Failure {
        let (line, col) = self.st.fatal_at.unwrap_or((0, 0));
        Failure { code: f.code, message: f.msg, hint: f.hint, exception: String::new(), line, col, traceback: String::new() }
    }
    fn uncaught(&mut self, e: &Val, o: &mut Outcome) {
        let Val::Inst(i) = e else { return };
        // the innermost line of the program itself, not of a library
        let at = match &i.load { Load::Exc(d) => d.borrow().tb.iter().find(|x| x.2 == 0).map(|x| x.1), _ => None };
        let (line, col) = match at { Some(l) => (l, self.st.trace.iter().find(|t| t.0 == l).map_or(0, |t| t.1)), None => self.st.trace.first().copied().unwrap_or((0, 0)) };
        let cls = i.cls();
        let is = |t| cls.sym == t || cls.mro.iter().any(|m| m.sym == t);
        if is(s::SystemExit) {
            let a = match &i.load { Load::Exc(d) => d.borrow().args.first().cloned().unwrap_or(Val::None), _ => Val::None };
            o.exit = match a.small() { Some(n) => n as i32, None if a.is_none() => 0, None => { if let Ok(t) = self.str(&a) { self.st.err_text.push_str(&t.s); self.st.err_text.push('\n') } 1 } };
            return;
        }
        // user code (`__str__`) may fail or run out of budget here
        let name = self.full_name(&cls);
        let text = match self.exc_text(e) { Ok(t) => t, Err(x) => match *x { Er::Fatal(f) => { o.failure = Some(self.fatal(f)); return } _ => "<exception str() failed>".into() } };
        let own = |vm: &mut Self, n: &str| { let n = vm.sym(n); vm.own_attr(i, n).and_then(|v| v.as_str().map(|t| t.s.clone())) };
        let (code, hint) = (own(self, "_fault"), own(self, "_hint"));
        let short = name.rsplit('.').next().unwrap_or(&name).to_string();
        let hint = hint.or_else(|| self.suggest(&short, i, &text));
        let base = std::iter::once(&cls).chain(&cls.mro).map(|c| self.class_name(c)).find(|n| code_of(n) != "R200").unwrap_or_default();
        let message = if text.is_empty() { name.clone() } else { format!("{name}: {text}") };
        let traceback = self.traceback(e).unwrap_or_default();
        o.failure = Some(match code.as_deref().and_then(static_code) {
            Some(c) => Failure { code: c, message: text, hint, exception: short, line, col, traceback },
            None => Failure { code: code_of(&base), message, hint, exception: short, line, col, traceback },
        });
    }
    /// What a misspelled name was meant to be.
    fn suggest(&mut self, class: &str, i: &Rc<val::InstObj>, text: &str) -> Option<String> {
        let quoted = || text.split('\'').nth(1).map(str::to_string);
        let (word, known): (String, Vec<String>) = match class {
            "AttributeError" => { let (n, o) = (self.own_attr(i, s::name)?, self.own_attr(i, s::obj)?); (n.as_str()?.s.clone(), self.dir(&o).ok()?) }
            "NameError" => {
                let w = quoted()?;
                if mods::library().any(|m| m == w) { return Some(format!("add `import {w}`")) }
                let m = &self.st.mods[0];
                let mut k: Vec<String> = m.names.iter().zip(&m.g).filter(|x| !x.1.unbound()).map(|x| self.st.names.name(*x.0).to_string()).collect();
                k.extend(builtins::builtin_names());
                (w, k)
            }
            "ModuleNotFoundError" => (quoted()?, mods::library().map(str::to_string).collect()),
            _ => return None,
        };
        if word.len() < 2 || word.len() > 40 { return None }
        let best = known.iter().filter(|k| k.len() <= 60 && (!k.starts_with('_') || word.starts_with('_'))).map(|k| (distance(&word, k), k)).min()?;
        (best.0 > 0 && best.0 <= 1 + word.len() / 4).then(|| format!("did you mean `{}`?", best.1))
    }
    /// The text CPython prints for an uncaught exception.
    pub fn traceback(&mut self, e: &Val) -> R<String> {
        let mut t = Trace { out: String::new(), seen: vec![], depth: 0, close: false };
        self.trace(e, &mut t)?;
        Ok(t.out)
    }
    fn trace(&mut self, e: &Val, t: &mut Trace) -> R<()> {
        let Val::Inst(i) = e else { return Ok(()) };
        t.seen.push(i.id);
        let new = |c: &Val, t: &Trace| matches!(c, Val::Inst(i) if !t.seen.contains(&i.id) && t.seen.len() < 60);
        let Load::Exc(d) = &i.load else { return Ok(()) };
        let (cause, ctx, suppress, tb) = { let d = d.borrow(); (d.cause.clone(), d.context.clone(), d.suppress, d.tb.clone()) };
        if let Some(c) = cause.filter(|c| !c.is_none()) { if new(&c, t) { self.trace(&c, t)?; t.put("\nThe above exception was the direct cause of the following exception:\n\n", '|') } }
        else if let Some(c) = ctx.filter(|c| !suppress && new(c, t)) { self.trace(&c, t)?; t.put("\nDuring handling of the above exception, another exception occurred:\n\n", '|') }
        let cls = i.cls();
        let group = std::iter::once(&cls).chain(&cls.mro).any(|k| k.sym == s::BaseExceptionGroup);
        let top = group && t.depth == 0;
        if top { t.depth = 1 }
        if !tb.is_empty() { t.put(if group { "Exception Group Traceback (most recent call last):\n" } else { "Traceback (most recent call last):\n" }, if top { '+' } else { '|' }) }
        for (n, line, m) in tb.iter().rev().take(50) {
            let file = self.st.file_of(*m);
            t.put(&format!("  File \"{file}\", line {line}, in {}\n", n.s), '|');
            let text = self.st.line_of(&file, *line as usize);
            if !text.is_empty() { t.put(&format!("    {text}\n"), '|') }
        }
        let (name, text) = (self.full_name(&cls), self.exc_text(e)?);
        let name = name.strip_prefix("__main__.").unwrap_or(&name);
        t.put(&if text.is_empty() { format!("{name}\n") } else { format!("{name}: {text}\n") }, '|');
        if !group { return Ok(()) }
        // the members, one numbered block each
        let v = self.getattr(e, s::exceptions)?;
        let xs = self.collect(&v)?;
        let n = xs.len().min(16);
        for (k, x) in xs.iter().take(n).enumerate() {
            let last = k + 1 == n;
            t.close = last;
            let title = if k < 15 { (k + 1).to_string() } else { "...".into() };
            t.out += &format!("{}{}+---------------- {title} ----------------\n", "  ".repeat(t.depth), if k == 0 { "+-" } else { "  " });
            t.depth += 1;
            if k < 15 { if t.depth < 12 { self.nested(|vm| vm.trace(x, t))? } }
            else { let m = xs.len() - 15; t.put(&format!("and {m} more exception{}\n", if m == 1 { "" } else { "s" }), '|') }
            if last && t.close { t.out += &format!("{}+------------------------------------\n", "  ".repeat(t.depth)); t.close = false }
            t.depth -= 1;
            self.room(t.out.len())?;
        }
        if top { t.depth = 0 }
        Ok(())
    }
}
/// The text of a traceback so far. Members of exception groups stand behind a margin.
struct Trace { out: String, seen: Vec<u32>, depth: usize, close: bool }
impl Trace {
    fn put(&mut self, text: &str, margin: char) {
        if self.depth == 0 { return self.out.push_str(text) }
        let pad = "  ".repeat(self.depth);
        for l in text.split_inclusive('\n') { self.out.push_str(&pad); self.out.push(margin); self.out.push(' '); self.out.push_str(l) }
    }
}
#[allow(dead_code)]
fn send_sync() { fn ok<T: Send + Sync>() {} ok::<Program>(); let _ = Rc::new(0); }
/// Edits (swaps of neighbours count once) between two words.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<_>>()];
    for i in 1..=a.len() {
        let mut r = vec![i];
        for j in 1..=b.len() {
            let mut d = (rows[i - 1][j] + 1).min(r[j - 1] + 1).min(rows[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] { d = d.min(rows[i - 2][j - 2] + 1) }
            r.push(d);
        }
        rows.push(r);
    }
    rows[a.len()][b.len()]
}
