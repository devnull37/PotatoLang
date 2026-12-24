//! M3 NumPy-named tensor builtins. All effects use the owning Runtime.
use super::{Args, Keywords, Runtime, host::Host, integer, text};
use crate::{
    Fault, RtResult, Value,
    tensor::{self, Tensor},
};
use ptl_tensor::{DType, Tensor as K};

/// F9 interprets these rules over symbolic dims and emits entry guards.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShapeRule {
    Construct,
    Preserve,
    Broadcast,
    Reduce,
    Reshape,
    Transpose,
    Concatenate,
    Stack,
    Squeeze,
    ExpandDims,
    Rearrange,
    Scalar,
    OneHot,
    Cast,
    Matmul,
    Load,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResultKind {
    Tensor,
    Scalar,
    ScalarIfFull,
    Any,
    None,
}
#[derive(Debug)]
pub struct OpSignature {
    pub name: &'static str,
    /// Canonical function parameter order (method form removes the first `x`).
    pub params: &'static [&'static str],
    pub required: usize,
    pub signature: &'static str,
    pub shape: ShapeRule,
    pub result: ResultKind,
    pub method: bool,
}
include!("tensor_signatures.rs");
pub fn signature(name: &str) -> Option<&'static OpSignature> {
    // Every builtin call asks (through `handles`): one hash lookup, first entry wins.
    static INDEX: std::sync::OnceLock<std::collections::HashMap<&'static str, &'static OpSignature, super::BuildFnv>> = std::sync::OnceLock::new();
    let index = INDEX.get_or_init(|| crate::sandbox::outside(|| {
        let mut m = std::collections::HashMap::with_hasher(super::BuildFnv);
        for s in OP_SIGNATURES {
            m.entry(s.name).or_insert(s);
        }
        m
    }));
    index.get(name).copied()
}
pub fn handles(name: &str, args: &[Value], kwargs: &Keywords) -> bool {
    signature(name).is_some()
        && (!matches!(name, "sum" | "max" | "min" | "abs")
            || args
                .first()
                .or_else(|| kwargs.iter().find(|(k, _)| k == "x").map(|(_, v)| v))
                .is_some_and(|v| matches!(v, Value::Tensor(_))))
}
fn checked_args<'a>(
    s: &OpSignature,
    args: &'a [Value],
    kwargs: &'a Keywords,
) -> RtResult<Args<'a>> {
    let variadic = matches!(s.name, "zeros" | "ones" | "rand" | "randn");
    if !variadic && args.len() > s.params.len() {
        return Err(Fault::wrong_type(format!(
            "{} has too many arguments",
            s.name
        )));
    }
    for (i, (key, _)) in kwargs.iter().enumerate() {
        if !s.params.contains(&key.as_str()) && s.name != "rearrange" {
            return Err(Fault::wrong_type(format!(
                "{} got unexpected keyword {key}",
                s.name
            )));
        }
        if kwargs[..i].iter().any(|(k, _)| k == key)
            || (!variadic && s.params.iter().take(args.len()).any(|p| p == key))
        {
            return Err(Fault::wrong_type(format!("multiple values for {key}")));
        }
    }
    let a = Args { args, kwargs };
    if !variadic {
        for (i, p) in s.params.iter().take(s.required).enumerate() {
            a.req(i, p)?;
        }
    }
    Ok(a)
}
fn dt(a: &Args, pos: usize, default: DType) -> RtResult<DType> {
    a.opt(pos, "dtype")
        .filter(|v| !v.is_none())
        .map(tensor::dtype)
        .transpose()
        .map(|d| d.unwrap_or(default))
}
enum InlineDims {
    Small([isize; 6], usize),
    Heap(Vec<isize>),
}
impl InlineDims {
    #[inline]
    fn as_slice(&self) -> &[isize] {
        match self {
            InlineDims::Small(a, n) => &a[..*n],
            InlineDims::Heap(v) => v.as_slice(),
        }
    }
}
fn dims_from_slice(items: &[Value]) -> RtResult<InlineDims> {
    if items.len() <= 6 {
        let mut buf = [0isize; 6];
        for (i, v) in items.iter().enumerate() {
            buf[i] = integer(v)? as isize;
        }
        return Ok(InlineDims::Small(buf, items.len()));
    }
    Ok(InlineDims::Heap(
        items.iter().map(|v| integer(v).map(|n| n as isize)).collect::<RtResult<Vec<_>>>()?,
    ))
}
fn dims_inline(v: &Value) -> RtResult<InlineDims> {
    match v {
        Value::Int(i) => {
            let mut buf = [0isize; 6];
            buf[0] = *i as isize;
            Ok(InlineDims::Small(buf, 1))
        }
        Value::Tuple(t) => dims_from_slice(t.as_slice()),
        Value::List(l) => dims_from_slice(l.as_slice()),
        _ => Err(Fault::wrong_type(
            "shape/axes must be an int or tuple/list of ints",
        )),
    }
}
fn dims(v: &Value) -> RtResult<Vec<isize>> {
    Ok(dims_inline(v)?.as_slice().to_vec())
}
#[inline]
fn scalar_val_to_value(sv: ptl_tensor::ScalarValue) -> RtResult<Value> {
    match sv {
        ptl_tensor::ScalarValue::Float(v) => {
            if v.is_nan() {
                return Err(Fault::out_of_range("NaN cannot be a scalar value"));
            }
            Ok(Value::Float(v))
        }
        ptl_tensor::ScalarValue::Int(v) => Ok(Value::Int(v)),
    }
}
fn shape(v: &Value, dtype: DType) -> RtResult<Vec<usize>> {
    let d = dims(v)?;
    let out = d
        .into_iter()
        .map(|n| {
            usize::try_from(n)
                .map_err(|_| Fault::new("X400", "shape dimensions must be nonnegative"))
        })
        .collect::<RtResult<Vec<_>>>()?;
    let n = out
        .iter()
        .try_fold(1usize, |acc, &n| acc.checked_mul(n))
        .ok_or_else(|| Fault::out_of_range("tensor size overflow"))?;
    if n > isize::MAX as usize / dtype.size_of() {
        return Err(Fault::out_of_range("tensor byte size overflow"));
    }
    crate::sandbox::reserve(n * dtype.size_of())?;
    Ok(out)
}
fn constructor_shape(a: &Args, dtype: DType) -> RtResult<Vec<usize>> {
    if let Some(v) = a.kw("shape") {
        if !a.args.is_empty() {
            return Err(Fault::wrong_type("multiple values for shape"));
        }
        return shape(v, dtype);
    }
    if a.args.len() == 1 && matches!(a.args[0], Value::Tuple(_) | Value::List(_)) {
        return shape(&a.args[0], dtype);
    }
    if a.kw("dtype").is_some() && a.args.iter().any(|v| !matches!(v, Value::Int(_))) {
        return Err(Fault::wrong_type("shape dimensions must be int"));
    }
    shape(&Value::tuple(a.args.to_vec()), dtype)
}
fn axis(v: Option<&Value>) -> RtResult<Option<isize>> {
    match v {
        None | Some(Value::None) => Ok(None),
        Some(Value::Int(n)) => Ok(Some(*n as isize)),
        Some(Value::Str(_)) => Err(Fault::new(
            "X404",
            "named axis must be resolved by the shape checker",
        )
        .with_hint("use the integer axis when no shape annotation is available")),
        _ => Err(Fault::new(
            "X404",
            "axis must be int or a bound symbolic dimension",
        )),
    }
}
fn positive(v: i64, name: &str) -> RtResult<usize> {
    usize::try_from(v).map_err(|_| Fault::wrong_type(format!("{name} must be nonnegative")))
}

