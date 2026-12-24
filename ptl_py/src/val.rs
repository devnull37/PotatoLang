//! Runtime values and object layouts.
use crate::ast::K;
use crate::bigint::BigInt;
use crate::comp::{Op, Unit};
use crate::sym::Sym;
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::Arc;

/// Builtin types with native layout or behaviour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Bt {
    Object, Type, None, NotImpl, Ellipsis, Bool, Int, Float, Str, Bytes, ByteArray, List, Tuple, Dict, Set, FrozenSet, Range,
    Slice, Function, Native, NativeMethod, Method, Module, Generator, Coroutine, AsyncGen, Cell, Exc, Property, StaticMethod,
    ClassMethod, Super, Deque, DefaultDict, Pattern, Match, Keys, Values, Items, StringIO, BytesIO, File, Partial, Lru, Hash, Rng,
    MapProxy, Alias, Union, Code, Traceback, Stream, Iter, Enumerate, Zip, Map, Filter, Reversed, Awaitable, WeakRef, Nd, Dtype,
    ItemGetter, AttrGetter, CachedProperty, Date, Handle, Complex, MemoryView,
}
const BTS: [Bt; 69] = [
    Bt::Object, Bt::Type, Bt::None, Bt::NotImpl, Bt::Ellipsis, Bt::Bool, Bt::Int, Bt::Float, Bt::Str, Bt::Bytes,
    Bt::ByteArray, Bt::List, Bt::Tuple, Bt::Dict, Bt::Set, Bt::FrozenSet, Bt::Range, Bt::Slice, Bt::Function, Bt::Native,
    Bt::NativeMethod, Bt::Method, Bt::Module, Bt::Generator, Bt::Coroutine, Bt::AsyncGen, Bt::Cell, Bt::Exc, Bt::Property,
    Bt::StaticMethod, Bt::ClassMethod, Bt::Super, Bt::Deque, Bt::DefaultDict, Bt::Pattern, Bt::Match, Bt::Keys, Bt::Values,
    Bt::Items, Bt::StringIO, Bt::BytesIO, Bt::File, Bt::Partial, Bt::Lru, Bt::Hash, Bt::Rng, Bt::MapProxy, Bt::Alias,
    Bt::Union, Bt::Code, Bt::Traceback, Bt::Stream, Bt::Iter, Bt::Enumerate, Bt::Zip, Bt::Map, Bt::Filter, Bt::Reversed,
    Bt::Awaitable, Bt::WeakRef, Bt::Nd, Bt::Dtype, Bt::ItemGetter, Bt::AttrGetter, Bt::CachedProperty, Bt::Date, Bt::Handle,
    Bt::Complex, Bt::MemoryView,
];
const _: () = { let mut i = 0; while i < BTS.len() { assert!(BTS[i] as usize == i); i += 1 } };


/// A Python value. Every payload is one 64-bit word: the compiler then moves a value in two
/// registers, which makes the whole engine faster. `Flag`, `Real` and `Meth` exist for that.
/// (`repr`: compiled code reads the tag, see `jit::tag`.)
#[repr(u64)]
pub enum Val {
    Unbound,
    None,
    NotImpl,
    Ellipsis,
    Bool(Flag),
    Int(i64),
    Float(Real),
    /// Index in `builtins::FUNCS`.
    NFunc(u64),
    NMethod(Meth),
    /// Index in `State::mods`.
    Module(u64),
    Str(Rc<PStr>),
    Big(Rc<BigInt>),
    Bytes(Rc<Vec<u8>>),
    List(Rc<ListObj>),
    Tuple(Rc<TupObj>),
    Dict(Rc<DictObj>),
    Set(Rc<SetObj>),
    Range(Rc<RangeObj>),
    Slice(Rc<SliceObj>),
    Func(Rc<FuncObj>),
    Bound(Rc<BoundObj>),
    Class(Rc<ClassObj>),
    Inst(Rc<InstObj>),
    Iter(Rc<IterObj>),
    Gen(Rc<GenObj>),
    Cell(Rc<CellObj>),
    Other(Rc<OtherObj>),
}
const _: () = assert!(std::mem::size_of::<Val>() == 16);

/// A `bool` in a 64-bit word.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Flag(u64);
impl Flag {
    pub const T: Flag = Flag(1);
    pub const F: Flag = Flag(0);
    #[inline(always)]
    pub fn new(b: bool) -> Flag { Flag(b as u64) }
    #[inline(always)]
    pub fn get(self) -> bool { self.0 != 0 }
}
/// The bits of an `f64`.
#[derive(Clone, Copy)]
pub struct Real(u64);
impl Real {
    #[inline(always)]
    pub fn new(x: f64) -> Real { Real(x.to_bits()) }
    #[inline(always)]
    pub fn get(self) -> f64 { f64::from_bits(self.0) }
    pub fn from_bits(x: u64) -> Real { Real(x) }
}
/// A method of a built-in type: the type and the name.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Meth(u64);
impl Meth {
    #[inline]
    pub fn new(t: Bt, n: Sym) -> Meth { Meth((t as u64) << 32 | n as u64) }
    #[inline]
    pub fn of(self) -> Bt { BTS[(self.0 >> 32) as usize] }
    #[inline]
    pub fn name(self) -> Sym { self.0 as Sym }
    pub fn from_bits(x: u64) -> Meth { Meth(x) }
}

/// A size as `usize`; one that does not fit (32-bit hosts) is larger than any limit.
pub fn us(n: impl TryInto<usize>) -> usize { n.try_into().unwrap_or(usize::MAX) }

impl Clone for Val {
    #[inline(always)]
    fn clone(&self) -> Val {
        match self {
            Val::Unbound => Val::Unbound, Val::None => Val::None, Val::NotImpl => Val::NotImpl, Val::Ellipsis => Val::Ellipsis,
            Val::Bool(x) => Val::Bool(*x), Val::Int(x) => Val::Int(*x), Val::Float(x) => Val::Float(*x),
            Val::NFunc(x) => Val::NFunc(*x), Val::NMethod(x) => Val::NMethod(*x), Val::Module(x) => Val::Module(*x),
            _ => self.share(),
        }
    }
}
impl Val {
    /// Which exception this is.
    pub fn address(&self) -> usize { match self { Val::Inst(i) => Rc::as_ptr(i) as usize, _ => 0 } }
    /// Another reference to a counted value.
    #[inline(never)]
    fn share(&self) -> Val {
        match self {
            Val::Str(x) => Val::Str(x.clone()), Val::Big(x) => Val::Big(x.clone()), Val::Bytes(x) => Val::Bytes(x.clone()), Val::List(x) => Val::List(x.clone()),
            Val::Tuple(x) => Val::Tuple(x.clone()), Val::Dict(x) => Val::Dict(x.clone()), Val::Set(x) => Val::Set(x.clone()), Val::Range(x) => Val::Range(x.clone()),
            Val::Slice(x) => Val::Slice(x.clone()), Val::Func(x) => Val::Func(x.clone()), Val::Bound(x) => Val::Bound(x.clone()), Val::Class(x) => Val::Class(x.clone()),
            Val::Inst(x) => Val::Inst(x.clone()), Val::Iter(x) => Val::Iter(x.clone()), Val::Gen(x) => Val::Gen(x.clone()), Val::Cell(x) => Val::Cell(x.clone()), Val::Other(x) => Val::Other(x.clone()),
            Val::Unbound | Val::None | Val::NotImpl | Val::Ellipsis | Val::Bool(_) | Val::Int(_) | Val::Float(_) | Val::NFunc(_) | Val::NMethod(_) | Val::Module(_) => Val::Unbound,
        }
    }
    /// The value holds no counted reference: nothing happens when it goes.
    #[inline(always)]
    pub fn plain(&self) -> bool {
        matches!(self, Val::Unbound | Val::None | Val::NotImpl | Val::Ellipsis | Val::Bool(_) | Val::Int(_) | Val::Float(_) | Val::NFunc(_) | Val::NMethod(_) | Val::Module(_))
    }
    /// `*self = v`, without a call when the old value is plain.
    #[inline(always)]
    pub fn put(&mut self, v: Val) {
        let old = std::mem::replace(self, v);
        if old.plain() { std::mem::forget(old) } else { drop(old) }
    }
}
impl Val {
    /// The number of the variant.
    #[inline]
    pub fn tag(&self) -> u8 {
        match self {
            Val::Unbound => 0, Val::None => 1, Val::NotImpl => 2, Val::Ellipsis => 3, Val::Bool(_) => 4, Val::Int(_) => 5, Val::Float(_) => 6, Val::NFunc(_) => 7, Val::NMethod(_) => 8, Val::Module(_) => 9,
            Val::Str(_) => 10, Val::Big(_) => 11, Val::Bytes(_) => 12, Val::List(_) => 13, Val::Tuple(_) => 14, Val::Dict(_) => 15, Val::Set(_) => 16, Val::Range(_) => 17, Val::Slice(_) => 18, Val::Func(_) => 19,
            Val::Bound(_) => 20, Val::Class(_) => 21, Val::Inst(_) => 22, Val::Iter(_) => 23, Val::Gen(_) => 24, Val::Cell(_) => 25, Val::Other(_) => 26,
        }
    }
}
impl Default for Val {
    #[inline]
    fn default() -> Self { Val::Unbound }
}

// ------------------------------------------------------------------------------------- deep drops

