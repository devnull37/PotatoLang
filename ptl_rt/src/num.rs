//! Yukon scalar arithmetic. No operation here silently creates a scalar NaN.
//! The interpreter and compiled tiers can use the same fault codes.

use crate::error::Fault;
use crate::value::Value;

/// `a / b` for ints: correctly rounded (Python's `int.__truediv__`). `b` must not be 0. The same
/// function as in `ptl_jit`: both tiers must round alike.
pub fn int_truediv(a: i64, b: i64) -> f64 {
    const LIM: u64 = 1 << 53;
    if a.unsigned_abs() <= LIM && b.unsigned_abs() <= LIM {
        // Both convert exactly, so one IEEE division is correctly rounded.
        return a as f64 / b as f64;
    }
    let neg = (a < 0) != (b < 0);
    let (x, y) = (a.unsigned_abs() as u128, b.unsigned_abs() as u128);
    if x == 0 {
        return if neg { -0.0 } else { 0.0 };
    }
    // Scale x so the quotient has >= 62 significant bits, keep a sticky bit for the remainder,
    // and let the (correctly rounded) u128 -> f64 conversion do the single rounding.
    let bits = 128 - x.leading_zeros();
    let s = 126 - bits;
    let n = x << s;
    let q = n / y;
    let sticky = (n % y != 0) as u128;
    let q2 = (q << 1) | sticky;
    let scale = f64::from_bits(((1023 - (s as u64 + 1)) as u64) << 52);
    let r = q2 as f64 * scale;
    if neg {
        -r
    } else {
        r
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Number {
    Int(i64),
    Float(f64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NumericFault {
    DivideByZero,
    OutOfRange,
    BadConversion,
    WrongType,
}

impl NumericFault {
    pub const fn code(self) -> &'static str {
        match self {
            Self::DivideByZero => "R201",
            Self::OutOfRange => "R202",
            Self::BadConversion => "R217",
            Self::WrongType => "R206",
        }
    }

    pub fn into_fault(self, context: &str, integer_overflow: bool) -> Fault {
        let fault = Fault::new(self.code(), match self {
            Self::DivideByZero => format!("{context}: division by zero"),
            Self::OutOfRange => format!("{context}: number out of range"),
            Self::BadConversion => format!("{context}: bad numeric conversion"),
            Self::WrongType => format!("{context}: expected an int or float"),
        });
        if integer_overflow && self == Self::OutOfRange {
            fault.with_hint("int is i64; Python's big integers are not provided")
        } else { fault }
    }
}

pub type NumericResult = Result<Number, NumericFault>;

impl Number {
    #[inline]
    pub fn from_value(value: &Value) -> NumericResult {
        match value {
            Value::Int(n) => Ok(Self::Int(*n)),
            Value::Bool(b) => Ok(Self::Int(i64::from(*b))),
            Value::Float(n) => Self::float(*n),
            _ => Err(NumericFault::WrongType),
        }
    }

    #[inline]
    pub fn into_value(self) -> Value {
        match self { Self::Int(n) => Value::Int(n), Self::Float(n) => Value::Float(n) }
    }

    #[inline]
    pub fn float(value: f64) -> NumericResult {
        checked_float(value).map(Self::Float)
    }

    #[inline]
    pub fn as_float(self) -> f64 {
        match self { Self::Int(n) => n as f64, Self::Float(n) => n }
    }

    #[inline]
    pub fn neg(self) -> NumericResult {
        match self {
            Self::Int(n) => n.checked_neg().map(Self::Int).ok_or(NumericFault::OutOfRange),
            Self::Float(n) => Self::float(-n),
        }
    }

    #[inline]
    pub fn abs(self) -> NumericResult {
        match self {
            Self::Int(n) => n.checked_abs().map(Self::Int).ok_or(NumericFault::OutOfRange),
            Self::Float(n) => Self::float(n.abs()),
        }
    }

    #[inline]
    pub fn add(self, rhs: Self) -> NumericResult {
        binary(self, rhs, i64::checked_add, |a, b| a + b)
    }

    #[inline]
    pub fn sub(self, rhs: Self) -> NumericResult {
        binary(self, rhs, i64::checked_sub, |a, b| a - b)
    }

    #[inline]
    pub fn mul(self, rhs: Self) -> NumericResult {
        binary(self, rhs, i64::checked_mul, |a, b| a * b)
    }

    #[inline]
    pub fn true_div(self, rhs: Self) -> NumericResult {
        if let (Self::Int(a), Self::Int(b)) = (self, rhs) {
            return if b == 0 { Err(NumericFault::DivideByZero) } else { Ok(Self::Float(int_truediv(a, b))) };
        }
        let a = self.as_float();
        let b = rhs.as_float();
        if b == 0.0 { return Err(NumericFault::DivideByZero); }
        float_op(a, b, a / b)
    }

    #[inline]
    pub fn floor_div(self, rhs: Self) -> NumericResult {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => int_divmod(a, b).map(|(q, _)| Self::Int(q)),
            (a, b) => float_divmod(a.as_float(), b.as_float()).map(|(q, _)| Self::Float(q)),
        }
    }

    #[inline]
    pub fn modulo(self, rhs: Self) -> NumericResult {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => int_divmod(a, b).map(|(_, r)| Self::Int(r)),
            (a, b) => float_divmod(a.as_float(), b.as_float()).map(|(_, r)| Self::Float(r)),
        }
    }

    #[inline]
    pub fn divmod(self, rhs: Self) -> Result<(Self, Self), NumericFault> {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) => int_divmod(a, b).map(|(q, r)| (Self::Int(q), Self::Int(r))),
            (a, b) => float_divmod(a.as_float(), b.as_float()).map(|(q, r)| (Self::Float(q), Self::Float(r))),
        }
    }

    #[inline]
    pub fn pow(self, rhs: Self) -> NumericResult {
        match (self, rhs) {
            (Self::Int(a), Self::Int(b)) if b >= 0 => {
                if b > u32::MAX as i64 {
                    return if a == 0 { Ok(Self::Int(0)) } else if a == 1 { Ok(Self::Int(1)) }
                        else if a == -1 { Ok(Self::Int(if b & 1 == 0 { 1 } else { -1 })) }
                        else { Err(NumericFault::OutOfRange) };
                }
                a.checked_pow(b as u32).map(Self::Int).ok_or(NumericFault::OutOfRange)
            }
            (a, b) => {
                let (a, b) = (a.as_float(), b.as_float());
                if a == 0.0 && b < 0.0 { return Err(NumericFault::DivideByZero); }
                if a < 0.0 && b.is_finite() && b.fract() != 0.0 {
                    return Err(NumericFault::OutOfRange); // Python would produce complex.
                }
                float_op(a, b, a.powf(b))
            }
        }
    }

    #[inline]
    pub fn bit_and(self, rhs: Self) -> NumericResult { int_binary(self, rhs, |a, b| Ok(a & b)) }
    #[inline]
    pub fn bit_or(self, rhs: Self) -> NumericResult { int_binary(self, rhs, |a, b| Ok(a | b)) }
    #[inline]
    pub fn bit_xor(self, rhs: Self) -> NumericResult { int_binary(self, rhs, |a, b| Ok(a ^ b)) }
    #[inline]
    pub fn bit_not(self) -> NumericResult {
        match self { Self::Int(a) => Ok(Self::Int(!a)), _ => Err(NumericFault::WrongType) }
    }
    #[inline]
    pub fn shl(self, rhs: Self) -> NumericResult {
        int_binary(self, rhs, |a, b| {
            if b < 0 { return Err(NumericFault::OutOfRange); }
            if a == 0 { return Ok(0); }
            if b >= 64 { return Err(NumericFault::OutOfRange); }
            let wide = (a as i128) << b;
            i64::try_from(wide).map_err(|_| NumericFault::OutOfRange)
        })
    }
    #[inline]
    pub fn shr(self, rhs: Self) -> NumericResult {
        int_binary(self, rhs, |a, b| {
            if b < 0 { return Err(NumericFault::OutOfRange); }
            Ok(if b >= 64 { if a < 0 { -1 } else { 0 } } else { a >> b })
        })
    }
}

