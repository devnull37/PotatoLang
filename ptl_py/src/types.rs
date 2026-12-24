//! Methods of the builtin types.
use crate::ast::{BinOp, CmpOp, UnOp};
use crate::bigint::BigInt;
use crate::numfmt;
use crate::obj::{bt, bt_class};
use crate::ops::*;
use crate::regex::{Mode, Regex};
use crate::sym::{s, Sym};
use crate::val::*;
use crate::vm::*;
use std::collections::VecDeque;
use std::cell::Cell;
use std::rc::Rc;

const OBJECT_M: &[Sym] = &[s::__init__, s::__new__, s::__repr__, s::__str__, s::__eq__, s::__ne__, s::__lt__, s::__le__, s::__gt__, s::__ge__, s::__hash__, s::__format__, s::__getattribute__, s::__setattr__, s::__delattr__, s::__dir__, s::__sizeof__, s::__init_subclass__, s::__reduce__, s::__class__, s::__getstate__];
const TYPE_M: &[Sym] = &[s::mro, s::__subclasses__, s::__call__, s::__instancecheck__, s::__subclasscheck__, s::__prepare__, s::__or__, s::__ror__];
const SEQ_CMP: &[Sym] = &[s::__len__, s::__iter__, s::__getitem__, s::__contains__, s::__add__, s::__mul__, s::__rmul__];
const NUM_M: &[Sym] = &[s::__add__, s::__sub__, s::__mul__, s::__truediv__, s::__floordiv__, s::__mod__, s::__pow__, s::__radd__, s::__rsub__, s::__rmul__, s::__rtruediv__, s::__rfloordiv__, s::__rmod__, s::__rpow__, s::__neg__, s::__pos__, s::__abs__, s::__int__, s::__float__, s::__bool__, s::__round__, s::__divmod__, s::__rdivmod__, s::__trunc__, s::__floor__, s::__ceil__, s::conjugate, s::as_integer_ratio, s::is_integer];
const INT_M: &[Sym] = &[s::bit_length, s::bit_count, s::to_bytes, s::__and__, s::__or__, s::__xor__, s::__lshift__, s::__rshift__, s::__rand__, s::__ror__, s::__rxor__, s::__invert__, s::__index__, s::from_bytes];
const STR_M: &[Sym] = &[s::upper, s::lower, s::strip, s::lstrip, s::rstrip, s::split, s::rsplit, s::splitlines, s::join, s::replace, s::find, s::rfind, s::index, s::rindex, s::count, s::startswith, s::endswith, s::isdigit, s::isalpha, s::isalnum, s::isspace, s::isupper, s::islower, s::istitle, s::isdecimal, s::isnumeric, s::isidentifier, s::isprintable, s::isascii, s::title, s::capitalize, s::swapcase, s::casefold, s::center, s::ljust, s::rjust, s::zfill, s::encode, s::partition, s::rpartition, s::expandtabs, s::translate, s::maketrans, s::format, s::format_map, s::removeprefix, s::removesuffix, s::__mod__, s::__rmod__];
const BYTES_M: &[Sym] = &[s::decode, s::__bytes__, s::hex, s::split, s::strip, s::lstrip, s::rstrip, s::find, s::rfind, s::index, s::rindex, s::count, s::startswith, s::endswith, s::join, s::replace, s::upper, s::lower, s::swapcase, s::isdigit, s::isalpha, s::isalnum, s::isspace, s::istitle, s::isascii, s::ljust, s::rjust, s::center, s::zfill, s::partition, s::rpartition, s::splitlines, s::rsplit, s::expandtabs, s::removeprefix, s::removesuffix, s::title, s::capitalize, s::translate, s::isupper, s::islower, s::maketrans, s::fromhex, s::__mod__];
const BYTEARRAY_M: &[Sym] = &[s::append, s::extend, s::pop, s::insert, s::remove, s::clear, s::reverse, s::copy, s::__setitem__, s::__delitem__, s::__iadd__, s::__imul__];
const LIST_M: &[Sym] = &[s::append, s::extend, s::insert, s::remove, s::pop, s::clear, s::index, s::count, s::sort, s::reverse, s::copy, s::__setitem__, s::__delitem__, s::__iadd__, s::__imul__, s::__reversed__];
const TUPLE_M: &[Sym] = &[s::index, s::count];
const DICT_M: &[Sym] = &[s::get, s::keys, s::values, s::items, s::pop, s::popitem, s::setdefault, s::update, s::clear, s::copy, s::__len__, s::__iter__, s::__getitem__, s::__setitem__, s::__delitem__, s::__contains__, s::__or__, s::__ior__, s::__reversed__, s::fromkeys];
const SET_M: &[Sym] = &[s::union, s::intersection, s::difference, s::symmetric_difference, s::issubset, s::issuperset, s::isdisjoint, s::copy, s::__len__, s::__iter__, s::__contains__, s::__and__, s::__or__, s::__sub__, s::__xor__];
const MSET_M: &[Sym] = &[s::add, s::remove, s::discard, s::pop, s::clear, s::update, s::intersection_update, s::difference_update, s::symmetric_difference_update, s::__iand__, s::__ior__, s::__isub__, s::__ixor__];
const GEN_M: &[Sym] = &[s::send, s::throw, s::close, s::__iter__, s::__next__];
const DEQUE_M: &[Sym] = &[s::append, s::appendleft, s::pop, s::popleft, s::extend, s::extendleft, s::rotate, s::clear, s::copy, s::count, s::index, s::insert, s::remove, s::reverse, s::__len__, s::__iter__, s::__getitem__, s::__setitem__, s::__delitem__, s::__contains__, s::__reversed__, s::__add__, s::__iadd__];
const EXC_M: &[Sym] = &[s::with_traceback, s::add_note, s::__setstate__, s::split, s::subgroup, s::derive];
const FILE_M: &[Sym] = &[s::read, s::write, s::readline, s::readlines, s::writelines, s::seek, s::tell, s::truncate, s::flush, s::close, s::getvalue, s::readable, s::writable, s::seekable, s::isatty, s::fileno, s::getbuffer, s::read1, s::readinto, s::__enter__, s::__exit__, s::__iter__, s::__next__];

/// Method names of a native type (without those of `object`).
pub fn method_names(t: Bt) -> Vec<&'static Sym> {
    let l: &[&'static [Sym]] = match t {
        Bt::Object => &[OBJECT_M], Bt::Type => &[TYPE_M], Bt::Int | Bt::Bool => &[NUM_M, INT_M], Bt::Float => &[NUM_M, &[s::hex, s::fromhex]], Bt::Complex => &[&[s::conjugate, s::__complex__, s::__abs__, s::__neg__, s::__pos__, s::__add__, s::__radd__, s::__sub__, s::__rsub__, s::__mul__, s::__rmul__, s::__truediv__, s::__rtruediv__, s::__pow__, s::__rpow__, s::__bool__]], Bt::Str => &[STR_M, SEQ_CMP], Bt::Bytes => &[BYTES_M, SEQ_CMP], Bt::ByteArray => &[BYTES_M, BYTEARRAY_M, SEQ_CMP],
        Bt::List => &[LIST_M, SEQ_CMP], Bt::Tuple => &[TUPLE_M, SEQ_CMP], Bt::Dict => &[DICT_M], Bt::DefaultDict => &[DICT_M, &[s::__missing__]], Bt::Set => &[SET_M, MSET_M], Bt::FrozenSet => &[SET_M],
        Bt::Range => &[&[s::index, s::count, s::__len__, s::__iter__, s::__getitem__, s::__contains__, s::__reversed__]], Bt::Slice => &[&[s::indices]], Bt::Function => &[&[s::__call__, s::__get__]], Bt::Native | Bt::Method | Bt::NativeMethod => &[&[s::__call__]],
        Bt::Generator => &[GEN_M], Bt::Coroutine => &[&[s::send, s::throw, s::close, s::__await__]], Bt::AsyncGen => &[&[s::__aiter__, s::__anext__, s::asend, s::aclose, s::athrow]], Bt::Awaitable => &[&[s::__await__, s::__iter__, s::__next__, s::send, s::throw, s::close]],
        Bt::Iter | Bt::Enumerate | Bt::Zip | Bt::Map | Bt::Filter | Bt::Reversed => &[&[s::__iter__, s::__next__, s::__length_hint__]],
        Bt::Exc => &[EXC_M], Bt::Property => &[&[s::getter, s::setter, s::deleter, s::__get__, s::__set__]], Bt::StaticMethod | Bt::ClassMethod => &[&[s::__get__, s::__call__]],
        Bt::Deque => &[DEQUE_M], Bt::Pattern => &[&[s::search, s::match_, s::fullmatch, s::findall, s::finditer, s::sub, s::subn, s::split]],
        Bt::Match => &[&[s::group, s::groups, s::groupdict, s::start, s::end, s::span, s::expand, s::__getitem__]],
        Bt::Keys | Bt::Items => &[&[s::__len__, s::__iter__, s::__contains__, s::isdisjoint, s::__and__, s::__or__, s::__sub__, s::__xor__, s::__reversed__]], Bt::Values => &[&[s::__len__, s::__iter__, s::__reversed__]],
        Bt::StringIO | Bt::BytesIO | Bt::File | Bt::Stream => &[FILE_M], Bt::Lru => &[&[s::cache_info, s::cache_clear, s::cache_parameters, s::__call__, s::__get__]], Bt::Partial => &[&[s::__call__]],
        Bt::MemoryView => &[&[s::tobytes, s::tolist, s::hex, s::release, s::toreadonly, s::cast, s::__enter__, s::__exit__, s::__len__, s::__getitem__, s::__iter__, s::__contains__]], Bt::Hash => &[&[s::update, s::hexdigest, s::digest, s::copy]], Bt::Rng => &[&[s::random, s::getrandbits, s::seed, s::getstate, s::setstate]],
        Bt::MapProxy => &[&[s::get, s::keys, s::values, s::items, s::copy, s::__len__, s::__iter__, s::__getitem__, s::__contains__]], Bt::Alias => &[&[s::__call__, s::__mro_entries__, s::__getitem__, s::__or__]], Bt::Union => &[&[s::__or__]],
        Bt::Nd => crate::nd::METHODS, Bt::Handle => &[&[s::__or__]],
        _ => &[],
    };
    l.iter().flat_map(|x| x.iter()).collect()
}
/// Whether native type `t` itself (not `object`) defines `n`, so that a lookup along an MRO ends there.
pub fn defines(t: Bt, n: Sym) -> bool {
    if matches!(t, Bt::Object | Bt::Exc | Bt::Type) { return false }
    match n {
        s::__eq__ | s::__ne__ | s::__lt__ | s::__le__ | s::__gt__ | s::__ge__ | s::__repr__ | s::__hash__ => true,
        s::__str__ => t == Bt::Str,
        s::__format__ => matches!(t, Bt::Int | Bt::Bool | Bt::Float | Bt::Str | Bt::Complex),
        s::__init__ => matches!(t, Bt::List | Bt::Dict | Bt::DefaultDict | Bt::Set | Bt::ByteArray | Bt::Deque),
        s::__new__ => false,
        n => has_method(t, n),
    }
}
/// One bit per well-known name: does type `t` define the method?
fn method_bits(t: Bt) -> &'static [u64] {
    static BITS: [std::sync::OnceLock<Vec<u64>>; 96] = [const { std::sync::OnceLock::new() }; 96];
    BITS[t as usize].get_or_init(|| ptl_rt::sandbox::outside(|| {
        let mut v = vec![0u64; (crate::sym::STATIC_COUNT as usize).div_ceil(64)];
        for n in method_names(t) { v[*n as usize / 64] |= 1 << (*n % 64) }
        v
    }))
}
#[inline]
pub fn has_method(t: Bt, n: Sym) -> bool {
    method_bits(t).get(n as usize / 64).is_some_and(|w| w >> (n % 64) & 1 != 0)
}
/// Methods called on the class itself.
pub fn has_class_method(t: Bt, n: Sym) -> bool {
    matches!((t, n), (Bt::Dict | Bt::DefaultDict, s::fromkeys) | (Bt::Int | Bt::Bool, s::from_bytes) | (Bt::Bytes | Bt::ByteArray | Bt::Float, s::fromhex) | (Bt::Str | Bt::Bytes | Bt::ByteArray, s::maketrans))
}

/// Methods that read their keywords themselves.
fn takes_keywords(v: &Val, n: Sym) -> bool {
    match v {
        _ if matches!(n, s::__init__ | s::__new__ | s::__init_subclass__ | s::__call__) => true,
        Val::Str(_) => n == s::format,
        Val::Dict(_) => matches!(n, s::update | s::subtract),
        Val::List(_) => n == s::sort,
        Val::Class(_) => true,
        Val::Other(o) => matches!(o.o, Other::Regex(..) | Other::Nd(..) | Other::Proxy(..) | Other::Alias { .. } | Other::Static(..) | Other::ClassM(..) | Other::Lru { .. } | Other::Partial { .. }),
        _ => false,
    }
}

/// Parameters that can be given by keyword: the position of the first one, then names and defaults.
fn keyword_params(v: &Val, n: Sym) -> (usize, Vec<(Sym, Val)>) {
    let bytes = matches!(v, Val::Bytes(_)) || matches!(v, Val::Other(o) if matches!(o.o, Other::ByteArray(..)));
    let text = bytes || matches!(v, Val::Str(_));
    match n {
        s::split | s::rsplit if text => (0, vec![(s::sep, Val::None), (s::maxsplit, Val::Int(-1))]),
        s::splitlines if text => (0, vec![(s::keepends, Val::Bool(Flag::F))]),
        s::expandtabs if text => (0, vec![(s::tabsize, Val::Int(8))]),
        s::encode | s::decode if text => (0, vec![(s::encoding, Val::str("utf-8")), (s::errors, Val::str("strict"))]),
        s::replace if matches!(v, Val::Str(_)) => (2, vec![(s::count, Val::Int(-1))]),
        s::translate if bytes => (1, vec![(s::delete, Val::bytes(vec![]))]),
        s::hex if bytes => (0, vec![(s::sep, Val::None), (s::bytes_per_sep, Val::Int(1))]),
        s::to_bytes => (0, vec![(s::length, Val::Int(1)), (s::byteorder, Val::str("big"))]),
        s::groups | s::groupdict => (0, vec![(s::default, Val::None)]),
        s::popitem if matches!(v, Val::Dict(_)) => (0, vec![(s::last, Val::Bool(Flag::T))]),
        s::move_to_end => (0, vec![(s::key, Val::None), (s::last, Val::Bool(Flag::T))]),
        s::most_common => (0, vec![(s::n, Val::None)]),
        s::setdefault if matches!(v, Val::Dict(_)) => (0, vec![(s::key, Val::None), (s::default, Val::None)]),
        _ => (0, vec![]),
    }
}

/// How many positional arguments a native method takes.
fn method_arity(v: &Val, n: Sym) -> Option<(usize, usize)> {
    let dict = matches!(v, Val::Dict(_));
    Some(match n {
        s::upper | s::lower | s::casefold | s::swapcase | s::title | s::capitalize | s::isdigit | s::isalpha | s::isalnum | s::isspace | s::isupper | s::islower | s::istitle | s::isdecimal | s::isnumeric | s::isidentifier | s::isprintable | s::isascii
        | s::keys | s::items | s::popitem | s::clear | s::reverse | s::sort | s::popleft | s::appendleft if n != s::appendleft => (0, 0),
        s::values if !matches!(v, Val::Other(_)) => (0, 0),
        s::copy if !matches!(v, Val::Other(o) if matches!(o.o, Other::Nd(..) | Other::Proxy(..))) => (0, 0),
        s::count if matches!(v, Val::List(_) | Val::Tuple(_) | Val::Range(_)) || matches!(v, Val::Other(o) if matches!(o.o, Other::Deque(..))) => (1, 1),
        s::index if matches!(v, Val::Range(_)) => (1, 1),
        s::bit_length | s::bit_count | s::conjugate | s::as_integer_ratio | s::is_integer | s::hexdigest | s::tell | s::getvalue | s::random | s::getstate | s::groupdict | s::cache_info | s::cache_clear | s::__len__ | s::__iter__ | s::__next__ | s::__neg__ | s::__pos__ | s::__abs__
        | s::__invert__ | s::__int__ | s::__float__ | s::__bool__ | s::__index__ | s::__trunc__ | s::__floor__ | s::__ceil__ | s::__str__ | s::__repr__ | s::__hash__ | s::__reversed__ => (if n == s::groupdict { return Some((0, 1)) } else { 0 }, 0),
        s::append | s::appendleft | s::extend | s::extendleft | s::remove | s::add | s::discard | s::join | s::removeprefix | s::removesuffix | s::partition | s::rpartition | s::zfill | s::format_map | s::issubset | s::issuperset | s::isdisjoint | s::symmetric_difference
        | s::symmetric_difference_update | s::writelines | s::getrandbits | s::setstate | s::send | s::asend | s::deleter | s::with_traceback | s::add_note | s::expand | s::write | s::indices | s::derive | s::subgroup => (1, 1),
        s::__add__ | s::__sub__ | s::__mul__ | s::__truediv__ | s::__floordiv__ | s::__mod__ | s::__and__ | s::__or__ | s::__xor__ | s::__lshift__ | s::__rshift__ | s::__radd__ | s::__rsub__ | s::__rmul__ | s::__rtruediv__ | s::__rfloordiv__ | s::__rmod__ | s::__rand__ | s::__ror__ | s::__rxor__
        | s::__iadd__ | s::__iand__ | s::__ior__ | s::__isub__ | s::__ixor__ | s::__divmod__ | s::__rdivmod__ | s::__getitem__ | s::__delitem__ | s::__contains__ | s::__missing__ | s::__instancecheck__ | s::__subclasscheck__ | s::__eq__ | s::__ne__ | s::__lt__ | s::__le__ | s::__gt__ | s::__ge__ | s::__format__ | s::__getattribute__ | s::__delattr__ => (1, 1),
        s::__setitem__ | s::__setattr__ | s::__set__ | s::insert => (2, 2), s::__get__ | s::move_to_end => (1, 2), s::athrow => (1, 3), s::__pow__ | s::__rpow__ => (1, 2),
        s::center | s::ljust | s::rjust | s::get | s::setdefault if !matches!(v, Val::Other(_)) => (1, 2),
        s::get | s::setdefault => (1, 2),
        s::translate | s::replace => (if n == s::replace { 2 } else { 1 }, if n == s::replace { 3 } else { 2 }),
        s::find | s::rfind | s::index | s::rindex | s::count | s::startswith | s::endswith => (1, 3),
        s::pop if dict => (1, 2), s::pop if matches!(v, Val::List(_)) => (0, 1), s::pop if matches!(v, Val::Set(_)) || matches!(v, Val::Other(o) if matches!(o.o, Other::Deque(..))) => (0, 0), s::pop | s::rotate => (0, 1),
        s::strip | s::lstrip | s::rstrip | s::expandtabs | s::splitlines | s::read | s::readline | s::readlines | s::truncate | s::groups | s::start | s::end | s::span | s::seed => (0, 1), s::encode | s::decode | s::hex => (0, 2),
        s::split | s::rsplit if matches!(v, Val::Str(_) | Val::Bytes(_)) => (0, 2),
        s::search | s::match_ | s::fullmatch | s::findall | s::finditer => (1, 3), s::sub | s::subn => (2, 3), s::seek => (1, 2), s::throw => (1, 3), s::setter | s::getter => (1, 1),
        _ => return None,
    })
}

fn opt<'a>(args: &'a [Val], kw: Kw<'a>, i: usize, n: Sym) -> Option<&'a Val> { args.get(i).or_else(|| kw_get(kw, n)) }

