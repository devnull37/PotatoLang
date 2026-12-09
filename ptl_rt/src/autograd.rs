//! M4 functional autodiff shared by all tiers. Structured parameters are trees
//! of float tensors, floats, records and tuples; gradients preserve that tree.
//! Tiers dispatch captured builtin function values through `call_function`.
use crate::{Fault, Func, FuncKind, Record, RtResult, Value, tensor};
use crate::builtins::{BUILTINS, BuiltinContext, CallResult, Caller, Keywords};
use ptl_tensor::{DType, GradCheckOptions, GradCheckReport, GradTape, Tensor as K};

fn leaves(value: &Value, out: &mut Vec<K>) -> RtResult<()> {
    match value {
        Value::Tensor(t) if t.raw().dtype().is_float() => out.push(t.raw().detach()),
        Value::Float(x) => out.push(K::scalar_dtype(*x, DType::F64)),
        Value::Tuple(t) => for v in t.as_slice() { leaves(v, out)?; },
        Value::Record(r) => for v in r.values() { leaves(v, out)?; },
        _ => return Err(Fault::new("X405", "grad parameters must be float tensors, floats, records or tuples of them")),
    }
    Ok(())
}
fn rebuild(value: &Value, tensors: &mut impl Iterator<Item = K>, tracked: bool) -> RtResult<Value> {
    Ok(match value {
        Value::Tensor(_) => tensor::wrap(tensors.next().expect("parameter leaf count")),
        Value::Float(_) => {
            let t = tensors.next().expect("parameter leaf count");
            if tracked { Value::Tensor(crate::Tensor::scalar_carrier(t)) } else { Value::Float(t.item()?) }
        }
        Value::Tuple(t) => Value::tuple(t.as_slice().iter().map(|v| rebuild(v, tensors, tracked)).collect::<RtResult<_>>()?),
        Value::Record(r) => Value::Record(Record::new(r.ty().clone(), r.values().iter().map(|v| rebuild(v, tensors, tracked)).collect::<RtResult<_>>()?)?),
        _ => return Err(Fault::new("X405", "invalid grad parameter tree")),
    })
}
fn loss_tensor(value: &Value) -> RtResult<K> {
    match value {
        Value::Tensor(t) if t.raw().ndim() == 0 && t.raw().dtype().is_float() => Ok(t.raw().clone()),
        Value::Float(x) => Ok(K::scalar_dtype(*x, DType::F64)),
        _ => Err(Fault::new("X405", "grad needs a scalar float loss").with_hint("reduce the loss with sum() or mean()")),
    }
}
/// Differentiate `f` with respect to a single structured first argument.
/// Extra positional arguments are captured by the caller's closure.
pub fn value_and_grad(mut f: impl FnMut(&Value) -> RtResult<Value>, param: &Value) -> RtResult<(Value, Value)> {
    let mut flat = Vec::new();
    leaves(param, &mut flat)?;
    let tape = GradTape::start()?;
    let watched = flat.iter().map(|t| tape.watch(t)).collect::<ptl_tensor::Result<Vec<_>>>()?;
    let tree = rebuild(param, &mut watched.clone().into_iter(), true)?;
    let loss = loss_tensor(&f(&tree)?)?;
    let refs = watched.iter().collect::<Vec<_>>();
    let grads = tape.gradient(&loss, &refs)?;
    let gradient = rebuild(param, &mut grads.into_iter(), false)?;
    let value = crate::Tensor::new(loss.detach()).scalar_value()?;
    Ok((value, gradient))
}
pub fn grad(f: impl FnMut(&Value) -> RtResult<Value>, param: &Value) -> RtResult<Value> {
    value_and_grad(f, param).map(|(_, g)| g)
}
/// Per-element central differences, including nested record/tuple parameters.
pub fn assert_grad_close(mut f: impl FnMut(&Value) -> RtResult<Value>, param: &Value, options: GradCheckOptions) -> RtResult<GradCheckReport> {
    let mut flat = Vec::new();
    leaves(param, &mut flat)?;
    let refs = flat.iter().collect::<Vec<_>>();
    let mut original_fault = None;
    let result = ptl_tensor::assert_grad_close(|p| {
        let result = rebuild(param, &mut p.to_vec().into_iter(), true)
            .and_then(|tree| f(&tree)).and_then(|v| loss_tensor(&v));
        result.map_err(|fault| {
            let err = ptl_tensor::TensorError::new(ptl_tensor::ErrorKind::Autograd, &fault.msg);
            original_fault = Some(fault);
            err
        })
    }, &refs, options);
    if let Some(fault) = original_fault { return Err(fault); }
    result.map_err(|err| {
        if err.message.starts_with("gradient mismatch:") { Fault::new("R209", err.message) }
        else { err.into() }
    })
}