#[inline]
fn checked_float(value: f64) -> Result<f64, NumericFault> {
    if value.is_nan() { Err(NumericFault::OutOfRange) } else { Ok(value) }
}

#[inline]
fn float_op(a: f64, b: f64, result: f64) -> NumericResult {
    if result.is_nan() || (a.is_finite() && b.is_finite() && result.is_infinite()) {
        Err(NumericFault::OutOfRange)
    } else {
        Ok(Number::Float(result))
    }
}

#[inline]
fn binary(a: Number, b: Number, int: fn(i64, i64) -> Option<i64>, float: fn(f64, f64) -> f64) -> NumericResult {
    match (a, b) {
        (Number::Int(a), Number::Int(b)) => int(a, b).map(Number::Int).ok_or(NumericFault::OutOfRange),
        (a, b) => {
            let (a, b) = (a.as_float(), b.as_float());
            float_op(a, b, float(a, b))
        }
    }
}

#[inline]
fn int_binary(a: Number, b: Number, op: impl FnOnce(i64, i64) -> Result<i64, NumericFault>) -> NumericResult {
    match (a, b) {
        (Number::Int(a), Number::Int(b)) => op(a, b).map(Number::Int),
        _ => Err(NumericFault::WrongType),
    }
}

#[inline]
fn int_divmod(a: i64, b: i64) -> Result<(i64, i64), NumericFault> {
    if b == 0 { return Err(NumericFault::DivideByZero); }
    let q = a.checked_div(b).ok_or(NumericFault::OutOfRange)?;
    let r = a.checked_rem(b).ok_or(NumericFault::OutOfRange)?;
    if r != 0 && ((r < 0) != (b < 0)) {
        Ok((q - 1, r + b))
    } else { Ok((q, r)) }
}