impl Vm<'_> {
    #[cold]
    fn bad_method_args(&mut self, v: &Val, n: Sym, k: usize, lo: usize, hi: usize, kw: Kw) -> R<Val> {
        let (m, t) = (self.nm(n).to_string(), self.type_name(v));
        if n == s::sort && matches!(v, Val::List(_)) { return self.type_err("sort() takes no positional arguments") }
        if !kw.is_empty() && (hi == 0 || k < lo) { return self.type_err(format!("{t}.{m}() takes no keyword arguments")) }
        self.type_err(match (lo, hi) {
            (0, 0) => format!("{t}.{m}() takes no arguments ({k} given)"),
            (1, 1) => format!("{t}.{m}() takes exactly one argument ({k} given)"),
            _ if lo == hi => format!("{m} expected {lo} arguments, got {k}"),
            _ if n == s::replace && k < lo => format!("replace() takes at least 2 positional arguments ({k} given)"),
            _ if k < lo => format!("{m} expected at least {lo} argument{}, got {k}", if lo == 1 { "" } else { "s" }),
            _ if matches!(n, s::split | s::rsplit | s::encode | s::decode | s::expandtabs | s::splitlines) => format!("{m}() takes at most {hi} argument{} ({} given)", if hi == 1 { "" } else { "s" }, k + kw.len()),
            _ => format!("{m} expected at most {hi} argument{}, got {k}", if hi == 1 { "" } else { "s" }),
        })
    }
    fn bind_keywords(&mut self, v: &Val, n: Sym, args: &[Val], kw: Kw) -> R<(Vec<Val>, Vec<(Sym, Val)>)> {
        let (first, params) = keyword_params(v, n);
        let (mut a, mut rest, mut slots) = (args.to_vec(), vec![], vec![None; params.len()]);
        for (k, x) in kw {
            match params.iter().position(|p| p.0 == *k) {
                Some(i) if args.len() <= first + i => slots[i] = Some(x.clone()),
                Some(_) => { let t = format!("{}() got multiple values for argument '{}'", self.nm(n), self.nm(*k)); return self.type_err(t) }
                None if *k == s::signed && n == s::to_bytes => rest.push((*k, x.clone())),
                None => {
                    let t = if params.is_empty() { format!("{}.{}() takes no keyword arguments", self.type_name(v), self.nm(n)) } else { format!("{}() got an unexpected keyword argument '{}'", self.nm(n), self.nm(*k)) };
                    return self.type_err(t);
                }
            }
        }
        if let Some(last) = slots.iter().rposition(Option::is_some) {
            if args.len() < first { let t = format!("{}() takes at least {first} positional arguments ({} given)", self.nm(n), args.len()); return self.type_err(t) }
            for i in args.len() - first..=last { a.push(slots[i].take().unwrap_or_else(|| params[i].1.clone())) }
        }
        Ok((a, rest))
    }

    /// Check a native call: `lo..=hi` arguments and only the keywords in `kws`.
    #[inline]
    pub fn arity(&mut self, name: &str, args: &[Val], lo: usize, hi: usize, kw: Kw, kws: &[Sym]) -> R<()> {
        if kw.is_empty() && args.len() >= lo && args.len() <= hi { return Ok(()) }
        self.arity_slow(name, args, lo, hi, kw, kws)
    }
    /// `arity` for method `n`: the name is looked up only for the message.
    #[inline]
    pub fn arity_sym(&mut self, n: Sym, args: &[Val], lo: usize, hi: usize, kw: Kw, kws: &[Sym]) -> R<()> {
        if kw.is_empty() && args.len() >= lo && args.len() <= hi { return Ok(()) }
        let name = self.nm(n).to_string();
        self.arity_slow(&name, args, lo, hi, kw, kws)
    }
    #[cold]
    #[inline(never)]
    fn arity_slow(&mut self, name: &str, args: &[Val], lo: usize, hi: usize, kw: Kw, kws: &[Sym]) -> R<()> {
        if let Some(k) = kw.iter().find(|k| !kws.contains(&k.0)) {
            if kws.is_empty() { return self.type_err(format!("{name}() takes no keyword arguments")) }
            let t = format!("{name}() got an unexpected keyword argument '{}'", self.nm(k.0));
            return self.type_err(t);
        }
        let n = args.len();
        if n < lo || n > hi {
            let t = if lo == hi { match lo { 0 => format!("{name}() takes no arguments ({n} given)"), 1 => format!("{name}() takes exactly one argument ({n} given)"), _ => format!("{name} expected {lo} arguments, got {n}") } }
                else if n < lo { format!("{name} expected at least {lo} argument{}, got {n}", if lo == 1 { "" } else { "s" }) } else { format!("{name} expected at most {hi} argument{}, got {n}", if hi == 1 { "" } else { "s" }) };
            return self.type_err(t);
        }
        Ok(())
    }

    /// Move leading keyword arguments into their positions (`names` in order).
    pub fn lead(&mut self, name: &str, a: &[Val], kw: Kw, names: &[Sym]) -> R<(Vec<Val>, Vec<(Sym, Val)>)> {
        let (mut v, mut rest) = (a.to_vec(), kw.to_vec());
        while v.len() < names.len() { match rest.iter().position(|k| k.0 == names[v.len()]) { Some(i) => v.push(rest.remove(i).1), None => break } }
        if let Some(k) = rest.iter().find(|k| names.iter().take(a.len()).any(|n| *n == k.0)) { let t = format!("{name}() got multiple values for argument '{}'", self.nm(k.0)); return self.type_err(t) }
        Ok((v, rest))
    }

    /// `T.method(me, ...)`.
    pub fn call_unbound(&mut self, t: Bt, n: Sym, me: &Val, args: &[Val], kw: Kw) -> R<Val> {
        if n == s::__new__ {
            let Val::Class(c) = me else { return self.type_err("object.__new__(X): X is not a type object") };
            if t == Bt::Type { return if args.len() == 1 { Ok(Val::Class(self.class_of(&args[0]))) } else { self.type_new(Some(c.clone()), args, kw) } }
            if c.builtin && !c.is_exc() { return self.construct(c, args, kw) }
            let init = self.flags(c).init || self.flags(c).new;
            return self.new_object(c, args, kw, init && matches!(c.native, Bt::Object | Bt::Exc | Bt::List | Bt::Dict | Bt::Set | Bt::DefaultDict));
        }
        if t == Bt::Type { return self.guard(|vm| vm.type_method(me, n, args, kw)) }
        if t != Bt::Object {
            let have = bt(me.base());
            let ok = have == t || matches!((t, have), (Bt::Int, Bt::Bool) | (Bt::Dict, Bt::DefaultDict) | (Bt::Set, Bt::FrozenSet)) || t == Bt::Exc;
            if !ok { let m = format!("descriptor '{}' for '{}' objects doesn't apply to a '{}' object", self.nm(n), crate::obj::bt_name(t), self.type_name(me)); return self.type_err(m) }
        }
        self.call_native_method(me, n, args, kw)
    }

    /// Call builtin method `n`; overrides in Python classes are not looked at (this is what
    /// `super()` and explicit `list.append(x, …)` reach).
    pub fn call_native_method(&mut self, me: &Val, n: Sym, args: &[Val], kw: Kw) -> R<Val> {
        self.guard(|vm| vm.native_method(me, n, args, kw))
    }
    fn native_method(&mut self, me: &Val, n: Sym, args: &[Val], kw: Kw) -> R<Val> {
        self.tick(2)?;
        let v = me.base();
        // class methods reached through an instance
        if matches!(n, s::fromkeys | s::from_bytes | s::fromhex | s::maketrans) && !matches!(v, Val::Class(_)) { let c = self.class_of(me); if has_class_method(c.native, n) { return self.type_method(&Val::Class(c), n, args, kw) } }
        // native methods read positions only: keywords are bound to them here
        let bound;
        let (args, kw) = if kw.is_empty() || takes_keywords(v, n) { (args, kw) } else { bound = self.bind_keywords(v, n, args, kw)?; (&bound.0[..], &bound.1[..]) };
        if let Some((lo, hi)) = method_arity(v, n) {
            let k = args.len();
            // only the pattern and array methods take a required argument by keyword
            let named = k + kw.len() >= lo && matches!(v, Val::Other(o) if matches!(o.o, Other::Regex(..) | Other::Nd(..)));
            if k > hi || (k < lo && !named) || (!kw.is_empty() && hi == 0 && n != s::sort) { return self.bad_method_args(v, n, k, lo, hi, kw) }
        }
        let r = match v {
            Val::Str(t) => str_method(self, &t.clone(), n, args, kw)?,
            Val::List(l) => list_method(self, &l.clone(), n, args, kw)?,
            Val::Dict(d) => dict_method(self, me, &d.clone(), n, args, kw)?,
            Val::Set(x) => set_method(self, me, &x.clone(), n, args, kw)?,
            Val::Tuple(t) => { let t = t.clone(); match n { s::index => return self.find_in(Seq::T(&t), args, ""), s::count => { self.arity("count", args, 1, 1, kw, &[])?; Some(Val::Int(self.scan_eq(Seq::T(&t), &args[0], 0, usize::MAX, false)?.0)) } _ => None } }
            Val::Int(_) | Val::Bool(_) | Val::Big(_) | Val::Float(_) => num_method(self, v, n, args, kw)?,
            Val::Bytes(b) => { let b = b.clone(); bytes_method(self, &b, None, n, args, kw)? }
            Val::Range(r) => match n {
                s::index => { let x = args.first().cloned().unwrap_or(Val::None); if matches!(x, Val::Inst(_)) && x.num().is_none() { let r = r.clone(); return match self.range_find(&r, &x)? { Some(i) => Ok(Val::Int(i)), None => self.value_err("sequence.index(x): x not in sequence") } } if self.contains(v, &x)? { let k = match x.num() { Some(Num::F(f)) => f as i64, _ => x.small().unwrap_or(0) }; return Ok(Val::Int(((k as i128 - r.start as i128) / r.step as i128) as i64)) } if !matches!(x.num(), Some(Num::I(_) | Num::B(_))) { return self.value_err("sequence.index(x): x not in sequence") } let t = self.repr(&x)?; return self.value_err(format!("{t} is not in range")) }
                s::count => {
                    let x = args.first().cloned().unwrap_or(Val::None);
                    // An object with its own `__eq__` can be equal to more than one item.
                    if matches!(x, Val::Inst(_)) && x.num().is_none() && self.dunder(&x, s::__eq__).is_some() {
                        let (r, mut k) = (r.clone(), 0);
                        for i in 0..r.len() { self.tick(1)?; k += self.eq(&Val::Int(r.at(i)), &x)? as i64 }
                        return Ok(Val::Int(k));
                    }
                    Some(Val::Int(self.contains(v, &x)? as i64))
                }
                _ => None,
            },
            Val::Slice(x) if n == s::indices => { let k = args.first().cloned().unwrap_or(Val::Int(0)); let len = self.index(&k)?; if len < 0 { return self.value_err("length should not be negative") } let (a, st, c) = self.span(&x.clone(), len as usize)?; let stop = if x.b.is_none() { if st > 0 { len } else { -1 } } else { let b = self.clamp_index(&x.b, crate::ops::BAD_BOUND)?; let b = if b < 0 { b + len } else { b }; if st > 0 { b.clamp(0, len) } else { b.clamp(-1, len - 1) } }; let _ = c; Some(Val::tuple(vec![Val::Int(a), Val::Int(stop), Val::Int(st)])) }
            Val::Gen(g) => { let g = g.clone(); gen_method(self, v, &g, n, args)? }
            Val::Iter(_) => match n { s::__iter__ => Some(v.clone()), s::__length_hint__ => Some(Val::Int(0)), _ => None },
            Val::Inst(i) if matches!(i.load, Load::Exc(_)) => exc_method(self, me, &i.clone(), n, args, kw)?,
            Val::Func(_) | Val::Bound(_) | Val::NFunc(_) | Val::NMethod(..) => match n { s::__call__ => return self.call(v, args, kw), s::__get__ => return Ok(if args.first().is_none_or(Val::is_none) { v.clone() } else { Val::Bound(Rc::new(BoundObj { f: v.clone(), me: args[0].clone() })) }), _ => None },
            Val::Class(_) if has_method(Bt::Type, n) || matches!(n, s::fromkeys | s::from_bytes | s::fromhex | s::maketrans | s::__init_subclass__) => return self.type_method(me, n, args, kw),
            Val::Other(o) => other_method(self, me, &o.clone(), n, args, kw)?,
            _ => None,
        };
        if let Some(v) = r { return Ok(v) }
        self.object_method(me, n, args, kw)
    }

    /// `index` of a list or tuple (`list` is `Some` for the message of a list).
    fn find_in(&mut self, seq: Seq, args: &[Val], kind: &str) -> R<Val> {
        self.arity("index", args, 1, 3, NO_KW, &[])?;
        let n = seq.len() as i64;
        // (no end at `n`: a `__eq__` may make the list longer)
        let b = |vm: &mut Self, i: usize, d: usize| -> R<usize> { match args.get(i) { Some(v) => { let k = vm.clamp_index(v, "slice indices must be integers or have an __index__ method")?; Ok(us(if k < 0 { (k + n).max(0) } else { k })) } None => Ok(d) } };
        let (a, e) = (b(self, 1, 0)?, b(self, 2, usize::MAX)?);
        if a < e { if let (_, Some(i)) = self.scan_eq(seq, &args[0], a, e, true)? { return Ok(Val::Int(i as i64)) } }
        if kind.is_empty() { self.value_err("tuple.index(x): x not in tuple") } else { let t = self.repr(&args[0])?; self.value_err(format!("{t} is not in {kind}")) }
    }
    /// Count the items of `seq[from..to]` equal to `x`, or find the first one. A list may change
    /// while user code runs, so it is looked at again after each such call.
    fn scan_eq(&mut self, seq: Seq, x: &Val, from: usize, to: usize, first: bool) -> R<(i64, Option<usize>)> {
        let simple = matches!(x, Val::Int(_) | Val::Float(_) | Val::Bool(_) | Val::Str(_) | Val::None | Val::Bytes(_));
        // long texts: the compared bytes are paid for, not only the items
        let long = match x { Val::Str(s) if s.s.len() >= 256 => s.s.len(), Val::Bytes(b) if b.len() >= 256 => b.len(), _ => 0 };
        let (mut i, mut count) = (from, 0i64);
        loop {
            let guard = match &seq { Seq::L(l) => Some(l.v.borrow()), Seq::T(_) => None };
            let xs: &[Val] = match (&guard, &seq) { (Some(g), _) => g, (None, Seq::T(t)) => t, _ => &[] };
            let end = to.min(xs.len());
            let lim = end.min(i.saturating_add(4096));
            let mut j = i;
            let mut slow = None;
            let mut bytes = 0usize;
            while j < lim {
                if long != 0 && match (&xs[j], x) { (Val::Str(a), Val::Str(_)) => a.s.len() == long, (Val::Bytes(a), Val::Bytes(_)) => a.len() == long, _ => false } { bytes += long }
                match if simple { fast_eq(&xs[j], x) } else { None } {
                    Some(true) => { count += 1; if first { self.tick((j - i + 1) as u64 + bytes as u64 / 256)?; return Ok((count, Some(j))) } }
                    Some(false) => {}
                    None => { slow = Some(xs[j].clone()); break }
                }
                j += 1;
            }
            self.tick((j - i) as u64 + 1 + bytes as u64 / 256)?;
            if let Some(y) = slow {
                drop(guard);
                if self.eq(&y, x)? { count += 1; if first { return Ok((count, Some(j))) } }
                i = j + 1;
            } else if j >= end { return Ok((count, None)) } else { i = j }
        }
    }

    /// Dunder methods every object has.
    fn object_method(&mut self, me: &Val, n: Sym, args: &[Val], kw: Kw) -> R<Val> {
        let base = me.base().clone();
        let inst = matches!(me, Val::Inst(_)) && !matches!(base, Val::Inst(_));
        if let (Some((op, refl)), [b]) = (dunder_op(n), args) {
            let b = b.base().clone();
            let r = if refl { self.native_binop(op, &b, &base, false)? } else { self.native_binop(op, &base, &b, matches!(n, s::__iadd__ | s::__ior__ | s::__iand__ | s::__isub__ | s::__ixor__ | s::__imul__))? };
            return Ok(match r { Some(v) if inst && v.is(&base) && !matches!(v, Val::Int(_) | Val::Str(_) | Val::Float(_)) => me.clone(), Some(v) => v, None => Val::NotImpl });
        }
        let cmp = match n { s::__eq__ => Some(CmpOp::Eq), s::__ne__ => Some(CmpOp::Ne), s::__lt__ => Some(CmpOp::Lt), s::__le__ => Some(CmpOp::Le), s::__gt__ => Some(CmpOp::Gt), s::__ge__ => Some(CmpOp::Ge), _ => None };
        if let (Some(op), Some(o)) = (cmp, args.first()) {
            let o = o.base().clone();
            if matches!(base, Val::Inst(_)) || matches!(o, Val::Inst(_)) {
                if op == CmpOp::Eq { return Ok(if me.is(&args[0]) { Val::Bool(Flag::T) } else { Val::NotImpl }) }
                if op == CmpOp::Ne { return match self.call_dunder(me, s::__eq__, args)? { Some(Val::NotImpl) | None => Ok(if me.is(&args[0]) { Val::Bool(Flag::F) } else { Val::NotImpl }), Some(v) => Ok(Val::bool(!Flag::new(self.truth(&v)?).get())) } }
                return Ok(Val::NotImpl);
            }
            if matches!(op, CmpOp::Eq | CmpOp::Ne) && bt(&base) != bt(&o) && !(base.num().is_some() && o.num().is_some()) && !matches!((bt(&base), bt(&o)), (Bt::Set | Bt::FrozenSet, Bt::Set | Bt::FrozenSet) | (Bt::Dict | Bt::DefaultDict, Bt::Dict | Bt::DefaultDict)) { return Ok(Val::NotImpl) }
            return match self.compare(op, &base, &o) { Err(e) if self.is_exc(&e, s::TypeError) => Ok(Val::NotImpl), r => r };
        }
        Ok(match n {
            s::__init__ => {
                // `super().__init__(...)` of a container subclass fills it
                if let (Val::Inst(_), false) = (me, args.is_empty() && kw.is_empty()) {
                    match &base {
                        Val::List(l) => { if !kw.is_empty() { return self.type_err("list() takes no keyword arguments") } if let Some(x) = args.first() { let xs = self.collect(x)?; self.grow(l, xs)? } }
                        Val::Dict(d) => { let a = match args.split_first() { Some((f, rest)) if d.isdefault => { if !f.is_none() { *d.factory.borrow_mut() = Some(f.clone()) } rest } _ => args }; if let Some(a) = a.first() { self.dict_update(d, a)? } for (k, v) in kw { let k = self.name_val(*k); self.dict_set(d, k, v.clone())? } }
                        Val::Set(x) => if let (false, Some(v)) = (x.frozen, args.first()) { self.set_update(x, v)? },
                        Val::Other(o) => if let (Other::Deque(..), Some(v)) = (&o.o, args.first()) { for v in self.collect(v)? { deque_push(o, v, false) } },
                        Val::Inst(i) => { if let Load::None = i.load { let c = i.cls(); if !self.flags(&c).new { return self.type_err(format!("object.__init__() takes exactly one argument (the instance to initialize)")) } } }
                        _ => {}
                    }
                }
                Val::None
            }
            s::__repr__ => if let Val::Inst(i) = me { let i = i.clone(); Val::string(self.default_repr(me, &i)?) } else { Val::string(self.repr(me)?) },
            s::__str__ => if inst && !matches!(base, Val::List(_) | Val::Dict(_) | Val::Tuple(_) | Val::Set(_)) { Val::Str(self.str(&base)?) } else if let Val::Inst(i) = me { if matches!(i.load, Load::Exc(_)) { Val::string(self.exc_text(me)?) } else { Val::string(self.repr(me)?) } } else { Val::Str(self.str(me)?) },
            s::__hash__ => if let (Val::Inst(i), false) = (me, inst) { Val::Int(i.id as i64) } else { Val::Int(self.hash(&base)?) },
            s::__format__ => { let sp = args.first().cloned().unwrap_or(Val::str("")); let sp = self.want_str(&sp, "format spec")?; if inst { return self.format(&base, &sp.s) } if sp.s.is_empty() { return self.str(me).map(Val::Str) } if matches!(me, Val::Inst(_)) { let t = self.type_name(me); return self.type_err(format!("unsupported format string passed to {t}.__format__")) } return self.format(me, &sp.s) }
            s::__getattribute__ => { let k = self.want_str(&args[0], "attribute name")?; let k = self.st.names.sym(&k.s); return self.plain_getattr(me, k) }
            s::__setattr__ => { self.arity("__setattr__", args, 2, 2, kw, &[])?; let k = self.want_str(&args[0], "attribute name")?; let k = self.st.names.sym(&k.s); self.plain_setattr(me, k, args[1].clone())?; Val::None }
            s::__delattr__ => { let k = self.want_str(&args[0], "attribute name")?; let k = self.st.names.sym(&k.s); self.plain_delattr(me, k)?; Val::None }
            s::__dir__ => Val::list(self.dir(me)?.into_iter().map(Val::string).collect()),
            // the attributes, or (None, attributes) for slots; None when there are none
            s::__getstate__ => {
                self.arity("__getstate__", args, 0, 0, kw, &[])?;
                let Val::Inst(i) = me else { return Ok(Val::None) };
                let attrs = crate::mods::own_attrs(self, i);
                if attrs.is_empty() { return Ok(Val::None) }
                let mut t = Table::default();
                for (k, v) in attrs { let k = self.name_str(k); t.push(k.hash(), Val::Str(k), v) }
                let c = i.cls();
                if self.flags(&c).slots { Val::tuple(vec![Val::None, Val::dict(t)]) } else { Val::dict(t) }
            }
            s::__sizeof__ => Val::Int(48),
            s::__class__ => Val::Class(self.class_of(me)),
            s::__len__ => Val::Int(self.len(&base)? as i64),
            s::__iter__ => return self.iter(&base),
            s::__next__ => { let r = self.next_raw(&base)?; match r { Some(v) => v, None => { let v = std::mem::take(&mut self.st.retval); return Err(self.stop_iteration(if v.unbound() { Val::None } else { v })) } } }
            s::__getitem__ => { if let (Val::Inst(_), Val::Dict(d)) = (me, &base) { return match self.dict_get(d, &args[0])? { Some(v) => Ok(v), None => match self.call_dunder(me, s::__missing__, args)? { Some(v) => Ok(v), None => self.getitem(&base, &args[0]) } } } return self.getitem(&base, &args[0]) }
            s::__setitem__ => { self.arity("__setitem__", args, 2, 2, kw, &[])?; self.setitem(&base, &args[0], args[1].clone())?; Val::None }
            s::__delitem__ => { self.delitem(&base, &args[0])?; Val::None }
            s::__contains__ => Val::bool(self.contains(&base, &args[0])?),
            s::__missing__ => return self.key_err(&args[0]),
            s::__reversed__ => return crate::builtins::reversed(self, &[base], NO_KW),
            s::__bool__ => Val::bool(self.truth(&base)?),
            s::__neg__ => return self.unary(UnOp::Neg, &base), s::__pos__ => return self.unary(UnOp::Pos, &base), s::__invert__ => return self.unary(UnOp::Inv, &base),
            s::__int__ | s::__trunc__ | s::__index__ => return self.construct(&bt_class(Bt::Int), &[base], NO_KW),
            s::__float__ => Val::float(self.to_f64(&base)?),
            s::__abs__ => return crate::builtins::abs(self, &[base], NO_KW),
            s::__round__ => { let mut a = vec![base]; a.extend_from_slice(args); return crate::builtins::round(self, &a, NO_KW) }
            s::__floor__ | s::__ceil__ => return crate::mods::floor_ceil(self, &base, n == s::__ceil__),
            s::__divmod__ => return crate::builtins::divmod(self, &[base, args[0].clone()], NO_KW),
            s::__rdivmod__ => return crate::builtins::divmod(self, &[args[0].clone(), base], NO_KW),
            s::__init_subclass__ => Val::None,
            s::__reduce__ => { let c = self.class_of(me); Val::tuple(vec![Val::Class(c), Val::tuple(vec![])]) }
            _ => { let t = format!("'{}' object has no attribute '{}'", self.type_name(me), self.nm(n)); return self.err(s::AttributeError, t) }
        })
    }

    fn type_method(&mut self, me: &Val, n: Sym, args: &[Val], kw: Kw) -> R<Val> {
        if n == s::__prepare__ { return Ok(Val::dict(Table::default())) }
        let Val::Class(c) = me else { let t = self.type_name(me); return self.type_err(format!("descriptor requires a 'type' object but received a '{t}'")) };
        let c = c.clone();
        Ok(match n {
            s::mro => { let mut v = vec![me.clone()]; v.extend(c.mro.iter().map(|b| Val::Class(b.clone()))); Val::list(v) }
            s::__subclasses__ if c.builtin => Val::list(own_classes().into_iter().filter(|x| x.bases.iter().any(|b| Rc::ptr_eq(b, &c))).map(Val::Class).collect()),
            s::__subclasses__ => Val::list(c.subs.borrow().iter().filter_map(|w| w.upgrade()).map(Val::Class).collect()),
            s::__call__ => return self.type_call(&c, args, kw),
            s::__instancecheck__ => { let k = self.class_of(&args[0]); Val::bool(k.is_sub(&c)) }
            s::__subclasscheck__ => Val::bool(matches!(&args[0], Val::Class(k) if k.is_sub(&c))),
            s::__init_subclass__ | s::__init__ => { if n == s::__init_subclass__ && !kw.is_empty() { let t = format!("{}.__init_subclass__() takes no keyword arguments", self.class_name(&c)); return self.type_err(t) } Val::None }
            s::__or__ => return self.binop(BinOp::Or, me, &args[0], false),
            s::__ror__ => return self.binop(BinOp::Or, &args[0], me, false),
            s::fromkeys => {
                self.arity("fromkeys", args, 1, 2, kw, &[])?;
                let v = args.get(1).cloned().unwrap_or(Val::None);
                let out = self.call(me, &[], NO_KW)?;
                if let (Val::Dict(d), Some(ks)) = (&out, self.hashed_keys(&args[0])) {
                    if !d.isdefault && d.d.borrow().live == 0 {
                        self.tick(ks.len() as u64)?;
                        self.room(ks.len() * 40)?;
                        for (h, k) in ks { self.dict_put(d, h, k, v.clone())? }
                        return Ok(out);
                    }
                }
                let it = self.iter(&args[0])?;
                while let Some(k) = self.next(&it)? { self.tick(1)?; self.setitem(&out, &k, v.clone())? }
                out
            }
            s::from_bytes => {
                let (args, kw) = self.lead("from_bytes", args, kw, &[s::bytes, s::byteorder])?;
                let (args, kw) = (&args[..], &kw[..]);
                self.arity("from_bytes", args, 1, 2, kw, &[s::signed])?;
                let b = match self.bytes_of(&args[0]) { Some(b) => b, None => self.byte_list(&args[0])? };
                self.room(b.len() * 3)?;
                let order = match opt(args, kw, 1, s::byteorder) { Some(v) => self.want_str(v, "byteorder")?.s.clone(), None => "big".into() };
                let signed = match kw_get(kw, s::signed) { Some(v) => self.truth(v)?, None => false };
                let mut b = b;
                if order == "big" { b.reverse() } else if order != "little" { return self.value_err("byteorder must be either 'little' or 'big'") }
                let v = BigInt::from_bytes_le(&b);
                let v = if signed && b.last().is_some_and(|x| x & 0x80 != 0) { v.sub(&BigInt::from_i64(1).shl(b.len() as u64 * 8)) } else { v };
                let v = Val::big(v);
                if c.builtin { v } else { return self.call1(me, &v) }
            }
            s::fromhex => {
                self.arity("fromhex", args, 1, 1, kw, &[])?;
                let t = self.want_str(&args[0], "fromhex() argument")?;
                if c.native == Bt::Float { return match crate::mods::float_fromhex(&t.s) { Some(f) => Ok(Val::float(f)), None => self.value_err("invalid hexadecimal floating-point string") } }
                let h = t.s.as_bytes();
                self.tick(h.len() as u64 / 32)?;
                // CPython looks for a character outside ASCII first
                if !t.s.is_ascii() { let at = t.s.chars().take_while(char::is_ascii).count(); return self.value_err(format!("non-hexadecimal number found in fromhex() arg at position {at}")) }
                self.room(h.len() / 2)?;
                let digit = |i: usize| h.get(i).and_then(|c| (*c as char).to_digit(16));
                let mut b = Vec::with_capacity(h.len() / 2);
                let mut i = 0;
                loop {
                    while h.get(i).is_some_and(byte_space) { i += 1 }
                    if i >= h.len() { break }
                    let (Some(hi), Some(lo)) = (digit(i), digit(i + 1)) else { let at = if digit(i).is_none() { i } else { i + 1 }; return self.value_err(format!("non-hexadecimal number found in fromhex() arg at position {at}")) };
                    b.push((hi * 16 + lo) as u8);
                    i += 2;
                }
                if c.native == Bt::ByteArray { Val::other(Other::ByteArray(b.into())) } else { Val::bytes(b) }
            }
            s::maketrans if matches!(c.native, Bt::Bytes | Bt::ByteArray) => {
                self.arity("maketrans", args, 2, 2, kw, &[])?;
                let (Some(a), Some(b)) = (self.bytes_of(&args[0]), self.bytes_of(&args[1])) else { return self.type_err("a bytes-like object is required") };
                if a.len() != b.len() { return self.value_err("maketrans arguments must have same length") }
                let mut table: Vec<u8> = (0..=255).collect();
                for (x, y) in a.iter().zip(b) { table[*x as usize] = y }
                Val::bytes(table)
            }
            s::maketrans => {
                self.arity("maketrans", args, 1, 3, kw, &[])?;
                let d = DictObj::new(Table::default());
                if args.len() == 1 {
                    let Some(items) = self.mapping_items(&args[0])? else { return self.type_err("if you give only one argument to maketrans it must be a dict") };
                    for (k, v) in items { let k = match k.as_str() { Some(t) if t.len() == 1 => Val::Int(t.s.chars().next().map_or(0, |c| c as i64)), Some(_) => return self.value_err("string keys in translate table must be of length 1"), None => k }; self.dict_set(&d, k, v)? }
                } else {
                    let (a, b) = (self.want_str(&args[0], "maketrans() argument")?, self.want_str(&args[1], "maketrans() argument")?);
                    if a.len() != b.len() { return self.value_err("the first two maketrans arguments must have equal length") }
                    self.tick(2 * a.len() as u64)?;
                    for (x, y) in a.s.chars().zip(b.s.chars()) { self.dict_set(&d, Val::Int(x as i64), Val::Int(y as i64))? }
                    if let Some(z) = args.get(2) { let z = self.want_str(z, "maketrans() argument")?; self.tick(2 * z.len() as u64)?; for x in z.s.chars() { self.dict_set(&d, Val::Int(x as i64), Val::None)? } }
                }
                Val::Dict(d)
            }
            _ => return self.object_method(me, n, args, kw),
        })
    }
}