pub(super) fn call<H: Host>(
    rt: &mut Runtime<H>,
    name: &str,
    args: &[Value],
    kwargs: &Keywords,
) -> RtResult<Value> {
    let s = signature(name).ok_or_else(|| Fault::wrong_type("unknown tensor builtin"))?;
    let a = checked_args(s, args, kwargs)?;
    if name == "tensor" {
        return Ok(Value::Tensor(Tensor::from_value(
            a.req(0, "data")?,
            a.opt(1, "dtype")
                .filter(|v| !v.is_none())
                .map(tensor::dtype)
                .transpose()?,
        )?));
    }
    let out = match name {
        "zeros" | "ones" | "rand" | "randn" => {
            let d = dt(&Args { args: &[], kwargs }, 0, DType::F32)?;
            let sh = constructor_shape(&a, d)?;
            match name {
                "zeros" => K::zeros_dtype(&sh, d),
                "ones" => K::ones_dtype(&sh, d),
                _ => {
                    if !matches!(d, DType::F32 | DType::F64) {
                        return Err(Fault::new("X403", "rand/randn require a float dtype"));
                    }
                    let n = sh.iter().product();
                    let mut data = Vec::with_capacity(n);
                    for _ in 0..n {
                        data.push(if name == "rand" {
                            rt.rng.random()?
                        } else {
                            rt.rng.gauss(0.0, 1.0)?
                        });
                    }
                    K::from_f64s(&data, &sh, d)?
                }
            }
        }
        "full" => {
            let d = dt(&a, 2, DType::F32)?;
            let sh = shape(a.req(0, "shape")?, d)?;
            let v = Tensor::from_value(a.req(1, "fill_value")?, Some(d))?;
            let mut t = K::zeros_dtype(&sh, d);
            t.assign(&[], v.raw())?;
            t
        }
        "arange" => {
            let start = a.req(0, "start")?;
            let stop = a.opt(1, "stop").filter(|v| !v.is_none());
            let (lo, hi) = match stop {
                Some(v) => (tensor::scalar_number(start)?, tensor::scalar_number(v)?),
                None => (0.0, tensor::scalar_number(start)?),
            };
            let step = a.float_opt(2, "step", 1.0)?;
            let inferred = if [Some(start), stop, a.opt(2, "step")]
                .iter()
                .flatten()
                .any(|v| matches!(v, Value::Float(_)))
            {
                DType::F32
            } else {
                DType::I64
            };
            let d = dt(&a, 3, inferred)?;
            if matches!(d, DType::I32 | DType::I64)
                && [Some(start), stop, a.opt(2, "step")]
                    .iter()
                    .flatten()
                    .all(|v| matches!(v, Value::Int(_) | Value::Bool(_)))
            {
                let (s, e) = match stop {
                    Some(v) => (integer(start)?, integer(v)?),
                    None => (0, integer(start)?),
                };
                let step = a.int_opt(2, "step", 1)?;
                if step == 0 {
                    return Err(Fault::wrong_type("arange step must not be zero"));
                }
                let (s, e, st) = (s as i128, e as i128, step as i128);
                let n = if st > 0 && s < e {
                    (e - s - 1) / st + 1
                } else if st < 0 && s > e {
                    (s - e - 1) / (-st) + 1
                } else {
                    0
                };
                let n =
                    i64::try_from(n).map_err(|_| Fault::out_of_range("arange size overflow"))?;
                let n_usize = usize::try_from(n)
                    .map_err(|_| Fault::new("X400", "shape dimensions must be nonnegative"))?;
                if n_usize > isize::MAX as usize / d.size_of() {
                    return Err(Fault::out_of_range("tensor byte size overflow"));
                }
                crate::sandbox::reserve(n_usize * d.size_of())?;
                K::arange_int(s as i64, step, n_usize, d)?
            } else {
                K::arange_dtype(lo, hi, step, d)?
            }
        }
        "linspace" => K::linspace({
            crate::sandbox::reserve(positive(a.int_opt(2, "num", 50)?, "num")?.saturating_mul(8))?;
            a.float_opt(0, "start", 0.0)?
        },
            a.float_opt(1, "stop", 1.0)?,
            positive(a.int_opt(2, "num", 50)?, "num")?,
            dt(&a, 3, DType::F32)?,
        )?,
        "randint" => {
            let d = dt(&a, 3, DType::I64)?;
            if !matches!(d, DType::I32 | DType::I64) {
                return Err(Fault::new("X403", "randint requires an integer dtype"));
            }
            let (lo, hi) = (integer(a.req(0, "low")?)?, integer(a.req(1, "high")?)?);
            if hi <= lo {
                return Err(Fault::wrong_type(
                    "randint high must be greater than low (exclusive)",
                ));
            }
            let sh = shape(a.req(2, "shape")?, d)?;
            let n = sh.iter().product();
            let data = (0..n)
                .map(|_| rt.rng.randint(lo, hi - 1))
                .collect::<RtResult<Vec<_>>>()?;
            K::from_vec(data, &sh)?.astype(d)?
        }
        "eye" => {
            let d = dt(&a, 2, DType::F32)?;
            let n = positive(integer(a.req(0, "n")?)?, "n")?;
            let m = a
                .opt(1, "m")
                .filter(|v| !v.is_none())
                .map(|v| integer(v).and_then(|n| positive(n, "m")))
                .transpose()?;
            shape(
                &Value::tuple(vec![
                    Value::Int(n as i64),
                    Value::Int(m.unwrap_or(n) as i64),
                ]),
                d,
            )?;
            K::eye(n, m, d)
        }
        "load_npy" => ptl_tensor::read_npy(&rt.host.read_bytes(text(a.req(0, "path")?)?)?)?,
        "save_npy" => {
            rt.host.write_bytes(
                text(a.req(0, "path")?)?,
                &ptl_tensor::write_npy(tensor::expect(a.req(1, "x")?)?),
            )?;
            return Ok(Value::None);
        }
        "load_csv" => ptl_tensor::parse_csv(
            &rt.host.read_file(text(a.req(0, "path")?)?)?,
            &ptl_tensor::CsvOptions {
                dtype: dt(&a, 1, DType::F32)?,
                ..Default::default()
            },
        )?,
        "load_json" => return super::json::loads(&rt.host.read_file(text(a.req(0, "path")?)?)?),
        "concatenate" | "stack" => {
            let xs = a.req(0, "xs")?.iter()?.collect::<Vec<_>>();
            let refs = xs
                .iter()
                .map(tensor::expect)
                .collect::<RtResult<Vec<_>>>()?;
            let ax = a.int_opt(1, "axis", 0)? as isize;
            if name == "stack" {
                ptl_tensor::stack(&refs, ax)?
            } else {
                ptl_tensor::concatenate(&refs, ax)?
            }
        }
        "cross_entropy" => tensor::expect(a.req(0, "logits")?)?
            .cross_entropy(tensor::expect(a.req(1, "labels")?)?)?,
        "mse" => ptl_tensor::mse(
            tensor::expect(a.req(0, "pred")?)?,
            tensor::expect(a.req(1, "target")?)?,
        )?,
        "maximum" | "minimum" | "matmul" => {
            return tensor::binary(
                if name == "matmul" { "@" } else { name },
                a.req(0, "x")?,
                a.req(1, "y")?,
            );
        }
        "where" => {
            let x = a.req(1, "x")?;
            let y = a.req(2, "y")?;
            let d = match (x, y) {
                (Value::Tensor(t), _) | (_, Value::Tensor(t)) => t.raw().dtype(),
                // Two scalars: NumPy picks the dtype from them (ints stay ints).
                (Value::Int(_) | Value::Bool(_), Value::Int(_) | Value::Bool(_)) => DType::I64,
                (Value::Int(_) | Value::Float(_) | Value::Bool(_), Value::Int(_) | Value::Float(_) | Value::Bool(_)) => DType::F32,
                _ => return Err(Fault::wrong_type("where needs tensor or number branches")),
            };
            let xt = tensor::operand(x, d)?;
            let yt = tensor::operand(y, d)?;
            ptl_tensor::where_(tensor::expect(a.req(0, "condition")?)?, &xt, &yt)?
        }
        _ => {
            let xv = a.req(0, "x")?;
            let x = tensor::expect(xv)?;
            match name {
                "exp" => x.exp()?,
                "log" => x.log()?,
                "sqrt" => x.sqrt()?,
                "tanh" => x.tanh()?,
                "sigmoid" => x.sigmoid()?,
                "relu" => x.relu()?,
                "gelu" => x.gelu()?,
                "abs" => x.abs()?,
                "sum" | "mean" | "max" | "min" | "argmax" | "argmin" | "prod" | "std" | "var"
                | "logsumexp" => {
                    let ax = axis(a.opt(1, "axis"))?;
                    let keep = a
                        .opt(2, "keepdims")
                        .map(Value::as_bool)
                        .transpose()?
                        .unwrap_or(false);
                    let ddof = positive(a.int_opt(3, "ddof", 0)?, "ddof")?;
                    if ax.is_none()
                        && !keep
                        && (!x.is_tracked() || !ptl_tensor::is_grad_enabled())
                    {
                        match name {
                            "sum" => return scalar_val_to_value(x.sum_scalar()?),
                            "mean" => {
                                let v = x.mean_scalar()?;
                                if v.is_nan() {
                                    return Err(Fault::out_of_range("NaN cannot be a scalar value"));
                                }
                                return Ok(Value::Float(v));
                            }
                            "max" => return scalar_val_to_value(x.max_scalar()?),
                            "min" => return scalar_val_to_value(x.min_scalar()?),
                            _ => {}
                        }
                    }
                    match name {
                        "sum" => x.sum_opt(ax, keep)?,
                        "mean" => x.mean_opt(ax, keep)?,
                        "max" => x.max_opt(ax, keep)?,
                        "min" => x.min_opt(ax, keep)?,
                        "argmax" => x.argmax_opt(ax, keep)?,
                        "argmin" => x.argmin_opt(ax, keep)?,
                        "prod" => x.prod_opt(ax, keep)?,
                        "std" => x.std_opt(ax, keep, ddof)?,
                        "var" => x.var_opt(ax, keep, ddof)?,
                        _ => x.logsumexp_opt(ax, keep)?,
                    }
                }
                "softmax" => x.softmax(axis(a.opt(1, "axis"))?.unwrap_or(-1))?,
                "log_softmax" => x.log_softmax(axis(a.opt(1, "axis"))?.unwrap_or(-1))?,
                "clip" => {
                    let lo_v = a.opt(1, "lo").or_else(|| a.kw("a_min"));
                    let hi_v = a.opt(2, "hi").or_else(|| a.kw("a_max"));
                    x.clip(
                        lo_v.filter(|v| !v.is_none())
                            .map(tensor::scalar_number)
                            .transpose()?,
                        hi_v.filter(|v| !v.is_none())
                            .map(tensor::scalar_number)
                            .transpose()?,
                    )?
                }
                "reshape" => {
                    let d = dims_inline(a.req(1, "shape")?)?;
                    x.reshape(d.as_slice())?
                }
                "transpose" => match a.opt(1, "axes").filter(|v| !v.is_none()) {
                    None => x.transpose_all()?,
                    Some(v) => {
                        let axes = dims(v)?
                            .iter()
                            .map(|&n| ptl_tensor::shape::norm_axis(n, x.ndim()))
                            .collect::<ptl_tensor::Result<Vec<_>>>()?;
                        x.permute(&axes)?
                    }
                },
                "squeeze" => match axis(a.opt(1, "axis"))? {
                    None => x.squeeze_all()?,
                    Some(ax) => x.squeeze(ax)?,
                },
                "expand_dims" => x.expand_dims(
                    axis(Some(a.req(1, "axis")?))?
                        .ok_or_else(|| Fault::new("X404", "expand_dims needs axis"))?,
                )?,
                "rearrange" => {
                    let sizes = kwargs
                        .iter()
                        .filter(|(k, _)| !s.params.contains(&k.as_str()))
                        .map(|(k, v)| Ok((k.as_str(), positive(integer(v)?, k)?)))
                        .collect::<RtResult<Vec<_>>>()?;
                    x.rearrange(text(a.req(1, "pattern")?)?, &sizes)?
                }
                "one_hot" => x.one_hot(positive(integer(a.req(1, "classes")?)?, "classes")?)?,
                "astype" => x.astype(tensor::dtype(a.req(1, "dtype")?)?)?,
                "copy" => x.contiguous_copy(),
                "item" => {
                    return if let Value::Tensor(t) = xv {
                        t.scalar_value()
                    } else {
                        unreachable!()
                    };
                }
                "tolist" => {
                    return if let Value::Tensor(t) = xv {
                        t.tolist()
                    } else {
                        unreachable!()
                    };
                }
                _ => {
                    return Err(Fault::wrong_type(format!(
                        "unimplemented tensor builtin {name}"
                    )));
                }
            }
        }
    };
    let full_reduction = matches!(
        name,
        "sum" | "mean" | "max" | "min" | "argmax" | "argmin" | "prod" | "std" | "var" | "logsumexp"
    ) && axis(a.opt(1, "axis"))?.is_none()
        && !a
            .opt(2, "keepdims")
            .map(Value::as_bool)
            .transpose()?
            .unwrap_or(false);
    if full_reduction || matches!(name, "cross_entropy" | "mse") {
        Tensor::new(out).scalar_value()
    } else {
        Ok(tensor::wrap(out))
    }
}
/// Zero-allocation fused `max(abs(v))` returning a scalar `Value` (or tracked scalar carrier).
pub fn abs_max_scalar(v: &Value) -> RtResult<Value> {
    let x = tensor::expect(v)?;
    if !x.is_tracked() || !ptl_tensor::is_grad_enabled() {
        return scalar_val_to_value(x.abs_max_scalar()?);
    }
    Tensor::new(x.abs()?.max()?).scalar_value()
}

