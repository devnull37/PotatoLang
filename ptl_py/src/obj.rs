//! Classes, attributes, instances: lookup, descriptors, construction.
use crate::sym::{known, s, Sym};
use crate::val::*;
use crate::vm::*;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Builtin classes: (name, layout, base).
const CLASSES: &[(Sym, Bt, Sym)] = &[
    (s::object, Bt::Object, 0), (s::type_, Bt::Type, s::object), (s::NoneType, Bt::None, s::object), (s::int, Bt::Int, s::object), (s::bool_, Bt::Bool, s::int),
    (s::float, Bt::Float, s::object), (s::str_, Bt::Str, s::object), (s::bytes, Bt::Bytes, s::object), (s::bytearray, Bt::ByteArray, s::object), (s::memoryview, Bt::MemoryView, s::object),
    (s::list, Bt::List, s::object), (s::tuple, Bt::Tuple, s::object), (s::dict, Bt::Dict, s::object), (s::set, Bt::Set, s::object), (s::frozenset, Bt::FrozenSet, s::object),
    (s::range, Bt::Range, s::object), (s::slice, Bt::Slice, s::object), (s::function, Bt::Function, s::object), (s::builtin_function_or_method, Bt::Native, s::object),
    (s::method_descriptor, Bt::NativeMethod, s::object), (s::method, Bt::Method, s::object), (s::module, Bt::Module, s::object), (s::generator, Bt::Generator, s::object),
    (s::coroutine, Bt::Coroutine, s::object), (s::async_generator, Bt::AsyncGen, s::object), (s::cell, Bt::Cell, s::object), (s::property, Bt::Property, s::object),
    (s::staticmethod, Bt::StaticMethod, s::object), (s::classmethod, Bt::ClassMethod, s::object), (s::super_, Bt::Super, s::object), (s::deque, Bt::Deque, s::object),
    (s::defaultdict, Bt::DefaultDict, s::dict), (s::dict_keys, Bt::Keys, s::object), (s::dict_values, Bt::Values, s::object), (s::dict_items, Bt::Items, s::object),
    (s::mappingproxy, Bt::MapProxy, s::object), (s::GenericAlias, Bt::Alias, s::object), (s::UnionType, Bt::Union, s::object), (s::code_, Bt::Code, s::object),
    (s::traceback, Bt::Traceback, s::object), (s::list_iterator, Bt::Iter, s::object), (s::enumerate, Bt::Enumerate, s::object), (s::zip, Bt::Zip, s::object),
    (s::map, Bt::Map, s::object), (s::filter, Bt::Filter, s::object), (s::reversed, Bt::Reversed, s::object), (s::ellipsis, Bt::Ellipsis, s::object),
    (s::partial, Bt::Partial, s::object), (s::complex, Bt::Complex, s::object),
];
/// Exceptions: (name, base).
const EXCS: &[(Sym, Sym)] = &[
    (s::BaseException, s::object), (s::Exception, s::BaseException), (s::ArithmeticError, s::Exception), (s::AssertionError, s::Exception), (s::AttributeError, s::Exception),
    (s::BufferError, s::Exception), (s::EOFError, s::Exception), (s::OSError, s::Exception), (s::FileExistsError, s::OSError), (s::FileNotFoundError, s::OSError),
    (s::FloatingPointError, s::ArithmeticError), (s::GeneratorExit, s::BaseException), (s::ImportError, s::Exception), (s::SyntaxError, s::Exception),
    (s::IndentationError, s::SyntaxError), (s::LookupError, s::Exception), (s::IndexError, s::LookupError), (s::InterruptedError, s::OSError), (s::IsADirectoryError, s::OSError),
    (s::KeyError, s::LookupError), (s::KeyboardInterrupt, s::BaseException), (s::MemoryError, s::Exception), (s::ModuleNotFoundError, s::ImportError), (s::NameError, s::Exception),
    (s::NotADirectoryError, s::OSError), (s::RuntimeError, s::Exception), (s::NotImplementedError, s::RuntimeError), (s::OverflowError, s::ArithmeticError),
    (s::PermissionError, s::OSError), (s::ConnectionError, s::OSError), (s::BrokenPipeError, s::ConnectionError), (s::ConnectionRefusedError, s::ConnectionError),
    (s::ConnectionResetError, s::ConnectionError), (s::ConnectionAbortedError, s::ConnectionError), (s::BlockingIOError, s::OSError), (s::ChildProcessError, s::OSError),
    (s::ProcessLookupError, s::OSError), (s::RecursionError, s::RuntimeError), (s::ReferenceError, s::Exception), (s::StopAsyncIteration, s::Exception), (s::StopIteration, s::Exception),
    (s::SystemError, s::Exception), (s::SystemExit, s::BaseException), (s::TabError, s::IndentationError), (s::TimeoutError, s::OSError), (s::TypeError, s::Exception),
    (s::UnboundLocalError, s::NameError), (s::ValueError, s::Exception), (s::UnicodeError, s::ValueError), (s::UnicodeDecodeError, s::UnicodeError), (s::UnicodeEncodeError, s::UnicodeError),
    (s::UnicodeTranslateError, s::UnicodeError), (s::ZeroDivisionError, s::ArithmeticError), (s::Warning, s::Exception), (s::UserWarning, s::Warning), (s::DeprecationWarning, s::Warning),
    (s::PendingDeprecationWarning, s::Warning), (s::RuntimeWarning, s::Warning), (s::SyntaxWarning, s::Warning), (s::FutureWarning, s::Warning), (s::ImportWarning, s::Warning),
    (s::UnicodeWarning, s::Warning), (s::BytesWarning, s::Warning), (s::ResourceWarning, s::Warning), (s::EncodingWarning, s::Warning), (s::BaseExceptionGroup, s::BaseException),
    (s::ExceptionGroup, s::BaseExceptionGroup), (s::JSONDecodeError, s::ValueError),
];
/// The `OSError` subclass for a Linux error number.
fn errno_class(no: i64) -> Option<Sym> {
    Some(match no {
        11 | 114 | 115 => s::BlockingIOError, 10 => s::ChildProcessError, 32 | 108 => s::BrokenPipeError, 103 => s::ConnectionAbortedError, 111 => s::ConnectionRefusedError,
        104 => s::ConnectionResetError, 17 => s::FileExistsError, 2 => s::FileNotFoundError, 4 => s::InterruptedError, 21 => s::IsADirectoryError, 20 => s::NotADirectoryError,
        1 | 13 => s::PermissionError, 3 => s::ProcessLookupError, 110 => s::TimeoutError, _ => return None,
    })
}
/// Types only native modules make (not builtin names).
const EXTRA: &[(&str, Bt)] = &[
    ("NotImplementedType", Bt::NotImpl), ("re.Pattern", Bt::Pattern), ("re.Match", Bt::Match), ("_io.StringIO", Bt::StringIO), ("_io.BytesIO", Bt::BytesIO), ("_io.TextIOWrapper", Bt::File),
    ("functools._lru_cache_wrapper", Bt::Lru), ("_hashlib.HASH", Bt::Hash), ("_random.Random", Bt::Rng), ("_io.TextIOWrapper", Bt::Stream), ("weakref.ReferenceType", Bt::WeakRef),
    ("numpy.ndarray", Bt::Nd), ("numpy.dtype", Bt::Dtype), ("operator.itemgetter", Bt::ItemGetter), ("operator.attrgetter", Bt::AttrGetter), ("async_generator_asend", Bt::Awaitable),
    ("typing.TypeVar", Bt::Handle),
];

pub fn is_builtin_class(n: Sym) -> bool { (n >= s::BaseException && n <= s::BaseExceptionGroup) || CLASSES.iter().any(|c| c.0 == n) }

thread_local! { static BUILTIN: RefCell<HashMap<Sym, Rc<ClassObj>, SymHash>> = RefCell::new(HashMap::default()); static NATIVE: RefCell<Vec<Option<Rc<ClassObj>>>> = const { RefCell::new(Vec::new()) }; }

fn make_builtin(n: Sym, name: &str, native: Bt, base: Option<Rc<ClassObj>>) -> Rc<ClassObj> {
    let mut mro = vec![];
    if let Some(b) = &base { mro.push(b.clone()); mro.extend(b.mro.iter().cloned()) }
    let mut bases: Vec<Rc<ClassObj>> = base.into_iter().collect();
    // the one builtin with two bases
    if n == s::ExceptionGroup { let e = builtin_class(s::Exception); mro.insert(1.min(mro.len()), e.clone()); bases.push(e) }
    Rc::new(ClassObj {
        name: RefCell::new(Rc::new(PStr::new(name.to_string()))), sym: n, native, builtin: true, bases, mro, dict: Default::default(), order: Default::default(), meta: None,
        flags: Cell::default(), subs: Default::default(), cache: Default::default(), cache_ver: Cell::new(0), id: 0x100 + n, slot: Cell::new(0), del: Cell::new(false), root: Cell::new(0), most: Cell::new(0),
    })
}
/// The class object of a builtin type or exception (one per thread, never changed by programs).
pub fn builtin_class(n: Sym) -> Rc<ClassObj> {
    let n = match n { s::IOError | s::EnvironmentError => s::OSError, n => n };
    if let Some(c) = BUILTIN.with(|b| b.borrow().get(&n).cloned()) { return c }
    let (native, base) = match EXCS.iter().find(|e| e.0 == n) {
        Some(e) => (if n == s::object { Bt::Object } else { Bt::Exc }, e.1),
        None => CLASSES.iter().find(|c| c.0 == n).map_or((Bt::Object, 0), |c| (c.1, c.2)),
    };
    let base = if base == 0 && n == s::object || n == s::object { None } else { Some(builtin_class(if base == 0 { s::object } else { base })) };
    ptl_rt::sandbox::outside(|| {
        let c = make_builtin(n, match n { s::UnionType => "types.UnionType", s::GenericAlias => "types.GenericAlias", s::deque => "collections.deque", s::defaultdict => "collections.defaultdict", s::partial => "functools.partial", n => crate::sym::static_name(n) }, native, base);
        BUILTIN.with(|b| b.borrow_mut().insert(n, c.clone()));
        c
    })
}
/// This thread's built-in classes (see `val::swap_local`).
pub type Builtins = (HashMap<Sym, Rc<ClassObj>, SymHash>, Vec<Option<Rc<ClassObj>>>);
pub fn swap_builtins(b: Builtins) -> Builtins { (BUILTIN.with(|x| x.replace(b.0)), NATIVE.with(|x| x.replace(b.1))) }
/// The class of a native layout.
pub fn bt_class(t: Bt) -> Rc<ClassObj> {
    if let Some(Some(c)) = NATIVE.with(|v| v.borrow().get(t as usize).cloned()) { return c }
    let c = match CLASSES.iter().find(|c| c.1 == t) {
        Some(c) => builtin_class(c.0),
        None => {
            let base = builtin_class(s::object);
            let name = EXTRA.iter().find(|e| e.1 == t).map_or("object", |e| e.0);
            ptl_rt::sandbox::outside(|| make_builtin(100_000 + t as u32, name, t, Some(base)))
        }
    };
    ptl_rt::sandbox::outside(|| NATIVE.with(|v| { let mut v = v.borrow_mut(); if v.len() <= t as usize { v.resize(t as usize + 1, None) } v[t as usize] = Some(c.clone()) }));
    c
}
/// Iterator types with a name of their own (`list_iterator` is the class of `Bt::Iter`).
const ITERS: &[&str] = &["tuple_iterator", "str_ascii_iterator", "str_iterator", "bytes_iterator", "bytearray_iterator", "range_iterator", "set_iterator", "dict_keyiterator", "dict_valueiterator", "dict_itemiterator",
    "dict_reversekeyiterator", "dict_reversevalueiterator", "dict_reverseitemiterator", "list_reverseiterator", "_deque_iterator", "_deque_reverse_iterator", "callable_iterator",
    "count", "cycle", "repeat", "chain", "islice", "takewhile", "dropwhile", "accumulate", "pairwise", "starmap", "filterfalse", "compress", "zip_longest", "product", "permutations", "combinations", "combinations_with_replacement", "_tee"];
fn iter_class(name: &str) -> Rc<ClassObj> {
    let Some(i) = ITERS.iter().position(|n| *n == name) else { return bt_class(Bt::Iter) };
    let at = 512 + i;
    if let Some(Some(c)) = NATIVE.with(|v| v.borrow().get(at).cloned()) { return c }
    let base = builtin_class(s::object);
    ptl_rt::sandbox::outside(|| {
        let c = make_builtin(200_000 + i as u32, ITERS[i], Bt::Iter, Some(base));
        NATIVE.with(|v| { let mut v = v.borrow_mut(); if v.len() <= at { v.resize(at + 1, None) } v[at] = Some(c.clone()) });
        c
    })
}
pub fn bt_name(t: Bt) -> String { short(&bt_class(t).name.borrow().s).to_string() }
fn short(n: &str) -> &str { n.rsplit('.').next().unwrap_or(n) }

