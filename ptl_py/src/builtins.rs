//! Builtin functions, constructors of builtin types, and calls of native callables.
use crate::ast::{BinOp, UnOp};
use crate::bigint::BigInt;
use crate::numfmt;
use crate::obj::{bt, bt_class, builtin_class};
use crate::ops::*;
use crate::sym::{known, s, Sym};
use crate::val::*;
use crate::vm::*;
use ptl_rt::sandbox::outside;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::sync::OnceLock;

pub type NFn = fn(&mut Vm, &[Val], Kw) -> R<Val>;
type Entry3 = (&'static str, &'static str, NFn);

/// Functions that look at the frame of their caller come first.
pub const FRAME_FUNCS: u16 = 8;
const OWN: &[Entry3] = &[
    ("builtins", "locals", |vm, _, _| Ok(Val::Dict(cur_locals(vm)))),
    ("builtins", "globals", |vm, _, _| { let m = vm.st.cur_mod; Ok(Val::Dict(vm.globals_dict(m))) }),
    ("builtins", "vars", vars), ("builtins", "dir", dir), ("builtins", "eval", |vm, a, k| run_text(vm, a, k, true)), ("builtins", "exec", |vm, a, k| run_text(vm, a, k, false)),
    ("sys", "exc_info", |vm, _, _| { let e = vm.st.cur_exc.last().cloned().unwrap_or(Val::None); let v = vm.exc_info(&e); Ok(Val::tuple(v.to_vec())) }),
    ("sys", "exception", |vm, _, _| Ok(vm.st.cur_exc.last().cloned().unwrap_or(Val::None))),
    ("builtins", "print", print), ("builtins", "abs", abs), ("builtins", "round", round), ("builtins", "divmod", divmod), ("builtins", "pow", pow),
    ("builtins", "len", |vm, a, k| { vm.arity("len", a, 1, 1, k, &[])?; Ok(Val::Int(vm.len(&a[0])? as i64)) }),
    ("builtins", "repr", |vm, a, k| { vm.arity("repr", a, 1, 1, k, &[])?; Ok(Val::string(vm.repr(&a[0])?)) }),
    ("builtins", "ascii", |vm, a, k| { vm.arity("ascii", a, 1, 1, k, &[])?; Ok(Val::string(vm.ascii(&a[0])?)) }),
    ("builtins", "hash", |vm, a, k| { vm.arity("hash", a, 1, 1, k, &[])?; Ok(Val::Int(vm.hash(&a[0])?)) }),
    ("builtins", "id", |vm, a, k| { vm.arity("id", a, 1, 1, k, &[])?; Ok(Val::Int(vm.id_of(&a[0]))) }),
    ("builtins", "chr", chr), ("builtins", "ord", ord),
    ("builtins", "bin", |vm, a, k| radix(vm, a, k, "bin", 2, "0b")), ("builtins", "oct", |vm, a, k| radix(vm, a, k, "oct", 8, "0o")), ("builtins", "hex", |vm, a, k| radix(vm, a, k, "hex", 16, "0x")),
    ("builtins", "sum", sum), ("builtins", "min", |vm, a, k| extreme(vm, a, k, false)), ("builtins", "max", |vm, a, k| extreme(vm, a, k, true)),
    ("builtins", "any", |vm, a, k| { vm.arity("any", a, 1, 1, k, &[])?; quant(vm, &a[0], true) }), ("builtins", "all", |vm, a, k| { vm.arity("all", a, 1, 1, k, &[])?; quant(vm, &a[0], false) }),
    ("builtins", "sorted", sorted),
    ("builtins", "iter", |vm, a, k| { vm.arity("iter", a, 1, 2, k, &[])?; if a.len() == 2 { if !callable(vm, &a[0]) { return vm.type_err("iter(v, w): v must be callable") } return Ok(Val::iter(It::Call(a[0].clone(), a[1].clone()))) } vm.iter(&a[0]) }),
    ("builtins", "next", |vm, a, k| {
        vm.arity("next", a, 1, 2, k, &[])?;
        if !matches!(a[0], Val::Iter(_) | Val::Gen(_)) && !vm.has_method(&a[0], s::__next__) { let t = vm.type_name(&a[0]); return vm.type_err(format!("'{t}' object is not an iterator")) }
        vm.st.retval = Val::None;
        let r = if a.len() > 1 { vm.next(&a[0])? } else { vm.next_raw(&a[0])? };
        match r { Some(v) => Ok(v), None => match a.get(1) { Some(d) => Ok(d.clone()), None => { let v = std::mem::take(&mut vm.st.retval); Err(vm.stop_iteration(if v.unbound() { Val::None } else { v })) } } }
    }),
    ("builtins", "isinstance", |vm, a, k| { vm.arity("isinstance", a, 2, 2, k, &[])?; Ok(Val::bool(vm.isinstance(&a[0], &a[1])?)) }),
    ("builtins", "issubclass", |vm, a, k| { vm.arity("issubclass", a, 2, 2, k, &[])?; let Val::Class(c) = &a[0] else { return vm.type_err("issubclass() arg 1 must be a class") }; Ok(Val::bool(vm.is_sub(c, &a[1], None)?)) }),
    ("builtins", "callable", |vm, a, k| { vm.arity("callable", a, 1, 1, k, &[])?; Ok(Val::bool(callable(vm, &a[0]))) }),
    ("builtins", "getattr", |vm, a, k| {
        vm.arity("getattr", a, 2, 3, k, &[])?;
        let n = attr_name(vm, &a[1])?;
        match a.get(2) { Some(d) => Ok(vm.getattr_opt(&a[0], n)?.unwrap_or_else(|| d.clone())), None => vm.getattr(&a[0], n) }
    }),
    ("builtins", "hasattr", |vm, a, k| { vm.arity("hasattr", a, 2, 2, k, &[])?; let n = attr_name(vm, &a[1])?; Ok(Val::bool(vm.getattr_opt(&a[0], n)?.is_some())) }),
    ("builtins", "setattr", |vm, a, k| { vm.arity("setattr", a, 3, 3, k, &[])?; let n = attr_name(vm, &a[1])?; vm.setattr(&a[0], n, a[2].clone())?; Ok(Val::None) }),
    ("builtins", "delattr", |vm, a, k| { vm.arity("delattr", a, 2, 2, k, &[])?; let n = attr_name(vm, &a[1])?; vm.delattr(&a[0], n)?; Ok(Val::None) }),
    ("builtins", "format", |vm, a, k| { vm.arity("format", a, 1, 2, k, &[])?; let sp = a.get(1).cloned().unwrap_or(Val::str("")); vm.want_str(&sp, "format() argument 2")?; vm.format_conv(&a[0], &sp, 0) }),
    ("builtins", "input", input), ("builtins", "open", crate::mods::open),
    ("builtins", "exit", |vm, a, _| Err(system_exit(vm, a))),
    ("builtins", "quit", |vm, a, _| Err(system_exit(vm, a))),
    ("builtins", "compile", |vm, a, k| {
        let (a, k) = vm.lead("compile", a, k, &[s::source, s::filename, s::mode])?;
        let (a, k) = (&a[..], &k[..]);
        vm.arity("compile", a, 1, 6, k, &[])?;
        // a syntax tree is compiled from its source text
        let tree = if matches!(a[0], Val::Inst(_)) { let f = crate::mods::import_name(vm, "ast", "unparse")?; Some(vm.call(&f, &[a[0].clone()], NO_KW)?) } else { None };
        let Some(src) = tree.as_ref().unwrap_or(&a[0]).as_str().cloned() else { return vm.type_err("compile() arg 1 must be a string, bytes or AST object") };
        let mode = match a.get(2).or_else(|| kw_get(k, s::mode)) { Some(m) => vm.want_str(m, "compile() argument 'mode'")?.s.clone(), None => return vm.type_err("compile() missing required argument 'mode' (pos 3)") };
        if !matches!(mode.as_str(), "exec" | "eval" | "single") { return vm.value_err("compile() mode must be 'exec', 'eval' or 'single'") }
        // PyCF_ONLY_AST: the tree, not code
        if a.get(3).or_else(|| kw_get(k, s::flags)).is_some_and(|f| matches!(f, Val::Int(n) if n & 1024 != 0)) { let f = crate::mods::import_name(vm, "ast", "parse")?; return vm.call(&f, &[a[0].clone(), Val::str("<unknown>"), Val::str(mode.as_str())], NO_KW) }
        vm.tick(src.s.len() as u64 * 4)?;
        let body = if mode == "eval" { crate::parse::parse_expression(src.s.trim_start(), &mut vm.st.names).map(|e| { let (line, col) = (e.line, e.col); vec![crate::ast::S { k: crate::ast::Sk::Expr(e), line, col }] }) } else { crate::parse::parse_module(&src.s, &mut vm.st.names) };
        // the compiler too: `return` outside a function and the like are syntax errors here
        let r = body.and_then(|b| crate::comp::compile(&b, &mut vm.st.names, vec![], crate::comp::Opts { capture: false, ..Default::default() }).map(|_| ()));
        if let Err(e) = r { return Err(syntax_error(vm, e, &src.s)) }
        Ok(Val::other(Other::Source(src, mode == "eval")))
    }),
    ("builtins", "__type_param__", |vm, a, _| { let f = crate::mods::import_name(vm, "typing", "_param")?; vm.call(&f, a, NO_KW) }),
    ("builtins", "__type_alias__", |vm, a, _| { let f = crate::mods::import_name(vm, "typing", "_alias")?; vm.call(&f, a, NO_KW) }),
    ("builtins", "__import__", |vm, a, _| { if a.is_empty() { return vm.type_err("__import__() missing required argument 'name' (pos 1)") } let n = vm.want_str(&a[0], "__import__() argument 1")?; let from = a.get(3).is_some_and(|f| !f.is_none()); let m = vm.st.cur_mod; vm.import(&n.s, 0, !from, m) }),
    ("builtins", "aiter", |vm, a, k| { vm.arity("aiter", a, 1, 1, k, &[])?; vm.method(&a[0], s::__aiter__, &[]) }),
    ("builtins", "anext", |vm, a, k| { vm.arity("anext", a, 1, 2, k, &[])?; if a.len() == 2 { let f = crate::mods::import_name(vm, "_frames", "next_or")?; return vm.call(&f, a, NO_KW) } vm.method(&a[0], s::__anext__, &[]) }),
    ("builtins", "breakpoint", |_, _, _| Ok(Val::None)), ("builtins", "help", |vm, _, _| { vm.write_out("Type help() for interactive help, or help(object) for help about object.\n")?; Ok(Val::None) }),
];

