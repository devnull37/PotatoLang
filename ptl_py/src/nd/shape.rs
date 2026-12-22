//! Creation and reshaping: the structural half of the array functions.
use super::*;

pub fn dim(vm: &mut Vm, v: &Val) -> R<usize> {
    let n = vm.index(v)?;
    if n < 0 { return vm.value_err("negative dimensions are not allowed") }
    if n as u64 > MAX_SIZE as u64 { return vm.value_err("Maximum allowed dimension exceeded") }
    Ok(n as usize)
}
/// Integers from an int, a tuple or a list.
pub fn ints(vm: &mut Vm, v: &Val) -> R<Vec<i64>> {
    if let Val::Tuple(_) | Val::List(_) = v {
        let xs = vm.collect(v)?;
        if xs.len() > 4096 { return vm.value_err("sequence too large") }
        return xs.iter().map(|x| vm.index(x)).collect();
    }
    if let Some(a) = as_nd(v) { if a.ndim() == 1 { if a.size() > 4096 { return vm.value_err("sequence too large") } if !a.dt.is_int() && a.size() > 0 { return vm.type_err("expected a sequence of integers or a single integer") } return Ok(a.i(vm)?) } }
    Ok(vec![vm.index(v)?])
}
pub fn shape_arg(vm: &mut Vm, v: &Val) -> R<Vec<usize>> {
    let xs = ints(vm, v)?;
    if xs.iter().any(|x| *x < 0) { return vm.value_err("negative dimensions are not allowed") }
    if xs.iter().any(|x| *x as u64 > MAX_SIZE as u64) { return vm.value_err("Maximum allowed dimension exceeded") }
    let shape: Vec<usize> = xs.into_iter().map(|x| x as usize).collect();
    checked_size(vm, &shape)?;
    Ok(shape)
}
pub fn axis_index(vm: &mut Vm, ax: i64, ndim: usize) -> R<usize> {
    let n = ndim as i64;
    if ax >= n || ax < -n { return raise_np(vm, "AxisError", &format!("axis {ax} is out of bounds for array of dimension {ndim}")) }
    Ok(if ax < 0 { ax + n } else { ax } as usize)
}
pub fn axis_val(vm: &mut Vm, v: &Val, ndim: usize) -> R<usize> { let a = vm.index(v)?; axis_index(vm, a, ndim) }

