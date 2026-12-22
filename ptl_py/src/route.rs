//! Which engine may run a program.
//!
//! The typed engine is much faster on loops, but its containers are values, not references, and
//! it knows a small part of Python. `typed_safe` says yes only when both engines must agree:
//! every construct is on a short list, every name has a value before it is read, and no program
//! step can see one container through two names after a change. Anything else says no, and the
//! full engine runs the program. A wrong "no" costs speed; a wrong "yes" costs correctness, so
//! every unknown is a "no".
use crate::ast::*;
use crate::sym::{Interner, Sym};
use crate::val::{FastMap as HashMap, FastSet as HashSet};
use std::rc::Rc;

/// What is known about the values an expression can have.
#[derive(Clone, PartialEq, Debug)]
enum Kd { Bot, /// Immutable all the way down: text, numbers and `None`, tuples (a set of these).
    Imm(u8), Tup(Rc<Vec<Kd>>), Seq(Rc<Kd>), /// Keys and values.
    Map(Rc<(Kd, Kd)>), Top }
use Kd::*;
const TEXT: Kd = Imm(1);
const NUM: Kd = Imm(2);
const ANY: Kd = Imm(7);
impl Kd {
    fn depth(&self) -> u32 { match self { Seq(k) => 1 + k.depth(), Map(k) => 1 + k.1.depth(), Tup(v) => 1 + v.iter().map(Kd::depth).max().unwrap_or(0), _ => 0 } }
    fn join(&self, o: &Kd) -> Kd {
        match (self, o) {
            (Bot, k) | (k, Bot) => k.clone(),
            (Imm(a), Imm(b)) => Imm(a | b),
            (Tup(a), Tup(b)) if a.len() == b.len() => Tup(Rc::new(a.iter().zip(b.iter()).map(|(a, b)| a.join(b)).collect())),
            (Imm(m), Tup(_)) | (Tup(_), Imm(m)) if self.plain() && o.plain() => Imm(m | 4),
            (Tup(_), Tup(_)) if self.plain() && o.plain() => Imm(4),
            (Seq(a), Seq(b)) => Seq(Rc::new(a.join(b))),
            (Map(a), Map(b)) => Map(Rc::new((a.0.join(&b.0), a.1.join(&b.1)))),
            _ => Top,
        }
    }
    fn cut(self) -> Kd { if self.depth() > 8 { if self.plain() { ANY } else { Top } } else { self } }
    /// The value may nest without end (`x = [x]` in a loop): the typed engine prints only 256 levels.
    fn endless(&self) -> bool {
        self.depth() > 5 || match self { Tup(v) => v.iter().any(|k| matches!(k, Imm(m) if m & 4 != 0) || k.endless()), Seq(k) => k.endless(), Map(k) => k.1.endless(), _ => false }
    }
    fn wrap(self) -> Kd { Seq(Rc::new(self)).cut() }
    fn pair(a: Kd, b: Kd) -> Kd { Tup(Rc::new(vec![a, b])).cut() }
    /// What iteration gives.
    fn elem(&self) -> Kd {
        match self { Bot | Imm(2) => Bot, Imm(m) => if m & 4 != 0 { ANY } else { TEXT }, Tup(v) => v.iter().fold(Bot, |a, b| a.join(b)), Map(k) => k.0.clone(), Seq(k) => (**k).clone(), Top => Top }
    }
    /// What a subscript gives.
    fn item(&self) -> Kd { match self { Map(k) => k.1.clone(), k => k.elem() } }
    /// Part `i` of `n` in an assignment to several names.
    fn part(&self, i: usize, n: usize) -> Kd { match self { Tup(v) if v.len() == n => v[i].clone(), k => k.elem() } }
    fn plain(&self) -> bool { match self { Imm(_) | Bot => true, Tup(v) => v.iter().all(Kd::plain), _ => false } }
    /// Only text, or no text at all.
    fn pure(&self) -> bool { matches!(self, Bot | Imm(1) | Imm(2) | Imm(4) | Imm(6) | Tup(_)) }
}

/// Containers this deep or deeper may be visible elsewhere (`FRESH`: none).
type Level = u8;
const FRESH: Level = 9;
fn inner(l: Level) -> Level { if l >= FRESH { FRESH } else { l + 1 } }

struct Fun<'a> { f: &'a Func, at: usize, ret: Kd, ret_level: Level, locals: HashSet<Sym>, calls: HashSet<usize>, globals: HashSet<Sym>, mutates: bool, prints: bool }

/// Program state on one path: names that have a value, and how shared their containers are.
#[derive(Clone, PartialEq, Default)]
struct Flow { has: HashSet<Sym>, level: HashMap<Sym, Level>, dead: bool }
impl Flow {
    fn level(&self, n: Sym) -> Level { self.level.get(&n).copied().unwrap_or(FRESH) }
    fn join(&mut self, o: &Flow) {
        if o.dead { return }
        if self.dead { *self = o.clone(); return }
        self.has.retain(|n| o.has.contains(n));
        for (n, l) in &o.level { let e = self.level.entry(*n).or_insert(FRESH); *e = (*e).min(*l) }
    }
}

type Scope = usize; // 0: module, n + 1: function n
struct A<'a> {
    names: &'a Interner,
    funs: Vec<Fun<'a>>,
    by_name: HashMap<Sym, usize>,
    kinds: HashMap<(Scope, Sym), Kd>,
    math: HashSet<Sym>,
    changed: bool,
    endless: bool,
    budget: u32,
    scope: Scope,
    /// Module names that functions change, with the deepest change.
    gmut: HashMap<Sym, Level>,
    /// Module names that functions let escape, with the shallowest level.
    gshared: HashMap<Sym, Level>,
    st: Flow,
    loops: Vec<Vec<Flow>>,
    /// Containers a loop walks now.
    walking: Vec<Sym>,
    comp: Vec<(Sym, Option<(Sym, Level)>)>,
    /// The statement calls a function that changes a module container.
    mut_call: bool,
    at: usize,
    loops_seen: bool,
    /// Lazy objects (`range`, `zip`, generators) in places that only walk them.
    lazy: HashSet<usize>,
    chr: bool,
    letters: bool,
}
type Ok_<T = ()> = Option<T>;

/// The path `a[i][j]` as its root name and depth.
fn path(e: &E) -> Option<(Sym, Level)> {
    match &e.k { Ek::Name(n) => Some((*n, 0)), Ek::Index(b, i) if !matches!(i.k, Ek::Slice(..)) => path(b).map(|(n, d)| (n, d.saturating_add(1).min(FRESH))), _ => None }
}

/// True when the typed engine gives the same result as Python for `body`. `inputs` are names
/// the host sets before the program starts.
pub fn typed_safe(source: &str, body: &[S], names: &Interner, inputs: &[(Sym, E)]) -> bool {
    if source.len() > 60_000 { return false }
    let mut a = A {
        names, funs: vec![], by_name: HashMap::default(), kinds: HashMap::default(), math: HashSet::default(), changed: false, endless: false, budget: 400_000, scope: 0, gmut: HashMap::default(), gshared: HashMap::default(),
        st: Flow::default(), loops: vec![], walking: vec![], comp: vec![], mut_call: false, at: 0, loops_seen: false, lazy: HashSet::default(), chr: false, letters: false,
    };
    a.program(body, inputs).is_some() && !a.endless && (!a.letters || (source.is_ascii() && !a.chr))
}

fn need(b: bool) -> Ok_ { if b { Some(()) } else { None } }

