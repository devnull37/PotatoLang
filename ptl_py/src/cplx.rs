//! Complex numbers.
use crate::ast::{BinOp, UnOp};
use crate::numfmt;
use crate::sym::s;
use crate::val::*;
use crate::vm::*;

pub type C = (f64, f64);

pub fn new(re: f64, im: f64) -> Val { Val::other(Other::Complex(re, im)) }
/// The value as a complex number, for complex numbers and real numbers.
pub fn get(vm: &mut Vm, v: &Val) -> R<Option<C>> {
    Ok(match v.base() {
        Val::Other(o) => match o.o { Other::Complex(a, b) => Some((a, b)), _ => None },
        b if b.num().is_some() => { let b = b.clone(); Some((vm.to_f64(&b)?, 0.0)) }
        _ => None,
    })
}
pub fn is(v: &Val) -> Option<C> { match v { Val::Other(o) => match o.o { Other::Complex(a, b) => Some((a, b)), _ => None }, _ => None } }

fn part(f: f64) -> String { let t = numfmt::float_repr(f); t.strip_suffix(".0").map_or(t.clone(), str::to_string) }
fn signed(f: f64) -> String { let t = part(f); if t.starts_with('-') { t } else { format!("+{t}") } }
pub fn repr((a, b): C) -> String {
    if a == 0.0 && !a.is_sign_negative() { format!("{}j", part(b)) } else { format!("({}{}j)", part(a), signed(b)) }
}
pub fn hash((a, b): C) -> i64 {
    let h = |f: f64| if f.is_nan() { 0 } else { numfmt::float_hash(f) };
    let r = h(a).wrapping_add(h(b).wrapping_mul(1000003));
    if r == -1 { -2 } else { r }
}
fn mul(x: C, y: C) -> C { (x.0 * y.0 - x.1 * y.1, x.0 * y.1 + x.1 * y.0) }
fn div(a: C, b: C) -> Option<C> {
    let (x, y) = (b.0.abs(), b.1.abs());
    if x >= y {
        if x == 0.0 { return None }
        let r = b.1 / b.0;
        let d = b.0 + b.1 * r;
        Some(((a.0 + a.1 * r) / d, (a.1 - a.0 * r) / d))
    } else {
        let r = b.0 / b.1;
        let d = b.0 * r + b.1;
        Some(((a.0 * r + a.1) / d, (a.1 * r - a.0) / d))
    }
}
/// `x ** y`; `None` for zero to a negative or complex power.
pub fn pow(x: C, y: C) -> Option<C> {
    if y == (0.0, 0.0) { return Some((1.0, 0.0)) }
    if x == (0.0, 0.0) { return if y.1 != 0.0 || y.0 < 0.0 { None } else { Some((0.0, 0.0)) } }
    if y.1 == 0.0 && y.0.fract() == 0.0 && y.0.abs() <= 100.0 {
        let n = y.0.abs() as u32;
        let (mut r, mut p, mut mask) = ((1.0, 0.0), x, 1u32);
        while mask <= n { if n & mask != 0 { r = mul(r, p) } mask <<= 1; p = mul(p, p) }
        return if y.0 > 0.0 { Some(r) } else { div((1.0, 0.0), r) };
    }
    let (v, at) = (x.0.hypot(x.1), x.1.atan2(x.0));
    let (mut len, mut phase) = (v.powf(y.0), at * y.0);
    if y.1 != 0.0 { len *= (-at * y.1).exp(); phase += y.1 * v.ln() }
    Some((len * phase.cos(), len * phase.sin()))
}
pub fn binop(vm: &mut Vm, op: BinOp, a: &Val, b: &Val) -> R<Option<Val>> {
    if !matches!(op, BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Pow) { return Ok(None) }
    let (Some(x), Some(y)) = (get(vm, a)?, get(vm, b)?) else { return Ok(None) };
    let r = match op {
        BinOp::Add => (x.0 + y.0, x.1 + y.1),
        BinOp::Sub => (x.0 - y.0, x.1 - y.1),
        BinOp::Mul => mul(x, y),
        BinOp::Div => match div(x, y) { Some(r) => r, None => return vm.err(s::ZeroDivisionError, "complex division by zero") },
        _ => match pow(x, y) {
            Some(r) if (r.0.is_infinite() || r.1.is_infinite()) && x.0.is_finite() && x.1.is_finite() && y.0.is_finite() && y.1.is_finite() => return vm.err(s::OverflowError, "complex exponentiation"),
            Some(r) => r,
            None => return vm.err(s::ZeroDivisionError, "0.0 to a negative or complex power"),
        },
    };
    Ok(Some(new(r.0, r.1)))
}
pub fn unary(op: UnOp, (a, b): C) -> Option<Val> { match op { UnOp::Neg => Some(new(-a, -b)), UnOp::Pos => Some(new(a, b)), _ => None } }

