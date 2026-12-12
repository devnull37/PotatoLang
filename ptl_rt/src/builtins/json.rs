//! Std-only JSON on Yukon values, including Python's default ASCII escaping and spacing.
use std::rc::Rc;

use super::{fast_parse_float_ascii, integer, text, Args};
use crate::dict::DictShape;
use crate::{Dict, Fault, RtResult, Str, Value};

pub fn loads(s: &str) -> RtResult<Value> {
    let mut p = Parser {
        s,
        pos: 0,
        keys: Vec::new(),
        strings: super::Interner::new(),
        shapes: Vec::new(),
    };
    let v = p.value(0)?;
    p.ws();
    if p.pos != s.len() {
        return Err(p.error("extra data"));
    }
    Ok(v)
}

struct CachedShape {
    shape: Rc<DictShape>,
    /// Raw JSON quoted key tokens (e.g. `b"\"kind\""`) for escape-free keys.
    raw_keys: Box<[Box<[u8]>]>,
}

struct Parser<'a> {
    s: &'a str,
    pos: usize,
    /// Object keys seen so far (short ones): fallback cache when shapes differ.
    keys: Vec<(&'a str, Str)>,
    strings: super::Interner<'a>,
    /// Up to 4 recently seen object shapes for zero-probe split-table dict parsing.
    shapes: Vec<Rc<CachedShape>>,
}

const KEY_CACHE: usize = 64;
const KEY_CACHE_LEN: usize = 48;
const SHAPE_CACHE: usize = 4;

impl<'a> Parser<'a> {
    #[cold]
    #[inline(never)]
    fn error(&self, m: &str) -> Fault {
        Fault::new(
            "R219",
            format!("{m} at character {}", self.s[..self.pos].chars().count()),
        )
    }

    /// One more array or object level (R219 past `nest::MAX_DEPTH`).
    #[inline]
    fn nest(&self) -> RtResult<crate::nest::Level> {
        crate::nest::enter().ok_or_else(|| self.error("JSON nesting too deep"))
    }

    #[inline]
    fn ws(&mut self) {
        let bytes = self.s.as_bytes();
        let mut p = self.pos;
        while p < bytes.len() && matches!(bytes[p], b' ' | b'\t' | b'\n' | b'\r') {
            p += 1;
        }
        self.pos = p;
    }

