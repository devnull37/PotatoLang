//! The `_np` module and the attributes and methods of arrays and dtypes.
use super::*;
use reduce::Red;

/// Bind positional and keyword arguments to `names`.
fn bind(vm: &mut Vm, f: &str, a: &[Val], kw: Kw, names: &[&str], need: usize) -> R<Vec<Option<Val>>> {
    if a.len() > names.len() { return vm.type_err(format!("{f}() takes at most {} arguments ({} given)", names.len(), a.len() + kw.len())) }
    let mut out: Vec<Option<Val>> = vec![None; names.len()];
    for (o, v) in out.iter_mut().zip(a) { *o = Some(v.clone()) }
    for (k, v) in kw {
        let k = vm.nm(*k).to_string();
        match names.iter().position(|n| *n == k) {
            Some(i) => { if out[i].is_some() { return vm.type_err(format!("argument for {f}() given by name ('{k}') and position ({})", i + 1)) } out[i] = Some(v.clone()) }
            None => return vm.type_err(format!("{f}() got an unexpected keyword argument '{k}'")),
        }
    }
    if let Some(i) = (0..need).find(|&i| out[i].is_none()) { return vm.type_err(format!("{f}() missing required argument '{}' (pos {})", names[i], i + 1)) }
    Ok(out)
}
fn some(v: &Option<Val>) -> Option<&Val> { v.as_ref().filter(|x| !x.is_none()) }
fn req(v: &Option<Val>) -> Val { v.clone().unwrap_or(Val::None) }
fn arr(vm: &mut Vm, v: &Option<Val>) -> R<Nd> { let v = req(v); from_val(vm, &v, None) }
fn flag(vm: &mut Vm, v: &Option<Val>, default: bool) -> R<bool> { match some(v) { Some(x) => vm.truth(x), None => Ok(default) } }
fn int(vm: &mut Vm, v: &Option<Val>, default: i64) -> R<i64> { match some(v) { Some(x) => vm.index(x), None => Ok(default) } }
fn text(vm: &mut Vm, v: &Option<Val>, default: &str) -> R<String> { match some(v) { Some(x) => Ok(vm.str(x)?.s.to_string()), None => Ok(default.into()) } }
fn tup(v: Vec<Nd>) -> Val { Val::tuple(v.into_iter().map(Nd::val).collect()) }
/// `axis=` as a set of dimensions.
fn axes(vm: &mut Vm, v: Option<&Val>, nd: usize) -> R<Option<Vec<usize>>> {
    let Some(v) = v else { return Ok(None) };
    let list = match v { Val::Tuple(t) => t.v.clone(), v => vec![v.clone()] };
    if list.len() > MAX_DIMS { return vm.value_err("duplicate value in 'axis'") }
    let mut out: Vec<usize> = vec![];
    for x in &list {
        if let Val::Float(_) = x { return vm.type_err("'float' object cannot be interpreted as an integer") }
        let a = shape::axis_val(vm, x, nd)?;
        if out.contains(&a) { return vm.value_err("duplicate value in 'axis'") }
        out.push(a);
    }
    Ok(Some(out))
}
/// One axis, or the flattened array when `axis` is None.
fn line(vm: &mut Vm, a: Nd, axis: Option<&Val>) -> R<(Nd, usize)> {
    match axis {
        None => Ok((shape::ravel(vm, &a)?, 0)),
        Some(x) => { let k = shape::axis_val(vm, x, a.ndim())?; Ok((a, k)) }
    }
}
/// Give back `r`, or store it in `out=`.
fn deliver(vm: &mut Vm, name: &str, r: Nd, out: &Option<Val>) -> R<Val> {
    let Some(o) = some(out) else { return r.ret(vm) };
    let o = match o { Val::Tuple(t) if t.v.len() == 1 => &t.v[0], o => o };
    let Some(t) = as_nd(o) else { return vm.type_err("output must be an array") };
    let t = t.clone();
    ufunc::write_out(vm, name, &r, &t, None)?;
    Ok(o.clone())
}

fn reduction(vm: &mut Vm, a: &[Val], kw: Kw, op: Red, name: &str) -> R<Val> {
    if matches!((op, a.first()), (Red::Sum, Some(Val::Gen(_)))) { return vm.type_err("Calling np.sum(generator) is deprecated. Use np.sum(np.fromiter(generator)) or the python sum builtin instead.") }
    let names: &[&str] = match op {
        Red::Sum | Red::Prod => &["a", "axis", "dtype", "out", "keepdims", "initial", "where"],
        Red::Mean => &["a", "axis", "dtype", "out", "keepdims", "where"],
        Red::Var | Red::Std => &["a", "axis", "dtype", "out", "ddof", "keepdims", "where", "correction"],
        Red::Min | Red::Max => &["a", "axis", "out", "keepdims", "initial", "where"],
        Red::ArgMin | Red::ArgMax | Red::Ptp => &["a", "axis", "out", "keepdims"],
        Red::Any | Red::All => &["a", "axis", "out", "keepdims", "where"],
        Red::CountNonzero => &["a", "axis", "keepdims"],
        Red::Median => &["a", "axis", "out", "overwrite_input", "keepdims"],
    };
    let p = bind(vm, name, a, kw, names, 1)?;
    let get = |n: &str| names.iter().position(|x| *x == n).and_then(|i| p[i].clone());
    let x = arr(vm, &p[0])?;
    let (w, initial) = (get("where"), get("initial").filter(|v| !v.is_none()));
    if w.as_ref().is_some_and(|w| !matches!(w, Val::Bool(Flag::T))) || initial.is_some() {
        let f = np_global(vm, "_reduce_where")?;
        let args = [Val::str(name), x.val(), req(&p[1]), w.unwrap_or(Val::Bool(Flag::T)), initial.unwrap_or(Val::None), get("keepdims").unwrap_or(Val::Bool(Flag::F))];
        return vm.call(&f, &args, NO_KW);
    }
    let axis = get("axis");
    let ax = some(&axis);
    if matches!(op, Red::ArgMin | Red::ArgMax) && matches!(ax, Some(Val::Tuple(_))) { return vm.type_err("'tuple' object cannot be interpreted as an integer") }
    let ax = if x.ndim() == 0 && matches!(ax, Some(Val::Int(0 | -1))) { None } else { axes(vm, ax, x.ndim())? };
    let keep = flag(vm, &get("keepdims"), false)?;
    let ddof = match some(&get("ddof")).or(some(&get("correction"))) { Some(d) => vm.to_f64(d)?, None => 0.0 };
    let dtype = opt_dtype(vm, get("dtype").as_ref())?;
    let r = reduce::reduce(vm, op, &x, ax.as_deref(), keep, ddof, dtype)?;
    deliver(vm, name, r, &get("out"))
}

fn cumulative(vm: &mut Vm, a: &[Val], kw: Kw, prod: bool, name: &str) -> R<Val> {
    let p = bind(vm, name, a, kw, &["a", "axis", "dtype", "out"], 1)?;
    let x = arr(vm, &p[0])?;
    let x = if x.ndim() == 0 { shape::ravel(vm, &x)? } else { x };
    let (x, axis) = line(vm, x, some(&p[1]))?;
    let dtype = opt_dtype(vm, p[2].as_ref())?;
    let r = reduce::cumulate(vm, &x, axis, prod, dtype)?;
    deliver(vm, name, r, &p[3])
}

