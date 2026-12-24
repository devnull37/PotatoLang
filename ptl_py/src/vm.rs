//! The virtual machine: frames, the dispatch loop, calls, generators, exceptions.
use crate::ast::{BinOp, CmpOp, UnOp};
use crate::comp::{Code, Op, Unit, CONST, GLOBAL};
use crate::sym::{s, Interner, Sym};
use crate::val::*;
use ptl_rt::builtins::host::Host;
use ptl_rt::{sandbox, Fault};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

/// Why evaluation stopped: a Python exception, or a fault no program can catch.
#[derive(Clone)]
pub enum Er { Exc(Val), Fatal(Fault) }
pub type R<T> = Result<T, Box<Er>>;
impl From<Fault> for Box<Er> { fn from(f: Fault) -> Self { Box::new(Er::Fatal(f)) } }
pub type Kw<'a> = &'a [(Sym, Val)];

#[derive(Default)]
pub struct Module {
    pub name: String,
    pub names: Vec<Sym>,
    pub map: HashMap<Sym, u32, SymHash>,
    pub g: Vec<Val>,
    /// Builtins under the same slots.
    pub b: Vec<Val>,
    pub native: bool,
    /// The dict `globals()` returned.
    pub dict: Option<Rc<DictObj>>,
}
impl Module {
    pub fn slot(&mut self, n: Sym) -> usize {
        if let Some(i) = self.map.get(&n) { return *i as usize }
        let i = self.names.len();
        self.names.push(n);
        self.map.insert(n, i as u32);
        self.g.push(Val::Unbound);
        self.b.push(crate::builtins::builtin(n));
        i
    }
    pub fn get(&self, n: Sym) -> Option<&Val> { self.map.get(&n).map(|i| &self.g[*i as usize]).filter(|v| !v.unbound()) }
    pub fn set(&mut self, n: Sym, v: Val) { let i = self.slot(n); self.g[i] = v }
}

/// Everything a program leaves behind; it outlives one run in a workspace.
pub struct State {
    pub prof: Option<Box<crate::prof::Prof>>,
    pub names: Interner,
    pub name_vals: Vec<Option<Rc<PStr>>>,
    pub mods: Vec<Module>,
    pub modmap: HashMap<String, u32>,
    /// `sys.modules`, filled up on each access.
    pub sys_modules: Option<Rc<crate::val::DictObj>>,
    // boxed: a call swaps two pointers
    #[allow(clippy::vec_box)]
    pub frames: Vec<Box<Frame>>,
    /// Frames to use again: every register is `Unbound`.
    #[allow(clippy::vec_box)]
    pub pool: Vec<Box<Frame>>,
    pub depth: usize,
    pub limit: usize,
    pub nest: usize,
    pub fuel: i64,
    pub class_ver: u32,
    /// Changes with every change of a class that compiled code may rely on.
    pub facts: u64,
    pub shapes: crate::shape::Shapes,
    pub chars: Vec<Val>,
    pub busy: Vec<usize>,
    pub retval: Val,
    pub yielded: bool,
    pub agen_item: bool,
    pub err_text: String,
    pub sys_mod: Option<u32>,
    /// Empty directories the program made in the virtual workspace.
    pub dirs: Vec<String>,
    pub regexes: Vec<(i64, Rc<PStr>, Rc<OtherObj>)>,
    pub source: String,
    pub cur_locals: Option<Rc<DictObj>>,
    pub cur_mod: u32,
    pub cur_exc: Vec<Val>,
    /// Exceptions that a frame handles while native code runs for it, each with the number of frames
    /// below: such a frame is not among `frames`.
    pub outer: Vec<(usize, Val)>,
    /// The exception `throw` gave to a generator last (its address): the one its caller handles is
    /// not its context. `true`: the generator was not running, so it has none at all.
    pub thrown: (usize, bool),
    /// Class bodies that run with an object from `__prepare__`: (its dict, the object).
    pub spaces: Vec<(usize, Val)>,
    /// Bytes of long texts copied and compared since the last look at the clock.
    pub toil: usize,
    pub result: Val,
    pub id: u32,
    pub ids: u32,
    pub extra_ids: HashMap<usize, u32>,
    pub trace: Vec<(u32, u32)>,
    /// Where a fault that nothing can catch happened: the innermost line of the program.
    pub fatal_at: Option<(u32, u32)>,
    pub files: Vec<Rc<OtherObj>>,
    pub stdin_done: bool,
    pub tool_calls: u64,
    pub writes: u64,
    /// Dict keys made last from data (JSON, CSV rows), by hash: rows share their keys.
    pub keys: Vec<Val>,
    pub argv: Vec<String>,
    pub cwd: String,
    /// Turns of a session so far, and the text of each.
    pub turn: u32,
    pub sources: Vec<Arc<str>>,
    /// Every bound unit's table of code objects. They refer to it too: `drop` empties it.
    pub bound: Vec<crate::val::CodeSet>,
    /// What `random` starts from in deterministic mode.
    pub seed: u64,
    /// `sys.set_int_max_str_digits`; 0 means no limit.
    pub max_digits: usize,
    /// Steps granted so far; less the unspent ones, this is the work done.
    pub granted: i64,
    /// Native calls so far, to look at the clock now and then.
    pub calls: u32,
    /// Calls of `os.urandom`, so two blocks differ under a fixed seed.
    pub urandom: u64,
    /// The program has `__del__` methods or generators with exits: look for garbage that has
    /// code to run. `finalizing`: that code runs now.
    pub fin: bool,
    /// A class of the program has its own way to compare or hash: then these may run Python code.
    pub asks: bool,
    pub finalizing: bool,
    /// A global `result` counts as the result of this run.
    pub named_result: bool,
    /// Machine code of this VM, once something is hot.
    #[cfg(feature = "jit")]
    pub jit: Option<Box<crate::jit::Compiler>>,
    /// No machine code: the host said so, or (`jit_dead`) it cannot work in this state any more.
    #[cfg(feature = "jit")]
    pub jit_off: bool,
    #[cfg(feature = "jit")]
    pub jit_dead: bool,
    /// Instructions left to run in the mode that notes types (0: not in that mode).
    pub looking: u32,
}
pub struct Vm<'h> { pub st: State, pub host: &'h mut dyn Host }
impl std::ops::Deref for Vm<'_> { type Target = State; #[inline] fn deref(&self) -> &State { &self.st } }
impl std::ops::DerefMut for Vm<'_> { #[inline] fn deref_mut(&mut self) -> &mut State { &mut self.st } }

const CHUNK: u64 = 20_000;
/// Engine steps (about one instruction each) per unit of sandbox fuel, so that one unit is about
/// one round of a small loop or one call, as on the typed engine.
pub const STEPS: u64 = 16;

/// Marks a traceback entry whose text is that of a session turn (the low bits).
const OLD_TEXT: u32 = 1 << 31;

impl State {
    /// The file a traceback entry names, and the text of a line in it.
    pub fn file_of(&self, m: u32) -> String {
        if m == 0 || m == OLD_TEXT | self.turn { "main.py".into() } else if m & OLD_TEXT != 0 { format!("turn{}.py", m & !OLD_TEXT) } else { self.mods.get(m as usize).map_or("?".into(), |m| format!("{}.py", m.name)) }
    }
    pub fn line_of(&self, file: &str, line: usize) -> &str {
        self.source_of(file).lines().nth(line.saturating_sub(1)).unwrap_or("").trim()
    }
    /// The source text of the program ("main.py") or of an earlier turn.
    pub fn source_of(&self, file: &str) -> &str {
        if file == "main.py" { &self.source[..] } else { file.strip_prefix("turn").and_then(|t| t.strip_suffix(".py")).and_then(|t| t.parse::<usize>().ok()).and_then(|t| self.sources.get(t.wrapping_sub(1))).map_or("", |s| s) }
    }
    pub fn new(names: Interner) -> State {
        static VMS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let id = VMS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        State {
            prof: None, names, name_vals: vec![], mods: vec![Module { name: "__main__".into(), ..Default::default() }], modmap: HashMap::new(), sys_modules: None, frames: vec![], pool: vec![], depth: 0, limit: 1000, nest: 0, fuel: 0,
            class_ver: 1, facts: 1, shapes: Default::default(), chars: vec![], busy: vec![], retval: Val::None, yielded: false, agen_item: false, spaces: vec![], err_text: String::new(), sys_mod: None, dirs: vec![], regexes: vec![], source: String::new(), cur_locals: None, cur_mod: 0, cur_exc: vec![], outer: vec![], thrown: (0, false), toil: 0, result: Val::Unbound,
            granted: 0, calls: 0, id, ids: 0x1000, extra_ids: HashMap::new(), trace: vec![], fatal_at: None, files: vec![], stdin_done: false, tool_calls: 0, writes: 0, keys: vec![], argv: vec!["main.py".into()], cwd: crate::mods::ROOT.into(), turn: 0, sources: vec![], bound: vec![], seed: 42, max_digits: crate::builtins::MAX_DIGITS, urandom: 0, named_result: true, fin: false, finalizing: false, looking: 0,
            #[cfg(feature = "jit")]
            jit: None,
            #[cfg(feature = "jit")]
            jit_off: false,
            #[cfg(feature = "jit")]
            jit_dead: false, asks: false,
        }
    }
}
impl Drop for State {
    fn drop(&mut self) {
        let mods = std::mem::take(&mut self.mods);
        self.frames.clear();
        self.cur_exc.clear();
        self.outer.clear();
        self.result = Val::None;
        self.retval = Val::None;
        drop(mods);
        for b in self.bound.drain(..) { let v = b.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v) }
        // what is freed below may queue finalizers: they belong to this VM, and go too
        let owner = set_owner(self.id);
        clear_cycles(self.id);
        clear_final(self.id);
        set_owner(owner);
    }
}

/// Modes of `step`.
const RUN: u8 = 0;
const NOTE: u8 = 1;
#[cfg_attr(not(feature = "jit"), allow(dead_code))]
const ONE: u8 = 2;

pub enum Flow {
    /// A new frame starts; the current one waits.
    Push(Box<Frame>),
    Return(Val),
    Yield(Val),
    /// Go on from the frame as it is: a global has a value now, or the mode changed.
    Again,
}

pub fn name_list(xs: &[String]) -> String {
    match xs {
        [] => String::new(),
        [a] => format!("'{a}'"),
        [a, b] => format!("'{a}' and '{b}'"),
        _ => { let n = xs.len(); format!("{}, and '{}'", xs[..n - 1].iter().map(|x| format!("'{x}'")).collect::<Vec<_>>().join(", "), xs[n - 1]) }
    }
}

