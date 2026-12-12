//! The checked `Any → T` entry seam. Checks and conversion happen at the call boundary;
//! native loops and typed-to-typed calls have no dynamic tag checks. Values which contain
//! storage retain it for the duration of the call. This is not a P5 tiering wrapper.
use super::{EntryStub, LowerError};
use crate::yukon::{
    ast::{DimKind, Pos},
    hir::Ty as H,
};
use ptl_jit::{abi::TensorDesc, ir as i, Jit};
use ptl_rt::Value as V;
use std::{collections::HashMap, ffi::c_void, rc::Rc};

#[derive(Debug, Default)]
pub struct Constants {
    /// Hold two `Rc` references per static string constant so its strong count is always >= 2
    /// and in-place COW helpers (`Rc::get_mut`) can never mutate a constant literal.
    strings: HashMap<String, (Rc<V>, Rc<V>)>,
}
impl Constants {
    pub(crate) fn string(&mut self, s: &str) -> usize {
        let (v, _) = self
            .strings
            .entry(s.into())
            .or_insert_with(|| {
                let rc = Rc::new(V::str(s));
                (Rc::clone(&rc), rc)
            });
        Rc::as_ptr(v) as usize
    }
    pub(crate) fn text(&self, pointer: u64) -> Option<&str> {
        self.strings.iter().find(|(_, (v, _))| Rc::as_ptr(v) as u64 == pointer).map(|(s, _)| s.as_str())
    }

    /// Register the uniform RC handle ABI used by string constants and entry conversions.
    /// Host adapters which return handles must also use `Rc<ptl_rt::Value>` pointers.
    pub fn configure(&self, jit: &mut Jit, module: &i::Module) {
        configure_handles(jit, module);
        for (text, (value, _)) in &self.strings {
            jit.static_keys.insert(Rc::as_ptr(value) as usize, format!("str:{text:?}"));
        }
    }
}
/// Register the RC ABI for every runtime handle declared by this lowering.
pub fn configure_handles(jit: &mut Jit, module: &i::Module) {
    for name in &module.handles {
        // SAFETY: all P4 handles point to Rc<Value> allocations; hosts must use the same ABI.
        unsafe {
            jit.register_handle(name, retain_handle, release_handle);
        }
    }
}
unsafe extern "C" fn retain_handle(p: *mut c_void) {
    Rc::increment_strong_count(p.cast::<V>());
}
unsafe extern "C" fn release_handle(p: *mut c_void) {
    Rc::decrement_strong_count(p.cast::<V>());
}