/// Zero-allocation fast path for 1-argument pure tensor builtins (`arange(n)`, `mean(x)`,
/// `sum(x)`, `max(x)`, `min(x)`, `abs(x)`): avoids `Vec<Value>` arg allocation and registry
/// hash lookups. Returns `None` when the generic path should handle the call.
#[inline]
pub fn try_call_fast(name: &str, arg0: &Value) -> Option<RtResult<Value>> {
    match name {
        "arange" => {
            let Value::Int(stop) = arg0 else {
                return None;
            };
            let n = (*stop).max(0) as usize;
            if n > isize::MAX as usize / DType::I64.size_of() {
                return Some(Err(Fault::out_of_range("tensor byte size overflow")));
            }
            Some((|| {
                crate::sandbox::reserve(n * DType::I64.size_of())?;
                Ok(tensor::wrap(K::arange_int(0, 1, n, DType::I64)?))
            })())
        }
        "mean" | "sum" | "max" | "min" => {
            let Value::Tensor(t) = arg0 else {
                return None;
            };
            let x = t.raw();
            if x.is_tracked() && ptl_tensor::is_grad_enabled() {
                return None;
            }
            Some(match name {
                "mean" => (|| {
                    let v = x.mean_scalar()?;
                    if v.is_nan() {
                        return Err(Fault::out_of_range("NaN cannot be a scalar value"));
                    }
                    Ok(Value::Float(v))
                })(),
                "sum" => x.sum_scalar().map_err(Fault::from).and_then(scalar_val_to_value),
                "max" => x.max_scalar().map_err(Fault::from).and_then(scalar_val_to_value),
                "min" => x.min_scalar().map_err(Fault::from).and_then(scalar_val_to_value),
                _ => unreachable!(),
            })
        }
        "abs" => {
            let Value::Tensor(t) = arg0 else {
                return None;
            };
            Some(t.raw().abs().map(tensor::wrap).map_err(Fault::from))
        }
        _ => None,
    }
}

