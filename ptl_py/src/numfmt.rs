//! Python number text: `repr`, `round`, `float()`, `int()`, format specs and
//! `%` conversions, matching CPython 3.13 in the C locale.
//!
//! Errors are the CPython message text; `error_kind` gives the exception class.
//! Two limits are left to the caller: CPython's 4300-digit int/str limit, and
//! the time cost of very large ints.

use crate::bigint::BigInt;

/// Largest width or precision a format may ask for.
pub const MAX_WIDTH: usize = 1_000_000;

const TOO_MANY: &str = "Too many decimal digits in format string";
const INT_TOO_BIG: &str = "int too large to convert to float";

/// Exception class of a message returned by this module.
pub fn error_kind(msg: &str) -> &'static str {
    let overflow = msg.starts_with("%c arg not in range")
        || msg.starts_with("Python int too large")
        || msg == INT_TOO_BIG
        || msg == "cannot convert float infinity to integer";
    let type_error = msg.starts_with("%c requires")
        || msg.starts_with("must be real number")
        || msg.contains(" is required, not ");
    if overflow {
        "OverflowError"
    } else if type_error {
        "TypeError"
    } else {
        "ValueError"
    }
}

// ---------------------------------------------------------------------------
// Decimal digits of a float
// ---------------------------------------------------------------------------

/// A non-negative number `0.d1 d2 d3 ... * 10^point`; zero has no digits and
/// point 1. There are never trailing zero digits.
struct Dec {
    d: Vec<u8>,
    point: i64,
}

impl Dec {
    fn zero() -> Dec {
        Dec { d: Vec::new(), point: 1 }
    }

    fn normalize(&mut self) {
        while self.d.last() == Some(&b'0') {
            self.d.pop();
        }
        if self.d.is_empty() {
            self.point = 1;
        }
    }

    /// Keep `keep` significant digits (may be zero or negative), ties to even.
    fn round(&mut self, keep: i64) {
        if keep >= self.d.len() as i64 {
            return;
        }
        if keep < 0 {
            *self = Dec::zero();
            return;
        }
        let k = keep as usize;
        let next = self.d[k];
        let odd = k > 0 && (self.d[k - 1] - b'0') & 1 == 1;
        let up = next > b'5' || (next == b'5' && (self.d.len() > k + 1 || odd));
        self.d.truncate(k);
        if up {
            while self.d.last() == Some(&b'9') {
                self.d.pop();
            }
            match self.d.last_mut() {
                Some(last) => *last += 1,
                None => {
                    self.d.push(b'1');
                    self.point += 1;
                }
            }
        }
        self.normalize();
    }

    /// Digit at position `i` (0 is the first significant digit).
    fn at(&self, i: i64) -> char {
        if i < 0 {
            return '0';
        }
        self.d.get(i as usize).map_or('0', |&c| c as char)
    }
}

/// Split a finite float into `mantissa * 2^exponent` (sign ignored).
fn decompose(x: f64) -> (u64, i32) {
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    let frac = bits & ((1u64 << 52) - 1);
    if exp == 0 {
        (frac, -1074)
    } else {
        (frac | (1u64 << 52), exp - 1075)
    }
}

/// Enough limbs for `mantissa * 5^1074` and `mantissa * 2^971`.
const WIDE: usize = 42;

fn wide_mul(v: &mut [u64; WIDE], len: &mut usize, m: u64) {
    let mut carry = 0u64;
    for x in v.iter_mut().take(*len) {
        let t = u128::from(*x) * u128::from(m) + u128::from(carry);
        *x = t as u64;
        carry = (t >> 64) as u64;
    }
    if carry != 0 && *len < WIDE {
        v[*len] = carry;
        *len += 1;
    }
}

/// The exact decimal expansion of `|x|` (finite).
fn exact(x: f64) -> Dec {
    let (mut m, mut e) = decompose(x);
    if m == 0 {
        return Dec::zero();
    }
    let tz = m.trailing_zeros();
    m >>= tz;
    e += tz as i32;
    let mut v = [0u64; WIDE];
    v[0] = m;
    let mut len = 1usize;
    // value = v * 10^scale
    let mut scale = 0i64;
    if e >= 0 {
        let mut left = e;
        while left > 0 {
            let step = left.min(63);
            wide_mul(&mut v, &mut len, 1u64 << step);
            left -= step;
        }
    } else {
        let mut left = -e;
        while left > 0 {
            let step = left.min(27);
            wide_mul(&mut v, &mut len, 5u64.pow(step as u32));
            left -= step;
        }
        scale = i64::from(e);
    }
    // Digits, least significant first, nine at a time.
    let mut d: Vec<u8> = Vec::with_capacity(len * 20 + 9);
    while len > 0 {
        let mut rem = 0u64;
        for x in v[..len].iter_mut().rev() {
            let hi = (rem << 32) | (*x >> 32);
            let qh = hi / 1_000_000_000;
            let lo = ((hi % 1_000_000_000) << 32) | (*x & 0xffff_ffff);
            let ql = lo / 1_000_000_000;
            rem = lo % 1_000_000_000;
            *x = (qh << 32) | ql;
        }
        while len > 0 && v[len - 1] == 0 {
            len -= 1;
        }
        for _ in 0..9 {
            d.push(b'0' + (rem % 10) as u8);
            rem /= 10;
        }
    }
    while d.last() == Some(&b'0') {
        d.pop();
    }
    d.reverse();
    let mut out = Dec { point: d.len() as i64 + scale, d };
    out.normalize();
    out
}