    #[inline]
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        let bytes = self.s.as_bytes();
        if self.pos < bytes.len() && bytes[self.pos] == c {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn value(&mut self, depth: usize) -> RtResult<Value> {
        self.ws();
        let bytes = self.s.as_bytes();
        let Some(&b) = bytes.get(self.pos) else {
            return Err(self.error("expected JSON value"));
        };
        match b {
            b'"' => {
                let v = self.string()?;
                match v {
                    std::borrow::Cow::Borrowed(s) => {
                        if s.len() <= 7 {
                            Ok(Value::Str(Str::new(s)))
                        } else {
                            Ok(self.strings.get(s))
                        }
                    }
                    std::borrow::Cow::Owned(o) => Ok(Value::Str(Str::from(o))),
                }
            }
            b'0'..=b'9' => self.number(),
            b'-' => {
                if self.s[self.pos..].starts_with("-Infinity") {
                    self.pos += 9;
                    Ok(Value::Float(f64::NEG_INFINITY))
                } else {
                    self.number()
                }
            }
            b'{' => self.object(depth),
            b'[' => self.array(depth),
            b't' if self.s[self.pos..].starts_with("true") => {
                self.pos += 4;
                Ok(Value::Bool(true))
            }
            b'f' if self.s[self.pos..].starts_with("false") => {
                self.pos += 5;
                Ok(Value::Bool(false))
            }
            b'n' if self.s[self.pos..].starts_with("null") => {
                self.pos += 4;
                Ok(Value::None)
            }
            b'I' if self.s[self.pos..].starts_with("Infinity") => {
                self.pos += 8;
                Ok(Value::Float(f64::INFINITY))
            }
            b'N' if self.s[self.pos..].starts_with("NaN") => {
                Err(Fault::out_of_range("NaN is never a scalar value"))
            }
            _ => Err(self.error("expected JSON value")),
        }
    }

    fn array(&mut self, depth: usize) -> RtResult<Value> {
        let _level = self.nest()?;
        self.pos += 1;
        let mut xs = Vec::new();
        if self.eat(b']') {
            return Ok(Value::list(xs));
        }
        loop {
            xs.push(self.value(depth + 1)?);
            if self.eat(b']') {
                break;
            }
            if !self.eat(b',') {
                return Err(self.error("expected comma"));
            }
        }
        Ok(Value::list(xs))
    }

    fn object(&mut self, depth: usize) -> RtResult<Value> {
        let _level = self.nest()?;
        self.pos += 1;
        if self.eat(b'}') {
            return Ok(Value::Dict(Dict::new()));
        }
        self.ws();
        // Fast path: predict shape from recently seen homogeneous objects.
        let rest_bytes = &self.s.as_bytes()[self.pos..];
        let matched = self
            .shapes
            .iter()
            .find(|c| rest_bytes.starts_with(&c.raw_keys[0]))
            .cloned();
        if let Some(cached) = matched {
            let nkeys = cached.raw_keys.len();
            let mut vals = Vec::with_capacity(nkeys);
            let mut full_match = true;
            for slot in 0..nkeys {
                self.ws();
                let raw = &cached.raw_keys[slot];
                if self.s.as_bytes()[self.pos..].starts_with(raw) {
                    self.pos += raw.len();
                    if !self.eat(b':') {
                        return Err(self.error("expected colon"));
                    }
                    vals.push(self.value(depth + 1)?);
                    if slot + 1 < nkeys {
                        if self.eat(b',') {
                            continue;
                        }
                        if self.eat(b'}') {
                            // Fewer keys than cached shape: build Compact dict from matched prefix.
                            let mut d = Dict::with_capacity(vals.len());
                            for (i, v) in vals.into_iter().enumerate() {
                                d.insert_str(&cached.shape.keys()[i], v);
                            }
                            return Ok(Value::Dict(d));
                        }
                        return Err(self.error("expected comma"));
                    } else if self.eat(b'}') {
                        return Ok(Value::Dict(Dict::from_shape_vec(cached.shape.clone(), vals)));
                    } else if self.eat(b',') {
                        // Extra keys beyond cached shape: finish into Compact dict.
                        let mut d = Dict::with_capacity(vals.len() + 2);
                        for (i, v) in vals.into_iter().enumerate() {
                            d.insert_str(&cached.shape.keys()[i], v);
                        }
                        return self.finish_compact_object(d, depth);
                    } else {
                        return Err(self.error("expected comma"));
                    }
                } else {
                    full_match = false;
                    break;
                }
            }
            if !full_match {
                let mut d = Dict::with_capacity(nkeys);
                for (i, v) in vals.into_iter().enumerate() {
                    d.insert_str(&cached.shape.keys()[i], v);
                }
                return self.finish_compact_object(d, depth);
            }
        }

        // Uncached shape: collect keys and values, then build a Split dict if keys are distinct.
        let mut keys_str: Vec<Str> = Vec::with_capacity(4);
        let mut raw_keys: Vec<Box<[u8]>> = Vec::with_capacity(4);
        let mut vals: Vec<Value> = Vec::with_capacity(4);
        let mut all_plain = true;
        let mut distinct = true;
        loop {
            self.ws();
            let kstart = self.pos;
            let (k, plain) = self.key_str()?;
            if plain && all_plain && raw_keys.len() < 32 {
                raw_keys.push(self.s.as_bytes()[kstart..self.pos].into());
            } else {
                all_plain = false;
            }
            if !self.eat(b':') {
                return Err(self.error("expected colon"));
            }
            let v = self.value(depth + 1)?;
            if distinct && keys_str.iter().any(|prev| prev == &k) {
                distinct = false;
            }
            keys_str.push(k);
            vals.push(v);
            if self.eat(b'}') {
                break;
            }
            if !self.eat(b',') {
                return Err(self.error("expected comma"));
            }
        }
        if distinct {
            let shape = DictShape::from_distinct_strs(keys_str);
            if all_plain && !raw_keys.is_empty() && raw_keys.len() <= 32 {
                let entry = Rc::new(CachedShape {
                    shape: shape.clone(),
                    raw_keys: raw_keys.into_boxed_slice(),
                });
                if self.shapes.len() >= SHAPE_CACHE {
                    self.shapes.remove(0);
                }
                self.shapes.push(entry);
            }
            Ok(Value::Dict(Dict::from_shape_vec(shape, vals)))
        } else {
            let mut d = Dict::with_capacity(keys_str.len());
            for (k, v) in keys_str.into_iter().zip(vals) {
                d.insert_str(&k, v);
            }
            Ok(Value::Dict(d))
        }
    }

    fn finish_compact_object(&mut self, mut d: Dict, depth: usize) -> RtResult<Value> {
        loop {
            self.ws();
            let (k, _) = self.key_str()?;
            if !self.eat(b':') {
                return Err(self.error("expected colon"));
            }
            let v = self.value(depth + 1)?;
            d.insert_str(&k, v);
            if self.eat(b'}') {
                return Ok(Value::Dict(d));
            }
            if !self.eat(b',') {
                return Err(self.error("expected comma"));
            }
        }
    }

    fn number(&mut self) -> RtResult<Value> {
        let start = self.pos;
        let bytes = self.s.as_bytes();
        let n = bytes.len();
        let neg = if self.pos < n && bytes[self.pos] == b'-' {
            self.pos += 1;
            true
        } else {
            false
        };
        let mut int_acc: u64 = 0;
        let mut int_digits: usize = 0;
        if self.pos < n && bytes[self.pos] == b'0' {
            self.pos += 1;
            int_digits = 1;
        } else {
            let d = self.pos;
            while self.pos < n {
                let digit = bytes[self.pos].wrapping_sub(b'0');
                if digit < 10 {
                    int_digits += 1;
                    if int_digits <= 18 {
                        int_acc = int_acc * 10 + digit as u64;
                    }
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos == d {
                return Err(self.error("expected digit"));
            }
        }
        let mut float = false;
        if self.pos < n && bytes[self.pos] == b'.' {
            float = true;
            self.pos += 1;
            let d = self.pos;
            while self.pos < n && bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == d {
                return Err(self.error("expected fraction"));
            }
        }
        if self.pos < n && (bytes[self.pos] == b'e' || bytes[self.pos] == b'E') {
            float = true;
            self.pos += 1;
            if self.pos < n && (bytes[self.pos] == b'+' || bytes[self.pos] == b'-') {
                self.pos += 1;
            }
            let d = self.pos;
            while self.pos < n && bytes[self.pos].is_ascii_digit() {
                self.pos += 1;
            }
            if self.pos == d {
                return Err(self.error("expected exponent"));
            }
        }
        if !float && int_digits <= 18 {
            return Ok(Value::Int(if neg {
                -(int_acc as i64)
            } else {
                int_acc as i64
            }));
        }
        let s = &self.s[start..self.pos];
        if float {
            let val = if let Some(f) = fast_parse_float_ascii(s) {
                f
            } else {
                s.parse::<f64>().map_err(|_| self.error("invalid float"))?
            };
            if !val.is_finite() {
                return Err(Fault::out_of_range("JSON number is non-finite"));
            }
            Ok(Value::Float(val))
        } else {
            Ok(Value::Int(s.parse().map_err(|_| {
                Fault::out_of_range("JSON integer exceeds i64")
            })?))
        }
    }

    fn hex(&mut self) -> RtResult<u32> {
        let end = self.pos + 4;
        let s = self
            .s
            .get(self.pos..end)
            .ok_or_else(|| self.error("invalid Unicode escape"))?;
        if !s.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(self.error("invalid Unicode escape"));
        }
        let n = u32::from_str_radix(s, 16).unwrap();
        self.pos = end;
        Ok(n)
    }

    /// An object key as `(Str, was_escape_free)`.
    fn key_str(&mut self) -> RtResult<(Str, bool)> {
        let start = self.pos;
        let k = self.string()?;
        let plain = matches!(k, std::borrow::Cow::Borrowed(_));
        if plain && k.len() <= 7 {
            return Ok((Str::new(&k), true));
        }
        let raw = &self.s[start..self.pos];
        if let Some((_, v)) = self.keys.iter().find(|(r, _)| *r == raw) {
            return Ok((v.clone(), plain));
        }
        let v = match k {
            std::borrow::Cow::Borrowed(s) => Str::new(s),
            std::borrow::Cow::Owned(o) => Str::from(o),
        };
        if raw.len() <= KEY_CACHE_LEN && self.keys.len() < KEY_CACHE {
            self.keys.push((raw, v.clone()));
        }
        Ok((v, plain))
    }

    fn string(&mut self) -> RtResult<std::borrow::Cow<'a, str>> {
        let bytes = self.s.as_bytes();
        if bytes.get(self.pos) != Some(&b'"') {
            return Err(self.error("expected string"));
        }
        self.pos += 1;
        // Fast path: no escapes, no control characters.
        let text: &'a str = self.s;
        let start = self.pos;
        let mut i = start;
        let n = bytes.len();
        while i < n {
            let c = bytes[i];
            if c == b'"' || c == b'\\' || c < 0x20 {
                break;
            }
            i += 1;
        }
        if i < n && bytes[i] == b'"' {
            self.pos = i + 1;
            return Ok(std::borrow::Cow::Borrowed(&text[start..i]));
        }
        let mut out = String::from(&self.s[start..i]);
        self.pos = i;
        loop {
            let c = self.s[self.pos..]
                .chars()
                .next()
                .ok_or_else(|| self.error("unterminated string"))?;
            self.pos += c.len_utf8();
            match c {
                '"' => return Ok(std::borrow::Cow::Owned(out)),
                '\\' => {
                    let c = self
                        .s
                        .as_bytes()
                        .get(self.pos)
                        .copied()
                        .ok_or_else(|| self.error("unterminated escape"))?;
                    self.pos += 1;
                    match c {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\x08'),
                        b'f' => out.push('\x0c'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let mut n = self.hex()?;
                            if (0xd800..=0xdbff).contains(&n) {
                                if !self.s[self.pos..].starts_with("\\u") {
                                    return Err(
                                        self.error("unpaired surrogate is not a Unicode scalar")
                                    );
                                }
                                self.pos += 2;
                                let low = self.hex()?;
                                if !(0xdc00..=0xdfff).contains(&low) {
                                    return Err(self.error("invalid surrogate pair"));
                                }
                                n = 0x10000 + ((n - 0xd800) << 10) + (low - 0xdc00);
                            }
                            out.push(char::from_u32(n).ok_or_else(|| {
                                self.error("unpaired surrogate is not a Unicode scalar")
                            })?);
                        }
                        _ => return Err(self.error("invalid escape")),
                    }
                }
                c if c < ' ' => return Err(self.error("control character in string")),
                c => out.push(c),
            }
        }
    }
}

struct Options {
    ascii: bool,
    sort: bool,
    indent: Option<String>,
    item: String,
    key: String,
    allow_nan: bool,
}

pub(super) fn dumps(v: &Value, a: &Args) -> RtResult<String> {
    let indent = match a.kw("indent") {
        None | Some(Value::None) => None,
        Some(Value::Str(s)) => Some(s.as_str().to_owned()),
        Some(v) => Some(super::strings::padding(" ", integer(v)?.max(0) as usize)?),
    };
    let (item, key) = if let Some(v) = a.kw("separators").filter(|v| !v.is_none()) {
        let xs = v.iter()?.collect::<Vec<_>>();
        if xs.len() != 2 {
            return Err(Fault::wrong_type("separators must have length two"));
        }
        (text(&xs[0])?.to_owned(), text(&xs[1])?.to_owned())
    } else {
        (
            if indent.is_some() { "," } else { ", " }.to_owned(),
            ": ".to_owned(),
        )
    };
    let opts = Options {
        ascii: a.bool_kw("ensure_ascii", true)?,
        sort: a.bool_kw("sort_keys", false)?,
        indent,
        item,
        key,
        allow_nan: a.bool_kw("allow_nan", true)?,
    };
    let mut steps = 0usize;
    let mut out = String::with_capacity(64);
    encode_into(v, &opts, 0, &mut steps, &mut out)?;
    Ok(out)
}

/// Default Python `json.dumps` options, useful to hosts and tier adapters.
pub fn dumps_default(v: &Value) -> RtResult<String> {
    dumps(
        v,
        &Args {
            args: &[],
            kwargs: &[],
        },
    )
}

#[inline]
fn push_i64(n: i64, out: &mut String) {
    let mut buf = [0u8; 24];
    let mut pos = buf.len();
    let neg = n < 0;
    let mut v = n.unsigned_abs();
    if v == 0 {
        out.push('0');
        return;
    }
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
    out.push_str(s);
}

fn quote_into(s: &str, ascii: bool, out: &mut String) {
    out.push('"');
    let bytes = s.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b >= 0x20 && b != b'"' && b != b'\\' && (!ascii || b <= 0x7e) {
            i += 1;
            continue;
        }
        if i > start {
            out.push_str(&s[start..i]);
        }
        match b {
            b'"' => {
                out.push_str("\\\"");
                i += 1;
            }
            b'\\' => {
                out.push_str("\\\\");
                i += 1;
            }
            b'\n' => {
                out.push_str("\\n");
                i += 1;
            }
            b'\r' => {
                out.push_str("\\r");
                i += 1;
            }
            b'\t' => {
                out.push_str("\\t");
                i += 1;
            }
            0x08 => {
                out.push_str("\\b");
                i += 1;
            }
            0x0c => {
                out.push_str("\\f");
                i += 1;
            }
            _ => {
                let c = s[i..].chars().next().unwrap();
                use std::fmt::Write;
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    write!(out, "\\u{unit:04x}").unwrap();
                }
                i += c.len_utf8();
            }
        }
        start = i;
    }
    if start < bytes.len() {
        out.push_str(&s[start..]);
    }
    out.push('"');
}