/// Fast owned tensor method dispatch for 0- or 1-argument calls without allocating an args `Vec`.
/// Returns `Ok(result)` if handled, or `Err(receiver)` unchanged to fall back to the generic path.
#[inline]
pub fn try_method_owned_fast(
    receiver: Value,
    name: &str,
    arg0: Option<&Value>,
) -> Result<RtResult<Value>, Value> {
    let Value::Tensor(mut t) = receiver else {
        return Err(receiver);
    };
    match (name, arg0) {
        ("astype", Some(a0)) => Ok((|| {
            let dt = tensor::dtype(a0)?;
            if !t.is_scalar_carrier() {
                if let Some(raw) = t.unique_raw_mut() {
                    if raw.try_cast_same_width_in_place(dt) {
                        return Ok(Value::Tensor(t));
                    }
                }
            }
            Ok(tensor::wrap(t.raw().astype(dt)?))
        })()),
        ("reshape", Some(a0)) => Ok((|| {
            let d = dims_inline(a0)?;
            match t.into_unique_raw() {
                Ok(raw) => Ok(tensor::wrap(raw.reshape_owned(d.as_slice())?)),
                Err(t) => Ok(tensor::wrap(t.raw().reshape(d.as_slice())?)),
            }
        })()),
        ("sum" | "mean" | "max" | "min", None)
            if !t.raw().is_tracked() || !ptl_tensor::is_grad_enabled() =>
        {
            Ok((|| {
                let x = t.raw();
                match name {
                    "sum" => scalar_val_to_value(x.sum_scalar()?),
                    "mean" => {
                        let v = x.mean_scalar()?;
                        if v.is_nan() {
                            return Err(Fault::out_of_range("NaN cannot be a scalar value"));
                        }
                        Ok(Value::Float(v))
                    }
                    "max" => scalar_val_to_value(x.max_scalar()?),
                    "min" => scalar_val_to_value(x.min_scalar()?),
                    _ => unreachable!(),
                }
            })())
        }
        _ => Err(Value::Tensor(t)),
    }
}