/// `a.reshape(shape)`: a view when the data is contiguous.
pub fn reshape(vm: &mut Vm, a: &Nd, want: &[i64]) -> R<Nd> {
    let size = a.size();
    let mut unknown = None;
    let mut known = 1usize;
    for (i, d) in want.iter().enumerate() {
        if *d < 0 {
            if unknown.is_some() { return vm.value_err("can only specify one unknown dimension") }
            unknown = Some(i);
        } else { known = known.saturating_mul(*d as usize) }
    }
    let mut shape: Vec<usize> = want.iter().map(|d| (*d).max(0) as usize).collect();
    let fail = match unknown { Some(_) => known == 0 || size % known != 0, None => known != size };
    if fail {
        // numpy leaves out the leading unknowns and names later ones "newaxis"
        let t: Vec<String> = want.iter().skip_while(|d| **d < 0).map(|d| if *d < 0 { "newaxis".into() } else { d.to_string() }).collect();
        let t = format!("({}{})", t.join(","), if want.len() == 1 { "," } else { "" });
        return vm.value_err(format!("cannot reshape array of size {size} into shape {t}"));
    }
    if let Some(i) = unknown { shape[i] = size / known }
    checked_size(vm, &shape)?;
    let base = if a.contiguous() { a.clone() } else { a.copy(vm)? };
    let strides = c_strides(&shape);
    let mut r = base.view_of(shape, strides, base.offset);
    r.view = true;
    Ok(r)
}
pub fn ravel(vm: &mut Vm, a: &Nd) -> R<Nd> { reshape(vm, a, &[a.size() as i64]) }
pub fn flatten(vm: &mut Vm, a: &Nd) -> R<Nd> {
    budget(vm, a.dt, a.size())?;
    Ok(Nd::new(a.dt, vec![a.size()], a.data(vm)?))
}
pub fn transpose(vm: &mut Vm, a: &Nd, perm: Option<Vec<i64>>) -> R<Nd> {
    let n = a.ndim();
    let perm: Vec<usize> = match perm {
        None => (0..n).rev().collect(),
        Some(p) => {
            if p.len() != n { return vm.value_err("axes don't match array") }
            let mut v = Vec::with_capacity(n);
            for x in p { let x = axis_index(vm, x, n)?; if v.contains(&x) { return vm.value_err("repeated axis in transpose") } v.push(x) }
            v
        }
    };
    Ok(a.view_of(perm.iter().map(|&i| a.shape[i]).collect(), perm.iter().map(|&i| a.strides[i]).collect(), a.offset))
}
pub fn swapaxes(a: &Nd, i: usize, j: usize) -> Nd {
    let (mut sh, mut st) = (a.shape.clone(), a.strides.clone());
    sh.swap(i, j);
    st.swap(i, j);
    a.view_of(sh, st, a.offset)
}
pub fn squeeze(vm: &mut Vm, a: &Nd, axis: Option<&Val>) -> R<Nd> {
    let drop: Vec<usize> = match axis {
        Some(v) if !v.is_none() => { let xs = ints(vm, v)?; let mut o = vec![]; for x in xs { let i = axis_index(vm, x, a.ndim())?; if a.shape[i] != 1 { return vm.value_err("cannot select an axis to squeeze out which has size not equal to one") } o.push(i) } o }
        _ => (0..a.ndim()).filter(|&i| a.shape[i] == 1).collect(),
    };
    let keep: Vec<usize> = (0..a.ndim()).filter(|i| !drop.contains(i)).collect();
    Ok(a.view_of(keep.iter().map(|&i| a.shape[i]).collect(), keep.iter().map(|&i| a.strides[i]).collect(), a.offset))
}
pub fn expand_dims(vm: &mut Vm, a: &Nd, axis: &Val) -> R<Nd> {
    let xs = ints(vm, axis)?;
    let n = a.ndim() + xs.len();
    if n > MAX_DIMS { return vm.value_err("too many dimensions") }
    let mut at = vec![];
    for x in xs { let i = axis_index(vm, x, n)?; if at.contains(&i) { return vm.value_err("repeated axis") } at.push(i) }
    let (mut sh, mut st, mut k) = (vec![], vec![], 0);
    for i in 0..n {
        if at.contains(&i) { sh.push(1); st.push(0) } else { sh.push(a.shape[k]); st.push(a.strides[k]); k += 1 }
    }
    Ok(a.view_of(sh, st, a.offset))
}
pub fn broadcast_to(vm: &mut Vm, a: &Nd, shape: &[usize]) -> R<Nd> {
    let ok = a.ndim() <= shape.len() && a.shape.iter().rev().zip(shape.iter().rev()).all(|(x, y)| *x == 1 || x == y);
    if !ok { return vm.value_err(format!("operands could not be broadcast together with remapped shapes [original->remapped]: {}  and requested shape {}", shape_text(&a.shape), shape_text(shape))) }
    Ok(ufunc::broadcast_view(a, shape))
}

