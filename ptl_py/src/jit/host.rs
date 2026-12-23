//! What machine code asks the engine for while it runs: small helpers on borrowed values, and
//! native functions that never run Python code nor look at frames.
use super::{tag, Bridge, W};
use crate::ast::{BinOp, CmpOp};
use crate::sym::{s, Sym};
use crate::val::*;
use crate::vm::{Er, Vm};
use ptl_pyjit::{address, Ctx};
use std::rc::Rc;

/// Small helpers. The result is a word; values go to `ctx.tmp`.
pub mod leaf {
    /// (dict, key) -> address of the value, or 0.
    pub const DICT_AT: usize = 0;
    /// (dict, key) -> 0, 1, or 2: ask the interpreter.
    pub const DICT_HAS: usize = 1;
    /// (dict, key, value) -> 0, or 1: ask the interpreter.
    pub const DICT_SET: usize = 2;
    pub const SET_HAS: usize = 3;
    /// (set, key) -> 0 (it is in the set now), or 1: ask.
    pub const SET_ADD: usize = 4;
    pub const SET_DEL: usize = 5;
    /// (str, int) -> the character as a string that lives as long as the engine, or 0.
    pub const CHAR: usize = 6;
    /// (str, str) -> 0 or 1.
    pub const STR_EQ: usize = 7;
    /// (str, str) -> -1, 0, 1.
    pub const STR_CMP: usize = 8;
    /// (iterator) -> 1: the next item is in `tmp`; 0: ask.
    pub const NEXT: usize = 9;
    /// The same for two items.
    pub const PAIR: usize = 10;
    /// Word: shape -> a new instance.
    pub const NEW: usize = 11;
    /// (instance), word: name -> 1: the class attribute is in `tmp`; 0: ask.
    pub const CLASS_ATTR: usize = 12;
    /// (a, b) -> 0, 1, or 2: ask.
    pub const SAME: usize = 13;
    /// (list) -> 1: the last item is in `tmp`; 0: ask.
    pub const POP: usize = 14;
    /// (str) -> length in characters.
    pub const STR_LEN: usize = 15;
    /// (list or tuple, x) -> 0, 1, or 2: ask.
    pub const SEQ_HAS: usize = 16;
    /// (instance or container, value): it takes part in cycles from now on.
    pub const NOTE: usize = 17;
    /// (instance) -> its shape.
    pub const SHAPE: usize = 18;
    /// (deque[, value]), word: 0 append, 1 appendleft, 2 pop, 3 popleft -> 1: done; 0: ask.
    pub const DEQUE: usize = 19;
    /// (container) -> 0, 1, or 2: ask.
    pub const TRUTH: usize = 20;
    /// (a, b), word: the comparison -> 0, 1, or 2: ask.
    pub const ORDER: usize = 21;
    /// (list, x), word 1: the list may take part in cycles from now on -> 1: done; 0: ask.
    pub const PUSH: usize = 22;
    /// Exceptions being handled in this frame. Word 0 (exception): one more; 1: one less;
    /// 2 (exception, class): does it match? 0, 1, or 2: ask.
    pub const EXC: usize = 23;
    /// (short ASCII str[, str]), word: the name of an `is…` method, `startswith` or `endswith` ->
    /// 0, 1, or 2: ask.
    pub const TEXT: usize = 24;
    /// (str) -> the number of its only character, or -1: ask.
    pub const ORD: usize = 25;
    /// (int) -> the ASCII character as a string that lives as long as the engine, or 0.
    pub const CHR: usize = 26;
    /// (random number generator) -> the bits of the next number, or -1: ask.
    pub const RANDOM: usize = 27;
    /// (class) -> 1 and the value of its attribute `w`, or 0.
    pub const CLASS_GET: usize = 28;
}
/// Kinds of native calls: the high byte of the word.
pub mod nat {
    /// A builtin function; low bits: its index.
    pub const FUNC: u64 = 1 << 56;
    /// A method of the first value; low bits: its name.
    pub const METHOD: u64 = 2 << 56;
    pub const LIST: u64 = 3 << 56;
    pub const TUPLE: u64 = 4 << 56;
    pub const DICT: u64 = 5 << 56;
    pub const SET: u64 = 6 << 56;
    pub const ITER: u64 = 7 << 56;
    /// `a[b]`, `a[b:c:d]`.
    pub const ITEM: u64 = 8 << 56;
    pub const SPAN: u64 = 9 << 56;
    /// Low bits: number of the operator.
    pub const BIN: u64 = 10 << 56;
    /// `f"{a}"` pieces: conversion, and whether there is a format text.
    pub const FORMAT: u64 = 11 << 56;
    pub const CONCAT: u64 = 12 << 56;
    pub const HAS: u64 = 13 << 56;
    /// Construct a builtin class; low bits: its name.
    pub const CLASS: u64 = 14 << 56;
    /// An operator after the method of the left operand answered NotImplemented. Low byte: its
    /// number; bit 8: in place; bit 9: that was the in-place method; bit 16: a comparison.
    pub const REST: u64 = 15 << 56;
    /// `slice(a, b, c)`.
    pub const SLICE: u64 = 16 << 56;
    /// `a[b:c:d] = e`: list, slice, value.
    pub const SET_SPAN: u64 = 17 << 56;
    /// The next value of a generator (3: it ended).
    pub const GEN: u64 = 18 << 56;
    /// A bound native method: itself, then the arguments.
    pub const BOUND: u64 = 19 << 56;
    /// The dict of a `**kwargs` parameter: names and values.
    pub const KWARGS: u64 = 20 << 56;
    /// The whole instruction (low half: its place; above: its unit), on its operands. It may run
    /// Python code. Answers like `Bridge::one`. `HELD`: the operands need references of their own.
    pub const OP: u64 = 21 << 56;
    pub const HELD: u64 = 1 << 55;
    /// `tmp += a[0]` for texts.
    pub const GROW: u64 = 22 << 56;
}
pub const BINOPS: [BinOp; 13] = [BinOp::Add, BinOp::Sub, BinOp::Mul, BinOp::Div, BinOp::FloorDiv, BinOp::Mod, BinOp::Pow, BinOp::Shl, BinOp::Shr, BinOp::And, BinOp::Or, BinOp::Xor, BinOp::MatMul];

