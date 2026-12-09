//! Scalar numerics with Yukon semantics (Python 3 where Python and Yukon agree).
//!
//! These functions define the behavior of the operations that the JIT does not inline
//! (it calls the `rt_*` wrappers in `runtime.rs`), and the reference interpreter uses them for
//! the same operations. The inline JIT code for the other operations is checked against the
//! reference interpreter by the differential tests, and everything is checked against CPython
//! by `tests/numerics.rs`.

use std::cmp::Ordering;

use crate::error::ErrorKind;

/// `2**63` as an `f64`.
pub const TWO_63: f64 = 9.223372036854775808e18;

/// The finite rule: a NaN result, or an infinite result from finite operands, is an error.
pub fn float_check(r: f64, operands: &[f64]) -> Result<f64, ErrorKind> {
    if r.is_nan() || (r.is_infinite() && operands.iter().all(|x| x.is_finite())) {
        Err(ErrorKind::FloatRange)
    } else {
        Ok(r)
    }
}

/// `a / b` for ints: correctly rounded (Python's `int.__truediv__`). `b` must not be 0.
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

/// CPython's `float_rem`: `fmod`, then fix the sign to the divisor's. `b` must not be 0.
pub fn py_float_mod(a: f64, b: f64) -> f64 {
    let m = a % b;
    if m != 0.0 {
        if (b < 0.0) != (m < 0.0) {
            m + b
        } else {
            m
        }
    } else {
        0.0f64.copysign(b)
    }
}

/// CPython's `float_floor_div` (via `_float_div_mod`). `b` must not be 0.
pub fn py_float_floordiv(a: f64, b: f64) -> f64 {
    let m = a % b;
    let mut div = (a - m) / b;
    if m != 0.0 && (b < 0.0) != (m < 0.0) {
        div -= 1.0;
    }
    if div != 0.0 {
        let mut fl = div.floor();
        if div - fl > 0.5 {
            fl += 1.0;
        }
        fl
    } else {
        0.0f64.copysign(a / b)
    }
}

fn is_odd_integer(x: f64) -> bool {
    (x.abs() % 2.0) == 1.0
}

/// CPython's `float_pow` for non-NaN operands. Errors: `0.0 ** negative` is `DivByZero`, a
/// negative base with a non-integer exponent (complex in Python) and overflow are `FloatRange`.
pub fn py_float_pow(iv: f64, iw: f64) -> Result<f64, ErrorKind> {
    if iw == 0.0 {
        return Ok(1.0);
    }
    if iw.is_infinite() {
        let a = iv.abs();
        return Ok(if a == 1.0 {
            1.0
        } else if (iw > 0.0) == (a > 1.0) {
            iw.abs()
        } else {
            0.0
        });
    }
    if iv.is_infinite() {
        let odd = is_odd_integer(iw);
        return Ok(if iw > 0.0 {
            if odd {
                iv
            } else {
                iv.abs()
            }
        } else if odd {
            0.0f64.copysign(iv)
        } else {
            0.0
        });
    }
    if iv == 0.0 {
        let odd = is_odd_integer(iw);
        if iw < 0.0 {
            return Err(ErrorKind::DivByZero);
        }
        return Ok(if odd { iv } else { 0.0 });
    }
    let mut base = iv;
    let mut negate = false;
    if iv < 0.0 {
        if iw != iw.floor() {
            return Err(ErrorKind::FloatRange);
        }
        base = -iv;
        negate = is_odd_integer(iw);
    }
    if base == 1.0 {
        return Ok(if negate { -1.0 } else { 1.0 });
    }
    let r = base.powf(iw);
    if r.is_infinite() {
        return Err(ErrorKind::FloatRange);
    }
    Ok(if negate { -r } else { r })
}

/// `a ** b` for ints with an int result. `b < 0` is `IntPowNegative` (or `DivByZero` for
/// `0 ** negative`, as Python); overflow is `IntOverflow`.
pub fn int_pow(a: i64, b: i64) -> Result<i64, ErrorKind> {
    if b < 0 {
        return Err(if a == 0 { ErrorKind::DivByZero } else { ErrorKind::IntPowNegative });
    }
    let (mut base, mut e, mut r) = (a, b as u64, 1i64);
    while e > 0 {
        if e & 1 == 1 {
            r = r.checked_mul(base).ok_or(ErrorKind::IntOverflow)?;
        }
        e >>= 1;
        if e > 0 {
            // Squaring only when more bits follow: if it overflows (|base| >= 2) so does the
            // final result.
            base = base.checked_mul(base).ok_or(ErrorKind::IntOverflow)?;
        }
    }
    Ok(r)
}