/// numpy's ufuncs, by name, with `out=`, `where=` and `dtype=`.
fn ufunc_call(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [name, args, out, mask, dtype] = a else { return vm.type_err("ufunc() takes 5 arguments") };
    let name = vm.str(name)?.s.to_string();
    let Val::Tuple(args) = args else { return vm.type_err("ufunc arguments must be a tuple") };
    let dtype = opt_dtype(vm, Some(dtype))?;
    let r = if let Some((_, op)) = ufunc::BINS.iter().find(|x| x.0 == name) {
        let [x, y] = &args.v[..] else { return vm.type_err(format!("{name}() takes from 2 to 3 positional arguments but {} were given", args.v.len())) };
        let (Some(mut x), Some(mut y)) = (ufunc::operand(vm, x)?, ufunc::operand(vm, y)?) else { return raise_np(vm, "_UFuncNoLoopError", &format!("ufunc '{name}' not supported for the input types, and the inputs could not be safely coerced to any supported types according to the casting rule ''safe''")) };
        if let Some(d) = dtype.filter(|d| d.numeric() && !op.is_cmp()) {
            for o in [&mut x, &mut y] { if let ufunc::Opnd::Arr(n) = o { if n.dt != d { *n = cast(vm, n, d)? } } }
        }
        ufunc::binary(vm, *op, x, y)?
    } else if let Some((_, op)) = ufunc::UNS.iter().find(|x| x.0 == name) {
        let [x] = &args.v[..] else { return vm.type_err(format!("{name}() takes from 1 to 2 positional arguments but {} were given", args.v.len())) };
        let x = from_val(vm, x, None)?;
        ufunc::unary(vm, *op, &x)?
    } else { return vm.value_err(format!("unknown ufunc {name}")) };
    let r = match dtype { Some(d) if d != r.dt => cast(vm, &r, d)?, _ => r };
    let mask = if mask.is_none() || matches!(mask, Val::Bool(Flag::T)) { None } else { Some(from_val(vm, mask, Some(Dt::Bool))?) };
    if out.is_none() {
        let Some(m) = mask else { return r.ret(vm) };
        // numpy leaves the unselected cells undefined; zeros are what a fresh buffer holds
        let s = ufunc::broadcast_shapes(vm, &[&r.shape, &m.shape])?;
        let t = Nd::zeros(vm, r.dt, s)?;
        ufunc::write_out(vm, &name, &r, &t, Some(&m))?;
        return t.ret(vm);
    }
    let o = match out { Val::Tuple(t) if t.v.len() == 1 => &t.v[0], o => o };
    let Some(t) = as_nd(o) else { return vm.type_err("return arrays must be of ArrayType") };
    let t = t.clone();
    ufunc::write_out(vm, &name, &r, &t, mask.as_ref())?;
    Ok(o.clone())
}