type Grave = RefCell<Vec<Box<dyn Any>>>;
thread_local! {
    static DEPTH: Cell<u32> = const { Cell::new(0) };
    static GRAVE: Grave = const { RefCell::new(Vec::new()) };
}
/// Drop `x`, which may own a deep chain of objects, without deep native recursion.
fn bury<T: 'static>(x: T) {
    let d = DEPTH.with(Cell::get);
    if d >= 60 {
        let mut x = Some(x);
        let _ = GRAVE.try_with(|g| { if let Ok(mut g) = g.try_borrow_mut() { g.push(Box::new(x.take())) } });
        return;
    }
    DEPTH.with(|c| c.set(d + 1));
    drop(x);
    if d == 0 {
        while let Ok(Some(b)) = GRAVE.try_with(|g| g.try_borrow_mut().ok().and_then(|mut g| g.pop())) { drop(b) }
    }
    DEPTH.with(|c| c.set(d));
}

// ---------------------------------------------------------------------------------- finalizers

thread_local! {
    /// Garbage that still has code to run (`__del__`, a suspended `finally`), with its VM.
    static FINAL: RefCell<VecDeque<(u32, Val)>> = const { RefCell::new(VecDeque::new()) };
}
thread_local! {
    /// `FINAL` is not empty.
    static WAITING: Cell<bool> = const { Cell::new(false) };
}
fn note_final() { let _ = FINAL.try_with(|q| WAITING.with(|w| w.set(q.try_borrow().is_ok_and(|q| !q.is_empty())))); }
fn queue_final(v: Val) { WAITING.with(|w| w.set(true)); let _ = FINAL.try_with(|q| if let Ok(mut q) = q.try_borrow_mut() { q.push_back((OWNER.with(Cell::get), v)) }); }
/// The next object of the running VM to finalize.
pub fn next_final() -> Option<Val> {
    let me = OWNER.with(Cell::get);
    let v = FINAL.with(|q| { let mut q = q.borrow_mut(); let i = q.iter().position(|x| x.0 == me)?; q.remove(i).map(|x| x.1) });
    note_final();
    v
}
#[inline]
pub fn has_final() -> bool { WAITING.with(Cell::get) }
/// Forget everything that waits for a finalizer.
pub fn forget_finals() { while let Some(x) = FINAL.with(|q| q.borrow_mut().pop_front()) { drop(x) } note_final() }
/// Forget what `vm` had queued.
pub fn clear_final(vm: u32) {
    let all = FINAL.try_with(|q| std::mem::take(&mut *q.borrow_mut())).unwrap_or_default();
    let (gone, keep): (VecDeque<(u32, Val)>, VecDeque<(u32, Val)>) = all.into_iter().partition(|x| x.0 == vm);
    let _ = FINAL.try_with(|q| q.borrow_mut().extend(keep));
    note_final();
    drop(gone);
}

// ------------------------------------------------------------------------------- cycle registry

#[derive(Clone)]
pub enum Tracked { List(Weak<ListObj>), Dict(Weak<DictObj>), Set(Weak<SetObj>), Cell(Weak<CellObj>), Inst(Weak<InstObj>), Class(Weak<ClassObj>), Other(Weak<OtherObj>), Func(Weak<FuncObj>), Gen(Weak<GenObj>) }
#[derive(Default)]
struct Registry { slots: Vec<Option<(u32, Tracked)>>, free: Vec<u32> }
thread_local! {
    static REG: RefCell<Registry> = const { RefCell::new(Registry { slots: Vec::new(), free: Vec::new() }) };
    /// The VM that runs on this thread now (owner of new tracked objects).
    static OWNER: Cell<u32> = const { Cell::new(0) };
    static NEXT_ID: Cell<u32> = const { Cell::new(1) };
}
/// Make `vm` the owner of new objects; returns the previous owner.
pub fn set_owner(vm: u32) -> u32 { OWNER.with(|o| o.replace(vm)) }
/// The counter behind `id()` and default hashes: restarted per VM so runs are deterministic.
pub fn swap_ids(n: u32) -> u32 { NEXT_ID.with(|o| o.replace(n)) }
pub fn next_id() -> u32 { NEXT_ID.with(|c| { let n = c.get(); c.set(n.wrapping_add(1)); n }) }

/// The object registry of this thread. A host that moves a whole state to another thread (while
/// this one waits) moves this with it.
pub struct Local { reg: Registry, owner: u32, next: u32, queue: VecDeque<(u32, Val)> }
pub fn swap_local(l: Option<Local>) -> Local {
    let l = l.unwrap_or(Local { reg: Registry::default(), owner: 0, next: 1, queue: VecDeque::new() });
    let old = Local { reg: REG.with(|r| std::mem::replace(&mut *r.borrow_mut(), l.reg)), owner: OWNER.with(|o| o.replace(l.owner)), next: NEXT_ID.with(|o| o.replace(l.next)), queue: FINAL.with(|q| std::mem::replace(&mut *q.borrow_mut(), l.queue)) };
    note_final();
    old
}
fn track(t: Tracked) -> u32 {
    REG.try_with(|r| {
        let Ok(mut r) = r.try_borrow_mut() else { return 0 };
        let e = Some((OWNER.with(Cell::get), t));
        if let Some(i) = r.free.pop() { r.slots[i as usize] = e; i + 1 } else {
            // the registry outlives the program: its memory must not count for the first one only
            if r.slots.len() == r.slots.capacity() { ptl_rt::sandbox::uncounted(|| { let n = r.slots.len().max(16); r.slots.reserve(n); let n = r.slots.capacity() - r.free.len(); r.free.reserve(n) }) }
            r.slots.push(e);
            r.slots.len() as u32
        }
    }).unwrap_or(0)
}
fn untrack(slot: u32) {
    if slot == 0 { return }
    let _ = REG.try_with(|r| {
        if let Ok(mut r) = r.try_borrow_mut() { if let Some(e) = r.slots.get_mut(slot as usize - 1) { *e = None; r.free.push(slot - 1) } }
    });
}
/// The classes of the running VM, oldest first (built-in classes serve every VM of a thread, so
/// they must not list the classes of others).
pub fn own_classes() -> Vec<Rc<ClassObj>> {
    let me = OWNER.with(Cell::get);
    let mut v: Vec<Rc<ClassObj>> = REG.with(|r| r.borrow().slots.iter().flatten().filter(|e| e.0 == me).filter_map(|e| if let Tracked::Class(c) = &e.1 { c.upgrade() } else { None }).collect());
    v.sort_by_key(|c| c.id);
    v
}
/// Empty every tracked container `vm` still owns, so reference cycles are freed.
pub fn clear_cycles(vm: u32) {
    let list: Vec<Tracked> = REG.with(|r| r.borrow().slots.iter().flatten().filter(|e| e.0 == vm).map(|e| e.1.clone()).collect());
    for t in list {
        match t {
            Tracked::List(w) => if let Some(x) = w.upgrade() { let v = x.v.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v) },
            Tracked::Dict(w) => if let Some(x) = w.upgrade() { let v = x.d.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v); let f = x.factory.try_borrow_mut().map(|mut v| v.take()); drop(f) },
            Tracked::Set(w) => if let Some(x) = w.upgrade() { let v = x.t.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v) },
            Tracked::Cell(w) => if let Some(x) = w.upgrade() { let v = x.v.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v) },
            Tracked::Inst(w) => if let Some(x) = w.upgrade() {
                let v = x.attrs.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v);
                if let Load::Exc(e) = &x.load { let v = e.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v) }
            },
            Tracked::Class(w) => if let Some(x) = w.upgrade() { let v = x.dict.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v); let v = x.cache.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v); let v = x.subs.try_borrow_mut().map(|mut v| std::mem::take(&mut *v)); drop(v) },
            Tracked::Func(w) => if let Some(x) = w.upgrade() { let v = x.attrs.try_borrow_mut().map(|mut v| v.take()); drop(v) },
            Tracked::Gen(w) => if let Some(x) = w.upgrade() { let v = x.frame.try_borrow_mut().map(|mut v| v.take()); drop(v) },
            Tracked::Other(w) => if let Some(x) = w.upgrade() { x.o.clear() },
        }
    }
}

// --------------------------------------------------------------------------------------- strings

