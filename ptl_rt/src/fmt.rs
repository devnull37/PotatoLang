//! Python-style scalar and collection rendering for Yukon.
//! `ValueRef` is a borrowed formatting view so the value crate can map its
//! 16-byte representation without coupling the numeric implementation to it.

use crate::num::{Number, NumericFault};
use crate::value::Value;

#[derive(Clone, Debug)]
pub enum ValueRef<'a> {
    None,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(&'a str),
    List(Vec<ValueRef<'a>>),
    Tuple(Vec<ValueRef<'a>>),
    Dict(Vec<(ValueRef<'a>, ValueRef<'a>)>),
    Set(Vec<ValueRef<'a>>),
    Record(&'a str, Vec<(&'a str, ValueRef<'a>)>),
    Tensor { dtype: &'a str, shape: Vec<usize>, elements: Vec<ValueRef<'a>> },
    Range { start: i64, stop: i64, step: i64 },
    Function(&'a str),
    TensorValue(&'a crate::Tensor),
    /// Containers nested deeper than `nest::MAX_DEPTH`: printed as `...`.
    Elided,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum FormatFault {
    InvalidSpec,
    WrongType,
    OutOfRange,
}

impl FormatFault {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidSpec | Self::WrongType => "R206",
            Self::OutOfRange => "R202",
        }
    }
}

impl From<NumericFault> for FormatFault {
    fn from(_: NumericFault) -> Self { Self::OutOfRange }
}

pub fn str_value(value: &ValueRef<'_>) -> String {
    match value {
        ValueRef::Str(s) => (*s).to_owned(),
        _ => repr_value(value),
    }
}

pub fn repr_value(value: &ValueRef<'_>) -> String {
    let mut steps = 0usize;
    let mut stopped = false;
    repr_value_inner(value, &mut steps, &mut stopped)
}

fn repr_value_inner(value: &ValueRef<'_>, steps: &mut usize, stopped: &mut bool) -> String {
    if *stopped {
        return "...".into();
    }
    // A view of a runtime value is bounded already; this bounds a deep hand-made view.
    let nested = matches!(value, ValueRef::List(_) | ValueRef::Tuple(_) | ValueRef::Dict(_) | ValueRef::Set(_) | ValueRef::Record(..));
    if nested {
        *steps += 1;
        if *steps & 63 == 0 && crate::sandbox::charge(64).is_err() {
            *stopped = true;
            return "...".into();
        }
    }
    let _level = match nested.then(crate::nest::enter) {
        Some(None) => return "...".into(),
        level => level,
    };
    match value {
        ValueRef::Elided => "...".into(),
        ValueRef::TensorValue(t) => t.repr(),
        ValueRef::None => "None".into(),
        ValueRef::Bool(b) => if *b { "True" } else { "False" }.into(),
        ValueRef::Int(n) => n.to_string(),
        ValueRef::Float(n) => float_repr(*n),
        ValueRef::Str(s) => string_repr(s),
        ValueRef::List(items) => format!("[{}]", join_inner(items, ", ", steps, stopped)),
        ValueRef::Tuple(items) => {
            if items.len() == 1 { format!("({},)", repr_value_inner(&items[0], steps, stopped)) }
            else { format!("({})", join_inner(items, ", ", steps, stopped)) }
        }
        ValueRef::Dict(items) => {
            let mut parts = Vec::with_capacity(items.len());
            for (k, v) in items {
                if *stopped { break; }
                let ks = repr_value_inner(k, steps, stopped);
                if *stopped { break; }
                let vs = repr_value_inner(v, steps, stopped);
                parts.push(format!("{ks}: {vs}"));
            }
            format!("{{{}}}", parts.join(", "))
        }
        ValueRef::Set(items) => if items.is_empty() { "set()".into() }
            else { format!("{{{}}}", join_inner(items, ", ", steps, stopped)) },
        ValueRef::Record(name, fields) => {
            let mut parts = Vec::with_capacity(fields.len());
            for (k, v) in fields {
                if *stopped { break; }
                parts.push(format!("{}={}", k, repr_value_inner(v, steps, stopped)));
            }
            format!("{}({})", name, parts.join(", "))
        }
        ValueRef::Tensor { dtype, shape, elements } => {
            let body = tensor_elements(shape, elements, 0, elements.len() > 1_000);
            format!("tensor({body}, {dtype})")
        }
        ValueRef::Range { start, stop, step } => {
            if *step == 1 { format!("range({start}, {stop})") }
            else { format!("range({start}, {stop}, {step})") }
        }
        ValueRef::Function(name) => format!("<fn {name}>"),
    }
}

/// Borrow a runtime value as a formatter view. This is the integration point
/// for the 16-byte R1a `Value`, including nested COW containers and records.
pub fn view(value: &Value) -> ValueRef<'_> {
    let mut steps = 0usize;
    let mut stopped = false;
    view_inner(value, &mut steps, &mut stopped)
}

fn view_inner<'a>(value: &'a Value, steps: &mut usize, stopped: &mut bool) -> ValueRef<'a> {
    if *stopped {
        return ValueRef::Elided;
    }
    let nested = matches!(value, Value::List(_) | Value::Tuple(_) | Value::Dict(_) | Value::Set(_) | Value::Record(_));
    if nested {
        *steps += 1;
        if *steps & 63 == 0 && crate::sandbox::charge(64).is_err() {
            *stopped = true;
            return ValueRef::Elided;
        }
    }
    let _level = match nested.then(crate::nest::enter) {
        Some(None) => return ValueRef::Elided,
        level => level,
    };
    match value {
        Value::Tensor(t) => ValueRef::TensorValue(t),
        Value::None => ValueRef::None,
        Value::Bool(b) => ValueRef::Bool(*b),
        Value::Int(n) => ValueRef::Int(*n),
        Value::Float(n) => ValueRef::Float(*n),
        Value::Str(s) => ValueRef::Str(s.as_str()),
        Value::List(xs) => {
            if let Some(ints) = xs.as_ints() {
                ValueRef::List(ints.iter().map(|&n| ValueRef::Int(n)).collect())
            } else if let Some(floats) = xs.as_floats() {
                ValueRef::List(floats.iter().map(|&f| ValueRef::Float(f)).collect())
            } else {
                let mut out = Vec::with_capacity(xs.len());
                for v in xs.iter() {
                    if *stopped { break; }
                    out.push(view_inner(v, steps, stopped));
                }
                ValueRef::List(out)
            }
        }
        Value::Tuple(xs) => {
            let mut out = Vec::with_capacity(xs.len());
            for v in xs.iter() {
                if *stopped { break; }
                out.push(view_inner(v, steps, stopped));
            }
            ValueRef::Tuple(out)
        }
        Value::Dict(d) => {
            let mut out = Vec::with_capacity(d.len());
            for (k, v) in d.iter() {
                if *stopped { break; }
                let kv = view_inner(k, steps, stopped);
                if *stopped { break; }
                let vv = view_inner(v, steps, stopped);
                out.push((kv, vv));
            }
            ValueRef::Dict(out)
        }
        Value::Set(s) => {
            let mut out = Vec::with_capacity(s.len());
            for v in s.iter() {
                if *stopped { break; }
                out.push(view_inner(v, steps, stopped));
            }
            ValueRef::Set(out)
        }
        Value::Record(r) => {
            let mut out = Vec::new();
            for (name, value) in r.fields() {
                if *stopped { break; }
                out.push((name.as_str(), view_inner(value, steps, stopped)));
            }
            ValueRef::Record(r.type_name(), out)
        }
        Value::Range(r) => ValueRef::Range { start: r.start(), stop: r.stop(), step: r.step() },
        Value::Func(f) => ValueRef::Function(f.name().as_str()),
    }
}

pub fn repr(value: &Value) -> String { repr_value(&view(value)) }
pub fn str(value: &Value) -> String { str_value(&view(value)) }
pub fn format(value: &Value, spec: &str, conversion: bool) -> Result<String, FormatFault> {
    format_value(&view(value), spec, conversion)
}

fn tensor_elements(shape: &[usize], elements: &[ValueRef<'_>], offset: usize, summarize: bool) -> String {
    if shape.is_empty() { return elements.get(offset).map(repr_value).unwrap_or_else(|| "None".into()); }
    let stride = shape[1..].iter().copied().product::<usize>();
    let len = shape[0];
    let indices: Vec<usize> = if summarize && len > 6 {
        (0..3).chain(len - 3..len).collect()
    } else { (0..len).collect() };
    let mut parts = Vec::with_capacity(indices.len() + 1);
    for index in indices {
        if summarize && len > 6 && index == len - 3 { parts.push("...".into()); }
        parts.push(tensor_elements(&shape[1..], elements, offset + index * stride, summarize));
    }
    format!("[{}]", parts.join(", "))
}

fn join_inner(items: &[ValueRef<'_>], sep: &str, steps: &mut usize, stopped: &mut bool) -> String {
    let mut parts = Vec::with_capacity(items.len());
    for v in items {
        if *stopped { break; }
        parts.push(repr_value_inner(v, steps, stopped));
    }
    parts.join(sep)
}

pub fn string_repr(s: &str) -> String {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    let mut result = String::with_capacity(s.len() + 2);
    result.push(quote);
    for ch in s.chars() {
        match ch {
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '\t' => result.push_str("\\t"),
            c if c == quote => { result.push('\\'); result.push(c); }
            c if c == '\0' => result.push_str("\\x00"),
            c if !python_printable(c) => {
                let code = c as u32;
                if code <= 0xff { result.push_str(&format!("\\x{code:02x}")); }
                else if code <= 0xffff { result.push_str(&format!("\\u{code:04x}")); }
                else { result.push_str(&format!("\\U{code:08x}")); }
            }
            c => result.push(c),
        }
    }
    result.push(quote);
    result
}

fn python_printable(c: char) -> bool {
    let code = c as u32;
    NONPRINTABLE.binary_search_by(|&(start, end)| {
        if code < start { std::cmp::Ordering::Greater }
        else if code > end { std::cmp::Ordering::Less }
        else { std::cmp::Ordering::Equal }
    }).is_err()
}

// Generated from CPython 3.13 `str.isprintable()`; excludes Unicode C/Z categories
// except U+0020. Used only for Python-exact `repr` escaping.
const NONPRINTABLE: &[(u32, u32)] = &[
    (0x0000, 0x001f),
    (0x007f, 0x00a0),
    (0x00ad, 0x00ad),
    (0x0378, 0x0379),
    (0x0380, 0x0383),
    (0x038b, 0x038b),
    (0x038d, 0x038d),
    (0x03a2, 0x03a2),
    (0x0530, 0x0530),
    (0x0557, 0x0558),
    (0x058b, 0x058c),
    (0x0590, 0x0590),
    (0x05c8, 0x05cf),
    (0x05eb, 0x05ee),
    (0x05f5, 0x0605),
    (0x061c, 0x061c),
    (0x06dd, 0x06dd),
    (0x070e, 0x070f),
    (0x074b, 0x074c),
    (0x07b2, 0x07bf),
    (0x07fb, 0x07fc),
    (0x082e, 0x082f),
    (0x083f, 0x083f),
    (0x085c, 0x085d),
    (0x085f, 0x085f),
    (0x086b, 0x086f),
    (0x088f, 0x0897),
    (0x08e2, 0x08e2),
    (0x0984, 0x0984),
    (0x098d, 0x098e),
    (0x0991, 0x0992),
    (0x09a9, 0x09a9),
    (0x09b1, 0x09b1),
    (0x09b3, 0x09b5),
    (0x09ba, 0x09bb),
    (0x09c5, 0x09c6),
    (0x09c9, 0x09ca),
    (0x09cf, 0x09d6),
    (0x09d8, 0x09db),
    (0x09de, 0x09de),
    (0x09e4, 0x09e5),
    (0x09ff, 0x0a00),
    (0x0a04, 0x0a04),
    (0x0a0b, 0x0a0e),
    (0x0a11, 0x0a12),
    (0x0a29, 0x0a29),
    (0x0a31, 0x0a31),
    (0x0a34, 0x0a34),
    (0x0a37, 0x0a37),
    (0x0a3a, 0x0a3b),
    (0x0a3d, 0x0a3d),
    (0x0a43, 0x0a46),
    (0x0a49, 0x0a4a),
    (0x0a4e, 0x0a50),
    (0x0a52, 0x0a58),
    (0x0a5d, 0x0a5d),
    (0x0a5f, 0x0a65),
    (0x0a77, 0x0a80),
    (0x0a84, 0x0a84),
    (0x0a8e, 0x0a8e),
    (0x0a92, 0x0a92),
    (0x0aa9, 0x0aa9),
    (0x0ab1, 0x0ab1),
    (0x0ab4, 0x0ab4),
    (0x0aba, 0x0abb),
    (0x0ac6, 0x0ac6),
    (0x0aca, 0x0aca),
    (0x0ace, 0x0acf),
    (0x0ad1, 0x0adf),
    (0x0ae4, 0x0ae5),
    (0x0af2, 0x0af8),
    (0x0b00, 0x0b00),
    (0x0b04, 0x0b04),
    (0x0b0d, 0x0b0e),
    (0x0b11, 0x0b12),
    (0x0b29, 0x0b29),
    (0x0b31, 0x0b31),
    (0x0b34, 0x0b34),
    (0x0b3a, 0x0b3b),
    (0x0b45, 0x0b46),
    (0x0b49, 0x0b4a),
    (0x0b4e, 0x0b54),
    (0x0b58, 0x0b5b),
    (0x0b5e, 0x0b5e),
    (0x0b64, 0x0b65),
    (0x0b78, 0x0b81),
    (0x0b84, 0x0b84),
    (0x0b8b, 0x0b8d),
    (0x0b91, 0x0b91),
    (0x0b96, 0x0b98),
    (0x0b9b, 0x0b9b),
    (0x0b9d, 0x0b9d),
    (0x0ba0, 0x0ba2),
    (0x0ba5, 0x0ba7),
    (0x0bab, 0x0bad),
    (0x0bba, 0x0bbd),
    (0x0bc3, 0x0bc5),
    (0x0bc9, 0x0bc9),
    (0x0bce, 0x0bcf),
    (0x0bd1, 0x0bd6),
    (0x0bd8, 0x0be5),
    (0x0bfb, 0x0bff),
    (0x0c0d, 0x0c0d),
    (0x0c11, 0x0c11),
    (0x0c29, 0x0c29),
    (0x0c3a, 0x0c3b),
    (0x0c45, 0x0c45),
    (0x0c49, 0x0c49),
    (0x0c4e, 0x0c54),
    (0x0c57, 0x0c57),
    (0x0c5b, 0x0c5c),
    (0x0c5e, 0x0c5f),
    (0x0c64, 0x0c65),
    (0x0c70, 0x0c76),
    (0x0c8d, 0x0c8d),
    (0x0c91, 0x0c91),
    (0x0ca9, 0x0ca9),
    (0x0cb4, 0x0cb4),
    (0x0cba, 0x0cbb),
    (0x0cc5, 0x0cc5),
    (0x0cc9, 0x0cc9),
    (0x0cce, 0x0cd4),
    (0x0cd7, 0x0cdc),
    (0x0cdf, 0x0cdf),
    (0x0ce4, 0x0ce5),
    (0x0cf0, 0x0cf0),
    (0x0cf4, 0x0cff),
    (0x0d0d, 0x0d0d),
    (0x0d11, 0x0d11),
    (0x0d45, 0x0d45),
    (0x0d49, 0x0d49),
    (0x0d50, 0x0d53),
    (0x0d64, 0x0d65),
    (0x0d80, 0x0d80),
    (0x0d84, 0x0d84),
    (0x0d97, 0x0d99),
    (0x0db2, 0x0db2),
    (0x0dbc, 0x0dbc),
    (0x0dbe, 0x0dbf),
    (0x0dc7, 0x0dc9),
    (0x0dcb, 0x0dce),
    (0x0dd5, 0x0dd5),
    (0x0dd7, 0x0dd7),
    (0x0de0, 0x0de5),
    (0x0df0, 0x0df1),
    (0x0df5, 0x0e00),
    (0x0e3b, 0x0e3e),
    (0x0e5c, 0x0e80),
    (0x0e83, 0x0e83),
    (0x0e85, 0x0e85),
    (0x0e8b, 0x0e8b),
    (0x0ea4, 0x0ea4),
    (0x0ea6, 0x0ea6),
    (0x0ebe, 0x0ebf),
    (0x0ec5, 0x0ec5),
    (0x0ec7, 0x0ec7),
    (0x0ecf, 0x0ecf),
    (0x0eda, 0x0edb),
    (0x0ee0, 0x0eff),
    (0x0f48, 0x0f48),
    (0x0f6d, 0x0f70),
    (0x0f98, 0x0f98),
    (0x0fbd, 0x0fbd),
    (0x0fcd, 0x0fcd),
    (0x0fdb, 0x0fff),
    (0x10c6, 0x10c6),
    (0x10c8, 0x10cc),
    (0x10ce, 0x10cf),
    (0x1249, 0x1249),
    (0x124e, 0x124f),
    (0x1257, 0x1257),
    (0x1259, 0x1259),
    (0x125e, 0x125f),
    (0x1289, 0x1289),
    (0x128e, 0x128f),
    (0x12b1, 0x12b1),
    (0x12b6, 0x12b7),
    (0x12bf, 0x12bf),
    (0x12c1, 0x12c1),
    (0x12c6, 0x12c7),
    (0x12d7, 0x12d7),
    (0x1311, 0x1311),
    (0x1316, 0x1317),
    (0x135b, 0x135c),
    (0x137d, 0x137f),
    (0x139a, 0x139f),
    (0x13f6, 0x13f7),
    (0x13fe, 0x13ff),
    (0x1680, 0x1680),
    (0x169d, 0x169f),
    (0x16f9, 0x16ff),
    (0x1716, 0x171e),
    (0x1737, 0x173f),
    (0x1754, 0x175f),
    (0x176d, 0x176d),
    (0x1771, 0x1771),
    (0x1774, 0x177f),
    (0x17de, 0x17df),
    (0x17ea, 0x17ef),
    (0x17fa, 0x17ff),
    (0x180e, 0x180e),
    (0x181a, 0x181f),
    (0x1879, 0x187f),
    (0x18ab, 0x18af),
    (0x18f6, 0x18ff),
    (0x191f, 0x191f),
    (0x192c, 0x192f),
    (0x193c, 0x193f),
    (0x1941, 0x1943),
    (0x196e, 0x196f),
    (0x1975, 0x197f),
    (0x19ac, 0x19af),
    (0x19ca, 0x19cf),
    (0x19db, 0x19dd),
    (0x1a1c, 0x1a1d),
    (0x1a5f, 0x1a5f),
    (0x1a7d, 0x1a7e),
    (0x1a8a, 0x1a8f),
    (0x1a9a, 0x1a9f),
    (0x1aae, 0x1aaf),
    (0x1acf, 0x1aff),
    (0x1b4d, 0x1b4f),
    (0x1b7f, 0x1b7f),
    (0x1bf4, 0x1bfb),
    (0x1c38, 0x1c3a),
    (0x1c4a, 0x1c4c),
    (0x1c89, 0x1c8f),
    (0x1cbb, 0x1cbc),
    (0x1cc8, 0x1ccf),
    (0x1cfb, 0x1cff),
    (0x1f16, 0x1f17),
    (0x1f1e, 0x1f1f),
    (0x1f46, 0x1f47),
    (0x1f4e, 0x1f4f),
    (0x1f58, 0x1f58),
    (0x1f5a, 0x1f5a),
    (0x1f5c, 0x1f5c),
    (0x1f5e, 0x1f5e),
    (0x1f7e, 0x1f7f),
    (0x1fb5, 0x1fb5),
    (0x1fc5, 0x1fc5),
    (0x1fd4, 0x1fd5),
    (0x1fdc, 0x1fdc),
    (0x1ff0, 0x1ff1),
    (0x1ff5, 0x1ff5),
    (0x1fff, 0x200f),
    (0x2028, 0x202f),
    (0x205f, 0x206f),
    (0x2072, 0x2073),
    (0x208f, 0x208f),
    (0x209d, 0x209f),
    (0x20c1, 0x20cf),
    (0x20f1, 0x20ff),
    (0x218c, 0x218f),
    (0x2427, 0x243f),
    (0x244b, 0x245f),
    (0x2b74, 0x2b75),
    (0x2b96, 0x2b96),
    (0x2cf4, 0x2cf8),
    (0x2d26, 0x2d26),
    (0x2d28, 0x2d2c),
    (0x2d2e, 0x2d2f),
    (0x2d68, 0x2d6e),
    (0x2d71, 0x2d7e),
    (0x2d97, 0x2d9f),
    (0x2da7, 0x2da7),
    (0x2daf, 0x2daf),
    (0x2db7, 0x2db7),
    (0x2dbf, 0x2dbf),
    (0x2dc7, 0x2dc7),
    (0x2dcf, 0x2dcf),
    (0x2dd7, 0x2dd7),
    (0x2ddf, 0x2ddf),
    (0x2e5e, 0x2e7f),
    (0x2e9a, 0x2e9a),
    (0x2ef4, 0x2eff),
    (0x2fd6, 0x2fef),
    (0x3000, 0x3000),
    (0x3040, 0x3040),
    (0x3097, 0x3098),
    (0x3100, 0x3104),
    (0x3130, 0x3130),
    (0x318f, 0x318f),
    (0x31e4, 0x31ee),
    (0x321f, 0x321f),
    (0xa48d, 0xa48f),
    (0xa4c7, 0xa4cf),
    (0xa62c, 0xa63f),
    (0xa6f8, 0xa6ff),
    (0xa7cb, 0xa7cf),
    (0xa7d2, 0xa7d2),
    (0xa7d4, 0xa7d4),
    (0xa7da, 0xa7f1),
    (0xa82d, 0xa82f),
    (0xa83a, 0xa83f),
    (0xa878, 0xa87f),
    (0xa8c6, 0xa8cd),
    (0xa8da, 0xa8df),
    (0xa954, 0xa95e),
    (0xa97d, 0xa97f),
    (0xa9ce, 0xa9ce),
    (0xa9da, 0xa9dd),
    (0xa9ff, 0xa9ff),
    (0xaa37, 0xaa3f),
    (0xaa4e, 0xaa4f),
    (0xaa5a, 0xaa5b),
    (0xaac3, 0xaada),
    (0xaaf7, 0xab00),
    (0xab07, 0xab08),
    (0xab0f, 0xab10),
    (0xab17, 0xab1f),
    (0xab27, 0xab27),
    (0xab2f, 0xab2f),
    (0xab6c, 0xab6f),
    (0xabee, 0xabef),
    (0xabfa, 0xabff),
    (0xd7a4, 0xd7af),
    (0xd7c7, 0xd7ca),
    (0xd7fc, 0xd7ff),
    (0xe000, 0xf8ff),
    (0xfa6e, 0xfa6f),
    (0xfada, 0xfaff),
    (0xfb07, 0xfb12),
    (0xfb18, 0xfb1c),
    (0xfb37, 0xfb37),
    (0xfb3d, 0xfb3d),
    (0xfb3f, 0xfb3f),
    (0xfb42, 0xfb42),
    (0xfb45, 0xfb45),
    (0xfbc3, 0xfbd2),
    (0xfd90, 0xfd91),
    (0xfdc8, 0xfdce),
    (0xfdd0, 0xfdef),
    (0xfe1a, 0xfe1f),
    (0xfe53, 0xfe53),
    (0xfe67, 0xfe67),
    (0xfe6c, 0xfe6f),
    (0xfe75, 0xfe75),
    (0xfefd, 0xff00),
    (0xffbf, 0xffc1),
    (0xffc8, 0xffc9),
    (0xffd0, 0xffd1),
    (0xffd8, 0xffd9),
    (0xffdd, 0xffdf),
    (0xffe7, 0xffe7),
    (0xffef, 0xfffb),
    (0xfffe, 0xffff),
    (0x1000c, 0x1000c),
    (0x10027, 0x10027),
    (0x1003b, 0x1003b),
    (0x1003e, 0x1003e),
    (0x1004e, 0x1004f),
    (0x1005e, 0x1007f),
    (0x100fb, 0x100ff),
    (0x10103, 0x10106),
    (0x10134, 0x10136),
    (0x1018f, 0x1018f),
    (0x1019d, 0x1019f),
    (0x101a1, 0x101cf),
    (0x101fe, 0x1027f),
    (0x1029d, 0x1029f),
    (0x102d1, 0x102df),
    (0x102fc, 0x102ff),
    (0x10324, 0x1032c),
    (0x1034b, 0x1034f),
    (0x1037b, 0x1037f),
    (0x1039e, 0x1039e),
    (0x103c4, 0x103c7),
    (0x103d6, 0x103ff),
    (0x1049e, 0x1049f),
    (0x104aa, 0x104af),
    (0x104d4, 0x104d7),
    (0x104fc, 0x104ff),
    (0x10528, 0x1052f),
    (0x10564, 0x1056e),
    (0x1057b, 0x1057b),
    (0x1058b, 0x1058b),
    (0x10593, 0x10593),
    (0x10596, 0x10596),
    (0x105a2, 0x105a2),
    (0x105b2, 0x105b2),
    (0x105ba, 0x105ba),
    (0x105bd, 0x105ff),
    (0x10737, 0x1073f),
    (0x10756, 0x1075f),
    (0x10768, 0x1077f),
    (0x10786, 0x10786),
    (0x107b1, 0x107b1),
    (0x107bb, 0x107ff),
    (0x10806, 0x10807),
    (0x10809, 0x10809),
    (0x10836, 0x10836),
    (0x10839, 0x1083b),
    (0x1083d, 0x1083e),
    (0x10856, 0x10856),
    (0x1089f, 0x108a6),
    (0x108b0, 0x108df),
    (0x108f3, 0x108f3),
    (0x108f6, 0x108fa),
    (0x1091c, 0x1091e),
    (0x1093a, 0x1093e),
    (0x10940, 0x1097f),
    (0x109b8, 0x109bb),
    (0x109d0, 0x109d1),
    (0x10a04, 0x10a04),
    (0x10a07, 0x10a0b),
    (0x10a14, 0x10a14),
    (0x10a18, 0x10a18),
    (0x10a36, 0x10a37),
    (0x10a3b, 0x10a3e),
    (0x10a49, 0x10a4f),
    (0x10a59, 0x10a5f),
    (0x10aa0, 0x10abf),
    (0x10ae7, 0x10aea),
    (0x10af7, 0x10aff),
    (0x10b36, 0x10b38),
    (0x10b56, 0x10b57),
    (0x10b73, 0x10b77),
    (0x10b92, 0x10b98),
    (0x10b9d, 0x10ba8),
    (0x10bb0, 0x10bff),
    (0x10c49, 0x10c7f),
    (0x10cb3, 0x10cbf),
    (0x10cf3, 0x10cf9),
    (0x10d28, 0x10d2f),
    (0x10d3a, 0x10e5f),
    (0x10e7f, 0x10e7f),
    (0x10eaa, 0x10eaa),
    (0x10eae, 0x10eaf),
    (0x10eb2, 0x10efc),
    (0x10f28, 0x10f2f),
    (0x10f5a, 0x10f6f),
    (0x10f8a, 0x10faf),
    (0x10fcc, 0x10fdf),
    (0x10ff7, 0x10fff),
    (0x1104e, 0x11051),
    (0x11076, 0x1107e),
    (0x110bd, 0x110bd),
    (0x110c3, 0x110cf),
    (0x110e9, 0x110ef),
    (0x110fa, 0x110ff),
    (0x11135, 0x11135),
    (0x11148, 0x1114f),
    (0x11177, 0x1117f),
    (0x111e0, 0x111e0),
    (0x111f5, 0x111ff),
    (0x11212, 0x11212),
    (0x11242, 0x1127f),
    (0x11287, 0x11287),
    (0x11289, 0x11289),
    (0x1128e, 0x1128e),
    (0x1129e, 0x1129e),
    (0x112aa, 0x112af),
    (0x112eb, 0x112ef),
    (0x112fa, 0x112ff),
    (0x11304, 0x11304),
    (0x1130d, 0x1130e),
    (0x11311, 0x11312),
    (0x11329, 0x11329),
    (0x11331, 0x11331),
    (0x11334, 0x11334),
    (0x1133a, 0x1133a),
    (0x11345, 0x11346),
    (0x11349, 0x1134a),
    (0x1134e, 0x1134f),
    (0x11351, 0x11356),
    (0x11358, 0x1135c),
    (0x11364, 0x11365),
    (0x1136d, 0x1136f),
    (0x11375, 0x113ff),
    (0x1145c, 0x1145c),
    (0x11462, 0x1147f),
    (0x114c8, 0x114cf),
    (0x114da, 0x1157f),
    (0x115b6, 0x115b7),
    (0x115de, 0x115ff),
    (0x11645, 0x1164f),
    (0x1165a, 0x1165f),
    (0x1166d, 0x1167f),
    (0x116ba, 0x116bf),
    (0x116ca, 0x116ff),
    (0x1171b, 0x1171c),
    (0x1172c, 0x1172f),
    (0x11747, 0x117ff),
    (0x1183c, 0x1189f),
    (0x118f3, 0x118fe),
    (0x11907, 0x11908),
    (0x1190a, 0x1190b),
    (0x11914, 0x11914),
    (0x11917, 0x11917),
    (0x11936, 0x11936),
    (0x11939, 0x1193a),
    (0x11947, 0x1194f),
    (0x1195a, 0x1199f),
    (0x119a8, 0x119a9),
    (0x119d8, 0x119d9),
    (0x119e5, 0x119ff),
    (0x11a48, 0x11a4f),
    (0x11aa3, 0x11aaf),
    (0x11af9, 0x11aff),
    (0x11b0a, 0x11bff),
    (0x11c09, 0x11c09),
    (0x11c37, 0x11c37),
    (0x11c46, 0x11c4f),
    (0x11c6d, 0x11c6f),
    (0x11c90, 0x11c91),
    (0x11ca8, 0x11ca8),
    (0x11cb7, 0x11cff),
    (0x11d07, 0x11d07),
    (0x11d0a, 0x11d0a),
    (0x11d37, 0x11d39),
    (0x11d3b, 0x11d3b),
    (0x11d3e, 0x11d3e),
    (0x11d48, 0x11d4f),
    (0x11d5a, 0x11d5f),
    (0x11d66, 0x11d66),
    (0x11d69, 0x11d69),
    (0x11d8f, 0x11d8f),
    (0x11d92, 0x11d92),
    (0x11d99, 0x11d9f),
    (0x11daa, 0x11edf),
    (0x11ef9, 0x11eff),
    (0x11f11, 0x11f11),
    (0x11f3b, 0x11f3d),
    (0x11f5a, 0x11faf),
    (0x11fb1, 0x11fbf),
    (0x11ff2, 0x11ffe),
    (0x1239a, 0x123ff),
    (0x1246f, 0x1246f),
    (0x12475, 0x1247f),
    (0x12544, 0x12f8f),
    (0x12ff3, 0x12fff),
    (0x13430, 0x1343f),
    (0x13456, 0x143ff),
    (0x14647, 0x167ff),
    (0x16a39, 0x16a3f),
    (0x16a5f, 0x16a5f),
    (0x16a6a, 0x16a6d),
    (0x16abf, 0x16abf),
    (0x16aca, 0x16acf),
    (0x16aee, 0x16aef),
    (0x16af6, 0x16aff),
    (0x16b46, 0x16b4f),
    (0x16b5a, 0x16b5a),
    (0x16b62, 0x16b62),
    (0x16b78, 0x16b7c),
    (0x16b90, 0x16e3f),
    (0x16e9b, 0x16eff),
    (0x16f4b, 0x16f4e),
    (0x16f88, 0x16f8e),
    (0x16fa0, 0x16fdf),
    (0x16fe5, 0x16fef),
    (0x16ff2, 0x16fff),
    (0x187f8, 0x187ff),
    (0x18cd6, 0x18cff),
    (0x18d09, 0x1afef),
    (0x1aff4, 0x1aff4),
    (0x1affc, 0x1affc),
    (0x1afff, 0x1afff),
    (0x1b123, 0x1b131),
    (0x1b133, 0x1b14f),
    (0x1b153, 0x1b154),
    (0x1b156, 0x1b163),
    (0x1b168, 0x1b16f),
    (0x1b2fc, 0x1bbff),
    (0x1bc6b, 0x1bc6f),
    (0x1bc7d, 0x1bc7f),
    (0x1bc89, 0x1bc8f),
    (0x1bc9a, 0x1bc9b),
    (0x1bca0, 0x1ceff),
    (0x1cf2e, 0x1cf2f),
    (0x1cf47, 0x1cf4f),
    (0x1cfc4, 0x1cfff),
    (0x1d0f6, 0x1d0ff),
    (0x1d127, 0x1d128),
    (0x1d173, 0x1d17a),
    (0x1d1eb, 0x1d1ff),
    (0x1d246, 0x1d2bf),
    (0x1d2d4, 0x1d2df),
    (0x1d2f4, 0x1d2ff),
    (0x1d357, 0x1d35f),
    (0x1d379, 0x1d3ff),
    (0x1d455, 0x1d455),
    (0x1d49d, 0x1d49d),
    (0x1d4a0, 0x1d4a1),
    (0x1d4a3, 0x1d4a4),
    (0x1d4a7, 0x1d4a8),
    (0x1d4ad, 0x1d4ad),
    (0x1d4ba, 0x1d4ba),
    (0x1d4bc, 0x1d4bc),
    (0x1d4c4, 0x1d4c4),
    (0x1d506, 0x1d506),
    (0x1d50b, 0x1d50c),
    (0x1d515, 0x1d515),
    (0x1d51d, 0x1d51d),
    (0x1d53a, 0x1d53a),
    (0x1d53f, 0x1d53f),
    (0x1d545, 0x1d545),
    (0x1d547, 0x1d549),
    (0x1d551, 0x1d551),
    (0x1d6a6, 0x1d6a7),
    (0x1d7cc, 0x1d7cd),
    (0x1da8c, 0x1da9a),
    (0x1daa0, 0x1daa0),
    (0x1dab0, 0x1deff),
    (0x1df1f, 0x1df24),
    (0x1df2b, 0x1dfff),
    (0x1e007, 0x1e007),
    (0x1e019, 0x1e01a),
    (0x1e022, 0x1e022),
    (0x1e025, 0x1e025),
    (0x1e02b, 0x1e02f),
    (0x1e06e, 0x1e08e),
    (0x1e090, 0x1e0ff),
    (0x1e12d, 0x1e12f),
    (0x1e13e, 0x1e13f),
    (0x1e14a, 0x1e14d),
    (0x1e150, 0x1e28f),
    (0x1e2af, 0x1e2bf),
    (0x1e2fa, 0x1e2fe),
    (0x1e300, 0x1e4cf),
    (0x1e4fa, 0x1e7df),
    (0x1e7e7, 0x1e7e7),
    (0x1e7ec, 0x1e7ec),
    (0x1e7ef, 0x1e7ef),
    (0x1e7ff, 0x1e7ff),
    (0x1e8c5, 0x1e8c6),
    (0x1e8d7, 0x1e8ff),
    (0x1e94c, 0x1e94f),
    (0x1e95a, 0x1e95d),
    (0x1e960, 0x1ec70),
    (0x1ecb5, 0x1ed00),
    (0x1ed3e, 0x1edff),
    (0x1ee04, 0x1ee04),
    (0x1ee20, 0x1ee20),
    (0x1ee23, 0x1ee23),
    (0x1ee25, 0x1ee26),
    (0x1ee28, 0x1ee28),
    (0x1ee33, 0x1ee33),
    (0x1ee38, 0x1ee38),
    (0x1ee3a, 0x1ee3a),
    (0x1ee3c, 0x1ee41),
    (0x1ee43, 0x1ee46),
    (0x1ee48, 0x1ee48),
    (0x1ee4a, 0x1ee4a),
    (0x1ee4c, 0x1ee4c),
    (0x1ee50, 0x1ee50),
    (0x1ee53, 0x1ee53),
    (0x1ee55, 0x1ee56),
    (0x1ee58, 0x1ee58),
    (0x1ee5a, 0x1ee5a),
    (0x1ee5c, 0x1ee5c),
    (0x1ee5e, 0x1ee5e),
    (0x1ee60, 0x1ee60),
    (0x1ee63, 0x1ee63),
    (0x1ee65, 0x1ee66),
    (0x1ee6b, 0x1ee6b),
    (0x1ee73, 0x1ee73),
    (0x1ee78, 0x1ee78),
    (0x1ee7d, 0x1ee7d),
    (0x1ee7f, 0x1ee7f),
    (0x1ee8a, 0x1ee8a),
    (0x1ee9c, 0x1eea0),
    (0x1eea4, 0x1eea4),
    (0x1eeaa, 0x1eeaa),
    (0x1eebc, 0x1eeef),
    (0x1eef2, 0x1efff),
    (0x1f02c, 0x1f02f),
    (0x1f094, 0x1f09f),
    (0x1f0af, 0x1f0b0),
    (0x1f0c0, 0x1f0c0),
    (0x1f0d0, 0x1f0d0),
    (0x1f0f6, 0x1f0ff),
    (0x1f1ae, 0x1f1e5),
    (0x1f203, 0x1f20f),
    (0x1f23c, 0x1f23f),
    (0x1f249, 0x1f24f),
    (0x1f252, 0x1f25f),
    (0x1f266, 0x1f2ff),
    (0x1f6d8, 0x1f6db),
    (0x1f6ed, 0x1f6ef),
    (0x1f6fd, 0x1f6ff),
    (0x1f777, 0x1f77a),
    (0x1f7da, 0x1f7df),
    (0x1f7ec, 0x1f7ef),
    (0x1f7f1, 0x1f7ff),
    (0x1f80c, 0x1f80f),
    (0x1f848, 0x1f84f),
    (0x1f85a, 0x1f85f),
    (0x1f888, 0x1f88f),
    (0x1f8ae, 0x1f8af),
    (0x1f8b2, 0x1f8ff),
    (0x1fa54, 0x1fa5f),
    (0x1fa6e, 0x1fa6f),
    (0x1fa7d, 0x1fa7f),
    (0x1fa89, 0x1fa8f),
    (0x1fabe, 0x1fabe),
    (0x1fac6, 0x1facd),
    (0x1fadc, 0x1fadf),
    (0x1fae9, 0x1faef),
    (0x1faf9, 0x1faff),
    (0x1fb93, 0x1fb93),
    (0x1fbcb, 0x1fbef),
    (0x1fbfa, 0x1ffff),
    (0x2a6e0, 0x2a6ff),
    (0x2b73a, 0x2b73f),
    (0x2b81e, 0x2b81f),
    (0x2cea2, 0x2ceaf),
    (0x2ebe1, 0x2ebef),
    (0x2ee5e, 0x2f7ff),
    (0x2fa1e, 0x2ffff),
    (0x3134b, 0x3134f),
    (0x323b0, 0xe00ff),
    (0xe01f0, 0x10ffff),
];
struct StackBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackBuf<N> {
    #[inline]
    fn new() -> Self {
        Self { buf: [0u8; N], len: 0 }
    }
    #[inline]
    fn as_str(&self) -> &str {
        // SAFETY: only valid UTF-8 from `fmt::Write::write_str` is pushed.
        unsafe { std::str::from_utf8_unchecked(&self.buf[..self.len]) }
    }
}

impl<const N: usize> std::fmt::Write for StackBuf<N> {
    #[inline]
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let bytes = s.as_bytes();
        if self.len + bytes.len() > N {
            return Err(std::fmt::Error);
        }
        self.buf[self.len..self.len + bytes.len()].copy_from_slice(bytes);
        self.len += bytes.len();
        Ok(())
    }
}

#[cold]
#[inline(never)]
fn tie_break_cpython(abs_val: f64, digits: &mut [u8; 32], dlen: &mut usize, decimal_at: i32) {
    let Ok(s) = std::str::from_utf8(&digits[..*dlen]) else { return };
    let Ok(current) = s.parse::<u64>() else { return };
    let mut ref_buf = StackBuf::<64>::new();
    if std::fmt::Write::write_fmt(&mut ref_buf, format_args!("{:.34e}", abs_val)).is_err() {
        return;
    }
    let reference = ref_buf.as_str();
    let Some(e_at) = reference.find('e') else { return };
    let mut ref_digits: i128 = 0;
    for &b in reference[..e_at].as_bytes() {
        if b != b'.' {
            ref_digits = ref_digits * 10 + (b - b'0') as i128;
        }
    }
    let Ok(ref_exp) = reference[e_at + 1..].parse::<i32>() else { return };
    let order = decimal_at - *dlen as i32;
    let target_bits = abs_val.to_bits();
    let mut best = current;
    let mut best_score = i128::MAX;
    let mut lo_bound = 1u64;
    for _ in 1..*dlen {
        lo_bound = lo_bound.saturating_mul(10);
    }
    let hi_bound = lo_bound.saturating_mul(10);
    let mut sp_buf = StackBuf::<40>::new();
    for candidate in [current.checked_sub(1), Some(current), current.checked_add(1)].into_iter().flatten() {
        if candidate < lo_bound || candidate >= hi_bound {
            continue;
        }
        sp_buf.len = 0;
        if std::fmt::Write::write_fmt(&mut sp_buf, format_args!("{candidate}e{order}")).is_err() {
            continue;
        }
        if sp_buf.as_str().parse::<f64>().ok().map(f64::to_bits) != Some(target_bits) {
            continue;
        }
        let scale = order - ref_exp + 34;
        if !(0..=36).contains(&scale) {
            continue;
        }
        let scaled = (candidate as i128) * 10i128.pow(scale as u32);
        let score = (scaled - ref_digits).abs();
        if score < best_score || (score == best_score && candidate & 1 == 0 && best & 1 != 0) {
            best = candidate;
            best_score = score;
        }
    }
    if best != current {
        let mut tmp = [0u8; 24];
        let mut p = tmp.len();
        let mut v = best;
        while v > 0 {
            p -= 1;
            tmp[p] = b'0' + (v % 10) as u8;
            v /= 10;
        }
        let n = tmp.len() - p;
        digits[..n].copy_from_slice(&tmp[p..]);
        *dlen = n;
    }
}

/// Append Python's shortest round-trip float spelling directly to `out` with zero heap allocations.
pub fn push_float_repr(value: f64, out: &mut String) {
    if value.is_nan() {
        out.push_str("nan");
        return;
    }
    if value == f64::INFINITY {
        out.push_str("inf");
        return;
    }
    if value == f64::NEG_INFINITY {
        out.push_str("-inf");
        return;
    }
    if value == 0.0 {
        out.push_str(if value.is_sign_negative() { "-0.0" } else { "0.0" });
        return;
    }
    let negative = value.is_sign_negative();
    let abs_val = value.abs();
    let mut raw = StackBuf::<64>::new();
    let _ = std::fmt::Write::write_fmt(&mut raw, format_args!("{:?}", abs_val));
    let bytes = raw.as_str().as_bytes();
    let (mantissa, exponent) = match bytes.iter().position(|&b| b == b'e' || b == b'E') {
        Some(i) => {
            let exp = unsafe { std::str::from_utf8_unchecked(&bytes[i + 1..]) }
                .parse::<i32>()
                .unwrap();
            (&bytes[..i], exp)
        }
        None => (bytes, 0),
    };
    let before_dot = mantissa.iter().position(|&b| b == b'.').unwrap_or(mantissa.len()) as i32;
    let mut digits = [0u8; 32];
    let mut dlen = 0usize;
    let mut leading = 0usize;
    let mut seen_nonzero = false;
    for &b in mantissa {
        if b == b'.' {
            continue;
        }
        if !seen_nonzero {
            if b == b'0' {
                leading += 1;
                continue;
            }
            seen_nonzero = true;
        }
        if dlen < digits.len() {
            digits[dlen] = b;
            dlen += 1;
        }
    }
    if dlen == 0 {
        digits[0] = b'0';
        dlen = 1;
    }
    let decimal_at = before_dot + exponent - leading as i32;
    while dlen > 1 && digits[dlen - 1] == b'0' {
        dlen -= 1;
    }
    // For normal f64 with <= 15 decimal digits, 1 decimal ULP (>= 1e-15 * x) exceeds 1 binary ULP
    // (<= 2.22e-16 * x), so no neighboring spelling can round-trip to the same f64.
    // Only 16+ digit normal floats or subnormals can ever have a halfway tie vs CPython.
    if dlen >= 16 || abs_val.is_subnormal() {
        tie_break_cpython(abs_val, &mut digits, &mut dlen, decimal_at);
    }
    if negative {
        out.push('-');
    }
    let dstr = unsafe { std::str::from_utf8_unchecked(&digits[..dlen]) };
    let sci_exp = decimal_at - 1;
    if (-4..16).contains(&sci_exp) {
        if decimal_at <= 0 {
            out.push_str("0.");
            for _ in 0..(-decimal_at) as usize {
                out.push('0');
            }
            out.push_str(dstr);
        } else if decimal_at as usize >= dlen {
            out.push_str(dstr);
            for _ in 0..(decimal_at as usize - dlen) {
                out.push('0');
            }
            out.push_str(".0");
        } else {
            let at = decimal_at as usize;
            out.push_str(&dstr[..at]);
            out.push('.');
            out.push_str(&dstr[at..]);
        }
    } else {
        out.push(digits[0] as char);
        if dlen > 1 {
            out.push('.');
            out.push_str(&dstr[1..]);
        }
        out.push('e');
        out.push(if sci_exp >= 0 { '+' } else { '-' });
        let e = sci_exp.unsigned_abs();
        if e < 10 {
            out.push('0');
            out.push((b'0' + e as u8) as char);
        } else if e < 100 {
            out.push((b'0' + (e / 10) as u8) as char);
            out.push((b'0' + (e % 10) as u8) as char);
        } else {
            out.push((b'0' + (e / 100) as u8) as char);
            out.push((b'0' + ((e / 10) % 10) as u8) as char);
            out.push((b'0' + (e % 10) as u8) as char);
        }
    }
}

/// Python's shortest round-trip spelling, including its fixed/scientific cutoff.
pub fn float_repr(value: f64) -> String {
    let mut out = String::with_capacity(24);
    push_float_repr(value, &mut out);
    out
}

#[derive(Clone, Debug)]
struct Spec {
    fill: char,
    align: Option<char>,
    sign: char,
    alternate: bool,
    zero: bool,
    width: usize,
    grouping: Option<char>,
    precision: Option<usize>,
    kind: Option<char>,
}

fn parse_spec(input: &str) -> Result<Spec, FormatFault> {
    let mut chars = input.chars().peekable();
    let mut out = Spec { fill: ' ', align: None, sign: '-', alternate: false, zero: false,
        width: 0, grouping: None, precision: None, kind: None };
    let first = chars.next();
    if let Some(c) = first {
        if matches!(chars.peek(), Some('<' | '>' | '^' | '=')) {
            out.fill = c;
            out.align = chars.next();
        } else if matches!(c, '<' | '>' | '^' | '=') { out.align = Some(c); }
        else { chars = input.chars().peekable(); }
    }
    if matches!(chars.peek(), Some('+' | '-' | ' ')) { out.sign = chars.next().unwrap(); }
    if chars.peek() == Some(&'#') { chars.next(); out.alternate = true; }
    if chars.peek() == Some(&'0') { chars.next(); out.zero = true; }
    while let Some(c @ '0'..='9') = chars.peek().copied() {
        chars.next();
        out.width = out.width.checked_mul(10).and_then(|n| n.checked_add(c as usize - '0' as usize))
            .filter(|n| *n <= 1_000_000).ok_or(FormatFault::InvalidSpec)?;
    }
    if matches!(chars.peek(), Some(',' | '_')) { out.grouping = chars.next(); }
    if chars.peek() == Some(&'.') {
        chars.next();
        let mut precision = 0usize;
        let mut any = false;
        while let Some(c @ '0'..='9') = chars.peek().copied() {
            chars.next(); any = true;
            precision = precision.checked_mul(10).and_then(|n| n.checked_add(c as usize - '0' as usize))
                .filter(|n| *n <= 100_000).ok_or(FormatFault::InvalidSpec)?;
        }
        if !any { return Err(FormatFault::InvalidSpec); }
        out.precision = Some(precision);
    }
    out.kind = chars.next();
    if chars.next().is_some() { return Err(FormatFault::InvalidSpec); }
    Ok(out)
}

/// `conversion` is the f-string `!r` flag; pass `true` only for that spelling.
pub fn format_value(value: &ValueRef<'_>, spec: &str, conversion: bool) -> Result<String, FormatFault> {
    if conversion {
        let rendered = repr_value(value);
        return format_value(&ValueRef::Str(&rendered), spec, false);
    }
    let spec = parse_spec(spec)?;
    let (raw, prefix_len, numeric) = match value {
        ValueRef::Int(n) => format_int(*n, &spec)?,
        ValueRef::Float(n) => format_float(*n, &spec)?,
        ValueRef::Bool(b) if !spec_is_empty(&spec) => format_int(i64::from(*b), &spec)?,
        ValueRef::Str(s) => {
            if spec.sign != '-' || spec.alternate || spec.grouping.is_some()
                || !matches!(spec.kind, None | Some('s')) || spec.align == Some('=') {
                return Err(FormatFault::WrongType);
            }
            let text = if let Some(p) = spec.precision { s.chars().take(p).collect() } else { (*s).to_owned() };
            (text, 0, false)
        }
        _ if spec_is_empty(&spec) => (str_value(value), 0, false),
        _ => return Err(FormatFault::WrongType),
    };
    Ok(align(raw, prefix_len, numeric, &spec))
}

pub enum FormatPart<'a> {
    Literal(&'a str),
    Field { value: ValueRef<'a>, spec: &'a str, repr: bool },
}

pub fn render_fstring(parts: &[FormatPart<'_>]) -> Result<String, FormatFault> {
    let mut result = String::new();
    for part in parts {
        match part {
            FormatPart::Literal(s) => result.push_str(s),
            FormatPart::Field { value, spec, repr } => result.push_str(&format_value(value, spec, *repr)?),
        }
    }
    Ok(result)
}

fn spec_is_empty(spec: &Spec) -> bool {
    spec.fill == ' ' && spec.align.is_none() && spec.sign == '-' && !spec.alternate
        && !spec.zero && spec.width == 0 && spec.grouping.is_none()
        && spec.precision.is_none() && spec.kind.is_none()
}

fn format_int(n: i64, spec: &Spec) -> Result<(String, usize, bool), FormatFault> {
    let kind = spec.kind.unwrap_or('d');
    if !matches!(kind, 'd' | 'x' | 'X' | 'o' | 'b' | 'c' | 'f' | 'F' | 'e' | 'E' | 'g' | 'G' | '%') {
        return Err(FormatFault::InvalidSpec);
    }
    if matches!(kind, 'f' | 'F' | 'e' | 'E' | 'g' | 'G' | '%') { return format_float(n as f64, spec); }
    if spec.precision.is_some() { return Err(FormatFault::InvalidSpec); }
    if kind == 'c' {
        let ch = char::from_u32(n.try_into().map_err(|_| FormatFault::OutOfRange)?)
            .ok_or(FormatFault::OutOfRange)?;
        return Ok((ch.to_string(), 0, false));
    }
    let sign = if n < 0 { "-" } else if spec.sign == '+' { "+" } else if spec.sign == ' ' { " " } else { "" };
    let magnitude = n.unsigned_abs();
    let (digits, base_prefix) = match kind {
        'd' => (magnitude.to_string(), ""),
        'x' => (format!("{magnitude:x}"), if spec.alternate { "0x" } else { "" }),
        'X' => (format!("{magnitude:X}"), if spec.alternate { "0X" } else { "" }),
        'o' => (format!("{magnitude:o}"), if spec.alternate { "0o" } else { "" }),
        'b' => (format!("{magnitude:b}"), if spec.alternate { "0b" } else { "" }),
        _ => unreachable!(),
    };
    if spec.grouping == Some(',') && kind != 'd' { return Err(FormatFault::InvalidSpec); }
    let group = if kind == 'd' { 3 } else { 4 };
    let digits = if let Some(sep) = spec.grouping { grouped(&digits, sep, group) } else { digits };
    let raw = format!("{sign}{base_prefix}{digits}");
    Ok((raw, sign.len() + base_prefix.len(), true))
}

fn format_float(n: f64, spec: &Spec) -> Result<(String, usize, bool), FormatFault> {
    if n.is_nan() { return Err(FormatFault::OutOfRange); }
    if spec.kind.is_none() && spec.precision.is_none() && !spec.alternate {
        let mut raw = float_repr(n);
        if let Some(sep) = spec.grouping {
            if let Some(exp) = raw.find('e') { raw = format!("{}{}", group_float(&raw[..exp], sep), &raw[exp..]); }
            else { raw = group_float(&raw, sep); }
        }
        let prefix = if raw.starts_with('-') { 1 } else if spec.sign == '+' { raw.insert(0, '+'); 1 }
            else if spec.sign == ' ' { raw.insert(0, ' '); 1 } else { 0 };
        return Ok((raw, prefix, true));
    }
    let kind = spec.kind.unwrap_or('g');
    if !matches!(kind, 'f' | 'F' | 'e' | 'E' | 'g' | 'G' | '%') { return Err(FormatFault::InvalidSpec); }
    let precision = spec.precision.unwrap_or(6).min(100_000);
    let (body, suffix) = if n.is_infinite() {
        (if kind.is_ascii_uppercase() { "INF".to_owned() } else { "inf".to_owned() }, if kind == '%' { "%" } else { "" })
    } else {
        match kind {
            'f' | 'F' => (format!("{:.*}", precision, n.abs()), ""),
            'e' | 'E' => (scientific(n.abs(), precision, kind == 'E', spec.alternate), ""),
            '%' => (format!("{:.*}", precision, n.abs() * 100.0), "%"),
            'g' | 'G' => (general(n.abs(), precision, kind == 'G', spec.alternate), ""),
            _ => unreachable!(),
        }
    };
    let sign = if n.is_sign_negative() { "-" } else if spec.sign == '+' { "+" } else if spec.sign == ' ' { " " } else { "" };
    let mut body = body;
    if let Some(sep) = spec.grouping {
        if let Some(exp) = body.find(['e', 'E']) {
            body = format!("{}{}", group_float(&body[..exp], sep), &body[exp..]);
        } else { body = group_float(&body, sep); }
    }
    if spec.alternate && !body.contains('.') && !body.contains("inf") && !body.contains("INF") {
        if let Some(i) = body.find(['e', 'E']) { body.insert(i, '.'); }
        else { body.push('.'); }
    }
    Ok((format!("{sign}{body}{suffix}"), sign.len(), true))
}

fn scientific(n: f64, precision: usize, upper: bool, alternate: bool) -> String {
    let s = format!("{:.*e}", precision, n);
    let i = s.find('e').unwrap();
    let mut mantissa = s[..i].to_owned();
    if alternate && !mantissa.contains('.') { mantissa.push('.'); }
    let exp: i32 = s[i + 1..].parse().unwrap();
    format!("{}{}{}{:02}", mantissa, if upper { 'E' } else { 'e' },
        if exp < 0 { '-' } else { '+' }, exp.abs())
}

fn general(n: f64, precision: usize, upper: bool, alternate: bool) -> String {
    let p = precision.max(1);
    let exp = if n == 0.0 { 0 } else {
        let s = format!("{:e}", n);
        s[s.find('e').unwrap() + 1..].parse::<i32>().unwrap()
    };
    // The choice uses the exponent after rounding to the requested precision.
    let rounded = scientific(n, p.saturating_sub(1), false, false);
    let e: i32 = rounded[rounded.find('e').unwrap() + 1..].parse().unwrap();
    let mut result = if e < -4 || e >= p as i32 {
        scientific(n, p - 1, upper, alternate)
    } else {
        let places = (p as i32 - 1 - e).max(0) as usize;
        format!("{:.*}", places, n)
    };
    if !alternate {
        if let Some(i) = result.find(['e', 'E']) {
            let (m, e) = result.split_at(i);
            result = format!("{}{}", trim_zeroes(m), e);
        } else { result = trim_zeroes(&result); }
    }
    let _ = exp;
    result
}

fn trim_zeroes(s: &str) -> String {
    if !s.contains('.') { return s.to_owned(); }
    let s = s.trim_end_matches('0');
    s.trim_end_matches('.').to_owned()
}

fn grouped(s: &str, sep: char, chunk: usize) -> String {
    let mut out = String::with_capacity(s.len() + s.len() / chunk);
    for (i, ch) in s.chars().enumerate() {
        if i != 0 && (s.len() - i) % chunk == 0 { out.push(sep); }
        out.push(ch);
    }
    out
}

fn group_float(s: &str, sep: char) -> String {
    let (whole, frac) = s.split_once('.').unwrap_or((s, ""));
    let whole = grouped(whole, sep, 3);
    if frac.is_empty() { if s.ends_with('.') { format!("{whole}.") } else { whole } }
    else { format!("{whole}.{frac}") }
}

fn align(raw: String, prefix_len: usize, numeric: bool, spec: &Spec) -> String {
    let alignment = spec.align.unwrap_or(if numeric { '>' } else { '<' });
    let alignment = if spec.zero && spec.align.is_none() && numeric { '=' } else { alignment };
    let fill = if spec.zero && spec.fill == ' ' { '0' } else { spec.fill };
    if numeric && alignment == '=' && fill == '0' {
        if let Some(sep) = spec.grouping {
            if raw.chars().count() >= spec.width {
                return raw;
            }
            // Zero digits go in front of the whole part until the grouped text is wide enough:
            // count them first, then group once (linear in the width).
            let body = &raw[prefix_len..];
            let split = body.find(['.', 'e', 'E', '%']).unwrap_or(body.len());
            let whole = body[..split].replace(sep, "");
            let chunk = if matches!(spec.kind, Some('x' | 'X' | 'o' | 'b')) { 4 } else { 3 };
            let fixed = raw[..prefix_len].chars().count() + body[split..].chars().count();
            let grouped_len = |digits: usize| digits + digits.saturating_sub(1) / chunk;
            let mut digits = whole.chars().count() + 1;
            while fixed + grouped_len(digits) < spec.width {
                digits += 1;
            }
            let padded = "0".repeat(digits - whole.chars().count()) + &whole;
            return format!("{}{}{}", &raw[..prefix_len], grouped(&padded, sep, chunk), &body[split..]);
        }
    }
    let length = raw.chars().count();
    let padding = spec.width.saturating_sub(length);
    if padding == 0 { return raw; }
    let pad = |n| fill.to_string().repeat(n);
    match alignment {
        '<' => format!("{}{}", raw, pad(padding)),
        '^' => format!("{}{}{}", pad(padding / 2), raw, pad(padding - padding / 2)),
        '=' => format!("{}{}{}", &raw[..prefix_len], pad(padding), &raw[prefix_len..]),
        _ => format!("{}{}", pad(padding), raw),
    }
}

pub fn format_number(number: Number, spec: &str) -> Result<String, FormatFault> {
    match number {
        Number::Int(n) => format_value(&ValueRef::Int(n), spec, false),
        Number::Float(n) => format_value(&ValueRef::Float(n), spec, false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    #[test]
    fn repr_examples() {
        assert_eq!(float_repr(1e20), "1e+20");
        assert_eq!(float_repr(1e-5), "1e-05");
        assert_eq!(float_repr(-0.0), "-0.0");
        assert_eq!(repr_value(&ValueRef::List(vec![ValueRef::Str("a"), ValueRef::Int(1),
            ValueRef::Float(2.5), ValueRef::Bool(true), ValueRef::None])), "['a', 1, 2.5, True, None]");
        assert_eq!(repr_value(&ValueRef::Tuple(vec![ValueRef::Int(1)])), "(1,)");
    }

    #[test]
    fn format_examples() {
        assert_eq!(format_number(Number::Int(1234567), ",d").unwrap(), "1,234,567");
        assert_eq!(format_number(Number::Int(-255), "#010x").unwrap(), "-0x00000ff");
        assert_eq!(format_number(Number::Float(12.5), ">10.2f").unwrap(), "     12.50");
        assert_eq!(format_value(&ValueRef::Str("éclair"), ".2s", false).unwrap(), "éc");
        assert_eq!(format_value(&ValueRef::Str("a"), "", true).unwrap(), "'a'");
        assert_eq!(render_fstring(&[
            FormatPart::Literal("x="),
            FormatPart::Field { value: ValueRef::Float(1.25), spec: ".2f", repr: false },
            FormatPart::Literal("; "),
            FormatPart::Field { value: ValueRef::Str("hi"), spec: "", repr: true },
        ]).unwrap(), "x=1.25; 'hi'");
    }

    #[test]
    fn composite_values() {
        assert_eq!(repr_value(&ValueRef::Dict(vec![(ValueRef::Str("a"), ValueRef::Int(1))])), "{'a': 1}");
        assert_eq!(repr_value(&ValueRef::Set(vec![])), "set()");
        assert_eq!(repr_value(&ValueRef::Record("Point", vec![("x", ValueRef::Float(1.0)),
            ("y", ValueRef::Float(2.0))])), "Point(x=1.0, y=2.0)");
        assert_eq!(repr_value(&ValueRef::Tensor { dtype: "f32", shape: vec![1, 2],
            elements: vec![ValueRef::Float(1.0), ValueRef::Float(2.0)] }),
            "tensor([[1.0, 2.0]], f32)");
    }

    #[test]
    fn runtime_value_adapter() {
        use crate::record::{Record, RecordType};
        let list = Value::list(vec![Value::str("a"), Value::Int(1), Value::Float(2.5),
            Value::Bool(true), Value::None]);
        assert_eq!(repr(&list), "['a', 1, 2.5, True, None]");
        assert_eq!(str(&Value::str("a")), "a");
        let record = Value::Record(Record::new(RecordType::new("Point", &["x", "y"]),
            vec![Value::Float(1.0), Value::Float(2.0)]).unwrap());
        assert_eq!(repr(&record), "Point(x=1.0, y=2.0)");
    }

    const SPECS: &[&str] = &["", "10", "+010d", "0=10d", "#x", "#010x", ",d", "_b",
        "^12", "*>12.3s", ".2f", "+.3e", ".4g", "10.2%", "#.0f", ",.2f",
        "010.2f", ".1g", "s", ".2s", "x", "d", "#o", "_x", "<12.4g",
        "^12.2f", " 12.2f", "+12", "0=12", ".0e", "010,d", "+010,d",
        "010_.2f", "0=+12,d", "0=+12_.2f", "#.0g", ",.0f",
        "010", ">010d", "<010d", "^010d", "*>010d"];

    fn format_case(i: usize) -> (ValueRef<'static>, &'static str) {
        let x = (i as u64).wrapping_mul(0x9e3779b97f4a7c15).rotate_left(23);
        let value = match i % 5 {
            0 => ValueRef::Int(x as i64),
            1 => ValueRef::Float((x as i64 % 10_000_000) as f64 / 128.0),
            2 => ValueRef::Str("a'éclair"),
            3 => ValueRef::Bool(i & 1 == 0),
            _ => ValueRef::None,
        };
        (value, SPECS[(i / 5) % SPECS.len()])
    }

    #[test]
    fn hundred_thousand_specs_match_cpython_313() {
        let Ok(version) = Command::new("python3").arg("-c").arg("import sys; print(sys.version_info[:2])").output() else { return; };
        if !String::from_utf8_lossy(&version.stdout).contains("(3, 13)") { return; }
        const CASES: usize = 100_000;
        let script = r#"import sys
for line in sys.stdin:
    kind, value, spec = line.rstrip('\n').split('\t')
    v = int(value) if kind == 'i' else float(value) if kind == 'f' else value if kind == 's' else kind == 't' if kind in 'tb' else None
    try: print(format(v, spec).encode('utf8').hex())
    except (TypeError, ValueError, OverflowError): print('!')
"#;
        let mut child = Command::new("python3").arg("-c").arg(script)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            for i in 0..CASES {
                let (value, spec) = format_case(i);
                let (kind, val) = match value {
                    ValueRef::Int(n) => ('i', n.to_string()),
                    ValueRef::Float(n) => ('f', n.to_string()),
                    ValueRef::Str(s) => ('s', s.to_owned()),
                    ValueRef::Bool(true) => ('t', "1".into()),
                    ValueRef::Bool(false) => ('b', "0".into()),
                    _ => ('n', "0".into()),
                };
                writeln!(stdin, "{kind}\t{val}\t{spec}").unwrap();
            }
        });
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert!(output.status.success());
        let lines = String::from_utf8(output.stdout).unwrap();
        assert_eq!(lines.lines().count(), CASES);
        for (i, expected) in lines.lines().enumerate() {
            let (value, spec) = format_case(i);
            let actual = match format_value(&value, spec, false) {
                Ok(s) => s.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>(),
                Err(_) => "!".into(),
            };
            assert_eq!(actual, expected, "case {i}: {value:?} spec {spec:?}");
        }
    }

    #[test]
    fn random_float_repr_matches_cpython_313() {
        let Ok(version) = Command::new("python3").arg("-c").arg("import sys; print(sys.version_info[:2])").output() else { return; };
        if !String::from_utf8_lossy(&version.stdout).contains("(3, 13)") { return; }
        const CASES: u64 = 100_000;
        let script = r#"import sys, struct
for line in sys.stdin:
    bits = int(line, 16)
    value = struct.unpack('>d', bits.to_bytes(8, 'big'))[0]
    print(repr(value))
"#;
        let mut child = Command::new("python3").arg("-c").arg(script)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            for i in 0..CASES {
                let mut bits = i.wrapping_mul(0x9e3779b97f4a7c15).rotate_left(19);
                if bits & 0x7ff0000000000000 == 0x7ff0000000000000 { bits ^= 0x0010000000000000; }
                writeln!(stdin, "{bits:016x}").unwrap();
            }
        });
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert!(output.status.success());
        let expected = String::from_utf8(output.stdout).unwrap();
        assert_eq!(expected.lines().count(), CASES as usize);
        for (i, text) in expected.lines().enumerate() {
            let mut bits = (i as u64).wrapping_mul(0x9e3779b97f4a7c15).rotate_left(19);
            if bits & 0x7ff0000000000000 == 0x7ff0000000000000 { bits ^= 0x0010000000000000; }
            assert_eq!(float_repr(f64::from_bits(bits)), text, "float bits {bits:016x}");
        }
    }

    #[test]
    fn unicode_string_repr_matches_cpython_313() {
        let Ok(version) = Command::new("python3").arg("-c").arg("import sys; print(sys.version_info[:2])").output() else { return; };
        if !String::from_utf8_lossy(&version.stdout).contains("(3, 13)") { return; }
        const CASES: u32 = 100_000;
        let script = "import sys\nfor line in sys.stdin:\n print(repr(chr(int(line))).encode('utf8').hex())";
        let mut child = Command::new("python3").arg("-c").arg(script)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            for i in 0..CASES {
                let mut cp = (i.wrapping_mul(0x9e3779b9) % 0x110000) as u32;
                if (0xd800..=0xdfff).contains(&cp) { cp = 0x20; }
                writeln!(stdin, "{cp}").unwrap();
            }
        });
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert!(output.status.success());
        let expected = String::from_utf8(output.stdout).unwrap();
        assert_eq!(expected.lines().count(), CASES as usize);
        for (i, text) in expected.lines().enumerate() {
            let mut cp = ((i as u32).wrapping_mul(0x9e3779b9) % 0x110000) as u32;
            if (0xd800..=0xdfff).contains(&cp) { cp = 0x20; }
            let actual = string_repr(&char::from_u32(cp).unwrap().to_string());
            let hex = actual.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>();
            assert_eq!(hex, text, "code point U+{cp:04X}");
        }
    }

    #[test]
    fn hundred_thousand_float_formats_match_cpython_313() {
        let Ok(version) = Command::new("python3").arg("-c").arg("import sys; print(sys.version_info[:2])").output() else { return; };
        if !String::from_utf8_lossy(&version.stdout).contains("(3, 13)") { return; }
        const CASES: u64 = 100_000;
        const KINDS: &[char] = &['f', 'e', 'g', '%', 'F', 'E', 'G'];
        let case = |i: u64| {
            let mut bits = i.wrapping_mul(0x9e3779b97f4a7c15).rotate_left(27);
            if bits & 0x7ff0000000000000 == 0x7ff0000000000000 { bits ^= 0x0010000000000000; }
            let value = f64::from_bits(bits);
            let kind = KINDS[(i % KINDS.len() as u64) as usize];
            let precision = (i / 7 % 13) as usize;
            let width = (i / 91 % 20) as usize;
            let grouping = if i % 11 == 0 { "," } else if i % 13 == 0 { "_" } else { "" };
            let sign = if i % 17 == 0 { "+" } else { "" };
            let spec = format!("{sign}{width}{grouping}.{precision}{kind}");
            (value, spec)
        };
        let script = "import sys\nfor line in sys.stdin:\n v,s=line.rstrip('\\n').split('\\t')\n try: print(format(float(v),s).encode('utf8').hex())\n except (ValueError,OverflowError): print('!')";
        let mut child = Command::new("python3").arg("-c").arg(script)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            for i in 0..CASES {
                let (value, spec) = case(i);
                writeln!(stdin, "{value}\t{spec}").unwrap();
            }
        });
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert!(output.status.success());
        let lines = String::from_utf8(output.stdout).unwrap();
        assert_eq!(lines.lines().count(), CASES as usize);
        for (i, expected) in lines.lines().enumerate() {
            let (value, spec) = case(i as u64);
            let actual = match format_value(&ValueRef::Float(value), &spec, false) {
                Ok(s) => s.as_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>(),
                Err(_) => "!".into(),
            };
            assert_eq!(actual, expected, "format({value:?}, {spec:?}) at case {i}");
        }
    }
}