pub const CMPS: [CmpOp; 5] = [CmpOp::Eq, CmpOp::Lt, CmpOp::Le, CmpOp::Gt, CmpOp::Ge];

/// A key whose hash and equality need no Python code, no fuel and no recursion.
#[inline]
fn key(k: &Val) -> Option<i64> {
    match k { Val::Str(t) => Some(t.hash()), Val::Int(n) => Some(crate::ops::int_hash(*n)), Val::Bool(b) => Some(b.get() as i64), Val::None => Some(0xfca86420), _ => None }
}
/// The same with tuples of such keys (fuel is counted).
fn deep_key(vm: &mut Vm, k: &Val) -> Option<i64> {
    if let Some(h) = key(k) { return Some(h) }
    match k {
        Val::Tuple(t) if t.iter().all(|x| key(x).is_some() || matches!(x, Val::Float(_)) || matches!(x, Val::Tuple(u) if u.iter().all(|y| key(y).is_some()))) => vm.hash(k).ok(),
        Val::Float(_) => vm.hash(k).ok(),
        _ => None,
    }
}
/// Values whose natives never call Python code: numbers, texts, and containers of them.
fn flat(v: &Val, deep: u32) -> bool {
    match v {
        Val::None | Val::Ellipsis | Val::NotImpl | Val::Bool(_) | Val::Int(_) | Val::Float(_) | Val::Str(_) | Val::Big(_) | Val::Bytes(_) | Val::Range(_) => true,
        Val::Tuple(t) => deep > 0 && t.len() <= 64 && t.iter().all(|x| flat(x, deep - 1)),
        Val::List(l) => deep > 0 && l.v.try_borrow().is_ok_and(|l| l.len() <= 64 && l.iter().all(|x| flat(x, deep - 1))),
        Val::Other(o) => matches!(o.o, Other::Complex(..)),
        _ => false,
    }
}
fn is_list_of_plain(v: &Val) -> bool { matches!(v, Val::List(l) if l.v.try_borrow().is_ok_and(|l| l.iter().all(|x| matches!(x, Val::Int(_) | Val::Float(_) | Val::Str(_) | Val::Bool(_))))) }

/// Methods that do nothing but read and make values, by the tag of their receiver.
pub fn method_ok(t: u8, n: Sym) -> bool {
    match t {
        tag::STR => !matches!(n, s::format_map | s::translate),
        tag::DICT => matches!(n, s::get | s::keys | s::values | s::items | s::copy | s::setdefault | s::pop),
        tag::LIST => matches!(n, s::copy | s::extend | s::insert | s::reverse | s::pop | s::sort | s::index | s::count),
        tag::SET => matches!(n, s::copy | s::union | s::intersection | s::difference | s::issubset | s::issuperset | s::isdisjoint),
        tag::INT | tag::FLOAT | tag::BYTES | tag::BIG | tag::BOOL => true,
        tag::OTHER => matches!(n, s::random | s::getrandbits | s::group | s::groups | s::groupdict | s::start | s::end | s::span | s::match_ | s::search | s::fullmatch | s::findall | s::sub | s::split | s::write | s::getvalue),
        _ => false,
    }
}
/// Functions that are only called here with values `flat` accepts (or that ask nothing of them).
pub fn func_ok(module: &str, name: &str) -> bool {
    match module {
        "builtins" => matches!(name, "abs" | "round" | "divmod" | "pow" | "len" | "chr" | "ord" | "bin" | "oct" | "hex" | "repr" | "min" | "max" | "sum" | "sorted" | "any" | "all" | "isinstance" | "print" | "hash" | "format" | "ascii" | "callable"),
        "itertools" => true,
        "math" | "random" | "time" | "operator" | "bisect" | "heapq" | "_heapq" | "_bisect" => true,
        _ => false,
    }
}

