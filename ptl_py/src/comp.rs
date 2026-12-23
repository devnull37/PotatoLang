//! Scope analysis and code generation: syntax tree to register bytecode.
//!
//! Operands (`u16`): `0..0x8000` a register of the frame, `0x8000..0xC000` a constant,
//! `0xC000..` a module global. Destinations are registers or globals.
use crate::ast::*;
use crate::lex::SynErr;
use crate::sym::{s, Interner, Sym};
use crate::val::{FastMap as HashMap, FastSet as HashSet};

pub const CONST: u16 = 0x8000;
/// Registers at the end of each frame that no instruction names.
pub const SCRATCH: u16 = 3;
pub const GLOBAL: u16 = 0xC000;
pub type Reg = u16;

#[derive(Clone, Copy, Debug)]
pub enum Op {
    Mov { d: Reg, a: Reg },
    LoadK { d: Reg, k: u32 },
    LoadDeref { d: Reg, c: Reg },
    StoreDeref { c: Reg, a: Reg },
    MakeCell { r: Reg },
    LoadName { d: Reg, n: Sym },
    StoreName { a: Reg, n: Sym },
    DelName { n: Sym },
    Check { r: Reg, n: Sym },
    Unset { r: Reg },
    DelGlobal { g: u16 },
    DelDeref { c: Reg, n: Sym },
    Add { d: Reg, a: Reg, b: Reg },
    Sub { d: Reg, a: Reg, b: Reg },
    Mul { d: Reg, a: Reg, b: Reg },
    IAdd { d: Reg, a: Reg, b: Reg },
    Bin { op: BinOp, d: Reg, a: Reg, b: Reg },
    IBin { op: BinOp, d: Reg, a: Reg, b: Reg },
    Cmp { op: CmpOp, d: Reg, a: Reg, b: Reg },
    /// Jump to `t` when the comparison is `want`.
    JCmp { op: CmpOp, want: bool, a: Reg, b: Reg, t: u32 },
    Not { d: Reg, a: Reg },
    Un { op: UnOp, d: Reg, a: Reg },
    Jmp { t: u32 },
    /// A backward jump (polls the budgets).
    Loop { t: u32 },
    JT { a: Reg, t: u32 },
    JF { a: Reg, t: u32 },
    GetAttr { d: Reg, a: Reg, n: Sym },
    SetAttr { a: Reg, v: Reg, n: Sym },
    DelAttr { a: Reg, n: Sym },
    GetItem { d: Reg, a: Reg, i: Reg },
    SetItem { a: Reg, i: Reg, v: Reg },
    DelItem { a: Reg, i: Reg },
    MkSlice { d: Reg, s: Reg },
    List { d: Reg, s: Reg, n: u32 },
    Tuple { d: Reg, s: Reg, n: u32 },
    Set { d: Reg, s: Reg, n: u32 },
    /// `n` key/value pairs from register `s`.
    Dict { d: Reg, s: Reg, n: u32 },
    ListAppend { l: Reg, a: Reg },
    SetAdd { l: Reg, a: Reg },
    DictPut { d: Reg, k: Reg, v: Reg },
    ListExtend { l: Reg, a: Reg },
    SetUpdate { l: Reg, a: Reg },
    /// `call`: duplicate keys are an error (`f(**a, **b)`).
    DictMerge { d: Reg, a: Reg, call: bool },
    ListToTuple { d: Reg, a: Reg },
    /// Callee in `s`, arguments after it.
    Call { d: Reg, s: Reg, n: u16 },
    CallKw { d: Reg, s: Reg, n: u16, kw: u32 },
    CallMethod { d: Reg, s: Reg, n: u16, name: Sym },
    /// Callee `f`, positional list `a`, keyword dict `k`.
    CallEx { d: Reg, f: Reg, a: Reg, k: Reg },
    Ret { a: Reg },
    Yield { d: Reg, a: Reg },
    /// Delegate to the iterator in `a` until it returns.
    YieldFrom { d: Reg, a: Reg },
    GetAwaitable { d: Reg, a: Reg },
    GetIter { d: Reg, a: Reg },
    GetYieldFromIter { d: Reg, a: Reg },
    GetAiter { d: Reg, a: Reg },
    GetAnext { d: Reg, a: Reg },
    ForIter { d: Reg, it: Reg, t: u32 },
    /// `for a, b in it`: no tuple is made when the iterator is a native one
    ForPair { a: Reg, b: Reg, it: Reg, t: u32 },
    Unpack { s: Reg, n: u16, a: Reg },
    UnpackEx { s: Reg, before: u16, after: u16, a: Reg },
    /// Registers `s..s+3`: defaults tuple, keyword defaults dict, closure tuple (or unset).
    MakeFunc { d: Reg, s: Reg, code: u32 },
    /// Registers `s..s+3`: body function, bases list, keyword dict (or unset).
    MakeClass { d: Reg, s: Reg, n: Sym },
    SetAnnot { a: Reg, n: Sym },
    Raise { a: Reg, c: Reg },
    RaiseFrom { a: Reg, c: Reg },
    RaiseBare,
    Reraise { a: Reg },
    AssertFail { a: Reg },
    ExcMatch { d: Reg, e: Reg, t: Reg },
    /// `except*`: `d` gets the matching group (or None) and `e` keeps the rest.
    ExcStar { d: Reg, e: Reg, t: Reg },
    /// The end of `except*`: what is left of the group `e` (`r`) and what the bodies raised (the
    /// list `l`) as one exception; no value when there is none.
    ExcJoin { d: Reg, e: Reg, r: Reg, l: Reg },
    PushExc { a: Reg },
    PopExc,
    WithEnter { d: Reg, m: Reg },
    /// `e`: the exception, or the constant None. `d`: whether it is suppressed.
    WithExit { d: Reg, m: Reg, e: Reg },
    ExcInfo { s: Reg, e: Reg },
    Format { d: Reg, a: Reg, spec: Reg, conv: u8 },
    Concat { d: Reg, s: Reg, n: u16 },
    Import { d: Reg, k: u32, level: u16, top: bool },
    ImportFrom { d: Reg, m: Reg, n: Sym },
    ImportStar { m: Reg },
    MatchSeq { d: Reg, a: Reg, min: u16, exact: bool },
    MatchItem { d: Reg, a: Reg, i: i32 },
    MatchStar { d: Reg, a: Reg, before: u16, after: u16 },
    MatchMapping { d: Reg, a: Reg },
    MatchKey { d: Reg, a: Reg, k: Reg },
    MatchRest { d: Reg, a: Reg, s: Reg, n: u16 },
    MatchClass { d: Reg, a: Reg, c: Reg, n: u16 },
    MatchAttr { d: Reg, a: Reg, n: Sym },
    IsUnset { d: Reg, a: Reg },
    TypeVar { d: Reg, n: Sym },
    SetResult { a: Reg },
    LoadLocals { d: Reg },
    /// Lay the set in `d` out again, as a copy of itself.
    SetCopy { d: Reg },
    /// Go on when `a` is what `w` says (see `Eat::word`), else jump.
    Eats { a: Reg, w: u32, t: u32 },
    /// `sum` of a generator expression, right here: `s` is the total, `s + 1` what float
    /// additions lost.
    Sum { s: Reg, a: Reg },
    SumEnd { d: Reg, s: Reg },
    /// The same for `min` and `max`; `s` is unset before the first item.
    Best { s: Reg, a: Reg, max: bool },
    /// `b`: the default, or `s` itself.
    BestEnd { d: Reg, s: Reg, b: Reg, max: bool },
    /// End of a statement in a unit that finalizes: clear the registers from `from` on.
    Final { from: Reg, to: Reg },
}

/// One protected range: an exception at `start..end` jumps to `target` with the exception in
/// `reg`. The deepest range that covers a position wins.
#[derive(Clone, Copy, Debug)]
pub struct Handler {
    pub start: u32,
    pub end: u32,
    pub target: u32,
    pub reg: Reg,
    pub depth: u16,
    /// Exceptions being handled at that point (`except` bodies around it).
    pub handling: u16,
}

/// The body of a generator expression that the call around it consumes: tracebacks show it as a
/// frame of its own.
#[derive(Clone, Copy, Debug)]
pub struct Inner { pub start: u32, pub end: u32, /// Where the call is.
    pub line: u32, pub col: u32, /// Where the item is.
    pub elt: (u32, u32) }

/// Builtins that consume a generator expression in the frame of their caller. No generator is
/// made then: the loop is part of the caller, as in a list comprehension.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Eat { Sum, Any, All, Min, Max, Next, List, Tuple, Set, FrozenSet, Dict, Sorted, Join }
pub const STR: u32 = u32::MAX;
pub const CLASS: u32 = 1 << 31;
/// Whether one of the type parameters has a bound, a default or a star.
fn made(ts: &[TParam]) -> bool { ts.iter().any(|t| t.make.is_some()) }

impl Eat {
    fn of(n: Sym) -> Option<Eat> {
        Some(match n {
            s::sum => Eat::Sum, s::any => Eat::Any, s::all => Eat::All, s::min => Eat::Min, s::max => Eat::Max, s::next => Eat::Next, s::sorted => Eat::Sorted,
            s::list => Eat::List, s::tuple => Eat::Tuple, s::set => Eat::Set, s::frozenset => Eat::FrozenSet, s::dict => Eat::Dict,
            _ => return None,
        })
    }
    /// What the callee must be: a native function (its number), a builtin class or a string.
    fn word(self) -> u32 {
        let f = |n: &str| match crate::builtins::native_func("builtins", n) { Some(crate::val::Val::NFunc(i)) => i as u32, _ => STR - 1 };
        match self {
            Eat::Sum => f("sum"), Eat::Any => f("any"), Eat::All => f("all"), Eat::Min => f("min"), Eat::Max => f("max"), Eat::Next => f("next"), Eat::Sorted => f("sorted"),
            Eat::List => CLASS | s::list as u32, Eat::Tuple => CLASS | s::tuple as u32, Eat::Set => CLASS | s::set as u32, Eat::FrozenSet => CLASS | s::frozenset as u32, Eat::Dict => CLASS | s::dict as u32,
            Eat::Join => STR,
        }
    }
}
/// Whether `v` is what `w` says.
pub fn is_eater(v: &crate::val::Val, w: u32) -> bool {
    use crate::val::Val;
    match v { Val::Str(_) => w == STR, Val::NFunc(i) => *i == w as u64, Val::Class(c) => c.builtin && w != STR && w == CLASS | c.sym as u32, _ => false }
}
/// Names whose calls look at the frame they are in: a generator expression has one of its own.
fn looks(n: Sym) -> bool { matches!(n, s::locals | s::vars | s::dir | s::eval | s::exec) }
/// The generator expression that the call `f(args)` consumes, when the call has that form.
/// `no`: names the module gives other values.
fn eats<'e>(f: &'e E, args: &'e [Arg], no: &HashSet<Sym>) -> Option<(Eat, &'e Comp)> {
    let Some(Arg::Pos(E { k: Ek::Comp(c), .. })) = args.first() else { return None };
    if c.kind != CompKind::Gen { return None }
    let eat = match &f.k { Ek::Attr(o, s::join) if matches!(o.k, Ek::Const(K::Str(_)) | Ek::FStr(_)) => Eat::Join, Ek::Name(n) if !no.contains(n) => Eat::of(*n)?, _ => return None };
    let more = &args[1..];
    let fine = match eat {
        Eat::Sum => more.is_empty() || matches!(more, [Arg::Pos(e) | Arg::Kw(s::start, e)] if matches!(e.k, Ek::Const(K::Int(_) | K::Float(_)) | Ek::List(_) | Ek::Tuple(_))),
        Eat::Min | Eat::Max => matches!(more, [] | [Arg::Kw(s::default, _)]),
        Eat::Next => matches!(more, [Arg::Pos(_)]),
        Eat::Sorted => more.len() <= 2 && more.iter().all(|a| matches!(a, Arg::Kw(s::key | s::reverse, _))),
        Eat::Dict => more.is_empty() && matches!(&c.elt.k, Ek::Tuple(xs) if xs.len() == 2 && !xs.iter().any(|x| matches!(x.k, Ek::Star(_)))),
        _ => more.is_empty(),
    };
    (fine && !c.gens.iter().any(|g| g.is_async) && !comp_awaits(c)).then_some((eat, c))
}

#[derive(Clone, Debug, Default)]
pub struct Code {
    pub name: Sym,
    pub qualname: String,
    pub ops: Vec<Op>,
    pub lines: Vec<(u32, u32)>,
    pub consts: Vec<K>,
    pub kwnames: Vec<Vec<Sym>>,
    pub nregs: u16,
    pub npos: u16,
    pub npos_only: u16,
    pub nkwonly: u16,
    pub vararg: bool,
    pub kwarg: bool,
    /// Parameter names: positional, keyword-only, `*args`, `**kwargs` (registers 0..).
    pub params: Vec<Sym>,
    pub free_base: u16,
    pub nfree: u16,
    pub is_gen: bool,
    pub is_async: bool,
    pub is_class: bool,
    pub handlers: Vec<Handler>,
    /// Generator expressions that run in this frame.
    pub inner: Vec<Inner>,
    /// Named registers, for messages and `locals()`: (register, name, is cell).
    pub locals: Vec<(Reg, Sym, bool)>,
    /// The names of comprehensions in this frame and where they count, if something here looks at
    /// the frame: (from, to, register, name).
    pub comp_locals: Vec<(u32, u32, Reg, Sym)>,
    pub doc: Option<std::sync::Arc<str>>,
    /// A code that builds the annotations dict (run on demand).
    pub ann: Option<u32>,
    /// No cells, no varargs, not a generator: the plain fast call path applies.
    pub simple: bool,
    /// It names `locals`, `eval` and the like: every variable may be looked at.
    pub open: bool,
    pub line: u32,
}

#[derive(Clone, Debug, Default)]
pub struct Unit {
    pub codes: Vec<Code>,
    pub main: usize,
    /// The module's global slots, by name.
    pub globals: Vec<Sym>,
    /// Whether the last statement was an expression whose value the unit keeps.
    pub captures: bool,
    /// The session turn whose text this is (0: a program that runs once).
    pub turn: u32,
    /// Has `__del__` methods or generators with `try` / `with`.
    pub finalize: bool,
}

/// A literal CPython can keep in a constant.
fn constant(x: &E) -> bool { match &x.k { Ek::Const(_) => true, Ek::Un(_, x) => matches!(x.k, Ek::Const(_)), Ek::Tuple(xs) => xs.iter().all(constant), _ => false } }

impl Op {
    fn sym_mut(&mut self) -> Option<&mut Sym> {
        Some(match self {
            Op::LoadName { n, .. } | Op::StoreName { n, .. } | Op::DelName { n } | Op::Check { n, .. } | Op::DelDeref { n, .. } | Op::GetAttr { n, .. } | Op::SetAttr { n, .. } | Op::DelAttr { n, .. } | Op::MakeClass { n, .. } | Op::SetAnnot { n, .. }
            | Op::ImportFrom { n, .. } | Op::MatchAttr { n, .. } | Op::TypeVar { n, .. } | Op::CallMethod { name: n, .. } => n,
            _ => return None,
        })
    }
}
impl Unit {
    /// Renumber every name (library units are compiled once, with names of their own).
    pub fn rename(&mut self, f: &dyn Fn(Sym) -> Sym) {
        for n in &mut self.globals { *n = f(*n) }
        for c in &mut self.codes {
            c.name = f(c.name);
            for o in &mut c.ops { if let Some(n) = o.sym_mut() { *n = f(*n) } }
            for n in c.params.iter_mut().chain(c.kwnames.iter_mut().flatten()) { *n = f(*n) }
            for l in &mut c.locals { l.1 = f(l.1) }
            for l in &mut c.comp_locals { l.3 = f(l.3) }
        }
    }
}

type C<T> = Result<T, SynErr>;
fn err<T>(line: u32, col: u32, msg: impl Into<String>) -> C<T> {
    Err(SynErr { kind: "SyntaxError", msg: msg.into(), line, col })
}

// ------------------------------------------------------------------------------------------- scopes

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind { Module, Func, Class, Comp }

#[derive(Debug)]
struct Scope {
    kind: Kind,
    parent: u32,
    binds: Vec<Sym>,
    bound: HashSet<Sym>,
    globals: HashSet<Sym>,
    nonlocals: HashSet<Sym>,
    uses: Vec<Sym>,
    used: HashSet<Sym>,
    cells: HashSet<Sym>,
    frees: Vec<Sym>,
    deleted: HashSet<Sym>,
    has_yield: bool,
    has_walrus: bool,
    uses_locals: bool,
    /// Has `try` or `with`.
    protects: bool,
    /// A class body with a `metaclass=`: its `__prepare__` can give names their values.
    prepared: bool,
    /// Type parameters of generic classes and methods in a class body: code inside sees them, the
    /// class does not have them as attributes.
    tparams: Vec<Sym>,
}

struct Scopes {
    m: HashMap<u32, Scope>,
    order: Vec<u32>,
    cur: u32,
    /// Generator expressions that the call around them consumes.
    eaten: HashSet<u32>,
    /// Names of consumers that this code gives other values.
    no: HashSet<Sym>,
    /// Generator expressions that stay generators: something in them looks at its frame.
    own: HashSet<u32>,
    /// Eaten generator expressions around this place.
    nest: u32,
    /// Annotated functions inside other scopes: the names in the annotations (None: they have code
    /// of their own, such as a lambda).
    notes: HashMap<u32, Option<Vec<Sym>>>,
    /// How often the module binds a name; a place that can run again counts twice.
    times: HashMap<Sym, u32>,
    /// Loops around this place of the module.
    loops: u32,
    /// The kind of the comprehension around this place.
    comp_kind: Option<CompKind>,
    /// Inside the iterable of a comprehension.
    in_iter: bool,
}
/// What happens to each item of a comprehension.
#[derive(Clone, Copy)]
enum Leaf { Append, Add, Put, Sum, Best(bool), /// Jump to the label when the truth of the item is that.
    If(bool, u32), /// Keep the item and jump.
    First(u32) }