// Mirrors CPython's float_divmod: correcting fmod first gives Python's remainder
// sign, then snapping the quotient prevents a one-ULP quotient slip.
fn float_divmod(a: f64, b: f64) -> Result<(f64, f64), NumericFault> {
    if b == 0.0 { return Err(NumericFault::DivideByZero); }
    if a.is_infinite() { return Err(NumericFault::OutOfRange); }
    if b.is_infinite() {
        let q = if a == 0.0 || a.is_sign_negative() == b.is_sign_negative() { 0.0f64.copysign(a / b) } else { -1.0 };
        let r = if q == -1.0 { b } else { a };
        return Ok((q, r));
    }
    let mut r = a % b;
    let mut q = (a - r) / b;
    if r != 0.0 {
        if (b < 0.0) != (r < 0.0) { r += b; q -= 1.0; }
    } else { r = 0.0f64.copysign(b); }
    if q != 0.0 {
        let floored = q.floor();
        q = if q - floored > 0.5 { floored + 1.0 } else { floored };
    } else { q = 0.0f64.copysign(a / b); }
    if q.is_nan() || r.is_nan() || (a.is_finite() && b.is_finite() && (q.is_infinite() || r.is_infinite())) {
        Err(NumericFault::OutOfRange)
    } else { Ok((q, r)) }
}

pub fn round(value: Number) -> NumericResult {
    match value {
        Number::Int(n) => Ok(Number::Int(n)),
        Number::Float(n) if !n.is_finite() => Err(NumericFault::OutOfRange),
        Number::Float(n) => {
            let rounded = n.round_ties_even();
            if rounded < i64::MIN as f64 || rounded >= 9223372036854775808.0 {
                Err(NumericFault::OutOfRange)
            } else { Ok(Number::Int(rounded as i64)) }
        }
    }
}

pub fn round_digits(value: Number, digits: i32) -> NumericResult {
    let n = value.as_float();
    if !n.is_finite() { return Number::float(n); }
    if digits >= 0 {
        if digits > 340 { return Number::float(n); }
        let formatted = format!("{:.*}", digits as usize, n);
        return formatted.parse::<f64>().map_err(|_| NumericFault::OutOfRange).and_then(Number::float);
    }
    if digits < -308 { return Number::float(0.0f64.copysign(n)); }
    let scale = 10f64.powi(-digits);
    if !scale.is_finite() { return Number::float(0.0f64.copysign(n)); }
    let scaled = n / scale;
    if scaled == 0.0 { return Number::float(0.0f64.copysign(n)); }
    let result = scaled.round_ties_even() * scale;
    Number::float(result)
}