/// Checked, converted arguments. Borrow `values()` only while this guard is alive.
/// The JIT copies/retains storage from these values; direct typed calls never revisit HIR types.
#[derive(Debug, Default)]
pub struct NativeArgs {
    values: Vec<i::Value>,
    handles: Vec<Rc<V>>,
    tensors: Vec<*mut TensorDesc>,
}
impl NativeArgs {
    pub fn values(&self) -> &[i::Value] {
        &self.values
    }
}
impl Drop for NativeArgs {
    fn drop(&mut self) {
        for &p in &self.tensors {
            unsafe {
                ptl_jit::abi::tensor_release(p);
            }
        }
    }
}
fn error(at: Pos, name: &str, t: &H, v: &V) -> LowerError {
    LowerError {
        at,
        reason: format!(
            "R206 argument `{name}` expected {t}, found {}",
            v.type_name()
        ),
    }
}
impl EntryStub {
    /// Evaluate F9 descriptors once per dynamic invocation, with fresh symbolic bindings.
    /// The descriptors are projected during lowering so this needs no retained frontend AST.
    pub fn validate_shapes(&self, args: &[V]) -> Result<(), LowerError> {
        use crate::yukon::shapes::solver::{DimSolver, Dimension as D, Proof};
        let mut solver = DimSolver::default();
        let mut products = Vec::new();
        for (k, guard) in &self.shape_guards {
            let fail = |code: &str, actual: &[usize]| LowerError {
                at: guard.at,
                reason: format!(
                    "{code} entry shape mismatch: expected {}, found {:?}",
                    guard.expected.display(),
                    actual
                ),
            };
            let mut v = args.get(*k).ok_or_else(|| fail("R206", &[]))?;
            for field in &guard.path {
                v = match v {
                    V::Record(r) => r.get(field).map_err(|_| fail("R206", &[]))?,
                    V::Tuple(vs) => field
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| vs.as_slice().get(i))
                        .ok_or_else(|| fail("R206", &[]))?,
                    _ => return Err(fail("R206", &[])),
                };
            }
            let V::Tensor(t) = v else {
                return Err(fail("R206", &[]));
            };
            let actual = t.raw().shape();
            if guard
                .expected
                .dtype
                .as_ref()
                .is_some_and(|d| d != t.raw().dtype().name())
            {
                return Err(fail("X403", actual));
            }
            if let Some(ds) = &guard.expected.dims {
                let (ds, ns) = if ds.first() == Some(&D::Leading) {
                    let ds = &ds[1..];
                    if actual.len() < ds.len() {
                        return Err(fail("X400", actual));
                    }
                    (ds, &actual[actual.len() - ds.len()..])
                } else {
                    if ds.len() != actual.len() {
                        return Err(fail("X400", actual));
                    }
                    (ds.as_slice(), actual)
                };
                for (d, n) in ds.iter().zip(ns) {
                    let n = D::Fixed(i64::try_from(*n).map_err(|_| fail("R208", actual))?);
                    if matches!(d, D::Product(_)) {
                        products.push((d.clone(), n, guard));
                    } else if solver.bind(d, &n) == Proof::Different {
                        return Err(fail("X400", actual));
                    }
                }
            }
        }
        for (d, n, guard) in products {
            if solver.equate_product(d, n) == Proof::Different {
                return Err(LowerError {
                    at: guard.at,
                    reason: format!(
                        "X408 entry product mismatch: expected {}",
                        guard.expected.display()
                    ),
                });
            }
        }
        Ok(())
    }
    /// Check nominal/structural types, optional values, tensor dtype/rank/fixed dims, and
    /// repeated symbolic dims once at entry. Numeric promotion is exactly `int → float`.
    pub fn prepare(&self, module: &i::Module, args: &[V]) -> Result<NativeArgs, LowerError> {
        if args.len() != self.params.len() {
            return Err(LowerError {
                at: self.at,
                reason: format!(
                    "R206 {} expects {} arguments, found {}",
                    self.name,
                    self.params.len(),
                    args.len()
                ),
            });
        }
        self.validate_shapes(args)?;
        let mut out = NativeArgs::default();
        let mut dims = HashMap::new();
        let f = module.func(self.function);
        for (k, ((name, t, at), v)) in self.params.iter().zip(args).enumerate() {
            let value = convert(
                module,
                t,
                f.locals[k].ty,
                v,
                name,
                *at,
                &mut out,
                &mut dims,
                &self.record_types,
                0,
            )?;
            out.values.push(value);
        }
        Ok(out)
    }
}
fn convert(
    m: &i::Module,
    t: &H,
    native: i::Ty,
    v: &V,
    name: &str,
    at: Pos,
    out: &mut NativeArgs,
    dims: &mut HashMap<String, usize>,
    schemas: &HashMap<i::RecId, Vec<H>>,
    depth: usize,
) -> Result<i::Value, LowerError> {
    if depth > 128 {
        return Err(LowerError {
            at,
            reason: "R208 entry value nesting is too deep".into(),
        });
    }
    let mismatch = || error(at, name, t, v);
    Ok(match (t, v) {
        (H::Int, V::Int(n)) => i::Value::I64(*n),
        (H::Float, V::Float(n)) if !n.is_nan() => i::Value::F64(*n),
        (H::Float, V::Int(n)) => i::Value::F64(*n as f64),
        (H::Bool, V::Bool(b)) => i::Value::Bool(*b),
        (H::None, V::None) => i::Value::Rec(vec![]),
        (H::Optional(_), V::None) => i::Value::Opt(None),
        (H::Optional(t), v) => i::Value::Opt(Some(Box::new(convert(
            m,
            t,
            m.inner_of(native).ok_or_else(mismatch)?,
            v,
            name,
            at,
            out,
            dims,
            schemas,
            depth + 1,
        )?))),
        (H::List(t), V::List(xs)) => {
            let el = m.elem_of(native).ok_or_else(mismatch)?;
            let mut values = Vec::with_capacity(xs.len());
            for x in xs.iter() {
                values.push(convert(
                    m,
                    t,
                    el,
                    x,
                    name,
                    at,
                    out,
                    dims,
                    schemas,
                    depth + 1,
                )?);
            }
            i::Value::List(values)
        }
        (H::Tuple(ts), V::Tuple(xs)) if ts.len() == xs.len() => {
            let fields = m.fields(native);
            let mut values = Vec::with_capacity(xs.len());
            for ((t, n), v) in ts.iter().zip(fields).zip(xs.iter()) {
                values.push(convert(
                    m,
                    t,
                    n,
                    v,
                    name,
                    at,
                    out,
                    dims,
                    schemas,
                    depth + 1,
                )?);
            }
            i::Value::Rec(values)
        }
        (H::Record(n), V::Record(record)) if record.type_name() == n => {
            let i::Ty::Rec(r) = native else {
                return Err(mismatch());
            };
            let fields = &m.record(r).fields;
            if fields.len() != record.values().len()
                || fields
                    .iter()
                    .zip(record.ty().fields.iter())
                    .any(|((n, _), other)| n != other.as_str())
            {
                return Err(mismatch());
            }
            // The nominal record was checked; field native types are the annotation layout.
            let mut values = Vec::new();
            let mut record_dims = HashMap::new();
            let schema = schemas.get(&r).ok_or_else(mismatch)?;
            for (((_, n), t), v) in fields.iter().zip(schema).zip(record.values()) {
                values.push(convert(
                    m,
                    t,
                    *n,
                    v,
                    name,
                    at,
                    out,
                    &mut record_dims,
                    schemas,
                    depth + 1,
                )?);
            }
            i::Value::Rec(values)
        }
        (H::Str, V::Str(_)) => handle(v, out),
        (H::Dict(k, t), V::Dict(d)) => {
            for (key, value) in d.iter() {
                validate(k, &key, at, name, depth + 1, m, schemas)?;
                validate(t, &value, at, name, depth + 1, m, schemas)?;
            }
            handle(v, out)
        }
        (H::Set(t), V::Set(s)) => {
            for v in s.iter() {
                validate(t, &v, at, name, depth + 1, m, schemas)?;
            }
            handle(v, out)
        }
        (H::Tensor { dtype, shape }, V::Tensor(tensor)) => {
            let raw = tensor.raw();
            if dtype.as_ref().is_some_and(|d| d != raw.dtype().name()) {
                return Err(LowerError {
                    at,
                    reason: format!(
                        "X403 argument `{name}` expected {t}, found dtype {}",
                        raw.dtype()
                    ),
                });
            }
            if shape.as_ref().is_some_and(|s| s.len() != raw.shape().len()) {
                return Err(LowerError {
                    at,
                    reason: format!(
                        "X400 argument `{name}` expected {t}, found shape {:?}",
                        raw.shape()
                    ),
                });
            }
            if let Some(shape) = shape {
                for (dim, &size) in shape.iter().zip(raw.shape()) {
                    let ok = match &dim.kind {
                        DimKind::Fixed(n) => *n >= 0 && *n as usize == size,
                        DimKind::Name(n) => match dims.get(n) {
                            Some(&n) => n == size,
                            None => {
                                dims.insert(n.clone(), size);
                                true
                            }
                        },
                        DimKind::Any => true,
                        DimKind::Ellipsis => false,
                    };
                    if !ok {
                        return Err(LowerError {
                            at,
                            reason: format!(
                                "X400 argument `{name}` expected {t}, found shape {:?}",
                                raw.shape()
                            ),
                        });
                    }
                }
            }
            let p = make_tensor(tensor.clone());
            out.tensors.push(p);
            i::Value::Tensor(p as usize)
        }
        _ => return Err(mismatch()),
    })
}
fn handle(v: &V, out: &mut NativeArgs) -> i::Value {
    let v = Rc::new(v.clone());
    let p = Rc::as_ptr(&v) as usize;
    out.handles.push(v);
    i::Value::Handle(p)
}
// Validate opaque container contents once at entry; they stay opaque in the typed body.
fn validate(
    t: &H,
    v: &V,
    at: Pos,
    name: &str,
    depth: usize,
    m: &i::Module,
    schemas: &HashMap<i::RecId, Vec<H>>,
) -> Result<(), LowerError> {
    if depth > 128 {
        return Err(LowerError {
            at,
            reason: "R208 entry value nesting is too deep".into(),
        });
    }
    let ok = match (t, v) {
        (H::Int, V::Int(_)) | (H::Bool, V::Bool(_)) | (H::Str, V::Str(_)) | (H::None, V::None) => {
            true
        }
        (H::Float, V::Int(_)) => true,
        (H::Float, V::Float(n)) => !n.is_nan(),
        (H::Optional(_), V::None) => true,
        (H::Optional(t), v) => return validate(t, v, at, name, depth + 1, m, schemas),
        (H::Tuple(ts), V::Tuple(xs)) if ts.len() == xs.len() => {
            for (t, v) in ts.iter().zip(xs.iter()) {
                validate(t, v, at, name, depth + 1, m, schemas)?;
            }
            true
        }
        (H::List(t), V::List(xs)) => {
            for v in xs.iter() {
                validate(t, v, at, name, depth + 1, m, schemas)?;
            }
            true
        }
        (H::Dict(k, t), V::Dict(d)) => {
            for (key, value) in d.iter() {
                validate(k, &key, at, name, depth + 1, m, schemas)?;
                validate(t, &value, at, name, depth + 1, m, schemas)?;
            }
            true
        }
        (H::Set(t), V::Set(s)) => {
            for v in s.iter() {
                validate(t, &v, at, name, depth + 1, m, schemas)?;
            }
            true
        }
        (H::Record(n), V::Record(r)) if r.type_name() == n => {
            if let Some((id, def)) = m.records.iter().enumerate().find(|(_, d)| d.name == *n) {
                let Some(types) = schemas.get(&i::RecId(id as u32)) else {
                    return Err(error(at, name, t, v));
                };
                if r.values().len() != types.len()
                    || def
                        .fields
                        .iter()
                        .zip(r.ty().fields.iter())
                        .any(|((n, _), other)| n != other.as_str())
                {
                    false
                } else {
                    for (t, v) in types.iter().zip(r.values()) {
                        validate(t, v, at, name, depth + 1, m, schemas)?;
                    }
                    true
                }
            } else {
                false
            }
        }
        (H::Tensor { dtype, shape }, V::Tensor(t)) => {
            dtype.as_ref().is_none_or(|d| d == t.raw().dtype().name())
                && shape.as_ref().is_none_or(|s| {
                    s.len() == t.raw().shape().len()
                        && s.iter().zip(t.raw().shape()).all(|(d, &n)| match d.kind {
                            DimKind::Fixed(k) => k >= 0 && k as usize == n,
                            DimKind::Any | DimKind::Name(_) => true,
                            DimKind::Ellipsis => false,
                        })
                })
        }
        _ => false,
    };
    if ok {
        Ok(())
    } else {
        Err(error(at, name, t, v))
    }
}
// The descriptor keeps its parent buffer alive, including non-contiguous and negative-stride
// views. It is independently RC-owned by generated code; returning it retains that ownership.
struct TensorOwner {
    desc: TensorDesc,
    value: ptl_rt::Tensor,
    _shape: Vec<i64>,
    _strides: Vec<i64>,
}
pub(crate) fn make_tensor(value: ptl_rt::Tensor) -> *mut TensorDesc {
    let raw = value.raw().desc();
    let shape = raw.shape.iter().map(|&n| n as i64).collect::<Vec<_>>();
    let strides = raw.strides.iter().map(|&n| n as i64).collect::<Vec<_>>();
    let dtype = match raw.dtype {
        ptl_tensor::DType::F32 => i::DType::F32,
        ptl_tensor::DType::F64 => i::DType::F64,
        ptl_tensor::DType::I32 => i::DType::I32,
        ptl_tensor::DType::I64 => i::DType::I64,
        ptl_tensor::DType::Bool => i::DType::Bool,
    };
    let desc = TensorDesc {
        rc: 1,
        dtype: dtype as u32,
        rank: shape.len() as u32,
        data: unsafe { raw.data.add(raw.offset * raw.dtype.size_of()) }.cast_mut(),
        shape: shape.as_ptr(),
        strides: strides.as_ptr(),
        drop: Some(drop_tensor),
        owner: std::ptr::null_mut(),
    };
    let mut owner = Box::new(TensorOwner {
        desc,
        value,
        _shape: shape,
        _strides: strides,
    });
    let p = owner.as_mut() as *mut TensorOwner;
    owner.desc.owner = p.cast();
    let desc = &mut owner.desc as *mut TensorDesc;
    let _ = Box::into_raw(owner);
    desc
}
/// P5 borrowed descriptor adapter; only descriptors created by this module are valid.
pub(crate) unsafe fn borrow_tensor(desc: *const TensorDesc) -> ptl_rt::Tensor {
    (&*(*desc).owner.cast::<TensorOwner>()).value.clone()
}
/// Borrow a live descriptor without retaining or boxing its tensor.
pub(crate) unsafe fn tensor_ref<'a>(desc: *const TensorDesc) -> &'a ptl_tensor::Tensor {
    (&*(*desc).owner.cast::<TensorOwner>()).value.raw()
}
/// Only call for an IR-proven consumed temporary; descriptor RC alone cannot
/// prove a local is dead because the uniform host ABI borrows local arguments.
pub(crate) unsafe fn reuse_tensor(desc: *mut TensorDesc, op: ptl_tensor::fused::TileUnary)
    -> ptl_tensor::Result<bool> {
    if (*desc).rc != 1 { return Ok(false); }
    let owner = &mut *(*desc).owner.cast::<TensorOwner>();
    match owner.value.unique_raw_mut() {
        Some(t) => t.try_unary_in_place(op), None => Ok(false),
    }
}
unsafe extern "C" fn drop_tensor(desc: *mut TensorDesc) {
    drop(Box::from_raw((*desc).owner.cast::<TensorOwner>()));
}