/// `|x|` rounded to `n >= 1` significant digits, through the exact std formatter (correct
/// rounding, ties to even). Slower exact big-number code serves very long precisions.
fn round_sig(x: f64, n: usize) -> Dec {
    if x == 0.0 {
        return Dec::zero();
    }
    if n > FAST_DIGITS {
        let mut dec = exact(x);
        dec.round(n as i64);
        return dec;
    }
    let mut buf = Buf::new();
    let _ = std::fmt::Write::write_fmt(&mut buf, format_args!("{:.*e}", n - 1, x));
    let t = buf.bytes();
    let epos = t.iter().position(|&c| c == b'e').unwrap_or(t.len());
    let d: Vec<u8> = t[..epos].iter().copied().filter(u8::is_ascii_digit).collect();
    let exp = std::str::from_utf8(&t[(epos + 1).min(t.len())..]).ok().and_then(|e| e.parse::<i64>().ok()).unwrap_or(0);
    let mut out = Dec { d, point: exp + 1 };
    out.normalize();
    out
}

/// `|x|` rounded to `prec` digits after the point (same method as `round_sig`).
fn round_frac(x: f64, prec: usize) -> Dec {
    if x == 0.0 {
        return Dec::zero();
    }
    if prec > FAST_DIGITS || x >= 1e100 {
        let mut dec = exact(x);
        dec.round(dec.point + prec as i64);
        return dec;
    }
    let mut buf = Buf::new();
    let _ = std::fmt::Write::write_fmt(&mut buf, format_args!("{:.*}", prec, x));
    let t = buf.bytes();
    let dot = t.iter().position(|&c| c == b'.').unwrap_or(t.len());
    let mut point = dot as i64;
    let mut d: Vec<u8> = Vec::with_capacity(t.len());
    d.extend(t.iter().copied().filter(u8::is_ascii_digit));
    let lead = d.iter().take_while(|&&c| c == b'0').count();
    d.drain(..lead);
    point -= lead as i64;
    let mut out = Dec { d, point };
    out.normalize();
    out
}

/// Longest precision the std formatter serves (its text always fits the buffer below).
const FAST_DIGITS: usize = 60;

/// A fixed text buffer, so short number text needs no allocation.
struct Buf {
    b: [u8; 512],
    n: usize,
}

impl Buf {
    fn new() -> Buf {
        Buf { b: [0; 512], n: 0 }
    }
    fn bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }
}

impl std::fmt::Write for Buf {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self.n + s.len();
        if end > self.b.len() {
            return Err(std::fmt::Error);
        }
        self.b[self.n..end].copy_from_slice(s.as_bytes());
        self.n = end;
        Ok(())
    }
}

/// The shortest digits that read back as `|x|` (finite).
fn shortest(x: f64) -> Dec {
    if x == 0.0 {
        return Dec::zero();
    }
    let (d, point) = shortest_digits(x.abs());
    let mut out = Dec { point, d };
    out.normalize();
    even_on_tie(x.abs(), &mut out);
    out
}

/// Digits (without a trailing zero check) and decimal point of the std shortest form of `x > 0`.
fn shortest_digits(x: f64) -> (Vec<u8>, i64) {
    let mut buf = Buf::new();
    let _ = std::fmt::Write::write_fmt(&mut buf, format_args!("{:e}", x));
    let t = buf.bytes();
    let epos = t.iter().position(|&c| c == b'e').unwrap_or(t.len());
    let d: Vec<u8> = t[..epos].iter().copied().filter(u8::is_ascii_digit).collect();
    let exp = std::str::from_utf8(&t[(epos + 1).min(t.len())..]).ok().and_then(|e| e.parse::<i64>().ok()).unwrap_or(0);
    (d, exp + 1)
}

/// The even digit string and its scale, when `x` could be exactly halfway between two shortest
/// candidates of `n` digits (the `{:e}` form takes the upper one; CPython takes the even one).
/// This only checks the numbers; the caller must still test that the candidate reads back as `x`.
fn tie_candidate(x: f64, n: usize) -> Option<(u128, i64)> {
    let (m, e) = decompose(x);
    if m == 0 {
        return None;
    }
    let tz = m.trailing_zeros();
    let (m, e) = (m >> tz, e + tz as i32);
    // Only a short non-integer expansion can tie (it then ends in 5).
    if !(-25..0).contains(&e) {
        return None;
    }
    let exact = u128::from(m) * 5u128.pow((-e) as u32);
    // A tie needs exactly one digit more than the shortest form.
    let n = n as u32;
    if n > 20 || exact < 10u128.pow(n) || exact >= 10u128.pow(n + 1) {
        return None;
    }
    let low = exact / 10;
    let even = if low & 1 == 0 { low } else { low + 1 };
    Some((even, i64::from(e) + 1))
}