/// Every native function; `Val::NFunc` holds an index into this table.
pub struct Funcs;
impl std::ops::Deref for Funcs {
    type Target = [Entry3];
    #[inline]
    fn deref(&self) -> &[Entry3] {
        static ALL: OnceLock<Vec<Entry3>> = OnceLock::new();
        ALL.get_or_init(|| outside(|| OWN.iter().chain(crate::mods::FUNCS).chain(crate::mods::MORE.iter().copied().flatten()).chain(crate::json::FUNCS).copied().collect()))
    }
}
pub static FUNCS: Funcs = Funcs;

fn index() -> &'static HashMap<(&'static str, &'static str), u16> {
    static I: OnceLock<HashMap<(&'static str, &'static str), u16>> = OnceLock::new();
    I.get_or_init(|| outside(|| FUNCS.iter().enumerate().map(|(i, f)| ((f.0, f.1), i as u16)).collect()))
}
pub fn native_func(module: &str, name: &str) -> Option<Val> {
    // the key borrows from statics, so look the module up through its own table entry
    static MODS: OnceLock<HashMap<&'static str, HashMap<&'static str, u16>>> = OnceLock::new();
    let m = MODS.get_or_init(|| outside(|| { let mut m: HashMap<&'static str, HashMap<&'static str, u16>> = HashMap::new(); for ((a, b), i) in index() { m.entry(a).or_default().insert(b, *i); } m }));
    m.get(module)?.get(name).map(|i| Val::NFunc(*i as u64))
}
pub fn module_funcs(module: &str) -> Vec<(&'static str, Val)> { FUNCS.iter().enumerate().filter(|(_, f)| f.0 == module).map(|(i, f)| (f.1, Val::NFunc((i as u16) as u64))).collect() }

const CLASS_NAMES: &[Sym] = &[
    s::object, s::type_, s::int, s::bool_, s::float, s::str_, s::bytes, s::bytearray, s::list, s::tuple, s::dict, s::set, s::frozenset, s::complex, s::range, s::slice, s::property, s::staticmethod, s::classmethod, s::super_, s::enumerate, s::zip, s::map,
    s::filter, s::reversed, s::memoryview,
];
/// The builtin a global name falls back to.
pub fn builtin(n: Sym) -> Val {
    if n >= crate::sym::STATIC_COUNT { return Val::Unbound }
    match n {
        s::NotImplemented => return Val::NotImpl, s::Ellipsis => return Val::Ellipsis, s::__debug__ => return Val::Bool(Flag::T), s::__name__ => return Val::Unbound,
        s::JSONDecodeError => return Val::Unbound,
        _ => {}
    }
    if CLASS_NAMES.contains(&n) || (n >= s::BaseException && n <= s::BaseExceptionGroup) { return Val::Class(builtin_class(n)) }
    native_func("builtins", crate::sym::static_name(n)).unwrap_or_default()
}
pub fn builtin_names() -> Vec<String> {
    let mut v: Vec<String> = CLASS_NAMES.iter().copied().chain(s::BaseException..=s::BaseExceptionGroup).map(|n| crate::sym::static_name(n).to_string()).collect();
    v.extend(FUNCS.iter().filter(|f| f.0 == "builtins").map(|f| f.1.to_string()));
    v.extend(["NotImplemented".into(), "Ellipsis".into(), "None".into(), "True".into(), "False".into()]);
    v.sort();
    v
}

fn cur_locals(vm: &mut Vm) -> Rc<DictObj> { match &vm.st.cur_locals { Some(d) => d.clone(), None => vm.globals_dict(0) } }
fn attr_name(vm: &mut Vm, v: &Val) -> R<Sym> { match v.as_str() { Some(t) => { let t = t.clone(); Ok(vm.st.names.sym(&t.s)) } None => { let t = vm.type_name(v); vm.type_err(format!("attribute name must be string, not '{t}'")) } } }
pub fn callable(vm: &mut Vm, v: &Val) -> bool {
    match v {
        Val::Func(_) | Val::NFunc(_) | Val::NMethod(..) | Val::Bound(_) | Val::Class(_) => true,
        Val::Inst(i) => { let c = i.cls(); vm.class_get(&c, s::__call__).is_some_and(|v| !v.is_none()) }
        Val::Other(o) => matches!(o.o, Other::Partial { .. } | Other::Lru { .. } | Other::ItemGetter(_) | Other::AttrGetter(_) | Other::MethodCaller(..) | Other::Alias { .. } | Other::WeakRef(_) | Other::Static(_)),
        _ => false,
    }
}

fn vars(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("vars", a, 0, 1, kw, &[])?;
    let Some(o) = a.first() else { return Ok(Val::Dict(cur_locals(vm))) };
    let r = vm.getattr(o, s::__dict__);
    match vm.catch(r, s::AttributeError)? { Some(v) => Ok(v), None => vm.type_err("vars() argument must have __dict__ attribute") }
}
fn dir(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("dir", a, 0, 1, kw, &[])?;
    let mut names = match a.first() {
        Some(o) => {
            if let Some(r) = vm.call_dunder(o, s::__dir__, &[])? { return sorted(vm, &[r], NO_KW) }
            if let Val::Module(m) = o { if let Some(f) = vm.st.mods[*m as usize].get(s::__dir__).cloned() { let r = vm.call(&f, &[], NO_KW)?; return sorted(vm, &[r], NO_KW) } }
            vm.dir(o)?
        }
        None => { let d = cur_locals(vm); let b = d.d.borrow(); b.iter().filter_map(|e| e.k.as_str().map(|t| t.s.clone())).collect() }
    };
    names.sort();
    Ok(Val::list(names.into_iter().map(Val::string).collect()))
}

impl Vm<'_> {
    /// Write to the program's standard output.
    pub fn write_out(&mut self, t: &str) -> R<()> {
        self.tick(t.len() as u64 / 16)?;
        match self.host.write(t) { Ok(()) => Ok(()), Err(f) => self.fault(f, None) }
    }
    /// Standard error is kept apart from the output (bounded; hosts may show it).
    pub fn write_err(&mut self, t: &str) -> R<()> {
        self.tick(t.len() as u64 / 16)?;
        let room = (1usize << 16).saturating_sub(self.st.err_text.len());
        let mut cut = t.len().min(room);
        while !t.is_char_boundary(cut) { cut -= 1 }
        self.st.err_text.push_str(&t[..cut]);
        Ok(())
    }
    /// What `sys.stdout` is now, when the program replaced it.
    pub fn stdout_now(&self) -> Option<Val> {
        let v = self.st.mods[self.st.sys_mod? as usize].get(s::stdout)?.clone();
        if matches!(&v, Val::Other(o) if matches!(o.o, Other::Stream(1))) { None } else { Some(v) }
    }
}

fn print(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let (mut sep, mut end, mut file, mut flush) = (None, None, None, false);
    for (k, v) in kw {
        match *k {
            s::sep | s::end => { let t = if v.is_none() { None } else { match v.as_str() { Some(t) => Some(t.clone()), None => { let (n, t) = (vm.nm(*k).to_string(), vm.type_name(v)); return vm.type_err(format!("{n} must be None or a string, not {t}")) } } }; if *k == s::sep { sep = t } else { end = t } }
            s::file => if !v.is_none() { file = Some(v.clone()) },
            s::flush => flush = vm.truth(v)?,
            _ => { let t = format!("print() got an unexpected keyword argument '{}'", vm.nm(*k)); return vm.type_err(t) }
        }
    }
    let mut b = String::new();
    for (i, v) in a.iter().enumerate() {
        if i > 0 { b.push_str(sep.as_ref().map_or(" ", |t| &t.s)) }
        match v {
            Val::Str(t) => b.push_str(&t.s),
            Val::Int(n) => push_int(&mut b, *n),
            v => { let t = vm.str(v)?; b.push_str(&t.s) }
        }
        if b.len() > 1 << 16 { vm.room(b.len())? }
    }
    b.push_str(end.as_ref().map_or("\n", |t| &t.s));
    let file = match file { Some(f) => match &f { Val::Other(o) if matches!(o.o, Other::Stream(1)) => None, _ => Some(f) }, None => vm.stdout_now() };
    match file {
        None => vm.write_out(&b)?,
        Some(f) => { vm.method(&f, s::write, &[Val::string(b)])?; if flush && vm.has_method(&f, s::flush) { vm.method(&f, s::flush, &[])?; } }
    }
    Ok(Val::None)
}

fn input(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("input", a, 0, 1, kw, &[])?;
    if let Some(p) = a.first() { let t = vm.str(p)?; vm.write_out(&t.s)? }
    match vm.host.read_line() {
        Ok(Some(mut t)) => { if t.ends_with('\n') { t.pop(); if t.ends_with('\r') { t.pop(); } } Ok(Val::string(t)) }
        Ok(None) => vm.err(s::EOFError, "EOF when reading a line"),
        Err(f) => vm.fault(f, None),
    }
}

// ---------------------------------------------------------------------------------------- numbers

