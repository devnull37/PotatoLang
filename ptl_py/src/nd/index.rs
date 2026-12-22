//! Indexing: basic indices give views, integer and boolean arrays gather and scatter.
use super::*;
use crate::ops::slice_span;

enum Item { New, Ellipsis, Int(i64), Slice(Val, Val, Val), Arr(Nd) }

fn bad<T>(vm: &mut Vm) -> R<T> { vm.err(s::IndexError, "only integers, slices (`:`), ellipsis (`...`), numpy.newaxis (`None`) and integer or boolean arrays are valid indices") }

fn item(vm: &mut Vm, v: &Val) -> R<Item> {
    Ok(match v {
        Val::Int(n) => Item::Int(*n),
        Val::None => Item::New,
        Val::Ellipsis => Item::Ellipsis,
        Val::Slice(x) => Item::Slice(x.a.clone(), x.b.clone(), x.c.clone()),
        Val::Bool(b) => Item::Arr(Nd::scalar(Dt::Bool, Data::Bool(vec![b.get()]))),
        Val::List(_) | Val::Range(_) => {
            let a = from_val(vm, v, None)?;
            if a.size() == 0 && a.dt == Dt::F64 { return Ok(Item::Arr(Nd::new(Dt::I64, a.shape.clone(), Data::I64(vec![])))) }
            if !(a.dt.is_int() || a.dt == Dt::Bool) { return bad(vm) }
            Item::Arr(a)
        }
        Val::Other(o) => match &o.o {
            Other::Nd(a) => {
                if !(a.dt.is_int() || a.dt == Dt::Bool) { return bad(vm) }
                if a.shape.is_empty() && a.dt.is_int() { Item::Int(a.i(vm)?.first().copied().unwrap_or(0)) } else { Item::Arr(a.clone()) }
            }
            _ => return bad(vm),
        },
        Val::Float(_) | Val::Str(_) => return bad(vm),
        _ => {
            if let Some((d, x)) = np_scalar(vm, v) {
                if d == Dt::Bool { return Ok(Item::Arr(Nd::scalar(Dt::Bool, one(d, &x)))) }
                if !d.is_int() { return bad(vm) }
            }
            if let Val::Big(_) = v { return vm.err(s::IndexError, "cannot fit 'int' into an index-sized integer") }
            if vm.has_method(v, s::__index__) || matches!(v, Val::Inst(_)) { Item::Int(vm.index(v)?) } else { return bad(vm) }
        }
    })
}

/// The result of an index: a view (with whether every axis was taken by an integer) or a list of buffer positions.
pub enum Picked { View(Nd, bool), At(Vec<usize>, Vec<usize>) }

fn slice_of(vm: &mut Vm, n: usize, a: &Val, b: &Val, c: &Val) -> R<(i64, i64, usize)> {
    let g = |vm: &mut Vm, v: &Val| -> R<Option<i64>> {
        if v.is_none() { return Ok(None) }
        match v { Val::Big(x) => Ok(Some(if x.is_negative() { i64::MIN } else { i64::MAX })), Val::Float(_) => vm.type_err("slice indices must be integers or None or have an __index__ method"), v => vm.index(v).map(Some) }
    };
    let (a, b, c) = (g(vm, a)?, g(vm, b)?, g(vm, c)?.unwrap_or(1));
    if c == 0 { return vm.value_err("slice step cannot be zero") }
    Ok(slice_span(n, a, b, c.max(-i64::MAX)))
}
fn check_int(vm: &mut Vm, k: i64, n: usize, axis: usize) -> R<usize> {
    let p = if k < 0 { k.saturating_add(n as i64) } else { k };
    if p < 0 || p >= n as i64 { return vm.err(s::IndexError, format!("index {k} is out of bounds for axis {axis} with size {n}")) }
    Ok(p as usize)
}