fn push_indent(out: &mut String, indent: &str, count: usize) -> RtResult<()> {
    let bytes = indent.len().saturating_mul(count);
    if bytes >= 4096 {
        crate::sandbox::reserve(bytes)?;
    }
    for _ in 0..count {
        out.push_str(indent);
    }
    Ok(())
}

fn encode_into(
    v: &Value,
    o: &Options,
    depth: usize,
    steps: &mut usize,
    out: &mut String,
) -> RtResult<()> {
    *steps += 1;
    if *steps & 63 == 0 {
        crate::sandbox::charge(64)?;
    }
    let _level = match v {
        Value::List(_) | Value::Tuple(_) | Value::Dict(_) => {
            Some(crate::nest::enter().ok_or_else(|| {
                Fault::new(
                    "R219",
                    format!(
                        "JSON nesting too deep (more than {} levels)",
                        crate::nest::MAX_DEPTH
                    ),
                )
            })?)
        }
        _ => None,
    };
    match v {
        Value::None => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(n) => push_i64(*n, out),
        Value::Float(n) => {
            if n.is_nan() {
                return Err(Fault::out_of_range("NaN is never a scalar value"));
            }
            if n.is_infinite() {
                if !o.allow_nan {
                    return Err(Fault::out_of_range(
                        "out of range float is not JSON compliant",
                    ));
                }
                out.push_str(if *n < 0.0 { "-Infinity" } else { "Infinity" });
            } else {
                out.push_str(&crate::fmt::float_repr(*n));
            }
        }
        Value::Str(s) => quote_into(s.as_str(), o.ascii, out),
        Value::List(l) => encode_seq(l.as_slice(), o, depth, steps, out)?,
        Value::Tuple(t) => encode_seq(t.as_slice(), o, depth, steps, out)?,
        Value::Dict(d) => {
            if d.is_empty() {
                out.push_str("{}");
                return Ok(());
            }
            out.push('{');
            if o.sort {
                let mut pairs = d
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect::<Vec<_>>();
                crate::list::stable_sort(&mut pairs, |a, b| a.0.py_cmp(&b.0), false)?;
                for (i, (k, val)) in pairs.iter().enumerate() {
                    encode_dict_entry(i, k, val, o, depth, steps, out)?;
                }
            } else {
                for (i, (k, val)) in d.iter().enumerate() {
                    encode_dict_entry(i, k, val, o, depth, steps, out)?;
                }
            }
            if let Some(indent) = &o.indent {
                out.push('\n');
                push_indent(out, indent, depth)?;
            }
            out.push('}');
        }
        _ => {
            return Err(Fault::wrong_type(format!(
                "{} is not JSON serializable",
                v.type_name()
            )));
        }
    }
    Ok(())
}