/// `a << n` (Python, checked to i64).
pub fn int_shl(a: i64, n: i64) -> Result<i64, ErrorKind> {
    if n < 0 {
        return Err(ErrorKind::NegativeShift);
    }
    if a == 0 {
        return Ok(0);
    }
    if n >= 64 {
        return Err(ErrorKind::IntOverflow);
    }
    let r = a << n;
    if (r >> n) != a {
        return Err(ErrorKind::IntOverflow);
    }
    Ok(r)
}

/// `a >> n` (Python: arithmetic, any `n >= 0`).
pub fn int_shr(a: i64, n: i64) -> Result<i64, ErrorKind> {
    if n < 0 {
        return Err(ErrorKind::NegativeShift);
    }
    Ok(a >> n.min(63))
}

/// Exact comparison of an int with a non-NaN float (Python semantics).
pub fn cmp_int_float(i: i64, f: f64) -> Ordering {
    let fi = i as f64;
    if fi != f {
        // Rounding is monotonic, so a different rounded value orders the same way.
        return fi.partial_cmp(&f).expect("no NaN");
    }
    if f >= TWO_63 {
        return Ordering::Less;
    }
    i.cmp(&(f as i64))
}

/// `int(x)`: truncate toward zero; out of `i64` (or infinite) is `IntOverflow`.
pub fn float_to_int(x: f64) -> Result<i64, ErrorKind> {
    if (-TWO_63..TWO_63).contains(&x) {
        Ok(x as i64)
    } else {
        Err(ErrorKind::IntOverflow)
    }
}

/// `round(x)`: half to even, to `i64`.
pub fn round_half_even(x: f64) -> Result<i64, ErrorKind> {
    float_to_int(x.round_ties_even())
}

/// Shortest round-trip decimal digits of a positive finite `x` and the decimal exponent of
/// the first digit. Like CPython (David Gay's `dtoa` mode 0), a tie between two shortest
/// candidates goes to the even last digit (Rust's formatter rounds such ties up).
fn shortest_digits(x: f64) -> (String, i32) {
    let s = format!("{x:e}");
    let (mant, exp) = s.split_once('e').expect("{:e} has an exponent");
    let exp: i32 = exp.parse().expect("exponent");
    let digits: String = mant.chars().filter(|c| *c != '.').collect();
    let n = digits.len();
    if n < 16 || !digits.ends_with(['1', '3', '5', '7', '9']) {
        return (digits, exp);
    }
    // Exact expansion (every double has at most 767 significant digits).
    let exact = format!("{x:.766e}");
    let (em, ee) = exact.split_once('e').expect("exponent");
    let ed: String = em.chars().filter(|c| *c != '.').collect();
    if ee.parse::<i32>().ok() != Some(exp) {
        return (digits, exp);
    }
    // A tie: the exact digits are the lower candidate followed by 5 and zeros.
    let tail = &ed[n - 1..];
    if !(tail.len() >= 2 && tail.as_bytes()[1] == b'5' && tail[2..].bytes().all(|b| b == b'0')) {
        return (digits, exp);
    }
    let lower = &ed[..n];
    if lower.as_bytes()[n - 1] % 2 != 0 {
        return (digits, exp);
    }
    let candidate = format!("{}.{}e{exp}", &lower[..1], &lower[1..]);
    if candidate.parse::<f64>().ok() == Some(x) {
        (lower.to_string(), exp)
    } else {
        (digits, exp)
    }
}

/// CPython's `math.hypot` for two non-NaN floats (`vector_norm`: exact scaling, error-free
/// squares and sums, one correction step), which can differ from libm `hypot` in the last bit.
pub fn py_hypot(a: f64, b: f64) -> f64 {
    let v = [a.abs(), b.abs()];
    let max = v[0].max(v[1]);
    vector_norm(v, max)
}

fn vector_norm(mut v: [f64; 2], max: f64) -> f64 {
    if max.is_infinite() || max == 0.0 {
        return max;
    }
    let (_, max_e) = frexp(max);
    if max_e < -1023 {
        // Subnormal: scale to normal numbers first.
        for x in &mut v {
            *x /= f64::MIN_POSITIVE;
        }
        return f64::MIN_POSITIVE * vector_norm(v, max / f64::MIN_POSITIVE);
    }
    let scale = ldexp(1.0, -max_e);
    let (mut csum, mut frac1, mut frac2) = (1.0f64, 0.0f64, 0.0f64);
    for x in v {
        let x = x * scale;
        let (hi, lo) = dl_mul(x, x);
        let (shi, slo) = dl_fast_sum(csum, hi);
        csum = shi;
        frac1 += lo;
        frac2 += slo;
    }
    let mut h = (csum - 1.0 + (frac1 + frac2)).sqrt();
    let (hi, lo) = dl_mul(-h, h);
    let (shi, slo) = dl_fast_sum(csum, hi);
    csum = shi;
    frac1 += lo;
    frac2 += slo;
    let x = csum - 1.0 + (frac1 + frac2);
    h += x / (2.0 * h);
    h / scale
}

