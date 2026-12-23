//! Copies of a whole Python state: every object that can change is copied once, so two states
//! never see each other's changes. Text, numbers and code are shared.
use crate::sym::Sym;
use crate::val::*;
use crate::vm::{Module, State};
use ptl_rt::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Default)]
struct Copy_ {
    /// Old address, new object.
    memo: HashMap<usize, Val>,
    /// The storage of arrays, which views share: old address, new storage.
    bufs: HashMap<usize, Rc<RefCell<crate::nd::Data>>>,
    /// Storage of object arrays that still waits for its elements.
    cells: Vec<(Rc<RefCell<crate::nd::Data>>, Rc<RefCell<crate::nd::Data>>)>,
    /// Code objects: the old table of a unit, the new one. (Machine code belongs to one state, and
    /// a code object knows its machine code.)
    sets: HashMap<usize, CodeSet>,
    /// Objects whose contents still wait to be copied (so cycles and long chains are safe).
    todo: Vec<(Val, Val)>,
    too_deep: bool,
}
fn at<T: ?Sized>(r: &Rc<T>) -> usize { Rc::as_ptr(r) as *const () as usize }

impl Copy_ {
    fn vs(&mut self, v: &[Val]) -> Vec<Val> { v.iter().map(|x| self.v(x)).collect() }
    fn kw(&mut self, v: &[(Sym, Val)]) -> Vec<(Sym, Val)> { v.iter().map(|x| (x.0, self.v(&x.1))).collect() }
    fn dict(&mut self, d: &Rc<DictObj>) -> Rc<DictObj> { match self.v(&Val::Dict(d.clone())) { Val::Dict(d) => d, _ => DictObj::new(Table::default()) } }
    fn list(&mut self, d: &Rc<ListObj>) -> Rc<ListObj> { match self.v(&Val::List(d.clone())) { Val::List(d) => d, _ => ListObj::new(vec![]) } }
    fn tuple(&mut self, d: &Rc<TupObj>) -> Rc<TupObj> { match self.v(&Val::Tuple(d.clone())) { Val::Tuple(d) => d, _ => Rc::new(TupObj { v: vec![] }) } }
    fn set(&mut self, d: &Rc<SetObj>) -> Rc<SetObj> { match self.v(&Val::Set(d.clone())) { Val::Set(d) => d, _ => SetObj::new(SetTable::default(), false) } }
    fn other(&mut self, d: &Rc<OtherObj>) -> Rc<OtherObj> { match self.v(&Val::Other(d.clone())) { Val::Other(d) => d, _ => OtherObj::new(Other::Stream(9)) } }
    fn class(&mut self, d: &Rc<ClassObj>) -> Rc<ClassObj> { if d.builtin { return d.clone() } match self.v(&Val::Class(d.clone())) { Val::Class(d) => d, _ => d.clone() } }
    fn cell(&mut self, d: &Rc<CellObj>) -> Rc<CellObj> { match self.v(&Val::Cell(d.clone())) { Val::Cell(d) => d, _ => CellObj::new(Val::Unbound) } }
    fn buf(&mut self, b: &Rc<RefCell<crate::nd::Data>>) -> Rc<RefCell<crate::nd::Data>> {
        use crate::nd::Data;
        if let Some(n) = self.bufs.get(&at(b)) { return n.clone() }
        let new = match &*b.borrow() { Data::Obj(_) => Data::Obj(vec![]), d => d.clone() };
        let n = Rc::new(RefCell::new(new));
        if matches!(&*b.borrow(), Data::Obj(_)) { self.cells.push((b.clone(), n.clone())) }
        self.bufs.insert(at(b), n.clone());
        n
    }
    fn code(&mut self, c: &Rc<CodeRt>) -> Rc<CodeRt> {
        let set = self.sets.entry(at(&c.siblings)).or_insert_with(|| Rc::new(RefCell::new(vec![None; c.unit.codes.len()]))).clone();
        if let Some(Some(n)) = set.borrow().get(c.idx) { return n.clone() }
        let n = Rc::new(c.anew(set.clone()));
        if let Some(x) = set.borrow_mut().get_mut(c.idx) { *x = Some(n.clone()) }
        n
    }
    fn later(&mut self, a: usize, old: &Val, new: Val) -> Val { self.memo.insert(a, new.clone()); self.todo.push((old.clone(), new.clone())); new }