impl<'h> Vm<'h> {
    pub fn new(st: State, host: &'h mut dyn Host) -> Vm<'h> { Vm { st, host } }

    // ------------------------------------------------------------------------------------ budget

    /// Spend `n` units of fuel.
    #[inline]
    pub fn tick(&mut self, n: u64) -> R<()> {
        self.st.fuel -= n as i64;
        if self.st.fuel < 0 { self.refill() } else { Ok(()) }
    }
    #[cold]
    #[inline(never)]
    pub fn refill(&mut self) -> R<()> {
        while self.st.fuel < 0 {
            let want = CHUNK.max((-self.st.fuel) as u64);
            let got = (sandbox::grant(want.div_ceil(STEPS))? * STEPS) as i64;
            self.st.fuel += got;
            self.st.granted += got;
            if let Some(p) = &mut self.st.prof { p.granted += got }
        }
        Ok(())
    }
    /// `n` bytes of work that has no price in steps: look at the clock now and then.
    pub fn toil(&mut self, n: usize) -> R<()> {
        self.st.toil += n;
        if self.st.toil < 1 << 26 { return Ok(()) }
        self.st.toil = 0;
        Ok(sandbox::poll()?)
    }
    /// The price of a text of `n` bytes that gets `m` more: it is paid each time the length doubles.
    #[inline]
    pub fn longer(&mut self, n: usize, m: usize) -> R<()> {
        let t = n + m;
        if t > LONG && t.ilog2() != n.max(1).ilog2() { self.tick(n as u64 / 64)? }
        Ok(())
    }
    /// After native work: pay what it charged without asking (`st.fuel` below zero), and stop
    /// when it went over the memory budget.
    #[inline]
    pub fn settle(&mut self) -> R<()> {
        if self.st.fuel < 0 { self.refill()? }
        // the clock too: a few calls on large data can take long and yet pay little
        self.st.calls = self.st.calls.wrapping_add(1);
        if self.st.calls & 31 == 0 || sandbox::over_memory() { sandbox::poll()? }
        Ok(())
    }
    /// The end of a run: work since the last look at the budgets counts too.
    pub fn last_check(&mut self) -> R<()> {
        if self.st.fuel < 0 { self.refill()? }
        Ok(sandbox::poll()?)
    }
    /// `len` is the size of a buffer that grows; pay for what is new.
    #[inline]
    pub fn grown(&mut self, len: usize, paid: &mut usize) -> R<()> {
        if len < *paid + (1 << 14) { return Ok(()) }
        let n = len - *paid;
        *paid = len;
        self.room(n)
    }
    /// Refuse an allocation of `bytes` that cannot fit, and pay for the work to fill it.
    pub fn room(&mut self, bytes: usize) -> R<()> {
        if bytes > 1 << 12 {
            sandbox::reserve(bytes)?;
            self.tick(bytes as u64 / 64)?;
        }
        if bytes > isize::MAX as usize / 4 { return self.err(s::MemoryError, "") }
        Ok(())
    }

    // ------------------------------------------------------------------------------------- names

    pub fn nm(&self, n: Sym) -> &str { self.st.names.name(n) }
    pub fn sym(&mut self, t: &str) -> Sym { self.st.names.sym(t) }
    /// The name as a shared string object.
    pub fn name_str(&mut self, n: Sym) -> Rc<PStr> {
        let i = n as usize;
        if let Some(Some(v)) = self.st.name_vals.get(i) { return v.clone() }
        if self.st.name_vals.len() <= i { self.st.name_vals.resize(i + 1, None) }
        let v = Rc::new(PStr::new(self.st.names.name(n).to_string()));
        self.st.name_vals[i] = Some(v.clone());
        v
    }
    pub fn name_val(&mut self, n: Sym) -> Val { Val::Str(self.name_str(n)) }
    /// A one-character string (shared for ASCII).
    /// The text `t` as a dict key, shared with an equal key made shortly before.
    pub fn data_key(&mut self, t: &str) -> (i64, Val) {
        let h = str_hash(t.as_bytes());
        if t.len() > 64 { return (h, Val::str(t)) }
        if self.st.keys.is_empty() { self.st.keys = vec![Val::None; 64] }
        let slot = &mut self.st.keys[h as usize & 63];
        if !matches!(slot, Val::Str(x) if x.s == t) { *slot = Val::str(t) }
        (h, slot.clone())
    }
    pub fn chr(&mut self, c: char) -> Val {
        if (c as u32) < 128 {
            if self.st.chars.is_empty() { self.st.chars = (0..128u8).map(|b| Val::string((b as char).to_string())).collect() }
            return self.st.chars[c as usize].clone();
        }
        Val::string(c.to_string())
    }

    // ------------------------------------------------------------------------------------ errors

    #[cold]
    pub fn exc(&mut self, t: Sym, args: Vec<Val>) -> Val {
        let c = crate::obj::builtin_class(t);
        Val::Inst(InstObj::new(c, Load::Exc(RefCell::new(ExcData { args, ..Default::default() }))))
    }
    #[cold]
    #[inline(never)]
    pub fn error(&mut self, t: Sym, msg: &str) -> Box<Er> {
        let args = if msg.is_empty() { vec![] } else { vec![Val::str(msg)] };
        Box::new(Er::Exc(self.exc(t, args)))
    }
    #[cold]
    pub fn err<T>(&mut self, t: Sym, msg: impl AsRef<str>) -> R<T> { Err(self.error(t, msg.as_ref())) }
    #[cold]
    pub fn type_err<T>(&mut self, msg: impl AsRef<str>) -> R<T> { self.err(s::TypeError, msg) }
    #[cold]
    pub fn value_err<T>(&mut self, msg: impl AsRef<str>) -> R<T> { self.err(s::ValueError, msg) }
    #[cold]
    pub fn key_err<T>(&mut self, k: &Val) -> R<T> { let e = self.exc(s::KeyError, vec![k.clone()]); Err(Box::new(Er::Exc(e))) }
    /// A host or runtime fault as a Python exception when Python has one for it.
    pub fn fault<T>(&mut self, f: Fault, path: Option<&str>) -> R<T> {
        // no handler may hide a budget or capability fault
        if f.code == "R222" || sandbox::is_limit_code(f.code) || sandbox::tripped().is_some() { return Err(Box::new(Er::Fatal(f))) }
        if let Some(p) = path { return Err(self.os_error(s::FileNotFoundError, 2, "No such file or directory", p)) }
        self.err(s::RuntimeError, f.msg)
    }
    pub fn os_error(&mut self, t: Sym, no: i64, text: &str, path: &str) -> Box<Er> {
        let e = self.exc(t, vec![Val::Int(no), Val::str(text)]);
        if let Val::Inst(i) = &e {
            self.set_own(i, s::filename, Val::str(path));
        }
        Box::new(Er::Exc(e))
    }
    pub fn stop_iteration(&mut self, v: Val) -> Box<Er> {
        let args = if v.is_none() { vec![] } else { vec![v] };
        Box::new(Er::Exc(self.exc(s::StopIteration, args)))
    }
    /// Whether `e` is an exception of builtin class `t`.
    pub fn is_exc(&self, e: &Er, t: Sym) -> bool {
        match e { Er::Exc(Val::Inst(i)) => { let c = i.cls(); c.sym == t || c.mro.iter().any(|m| m.sym == t) } _ => false }
    }
    /// `Ok(None)` when `r` failed with `t`.
    pub fn catch<T>(&mut self, r: R<T>, t: Sym) -> R<Option<T>> {
        match r { Ok(v) => Ok(Some(v)), Err(e) if self.is_exc(&e, t) => Ok(None), Err(e) => Err(e) }
    }
    pub fn stop_value(&self, e: &Er) -> Val {
        if let Er::Exc(Val::Inst(i)) = e { if let Load::Exc(d) = &i.load { if let Some(v) = d.borrow().args.first() { return v.clone() } } }
        Val::None
    }

    // ----------------------------------------------------------------------------------- modules

    /// Bind the code of `unit` to module `m`.
    pub fn bind_unit(&mut self, unit: Arc<Unit>, m: u32) -> Rc<CodeRt> {
        if m == 0 && unit.finalize { self.arm_fin() }
        let md = &mut self.st.mods[m as usize];
        // globals of a unit are the module's slots, in order
        for (i, n) in unit.globals.iter().enumerate() {
            if i < md.names.len() { assert_eq!(md.names[i], *n, "global slots") } else { md.slot(*n); }
        }
        if let Some(i) = md.map.get(&s::__name__).map(|i| *i as usize) { if md.g[i].unbound() { md.g[i] = Val::str(&md.name) } }
        let main = unit.main;
        // the docstring, and the script's own path where the program names it
        let doc = unit.codes[main].doc.as_ref().map(|d| Val::str(d));
        // (no new slot in the main module: units that are compiled already count on its slots)
        let i = if m == 0 { md.map.get(&s::__doc__).map(|i| *i as usize) } else { Some(md.slot(s::__doc__) as usize) };
        if let Some(i) = i { if doc.is_some() || md.g[i].unbound() { md.g[i] = doc.unwrap_or(Val::None) } }
        if let (0, Some(i)) = (m, md.map.get(&s::__file__).map(|i| *i as usize)) {
            if md.g[i].unbound() { md.g[i] = self.st.argv.first().map_or(Val::None, |p| Val::str(p)) }
        }
        let builtins = m == 0 && md.map.get(&s::__builtins__).is_some_and(|i| md.g[*i as usize].unbound());
        if builtins { if let Ok(b) = self.load("builtins") { self.st.mods[0].set(s::__builtins__, Val::Module(b as u64)) } }
        let sib = Rc::new(RefCell::new(vec![None; unit.codes.len()]));
        self.st.bound.push(sib.clone());
        Self::code_rt(&unit, main, m, &sib)
    }
    fn code_rt(unit: &Arc<Unit>, idx: usize, module: u32, siblings: &crate::val::CodeSet) -> Rc<CodeRt> {
        if let Some(Some(c)) = siblings.borrow().get(idx) { return c.clone() }
        let c = &unit.codes[idx];
        let rt = Rc::new(CodeRt { unit: unit.clone(), idx, module, consts: c.consts.iter().map(const_val).collect(), hints: vec![std::cell::Cell::new(0); c.ops.len()].into(), siblings: siblings.clone(), gen_unit: Default::default(), heat: std::cell::Cell::new(crate::jit::warm()), prof: Default::default() });
        let mut all = siblings.borrow_mut();
        // (empty again when another copy of the session ended)
        if all.is_empty() { all.resize(unit.codes.len(), None) }
        all[idx] = Some(rt.clone());
        drop(all);
        rt
    }
    pub fn sibling(&self, co: &CodeRt, idx: usize) -> Rc<CodeRt> { Self::code_rt(&co.unit, idx, co.module, &co.siblings) }

    /// Run a unit's main code in its module.
    pub fn exec_unit(&mut self, code: Rc<CodeRt>, ns: Option<Rc<DictObj>>) -> R<Val> {
        let mut f = self.fresh(&code, Ret::Entry);
        f.ns = ns;
        self.run(f)
    }
    /// An empty frame for `code`.
    #[inline]
    pub fn fresh(&mut self, code: &Rc<CodeRt>, ret: Ret) -> Box<Frame> {
        let n = code.code().nregs as usize;
        if let Some(mut f) = self.st.pool.pop() {
            if f.regs.len() < n { f.regs.resize(n, Val::Unbound) }
            if !Rc::ptr_eq(&f.code, code) { f.code = code.clone() }
            f.pc = 0;
            f.ret = ret;
            return f;
        }
        Box::new(Frame { code: code.clone(), regs: vec![Val::Unbound; n], pc: 0, excs: Vec::new(), ret, gen: None, ns: None, sent: Val::Unbound, throw: None })
    }
    /// Release what a finished frame holds, and keep the frame for another call.
    #[inline]
    pub fn recycle(&mut self, mut f: Box<Frame>) {
        let n = f.code.code().nregs as usize;
        for r in f.regs.iter_mut().take(n) { r.put(Val::Unbound) }
        if self.st.pool.len() >= 64 || f.regs.len() > 256 { return }
        if !f.excs.is_empty() { f.excs.clear() }
        f.gen = None;
        f.ns = None;
        f.sent = Val::Unbound;
        f.throw = None;
        self.st.pool.push(f);
    }

    // ------------------------------------------------------------------------------------- calls

    /// Call any callable from native code.
    pub fn call(&mut self, f: &Val, args: &[Val], kw: Kw) -> R<Val> {
        match f {
            Val::Func(func) => {
                #[cfg(feature = "jit")]
                if kw.is_empty() { if let Some(r) = self.hot_native(func, None, args) { return r } }
                let f = self.bind(func, None, args, kw)?;
                self.start(f, Some(func))
            }
            Val::Bound(b) => match &b.f {
                Val::Func(func) => {
                    #[cfg(feature = "jit")]
                    if kw.is_empty() { if let Some(r) = self.hot_native(func, Some(&b.me), args) { return r } }
                    let f = self.bind(func, Some(&b.me), args, kw)?;
                    self.start(f, Some(func))
                }
                Val::NMethod(m) => { let (me, n) = (b.me.clone(), m.name()); self.call_native_method(&me, n, args, kw) }
                g => { self.room((args.len() + 1) * 16)?; let mut v = vec![b.me.clone()]; v.extend_from_slice(args); let g = g.clone(); self.nested(|vm| vm.call(&g, &v, kw)) }
            },
            Val::NFunc(i) => { self.tick(4)?; self.guard(|vm| (crate::builtins::FUNCS[*i as usize].2)(vm, args, kw)) }
            Val::NMethod(m) => {
                let (bt, n) = (m.of(), m.name());
                let Some((me, rest)) = args.split_first() else { let t = format!("unbound method {}.{}() needs an argument", crate::obj::bt_name(bt), self.nm(n)); return self.type_err(t) };
                self.call_unbound(bt, n, me, rest, kw)
            }
            Val::Class(c) => self.instantiate(c, args, kw),
            Val::Other(o) => self.call_other(o, f, args, kw),
            Val::Inst(i) => {
                let c = i.cls();
                match self.class_get(&c, s::__call__) {
                    Some(m) => { let m = self.bind_attr(m, f, &c)?; self.nested(|vm| vm.call(&m, args, kw)) }
                    None => { let t = self.type_name(f); self.type_err(format!("'{t}' object is not callable")) }
                }
            }
            _ => { let t = self.type_name(f); self.type_err(format!("'{t}' object is not callable")) }
        }
    }
    pub fn call1(&mut self, f: &Val, a: &Val) -> R<Val> { self.call(f, std::slice::from_ref(a), NO_KW) }
    /// Call method `n` of `o` when its class defines it in Python (or natively).
    pub fn method(&mut self, o: &Val, n: Sym, args: &[Val]) -> R<Val> { self.call_method(o, n, args, NO_KW) }

    /// Run `f` one level deeper; a RecursionError when the native stack runs low.
    #[inline]
    pub fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        if ptl_rt::stack::low(200 << 10) || self.st.nest > if cfg!(target_arch = "wasm32") { 120 } else { 20_000 } { return self.recursion() }
        self.st.nest += 1;
        let r = f(self);
        self.st.nest -= 1;
        r
    }
    #[cold]
    pub fn recursion<T>(&mut self) -> R<T> { self.err(s::RecursionError, "maximum recursion depth exceeded") }

