use super::{Args, finite, integer, number};
use crate::{Fault, RtResult, Value};
pub(super) fn call(name: &str, a: &Args) -> RtResult<Value> {
    if name == "math.pi" {
        return Ok(Value::Float(std::f64::consts::PI));
    }
    if name == "math.inf" {
        return Ok(Value::Float(f64::INFINITY));
    }
    if name == "math.gcd" {
        let mut g = 0u64;
        for v in a.args {
            let mut n = integer(v)?.unsigned_abs();
            while n != 0 {
                (g, n) = (n, g % n);
            }
        }
        return i64::try_from(g)
            .map(Value::Int)
            .map_err(|_| Fault::out_of_range("gcd exceeds i64"));
    }
    if name == "math.hypot" {
        let xs = a
            .args
            .iter()
            .map(|v| number(v).map(|n| n.as_float().abs()))
            .collect::<RtResult<Vec<_>>>()?;
        let out = norm(&xs);
        return Ok(Value::Float(finite(out, &xs)?));
    }
    let first = match name {
        "math.atan2" => "y",
        "math.isclose" => "a",
        _ => "x",
    };
    let x = number(a.req(0, first)?)?.as_float();
    if name == "math.floor" || name == "math.ceil" {
        let n = if name == "math.floor" {
            x.floor()
        } else {
            x.ceil()
        };
        return super::numeric(
            crate::num::to_int(crate::num::Number::Float(n)).map(crate::num::Number::Int),
            name,
        );
    }
    let domain = || Fault::new("R213", format!("{name}: math domain error"));
    let mut inputs = vec![x];
    let result = match name {
        "math.sqrt" => {
            if x < 0.0 {
                return Err(domain());
            }
            x.sqrt()
        }
        "math.exp" => x.exp(),
        "math.log" | "math.log2" | "math.log10" => {
            if x <= 0.0 {
                return Err(domain());
            }
            match name {
                "math.log2" => x.log2(),
                "math.log10" => x.log10(),
                _ => {
                    let out = x.ln();
                    if let Some(b) = a.opt(1, "base") {
                        let b = number(b)?.as_float();
                        if b <= 0.0 {
                            return Err(domain());
                        }
                        if b == 1.0 {
                            return Err(Fault::new("R201", "log base is one"));
                        }
                        inputs.push(b);
                        out / b.ln()
                    } else {
                        out
                    }
                }
            }
        }
        "math.sin" | "math.cos" | "math.tan" => {
            if x.is_infinite() {
                return Err(domain());
            }
            match name {
                "math.sin" => x.sin(),
                "math.cos" => x.cos(),
                _ => x.tan(),
            }
        }
        "math.atan2" => {
            let y = number(a.req(1, "x")?)?.as_float();
            inputs.push(y);
            x.atan2(y)
        }
        "math.isclose" => {
            let y = number(a.req(1, "b")?)?.as_float();
            let r = a.float_opt(usize::MAX, "rel_tol", 1e-9)?;
            let t = a.float_opt(usize::MAX, "abs_tol", 0.0)?;
            if r < 0.0 || t < 0.0 {
                return Err(domain());
            }
            return Ok(Value::Bool(
                x == y
                    || x.is_finite()
                        && y.is_finite()
                        && (x - y).abs() <= t.max(r * x.abs()).max(r * y.abs()),
            ));
        }
        _ => return Err(Fault::wrong_type("unknown math function")),
    };
    Ok(Value::Float(finite(result, &inputs)?))
}

// Compensated squared norm with a differential square-root correction.
// See CPython 3.13 mathmodule.c vector_norm and its Dekker/Neumaier references.
// Explicit split products preserve strict scalar operation order without contraction.
fn norm(xs: &[f64]) -> f64 {
    let max = xs.iter().copied().fold(0.0, f64::max);
    if max == 0.0 || max.is_infinite() || xs.len() <= 1 {
        return max;
    }
    let exponent = if max.is_normal() {
        ((max.to_bits() >> 52) & 2047) as i32 - 1022
    } else {
        64 - max.to_bits().leading_zeros() as i32 - 1074
    };
    if exponent < -1023 {
        return f64::MIN_POSITIVE
            * norm(&xs.iter().map(|x| x / f64::MIN_POSITIVE).collect::<Vec<_>>());
    }
    let e = -exponent;
    let scale = if e >= -1022 {
        f64::from_bits(((e + 1023) as u64) << 52)
    } else {
        f64::from_bits(1u64 << (e + 1074))
    };
    let (mut sum, mut products, mut additions) = (1.0, 0.0, 0.0);
    for &x in xs {
        let x = x * scale;
        let (square, tail) = product(x, x);
        let total = sum + square;
        products += tail;
        additions += (sum - total) + square;
        sum = total;
    }
    let h = (sum - 1.0 + (products + additions)).sqrt();
    let (square, tail) = product(-h, h);
    let total = sum + square;
    products += tail;
    additions += (sum - total) + square;
    (h + (total - 1.0 + (products + additions)) / (2.0 * h)) / scale
}
fn product(x: f64, y: f64) -> (f64, f64) {
    let split = |x: f64| {
        let t = x * 134217729.0;
        let hi = t - (t - x);
        (hi, x - hi)
    };
    let (xh, xl) = split(x);
    let (yh, yl) = split(y);
    let p = xh * yh;
    let q = xh * yl + xl * yh;
    let hi = p + q;
    (hi, p - hi + q + xl * yl)
}