fn transform(name: &str, f: &Value) -> RtResult<Value> {
    if !matches!(f, Value::Func(_)) { return Err(Fault::wrong_type(format!("{name} expects a function"))); }
    let id = BUILTINS.iter().position(|s| s.receiver.is_empty() && s.name == name).expect("AD builtin registry");
    Ok(Value::Func(Func::new(FuncKind::Builtin(id as u32), name, vec![f.clone()])))
}
fn argument<'a>(args: &'a [Value], kwargs: &'a Keywords, i: usize, name: &str) -> Option<&'a Value> {
    args.get(i).or_else(|| kwargs.iter().find(|(k, _)| k == name).map(|(_, v)| v))
}
pub(crate) fn call_builtin(runtime: &mut dyn BuiltinContext, name: &str, args: &[Value], kwargs: &Keywords, caller: &mut dyn Caller) -> RtResult<Value> {
    let params: &[&str] = match name {
        "grad" => &["f", "x"],
        "value_and_grad" => &["f"],
        "assert_grad_close" => &["f", "x", "rtol", "atol"],
        _ => return Err(Fault::wrong_type("unknown autodiff builtin")),
    };
    if args.len() > params.len() { return Err(Fault::wrong_type(format!("{name} has too many arguments"))); }
    for (i, (k, _)) in kwargs.iter().enumerate() {
        if !params.contains(&k.as_str()) || kwargs[..i].iter().any(|(prev, _)| prev == k)
            || params.iter().take(args.len()).any(|p| *p == k) {
            return Err(Fault::wrong_type(format!("{name} got an unknown or duplicate argument {k}")));
        }
    }
    let f = argument(args, kwargs, 0, "f").ok_or_else(|| Fault::wrong_type(format!("{name} requires f")))?;
    if name == "assert_grad_close" {
        if !matches!(f, Value::Func(_)) { return Err(Fault::wrong_type("assert_grad_close expects a function")); }
        let x = argument(args, kwargs, 1, "x").ok_or_else(|| Fault::wrong_type("assert_grad_close requires x"))?;
        let mut options = GradCheckOptions::default();
        if let Some(v) = argument(args, kwargs, 2, "rtol") { options.rtol = tensor::scalar_number(v)?; }
        if let Some(v) = argument(args, kwargs, 3, "atol") { options.atol = tensor::scalar_number(v)?; }
        assert_grad_close(|p| call_function(runtime, f, std::slice::from_ref(p), &[], caller), x, options)?;
        return Ok(Value::None);
    }
    let wrapper = transform(name, f)?;
    if name == "grad" {
        if let Some(x) = argument(args, kwargs, 1, "x") {
            return call_function(runtime, &wrapper, std::slice::from_ref(x), &[], caller);
        }
    }
    Ok(wrapper)
}

/// Call a builtin (including a grad transform) or delegate a user callback to
/// the tier. A transform differentiates only args[0]; other arguments are fixed.
/// Captured transforms have the existing Builtin FuncKind and capture `[f]`.
/// Use this entry point for builtin function *values*, not only name dispatch.
pub fn call_function(runtime: &mut dyn BuiltinContext, function: &Value, args: &[Value], kwargs: &Keywords, caller: &mut dyn Caller) -> RtResult<Value> {
    let Value::Func(f) = function else { return Err(Fault::wrong_type("expected a function")); };
    if let FuncKind::Builtin(id) = f.kind() {
        let spec = BUILTINS.get(id as usize).filter(|s| s.receiver.is_empty() && s.form == "function" && s.name == f.name().as_str())
            .ok_or_else(|| Fault::wrong_type("invalid builtin function"))?;
        if matches!(spec.name, "grad" | "value_and_grad") && f.captures().len() == 1 {
            if !kwargs.is_empty() { return Err(Fault::wrong_type("grad transforms take positional arguments; bind keywords in a lambda")); }
            let p = args.first().ok_or_else(|| Fault::wrong_type("grad transform requires its first argument"))?;
            let original = &f.captures()[0];
            let (loss, gradient) = value_and_grad(|watched| {
                let mut inputs = args.to_vec();
                inputs[0] = watched.clone();
                call_function(runtime, original, &inputs, &[], caller)
            }, p)?;
            return Ok(if spec.name == "grad" { gradient } else { Value::tuple(vec![loss, gradient]) });
        }
        return match runtime.call_with(spec.name, args, kwargs, caller)? {
            CallResult::Value(v) => Ok(v),
            CallResult::Exit(_) => Err(Fault::wrong_type("a callback cannot exit while differentiating")),
        };
    }
    if !kwargs.is_empty() { return Err(Fault::wrong_type("callback keywords must be bound by the tier")); }
    caller.call_in(runtime, function, args)
}

/// Tier dispatch hook: returns None for ordinary calls, so tiers retain their
/// own exit/control-flow handling. Invoke before dispatching a Builtin FuncKind
/// by name, both for expression calls and for Caller callbacks.
pub fn call_transformed(
    runtime: &mut dyn BuiltinContext,
    function: &Value,
    args: &[Value],
    kwargs: &Keywords,
    caller: &mut dyn Caller,
) -> RtResult<Option<Value>> {
    if matches!(function, Value::Func(f) if matches!(f.kind(), FuncKind::Builtin(_))
        && matches!(f.name().as_str(), "grad" | "value_and_grad") && f.captures().len() == 1) {
        call_function(runtime, function, args, kwargs, caller).map(Some)
    } else {
        Ok(None)
    }
}
