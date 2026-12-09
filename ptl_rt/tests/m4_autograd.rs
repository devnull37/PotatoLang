use ptl_rt::{autograd, builtins::{self, CallResult, Runtime}, tensor, Func, FuncKind, Record, RecordType, Value};
use ptl_tensor::{DType, GradCheckOptions, Tensor as K};

fn t(values: &[f64], shape: &[usize]) -> Value {
    tensor::wrap(K::from_vec(values.to_vec(), shape).unwrap())
}
fn raw(v: &Value) -> &K { tensor::expect(v).unwrap() }
fn square_loss(p: &Value) -> ptl_rt::RtResult<Value> {
    Ok(tensor::wrap(raw(p).mul(raw(p))?.sum()?))
}
fn value(r: CallResult) -> Value {
    match r { CallResult::Value(v) => v, _ => panic!("exit") }
}
#[test]
fn structured_parameters_preserve_types_and_accumulate_repeated_uses() {
    let ty = RecordType::new("Params", &["weight", "nested"]);
    let p = Value::Record(Record::new(ty.clone(), vec![
        t(&[1.0, -2.0, 3.0], &[3]),
        Value::tuple(vec![t(&[4.0, 5.0], &[2]), Value::Float(2.0)]),
    ]).unwrap());
    let loss = |q: &Value| -> ptl_rt::RtResult<Value> {
        let Value::Record(r) = q else { panic!() };
        let Value::Tuple(pair) = r.get("nested")? else { panic!() };
        let w = raw(r.get("weight")?);
        let b = raw(&pair.as_slice()[0]);
        let s = raw(&pair.as_slice()[1]);
        Ok(tensor::wrap(w.mul(w)?.sum()?.add(&w.sum()?)?.add(&b.mul(b)?.sum()?)?.mul(s)?))
    };
    let (v, g) = autograd::value_and_grad(loss, &p).unwrap();
    assert_eq!(v, Value::Float(114.0));
    let Value::Record(g) = g else { panic!() };
    assert!(std::rc::Rc::ptr_eq(g.ty(), &ty));
    assert_eq!(raw(g.get("weight").unwrap()).to_f64_vec(), vec![6.0, -6.0, 14.0]);
    let Value::Tuple(pair) = g.get("nested").unwrap() else { panic!() };
    assert_eq!(raw(&pair.as_slice()[0]).to_f64_vec(), vec![16.0, 20.0]);
    assert_eq!(pair.as_slice()[1], Value::Float(57.0));
    let report = autograd::assert_grad_close(loss, &p, GradCheckOptions::default()).unwrap();
    assert_eq!(report.elements, 6);
    assert!(!ptl_tensor::is_grad_enabled());
    // Two copied fields of the same input storage are independent parameters.
    let x = t(&[2.0, 3.0], &[2]);
    let pair = Value::tuple(vec![x.clone(), x.clone()]);
    let g = autograd::grad(|p| {
        let Value::Tuple(p) = p else { panic!() };
        Ok(tensor::wrap(raw(&p.as_slice()[0]).mul_scalar(2.0)?.add(&raw(&p.as_slice()[1]).mul_scalar(3.0)?)?.sum()?))
    }, &pair).unwrap();
    let Value::Tuple(g) = g else { panic!() };
    assert_eq!(raw(&g.as_slice()[0]).to_f64_vec(), vec![2.0, 2.0]);
    assert_eq!(raw(&g.as_slice()[1]).to_f64_vec(), vec![3.0, 3.0]);
}
#[test]
fn callable_factories_sugar_callbacks_and_fixed_extra_arguments() {
    let mut rt: Runtime = Runtime::default();
    let f = Value::Func(Func::new(FuncKind::User(0), "loss", vec![]));
    let p = t(&[2.0, 3.0], &[2]);
    let mut caller = |_f: &Value, args: &[Value]| -> ptl_rt::RtResult<Value> {
        let x = raw(&args[0]);
        let out = x.mul(x)?.sum()?;
        Ok(tensor::wrap(if args.len() > 1 { out.mul(raw(&args[1]))? } else { out }))
    };
    let g = value(rt.call_with("grad", &[f.clone(), p.clone()], &[], &mut caller).unwrap());
    assert_eq!(raw(&g).to_f64_vec(), vec![4.0, 6.0]);
    let wrapper = value(rt.call_with("value_and_grad", &[f.clone()], &[], &mut caller).unwrap());
    let result = autograd::call_function(&mut rt, &wrapper, &[p.clone(), t(&[3.0], &[])], &[], &mut caller).unwrap();
    let Value::Tuple(result) = result else { panic!() };
    assert_eq!(result.as_slice()[0], Value::Float(39.0));
    assert_eq!(raw(&result.as_slice()[1]).to_f64_vec(), vec![12.0, 18.0]);
    let wrapper = value(rt.call("grad", &[builtins::function("sum").unwrap()], &[]).unwrap());
    let mut caller = |_f: &Value, _a: &[Value]| -> ptl_rt::RtResult<Value> { panic!("builtin callback must be handled by runtime") };
    let g = autograd::call_function(&mut rt, &wrapper, &[p.clone()], &[], &mut caller).unwrap();
    assert_eq!(raw(&g).to_f64_vec(), vec![1.0, 1.0]);
    // Higher-order R2 callbacks must also preserve captures of a transform.
    let mapped = value(rt.call("map", &[wrapper, Value::list(vec![p])], &[]).unwrap());
    let Value::List(mapped) = mapped else { panic!() };
    assert_eq!(raw(&mapped.as_slice()[0]).to_f64_vec(), vec![1.0, 1.0]);
}
#[test]
fn runtime_reductions_losses_and_indexing_retain_graph_only_during_grad() {
    let mut rt: Runtime = Runtime::default();
    let x = t(&[2.0, 3.0], &[2]);
    assert_eq!(value(rt.call("sum", &[x.clone()], &[]).unwrap()), Value::Float(5.0));
    let g = autograd::grad(|p| {
        let a = value(rt.call("sum", &[p.clone()], &[])?);
        let b = match p { Value::Tensor(t) => t.index(&Value::Int(0))?, _ => panic!() };
        tensor::binary("*", &a, &b)
    }, &x).unwrap();
    assert_eq!(raw(&g).to_f64_vec(), vec![7.0, 2.0]);
    let y = t(&[1.0, 1.0], &[2]);
    let g = autograd::grad(|p| Ok(value(rt.call("mse", &[p.clone(), y.clone()], &[])?)), &x).unwrap();
    assert_eq!(raw(&g).to_f64_vec(), vec![1.0, 2.0]);
    let logits = t(&[0.2, 0.5, -0.1, 0.7, -0.2, 0.4], &[2, 3]);
    let labels = tensor::wrap(K::from_vec(vec![1i64, 0], &[2]).unwrap());
    autograd::assert_grad_close(|p| Ok(value(rt.call("cross_entropy", &[p.clone(), labels.clone()], &[])?)), &logits, GradCheckOptions::default()).unwrap();
}
#[test]
fn assert_grad_close_and_fault_cleanup() {
    let x = t(&[2.0, 3.0], &[2]);
    autograd::assert_grad_close(square_loss, &x, GradCheckOptions::default()).unwrap();
    let fault = autograd::assert_grad_close(|p| {
        // Deliberately cut the graph to ensure a bad user loss is detected.
        Ok(tensor::wrap(raw(p).detach().mul(raw(p))?.sum()?))
    }, &x, GradCheckOptions::default()).unwrap_err();
    assert_eq!(fault.code, "R209");
    assert!(fault.msg.contains("parameter 0, element 0"));
    let fault = autograd::value_and_grad(|_| Err(ptl_rt::Fault::new("R216", "callback failed")), &x).unwrap_err();
    assert_eq!(fault.code, "R216");
    assert!(!ptl_tensor::is_grad_enabled());
    assert_eq!(autograd::grad(|_| Ok(t(&[1.0], &[1])), &x).unwrap_err().code, "X405");
    assert_eq!(autograd::grad(|_| Ok(Value::Float(4.0)), &x).map(|g| raw(&g).to_f64_vec()).unwrap(), vec![0.0, 0.0]);
    assert!(autograd::grad(square_loss, &x).is_ok());
    let bad = tensor::wrap(K::zeros_dtype(&[2], DType::I64));
    assert_eq!(autograd::grad(square_loss, &bad).unwrap_err().code, "X405");
    let mut rt: Runtime = Runtime::default();
    let f = Value::Func(Func::new(FuncKind::User(0), "loss", vec![]));
    let mut caller = |_f: &Value, args: &[Value]| square_loss(&args[0]);
    assert_eq!(value(rt.call_with("assert_grad_close", &[f, x], &[("rtol".into(), Value::Float(1e-6))], &mut caller).unwrap()), Value::None);
}