fn array(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "array", a, kw, &["object", "dtype", "copy", "order", "subok", "ndmin", "like"], 1)?;
    let v = req(&p[0]);
    let dt = opt_dtype(vm, p[1].as_ref())?;
    let shares = as_nd(&v).is_some_and(|x| dt.is_none_or(|d| d == x.dt));
    let mut x = from_val(vm, &v, dt)?;
    if shares && flag(vm, &p[2], true)? { x = x.copy(vm)? }
    let ndmin = int(vm, &p[5], 0)?.clamp(0, MAX_DIMS as i64) as usize;
    if x.ndim() < ndmin {
        let mut s = vec![1; ndmin - x.ndim()];
        s.extend(&x.shape);
        let mut st = vec![0; ndmin - x.ndim()];
        st.extend(&x.strides);
        x = x.view_of(s, st, x.offset);
    }
    Ok(x.val())
}
fn asarray(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "asarray", a, kw, &["a", "dtype", "order", "device", "copy"], 1)?;
    let v = req(&p[0]);
    let dt = opt_dtype(vm, p[1].as_ref())?;
    let shares = as_nd(&v).is_some_and(|x| dt.is_none_or(|d| d == x.dt));
    if shares && !flag(vm, &p[4], false)? { return Ok(v) }
    let x = from_val(vm, &v, dt)?;
    Ok(if shares { x.copy(vm)? } else { x }.val())
}
fn filled(vm: &mut Vm, a: &[Val], kw: Kw, name: &str, v: i64) -> R<Val> {
    let p = bind(vm, name, a, kw, &["shape", "dtype", "order", "device", "like"], 1)?;
    let s = req(&p[0]);
    let s = shape::shape_arg(vm, &s)?;
    let dt = opt_dtype(vm, p[1].as_ref())?.unwrap_or(Dt::F64);
    let dt = if dt == Dt::Str(0) { Dt::Str(1) } else { dt };
    if v == 0 {
        let z = Nd::zeros(vm, dt, s)?;
        if name == "empty" { z.blank() }
        return Ok(z.val())
    }
    let val = if matches!(dt, Dt::Str(_)) { Val::str("1") } else { Val::Int(v) };
    Ok(shape::full(vm, s, &val, Some(dt))?.val())
}
fn full(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "full", a, kw, &["shape", "fill_value", "dtype", "order", "device", "like"], 2)?;
    let s = req(&p[0]);
    let s = shape::shape_arg(vm, &s)?;
    let dt = opt_dtype(vm, p[2].as_ref())?;
    let v = req(&p[1]);
    Ok(shape::full(vm, s, &v, dt)?.val())
}
fn arange(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let dt = kw.iter().find(|k| k.0 == s::dtype).map(|k| k.1.clone()).or_else(|| a.get(3).cloned());
    let mut named: [Option<Val>; 3] = [None, None, None];
    for (k, v) in kw { match vm.nm(*k) { "start" => named[0] = Some(v.clone()), "stop" => named[1] = Some(v.clone()), "step" => named[2] = Some(v.clone()), "dtype" | "like" | "device" => {} k => { let k = k.to_string(); return vm.type_err(format!("arange() got an unexpected keyword argument '{k}'")) } } }
    let (start, stop, step) = match a.len() {
        0 => match (&named[0], &named[1]) { (s, Some(e)) => (s.clone().unwrap_or(Val::Int(0)), e.clone(), named[2].clone()), (Some(e), None) => (Val::Int(0), e.clone(), named[2].clone()), _ => return vm.type_err("arange() requires stop to be specified.") },
        1 => match &named[1] { Some(e) => (a[0].clone(), e.clone(), named[2].clone()), None => (Val::Int(0), a[0].clone(), named[2].clone()) },
        2 => (a[0].clone(), a[1].clone(), named[2].clone()),
        _ => (a[0].clone(), a[1].clone(), Some(a[2].clone())),
    };
    let dt = opt_dtype(vm, dt.as_ref())?;
    let step = step.filter(|x| !x.is_none()).unwrap_or(Val::Int(1));
    Ok(shape::arange(vm, &start, &stop, &step, dt)?.val())
}
fn eye(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "eye", a, kw, &["N", "M", "k", "dtype", "order", "device", "like"], 1)?;
    let n = req(&p[0]);
    let n = shape::dim(vm, &n)?;
    let m = match some(&p[1]) { Some(x) => shape::dim(vm, x)?, None => n };
    let k = int(vm, &p[2], 0)?;
    let dt = opt_dtype(vm, p[3].as_ref())?.unwrap_or(Dt::F64);
    Ok(shape::eye(vm, n, m, k, dt)?.val())
}
/// `reshape` in C or Fortran order.
fn shaped(vm: &mut Vm, x: &Nd, want: &[i64], order: &str) -> R<Nd> {
    if order == "F" {
        let t = shape::transpose(vm, x, None)?;
        let back: Vec<i64> = want.iter().rev().copied().collect();
        let r = shape::reshape(vm, &t, &back)?;
        return shape::transpose(vm, &r, None);
    }
    shape::reshape(vm, x, want)
}
fn reshape(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "reshape", a, kw, &["a", "shape", "order", "newshape", "copy"], 1)?;
    let x = arr(vm, &p[0])?;
    let Some(s) = some(&p[1]).or(some(&p[3])) else { return vm.type_err("reshape() missing 1 required positional argument: 'shape'") };
    let want = shape::ints(vm, s)?;
    let order = text(vm, &p[2], "C")?;
    Ok(shaped(vm, &x, &want, &order)?.val())
}
fn mreshape(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let x = arr(vm, &a.first().cloned())?;
    let want = match &a[1.min(a.len())..] { [] => return Ok(x.view_of(x.shape.clone(), x.strides.clone(), x.offset).val()), [one] => shape::ints(vm, one)?, many => { let t = Val::tuple(many.to_vec()); shape::ints(vm, &t)? } };
    let order = match kw.iter().find(|k| vm.nm(k.0) == "order") { Some(k) => vm.str(&k.1)?.s.to_string(), None => "C".into() };
    Ok(shaped(vm, &x, &want, &order)?.val())
}
fn ravel(vm: &mut Vm, a: &[Val], kw: Kw, copy: bool) -> R<Val> {
    let p = bind(vm, if copy { "flatten" } else { "ravel" }, a, kw, &["a", "order"], 1)?;
    let x = arr(vm, &p[0])?;
    let x = if text(vm, &p[1], "C")? == "F" { shape::transpose(vm, &x, None)? } else { x };
    let r = if copy { shape::flatten(vm, &x)? } else { shape::ravel(vm, &x)? };
    Ok(r.val())
}
fn transpose(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "transpose", a, kw, &["a", "axes"], 1)?;
    let x = arr(vm, &p[0])?;
    let perm = match some(&p[1]) { Some(v) => Some(shape::ints(vm, v)?), None => None };
    Ok(shape::transpose(vm, &x, perm)?.val())
}
fn mtranspose(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let x = arr(vm, &a.first().cloned())?;
    let perm = match &a[1.min(a.len())..] { [] | [Val::None] => None, [one @ (Val::Tuple(_) | Val::List(_))] => Some(shape::ints(vm, one)?), many => { let t = Val::tuple(many.to_vec()); Some(shape::ints(vm, &t)?) } };
    Ok(shape::transpose(vm, &x, perm)?.val())
}
fn concatenate(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "concatenate", a, kw, &["arrays", "axis", "out", "dtype", "casting"], 1)?;
    let seq = req(&p[0]);
    let items = match as_nd(&seq) { Some(x) => { let x = x.clone(); split_first(vm, &x)? } None => vm.collect(&seq)? };
    let mut xs = Vec::with_capacity(items.len());
    for v in &items { xs.push(from_val(vm, v, None)?) }
    let axis = match &p[1] { None => Some(0), Some(Val::None) => None, Some(v) => Some(vm.index(v)?) };
    let dt = opt_dtype(vm, p[3].as_ref())?;
    let r = shape::concat(vm, &xs, axis, dt)?;
    match some(&p[2]) { Some(_) => deliver(vm, "concatenate", r, &p[2]), None => Ok(r.val()) }
}
fn shape_op(vm: &mut Vm, a: &[Val], kw: Kw, name: &str) -> R<Val> {
    let names: &[&str] = match name {
        "swapaxes" => &["a", "axis1", "axis2"], "moveaxis" => &["a", "source", "destination"], "squeeze" => &["a", "axis"], "expand_dims" => &["a", "axis"], "broadcast_to" => &["array", "shape", "subok"],
        "repeat" => &["a", "repeats", "axis"], "tile" => &["A", "reps"], "roll" => &["a", "shift", "axis"], "flip" => &["m", "axis"], "diagonal" => &["a", "offset", "axis1", "axis2"], "diag" => &["v", "k"], "tril" | "triu" => &["m", "k"], _ => &["a"],
    };
    let need = match name { "swapaxes" | "moveaxis" => 3, "expand_dims" | "broadcast_to" | "repeat" | "tile" | "roll" => 2, _ => 1 };
    let p = bind(vm, name, a, kw, names, need)?;
    let x = arr(vm, &p[0])?;
    let r = match name {
        "swapaxes" => { let i = req(&p[1]); let j = req(&p[2]); let i = shape::axis_val(vm, &i, x.ndim())?; let j = shape::axis_val(vm, &j, x.ndim())?; shape::swapaxes(&x, i, j) }
        "moveaxis" => {
            let src = req(&p[1]);
            let dst = req(&p[2]);
            let src = axes(vm, Some(&src), x.ndim())?.unwrap_or_default();
            let dst = axes(vm, Some(&dst), x.ndim())?.unwrap_or_default();
            if src.len() != dst.len() { return vm.value_err("`source` and `destination` arguments must have the same number of elements") }
            let mut order: Vec<usize> = (0..x.ndim()).filter(|i| !src.contains(i)).collect();
            let mut moves: Vec<(usize, usize)> = dst.iter().copied().zip(src.iter().copied()).collect();
            moves.sort();
            for (to, from) in moves { order.insert(to.min(order.len()), from) }
            x.view_of(order.iter().map(|&d| x.shape[d]).collect(), order.iter().map(|&d| x.strides[d]).collect(), x.offset)
        }
        "squeeze" => shape::squeeze(vm, &x, some(&p[1]))?,
        "expand_dims" => { let ax = req(&p[1]); shape::expand_dims(vm, &x, &ax)? }
        "broadcast_to" => { let s = req(&p[1]); let s = shape::shape_arg(vm, &s)?; shape::broadcast_to(vm, &x, &s)?.locked(1) }
        "repeat" => { let n = req(&p[1]); let ax = match some(&p[2]) { Some(v) => Some(vm.index(v)?), None => None }; shape::repeat(vm, &x, &n, ax)? }
        "tile" => { let n = req(&p[1]); shape::tile(vm, &x, &n)? }
        "roll" => { let n = req(&p[1]); shape::roll(vm, &x, &n, some(&p[2]))? }
        "flip" => shape::flip(vm, &x, some(&p[1]))?,
        "diagonal" => { let k = int(vm, &p[1], 0)?; let i = int(vm, &p[2], 0)?; let j = int(vm, &p[3], 1)?; shape::diagonal(vm, &x, k, i, j)? }
        "diag" => { let k = int(vm, &p[1], 0)?; let r = shape::diag(vm, &x, k)?; if x.ndim() == 2 { r.copy(vm)? } else { r } }
        "tril" | "triu" => { let k = int(vm, &p[1], 0)?; shape::triangle(vm, &x, k, name == "triu")? }
        "nonzero" => { let v = shape::nonzero(vm, &x)?; return Ok(tup(v)) }
        _ => return vm.value_err("unknown operation"),
    };
    Ok(r.val())
}
fn where_(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    if !kw.is_empty() { return vm.type_err("where() takes no keyword arguments") }
    match a {
        [c] => { let c = from_val(vm, c, None)?; let v = shape::nonzero(vm, &c)?; Ok(tup(v)) }
        [c, x, y] => Ok(shape::where3(vm, c, x, y)?.val()),
        _ => vm.value_err("either both or neither of x and y should be given"),
    }
}
fn round(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "round", a, kw, &["a", "decimals", "out"], 1)?;
    let x = arr(vm, &p[0])?;
    let n = int(vm, &p[1], 0)?;
    let r = ufunc::round(vm, &x, n)?;
    deliver(vm, "round", r, &p[2])
}
fn quantile(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, q, axis, method, keep] = a else { return vm.type_err("quantile() takes 5 arguments") };
    let x = from_val(vm, x, None)?;
    let q = from_val(vm, q, Some(Dt::F64))?;
    let qshape = q.shape.clone();
    let q = q.f(vm)?;
    let axis = axes(vm, (!axis.is_none()).then_some(axis), x.ndim())?;
    let method = vm.str(method)?.s.to_string();
    let keep = vm.truth(keep)?;
    let r = reduce::quantile(vm, &x, &q, axis.as_deref(), keep, &method, false)?;
    let mut shape = qshape;
    shape.extend(&r.shape[1..]);
    checked_size(vm, &shape)?;
    Nd::new(r.dt, shape, r.data(vm)?).ret(vm)
}
fn sort(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "sort", a, kw, &["a", "axis", "kind", "order", "stable"], 1)?;
    let x = arr(vm, &p[0])?;
    let axis = match &p[1] { None => Some(Val::Int(-1)), Some(Val::None) => None, Some(v) => Some(v.clone()) };
    let x = x.copy(vm)?;
    let (x, axis) = line(vm, x, axis.as_ref())?;
    reduce::sort(vm, &x, axis)?;
    Ok(x.val())
}
fn msort(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "sort", a, kw, &["a", "axis", "kind", "order", "stable"], 1)?;
    let x = arr(vm, &p[0])?;
    let axis = some(&p[1]).cloned().unwrap_or(Val::Int(-1));
    let axis = shape::axis_val(vm, &axis, x.ndim())?;
    reduce::sort(vm, &x, axis)?;
    Ok(Val::None)
}
fn argsort(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "argsort", a, kw, &["a", "axis", "kind", "order", "stable"], 1)?;
    let x = arr(vm, &p[0])?;
    let axis = match &p[1] { None => Some(Val::Int(-1)), Some(Val::None) => None, Some(v) => Some(v.clone()) };
    let x = if x.ndim() == 0 { shape::ravel(vm, &x)? } else { x };
    let (x, axis) = line(vm, x, axis.as_ref())?;
    Ok(reduce::argsort(vm, &x, axis)?.val())
}
fn searchsorted(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "searchsorted", a, kw, &["a", "v", "side", "sorter"], 2)?;
    let x = arr(vm, &p[0])?;
    let v = arr(vm, &p[1])?;
    if x.ndim() != 1 { return vm.value_err("object too deep for desired array") }
    let side = text(vm, &p[2], "left")?;
    if side != "left" && side != "right" { let t = crate::ops::repr_str(&side); return vm.value_err(format!("search side must be 'left' or 'right' (got {t})")) }
    let dt = promote(x.dt, v.dt);
    let x = match some(&p[3]) {
        Some(s) => { let s = from_val(vm, s, Some(Dt::I64))?; index::getitem(vm, &x, &s.val()).and_then(|r| from_val(vm, &r, None))? }
        None => x,
    };
    let shape = v.shape.clone();
    let x = if x.dt == dt { x.data(vm)? } else { cast(vm, &x, dt)?.data(vm)? };
    let v = if v.dt == dt { v.data(vm)? } else { cast(vm, &v, dt)?.data(vm)? };
    let r = reduce::searchsorted(vm, &x, &v, side == "right")?;
    Nd::new(Dt::I64, shape, Data::I64(r)).ret(vm)
}
fn unique_raw(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let x = arr(vm, &a.first().cloned())?;
    let flat = x.data(vm)?;
    let u = reduce::unique(vm, &flat)?;
    let ints = |v: Vec<i64>, shape: Vec<usize>| Nd::new(Dt::I64, shape, Data::I64(v));
    let k = u.values.len();
    Ok(tup(vec![Nd::new(x.dt, vec![k], u.values), ints(u.index, vec![k]), ints(u.inverse, x.shape.clone()), ints(u.counts, vec![k])]))
}
fn bincount(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "bincount", a, kw, &["x", "weights", "minlength"], 1)?;
    let x = arr(vm, &p[0])?;
    if x.ndim() != 1 { return vm.value_err(if x.ndim() == 0 { "object of too small depth for desired array" } else { "object too deep for desired array" }) }
    if x.size() > 0 && !(x.dt.is_int() || x.dt == Dt::Bool) { return vm.type_err(format!("Cannot cast array data from dtype('{}') to dtype('int64') according to the rule 'safe'", x.dt.name())) }
    let v = x.i(vm)?;
    if v.iter().any(|x| *x < 0) { return vm.value_err("'list' argument must have no negative elements") }
    let min = int(vm, &p[2], 0)?;
    if min < 0 { return vm.value_err("'minlength' must not be negative") }
    let n = v.iter().map(|x| *x as u64 + 1).max().unwrap_or(0).max(min as u64);
    let n = checked_size(vm, &[n.min(MAX_SIZE as u64 + 1) as usize])?;
    budget(vm, Dt::F64, n)?;
    match some(&p[1]) {
        Some(w) => {
            let w = from_val(vm, w, Some(Dt::F64))?;
            if w.shape != x.shape { return vm.value_err("The weights and list don't have the same length.") }
            let mut o = vec![0.0; n];
            for (i, w) in v.iter().zip(w.f(vm)?) { o[*i as usize] += w }
            Ok(Nd::new(Dt::F64, vec![n], Data::F64(o)).val())
        }
        None => {
            let mut o = vec![0i64; n];
            for i in v { o[i as usize] += 1 }
            Ok(Nd::new(Dt::I64, vec![n], Data::I64(o)).val())
        }
    }
}
/// The elements as little-endian bytes, in C (or Fortran) order.
fn tobytes(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "tobytes", a, kw, &["a", "order"], 1)?;
    let mut x = arr(vm, &p[0])?;
    if p[1].as_ref().and_then(|o| o.as_str()).is_some_and(|o| o.s == "F") { x = shape::transpose(vm, &x, None)? }
    let (n, width) = (x.size(), x.dt.size());
    vm.tick(n as u64 / 8 + 1)?;
    vm.room(n.saturating_mul(width))?;
    let data = x.data(vm)?;
    let mut out = Vec::with_capacity(n.saturating_mul(width));
    macro_rules! le { ($v:ident) => { for x in $v { out.extend_from_slice(&x.to_le_bytes()) } } }
    match data {
        Data::Bool(v) => out.extend(v.iter().map(|&b| b as u8)),
        Data::I8(v) => le!(v), Data::I16(v) => le!(v), Data::I32(v) => le!(v), Data::I64(v) => le!(v),
        Data::U8(v) => le!(v), Data::U16(v) => le!(v), Data::U32(v) => le!(v), Data::U64(v) => le!(v), Data::F32(v) => le!(v), Data::F64(v) => le!(v),
        Data::C128(v) => for (re, im) in v { out.extend_from_slice(&re.to_le_bytes()); out.extend_from_slice(&im.to_le_bytes()) },
        Data::Str(v) => for t in v {
            let end = out.len() + width;
            for c in t.chars().take(width / 4) { out.extend_from_slice(&(c as u32).to_le_bytes()) }
            out.resize(end, 0);
        },
        Data::Obj(_) => return vm.value_err("an object array has no bytes"),
    }
    Ok(Val::bytes(out))
}
/// A one-dimensional array read from little-endian bytes.
fn frombuffer(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "frombuffer", a, kw, &["buffer", "dtype", "count", "offset", "like"], 1)?;
    let source = req(&p[0]);
    let Some(bytes) = vm.bytes_of(&source) else { return vm.type_err("a bytes-like object is required") };
    let d = match &p[1] { Some(d) if !d.is_none() => to_dtype(vm, d)?, _ => Dt::F64 };
    let width = d.size();
    if width == 0 || d == Dt::Obj { return vm.value_err("itemsize cannot be zero in type") }
    let offset = match &p[3] { Some(v) => vm.index(v)?, None => 0 };
    if offset < 0 || offset as u64 > bytes.len() as u64 { return vm.value_err(format!("offset must be non-negative and no greater than buffer length ({})", bytes.len())) }
    let rest = &bytes[offset as usize..];
    let count = match &p[2] { Some(v) => vm.index(v)?, None => -1 };
    let n = if count < 0 {
        if rest.len() % width != 0 { return vm.value_err("buffer size must be a multiple of element size") }
        rest.len() / width
    } else {
        if count as u64 > (rest.len() / width) as u64 { return vm.value_err("buffer is smaller than requested size") }
        count as usize
    };
    vm.tick(n as u64 / 8 + 1)?;
    budget(vm, d, n)?;
    let used = &rest[..n * width];
    macro_rules! le { ($t:ty, $k:ident) => { Data::$k(used.chunks_exact(width).map(|c| <$t>::from_le_bytes(c.try_into().unwrap_or_default())).collect()) } }
    let data = match d {
        Dt::Bool => Data::Bool(used.iter().map(|&b| b != 0).collect()),
        Dt::I8 => le!(i8, I8), Dt::I16 => le!(i16, I16), Dt::I32 => le!(i32, I32), Dt::I64 => le!(i64, I64),
        Dt::U8 => le!(u8, U8), Dt::U16 => le!(u16, U16), Dt::U32 => le!(u32, U32), Dt::U64 => le!(u64, U64), Dt::F32 => le!(f32, F32), Dt::F64 => le!(f64, F64),
        Dt::C128 => Data::C128(used.chunks_exact(16).map(|c| (f64::from_le_bytes(c[..8].try_into().unwrap_or_default()), f64::from_le_bytes(c[8..].try_into().unwrap_or_default()))).collect()),
        Dt::Str(_) => Data::Str(used.chunks_exact(width).map(|c| {
            let text: String = c.chunks_exact(4).map(|u| char::from_u32(u32::from_le_bytes(u.try_into().unwrap_or_default())).unwrap_or('\u{fffd}')).collect();
            text.trim_end_matches('\0').into()
        }).collect()),
        Dt::Obj => return vm.value_err("itemsize cannot be zero in type"),
    };
    let r = Nd::new(d, vec![n], data);
    Ok(if matches!(source.base(), Val::Bytes(_)) { r.locked(3) } else { r }.val())
}
fn astype(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "astype", a, kw, &["a", "dtype", "order", "casting", "subok", "copy"], 2)?;
    let x = arr(vm, &p[0])?;
    let d = req(&p[1]);
    let d = to_dtype(vm, &d)?;
    let same = d == x.dt || (d == Dt::Str(0) && matches!(x.dt, Dt::Str(_)));
    if same { return if flag(vm, &p[5], true)? { Ok(x.copy(vm)?.val()) } else { Ok(req(&p[0])) } }
    Ok(cast(vm, &x, d)?.val())
}
fn copy(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "copy", a, kw, &["a", "order", "subok"], 1)?;
    let x = arr(vm, &p[0])?;
    Ok(x.copy(vm)?.val())
}
fn nested(vm: &mut Vm, x: &Nd, axis: usize, off: isize) -> R<Val> {
    if axis == x.ndim() { vm.tick(1)?; return element(vm, &x.buf.borrow(), off.max(0) as usize) }
    let n = x.shape[axis];
    vm.tick(n as u64 / 8 + 1)?;
    vm.room(n.saturating_mul(24))?;
    let mut out = Vec::with_capacity(n);
    for i in 0..n { out.push(nested(vm, x, axis + 1, off + i as isize * x.strides[axis])?) }
    Ok(Val::list(out))
}
fn tolist(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let x = arr(vm, &a.first().cloned())?;
    nested(vm, &x, 0, x.offset as isize)
}
fn item(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let x = arr(vm, &a.first().cloned())?;
    let rest = &a[1.min(a.len())..];
    let at = match rest {
        [] => { if x.size() != 1 { return vm.value_err("can only convert an array of size 1 to a Python scalar") } x.offsets().next().unwrap_or(x.offset) }
        [Val::Int(k)] => {
            let n = x.size() as i64;
            let i = if *k < 0 { k.saturating_add(n) } else { *k };
            if i < 0 || i >= n { return vm.err(s::IndexError, format!("index {k} is out of bounds for size {n}")) }
            let (mut left, mut off) = (i as usize, x.offset as isize);
            for (n, step) in x.shape.iter().zip(&x.strides).rev() { off += (left % n) as isize * step; left /= n }
            off.max(0) as usize
        }
        many => {
            let many = match many { [Val::Tuple(t)] => t.v.clone(), m => m.to_vec() };
            if many.len() != x.ndim() { return vm.value_err("incorrect number of indices for array") }
            let mut off = x.offset as isize;
            for (d, v) in many.iter().enumerate() {
                let k = vm.index(v)?;
                let n = x.shape[d] as i64;
                let i = if k < 0 { k.saturating_add(n) } else { k };
                if i < 0 || i >= n { return vm.err(s::IndexError, format!("index {k} is out of bounds for axis {d} with size {n}")) }
                off += i as isize * x.strides[d];
            }
            off.max(0) as usize
        }
    };
    Ok(x.py_at(at))
}
fn fill_(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, v] = a else { return vm.type_err("fill() takes exactly one argument") };
    let Some(x) = as_nd(x) else { return vm.type_err("fill() needs an array") };
    let x = x.clone();
    let y = shape::full(vm, x.shape.clone(), v, Some(x.dt))?;
    index::assign_all(vm, &x, &y)?;
    Ok(Val::None)
}
fn assign(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, v] = a else { return vm.type_err("assign() takes 2 arguments") };
    let Some(t) = as_nd(x) else { return vm.type_err("assignment target must be an array") };
    let t = t.clone();
    let y = from_val(vm, v, None)?;
    index::assign_all(vm, &t, &y)?;
    Ok(Val::None)
}
/// Do two arrays use the same memory? `exact`: the elements, else only the ranges they are in.
fn shares(vm: &mut Vm, a: &[Val], exact: bool) -> R<Val> {
    let [x, y, ..] = a else { return vm.type_err("shares_memory() takes 2 arguments") };
    let (Some(x), Some(y)) = (as_nd(x), as_nd(y)) else { return Ok(Val::bool(false)) };
    if !x.shared(y) || x.size() == 0 || y.size() == 0 { return Ok(Val::bool(false)) }
    let ends = |n: &Nd| {
        let (mut lo, mut hi) = (n.offset as isize, n.offset as isize);
        for (d, s) in n.shape.iter().zip(&n.strides) { let w = (*d as isize - 1) * s; if w < 0 { lo += w } else { hi += w } }
        (lo, hi)
    };
    let ((a0, a1), (b0, b1)) = (ends(x), ends(y));
    if a1 < b0 || b1 < a0 { return Ok(Val::bool(false)) }
    if !exact { return Ok(Val::bool(true)) }
    let (x, y) = (x.clone(), y.clone());
    vm.tick((x.size() + y.size()) as u64 / 8)?;
    vm.room(x.size().saturating_mul(16))?;
    let used: crate::val::FastSet<u64> = x.offsets().map(|o| o as u64).collect();
    let both = y.offsets().any(|o| used.contains(&(o as u64)));
    Ok(Val::bool(both))
}
/// `writeable` of an array: 1 makes it read-only, 0 lets writes through again.
fn set_lock(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, on] = a else { return vm.type_err("set_lock() takes 2 arguments") };
    let on = vm.truth(on)?;
    let Some(x) = as_nd(x) else { return vm.type_err("not an array") };
    match (on, x.lock.get()) {
        (true, 0) => x.lock.set(1),
        (false, 1) => x.lock.set(0),
        (false, 2 | 3) => return vm.value_err("cannot set WRITEABLE flag to True of this array"),
        _ => {}
    }
    Ok(Val::None)
}
/// A numpy scalar (or array, for sequences) of the dtype with code `a[1]`.
fn convert(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, code] = a else { return vm.type_err("convert() takes 2 arguments") };
    let code = vm.index(code)?;
    let Some(dt) = Dt::from_code(code) else { return vm.value_err("bad dtype code") };
    if matches!(x, Val::List(_) | Val::Tuple(_) | Val::Range(_)) || as_nd(x).is_some_and(|x| x.ndim() > 0) {
        let dt = if matches!(dt, Dt::Str(_)) { Dt::Str(0) } else { dt };
        return Ok(from_val(vm, x, Some(dt))?.val());
    }
    if matches!(dt, Dt::Str(_)) { let t = vm.str(x)?; return mk_scalar(vm, dt, Val::Str(t)) }
    let x = match np_scalar(vm, x) { Some((_, v)) => v, None => match as_nd(x) { Some(n) => n.py_at(n.offset), None => x.clone() } };
    if dt == Dt::Bool { let b = vm.truth(&x)?; return mk_scalar(vm, dt, Val::bool(b)) }
    let d = fill(vm, dt, std::slice::from_ref(&x))?;
    mk_scalar(vm, dt, data_val(&d, 0))
}
fn scalar_str(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let Some(v) = a.first() else { return vm.type_err("str() takes an argument") };
    let Some((d, x)) = np_scalar(vm, v) else { return Ok(Val::Str(vm.str(v)?)) };
    Ok(Val::string(print::scalar_str(vm, d, &x)?))
}
fn scalar_repr(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let Some(v) = a.first() else { return vm.type_err("repr() takes an argument") };
    let Some((d, x)) = np_scalar(vm, v) else { return Ok(Val::string(vm.repr(v)?)) };
    Ok(Val::string(print::scalar_repr(vm, d, &x)?))
}
fn array_text(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, is_str] = a else { return vm.type_err("array_text() takes 2 arguments") };
    let x = from_val(vm, x, None)?;
    let is_str = vm.truth(is_str)?;
    Ok(Val::string(print::array_text(vm, &x, is_str)?))
}
fn array_format(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, sep, prefix, suffix] = a else { return vm.type_err("array_format() takes 4 arguments") };
    let x = from_val(vm, x, None)?;
    let sep = vm.str(sep)?.s.to_string();
    let prefix = shape::dim(vm, prefix)?;
    let suffix = shape::dim(vm, suffix)?;
    Ok(Val::string(print::array_format(vm, &x, &sep, prefix, suffix)?))
}
fn dtype(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let Some(v) = a.first() else { return vm.type_err("dtype() takes an argument") };
    Ok(dtype_val(to_dtype(vm, v)?))
}
fn promote_types(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, y] = a else { return vm.type_err("promote_types() takes 2 arguments") };
    let x = to_dtype(vm, x)?;
    let y = to_dtype(vm, y)?;
    Ok(dtype_val(promote(x, y)))
}
fn can_cast_(vm: &mut Vm, a: &[Val], k: Kw) -> R<Val> {
    let p = bind(vm, "can_cast", a, k, &["from_", "to", "casting"], 2)?;
    let (x, y) = (req(&p[0]), req(&p[1]));
    let x = match as_nd(&x) { Some(n) => n.dt, None => to_dtype(vm, &x)? };
    let y = to_dtype(vm, &y)?;
    let rule = match &p[2] { Some(v) => vm.want_str(v, "casting")?.s.to_string(), None => "safe".into() };
    Ok(Val::bool(match rule.as_str() {
        "no" | "equiv" => x == y,
        "safe" => x == y || y == Dt::Obj || x != Dt::Obj && promote(x, y) == y,
        "same_kind" => ufunc::can_cast(x, y),
        "unsafe" => true,
        _ => return vm.value_err(format!("casting must be one of 'no', 'equiv', 'safe', 'same_kind', or 'unsafe' (got '{rule}')")),
    }))
}
fn matmul(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, y] = a else { return vm.type_err("matmul() takes 2 arguments") };
    linalg::matmul_vals(vm, x, y)
}
fn dot(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "dot", a, kw, &["a", "b", "out"], 2)?;
    let x = arr(vm, &p[0])?;
    let y = arr(vm, &p[1])?;
    let r = linalg::dot(vm, &x, &y)?;
    deliver(vm, "dot", r, &p[2])
}
fn solve(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, y] = a else { return vm.type_err("solve() takes 2 arguments") };
    let x = from_val(vm, x, None)?;
    let y = from_val(vm, y, None)?;
    Ok(linalg::solve(vm, &x, &y)?.val())
}
fn one_matrix(vm: &mut Vm, a: &[Val]) -> R<Nd> { let Some(x) = a.first() else { return vm.type_err("missing matrix argument") }; from_val(vm, x, None) }
fn inv(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> { let x = one_matrix(vm, a)?; Ok(linalg::inv(vm, &x)?.val()) }
fn slogdet(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let x = one_matrix(vm, a)?;
    let (s, l) = linalg::slogdet(vm, &x)?;
    Ok(Val::tuple(vec![s.ret(vm)?, l.ret(vm)?]))
}
fn det(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let x = one_matrix(vm, a)?;
    let (s, l) = linalg::slogdet(vm, &x)?;
    let v: Vec<f64> = s.f(vm)?.into_iter().zip(l.f(vm)?).map(|(s, l)| s * l.exp()).collect();
    let r = Nd::new(Dt::F64, s.shape.clone(), Data::F64(v));
    let r = if s.dt == Dt::F32 { cast(vm, &r, Dt::F32)? } else { r };
    r.ret(vm)
}
fn cholesky(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "cholesky", a, kw, &["a", "upper"], 1)?;
    let x = arr(vm, &p[0])?;
    let upper = flag(vm, &p[1], false)?;
    // the upper factor of a symmetric matrix is the transposed lower factor of its mirror
    let swap = |x: &Nd| if x.ndim() >= 2 { shape::swapaxes(x, x.ndim() - 2, x.ndim() - 1) } else { x.clone() };
    let y = if upper { swap(&x) } else { x };
    let r = linalg::cholesky(vm, &y)?;
    Ok(if upper { swap(&r).copy(vm)? } else { r }.val())
}
fn qr(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "qr", a, kw, &["a", "mode"], 1)?;
    let x = arr(vm, &p[0])?;
    let mode = text(vm, &p[1], "reduced")?;
    if !matches!(mode.as_str(), "reduced" | "complete" | "r") { let t = crate::ops::repr_str(&mode); return vm.value_err(format!("Unrecognized mode {t}")) }
    let (q, r) = linalg::qr(vm, &x, mode == "complete")?;
    Ok(if mode == "r" { r.val() } else { tup(vec![q, r]) })
}
fn eig(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> { let x = one_matrix(vm, a)?; let (w, v) = linalg::eig(vm, &x)?; Ok(tup(vec![w, v])) }
fn eigh(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "eigh", a, kw, &["a", "UPLO"], 1)?;
    let x = arr(vm, &p[0])?;
    let upper = text(vm, &p[1], "L")?.eq_ignore_ascii_case("U");
    let (w, v) = linalg::eigh(vm, &x, upper)?;
    Ok(tup(vec![w, v]))
}
fn svd(vm: &mut Vm, a: &[Val], kw: Kw) -> R<Val> {
    let p = bind(vm, "svd", a, kw, &["a", "full_matrices", "compute_uv", "hermitian"], 1)?;
    let x = arr(vm, &p[0])?;
    let full = flag(vm, &p[1], true)?;
    let uv = flag(vm, &p[2], true)?;
    let (u, s, vt) = linalg::svd(vm, &x, full && uv)?;
    Ok(if uv { tup(vec![u, s, vt]) } else { s.val() })
}
fn fft(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [x, inverse] = a else { return vm.type_err("fft() takes 2 arguments") };
    let x = from_val(vm, x, None)?;
    let inverse = vm.truth(inverse)?;
    let Some(&n) = x.shape.last() else { return vm.value_err("Invalid number of FFT data points (0) specified.") };
    budget(vm, Dt::C128, x.size())?;
    let rows = x.c(vm)?;
    let r = linalg::fft(vm, &rows, n, inverse)?;
    Ok(Nd::new(Dt::C128, x.shape.clone(), Data::C128(r)).val())
}
fn mt_seed(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let Some(v) = a.first() else { return vm.type_err("mt_seed() takes an argument") };
    let bad = "Seed must be between 0 and 2**32 - 1";
    let words = if matches!(v, Val::List(_) | Val::Tuple(_)) || as_nd(v).is_some_and(|x| x.ndim() > 0) {
        let x = from_val(vm, v, None)?;
        let v = x.i(vm)?;
        if v.iter().any(|x| !(0..=0xffffffff).contains(x)) { return vm.value_err(bad) }
        vm.tick(v.len() as u64 + 1)?;
        rand::mt_seed_array(&v.iter().map(|x| *x as u32).collect::<Vec<_>>())
    } else {
        if let Val::Float(_) = v { return vm.type_err("Cannot cast scalar from dtype('float64') to dtype('int64') according to the rule 'safe'") }
        if let Val::Big(_) = v { return vm.value_err(bad) }
        let n = vm.index(v)?;
        if !(0..=0xffffffff).contains(&n) { return vm.value_err(bad) }
        rand::mt_seed(n as u32)
    };
    Ok(Nd::new(Dt::U64, vec![words.len()], Data::U64(words)).val())
}
fn pcg_seed(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let Some(v) = a.first() else { return vm.type_err("pcg_seed() takes an argument") };
    let words = from_val(vm, v, Some(Dt::U64))?.u(vm)?;
    vm.tick(words.len() as u64 + 1)?;
    let w = rand::pcg_seed(&words.iter().map(|x| *x as u32).collect::<Vec<_>>());
    Ok(Nd::new(Dt::U64, vec![w.len()], Data::U64(w)).val())
}
fn draw(vm: &mut Vm, a: &[Val], _: Kw) -> R<Val> {
    let [state, kind, n, x, y] = a else { return vm.type_err("draw() takes 5 arguments") };
    let Some(state) = as_nd(state) else { return vm.type_err("bad generator state") };
    let state = state.clone();
    let kind = vm.str(kind)?.s.to_string();
    let n = shape::dim(vm, n)?;
    Ok(rand::draw(vm, &state, &kind, n, x, y)?.val())
}