/// When `x` is exactly halfway between two shortest candidates, `{:e}` takes
/// the upper one; CPython takes the one ending in an even digit.
fn even_on_tie(x: f64, dec: &mut Dec) {
    if dec.d.last().map_or(true, |&c| (c - b'0') & 1 == 0) {
        return;
    }
    let Some((even, scale)) = tie_candidate(x, dec.d.len()) else { return };
    if format!("{}e{}", even, scale).parse::<f64>() == Ok(x) {
        let digits = even.to_string();
        dec.point = digits.len() as i64 + scale;
        dec.d = digits.into_bytes();
        dec.normalize();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Style {
    Repr,
    Exp,
    Fixed,
    General,
}

/// The unsigned text of a number, split where zero padding and grouping apply.
struct Body {
    /// Integer digits (empty for inf and nan).
    int: String,
    /// Fraction, exponent, percent sign, or "inf"/"nan".
    rest: String,
    /// True if the value rounded to zero.
    zero: bool,
}

/// Render `|x|` (finite). `dot0` keeps at least one digit after the point.
fn render(x: f64, style: Style, prec: usize, alt: bool, dot0: bool) -> Body {
    let prec_i = prec as i64;
    let (dec, sci) = match style {
        Style::Repr => {
            let dec = shortest(x);
            let sci = dec.point <= -4 || dec.point > 16;
            (dec, sci)
        }
        Style::Exp => (round_sig(x, prec + 1), true),
        Style::Fixed => (round_frac(x, prec), false),
        Style::General => {
            let p = prec_i.max(1);
            let dec = round_sig(x, p as usize);
            let limit = if dot0 { p - 1 } else { p };
            let sci = dec.point <= -4 || dec.point > limit;
            (dec, sci)
        }
    };
    let point = if sci { 1 } else { dec.point };
    let have = (dec.d.len() as i64 - point).max(0);
    let mut frac = match style {
        Style::Exp | Style::Fixed => prec_i,
        Style::General if alt => (prec_i.max(1) - point).max(0),
        _ => have,
    };
    if !sci && dot0 && frac == 0 {
        frac = 1;
    }
    let mut int = String::new();
    if point <= 0 {
        int.push('0');
    } else {
        int.reserve(point as usize);
        for i in 0..point {
            int.push(dec.at(i));
        }
    }
    let mut rest = String::with_capacity(frac as usize + 8);
    if frac > 0 || alt {
        rest.push('.');
    }
    for i in 0..frac {
        rest.push(dec.at(point + i));
    }
    if sci {
        let exp = dec.point - 1;
        rest.push('e');
        rest.push(if exp < 0 { '-' } else { '+' });
        let a = exp.unsigned_abs();
        if a < 10 {
            rest.push('0');
        }
        rest.push_str(&a.to_string());
    }
    Body { int, rest, zero: dec.d.is_empty() }
}

/// The body for a presentation type, including inf, nan, `%` and upper case.
fn float_body(x: f64, ty: Option<char>, precision: Option<usize>, alt: bool) -> Body {
    let prec = precision.unwrap_or(6);
    let x = if ty == Some('%') { x * 100.0 } else { x };
    let (style, dot0) = match ty {
        None if precision.is_none() => (Style::Repr, true),
        None => (Style::General, true),
        Some('e' | 'E') => (Style::Exp, false),
        Some('f' | 'F' | '%') => (Style::Fixed, false),
        _ => (Style::General, false),
    };
    let mut body = if x.is_finite() {
        render(x.abs(), style, prec, alt, dot0)
    } else {
        let text = if x.is_nan() { "nan" } else { "inf" };
        Body { int: String::new(), rest: text.to_string(), zero: false }
    };
    if matches!(ty, Some('E' | 'F' | 'G')) {
        body.rest.make_ascii_uppercase();
    }
    if ty == Some('%') {
        body.rest.push('%');
    }
    body
}

/// `repr(float)`.
pub fn float_repr(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_string();
    }
    let neg = x.is_sign_negative();
    if x.is_infinite() {
        return if neg { "-inf" } else { "inf" }.to_string();
    }
    if x == 0.0 {
        return if neg { "-0.0" } else { "0.0" }.to_string();
    }
    let ax = x.abs();
    let mut buf = Buf::new();
    let _ = std::fmt::Write::write_fmt(&mut buf, format_args!("{:e}", ax));
    let t = buf.bytes();
    let epos = t.iter().position(|&c| c == b'e').unwrap_or(t.len());
    let mut d = [0u8; 24];
    let mut nd = 0;
    for &c in &t[..epos] {
        if c.is_ascii_digit() && nd < d.len() {
            d[nd] = c;
            nd += 1;
        }
    }
    let exp = std::str::from_utf8(&t[(epos + 1).min(t.len())..]).ok().and_then(|e| e.parse::<i64>().ok()).unwrap_or(0);
    while nd > 1 && d[nd - 1] == b'0' {
        nd -= 1;
    }
    let mut digits: &[u8] = &d[..nd];
    let mut point = exp + 1;
    let tied;
    if (d[nd - 1] - b'0') & 1 == 1 {
        if let Some((even, scale)) = tie_candidate(ax, nd) {
            if format!("{}e{}", even, scale).parse::<f64>() == Ok(ax) {
                let mut text = even.to_string().into_bytes();
                point = text.len() as i64 + scale;
                while text.len() > 1 && text.last() == Some(&b'0') {
                    text.pop();
                }
                tied = text;
                digits = &tied;
            }
        }
    }
    let nd = digits.len() as i64;
    let sci = point <= -4 || point > 16;
    let mut out = String::with_capacity(nd as usize + 8 + (point.unsigned_abs() as usize).min(24));
    if neg {
        out.push('-');
    }
    let text = |ds: &[u8], out: &mut String| out.extend(ds.iter().map(|&c| c as char));
    if sci {
        out.push(digits[0] as char);
        if nd > 1 {
            out.push('.');
            text(&digits[1..], &mut out);
        }
        let e = point - 1;
        out.push('e');
        out.push(if e < 0 { '-' } else { '+' });
        let a = e.unsigned_abs();
        if a < 10 {
            out.push('0');
        }
        let mut nb = [0u8; 4];
        let mut i = nb.len();
        let mut v = a;
        while v > 0 {
            i -= 1;
            nb[i] = b'0' + (v % 10) as u8;
            v /= 10;
        }
        text(&nb[i..], &mut out);
    } else if point <= 0 {
        out.push_str("0.");
        push_n(&mut out, '0', (-point) as usize);
        text(digits, &mut out);
    } else if point >= nd {
        text(digits, &mut out);
        push_n(&mut out, '0', (point - nd) as usize);
        out.push_str(".0");
    } else {
        text(&digits[..point as usize], &mut out);
        out.push('.');
        text(&digits[point as usize..], &mut out);
    }
    out
}

/// `hash(float)`; NaN gives 0.
pub fn float_hash(x: f64) -> i64 {
    const P: u64 = (1 << 61) - 1;
    if x.is_nan() {
        return 0;
    }
    if x.is_infinite() {
        return if x > 0.0 { 314159 } else { -314159 };
    }
    let (m, e) = decompose(x);
    // 2^61 = 1 (mod P), so only the exponent modulo 61 matters.
    let shift = e.rem_euclid(61) as u32;
    let r = ((u128::from(m % P) << shift) % u128::from(P)) as i64;
    let h = if x < 0.0 { -r } else { r };
    if h == -1 {
        -2
    } else {
        h
    }
}

/// `round(x, n)`. An infinite result for finite `x` means CPython raises
/// `OverflowError("rounded value too large to represent")`.
pub fn round_ndigits(x: f64, n: i32) -> f64 {
    if !x.is_finite() || n > 323 {
        return x;
    }
    if n < -308 {
        return 0.0 * x;
    }
    let mut dec = exact(x);
    let keep = dec.point + i64::from(n);
    if keep >= dec.d.len() as i64 {
        return x;
    }
    dec.round(keep);
    let value = if dec.d.is_empty() {
        0.0
    } else {
        let digits: String = dec.d.iter().map(|&c| c as char).collect();
        format!("0.{}e{}", digits, dec.point).parse::<f64>().unwrap_or(f64::INFINITY)
    };
    if x.is_sign_negative() {
        -value
    } else {
        value
    }
}

// ---------------------------------------------------------------------------
// float() and int() of a string
// ---------------------------------------------------------------------------

/// The code point of digit zero in every Unicode 15.1 decimal digit run.
const DIGIT_ZEROS: [u32; 68] = [
    0x30, 0x660, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xA66, 0xAE6, 0xB66, 0xBE6, 0xC66, 0xCE6, 0xD66,
    0xDE6, 0xE50, 0xED0, 0xF20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90,
    0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0,
    0xFF10, 0x104A0, 0x10D30, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0,
    0x11650, 0x116C0, 0x11730, 0x118E0, 0x11950, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16A60,
    0x16AC0, 0x16B50, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140, 0x1E2F0, 0x1E4F0,
    0x1E950, 0x1FBF0,
];

/// Value of a Unicode decimal digit.
pub fn decimal_digit(c: char) -> Option<u8> {
    let c = u32::from(c);
    let i = DIGIT_ZEROS.partition_point(|&z| z <= c);
    let zero = DIGIT_ZEROS.get(i.checked_sub(1)?)?;
    let v = c - zero;
    (v < 10).then_some(v as u8)
}

/// Strip whitespace and turn Unicode digits into ASCII ones.
fn ascii_number(s: &str) -> Option<Vec<u8>> {
    let s = s.trim_matches(char::is_whitespace);
    let mut out = Vec::with_capacity(s.len());
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c as u8);
        } else {
            out.push(b'0' + decimal_digit(c)?);
        }
    }
    Some(out)
}