pub fn abs(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("abs", a, 1, 1, kw, &[])?;
    let v = &a[0];
    if let Val::Inst(_) | Val::Other(_) = v {
        if let Some(r) = vm.call_dunder(v, s::__abs__, &[])? { return Ok(r) }
        if let Val::Other(o) = v { if matches!(o.o, Other::Nd(_)) { return crate::nd::abs(vm, v) } }
    }
    if let Some(c) = crate::cplx::is(v.base()) { return Ok(Val::float(c.0.hypot(c.1))) }
    match v.num() {
        Some(Num::I(n)) => Ok(match n.checked_abs() { Some(n) => Val::Int(n), None => Val::i128((n as i128).abs()) }),
        Some(Num::F(f)) => Ok(Val::float(f.abs())),
        Some(Num::B(b)) => Ok(Val::big(b.abs())),
        None => { let t = vm.type_name(v); vm.type_err(format!("bad operand type for abs(): '{t}'")) }
    }
}
pub fn float_to_int(vm: &mut Vm, f: f64) -> R<Val> {
    if f.is_nan() { return vm.value_err("cannot convert float NaN to integer") }
    if f.is_infinite() { return vm.err(s::OverflowError, "cannot convert float infinity to integer") }
    let t = f.trunc();
    if t.abs() < 9.0e18 { return Ok(Val::Int(t as i64)) }
    Ok(Val::big(BigInt::from_f64(t).unwrap_or_else(|| BigInt::from_i64(0))))
}
pub fn round(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let (a, kw) = vm.lead("round", a, kw, &[s::number, s::ndigits])?;
    let (a, kw) = (&a[..], &kw[..]);
    if a.is_empty() { return vm.type_err("round() missing required argument 'number' (pos 1)") }
    vm.arity("round", a, 1, 2, kw, &[s::ndigits, s::number])?;
    let nd = a.get(1).or_else(|| kw_get(kw, s::ndigits)).filter(|v| !v.is_none()).cloned();
    let v = &a[0];
    if let Val::Inst(_) | Val::Other(_) = v {
        let args: Vec<Val> = nd.iter().cloned().collect();
        if let Some(r) = vm.call_dunder(v, s::__round__, &args)? { return Ok(r) }
        if let Val::Other(o) = v { if matches!(o.o, Other::Nd(_)) { return crate::nd::round(vm, v, nd.as_ref()) } }
    }
    match v.num() {
        Some(Num::F(f)) => match nd {
            None => float_to_int(vm, f.round_ties_even()),
            Some(n) => {
                let n = vm.index(&n)?.clamp(-400, 400) as i32;
                if !f.is_finite() { return Ok(Val::float(f)) }
                let r = numfmt::round_ndigits(f, n);
                if r.is_infinite() { return vm.err(s::OverflowError, "rounded value too large to represent") }
                Ok(Val::float(r))
            }
        },
        Some(x) => {
            let k = match nd { Some(n) => vm.index(&n)?, None => 0 };
            if k >= 0 { return Ok(match v.base() { Val::Bool(b) => Val::Int(b.get() as i64), v => v.clone() }) }
            let b = to_big(&x);
            if k < -400_000 || (-k) as u64 > b.bit_length() / 3 + 2 { return Ok(Val::Int(0)) }
            let w = b.bit_length() / 64 + 1;
            vm.tick(4 * crate::ops::mul_cost(w, w) + w * w / 64)?;
            let p = BigInt::from_i64(10).pow((-k) as u32);
            let Some((q, r)) = b.divmod_floor(&p) else { return Ok(Val::Int(0)) };
            let two = r.add(&r);
            let up = match two.cmp(&p) { std::cmp::Ordering::Greater => true, std::cmp::Ordering::Equal => !q.and(&BigInt::from_i64(1)).is_zero(), _ => false };
            Ok(Val::big(if up { q.add(&BigInt::from_i64(1)) } else { q }.mul(&p)))
        }
        None => { let t = vm.type_name(v); vm.type_err(format!("type {t} doesn't define __round__ method")) }
    }
}
pub fn divmod(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("divmod", a, 2, 2, kw, &[])?;
    let same = matches!((&a[0], &a[1]), (Val::Inst(x), Val::Inst(y)) if Rc::ptr_eq(&x.cls(), &y.cls()));
    // a subclass on the right goes first; numbers without a method of their own come before the right side
    let first = !same && vm.right_first(&a[0], &a[1], s::__rdivmod__);
    let own = vm.dunder(&a[0], s::__divmod__).is_some();
    let plain = !own && a[0].num().is_some() && a[1].num().is_some();
    if first { if let Some(r) = vm.call_dunder(&a[1], s::__rdivmod__, &a[..1])? { if !matches!(r, Val::NotImpl) { return Ok(r) } } }
    if own { if let Some(r) = vm.call_dunder(&a[0], s::__divmod__, &a[1..])? { if !matches!(r, Val::NotImpl) { return Ok(r) } } }
    if !first && !same && !plain { if let Some(r) = vm.call_dunder(&a[1], s::__rdivmod__, &a[..1])? { if !matches!(r, Val::NotImpl) { return Ok(r) } } }
    let base = [a[0].base().clone(), a[1].base().clone()];
    let (whole, a) = (a, if a[0].num().is_some() && a[1].num().is_some() { &base[..] } else { a });
    if a[0].num().is_none() || a[1].num().is_none() || own && (same || vm.dunder(&whole[1], s::__rdivmod__).is_some()) {
        let (x, y) = (vm.type_name(&whole[0]), vm.type_name(&whole[1]));
        if a.iter().any(|v| matches!(v, Val::Other(o) if matches!(o.o, Other::Nd(_)))) { let q = vm.binop(BinOp::FloorDiv, &a[0], &a[1], false)?; let r = vm.binop(BinOp::Mod, &a[0], &a[1], false)?; return Ok(Val::tuple(vec![q, r])) }
        return vm.type_err(format!("unsupported operand type(s) for divmod(): '{x}' and '{y}'"));
    }
    if let (Some(x), Some(y)) = (a[0].num(), a[1].num()) { if matches!(x, Num::F(_)) || matches!(y, Num::F(_)) { if vm.to_f64(&a[1])? == 0.0 { return vm.err(s::ZeroDivisionError, "float divmod()") } } }
    let q = vm.binop(BinOp::FloorDiv, &a[0], &a[1], false)?;
    let r = vm.binop(BinOp::Mod, &a[0], &a[1], false)?;
    Ok(Val::tuple(vec![q, r]))
}
fn pow(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let (a, kw) = vm.lead("pow", a, kw, &[s::base, s::exp, s::mod_])?;
    let (a, kw) = (&a[..], &kw[..]);
    vm.arity("pow", a, 1, 3, kw, &[s::base, s::exp, s::mod_])?;
    let e = match a.get(1).or_else(|| kw_get(kw, s::exp)) { Some(v) => v.clone(), None => return vm.type_err("pow() missing required argument 'exp' (pos 2)") };
    let m = a.get(2).or_else(|| kw_get(kw, s::mod_)).filter(|v| !v.is_none()).cloned();
    let Some(m) = m else { return vm.binop(BinOp::Pow, &a[0], &e, false) };
    if matches!(a[0], Val::Inst(_)) { if let Some(r) = vm.call_dunder(&a[0], s::__pow__, &[e.clone(), m.clone()])? { return Ok(r) } }
    let ints = [&a[0], &e, &m].iter().all(|v| matches!(v.num(), Some(Num::I(_) | Num::B(_))));
    if let Some(t) = [&a[0], &e, &m].iter().find(|v| v.num().is_none()).map(|_| [&a[0], &e, &m].map(|v| format!("'{}'", vm.type_name(v))).join(", ")) { return vm.type_err(format!("unsupported operand type(s) for ** or pow(): {t}")) }
    if !ints { return vm.type_err("pow() 3rd argument not allowed unless all arguments are integers") }
    let (b, x, m) = (vm.int_value(&a[0])?, vm.int_value(&e)?, vm.int_value(&m)?);
    if m.is_zero() { return vm.value_err("pow() 3rd argument cannot be 0") }
    let words = m.bit_length() / 64 + 1;
    vm.tick((x.bit_length() + 1).saturating_mul(words * words) / 4 + 8)?;
    let (b, x) = if x.is_negative() { match b.modinv(&m) { Some(i) => (i, x.neg()), None => return vm.value_err("base is not invertible for the given modulus") } } else { (b, x) };
    Ok(Val::big(b.modpow(&x, &m).unwrap_or_else(|| BigInt::from_i64(0))))
}
fn radix(vm: &mut Vm, a: &[Val], kw: Kw, name: &str, r: u32, pre: &str) -> R<Val> {
    vm.arity(name, a, 1, 1, kw, &[])?;
    if let Val::Int(n) = a[0].base() {
        let mut u = n.unsigned_abs();
        let mut buf = [0u8; 64];
        let mut i = buf.len();
        loop { i -= 1; buf[i] = b"0123456789abcdef"[(u % r as u64) as usize]; u /= r as u64; if u == 0 { break } }
        let mut t = String::with_capacity(pre.len() + 1 + buf.len() - i);
        if *n < 0 { t.push('-') }
        t.push_str(pre);
        t.extend(buf[i..].iter().map(|&c| c as char));
        return Ok(Val::string(t));
    }
    let b = vm.int_value(&a[0])?;
    vm.room(b.bit_length() as usize / r.ilog2() as usize)?;
    vm.tick(b.bit_length() / 64)?;
    let t = b.abs().to_string_radix(r);
    Ok(Val::string(format!("{}{pre}{t}", if b.is_negative() { "-" } else { "" })))
}
fn chr(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("chr", a, 1, 1, kw, &[])?;
    let n = match a[0].num() { Some(Num::B(_)) => -1, _ => vm.int_value(&a[0])?.to_i64().unwrap_or(-1) };
    if !(0..=0x10ffff).contains(&n) { return vm.value_err("chr() arg not in range(0x110000)") }
    match char::from_u32(n as u32) { Some(c) => Ok(vm.chr(c)), None => vm.value_err("surrogate characters are not supported in the sandbox") }
}
fn ord(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("ord", a, 1, 1, kw, &[])?;
    match a[0].base() {
        Val::Str(t) => { let mut c = t.s.chars(); match (c.next(), c.next()) { (Some(x), None) => Ok(Val::Int(x as i64)), _ => { let n = t.len(); vm.type_err(format!("ord() expected a character, but string of length {n} found")) } } }
        Val::Bytes(b) if b.len() == 1 => Ok(Val::Int(b[0] as i64)),
        v => { let t = vm.type_name(v); vm.type_err(format!("ord() expected string of length 1, but {t} found")) }
    }
}

// -------------------------------------------------------------------------------------- iterables

