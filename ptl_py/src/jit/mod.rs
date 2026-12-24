//! Machine code for hot loops and functions.
//!
//! The interpreter counts work in each code object. Hot code runs for a moment in a mode that
//! notes the types it meets; then one loop or one function is compiled for exactly these types
//! (`gen`). Machine code never decides anything about Python on its own: whatever it did not see
//! before, it leaves to the interpreter, at the same instruction and with the same values.
//! Results, errors, tracebacks and the fuel count do not depend on what was compiled.
mod flow;
mod gen;
mod host;
mod objs;

use crate::comp::{Op, CONST, GLOBAL};
use crate::sym::Sym;
use crate::val::*;
use crate::vm::{Er, Flow, State, Sure, Vm, R};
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
    pub const MODULE: u8 = 9;
    /// The first counted value.
    pub const STR: u8 = 10;
    pub const BIG: u8 = 11;
    pub const BYTES: u8 = 12;
    pub const LIST: u8 = 13;
    pub const TUPLE: u8 = 14;
    pub const DICT: u8 = 15;
    pub const SET: u8 = 16;
    pub const RANGE: u8 = 17;
    pub const SLICE: u8 = 18;
    pub const FUNC: u8 = 19;
    pub const BOUND: u8 = 20;
    pub const CLASS: u8 = 21;
    pub const INST: u8 = 22;
    pub const ITER: u8 = 23;
    pub const GEN: u8 = 24;
    pub const CELL: u8 = 25;
    pub const OTHER: u8 = 26;
    /// More than one type was seen (or none).
    pub const POLY: u8 = 100;
    /// A value that is not an object now.
    pub const VIRT: u8 = 101;
    /// Results of machine code: an activation left; the types at the entry were others.
    pub const EXIT: u8 = 200;
    pub const REFUSED: u8 = 201;
    pub const YIELDED: u8 = 202;
    /// An exception left the activation; its registers are empty.
    pub const THREW: u8 = 203;
}
const W: u64 = 1 << 63;
pub const W_REFILL: u64 = W | 1 << 62;
pub const W_MAT: u64 = W;
/// `__init__` returned the value in `tmp`, which is not None.
pub const W_BADINIT: u64 = W | 1 << 61;
/// The error at instruction `arg` - 1 of the frame goes to its handler. 0: it is there.
pub const W_CATCH: u64 = W | 3 << 60;
/// The value in `tmp` is raised.
pub const W_RAISE: u64 = W | 5 << 60;
/// The error at instruction `arg` >> 32 (- 1) of the function in unit `arg` leaves it. 0: noted; else it is
/// no exception.
pub const W_THROW: u64 = W | 6 << 60;
/// The truth of the value in `tmp`: 0, 1, or 2: an error.
pub const W_TRUTH: u64 = W | 1 << 60;

/// A value the compiler knows, not only its type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Known {
    No,
    /// A plain function: its code, in the compiler's list.
    Code(u32),
    Native(u64),
    /// A builtin class.
    Class(Sym),
    /// A class of the program: the shape of its new instances.
    User(u32),
    /// An instance with this shape.
    Shape(u32),
    Module(u64),
    /// A method with its object, in the compiler's list.
    Bound(u32),
    /// An iterator object over a list, tuple or range (that tag); looked at again at each use.
    Iter(u8),
}
impl Known {
    pub fn tag(self) -> u8 { match self { Known::No => tag::POLY, Known::Code(_) => tag::FUNC, Known::Native(_) => tag::NFUNC, Known::Class(_) | Known::User(_) => tag::CLASS, Known::Shape(_) => tag::INST, Known::Module(_) => tag::MODULE, Known::Bound(_) => tag::BOUND, Known::Iter(_) => tag::ITER } }
}
/// What compiled code relies on about one name of a class.
#[derive(Clone, Default)]
pub struct Fact { /// A property or another data descriptor may handle the name.
    pub desc: bool, pub setattr: bool, pub getattribute: bool, pub new: bool, pub abstract_: bool, pub meta: bool,
    pub val: Option<Val> }
impl Fact {
    fn of(vm: &Vm, c: &Rc<ClassObj>, n: Sym) -> Fact {
        let f = vm.flags(c);
        Fact { desc: f.desc >> (n & 63) & 1 != 0, setattr: f.setattr, getattribute: f.getattribute, new: f.new, abstract_: f.abstract_, meta: vm.meta_call(c), val: vm.class_get(c, n) }
    }
    /// Plain values of a class are read each time; everything else must stay the same object.
    fn same(&self, o: &Fact) -> bool {
        let plain = |v: &Val| !matches!(v, Val::Func(_) | Val::NMethod(_) | Val::Other(_) | Val::Inst(_));
        (self.desc, self.setattr, self.getattribute, self.new, self.abstract_, self.meta) == (o.desc, o.setattr, o.getattribute, o.new, o.abstract_, o.meta)
            && match (&self.val, &o.val) { (None, None) => true, (Some(a), Some(b)) => plain(a) && plain(b) || ptl_pyjit::words(a) == ptl_pyjit::words(b), _ => false }
    }
}
/// What was seen at one instruction.
#[derive(Default)]
struct Seen { shapes: Vec<u32>, many: bool, right: Vec<u32>, func: Option<Rc<FuncObj>>, class: Option<Rc<ClassObj>>, other: bool, outs: Vec<u8> }
/// The same, as the generator uses it.
#[derive(Clone, Default)]
pub struct Site { pub shapes: Vec<u32>, pub many: bool, /// Shapes of the second operand.
    pub right: Vec<u32>, pub code: Option<u32>, pub class: Option<u32>, pub func: Option<Rc<FuncObj>>, pub outs: Vec<u8> }

/// Where things are inside the objects machine code reads, in bytes.
#[derive(Clone, Copy)]
pub struct At { pub rc: i32, pub vec_ptr: i32, pub vec_len: i32, pub vec_cap: i32, pub list: i32, pub list_flag: i32, pub tuple: i32, pub text: i32, pub func_code: i32, pub iter: i32, pub list_reg: i32, pub func_free: i32, pub func_defs: i32, pub shape: i32, pub inst_reg: i32, pub attrs: i32, pub attr_size: i32, pub attr_key: i32, pub attr_val: i32, pub cell: i32, pub cell_reg: i32, /// Fuel of `min(a, b)` besides its instruction.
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
        // vectors of other items look the same
        for w in [ptl_pyjit::probe_vec::<Rc<CellObj>>()?, ptl_pyjit::probe_vec::<(Sym, Val)>()?] { if (v.ptr, v.len, v.cap) != (w.ptr, w.len, w.cap) { return None } }
        let inside = |cell: *const u8, val: *const u8| (val as usize - cell as usize) as i32;
        let attrs = RefCell::new(Attrs::Vec(Vec::with_capacity(3)));
        let at_attrs = match &*attrs.borrow() { Attrs::Vec(v) => inside((&raw const attrs).cast(), (&raw const *v).cast()), _ => return None };
        let c = CellObj::new(Val::Int(1));
        let at_cell = inside((&raw const c.v).cast(), c.v.as_ptr().cast());
        let defs = RefCell::new(vec![Val::None]);
        let at_defs = inside((&raw const defs).cast(), defs.as_ptr().cast());
        Some(At { list_reg: ListObj::SLOT, func_free: offset_of!(FuncObj, closure) as i32, func_defs: offset_of!(FuncObj, defaults) as i32 + at_defs, shape: offset_of!(InstObj, shape) as i32, inst_reg: InstObj::SLOT, attrs: offset_of!(InstObj, attrs) as i32 + at_attrs, attr_size: std::mem::size_of::<(Sym, Val)>() as i32, attr_key: offset_of!((Sym, Val), 0) as i32, attr_val: offset_of!((Sym, Val), 1) as i32, cell: offset_of!(CellObj, v) as i32 + at_cell, cell_reg: CellObj::SLOT,
            rc: ptl_pyjit::probe_rc()?, vec_ptr: v.ptr, vec_len: v.len, vec_cap: v.cap, list: list + cell, list_flag: list + if cell == 0 { 24 } else { 0 }, tuple: offset_of!(TupObj, v) as i32, text: offset_of!(PStr, s) as i32, func_code: offset_of!(FuncObj, code) as i32, iter: offset_of!(IterObj, k) as i32 + state, extreme: 4 })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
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
    /// A class changed.
    Stale,
}
#[derive(Clone, Copy, Debug)]
pub enum Item { Tag(u8), Range, Count, /// Position of an iterator over a list, whose object is at home.
    Walk, /// `super()` with that number in the compiler's list.
    Super(u32) }
impl Item { fn words(self) -> usize { match self { Item::Tag(t) => (t > tag::NONE) as usize, Item::Range | Item::Count => 3, Item::Walk | Item::Super(_) => 1 } } }
pub struct Exit { pub pc: u32, pub why: Why, pub items: Vec<(u16, Item)>, pub count: Cell<u32>, /// The callee that left is an `__init__`.
    pub init: bool }

type Key = Vec<(u8, u32)>;
struct Unit { /// Iterators that a loop takes apart: register, and tag of the sequence.
    walks: Vec<(u16, u8)>, code: Rc<CodeRt>, gl: Vec<u16>, /// Types of the arguments, and shapes of instances.
    tags: Key, id: Option<FuncId>, at: u64, exits: Vec<Exit>, runs: Cell<u32>, fuel: Cell<u64>, fails: Cell<u32>, refused: Cell<u32>, stub: bool,
    /// Work the interpreter did after code left too early, and the size of the code.
    lost: Cell<i64>, size: i64 }

/// The state of one loop (by the instruction it starts at) or of the function (`FUNC`).
#[derive(Clone, Copy)]
enum Stage { /// Turns (or calls) seen since it got hot or was thrown away.
    Look(u32), Code(u32), Off, /// Another thread compiles it.
    Wait }
/// Turns after which a unit is compiled, when nothing new was seen in the second half of them.
const TURNS: u32 = 6;
/// The longest look, in instructions.
const LOOKS: u32 = 30_000;
/// Instructions to look at before that: a path that is taken now and then should be among them.
const LOOK: u32 = 3000;
const FUNC: u32 = u32::MAX;
/// A generator.
const GENR: u32 = u32::MAX - 1;
pub struct Prof { fb: Vec<[u8; 4]>, bad: Vec<bool>, stage: Vec<(u32, Stage)>, tries: Vec<(u32, u8)>, /// Loops: first instruction, and the one after the last.
    loops: Vec<(u32, u32)>, /// Something new was seen since the last turn, and the turn of each unit where that was.
    news: bool, last: Vec<(u32, u32)> }
pub type ProfCell = RefCell<Option<Box<Prof>>>;
impl Prof {
    fn stage(&self, at: u32) -> Option<Stage> { self.stage.iter().find(|x| x.0 == at).map(|x| x.1) }
    fn set(&mut self, at: u32, s: Stage) { match self.stage.iter_mut().find(|x| x.0 == at) { Some(x) => x.1 = s, None => self.stage.push((at, s)) } }
    /// Another version of the code at `at` may be made.
    fn again(&mut self, at: u32) -> bool { match self.tries.iter_mut().find(|x| x.0 == at) { Some(x) => { x.1 += 1; x.1 < 8 } None => { self.tries.push((at, 1)); true } } }
    /// Count a turn of the loop at `at` (or a call); whether it is time to compile it.
    /// `noted`: instructions seen since the look began.
    fn turn(&mut self, at: u32, noted: u32) -> bool {
        let n = match self.stage(at) { Some(Stage::Look(n)) => n + 1, _ => 1 };
        self.set(at, Stage::Look(n));
        let tries = self.tries.iter().find(|x| x.0 == at).map_or(0, |x| x.1);
        let last = match self.last.iter().position(|x| x.0 == at) { Some(i) => i, None => { self.last.push((at, 0)); self.last.len() - 1 } };
        if std::mem::take(&mut self.news) { for l in &mut self.last { l.1 = match self.stage.iter().find(|x| x.0 == l.0) { Some((_, Stage::Look(n))) => *n, _ => 0 } } }
        if warm() > 0 { if n < 2 << (2 * tries.min(4)) { return false } } else if n < TURNS << (2 * tries.min(4)) || n < 300 && (n < 2 * self.last[last].1 || noted < LOOK) { return false }
        // a loop inside another one that turns, or in a function that is called: the larger unit is
        // better, unless this one goes on for very long
        if at == FUNC || n > 3000 { return true }
        let turns = |x: u32| match self.stage(x) { Some(Stage::Look(n)) => n > 1, _ => false };
        let end = self.loops.iter().find(|l| l.0 == at).map_or(0, |l| l.1);
        !(turns(FUNC) || self.loops.iter().any(|l| l.0 < at && l.1 >= end && turns(l.0)))
    }
}
/// Work in a code object (about one per instruction) before it counts as hot.
pub const HOT: i32 = 6000;
/// To make machine code costs the program's own thread time too (about 0.7 us for each instruction of
/// the intermediate code; the rest is done by other threads). A program that ends soon would never
/// earn that back. So nothing is made in the first `EARLY` steps, and after that one instruction is
/// allowed for every `RATE` steps. (Steps and not a clock: the same program does the same each time.)
const EARLY: i64 = 400_000;
const RATE: i64 = 60;
/// The same between two looks at whether code has arrived.
const WAIT: i32 = 400;
/// Native frames below one entry.
const DEEP: i64 = 500;
const STACK: usize = 1 << 14;
const DUMP: usize = STACK + ptl_pyjit::SPARE;
/// Places on `stack` that an activation takes beside its registers: what leaves with it may need
/// more words than it has registers (a range takes three).
pub const PAD: usize = 8;