/// Remove underscores, each of which must sit between two digits.
fn strip_underscores(b: &[u8], radix: u32) -> Option<Vec<u8>> {
    let digit = |c: Option<&u8>| c.map_or(false, |&c| (c as char).is_digit(radix));
    let mut out = Vec::with_capacity(b.len());
    for (i, &c) in b.iter().enumerate() {
        if c != b'_' {
            out.push(c);
        } else if i == 0 || !digit(b.get(i - 1)) || !digit(b.get(i + 1)) {
            return None;
        }
    }
    Some(out)
}

/// `float(str)`.
pub fn parse_float(s: &str) -> Option<f64> {
    // The grammar of Rust and Python agree on plain literals; blanks, underscores and non-ASCII digits take the slow path.
    if let Ok(f) = s.parse::<f64>() { return Some(f) }
    let b = strip_underscores(&ascii_number(s)?, 10)?;
    let body = match b.first() {
        Some(b'+' | b'-') => &b[1..],
        _ => &b[..],
    };
    let word = [&b"inf"[..], b"infinity", b"nan"].iter().any(|w| body.eq_ignore_ascii_case(w));
    if !word {
        let digits = |i: &mut usize| {
            let start = *i;
            while body.get(*i).map_or(false, u8::is_ascii_digit) {
                *i += 1;
            }
            *i - start
        };
        let mut i = 0;
        let mut count = digits(&mut i);
        if body.get(i) == Some(&b'.') {
            i += 1;
            count += digits(&mut i);
        }
        if count == 0 {
            return None;
        }
        if matches!(body.get(i), Some(b'e' | b'E')) {
            i += 1;
            if matches!(body.get(i), Some(b'+' | b'-')) {
                i += 1;
            }
            if digits(&mut i) == 0 {
                return None;
            }
        }
        if i != body.len() {
            return None;
        }
    }
    std::str::from_utf8(&b).ok()?.parse::<f64>().ok()
}