    /// Run native code. A panic in it (an engine bug) raises instead of taking the host down.
    #[inline]
    pub fn guard<T>(&mut self, f: impl FnOnce(&mut Self) -> R<T>) -> R<T> {
        let outer = self.st.outer.len();
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(self))) {
            Ok(Ok(r)) => { self.settle()?; Ok(r) }
            Ok(e) => e,
            Err(_) => { self.st.outer.truncate(outer); self.err(s::SystemError, "internal error in a built-in function") }
        }
    }

    /// Start a bound call: run it, or make the generator object.
    fn start(&mut self, f: Box<Frame>, #[allow(unused)] func: Option<&Rc<FuncObj>>) -> R<Val> {
        let c = f.code.code();
        if c.is_gen || c.is_async { return Ok(Self::make_gen(f)) }
        // (native code calls Python code that calls native code: only the stack counts these)
        if ptl_rt::stack::low(200 << 10) { self.recycle(f); return self.recursion() }
        #[cfg(feature = "jit")]
        let f = if c.simple { f } else { match self.hot_frame(f, func) { Ok(r) => return r, Err(f) => f } };
        self.run(f)
    }
    fn make_gen(f: Box<Frame>) -> Val {
        let c = f.code.code();
        let kind = match (c.is_gen, c.is_async) { (true, true) => Bt::AsyncGen, (true, false) => Bt::Generator, _ => Bt::Coroutine };
        Val::Gen(GenObj::new(f, kind))
    }
    /// The frame of a call of `func`, still without its arguments.
    #[inline]
    fn frame(&mut self, func: &FuncObj, ret: Ret) -> Box<Frame> {
        let mut f = self.fresh(&func.code, ret);
        let c = func.code.code();
        if c.nfree > 0 { for (i, x) in func.closure.iter().enumerate() { f.regs[c.free_base as usize + i] = Val::Cell(x.clone()) } }
        f
    }

    /// Lay out the arguments of a call in a new frame.
    fn bind(&mut self, func: &Rc<FuncObj>, me: Option<&Val>, args: &[Val], kw: Kw) -> R<Box<Frame>> {
        let co = func.code.clone();
        let c = co.code();
        let np = c.npos as usize;
        let given = args.len() + me.is_some() as usize;
        let mut nf = self.frame(func, Ret::Entry);
        let regs = &mut nf.regs;
        let mut it = me.into_iter().chain(args);
        for r in regs.iter_mut().take(np.min(given)) { if let Some(v) = it.next() { *r = v.clone() } }
        let nk = c.nkwonly as usize;
        if given > np {
            if !c.vararg { return self.too_many(func, given, kw) }
            regs[np + nk] = Val::tuple(it.cloned().collect());
        } else if c.vararg { regs[np + nk] = Val::tuple(vec![]) }
        let mut extra = if c.kwarg { Some(Table::default()) } else { None };
        for (k, v) in kw {
            match c.params[c.npos_only as usize..np + nk].iter().position(|p| p == k) {
                Some(i) => {
                    let i = i + c.npos_only as usize;
                    if !regs[i].unbound() { let t = format!("{}() got multiple values for argument '{}'", self.func_qualname(func), self.nm(*k)); return self.type_err(t) }
                    regs[i] = v.clone();
                }
                None => match &mut extra {
                    Some(t) => { let n = self.name_str(*k); t.push(n.hash(), Val::Str(n), v.clone()) }
                    None => {
                        if c.params[..c.npos_only as usize].contains(k) { let t = format!("{}() got some positional-only arguments passed as keyword arguments: '{}'", self.func_qualname(func), self.nm(*k)); return self.type_err(t) }
                        let t = format!("{}() got an unexpected keyword argument '{}'", self.func_qualname(func), self.nm(*k));
                        return self.type_err(t);
                    }
                },
            }
        }
        if let Some(t) = extra { regs[np + nk + c.vararg as usize] = Val::dict(t) }
        if given < np {
            let defs = func.defaults.borrow();
            let first = np - defs.len().min(np);
            let skip = defs.len().saturating_sub(np);
            for i in first..np { if regs[i].unbound() { regs[i] = defs[i - first + skip].clone() } }
            drop(defs);
            if regs[..np].iter().any(Val::unbound) {
                let miss: Vec<String> = (0..np).filter(|i| regs[*i].unbound()).map(|i| self.nm(c.params[i]).to_string()).collect();
                let t = format!("{}() missing {} required positional argument{}: {}", self.func_qualname(func), miss.len(), if miss.len() == 1 { "" } else { "s" }, name_list(&miss));
                return self.type_err(t);
            }
        }
        if nk > 0 {
            let mut miss = vec![];
            for i in np..np + nk {
                if regs[i].unbound() {
                    let n = self.nm(c.params[i]).to_string();
                    match func.kwdefaults.borrow().as_ref().and_then(|d| d.d.borrow().get_str(&n).cloned()) { Some(v) => regs[i] = v, None => miss.push(n) }
                }
            }
            if !miss.is_empty() {
                let t = format!("{}() missing {} required keyword-only argument{}: {}", self.func_qualname(func), miss.len(), if miss.len() == 1 { "" } else { "s" }, name_list(&miss));
                return self.type_err(t);
            }
        }
        Ok(nf)
    }
    #[cold]
    fn too_many<T>(&mut self, func: &Rc<FuncObj>, given: usize, kw: Kw) -> R<T> {
        let co = func.code.clone();
        let c = co.code();
        let nd = func.defaults.borrow().len();
        let np = c.npos as usize;
        let takes = if nd > 0 { format!("from {} to {np} positional arguments", np - nd) } else { format!("{np} positional argument{}", if np == 1 { "" } else { "s" }) };
        let nk = kw.iter().filter(|k| c.params[np..np + c.nkwonly as usize].contains(&k.0)).count();
        let got = if nk > 0 {
            format!("{given} positional argument{} (and {nk} keyword-only argument{}) were given", if given == 1 { "" } else { "s" }, if nk == 1 { "" } else { "s" })
        } else { format!("{given} {} given", if given == 1 { "was" } else { "were" }) };
        self.type_err(format!("{}() takes {takes} but {got}", self.func_qualname(func)))
    }

    // -------------------------------------------------------------------------------- generators

    /// Resume a generator. `Some(v)`: it yielded; `None`: it finished with `self.retval`.
    pub fn resume(&mut self, g: &Rc<GenObj>, send: Result<Val, Val>) -> R<Option<Val>> {
        match g.state.get() {
            GenState::Running => { let k = gen_word(g.kind); return self.value_err(format!("{k} already executing")) }
            GenState::Done => {
                if let Err(e) = send { self.st.thrown = (e.address(), true); return Err(Box::new(Er::Exc(e))) }
                if g.kind == Bt::Coroutine { return self.err(s::RuntimeError, "cannot reuse already awaited coroutine") }
                self.st.retval = Val::None;
                return Ok(None);
            }
            GenState::New => {
                match &send {
                    Ok(v) if !v.is_none() => { let k = gen_word(g.kind); return self.type_err(format!("can't send non-None value to a just-started {k}")) }
                    Err(e) => { self.st.thrown = (e.address(), true); g.state.set(GenState::Done); g.frame.borrow_mut().take(); return Err(Box::new(Er::Exc(e.clone()))) }
                    _ => {}
                }
            }
            GenState::Suspended => {}
        }
        #[cfg(feature = "jit")]
        if let (Ok(Val::None), true) = (&send, g.code.gen_unit.get() != 0) { if let Some(r) = self.gen_run(g) { return r } }
        // a generator that cannot start its frame stays as it is
        if self.st.depth >= self.st.limit { return self.recursion() }
        self.nested(|_| Ok(()))?;
        let Some(mut f) = g.frame.borrow_mut().take() else { return Ok(None) };
        f.gen = Some(g.clone());
        f.ret = Ret::Entry;
        let fresh = g.state.get() == GenState::New;
        match send {
            Ok(v) => if g.sub.get() { f.sent = v } else if !fresh { Self::put_sent(&mut f, v) },
            Err(e) => f.throw = Some(e),
        }
        g.state.set(GenState::Running);
        self.st.yielded = false;
        let r = self.nested(|vm| vm.run(f));
        match r {
            Ok(v) => if std::mem::take(&mut self.st.yielded) { Ok(Some(v)) } else { self.st.retval = v; Ok(None) },
            Err(e) => { g.state.set(GenState::Done); Err(e) }
        }
    }
    fn put_sent(f: &mut Frame, v: Val) {
        let co = f.code.clone();
        if let Some(Op::Yield { d, .. }) = co.ops().get(f.pc.wrapping_sub(1)) { if (*d as usize) < f.regs.len() { f.regs[*d as usize] = v } }
    }
    /// `close()`: run the pending `finally` blocks. Gives what the generator returned.
    pub fn gen_close(&mut self, g: &Rc<GenObj>) -> R<Val> {
        match g.state.get() {
            GenState::New | GenState::Done => { g.state.set(GenState::Done); g.frame.borrow_mut().take(); Ok(Val::None) }
            _ => {
                let e = self.exc(s::GeneratorExit, vec![]);
                // (made here, so what the caller handles is its context, unlike what `throw` gets)
                let c = self.st.outer.last().map(|x| x.1.clone());
                let c = { let n = self.st.outer.last().map_or(0, |x| x.0); self.st.frames.iter().skip(n).rev().find_map(|f| f.excs.last()).cloned().or(c) };
                Self::first_context(&e, c);
                let r = self.resume(g, Err(e));
                self.st.thrown.0 = 0;
                match r {
                    Ok(Some(_)) => { let k = gen_word(g.kind); self.err(s::RuntimeError, format!("{k} ignored GeneratorExit")) }
                    Ok(None) => { let v = std::mem::take(&mut self.st.retval); Ok(if v.unbound() { Val::None } else { v }) }
                    Err(e) if self.is_exc(&e, s::GeneratorExit) || self.is_exc(&e, s::StopIteration) => Ok(Val::None),
                    Err(e) => Err(e),
                }
            }
        }
    }
    /// Run `__del__` and the pending exits of objects that became garbage.
    pub fn finalize(&mut self) -> R<()> {
        if self.st.finalizing { return Ok(()) }
        self.st.finalizing = true;
        let mut r = Ok(());
        while r.is_ok() { let Some(v) = next_final() else { break }; r = self.finalize_one(v); }
        self.st.finalizing = false;
        r
    }
    /// Finalize one object; what it raises is reported and ignored.
    pub fn finalize_one(&mut self, v: Val) -> R<()> {
        self.tick(8)?;
        let (r, what) = match &v {
            Val::Gen(g) => (self.gen_close(g).map(drop), v.clone()),
            _ => match self.getattr(&v, s::__del__) { Ok(f) => (self.call(&f, &[], NO_KW).map(drop), f), Err(e) => (Err(e), v.clone()) },
        };
        let Err(e) = r else { return Ok(()) };
        match *e {
            Er::Exc(x) => {
                let who = self.repr(&what)?;
                let tb = self.traceback(&x)?;
                self.write_err(&format!("Exception ignored in: {who}\n{tb}"))
            }
            e => Err(Box::new(e)),
        }
    }

    /// One step of a delegation. `Ok(Some)`: pass the value up; `Ok(None)`: done, `self.retval`.
    pub fn await_step(&mut self, it: &Val, sent: Val, throw: Option<Val>) -> R<Option<Val>> { self.step_sub(it, sent, throw) }
    fn step_sub(&mut self, it: &Val, sent: Val, throw: Option<Val>) -> R<Option<Val>> {
        match it {
            Val::Gen(g) if g.kind != Bt::AsyncGen => {
                if let Some(e) = throw {
                    if self.is_exc(&Er::Exc(e.clone()), s::GeneratorExit) { self.gen_close(g)?; return Err(Box::new(Er::Exc(e))) }
                    return self.resume(g, Err(e));
                }
                self.resume(g, Ok(if sent.unbound() { Val::None } else { sent }))
            }
            Val::Other(o) if matches!(o.o, Other::ANext(..)) => {
                let Other::ANext(inner, started) = &o.o else { return Ok(None) };
                let begun = started.replace(true);
                let g = match inner { Val::Tuple(t) => t[0].clone(), v => v.clone() };
                let Val::Gen(g) = &g else { return Ok(None) };
                // (generator, value) is asend, (generator, exception, closing) is athrow and aclose
                let (send, closing) = match inner {
                    Val::Tuple(t) if t.len() == 3 => {
                        let closing = matches!(t[2], Val::Bool(Flag::T));
                        if closing && !begun && matches!(g.state.get(), GenState::New | GenState::Done) { self.gen_close(g)?; self.st.retval = Val::None; return Ok(None) }
                        (if begun { Ok(sent) } else { Err(t[1].clone()) }, closing)
                    }
                    Val::Tuple(t) => (Ok(if begun { sent } else { t[1].clone() }), false),
                    _ => (Ok(sent), false),
                };
                let send = match (throw, send) { (Some(e), _) => Err(e), (None, Ok(v)) => Ok(if v.unbound() || g.state.get() == GenState::New && v.is_none() { Val::None } else { v }), (None, e) => e };
                if let (GenState::New, Ok(v)) = (g.state.get(), &send) { if !v.is_none() { return self.type_err("can't send non-None value to a just-started async generator") } }
                self.st.agen_item = false;
                let r = self.resume(g, send);
                if closing {
                    return match r {
                        Ok(Some(_)) if std::mem::take(&mut self.st.agen_item) => self.err(s::RuntimeError, "async generator ignored GeneratorExit"),
                        Ok(None) => { self.st.retval = Val::None; Ok(None) }
                        Err(e) if self.is_exc(&e, s::GeneratorExit) || self.is_exc(&e, s::StopAsyncIteration) => { self.st.retval = Val::None; Ok(None) }
                        r => r,
                    };
                }
                match r? {
                    Some(v) if std::mem::take(&mut self.st.agen_item) => { self.st.retval = v; Ok(None) }
                    Some(v) => Ok(Some(v)),
                    None => self.err(s::StopAsyncIteration, ""),
                }
            }
            _ => {
                let r = if let Some(e) = throw {
                    if self.is_exc(&Er::Exc(e.clone()), s::GeneratorExit) {
                        if self.has_method(it, s::close) { self.method(it, s::close, &[])?; }
                        return Err(Box::new(Er::Exc(e)));
                    }
                    if self.has_method(it, s::throw) { self.method(it, s::throw, &[e]) } else { return Err(Box::new(Er::Exc(e))) }
                } else if sent.unbound() || sent.is_none() {
                    match self.next_raw(it) { Ok(Some(v)) => Ok(v), Ok(None) => { return Ok(None) } Err(e) => Err(e) }
                } else { self.method(it, s::send, &[sent]) };
                match r {
                    Ok(v) => Ok(Some(v)),
                    Err(e) if self.is_exc(&e, s::StopIteration) => { self.st.retval = self.stop_value(&e); Ok(None) }
                    Err(e) => Err(e),
                }
            }
        }
    }

    // -------------------------------------------------------------------------------- exceptions

    /// Turn the operand of `raise` into an exception instance.
    pub fn make_exc(&mut self, v: &Val) -> R<Val> {
        match v {
            Val::Class(c) if c.is_exc() => {
                let e = self.call(v, &[], NO_KW)?;
                if matches!(&e, Val::Inst(i) if matches!(i.load, Load::Exc(_))) { Ok(e) } else { self.type_err("exceptions must derive from BaseException") }
            }
            Val::Inst(i) if matches!(i.load, Load::Exc(_)) => Ok(v.clone()),
            _ => self.type_err("exceptions must derive from BaseException"),
        }
    }
    pub fn exc_match(&mut self, e: &Val, t: &Val) -> R<bool> {
        let Val::Inst(i) = e else { return Ok(false) };
        let c = i.cls();
        match t {
            Val::Class(k) if k.is_exc() => Ok(c.is_sub(k)),
            Val::Tuple(ts) => { let ts = ts.clone(); self.nested(|vm| { for x in ts.iter() { vm.tick(1)?; if vm.exc_match(e, x)? { return Ok(true) } } Ok(false) }) }
            _ => self.type_err("catching classes that do not inherit from BaseException is not allowed"),
        }
    }
    /// The exception being handled now, looking outwards.
    fn handled(&self, f: &Frame) -> Option<Val> {
        let (n, e) = self.st.outer.last().map_or((0, None), |x| (x.0, Some(&x.1)));
        f.excs.last().or_else(|| self.st.frames.iter().skip(n).rev().find_map(|f| f.excs.last())).or(e).cloned()
    }
    /// Run `f` for a frame that handles `e` meanwhile, if anything.
    pub fn handling<T>(&mut self, e: Option<Val>, f: impl FnOnce(&mut Self) -> T) -> T {
        let Some(e) = e else { return f(self) };
        let n = self.st.outer.len();
        self.st.outer.push((self.st.frames.len(), e));
        let r = f(self);
        self.st.outer.truncate(n);
        r
    }
    pub fn set_context(&self, e: &Val, f: &Frame) {
        if let Some(c) = self.handled(f) { set_context_to(e, &c) }
    }
    fn first_context(e: &Val, c: Option<Val>) {
        if let (Some(c), Val::Inst(i)) = (c, e) { if let Load::Exc(d) = &i.load { if d.borrow().context.is_none() { set_context_to(e, &c) } } }
    }
    /// Split an exception for `except*`: (matching group, rest).
    fn exc_star(&mut self, e: &Val, t: &Val) -> R<(Val, Val)> {
        let group = crate::obj::builtin_class(s::BaseExceptionGroup);
        for k in match t { Val::Tuple(ts) => ts.to_vec(), t => vec![t.clone()] } {
            self.tick(1)?;
            match &k {
                Val::Class(k) if k.is_sub(&group) => return self.type_err("catching ExceptionGroup with except* is not allowed. Use except instead."),
                Val::Class(k) if k.is_exc() => {}
                _ => return self.type_err("catching classes that do not inherit from BaseException is not allowed"),
            }
        }
        let Val::Inst(i) = e else { return Ok((Val::None, Val::Unbound)) };
        if !i.cls().is_sub(&group) {
            if self.exc_match(e, t)? {
                // (this class picks `ExceptionGroup` itself when it can)
                let g = self.call(&Val::Class(group), &[Val::str(""), Val::tuple(vec![e.clone()])], NO_KW)?;
                return Ok((g, Val::Unbound));
            }
            return Ok((Val::None, e.clone()));
        }
        let r = self.method(e, s::split, &[t.clone()])?;
        let Val::Tuple(p) = &r else { return Ok((Val::None, e.clone())) };
        Ok((p[0].clone(), if p[1].is_none() { Val::Unbound } else { p[1].clone() }))
    }

    /// See `Op::ExcJoin`.
    fn exc_join(&mut self, whole: &Val, rest: Val, l: &Val) -> R<Val> {
        let group = crate::obj::builtin_class(s::BaseExceptionGroup);
        let is_group = |v: &Val| matches!(v, Val::Inst(i) if i.cls().is_sub(&group));
        let mut all = self.collect(l)?;
        if !rest.unbound() { all.push(rest) }
        // (one clause at most fits a single exception)
        if !is_group(whole) { return Ok(all.into_iter().next().unwrap_or(Val::Unbound)) }
        // what was raised again unchanged goes back to its place in the group
        let facts = |v: &Val| match v { Val::Inst(i) => match &i.load { Load::Exc(d) => { let d = d.borrow(); let a = |v: &Option<Val>| v.as_ref().map_or(0, |v| v.address()); (d.tb.len(), a(&d.cause), a(&d.context)) } _ => (0, 0, 0) }, _ => (0, 0, 0) };
        let (mut new, mut leaves) = (vec![], std::collections::HashSet::new());
        let mut old = std::collections::HashSet::new();
        self.leaves_of(whole, &mut old)?;
        for x in all {
            if facts(&x) != facts(whole) { new.push(x); continue }
            let mut own = std::collections::HashSet::new();
            self.leaves_of(&x, &mut own)?;
            // (a new group can look the same, but it has other members)
            if own.is_subset(&old) { leaves.extend(own) } else { new.push(x) }
        }
        let old = if leaves.is_empty() { Val::None } else { self.project(whole, &leaves)? };
        if new.is_empty() { return Ok(if old.is_none() { Val::Unbound } else { old }) }
        if !old.is_none() { new.push(old) }
        if let [x] = &new[..] { return Ok(x.clone()) }
        let g = self.call(&Val::Class(group), &[Val::str(""), Val::list(new)], NO_KW)?;
        // (it is raised without a context)
        self.st.thrown = (g.address(), true);
        Ok(g)
    }
    /// The addresses of the single exceptions in `x`.
    fn leaves_of(&mut self, x: &Val, out: &mut std::collections::HashSet<usize>) -> R<()> {
        let group = crate::obj::builtin_class(s::BaseExceptionGroup);
        let mut todo = vec![x.clone()];
        while let Some(x) = todo.pop() {
            self.tick(1)?;
            if matches!(&x, Val::Inst(i) if i.cls().is_sub(&group)) { let xs = self.getattr(&x, s::exceptions)?; todo.extend(self.collect(&xs)?) } else { out.insert(x.address()); }
        }
        Ok(())
    }
    /// The part of a group with these leaves.
    fn project(&mut self, g: &Val, leaves: &std::collections::HashSet<usize>) -> R<Val> {
        let xs = self.getattr(g, s::exceptions)?;
        let mut keep = vec![];
        for x in self.collect(&xs)? {
            if leaves.contains(&x.address()) { keep.push(x) } else if matches!(&x, Val::Inst(i) if i.cls().is_sub(&crate::obj::builtin_class(s::BaseExceptionGroup))) {
                let p = self.nested(|vm| vm.project(&x, leaves))?;
                if !p.is_none() { keep.push(p) }
            }
        }
        crate::types::part_of(self, g, keep)
    }

    /// The object from `__prepare__` that this class body fills.
    #[inline]
    fn space(&self, f: &Frame) -> Option<Val> {
        if self.st.spaces.is_empty() { return None }
        let at = Rc::as_ptr(f.ns.as_ref()?) as usize;
        self.st.spaces.iter().rev().find(|x| x.0 == at).map(|x| x.1.clone())
    }
    fn name_error<T>(&mut self, n: Sym) -> R<T> {
        let name = self.nm(n).to_string();
        let e = self.exc(s::NameError, vec![Val::string(format!("name '{name}' is not defined"))]);
        if let Val::Inst(i) = &e { self.set_own(i, s::name, Val::string(name)) }
        Err(Box::new(Er::Exc(e)))
    }
    #[cold]
    fn unbound_local<T>(&mut self, co: &CodeRt, r: u16, n: Sym) -> R<T> {
        let _ = (co, r);
        let t = format!("cannot access local variable '{}' where it is not associated with a value", self.nm(n));
        self.err(s::UnboundLocalError, t)
    }
    #[cold]
    fn unbound_free<T>(&mut self, co: &CodeRt, r: u16) -> R<T> {
        let c = co.code();
        let n = c.locals.iter().find(|l| l.0 == r).map_or(s::underscore, |l| l.1);
        if r >= c.free_base && r < c.free_base + c.nfree {
            let t = free_text(self.nm(n));
            return self.err(s::NameError, t);
        }
        self.unbound_local(co, r, n)
    }

    /// A dict of the frame's local names.
    fn locals(&mut self, f: &Frame) -> Rc<DictObj> {
        let co = f.code.clone();
        if let (Some(ns), true) = (&f.ns, co.code().comp_locals.is_empty()) { return ns.clone() }
        // names of the comprehensions around this place, the inner ones last
        let at = f.pc.saturating_sub(1) as u32;
        let comp: Vec<(u16, Sym)> = co.code().comp_locals.iter().filter(|x| x.0 <= at && at < x.1).map(|x| (x.2, x.3)).collect();
        let mut t = Table::default();
        if co.idx == co.unit.main {
            let d = self.globals_dict(co.module);
            if comp.is_empty() { return d }
            t = d.d.borrow().clone();
        } else if let Some(ns) = &f.ns {
            if comp.is_empty() { return ns.clone() }
        }
        let mut ls = co.code().locals.clone();
        ls.sort_by_key(|l| l.0);
        for (r, n, _) in ls {
            let v = match &f.regs[r as usize] { Val::Cell(c) => c.v.borrow().clone(), v => v.clone() };
            if !v.unbound() { let k = self.name_str(n); t.push(k.hash(), Val::Str(k), v) }
        }
        for (r, n) in comp {
            let v = match &f.regs[r as usize] { Val::Cell(c) => c.v.borrow().clone(), v => v.clone() };
            if !v.unbound() { let k = self.nm(n).to_string(); t.set_str(&k, v) }
        }
        DictObj::new(t)
    }
    /// The module's globals as a dict that stays the same object.
    pub fn globals_dict(&mut self, m: u32) -> Rc<DictObj> {
        let d = self.st.mods[m as usize].dict.get_or_insert_with(|| DictObj::new(Table::default())).clone();
        d.names.set(true);
        let list: Vec<(Sym, Val)> = { let md = &self.st.mods[m as usize]; md.names.iter().copied().zip(md.g.iter().cloned()).collect() };
        let name = Val::string(self.st.mods[m as usize].name.clone());
        d.d.borrow_mut().set_str("__name__", name);
        for (n, v) in list {
            let k = self.name_str(n);
            if v.unbound() { d.d.borrow_mut().del_str(&k.s); } else { d.note(&v); d.d.borrow_mut().set_str(&k.s, v) }
        }
        d
    }

    // ------------------------------------------------------------------------------ dispatch loop

    /// Run a frame (and every frame it calls) until it returns or yields to native code.
    pub fn run(&mut self, first: Box<Frame>) -> R<Val> {
        let floor = self.st.frames.len();
        if self.st.depth >= self.st.limit { return self.recursion() }
        self.run_from(first, floor, None)
    }
    /// The same, down to `floor` frames, for a frame in the middle of something: `start` is what
    /// just happened there.
    pub fn run_from(&mut self, first: Box<Frame>, floor: usize, mut start: Option<R<Flow>>) -> R<Val> {
        self.st.depth += 1;
        let mut f = first;
        if self.st.prof.is_some() { self.profile_call(&f.code) }
        loop {
            let r = if let Some(r) = start.take() { r } else if let Some(e) = if f.gen.as_ref().is_some_and(|g| g.sub.get()) { None } else { f.throw.take() } { self.st.thrown = (e.address(), false); Err(Box::new(Er::Exc(e))) } else if !f.excs.is_empty() {
                // what runs for this frame can ask which exception it handles
                let e = f.excs.last().cloned();
                self.handling(e, |vm| if vm.st.looking > 0 { vm.step::<NOTE>(&mut f) } else { vm.step::<RUN>(&mut f) })
            } else if self.st.looking > 0 { self.step::<NOTE>(&mut f) } else { self.step::<RUN>(&mut f) };
            match r {
                Ok(Flow::Push(new)) => {
                    if self.st.depth >= self.st.limit {
                        let e = self.error(s::RecursionError, "maximum recursion depth exceeded");
                        if self.unwind(&mut f, e, floor)? { continue }
                    }
                    self.st.depth += 1;
                    let old = std::mem::replace(&mut f, new);
                    self.st.frames.push(old);
                    if self.st.prof.is_some() { self.profile_call(&f.code) }
                }
                Ok(Flow::Return(v)) => {
                    if self.st.prof.is_some() { self.profile_return() }
                    self.st.depth -= 1;
                    if let Some(g) = &f.gen { g.state.set(GenState::Done) }
                    match std::mem::replace(&mut f.ret, Ret::Entry) {
                        Ret::Entry => { self.recycle(f); return Ok(v) }
                        Ret::Reg(d) => { self.pop_frame(&mut f); self.put(&mut f, d, v) }
                        Ret::Init(d, inst) => {
                            self.pop_frame(&mut f);
                            if !v.is_none() {
                                let t = self.type_name(&v);
                                let e = self.error(s::TypeError, &format!("__init__() should return None, not '{t}'"));
                                self.unwind(&mut f, e, floor)?;
                                continue;
                            }
                            self.put(&mut f, d, inst);
                        }
                        Ret::For(_, t) => { self.pop_frame(&mut f); f.pc = t as usize }
                        Ret::Op => { self.pop_frame(&mut f); let e = f.excs.last().cloned(); if let Err(e) = self.handling(e, |vm| vm.op_answer(&mut f, v)) { self.unwind(&mut f, e, floor)?; continue } }
                    }
                    // the locals of the frame that left may have been the last references
                    if self.st.fin && has_final() { if let Err(e) = self.finalize() { self.unwind(&mut f, e, floor)?; } }
                }
                Ok(Flow::Yield(v)) => {
                    if self.st.prof.is_some() { self.profile_return() }
                    self.st.depth -= 1;
                    let ret = std::mem::replace(&mut f.ret, Ret::Entry);
                    let Some(g) = f.gen.take() else { return Ok(v) };
                    g.state.set(GenState::Suspended);
                    match ret {
                        Ret::For(d, _) => {
                            let Some(up) = self.st.frames.pop() else { return Ok(v) };
                            let old = std::mem::replace(&mut f, up);
                            *g.frame.borrow_mut() = Some(old);
                            self.put(&mut f, d, v);
                        }
                        _ => {
                            *g.frame.borrow_mut() = Some(f);
                            self.st.yielded = true;
                            return Ok(v);
                        }
                    }
                }
                Ok(Flow::Again) => {}
                Err(e) => { self.unwind(&mut f, e, floor)?; }
            }
        }
    }
    /// The method of the operator before `f.pc` answered `v`, in a frame that machine code began.
    /// (Globals the operator reads are in the scratch registers: see `jit::objs::hold`.)
    #[cold]
    fn op_answer(&mut self, f: &mut Frame, v: Val) -> R<()> {
        let op = f.code.ops()[f.pc - 1];
        let (a, b) = match op {
            Op::Add { a, b, .. } | Op::Sub { a, b, .. } | Op::Mul { a, b, .. } | Op::IAdd { a, b, .. } | Op::Bin { a, b, .. } | Op::IBin { a, b, .. } | Op::Cmp { a, b, .. } | Op::JCmp { a, b, .. } => (a, b),
            Op::WithExit { d, .. } => { self.put(f, d, Val::bool(false)); return Ok(()) }
            Op::GetAttr { d, .. } | Op::GetItem { d, .. } | Op::WithEnter { d, .. } => { if self.st.looking != 0 { f.code.note_result(f.pc - 1, &v) } self.put(f, d, v); return Ok(()) }
            _ => return Ok(()),
        };
        let mut free = f.code.code().nregs - crate::comp::SCRATCH;
        let mut operand = |r: u16| if r >= CONST && r < GLOBAL { f.code.consts[(r - CONST) as usize].clone() } else { let r = if r < CONST { r } else { free += 1; free - 1 }; f.regs[r as usize].clone() };
        let (x, y) = (operand(a), operand(b));
        let (rest, v) = (matches!(v, Val::NotImpl), v);
        let v = match op {
            Op::Cmp { op, .. } | Op::JCmp { op, .. } => {
                // (without `__ne__` it was `__eq__` that answered)
                let not = op == CmpOp::Ne && self.dunder(&x, s::__ne__).is_none();
                let v = if rest { self.compare_rest(if not { CmpOp::Eq } else { op }, &x, &y)? } else { v };
                if not { Val::bool(!self.truth(&v)?) } else { v }
            }
            _ if !rest => v,
            _ => {
                let (o, inplace) = match op { Op::Sub { .. } => (BinOp::Sub, false), Op::Mul { .. } => (BinOp::Mul, false), Op::Bin { op, .. } => (op, false), Op::IBin { op, .. } => (op, true), Op::IAdd { .. } => (BinOp::Add, true), _ => (BinOp::Add, false) };
                let own = inplace && self.dunder(&x, crate::ops::dunders(o).2).is_some();
                self.inst_binop_from(o, &x, &y, inplace, if own { 1 } else { 2 })?
            }
        };
        match op {
            Op::JCmp { want, t, .. } => if self.truth(&v)? == want { f.pc = t as usize },
            Op::Add { d, .. } | Op::Sub { d, .. } | Op::Mul { d, .. } | Op::IAdd { d, .. } | Op::Bin { d, .. } | Op::IBin { d, .. } | Op::Cmp { d, .. } => { if self.st.looking != 0 { f.code.note_result(f.pc - 1, &v) } self.put(f, d, v) }
            _ => {}
        }
        Ok(())
    }
    #[cold]
    fn profile_call(&mut self, co: &CodeRt) {
        let st = &mut self.st;
        // only the program's own functions: library code counts toward its caller
        if co.module != 0 && st.mods[co.module as usize].get(s::__file__).is_none() { return }
        let Some(p) = &mut st.prof else { return };
        let (c, names) = (co.code(), &st.names);
        p.enter((Arc::as_ptr(&co.unit) as usize, co.idx, co.module), st.depth, st.fuel, || (c.line.max(1), c.name_text(names)));
    }
    #[cold]
    fn profile_return(&mut self) {
        let (depth, fuel) = (self.st.depth, self.st.fuel);
        if let Some(p) = &mut self.st.prof { p.exit(depth, fuel) }
    }
    /// Leave `f`: its caller goes on.
    #[inline]
    fn pop_frame(&mut self, f: &mut Box<Frame>) {
        if let Some(up) = self.st.frames.pop() { let old = std::mem::replace(f, up); self.recycle(old) }
    }
    #[inline]
    pub fn put(&mut self, f: &mut Frame, d: u16, v: Val) {
        if d < CONST { f.regs[d as usize].put(v) } else { self.st.mods[f.code.module as usize].g[(d - GLOBAL) as usize] = v }
    }

    /// Find a handler for `e`, leaving frames until one has it (then `Ok`). Frames at `floor`
    /// and below belong to the native caller: `Err` gives the exception to it.
    /// Add a line to the traceback of `e`.
    fn untraced(&self, x: &Val) -> bool { matches!(x, Val::Inst(i) if matches!(&i.load, Load::Exc(d) if d.borrow().tb.is_empty())) }
    fn trace_note(&mut self, e: &Er, co: &CodeRt, name: String, (l, col): (u32, u32)) {
        let Er::Exc(Val::Inst(i)) = e else { return };
        let Load::Exc(d) = &i.load else { return };
        if co.module == 0 && co.unit.turn == self.st.turn { self.st.trace.push((l, col)) }
        let mut d = d.borrow_mut();
        if d.tb.len() < 2000 { d.tb.push((Rc::new(PStr::new(name)), l, if co.module == 0 && co.unit.turn != 0 { OLD_TEXT | co.unit.turn } else { co.module })) }
    }
    /// `e` leaves the generator expressions that run in this frame: to the reader they are frames
    /// of their own. Returns the position in the frame itself.
    #[cold]
    fn leave_inner(&mut self, co: &CodeRt, at: usize, mut pos: (u32, u32), e: &mut Box<Er>, fresh: bool) -> (u32, u32) {
        // (the instruction after the end takes the item: a name that has no value fails only there)
        let late = fresh && self.is_exc(e, s::NameError);
        let mut on: Vec<_> = co.code().inner.iter().filter(|x| x.start as usize <= at && (at < x.end as usize || late && at == x.end as usize)).collect();
        on.sort_by_key(|x| x.end - x.start);
        for x in on {
            self.trace_note(e, co, "<genexpr>".into(), if at == x.end as usize { x.elt } else { pos });
            pos = (x.line, x.col);
            if self.is_exc(e, s::StopIteration) { if let Er::Exc(v) = &**e { *e = self.not_stop("generator", "StopIteration", v.clone()) } }
        }
        pos
    }
    /// `e` was raised at instruction `at` of `co`: note that place. `f`: the frame that knows which
    /// exceptions are handled now.
    pub fn mark(&mut self, e: &mut Box<Er>, co: &Rc<CodeRt>, at: usize, f: &Frame) {
        let c = co.code();
        let Er::Exc(x) = &**e else { return };
        let mut fresh = false;
        if let Val::Inst(i) = x { if let Load::Exc(d) = &i.load {
            fresh = d.borrow().tb.is_empty();
            if fresh {
                if self.st.thrown.0 != x.address() { Self::first_context(x, self.handled(f)) } else if !self.st.thrown.1 { if let Some(c) = f.excs.last() { set_context_to(x, c) } }
            }
            // (it is an address: another exception can get it later)
            self.st.thrown.0 = 0;
            if fresh { self.st.trace.clear() }
        } }
        let pos = c.lines.get(at).copied().unwrap_or((0, 0));
        let pos = if c.inner.is_empty() { pos } else { self.leave_inner(co, at, pos, e, fresh) };
        // (a bare `raise` adds no entry)
        if !matches!(c.ops.get(at), Some(Op::RaiseBare | Op::Reraise { .. })) || matches!(&**e, Er::Exc(x) if self.untraced(x)) { self.trace_note(e, co, if co.idx == co.unit.main { "<module>".into() } else { c.name_text(&self.st.names) }, pos) }
    }
    #[cold]
    #[inline(never)]
    pub fn unwind(&mut self, f: &mut Box<Frame>, mut e: Box<Er>, floor: usize) -> R<bool> {
        loop {
            let co = f.code.clone();
            let c = co.code();
            let at = f.pc.saturating_sub(1);
            self.mark(&mut e, &co, at, f);
            if let Er::Exc(x) = &*e {
                let h = c.handlers.iter().filter(|h| (h.start as usize) <= at && at < h.end as usize).max_by_key(|h| h.depth);
                if let Some(h) = h {
                    f.excs.truncate(h.handling as usize);
                    f.regs[h.reg as usize] = x.clone();
                    f.pc = h.target as usize;
                    return Ok(true);
                }
            } else if co.module == 0 && co.unit.turn == self.st.turn && self.st.fatal_at.is_none() { self.st.fatal_at = c.lines.get(at).copied() }
            // leave this frame
            if self.st.prof.is_some() { self.profile_return() }
            self.st.depth -= 1;
            if let Some(g) = &f.gen {
                g.state.set(GenState::Done);
                let bad = if self.is_exc(&e, s::StopIteration) { Some("StopIteration") } else if g.kind == Bt::AsyncGen && self.is_exc(&e, s::StopAsyncIteration) { Some("StopAsyncIteration") } else { None };
                if let (Some(b), Er::Exc(x)) = (bad, &*e) {
                    let x = x.clone();
                    e = self.not_stop(gen_word(g.kind), b, x);
                }
            }
            let entry = matches!(f.ret, Ret::Entry);
            if entry || self.st.frames.len() <= floor { return Err(e) }
            self.pop_frame(f);
        }
    }

    /// `x`, an exception of the iterator protocol, left a generator.
    fn not_stop(&mut self, kind: &str, name: &str, x: Val) -> Box<Er> {
        let e = self.error(s::RuntimeError, &format!("{kind} raised {name}"));
        if let Er::Exc(Val::Inst(i)) = &*e { if let Load::Exc(d) = &i.load { let mut d = d.borrow_mut(); d.cause = Some(x.clone()); d.context = Some(x); d.suppress = true } }
        e
    }
    /// One more item for `sum`. Floats add with a compensation term, as CPython 3.12+ does.
    pub fn sum_item(&mut self, acc: &Val, v: &Val, lost: &mut f64) -> R<Val> {
        if let Val::Float(x) = acc {
            let x = x.get();
            match v {
                Val::Float(y) => { let y = y.get(); let t = x + y; *lost += if x.abs() >= y.abs() { (x - t) + y } else { (y - t) + x }; return Ok(Val::float(t)) }
                Val::Int(y) => return Ok(Val::float(x + *y as f64)),
                Val::Bool(y) => return Ok(Val::float(x + y.get() as i64 as f64)),
                _ => {}
            }
            if *lost != 0.0 && lost.is_finite() { let x = Val::float(x + *lost); *lost = 0.0; return self.binop(BinOp::Add, &x, v, false) }
        }
        self.binop(BinOp::Add, acc, v, false)
    }
    /// Execute instructions until control goes back to native code or something unusual happens
    /// (`run` handles that). Plain calls, returns and generator loops change `f` right here.
    /// `M`: `RUN`, `NOTE` (note types for the compiler) or `ONE` (a single instruction).
    fn step<const M: u8>(&mut self, f: &mut Box<Frame>) -> R<Flow> {
        // (which exception the frame handles is told once for each call of `step`)
        let handles = !f.excs.is_empty();
        let mut first = true;
        'frame: loop {
        if M != ONE && !std::mem::take(&mut first) && (handles || !f.excs.is_empty()) { return Ok(Flow::Again) }
        let co = &f.code.clone();
        let code: &Code = co.code();
        let ops: &[Op] = &code.ops;
        let consts: &[Val] = &co.consts;
        let module = co.module as usize;
        let mut pc = f.pc;
        macro_rules! bail { ($e:expr) => {{ f.pc = pc; return Err($e) }}; }
        macro_rules! tri { ($e:expr) => { match $e { Ok(v) => v, Err(e) => bail!(e) } }; }
        // operands: a register, a constant or a global
        macro_rules! get {
            ($x:expr) => {{
                let x = $x;
                if x < CONST { &f.regs[x as usize] } else if x < GLOBAL { &consts[(x - CONST) as usize] } else {
                    let m = &self.st.mods[module];
                    let i = (x - GLOBAL) as usize;
                    let v = &m.g[i];
                    if !v.unbound() { v } else {
                        let v = &m.b[i];
                        if v.unbound() { let n = m.names[i]; f.pc = pc; self.missing_global(module, n)?; f.pc = pc - 1; return Ok(Flow::Again) }
                        v
                    }
                }
            }};
        }
        macro_rules! set {
            ($d:expr, $v:expr) => {{ let d = $d; let v = $v; if M == NOTE { co.note_result(pc - 1, &v) } if d < CONST { f.regs[d as usize].put(v) } else { self.st.mods[module].g[(d - GLOBAL) as usize] = v } }};
        }
        macro_rules! arith {
            ($d:expr, $a:expr, $b:expr, $chk:ident, $op:tt, $bop:expr, $inp:expr) => {{
                let v = match (get!($a), get!($b)) {
                    (Val::Int(x), Val::Int(y)) => match x.$chk(*y) { Some(z) => Val::Int(z), None => { let (x, y) = (Val::Int(*x), Val::Int(*y)); tri!(self.binop($bop, &x, &y, $inp)) } },
                    (Val::Float(x), Val::Float(y)) => Val::float(x.get() $op y.get()),
                    (Val::Float(x), Val::Int(y)) => Val::float(x.get() $op *y as f64),
                    (Val::Int(x), Val::Float(y)) => Val::float(*x as f64 $op y.get()),
                    (x, y) => { let (x, y) = (x.clone(), y.clone()); f.pc = pc; tri!(self.binop($bop, &x, &y, $inp)) }
                };
                set!($d, v);
            }};
        }
        // go on in a new frame
        macro_rules! enter {
            ($fl:expr) => {
                match $fl {
                    Flow::Push(nf) if M != ONE && self.st.depth < self.st.limit && self.st.prof.is_none() => {
                        self.st.depth += 1;
                        let old = std::mem::replace(f, nf);
                        self.st.frames.push(old);
                        continue 'frame;
                    }
                    fl => return Ok(fl),
                }
            };
        }
        #[cfg(feature = "jit")]
        let mut done = false;
        loop {
            #[cfg(feature = "jit")]
            {
                if M == ONE { if done { f.pc = pc; return Ok(Flow::Again) } done = true }
                if M == NOTE {
                    if self.st.looking <= 1 { self.st.looking = 0; f.pc = pc; return Ok(Flow::Again) }
                    self.st.looking -= 1;
                    self.note_op(f, co, pc);
                }
            }
            let op = ops[pc];
            pc += 1;
            self.st.fuel -= 1;
            match op {
                Op::Final { from, to } => {
                    // temporaries of the statement hold no reference past it
                    for r in &mut f.regs[from as usize..to as usize] { if r.nests() { *r = Val::Unbound } }
                    if has_final() { f.pc = pc; tri!(self.finalize()) }
                }
                Op::Mov { d, a } => { let v = get!(a).clone(); set!(d, v) }
                Op::LoadK { d, k } => set!(d, consts[k as usize].clone()),
                Op::LoadDeref { d, c } => {
                    let Val::Cell(x) = &f.regs[c as usize] else { bail!(self.unbound_free::<()>(co, c).unwrap_err()) };
                    let v = x.v.borrow().clone();
                    if v.unbound() { bail!(self.unbound_free::<()>(co, c).unwrap_err()) }
                    set!(d, v);
                }
                Op::StoreDeref { c, a } => { let v = get!(a).clone(); if let Val::Cell(x) = &f.regs[c as usize] { x.set(v) } }
                Op::MakeCell { r } => { let v = std::mem::take(&mut f.regs[r as usize]); let c = CellObj::new(Val::Unbound); if !v.unbound() { c.set(v) } f.regs[r as usize] = Val::Cell(c) }
                Op::LoadName { d, n } => {
                    let k = self.name_str(n);
                    let v = if let Some(o) = self.space(f) { f.pc = pc; let r = self.getitem(&o, &Val::Str(k)); tri!(self.catch(r, s::KeyError)) } else { f.ns.as_ref().and_then(|ns| ns.d.borrow().find_str(k.hash(), &k.s).map(|i| ns.d.borrow().e[i].v.clone())) };
                    let v = match v { Some(v) => v, None => {
                        let i = self.st.mods[module].slot(n);
                        let m = &self.st.mods[module];
                        let v = if m.g[i].unbound() { m.b[i].clone() } else { m.g[i].clone() };
                        if v.unbound() { tri!(self.missing_global(module, n)); f.pc = pc - 1; return Ok(Flow::Again) }
                        v
                    } };
                    set!(d, v);
                }
                Op::StoreName { a, n } => { let v = get!(a).clone(); let k = self.name_str(n); if let Some(o) = self.space(f) { f.pc = pc; tri!(self.setitem(&o, &Val::Str(k), v)) } else if let Some(ns) = &f.ns { ns.note(&v); let mut t = ns.d.borrow_mut(); let h = k.hash(); match t.find_str(h, &k.s) { Some(i) => t.e[i].v = v, None => t.push(h, Val::Str(k), v) } } }
                Op::DelName { n } => { let k = self.name_str(n); let gone = f.ns.as_ref().and_then(|ns| ns.d.borrow_mut().del_str(&k.s)); if gone.is_none() { bail!(self.name_error::<()>(n).unwrap_err()) } }
                Op::Check { r, n } => if f.regs[r as usize].unbound() {
                    // (in a generator expression it is a variable of the function around that)
                    let at = pc as u32 - 1;
                    if code.inner.iter().any(|x| x.start <= at && at < x.end) { let t = free_text(self.nm(n)); bail!(self.err::<()>(s::NameError, t).unwrap_err()) }
                    bail!(self.unbound_local::<()>(co, r, n).unwrap_err())
                },
                Op::Unset { r } => if r < CONST { f.regs[r as usize] = Val::Unbound } else if r >= GLOBAL { self.st.mods[module].g[(r - GLOBAL) as usize] = Val::Unbound },
                Op::DelGlobal { g } => {
                    let i = (g - GLOBAL) as usize;
                    if self.st.mods[module].g[i].unbound() { let n = self.st.mods[module].names[i]; bail!(self.name_error::<()>(n).unwrap_err()) }
                    let old = std::mem::take(&mut self.st.mods[module].g[i]);
                    drop(old);
                }
                Op::DelDeref { c, n } => {
                    let gone = if let Val::Cell(x) = &f.regs[c as usize] { std::mem::take(&mut *x.v.borrow_mut()) } else { Val::Unbound };
                    if gone.unbound() && n != 0 { bail!(self.unbound_free::<()>(co, c).unwrap_err()) }
                }
                Op::Add { d, a, b } => arith!(d, a, b, checked_add, +, BinOp::Add, false),
                Op::Sub { d, a, b } => arith!(d, a, b, checked_sub, -, BinOp::Sub, false),
                Op::Mul { d, a, b } => arith!(d, a, b, checked_mul, *, BinOp::Mul, false),
                Op::IAdd { d, a, b } => {
                    // `a` may be a copy of `d` from before the right side ran; when `d` is still the same, let it go
                    let a = if a != d && a < CONST && get!(d).is(get!(a)) && !get!(a).unbound() { f.regs[a as usize] = Val::Unbound; d } else { a };
                    // `s += t` on a string nobody else holds grows it in place
                    if d == a && matches!(get!(a), Val::Str(_)) {
                        if let Val::Str(t) = get!(b).clone() {
                            let slot = if d < CONST { &mut f.regs[d as usize] } else { &mut self.st.mods[module].g[(d - GLOBAL) as usize] };
                            if let Val::Str(x) = slot { if let Some(x) = Rc::get_mut(x) {
                                let (n, m) = (x.s.len(), t.s.len());
                                let grow = n + m > x.s.capacity();
                                x.append(&t);
                                if n + m > LONG { f.pc = pc; tri!(self.longer(n, m)); if grow { tri!(sandbox::reserve(0).map_err(Box::<Er>::from)); tri!(self.toil(n)) } }
                                continue;
                            } }
                        }
                    }
                    arith!(d, a, b, checked_add, +, BinOp::Add, true)
                }
                Op::Bin { op, d, a, b } | Op::IBin { op, d, a, b } => {
                    let v = match (op, get!(a), get!(b)) {
                        (BinOp::Sub, Val::Int(x), Val::Int(y)) if x.checked_sub(*y).is_some() => Val::Int(x - y),
                        (BinOp::Mul, Val::Int(x), Val::Int(y)) if x.checked_mul(*y).is_some() => Val::Int(x * y),
                        (BinOp::Mul, Val::Float(x), Val::Float(y)) => Val::Float(Real::new(x.get() * y.get())),
                        (BinOp::Sub, Val::Float(x), Val::Float(y)) => Val::Float(Real::new(x.get() - y.get())),
                        (BinOp::Div, Val::Float(x), Val::Float(y)) if y.get() != 0.0 => Val::Float(Real::new(x.get() / y.get())),
                        (BinOp::Div, Val::Int(x), Val::Int(y)) if *y != 0 && x.unsigned_abs() < 1 << 53 && y.unsigned_abs() < 1 << 53 => Val::Float(Real::new(*x as f64 / *y as f64)),
                        (BinOp::FloorDiv, Val::Int(x), Val::Int(y)) if *y > 0 => Val::Int(x.div_euclid(*y)),
                        (BinOp::Mod, Val::Int(x), Val::Int(y)) if *y > 0 => Val::Int(x.rem_euclid(*y)),
                        (BinOp::And, Val::Int(x), Val::Int(y)) => Val::Int(x & y),
                        (BinOp::Or, Val::Int(x), Val::Int(y)) => Val::Int(x | y),
                        (BinOp::Xor, Val::Int(x), Val::Int(y)) => Val::Int(x ^ y),
                        (BinOp::Shr, Val::Int(x), Val::Int(y)) if *y >= 0 => Val::Int(x >> (*y).min(63)),
                        (op, x, y) => { let (x, y) = (x.clone(), y.clone()); f.pc = pc; tri!(self.binop(op, &x, &y, matches!(ops[pc - 1], Op::IBin { .. }))) }
                    };
                    set!(d, v);
                }
                Op::Cmp { op, d, a, b } => {
                    let v = match (get!(a), get!(b)) {
                        (Val::Int(x), Val::Int(y)) if (op as u8) < CmpOp::In as u8 => Val::Bool(Flag::new(int_cmp(op, *x, *y))),
                        (Val::Float(x), Val::Float(y)) if (op as u8) < CmpOp::Is as u8 => Val::bool(float_cmp(op, x.get(), y.get())),
                        (Val::Str(x), Val::Str(y)) if op == CmpOp::Eq && x.brief(y) => Val::bool(x.s == y.s),
                        (Val::Str(x), Val::Str(y)) if op == CmpOp::Ne && x.brief(y) => Val::bool(x.s != y.s),
                        (x, y) => { let (x, y) = (x.clone(), y.clone()); f.pc = pc; tri!(self.compare(op, &x, &y)) }
                    };
                    set!(d, v);
                }
                Op::JCmp { op, want, a, b, t } => {
                    let r = match (get!(a), get!(b)) {
                        (Val::Int(x), Val::Int(y)) if (op as u8) < CmpOp::In as u8 => int_cmp(op, *x, *y),
                        (Val::Float(x), Val::Float(y)) if (op as u8) < CmpOp::Is as u8 => float_cmp(op, x.get(), y.get()),
                        (Val::Str(x), Val::Str(y)) if op == CmpOp::Eq && x.brief(y) => x.s == y.s,
                        (Val::Str(x), Val::Str(y)) if op == CmpOp::Ne && x.brief(y) => x.s != y.s,
                        (Val::None, y) if op == CmpOp::Is => y.is_none(),
                        (x, Val::None) if op == CmpOp::Is => x.is_none(),
                        (x, Val::None) if op == CmpOp::IsNot => !x.is_none(),
                        (x, y) => { let (x, y) = (x.clone(), y.clone()); f.pc = pc; let v = tri!(self.compare(op, &x, &y)); tri!(self.truth(&v)) }
                    };
                    if r == want { pc = t as usize }
                }
                Op::Not { d, a } => {
                    let v = match get!(a) { Val::Bool(b) => !b.get(), Val::Int(n) => *n == 0, Val::None => true, v => { let v = v.clone(); f.pc = pc; !tri!(self.truth(&v)) } };
                    set!(d, Val::Bool(Flag::new(v)));
                }
                Op::Un { op, d, a } => {
                    let v = match (op, get!(a)) {
                        (UnOp::Neg, Val::Int(n)) if *n != i64::MIN => Val::Int(-n),
                        (UnOp::Neg, Val::Float(x)) => Val::float(-x.get()),
                        (op, v) => { let v = v.clone(); f.pc = pc; tri!(self.unary(op, &v)) }
                    };
                    set!(d, v);
                }
                Op::Jmp { t } => pc = t as usize,
                Op::Loop { t } => {
                    let span = pc as i32 - t as i32;
                    pc = t as usize;
                    if self.st.fuel < 0 { tri!(self.refill()) }
                    if cfg!(feature = "jit") && M != ONE {
                        let h = co.heat.get().saturating_add(span);
                        co.heat.set(h);
                        #[cfg(feature = "jit")]
                        if h > crate::jit::HOT {
                            f.pc = pc;
                            match self.hot_loop(f, pc)? {
                                crate::jit::Hot::On => if (M == NOTE) != (self.st.looking > 0) { return Ok(Flow::Again) },
                                crate::jit::Hot::Moved => { if (M == NOTE) != (self.st.looking > 0) { return Ok(Flow::Again) } continue 'frame }
                                crate::jit::Hot::Flow(fl) => enter!(fl),
                            }
                        }
                    }
                }
                Op::JT { a, t } => {
                    let v = match get!(a) { Val::Bool(b) => b.get(), Val::Int(n) => *n != 0, Val::None => false, v => { let v = v.clone(); f.pc = pc; tri!(self.truth(&v)) } };
                    if v { pc = t as usize }
                }
                Op::JF { a, t } => {
                    let v = match get!(a) { Val::Bool(b) => b.get(), Val::Int(n) => *n != 0, Val::None => false, v => { let v = v.clone(); f.pc = pc; tri!(self.truth(&v)) } };
                    if !v { pc = t as usize }
                }
                Op::GetAttr { d, a, n } => {
                    let o = get!(a);
                    // the attribute was at the hinted place last time
                    let hit = if let Val::Inst(i) = o {
                        let at = i.attrs.borrow();
                        if let Attrs::Vec(v) = &*at {
                            let h = co.hints[pc - 1].get() as usize;
                            match v.get(h) {
                                Some((k, x)) if *k == n => { let c = i.class.borrow(); if c.cache_ver.get() == self.st.class_ver && c.flags.get().desc >> (n & 63) & 1 == 0 { Some(x.clone()) } else { None } }
                                _ => { if let Some(p) = v.iter().position(|x| x.0 == n) { if p < 256 { co.hints[pc - 1].set(p as u8) } } None }
                            }
                        } else { None }
                    } else { None };
                    if let Some(x) = hit { set!(d, x); continue }
                    let o = o.clone();
                    f.pc = pc;
                    // a property with a Python getter: its frame runs here, without a native call
                    if let Val::Inst(i) = &o {
                        let c = i.cls();
                        let fl = self.flags(&c);
                        if fl.desc >> (n & 63) & 1 == 1 && !fl.getattribute && !fl.getattr {
                            if let Some(Val::Other(p)) = self.class_get(&c, n) { if let Other::Property { get: Val::Func(g), .. } = &p.o {
                                let gc = g.code.code();
                                if !(gc.is_gen || gc.is_async) {
                                    if self.st.fuel < 0 { tri!(self.refill()) }
                                    let mut nf = tri!(self.bind(g, Some(&o), &[], NO_KW));
                                    nf.ret = Ret::Reg(d);
                                    enter!(Flow::Push(nf));
                                }
                            } }
                        }
                    }
                    let v = tri!(self.getattr(&o, n));
                    set!(d, v);
                }
                Op::SetAttr { a, v, n } => {
                    let mut v = Some(get!(v).clone());
                    let mut old = None;
                    if let Val::Inst(i) = get!(a) {
                        if let Attrs::Vec(xs) = &mut *i.attrs.borrow_mut() {
                            let hint = &co.hints[pc - 1];
                            let at = match xs.get(hint.get() as usize) {
                                Some(x) if x.0 == n => Some(hint.get() as usize),
                                _ => { let p = xs.iter().position(|x| x.0 == n).filter(|p| *p < 256); if let Some(p) = p { hint.set(p as u8) } p }
                            };
                            let c = i.class.borrow();
                            let fl = c.flags.get();
                            if let (Some(p), true) = (at, c.cache_ver.get() == self.st.class_ver && fl.desc >> (n & 63) & 1 == 0 && !fl.setattr) {
                                if let Some(x) = v.take() { i.note(&x); old = Some(std::mem::replace(&mut xs[p].1, x)) }
                            }
                        }
                    }
                    drop(old);
                    if let Some(v) = v { let o = get!(a).clone(); f.pc = pc; tri!(self.setattr(&o, n, v)) }
                }
                Op::DelAttr { a, n } => { let o = get!(a).clone(); f.pc = pc; tri!(self.delattr(&o, n)) }
                Op::GetItem { d, a, i } => {
                    let v = match (get!(a), get!(i)) {
                        (Val::List(l), Val::Int(i)) => { let l = l.v.borrow(); let k = if *i < 0 { *i + l.len() as i64 } else { *i }; l.get(k as usize).cloned() }
                        (Val::Tuple(l), Val::Int(i)) => { let k = if *i < 0 { *i + l.len() as i64 } else { *i }; l.get(k as usize).cloned() }
                        (Val::Dict(t), Val::Str(k)) => { let t = t.d.borrow(); t.find_str(k.hash(), &k.s).map(|i| t.e[i].v.clone()) }
                        _ => None,
                    };
                    let v = match v { Some(v) => v, None => { let (x, y) = (get!(a).clone(), get!(i).clone()); f.pc = pc; tri!(self.getitem(&x, &y)) } };
                    set!(d, v);
                }
                Op::SetItem { a, i, v } => {
                    let v = get!(v).clone();
                    if let (Val::List(l), Val::Int(i)) = (get!(a), get!(i)) {
                        l.note(&v);
                        let mut b = l.v.borrow_mut();
                        let k = if *i < 0 { *i + b.len() as i64 } else { *i };
                        if let Some(x) = b.get_mut(k as usize) { let old = std::mem::replace(x, v); drop(b); drop(old); continue }
                        drop(b);
                    }
                    let (x, y) = (get!(a).clone(), get!(i).clone());
                    f.pc = pc;
                    tri!(self.setitem(&x, &y, v));
                }
                Op::DelItem { a, i } => { let (x, y) = (get!(a).clone(), get!(i).clone()); f.pc = pc; tri!(self.delitem(&x, &y)) }
                Op::MkSlice { d, s } => { let s = s as usize; let v = Val::Slice(Rc::new(SliceObj { a: std::mem::take(&mut f.regs[s]), b: std::mem::take(&mut f.regs[s + 1]), c: std::mem::take(&mut f.regs[s + 2]) })); set!(d, v) }
                Op::List { d, s, n } => { let v = take_n(&mut f.regs, s, n); set!(d, Val::list(v)) }
                Op::Tuple { d, s, n } => { let v = take_n(&mut f.regs, s, n); set!(d, Val::tuple(v)) }
                Op::Set { d, s, n } => {
                    let v = take_n(&mut f.regs, s, n);
                    f.pc = pc;
                    let o = SetObj::new(SetTable::default(), false);
                    for x in v { tri!(self.set_add(&o, x)); }
                    set!(d, Val::Set(o));
                }
                Op::SetCopy { d } => if let Val::Set(x) = get!(d) {
                    // the constant set is made twice before it is copied
                    let mut b = SetTable::default();
                    for (h, k) in x.t.borrow().iter() { b.push(*h, k.clone()) }
                    let t = SetTable::copy_of(&b);
                    let old = std::mem::replace(&mut *x.t.borrow_mut(), t);
                    drop(old)
                },
                Op::Dict { d, s, n } => {
                    let v = take_n(&mut f.regs, s, n * 2);
                    f.pc = pc;
                    let o = DictObj::new(Table::default());
                    let mut it = v.into_iter();
                    while let (Some(k), Some(v)) = (it.next(), it.next()) { tri!(self.dict_set(&o, k, v)) }
                    set!(d, Val::Dict(o));
                }
                Op::Eats { a, w, t } => if !crate::comp::is_eater(get!(a), w) { pc = t as usize },
                Op::Sum { s, a } => {
                    let s = s as usize;
                    let sum = match (&f.regs[s], get!(a)) { (Val::Int(x), Val::Int(y)) => x.checked_add(*y), (Val::Int(x), Val::Bool(y)) => x.checked_add(y.get() as i64), _ => None };
                    if let Some(z) = sum { f.regs[s] = Val::Int(z); continue }
                    let v = get!(a).clone();
                    let acc = std::mem::take(&mut f.regs[s]);
                    let mut lost = if let Val::Float(x) = &f.regs[s + 1] { x.get() } else { 0.0 };
                    f.pc = pc;
                    f.regs[s] = tri!(self.sum_item(&acc, &v, &mut lost));
                    f.regs[s + 1] = Val::float(lost);
                }
                Op::SumEnd { d, s } => {
                    let v = match (&f.regs[s as usize], &f.regs[s as usize + 1]) { (Val::Float(x), Val::Float(y)) if y.get() != 0.0 && y.get().is_finite() => Val::float(x.get() + y.get()), (x, _) => x.clone() };
                    set!(d, v);
                }
                Op::Best { s, a, max } => {
                    let v = get!(a).clone();
                    let better = match (&f.regs[s as usize], &v) {
                        (Val::Unbound, _) => true,
                        (Val::Int(x), Val::Int(y)) => if max { x < y } else { y < x },
                        (Val::Float(x), Val::Float(y)) => if max { x.get() < y.get() } else { y.get() < x.get() },
                        (x, y) => { let x = x.clone(); f.pc = pc; if max { let r = tri!(self.compare(CmpOp::Gt, y, &x)); tri!(self.truth(&r)) } else { tri!(self.lt(y, &x)) } }
                    };
                    if better { f.regs[s as usize].put(v) }
                }
                Op::BestEnd { d, s, b, max } => {
                    let v = match &f.regs[s as usize] { Val::Unbound => get!(b).clone(), v => v.clone() };
                    if v.unbound() { bail!(self.error(s::ValueError, if max { "max() iterable argument is empty" } else { "min() iterable argument is empty" })) }
                    set!(d, v);
                }
                Op::ListAppend { l, a } => { let v = get!(a).clone(); if let Val::List(l) = &f.regs[l as usize] { l.v.borrow_mut().push(v) } }
                Op::SetAdd { l, a } => { let v = get!(a).clone(); if let Val::Set(o) = f.regs[l as usize].clone() { f.pc = pc; tri!(self.set_add(&o, v)); } }
                Op::DictPut { d, k, v } => { let (k, v) = (get!(k).clone(), get!(v).clone()); if let Val::Dict(o) = f.regs[d as usize].clone() { f.pc = pc; tri!(self.dict_set(&o, k, v)) } }
                Op::ListExtend { l, a } => {
                    let v = get!(a).clone();
                    f.pc = pc;
                    let xs = match self.collect(&v) {
                        Ok(xs) => xs,
                        Err(e) if self.is_exc(&e, s::TypeError) && !self.is_iterable(&v) => { let t = self.type_name(&v); bail!(self.error(s::TypeError, &format!("Value after * must be an iterable, not {t}"))) }
                        Err(e) => bail!(e),
                    };
                    if let Val::List(l) = &f.regs[l as usize] { l.v.borrow_mut().extend(xs) }
                }
                Op::SetUpdate { l, a } => { let v = get!(a).clone(); if let Val::Set(o) = f.regs[l as usize].clone() { f.pc = pc; tri!(self.set_update(&o, &v)) } }
                Op::DictMerge { d, a, call } => {
                    let v = get!(a).clone();
                    if let Val::Dict(o) = f.regs[d as usize].clone() { f.pc = pc; tri!(self.merge_into(&o, &v, call)) }
                }
                Op::ListToTuple { d, a } => { let v = if let Val::List(l) = &f.regs[a as usize] { std::mem::take(&mut *l.v.borrow_mut()) } else { vec![] }; set!(d, Val::tuple(v)) }

                Op::Call { d, s, n } => {
                    f.pc = pc;
                    if self.st.fuel < 0 { tri!(self.refill()) }
                    #[cfg(feature = "jit")]
                    if M != ONE { if let Val::Func(func) = &f.regs[s as usize] {
                        let h = func.code.heat.get().saturating_add(12);
                        func.code.heat.set(h);
                        if h > crate::jit::HOT && func.code.code().simple && func.code.code().npos == n {
                            let func = func.clone();
                            match self.hot_call(f, d, s as usize + 1, n as usize, &func)? {
                                // (the same call again, in the other mode)
                                crate::jit::Hot::On => if (M == NOTE) != (self.st.looking > 0) { self.st.fuel += 1; f.pc = pc - 1; return Ok(Flow::Again) },
                                crate::jit::Hot::Moved => { if (M == NOTE) != (self.st.looking > 0) { return Ok(Flow::Again) } continue 'frame }
                                crate::jit::Hot::Flow(fl) => enter!(fl),
                            }
                        }
                    } }
                    if let Some(fl) = tri!(self.op_call(f, co, d, s, n as usize, 1, NO_KW)) { enter!(fl) }
                    if M == NOTE { co.note_result(pc - 1, get!(d)) }
                }
                Op::CallKw { d, s, n, kw } => {
                    f.pc = pc;
                    if self.st.fuel < 0 { tri!(self.refill()) }
                    let names = &code.kwnames[kw as usize];
                    let np = n as usize - names.len();
                    let base = s as usize + 1 + np;
                    let kws: Vec<(Sym, Val)> = names.iter().enumerate().map(|(i, k)| (*k, std::mem::take(&mut f.regs[base + i]))).collect();
                    for (i, k) in names.iter().enumerate() { if names[..i].contains(k) { bail!(self.error(s::SyntaxError, "keyword argument repeated")) } }
                    if let Some(fl) = tri!(self.op_call(f, co, d, s, np, 1, &kws)) { enter!(fl) }
                }
                Op::CallMethod { d, s, n, name } => {
                    f.pc = pc;
                    if self.st.fuel < 0 { tri!(self.refill()) }
                    let si = s as usize;
                    // a plain method of the class: call it with the receiver already in place
                    let mut me = None;
                    match &f.regs[si] {
                        Val::Inst(i) => {
                            let c = i.cls();
                            let own = match &*i.attrs.borrow() { Attrs::Vec(v) => v.iter().any(|x| x.0 == name), Attrs::Dict(_) => true };
                            if !own { me = self.class_get(&c, name).filter(|m| matches!(m, Val::Func(_)) && !c.flags.get().getattribute) }
                        }
                        Val::Other(o) => if let Other::Super { cls, me: m, ty } = &o.o {
                            if !matches!(m, Val::Class(_)) { if let Some(x @ Val::Func(_)) = self.super_get(ty, cls, name) { me = Some(x); let m = m.clone(); f.regs[si] = m } }
                        },
                        _ => {}
                    }
                    if let Some(Val::Func(func)) = me {
                        if let Some(fl) = tri!(self.push_func(f, d, si, n as usize + 1, &func, NO_KW)) { enter!(fl) }
                        continue;
                    }
                    let look = match &f.regs[si] { Val::Module(_) | Val::Class(_) => true, Val::Inst(i) => i.class.borrow().flags.get().getattribute, _ => false };
                    if look {
                        let o = f.regs[si].clone();
                        let c = tri!(self.getattr(&o, name));
                        f.regs[si] = c;
                        if let Some(fl) = tri!(self.op_call(f, co, d, s, n as usize, 1, NO_KW)) { enter!(fl) }
                        continue;
                    }
                    let o = std::mem::take(&mut f.regs[si]);
                    let a = &f.regs[si + 1..si + 1 + n as usize];
                    let v = tri!(self.call_method(&o, name, a, NO_KW));
                    drop(o);
                    set!(d, v);
                }
                Op::CallEx { d, f: fr, a, k } => {
                    f.pc = pc;
                    if self.st.fuel < 0 { tri!(self.refill()) }
                    let args = if let Val::List(l) = &f.regs[a as usize] { std::mem::take(&mut *l.v.borrow_mut()) } else { vec![] };
                    let mut kws = vec![];
                    if let Val::Dict(t) = std::mem::take(&mut f.regs[k as usize]) { for e in t.d.borrow().iter() { if let Some(n) = e.k.as_str() { kws.push((self.st.names.sym(&n.s), e.v.clone())) } } }
                    let callee = f.regs[fr as usize].clone();
                    if let Val::NFunc(i) = &callee { if *i < crate::builtins::FRAME_FUNCS as u64 { self.st.cur_locals = Some(self.locals(f)); self.st.cur_mod = co.module } }
                    let v = match &callee {
                        Val::Func(func) => {
                            let mut nf = tri!(self.bind(func, None, &args, &kws));
                            nf.ret = Ret::Reg(d);
                            let c = nf.code.code();
                            if !(c.is_gen || c.is_async) { enter!(Flow::Push(nf)) }
                            Self::make_gen(nf)
                        }
                        c => tri!(self.call(c, &args, &kws)),
                    };
                    set!(d, v);
                }
                Op::Ret { a } => {
                    let v = if a < CONST { std::mem::take(&mut f.regs[a as usize]) } else { get!(a).clone() }; 
                    f.pc = pc;
                    if self.st.prof.is_none() {
                        match f.ret {
                            Ret::Reg(d) => { self.st.depth -= 1; self.pop_frame(f); if M == NOTE { f.code.note_result(f.pc.wrapping_sub(1), &v) } self.put(f, d, v) }
                            Ret::For(_, t) => {
                                self.st.depth -= 1;
                                if let Some(g) = &f.gen { g.state.set(GenState::Done) }
                                self.pop_frame(f);
                                f.pc = t as usize;
                            }
                            _ => return Ok(Flow::Return(v)),
                        }
                        // the locals of the frame that left may have been the last references
                        if self.st.fin && has_final() { self.finalize()? }
                        continue 'frame;
                    }
                    return Ok(Flow::Return(v));
                }
                Op::Yield { a, .. } => {
                    let v = get!(a).clone();
                    f.pc = pc;
                    if self.st.fuel < 0 { tri!(self.refill()) }
                    if let Some(g) = &f.gen { g.sub.set(false); if g.kind == Bt::AsyncGen { self.st.agen_item = true } }
                    if let (Ret::For(d, _), true) = (&f.ret, self.st.prof.is_none()) {
                        let d = *d;
                        if let (Some(g), Some(up)) = (f.gen.take(), self.st.frames.pop()) {
                            self.st.depth -= 1;
                            g.state.set(GenState::Suspended);
                            let old = std::mem::replace(f, up);
                            *g.frame.borrow_mut() = Some(old);
                            self.put(f, d, v);
                            continue 'frame;
                        }
                    }
                    return Ok(Flow::Yield(v));
                }
                Op::YieldFrom { d, a } => {
                    let it = f.regs[a as usize].clone();
                    let sent = std::mem::take(&mut f.sent);
                    let throw = f.throw.take();
                    f.pc = pc;
                    if let Some(g) = &f.gen { g.sub.set(false) }
                    self.st.agen_item = false;
                    let thrown = throw.is_some();
                    let r = self.step_sub(&it, sent, throw);
                    // what was thrown in and comes out again: the exception that is handled here is its context
                    if let (true, Err(e), Some(c)) = (thrown, &r, f.excs.last()) { if let Er::Exc(x) = &**e { set_context_to(x, c) } }
                    match tri!(r) {
                        Some(v) => { f.pc = pc - 1; if let Some(g) = &f.gen { g.sub.set(true) } self.st.agen_item = false; return Ok(Flow::Yield(v)) }
                        None => { let v = std::mem::take(&mut self.st.retval); set!(d, v) }
                    }
                }
                Op::GetAwaitable { d, a } => {
                    let o = get!(a).clone();
                    f.pc = pc;
                    let v = match &o {
                        Val::Gen(g) if g.kind == Bt::Coroutine => o,
                        Val::Other(x) if matches!(x.o, Other::ANext(..)) => o,
                        _ if self.has_method(&o, s::__await__) => { let i = tri!(self.method(&o, s::__await__, &[])); tri!(self.iter(&i)) }
                        _ => { let t = self.type_name(&o); bail!(self.error(s::TypeError, &format!("object {t} can't be used in 'await' expression"))) }
                    };
                    set!(d, v);
                }
                Op::GetIter { d, a } => {
                    let v = match get!(a) {
                        Val::List(l) => Val::iter(It::List(l.clone(), 0)),
                        Val::Range(r) => Val::iter(It::Range(r.start, r.step, r.len())),
                        v => { let v = v.clone(); f.pc = pc; tri!(self.iter(&v)) }
                    };
                    set!(d, v);
                }
                Op::GetYieldFromIter { d, a } => { let o = get!(a).clone(); f.pc = pc; let v = match &o { Val::Gen(_) => o, _ => tri!(self.iter(&o)) }; set!(d, v) }
                Op::GetAiter { d, a } => {
                    let o = get!(a).clone();
                    f.pc = pc;
                    if !self.has_method(&o, s::__aiter__) { let t = self.type_name(&o); bail!(self.error(s::TypeError, &format!("'async for' requires an object with __aiter__ method, got {t}"))) }
                    let v = tri!(self.method(&o, s::__aiter__, &[]));
                    set!(d, v);
                }
                Op::GetAnext { d, a } => { let o = f.regs[a as usize].clone(); f.pc = pc; let v = tri!(self.method(&o, s::__anext__, &[])); set!(d, v) }
                Op::ForIter { d, it, t } => {
                    let v = match &f.regs[it as usize] {
                        Val::Iter(i) => {
                            let mut k = i.k.borrow_mut();
                            match &mut *k {
                                It::Range(cur, step, left) => {
                                    if *left <= 0 { drop(k); pc = t as usize; continue }
                                    let v = *cur;
                                    *left -= 1;
                                    *cur = cur.wrapping_add(*step);
                                    Some(Val::Int(v))
                                }
                                It::List(l, p) => { let v = l.v.borrow().get(*p).cloned(); match v { Some(v) => { *p += 1; Some(v) } None => { *k = It::Done; drop(k); pc = t as usize; continue } } }
                                _ => None,
                            }
                        }
                        // (at the depth limit `next` raises and leaves the generator as it was)
                        #[cfg(feature = "jit")]
                        Val::Gen(g) if g.code.gen_unit.get() != 0 && g.state.get() == GenState::Suspended && g.kind == Bt::Generator => {
                            let g = g.clone();
                            f.pc = pc;
                            match tri!(self.next(&Val::Gen(g))) { Some(v) => Some(v), None => { pc = t as usize; continue } }
                        }
                        Val::Gen(g) if g.kind == Bt::Generator && matches!(g.state.get(), GenState::New | GenState::Suspended) && self.st.depth < self.st.limit => {
                            let g = g.clone();
                            let fr = g.frame.borrow_mut().take();
                            if let Some(mut nf) = fr {
                                if g.sub.get() { nf.sent = Val::None } else if g.state.get() == GenState::Suspended { Self::put_sent(&mut nf, Val::None) }
                                g.state.set(GenState::Running);
                                nf.gen = Some(g);
                                nf.ret = Ret::For(d, t);
                                f.pc = pc;
                                if self.st.fuel < 0 { tri!(self.refill()) }
                                enter!(Flow::Push(nf));
                            }
                            None
                        }
                        _ => None,
                    };
                    let v = match v { Some(v) => v, None => { let i = f.regs[it as usize].clone(); f.pc = pc; match tri!(self.next(&i)) { Some(v) => v, None => { pc = t as usize; continue } } } };
                    set!(d, v);
                }
                Op::ForPair { a, b, it, t } => {
                    let p = match &f.regs[it as usize] { Val::Iter(i) => self.pair(i), _ => Pair::Slow };
                    match p {
                        Pair::Two(x, y) => { #[cfg(feature = "jit")] if M == NOTE { self.note_outs(co, pc - 1, &[x.tag(), y.tag()]) } set!(a, x); set!(b, y) }
                        Pair::End => { pc = t as usize; continue }
                        Pair::Slow => {
                            let i = f.regs[it as usize].clone();
                            f.pc = pc;
                            let Some(v) = tri!(self.next(&i)) else { pc = t as usize; continue };
                            let two = match &v {
                                Val::Tuple(t) if t.len() == 2 => Some((t[0].clone(), t[1].clone())),
                                Val::List(l) => match &l.v.borrow()[..] { [x, y] => Some((x.clone(), y.clone())), _ => None },
                                _ => None,
                            };
                            let (x, y) = match two { Some(p) => p, None => { let mut xs = tri!(self.unpack(&v, 2)).into_iter(); (xs.next().unwrap_or_default(), xs.next().unwrap_or_default()) } };
                            set!(a, x);
                            set!(b, y);
                        }
                    }
                }
                Op::Unpack { s, n, a } => {
                    let (s, n) = (s as usize, n as usize);
                    let v = get!(a).clone();
                    let fast = match &v {
                        Val::Tuple(t) if t.len() == n => { let t = t.clone(); for i in 0..n { f.regs[s + i] = t[i].clone() } true }
                        Val::List(l) if l.v.borrow().len() == n => { let l = l.clone(); let l = l.v.borrow(); for i in 0..n { f.regs[s + i] = l[i].clone() } true }
                        _ => false,
                    };
                    if !fast { f.pc = pc; let xs = tri!(self.unpack(&v, n)); for (i, x) in xs.into_iter().enumerate() { f.regs[s + i] = x } }
                    #[cfg(feature = "jit")]
                    if M == NOTE { let t: Vec<u8> = f.regs[s..s + n].iter().map(Val::tag).collect(); self.note_outs(co, pc - 1, &t) }
                }
                Op::UnpackEx { s, before, after, a } => {
                    let v = get!(a).clone();
                    f.pc = pc;
                    let mut xs = tri!(self.collect_unpack(&v));
                    let (s, b, a) = (s as usize, before as usize, after as usize);
                    if xs.len() < a + b { let m = format!("not enough values to unpack (expected at least {}, got {})", a + b, xs.len()); bail!(self.error(s::ValueError, &m)) }
                    let tail = xs.split_off(xs.len() - a);
                    let mid = xs.split_off(b);
                    for (i, x) in xs.into_iter().enumerate() { f.regs[s + i] = x }
                    f.regs[s + b] = Val::list(mid);
                    for (i, x) in tail.into_iter().enumerate() { f.regs[s + b + 1 + i] = x }
                }
                Op::MakeFunc { d, s, code: c } => {
                    let s = s as usize;
                    let defaults = match std::mem::take(&mut f.regs[s]) { Val::Tuple(t) => t.v.clone(), _ => vec![] };
                    let kwd = match std::mem::take(&mut f.regs[s + 1]) { Val::Dict(t) => Some(t), _ => None };
                    let closure = match std::mem::take(&mut f.regs[s + 2]) { Val::Tuple(t) => t.iter().filter_map(|c| if let Val::Cell(c) = c { Some(c.clone()) } else { None }).collect(), _ => vec![] };
                    let code = self.sibling(co, c as usize);
                    let v = Val::Func(FuncObj::new(code, defaults, kwd, closure));
                    set!(d, v);
                }
                Op::MakeClass { d, s, n } => {
                    let s = s as usize;
                    f.pc = pc;
                    let body = std::mem::take(&mut f.regs[s]);
                    let bases = if let Val::List(l) = std::mem::take(&mut f.regs[s + 1]) { std::mem::take(&mut *l.v.borrow_mut()) } else { vec![] };
                    let kw = std::mem::take(&mut f.regs[s + 2]);
                    let v = tri!(self.make_class(n, &body, bases, &kw));
                    set!(d, v);
                }
                Op::SetAnnot { a, n } => {
                    let v = get!(a).clone();
                    let k = self.name_str(n);
                    if let Some(ns) = &f.ns {
                        let cur = ns.d.borrow().get_str("__annotations__").cloned();
                        let t = match cur { Some(Val::Dict(t)) => t, _ => { let t = DictObj::new(Table::default()); ns.d.borrow_mut().set_str("__annotations__", Val::Dict(t.clone())); t } };
                        t.d.borrow_mut().set_str(&k.s, v);
                    }
                }
                Op::Raise { a, .. } => { let v = get!(a).clone(); f.pc = pc; let e = tri!(self.make_exc(&v)); self.set_context(&e, f); return Err(Box::new(Er::Exc(e))) }
                Op::RaiseFrom { a, c } => {
                    let (v, c) = (get!(a).clone(), get!(c).clone());
                    f.pc = pc;
                    let e = tri!(self.make_exc(&v));
                    let c = if c.is_none() { None } else { match self.make_exc(&c) { Ok(c) => Some(c), Err(_) => bail!(self.error(s::TypeError, "exception causes must derive from BaseException")) } };
                    self.set_context(&e, f);
                    if let Val::Inst(i) = &e { if let Load::Exc(d) = &i.load { if let Some(c) = &c { i.note(c) } let mut d = d.borrow_mut(); d.cause = c; d.suppress = true } }
                    return Err(Box::new(Er::Exc(e)));
                }
                Op::RaiseBare => {
                    f.pc = pc;
                    match self.handled(f) { Some(e) => return Err(Box::new(Er::Exc(e))), None => bail!(self.error(s::RuntimeError, "No active exception to reraise")) }
                }
                Op::Reraise { a } => { f.pc = pc; let e = f.regs[a as usize].clone(); return Err(Box::new(Er::Exc(e))) }
                Op::AssertFail { a } => { let v = get!(a).clone(); f.pc = pc; let args = if v.unbound() { vec![] } else { vec![v] }; let e = self.exc(s::AssertionError, args); return Err(Box::new(Er::Exc(e))) }
                Op::ExcMatch { d, e, t } => { let (e, t) = (get!(e).clone(), get!(t).clone()); f.pc = pc; let r = tri!(self.exc_match(&e, &t)); set!(d, Val::Bool(Flag::new(r))) }
                Op::ExcJoin { d, e, r, l } => {
                    let (e, r, l) = (get!(e).clone(), f.regs[r as usize].clone(), get!(l).clone());
                    f.pc = pc;
                    f.regs[d as usize] = tri!(self.exc_join(&e, r, &l));
                }
                Op::ExcStar { d, e, t } => {
                    let (x, t) = (f.regs[e as usize].clone(), get!(t).clone());
                    f.pc = pc;
                    let (m, rest) = if x.unbound() { (Val::None, Val::Unbound) } else { tri!(self.exc_star(&x, &t)) };
                    f.regs[e as usize] = rest;
                    set!(d, m);
                }
                Op::PushExc { a } => { let e = f.regs[a as usize].clone(); f.excs.push(e); f.pc = pc; return Ok(Flow::Again) }
                Op::PopExc => { f.excs.pop(); f.pc = pc; return Ok(Flow::Again) }
                Op::WithEnter { d, m } => {
                    let o = f.regs[m as usize].clone();
                    f.pc = pc;
                    for n in [s::__enter__, s::__exit__] {
                        if !self.has_method(&o, n) {
                            let t = self.type_name(&o);
                            let miss = if n == s::__exit__ { " (missed __exit__ method)" } else { "" };
                            bail!(self.error(s::TypeError, &format!("'{t}' object does not support the context manager protocol{miss}")))
                        }
                    }
                    let v = tri!(self.method(&o, s::__enter__, &[]));
                    set!(d, v);
                }
                Op::WithExit { d, m, e } => {
                    let o = f.regs[m as usize].clone();
                    let e = get!(e).clone();
                    f.pc = pc;
                    let args = self.exc_info(&e);
                    self.st.cur_exc.push(e.clone());
                    let r = self.method(&o, s::__exit__, &args);
                    self.st.cur_exc.pop();
                    let r = tri!(r);
                    let r = if e.is_none() { false } else { tri!(self.truth(&r)) };
                    set!(d, Val::Bool(Flag::new(r)));
                }
                Op::ExcInfo { s, e } => { let e = get!(e).clone(); let v = self.exc_info(&e); for (i, x) in v.into_iter().enumerate() { f.regs[s as usize + i] = x } }
                Op::Format { d, a, spec, conv } => {
                    let v = match (get!(a), get!(spec), conv) {
                        (Val::Str(x), Val::Str(p), 0) if p.s.is_empty() => Val::Str(x.clone()),
                        (Val::Int(n), Val::Str(p), 0) if p.s.is_empty() => { let mut b = String::with_capacity(20); push_int(&mut b, *n); Val::string(b) }
                        (v, p, _) => { let (v, p) = (v.clone(), p.clone()); f.pc = pc; tri!(self.format_conv(&v, &p, conv)) }
                    };
                    set!(d, v);
                }
                Op::Concat { d, s, n } => {
                    let r = &f.regs[s as usize..s as usize + n as usize];
                    let len: usize = r.iter().map(|x| if let Val::Str(x) = x { x.s.len() } else { 0 }).sum();
                    let mut b = String::with_capacity(len);
                    for x in r { if let Val::Str(x) = x { b.push_str(&x.s) } }
                    self.st.fuel -= len as i64 / 64;
                    set!(d, Val::string(b));
                }
                Op::Import { d, k, level, top } => {
                    f.pc = pc;
                    let name = match &consts[k as usize] { Val::Str(t) => t.s.clone(), _ => String::new() };
                    let v = tri!(self.import(&name, level as u32, top, co.module));
                    set!(d, v);
                }
                Op::ImportFrom { d, m, n } => { let o = f.regs[m as usize].clone(); f.pc = pc; let v = tri!(self.import_from(&o, n)); set!(d, v) }
                Op::ImportStar { m } => {
                    let o = f.regs[m as usize].clone();
                    f.pc = pc;
                    if let Val::Module(i) = o {
                        tri!(self.force_lazy(i as u32));
                        let all = self.st.mods[i as usize].get(s::__all__).cloned();
                        let list: Vec<(Sym, Val)> = match all {
                            Some(a) => { let xs = tri!(self.collect(&a)); let mut v = vec![]; for x in xs { if let Some(t) = x.as_str() { let n = self.sym(&t.s); let x = tri!(self.getattr(&o, n)); v.push((n, x)) } } v }
                            None => { let md = &self.st.mods[i as usize]; md.names.iter().copied().zip(md.g.iter().cloned()).filter(|(n, v)| !v.unbound() && !self.nm(*n).starts_with('_')).collect() }
                        };
                        for (n, v) in list { self.st.mods[module].set(n, v) }
                    }
                }
                Op::MatchSeq { d, a, min, exact } => {
                    let v = get!(a).clone();
                    f.pc = pc;
                    let ok = match v.base() { Val::List(_) | Val::Tuple(_) | Val::Range(_) => true, Val::Other(o) => matches!(o.o, Other::Deque(..)), _ => false };
                    let ok = ok && { let n = tri!(self.len(&v)); if exact { n == min as usize } else { n >= min as usize } };
                    set!(d, Val::Bool(Flag::new(ok)));
                }
                Op::MatchItem { d, a, i } => { let v = get!(a).clone(); f.pc = pc; let v = tri!(self.getitem(&v, &Val::Int(i as i64))); set!(d, v) }
                Op::MatchStar { d, a, before, after } => {
                    let v = get!(a).clone();
                    f.pc = pc;
                    let xs = tri!(self.collect(&v));
                    let v = xs[before as usize..xs.len() - after as usize].to_vec();
                    set!(d, Val::list(v));
                }
                Op::MatchMapping { d, a } => { let ok = matches!(get!(a).base(), Val::Dict(_)); set!(d, Val::Bool(Flag::new(ok))) }
                Op::MatchKey { d, a, k } => { let (o, k) = (get!(a).clone(), get!(k).clone()); f.pc = pc; let v = if let Val::Dict(t) = o.base() { tri!(self.dict_get(t, &k)) } else { None }; set!(d, v.unwrap_or_default()) }
                Op::MatchRest { d, a, s, n } => {
                    let o = get!(a).clone();
                    f.pc = pc;
                    let t = DictObj::new(if let Val::Dict(t) = o.base() { t.d.borrow().clone() } else { Table::default() });
                    for i in 0..n as usize { let k = f.regs[s as usize + i].clone(); tri!(self.dict_del(&t, &k)); }
                    set!(d, Val::Dict(t));
                }
                Op::MatchClass { d, a, c, n } => { let (o, c) = (get!(a).clone(), get!(c).clone()); f.pc = pc; let v = tri!(self.match_class(&o, &c, n as usize)); set!(d, v) }
                Op::MatchAttr { d, a, n } => { let o = get!(a).clone(); f.pc = pc; let r = self.getattr(&o, n); let v = tri!(self.catch(r, s::AttributeError)); set!(d, v.unwrap_or_default()) }
                Op::IsUnset { d, a } => { let v = f.regs[a as usize].unbound(); set!(d, Val::Bool(Flag::new(v))) }
                Op::TypeVar { d, n } => set!(d, Val::other(Other::TypeVar(n))),
                Op::SetResult { a } => { let v = get!(a).clone(); self.st.result = v }
                Op::LoadLocals { d } => { let v = self.locals(f); set!(d, Val::Dict(v)) }
            }
        }
        }
    }

    /// One instruction of `f`, for machine code.
    #[cfg(feature = "jit")]
    pub fn single(&mut self, f: &mut Box<Frame>) -> R<Flow> {
        let at = f.pc;
        loop {
            let r = self.step::<ONE>(f)?;
            // (again: it bound a global first)
            if matches!(r, Flow::Again) && f.pc == at { continue }
            return Ok(r);
        }
    }

    #[cold]
    /// Bind a global that has no value yet, or fail with NameError.
    fn missing_global(&mut self, m: usize, n: Sym) -> R<()> {
        if let Some(v) = crate::mods::provided(self, m as u32, n)? { self.st.mods[m].set(n, v); return Ok(()) }
        self.name_error(n)
    }

    /// `(type, value, traceback)` of an exception, or three Nones.
    pub fn exc_info(&mut self, e: &Val) -> [Val; 3] {
        match e { Val::Inst(i) => [Val::Class(i.cls()), e.clone(), Val::other(Other::Traceback(e.clone(), 0))], _ => [Val::None, Val::None, Val::None] }
    }

    /// A call instruction: callee in register `s`, `n` arguments from `s + off`.
    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn op_call(&mut self, f: &mut Frame, co: &Rc<CodeRt>, d: u16, sr: u16, n: usize, off: usize, kw: Kw) -> R<Option<Flow>> {
        let si = sr as usize;
        let a0 = si + off;
        let v = match &f.regs[si] {
            Val::Func(func) => { let func = func.clone(); return self.push_func(f, d, a0, n, &func, kw) }
            Val::NFunc(i) => {
                let i = *i;
                self.st.fuel -= 4;
                if i < crate::builtins::FRAME_FUNCS as u64 { self.st.cur_locals = Some(self.locals(f)); self.st.cur_mod = co.module; self.st.cur_exc.clear(); if let Some(e) = self.handled(f) { self.st.cur_exc.push(e) } }
                self.guard(|vm| (crate::builtins::FUNCS[i as usize].2)(vm, &f.regs[a0..a0 + n], kw))?
            }
            Val::Bound(b) if matches!(b.f, Val::Func(_)) => {
                let b = b.clone();
                let Val::Func(func) = &b.f else { return Ok(None) };
                f.regs[si] = b.me.clone();
                return self.push_func(f, d, si, n + 1, func, kw);
            }
            Val::Class(c) if !c.builtin && c.native == Bt::Object => {
                let c = c.clone();
                self.refresh(&c);
                let fl = c.flags.get();
                if !fl.new && fl.init && !fl.abstract_ && !self.meta_call(&c) {
                    if let Some(Val::Func(init)) = self.class_get(&c, s::__init__) {
                        let inst = Val::Inst(InstObj::new(c, Load::None));
                        f.regs[si] = inst.clone();
                        let mut fl = self.push_func(f, d, si, n + 1, &init, kw)?;
                        if let Some(Flow::Push(nf)) = &mut fl { nf.ret = Ret::Init(d, inst) }
                        return Ok(fl);
                    }
                }
                self.instantiate(&c, &f.regs[a0..a0 + n], kw)?
            }
            c => { let c = c.clone(); self.call(&c, &f.regs[a0..a0 + n], kw)? }
        };
        self.put(f, d, v);
        Ok(None)
    }

    /// Start a Python function with `n` arguments from register `a` on (they are moved out).
    #[inline]
    fn push_func(&mut self, f: &mut Frame, d: u16, a: usize, n: usize, func: &Rc<FuncObj>, kw: Kw) -> R<Option<Flow>> {
        let c = func.code.code();
        let np = c.npos as usize;
        let nf = if c.simple && kw.is_empty() && n == np {
            let mut nf = self.frame(func, Ret::Reg(d));
            nf.regs[..n].swap_with_slice(&mut f.regs[a..a + n]);
            nf
        } else { let mut nf = self.bind(func, None, &f.regs[a..a + n], kw)?; nf.ret = Ret::Reg(d); nf };
        if c.is_gen || c.is_async { let g = Self::make_gen(nf); self.put(f, d, g); return Ok(None) }
        Ok(Some(Flow::Push(nf)))
    }
}

impl Vm<'_> {
    /// `{**v}` into `o`; `call`: the keywords of a call.
    fn merge_into(&mut self, o: &Rc<DictObj>, v: &Val, call: bool) -> R<()> {
        if !call && (self.dict_copy(o, v)? || self.dict_merge(o, v)?) { return Ok(()) }
        if let Val::Dict(t) = v { if t.d.borrow().iter().next().is_none() { return Ok(()) } }
        // (an error of its own `__getattr__` goes on)
        if let Val::Inst(_) = v { self.getattr_opt(v, s::keys)?; }
        let Some(t) = self.mapping_items(v)? else {
            let t = self.type_name(v);
            return Err(self.error(s::TypeError, &if call { format!("argument after ** must be a mapping, not {t}") } else { format!("'{t}' object is not a mapping") }));
        };
        for (k, v) in t {
            if call {
                let Some(ks) = k.as_str() else { return Err(self.error(s::TypeError, "keywords must be strings")) };
                if o.d.borrow().get_str(&ks.s).is_some() { return Err(self.error(s::TypeError, &format!("got multiple values for keyword argument '{}'", ks.s))) }
            }
            self.dict_set(o, k, v)?;
        }
        Ok(())
    }
}