/// A builtin container, or an iterator: making an iterator over it runs no Python code.
fn tame(v: &Val) -> bool { matches!(v, Val::List(_) | Val::Tuple(_) | Val::Dict(_) | Val::Set(_) | Val::Iter(_) | Val::Gen(_)) || matches!(v, Val::Other(o) if matches!(o.o, Other::Deque(..) | Other::View(..))) || flat(v, 0) }
/// Whether method `n` of `a[0]` runs no Python code for these arguments.
fn quiet(asks: bool, a: &[Val], n: Sym) -> bool {
    let texts = |v: &Val| match v { Val::List(l) => l.v.try_borrow().is_ok_and(|l| l.iter().all(|x| matches!(x, Val::Str(_)))), Val::Tuple(t) => t.iter().all(|x| matches!(x, Val::Str(_))), Val::Str(_) => true, _ => false };
    match &a[0] {
        Val::Dict(d) => a[1..].iter().enumerate().all(|(i, x)| i > 0 || flat(x, 2)) && (!asks || d.d.try_borrow().is_ok_and(|d| !d.odd)),
        Val::List(_) if n == s::insert => a.len() == 3 && matches!(a[1], Val::Int(_)),
        Val::List(_) if n == s::pop => a[1..].iter().all(|x| matches!(x, Val::Int(_))),
        Val::List(l) if n == s::sort => a.len() == 1 && l.v.try_borrow().is_ok_and(|l| l.iter().all(|x| flat(x, 2))),
        Val::List(l) if matches!(n, s::index | s::count) => a[1..].iter().all(|x| flat(x, 2)) && l.v.try_borrow().is_ok_and(|l| l.iter().all(|x| flat(x, 2))),
        Val::List(_) => a[1..].iter().all(|x| matches!(x, Val::List(_) | Val::Tuple(_) | Val::Range(_) | Val::Str(_))),
        Val::Set(_) => a.iter().all(|x| plain_set(asks, x)),
        Val::Other(o) => matches!(o.o, Other::Rng(_) | Other::Regex(..) | Other::Match(_) | Other::StringIO(_)) && a[1..].iter().all(|x| flat(x, 2)),
        // (an instance of a class with a native base: only the random number generator)
        Val::Inst(_) => matches!(n, s::random | s::getrandbits) && matches!(a[0].base(), Val::Other(o) if matches!(o.o, Other::Rng(_))) && a[1..].iter().all(|x| flat(x, 0)),
        Val::Str(_) if n == s::join => a.len() == 2 && texts(&a[1]),
        _ => a.iter().all(|x| flat(x, 2)),
    }
}

