//! Std-only JSON on Yukon values, including Python's default ASCII escaping and spacing.
use super::{Args, integer, text};
use crate::{Dict, Fault, RtResult, Value};
pub fn loads(s: &str) -> RtResult<Value> {
    let mut p = Parser { s, pos: 0, keys: Vec::new(), strings: super::Interner::new(), shape: 0 };
    let v = p.value(0)?;
    p.ws();
    if p.pos != s.len() {
        return Err(p.error("extra data"));
    }
    Ok(v)
}
struct Parser<'a> {
    s: &'a str,
    pos: usize,
    /// Object keys seen so far (short ones): records of one shape share their key strings and
    /// the strings' cached hashes.
    keys: Vec<(&'a str, Value, i64)>,
    strings: super::Interner<'a>,
    /// Size of the last object parsed: records of one shape allocate their entries once.
    shape: usize,
}
const KEY_CACHE: usize = 64;
const KEY_CACHE_LEN: usize = 48;
impl<'a> Parser<'a> {
    fn error(&self, m: &str) -> Fault {
        Fault::new(
            "R219",
            format!("{m} at character {}", self.s[..self.pos].chars().count()),
        )
    }
    /// One more array or object level (R219 past `nest::MAX_DEPTH`).
    fn nest(&self) -> RtResult<crate::nest::Level> {
        crate::nest::enter().ok_or_else(|| self.error("JSON nesting too deep"))
    }
    fn ws(&mut self) {
        while self
            .s
            .as_bytes()
            .get(self.pos)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        {
            self.pos += 1;
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        self.ws();
        if self.s.as_bytes().get(self.pos) == Some(&c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
    fn value(&mut self, depth: usize) -> RtResult<Value> {
        self.ws();
        let rest = &self.s[self.pos..];
        match rest.as_bytes().first() {
            Some(b'"') => {
                let v = self.string()?;
                return Ok(self.strings.cow(&v));
            }
            Some(b'-' | b'0'..=b'9') if !rest.starts_with("-Infinity") => return self.number(),
            _ => {}
        }
        for (word, v) in [
            ("null", Value::None),
            ("true", Value::Bool(true)),
            ("false", Value::Bool(false)),
            ("Infinity", Value::Float(f64::INFINITY)),
            ("-Infinity", Value::Float(f64::NEG_INFINITY)),
        ] {
            if rest.starts_with(word) {
                self.pos += word.len();
                return Ok(v);
            }
        }
        if rest.starts_with("NaN") {
            return Err(Fault::out_of_range("NaN is never a scalar value"));
        }
        match rest.as_bytes().first() {
            Some(b'"') => Ok(Value::str(&self.string()?)),
            Some(b'[') => {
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
            Some(b'{') => {
                let _level = self.nest()?;
                self.pos += 1;
                if self.eat(b'}') {
                    return Ok(Value::Dict(Dict::new()));
                }
                let mut d = Dict::with_capacity(self.shape.min(8));
                loop {
                    self.ws();
                    let (k, hash) = self.key()?;
                    if !self.eat(b':') {
                        return Err(self.error("expected colon"));
                    }
                    let v = self.value(depth + 1)?;
                    d.insert_hashed(hash, k, v);
                    if self.eat(b'}') {
                        break;
                    }
                    if !self.eat(b',') {
                        return Err(self.error("expected comma"));
                    }
                }
                self.shape = d.len();
                Ok(Value::Dict(d))
            }
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.error("expected JSON value")),
        }
    }
    fn number(&mut self) -> RtResult<Value> {
        let start = self.pos;
        let bytes = self.s.as_bytes();
        if bytes[self.pos] == b'-' {
            self.pos += 1;
        }
        if bytes.get(self.pos) == Some(&b'0') {
            self.pos += 1;
        } else {
            let d = self.pos;
            while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == d {
                return Err(self.error("expected digit"));
            }
        }
        let mut float = false;
        if bytes.get(self.pos) == Some(&b'.') {
            float = true;
            self.pos += 1;
            let d = self.pos;
            while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == d {
                return Err(self.error("expected fraction"));
            }
        }
        if bytes
            .get(self.pos)
            .is_some_and(|c| *c == b'e' || *c == b'E')
        {
            float = true;
            self.pos += 1;
            if bytes
                .get(self.pos)
                .is_some_and(|c| *c == b'+' || *c == b'-')
            {
                self.pos += 1;
            }
            let d = self.pos;
            while bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == d {
                return Err(self.error("expected exponent"));
            }
        }
        let s = &self.s[start..self.pos];
        if float {
            let n = s.parse::<f64>().map_err(|_| self.error("invalid float"))?;
            if !n.is_finite() {
                return Err(Fault::out_of_range("JSON number is non-finite"));
            }
            Ok(Value::Float(n))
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
    /// An object key as a (shared) string value and its hash.
    fn key(&mut self) -> RtResult<(Value, i64)> {
        let start = self.pos;
        let k = self.string()?;
        let text: &'a str = self.s;
        let raw = &text[start..self.pos];
        if let Some((_, v, h)) = self.keys.iter().find(|(r, _, _)| *r == raw) {
            return Ok((v.clone(), *h));
        }
        let v = Value::str(&k);
        let h = v.py_hash()?;
        if raw.len() <= KEY_CACHE_LEN && self.keys.len() < KEY_CACHE {
            self.keys.push((raw, v.clone(), h));
        }
        Ok((v, h))
    }
    fn string(&mut self) -> RtResult<std::borrow::Cow<'a, str>> {
        if self.s.as_bytes().get(self.pos) != Some(&b'"') {
            return Err(self.error("expected string"));
        }
        self.pos += 1;
        // Fast path: no escapes, no control characters.
        let text: &'a str = self.s;
        let bytes = text.as_bytes();
        let start = self.pos;
        let mut i = start;
        while i < bytes.len() && bytes[i] != b'"' && bytes[i] != b'\\' && bytes[i] >= 0x20 {
            i += 1;
        }
        if bytes.get(i) == Some(&b'"') {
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
    encode(v, &opts, 0, &mut steps)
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
fn quote(s: &str, ascii: bool) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
            c if c < ' ' || ascii && c > '\x7e' => {
                use std::fmt::Write;
                let mut buf = [0u16; 2];
                for unit in c.encode_utf16(&mut buf) {
                    write!(out, "\\u{unit:04x}").unwrap();
                }
            }
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}
fn encode(v: &Value, o: &Options, depth: usize, steps: &mut usize) -> RtResult<String> {
    *steps += 1;
    if *steps & 63 == 0 {
        crate::sandbox::charge(64)?;
    }
    let _level = match v {
        Value::List(_) | Value::Tuple(_) | Value::Dict(_) => Some(crate::nest::enter().ok_or_else(|| {
            Fault::new("R219", format!("JSON nesting too deep (more than {} levels)", crate::nest::MAX_DEPTH))
        })?),
        _ => None,
    };
    Ok(match v {
        Value::None => "null".to_owned(),
        Value::Bool(b) => b.to_string(),
        Value::Int(n) => n.to_string(),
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
                if *n < 0.0 { "-Infinity" } else { "Infinity" }.to_owned()
            } else {
                crate::fmt::float_repr(*n)
            }
        }
        Value::Str(s) => quote(s.as_str(), o.ascii),
        Value::List(_) | Value::Tuple(_) => {
            let entries = v
                .iter()?
                .map(|x| encode(&x, o, depth + 1, steps))
                .collect::<RtResult<Vec<_>>>()?;
            container(entries, "[", "]", o, depth)?
        }
        Value::Dict(d) => {
            let mut pairs = d
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect::<Vec<_>>();
            if o.sort {
                crate::list::stable_sort(&mut pairs, |a, b| a.0.py_cmp(&b.0), false)?;
            }
            let mut entries = Vec::new();
            for (k, v) in pairs {
                let k = match k {
                    Value::Str(s) => s.as_str().to_owned(),
                    Value::Int(n) => n.to_string(),
                    Value::Float(_) | Value::Bool(_) | Value::None => encode(&k, o, depth + 1, steps)?,
                    _ => {
                        return Err(Fault::wrong_type(
                            "JSON dict keys must be str, int, float, bool or None",
                        ));
                    }
                };
                entries.push(quote(&k, o.ascii) + &o.key + &encode(&v, o, depth + 1, steps)?);
            }
            container(entries, "{", "}", o, depth)?
        }
        _ => {
            return Err(Fault::wrong_type(format!(
                "{} is not JSON serializable",
                v.type_name()
            )));
        }
    })
}
fn container(entries: Vec<String>, open: &str, close: &str, o: &Options, depth: usize) -> RtResult<String> {
    if entries.is_empty() {
        return Ok(open.to_owned() + close);
    }
    // Indents and separators repeat for every entry: size the text before building it.
    let pad = o.indent.as_ref().map_or(0, |i| i.len().saturating_mul(depth + 1));
    let per_entry = o.item.len().saturating_add(pad).saturating_add(1);
    let size = entries.iter().fold(per_entry.saturating_mul(entries.len()).saturating_add(pad), |n, e| n.saturating_add(e.len()));
    crate::sandbox::reserve(size)?;
    Ok(if let Some(indent) = &o.indent {
        let pad = indent.repeat(depth + 1);
        format!(
            "{open}\n{pad}{}\n{}{close}",
            entries.join(&(o.item.clone() + "\n" + &pad)),
            indent.repeat(depth)
        )
    } else {
        open.to_owned() + &entries.join(&o.item) + close
    })
}