/// The native layout of a value.
pub fn bt(v: &Val) -> Bt {
    match v {
        Val::Unbound | Val::None => Bt::None, Val::NotImpl => Bt::NotImpl, Val::Ellipsis => Bt::Ellipsis, Val::Bool(_) => Bt::Bool, Val::Int(_) | Val::Big(_) => Bt::Int, Val::Float(_) => Bt::Float,
        Val::NFunc(_) => Bt::Native, Val::NMethod(..) => Bt::NativeMethod, Val::Module(_) => Bt::Module, Val::Str(_) => Bt::Str, Val::Bytes(_) => Bt::Bytes, Val::List(_) => Bt::List,
        Val::Tuple(_) => Bt::Tuple, Val::Dict(d) => if d.isdefault { Bt::DefaultDict } else { Bt::Dict }, Val::Set(x) => if x.frozen { Bt::FrozenSet } else { Bt::Set }, Val::Range(_) => Bt::Range, Val::Slice(_) => Bt::Slice,
        Val::Func(_) => Bt::Function, Val::Bound(b) => if matches!(b.f, Val::NMethod(..) | Val::NFunc(_)) { Bt::Native } else { Bt::Method }, Val::Class(_) => Bt::Type, Val::Inst(i) => i.class.borrow().native,
        Val::Iter(i) => i.t, Val::Gen(g) => g.kind, Val::Cell(_) => Bt::Cell,
        Val::Other(o) => match &o.o {
            Other::Property { .. } => Bt::Property, Other::Static(_) => Bt::StaticMethod, Other::ClassM(_) => Bt::ClassMethod, Other::Super { .. } => Bt::Super, Other::Complex(..) => Bt::Complex, Other::Deque(..) => Bt::Deque,
            Other::ByteArray(_) => Bt::ByteArray, Other::Memory(_) => Bt::MemoryView, Other::Regex(..) => Bt::Pattern, Other::Match(_) => Bt::Match, Other::View(k, _) => *k, Other::StringIO(_) => Bt::StringIO, Other::BytesIO(_) => Bt::BytesIO,
            Other::File(_) => Bt::File, Other::Stream(_) => Bt::Stream, Other::Partial { .. } => Bt::Partial, Other::Lru { .. } => Bt::Lru, Other::Hash { .. } => Bt::Hash, Other::Rng(_) => Bt::Rng,
            Other::Proxy(_) => Bt::MapProxy, Other::Alias { .. } => Bt::Alias, Other::Union(_) => Bt::Union, Other::Code(_) | Other::Source(..) => Bt::Code, Other::Traceback(..) => Bt::Traceback, Other::ItemGetter(_) => Bt::ItemGetter,
            Other::AttrGetter(_) | Other::MethodCaller(..) => Bt::AttrGetter, Other::WeakRef(_) => Bt::WeakRef, Other::TypeVar(_) => Bt::Handle, Other::ANext(..) => Bt::Awaitable, Other::Nd(_) => Bt::Nd, Other::Dtype(_) => Bt::Dtype,
        },
    }
}

/// Methods that comparisons and hashes of the engine call.
const COMPARES: [Sym; 7] = [s::__eq__, s::__ne__, s::__lt__, s::__le__, s::__gt__, s::__ge__, s::__hash__];
/// The getter of a namedtuple field.
fn is_field(get: &Val) -> bool { matches!(get, Val::Other(g) if matches!(g.o, Other::ItemGetter(_))) }