impl<'a> A<'a> {
    fn has_call(&self, e: &E) -> bool {
        match &e.k {
            Ek::Const(_) | Ek::Name(_) => false,
            Ek::Bin(_, a, b) | Ek::Index(a, b) => self.has_call(a) || self.has_call(b),
            Ek::Un(_, a) => self.has_call(a),
            Ek::Tuple(v) | Ek::List(v) => v.iter().any(|x| self.has_call(x)),
            Ek::Call(f, args) => !matches!(&f.k, Ek::Name(n) if matches!(self.n(*n), "len" | "ord" | "int")) || args.iter().any(|a| self.has_call(Self::arg(a))),
            _ => true,
        }
    }
    /// Allow a lazy object at `e`, which is only walked.
    fn walk(&mut self, e: &E) { self.lazy.insert(e as *const E as usize); }
    fn lazy_ok(&self, e: &E) -> Ok_ { need(self.lazy.contains(&(e as *const E as usize))) }
    fn is_lazy(&self, e: &E) -> bool {
        match &e.k { Ek::Comp(c) => c.kind == CompKind::Gen, Ek::Call(f, _) => match &f.k { Ek::Name(n) => matches!(self.n(*n), "range" | "enumerate" | "zip" | "reversed"), Ek::Attr(_, m) => matches!(self.n(*m), "keys" | "values" | "items"), _ => false }, _ => false }
    }
    fn is_call(&self, e: &E, names: &[&str]) -> bool { matches!(&e.k, Ek::Call(f, _) if matches!(&f.k, Ek::Name(n) | Ek::Attr(_, n) if names.contains(&self.n(*n)))) }
    fn n(&self, s: Sym) -> &'a str { let names = self.names; names.name(s) }
    fn program(&mut self, body: &'a [S], inputs: &[(Sym, E)]) -> Ok_ {
        for (at, s) in body.iter().enumerate() {
            if let Sk::Def(f) = &s.k {
                need(!f.is_async && f.decorators.is_empty() && f.tparams.is_empty() && !is_builtin(self.n(f.name)) && self.by_name.insert(f.name, self.funs.len()).is_none())?;
                let p = &f.params;
                need(p.vararg.is_none() && p.kwarg.is_none() && p.kwonly.is_empty() && p.pos_only == 0)?;
                let mut locals = HashSet::default();
                for x in &p.pos {
                    need(locals.insert(x.name))?;
                    if let Some(d) = &x.default { need(matches!(d.k, Ek::Const(_)) || matches!(&d.k, Ek::Un(UnOp::Neg, c) if matches!(c.k, Ek::Const(_))))? }
                    if let Some(t) = &x.ann { self.ann(t)? }
                }
                if let Some(t) = &f.returns { self.ann(t)? }
                self.bound(&f.body, &mut locals)?;
                self.funs.push(Fun { f, at, ret: Bot, ret_level: FRESH, locals, calls: HashSet::default(), globals: HashSet::default(), mutates: false, prints: false });
            }
        }
        let mut globals = HashSet::default();
        self.bound(body, &mut globals)?;
        globals.extend(inputs.iter().map(|i| i.0));
        for n in globals.iter().chain(self.funs.iter().flat_map(|f| &f.locals)) { need(!self.by_name.contains_key(n) && !is_builtin(self.n(*n)))? }
        // the last expression is the result, but None leaves that to a global `result`
        if let Some(S { k: Sk::Expr(e), .. }) = body.last() {
            need(!matches!(e.k, Ek::Const(K::Str(_))))?;
            if globals.iter().any(|n| self.n(*n) == "result") { need(!matches!(e.k, Ek::Call(..) | Ek::IfExp(_) | Ek::Bool(..)) || self.is_call(e, &["print", "len", "sum", "str", "sorted", "round"]))? }
        }
        for (n, e) in inputs { let k = self.kind(e)?; self.kinds.insert((0, *n), k); }
        // what every name can hold
        for round in 0.. {
            need(round < 12)?;
            self.changed = false;
            self.scope = 0;
            self.kinds_of(body)?;
            for i in 0..self.funs.len() {
                self.scope = i + 1;
                let f = self.funs[i].f;
                for p in &f.params.pos { if let Some(d) = &p.default { let k = self.kind(d)?; self.set((i + 1, p.name), k) } }
                self.kinds_of(&f.body)?;
                self.funs[i].ret = self.funs[i].ret.join(&if ends(&f.body) { Bot } else { NUM });
            }
            if !self.changed { break }
        }
        // what a call can reach
        for _ in 0..self.funs.len() {
            for i in 0..self.funs.len() {
                for c in self.funs[i].calls.clone() {
                    let (calls, globals, m, p) = { let g = &self.funs[c]; (g.calls.clone(), g.globals.clone(), g.mutates, g.prints) };
                    let f = &mut self.funs[i];
                    f.calls.extend(calls);
                    f.globals.extend(globals);
                    f.mutates |= m;
                    f.prints |= p;
                }
            }
        }
        // how containers are shared, on every path
        for round in 0.. {
            need(round < 12)?;
            let before = (self.gshared.clone(), self.funs.iter().map(|f| f.ret_level).collect::<Vec<_>>());
            for i in 0..self.funs.len() {
                self.scope = i + 1;
                let f = self.funs[i].f;
                self.st = Flow::default();
                for p in &f.params.pos { self.st.has.insert(p.name); if !self.kind_of(p.name).plain() { self.st.level.insert(p.name, 0); } }
                self.block(&f.body)?;
            }
            if before == (self.gshared.clone(), self.funs.iter().map(|f| f.ret_level).collect()) { break }
        }
        self.scope = 0;
        self.st = Flow::default();
        self.st.has.extend(inputs.iter().map(|i| i.0));
        for (at, s) in body.iter().enumerate() { self.at = at; self.stmt(s)? }
        Some(())
    }

    /// Every name the block binds.
    fn bound(&mut self, b: &'a [S], out: &mut HashSet<Sym>) -> Ok_ {
        fn target(e: &E, out: &mut HashSet<Sym>) -> Ok_ {
            match &e.k { Ek::Name(n) => { out.insert(*n); } Ek::Index(..) => {} Ek::Tuple(v) | Ek::List(v) => for x in v { target(x, out)? }, _ => return None }
            Some(())
        }
        for s in b {
            match &s.k {
                Sk::Assign(t, _) => for t in t { target(t, out)? },
                Sk::Aug(t, ..) | Sk::Ann(t, ..) => target(t, out)?,
                Sk::For { target: t, body, orelse, .. } => { target(t, out)?; self.bound(body, out)?; self.bound(orelse, out)? }
                Sk::While(_, a, b) => { self.bound(a, out)?; self.bound(b, out)? }
                Sk::If(arms, e) => { for a in arms { self.bound(&a.1, out)? } self.bound(e, out)? }
                _ => {}
            }
        }
        Some(())
    }
    fn ann(&self, e: &E) -> Ok_ {
        match &e.k {
            Ek::Const(K::None) => Some(()),
            Ek::Name(n) => need(matches!(self.n(*n), "int" | "str" | "bool" | "list" | "dict" | "tuple" | "List" | "Dict" | "Tuple" | "Optional")),
            Ek::Index(a, b) => { self.ann(a)?; self.ann(b) }
            Ek::Tuple(v) => { for x in v { self.ann(x)? } Some(()) }
            Ek::Bin(BinOp::Or, a, b) => { self.ann(a)?; self.ann(b) }
            _ => None,
        }
    }

    // ------------------------------------------------------------------------------- kinds