// ---------------------------------------------------------------------------------------- strings

/// Byte span of character positions `args[i]`, `args[i + 1]`; `None` when it is empty beyond the end.
fn sub_range(vm: &mut Vm, t: &PStr, args: &[Val], i: usize) -> R<Option<(usize, usize)>> {
    let n = t.len() as i64;
    let mut g = |k: usize, d: i64| -> R<i64> {
        match args.get(k) {
            Some(v) if !v.is_none() => {
                let x = vm.clamp_index(v, BAD_BOUND)?;
                Ok(if x < 0 { (x + n).max(0) } else { x })
            }
            _ => Ok(d),
        }
    };
    let (a, b) = (g(i, 0)?, g(i + 1, n)?.min(n));
    if a > b { return Ok(None) }
    Ok(Some((t.offset(a as usize), t.offset(b as usize))))
}
fn is_space(c: char) -> bool { c.is_whitespace() || matches!(c, '\x1c'..='\x1f') }
#[inline]
fn ascii_space(b: u8) -> bool { matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c | 0x1c..=0x1f) }
/// `t` without the white space at the ends asked for.
fn trim_ws(t: &str, left: bool, right: bool) -> &str {
    let b = t.as_bytes();
    let (mut i, mut j) = (0, b.len());
    if left { while i < j && ascii_space(b[i]) { i += 1 } }
    if right { while j > i && ascii_space(b[j - 1]) { j -= 1 } }
    let mut r = &t[i..j];
    if left && r.as_bytes().first().is_some_and(|b| *b >= 0x80) { r = r.trim_start_matches(is_space) }
    if right && r.as_bytes().last().is_some_and(|b| *b >= 0x80) { r = r.trim_end_matches(is_space) }
    r
}
/// `t` without the characters of `set` (or white space) at the ends asked for.
fn strip_text<'a>(t: &'a str, set: Option<&str>, left: bool, right: bool) -> &'a str {
    let Some(set) = set else { return trim_ws(t, left, right) };
    if set.is_ascii() && set.len() <= 128 {
        // a bit set for the bytes of an ASCII set: other characters never match
        let mut bits = [0u64; 2];
        for b in set.bytes() { bits[(b >> 6) as usize] |= 1 << (b & 63) }
        let hit = |b: u8| b < 128 && bits[(b >> 6) as usize] >> (b & 63) & 1 != 0;
        let by = t.as_bytes();
        let (mut i, mut j) = (0, by.len());
        if left { while i < j && hit(by[i]) { i += 1 } }
        if right { while j > i && hit(by[j - 1]) { j -= 1 } }
        return &t[i..j];
    }
    let big: Option<std::collections::HashSet<char>> = Some(set).filter(|x| x.len() > 32).map(|x| x.chars().collect());
    let f = |c: char| match &big { Some(b) => b.contains(&c), None => set.contains(c) };
    let mut r = t;
    if left { r = r.trim_start_matches(f) }
    if right { r = r.trim_end_matches(f) }
    r
}
/// Titlecase letters (category Lt).
fn is_titlecase(c: char) -> bool { matches!(c, 'ǅ' | 'ǈ' | 'ǋ' | 'ǲ' | '\u{1f88}'..='\u{1f8f}' | '\u{1f98}'..='\u{1f9f}' | '\u{1fa8}'..='\u{1faf}' | '\u{1fbc}' | '\u{1fcc}' | '\u{1ffc}') }
fn is_cased(c: char) -> bool { c.is_uppercase() || c.is_lowercase() || is_titlecase(c) }
/// `str.isdigit` of one character: decimals, superscripts and the circled or bracketed digits.
fn is_digit(c: char) -> bool {
    c.is_ascii_digit() || (!c.is_ascii() && (numfmt::decimal_digit(c).is_some() || matches!(c, '²' | '³' | '¹' | '⁰' | '⁴'..='⁹' | '₀'..='₉' | '①'..='⑨' | '⑴'..='⑼' | '⒈'..='⒐' | '⓪' | '⓵'..='⓽' | '⓿' | '❶'..='❾' | '➀'..='➈' | '➊'..='➒' | '\u{1369}'..='\u{1371}' | '\u{19da}' | '\u{1f100}'..='\u{1f10a}')))
}
/// Numbers, and the ideographs that stand for a number.
fn is_numeric(c: char) -> bool { c.is_numeric() || "一二三四五六七八九十百千万萬億兆零两兩壹贰貳参參叁肆伍陆陸柒捌玖拾佰仟廿卅卌".contains(c) }
/// A letter: the circled and squared ones are symbols.
fn is_letter(c: char) -> bool { c.is_alphabetic() && !matches!(c, '\u{345}' | '\u{24b6}'..='\u{24e9}' | '\u{1f130}'..='\u{1f189}') }
fn id_start(c: char) -> bool { c == '_' || is_letter(c) || matches!(c, '\u{1885}' | '\u{1886}' | '℘' | '℮' | '\u{309b}' | '\u{309c}') }
fn id_continue(c: char) -> bool {
    // letters, digits, combining marks and connectors (not superscripts or fractions)
    id_start(c) || numfmt::decimal_digit(c).is_some() || c.is_ascii_digit() || matches!(c, '·' | '\u{387}' | '\u{1369}'..='\u{1371}' | '\u{19da}' | '\u{300}'..='\u{36f}' | '\u{483}'..='\u{489}' | '\u{591}'..='\u{5c7}' | '\u{610}'..='\u{61a}' | '\u{64b}'..='\u{65f}' | '\u{900}'..='\u{903}' | '\u{93a}'..='\u{94f}' | '\u{951}'..='\u{957}' | '\u{981}'..='\u{983}' | '\u{9bc}'..='\u{9d7}' | '\u{e31}' | '\u{e34}'..='\u{e3a}' | '\u{e47}'..='\u{e4e}' | '\u{1ab0}'..='\u{1aff}' | '\u{1dc0}'..='\u{1dff}' | '\u{203f}' | '\u{2040}' | '\u{2054}' | '\u{20d0}'..='\u{20f0}' | '\u{3099}' | '\u{309a}' | '\u{fe20}'..='\u{fe2f}' | '\u{fe33}' | '\u{fe34}' | '\u{fe4d}'..='\u{fe4f}' | '\u{ff3f}')
}
/// What each `Σ` of `t` lowers to, in order: `ς` at the end of a word. The case
/// of one char does not show that; `str::to_lowercase` does.
fn sigmas(t: &str) -> std::vec::IntoIter<char> {
    let mut out = vec![];
    if t.contains('Σ') {
        let low = t.to_lowercase();
        let mut at = low.chars();
        for c in t.chars() { if c == 'Σ' { out.extend(at.next()) } else { for _ in c.to_lowercase() { at.next(); } } }
    }
    out.into_iter()
}
pub fn title_case(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    let mut prev = false;
    let mut ends = sigmas(t);
    for c in t.chars() {
        let sigma = if c == 'Σ' { ends.next() } else { None };
        if !prev { upper_first(c, &mut o) } else if let Some(s) = sigma { o.push(s) } else { o.extend(c.to_lowercase()) }
        prev = is_cased(c)
    }
    o
}
/// The titlecase form of `c`.
fn upper_first(c: char, o: &mut String) {
    let one = match c {
        'ǆ' | 'Ǆ' | 'ǅ' => Some('ǅ'), 'ǉ' | 'Ǉ' | 'ǈ' => Some('ǈ'), 'ǌ' | 'Ǌ' | 'ǋ' => Some('ǋ'), 'ǳ' | 'Ǳ' | 'ǲ' => Some('ǲ'),
        // Greek with an iota below, and Georgian, which has no title form of its own
        '\u{1f80}'..='\u{1f87}' | '\u{1f90}'..='\u{1f97}' | '\u{1fa0}'..='\u{1fa7}' => char::from_u32(c as u32 + 8),
        '\u{1fb3}' => Some('\u{1fbc}'), '\u{1fc3}' => Some('\u{1fcc}'), '\u{1ff3}' => Some('\u{1ffc}'),
        '\u{10d0}'..='\u{10ff}' => Some(c),
        _ if is_titlecase(c) => Some(c),
        _ => None,
    };
    if let Some(t) = one { o.push(t); return }
    let u: String = c.to_uppercase().collect();
    let mut it = u.chars();
    if let Some(f) = it.next() { o.push(f); for x in it { o.extend(x.to_lowercase()) } }
}
fn casefold(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            // dotless i stays; Cherokee folds to the capitals
            'ı' | '\u{13a0}'..='\u{13f5}' => o.push(c),
            '\u{13f8}'..='\u{13fd}' | '\u{ab70}'..='\u{abbf}' => o.extend(c.to_uppercase()),
            c if c.is_ascii() => o.push(c.to_ascii_lowercase()),
            c => for l in c.to_lowercase() { for u in l.to_uppercase() { o.extend(u.to_lowercase()) } },
        }
    }
    o
}
fn codec_arg(vm: &mut Vm, v: &Val, f: &str, what: &str) -> R<Rc<PStr>> {
    if let Some(t) = v.as_str() { return Ok(t.clone()) }
    let t = if v.is_none() { "None".to_string() } else { vm.type_name(v) };
    vm.type_err(format!("{f}() argument '{what}' must be str, not {t}"))
}
fn pad(vm: &mut Vm, t: &Rc<PStr>, args: &[Val], n: Sym) -> R<Val> {
    let w = crate::val::us(vm.index(&args[0])?.max(0));
    let fill = match args.get(1) { Some(f) => { let Some(f) = f.as_str().cloned() else { let t = vm.type_name(f); return vm.type_err(format!("The fill character must be a unicode character, not {t}")) }; if f.len() != 1 { return vm.type_err("The fill character must be exactly one character long") } f.s.chars().next().unwrap_or(' ') } None => ' ' };
    let len = t.len();
    if w <= len { return Ok(Val::Str(t.clone())) }
    let k = w - len;
    vm.room(w.saturating_mul(4))?;
    let left = match n { s::ljust => 0, s::rjust => k, _ => k / 2 + (k & w & 1) };
    if fill.is_ascii() {
        let mut o: Vec<u8> = Vec::with_capacity(t.s.len() + k);
        o.resize(left, fill as u8);
        o.extend_from_slice(t.s.as_bytes());
        o.resize(left + t.s.len() + (k - left), fill as u8);
        return Ok(Val::string(String::from_utf8(o).unwrap_or_default()));
    }
    let mut o = String::with_capacity(t.s.len() + k * fill.len_utf8());
    o.extend(std::iter::repeat_n(fill, left));
    o.push_str(&t.s);
    o.extend(std::iter::repeat_n(fill, k - left));
    Ok(Val::string(o))
}
pub fn split_lines(t: &str, keep: bool) -> Vec<&str> {
    let b = t.as_bytes();
    let mut out = Vec::with_capacity(8);
    let (mut start, mut i) = (0, 0);
    while i < b.len() {
        let len = match b[i] {
            b'\n' | 0x0b | 0x0c | 0x1c | 0x1d | 0x1e => 1,
            b'\r' => if b.get(i + 1) == Some(&b'\n') { 2 } else { 1 },
            0xc2 if b.get(i + 1) == Some(&0x85) => 2,
            0xe2 if b.get(i + 1) == Some(&0x80) && matches!(b.get(i + 2), Some(0xa8 | 0xa9)) => 3,
            _ => { i += 1; continue }
        };
        out.push(&t[start..if keep { i + len } else { i }]);
        i += len;
        start = i;
    }
    if start < t.len() { out.push(&t[start..]) }
    out
}

/// A piece of a text: the shared object for one ASCII character (as CPython has), else a new one.
#[inline]
fn piece(vm: &mut Vm, x: &str) -> Val { match x.as_bytes() { [c] => vm.chr(*c as char), _ => Val::str(x) } }

