//! Machine code for hot loops and functions.
//!
//! The interpreter counts work in each code object. Hot code runs for a moment in a mode that
//! notes the types it meets; then one loop or one function is compiled for exactly these types
//! (`gen`). Machine code never decides anything about Python on its own: whatever it did not see
//! before, it leaves to the interpreter, at the same instruction and with the same values.
//! Results, errors, tracebacks and the fuel count do not depend on what was compiled.
mod flow;
mod gen;

use crate::comp::{Op, CONST, GLOBAL};
use crate::sym::Sym;
use crate::val::*;
use crate::vm::{Er, Flow, Module, Vm, R};
use gen::{Bail, Gen, Plan, Rs, DEAD, T};
use ptl_pyjit::{off, types, Ctx, Engine, FuncId, FunctionBuilder, FunctionBuilderContext, Host as Back, InstBuilder, Rec};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Variant numbers of `Val`, and marks beyond them.
pub mod tag {
    pub const UNB: u8 = 0;
    pub const NONE: u8 = 1;
    pub const BOOL: u8 = 4;
    pub const INT: u8 = 5;
    pub const FLOAT: u8 = 6;
    pub const NFUNC: u8 = 7;
    /// The first counted value.
    pub const STR: u8 = 10;
    pub const BIG: u8 = 11;
    pub const BYTES: u8 = 12;
    pub const LIST: u8 = 13;
    pub const TUPLE: u8 = 14;
    pub const RANGE: u8 = 17;
    pub const FUNC: u8 = 19;
    pub const CLASS: u8 = 21;
    pub const ITER: u8 = 23;
    /// More than one type was seen (or none).
    pub const POLY: u8 = 100;
    /// A value that is not an object now.
    pub const VIRT: u8 = 101;
    /// Results of machine code: an activation left; the types at the entry were others.
    pub const EXIT: u8 = 200;
    pub const REFUSED: u8 = 201;
}
const W: u64 = 1 << 63;
pub const W_REFILL: u64 = W | 1 << 62;
pub const W_MAT: u64 = W;

/// A value the compiler knows, not only its type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Known { No, /// A plain function of the same program: its code.
    Code(u32), Native(u64), Class(Sym) }
impl Known { pub fn tag(self) -> u8 { match self { Known::No => tag::POLY, Known::Code(_) => tag::FUNC, Known::Native(_) => tag::NFUNC, Known::Class(_) => tag::CLASS } } }

/// Where things are inside the objects machine code reads, in bytes.
#[derive(Clone, Copy)]
pub struct At { pub rc: i32, pub vec_ptr: i32, pub vec_len: i32, pub vec_cap: i32, pub list: i32, pub list_flag: i32, pub tuple: i32, pub text: i32, pub func_code: i32, pub iter: i32, /// Fuel of `min(a, b)` besides its instruction.
    pub extreme: i64 }