/// Everything compiled in one VM.
pub struct Compiler {
    eng: Engine,
    at: At,
    units: Vec<Rc<Unit>>,
    ext: Vec<u64>,
    /// The code objects and constants behind `ext`.
    named: HashMap<(u8, usize, u32), u32>,
    pub keep: Vec<Rc<CodeRt>>,
    vals: Vec<Val>,
    /// Methods with their objects that globals name.
    pub bound: Vec<Val>,
    funcs: HashMap<(usize, Key), u32>,
    /// A function object for each code that a global names.
    samples: HashMap<u32, Rc<FuncObj>>,
    sites: HashMap<(usize, u32), Seen>,
    facts: Vec<(Rc<ClassObj>, Sym, Fact)>,
    /// What `super()` finds: type of the instance, the class it starts after, name.
    aboves: Vec<(Rc<ClassObj>, Rc<ClassObj>, Sym, Option<Val>)>,
    /// Version of the classes the facts were checked for.
    facts_at: u64,
    /// Instructions of intermediate code made so far, for `earned`.
    made: i64,
    /// Goes up when all code is thrown away.
    epoch: u64,
    pub pool: host::Pool,
    /// How the engine enters each compiled function; 0: it cannot.
    entries: Vec<u64>,
    stack: Vec<Val>,
    sp: usize,
    dump: Vec<u64>,
    recs: Vec<Rec>,
    /// The unit that was left too early, and the fuel then.
    left: Option<(Rc<Unit>, u32, i64)>,
    mods: Vec<u64>,
    used: Vec<u32>,
    todo: Vec<(u32, Key)>,
    failed: bool,
    /// Units whose code is not in its place yet.
    young: Vec<u32>,
    /// What other threads compile now.
    pending: Option<Pending>,
    /// (trace) What the interpreter did for machine code.
    slows: HashMap<(u32, u32), u32>,
    sures: HashMap<(u32, u32), u32>,
    sizes: HashMap<String, (usize, usize)>,
    /// How many modules there were at the last look, and whether one of them asks who its caller is.
    callers: (usize, bool),
    /// The class and the type of each `super()` that is no object: see `T::Super`.
    supers: Vec<(Rc<ClassObj>, Rc<ClassObj>)>,
    why: HashMap<(u32, u32), String>,
}
/// One unit (and what it calls) that is compiled while the program goes on. `entry`: how the
/// engine enters a function.
struct Pending { wait: ptl_pyjit::Wait, epoch: u64, co: Rc<CodeRt>, at: u32, unit: u32, entry: Option<FuncId> }
const EXTS: usize = 1 << 12;

