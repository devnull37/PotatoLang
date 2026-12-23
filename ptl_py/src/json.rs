//! Native `json.loads` / `json.dumps` with CPython's formats and messages.
use crate::numfmt::float_repr;
use crate::sym::{s, Sym};
use crate::val::*;
use crate::vm::*;
use std::rc::Rc;

type F = fn(&mut Vm, &[Val], Kw) -> R<Val>;
pub const FUNCS: &[(&str, &str, F)] = &[
    ("json", "dumps", dumps), ("json", "loads", |vm, a, k| loads(vm, a, k, None)),
    ("json", "_raw_decode", |vm, a, k| { vm.arity("raw_decode", a, 2, 2, k, &[])?; let at = vm.index(&a[1])?; loads(vm, &a[..1], k, Some(at)) }),
    ("json", "dump", |vm, a, k| { let (a, kw) = vm.lead("dump", a, k, &[s::obj, s::fp])?; if a.len() < 2 { return vm.type_err("dump() missing 1 required positional argument: 'fp'") } let fp = a[1].clone(); let t = dumps(vm, &a[..1], &kw)?; vm.method(&fp, s::write, &[t])?; Ok(Val::None) }),
    ("json", "load", |vm, a, k| { let (a, k) = vm.lead("load", a, k, &[s::fp])?; vm.arity("load", &a[..a.len().min(1)], 1, 1, NO_KW, &[])?; let t = vm.method(&a[0], s::read, &[])?; loads(vm, &[t], &k, None) }),
];

// ------------------------------------------------------------------------------------------- write

struct Out<'a> { o: String, ascii: bool, nan: bool, skip: bool, sort: bool, indent: Option<String>, item: String, colon: String, default: Option<&'a Val>, open: Vec<usize>, hooks: usize, paid: usize, host: bool }

