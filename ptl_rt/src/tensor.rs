//! M3: thin RC tensor descriptors over the frozen M1 kernel API.
//!
//! Cloning shares the descriptor. A write copies the descriptor and, if needed,
//! the backing buffer; slices retain their storage, so every snapshot stays valid.
//! Tiers use `binary`, `unary`, `attribute`, `index` and `assign_slice`. Named
//! axes are resolved by F9 to integer axes before dispatch (no runtime dim names).
use crate::{Fault, RtResult, Value};
pub use ptl_tensor::Idx;
use ptl_tensor::{DType, Tensor as KernelTensor};
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct Tensor(Rc<TensorObj>);

#[derive(Clone, Debug)]
struct TensorObj {
    raw: KernelTensor,
    // Internal M4 carrier for a language float which retains a tape node.
    scalar: bool,
}

impl Tensor {
    pub fn new(t: KernelTensor) -> Self {
        Self(Rc::new(TensorObj { raw: t, scalar: false }))
    }
    pub fn raw(&self) -> &KernelTensor {
        &self.0.raw
    }
    /// M6 ownership check for consumed native temporaries. Never performs COW.
    pub fn unique_raw_mut(&mut self) -> Option<&mut KernelTensor> {
        Rc::get_mut(&mut self.0).map(|v| &mut v.raw)
    }
    /// Unwrap the owned `KernelTensor` when this handle is the sole non-scalar-carrier owner.
    pub fn into_unique_raw(self) -> Result<KernelTensor, Self> {
        if self.0.scalar {
            return Err(self);
        }
        match Rc::try_unwrap(self.0) {
            Ok(obj) => Ok(obj.raw),
            Err(rc) => Err(Self(rc)),
        }
    }
    /// True when nothing else can see this tensor or its storage (I1: a writable numpy view needs it).
    pub fn is_sole_owner(&self) -> bool {
        Rc::strong_count(&self.0) == 1 && Rc::weak_count(&self.0) == 0 && self.0.raw.is_unique()
    }
    pub fn make_mut(&mut self) -> &mut KernelTensor {
        &mut Rc::make_mut(&mut self.0).raw
    }
    /// Internal scalar carrier; the Value handle still occupies one pointer.
    pub(crate) fn scalar_carrier(t: KernelTensor) -> Self {
        debug_assert_eq!(t.ndim(), 0);
        Self(Rc::new(TensorObj { raw: t, scalar: true }))
    }
    pub(crate) fn is_scalar_carrier(&self) -> bool { self.0.scalar }
    pub fn repr(&self) -> String {
        let t = self.raw();
        if self.is_scalar_carrier() {
            return crate::fmt::float_repr(t.item().expect("scalar carrier"));
        }
        if t.numel() == 0 {
            return t.to_string();
        }
        let desc = t.desc();
        fn nested(
            desc: &ptl_tensor::Desc<'_>,
            dim: usize,
            offset: usize,
            summarized: bool,
        ) -> String {
            if dim == desc.shape.len() {
                // SAFETY: an M1 descriptor points at live storage; the walk uses
                // only offsets obtained from its validated shape/strides.
                return unsafe {
                    match desc.dtype {
                        DType::I64 => (*desc.data.cast::<i64>().add(offset)).to_string(),
                        DType::I32 => (*desc.data.cast::<i32>().add(offset)).to_string(),
                        DType::Bool => if *desc.data.cast::<bool>().add(offset) {
                            "True"
                        } else {
                            "False"
                        }
                        .into(),
                        DType::F32 => ptl_tensor::py_float_repr(
                            *desc.data.cast::<f32>().add(offset) as f64,
                            true,
                        ),
                        DType::F64 => crate::fmt::float_repr(*desc.data.cast::<f64>().add(offset)),
                    }
                };
            }
            let n = desc.shape[dim];
            let indices: Vec<usize> = if summarized && n > 6 {
                (0..3).chain(n - 3..n).collect()
            } else {
                (0..n).collect()
            };
            let mut parts = Vec::new();
            for i in indices {
                if summarized && n > 6 && i == n - 3 {
                    parts.push("...".into());
                }
                parts.push(nested(
                    desc,
                    dim + 1,
                    offset.wrapping_add_signed(i as isize * desc.strides[dim]),
                    summarized,
                ));
            }
            format!("[{}]", parts.join(", "))
        }
        format!(
            "tensor({}, {})",
            nested(&desc, 0, desc.offset, t.numel() > 1000),
            t.dtype()
        )
    }
    pub fn structural_eq(&self, other: &Self) -> bool {
        if self.raw().shape() != other.raw().shape() || self.raw().dtype() != other.raw().dtype() {
            return false;
        }
        macro_rules! eq {
            ($t:ty) => {
                self.raw().to_vec::<$t>().ok() == other.raw().to_vec::<$t>().ok()
            };
        }
        match self.raw().dtype() {
            DType::F32 => eq!(f32),
            DType::F64 => eq!(f64),
            DType::I32 => eq!(i32),
            DType::I64 => eq!(i64),
            DType::Bool => eq!(bool),
        }
    }
    /// Convert a rectangular nested list/tuple without routing i64 through f64.
    pub fn from_value(value: &Value, dtype: Option<DType>) -> RtResult<Self> {
        if let Value::Tensor(t) = value {
            return Ok(match dtype {
                None => Self::new(t.raw().clone()),
                Some(d) => Self::new(t.raw().astype(d)?),
            });
        }
        let mut flat = Vec::new();
        let shape = flatten(value, &mut flat)?;
        let dtype = dtype.unwrap_or_else(|| {
            if flat.iter().any(|v| matches!(v, Value::Float(_)) || matches!(v, Value::Tensor(t) if t.raw().dtype().is_float())) {
                DType::F32
            } else if flat.iter().any(|v| matches!(v, Value::Int(_))) {
                DType::I64
            } else if flat.is_empty() {
                DType::F32
            } else {
                DType::Bool
            }
        });
        // Scalar carriers nested in a constructor retain their graph through
        // stack/reshape; the normal numeric path keeps exact integer handling.
        if flat.iter().any(|v| matches!(v, Value::Tensor(_))) {
            let scalars = flat.iter().map(|v| match v {
                Value::Tensor(t) => t.raw().astype(dtype).map_err(Fault::from),
                _ => operand(v, dtype),
            }).collect::<RtResult<Vec<_>>>()?;
            let refs = scalars.iter().collect::<Vec<_>>();
            let out = ptl_tensor::stack(&refs, 0)?.reshape(&shape.iter().map(|&d| d as isize).collect::<Vec<_>>())?;
            return Ok(Self::new(out));
        }
        macro_rules! build {
            ($t:ty, $f:expr) => {
                KernelTensor::from_vec(flat.iter().map($f).collect::<RtResult<Vec<$t>>>()?, &shape)?
            };
        }
        let t = match dtype {
            DType::I64 => build!(i64, |v: &&Value| scalar_i64(v)),
            DType::I32 => build!(i32, |v: &&Value| scalar_i64(v).map(|n| n as i32)),
            DType::F32 => build!(f32, |v: &&Value| scalar_number(v).map(|n| n as f32)),
            DType::F64 => build!(f64, |v: &&Value| scalar_number(v)),
            DType::Bool => build!(bool, |v: &&Value| scalar_number(v).map(|n| n != 0.0)),
        };
        Ok(Self::new(t))
    }
    pub fn attribute(&self, name: &str) -> RtResult<Value> {
        Ok(match name {
            "shape" => Value::tuple(
                self.raw()
                    .shape()
                    .iter()
                    .map(|&n| Value::Int(n as i64))
                    .collect(),
            ),
            "dtype" => Value::str(self.raw().dtype().name()),
            "T" => wrap(self.raw().transpose_all()?),
            "ndim" => Value::Int(self.raw().ndim() as i64),
            "size" => Value::Int(self.raw().numel() as i64),
            _ => return Err(Fault::wrong_type(format!("tensor has no attribute {name}"))),
        })
    }
    pub fn scalar_value(&self) -> RtResult<Value> {
        if self.raw().numel() != 1 {
            return Err(Fault::wrong_type("item() needs exactly one element"));
        }
        // M4 retains the graph across language reductions and scalar indexing.
        // Outside an active tape, the usual scalar convention is unchanged.
        if self.raw().is_tracked() && ptl_tensor::is_grad_enabled() {
            let scalar = if self.raw().ndim() == 0 { self.raw().clone() } else { self.raw().reshape(&[])? };
            return Ok(Value::Tensor(Self::scalar_carrier(scalar)));
        }
        let value = match self.raw().dtype() {
            DType::F32 => Value::Float(self.raw().item_typed::<f32>()? as f64),
            DType::F64 => Value::Float(self.raw().item_typed::<f64>()?),
            DType::I32 => Value::Int(self.raw().item_typed::<i32>()? as i64),
            DType::I64 => Value::Int(self.raw().item_typed::<i64>()?),
            DType::Bool => Value::Bool(self.raw().item_typed::<bool>()?),
        };
        if matches!(value,Value::Float(n) if n.is_nan()) {
            return Err(Fault::out_of_range("NaN cannot be a scalar value"));
        }
        Ok(value)
    }
    pub fn tolist(&self) -> RtResult<Value> {
        let flat: Vec<Value> = match self.raw().dtype() {
            DType::F32 => self
                .raw()
                .to_vec::<f32>()?
                .into_iter()
                .map(|n| Value::Float(n as f64))
                .collect(),
            DType::F64 => self
                .raw()
                .to_vec::<f64>()?
                .into_iter()
                .map(Value::Float)
                .collect(),
            DType::I32 => self
                .raw()
                .to_vec::<i32>()?
                .into_iter()
                .map(|n| Value::Int(n as i64))
                .collect(),
            DType::I64 => self
                .raw()
                .to_vec::<i64>()?
                .into_iter()
                .map(Value::Int)
                .collect(),
            DType::Bool => self
                .raw()
                .to_vec::<bool>()?
                .into_iter()
                .map(Value::Bool)
                .collect(),
        };
        fn nest(shape: &[usize], flat: &[Value], offset: &mut usize) -> Value {
            if shape.is_empty() {
                let v = flat[*offset].clone();
                *offset += 1;
                v
            } else {
                Value::list(
                    (0..shape[0])
                        .map(|_| nest(&shape[1..], flat, offset))
                        .collect(),
                )
            }
        }
        Ok(nest(self.raw().shape(), &flat, &mut 0))
    }
    pub fn slice(&self, indices: &[Idx]) -> RtResult<Value> {
        let out = self.raw().slice(indices)?;
        if out.ndim() == 0 && indices.iter().any(|i| matches!(i, Idx::At(_))) {
            Self::new(out).scalar_value()
        } else {
            Ok(wrap(out))
        }
    }
    /// Basic indices use `Idx`; boolean and integer tensor indices dispatch here.
    pub fn index(&self, index: &Value) -> RtResult<Value> {
        if let Value::Tensor(i) = index {
            return Ok(wrap(if i.raw().dtype() == DType::Bool {
                self.raw().masked_select(i.raw())?
            } else {
                self.raw().take(i.raw(), 0)?
            }));
        }
        let out = self.raw().slice(&indices(index)?)?;
        if out.ndim() == 0 {
            Self::new(out).scalar_value()
        } else {
            Ok(wrap(out))
        }
    }
    pub fn assign_index(&mut self, index: &Value, value: &Value) -> RtResult<()> {
        self.assign_slice(&indices(index)?, value)
    }
    pub fn assign_slice(&mut self, indices: &[Idx], value: &Value) -> RtResult<()> {
        let src = if matches!(value, Value::List(_) | Value::Tuple(_)) {
            Tensor::from_value(value, Some(self.raw().dtype()))?
                .raw()
                .clone()
        } else {
            operand(value, self.raw().dtype())?
        };
        if src.dtype() != self.raw().dtype() {
            return Err(Fault::new(
                "X403",
                "assignment dtype differs; use .astype()",
            ));
        }
        // Validate before COW; errors leave the receiver untouched.
        self.raw().slice(indices)?;
        self.make_mut().assign(indices, &src).map_err(Into::into)
    }
}
impl From<KernelTensor> for Value {
    fn from(t: KernelTensor) -> Self {
        wrap(t)
    }
}
pub fn wrap(t: KernelTensor) -> Value {
    Value::Tensor(Tensor::new(t))
}
pub fn expect(v: &Value) -> RtResult<&KernelTensor> {
    if let Value::Tensor(t) = v {
        Ok(t.raw())
    } else {
        Err(Fault::wrong_type("expected tensor"))
    }
}
pub fn dtype(v: &Value) -> RtResult<DType> {
    let name = match v {
        Value::Str(s) => s.as_str(),
        Value::Func(f) => f.name().as_str(),
        _ => "",
    };
    DType::parse(name).ok_or_else(|| Fault::new("X403", format!("unknown dtype {name:?}")))
}
pub fn scalar_number(v: &Value) -> RtResult<f64> {
    match v {
        Value::Int(n) => Ok(*n as f64),
        Value::Float(n) => Ok(*n),
        Value::Bool(n) => Ok(*n as u8 as f64),
        _ => Err(Fault::wrong_type("tensor data must be numbers or bools")),
    }
}
fn scalar_i64(v: &Value) -> RtResult<i64> {
    match v {
        Value::Int(n) => Ok(*n),
        Value::Bool(n) => Ok(*n as i64),
        Value::Float(n) => Ok(*n as i64),
        _ => Err(Fault::wrong_type("tensor data must be numbers or bools")),
    }
}
fn flatten<'a>(v: &'a Value, flat: &mut Vec<&'a Value>) -> RtResult<Vec<usize>> {
    let _level = crate::nest::level()?;
    let seq = match v {
        Value::List(l) => Some(l.as_slice()),
        Value::Tuple(t) => Some(t.as_slice()),
        _ => None,
    };
    if let Some(xs) = seq {
        let mut inner = None;
        for x in xs {
            let s = flatten(x, flat)?;
            if inner.as_ref().is_some_and(|i| i != &s) {
                return Err(Fault::new(
                    "X400",
                    "tensor data is ragged; nested lengths must agree",
                ));
            }
            inner = Some(s);
        }
        let mut shape = vec![xs.len()];
        shape.extend(inner.unwrap_or_default());
        Ok(shape)
    } else {
        if !matches!(v, Value::Tensor(t) if t.raw().ndim() == 0 && t.raw().dtype().is_float()) {
            scalar_number(v)?;
        }
        flat.push(v);
        Ok(vec![])
    }
}
fn indices(v: &Value) -> RtResult<Vec<Idx>> {
    match v {
        Value::Int(i) => Ok(vec![Idx::At(*i as isize)]),
        Value::None => Ok(vec![Idx::NewAxis]),
        Value::Tuple(t) => t
            .iter()
            .map(|v| {
                let x = indices(v)?;
                if x.len() != 1 {
                    return Err(Fault::wrong_type("nested tensor index tuple"));
                }
                Ok(x[0])
            })
            .collect(),
        _ => Err(Fault::wrong_type(
            "tensor index must be int, None, or an index tensor",
        )),
    }
}
/// Scalars adopt the tensor dtype; fractional floats cannot implicitly enter int/bool tensors.
pub(crate) fn operand(v: &Value, dt: DType) -> RtResult<KernelTensor> {
    if let Value::Tensor(t) = v {
        return Ok(t.raw().clone());
    }
    if matches!(v, Value::Float(_)) && !matches!(dt, DType::F32 | DType::F64) {
        return Err(Fault::new(
            "X403",
            "float scalar with integer/bool tensor requires an explicit cast",
        ));
    }
    // Preserve all 64 bits for integer scalars.
    Ok(match dt {
        DType::I64 => KernelTensor::from_vec(vec![scalar_i64(v)?], &[])?,
        DType::I32 => KernelTensor::from_vec(vec![scalar_i64(v)? as i32], &[])?,
        _ => KernelTensor::scalar_dtype(scalar_number(v)?, dt),
    })
}
/// Language elementwise operators, including comparisons (which return bool tensors).
pub fn binary(op: &str, left: &Value, right: &Value) -> RtResult<Value> {
    // Zero-alloc scalar fast path for float Tensor op Scalar / Scalar op Tensor
    // (avoids allocating a 0-d KernelTensor + broadcast + walk_range on `a * 0.001`, `c / max`, etc.).
    let scalar_fast = match (left, right) {
        (Value::Tensor(t), rhs @ (Value::Int(_) | Value::Float(_) | Value::Bool(_)))
            if t.raw().dtype().is_float()
                && !t.is_scalar_carrier()
                && matches!(op, "+" | "-" | "*" | "/" | "//" | "%" | "**") =>
        {
            let s = scalar_number(rhs)?;
            let r = t.raw();
            let out = match op {
                "+" => r.add_scalar(s),
                "-" => r.sub_scalar(s),
                "*" => r.mul_scalar(s),
                "/" => r.div_scalar(s),
                "//" => r.floor_div_scalar(s),
                "%" => r.rem_scalar(s),
                "**" => r.pow_scalar(s),
                _ => unreachable!(),
            }?;
            Some(out)
        }
        (lhs @ (Value::Int(_) | Value::Float(_) | Value::Bool(_)), Value::Tensor(t))
            if t.raw().dtype().is_float()
                && !t.is_scalar_carrier()
                && matches!(op, "+" | "-" | "*" | "/") =>
        {
            let s = scalar_number(lhs)?;
            let r = t.raw();
            let out = match op {
                "+" => r.add_scalar(s),
                "-" => r.rsub_scalar(s),
                "*" => r.mul_scalar(s),
                "/" => r.rdiv_scalar(s),
                _ => unreachable!(),
            }?;
            Some(out)
        }
        _ => None,
    };
    if let Some(out) = scalar_fast {
        return Ok(wrap(out));
    }
    // Zero-clone fast path for two non-scalar-carrier Tensor operands (e.g. `a @ b`).
    if let (Value::Tensor(ta), Value::Tensor(tb)) = (left, right) {
        if !ta.is_scalar_carrier() && !tb.is_scalar_carrier() {
            let (a, b) = (ta.raw(), tb.raw());
            let out = match op {
                "@" => a.matmul(b),
                "+" => a.add(b),
                "-" => a.sub(b),
                "*" => a.mul(b),
                "/" => a.div(b),
                "//" => a.floor_div(b),
                "%" => a.rem(b),
                "**" => a.pow(b),
                "==" => a.eq(b),
                "!=" => a.ne(b),
                "<" => a.lt(b),
                "<=" => a.le(b),
                ">" => a.gt(b),
                ">=" => a.ge(b),
                "maximum" => a.maximum(b),
                "minimum" => a.minimum(b),
                _ => {
                    return Err(Fault::wrong_type(format!(
                        "unsupported tensor operator {op}"
                    )));
                }
            }?;
            return Ok(wrap(out));
        }
    }
    let dt = match (left, right) {
        (Value::Tensor(t), _) | (_, Value::Tensor(t)) => t.raw().dtype(),
        _ => {
            return Err(Fault::wrong_type(
                "tensor binary dispatch needs a tensor operand",
            ));
        }
    };
    let (a, b) = (operand(left, dt)?, operand(right, dt)?);
    let out = match op {
        "+" => a.add(&b),
        "-" => a.sub(&b),
        "*" => a.mul(&b),
        "/" => a.div(&b),
        "//" => a.floor_div(&b),
        "%" => a.rem(&b),
        "**" => a.pow(&b),
        "@" => a.matmul(&b),
        "==" => a.eq(&b),
        "!=" => a.ne(&b),
        "<" => a.lt(&b),
        "<=" => a.le(&b),
        ">" => a.gt(&b),
        ">=" => a.ge(&b),
        "maximum" => a.maximum(&b),
        "minimum" => a.minimum(&b),
        _ => {
            return Err(Fault::wrong_type(format!(
                "unsupported tensor operator {op}"
            )));
        }
    }?;
    let scalar_operand = |v: &Value| matches!(v, Value::Int(_) | Value::Float(_) | Value::Bool(_))
        || matches!(v, Value::Tensor(t) if t.is_scalar_carrier());
    if scalar_operand(left) && scalar_operand(right) && out.ndim() == 0 {
        if out.dtype() == DType::Bool {
            return Tensor::new(out).scalar_value();
        }
        return Ok(Value::Tensor(Tensor::scalar_carrier(out)));
    }
    Ok(wrap(out))
}
/// Owned binary dispatch: reuses a consumed unique float tensor buffer in-place for
/// tensor-scalar `+`, `-`, `*`, `/` (and commutative scalar-tensor `+`, `*`) before
/// falling back to [`binary`].
pub fn binary_owned(op: &str, left: Value, right: Value) -> RtResult<Value> {
    use ptl_tensor::fused::TileBinary;
    match (left, right) {
        (Value::Tensor(mut t), rhs @ (Value::Int(_) | Value::Float(_) | Value::Bool(_)))
            if t.raw().dtype().is_float()
                && !t.is_scalar_carrier()
                && matches!(op, "+" | "-" | "*" | "/") =>
        {
            let tb = match op {
                "+" => TileBinary::Add,
                "-" => TileBinary::Sub,
                "*" => TileBinary::Mul,
                "/" => TileBinary::Div,
                _ => unreachable!(),
            };
            let s = scalar_number(&rhs)?;
            if let Some(raw) = t.unique_raw_mut() {
                if raw.try_binary_scalar_in_place_opts(tb, s, false)? {
                    return Ok(Value::Tensor(t));
                }
            }
            binary(op, &Value::Tensor(t), &rhs)
        }
        (lhs @ (Value::Int(_) | Value::Float(_) | Value::Bool(_)), Value::Tensor(mut t))
            if t.raw().dtype().is_float()
                && !t.is_scalar_carrier()
                && matches!(op, "+" | "*") =>
        {
            let tb = if op == "+" { TileBinary::Add } else { TileBinary::Mul };
            let s = scalar_number(&lhs)?;
            if let Some(raw) = t.unique_raw_mut() {
                if raw.try_binary_scalar_in_place_opts(tb, s, false)? {
                    return Ok(Value::Tensor(t));
                }
            }
            binary(op, &lhs, &Value::Tensor(t))
        }
        (left, right) => binary(op, &left, &right),
    }
}