pub struct PStr {
    pub s: String,
    hash: Cell<i64>,
    chars: Cell<u32>,
    /// Byte offset of every `MARK`th character of a long non-ASCII text, made when first asked
    /// (boxed twice: one word, so that a string object stays small).
    #[allow(clippy::box_collection)]
    marks: std::cell::OnceCell<Box<Vec<u32>>>,
}
/// Texts from this length on are copied and compared under the eye of the clock (`Vm::toil`).
pub const LONG: usize = 1 << 16;
const UNKNOWN: u32 = u32::MAX;
const MARK: usize = 64;
impl PStr {
    pub fn new(s: String) -> Self { PStr { s, hash: Cell::new(0), chars: Cell::new(UNKNOWN), marks: Default::default() } }
    #[inline]
    pub fn hash(&self) -> i64 {
        let h = self.hash.get();
        if h != 0 { return h }
        let h = str_hash(self.s.as_bytes());
        self.hash.set(h);
        h
    }
    /// Length in characters.
    #[inline]
    pub fn len(&self) -> usize {
        let n = self.chars.get();
        if n != UNKNOWN { return n as usize }
        let n = if self.s.is_ascii() { self.s.len() } else { self.s.chars().count() };
        if n < UNKNOWN as usize { self.chars.set(n as u32) }
        n
    }
    #[inline]
    pub fn ascii(&self) -> bool { self.len() == self.s.len() }
    /// Byte offset of character `i` (or the end).
    pub fn offset(&self, i: usize) -> usize {
        if self.ascii() { return i.min(self.s.len()) }
        let (mut from, mut skip) = (0, i);
        if let Some(marks) = self.marks() {
            if i >= self.len() { return self.s.len() }
            from = marks[i / MARK] as usize;
            skip = i % MARK;
        }
        self.s[from..].char_indices().nth(skip).map_or(self.s.len(), |x| from + x.0)
    }
    /// Character index of byte offset `b`.
    pub fn char_at_byte(&self, b: usize) -> usize {
        if self.ascii() { return b }
        let (mut from, mut before) = (0, 0);
        if let Some(marks) = self.marks() {
            let k = marks.partition_point(|&o| o as usize <= b) - 1;
            from = marks[k] as usize;
            before = k * MARK;
        }
        before + self.s[from..b].chars().count()
    }
    /// Whether `offset` walks no more than a short way, with no index left to make.
    pub fn indexed(&self) -> bool { self.s.len() <= 4 * MARK || self.marks.get().is_some() }
    /// The index of a long text (`None`: walk it).
    fn marks(&self) -> Option<&[u32]> {
        if self.s.len() <= 4 * MARK || self.s.len() >= UNKNOWN as usize { return None }
        Some(self.marks.get_or_init(|| Box::new(self.s.char_indices().step_by(MARK).map(|(b, _)| b as u32).collect())))
    }
    /// Whether a comparison with `t` is over at once: one of them is not long.
    #[inline]
    pub fn brief(&self, t: &PStr) -> bool { self.s.len() < LONG || t.s.len() < LONG }
    /// `self + t`; what is known about `self` stays known.
    pub fn plus(&self, t: &PStr) -> PStr {
        let mut s = String::with_capacity(self.s.len() + t.s.len());
        s.push_str(&self.s);
        let mut r = PStr { s, hash: Cell::new(0), chars: self.chars.clone(), marks: self.marks.clone() };
        r.append(t);
        r
    }
    pub fn append(&mut self, t: &PStr) {
        let (a, b) = (self.chars.get(), t.chars.get());
        self.chars.set(if a != UNKNOWN && b != UNKNOWN { a.saturating_add(b) } else { UNKNOWN });
        self.hash.set(0);
        // an index stays right for the old text: only the new part is added to it
        let marks = self.marks.take().filter(|_| self.s.len() + t.s.len() < UNKNOWN as usize);
        if let Some(mut m) = marks {
            let (at, before) = (self.s.len(), if a != UNKNOWN { a as usize } else { self.s.chars().count() });
            for (k, (p, _)) in t.s.char_indices().enumerate() { if (before + k) % MARK == 0 { m.push((at + p) as u32) } }
            let _ = self.marks.set(m);
        }
        self.s.push_str(&t.s);
    }
}
pub fn str_hash(b: &[u8]) -> i64 {
    if b.is_empty() { return 0 }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325 ^ (b.len() as u64);
    let mut it = b.chunks_exact(8);
    for c in &mut it {
        let w = u64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]);
        h = (h ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        h ^= h >> 29;
    }
    for c in it.remainder() { h = (h ^ u64::from(*c)).wrapping_mul(0x0000_0100_0000_01B3) }
    h = (h ^ (h >> 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    let h = (h ^ (h >> 31)) as i64;
    match h { 0 | -1 => 7, h => h }
}

// ------------------------------------------------------------------------------------- containers

pub struct ListObj { pub v: RefCell<Vec<Val>>, slot: Cell<u32> }
impl ListObj { pub const SLOT: i32 = std::mem::offset_of!(ListObj, slot) as i32; }
impl Drop for ListObj {
    fn drop(&mut self) {
        untrack(self.slot.get());
        let mut v = std::mem::take(self.v.get_mut());
        if !v.iter().any(Val::nests) { return }
        // CPython releases a list from its end, which `__del__` methods can see
        if v.iter().any(|x| matches!(x, Val::Inst(i) if i.class.try_borrow().is_ok_and(|c| c.del.get()))) { v.reverse() }
        bury(v)
    }
}
pub struct TupObj { pub v: Vec<Val> }
impl Drop for TupObj {
    fn drop(&mut self) { if self.v.iter().any(Val::nests) { bury(std::mem::take(&mut self.v)) } }
}
impl std::ops::Deref for TupObj { type Target = [Val]; #[inline] fn deref(&self) -> &[Val] { &self.v } }

pub struct SliceObj { pub a: Val, pub b: Val, pub c: Val }
impl Drop for SliceObj { fn drop(&mut self) { bury((std::mem::take(&mut self.a), std::mem::take(&mut self.b), std::mem::take(&mut self.c))) } }

pub struct RangeObj { pub start: i64, pub stop: i64, pub step: i64 }
impl RangeObj {
    pub fn len(&self) -> i64 {
        let (a, b, s) = (self.start as i128, self.stop as i128, self.step as i128);
        let n = if s > 0 { if a < b { (b - a - 1) / s + 1 } else { 0 } } else if a > b { (a - b - 1) / -s + 1 } else { 0 };
        n.min(i64::MAX as i128) as i64
    }
    pub fn at(&self, i: i64) -> i64 { (self.start as i128 + i as i128 * self.step as i128) as i64 }
}

pub struct CellObj { pub v: RefCell<Val>, slot: Cell<u32> }
impl CellObj {
    pub const SLOT: i32 = std::mem::offset_of!(CellObj, slot) as i32;
    pub fn new(v: Val) -> Rc<CellObj> { Rc::new(CellObj { v: RefCell::new(v), slot: Cell::new(0) }) }
    pub fn note(self: &Rc<Self>, v: &Val) { if v.nests() && self.slot.get() == 0 { self.slot.set(track(Tracked::Cell(Rc::downgrade(self)))) } }
    pub fn set(self: &Rc<Self>, v: Val) {
        self.note(&v);
        let old = std::mem::replace(&mut *self.v.borrow_mut(), v);
        drop(old);
    }
}
impl Drop for CellObj { fn drop(&mut self) { untrack(self.slot.get()); let v = std::mem::take(self.v.get_mut()); if v.nests() { bury(v) } } }

#[derive(Clone)]
pub struct Entry { pub h: i64, pub k: Val, pub v: Val }

/// One step of a loop over pairs.
pub enum Pair { Two(Val, Val), End, Slow }

/// Insertion-ordered hash table. Deleted entries leave `Unbound` keys.
#[derive(Default, Clone)]
pub struct Table {
    pub e: Vec<Entry>,
    index: Vec<u32>,
    pub live: usize,
    /// No live entry is before this one.
    pub first: usize,
    /// No live entry is at or after this one.
    pub end: usize,
    /// Some key is an instance (its `__eq__` may match other types).
    pub odd: bool,
    /// How many entries, holes too, CPython's table has room for: with more it makes a new one
    /// without holes. (An iterator that is on its way sees the difference.)
    room: usize,
}
const EMPTY: u32 = u32::MAX;
const SMALL: usize = 8;
pub enum Look { Found(usize), Missing, Ask(usize) }

fn mix(h: i64) -> usize { let h = (h as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15); (h ^ (h >> 32)) as usize }

impl Table {
    /// Find `k`. `skip`: entries with an equal hash already known to differ.
    #[inline]
    pub fn find(&self, h: i64, k: &Val, skip: &[usize]) -> Look {
        if self.index.is_empty() {
            for (i, e) in self.e.iter().enumerate() {
                if e.h == h && !matches!(e.k, Val::Unbound) {
                    match key_eq(&e.k, k) {
                        Some(true) => return Look::Found(i),
                        Some(false) => {}
                        None => if !skip.contains(&i) { return Look::Ask(i) },
                    }
                }
            }
            return Look::Missing;
        }
        let mask = self.index.len() - 1;
        let mut p = mix(h) & mask;
        loop {
            let i = self.index[p];
            if i == EMPTY { return Look::Missing }
            let e = &self.e[i as usize];
            if e.h == h && !matches!(e.k, Val::Unbound) {
                match key_eq(&e.k, k) {
                    Some(true) => return Look::Found(i as usize),
                    Some(false) => {}
                    None => if !skip.contains(&(i as usize)) { return Look::Ask(i as usize) },
                }
            }
            p = (p + 1) & mask;
        }
    }
    /// Find a string key.
    #[inline]
    pub fn find_str(&self, h: i64, k: &str) -> Option<usize> {
        let hit = |e: &Entry| e.h == h && matches!(&e.k, Val::Str(x) if x.s == k);
        if self.index.is_empty() { return self.e.iter().position(hit) }
        let mask = self.index.len() - 1;
        let mut p = mix(h) & mask;
        loop {
            let i = self.index[p];
            if i == EMPTY { return None }
            if hit(&self.e[i as usize]) { return Some(i as usize) }
            p = (p + 1) & mask;
        }
    }
    /// Add a key known to be missing.
    pub fn push(&mut self, h: i64, k: Val, v: Val) {
        if self.e.len() >= self.room.max(5) {
            let n = 1usize << (usize::BITS - ((self.live * 3 | 8) - 1).leading_zeros());
            self.room = n * 2 / 3;
            self.compact();
        }
        let i = self.e.len();
        if k.asks(0) { self.odd = true }
        self.e.push(Entry { h, k, v });
        self.end = i + 1;
        self.live += 1;
        if self.index.is_empty() {
            if i >= SMALL { self.rebuild() }
        } else if (i + 1) * 3 > self.index.len() * 2 { self.compact(); self.rebuild() } else { self.link(h, i) }
    }
    fn link(&mut self, h: i64, i: usize) {
        let mask = self.index.len() - 1;
        let mut p = mix(h) & mask;
        while self.index[p] != EMPTY { p = (p + 1) & mask }
        self.index[p] = i as u32;
    }
    fn rebuild(&mut self) {
        if self.e.len() < SMALL { self.index.clear(); return }
        let n = (self.e.len() * 3).next_power_of_two();
        self.index.clear();
        self.index.resize(n, EMPTY);
        for i in 0..self.e.len() { if !matches!(self.e[i].k, Val::Unbound) { let h = self.e[i].h; self.link(h, i) } }
    }
    /// A copy without the holes of deleted entries.
    pub fn compacted(&self) -> Table { let mut t = self.clone(); t.compact(); t }
    fn compact(&mut self) {
        if self.live == self.e.len() { return }
        self.e.retain(|e| !matches!(e.k, Val::Unbound));
        self.first = 0;
        self.end = self.e.len();
        self.rebuild();
    }
    pub fn remove(&mut self, i: usize) -> (Val, Val) {
        let e = &mut self.e[i];
        let k = std::mem::take(&mut e.k);
        let v = std::mem::take(&mut e.v);
        self.live -= 1;
        if self.live == 0 && self.e.len() > SMALL { self.e.clear(); self.index.clear(); self.first = 0 }
        self.end = self.end.min(self.e.len());
        while self.end > 0 && matches!(self.e[self.end - 1].k, Val::Unbound) { self.end -= 1 }
        while self.first < self.e.len() && matches!(self.e[self.first].k, Val::Unbound) { self.first += 1 }
        (k, v)
    }
    /// After `popitem`: the places at the end are free again.
    pub fn trim(&mut self) { if self.index.is_empty() { self.e.truncate(self.end); self.first = self.first.min(self.end) } }
    /// The next live entry at or after `i`.
    #[inline]
    pub fn next(&self, mut i: usize) -> Option<usize> {
        if i < self.first { i = self.first }
        while i < self.e.len() { if !matches!(self.e[i].k, Val::Unbound) { return Some(i) } i += 1 }
        None
    }
    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &Entry> { self.e.iter().filter(|e| !matches!(e.k, Val::Unbound)) }
    pub fn get_str(&self, k: &str) -> Option<&Val> { self.find_str(str_hash(k.as_bytes()), k).map(|i| &self.e[i].v) }
    pub fn set_str(&mut self, k: &str, v: Val) {
        let h = str_hash(k.as_bytes());
        match self.find_str(h, k) { Some(i) => self.e[i].v = v, None => self.push(h, Val::str(k), v) }
    }
    pub fn del_str(&mut self, k: &str) -> Option<Val> { self.find_str(str_hash(k.as_bytes()), k).map(|i| self.remove(i).1) }
}

pub struct DictObj { pub d: RefCell<Table>, pub factory: RefCell<Option<Val>>, pub isdefault: bool, /// The `globals()` of a module: a change is a change of its names.
    pub names: Cell<bool>, slot: Cell<u32> }
impl DictObj {
    pub fn new(t: Table) -> Rc<DictObj> { Rc::new(DictObj { d: RefCell::new(t), factory: RefCell::new(None), isdefault: false, names: Cell::new(false), slot: Cell::new(0) }) }
    pub fn with_factory(t: Table, f: Option<Val>) -> Rc<DictObj> { Rc::new(DictObj { d: RefCell::new(t), factory: RefCell::new(f), isdefault: true, names: Cell::new(false), slot: Cell::new(0) }) }
    #[inline]
    pub fn note(self: &Rc<Self>, v: &Val) { if v.nests() && self.slot.get() == 0 { self.slot.set(track(Tracked::Dict(Rc::downgrade(self)))) } }
}
impl Drop for DictObj {
    fn drop(&mut self) {
        untrack(self.slot.get());
        let t = std::mem::take(self.d.get_mut());
        if t.e.iter().any(|e| e.v.nests() || e.k.nests()) { bury(t.e) }
    }
}

/// CPython's set table (same probing, so small sets iterate in the same order).
#[derive(Default, Clone)]
pub struct SetTable { pub t: Vec<(i64, Val)>, /// Some key may need user code to compare.
    pub odd: bool, fill: usize, pub used: usize, finger: usize }
const PROBES: usize = 9;
impl SetTable {
    fn mask(&self) -> usize { self.t.len().max(8) - 1 }
    pub fn find(&self, h: i64, k: &Val, skip: &[usize]) -> Look {
        if self.used == 0 { return Look::Missing }
        let mask = self.mask();
        let mut perturb = h as u64;
        let mut i = h as usize & mask;
        loop {
            let probes = if i + PROBES <= mask { PROBES } else { 0 };
            for j in i..=i + probes {
                let (eh, ek) = &self.t[j];
                if *eh != h { if matches!(ek, Val::Unbound) { return Look::Missing } continue }
                match (ek, k) {
                    (Val::Int(a), Val::Int(b)) => if a == b { return Look::Found(j) },
                    (Val::Unbound, _) => return Look::Missing,
                    (Val::Ellipsis, _) if h == i64::MIN => {}
                    _ => match key_eq(ek, k) {
                        Some(true) => return Look::Found(j),
                        Some(false) => {}
                        None => if !skip.contains(&j) { return Look::Ask(j) },
                    }
                }
            }
            perturb >>= 5;
            i = i.wrapping_mul(5).wrapping_add(1).wrapping_add(perturb as usize) & mask;
        }
    }
    fn place(&mut self, h: i64, k: Val) {
        let mask = self.mask();
        let mut perturb = h as u64;
        let mut i = h as usize & mask;
        loop {
            let probes = if i + PROBES <= mask { PROBES } else { 0 };
            for j in i..=i + probes { if matches!(self.t[j].1, Val::Unbound) { self.t[j] = (h, k); return } }
            perturb >>= 5;
            i = i.wrapping_mul(5).wrapping_add(1).wrapping_add(perturb as usize) & mask;
        }
    }
    /// The slot of a removed key that a new key takes: the last one on its way to a free slot.
    fn dead_slot(&self, h: i64) -> Option<usize> {
        let mask = self.mask();
        let (mut perturb, mut i, mut dead) = (h as u64, h as usize & mask, None);
        loop {
            let probes = if i + PROBES <= mask { PROBES } else { 0 };
            for j in i..=i + probes { match &self.t[j] { (_, Val::Unbound) => return dead, (i64::MIN, Val::Ellipsis) => dead = Some(j), _ => {} } }
            perturb >>= 5;
            i = i.wrapping_mul(5).wrapping_add(1).wrapping_add(perturb as usize) & mask;
        }
    }
    /// Add a key known to be missing.
    pub fn push(&mut self, h: i64, k: Val) {
        if self.t.is_empty() { self.t.resize_with(8, || (0, Val::Unbound)) }
        if k.asks(0) { self.odd = true }
        self.used += 1;
        if self.fill >= self.used { if let Some(j) = self.dead_slot(h) { self.t[j] = (h, k); return } }
        self.place(h, k);
        self.fill += 1;
        if self.fill * 5 >= self.mask() * 3 { self.resize(if self.used > 50_000 { self.used * 2 } else { self.used * 4 }) }
    }
    pub fn resize(&mut self, min: usize) {
        let mut n = 8;
        while n <= min { n <<= 1 }
        let old = std::mem::replace(&mut self.t, std::iter::repeat_with(|| (0, Val::Unbound)).take(n).collect());
        self.fill = self.used;
        for (h, k) in old { if !is_hole(h, &k) { self.place(h, k) } }
    }
    /// After the removal of many keys: a new table when more than a quarter of the slots are dead.
    pub fn clean(&mut self) { if self.fill - self.used > self.mask() / 4 { self.resize(if self.used > 50_000 { self.used * 2 } else { self.used * 4 }) } }
    /// Nothing was ever put in the table.
    pub fn fresh(&self) -> bool { self.fill == 0 && self.t.len() <= 8 }
    /// Make room before merging `n` more items (as CPython does for sets).
    pub fn presize(&mut self, n: usize) { if (self.fill + n) * 5 >= self.mask() * 3 { self.resize((self.used + n) * 2) } }
    pub fn copy_of(o: &SetTable) -> SetTable {
        let mut r = SetTable { odd: o.odd, ..SetTable::default() };
        r.presize(o.used);
        if r.t.is_empty() { r.t.resize_with(8, || (0, Val::Unbound)) }
        if o.t.len() == r.t.len() && o.fill == o.used { return SetTable { finger: 0, ..o.clone() } }
        for (h, k) in o.iter() { r.place(*h, k.clone()); r.fill += 1; r.used += 1 }
        r
    }
    pub fn remove(&mut self, i: usize) -> Val {
        self.used -= 1;
        std::mem::replace(&mut self.t[i], (i64::MIN, Val::Ellipsis)).1
    }
    pub fn iter(&self) -> impl Iterator<Item = &(i64, Val)> { self.t.iter().filter(|(h, k)| !is_hole(*h, k)) }
    pub fn next(&self, mut i: usize) -> Option<usize> {
        while i < self.t.len() { if !is_hole(self.t[i].0, &self.t[i].1) { return Some(i) } i += 1 }
        None
    }
    pub fn pop(&mut self) -> Option<Val> {
        if self.used == 0 { return None }
        let mut i = self.finger & self.mask();
        while is_hole(self.t[i].0, &self.t[i].1) { i += 1; if i > self.mask() { i = 0 } }
        self.finger = i + 1;
        Some(self.remove(i))
    }
}
fn is_hole(h: i64, k: &Val) -> bool { matches!(k, Val::Unbound) || (h == i64::MIN && matches!(k, Val::Ellipsis)) }

pub struct SetObj { pub t: RefCell<SetTable>, pub frozen: bool, slot: Cell<u32> }
impl SetObj {
    pub fn new(t: SetTable, frozen: bool) -> Rc<SetObj> { Rc::new(SetObj { t: RefCell::new(t), frozen, slot: Cell::new(0) }) }
    pub fn note(self: &Rc<Self>, v: &Val) { if v.nests() && self.slot.get() == 0 { self.slot.set(track(Tracked::Set(Rc::downgrade(self)))) } }
}
impl Drop for SetObj { fn drop(&mut self) { untrack(self.slot.get()); let t = std::mem::take(self.t.get_mut()); if t.t.iter().any(|e| e.1.nests()) { bury(t.t) } } }

impl Val {
    /// Whether a comparison with this key may need user code.
    #[inline]
    pub fn asks(&self, deep: u32) -> bool {
        match self {
            Val::Str(_) | Val::Int(_) | Val::None | Val::NotImpl | Val::Ellipsis | Val::Bool(_) | Val::Float(_) | Val::Bytes(_) | Val::Big(_) | Val::Range(_) | Val::Func(_) | Val::NFunc(_) => false,
            Val::Tuple(t) => deep > 3 || t.iter().any(|x| x.asks(deep + 1)),
            _ => true,
        }
    }
}
/// Equality of two keys when it needs no user code (`None`: the VM must decide).
#[inline]
pub fn key_eq(a: &Val, b: &Val) -> Option<bool> {
    Some(match (a, b) {
        (Val::Str(a), Val::Str(b)) => Rc::ptr_eq(a, b) || a.s == b.s,
        (Val::Int(a), Val::Int(b)) => a == b,
        (Val::Inst(a), Val::Inst(b)) if Rc::ptr_eq(a, b) => true,
        (Val::Inst(_), _) | (_, Val::Inst(_)) => return None,
        _ => return key_eq_slow(a, b, 0),
    })
}
fn key_eq_slow(a: &Val, b: &Val, depth: u32) -> Option<bool> {
    if a.is(b) { return Some(true) }
    if depth > 50 { return None }
    Some(match (a, b) {
        (Val::Inst(_), _) | (_, Val::Inst(_)) => return None,
        (Val::Str(a), Val::Str(b)) => a.s == b.s,
        (Val::Bytes(a), Val::Bytes(b)) => a == b,
        (Val::Big(a), Val::Big(b)) => a == b,
        (Val::Tuple(a), Val::Tuple(b)) => {
            if a.len() != b.len() { return Some(false) }
            for (x, y) in a.iter().zip(b.iter()) { if !key_eq_slow(x, y, depth + 1)? { return Some(false) } }
            true
        }
        _ => match (a.num(), b.num()) {
            (Some(x), Some(y)) => num_eq(&x, &y),
            _ => {
                let plain = |v: &Val| matches!(v, Val::None | Val::NotImpl | Val::Ellipsis | Val::Bool(_) | Val::Int(_) | Val::Float(_) | Val::Str(_) | Val::Bytes(_) | Val::Big(_) | Val::Class(_) | Val::Func(_) | Val::NFunc(_) | Val::Module(_) | Val::Gen(_) | Val::Iter(_));
                let view = |v: &Val| matches!(v, Val::Other(o) if matches!(o.o, Other::Memory(_)));
                if (plain(a) || plain(b)) && !view(a) && !view(b) { matches!((a, b), (Val::NFunc(x), Val::NFunc(y)) if x == y) } else { return None }
            }
        },
    })
}

/// A number seen through bool/int/float.
pub enum Num<'a> { I(i64), F(f64), B(&'a BigInt) }
pub fn num_eq(a: &Num, b: &Num) -> bool {
    match (a, b) {
        (Num::I(a), Num::I(b)) => a == b,
        (Num::F(a), Num::F(b)) => a == b,
        (Num::B(a), Num::B(b)) => a == b,
        (Num::I(i), Num::F(f)) | (Num::F(f), Num::I(i)) => int_float_cmp(*i, *f) == Some(std::cmp::Ordering::Equal),
        (Num::B(b), Num::F(f)) | (Num::F(f), Num::B(b)) => b.cmp_f64(*f) == Some(std::cmp::Ordering::Equal),
        _ => false,
    }
}
pub fn int_float_cmp(i: i64, f: f64) -> Option<std::cmp::Ordering> {
    if i.unsigned_abs() < (1 << 53) { return (i as f64).partial_cmp(&f) }
    BigInt::from_i64(i).cmp_f64(f)
}