fn sum(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("sum", a, 1, 2, kw, &[s::start])?;
    let mut acc = a.get(1).or_else(|| kw_get(kw, s::start)).cloned().unwrap_or(Val::Int(0));
    match acc { Val::Str(_) => return vm.type_err("sum() can't sum strings [use ''.join(seq) instead]"), Val::Bytes(_) => return vm.type_err("sum() can't sum bytes [use b''.join(seq) instead]"), _ => {} }
    // bytes: no need for an object per item
    if let Val::Int(n) = acc {
        let total = |b: &[u8]| b.iter().map(|x| *x as i64).sum::<i64>();
        let t = match a[0].base() { Val::Bytes(b) => Some((b.len(), total(b))), Val::Other(o) => if let Other::ByteArray(b) = &o.o { let b = b.borrow(); Some((b.len(), total(&b))) } else { None }, _ => None };
        if let Some((len, t)) = t { if let Some(t) = n.checked_add(t) { vm.tick(len as u64 / 32 + 1)?; return Ok(Val::Int(t)) } }
    }
    // `sum(range(...))` has a closed form
    if let (Val::Int(n), Val::Range(r)) = (&acc, a[0].base()) {
        let len = r.len() as i128;
        let total = len.checked_mul(r.start as i128).and_then(|x| x.checked_add((r.step as i128).checked_mul(len.checked_mul(len - 1)? / 2)?)).and_then(|x| x.checked_add(*n as i128)).and_then(|x| i64::try_from(x).ok());
        if let Some(t) = total { vm.tick((len as u64).min(1 << 62))?; return Ok(Val::Int(t)) }
    }
    // floats add with a compensation term, as CPython 3.12+ does
    let mut comp = 0.0f64;
    let mut floating = false;
    if let Val::List(_) | Val::Tuple(_) = &a[0] {
        // runs of plain numbers are added without the VM; the rest go one by one
        let mut i = 0;
        loop {
            let (used, next) = match &a[0] {
                Val::List(l) => { let b = l.v.borrow(); let xs = &b[i.min(b.len())..]; let k = sum_run(&xs[..xs.len().min(4096)], &mut acc, &mut comp, &mut floating); (k, xs.get(k).cloned()) }
                Val::Tuple(t) => { let xs = &t.v[i.min(t.v.len())..]; let k = sum_run(&xs[..xs.len().min(4096)], &mut acc, &mut comp, &mut floating); (k, xs.get(k).cloned()) }
                _ => break,
            };
            vm.tick(used as u64 + 1)?;
            i += used;
            let Some(v) = next else { break };
            i += 1;
            sum_step(vm, &mut acc, &mut comp, &mut floating, v)?;
        }
    } else {
        let it = vm.iter(&a[0])?;
        while let Some(v) = vm.next(&it)? { vm.tick(1)?; sum_step(vm, &mut acc, &mut comp, &mut floating, v)? }
    }
    if let (Val::Float(x), true) = (&acc, comp != 0.0 && comp.is_finite()) { return Ok(Val::float(x.get() + comp)) }
    Ok(acc)
}
/// Add the plain numbers at the start of `xs` to `acc`; the number of items used.
fn sum_run(xs: &[Val], acc: &mut Val, comp: &mut f64, floating: &mut bool) -> usize {
    let mut k = 0;
    match acc {
        Val::Int(a) => {
            let mut s = *a;
            while let Some(Val::Int(y)) = xs.get(k) { match s.checked_add(*y) { Some(z) => { s = z; k += 1 } None => break } }
            *a = s;
        }
        Val::Float(x) => {
            let (mut s, mut c, mut fl) = (x.get(), *comp, *floating);
            loop {
                match xs.get(k) {
                    Some(Val::Float(y)) => { let y = y.get(); let t = s + y; if s.abs() >= y.abs() { c += (s - t) + y } else { c += (y - t) + s } s = t; fl = true }
                    Some(Val::Int(y)) => { s += *y as f64; fl = true }
                    Some(Val::Bool(y)) => { s += y.get() as i64 as f64; fl = true }
                    _ => break,
                }
                k += 1;
            }
            *acc = Val::float(s);
            *comp = c;
            *floating = fl;
        }
        _ => {}
    }
    k
}
fn sum_step(vm: &mut Vm, acc: &mut Val, comp: &mut f64, floating: &mut bool, v: Val) -> R<()> {
    if let (Val::Int(x), Val::Int(y)) = (&*acc, &v) { if let Some(z) = x.checked_add(*y) { *acc = Val::Int(z); return Ok(()) } }
    if let Val::Float(x) = *acc {
        let x = x.get();
        let y = match &v { Val::Float(y) => Some(y.get()), Val::Int(y) => Some(*y as f64), Val::Bool(y) => Some(y.get() as i64 as f64), _ => None };
        if let Some(y) = y {
            *floating = true;
            if matches!(v, Val::Float(_)) {
                let t = x + y;
                if x.abs() >= y.abs() { *comp += (x - t) + y } else { *comp += (y - t) + x }
                *acc = Val::float(t);
            } else { *acc = Val::float(x + y) }
            return Ok(());
        }
        if *floating && *comp != 0.0 && comp.is_finite() { *acc = Val::float(x + *comp); *comp = 0.0 }
    }
    *acc = vm.binop(BinOp::Add, acc, &v, false)?;
    Ok(())
}
fn extreme(vm: &mut Vm, a: &[Val], kw: Kw, max: bool) -> R<Val> {
    let name = if max { "max" } else { "min" };
    if a.is_empty() { return vm.type_err(format!("{name} expected at least 1 argument, got 0")) }
    vm.arity(name, a, 1, usize::MAX, kw, &[s::key, s::default])?;
    let key = kw_get(kw, s::key).filter(|k| !k.is_none()).cloned();
    let dv = kw_get(kw, s::default).cloned();
    if a.len() > 1 && dv.is_some() { return vm.type_err(format!("Cannot specify a default for {name}() with multiple positional arguments")) }
    if key.is_none() && a.len() == 1 {
        match &a[0] {
            Val::List(_) | Val::Tuple(_) => if let Some(v) = extreme_seq(vm, &a[0], max)? { return Ok(v) },
            Val::Range(r) if r.len() > 0 => { let n = r.len(); vm.tick((n as u64).min(1 << 62))?; return Ok(Val::Int(if max == (r.step > 0) { r.at(n - 1) } else { r.start })) }
            _ => {}
        }
    } else if key.is_none() && a.len() == 2 {
        // `max(a, b)` of two plain numbers or strings
        match (&a[0], &a[1]) {
            (Val::Int(x), Val::Int(y)) => return Ok(if max { if x < y { a[1].clone() } else { a[0].clone() } } else if y < x { a[1].clone() } else { a[0].clone() }),
            (Val::Float(x), Val::Float(y)) => { let (x, y) = (x.get(), y.get()); return Ok(if max { if x < y { a[1].clone() } else { a[0].clone() } } else if y < x { a[1].clone() } else { a[0].clone() }) }
            _ => {}
        }
    }
    let it = if a.len() == 1 { vm.iter(&a[0])? } else { Val::vals(a.to_vec()) };
    let mut best: Option<(Val, Val)> = None;
    while let Some(v) = vm.next(&it)? {
        vm.tick(1)?;
        let k = match &key { Some(f) => vm.call1(f, &v)?, None => Val::Unbound };
        let better = match &best {
            None => true,
            Some((bv, bk)) => { let (x, y) = if key.is_some() { (&k, bk) } else { (&v, bv) }; if let (Val::Str(a), Val::Str(b)) = (x, y) { vm.tick(a.s.len().min(b.s.len()) as u64 / 256)? } if max { vm.gt(x, y)? } else { vm.lt(x, y)? } }
        };
        if better { best = Some((v, k)) }
    }
    match (best, dv) { (Some(b), _) => Ok(b.0), (None, Some(d)) => Ok(d), _ => vm.value_err(format!("{name}() iterable argument is empty")) }
}
/// `min` or `max` of a list or tuple without a key: runs of one plain type need no VM.
/// `None`: not a case for it (empty).
fn extreme_seq(vm: &mut Vm, src: &Val, max: bool) -> R<Option<Val>> {
    let mut best: Option<Val> = None;
    let mut i = 0;
    loop {
        let mut bytes = 0usize;
        let (used, next) = {
            let guard = match src { Val::List(l) => Some(l.v.borrow()), _ => None };
            let all: &[Val] = match (&guard, src) { (Some(g), _) => g, (None, Val::Tuple(t)) => &t.v, _ => &[] };
            let xs = &all[i.min(all.len())..];
            let xs = &xs[..xs.len().min(4096)];
            let mut k = 0;
            match &best {
                Some(Val::Int(b)) => {
                    let mut m = *b;
                    while let Some(Val::Int(y)) = xs.get(k) { if if max { *y > m } else { *y < m } { m = *y } k += 1 }
                    if m != *b { best = Some(Val::Int(m)) }
                }
                Some(Val::Float(b)) => {
                    let mut m = b.get();
                    while let Some(Val::Float(y)) = xs.get(k) { let y = y.get(); if if max { m < y } else { y < m } { m = y } k += 1 }
                    if m.to_bits() != b.get().to_bits() { best = Some(Val::float(m)) }
                }
                Some(Val::Str(b)) => {
                    let mut m = b;
                    while let Some(Val::Str(y)) = xs.get(k) { bytes += y.s.len().min(m.s.len()); if if max { m.s < y.s } else { y.s < m.s } { m = y } k += 1 }
                    if !Rc::ptr_eq(m, b) { best = Some(Val::Str(m.clone())) }
                }
                _ => {}
            }
            (k, all.get(i + k).cloned())
        };
        vm.tick(used as u64 + 1 + bytes as u64 / 256)?;
        i += used;
        let Some(v) = next else { break };
        i += 1;
        best = Some(match best { None => v, Some(b) => if if max { vm.gt(&v, &b)? } else { vm.lt(&v, &b)? } { v } else { b } });
    }
    Ok(best)
}
fn quant(vm: &mut Vm, v: &Val, want: bool) -> R<Val> {
    if let Val::List(_) | Val::Tuple(_) = v {
        // plain values are tested without the VM
        let mut i = 0;
        loop {
            let (used, hit, next) = {
                let guard = match v { Val::List(l) => Some(l.v.borrow()), _ => None };
                let all: &[Val] = match (&guard, v) { (Some(g), _) => g, (None, Val::Tuple(t)) => &t.v, _ => &[] };
                let xs = &all[i.min(all.len())..];
                let xs = &xs[..xs.len().min(4096)];
                let mut k = 0;
                let mut hit = false;
                while let Some(x) = xs.get(k) {
                    let t = match x { Val::Bool(b) => b.get(), Val::Int(n) => *n != 0, Val::None => false, Val::Float(f) => f.get() != 0.0, Val::Str(t) => !t.s.is_empty(), _ => break };
                    if t == want { hit = true; break }
                    k += 1;
                }
                (k, hit, if hit { None } else { all.get(i + k).cloned() })
            };
            vm.tick(used as u64 + 1)?;
            if hit { return Ok(Val::bool(want)) }
            i += used;
            let Some(x) = next else { return Ok(Val::bool(!want)) };
            i += 1;
            if vm.truth(&x)? == want { return Ok(Val::bool(want)) }
        }
    }
    let it = vm.iter(v)?;
    while let Some(x) = vm.next(&it)? { vm.tick(1)?; if vm.truth(&x)? == want { return Ok(Val::bool(want)) } }
    Ok(Val::bool(!want))
}
pub fn sorted(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    if a.len() != 1 { return vm.type_err(format!("sorted expected 1 argument, got {}", a.len())) }
    if let Some(k) = kw.iter().find(|k| k.0 != s::key && k.0 != s::reverse) { let t = format!("sort() got an unexpected keyword argument '{}'", vm.nm(k.0)); return vm.type_err(t) }
    let xs = vm.collect(&a[0])?;
    let rev = match kw_get(kw, s::reverse) { Some(v) => vm.truth(v)?, None => false };
    Ok(Val::list(crate::types::sort(vm, xs, kw_get(kw, s::key), rev)?))
}
pub fn reversed(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("reversed", a, 1, 1, kw, &[])?;
    let v = &a[0];
    if let Some(r) = vm.call_dunder(v, s::__reversed__, &[])? { return Ok(r) }
    Ok(match v.base() {
        Val::List(l) => { let n = l.v.borrow().len(); Val::iter(It::ListRev(l.clone(), n)) }
        Val::Range(r) => { let n = r.len(); if n == 0 { Val::iter(It::Range(0, 1, 0)) } else { Val::iter(It::Range(r.at(n - 1), r.step.wrapping_neg(), n)) } }
        Val::Dict(d) => { let (n, k) = { let t = d.d.borrow(); (t.e.len(), t.live) }; Val::iter(It::DictRev(d.clone(), n, Bt::Keys, k)) }
        b @ (Val::Tuple(_) | Val::Str(_) | Val::Bytes(_)) => { let n = vm.len(b)? as i64; Val::iter(It::IndexRev(b.clone(), n - 1)) }
        Val::Other(o) if matches!(o.o, Other::Proxy(_)) => { let Other::Proxy(p) = &o.o else { return Ok(Val::None) }; let p = p.clone(); return reversed(vm, &[p], NO_KW) }
        Val::Other(o) if matches!(o.o, Other::Deque(..) | Other::View(..)) => return vm.call_native_method(v.base(), s::__reversed__, &[], NO_KW),
        Val::Other(o) if matches!(o.o, Other::ByteArray(_) | Other::Nd(_)) => { let n = vm.len(v)? as i64; Val::iter(It::IndexRev(v.clone(), n - 1)) }
        _ if vm.has_method(v, s::__getitem__) && vm.has_method(v, s::__len__) => { let n = vm.len(v)? as i64; Val::iter(It::IndexRev(v.clone(), n - 1)) }
        _ => { let t = vm.type_name(v); return vm.type_err(format!("'{t}' object is not reversible")) }
    })
}