impl Compiler {
    fn new() -> Option<Compiler> {
        let at = At::find()?;
        let mut stack = Vec::with_capacity(STACK);
        stack.resize_with(STACK, || Val::Unbound);
        Some(Compiler { eng: Engine::new::<Bridge>()?, at, units: vec![], ext: Vec::with_capacity(EXTS), named: HashMap::new(), slows: HashMap::new(), sures: HashMap::new(), sizes: HashMap::new(), callers: (0, false), supers: vec![], aboves: vec![], why: HashMap::new(), keep: vec![], vals: vec![], bound: vec![], samples: HashMap::new(), sites: HashMap::new(), facts: vec![], facts_at: 0, made: 0, epoch: 0, pool: Default::default(), funcs: HashMap::new(), entries: vec![], stack, sp: 0, dump: vec![0; DUMP], recs: vec![Rec::default(); DEEP as usize + 16], left: None, mods: vec![], used: vec![], todo: vec![], young: vec![], pending: None, failed: false })
    }
    fn extern_word(&mut self, key: (u8, usize, u32), word: u64) -> u32 {
        if let Some(i) = self.named.get(&key) { return *i }
        // (the table must not move)
        if self.ext.len() == EXTS { self.failed = true; return 0 }
        self.ext.push(word);
        self.named.insert(key, self.ext.len() as u32 - 1);
        self.ext.len() as u32 - 1
    }
    pub fn ext_const(&mut self, c: &Rc<CodeRt>, k: u32) -> u32 { self.hold(c); self.extern_word((0, Rc::as_ptr(c) as usize, k), ptl_pyjit::words(&c.consts[k as usize])[1]) }
    /// The word that a function with code `k` holds.
    pub fn ext_code(&mut self, k: u32) -> u32 { let p = Rc::as_ptr(&self.keep[k as usize]) as u64; self.extern_word((1, k as usize, 0), p.wrapping_sub(self.at.rc as u64)) }
    pub fn ext_class(&mut self, vm: &Vm, k: u32) -> u32 {
        let Some(c) = vm.st.shapes.get(k).map(|s| s.class.clone()) else { self.failed = true; return 0 };
        self.extern_word((2, k as usize, 0), (Rc::as_ptr(&c) as u64).wrapping_sub(self.at.rc as u64))
    }
    /// The builtin that global slot `g` of a module falls back to.
    pub fn ext_builtin(&mut self, module: u32, g: u16, word: u64) -> u32 { self.extern_word((3, module as usize, g as u32), word) }
    /// A counted value, kept alive as long as the code.
    pub fn ext_val(&mut self, v: &Val) -> u32 {
        let w = ptl_pyjit::words(v)[1];
        if !self.named.contains_key(&(4, w as usize, 0)) { self.vals.push(v.clone()) }
        self.extern_word((4, w as usize, 0), w)
    }
    /// Where the empty tuple is.
    pub fn empty(&mut self) -> u32 {
        let v = self.vals.iter().find(|v| matches!(v, Val::Tuple(t) if t.v.is_empty())).cloned().unwrap_or_else(|| Val::tuple(vec![]));
        self.ext_val(&v)
    }
    pub fn bound_of(&mut self, v: &Val) -> u32 {
        let w = ptl_pyjit::words(v);
        if let Some(i) = self.bound.iter().position(|x| ptl_pyjit::words(x) == w) { return i as u32 }
        self.bound.push(v.clone());
        self.bound.len() as u32 - 1
    }
    fn hold(&mut self, c: &Rc<CodeRt>) -> u32 {
        if let Some(i) = self.keep.iter().position(|x| Rc::ptr_eq(x, c)) { return i as u32 }
        self.keep.push(c.clone());
        self.keep.len() as u32 - 1
    }
    /// What the code may rely on about name `n` of a class; it is watched from now on.
    pub fn fact(&mut self, vm: &Vm, c: &Rc<ClassObj>, n: Sym) -> Fact {
        if let Some(x) = self.facts.iter().find(|x| x.1 == n && Rc::ptr_eq(&x.0, c)) { return x.2.clone() }
        let f = Fact::of(vm, c, n);
        self.facts.push((c.clone(), n, f.clone()));
        f
    }
    /// What `super(cls, x).n` finds for an `x` of class `ty`; it is watched from now on.
    pub fn above(&mut self, vm: &Vm, ty: &Rc<ClassObj>, cls: &Rc<ClassObj>, n: Sym) -> Option<Val> {
        if let Some(x) = self.aboves.iter().find(|x| x.2 == n && Rc::ptr_eq(&x.0, ty) && Rc::ptr_eq(&x.1, cls)) { return x.3.clone() }
        // (the class itself is watched too, so that a change is seen)
        for k in ty.mro.iter().filter(|k| !k.builtin) { self.fact(vm, k, n); }
        let v = vm.super_get(ty, cls, n);
        self.aboves.push((ty.clone(), cls.clone(), n, v.clone()));
        v
    }
    /// Whether nothing but `object` is left for `super(cls, x).__init__`.
    pub fn plain_init(&mut self, vm: &Vm, ty: &Rc<ClassObj>, cls: &Rc<ClassObj>) -> bool {
        self.above(vm, ty, cls, crate::sym::s::__init__).is_none() && ty.native == Bt::Object
    }
    pub fn super_of(&mut self, cls: &Rc<ClassObj>, ty: &Rc<ClassObj>) -> u32 {
        if let Some(i) = self.supers.iter().position(|x| Rc::ptr_eq(&x.0, cls) && Rc::ptr_eq(&x.1, ty)) { return i as u32 }
        self.supers.push((cls.clone(), ty.clone()));
        self.supers.len() as u32 - 1
    }
    pub fn func_of(&self, k: u32) -> Option<Rc<FuncObj>> { self.samples.get(&k).cloned() }
    pub fn use_module(&mut self, m: u32) { if !self.used.contains(&m) { self.used.push(m) } }
    /// Throw all code away. What runs now sees `epoch` and leaves.
    fn reset(&mut self) {
        self.epoch += 1;
        self.facts.clear();
        self.aboves.clear();
        self.funcs.clear();
        self.entries.clear();
        for k in &self.keep { k.gen_unit.set(0) }
        for k in &self.keep { if let Some(p) = &mut *k.prof.borrow_mut() { for s in &mut p.stage { if matches!(s.1, Stage::Code(_) | Stage::Wait) { s.1 = Stage::Look(3) } } } }
    }
    /// The compiled function for `co` and arguments of these types.
    pub fn callee_of(&mut self, co: &Rc<CodeRt>, tags: &[(u8, u32)]) -> Option<objs::Callee> {
        let code = co.code();
        if !fits(co) || (code.npos + code.nkwonly + code.vararg as u16 + code.kwarg as u16) as usize != tags.len() || code.nregs as usize * 16 > STACK { return None }
        if !co.prof.borrow().as_ref().is_some_and(|p| p.fb[0][0] != 0) { return None }
        let u = self.func(co, tags)?;
        let u = &self.units[u as usize];
        if u.stub { return None }
        Some(objs::Callee { id: u.id?, regs: code.nregs + PAD as u16, func: None, extra: false })
    }
    /// Parameters of the machine code of a function.
    fn params(co: &CodeRt, tags: &[(u8, u32)]) -> Vec<types::Type> {
        let me = (co.code().nfree > 0).then_some(types::I64);
        std::iter::once(types::I64).chain(me).chain(tags.iter().flat_map(|t| match t.0 { tag::FLOAT => vec![types::F64], tag::POLY => vec![types::I64; 2], _ => vec![types::I64] })).collect()
    }
    /// The unit of a function, declared now and compiled soon.
    fn func(&mut self, co: &Rc<CodeRt>, tags: &[(u8, u32)]) -> Option<u32> {
        let key = (Rc::as_ptr(co) as usize, tags.to_vec());
        if let Some(u) = self.funcs.get(&key) { return Some(*u) }
        if self.units.len() > 2000 { return None }
        let s = self.eng.signature(&Self::params(co, tags), &[types::I64; 2]);
        let id = self.eng.declare(&s)?;
        self.hold(co);
        let u = self.units.len() as u32;
        self.units.push(Rc::new(Unit { walks: vec![], code: co.clone(), gl: vec![], tags: tags.to_vec(), id: Some(id), at: 0, exits: vec![], runs: Cell::new(0), fuel: Cell::new(0), fails: Cell::new(0), refused: Cell::new(0), stub: false, lost: Cell::new(0), size: 0 }));
        self.funcs.insert(key, u);
        self.todo.push((u, tags.to_vec()));
        Some(u)
    }
    /// Generate what is waiting.
    fn prepare(&mut self, vm: &mut Vm) -> Result<(), String> {
        while let Some((u, tags)) = self.todo.pop() {
            let co = self.units[u as usize].code.clone();
            let id = self.units[u as usize].id.ok_or("no id")?;
            let mut start: Vec<Rs> = tags.iter().map(|&(t, k)| if t == tag::POLY { Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: t, known: Known::No } } else { Rs { t: T::Tag(t), dirty: true, heapy: false, pinned: t >= tag::STR, pred: t, known: if k == 0 { Known::No } else if t == tag::CLASS { Known::User(k) } else { Known::Shape(k) } } }).collect();
            // a local that may be read before it has a value is empty
            let live = flow::Live::new(co.code());
            for r in start.len()..co.code().nregs as usize { start.push(if live.at(0, r) { Rs { t: T::Tag(tag::UNB), dirty: true, pred: tag::UNB, ..DEAD } } else { DEAD }) }
            let ok = if over() { Err("over the limit".into()) } else { self.generate(vm, &co, u, Some(id), 0, co.ops().len(), start.clone(), false) };
            if let Err(e) = ok {
                if trace() { eprintln!("[jit] function {} not compiled: {e}", co.code().qualname) }
                self.generate(vm, &co, u, Some(id), 0, co.ops().len(), start, true)?;
            }
        }
        if self.failed { return Err("too many constants".into()) }
        Ok(())
    }
    /// Compile what `prepare` made: here and now, or on other threads (then the answer is `None`).
    fn compile(&mut self, co: &Rc<CodeRt>, at: u32, unit: u32, entry: Option<FuncId>) -> Option<Result<(), String>> {
        if apart() {
            if let Some(wait) = self.eng.start() { self.pending = Some(Pending { wait, epoch: self.epoch, co: co.clone(), at, unit, entry }); return None }
        }
        let r = self.eng.finish();
        Some(self.settle(r, unit, entry))
    }
    /// The code is in its place (or not): the units can run.
    fn settle(&mut self, r: Result<(), String>, unit: u32, entry: Option<FuncId>) -> Result<(), String> {
        let young = std::mem::take(&mut self.young);
        if r.is_err() { self.reset(); return r }
        for u in young { if let Some(u) = Rc::get_mut(&mut self.units[u as usize]) { if let Some(id) = u.id { u.at = self.eng.address(id) } } }
        if let Some(e) = entry { let at = self.eng.address(e); let i = unit as usize; if self.entries.len() <= i { self.entries.resize(i + 1, 0) } self.entries[i] = at; }
        Ok(())
    }
    /// What was generated goes: nothing may call it.
    fn give_up(&mut self) {
        self.eng.clear();
        self.todo.clear();
        let young = std::mem::take(&mut self.young);
        self.funcs.retain(|_, u| !young.contains(u) && self.units[*u as usize].at != 0);
    }
    /// Take the code that other threads made, if there is some. `false`: it is not ready.
    fn arrive(&mut self) -> bool {
        let Some(p) = &mut self.pending else { return true };
        let Some(r) = p.wait.ready() else { return false };
        let Some(p) = self.pending.take() else { return true };
        if p.epoch != self.epoch { self.young.clear(); return true }
        let t0 = std::time::Instant::now();
        let r = r.and_then(|parts| self.eng.install(parts));
        let r = self.settle(r, p.unit, p.entry);
        if trace() { eprintln!("[jit] {} at {}: the code is here ({r:?}, {:?})", p.co.code().qualname, p.at as i32, t0.elapsed()) }
        if let Some(q) = &mut *p.co.prof.borrow_mut() { q.set(p.at, if r.is_ok() { Stage::Code(p.unit) } else { Stage::Off }) }
        if p.at == GENR && r.is_ok() { p.co.gen_unit.set(p.unit + 1) }
        true
    }
    /// Generate and compile one unit. `stub`: only the way back to the interpreter.
    #[allow(clippy::too_many_arguments)]
    fn generate(&mut self, vm: &mut Vm, co: &Rc<CodeRt>, unit: u32, id: Option<FuncId>, lo: usize, hi: usize, mut start: Vec<Rs>, stub: bool) -> Result<(), String> {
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
        let m = &vm.st.mods[co.module as usize];
        let words: Vec<u64> = gl.iter().map(|g| ptl_pyjit::words(&m.b[*g as usize])[1]).collect();
        let vals: Vec<(Val, bool)> = gl.iter().map(|g| { let v = &m.g[*g as usize]; if v.unbound() { (m.b[*g as usize].clone(), true) } else { (v.clone(), false) } }).collect();
        let now: Vec<(u8, Known)> = vals.iter().map(|(v, builtin)| (if *builtin { tag::UNB } else { v.tag() }, match v {
            Val::Func(f) => { let k = self.hold(&f.code); self.samples.insert(k, f.clone()); Known::Code(k) }
            Val::NFunc(i) => Known::Native(*i),
            Val::Module(i) => Known::Module(*i),
            Val::Bound(_) => Known::Bound(self.bound_of(v)),
            Val::Class(c) if *builtin && c.builtin => Known::Class(c.sym),
            Val::Class(c) if !c.builtin => match vm.st.shapes.root(c) { 0 => Known::No, k => Known::User(k) },
            _ => Known::No,
        })).collect();
        for (t, k) in &now {
            let t = *t;
            start.push(if id.is_some() || c.is_gen && lo == 0 && hi == n { Rs { t: T::Any, dirty: false, heapy: true, pinned: false, pred: t, known: Known::No } } else { Rs { t: T::Tag(t), dirty: false, heapy: t >= tag::STR, pinned: false, pred: t, known: *k } });
        }
        self.use_module(co.module);
        let me = Rc::as_ptr(co) as usize;
        let mut sites = HashMap::new();
        for pc in lo..hi {
            let Some(x) = self.sites.get(&(me, pc as u32)) else { continue };
            let (func, class) = (x.func.clone().filter(|_| !x.other), x.class.clone().filter(|_| !x.other));
            let site = Site { shapes: x.shapes.clone(), many: x.many, right: x.right.clone(), outs: x.outs.iter().map(|t| if *t == 0 || *t == 255 { tag::POLY } else { *t - 1 }).collect(), code: None, class: class.map(|c| vm.st.shapes.root(&c)).filter(|k| *k != 0), func };
            sites.insert(pc as u32, site);
        }
        for x in sites.values_mut() { if let Some(f) = &x.func { x.code = Some(self.hold(&f.code)) } }
        let free = (id.is_some() && c.nfree > 0).then_some((c.free_base, c.nfree));
        let sig = match id { Some(_) => { let tags = self.units[unit as usize].tags.clone(); self.eng.signature(&Self::params(co, &tags), &[types::I64; 2]) } None => self.eng.entry_signature().ok_or("closed")? };
        let yields = if id.is_none() && lo == 0 && c.is_gen && hi == n { c.ops.iter().enumerate().filter(|(i, o)| matches!(o, Op::Yield { .. }) && fb[*i][0] != 0).map(|(i, _)| { leaders[i + 1] = true; let live = flow::Live::new(c); (i, start.iter().enumerate().map(|(r, s)| if r >= c.nregs as usize || live.at(i + 1, r) { *s } else { Rs { heapy: true, ..DEAD } }).collect(), true) }).collect() } else { vec![] };
        let mut plan = Plan { yields, afresh: false, code: co.clone(), live: flow::Live::new(c), func: id.is_some(), lo, hi, gl, gnow: now, gword: words, fb, bad, start, assume: Default::default(), params: if id.is_some() { self.units[unit as usize].tags.len() } else { 0 }, unit, leaders, sites, free };
        let t0 = std::time::Instant::now();
        for turn in 0..24 {
            if std::mem::take(&mut plan.afresh) { plan.assume.clear() }
            let mut f = self.eng.function(sig.clone());
            let mut fcx = FunctionBuilderContext::new();
            let r = Gen::new(FunctionBuilder::new(&mut f, &mut fcx), self, vm, &mut plan).and_then(Gen::unit);
            let exits = match r { Ok(Some(x)) => x, Ok(None) => continue, Err(Bail(m)) => return Err(m.into()) };
            if std::env::var_os("PTL_PYJIT_IR").is_some() { eprintln!("{}", f.display()) }
            let id = match id { Some(i) => i, None => self.eng.declare(&sig).ok_or("declare")? };
            let t1 = t0.elapsed();
            let (ni, nb) = (f.dfg.num_insts(), f.dfg.num_blocks());
            self.made += ni as i64;
            self.eng.define(id, f);
            self.young.push(unit);
            if trace() { eprintln!("[jit]   {} {}..{}: {} turns, {ni} insts, {nb} blocks, {} exits, {} versions of {} blocks, build {t1:?}", c.qualname, lo, hi, turn + 1, exits.len(), plan.assume.values().map(Vec::len).sum::<usize>(), plan.assume.len()) }
            let u = self.units.get_mut(unit as usize).and_then(Rc::get_mut).ok_or("unit in use")?;
            u.exits = exits;
            u.id = Some(id);
            u.gl = plan.gl;
            u.stub = stub;
            u.size = ni as i64;
            return Ok(());
        }
        Err("types do not settle".into())
    }
    /// A function the engine can call with the words of the arguments at `base`.
    fn entry(&mut self, u: u32) -> Option<FuncId> {
        let (id, ps) = { let u = &self.units[u as usize]; (u.id?, Self::params(&u.code, &u.tags)) };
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
        for (i, t) in ps[1..].iter().enumerate() { args.push(b.ins().load(*t, ptl_pyjit::ir::MemFlagsData::trusted(), base, i as i32 * 8)) }
        let fr = self.eng.import(id, b.func)?;
        let c = b.ins().call(fr, &args);
        let (t, v) = (b.inst_results(c)[0], b.inst_results(c)[1]);
        b.ins().store(ptl_pyjit::ir::MemFlagsData::trusted(), t, ctx, off::TMP);
        b.ins().store(ptl_pyjit::ir::MemFlagsData::trusted(), v, ctx, off::TMP + 8);
        b.ins().return_(&[t]);
        b.seal_all_blocks();
        self.eng.seal(b);
        self.eng.define(me, f);
        Some(me)
    }
}

/// Print what is compiled and why code leaves (for development).
impl Drop for Compiler {
    fn drop(&mut self) {
        if !trace() { return }
        let mut v: Vec<_> = self.sizes.iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(x.1.1));
        for (k, (n, i)) in v.into_iter().take(14) { eprintln!("[size] {i} insts for {n} {k}: {} each", i / n) }
        for (what, of) in [("slow", &self.slows), ("sure", &self.sures)] {
        let mut v: Vec<_> = of.iter().collect();
        v.sort_by_key(|x| std::cmp::Reverse(*x.1));
        for ((u, pc), n) in v.into_iter().take(12) { let c = self.units[*u as usize].code.clone(); let c = c.code(); eprintln!("[{what}] {n} times {} {pc} {:?} line {} [{}]", c.qualname, c.ops[*pc as usize], c.lines[*pc as usize].0, self.why.get(&(*u, *pc)).map_or("", |s| s)) }
        }
    }
}
pub fn trace() -> bool { static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var_os("PTL_PYJIT_TRACE").is_some()) }
/// `PTL_PYJIT_MAX=n`: compile only the first `n` units (to find a fault).
fn over() -> bool {
    static T: std::sync::OnceLock<Option<i64>> = std::sync::OnceLock::new();
    static N: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    T.get_or_init(|| std::env::var("PTL_PYJIT_MAX").ok()?.parse().ok()).is_some_and(|m| N.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= m)
}
/// Heat of new code: `PTL_PYJIT_HOT=n` leaves only `n` to go (to test the compiler with short programs).
pub fn warm() -> i32 { static T: std::sync::OnceLock<i32> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var("PTL_PYJIT_HOT").ok().and_then(|v| v.parse::<i32>().ok()).map_or(0, |n| HOT - n)) }
/// Whether other threads compile (`PTL_PYJIT_SYNC=1`, and tests with a low heat: no).
fn apart() -> bool { static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var_os("PTL_PYJIT_SYNC").is_none() && warm() == 0) }
/// `PTL_PYJIT=0` turns the compiler off (to compare).
pub fn enabled() -> bool { static T: std::sync::OnceLock<bool> = std::sync::OnceLock::new(); *T.get_or_init(|| std::env::var("PTL_PYJIT").map_or(true, |v| v != "0")) }