/// Fast owned tensor method dispatch (no `Runtime` needed).
/// Returns `Ok(result)` if handled, or `Err(receiver)` unchanged to fall back to `method`.
pub fn try_method_owned(
    receiver: Value,
    name: &str,
    args: &[Value],
    kwargs: &Keywords,
) -> Result<RtResult<Value>, Value> {
    if !kwargs.is_empty() {
        return Err(receiver);
    }
    let Value::Tensor(mut t) = receiver else {
        return Err(receiver);
    };
    match name {
        "astype" if args.len() == 1 => Ok((|| {
            let dt = tensor::dtype(&args[0])?;
            if !t.is_scalar_carrier() {
                if let Some(raw) = t.unique_raw_mut() {
                    if raw.try_cast_same_width_in_place(dt) {
                        return Ok(Value::Tensor(t));
                    }
                }
            }
            Ok(tensor::wrap(t.raw().astype(dt)?))
        })()),
        "reshape" if !args.is_empty() => Ok((|| {
            let d = if args.len() == 1 {
                dims_inline(&args[0])?
            } else {
                dims_from_slice(args)?
            };
            match t.into_unique_raw() {
                Ok(raw) => Ok(tensor::wrap(raw.reshape_owned(d.as_slice())?)),
                Err(t) => Ok(tensor::wrap(t.raw().reshape(d.as_slice())?)),
            }
        })()),
        "sum" | "mean" | "max" | "min"
            if args.is_empty() && (!t.raw().is_tracked() || !ptl_tensor::is_grad_enabled()) =>
        {
            Ok((|| {
                let x = t.raw();
                match name {
                    "sum" => scalar_val_to_value(x.sum_scalar()?),
                    "mean" => {
                        let v = x.mean_scalar()?;
                        if v.is_nan() {
                            return Err(Fault::out_of_range("NaN cannot be a scalar value"));
                        }
                        Ok(Value::Float(v))
                    }
                    "max" => scalar_val_to_value(x.max_scalar()?),
                    "min" => scalar_val_to_value(x.min_scalar()?),
                    _ => unreachable!(),
                }
            })())
        }
        _ => Err(Value::Tensor(t)),
    }
}