// ----------------------------------------------------------------------------------- constructors

pub const MAX_DIGITS: usize = 4300;

/// Parse a short plain integer literal without allocation. It handles blanks around the text, one
/// sign, and digits of the base (a matching `0x`/`0o`/`0b` prefix too). It gives up on anything else
/// (underscores, base 0 prefixes, other blanks, overflow) and the slow path decides.
fn fast_int(t: &[u8], base: i64) -> Option<i64> {
    let blank = |c: &u8| matches!(c, 9..=13 | 32);
    let mut b = t;
    while let [f, r @ ..] = b { if blank(f) { b = r } else { break } }
    while let [r @ .., l] = b { if blank(l) { b = r } else { break } }
    let neg = match b { [b'-', r @ ..] => { b = r; true } [b'+', r @ ..] => { b = r; false } _ => false };
    let radix = if base == 0 { 10 } else { base as u32 };
    if base == 0 { if b.first() == Some(&b'0') { return None } }
    else if let [b'0', c, r @ ..] = b {
        let pre = match c | 0x20 { b'x' => 16, b'o' => 8, b'b' => 2, _ => 0 };
        if pre == radix { b = r }
    }
    if b.is_empty() { return None }
    let mut n: i64 = 0;
    for &c in b {
        let d = match c { b'0'..=b'9' => c - b'0', b'a'..=b'z' => c - b'a' + 10, b'A'..=b'Z' => c - b'A' + 10, _ => return None } as u32;
        if d >= radix { return None }
        n = n.checked_mul(radix as i64)?.checked_sub(d as i64)?;
    }
    if neg { Some(n) } else { n.checked_neg() }
}

/// The text of a number in bytes: only ASCII counts. Anything else gives "", which is no number.
fn ascii_text(b: &[u8]) -> &str { if b.is_ascii() { std::str::from_utf8(b).unwrap_or_default() } else { "" } }
fn parse_int(vm: &mut Vm, t: &str, base: i64, shown: impl FnOnce() -> String) -> R<Val> {
    let max = vm.st.max_digits;
    if t.len() <= 40 && (max == 0 || t.len() <= max) && (base == 0 || (2..=36).contains(&base)) {
        if let Some(n) = fast_int(t.as_bytes(), base) { if t.len() >= 8 { vm.tick(t.len() as u64 / 8)? } return Ok(Val::Int(n)) }
    }
    if base != 0 && !(2..=36).contains(&base) { return vm.value_err("int() base must be >= 2 and <= 36, or 0") }
    let digits = t.bytes().filter(u8::is_ascii_alphanumeric).count();
    if max != 0 && digits > max && !matches!(base, 2 | 4 | 8 | 16 | 32) { return vm.value_err(format!("Exceeds the limit ({max} digits) for integer string conversion: value has {digits} digits; use sys.set_int_max_str_digits() to increase the limit")) }
    vm.tick(t.len() as u64 / 8)?;
    match numfmt::parse_int(t, base as u32) { Some(b) => Ok(Val::big(b)), None => { let shown: String = shown().chars().take(200).collect(); vm.value_err(format!("invalid literal for int() with base {base}: {shown}")) } }
}

