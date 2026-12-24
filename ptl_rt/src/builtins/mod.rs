//! R2 builtin library. Tiers call `Runtime::call` / `method`, supply a `Host`, and
//! implement `Caller` for user functions. Mutation takes an explicit mutable receiver.
//! `exit` returns `CallResult::Exit`; it never exits the embedding process.
use crate::{Dict, Fault, List, Range, RtResult, Set, Str, Value};
use crate::{
    fmt,
    num::{self, Number, NumericFault},
};
use std::cmp::Ordering;
use std::collections::HashMap;
pub mod host;
pub mod json;
mod batteries;
pub use batteries::http_get;
mod batteries_b2;
mod batteries_time;
mod plot;
mod pystd;
pub use batteries::set_program_args;
mod math;
pub mod rng;
mod strings;
mod unicode;
/// Tensor builtin signatures and F9 shape rules (M3).
pub mod tensors;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purity {
    Pure,
    Mutates,
    Effect,
}
#[derive(Debug)]
pub struct BuiltinSpec {
    pub name: &'static str,
    pub form: &'static str,
    pub receiver: &'static str,
    pub signature: &'static str,
    pub overloads: &'static [&'static str],
    pub purity: Purity,
    pub doc: &'static str,
    pub min_args: usize,
    pub max_args: usize,
    pub keywords: &'static [&'static str],
    pub owner: &'static str,
}
include!("registry.rs");
/// The spec of `receiver.name` (`""` receiver for functions): the first registry entry, found
/// with one hash lookup (calls and method calls look it up every time).
pub fn lookup(receiver: &str, name: &str) -> Option<&'static BuiltinSpec> {
    static INDEX: std::sync::OnceLock<HashMap<(&'static str, &'static str), &'static BuiltinSpec, BuildFnv>> = std::sync::OnceLock::new();
    let index = INDEX.get_or_init(|| crate::sandbox::outside(|| {
        let mut m = HashMap::with_capacity_and_hasher(BUILTINS.len(), BuildFnv);
        for s in BUILTINS {
            m.entry((s.receiver, s.name)).or_insert(s);
        }
        m
    }));
    // Call sites ask for the same few specs over and over: a small cache keyed by the name's
    // address, verified by content (so a reused address can never return a wrong spec).
    thread_local! {
        static RECENT: [std::cell::Cell<Option<&'static BuiltinSpec>>; 64] = const { [const { std::cell::Cell::new(None) }; 64] };
    }
    let slot = ((name.as_ptr() as usize >> 3) ^ receiver.len().wrapping_mul(7) ^ name.len()) & 63;
    let hit = RECENT.with(|r| r[slot].get()).filter(|s| s.name == name && s.receiver == receiver);
    if hit.is_some() {
        return hit;
    }
    let found = index.get(&(receiver, name)).copied();
    if let Some(s) = found {
        RECENT.with(|r| r[slot].set(Some(s)));
    }
    found
}

/// Shares one string value among equal short strings of one parse (CSV fields, JSON values):
/// categorical columns repeat a few values thousands of times. Strings are immutable, so
/// sharing is invisible to programs; it saves the allocations and reuses the cached hash.
pub(crate) struct Interner<'a> {
    /// The first few distinct texts, checked before any hashing: categorical columns (a
    /// region, a status) have only a handful of values.
    recent: Vec<(&'a str, Value)>,
    map: HashMap<&'a str, Value, BuildFnv>,
    hits: usize,
    misses: usize,
}
impl<'a> Interner<'a> {
    const MAX_LEN: usize = 24;
    const MAX_ENTRIES: usize = 1024;
    pub(crate) fn new() -> Self {
        Interner { recent: Vec::new(), map: HashMap::with_hasher(BuildFnv), hits: 0, misses: 0 }
    }
    const RECENT: usize = 8;
    pub(crate) fn get(&mut self, s: &'a str) -> Value {
        // Inline SSO-7 strings allocate nothing and compare in one instruction: skip interning.
        if s.len() <= 7 {
            return Value::Str(Str::new(s));
        }
        // Mostly-unique text (ids, prices) stops the interning: it only costs there.
        if s.len() > Self::MAX_LEN || (self.misses > 64 && self.misses > 4 * self.hits) {
            return Value::str(s);
        }
        if let Some((_, v)) = self.recent.iter().find(|(k, _)| k.len() == s.len() && *k == s) {
            self.hits += 1;
            return v.clone();
        }
        if self.recent.len() < Self::RECENT {
            self.misses += 1;
            let v = Value::str(s);
            self.recent.push((s, v.clone()));
            return v;
        }
        if let Some(v) = self.map.get(s) {
            self.hits += 1;
            return v.clone();
        }
        self.misses += 1;
        let v = Value::str(s);
        if self.map.len() < Self::MAX_ENTRIES {
            self.map.insert(s, v.clone());
        }
        v
    }
}

/// FNV-1a for short, trusted keys such as builtin names (much faster than SipHash there).
#[derive(Default, Clone, Copy)]
pub struct BuildFnv;
pub struct Fnv(u64);
impl std::hash::BuildHasher for BuildFnv {
    type Hasher = Fnv;
    fn build_hasher(&self) -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}