    fn is_local(&self, n: Sym) -> bool { self.scope > 0 && self.funs[self.scope - 1].locals.contains(&n) }
    fn key(&self, n: Sym) -> (Scope, Sym) { (if self.is_local(n) { self.scope } else { 0 }, n) }
    fn kind_of(&self, n: Sym) -> Kd {
        if self.comp.iter().any(|c| c.0 == n) { return self.kinds.get(&(self.scope, n)).cloned().unwrap_or(Bot) }
        self.kinds.get(&self.key(n)).cloned().unwrap_or(Bot)
    }
    fn set(&mut self, key: (Scope, Sym), k: Kd) {
        let old = self.kinds.entry(key).or_insert(Bot);
        let new = old.join(&k).cut();
        self.endless |= new.endless() || k.endless();
        if new != *old { *old = new; self.changed = true }
    }
    fn bind(&mut self, t: &E, k: Kd) -> Ok_ {
        match &t.k {
            Ek::Name(n) => { let key = self.key(*n); need(self.scope == 0 || key.0 > 0)?; self.set(key, k) }
            Ek::Tuple(v) | Ek::List(v) => { need(!matches!(k, Map(_)))?; for (i, x) in v.iter().enumerate() { self.bind(x, k.part(i, v.len()))? } }
            Ek::Index(b, i) => {
                need(!matches!(i.k, Ek::Slice(..)) && !self.has_call(i) && !self.has_call(b))?;
                let i = self.kind(i)?;
                self.kind(b)?;
                self.store(b, k, i)?
            }
            _ => return None,
        }
        Some(())
    }
    /// A value of kind `k` goes into the container `c`.
    fn store(&mut self, c: &E, k: Kd, index: Kd) -> Ok_ {
        let (n, d) = path(c)?;
        need(!self.comp.iter().any(|c| c.0 == n))?;
        let key = self.key(n);
        if self.scope > 0 && key.0 == 0 { let g = self.gmut.entry(n).or_insert(0); *g = (*g).max(d); self.funs[self.scope - 1].mutates = true; self.funs[self.scope - 1].globals.insert(n); }
        // rebuild the shape around the element
        fn put(old: &Kd, d: Level, k: &Kd, key: &Kd) -> Kd {
            if d == 0 { return match old { Map(v) => Map(Rc::new((v.0.join(key), v.1.join(k)))), Seq(v) => Seq(Rc::new(v.join(k))), Bot => Bot, _ => Top } }
            match old { Map(v) => Map(Rc::new((v.0.clone(), put(&v.1, d - 1, k, key)))), Seq(v) => Seq(Rc::new(put(v, d - 1, k, key))), Bot => Bot, _ => Top }
        }
        let new = put(&self.kinds.get(&key).cloned().unwrap_or(Bot), d, &k, &index);
        self.set(key, new);
        Some(())
    }
    fn kinds_of(&mut self, b: &'a [S]) -> Ok_ { for s in b { self.kinds_stmt(s)? } Some(()) }
    fn kinds_stmt(&mut self, s: &'a S) -> Ok_ {
        match &s.k {
            Sk::Expr(e) => { self.kind(e)?; }
            Sk::Assign(ts, v) => {
                if let (1, Ek::Tuple(t), Ek::Tuple(v)) = (ts.len(), &ts[0].k, &v.k) {
                    need(t.len() == v.len())?;
                    let ks = v.iter().map(|x| self.kind(x)).collect::<Option<Vec<_>>>()?;
                    for (t, k) in t.iter().zip(ks) { self.bind(t, k)? }
                    return Some(());
                }
                let k = self.kind(v)?;
                need(ts.len() == 1 || k.plain())?;
                for t in ts { self.bind(t, k.clone())? }
            }
            Sk::Aug(t, op, v) => {
                let (a, b) = (self.kind(t)?, self.kind(v)?);
                let k = self.arith(*op, &a, &b)?;
                need(matches!(t.k, Ek::Name(_) | Ek::Index(..)))?;
                self.bind(t, k)?;
            }
            Sk::Ann(t, ann, v) => { need(matches!(t.k, Ek::Name(_)))?; self.ann(ann)?; let k = self.kind(v.as_ref()?)?; self.bind(t, k)? }
            Sk::If(arms, e) => { for (c, b) in arms { self.kind(c)?; self.kinds_of(b)? } self.kinds_of(e)? }
            Sk::While(c, b, e) => { self.loops_seen = true; self.kind(c)?; self.kinds_of(b)?; self.kinds_of(e)? }
            Sk::For { target, iter, body, orelse, is_async } => {
                need(!is_async && no_index(target))?;
                self.loops_seen = true;
                self.walk(iter);
                let k = self.kind(iter)?;
                self.bind(target, k.elem())?;
                self.kinds_of(body)?;
                self.kinds_of(orelse)?
            }
            Sk::Def(_) => {} // nested ones fail in `stmt`
            Sk::Return(v) => {
                need(self.scope > 0)?;
                let k = match v { Some(v) => self.kind(v)?, None => NUM };
                let i = self.scope - 1;
                let new = self.funs[i].ret.join(&k);
                self.endless |= new.endless() || k.endless();
                if new != self.funs[i].ret { self.funs[i].ret = new; self.changed = true }
            }
            Sk::Import(v) => need(self.scope == 0 && v.iter().all(|(p, a)| p.len() == 1 && a.is_none() && self.n(p[0]) == "math"))?,
            Sk::From(m, 0, Some(v)) => {
                need(self.scope == 0 && m.len() == 1 && v.iter().all(|x| x.1.is_none()))?;
                match self.n(m[0]) {
                    "typing" => need(v.iter().all(|x| matches!(self.n(x.0), "List" | "Dict" | "Tuple" | "Optional")))?,
                    "__future__" => {}
                    "math" => for x in v { need(math_fn(self.n(x.0)).is_some())?; self.math.insert(x.0); },
                    _ => return None,
                }
            }
            Sk::Del(v) => for t in v { let Ek::Index(b, i) = &t.k else { return None }; need(!matches!(i.k, Ek::Slice(..)) && !self.has_call(t))?; self.kind(t)?; self.store(b, Bot, Bot)? },
            Sk::Assert(c, m) => { self.kind(c)?; if let Some(m) = m { self.kind(m)?; } }
            Sk::Pass | Sk::Break | Sk::Continue => {}
            _ => return None,
        }
        Some(())
    }
    fn arith(&self, op: BinOp, a: &Kd, b: &Kd) -> Ok_<Kd> {
        // the typed engine joins text with a number; Python refuses
        if op == BinOp::Add && a.plain() && b.plain() { need(a.pure() && b.pure() && ((*a == TEXT) == (*b == TEXT) || *a == Bot || *b == Bot))? }
        Some(match (a, b) {
            (Bot, _) | (_, Bot) if a.plain() && b.plain() => Bot,
            (Tup(x), Tup(y)) if op == BinOp::Add && a.plain() && b.plain() => Tup(Rc::new(x.iter().chain(y.iter()).cloned().collect())).cut(),
            _ if a.plain() && b.plain() => if op == BinOp::Mul { if *a == NUM && *b == NUM { NUM } else if a.join(b) == Imm(3) && a.pure() && b.pure() { TEXT } else { ANY } } else if op == BinOp::Add { if *a == TEXT { TEXT } else if *a == NUM && *b == NUM { NUM } else { ANY } } else { NUM },
            (Seq(_), Seq(_) | Bot) | (Bot, Seq(_)) if op == BinOp::Add => a.join(b),
            (Seq(_), Imm(_) | Bot) if op == BinOp::Mul => a.clone(),
            (Imm(_) | Bot, Seq(_)) if op == BinOp::Mul => b.clone(),
            _ => return None,
        })
    }
    fn kind(&mut self, e: &E) -> Ok_<Kd> {
        self.budget = self.budget.checked_sub(1)?;
        Some(match &e.k {
            Ek::Const(k) => match k { K::None | K::Bool(_) | K::Int(_) | K::Float(_) => NUM, K::Str(t) => { need(t.is_ascii() && !t.bytes().any(|b| (0x1c..0x20).contains(&b)))?; TEXT } _ => return None },
            Ek::Name(n) => {
                if let Some(false) = self.comp.iter().rev().find(|c| c.0 == *n).map(|_| false) { return Some(self.kind_of(*n)) }
                if self.is_local(*n) { return Some(self.kind_of(*n)) }
                if self.math.contains(n) { need(math_fn(self.n(*n)) == Some(false))?; return Some(NUM) }
                if self.n(*n) == "__name__" { return Some(TEXT) }
                need(!self.by_name.contains_key(n) && !is_builtin(self.n(*n)))?;
                if self.scope > 0 { self.funs[self.scope - 1].globals.insert(*n); }
                self.kind_of(*n)
            }
            Ek::FStr(ps) => { for p in ps { if let FPart::Expr { e, conv, spec, debug } = p {
                need(debug.is_none() && matches!(conv, None | Some('r' | 's')))?;
                let k = self.kind(e)?;
                need(spec.is_empty() || (k.plain() && conv.is_none()))?;
                for q in spec { let FPart::Lit(t) = q else { return None }; need(plain_spec(t, &k))? }
            } else if let FPart::Lit(t) = p { need(t.is_ascii())? } } TEXT }
            Ek::Bin(op, a, b) => {
                if *op == BinOp::Pow { need(matches!(&b.k, Ek::Const(K::Int(0..=1000)) | Ek::Const(K::Float(_))))? }
                need(!matches!(op, BinOp::MatMul))?;
                let (x, y) = (self.kind(a)?, self.kind(b)?);
                self.arith(*op, &x, &y)?
            }
            Ek::Un(op, a) => { let k = self.kind(a)?; if *op == UnOp::Not { NUM } else { need(k.plain())?; if k == Bot { Bot } else { NUM } } }
            Ek::Bool(_, v) => { let mut k = Bot; for x in v { let y = self.kind(x)?; k = k.join(&y) } k }
            Ek::Cmp(a, v) => {
                self.kind(a)?;
                for (op, b) in v { if matches!(op, CmpOp::In | CmpOp::NotIn) && self.is_call(b, &["range", "keys", "values"]) { self.walk(b) } need(!matches!(op, CmpOp::Is | CmpOp::IsNot) || (v.len() == 1 && matches!(b.k, Ek::Const(K::None))))?; self.kind(b)?; }
                NUM
            }
            Ek::Index(a, i) => {
                let k = self.kind(a)?;
                if let Ek::Slice(x, y, z) = &i.k { for p in [x, y, z].into_iter().flatten() { need(self.kind(p)?.plain())? } need(!matches!(k, Map(_)))?; k } else { need(self.kind(i)?.plain())?; match (&k, &i.k) { (Tup(v), Ek::Const(K::Int(n))) if *n >= 0 && (*n as usize) < v.len() => v[*n as usize].clone(), _ => k.item() } }
            }
            Ek::List(v) => { let mut k = Bot; for x in v { let y = self.kind(x)?; k = k.join(&y) } k.wrap() }
            Ek::Tuple(v) => { need(v.len() <= 12)?; let mut ks = vec![]; for x in v { ks.push(self.kind(x)?) } Tup(Rc::new(ks)).cut() }
            Ek::Dict(v) => { let (mut i, mut k) = (Bot, Bot); for (a, b) in v { let x = self.kind(a.as_ref()?)?; need(x.plain())?; i = i.join(&x); let y = self.kind(b)?; k = k.join(&y) } Map(Rc::new((i, k))).cut() }
            Ek::IfExp(t) => { self.kind(&t.0)?; let a = self.kind(&t.1)?; a.join(&self.kind(&t.2)?) }
            Ek::Comp(c) => {
                self.loops_seen = true;
                need(c.kind != CompKind::Set)?;
                if c.kind == CompKind::Gen {
                    self.lazy_ok(e)?;
                    let mut fs = vec![];
                    calls(e, &mut |n| fs.push(n));
                    need(!fs.iter().any(|n| self.n(*n) == "print" || self.by_name.get(n).is_some_and(|i| self.funs[*i].prints || self.funs[*i].mutates)))?;
                }
                let n0 = self.comp.len();
                for g in &c.gens {
                    need(!g.is_async && no_index(&g.target))?;
                    self.walk(&g.iter);
                    let k = self.kind(&g.iter)?;
                    self.comp_names(&g.target, None)?;
                    self.comp_kinds(&g.target, k.elem())?;
                    for x in &g.ifs { self.kind(x)?; }
                }
                let k = self.kind(&c.elt)?;
                let v = match &c.val { Some(v) => { need(k.plain())?; Some(self.kind(v)?) } None => None };
                self.comp.truncate(n0);
                match v { Some(v) => Map(Rc::new((k, v))).cut(), None => k.wrap() }
            }
            Ek::Attr(b, n) => { need(matches!(&b.k, Ek::Name(m) if self.n(*m) == "math" && !self.is_local(*m)) && math_fn(self.n(*n)) == Some(false))?; NUM }
            Ek::Call(f, args) => self.call_kind(e, f, args)?,
            _ => return None,
        })
    }
    fn comp_names(&mut self, t: &E, root: Option<(Sym, Level)>) -> Ok_ {
        match &t.k { Ek::Name(n) => { need(!is_builtin(self.n(*n)) && !self.by_name.contains_key(n) && !self.math.contains(n))?; self.comp.push((*n, root)) } Ek::Tuple(v) | Ek::List(v) => for x in v { self.comp_names(x, root)? }, _ => return None }
        Some(())
    }
    fn comp_kinds(&mut self, t: &E, k: Kd) -> Ok_ {
        match &t.k { Ek::Name(n) => self.set((self.scope, *n), k), Ek::Tuple(v) | Ek::List(v) => { need(!matches!(k, Map(_)))?; for (i, x) in v.iter().enumerate() { self.comp_kinds(x, k.part(i, v.len()))? } } _ => return None }
        Some(())
    }
    fn call_kind(&mut self, whole: &E, f: &E, args: &[Arg]) -> Ok_<Kd> {
        if let (Ek::Name(_) | Ek::Attr(..), Some(Arg::Pos(a))) = (&f.k, args.first()) {
            if self.is_lazy(a) {
                let (n, method) = match &f.k { Ek::Name(n) if !self.by_name.contains_key(n) => (self.n(*n), false), Ek::Attr(_, n) => (self.n(*n), true), _ => return None };
                need(match (n, method) {
                    ("list" | "sorted" | "tuple" | "enumerate" | "zip", false) => true,
                    ("sum" | "any" | "all" | "min" | "max", false) => args.len() == 1,
                    ("len", false) => self.is_call(a, &["range", "keys", "values", "items"]),
                    ("reversed", false) => self.is_call(a, &["range"]),
                    ("join" | "extend", true) => true,
                    _ => false,
                })?;
                self.walk(a);
                if n == "zip" { for a in args { self.walk(Self::arg(a)) } }
            }
        }
        if matches!(&f.k, Ek::Name(n) if self.n(*n) == "zip") { for a in args { self.walk(Self::arg(a)) } }
        let mut pos = vec![];
        let mut kw = vec![];
        for a in args { match a { Arg::Pos(e) => { let k = self.kind(e)?; pos.push(k) } Arg::Kw(n, e) => { let k = self.kind(e)?; kw.push((*n, k, e)) } _ => return None } }
        let first = pos.first().cloned().unwrap_or(Bot);
        let flat = pos.iter().all(Kd::plain);
        match &f.k {
            Ek::Name(n) if self.by_name.contains_key(n) && !self.is_local(*n) => {
                let i = self.by_name[n];
                if self.scope > 0 { self.funs[self.scope - 1].calls.insert(i); }
                let ps = &self.funs[i].f.params.pos;
                need(pos.len() <= ps.len())?;
                let mut keys: Vec<(Sym, Kd)> = ps.iter().map(|p| p.name).zip(pos).collect();
                for (n, k, _) in kw { need(ps.iter().any(|p| p.name == n) && !keys.iter().any(|x| x.0 == n))?; keys.push((n, k)) }
                need(ps.iter().all(|p| p.default.is_some() || keys.iter().any(|k| k.0 == p.name)))?;
                for (n, k) in keys { self.set((i + 1, n), k) }
                Some(self.funs[i].ret.clone())
            }
            Ek::Name(n) if self.math.contains(n) => { need(math_fn(self.n(*n)) == Some(true) && flat && kw.is_empty())?; Some(NUM) }
            Ek::Name(n) => {
                need(!self.is_local(*n) && !self.comp.iter().any(|c| c.0 == *n))?;
                let name = self.n(*n);
                if name == "print" { if self.scope > 0 { self.funs[self.scope - 1].prints = true } for (n, _, e) in &kw { need(matches!(self.n(*n), "sep" | "end") && matches!(e.k, Ek::Const(K::Str(_))))? } return Some(NUM) }
                if name == "sorted" { need(pos.len() == 1 && kw.iter().all(|(n, _, e)| self.n(*n) == "reverse" && matches!(e.k, Ek::Const(K::Bool(_)))))?; return Some(first.elem().wrap()) }
                need(kw.is_empty())?;
                if matches!(name, "range" | "enumerate" | "zip" | "reversed") { self.lazy_ok(whole)? }
                Some(match (name, pos.len()) {
                    ("len" | "any" | "all", 1) => NUM,
                    ("repr" | "str", 1) => TEXT,
                    ("range", 1..=3) => { need(flat)?; NUM.wrap() }
                    ("int" | "float" | "bool" | "abs" | "ord", 1) | ("round", 1 | 2) => { need(flat && args.get(1).is_none_or(|d| matches!(Self::arg(d).k, Ek::Const(K::Int(0..=300)))))?; NUM }
                    ("divmod", 2) => { need(flat)?; Kd::pair(NUM, NUM) }
                    ("chr", 1) => { need(flat)?; self.chr = true; TEXT }
                    ("sum", 1) => { need(matches!(first.elem(), NUM | Bot))?; NUM }
                    ("min" | "max", 1) => { need(first.elem().plain())?; first.elem() }
                    ("min" | "max", 2..) => { need(flat)?; pos.iter().fold(Bot, |a, b| a.join(b)) }
                    ("list", 0) => Bot.wrap(),
                    ("dict", 0) => Map(Rc::new((Bot, Bot))),
                    ("list" | "reversed", 1) => first.elem().wrap(),
                    ("tuple", 1) => { need(first.elem().plain())?; Imm(4) }
                    ("enumerate", 1) => Kd::pair(NUM, first.elem()).wrap(),
                    ("zip", 2..) => { need(pos.len() <= 12)?; Tup(Rc::new(pos.iter().map(Kd::elem).collect())).cut().wrap() }
                    _ => return None,
                })
            }
            Ek::Attr(b, m) => {
                let name = self.n(*m);
                if matches!(&b.k, Ek::Name(x) if self.n(*x) == "math" && !self.is_local(*x)) { need(math_fn(name) == Some(true) && flat && kw.is_empty())?; return Some(NUM) }
                let k = self.kind(b)?;
                if name == "sort" { need(pos.is_empty() && matches!(k, Seq(_) | Bot) && kw.iter().all(|(n, _, e)| self.n(*n) == "reverse" && matches!(e.k, Ek::Const(K::Bool(_)))))?; self.store(b, Bot, Bot)?; return Some(NUM) }
                need(kw.is_empty())?;
                match &k {
                    Imm(_) | Tup(_) if k.plain() => { // strings (other types have none of these)
                        self.letters |= matches!(name, "upper" | "lower" | "title" | "capitalize" | "isdigit" | "isalpha" | "isalnum" | "isspace" | "isupper" | "islower" | "strip" | "lstrip" | "rstrip" | "split");
                        need(match (name, pos.len()) {
                            ("upper" | "lower" | "strip" | "lstrip" | "rstrip" | "isdigit" | "isalpha" | "isalnum" | "isspace" | "isupper" | "islower", 0) => true,
                            ("strip" | "lstrip" | "rstrip" | "startswith" | "endswith" | "find" | "count" | "index", 1) => flat,
                            ("split", 0 | 1) => { need(flat)?; return Some(TEXT.wrap()) }
                            ("replace", 2) => flat,
                            ("join", 1) => matches!(first.elem(), TEXT | Bot),
                            ("zfill" | "ljust" | "rjust", 1) => flat,
                            _ => false,
                        })?;
                        Some(if matches!(name, "find" | "count" | "index") || name.starts_with("is") || name.ends_with("swith") { NUM } else { TEXT })
                    }
                    Bot => Some(Bot),
                    Seq(v) => {
                        let v = (**v).clone();
                        Some(match (name, pos.len()) {
                            ("append", 1) => { self.store(b, first, Bot)?; NUM }
                            ("insert", 2) => { need(first.plain())?; self.store(b, pos[1].clone(), Bot)?; NUM }
                            ("extend", 1) => { self.store(b, first.elem(), Bot)?; NUM }
                            ("pop", 0 | 1) => { need(flat)?; self.store(b, Bot, Bot)?; v }
                            ("reverse" | "clear", 0) => { self.store(b, Bot, Bot)?; NUM }
                            ("remove", 1) => { need(flat)?; self.store(b, Bot, Bot)?; NUM }
                            ("index" | "count", 1) => { need(flat)?; NUM }
                            ("copy", 0) => k,
                            _ => return None,
                        })
                    }
                    Map(v) => {
                        let (i, v) = (**v).clone();
                        Some(match (name, pos.len()) {
                            ("get", 1) => { need(flat)?; v.join(&NUM) }
                            ("get", 2) => { need(first.plain())?; v.join(&pos[1]) }
                            ("keys" | "values" | "items", 0) if self.lazy_ok(whole).is_none() => return None,
                            ("keys", 0) => i.wrap(),
                            ("values", 0) => v.wrap(),
                            ("items", 0) => Kd::pair(i, v).wrap(),
                            ("pop", 1) => { need(flat)?; self.store(b, Bot, Bot)?; v }
                            ("copy", 0) => k,
                            _ => return None,
                        })
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // -------------------------------------------------------------------------------- flow

    fn global(&self, n: Sym) -> bool { self.scope == 0 || !self.is_local(n) }
    /// Containers of `n` from depth `d` down are now visible elsewhere.
    fn mark(&mut self, n: Sym, d: Level) -> Ok_ {
        if d >= FRESH { return Some(()) }
        if let Some(&(_, root)) = self.comp.iter().rev().find(|c| c.0 == n) { return match root { Some((r, l)) => { let l = l.saturating_add(d).min(FRESH - 1); self.mark_outer(r, l) } None => Some(()) } }
        self.mark_outer(n, d)
    }
    fn mark_outer(&mut self, n: Sym, d: Level) -> Ok_ {
        if self.global(n) {
            need(self.gmut.get(&n).is_none_or(|m| *m < d))?;
            if self.scope > 0 { let g = self.gshared.entry(n).or_insert(FRESH); *g = (*g).min(d); return Some(()) }
        }
        let l = self.st.level(n).min(d);
        self.st.level.insert(n, l);
        Some(())
    }
    fn mark_path(&mut self, e: &E, d: Level) -> Ok_ {
        match &e.k {
            Ek::Name(n) => self.mark(*n, d),
            Ek::Index(b, i) if !matches!(i.k, Ek::Slice(..)) => self.mark_path(b, inner(d)),
            Ek::Index(b, _) => self.mark_path(b, d.max(1)),
            Ek::Call(f, args) => {
                if let Ek::Attr(b, _) = &f.k { self.mark_path(b, d.max(1))? }
                for a in args { if let Arg::Pos(a) = a { if !self.kind(a)?.plain() { self.mark_path(a, 1)? } } }
                Some(())
            }
            Ek::IfExp(t) => { self.mark_path(&t.1, d)?; self.mark_path(&t.2, d) }
            Ek::Bool(_, v) | Ek::List(v) | Ek::Tuple(v) => { for x in v { self.mark_path(x, 0)? } let _ = d; Some(()) }
            Ek::Bin(_, a, b) => { self.mark_path(a, d.max(1))?; self.mark_path(b, d.max(1)) }
            _ => Some(()),
        }
    }
    /// The container at `c` changes; what goes in is shared from `l` on.
    fn mutate(&mut self, c: &E, l: Level) -> Ok_ {
        let (n, d) = path(c)?;
        need(!self.comp.iter().any(|c| c.0 == n) && !self.walking.contains(&n))?;
        self.read(n)?;
        if self.global(n) {
            need(self.gshared.get(&n).is_none_or(|s| *s > d))?;
            if self.scope > 0 { return need(l >= FRESH) }
            if let Some(m) = self.gmut.get(&n) { need(l >= FRESH || (d + 1).saturating_add(l) > *m)? }
        }
        need(self.st.level(n) > d)?;
        if l < FRESH { let v = self.st.level(n).min((d + 1).saturating_add(l)); self.st.level.insert(n, v); }
        Some(())
    }
    fn read(&mut self, n: Sym) -> Ok_ {
        if self.comp.iter().any(|c| c.0 == n) || self.math.contains(&n) || self.n(n) == "__name__" { return Some(()) }
        // a function this statement calls may change `n` between two looks at it
        need(!(self.mut_call && self.global(n) && self.gmut.contains_key(&n)))?;
        if self.scope > 0 && !self.is_local(n) { return Some(()) } // checked at the call
        need(self.st.has.contains(&n))
    }
    /// `e` is looked at, and nothing keeps it.
    fn used(&mut self, e: &E) -> Ok_ {
        self.budget = self.budget.checked_sub(1)?;
        match &e.k {
            Ek::Const(_) => {}
            Ek::Name(n) => self.read(*n)?,
            Ek::FStr(ps) => for p in ps { if let FPart::Expr { e, .. } = p { self.used(e)? } },
            Ek::Bin(_, a, b) => { self.used(a)?; self.used(b)? }
            Ek::Un(_, a) => self.used(a)?,
            Ek::Bool(_, v) | Ek::List(v) | Ek::Tuple(v) => for x in v { self.used(x)? },
            Ek::Cmp(a, v) => { self.used(a)?; for (op, b) in v { if matches!(op, CmpOp::In | CmpOp::NotIn) { self.base(b)? } else { self.used(b)? } } }
            Ek::Index(a, i) => { if self.kind(e)?.plain() { self.base(a)? } else { self.used(a)? } if let Ek::Slice(x, y, z) = &i.k { for p in [x, y, z].into_iter().flatten() { self.used(p)? } } else { self.used(i)? } }
            Ek::Dict(v) => for (a, b) in v { if let Some(a) = a { self.used(a)? } self.used(b)? },
            Ek::IfExp(t) => { self.used(&t.0)?; self.used(&t.1)?; self.used(&t.2)? }
            Ek::Attr(..) => {}
            Ek::Comp(_) | Ek::Call(..) => { self.value(e)?; }
            _ => return None,
        }
        Some(())
    }
    /// A container that is only looked into for an instant.
    fn base(&mut self, e: &E) -> Ok_ { if let Ek::Name(n) = &e.k { self.read(*n) } else { self.used(e) } }
    /// `e` is kept somewhere. How shared is it?
    fn value(&mut self, e: &E) -> Ok_<Level> {
        self.budget = self.budget.checked_sub(1)?;
        let plain = self.kind(e)?.plain();
        if plain && !matches!(e.k, Ek::Call(..) | Ek::Comp(_)) { self.used(e)?; return Some(FRESH) }
        Some(match &e.k {
            Ek::Name(n) => { self.used(e)?; self.mark(*n, 0)?; 0 }
            Ek::Index(a, i) => {
                self.used(e)?;
                if matches!(i.k, Ek::Slice(..)) { if self.kind(e)?.elem().plain() { FRESH } else { self.mark_path(a, 1)?; 1 } } else { self.mark_path(a, 1)?; 0 }
            }
            Ek::List(v) | Ek::Tuple(v) => { let mut l = FRESH; for x in v { l = l.min(inner(self.value(x)?)) } l }
            Ek::Dict(v) => { let mut l = FRESH; for (a, b) in v { if let Some(a) = a { self.used(a)? } l = l.min(inner(self.value(b)?)) } l }
            Ek::IfExp(t) => { self.used(&t.0)?; let a = self.value(&t.1)?; a.min(self.value(&t.2)?) }
            Ek::Bool(_, v) => { let mut l = FRESH; for x in v { l = l.min(self.value(x)?) } l }
            Ek::Bin(_, a, b) => {
                self.used(a)?;
                self.used(b)?;
                if self.kind(e)?.elem().plain() { FRESH } else { self.mark_path(a, 1)?; self.mark_path(b, 1)?; 1 }
            }
            Ek::Comp(c) => {
                let n0 = self.comp.len();
                for g in &c.gens {
                    self.walk_base(&g.iter)?;
                    let root = if self.kind(&g.iter)?.elem().plain() { None } else { match path(&g.iter) { Some((n, d)) => match self.comp.iter().rev().find(|c| c.0 == n) { Some(c) => c.1.map(|(r, l)| (r, (l + d + 1).min(FRESH - 1))), None => Some((n, (d + 1).min(FRESH - 1))) }, None => { self.mark_path(&g.iter, 1)?; None } } };
                    self.comp_names(&g.target, root)?;
                    for x in &g.ifs { self.used(x)? }
                }
                if let Some(v) = &c.val { self.used(&c.elt)?; let l = inner(self.value(v)?); self.comp.truncate(n0); l } else { let l = inner(self.value(&c.elt)?); self.comp.truncate(n0); l }
            }
            Ek::Call(f, args) => return self.call_level(f, args, plain, e),
            _ => return None,
        })
    }
    fn arg<'e>(a: &'e Arg) -> &'e E { match a { Arg::Pos(e) | Arg::Star(e) | Arg::Kw(_, e) | Arg::DStar(e) => e } }
    fn call_level(&mut self, f: &E, args: &[Arg], plain: bool, whole: &E) -> Ok_<Level> {
        if let Ek::Name(n) = &f.k {
            if let Some(&i) = self.by_name.get(n) {
                // the function and all it needs must exist by now
                if self.scope == 0 {
                    let f = &self.funs[i];
                    need(f.at < self.at && f.calls.iter().all(|c| self.funs[*c].at < self.at))?;
                    need(f.globals.iter().all(|g| self.st.has.contains(g)))?;
                    need(!f.globals.iter().any(|g| self.walking.contains(g) && self.gmut.contains_key(g)))?;
                }
                let level = self.funs[i].ret_level;
                for a in args {
                    let a = Self::arg(a);
                    if self.kind(a)?.plain() { self.used(a)?; continue }
                    if let Some((n, _)) = path(a) { need(!(self.global(n) && self.gmut.contains_key(&n)))? }
                    if level < FRESH && !plain { self.value(a)?; } else { self.used(a)? }
                }
                return Some(if plain { FRESH } else { level });
            }
            let name = self.n(*n);
            if name == "len" { self.base(Self::arg(&args[0]))?; return Some(FRESH) }
            for a in args { self.used(Self::arg(a))? }
            if plain || self.kind(whole)?.elem().plain() { return Some(FRESH) }
            for a in args { self.mark_path(Self::arg(a), 1)? }
            return Some(1);
        }
        let Ek::Attr(b, m) = &f.k else { return None };
        if matches!(&b.k, Ek::Name(x) if self.n(*x) == "math" && !self.is_local(*x)) { for a in args { self.used(Self::arg(a))? } return Some(FRESH) }
        let (name, k) = (self.n(*m), self.kind(b)?);
        if k.plain() { self.used(b)?; for a in args { self.used(Self::arg(a))? } return Some(FRESH) }
        self.base(b)?;
        match name {
            // these change the container, so they must be the whole statement
            "append" | "insert" | "extend" | "pop" | "reverse" | "clear" | "remove" | "sort" => None,
            "get" => { self.used(Self::arg(&args[0]))?; if let Some(d) = args.get(1) { self.value(Self::arg(d))?; } if plain { Some(FRESH) } else { self.mark_path(b, 1)?; Some(0) } }
            "index" | "count" => { for a in args { self.used(Self::arg(a))? } Some(FRESH) }
            "keys" | "values" | "items" | "copy" => { self.used(b)?; if plain || self.kind(whole)?.item().plain() { Some(FRESH) } else { self.mark_path(b, 1)?; Some(1) } }
            _ => None,
        }
    }
    /// A statement that is one changing method call: `(receiver, name, args)`.
    fn change<'e>(&mut self, e: &'e E) -> Ok_<Option<(&'e E, &'a str, &'e [Arg])>> {
        if let Ek::Call(f, args) = &e.k { if let Ek::Attr(b, m) = &f.k {
            let name = self.n(*m);
            if matches!(name, "append" | "insert" | "extend" | "pop" | "reverse" | "clear" | "remove" | "sort") && !self.kind(b)?.plain() { return Some(Some((b, name, args))) }
        } }
        Some(None)
    }
    /// Do the change; returns how shared the result is.
    fn do_change(&mut self, b: &E, name: &str, args: &[Arg]) -> Ok_<Level> {
        need(!self.has_call(b))?;
        if let Some((_, d)) = path(b) { if d > 0 { let Ek::Index(p, i) = &b.k else { return None }; self.base(p)?; self.used(i)? } }
        let mut l = FRESH;
        for (i, a) in args.iter().enumerate() {
            let a = Self::arg(a);
            if name == "append" || (name == "insert" && i == 1) { l = self.value(a)? }
            else if name == "extend" { self.used(a)?; if !self.kind(a)?.elem().plain() { self.mark_path(a, 1)?; l = 0 } }
            else { self.used(a)? }
        }
        let k = self.kind(b)?;
        let before = path(b).map(|(n, d)| self.st.level(n).saturating_sub(d + 1)).unwrap_or(0);
        self.mutate(b, l)?;
        Some(if name != "pop" || k.item().plain() { FRESH } else if self.scope > 0 && path(b).is_some_and(|p| !self.is_local(p.0)) { return None } else { before.min(FRESH) })
    }
    fn assign(&mut self, t: &E, l: Level) -> Ok_ {
        match &t.k {
            Ek::Name(n) => {
                if self.scope == 0 { if let Some(m) = self.gmut.get(n) { need(l > *m)? } need(!(self.walking.contains(n) && !self.kind_of(*n).plain()))? }
                self.st.has.insert(*n);
                let l = if self.kind_of(*n).plain() { FRESH } else { l };
                self.st.level.insert(*n, l);
            }
            Ek::Tuple(v) | Ek::List(v) => for x in v { self.assign(x, l.saturating_sub(if l >= FRESH { 0 } else { 1 }))? },
            Ek::Index(b, i) => { self.base(b)?; self.used(i)?; self.mutate(b, l)? }
            _ => return None,
        }
        Some(())
    }
    fn block(&mut self, b: &'a [S]) -> Ok_ { for s in b { self.stmt(s)? } Some(()) }
    fn stmt(&mut self, s: &'a S) -> Ok_ {
        self.budget = self.budget.checked_sub(1)?;
        self.mut_call = false;
        match &s.k {
            Sk::Expr(e) => { self.scan(e); if let Some((b, n, a)) = self.change(e)? { self.do_change(b, n, a)?; } else { self.used(e)? } }
            Sk::Assign(ts, v) => {
                self.scan(v);
                if let Some((b, n, a)) = self.change(v)? {
                    need(ts.len() == 1)?;
                    let l = self.do_change(b, n, a)?;
                    return self.assign(&ts[0], l);
                }
                if let (1, Ek::Tuple(t), Ek::Tuple(v)) = (ts.len(), &ts[0].k, &v.k) {
                    // `a, b = b, a` moves containers and shares nothing
                    let id = |v: &Vec<E>| v.iter().map(|x| if let Ek::Name(n) = &x.k { Some(*n) } else { None }).collect::<Option<Vec<_>>>();
                    if let (Some(x), Some(y)) = (id(t), id(v)) {
                        let (p, q): (HashSet<Sym>, HashSet<Sym>) = (x.iter().copied().collect(), y.iter().copied().collect());
                        if p == q && p.len() == x.len() && x.len() == y.len() {
                            for n in &y { self.read(*n)?; need(!self.gmut.contains_key(n) && !self.walking.contains(n) && (self.scope == 0 || self.is_local(*n)))? }
                            let l: Vec<Level> = y.iter().map(|n| self.st.level(*n)).collect();
                            for (n, l) in x.iter().zip(l) { self.st.level.insert(*n, l); }
                            return Some(());
                        }
                    }
                    let l = v.iter().map(|x| self.value(x)).collect::<Option<Vec<_>>>()?;
                    for (t, l) in t.iter().zip(l) { self.assign(t, l)? }
                    return Some(());
                }
                let l = self.value(v)?;
                for t in ts { self.assign(t, l)? }
            }
            Sk::Aug(t, _, v) => {
                self.scan(v);
                need(self.change(v)?.is_none())?;
                if let Some((n, _)) = path(t) { need(!(self.mut_call && self.gmut.contains_key(&n)))? }
                self.used(t)?;
                self.used(v)?;
                let k = self.kind(t)?;
                if k.plain() { if let Ek::Index(b, _) = &t.k { need(!self.has_call(t))?; self.mutate(b, FRESH)? } } else {
                    let l = if k.elem().plain() { FRESH } else { self.mark_path(v, 1)?; 0 };
                    self.mutate(t, l)?
                }
            }
            Sk::Ann(t, _, Some(v)) => { self.scan(v); need(self.change(v)?.is_none())?; let l = self.value(v)?; self.assign(t, l)? }
            Sk::If(arms, e) => {
                let mut out = Flow { dead: true, ..Flow::default() };
                for (c, b) in arms {
                    self.mut_call = false;
                    self.scan(c);
                    self.used(c)?;
                    let here = self.st.clone();
                    self.block(b)?;
                    out.join(&self.st);
                    self.st = here;
                }
                self.block(e)?;
                out.join(&self.st);
                self.st = out;
            }
            Sk::While(c, b, e) => self.looped(None, Some(c), b, e)?,
            Sk::For { target, iter, body, orelse, .. } => {
                self.scan(iter);
                self.walk_base(iter)?;
                let shared = !self.kind(iter)?.elem().plain();
                if shared { self.mark_path(iter, 1)? }
                let n = self.walking.len();
                self.roots(iter)?;
                if self.scope > 0 { for r in &self.walking[n..] { need(self.is_local(*r) || !self.gmut.contains_key(r))? } }
                self.looped(Some(target), None, body, orelse)?;
                self.walking.truncate(n);
            }
            Sk::Def(f) => need(self.scope == 0 && self.by_name.get(&f.name).is_some_and(|i| self.funs[*i].at == self.at && std::ptr::eq(self.funs[*i].f, &**f)))?,
            Sk::Return(v) => {
                if let Some(v) = v {
                    self.scan(v);
                    // a local that leaves with its function has no other owner
                    let l = match &v.k {
                        Ek::Name(n) if self.is_local(*n) => { self.used(v)?; if self.kind_of(*n).plain() { FRESH } else { self.st.level(*n) } }
                        Ek::Tuple(xs) if { let ns: Vec<Sym> = xs.iter().filter_map(|x| if let Ek::Name(n) = &x.k { Some(*n) } else { None }).collect(); ns.len() == xs.len() && ns.iter().collect::<HashSet<_>>().len() == xs.len() && ns.iter().all(|n| self.is_local(*n)) } => {
                            let mut l = FRESH;
                            for x in xs { if let Ek::Name(n) = &x.k { self.used(x)?; if !self.kind_of(*n).plain() { l = l.min(inner(self.st.level(*n))) } } }
                            l
                        }
                        _ => if let Some((b, n, a)) = self.change(v)? { self.do_change(b, n, a)? } else { self.value(v)? },
                    };
                    let f = &mut self.funs[self.scope - 1];
                    f.ret_level = f.ret_level.min(l);
                }
                self.st.dead = true;
            }
            Sk::Import(_) | Sk::From(..) => {}
            Sk::Del(v) => for t in v { let Ek::Index(b, i) = &t.k else { return None }; self.base(b)?; self.used(i)?; self.mutate(b, FRESH)? },
            Sk::Assert(c, m) => { self.scan(c); self.used(c)?; if let Some(m) = m { self.scan(m); self.used(m)? } }
            Sk::Pass => {}
            Sk::Break | Sk::Continue => { let st = self.st.clone(); self.loops.last_mut()?.push(st); self.st.dead = true }
            _ => return None,
        }
        Some(())
    }
    fn looped(&mut self, target: Option<&E>, cond: Option<&E>, body: &'a [S], orelse: &'a [S]) -> Ok_ {
        need(self.loops.len() < 8)?;
        for round in 0.. {
            need(round < 14)?;
            let start = self.st.clone();
            if let Some(c) = cond { self.mut_call = false; self.scan(c); self.used(c)?; }
            let mut out = self.st.clone();
            if cond.is_some_and(|c| matches!(&c.k, Ek::Const(K::Bool(true)) | Ek::Const(K::Int(1)))) { out.dead = true }
            if let Some(t) = target { self.assign(t, 0)? }
            self.loops.push(vec![]);
            self.block(body)?;
            let exits = self.loops.pop()?;
            // the next round starts from every way to reach the top
            let mut next = start.clone();
            next.join(&self.st);
            for x in &exits { next.join(x) }
            if next == start {
                self.st = out;
                for x in &exits { self.st.join(x) }
                if !orelse.is_empty() {
                    let after = self.st.clone();
                    self.block(orelse)?;
                    self.st.join(&after);
                }
                return Some(());
            }
            self.st = next;
        }
        None
    }
    fn walk_base(&mut self, e: &E) -> Ok_ {
        if let Ek::Name(n) = &e.k { return self.read(*n) }
        self.used(e)
    }
    /// Names of the containers that a loop over `e` walks while it runs.
    fn roots(&mut self, e: &E) -> Ok_ {
        if let Some((n, _)) = path(e) { if !self.kind_of(n).plain() { self.walking.push(n) } return Some(()) }
        match &e.k {
            Ek::Index(b, i) if !matches!(i.k, Ek::Slice(..)) => self.roots(b)?,
            Ek::List(v) | Ek::Tuple(v) => for x in v { self.roots(x)? },
            Ek::Dict(v) => for (_, x) in v { self.roots(x)? },
            _ => {}
        }
        if let Ek::Call(f, args) = &e.k {
            match &f.k {
                Ek::Name(n) if matches!(self.n(*n), "enumerate" | "zip" | "reversed") || self.by_name.contains_key(n) => for a in args { self.roots(Self::arg(a))? },
                Ek::Attr(b, _) => self.roots(b)?,
                _ => {}
            }
        }
        if let Ek::IfExp(t) = &e.k { self.roots(&t.1)?; self.roots(&t.2)? }
        if let Ek::Bool(_, v) = &e.k { for x in v { self.roots(x)? } }
        Some(())
    }
    /// Does `e` call a function that changes a module container?
    fn scan(&mut self, e: &E) { if !self.gmut.is_empty() { let mut found = false; calls(e, &mut |n| if let Some(i) = self.by_name.get(&n) { found |= self.funs[*i].mutates }); self.mut_call |= found } }
}

fn ends(b: &[S]) -> bool {
    match b.last().map(|s| &s.k) { Some(Sk::Return(_)) => true, Some(Sk::If(arms, e)) => !e.is_empty() && ends(e) && arms.iter().all(|a| ends(&a.1)), _ => false }
}
/// A format both engines write alike: `[<>^][+][0][width][,][.digits][type]` that fits the value.
fn plain_spec(t: &str, k: &Kd) -> bool {
    let num = *k == NUM;
    let mut b = t.bytes().peekable();
    b.next_if(|c| matches!(c, b'<' | b'>' | b'^'));
    if b.next_if_eq(&b'+').is_some() && !num { return false }
    let zero = b.next_if_eq(&b'0').is_some();
    while b.next_if(u8::is_ascii_digit).is_some() {}
    if (b.next_if_eq(&b',').is_some() && (zero || !num)) || (zero && !num) { return false }
    let digits = b.next_if_eq(&b'.').is_some();
    while b.next_if(u8::is_ascii_digit).is_some() {}
    match (b.next(), b.next()) {
        (None, _) => !digits || *k == TEXT,
        (Some(b's'), None) => *k == TEXT,
        (Some(b'd' | b'x' | b'X' | b'b' | b'o'), None) => num && !digits,
        (Some(b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'%'), None) => num,
        _ => false,
    }
}
fn no_index(t: &E) -> bool { match &t.k { Ek::Name(_) => true, Ek::Tuple(v) | Ek::List(v) => v.iter().all(no_index), _ => false } }
fn calls(e: &E, f: &mut dyn FnMut(Sym)) {
    match &e.k {
        Ek::FStr(ps) => for p in ps { if let FPart::Expr { e, .. } = p { calls(e, f) } },
        Ek::Bin(_, a, b) | Ek::Index(a, b) => { calls(a, f); calls(b, f) }
        Ek::Un(_, a) | Ek::Attr(a, _) => calls(a, f),
        Ek::Bool(_, v) | Ek::List(v) | Ek::Tuple(v) => for x in v { calls(x, f) },
        Ek::Cmp(a, v) => { calls(a, f); for (_, b) in v { calls(b, f) } }
        Ek::Call(g, args) => { if let Ek::Name(n) = &g.k { f(*n) } else { calls(g, f) } for a in args { match a { Arg::Pos(e) | Arg::Star(e) | Arg::Kw(_, e) | Arg::DStar(e) => calls(e, f) } } }
        Ek::Slice(a, b, c) => for x in [a, b, c].into_iter().flatten() { calls(x, f) },
        Ek::Dict(v) => for (a, b) in v { if let Some(a) = a { calls(a, f) } calls(b, f) },
        Ek::IfExp(t) => { calls(&t.0, f); calls(&t.1, f); calls(&t.2, f) }
        Ek::Comp(c) => { for g in &c.gens { calls(&g.iter, f); for x in &g.ifs { calls(x, f) } } calls(&c.elt, f); if let Some(v) = &c.val { calls(v, f) } }
        _ => {}
    }
}
/// `Some(true)`: a function of `math` both engines share; `Some(false)`: a constant.
fn math_fn(n: &str) -> Option<bool> { match n { "sqrt" | "sin" | "cos" | "tan" | "exp" | "log" | "floor" | "ceil" | "gcd" | "fabs" => Some(true), "pi" | "e" => Some(false), _ => None } }
fn is_builtin(n: &str) -> bool {
    matches!(n, "print" | "len" | "range" | "int" | "float" | "str" | "bool" | "abs" | "min" | "max" | "sum" | "sorted" | "list" | "dict" | "tuple" | "enumerate" | "zip" | "reversed" | "round" | "divmod" | "any" | "all" | "ord" | "chr" | "repr" | "set" | "input" | "open" | "map" | "filter" | "pow" | "math"
        | "isinstance" | "type" | "id" | "hash" | "iter" | "next" | "object" | "super" | "bytes" | "tool_call" | "eval" | "exec" | "globals" | "locals" | "vars" | "dir" | "hex" | "oct" | "bin" | "format" | "getattr" | "setattr" | "hasattr" | "callable" | "slice" | "frozenset" | "complex" | "bytearray" | "__name__")
}