macro_rules! reds { ($($n:literal $r:ident),*) => { &[$(("_np", $n, |vm: &mut Vm, a: &[Val], k: Kw| reduction(vm, a, k, Red::$r, $n))),*] } }
macro_rules! shapes { ($($n:literal),*) => { &[$(("_np", $n, |vm: &mut Vm, a: &[Val], k: Kw| shape_op(vm, a, k, $n))),*] } }
type F = fn(&mut Vm, &[Val], Kw) -> R<Val>;
const REDS: &[(&str, &str, F)] = reds!("sum" Sum, "prod" Prod, "mean" Mean, "var" Var, "std" Std, "min" Min, "max" Max, "argmin" ArgMin, "argmax" ArgMax, "any" Any, "all" All, "ptp" Ptp, "count_nonzero" CountNonzero, "median" Median);
const SHAPES: &[(&str, &str, F)] = shapes!("swapaxes", "moveaxis", "squeeze", "expand_dims", "broadcast_to", "repeat", "tile", "roll", "flip", "diagonal", "diag", "tril", "triu", "nonzero");
const REST: &[(&str, &str, F)] = &[
    ("_np", "ufunc", ufunc_call), ("_np", "array", array), ("_np", "asarray", asarray),
    ("_np", "zeros", |vm, a, k| filled(vm, a, k, "zeros", 0)), ("_np", "empty", |vm, a, k| filled(vm, a, k, "empty", 0)), ("_np", "ones", |vm, a, k| filled(vm, a, k, "ones", 1)),
    ("_np", "full", full), ("_np", "arange", arange), ("_np", "eye", eye), ("_np", "reshape", reshape), ("_np", "_mreshape", mreshape),
    ("_np", "ravel", |vm, a, k| ravel(vm, a, k, false)), ("_np", "flatten", |vm, a, k| ravel(vm, a, k, true)),
    ("_np", "transpose", transpose), ("_np", "_mtranspose", mtranspose), ("_np", "concatenate", concatenate), ("_np", "where", where_), ("_np", "round", round),
    ("_np", "cumsum", |vm, a, k| cumulative(vm, a, k, false, "cumsum")), ("_np", "cumprod", |vm, a, k| cumulative(vm, a, k, true, "cumprod")),
    ("_np", "quantile", quantile), ("_np", "sort", sort), ("_np", "_msort", msort), ("_np", "argsort", argsort), ("_np", "searchsorted", searchsorted), ("_np", "unique_raw", unique_raw), ("_np", "bincount", bincount),
    ("_np", "lock", |vm, a, _| { let x = arr(vm, &a.first().cloned())?; Ok(x.locked(2).val()) }),    ("_np", "tobytes", tobytes), ("_np", "frombuffer", frombuffer),
    ("_np", "astype", astype), ("_np", "copy", copy), ("_np", "tolist", tolist), ("_np", "item", item), ("_np", "fill", fill_), ("_np", "assign", assign), ("_np", "shares_memory", |vm, a, _| shares(vm, a, true)), ("_np", "may_share_memory", |vm, a, _| shares(vm, a, false)), ("_np", "set_lock", set_lock),
    ("_np", "convert", convert), ("_np", "scalar_str", scalar_str), ("_np", "scalar_repr", scalar_repr), ("_np", "array_text", array_text), ("_np", "array_format", array_format),
    ("_np", "dtype", dtype), ("_np", "promote_types", promote_types), ("_np", "can_cast", can_cast_),
    ("_np", "matmul", matmul), ("_np", "dot", dot), ("_np", "solve", solve), ("_np", "inv", inv), ("_np", "slogdet", slogdet), ("_np", "det", det), ("_np", "cholesky", cholesky), ("_np", "qr", qr), ("_np", "eig", eig), ("_np", "eigh", eigh), ("_np", "svd", svd), ("_np", "fft", fft),
    ("_np", "mt_seed", mt_seed), ("_np", "pcg_seed", pcg_seed), ("_np", "draw", draw),
];
const LEN: usize = REDS.len() + SHAPES.len() + REST.len();
const ALL: [(&str, &str, F); LEN] = {
    let mut out: [(&str, &str, F); LEN] = [REST[0]; LEN];
    let mut i = 0;
    while i < REDS.len() { out[i] = REDS[i]; i += 1 }
    let mut j = 0;
    while j < SHAPES.len() { out[i] = SHAPES[j]; i += 1; j += 1 }
    let mut j = 0;
    while j < REST.len() { out[i] = REST[j]; i += 1; j += 1 }
    out
};
pub const FUNCS: &[(&str, &str, F)] = &ALL;

