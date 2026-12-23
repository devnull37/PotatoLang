//! Steps of iterators that call back into the program (map, zip, itertools …).
use crate::ast::BinOp;
use crate::bigint::BigInt;
use crate::sym::s;
use crate::val::*;
use crate::vm::*;
use std::rc::Rc;

/// Put state back unless user code replaced it meanwhile.
fn put(i: &Rc<IterObj>, k: It) { if let Ok(mut x) = i.k.try_borrow_mut() { *x = k } }

pub fn step(vm: &mut Vm, i: &Rc<IterObj>) -> R<Option<Val>> {
    // the state is taken out while user code runs, so re-entry sees a finished iterator
    let k = std::mem::replace(&mut *i.k.borrow_mut(), It::Done);
    vm.tick(1)?;
    match k {
        It::Enumerate(it, n) => {
            let r = vm.next(&it);
            put(i, if !matches!(r, Ok(Some(_))) { It::Enumerate(it, n) } else if n == i64::MAX { It::EnumBig(it, BigInt::from_i128(n as i128 + 1)) } else { It::Enumerate(it, n + 1) });
            Ok(r?.map(|v| Val::tuple(vec![Val::Int(n), v])))
        }
        It::EnumBig(it, n) => {
            let r = vm.next(&it);
            put(i, It::EnumBig(it, if matches!(r, Ok(Some(_))) { n.add(&BigInt::from_i64(1)) } else { n.clone() }));
            Ok(r?.map(|v| Val::tuple(vec![Val::big(n), v])))
        }
        It::Zip(its, strict) => {
            let mut out = Vec::with_capacity(its.len());
            let mut end = None;
            for (j, it) in its.iter().enumerate() {
                match vm.next(it) {
                    Ok(Some(v)) => out.push(v),
                    Ok(None) => { end = Some(j); break }
                    Err(e) => { put(i, It::Zip(its, strict)); return Err(e) }
                }
            }
            if let Some(j) = end {
                if strict {
                    let sp = |n: usize| if n == 1 { "argument 1".to_string() } else { format!("arguments 1-{n}") };
                    if j > 0 { return vm.value_err(format!("zip() argument {} is shorter than {}", j + 1, sp(j))) }
                    for (m, it) in its.iter().enumerate().skip(1) { if vm.next(it)?.is_some() { return vm.value_err(format!("zip() argument {} is longer than {}", m + 1, sp(m))) } }
                }
                return Ok(None);
            }
            if its.is_empty() { return Ok(None) }
            put(i, It::Zip(its, strict));
            Ok(Some(Val::tuple(out)))
        }
        It::Map(f, its) if its.len() == 1 => {
            // one source: its item is the argument, with no list around it
            let x = match vm.next(&its[0]) { Ok(Some(x)) => x, Ok(None) => return Ok(None), Err(e) => { put(i, It::Map(f, its)); return Err(e) } };
            let r = vm.call(&f, std::slice::from_ref(&x), NO_KW);
            put(i, It::Map(f, its));
            r.map(Some)
        }
        It::Map(f, its) => {
            let mut args = Vec::with_capacity(its.len());
            for it in &its {
                match vm.next(it) { Ok(Some(v)) => args.push(v), Ok(None) => return Ok(None), Err(e) => { put(i, It::Map(f, its)); return Err(e) } }
            }
            let r = vm.call(&f, &args, NO_KW);
            put(i, It::Map(f, its));
            r.map(Some)
        }
        It::Filter(f, it) | It::FilterFalse(f, it) => {
            let want = matches!(i.name, "filter");
            let back = |f, it| if want { It::Filter(f, it) } else { It::FilterFalse(f, it) };
            loop {
                let v = match vm.next(&it) { Ok(Some(v)) => v, Ok(None) => return Ok(None), Err(e) => { put(i, back(f, it)); return Err(e) } };
                vm.tick(1)?;
                let ok = if f.is_none() { vm.truth(&v) } else { vm.call1(&f, &v).and_then(|r| vm.truth(&r)) };
                match ok { Ok(b) if b == want => { put(i, back(f, it)); return Ok(Some(v)) } Ok(_) => {} Err(e) => { put(i, back(f, it)); return Err(e) } }
            }
        }
        It::Call(f, end) => {
            // an error leaves the iterator as it was (a StopIteration ends it)
            let v = match vm.call(&f, &[], NO_KW) { Ok(v) => v, Err(e) => { if !vm.is_exc(&e, s::StopIteration) { put(i, It::Call(f, end)) } return Err(e) } };
            let same = vm.eq(&end, &v);
            if !matches!(same, Ok(true)) { put(i, It::Call(f, end)) }
            Ok(if same? { None } else { Some(v) })
        }
        It::Index(o, n) => {
            let r = vm.getitem(&o, &Val::Int(n));
            match r {
                Ok(v) => { put(i, It::Index(o, n + 1)); Ok(Some(v)) }
                Err(e) if vm.is_exc(&e, s::IndexError) || vm.is_exc(&e, s::StopIteration) => Ok(None),
                Err(e) => Err(e),
            }
        }
        It::IndexRev(o, n) => { if n < 0 { return Ok(None) } let v = vm.getitem(&o, &Val::Int(n))?; put(i, It::IndexRev(o, n - 1)); Ok(Some(v)) }
        It::Finditer(re, text, at, adv, end) => {
            let m = crate::types::re_exec(vm, &re, &text, at, end, crate::regex::Mode::Search, adv)?;
            match m {
                Some((caps, last)) => {
                    let (a, b) = (caps[0], caps[1]);
                    put(i, It::Finditer(re.clone(), text.clone(), b, a == b, end));
                    Ok(Some(Val::other(Other::Match(MatchObj { re, text, caps, last, pos: 0, end }))))
                }
                None => Ok(None),
            }
        }
        It::Lines(o) => { let r = crate::types::next_line(vm, &o); if matches!(r, Ok(Some(_))) { put(i, It::Lines(o)) } r }
        It::Count(c, st) => { let n = vm.binop(BinOp::Add, &c, &st, false)?; put(i, It::Count(n, st)); Ok(Some(c)) }
        It::Cycle(it, mut seen, at) => {
            if !it.unbound() { if let Some(v) = vm.next(&it)? { seen.push(v.clone()); put(i, It::Cycle(it, seen, 0)); return Ok(Some(v)) } }
            if seen.is_empty() { return Ok(None) }
            let v = seen[at % seen.len()].clone();
            let n = (at + 1) % seen.len();
            put(i, It::Cycle(Val::Unbound, seen, n));
            Ok(Some(v))
        }
        It::Chain(src, mut cur) => loop {
            vm.tick(1)?;
            if let Some(it) = &cur {
                match vm.next(it) { Ok(Some(v)) => { put(i, It::Chain(src, cur)); return Ok(Some(v)) } Ok(None) => {} Err(e) => { put(i, It::Chain(src, cur)); return Err(e) } }
            }
            match vm.next(&src)? { Some(x) => cur = Some(vm.iter(&x)?), None => return Ok(None) }
        },
        It::ISlice(it, mut at, next, stop, step) => {
            if stop >= 0 && next >= stop {
                // the skipped tail is still consumed, as in CPython
                while at < stop { if vm.next(&it)?.is_none() { break } at += 1; vm.tick(1)? }
                return Ok(None);
            }
            while at < next { if vm.next(&it)?.is_none() { return Ok(None) } at += 1; vm.tick(1)? }
            match vm.next(&it)? { Some(v) => { put(i, It::ISlice(it, at + 1, next.saturating_add(step), stop, step)); Ok(Some(v)) } None => Ok(None) }
        }
        It::TakeWhile(f, it, _) => { let Some(v) = vm.next(&it)? else { return Ok(None) }; let r = vm.call1(&f, &v)?; if vm.truth(&r)? { put(i, It::TakeWhile(f, it, true)); Ok(Some(v)) } else { Ok(None) } }
        It::DropWhile(f, it, mut on) => loop {
            let Some(v) = vm.next(&it)? else { return Ok(None) };
            if !on { let r = vm.call1(&f, &v)?; if vm.truth(&r)? { vm.tick(1)?; continue } on = true }
            put(i, It::DropWhile(f, it, on));
            return Ok(Some(v));
        },
        It::Accumulate(f, it, total) => {
            // a fresh one with an initial value holds it in a one-item tuple
            if let Val::Tuple(t) = &total { if let (1, Val::Unbound) = (t.len(), &Val::Unbound) { let v = t[0].clone(); put(i, It::Accumulate(f, it, Val::list(vec![v.clone()]))); return Ok(Some(v)) } }
            let Some(v) = vm.next(&it)? else { return Ok(None) };
            let cur = if let Val::List(l) = &total { l.v.borrow().first().cloned() } else { None };
            let n = match cur { None => v, Some(c) => if f.is_none() { vm.binop(BinOp::Add, &c, &v, false)? } else { vm.call(&f, &[c, v], NO_KW)? } };
            put(i, It::Accumulate(f, it, Val::list(vec![n.clone()])));
            Ok(Some(n))
        }
        It::Pairwise(it, prev) => {
            let a = if prev.unbound() { match vm.next(&it)? { Some(v) => v, None => return Ok(None) } } else { prev };
            let Some(b) = vm.next(&it)? else { return Ok(None) };
            put(i, It::Pairwise(it, b.clone()));
            Ok(Some(Val::tuple(vec![a, b])))
        }
        It::StarMap(f, it) => { let Some(v) = vm.next(&it)? else { return Ok(None) }; let args = vm.collect(&v)?; let r = vm.call(&f, &args, NO_KW)?; put(i, It::StarMap(f, it)); Ok(Some(r)) }
        It::Compress(d, sel) => loop {
            let Some(v) = vm.next(&d)? else { return Ok(None) };
            let Some(k) = vm.next(&sel)? else { return Ok(None) };
            if vm.truth(&k)? { put(i, It::Compress(d, sel)); return Ok(Some(v)) }
            vm.tick(1)?;
        },
        It::ZipLongest(mut its, fill) => {
            vm.room(its.len() * 16)?;
            let mut out = Vec::with_capacity(its.len());
            for it in &mut its { let v = if it.unbound() { None } else { vm.next(it)? }; match v { Some(v) => out.push(v), None => { *it = Val::Unbound; out.push(fill.clone()) } } }
            if its.iter().all(Val::unbound) { return Ok(None) }
            put(i, It::ZipLongest(its, fill));
            Ok(Some(Val::tuple(out)))
        }
        It::Product(pools, mut idx, st) => {
            if st == 0 { if pools.iter().any(|p| p.is_empty()) { return Ok(None) } } else {
                let mut j = pools.len();
                loop { if j == 0 { return Ok(None) } j -= 1; idx[j] += 1; if idx[j] < pools[j].len() { break } idx[j] = 0 }
            }
            vm.tick(1 + pools.len() as u64)?;
            vm.room(pools.len() * 16)?;
            let v = Val::tuple(pools.iter().zip(&idx).map(|(p, k)| p[*k].clone()).collect());
            put(i, It::Product(pools, idx, 1));
            Ok(Some(v))
        }
        It::Perms(pool, mut idx, mut cyc, r, st) => {
            let n = pool.len();
            if st == 0 { if r > n { return Ok(None) } } else {
                let mut j = r;
                loop {
                    if j == 0 { return Ok(None) }
                    j -= 1;
                    cyc[j] -= 1;
                    if cyc[j] == 0 { vm.tick((n - j) as u64 / 8)?; let x = idx.remove(j); idx.push(x); cyc[j] = n - j } else { let k = cyc[j]; idx.swap(j, n - k); break }
                }
            }
            vm.tick(1 + r as u64)?;
            vm.room(r * 16)?;
            let v = Val::tuple(idx[..r].iter().map(|k| pool[*k].clone()).collect());
            put(i, It::Perms(pool, idx, cyc, r, 1));
            Ok(Some(v))
        }
        It::Combs(pool, mut idx, st, rep) => {
            let (n, r) = (pool.len(), idx.len());
            if st == 0 { if if rep { n == 0 && r > 0 } else { r > n } { return Ok(None) } } else {
                let mut j = r;
                loop {
                    if j == 0 { return Ok(None) }
                    j -= 1;
                    if rep { if idx[j] != n - 1 { let k = idx[j] + 1; for x in &mut idx[j..] { *x = k } break } }
                    else if idx[j] != j + n - r { idx[j] += 1; for k in j + 1..r { idx[k] = idx[k - 1] + 1 } break }
                }
            }
            vm.tick(1 + r as u64)?;
            vm.room(r * 16)?;
            let v = Val::tuple(idx.iter().map(|k| pool[*k].clone()).collect());
            put(i, It::Combs(pool, idx, 1, rep));
            Ok(Some(v))
        }
        It::Tee(t, at) => {
            let r = vm.next(&t.it);
            let v = match r { Ok(Some(v)) => v, r => { put(i, It::Tee(t, at)); return r } };
            t.buf.borrow_mut().push_back(v.clone());
            // items every copy has passed are not tracked: the buffer lives as long as the copies
            put(i, It::Tee(t, at + 1));
            Ok(Some(v))
        }
        k => { put(i, k); Ok(None) }
    }
}