impl std::hash::Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ *b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
}
/// Resolve a builtin function/type to its stable index in this registry.
pub fn function(name: &str) -> Option<Value> {
    let (id, s) = BUILTINS
        .iter()
        .enumerate()
        .find(|(_, s)| s.receiver.is_empty() && s.name == name && s.form == "function")?;
    Some(Value::Func(crate::Func::new(
        crate::FuncKind::Builtin(id as u32),
        s.name,
        vec![],
    )))
}
/// Module constants are values, rather than callable functions.
pub fn constant(name: &str) -> Option<Value> {
    match name {
        "f32" | "f64" | "i32" | "i64" => Some(Value::str(name)),
        "math.pi" => Some(Value::Float(std::f64::consts::PI)),
        "math.inf" | "inf" => Some(Value::Float(f64::INFINITY)),
        _ => batteries::constant(name),
    }
}
pub type Keywords = [(String, Value)];
/// Lower-case hex SHA-256 (the `hashlib.sha256` implementation).
pub fn sha256_hex(bytes: &[u8]) -> String {
    batteries_b2::sha256_hex(bytes)
}
/// Reentrant access to the owning runtime while the tier evaluates a callback.
/// This keeps nested I/O and RNG calls on the same host and Philox stream.
pub trait BuiltinContext {
    fn call(&mut self, name: &str, args: &[Value], kwargs: &Keywords) -> RtResult<CallResult>;
    fn call_with(
        &mut self,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
        caller: &mut dyn Caller,
    ) -> RtResult<CallResult>;
    fn method_with(
        &mut self,
        receiver: &mut Value,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
        caller: &mut dyn Caller,
    ) -> RtResult<Value>;
    fn call_mut(
        &mut self,
        name: &str,
        receiver: &mut Value,
        args: &[Value],
        kwargs: &Keywords,
    ) -> RtResult<CallResult>;
}
pub trait Caller {
    fn call(&mut self, _function: &Value, _args: &[Value]) -> RtResult<Value> {
        Err(Fault::wrong_type(
            "user function requires the tier's Caller",
        ))
    }
    fn call_in(
        &mut self,
        _runtime: &mut dyn BuiltinContext,
        function: &Value,
        args: &[Value],
    ) -> RtResult<Value> {
        self.call(function, args)
    }
    /// W-THREAD: the tier's global slots, so a new thread starts with a copy of them.
    fn globals(&mut self) -> Option<crate::thread::Globals> {
        None
    }
}
impl<F: FnMut(&Value, &[Value]) -> RtResult<Value>> Caller for F {
    fn call(&mut self, f: &Value, a: &[Value]) -> RtResult<Value> {
        self(f, a)
    }
}
struct NoCaller;
impl Caller for NoCaller {
    fn call_in(
        &mut self,
        runtime: &mut dyn BuiltinContext,
        function: &Value,
        args: &[Value],
    ) -> RtResult<Value> {
        if let Value::Func(f) = function {
            if let crate::FuncKind::Builtin(id) = f.kind() {
                if let Some(spec) = BUILTINS
                    .get(id as usize)
                    .filter(|s| s.form == "function" && s.name == f.name().as_str())
                {
                    let _ = spec;
                    return crate::autograd::call_function(runtime, function, args, &[], self);
                }
            }
        }
        self.call(function, args)
    }
}
#[derive(Debug, PartialEq)]
pub enum CallResult {
    Value(Value),
    Exit(i32),
}
pub struct Runtime<H: host::Host = host::SystemHost> {
    pub host: H,
    pub rng: rng::Philox,
}
impl<H: host::Host + Default> Default for Runtime<H> {
    fn default() -> Self {
        Self::new(H::default(), 0)
    }
}
impl<H: host::Host> Runtime<H> {
    pub fn new(host: H, seed: u64) -> Self {
        Self {
            host,
            rng: rng::Philox::new(seed),
        }
    }
    pub fn call(&mut self, name: &str, args: &[Value], kwargs: &Keywords) -> RtResult<CallResult> {
        self.call_with(name, args, kwargs, &mut NoCaller)
    }
    pub fn call_with(
        &mut self,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
        caller: &mut dyn Caller,
    ) -> RtResult<CallResult> {
        if let Some(r) = fast_builtin(name, args, kwargs) {
            // O(1) non-allocating pure scalar builtins need no capability and allocate nothing;
            // budgets are still enforced on every fuel grant and allocator limit trip.
            // `str(big)` can allocate, so poll when `str` is called on a non-small value.
            let may_alloc = name == "str"
                && !matches!(
                    args.first(),
                    Some(Value::None | Value::Int(_) | Value::Float(_) | Value::Bool(_))
                        | Some(Value::Str(_))
                );
            if may_alloc && crate::sandbox::active() {
                crate::sandbox::poll()?;
            }
            return r.map(CallResult::Value);
        }
        if crate::sandbox::active() {
            // Deny-by-default gate, then a budget check after the builtin did its work.
            crate::sandbox::check_builtin(name, args)?;
            let r = self.call_unchecked(name, args, kwargs, caller);
            crate::sandbox::poll()?;
            return r;
        }
        self.call_unchecked(name, args, kwargs, caller)
    }
    fn call_unchecked(
        &mut self,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
        caller: &mut dyn Caller,
    ) -> RtResult<CallResult> {
        if name == "tool_call" {
            let Some(Value::Str(tool)) = args.first() else {
                return Err(Fault::wrong_type("tool_call needs the tool name (a str) first"));
            };
            let tool = tool.as_str().to_string();
            return self.host.tool_call(&tool, &args[1..], kwargs).map(CallResult::Value);
        }
        if crate::thread::handles(name) {
            let host = &mut self.host;
            return crate::thread::call(name, args, caller, &mut |t| host.write(t)).map(CallResult::Value);
        }
        if crate::ffi::handles(name) {
            if !kwargs.is_empty() { return Err(Fault::new("P912", "FFI helpers take positional arguments")); }
            return crate::ffi::call(name, args).map(CallResult::Value);
        }
        if name == "assert_close" { return crate::testing::assert_close(args, kwargs).map(CallResult::Value); }
        if crate::model::handles(name) {
            return crate::model::call(self, name, args, kwargs).map(CallResult::Value);
        }
        if crate::training::handles(name) {
            return crate::training::call(self, name, args, kwargs).map(CallResult::Value);
        }
        if matches!(name, "grad" | "value_and_grad" | "assert_grad_close") {
            return crate::autograd::call_builtin(self, name, args, kwargs, caller).map(CallResult::Value);
        }
        // A reduction's float stays on the tape as a scalar tensor carrier.
        // The corresponding scalar math spellings must retain its graph too.
        if matches!(name, "math.exp" | "math.log" | "math.sqrt")
            && args.first().is_some_and(|v| matches!(v, Value::Tensor(t) if t.is_scalar_carrier()))
            && kwargs.is_empty() && args.len() == 1 {
            let op = name.strip_prefix("math.").unwrap();
            let value = tensors::call(self, op, args, kwargs)?;
            if let Value::Tensor(t) = value {
                return t.scalar_value().map(CallResult::Value);
            }
            return Ok(CallResult::Value(value));
        }
        if tensors::handles(name, args, kwargs) {
            return tensors::call(self, name, args, kwargs).map(CallResult::Value);
        }
        if matches!(name, "sum" | "min" | "max") && kwargs.iter().any(|(k,_)| matches!(k.as_str(),"x"|"axis"|"keepdims")) {
            return Err(Fault::wrong_type("axis/keepdims/x keywords require the tensor overload"));
        }
        if batteries_b2::handles(name) {
            let a = Args::new("", name, args, kwargs).map_err(batteries_b2::r218)?;
            return batteries_b2::call(self, name, &a).map(CallResult::Value).map_err(batteries_b2::r218);
        }
        if batteries::handles(name) {
            let a = Args::new("", name, args, kwargs)?;
            return batteries::call(self, name, &a).map(CallResult::Value);
        }
        if pystd::handles(name) {
            let a = Args::new("", name, args, kwargs)?;
            return pystd::call(self, name, &a, caller).map(CallResult::Value);
        }
        let a = Args::new("", name, args, kwargs)?;
        let v = match name {
            "print" => {
                let sep = a.text_kw("sep", " ")?;
                let end = a.text_kw("end", "\n")?;
                self.host
                    .write(&(args.iter().map(fmt::str).collect::<Vec<_>>().join(sep) + end))?;
                Value::None
            }
            "input" => {
                self.host
                    .write(&a.opt(0, "prompt").map(fmt::str).unwrap_or_default())?;
                let s = self
                    .host
                    .read_line()?
                    .ok_or_else(|| Fault::new("R210", "input ran out"))?;
                Value::str(s.strip_suffix('\n').unwrap_or(&s))
            }
            "len" => Value::Int(size_int(a.req(0, "x")?.len()?)?),
            "range" => {
                let (s, e, step) = match args.len() {
                    1 => (0, integer(&args[0])?, 1),
                    2 => (integer(&args[0])?, integer(&args[1])?, 1),
                    _ => (
                        integer(a.req(0, "start")?)?,
                        integer(a.req(1, "stop")?)?,
                        integer(a.req(2, "step")?)?,
                    ),
                };
                if step == 0 {
                    return Err(Fault::new("R213", "range step must not be zero"));
                }
                Value::Range(Range::new(s, e, step)?)
            }
            "enumerate" => {
                let start = a.int_opt(1, "start", 0)?;
                let mut out = Vec::new();
                for (i, v) in a.req(0, "iterable")?.iter()?.enumerate() {
                    let n = (start as i128 + i as i128)
                        .try_into()
                        .map_err(|_| Fault::out_of_range("enumerate index overflow"))?;
                    out.push(Value::tuple(vec![Value::Int(n), v]));
                }
                Value::list(out)
            }
            "zip" | "map" => {
                let offset = usize::from(name == "map");
                let mut iters = args[offset..]
                    .iter()
                    .map(Value::iter)
                    .collect::<RtResult<Vec<_>>>()?;
                let mut out = Vec::new();
                if !iters.is_empty() {
                    loop {
                        let row = iters.iter_mut().map(Iterator::next).collect::<Vec<_>>();
                        if row.iter().any(Option::is_none) {
                            if name == "zip"
                                && a.bool_kw("strict", false)?
                                && row.iter().any(Option::is_some)
                            {
                                return Err(Fault::wrong_type(
                                    "zip arguments have different lengths",
                                ));
                            }
                            break;
                        }
                        let row = row.into_iter().map(Option::unwrap).collect::<Vec<_>>();
                        out.push(if name == "map" {
                            caller.call_in(self, &args[0], &row)?
                        } else {
                            Value::tuple(row)
                        });
                    }
                }
                Value::list(out)
            }
            "sorted" => {
                let src = a.req(0, "xs")?;
                let reverse = a.bool_kw("reverse", false)?;
                let has_key = a.kw("key").is_some_and(|x| !x.is_none());
                if !has_key {
                    if let Value::List(l) = src {
                        return Ok(CallResult::Value(Value::List(l.clone_sorted(reverse)?)));
                    }
                }
                let mut l = match src {
                    Value::List(l) => l.clone(),
                    _ => List::from_vec(items(src)?),
                };
                sort(self, &mut l, &a, caller)?;
                Value::List(l)
            }
            "reversed" => {
                let x = a.req(0, "x")?;
                if !matches!(
                    x,
                    Value::List(_) | Value::Tuple(_) | Value::Str(_) | Value::Range(_)
                ) {
                    return Err(Fault::wrong_type("reversed requires a sequence"));
                }
                let mut out = items(x)?;
                out.reverse();
                Value::list(out)
            }
            "sum" => sum(a.req(0, "xs")?, a.opt(1, "start").unwrap_or(&Value::Int(0)))?,
            "min" | "max" => {
                if args.is_empty() {
                    return Err(Fault::wrong_type(
                        "min/max require at least one positional argument",
                    ));
                }
                let xs = if args.len() == 1 {
                    items(&args[0])?
                } else {
                    if a.kw("default").is_some() {
                        return Err(Fault::wrong_type("default is only valid for one iterable"));
                    }
                    args.to_vec()
                };
                let mut best: Option<(Value, Value)> = None;
                for x in xs {
                    let k = key(self, &x, a.kw("key"), caller)?;
                    if let Some((_, old)) = &best {
                        let c = k.py_cmp(old)?;
                        if (name == "min" && c == Ordering::Less)
                            || (name == "max" && c == Ordering::Greater)
                        {
                            best = Some((x, k));
                        }
                    } else {
                        best = Some((x, k));
                    }
                }
                best.map(|p| p.0)
                    .or_else(|| a.kw("default").cloned())
                    .ok_or_else(|| Fault::empty(format!("{name}() arg is an empty sequence")))?
            }
            "abs" => numeric(number(a.req(0, "x")?)?.abs(), name)?,
            "round" => {
                let x = number(a.req(0, "number")?)?;
                match a.opt(1, "ndigits") {
                    None | Some(Value::None) => numeric(num::round(x), name)?,
                    Some(v) => {
                        let n = integer(v)?.clamp(i32::MIN as i64, i32::MAX as i64) as i32;
                        numeric(num::round_digits(x, n), name)?
                    }
                }
            }
            "divmod" => {
                let (x, y) = number(a.req(0, "a")?)?
                    .divmod(number(a.req(1, "b")?)?)
                    .map_err(|e| e.into_fault(name, true))?;
                Value::tuple(vec![x.into_value(), y.into_value()])
            }
            "pow" => {
                let x = a.req(0, "base")?;
                let y = a.req(1, "exp")?;
                if let Some(m) = a.opt(2, "mod").filter(|x| !x.is_none()) {
                    Value::Int(modpow(integer(x)?, integer(y)?, integer(m)?)?)
                } else {
                    numeric(number(x)?.pow(number(y)?), name)?
                }
            }
            // NumPy: int()/float() of a one-element tensor (`float(np.dot(a, b))`).
            "int" | "float" if matches!(a.opt(0, "x"), Some(Value::Tensor(t)) if t.raw().numel() == 1 && !t.raw().is_tracked()) => {
                let Some(Value::Tensor(t)) = a.opt(0, "x") else { unreachable!() };
                let n = number(&t.scalar_value()?)?;
                match name {
                    "int" => Value::Int(match n {
                        Number::Int(i) => i,
                        Number::Float(f) if f.is_finite() && f.abs() < 9.2e18 => f.trunc() as i64,
                        Number::Float(_) => return Err(Fault::out_of_range("cannot convert this float to int")),
                    }),
                    _ => Value::Float(n.as_float()),
                }
            }
            "int" => Value::Int(convert_int(a.opt(0, "x"), a.opt(1, "base"))?),
            "float" => {
                let x = match a.opt(0, "x") {
                    None => 0.0,
                    Some(Value::Str(s)) => parse_float(s.as_str())?,
                    Some(x) => number(x)?.as_float(),
                };
                Value::Float(x)
            }
            "bool" => Value::Bool(a.opt(0, "x").map(truth).transpose()?.unwrap_or(false)),
            "str" => Value::str(&a.opt(0, "x").map(fmt::str).unwrap_or_default()),
            "repr" => Value::str(&fmt::repr(a.req(0, "x")?)),
            "list" => match a.opt(0, "x") {
                None => Value::List(List::new()),
                Some(Value::List(l)) => Value::List(l.clone()),
                Some(Value::Range(r)) => {
                    let n = r.len();
                    crate::sandbox::reserve(n.saturating_mul(std::mem::size_of::<i64>()))?;
                    let mut out = Vec::with_capacity(n);
                    let mut cur = r.start();
                    let step = r.step();
                    for i in 0..n {
                        out.push(cur);
                        if i + 1 < n {
                            cur += step;
                        }
                    }
                    Value::List(List::from_ints(out))
                }
                Some(x) => Value::List(List::from_vec(items(x)?)),
            },
            "tuple" => Value::tuple(a.opt(0, "x").map(items).transpose()?.unwrap_or_default()),
            "set" => Value::Set(match a.opt(0, "x") {
                Some(Value::Set(s)) => s.py_copy(),
                Some(Value::Dict(d)) => Set::from_dict_keys(d),
                x => Set::from_values(x.map(items).transpose()?.unwrap_or_default())?,
            }),
            "dict" => {
                let mut d = args.first().map(make_dict).transpose()?.unwrap_or_default();
                for (k, v) in kwargs {
                    d.insert(Value::str(k), v.clone())?;
                }
                Value::Dict(d)
            }
            "ord" => {
                let s = text(a.req(0, "x")?)?;
                let mut cs = s.chars();
                let c = cs
                    .next()
                    .filter(|_| cs.next().is_none())
                    .ok_or_else(|| Fault::wrong_type("ord() needs one Unicode scalar"))?;
                Value::Int(c as i64)
            }
            "chr" => {
                let i = integer(a.req(0, "x")?)?;
                let c = u32::try_from(i)
                    .ok()
                    .and_then(char::from_u32)
                    .ok_or_else(|| {
                        Fault::out_of_range("chr() argument must be a Unicode scalar")
                    })?;
                Value::Str(Str::from_char(c))
            }
            "any" | "all" => {
                let mut result = name == "all";
                for x in a.req(0, "x")?.iter()? {
                    let b = x.as_bool()?;
                    if b == (name == "any") {
                        result = b;
                        break;
                    }
                }
                Value::Bool(result)
            }
            "filter" => {
                let f = a.req(0, "f")?;
                let mut out = Vec::new();
                for x in a.req(1, "xs")?.iter()? {
                    let b = if f.is_none() {
                        truth(&x)?
                    } else {
                        caller
                            .call_in(self, f, std::slice::from_ref(&x))?
                            .as_bool()?
                    };
                    if b {
                        out.push(x);
                    }
                }
                Value::list(out)
            }
            "isinstance" => Value::Bool(instance(a.req(0, "x")?, a.req(1, "type")?)?),
            "exit" => {
                let n = a.int_opt(0, "code", 0)?;
                return Ok(CallResult::Exit(
                    n.try_into()
                        .map_err(|_| Fault::out_of_range("exit code out of range"))?,
                ));
            }
            "parse_int" => strings::parse_integer(text(a.req(0, "s")?)?, 10)
                .map(Value::Int)
                .unwrap_or(Value::None),
            "parse_float" => parse_float(text(a.req(0, "s")?)?)
                .map(Value::Float)
                .unwrap_or(Value::None),
            "read_all" => Value::str(&self.host.read_all()?),
            "read_lines" => {
                let s = self.host.read_all()?;
                Value::list(
                    s.split_inclusive('\n')
                        .map(|l| Value::str(l.strip_suffix('\n').unwrap_or(l)))
                        .collect(),
                )
            }
            "read_file" => Value::Str(Str::from(self.host.read_file(text(a.req(0, "path")?)?)?)),
            "write_file" => {
                self.host
                    .write_file(text(a.req(0, "path")?)?, text(a.req(1, "s")?)?)?;
                Value::None
            }
            "fail" => return Err(Fault::new("R216", text(a.req(0, "msg")?)?)),
            "clear" => {
                self.host.write("\x1b[2J\x1b[H")?;
                Value::None
            }
            "draw potato" => {
                self.host.write(eggs::SPUD)?;
                Value::None
            }
            "potato" => {
                Value::str(eggs::VARIETIES[self.rng.below(eggs::VARIETIES.len() as u128)? as usize])
            }
            "potato_fact" => {
                Value::str(eggs::FACTS[self.rng.below(eggs::FACTS.len() as u128)? as usize])
            }
            "spud" => Value::str("🥔"),
            "random.seed" => {
                self.rng.seed(a.int_opt(0, "a", 0)? as u64);
                Value::None
            }
            "random.random" => Value::Float(self.rng.random()?),
            "random.randint" => Value::Int(
                self.rng
                    .randint(integer(a.req(0, "a")?)?, integer(a.req(1, "b")?)?)?,
            ),
            "random.uniform" => {
                let x = number(a.req(0, "a")?)?.as_float();
                let y = number(a.req(1, "b")?)?.as_float();
                Value::Float(finite(x + (y - x) * self.rng.random()?, &[x, y])?)
            }
            "random.gauss" => Value::Float(
                self.rng
                    .gauss(a.float_opt(0, "mu", 0.0)?, a.float_opt(1, "sigma", 1.0)?)?,
            ),
            "random.choice" => {
                let x = a.req(0, "seq")?;
                sequence(x)?;
                let n = x.len()?;
                if n == 0 {
                    return Err(Fault::empty("cannot choose from an empty sequence"));
                }
                x.get_item(&Value::Int(self.rng.below(n as u128)? as i64))?
            }
            "random.sample" => {
                let population = a.req(0, "population")?;
                sequence(population)?;
                let k = integer(a.req(1, "k")?)?;
                let indices = if let Some(counts) = a.kw("counts").filter(|v| !v.is_none()) {
                    let mut cumulative = Vec::new();
                    let mut total = 0i64;
                    for c in counts.iter()? {
                        total = total
                            .checked_add(integer(&c)?)
                            .ok_or_else(|| Fault::out_of_range("sample counts exceed i64"))?;
                        cumulative.push(total);
                    }
                    if cumulative.len() != population.len()? {
                        return Err(Fault::wrong_type("counts and population lengths differ"));
                    }
                    if total < 0 {
                        return Err(Fault::out_of_range("sample counts must be nonnegative"));
                    }
                    let selections = sample_indices(&mut self.rng, total as usize, k)?;
                    cumulative.pop();
                    selections
                        .into_iter()
                        .map(|i| cumulative.partition_point(|&c| c <= i as i64))
                        .collect()
                } else {
                    sample_indices(&mut self.rng, population.len()?, k)?
                };
                Value::list(
                    indices
                        .into_iter()
                        .map(|i| population.get_item(&Value::Int(i as i64)))
                        .collect::<RtResult<Vec<_>>>()?,
                )
            }
            "random.shuffle" => {
                return Err(Fault::wrong_type(
                    "use Runtime::shuffle on a mutable var receiver",
                ));
            }
            "json.loads" => json::loads(text(a.req(0, "s")?)?)?,
            "py_import" => crate::py::import(text(a.req(0, "name")?)?)?,
            "py_eval" => crate::py::eval(text(a.req(0, "source")?)?)?,
            "json.dumps" => Value::Str(Str::from(json::dumps(a.req(0, "x")?, &a)?)),
            "time.time" => Value::Float(self.host.time()?),
            "time.perf_counter" => Value::Float(self.host.perf_counter()?),
            "time.sleep" => {
                self.host.sleep(number(a.req(0, "seconds")?)?.as_float())?;
                Value::None
            }
            n if n.starts_with("math.") => math::call(n, &a)?,
            _ => {
                return Err(Fault::wrong_type(format!(
                    "{name} belongs to tensor work package M3–M7"
                )));
            }
        };
        Ok(CallResult::Value(v))
    }
    /// Dispatch a function whose first positional argument is a mutable var value.
    pub fn call_mut(
        &mut self,
        name: &str,
        receiver: &mut Value,
        args: &[Value],
        kwargs: &Keywords,
    ) -> RtResult<CallResult> {
        let mut supplied = vec![receiver.clone()];
        supplied.extend_from_slice(args);
        Args::new("", name, &supplied, kwargs)?;
        match name {
            "random.shuffle" => self.shuffle(receiver).map(CallResult::Value),
            _ => Err(Fault::wrong_type(format!(
                "{name} is not a mutable function"
            ))),
        }
    }
    pub fn shuffle(&mut self, receiver: &mut Value) -> RtResult<Value> {
        let Value::List(l) = receiver else {
            return Err(Fault::wrong_type("shuffle requires a var list"));
        };
        for i in (1..l.len()).rev() {
            let j = self.rng.below((i + 1) as u128)? as usize;
            l.swap(i, j);
        }
        Ok(Value::None)
    }
    pub fn method(
        &mut self,
        receiver: &mut Value,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
    ) -> RtResult<Value> {
        self.method_with(receiver, name, args, kwargs, &mut NoCaller)
    }
    pub fn method_with(
        &mut self,
        receiver: &mut Value,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
        caller: &mut dyn Caller,
    ) -> RtResult<Value> {
        if crate::sandbox::active() {
            let r = self.method_unchecked(receiver, name, args, kwargs, caller);
            crate::sandbox::poll()?;
            return r;
        }
        self.method_unchecked(receiver, name, args, kwargs, caller)
    }
    fn method_unchecked(
        &mut self,
        receiver: &mut Value,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
        caller: &mut dyn Caller,
    ) -> RtResult<Value> {
        if matches!(receiver, Value::Tensor(_)) {
            return tensors::method(self, receiver, name, args, kwargs);
        }
        if matches!(receiver, Value::Record(_)) && crate::thread::is_handle(receiver) {
            let host = &mut self.host;
            return crate::thread::method(receiver, name, args, &mut |t| host.write(t));
        }
        if crate::py::is_handle(receiver) {
            let recv = receiver.clone();
            return crate::py::with_caller(self, caller, || crate::py::call_method(&recv, name, args, kwargs));
        }
        let a = Args::new(receiver.type_name(), name, args, kwargs)?;
        match receiver {
            Value::Str(s) => strings::call(s, name, &a),
            Value::List(l) => match name {
                "append" => {
                    l.append(a.req(0, "x")?.clone());
                    Ok(Value::None)
                }
                "extend" => {
                    l.extend(items(a.req(0, "x")?)?);
                    Ok(Value::None)
                }
                "insert" => {
                    l.insert(integer(a.req(0, "index")?)?, a.req(1, "x")?.clone());
                    Ok(Value::None)
                }
                "pop" => l.pop(a.opt(0, "index").map(integer).transpose()?),
                "remove" => {
                    l.remove(a.req(0, "x")?)?;
                    Ok(Value::None)
                }
                "index" => {
                    let start = Some(a.int_opt(1, "start", 0)?);
                    let stop = a.opt(2, "stop").map(integer).transpose()?;
                    Ok(Value::Int(l.index_in_range(a.req(0, "x")?, start, stop)? as i64))
                }
                "count" => Ok(Value::Int(size_int(l.count(a.req(0, "x")?))?)),
                "sort" => {
                    sort(self, l, &a, caller)?;
                    Ok(Value::None)
                }
                "reverse" => {
                    l.reverse();
                    Ok(Value::None)
                }
                "clear" => {
                    l.clear();
                    Ok(Value::None)
                }
                "copy" => Ok(Value::List(l.clone())),
                "heapify" | "heappush" | "heappop" | "heappushpop" | "heapreplace" | "insort_left" | "insort_right" => {
                    pystd::list_method(self, l, name, &a, caller)
                }
                _ => unreachable!(),
            },
            Value::Tuple(t) => {
                if name == "index" {
                    seq_index(t.as_slice(), &a)
                } else {
                    Ok(Value::Int(size_int(t.count(a.req(0, "x")?))?))
                }
            }
            Value::Dict(d) => match name {
                "get" => Ok(d
                    .get(a.req(0, "key")?)?
                    .cloned()
                    .unwrap_or_else(|| a.opt(1, "default").cloned().unwrap_or(Value::None))),
                "keys" => Ok(Value::list(d.keys().cloned().collect())),
                "values" => Ok(Value::list(d.values().cloned().collect())),
                "items" => Ok(Value::list(
                    d.iter()
                        .map(|(k, v)| Value::tuple(vec![k.clone(), v.clone()]))
                        .collect(),
                )),
                "pop" => d
                    .remove(a.req(0, "key")?)?
                    .or_else(|| a.opt(1, "default").cloned())
                    .ok_or_else(|| Fault::missing_key("no key")),
                "setdefault" => d.setdefault(
                    a.req(0, "key")?.clone(),
                    a.opt(1, "default").cloned().unwrap_or(Value::None),
                ),
                "update" => {
                    if let Some(x) = args.first() {
                        d.update(&make_dict(x)?);
                    }
                    for (k, v) in kwargs {
                        d.insert(Value::str(k), v.clone())?;
                    }
                    Ok(Value::None)
                }
                "clear" => {
                    d.clear();
                    Ok(Value::None)
                }
                "copy" => Ok(Value::Dict(d.clone())),
                "most_common" => pystd::most_common(d, a.opt(0, "n")),
                _ => unreachable!(),
            },
            Value::Set(s) => match name {
                "add" => {
                    s.add(a.req(0, "x")?.clone())?;
                    Ok(Value::None)
                }
                "remove" => {
                    s.remove(a.req(0, "x")?)?;
                    Ok(Value::None)
                }
                "discard" => {
                    s.discard(a.req(0, "x")?)?;
                    Ok(Value::None)
                }
                "union" | "intersection" | "difference" => {
                    if args.is_empty() {
                        return Ok(Value::Set(s.py_copy()));
                    }
                    let mut out = if name == "union" {
                        s.py_copy()
                    } else {
                        s.clone()
                    };
                    for (i, x) in args.iter().enumerate() {
                        match (name, x) {
                            ("union", Value::Set(other)) => out.update(other),
                            ("union", other) => {
                                for v in other.iter()? {
                                    out.add(v)?;
                                }
                            }
                            ("intersection", Value::Set(other)) => out = out.intersection(other),
                            ("intersection", other) => {
                                out = out.intersection_iter(other.iter()?)?
                            }
                            ("difference", Value::Set(other)) if i > 0 => {
                                out.difference_update(other)
                            }
                            ("difference", Value::Set(other)) => out = out.difference(other),
                            (_, other) => {
                                if i == 0 {
                                    out = out.py_copy();
                                }
                                for v in other.iter()? {
                                    out.discard(&v)?;
                                }
                                // R1a finalizes a difference update by compacting excessive
                                // dummies; an empty update runs that step without copying.
                                out.difference_update(&Set::new());
                            }
                        }
                    }
                    Ok(Value::Set(out))
                }
                _ => unreachable!(),
            },
            _ => Err(Fault::wrong_type("no method on this value")),
        }
    }
}
mod eggs;
pub(crate) struct Args<'a> {
    pub args: &'a [Value],
    pub kwargs: &'a Keywords,
}
impl<'a> Args<'a> {
    pub(crate) fn new(receiver: &str, name: &str, args: &'a [Value], kwargs: &'a Keywords) -> RtResult<Self> {
        let s = lookup(receiver, name)
            .ok_or_else(|| Fault::wrong_type(format!("unknown builtin {receiver}.{name}")))?;
        if s.form == "constant" {
            return Err(Fault::wrong_type(format!(
                "{name} is a constant, not callable"
            )));
        }
        if args.len() > s.max_args {
            return Err(Fault::wrong_type(format!(
                "{name} takes at most {} positional arguments",
                s.max_args
            )));
        }
        for (i, (k, _)) in kwargs.iter().enumerate() {
            if !s.keywords.contains(&k.as_str())
                && !(receiver == "dict" && name == "update"
                    || receiver == "str" && name == "format"
                    || receiver.is_empty() && name == "dict")
            {
                return Err(Fault::wrong_type(format!(
                    "{name} got unexpected keyword {k}"
                )));
            }
            if kwargs[..i].iter().any(|(old, _)| old == k) {
                return Err(Fault::wrong_type(format!("duplicate keyword {k}")));
            }
        }
        if args.len() + kwargs.len() < s.min_args {
            return Err(Fault::wrong_type(format!(
                "{name} missing required arguments"
            )));
        }
        // Check duplicate positional/keyword parameters using the canonical signature (only a
        // keyword can duplicate a positional argument).
        if kwargs.is_empty() {
            return Ok(Self { args, kwargs });
        }
        let params = s
            .signature
            .split_once('(')
            .unwrap()
            .1
            .split_once(')')
            .unwrap()
            .0
            .split(',')
            .collect::<Vec<_>>();
        for p in params.iter().take(args.len()) {
            let p = p
                .trim()
                .split('=')
                .next()
                .unwrap()
                .split(':')
                .next()
                .unwrap()
                .trim();
            if p.starts_with('*') {
                break;
            }
            if kwargs.iter().any(|(k, _)| k == p) {
                return Err(Fault::wrong_type(format!("multiple values for {p}")));
            }
        }
        Ok(Self { args, kwargs })
    }
    pub fn kw(&self, k: &str) -> Option<&'a Value> {
        self.kwargs.iter().find(|(n, _)| n == k).map(|(_, v)| v)
    }
    pub fn opt(&self, i: usize, k: &str) -> Option<&'a Value> {
        self.args.get(i).or_else(|| self.kw(k))
    }
    pub fn req(&self, i: usize, k: &str) -> RtResult<&'a Value> {
        self.opt(i, k)
            .ok_or_else(|| Fault::wrong_type(format!("missing argument {k}")))
    }
    pub fn int_opt(&self, i: usize, k: &str, d: i64) -> RtResult<i64> {
        self.opt(i, k)
            .map(integer)
            .transpose()
            .map(|v| v.unwrap_or(d))
    }
    pub fn float_opt(&self, i: usize, k: &str, d: f64) -> RtResult<f64> {
        self.opt(i, k)
            .map(|v| number(v).map(Number::as_float))
            .transpose()
            .map(|v| v.unwrap_or(d))
    }
    pub fn bool_kw(&self, k: &str, d: bool) -> RtResult<bool> {
        self.kw(k)
            .map(Value::as_bool)
            .transpose()
            .map(|v| v.unwrap_or(d))
    }
    pub fn text_kw<'b>(&'b self, k: &str, d: &'b str) -> RtResult<&'b str> {
        self.kw(k)
            .filter(|v| !v.is_none())
            .map(text)
            .transpose()
            .map(|v| v.unwrap_or(d))
    }
    pub fn text_opt<'b>(&'b self, i: usize, k: &str, d: &'b str) -> RtResult<&'b str> {
        self.opt(i, k).map(text).transpose().map(|v| v.unwrap_or(d))
    }
}
pub(crate) fn text(v: &Value) -> RtResult<&str> {
    if let Value::Str(s) = v {
        Ok(s.as_str())
    } else {
        Err(Fault::wrong_type("expected str"))
    }
}
pub(crate) fn integer(v: &Value) -> RtResult<i64> {
    match v {
        Value::Int(n) => Ok(*n),
        Value::Bool(b) => Ok(*b as i64),
        _ => Err(Fault::wrong_type("expected int")),
    }
}
pub(crate) fn number(v: &Value) -> RtResult<Number> {
    Number::from_value(v).map_err(|e| e.into_fault("builtin", false))
}
pub(crate) fn numeric(v: Result<Number, NumericFault>, name: &str) -> RtResult<Value> {
    v.map(Number::into_value)
        .map_err(|e| e.into_fault(name, true))
}
pub(crate) fn finite(v: f64, inputs: &[f64]) -> RtResult<f64> {
    if v.is_nan() || (!v.is_finite() && inputs.iter().all(|x| x.is_finite())) {
        Err(Fault::out_of_range("operation created a non-finite scalar"))
    } else {
        Ok(v)
    }
}
fn size_int(n: usize) -> RtResult<i64> {
    n.try_into()
        .map_err(|_| Fault::out_of_range("length exceeds i64"))
}
fn items(v: &Value) -> RtResult<Vec<Value>> {
    if let Value::Range(r) = v {
        crate::sandbox::reserve(r.len().saturating_mul(std::mem::size_of::<Value>()))?;
    }
    Ok(v.iter()?.collect())
}
fn sequence(v: &Value) -> RtResult<()> {
    if matches!(
        v,
        Value::List(_) | Value::Tuple(_) | Value::Range(_) | Value::Str(_)
    ) {
        Ok(())
    } else {
        Err(Fault::wrong_type("expected a sequence"))
    }
}
/// Python truthiness (`bool(x)`): None, 0, 0.0 and empty containers are false.
pub fn truth(v: &Value) -> RtResult<bool> {
    Ok(match v {
        Value::None => false,
        Value::Bool(b) => *b,
        Value::Int(i) => *i != 0,
        Value::Float(f) => *f != 0.0,
        Value::Str(_)
        | Value::List(_)
        | Value::Tuple(_)
        | Value::Dict(_)
        | Value::Set(_)
        | Value::Range(_) => v.len()? != 0,
        _ => true,
    })
}
fn key(
    runtime: &mut dyn BuiltinContext,
    v: &Value,
    k: Option<&Value>,
    caller: &mut dyn Caller,
) -> RtResult<Value> {
    match k {
        None | Some(Value::None) => Ok(v.clone()),
        Some(k) => caller.call_in(runtime, k, std::slice::from_ref(v)),
    }
}
fn sort(
    runtime: &mut dyn BuiltinContext,
    l: &mut List,
    a: &Args,
    caller: &mut dyn Caller,
) -> RtResult<()> {
    let reverse = a.bool_kw("reverse", false)?;
    if let Some(k) = a.kw("key").filter(|x| !x.is_none()) {
        let keys = l
            .iter()
            .map(|v| caller.call_in(runtime, k, std::slice::from_ref(v)))
            .collect::<RtResult<Vec<_>>>()?;
        l.sort_by_keys(keys, reverse)
    } else {
        l.sort(reverse)
    }
}
fn make_dict(v: &Value) -> RtResult<Dict> {
    if let Value::Dict(d) = v {
        return Ok(d.clone());
    }
    let mut d = Dict::new();
    for p in v.iter()? {
        let xs = items(&p)?;
        if xs.len() != 2 {
            return Err(Fault::wrong_type("dict pair must have length 2"));
        }
        d.insert(xs[0].clone(), xs[1].clone())?;
    }
    Ok(d)
}
fn seq_index(xs: &[Value], a: &Args) -> RtResult<Value> {
    let ix = crate::list::slice_indices(
        xs.len(),
        Some(a.int_opt(1, "start", 0)?),
        a.opt(2, "stop").map(integer).transpose()?,
        None,
    )?;
    let target = a.req(0, "x")?;
    ix.iter()
        .find(|&i| xs[i].py_eq(target))
        .map(|i| Value::Int(i as i64))
        .ok_or_else(|| Fault::not_in_list("sequence"))
}
fn instance(x: &Value, t: &Value) -> RtResult<bool> {
    if let Value::Tuple(ts) = t {
        for t in ts.iter() {
            if instance(x, t)? {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let name = match t {
        Value::Func(f) => f.name().as_str(),
        _ => return Err(Fault::wrong_type("isinstance requires a builtin type")),
    };
    if ![
        "int", "float", "bool", "str", "list", "dict", "set", "tuple", "range", "tensor", "None",
    ]
    .contains(&name)
    {
        return Err(Fault::wrong_type("unknown builtin type"));
    }
    Ok(x.type_name() == name || name == "int" && matches!(x, Value::Bool(_)))
}
fn sum(xs: &Value, start: &Value) -> RtResult<Value> {
    if matches!(start, Value::Str(_)) {
        return Err(Fault::wrong_type("sum cannot concatenate strings"));
    }
    // Fast unboxed sum for `list[int]` with int start (no ValueIter/boxing).
    if let (Value::List(l), Value::Int(s0)) = (xs, start) {
        if let Some(ints) = l.as_ints() {
            let mut acc = *s0;
            for &x in ints {
                acc = acc
                    .checked_add(x)
                    .ok_or_else(|| Fault::out_of_range("sum integer overflow"))?;
            }
            return Ok(Value::Int(acc));
        }
    }
    let mut it = xs.iter()?.peekable();
    if it.peek().is_none() {
        return Ok(start.clone());
    }
    if matches!(start, Value::List(_) | Value::Tuple(_)) {
        let mut out = start.clone();
        for v in it {
            out = match (&out, v) {
                (Value::List(a), Value::List(b)) => Value::List(a.concat(&b)),
                (Value::Tuple(a), Value::Tuple(b)) => {
                    Value::tuple(a.iter().cloned().chain(b.iter().cloned()).collect())
                }
                _ => return Err(Fault::wrong_type("sum operands cannot be added")),
            };
        }
        return Ok(out);
    }
    if matches!(start, Value::Bool(_)) {
        let mut n = number(start)?;
        for x in it {
            n = n.add(number(&x)?).map_err(|e| e.into_fault("sum", true))?;
        }
        return Ok(n.into_value());
    }
    let mut n = number(start)?;
    // CPython 3.12+ compensated float sum; keep exact ints until first float.
    let mut correction = 0.0;
    for v in it {
        let x = number(&v)?;
        match (n, x) {
            (Number::Int(a), Number::Int(b)) => {
                n = Number::Int(
                    a.checked_add(b)
                        .ok_or_else(|| Fault::out_of_range("sum integer overflow"))?,
                );
            }
            (a, b) => {
                let (a, b) = (a.as_float(), b.as_float());
                let t = finite(a + b, &[a, b])?;
                if matches!(n, Number::Float(_)) && matches!(x, Number::Float(_)) && t.is_finite() {
                    correction += if a.abs() >= b.abs() {
                        (a - t) + b
                    } else {
                        (b - t) + a
                    };
                }
                n = Number::Float(t);
            }
        }
    }
    Ok(match n {
        Number::Float(f) => Value::Float(finite(
            if correction != 0.0 && correction.is_finite() {
                f + correction
            } else {
                f
            },
            &[f],
        )?),
        Number::Int(i) => Value::Int(i),
    })
}
/// Exact IEEE-754 fast path (Clinger's theorem) for plain ASCII decimals `[+-]?[0-9]+(\.[0-9]+)?`
/// with <= 15 significant digits and <= 9 fractional digits: both the integer mantissa (< 2^53)
/// and `10^frac` (<= 10^9 < 2^53) are exact in `f64`, so one division is guaranteed correctly
/// rounded to the exact bit of `str::parse::<f64>()`.
#[inline]
pub(crate) fn fast_parse_float_ascii(s: &str) -> Option<f64> {
    const POW10: [f64; 10] = [
        1.0, 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9,
    ];
    let b = s.as_bytes();
    if b.is_empty() || b.len() > 17 {
        return None;
    }
    let mut i = 0;
    let neg = match b[0] {
        b'-' => {
            i = 1;
            true
        }
        b'+' => {
            i = 1;
            false
        }
        _ => false,
    };
    if i == b.len() {
        return None;
    }
    let mut acc: u64 = 0;
    let mut digits: usize = 0;
    let mut frac: usize = 0;
    let mut seen_dot = false;
    while i < b.len() {
        let c = b[i];
        let d = c.wrapping_sub(b'0');
        if d < 10 {
            digits += 1;
            if digits > 15 {
                return None;
            }
            acc = acc * 10 + d as u64;
            if seen_dot {
                frac += 1;
                if frac > 9 {
                    return None;
                }
            }
        } else if c == b'.' && !seen_dot {
            seen_dot = true;
        } else {
            return None;
        }
        i += 1;
    }
    if digits == 0 {
        return None;
    }
    let val = if frac == 0 {
        acc as f64
    } else {
        (acc as f64) / POW10[frac]
    };
    Some(if neg { -val } else { val })
}

/// Format an `i64` directly into a `Str` without intermediate `String` heap allocation
/// (zero heap allocations for all values fitting in SSO-7, i.e. `-999_999..=9_999_999`).
#[inline]
pub fn int_to_str(n: i64) -> Str {
    if (0..10).contains(&n) {
        return Str::from_char((b'0' + n as u8) as char);
    }
    let mut buf = [0u8; 24];
    let mut pos = buf.len();
    let neg = n < 0;
    let mut v = n.unsigned_abs();
    while v > 0 {
        pos -= 1;
        buf[pos] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    if neg {
        pos -= 1;
        buf[pos] = b'-';
    }
    let s = unsafe { std::str::from_utf8_unchecked(&buf[pos..]) };
    Str::from_ascii(s)
}

fn parse_float(s: &str) -> RtResult<f64> {
    if let Some(f) = fast_parse_float_ascii(s) {
        return Ok(f);
    }
    let s = unicode::decimal_ascii(s);
    num::parse_float(s.trim_matches(|c| unicode::flags(c) & 8 != 0))
        .map(Number::as_float)
        .map_err(|e| e.into_fault("float conversion", false))
}

/// Resolved 1-argument pure scalar builtins for direct VM dispatch without string matching.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ScalarBuiltin {
    Int = 0,
    Float = 1,
    Len = 2,
    Str = 3,
    Abs = 4,
    Bool = 5,
    Ord = 6,
    Chr = 7,
    MathSqrt = 8,
    MathFloor = 9,
    MathCeil = 10,
    MathSin = 11,
    MathCos = 12,
}

#[inline]
pub fn resolve_scalar_builtin(name: &str) -> Option<ScalarBuiltin> {
    Some(match name {
        "int" => ScalarBuiltin::Int,
        "float" => ScalarBuiltin::Float,
        "len" => ScalarBuiltin::Len,
        "str" => ScalarBuiltin::Str,
        "abs" => ScalarBuiltin::Abs,
        "bool" => ScalarBuiltin::Bool,
        "ord" => ScalarBuiltin::Ord,
        "chr" => ScalarBuiltin::Chr,
        "math.sqrt" => ScalarBuiltin::MathSqrt,
        "math.floor" => ScalarBuiltin::MathFloor,
        "math.ceil" => ScalarBuiltin::MathCeil,
        "math.sin" => ScalarBuiltin::MathSin,
        "math.cos" => ScalarBuiltin::MathCos,
        _ => return None,
    })
}

/// Execute a resolved 1-arg pure scalar builtin directly from a register value.
/// Returns `None` if the argument is a tensor or a large container for `str` (caller takes generic path).
#[inline]
pub fn call_scalar_builtin(id: ScalarBuiltin, x: &Value) -> Option<RtResult<Value>> {
    if matches!(x, Value::Tensor(_)) {
        return None;
    }
    Some(match id {
        ScalarBuiltin::Int => match x {
            Value::Int(n) => Ok(Value::Int(*n)),
            Value::Str(s) => strings::parse_integer(s.as_str(), 10).map(Value::Int),
            _ => convert_int(Some(x), None).map(Value::Int),
        },
        ScalarBuiltin::Float => match x {
            Value::Float(f) => Ok(Value::Float(*f)),
            Value::Int(n) => Ok(Value::Float(*n as f64)),
            Value::Str(s) => parse_float(s.as_str()).map(Value::Float),
            _ => number(x).map(|n| Value::Float(n.as_float())),
        },
        ScalarBuiltin::Len => x.len().and_then(size_int).map(Value::Int),
        ScalarBuiltin::Str => match x {
            Value::Str(s) => Ok(Value::Str(s.clone())),
            Value::Int(n) => Ok(Value::Str(int_to_str(*n))),
            Value::Bool(b) => Ok(Value::Str(Str::from_ascii(if *b { "True" } else { "False" }))),
            Value::None => Ok(Value::Str(Str::from_ascii("None"))),
            Value::Float(f) => Ok(Value::Str(Str::from(fmt::float_repr(*f)))),
            _ => return None,
        },
        ScalarBuiltin::Abs => match x {
            Value::Int(n) => n
                .checked_abs()
                .map(Value::Int)
                .ok_or_else(|| Fault::out_of_range("int overflow in abs")),
            Value::Float(f) => Ok(Value::Float(f.abs())),
            _ => number(x).and_then(|n| numeric(n.abs(), "abs")),
        },
        ScalarBuiltin::Bool => truth(x).map(Value::Bool),
        ScalarBuiltin::Ord => {
            let Value::Str(s) = x else { return None };
            let mut cs = s.as_str().chars();
            let c = cs
                .next()
                .filter(|_| cs.next().is_none())
                .ok_or_else(|| Fault::wrong_type("ord() needs one Unicode scalar"));
            c.map(|c| Value::Int(c as i64))
        }
        ScalarBuiltin::Chr => {
            let Value::Int(i) = x else { return None };
            u32::try_from(*i)
                .ok()
                .and_then(char::from_u32)
                .map(|c| Value::Str(Str::from_char(c)))
                .ok_or_else(|| Fault::out_of_range("chr() argument must be a Unicode scalar"))
        }
        ScalarBuiltin::MathSqrt => {
            let v = match x {
                Value::Float(f) => *f,
                Value::Int(n) => *n as f64,
                Value::Bool(b) => f64::from(u8::from(*b)),
                _ => return None,
            };
            if v < 0.0 {
                Err(Fault::new("R213", "math.sqrt: math domain error"))
            } else {
                finite(v.sqrt(), &[v]).map(Value::Float)
            }
        }
        ScalarBuiltin::MathFloor => {
            let v = match x {
                Value::Int(n) => return Some(Ok(Value::Int(*n))),
                Value::Float(f) => *f,
                Value::Bool(b) => return Some(Ok(Value::Int(i64::from(*b)))),
                _ => return None,
            };
            numeric(
                num::to_int(Number::Float(v.floor())).map(Number::Int),
                "math.floor",
            )
        }
        ScalarBuiltin::MathCeil => {
            let v = match x {
                Value::Int(n) => return Some(Ok(Value::Int(*n))),
                Value::Float(f) => *f,
                Value::Bool(b) => return Some(Ok(Value::Int(i64::from(*b)))),
                _ => return None,
            };
            numeric(
                num::to_int(Number::Float(v.ceil())).map(Number::Int),
                "math.ceil",
            )
        }
        ScalarBuiltin::MathSin => {
            let v = match x {
                Value::Float(f) => *f,
                Value::Int(n) => *n as f64,
                Value::Bool(b) => f64::from(u8::from(*b)),
                _ => return None,
            };
            if v.is_infinite() {
                Err(Fault::new("R213", "math.sin: math domain error"))
            } else {
                finite(v.sin(), &[v]).map(Value::Float)
            }
        }
        ScalarBuiltin::MathCos => {
            let v = match x {
                Value::Float(f) => *f,
                Value::Int(n) => *n as f64,
                Value::Bool(b) => f64::from(u8::from(*b)),
                _ => return None,
            };
            if v.is_infinite() {
                Err(Fault::new("R213", "math.cos: math domain error"))
            } else {
                finite(v.cos(), &[v]).map(Value::Float)
            }
        }
    })
}

/// `int`, `float`, `len` and `str` of one positional, non-tensor argument: the hottest pure
/// builtins in data scripts. No handler before the general `match` in `call_unchecked` claims
/// these names (a test checks), so this gives exactly its results and faults without walking
/// the name dispatch chain. `None`: not one of these (take the general path).
#[inline]
pub fn fast_builtin(name: &str, args: &[Value], kwargs: &Keywords) -> Option<RtResult<Value>> {
    let [x] = args else { return None };
    if !kwargs.is_empty() || matches!(x, Value::Tensor(_)) {
        return None;
    }
    Some(match name {
        "int" => convert_int(Some(x), None).map(Value::Int),
        "float" => match x {
            Value::Str(s) => parse_float(s.as_str()),
            x => number(x).map(|n| n.as_float()),
        }
        .map(Value::Float),
        "len" => x.len().and_then(size_int).map(Value::Int),
        "str" => match x {
            Value::Str(s) => Ok(Value::Str(s.clone())),
            Value::Int(n) => Ok(Value::Str(int_to_str(*n))),
            Value::Bool(b) => Ok(Value::Str(Str::from_ascii(if *b { "True" } else { "False" }))),
            Value::None => Ok(Value::Str(Str::from_ascii("None"))),
            _ => Ok(Value::str(&fmt::str(x))),
        },
        _ => return None,
    })
}
fn convert_int(x: Option<&Value>, base: Option<&Value>) -> RtResult<i64> {
    let Some(x) = x else {
        return Ok(0);
    };
    if let Value::Str(s) = x {
        let base = base.map(integer).transpose()?.unwrap_or(10);
        return strings::parse_integer(s.as_str(), base);
    }
    if base.is_some() {
        return Err(Fault::wrong_type("int() with base requires str"));
    }
    num::to_int(number(x)?).map_err(|e| e.into_fault("int conversion", true))
}
fn modpow(a: i64, b: i64, m: i64) -> RtResult<i64> {
    if m == 0 {
        return Err(Fault::new("R213", "pow modulus cannot be zero"));
    }
    let modulus = (m as i128).abs();
    let mut a = (a as i128).rem_euclid(modulus);
    if b < 0 {
        let (mut r, mut nr, mut t, mut nt) = (modulus, a, 0i128, 1i128);
        while nr != 0 {
            let q = r / nr;
            (r, nr) = (nr, r - q * nr);
            (t, nt) = (nt, t - q * nt);
        }
        if r != 1 {
            return Err(Fault::new("R213", "base is not invertible for modulus"));
        }
        a = t.rem_euclid(modulus);
    }
    let mut exp = b.unsigned_abs();
    let mut r = 1 % modulus;
    while exp != 0 {
        if exp & 1 != 0 {
            r = r * a % modulus;
        }
        a = a * a % modulus;
        exp >>= 1;
    }
    Ok(if m < 0 && r != 0 {
        (r - modulus) as i64
    } else {
        r as i64
    })
}

fn sample_indices(rng: &mut rng::Philox, n: usize, k: i64) -> RtResult<Vec<usize>> {
    if k < 0 || k as usize > n {
        return Err(Fault::out_of_range(
            "sample larger than population or negative",
        ));
    }
    let k = k as usize;
    let mut setsize = 21usize;
    if k > 5 {
        let mut power = 1usize;
        while power < k.saturating_mul(3) {
            let next = power.saturating_mul(4);
            if next == power {
                break;
            }
            power = next;
        }
        setsize = setsize.saturating_add(power);
    }
    let mut result = Vec::with_capacity(k);
    if n <= setsize {
        let mut pool = (0..n).collect::<Vec<_>>();
        for i in 0..k {
            let j = rng.below((n - i) as u128)? as usize;
            result.push(pool[j]);
            pool[j] = pool[n - i - 1];
        }
    } else {
        let mut selected = std::collections::HashSet::new();
        for _ in 0..k {
            let mut j = rng.below(n as u128)? as usize;
            while !selected.insert(j) {
                j = rng.below(n as u128)? as usize;
            }
            result.push(j);
        }
    }
    Ok(result)
}

impl<H: host::Host> BuiltinContext for Runtime<H> {
    fn call(&mut self, name: &str, args: &[Value], kwargs: &Keywords) -> RtResult<CallResult> {
        Runtime::call(self, name, args, kwargs)
    }
    fn call_with(
        &mut self,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
        caller: &mut dyn Caller,
    ) -> RtResult<CallResult> {
        Runtime::call_with(self, name, args, kwargs, caller)
    }
    fn method_with(
        &mut self,
        receiver: &mut Value,
        name: &str,
        args: &[Value],
        kwargs: &Keywords,
        caller: &mut dyn Caller,
    ) -> RtResult<Value> {
        Runtime::method_with(self, receiver, name, args, kwargs, caller)
    }
    fn call_mut(
        &mut self,
        name: &str,
        receiver: &mut Value,
        args: &[Value],
        kwargs: &Keywords,
    ) -> RtResult<CallResult> {
        Runtime::call_mut(self, name, receiver, args, kwargs)
    }
}

#[cfg(test)]
mod fast_builtin_tests {
    use super::*;

    const NAMES: [&str; 4] = ["int", "float", "len", "str"];

    fn samples() -> Vec<Value> {
        let mut d = crate::dict::Dict::default();
        d.insert(Value::str("a"), Value::Int(1)).unwrap();
        vec![
            Value::str("12"), Value::str(" -7 "), Value::str("1_000"), Value::str("x"), Value::str("24.50"),
            Value::str("inf"), Value::str("1e3"), Value::str(""), Value::str("０１"), Value::Int(-3),
            Value::Float(2.75), Value::Float(1e300), Value::Bool(true), Value::None,
            Value::list(vec![Value::Int(1), Value::Int(2)]), Value::tuple(vec![]), Value::Dict(d),
        ]
    }

    /// No handler that runs before the general `match` claims the fast names.
    #[test]
    fn fast_builtins_are_not_claimed_by_earlier_handlers() {
        for name in NAMES {
            for x in samples() {
                let args = [x];
                assert!(!crate::thread::handles(name) && !crate::ffi::handles(name) && !crate::model::handles(name));
                assert!(!crate::training::handles(name) && !tensors::handles(name, &args, &[]));
                assert!(!batteries_b2::handles(name) && !batteries::handles(name) && !pystd::handles(name));
                assert!(!matches!(name, "tool_call" | "assert_close" | "grad" | "value_and_grad" | "assert_grad_close"));
            }
        }
    }

    /// The fast path gives exactly the results and faults of the general path.
    #[test]
    fn fast_builtins_match_the_general_path() {
        let mut rt = Runtime::<host::SystemHost>::default();
        let show = |r: RtResult<Value>| match r {
            Ok(v) => format!("ok {}", fmt::repr(&v)),
            Err(f) => format!("err {} {}", f.code, f.msg),
        };
        for name in NAMES {
            for x in samples() {
                let args = [x];
                let fast = fast_builtin(name, &args, &[]).expect("fast path");
                let slow = rt.call_unchecked(name, &args, &[], &mut NoCaller).map(|r| match r {
                    CallResult::Value(v) => v,
                    CallResult::Exit(_) => unreachable!(),
                });
                assert_eq!(show(fast), show(slow), "{name}({})", fmt::repr(&args[0]));
            }
        }
        // Keywords, other arities and tensors keep the general path.
        assert!(fast_builtin("int", &[Value::str("ff")], &[("base".into(), Value::Int(16))]).is_none());
        assert!(fast_builtin("int", &[Value::str("ff"), Value::Int(16)], &[]).is_none());
        assert!(fast_builtin("int", &[], &[]).is_none());
        assert!(fast_builtin("abs", &[Value::Int(-1)], &[]).is_none());
    }
}