fn bound(o: &Val, f: Val) -> Val { Val::Bound(Rc::new(BoundObj { f, me: o.clone() })) }
fn ints(v: &[usize]) -> Val { Val::tuple(v.iter().map(|&x| Val::Int(x as i64)).collect()) }

fn dtype_attr(vm: &mut Vm, d: Dt, n: &str) -> R<Option<Val>> {
    Ok(Some(match n {
        "name" => Val::string(match d { Dt::Str(w) => format!("str{}", w.saturating_mul(32)), d => d.name() }),
        "kind" => Val::str(match d.kind() { Kind::B => "b", Kind::I => "i", Kind::U => "u", Kind::F => "f", Kind::C => "c", Kind::S => "U", Kind::O => "O" }),
        "itemsize" => Val::Int(d.size() as i64),
        "char" => Val::str(match d { Dt::Bool => "?", Dt::I8 => "b", Dt::I16 => "h", Dt::I32 => "i", Dt::I64 => "l", Dt::U8 => "B", Dt::U16 => "H", Dt::U32 => "I", Dt::U64 => "L", Dt::F32 => "f", Dt::F64 => "d", Dt::C128 => "D", Dt::Str(_) => "U", Dt::Obj => "O" }),
        "str" => Val::string(match d { Dt::Str(w) => format!("<U{w}"), Dt::Obj => "|O".into(), d => format!("{}{}{}", if d.size() == 1 { "|" } else { "<" }, match d.kind() { Kind::B => "b", Kind::I => "i", Kind::U => "u", Kind::F => "f", _ => "c" }, d.size()) }),
        "byteorder" => Val::str(if d.size() == 1 || d == Dt::Obj { "|" } else { "=" }),
        "type" => { let t = np_global(vm, "_sct")?; match &t { Val::Tuple(t) => t.v.get(d.code()).cloned().unwrap_or(Val::None), _ => Val::None } }
        "num" => Val::Int(d.code() as i64),
        _ => return Ok(None),
    }))
}
pub fn getattr(vm: &mut Vm, o: &Val, n: Sym) -> R<Option<Val>> {
    let name = vm.nm(n).to_string();
    let a = match o {
        Val::Other(x) => match &x.o { Other::Dtype(d) => return dtype_attr(vm, *d, &name), Other::Nd(a) => a.clone(), _ => return Ok(None) },
        _ => return Ok(None),
    };
    let method = match name.as_str() {
        "shape" => return Ok(Some(ints(&a.shape))),
        "ndim" => return Ok(Some(Val::Int(a.ndim() as i64))),
        "size" => return Ok(Some(Val::Int(a.size() as i64))),
        "dtype" => return Ok(Some(dtype_val(a.dt))),
        "itemsize" => return Ok(Some(Val::Int(a.dt.size() as i64))),
        "_lock" => return Ok(Some(Val::Int(a.lock.get() as i64))),
        "nbytes" => return Ok(Some(Val::Int(a.size().saturating_mul(a.dt.size()) as i64))),
        "strides" => return Ok(Some(Val::tuple(a.strides.iter().map(|&x| Val::Int((x as i64).saturating_mul(a.dt.size() as i64))).collect()))),
        "T" => return Ok(Some(shape::transpose(vm, &a, None)?.val())),
        "mT" => { if a.ndim() < 2 { return vm.value_err("matrix transpose with ndim < 2 is undefined") } return Ok(Some(shape::swapaxes(&a, a.ndim() - 2, a.ndim() - 1).val())) }
        "flags" => { let f = np_global(vm, "flagsobj")?; return vm.call(&f, std::slice::from_ref(o), NO_KW).map(Some) }
        "flat" => { let r = shape::ravel(vm, &a)?; let l = if r.shared(&a) { 0 } else { 2 }; return Ok(Some(r.locked(l).val())) }
        "base" => return Ok(Some(if a.view { a.view_of(a.shape.clone(), a.strides.clone(), a.offset).val() } else { Val::None })),
        "real" | "imag" => {
            let imag = name == "imag";
            if a.dt != Dt::C128 {
                return Ok(Some(if imag { Nd::zeros(vm, a.dt, a.shape.clone())?.val() } else { a.view_of(a.shape.clone(), a.strides.clone(), a.offset).val() }));
            }
            budget(vm, Dt::F64, a.size())?;
            let v = a.c(vm)?.into_iter().map(|x| if imag { x.1 } else { x.0 }).collect();
            return Ok(Some(Nd::new(Dt::F64, a.shape.clone(), Data::F64(v)).locked(2).val()));
        }
        "reshape" => "_mreshape",
        "transpose" => "_mtranspose",
        "sort" => "_msort",
        "sum" | "prod" | "mean" | "var" | "std" | "min" | "max" | "argmin" | "argmax" | "any" | "all" | "cumsum" | "cumprod" | "ravel" | "flatten" | "swapaxes" | "squeeze" | "repeat" | "diagonal" | "nonzero" | "round" | "dot"
        | "argsort" | "searchsorted" | "astype" | "copy" | "tolist" | "item" | "fill" | "tobytes" => name.as_str(),
        "clip" | "trace" | "take" | "put" | "conj" | "conjugate" | "argpartition" | "compress" | "choose" | "view" | "setflags" => {
            let f = np_global(vm, &name)?;
            return Ok(Some(bound(o, f)));
        }
        "partition" | "resize" => { let f = np_global(vm, &format!("_m{name}"))?; return Ok(Some(bound(o, f))) }
        // only code that asks for a special method by name comes here: the operators do not
        n if n.starts_with("__") => {
            let t = np_global(vm, "_specials")?;
            let Val::Dict(t) = t else { return Ok(None) };
            let n = Val::str(n);
            return Ok(vm.dict_get(&t, &n)?.map(|f| bound(o, f)));
        }
        _ => return Ok(None),
    };
    Ok(crate::builtins::native_func("_np", method).map(|f| bound(o, f)))
}