pub fn resolve(vm: &mut Vm, a: &Nd, index: &Val) -> R<Picked> {
    let items = match index {
        Val::Tuple(t) => { if t.len() > 128 { return vm.err(s::IndexError, "too many indices for array") } let mut v = Vec::with_capacity(t.len()); for x in t.iter() { v.push(item(vm, x)?) } v }
        v => vec![item(vm, v)?],
    };
    let used: usize = items.iter().map(|x| match x { Item::Int(_) | Item::Slice(..) => 1, Item::Arr(m) => if m.dt == Dt::Bool { m.ndim() } else { 1 }, _ => 0 }).sum();
    let nd = a.ndim();
    if used > nd { return vm.err(s::IndexError, format!("too many indices for array: array is {nd}-dimensional, but {used} were indexed")) }
    if items.iter().filter(|x| matches!(x, Item::Ellipsis)).count() > 1 { return vm.err(s::IndexError, "an index can only have a single ellipsis ('...')") }
    let has_ellipsis = items.iter().any(|x| matches!(x, Item::Ellipsis));
    let advanced = items.iter().any(|x| matches!(x, Item::Arr(_)));
    // one view dimension per entry; advanced entries remember their index arrays
    let mut off = a.offset as isize;
    let (mut shape, mut strides): (Vec<usize>, Vec<isize>) = (vec![], vec![]);
    // (position in the view, index values, index shape, axis length, stride)
    let mut adv: Vec<(Nd, usize, isize, usize)> = vec![];
    // where each advanced entry sits among the view dimensions
    let mut adv_at: Vec<usize> = vec![];
    let mut separated = false;
    let mut seen_adv = false;
    let mut gap = false;
    let mut axis = 0;
    let mut full = !items.is_empty();
    let count = items.len();
    let note = |seen: &mut bool, gap: &mut bool, sep: &mut bool| { if *seen && *gap { *sep = true } *seen = true; *gap = false };
    for it in items {
        match it {
            Item::New => { shape.push(1); strides.push(0); gap = true; full = false }
            Item::Ellipsis => {
                for _ in 0..nd - used { shape.push(a.shape[axis]); strides.push(a.strides[axis]); axis += 1 }
                gap = true;
                full = false;
            }
            Item::Int(k) => {
                let p = check_int(vm, k, a.shape[axis], axis)?;
                off += p as isize * a.strides[axis];
                axis += 1;
                if advanced { note(&mut seen_adv, &mut gap, &mut separated); adv_at.push(shape.len()) }
            }
            Item::Slice(x, y, z) => {
                let (start, step, n) = slice_of(vm, a.shape[axis], &x, &y, &z)?;
                if n > 0 { off += start as isize * a.strides[axis] }
                shape.push(n);
                strides.push(a.strides[axis].wrapping_mul(if n > 1 { step as isize } else { 1 }));
                axis += 1;
                gap = true;
                full = false;
            }
            Item::Arr(m) => {
                note(&mut seen_adv, &mut gap, &mut separated);
                adv_at.push(shape.len());
                if m.dt == Dt::Bool {
                    if m.ndim() == 0 {
                        let v = m.b(vm)?.first().copied().unwrap_or(false);
                        adv.push((Nd::new(Dt::I64, vec![v as usize], Data::I64(vec![0; v as usize])), 1, 0, usize::MAX));
                    }
                    for d in 0..m.ndim() {
                        if m.shape[d] != a.shape[axis + d] && m.shape[d] != 0 { return vm.err(s::IndexError, format!("boolean index did not match indexed array along axis {}; size of axis is {} but size of corresponding boolean axis is {}", axis + d, a.shape[axis + d], m.shape[d])) }
                    }
                    if m.ndim() > 0 {
                        let found = shape::nonzero(vm, &m)?;
                        for (d, v) in found.into_iter().enumerate() { adv.push((v, a.shape[axis + d], a.strides[axis + d], axis + d)) }
                        axis += m.ndim();
                    }
                } else {
                    adv.push((m, a.shape[axis], a.strides[axis], axis));
                    axis += 1;
                }
                full = false;
            }
        }
    }
    // unmentioned trailing axes
    let mut trailing = false;
    while axis < nd { shape.push(a.shape[axis]); strides.push(a.strides[axis]); axis += 1; trailing = true }
    let off = off.max(0) as usize;
    if !advanced {
        let element = full && !trailing && !has_ellipsis && shape.is_empty() && count > 0 || count == 0 && a.ndim() == 0;
        return Ok(Picked::View(a.view_of(shape, strides, off), element));
    }
    let shapes: Vec<&[usize]> = adv.iter().map(|x| &x.0.shape[..]).collect();
    let bshape = match ufunc::broadcast_shapes(vm, &shapes) {
        Ok(b) => b,
        Err(_) => { let t: String = adv.iter().map(|x| shape_text(&x.0.shape) + " ").collect(); return vm.err(s::IndexError, format!("shape mismatch: indexing arrays could not be broadcast together with shapes {t}")) }
    };
    let bn = checked_size(vm, &bshape)?;
    budget(vm, Dt::I64, bn.saturating_mul(2))?;
    let mut advoff = vec![0isize; bn];
    for (m, len, stride, ax) in &adv {
        if bn == 0 { break }
        let vals = ufunc::broadcast_view(m, &bshape).i(vm)?;
        for (o, k) in advoff.iter_mut().zip(vals) {
            let p = if *ax == usize::MAX { 0 } else { check_int(vm, k, *len, *ax)? };
            *o += p as isize * stride;
        }
    }
    let at = if separated { 0 } else { adv_at.first().copied().unwrap_or(0).min(shape.len()) };
    let mut out = shape[..at].to_vec();
    out.extend(&bshape);
    out.extend(&shape[at..]);
    let total = checked_size(vm, &out)?;
    budget(vm, Dt::I64, total)?;
    let mut ix = Vec::with_capacity(total);
    if total > 0 {
        let pre = Nd { buf: a.buf.clone(), shape: shape[..at].to_vec(), strides: strides[..at].to_vec(), offset: off, dt: a.dt, view: true, lock: a.lock.clone() };
        let post: Vec<usize> = shape[at..].to_vec();
        for p in pre.offsets() {
            for q in &advoff {
                let base = (p as isize + q).max(0) as usize;
                if post.is_empty() { ix.push(base) } else {
                    let v = Nd { buf: a.buf.clone(), shape: post.clone(), strides: strides[at..].to_vec(), offset: base, dt: a.dt, view: true, lock: a.lock.clone() };
                    ix.extend(v.offsets());
                }
            }
        }
    }
    Ok(Picked::At(out, ix))
}