impl Vm<'_> {
    /// Call a builtin (non-exception) type.
    pub fn construct(&mut self, c: &Rc<ClassObj>, a: &[Val], kw: Kw) -> R<Val> {
        let empty = a.is_empty() && kw.is_empty();
        let name_rc = c.name.borrow().clone();
        // (a loop in place: `rsplit` calls `memrchr`, a large part of `int(x)`)
        let name: &str = name_rc.s.bytes().rposition(|b| b == b'.').map_or(&name_rc.s, |i| &name_rc.s[i + 1..]);
        let one = |vm: &mut Self| vm.arity(name, a, 0, 1, kw, &[]);
        Ok(match c.native {
            Bt::Object => { if !empty { return self.type_err("object() takes no arguments") } Val::Inst(InstObj::new(c.clone(), Load::None)) }
            Bt::Type => {
                if a.len() == 1 && kw.is_empty() { return Ok(Val::Class(self.class_of(&a[0]))) }
                // `type(name, bases, ns)` runs the metaclass of the bases
                if let [_, bases, _] = a {
                    let mut meta: Option<std::rc::Rc<crate::val::ClassObj>> = None;
                    for b in self.collect(bases)? { if let Val::Class(b) = b { if let Some(m) = &b.meta { if !m.builtin && meta.as_ref().is_none_or(|x| m.is_sub(x)) { meta = Some(m.clone()) } } } }
                    if let Some(m) = meta { return self.call(&Val::Class(m), a, kw) }
                }
                return self.type_new(None, a, kw)
            }
            Bt::Bool => { one(self)?; Val::Bool(match a.first() { Some(v) => Flag::new(self.truth(v)?), None => Flag::new(false) }) }
            Bt::Int => {
                self.arity("int", a, 0, 2, kw, &[s::base])?;
                let Some(v) = a.first() else { if !kw.is_empty() { return self.type_err("int() missing string argument") } return Ok(Val::Int(0)) };
                if let Some(b) = a.get(1).or_else(|| kw_get(kw, s::base)) {
                    let b = self.index(b)?;
                    if let Some(t) = v.as_str() { return parse_int(self, &t.s, b, || repr_str(&t.s)) }
                    let Some(t) = self.bytes_of(v) else { return self.type_err("int() can't convert non-string with explicit base") };
                    return parse_int(self, ascii_text(&t), b, || repr_bytes(&t));
                }
                match v {
                    Val::Int(_) | Val::Big(_) => return Ok(v.clone()),
                    Val::Bool(b) => return Ok(Val::Int(b.get() as i64)),
                    Val::Float(f) => return float_to_int(self, f.get()),
                    Val::Str(t) => return parse_int(self, &t.s, 10, || repr_str(&t.s)),
                    Val::Other(o) if matches!(o.o, Other::Nd(_)) => { let x = crate::nd::item(self, v)?; return self.construct(c, &[x], NO_KW) }
                    _ => {}
                }
                for d in [s::__int__, s::__index__, s::__trunc__] {
                    if let Some(r) = self.call_dunder(v, d, &[])? {
                        if !matches!(r.num(), Some(Num::I(_) | Num::B(_))) { let t = self.type_name(&r); return self.type_err(format!("{} returned non-int (type {t})", self.nm(d).to_string())) }
                        return Ok(match r.base() { Val::Bool(b) => Val::Int(b.get() as i64), b => b.clone() });
                    }
                }
                match v.base() {
                    b @ (Val::Int(_) | Val::Big(_) | Val::Float(_) | Val::Str(_)) if !matches!(b, Val::Inst(_)) => { let b = b.clone(); return self.construct(c, &[b], NO_KW) }
                    b if self.bytes_of(b).is_some() => { let b = self.bytes_of(b).unwrap_or_default(); return parse_int(self, ascii_text(&b), 10, || repr_bytes(&b)) }
                    _ => {}
                }
                let t = self.type_name(v);
                return self.type_err(format!("int() argument must be a string, a bytes-like object or a real number, not '{t}'"));
            }
            Bt::Complex => return crate::cplx::construct(self, a, kw),
            Bt::Float => {
                one(self)?;
                let Some(v) = a.first() else { return Ok(Val::float(0.0)) };
                match v {
                    Val::Float(_) => return Ok(v.clone()),
                    Val::Int(n) => return Ok(Val::float(*n as f64)),
                    Val::Inst(_) => { if let Some(r) = self.call_dunder(v, s::__float__, &[])? { return match r.base() { Val::Float(f) => Ok(Val::Float(*f)), _ => { let t = self.type_name(&r); let n = self.type_name(v); self.type_err(format!("{n}.__float__ returned non-float (type {t})")) } } } }
                    _ => {}
                }
                match v.base() {
                    Val::Str(t) => match { self.tick(t.s.len() as u64 / 16)?; numfmt::parse_float(&t.s) } { Some(f) => Val::float(f), None => { let t = repr_str(&t.s); return self.value_err(format!("could not convert string to float: {t}")) } },
                    b if self.bytes_of(b).is_some() => { let b = self.bytes_of(b).unwrap_or_default(); self.tick(b.len() as u64 / 16)?; match numfmt::parse_float(ascii_text(&b)) { Some(f) => Val::float(f), None => { let t = self.repr(v)?; return self.value_err(format!("could not convert string to float: {t}")) } } }
                    b => match b.num() {
                        Some(Num::B(b)) => match b.to_f64() { Some(f) if f.is_finite() => Val::float(f), _ => return self.err(s::OverflowError, "int too large to convert to float") },
                        Some(Num::I(n)) => Val::float(n as f64), Some(Num::F(f)) => Val::float(f),
                        None => { if let Val::Other(o) = v { if matches!(o.o, Other::Nd(_)) { let x = crate::nd::item(self, v)?; return self.construct(c, &[x], NO_KW) } } if self.dunder(v, s::__index__).is_some() { return Ok(Val::float(self.index(v)? as f64)) } let t = self.type_name(v); return self.type_err(format!("float() argument must be a string or a real number, not '{t}'")) }
                    },
                }
            }
            Bt::Str => {
                self.arity("str", a, 0, 3, kw, &[s::encoding, s::errors, s::object])?;
                let Some(v) = a.first().or_else(|| kw_get(kw, s::object)) else { return Ok(Val::str("")) };
                let enc = a.get(1).or_else(|| kw_get(kw, s::encoding));
                let errs = a.get(2).or_else(|| kw_get(kw, s::errors));
                if enc.is_some() || errs.is_some() {
                    for (v, what) in [(enc, "encoding"), (errs, "errors")] { if let Some(v) = v.filter(|v| v.as_str().is_none()) { let t = self.type_name(v); return self.type_err(format!("str() argument '{what}' must be str, not {t}")) } }
                    let Some(b) = self.bytes_of(v) else { let t = self.type_name(v); return self.type_err(if v.as_str().is_some() { "decoding str is not supported".to_string() } else { format!("decoding to str: need a bytes-like object, {t} found") }) };
                    let e = match enc { Some(e) => self.want_str(e, "encoding")?.s.clone(), None => "utf-8".into() };
                    let r = match errs { Some(e) => self.want_str(e, "errors")?.s.clone(), None => "strict".into() };
                    return crate::types::decode(self, &b, &e, &r);
                }
                Val::Str(self.str(v)?)
            }
            Bt::MemoryView => {
                let (a, kw) = self.lead(&name, a, kw, &[s::object])?;
                self.arity(&name, &a, 1, 1, &kw, &[])?;
                let v = a[0].base();
                let view = |base: Val, len: usize| MemView { base, start: 0, len, step: 1, released: Default::default() };
                let m = match v {
                    Val::Bytes(b) => view(v.clone(), b.len()),
                    Val::Other(o) if matches!(o.o, Other::ByteArray(_)) => view(v.clone(), self.len(v)?),
                    Val::Other(o) if matches!(o.o, Other::Memory(_)) => { let Other::Memory(m) = &o.o else { return self.type_err("memoryview") }; m.clone() }
                    _ => match self.bytes_of(v) {
                        Some(b) => { self.room(b.len())?; let n = b.len(); view(Val::bytes(b), n) }
                        None => { let t = self.type_name(v); return self.type_err(format!("memoryview: a bytes-like object is required, not '{t}'")) }
                    },
                };
                Val::other(Other::Memory(m))
            }
            Bt::Bytes | Bt::ByteArray => {
                self.arity(&name, a, 0, 3, kw, &[s::encoding, s::errors, s::source])?;
                let v = a.first().or_else(|| kw_get(kw, s::source));
                let b = match v {
                    None => vec![],
                    Some(v) if v.as_str().is_some() => {
                        let enc = a.get(1).or_else(|| kw_get(kw, s::encoding));
                        let Some(enc) = enc else { return self.type_err("string argument without an encoding") };
                        let mut args = vec![enc.clone()];
                        if let Some(e) = a.get(2).or_else(|| kw_get(kw, s::errors)) { args.push(e.clone()) }
                        let r = self.call_native_method(v.base(), s::encode, &args, NO_KW)?;
                        self.bytes_of(&r).unwrap_or_default()
                    }
                    Some(_) if a.len() > 1 || kw_get(kw, s::encoding).is_some() => return self.type_err("encoding without a string argument"),
                    Some(_) if kw_get(kw, s::errors).is_some() => return self.type_err("errors without a string argument"),
                    Some(v) => match self.bytes_of(v) {
                        Some(b) => { self.room(b.len())?; b }
                        None => {
                            if let Some(r) = self.call_dunder(v, s::__bytes__, &[])? { if c.native == Bt::Bytes { return Ok(r) } self.bytes_of(&r).unwrap_or_default() }
                            else if v.num().is_some_and(|n| !matches!(n, Num::F(_))) || self.dunder(v, s::__index__).is_some() { let n = self.index(v)?; if n < 0 { return self.value_err("negative count") } self.room(crate::val::us(n))?; vec![0; n as usize] }
                            else if !self.is_iterable(v) { let t = self.type_name(v); return self.type_err(format!("cannot convert '{t}' object to {name}")) }
                            else { self.byte_list(v)? }
                        }
                    },
                };
                if c.native == Bt::Bytes { Val::bytes(b) } else { Val::other(Other::ByteArray(b.into())) }
            }
            Bt::List => { one(self)?; let xs = match a.first() { Some(v) => self.collect(v)?, None => vec![] }; let l = ListObj::new(vec![]); for x in &xs { if x.nests() { l.note(x); break } } *l.v.borrow_mut() = xs; Val::List(l) }
            Bt::Tuple => { one(self)?; match a.first() { Some(v @ Val::Tuple(_)) => v.clone(), Some(v) => Val::tuple(self.collect(v)?), None => Val::tuple(vec![]) } }
            Bt::Dict => {
                self.arity("dict", a, 0, 1, &[], &[])?;
                let d = DictObj::new(Table::default());
                if let Some(v) = a.first() { self.dict_update(&d, v)? }
                for (k, v) in kw { let k = self.name_val(*k); self.dict_set(&d, k, v.clone())? }
                Val::Dict(d)
            }
            Bt::DefaultDict => {
                let f = a.first().cloned().unwrap_or(Val::None);
                if !f.is_none() && !callable(self, &f) { return self.type_err("first argument must be callable or None") }
                let d = DictObj::with_factory(Table::default(), if f.is_none() { None } else { Some(f) });
                if let Some(v) = a.get(1) { self.dict_update(&d, v)? }
                for (k, v) in kw { let k = self.name_val(*k); self.dict_set(&d, k, v.clone())? }
                Val::Dict(d)
            }
            Bt::Set | Bt::FrozenSet => {
                one(self)?;
                let frozen = c.native == Bt::FrozenSet;
                if let (true, Some(v @ Val::Set(x))) = (frozen, a.first()) { if x.frozen { return Ok(v.clone()) } }
                let o = SetObj::new(SetTable::default(), frozen);
                if let Some(v) = a.first() { self.set_update(&o, v)? }
                Val::Set(o)
            }
            Bt::Range => {
                self.arity("range", a, 1, 3, kw, &[])?;
                let mut v = vec![];
                for x in a { v.push(self.index(x)?) }
                let (x, y, z) = match v[..] { [n] => (0, n, 1), [x, y] => (x, y, 1), [x, y, z] => (x, y, z), _ => (0, 0, 1) };
                if z == 0 { return self.value_err("range() arg 3 must not be zero") }
                Val::Range(Rc::new(RangeObj { start: x, stop: y, step: z }))
            }
            Bt::Slice => { self.arity("slice", a, 1, 3, kw, &[])?; let g = |i: usize| a.get(i).cloned().unwrap_or(Val::None); let (x, y, z) = if a.len() == 1 { (Val::None, g(0), Val::None) } else { (g(0), g(1), g(2)) }; Val::Slice(Rc::new(SliceObj { a: x, b: y, c: z })) }
            Bt::Property => {
                self.arity("property", a, 0, 4, kw, &[s::fget, s::fset, s::fdel, s::doc])?;
                let g = |i: usize, n: Sym| a.get(i).or_else(|| kw_get(kw, n)).cloned().unwrap_or(Val::None);
                Val::other(Other::Property { get: g(0, s::fget), set: g(1, s::fset), del: g(2, s::fdel), doc: RefCell::new(g(3, s::doc)) })
            }
            Bt::StaticMethod => { self.arity(&name, a, 1, 1, kw, &[])?; Val::other(Other::Static(a[0].clone())) }
            Bt::ClassMethod => { self.arity(&name, a, 1, 1, kw, &[])?; Val::other(Other::ClassM(a[0].clone())) }
            Bt::Super => {
                let [Val::Class(cls), me] = a else {
                    if let [x, ..] = a { if !matches!(x, Val::Class(_)) { let t = self.type_name(x); return self.type_err(format!("super() argument 1 must be a type, not {t}")) } }
                    return self.err(s::RuntimeError, "super(): no arguments");
                };
                let ty = match me { Val::Class(k) if k.is_sub(cls) => k.clone(), m => self.class_of(m) };
                if !ty.is_sub(cls) { 
                    let it = match me { Val::Class(k) => format!("type {}", self.class_name(k)), m => format!("instance of {}", self.type_name(m)) };
                    let t = format!("super(type, obj): obj ({it}) is not an instance or subtype of type ({}).", self.class_name(cls));
                    return self.type_err(t);
                }
                Val::other(Other::Super { cls: cls.clone(), me: me.clone(), ty })
            }
            Bt::Deque => {
                self.arity("deque", a, 0, 2, kw, &[s::iterable, s::maxlen])?;
                let max = match a.get(1).or_else(|| kw_get(kw, s::maxlen)) { Some(v) if !v.is_none() => { let n = self.index(v)?; if n < 0 { return self.value_err("maxlen must be non-negative") } Some(n as usize) } _ => None };
                let o = OtherObj::new(Other::Deque(RefCell::new(VecDeque::new()), max));
                if let Some(v) = a.first().or_else(|| kw_get(kw, s::iterable)) { let it = self.iter(v)?; while let Some(x) = self.next(&it)? { self.tick(1)?; crate::types::deque_push(&o, x, false) } }
                Val::Other(o)
            }
            Bt::Enumerate => { let (a, kw) = self.lead("enumerate", a, kw, &[s::iterable, s::start])?; let (a, kw) = (&a[..], &kw[..]); self.arity("enumerate", a, 1, 2, kw, &[s::start])?; let st = match a.get(1).or_else(|| kw_get(kw, s::start)) { Some(v) => match v.small() { Some(n) => Ok(n), None => { let b = self.int_value(v)?; b.to_i64().ok_or(b) } }, None => Ok(0) }; let it = self.iter(&a[0])?; Val::iter(match st { Ok(n) => It::Enumerate(it, n), Err(b) => It::EnumBig(it, b) }) }
            Bt::Zip => { if let Some(k) = kw.iter().find(|k| k.0 != s::strict) { let t = format!("zip() got an unexpected keyword argument '{}'", self.nm(k.0)); return self.type_err(t) } let strict = match kw_get(kw, s::strict) { Some(v) => self.truth(v)?, None => false }; let mut its = vec![]; for x in a { its.push(self.iter(x)?) } Val::iter(It::Zip(its, strict)) }
            Bt::Map => { if a.len() < 2 { return self.type_err("map() must have at least two arguments.") } let mut its = vec![]; for x in &a[1..] { its.push(self.iter(x)?) } Val::iter(It::Map(a[0].clone(), its)) }
            Bt::Filter => { self.arity("filter", a, 2, 2, kw, &[])?; let it = self.iter(&a[1])?; Val::iter(It::Filter(a[0].clone(), it)) }
            Bt::Reversed => return reversed(self, a, kw),
            Bt::MapProxy => { self.arity("mappingproxy", a, 1, 1, kw, &[])?; if matches!(a[0].base(), Val::List(_) | Val::Tuple(_)) || !self.has_method(&a[0], s::__getitem__) { let t = self.type_name(&a[0]); return self.type_err(format!("mappingproxy() argument must be a mapping, not {t}")) } Val::other(Other::Proxy(a[0].clone())) }
            Bt::Alias => { self.arity("GenericAlias", a, 2, 2, kw, &[])?; Val::other(Other::Alias { origin: a[0].clone(), args: if let Val::Tuple(t) = &a[1] { t.v.clone() } else { vec![a[1].clone()] } }) }
            Bt::None => Val::None, Bt::NotImpl => Val::NotImpl, Bt::Ellipsis => Val::Ellipsis,
            Bt::Method => { self.arity("method", a, 2, 2, kw, &[])?; Val::Bound(Rc::new(BoundObj { f: a[0].clone(), me: a[1].clone() })) }
            Bt::Cell => Val::Cell(CellObj::new(a.first().cloned().unwrap_or_default())),
            Bt::Module => { let n = self.want_str(a.first().unwrap_or(&Val::None), "module name")?; let i = self.new_module(&n.s); let doc = a.get(1).cloned().unwrap_or(Val::None); self.st.mods[i as usize].set(s::__doc__, doc); Val::Module(i as u64) }
            Bt::StringIO => {
                self.arity("StringIO", a, 0, 2, kw, &[s::initial_value, s::newline])?;
                let t = match a.first().or_else(|| kw_get(kw, s::initial_value)) { Some(v) if !v.is_none() => match v.as_str() { Some(t) => t.s.clone(), None => { let t = self.type_name(v); return self.type_err(format!("initial_value must be str or None, not {t}")) } }, _ => String::new() };
                let nl = match a.get(1).or_else(|| kw_get(kw, s::newline)) { None => 0, Some(Val::None) => 2, Some(v) => { let v = self.want_str(v, "newline")?; (v.s.is_empty()) as u8 } };
                let t = if nl == 2 { t.replace("\r\n", "\n").replace('\r', "\n") } else { t };
                Val::other(Other::StringIO(RefCell::new((t, 0, false, nl))))
            }
            Bt::BytesIO => { self.arity("BytesIO", a, 0, 1, kw, &[s::initial_bytes])?; let b = match a.first() { Some(v) if !v.is_none() => match self.bytes_of(v) { Some(b) => b, None => { let t = self.type_name(v); return self.type_err(format!("a bytes-like object is required, not '{t}'")) } }, _ => vec![] }; Val::other(Other::BytesIO(RefCell::new((b, 0, false)))) }
            Bt::Partial => {
                let Some((f, rest)) = a.split_first() else { return self.type_err("type 'partial' takes at least one argument") };
                if !callable(self, f) { return self.type_err("the first argument must be callable") }
                let (mut g, mut args, mut kws) = (f.clone(), rest.to_vec(), kw.to_vec());
                if let Val::Other(o) = f { if let Other::Partial { f, args: a0, kw: k0, .. } = &o.o { g = f.clone(); args = a0.iter().cloned().chain(args).collect(); let mut k: Vec<(Sym, Val)> = k0.iter().filter(|x| !kws.iter().any(|y| y.0 == x.0)).cloned().collect(); k.extend(kws); kws = k } }
                let o = OtherObj::new(Other::Partial { f: g, args, kw: kws, attrs: RefCell::default() });
                Val::Other(o)
            }
            Bt::ItemGetter => { if a.is_empty() { return self.type_err("itemgetter expected 1 argument, got 0") } Val::other(Other::ItemGetter(a.to_vec())) }
            Bt::AttrGetter => { let mut v = vec![]; for x in a { let Some(t) = x.as_str() else { return self.type_err("attribute name must be a string") }; v.push(t.s.clone()) } Val::other(Other::AttrGetter(v)) }
            Bt::Rng => return crate::mods::new_rng(self, a),
            Bt::WeakRef => match a.first() { Some(Val::Inst(i)) => Val::other(Other::WeakRef(Rc::downgrade(i))), Some(v @ (Val::Func(_) | Val::Class(_) | Val::Bound(_) | Val::Other(_) | Val::Gen(_) | Val::Set(_))) => Val::other(Other::Partial { f: crate::builtins::native_func("operator", "_same").unwrap_or(Val::None), args: vec![v.clone()], kw: vec![], attrs: RefCell::default() }), v => { let t = self.type_name(v.unwrap_or(&Val::None)); return self.type_err(format!("cannot create weak reference to '{t}' object")) } },
            Bt::Handle => { let n = self.want_str(a.first().unwrap_or(&Val::None), "name")?; let n = self.st.names.sym(&n.s); Val::other(Other::TypeVar(n)) }
            Bt::Nd | Bt::Dtype => return crate::nd::construct(self, c.native, a, kw),
            _ => { return self.type_err(format!("cannot create '{name}' instances")) }
        })
    }

    /// Call a native object that is not a function.
    pub fn call_other(&mut self, o: &Rc<OtherObj>, me: &Val, a: &[Val], kw: Kw) -> R<Val> {
        match &o.o {
            Other::Static(f) => { let f = f.clone(); self.nested(|vm| vm.call(&f, a, kw)) }
            Other::Partial { f, args, kw: k0, .. } => {
                let mut v = args.clone();
                v.extend_from_slice(a);
                let mut k: Vec<(Sym, Val)> = k0.iter().filter(|x| !kw.iter().any(|y| y.0 == x.0)).cloned().collect();
                k.extend_from_slice(kw);
                let f = f.clone();
                self.nested(|vm| vm.call(&f, &v, &k))
            }
            Other::Lru { f, max, map, hits, misses, typed, .. } => {
                if *max == Some(0) { misses.set(misses.get() + 1); let f = f.clone(); return self.nested(|vm| vm.call(&f, a, kw)) }
                let key = match (a, kw, typed) {
                    ([k @ (Val::Int(_) | Val::Str(_))], [], false) => k.clone(),
                    _ => {
                        let mut v = a.to_vec();
                        if !kw.is_empty() { v.push(Val::Ellipsis); for (k, x) in kw { v.push(self.name_val(*k)); v.push(x.clone()) } }
                        if *typed { for x in a { v.push(Val::Class(self.class_of(x))) } }
                        Val::tuple(v)
                    }
                };
                let h = self.hash(&key)?;
                if let Some(i) = self.dict_pos(map, h, &key)? {
                    hits.set(hits.get() + 1);
                    if max.is_some() { let (k, v) = map.d.borrow_mut().remove(i); map.d.borrow_mut().push(h, k, v.clone()); return Ok(v) }
                    let v = map.d.borrow().e[i].v.clone();
                    return Ok(v);
                }
                misses.set(misses.get() + 1);
                let f = f.clone();
                let v = self.nested(|vm| vm.call(&f, a, kw))?;
                if v.nests() { o.note(&v) }
                map.note(&v);
                if self.dict_pos(map, h, &key)?.is_none() {
                    if let Some(m) = max { let full = map.d.borrow().live >= *m; if full { let i = map.d.borrow().next(0); if let Some(i) = i { let old = map.d.borrow_mut().remove(i); drop(old) } } }
                    map.d.borrow_mut().push(h, key, v.clone());
                }
                Ok(v)
            }
            Other::ItemGetter(k) => { self.arity("itemgetter", a, 1, 1, kw, &[])?; let k = k.clone(); if let [k] = &k[..] { return self.getitem(&a[0], k) } let mut v = vec![]; for x in &k { v.push(self.getitem(&a[0], x)?) } Ok(Val::tuple(v)) }
            Other::AttrGetter(names) => {
                self.arity("attrgetter", a, 1, 1, kw, &[])?;
                let mut out = vec![];
                for n in names.clone() { let mut v = a[0].clone(); for p in n.split('.') { let p = self.sym(p); v = self.getattr(&v, p)? } out.push(v) }
                Ok(if out.len() == 1 { out.remove(0) } else { Val::tuple(out) })
            }
            Other::MethodCaller(n, args, k) => { self.arity("methodcaller", a, 1, 1, kw, &[])?; let (n, args, k) = (*n, args.clone(), k.clone()); self.call_method(&a[0], n, &args, &k) }
            Other::Alias { origin, .. } => { let g = origin.clone(); self.nested(|vm| vm.call(&g, a, kw)) }
            Other::WeakRef(w) => Ok(w.upgrade().map_or(Val::None, Val::Inst)),
            Other::TypeVar(_) if a.len() == 1 => Ok(a[0].clone()),
            _ => { let t = self.type_name(me); self.type_err(format!("'{t}' object is not callable")) }
        }
    }
}