impl Bridge<'_, '_> {
    /// Give the outcome of a native call to machine code. 0: done, 2: an error.
    pub fn outcome(&mut self, ctx: &mut Ctx, r: Result<Val, Box<Er>>) -> u64 {
        match r { Ok(v) => { ctx.give(0, v); 0 } Err(e) => { self.err = Some(e); self.pc = usize::MAX; 2 } }
    }
    #[inline]
    pub fn do_leaf<const I: usize>(&mut self, ctx: &mut Ctx, w: u64, a: &Val, b: &Val, c: &Val) -> u64 {
        let fuel = ctx.fuel;
        let r = self.try_leaf::<I>(ctx, w, a, b, c);
        // the interpreter does it from the start then, and charges for it
        if match I { leaf::DICT_AT => r == 0, leaf::DICT_HAS | leaf::SET_HAS => r == 2, leaf::DICT_SET | leaf::SET_ADD => r == 1, _ => false } { ctx.fuel = fuel }
        r
    }
    #[inline]
    fn try_leaf<const I: usize>(&mut self, ctx: &mut Ctx, w: u64, a: &Val, b: &Val, c: &Val) -> u64 {
        let vm = &mut *self.vm;
        match I {
            leaf::DICT_AT => {
                let Val::Dict(d) = a else { return 0 };
                let Ok(t) = d.d.try_borrow() else { return 0 };
                let i = match b {
                    Val::Str(k) if !t.odd => { if k.s.len() >= 256 { return 0 } t.find_str(k.hash(), &k.s) }
                    _ => { let h = match key(b) { Some(h) => h, None => { vm.st.fuel = ctx.fuel; let h = deep_key(vm, b); ctx.fuel = vm.st.fuel; let Some(h) = h else { return 0 }; h } }; match t.find(h, b, &[]) { Look::Found(i) => Some(i), _ => None } }
                };
                i.map_or(0, |i| address(&t.e[i].v))
            }
            leaf::DICT_HAS => {
                let Val::Dict(d) = a else { return 2 };
                let Ok(t) = d.d.try_borrow() else { return 2 };
                if let (Val::Str(k), false) = (b, t.odd) { return t.find_str(k.hash(), &k.s).is_some() as u64 }
                let h = match key(b) { Some(h) => h, None => { vm.st.fuel = ctx.fuel; let h = deep_key(vm, b); ctx.fuel = vm.st.fuel; let Some(h) = h else { return 2 }; h } };
                match t.find(h, b, &[]) { Look::Found(_) => 1, Look::Missing => 0, _ => 2 }
            }
            leaf::DICT_SET => {
                let Val::Dict(d) = a else { return 1 };
                if d.names.get() { return 1 }
                if let Val::Str(k) = b { if k.s.len() >= 256 { return 1 } }
                let h = match key(b) { Some(h) => h, None => { vm.st.fuel = ctx.fuel; let h = deep_key(vm, b); ctx.fuel = vm.st.fuel; let Some(h) = h else { return 1 }; h } };
                let Ok(mut t) = d.d.try_borrow_mut() else { return 1 };
                match t.find(h, b, &[]) {
                    Look::Found(i) => { let x = &mut t.e[i].v; if last(x) { return 1 } d.note(c); *x = c.clone(); 0 }
                    Look::Missing => { d.note(c); t.push(h, b.clone(), c.clone()); 0 }
                    _ => 1,
                }
            }
            leaf::SET_HAS => {
                let Val::Set(x) = a else { return 2 };
                // (a long key has a price: see `Vm::hash`)
                if let Val::Str(k) = b { if k.s.len() >= 256 { return 2 } }
                let h = match key(b) { Some(h) => h, None => { vm.st.fuel = ctx.fuel; let h = deep_key(vm, b); ctx.fuel = vm.st.fuel; let Some(h) = h else { return 2 }; h } };
                let Ok(t) = x.t.try_borrow() else { return 2 };
                match t.find(h, b, &[]) { Look::Found(_) => 1, Look::Missing => 0, _ => 2 }
            }
            leaf::SET_ADD | leaf::SET_DEL => {
                let Val::Set(x) = a else { return 1 };
                if let Val::Str(k) = b { if k.s.len() >= 256 { return 1 } }
                let h = match key(b) { Some(h) => h, None if I == leaf::SET_ADD => { vm.st.fuel = ctx.fuel; let h = deep_key(vm, b); ctx.fuel = vm.st.fuel; let Some(h) = h else { return 1 }; h } None => return 1 };
                if x.frozen { return 1 }
                let Ok(mut t) = x.t.try_borrow_mut() else { return 1 };
                match t.find(h, b, &[]) {
                    Look::Found(i) => { if I == leaf::SET_DEL { if last(&t.t[i].1) { return 1 } drop(t.remove(i)) } 0 }
                    Look::Missing => { if I == leaf::SET_DEL { return w } t.push(h, b.clone()); 0 }
                    _ => 1,
                }
            }
            leaf::CHAR => {
                let (Val::Str(t), Val::Int(i)) = (a, b) else { return 0 };
                if !t.ascii() { return 0 }
                let i = if *i < 0 { *i + t.s.len() as i64 } else { *i };
                let Some(c) = t.s.as_bytes().get(i as usize) else { return 0 };
                if vm.st.chars.is_empty() { let _ = vm.chr('a'); }
                vm.st.chars.get(*c as usize).map_or(0, |v| ptl_pyjit::words(v)[1])
            }
            leaf::STR_EQ => { let (Val::Str(a), Val::Str(b)) = (a, b) else { return 0 }; (a.s == b.s) as u64 }
            leaf::STR_CMP => { let (Val::Str(a), Val::Str(b)) = (a, b) else { return 0 }; a.s.cmp(&b.s) as i64 as u64 }
            leaf::NEXT => {
                if let Some(Some(v)) = vm.quick(a) { ctx.give(0, v); return 1 }
                if !crate::ops::calm(a, 0) { return 0 }
                vm.st.fuel = ctx.fuel;
                let r = vm.next(a);
                ctx.fuel = vm.st.fuel;
                match r { Ok(Some(v)) => { ctx.give(0, v); 1 } Ok(None) => 3, Err(e) => { self.err = Some(e); self.pc = usize::MAX; 2 } }
            }
            leaf::PAIR => {
                let Val::Iter(i) = a else { return 0 };
                vm.st.fuel = ctx.fuel;
                let r = if vm.pair_ready(i) { vm.pair(i) } else { Pair::Slow };
                ctx.fuel = vm.st.fuel;
                match r { Pair::Two(x, y) => { ctx.give(0, x); ctx.give(1, y); return 1 } Pair::End => return 3, Pair::Slow => {} }
                if !crate::ops::gives_pairs(i) || !crate::ops::calm(a, 0) { return 0 }
                let r = vm.next(a);
                ctx.fuel = vm.st.fuel;
                match r {
                    Ok(Some(Val::Tuple(t))) if t.len() == 2 => { ctx.give(0, t[0].clone()); ctx.give(1, t[1].clone()); 1 }
                    Ok(None) => 3,
                    Ok(_) => { self.err = Some(ptl_rt::error::Fault::new("I799", "a pair of another length").into()); self.pc = usize::MAX; 2 }
                    Err(e) => { self.err = Some(e); self.pc = usize::MAX; 2 }
                }
            }
            leaf::NEW => vm.pooled(w as u32),
            leaf::CLASS_ATTR => {
                let (Val::Inst(i), n) = (a, w as Sym) else { return 0 };
                let c = i.class.borrow();
                match vm.class_get(&c, n) { Some(v) if !matches!(v, Val::Func(_) | Val::NMethod(_) | Val::Other(_) | Val::Inst(_)) => { ctx.give(0, v); 1 } _ => 0 }
            }
            leaf::CLASS_GET => {
                let (Val::Class(c), n) = (a, w as Sym) else { return 0 };
                if matches!(n, s::__annotations__ | s::__doc__) || c.meta.as_ref().is_some_and(|m| vm.class_get(m, n).is_some() || vm.class_get(m, s::__getattribute__).is_some()) { return 0 }
                match vm.class_get(c, n) {
                    None if n == s::__name__ => { let t = c.name.borrow().clone(); let t = if t.s.contains('.') { Val::string(vm.class_name(c)) } else { Val::Str(t) }; ctx.give(0, t); 1 }
                    Some(v) if n != s::__name__ && !matches!(&v, Val::Other(_)) && !matches!(&v, Val::Inst(i) if vm.class_get(&i.cls(), s::__get__).is_some()) => { ctx.give(0, v); 1 }
                    _ => 0,
                }
            }
            leaf::SAME => match key_eq(a, b) { Some(r) => (r && !matches!(a, Val::Float(x) if x.get().is_nan())) as u64, None => 2 },
            leaf::POP => {
                let Val::List(l) = a else { return 0 };
                match l.v.try_borrow_mut().ok().and_then(|mut l| l.pop()) { Some(v) => { ctx.give(0, v); 1 } None => 0 }
            }
            leaf::STR_LEN => if let Val::Str(t) = a { t.len() as u64 } else { 0 },
            leaf::SEQ_HAS => {
                let look = |v: &[Val]| -> u64 {
                    if v.len() > 14 { return 2 }
                    for y in v { match key_eq(y, b) { Some(true) => return if matches!(y, Val::Float(_)) { 2 } else { 1 }, Some(false) => {} None => return 2 } }
                    0
                };
                match a {
                    Val::Str(_) if matches!(b, Val::Str(_)) => { vm.st.fuel = ctx.fuel; let r = vm.contains(a, b); let Ok(r) = r else { return 2 }; ctx.fuel = vm.st.fuel; r as u64 }
                    Val::List(l) => l.v.try_borrow().map_or(2, |l| look(&l)),
                    Val::Tuple(t) => { let n = t.iter().position(|y| key_eq(y, b) != Some(false)).map_or(t.len(), |i| i + 1); let r = look(t); if r < 2 { ctx.fuel -= n as i64 } r }
                    _ => 2,
                }
            }
            leaf::DEQUE => {
                let Val::Other(o) = a else { return 0 };
                let Other::Deque(q, max) = &o.o else { return 0 };
                if w < 2 {
                    if max.is_some() { return 0 }
                    o.note(b);
                    let Ok(mut q) = q.try_borrow_mut() else { return 0 };
                    if w == 0 { q.push_back(b.clone()) } else { q.push_front(b.clone()) }
                    return 1;
                }
                let v = q.try_borrow_mut().ok().and_then(|mut q| if w == 2 { q.pop_back() } else { q.pop_front() });
                match v { Some(v) => { ctx.give(0, v); 1 } None => 0 }
            }
            leaf::ORDER => {
                let r = crate::ops::plain_order(w, a, b);
                if r < 2 || !flat(a, 2) || !flat(b, 2) { return r }
                let op = match w { 0 => CmpOp::Lt, 1 => CmpOp::Le, 2 => CmpOp::Gt, 3 => CmpOp::Ge, 4 => CmpOp::Eq, 5 => CmpOp::Ne, _ => return 2 };
                vm.st.fuel = ctx.fuel;
                // (an error: the interpreter compares again and raises it)
                let Ok(Val::Bool(r)) = vm.compare(op, a, b) else { return 2 };
                ctx.fuel = vm.st.fuel;
                r.get() as u64
            }
            leaf::EXC => match w {
                0 => { if let Some(f) = &mut self.f { f.excs.push(a.clone()) } 0 }
                1 => { if let Some(f) = &mut self.f { f.excs.pop(); } 0 }
                _ => { vm.st.fuel = ctx.fuel; let Ok(r) = vm.exc_match(a, b) else { return 2 }; ctx.fuel = vm.st.fuel; r as u64 }
            },
            leaf::TEXT => {
                let Val::Str(t) = a else { return 2 };
                let x = t.s.as_bytes();
                if let Val::Str(p) = b { if p.s.len() >= 256 { return 2 } return if w == s::startswith as u64 { x.starts_with(p.s.as_bytes()) } else { x.ends_with(p.s.as_bytes()) } as u64 }
                if x.len() >= 32 || !t.ascii() { return 2 }
                let all = |f: fn(&u8) -> bool| !x.is_empty() && x.iter().all(f);
                let cased = |yes: fn(&u8) -> bool, no: fn(&u8) -> bool| x.iter().any(yes) && !x.iter().any(no);
                (match w as Sym {
                    s::isspace => all(|c| matches!(c, 9..=13 | 28..=32)),
                    s::isdigit | s::isdecimal | s::isnumeric => all(u8::is_ascii_digit),
                    s::isalpha => all(u8::is_ascii_alphabetic),
                    s::isalnum => all(u8::is_ascii_alphanumeric),
                    s::isupper => cased(u8::is_ascii_uppercase, u8::is_ascii_lowercase),
                    s::islower => cased(u8::is_ascii_lowercase, u8::is_ascii_uppercase),
                    _ => return 2,
                }) as u64
            }
            leaf::ORD => { let Val::Str(t) = a else { return u64::MAX }; let mut c = t.s.chars(); match (c.next(), c.next()) { (Some(c), None) => c as u64, _ => u64::MAX } }
            leaf::RANDOM => match a.base() { Val::Other(o) => match &o.o { Other::Rng(r) => r.try_borrow_mut().map_or(u64::MAX, |mut r| r.random().to_bits()), _ => u64::MAX }, _ => u64::MAX },
            leaf::CHR => {
                let Val::Int(c @ 0..=127) = a else { return 0 };
                if vm.st.chars.is_empty() { let _ = vm.chr('a'); }
                vm.st.chars.get(*c as usize).map_or(0, |v| ptl_pyjit::words(v)[1])
            }
            leaf::PUSH => {
                let Val::List(l) = a else { return 0 };
                if w == 1 { l.note(b) }
                match l.v.try_borrow_mut() { Ok(mut l) => { l.push(b.clone()); 1 } Err(_) => 0 }
            }
            leaf::TRUTH => match a {
                Val::Int(n) => (*n != 0) as u64,
                Val::Bool(b) => b.get() as u64,
                Val::None => 0,
                Val::Float(x) => (x.get() != 0.0) as u64,
                Val::Str(t) => !t.s.is_empty() as u64,
                Val::List(l) => l.v.try_borrow().map_or(2, |l| !l.is_empty() as u64),
                Val::Tuple(t) => !t.is_empty() as u64,
                Val::Dict(d) => d.d.try_borrow().map_or(2, |d| (d.live != 0) as u64),
                Val::Set(x) => x.t.try_borrow().map_or(2, |t| (t.used != 0) as u64),
                Val::Other(o) => match &o.o { Other::Deque(q, _) => q.try_borrow().map_or(2, |q| !q.is_empty() as u64), Other::Match(_) => 1, _ => 2 },
                _ => 2,
            },
            leaf::SHAPE => if let Val::Inst(i) = a { vm.st.shapes.of(i) as u64 } else { 0 },
            leaf::NOTE => { match a { Val::Inst(i) => i.note(b), Val::List(l) => l.note(b), Val::Cell(x) => x.note(b), _ => return 1 } 0 }
            _ => 0,
        }
    }
    pub fn do_native(&mut self, ctx: &mut Ctx, what: u64, a: &[Val]) -> u64 {
        let vm = &mut *self.vm;
        let low = what & !(255 << 56);
        vm.st.fuel = ctx.fuel;
        let r = match what & 255 << 56 {
            nat::FUNC => {
                let f = &crate::builtins::FUNCS[low as usize];
                let fine = match f.1 {
                    "len" | "callable" => matches!(a[0], Val::Str(_) | Val::List(_) | Val::Tuple(_) | Val::Dict(_) | Val::Set(_) | Val::Range(_) | Val::Bytes(_)) || matches!(&a[0], Val::Other(o) if matches!(o.o, Other::Deque(..))),
                    "print" => vm.stdout_now().is_none() && a.iter().all(|x| flat(x, 2)),
                    "isinstance" => plain_class(&a[1], &a[0]),
                    "min" | "max" | "sum" | "sorted" | "any" | "all" if a.len() == 1 => flat(&a[0], 2) || is_list_of_plain(&a[0]),
                    _ if f.0.ends_with("heapq") || f.0.ends_with("bisect") => a.first().is_some_and(|l| matches!(l, Val::List(_)) && heap_ok(vm.st.asks, l)) && a[1..].iter().enumerate().all(|(i, x)| flat(x, 2) || i == 0 && !vm.st.asks),
                    _ if f.0 == "itertools" => a.iter().all(|x| tame(x) && !matches!(x, Val::Gen(_)) && (!matches!(x, Val::Iter(_)) || crate::ops::calm(x, 0))),
                    _ => a.iter().all(|x| flat(x, 2)),
                };
                if !fine { return 1 }
                vm.st.fuel -= 4;
                vm.guard(|vm| (f.2)(vm, a, NO_KW))
            }
            nat::METHOD => {
                let n = low as Sym;
                // (a name the type does not have: that costs nothing but the look)
                if !crate::types::has_method(crate::obj::bt(&a[0]), n) || !quiet(vm.st.asks, a, n) { return 1 }
                vm.call_native_method(&a[0], n, &a[1..], NO_KW)
            }
            // (an exception: the compiler looked at what its class does)
            nat::BOUND if matches!(a[0], Val::Class(_)) => vm.call(&a[0], &a[1..], NO_KW),
            nat::BOUND => {
                let Val::Bound(b) = &a[0] else { return 1 };
                let Val::NMethod(m) = &b.f else { return 1 };
                let mut all = Vec::with_capacity(a.len());
                all.push(b.me.clone());
                all.extend_from_slice(&a[1..]);
                if !method_ok(b.me.tag(), m.name()) || !quiet(vm.st.asks, &all, m.name()) { return 1 }
                vm.call_native_method(&all[0], m.name(), &all[1..], NO_KW)
            }
            nat::GROW => {
                let x: Val = ctx.take();
                let (v, r) = vm.grow_text(x, &a[0]);
                ctx.fuel = vm.st.fuel;
                let c = match r { Ok(()) => 0, Err(e) => { self.err = Some(e); self.pc = usize::MAX; 2 } };
                ctx.give(0, v);
                return c;
            }
            nat::LIST => Ok(Val::list(a.to_vec())),
            nat::TUPLE => Ok(Val::tuple(a.to_vec())),
            nat::KWARGS => {
                let mut t = Table::default();
                for p in a.chunks(2) { if let Val::Str(n) = &p[0] { t.push(n.hash(), p[0].clone(), p[1].clone()) } }
                Ok(Val::dict(t))
            }
            nat::DICT => {
                if a.chunks(2).any(|p| key(&p[0]).is_none()) { return 1 }
                let d = DictObj::new(Table::default());
                let mut r = Ok(());
                for p in a.chunks(2) { r = vm.dict_set(&d, p[0].clone(), p[1].clone()); if r.is_err() { break } }
                r.map(|()| Val::Dict(d))
            }
            nat::SET => {
                if a.iter().any(|k| key(k).is_none()) { return 1 }
                let o = SetObj::new(SetTable::default(), false);
                let mut r = Ok(true);
                for x in a { r = vm.set_add(&o, x.clone()); if r.is_err() { break } }
                r.map(|_| Val::Set(o))
            }
            nat::ITER => { if !matches!(a[0], Val::List(_) | Val::Tuple(_) | Val::Str(_) | Val::Range(_) | Val::Dict(_) | Val::Set(_) | Val::Bytes(_) | Val::Iter(_)) && !matches!(&a[0], Val::Other(o) if matches!(o.o, Other::View(..) | Other::Deque(..))) { return 1 } vm.iter(&a[0]) }
            nat::ITEM => { if matches!(a[0], Val::Inst(_) | Val::Other(_) | Val::Class(_) | Val::Dict(_)) || !matches!(a[1], Val::Int(_) | Val::Slice(_) | Val::Bool(_)) { return 1 } vm.getitem(&a[0], &a[1]) }
            nat::SPAN | nat::SET_SPAN if a.len() > 3 => {
                let part = |v: &Val| match v { Val::Int(n) => Some(*n), _ => None };
                let (p, q, step) = (part(&a[1]), part(&a[2]), part(&a[3]).unwrap_or(1));
                if step == 0 { return 1 }
                if let (Val::List(l), Some(Val::List(v))) = (&a[0], a.get(4)) {
                    let n = l.v.borrow().len();
                    if let Some(r) = vm.paste_last(l, n, crate::ops::slice_span(n, p, q, step), v) { ctx.fuel = vm.st.fuel; return self.outcome(ctx, r.map(|()| Val::None)) }
                }
                let (n, new) = match (&a[0], a.get(4)) {
                    (Val::List(l), Some(Val::List(v))) => (l.v.borrow().len(), Some(v.v.borrow().clone())),
                    (Val::List(l), Some(Val::Tuple(v))) => (l.v.borrow().len(), Some(v.to_vec())),
                    (Val::List(l), None) => (l.v.borrow().len(), None),
                    (Val::Str(t), None) => (t.len(), None),
                    (Val::Tuple(t), None) => (t.len(), None),
                    (Val::Bytes(t), None) => (t.len(), None),
                    _ => return 1,
                };
                let sp = crate::ops::slice_span(n, p, q, step);
                match (&a[0], new) { (Val::List(l), Some(v)) => vm.paste(l, n, sp, v).map(|()| Val::None), _ => vm.cut(&a[0], sp) }
            }
            nat::BIN => { if !a.iter().all(|x| flat(x, 0) || (matches!(x, Val::List(_) | Val::Tuple(_)) || plain_set(vm.st.asks, x)) && low & 255 != 5) && !(matches!(a[0], Val::Str(_)) && flat(&a[1], 2)) { return 1 } vm.binop(BINOPS[(low & 255) as usize], &a[0], &a[1], low >> 8 != 0) }
            nat::FORMAT => { if !flat(&a[0], 2) { return 1 } let r = vm.format_conv(&a[0], &a[1], low as u8); r }
            nat::CONCAT => { let len: usize = a.iter().map(|v| v.as_str().map_or(0, |t| t.s.len())).sum(); if a.iter().all(|v| v.as_str().is_some()) { vm.st.fuel -= len as i64 / 64 } let mut t = String::with_capacity(len); for v in a { let Some(x) = v.as_str() else { return 1 }; t.push_str(&x.s) } Ok(Val::string(t)) }
            nat::HAS => { if !matches!(a[0], Val::Str(_) | Val::Range(_) | Val::Bytes(_)) || !flat(&a[1], 0) { return 1 } vm.contains(&a[0], &a[1]).map(Val::bool) }
            nat::CLASS if matches!(low as Sym, s::reversed | s::enumerate | s::zip) => { if !a.iter().all(tame) { return 1 } let c = crate::obj::builtin_class(low as Sym); vm.call(&Val::Class(c), a, NO_KW) }
            nat::CLASS => { if !a.iter().all(|x| flat(x, 2) || matches!(x, Val::Dict(_) | Val::Set(_) | Val::List(_) | Val::Tuple(_)) && matches!(low as Sym, s::list | s::tuple)) { return 1 } let c = crate::obj::builtin_class(low as Sym); vm.call(&Val::Class(c), a, NO_KW) }
            nat::GEN => {
                let r = vm.next(&a[0]);
                ctx.fuel = vm.st.fuel;
                return match r { Ok(Some(v)) => { ctx.give(0, v); 0 } Ok(None) => 3, Err(e) => self.outcome(ctx, Err(e)) };
            }
            nat::SLICE => Ok(Val::Slice(Rc::new(SliceObj { a: a[0].clone(), b: a[1].clone(), c: a[2].clone() }))),
            nat::SET_SPAN => {
                let part = |v: &Val| matches!(v, Val::Int(_) | Val::None);
                if !matches!(&a[1], Val::Slice(x) if part(&x.a) && part(&x.b) && part(&x.c)) || !matches!(a[2], Val::List(_) | Val::Tuple(_) | Val::Str(_) | Val::Range(_)) { return 1 }
                vm.setitem(&a[0], &a[1], a[2].clone()).map(|()| Val::None)
            }
            nat::REST if low >> 16 & 1 != 0 => vm.compare_rest(CMPS[(low & 255) as usize], &a[0], &a[1]),
            nat::REST => vm.inst_binop_from(BINOPS[(low & 255) as usize], &a[0], &a[1], low >> 8 & 1 != 0, if low >> 9 & 1 != 0 { 1 } else { 2 }),
            _ => return 1,
        };
        ctx.fuel = vm.st.fuel;
        self.outcome(ctx, r)
    }
}
/// Items that compare without Python code: no class of the program says how, or there are few and
/// each of them is plain. (The caller goes on with the instruction as a whole otherwise.)
fn heap_ok(asks: bool, v: &Val) -> bool { !asks || flat(v, 3) }
/// A set whose items compare without Python code.
fn plain_set(asks: bool, v: &Val) -> bool { matches!(v, Val::Set(x) if !asks || x.t.try_borrow().is_ok_and(|t| !t.odd)) }
/// `isinstance(x, c)` asks no `__instancecheck__`.
fn plain_class(c: &Val, x: &Val) -> bool {
    let _ = x;
    match c { Val::Class(c) => c.meta.is_none(), Val::Tuple(t) => t.iter().all(|c| matches!(c, Val::Class(c) if c.meta.is_none())), _ => false }
}
/// The only reference to a counted value: it goes when this one goes.
pub fn last(v: &Val) -> bool {
    match v {
        Val::Str(x) => Rc::strong_count(x) == 1, Val::Big(x) => Rc::strong_count(x) == 1, Val::Bytes(x) => Rc::strong_count(x) == 1, Val::List(x) => Rc::strong_count(x) == 1, Val::Tuple(x) => Rc::strong_count(x) == 1,
        Val::Dict(x) => Rc::strong_count(x) == 1, Val::Set(x) => Rc::strong_count(x) == 1, Val::Range(x) => Rc::strong_count(x) == 1, Val::Slice(x) => Rc::strong_count(x) == 1, Val::Func(x) => Rc::strong_count(x) == 1,
        Val::Bound(x) => Rc::strong_count(x) == 1, Val::Class(x) => Rc::strong_count(x) == 1, Val::Inst(x) => Rc::strong_count(x) == 1, Val::Iter(x) => Rc::strong_count(x) == 1, Val::Gen(x) => Rc::strong_count(x) == 1,
        Val::Cell(x) => Rc::strong_count(x) == 1, Val::Other(x) => Rc::strong_count(x) == 1,
        _ => false,
    }
}
const _: u64 = W;