/// Code whose registers and names nobody can see from outside while it runs.
fn compilable(co: &CodeRt) -> bool {
    let c = co.code();
    !co.unit.finalize && !c.is_class && c.nregs < 400 && c.ops.len() < 6000 && !c.ops.iter().any(|o| matches!(o, Op::LoadLocals { .. } | Op::LoadName { .. } | Op::StoreName { .. } | Op::DelName { .. } | Op::ImportStar { .. }))
}

/// Functions that can be compiled as a whole.
fn fits(co: &CodeRt) -> bool { let c = co.code(); compilable(co) && !(c.is_gen || c.is_async) }

/// What machine code can ask while it runs in a frame.
struct Bridge<'a, 'h> { vals: Vec<(u16, Away)>, epoch: u64, vm: &'a mut Vm<'h>, f: Option<&'a mut Box<Frame>>, base: u64, err: Option<Box<Er>>, push: Option<Box<Frame>>, pc: usize, up: Option<&'a Frame> }

impl Back for Bridge<'_, '_> {
    type Val = Val;
    fn call(&mut self, ctx: &mut Ctx, what: u64, base: u64, arg: u64) -> u64 {
        let saved = self.enter(ctx);
        let r = if what == W_REFILL { match self.vm.refill() { Ok(()) => 0, Err(e) => { self.err = Some(e); self.pc = usize::MAX; 2 } } } else if what == W_TRUTH {
            let v: Val = ctx.take();
            let held = self.handling();
            let r = self.vm.truth(&v);
            self.vm.st.outer.truncate(held);
            match r { Ok(b) => b as u64, Err(e) => { self.err = Some(e); self.pc = usize::MAX; 2 } }
        } else if what == W_BADINIT {
            let v: Val = ctx.take();
            let t = self.vm.type_name(&v);
            self.err = Some(self.vm.error(crate::sym::s::TypeError, &format!("__init__() should return None, not '{t}'")));
            self.pc = usize::MAX;
            2
        } else if what == W_CATCH {
            match (self.err.take(), &mut self.f) {
                (Some(e), Some(f)) if matches!(*e, Er::Exc(_)) => {
                    f.pc = if self.pc == usize::MAX { arg as usize } else { self.pc };
                    match self.vm.unwind(f, e, 0) { Ok(_) => 0, Err(e) => { self.err = Some(e); 2 } }
                }
                (e, _) => { self.err = e; 2 }
            }
        } else if what == W_RAISE {
            let v: Val = ctx.take();
            self.pc = usize::MAX;
            let held = self.handling();
            let e = self.vm.make_exc(&v);
            self.vm.st.outer.truncate(held);
            self.err = Some(match e { Ok(e) => { if let Some(f) = self.f.as_deref().map(|f| &**f).or(self.up) { self.vm.set_context(&e, f) } Box::new(Er::Exc(e)) } Err(e) => e });
            2
        } else if what == W_THROW {
            let code = self.vm.st.jit.as_ref().map(|c| c.units[arg as u32 as usize].code.clone());
            match (self.err.take(), code, self.f.as_deref().map(|f| &**f).or(self.up)) {
                (Some(mut e), Some(co), Some(f)) if matches!(*e, Er::Exc(_)) => {
                    let pc = if self.pc == usize::MAX { (arg >> 32) as usize } else { self.pc };
                    self.pc = usize::MAX;
                    self.vm.mark(&mut e, &co, pc.saturating_sub(1), f);
                    self.err = Some(e);
                    self.clear(base, co.code().nregs as usize);
                    0
                }
                (e, _, _) => { self.err = e; 2 }
            }
        } else if what & W != 0 && arg >> 32 & 255 == 3 {
            let me: Val = ctx.take();
            if let Some((cls, ty)) = self.vm.st.jit.as_ref().map(|c| c.supers[(arg >> 40) as usize].clone()) { let v = Val::other(Other::Super { cls, me, ty }); if let Some(s) = Self::slot(self.vm, &mut self.f, self.base, base, arg & 0xffff_ffff, (what & !W) as usize) { *s = v } }
            0
        } else if what & W != 0 { self.make(what & !W, arg >> 32, base, arg & 0xffff_ffff, ctx.tmp); 0 } else {
            if arg != 0 { self.send_home(what >> 32, arg as usize - 1, base, ctx.dump) }
            let held = self.handling();
            let r = self.one(what as u32 as usize, (what >> 32) as usize, base);
            self.vm.st.outer.truncate(held);
            r
        };
        self.leave(ctx, saved);
        r
    }
    #[inline]
    fn leaf<const I: usize>(&mut self, ctx: &mut Ctx, w: u64, a: &Val, b: &Val, c: &Val) -> u64 { self.do_leaf::<I>(ctx, w, a, b, c) }
    fn native(&mut self, ctx: &mut Ctx, what: u64, args: &[Val]) -> u64 {
        // (these run Python code)
        if let (host::nat::GEN, Some(Val::Gen(g))) = (what & 255 << 56, args.first()) { if let Some(r) = self.gen_here(ctx, g) { return r } }
        if what & 255 << 56 == host::nat::OP { return self.sure(ctx, what, args) }
        if matches!(what & 255 << 56, host::nat::REST | host::nat::GEN) {
            let (s, held) = (self.enter(ctx), self.handling());
            let r = self.do_native(ctx, what, args);
            self.vm.st.outer.truncate(held);
            self.leave(ctx, s);
            return r;
        }
        self.do_native(ctx, what, args)
    }
    #[inline]
    fn free(&mut self, v: Val) { self.vm.free_value(v) }
}
impl Bridge<'_, '_> {
    /// Tell the engine which exception the frames around this code handle, before it runs Python
    /// code. The length `outer` had.
    fn handling(&mut self) -> usize {
        let n = self.vm.st.outer.len();
        let e = self.f.as_deref().and_then(|f| f.excs.last()).or_else(|| self.up.and_then(|f| f.excs.last())).cloned();
        if let Some(e) = e { let at = self.vm.st.frames.len(); self.vm.st.outer.push((at, e)) }
        n
    }
    /// One instruction without a frame, on its operands. The answer is that of `one`.
    fn sure(&mut self, ctx: &mut Ctx, what: u64, args: &[Val]) -> u64 {
        let (unit, pc) = ((what >> 32) as usize & 0x7f_ffff, what as u32 as usize);
        let Some(co) = self.vm.st.jit.as_ref().and_then(|c| c.units.get(unit)).map(|u| u.code.clone()) else { return 3 };
        if trace() { if let Some(c) = self.vm.st.jit.as_mut() { *c.sures.entry((unit as u32, pc as u32)).or_default() += 1 } }
        let saved = self.enter(ctx);
        let held = self.handling();
        let r = if self.vm.st.nest > 5000 || ptl_rt::stack::low(900 << 10) { Ok(Sure::Frame) } else if what & host::nat::HELD != 0 {
            let own = args.to_vec();
            self.vm.nested(|vm| vm.sure(&co, co.ops()[pc], &own))
        } else { self.vm.nested(|vm| vm.sure(&co, co.ops()[pc], args)) };
        self.vm.st.outer.truncate(held);
        let r = match r {
            Ok(Sure::Val(v)) => { ctx.give(0, v); 0 }
            Ok(Sure::Two(x, y)) => { ctx.give(0, x); ctx.give(1, y); 0 }
            Ok(Sure::Next) => 0,
            Ok(Sure::Jump) => 1,
            // (it was not charged for yet)
            Ok(Sure::Frame) => { self.vm.st.fuel += 1; self.pc = pc; 3 }
            Err(e) => { self.err = Some(e); self.pc = usize::MAX; 2 }
        };
        self.leave(ctx, saved);
        r
    }
    /// A compiled function ends: its registers let go of what they hold.
    fn clear(&mut self, base: u64, n: usize) {
        for i in 0..n {
            let Some(c) = self.vm.st.jit.as_mut() else { return };
            let at = (base - c.stack.as_ptr() as u64) as usize / 16 + i;
            let v = c.stack.get_mut(at).map(std::mem::take).unwrap_or_default();
            if v.tag() >= tag::STR && host::last(&v) { self.vm.free_value(v) }
        }
    }
    /// Machine code wants the next value of a generator that has machine code too: that goes on in
    /// the same context. 0: the value is in `tmp`.
    fn gen_here(&mut self, ctx: &mut Ctx, g: &Rc<GenObj>) -> Option<u64> {
        let n = g.code.gen_unit.get();
        if n == 0 || g.state.get() != GenState::Suspended || g.sub.get() || ctx.stale != 0 || ctx.depth >= ctx.limit || ptl_rt::stack::low((300 << 10) + ptl_pyjit::FRAME) { return None }
        let st = &self.vm.st;
        let c = st.jit.as_ref()?;
        if c.epoch != self.epoch || c.facts_at != st.facts || st.prof.is_some() { return None }
        let at = c.units.get(n as usize - 1)?.at;
        let mut f = g.frame.borrow_mut().take()?;
        g.state.set(GenState::Running);
        ctx.depth += 1;
        ctx.tmp[0] = f.pc as u64;
        let (base, fuel, sp) = (f.regs.as_mut_ptr() as u64, ctx.fuel, ctx.sp);
        let mut b = Bridge { vals: vec![], epoch: self.epoch, vm: self.vm, f: Some(&mut f), base, err: None, push: None, pc: usize::MAX, up: None };
        let r = Engine::run(at, ctx, &mut b, base);
        let out = (b.err, b.push, b.pc);
        ctx.depth -= 1;
        if r == tag::YIELDED as u64 || r == tag::REFUSED as u64 {
            let y = r == tag::YIELDED as u64;
            if y { f.pc = ctx.tmp[2] as usize }
            *g.frame.borrow_mut() = Some(f);
            g.state.set(GenState::Suspended);
            return y.then_some(0);
        }
        ctx.sp = sp;
        let unit = self.vm.st.jit.as_ref()?.units[n as usize - 1].clone();
        let s = self.enter(ctx);
        let r = self.vm.gen_left(g, f, &unit, ctx, (fuel - ctx.fuel).max(0) as u64, out);
        if let Some(c) = &mut self.vm.st.jit { ctx.rec = c.recs.as_mut_ptr() as u64; ctx.dump = c.dump.as_mut_ptr() as u64 }
        ctx.fuel = self.vm.st.fuel;
        let r = match r { Ok(Some(v)) => { ctx.give(0, v); 0 } Ok(None) => 3, Err(e) => self.outcome(ctx, Err(e)) };
        self.leave(ctx, s);
        Some(r)
    }
    /// The engine may run Python code now, and machine code inside it.
    fn enter(&mut self, ctx: &mut Ctx) -> (usize, usize) {
        self.vm.st.fuel = ctx.fuel;
        let depth = std::mem::replace(&mut self.vm.st.depth, ctx.depth as usize);
        // machine code that starts inside this call has the rest of the stack
        (depth, self.vm.st.jit.as_mut().map_or(0, |c| { let at = (ctx.sp - c.stack.as_ptr() as u64) as usize / 16; std::mem::replace(&mut c.sp, at) }))
    }
    fn leave(&mut self, ctx: &mut Ctx, (depth, sp): (usize, usize)) {
        if let Some(c) = &mut self.vm.st.jit { c.sp = sp }
        self.vm.st.depth = depth;
        ctx.fuel = self.vm.st.fuel;
        self.vm.jit_globals();
        self.vm.jit_facts();
        // (new modules may have moved the table)
        if let Some(c) = &mut self.vm.st.jit { ctx.globals = c.mods.as_mut_ptr() as u64; ctx.stale = (c.epoch != self.epoch) as u64 }
        // (`sys.setrecursionlimit`; a higher one counts from the next entry on)
        ctx.limit = ctx.limit.min(self.vm.st.limit as i64);
    }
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
    /// Put the values machine code left in the dump area where they belong.
    fn send_home(&mut self, unit: u64, exit: usize, base: u64, dump: u64) {
        let Some(c) = self.vm.st.jit.as_ref() else { return };
        let u = c.units[unit as usize].clone();
        let at = (dump - c.dump.as_ptr() as u64) as usize / 8;
        // references first: what a home releases may be what another value borrows
        let mut vals = std::mem::take(&mut self.vals);
        values(&u.exits[exit].items, &c.dump[at..], &c.supers, &mut vals);
        for (l, v) in vals.drain(..) { if let Some(s) = Self::slot(self.vm, &mut self.f, self.base, base, unit, l as usize) { place(s, v) } }
        self.vals = vals;
    }
    /// Make the object of a range or a range iterator.
    fn make(&mut self, l: u64, kind: u64, base: u64, unit: u64, w: [u64; 4]) {
        let [a, b, c] = [w[0] as i64, w[1] as i64, w[2] as i64];
        if kind == 2 { if let Some(s) = Self::slot(self.vm, &mut self.f, self.base, base, unit, l as usize) { place(s, Away::Walk(w[0] as usize)) } return }
        let v = if kind == 1 { Val::iter(It::Range(a, c, b)) } else { Val::Range(Rc::new(RangeObj { start: a, stop: b, step: c })) };
        // (the unit is not in the table yet only while it is compiled)
        if let Some(s) = Self::slot(self.vm, &mut self.f, self.base, base, unit, l as usize) { *s = v }
    }
    /// A call of a builtin that looks at the frame (`locals()`): the interpreter does it, with
    /// everything in place.
    fn frame_func(&mut self, pc: usize, unit: usize, base: u64) -> bool {
        let Some(c) = self.vm.st.jit.as_ref() else { return false };
        let Some(Op::Call { s, .. } | Op::CallKw { s, .. } | Op::CallEx { f: s, .. }) = c.units[unit].code.ops().get(pc).copied() else { return false };
        let v = Self::slot(self.vm, &mut self.f, self.base, base, unit as u64, s as usize);
        matches!(v, Some(Val::NFunc(i)) if *i < crate::builtins::FRAME_FUNCS as u64)
    }
    /// An instruction entered function `nf`, which has no machine code: the interpreter runs it to
    /// its end, and machine code goes on. Where that would show (who the caller is) or the stack is
    /// short, machine code leaves instead.
    fn inside(&mut self, mut nf: Box<Frame>, unit: usize, base: u64) -> u64 {
        let shows = nf.gen.is_some() || !matches!(nf.ret, Ret::Reg(_) | Ret::Init(..));
        if shows || self.vm.names_callers() || self.vm.st.nest > 5000 || ptl_rt::stack::low(900 << 10) { self.push = Some(nf); return 3 }
        let ret = std::mem::replace(&mut nf.ret, Ret::Entry);
        let callee = self.vm.st.jit.as_ref().and_then(|c| match c.units[unit].code.ops().get(self.pc.wrapping_sub(1)) { Some(Op::CallEx { f: r, .. } | Op::Call { s: r, .. } | Op::CallKw { s: r, .. }) => Some(*r), _ => None }).and_then(|r| {
            let l = if r < CONST { r as usize } else { let c = self.vm.st.jit.as_ref()?; let u = &c.units[unit]; u.code.code().nregs as usize + u.gl.iter().position(|g| r >= GLOBAL && *g == r - GLOBAL)? };
            match Self::slot(self.vm, &mut self.f, self.base, base, unit as u64, l) { Some(Val::Func(f)) => Some(f.clone()), _ => None }
        });
        let mut r = self.vm.nested(|vm| match vm.hot_frame(nf, callee.as_ref()) { Ok(r) => r, Err(nf) => vm.run(nf) });
        if self.vm.st.fin && has_final() && r.is_ok() { if let Err(e) = self.vm.finalize() { r = Err(e) } }
        let r = match (r, ret) {
            (Ok(v), Ret::Reg(d)) => Ok((d, v)),
            (Ok(Val::None), Ret::Init(d, me)) => Ok((d, me)),
            (Ok(v), _) => { let t = self.vm.type_name(&v); Err(self.vm.error(crate::sym::s::TypeError, &format!("__init__() should return None, not '{t}'"))) }
            (Err(e), _) => Err(e),
        };
        match r {
            Ok((d, v)) => {
                if d < CONST { if let Some(s) = Self::slot(self.vm, &mut self.f, self.base, base, unit as u64, d as usize) { *s = v } } else if let Some(m) = self.vm.st.jit.as_ref().map(|c| c.units[unit].code.module as usize) { self.vm.st.mods[m].g[(d - GLOBAL) as usize] = v }
                0
            }
            Err(e) => { self.err = Some(e); 2 }
        }
    }
    /// One instruction in the interpreter. 0: go on, 1: jumped, 2: an error, 3: elsewhere.
    fn one(&mut self, pc: usize, unit: usize, base: u64) -> u64 {
        if trace() { if let Some(c) = self.vm.st.jit.as_mut() { *c.slows.entry((unit as u32, pc as u32)).or_default() += 1 } }
        let own = base == self.base;
        let r;
        let at;
        if self.frame_func(pc, unit, base) { self.pc = pc; return 3 }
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
            Ok(Flow::Push(nf)) => self.inside(nf, unit, base),
            Ok(_) => 3,
            Err(e) => { self.err = Some(e); 2 }
        }
    }
}

