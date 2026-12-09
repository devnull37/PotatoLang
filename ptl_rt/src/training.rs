//! M5 optimizers over the same tensor/float/record/tuple trees used by M4.
use crate::builtins::{host::Host, Args, Keywords, Runtime};
use crate::{tensor, Fault, Record, RecordType, RtResult, Value};
use ptl_tensor::{AdamOptions, AdamState, DType, Tensor as K};
fn map(p: &Value, f: &mut impl FnMut(&Value) -> RtResult<Value>) -> RtResult<Value> {
    Ok(match p {
        Value::Tensor(t) if t.raw().dtype().is_float() => f(p)?,
        Value::Float(_) => f(p)?,
        Value::Tuple(t) => Value::tuple(
            t.as_slice()
                .iter()
                .map(|v| map(v, f))
                .collect::<RtResult<_>>()?,
        ),
        Value::Record(r) => Value::Record(Record::new(
            r.ty().clone(),
            r.values()
                .iter()
                .map(|v| map(v, f))
                .collect::<RtResult<_>>()?,
        )?),
        _ => {
            return Err(Fault::wrong_type(
                "optimizer trees require floating tensors, floats, records or tuples",
            ))
        }
    })
}
fn zip(
    p: &Value,
    g: &Value,
    f: &mut impl FnMut(&Value, &Value) -> RtResult<Value>,
) -> RtResult<Value> {
    Ok(match (p, g) {
        (Value::Tensor(a), Value::Tensor(b))
            if a.raw().dtype().is_float()
                && a.raw().shape() == b.raw().shape()
                && a.raw().dtype() == b.raw().dtype() =>
        {
            f(p, g)?
        }
        (Value::Float(_), Value::Float(_)) => f(p, g)?,
        (Value::Tuple(a), Value::Tuple(b)) if a.len() == b.len() => Value::tuple(
            a.as_slice()
                .iter()
                .zip(b.as_slice())
                .map(|(a, b)| zip(a, b, f))
                .collect::<RtResult<_>>()?,
        ),
        (Value::Record(a), Value::Record(b)) if Record::same_type(a, b) => {
            Value::Record(Record::new(
                a.ty().clone(),
                a.values()
                    .iter()
                    .zip(b.values())
                    .map(|(a, b)| zip(a, b, f))
                    .collect::<RtResult<_>>()?,
            )?)
        }
        _ => return Err(Fault::new(
            "X400",
            "optimizer parameter, gradient and state trees must have identical types and shapes",
        )),
    })
}
fn leaf(v: &Value) -> RtResult<K> {
    match v {
        Value::Tensor(t) => Ok(t.raw().detach()),
        Value::Float(x) => Ok(K::scalar_dtype(*x, DType::F64)),
        _ => Err(Fault::wrong_type("expected optimizer leaf")),
    }
}
fn wrap_like(v: &Value, t: K) -> RtResult<Value> {
    Ok(if matches!(v, Value::Float(_)) {
        Value::Float(t.item()?)
    } else {
        tensor::wrap(t)
    })
}
pub fn sgd(p: &Value, g: &Value, lr: f64) -> RtResult<Value> {
    zip(p, g, &mut |p, g| {
        wrap_like(p, ptl_tensor::sgd(&leaf(p)?, &leaf(g)?, lr)?)
    })
}
fn state(step: i64, m: Value, v: Value) -> RtResult<Value> {
    Ok(Value::Record(Record::new(
        RecordType::new("AdamState", &["step", "m", "v"]),
        vec![Value::Int(step), m, v],
    )?))
}
pub fn adam_state(p: &Value) -> RtResult<Value> {
    let m = map(p, &mut |p| wrap_like(p, leaf(p)?.zeros_like()))?;
    state(0, m.clone(), m)
}
pub fn adam(p: &Value, g: &Value, st: &Value, options: AdamOptions) -> RtResult<(Value, Value)> {
    let Value::Record(r) = st else {
        return Err(Fault::wrong_type("adam requires adam_state(p)"));
    };
    if r.type_name() != "AdamState"
        || r.ty().fields.iter().map(|f| f.as_str()).collect::<Vec<_>>() != ["step", "m", "v"]
    {
        return Err(Fault::wrong_type("invalid Adam state"));
    }
    let step = crate::builtins::integer(r.get("step")?)?;
    if step < 0 || step == i64::MAX {
        return Err(Fault::out_of_range("invalid Adam step"));
    }
    let m = r.get("m")?;
    let v = r.get("v")?;
    // Validate the full structure before updating any leaf. State remains an ordinary immutable value.
    zip(p, m, &mut |_, _| Ok(Value::None))?;
    zip(p, v, &mut |_, _| Ok(Value::None))?;
    let mut ms = Vec::new();
    let mut vs = Vec::new();
    map(m, &mut |a| {
        ms.push(leaf(a)?);
        Ok(a.clone())
    })?;
    map(v, &mut |a| {
        vs.push(leaf(a)?);
        Ok(a.clone())
    })?;
    let mut i = 0;
    let mut newm = Vec::new();
    let mut newv = Vec::new();
    let out = zip(p, g, &mut |p, g| {
        let (a, s) = ptl_tensor::adam(
            &leaf(p)?,
            &leaf(g)?,
            &AdamState {
                step: step as u64,
                m: ms[i].clone(),
                v: vs[i].clone(),
            },
            options,
        )?;
        i += 1;
        newm.push(s.m);
        newv.push(s.v);
        wrap_like(p, a)
    })?;
    let mut mi = newm.into_iter();
    let mut vi = newv.into_iter();
    let m = map(p, &mut |p| wrap_like(p, mi.next().unwrap()))?;
    let v = map(p, &mut |p| wrap_like(p, vi.next().unwrap()))?;
    Ok((out, state(step + 1, m, v)?))
}
pub fn clip_grad_norm(g: &Value, max_norm: f64) -> RtResult<Value> {
    let mut flat = Vec::new();
    map(g, &mut |g| {
        flat.push(leaf(g)?);
        Ok(g.clone())
    })?;
    let mut clipped =
        ptl_tensor::clip_grad_norm(&flat.iter().collect::<Vec<_>>(), max_norm)?.into_iter();
    map(g, &mut |g| wrap_like(g, clipped.next().unwrap()))
}
pub(crate) fn handles(name: &str) -> bool {
    matches!(
        name,
        "sgd" | "adam" | "adam_state" | "clip_grad_norm" | "batches"
    )
}
pub(crate) fn call<H: Host>(
    runtime: &mut Runtime<H>,
    name: &str,
    args: &[Value],
    kwargs: &Keywords,
) -> RtResult<Value> {
    let a = Args::new("", name, args, kwargs)?;
    let p = if name == "clip_grad_norm" {
        a.req(0, "g")?
    } else if name == "batches" {
        a.req(0, "x")?
    } else {
        a.req(0, "p")?
    };
    match name {
        "sgd" => sgd(p, a.req(1, "g")?, a.float_opt(2, "lr", 0.1)?),
        "adam_state" => adam_state(p),
        "adam" => {
            let (p, s) = adam(
                p,
                a.req(1, "g")?,
                a.req(2, "state")?,
                AdamOptions {
                    lr: a.float_opt(3, "lr", 1e-3)?,
                    beta1: a.float_opt(4, "beta1", 0.9)?,
                    beta2: a.float_opt(5, "beta2", 0.999)?,
                    eps: a.float_opt(6, "eps", 1e-8)?,
                },
            )?;
            Ok(Value::tuple(vec![p, s]))
        }
        "clip_grad_norm" => clip_grad_norm(p, a.float_opt(1, "max_norm", 1.0)?),
        "batches" => {
            let x = tensor::expect(p)?;
            let y = tensor::expect(a.req(1, "y")?)?;
            let size = a.int_opt(2, "size", 64)?;
            if size <= 0 {
                return Err(Fault::wrong_type("batch size must be positive"));
            }
            let shuffle = a
                .opt(3, "shuffle")
                .map(Value::as_bool)
                .transpose()?
                .unwrap_or(true);
            if x.ndim() == 0 || y.ndim() == 0 || x.shape()[0] != y.shape()[0] {
                return Err(Fault::new(
                    "X400",
                    "batches needs equal leading sample dimensions",
                ));
            }
            let n = x.shape()[0];
            if n > isize::MAX as usize {
                return Err(Fault::out_of_range(
                    "batch sample count is too large for tensor indexing",
                ));
            }
            let mut order = if shuffle {
                (0..n as i64).collect::<Vec<_>>()
            } else {
                Vec::new()
            };
            if shuffle {
                for i in (1..order.len()).rev() {
                    let j = runtime.rng.below((i + 1) as u128)? as usize;
                    order.swap(i, j);
                }
            }
            let mut out = Vec::new();
            for start in (0..n).step_by(size as usize) {
                let end = start.saturating_add(size as usize).min(n);
                let (xb, yb) = if shuffle {
                    let ix = K::from_vec(order[start..end].to_vec(), &[end - start])?;
                    (x.take(&ix, 0)?, y.take(&ix, 0)?)
                } else {
                    let idx = [ptl_tensor::Idx::range(start as isize, end as isize)];
                    (x.slice(&idx)?, y.slice(&idx)?)
                };
                out.push(Value::tuple(vec![tensor::wrap(xb), tensor::wrap(yb)]));
            }
            Ok(Value::list(out))
        }
        _ => unreachable!(),
    }
}
