use super::{Args, integer, text, unicode};
use crate::{Fault, RtResult, Str, Value};
#[inline]
fn is_ascii_py_space(b: u8) -> bool {
    matches!(b, b' ' | 0x09..=0x0d | 0x1c..=0x1f)
}
fn is_space(c: char) -> bool {
    if c.is_ascii() {
        is_ascii_py_space(c as u8)
    } else {
        unicode::flags(c) & 8 != 0
    }
}
fn mapping(s: &str, kind: &str) -> String {
    if s.is_ascii() {
        return match kind {
            "upper" => s.to_ascii_uppercase(),
            "lower" => s.to_ascii_lowercase(),
            "capitalize" => {
                let mut out = Vec::with_capacity(s.len());
                for (i, &b) in s.as_bytes().iter().enumerate() {
                    out.push(if i == 0 {
                        b.to_ascii_uppercase()
                    } else {
                        b.to_ascii_lowercase()
                    });
                }
                // SAFETY: ASCII case conversion preserves valid UTF-8.
                unsafe { String::from_utf8_unchecked(out) }
            }
            "title" => {
                let mut out = Vec::with_capacity(s.len());
                let mut prev_cased = false;
                for &b in s.as_bytes() {
                    let is_cased = b.is_ascii_alphabetic();
                    out.push(if !is_cased {
                        b
                    } else if prev_cased {
                        b.to_ascii_lowercase()
                    } else {
                        b.to_ascii_uppercase()
                    });
                    prev_cased = is_cased;
                }
                unsafe { String::from_utf8_unchecked(out) }
            }
            _ => s.to_ascii_lowercase(),
        };
    }
    let cs = s.chars().collect::<Vec<_>>();
    let mut out = String::new();
    let mut previous = false;
    for (i, &c) in cs.iter().enumerate() {
        let f = unicode::flags(c);
        let lower = || {
            if c == 'Σ'
                && cs[..i]
                    .iter()
                    .rev()
                    .find(|&&p| unicode::flags(p) & 128 == 0)
                    .is_some_and(|&p| unicode::flags(p) & 64 != 0)
                && !cs[i + 1..]
                    .iter()
                    .find(|&&p| unicode::flags(p) & 128 == 0)
                    .is_some_and(|&p| unicode::flags(p) & 64 != 0)
            {
                "ς".to_owned()
            } else {
                unicode::lower(c)
            }
        };
        let mapped = if kind == "upper" {
            unicode::upper(c)
        } else if kind == "title" {
            if previous { lower() } else { unicode::title(c) }
        } else if kind == "capitalize" && i == 0 {
            unicode::title(c)
        } else {
            lower()
        };
        out.push_str(&mapped);
        previous = f & 64 != 0;
    }
    out
}
pub(super) fn call(s: &Str, name: &str, a: &Args) -> RtResult<Value> {
    let t = s.as_str();
    let v = match name {
        "upper" | "lower" | "title" | "capitalize" => Value::Str(Str::from(mapping(t, name))),
        "strip" | "lstrip" | "rstrip" => {
            let chars = a
                .opt(0, "chars")
                .filter(|v| !v.is_none())
                .map(text)
                .transpose()?;
            let trim = |c: char| chars.map(|x| x.contains(c)).unwrap_or_else(|| is_space(c));
            Value::str(match name {
                "lstrip" => t.trim_start_matches(trim),
                "rstrip" => t.trim_end_matches(trim),
                _ => t.trim_matches(trim),
            })
        }
        "split" => {
            let sep = a
                .opt(0, "sep")
                .filter(|v| !v.is_none())
                .map(text)
                .transpose()?;
            let n = a.int_opt(1, "maxsplit", -1)?;
            let ascii = s.is_ascii();
            let mk = |part: &str| {
                if ascii {
                    Value::Str(Str::from_ascii(part))
                } else {
                    Value::str(part)
                }
            };
            let xs: Vec<Value> = if let Some(sep) = sep {
                if sep.is_empty() {
                    return Err(Fault::wrong_type("empty separator"));
                }
                if n < 0 {
                    t.split(sep).map(mk).collect()
                } else {
                    t.splitn(n as usize + 1, sep).map(mk).collect()
                }
            } else {
                whitespace_split_values(t, n, ascii)
            };
            Value::list(xs)
        }
        "splitlines" => {
            let keep = a
                .opt(0, "keepends")
                .map(Value::as_bool)
                .transpose()?
                .unwrap_or(false);
            Value::list(splitlines_values(t, keep, s.is_ascii()))
        }
        "rsplit" => {
            let sep = a
                .opt(0, "sep")
                .filter(|v| !v.is_none())
                .map(text)
                .transpose()?;
            let n = a.int_opt(1, "maxsplit", -1)?;
            let ascii = s.is_ascii();
            let mk = |part: &str| {
                if ascii {
                    Value::Str(Str::from_ascii(part))
                } else {
                    Value::str(part)
                }
            };
            let xs: Vec<Value> = match sep {
                Some("") => return Err(Fault::wrong_type("empty separator")),
                Some(sep) if n < 0 => t.split(sep).map(mk).collect(),
                Some(sep) => {
                    let mut v: Vec<Value> = t.rsplitn(n as usize + 1, sep).map(mk).collect();
                    v.reverse();
                    v
                }
                None if n < 0 => whitespace_split_values(t, -1, ascii),
                None => {
                    let mut rest = t.trim_end_matches(is_space);
                    let mut v = Vec::new();
                    while !rest.is_empty() {
                        if v.len() as i64 == n {
                            v.push(mk(rest));
                            break;
                        }
                        match rest.rfind(is_space) {
                            Some(i) => {
                                let c = rest[i..].chars().next().map_or(1, char::len_utf8);
                                v.push(mk(&rest[i + c..]));
                                rest = rest[..i].trim_end_matches(is_space);
                            }
                            None => {
                                v.push(mk(rest));
                                break;
                            }
                        }
                    }
                    v.reverse();
                    v
                }
            };
            Value::list(xs)
        }
        "removeprefix" => {
            let p = text(a.req(0, "prefix")?)?;
            Value::str(t.strip_prefix(p).unwrap_or(t))
        }
        "removesuffix" => {
            let p = text(a.req(0, "suffix")?)?;
            Value::str(t.strip_suffix(p).unwrap_or(t))
        }
        "isnumeric" | "isdecimal" => {
            Value::Bool(!t.is_empty() && t.chars().all(|c| if name == "isdecimal" { c.is_ascii_digit() || unicode::flags(c) & 2 != 0 } else { c.is_numeric() }))
        }
        "format" => return super::pystd::format(t, a.args, a.kwargs),
        "join" => {
            // Items may share one large string many times over: size the result first.
            let xs = a.req(0, "xs")?.iter()?.collect::<Vec<_>>();
            let mut size = t.len().saturating_mul(xs.len().saturating_sub(1));
            for v in &xs {
                size = size.saturating_add(text(v)?.len());
            }
            crate::sandbox::reserve(size)?;
            let mut out = String::new();
            out.try_reserve(size).map_err(|_| Fault::out_of_range("string too large"))?;
            for (i, v) in xs.iter().enumerate() {
                if i > 0 {
                    out.push_str(t);
                }
                out.push_str(text(v)?);
            }
            Value::Str(Str::from(out))
        }
        "replace" => {
            let old = text(a.req(0, "old")?)?;
            let new = text(a.req(1, "new")?)?;
            let count = a.int_opt(2, "count", -1)?;
            if new.len() > old.len() {
                // An empty `old` matches between every scalar.
                let found = if old.is_empty() { t.chars().count() + 1 } else { t.matches(old).count() };
                let n = if count < 0 { found } else { found.min(count as usize) };
                crate::sandbox::reserve(t.len().saturating_add(n.saturating_mul(new.len() - old.len())))?;
            }
            let result = if count < 0 {
                t.replace(old, new)
            } else {
                t.replacen(old, new, count as usize)
            };
            Value::Str(Str::from(result))
        }
        "startswith" | "endswith" | "find" | "rfind" | "index" | "count" => {
            let start = a.int_opt(1, "start", 0)?;
            let end = a
                .opt(2, "end")
                .filter(|v| !v.is_none())
                .map(integer)
                .transpose()?
                .unwrap_or(s.len() as i64);
            let adjust = |n: i64| {
                if n < 0 {
                    (n + s.len() as i64).max(0)
                } else {
                    n.min(s.len() as i64)
                }
            };
            let lo = adjust(start) as usize;
            let hi = adjust(end) as usize;
            let invalid = start > s.len() as i64 || hi < lo;
            let part = if invalid {
                ""
            } else {
                &t[s.byte_offset(lo)..s.byte_offset(hi)]
            };
            let needle = a.req(0, "sub")?;
            if name == "startswith" || name == "endswith" {
                let candidates = match needle {
                    Value::Tuple(ts) => ts.as_slice().to_vec(),
                    x => vec![x.clone()],
                };
                let mut found = false;
                for x in candidates {
                    let x = text(&x)?;
                    if !invalid
                        && (if name == "startswith" {
                            part.starts_with(x)
                        } else {
                            part.ends_with(x)
                        })
                    {
                        found = true;
                        break;
                    }
                }
                Value::Bool(found)
            } else {
                let sub = text(needle)?;
                if name == "count" {
                    Value::Int(if invalid {
                        0
                    } else if sub.is_empty() {
                        part.chars().count() as i64 + 1
                    } else {
                        part.matches(sub).count() as i64
                    })
                } else {
                    let pos = if invalid {
                        None
                    } else if name == "rfind" {
                        part.rfind(sub)
                    } else {
                        part.find(sub)
                    };
                    let pos = pos
                        .map(|p| (lo + part[..p].chars().count()) as i64)
                        .unwrap_or(-1);
                    if name == "index" && pos < 0 {
                        return Err(Fault::not_in_list("str"));
                    }
                    Value::Int(pos)
                }
            }
        }
        "isdigit" | "isalpha" | "isalnum" | "isspace" => {
            let bit = match name {
                "isalpha" => 1,
                "isdigit" => 2,
                "isalnum" => 4,
                _ => 8,
            };
            Value::Bool(!t.is_empty() && t.chars().all(|c| unicode::flags(c) & bit != 0))
        }
        "isupper" | "islower" => {
            let bit = if name == "isupper" { 16 } else { 32 };
            let mut cased = false;
            let mut all = true;
            for c in t.chars() {
                let f = unicode::flags(c);
                if f & 64 != 0 {
                    cased = true;
                    all &= f & bit != 0;
                }
            }
            Value::Bool(cased && all)
        }
        "zfill" => {
            let n = a.int_opt(0, "width", 0)?.max(0) as usize;
            let pad = n.saturating_sub(s.len());
            let z = padding("0", pad)?;
            if let Some(sign) = t.chars().next().filter(|c| *c == '+' || *c == '-') {
                Value::str(&format!("{sign}{z}{}", &t[1..]))
            } else {
                Value::str(&(z + t))
            }
        }
        "center" | "ljust" | "rjust" => {
            let width = a.int_opt(0, "width", 0)?;
            let fill = a.text_opt(1, "fillchar", " ")?;
            if fill.chars().count() != 1 {
                return Err(Fault::wrong_type(
                    "fill character must be exactly one scalar",
                ));
            }
            let n = (width.max(0) as usize).saturating_sub(s.len());
            let left = match name {
                "ljust" => 0,
                "rjust" => n,
                _ => n / 2 + (n & width as usize & 1),
            };
            Value::str(&(padding(fill, left)? + t + &padding(fill, n - left)?))
        }
        "partition" => {
            let sep = text(a.req(0, "sep")?)?;
            if sep.is_empty() {
                return Err(Fault::wrong_type("empty separator"));
            }
            let parts = if let Some((x, y)) = t.split_once(sep) {
                [x, sep, y]
            } else {
                [t, "", ""]
            };
            Value::tuple(parts.into_iter().map(Value::str).collect())
        }
        _ => return Err(Fault::wrong_type("unknown str method")),
    };
    Ok(v)
}
pub(super) fn padding(fill: &str, n: usize) -> RtResult<String> {
    let size = n
        .checked_mul(fill.len())
        .ok_or_else(|| Fault::out_of_range("string too large"))?;
    crate::sandbox::reserve(size)?;
    let mut out = String::new();
    out.try_reserve(size)
        .map_err(|_| Fault::out_of_range("string too large"))?;
    for _ in 0..n {
        out.push_str(fill);
    }
    Ok(out)
}
fn whitespace_split_values(s: &str, max: i64, ascii: bool) -> Vec<Value> {
    if ascii {
        let b = s.as_bytes();
        let len = b.len();
        let mut out = Vec::new();
        let mut i = 0;
        let mut n = 0i64;
        while i < len {
            while i < len && is_ascii_py_space(b[i]) {
                i += 1;
            }
            if i >= len {
                break;
            }
            if max >= 0 && n == max {
                out.push(Value::Str(Str::from_ascii(&s[i..])));
                break;
            }
            let start = i;
            while i < len && !is_ascii_py_space(b[i]) {
                i += 1;
            }
            out.push(Value::Str(Str::from_ascii(&s[start..i])));
            n += 1;
        }
        return out;
    }
    let mut rest = s.trim_start_matches(is_space);
    let mut out = Vec::new();
    let mut n = 0;
    while !rest.is_empty() {
        if max >= 0 && n == max {
            out.push(Value::str(rest));
            break;
        }
        if let Some(i) = rest.find(is_space) {
            out.push(Value::str(&rest[..i]));
            rest = rest[i..].trim_start_matches(is_space);
        } else {
            out.push(Value::str(rest));
            break;
        }
        n += 1;
    }
    out
}
fn splitlines_values(s: &str, keep: bool, ascii: bool) -> Vec<Value> {
    let mk = |part: &str| {
        if ascii {
            Value::Str(Str::from_ascii(part))
        } else {
            Value::str(part)
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            let mut end = i + c.len_utf8();
            if c == '\r' && iter.peek().is_some_and(|(_, c)| *c == '\n') {
                end = iter.next().unwrap().0 + 1;
            }
            out.push(mk(&s[start..if keep { end } else { i }]));
            start = end;
        }
    }
    if start < s.len() {
        out.push(mk(&s[start..]));
    }
    out
}
pub(super) fn parse_integer(s: &str, base: i64) -> RtResult<i64> {
    // Fast path for plain ASCII base-10 integers up to 18 digits (guaranteed no i64 overflow).
    if base == 10 {
        let b = s.as_bytes();
        if !b.is_empty() && b.len() <= 18 {
            let (neg, digits) = match b[0] {
                b'-' => (true, &b[1..]),
                b'+' => (false, &b[1..]),
                _ => (false, b),
            };
            if !digits.is_empty() {
                let mut acc: i64 = 0;
                let mut ok = true;
                for &ch in digits {
                    let d = ch.wrapping_sub(b'0');
                    if d < 10 {
                        acc = acc * 10 + d as i64;
                    } else {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    return Ok(if neg { -acc } else { acc });
                }
            }
        }
    }
    let bad = || Fault::new("R217", "invalid literal for int");
    if base != 0 && !(2..=36).contains(&base) {
        return Err(Fault::wrong_type("int base must be 0 or 2 through 36"));
    }
    let s = unicode::decimal_ascii(s);
    let mut s = s.trim_matches(is_space);
    let negative = s.starts_with('-');
    if s.starts_with(['+', '-']) {
        s = &s[1..];
    }
    let mut radix = base as u32;
    let prefix = if s.starts_with("0x") || s.starts_with("0X") {
        16
    } else if s.starts_with("0o") || s.starts_with("0O") {
        8
    } else if s.starts_with("0b") || s.starts_with("0B") {
        2
    } else {
        0
    };
    if radix == 0 {
        radix = if prefix == 0 { 10 } else { prefix };
    }
    let prefixed = prefix == radix;
    if prefixed {
        s = &s[2..];
        if let Some(rest) = s.strip_prefix('_') {
            s = rest;
        }
    }
    if s.is_empty() || s.starts_with('_') || s.ends_with('_') || s.contains("__") {
        return Err(bad());
    }
    let mut result = 0u128;
    for c in s.chars().filter(|&c| c != '_') {
        let digit = c.to_digit(radix).ok_or_else(bad)?;
        result = result
            .checked_mul(radix as u128)
            .and_then(|r| r.checked_add(digit as u128))
            .ok_or_else(|| Fault::out_of_range("int exceeds i64"))?;
    }
    if base == 0 && !prefixed && s.starts_with('0') && result != 0 {
        return Err(bad());
    }
    if negative {
        if result > (1u128 << 63) {
            return Err(Fault::out_of_range("int exceeds i64"));
        }
        Ok(-(result as i128) as i64)
    } else {
        i64::try_from(result).map_err(|_| Fault::out_of_range("int exceeds i64"))
    }
}