fn str_method(vm: &mut Vm, t: &Rc<PStr>, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    let x = &t.s;
    vm.tick(if matches!(n, s::startswith | s::endswith) { 1 } else { x.len() as u64 / 32 })?;
    let need = |vm: &mut Vm, i: usize| -> R<Rc<PStr>> { match args.get(i) { Some(v) => match v.as_str() { Some(t) => Ok(t.clone()), None => { let (m, ty) = (vm.nm(n).to_string(), if v.is_none() { "None".to_string() } else { vm.type_name(v) }); vm.type_err(if matches!(n, s::partition | s::rpartition) { format!("must be str, not {}", vm.type_name(v)) } else if args.len() == 1 && !matches!(n, s::find | s::rfind | s::index | s::rindex | s::count) { format!("{m}() argument must be str, not {ty}") } else { format!("{m}() argument {} must be str, not {ty}", i + 1) }) } }, None => { let m = vm.nm(n).to_string(); vm.type_err(format!("{m}() takes at least {} argument ({} given)", i + 1, args.len())) } } };
    macro_rules! all { ($f:expr) => { Val::bool(!x.is_empty() && x.chars().all($f)) } }
    Ok(Some(match n {
        s::upper => { vm.room(x.len())?; Val::string(if t.ascii() { x.to_ascii_uppercase() } else { x.to_uppercase() }) }
        s::lower => { vm.room(x.len())?; Val::string(if t.ascii() { x.to_ascii_lowercase() } else { x.to_lowercase() }) }
        s::casefold => { vm.room(x.len())?; Val::string(if t.ascii() { x.to_ascii_lowercase() } else { casefold(x) }) }
        s::strip | s::lstrip | s::rstrip => {
            let set = match args.first() { Some(v) if !v.is_none() => match v.as_str() { Some(t) => Some(t.clone()), None => { let m = vm.nm(n).to_string(); return vm.type_err(format!("{m} arg must be None or str")) } }, _ => None };
            if let Some(t) = &set { vm.tick(t.s.len() as u64 / 8)? }
            let r = strip_text(x, set.as_ref().map(|t| t.s.as_str()), n != s::rstrip, n != s::lstrip);
            if r.len() == x.len() { Val::Str(t.clone()) } else { Val::str(r) }
        }
        s::split | s::rsplit => {
            let sep = match opt(args, kw, 0, s::sep) { Some(v) if !v.is_none() => match v.as_str() { Some(t) => Some(t.clone()), None => { let ty = vm.type_name(v); return vm.type_err(format!("must be str or None, not {ty}")) } }, _ => None };
            let max = match opt(args, kw, 1, s::maxsplit) { Some(v) => vm.index(v)?, None => -1 };
            let max = if max < 0 { usize::MAX } else { max as usize };
            // the pieces, before they exist
            if x.len() > 50 {
                let pieces = match &sep { Some(p) if !p.s.is_empty() => crate::fast::count(x.as_bytes(), p.s.as_bytes()), _ => x.split_ascii_whitespace().count() };
                vm.room(pieces.min(max).saturating_add(1).saturating_mul(80))?;
            }
            let mut out: Vec<Val> = Vec::with_capacity(8);
            match &sep {
                Some(p) if p.s.is_empty() => return vm.value_err("empty separator"),
                Some(p) if n == s::split => {
                    let (hb, pb) = (x.as_bytes(), p.s.as_bytes());
                    let (mut at, mut left) = (0, max);
                    if left > 0 {
                        crate::fast::for_each_match(hb, pb, |i| {
                            out.push(piece(vm, &x[at..i]));
                            at = i + pb.len();
                            left -= 1;
                            left > 0
                        });
                    }
                    out.push(piece(vm, &x[at..]));
                }
                Some(p) => {
                    let (hb, pb) = (x.as_bytes(), p.s.as_bytes());
                    let (mut end, mut left) = (hb.len(), max);
                    while left > 0 {
                        let Some(i) = crate::fast::rfind(&hb[..end], pb) else { break };
                        out.push(piece(vm, &x[i + pb.len()..end]));
                        end = i;
                        left -= 1;
                    }
                    out.push(piece(vm, &x[..end]));
                    out.reverse();
                }
                None if n == s::split && t.ascii() => {
                    let b = x.as_bytes();
                    let mut i = 0;
                    loop {
                        while i < b.len() && ascii_space(b[i]) { i += 1 }
                        if i >= b.len() { break }
                        if out.len() == max { out.push(piece(vm, &x[i..])); break }
                        let st = i;
                        while i < b.len() && !ascii_space(b[i]) { i += 1 }
                        out.push(piece(vm, &x[st..i]));
                    }
                }
                None if n == s::split => {
                    let mut r = x.trim_start_matches(is_space);
                    while !r.is_empty() {
                        if out.len() == max { out.push(piece(vm, r)); break }
                        match r.find(is_space) { Some(p) => { out.push(piece(vm, &r[..p])); r = r[p..].trim_start_matches(is_space) } None => { out.push(piece(vm, r)); break } }
                    }
                }
                None if t.ascii() => {
                    let b = x.as_bytes();
                    let mut e = b.len();
                    loop {
                        while e > 0 && ascii_space(b[e - 1]) { e -= 1 }
                        if e == 0 { break }
                        if out.len() == max { out.push(piece(vm, &x[..e])); break }
                        let en = e;
                        while e > 0 && !ascii_space(b[e - 1]) { e -= 1 }
                        out.push(piece(vm, &x[e..en]));
                    }
                    out.reverse();
                }
                None => {
                    let mut r = x.trim_end_matches(is_space);
                    while !r.is_empty() {
                        if out.len() == max { out.push(piece(vm, r)); break }
                        match r.char_indices().rev().find(|c| is_space(c.1)) { Some((p, c)) => { out.push(piece(vm, &r[p + c.len_utf8()..])); r = r[..p].trim_end_matches(is_space) } None => { out.push(piece(vm, r)); break } }
                    }
                    out.reverse();
                }
            }
            Val::list(out)
        }
        s::splitlines => { let keep = match opt(args, kw, 0, s::keepends) { Some(v) => vm.truth(v)?, None => false }; if x.len() > 50 { vm.room((x.bytes().filter(|b| matches!(b, 10..=13 | 28..=30 | 0xc2 | 0xe2)).count() + 1) * 80)? } Val::list(split_lines(x, keep).into_iter().map(Val::str).collect()) }
        s::join => {
            vm.arity("str.join", args, 1, 1, kw, &[])?;
            // one pass over the items; they are read in place when the argument is a plain list or tuple
            let join = |vm: &mut Vm, xs: &[Val]| -> R<Val> {
                let mut len = 0;
                for (i, v) in xs.iter().enumerate() { match v.as_str() { Some(t) => len += t.s.len() + x.len(), None => { let ty = vm.type_name(v); return vm.type_err(format!("sequence item {i}: expected str instance, {ty} found")) } } }
                vm.room(len)?;
                vm.tick(xs.len() as u64 / 4)?;
                let mut o = String::with_capacity(len.saturating_sub(x.len()));
                for (i, v) in xs.iter().enumerate() { if i > 0 { o.push_str(x) } if let Some(t) = v.as_str() { o.push_str(&t.s) } }
                Ok(Val::string(o))
            };
            match &args[0] {
                Val::List(l) => { let b = l.v.borrow(); join(vm, &b)? }
                Val::Tuple(tp) => join(vm, &tp.v)?,
                a => {
                    if !vm.is_iterable(a) { return vm.type_err("can only join an iterable") }
                    let xs = vm.collect(a)?;
                    join(vm, &xs)?
                }
            }
        }
        s::replace => {
            vm.arity("replace", args, 2, 3, kw, &[s::count])?;
            let (a, b) = (need(vm, 0)?, need(vm, 1)?);
            let c = match opt(args, kw, 2, s::count) { Some(v) => vm.index(v)?, None => -1 };
            vm.tick(a.s.len() as u64 / 32)?;
            if a.s.is_empty() {
                let hits = t.len() + 1;
                let hits = if c < 0 { hits } else { hits.min(c as usize) };
                if hits == 0 { return Ok(Some(Val::Str(t.clone()))) }
                vm.room(x.len().saturating_add(hits.saturating_mul(b.s.len())))?;
                return Ok(Some(Val::string(if c < 0 { x.replace(a.s.as_str(), &b.s) } else { x.replacen(a.s.as_str(), &b.s, c as usize) })));
            }
            let (xb, ab) = (x.as_bytes(), a.s.as_bytes());
            let limit = if c < 0 { usize::MAX } else { c as usize };
            if limit == 0 { return Ok(Some(Val::Str(t.clone()))) }
            // refuse a result that cannot fit before it exists (small texts cannot reach the limit)
            let mut cap = x.len();
            if x.len() > 4096 || x.len() / ab.len() * b.s.len() > 4096 {
                let hits = crate::fast::count(xb, ab).min(limit);
                if hits == 0 { return Ok(Some(Val::Str(t.clone()))) }
                vm.room(x.len().saturating_add(hits.saturating_mul(b.s.len())))?;
                cap = (x.len() + hits * b.s.len()).saturating_sub(hits * ab.len());
            }
            // one pass over the text; the result exists from the first match on
            let mut o: Option<String> = None;
            let (mut at, mut done) = (0, 0);
            crate::fast::for_each_match(xb, ab, |i| {
                let o = o.get_or_insert_with(|| String::with_capacity(cap));
                o.push_str(&x[at..i]);
                o.push_str(&b.s);
                at = i + ab.len();
                done += 1;
                done < limit
            });
            let Some(mut o) = o else { return Ok(Some(Val::Str(t.clone()))) };
            o.push_str(&x[at..]);
            Val::string(o)
        }
        s::find | s::rfind | s::index | s::rindex | s::count => {
            vm.arity_sym(n, args, 1, 3, kw, &[])?;
            let p = match &args[0] { Val::Str(p) => p.clone(), _ => need(vm, 0)? };
            let r = if args.len() == 1 { Some((0, x.len())) } else { sub_range(vm, t, args, 1)? };
            let pb = p.s.as_bytes();
            if n == s::count {
                return Ok(Some(Val::Int(match r {
                    Some((a, b)) => if pb.is_empty() { (if t.ascii() { b - a } else { x[a..b].chars().count() }) as i64 + 1 } else { crate::fast::count(&x.as_bytes()[a..b], pb) as i64 },
                    None => 0,
                })))
            }
            let hit = r.and_then(|(a, b)| if matches!(n, s::find | s::index) { crate::fast::find(&x.as_bytes()[a..b], pb) } else { crate::fast::rfind(&x.as_bytes()[a..b], pb) }.map(|i| i + a));
            match hit { Some(i) => Val::Int(t.char_at_byte(i) as i64), None if matches!(n, s::index | s::rindex) => return vm.value_err("substring not found"), None => Val::Int(-1) }
        }
        s::startswith | s::endswith => {
            if let ([Val::Str(p)], true) = (args, kw.is_empty()) {
                vm.tick(p.s.len() as u64 / 256)?;
                let (xb, pb) = (x.as_bytes(), p.s.as_bytes());
                return Ok(Some(Val::bool(if n == s::startswith { xb.starts_with(pb) } else { xb.ends_with(pb) })));
            }
            vm.arity_sym(n, args, 1, 3, kw, &[])?;
            let r = sub_range(vm, t, args, 1)?;
            let test = |p: &str| match r { Some((a, b)) => if n == s::startswith { x[a..b].starts_with(p) } else { x[a..b].ends_with(p) }, None => false };
            let bad = |vm: &mut Vm, v: &Val| { let (m, ty) = (vm.nm(n).to_string(), vm.type_name(v)); vm.type_err(format!("{m} first arg must be str or a tuple of str, not {ty}")) };
            match args[0].base() {
                Val::Str(p) => { vm.tick(p.s.len() as u64 / 256)?; Val::bool(test(&p.s)) }
                Val::Tuple(ps) => { let mut ok = false; for p in ps.iter() { match p.as_str() { Some(p) => { vm.tick(1 + p.s.len() as u64 / 256)?; if test(&p.s) { ok = true; break } } None => { let (m, ty) = (vm.nm(n).to_string(), vm.type_name(p)); return vm.type_err(format!("tuple for {m} must only contain str, not {ty}")) } } } Val::bool(ok) }
                _ => return bad(vm, &args[0]),
            }
        }
        s::isdigit => if t.ascii() { Val::bool(!x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())) } else { all!(is_digit) },
        s::isdecimal => if t.ascii() { Val::bool(!x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())) } else { all!(|c| c.is_ascii_digit() || (!c.is_ascii() && numfmt::decimal_digit(c).is_some())) },
        s::isnumeric => if t.ascii() { Val::bool(!x.is_empty() && x.bytes().all(|b| b.is_ascii_digit())) } else { all!(is_numeric) },
        s::isalpha => if t.ascii() { Val::bool(!x.is_empty() && x.bytes().all(|b| b.is_ascii_alphabetic())) } else { all!(|c| is_letter(c) && !(!c.is_ascii() && c.is_numeric())) },
        s::isalnum => if t.ascii() { Val::bool(!x.is_empty() && x.bytes().all(|b| b.is_ascii_alphanumeric())) } else { all!(|c| is_letter(c) || c.is_numeric() || is_numeric(c)) },
        s::isspace => if t.ascii() { Val::bool(!x.is_empty() && x.bytes().all(ascii_space)) } else { all!(is_space) },
        s::isupper if t.ascii() => Val::bool(x.bytes().any(|b| b.is_ascii_uppercase()) && !x.bytes().any(|b| b.is_ascii_lowercase())),
        s::islower if t.ascii() => Val::bool(x.bytes().any(|b| b.is_ascii_lowercase()) && !x.bytes().any(|b| b.is_ascii_uppercase())),
        s::isupper => Val::bool(x.chars().any(char::is_uppercase) && !x.chars().any(|c| c.is_lowercase() || is_titlecase(c))),
        s::islower => Val::bool(x.chars().any(char::is_lowercase) && !x.chars().any(|c| c.is_uppercase() || is_titlecase(c))),
        s::istitle => { let (mut prev, mut any, mut ok) = (false, false, true); for c in x.chars() { if c.is_uppercase() || is_titlecase(c) { if prev { ok = false } prev = true; any = true } else if c.is_lowercase() { if !prev { ok = false } prev = true; any = true } else { prev = false } } Val::bool(ok && any) }
        s::isidentifier if t.ascii() => { let b = x.as_bytes(); Val::bool(b.first().is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_') && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_')) }
        s::isidentifier => { let mut c = x.chars(); Val::bool(c.next().is_some_and(id_start) && c.all(id_continue)) }
        s::isprintable => Val::bool(x.chars().all(printable)),
        s::isascii => Val::bool(x.is_ascii()),
        s::title if t.ascii() => {
            vm.tick(x.len() as u64 / 8)?;
            let mut prev = false;
            let o: Vec<u8> = x.bytes().map(|b| { let r = if prev { b.to_ascii_lowercase() } else { b.to_ascii_uppercase() }; prev = b.is_ascii_alphabetic(); r }).collect();
            Val::string(String::from_utf8(o).unwrap_or_default())
        }
        s::title => { vm.tick(x.len() as u64 / 8)?; Val::string(title_case(x)) }
        s::capitalize if t.ascii() => {
            let o: Vec<u8> = x.bytes().enumerate().map(|(i, b)| if i == 0 { b.to_ascii_uppercase() } else { b.to_ascii_lowercase() }).collect();
            Val::string(String::from_utf8(o).unwrap_or_default())
        }
        s::swapcase if t.ascii() => {
            let o: Vec<u8> = x.bytes().map(|b| if b.is_ascii_uppercase() { b.to_ascii_lowercase() } else { b.to_ascii_uppercase() }).collect();
            Val::string(String::from_utf8(o).unwrap_or_default())
        }
        s::capitalize => {
            let mut o = String::with_capacity(x.len());
            // lowered as one text (the sigma sees the first char), then the first char is replaced
            if let Some(f) = x.chars().next() { upper_first(f, &mut o); let skip = f.to_lowercase().map(char::len_utf8).sum(); o.push_str(x.to_lowercase().get(skip..).unwrap_or("")) }
            Val::string(o)
        }
        s::swapcase => {
            vm.tick(x.len() as u64 / 8)?;
            let mut o = String::with_capacity(x.len());
            let mut ends = sigmas(x);
            for c in x.chars() {
                let sigma = if c == 'Σ' { ends.next() } else { None };
                if let Some(s) = sigma { o.push(s) } else if c.is_uppercase() { o.extend(c.to_lowercase()) } else if c.is_lowercase() { o.extend(c.to_uppercase()) } else { o.push(c) }
            }
            Val::string(o)
        }
        s::center | s::ljust | s::rjust => { vm.arity_sym(n, args, 1, 2, kw, &[])?; return pad(vm, t, args, n).map(Some) }
        s::zfill => {
            let w = crate::val::us(vm.index(&args[0])?.max(0));
            let len = t.len();
            if w <= len { return Ok(Some(Val::Str(t.clone()))) }
            vm.room(w)?;
            let (sign, rest) = if x.starts_with(['+', '-']) { x.split_at(1) } else { ("", x.as_str()) };
            let mut o = String::with_capacity(x.len() + w - len);
            o.push_str(sign);
            o.extend(std::iter::repeat_n('0', w - len));
            o.push_str(rest);
            Val::string(o)
        }
        s::encode if kw.is_empty() && (args.is_empty() || matches!(args, [Val::Str(e)] if e.s == "utf-8" || e.s == "utf8" || (e.s == "ascii" && t.ascii()))) => { vm.room(x.len())?; Val::bytes(x.as_bytes().to_vec()) }
        s::encode => {
            let enc = match opt(args, kw, 0, s::encoding) { Some(v) => codec_arg(vm, v, "encode", "encoding")?.s.to_lowercase().replace('_', "-"), None => "utf-8".into() };
            let errs = match opt(args, kw, 1, s::errors) { Some(v) => codec_arg(vm, v, "encode", "errors")?.s.clone(), None => "strict".into() };
            let max = match enc.as_str() { "utf-8" | "utf8" => { vm.room(x.len())?; return Ok(Some(Val::bytes(x.as_bytes().to_vec()))) } "ascii" | "us-ascii" => 128, "latin-1" | "latin1" | "iso-8859-1" => 256, "utf-16" | "utf-16-le" | "utf-16-be" => { let mut b: Vec<u8> = if enc == "utf-16" { vec![0xff, 0xfe] } else { vec![] }; for u in x.encode_utf16() { b.extend(if enc == "utf-16-be" { u.to_be_bytes() } else { u.to_le_bytes() }) } return Ok(Some(Val::bytes(b))) } "utf-32-le" | "utf-32" => { let mut b: Vec<u8> = if enc == "utf-32" { vec![0xff, 0xfe, 0, 0] } else { vec![] }; for c in x.chars() { b.extend((c as u32).to_le_bytes()) } return Ok(Some(Val::bytes(b))) } _ => return other_codec(vm, "encode", Val::Str(t.clone()), &enc, &errs).map(Some) };
            let mut b = Vec::with_capacity(x.len());
            for (i, c) in x.chars().enumerate() {
                if (c as u32) < max { b.push(c as u8); continue }
                match errs.as_str() {
                    "ignore" => {}
                    "replace" => b.push(b'?'),
                    "xmlcharrefreplace" => b.extend(format!("&#{};", c as u32).bytes()),
                    "backslashreplace" => b.extend(if (c as u32) < 256 { format!("\\x{:02x}", c as u32) } else if (c as u32) < 65536 { format!("\\u{:04x}", c as u32) } else { format!("\\U{:08x}", c as u32) }.bytes()),
                    _ => {
                        let end = i + x.chars().skip(i).take_while(|c| *c as u32 >= max).count();
                        let (name, why) = if max == 128 { ("ascii", "ordinal not in range(128)") } else { ("latin-1", "ordinal not in range(256)") };
                        let e = vm.exc(s::UnicodeEncodeError, vec![Val::str(name), Val::Str(t.clone()), Val::Int(i as i64), Val::Int(end as i64), Val::str(why)]);
                        return Err(Box::new(Er::Exc(e)));
                    }
                }
            }
            Val::bytes(b)
        }
        s::partition | s::rpartition => {
            let p = need(vm, 0)?;
            if p.s.is_empty() { return vm.value_err("empty separator") }
            let e = || Val::str("");
            let hit = if n == s::partition { crate::fast::find(x.as_bytes(), p.s.as_bytes()) } else { crate::fast::rfind(x.as_bytes(), p.s.as_bytes()) };
            match hit { Some(i) => Val::tuple(vec![Val::str(&x[..i]), Val::Str(p.clone()), Val::str(&x[i + p.s.len()..])]), None if n == s::partition => Val::tuple(vec![Val::Str(t.clone()), e(), e()]), None => Val::tuple(vec![e(), e(), Val::Str(t.clone())]) }
        }
        s::expandtabs => {
            let w = match opt(args, kw, 0, s::tabsize) { Some(v) => crate::val::us(vm.index(v)?.max(0)), None => 8 };
            vm.room(x.matches('\t').count().saturating_mul(w))?;
            let (mut o, mut col) = (String::new(), 0);
            for c in x.chars() { match c { '\t' => if w > 0 { let k = w - col % w; o.extend(std::iter::repeat_n(' ', k)); col += k }, '\n' | '\r' => { o.push(c); col = 0 } c => { o.push(c); col += 1 } } }
            Val::string(o)
        }
        s::translate if matches!(args, [Val::Dict(d)] if !d.isdefault) && kw.is_empty() => {
            let Some(Val::Dict(d)) = args.first() else { return Ok(None) };
            vm.translate_dict(t, d)?
        }
        s::translate => {
            let (mut o, mut paid) = (String::with_capacity(x.len()), 0);
            for c in x.chars() {
                vm.tick(6)?;
                vm.grown(o.len(), &mut paid)?;
                let r = vm.getitem(&args[0], &Val::Int(c as i64));
                match vm.catch(r, s::LookupError)? { None => o.push(c), Some(Val::None) => {} Some(v) => match v.base() { Val::Int(k) => o.push(char::from_u32(*k as u32).unwrap_or('\u{fffd}')), Val::Str(r) => o.push_str(&r.s), _ => return vm.type_err("character mapping must return integer, None or str") } }
            }
            Val::string(o)
        }
        s::format => { let mut auto = 0; Val::string(format_text(vm, x, args, kw, None, &mut auto, 0)?) }
        s::format_map => { let mut auto = 0; Val::string(format_text(vm, x, &[], &[], args.first(), &mut auto, 0)?) }
        s::removeprefix => { let p = need(vm, 0)?; match x.strip_prefix(p.s.as_str()) { Some(r) if !p.s.is_empty() => Val::str(r), _ => Val::Str(t.clone()) } }
        s::removesuffix => { let p = need(vm, 0)?; match x.strip_suffix(p.s.as_str()) { Some(r) if !p.s.is_empty() => Val::str(r), _ => Val::Str(t.clone()) } }
        _ => return Ok(None),
    }))
}