/// Try to apply `target = target op scalar` in-place when `target` is a uniquely owned
/// float `Value::Tensor`. Returns `Ok(true)` if updated in place, or `Ok(false)` leaving
/// `target` completely untouched if reuse is declined (shared, view, tracked, or overflow risk
/// under `preserve_on_fault`).
#[inline]
pub fn try_binary_scalar_in_place_value(
    op: &str,
    target: &mut Value,
    scalar: &Value,
    preserve_on_fault: bool,
) -> RtResult<bool> {
    use ptl_tensor::fused::TileBinary;
    let tb = match op {
        "+" => TileBinary::Add,
        "-" => TileBinary::Sub,
        "*" => TileBinary::Mul,
        "/" => TileBinary::Div,
        _ => return Ok(false),
    };
    if !matches!(scalar, Value::Int(_) | Value::Float(_) | Value::Bool(_)) {
        return Ok(false);
    }
    let Value::Tensor(t) = target else {
        return Ok(false);
    };
    if !t.raw().dtype().is_float() || t.is_scalar_carrier() {
        return Ok(false);
    }
    let s = scalar_number(scalar)?;
    if let Some(raw) = t.unique_raw_mut() {
        return Ok(raw.try_binary_scalar_in_place_opts(tb, s, preserve_on_fault)?);
    }
    Ok(false)
}

pub fn unary(op: &str, value: &Value) -> RtResult<Value> {
    let x = expect(value)?;
    let out = match op {
        "-" => x.neg()?,
        "+" => x.clone(),
        _ => return Err(Fault::wrong_type("unsupported tensor unary operator")),
    };
    Ok(if matches!(value, Value::Tensor(t) if t.is_scalar_carrier()) {
        Value::Tensor(Tensor::scalar_carrier(out))
    } else { wrap(out) })
}