fn encode_seq(
    slice: &[Value],
    o: &Options,
    depth: usize,
    steps: &mut usize,
    out: &mut String,
) -> RtResult<()> {
    if slice.is_empty() {
        out.push_str("[]");
        return Ok(());
    }
    out.push('[');
    for (i, x) in slice.iter().enumerate() {
        if i > 0 {
            out.push_str(&o.item);
        }
        if let Some(indent) = &o.indent {
            out.push('\n');
            push_indent(out, indent, depth + 1)?;
        }
        encode_into(x, o, depth + 1, steps, out)?;
    }
    if let Some(indent) = &o.indent {
        out.push('\n');
        push_indent(out, indent, depth)?;
    }
    out.push(']');
    Ok(())
}

fn encode_dict_entry(
    i: usize,
    k: &Value,
    val: &Value,
    o: &Options,
    depth: usize,
    steps: &mut usize,
    out: &mut String,
) -> RtResult<()> {
    if i > 0 {
        out.push_str(&o.item);
    }
    if let Some(indent) = &o.indent {
        out.push('\n');
        push_indent(out, indent, depth + 1)?;
    }
    match k {
        Value::Str(s) => quote_into(s.as_str(), o.ascii, out),
        Value::Int(n) => {
            out.push('"');
            push_i64(*n, out);
            out.push('"');
        }
        Value::Float(_) | Value::Bool(_) | Value::None => {
            let mut key_buf = String::new();
            encode_into(k, o, depth + 1, steps, &mut key_buf)?;
            quote_into(&key_buf, o.ascii, out);
        }
        _ => {
            return Err(Fault::wrong_type(
                "JSON dict keys must be str, int, float, bool or None",
            ));
        }
    }
    out.push_str(&o.key);
    encode_into(val, o, depth + 1, steps, out)
}