    fn v(&mut self, x: &Val) -> Val {
        let a = match x {
            Val::List(r) => at(r), Val::Tuple(r) => { if !r.iter().any(Val::nests) { return x.clone() } at(r) }
            Val::Dict(r) => at(r), Val::Set(r) => at(r), Val::Slice(r) => at(r), Val::Func(r) => at(r), Val::Bound(r) => at(r),
            Val::Class(r) => { if r.builtin { return x.clone() } at(r) }
            Val::Inst(r) => at(r), Val::Iter(r) => at(r), Val::Gen(r) => at(r), Val::Cell(r) => at(r), Val::Other(r) => at(r),
            _ => return x.clone(),
        };
        if let Some(n) = self.memo.get(&a) { return n.clone() }
        if self.too_deep || ptl_rt::stack::low(200 << 10) { self.too_deep = true; return Val::None }
        let new = match x {
            Val::List(_) => return self.later(a, x, Val::list(vec![])),
            Val::Dict(d) => {
                let n = if d.isdefault { DictObj::with_factory(Table::default(), None) } else { DictObj::new(Table::default()) };
                return self.later(a, x, Val::Dict(n));
            }
            Val::Set(s) => return self.later(a, x, Val::set(SetTable::default(), s.frozen)),
            Val::Cell(_) => return self.later(a, x, Val::Cell(CellObj::new(Val::Unbound))),
            Val::Iter(i) => return self.later(a, x, Val::Iter(Rc::new(IterObj { k: RefCell::new(It::Done), t: i.t, name: i.name }))),
            Val::Gen(g) => { let c = self.code(&g.code); return self.later(a, x, Val::Gen(g.shell(c))) }
            Val::Func(f) => {
                let closure = f.closure.iter().map(|c| self.cell(c)).collect();
                let mut n = FuncObj::new(self.code(&f.code), vec![], None, closure);
                if let Some(m) = Rc::get_mut(&mut n) { m.id = f.id }
                return self.later(a, x, Val::Func(n));
            }
            Val::Class(c) => {
                let (bases, mro) = (c.bases.iter().map(|b| self.class(b)).collect(), c.mro.iter().map(|b| self.class(b)).collect());
                let meta = c.meta.as_ref().map(|m| self.class(m));
                let n = Rc::new(ClassObj {
                    name: RefCell::new(c.name.borrow().clone()), sym: c.sym, native: c.native, builtin: false, bases, mro, dict: Default::default(), order: RefCell::new(c.order.borrow().clone()), meta,
                    flags: c.flags.clone(), subs: Default::default(), cache: Default::default(), cache_ver: Default::default(), id: c.id, slot: Default::default(), del: c.del.clone(), root: Default::default(), most: Default::default(),
                });
                n.track();
                for b in &n.bases { if !b.builtin { b.subs.borrow_mut().push(Rc::downgrade(&n)) } }
                return self.later(a, x, Val::Class(n));
            }
            Val::Inst(i) => {
                let class = self.class(&i.cls());
                let load = match &i.load { Load::None => Load::None, Load::Val(v) => Load::Val(self.v(v)), Load::Exc(_) => Load::Exc(RefCell::default()) };
                let mut n = InstObj::new(class, load);
                if let Some(m) = Rc::get_mut(&mut n) { m.id = i.id }
                n.fin.set(i.fin.get());
                return self.later(a, x, Val::Inst(n));
            }
            Val::Tuple(t) => Val::tuple(self.vs(t)),
            Val::Slice(s) => Val::Slice(Rc::new(SliceObj { a: self.v(&s.a), b: self.v(&s.b), c: self.v(&s.c) })),
            Val::Bound(b) => Val::Bound(Rc::new(BoundObj { f: self.v(&b.f), me: self.v(&b.me) })),
            Val::Other(o) => {
                let n = match &o.o {
                    // nothing in these can change
                    Other::Complex(..) | Other::Regex(..) | Other::Match(_) | Other::Stream(_) | Other::Source(..) | Other::AttrGetter(_) | Other::TypeVar(_) | Other::Dtype(_) => return x.clone(),
                    Other::Code(c) => Other::Code(self.code(c)),
                    Other::Property { get, set, del, .. } => Other::Property { get: self.v(get), set: self.v(set), del: self.v(del), doc: RefCell::new(Val::None) },
                    Other::Static(v) => Other::Static(self.v(v)),
                    Other::ClassM(v) => Other::ClassM(self.v(v)),
                    Other::Super { cls, me, ty } => Other::Super { cls: self.class(cls), me: self.v(me), ty: self.class(ty) },
                    Other::Deque(_, max) => Other::Deque(RefCell::default(), *max),
                    Other::ByteArray(b) => Other::ByteArray(b.clone()),
                    Other::Memory(m) => Other::Memory(crate::val::MemView { base: self.v(&m.base), ..m.clone() }),
                    Other::View(t, d) => Other::View(*t, self.dict(d)),
                    Other::StringIO(s) => Other::StringIO(s.clone()),
                    Other::BytesIO(s) => Other::BytesIO(s.clone()),
                    Other::File(f) => { let f = f.borrow(); Other::File(RefCell::new(FileObj { path: f.path.clone(), at: f.at.clone(), mode: f.mode.clone(), data: f.data.clone(), encoding: f.encoding.clone(), ..*f })) }
                    Other::Partial { f, args, kw, attrs } => Other::Partial { f: self.v(f), args: self.vs(args), kw: self.kw(kw), attrs: RefCell::new(attrs.borrow().as_ref().map(|d| self.dict(d))) },
                    Other::Lru { f, max, typed, map, hits, misses, attrs } => Other::Lru { f: self.v(f), max: *max, typed: *typed, map: self.dict(map), hits: hits.clone(), misses: misses.clone(), attrs: self.dict(attrs) },
                    Other::Hash { alg, data } => Other::Hash { alg: alg.clone(), data: data.clone() },
                    Other::Rng(m) => Other::Rng(m.clone()),
                    Other::Proxy(v) => Other::Proxy(self.v(v)),
                    Other::Alias { origin, args } => Other::Alias { origin: self.v(origin), args: self.vs(args) },
                    Other::Union(v) => Other::Union(self.vs(v)),
                    Other::Traceback(v, at) => Other::Traceback(self.v(v), *at),
                    Other::ItemGetter(v) => Other::ItemGetter(self.vs(v)),
                    Other::MethodCaller(n, a, k) => Other::MethodCaller(*n, self.vs(a), self.kw(k)),
                    Other::WeakRef(w) => match w.upgrade() { Some(i) => match self.v(&Val::Inst(i)) { Val::Inst(i) => Other::WeakRef(Rc::downgrade(&i)), _ => Other::WeakRef(Default::default()) }, None => Other::WeakRef(Default::default()) },
                    Other::ANext(v, c) => Other::ANext(self.v(v), c.clone()),
                    Other::Nd(n) => Other::Nd(crate::nd::Nd { buf: self.buf(&n.buf), ..n.clone() }),
                };
                let mut n = OtherObj::new(n);
                if let Some(m) = Rc::get_mut(&mut n) { m.id = o.id }
                if matches!(&o.o, Other::Nd(a) if a.dt == crate::nd::Dt::Obj) { n.note(&Val::tuple(vec![])) }
                if matches!(o.o, Other::Deque(..) | Other::Property { .. }) { return self.later(a, x, Val::Other(n)) }
                Val::Other(n)
            }
            _ => return x.clone(),
        };
        self.memo.insert(a, new.clone());
        new
    }