/// `str.format`.
fn format_text(vm: &mut Vm, t: &str, args: &[Val], kw: Kw, map: Option<&Val>, auto: &mut i64, depth: u32) -> R<String> {
    if depth > 2 { return vm.value_err("Max string recursion exceeded") }
    let c: Vec<char> = t.chars().collect();
    let mut o = String::with_capacity(t.len() + 16);
    let mut i = 0;
    while i < c.len() {
        match c[i] {
            '{' if c.get(i + 1) == Some(&'{') => { o.push('{'); i += 2 }
            '}' if c.get(i + 1) == Some(&'}') => { o.push('}'); i += 2 }
            '}' => return vm.value_err("Single '}' encountered in format string"),
            '{' => {
                let mut d = 1;
                let start = i + 1;
                i += 1;
                while i < c.len() { match c[i] { '{' => d += 1, '}' => { d -= 1; if d == 0 { break } } _ => {} } i += 1 }
                if d != 0 { return vm.value_err(if start >= c.len() { "Single '{' encountered in format string" } else { "expected '}' before end of string" }) }
                let body = &c[start..i];
                i += 1;
                // field [!conv] [:spec]; brackets protect separators
                let mut br = 0;
                let mut cut = body.len();
                for (j, ch) in body.iter().enumerate() { match ch { '[' => br += 1, ']' => br -= 1, ':' | '!' if br <= 0 => { cut = j; break } _ => {} } }
                let field: String = body[..cut].iter().collect();
                let mut rest = &body[cut..];
                let mut conv = 0u8;
                if rest.first() == Some(&'!') { let Some(k) = rest.get(1) else { return vm.value_err("end of string while looking for conversion specifier") }; if !matches!(k, 'r' | 's' | 'a') { return vm.value_err(format!("Unknown conversion specifier '{k}'")) } conv = *k as u8; rest = &rest[2..]; if !rest.is_empty() && rest[0] != ':' { return vm.value_err("expected ':' after conversion specifier") } }
                let spec: String = if rest.first() == Some(&':') { rest[1..].iter().collect() } else { String::new() };
                let split = field.find(['.', '[']).unwrap_or(field.len());
                let (head, tail) = field.split_at(split);
                let mut v = if head.is_empty() || head.bytes().all(|b| b.is_ascii_digit()) {
                    if map.is_some() { return vm.value_err("Format string contains positional fields") }
                    let k = if head.is_empty() { if *auto < 0 { return vm.value_err("cannot switch from manual field specification to automatic field numbering") } *auto += 1; *auto as usize - 1 } else { if *auto > 0 { return vm.value_err("cannot switch from automatic field numbering to manual field specification") } *auto = -1; head.parse::<usize>().unwrap_or(usize::MAX) };
                    match args.get(k) { Some(v) => v.clone(), None => return vm.err(s::IndexError, format!("Replacement index {k} out of range for positional args tuple")) }
                } else if let Some(m) = map { vm.getitem(m, &Val::str(head))? } else {
                    match vm.st.names.lookup(head).and_then(|n| kw_get(kw, n)) { Some(v) => v.clone(), None => return vm.key_err(&Val::str(head)) }
                };
                let mut tl = tail;
                while !tl.is_empty() {
                    if let Some(r) = tl.strip_prefix('.') { let e = r.find(['.', '[']).unwrap_or(r.len()); if e == 0 { return vm.value_err("Empty attribute in format string") } let n = vm.sym(&r[..e]); v = vm.getattr(&v, n)?; tl = &r[e..] }
                    else if let Some(r) = tl.strip_prefix('[') { let Some(e) = r.find(']') else { return vm.value_err("Missing ']' in format string") }; let k = &r[..e]; let k = match k.parse::<i64>() { Ok(n) if !k.starts_with('-') => Val::Int(n), _ => Val::str(k) }; v = vm.getitem(&v, &k)?; tl = &r[e + 1..] }
                    else { return vm.value_err("Only '.' or '[' may follow ']' in format field specifier") }
                }
                let spec = if spec.contains('{') { format_text(vm, &spec, args, kw, map, auto, depth + 1)? } else { spec };
                let r = vm.format_conv(&v, &Val::string(spec), conv)?;
                if let Some(r) = r.as_str() { vm.room(o.len() + r.s.len())?; o.push_str(&r.s) }
            }
            ch => { o.push(ch); i += 1 }
        }
    }
    Ok(o)
}

impl Vm<'_> {
    /// `str.translate` with a plain dict: the answer for each ASCII character is looked up once.
    fn translate_dict(&mut self, t: &Rc<PStr>, d: &Rc<DictObj>) -> R<Val> {
        // `None`: not looked up yet, `Some(None)`: keep the character
        let mut seen: [Option<Option<Val>>; 128] = std::array::from_fn(|_| None);
        let (mut o, mut paid) = (String::with_capacity(t.s.len()), 0);
        for c in t.s.chars() {
            self.tick(1)?;
            self.grown(o.len(), &mut paid)?;
            let get = |vm: &mut Vm| -> R<Option<Val>> { vm.dict_get(d, &Val::Int(c as i64)) };
            let other;
            let hit = if (c as u32) < 128 {
                let slot = &mut seen[c as usize];
                if slot.is_none() { *slot = Some(get(self)?) }
                slot.as_ref().and_then(|v| v.as_ref())
            } else { other = get(self)?; other.as_ref() };
            match hit {
                None => o.push(c),
                Some(Val::None) => {}
                Some(v) => match v.base() { Val::Int(k) => o.push(char::from_u32(*k as u32).unwrap_or('\u{fffd}')), Val::Str(r) => o.push_str(&r.s), _ => return self.type_err("character mapping must return integer, None or str") },
            }
        }
        Ok(Val::string(o))
    }
}

// ------------------------------------------------------------------------------------------ lists

