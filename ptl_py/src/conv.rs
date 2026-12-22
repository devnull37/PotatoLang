//! Values that cross between this engine and its host (`ptl_rt::Value`).
use crate::sym::s;
use crate::val::*;
use crate::vm::*;
use ptl_rt::Value;
use std::rc::Rc;

pub fn from_value(vm: &mut Vm, v: &Value) -> R<Val> {
    vm.tick(1)?;
    Ok(match v {
        Value::None => Val::None, Value::Int(n) => Val::Int(*n), Value::Float(f) => Val::float(*f), Value::Bool(b) => Val::bool(*b), Value::Str(t) => Val::str(t.as_str()),
        Value::List(l) => { let mut o = Vec::with_capacity(l.len()); for i in 0..l.len() { let x = l.get_value(i as i64)?; o.push(vm.nested(|vm| from_value(vm, &x))?) } let r = ListObj::new(vec![]); for x in &o { r.note(x) } *r.v.borrow_mut() = o; Val::List(r) }
        Value::Tuple(t) => { let mut o = Vec::with_capacity(t.len()); for x in t.iter() { o.push(vm.nested(|vm| from_value(vm, x))?) } Val::tuple(o) }
        Value::Dict(d) => { let r = DictObj::new(Table::default()); for (k, x) in d.iter() { let (k, x) = vm.nested(|vm| Ok((if let Value::Str(t) = k { vm.tick(1)?; vm.data_key(t.as_str()).1 } else { from_value(vm, k)? }, from_value(vm, x)?)))?; vm.dict_set(&r, k, x)? } Val::Dict(r) }
        Value::Set(x) => { let r = SetObj::new(SetTable::default(), false); for k in x.iter() { let k = vm.nested(|vm| from_value(vm, k))?; vm.set_add(&r, k)?; } Val::Set(r) }
        Value::Record(x) => { let r = DictObj::new(Table::default()); for (k, x) in x.fields() { let x = vm.nested(|vm| from_value(vm, x))?; r.note(&x); r.d.borrow_mut().set_str(k.as_str(), x) } Val::Dict(r) }
        Value::Range(r) => Val::Range(Rc::new(RangeObj { start: r.start(), stop: r.stop(), step: r.step() })),
        Value::Tensor(t) => { let l = t.tolist()?; return from_value(vm, &l) }
        Value::Func(_) => return vm.type_err("a host function cannot enter the program"),
    })
}
/// For the host: exact for plain data; other objects become their `repr`.
pub fn to_value(vm: &mut Vm, v: &Val) -> R<Value> {
    vm.tick(1)?;
    if vm.st.busy.len() > 200 { return vm.value_err("value is nested too deeply for the host") }
    let guard = |vm: &mut Vm, p: usize| -> R<()> { if vm.st.busy.contains(&p) { return vm.value_err("Circular reference detected") } vm.st.busy.push(p); Ok(()) };
    Ok(match v.base() {
        Val::None | Val::Unbound => Value::None, Val::Bool(b) => Value::Bool(b.get()), Val::Int(n) => Value::Int(*n), Val::Str(t) => Value::str(&t.s),
        Val::Float(f) if !f.get().is_nan() => Value::Float(f.get()),
        Val::List(l) => { let xs = l.v.borrow().clone(); guard(vm, Rc::as_ptr(l) as usize)?; let r = seq(vm, &xs); vm.st.busy.pop(); Value::List(ptl_rt::list::List::from_vec(r?)) }
        Val::Tuple(t) => { guard(vm, Rc::as_ptr(t) as usize)?; let r = seq(vm, t); vm.st.busy.pop(); Value::Tuple(ptl_rt::list::Tuple::new(r?)) }
        Val::Set(x) => { let xs: Vec<Val> = x.t.borrow().iter().map(|e| e.1.clone()).collect(); let r = seq(vm, &xs)?; Value::Set(ptl_rt::set::Set::from_values(r)?) }
        Val::Dict(d) => {
            let es: Vec<(Val, Val)> = d.d.borrow().iter().map(|e| (e.k.clone(), e.v.clone())).collect();
            guard(vm, Rc::as_ptr(d) as usize)?;
            let mut o = Vec::with_capacity(es.len());
            let mut fail = None;
            for (k, x) in &es { match vm.nested(|vm| Ok((to_value(vm, k)?, to_value(vm, x)?))) { Ok(p) => o.push(p), Err(e) => { fail = Some(e); break } } }
            vm.st.busy.pop();
            if let Some(e) = fail { return Err(e) }
            Value::Dict(ptl_rt::dict::Dict::from_pairs(o)?)
        }
        Val::Range(r) if v.num().is_none() => { let n = r.len(); vm.room(crate::val::us(n))?; let mut o = Vec::with_capacity(n as usize); for i in 0..n { o.push(r.at(i)) } Value::List(ptl_rt::list::List::from_ints(o)) }
        Val::Other(o) if matches!(o.o, Other::Nd(_)) => { let l = vm.method(v, s::tolist, &[])?; return to_value(vm, &l) }
        _ => { let t = vm.repr(v)?; Value::str(&t) }
    })
}
fn seq(vm: &mut Vm, xs: &[Val]) -> R<Vec<Value>> { let mut o = Vec::with_capacity(xs.len()); for x in xs { o.push(vm.nested(|vm| to_value(vm, x))?) } Ok(o) }