    /// Copy the contents of objects until nothing waits.
    fn fill(&mut self) {
        loop {
            while let Some((old, new)) = self.cells.pop() {
                if let crate::nd::Data::Obj(o) = &*old.borrow() { let v = self.vs(o); *new.borrow_mut() = crate::nd::Data::Obj(v) }
            }
            let Some((old, new)) = self.todo.pop() else { break };
            match (&old, &new) {
                (Val::List(o), Val::List(n)) => { let v = self.vs(&o.v.borrow()); if let Some(x) = v.iter().find(|x| x.nests()) { n.note(x) } *n.v.borrow_mut() = v }
                (Val::Dict(o), Val::Dict(n)) => {
                    let mut t = o.d.borrow().clone();
                    for e in &mut t.e { if e.k.nests() { e.k = self.v(&e.k); n.note(&e.k) } if e.v.nests() { e.v = self.v(&e.v); n.note(&e.v) } }
                    *n.d.borrow_mut() = t;
                    let f = o.factory.borrow().as_ref().map(|f| self.v(f));
                    *n.factory.borrow_mut() = f;
                }
                (Val::Set(o), Val::Set(n)) => {
                    let mut t = o.t.borrow().clone();
                    for e in &mut t.t { if e.1.nests() { e.1 = self.v(&e.1); n.note(&e.1) } }
                    *n.t.borrow_mut() = t
                }
                (Val::Cell(o), Val::Cell(n)) => { let v = self.v(&o.v.borrow()); n.set(v) }
                (Val::Func(o), Val::Func(n)) => {
                    *n.defaults.borrow_mut() = self.vs(&o.defaults.borrow());
                    let k = o.kwdefaults.borrow().as_ref().map(|d| self.dict(d));
                    *n.kwdefaults.borrow_mut() = k;
                    let k = o.attrs.borrow().as_ref().map(|d| self.dict(d));
                    if k.is_some() { let _ = n.dict(); *n.attrs.borrow_mut() = k }
                    let a = self.v(&o.ann.borrow());
                    *n.ann.borrow_mut() = a;
                }
                (Val::Class(o), Val::Class(n)) => { let d: HashMap<Sym, Val, SymHash> = o.dict.borrow().iter().map(|(k, v)| (*k, self.v(v))).collect(); *n.dict.borrow_mut() = d }
                (Val::Inst(o), Val::Inst(n)) => {
                    let a = match &*o.attrs.borrow() { Attrs::Vec(v) => Attrs::Vec(self.kw(v)), Attrs::Dict(d) => Attrs::Dict(self.dict(d)) };
                    match &a { Attrs::Vec(v) => for x in v { n.note(&x.1) }, Attrs::Dict(d) => n.note(&Val::Dict(d.clone())) }
                    *n.attrs.borrow_mut() = a;
                    if let (Load::Exc(o), Load::Exc(m)) = (&o.load, &n.load) {
                        let o = o.borrow();
                        let e = ExcData { args: self.vs(&o.args), cause: o.cause.as_ref().map(|v| self.v(v)), context: o.context.as_ref().map(|v| self.v(v)), suppress: o.suppress, tb: o.tb.clone() };
                        for x in e.args.iter().chain(&e.cause).chain(&e.context) { n.note(x) }
                        *m.borrow_mut() = e;
                    }
                }
                (Val::Gen(o), Val::Gen(n)) => { let f = o.frame.borrow().as_ref().map(|f| Box::new(self.frame(f))); *n.frame.borrow_mut() = f }
                (Val::Iter(o), Val::Iter(n)) => { let k = self.it(&o.k.borrow()); *n.k.borrow_mut() = k }
                (Val::Other(o), Val::Other(n)) => match (&o.o, &n.o) {
                    (Other::Deque(a, _), Other::Deque(b, _)) => { let v: std::collections::VecDeque<Val> = a.borrow().iter().map(|x| self.v(x)).collect(); for x in &v { n.note(x) } *b.borrow_mut() = v }
                    (Other::Property { doc: a, .. }, Other::Property { doc: b, .. }) => { let v = self.v(&a.borrow()); *b.borrow_mut() = v }
                    _ => {}
                },
                _ => {}
            }
        }
    }
    fn frame(&mut self, f: &Frame) -> Frame {
        Frame {
            code: self.code(&f.code), regs: self.vs(&f.regs), pc: f.pc, excs: self.vs(&f.excs), ret: match &f.ret { Ret::Init(r, v) => Ret::Init(*r, self.v(v)), r => r.clone() },
            gen: f.gen.as_ref().and_then(|g| match self.v(&Val::Gen(g.clone())) { Val::Gen(g) => Some(g), _ => None }), ns: f.ns.as_ref().map(|d| self.dict(d)), sent: self.v(&f.sent), throw: f.throw.as_ref().map(|v| self.v(v)),
        }
    }
    fn it(&mut self, k: &It) -> It {
        match k {
            It::Done => It::Done,
            It::List(l, i) => It::List(self.list(l), *i),
            It::ListRev(l, i) => It::ListRev(self.list(l), *i),
            It::Tuple(t, i) => It::Tuple(self.tuple(t), *i),
            It::Str(s, i) => It::Str(s.clone(), *i),
            It::Bytes(b, i) => It::Bytes(b.clone(), *i),
            It::ByteArray(o, i) => It::ByteArray(self.other(o), *i),
            It::Range(a, b, c) => It::Range(*a, *b, *c),
            It::Dict(d, i, t, n, k) => It::Dict(self.dict(d), *i, *t, *n, *k),
            It::DictRev(d, i, t, n) => It::DictRev(self.dict(d), *i, *t, *n),
            It::Set(s, i, n) => It::Set(self.set(s), *i, *n),
            It::Deque(o, i, n) => It::Deque(self.other(o), *i, *n),
            It::DequeRev(o, i, n) => It::DequeRev(self.other(o), *i, *n),
            It::Enumerate(v, i) => It::Enumerate(self.v(v), *i),
            It::EnumBig(v, i) => It::EnumBig(self.v(v), i.clone()),
            It::Zip(v, s) => It::Zip(self.vs(v), *s),
            It::Map(f, v) => It::Map(self.v(f), self.vs(v)),
            It::Filter(a, b) => It::Filter(self.v(a), self.v(b)),
            It::Call(a, b) => It::Call(self.v(a), self.v(b)),
            It::Index(v, i) => It::Index(self.v(v), *i),
            It::IndexRev(v, i) => It::IndexRev(self.v(v), *i),
            It::Vals(v) => It::Vals(self.vs(v.as_slice()).into_iter()),
            It::Finditer(r, t, a, b, c) => It::Finditer(r.clone(), t.clone(), *a, *b, *c),
            It::Lines(o) => It::Lines(self.other(o)),
            It::Count(a, b) => It::Count(self.v(a), self.v(b)),
            It::Cycle(a, v, i) => It::Cycle(self.v(a), self.vs(v), *i),
            It::Repeat(a, n) => It::Repeat(self.v(a), *n),
            It::Chain(a, b) => It::Chain(self.v(a), b.as_ref().map(|b| self.v(b))),
            It::ISlice(v, a, b, c, d) => It::ISlice(self.v(v), *a, *b, *c, *d),
            It::TakeWhile(a, b, c) => It::TakeWhile(self.v(a), self.v(b), *c),
            It::DropWhile(a, b, c) => It::DropWhile(self.v(a), self.v(b), *c),
            It::Accumulate(a, b, c) => It::Accumulate(self.v(a), self.v(b), self.v(c)),
            It::Pairwise(a, b) => It::Pairwise(self.v(a), self.v(b)),
            It::StarMap(a, b) => It::StarMap(self.v(a), self.v(b)),
            It::FilterFalse(a, b) => It::FilterFalse(self.v(a), self.v(b)),
            It::Compress(a, b) => It::Compress(self.v(a), self.v(b)),
            It::ZipLongest(v, f) => It::ZipLongest(self.vs(v), self.v(f)),
            It::Product(p, i, s) => It::Product(p.iter().map(|t| self.tuple(t)).collect(), i.clone(), *s),
            It::Perms(p, a, b, n, s) => It::Perms(self.tuple(p), a.clone(), b.clone(), *n, *s),
            It::Combs(p, i, s, r) => It::Combs(self.tuple(p), i.clone(), *s, *r),
            It::Tee(t, i) => {
                // the branches of one `tee` share their buffer: a one-element list stands for it
                let a = at(t);
                let key = a ^ 1;
                if let Some(Val::Iter(x)) = self.memo.get(&key) { if let It::Tee(n, _) = &*x.k.borrow() { return It::Tee(n.clone(), *i) } }
                let buf = t.buf.borrow().iter().map(|x| self.v(x)).collect();
                let n = Rc::new(TeeObj { it: self.v(&t.it), buf: RefCell::new(buf), base: t.base.clone() });
                self.memo.insert(key, Val::iter(It::Tee(n.clone(), 0)));
                It::Tee(n, *i)
            }
        }
    }
}