/// Owned tensor method dispatch: avoids cloning the receiver into a `Vec<Value>`,
/// parses small shapes inline on the stack, executes in-place `.astype()` / `.reshape()`
/// when the receiver is uniquely owned, and uses zero-allocation full reductions.
pub fn method_owned<H: Host>(
    rt: &mut Runtime<H>,
    receiver: Value,
    name: &str,
    args: &[Value],
    kwargs: &Keywords,
) -> RtResult<Value> {
    match try_method_owned(receiver, name, args, kwargs) {
        Ok(res) => res,
        Err(receiver) => method(rt, &receiver, name, args, kwargs),
    }
}

pub(super) fn method<H: Host>(
    rt: &mut Runtime<H>,
    receiver: &Value,
    name: &str,
    args: &[Value],
    kwargs: &Keywords,
) -> RtResult<Value> {
    if kwargs.is_empty() {
        if let Value::Tensor(t) = receiver {
            match name {
                "astype" if args.len() == 1 => {
                    return Ok(tensor::wrap(t.raw().astype(tensor::dtype(&args[0])?)?));
                }
                "reshape" if !args.is_empty() => {
                    let d = if args.len() == 1 {
                        dims_inline(&args[0])?
                    } else {
                        dims_from_slice(args)?
                    };
                    return Ok(tensor::wrap(t.raw().reshape(d.as_slice())?));
                }
                "sum" | "mean" | "max" | "min"
                    if args.is_empty()
                        && (!t.raw().is_tracked() || !ptl_tensor::is_grad_enabled()) =>
                {
                    let x = t.raw();
                    return match name {
                        "sum" => scalar_val_to_value(x.sum_scalar()?),
                        "mean" => {
                            let v = x.mean_scalar()?;
                            if v.is_nan() {
                                return Err(Fault::out_of_range("NaN cannot be a scalar value"));
                            }
                            Ok(Value::Float(v))
                        }
                        "max" => scalar_val_to_value(x.max_scalar()?),
                        "min" => scalar_val_to_value(x.min_scalar()?),
                        _ => unreachable!(),
                    };
                }
                _ => {}
            }
        }
    }
    if !signature(name).is_some_and(|s| s.method) {
        return Err(Fault::wrong_type(format!("tensor has no method {name}")));
    }
    let mut supplied = vec![receiver.clone()];
    if matches!(name, "reshape" | "transpose") && args.len() > 1 {
        supplied.push(Value::tuple(args.to_vec()));
    } else {
        supplied.extend_from_slice(args);
    }
    call(rt, name, &supplied, kwargs)
}

/// Shape/dtype semantics of language operators for F9 and HIR lowering.
pub fn operator_shape(op: &str) -> Option<ShapeRule> {
    match op {
        "@" => Some(ShapeRule::Matmul),
        "+" | "-" | "*" | "/" | "//" | "%" | "**" | "==" | "!=" | "<" | "<=" | ">" | ">=" => {
            Some(ShapeRule::Broadcast)
        }
        _ => None,
    }
}
pub fn output_dtype(name: &str, input: DType) -> DType {
    match name {
        "==" | "!=" | "<" | "<=" | ">" | ">=" => DType::Bool,
        "argmax" | "argmin" => DType::I64,
        "/" if matches!(input, DType::I32 | DType::I64) => DType::F64,
        "one_hot" => DType::F32,
        _ => input,
    }
}