/// Decode a native result and consume its owned handle/tensor references.
///
/// # Safety
/// Every opaque pointer must follow this module's RC ABI and be live and owned. A tensor
/// descriptor must have been created by this module (P5/M6 host adapters must preserve it).
/// `value` must match `ty`, and `module` must be the verified module which produced it.
pub unsafe fn take_result(module: &i::Module, ty: Option<i::Ty>, value: i::Value) -> V {
    match (ty, value) {
        (None, i::Value::Unit) => V::None,
        (Some(i::Ty::I64), i::Value::I64(n)) => V::Int(n),
        (Some(i::Ty::F64), i::Value::F64(n)) => V::Float(n),
        (Some(i::Ty::Bool), i::Value::Bool(b)) => V::Bool(b),
        (Some(i::Ty::Opt(_)), i::Value::Opt(None)) => V::None,
        (Some(i::Ty::Opt(t)), i::Value::Opt(Some(v))) => {
            take_result(module, Some(module.ty(t)), *v)
        }
        (Some(i::Ty::List(t)), i::Value::List(vs)) => V::list(
            vs.into_iter()
                .map(|v| take_result(module, Some(module.ty(t)), v))
                .collect(),
        ),
        (Some(i::Ty::Rec(r)), i::Value::Rec(vs)) => {
            let def = module.record(r);
            let values = vs
                .into_iter()
                .zip(&def.fields)
                .map(|(v, (_, t))| take_result(module, Some(*t), v))
                .collect();
            if def.name == "$none" {
                V::None
            } else if def.name.starts_with("$tuple") {
                V::tuple(values)
            } else {
                let fields = def
                    .fields
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>();
                V::Record(
                    ptl_rt::Record::new(ptl_rt::RecordType::new(&def.name, &fields), values)
                        .unwrap(),
                )
            }
        }
        (Some(i::Ty::Handle(_)), i::Value::Handle(p)) => {
            let value = (*(p as *const V)).clone();
            release_handle(p as *mut c_void);
            value
        }
        (Some(i::Ty::Tensor(..)), i::Value::Tensor(p)) => {
            let desc = p as *mut TensorDesc;
            let owner = &*(*desc).owner.cast::<TensorOwner>();
            let value = owner.value.clone();
            ptl_jit::abi::tensor_release(desc);
            V::Tensor(value)
        }
        _ => panic!("result does not match verified native signature"),
    }
}