/// A value on its way home.
enum Away { Val(Val), Walk(usize) }
/// The values of `items`, from the words in `dump`.
fn values(items: &[(u16, Item)], dump: &[u64], supers: &[(Rc<ClassObj>, Rc<ClassObj>)], out: &mut Vec<(u16, Away)>) {
    let mut at = 0;
    let mut word = || { at += 1; dump[at - 1] };
    for (l, k) in items {
        let v = match k {
            Item::Tag(t) => match *t {
                tag::UNB => Val::Unbound, tag::NONE => Val::None, tag::BOOL => Val::bool(word() != 0), tag::INT => Val::Int(word() as i64), tag::FLOAT => Val::Float(Real::from_bits(word())),
                t => ptl_pyjit::copy_of(t, word()),
            },
            Item::Range => { let (a, b, s) = (word() as i64, word() as i64, word() as i64); Val::Range(Rc::new(RangeObj { start: a, stop: b, step: s })) }
            Item::Count => { let (a, n, s) = (word() as i64, word() as i64, word() as i64); Val::iter(It::Range(a, s, n)) }
            Item::Super(i) => { let (cls, ty) = supers[*i as usize].clone(); Val::other(Other::Super { cls, me: ptl_pyjit::copy_of(tag::INST, word()), ty }) }
            Item::Walk => { out.push((*l, Away::Walk(word() as usize))); continue }
        };
        out.push((*l, Away::Val(v)));
    }
}
fn place(s: &mut Val, v: Away) {
    match v {
        Away::Val(v) => *s = v,
        Away::Walk(n) => *s = match std::mem::take(s) { Val::List(l) => Val::iter(It::List(l, n)), Val::Tuple(l) => Val::iter(It::Tuple(l, n)), v => v },
    }
}

/// Whose the outermost activation is that left: a loop in a frame, a function that a frame called, or
/// one that native code called.
#[derive(Clone, Copy, PartialEq)]
enum Outer { Own, Call, Entry }
/// What a look at hot code led to.
pub enum Hot { /// Go on in the interpreter.
    On, /// The frame changed (or the mode of the interpreter): start again from it.
    Moved, Flow(Flow) }