/// A list or tuple looked at without a copy.
enum Seq<'a> { L(&'a Rc<ListObj>), T(&'a [Val]) }
impl Seq<'_> { fn len(&self) -> usize { match self { Seq::L(l) => l.v.borrow().len(), Seq::T(t) => t.len() } } }
/// Equality of two plain values; `None` when user code could run.
#[inline]
fn fast_eq(a: &Val, b: &Val) -> Option<bool> {
    match (a, b) {
        (Val::Int(x), Val::Int(y)) => Some(x == y),
        (Val::Str(x), Val::Str(y)) => Some(Rc::ptr_eq(x, y) || x.s == y.s),
        (Val::Int(_) | Val::Float(_) | Val::Bool(_) | Val::Str(_) | Val::None | Val::Bytes(_), Val::Int(_) | Val::Float(_) | Val::Bool(_) | Val::Str(_) | Val::None | Val::Bytes(_)) => crate::val::key_eq(a, b),
        _ => None,
    }
}

/// Stable sort with Python comparisons. `keys` and `items` move together.
pub fn sort(vm: &mut Vm, mut items: Vec<Val>, key: Option<&Val>, reverse: bool) -> R<Vec<Val>> { sort_in(vm, &mut items, key, reverse)?; Ok(items) }

/// What the items of one tuple position are, when the sort can compare them without the VM.
#[derive(Clone, Copy, PartialEq)]
enum Slot { Int, Str, Num }
/// The kinds of the positions of tuple keys (`None`: some key needs the VM).
fn tuple_slots(k: &[Val]) -> Option<Vec<Slot>> {
    // bit 0: small int, 1: big int, 2: float, 3: string
    let mut seen: Vec<u8> = vec![];
    for v in k {
        let Val::Tuple(t) = v else { return None };
        if t.len() > seen.len() { seen.resize(t.len(), 0) }
        for (p, x) in t.iter().enumerate() {
            seen[p] |= match x {
                Val::Int(n) => if n.unsigned_abs() < 1 << 53 { 1 } else { 2 },
                Val::Float(f) => if f.get().is_nan() { return None } else { 4 },
                Val::Str(_) => 8,
                _ => return None,
            };
        }
    }
    seen.iter().map(|m| match m { 0 | 1 | 2 | 3 => Some(Slot::Int), 8 => Some(Slot::Str), 4 | 5 => Some(Slot::Num), _ => None }).collect()
}
fn by_head(o: std::cmp::Ordering, reverse: bool) -> std::cmp::Ordering { if reverse { o.reverse() } else { o } }
fn slot_num(v: &Val) -> f64 { match v { Val::Float(f) => f.get(), Val::Int(n) => *n as f64, _ => 0.0 } }
fn slot_cmp(a: &Val, b: &Val, s: Slot) -> std::cmp::Ordering {
    match (a, b, s) {
        (Val::Int(x), Val::Int(y), _) => x.cmp(y),
        (Val::Str(x), Val::Str(y), _) => x.s.as_bytes().cmp(y.s.as_bytes()),
        _ => slot_num(a).partial_cmp(&slot_num(b)).unwrap_or(std::cmp::Ordering::Equal),
    }
}
/// The stable order of keys that the VM does not need to compare (`None`: use the VM).
fn plain_order(vm: &mut Vm, k: &[Val], reverse: bool) -> R<Option<Vec<u32>>> {
    use std::cmp::Ordering::Equal;
    let n = k.len();
    let by = |o: std::cmp::Ordering| if reverse { o.reverse() } else { o };
    if k.iter().all(|v| matches!(v, Val::Int(_))) {
        let mut v: Vec<(i64, u32)> = k.iter().enumerate().map(|(i, x)| (if let Val::Int(n) = x { *n } else { 0 }, i as u32)).collect();
        v.sort_unstable_by(|a, b| by(a.0.cmp(&b.0)).then(a.1.cmp(&b.1)));
        return Ok(Some(v.into_iter().map(|x| x.1).collect()));
    }
    if k.iter().all(|v| matches!(v, Val::Str(_))) {
        let strs: Vec<&str> = k.iter().map(|v| if let Val::Str(t) = v { t.s.as_str() } else { "" }).collect();
        // the first sixteen bytes decide most pairs without touching the strings
        let head = |t: &str| { let b = t.as_bytes(); let mut w = [0u8; 16]; let m = b.len().min(16); w[..m].copy_from_slice(&b[..m]); u128::from_be_bytes(w) };
        let mut v: Vec<(u128, u32)> = strs.iter().enumerate().map(|(i, t)| (head(t), i as u32)).collect();
        // a total order (the position breaks ties), so the sort need not be stable
        v.sort_unstable_by(|a, b| by_head(a.0.cmp(&b.0), reverse).then_with(|| by_head(strs[a.1 as usize].as_bytes().cmp(strs[b.1 as usize].as_bytes()), reverse)).then(a.1.cmp(&b.1)));
        return Ok(Some(v.into_iter().map(|x| x.1).collect()));
    }
    if k.iter().all(|v| match v { Val::Float(f) => !f.get().is_nan(), Val::Int(n) => n.unsigned_abs() < 1 << 53, _ => false }) {
        // the bits of a float, turned so that they order as the numbers do (-0.0 is 0.0)
        let ord = |x: f64| { let b = if x == 0.0 { 0 } else { x.to_bits() }; if b >> 63 == 1 { !b } else { b | 1 << 63 } };
        let mut v: Vec<(u64, u32)> = k.iter().enumerate().map(|(i, x)| (ord(slot_num(x)), i as u32)).collect();
        v.sort_unstable_by(|a, b| by(a.0.cmp(&b.0)).then(a.1.cmp(&b.1)));
        return Ok(Some(v.into_iter().map(|x| x.1).collect()));
    }
    if n > 1 {
        // a comparison of tuples walks their items: huge keys take the path that pays item by item
        let (mut items, mut text) = (0usize, 0usize);
        for v in k {
            let Val::Tuple(t) = v else { return Ok(None) };
            items = items.saturating_add(t.len());
            if items > n.saturating_mul(32).saturating_add(4096) { return Ok(None) }
            text = t.iter().fold(text, |a, x| a.saturating_add(if let Val::Str(t) = x { t.s.len() } else { 0 }));
        }
        if let Some(slots) = tuple_slots(k) {
            vm.tick((text as u64 / 256 + items as u64 / 16).saturating_mul(u64::from(usize::BITS - n.leading_zeros())))?;
            let mut idx: Vec<u32> = (0..n as u32).collect();
            idx.sort_by(|a, b| {
                let (Val::Tuple(x), Val::Tuple(y)) = (&k[*a as usize], &k[*b as usize]) else { return Equal };
                for p in 0..x.len().min(y.len()) { let o = slot_cmp(&x[p], &y[p], slots[p]); if o != Equal { return by(o) } }
                by(x.len().cmp(&y.len()))
            });
            return Ok(Some(idx));
        }
    }
    Ok(None)
}

/// Sort `items` in place. When it fails they are as CPython leaves them.
pub fn sort_in(vm: &mut Vm, items: &mut Vec<Val>, key: Option<&Val>, reverse: bool) -> R<()> {
    let n = items.len();
    vm.tick(n as u64 * (usize::BITS - n.leading_zeros()) as u64 / 4)?;
    vm.room(n * 24)?;
    let keyed = matches!(key, Some(f) if !f.is_none());
    // plain integers: no index list is needed
    if !keyed && items.iter().all(|v| matches!(v, Val::Int(_))) {
        let mut v: Vec<i64> = items.iter().map(|v| if let Val::Int(n) = v { *n } else { 0 }).collect();
        // a few long runs: the merge sort sees them. Otherwise pdqsort is faster.
        if v.windows(2).filter(|w| w[0] > w[1]).nth(8).is_none() { v.sort() } else { v.sort_unstable() }
        if reverse { v.reverse() }
        for (slot, n) in items.iter_mut().zip(v) { *slot = Val::Int(n) }
        return Ok(());
    }
    let keys: Option<Vec<Val>> = match key { Some(f) if keyed => { let mut k = Vec::with_capacity(n); for x in items.iter() { k.push(vm.call1(f, x)?) } Some(k) } _ => None };
    let k: &[Val] = keys.as_deref().unwrap_or(items);
    if k.len() >= 2 && k.iter().all(|v| matches!(v, Val::Str(_))) {
        let all: usize = k.iter().map(|v| if let Val::Str(t) = v { t.s.len() } else { 0 }).sum();
        vm.tick(all as u64 / 256 * (usize::BITS - n.leading_zeros()) as u64)?;
    }
    let (idx, done) = match plain_order(vm, k, reverse)? {
        Some(p) => (p, Ok(())),
        None => {
            let mut idx: Vec<u32> = (0..n as u32).collect();
            // as CPython: a reverse sort is a forward one between two turns,
            // and a failed sort leaves the items where it got them to
            if reverse { idx.reverse() }
            let done = crate::timsort::sort(vm, k, &mut idx);
            if reverse { idx.reverse() }
            (idx, done)
        }
    };
    let out: Vec<Val> = idx.iter().map(|i| std::mem::replace(&mut items[*i as usize], Val::None)).collect();
    *items = out;
    done
}

fn list_method(vm: &mut Vm, l: &Rc<ListObj>, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    Ok(Some(match n {
        s::append => { vm.arity("list.append", args, 1, 1, kw, &[])?; l.note(&args[0]); l.v.borrow_mut().push(args[0].clone()); Val::None }
        s::extend => { vm.arity("list.extend", args, 1, 1, kw, &[])?; let xs = vm.collect(&args[0])?; vm.grow(l, xs)?; Val::None }
        s::insert => { vm.arity("insert", args, 2, 2, kw, &[])?; let i = vm.index(&args[0])?; let len = l.v.borrow().len() as i64; let i = if i < 0 { (i + len).max(0) } else { i.min(len) }; vm.tick((len - i) as u64 / 64)?; l.note(&args[1]); l.v.borrow_mut().insert(i as usize, args[1].clone()); Val::None }
        s::pop => {
            vm.arity("pop", args, 0, 1, kw, &[])?;
            let i = match args.first() { Some(v) => vm.index(v)?, None => -1 };
            let len = l.v.borrow().len() as i64;
            if len == 0 { return vm.err(s::IndexError, "pop from empty list") }
            let i = if i < 0 { i + len } else { i };
            if i < 0 || i >= len { return vm.err(s::IndexError, "pop index out of range") }
            vm.tick((len - i) as u64 / 64)?;
            let v = l.v.borrow_mut().remove(i as usize);
            v
        }
        s::remove => {
            vm.arity("list.remove", args, 1, 1, kw, &[])?;
            match vm.scan_eq(Seq::L(l), &args[0], 0, usize::MAX, true)?.1 {
                Some(i) => { let mut b = l.v.borrow_mut(); if i < b.len() { vm.tick((b.len() - i) as u64 / 64)?; let old = b.remove(i); drop(b); drop(old) } Val::None }
                None => return vm.value_err("list.remove(x): x not in list"),
            }
        }
        // (a list that was in use keeps some room: `sort` sees by it that the list changed)
        s::clear => { let v = { let mut b = l.v.borrow_mut(); let room = b.capacity().min(1); std::mem::replace(&mut *b, Vec::with_capacity(room)) }; drop(v); Val::None }
        s::index => return vm.find_in(Seq::L(l), args, "list").map(Some),
        s::count => { vm.arity("list.count", args, 1, 1, kw, &[])?; Val::Int(vm.scan_eq(Seq::L(l), &args[0], 0, usize::MAX, false)?.0) }
        s::sort => {
            vm.arity("sort", args, 0, 0, kw, &[s::key, s::reverse])?;
            let rev = match kw_get(kw, s::reverse) { Some(v) => vm.truth(v)?, None => false };
            let mut items = std::mem::take(&mut *l.v.borrow_mut());
            let r = sort_in(vm, &mut items, kw_get(kw, s::key), rev);
            match r { Ok(()) => { let changed = l.v.borrow().capacity() != 0; *l.v.borrow_mut() = items; if changed { return vm.value_err("list modified during sort") } } Err(e) => { *l.v.borrow_mut() = items; return Err(e) } }
            Val::None
        }
        s::reverse => { let n = l.v.borrow().len(); vm.tick(n as u64 / 32)?; l.v.borrow_mut().reverse(); Val::None }
        s::copy => { let n = l.v.borrow().len(); vm.room(n * 16)?; let v = l.v.borrow().clone(); Val::list(v) }
        _ => return Ok(None),
    }))
}

// ------------------------------------------------------------------------------- dicts and sets

pub fn dict_method(vm: &mut Vm, me: &Val, d: &Rc<DictObj>, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    Ok(Some(match n {
        s::get => { vm.arity("get", args, 1, 2, kw, &[])?; vm.dict_get(d, &args[0])?.or_else(|| args.get(1).cloned()).unwrap_or(Val::None) }
        s::keys | s::values | s::items => { vm.arity(["keys", "values", "items"][(n - s::keys) as usize % 3], args, 0, 0, kw, &[])?; Val::other(Other::View(match n { s::keys => Bt::Keys, s::values => Bt::Values, _ => Bt::Items }, d.clone())) }
        s::pop => { vm.arity("pop", args, 1, 2, kw, &[])?; match vm.dict_del(d, &args[0])? { Some(v) => v, None => match args.get(1) { Some(v) => v.clone(), None => return vm.key_err(&args[0]) } } }
        s::popitem => {
            // `last=False` is OrderedDict's
            let last = match opt(args, kw, 0, s::last) { Some(v) => vm.truth(v)?, None => true };
            let mut t = d.d.borrow_mut();
            let i = if last { t.end.checked_sub(1) } else { t.next(0) };
            match i { Some(i) => { let (k, v) = t.remove(i); t.trim(); drop(t); if d.names.get() { vm.write_globals(d, &k, &Val::Unbound) } Val::tuple(vec![k, v]) } None => { drop(t); let e = vm.exc(s::KeyError, vec![Val::str("popitem(): dictionary is empty")]); return Err(Box::new(Er::Exc(e))) } }
        }
        s::setdefault => { vm.arity("setdefault", args, 1, 2, kw, &[])?; let v = args.get(1).cloned().unwrap_or(Val::None); vm.dict_default(d, &args[0], v)? }
        s::update => { vm.arity("update", args, 0, 1, &[], &[])?; if let Some(a) = args.first() { vm.dict_update(d, a)? } for (k, v) in kw { let k = vm.name_val(*k); vm.dict_set(d, k, v.clone())? } Val::None }
        s::clear => {
            let t = std::mem::take(&mut *d.d.borrow_mut());
            if d.names.get() { for e in t.iter() { vm.write_globals(d, &e.k, &Val::Unbound) } }
            drop(t);
            Val::None
        }
        s::copy => {
            let t = d.d.borrow().clone();
            vm.room(t.e.len() * 40)?;
            if d.isdefault { Val::Dict(DictObj::with_factory(t, d.factory.borrow().clone())) } else { let _ = me; Val::dict(t) }
        }
        s::move_to_end => {
            let last = match opt(args, kw, 1, s::last) { Some(v) => vm.truth(v)?, None => true };
            let h = vm.hash(&args[0])?;
            let Some(i) = vm.dict_pos(d, h, &args[0])? else { return vm.key_err(&args[0]).map(Some) };
            let (k, v) = d.d.borrow_mut().remove(i);
            if last { d.d.borrow_mut().push(h, k, v) } else {
                let old = std::mem::take(&mut *d.d.borrow_mut());
                vm.tick(old.live as u64)?;
                let mut t = Table::default();
                t.push(h, k, v);
                for e in old.iter() { t.push(e.h, e.k.clone(), e.v.clone()) }
                *d.d.borrow_mut() = t;
            }
            Val::None
        }
        s::__missing__ if d.isdefault => { let f = d.factory.borrow().clone(); match f { Some(f) => { let v = vm.call(&f, &[], NO_KW)?; vm.dict_set(d, args[0].clone(), v.clone())?; v } None => return vm.key_err(&args[0]).map(Some) } }
        _ => return Ok(None),
    }))
}

fn set_method(vm: &mut Vm, me: &Val, x: &Rc<SetObj>, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    let frozen = x.frozen;
    let into = |x: &Rc<SetObj>, r: Val| { if let Val::Set(r) = r { if r.t.borrow().iter().any(|e| e.1.nests()) { x.note(&Val::tuple(vec![])) } let t = std::mem::take(&mut *r.t.borrow_mut()); let old = std::mem::replace(&mut *x.t.borrow_mut(), t); drop(old) } };
    Ok(Some(match n {
        s::add if !frozen => { vm.arity("set.add", args, 1, 1, kw, &[])?; vm.set_add(x, args[0].clone())?; Val::None }
        s::remove | s::discard if !frozen => {
            vm.arity("set.remove", args, 1, 1, kw, &[])?;
            let k = if let Val::Set(k) = args[0].base() { Val::Set(SetObj::new(k.t.borrow().clone(), true)) } else { args[0].clone() };
            let h = vm.hash(&k)?;
            match vm.set_find(x, h, &k)? { Some(i) => { let old = x.t.borrow_mut().remove(i); drop(old) } None if n == s::remove => return vm.key_err(&args[0]).map(Some), None => {} }
            Val::None
        }
        s::pop if !frozen => { let v = x.t.borrow_mut().pop(); match v { Some(v) => v, None => { let e = vm.exc(s::KeyError, vec![Val::str("pop from an empty set")]); return Err(Box::new(Er::Exc(e))) } } }
        s::clear if !frozen => { let t = std::mem::take(&mut *x.t.borrow_mut()); drop(t); Val::None }
        s::update if !frozen => { for a in args { vm.set_update(x, a)? } Val::None }
        s::copy => if frozen { me.clone() } else { vm.room(x.t.borrow().t.len() * 24)?; Val::set(SetTable::copy_of(&x.t.borrow()), false) },
        s::union => { vm.room(x.t.borrow().t.len() * 24)?; let o = SetObj::new(SetTable::copy_of(&x.t.borrow()), frozen); for a in args { vm.set_update(&o, a)? } Val::Set(o) }
        s::intersection | s::difference | s::symmetric_difference => {
            let op = match n { s::intersection => BinOp::And, s::difference => BinOp::Sub, _ => BinOp::Xor };
            vm.room(x.t.borrow().t.len() * 24)?;
            let mut r: Option<Rc<SetObj>> = None;
            for a in args {
                let from = r.as_ref().unwrap_or(x).clone();
                // (what the result is built from decides its order, as in CPython)
                let start = match (op, a) {
                    (BinOp::Xor, _) => Some(a.clone()),
                    (BinOp::Sub, _) if r.is_some() || !(matches!(a.base(), Val::Set(_)) || matches!(a, Val::Dict(d) if !d.isdefault)) => Some(Val::Set(from.clone())),
                    _ => None,
                };
                r = Some(match start {
                    // (from the second argument on in the table of the result)
                    Some(_) if op == BinOp::Sub && r.is_some() => {
                        let b = vm.to_set(a)?;
                        vm.tick(b.t.borrow().used as u64)?;
                        vm.set_change(op, &from, &b)?;
                        from
                    }
                    Some(v) => {
                        let o = SetObj::new(SetTable::default(), frozen);
                        vm.set_update(&o, &v)?;
                        let b = if op == BinOp::Xor { from } else { vm.to_set(a)? };
                        vm.tick(b.t.borrow().used as u64)?;
                        vm.set_change(op, &o, &b)?;
                        o
                    }
                    None if op == BinOp::And && !matches!(a.base(), Val::Set(_)) => vm.set_common(&from, a, frozen)?,
                    None => { let b = vm.to_set(a)?; match vm.set_op(op, &from, &b, frozen)? { Val::Set(o) => o, _ => from } }
                });
            }
            Val::Set(r.unwrap_or_else(|| SetObj::new(SetTable::copy_of(&x.t.borrow()), frozen)))
        }
        s::intersection_update | s::difference_update | s::symmetric_difference_update if !frozen => {
            let op = match n { s::intersection_update => BinOp::And, s::difference_update => BinOp::Sub, _ => BinOp::Xor };
            for a in args {
                // (the keys of a dict in its order)
                if op == BinOp::Xor && matches!(a, Val::Dict(_)) { if let Some(ks) = vm.hashed_keys(a) { let n = x.t.borrow().used + ks.len(); vm.tick(n as u64)?; vm.set_toggle(op, x, ks)?; continue } }
                if op == BinOp::And && !matches!(a.base(), Val::Set(_)) { let r = vm.set_common(x, a, false)?; into(x, Val::Set(r)); continue }
                let a = vm.to_set(a)?;
                if op == BinOp::And { let r = vm.set_op(op, x, &a, false)?; into(x, r); continue }
                let n = x.t.borrow().used + a.t.borrow().used;
                vm.tick(n as u64)?;
                vm.set_change(op, x, &a)?
            }
            Val::None
        }
        s::issubset => { let o = vm.to_set(&args[0])?; return vm.compare(CmpOp::Le, &Val::Set(x.clone()), &Val::Set(o)).map(Some) }
        s::issuperset => { let o = vm.to_set(&args[0])?; return vm.compare(CmpOp::Ge, &Val::Set(x.clone()), &Val::Set(o)).map(Some) }
        s::isdisjoint => { for k in vm.collect(&args[0])? { if vm.set_has(x, &k)? { return Ok(Some(Val::Bool(Flag::F))) } } Val::Bool(Flag::T) }
        _ => return Ok(None),
    }))
}

// ---------------------------------------------------------------------------------------- numbers

fn num_method(vm: &mut Vm, v: &Val, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    let Some(x) = v.num() else { return Ok(None) };
    Ok(Some(match n {
        s::bit_length => Val::Int(match x { Num::I(n) => 64 - n.unsigned_abs().leading_zeros() as i64, Num::B(b) => b.bit_length() as i64, _ => return Ok(None) }),
        s::bit_count => Val::Int(match x { Num::I(n) => n.unsigned_abs().count_ones() as i64, Num::B(b) => b.abs().to_bytes_le().iter().map(|b| b.count_ones() as i64).sum(), _ => return Ok(None) }),
        s::conjugate => v.clone(),
        s::is_integer => Val::Bool(match x { Num::F(f) => Flag::new(f.is_finite() && f.fract() == 0.0), _ => Flag::new(true) }),
        s::as_integer_ratio => match x {
            Num::F(f) => {
                if !f.is_finite() { return vm.err(if f.is_nan() { s::ValueError } else { s::OverflowError }, format!("cannot convert {} to integer ratio", if f.is_nan() { "NaN" } else { "Infinity" })) }
                let (mut m, mut e) = (f, 0u64);
                while m.fract() != 0.0 { m *= 2.0; e += 1 }
                let a = BigInt::from_f64(m).unwrap_or_else(|| BigInt::from_i64(0));
                Val::tuple(vec![Val::big(a), Val::big(BigInt::from_i64(1).shl(e))])
            }
            Num::I(n) => Val::tuple(vec![Val::Int(n), Val::Int(1)]),
            _ => Val::tuple(vec![v.clone(), Val::Int(1)]),
        },
        s::hex if matches!(x, Num::F(_)) => { let Num::F(f) = x else { return Ok(None) }; Val::string(crate::mods::float_hex(f)) }
        s::to_bytes => {
            let len = match opt(args, kw, 0, s::length) { Some(v) => vm.index(v)?, None => 1 };
            if len < 0 { return vm.value_err("length argument must be non-negative") }
            let order = match opt(args, kw, 1, s::byteorder) { Some(v) => vm.want_str(v, "byteorder")?.s.clone(), None => "big".into() };
            let signed = match kw_get(kw, s::signed) { Some(v) => vm.truth(v)?, None => false };
            vm.room(crate::val::us(len))?;
            let b = to_big(&x);
            if b.is_negative() && !signed { return vm.err(s::OverflowError, "can't convert negative int to unsigned") }
            let bits = if b.is_negative() { b.not().bit_length() } else { b.bit_length() } + signed as u64;
            if bits > len as u64 * 8 { return vm.err(s::OverflowError, "int too big to convert") }
            let two = if b.is_negative() { b.add(&BigInt::from_i64(1).shl(len as u64 * 8)) } else { b };
            let mut o = two.to_bytes_le();
            o.resize(len as usize, 0);
            if order == "big" { o.reverse() } else if order != "little" { return vm.value_err("byteorder must be either 'little' or 'big'") }
            Val::bytes(o)
        }
        _ => return Ok(None),
    }))
}

// ------------------------------------------------------------------------------------------ bytes

pub fn find_bytes(h: &[u8], n: &[u8], rev: bool) -> Option<usize> {
    if rev { crate::fast::rfind(h, n) } else { crate::fast::find(h, n) }
}
pub fn decode(vm: &mut Vm, b: &[u8], enc: &str, errs: &str) -> R<Val> {
    vm.room(b.len())?;
    let enc: std::borrow::Cow<str> = match enc { "utf-8" | "utf8" | "ascii" | "latin-1" => enc.into(), _ => enc.to_lowercase().replace('_', "-").into() };
    Ok(Val::string(match enc.as_ref() {
        "utf-8" | "utf8" | "utf-8-sig" => {
            let b = if enc == "utf-8-sig" { b.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(b) } else { b };
            match std::str::from_utf8(b) {
                Ok(t) => t.to_string(),
                Err(e) => match errs {
                    "ignore" | "replace" | "backslashreplace" => {
                        let mut o = String::new();
                        for c in b.utf8_chunks() { o.push_str(c.valid()); if !c.invalid().is_empty() { match errs { "replace" => o.push('\u{fffd}'), "backslashreplace" => for x in c.invalid() { o.push_str(&format!("\\x{x:02x}")) }, _ => {} } } }
                        o
                    }
                    _ => {
                        let i = e.valid_up_to();
                        let why = if e.error_len().is_none() { "unexpected end of data" } else if b[i] >= 0xf5 || (0x80..0xc2).contains(&b[i]) { "invalid start byte" } else { "invalid continuation byte" };
                        return Err(decode_error(vm, "utf-8", b, i, e.error_len().map_or(b.len(), |n| i + n), why));
                    }
                },
            }
        }
        "ascii" | "us-ascii" => { if let Some(i) = b.iter().position(|c| *c >= 128) { if errs == "strict" { return Err(decode_error(vm, "ascii", b, i, i + 1, "ordinal not in range(128)")) } } b.iter().filter(|c| **c < 128 || errs == "replace").map(|c| if *c < 128 { *c as char } else { '\u{fffd}' }).collect() }
        "latin-1" | "latin1" | "iso-8859-1" => b.iter().map(|c| *c as char).collect(),
        "utf-16" | "utf-16-le" | "utf-16-be" => { let big = enc == "utf-16-be" || (enc == "utf-16" && b.starts_with(&[0xfe, 0xff])); let b = if enc == "utf-16" && (b.starts_with(&[0xff, 0xfe]) || b.starts_with(&[0xfe, 0xff])) { &b[2..] } else { b }; let u: Vec<u16> = b.chunks_exact(2).map(|p| if big { u16::from_be_bytes([p[0], p[1]]) } else { u16::from_le_bytes([p[0], p[1]]) }).collect(); String::from_utf16_lossy(&u) }
        _ => return other_codec(vm, "decode", Val::bytes(b.to_vec()), &enc, errs),
    }))
}
fn decode_error(vm: &mut Vm, enc: &str, b: &[u8], start: usize, end: usize, why: &str) -> Box<Er> {
    let x = vm.exc(s::UnicodeDecodeError, vec![Val::str(enc), Val::bytes(b.to_vec()), Val::Int(start as i64), Val::Int(end as i64), Val::str(why)]);
    Box::new(Er::Exc(x))
}
/// A text codec of the `codecs` module.
pub fn other_codec(vm: &mut Vm, func: &str, v: Val, enc: &str, errs: &str) -> R<Val> {
    let key: String = enc.chars().filter(char::is_ascii_alphanumeric).collect();
    if matches!(key.as_str(), "rot13" | "hex" | "hexcodec" | "base64" | "base64codec" | "zip" | "zlib" | "zlibcodec") {
        return vm.err(s::LookupError, format!("'{enc}' is not a text encoding; use codecs.{func}() to handle arbitrary codecs"));
    }
    let m = vm.load("codecs")?;
    let f = vm.sym(func);
    let f = vm.getattr(&Val::Module(m as u64), f)?;
    vm.nested(|vm| vm.call(&f, &[v, Val::str(enc), Val::str(errs)], NO_KW))
}

/// Whitespace of `bytes` methods.
fn byte_space(c: &u8) -> bool { matches!(c, 9..=13 | 32) }
/// The slice `args[i]..args[i + 1]` of `len` items; `None` when it ends before it starts.
fn byte_range(vm: &mut Vm, args: &[Val], i: usize, len: usize) -> R<Option<(usize, usize)>> {
    let len = len as i64;
    let mut g = |k: usize, d: i64| -> R<i64> { match args.get(k) { Some(v) if !v.is_none() => { let x = vm.clamp_index(v, BAD_BOUND)?; Ok(if x < 0 { (x + len).max(0) } else { x }) } _ => Ok(d) } };
    let (a, e) = (g(i, 0)?, g(i + 1, len)?.min(len));
    Ok(if a > e { None } else { Some((a as usize, e as usize)) })
}
const HEX: &[u8; 16] = b"0123456789abcdef";
pub(crate) fn hex_text(vm: &mut Vm, b: &[u8], args: &[Val]) -> R<String> {
    let sep = match args.first() {
        Some(v) if !v.is_none() => {
            let t: String = match v.as_str() { Some(t) => t.s.clone(), None => match vm.bytes_of(v) { Some(x) => x.iter().map(|c| *c as char).collect(), None => return vm.type_err("sep must be str or bytes.") } };
            if t.chars().count() != 1 { return vm.value_err("sep must be length 1.") }
            if !t.is_ascii() { return vm.value_err("sep must be ASCII.") }
            t
        }
        _ => String::new(),
    };
    let per = match args.get(1) { Some(v) => vm.index(v)?, None => 1 };
    let (len, k) = (b.len(), per.unsigned_abs() as usize);
    vm.room(len * 3)?;
    vm.tick(len as u64 / 4)?;
    let group = if sep.is_empty() { 0 } else { k };
    let mut o = vec![0u8; len * 2];
    for (d, x) in o.chunks_exact_mut(2).zip(b) { d[0] = HEX[(x >> 4) as usize]; d[1] = HEX[(x & 15) as usize] }
    if group != 0 {
        let mut t = Vec::with_capacity(len * 3);
        for (i, d) in o.chunks_exact(2).enumerate() {
            // a positive group size counts from the right end, a negative one from the left
            if i > 0 && (if per > 0 { (len - i) % group == 0 } else { i % group == 0 }) { t.extend_from_slice(sep.as_bytes()) }
            t.extend_from_slice(d);
        }
        o = t;
    }
    Ok(String::from_utf8(o).unwrap_or_default())
}
fn bytes_method(vm: &mut Vm, b: &[u8], cell: Option<&Rc<OtherObj>>, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    let make = |v: Vec<u8>| if cell.is_some() { Val::other(Other::ByteArray(v.into())) } else { Val::bytes(v) };
    vm.tick(if matches!(n, s::startswith | s::endswith) { 1 } else { b.len() as u64 / 32 })?;
    let need = |vm: &mut Vm, i: usize| -> R<Vec<u8>> { match args.get(i) { Some(v) => match vm.bytes_of(v) { Some(b) => Ok(b), None => { let t = vm.type_name(v); vm.type_err(format!("a bytes-like object is required, not '{t}'")) } }, None => { let m = vm.nm(n).to_string(); vm.type_err(format!("{m}() takes at least 1 argument (0 given)")) } } };
    // searches also take one byte as an int
    let needle = |vm: &mut Vm| -> R<Vec<u8>> { match args.first().map(|v| v.base()) { Some(Val::Int(k)) => if (0..256).contains(k) { Ok(vec![*k as u8]) } else { vm.value_err("byte must be in range(0, 256)") }, None => need(vm, 0), Some(v) => match vm.bytes_of(v) {
        Some(b) => Ok(b),
        None => { let bad = format!("argument should be integer or bytes-like object, not '{}'", vm.type_name(&args[0])); match u8::try_from(vm.clamp_index(&args[0], &bad)?) { Ok(k) => Ok(vec![k]), Err(_) => vm.value_err("byte must be in range(0, 256)") } }
    } } };
    Ok(Some(match n {
        // `decode()` and `decode("utf-8")` of valid UTF-8
        s::decode if kw.is_empty() && (args.is_empty() || matches!(args, [Val::Str(e)] if e.s == "utf-8" || e.s == "utf8")) && std::str::from_utf8(b).is_ok() => { vm.room(b.len())?; Val::str(std::str::from_utf8(b).unwrap_or_default()) }
        s::decode => { let e = match opt(args, kw, 0, s::encoding) { Some(v) => codec_arg(vm, v, "decode", "encoding")?.s.clone(), None => "utf-8".into() }; let r = match opt(args, kw, 1, s::errors) { Some(v) => codec_arg(vm, v, "decode", "errors")?.s.clone(), None => "strict".into() }; decode(vm, b, &e, &r)? }
        s::hex => Val::string(hex_text(vm, b, args)?),
        s::__bytes__ => Val::bytes(b.to_vec()),
        s::find | s::rfind | s::index | s::rindex | s::count => {
            let p = needle(vm)?;
            let range = byte_range(vm, args, 1, b.len())?;
            let (a, h) = match range { Some((a, e)) => (a, Some(&b[a..e])), None => (0, None) };
            if n == s::count {
                let Some(h) = h else { return Ok(Some(Val::Int(0))) };
                if p.is_empty() { return Ok(Some(Val::Int(h.len() as i64 + 1))) }
                let c = crate::fast::count(h, &p);
                vm.tick(c as u64 * (1 + p.len() as u64 / 8))?;
                return Ok(Some(Val::Int(c as i64)));
            }
            match h.and_then(|h| find_bytes(h, &p, matches!(n, s::rfind | s::rindex))) { Some(i) => Val::Int((i + a) as i64), None if matches!(n, s::index | s::rindex) => return vm.value_err("subsection not found"), None => Val::Int(-1) }
        }
        s::startswith | s::endswith => {
            let what = if n == s::startswith { "startswith" } else { "endswith" };
            let Some(first) = args.first() else { return need(vm, 0).map(|_| None) };
            let items: Vec<Val> = match first { Val::Tuple(t) => t.to_vec(), v => vec![v.clone()] };
            let mut ps = vec![];
            for x in &items { vm.tick(1)?; match vm.bytes_of(x) { Some(p) => ps.push(p), None => { let t = vm.type_name(x); return vm.type_err(format!("{what} first arg must be bytes or a tuple of bytes, not {t}")) } } }
            let found = match byte_range(vm, args, 1, b.len())? { Some((a, e)) => ps.iter().any(|p| if n == s::startswith { b[a..e].starts_with(p) } else { b[a..e].ends_with(p) }), None => false };
            Val::bool(found)
        }
        s::split | s::rsplit => {
            let max = match args.get(1) { Some(v) => vm.index(v)?, None => -1 };
            let max = if max < 0 { usize::MAX } else { max as usize };
            let right = n == s::rsplit;
            let mut out: Vec<Val> = vec![];
            let mut rest = b;
            if args.first().is_some_and(|v| !v.is_none()) {
                let p = need(vm, 0)?;
                if p.is_empty() { return vm.value_err("empty separator") }
                while out.len() < max {
                    let Some(j) = find_bytes(rest, &p, right) else { break };
                    vm.tick(8 + p.len() as u64 / 8)?;
                    if out.len() % 256 == 0 { vm.room(256 * 80)? }
                    if right { out.push(make(rest[j + p.len()..].to_vec())); rest = &rest[..j] } else { out.push(make(rest[..j].to_vec())); rest = &rest[j + p.len()..] }
                }
                out.push(make(rest.to_vec()));
            } else {
                loop {
                    if right { while rest.last().is_some_and(byte_space) { rest = &rest[..rest.len() - 1] } } else { while rest.first().is_some_and(byte_space) { rest = &rest[1..] } }
                    if rest.is_empty() { break }
                    if out.len() >= max { out.push(make(rest.to_vec())); break }
                    vm.tick(8)?;
                    if out.len() % 256 == 0 { vm.room(256 * 80)? }
                    if right { let i = rest.iter().rposition(byte_space).map_or(0, |i| i + 1); out.push(make(rest[i..].to_vec())); rest = &rest[..i] } else { let i = rest.iter().position(byte_space).unwrap_or(rest.len()); out.push(make(rest[..i].to_vec())); rest = &rest[i..] }
                }
            }
            if right { out.reverse() }
            Val::list(out)
        }
        s::splitlines => {
            let keep = match args.first() { Some(v) => vm.truth(v)?, None => false };
            let (mut out, mut i) = (vec![], 0);
            while i < b.len() {
                let j = i + b[i..].iter().position(|c| matches!(c, b'\n' | b'\r')).unwrap_or(b.len() - i);
                let e = if j == b.len() { j } else if b[j] == b'\r' && b.get(j + 1) == Some(&b'\n') { j + 2 } else { j + 1 };
                vm.tick(8)?;
                if out.len() % 256 == 0 { vm.room(256 * 80)? }
                out.push(make(b[i..if keep { e } else { j }].to_vec()));
                i = e;
            }
            Val::list(out)
        }
        s::expandtabs => {
            let t = match args.first() { Some(v) => vm.index(v)?, None => 8 };
            let (mut o, mut col, mut paid) = (vec![], 0usize, 0);
            for &c in b {
                match c {
                    b'\t' => if t > 0 { let t = crate::val::us(t); let k = t - col % t; vm.room(k)?; vm.grown(o.len(), &mut paid)?; o.extend(std::iter::repeat_n(b' ', k)); col += k },
                    b'\n' | b'\r' => { o.push(c); col = 0 }
                    _ => { o.push(c); col += 1 }
                }
            }
            make(o)
        }
        s::strip | s::lstrip | s::rstrip => {
            let set = match args.first() { Some(v) if !v.is_none() => need(vm, 0)?, _ => b" \t\n\r\x0b\x0c".to_vec() };
            let mut has = [false; 256];
            for c in &set { has[*c as usize] = true }
            let (mut i, mut j) = (0, b.len());
            if n != s::rstrip { while i < j && has[b[i] as usize] { i += 1 } }
            if n != s::lstrip { while j > i && has[b[j - 1] as usize] { j -= 1 } }
            make(b[i..j].to_vec())
        }
        s::join => {
            let Some(it) = args.first() else { return need(vm, 0).map(|_| None) };
            let (mut o, mut paid) = (vec![], 0);
            for (i, x) in vm.collect(it)?.iter().enumerate() { if i > 0 { o.extend_from_slice(b) } match vm.bytes_of(x) { Some(y) => o.extend(y), None => { let t = vm.type_name(x); return vm.type_err(format!("sequence item {i}: expected a bytes-like object, {t} found")) } } vm.tick(1)?; vm.grown(o.len(), &mut paid)? }
            make(o)
        }
        s::replace => {
            let (p, q) = (need(vm, 0)?, need(vm, 1)?);
            let max = match args.get(2) { Some(v) => vm.index(v)?, None => -1 };
            let max = if max < 0 { usize::MAX } else { max as usize };
            let (mut o, mut i, mut done, mut paid) = (vec![], 0, 0, 0);
            if p.is_empty() {
                while done < max && done <= b.len() { o.extend_from_slice(&q); if done < b.len() { o.push(b[done]) } done += 1; vm.tick(1)?; vm.grown(o.len(), &mut paid)? }
                i = done.min(b.len());
            } else {
                while done < max { let Some(j) = find_bytes(&b[i..], &p, false) else { break }; o.extend_from_slice(&b[i..i + j]); o.extend_from_slice(&q); i += j + p.len(); done += 1; vm.tick(1 + p.len() as u64 / 8)?; vm.grown(o.len(), &mut paid)? }
            }
            o.extend_from_slice(&b[i..]);
            make(o)
        }
        s::upper => make(b.to_ascii_uppercase()), s::lower => make(b.to_ascii_lowercase()),
        s::swapcase => make(b.iter().map(|c| if c.is_ascii_uppercase() { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }).collect()),
        s::capitalize => make(b.iter().enumerate().map(|(i, c)| if i == 0 { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }).collect()),
        s::title => { let mut word = false; make(b.iter().map(|c| { let r = if word { c.to_ascii_lowercase() } else { c.to_ascii_uppercase() }; word = c.is_ascii_alphabetic(); r }).collect()) }
        s::istitle => {
            let (mut word, mut any, mut ok) = (false, false, true);
            for c in b { if c.is_ascii_uppercase() { ok &= !word; word = true; any = true } else if c.is_ascii_lowercase() { ok &= word; word = true; any = true } else { word = false } }
            Val::bool(ok && any)
        }
        s::isascii => Val::bool(b.is_ascii()),
        s::isdigit => Val::bool(!b.is_empty() && b.iter().all(u8::is_ascii_digit)), s::isalpha => Val::bool(!b.is_empty() && b.iter().all(u8::is_ascii_alphabetic)),
        s::isalnum => Val::bool(!b.is_empty() && b.iter().all(u8::is_ascii_alphanumeric)), s::isspace => Val::bool(!b.is_empty() && b.iter().all(byte_space)),
        s::isupper => Val::bool(b.iter().any(u8::is_ascii_uppercase) && !b.iter().any(u8::is_ascii_lowercase)), s::islower => Val::bool(b.iter().any(u8::is_ascii_lowercase) && !b.iter().any(u8::is_ascii_uppercase)),
        s::ljust | s::rjust | s::center | s::zfill => {
            let t = Rc::new(PStr::new(b.iter().map(|c| *c as char).collect()));
            let a: Vec<Val> = args.iter().map(|v| match vm.bytes_of(v) { Some(x) => Val::string(x.iter().map(|c| *c as char).collect()), None => v.clone() }).collect();
            match str_method(vm, &t, n, &a, kw)? { Some(Val::Str(t)) => make(t.s.chars().map(|c| c as u8).collect()), r => return Ok(r) }
        }
        s::partition | s::rpartition => {
            let p = need(vm, 0)?;
            if p.is_empty() { return vm.value_err("empty separator") }
            match find_bytes(b, &p, n == s::rpartition) { Some(i) => Val::tuple(vec![make(b[..i].to_vec()), make(p.clone()), make(b[i + p.len()..].to_vec())]), None if n == s::partition => Val::tuple(vec![make(b.to_vec()), make(vec![]), make(vec![])]), None => Val::tuple(vec![make(vec![]), make(vec![]), make(b.to_vec())]) }
        }
        s::removeprefix => { let p = need(vm, 0)?; make(b.strip_prefix(p.as_slice()).unwrap_or(b).to_vec()) }
        s::removesuffix => { let p = need(vm, 0)?; make(b.strip_suffix(p.as_slice()).unwrap_or(b).to_vec()) }
        s::translate => {
            let tab = if args.first().is_some_and(Val::is_none) { None } else { Some(need(vm, 0)?) };
            if tab.as_ref().is_some_and(|t| t.len() != 256) { return vm.value_err("translation table must be 256 characters long") }
            let del = if args.len() > 1 { need(vm, 1)? } else { vec![] };
            let mut gone = [false; 256];
            for c in &del { gone[*c as usize] = true }
            make(b.iter().filter(|c| !gone[**c as usize]).map(|c| tab.as_ref().and_then(|t| t.get(*c as usize).copied()).unwrap_or(*c)).collect())
        }
        _ => return Ok(None),
    }))
}

// -------------------------------------------------------------------------- generators, exceptions

/// The exception for `throw(e)` or the old form `throw(type, value, tb)`.
fn to_throw(vm: &mut Vm, args: &[Val]) -> R<Val> {
    match (args.first(), args.get(1)) {
        (Some(c @ Val::Class(_)), Some(v)) if !v.is_none() => {
            if matches!(v, Val::Inst(i) if matches!(i.load, Load::Exc(_))) { return Ok(v.clone()) }
            let one = [v.clone()];
            let e = vm.call(c, if let Val::Tuple(t) = v { &t[..] } else { &one }, NO_KW)?;
            vm.make_exc(&e)
        }
        (Some(e), _) => vm.make_exc(e),
        _ => vm.type_err("throw expected at least 1 argument, got 0"),
    }
}
fn gen_method(vm: &mut Vm, v: &Val, g: &Rc<GenObj>, n: Sym, args: &[Val]) -> R<Option<Val>> {
    let done = |vm: &mut Vm, r: Option<Val>| match r { Some(v) => Ok(Some(v)), None => { let v = std::mem::take(&mut vm.st.retval); Err(vm.stop_iteration(if v.unbound() { Val::None } else { v })) } };
    if g.kind == Bt::AsyncGen {
        return Ok(Some(match n {
            s::__aiter__ => v.clone(),
            s::__anext__ => Val::other(Other::ANext(v.clone(), Cell::new(false))),
            s::asend => Val::other(Other::ANext(Val::tuple(vec![v.clone(), args[0].clone()]), Cell::new(false))),
            s::aclose => { let e = vm.exc(s::GeneratorExit, vec![]); Val::other(Other::ANext(Val::tuple(vec![v.clone(), e, Val::Bool(Flag::T)]), Cell::new(false))) }
            s::athrow => { let e = to_throw(vm, args)?; Val::other(Other::ANext(Val::tuple(vec![v.clone(), e, Val::Bool(Flag::F)]), Cell::new(false))) }
            _ => return Ok(None),
        }));
    }
    match n {
        s::send => { vm.arity("send", args, 1, 1, NO_KW, &[])?; let r = vm.resume(g, Ok(args[0].clone()))?; done(vm, r) }
        s::throw => { let e = to_throw(vm, args)?; let r = vm.resume(g, Err(e))?; done(vm, r) }
        s::close => vm.gen_close(g).map(Some),
        s::__iter__ | s::__await__ => Ok(Some(v.clone())),
        _ => Ok(None),
    }
}

/// A group like `me` with the exceptions `v` (None: no exceptions).
pub fn part_of(vm: &mut Vm, me: &Val, v: Vec<Val>) -> R<Val> {
    let Val::Inst(i) = me else { return Ok(Val::None) };
    let Load::Exc(d) = &i.load else { return Ok(Val::None) };
    if v.is_empty() { return Ok(Val::None) }
    let g = vm.method(me, s::derive, &[Val::list(v)])?;
    if let Val::Inst(j) = &g {
        if let Load::Exc(e) = &j.load {
            let (cause, context, tb) = { let d = d.borrow(); (d.cause.clone(), d.context.clone(), d.tb.clone()) };
            for x in cause.iter().chain(context.iter()) { j.note(x) }
            let mut e = e.borrow_mut();
            e.cause = cause; e.context = context; e.suppress = true; e.tb = tb;
        }
        if let Some(Val::List(l)) = vm.own_attr(i, s::__notes__) { let l = l.v.borrow().clone(); vm.set_own(j, s::__notes__, Val::list(l)) }
    }
    Ok(g)
}
fn exc_method(vm: &mut Vm, me: &Val, i: &Rc<InstObj>, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    let Load::Exc(d) = &i.load else { return Ok(None) };
    let group = || std::iter::once(i.cls()).chain(i.cls().mro.iter().cloned()).any(|c| c.sym == s::BaseExceptionGroup);
    Ok(Some(match n {
        s::__init__ => {
            for a in args { i.note(a) }
            let c = i.cls();
            let kept = if std::iter::once(&c).chain(&c.mro).any(|k| k.sym == s::OSError) { vm.os_args(i, args) } else { args.to_vec() };
            d.borrow_mut().args = kept;
            for (k, v) in kw { vm.set_own(i, *k, v.clone()) }
            Val::None
        }
        s::with_traceback => me.clone(),
        s::add_note => { let Some(t) = args.first().and_then(|v| v.as_str()) else { return vm.type_err("note must be a str") }; let t = Val::Str(t.clone()); match vm.own_attr(i, s::__notes__) { Some(Val::List(l)) => l.v.borrow_mut().push(t), _ => vm.set_own(i, s::__notes__, Val::list(vec![t])) } Val::None }
        s::split | s::subgroup if group() => {
            vm.arity("split", args, 1, 1, kw, &[])?;
            let xs = d.borrow().args.get(1).cloned().unwrap_or(Val::None);
            let xs = vm.collect(&xs)?;
            let (mut yes, mut no) = (vec![], vec![]);
            let hit = |vm: &mut Vm, x: &Val| -> R<bool> { match &args[0] { Val::Class(_) | Val::Tuple(_) if !matches!(&args[0], Val::Class(c) if !c.is_exc()) => vm.exc_match(x, &args[0]), f => { let r = vm.call1(f, x)?; vm.truth(&r) } } };
            for x in xs {
                let sub = matches!(&x, Val::Inst(j) if j.cls().is_sub(&crate::obj::builtin_class(s::BaseExceptionGroup)));
                if hit(vm, &x)? { yes.push(x) } else if sub { if let Val::Tuple(p) = vm.method(&x, s::split, args)? { if !p[0].is_none() { yes.push(p[0].clone()) } if !p[1].is_none() { no.push(p[1].clone()) } } } else { no.push(x) }
            }
            let y = part_of(vm, me, yes)?;
            if n == s::subgroup { return Ok(Some(y)) }
            let z = part_of(vm, me, no)?;
            Val::tuple(vec![y, z])
        }
        s::derive if group() => { let m = args.get(1).cloned().unwrap_or_else(|| d.borrow().args.first().cloned().unwrap_or_default()); let c = i.cls(); let c = if c.builtin { c } else { crate::obj::builtin_class(s::ExceptionGroup) }; return vm.call(&Val::Class(c), &[m, args[0].clone()], NO_KW).map(Some) }
        s::__setstate__ => Val::None,
        _ => return Ok(None),
    }))
}

// ------------------------------------------------------------------------------------- the others

pub fn deque_push(o: &Rc<OtherObj>, v: Val, left: bool) {
    let Other::Deque(d, max) = &o.o else { return };
    o.note(&v);
    let mut d = d.borrow_mut();
    if *max == Some(0) { return }
    let old = if max.is_some_and(|m| d.len() >= m) { if left { d.pop_back() } else { d.pop_front() } } else { None };
    if left { d.push_front(v) } else { d.push_back(v) }
    drop(d);
    drop(old);
}
fn deque_method(vm: &mut Vm, o: &Rc<OtherObj>, d: &std::cell::RefCell<VecDeque<Val>>, max: Option<usize>, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    if matches!(n, s::rotate | s::reverse | s::insert | s::copy | s::count | s::index | s::remove) { let k = d.borrow().len(); vm.tick(k as u64 / 16)?; if n != s::reverse && n != s::insert && n != s::rotate { vm.room(k * 16)? } }
    let items = || d.borrow().iter().cloned().collect::<Vec<_>>();
    Ok(Some(match n {
        s::append | s::appendleft => { vm.arity("append", args, 1, 1, kw, &[])?; deque_push(o, args[0].clone(), n == s::appendleft); Val::None }
        s::pop | s::popleft => { let v = if n == s::pop { d.borrow_mut().pop_back() } else { d.borrow_mut().pop_front() }; match v { Some(v) => v, None => return vm.err(s::IndexError, "pop from an empty deque") } }
        s::extend | s::extendleft => { for v in vm.collect(&args[0])? { deque_push(o, v, n == s::extendleft) } Val::None }
        s::rotate => { let k = match args.first() { Some(v) => vm.index(v)?, None => 1 }; let mut d = d.borrow_mut(); let len = d.len() as i64; if len > 0 { d.rotate_right(k.rem_euclid(len) as usize) } Val::None }
        s::clear => { let v = std::mem::take(&mut *d.borrow_mut()); drop(v); Val::None }
        s::copy => Val::other(Other::Deque(d.borrow().clone().into(), max)),
        s::reverse => { d.borrow_mut().make_contiguous().reverse(); Val::None }
        s::count => { let mut c = 0; for x in items() { vm.tick(1)?; if vm.eq(&x, &args[0])? { c += 1 } } Val::Int(c) }
        s::index => { vm.tick(d.borrow().len() as u64 / 8)?; return vm.find_in(Seq::T(&items()), args, "deque").map(Some) }
        s::insert => { if max.is_some_and(|m| d.borrow().len() >= m) { return vm.err(s::IndexError, "deque already at its maximum size") } let i = vm.index(&args[0])?; let len = d.borrow().len() as i64; let i = if i < 0 { (i + len).max(0) } else { i.min(len) }; o.note(&args[1]); d.borrow_mut().insert(i as usize, args[1].clone()); Val::None }
        s::remove => { for (i, x) in items().iter().enumerate() { vm.tick(1)?; if vm.eq(x, &args[0])? { d.borrow_mut().remove(i); return Ok(Some(Val::None)) } } let t = format!("{} is not in deque", vm.repr(&args[0])?); return vm.value_err(t) }
        s::__reversed__ => Val::iter({ let n = d.borrow().len(); It::DequeRev(o.clone(), n, n) }),
        _ => return Ok(None),
    }))
}

fn other_method(vm: &mut Vm, me: &Val, o: &Rc<OtherObj>, n: Sym, args: &[Val], kw: Kw) -> R<Option<Val>> {
    match &o.o {
        Other::Complex(a, b) => crate::cplx::method(vm, me, (*a, *b), n),
        Other::Deque(d, max) => deque_method(vm, o, d, *max, n, args, kw),
        Other::ByteArray(b) => {
            if !matches!(n, s::append | s::clear) { let k = b.borrow().len(); vm.tick(k as u64 / 256)?; if n == s::copy { vm.room(k)? } }
            Ok(Some(match n {
                s::append => { let v = vm.index(&args[0])?; if !(0..256).contains(&v) { return vm.value_err("byte must be in range(0, 256)") } b.borrow_mut().push(v as u8); Val::None }
                s::extend => { let v = match vm.bytes_of(&args[0]) { Some(v) => v, None => vm.byte_list(&args[0])? }; vm.room(v.len())?; b.borrow_mut().extend(v); Val::None }
                s::pop => { let i = match args.first() { Some(v) => vm.index(v)?, None => -1 }; let len = b.borrow().len() as i64; if len == 0 { return vm.err(s::IndexError, "pop from empty bytearray") } let i = if i < 0 { i + len } else { i }; if i < 0 || i >= len { return vm.err(s::IndexError, "pop index out of range") } let v = b.borrow_mut().remove(i as usize); Val::Int(v as i64) }
                s::insert => { let i = vm.index(&args[0])?; let v = vm.index(&args[1])?; let len = b.borrow().len() as i64; if !(0..256).contains(&v) { return vm.value_err("byte must be in range(0, 256)") } b.borrow_mut().insert(if i < 0 { (i + len).max(0) } else { i.min(len) } as usize, v as u8); Val::None }
                s::remove => { let v = vm.index(&args[0])?; let p = b.borrow().iter().position(|x| *x as i64 == v); match p { Some(p) => { b.borrow_mut().remove(p); } None => return vm.value_err("value not found in bytearray") } Val::None }
                s::clear => { b.borrow_mut().clear(); Val::None }
                s::reverse => { b.borrow_mut().reverse(); Val::None }
                s::copy => Val::other(Other::ByteArray(b.borrow().clone().into())),
                _ => { let v = b.borrow().clone(); return bytes_method(vm, &v, Some(o), n, args, kw) }
            }))
        }
        Other::Memory(m) => {
            use crate::val::MemView;
            if n == s::release { m.released.set(true); return Ok(Some(Val::None)) }
            if n == s::__exit__ { m.released.set(true); return Ok(Some(Val::None)) }
            if m.released.get() { return vm.value_err("operation forbidden on released memoryview object") }
            if n != s::__enter__ { vm.room(m.len)?; vm.tick(m.len as u64 / 64)? }
            Ok(Some(match n {
                s::__enter__ => me.clone(),
                s::tobytes => Val::bytes(m.bytes()),
                s::tolist => { let b = m.bytes(); vm.room(b.len() * 16)?; Val::list(b.into_iter().map(|x| Val::Int(x as i64)).collect()) }
                s::hex => { let b = m.bytes(); return bytes_method(vm, &b, None, n, args, kw) }
                s::toreadonly => Val::other(Other::Memory(MemView { base: Val::bytes(m.bytes()), start: 0, len: m.len, step: 1, released: Default::default() })),
                s::cast => {
                    // only the byte formats
                    let f = match args.first() { Some(v) => vm.want_str(v, "memoryview: format argument")?.s.clone(), None => return vm.type_err("cast() missing required argument 'format' (pos 1)") };
                    if !matches!(f.as_str(), "B" | "b" | "c") { return vm.type_err("memoryview: this engine casts only to byte formats") }
                    Val::other(Other::Memory(m.clone()))
                }
                _ => return Ok(None),
            }))
        }
        Other::View(k, d) => Ok(Some(match n {
            s::isdisjoint => { let x = vm.to_set(me)?; return set_method(vm, me, &x, n, args, kw) }
            s::__reversed__ => { let (len, n) = { let t = d.d.borrow(); (t.e.len(), t.live) }; Val::iter(It::DictRev(d.clone(), len, *k, n)) }
            _ => return Ok(None),
        })),
        Other::Property { get, set, del, doc } => {
            let doc = || std::cell::RefCell::new(doc.borrow().clone());
            Ok(Some(match n {
                s::getter => Val::other(Other::Property { get: args[0].clone(), set: set.clone(), del: del.clone(), doc: doc() }),
                s::setter => Val::other(Other::Property { get: get.clone(), set: args[0].clone(), del: del.clone(), doc: doc() }),
                s::deleter => Val::other(Other::Property { get: get.clone(), set: set.clone(), del: args[0].clone(), doc: doc() }),
                s::__get__ => if args.first().is_none_or(Val::is_none) { me.clone() } else { let g = get.clone(); return vm.call1(&g, &args[0]).map(Some) },
                s::__set__ => { let g = set.clone(); if g.is_none() { return vm.err(s::AttributeError, "property has no setter") } vm.call(&g, args, NO_KW)?; Val::None }
                _ => return Ok(None),
            }))
        }
        Other::Static(f) | Other::ClassM(f) => {
            let f = f.clone();
            Ok(Some(match n {
                s::__call__ => return vm.call(&f, args, kw).map(Some),
                s::__get__ => { if matches!(o.o, Other::Static(_)) { f } else { let c = match args.get(1) { Some(Val::Class(c)) => c.clone(), _ => vm.class_of(&args[0]) }; return vm.bind_attr(f, &Val::Class(c.clone()), &c).map(Some) } }
                _ => return Ok(None),
            }))
        }
        Other::Regex(..) => re_method(vm, o, n, args, kw).map(Some),
        Other::Match(m) => match_method(vm, o, m, n, args),
        Other::StringIO(_) | Other::BytesIO(_) | Other::File(_) | Other::Stream(_) => crate::mods::io_method(vm, me, o, n, args, kw),
        Other::Lru { map, hits, misses, max, typed, .. } => Ok(Some(match n {
            s::cache_parameters => {
                let mut t = Table::default();
                for (k, v) in [("maxsize", max.map_or(Val::None, |m| Val::Int(m as i64))), ("typed", Val::bool(*typed))] { t.set_str(k, v) }
                Val::dict(t)
            }
            s::cache_clear => { let t = std::mem::take(&mut *map.d.borrow_mut()); drop(t); hits.set(0); misses.set(0); Val::None }
            s::cache_info => {
                let f = crate::mods::import_name(vm, "functools", "_CacheInfo")?;
                let a = [Val::Int(hits.get()), Val::Int(misses.get()), max.map_or(Val::None, |m| Val::Int(m as i64)), Val::Int(map.d.borrow().live as i64)];
                return vm.call(&f, &a, NO_KW).map(Some);
            }
            s::__call__ => return vm.call(me, args, kw).map(Some),
            s::__get__ => if args.first().is_none_or(Val::is_none) { me.clone() } else { Val::Bound(Rc::new(BoundObj { f: me.clone(), me: args[0].clone() })) },
            _ => return Ok(None),
        })),
        Other::Partial { .. } if n == s::__call__ => vm.call(me, args, kw).map(Some),
        Other::Hash { alg, data } => Ok(Some(match n {
            s::update => { vm.arity("update", args, 1, 1, kw, &[])?; let Some(b) = vm.bytes_of(&args[0]) else { return vm.type_err("Strings must be encoded before hashing") }; vm.room(b.len())?; data.borrow_mut().extend(b); Val::None }
            s::hexdigest | s::digest => { let d = data.borrow().clone(); vm.tick(d.len() as u64 / 4)?; let h = crate::mods::digest(alg, &d, args.first().and_then(|v| v.small())); if n == s::digest { Val::bytes(h) } else { Val::string(h.iter().map(|b| format!("{b:02x}")).collect()) } }
            s::copy => { vm.room(data.borrow().len())?; Val::other(Other::Hash { alg: alg.clone(), data: data.clone() }) }
            _ => return Ok(None),
        })),
        Other::Rng(r) => crate::mods::rng_method(vm, r, n, args),
        Other::ANext(g, _) => {
            let done = |vm: &mut Vm, r: Option<Val>| match r { Some(v) => Ok(Some(v)), None => { let v = std::mem::take(&mut vm.st.retval); Err(vm.stop_iteration(v)) } };
            match n {
                s::__await__ | s::__iter__ => Ok(Some(me.clone())),
                s::__next__ | s::send => { if g.is_none() { return Err(vm.stop_iteration(Val::None)) } let r = vm.await_step(me, args.first().cloned().unwrap_or(Val::None), None)?; done(vm, r) }
                s::throw => { let e = vm.make_exc(&args[0])?; let r = vm.await_step(me, Val::None, Some(e))?; done(vm, r) }
                s::close => Ok(Some(Val::None)),
                _ => Ok(None),
            }
        }
        Other::Alias { origin, .. } => match n {
            s::__mro_entries__ => Ok(Some(Val::tuple(vec![origin.clone()]))),
            s::__call__ => { let g = origin.clone(); vm.call(&g, args, kw).map(Some) }
            _ => Ok(None),
        },
        Other::Proxy(d) => { let d = d.clone(); vm.call_native_method(&d, n, args, kw).map(Some) }
        Other::Nd(_) => crate::nd::method(vm, me, n, args, kw),
        _ => Ok(None),
    }
}

/// The next line of a file-like object.
pub fn next_line(vm: &mut Vm, o: &Rc<OtherObj>) -> R<Option<Val>> {
    let r = crate::mods::io_method(vm, &Val::Other(o.clone()), o, s::readline, &[], NO_KW)?.unwrap_or(Val::None);
    Ok(if vm.truth(&r)? { Some(r) } else { None })
}

// ------------------------------------------------------------------------------------------ regex

pub fn re_compile(vm: &mut Vm, p: &Val, flags: i64) -> R<Rc<OtherObj>> {
    if let Val::Other(o) = p { if let Other::Regex(..) = &o.o { return Ok(o.clone()) } }
    let t = match p.base() { Val::Str(t) => t.clone(), Val::Bytes(b) => Rc::new(PStr::new(b.iter().map(|c| *c as char).collect())), _ => return vm.type_err("first argument must be string or compiled pattern") };
    vm.tick(100 + t.s.len() as u64 * 4)?;
    // the classes of a bytes pattern are ASCII
    let bytes = matches!(p.base(), Val::Bytes(_));
    let ascii = if bytes { 256 } else { 0 };
    match Regex::new(&t.s, flags as u32 | ascii) {
        Ok(mut r) => {
            if bytes { r.bytes = true; r.flags &= !(ascii & !(flags as u32)) }
            Ok(OtherObj::new(Other::Regex(Box::new(r), t)))
        }
        // a huge repeat and clashing flags are not pattern errors
        Err(e) if e.pos == usize::MAX && e.msg.contains("repetition number") => vm.err(s::OverflowError, e.msg),
        Err(e) if e.pos == usize::MAX && (e.msg.contains("flag")) => vm.value_err(e.msg),
        Err(e) if e.pos == usize::MAX => {
            let c = crate::mods::import_name(vm, "re", "error")?;
            let x = vm.call(&c, &[Val::string(e.msg)], NO_KW)?;
            Err(Box::new(Er::Exc(x)))
        }
        Err(e) => {
            let c = crate::mods::import_name(vm, "re", "error")?;
            let x = vm.call(&c, &[Val::string(format!("{} at position {}", e.msg, t.char_at_byte(e.pos.min(t.s.len()))))], NO_KW)?;
            if let Val::Inst(i) = &x { vm.set_own(i, s::msg, Val::string(e.msg)); vm.set_own(i, s::pattern, Val::Str(t.clone())); vm.set_own(i, s::pos, Val::Int(e.pos as i64)) }
            Err(Box::new(Er::Exc(x)))
        }
    }
}
pub fn re_exec(vm: &mut Vm, re: &Rc<OtherObj>, t: &Rc<PStr>, at: usize, end: usize, mode: Mode, adv: bool) -> R<Option<(Vec<usize>, usize)>> {
    let Other::Regex(r, _) = &re.o else { return Ok(None) };
    vm.tick(8)?;
    r.exec_adv(&t.s, at, end, mode, adv, &mut |n| vm.tick(n))
}
/// The text to search (bytes are read as Latin-1), checked against the kind of the pattern.
fn re_text(vm: &mut Vm, v: &Val, want_bytes: bool) -> R<Rc<PStr>> {
    let (t, bytes) = match v.base() {
        Val::Str(t) => (t.clone(), false),
        _ => match vm.bytes_of(v) { Some(b) => (Rc::new(PStr::new(b.iter().map(|c| *c as char).collect())), true), None => { let t = vm.type_name(v); return vm.type_err(format!("expected string or bytes-like object, got '{t}'")) } },
    };
    if bytes != want_bytes { return vm.type_err(if bytes { "cannot use a string pattern on a bytes-like object" } else { "cannot use a bytes pattern on a string-like object" }) }
    Ok(t)
}
/// `t` as the kind of value the pattern gives back.
pub fn re_value(t: &str, bytes: bool) -> Val { if bytes { Val::bytes(t.chars().map(|c| c as u8).collect()) } else { Val::str(t) } }
fn is_bytes_re(re: &OtherObj) -> bool { matches!(&re.o, Other::Regex(r, _) if r.bytes) }
fn cap<'a>(t: &'a PStr, c: &[usize], g: usize) -> Option<&'a str> { match (c.get(g * 2), c.get(g * 2 + 1)) { (Some(a), Some(b)) if *a != usize::MAX && *b != usize::MAX => Some(&t.s[*a..*b]), _ => None } }