// -------------------------------------------------------------------------------- code and frames

pub fn code_attr(vm: &mut Vm, c: &Rc<CodeRt>, n: Sym) -> Option<Val> {
    let k = c.code();
    let np = (k.npos + k.nkwonly) as usize + k.vararg as usize + k.kwarg as usize;
    Some(match n {
        s::co_name | s::__name__ => Val::string(vm.nm(k.name).to_string()),
        s::co_qualname => Val::str(&k.qualname),
        s::co_argcount => Val::Int(k.npos as i64), s::co_kwonlyargcount => Val::Int(k.nkwonly as i64), s::co_posonlyargcount => Val::Int(k.npos_only as i64),
        s::co_varnames => { let mut v: Vec<Sym> = k.params[..np.min(k.params.len())].to_vec(); let mut ls = k.locals.clone(); ls.sort_by_key(|l| l.0); for l in ls { if !v.contains(&l.1) { v.push(l.1) } } let v = v.into_iter().map(|n| vm.name_val(n)).collect(); Val::tuple(v) }
        s::co_nlocals => Val::Int(k.locals.len() as i64),
        s::co_consts => Val::tuple(c.consts.to_vec()),
        s::co_flags => Val::Int(3 | (k.vararg as i64) << 2 | (k.kwarg as i64) << 3 | (k.is_gen as i64) << 5 | (k.is_async as i64) << 7),
        s::co_filename => Val::string(if c.module == 0 { "main.py".into() } else { format!("{}.py", vm.st.mods[c.module as usize].name) }),
        s::co_firstlineno if k.line > 0 => Val::Int(k.line as i64),
        s::co_firstlineno | s::f_lineno => Val::Int(k.lines.first().map_or(1, |l| l.0 as i64)),
        s::f_code => Val::other(Other::Code(c.clone())), s::f_back => Val::None, s::f_globals => Val::Dict(vm.globals_dict(c.module)), s::f_locals => Val::dict(Table::default()),
        _ => return None,
    })
}
/// An attribute of the traceback of `e`, `at` frames in from the outermost one.
pub fn tb_attr(vm: &mut Vm, me: &Val, e: &Val, at: usize, n: Sym) -> R<Val> {
    let no = |vm: &mut Vm| vm.no_attr(me, n);
    let Val::Inst(i) = e else { return no(vm) };
    let Load::Exc(d) = &i.load else { return no(vm) };
    let (last, more) = { let d = d.borrow(); let k = d.tb.len().saturating_sub(at + 1); (d.tb.get(k).cloned(), k > 0) };
    let line = last.as_ref().map_or(0, |t| t.1 as i64);
    Ok(match n {
        s::tb_lineno => Val::Int(line),
        s::tb_next => if more { Val::other(Other::Traceback(e.clone(), at + 1)) } else { Val::None },
        s::tb_frame => {
            let Some((name, _, module)) = last else { return Ok(Val::None) };
            let f = crate::mods::import_name(vm, "_frames", "frame")?;
            let file = vm.st.file_of(module);
            vm.call(&f, &[Val::Str(name), Val::string(file), Val::Int(line)], NO_KW)?
        }
        _ => return no(vm),
    })
}