pub fn getitem(vm: &mut Vm, a: &Nd, index: &Val) -> R<Val> {
    // one integer into a vector, the common case in loops
    if let Val::Int(k) = index {
        if a.ndim() == 1 {
            let p = check_int(vm, *k, a.shape[0], 0)?;
            return a.scalar_at(vm, (a.offset as isize + p as isize * a.strides[0]).max(0) as usize);
        }
    }
    if a.ndim() == 0 && matches!(index, Val::Int(_)) { return vm.err(s::IndexError, "too many indices for array: array is 0-dimensional, but 1 were indexed") }
    match resolve(vm, a, index)? {
        Picked::View(v, true) => v.scalar_at(vm, v.offset),
        Picked::View(v, false) => { vm.tick(1)?; Ok(v.val()) }
        Picked::At(shape, ix) => {
            budget(vm, a.dt, ix.len())?;
            let d = a.buf.borrow().gather(ix.into_iter());
            Ok(Nd::new(a.dt, shape, d).val())
        }
    }
}
/// The value to store, converted to the array's dtype.
fn incoming(vm: &mut Vm, a: &Nd, v: &Val) -> R<Nd> {
    if a.dt == Dt::Obj {
        if as_nd(v).is_none() && !matches!(v, Val::List(_) | Val::Tuple(_) | Val::Range(_)) { return Ok(Nd::scalar(Dt::Obj, Data::Obj(vec![v.clone()]))) }
        return from_val(vm, v, Some(Dt::Obj));
    }
    if let Some(x) = as_nd(v) { let x = x.clone(); return if x.dt == a.dt { Ok(x) } else { cast(vm, &x, a.dt) } }
    if let Some((d, x)) = np_scalar(vm, v) { let n = Nd::scalar(d, one(d, &x)); return if d == a.dt { Ok(n) } else { cast(vm, &n, a.dt) } }
    if !matches!(v, Val::List(_) | Val::Tuple(_) | Val::Range(_)) {
        let d = fill(vm, a.dt, std::slice::from_ref(v))?;
        return Ok(Nd::scalar(a.dt, d));
    }
    from_val(vm, v, Some(a.dt))
}
/// `target[...] = value` with broadcasting.
pub fn assign_all(vm: &mut Vm, target: &Nd, value: &Nd) -> R<()> {
    target.writable(vm)?;
    let data = fit(vm, value, &target.shape)?;
    let data = if value.dt == target.dt || target.dt == Dt::Obj { data } else { let n = data.len(); cast(vm, &Nd::new(value.dt, vec![n], data), target.dt)?.data(vm)? };
    target.buf.borrow_mut().scatter(target.offsets(), &data);
    Ok(())
}
pub fn fit(vm: &mut Vm, value: &Nd, shape: &[usize]) -> R<Data> {
    let mut v = value.clone();
    while v.ndim() > shape.len() && v.shape.first() == Some(&1) { v = v.view_of(v.shape[1..].to_vec(), v.strides[1..].to_vec(), v.offset) }
    let ok = v.ndim() <= shape.len() && v.shape.iter().rev().zip(shape.iter().rev()).all(|(x, y)| *x == 1 || x == y);
    if !ok { return vm.value_err(format!("could not broadcast input array from shape {} into shape {}", shape_text(&v.shape), shape_text(shape))) }
    let n = checked_size(vm, shape)?;
    budget(vm, value.dt, n)?;
    Ok(if v.size() == 1 { v.data(vm)? } else { ufunc::broadcast_view(&v, shape).data(vm)? })
}
pub fn setitem(vm: &mut Vm, a: &Nd, index: &Val, v: &Val) -> R<()> {
    a.writable(vm)?;
    if a.dt == Dt::Obj {
        if let Picked::View(t, true) = resolve(vm, a, index)? {
            t.buf.borrow_mut().scatter(std::iter::once(t.offset), &Data::Obj(vec![v.clone()]));
            return Ok(());
        }
    }
    let value = incoming(vm, a, v)?;
    if let Val::Int(k) = index {
        if a.ndim() == 1 && value.ndim() == 0 {
            let p = check_int(vm, *k, a.shape[0], 0)?;
            let d = value.data(vm)?;
            a.buf.borrow_mut().scatter(std::iter::once((a.offset as isize + p as isize * a.strides[0]).max(0) as usize), &d);
            return Ok(());
        }
    }
    match resolve(vm, a, index)? {
        Picked::View(t, element) => {
            if element && value.ndim() > 0 {
                if a.dt == Dt::C128 { return vm.type_err("only 0-dimensional arrays can be converted to Python scalars") }
                if a.dt.is_int() && matches!(v, Val::List(_)) { return vm.type_err("int() argument must be a string, a bytes-like object or a real number, not 'list'") }
                return vm.value_err("setting an array element with a sequence.")
            }
            assign_all(vm, &t, &value)
        }
        Picked::At(shape, ix) => {
            let extra = value.ndim().saturating_sub(shape.len());
            let fits = value.shape[..extra].iter().all(|x| *x == 1) && value.shape[extra..].iter().rev().zip(shape.iter().rev()).all(|(x, y)| *x == 1 || x == y);
            if !fits {
                if as_nd(index).is_some_and(|m| m.dt == Dt::Bool && m.ndim() == a.ndim() && a.ndim() > 0) && value.ndim() == 1 {
                    return vm.value_err(format!("NumPy boolean array indexing assignment cannot assign {} input values to the {} output values where the mask is true", value.size(), shape.iter().product::<usize>()));
                }
                return vm.value_err(format!("shape mismatch: value array of shape {} could not be broadcast to indexing result of shape {}", shape_text(&value.shape), shape_text(&shape)));
            }
            let data = fit(vm, &value, &shape)?;
            a.buf.borrow_mut().scatter(ix.into_iter(), &data);
            Ok(())
        }
    }
}