impl At {
    fn find() -> Option<At> {
        use std::mem::offset_of;
        let (v, b) = (ptl_pyjit::probe_vec::<Val>()?, ptl_pyjit::probe_vec::<u8>()?);
        if (v.ptr, v.len, v.cap) != (b.ptr, b.len, b.cap) { return None }
        let Val::List(l) = Val::list(vec![]) else { return None };
        let cell = (l.v.as_ptr() as usize - (&raw const l.v) as usize) as i32;
        let list = offset_of!(ListObj, v) as i32;
        let i = Val::iter(It::Range(1, 2, 3));
        let Val::Iter(it) = &i else { return None };
        let state = (it.k.as_ptr() as usize - (&raw const it.k) as usize) as i32;
        // the tags are those the compiler thinks
        for x in [Val::Unbound, Val::None, Val::bool(true), Val::Int(1), Val::float(1.0), Val::NFunc(0), Val::string("a".into()), Val::list(vec![]), Val::tuple(vec![]), Val::Range(Rc::new(RangeObj { start: 0, stop: 0, step: 1 })), i.clone()] {
            if ptl_pyjit::words(&x)[0] != x.tag() as u64 { return None }
        }
        let k = it.k.borrow();
        if ptl_pyjit::four_words(&*k) != [It::RANGE, 1, 2, 3] || !matches!(cell, 0 | 8) { return None }
        if ptl_pyjit::four_words(&It::List(l.clone(), 9))[..3] != [It::LIST, ptl_pyjit::words(&Val::List(l.clone()))[1], 9] { return None }
        Some(At { rc: ptl_pyjit::probe_rc()?, vec_ptr: v.ptr, vec_len: v.len, vec_cap: v.cap, list: list + cell, list_flag: list + if cell == 0 { 24 } else { 0 }, tuple: offset_of!(TupObj, v) as i32, text: offset_of!(PStr, s) as i32, func_code: offset_of!(FuncObj, code) as i32, iter: offset_of!(IterObj, k) as i32 + state, extreme: 6 })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// A check failed: another type, an index out of range, a number too large.
    Guard,
    /// An instruction that did not run before.
    Cold,
    /// The loop or function ended.
    Done,
    /// An error, or a place the interpreter named.
    Other,
    /// A callee left; this activation waits for its result.
    Wait,
}
#[derive(Clone, Copy, Debug)]
pub enum Item { Tag(u8), Range, Count }
pub struct Exit { pub pc: u32, pub why: Why, pub items: Vec<(u16, Item)>, pub count: Cell<u32> }

struct Unit { code: Rc<CodeRt>, gl: Vec<u16>, tags: Vec<u8>, id: Option<FuncId>, at: u64, exits: Vec<Exit>, runs: Cell<u32>, fuel: Cell<u64>, fails: Cell<u32>, refused: Cell<u32>, stub: bool }

/// The state of one loop (by the instruction it starts at) or of the function (`FUNC`).
#[derive(Clone, Copy)]
enum Stage { /// Turns to look at before it is compiled.
    Look(u8), Code(u32), Off }
const FUNC: u32 = u32::MAX;
pub struct Prof { fb: Vec<[u8; 4]>, bad: Vec<bool>, stage: Vec<(u32, Stage)>, tries: Vec<(u32, u8)> }
pub type ProfCell = RefCell<Option<Box<Prof>>>;
impl Prof {
    fn stage(&self, at: u32) -> Option<Stage> { self.stage.iter().find(|x| x.0 == at).map(|x| x.1) }
    fn set(&mut self, at: u32, s: Stage) { match self.stage.iter_mut().find(|x| x.0 == at) { Some(x) => x.1 = s, None => self.stage.push((at, s)) } }
    /// Another version of the code at `at` may be made.
    fn again(&mut self, at: u32) -> bool { match self.tries.iter_mut().find(|x| x.0 == at) { Some(x) => { x.1 += 1; x.1 < 8 } None => { self.tries.push((at, 1)); true } } }
}
/// Work in a code object (about one per instruction) before it counts as hot.
pub const HOT: i32 = 6000;
const LOOKS: u8 = 3;
/// Native frames below one entry.
const DEEP: i64 = 500;
const STACK: usize = 1 << 14;
const DUMP: usize = 1 << 14;

/// Everything compiled in one VM.
pub struct Compiler {
    eng: Engine,
    at: At,
    units: Vec<Rc<Unit>>,
    ext: Vec<u64>,
    /// The code objects and constants behind `ext`.
    named: HashMap<(usize, u32, bool), u32>,
    keep: Vec<Rc<CodeRt>>,
    funcs: HashMap<(usize, Vec<u8>), u32>,
    /// How the engine enters a compiled function.
    entries: HashMap<u32, u64>,
    stack: Vec<Val>,
    sp: usize,
    dump: Vec<u64>,
    recs: Vec<Rec>,
    mods: Vec<u64>,
    used: Vec<u32>,
    todo: Vec<(u32, Vec<u8>)>,
    failed: bool,
}
const EXTS: usize = 1 << 12;

impl Compiler {
    fn new() -> Option<Compiler> {
        let at = At::find()?;
        let mut stack = Vec::with_capacity(STACK);
        stack.resize_with(STACK, || Val::Unbound);
        Some(Compiler { eng: Engine::new::<Bridge>()?, at, units: vec![], ext: Vec::with_capacity(EXTS), named: HashMap::new(), keep: vec![], funcs: HashMap::new(), entries: HashMap::new(), stack, sp: 0, dump: vec![0; DUMP], recs: vec![Rec::default(); DEEP as usize + 16], mods: vec![], used: vec![], todo: vec![], failed: false })
    }
    fn extern_word(&mut self, key: (usize, u32, bool), word: u64) -> u32 {
        if let Some(i) = self.named.get(&key) { return *i }
        // (the table must not move)
        if self.ext.len() == EXTS { self.failed = true; return 0 }
        self.ext.push(word);
        self.named.insert(key, self.ext.len() as u32 - 1);
        self.ext.len() as u32 - 1
    }
    pub fn ext_const(&mut self, c: &Rc<CodeRt>, k: u32) -> u32 { self.hold(c); self.extern_word((Rc::as_ptr(c) as usize, k, false), ptl_pyjit::words(&c.consts[k as usize])[1]) }
    pub fn ext_code(&mut self, c: &Rc<CodeRt>, k: u32) -> u32 {
        let Some(Some(o)) = c.siblings.borrow().get(k as usize).cloned() else { self.failed = true; return 0 };
        self.hold(&o);
        self.extern_word((Rc::as_ptr(&o) as usize, 0, true), (Rc::as_ptr(&o) as u64).wrapping_sub(self.at.rc as u64))
    }
    /// The builtin that global slot `g` of a module falls back to.
    pub fn ext_builtin(&mut self, module: u32, g: u16, word: u64) -> u32 { self.extern_word((usize::MAX - module as usize, g as u32, false), word) }
    fn hold(&mut self, c: &Rc<CodeRt>) { if !self.keep.iter().any(|x| Rc::ptr_eq(x, c)) { self.keep.push(c.clone()) } }
    /// The compiled function for code `k` of the program of `c` and arguments of these types.
    pub fn callee(&mut self, c: &Rc<CodeRt>, k: u32, tags: &[u8]) -> Option<(FuncId, u16)> {
        let co = c.siblings.borrow().get(k as usize).cloned()??;
        let code = co.code();
        if !compilable(&co) || !code.simple || code.npos as usize != tags.len() || code.nfree > 0 || code.is_gen || code.is_async { return None }
        if !co.prof.borrow().as_ref().is_some_and(|p| p.fb[0][0] != 0) { return None }
        let u = self.func(&co, tags)?;
        let u = &self.units[u as usize];
        if u.stub { return None }
        Some((u.id?, code.nregs))
    }
    /// The unit of a function, declared now and compiled soon.
    fn func(&mut self, co: &Rc<CodeRt>, tags: &[u8]) -> Option<u32> {
        let key = (Rc::as_ptr(co) as usize, tags.to_vec());
        if let Some(u) = self.funcs.get(&key) { return Some(*u) }
        if self.units.len() > 2000 { return None }
        let params: Vec<_> = std::iter::once(types::I64).chain(tags.iter().map(|t| if *t == tag::FLOAT { types::F64 } else { types::I64 })).collect();
        let s = self.eng.signature(&params, &[types::I64; 2]);
        let id = self.eng.declare(&s)?;
        self.hold(co);
        let u = self.units.len() as u32;
        self.units.push(Rc::new(Unit { code: co.clone(), gl: vec![], tags: tags.to_vec(), id: Some(id), at: 0, exits: vec![], runs: Cell::new(0), fuel: Cell::new(0), fails: Cell::new(0), refused: Cell::new(0), stub: false }));
        self.funcs.insert(key, u);
        self.todo.push((u, tags.to_vec()));
        Some(u)
    }
    /// Compile what is waiting, then make it runnable.
    fn finish(&mut self, mods: &[Module]) -> Result<(), String> {
        while let Some((u, tags)) = self.todo.pop() {
            let co = self.units[u as usize].code.clone();
            let id = self.units[u as usize].id.ok_or("no id")?;
            let mut start: Vec<Rs> = tags.iter().map(|t| Rs { t: T::Tag(*t), dirty: true, heapy: false, pinned: *t >= tag::STR, pred: *t, known: Known::No }).collect();
            // a local that may be read before it has a value is empty
            let live = flow::Live::new(co.code());
            for r in start.len()..co.code().nregs as usize { start.push(if live.at(0, r) { Rs { t: T::Tag(tag::UNB), dirty: true, pred: tag::UNB, ..DEAD } } else { DEAD }) }
            let ok = if over() { Err("over the limit".into()) } else { self.generate(&co, u, Some(id), 0, co.ops().len(), start.clone(), mods, false) };
            if let Err(e) = ok {
                if trace() { eprintln!("[jit] function {} not compiled: {e}", co.code().qualname) }
                self.generate(&co, u, Some(id), 0, co.ops().len(), start, mods, true)?;
            }
        }
        self.eng.finish()?;
        for u in &mut self.units { if u.at == 0 { if let (Some(id), Some(u)) = (u.id, Rc::get_mut(u)) { u.at = self.eng.address(id) } } }
        if self.failed { return Err("too many constants".into()) }
        Ok(())
    }
    /// Generate and compile one unit. `stub`: only the way back to the interpreter.
    #[allow(clippy::too_many_arguments)]
    fn generate(&mut self, co: &Rc<CodeRt>, unit: u32, id: Option<FuncId>, lo: usize, hi: usize, mut start: Vec<Rs>, mods: &[Module], stub: bool) -> Result<(), String> {
        let c = co.code();
        let n = c.ops.len();
        let (mut fb, bad) = match &*co.prof.borrow() { Some(p) => (p.fb.clone(), p.bad.clone()), None => return Err("no profile".into()) };
        if stub { fb.iter_mut().for_each(|x| *x = [0; 4]) }
        for x in &mut fb { for t in &mut x[1..] { *t = if *t == 0 || *t == 255 { tag::POLY } else { *t - 1 } } }
        let mut gl: Vec<u16> = vec![];
        let mut leaders = vec![false; n + 1];
        leaders[lo] = true;
        for (pc, op) in c.ops.iter().enumerate().take(hi).skip(lo) {
            let _ = flow::operands(op, &mut |r, _| if r >= GLOBAL && !gl.contains(&(r - GLOBAL)) { gl.push(r - GLOBAL) });
            if let Some(t) = flow::target(op) { leaders[t as usize] = true; leaders[pc + 1] = true }
        }
        let m = &mods[co.module as usize];
        let words: Vec<u64> = gl.iter().map(|g| ptl_pyjit::words(&m.b[*g as usize])[1]).collect();
        let now: Vec<(u8, Known)> = gl.iter().map(|g| { let v = &m.g[*g as usize]; (v.tag(), match if v.unbound() { &m.b[*g as usize] } else { v } {
            Val::Func(f) if std::sync::Arc::ptr_eq(&f.code.unit, &co.unit) && f.code.module == co.module => Known::Code(f.code.idx as u32),
            Val::NFunc(i) => Known::Native(*i),
            Val::Class(c) if v.unbound() && c.builtin => Known::Class(c.sym),
            _ => Known::No,
        }) }).collect();
        for (t, k) in &now {
            let t = *t;
            start.push(if id.is_some() { Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: t, known: Known::No } } else { Rs { t: T::Tag(t), dirty: false, heapy: t >= tag::STR, pinned: false, pred: t, known: if t == tag::UNB || matches!((t, k), (tag::FUNC, Known::Code(_))) { *k } else { Known::No } } });
        }
        if !self.used.contains(&co.module) { self.used.push(co.module) }
        let mut plan = Plan { code: co.clone(), live: flow::Live::new(c), func: id.is_some(), lo, hi, gl, gnow: now, gword: words, fb, bad, start, assume: Default::default(), unit, leaders };
        let sig = match id { Some(_) => { let ps: Vec<_> = std::iter::once(types::I64).chain(plan.start[..c.npos as usize].iter().map(|r| if r.t == T::Tag(tag::FLOAT) { types::F64 } else { types::I64 })).collect(); self.eng.signature(&ps, &[types::I64; 2]) } None => self.eng.entry_signature().ok_or("closed")? };
        for _ in 0..24 {
            let mut f = self.eng.function(sig.clone());
            let mut fcx = FunctionBuilderContext::new();
            let r = Gen::new(FunctionBuilder::new(&mut f, &mut fcx), self, &mut plan).and_then(Gen::unit);
            let exits = match r { Ok(Some(x)) => x, Ok(None) => continue, Err(Bail(m)) => return Err(m.into()) };
            if std::env::var_os("PTL_PYJIT_IR").is_some() { eprintln!("{}", f.display()) }
            let id = match id { Some(i) => i, None => self.eng.declare(&sig).ok_or("declare")? };
            self.eng.define(id, f)?;
            let u = self.units.get_mut(unit as usize).and_then(Rc::get_mut).ok_or("unit in use")?;
            u.exits = exits;
            u.id = Some(id);
            u.gl = plan.gl;
            u.stub = stub;
            return Ok(());
        }
        Err("types do not settle".into())
    }
    /// A function the engine can call with the words of the arguments at `base`.
    fn entry(&mut self, u: u32) -> Option<u64> {
        let (id, tags) = { let u = &self.units[u as usize]; (u.id?, u.tags.clone()) };
        let s = self.eng.entry_signature()?;
        let me = self.eng.declare(&s)?;
        let mut f = self.eng.function(s);
        let mut fcx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut f, &mut fcx);
        let e = b.create_block();
        b.append_block_params_for_function_params(e);
        b.switch_to_block(e);
        let (ctx, base) = (b.block_params(e)[0], b.block_params(e)[1]);
        let mut args = vec![ctx];
        for (i, t) in tags.iter().enumerate() { args.push(b.ins().load(if *t == tag::FLOAT { types::F64 } else { types::I64 }, ptl_pyjit::ir::MemFlagsData::trusted(), base, i as i32 * 8)) }
        let fr = self.eng.import(id, b.func)?;
        let c = b.ins().call(fr, &args);
        let (t, v) = (b.inst_results(c)[0], b.inst_results(c)[1]);
        b.ins().store(ptl_pyjit::ir::MemFlagsData::trusted(), t, ctx, off::TMP);
        b.ins().store(ptl_pyjit::ir::MemFlagsData::trusted(), v, ctx, off::TMP + 8);
        b.ins().return_(&[t]);
        b.seal_all_blocks();
        self.eng.seal(b);
        self.eng.define(me, f).ok()?;
        self.eng.finish().ok()?;
        Some(self.eng.address(me))
    }
}