/// `complex(text)`.
fn parse(t: &str) -> Option<C> {
    let t = t.trim();
    let t = match t.strip_prefix('(') { Some(r) => r.strip_suffix(')')?.trim(), None => t };
    if t.is_empty() || t.contains(char::is_whitespace) { return None }
    let num = |p: &str| -> Option<f64> { match p { "" | "+" => Some(1.0), "-" => Some(-1.0), p => numfmt::parse_float(p) } };
    let Some(body) = t.strip_suffix(['j', 'J']) else { return Some((numfmt::parse_float(t)?, 0.0)) };
    let b = body.as_bytes();
    let cut = (1..b.len()).rev().find(|&i| matches!(b[i], b'+' | b'-') && !matches!(b[i - 1], b'e' | b'E'));
    match cut { Some(i) => Some((numfmt::parse_float(&body[..i])?, num(&body[i..])?)), None => Some((0.0, num(body)?)) }
}
pub fn construct(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    vm.arity("complex", a, 0, 2, kw, &[s::real, s::imag])?;
    let re = a.first().or_else(|| kw_get(kw, s::real)).cloned();
    let im = a.get(1).or_else(|| kw_get(kw, s::imag)).cloned();
    if let Some(Val::Str(t)) = re.as_ref().map(|v| v.base()) {
        if im.is_some() { return vm.type_err("complex() can't take second arg if first is a string") }
        return match parse(&t.s) { Some(c) => Ok(new(c.0, c.1)), None => vm.value_err("complex() arg is a malformed string") };
    }
    if let Some(Val::Str(_)) = im.as_ref().map(|v| v.base()) { return vm.type_err("complex() second arg can't be a string") }
    let mut one = |v: Option<Val>, which: &str| -> R<C> {
        let Some(v) = v else { return Ok((0.0, 0.0)) };
        if let Val::Inst(_) = &v { if which == "first" { if let Some(r) = vm.call_dunder(&v, s::__complex__, &[])? { if let Some(c) = is(r.base()) { return Ok(c) } } } }
        if let Some(c) = get(vm, &v)? { return Ok(c) }
        if vm.dunder(&v, s::__float__).is_some() || vm.dunder(&v, s::__index__).is_some() { return Ok((vm.to_f64(&v)?, 0.0)) }
        let t = vm.type_name(&v);
        vm.type_err(if which == "first" { format!("complex() first argument must be a string or a number, not '{t}'") } else { format!("complex() second argument must be a number, not '{t}'") })
    };
    let has_im = im.is_some();
    let (x, y) = (one(re, "first")?, one(im, "second")?);
    Ok(if has_im { new(if y.1 == 0.0 { x.0 } else { x.0 - y.1 }, if x.1 == 0.0 { y.0 } else { x.1 + y.0 }) } else { new(x.0, x.1) })
}
pub fn method(vm: &mut Vm, me: &Val, (a, b): C, n: crate::sym::Sym) -> R<Option<Val>> {
    let _ = vm;
    Ok(match n { s::conjugate => Some(new(a, -b)), s::__complex__ => Some(me.clone()), s::__abs__ => Some(Val::float(a.hypot(b))), _ => None })
}
pub fn format(vm: &mut Vm, (a, b): C, spec: &str) -> R<Val> {
    let sp = match numfmt::parse_spec_for(spec, "complex") { Ok(p) => p, Err(m) => return vm.value_err(m) };
    if !matches!(sp.ty, None | Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'n')) { let t = sp.ty.unwrap_or(' '); return vm.value_err(format!("Unknown format code '{t}' for object of type 'complex'")) }
    if sp.zero { return vm.value_err("Zero padding is not allowed in complex format specifier") }
    if sp.align == Some('=') { return vm.value_err("'=' alignment flag is not allowed in complex format specifier") }
    let bare = numfmt::Spec { width: 0, align: None, ty: sp.ty.or(sp.precision.map(|_| 'g')), ..sp.clone() };
    let plus = numfmt::Spec { sign: '+', ..bare.clone() };
    // without a type code: brackets, and no real part when it is +0
    let skip = sp.ty.is_none() && a == 0.0 && !a.is_sign_negative();
    let (Ok(mut x), Ok(mut y)) = (numfmt::format_float(a, &bare), numfmt::format_float(b, if skip { &bare } else { &plus })) else { return vm.value_err("bad format") };
    if bare.ty.is_none() { for t in [&mut x, &mut y] { if t.ends_with(".0") { t.truncate(t.len() - if sp.alt { 1 } else { 2 }) } } }
    let body = if skip { format!("{y}j") } else if sp.ty.is_none() { format!("({x}{y}j)") } else { format!("{x}{y}j") };
    match numfmt::format_str(&body, &numfmt::Spec { align: sp.align.or(Some('>')), sign: '\0', z: false, alt: false, precision: None, grouping: None, ty: None, ..sp }) { Ok(t) => Ok(Val::string(t)), Err(m) => vm.value_err(m) }
}