/// `int(str, base)` with `base` 0 or 2..=36.
pub fn parse_int(s: &str, base: u32) -> Option<BigInt> {
    if base != 0 && !(2..=36).contains(&base) {
        return None;
    }
    let b = ascii_number(s)?;
    let (neg, mut body) = match b.split_first() {
        Some((b'-', rest)) => (true, rest),
        Some((b'+', rest)) => (false, rest),
        _ => (false, &b[..]),
    };
    let prefix = match body {
        [b'0', c, ..] => match c.to_ascii_lowercase() {
            b'x' => Some(16),
            b'o' => Some(8),
            b'b' => Some(2),
            _ => None,
        },
        _ => None,
    };
    let radix = match base {
        0 => prefix.unwrap_or(10),
        _ => base,
    };
    let prefixed = prefix == Some(radix);
    if prefixed {
        body = &body[2..];
        if let [b'_', rest @ ..] = body {
            body = rest;
        }
    }
    let digits = strip_underscores(body, radix)?;
    if digits.is_empty() || !digits.iter().all(|&c| (c as char).is_digit(radix)) {
        return None;
    }
    // Base 0 refuses old octal forms such as "0123".
    if base == 0 && !prefixed && digits[0] == b'0' && digits.iter().any(|&c| c != b'0') {
        return None;
    }
    let value = BigInt::parse(std::str::from_utf8(&digits).ok()?, radix)?;
    Some(if neg { value.neg() } else { value })
}

// ---------------------------------------------------------------------------
// Format specs
// ---------------------------------------------------------------------------

/// A parsed format spec. `sign` is `'\0'` when absent; `zero` records the `0`
/// flag (which also sets `fill` to `'0'`); `align` is as written.
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub fill: char,
    pub align: Option<char>,
    pub sign: char,
    pub z: bool,
    pub alt: bool,
    pub zero: bool,
    pub width: usize,
    pub grouping: Option<char>,
    pub precision: Option<usize>,
    pub ty: Option<char>,
}

/// A type code as CPython quotes it in messages.
fn code_name(c: char) -> String {
    let n = u32::from(c);
    if n > 32 && n < 128 {
        c.to_string()
    } else {
        format!("\\x{:x}", n)
    }
}

fn unknown_code(c: char, type_name: &str) -> String {
    format!("Unknown format code '{}' for object of type '{}'", code_name(c), type_name)
}

fn bad_grouping(sep: char, ty: char) -> String {
    format!("Cannot specify '{}' with '{}'.", sep, code_name(ty))
}

/// Read a run of digits; `Err` past `MAX_WIDTH`.
fn read_number(c: &[char], pos: &mut usize) -> Result<Option<usize>, String> {
    let mut out: Option<usize> = None;
    while let Some(d) = c.get(*pos).and_then(|&ch| decimal_digit(ch)) {
        let v = out.unwrap_or(0) * 10 + usize::from(d);
        if v > MAX_WIDTH {
            return Err(TOO_MANY.to_string());
        }
        out = Some(v);
        *pos += 1;
    }
    Ok(out)
}

/// `parse_spec_for` for a value of unnamed type.
pub fn parse_spec(s: &str) -> Result<Spec, String> {
    parse_spec_for(s, "object")
}

/// Parse `[[fill]align][sign][z][#][0][width][grouping][.precision][type]`.
/// `type_name` only appears in the "Invalid format specifier" message.
pub fn parse_spec_for(s: &str, type_name: &str) -> Result<Spec, String> {
    parse_spec_with(s, &|| type_name.to_string())
}

/// `parse_spec_for` with the type name built only for an error message.
pub fn parse_spec_with(s: &str, type_name: &dyn Fn() -> String) -> Result<Spec, String> {
    // Short specs (nearly all) are split into chars on the stack.
    let mut stack = ['\0'; 24];
    let heap: Vec<char>;
    let c: &[char] = if s.len() <= stack.len() {
        let mut n = 0;
        for ch in s.chars() {
            stack[n] = ch;
            n += 1;
        }
        &stack[..n]
    } else {
        heap = s.chars().collect();
        &heap
    };
    let mut spec = Spec {
        fill: ' ',
        align: None,
        sign: '\0',
        z: false,
        alt: false,
        zero: false,
        width: 0,
        grouping: None,
        precision: None,
        ty: None,
    };
    let is_align = |ch: Option<&char>| matches!(ch, Some('<' | '>' | '=' | '^'));
    let mut pos = 0;
    let mut fill_given = false;
    if is_align(c.get(1)) {
        spec.fill = c[0];
        spec.align = Some(c[1]);
        fill_given = true;
        pos = 2;
    } else if is_align(c.first()) {
        spec.align = Some(c[0]);
        pos = 1;
    }
    if let Some(&ch @ ('+' | '-' | ' ')) = c.get(pos) {
        spec.sign = ch;
        pos += 1;
    }
    if c.get(pos) == Some(&'z') {
        spec.z = true;
        pos += 1;
    }
    if c.get(pos) == Some(&'#') {
        spec.alt = true;
        pos += 1;
    }
    if !fill_given && c.get(pos) == Some(&'0') {
        spec.zero = true;
        spec.fill = '0';
        pos += 1;
    }
    spec.width = read_number(&c, &mut pos)?.unwrap_or(0);
    const BOTH: &str = "Cannot specify both ',' and '_'.";
    if c.get(pos) == Some(&',') {
        spec.grouping = Some(',');
        pos += 1;
    }
    if c.get(pos) == Some(&'_') {
        if spec.grouping.is_some() {
            return Err(BOTH.to_string());
        }
        spec.grouping = Some('_');
        pos += 1;
    }
    if c.get(pos) == Some(&',') && spec.grouping == Some('_') {
        return Err(BOTH.to_string());
    }
    if c.get(pos) == Some(&'.') {
        pos += 1;
        match read_number(&c, &mut pos)? {
            Some(p) => spec.precision = Some(p),
            None => return Err("Format specifier missing precision".to_string()),
        }
    }
    if c.len() > pos + 1 {
        return Err(format!(
            "Invalid format specifier '{}' for object of type '{}'",
            s,
            type_name()
        ));
    }
    spec.ty = c.get(pos).copied();
    if let (Some(sep), Some(ty)) = (spec.grouping, spec.ty) {
        let ok = match ty {
            'd' | 'e' | 'f' | 'g' | 'E' | 'G' | '%' | 'F' | '\0' => true,
            'b' | 'o' | 'x' | 'X' => sep == '_',
            _ => false,
        };
        if !ok {
            return Err(bad_grouping(sep, ty));
        }
    }
    Ok(spec)
}