pub fn escape(o: &mut String, t: &str, ascii: bool) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    o.push('"');
    let (mut from, mut i) = (0, 0);
    loop {
        // (a run ends at the first byte of a char, never inside one)
        i += crate::fast::json_plain(t.as_bytes().get(i..).unwrap_or_default(), ascii);
        let Some(c) = t.get(i..).and_then(|x| x.chars().next()) else { break };
        o.push_str(&t[from..i]);
        i += c.len_utf8();
        from = i;
        match c {
            '"' => o.push_str("\\\""), '\\' => o.push_str("\\\\"), '\n' => o.push_str("\\n"), '\r' => o.push_str("\\r"), '\t' => o.push_str("\\t"), '\x08' => o.push_str("\\b"), '\x0c' => o.push_str("\\f"),
            c => for u in c.encode_utf16(&mut [0u16; 2]) { o.push_str("\\u"); for shift in [12, 8, 4, 0] { o.push(char::from(HEX[usize::from(*u >> shift & 15)])) } },
        }
    }
    o.push_str(&t[from..]);
    o.push('"');
}
fn float(vm: &mut Vm, f: f64, nan: bool) -> R<String> {
    if f.is_finite() { return Ok(float_repr(f)) }
    if !nan { return vm.value_err(format!("Out of range float values are not JSON compliant: {}", float_repr(f))) }
    Ok(if f.is_nan() { "NaN" } else if f > 0.0 { "Infinity" } else { "-Infinity" }.into())
}
fn dumps(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let (a, kw) = vm.lead("dumps", a, kw, &[s::obj])?;
    let (a, kw) = (&a[..], &kw[..]);
    vm.arity("dumps", a, 1, 1, kw, &[s::skipkeys, s::ensure_ascii, s::check_circular, s::allow_nan, s::cls, s::indent, s::separators, s::default, s::sort_keys])?;
    let has = |n: Sym| kw_get(kw, n).filter(|v| !v.is_none());
    if let Some(c) = has(s::cls) {
        let c = c.clone();
        let rest: Vec<(Sym, Val)> = kw.iter().filter(|k| k.0 != s::cls).cloned().collect();
        let e = vm.call(&c, &[], &rest)?;
        let n = vm.sym("encode");
        return vm.method(&e, n, a);
    }
    let mut flag = |n: Sym, d: bool| -> R<bool> { match kw_get(kw, n) { Some(v) => vm.truth(v), None => Ok(d) } };
    let (ascii, nan, skip, sort) = (flag(s::ensure_ascii, true)?, flag(s::allow_nan, true)?, flag(s::skipkeys, false)?, flag(s::sort_keys, false)?);
    let indent = match has(s::indent) { Some(v) => Some(match v.as_str() { Some(t) => t.s.clone(), None => { let n = vm.index(v)?.clamp(0, 10_000) as usize; " ".repeat(n) } }), None => None };
    let (item, colon) = match has(s::separators) {
        Some(v) => { let p = vm.unpack(v, 2)?; (vm.want_str(&p[0], "separator")?.s.clone(), vm.want_str(&p[1], "separator")?.s.clone()) }
        None => (if indent.is_some() { "," } else { ", " }.into(), ": ".into()),
    };
    let mut o = Out { o: String::new(), ascii, nan, skip, sort, indent, item, colon, default: has(s::default), open: vec![], hooks: 0, paid: 0, host: false };
    emit(vm, &mut o, &a[0])?;
    Ok(Val::string(o.o))
}
fn line(vm: &mut Vm, o: &mut Out, depth: usize) -> R<()> {
    if let Some(i) = &o.indent { vm.room(i.len().saturating_mul(depth))?; vm.tick(depth as u64 / 4)?; o.o.push('\n'); for _ in 0..depth { o.o.push_str(i) } }
    Ok(())
}
fn enter(vm: &mut Vm, o: &mut Out, p: usize) -> R<()> { if o.open.contains(&p) { return vm.value_err("Circular reference detected") } o.open.push(p); Ok(()) }
fn emit(vm: &mut Vm, o: &mut Out, v: &Val) -> R<()> {
    vm.tick(1)?;
    if o.o.len() > o.paid + (1 << 14) { let n = o.o.len() - o.paid; o.paid = o.o.len(); vm.room(n)? }
    let rejected = !o.host && matches!(v, Val::Inst(_)) && crate::nd::json_rejects(vm, v);
    match if rejected { v } else { v.base() } {
        Val::None => o.o.push_str("null"), Val::Bool(b) => o.o.push_str(if b.get() { "true" } else { "false" }),
        Val::Int(n) => push_int(&mut o.o, *n),
        Val::Big(b) => { let t = vm.repr(&Val::Big(b.clone()))?; o.o.push_str(&t) }
        Val::Float(f) => { let t = float(vm, f.get(), o.nan)?; o.o.push_str(&t) }
        Val::Str(t) => { vm.tick(t.s.len() as u64 / 16)?; escape(&mut o.o, &t.s, o.ascii) }
        Val::List(l) => { let l = l.clone(); enter(vm, o, Rc::as_ptr(&l) as usize)?; let r = array(vm, o, &mut |i| l.v.borrow().get(i).cloned()); o.open.pop(); return r }
        Val::Tuple(t) => { let t = t.clone(); enter(vm, o, Rc::as_ptr(&t) as usize)?; let r = array(vm, o, &mut |i| t.v.get(i).cloned()); o.open.pop(); return r }
        Val::Dict(d) => { let d = d.clone(); enter(vm, o, Rc::as_ptr(&d) as usize)?; let r = object(vm, o, &d); o.open.pop(); return r }
        Val::Other(x) if o.host && matches!(x.o, Other::Nd(_)) => { let l = vm.method(v, s::tolist, &[])?; return emit(vm, o, &l) }
        _ => {
            let Some(f) = o.default else { let t = vm.type_name(v); return vm.type_err(format!("Object of type {t} is not JSON serializable")) };
            let p = vm.id_of(v) as usize | 1 << (usize::BITS - 2);
            enter(vm, o, p)?;
            let x = vm.call1(f, v)?;
            // an entry of `open` that is no level of the output
            o.hooks += 1;
            vm.nested(|vm| emit(vm, o, &x))?;
            o.hooks -= 1;
            o.open.pop();
        }
    }
    Ok(())
}
fn array(vm: &mut Vm, o: &mut Out, get: &mut dyn FnMut(usize) -> Option<Val>) -> R<()> {
    if get(0).is_none() { o.o.push_str("[]"); return Ok(()) }
    o.o.push('[');
    let depth = o.open.len() - o.hooks;
    let mut i = 0;
    while let Some(x) = get(i) {
        if i > 0 { o.o.push_str(&o.item) }
        line(vm, o, depth)?;
        match &x { Val::Int(n) => { vm.tick(1)?; push_int(&mut o.o, *n) } x => vm.nested(|vm| emit(vm, o, x))? }
        i += 1;
    }
    line(vm, o, depth - 1)?;
    o.o.push(']');
    Ok(())
}
fn object(vm: &mut Vm, o: &mut Out, d: &Rc<DictObj>) -> R<()> {
    let mut es: Vec<(Val, Val)> = d.d.borrow().iter().map(|e| (e.k.clone(), e.v.clone())).collect();
    if es.is_empty() { o.o.push_str("{}"); return Ok(()) }
    if o.sort {
        let keys: Vec<Val> = es.iter().map(|e| e.0.clone()).collect();
        let sorted = crate::types::sort(vm, keys, None, false)?;
        let mut v = vec![];
        for k in sorted { let x = vm.dict_get(d, &k)?.unwrap_or(Val::None); v.push((k, x)) }
        es = v;
    }
    o.o.push('{');
    let depth = o.open.len() - o.hooks;
    let mut first = true;
    for (k, x) in &es {
        let text = match k.base() {
            Val::Str(_) => None,
            Val::Float(f) => Some(float(vm, f.get(), o.nan)?), Val::Bool(b) => Some(if b.get() { "true" } else { "false" }.into()), Val::None => Some("null".into()),
            b @ (Val::Int(_) | Val::Big(_)) => { let b = b.clone(); Some(vm.repr(&b)?) }
            _ => { if o.skip { continue } let t = vm.type_name(k); return vm.type_err(format!("keys must be str, int, float, bool or None, not {t}")) }
        };
        if !first { o.o.push_str(&o.item) }
        first = false;
        line(vm, o, depth)?;
        match (text, k.as_str()) { (Some(t), _) => { o.o.push('"'); o.o.push_str(&t); o.o.push('"') } (_, Some(t)) => escape(&mut o.o, &t.s, o.ascii), _ => {} }
        o.o.push_str(&o.colon);
        vm.nested(|vm| emit(vm, o, x))?;
    }
    if !first { line(vm, o, depth - 1)? }
    o.o.push('}');
    Ok(())
}
/// A result as JSON when it is plain data (no user code runs). A NumPy array is its `tolist()`.
pub fn plain(vm: &mut Vm, v: &Val) -> R<Option<String>> {
    let mut o = Out { o: String::new(), ascii: false, nan: false, skip: false, sort: false, indent: None, item: ", ".into(), colon: ": ".into(), default: None, open: vec![], hooks: 0, paid: 0, host: true };
    let r = emit(vm, &mut o, v);
    match r { Ok(()) => Ok(Some(o.o)), Err(e) if matches!(*e, Er::Exc(_)) => Ok(None), Err(e) => Err(e) }
}