/// Print what is compiled and why code leaves (for development).
fn trace() -> bool { static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var_os("PTL_PYJIT_TRACE").is_some()) }
/// `PTL_PYJIT_MAX=n`: compile only the first `n` units (to find a fault).
fn over() -> bool {
    static T: std::sync::OnceLock<Option<i64>> = std::sync::OnceLock::new();
    static N: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    T.get_or_init(|| std::env::var("PTL_PYJIT_MAX").ok()?.parse().ok()).is_some_and(|m| N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= m)
}
/// Heat of new code: `PTL_PYJIT_HOT=n` leaves only `n` to go (to test the compiler with short programs).
pub fn warm() -> i32 { static T: std::sync::OnceLock<i32> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var("PTL_PYJIT_HOT").ok().and_then(|v| v.parse::<i32>().ok()).map_or(0, |n| HOT - n)) }
/// `PTL_PYJIT=0` turns the compiler off (to compare).
pub fn enabled() -> bool { static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var("PTL_PYJIT").map_or(true, |v| v != "0")) }

/// Code whose registers and names nobody can see from outside while it runs.
fn compilable(co: &CodeRt) -> bool {
    let c = co.code();
    !co.unit.finalize && !c.is_class && c.nregs < 400 && c.ops.len() < 6000 && !c.ops.iter().any(|o| matches!(o, Op::LoadLocals { .. } | Op::LoadName { .. } | Op::StoreName { .. } | Op::DelName { .. } | Op::ImportStar { .. }))
}