fn check_limits(spec: &Spec) -> Result<(), String> {
    if spec.width > MAX_WIDTH || spec.precision.map_or(false, |p| p > MAX_WIDTH) {
        return Err(TOO_MANY.to_string());
    }
    Ok(())
}

fn push_n(out: &mut String, c: char, n: usize) {
    out.extend(std::iter::repeat(c).take(n));
}

/// Group ASCII digits from the right, zero filling up to `min_width`
/// characters without ever starting on a separator.
fn group(digits: &str, sep: char, size: usize, min_width: usize) -> String {
    let mut parts: Vec<(usize, &str)> = Vec::new();
    let mut remaining = digits.len();
    let mut want = min_width as i64;
    loop {
        let len = size.min(remaining.max(want.max(0) as usize).max(1));
        let take = remaining.min(len);
        parts.push((len - take, &digits[remaining - take..remaining]));
        remaining -= take;
        want -= len as i64;
        if remaining == 0 && want <= 0 {
            break;
        }
        want -= 1;
    }
    let mut out = String::new();
    for (i, (zeros, chunk)) in parts.iter().rev().enumerate() {
        if i > 0 {
            out.push(sep);
        }
        push_n(&mut out, '0', *zeros);
        out.push_str(chunk);
    }
    out
}

/// Assemble a number: padding, sign, prefix, grouped digits and the rest.
fn layout(spec: &Spec, sign: &str, prefix: &str, digits: &str, size: usize, rest: &str) -> String {
    let align = spec.align.unwrap_or(if spec.zero { '=' } else { '>' });
    let fixed = sign.len() + prefix.len() + rest.len();
    let grouped;
    let digits = match spec.grouping {
        Some(sep) if !digits.is_empty() => {
            let min = if spec.fill == '0' && align == '=' {
                spec.width.saturating_sub(fixed)
            } else {
                0
            };
            grouped = group(digits, sep, size, min);
            grouped.as_str()
        }
        _ => digits,
    };
    let pad = spec.width.saturating_sub(fixed + digits.len());
    let (left, middle, right) = match align {
        '<' => (0, 0, pad),
        '^' => (pad / 2, 0, pad - pad / 2),
        '=' => (0, pad, 0),
        _ => (pad, 0, 0),
    };
    let mut out = String::with_capacity(fixed + digits.len() + pad * spec.fill.len_utf8());
    push_n(&mut out, spec.fill, left);
    out.push_str(sign);
    out.push_str(prefix);
    push_n(&mut out, spec.fill, middle);
    out.push_str(digits);
    out.push_str(rest);
    push_n(&mut out, spec.fill, right);
    out
}

fn sign_text(negative: bool, flag: char) -> &'static str {
    match (negative, flag) {
        (true, _) => "-",
        (false, '+') => "+",
        (false, ' ') => " ",
        _ => "",
    }
}

/// `format(float, spec)`.
pub fn format_float(x: f64, spec: &Spec) -> Result<String, String> {
    check_limits(spec)?;
    // CPython treats a literal NUL type code as no type, for floats only.
    let ty = spec.ty.filter(|&c| c != '\0');
    match ty {
        None | Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | 'n' | '%') => {}
        Some(c) => return Err(unknown_code(c, "float")),
    }
    let body = float_body(x, ty, spec.precision, spec.alt);
    let negative = x.is_sign_negative() && !x.is_nan() && !(spec.z && body.zero);
    Ok(layout(spec, sign_text(negative, spec.sign), "", &body.int, 3, &body.rest))
}

/// Checks and layout shared by `format_int` and `format_i64`. `value` is `None`
/// past i64; `digits` renders the magnitude in a radix.
fn format_integer(
    spec: &Spec,
    negative: bool,
    value: Option<i64>,
    digits: &dyn Fn(u32) -> String,
) -> Result<String, String> {
    if spec.precision.is_some() {
        return Err("Precision not allowed in integer format specifier".to_string());
    }
    if spec.z {
        return Err("Negative zero coercion (z) not allowed in integer format specifier".to_string());
    }
    let (radix, prefix, size) = match spec.ty {
        Some('b') => (2, "0b", 4),
        Some('o') => (8, "0o", 4),
        Some('x') => (16, "0x", 4),
        Some('X') => (16, "0X", 4),
        _ => (10, "", 3),
    };
    if spec.ty == Some('c') {
        if spec.sign != '\0' {
            return Err("Sign not allowed with integer format specifier 'c'".to_string());
        }
        if spec.alt {
            return Err(
                "Alternate form (#) not allowed with integer format specifier 'c'".to_string()
            );
        }
        let v = value.ok_or("Python int too large to convert to C long")?;
        if !(0..=0x10ffff).contains(&v) {
            return Err("%c arg not in range(0x110000)".to_string());
        }
        // A lone surrogate cannot be held in a Rust string.
        let ch = char::from_u32(v as u32).unwrap_or('\u{fffd}');
        let align = spec.align.unwrap_or(if spec.zero { '=' } else { '>' });
        let pad = spec.width.saturating_sub(1);
        let left = match align {
            '<' => 0,
            '^' => pad / 2,
            _ => pad,
        };
        let mut out = String::new();
        push_n(&mut out, spec.fill, left);
        out.push(ch);
        push_n(&mut out, spec.fill, pad - left);
        return Ok(out);
    }
    let mut text = digits(radix);
    if spec.ty == Some('X') {
        text.make_ascii_uppercase();
    }
    let prefix = if spec.alt { prefix } else { "" };
    Ok(layout(spec, sign_text(negative, spec.sign), prefix, &text, size, ""))
}