/// Instances that machine code let go, ready to be used again: for each shape of a new instance.
#[derive(Default)]
pub struct Pool { of: Vec<(u32, Vec<Rc<InstObj>>)> }
impl Vm<'_> {
    /// A new instance with the shape `root`; the caller owns the reference.
    fn pooled(&mut self, root: u32) -> u64 {
        let ready = self.st.jit.as_mut().and_then(|c| c.pool.of.iter_mut().find(|p| p.0 == root)).and_then(|p| p.1.pop());
        let o = match ready {
            Some(mut o) => { if let Some(i) = Rc::get_mut(&mut o) { i.id = next_id() } o }
            None => {
                let Some(s) = self.st.shapes.get(root) else { return 0 };
                InstObj::with(s.class.clone(), Attrs::Vec(Vec::with_capacity(s.most as usize)), Load::None)
            }
        };
        let v = Val::Inst(o);
        let w = ptl_pyjit::words(&v)[1];
        std::mem::forget(v);
        w
    }
    /// Release a value that machine code held last.
    pub fn free_value(&mut self, v: Val) {
        if let Val::Inst(mut o) = v {
            let Some(i) = Rc::get_mut(&mut o) else { return };
            let root = i.class.get_mut().root.get();
            if root == 0 || !i.untracked() || !matches!(i.load, Load::None) || i.class.get_mut().del.get() { return }
            let Attrs::Vec(a) = i.attrs.get_mut() else { return };
            if a.iter().any(|x| x.1.nests()) { return }
            a.clear();
            i.shape.set(root);
            i.fin.set(false);
            let Some(c) = self.st.jit.as_mut() else { return };
            match c.pool.of.iter_mut().find(|p| p.0 == root) { Some(p) => if p.1.len() < 64 { p.1.push(o) }, None => if c.pool.of.len() < 64 { c.pool.of.push((root, vec![o])) } }
        }
    }
}