/// The consumer of a generator expression: what it does, where the loop starts, where the call is.
#[derive(Clone, Copy)]
struct Eater { leaf: Leaf, start: u32, line: u32, col: u32 }

const ANN: u32 = 0x8000_0000;

impl Scopes {
    fn push(&mut self, id: u32, kind: Kind) -> u32 {
        let parent = self.cur;
        self.push_in(id, kind, parent)
    }
    fn push_in(&mut self, id: u32, kind: Kind, parent: u32) -> u32 {
        let sc = Scope {
            kind, parent, binds: vec![], bound: HashSet::default(), globals: HashSet::default(), nonlocals: HashSet::default(), uses: vec![], used: HashSet::default(),
            cells: HashSet::default(), frees: vec![], deleted: HashSet::default(), has_yield: false, has_walrus: false, uses_locals: false, prepared: false, protects: false, tparams: vec![],
        };
        self.m.insert(id, sc);
        self.order.push(id);
        std::mem::replace(&mut self.cur, id)
    }
    fn sc(&mut self) -> &mut Scope { self.m.get_mut(&self.cur).expect("scope") }
    fn bind(&mut self, n: Sym) {
        let again = self.loops > 0;
        let c = self.sc();
        let global = c.globals.contains(&n);
        if global || c.kind == Kind::Module { let more = 1 + u32::from(global || again); *self.times.entry(n).or_insert(0) += more; if global { return } }
        let c = self.sc();
        if c.nonlocals.contains(&n) { return }
        if c.bound.insert(n) { c.binds.push(n) }
    }
    /// Bind the type parameters of a class or function.
    fn bind_types(&mut self, ts: &[TParam]) -> C<()> {
        for t in ts { let n = t.name; let c = self.sc(); if c.kind == Kind::Class { if c.cells.insert(n) { c.tparams.push(n) } } else { self.bind(n) } }
        for t in ts { if let Some(m) = &t.make { self.expr(m)? } }
        Ok(())
    }
    fn usef(&mut self, n: Sym) {
        let c = self.sc();
        if c.used.insert(n) { c.uses.push(n) }
    }

    fn body(&mut self, b: &[S]) -> C<()> {
        for x in b { self.stmt(x)? }
        Ok(())
    }
    fn stmt(&mut self, x: &S) -> C<()> {
        match &x.k {
            Sk::Expr(e) => self.expr(e)?,
            Sk::Assign(ts, v) => { self.expr(v)?; for t in ts { self.target(t)? } }
            Sk::Aug(t, _, v) => { self.expr(t)?; self.expr(v)?; self.target(t)? }
            Sk::Ann(t, a, v) => {
                if self.sc().kind == Kind::Class { self.expr(a)? }
                if let Some(v) = v { self.expr(v)? }
                if v.is_some() || matches!(t.k, Ek::Name(_)) { self.target(t)? }
            }
            Sk::If(arms, o) => { for (c, b) in arms { self.expr(c)?; self.body(b)? } self.body(o)? }
            Sk::While(c, b, o) => { self.loops += 1; self.expr(c)?; self.body(b)?; self.loops -= 1; self.body(o)? }
            Sk::For { target, iter, body, orelse, .. } => { self.expr(iter)?; self.loops += 1; self.target(target)?; self.body(body)?; self.loops -= 1; self.body(orelse)? }
            Sk::Def(f) => {
                self.bind_types(&f.tparams)?;
                self.func(f)?;
                self.bind(f.name);
            }
            Sk::Class(c) => {
                self.bind_types(&c.tparams)?;
                for d in &c.decorators { self.expr(d)? }
                for a in &c.args { self.arg(a)? }
                let old = self.push(c.id, Kind::Class);
                self.sc().prepared = c.args.iter().any(|a| matches!(a, Arg::Kw(..)));
                if made(&c.tparams) { for t in &c.tparams { self.usef(t.name) } }
                self.body(&c.body)?;
                // the namespace has these two before the body runs
                for n in [s::__module__, s::__qualname__] { if self.sc().used.contains(&n) { self.bind(n) } }
                self.cur = old;
                self.bind(c.name);
            }
            Sk::Return(e) => {
                let k = self.sc().kind;
                if k != Kind::Func { return err(x.line, x.col, "'return' outside function") }
                if let Some(e) = e { self.expr(e)? }
            }
            Sk::Raise(a, b) => { for e in [a, b].into_iter().flatten() { self.expr(e)? } }
            Sk::Try { body, handlers, orelse, fin, .. } => {
                self.sc().protects = true;
                self.body(body)?;
                for h in handlers {
                    if let Some(t) = &h.ty { self.expr(t)? }
                    if let Some(n) = h.name { self.bind(n); self.sc().deleted.insert(n); }
                    self.body(&h.body)?;
                }
                self.body(orelse)?;
                self.body(fin)?;
            }
            Sk::With(items, b, _) => {
                self.sc().protects = true;
                for (e, t) in items { self.expr(e)?; if let Some(t) = t { self.target(t)? } }
                self.body(b)?;
            }
            Sk::Import(xs) => for (m, a) in xs { self.bind(a.unwrap_or(m[0])) },
            Sk::From(_, _, names) => if let Some(ns) = names { for (n, a) in ns { self.bind(a.unwrap_or(*n)) } },
            Sk::Global(ns) => for n in ns {
                if self.sc().bound.contains(n) { return err(x.line, x.col, format!("name '\u{1}{n}\u{2}' is assigned to before global declaration")) }
                if self.sc().used.contains(n) { return err(x.line, x.col, format!("name '\u{1}{n}\u{2}' is used prior to global declaration")) }
                self.sc().globals.insert(*n);
            },
            Sk::Nonlocal(ns) => for n in ns {
                if self.sc().kind == Kind::Module { return err(x.line, x.col, "nonlocal declaration not allowed at module level") }
                if self.sc().bound.contains(n) { return err(x.line, x.col, format!("name '\u{1}{n}\u{2}' is assigned to before nonlocal declaration")) }
                // the name must exist in an enclosing function
                let mut p = self.sc().parent;
                let mut found = false;
                while let Some(sc) = self.m.get(&p) {
                    if sc.kind == Kind::Module { break }
                    if sc.kind != Kind::Class && (sc.bound.contains(n) || sc.nonlocals.contains(n)) { found = true; break }
                    p = sc.parent;
                }
                if !found {
                    // it may be bound later in the enclosing function: checked again when resolving
                    self.sc().uses.push(*n);
                }
                self.sc().nonlocals.insert(*n);
                self.usef(*n);
            },
            Sk::Del(xs) => for t in xs { self.del(t)? },
            Sk::Assert(a, b) => { self.expr(a)?; if let Some(b) = b { self.expr(b)? } }
            Sk::Match(e, cases) => {
                self.expr(e)?;
                for c in cases { self.pat(&c.pat)?; if let Some(g) = &c.guard { self.expr(g)? } self.body(&c.body)? }
            }
            Sk::Pass | Sk::Break | Sk::Continue => {}
        }
        Ok(())
    }
    fn del(&mut self, t: &E) -> C<()> {
        match &t.k {
            Ek::Name(n) => { self.bind(*n); self.sc().deleted.insert(*n); self.usef(*n); Ok(()) }
            Ek::Tuple(xs) | Ek::List(xs) => xs.iter().try_for_each(|x| self.del(x)),
            _ => self.expr(t),
        }
    }
    fn target(&mut self, t: &E) -> C<()> {
        match &t.k {
            Ek::Name(n) => { self.bind(*n); Ok(()) }
            Ek::Tuple(xs) | Ek::List(xs) => xs.iter().try_for_each(|x| self.target(x)),
            Ek::Star(x) => self.target(x),
            _ => self.expr(t),
        }
    }
    fn pat(&mut self, p: &Pat) -> C<()> {
        match p {
            Pat::Wild | Pat::Star(None) => {}
            Pat::Capture(n) | Pat::Star(Some(n)) => self.bind(*n),
            Pat::Value(e) => self.expr(e)?,
            Pat::Seq(xs) | Pat::Or(xs) => for x in xs { self.pat(x)? },
            Pat::Map(xs, r) => { for (k, x) in xs { self.expr(k)?; self.pat(x)? } if let Some(r) = r { self.bind(*r) } }
            Pat::Class(c, a, k) => { self.expr(c)?; for x in a { self.pat(x)? } for (_, x) in k { self.pat(x)? } }
            Pat::As(x, n) => { self.pat(x)?; self.bind(*n) }
        }
        Ok(())
    }
    fn arg(&mut self, a: &Arg) -> C<()> { match a { Arg::Pos(e) | Arg::Star(e) | Arg::Kw(_, e) | Arg::DStar(e) => self.expr(e) } }

    fn func(&mut self, f: &Func) -> C<()> {
        for d in &f.decorators { self.expr(d)? }
        for p in f.params.pos.iter().chain(&f.params.kwonly) { if let Some(d) = &p.default { self.expr(d)? } }
        let old = self.push(f.id, Kind::Func);
        for p in f.params.pos.iter().chain(&f.params.kwonly).chain(&f.params.vararg).chain(&f.params.kwarg) { self.bind(p.name) }
        self.body(&f.body)?;
        self.cur = old;
        if annotated(f) {
            let at_module = self.sc().kind == Kind::Module;
            if at_module { self.note(f)? }
            // annotations resolve against the module only, in their own thunk
            let old = self.push_in(f.id | ANN, Kind::Func, 0);
            for a in ann_list(f) { self.expr(a.1)? }
            self.cur = old;
            // inside a function or class they can also name something from there
            if !at_module { self.note(f)? }
        }
        Ok(())
    }
    /// Collect the names in the annotations of `f`, as this scope sees them.
    fn note(&mut self, f: &Func) -> C<()> {
        let c = self.sc();
        let (uses, used, had) = (std::mem::take(&mut c.uses), std::mem::take(&mut c.used), self.order.len());
        for a in ann_list(f) { self.expr(a.1)? }
        let plain = self.order.len() == had;
        let c = self.sc();
        let names = std::mem::replace(&mut c.uses, uses);
        c.used = used;
        for n in &names { self.usef(*n) }
        self.notes.insert(f.id, plain.then_some(names));
        Ok(())
    }

    fn expr(&mut self, e: &E) -> C<()> {
        match &e.k {
            Ek::Const(_) => {}
            Ek::Name(n) => {
                self.usef(*n);
                if *n == s::super_ { self.usef(s::__class__) }
                if *n == s::locals || *n == s::vars || *n == s::dir || *n == s::eval || *n == s::exec { self.sc().uses_locals = true }
            }
            Ek::FStr(ps) => self.fparts(ps)?,
            Ek::Bin(_, a, b) => { self.expr(a)?; self.expr(b)? }
            Ek::Un(_, a) | Ek::Star(a) | Ek::Attr(a, _) => self.expr(a)?,
            Ek::Bool(_, xs) | Ek::List(xs) | Ek::Tuple(xs) | Ek::Set(xs) => for x in xs { self.expr(x)? },
            Ek::Cmp(a, xs) => { self.expr(a)?; for (_, x) in xs { self.expr(x)? } }
            Ek::Call(f, args) => {
                // (the loop of an eaten one can be there twice, so a deep nest of them would be a huge code)
                if let Some((_, c)) = eats(f, args, &self.no) { if self.nest < 3 && !self.own.contains(&c.id) { self.eaten.insert(c.id); } }
                self.expr(f)?;
                for a in args { self.arg(a)? }
            }
            Ek::Index(a, b) => { self.expr(a)?; self.expr(b)? }
            Ek::Slice(a, b, c) => for x in [a, b, c].into_iter().flatten() { self.expr(x)? },
            Ek::Dict(xs) => for (k, v) in xs { if let Some(k) = k { self.expr(k)? } self.expr(v)? },
            Ek::Lambda(f) => self.func(f)?,
            Ek::IfExp(t) => { self.expr(&t.0)?; self.expr(&t.1)?; self.expr(&t.2)? }
            Ek::Comp(c) => {
                self.comp_iter(&c.gens[0].iter)?;
                let kind = self.comp_kind.replace(c.kind);
                let own = c.kind == CompKind::Gen && !self.eaten.contains(&c.id);
                let nest = self.nest;
                if c.kind == CompKind::Gen && !own { self.nest += 1 }
                let old = self.push(c.id, if own { Kind::Func } else { Kind::Comp });
                if own { self.bind(s::dot0) }
                for (i, g) in c.gens.iter().enumerate() {
                    if i > 0 { self.comp_iter(&g.iter)? }
                    self.target(&g.target)?;
                    for x in &g.ifs { self.expr(x)? }
                }
                self.expr(&c.elt)?;
                if let Some(v) = &c.val { self.expr(v)? }
                self.nest = nest;
                self.cur = old;
                self.comp_kind = kind;
            }
            Ek::Yield(x) => {
                if !self.in_func() { return err(e.line, e.col, "'yield' outside function") }
                self.no_yield(e)?;
                self.mark_yield();
                if let Some(x) = x { self.expr(x)? }
            }
            Ek::YieldFrom(x) => {
                if !self.in_func() { return err(e.line, e.col, "'yield from' outside function") }
                self.no_yield(e)?;
                self.mark_yield();
                self.expr(x)?;
            }
            Ek::Await(x) => {
                if !self.in_func() { return err(e.line, e.col, "'await' outside function") }
                self.expr(x)?;
            }
            Ek::Walrus(n, v) => {
                if self.in_iter { return err(e.line, e.col, "assignment expression cannot be used in a comprehension iterable expression") }
                self.expr(v)?;
                // binds in the nearest scope that is not a comprehension
                let cur = self.cur;
                let mut p = cur;
                while let Some(sc) = self.m.get(&p) {
                    let comp = sc.kind == Kind::Comp || (sc.kind == Kind::Func && sc.bound.contains(&s::dot0));
                    if !comp { break }
                    if sc.bound.contains(n) { return err(e.line, e.col, format!("assignment expression cannot rebind comprehension iteration variable '\u{1}{n}\u{2}'")) }
                    p = sc.parent;
                }
                if p != cur && self.m.get(&p).is_some_and(|sc| sc.kind == Kind::Class) { return err(e.line, e.col, "assignment expression within a comprehension cannot be used in a class body") }
                self.cur = p;
                self.bind(*n);
                self.sc().has_walrus = true;
                self.cur = cur;
                self.sc().has_walrus = true;
                if p != cur { self.usef(*n) }
            }
        }
        Ok(())
    }
    /// The iterable of a comprehension: no `:=` anywhere in it.
    fn comp_iter(&mut self, e: &E) -> C<()> {
        let old = std::mem::replace(&mut self.in_iter, true);
        let r = self.expr(e);
        self.in_iter = old;
        r
    }
    /// `yield` stands right in a comprehension (not in its first iterable, which runs outside).
    fn no_yield(&mut self, e: &E) -> C<()> {
        if !self.m.get(&self.cur).is_some_and(|sc| sc.kind == Kind::Comp || sc.bound.contains(&s::dot0)) { return Ok(()) }
        let k = match self.comp_kind { Some(CompKind::List) => "list comprehension", Some(CompKind::Set) => "set comprehension", Some(CompKind::Dict) => "dict comprehension", _ => "generator expression" };
        err(e.line, e.col, format!("'yield' inside {k}"))
    }
    fn in_func(&self) -> bool {
        let mut p = self.cur;
        while let Some(sc) = self.m.get(&p) {
            match sc.kind { Kind::Func => return true, Kind::Comp => p = sc.parent, _ => return false }
        }
        false
    }
    fn mark_yield(&mut self) {
        let mut p = self.cur;
        while let Some(sc) = self.m.get_mut(&p) {
            if sc.kind != Kind::Comp { sc.has_yield = true; return }
            p = sc.parent;
        }
    }
    fn fparts(&mut self, ps: &[FPart]) -> C<()> {
        for p in ps { if let FPart::Expr { e, spec, .. } = p { self.expr(e)?; self.fparts(spec)? } }
        Ok(())
    }

    /// The real frame a scope runs in (list/set/dict comprehensions run inline).
    fn frame(&self, mut id: u32) -> u32 {
        while let Some(sc) = self.m.get(&id) {
            if sc.kind != Kind::Comp { break }
            id = sc.parent;
        }
        id
    }

    /// Find which names are captured (cells) and which each function takes from outside.
    fn resolve(&mut self) -> C<()> {
        for id in self.order.clone() {
            let sc = &self.m[&id];
            let uses = sc.uses.clone();
            for n in uses {
                let sc = &self.m[&id];
                if sc.globals.contains(&n) || (sc.bound.contains(&n) && !sc.nonlocals.contains(&n)) { continue }
                if sc.kind == Kind::Module { continue }
                let nl = sc.nonlocals.contains(&n);
                let me = self.frame(id);
                let mut p = sc.parent;
                let mut def = None;
                while let Some(x) = self.m.get(&p) {
                    if x.kind == Kind::Module { break }
                    if x.kind == Kind::Class {
                        // a comprehension directly in a class body does not see class names
                        if n == s::__class__ || x.tparams.contains(&n) { def = Some(p); break }
                    } else {
                        if x.globals.contains(&n) { break }
                        if x.bound.contains(&n) { def = Some(p); break }
                    }
                    p = x.parent;
                }
                let Some(d) = def else {
                    if nl { return err(0, 0, format!("no binding for nonlocal '\u{1}{n}\u{2}' found")) }
                    continue;
                };
                let df = self.frame(d);
                if df == me { continue }
                self.m.get_mut(&d).unwrap().cells.insert(n);
                let mut f = me;
                while f != df {
                    let sc = self.m.get_mut(&f).unwrap();
                    if !sc.frees.contains(&n) { sc.frees.push(n) }
                    let p = sc.parent;
                    f = self.frame(p);
                }
            }
        }
        Ok(())
    }
}