/// A replacement template, split into literal text and group references.
enum Part { Lit(String), Group(usize) }
fn template(vm: &mut Vm, re: &Rc<OtherObj>, t: &str) -> R<Vec<Part>> {
    let Other::Regex(r, _) = &re.o else { return Ok(vec![]) };
    let mut out = vec![];
    let mut lit = String::new();
    let c: Vec<char> = t.chars().collect();
    let mut i = 0;
    let bad = |vm: &mut Vm, m: String| -> R<Vec<Part>> { let c = crate::mods::import_name(vm, "re", "error")?; let x = vm.call(&c, &[Val::string(m)], NO_KW)?; Err(Box::new(Er::Exc(x))) };
    while i < c.len() {
        if c[i] != '\\' || i + 1 >= c.len() { lit.push(c[i]); i += 1; continue }
        let k = c[i + 1];
        i += 2;
        let mut group = None;
        match k {
            'g' => {
                if c.get(i) != Some(&'<') { return bad(vm, format!("missing < at position {i}")) }
                let e = c[i..].iter().position(|x| *x == '>').map(|p| p + i);
                let Some(e) = e else { return bad(vm, format!("missing >, unterminated name at position {}", i + 1)) };
                let name: String = c[i + 1..e].iter().collect();
                let g = match name.parse::<usize>() { Ok(g) => g, Err(_) => match r.names.iter().find(|n| n.0 == name) { Some(n) => n.1, None => return vm.err(s::IndexError, format!("unknown group name '{name}'")) } };
                if g > r.groups { return bad(vm, format!("invalid group reference {g} at position {}", i + 1)) }
                group = Some(g);
                i = e + 1;
            }
            '0' => { let mut n = 0; let mut k = 0; while k < 2 && c.get(i).is_some_and(|x| x.is_digit(8)) { n = n * 8 + c[i].to_digit(8).unwrap_or(0); i += 1; k += 1 } lit.push(char::from_u32(n).unwrap_or(' ')) }
            '1'..='9' => { let mut g = k as usize - 48; if let Some(d) = c.get(i).and_then(|x| x.to_digit(10)) { g = g * 10 + d as usize; i += 1 } if g > r.groups { return bad(vm, format!("invalid group reference {g} at position {}", i - if g > 9 { 2 } else { 1 })) } group = Some(g) }
            'n' => lit.push('\n'), 't' => lit.push('\t'), 'r' => lit.push('\r'), 'a' => lit.push('\x07'), 'b' => lit.push('\x08'), 'f' => lit.push('\x0c'), 'v' => lit.push('\x0b'), '\\' => lit.push('\\'),
            k if k.is_ascii_alphabetic() => return bad(vm, format!("bad escape \\{k} at position {}", i - 2)),
            k => { lit.push('\\'); lit.push(k) }
        }
        if let Some(g) = group { if !lit.is_empty() { out.push(Part::Lit(std::mem::take(&mut lit))) } out.push(Part::Group(g)) }
    }
    if !lit.is_empty() { out.push(Part::Lit(lit)) }
    Ok(out)
}
fn expand(vm: &mut Vm, parts: &[Part], t: &PStr, caps: &[usize], o: &mut String) -> R<()> {
    let mut n = 0;
    for p in parts { vm.tick(1)?; n += match p { Part::Lit(l) => l.len(), Part::Group(g) => match (caps.get(g * 2), caps.get(g * 2 + 1)) { (Some(a), Some(b)) if *a != usize::MAX && *b != usize::MAX => b - a, _ => 0 } } }
    vm.room(n)?;
    for p in parts { match p { Part::Lit(l) => o.push_str(l), Part::Group(g) => if let (Some(a), Some(b)) = (caps.get(g * 2), caps.get(g * 2 + 1)) { if *a != usize::MAX && *b != usize::MAX { o.push_str(&t.s[*a..*b]) } } } }
    Ok(())
}