/// `format(int, spec)`.
pub fn format_int(v: &BigInt, spec: &Spec) -> Result<String, String> {
    if let Some(small) = v.to_i64() {
        return format_i64(small, spec);
    }
    check_limits(spec)?;
    match spec.ty {
        None | Some('b' | 'c' | 'd' | 'o' | 'x' | 'X' | 'n') => {
            let negative = v.is_negative();
            format_integer(spec, negative, None, &|radix| {
                let mut s = v.to_string_radix(radix);
                if negative {
                    s.remove(0);
                }
                s
            })
        }
        Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%') => {
            format_float(v.to_f64().ok_or(INT_TOO_BIG)?, spec)
        }
        Some(c) => Err(unknown_code(c, "int")),
    }
}

fn u64_digits(mut v: u64, radix: u32) -> String {
    let radix = u64::from(radix.clamp(2, 36));
    let mut buf = [0u8; 64];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b"0123456789abcdefghijklmnopqrstuvwxyz"[(v % radix) as usize];
        v /= radix;
        if v == 0 || i == 0 {
            break;
        }
    }
    buf[i..].iter().map(|&c| c as char).collect()
}

/// `format(int, spec)` for a value in the i64 range.
pub fn format_i64(v: i64, spec: &Spec) -> Result<String, String> {
    check_limits(spec)?;
    match spec.ty {
        None | Some('b' | 'c' | 'd' | 'o' | 'x' | 'X' | 'n') => {
            format_integer(spec, v < 0, Some(v), &|radix| u64_digits(v.unsigned_abs(), radix))
        }
        Some('e' | 'E' | 'f' | 'F' | 'g' | 'G' | '%') => format_float(v as f64, spec),
        Some(c) => Err(unknown_code(c, "int")),
    }
}

/// `format(str, spec)`.
pub fn format_str(s: &str, spec: &Spec) -> Result<String, String> {
    check_limits(spec)?;
    if let Some(c) = spec.ty {
        if c != 's' {
            return Err(unknown_code(c, "str"));
        }
    }
    if let Some(sep) = spec.grouping {
        return Err(bad_grouping(sep, 's'));
    }
    let what = if spec.sign == ' ' {
        "Space"
    } else if spec.sign != '\0' {
        "Sign"
    } else if spec.z {
        "Negative zero coercion (z)"
    } else if spec.alt {
        "Alternate form (#)"
    } else if spec.align == Some('=') {
        "'=' alignment"
    } else {
        ""
    };
    if !what.is_empty() {
        return Err(format!("{} not allowed in string format specifier", what));
    }
    let s = match spec.precision {
        Some(p) => s.char_indices().nth(p).map_or(s, |(i, _)| &s[..i]),
        None => s,
    };
    if spec.width == 0 {
        return Ok(s.to_string());
    }
    let pad = spec.width.saturating_sub(s.chars().count());
    let left = match spec.align {
        Some('>') => pad,
        Some('^') => pad / 2,
        _ => 0,
    };
    let mut out = String::with_capacity(s.len() + pad * spec.fill.len_utf8());
    push_n(&mut out, spec.fill, left);
    out.push_str(s);
    push_n(&mut out, spec.fill, pad - left);
    Ok(out)
}

// ---------------------------------------------------------------------------
// printf-style conversions
// ---------------------------------------------------------------------------