// -------------------------------------------------------------------------------------- functions

pub type CodeSet = Rc<RefCell<Vec<Option<Rc<CodeRt>>>>>;
/// Code of one unit bound to a module, with its constants as values.
pub struct CodeRt {
    pub unit: Arc<Unit>,
    pub idx: usize,
    pub module: u32,
    pub consts: Rc<[Val]>,
    /// Attribute position seen last per instruction (only a guess, so copies of a state share it).
    pub hints: Rc<[Cell<u8>]>,
    /// Lazily made code objects of the same unit.
    pub siblings: CodeSet,
    /// Work done in loops and calls of this code, about in instructions.
    pub heat: Cell<i32>,
    /// Machine code for a generator: its unit, plus one (0: none).
    pub gen_unit: Cell<u32>,
    /// What the compiler knows about it, once it is hot.
    pub prof: crate::jit::ProfCell,
}
impl CodeRt {
    #[inline]
    pub fn code(&self) -> &crate::comp::Code { &self.unit.codes[self.idx] }
    #[inline]
    pub fn ops(&self) -> &[Op] { &self.unit.codes[self.idx].ops }
    /// The same code for another state: nothing is known about it yet.
    pub fn anew(&self, siblings: CodeSet) -> CodeRt { CodeRt { unit: self.unit.clone(), idx: self.idx, module: self.module, consts: self.consts.clone(), hints: self.hints.clone(), siblings, gen_unit: Default::default(), heat: Cell::new(crate::jit::warm()), prof: Default::default() } }
}
pub fn const_val(k: &K) -> Val {
    match k {
        K::None => Val::None, K::Bool(b) => Val::bool(*b), K::Int(n) => Val::Int(*n), K::Float(f) => Val::float(*f), K::Imag(f) => Val::other(Other::Complex(0.0, *f)), K::Big(b) => Val::big(b.clone()),
        K::Str(t) => Val::str(t), K::Bytes(b) => Val::Bytes(Rc::new(b.clone())), K::Ellipsis => Val::Ellipsis, K::Tuple(xs) => Val::tuple(xs.iter().map(const_val).collect()),
    }
}