fn re_method(vm: &mut Vm, o: &Rc<OtherObj>, n: Sym, args: &[Val], kw: Kw) -> R<Val> {
    let Other::Regex(r, pat) = &o.o else { return Ok(Val::None) };
    let _ = pat;
    let ti = if matches!(n, s::sub | s::subn) { 1 } else { 0 };
    let Some(tv) = args.get(ti).or_else(|| kw_get(kw, s::string)) else { let m = vm.nm(n).to_string(); return vm.type_err(format!("{m}() missing required argument 'string' (pos {})", ti + 1)) };
    let is_bytes = r.bytes;
    let t = re_text(vm, tv, is_bytes)?;
    let text = |x: &str| re_value(x, is_bytes);
    let mut bound = |i: usize, k: Sym, d: usize| -> R<usize> { match args.get(i).or_else(|| kw_get(kw, k)) { Some(v) if ti == 0 && n != s::split => { let x = vm.index(v)?.max(0) as usize; Ok(t.offset(x)) } _ => Ok(d) } };
    let (start, end) = (bound(1, s::pos, 0)?, bound(2, s::endpos, t.s.len())?);
    match n {
        s::search | s::match_ | s::fullmatch => {
            let mode = match n { s::search => Mode::Search, s::match_ => Mode::Match, _ => Mode::Full };
            Ok(match re_exec(vm, o, &t, start, end, mode, false)? { Some((caps, last)) => Val::other(Other::Match(MatchObj { re: o.clone(), text: t, caps, last, pos: 0, end })), None => Val::None })
        }
        s::finditer => Ok(Val::iter(It::Finditer(o.clone(), t, start, false, end))),
        s::findall => {
            let (mut out, mut at, mut adv) = (vec![], start, false);
            while let Some((c, _)) = re_exec(vm, o, &t, at, end, Mode::Search, adv)? {
                if out.len() % 64 == 0 { vm.room((64 + r.groups) * 80)? }
                let e = |v: Option<&str>| text(v.unwrap_or(""));
                out.push(match r.groups { 0 => e(cap(&t, &c, 0)), 1 => e(cap(&t, &c, 1)), k => Val::tuple((1..=k).map(|g| e(cap(&t, &c, g))).collect()) });
                adv = c[0] == c[1];
                at = c[1];
                vm.tick(4)?;
            }
            Ok(Val::list(out))
        }
        s::split => {
            let max = match args.get(1).or_else(|| kw_get(kw, s::maxsplit)) { Some(v) => vm.index(v)?, None => 0 };
            let (mut out, mut from, mut at, mut adv) = (vec![], 0, 0, false);
            let mut k = 0;
            while max == 0 || k < max {
                let Some((c, _)) = re_exec(vm, o, &t, at, end, Mode::Search, adv)? else { break };
                if out.len() % 64 == 0 { vm.room((64 + r.groups) * 80)? }
                out.push(text(&t.s[from..c[0]]));
                for g in 1..=r.groups { out.push(cap(&t, &c, g).map_or(Val::None, &text)) }
                adv = c[0] == c[1];
                at = c[1];
                from = c[1];
                k += 1;
            }
            out.push(text(&t.s[from..]));
            Ok(Val::list(out))
        }
        _ => {
            let Some(repl) = args.first().or_else(|| kw_get(kw, s::repl)) else { return vm.type_err("sub() missing required argument 'repl' (pos 1)") };
            let max = match args.get(2).or_else(|| kw_get(kw, s::count)) { Some(v) => vm.index(v)?, None => 0 };
            let parts = match repl.base() { Val::Str(p) => Some(template(vm, o, &p.s.clone())?), Val::Bytes(p) => { let p: String = p.iter().map(|c| *c as char).collect(); Some(template(vm, o, &p)?) } _ => None };
            let (mut out, mut from, mut at, mut adv, mut k, mut paid) = (String::with_capacity(t.s.len()), 0, 0, false, 0, 0);
            while max == 0 || k < max {
                let Some((c, last)) = re_exec(vm, o, &t, at, end, Mode::Search, adv)? else { break };
                out.push_str(&t.s[from..c[0]]);
                adv = c[0] == c[1];
                at = c[1];
                from = c[1];
                match &parts {
                    Some(p) => expand(vm, p, &t, &c, &mut out)?,
                    None => { let m = Val::other(Other::Match(MatchObj { re: o.clone(), text: t.clone(), caps: c, last, pos: 0, end })); let v = vm.call1(repl, &m)?; match re_text(vm, &v, is_bytes) { Ok(x) => out.push_str(&x.s), Err(_) => { let ty = vm.type_name(&v); return vm.type_err(format!("expected str instance, {ty} found")) } } }
                }
                k += 1;
                vm.grown(out.len(), &mut paid)?;
            }
            out.push_str(&t.s[from..]);
            let v = if is_bytes { text(&out) } else { Val::string(out) };
            Ok(if n == s::subn { Val::tuple(vec![v, Val::Int(k)]) } else { v })
        }
    }
}

fn group_no(vm: &mut Vm, m: &MatchObj, g: &Val) -> R<usize> {
    let Other::Regex(r, _) = &m.re.o else { return Ok(0) };
    if let Some(t) = g.as_str() { if let Some(x) = r.names.iter().find(|x| x.0 == t.s) { return Ok(x.1) } return vm.err(s::IndexError, "no such group") }
    let k = match g.small() { Some(k) => k, None => vm.index(g)? };
    if k < 0 || k as usize > r.groups { return vm.err(s::IndexError, "no such group") }
    Ok(k as usize)
}
pub fn match_group(vm: &mut Vm, o: &Rc<OtherObj>, g: &Val) -> R<Val> { let Other::Match(m) = &o.o else { return Ok(Val::None) }; let g = group_no(vm, m, g)?; let b = is_bytes_re(&m.re); Ok(cap(&m.text, &m.caps, g).map_or(Val::None, |x| re_value(x, b))) }
fn match_method(vm: &mut Vm, o: &Rc<OtherObj>, m: &MatchObj, n: Sym, args: &[Val]) -> R<Option<Val>> {
    let Other::Regex(r, _) = &m.re.o else { return Ok(None) };
    let at = |b: usize| if b == usize::MAX { -1 } else { m.text.char_at_byte(b) as i64 };
    let text = |g: usize, d: &Val| cap(&m.text, &m.caps, g).map_or_else(|| d.clone(), |x| re_value(x, r.bytes));
    Ok(Some(match n {
        s::group => match args.len() { 0 => text(0, &Val::None), 1 => match_group(vm, o, &args[0])?, _ => { let mut v = vec![]; for a in args { v.push(match_group(vm, o, a)?) } Val::tuple(v) } },
        s::groups => { let d = args.first().cloned().unwrap_or(Val::None); Val::tuple((1..=r.groups).map(|g| text(g, &d)).collect()) }
        s::groupdict => { let d = args.first().cloned().unwrap_or(Val::None); let mut t = Table::default(); for (k, g) in &r.names { t.set_str(k, text(*g, &d)) } Val::dict(t) }
        s::start | s::end | s::span => {
            let g = match args.first() { Some(g) => group_no(vm, m, g)?, None => 0 };
            let (a, b) = (at(m.caps[g * 2]), at(m.caps[g * 2 + 1]));
            match n { s::start => Val::Int(a), s::end => Val::Int(b), _ => Val::tuple(vec![Val::Int(a), Val::Int(b)]) }
        }
        s::expand => { let t = re_text(vm, &args[0], r.bytes)?; let p = template(vm, &m.re, &t.s)?; let mut b = String::new(); expand(vm, &p, &m.text, &m.caps, &mut b)?; if r.bytes { re_value(&b, true) } else { Val::string(b) } }
        _ => return Ok(None),
    }))
}
