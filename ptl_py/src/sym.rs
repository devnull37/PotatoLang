//! Interned names. Well-known names have fixed ids (constants in [`s`]); a program's own names
//! get ids after them from an [`Interner`], which one VM (and its compiled units) share.
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

pub type Sym = u32;

macro_rules! text { ($id:ident) => { stringify!($id) }; ($id:ident $t:literal) => { $t }; }
macro_rules! syms {
    ($($id:ident $(= $t:literal)?),* $(,)?) => {
        #[allow(non_camel_case_types, clippy::enum_variant_names)]
        #[repr(u32)]
        enum Id { $($id),*, Count }
        /// The well-known names.
        #[allow(non_upper_case_globals)]
        pub mod s { $(pub const $id: u32 = super::Id::$id as u32;)* }
        static NAMES: &[&str] = &[$(text!($id $($t)?)),*];
        pub const STATIC_COUNT: u32 = Id::Count as u32;
    };
}

syms! {
    // keywords (first, so a range test finds them)
    kw_false = "False", kw_none = "None", kw_true = "True", kw_and = "and", kw_as = "as", kw_assert = "assert",
    kw_async = "async", kw_await = "await", kw_break = "break", kw_class = "class", kw_continue = "continue",
    kw_def = "def", kw_del = "del", kw_elif = "elif", kw_else = "else", kw_except = "except", kw_finally = "finally",
    kw_for = "for", kw_from = "from", kw_global = "global", kw_if = "if", kw_import = "import", kw_in = "in",
    kw_is = "is", kw_lambda = "lambda", kw_nonlocal = "nonlocal", kw_not = "not", kw_or = "or", kw_pass = "pass",
    kw_raise = "raise", kw_return = "return", kw_try = "try", kw_while = "while", kw_with = "with", kw_yield = "yield",
    // soft keywords and odd names
    match_ = "match", case, type_ = "type", underscore = "_", self_ = "self", super_ = "super", cls, dot0 = ".0", star = "*",
    lambda_name = "<lambda>", module_name = "<module>", listcomp = "<listcomp>", genexpr = "<genexpr>",
    // dunders
    __init__, __new__, __call__, __repr__, __str__, __len__, __iter__, __next__, __getitem__, __setitem__, __delitem__,
    __contains__, __eq__, __ne__, __lt__, __le__, __gt__, __ge__, __hash__, __bool__, __int__, __float__, __index__,
    __add__, __sub__, __mul__, __truediv__, __floordiv__, __mod__, __pow__, __matmul__, __and__, __or__, __xor__,
    __lshift__, __rshift__, __radd__, __rsub__, __rmul__, __rtruediv__, __rfloordiv__, __rmod__, __rpow__, __rmatmul__,
    __rand__, __ror__, __rxor__, __rlshift__, __rrshift__, __iadd__, __isub__, __imul__, __itruediv__, __ifloordiv__,
    __imod__, __ipow__, __imatmul__, __iand__, __ior__, __ixor__, __ilshift__, __irshift__, __neg__, __pos__, __invert__,
    __abs__, __round__, __floor__, __ceil__, __trunc__, __divmod__, __rdivmod__, __enter__, __exit__, __aenter__, __aexit__,
    __aiter__, __anext__, __await__, __getattr__, __getattribute__, __setattr__, __delattr__, __get__, __set__, __delete__,
    __set_name__, __class__, __dict__, __name__, __qualname__, __module__, __doc__, __bases__, __base__, __mro__, __slots__,
    __annotations__, __file__, __format__, __missing__, __reversed__, __init_subclass__, __class_getitem__,
    __mro_entries__, __subclasses__, __instancecheck__, __subclasscheck__, __subclasshook__, __copy__, __deepcopy__, __wrapped__, __defaults__,
    __kwdefaults__, __code__, __closure__, __globals__, __func__, __self__, __cause__, __context__, __suppress_context__,
    __traceback__, __notes__, __match_args__, __main__, __all__, __import__, __builtins__, __length_hint__, __sizeof__,
    __bytes__, __complex__, __dir__, __del__, __post_init__, __abstractmethods__, __orig_bases__, __prepare__, __reduce__, __reduce_ex__,
    __fspath__, __concat__, __version__, __path__, __spec__, __loader__, __package__, __debug__, __type_params__,
    __array__, __origin__, __args__, __parameters__, __getstate__, __setstate__, __weakref__, __objclass__,
    // builtins and types
    abs, aiter, all, anext, any, ascii, bin, bool_ = "bool", breakpoint, bytearray, bytes, callable, chr, classmethod,
    compile, complex, copyright, credits, delattr, dict, dir, divmod, enumerate, eval, exec, exit, filter, float, format,
    frozenset, getattr, globals, hasattr, hash, help, hex, id, input, int, isinstance, issubclass, iter, len, license,
    list, locals, map, max, memoryview, min, next, object, oct, open, ord, pow, print, property, quit, range, repr,
    reversed, round, set, setattr, slice, sorted, staticmethod, str_ = "str", sum, tuple, vars, zip,
    NotImplemented, Ellipsis, function, method, module, generator, coroutine, async_generator, NoneType,
    builtin_function_or_method, method_descriptor, cell, ellipsis, mappingproxy, dict_keys, dict_values, dict_items,
    list_iterator, UnionType, GenericAlias, traceback,
    // exceptions
    BaseException, Exception, ArithmeticError, AssertionError, AttributeError, BufferError, EOFError, FileExistsError,
    FileNotFoundError, FloatingPointError, GeneratorExit, IOError, ImportError, IndentationError, IndexError,
    InterruptedError, IsADirectoryError, KeyError, KeyboardInterrupt, LookupError, MemoryError, ModuleNotFoundError,
    NameError, NotADirectoryError, NotImplementedError, OSError, EnvironmentError, OverflowError, PermissionError,
    ConnectionError, BrokenPipeError, ConnectionRefusedError, ConnectionResetError, ConnectionAbortedError, BlockingIOError,
    ChildProcessError, ProcessLookupError, RecursionError, ReferenceError, RuntimeError, StopAsyncIteration, StopIteration,
    SyntaxError, SystemError, SystemExit, TabError, TimeoutError, TypeError, UnboundLocalError, UnicodeDecodeError,
    UnicodeEncodeError, UnicodeError, UnicodeTranslateError, ValueError, ZeroDivisionError, Warning, UserWarning,
    DeprecationWarning, PendingDeprecationWarning, RuntimeWarning, SyntaxWarning, FutureWarning, ImportWarning,
    UnicodeWarning, BytesWarning, ResourceWarning, EncodingWarning, ExceptionGroup, BaseExceptionGroup, JSONDecodeError,
    // methods and attributes
    append, extend, insert, remove, pop, clear, index, count, sort, reverse, copy, keys, values, items, get, setdefault,
    update, popitem, fromkeys, add, discard, union, intersection, difference, symmetric_difference, intersection_update,
    difference_update, symmetric_difference_update, issubset, issuperset, isdisjoint,
    upper, lower, strip, lstrip, rstrip, split, rsplit, splitlines, join, replace, find, rfind, rindex, startswith,
    endswith, isdigit, isalpha, isalnum, isspace, isupper, islower, istitle, isdecimal, isnumeric, isidentifier,
    isprintable, isascii, title, capitalize, swapcase, casefold, center, ljust, rjust, zfill, encode, decode, partition,
    rpartition, expandtabs, translate, maketrans, removeprefix, removesuffix, format_map, fromhex,
    bit_length, bit_count, to_bytes, from_bytes, as_integer_ratio, is_integer, conjugate, real, imag, numerator, denominator,
    start, stop, step, indices, send, throw, close, gi_frame, gi_running, cr_frame, gi_suspended, gi_code, cr_running, cr_suspended, cr_code, ag_running, args, with_traceback, add_note, value, code_ = "code", errno,
    strerror, filename, filename2, tobytes, toreadonly, cast, readonly, strides, contiguous, c_contiguous, f_contiguous, suboffsets, name, path, obj, msg, doc, pos, lineno, colno, fget, fset, fdel, getter, setter, deleter, mro,
    key, default, reverse_ = "reverse_", sep, end, file, flush, initial, strict, base, encoding, errors, reason, buffer, maxsplit, keepends, mode,
    newline, chars, old, new, byteorder, signed, length, tabsize, buffering, closefd,
    // collections / functools / itertools / misc natives
    defaultdict, Counter, OrderedDict, deque, namedtuple, ChainMap, UserDict, most_common, elements, subtract, total,
    move_to_end, last, appendleft, popleft, extendleft, rotate, maxlen, default_factory, _asdict, _replace, _fields, _make,
    lru_cache, cache, cache_info, cache_clear, cache_parameters, maxdigits, hash_name, password, salt, iterations, dklen, partial, reduce, wraps, func, keywords, maxsize, typed,
    read, write, readline, readlines, writelines, seek, tell, truncate, getvalue, closed, readable, writable, seekable,
    search, match_m = "match_m", fullmatch, findall, finditer, sub, subn, group, groups, groupdict, span, string, pattern, flags, repl,
    lastindex, lastgroup, re_ = "re", regs, groupindex, expand, endpos,
    hexdigest, digest, digest_size, block_size,
    dumps, loads, dump, load, indent, sort_keys, ensure_ascii, separators, cls_ = "cls_", object_hook, parse_float, parse_int,
    allow_nan, default_ = "default_", skipkeys, object_pairs_hook,
    tools, tool_call, result, __file, json, math, time, os, sys, random, collections, functools, itertools, operator, io,
    T, dtype, shape, ndim, size, axis, keepdims, tolist, astype, reshape, mean, std, var, dot, flatten, ravel, transpose,
    argmax, argmin, cumsum, cumprod, prod, fill, item, itemsize, nbytes, flat, nonzero, argsort, clip, squeeze, take, repeat,
    order, out, where_ = "where", ddof, endpoint, num, stdout, stderr, stdin, argv, modules, version, version_info, maxsize_ = "maxsize_",
    isatty, fileno, getbuffer, read1, readinto, asend, aclose, athrow, seed, getstate, setstate,
    message, exceptions, __flags__, __isabstractmethod__, cell_contents, mapping, __constraints__, __bound__, __type_alias__, __type_param__, __classcell__, derive, subgroup,
    co_name, co_varnames, co_argcount, co_flags, co_consts, co_filename, co_firstlineno, co_kwonlyargcount, co_posonlyargcount, tb_lineno, tb_next, tb_frame, f_code, f_lineno, f_locals, f_globals, f_back,
    source, ndigits, number, exp, mod_ = "mod", iterable, initial_value, initial_bytes, offset, text, co_qualname, co_nlocals,
    rel_tol, abs_tol, steps, lo, hi, times, fillvalue, r, n, memo, validate, opener, fp, check_circular, parse_constant, getrandbits,
    acquire, release, wait, notify, unlink, exists, stat, tm_year,
    a, b, x, data, selectors, delete, bytes_per_sep, s,
}