#[test]
fn scalar_float_parameters_constructors_and_math_keep_the_tape() {
    let mut rt: Runtime = Runtime::default();
    let p = Value::Float(2.0);
    let g = autograd::grad(|p| {
        let full = value(rt.call("full", &[Value::tuple(vec![Value::Int(2), Value::Int(3)]), p.clone(), Value::str("f64")], &[])?);
        let loss = value(rt.call("sum", &[full], &[])?);
        Ok(value(rt.call("math.log", &[loss], &[])?))
    }, &p).unwrap();
    let Value::Float(g) = g else { panic!() };
    assert!((g - 0.5).abs() < 1e-12);
    let params = Value::tuple(vec![Value::Float(2.0), Value::Float(3.0)]);
    let g = autograd::grad(|p| {
        let x = value(rt.call("tensor", &[p.clone(), Value::str("f64")], &[])?);
        Ok(value(rt.call("sum", &[tensor::binary("*", &x, &x)?], &[])?))
    }, &params).unwrap();
    assert_eq!(g, Value::tuple(vec![Value::Float(4.0), Value::Float(6.0)]));
}

#[test]
fn scalar_reduction_branch_keeps_float_comparison_and_printing_semantics() {
    let x = t(&[2.0, 3.0], &[2]);
    let mut rt: Runtime = Runtime::default();
    let g = autograd::grad(|p| {
        let s = value(rt.call("sum", &[p.clone()], &[])?);
        assert_eq!(ptl_rt::fmt::repr(&s), "5.0");
        if tensor::binary(">", &s, &Value::Float(0.0))?.as_bool()? {
            tensor::binary("*", &s, &s)
        } else {
            tensor::unary("-", &s)
        }
    }, &x).unwrap();
    assert_eq!(raw(&g).to_f64_vec(), vec![10.0, 10.0]);
}