/// What became of an instruction that machine code asked for.
#[cfg(feature = "jit")]
pub enum Sure { /// Its result.
    Val(Val), Two(Val, Val), /// No result: go on.
    Next, /// Go to its target.
    Jump, /// It needs the frame: the interpreter does it.
    Frame }
#[cfg(feature = "jit")]
impl Vm<'_> {
    /// Do what `op` does, with its operands in `a` (they stay), as `step` does it.
    pub fn sure(&mut self, co: &Rc<CodeRt>, op: Op, a: &[Val]) -> R<Sure> {
        let v = match op {
            Op::Call { .. } | Op::CallMethod { .. } | Op::CallKw { .. } | Op::CallEx { .. } => return self.sure_call(co, op, a),
            Op::GetAttr { n, .. } => self.getattr(&a[0], n)?,
            Op::SetAttr { n, .. } => { self.sure_set(&a[0], n, &a[1])?; return Ok(Sure::Next) }
            Op::DelAttr { n, .. } => { self.delattr(&a[0], n)?; return Ok(Sure::Next) }
            Op::GetItem { .. } => {
                let v = match (&a[0], &a[1]) {
                    (Val::List(l), Val::Int(i)) => { let l = l.v.borrow(); let k = if *i < 0 { *i + l.len() as i64 } else { *i }; l.get(k as usize).cloned() }
                    (Val::Tuple(l), Val::Int(i)) => { let k = if *i < 0 { *i + l.len() as i64 } else { *i }; l.get(k as usize).cloned() }
                    (Val::Dict(t), Val::Str(k)) => { let t = t.d.borrow(); t.find_str(k.hash(), &k.s).map(|i| t.e[i].v.clone()) }
                    _ => None,
                };
                match v { Some(v) => v, None => self.getitem(&a[0], &a[1])? }
            }
            Op::SetItem { .. } => {
                if let (Val::List(l), Val::Int(i)) = (&a[0], &a[1]) {
                    l.note(&a[2]);
                    let mut b = l.v.borrow_mut();
                    let k = if *i < 0 { *i + b.len() as i64 } else { *i };
                    if let Some(x) = b.get_mut(k as usize) { let old = std::mem::replace(x, a[2].clone()); drop(b); drop(old); return Ok(Sure::Next) }
                }
                self.setitem(&a[0], &a[1], a[2].clone())?;
                return Ok(Sure::Next);
            }
            Op::DelItem { .. } => { self.delitem(&a[0], &a[1])?; return Ok(Sure::Next) }
            Op::Add { .. } => self.sure_sum(BinOp::Add, &a[0], &a[1], false)?,
            Op::Sub { .. } => self.sure_sum(BinOp::Sub, &a[0], &a[1], false)?,
            Op::Mul { .. } => self.sure_sum(BinOp::Mul, &a[0], &a[1], false)?,
            // (a long text grows in place there)
            Op::IAdd { .. } if matches!((&a[0], &a[1]), (Val::Str(x), Val::Str(_)) if x.s.len() > 1000) => return Ok(Sure::Frame),
            Op::IAdd { .. } => self.sure_sum(BinOp::Add, &a[0], &a[1], true)?,
            Op::Bin { op, .. } => self.sure_sum(op, &a[0], &a[1], false)?,
            Op::IBin { op, .. } => self.sure_sum(op, &a[0], &a[1], true)?,
            Op::Un { op, .. } => match (op, &a[0]) {
                (UnOp::Neg, Val::Int(n)) if *n != i64::MIN => Val::Int(-n),
                (UnOp::Neg, Val::Float(x)) => Val::float(-x.get()),
                (op, v) => self.unary(op, v)?,
            },
            Op::Cmp { op, .. } => match (&a[0], &a[1]) {
                (Val::Int(x), Val::Int(y)) if (op as u8) < CmpOp::In as u8 => Val::bool(int_cmp(op, *x, *y)),
                (Val::Float(x), Val::Float(y)) if (op as u8) < CmpOp::Is as u8 => Val::bool(float_cmp(op, x.get(), y.get())),
                (Val::Str(x), Val::Str(y)) if op == CmpOp::Eq && x.brief(y) => Val::bool(x.s == y.s),
                (Val::Str(x), Val::Str(y)) if op == CmpOp::Ne && x.brief(y) => Val::bool(x.s != y.s),
                (x, y) => self.compare(op, x, y)?,
            },
            Op::JCmp { op, want, .. } => {
                let r = match (&a[0], &a[1]) {
                    (Val::Int(x), Val::Int(y)) if (op as u8) < CmpOp::In as u8 => int_cmp(op, *x, *y),
                    (Val::Float(x), Val::Float(y)) if (op as u8) < CmpOp::Is as u8 => float_cmp(op, x.get(), y.get()),
                    (Val::Str(x), Val::Str(y)) if op == CmpOp::Eq && x.brief(y) => x.s == y.s,
                    (Val::Str(x), Val::Str(y)) if op == CmpOp::Ne && x.brief(y) => x.s != y.s,
                    (x, y) => { let v = self.compare(op, x, y)?; self.truth(&v)? }
                };
                return Ok(if r == want { Sure::Jump } else { Sure::Next });
            }
            Op::JT { .. } | Op::JF { .. } => { let r = self.truth(&a[0])?; return Ok(if r == matches!(op, Op::JT { .. }) { Sure::Jump } else { Sure::Next }) }
            Op::Not { .. } => Val::bool(!self.truth(&a[0])?),
            Op::SetAdd { .. } => { if let Val::Set(o) = &a[0] { self.set_add(o, a[1].clone())?; } return Ok(Sure::Next) }
            Op::DictPut { .. } => { if let Val::Dict(o) = &a[0] { self.dict_set(o, a[1].clone(), a[2].clone())? } return Ok(Sure::Next) }
            Op::DictMerge { call, .. } => { if let Val::Dict(o) = &a[0] { self.merge_into(o, &a[1], call)? } return Ok(Sure::Next) }
            Op::ListExtend { .. } => {
                let xs = match self.collect(&a[1]) {
                    Ok(xs) => xs,
                    Err(e) if self.is_exc(&e, s::TypeError) && !self.is_iterable(&a[1]) => { let t = self.type_name(&a[1]); return Err(self.error(s::TypeError, &format!("Value after * must be an iterable, not {t}"))) }
                    Err(e) => return Err(e),
                };
                if let Val::List(l) = &a[0] { l.v.borrow_mut().extend(xs) }
                return Ok(Sure::Next);
            }
            Op::GetIter { .. } => match &a[0] {
                Val::List(l) => Val::iter(It::List(l.clone(), 0)),
                Val::Range(r) => Val::iter(It::Range(r.start, r.step, r.len())),
                v => self.iter(v)?,
            },
            Op::Format { conv, .. } => match (&a[0], &a[1], conv) {
                (Val::Str(x), Val::Str(p), 0) if p.s.is_empty() => Val::Str(x.clone()),
                (Val::Int(n), Val::Str(p), 0) if p.s.is_empty() => { let mut b = String::with_capacity(20); push_int(&mut b, *n); Val::string(b) }
                (v, p, _) => self.format_conv(v, p, conv)?,
            },
            Op::ForIter { .. } => match self.next(&a[0])? { Some(v) => v, None => return Ok(Sure::Jump) },
            Op::ForPair { .. } => {
                let p = match &a[0] { Val::Iter(i) => self.pair(i), _ => Pair::Slow };
                match p {
                    Pair::Two(x, y) => return Ok(Sure::Two(x, y)),
                    Pair::End => return Ok(Sure::Jump),
                    Pair::Slow => { let Some(v) = self.next(&a[0])? else { return Ok(Sure::Jump) }; return self.sure_two(&v) }
                }
            }
            Op::Unpack { n: 2, .. } => return self.sure_two(&a[0]),
            _ => return Ok(Sure::Frame),
        };
        Ok(Sure::Val(v))
    }
    fn sure_two(&mut self, v: &Val) -> R<Sure> {
        let two = match v {
            Val::Tuple(t) if t.len() == 2 => Some((t[0].clone(), t[1].clone())),
            Val::List(l) => match &l.v.borrow()[..] { [x, y] => Some((x.clone(), y.clone())), _ => None },
            _ => None,
        };
        let (x, y) = match two { Some(p) => p, None => { let mut xs = self.unpack(v, 2)?.into_iter(); (xs.next().unwrap_or_default(), xs.next().unwrap_or_default()) } };
        Ok(Sure::Two(x, y))
    }
    fn sure_set(&mut self, o: &Val, n: Sym, v: &Val) -> R<()> {
        if let Val::Inst(i) = o {
            let c = i.cls();
            let fl = c.flags.get();
            if c.cache_ver.get() == self.st.class_ver && fl.desc >> (n & 63) & 1 == 0 && !fl.setattr {
                let mut old = None;
                if let Attrs::Vec(xs) = &mut *i.attrs.borrow_mut() { if let Some(x) = xs.iter_mut().find(|x| x.0 == n) { i.note(v); old = Some(std::mem::replace(&mut x.1, v.clone())) } }
                if old.is_some() { return Ok(()) }
            }
        }
        self.setattr(o, n, v.clone())
    }
    /// An operator on two values, as `step` does it.
    fn sure_sum(&mut self, op: BinOp, x: &Val, y: &Val, inplace: bool) -> R<Val> {
        Ok(match (op, x, y) {
            (BinOp::Add, Val::Int(a), Val::Int(b)) if a.checked_add(*b).is_some() => Val::Int(a + b),
            (BinOp::Sub, Val::Int(a), Val::Int(b)) if a.checked_sub(*b).is_some() => Val::Int(a - b),
            (BinOp::Mul, Val::Int(a), Val::Int(b)) if a.checked_mul(*b).is_some() => Val::Int(a * b),
            (BinOp::Add | BinOp::Sub | BinOp::Mul, Val::Float(_) | Val::Int(_), Val::Float(_)) | (BinOp::Add | BinOp::Sub | BinOp::Mul, Val::Float(_), Val::Int(_)) => {
                let f = |v: &Val| match v { Val::Float(x) => x.get(), Val::Int(n) => *n as f64, _ => 0.0 };
                let (a, b) = (f(x), f(y));
                Val::float(match op { BinOp::Add => a + b, BinOp::Sub => a - b, _ => a * b })
            }
            (BinOp::Div, Val::Float(x), Val::Float(y)) if y.get() != 0.0 => Val::float(x.get() / y.get()),
            (BinOp::Div, Val::Int(x), Val::Int(y)) if *y != 0 && x.unsigned_abs() < 1 << 53 && y.unsigned_abs() < 1 << 53 => Val::float(*x as f64 / *y as f64),
            (BinOp::FloorDiv, Val::Int(x), Val::Int(y)) if *y > 0 => Val::Int(x.div_euclid(*y)),
            (BinOp::Mod, Val::Int(x), Val::Int(y)) if *y > 0 => Val::Int(x.rem_euclid(*y)),
            (BinOp::And, Val::Int(x), Val::Int(y)) => Val::Int(x & y),
            (BinOp::Or, Val::Int(x), Val::Int(y)) => Val::Int(x | y),
            (BinOp::Xor, Val::Int(x), Val::Int(y)) => Val::Int(x ^ y),
            (BinOp::Shr, Val::Int(x), Val::Int(y)) if *y >= 0 => Val::Int(x >> (*y).min(63)),
            _ => self.binop(op, x, y, inplace)?,
        })
    }
    fn sure_call(&mut self, co: &Rc<CodeRt>, op: Op, a: &[Val]) -> R<Sure> {
        if self.st.fuel < 0 { self.refill()? }
        match op {
            Op::Call { .. } => self.call_here(&a[0], None, &a[1..], NO_KW),
            Op::CallKw { kw, .. } => {
                let names = &co.code().kwnames[kw as usize];
                let np = a.len() - 1 - names.len();
                for (i, k) in names.iter().enumerate() { if names[..i].contains(k) { return Err(self.error(s::SyntaxError, "keyword argument repeated")) } }
                let kws: Vec<(Sym, Val)> = names.iter().copied().zip(a[1 + np..].iter().cloned()).collect();
                self.call_here(&a[0], None, &a[1..1 + np], &kws)
            }
            Op::CallMethod { name, .. } => {
                let mut look = false;
                match &a[0] {
                    Val::Inst(i) => {
                        let c = i.cls();
                        let own = match &*i.attrs.borrow() { Attrs::Vec(v) => v.iter().any(|x| x.0 == name), Attrs::Dict(_) => true };
                        if !own { if let Some(m) = self.class_get(&c, name).filter(|m| matches!(m, Val::Func(_)) && !c.flags.get().getattribute) { return self.call_here(&m, Some(&a[0]), &a[1..], NO_KW) } }
                        look = c.flags.get().getattribute;
                    }
                    Val::Other(o) => if let Other::Super { cls, me, ty } = &o.o {
                        if !matches!(me, Val::Class(_)) { if let Some(x @ Val::Func(_)) = self.super_get(ty, cls, name) { return self.call_here(&x, Some(me), &a[1..], NO_KW) } }
                    },
                    Val::Module(_) | Val::Class(_) => look = true,
                    _ => {}
                }
                if look { let c = self.getattr(&a[0], name)?; return self.call_here(&c, None, &a[1..], NO_KW) }
                if self.names_callers() { return Ok(Sure::Frame) }
                Ok(Sure::Val(self.call_method(&a[0], name, &a[1..], NO_KW)?))
            }
            _ => {
                if matches!(&a[0], Val::NFunc(i) if *i < crate::builtins::FRAME_FUNCS as u64) || self.names_callers() { return Ok(Sure::Frame) }
                let args = if let Val::List(l) = &a[1] { std::mem::take(&mut *l.v.borrow_mut()) } else { vec![] };
                let mut kws = vec![];
                if let Val::Dict(t) = &a[2] { for e in t.d.borrow().iter() { if let Some(n) = e.k.as_str() { kws.push((self.st.names.sym(&n.s), e.v.clone())) } } }
                let v = self.call(&a[0], &args, &kws)?;
                drop(args);
                if self.st.fin && has_final() { self.finalize()? }
                Ok(Sure::Val(v))
            }
        }
    }
    /// Call `f` (on `me`) as `op_call` does it, but run Python code to its end.
    fn call_here(&mut self, f: &Val, me: Option<&Val>, args: &[Val], kw: Kw) -> R<Sure> {
        if let Val::NFunc(i) = f {
            if *i < crate::builtins::FRAME_FUNCS as u64 { return Ok(Sure::Frame) }
            self.st.fuel -= 4;
            return Ok(Sure::Val(self.guard(|vm| (crate::builtins::FUNCS[*i as usize].2)(vm, args, kw))?));
        }
        // (a module that asks for the line of its caller)
        if self.names_callers() { return Ok(Sure::Frame) }
        let v = match f {
            Val::Func(func) => self.call_func(func, me, args, kw)?,
            Val::Bound(b) if matches!(b.f, Val::Func(_)) => { let Val::Func(func) = &b.f else { return Ok(Sure::Frame) }; self.call_func(func, Some(&b.me), args, kw)? }
            Val::Class(c) if !c.builtin && c.native == Bt::Object => {
                self.refresh(c);
                let fl = c.flags.get();
                let init = if !fl.new && fl.init && !fl.abstract_ && !self.meta_call(c) { self.class_get(c, s::__init__) } else { None };
                if let Some(Val::Func(init)) = init {
                    let inst = Val::Inst(InstObj::new(c.clone(), Load::None));
                    let r = self.call_func(&init, Some(&inst), args, kw)?;
                    if !r.is_none() { let t = self.type_name(&r); return Err(self.error(s::TypeError, &format!("__init__() should return None, not '{t}'"))) }
                    inst
                } else { self.instantiate(c, args, kw)? }
            }
            _ => self.call(f, args, kw)?,
        };
        if self.st.fin && has_final() { self.finalize()? }
        Ok(Sure::Val(v))
    }
    fn call_func(&mut self, func: &Rc<FuncObj>, me: Option<&Val>, args: &[Val], kw: Kw) -> R<Val> {
        if kw.is_empty() { if let Some(r) = self.hot_native(func, me, args) { return r } }
        let f = self.bind(func, me, args, kw)?;
        self.start(f, Some(func))
    }
    /// `x += y` for a text that nobody else holds grows it in place. The sum, and what happened.
    pub fn grow_text(&mut self, mut x: Val, y: &Val) -> (Val, R<()>) {
        if let (Val::Str(a), Val::Str(b)) = (&mut x, y) {
            if !Rc::ptr_eq(a, b) { if let Some(a) = Rc::get_mut(a) {
                let (n, m) = (a.s.len(), b.s.len());
                let grow = n + m > a.s.capacity();
                a.append(b);
                if n + m > LONG { if let Err(e) = self.longer(n, m).and_then(|()| if grow { sandbox::reserve(0).map_err(Box::<Er>::from)?; self.toil(n) } else { Ok(()) }) { return (x, Err(e)) } }
                return (x, Ok(()));
            } }
        }
        match self.binop(BinOp::Add, &x, y, true) { Ok(v) => (v, Ok(())), Err(e) => (x, Err(e)) }
    }
}