/// The value for one `%` conversion. For `s`, `r` and `a` pass the text already
/// made by `str()`, `repr()` or `ascii()`.
pub enum PctArg<'a> {
    Int(&'a BigInt),
    Float(f64),
    Str(&'a str),
}

/// Format one `%` conversion (not `%%`). A negative `*` width is the caller's
/// `-` flag plus its absolute value.
pub fn format_percent_one(
    flags: &str,
    width: Option<usize>,
    prec: Option<usize>,
    conv: char,
    arg: PctArg,
) -> Result<String, String> {
    let width = width.unwrap_or(0);
    if width > MAX_WIDTH || prec.map_or(false, |p| p > MAX_WIDTH) {
        return Err(TOO_MANY.to_string());
    }
    let left = flags.contains('-');
    let alt = flags.contains('#');
    let zero = flags.contains('0');
    let flag = if flags.contains('+') {
        '+'
    } else if flags.contains(' ') {
        ' '
    } else {
        '\0'
    };
    // Space padding around text.
    let pad_text = |text: &str| {
        let pad = width.saturating_sub(text.chars().count());
        let mut out = String::with_capacity(text.len() + pad);
        if !left {
            push_n(&mut out, ' ', pad);
        }
        out.push_str(text);
        if left {
            push_n(&mut out, ' ', pad);
        }
        out
    };
    // Numbers may also be zero padded between the prefix and the digits.
    let pad_number = |sign: &str, prefix: &str, body: &str| {
        let pad = width.saturating_sub(sign.len() + prefix.len() + body.len());
        let mut out = String::with_capacity(sign.len() + prefix.len() + body.len() + pad);
        if !left && !zero {
            push_n(&mut out, ' ', pad);
        }
        out.push_str(sign);
        out.push_str(prefix);
        if !left && zero {
            push_n(&mut out, '0', pad);
        }
        out.push_str(body);
        if left {
            push_n(&mut out, ' ', pad);
        }
        out
    };
    match conv {
        's' | 'r' | 'a' => {
            let owned;
            let text = match arg {
                PctArg::Str(s) => s,
                PctArg::Int(v) => {
                    owned = v.to_string_radix(10);
                    &owned
                }
                PctArg::Float(x) => {
                    owned = float_repr(x);
                    &owned
                }
            };
            let text = match prec {
                Some(p) => text.char_indices().nth(p).map_or(text, |(i, _)| &text[..i]),
                None => text,
            };
            Ok(pad_text(text))
        }
        'c' => {
            const NEED: &str = "%c requires int or char";
            let ch = match arg {
                PctArg::Int(v) => {
                    let v = v
                        .to_i64()
                        .filter(|v| (0..=0x10ffff).contains(v))
                        .ok_or("%c arg not in range(0x110000)")?;
                    char::from_u32(v as u32).unwrap_or('\u{fffd}')
                }
                PctArg::Str(s) => {
                    let mut it = s.chars();
                    match (it.next(), it.next()) {
                        (Some(c), None) => c,
                        _ => return Err(NEED.to_string()),
                    }
                }
                PctArg::Float(_) => return Err(NEED.to_string()),
            };
            Ok(pad_text(ch.encode_utf8(&mut [0; 4])))
        }
        'd' | 'i' | 'u' | 'o' | 'x' | 'X' => {
            let decimal = matches!(conv, 'd' | 'i' | 'u');
            let need = if decimal { "a real number" } else { "an integer" };
            let owned;
            let value = match arg {
                PctArg::Int(v) => v,
                PctArg::Float(x) if decimal => {
                    if x.is_nan() {
                        return Err("cannot convert float NaN to integer".to_string());
                    }
                    owned = BigInt::from_f64(x).ok_or("cannot convert float infinity to integer")?;
                    &owned
                }
                PctArg::Float(_) => {
                    return Err(format!("%{} format: {} is required, not float", conv, need))
                }
                PctArg::Str(_) => {
                    return Err(format!("%{} format: {} is required, not str", conv, need))
                }
            };
            let (radix, prefix) = match conv {
                'o' => (8, "0o"),
                'x' => (16, "0x"),
                'X' => (16, "0X"),
                _ => (10, ""),
            };
            let mut digits = value.to_string_radix(radix);
            if value.is_negative() {
                digits.remove(0);
            }
            if conv == 'X' {
                digits.make_ascii_uppercase();
            }
            if let Some(p) = prec {
                if p > digits.len() {
                    let mut padded = String::with_capacity(p);
                    push_n(&mut padded, '0', p - digits.len());
                    padded.push_str(&digits);
                    digits = padded;
                }
            }
            let prefix = if alt { prefix } else { "" };
            Ok(pad_number(sign_text(value.is_negative(), flag), prefix, &digits))
        }
        'e' | 'E' | 'f' | 'F' | 'g' | 'G' => {
            let x = match arg {
                PctArg::Float(x) => x,
                PctArg::Int(v) => v.to_f64().ok_or(INT_TOO_BIG)?,
                PctArg::Str(_) => return Err("must be real number, not str".to_string()),
            };
            let body = float_body(x, Some(conv), prec, alt);
            let text = [body.int.as_str(), body.rest.as_str()].concat();
            let negative = x.is_sign_negative() && !x.is_nan();
            Ok(pad_number(sign_text(negative, flag), "", &text))
        }
        _ => Err("unsupported format character".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn next(state: &mut u64) -> u64 {
        *state ^= *state << 13;
        *state ^= *state >> 7;
        *state ^= *state << 17;
        *state
    }

    /// Floats worth testing: random bit patterns, short binary fractions (ties) and decimal-looking ones.
    fn samples() -> Vec<f64> {
        let mut st = 0x9e3779b97f4a7c15u64;
        let mut v = vec![0.0, 0.5, 1.5, 2.5, 0.125, 0.375, 1e22, 1e23, 5e-324, 1.7976931348623157e308, 9.999999, 0.99999, 123456789.125];
        for _ in 0..3000 {
            let f = f64::from_bits(next(&mut st));
            if f.is_finite() {
                v.push(f.abs());
            }
        }
        for k in 0..3000u64 {
            v.push(k as f64 / 8.0);
            v.push(k as f64 / 1024.0 + 3.0);
            v.push(f64::from_bits(next(&mut st) % (1u64 << 52)) * 1e-3);
            v.push((next(&mut st) % 100000) as f64 / 100.0);
            let m = next(&mut st) % (1 << 20);
            v.push(m as f64 * 2f64.powi(-((next(&mut st) % 30) as i32)));
        }
        v
    }

    fn old_repr(x: f64) -> String {
        if x.is_nan() {
            return "nan".to_string();
        }
        let body = float_body(x, None, None, false);
        let sign = if x.is_sign_negative() { "-" } else { "" };
        [sign, &body.int, &body.rest].concat()
    }

    #[test]
    fn rounded_digits_match_the_exact_expansion() {
        for x in samples() {
            for n in 1..=24usize {
                let mut want = exact(x);
                want.round(n as i64);
                let got = round_sig(x, n);
                assert!(want.d == got.d && want.point == got.point, "sig {x:e} {n}");
            }
            for prec in 0..=20usize {
                let mut want = exact(x);
                want.round(want.point + prec as i64);
                let got = round_frac(x, prec);
                assert!(want.d == got.d && want.point == got.point, "frac {x:e} {prec}");
            }
        }
    }

    #[test]
    fn repr_matches_the_slow_path() {
        for x in samples() {
            for y in [x, -x] {
                assert_eq!(float_repr(y), old_repr(y), "repr {:e}", y);
            }
        }
        for x in [f64::INFINITY, f64::NEG_INFINITY, f64::NAN, 0.0, -0.0] {
            assert_eq!(float_repr(x), old_repr(x));
        }
    }
}