pub struct FuncObj {
    pub code: Rc<CodeRt>,
    pub defaults: RefCell<Vec<Val>>,
    pub kwdefaults: RefCell<Option<Rc<DictObj>>>,
    pub closure: Vec<Rc<CellObj>>,
    pub attrs: RefCell<Option<Rc<DictObj>>>,
    /// `__annotations__`, once made or assigned (not part of `__dict__`).
    pub ann: RefCell<Val>,
    /// Overridden `__name__` / `__qualname__` / `__doc__` live in `attrs`.
    pub id: u32,
    slot: Cell<u32>,
}
impl FuncObj {
    pub fn new(code: Rc<CodeRt>, defaults: Vec<Val>, kwdefaults: Option<Rc<DictObj>>, closure: Vec<Rc<CellObj>>) -> Rc<FuncObj> {
        Rc::new(FuncObj { code, defaults: RefCell::new(defaults), kwdefaults: RefCell::new(kwdefaults), closure, attrs: RefCell::new(None), ann: RefCell::new(Val::Unbound), id: next_id(), slot: Cell::new(0) })
    }
    pub fn dict(self: &Rc<Self>) -> Rc<DictObj> {
        if self.slot.get() == 0 { self.slot.set(track(Tracked::Func(Rc::downgrade(self)))) }
        self.attrs.borrow_mut().get_or_insert_with(|| DictObj::new(Table::default())).clone()
    }
}
impl Drop for FuncObj {
    fn drop(&mut self) {
        untrack(self.slot.get());
        bury((std::mem::take(self.defaults.get_mut()), std::mem::take(&mut self.closure), self.attrs.get_mut().take(), std::mem::take(self.ann.get_mut())));
    }
}

pub struct BoundObj { pub f: Val, pub me: Val }
impl Drop for BoundObj { fn drop(&mut self) { bury((std::mem::take(&mut self.f), std::mem::take(&mut self.me))) } }

// ----------------------------------------------------------------------------- classes, instances

/// Attribute storage: a short vector, or a real dict once `__dict__` was taken or it grew.
pub enum Attrs { Vec(Vec<(Sym, Val)>), Dict(Rc<DictObj>) }
impl Default for Attrs { fn default() -> Self { Attrs::Vec(Vec::new()) } }

#[derive(Default, Clone, Copy)]
pub struct ClassFlags {
    pub getattr: bool, pub getattribute: bool, pub setattr: bool, pub delattr: bool, pub slots: bool,
    pub eq: bool, pub hash: bool, pub unhashable: bool, pub abstract_: bool,
    /// Names (modulo 64, one bit each) that a property or another data descriptor of the class
    /// may handle: an instance attribute does not hide those. All bits with `__getattribute__`.
    pub desc: u64,
    /// `__new__` / `__init__` come from Python code.
    pub new: bool, pub init: bool,
}