pub fn to_int(value: Number) -> Result<i64, NumericFault> {
    match value {
        Number::Int(n) => Ok(n),
        Number::Float(n) if n.is_finite() && n >= i64::MIN as f64 && n < 9223372036854775808.0 => Ok(n.trunc() as i64),
        _ => Err(NumericFault::OutOfRange),
    }
}

pub fn parse_int(value: &str) -> Result<i64, NumericFault> {
    let s = value.trim();
    if s.is_empty() { return Err(NumericFault::BadConversion); }
    let mut chars = s.chars();
    if matches!(chars.next(), Some('+') | Some('-')) && chars.as_str().is_empty() { return Err(NumericFault::BadConversion); }
    let cleaned = without_underscores(s)?;
    cleaned.parse().map_err(|_| NumericFault::BadConversion)
}

/// `s` without its (valid) digit-separating underscores; borrowed when it has none.
fn without_underscores(s: &str) -> Result<std::borrow::Cow<'_, str>, NumericFault> {
    if !s.contains('_') {
        return Ok(std::borrow::Cow::Borrowed(s));
    }
    valid_underscores(s)?;
    Ok(std::borrow::Cow::Owned(s.replace('_', "")))
}

pub fn parse_float(value: &str) -> NumericResult {
    let s = value.trim();
    if s.eq_ignore_ascii_case("nan") || s.eq_ignore_ascii_case("+nan") || s.eq_ignore_ascii_case("-nan") {
        return Err(NumericFault::OutOfRange);
    }
    let cleaned = without_underscores(s)?;
    let parsed = cleaned.parse::<f64>().map_err(|_| NumericFault::BadConversion)?;
    if parsed.is_infinite() && !matches!(cleaned.to_ascii_lowercase().as_str(), "inf" | "+inf" | "-inf" | "infinity" | "+infinity" | "-infinity") {
        return Err(NumericFault::OutOfRange);
    }
    Number::float(parsed)
}