/// The dtype several arrays join in (numbers and strings meet as strings).
pub fn joined(xs: &[Nd]) -> Dt {
    let mut d: Option<Dt> = None;
    for x in xs { d = Some(match d { None => x.dt, Some(p) => promote(p, x.dt) }) }
    d.unwrap_or(Dt::F64)
}
pub fn concat(vm: &mut Vm, xs: &[Nd], axis: Option<i64>, dt: Option<Dt>) -> R<Nd> {
    if xs.is_empty() { return vm.value_err("need at least one array to concatenate") }
    let dt = dt.unwrap_or_else(|| joined(xs));
    let flat: Vec<Nd>;
    let (xs, axis) = match axis {
        None => { let mut v = vec![]; for x in xs { v.push(ravel(vm, x)?) } flat = v; (&flat[..], 0) }
        Some(ax) => {
            if xs[0].ndim() == 0 { return vm.value_err("zero-dimensional arrays cannot be concatenated") }
            let k = axis_index(vm, ax, xs[0].ndim())?;
            (xs, k)
        }
    };
    let first = &xs[0];
    let mut total = 0usize;
    for (i, x) in xs.iter().enumerate() {
        if x.ndim() != first.ndim() { return vm.value_err(format!("all the input arrays must have same number of dimensions, but the array at index 0 has {} dimension(s) and the array at index {i} has {} dimension(s)", first.ndim(), x.ndim())) }
        for d in 0..first.ndim() {
            if d != axis && x.shape[d] != first.shape[d] { return vm.value_err(format!("all the input array dimensions except for the concatenation axis must match exactly, but along dimension {d}, the array at index 0 has size {} and the array at index {i} has size {}", first.shape[d], x.shape[d])) }
        }
        total = total.saturating_add(x.shape[axis]);
    }
    let mut shape = first.shape.clone();
    shape[axis] = total;
    let n = checked_size(vm, &shape)?;
    budget(vm, dt, n)?;
    let outer: usize = shape[..axis].iter().product();
    let mut parts = Vec::with_capacity(xs.len());
    for x in xs {
        let c = if x.dt == dt { x.data(vm)? } else { cast(vm, x, dt)?.data(vm)? };
        parts.push((c, x.shape[axis..].iter().product::<usize>()));
    }
    let mut out = Data::zeros(dt, 0);
    if outer == 1 { for p in &parts { out.append(&p.0) } }
    else {
        vm.tick(outer as u64)?;
        for i in 0..outer { for (c, block) in &parts { let part = c.gather(i * block..(i + 1) * block); out.append(&part) } }
    }
    Ok(Nd::new(dt, shape, out))
}
pub fn repeat(vm: &mut Vm, a: &Nd, reps: &Val, axis: Option<i64>) -> R<Nd> {
    let (a, axis) = match axis { None => (ravel(vm, a)?, 0), Some(x) => { let k = axis_index(vm, x, a.ndim())?; (a.clone(), k) } };
    let r = ints(vm, reps)?;
    let n = a.shape.get(axis).copied().unwrap_or(1);
    if r.iter().any(|x| *x < 0) { return vm.value_err("negative dimensions are not allowed") }
    let reps: Vec<usize> = if r.len() == 1 { let x = r[0].min(MAX_SIZE as i64) as usize; budget(vm, Dt::I64, n)?; vec![x; n] } else {
        if r.len() != n { return vm.value_err(format!("operands could not be broadcast together with shape ({n},) ({},)", r.len())) }
        r.iter().map(|x| (*x).min(MAX_SIZE as i64) as usize).collect()
    };
    let total = reps.iter().fold(0usize, |s, x| s.saturating_add(*x));
    let mut shape = a.shape.clone();
    shape[axis] = total;
    let size = checked_size(vm, &shape)?;
    budget(vm, a.dt, size)?;
    budget(vm, Dt::I64, size)?;
    let outer: usize = a.shape[..axis].iter().product();
    let inner: usize = a.shape[axis + 1..].iter().product();
    let mut ix = Vec::with_capacity(size);
    if size > 0 {
        for o in 0..outer { for (i, r) in reps.iter().enumerate() { let base = (o * n + i) * inner; for _ in 0..*r { ix.extend(base..base + inner) } } }
    }
    let d = a.data(vm)?;
    Ok(Nd::new(a.dt, shape, d.gather(ix.into_iter())))
}
pub fn tile(vm: &mut Vm, a: &Nd, reps: &Val) -> R<Nd> {
    let mut r = shape_arg(vm, reps)?;
    let n = a.ndim().max(r.len());
    let mut sh = vec![1; n - a.ndim()];
    sh.extend(&a.shape);
    while r.len() < n { r.insert(0, 1) }
    let out: Vec<usize> = sh.iter().zip(&r).map(|(a, b)| a.saturating_mul(*b)).collect();
    let size = checked_size(vm, &out)?;
    budget(vm, a.dt, size)?;
    budget(vm, Dt::I64, size)?;
    let strides = c_strides(&sh);
    let mut ix = Vec::with_capacity(size);
    let mut idx = vec![0usize; n];
    for _ in 0..size {
        ix.push((0..n).map(|d| (idx[d] % sh[d].max(1)) * strides[d] as usize).sum::<usize>());
        for d in (0..n).rev() { idx[d] += 1; if idx[d] < out[d] { break } idx[d] = 0 }
    }
    let d = a.data(vm)?;
    Ok(Nd::new(a.dt, out, d.gather(ix.into_iter())))
}
pub fn roll(vm: &mut Vm, a: &Nd, shift: &Val, axis: Option<&Val>) -> R<Nd> {
    let shifts = ints(vm, shift)?;
    let n = a.size();
    budget(vm, a.dt, n)?;
    budget(vm, Dt::I64, n)?;
    let (shape, amounts): (Vec<usize>, Vec<i64>) = match axis {
        Some(v) if !v.is_none() => {
            let axes = ints(vm, v)?;
            let mut am = vec![0i64; a.ndim()];
            let k = axes.len().max(shifts.len());
            if (axes.len() != k && axes.len() != 1) || (shifts.len() != k && shifts.len() != 1) { return vm.value_err("'shift' and 'axis' should be scalars or 1D sequences of the same size") }
            for i in 0..k { let ax = axis_index(vm, axes[i % axes.len()], a.ndim())?; am[ax] = am[ax].wrapping_add(shifts[i % shifts.len()]) }
            (a.shape.clone(), am)
        }
        _ => (vec![n], vec![shifts.iter().fold(0i64, |s, x| s.wrapping_add(*x))]),
    };
    let strides = c_strides(&shape);
    let mut ix = Vec::with_capacity(n);
    let nd = shape.len();
    let mut idx = vec![0usize; nd];
    for _ in 0..n {
        ix.push((0..nd).map(|d| ((idx[d] as i64 - amounts[d].rem_euclid(shape[d].max(1) as i64)).rem_euclid(shape[d].max(1) as i64)) as usize * strides[d] as usize).sum::<usize>());
        for d in (0..nd).rev() { idx[d] += 1; if idx[d] < shape[d] { break } idx[d] = 0 }
    }
    let d = a.data(vm)?;
    Ok(Nd::new(a.dt, a.shape.clone(), d.gather(ix.into_iter())))
}
pub fn flip(vm: &mut Vm, a: &Nd, axis: Option<&Val>) -> R<Nd> {
    let axes: Vec<usize> = match axis {
        Some(v) if !v.is_none() => { let xs = ints(vm, v)?; let mut o = vec![]; for x in xs { o.push(axis_index(vm, x, a.ndim())?) } o }
        _ => (0..a.ndim()).collect(),
    };
    let mut st = a.strides.clone();
    let mut off = a.offset as isize;
    for i in axes { if a.shape[i] > 0 { off += st[i] * (a.shape[i] as isize - 1) } st[i] = -st[i] }
    if a.size() == 0 { off = a.offset as isize }
    Ok(a.view_of(a.shape.clone(), st, off.max(0) as usize))
}
/// The `k`-th diagonal over two axes, as a view.
pub fn diagonal(vm: &mut Vm, a: &Nd, k: i64, ax1: i64, ax2: i64) -> R<Nd> {
    if a.ndim() < 2 { return vm.value_err("diag requires an array of at least two dimensions") }
    let (i, j) = (axis_index(vm, ax1, a.ndim())?, axis_index(vm, ax2, a.ndim())?);
    if i == j { return vm.value_err("axis1 and axis2 cannot be the same") }
    let (r, c) = (a.shape[i] as i64, a.shape[j] as i64);
    let k = k.clamp(-(MAX_SIZE as i64), MAX_SIZE as i64);
    let (len, off) = if k >= 0 { ((c - k).min(r).max(0), a.offset as isize + a.strides[j] * k as isize) } else { ((r + k).min(c).max(0), a.offset as isize - a.strides[i] * k as isize) };
    let (mut sh, mut st) = (vec![], vec![]);
    for d in 0..a.ndim() { if d != i && d != j { sh.push(a.shape[d]); st.push(a.strides[d]) } }
    sh.push(len as usize);
    st.push(a.strides[i] + a.strides[j]);
    Ok(a.view_of(sh, st, if len == 0 { a.offset } else { off.max(0) as usize }))
}
pub fn diag(vm: &mut Vm, a: &Nd, k: i64) -> R<Nd> {
    if a.ndim() == 2 { let d = diagonal(vm, a, k, 0, 1)?; return Ok(d) }
    if a.ndim() != 1 { return vm.value_err("Input must be 1- or 2-d.") }
    let n = a.shape[0];
    let m = n.saturating_add(k.unsigned_abs().min(MAX_SIZE as u64) as usize);
    let r = Nd::zeros(vm, a.dt, vec![m, m])?;
    let d = a.data(vm)?;
    let (r0, c0) = if k >= 0 { (0, k as usize) } else { ((-k) as usize, 0) };
    r.buf.borrow_mut().scatter((0..n).map(|i| (r0 + i) * m + c0 + i), &d);
    Ok(r)
}
/// `np.tril` / `np.triu` over the last two axes.
pub fn triangle(vm: &mut Vm, a: &Nd, k: i64, upper: bool) -> R<Nd> {
    let a = if a.ndim() == 1 { let n = a.shape[0]; broadcast_to(vm, a, &[n, n])? } else { a.clone() };
    if a.ndim() < 2 { return vm.value_err("input must have at least two dimensions") }
    let r = a.copy(vm)?;
    let (rows, cols) = (r.shape[r.ndim() - 2], r.shape[r.ndim() - 1]);
    if r.size() == 0 { return Ok(r) }
    let zero = Data::zeros(r.dt, 1);
    let zero = if r.dt == Dt::Obj { Data::Obj(vec![Val::Int(0)]) } else { zero };
    let n = r.size();
    let ix = (0..n).filter(|p| {
        let (i, j) = ((p / cols) % rows, p % cols);
        let d = j as i64 - i as i64;
        if upper { d < k } else { d > k }
    });
    r.buf.borrow_mut().scatter(ix, &zero);
    Ok(r)
}
pub fn eye(vm: &mut Vm, n: usize, m: usize, k: i64, dt: Dt) -> R<Nd> {
    let r = Nd::zeros(vm, dt, vec![n, m])?;
    let one = if dt == Dt::Obj { Data::Obj(vec![Val::Int(1)]) } else { fill(vm, dt, &[Val::Int(1)])? };
    let ix = (0..n).filter_map(|i| { let j = i as i64 + k.clamp(-(MAX_SIZE as i64), MAX_SIZE as i64); (j >= 0 && (j as usize) < m).then(|| i * m + j as usize) });
    r.buf.borrow_mut().scatter(ix, &one);
    Ok(r)
}
pub fn full(vm: &mut Vm, shape: Vec<usize>, v: &Val, dt: Option<Dt>) -> R<Nd> {
    let x = from_val(vm, v, dt)?;
    let dt = dt.map(|d| if d == Dt::Str(0) { x.dt } else { d }).unwrap_or(x.dt);
    let n = checked_size(vm, &shape)?;
    budget(vm, dt, n)?;
    let r = Nd::new(dt, shape, Data::zeros(dt, n));
    index::assign_all(vm, &r, &x)?;
    Ok(r)
}
/// `np.arange`.
pub fn arange(vm: &mut Vm, start: &Val, stop: &Val, step: &Val, dt: Option<Dt>) -> R<Nd> {
    let kind = |vm: &mut Vm, v: &Val| -> Dt { if let Some((d, _)) = np_scalar(vm, v) { d } else if let Some(a) = as_nd(v) { a.dt } else if matches!(v.num(), Some(Num::F(_))) { Dt::F64 } else { Dt::I64 } };
    let (a, b, c) = (kind(vm, start), kind(vm, stop), kind(vm, step));
    let auto = promote(promote(a, b), c);
    let auto = if auto == Dt::Bool { Dt::I64 } else { auto };
    let dt = dt.unwrap_or(auto);
    let (x, y, z) = (vm.to_f64(start)?, vm.to_f64(stop)?, vm.to_f64(step)?);
    if z == 0.0 { return vm.err(s::ZeroDivisionError, "float division by zero") }
    let len = ((y - x) / z).ceil();
    if len.is_nan() { return vm.value_err("arange: cannot compute length") }
    let len = if len < 0.0 { 0.0 } else { len };
    if len > MAX_SIZE as f64 { return vm.value_err("Maximum allowed size exceeded") }
    let n = len as usize;
    budget(vm, dt, n)?;
    vm.room(n.saturating_mul(8))?;
    let data = if auto.is_int() && dt.is_int() {
        let (x, z) = (vm.index(start).unwrap_or(x as i64), vm.index(step).unwrap_or(z as i64));
        Data::I64((0..n as i64).map(|i| x.wrapping_add(i.wrapping_mul(z))).collect())
    } else if dt.is_int() {
        // the first two values, made integers, give the step
        let (first, second) = (f2i(x), f2i(x + z));
        let d = second.wrapping_sub(first);
        Data::I64((0..n as i64).map(|i| first.wrapping_add(i.wrapping_mul(d))).collect())
    } else if dt == Dt::F32 {
        let (first, second) = (x as f32, (x + z) as f32);
        let d = second - first;
        Data::F32((0..n).map(|i| if i == 0 { first } else if i == 1 { second } else { first + i as f32 * d }).collect())
    } else {
        let d = (x + z) - x;
        Data::F64((0..n).map(|i| if i == 1 { x + z } else { x + i as f64 * d }).collect())
    };
    let base = match &data { Data::I64(_) => Dt::I64, Data::F32(_) => Dt::F32, _ => Dt::F64 };
    let r = Nd::new(base, vec![n], data);
    if base == dt { Ok(r) } else { cast(vm, &r, dt) }
}
/// Flat positions of the true elements.
pub fn true_positions(vm: &mut Vm, a: &Nd) -> R<Vec<usize>> { let b = a.b(vm)?; vm.room(b.iter().filter(|x| **x).count().saturating_mul(8))?; Ok(b.into_iter().enumerate().filter(|x| x.1).map(|x| x.0).collect()) }
pub fn nonzero(vm: &mut Vm, a: &Nd) -> R<Vec<Nd>> {
    budget(vm, Dt::I64, a.size().saturating_mul(a.ndim().max(1)))?;
    let pos = true_positions(vm, a)?;
    let n = a.ndim().max(1);
    let shape = if a.ndim() == 0 { vec![1] } else { a.shape.clone() };
    let strides = c_strides(&shape);
    Ok((0..n).map(|d| Nd::new(Dt::I64, vec![pos.len()], Data::I64(pos.iter().map(|p| ((p / (strides[d].max(1) as usize)) % shape[d].max(1)) as i64).collect()))).collect())
}
pub fn where3(vm: &mut Vm, c: &Val, x: &Val, y: &Val) -> R<Nd> {
    let c = from_val(vm, c, None)?;
    let weak = |v: &Val| matches!(v, Val::Int(_) | Val::Float(_) | Val::Bool(_));
    let (mut a, mut b) = (from_val(vm, x, None)?, from_val(vm, y, None)?);
    // Python numbers take the other side's type where they fit
    let fits = |v: &Val, d: Dt| match v { Val::Int(n) => d.is_int() && { let (lo, hi) = d.bounds(); (lo..=hi).contains(&(*n as i128)) } || matches!(d.kind(), Kind::F | Kind::C), Val::Float(_) => matches!(d.kind(), Kind::F | Kind::C), Val::Bool(_) => d.numeric(), _ => false };
    for (v, other, lone) in [(y, a.dt, !weak(x)), (x, b.dt, !weak(y))] {
        if let Val::Int(n) = v { if lone && other.is_int() { let (lo, hi) = other.bounds(); if !(lo..=hi).contains(&(*n as i128)) { return vm.err(s::OverflowError, format!("Python integer {n} out of bounds for {}", other.name())) } } }
    }
    if weak(y) && !weak(x) && fits(y, a.dt) { b = from_val(vm, y, Some(a.dt))? }
    if weak(x) && !weak(y) && fits(x, b.dt) { a = from_val(vm, x, Some(b.dt))? }
    let dt = promote(a.dt, b.dt);
    let shape = ufunc::broadcast_shapes(vm, &[&c.shape, &a.shape, &b.shape])?;
    let n = checked_size(vm, &shape)?;
    budget(vm, dt, n)?;
    let cond = ufunc::broadcast_view(&c, &shape).b(vm)?;
    let get = |vm: &mut Vm, a: &Nd| -> R<Data> { let v = ufunc::broadcast_view(a, &shape); if v.dt == dt { Ok(v.data(vm)?) } else { let v = v.copy(vm)?; Ok(cast(vm, &v, dt)?.data(vm)?) } };
    let (mut p, q) = (get(vm, &a)?, get(vm, &b)?);
    vm.room(n.saturating_mul(8))?;
    let ix: Vec<usize> = cond.iter().enumerate().filter(|x| !*x.1).map(|x| x.0).collect();
    let src = q.gather(ix.iter().copied());
    p.scatter(ix.into_iter(), &src);
    Ok(Nd::new(dt, shape, p))
}