pub struct ClassObj {
    pub name: RefCell<Rc<PStr>>,
    /// Sym of a builtin class (0 for user classes).
    pub sym: Sym,
    /// Layout: what instances hold natively.
    pub native: Bt,
    /// A builtin (immutable) type.
    pub builtin: bool,
    pub bases: Vec<Rc<ClassObj>>,
    /// Linearisation without the class itself.
    pub mro: Vec<Rc<ClassObj>>,
    pub dict: RefCell<HashMap<Sym, Val, SymHash>>,
    /// Definition order of `dict`.
    pub order: RefCell<Vec<Sym>>,
    pub meta: Option<Rc<ClassObj>>,
    pub flags: Cell<ClassFlags>,
    pub subs: RefCell<Vec<Weak<ClassObj>>>,
    /// Lookup results over the MRO, valid for one global class version.
    pub cache: RefCell<HashMap<Sym, Option<Val>, SymHash>>,
    pub cache_ver: Cell<u32>,
    pub id: u32,
    pub slot: Cell<u32>,
    /// Set when the class has `__del__`: a dropped instance is queued.
    pub del: Cell<bool>,
    /// Shape of a new instance (0: none yet).
    pub root: Cell<u32>,
    /// The most attributes that an instance had so far.
    pub most: Cell<u32>,
}
#[derive(Clone, Copy, Default)]
pub struct SymHash;
pub struct SymHasher(u64);
impl std::hash::BuildHasher for SymHash { type Hasher = SymHasher; fn build_hasher(&self) -> SymHasher { SymHasher(0) } }
impl std::hash::Hasher for SymHasher {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, b: &[u8]) { for x in b { self.0 = (self.0 ^ u64::from(*x)).wrapping_mul(0x0100_0000_01B3) } }
    #[inline]
    fn write_u64(&mut self, n: u64) { self.0 = (self.0.rotate_left(5) ^ n).wrapping_mul(0x9E37_79B9_7F4A_7C15) }
    #[inline]
    fn write_u32(&mut self, n: u32) { self.write_u64(u64::from(n)) }
    #[inline]
    fn write_u16(&mut self, n: u16) { self.write_u64(u64::from(n)) }
    #[inline]
    fn write_usize(&mut self, n: usize) { self.write_u64(n as u64) }
    #[inline]
    fn write_isize(&mut self, n: isize) { self.write_u64(n as u64) }
}
/// Maps with small number keys that the engine makes itself, never values of the program.
pub type FastMap<K, V> = std::collections::HashMap<K, V, SymHash>;
pub type FastSet<K> = std::collections::HashSet<K, SymHash>;
/// The same for addresses, whose low bits are all equal.
#[derive(Clone, Copy, Default)]
pub struct AddrHash;
pub struct AddrHasher(u64);
impl std::hash::BuildHasher for AddrHash { type Hasher = AddrHasher; fn build_hasher(&self) -> AddrHasher { AddrHasher(0) } }
impl std::hash::Hasher for AddrHasher {
    fn finish(&self) -> u64 { self.0 }
    fn write(&mut self, b: &[u8]) { for x in b { self.write_usize(usize::from(*x)) } }
    #[inline]
    fn write_usize(&mut self, n: usize) { let h = (self.0 ^ n as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15); self.0 = h ^ (h >> 32) }
}
pub type AddrMap<V> = std::collections::HashMap<usize, V, AddrHash>;
impl ClassObj {
    pub fn track(self: &Rc<Self>) { if self.slot.get() == 0 { self.slot.set(track(Tracked::Class(Rc::downgrade(self)))) } }
    pub fn is_sub(self: &Rc<Self>, o: &Rc<ClassObj>) -> bool { Rc::ptr_eq(self, o) || self.mro.iter().any(|c| Rc::ptr_eq(c, o)) }
    pub fn is_exc(&self) -> bool { self.native == Bt::Exc }
    /// Instances of this class and of its subclasses run `__del__`.
    pub fn arm_del(self: &Rc<Self>) {
        let mut todo = vec![self.clone()];
        while let Some(c) = todo.pop() {
            if c.del.replace(true) { continue }
            todo.extend(c.subs.borrow().iter().filter_map(|w| w.upgrade()));
        }
    }
}
impl Drop for ClassObj { fn drop(&mut self) { untrack(self.slot.get()); bury((std::mem::take(self.dict.get_mut()), std::mem::take(self.cache.get_mut()))) } }

#[derive(Default)]
pub struct ExcData {
    pub args: Vec<Val>,
    pub cause: Option<Val>,
    pub context: Option<Val>,
    pub suppress: bool,
    /// (function, line, module) from the raise point outwards.
    pub tb: Vec<(Rc<PStr>, u32, u32)>,
}
/// What an instance holds besides its attributes.
pub enum Load { None, Val(Val), Exc(RefCell<ExcData>) }

pub struct InstObj { pub class: RefCell<Rc<ClassObj>>, pub attrs: RefCell<Attrs>, pub load: Load, pub id: u32, slot: Cell<u32>, /// `__del__` ran or is queued.
    pub fin: Cell<bool>, /// See `shape`; 0: not known.
    pub shape: Cell<u32> }
impl InstObj {
    pub const SLOT: i32 = std::mem::offset_of!(InstObj, slot) as i32;
    pub fn new(class: Rc<ClassObj>, load: Load) -> Rc<InstObj> { let n = class.most.get() as usize; Self::with(class, Attrs::Vec(Vec::with_capacity(n)), load) }
    pub fn with(class: Rc<ClassObj>, attrs: Attrs, load: Load) -> Rc<InstObj> {
        let shape = Cell::new(if matches!(&attrs, Attrs::Vec(v) if v.is_empty()) { class.root.get() } else { 0 });
        Rc::new(InstObj { class: RefCell::new(class), attrs: RefCell::new(attrs), load, id: next_id(), slot: Cell::new(0), fin: Cell::new(false), shape })
    }
    #[inline]
    pub fn note(self: &Rc<Self>, v: &Val) { if v.nests() && self.slot.get() == 0 { self.slot.set(track(Tracked::Inst(Rc::downgrade(self)))) } }
    pub fn cls(&self) -> Rc<ClassObj> { self.class.borrow().clone() }
    pub fn untracked(&self) -> bool { self.slot.get() == 0 }
}
impl InstObj {
    /// The last reference went but `__del__` has not run: queue the same object under a new one.
    fn revive(&mut self) {
        let o = Rc::new(InstObj { class: RefCell::new(self.class.get_mut().clone()), attrs: RefCell::new(std::mem::take(self.attrs.get_mut())), load: std::mem::replace(&mut self.load, Load::None), id: self.id, slot: Cell::new(0), fin: Cell::new(true), shape: Cell::new(0) });
        o.slot.set(track(Tracked::Inst(Rc::downgrade(&o))));
        queue_final(Val::Inst(o));
    }
}
impl Drop for InstObj {
    fn drop(&mut self) {
        untrack(self.slot.get());
        if self.class.get_mut().del.get() && !self.fin.get() { return self.revive() }
        let a = std::mem::take(self.attrs.get_mut());
        let deep = match &a { Attrs::Vec(v) => v.iter().any(|x| x.1.nests()), Attrs::Dict(_) => true };
        let l = std::mem::replace(&mut self.load, Load::None);
        if deep || !matches!(l, Load::None) { bury((a, l)) }
    }
}

// -------------------------------------------------------------------------- generators, iterators