fn valid_underscores(s: &str) -> Result<(), NumericFault> {
    let chars: Vec<char> = s.chars().collect();
    for (i, ch) in chars.iter().enumerate() {
        if *ch == '_' && (i == 0 || i + 1 == chars.len()
            || !chars[i - 1].is_ascii_digit() || !chars[i + 1].is_ascii_digit()) {
            return Err(NumericFault::BadConversion);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::process::{Command, Stdio};

    #[test]
    fn floor_and_remainder_signs() {
        assert_eq!(Number::Int(-7).divmod(Number::Int(3)), Ok((Number::Int(-3), Number::Int(2))));
        assert_eq!(Number::Int(7).divmod(Number::Int(-3)), Ok((Number::Int(-3), Number::Int(-2))));
        assert_eq!(Number::Float(-7.0).divmod(Number::Float(3.0)), Ok((Number::Float(-3.0), Number::Float(2.0))));
    }

    #[test]
    fn fault_contract() {
        assert_eq!(Number::Int(i64::MAX).add(Number::Int(1)), Err(NumericFault::OutOfRange));
        assert_eq!(Number::Int(i64::MIN).floor_div(Number::Int(-1)), Err(NumericFault::OutOfRange));
        assert_eq!(Number::Int(1).true_div(Number::Int(0)), Err(NumericFault::DivideByZero));
        assert_eq!(Number::Float(f64::MAX).mul(Number::Float(2.0)), Err(NumericFault::OutOfRange));
        assert_eq!(Number::Float(f64::INFINITY).add(Number::Float(1.0)), Ok(Number::Float(f64::INFINITY)));
        assert_eq!(Number::Float(f64::INFINITY).sub(Number::Float(f64::INFINITY)), Err(NumericFault::OutOfRange));
    }

    #[test]
    fn powers_bits_and_rounding() {
        assert_eq!(Number::Int(2).pow(Number::Int(63)), Err(NumericFault::OutOfRange));
        assert_eq!(Number::Int(2).pow(Number::Int(-1)), Ok(Number::Float(0.5)));
        assert_eq!(Number::Int(-1).shr(Number::Int(100)), Ok(Number::Int(-1)));
        assert_eq!(Number::Int(1).shl(Number::Int(63)), Err(NumericFault::OutOfRange));
        assert_eq!(round(Number::Float(2.5)), Ok(Number::Int(2)));
        assert_eq!(round(Number::Float(3.5)), Ok(Number::Int(4)));
    }

    #[test]
    fn conversions() {
        assert_eq!(parse_int("  +12_345  "), Ok(12_345));
        assert_eq!(parse_int("+_12"), Err(NumericFault::BadConversion));
        assert_eq!(parse_float("1_2.3_4"), Ok(Number::Float(12.34)));
        assert_eq!(parse_float("1e_2"), Err(NumericFault::BadConversion));
        assert_eq!(parse_float("nan"), Err(NumericFault::OutOfRange));
        assert_eq!(parse_float("inf"), Ok(Number::Float(f64::INFINITY)));
        assert_eq!(parse_float("1e999"), Err(NumericFault::OutOfRange));
        assert_eq!(to_int(Number::Float(-1.9)), Ok(-1));
        assert_eq!(Number::from_value(&Value::Bool(true)), Ok(Number::Int(1)));
        assert!(matches!(Number::Int(2).into_value(), Value::Int(2)));
        assert_eq!(NumericFault::OutOfRange.into_fault("add", true).code, "R202");
        assert!(NumericFault::OutOfRange.into_fault("add", true).hint.unwrap().contains("big integers"));
    }

    #[test]
    fn written_infinity_propagates_but_nan_faults() {
        let inf = Number::Float(f64::INFINITY);
        assert_eq!(inf.add(Number::Int(1)), Ok(inf));
        assert_eq!(Number::Int(2).true_div(inf), Ok(Number::Float(0.0)));
        assert_eq!(Number::Float(-2.0).floor_div(inf), Ok(Number::Float(-1.0)));
        assert_eq!(Number::Float(-2.0).modulo(inf), Ok(inf));
        assert_eq!(inf.modulo(Number::Int(2)), Err(NumericFault::OutOfRange));
        assert_eq!(inf.mul(Number::Int(0)), Err(NumericFault::OutOfRange));
    }

    fn generated_case(i: u64) -> (u8, Number, Number) {
        let mut x = i.wrapping_mul(0x9e3779b97f4a7c15).wrapping_add(0xd1b54a32d192ed03);
        x ^= x >> 30; x = x.wrapping_mul(0xbf58476d1ce4e5b9);
        x ^= x >> 27; x = x.wrapping_mul(0x94d049bb133111eb);
        x ^= x >> 31;
        let op = (i % 12) as u8;
        let a = if i % 7 == 0 { (x as i64) as f64 / 256.0 } else { x as i64 as f64 };
        let b = if i % 7 == 0 { ((x.rotate_left(17) as i64) % 100_000) as f64 / 256.0 }
            else { x.rotate_left(17) as i64 as f64 };
        let (a, b) = if op == 6 { ((x as i64 % 31) as f64, (x.rotate_left(17) as i64 % 15) as f64) }
            else if op >= 10 { (x as i64 as f64, (x.rotate_left(17) % 75) as f64) }
            else { (a, b) };
        let make = |v: f64| if i % 7 == 0 && op < 7 { Number::Float(v) } else { Number::Int(v as i64) };
        (op, make(a), make(b))
    }

    fn eval(op: u8, a: Number, b: Number) -> NumericResult {
        match op {
            0 => a.add(b), 1 => a.sub(b), 2 => a.mul(b), 3 => a.true_div(b),
            4 => a.floor_div(b), 5 => a.modulo(b), 6 => a.pow(b),
            7 => a.bit_and(b), 8 => a.bit_or(b), 9 => a.bit_xor(b),
            10 => a.shl(b), 11 => a.shr(b), _ => unreachable!(),
        }
    }

    #[test]
    fn million_operations_match_cpython_313() {
        let Ok(version) = Command::new("python3").arg("-c").arg("import sys; print(sys.version_info[:2])").output() else { return; };
        if !String::from_utf8_lossy(&version.stdout).contains("(3, 13)") { return; }
        const CASES: u64 = 1_000_000;
        let script = r#"import sys, struct, operator
ops = [operator.add,operator.sub,operator.mul,operator.truediv,operator.floordiv,
       operator.mod,operator.pow,operator.and_,operator.or_,operator.xor,
       operator.lshift,operator.rshift]
for line in sys.stdin:
    op, ak, av, bk, bv = line.split()
    a = int(av) if ak == 'i' else float(av)
    b = int(bv) if bk == 'i' else float(bv)
    try:
        r = ops[int(op)](a,b)
        if isinstance(r, int):
            print('o' if r < -(1<<63) or r >= 1<<63 else 'i'+str(r))
        elif isinstance(r, complex): print('o')
        else:
            if r != r or (a != float('inf') and a != -float('inf') and b != float('inf') and b != -float('inf') and (r == float('inf') or r == -float('inf'))): print('o')
            else: print('f'+struct.pack('>d',r).hex())
    except ZeroDivisionError: print('z')
    except (OverflowError, ValueError): print('o')
"#;
        let mut child = Command::new("python3").arg("-c").arg(script)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            for i in 0..CASES {
                let (op, a, b) = generated_case(i);
                let (ak, av) = match a { Number::Int(v) => ('i', v.to_string()), Number::Float(v) => ('f', v.to_string()) };
                let (bk, bv) = match b { Number::Int(v) => ('i', v.to_string()), Number::Float(v) => ('f', v.to_string()) };
                writeln!(stdin, "{op} {ak} {av} {bk} {bv}").unwrap();
            }
        });
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert!(output.status.success());
        let lines = String::from_utf8(output.stdout).unwrap();
        assert_eq!(lines.lines().count(), CASES as usize);
        for (i, expected) in lines.lines().enumerate() {
            let (op, a, b) = generated_case(i as u64);
            let actual = match eval(op, a, b) {
                Ok(Number::Int(n)) => format!("i{n}"),
                Ok(Number::Float(n)) => format!("f{:016x}", n.to_bits()),
                Err(NumericFault::DivideByZero) => "z".into(),
                Err(_) => "o".into(),
            };
            assert_eq!(actual, expected, "case {i}: {op:?} {a:?} {b:?}");
        }
    }

    #[test]
    fn round_digits_matches_cpython_313() {
        let Ok(version) = Command::new("python3").arg("-c").arg("import sys; print(sys.version_info[:2])").output() else { return; };
        if !String::from_utf8_lossy(&version.stdout).contains("(3, 13)") { return; }
        const CASES: u64 = 100_000;
        let script = r#"import sys,struct
for line in sys.stdin:
    value,digits=line.split()
    try: print(struct.pack('>d',round(float(value),int(digits))).hex())
    except OverflowError: print('o')
"#;
        let mut child = Command::new("python3").arg("-c").arg(script)
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let writer = std::thread::spawn(move || {
            for i in 0..CASES {
                let x = i.wrapping_mul(0x9e3779b97f4a7c15).rotate_left(13) as i64;
                let value = if i % 3 == 0 { (x % 1_000_000) as f64 / 128.0 }
                    else { (x % 1_000_000_000_000) as f64 / 64.0 };
                let digits = (i % 31) as i32 - 15;
                writeln!(stdin, "{value} {digits}").unwrap();
            }
        });
        let output = child.wait_with_output().unwrap();
        writer.join().unwrap();
        assert!(output.status.success());
        let lines = String::from_utf8(output.stdout).unwrap();
        assert_eq!(lines.lines().count(), CASES as usize);
        for (i, expected) in lines.lines().enumerate() {
            let i = i as u64;
            let x = i.wrapping_mul(0x9e3779b97f4a7c15).rotate_left(13) as i64;
            let value = if i % 3 == 0 { (x % 1_000_000) as f64 / 128.0 }
                else { (x % 1_000_000_000_000) as f64 / 64.0 };
            let digits = (i % 31) as i32 - 15;
            let actual = match round_digits(Number::Float(value), digits) {
                Ok(Number::Float(n)) => format!("{:016x}", n.to_bits()),
                _ => "o".into(),
            };
            assert_eq!(actual, expected, "round({value}, {digits})");
        }
    }
}