/// What machine code can ask while it runs in a frame.
struct Bridge<'a, 'h> { vm: &'a mut Vm<'h>, f: Option<&'a mut Box<Frame>>, base: u64, err: Option<Box<Er>>, push: Option<Box<Frame>>, pc: usize }

impl Back for Bridge<'_, '_> {
    type Val = Val;
    fn call(&mut self, ctx: &mut Ctx, what: u64, base: u64, arg: u64) -> u64 {
        self.vm.st.fuel = ctx.fuel;
        // machine code that starts inside this call has the rest of the stack
        let sp = self.vm.st.jit.as_mut().map_or(0, |c| { let at = (ctx.sp - c.stack.as_ptr() as u64) as usize / 16; std::mem::replace(&mut c.sp, at) });
        let r = if what == W_REFILL { match self.vm.refill() { Ok(()) => 0, Err(e) => { self.err = Some(e); 2 } } } else if what & W != 0 { self.make((what & !W) >> 1, what & 1 != 0, base, arg, ctx.tmp); 0 } else { self.one(what as u32 as usize, (what >> 32) as usize, base) };
        if let Some(c) = &mut self.vm.st.jit { c.sp = sp }
        ctx.fuel = self.vm.st.fuel;
        self.vm.jit_globals();
        // (new modules may have moved the table)
        if let Some(c) = &mut self.vm.st.jit { ctx.globals = c.mods.as_mut_ptr() as u64 }
        r
    }
}
impl Bridge<'_, '_> {
    fn slot<'x>(vm: &'x mut Vm, f: &'x mut Option<&mut Box<Frame>>, own: u64, base: u64, unit: u64, l: usize) -> Option<&'x mut Val> {
        let c = vm.st.jit.as_mut()?;
        let u = c.units.get(unit as usize)?.clone();
        let n = u.code.code().nregs as usize;
        if l >= n { return vm.st.mods[u.code.module as usize].g.get_mut(u.gl[l - n] as usize) }
        if base == own { if let Some(f) = f { return f.regs.get_mut(l) } }
        let c = vm.st.jit.as_mut()?;
        let at = (base - c.stack.as_ptr() as u64) as usize / 16;
        c.stack.get_mut(at + l)
    }
    /// Make the object of a range or a range iterator.
    fn make(&mut self, l: u64, count: bool, base: u64, unit: u64, w: [u64; 4]) {
        let [a, b, c] = [w[0] as i64, w[1] as i64, w[2] as i64];
        let v = if count { Val::iter(It::Range(a, c, b)) } else { Val::Range(Rc::new(RangeObj { start: a, stop: b, step: c })) };
        // (the unit is not in the table yet only while it is compiled)
        if let Some(s) = Self::slot(self.vm, &mut self.f, self.base, base, unit, l as usize) { *s = v }
    }
    /// One instruction in the interpreter. 0: go on, 1: jumped, 2: an error, 3: elsewhere.
    fn one(&mut self, pc: usize, unit: usize, base: u64) -> u64 {
        let own = base == self.base;
        let r;
        let at;
        if let (true, Some(f)) = (own, self.f.as_mut()) {
            f.pc = pc;
            r = self.vm.single(f);
            at = f.pc;
        } else {
            let Some(c) = self.vm.st.jit.as_ref() else { return 3 };
            let (co, lo) = (c.units[unit].code.clone(), (base - c.stack.as_ptr() as u64) as usize / 16);
            let mut f = self.vm.fresh(&co, Ret::Entry);
            let op = co.ops()[pc];
            let mut rs: Vec<u16> = Vec::with_capacity(8);
            let _ = flow::operands(&op, &mut |r, _| if r < CONST && !rs.contains(&r) { rs.push(r) });
            if let Some(c) = self.vm.st.jit.as_mut() { for r in &rs { std::mem::swap(&mut f.regs[*r as usize], &mut c.stack[lo + *r as usize]) } }
            f.pc = pc;
            r = self.vm.single(&mut f);
            at = f.pc;
            if let Some(c) = self.vm.st.jit.as_mut() { for r in &rs { std::mem::swap(&mut f.regs[*r as usize], &mut c.stack[lo + *r as usize]) } }
            self.vm.recycle(f);
        }
        self.pc = at;
        match r {
            Ok(Flow::Again) => if at == pc + 1 { 0 } else { 1 + 2 * (self.vm.st.jit.as_ref().and_then(|c| flow::target(&c.units[unit].code.ops()[pc])) != Some(at as u32)) as u64 },
            Ok(Flow::Push(nf)) => { self.push = Some(nf); 3 }
            Ok(_) => 3,
            Err(e) => { self.err = Some(e); 2 }
        }
    }
}

/// What a look at hot code led to.
pub enum Hot { /// Go on in the interpreter.
    On, /// The frame changed (or the mode of the interpreter): start again from it.
    Moved, Flow(Flow) }

impl<'h> Vm<'h> {
    /// Tell machine code where the globals are now.
    fn jit_globals(&mut self) {
        let st = &mut self.st;
        let Some(c) = &mut st.jit else { return };
        for m in &c.used { let p = st.mods[*m as usize].g.as_mut_ptr() as u64; c.mods[*m as usize] = p }
    }
    fn jit_ready(&mut self) -> bool {
        if self.st.jit.is_none() { self.st.jit = ptl_rt::sandbox::outside(Compiler::new).map(Box::new); if self.st.jit.is_none() { self.st.jit_off = true } }
        self.st.jit.is_some()
    }
    fn look(&mut self, co: &CodeRt) {
        if co.prof.borrow().is_none() { let n = co.ops().len(); *co.prof.borrow_mut() = Some(ptl_rt::sandbox::outside(|| Box::new(Prof { fb: vec![[0; 4]; n], bad: vec![false; n], stage: vec![], tries: vec![] }))) }
        self.st.looking = 30_000;
    }
    /// A backward jump to `t` in hot code.
    pub fn hot_loop(&mut self, f: &mut Box<Frame>, t: usize) -> R<Hot> {
        let co = f.code.clone();
        let cool = |n: i32| co.heat.set(HOT - n);
        if self.st.jit_off || !enabled() || self.st.prof.is_some() { cool(1 << 30); return Ok(Hot::On) }
        let stage = co.prof.borrow().as_ref().and_then(|p| p.stage(t as u32));
        match stage {
            Some(Stage::Code(u)) => return self.run_loop(f, t, u),
            Some(Stage::Off) => { if self.st.looking == 0 { cool(4000) } return Ok(Hot::On) }
            Some(Stage::Look(n)) if n > 0 => {
                if let Some(p) = &mut *co.prof.borrow_mut() { p.set(t as u32, Stage::Look(n - 1)) }
                if self.st.looking > 0 { return Ok(Hot::On) }
                self.look(&co);
                return Ok(Hot::Moved);
            }
            None => {
                if !compilable(&co) || !self.jit_ready() { cool(1 << 30); return Ok(Hot::On) }
                self.look(&co);
                if let Some(p) = &mut *co.prof.borrow_mut() { p.set(t as u32, Stage::Look(LOOKS)) }
                return Ok(Hot::Moved);
            }
            _ => {}
        }
        let u = self.compile_loop(f, &co, t);
        if let Some(p) = &mut *co.prof.borrow_mut() { p.set(t as u32, u.map_or(Stage::Off, Stage::Code)) }
        self.st.looking = 0;
        Ok(Hot::Moved)
    }
    fn compile_loop(&mut self, f: &Frame, co: &Rc<CodeRt>, t: usize) -> Option<u32> {
        let mut c = self.st.jit.take()?;
        let code = co.code();
        let end = code.ops.iter().enumerate().filter(|(i, o)| *i >= t && matches!(o, Op::Loop { t: x } if *x as usize == t)).map(|x| x.0 + 1).max();
        let r = ptl_rt::sandbox::outside(|| {
            let end = end?;
            let t0 = std::time::Instant::now();
            let start: Vec<Rs> = f.regs[..code.nregs as usize].iter().map(|v| {
                let t = v.tag();
                let kind = match v { Val::Iter(i) if Rc::strong_count(i) == 1 => match &*i.k.borrow() { It::Range(..) => T::Count, It::List(..) => T::Walk, _ => T::Any }, Val::Iter(_) => T::Any, _ => T::Tag(t) };
                Rs { t: kind, dirty: false, heapy: t >= tag::STR, pinned: false, pred: t, known: Known::No }
            }).collect();
            let live = flow::Live::new(code);
            let start: Vec<Rs> = start.into_iter().enumerate().map(|(r, s)| if live.at(t, r) { s } else { Rs { heapy: true, ..DEAD } }).collect();
            let u = c.units.len() as u32;
            c.hold(co);
            c.units.push(Rc::new(Unit { code: co.clone(), gl: vec![], tags: vec![], id: None, at: 0, exits: vec![], runs: Cell::new(0), fuel: Cell::new(0), fails: Cell::new(0), refused: Cell::new(0), stub: false }));
            let r = if over() { Err("over the limit".into()) } else { c.generate(co, u, None, t, end, start, &self.st.mods, false) };
            let r2 = c.finish(&self.st.mods);
            if trace() { eprintln!("[jit] {} loop at {t} (line {}): {:?} {:?} {} bytes in {:?}", code.qualname, code.lines.get(t).map_or(0, |l| l.0), r, r2, c.eng.code_bytes, t0.elapsed()) }
            (r.is_ok() && r2.is_ok()).then_some(u)
        });
        c.mods.resize(self.st.mods.len().max(c.mods.len()), 0);
        self.st.jit = Some(c);
        r
    }
    fn context(&mut self) -> Option<Ctx> {
        if ptl_rt::stack::low(700 << 10) { return None }
        self.st.jit.as_mut()?.mods.resize(self.st.mods.len(), 0);
        self.jit_globals();
        let c = self.st.jit.as_mut()?;
        // (an entry inside another one: its records start afresh, the older ones were not read yet)
        if c.sp > STACK / 2 { return None }
        let mut x = Ctx::new();
        x.fuel = self.st.fuel;
        x.sp = c.stack.as_mut_ptr() as u64 + c.sp as u64 * 16;
        x.sp_end = c.stack.as_ptr() as u64 + STACK as u64 * 16;
        x.depth = self.st.depth as i64;
        x.limit = (self.st.limit as i64).min(x.depth + DEEP);
        x.dump = c.dump.as_mut_ptr() as u64;
        x.rec = c.recs.as_mut_ptr() as u64;
        x.ext = c.ext.as_ptr() as u64;
        x.globals = c.mods.as_mut_ptr() as u64;
        Some(x)
    }
    fn run_loop(&mut self, f: &mut Box<Frame>, t: usize, u: u32) -> R<Hot> {
        let Some(mut ctx) = self.context() else { return Ok(Hot::On) };
        let Some(unit) = self.st.jit.as_ref().and_then(|c| c.units.get(u as usize).cloned()) else { return Ok(Hot::On) };
        let base = f.regs.as_mut_ptr() as u64;
        let mut b = Bridge { vm: self, f: Some(f), base, err: None, push: None, pc: 0 };
        let r = Engine::run(unit.at, &mut ctx, &mut b, base);
        let (err, push, pc) = (b.err, b.push, b.pc);
        if r == tag::REFUSED as u64 {
            unit.refused.set(unit.refused.get() + 1);
            if unit.refused.get() > 3 { self.drop_unit(&unit, t as u32, "entry types") }
            return Ok(Hot::On);
        }
        let spent = (self.st.fuel - ctx.fuel).max(0) as u64;
        self.came_back(f, &ctx, false, pc);
        self.judge(&unit, t as u32, spent);
        if let Some(e) = err { return Err(e) }
        Ok(match push { Some(nf) => Hot::Flow(Flow::Push(nf)), None => Hot::Moved })
    }
    /// Rebuild the frames of the activations that left, innermost last. `f` becomes the innermost.
    fn came_back(&mut self, f: &mut Box<Frame>, ctx: &Ctx, func: bool, pc: usize) {
        self.st.fuel = ctx.fuel;
        let Some(mut c) = self.st.jit.take() else { return };
        let n = (ctx.rec - c.recs.as_ptr() as u64) as usize / std::mem::size_of::<Rec>();
        for i in (0..n).rev() {
            let r = c.recs[i];
            let u = c.units[r.unit as usize].clone();
            let x = &u.exits[r.exit as usize];
            let code = u.code.code();
            let nregs = code.nregs as usize;
            if func || i + 1 < n {
                // a frame of its own; the instruction before the caller's position says where the result goes
                let d = match f.code.ops().get(f.pc.wrapping_sub(1)) { Some(Op::Call { d, .. } | Op::CallMethod { d, .. } | Op::CallKw { d, .. }) => *d, _ => 0 };
                let mut nf = self.fresh(&u.code, Ret::Reg(d));
                let lo = (r.base - c.stack.as_ptr() as u64) as usize / 16;
                for (a, b) in nf.regs[..nregs].iter_mut().zip(&mut c.stack[lo..lo + nregs]) { std::mem::swap(a, b) }
                let old = std::mem::replace(f, nf);
                self.st.frames.push(old);
                self.st.depth += 1;
            }
            let mut at = (r.dump - c.dump.as_ptr() as u64) as usize / 8;
            let mut word = || { at += 1; c.dump[at - 1] };
            for (l, k) in &x.items {
                let v = match k {
                    Item::Tag(t) => match *t { tag::UNB => Val::Unbound, tag::NONE => Val::None, 2 => { word(); Val::NotImpl } 3 => { word(); Val::Ellipsis } tag::BOOL => Val::bool(word() != 0), tag::INT => Val::Int(word() as i64), tag::FLOAT => Val::Float(Real::from_bits(word())), tag::NFUNC => Val::NFunc(word()), 8 => Val::NMethod(Meth::from_bits(word())), _ => Val::Module(word()) },
                    Item::Range => { let (a, b, s) = (word() as i64, word() as i64, word() as i64); Val::Range(Rc::new(RangeObj { start: a, stop: b, step: s })) }
                    Item::Count => { let (a, n, s) = (word() as i64, word() as i64, word() as i64); Val::iter(It::Range(a, s, n)) }
                };
                let l = *l as usize;
                if l < nregs { f.regs[l] = v } else { let old = std::mem::replace(&mut self.st.mods[u.code.module as usize].g[u.gl[l - nregs] as usize], v); drop(old) }
            }
            f.pc = if x.why == Why::Other && i == 0 && pc != usize::MAX { pc } else { x.pc as usize };
        }
        self.st.jit = Some(c);
    }
    /// Look at why code left, and compile it again (or never) when it leaves too often.
    fn judge(&mut self, root: &Rc<Unit>, at: u32, spent: u64) {
        let Some(c) = self.st.jit.as_ref() else { return };
        let r = c.recs[0];
        let u = c.units[r.unit as usize].clone();
        let x = &u.exits[r.exit as usize];
        let n = root.runs.get() + 1;
        root.runs.set(n);
        root.fuel.set(root.fuel.get() + spent);
        if trace() && matches!(x.why, Why::Guard | Why::Cold) && x.count.get() < 3 { eprintln!("[jit] {} leaves at {} {:?} ({:?}, line {})", u.code.code().qualname, x.pc, u.code.ops().get(x.pc as usize), x.why, u.code.code().lines.get(x.pc as usize).map_or(0, |l| l.0)) }
        if matches!(x.why, Why::Guard | Why::Cold) {
            x.count.set(x.count.get() + 1);
            root.fails.set(root.fails.get() + 1);
            if x.count.get() > 12 {
                let op = u.code.ops()[x.pc as usize];
                if let Some(p) = &mut *u.code.prof.borrow_mut() { if x.why == Why::Guard { p.bad[x.pc as usize] = true } else if !flow::single(&op) && !matches!(op, Op::Jmp { .. } | Op::Loop { .. } | Op::Ret { .. }) { p.set(at, Stage::Off) } }
                if !Rc::ptr_eq(&u, root) { self.drop_unit(&u, FUNC, "exits") }
                return self.drop_unit(root, at, "exits");
            }
            if root.fails.get() > 60 { return self.drop_unit(root, at, "many exits") }
        }
        if n == 100 && root.fuel.get() < 100 * 40 {
            if let Some(p) = &mut *root.code.prof.borrow_mut() { if trace() { eprintln!("[jit] {} at {at}: too short to pay", root.code.code().qualname) } p.set(at, Stage::Off) }
        }
    }
    fn drop_unit(&mut self, u: &Rc<Unit>, at: u32, why: &str) {
        if trace() { eprintln!("[jit] {} at {at}: again ({why})", u.code.code().qualname) }
        if at == FUNC || !u.tags.is_empty() { if let Some(c) = self.st.jit.as_mut() { c.funcs.retain(|_, x| !Rc::ptr_eq(&c.units[*x as usize], u)) } }
        if let Some(p) = &mut *u.code.prof.borrow_mut() {
            if matches!(p.stage(at), Some(Stage::Off)) { return }
            let s = if p.again(at) { Stage::Look(LOOKS) } else { Stage::Off };
            p.set(at, s);
        }
    }