fn free_text(n: &str) -> String { format!("cannot access free variable '{n}' where it is not associated with a value in enclosing scope") }
/// `c` is handled while `e` is raised: `e` gets it as its context, also in place of an older one.
fn set_context_to(e: &Val, c: &Val) {
    if c.is(e) { return }
    let Val::Inst(i) = e else { return };
    let Load::Exc(d) = &i.load else { return };
    if d.borrow().context.as_ref().is_some_and(|x| x.is(c)) { return }
    // no ring: where the contexts of `c` lead back to `e`, they end. (`slow` finds a ring that
    // was there before.)
    let next = |v: &Val| match v { Val::Inst(i) => match &i.load { Load::Exc(d) => d.borrow().context.clone(), _ => None }, _ => None };
    let (mut at, mut slow, mut odd) = (c.clone(), c.clone(), false);
    while let Some(n) = next(&at) {
        if n.is(e) { if let Val::Inst(i) = &at { if let Load::Exc(d) = &i.load { let old = d.borrow_mut().context.take(); drop(old) } } break }
        at = n;
        if odd { match next(&slow) { Some(s) => slow = s, None => break } if slow.is(&at) { break } }
        odd = !odd;
    }
    let old = d.borrow_mut().context.replace(c.clone());
    drop(old);
    i.note(c);
}
pub fn gen_word(k: Bt) -> &'static str { match k { Bt::Coroutine => "coroutine", Bt::AsyncGen => "async generator", _ => "generator" } }
pub fn push_int(b: &mut String, n: i64) { use std::fmt::Write; let _ = write!(b, "{n}"); }
#[inline]
fn take_n(r: &mut [Val], s: u16, n: u32) -> Vec<Val> { r[s as usize..s as usize + n as usize].iter_mut().map(std::mem::take).collect() }
#[inline]
pub fn int_cmp(op: CmpOp, a: i64, b: i64) -> bool {
    match op { CmpOp::Lt => a < b, CmpOp::Le => a <= b, CmpOp::Gt => a > b, CmpOp::Ge => a >= b, CmpOp::Eq | CmpOp::Is => a == b, _ => a != b }
}
#[inline]
pub fn float_cmp(op: CmpOp, a: f64, b: f64) -> bool {
    match op { CmpOp::Lt => a < b, CmpOp::Le => a <= b, CmpOp::Gt => a > b, CmpOp::Ge => a >= b, CmpOp::Eq => a == b, _ => a != b }
}
impl Code {
    pub fn name_text(&self, n: &Interner) -> String { n.name(self.name).to_string() }
}