fn table() -> &'static crate::val::FastMap<&'static str, u32> {
    static T: OnceLock<crate::val::FastMap<&'static str, u32>> = OnceLock::new();
    T.get_or_init(|| {
        let mut m = crate::val::FastMap::with_capacity_and_hasher(NAMES.len(), Default::default());
        for (i, n) in NAMES.iter().enumerate() {
            m.entry(*n).or_insert(i as u32);
        }
        m
    })
}

/// The fixed id of a well-known name.
pub fn known(name: &str) -> Option<Sym> {
    table().get(name).copied()
}

/// Names of one VM: the fixed names plus the program's own.
#[derive(Clone, Default, Debug)]
pub struct Interner {
    map: HashMap<Arc<str>, u32>,
    names: Vec<Arc<str>>,
}

impl Interner {
    pub fn sym(&mut self, name: &str) -> Sym {
        if let Some(i) = known(name) {
            return i;
        }
        if let Some(i) = self.map.get(name) {
            return *i;
        }
        let id = STATIC_COUNT + self.names.len() as u32;
        let a: Arc<str> = name.into();
        self.names.push(a.clone());
        self.map.insert(a, id);
        id
    }
    /// The id of a name when some code already uses it.
    pub fn lookup(&self, name: &str) -> Option<Sym> {
        known(name).or_else(|| self.map.get(name).copied())
    }
    pub fn name(&self, s: Sym) -> &str {
        if s < STATIC_COUNT {
            NAMES[s as usize]
        } else {
            self.names.get((s - STATIC_COUNT) as usize).map_or("?", |n| n)
        }
    }
    pub fn own_names(&self) -> &[Arc<str>] {
        &self.names
    }
}

pub fn is_keyword(s: Sym) -> bool {
    s <= s::kw_yield
}

pub fn static_name(s: Sym) -> &'static str { NAMES.get(s as usize).copied().unwrap_or("?") }