impl Vm<'_> {
    /// Something has a finalizer from now on. (Machine code made before does not know that.)
    pub fn arm_fin(&mut self) { if !std::mem::replace(&mut self.st.fin, true) { self.st.facts += 1 } }
    pub fn class_of(&self, v: &Val) -> Rc<ClassObj> {
        match v { Val::Inst(i) => i.cls(), Val::Class(c) => c.meta.clone().unwrap_or_else(|| bt_class(Bt::Type)), Val::Iter(i) if i.t == Bt::Iter => iter_class(i.name), v => bt_class(bt(v)) }
    }
    pub fn type_name(&self, v: &Val) -> String {
        match v { Val::Iter(i) if i.t == Bt::Iter => i.name.into(), v => short(&self.class_of(v).name.borrow().s).to_string() }
    }
    pub fn class_name(&self, c: &Rc<ClassObj>) -> String { short(&c.name.borrow().s).to_string() }

    // ---------------------------------------------------------------------------- class lookups

    /// Find `n` on the class or its bases.
    pub fn class_get(&self, c: &Rc<ClassObj>, n: Sym) -> Option<Val> {
        if c.builtin && !c.is_exc() { return None }
        if c.cache_ver.get() == self.st.class_ver { if let Some(v) = c.cache.borrow().get(&n) { return v.clone() } } else { self.refresh(c) }
        let v = Self::class_find(c, n);
        c.cache.borrow_mut().insert(n, v.clone());
        v
    }
    fn class_find(c: &Rc<ClassObj>, n: Sym) -> Option<Val> {
        if let Some(v) = c.dict.borrow().get(&n) { return Some(v.clone()) }
        for m in &c.mro {
            if let Some(v) = m.dict.borrow().get(&n) { return Some(v.clone()) }
            if m.builtin && crate::types::defines(m.native, n) { return None }
        }
        None
    }
    /// Recompute what the class overrides after any class changed.
    pub fn refresh(&self, c: &Rc<ClassObj>) {
        if c.cache_ver.get() == self.st.class_ver { return }
        c.cache.borrow_mut().clear();
        c.cache_ver.set(self.st.class_ver);
        if c.builtin { return }
        let has = |n: Sym| Self::class_find(c, n);
        let mut f = ClassFlags {
            getattr: has(s::__getattr__).is_some(), getattribute: has(s::__getattribute__).is_some(), setattr: has(s::__setattr__).is_some(), delattr: has(s::__delattr__).is_some(),
            new: has(s::__new__).is_some(), init: has(s::__init__).is_some(), ..Default::default()
        };
        // the nearest class that defines __eq__ or __hash__ decides whether instances hash
        for k in std::iter::once(c).chain(&c.mro) {
            let d = k.dict.borrow();
            if let Some(h) = d.get(&s::__hash__) { f.hash = !h.is_none(); f.unhashable = h.is_none(); break }
            if d.contains_key(&s::__eq__) { f.unhashable = true; break }
            if k.builtin && crate::types::defines(k.native, s::__hash__) { break }
        }
        f.eq = has(s::__eq__).is_some();
        // (a `__dict__` among the slots makes it an ordinary object)
        let dict = |v: &Val| match v { Val::Str(t) => t.s == "__dict__", Val::Tuple(t) => t.iter().any(|x| x.as_str().is_some_and(|t| t.s == "__dict__")), Val::List(t) => t.v.borrow().iter().any(|x| x.as_str().is_some_and(|t| t.s == "__dict__")), _ => false };
        f.slots = std::iter::once(c).chain(&c.mro).all(|k| k.builtin || k.dict.borrow().get(&s::__slots__).is_some_and(|v| !dict(v)));
        for k in std::iter::once(c).chain(&c.mro) {
            for (n, v) in k.dict.borrow().iter() { if self.is_data_desc(v) { f.desc |= 1 << (n & 63) } }
        }
        if f.getattribute { f.desc = !0 }
        if let Some(a) = has(s::__abstractmethods__) { f.abstract_ = match a.base() { Val::Set(x) => x.t.borrow().used > 0, Val::Tuple(t) => !t.is_empty(), Val::List(t) => !t.v.borrow().is_empty(), _ => false } }
        c.flags.set(f);
    }
    fn is_data_desc(&self, v: &Val) -> bool {
        match v { Val::Other(o) => matches!(o.o, Other::Property { .. }), Val::Inst(i) => { let c = i.cls(); Self::class_find(&c, s::__set__).is_some() || Self::class_find(&c, s::__delete__).is_some() } _ => false }
    }
    pub fn flags(&self, c: &Rc<ClassObj>) -> ClassFlags { self.refresh(c); c.flags.get() }
    /// Whether the metaclass has its own `__call__`.
    pub fn meta_call(&self, c: &Rc<ClassObj>) -> bool { c.meta.as_ref().is_some_and(|m| self.class_get(m, s::__call__).is_some()) }

    /// Look up `n` after `after` in the MRO of `ty`.
    pub fn super_get(&self, ty: &Rc<ClassObj>, after: &Rc<ClassObj>, n: Sym) -> Option<Val> {
        let mut seen = Rc::ptr_eq(ty, after);
        for k in &ty.mro {
            if seen {
                if let Some(v) = k.dict.borrow().get(&n) { return Some(v.clone()) }
                if k.builtin && crate::types::defines(k.native, n) { return None }
            }
            if Rc::ptr_eq(k, after) { seen = true }
        }
        None
    }

    // -------------------------------------------------------------------------------- attributes

    pub fn own_attr(&self, i: &Rc<InstObj>, n: Sym) -> Option<Val> {
        match &*i.attrs.borrow() {
            Attrs::Vec(v) => v.iter().find(|x| x.0 == n).map(|x| x.1.clone()),
            Attrs::Dict(d) => d.d.borrow().get_str(self.nm(n)).cloned(),
        }
    }
    pub fn set_own(&mut self, i: &Rc<InstObj>, n: Sym, v: Val) {
        i.note(&v);
        let old;
        let grow = match &mut *i.attrs.borrow_mut() {
            Attrs::Vec(xs) => {
                if let Some(x) = xs.iter_mut().find(|x| x.0 == n) { old = std::mem::replace(&mut x.1, v); drop_later(old); return }
                xs.push((n, v));
                let s = i.shape.get();
                if s != 0 { i.shape.set(self.st.shapes.step(s, n)) }
                xs.len() > 24
            }
            Attrs::Dict(d) => { d.note(&v); d.d.borrow_mut().set_str(self.st.names.name(n), v); false }
        };
        if grow { self.inst_dict(i); }
    }
    pub fn del_own(&mut self, i: &Rc<InstObj>, n: Sym) -> bool {
        i.shape.set(0);
        let gone = match &mut *i.attrs.borrow_mut() {
            Attrs::Vec(xs) => xs.iter().position(|x| x.0 == n).map(|p| xs.remove(p).1),
            Attrs::Dict(d) => d.d.borrow_mut().del_str(self.st.names.name(n)),
        };
        gone.is_some()
    }
    /// The live `__dict__` of an instance.
    pub fn inst_dict(&mut self, i: &Rc<InstObj>) -> Rc<DictObj> {
        if let Attrs::Dict(d) = &*i.attrs.borrow() { return d.clone() }
        i.shape.set(0);
        let xs = match std::mem::take(&mut *i.attrs.borrow_mut()) { Attrs::Vec(v) => v, Attrs::Dict(d) => return d };
        let mut t = Table::default();
        for (n, v) in xs { let k = self.name_str(n); t.push(k.hash(), Val::Str(k), v) }
        let d = DictObj::new(t);
        i.note(&Val::Dict(d.clone()));
        *i.attrs.borrow_mut() = Attrs::Dict(d.clone());
        d
    }

    /// A class attribute seen through an instance (functions bind, descriptors run).
    pub fn bind_attr(&mut self, v: Val, me: &Val, c: &Rc<ClassObj>) -> R<Val> {
        match &v {
            Val::Func(_) | Val::NMethod(..) => Ok(Val::Bound(Rc::new(BoundObj { f: v, me: me.clone() }))),
            Val::Other(o) => match &o.o {
                Other::Property { get, .. } => {
                    // a namedtuple field: `property(itemgetter(i))` of a tuple
                    if let (Val::Other(g), Val::Inst(i)) = (get, me) { if let (Other::ItemGetter(k), Load::Val(Val::Tuple(t))) = (&g.o, &i.load) { if let [Val::Int(n)] = &k[..] { if let Some(x) = usize::try_from(*n).ok().and_then(|n| t.get(n)) { return Ok(x.clone()) } } } }
                    if get.is_none() { return self.err(s::AttributeError, "unreadable attribute") }
                    let g = get.clone();
                    self.nested(|vm| vm.call1(&g, me))
                }
                Other::Static(f) => Ok(f.clone()),
                Other::ClassM(f) => { let f = f.clone(); self.bind_attr(f, &Val::Class(c.clone()), c) }
                Other::Lru { .. } => Ok(Val::Bound(Rc::new(BoundObj { f: v, me: me.clone() }))),
                _ => Ok(v),
            },
            Val::Inst(d) => {
                let dc = d.cls();
                match self.class_get(&dc, s::__get__) { Some(g) => self.nested(|vm| vm.call(&g, &[v.clone(), me.clone(), Val::Class(c.clone())], NO_KW)), None => Ok(v) }
            }
            _ => Ok(v),
        }
    }
    /// A class attribute seen through the class.
    fn bind_class_attr(&mut self, v: Val, c: &Rc<ClassObj>) -> R<Val> {
        match &v {
            Val::Other(o) => match &o.o {
                Other::Static(f) => Ok(f.clone()),
                Other::ClassM(f) => { let f = f.clone(); self.bind_attr(f, &Val::Class(c.clone()), c) }
                _ => Ok(v),
            },
            Val::Inst(d) => {
                let dc = d.cls();
                match self.class_get(&dc, s::__get__) { Some(g) => self.nested(|vm| vm.call(&g, &[v.clone(), Val::None, Val::Class(c.clone())], NO_KW)), None => Ok(v) }
            }
            _ => Ok(v),
        }
    }

    pub fn no_attr<T>(&mut self, o: &Val, n: Sym) -> R<T> {
        let name = self.nm(n).to_string();
        let t = match o {
            Val::Class(c) => format!("type object '{}' has no attribute '{name}'", self.class_name(c)),
            Val::Module(m) => format!("module '{}' has no attribute '{name}'", self.st.mods[*m as usize].name),
            o => format!("'{}' object has no attribute '{name}'", self.type_name(o)),
        };
        let e = self.exc(s::AttributeError, vec![Val::string(t)]);
        if let Val::Inst(i) = &e { let k = Val::string(name); self.set_own(i, s::name, k); self.set_own(i, s::obj, o.clone()) }
        Err(Box::new(Er::Exc(e)))
    }

    /// `getattr` where a missing attribute is an answer: a plain instance makes no exception.
    pub fn getattr_opt(&mut self, o: &Val, n: Sym) -> R<Option<Val>> {
        if let Val::Inst(i) = o {
            let c = i.cls();
            let fl = self.flags(&c);
            let own = matches!(n, s::__class__ | s::__dict__ | s::__module__ | s::__doc__);
            if matches!(i.load, Load::None) && !fl.getattr && !fl.getattribute && !own && self.class_get(&c, n).is_none() && !crate::types::has_method(Bt::Object, n) {
                return Ok(self.own_attr(i, n));
            }
        }
        let r = self.getattr(o, n);
        self.catch(r, s::AttributeError)
    }
    pub fn getattr(&mut self, o: &Val, n: Sym) -> R<Val> {
        match o {
            Val::Inst(i) => {
                let c = i.cls();
                let fl = self.flags(&c);
                if fl.getattribute {
                    if let Some(g) = self.class_get(&c, s::__getattribute__) {
                        let k = self.name_val(n);
                        let r = self.nested(|vm| vm.call(&g, &[o.clone(), k], NO_KW));
                        return self.getattr_hook(r, &c, fl, o, n);
                    }
                }
                let r = self.inst_getattr(o, i, &c, fl, n);
                if r.is_ok() || !fl.getattr { return r }
                self.getattr_hook(r, &c, fl, o, n)
            }
            Val::Class(c) => {
                if let Some(m) = &c.meta { if self.flags(m).getattribute { if let Some(g) = self.class_get(m, s::__getattribute__) { let k = self.name_val(n); let r = self.nested(|vm| vm.call(&g, &[o.clone(), k], NO_KW)); let (m, fl) = (m.clone(), self.flags(m)); return self.getattr_hook(r, &m, fl, o, n) } } }
                let r = self.class_getattr(o, c, n);
                if let (Err(_), Some(m)) = (&r, &c.meta) { let (m, fl) = (m.clone(), self.flags(m)); if fl.getattr { return self.getattr_hook(r, &m, fl, o, n) } }
                r
            }
            Val::Module(m) => {
                if let Some(v) = self.st.mods[*m as usize].get(n) { return Ok(v.clone()) }
                match n {
                    s::__name__ => return Ok(Val::string(self.st.mods[*m as usize].name.clone())),
                    s::__dict__ => { self.force_lazy(*m as u32)?; return Ok(Val::Dict(self.globals_dict(*m as u32))) }
                    s::__doc__ => return Ok(Val::None),
                    s::__class__ => return Ok(Val::Class(bt_class(Bt::Module))),
                    s::__file__ => return Ok(Val::string(format!("{}.py", self.st.mods[*m as usize].name))),
                    _ => {}
                }
                if let Some(v) = crate::mods::lazy_attr(self, *m as u32, n)? { return Ok(v) }
                // a module's own `__getattr__(name)`
                let hook = if self.st.mods[*m as usize].native { None } else { self.st.mods[*m as usize].get(s::__getattr__).cloned() };
                if let Some(h) = hook { let k = Val::Str(self.name_str(n)); return self.nested(|vm| vm.call(&h, &[k], NO_KW)) }
                self.no_attr(o, n)
            }
            _ => self.native_getattr(o, n),
        }
    }
    fn getattr_hook(&mut self, r: R<Val>, c: &Rc<ClassObj>, fl: ClassFlags, o: &Val, n: Sym) -> R<Val> {
        match r {
            Err(e) if fl.getattr && self.is_exc(&e, s::AttributeError) => match self.class_get(c, s::__getattr__) {
                Some(g) => { let k = self.name_val(n); self.nested(|vm| vm.call(&g, &[o.clone(), k], NO_KW)) }
                None => Err(e),
            },
            r => r,
        }
    }
    /// `object.__getattribute__`.
    pub fn plain_getattr(&mut self, o: &Val, n: Sym) -> R<Val> {
        if let Val::Inst(i) = o { let c = i.cls(); let fl = self.flags(&c); return self.inst_getattr(o, i, &c, fl, n) }
        if let Val::Class(c) = o { return self.class_getattr(o, c, n) }
        self.getattr(o, n)
    }
    fn inst_getattr(&mut self, o: &Val, i: &Rc<InstObj>, c: &Rc<ClassObj>, fl: ClassFlags, n: Sym) -> R<Val> {
        // a class without a text of its own has none: `__doc__` is not inherited
        let t = if n == s::__doc__ && !c.builtin && !c.dict.borrow().contains_key(&n) { Some(Val::None) } else { self.class_get(c, n) };
        if fl.desc != 0 { if let Some(v) = &t { if self.is_data_desc(v) {
            // (without `__get__` the value of the instance comes first)
            if matches!(v, Val::Inst(i) if Self::class_find(&i.cls(), s::__get__).is_none()) { if let Some(v) = self.own_attr(i, n) { return Ok(v) } }
            let v = v.clone();
            return self.bind_attr(v, o, c);
        } } }
        if let Some(v) = self.own_attr(i, n) { return Ok(v) }
        if let Some(v) = t { return self.bind_attr(v, o, c) }
        if let Load::Exc(_) = &i.load { if let Some(v) = self.exc_getattr(o, i, n)? { return Ok(v) } }
        match n {
            s::__class__ => return Ok(Val::Class(c.clone())),
            s::__dict__ if !fl.slots => return Ok(Val::Dict(self.inst_dict(i))),
            s::__module__ => return Ok(Val::str("__main__")),
            s::__doc__ => return Ok(Val::None),
            _ => {}
        }
        if let Load::Val(v) = &i.load {
            if crate::types::has_method(bt(v), n) { return Ok(Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(bt(v), n)), me: o.clone() }))) }
            if let Val::Int(_) | Val::Float(_) | Val::Big(_) | Val::Other(_) | Val::Dict(_) = v { let v = v.clone(); let r = self.native_getattr(&v, n); if let Some(v) = self.catch(r, s::AttributeError)? { return Ok(v) } }
        }
        if crate::types::has_method(if matches!(i.load, Load::Exc(_)) { Bt::Exc } else { Bt::Object }, n) { return Ok(Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(Bt::Object, n)), me: o.clone() }))) }
        self.no_attr(o, n)
    }
    fn exc_getattr(&mut self, o: &Val, i: &Rc<InstObj>, n: Sym) -> R<Option<Val>> {
        let Load::Exc(d) = &i.load else { return Ok(None) };
        let c = i.cls();
        let is = |t: Sym| c.sym == t || c.mro.iter().any(|m| m.sym == t);
        let arg = |k: usize| d.borrow().args.get(k).cloned().unwrap_or(Val::None);
        Ok(Some(match n {
            s::args => Val::tuple(d.borrow().args.clone()),
            s::__cause__ => d.borrow().cause.clone().unwrap_or(Val::None),
            s::__context__ => d.borrow().context.clone().unwrap_or(Val::None),
            s::__suppress_context__ => Val::bool(d.borrow().suppress),
            s::__traceback__ => if d.borrow().tb.is_empty() { Val::None } else { Val::other(Other::Traceback(o.clone(), 0)) },
            s::value if is(s::StopIteration) => arg(0),
            s::code_ if is(s::SystemExit) => { let a = d.borrow().args.clone(); if a.len() > 1 { Val::tuple(a) } else { arg(0) } }
            s::encoding if is(s::UnicodeError) && d.borrow().args.len() == 5 => arg(0),
            s::object | s::start | s::end | s::reason if is(s::UnicodeError) && d.borrow().args.len() >= 4 => { let k = d.borrow().args.len() - 4; arg(k + match n { s::object => 0, s::start => 1, s::end => 2, _ => 3 }) }
            s::errno if is(s::OSError) => if d.borrow().args.len() >= 2 { arg(0) } else { Val::None },
            s::strerror if is(s::OSError) => if d.borrow().args.len() >= 2 { arg(1) } else { Val::None },
            s::filename | s::filename2 if is(s::OSError) => Val::None,
            s::name | s::path if is(s::ImportError) => Val::None,
            s::name if is(s::NameError) || is(s::AttributeError) => Val::None,
            s::obj if is(s::AttributeError) => Val::None,
            s::filename | s::lineno | s::offset | s::text if is(s::SyntaxError) => match arg(1) { Val::Tuple(t) => t.get(match n { s::filename => 0, s::lineno => 1, s::offset => 2, _ => 3 }).cloned().unwrap_or(Val::None), _ => Val::None },
            s::msg if is(s::ImportError) || is(s::SyntaxError) => arg(0),
            s::message if is(s::BaseExceptionGroup) => arg(0),
            s::exceptions if is(s::BaseExceptionGroup) => { let v = arg(1); let xs = self.collect(&v)?; Val::tuple(xs) }
            _ => return Ok(None),
        }))
    }
    fn class_getattr(&mut self, o: &Val, c: &Rc<ClassObj>, n: Sym) -> R<Val> {
        let meta = c.meta.clone();
        if n == s::__hash__ && !c.builtin && self.flags(c).unhashable { return Ok(Val::None) }
        if let Some(m) = &meta { if let Some(v) = self.class_get(m, n) { if self.is_data_desc(&v) { return self.bind_attr(v, o, m) } } }
        // (the name of a class is its own; a `__name__` in its body is for the instances)
        if let Some(v) = self.class_get(c, n).filter(|_| n != s::__name__) { if !(matches!(n, s::__annotations__ | s::__doc__) && !c.dict.borrow().contains_key(&n)) { return self.bind_class_attr(v, c) } }
        if let Some(m) = &meta { if let Some(v) = self.class_get(m, n) { return self.bind_attr(v, o, m) } }
        match n {
            s::__hash__ if matches!(c.native, Bt::List | Bt::Dict | Bt::DefaultDict | Bt::Set | Bt::ByteArray | Bt::Deque) || !c.builtin && self.flags(c).unhashable => return Ok(Val::None),
            s::__name__ => return Ok(Val::string(self.class_name(c))),
            s::__qualname__ => return Ok(Val::string(self.class_name(c))),
            s::__module__ => { let t = c.name.borrow().s.clone(); return Ok(Val::str(t.rsplit_once('.').map_or("builtins", |x| x.0))) }
            s::__class__ => return Ok(Val::Class(self.class_of(o))),
            s::__bases__ => return Ok(Val::tuple(c.bases.iter().map(|b| Val::Class(b.clone())).collect())),
            s::__base__ => return Ok(c.bases.first().map_or(Val::None, |b| Val::Class(b.clone()))),
            s::__mro__ => { let mut v = vec![o.clone()]; v.extend(c.mro.iter().map(|b| Val::Class(b.clone()))); return Ok(Val::tuple(v)) }
            s::__doc__ => return Ok(Val::None),
            s::__annotations__ => { let d = Val::Dict(DictObj::new(Table::default())); if !c.builtin { c.dict.borrow_mut().insert(n, d.clone()); } return Ok(d) }
            s::__dict__ => {
                let mut t = Table::default();
                let order = c.order.borrow().clone();
                for k in order { if let Some(v) = c.dict.borrow().get(&k).cloned() { let k = self.name_str(k); t.push(k.hash(), Val::Str(k), v) } }
                if c.builtin { for k in crate::types::method_names(c.native) { let ks = self.name_str(*k); t.push(ks.hash(), Val::Str(ks), Val::NMethod(Meth::new(c.native, *k))) } }
                return Ok(Val::other(Other::Proxy(Val::dict(t))));
            }
            s::__flags__ => return Ok(Val::Int(0)),
            // `class Box[T]`
            s::__parameters__ if self.class_get(c, s::__type_params__).is_some() => return Ok(c.dict.borrow().get(&s::__type_params__).cloned().unwrap_or_else(|| Val::tuple(vec![]))),
            _ => {}
        }
        if crate::types::has_class_method(c.native, n) { return Ok(Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(Bt::Type, n)), me: o.clone() }))) }
        if n == s::__new__ { return Ok(Val::NMethod(Meth::new(c.native, n))) }
        if crate::types::has_method(c.native, n) { return Ok(Val::NMethod(Meth::new(c.native, n))) }
        if crate::types::has_method(Bt::Type, n) { return Ok(Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(Bt::Type, n)), me: o.clone() }))) }
        if crate::types::has_method(Bt::Object, n) { return Ok(Val::NMethod(Meth::new(Bt::Object, n))) }
        self.no_attr(o, n)
    }

    pub fn func_name(&self, f: &FuncObj) -> String {
        if let Some(d) = &*f.attrs.borrow() { if let Some(v) = d.d.borrow().get_str("__name__").and_then(|v| v.as_str().map(|t| t.s.clone())) { return v } }
        self.nm(f.code.code().name).to_string()
    }
    pub fn func_qualname(&self, f: &FuncObj) -> String {
        if let Some(d) = &*f.attrs.borrow() { if let Some(v) = d.d.borrow().get_str("__qualname__").and_then(|v| v.as_str().map(|t| t.s.clone())) { return v } }
        f.code.code().qualname.clone()
    }
    fn func_getattr(&mut self, o: &Val, f: &Rc<FuncObj>, n: Sym) -> R<Val> {
        if let Some(d) = f.attrs.borrow().as_ref() { if let Some(v) = d.d.borrow().get_str(self.nm(n)) { return Ok(v.clone()) } }
        let c = f.code.clone();
        Ok(match n {
            s::__name__ => Val::string(self.func_name(f)),
            s::__qualname__ => Val::string(self.func_qualname(f)),
            s::__doc__ => c.code().doc.as_ref().map_or(Val::None, |d| Val::str(d)),
            s::__module__ => Val::string(self.st.mods[c.module as usize].name.clone()),
            s::__dict__ => Val::Dict(f.dict()),
            s::__defaults__ => { let d = f.defaults.borrow(); if d.is_empty() { Val::None } else { Val::tuple(d.clone()) } }
            s::__kwdefaults__ => f.kwdefaults.borrow().clone().map_or(Val::None, Val::Dict),
            s::__code__ => Val::other(Other::Code(c)),
            s::__closure__ => if f.closure.is_empty() { Val::None } else { Val::tuple(f.closure.iter().map(|c| Val::Cell(c.clone())).collect()) },
            s::__globals__ => Val::Dict(self.globals_dict(c.module)),
            s::__annotations__ => {
                let made = f.ann.borrow().clone();
                if !made.unbound() { return Ok(made) }
                let v = match c.code().ann {
                    Some(i) => { let code = self.sibling(&c, i as usize); let g = FuncObj::new(code, vec![], None, vec![]); self.call(&Val::Func(g), &[], NO_KW)? }
                    None => Val::dict(Table::default()),
                };
                *f.ann.borrow_mut() = v.clone();
                v
            }
            s::__type_params__ => Val::tuple(vec![]),
            s::__class__ => Val::Class(bt_class(Bt::Function)),
            s::__get__ | s::__call__ => Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(Bt::Function, n)), me: o.clone() })),
            _ => return self.no_attr(o, n),
        })
    }

    /// Attributes of values with a native layout.
    pub fn native_getattr(&mut self, o: &Val, n: Sym) -> R<Val> {
        match o {
            Val::Func(f) => return self.func_getattr(o, f, n),
            Val::Bound(b) => {
                match n { s::__self__ => return Ok(b.me.clone()), s::__func__ => return Ok(b.f.clone()), s::__call__ => return Ok(o.clone()), _ => {} }
                let f = b.f.clone();
                if let Val::NMethod(m) = &f { match n { s::__name__ | s::__qualname__ => return Ok(self.name_val(m.name())), s::__doc__ | s::__module__ => return Ok(Val::None), _ => {} } }
                return self.nested(|vm| vm.getattr(&f, n));
            }
            Val::NFunc(i) => {
                let (m, name, _) = crate::builtins::FUNCS[*i as usize];
                match n { s::__name__ | s::__qualname__ => return Ok(Val::str(name)), s::__module__ => return Ok(Val::str(m)), s::__doc__ => return Ok(Val::None), s::__self__ => return Ok(Val::None), _ => {} }
                if let Some(v) = crate::mods::func_attr(self, name, n) { return Ok(v) }
            }
            Val::NMethod(m) => match n {
                s::__name__ => return Ok(self.name_val(m.name())), s::__qualname__ => { let t = format!("{}.{}", bt_name(m.of()), self.nm(m.name())); return Ok(Val::string(t)) }
                s::__doc__ => return Ok(Val::None), s::__objclass__ => return Ok(Val::Class(bt_class(m.of()))), _ => {}
            },
            Val::Other(x) => { if let Some(v) = self.other_getattr(o, x, n)? { return Ok(v) } }
            Val::Int(_) | Val::Bool(_) | Val::Big(_) => match n { s::real | s::numerator => return Ok(match o { Val::Bool(b) => Val::Int(b.get() as i64), v => v.clone() }), s::imag => return Ok(Val::Int(0)), s::denominator => return Ok(Val::Int(1)), _ => {} },
            Val::Float(_) => match n { s::real => return Ok(o.clone()), s::imag => return Ok(Val::float(0.0)), _ => {} },
            Val::Range(r) => match n { s::start => return Ok(Val::Int(r.start)), s::stop => return Ok(Val::Int(r.stop)), s::step => return Ok(Val::Int(r.step)), _ => {} },
            Val::Slice(r) => match n { s::start => return Ok(r.a.clone()), s::stop => return Ok(r.b.clone()), s::step => return Ok(r.c.clone()), _ => {} },
            Val::Dict(d) if d.isdefault && n == s::default_factory => return Ok(d.factory.borrow().clone().unwrap_or(Val::None)),
            Val::Gen(g) => match n {
                s::__name__ => return Ok(self.name_val(g.code.code().name)), s::__qualname__ => return Ok(Val::str(&g.code.code().qualname)),
                s::gi_running | s::cr_running | s::ag_running => return Ok(Val::bool(g.state.get() == GenState::Running)),
                s::gi_suspended | s::cr_suspended => return Ok(Val::bool(g.state.get() == GenState::Suspended)),
                s::gi_code | s::cr_code => return Ok(Val::other(Other::Code(g.code.clone()))),
                s::gi_frame | s::cr_frame => return Ok(if g.state.get() == GenState::Done { Val::None } else { Val::other(Other::Code(g.code.clone())) }), _ => {}
            },
            Val::Cell(c) if n == s::cell_contents => { let v = c.v.borrow().clone(); return if v.unbound() { self.value_err("Cell is empty") } else { Ok(v) } }
            _ => {}
        }
        match n { s::__class__ => return Ok(Val::Class(self.class_of(o))), s::__doc__ => return Ok(Val::None), _ => {} }
        let t = bt(o);
        if crate::types::has_method(t, n) { return Ok(Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(t, n)), me: o.clone() }))) }
        if crate::types::has_method(Bt::Object, n) && n != s::__dict__ { return Ok(Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(Bt::Object, n)), me: o.clone() }))) }
        self.no_attr(o, n)
    }

    fn other_getattr(&mut self, o: &Val, x: &Rc<OtherObj>, n: Sym) -> R<Option<Val>> {
        Ok(Some(match &x.o {
            Other::Complex(a, b) => match n { s::real => Val::float(*a), s::imag => Val::float(*b), _ => return Ok(None) },
            Other::Super { cls, me, ty } => {
                if let Some(v) = self.super_get(ty, cls, n) {
                    if let Val::Class(c) = me { if !matches!(&v, Val::Other(o) if matches!(o.o, Other::ClassM(_))) && !(c.meta.as_ref().is_some_and(|m| Rc::ptr_eq(m, ty)) || Rc::ptr_eq(ty, &bt_class(Bt::Type))) { return self.bind_class_attr(v, ty).map(Some) } }
                    return self.bind_attr(v, me, ty).map(Some);
                }
                if n == s::__class__ { return Ok(Some(Val::Class(bt_class(Bt::Super)))) }
                if n == s::__init_subclass__ || n == s::__new__ { return Ok(Some(if n == s::__new__ { Val::NMethod(Meth::new(ty.native, n)) } else { Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(Bt::Type, n)), me: me.clone() })) })) }
                let native = match me { Val::Inst(_) => ty.native, Val::Class(_) => Bt::Type, m => bt(m) };
                if let Val::Inst(i) = me { if matches!(i.load, Load::Exc(_)) { if let Some(v) = self.exc_getattr(me, &i.clone(), n)? { return Ok(Some(v)) } } }
                if crate::types::has_method(native, n) { return Ok(Some(Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(native, n)), me: me.clone() })))) }
                if crate::types::has_method(Bt::Object, n) { return Ok(Some(Val::Bound(Rc::new(BoundObj { f: Val::NMethod(Meth::new(Bt::Object, n)), me: me.clone() })))) }
                let t = format!("'super' object has no attribute '{}'", self.nm(n));
                return self.err(s::AttributeError, t);
            }
            Other::Property { get, set, del, doc } => match n {
                s::fget => get.clone(), s::fset => set.clone(), s::fdel => del.clone(),
                s::__doc__ => { let d = doc.borrow().clone(); if d.is_none() && !get.is_none() { let g = get.clone(); return self.nested(|vm| vm.getattr(&g, n)).map(Some) } d }
                s::__isabstractmethod__ => { let g = get.clone(); let r = self.nested(|vm| vm.getattr(&g, n)); self.catch(r, s::AttributeError)?.unwrap_or(Val::Bool(Flag::F)) }
                s::__name__ => { let g = get.clone(); return self.nested(|vm| vm.getattr(&g, n)).map(Some) }
                _ => return Ok(None),
            },
            Other::Static(f) | Other::ClassM(f) => match n { s::__func__ | s::__wrapped__ => f.clone(), s::__isabstractmethod__ | s::__name__ | s::__doc__ | s::__qualname__ | s::__module__ | s::__annotations__ => { let f = f.clone(); return self.nested(|vm| vm.getattr(&f, n)).map(Some) } _ => return Ok(None) },
            Other::Deque(_, max) if n == s::maxlen => max.map_or(Val::None, |m| Val::Int(m as i64)),
            Other::Regex(r, p) => match n {
                s::pattern => if r.bytes { crate::types::re_value(&p.s, true) } else { Val::Str(p.clone()) }, s::flags => Val::Int(r.flags as i64), s::groups => Val::Int(r.groups as i64),
                s::groupindex => { let mut t = Table::default(); for (k, i) in &r.names { t.set_str(k, Val::Int(*i as i64)) } Val::dict(t) }
                _ => return Ok(None),
            },
            Other::Match(m) => match n {
                s::re_ => Val::Other(m.re.clone()), s::string => if matches!(&m.re.o, Other::Regex(r, _) if r.bytes) { crate::types::re_value(&m.text.s, true) } else { Val::Str(m.text.clone()) }, s::pos => Val::Int(m.pos as i64), s::endpos => Val::Int(m.text.len() as i64),
                s::regs => {
                    self.tick(m.caps.len() as u64)?;
                    let at = |i: usize| Val::Int(if i == usize::MAX { -1 } else { m.text.char_at_byte(i) as i64 });
                    Val::tuple(m.caps.chunks(2).map(|p| Val::tuple(p.iter().map(|i| at(*i)).collect())).collect())
                }
                s::lastindex => if m.last == 0 { Val::None } else { Val::Int(m.last as i64) },
                s::lastgroup => if let Other::Regex(r, _) = &m.re.o { r.names.iter().find(|x| x.1 == m.last).map_or(Val::None, |x| Val::str(&x.0)) } else { Val::None },
                _ => return Ok(None),
            },
            Other::Partial { f, args, kw, attrs } => match n {
                s::__dict__ => Val::Dict(attrs.borrow_mut().get_or_insert_with(|| DictObj::new(Table::default())).clone()),
                s::func => f.clone(), s::args => Val::tuple(args.clone()),
                s::keywords => { let kw = kw.clone(); let mut t = Table::default(); for (k, v) in kw { let k = self.name_str(k); t.push(k.hash(), Val::Str(k), v) } Val::dict(t) }
                _ => return Ok(attrs.borrow().as_ref().and_then(|d| d.d.borrow().get_str(self.st.names.name(n)).cloned())),
            },
            Other::Lru { f, attrs, .. } => match n {
                s::__wrapped__ => f.clone(),
                _ => {
                    let v = attrs.d.borrow().get_str(self.nm(n)).cloned();
                    if let Some(v) = v { return Ok(Some(v)) }
                    if matches!(n, s::__name__ | s::__qualname__ | s::__doc__ | s::__module__ | s::__annotations__) { let f = f.clone(); return self.nested(|vm| vm.getattr(&f, n)).map(Some) }
                    return Ok(None);
                }
            },
            Other::Alias { origin, args } => match n {
                s::__origin__ => origin.clone(), s::__args__ => Val::tuple(args.clone()),
                s::__parameters__ => { let (a, mut out) = (args.clone(), vec![]); self.type_vars(&a, &mut out)?; Val::tuple(out) }
                _ if crate::types::has_method(Bt::Alias, n) => return Ok(None),
                _ => { let g = origin.clone(); return self.nested(|vm| vm.getattr(&g, n)).map(Some) }
            },
            Other::Union(v) if n == s::__args__ => Val::tuple(v.clone()),
            Other::Union(v) if n == s::__parameters__ => { let (a, mut out) = (v.clone(), vec![]); self.type_vars(&a, &mut out)?; Val::tuple(out) }
            Other::Hash { alg, .. } => match n { s::name => Val::str(alg.split(':').next().unwrap_or(alg)), s::digest_size => Val::Int(crate::mods::digest_size(alg) as i64), s::block_size => Val::Int(crate::mods::block_size(alg) as i64), _ => return Ok(None) },
            Other::File(f) => match n { s::name => Val::str(&f.borrow().path), s::closed => Val::bool(f.borrow().closed), s::mode => Val::str(&f.borrow().mode), s::encoding => Val::str(f.borrow().encoding.as_ref().map_or("UTF-8", |e| e.0.as_str())), _ => return Ok(None) },
            Other::Memory(m) => match n {
                s::nbytes => Val::Int(m.len as i64), s::itemsize => Val::Int(1), s::ndim => Val::Int(1), s::format => Val::str("B"), s::readonly => Val::bool(m.readonly()),
                s::shape => Val::tuple(vec![Val::Int(m.len as i64)]), s::strides => Val::tuple(vec![Val::Int(m.step as i64)]), s::suboffsets => Val::tuple(vec![]),
                s::contiguous | s::c_contiguous | s::f_contiguous => Val::bool(m.step == 1 || m.len < 2),
                s::obj => m.base.clone(),
                _ => return Ok(None),
            },
            Other::StringIO(b) if n == s::closed => Val::bool(b.borrow().2),
            Other::BytesIO(b) if n == s::closed => Val::bool(b.borrow().2),
            Other::Stream(k) if n == s::buffer && *k < 3 => Val::other(Other::Stream(*k + 3)),
            Other::Stream(k) => match n { s::name => Val::str(["<stdin>", "<stdout>", "<stderr>"][(*k % 3) as usize]), s::encoding => Val::str("utf-8"), s::closed => Val::Bool(Flag::F), s::errors => Val::str("strict"), _ => return Ok(None) },
            Other::Code(c) => { let c = c.clone(); return Ok(crate::builtins::code_attr(self, &c, n)) }
            Other::Traceback(e, at) => { let (e, at) = (e.clone(), *at); return crate::builtins::tb_attr(self, o, &e, at, n).map(Some) }
            Other::TypeVar(t) => match n { s::__name__ => { let t = *t; self.name_val(t) } s::__constraints__ => Val::tuple(vec![]), s::__bound__ => Val::None, _ => return Ok(None) },
            Other::Proxy(d) => { let d = d.clone(); if crate::types::has_method(Bt::Dict, n) && matches!(n, s::get | s::keys | s::values | s::items | s::copy) { return self.getattr(&d, n).map(Some) } return Ok(None) }
            Other::View(_, d) if n == s::mapping => Val::other(Other::Proxy(Val::Dict(d.clone()))),
            Other::Nd(_) | Other::Dtype(_) => return crate::nd::getattr(self, o, n),
            _ => return Ok(None),
        }))
    }

    pub fn setattr(&mut self, o: &Val, n: Sym, v: Val) -> R<()> {
        match o {
            Val::Inst(i) => {
                let c = i.cls();
                if self.flags(&c).setattr {
                    if let Some(h) = self.class_get(&c, s::__setattr__) { let k = self.name_val(n); self.nested(|vm| vm.call(&h, &[o.clone(), k, v], NO_KW))?; return Ok(()) }
                }
                self.plain_setattr(o, n, v)
            }
            Val::Class(c) => {
                if let Some(m) = &c.meta { if let Some(h) = self.class_get(m, s::__setattr__) { let k = self.name_val(n); self.nested(|vm| vm.call(&h, &[o.clone(), k, v], NO_KW))?; return Ok(()) } }
                self.class_setattr(c, n, v)
            }
            Val::Module(m) => { self.st.mods[*m as usize].set(n, v); Ok(()) }
            Val::Func(f) => {
                match n {
                    s::__code__ => return self.type_err("assignment to the __code__ of a function is not supported here"),
                    s::__defaults__ => { *f.defaults.borrow_mut() = if v.is_none() { vec![] } else { self.collect(&v)? }; return Ok(()) }
                    s::__kwdefaults__ => { *f.kwdefaults.borrow_mut() = if let Val::Dict(d) = v { Some(d) } else { None }; return Ok(()) }
                    s::__dict__ => { if let Val::Dict(d) = v { *f.attrs.borrow_mut() = Some(d) } return Ok(()) }
                    s::__annotations__ => { let old = std::mem::replace(&mut *f.ann.borrow_mut(), v); drop(old); return Ok(()) }
                    _ => {}
                }
                let d = f.dict();
                d.note(&v);
                d.d.borrow_mut().set_str(self.st.names.name(n), v);
                Ok(())
            }
            Val::Other(x) => match &x.o {
                Other::Lru { attrs, .. } => { attrs.note(&v); attrs.d.borrow_mut().set_str(self.st.names.name(n), v); Ok(()) }
                Other::Property { doc, .. } if n == s::__doc__ => { *doc.borrow_mut() = v; Ok(()) }
                Other::Partial { attrs, .. } => {
                    let d = attrs.borrow_mut().get_or_insert_with(|| DictObj::new(Table::default())).clone();
                    x.note(&v);
                    d.note(&v);
                    d.d.borrow_mut().set_str(self.st.names.name(n), v);
                    Ok(())
                }
                Other::Static(f) | Other::ClassM(f) => { let f = f.clone(); self.nested(|vm| vm.setattr(&f, n, v)) }
                Other::Nd(_) => crate::nd::setattr(self, o, n, v),
                Other::Stream(_) => Ok(()),
                Other::Complex(..) if matches!(n, s::real | s::imag) => self.err(s::AttributeError, "readonly attribute"),
                Other::ByteArray(_) | Other::View(..) if !crate::types::has_method(bt(o), n) => { let t = format!("'{}' object has no attribute '{}' and no __dict__ for setting new attributes", self.type_name(o), self.nm(n)); self.err(s::AttributeError, t) }
                Other::Complex(..) => { let t = format!("'complex' object has no attribute '{}' and no __dict__ for setting new attributes", self.nm(n)); self.err(s::AttributeError, t) }
                _ => self.no_attr(o, n),
            },
            Val::Dict(d) if d.isdefault && n == s::default_factory => { *d.factory.borrow_mut() = if v.is_none() { None } else { Some(v) }; Ok(()) }
            Val::Cell(c) if n == s::cell_contents => { c.set(v); Ok(()) }
            Val::Int(_) | Val::Big(_) | Val::Bool(_) if matches!(n, s::real | s::imag | s::numerator | s::denominator) => { let t = format!("attribute '{}' of 'int' objects is not writable", self.nm(n)); self.err(s::AttributeError, t) }
            Val::Bound(b) => { let t = if matches!(b.f, Val::NMethod(_)) { format!("'builtin_function_or_method' object has no attribute '{}' and no __dict__ for setting new attributes", self.nm(n)) } else { format!("'method' object has no attribute '{}'", self.nm(n)) }; self.err(s::AttributeError, t) }
            _ => {
                if crate::types::has_method(bt(o), n) { let t = format!("'{}' object attribute '{}' is read-only", self.type_name(o), self.nm(n)); return self.err(s::AttributeError, t) }
                let t = format!("'{}' object has no attribute '{}'", self.type_name(o), self.nm(n));
                let t = if matches!(o, Val::Str(_) | Val::Bytes(_) | Val::Range(_) | Val::Slice(_) | Val::Gen(_) | Val::Iter(_) | Val::NFunc(_) | Val::NMethod(_)) || o.plain() || matches!(o, Val::List(_) | Val::Dict(_) | Val::Tuple(_) | Val::Set(_)) { format!("{t} and no __dict__ for setting new attributes") } else { t };
                self.err(s::AttributeError, t)
            }
        }
    }
    pub fn class_setattr(&mut self, c: &Rc<ClassObj>, n: Sym, v: Val) -> R<()> {
        if c.builtin { let t = format!("cannot set '{}' attribute of immutable type '{}'", self.nm(n), self.class_name(c)); return self.type_err(t) }
        if n == s::__name__ { if let Some(t) = v.as_str() { *c.name.borrow_mut() = t.clone(); return Ok(()) } }
        if n == s::__bases__ { return self.type_err("assignment to the __bases__ of a class is not supported here") }
        c.track();
        let data = |v: &Val| v.plain() && !matches!(v, Val::NFunc(_) | Val::NMethod(_)) || matches!(v, Val::Str(_) | Val::List(_) | Val::Dict(_) | Val::Set(_) | Val::Tuple(_));
        let new = data(&v);
        let old = c.dict.borrow_mut().insert(n, v);
        // plain data for plain data: nothing the compiler relies on
        if !(new && old.as_ref().is_some_and(data)) { self.st.facts += 1 }
        if old.is_none() { c.order.borrow_mut().push(n) }
        drop(old);
        if n == s::__del__ { c.arm_del(); self.arm_fin() }
        if COMPARES.contains(&n) { self.st.asks = true }
        self.st.class_ver += 1;
        Ok(())
    }
    /// `object.__setattr__`.
    pub fn plain_setattr(&mut self, o: &Val, n: Sym, v: Val) -> R<()> {
        if let Val::Class(c) = o { return self.class_setattr(c, n, v) }
        let Val::Inst(i) = o else { return self.setattr(o, n, v) };
        let c = i.cls();
        let fl = self.flags(&c);
        if fl.desc != 0 {
            if let Some(d) = self.class_get(&c, n) {
                match &d {
                    Val::Other(x) => if let Other::Property { get, set, .. } = &x.o {
                        if set.is_none() && is_field(get) { return self.err(s::AttributeError, "can't set attribute") }
                        if set.is_none() { let t = format!("property '{}' of '{}' object has no setter", self.nm(n), self.class_name(&c)); return self.err(s::AttributeError, t) }
                        let f = set.clone();
                        self.nested(|vm| vm.call(&f, &[o.clone(), v], NO_KW))?;
                        return Ok(());
                    },
                    Val::Inst(di) => { let dc = di.cls(); if let Some(h) = self.class_get(&dc, s::__set__) { self.nested(|vm| vm.call(&h, &[d.clone(), o.clone(), v], NO_KW))?; return Ok(()) } }
                    _ => {}
                }
            }
        }
        match n {
            s::__class__ => { if let Val::Class(k) = &v { if k.native == c.native { *i.class.borrow_mut() = k.clone(); i.shape.set(0); return Ok(()) } } return self.type_err("__class__ assignment only supported for mutable types or ModuleType subclasses") }
            s::__dict__ => { if let Val::Dict(d) = &v { i.note(&v); i.shape.set(0); *i.attrs.borrow_mut() = Attrs::Dict(d.clone()); return Ok(()) } return self.type_err("__dict__ must be set to a dictionary") }
            _ => {}
        }
        if let Load::Exc(d) = &i.load {
            match n {
                s::args => { let a = self.collect(&v)?; d.borrow_mut().args = a; return Ok(()) }
                s::__cause__ | s::__context__ if !v.is_none() && !matches!(&v, Val::Inst(i) if matches!(i.load, Load::Exc(_))) => return self.type_err(format!("exception {} must be None or derive from BaseException", if n == s::__cause__ { "cause" } else { "context" })),
                s::__cause__ => { i.note(&v); let mut d = d.borrow_mut(); d.cause = if v.is_none() { None } else { Some(v) }; d.suppress = true; return Ok(()) }
                s::__context__ => { i.note(&v); d.borrow_mut().context = if v.is_none() { None } else { Some(v) }; return Ok(()) }
                s::__suppress_context__ => { let b = self.truth(&v)?; d.borrow_mut().suppress = b; return Ok(()) }
                s::__traceback__ => { if v.is_none() { d.borrow_mut().tb.clear() } return Ok(()) }
                _ => {}
            }
        }
        // (`object()` itself has no room for attributes)
        let bare = c.builtin && c.native == Bt::Object && matches!(i.load, Load::None);
        if bare || fl.slots && self.own_attr(i, n).is_none() && !self.slot_ok(&c, n)? {
            let known = self.class_get(&c, n).is_some() || n == s::__doc__ || crate::types::has_method(Bt::Object, n);
            let t = if known { format!("'{}' object attribute '{}' is read-only", self.class_name(&c), self.nm(n)) } else { format!("'{}' object has no attribute '{}' and no __dict__ for setting new attributes", self.class_name(&c), self.nm(n)) };
            return self.err(s::AttributeError, t);
        }
        self.set_own(i, n, v);
        Ok(())
    }
    fn slot_ok(&mut self, c: &Rc<ClassObj>, n: Sym) -> R<bool> {
        for k in std::iter::once(c).chain(&c.mro) {
            let sl = k.dict.borrow().get(&s::__slots__).cloned();
            if let Some(v) = sl {
                let name = self.nm(n).to_string();
                if let Some(t) = v.as_str() { if t.s == name { return Ok(true) } continue }
                for x in self.collect(&v)? { if let Some(t) = x.as_str() { if t.s == name || t.s == "__dict__" || format!("_{}{}", self.class_name(k).trim_start_matches('_'), t.s) == name { return Ok(true) } } }
            }
        }
        Ok(false)
    }
    pub fn delattr(&mut self, o: &Val, n: Sym) -> R<()> {
        if let Val::Inst(i) = o {
            let c = i.cls();
            if self.flags(&c).delattr { if let Some(h) = self.class_get(&c, s::__delattr__) { let k = self.name_val(n); self.nested(|vm| vm.call(&h, &[o.clone(), k], NO_KW))?; return Ok(()) } }
        }
        if let Val::Class(c) = o { if let Some(m) = &c.meta { if let Some(h) = self.class_get(m, s::__delattr__) { let k = self.name_val(n); self.nested(|vm| vm.call(&h, &[o.clone(), k], NO_KW))?; return Ok(()) } } }
        self.plain_delattr(o, n)
    }
    pub fn plain_delattr(&mut self, o: &Val, n: Sym) -> R<()> {
        match o {
            Val::Inst(i) => {
                let c = i.cls();
                if let Some(d) = self.class_get(&c, n) {
                    match &d {
                        Val::Other(x) => if let Other::Property { get, del, .. } = &x.o {
                            if del.is_none() && is_field(get) { return self.err(s::AttributeError, "can't delete attribute") }
                            if del.is_none() { let t = format!("property '{}' of '{}' object has no deleter", self.nm(n), self.class_name(&c)); return self.err(s::AttributeError, t) }
                            let f = del.clone();
                            self.nested(|vm| vm.call1(&f, o))?;
                            return Ok(());
                        },
                        Val::Inst(di) => { let dc = di.cls(); if let Some(h) = self.class_get(&dc, s::__delete__) { self.nested(|vm| vm.call(&h, &[d.clone(), o.clone()], NO_KW))?; return Ok(()) } if self.is_data_desc(&d) { return self.err(s::AttributeError, "__delete__") } }
                        _ => {}
                    }
                }
                if self.del_own(i, n) { Ok(()) } else { self.no_attr(o, n) }
            }
            Val::Class(c) if !c.builtin => {
                if c.dict.borrow_mut().remove(&n).is_none() { return self.no_attr(o, n) }
                c.order.borrow_mut().retain(|x| *x != n);
                self.st.facts += 1;
                self.st.class_ver += 1;
                Ok(())
            }
            Val::Module(m) => { let md = &mut self.st.mods[*m as usize]; let i = md.slot(n); if md.g[i].unbound() { return self.no_attr(o, n) } md.g[i] = Val::Unbound; Ok(()) }
            Val::Func(f) => { let gone = f.dict().d.borrow_mut().del_str(self.st.names.name(n)); if gone.is_none() { return self.no_attr(o, n) } Ok(()) }
            _ => self.no_attr(o, n),
        }
    }

    /// Whether the type of `o` has method `n` (for protocols).
    pub fn has_method(&mut self, o: &Val, n: Sym) -> bool {
        match o {
            Val::Inst(i) => {
                let c = i.cls();
                if let Some(v) = self.class_get(&c, n) { return !v.is_none() }
                match &i.load { Load::Val(v) => crate::types::has_method(bt(v), n), _ => false }
            }
            Val::Class(c) => c.meta.as_ref().is_some_and(|m| self.class_get(m, n).is_some()),
            v => crate::types::has_method(bt(v), n),
        }
    }
    /// The Python-level definition of dunder `n` for an instance (or class with a metaclass).
    #[inline]
    pub fn dunder(&mut self, o: &Val, n: Sym) -> Option<Val> {
        match o { Val::Inst(i) => { let c = i.cls(); self.class_get(&c, n) } Val::Class(c) => c.meta.as_ref().and_then(|m| self.class_get(m, n)), _ => None }
    }
    /// Call dunder `n` when Python code defines it.
    pub fn call_dunder(&mut self, o: &Val, n: Sym, args: &[Val]) -> R<Option<Val>> {
        let Some(m) = self.dunder(o, n) else { return Ok(None) };
        self.nested(|vm| {
            if let Val::Func(_) = &m {
                let mut v = Vec::with_capacity(args.len() + 1);
                v.push(o.clone());
                v.extend_from_slice(args);
                return vm.call(&m, &v, NO_KW).map(Some);
            }
            if m.is_none() {
                // (for the protocols the callers know what it means)
                if n == s::__contains__ { let t = vm.type_name(o); return vm.type_err(format!("'{t}' object is not a container")) }
                if crate::ops::is_operator(n) { return vm.type_err("'NoneType' object is not callable") }
                return Ok(None);
            }
            let c = vm.class_of(o);
            let b = vm.bind_attr(m, o, &c)?;
            vm.call(&b, args, NO_KW).map(Some)
        })
    }

    pub fn call_method(&mut self, o: &Val, n: Sym, args: &[Val], kw: Kw) -> R<Val> {
        match o {
            Val::Inst(i) => {
                let c = i.cls();
                let hooked = self.flags(&c).getattribute && !self.nm(n).starts_with("__");
                if !hooked && self.own_attr(i, n).is_none() {
                    match self.class_get(&c, n) {
                        Some(m @ Val::Func(_)) => { let mut v = Vec::with_capacity(args.len() + 1); v.push(o.clone()); v.extend_from_slice(args); return self.nested(|vm| vm.call(&m, &v, kw)) }
                        None if !self.flags(&c).getattr && !self.flags(&c).getattribute => {
                            let t = match &i.load { Load::Val(v) => bt(v), Load::Exc(_) => Bt::Exc, Load::None => Bt::Object };
                            if crate::types::has_method(t, n) || crate::types::has_method(Bt::Object, n) { return self.call_native_method(o, n, args, kw) }
                        }
                        _ => {}
                    }
                }
            }
            Val::Class(_) | Val::Module(_) | Val::Func(_) | Val::Bound(_) => {}
            Val::Other(x) if matches!(x.o, Other::Super { .. } | Other::Alias { .. } | Other::Proxy(_) | Other::Lru { .. } | Other::Nd(_)) => {}
            v => if crate::types::has_method(bt(v), n) { return self.call_native_method(o, n, args, kw) },
        }
        let f = self.getattr(o, n)?;
        self.nested(|vm| vm.call(&f, args, kw))
    }

    // ------------------------------------------------------------------------------ construction

    /// Call a class.
    pub fn instantiate(&mut self, c: &Rc<ClassObj>, args: &[Val], kw: Kw) -> R<Val> {
        if let Some(m) = &c.meta {
            if let Some(f) = self.class_get(m, s::__call__) { let me = Val::Class(c.clone()); let f = self.bind_attr(f, &me, m)?; return self.nested(|vm| vm.call(&f, args, kw)) }
        }
        self.type_call(c, args, kw)
    }
    /// `type.__call__`: `__new__`, then `__init__`.
    pub fn type_call(&mut self, c: &Rc<ClassObj>, args: &[Val], kw: Kw) -> R<Val> {
        if c.builtin && !c.is_exc() { return self.construct(c, args, kw) }
        if c.native == Bt::Type && !(args.len() == 1 && !c.builtin && false) {
            // a metaclass called directly: `Meta(name, bases, ns)`
            return self.meta_new(c, args, kw);
        }
        let fl = self.flags(c);
        let cv = Val::Class(c.clone());
        let o = if fl.new {
            let Some(f) = self.class_get(c, s::__new__) else { return self.type_err("no __new__") };
            let f = match &f { Val::Other(x) => if let Other::Static(g) = &x.o { g.clone() } else { f }, _ => f };
            let mut v = vec![cv.clone()];
            v.extend_from_slice(args);
            let o = self.nested(|vm| vm.call(&f, &v, kw))?;
            let ok = match &o { Val::Inst(i) => i.cls().is_sub(c), _ => false };
            if !ok { return Ok(o) }
            o
        } else { self.new_object(c, args, kw, fl.init)? };
        if fl.init {
            let Some(f) = self.class_get(c, s::__init__) else { return Ok(o) };
            let f = self.bind_attr(f, &o, c)?;
            let r = self.nested(|vm| vm.call(&f, args, kw))?;
            if !r.is_none() { let t = self.type_name(&r); return self.type_err(format!("__init__() should return None, not '{t}'")) }
        }
        Ok(o)
    }
    /// `object.__new__` / `int.__new__` … for class `c`. `has_init`: a Python `__init__` takes the arguments.
    pub fn new_object(&mut self, c: &Rc<ClassObj>, args: &[Val], kw: Kw, has_init: bool) -> R<Val> {
        let fl = self.flags(c);
        if fl.abstract_ {
            let a = self.class_get(c, s::__abstractmethods__).unwrap_or(Val::None);
            let mut names: Vec<String> = self.collect(&a)?.iter().filter_map(|v| v.as_str().map(|t| t.s.clone())).collect();
            names.sort();
            let list = names.iter().map(|n| format!("'{n}'")).collect::<Vec<_>>().join(", ");
            let t = format!("Can't instantiate abstract class {} without an implementation for abstract method{} {list}", self.class_name(c), if names.len() == 1 { "" } else { "s" });
            return self.type_err(t);
        }
        let load = match c.native {
            Bt::Object => {
                if (!args.is_empty() || !kw.is_empty()) && !has_init { let t = format!("{}() takes no arguments", self.class_name(c)); return self.type_err(t) }
                Load::None
            }
            Bt::Exc => {
                let group = std::iter::once(c).chain(&c.mro).any(|k| k.sym == s::BaseExceptionGroup);
                let plain = group && !has_init && self.check_group(c, args)?;
                // `OSError(errno, message, filename)` picks the subclass of the number; with an
                // `__init__` of its own, the subclass leaves the arguments to it
                let os = std::iter::once(c).chain(&c.mro).any(|k| k.sym == s::OSError);
                let mut cls = if plain { builtin_class(s::ExceptionGroup) } else { c.clone() };
                if c.builtin && c.sym == s::OSError && (2..=5).contains(&args.len()) { if let Val::Int(no) = args[0] { if let Some(t) = errno_class(no) { cls = builtin_class(t) } } }
                let o = InstObj::new(cls, Load::Exc(RefCell::new(ExcData::default())));
                if !(os && has_init) {
                    let kept = if os { self.os_args(&o, args) } else { args.to_vec() };
                    for a in args { o.note(a) }
                    if let Load::Exc(d) = &o.load { d.borrow_mut().args = kept }
                }
                if !has_init && !kw.is_empty() {
                    let import = std::iter::once(c).chain(&c.mro).any(|k| k.sym == s::ImportError || k.sym == s::AttributeError || k.sym == s::NameError);
                    if !import { let t = format!("{}() takes no keyword arguments", self.class_name(c)); return self.type_err(t) }
                    for (k, v) in kw { self.set_own(&o, *k, v.clone()) }
                }
                return Ok(Val::Inst(o));
            }
            Bt::List => Load::Val(if has_init { Val::list(vec![]) } else { self.construct(&bt_class(Bt::List), args, kw)? }),
            Bt::Dict => Load::Val(if has_init { Val::dict(Table::default()) } else { self.construct(&bt_class(Bt::Dict), args, kw)? }),
            Bt::DefaultDict => Load::Val(if has_init { Val::Dict(DictObj::with_factory(Table::default(), None)) } else { self.construct(&bt_class(Bt::DefaultDict), args, kw)? }),
            Bt::Set => Load::Val(if has_init { Val::set(SetTable::default(), false) } else { self.construct(&bt_class(Bt::Set), args, kw)? }),
            Bt::Deque => Load::Val(if has_init { self.construct(&bt_class(Bt::Deque), &[], NO_KW)? } else { self.construct(&bt_class(Bt::Deque), args, kw)? }),
            t => {
                // immutable layouts take the arguments here; extra ones belong to `__init__`
                let r = self.construct(&bt_class(t), args, if has_init { NO_KW } else { kw });
                let v = match r { Err(e) if has_init && self.is_exc(&e, s::TypeError) => self.construct(&bt_class(t), &args[..args.len().min(1)], NO_KW)?, r => r? };
                Load::Val(v)
            }
        };
        let o = InstObj::new(c.clone(), load);
        if let Load::Val(v) = &o.load { o.note(v) }
        Ok(Val::Inst(o))
    }
    /// `OSError(errno, message[, filename[, winerror[, filename2]]])`: the names become attributes
    /// and `args` keeps the first two.
    pub fn os_args(&mut self, o: &Rc<InstObj>, args: &[Val]) -> Vec<Val> {
        match args.get(2) {
            Some(f) if args.len() <= 5 && !f.is_none() => {
                self.set_own(o, s::filename, f.clone());
                if let Some(g) = args.get(4).filter(|g| !g.is_none()) { self.set_own(o, s::filename2, g.clone()) }
                args[..2].to_vec()
            }
            _ => args.to_vec(),
        }
    }
    /// Check the arguments of an exception group. True: a `BaseExceptionGroup` that is an `ExceptionGroup`.
    fn check_group(&mut self, c: &Rc<ClassObj>, args: &[Val]) -> R<bool> {
        if args.len() != 2 { let t = format!("BaseExceptionGroup.__new__() takes exactly 2 arguments ({} given)", args.len()); return self.type_err(t) }
        if args[0].as_str().is_none() { return self.type_err("argument 1 must be str, not int") }
        let xs = self.collect(&args[1])?;
        if xs.is_empty() { return self.value_err("second argument (exceptions) must be a non-empty sequence") }
        for (i, x) in xs.iter().enumerate() { if !matches!(x, Val::Inst(i) if matches!(i.load, Load::Exc(_))) { return self.value_err(format!("Item {i} of second argument (exceptions) is not an exception")) } }
        let exc = builtin_class(s::Exception);
        let plain = xs.iter().all(|x| matches!(x, Val::Inst(i) if i.cls().is_sub(&exc)));
        if !plain && c.is_sub(&exc) { return self.type_err(if c.sym == s::ExceptionGroup { "Cannot nest BaseExceptions in an ExceptionGroup".into() } else { format!("Cannot nest BaseExceptions in '{}'", self.class_name(c)) }) }
        Ok(plain && c.sym == s::BaseExceptionGroup)
    }

    /// C3 linearisation of the bases (without the class itself).
    fn linearize(&mut self, bases: &[Rc<ClassObj>]) -> R<Vec<Rc<ClassObj>>> {
        let mut seqs: Vec<Vec<Rc<ClassObj>>> = bases.iter().map(|b| { let mut v = vec![b.clone()]; v.extend(b.mro.iter().cloned()); v }).collect();
        seqs.push(bases.to_vec());
        let mut out: Vec<Rc<ClassObj>> = vec![];
        loop {
            seqs.retain(|q| !q.is_empty());
            if seqs.is_empty() { return Ok(out) }
            self.tick(4)?;
            let pick = seqs.iter().map(|q| q[0].clone()).find(|c| !seqs.iter().any(|q| q[1..].iter().any(|x| Rc::ptr_eq(x, c))));
            let Some(p) = pick else {
                let names = bases.iter().map(|b| self.class_name(b)).collect::<Vec<_>>().join(", ");
                return self.type_err(format!("Cannot create a consistent method resolution order (MRO) for bases {names}"));
            };
            for q in &mut seqs { if Rc::ptr_eq(&q[0], &p) { q.remove(0); } }
            out.push(p);
        }
    }

    /// The `class` statement.
    pub fn make_class(&mut self, n: Sym, body: &Val, bases: Vec<Val>, kw: &Val) -> R<Val> {
        let name = self.name_val(n);
        let mut kws = vec![];
        let mut meta = None;
        if let Val::Dict(d) = kw { let es: Vec<Entry> = d.d.borrow().iter().cloned().collect(); for e in es { if let Some(k) = e.k.as_str() { if k.s == "metaclass" { meta = Some(e.v) } else { kws.push((self.st.names.sym(&k.s), e.v)) } } } }
        let mut real = vec![];
        let orig = bases.clone();
        let mut replaced = false;
        for b in bases {
            match &b {
                Val::Class(_) => real.push(b),
                _ if self.has_method(&b, s::__mro_entries__) || matches!(&b, Val::Other(o) if matches!(o.o, Other::Alias { .. })) => { replaced = true; let r = self.method(&b, s::__mro_entries__, &[Val::tuple(orig.clone())])?; real.extend(self.collect(&r)?) }
                _ => { let t = self.type_name(&b); let m = if let Val::Func(_) | Val::NFunc(_) = &b { format!("function() argument 'code' must be code, not {}", "str") } else { format!("bases must be types, not {t}") }; return self.type_err(m) }
            }
        }
        // the most derived metaclass
        if meta.is_none() { for b in &real { if let Val::Class(c) = b { if let Some(m) = &c.meta { match &meta { Some(Val::Class(x)) if x.is_sub(m) => {} _ => meta = Some(Val::Class(m.clone())) } } } } }
        else if let Some(Val::Class(x)) = &meta { let mut x = x.clone(); for b in &real { if let Val::Class(c) = b { if let Some(m) = &c.meta { if m.is_sub(&x) { x = m.clone() } } } } meta = Some(Val::Class(x)) }
        let bases = Val::tuple(real);
        let mut ns = DictObj::new(Table::default());
        let mut space = None;
        if let Some(Val::Class(m)) = &meta {
            if let Some(p) = self.class_get(m, s::__prepare__) { let p = self.bind_class_attr(p, m)?; let r = self.call(&p, &[name.clone(), bases.clone()], &kws)?; if let Val::Dict(d) = r.base() { ns = d.clone(); if matches!(r, Val::Inst(_)) { space = Some(r) } } else { let (m, t) = (self.class_name(m), self.type_name(&r)); if !self.has_method(&r, s::__getitem__) { return self.type_err(format!("{m}.__prepare__() must return a mapping, not {t}")) } } }
        }
        let Val::Func(f) = body else { return self.type_err("bad class body") };
        let code = f.code.clone();
        let module = { let m = &self.st.mods[code.module as usize]; m.get(s::__name__).filter(|v| v.as_str().is_some()).cloned().unwrap_or_else(|| Val::string(m.name.clone())) };
        for (k, v) in [("__module__", module), ("__qualname__", Val::str(&code.code().qualname))] {
            match &space { Some(o) => self.setitem(o, &Val::str(k), v)?, None => ns.d.borrow_mut().set_str(k, v) }
        }
        if let Some(d) = &code.code().doc { ns.d.borrow_mut().set_str("__doc__", Val::str(d)) }
        let c = code.code();
        let mut nf = self.fresh(&code, Ret::Entry);
        for (i, x) in f.closure.iter().enumerate() { nf.regs[c.free_base as usize + i] = Val::Cell(x.clone()) }
        nf.ns = Some(ns.clone());
        // (an object from `__prepare__` sees every name that the body reads and writes)
        let depth = self.st.spaces.len();
        if let Some(o) = &space { self.st.spaces.push((Rc::as_ptr(&ns) as usize, o.clone())) }
        let cell = self.nested(|vm| vm.run(nf));
        self.st.spaces.truncate(depth);
        let cell = cell?;
        if replaced { ns.d.borrow_mut().set_str("__orig_bases__", Val::tuple(orig)) }
        if let Val::Cell(_) = &cell { ns.d.borrow_mut().set_str("__classcell__", cell.clone()) }
        let args = [name, bases, space.unwrap_or(Val::Dict(ns))];
        let cls = match &meta {
            Some(m @ Val::Class(_)) => self.nested(|vm| vm.call(m, &args, &kws))?,
            Some(f) => self.nested(|vm| vm.call(f, &args, &kws))?,
            None => self.type_new(None, &args, &kws)?,
        };
        if let (Val::Cell(c), Val::Class(_)) = (&cell, &cls) { if c.v.borrow().unbound() { c.set(cls.clone()) } }
        Ok(cls)
    }
    /// `Meta(name, bases, ns, **kw)`.
    fn meta_new(&mut self, m: &Rc<ClassObj>, args: &[Val], kw: Kw) -> R<Val> {
        let fl = self.flags(m);
        let mv = Val::Class(m.clone());
        let c = match (fl.new, self.class_get(m, s::__new__)) {
            (true, Some(f)) => {
                let f = match &f { Val::Other(x) => if let Other::Static(g) = &x.o { g.clone() } else { f }, _ => f };
                let mut v = vec![mv];
                v.extend_from_slice(args);
                self.nested(|vm| vm.call(&f, &v, kw))?
            }
            _ => self.type_new(Some(m.clone()), args, if fl.init { NO_KW } else { kw })?,
        };
        if fl.init { if let (Some(f), Val::Class(k)) = (self.class_get(m, s::__init__), &c) { if k.meta.as_ref().is_some_and(|x| x.is_sub(m)) { let f = self.bind_attr(f, &c, m)?; self.nested(|vm| vm.call(&f, args, kw))?; } } }
        Ok(c)
    }
    /// `type.__new__(meta, name, bases, ns, **kw)`.
    pub fn type_new(&mut self, meta: Option<Rc<ClassObj>>, args: &[Val], kw: Kw) -> R<Val> {
        let [name, bases, ns] = args else { return self.type_err("type() takes 1 or 3 arguments") };
        let Some(name) = name.as_str().cloned() else { let t = self.type_name(name); return self.type_err(format!("type.__new__() argument 1 must be str, not {t}")) };
        let mut bs = vec![];
        let mut meta = meta.filter(|m| !m.builtin);
        for b in self.collect(bases)? {
            let Val::Class(b) = b else { return self.type_err("bases must be types") };
            if b.builtin && matches!(b.native, Bt::Bool | Bt::None | Bt::Range | Bt::Slice | Bt::Function | Bt::Generator | Bt::Method | Bt::Ellipsis) { let t = format!("type '{}' is not an acceptable base type", self.class_name(&b)); return self.type_err(t) }
            if bs.iter().any(|x| Rc::ptr_eq(x, &b)) { let t = format!("duplicate base class {}", self.class_name(&b)); return self.type_err(t) }
            if let Some(m) = &b.meta {
                match &meta { None => meta = Some(m.clone()), Some(x) if x.is_sub(m) => {} Some(x) if m.is_sub(x) => meta = Some(m.clone()), _ => return self.type_err("metaclass conflict: the metaclass of a derived class must be a (non-strict) subclass of the metaclasses of all its bases") }
            }
            bs.push(b);
        }
        if bs.is_empty() { bs.push(builtin_class(s::object)) }
        let mro = self.linearize(&bs)?;
        let mut native = Bt::Object;
        for b in &mro { if b.builtin && b.native != Bt::Object {
            if native != Bt::Object && native != b.native && !(native == Bt::DefaultDict && b.native == Bt::Dict) { return self.type_err("multiple bases have instance lay-out conflict") }
            if native == Bt::Object { native = b.native }
        } }
        let Val::Dict(ns) = ns.base() else { return self.type_err("type.__new__() argument 3 must be dict") };
        let entries: Vec<Entry> = ns.d.borrow().iter().cloned().collect();
        let mut dict: HashMap<Sym, Val, SymHash> = HashMap::default();
        let mut order = vec![];
        let mut cell = None;
        for e in entries {
            let Some(k) = e.k.as_str() else { continue };
            if k.s == "__classcell__" { if let Val::Cell(c) = &e.v { cell = Some(c.clone()) } continue }
            let k = self.st.names.sym(&k.s);
            // these are class methods and static methods without a decorator
            let v = match (k, &e.v) {
                (s::__init_subclass__ | s::__class_getitem__, Val::Func(_)) => Val::other(Other::ClassM(e.v.clone())),
                (s::__new__, Val::Func(_)) => Val::other(Other::Static(e.v.clone())),
                _ => e.v.clone(),
            };
            order.push(k);
            dict.insert(k, v);
        }
        let names: Vec<(Sym, Val)> = order.iter().map(|k| (*k, dict[k].clone())).collect();
        // a class without a docstring has `__doc__ = None`, not the one of its bases
        if let std::collections::hash_map::Entry::Vacant(e) = dict.entry(s::__doc__) { e.insert(Val::None); order.push(s::__doc__) }
        let c = Rc::new(ClassObj {
            name: RefCell::new(name), sym: 0, native, builtin: false, bases: bs, mro, dict: RefCell::new(dict), order: RefCell::new(order), meta: meta.clone(), flags: Cell::default(), subs: Default::default(),
            cache: Default::default(), cache_ver: Cell::new(0), id: next_id(), slot: Cell::new(0), del: Cell::new(false), root: Cell::new(0), most: Cell::new(0),
        });
        c.track();
        for b in &c.bases { if !b.builtin { b.subs.borrow_mut().push(Rc::downgrade(&c)) } }
        if std::iter::once(&c).chain(&c.mro).any(|k| !k.builtin && k.dict.borrow().contains_key(&s::__del__)) { c.del.set(true); self.arm_fin() }
        if COMPARES.iter().any(|n| c.dict.borrow().contains_key(n)) { self.st.asks = true }
        let cv = Val::Class(c.clone());
        if let Some(x) = cell { x.set(cv.clone()) }
        for (k, v) in names {
            if let Val::Inst(_) = &v { if self.has_method(&v, s::__set_name__) { let k = self.name_val(k); self.method(&v, s::__set_name__, &[cv.clone(), k])?; } }
        }
        // the parent's __init_subclass__
        let hook = c.mro.iter().find_map(|m| m.dict.borrow().get(&s::__init_subclass__).cloned());
        if let Some(Val::Other(o)) = hook { if let Other::ClassM(f) = &o.o { let f = f.clone(); self.nested(|vm| vm.call(&f, &[cv.clone()], kw))?; } }
        else if !kw.is_empty() { let t = format!("{}.__init_subclass__() takes no keyword arguments", self.class_name(&c)); return self.type_err(t) }
        Ok(cv)
    }

    /// Whether a value of a class body is an abstract method, property, class method or static method.
    fn is_abstract(&mut self, v: &Val) -> R<bool> {
        match v {
            Val::Func(f) if f.attrs.borrow().is_none() => return Ok(false),
            Val::Func(_) | Val::Inst(_) => {}
            Val::Other(o) => match &o.o {
                Other::Property { get, set, del, .. } => { let all = [get.clone(), set.clone(), del.clone()]; for f in &all { if self.is_abstract(f)? { return Ok(true) } } return Ok(false) }
                Other::Static(f) | Other::ClassM(f) => { let f = f.clone(); return self.is_abstract(&f) }
                _ => {}
            },
            _ => return Ok(false),
        }
        let r = self.nested(|vm| vm.getattr(v, s::__isabstractmethod__));
        match self.catch(r, s::AttributeError)? { Some(r) => self.truth(&r), None => Ok(false) }
    }
    /// The abstract names of a class: its own, and those of its bases that it does not replace.
    pub fn abstract_names(&mut self, c: &Rc<ClassObj>) -> R<Val> {
        let own: Vec<(Sym, Val)> = { let d = c.dict.borrow(); c.order.borrow().iter().filter_map(|n| Some((*n, d.get(n)?.clone()))).collect() };
        self.tick(own.len() as u64)?;
        let mut names: Vec<Sym> = vec![];
        for (n, v) in &own { if self.is_abstract(v)? { names.push(*n) } }
        for b in &c.bases {
            let Some(of) = self.class_get(b, s::__abstractmethods__) else { continue };
            for n in self.collect(&of)? {
                let Some(n) = n.as_str().map(|t| self.st.names.sym(&t.s)) else { continue };
                if names.contains(&n) { continue }
                if let Some(v) = self.class_get(c, n) { if self.is_abstract(&v)? { names.push(n) } }
            }
        }
        let names: Vec<Val> = names.into_iter().map(|n| self.name_val(n)).collect();
        self.call(&Val::Class(builtin_class(s::frozenset)), &[Val::list(names)], NO_KW)
    }
    /// The last step of `ABCMeta.__new__`.
    pub fn abc_init(&mut self, c: &Rc<ClassObj>) -> R<()> {
        let names = self.abstract_names(c)?;
        let (registry, children) = (self.nm_sym("_abc_registry"), self.nm_sym("_abc_subclasses"));
        for (n, v) in [(s::__abstractmethods__, names), (registry, Val::list(vec![])), (children, Val::list(vec![]))] {
            if c.dict.borrow_mut().insert(n, v).is_none() { c.order.borrow_mut().push(n) }
        }
        self.st.facts += 1;
        // only this class changed: the other classes keep what they found
        if c.subs.borrow().is_empty() { c.cache_ver.set(0) } else { self.st.class_ver += 1 }
        for b in &c.bases {
            let Some(Val::List(l)) = b.dict.borrow().get(&children).cloned() else { continue };
            let v = Val::Class(c.clone());
            l.note(&v);
            l.v.borrow_mut().push(v);
        }
        Ok(())
    }
    /// `ABCMeta.__subclasscheck__`: the hook, the MRO, the registered classes, then the subclasses.
    pub fn abc_check(&mut self, c: &Rc<ClassObj>, k: &Rc<ClassObj>) -> R<bool> {
        self.tick(2)?;
        if self.class_get(c, s::__subclasshook__).is_some() {
            let hook = self.getattr(&Val::Class(c.clone()), s::__subclasshook__)?;
            if let Val::Bool(b) = self.call(&hook, &[Val::Class(k.clone())], NO_KW)? { return Ok(b.get()) }
        }
        if k.is_sub(c) { return Ok(true) }
        let (registry, children) = (self.nm_sym("_abc_registry"), self.nm_sym("_abc_subclasses"));
        let list = |n: Sym| match c.dict.borrow().get(&n) { Some(Val::List(l)) => l.v.borrow().clone(), _ => vec![] };
        for r in list(registry) { if self.is_sub(k, &r, None)? { return Ok(true) } }
        // a metaclass with its own check is asked; the others are walked here
        for x in list(children) {
            let Val::Class(x) = &x else { continue };
            let same = x.meta.as_ref().is_some_and(|m| self.plain_abc(m));
            if if same { self.nested(|vm| vm.abc_check(x, k))? } else { self.is_sub(k, &Val::Class(x.clone()), None)? } { return Ok(true) }
        }
        Ok(false)
    }
    /// Is this `ABCMeta`, or a metaclass that keeps the checks of `ABCMeta`?
    fn plain_abc(&mut self, m: &Rc<ClassObj>) -> bool {
        let Some(abc) = self.st.modmap.get("abc").copied() else { return false };
        let key = self.nm_sym("ABCMeta");
        let Some(Val::Class(k)) = self.st.mods[abc as usize].get(key).cloned() else { return false };
        if Rc::ptr_eq(&k, m) { return true }
        [s::__subclasscheck__, s::__instancecheck__].into_iter().all(|n| matches!((self.class_get(&k, n), self.class_get(m, n)), (Some(a), Some(b)) if a.is(&b)))
    }
    fn nm_sym(&mut self, n: &str) -> Sym { self.st.names.sym(n) }

    /// `isinstance` / `issubclass` against a class, tuple or union.
    pub fn is_sub(&mut self, c: &Rc<ClassObj>, k: &Val, inst: Option<&Val>) -> R<bool> {
        self.tick(1)?;
        match k {
            Val::Class(k) => {
                if k.native == Bt::Object && k.builtin || inst.is_some() && Rc::ptr_eq(c, k) { return Ok(true) }
                if let Some(m) = &k.meta {
                    if self.plain_abc(m) {
                        if self.nested(|vm| vm.abc_check(k, c))? { return Ok(true) }
                        return match self.said_class(inst, c)? { Some(c) => self.nested(|vm| vm.abc_check(k, &c)), None => Ok(false) };
                    }
                    let (n, a) = match inst { Some(v) => (s::__instancecheck__, v.clone()), None => (s::__subclasscheck__, Val::Class(c.clone())) };
                    if self.class_get(m, n).is_some() { let r = self.call_dunder(&Val::Class(k.clone()), n, &[a])?.unwrap_or(Val::None); return self.truth(&r) }
                }
                Ok(c.is_sub(k) || self.said_class(inst, c)?.is_some_and(|c| c.is_sub(k)))
            }
            Val::Tuple(t) => { let t = t.clone(); self.nested(|vm| { for x in t.iter() { if vm.is_sub(c, x, inst)? { return Ok(true) } } Ok(false) }) }
            Val::Other(o) => match &o.o {
                Other::Union(v) => { let v = v.clone(); for x in &v { if x.is_none() { if c.native == Bt::None { return Ok(true) } } else if self.is_sub(c, x, inst)? { return Ok(true) } } Ok(false) }
                Other::Alias { .. } => { let w = if inst.is_some() { "isinstance" } else { "issubclass" }; self.type_err(format!("{w}() argument 2 cannot be a parameterized generic")) }
                _ => self.bad_check(inst.is_some()),
            },
            Val::Inst(_) => {
                let (n, a) = match inst { Some(v) => (s::__instancecheck__, v.clone()), None => (s::__subclasscheck__, Val::Class(c.clone())) };
                match self.call_dunder(k, n, &[a])? { Some(r) => self.truth(&r), None => self.bad_check(inst.is_some()) }
            }
            _ => self.bad_check(inst.is_some()),
        }
    }
    fn bad_check<T>(&mut self, inst: bool) -> R<T> { self.type_err(if inst { "isinstance() arg 2 must be a type, a tuple of types, or a union" } else { "issubclass() arg 2 must be a class, a tuple of classes, or a union" }) }
    pub fn isinstance(&mut self, v: &Val, k: &Val) -> R<bool> { let c = self.class_of(v); self.is_sub(&c, k, Some(v)) }
    /// The other class that an instance says it has.
    fn said_class(&mut self, v: Option<&Val>, c: &Rc<ClassObj>) -> R<Option<Rc<ClassObj>>> {
        let Some(v) = v.filter(|v| self.says_class(v)) else { return Ok(None) };
        Ok(match self.getattr(v, s::__class__)? { Val::Class(k) if !Rc::ptr_eq(&k, c) => Some(k), _ => None })
    }
    /// Does the class of `v` define `__class__`, as proxies and mocks do?
    pub fn says_class(&self, v: &Val) -> bool { matches!(v, Val::Inst(_)) && self.class_get(&self.class_of(v), s::__class__).is_some() }

    /// Positional sub-patterns of a class pattern: `Unbound` when the subject does not match.
    pub fn match_class(&mut self, o: &Val, k: &Val, n: usize) -> R<Val> {
        let Val::Class(c) = k else { return self.type_err("called match pattern must be a class") };
        if !self.isinstance(o, k)? { return Ok(Val::Unbound) }
        if n == 0 { return Ok(Val::tuple(vec![])) }
        let names = self.class_get(c, s::__match_args__);
        let Some(names) = names else {
            if n == 1 && matches!(c.native, Bt::Bool | Bt::Int | Bt::Float | Bt::Str | Bt::Bytes | Bt::ByteArray | Bt::List | Bt::Tuple | Bt::Dict | Bt::Set | Bt::FrozenSet) { return Ok(Val::tuple(vec![o.clone()])) }
            let t = format!("{}() accepts 0 positional sub-patterns ({n} given)", self.class_name(c));
            return self.type_err(t);
        };
        let names = self.collect(&names)?;
        if names.len() < n { let t = format!("{}() accepts {} positional sub-pattern{} ({n} given)", self.class_name(c), names.len(), if names.len() == 1 { "" } else { "s" }); return self.type_err(t) }
        let mut out = vec![];
        for x in &names[..n] {
            let Some(t) = x.as_str() else { return self.type_err("__match_args__ elements must be strings") };
            let t = self.st.names.sym(&t.s.clone());
            let r = self.getattr(o, t);
            match self.catch(r, s::AttributeError)? { Some(v) => out.push(v), None => return Ok(Val::Unbound) }
        }
        Ok(Val::tuple(out))
    }

    /// Names for `dir()`.
    pub fn dir(&mut self, o: &Val) -> R<Vec<String>> {
        let mut out: Vec<String> = vec![];
        let add = |vm: &Self, c: &Rc<ClassObj>, out: &mut Vec<String>| {
            for k in std::iter::once(c).chain(&c.mro) { out.extend(k.dict.borrow().keys().map(|n| vm.nm(*n).to_string())); if k.builtin { out.extend(crate::types::method_names(k.native).iter().map(|n| vm.nm(**n).to_string())) } }
            out.extend(crate::types::method_names(Bt::Object).iter().map(|n| vm.nm(**n).to_string()));
        };
        match o {
            Val::Module(m) => { self.force_lazy(*m as u32)?; let md = &self.st.mods[*m as usize]; out.extend(md.names.iter().zip(&md.g).filter(|x| !x.1.unbound()).map(|x| self.nm(*x.0).to_string())) }
            Val::Class(c) => add(self, c, &mut out),
            Val::Inst(i) => {
                let c = i.cls();
                add(self, &c, &mut out);
                match &*i.attrs.borrow() { Attrs::Vec(v) => out.extend(v.iter().map(|x| self.nm(x.0).to_string())), Attrs::Dict(d) => out.extend(d.d.borrow().iter().filter_map(|e| e.k.as_str().map(|t| t.s.clone()))) }
            }
            v => {
                let c = self.class_of(v);
                add(self, &c, &mut out);
                // data attributes of numbers, which are not in the method tables
                let data: &[&str] = match v { Val::Bool(_) | Val::Int(_) | Val::Big(_) => &["denominator", "imag", "numerator", "real"], Val::Float(_) => &["imag", "real"], Val::Class(_) => &[], _ => &[] };
                out.extend(data.iter().map(|n| n.to_string()));
            }
        }
        out.sort();
        out.dedup();
        Ok(out)
    }

    /// The number behind `id()`.
    pub fn id_of(&mut self, v: &Val) -> i64 {
        let a = match v {
            Val::Inst(i) => return 0x7f00_0000_0000 + i.id as i64 * 16, Val::Func(f) => return 0x7f00_0000_0000 + f.id as i64 * 16, Val::Gen(f) => return 0x7f00_0000_0000 + f.id as i64 * 16,
            Val::Class(f) => return 0x5500_0000_0000 + f.id as i64 * 16, Val::Other(f) => return 0x7f00_0000_0000 + f.id as i64 * 16,
            Val::Int(n) => return 0x1000_0000 + n.wrapping_mul(32), Val::None => return 0x9000, Val::Bool(b) => return 0x9100 + b.get() as i64 * 32, Val::Ellipsis => return 0x9200, Val::NotImpl => return 0x9300, Val::Unbound => return 0,
            Val::Float(x) => return (x.get().to_bits() >> 8) as i64, Val::NFunc(i) => return 0xa000 + *i as i64 * 16, Val::NMethod(m) => return 0x20_0000 + (m.of() as i64 * 65536 + m.name() as i64) * 16, Val::Module(m) => return 0x30_0000 + *m as i64 * 16,
            Val::Str(x) => Rc::as_ptr(x) as usize, Val::Big(x) => Rc::as_ptr(x) as usize, Val::Bytes(x) => Rc::as_ptr(x) as usize, Val::List(x) => Rc::as_ptr(x) as usize, Val::Tuple(x) => Rc::as_ptr(x) as usize,
            Val::Dict(x) => Rc::as_ptr(x) as usize, Val::Set(x) => Rc::as_ptr(x) as usize, Val::Range(x) => Rc::as_ptr(x) as usize, Val::Slice(x) => Rc::as_ptr(x) as usize, Val::Bound(x) => Rc::as_ptr(x) as usize,
            Val::Iter(x) => Rc::as_ptr(x) as usize, Val::Cell(x) => Rc::as_ptr(x) as usize,
        };
        // addresses differ between runs, so they become small numbers in order of first use
        let n = *self.st.extra_ids.entry(a).or_insert_with(next_id);
        0x7f00_0000_0000 + n as i64 * 16
    }
}

fn drop_later(_: Val) {}
/// The symbol of a builtin exception or type by name.
pub fn class_sym(n: &str) -> Option<Sym> { known(n).filter(|n| is_builtin_class(*n) || matches!(*n, s::IOError | s::EnvironmentError)) }