fn dl_fast_sum(a: f64, b: f64) -> (f64, f64) {
    let x = a + b;
    let y = (a - x) + b;
    (x, y)
}

fn dl_mul(x: f64, y: f64) -> (f64, f64) {
    let z = x * y;
    (z, x.mul_add(y, -z))
}

/// C `frexp` for finite non-zero `x`: `x = m * 2**e` with `0.5 <= |m| < 1`.
fn frexp(x: f64) -> (f64, i32) {
    let bits = x.to_bits();
    let exp = ((bits >> 52) & 0x7ff) as i32;
    if exp == 0 {
        // Subnormal.
        let (m, e) = frexp(x * 2f64.powi(54));
        return (m, e - 54);
    }
    let m = f64::from_bits((bits & !(0x7ff << 52)) | (1022 << 52));
    (m, exp - 1022)
}

/// `x * 2**e` for `2**e` representable (normal or subnormal).
fn ldexp(x: f64, e: i32) -> f64 {
    let p = if e >= -1022 { f64::from_bits(((e + 1023) as u64) << 52) } else { f64::from_bits(1u64 << (e + 1074)) };
    x * p
}

/// Python's `repr(float)`: shortest round-trip digits, `1e+16`, `1e-05`, `inf`, `-0.0`.
pub fn repr_f64(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".into() } else { "-inf".into() };
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0.0".into() } else { "0.0".into() };
    }
    let (digits, exp) = shortest_digits(x.abs());
    let n = digits.len() as i32;
    let sign = if x < 0.0 { "-" } else { "" };
    if (-4..16).contains(&exp) {
        if exp >= 0 {
            if n <= exp + 1 {
                format!("{sign}{digits}{}.0", "0".repeat((exp + 1 - n) as usize))
            } else {
                let (a, b) = digits.split_at((exp + 1) as usize);
                format!("{sign}{a}.{b}")
            }
        } else {
            format!("{sign}0.{}{digits}", "0".repeat((-exp - 1) as usize))
        }
    } else {
        let (a, b) = digits.split_at(1);
        let frac = if b.is_empty() { String::new() } else { format!(".{b}") };
        let es = if exp < 0 { '-' } else { '+' };
        format!("{sign}{a}{frac}e{es}{:02}", exp.abs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repr_matches_python() {
        let cases = [
            (1.0, "1.0"),
            (0.1, "0.1"),
            (-2.5, "-2.5"),
            (1e16, "1e+16"),
            (1e15, "1000000000000000.0"),
            (123456789.125, "123456789.125"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (1.5e-7, "1.5e-07"),
            (1e100, "1e+100"),
            (f64::MAX, "1.7976931348623157e+308"),
            (5e-324, "5e-324"),
            (-0.0, "-0.0"),
            (f64::INFINITY, "inf"),
            (2.0f64.powi(60), "1.152921504606847e+18"),
        ];
        for (x, want) in cases {
            assert_eq!(repr_f64(x), want, "{x:e}");
        }
    }

    #[test]
    fn truediv_large() {
        assert_eq!(int_truediv(7, 2), 3.5);
        assert_eq!(int_truediv(i64::MAX, 1), 9.223372036854775807e18);
        assert_eq!(int_truediv(0, -(1 << 60)).to_bits(), (-0.0f64).to_bits());
        // 2**53 + 1 over 1: rounds to even.
        assert_eq!(int_truediv((1 << 53) + 1, 1), 9007199254740992.0);
        assert_eq!(int_truediv((1 << 53) + 3, 1), 9007199254740996.0);
        assert_eq!(int_truediv(i64::MIN, -1), 9.223372036854775808e18);
    }

    #[test]
    fn pow_and_shift() {
        assert_eq!(int_pow(2, 62), Ok(1 << 62));
        assert_eq!(int_pow(2, 63), Err(ErrorKind::IntOverflow));
        assert_eq!(int_pow(-2, 63), Ok(i64::MIN));
        assert_eq!(int_pow(-1, i64::MAX), Ok(-1));
        assert_eq!(int_pow(0, 0), Ok(1));
        assert_eq!(int_pow(0, -1), Err(ErrorKind::DivByZero));
        assert_eq!(int_shl(1, 62), Ok(1 << 62));
        assert_eq!(int_shl(1, 63), Err(ErrorKind::IntOverflow));
        assert_eq!(int_shl(-1, 63), Ok(i64::MIN));
        assert_eq!(int_shr(-5, 1000), Ok(-1));
        assert_eq!(cmp_int_float(i64::MAX, TWO_63), Ordering::Less);
        assert_eq!(cmp_int_float((1 << 53) + 1, 9007199254740992.0), Ordering::Greater);
    }
}