    /// Call hot function `func` with the `n` arguments from register `a` on, as machine code.
    pub fn hot_call(&mut self, f: &mut Box<Frame>, d: u16, a: usize, n: usize, func: &Rc<FuncObj>) -> R<Hot> {
        let co = func.code.clone();
        let cool = |n: i32| co.heat.set(HOT - n);
        if self.st.jit_off || !enabled() || self.st.prof.is_some() { cool(1 << 30); return Ok(Hot::On) }
        let stage = co.prof.borrow().as_ref().and_then(|p| p.stage(FUNC));
        let u = match stage {
            Some(Stage::Code(u)) => u,
            Some(Stage::Off) => { cool(4000); return Ok(Hot::On) }
            Some(Stage::Look(k)) if k > 0 => {
                if let Some(p) = &mut *co.prof.borrow_mut() { p.set(FUNC, Stage::Look(k - 1)) }
                if self.st.looking == 0 { self.look(&co) }
                return Ok(Hot::On);
            }
            None => {
                let c = co.code();
                if !compilable(&co) || c.nfree > 0 || !self.jit_ready() { cool(1 << 30); return Ok(Hot::On) }
                self.look(&co);
                if let Some(p) = &mut *co.prof.borrow_mut() { p.set(FUNC, Stage::Look(LOOKS)) }
                return Ok(Hot::On);
            }
            _ => {
                let tags: Vec<u8> = f.regs[a..a + n].iter().map(Val::tag).collect();
                let Some(mut c) = self.st.jit.take() else { return Ok(Hot::On) };
                let r = ptl_rt::sandbox::outside(|| {
                    let t0 = std::time::Instant::now();
                    let u = c.func(&co, &tags)?;
                    let r = c.finish(&self.st.mods);
                    if trace() { eprintln!("[jit] function {} {tags:?}: {r:?} {} bytes in {:?}", co.code().qualname, c.eng.code_bytes, t0.elapsed()) }
                    r.ok()?;
                    if c.units[u as usize].stub { return None }
                    let at = c.entry(u)?;
                    c.entries.insert(u, at);
                    Some(u)
                });
                self.st.jit = Some(c);
                self.st.looking = 0;
                if let Some(p) = &mut *co.prof.borrow_mut() { p.set(FUNC, r.map_or(Stage::Off, Stage::Code)) }
                match r { Some(u) => u, None => return Ok(Hot::On) }
            }
        };
        let (unit, at) = { let Some(c) = &self.st.jit else { return Ok(Hot::On) }; (c.units[u as usize].clone(), c.entries.get(&u).copied().unwrap_or(0)) };
        if at == 0 || unit.tags.len() != n || self.st.depth >= self.st.limit { return Ok(Hot::On) }
        let mut words = [0u64; 16];
        if n > 16 { return Ok(Hot::On) }
        for i in 0..n {
            let v = &f.regs[a + i];
            if v.tag() != unit.tags[i] { unit.refused.set(unit.refused.get() + 1); if unit.refused.get() > 20 { self.drop_unit(&unit, FUNC, "argument types") } return Ok(Hot::On) }
            words[i] = ptl_pyjit::words(v)[1];
        }
        let Some(mut ctx) = self.context() else { return Ok(Hot::On) };
        ctx.depth += 1;
        let mut b = Bridge { vm: self, f: None, base: 0, err: None, push: None, pc: 0 };
        let r = Engine::run(at, &mut ctx, &mut b, words.as_ptr() as u64);
        let (err, push, pc) = (b.err, b.push, b.pc);
        let spent = (self.st.fuel - ctx.fuel).max(0) as u64;
        if r != tag::EXIT as u64 {
            self.st.fuel = ctx.fuel;
            let v: Val = ctx.take();
            for r in &mut f.regs[a..a + n] { *r = Val::Unbound }
            self.put(f, d, v);
            unit.runs.set(unit.runs.get().saturating_add(1));
            return Ok(Hot::Moved);
        }
        self.came_back(f, &ctx, true, pc);
        self.judge(&unit, FUNC, spent);
        if let Some(e) = err { return Err(e) }
        Ok(match push { Some(nf) => Hot::Flow(Flow::Push(nf)), None => Hot::Moved })
    }

