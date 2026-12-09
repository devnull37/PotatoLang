//! R4 assertion semantics, shared by execution tiers.
use crate::{Fault, RtResult, Value};

/// `assert_close` uses |a-b| <= atol + rtol*|b| (the right side is the reference).
/// Equal infinities compare equal; NaN never does. Tensor shapes must match exactly.
pub fn assert_close(args: &[Value], kwargs: &[(String, Value)]) -> RtResult<Value> {
    if args.len() > 4 { return Err(Fault::wrong_type("assert_close expects a, b, rtol, atol")); }
    let names = ["a", "b", "rtol", "atol"];
    let mut supplied: [Option<&Value>; 4] = [None; 4];
    for (slot, v) in supplied.iter_mut().zip(args) { *slot = Some(v); }
    for (name, v) in kwargs {
        let i = names.iter().position(|n| *n == name).ok_or_else(|| Fault::wrong_type(format!("assert_close has no argument {name}")))?;
        if supplied[i].replace(v).is_some() { return Err(Fault::wrong_type(format!("multiple values for {name}"))); }
    }
    let a = supplied[0].ok_or_else(|| Fault::wrong_type("assert_close needs a"))?;
    let b = supplied[1].ok_or_else(|| Fault::wrong_type("assert_close needs b"))?;
    let number = |v: &Value| match v { Value::Int(n) => Ok(*n as f64), Value::Float(n) => Ok(*n), _ => Err(Fault::wrong_type("assert_close needs numbers or tensors")) };
    let rtol = supplied[2].map(number).transpose()?.unwrap_or(1e-5);
    let atol = supplied[3].map(number).transpose()?.unwrap_or(1e-8);
    if !rtol.is_finite() || !atol.is_finite() || rtol < 0.0 || atol < 0.0 { return Err(Fault::out_of_range("assert_close tolerances must be finite and nonnegative")); }
    let close = |x: f64, y: f64| x == y || (x.is_finite() && y.is_finite() && (x-y).abs() <= atol + rtol*y.abs());
    let values = |v: &Value| -> RtResult<Vec<f64>> {
        let Value::Tensor(t) = v else { return Ok(vec![number(v)?]); };
        match t.raw().dtype().name() {
            "f32" => Ok(t.raw().to_vec::<f32>()?.into_iter().map(f64::from).collect()),
            "f64" => Ok(t.raw().to_vec::<f64>()?),
            "i32" => Ok(t.raw().to_vec::<i32>()?.into_iter().map(f64::from).collect()),
            "i64" => Ok(t.raw().to_vec::<i64>()?.into_iter().map(|n| n as f64).collect()),
            _ => Err(Fault::wrong_type("assert_close needs numeric tensors")),
        }
    };
    let shape_ok = match (a, b) { (Value::Tensor(a), Value::Tensor(b)) => a.raw().shape() == b.raw().shape(), (Value::Tensor(t), _) | (_, Value::Tensor(t)) => t.is_scalar_carrier(), _ => true };
    let left = values(a)?;
    let right = values(b)?;
    if shape_ok && left.len() == right.len() && left.iter().zip(&right).all(|(&x,&y)| close(x,y)) { Ok(Value::None) }
    else { Err(Fault::new("R209", format!("values are not close (rtol={rtol}, atol={atol})"))) }
}