/// A suspended or running activation. Its registers may outnumber those its code uses.
pub struct Frame {
    pub code: Rc<CodeRt>,
    pub regs: Vec<Val>,
    pub pc: usize,
    /// Exceptions being handled, innermost last.
    pub excs: Vec<Val>,
    pub ret: Ret,
    pub gen: Option<Rc<GenObj>>,
    /// Class bodies: the namespace.
    pub ns: Option<Rc<DictObj>>,
    /// Value sent into a delegation (`yield from`) that this generator is suspended in.
    pub sent: Val,
    /// Exception to raise when the frame starts to run.
    pub throw: Option<Val>,
}
/// Where the result of a frame goes.
#[derive(Clone)]
pub enum Ret {
    /// Back to native code.
    Entry,
    Reg(u16),
    /// `__init__` of an instance made by a call: the instance is the result.
    Init(u16, Val),
    /// The method of an operator (machine code called it): the caller's instruction gets the answer.
    Op,
    /// A generator that a `for` loop drives: item register and exit.
    For(u16, u32),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum GenState { New, Suspended, Running, Done }
pub struct GenObj {
    pub frame: RefCell<Option<Box<Frame>>>,
    pub state: Cell<GenState>,
    pub code: Rc<CodeRt>,
    pub kind: Bt,
    pub id: u32,
    /// The suspended instruction is a delegation (`yield from`, `await`).
    pub sub: Cell<bool>,
    slot: Cell<u32>,
    /// Already queued for `close()`.
    pub fin: Cell<bool>,
}
impl GenObj {
    pub fn new(frame: Box<Frame>, kind: Bt) -> Rc<GenObj> {
        let g = Rc::new(GenObj { code: frame.code.clone(), frame: RefCell::new(Some(frame)), state: Cell::new(GenState::New), kind, id: next_id(), sub: Cell::new(false), slot: Cell::new(0), fin: Cell::new(false) });
        g.slot.set(track(Tracked::Gen(Rc::downgrade(&g))));
        g
    }
}
impl GenObj {
    /// The same generator without its frame.
    pub fn shell(&self, code: Rc<CodeRt>) -> Rc<GenObj> {
        let g = Rc::new(GenObj { code, frame: RefCell::new(None), state: self.state.clone(), kind: self.kind, id: self.id, sub: self.sub.clone(), slot: Cell::new(0), fin: self.fin.clone() });
        g.slot.set(track(Tracked::Gen(Rc::downgrade(&g))));
        g
    }
}
impl Drop for GenObj {
    fn drop(&mut self) {
        untrack(self.slot.get());
        let Some(f) = self.frame.get_mut().take() else { return };
        // dropped inside `try` or `with`: it is closed, so that its exits run
        let at = f.pc.saturating_sub(1) as u32;
        if self.state.get() != GenState::Suspended || self.fin.get() || !f.code.unit.finalize || !f.code.code().handlers.iter().any(|h| h.start <= at && at < h.end) { return bury(f) }
        let g = self.shell(self.code.clone());
        g.fin.set(true);
        *g.frame.borrow_mut() = Some(f);
        queue_final(Val::Gen(g));
    }
}

#[repr(u64)]
pub enum It {
    Done,
    List(Rc<ListObj>, usize),
    ListRev(Rc<ListObj>, usize),
    Tuple(Rc<TupObj>, usize),
    Str(Rc<PStr>, usize),
    Bytes(Rc<Vec<u8>>, usize),
    ByteArray(Rc<OtherObj>, usize),
    Range(i64, i64, i64),
    /// dict, position, kind (keys/values/items), live entries at the start
    /// (dict, place, what, its size at the start, items still to come)
    Dict(Rc<DictObj>, usize, Bt, usize, usize),
    DictRev(Rc<DictObj>, usize, Bt, usize),
    Set(Rc<SetObj>, usize, usize),
    Deque(Rc<OtherObj>, usize, usize),
    DequeRev(Rc<OtherObj>, usize, usize),
    Enumerate(Val, i64),
    /// The same past the range of an i64.
    EnumBig(Val, BigInt),
    Zip(Vec<Val>, bool),
    Map(Val, Vec<Val>),
    Filter(Val, Val),
    /// `iter(f, sentinel)`
    Call(Val, Val),
    Index(Val, i64),
    IndexRev(Val, i64),
    Vals(std::vec::IntoIter<Val>),
    Finditer(Rc<OtherObj>, Rc<PStr>, usize, bool, usize),
    Lines(Rc<OtherObj>),
    // itertools
    Count(Val, Val),
    Cycle(Val, Vec<Val>, usize),
    Repeat(Val, i64),
    Chain(Val, Option<Val>),
    ISlice(Val, i64, i64, i64, i64),
    TakeWhile(Val, Val, bool),
    DropWhile(Val, Val, bool),
    Accumulate(Val, Val, Val),
    Pairwise(Val, Val),
    StarMap(Val, Val),
    FilterFalse(Val, Val),
    Compress(Val, Val),
    ZipLongest(Vec<Val>, Val),
    /// pools, indices, state (0 new, 1 running, 2 done)
    Product(Vec<Rc<TupObj>>, Vec<usize>, u8),
    Perms(Rc<TupObj>, Vec<usize>, Vec<usize>, usize, u8),
    /// pool, indices, state, with replacement
    Combs(Rc<TupObj>, Vec<usize>, u8, bool),
    Tee(Rc<TeeObj>, usize),
}
pub struct TeeObj { pub it: Val, pub buf: RefCell<VecDeque<Val>>, pub base: Cell<usize> }
pub struct IterObj { pub k: RefCell<It>, pub t: Bt, pub name: &'static str }
impl It { pub const LIST: u64 = 1; pub const TUPLE: u64 = 3; pub const RANGE: u64 = 7; }
impl Drop for IterObj { fn drop(&mut self) { bury(std::mem::replace(self.k.get_mut(), It::Done)) } }

// ---------------------------------------------------------------------------------------- the rest

pub struct MatchObj { pub re: Rc<OtherObj>, pub text: Rc<PStr>, pub caps: Vec<usize>, pub last: usize, pub pos: usize, pub end: usize }
pub struct FileObj { pub path: String, /// The path from the virtual files on (see `mods::local`).
    pub at: String, pub mode: String, pub binary: bool, pub data: Vec<u8>, pub pos: usize, pub writable: bool, pub readable: bool, pub append: bool, pub closed: bool, pub dirty: bool, pub any_newline: bool,
    /// Name and error handler of a text file that is not UTF-8 on disk (`data` is UTF-8).
    pub encoding: Option<Rc<(String, String)>> }

/// `memoryview`: a window on a bytes or bytearray object.
#[derive(Clone)]
pub struct MemView { pub base: Val, pub start: usize, pub len: usize, pub step: isize, pub released: std::cell::Cell<bool> }
impl MemView {
    /// Position in the base of item `i`.
    pub fn at(&self, i: usize) -> usize { (self.start as isize + i as isize * self.step) as usize }
    pub fn readonly(&self) -> bool { !matches!(&self.base, Val::Other(o) if matches!(o.o, Other::ByteArray(_))) }
    pub fn bytes(&self) -> Vec<u8> {
        let pick = |b: &[u8]| (0..self.len).filter_map(|i| b.get(self.at(i)).copied()).collect();
        match &self.base { Val::Bytes(b) => pick(b), Val::Other(o) => if let Other::ByteArray(b) = &o.o { pick(&b.borrow()) } else { vec![] }, _ => vec![] }
    }
}

pub enum Other {
    Property { get: Val, set: Val, del: Val, doc: RefCell<Val> },
    Static(Val),
    ClassM(Val),
    Super { cls: Rc<ClassObj>, me: Val, ty: Rc<ClassObj> },
    Complex(f64, f64),
    Deque(RefCell<VecDeque<Val>>, Option<usize>),
    ByteArray(RefCell<Vec<u8>>),
    Memory(MemView),
    /// (boxed: a large variant would make every object of this enum large)
    Regex(Box<crate::regex::Regex>, Rc<PStr>),
    Match(MatchObj),
    View(Bt, Rc<DictObj>),
    /// Text, position, closed, and the newline mode (0: only `\\n` ends a line, 1: any, 2: translate).
    StringIO(RefCell<(String, usize, bool, u8)>),
    BytesIO(RefCell<(Vec<u8>, usize, bool)>),
    File(RefCell<FileObj>),
    Stream(u8),
    Partial { f: Val, args: Vec<Val>, kw: Vec<(Sym, Val)>, attrs: RefCell<Option<Rc<DictObj>>> },
    Lru { f: Val, max: Option<usize>, typed: bool, map: Rc<DictObj>, hits: Cell<i64>, misses: Cell<i64>, attrs: Rc<DictObj> },
    Hash { alg: String, data: RefCell<Vec<u8>> },
    Rng(Box<RefCell<crate::mt::Mt>>),
    Proxy(Val),
    Alias { origin: Val, args: Vec<Val> },
    Union(Vec<Val>),
    Code(Rc<CodeRt>),
    /// What `compile()` returns: checked source, and whether it is an expression.
    Source(Rc<PStr>, bool),
    /// The exception and how many frames this entry is in from the outermost one.
    Traceback(Val, usize),
    ItemGetter(Vec<Val>),
    AttrGetter(Vec<String>),
    MethodCaller(Sym, Vec<Val>, Vec<(Sym, Val)>),
    WeakRef(Weak<InstObj>),
    TypeVar(Sym),
    /// Runs its value when awaited (`__await__` of a native awaitable).
    ANext(Val, Cell<bool>),
    Nd(crate::nd::Nd),
    Dtype(crate::nd::Dt),
}
impl Other {
    fn clear(&self) {
        match self {
            Other::Deque(d, _) => { let v = d.try_borrow_mut().map(|mut d| std::mem::take(&mut *d)); drop(v) }
            Other::Lru { map, attrs, .. } => {
                let v = map.d.try_borrow_mut().map(|mut d| std::mem::take(&mut *d)); drop(v);
                let v = attrs.d.try_borrow_mut().map(|mut d| std::mem::take(&mut *d)); drop(v);
            }
            Other::Partial { attrs, .. } => { let v = attrs.try_borrow_mut().map(|mut d| d.take()); drop(v) }
            Other::Property { doc, .. } => { let v = doc.try_borrow_mut().map(|mut d| std::mem::take(&mut *d)); drop(v) }
            Other::Nd(a) => crate::nd::clear(a),
            _ => {}
        }
    }
}
pub struct OtherObj { pub o: Other, pub id: u32, slot: Cell<u32> }
impl OtherObj {
    pub fn new(o: Other) -> Rc<OtherObj> { Rc::new(OtherObj { o, id: next_id(), slot: Cell::new(0) }) }
    pub fn note(self: &Rc<Self>, v: &Val) { if v.nests() && self.slot.get() == 0 { self.slot.set(track(Tracked::Other(Rc::downgrade(self)))) } }
}
impl Drop for OtherObj { fn drop(&mut self) { untrack(self.slot.get()); bury(std::mem::replace(&mut self.o, Other::Stream(9))) } }

impl Val {
    pub fn str(t: &str) -> Val { Val::Str(Rc::new(PStr::new(t.to_string()))) }
    pub fn string(t: String) -> Val { Val::Str(Rc::new(PStr::new(t))) }
    pub fn list(v: Vec<Val>) -> Val { Val::List(ListObj::new(v)) }
    pub fn tuple(v: Vec<Val>) -> Val { Val::Tuple(Rc::new(TupObj { v })) }
    pub fn dict(t: Table) -> Val { Val::Dict(DictObj::new(t)) }
    pub fn set(t: SetTable, frozen: bool) -> Val { Val::Set(SetObj::new(t, frozen)) }
    pub fn bytes(v: Vec<u8>) -> Val { Val::Bytes(Rc::new(v)) }
    /// An integer in its canonical form.
    pub fn big(b: BigInt) -> Val { match b.to_i64() { Some(n) => Val::Int(n), None => Val::Big(Rc::new(b)) } }
    pub fn i128(n: i128) -> Val { match i64::try_from(n) { Ok(n) => Val::Int(n), Err(_) => Val::Big(Rc::new(BigInt::from_i128(n))) } }
    pub fn other(o: Other) -> Val { Val::Other(OtherObj::new(o)) }
    pub fn iter(k: It) -> Val {
        let (t, name) = match &k {
            It::Enumerate(..) | It::EnumBig(..) => (Bt::Enumerate, "enumerate"), It::Zip(..) => (Bt::Zip, "zip"), It::Map(..) => (Bt::Map, "map"), It::Filter(..) => (Bt::Filter, "filter"),
            It::List(..) => (Bt::Iter, "list_iterator"), It::ListRev(..) => (Bt::Iter, "list_reverseiterator"), It::ByteArray(..) => (Bt::Iter, "bytearray_iterator"), It::Deque(..) => (Bt::Iter, "_deque_iterator"), It::DequeRev(..) => (Bt::Iter, "_deque_reverse_iterator"), It::DictRev(_, _, Bt::Keys, _) => (Bt::Iter, "dict_reversekeyiterator"), It::DictRev(_, _, Bt::Values, _) => (Bt::Iter, "dict_reversevalueiterator"), It::DictRev(..) => (Bt::Iter, "dict_reverseitemiterator"), It::Tuple(..) => (Bt::Iter, "tuple_iterator"),
            It::Str(t, _) => (Bt::Iter, if t.s.is_ascii() { "str_ascii_iterator" } else { "str_iterator" }), It::Range(..) => (Bt::Iter, "range_iterator"), It::Set(..) => (Bt::Iter, "set_iterator"),
            It::Dict(_, _, Bt::Keys, ..) => (Bt::Iter, "dict_keyiterator"), It::Dict(_, _, Bt::Values, ..) => (Bt::Iter, "dict_valueiterator"), It::Dict(..) => (Bt::Iter, "dict_itemiterator"),
            It::IndexRev(..) => (Bt::Reversed, "reversed"), It::Call(..) => (Bt::Iter, "callable_iterator"), It::Bytes(..) => (Bt::Iter, "bytes_iterator"),
            It::Finditer(..) => (Bt::Iter, "callable_iterator"),
            It::Count(..) => (Bt::Iter, "count"), It::Cycle(..) => (Bt::Iter, "cycle"), It::Repeat(..) => (Bt::Iter, "repeat"), It::Chain(..) => (Bt::Iter, "chain"),
            It::ISlice(..) => (Bt::Iter, "islice"), It::TakeWhile(..) => (Bt::Iter, "takewhile"), It::DropWhile(..) => (Bt::Iter, "dropwhile"), It::Accumulate(..) => (Bt::Iter, "accumulate"),
            It::Pairwise(..) => (Bt::Iter, "pairwise"), It::StarMap(..) => (Bt::Iter, "starmap"), It::FilterFalse(..) => (Bt::Iter, "filterfalse"), It::Compress(..) => (Bt::Iter, "compress"),
            It::ZipLongest(..) => (Bt::Iter, "zip_longest"), It::Product(..) => (Bt::Iter, "product"), It::Perms(..) => (Bt::Iter, "permutations"),
            It::Combs(_, _, _, false) => (Bt::Iter, "combinations"), It::Combs(..) => (Bt::Iter, "combinations_with_replacement"), It::Tee(..) => (Bt::Iter, "_tee"),
            _ => (Bt::Iter, "iterator"),
        };
        Val::Iter(Rc::new(IterObj { k: RefCell::new(k), t, name }))
    }
    pub fn vals(v: Vec<Val>) -> Val { Val::iter(It::Vals(v.into_iter())) }