    /// Note the types an instruction is about to work on.
    pub fn note_op(&mut self, f: &Frame, co: &CodeRt, pc: usize) {
        let mut b = co.prof.borrow_mut();
        if b.is_none() { drop(b); if !compilable(co) { return } let left = self.st.looking; self.look(co); self.st.looking = left; b = co.prof.borrow_mut() }
        let Some(p) = &mut *b else { return };
        let st = &self.st;
        let g = |r: u16| -> u8 { if r < CONST { f.regs[r as usize].tag() } else if r < GLOBAL { co.consts[(r - CONST) as usize].tag() } else { st.mods[co.module as usize].g[(r - GLOBAL) as usize].tag() } };
        let x = &mut p.fb[pc];
        x[0] = 1;
        let mut see = |i: usize, t: u8| merge(&mut x[i], t);
        match co.ops()[pc] {
            Op::Add { a, b, .. } | Op::Sub { a, b, .. } | Op::Mul { a, b, .. } | Op::IAdd { a, b, .. } | Op::Bin { a, b, .. } | Op::IBin { a, b, .. } | Op::Cmp { a, b, .. } | Op::JCmp { a, b, .. } => { see(2, g(a)); see(3, g(b)) }
            Op::GetItem { a, i, .. } => { see(2, g(a)); see(3, g(i)) }
            Op::SetItem { a, i, v } => { see(1, g(v)); see(2, g(a)); see(3, g(i)) }
            Op::Mov { a, .. } | Op::Not { a, .. } | Op::Un { a, .. } | Op::JT { a, .. } | Op::JF { a, .. } | Op::GetIter { a, .. } | Op::Ret { a } | Op::ListAppend { a, .. } | Op::GetAttr { a, .. } | Op::Unpack { a, .. } => see(2, g(a)),
            Op::Call { s, .. } => see(2, g(s)),
            Op::CallMethod { s, n, .. } => { see(2, g(s)); if n > 0 { see(3, g(s + 1)) } }
            _ => {}
        }
    }
}
fn merge(x: &mut u8, t: u8) { if *x == 0 { *x = t + 1 } else if *x != t + 1 { *x = 255 } }
impl CodeRt {
    /// Note the type of what instruction `pc` made.
    pub fn note_result(&self, pc: usize, v: &Val) { if let Some(p) = &mut *self.prof.borrow_mut() { merge(&mut p.fb[pc][1], v.tag()) } }
}