/// A `SyntaxError` for `src`.
pub fn syntax_error(vm: &mut Vm, e: crate::lex::SynErr, src: &str) -> Box<Er> {
    let line = src.lines().nth((e.line as usize).saturating_sub(1)).unwrap_or("").to_string();
    let x = vm.exc(crate::obj::class_sym(e.kind).unwrap_or(s::SyntaxError), vec![Val::str(&e.msg), Val::tuple(vec![Val::str("<string>"), Val::Int(e.line as i64), Val::Int(e.col as i64), Val::string(line.clone())])]);
    if let Val::Inst(i) = &x {
        vm.set_own(i, s::lineno, Val::Int(e.line as i64));
        vm.set_own(i, s::offset, Val::Int(e.col as i64));
        vm.set_own(i, s::filename, Val::str("<string>"));
        vm.set_own(i, s::text, Val::string(line));
    }
    Box::new(Er::Exc(x))
}

/// The names that `global` statements in this text declare.
fn global_names(b: &[crate::ast::S], out: &mut std::collections::HashSet<Sym>) {
    use crate::ast::Sk;
    for x in b {
        match &x.k {
            Sk::Global(ns) => out.extend(ns.iter().copied()),
            Sk::If(arms, o) => { for a in arms { global_names(&a.1, out) } global_names(o, out) }
            Sk::While(_, b, o) | Sk::For { body: b, orelse: o, .. } => { global_names(b, out); global_names(o, out) }
            Sk::Def(f) => global_names(&f.body, out),
            Sk::Class(c) => global_names(&c.body, out),
            Sk::Try { body, handlers, orelse, fin, .. } => { for b in [body, orelse, fin].into_iter().chain(handlers.iter().map(|h| &h.body)) { global_names(b, out) } }
            Sk::With(_, b, _) => global_names(b, out),
            Sk::Match(_, cs) => for c in cs { global_names(&c.body, out) },
            _ => {}
        }
    }
}
/// `eval` / `exec`.
fn run_text(vm: &mut Vm, a: &[Val], kw: Kw, eval: bool) -> R<Val> {
    let name = if eval { "eval" } else { "exec" };
    vm.arity(name, a, 1, 3, kw, &[s::globals, s::locals])?;
    let src = match &a[0] {
        Val::Other(o) => match &o.o { Other::Source(t, _) => t.s.clone(), Other::Code(c) => { let c = c.clone(); return vm.nested(|vm| vm.exec_unit(c, None)) } _ => return vm.type_err(format!("{name}() arg 1 must be a string, bytes or code object")) },
        v => match v.as_str().map(|t| t.s.clone()).or_else(|| vm.bytes_of(v).map(|b| String::from_utf8_lossy(&b).into_owned())) { Some(t) => t, None => return vm.type_err(format!("{name}() arg 1 must be a string, bytes or code object")) },
    };
    let g = a.get(1).or_else(|| kw_get(kw, s::globals)).filter(|v| !v.is_none()).cloned();
    let l = a.get(2).or_else(|| kw_get(kw, s::locals)).filter(|v| !v.is_none()).cloned();
    let home = vm.st.cur_mod;
    let frame = vm.st.cur_locals.clone();
    vm.tick(200 + src.len() as u64 * 4)?;
    let g = match g { Some(g) => match g.base() { Val::Dict(d) => Some(d.clone()), _ => { let t = vm.type_name(&g); return vm.type_err(format!("globals must be a dict, not {t}")) } }, None => None };
    let l = match l { Some(l) => match l.base() { Val::Dict(d) => Some(d.clone()), _ => return vm.type_err("locals must be a mapping") }, None => None };
    // at module level without namespaces the code runs in the module itself
    let at_top = match (&frame, &vm.st.mods[home as usize].dict) { (Some(f), Some(d)) => Rc::ptr_eq(f, d), _ => false };
    let own_locals = if g.is_none() && l.is_none() && !at_top { frame } else { None };
    let l = match (&g, l) { (Some(g), Some(l)) if Rc::ptr_eq(g, &l) => None, (_, l) => l.or(own_locals) };
    let m = if g.is_none() && l.is_none() { home } else { vm.dict_module(&g, &l, home)? };
    let src = if eval { src.trim_start_matches([' ', '\t']).to_string() } else { src };
    let mut declared = std::collections::HashSet::new();
    let unit = {
        let names = &mut vm.st.names;
        let body = if eval { crate::parse::parse_expression(&src, names).map(|e| { let (line, col) = (e.line, e.col); vec![crate::ast::S { k: crate::ast::Sk::Expr(e), line, col }] }) } else { crate::parse::parse_module(&src, names) };
        let globals = vm.st.mods[m as usize].names.clone();
        if let Ok(b) = &body { if l.is_some() { global_names(b, &mut declared) } }
        body.and_then(|b| crate::comp::compile(&b, &mut vm.st.names, globals, crate::comp::Opts { capture: eval, ..Default::default() }))
    };
    let unit = match unit { Ok(u) => u, Err(e) => return Err(syntax_error(vm, e, &src)) };
    let code = vm.bind_unit(std::sync::Arc::new(unit), m);
    let keep = std::mem::take(&mut vm.st.result);
    let r = vm.nested(|vm| vm.exec_unit(code, None));
    let v = std::mem::replace(&mut vm.st.result, keep);
    if m != home || g.is_some() || l.is_some() { vm.sync_dicts(m, &g, &l, &declared, home) }
    r?;
    Ok(if eval { if v.unbound() { Val::None } else { v } } else { Val::None })
}

impl Vm<'_> {
    pub fn new_module(&mut self, name: &str) -> u32 {
        // the Python half of a native module goes by the module's own name
        let name = crate::mods::public_name(name);
        self.st.mods.push(Module { name: name.to_string(), ..Default::default() });
        self.st.mods.len() as u32 - 1
    }
    /// The module that stands for a namespace dict given to `exec`.
    fn dict_module(&mut self, g: &Option<Rc<DictObj>>, l: &Option<Rc<DictObj>>, home: u32) -> R<u32> {
        let m = match g {
            Some(g) => match self.st.mods.iter().position(|m| m.dict.as_ref().is_some_and(|d| Rc::ptr_eq(d, g))) { Some(i) => i as u32, None => { let m = self.new_module("builtins"); self.st.mods[m as usize].dict = Some(g.clone()); m } },
            None => { let m = self.new_module("__main__"); let list: Vec<(Sym, Val)> = { let h = &self.st.mods[home as usize]; h.names.iter().copied().zip(h.g.iter().cloned()).collect() }; for (n, v) in list { if !v.unbound() { self.st.mods[m as usize].set(n, v) } } m }
        };
        if let Some(d) = &self.st.mods[m as usize].dict { d.names.set(true) }
        for d in [g, l].into_iter().flatten() {
            let es: Vec<(Val, Val)> = d.d.borrow().iter().map(|e| (e.k.clone(), e.v.clone())).collect();
            self.tick(es.len() as u64)?;
            for (k, v) in es { if let Some(t) = k.as_str() { let n = self.st.names.sym(&t.s); self.st.mods[m as usize].set(n, v) } }
        }
        Ok(m)
    }
    /// Copy names back into the dicts after `exec`.
    /// (`declared`: the names the text calls `global`.)
    fn sync_dicts(&mut self, m: u32, g: &Option<Rc<DictObj>>, l: &Option<Rc<DictObj>>, declared: &std::collections::HashSet<Sym>, home: u32) {
        let list: Vec<(Sym, Val)> = { let h = &self.st.mods[m as usize]; h.names.iter().copied().zip(h.g.iter().cloned()).collect() };
        if let (Some(g), None) = (g, l) { if g.d.borrow().get_str("__builtins__").is_none() { g.d.borrow_mut().set_str("__builtins__", Val::dict(Table::default())) } }
        for (n, v) in list {
            let k = self.name_str(n);
            let same = |d: &Rc<DictObj>| d.d.borrow().get_str(&k.s).map(|x| x.is(&v));
            // a namespace without a docstring gets no `__doc__`
            if n == s::__doc__ && v.is_none() && ![g, l].into_iter().flatten().any(|d| d.d.borrow().get_str(&k.s).is_some()) { continue }
            match (g, l) {
                (None, Some(_)) if declared.contains(&n) => self.st.mods[home as usize].set(n, v),
                (Some(g), Some(_)) if declared.contains(&n) => if v.unbound() { g.d.borrow_mut().del_str(&k.s); } else { g.note(&v); g.d.borrow_mut().set_str(&k.s, v.clone()) },
                (Some(g), None) | (None, Some(g)) => if v.unbound() { g.d.borrow_mut().del_str(&k.s); } else if same(g) != Some(true) { g.note(&v); g.d.borrow_mut().set_str(&k.s, v.clone()) },
                (Some(g), Some(l)) => if !v.unbound() && same(l) != Some(true) && same(g) != Some(true) { l.note(&v); l.d.borrow_mut().set_str(&k.s, v.clone()) },
                _ => {}
            }
        }
    }
}

/// Make a fresh `lru_cache` wrapper.
pub fn lru(f: Val, max: Option<usize>, typed: bool) -> Val {
    let o = OtherObj::new(Other::Lru { f: f.clone(), max, typed, map: DictObj::new(Table::default()), hits: Cell::new(0), misses: Cell::new(0), attrs: DictObj::new(Table::default()) });
    o.note(&f);
    Val::Other(o)
}
#[allow(dead_code)]
fn unused(_: UnOp) { let _ = (bt(&Val::None), bt_class(Bt::None), known("")); }

/// `sys.exit(None)` raises `SystemExit` with no arguments.
pub fn system_exit(vm: &mut Vm, a: &[Val]) -> Box<Er> {
    let args = match a { [Val::None] => vec![], [Val::Tuple(t)] => t.iter().cloned().collect(), _ => a.to_vec() };
    Box::new(Er::Exc(vm.exc(s::SystemExit, args)))
}