/// A copy of `st` that shares nothing that can change. `None` when values are nested too
/// deeply to walk.
pub fn copy(st: &State) -> Option<State> {
    let mut n = State::new(st.names.clone());
    let owner = set_owner(n.id);
    let ids = swap_ids(st.ids);
    let mut c = Copy_::default();
    n.mods = st.mods.iter().map(|m| Module { name: m.name.clone(), names: m.names.clone(), map: m.map.clone(), g: c.vs(&m.g), b: c.vs(&m.b), native: m.native, dict: m.dict.as_ref().map(|d| c.dict(d)) }).collect();
    c.fill();
    for d in n.mods.iter().filter_map(|m| m.dict.as_ref()) { d.names.set(true) }
    n.files = st.files.iter().map(|f| c.other(f)).collect();
    c.fill();
    n.name_vals = st.name_vals.clone();
    n.modmap = st.modmap.clone();
    n.limit = st.limit;
    n.class_ver = st.class_ver;
    n.facts = st.facts;
    n.chars = st.chars.clone();
    n.sys_mod = st.sys_mod;
    n.dirs = st.dirs.clone();
    n.regexes = st.regexes.clone();
    n.ids = st.ids;
    n.stdin_done = st.stdin_done;
    n.argv = st.argv.clone();
    n.cwd = st.cwd.clone();
    n.turn = st.turn;
    n.sources = st.sources.clone();
    n.seed = st.seed;
    n.max_digits = st.max_digits;
    n.sys_modules = st.sys_modules.as_ref().map(|d| c.dict(d));
    n.urandom = st.urandom;
    n.fin = st.fin;
    n.asks = st.asks;
    n.prof = st.prof.clone();
    n.extra_ids = st.extra_ids.iter().filter_map(|(a, id)| match c.memo.get(a) { Some(v) => address(v).map(|a| (a, *id)), None => Some((*a, *id)) }).collect();
    n.bound = c.sets.into_values().collect();
    swap_ids(ids);
    set_owner(owner);
    (!c.too_deep).then_some(n)
}
fn address(v: &Val) -> Option<usize> {
    Some(match v { Val::List(r) => at(r), Val::Tuple(r) => at(r), Val::Dict(r) => at(r), Val::Set(r) => at(r), Val::Slice(r) => at(r), Val::Func(r) => at(r), Val::Bound(r) => at(r), Val::Class(r) => at(r), Val::Inst(r) => at(r), Val::Iter(r) => at(r), Val::Gen(r) => at(r), Val::Cell(r) => at(r), Val::Other(r) => at(r), _ => return None })
}