// -------------------------------------------------------------------------------------------- read

struct In<'a> { t: &'a Rc<PStr>, b: &'a [u8], p: usize, object: Option<&'a Val>, pairs: Option<&'a Val>, float: Option<&'a Val>, int: Option<&'a Val>, constant: Option<&'a Val>, strict: bool }

fn loads(vm: &mut Vm, a: &[Val], kw: Kw, raw: Option<i64>) -> R<Val> {
    let (a, kw) = vm.lead("loads", a, kw, &[s::s])?;
    let (a, kw) = (&a[..], &kw[..]);
    vm.arity("loads", a, 1, 1, kw, &[s::cls, s::object_hook, s::parse_float, s::parse_int, s::parse_constant, s::object_pairs_hook, s::strict])?;
    let has = |n: Sym| kw_get(kw, n).filter(|v| !v.is_none());
    if let Some(c) = has(s::cls) { let c = c.clone(); let rest: Vec<(Sym, Val)> = kw.iter().filter(|k| k.0 != s::cls).cloned().collect(); let d = vm.call(&c, &[], &rest)?; return vm.method(&d, s::decode, a) }
    let t = match a[0].as_str() { Some(t) => t.clone(), None => match vm.bytes_of(&a[0]) { Some(b) => { let v = crate::types::decode(vm, b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&b), "utf-8", "strict")?; vm.want_str(&v, "text")? } None => { let t = vm.type_name(&a[0]); return vm.type_err(format!("the JSON object must be str, bytes or bytearray, not {t}")) } } };
    vm.tick(t.s.len() as u64 / 16)?;
    let strict = match kw_get(kw, s::strict) { Some(v) => vm.truth(v)?, None => true };
    let mut i = In { t: &t, b: t.s.as_bytes(), p: 0, object: has(s::object_hook), pairs: has(s::object_pairs_hook), float: has(s::parse_float), int: has(s::parse_int), constant: has(s::parse_constant), strict };
    if t.s.starts_with('\u{feff}') { return fail(vm, &i, "Unexpected UTF-8 BOM (decode using utf-8-sig)", 0) }
    if let Some(at) = raw { i.p = t.offset(at.max(0) as usize); let v = value(vm, &mut i)?; return Ok(Val::tuple(vec![v, Val::Int(t.char_at_byte(i.p) as i64)])) }
    ws(&mut i);
    let v = value(vm, &mut i)?;
    ws(&mut i);
    if i.p < i.b.len() { let p = i.p; return fail(vm, &i, "Extra data", p) }
    Ok(v)
}
#[cold]
fn fail<T>(vm: &mut Vm, i: &In, m: &str, at: usize) -> R<T> {
    let mut at = at.min(i.b.len());
    while !i.t.s.is_char_boundary(at) { at -= 1 }
    let c = crate::mods::import_name(vm, "json", "JSONDecodeError")?;
    let e = vm.call(&c, &[Val::str(m), Val::Str(i.t.clone()), Val::Int(i.t.char_at_byte(at) as i64)], NO_KW)?;
    Err(Box::new(Er::Exc(e)))
}
fn ws(i: &mut In) { while matches!(i.b.get(i.p), Some(b' ' | b'\n' | b'\t' | b'\r')) { i.p += 1 } }
fn value(vm: &mut Vm, i: &mut In) -> R<Val> {
    vm.tick(1)?;
    let at = i.p;
    match i.b.get(at) {
        Some(b'"') => { i.p += 1; Ok(Val::string(string(vm, i)?)) }
        Some(b'{') => vm.nested(|vm| object_in(vm, i)),
        Some(b'[') => {
            i.p += 1;
            ws(i);
            if i.b.get(i.p) == Some(&b']') { i.p += 1; return Ok(Val::list(vec![])) }
            let mut items = vec![];
            loop {
                items.push(vm.nested(|vm| value(vm, i))?);
                ws(i);
                match i.b.get(i.p) {
                    Some(b',') => { let c = i.p; i.p += 1; ws(i); if i.b.get(i.p) == Some(&b']') { return fail(vm, i, "Illegal trailing comma before end of array", c) } }
                    Some(b']') => { i.p += 1; break }
                    _ => { let p = i.p; return fail(vm, i, "Expecting ',' delimiter", p) }
                }
            }
            let l = ListObj::new(vec![]);
            if let Some(v) = items.iter().find(|v| v.nests()) { l.note(v) }
            *l.v.borrow_mut() = items;
            Ok(Val::List(l))
        }
        Some(b'-' | b'0'..=b'9') => number(vm, i),
        _ => {
            for (w, v) in [("null", Val::None), ("true", Val::Bool(Flag::T)), ("false", Val::Bool(Flag::F)), ("NaN", Val::float(f64::NAN)), ("Infinity", Val::float(f64::INFINITY))] {
                if i.b[at..].starts_with(w.as_bytes()) { i.p += w.len(); return if let (Val::Float(_), Some(f)) = (&v, i.constant) { vm.call1(f, &Val::str(w)) } else { Ok(v) } }
            }
            fail(vm, i, "Expecting value", at)
        }
    }
}
fn number(vm: &mut Vm, i: &mut In) -> R<Val> {
    let at = i.p;
    let mut p = at;
    let d = |p: usize| i.b.get(p).is_some_and(u8::is_ascii_digit);
    if i.b[p] == b'-' {
        p += 1;
        if i.b[p..].starts_with(b"Infinity") { i.p = p + 8; return match i.constant { Some(f) => vm.call1(f, &Val::str("-Infinity")), None => Ok(Val::float(f64::NEG_INFINITY)) } }
    }
    if !d(p) { return fail(vm, i, "Expecting value", at) }
    if i.b[p] == b'0' { p += 1 } else { while d(p) { p += 1 } }
    let mut whole = true;
    if i.b.get(p) == Some(&b'.') && d(p + 1) { whole = false; p += 1; while d(p) { p += 1 } }
    if matches!(i.b.get(p), Some(b'e' | b'E')) { let q = if matches!(i.b.get(p + 1), Some(b'+' | b'-')) { p + 2 } else { p + 1 }; if d(q) { whole = false; p = q; while d(p) { p += 1 } } }
    let t = &i.t.s[at..p];
    i.p = p;
    if whole {
        if let Some(f) = i.int { return vm.call1(f, &Val::str(t)) }
        if let Ok(n) = t.parse::<i64>() { return Ok(Val::Int(n)) }
        let c = crate::obj::builtin_class(s::int);
        return vm.construct(&c, &[Val::str(t)], NO_KW);
    }
    if let Some(f) = i.float { return vm.call1(f, &Val::str(t)) }
    Ok(Val::float(t.parse().unwrap_or(f64::NAN)))
}
/// The rest of a string whose opening quote was read.
fn string(vm: &mut Vm, i: &mut In) -> R<String> {
    let begin = i.p - 1;
    let mut from = i.p;
    let mut o = String::new();
    loop {
        i.p += crate::fast::json_plain(i.b.get(i.p..).unwrap_or_default(), false);
        let Some(c) = i.b.get(i.p) else { return fail(vm, i, "Unterminated string starting at", begin) };
        match c {
            b'"' => { let t = &i.t.s[from..i.p]; i.p += 1; if o.is_empty() { vm.tick(t.len() as u64 / 32)?; return Ok(t.to_string()) } o.push_str(t); return Ok(o) }
            b'\\' => {
                let at = i.p;
                o.push_str(&i.t.s[from..at]);
                let Some(c) = i.b.get(at + 1) else { return fail(vm, i, "Unterminated string starting at", begin) };
                i.p += 2;
                match c {
                    b'"' => o.push('"'), b'\\' => o.push('\\'), b'/' => o.push('/'), b'b' => o.push('\x08'), b'f' => o.push('\x0c'), b'n' => o.push('\n'), b'r' => o.push('\r'), b't' => o.push('\t'),
                    b'u' => {
                        let hex = |p: usize| i.b.get(p..p + 4).filter(|h| h.iter().all(u8::is_ascii_hexdigit)).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u32::from_str_radix(h, 16).ok());
                        let Some(mut u) = hex(i.p) else { return fail(vm, i, "Invalid \\uXXXX escape", at + 1) };
                        let mut n = 4;
                        if (0xd800..0xdc00).contains(&u) && i.b.get(i.p + 4..i.p + 6) == Some(b"\\u") { if let Some(l) = hex(i.p + 6).filter(|l| (0xdc00..0xe000).contains(l)) { u = 0x10000 + ((u - 0xd800) << 10) + (l - 0xdc00); n = 10 } }
                        i.p += n;
                        o.push(char::from_u32(u).unwrap_or('\u{fffd}'));
                    }
                    _ => return fail(vm, i, "Invalid \\escape", at),
                }
                from = i.p;
            }
            c if *c < 0x20 && i.strict => { let p = i.p; return fail(vm, i, "Invalid control character at", p) }
            _ => i.p += 1,
        }
    }
}
fn object_in(vm: &mut Vm, i: &mut In) -> R<Val> {
    i.p += 1;
    ws(i);
    let d = DictObj::new(Table::default());
    let mut pairs = vec![];
    if i.b.get(i.p) == Some(&b'}') { i.p += 1 } else {
        loop {
            if i.b.get(i.p) != Some(&b'"') { let p = i.p; return fail(vm, i, "Expecting property name enclosed in double quotes", p) }
            i.p += 1;
            // most keys have no escapes and come again in the next object
            let n = crate::fast::json_plain(i.b.get(i.p..).unwrap_or_default(), false);
            let (h, k) = if i.b.get(i.p + n) == Some(&b'"') { vm.tick(n as u64 / 32)?; let k = vm.data_key(&i.t.s[i.p..i.p + n]); i.p += n + 1; k } else { let k = string(vm, i)?; vm.data_key(&k) };
            ws(i);
            if i.b.get(i.p) != Some(&b':') { let p = i.p; return fail(vm, i, "Expecting ':' delimiter", p) }
            i.p += 1;
            ws(i);
            let v = value(vm, i)?;
            if i.pairs.is_some() { pairs.push(Val::tuple(vec![k, v])) } else {
                d.note(&v);
                let mut t = d.d.borrow_mut();
                match t.find(h, &k, &[]) { Look::Found(p) => t.e[p].v = v, _ => t.push(h, k, v) }
            }
            ws(i);
            match i.b.get(i.p) {
                Some(b',') => { let c = i.p; i.p += 1; ws(i); if i.b.get(i.p) == Some(&b'}') { return fail(vm, i, "Illegal trailing comma before end of object", c) } }
                Some(b'}') => { i.p += 1; break }
                _ => { let p = i.p; return fail(vm, i, "Expecting ',' delimiter", p) }
            }
        }
    }
    if let Some(f) = i.pairs { return vm.call1(f, &Val::list(pairs)) }
    if let Some(f) = i.object { return vm.call1(f, &Val::Dict(d)) }
    Ok(Val::Dict(d))
}