fn annotated(f: &Func) -> bool { !f.is_lambda && !ann_list(f).is_empty() }
fn ann_list(f: &Func) -> Vec<(Sym, &E)> {
    let mut v: Vec<(Sym, &E)> = vec![];
    for p in f.params.pos.iter().chain(&f.params.vararg).chain(&f.params.kwonly).chain(&f.params.kwarg) {
        if let Some(a) = &p.ann { v.push((p.name, a)) }
    }
    if let Some(r) = &f.returns { v.push((s::kw_return, r)) }
    v
}

// ------------------------------------------------------------------------------------------ codegen

#[derive(Clone, Copy, Debug)]
enum Var { Reg(Reg), Cell(Reg), Global(u16), Name }

enum Block<'a> {
    Loop { brk: u32, cont: u32 },
    /// A `try` whose handlers cover the code (nothing to run when leaving).
    Except { seg: Seg },
    Finally { body: &'a [S], seg: Seg },
    With { m: Reg, is_async: bool, seg: Seg },
    /// An `except` body: leaving pops the handled exception (and unbinds its name).
    Handling { name: Option<Sym> },
    /// The body of an `except*` clause: no jump may leave it.
    Star,
}
#[derive(Clone, Copy)]
struct Seg { start: Option<u32>, target: u32, reg: Reg, depth: u16, handling: u16 }

struct Fun<'a> {
    scope: u32,
    code: Code,
    regs: HashMap<Sym, Reg>,
    comps: Vec<(u32, HashMap<Sym, Reg>)>,
    next: Reg,
    /// One past the last temporary of the statement so far.
    high: Reg,
    labels: Vec<u32>,
    blocks: Vec<Block<'a>>,
    bound: HashSet<Reg>,
    walrus: bool,
    kmap: std::collections::HashMap<KKey, u16>,
    pos: (u32, u32),
    is_async: bool,
    qual: String,
}

#[derive(PartialEq, Eq, Hash)]
enum KKey { None, Bool(bool), Int(i64), Float(u64), Str(std::sync::Arc<str>), Ellipsis }

/// `finals`: values of earlier turns can have finalizers, so statements look for them.
#[derive(Default)]
pub struct Opts { pub capture: bool, pub finals: bool }

struct Gen<'a, 'n> {
    names: &'n mut Interner,
    sc: Scopes,
    codes: Vec<Code>,
    globals: Vec<Sym>,
    gmap: HashMap<Sym, u16>,
    f: Vec<Fun<'a>>,
    future_ann: bool,
    captures: bool,
    /// Temporaries of a statement hold no reference past it.
    clear: bool,
}

/// Compile a module body. `globals`: slots an earlier unit of the same module already uses.
pub fn compile(body: &[S], names: &mut Interner, globals: Vec<Sym>, opts: Opts) -> C<Unit> {
    let r = compile_inner(body, names, globals, opts);
    r.map_err(|mut e| {
        // names in messages were written as marked ids
        while let (Some(a), Some(b)) = (e.msg.find('\u{1}'), e.msg.find('\u{2}')) {
            let id: u32 = e.msg[a + 1..b].parse().unwrap_or(0);
            let n = names.name(id).to_string();
            e.msg.replace_range(a..=b, &n);
        }
        e
    })
}

fn compile_inner(body: &[S], names: &mut Interner, globals: Vec<Sym>, opts: Opts) -> C<Unit> {
    let scan = |no, own| -> C<Scopes> {
        let mut sc = Scopes { m: HashMap::default(), order: vec![], cur: 0, eaten: HashSet::default(), no, own, nest: 0, notes: HashMap::default(), times: HashMap::default(), loops: 0, comp_kind: None, in_iter: false };
        sc.push(0, Kind::Module);
        sc.cur = 0;
        sc.body(body)?;
        Ok(sc)
    };
    let mut sc = scan(HashSet::default(), HashSet::default())?;
    if !sc.eaten.is_empty() {
        let no: HashSet<Sym> = sc.m.values().flat_map(|x| x.bound.iter()).filter(|n| Eat::of(**n).is_some()).copied().collect();
        let mut own = HashSet::default();
        for (id, x) in &sc.m {
            if !x.used.iter().any(|n| looks(*n) || *n == s::super_) { continue }
            let (mut id, mut x) = (*id, x);
            while x.kind == Kind::Comp {
                if sc.eaten.contains(&id) { own.insert(id); }
                id = x.parent;
                let Some(up) = sc.m.get(&id) else { break };
                x = up;
            }
        }
        if !no.is_empty() || !own.is_empty() { sc = scan(no, own)? }
    }
    sc.resolve()?;
    // a documented module needs the slot even if its code never names `__doc__`
    let mut globals = globals;
    if docstring(body).is_some() && !globals.contains(&s::__doc__) { globals.push(s::__doc__) }
    let gmap = globals.iter().enumerate().map(|(i, n)| (*n, i as u16)).collect();
    let future_ann = body.iter().any(|x| matches!(&x.k, Sk::From(m, 0, Some(ns)) if m.len() == 1 && names.name(m[0]) == "__future__" && ns.iter().any(|n| names.name(n.0) == "annotations")));
    let finalize = opts.finals || sc.m.values().any(|x| x.has_yield && x.protects || x.kind == Kind::Class && x.bound.contains(&s::__del__));
    // a file closes when the statement that opened it ends
    let files = sc.m.values().any(|x| x.used.contains(&s::open) || x.bound.iter().any(|n| matches!(names.name(*n), "pathlib" | "Path" | "io" | "gzip" | "codecs" | "tempfile")));
    let mut g = Gen { names, sc, codes: vec![], globals, gmap, f: vec![], future_ann, captures: false, clear: finalize || files };
    g.enter(0, s::module_name, String::new(), false);
    let n = body.len();
    for (i, x) in body.iter().enumerate() {
        if opts.capture && i + 1 == n {
            if let Sk::Expr(e) = &x.k {
                g.at(x.line, x.col);
                let r = g.expr(e)?;
                g.op(Op::SetResult { a: r });
                g.captures = true;
                continue;
            }
        }
        g.stmt(x)?;
    }
    let k = g.konst(K::None)?;
    g.op(Op::Ret { a: k });
    let doc = docstring(body);
    let main = g.leave(doc)?;
    Ok(Unit { codes: g.codes, main, globals: g.globals, captures: g.captures, turn: 0, finalize })
}

fn docstring(b: &[S]) -> Option<std::sync::Arc<str>> {
    match b.first() { Some(S { k: Sk::Expr(E { k: Ek::Const(K::Str(t)), .. }), .. }) => Some(clean_doc(t).into()), _ => None }
}
/// A docstring without the indentation its lines share (tabs count to the next multiple of 8).
fn clean_doc(t: &str) -> String {
    let mut text = String::with_capacity(t.len());
    let mut col = 0;
    for c in t.chars() {
        match c {
            '\t' => { let k = 8 - col % 8; text.extend(std::iter::repeat_n(' ', k)); col += k }
            '\n' => { text.push(c); col = 0 }
            _ => { text.push(c); col += 1 }
        }
    }
    let indent = |l: &str| l.len() - l.trim_start_matches(' ').len();
    let margin = text.split('\n').skip(1).filter(|l| indent(l) < l.len()).map(indent).min().unwrap_or(0);
    let mut o = String::with_capacity(text.len());
    for (i, l) in text.split('\n').enumerate() {
        if i > 0 { o.push('\n') }
        o.push_str(&l[if i == 0 { indent(l) } else { indent(l).min(margin) }..]);
    }
    o
}