/// A value for the host without running any program code: plain data as it is, an object as a
/// dict of its attributes. `None` when it is nested too deeply or contains itself.
pub fn plain(v: &Val, depth: usize) -> Option<Value> {
    if depth > 60 { return None }
    let many = |xs: &[Val]| xs.iter().map(|x| plain(x, depth + 1)).collect::<Option<Vec<_>>>();
    Some(match v.base() {
        Val::None => Value::None, Val::Bool(b) => Value::Bool(b.get()), Val::Int(n) => Value::Int(*n), Val::Float(f) => Value::Float(f.get()), Val::Str(t) => Value::str(&t.s),
        Val::Big(b) => Value::str(&b.to_string()),
        Val::List(l) => Value::List(ptl_rt::list::List::from_vec(many(&l.v.borrow())?)),
        Val::Tuple(t) => Value::Tuple(ptl_rt::list::Tuple::new(many(t)?)),
        Val::Set(s) => { let xs: Vec<Val> = s.t.borrow().iter().map(|e| e.1.clone()).collect(); Value::Set(ptl_rt::set::Set::from_values(many(&xs)?).ok()?) }
        Val::Dict(d) => Value::Dict(ptl_rt::dict::Dict::from_pairs(d.d.borrow().iter().map(|e| Some((plain(&e.k, depth + 1)?, plain(&e.v, depth + 1)?))).collect::<Option<Vec<_>>>()?).ok()?),
        _ => return None,
    })
}