impl<'h> Vm<'h> {
    /// Tell machine code where the globals are now.
    fn jit_globals(&mut self) {
        let st = &mut self.st;
        let Some(c) = &mut st.jit else { return };
        // (an import made a module that the code of a new unit uses already)
        if c.mods.len() < st.mods.len() { c.mods.resize(st.mods.len(), 0) }
        for m in &c.used { let p = st.mods[*m as usize].g.as_mut_ptr() as u64; c.mods[*m as usize] = p }
    }
    /// Throw the code away when a class it relies on changed.
    #[inline]
    fn jit_facts(&mut self) { if self.st.jit.as_ref().is_some_and(|c| c.facts_at != self.st.facts) { self.check_facts() } }
    #[cold]
    fn check_facts(&mut self) {
        let Some(mut c) = self.st.jit.take() else { return };
        c.facts_at = self.st.facts;
        let above = |x: &(Rc<ClassObj>, Rc<ClassObj>, Sym, Option<Val>)| { let v = self.super_get(&x.0, &x.1, x.2); match (&v, &x.3) { (None, None) => true, (Some(a), Some(b)) => ptl_pyjit::words(a) == ptl_pyjit::words(b), _ => false } };
        // a finalizer that appeared late (`exec`, `setattr`): when things go is part of what the
        // program does now, and machine code keeps some of them a little longer
        let late = self.st.fin;
        if late || c.facts.iter().any(|(k, n, f)| !f.same(&Fact::of(self, k, *n))) || !c.aboves.iter().all(above) {
            c.reset();
            if trace() { eprintln!("[jit] a class changed: all code goes") }
            if late || c.epoch > 8 { self.st.jit_off = true; self.st.jit_dead = true }
        }
        self.st.jit = Some(c);
    }
    fn jit_ready(&mut self) -> bool {
        if self.st.fin { self.st.jit_off = true; self.st.jit_dead = true; return false }
        if self.st.jit.is_none() { let t0 = std::time::Instant::now(); self.st.jit = ptl_rt::sandbox::outside(Compiler::new).map(Box::new); if trace() { eprintln!("[jit] compiler ready in {:?}", t0.elapsed()) } if self.st.jit.is_none() { self.st.jit_off = true; self.st.jit_dead = true } }
        self.st.jit.is_some()
    }
    /// Whether the program did enough work to pay for more machine code.
    fn earned(&self) -> bool {
        if warm() > 0 { return true }
        let made = self.st.jit.as_ref().map_or(0, |c| c.made);
        self.st.granted - self.st.fuel >= EARLY + made * RATE
    }
    fn look(&mut self, co: &CodeRt) {
        if co.prof.borrow().is_none() { let n = co.ops().len(); let p = ptl_rt::sandbox::outside(|| { let mut loops: Vec<(u32, u32)> = vec![]; for (i, o) in co.ops().iter().enumerate() { if let Op::Loop { t } = o { match loops.iter_mut().find(|l| l.0 == *t) { Some(l) => l.1 = i as u32 + 1, None => loops.push((*t, i as u32 + 1)) } } } Box::new(Prof { fb: vec![[0; 4]; n], bad: vec![false; n], stage: vec![], tries: vec![], loops, news: false, last: vec![] }) }); *co.prof.borrow_mut() = Some(p) }
        self.st.looking = LOOKS as _;
    }
    /// Whether no code is on its way (any more).
    fn arrived(&mut self) -> bool { match &mut self.st.jit { Some(c) if c.pending.is_some() => ptl_rt::sandbox::outside(|| c.arrive()), _ => true } }
    /// A backward jump to `t` in hot code.
    pub fn hot_loop(&mut self, f: &mut Box<Frame>, t: usize) -> R<Hot> {
        let co = f.code.clone();
        let cool = |n: i32| co.heat.set(HOT - n);
        if self.st.jit_off || !enabled() || self.st.prof.is_some() { cool(1 << 30); return Ok(Hot::On) }
        self.jit_facts();
        let stage = co.prof.borrow().as_ref().and_then(|p| p.stage(t as u32));
        match stage {
            Some(Stage::Code(u)) => return self.run_loop(f, t, u),
            _ if !self.arrived() => { cool(WAIT); return Ok(Hot::On) }
            Some(Stage::Wait) => return Ok(Hot::Moved),
            Some(Stage::Off) => { if self.st.looking == 0 { cool(4000) } return Ok(Hot::On) }
            _ if !self.earned() => { cool(1000); return Ok(Hot::On) }
            None if !compilable(&co) || !self.jit_ready() => { cool(1 << 30); return Ok(Hot::On) }
            _ => {}
        }
        let gen = f.gen.is_some() && self.loop_yields(&co, t);
        // (what an async generator yields is not what it awaits: only the interpreter tells them apart)
        if gen && co.code().is_async { cool(1 << 30); return Ok(Hot::On) }
        if gen && (co.gen_unit.get() != 0 || matches!(co.prof.borrow().as_ref().and_then(|p| p.stage(GENR)), Some(Stage::Off | Stage::Wait))) { cool(4000); return Ok(Hot::On) }
        if self.st.looking == 0 { self.look(&co); }
        let noted = LOOKS.saturating_sub(self.st.looking as u32);
        if !co.prof.borrow_mut().as_mut().is_some_and(|p| p.turn(t as u32, noted)) { return Ok(Hot::On) }
        let s = self.compile_loop(f, &co, t, gen);
        if let Some(p) = &mut *co.prof.borrow_mut() { p.set(if gen { GENR } else { t as u32 }, s) }
        if let (Stage::Code(u), true) = (s, gen) { co.gen_unit.set(u + 1) }
        self.st.looking = 0;
        if let Stage::Wait = s { cool(WAIT) }
        Ok(Hot::Moved)
    }
    /// Whether the loop at `t` holds a `yield` that was reached.
    fn loop_yields(&self, co: &CodeRt, t: usize) -> bool {
        let end = co.prof.borrow().as_ref().and_then(|p| p.loops.iter().find(|l| l.0 == t as u32).map(|l| l.1)).unwrap_or_else(|| co.ops().iter().rposition(|o| matches!(o, Op::Loop { t: x } if *x as usize == t)).unwrap_or(t) as u32);
        let prof = co.prof.borrow();
        let Some(p) = prof.as_ref() else { return false };
        (t..end as usize).any(|i| matches!(co.ops()[i], Op::Yield { .. }) && p.fb[i][0] != 0)
    }
    /// Compile the loop at `t`, or (`gen`) the whole generator it is in.
    fn compile_loop(&mut self, f: &Frame, co: &Rc<CodeRt>, t: usize, gen: bool) -> Stage {
        let Some(mut c) = self.st.jit.take() else { return Stage::Off };
        let code = co.code();
        let end = code.ops.iter().enumerate().filter(|(i, o)| *i >= t && matches!(o, Op::Loop { t: x } if *x as usize == t)).map(|x| x.0 + 1).max();
        let r = ptl_rt::sandbox::outside(|| {
            let Some(end) = end else { return Stage::Off };
            let t0 = std::time::Instant::now();
            // (a loop over pairs that asked the interpreter too often)
            let shy = matches!(code.ops[t], Op::ForPair { .. }) && co.prof.borrow().as_ref().is_some_and(|p| p.bad[t]);
            let start: Vec<Rs> = f.regs[..code.nregs as usize].iter().map(|v| {
                let t = v.tag();
                let kind = match v { Val::Iter(i) if Rc::strong_count(i) == 1 => match &*i.k.borrow() { It::Range(..) => T::Count, It::List(..) if !shy => T::Walk(tag::LIST), It::Tuple(..) if !shy => T::Walk(tag::TUPLE), _ => T::Any }, Val::Iter(_) => T::Any, _ => T::Tag(t) };
                Rs { t: kind, dirty: false, heapy: t >= tag::STR, pinned: false, pred: t, known: Known::No }
            }).collect();
            let start: Vec<Rs> = if gen { start.into_iter().map(|s| if let T::Tag(t) = s.t { Rs { heapy: true, t: T::Any, pred: t, ..s } } else { Rs { t: T::Any, heapy: true, pred: tag::ITER, ..s } }).collect() } else { start };
            let live = flow::Live::new(code);
            let start: Vec<Rs> = start.into_iter().enumerate().map(|(r, s)| if gen || live.at(t, r) { s } else { Rs { heapy: true, ..DEAD } }).collect();
            let walks = start.iter().enumerate().filter_map(|(r, s)| if let T::Walk(t) = s.t { Some((r as u16, t)) } else { None }).collect();
            let u = c.units.len() as u32;
            c.hold(co);
            c.units.push(Rc::new(Unit { walks, code: co.clone(), gl: vec![], tags: vec![], id: None, at: 0, exits: vec![], runs: Cell::new(0), fuel: Cell::new(0), fails: Cell::new(0), refused: Cell::new(0), stub: false, lost: Cell::new(0), size: 0 }));
            let r = if over() { Err("over the limit".into()) } else { if gen { c.generate(self, co, u, None, 0, code.ops.len(), start, false) } else { c.generate(self, co, u, None, t, end, start, false) } };
            let r = r.and_then(|()| c.prepare(self));
            let s = match r { Ok(()) => c.compile(co, if gen { GENR } else { t as u32 }, u, None), Err(e) => { c.give_up(); Some(Err(e)) } };
            if trace() { eprintln!("[jit] {} loop at {t} (line {}): {s:?} {} bytes in {:?}", code.qualname, code.lines.get(t).map_or(0, |l| l.0), c.eng.code_bytes, t0.elapsed()) }
            match s { None => Stage::Wait, Some(Ok(())) => Stage::Code(u), Some(Err(_)) => Stage::Off }
        });
        c.mods.resize(self.st.mods.len().max(c.mods.len()), 0);
        self.st.jit = Some(c);
        r
    }
    /// Count what the interpreter did since the unit was left.
    fn since(&mut self) {
        let fuel = self.st.fuel;
        if let Some((u, _, at)) = self.st.jit.as_mut().and_then(|c| c.left.take()) { u.lost.set(u.lost.get() + (at - fuel).clamp(0, 20_000)) }
    }
    /// The program has a module that asks for the line of its caller.
    pub fn names_callers(&mut self) -> bool {
        let n = self.st.mods.len();
        let Some(c) = self.st.jit.as_mut() else { return true };
        if c.callers.0 != n { c.callers = (n, ["logging", "warnings"].iter().any(|m| self.st.modmap.contains_key(*m))) }
        c.callers.1
    }
    fn context(&mut self) -> Option<Ctx> {
        self.since();
        if ptl_rt::stack::low(700 << 10) { return None }
        let floor = ptl_rt::stack::bottom()?;
        let c = self.st.jit.as_mut()?;
        if c.mods.len() != self.st.mods.len() { c.mods.resize(self.st.mods.len(), 0) }
        for m in &c.used { let p = self.st.mods[*m as usize].g.as_mut_ptr() as u64; c.mods[*m as usize] = p }
        // (an entry inside another one: its records start afresh, the older ones were not read yet)
        if c.sp > STACK / 2 { return None }
        let mut x = Ctx::new();
        x.fuel = self.st.fuel;
        x.sp = c.stack.as_mut_ptr() as u64 + c.sp as u64 * 16;
        x.sp_end = c.stack.as_ptr() as u64 + STACK as u64 * 16;
        x.depth = self.st.depth as i64;
        x.limit = (self.st.limit as i64).min(x.depth + DEEP);
        x.dump = c.dump.as_mut_ptr() as u64;
        // (room for the callee, and for what it calls)
        x.low = (floor + ptl_pyjit::FRAME + (300 << 10)) as u64;
        x.rec = c.recs.as_mut_ptr() as u64;
        x.ext = c.ext.as_ptr() as u64;
        x.globals = c.mods.as_mut_ptr() as u64;
        Some(x)
    }
    fn run_loop(&mut self, f: &mut Box<Frame>, t: usize, u: u32) -> R<Hot> {
        let Some(mut ctx) = self.context() else { return Ok(Hot::On) };
        let Some(unit) = self.st.jit.as_ref().and_then(|c| c.units.get(u as usize).cloned()) else { return Ok(Hot::On) };
        let base = f.regs.as_mut_ptr() as u64;
        let epoch = self.st.jit.as_ref().map_or(0, |c| c.epoch);
        let apart = self.take_apart(f, &unit.walks);
        let mut b = Bridge { vals: vec![], epoch, vm: self, f: Some(f), base, err: None, push: None, pc: usize::MAX, up: None };
        let r = if apart == unit.walks.len() { Engine::run(unit.at, &mut ctx, &mut b, base) } else { tag::REFUSED as u64 };
        let (err, push, pc) = (b.err, b.push, b.pc);
        if r == tag::REFUSED as u64 {
            if let Some(c) = &self.st.jit { for (i, (r, _)) in unit.walks[..apart].iter().enumerate() { place(&mut f.regs[*r as usize], Away::Walk(c.dump[i] as usize)) } }
            unit.refused.set(unit.refused.get() + 1);
            if unit.refused.get() > 3 { self.drop_unit(&unit, t as u32, "entry types") }
            return Ok(Hot::On);
        }
        let spent = (self.st.fuel - ctx.fuel).max(0) as u64;
        self.came_back(f, &ctx, Outer::Own, pc);
        self.judge(&unit, t as u32, spent);
        if let Some(e) = err { return Err(e) }
        Ok(match push { Some(nf) => Hot::Flow(Flow::Push(nf)), None => Hot::Moved })
    }
    /// Let machine code go on with a suspended generator until it gives a value or ends. `None`:
    /// it did nothing.
    pub fn gen_run(&mut self, g: &Rc<GenObj>) -> Option<R<Option<Val>>> {
        let n = g.code.gen_unit.get();
        if n == 0 || self.st.jit_off || self.st.prof.is_some() || g.state.get() != GenState::Suspended || g.sub.get() || self.st.depth >= self.st.limit { return None }
        self.jit_facts();
        let unit = self.st.jit.as_ref()?.units.get(n as usize - 1)?.clone();
        if g.code.gen_unit.get() == 0 { return None }
        let mut ctx = self.context()?;
        let mut f = g.frame.borrow_mut().take()?;
        g.state.set(GenState::Running);
        ctx.depth += 1;
        ctx.tmp[0] = f.pc as u64;
        let base = f.regs.as_mut_ptr() as u64;
        let epoch = self.st.jit.as_ref().map_or(0, |c| c.epoch);
        let mut b = Bridge { vals: vec![], epoch, vm: self, f: Some(&mut f), base, err: None, push: None, pc: usize::MAX, up: None };
        let r = Engine::run(unit.at, &mut ctx, &mut b, base);
        let (err, push, pc) = (b.err, b.push, b.pc);
        if r == tag::YIELDED as u64 {
            self.st.fuel = ctx.fuel;
            f.pc = ctx.tmp[2] as usize;
            let v: Val = ctx.take();
            *g.frame.borrow_mut() = Some(f);
            g.state.set(GenState::Suspended);
            return Some(Ok(Some(v)));
        }
        if r == tag::REFUSED as u64 {
            *g.frame.borrow_mut() = Some(f);
            g.state.set(GenState::Suspended);
            unit.refused.set(unit.refused.get() + 1);
            if unit.refused.get() > 20 { self.drop_unit(&unit, GENR, "entry types") }
            return None;
        }
        let spent = (self.st.fuel - ctx.fuel).max(0) as u64;
        Some(self.gen_left(g, f, &unit, &ctx, spent, (err, push, pc)))
    }
    /// The machine code of a generator left early: the interpreter goes on from there.
    fn gen_left(&mut self, g: &Rc<GenObj>, mut f: Box<Frame>, unit: &Rc<Unit>, ctx: &Ctx, spent: u64, (err, push, pc): (Option<Box<Er>>, Option<Box<Frame>>, usize)) -> R<Option<Val>> {
        f.gen = Some(g.clone());
        f.ret = Ret::Entry;
        let floor = self.st.frames.len();
        self.came_back(&mut f, ctx, Outer::Own, pc);
        self.judge(unit, GENR, spent);
        let first = match (err, push) { (Some(e), _) => Some(Err(e)), (_, Some(nf)) => Some(Ok(Flow::Push(nf))), _ => None };
        self.st.yielded = false;
        match self.nested(|vm| vm.run_from(f, floor, first)) {
            Ok(v) => if std::mem::take(&mut self.st.yielded) { Ok(Some(v)) } else { self.st.retval = v; Ok(None) },
            Err(e) => { g.state.set(GenState::Done); Err(e) }
        }
    }
    /// Put the sequence in the place of each iterator that nobody else holds; the positions go to
    /// the dump area. How many it did.
    fn take_apart(&mut self, f: &mut Frame, walks: &[(u16, u8)]) -> usize {
        let Some(c) = self.st.jit.as_mut() else { return 0 };
        for (i, (r, t)) in walks.iter().enumerate() {
            let s = &mut f.regs[*r as usize];
            let Val::Iter(o) = s else { return i };
            let Some(o) = Rc::get_mut(o) else { return i };
            let (v, at) = match o.k.get_mut() { It::List(l, p) if *t == tag::LIST => (Val::List(l.clone()), *p), It::Tuple(l, p) if *t == tag::TUPLE => (Val::Tuple(l.clone()), *p), _ => return i };
            *s = v;
            c.dump[i] = at as u64;
        }
        walks.len()
    }
    /// Rebuild the frames of the activations that left, innermost last. `f` becomes the innermost.
    fn came_back(&mut self, f: &mut Box<Frame>, ctx: &Ctx, outer: Outer, pc: usize) {
        self.st.fuel = ctx.fuel;
        let Some(mut c) = self.st.jit.take() else { return };
        let n = (ctx.rec - c.recs.as_ptr() as u64) as usize / std::mem::size_of::<Rec>();
        let mut init = false;
        // references first: what a register lets go may be what another activation borrows
        let mut all: Vec<Vec<(u16, Away)>> = (0..n).map(|i| {
            let r = c.recs[i];
            let mut out = vec![];
            // (the record says where its words end)
            let items = &c.units[r.unit as usize].exits[r.exit as usize].items;
            let end = (r.dump - c.dump.as_ptr() as u64) as usize / 8;
            values(items, &c.dump[end - items.iter().map(|x| x.1.words()).sum::<usize>()..end], &c.supers, &mut out);
            out
        }).collect();
        for i in (0..n).rev() {
            let r = c.recs[i];
            let u = c.units[r.unit as usize].clone();
            let x = &u.exits[r.exit as usize];
            let code = u.code.code();
            let nregs = code.nregs as usize;
            if i + 1 == n && outer == Outer::Entry {
                let lo = (r.base - c.stack.as_ptr() as u64) as usize / 16;
                for (a, b) in f.regs[..nregs].iter_mut().zip(&mut c.stack[lo..lo + nregs]) { std::mem::swap(a, b) }
            } else if outer == Outer::Call || i + 1 < n {
                // a frame of its own; the instruction before the caller's position says where the result goes
                let (d, s) = match f.code.ops().get(f.pc.wrapping_sub(1)) { Some(Op::Call { d, s, .. } | Op::CallMethod { d, s, .. } | Op::CallKw { d, s, .. }) => (Some(*d), *s), _ => (None, 0) };
                let mut nf = self.fresh(&u.code, match d { Some(d) if init => Ret::Init(d, std::mem::take(&mut f.regs[s as usize])), Some(d) => Ret::Reg(d), None => Ret::Op });
                let lo = (r.base - c.stack.as_ptr() as u64) as usize / 16;
                for (a, b) in nf.regs[..nregs].iter_mut().zip(&mut c.stack[lo..lo + nregs]) { std::mem::swap(a, b) }
                let old = std::mem::replace(f, nf);
                self.st.frames.push(old);
                self.st.depth += 1;
            }
            for (l, v) in std::mem::take(&mut all[i]) {
                let l = l as usize;
                place(if l < nregs { &mut f.regs[l] } else { &mut self.st.mods[u.code.module as usize].g[u.gl[l - nregs] as usize] }, v);
            }
            init = x.init;
            f.pc = if x.why == Why::Other && i == 0 && pc != usize::MAX { pc } else { x.pc as usize };
        }
        self.st.jit = Some(c);
    }
    /// The same for a call from native code (a sort key, `__lt__`, the function of `map`). `None`: the
    /// interpreter does it.
    pub fn hot_native(&mut self, func: &Rc<FuncObj>, me: Option<&Val>, args: &[Val]) -> Option<R<Val>> {
        let co = &func.code;
        let h = co.heat.get().saturating_add(12);
        co.heat.set(h);
        let n = args.len() + me.is_some() as usize;
        if h <= HOT || !co.code().simple || co.code().npos as usize != n || n > 15 || self.st.fuel < 0 { return None }
        let all = me.into_iter().chain(args);
        let u = self.func_unit(co, all.clone())?;
        let (unit, at) = { let c = self.st.jit.as_ref()?; (c.units[u as usize].clone(), c.entries.get(u as usize).copied().unwrap_or(0)) };
        if at == 0 || unit.tags.len() != n || self.st.depth >= self.st.limit { return None }
        self.hot_run(Some(func), &unit, at, all)
    }
    /// The same for a frame of `func` that is ready to run. `Err`: the interpreter runs it.
    pub fn hot_frame(&mut self, nf: Box<Frame>, func: Option<&Rc<FuncObj>>) -> Result<R<Val>, Box<Frame>> {
        let co = nf.code.clone();
        let h = co.heat.get().saturating_add(12);
        co.heat.set(h);
        let c = co.code();
        let n = (c.npos + c.nkwonly + c.vararg as u16 + c.kwarg as u16) as usize;
        // (machine code finds free variables in the function object)
        let func = func.filter(|f| Rc::ptr_eq(&f.code, &co));
        if h <= HOT || c.nfree > 0 && func.is_none() || nf.pc != 0 || nf.ns.is_some() || nf.gen.is_some() || nf.throw.is_some() || co.idx == co.unit.main || n > 15 || self.st.fuel < 0 { return Err(nf) }
        let Some(u) = self.func_unit(&co, nf.regs[..n].iter()) else { return Err(nf) };
        let Some((unit, at)) = self.st.jit.as_ref().map(|c| (c.units[u as usize].clone(), c.entries.get(u as usize).copied().unwrap_or(0))) else { return Err(nf) };
        if at == 0 || unit.tags.len() != n || self.st.depth >= self.st.limit { return Err(nf) }
        match self.hot_run(func, &unit, at, nf.regs[..n].iter()) { Some(r) => { self.recycle(nf); Ok(r) } None => Err(nf) }
    }
    /// Run a compiled function on borrowed arguments.
    fn hot_run<'v>(&mut self, func: Option<&Rc<FuncObj>>, unit: &Rc<Unit>, at: u64, all: impl Iterator<Item = &'v Val>) -> Option<R<Val>> {
        let co = &unit.code;
        let mut words = [0u64; 32];
        let mut n = 0;
        let fv = func.filter(|_| co.code().nfree > 0).map(|f| Val::Func(f.clone()));
        if let Some(f) = &fv { words[0] = ptl_pyjit::words(f)[1]; n = 1 }
        for (v, t) in all.zip(&unit.tags) {
            if t.0 != tag::POLY && v.tag() != t.0 || matches!(v, Val::Inst(x) if t.1 != 0 && self.st.shapes.of(x) != t.1) || t.0 == tag::CLASS && t.1 != 0 { unit.refused.set(unit.refused.get() + 1); if unit.refused.get() > 20 { self.drop_unit(unit, FUNC, "argument types") } return None }
            let w = ptl_pyjit::words(v);
            if t.0 == tag::POLY { words[n] = w[0]; n += 1 }
            words[n] = w[1];
            n += 1;
        }
        let mut ctx = self.context()?;
        ctx.depth += 1;
        // (nobody handles an exception as far as this call can tell: an empty frame says so)
        let mut f = self.fresh(co, Ret::Entry);
        let epoch = self.st.jit.as_ref().map_or(0, |c| c.epoch);
        let mut b = Bridge { vals: vec![], epoch, vm: self, f: None, base: 0, err: None, push: None, pc: usize::MAX, up: Some(&f) };
        let r = Engine::run(at, &mut ctx, &mut b, words.as_ptr() as u64);
        let (err, push, pc) = (b.err, b.push, b.pc);
        if r != tag::EXIT as u64 {
            self.st.fuel = ctx.fuel;
            unit.runs.set(unit.runs.get().saturating_add(1));
            self.recycle(f);
            if r != tag::THREW as u64 { return Some(Ok(ctx.take())) }
            return Some(err.map_or(Ok(Val::None), Err));
        }
        let spent = (self.st.fuel - ctx.fuel).max(0) as u64;
        let floor = self.st.frames.len();
        self.came_back(&mut f, &ctx, Outer::Entry, pc);
        self.judge(unit, FUNC, spent);
        let first = match (err, push) { (Some(e), _) => Some(Err(e)), (_, Some(nf)) => Some(Ok(Flow::Push(nf))), _ => None };
        Some(self.run_from(f, floor, first))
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
            let k = x.count.get() + 1;
            x.count.set(k);
            root.fails.set(root.fails.get() + 1);
            // learn what comes next here
            if k <= 6 { self.st.looking = self.st.looking.max(300) }
            let (lost, fuel) = (root.lost.get() + 40, self.st.fuel);
            root.lost.set(lost);
            if let Some(c) = &mut self.st.jit { c.left = Some((root.clone(), at, fuel)) }
            if k > 4 && lost > root.size * 100 {
                let op = u.code.ops()[x.pc as usize];
                if let Some(p) = &mut *u.code.prof.borrow_mut() { if x.why == Why::Guard { p.bad[x.pc as usize] = true } else if !flow::single(&op) && !matches!(op, Op::Jmp { .. } | Op::Loop { .. } | Op::Ret { .. }) { p.set(at, Stage::Off) } }
                if !Rc::ptr_eq(&u, root) { self.drop_unit(&u, FUNC, "exits") }
                return self.drop_unit(root, at, "exits");
            }
            if lost > root.size * 400 { return self.drop_unit(root, at, "many exits") }
        }
        if n == 100 && root.fuel.get() < 100 * 40 {
            // (another version helps when it leaves at something that was new; exceptions may stop)
            if root.fails.get() > 50 { if x.why == Why::Cold && flow::single(&u.code.ops()[x.pc as usize]) { self.drop_unit(root, at, "short and left early") } return }
            if at == GENR { return }
            if let Some(p) = &mut *root.code.prof.borrow_mut() { if trace() { eprintln!("[jit] {} at {at}: too short to pay", root.code.code().qualname) } p.set(at, Stage::Off) }
        }
    }
    fn drop_unit(&mut self, u: &Rc<Unit>, at: u32, why: &str) {
        if trace() { eprintln!("[jit] {} at {at}: again ({why})", u.code.code().qualname) }
        if at == GENR { u.code.gen_unit.set(0) }
        if at == FUNC || !u.tags.is_empty() { if let Some(c) = self.st.jit.as_mut() { c.funcs.retain(|_, x| !Rc::ptr_eq(&c.units[*x as usize], u)) } }
        if let Some(p) = &mut *u.code.prof.borrow_mut() {
            if matches!(p.stage(at), Some(Stage::Off)) { return }
            let s = if p.again(at) { Stage::Look(0) } else { Stage::Off };
            p.set(at, s);
        }
    }

    /// The unit of hot function `co`, compiled for arguments like these. `None`: not (or not yet).
    fn func_unit<'v>(&mut self, co: &Rc<CodeRt>, args: impl Iterator<Item = &'v Val> + Clone) -> Option<u32> {
        let cool = |n: i32| co.heat.set(HOT - n);
        if self.st.jit_off || !enabled() || self.st.prof.is_some() { cool(1 << 30); return None }
        self.jit_facts();
        let stage = co.prof.borrow().as_ref().and_then(|p| p.stage(FUNC));
        match stage {
            Some(Stage::Code(u)) => Some(u),
            _ if !self.arrived() => { cool(WAIT); return None }
            Some(Stage::Wait) => return None,
            Some(Stage::Off) => { cool(4000); return None }
            _ if !self.earned() => { cool(1000); return None }
            None if !fits(co) || !self.jit_ready() => { cool(1 << 30); return None }
            _ => {
                if ptl_rt::stack::low(1 << 20) { cool(WAIT); return None }
                if self.st.looking == 0 { self.look(co) }
                let noted = LOOKS.saturating_sub(self.st.looking as u32);
                if !co.prof.borrow_mut().as_mut().is_some_and(|p| p.turn(FUNC, noted)) { return None }
                let tags: Key = args.clone().map(|v| (v.tag(), if let Val::Inst(i) = v { self.st.shapes.of(i) } else { 0 })).collect();
                let Some(mut c) = self.st.jit.take() else { return None };
                let r = ptl_rt::sandbox::outside(|| {
                    let t0 = std::time::Instant::now();
                    let u = c.func(co, &tags)?;
                    let mut r = c.prepare(self);
                    // (the stub stays, so that nobody tries again)
                    if r.is_ok() && c.units[u as usize].stub { let r = c.eng.finish(); let _ = c.settle(r, u, None); return None }
                    if r.is_ok() && c.failed { r = Err("too many constants".into()) }
                    let r = r.and_then(|()| c.entry(u).ok_or("no entry".into()));
                    let r = match r { Ok(e) => c.compile(co, FUNC, u, Some(e)), Err(e) => { c.give_up(); Some(Err(e)) } };
                    if trace() { eprintln!("[jit] function {} {tags:?}: {r:?} {} bytes in {:?}", co.code().qualname, c.eng.code_bytes, t0.elapsed()) }
                    match r { None => Some(Stage::Wait), Some(r) => { r.ok()?; Some(Stage::Code(u)) } }
                }).unwrap_or(Stage::Off);
                self.st.jit = Some(c);
                self.st.looking = 0;
                if let Some(p) = &mut *co.prof.borrow_mut() { p.set(FUNC, r) }
                match r { Stage::Code(u) => Some(u), Stage::Wait => { cool(WAIT); return None } _ => return None }
            }
        }
    }
    /// Call hot function `func` with the `n` arguments from register `a` on, as machine code.
    pub fn hot_call(&mut self, f: &mut Box<Frame>, d: u16, a: usize, n: usize, func: &Rc<FuncObj>) -> R<Hot> {
        let co = func.code.clone();
        let Some(u) = self.func_unit(&co, f.regs[a..a + n].iter()) else { return Ok(Hot::On) };
        let (unit, at) = { let Some(c) = &self.st.jit else { return Ok(Hot::On) }; (c.units[u as usize].clone(), c.entries.get(u as usize).copied().unwrap_or(0)) };
        if at == 0 || unit.tags.len() != n || self.st.depth >= self.st.limit { return Ok(Hot::On) }
        let mut words = [0u64; 16];
        if n > 15 { return Ok(Hot::On) }
        let me = co.code().nfree > 0;
        if me { words[0] = ptl_pyjit::words(&f.regs[a - 1])[1]; if !matches!(&f.regs[a - 1], Val::Func(x) if Rc::ptr_eq(x, func)) { return Ok(Hot::On) } }
        for i in 0..n {
            let v = &f.regs[a + i];
            if v.tag() != unit.tags[i].0 || matches!(v, Val::Inst(x) if unit.tags[i].1 != 0 && self.st.shapes.of(x) != unit.tags[i].1) { unit.refused.set(unit.refused.get() + 1); if unit.refused.get() > 20 { self.drop_unit(&unit, FUNC, "argument types") } return Ok(Hot::On) }
            words[i + me as usize] = ptl_pyjit::words(v)[1];
        }
        let Some(mut ctx) = self.context() else { return Ok(Hot::On) };
        ctx.depth += 1;
        let epoch = self.st.jit.as_ref().map_or(0, |c| c.epoch);
        let mut b = Bridge { vals: vec![], epoch, vm: self, f: None, base: 0, err: None, push: None, pc: usize::MAX, up: Some(f) };
        let r = Engine::run(at, &mut ctx, &mut b, words.as_ptr() as u64);
        let (err, push, pc) = (b.err, b.push, b.pc);
        let spent = (self.st.fuel - ctx.fuel).max(0) as u64;
        if r == tag::THREW as u64 {
            self.st.fuel = ctx.fuel;
            for r in &mut f.regs[a..a + n] { *r = Val::Unbound }
            unit.runs.set(unit.runs.get().saturating_add(1));
            if let Some(e) = err { return Err(e) }
            return Ok(Hot::Moved);
        }
        if r != tag::EXIT as u64 {
            self.st.fuel = ctx.fuel;
            let v: Val = ctx.take();
            for r in &mut f.regs[a..a + n] { *r = Val::Unbound }
            self.put(f, d, v);
            unit.runs.set(unit.runs.get().saturating_add(1));
            return Ok(Hot::Moved);
        }
        self.came_back(f, &ctx, Outer::Call, pc);
        self.judge(&unit, FUNC, spent);
        if let Some(e) = err { return Err(e) }
        Ok(match push { Some(nf) => Hot::Flow(Flow::Push(nf)), None => Hot::Moved })
    }

    /// Note the types an instruction is about to work on.
    pub fn note_op(&mut self, f: &Frame, co: &CodeRt, pc: usize) {
        let mut b = co.prof.borrow_mut();
        if b.is_none() { drop(b); if !compilable(co) { return } let left = self.st.looking; self.look(co); self.st.looking = left; b = co.prof.borrow_mut() }
        let Some(p) = &mut *b else { return };
        let op = co.ops()[pc];
        if let (Op::WithEnter { m: s, .. } | Op::WithExit { m: s, .. } | Op::GetAttr { a: s, .. } | Op::SetAttr { a: s, .. } | Op::CallMethod { s, .. } | Op::Call { s, .. } | Op::CallKw { s, .. } | Op::Add { a: s, .. } | Op::Sub { a: s, .. } | Op::Mul { a: s, .. } | Op::IAdd { a: s, .. } | Op::Bin { a: s, .. } | Op::IBin { a: s, .. } | Op::Cmp { a: s, .. } | Op::JCmp { a: s, .. } | Op::GetItem { a: s, .. } | Op::SetItem { a: s, .. } | Op::JT { a: s, .. } | Op::JF { a: s, .. } | Op::Not { a: s, .. }, State { jit: Some(c), shapes, mods, .. }) = (op, &mut self.st) {
            let reg = |s: u16| if s < CONST { &f.regs[s as usize] } else if s < GLOBAL { &Val::None } else { &mods[co.module as usize].g[(s - GLOBAL) as usize] };
            let v = reg(s);
            if let Op::Add { b, .. } | Op::Sub { b, .. } | Op::Mul { b, .. } | Op::IAdd { b, .. } | Op::Bin { b, .. } | Op::IBin { b, .. } | Op::Cmp { b, .. } | Op::JCmp { b, .. } = op { if let Val::Inst(i) = reg(b) {
                let (k, x) = (shapes.of(i), c.sites.entry((co as *const CodeRt as usize, pc as u32)).or_default());
                if !x.right.contains(&k) && x.right.len() < 5 { x.right.push(k) }
            } }
            let call = matches!(op, Op::Call { .. } | Op::CallKw { .. });
            // `super()`: the class it starts after, and the instance
            if let (Op::Call { s, n: 2, .. }, Val::Class(k)) = (op, v) { if k.builtin && k.sym == crate::sym::s::super_ { if let (Val::Class(cls), Val::Inst(i)) = (reg(s + 1), reg(s + 2)) {
                let (k, x) = (shapes.of(i), c.sites.entry((co as *const CodeRt as usize, pc as u32)).or_default());
                if !x.right.contains(&k) && x.right.len() < 5 { x.right.push(k) }
                match &x.class { None => x.class = Some(cls.clone()), Some(o) if Rc::ptr_eq(o, cls) => {} _ => x.other = true }
            } } }
            // `type(x)`: the shape of `x`
            if let (Op::Call { s, n: 1, .. }, Val::Class(k)) = (op, v) { if k.builtin && k.sym == crate::sym::s::type_ { if let Val::Inst(i) = reg(s + 1) {
                let (k, x) = (shapes.of(i), c.sites.entry((co as *const CodeRt as usize, pc as u32)).or_default());
                if k == 0 || !x.shapes.is_empty() && x.shapes[0] != k { x.many = true } else if x.shapes.is_empty() { x.shapes.push(k) }
            } } }
            if matches!(v, Val::Inst(_)) && !call || matches!(v, Val::Func(_) | Val::Class(_)) && call || matches!(v, Val::Class(_)) && matches!(op, Op::CallMethod { .. }) {
                let x = c.sites.entry((co as *const CodeRt as usize, pc as u32)).or_default();
                match v {
                    Val::Inst(i) => { let k = shapes.of(i); if k == 0 { x.many = true } else if !x.shapes.contains(&k) { if x.shapes.len() < 4 { x.shapes.push(k) } else { x.many = true } } }
                    Val::Func(f) => match &x.func { None => x.func = Some(f.clone()), Some(o) if Rc::ptr_eq(&o.code, &f.code) => {} _ => x.other = true },
                    Val::Class(k) if k.builtin && k.sym == crate::sym::s::super_ => {}
                    Val::Class(k) if !k.builtin => match &x.class { None => x.class = Some(k.clone()), Some(o) if Rc::ptr_eq(o, k) => {} _ => x.other = true },
                    _ => x.other = true,
                }
                if x.func.is_some() && x.class.is_some() { x.other = true }
            }
        }
        let st = &self.st;
        let g = |r: u16| -> u8 { if r < CONST { f.regs[r as usize].tag() } else if r < GLOBAL { co.consts[(r - CONST) as usize].tag() } else { st.mods[co.module as usize].g[(r - GLOBAL) as usize].tag() } };
        let x = &mut p.fb[pc];
        let mut news = std::mem::replace(&mut x[0], 1) == 0;
        let mut see = |i: usize, t: u8| news |= merge(&mut x[i], t);
        match op {
            Op::Add { a, b, .. } | Op::Sub { a, b, .. } | Op::Mul { a, b, .. } | Op::IAdd { a, b, .. } | Op::Bin { a, b, .. } | Op::IBin { a, b, .. } | Op::Cmp { a, b, .. } | Op::JCmp { a, b, .. } => { see(2, g(a)); see(3, g(b)) }
            Op::GetItem { a, i, .. } => { see(2, g(a)); see(3, g(i)) }
            Op::Sum { s, a } | Op::Best { s, a, .. } => { see(2, g(s)); see(3, g(a)) }
            Op::Eats { a: s, .. } | Op::SumEnd { s, .. } | Op::BestEnd { s, .. } => see(2, g(s)),
            Op::SetItem { a, i, v } => { see(1, g(v)); see(2, g(a)); see(3, g(i)) }
            Op::Mov { a, .. } | Op::Not { a, .. } | Op::Un { a, .. } | Op::JT { a, .. } | Op::JF { a, .. } | Op::GetIter { a, .. } | Op::Ret { a } | Op::Yield { a, .. } | Op::ForIter { it: a, .. } | Op::ListAppend { a, .. } | Op::GetAttr { a, .. } | Op::Unpack { a, .. } | Op::StoreDeref { a, .. } | Op::Format { a, .. } | Op::SetAdd { a, .. } => see(2, g(a)),
            Op::SetAttr { a, v, .. } => { see(1, g(v)); see(2, g(a)) }
            Op::DictPut { k, v, .. } => { see(2, g(k)); see(3, g(v)) }
            Op::Call { s, .. } | Op::CallKw { s, .. } => see(2, g(s)),
            Op::CallMethod { s, n, .. } => { see(2, g(s)); if n > 0 { see(3, g(s + 1)) } }
            _ => {}
        }
        p.news |= news;
    }
    /// Note the types an instruction gave to several registers.
    pub fn note_outs(&mut self, co: &CodeRt, pc: usize, vs: &[u8]) {
        let Some(c) = &mut self.st.jit else { return };
        let x = c.sites.entry((co as *const CodeRt as usize, pc as u32)).or_default();
        x.outs.resize(vs.len(), 0);
        for (a, t) in x.outs.iter_mut().zip(vs) { merge(a, *t); }
    }
}
/// Whether that was new.
fn merge(x: &mut u8, t: u8) -> bool { let old = *x; if old == 0 { *x = t + 1 } else if old != t + 1 { *x = 255 } *x != old }
impl CodeRt {
    /// Note the type of what instruction `pc` made.
    pub fn note_result(&self, pc: usize, v: &Val) { if let Some(p) = &mut *self.prof.borrow_mut() { p.news |= merge(&mut p.fb[pc][1], v.tag()) } }
}