impl<'a> Gen<'a, '_> {
    fn fun(&mut self) -> &mut Fun<'a> { self.f.last_mut().expect("function") }
    fn fr(&self) -> &Fun<'a> { self.f.last().expect("function") }
    fn at(&mut self, line: u32, col: u32) { self.fun().pos = (line, col) }
    fn op(&mut self, o: Op) { let f = self.fun(); if let Op::CallMethod { name: s::locals | s::vars | s::dir | s::eval | s::exec, .. } = o { f.code.open = true } f.code.ops.push(o); let p = f.pos; f.code.lines.push(p) }
    fn pc(&self) -> u32 { self.fr().code.ops.len() as u32 }
    fn fail<T>(&self, msg: impl Into<String>) -> C<T> { let p = self.fr().pos; err(p.0, p.1, msg) }

    fn enter(&mut self, scope: u32, name: Sym, qual: String, is_async: bool) {
        let sc = &self.sc.m[&scope];
        let walrus = sc.has_walrus;
        let code = Code { name, qualname: qual.clone(), is_async, line: 0, ..Default::default() };
        self.f.push(Fun { scope, code, regs: HashMap::default(), comps: vec![], next: 0, high: 0, labels: vec![], blocks: vec![], bound: HashSet::default(), walrus, kmap: Default::default(), pos: (0, 0), is_async, qual });
    }
    /// Finish the function: resolve labels and store it. Returns its index.
    fn leave(&mut self, doc: Option<std::sync::Arc<str>>) -> C<usize> {
        let f = self.f.pop().expect("function");
        let mut c = f.code;
        let l = &f.labels;
        for (pc, o) in c.ops.iter_mut().enumerate() {
            let back = matches!(o, Op::Loop { .. });
            match o {
                Op::Jmp { t } | Op::Loop { t } | Op::JT { t, .. } | Op::JF { t, .. } | Op::JCmp { t, .. } | Op::ForIter { t, .. } | Op::ForPair { t, .. } | Op::Eats { t, .. } => {
                    *t = l[*t as usize];
                    // only `Loop` may go back: it checks the budget
                    if !back && *t as usize <= pc { return err(0, 0, "a loop without a budget check") }
                }
                _ => {}
            }
        }
        for h in &mut c.handlers { h.target = l[h.target as usize] }
        c.handlers.retain(|h| h.start < h.end);
        c.doc = doc;
        // (the last ones are for machine code: it keeps operands there that a call could lose)
        c.nregs = c.nregs.max(f.next) + SCRATCH;
        self.codes.push(c);
        if self.codes.len() > 60_000 { return err(0, 0, "too many functions") }
        Ok(self.codes.len() - 1)
    }

    fn tmp(&mut self) -> C<Reg> { self.tmps(1) }
    fn tmps(&mut self, n: usize) -> C<Reg> {
        let f = self.fun();
        let r = f.next;
        let e = r as usize + n;
        if e >= CONST as usize - 1 { return self.fail("too many values in one function") }
        f.next = e as u16;
        f.code.nregs = f.code.nregs.max(f.next);
        f.high = f.high.max(f.next);
        Ok(r)
    }
    fn mark(&self) -> Reg { self.fr().next }
    fn release(&mut self, m: Reg) { self.fun().next = m }

    fn label(&mut self) -> u32 { let f = self.fun(); f.labels.push(u32::MAX); f.labels.len() as u32 - 1 }
    fn here(&mut self, l: u32) { let pc = self.pc(); self.fun().labels[l as usize] = pc }

    fn konst(&mut self, k: K) -> C<Reg> {
        let key = match &k {
            K::None => Some(KKey::None), K::Bool(b) => Some(KKey::Bool(*b)), K::Int(n) => Some(KKey::Int(*n)), K::Float(f) => Some(KKey::Float(f.to_bits())),
            K::Str(t) => Some(KKey::Str(t.clone())), K::Ellipsis => Some(KKey::Ellipsis), _ => None,
        };
        if let Some(k) = &key { if let Some(i) = self.fr().kmap.get(k) { return Ok(CONST + i) } }
        let i = self.fr().code.consts.len();
        self.fun().code.consts.push(k);
        if i >= 0x4000 {
            let d = self.tmp()?;
            self.op(Op::LoadK { d, k: i as u32 });
            return Ok(d);
        }
        if let Some(k) = key { self.fun().kmap.insert(k, i as u16); }
        Ok(CONST + i as u16)
    }
    fn const_index(&mut self, k: K) -> u32 { let c = &mut self.fun().code.consts; c.push(k); c.len() as u32 - 1 }

    fn global(&mut self, n: Sym) -> C<u16> {
        if matches!(n, s::locals | s::vars | s::dir | s::eval | s::exec) { self.fun().code.open = true }
        if let Some(g) = self.gmap.get(&n) { return Ok(GLOBAL + g) }
        let i = self.globals.len();
        if i >= 0x3fff { return self.fail("too many global names") }
        self.globals.push(n);
        self.gmap.insert(n, i as u16);
        Ok(GLOBAL + i as u16)
    }

    fn var(&mut self, n: Sym) -> C<Var> {
        let f = self.fr();
        let in_comp = !f.comps.is_empty();
        for (id, m) in f.comps.iter().rev() {
            if let Some(r) = m.get(&n) {
                return Ok(if self.sc.m[id].cells.contains(&n) { Var::Cell(*r) } else { Var::Reg(*r) });
            }
        }
        let sc = &self.sc.m[&f.scope];
        if sc.kind == Kind::Module || sc.globals.contains(&n) { return Ok(Var::Global(self.global(n)?)) }
        if sc.kind == Kind::Class {
            if sc.frees.contains(&n) { return Ok(Var::Cell(f.regs[&n])) }
            if sc.bound.contains(&n) && !in_comp { return Ok(Var::Name) }
            if sc.tparams.contains(&n) { return Ok(Var::Cell(f.regs[&n])) }
            return Ok(Var::Global(self.global(n)?));
        }
        if let Some(r) = f.regs.get(&n) {
            return Ok(if sc.cells.contains(&n) || sc.frees.contains(&n) { Var::Cell(*r) } else { Var::Reg(*r) });
        }
        Ok(Var::Global(self.global(n)?))
    }

    /// A name in a class body that an object from `__prepare__` may know.
    fn asks(&self, n: Sym) -> bool { let f = self.fr(); let sc = &self.sc.m[&f.scope]; sc.prepared && f.comps.is_empty() && !sc.globals.contains(&n) }
    /// Read a name as an operand. `later`: other operands run before it is used.
    fn read(&mut self, n: Sym, later: bool) -> C<Reg> {
        match self.var(n)? {
            Var::Reg(r) => {
                let deleted = { let f = self.fr(); self.sc.m[&f.scope].deleted.contains(&n) };
                if deleted || !self.fr().bound.contains(&r) {
                    self.op(Op::Check { r, n });
                    if !deleted { self.fun().bound.insert(r); }
                }
                if later && self.fr().walrus {
                    let d = self.tmp()?;
                    self.op(Op::Mov { d, a: r });
                    return Ok(d);
                }
                Ok(r)
            }
            Var::Cell(c) => { let d = self.tmp()?; self.op(Op::LoadDeref { d, c }); Ok(d) }
            Var::Global(_) if self.asks(n) => { let d = self.tmp()?; self.op(Op::LoadName { d, n }); Ok(d) }
            Var::Global(g) => {
                if later { let d = self.tmp()?; self.op(Op::Mov { d, a: g }); return Ok(d) }
                Ok(g)
            }
            Var::Name => { let d = self.tmp()?; self.op(Op::LoadName { d, n }); Ok(d) }
        }
    }
    fn store(&mut self, n: Sym, a: Reg) -> C<()> {
        match self.var(n)? {
            Var::Reg(r) => { if r != a { self.op(Op::Mov { d: r, a }) } self.fun().bound.insert(r); }
            Var::Cell(c) => self.op(Op::StoreDeref { c, a }),
            Var::Global(g) => if g != a { self.op(Op::Mov { d: g, a }) },
            Var::Name => self.op(Op::StoreName { a, n }),
        }
        Ok(())
    }
    /// Bind a type parameter: in a class body, in a cell of its own.
    /// Make a type parameter in `r` and give it its name.
    fn type_param(&mut self, t: &'a TParam, r: Reg) -> C<()> {
        match &t.make { Some(m) => self.expr_to(m, r)?, None => self.op(Op::TypeVar { d: r, n: t.name }) }
        self.store_type(t.name, r)
    }
    fn store_type(&mut self, n: Sym, a: Reg) -> C<()> {
        let f = self.fr();
        if self.sc.m[&f.scope].tparams.contains(&n) { let c = f.regs[&n]; self.op(Op::StoreDeref { c, a }); return Ok(()) }
        self.store(n, a)
    }
    fn unbind(&mut self, n: Sym) -> C<()> {
        match self.var(n)? {
            Var::Reg(r) => { self.op(Op::Unset { r }); self.fun().bound.remove(&r); }
            Var::Cell(c) => self.op(Op::DelDeref { c, n: 0 }),
            Var::Global(g) => self.op(Op::Unset { r: g }),
            // (it is `name = None; del name`: the body may have deleted it)
            Var::Name => { let a = self.konst(K::None)?; self.op(Op::StoreName { a, n }); self.op(Op::DelName { n }) }
        }
        Ok(())
    }

    // ------------------------------------------------------------------------------- expressions

    /// Evaluate into any operand: a local, constant, global, or a fresh temporary.
    fn expr(&mut self, e: &'a E) -> C<Reg> { self.operand(e, false) }
    /// The iterable of a loop: CPython walks the constant set of a display itself, not a copy.
    fn loop_iter(&mut self, e: &'a E) -> C<Reg> {
        if let Ek::Set(xs) = &e.k { if xs.iter().all(constant) { let d = self.tmp()?; self.at(e.line, e.col); self.seq(xs, d, 2)?; return Ok(d) } }
        self.expr(e)
    }

    fn operand(&mut self, e: &'a E, later: bool) -> C<Reg> {
        match &e.k {
            Ek::Const(k) => self.konst(k.clone()),
            Ek::Name(n) => { self.at(e.line, e.col); self.read(*n, later) }
            _ => {
                if let Some(k) = fold(e) { return self.konst(k) }
                let d = self.tmp()?;
                self.expr_to(e, d)?;
                Ok(d)
            }
        }
    }
    fn simple(e: &E) -> bool { matches!(e.k, Ek::Const(_) | Ek::Name(_)) }

    /// Evaluate into register (or global) `d`.
    fn expr_to(&mut self, e: &'a E, d: Reg) -> C<()> {
        let m = self.mark();
        self.at(e.line, e.col);
        match &e.k {
            // a global that names itself still needs the copy: the value may come from the builtins, or be missing
            Ek::Const(_) | Ek::Name(_) => { let a = self.expr(e)?; if a != d || (matches!(e.k, Ek::Name(_)) && a >= CONST) { self.op(Op::Mov { d, a }) } }
            Ek::Bin(op, a, b) => {
                if let Some(k) = fold(e) { let a = self.konst(k)?; self.op(Op::Mov { d, a }); return Ok(()) }
                let ra = self.operand(a, !Self::simple(b))?;
                let rb = self.expr(b)?;
                self.at(e.line, e.col);
                self.op(match op {
                    BinOp::Add => Op::Add { d, a: ra, b: rb },
                    BinOp::Sub => Op::Sub { d, a: ra, b: rb },
                    BinOp::Mul => Op::Mul { d, a: ra, b: rb },
                    op => Op::Bin { op: *op, d, a: ra, b: rb },
                });
            }
            Ek::Un(UnOp::Not, a) => { let a = self.expr(a)?; self.op(Op::Not { d, a }) }
            Ek::Un(op, a) => { let a = self.expr(a)?; self.at(e.line, e.col); self.op(Op::Un { op: *op, d, a }) }
            Ek::Bool(and, xs) => {
                // evaluate into a temporary: `d` may be read by a later operand (`x = x and y`)
                let t = self.tmp()?;
                let end = self.label();
                for (i, x) in xs.iter().enumerate() {
                    let before = self.fr().bound.clone();
                    self.expr_to(x, t)?;
                    if i > 0 { self.fun().bound = before }
                    if i + 1 < xs.len() { self.op(if *and { Op::JF { a: t, t: end } } else { Op::JT { a: t, t: end } }) }
                }
                self.here(end);
                self.op(Op::Mov { d, a: t });
            }
            Ek::Cmp(a, ops) if ops.len() == 1 => {
                let (op, b) = &ops[0];
                let ra = self.operand(a, !Self::simple(b))?;
                let rb = self.expr(b)?;
                self.at(e.line, e.col);
                self.op(Op::Cmp { op: *op, d, a: ra, b: rb });
            }
            Ek::Cmp(a, ops) => {
                let end = self.label();
                let t = self.tmp()?;
                let mut l = self.operand(a, true)?;
                for (i, (op, b)) in ops.iter().enumerate() {
                    let r = self.operand(b, true)?;
                    self.at(e.line, e.col);
                    self.op(Op::Cmp { op: *op, d: t, a: l, b: r });
                    if i + 1 < ops.len() { self.op(Op::JF { a: t, t: end }) }
                    l = r;
                }
                self.here(end);
                self.op(Op::Mov { d, a: t });
            }
            Ek::IfExp(t) => {
                let (els, end) = (self.label(), self.label());
                let r = self.tmp()?;
                self.cond(&t.0, false, els)?;
                let before = self.fr().bound.clone();
                self.expr_to(&t.1, r)?;
                self.op(Op::Jmp { t: end });
                self.here(els);
                self.fun().bound = before.clone();
                self.expr_to(&t.2, r)?;
                self.here(end);
                self.fun().bound = before;
                self.op(Op::Mov { d, a: r });
            }
            Ek::Attr(a, n) => { let a = self.expr(a)?; self.at(e.line, e.col); self.op(Op::GetAttr { d, a, n: *n }) }
            Ek::Index(a, i) => {
                let ra = self.operand(a, !Self::simple(i))?;
                let ri = self.expr(i)?;
                self.at(e.line, e.col);
                self.op(Op::GetItem { d, a: ra, i: ri });
            }
            Ek::Slice(a, b, c) => {
                let r = self.tmps(3)?;
                for (i, x) in [a, b, c].into_iter().enumerate() {
                    match x {
                        Some(x) => self.expr_to(x, r + i as u16)?,
                        None => { let k = self.konst(K::None)?; self.op(Op::Mov { d: r + i as u16, a: k }) }
                    }
                }
                self.op(Op::MkSlice { d, s: r });
            }
            Ek::List(xs) => self.seq(xs, d, 0)?,
            Ek::Tuple(xs) => {
                if let Some(k) = fold(e) { let a = self.konst(k)?; self.op(Op::Mov { d, a }); return Ok(()) }
                self.seq(xs, d, 1)?
            }
            Ek::Set(xs) => {
                self.seq(xs, d, 2)?;
                // CPython builds a display of 3 or more constants as a copy of a constant set,
                // which gives another order when keys collide
                if xs.len() > 2 && xs.iter().all(constant) { self.op(Op::SetCopy { d }) }
            }
            Ek::Dict(xs) => self.dict(xs, d)?,
            Ek::FStr(ps) => self.fstr(ps, d)?,
            Ek::Call(f, args) => self.call(e, f, args, d)?,
            Ek::Lambda(f) => self.func(f, d)?,
            Ek::Comp(c) => self.comp(c, d)?,
            Ek::Walrus(n, v) => {
                let t = self.tmp()?;
                self.expr_to(v, t)?;
                self.store_outer(*n, t)?;
                self.op(Op::Mov { d, a: t });
            }
            Ek::Yield(x) => {
                let a = match x { Some(x) => self.expr(x)?, None => self.konst(K::None)? };
                self.at(e.line, e.col);
                self.op(Op::Yield { d, a });
            }
            Ek::YieldFrom(x) => {
                if self.fr().is_async { return err(e.line, e.col, "'yield from' inside async function") }
                let t = self.tmp()?;
                let a = self.expr(x)?;
                self.at(e.line, e.col);
                self.op(Op::GetYieldFromIter { d: t, a });
                self.op(Op::YieldFrom { d, a: t });
            }
            Ek::Await(x) => {
                if !self.fr().is_async { return err(e.line, e.col, "'await' outside async function") }
                let a = self.expr(x)?;
                self.at(e.line, e.col);
                self.await_(d, a)?;
            }
            Ek::Star(_) => return err(e.line, e.col, "can't use starred expression here"),
        }
        self.release(m);
        Ok(())
    }

    fn await_(&mut self, d: Reg, a: Reg) -> C<()> {
        let t = self.tmp()?;
        self.op(Op::GetAwaitable { d: t, a });
        self.op(Op::YieldFrom { d, a: t });
        Ok(())
    }

    /// A walrus target: past the comprehensions around it.
    fn store_outer(&mut self, n: Sym, a: Reg) -> C<()> {
        let comps = std::mem::take(&mut self.fun().comps);
        let r = self.store(n, a);
        // the comprehension may run zero times
        if !comps.is_empty() { if let Ok(Var::Reg(r)) = self.var(n) { self.fun().bound.remove(&r); } }
        self.fun().comps = comps;
        r
    }

    fn seq(&mut self, xs: &'a [E], d: Reg, kind: u8) -> C<()> {
        let star = xs.iter().any(|x| matches!(x.k, Ek::Star(_)));
        if !star && xs.len() <= 64 {
            let r = self.tmps(xs.len())?;
            for (i, x) in xs.iter().enumerate() { self.expr_to(x, r + i as u16)? }
            let n = xs.len() as u32;
            self.op(match kind { 0 => Op::List { d, s: r, n }, 1 => Op::Tuple { d, s: r, n }, _ => Op::Set { d, s: r, n } });
            return Ok(());
        }
        let l = self.tmp()?;
        self.op(if kind == 2 { Op::Set { d: l, s: 0, n: 0 } } else { Op::List { d: l, s: 0, n: 0 } });
        for x in xs {
            let m = self.mark();
            if let Ek::Star(x) = &x.k {
                let a = self.expr(x)?;
                self.op(if kind == 2 { Op::SetUpdate { l, a } } else { Op::ListExtend { l, a } });
            } else {
                let a = self.expr(x)?;
                self.op(if kind == 2 { Op::SetAdd { l, a } } else { Op::ListAppend { l, a } });
            }
            self.release(m);
        }
        self.op(if kind == 1 { Op::ListToTuple { d, a: l } } else { Op::Mov { d, a: l } });
        Ok(())
    }
    fn dict(&mut self, xs: &'a [(Option<E>, E)], d: Reg) -> C<()> {
        if xs.len() <= 32 && xs.iter().all(|x| x.0.is_some()) {
            let r = self.tmps(xs.len() * 2)?;
            for (i, (k, v)) in xs.iter().enumerate() {
                self.expr_to(k.as_ref().unwrap(), r + 2 * i as u16)?;
                self.expr_to(v, r + 2 * i as u16 + 1)?;
            }
            self.op(Op::Dict { d, s: r, n: xs.len() as u32 });
            return Ok(());
        }
        let l = self.tmp()?;
        self.op(Op::Dict { d: l, s: 0, n: 0 });
        for (k, v) in xs {
            let m = self.mark();
            match k {
                Some(k) => {
                    let k = self.operand(k, !Self::simple(v))?;
                    let v = self.expr(v)?;
                    self.op(Op::DictPut { d: l, k, v });
                }
                None => { let a = self.expr(v)?; self.op(Op::DictMerge { d: l, a, call: false }) }
            }
            self.release(m);
        }
        self.op(Op::Mov { d, a: l });
        Ok(())
    }

    fn fstr(&mut self, ps: &'a [FPart], d: Reg) -> C<()> {
        if ps.len() > 1000 { return self.fail("f-string has too many parts") }
        // (neighbours are joined, so text without a value is one part)
        if let [] | [FPart::Lit(_)] = ps { let l = match ps { [FPart::Lit(l)] => l.as_str(), _ => "" }; let a = self.konst(K::Str(l.into()))?; self.op(Op::Mov { d, a }); return Ok(()) }
        let r = self.tmps(ps.len())?;
        for (i, p) in ps.iter().enumerate() {
            let t = r + i as u16;
            match p {
                FPart::Lit(l) => { let a = self.konst(K::Str(l.as_str().into()))?; self.op(Op::Mov { d: t, a }) }
                FPart::Expr { e, conv, spec, .. } => {
                    let m = self.mark();
                    let a = self.operand(e, !spec.is_empty())?;
                    let sp = match spec.as_slice() {
                        [] => self.konst(K::Str("".into()))?,
                        [FPart::Lit(l)] => self.konst(K::Str(l.as_str().into()))?,
                        sp => { let x = self.tmp()?; self.fstr(sp, x)?; x }
                    };
                    self.at(e.line, e.col);
                    self.op(Op::Format { d: t, a, spec: sp, conv: conv.map_or(0, |c| c as u8) });
                    self.release(m);
                }
            }
        }
        if ps.len() == 1 { self.op(Op::Mov { d, a: r }) } else { self.op(Op::Concat { d, s: r, n: ps.len() as u16 }) }
        Ok(())
    }

    /// A call that consumes a generator expression: the loop runs here. `false`: another call.
    fn eat(&mut self, e: &'a E, f: &'a E, args: &'a [Arg], d: Reg) -> C<bool> {
        let Some((eat, c)) = eats(f, args, &self.sc.no) else { return Ok(false) };
        if !self.sc.eaten.contains(&c.id) { return Ok(false) }
        // everything is evaluated in the order of the call: callee, first iterable, the rest
        let r = self.tmps(args.len() + 1)?;
        self.expr_to(if let (Eat::Join, Ek::Attr(o, _)) = (eat, &f.k) { o } else { f }, r)?;
        let first = self.tmp()?;
        let a = self.loop_iter(&c.gens[0].iter)?;
        self.at(c.gens[0].iter.line, c.gens[0].iter.col);
        self.op(Op::GetIter { d: first, a });
        let mut kws = vec![];
        for (i, a) in args.iter().enumerate().skip(1) {
            match a { Arg::Pos(x) => self.expr_to(x, r + 1 + i as u16)?, Arg::Kw(k, x) => { kws.push(*k); self.expr_to(x, r + 1 + i as u16)? } _ => {} }
        }
        let extra = (args.len() > 1).then_some(r + 2);
        let (line, col) = if eat == Eat::Join { (f.line, f.col) } else { (e.line, e.col) };
        let bound = self.comp_names(c)?;
        self.at(line, col);
        let (other, end) = (self.label(), self.label());
        let x = Eater { leaf: Leaf::Append, start: 0, line, col };
        let check = Op::Eats { a: r, w: eat.word(), t: other };
        // the call itself, on an argument that is ready in `r + 1`
        let call = |g: &mut Self| {
            g.at(line, col);
            let n = args.len() as u16;
            if eat == Eat::Join { g.op(Op::CallMethod { d, s: r, n, name: s::join }) } else if kws.is_empty() { g.op(Op::Call { d, s: r, n }) } else {
                let k = &mut g.fun().code.kwnames;
                k.push(kws.clone());
                let kw = k.len() as u32 - 1;
                g.op(Op::CallKw { d, s: r, n, kw });
            }
        };
        if matches!(eat, Eat::List | Eat::Tuple | Eat::Sorted | Eat::Join) {
            // a list is made in any case
            let acc = r + 1;
            self.op(Op::List { d: acc, s: 0, n: 0 });
            self.eaten(c, acc, first, x)?;
            self.op(check);
            match eat { Eat::List => self.op(Op::Mov { d, a: acc }), Eat::Tuple => self.op(Op::ListToTuple { d, a: acc }), _ => call(self) }
            self.op(Op::Jmp { t: end });
            self.here(other);
            self.op(Op::GetIter { d: acc, a: acc });
            call(self);
        } else {
            let acc = if matches!(eat, Eat::Set | Eat::FrozenSet | Eat::Dict) { r + 1 } else { self.tmps(2)? };
            let hit = self.label();
            self.op(check);
            match eat {
                Eat::Set | Eat::FrozenSet => self.op(Op::Set { d: acc, s: 0, n: 0 }),
                Eat::Dict => self.op(Op::Dict { d: acc, s: 0, n: 0 }),
                Eat::Sum => {
                    let a = match extra { Some(a) => a, None => self.konst(K::Int(0))? };
                    self.op(Op::Mov { d: acc, a });
                    let a = self.konst(K::Float(0.0))?;
                    self.op(Op::Mov { d: acc + 1, a });
                }
                _ => self.op(Op::Unset { r: acc }),
            }
            let leaf = match eat {
                Eat::Set | Eat::FrozenSet => Leaf::Add, Eat::Dict => Leaf::Put, Eat::Sum => Leaf::Sum, Eat::Min => Leaf::Best(false), Eat::Max => Leaf::Best(true),
                Eat::Any => Leaf::If(true, hit), Eat::All => Leaf::If(false, hit), _ => Leaf::First(hit),
            };
            self.eaten(c, acc, first, Eater { leaf, ..x })?;
            match eat {
                Eat::Set | Eat::Dict => self.op(Op::Mov { d, a: acc }),
                Eat::FrozenSet => call(self),
                Eat::Sum => self.op(Op::SumEnd { d, s: acc }),
                Eat::Min | Eat::Max => self.op(Op::BestEnd { d, s: acc, b: extra.unwrap_or(acc), max: eat == Eat::Max }),
                _ => {
                    let (out, item) = if eat == Eat::Next { (extra.unwrap_or(acc), acc) } else { (self.konst(K::Bool(eat == Eat::All))?, self.konst(K::Bool(eat == Eat::Any))?) };
                    self.op(Op::Mov { d, a: out });
                    self.op(Op::Jmp { t: end });
                    self.here(hit);
                    self.op(Op::Mov { d, a: item });
                }
            }
            self.op(Op::Jmp { t: end });
            // the name has another value: that gets an iterator over the items
            self.here(other);
            self.fun().bound = bound.clone();
            self.op(Op::List { d: r + 1, s: 0, n: 0 });
            self.eaten(c, r + 1, first, x)?;
            self.op(Op::GetIter { d: r + 1, a: r + 1 });
            call(self);
        }
        self.here(end);
        // (what it went through ends here, before anybody uses the result)
        if self.clear { let to = self.fr().high; self.op(Op::Final { from: first, to }) }
        self.fun().bound = bound;
        self.fun().comps.pop();
        Ok(true)
    }
    fn eaten(&mut self, c: &'a Comp, acc: Reg, first: Reg, x: Eater) -> C<()> {
        let start = self.pc();
        self.gens(c, 0, Some((acc, first)), Some(Eater { start, ..x }))?;
        self.at(x.line, x.col);
        Ok(())
    }
    fn call(&mut self, e: &'a E, f: &'a E, args: &'a [Arg], d: Reg) -> C<()> {
        if self.eat(e, f, args, d)? { return Ok(()) }
        let plain = args.len() < 200 && args.iter().all(|a| matches!(a, Arg::Pos(_) | Arg::Kw(..)));
        let nkw = args.iter().filter(|a| matches!(a, Arg::Kw(..))).count();
        if plain {
            // zero-argument super()
            if let (Ek::Name(s::super_), true) = (&f.k, args.is_empty()) {
                let has_class = matches!(self.var(s::__class__), Ok(Var::Cell(_)));
                let first = self.fr().code.params.first().copied();
                if let (true, Some(p)) = (has_class, first) {
                    let r = self.tmps(3)?;
                    let a = self.read(s::super_, false)?;
                    self.op(Op::Mov { d: r, a });
                    let a = self.read(s::__class__, false)?;
                    self.op(Op::Mov { d: r + 1, a });
                    let a = self.read(p, false)?;
                    self.op(Op::Mov { d: r + 2, a });
                    self.at(e.line, e.col);
                    self.op(Op::Call { d, s: r, n: 2 });
                    return Ok(());
                }
            }
            if let Ek::Attr(o, name) = &f.k {
                if nkw == 0 && *name != s::__class__ {
                    let r = self.tmps(args.len() + 1)?;
                    self.expr_to(o, r)?;
                    for (i, a) in args.iter().enumerate() { if let Arg::Pos(x) = a { self.expr_to(x, r + 1 + i as u16)? } }
                    self.at(f.line, f.col);
                    let name = *name;
                    self.op(Op::CallMethod { d, s: r, n: args.len() as u16, name });
                    return Ok(());
                }
            }
            let r = self.tmps(args.len() + 1)?;
            self.expr_to(f, r)?;
            let mut kws = vec![];
            // evaluation order is source order; keywords always follow positionals here
            for (i, a) in args.iter().enumerate() {
                match a {
                    Arg::Pos(x) => self.expr_to(x, r + 1 + i as u16)?,
                    Arg::Kw(k, x) => { kws.push(*k); self.expr_to(x, r + 1 + i as u16)? }
                    _ => {}
                }
            }
            self.at(e.line, e.col);
            let n = args.len() as u16;
            if nkw == 0 { self.op(Op::Call { d, s: r, n }) } else {
                let k = &mut self.fun().code.kwnames;
                k.push(kws);
                let kw = k.len() as u32 - 1;
                self.op(Op::CallKw { d, s: r, n, kw });
            }
            return Ok(());
        }
        let r = self.tmps(3)?;
        self.expr_to(f, r)?;
        self.args_ex(args, r + 1)?;
        self.at(e.line, e.col);
        self.op(Op::CallEx { d, f: r, a: r + 1, k: r + 2 });
        Ok(())
    }
    /// Build a positional list in `r` and a keyword dict in `r + 1`.
    fn args_ex(&mut self, args: &'a [Arg], r: Reg) -> C<()> {
        self.op(Op::List { d: r, s: 0, n: 0 });
        self.op(Op::Dict { d: r + 1, s: 0, n: 0 });
        for a in args {
            let m = self.mark();
            match a {
                Arg::Pos(x) => { let a = self.expr(x)?; self.op(Op::ListAppend { l: r, a }) }
                Arg::Star(x) => { let a = self.expr(x)?; self.at(x.line, x.col); self.op(Op::ListExtend { l: r, a }) }
                Arg::Kw(k, x) => {
                    let name: std::sync::Arc<str> = self.names.name(*k).into();
                    let v = self.expr(x)?;
                    let k = self.konst(K::Str(name))?;
                    self.op(Op::DictPut { d: r + 1, k, v });
                }
                Arg::DStar(x) => { let a = self.expr(x)?; self.at(x.line, x.col); self.op(Op::DictMerge { d: r + 1, a, call: true }) }
            }
            self.release(m);
        }
        Ok(())
    }

    /// Jump to `l` when the truth of `e` is `want`; fall through otherwise.
    fn cond(&mut self, e: &'a E, want: bool, l: u32) -> C<()> {
        let m = self.mark();
        self.at(e.line, e.col);
        match &e.k {
            Ek::Un(UnOp::Not, x) => self.cond(x, !want, l)?,
            Ek::Const(k) => {
                let t = match k { K::None => false, K::Bool(b) => *b, K::Int(n) => *n != 0, K::Float(f) | K::Imag(f) => *f != 0.0, K::Str(t) => !t.is_empty(), _ => true };
                if t == want { self.op(Op::Jmp { t: l }) }
            }
            Ek::Bool(and, xs) => {
                if *and != want {
                    // `and` jumping on false (or `or` jumping on true): any operand decides
                    for (i, x) in xs.iter().enumerate() {
                        let before = self.fr().bound.clone();
                        self.cond(x, want, l)?;
                        if i > 0 { self.fun().bound = before }
                    }
                } else {
                    let skip = self.label();
                    for (i, x) in xs.iter().enumerate() {
                        let before = self.fr().bound.clone();
                        if i + 1 < xs.len() { self.cond(x, !want, skip)? } else { self.cond(x, want, l)? }
                        if i > 0 { self.fun().bound = before }
                    }
                    self.here(skip);
                }
            }
            Ek::Cmp(a, ops) if ops.len() == 1 => {
                let (op, b) = &ops[0];
                let ra = self.operand(a, !Self::simple(b))?;
                let rb = self.expr(b)?;
                self.at(e.line, e.col);
                self.op(Op::JCmp { op: *op, want, a: ra, b: rb, t: l });
            }
            _ => { let a = self.expr(e)?; self.op(if want { Op::JT { a, t: l } } else { Op::JF { a, t: l } }) }
        }
        self.release(m);
        Ok(())
    }

    fn comp(&mut self, c: &'a Comp, d: Reg) -> C<()> {
        if c.kind == CompKind::Gen {
            // a real generator function over the already evaluated first iterable
            let r = self.tmps(2)?;
            let first = self.tmp()?;
            let it = self.loop_iter(&c.gens[0].iter)?;
            self.at(c.gens[0].iter.line, c.gens[0].iter.col);
            self.op(if c.gens[0].is_async { Op::GetAiter { d: first, a: it } } else { Op::GetIter { d: first, a: it } });
            let is_async = c.gens.iter().any(|g| g.is_async) || (self.fr().is_async && comp_awaits(c));
            let pos = self.fr().pos;
            let outer = self.fr().qual.clone();
            let qual = if outer.is_empty() { "<genexpr>".to_string() } else { format!("{outer}.<locals>.<genexpr>") };
            self.enter(c.id, s::genexpr, qual, is_async);
            self.at(pos.0, pos.1);
            self.fun().code.params = vec![s::dot0];
            self.fun().code.npos = 1;
            self.fun().code.is_gen = true;
            self.frame_vars(&[s::dot0])?;
            self.gens(c, 0, None, None)?;
            let k = self.konst(K::None)?;
            self.op(Op::Ret { a: k });
            let code = self.leave(None)?;
            self.closure(c.id, code, r, None)?;
            self.op(Op::Mov { d: r + 1, a: first });
            self.op(Op::Call { d, s: r, n: 1 });
            return Ok(());
        }
        let acc = self.tmp()?;
        let it = self.tmp()?;
        // the first iterable is evaluated outside the comprehension's scope
        let a = self.loop_iter(&c.gens[0].iter)?;
        self.at(c.gens[0].iter.line, c.gens[0].iter.col);
        self.op(if c.gens[0].is_async { Op::GetAiter { d: it, a } } else { Op::GetIter { d: it, a } });
        self.op(match c.kind { CompKind::List => Op::List { d: acc, s: 0, n: 0 }, CompKind::Set => Op::Set { d: acc, s: 0, n: 0 }, _ => Op::Dict { d: acc, s: 0, n: 0 } });
        let bound = self.comp_names(c)?;
        let start = self.pc();
        self.gens(c, 0, Some((acc, it)), None)?;
        self.fun().bound = bound;
        let end = self.pc();
        let f = self.fun();
        if let (Some((_, names)), true) = (f.comps.pop(), f.code.open) { f.code.comp_locals.extend(names.into_iter().map(|(n, r)| (start, end, r, n))) }
        self.op(Op::Mov { d, a: acc });
        Ok(())
    }
    /// Registers for the names of a comprehension that runs in this frame. Returns what was bound.
    fn comp_names(&mut self, c: &'a Comp) -> C<HashSet<Reg>> {
        let binds = self.sc.m[&c.id].binds.clone();
        let cells = self.sc.m[&c.id].cells.clone();
        let mut map = HashMap::default();
        for n in binds {
            let r = self.tmp()?;
            if cells.contains(&n) { self.op(Op::Unset { r }); self.op(Op::MakeCell { r }) }
            self.fun().bound.remove(&r);
            map.insert(n, r);
        }
        self.fun().comps.push((c.id, map));
        Ok(self.fr().bound.clone())
    }

    /// The nested loops of a comprehension from `i` on. `acc`: (accumulator, first iterator).
    fn gens(&mut self, c: &'a Comp, i: usize, acc: Option<(Reg, Reg)>, eater: Option<Eater>) -> C<()> {
        let Some(g) = c.gens.get(i) else {
            let m = self.mark();
            if let (Some(x), Some((l, _))) = (eater, acc) {
                let op = match (x.leaf, &c.elt.k) {
                    // (an item that is no bool is asked twice when it has parts: by them, and by the call)
                    (Leaf::If(want, t), _) if boolean(&c.elt) => { self.cond(&c.elt, want, t)?; None }
                    (Leaf::If(want, t), _) => { let a = self.expr(&c.elt)?; Some(if want { Op::JT { a, t } } else { Op::JF { a, t } }) }
                    (Leaf::First(t), _) => { self.expr_to(&c.elt, l)?; Some(Op::Jmp { t }) }
                    (Leaf::Put, Ek::Tuple(kv)) => { let k = self.operand(&kv[0], !Self::simple(&kv[1]))?; let v = self.expr(&kv[1])?; Some(Op::DictPut { d: l, k, v }) }
                    (leaf, _) => { let a = self.expr(&c.elt)?; Some(match leaf { Leaf::Add => Op::SetAdd { l, a }, Leaf::Sum => Op::Sum { s: l, a }, Leaf::Best(max) => Op::Best { s: l, a, max }, _ => Op::ListAppend { l, a } }) }
                };
                let end = self.pc();
                self.fun().code.inner.push(Inner { start: x.start, end, line: x.line, col: x.col, elt: (c.elt.line, c.elt.col) });
                if let Some(o) = op { let p = self.fr().pos; self.at(x.line, x.col); self.op(o); self.at(p.0, p.1) }
                self.release(m);
                return Ok(());
            }
            match (c.kind, acc) {
                (CompKind::Gen, _) => { let t = self.tmp()?; let a = self.expr(&c.elt)?; self.op(Op::Yield { d: t, a }) }
                (CompKind::Dict, Some((l, _))) => {
                    let v = c.val.as_ref().unwrap();
                    let k = self.operand(&c.elt, !Self::simple(v))?;
                    let v = self.expr(v)?;
                    self.op(Op::DictPut { d: l, k, v });
                }
                (CompKind::Set, Some((l, _))) => { let a = self.expr(&c.elt)?; self.op(Op::SetAdd { l, a }) }
                (_, Some((l, _))) => { let a = self.expr(&c.elt)?; self.op(Op::ListAppend { l, a }) }
                _ => {}
            }
            self.release(m);
            return Ok(());
        };
        let m = self.mark();
        let it = if i == 0 {
            match acc { Some((_, it)) => it, None => self.fr().regs[&s::dot0] }
        } else {
            let it = self.tmp()?;
            let a = self.loop_iter(&g.iter)?;
            self.at(g.iter.line, g.iter.col);
            self.op(if g.is_async { Op::GetAiter { d: it, a } } else { Op::GetIter { d: it, a } });
            it
        };
        // `.0` can be captured only by nested code that never names it, so it is a plain register
        let (top, end) = (self.label(), self.label());
        self.here(top);
        self.at(g.iter.line, g.iter.col);
        if g.is_async { self.async_next(it, &g.target, end)? } else { self.for_target(&g.target, it, end)? }
        // every way back to the top goes through `Loop`, which checks the budget
        let next = self.label();
        for x in &g.ifs { self.cond(x, false, next)? }
        self.gens(c, i + 1, acc, eater)?;
        self.here(next);
        self.op(Op::Loop { t: top });
        self.here(end);
        self.release(m);
        Ok(())
    }

    /// `ForIter` straight into a local or global target, else through a temporary.
    fn for_target(&mut self, t: &'a E, it: Reg, end: u32) -> C<()> {
        if let Ek::Name(n) = t.k {
            match self.var(n)? {
                Var::Reg(d) => { self.op(Op::ForIter { d, it, t: end }); self.fun().bound.insert(d); return Ok(()) }
                Var::Global(d) => { self.op(Op::ForIter { d, it, t: end }); return Ok(()) }
                _ => {}
            }
        }
        let m = self.mark();
        if let Ek::Tuple(xs) | Ek::List(xs) = &t.k {
            if let [x, y] = &xs[..] {
                if !matches!(x.k, Ek::Star(_)) && !matches!(y.k, Ek::Star(_)) {
                    let s = self.tmps(2)?;
                    // (`for o.x, o in …` stores `o.x` first)
                    let a = self.direct(x)?.unwrap_or(s);
                    let b = if matches!(x.k, Ek::Name(_)) { self.direct(y)? } else { None }.unwrap_or(s + 1);
                    self.op(Op::ForPair { a, b, it, t: end });
                    // a direct target is stored already; `store` then only notes the name as bound
                    self.assign(x, a)?;
                    self.assign(y, b)?;
                    self.release(m);
                    return Ok(());
                }
            }
        }
        let d = self.tmp()?;
        self.op(Op::ForIter { d, it, t: end });
        self.assign(t, d)?;
        self.release(m);
        Ok(())
    }

    /// `async for`: await `__anext__()`, leave at StopAsyncIteration.
    fn async_next(&mut self, it: Reg, target: &'a E, end: u32) -> C<()> {
        if !self.fr().is_async { return self.fail("'async for' outside async function") }
        let m = self.mark();
        let v = self.tmp()?;
        let ex = self.tmp()?;
        let seg = self.open(ex);
        self.op(Op::GetAnext { d: v, a: it });
        self.await_(v, v)?;
        self.close(seg);
        let ok = self.label();
        self.op(Op::Jmp { t: ok });
        self.here(seg.target);
        let t = self.tmp()?;
        let k = self.builtin_name(s::StopAsyncIteration)?;
        self.op(Op::ExcMatch { d: t, e: ex, t: k });
        self.op(Op::JT { a: t, t: end });
        self.op(Op::Reraise { a: ex });
        self.here(ok);
        self.assign(target, v)?;
        self.release(m);
        Ok(())
    }
    fn builtin_name(&mut self, n: Sym) -> C<Reg> { self.global(n) }

    // --------------------------------------------------------------------------------- functions

    /// Allocate registers for a function frame: parameters first, then other locals, then frees.
    fn frame_vars(&mut self, params: &[Sym]) -> C<()> {
        let id = self.fr().scope;
        for p in params {
            let r = self.tmp()?;
            self.fun().regs.insert(*p, r);
            self.fun().bound.insert(r);
        }
        let (binds, cells, frees, gen, kind) = {
            let sc = &self.sc.m[&id];
            (sc.binds.clone(), sc.cells.clone(), sc.frees.clone(), sc.has_yield, sc.kind)
        };
        if kind != Kind::Class {
            for n in &binds {
                if self.fr().regs.contains_key(n) { continue }
                let r = self.tmp()?;
                self.fun().regs.insert(*n, r);
            }
        }
        let fb = self.tmps(frees.len())?;
        self.fun().code.free_base = fb;
        self.fun().code.nfree = frees.len() as u16;
        for (i, n) in frees.iter().enumerate() { self.fun().regs.insert(*n, fb + i as u16); }
        if gen { self.fun().code.is_gen = true }
        if kind == Kind::Class && cells.contains(&s::__class__) {
            let r = self.tmp()?;
            self.fun().regs.insert(s::__class__, r);
            self.op(Op::MakeCell { r });
        }
        for n in self.sc.m[&id].tparams.clone() {
            let r = self.tmp()?;
            self.fun().regs.insert(n, r);
            self.op(Op::MakeCell { r });
        }
        let mut cells: Vec<Sym> = binds.iter().copied().filter(|n| cells.contains(n)).collect();
        if kind == Kind::Class { cells.clear() }
        for n in &cells { let r = self.fr().regs[n]; self.op(Op::MakeCell { r }) }
        let regs: Vec<(Reg, Sym, bool)> = {
            let f = self.fr();
            let sc = &self.sc.m[&id];
            let mut v: Vec<_> = f.regs.iter().map(|(n, r)| (*r, *n, sc.cells.contains(n) || sc.frees.contains(n))).collect();
            v.sort();
            v
        };
        let f = self.fun();
        f.code.simple = cells.is_empty() && !f.code.vararg && !f.code.kwarg && !f.code.is_gen && !f.code.is_async && f.code.nkwonly == 0;
        f.code.locals = regs;
        Ok(())
    }

    /// Build the function object of code `code` (scope `id`) in `d`; `defs`: registers of the
    /// defaults tuple and keyword defaults dict.
    fn closure(&mut self, id: u32, code: usize, d: Reg, defs: Option<Reg>) -> C<()> {
        let frees = self.sc.m[&id].frees.clone();
        let m = self.mark();
        let r = self.tmps(3)?;
        match defs {
            Some(x) => { self.op(Op::Mov { d: r, a: x }); self.op(Op::Mov { d: r + 1, a: x + 1 }) }
            None => { self.op(Op::Unset { r }); self.op(Op::Unset { r: r + 1 }) }
        }
        if frees.is_empty() { self.op(Op::Unset { r: r + 2 }) } else {
            let t = self.tmps(frees.len())?;
            for (i, n) in frees.iter().enumerate() {
                match self.var(*n)? {
                    Var::Cell(c) => self.op(Op::Mov { d: t + i as u16, a: c }),
                    _ => {
                        // the class body's own `__class__` cell
                        let c = self.fr().regs.get(n).copied();
                        match c { Some(c) => self.op(Op::Mov { d: t + i as u16, a: c }), None => return self.fail("internal: unresolved closure variable") }
                    }
                }
            }
            self.op(Op::Tuple { d: r + 2, s: t, n: frees.len() as u32 });
        }
        self.op(Op::MakeFunc { d, s: r, code: code as u32 });
        self.release(m);
        Ok(())
    }

    fn func(&mut self, f: &'a Func, d: Reg) -> C<()> {
        let m = self.mark();
        let first_line = self.fr().pos.0;
        // decorators first, then defaults
        let nd = f.decorators.len();
        let decs = self.tmps(nd * 2)?;
        for (i, x) in f.decorators.iter().enumerate() { self.expr_to(x, decs + 2 * i as u16)? }
        let defs = self.tmps(2)?;
        let ds: Vec<&'a E> = f.params.pos.iter().filter_map(|p| p.default.as_ref()).collect();
        if ds.is_empty() { self.op(Op::Unset { r: defs }) } else {
            let t = self.tmps(ds.len())?;
            for (i, x) in ds.iter().enumerate() { self.expr_to(x, t + i as u16)? }
            self.op(Op::Tuple { d: defs, s: t, n: ds.len() as u32 });
        }
        if f.params.kwonly.iter().all(|p| p.default.is_none()) { self.op(Op::Unset { r: defs + 1 }) } else {
            self.op(Op::Dict { d: defs + 1, s: 0, n: 0 });
            for p in &f.params.kwonly {
                if let Some(x) = &p.default {
                    let name: std::sync::Arc<str> = self.names.name(p.name).into();
                    let v = self.expr(x)?;
                    let k = self.konst(K::Str(name))?;
                    self.op(Op::DictPut { d: defs + 1, k, v });
                }
            }
        }
        let pos = self.fr().pos;
        // annotations: their own code, which runs when something asks for them; at once when they
        // name something that only this place knows
        let module = self.sc.m[&self.fr().scope].kind == Kind::Module;
        let here = !self.future_ann && match self.sc.notes.get(&f.id).cloned() {
            // (in a module: a name that gets another value later)
            Some(Some(names)) if module => names.iter().any(|n| self.sc.times.get(n).is_some_and(|t| *t > 1)),
            Some(Some(names)) => { let mut near = false; for n in names { near |= !matches!(self.var(n)?, Var::Global(_)) } near }
            Some(None) => !module,
            None => false,
        };
        let notes = if here {
            let l = self.tmp()?;
            self.op(Op::Dict { d: l, s: 0, n: 0 });
            for (n, x) in ann_list(f) {
                let m = self.mark();
                let name: std::sync::Arc<str> = self.names.name(n).into();
                let v = self.expr(x)?;
                let k = self.konst(K::Str(name))?;
                self.op(Op::DictPut { d: l, k, v });
                self.release(m);
            }
            Some(l)
        } else { None };
        let ann = if annotated(f) && !here {
            self.enter(f.id | ANN, s::__annotations__, "__annotations__".into(), false);
            self.at(pos.0, pos.1);
            self.frame_vars(&[])?;
            let l = self.tmp()?;
            self.op(Op::Dict { d: l, s: 0, n: 0 });
            for (n, x) in ann_list(f) {
                let m = self.mark();
                let name: std::sync::Arc<str> = self.names.name(n).into();
                let v = if self.future_ann { let t = unparse(x, self.names); self.konst(K::Str(t.into()))? } else { self.expr(x)? };
                let k = self.konst(K::Str(name))?;
                self.op(Op::DictPut { d: l, k, v });
                self.release(m);
            }
            self.op(Op::Ret { a: l });
            Some(self.leave(None)? as u32)
        } else { None };
        let outer = self.fr().qual.clone();
        let in_class = self.sc.m[&self.fr().scope].kind == Kind::Class;
        let mut nm = self.names.name(f.name).to_string();
        let mut shown = f.name;
        if in_class {
            // a private method keeps its own name; only the binding is mangled
            let cls = outer.rsplit('.').next().unwrap_or("").trim_start_matches('_');
            if let Some(rest) = nm.strip_prefix('_').and_then(|r| r.strip_prefix(cls)).filter(|r| !cls.is_empty() && r.starts_with("__") && !r.ends_with("__")) {
                nm = rest.to_string();
                shown = self.names.sym(&nm);
            }
        }
        let qual = if outer.is_empty() { nm } else if in_class { format!("{outer}.{nm}") } else { format!("{outer}.<locals>.{nm}") };
        self.enter(f.id, shown, qual, f.is_async);
        self.at(pos.0, pos.1);
        {
            let p = &f.params;
            let mut names: Vec<Sym> = p.pos.iter().chain(&p.kwonly).map(|x| x.name).collect();
            names.extend(p.vararg.iter().chain(&p.kwarg).map(|x| x.name));
            let c = &mut self.fun().code;
            c.npos = p.pos.len() as u16;
            c.npos_only = p.pos_only as u16;
            c.nkwonly = p.kwonly.len() as u16;
            c.vararg = p.vararg.is_some();
            c.kwarg = p.kwarg.is_some();
            c.params = names.clone();
            c.ann = ann;
            c.line = first_line;
            self.frame_vars(&names)?;
        }
        for x in &f.body { self.stmt(x)? }
        let k = self.konst(K::None)?;
        self.op(Op::Ret { a: k });
        let code = self.leave(if f.is_lambda { None } else { docstring(&f.body) })?;
        let t = if nd == 0 { d } else { decs + 2 * nd as u16 - 1 };
        self.closure(f.id, code, t, Some(defs))?;
        if let Some(v) = notes { self.op(Op::SetAttr { a: t, v, n: s::__annotations__ }) }
        if nd > 0 {
            self.decorate(&f.decorators, decs, d)?;
        }
        self.release(m);
        Ok(())
    }
    /// Call decorators (callee at `decs + 2i`, argument after it) from the last to the first.
    fn decorate(&mut self, ds: &[E], decs: Reg, d: Reg) -> C<()> {
        for i in (0..ds.len()).rev() {
            self.at(ds[i].line, ds[i].col);
            let to = if i == 0 { d } else { decs + 2 * (i as u16 - 1) + 1 };
            self.op(Op::Call { d: to, s: decs + 2 * i as u16, n: 1 });
        }
        Ok(())
    }

    fn class(&mut self, c: &'a Class) -> C<()> {
        let m = self.mark();
        let pos = self.fr().pos;
        for t in &c.tparams { let r = self.tmp()?; self.type_param(t, r)? }
        let nd = c.decorators.len();
        let decs = self.tmps(nd * 2)?;
        for (i, x) in c.decorators.iter().enumerate() { self.expr_to(x, decs + 2 * i as u16)? }
        let r = self.tmps(3)?;
        self.args_ex(&c.args, r + 1)?;
        self.at(pos.0, pos.1);
        let outer = self.fr().qual.clone();
        let in_class = self.sc.m[&self.fr().scope].kind == Kind::Class;
        let nm = self.names.name(c.name).to_string();
        let qual = if outer.is_empty() { nm } else if in_class { format!("{outer}.{nm}") } else { format!("{outer}.<locals>.{nm}") };
        self.enter(c.id, c.name, qual, false);
        self.at(pos.0, pos.1);
        self.fun().code.is_class = true;
        self.frame_vars(&[])?;
        if !c.tparams.is_empty() {
            let (r, t) = (self.tmps(c.tparams.len())?, self.tmp()?);
            for (i, x) in c.tparams.iter().enumerate() { let d = r + i as u16; if made(&c.tparams) { let v = self.read(x.name, false)?; self.op(Op::Mov { d, a: v }) } else { self.op(Op::TypeVar { d, n: x.name }) } }
            self.op(Op::Tuple { d: t, s: r, n: c.tparams.len() as u32 });
            self.op(Op::StoreName { a: t, n: s::__type_params__ })
        }
        for x in &c.body { self.stmt(x)? }
        let k = match self.fr().regs.get(&s::__class__) {
            Some(r) if self.sc.m[&c.id].cells.contains(&s::__class__) => *r,
            _ => self.konst(K::None)?,
        };
        self.op(Op::Ret { a: k });
        let code = self.leave(docstring(&c.body))?;
        self.closure(c.id, code, r, None)?;
        self.at(pos.0, pos.1);
        let d = if nd == 0 { self.tmp()? } else { decs + 2 * nd as u16 - 1 };
        self.op(Op::MakeClass { d, s: r, n: c.name });
        let mut res = d;
        if nd > 0 { res = self.tmp()?; self.decorate(&c.decorators, decs, res)? }
        self.store(c.name, res)?;
        self.release(m);
        Ok(())
    }

    // -------------------------------------------------------------------------------- statements

    fn assign(&mut self, t: &'a E, a: Reg) -> C<()> {
        let m = self.mark();
        match &t.k {
            Ek::Name(n) => { self.at(t.line, t.col); self.store(*n, a)? }
            Ek::Attr(o, n) => { let o = self.expr(o)?; self.at(t.line, t.col); self.op(Op::SetAttr { a: o, v: a, n: *n }) }
            Ek::Index(o, i) => { let o = self.operand(o, !Self::simple(i))?; let i = self.expr(i)?; self.at(t.line, t.col); self.op(Op::SetItem { a: o, i, v: a }) }
            Ek::Tuple(xs) | Ek::List(xs) => {
                let r = self.tmps(xs.len())?;
                self.at(t.line, t.col);
                match xs.iter().position(|x| matches!(x.k, Ek::Star(_))) {
                    None => self.op(Op::Unpack { s: r, n: xs.len() as u16, a }),
                    Some(p) => self.op(Op::UnpackEx { s: r, before: p as u16, after: (xs.len() - p - 1) as u16, a }),
                }
                for (i, x) in xs.iter().enumerate() {
                    let x = if let Ek::Star(x) = &x.k { x } else { x };
                    self.assign(x, r + i as u16)?;
                }
            }
            _ => return err(t.line, t.col, "cannot assign to expression"),
        }
        self.release(m);
        Ok(())
    }

    fn stmts(&mut self, b: &'a [S]) -> C<()> { for x in b { self.stmt(x)? } Ok(()) }

    /// The destination register when a plain name can take a value directly.
    fn direct(&mut self, t: &E) -> C<Option<Reg>> {
        if let Ek::Name(n) = t.k {
            return Ok(match self.var(n)? { Var::Reg(r) => Some(r), Var::Global(g) => Some(g), _ => None });
        }
        Ok(None)
    }

    fn stmt(&mut self, x: &'a S) -> C<()> {
        let m = self.mark();
        let outer = std::mem::replace(&mut self.fun().high, m);
        self.at(x.line, x.col);
        match &x.k {
            Sk::Expr(e) => {
                if !matches!(e.k, Ek::Const(_)) { let t = self.tmp()?; self.expr_to(e, t)?; }
            }
            Sk::Assign(ts, v) => {
                if let ([t], Some(d)) = (ts.as_slice(), if ts.len() == 1 { self.direct(&ts[0])? } else { None }) {
                    // calls may raise after partial work, but a register write happens last
                    self.expr_to(v, d)?;
                    if d < CONST { self.fun().bound.insert(d); }
                    let _ = t;
                } else if let ([E { k: Ek::Tuple(a), .. }], Ek::Tuple(b)) = (ts.as_slice(), &v.k) {
                    if a.len() == b.len() && !a.iter().chain(b).any(|e| matches!(e.k, Ek::Star(_))) {
                        // `a, b = b, a` without building a tuple
                        let r = self.tmps(b.len())?;
                        for (i, e) in b.iter().enumerate() { self.expr_to(e, r + i as u16)? }
                        for (i, t) in a.iter().enumerate() { self.assign(t, r + i as u16)? }
                    } else { let r = self.expr(v)?; self.assign(&ts[0], r)? }
                } else {
                    let r = self.operand(v, true)?;
                    for t in ts { self.assign(t, r)? }
                }
            }
            Sk::Aug(t, op, v) => match &t.k {
                Ek::Name(n) => {
                    let n = *n;
                    match self.var(n)? {
                        // the old value is read before `v` runs, which may change the name
                        Var::Reg(r) => { let a = self.read(n, !Self::simple(v))?; let b = self.expr(v)?; self.at(x.line, x.col); self.iop(*op, r, a, b) }
                        Var::Global(g) => { let a = self.read(n, !Self::simple(v))?; let b = self.expr(v)?; self.at(x.line, x.col); self.iop(*op, g, a, b) }
                        _ => { let a = self.read(n, true)?; let b = self.expr(v)?; let d = self.tmp()?; self.at(x.line, x.col); self.iop(*op, d, a, b); self.store(n, d)? }
                    }
                }
                Ek::Attr(o, n) => {
                    let o = self.operand(o, true)?;
                    let n = *n;
                    let d = self.tmp()?;
                    self.at(t.line, t.col);
                    self.op(Op::GetAttr { d, a: o, n });
                    let b = self.expr(v)?;
                    self.at(x.line, x.col);
                    self.iop(*op, d, d, b);
                    self.op(Op::SetAttr { a: o, v: d, n });
                }
                Ek::Index(o, i) => {
                    let o = self.operand(o, true)?;
                    let i = self.operand(i, true)?;
                    let d = self.tmp()?;
                    self.at(t.line, t.col);
                    self.op(Op::GetItem { d, a: o, i });
                    let b = self.expr(v)?;
                    self.at(x.line, x.col);
                    self.iop(*op, d, d, b);
                    self.op(Op::SetItem { a: o, i, v: d });
                }
                _ => return self.fail("illegal expression for augmented assignment"),
            },
            Sk::Ann(t, a, v) => {
                if let Some(v) = v {
                    if let Some(d) = self.direct(t)? { self.expr_to(v, d)?; if d < CONST { self.fun().bound.insert(d); } }
                    else { let r = self.expr(v)?; self.assign(t, r)? }
                }
                if self.sc.m[&self.fr().scope].kind == Kind::Class {
                    if let Ek::Name(n) = t.k {
                        let r = if self.future_ann { let t = unparse(a, self.names); self.konst(K::Str(t.into()))? } else { self.expr(a)? };
                        self.op(Op::SetAnnot { a: r, n });
                    }
                }
            }
            Sk::If(arms, orelse) => {
                let end = self.label();
                let start = self.fr().bound.clone();
                let mut out: Option<HashSet<Reg>> = None;
                let mut merge = |b: &HashSet<Reg>| out = Some(match out.take() { None => b.clone(), Some(o) => o.intersection(b).copied().collect() });
                let mut cur = start;
                for (i, (c, b)) in arms.iter().enumerate() {
                    let next = self.label();
                    self.fun().bound = cur;
                    self.cond(c, false, next)?;
                    // facts from the first condition hold on both paths; later operands may not
                    cur = self.fr().bound.clone();
                    self.stmts(b)?;
                    if !ends(b) { merge(&self.f.last().unwrap().bound); if i + 1 < arms.len() || !orelse.is_empty() { self.op(Op::Jmp { t: end }) } }
                    self.here(next);
                }
                self.fun().bound = cur;
                self.stmts(orelse)?;
                if !ends(orelse) || orelse.is_empty() { merge(&self.f.last().unwrap().bound) }
                if let Some(b) = out { self.fun().bound = b }
                self.here(end);
            }
            Sk::While(c, b, orelse) => {
                let (top, cont, els, end) = (self.label(), self.label(), self.label(), self.label());
                // test at the bottom: one jump per iteration
                self.cond(c, false, els)?;
                let start = self.fr().bound.clone();
                self.here(top);
                self.fun().blocks.push(Block::Loop { brk: end, cont });
                self.stmts(b)?;
                self.fun().blocks.pop();
                self.here(cont);
                self.fun().bound = start.clone();
                let body_top = self.label();
                // poll on the back edge
                let exit = self.label();
                self.cond(c, false, exit)?;
                self.op(Op::Loop { t: top });
                self.here(exit);
                self.here(els);
                let _ = body_top;
                self.fun().bound = start.clone();
                self.stmts(orelse)?;
                self.here(end);
                self.fun().bound = start;
            }
            Sk::For { target, iter, body, orelse, is_async } => {
                let it = self.tmp()?;
                let a = self.loop_iter(iter)?;
                self.at(iter.line, iter.col);
                self.op(if *is_async { Op::GetAiter { d: it, a } } else { Op::GetIter { d: it, a } });
                let (top, els, end) = (self.label(), self.label(), self.label());
                let start = self.fr().bound.clone();
                self.here(top);
                self.at(x.line, x.col);
                if *is_async { self.async_next(it, target, els)? } else { self.for_target(target, it, els)? }
                self.fun().blocks.push(Block::Loop { brk: end, cont: top });
                self.stmts(body)?;
                self.fun().blocks.pop();
                self.op(Op::Loop { t: top });
                self.here(els);
                self.fun().bound = start.clone();
                self.stmts(orelse)?;
                self.here(end);
                self.fun().bound = start;
                self.op(Op::Unset { r: it });
            }
            Sk::Def(f) => {
                let r = self.tmps(f.tparams.len())?;
                for (i, t) in f.tparams.iter().enumerate() { self.type_param(t, r + i as u16)? }
                let d = self.tmp()?;
                self.func(f, d)?;
                if !f.tparams.is_empty() && f.decorators.is_empty() {
                    let t = self.tmp()?;
                    self.op(Op::Tuple { d: t, s: r, n: f.tparams.len() as u32 });
                    self.op(Op::SetAttr { a: d, v: t, n: s::__type_params__ });
                }
                let n = f.name;
                self.store(n, d)?;
            }
            Sk::Class(c) => self.class(c)?,
            Sk::Return(e) => {
                let r = match e {
                    Some(e) => {
                        if self.fr().is_async && self.fr().code.is_gen { return self.fail("'return' with value in async generator") }
                        let r = self.operand(e, !self.fr().blocks.is_empty())?;
                        // leaving a block can rebind or unbind the name
                        if matches!(e.k, Ek::Name(_)) && self.fr().blocks.iter().any(|b| !matches!(b, Block::Loop { .. } | Block::Except { .. })) { let d = self.tmp()?; self.op(Op::Mov { d, a: r }); d } else { r }
                    }
                    None => self.konst(K::None)?,
                };
                self.unwind(0)?;
                self.op(Op::Ret { a: r });
            }
            Sk::Raise(None, _) => self.op(Op::RaiseBare),
            Sk::Raise(Some(e), c) => {
                let a = self.operand(e, c.is_some())?;
                match c {
                    None => { self.at(x.line, x.col); self.op(Op::Raise { a, c: 0 }) }
                    Some(c) => { let c = self.expr(c)?; self.at(x.line, x.col); self.op(Op::RaiseFrom { a, c }) }
                }
            }
            Sk::Try { body, handlers, orelse, fin, star } => self.try_(body, handlers, orelse, fin, *star)?,
            Sk::With(items, body, is_async) => self.with(items, body, *is_async)?,
            Sk::Import(xs) => for (path, a) in xs {
                let r = self.tmp()?;
                let dotted = path.iter().map(|p| self.names.name(*p)).collect::<Vec<_>>().join(".");
                let k = self.const_index(K::Str(dotted.into()));
                self.op(Op::Import { d: r, k, level: 0, top: a.is_none() });
                self.store(a.unwrap_or(path[0]), r)?;
            },
            Sk::From(path, level, names) => {
                let r = self.tmp()?;
                let dotted = path.iter().map(|p| self.names.name(*p)).collect::<Vec<_>>().join(".");
                if dotted == "__future__" { return Ok(()) }
                let k = self.const_index(K::Str(dotted.into()));
                self.op(Op::Import { d: r, k, level: *level as u16, top: false });
                match names {
                    None => {
                        if self.sc.m[&self.fr().scope].kind != Kind::Module { return self.fail("import * only allowed at module level") }
                        self.op(Op::ImportStar { m: r })
                    }
                    Some(ns) => for (n, a) in ns {
                        let t = self.tmp()?;
                        self.op(Op::ImportFrom { d: t, m: r, n: *n });
                        self.store(a.unwrap_or(*n), t)?;
                    },
                }
            }
            Sk::Global(_) | Sk::Nonlocal(_) | Sk::Pass => {}
            Sk::Del(xs) => for t in xs { self.del(t)? },
            Sk::Assert(e, msg) => {
                let ok = self.label();
                self.cond(e, true, ok)?;
                let a = match msg { Some(m) => self.expr(m)?, None => { let t = self.tmp()?; self.op(Op::Unset { r: t }); t } };
                self.at(x.line, x.col);
                self.op(Op::AssertFail { a });
                self.here(ok);
            }
            Sk::Match(e, cases) => self.match_(e, cases)?,
            Sk::Break | Sk::Continue => {
                let f = self.fr();
                let Some(i) = f.blocks.iter().rposition(|b| matches!(b, Block::Loop { .. })) else {
                    return self.fail(if matches!(x.k, Sk::Break) { "'break' outside loop" } else { "'continue' not properly in loop" });
                };
                let Block::Loop { brk, cont } = f.blocks[i] else { unreachable!() };
                self.unwind(i + 1)?;
                if matches!(x.k, Sk::Break) { self.op(Op::Jmp { t: brk }) } else { self.op(Op::Loop { t: cont }) }
            }
        }
        self.release(m);
        let to = self.fr().high;
        if self.clear { self.op(Op::Final { from: m, to }) }
        self.fun().high = to.max(outer);
        Ok(())
    }

    fn iop(&mut self, op: BinOp, d: Reg, a: Reg, b: Reg) {
        self.op(if op == BinOp::Add { Op::IAdd { d, a, b } } else { Op::IBin { op, d, a, b } })
    }

    fn del(&mut self, t: &'a E) -> C<()> {
        self.at(t.line, t.col);
        match &t.k {
            Ek::Name(n) => match self.var(*n)? {
                Var::Reg(r) => { self.op(Op::Check { r, n: *n }); self.op(Op::Unset { r }); self.fun().bound.remove(&r); }
                Var::Cell(c) => self.op(Op::DelDeref { c, n: *n }),
                Var::Global(g) => self.op(Op::DelGlobal { g }),
                Var::Name => self.op(Op::DelName { n: *n }),
            },
            Ek::Attr(o, n) => { let o = self.expr(o)?; self.op(Op::DelAttr { a: o, n: *n }) }
            Ek::Index(o, i) => { let o = self.operand(o, true)?; let i = self.expr(i)?; self.op(Op::DelItem { a: o, i }) }
            Ek::Tuple(xs) | Ek::List(xs) => for x in xs { self.del(x)? },
            _ => return self.fail("cannot delete expression"),
        }
        Ok(())
    }

    // ----------------------------------------------------------------------- protected regions

    fn handling(&self) -> u16 { self.fr().blocks.iter().filter(|b| matches!(b, Block::Handling { .. })).count() as u16 }
    /// Start a protected range whose handler gets the exception in `reg`.
    fn open(&mut self, reg: Reg) -> Seg {
        let target = self.label();
        let depth = self.fr().blocks.len() as u16 + 1;
        Seg { start: Some(self.pc()), target, reg, depth, handling: self.handling() }
    }
    fn close(&mut self, s: Seg) {
        if let Some(start) = s.start {
            let end = self.pc();
            self.fun().code.handlers.push(Handler { start, end, target: s.target, reg: s.reg, depth: s.depth, handling: s.handling });
        }
    }

    /// Run the exits of every block from the innermost down to index `to` (for return, break
    /// and continue). The exit code of a block is not covered by that block's own handler.
    fn unwind(&mut self, to: usize) -> C<()> {
        let n = self.fr().blocks.len();
        if n == to { return Ok(()) }
        let mut saved: Vec<Block<'a>> = vec![];
        let bound = self.fr().bound.clone();
        while self.fr().blocks.len() > to {
            let mut b = self.fun().blocks.pop().unwrap();
            if let Block::Except { seg } | Block::Finally { seg, .. } | Block::With { seg, .. } = &mut b {
                let s = *seg;
                self.close(s);
                seg.start = None;
            }
            match &b {
                Block::Finally { body, .. } => { let body: &'a [S] = body; let m = self.mark(); self.stmts(body)?; self.release(m) }
                Block::With { m, is_async, .. } => { let (m, a) = (*m, *is_async); self.with_exit(m, None, a)?; }
                Block::Handling { name } => { let name = *name; self.op(Op::PopExc); if let Some(n) = name { self.unbind(n)? } }
                Block::Star => return self.fail("'break', 'continue' and 'return' cannot appear in an except* block"),
                _ => {}
            }
            saved.push(b);
        }
        // the code after the jump is protected again
        let pc = self.pc() + 1;
        while let Some(mut b) = saved.pop() {
            if let Block::Except { seg } | Block::Finally { seg, .. } | Block::With { seg, .. } = &mut b { seg.start = Some(pc) }
            self.fun().blocks.push(b);
        }
        self.fun().bound = bound;
        Ok(())
    }
    fn pop_seg(&mut self) {
        if let Some(Block::Except { seg } | Block::Finally { seg, .. } | Block::With { seg, .. }) = self.fun().blocks.pop() { self.close(seg) }
    }

    fn try_(&mut self, body: &'a [S], handlers: &'a [crate::ast::Handler], orelse: &'a [S], fin: &'a [S], star: bool) -> C<()> {
        if !fin.is_empty() {
            let r = self.tmp()?;
            let start = self.fr().bound.clone();
            let seg = self.open(r);
            self.fun().blocks.push(Block::Finally { body: fin, seg });
            if handlers.is_empty() { self.stmts(body)?; self.stmts(orelse)? } else { self.try_(body, handlers, orelse, &[], star)? }
            self.pop_seg();
            let end = self.label();
            let normal = self.fr().bound.clone();
            self.stmts(fin)?;
            let after = self.fr().bound.clone();
            self.op(Op::Jmp { t: end });
            self.here(seg.target);
            self.fun().bound = start;
            self.op(Op::PushExc { a: r });
            self.fun().blocks.push(Block::Handling { name: None });
            self.stmts(fin)?;
            self.fun().blocks.pop();
            self.op(Op::PopExc);
            self.op(Op::Reraise { a: r });
            self.here(end);
            let _ = normal;
            self.fun().bound = after;
            return Ok(());
        }
        let r = self.tmp()?;
        let start = self.fr().bound.clone();
        let seg = self.open(r);
        self.fun().blocks.push(Block::Except { seg });
        self.stmts(body)?;
        self.pop_seg();
        self.stmts(orelse)?;
        let end = self.label();
        let mut out = if ends(body) || (!orelse.is_empty() && ends(orelse)) { None } else { Some(self.fr().bound.clone()) };
        self.op(Op::Jmp { t: end });
        self.here(seg.target);
        self.fun().bound = start.clone();
        self.op(Op::PushExc { a: r });
        if star { return self.except_star(r, handlers, start, end, out) }
        for h in handlers {
            let next = self.label();
            self.fun().bound = start.clone();
            self.at(h.line, h.col);
            self.fun().blocks.push(Block::Handling { name: h.name });
            let m = self.mark();
            if let Some(t) = &h.ty {
                let ty = self.expr(t)?;
                let d = self.tmp()?;
                self.at(h.line, h.col);
                self.op(Op::ExcMatch { d, e: r, t: ty });
                self.op(Op::JF { a: d, t: next });
            }
            // (the name goes also when the body raises)
            let mut left = None;
            if let Some(n) = h.name {
                self.store(n, r)?;
                let x = self.tmp()?;
                let seg = self.open(x);
                self.fun().blocks.push(Block::Except { seg });
                left = Some((n, x, seg));
            }
            self.stmts(&h.body)?;
            if left.is_some() { self.pop_seg() }
            self.release(m);
            self.fun().blocks.pop();
            if let Some(n) = h.name { self.unbind(n)? }
            if !ends(&h.body) {
                let b = self.fr().bound.clone();
                out = Some(match out.take() { None => b, Some(o) => o.intersection(&b).copied().collect() });
            }
            self.op(Op::PopExc);
            self.op(Op::Jmp { t: end });
            if let Some((n, x, seg)) = left {
                self.here(seg.target);
                self.unbind(n)?;
                self.op(Op::PopExc);
                self.op(Op::Reraise { a: x });
            }
            self.here(next);
        }
        self.op(Op::PopExc);
        self.op(Op::Reraise { a: r });
        self.here(end);
        self.fun().bound = out.unwrap_or(start);
        Ok(())
    }
    /// The `except*` clauses for the exception in `r` (it is handled already). Every clause that
    /// fits runs; what the bodies raise is collected and raised at the end with the rest.
    fn except_star(&mut self, r: Reg, handlers: &'a [crate::ast::Handler], start: HashSet<Reg>, end: u32, mut out: Option<HashSet<Reg>>) -> C<()> {
        self.fun().blocks.push(Block::Handling { name: None });
        let (whole, l, x) = (self.tmp()?, self.tmp()?, self.tmp()?);
        self.op(Op::Mov { d: whole, a: r });
        self.op(Op::List { d: l, s: 0, n: 0 });
        for h in handlers {
            let (next, done) = (self.label(), self.label());
            self.fun().bound = start.clone();
            self.at(h.line, h.col);
            let m = self.mark();
            let Some(t) = &h.ty else { return self.fail("expected one or more exception types") };
            let ty = self.expr(t)?;
            let d = self.tmp()?;
            self.at(h.line, h.col);
            self.op(Op::ExcStar { d, e: r, t: ty });
            self.op(Op::JF { a: d, t: next });
            self.op(Op::PushExc { a: d });
            self.fun().blocks.push(Block::Handling { name: h.name });
            if let Some(n) = h.name { self.store(n, d)? }
            self.fun().blocks.push(Block::Star);
            let seg = self.open(x);
            self.fun().blocks.push(Block::Except { seg });
            self.stmts(&h.body)?;
            self.pop_seg();
            self.fun().blocks.pop();
            self.op(Op::Jmp { t: done });
            self.here(seg.target);
            self.op(Op::ListAppend { l, a: x });
            self.here(done);
            self.release(m);
            self.fun().blocks.pop();
            self.op(Op::PopExc);
            if let Some(n) = h.name { self.unbind(n)? }
            let b = self.fr().bound.clone();
            let b: HashSet<Reg> = b.intersection(&start).copied().collect();
            out = Some(match out.take() { None => b, Some(o) => o.intersection(&b).copied().collect() });
            self.here(next);
        }
        self.fun().blocks.pop();
        self.op(Op::PopExc);
        self.op(Op::ExcJoin { d: x, e: whole, r, l });
        let d = self.tmp()?;
        self.op(Op::IsUnset { d, a: x });
        self.op(Op::JT { a: d, t: end });
        self.op(Op::Reraise { a: x });
        self.here(end);
        self.fun().bound = out.unwrap_or(start);
        Ok(())
    }

    fn with(&mut self, items: &'a [(E, Option<E>)], body: &'a [S], is_async: bool) -> C<()> {
        let Some(((e, target), rest)) = items.split_first() else { return self.stmts(body) };
        if is_async && !self.fr().is_async { return self.fail("'async with' outside async function") }
        let m = self.tmp()?;
        let r = self.tmp()?;
        self.expr_to(e, m)?;
        let v = self.tmp()?;
        self.at(e.line, e.col);
        if is_async {
            let s0 = self.tmp()?;
            self.op(Op::Mov { d: s0, a: m });
            self.op(Op::CallMethod { d: v, s: s0, n: 0, name: s::__aenter__ });
            self.await_(v, v)?;
        } else { self.op(Op::WithEnter { d: v, m }) }
        let start = self.fr().bound.clone();
        let seg = self.open(r);
        self.fun().blocks.push(Block::With { m, is_async, seg });
        if let Some(t) = target { self.assign(t, v)? }
        self.with(rest, body, is_async)?;
        self.pop_seg();
        let end = self.label();
        let after = self.fr().bound.clone();
        self.at(e.line, e.col);
        self.with_exit(m, None, is_async)?;
        self.op(Op::Jmp { t: end });
        self.here(seg.target);
        self.fun().bound = start.clone();
        self.op(Op::PushExc { a: r });
        self.fun().blocks.push(Block::Handling { name: None });
        let t = self.with_exit(m, Some(r), is_async)?;
        self.fun().blocks.pop();
        self.op(Op::PopExc);
        self.op(Op::JT { a: t, t: end });
        self.op(Op::Reraise { a: r });
        self.here(end);
        // the body may have stopped early with its exception suppressed
        self.fun().bound = if after.len() == start.len() { after } else { start };
        Ok(())
    }
    fn with_exit(&mut self, m: Reg, e: Option<Reg>, is_async: bool) -> C<Reg> {
        let t = self.tmp()?;
        let none = self.konst(K::None)?;
        if is_async {
            let r = self.tmps(4)?;
            self.op(Op::Mov { d: r, a: m });
            self.op(Op::ExcInfo { s: r + 1, e: e.unwrap_or(none) });
            self.op(Op::CallMethod { d: t, s: r, n: 3, name: s::__aexit__ });
            self.await_(t, t)?;
        } else { self.op(Op::WithExit { d: t, m, e: e.unwrap_or(none) }) }
        Ok(t)
    }

    // ------------------------------------------------------------------------------------ match

    fn match_(&mut self, e: &'a E, cases: &'a [Case]) -> C<()> {
        let subj = self.tmp()?;
        self.expr_to(e, subj)?;
        let end = self.label();
        let start = self.fr().bound.clone();
        for (i, c) in cases.iter().enumerate() {
            let next = self.label();
            self.at(c.line, c.col);
            if i + 1 < cases.len() && c.guard.is_none() { if let Some(t) = takes_all(&c.pat) { return self.fail(format!("{t} makes remaining patterns unreachable")) } }
            if let Err(t) = binds(&c.pat) { return self.fail(t) }
            self.fun().bound = start.clone();
            let m = self.mark();
            self.pattern(&c.pat, subj, next)?;
            if let Some(g) = &c.guard { self.cond(g, false, next)? }
            self.release(m);
            self.stmts(&c.body)?;
            self.op(Op::Jmp { t: end });
            self.here(next);
        }
        self.fun().bound = start;
        self.here(end);
        Ok(())
    }

    /// Match `p` against register `v`; jump to `fail` when it does not match.
    fn pattern(&mut self, p: &'a Pat, v: Reg, fail: u32) -> C<()> {
        match p {
            Pat::Wild | Pat::Star(None) => {}
            Pat::Capture(n) | Pat::Star(Some(n)) => self.store(*n, v)?,
            Pat::Value(e) => {
                let is = matches!(e.k, Ek::Const(K::None | K::Bool(_)));
                let b = self.expr(e)?;
                self.op(Op::JCmp { op: if is { CmpOp::Is } else { CmpOp::Eq }, want: false, a: v, b, t: fail });
            }
            Pat::As(x, n) => { self.pattern(x, v, fail)?; self.store(*n, v)? }
            Pat::Or(xs) => {
                let ok = self.label();
                for (i, x) in xs.iter().enumerate() {
                    if i + 1 == xs.len() { self.pattern(x, v, fail)? } else {
                        let next = self.label();
                        self.pattern(x, v, next)?;
                        self.op(Op::Jmp { t: ok });
                        self.here(next);
                    }
                }
                self.here(ok);
            }
            Pat::Seq(xs) => {
                let star = xs.iter().position(|x| matches!(x, Pat::Star(_)));
                let t = self.tmp()?;
                let min = xs.len() as u16 - star.is_some() as u16;
                self.op(Op::MatchSeq { d: t, a: v, min, exact: star.is_none() });
                self.op(Op::JF { a: t, t: fail });
                for (i, x) in xs.iter().enumerate() {
                    if matches!(x, Pat::Wild | Pat::Star(None)) { continue }
                    let r = self.tmp()?;
                    match star {
                        Some(k) if i == k => self.op(Op::MatchStar { d: r, a: v, before: k as u16, after: (xs.len() - k - 1) as u16 }),
                        Some(k) if i > k => self.op(Op::MatchItem { d: r, a: v, i: i as i32 - xs.len() as i32 }),
                        _ => self.op(Op::MatchItem { d: r, a: v, i: i as i32 }),
                    }
                    self.pattern(x, r, fail)?;
                }
            }
            Pat::Map(xs, rest) => {
                let t = self.tmp()?;
                self.op(Op::MatchMapping { d: t, a: v });
                self.op(Op::JF { a: t, t: fail });
                let keys = self.tmps(xs.len())?;
                for (i, (k, x)) in xs.iter().enumerate() {
                    self.expr_to(k, keys + i as u16)?;
                    let r = self.tmp()?;
                    self.op(Op::MatchKey { d: r, a: v, k: keys + i as u16 });
                    let t = self.tmp()?;
                    self.op(Op::IsUnset { d: t, a: r });
                    self.op(Op::JT { a: t, t: fail });
                    self.pattern(x, r, fail)?;
                }
                if let Some(n) = rest {
                    let r = self.tmp()?;
                    self.op(Op::MatchRest { d: r, a: v, s: keys, n: xs.len() as u16 });
                    self.store(*n, r)?;
                }
            }
            Pat::Class(c, pos, kw) => {
                let cr = self.expr(c)?;
                let t = self.tmp()?;
                self.at(c.line, c.col);
                self.op(Op::MatchClass { d: t, a: v, c: cr, n: pos.len() as u16 });
                let u = self.tmp()?;
                self.op(Op::IsUnset { d: u, a: t });
                self.op(Op::JT { a: u, t: fail });
                for (i, x) in pos.iter().enumerate() {
                    if matches!(x, Pat::Wild) { continue }
                    let r = self.tmp()?;
                    self.op(Op::MatchItem { d: r, a: t, i: i as i32 });
                    self.pattern(x, r, fail)?;
                }
                for (n, x) in kw {
                    let r = self.tmp()?;
                    self.op(Op::MatchAttr { d: r, a: v, n: *n });
                    self.op(Op::IsUnset { d: u, a: r });
                    self.op(Op::JT { a: u, t: fail });
                    self.pattern(x, r, fail)?;
                }
            }
        }
        Ok(())
    }
}

/// What makes a pattern match everything.
fn takes_all(p: &Pat) -> Option<String> {
    match p {
        Pat::Wild => Some("wildcard".into()),
        Pat::Capture(n) => Some(format!("name capture '\u{1}{n}\u{2}'")),
        Pat::As(p, _) => takes_all(p),
        Pat::Or(ps) => ps.last().and_then(takes_all),
        _ => None,
    }
}
/// The names a pattern binds, or what is wrong with them.
fn binds(p: &Pat) -> Result<Vec<Sym>, String> {
    let mut v: Vec<Sym> = vec![];
    let mut add = |xs: Vec<Sym>| -> Result<(), String> { for n in xs { if v.contains(&n) { return Err(format!("multiple assignments to name '\u{1}{n}\u{2}' in pattern")) } v.push(n) } Ok(()) };
    match p {
        Pat::Wild | Pat::Value(_) | Pat::Star(None) => {}
        Pat::Capture(n) | Pat::Star(Some(n)) => add(vec![*n])?,
        Pat::As(p, n) => { add(binds(p)?)?; add(vec![*n])? }
        Pat::Seq(ps) => for p in ps { add(binds(p)?)? },
        Pat::Map(ps, rest) => { for (_, p) in ps { add(binds(p)?)? } if let Some(n) = rest { add(vec![*n])? } }
        Pat::Class(_, ps, kw) => {
            for (i, (n, _)) in kw.iter().enumerate() { if kw[..i].iter().any(|k| k.0 == *n) { return Err(format!("attribute name repeated in class pattern: \u{1}{n}\u{2}")) } }
            for p in ps.iter().chain(kw.iter().map(|k| &k.1)) { add(binds(p)?)? }
        }
        Pat::Or(ps) => {
            let mut all: Vec<Vec<Sym>> = vec![];
            for (i, p) in ps.iter().enumerate() {
                if i + 1 < ps.len() { if let Some(t) = takes_all(p) { return Err(format!("{t} makes remaining patterns unreachable")) } }
                let mut b = binds(p)?;
                b.sort_unstable();
                if all.first().is_some_and(|a| *a != b) { return Err("alternative patterns bind different names".into()) }
                all.push(b);
            }
            add(all.swap_remove(0))?
        }
    }
    Ok(v)
}

/// Whether a block never falls through.
fn ends(b: &[S]) -> bool {
    match b.last().map(|x| &x.k) {
        Some(Sk::Return(_) | Sk::Raise(..) | Sk::Break | Sk::Continue) => true,
        Some(Sk::If(arms, o)) => !o.is_empty() && ends(o) && arms.iter().all(|a| ends(&a.1)),
        _ => false,
    }
}

/// Whether `e` is made of comparisons.
fn boolean(e: &E) -> bool { match &e.k { Ek::Cmp(..) | Ek::Un(UnOp::Not, _) => true, Ek::Bool(_, xs) => xs.iter().all(boolean), _ => false } }
fn comp_awaits(c: &Comp) -> bool {
    fn w(e: &E) -> bool {
        match &e.k {
            Ek::Await(_) => true,
            Ek::Bin(_, a, b) | Ek::Index(a, b) => w(a) || w(b),
            Ek::Un(_, a) | Ek::Attr(a, _) | Ek::Star(a) | Ek::Walrus(_, a) => w(a),
            Ek::Bool(_, xs) | Ek::List(xs) | Ek::Tuple(xs) | Ek::Set(xs) => xs.iter().any(w),
            Ek::Cmp(a, xs) => w(a) || xs.iter().any(|x| w(&x.1)),
            Ek::Call(f, args) => w(f) || args.iter().any(|a| match a { Arg::Pos(e) | Arg::Star(e) | Arg::Kw(_, e) | Arg::DStar(e) => w(e) }),
            Ek::IfExp(t) => w(&t.0) || w(&t.1) || w(&t.2),
            Ek::Dict(xs) => xs.iter().any(|(k, v)| k.as_ref().is_some_and(w) || w(v)),
            _ => false,
        }
    }
    w(&c.elt) || c.val.as_ref().is_some_and(w) || c.gens.iter().any(|g| g.ifs.iter().any(w))
}

/// Constant folding: small arithmetic on literals and tuples of constants.
fn fold(e: &E) -> Option<K> {
    match &e.k {
        Ek::Const(k) => Some(k.clone()),
        Ek::Tuple(xs) if xs.len() <= 256 => xs.iter().map(fold).collect::<Option<Vec<_>>>().map(K::Tuple),
        Ek::Bin(op, a, b) if a.h < 20 && b.h < 20 => match (fold(a)?, fold(b)?) {
            (K::Int(a), K::Int(b)) => match op {
                BinOp::Add => a.checked_add(b).map(K::Int),
                BinOp::Sub => a.checked_sub(b).map(K::Int),
                BinOp::Mul => a.checked_mul(b).map(K::Int),
                BinOp::Pow if (0..64).contains(&b) => a.checked_pow(b as u32).map(K::Int),
                _ => None,
            },
            (K::Float(a), K::Float(b)) => match op {
                BinOp::Add => Some(K::Float(a + b)),
                BinOp::Sub => Some(K::Float(a - b)),
                BinOp::Mul => Some(K::Float(a * b)),
                BinOp::Div if b != 0.0 => Some(K::Float(a / b)),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// Source text of an annotation (for `from __future__ import annotations`).
fn unparse(e: &E, n: &Interner) -> String { text_of(e, n, 0) }
/// The text of `e` where operators weaker than `least` need parentheses.
fn text_of(e: &E, n: &Interner, least: u8) -> String {
    let many = |xs: &[E]| xs.iter().map(|x| text_of(x, n, 1)).collect::<Vec<_>>().join(", ");
    let (level, t) = match &e.k {
        Ek::Name(s) => (15, n.name(*s).to_string()),
        Ek::Attr(a, s) => (15, format!("{}.{}", text_of(a, n, 15), n.name(*s))),
        Ek::Index(a, b) => {
            let i = match &b.k { Ek::Tuple(xs) if xs.len() > 1 => many(xs), _ => text_of(b, n, 0) };
            (15, format!("{}[{i}]", text_of(a, n, 15)))
        }
        Ek::Slice(a, b, c) => {
            let part = |x: &Option<Box<E>>| x.as_ref().map_or(String::new(), |x| text_of(x, n, 1));
            (15, format!("{}:{}{}", part(a), part(b), c.as_ref().map_or(String::new(), |_| format!(":{}", part(c)))))
        }
        Ek::Bin(op, a, b) => {
            let (level, sign) = match op {
                BinOp::Or => (6, "|"), BinOp::Xor => (7, "^"), BinOp::And => (8, "&"), BinOp::Shl => (9, "<<"), BinOp::Shr => (9, ">>"),
                BinOp::Add => (10, "+"), BinOp::Sub => (10, "-"), BinOp::Mul => (11, "*"), BinOp::Div => (11, "/"), BinOp::FloorDiv => (11, "//"),
                BinOp::Mod => (11, "%"), BinOp::MatMul => (11, "@"), BinOp::Pow => (13, "**"),
            };
            let (l, r) = if level == 13 { (14, 13) } else { (level, level + 1) };
            (level, format!("{} {sign} {}", text_of(a, n, l), text_of(b, n, r)))
        }
        Ek::Un(UnOp::Not, a) => (4, format!("not {}", text_of(a, n, 4))),
        Ek::Un(op, a) => (12, format!("{}{}", match op { UnOp::Neg => "-", UnOp::Pos => "+", _ => "~" }, text_of(a, n, 12))),
        Ek::Bool(and, xs) => {
            let (level, word) = if *and { (3, " and ") } else { (2, " or ") };
            (level, xs.iter().map(|x| text_of(x, n, level + 1)).collect::<Vec<_>>().join(word))
        }
        Ek::Cmp(a, xs) => {
            let mut t = text_of(a, n, 6);
            for (op, x) in xs {
                let sign = match op { CmpOp::Lt => "<", CmpOp::Le => "<=", CmpOp::Gt => ">", CmpOp::Ge => ">=", CmpOp::Eq => "==", CmpOp::Ne => "!=", CmpOp::Is => "is", CmpOp::IsNot => "is not", CmpOp::In => "in", CmpOp::NotIn => "not in" };
                t += &format!(" {sign} {}", text_of(x, n, 6));
            }
            (5, t)
        }
        Ek::Call(f, args) => {
            let args: Vec<String> = args.iter().map(|a| match a {
                Arg::Pos(e) => text_of(e, n, 1),
                Arg::Star(e) => format!("*{}", text_of(e, n, 6)),
                Arg::Kw(k, e) => format!("{}={}", n.name(*k), text_of(e, n, 1)),
                Arg::DStar(e) => format!("**{}", text_of(e, n, 6)),
            }).collect();
            let whole = args.len() == 1 && matches!(&e.k, Ek::Call(_, xs) if matches!(&xs[0], Arg::Pos(E { k: Ek::Comp(c), .. }) if c.kind == CompKind::Gen));
            (15, if whole { format!("{}{}", text_of(f, n, 15), args[0]) } else { format!("{}({})", text_of(f, n, 15), args.join(", ")) })
        }
        Ek::List(xs) => (15, format!("[{}]", many(xs))),
        Ek::Set(xs) => (15, format!("{{{}}}", many(xs))),
        Ek::Tuple(xs) => (15, format!("({}{})", many(xs), if xs.len() == 1 { "," } else { "" })),
        Ek::Dict(xs) => (15, format!("{{{}}}", xs.iter().map(|(k, v)| match k { Some(k) => format!("{}: {}", text_of(k, n, 1), text_of(v, n, 1)), None => format!("**{}", text_of(v, n, 6)) }).collect::<Vec<_>>().join(", "))),
        Ek::Star(a) => (15, format!("*{}", text_of(a, n, 6))),
        Ek::IfExp(t) => (1, format!("{} if {} else {}", text_of(&t.1, n, 2), text_of(&t.0, n, 2), text_of(&t.2, n, 1))),
        Ek::Lambda(f) if f.body.len() == 1 => {
            let p = &f.params;
            let one = |p: &Param| match &p.default { Some(d) => format!("{}={}", n.name(p.name), text_of(d, n, 1)), None => n.name(p.name).to_string() };
            let mut parts: Vec<String> = vec![];
            for (i, x) in p.pos.iter().enumerate() { parts.push(one(x)); if i + 1 == p.pos_only { parts.push("/".into()) } }
            match &p.vararg { Some(v) => parts.push(format!("*{}", n.name(v.name))), None if !p.kwonly.is_empty() => parts.push("*".into()), None => {} }
            parts.extend(p.kwonly.iter().map(one));
            if let Some(v) = &p.kwarg { parts.push(format!("**{}", n.name(v.name))) }
            let body = match &f.body[0].k { Sk::Return(Some(e)) | Sk::Expr(e) => text_of(e, n, 1), _ => "...".into() };
            (1, format!("lambda{}{}: {body}", if parts.is_empty() { "" } else { " " }, parts.join(", ")))
        }
        Ek::Comp(c) => {
            let mut t = match &c.val { Some(v) => format!("{}: {}", text_of(&c.elt, n, 1), text_of(v, n, 1)), None => text_of(&c.elt, n, 1) };
            for g in &c.gens {
                let to = match &g.target.k { Ek::Tuple(xs) if xs.len() > 1 => many(xs), _ => text_of(&g.target, n, 0) };
                t += &format!(" {}for {to} in {}", if g.is_async { "async " } else { "" }, text_of(&g.iter, n, 2));
                for x in &g.ifs { t += &format!(" if {}", text_of(x, n, 2)) }
            }
            (15, match c.kind { CompKind::List => format!("[{t}]"), CompKind::Set | CompKind::Dict => format!("{{{t}}}"), CompKind::Gen => format!("({t})") })
        }
        Ek::FStr(ps) => (15, format!("f{}", crate::ops::repr_str(&fstr_text(ps, n)))),
        Ek::Walrus(s, a) => (0, format!("{} := {}", n.name(*s), text_of(a, n, 1))),
        Ek::Await(a) => (14, format!("await {}", text_of(a, n, 15))),
        Ek::Const(k) => { let t = const_text(k); (if t.starts_with('-') { 12 } else { 15 }, t) }
        _ => (15, "...".into()),
    };
    if level < least { format!("({t})") } else { t }
}
/// The text between the quotes of an f-string.
fn fstr_text(ps: &[FPart], n: &Interner) -> String {
    let mut t = String::new();
    for p in ps {
        match p {
            FPart::Lit(l) => t += &l.replace('{', "{{").replace('}', "}}"),
            FPart::Expr { e, conv, spec, .. } => {
                let x = text_of(e, n, 1);
                t += if x.starts_with('{') { "{ " } else { "{" };
                t += &x;
                if let Some(c) = conv { t.push('!'); t.push(*c) }
                if !spec.is_empty() { t.push(':'); t += &fstr_text(spec, n) }
                t.push('}');
            }
        }
    }
    t
}
fn const_text(k: &K) -> String {
    match k {
        K::None => "None".into(),
        K::Bool(b) => if *b { "True".into() } else { "False".into() },
        K::Int(i) => i.to_string(),
        K::Big(b) => b.to_string(),
        K::Float(x) => crate::numfmt::float_repr(*x).replace("inf", "1e309"),
        K::Imag(x) => format!("{}j", crate::numfmt::float_repr(*x).trim_end_matches(".0")),
        K::Str(t) => crate::ops::repr_str(t),
        K::Bytes(b) => crate::ops::repr_bytes(b),
        K::Ellipsis => "...".into(),
        K::Tuple(xs) => format!("({}{})", xs.iter().map(const_text).collect::<Vec<_>>().join(", "), if xs.len() == 1 { "," } else { "" }),
    }
}