    /// Whether the value can hold other objects (so it can be part of a chain or cycle).
    #[inline]
    pub fn nests(&self) -> bool {
        matches!(self, Val::List(_) | Val::Tuple(_) | Val::Dict(_) | Val::Set(_) | Val::Func(_) | Val::Bound(_) | Val::Class(_) | Val::Inst(_) | Val::Iter(_) | Val::Gen(_) | Val::Cell(_) | Val::Other(_) | Val::Slice(_))
    }
    #[inline(always)]
    pub fn bool(b: bool) -> Val { Val::Bool(Flag::new(b)) }
    #[inline(always)]
    pub fn float(x: f64) -> Val { Val::Float(Real::new(x)) }
    #[inline]
    pub fn unbound(&self) -> bool { matches!(self, Val::Unbound) }
    pub fn is_none(&self) -> bool { matches!(self, Val::None) }
    pub fn opt(self) -> Option<Val> { if self.unbound() { None } else { Some(self) } }

    /// Identity (`is`).
    pub fn is(&self, o: &Val) -> bool {
        match (self, o) {
            (Val::None, Val::None) | (Val::NotImpl, Val::NotImpl) | (Val::Ellipsis, Val::Ellipsis) | (Val::Unbound, Val::Unbound) => true,
            (Val::Bool(a), Val::Bool(b)) => a == b,
            (Val::Int(a), Val::Int(b)) => a == b,
            (Val::Float(a), Val::Float(b)) => a.get().to_bits() == b.get().to_bits(),
            (Val::NFunc(a), Val::NFunc(b)) => a == b,
            (Val::NMethod(a), Val::NMethod(b)) => a == b,
            (Val::Module(a), Val::Module(b)) => a == b,
            (Val::Str(a), Val::Str(b)) => Rc::ptr_eq(a, b) || (a.s.len() < 24 && a.s == b.s),
            (Val::Big(a), Val::Big(b)) => Rc::ptr_eq(a, b),
            (Val::Bytes(a), Val::Bytes(b)) => Rc::ptr_eq(a, b),
            (Val::List(a), Val::List(b)) => Rc::ptr_eq(a, b),
            (Val::Tuple(a), Val::Tuple(b)) => Rc::ptr_eq(a, b) || (a.is_empty() && b.is_empty()),
            (Val::Dict(a), Val::Dict(b)) => Rc::ptr_eq(a, b),
            (Val::Set(a), Val::Set(b)) => Rc::ptr_eq(a, b),
            (Val::Range(a), Val::Range(b)) => Rc::ptr_eq(a, b),
            (Val::Slice(a), Val::Slice(b)) => Rc::ptr_eq(a, b),
            (Val::Func(a), Val::Func(b)) => Rc::ptr_eq(a, b),
            (Val::Bound(a), Val::Bound(b)) => Rc::ptr_eq(a, b),
            (Val::Class(a), Val::Class(b)) => Rc::ptr_eq(a, b),
            (Val::Inst(a), Val::Inst(b)) => Rc::ptr_eq(a, b),
            (Val::Iter(a), Val::Iter(b)) => Rc::ptr_eq(a, b),
            (Val::Gen(a), Val::Gen(b)) => Rc::ptr_eq(a, b),
            (Val::Cell(a), Val::Cell(b)) => Rc::ptr_eq(a, b),
            (Val::Other(a), Val::Other(b)) => Rc::ptr_eq(a, b),
            _ => false,
        }
    }
    /// A number (bool, int, float), looking through int/float subclasses.
    #[inline]
    pub fn num(&self) -> Option<Num<'_>> {
        Some(match self {
            Val::Int(n) => Num::I(*n), Val::Bool(b) => Num::I(b.get() as i64), Val::Float(f) => Num::F(f.get()), Val::Big(b) => Num::B(b),
            Val::Inst(i) => match &i.load { Load::Val(v @ (Val::Int(_) | Val::Float(_) | Val::Big(_) | Val::Bool(_))) => return v.num(), _ => return None },
            _ => return None,
        })
    }
    /// The native value under an instance of a subclass of a builtin type.
    #[inline]
    pub fn base(&self) -> &Val {
        if let Val::Inst(i) = self { if let Load::Val(v) = &i.load { return v } }
        self
    }
    pub fn as_str(&self) -> Option<&Rc<PStr>> { if let Val::Str(t) = self.base() { Some(t) } else { None } }
    pub fn small(&self) -> Option<i64> { match self.base() { Val::Int(n) => Some(*n), Val::Bool(b) => Some(b.get() as i64), _ => None } }
}
impl ListObj {
    pub fn new(v: Vec<Val>) -> Rc<ListObj> { Rc::new(ListObj { v: RefCell::new(v), slot: Cell::new(0) }) }
    #[inline]
    pub fn note(self: &Rc<Self>, v: &Val) { if v.nests() && self.slot.get() == 0 { self.slot.set(track(Tracked::List(Rc::downgrade(self)))) } }
}
pub fn kw_get<'a>(kw: &'a [(Sym, Val)], n: Sym) -> Option<&'a Val> { kw.iter().find(|x| x.0 == n).map(|x| &x.1) }
pub const NO_KW: &[(Sym, Val)] = &[];
