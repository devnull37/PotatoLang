//! Pure Python standard-library helpers: `collections`, `itertools`, `statistics`, `functools`,
//! `heapq`, `bisect` and `operator`. The heap and `insort` operations that change a list are
//! list methods (`h.heappush(x)`), so they work in place on a `var` list in O(log n); the
//! Python dialect lowers `heapq.heappush(h, x)` to them.
//! Names and results follow Python; iterators are returned as materialized lists (like the
//! other ptl builtins). Nothing here touches the host, so every function is sandbox-safe.
//! Results that can grow combinatorially reserve their size against the memory budget first.
use super::{integer, number, Args, BuiltinContext, Caller};
use crate::num::Number;
use crate::{fmt, Dict, Fault, List, RtResult, Value};
use std::cmp::Ordering;

const PREFIXES: &[&str] = &["collections.", "itertools.", "statistics.", "functools.", "heapq.", "bisect.", "operator."];

pub fn handles(name: &str) -> bool {
    PREFIXES.iter().any(|p| name.starts_with(p))
}

fn values(v: &Value) -> RtResult<Vec<Value>> {
    if let Value::Range(r) = v {
        crate::sandbox::reserve(r.len().saturating_mul(std::mem::size_of::<Value>()))?;
    }
    Ok(v.iter()?.collect())
}

/// Reserve room for `count` tuples of `width` items (R224 before the work, not after) and
/// charge their fuel (R223).
fn reserve_tuples(count: u128, width: usize) -> RtResult<usize> {
    let item = std::mem::size_of::<Value>() as u128;
    let bytes = count.saturating_mul(item.saturating_mul(width as u128 + 2));
    let bytes = usize::try_from(bytes).map_err(|_| Fault::out_of_range("result is too large"))?;
    crate::sandbox::reserve(bytes)?;
    let count = usize::try_from(count).map_err(|_| Fault::out_of_range("result is too large"))?;
    // Building the tuples is work the VM never sees: one unit of fuel per tuple, up front.
    crate::sandbox::charge(count as u64)?;
    Ok(count)
}

fn add(a: &Value, b: &Value) -> RtResult<Value> {
    match (a, b) {
        (Value::Str(x), Value::Str(y)) => Ok(Value::str(&format!("{}{}", x.as_str(), y.as_str()))),
        (Value::List(x), Value::List(y)) => Ok(Value::List(x.concat(y))),
        (Value::Tuple(x), Value::Tuple(y)) => Ok(Value::tuple(x.iter().chain(y.iter()).cloned().collect())),
        _ => number(a)?.add(number(b)?).map(Number::into_value).map_err(|e| e.into_fault("accumulate", true)),
    }
}

fn numbers(name: &str, v: &Value) -> RtResult<Vec<Number>> {
    let xs = v.iter()?.map(|x| number(&x)).collect::<RtResult<Vec<_>>>()?;
    if xs.is_empty() {
        return Err(Fault::empty(format!("{name} requires at least one data point")));
    }
    Ok(xs)
}

/// The exact mean of ints when it is an int, else a float (Python's `statistics.mean`).
fn mean(xs: &[Number]) -> RtResult<Value> {
    let n = xs.len() as i128;
    if xs.iter().all(|x| matches!(x, Number::Int(_))) {
        let total: i128 = xs.iter().map(|x| if let Number::Int(i) = x { *i as i128 } else { 0 }).sum();
        if total % n == 0 {
            return Ok(Value::Int((total / n) as i64));
        }
        return Ok(Value::Float(total as f64 / n as f64));
    }
    Ok(Value::Float(fmean(xs)))
}

fn fmean(xs: &[Number]) -> f64 {
    // Compensated summation keeps float means close to Python's exact-fraction result.
    let (mut sum, mut c) = (0.0f64, 0.0f64);
    for x in xs {
        let v = x.as_float();
        let t = sum + v;
        c += if sum.abs() >= v.abs() { (sum - t) + v } else { (v - t) + sum };
        sum = t;
    }
    (sum + c) / xs.len() as f64
}

/// Sum of squared deviations divided by `n - ddof`; exact for ints when the result is an int.
fn variance(name: &str, xs: &[Number], ddof: usize) -> RtResult<Value> {
    let n = xs.len();
    if n <= ddof {
        return Err(Fault::empty(format!("{name} requires at least {} data points", ddof + 1)));
    }
    if xs.iter().all(|x| matches!(x, Number::Int(_))) {
        let ints: Vec<i128> = xs.iter().map(|x| if let Number::Int(i) = x { *i as i128 } else { 0 }).collect();
        let s: Option<i128> = ints.iter().try_fold(0i128, |a, x| a.checked_add(*x));
        let sq: Option<i128> = ints.iter().try_fold(0i128, |a, x| a.checked_add(x.checked_mul(*x)?));
        if let (Some(s), Some(sq)) = (s, sq) {
            // ss = sum((x - mean)^2) = (n * sum(x^2) - sum(x)^2) / n
            if let Some(num) = (n as i128).checked_mul(sq).and_then(|a| a.checked_sub(s.checked_mul(s)?)) {
                let den = n as i128 * (n - ddof) as i128;
                if num % den == 0 {
                    return Ok(Value::Int((num / den) as i64));
                }
                return Ok(Value::Float(num as f64 / den as f64));
            }
        }
    }
    let m = fmean(xs);
    let ss: f64 = xs.iter().map(|x| (x.as_float() - m).powi(2)).sum();
    Ok(Value::Float(ss / (n - ddof) as f64))
}

fn float_of(v: &Value) -> f64 {
    match v {
        Value::Int(i) => *i as f64,
        Value::Float(f) => *f,
        _ => f64::NAN,
    }
}

fn sorted_numbers(name: &str, v: &Value) -> RtResult<Vec<Value>> {
    let mut xs = values(v)?;
    if xs.is_empty() {
        return Err(Fault::empty(format!("{name} requires at least one data point")));
    }
    let mut err = None;
    xs.sort_by(|a, b| {
        a.py_cmp(b).unwrap_or_else(|e| {
            err.get_or_insert(e);
            std::cmp::Ordering::Equal
        })
    });
    match err {
        Some(e) => Err(e),
        None => Ok(xs),
    }
}

/// Indices of `r`-combinations of `n` items, in lexicographic order.
fn combinations(n: usize, r: usize, mut f: impl FnMut(&[usize])) {
    if r > n {
        return;
    }
    let mut idx: Vec<usize> = (0..r).collect();
    loop {
        f(&idx);
        let Some(i) = (0..r).rev().find(|&i| idx[i] != i + n - r) else { return };
        idx[i] += 1;
        for j in i + 1..r {
            idx[j] = idx[j - 1] + 1;
        }
    }
}

fn count_combinations(n: usize, r: usize) -> u128 {
    if r > n {
        return 0;
    }
    let mut c: u128 = 1;
    for i in 0..r as u128 {
        c = c.saturating_mul(n as u128 - i) / (i + 1);
    }
    c
}

pub(crate) fn call(rt: &mut dyn BuiltinContext, name: &str, a: &Args, caller: &mut dyn Caller) -> RtResult<Value> {
    let args = a.args;
    Ok(match name {
        // collections ---------------------------------------------------------------------
        "collections.Counter" => {
            let mut d = Dict::new();
            if let Some(src) = a.opt(0, "xs").filter(|v| !v.is_none()) {
                if let Value::Dict(m) = src {
                    for (k, v) in m.iter() {
                        d.insert(k.clone(), v.clone())?;
                    }
                } else {
                    for x in src.iter()? {
                        let n = match d.get(&x)? {
                            Some(Value::Int(n)) => n + 1,
                            _ => 1,
                        };
                        d.insert(x, Value::Int(n))?;
                    }
                }
            }
            Value::Dict(d)
        }
        // itertools -----------------------------------------------------------------------
        "itertools.chain" => {
            let mut out = Vec::new();
            for x in args {
                out.extend(values(x)?);
            }
            Value::list(out)
        }
        "itertools.islice" => {
            let xs = a.req(0, "xs")?;
            let opt = |i: usize, k: &str| -> RtResult<Option<i64>> { a.opt(i, k).filter(|v| !v.is_none()).map(integer).transpose() };
            let (start, stop) = if args.len() + a.kwargs.len() <= 2 { (0, opt(1, "start")?) } else { (opt(1, "start")?.unwrap_or(0), opt(2, "stop")?) };
            let step = opt(3, "step")?.unwrap_or(1);
            if start < 0 || stop.is_some_and(|s| s < 0) || step < 1 {
                return Err(Fault::new("R213", "islice indices must be None or nonnegative ints, and step positive"));
            }
            let mut out = Vec::new();
            for (i, x) in xs.iter()?.enumerate() {
                let i = i as i64;
                if stop.is_some_and(|s| i >= s) {
                    break;
                }
                if i >= start && (i - start) % step == 0 {
                    out.push(x);
                }
            }
            Value::list(out)
        }
        "itertools.product" => {
            let repeat = a.int_opt(usize::MAX, "repeat", 1)?;
            if repeat < 0 {
                return Err(Fault::new("R213", "repeat argument cannot be negative"));
            }
            let pools: Vec<Vec<Value>> = args.iter().map(values).collect::<RtResult<_>>()?;
            let pools: Vec<&Vec<Value>> = (0..repeat).flat_map(|_| pools.iter()).collect();
            let count = pools.iter().fold(1u128, |c, p| c.saturating_mul(p.len() as u128));
            let count = reserve_tuples(count, pools.len())?;
            let mut out = Vec::with_capacity(count);
            let mut idx = vec![0usize; pools.len()];
            if count > 0 {
                loop {
                    out.push(Value::tuple(idx.iter().zip(&pools).map(|(&i, p)| p[i].clone()).collect()));
                    let mut k = pools.len();
                    loop {
                        if k == 0 {
                            return Ok(Value::list(out));
                        }
                        k -= 1;
                        idx[k] += 1;
                        if idx[k] < pools[k].len() {
                            break;
                        }
                        idx[k] = 0;
                    }
                }
            }
            Value::list(out)
        }
        "itertools.combinations" => {
            let xs = values(a.req(0, "xs")?)?;
            let r = integer(a.req(1, "r")?)?;
            if r < 0 {
                return Err(Fault::new("R213", "r must be non-negative"));
            }
            let r = r as usize;
            reserve_tuples(count_combinations(xs.len(), r), r)?;
            let mut out = Vec::new();
            combinations(xs.len(), r, |idx| out.push(Value::tuple(idx.iter().map(|&i| xs[i].clone()).collect())));
            Value::list(out)
        }
        "itertools.permutations" => {
            let xs = values(a.req(0, "xs")?)?;
            let n = xs.len();
            let r = match a.opt(1, "r").filter(|v| !v.is_none()) {
                Some(v) => integer(v)?,
                None => n as i64,
            };
            if r < 0 {
                return Err(Fault::new("R213", "r must be non-negative"));
            }
            let r = r as usize;
            if r > n {
                return Ok(Value::list(vec![]));
            }
            let count = (0..r).fold(1u128, |c, i| c.saturating_mul((n - i) as u128));
            reserve_tuples(count, r)?;
            // Python's order: lexicographic in the input positions.
            let mut out = Vec::new();
            let mut used = vec![false; n];
            let mut cur: Vec<usize> = Vec::with_capacity(r);
            fn rec(xs: &[Value], r: usize, used: &mut [bool], cur: &mut Vec<usize>, out: &mut Vec<Value>) {
                if cur.len() == r {
                    out.push(Value::tuple(cur.iter().map(|&i| xs[i].clone()).collect()));
                    return;
                }
                for i in 0..xs.len() {
                    if !used[i] {
                        used[i] = true;
                        cur.push(i);
                        rec(xs, r, used, cur, out);
                        cur.pop();
                        used[i] = false;
                    }
                }
            }
            rec(&xs, r, &mut used, &mut cur, &mut out);
            Value::list(out)
        }
        "itertools.accumulate" => {
            let xs = values(a.req(0, "xs")?)?;
            let func = a.opt(1, "func").filter(|v| !v.is_none()).cloned();
            let mut out = Vec::with_capacity(xs.len() + 1);
            let mut acc = a.kw("initial").filter(|v| !v.is_none()).cloned();
            if let Some(v) = &acc {
                out.push(v.clone());
            }
            for x in xs {
                let next = match (&acc, &func) {
                    (None, _) => x,
                    (Some(p), Some(f)) => caller.call_in(rt, f, &[p.clone(), x])?,
                    (Some(p), None) => add(p, &x)?,
                };
                out.push(next.clone());
                acc = Some(next);
            }
            Value::list(out)
        }
        "itertools.groupby" => {
            let xs = values(a.req(0, "xs")?)?;
            let key = a.opt(1, "key").filter(|v| !v.is_none()).cloned();
            let mut out: Vec<Value> = Vec::new();
            let mut group: Vec<Value> = Vec::new();
            let mut current: Option<Value> = None;
            for x in xs {
                let k = match &key {
                    Some(f) => caller.call_in(rt, f, std::slice::from_ref(&x))?,
                    None => x.clone(),
                };
                if current.as_ref().is_some_and(|c| *c != k) {
                    out.push(Value::tuple(vec![current.take().unwrap(), Value::list(std::mem::take(&mut group))]));
                }
                if current.is_none() {
                    current = Some(k);
                }
                group.push(x);
            }
            if let Some(c) = current {
                out.push(Value::tuple(vec![c, Value::list(group)]));
            }
            Value::list(out)
        }
        "itertools.zip_longest" => {
            let fill = a.kw("fillvalue").cloned().unwrap_or(Value::None);
            let cols: Vec<Vec<Value>> = args.iter().map(values).collect::<RtResult<_>>()?;
            let n = cols.iter().map(Vec::len).max().unwrap_or(0);
            reserve_tuples(n as u128, cols.len())?;
            Value::list((0..n).map(|i| Value::tuple(cols.iter().map(|c| c.get(i).cloned().unwrap_or_else(|| fill.clone())).collect())).collect())
        }
        "itertools.pairwise" => {
            let xs = values(a.req(0, "xs")?)?;
            Value::list(xs.windows(2).map(|w| Value::tuple(w.to_vec())).collect())
        }
        "itertools.repeat" => {
            let x = a.req(0, "x")?;
            let n = integer(a.req(1, "times")?)?.max(0) as usize;
            reserve_tuples(n as u128, 0)?;
            Value::list(vec![x.clone(); n])
        }
        // statistics ----------------------------------------------------------------------
        "statistics.mean" => mean(&numbers("mean", a.req(0, "xs")?)?)?,
        "statistics.fmean" => Value::Float(fmean(&numbers("fmean", a.req(0, "xs")?)?)),
        "statistics.median" | "statistics.median_low" | "statistics.median_high" => {
            let short = name.trim_start_matches("statistics.");
            let xs = sorted_numbers(short, a.req(0, "xs")?)?;
            let n = xs.len();
            if n % 2 == 1 {
                xs[n / 2].clone()
            } else {
                match short {
                    "median_low" => xs[n / 2 - 1].clone(),
                    "median_high" => xs[n / 2].clone(),
                    _ => Value::Float((float_of(&xs[n / 2 - 1]) + float_of(&xs[n / 2])) / 2.0),
                }
            }
        }
        "statistics.mode" => {
            let xs = values(a.req(0, "xs")?)?;
            if xs.is_empty() {
                return Err(Fault::empty("no mode for empty data"));
            }
            let mut counts = Dict::new();
            let mut best: Option<(i64, Value)> = None;
            for x in xs {
                let n = match counts.get(&x)? {
                    Some(Value::Int(n)) => n + 1,
                    _ => 1,
                };
                counts.insert(x.clone(), Value::Int(n))?;
                if best.as_ref().is_none_or(|(b, _)| n > *b) {
                    best = Some((n, x));
                }
            }
            best.unwrap().1
        }
        "statistics.multimode" => {
            let xs = values(a.req(0, "xs")?)?;
            let mut counts = Dict::new();
            for x in xs {
                let n = match counts.get(&x)? {
                    Some(Value::Int(n)) => n + 1,
                    _ => 1,
                };
                counts.insert(x, Value::Int(n))?;
            }
            let top = counts.values().filter_map(|v| if let Value::Int(n) = v { Some(*n) } else { None }).max().unwrap_or(0);
            Value::list(counts.iter().filter(|(_, v)| **v == Value::Int(top)).map(|(k, _)| k.clone()).collect())
        }
        "statistics.variance" => variance("variance", &numbers("variance", a.req(0, "xs")?)?, 1)?,
        "statistics.pvariance" => variance("pvariance", &numbers("pvariance", a.req(0, "xs")?)?, 0)?,
        "statistics.stdev" | "statistics.pstdev" => {
            let ddof = usize::from(name == "statistics.stdev");
            let v = variance(name.trim_start_matches("statistics."), &numbers("stdev", a.req(0, "xs")?)?, ddof)?;
            Value::Float(float_of(&v).sqrt())
        }
        // functools -----------------------------------------------------------------------
        "functools.reduce" => {
            let f = a.req(0, "f")?;
            let mut it = a.req(1, "xs")?.iter()?;
            let mut acc = match a.opt(2, "initial") {
                Some(v) => v.clone(),
                None => it.next().ok_or_else(|| Fault::wrong_type("reduce() of empty iterable with no initial value"))?,
            };
            for x in it {
                acc = caller.call_in(rt, f, &[acc, x])?;
            }
            acc
        }
        // heapq ---------------------------------------------------------------------------
        "heapq.nlargest" | "heapq.nsmallest" => {
            let n = integer(a.req(0, "n")?)?;
            let xs = values(a.req(1, "xs")?)?;
            crate::sandbox::charge(xs.len() as u64 / 4)?;
            let mut l = List::from_vec(xs);
            let reverse = name == "heapq.nlargest";
            match a.opt(2, "key").filter(|k| !k.is_none()) {
                Some(k) => {
                    let keys = l.iter().map(|v| caller.call_in(rt, k, std::slice::from_ref(v))).collect::<RtResult<Vec<_>>>()?;
                    l.sort_by_keys(keys, reverse)?;
                }
                None => l.sort(reverse)?,
            }
            let mut v = l.into_vec();
            v.truncate(n.max(0) as usize);
            Value::list(v)
        }
        "heapq.merge" => {
            let mut all = Vec::new();
            for x in args {
                all.extend(values(x)?);
            }
            crate::sandbox::charge(all.len() as u64 / 4)?;
            let mut l = List::from_vec(all);
            let reverse = a.bool_kw("reverse", false)?;
            match a.kw("key").filter(|k| !k.is_none()) {
                Some(k) => {
                    let keys = l.iter().map(|v| caller.call_in(rt, k, std::slice::from_ref(v))).collect::<RtResult<Vec<_>>>()?;
                    l.sort_by_keys(keys, reverse)?;
                }
                None => l.sort(reverse)?,
            }
            Value::List(l)
        }
        // bisect --------------------------------------------------------------------------
        "bisect.bisect_left" | "bisect.bisect_right" => {
            let xs = a.req(0, "a")?;
            let items: Vec<Value> = values(xs)?;
            let (lo, hi) = bounds(a, 2, items.len())?;
            let key = a.opt(4, "key").filter(|k| !k.is_none());
            Value::Int(bisect(rt, caller, &items, a.req(1, "x")?, lo, hi, key, name == "bisect.bisect_right")? as i64)
        }
        // operator ------------------------------------------------------------------------
        "operator.add" => add(a.req(0, "a")?, a.req(1, "b")?)?,
        "operator.mul" => {
            let (x, y) = (a.req(0, "a")?, a.req(1, "b")?);
            match (x, y) {
                (Value::Str(s), Value::Int(n)) | (Value::Int(n), Value::Str(s)) => {
                    let n = (*n).max(0) as usize;
                    crate::sandbox::reserve(s.as_str().len().saturating_mul(n))?;
                    Value::str(&s.as_str().repeat(n))
                }
                (Value::List(l), Value::Int(n)) | (Value::Int(n), Value::List(l)) => {
                    crate::sandbox::reserve(l.len().saturating_mul((*n).max(0) as usize).saturating_mul(std::mem::size_of::<Value>()))?;
                    Value::List(l.repeat(*n)?)
                }
                _ => number(x)?.mul(number(y)?).map(Number::into_value).map_err(|e| e.into_fault(name, true))?,
            }
        }
        "operator.sub" | "operator.truediv" | "operator.floordiv" | "operator.mod" | "operator.pow" => {
            let (x, y) = (number(a.req(0, "a")?)?, number(a.req(1, "b")?)?);
            let r = match name {
                "operator.sub" => x.sub(y),
                "operator.truediv" => x.true_div(y),
                "operator.floordiv" => x.floor_div(y),
                "operator.mod" => x.modulo(y),
                _ => x.pow(y),
            };
            r.map(Number::into_value).map_err(|e| e.into_fault(name, true))?
        }
        "operator.neg" => number(a.req(0, "a")?)?.neg().map(Number::into_value).map_err(|e| e.into_fault(name, true))?,
        "operator.pos" => number(a.req(0, "a")?)?.into_value(),
        _ => return Err(Fault::wrong_type(format!("unknown builtin {name}"))),
    })
}

/// `lo` and `hi` of a `bisect`/`insort` call (positions `at`, `at + 1`), checked like Python.
fn bounds(a: &Args, at: usize, len: usize) -> RtResult<(usize, usize)> {
    let lo = match a.opt(at, "lo").filter(|v| !v.is_none()) {
        Some(v) => integer(v)?,
        None => 0,
    };
    if lo < 0 {
        return Err(Fault::new("R213", "lo must be non-negative"));
    }
    let hi = match a.opt(at + 1, "hi").filter(|v| !v.is_none()) {
        Some(v) => integer(v)?.max(0) as usize,
        None => len,
    };
    Ok((lo as usize, hi.min(len)))
}

/// Python's `bisect_left` / `bisect_right` over `items[lo..hi]` (`key` applies to the items).
#[allow(clippy::too_many_arguments)]
fn bisect(rt: &mut dyn BuiltinContext, caller: &mut dyn Caller, items: &[Value], x: &Value, mut lo: usize, mut hi: usize, key: Option<&Value>, right: bool) -> RtResult<usize> {
    while lo < hi {
        let mid = (lo + hi) / 2;
        let item = match key {
            Some(k) => caller.call_in(rt, k, std::slice::from_ref(&items[mid]))?,
            None => items[mid].clone(),
        };
        let go_left = if right { x.py_cmp(&item)? == Ordering::Less } else { item.py_cmp(x)? != Ordering::Less };
        if go_left {
            hi = mid;
        } else {
            lo = mid + 1;
        }
    }
    Ok(lo)
}

fn lt(a: &Value, b: &Value) -> RtResult<bool> {
    Ok(a.py_cmp(b)? == Ordering::Less)
}

/// CPython's `_siftdown`, with swaps (a comparison fault leaves a permutation of the items).
fn sift_down(h: &mut [Value], start: usize, mut pos: usize) -> RtResult<()> {
    while pos > start {
        let parent = (pos - 1) >> 1;
        if lt(&h[pos], &h[parent])? {
            h.swap(pos, parent);
            pos = parent;
        } else {
            break;
        }
    }
    Ok(())
}

/// CPython's `_siftup`: move the smaller child up to a leaf, then sift the item down.
fn sift_up(h: &mut [Value], mut pos: usize) -> RtResult<()> {
    let (end, start) = (h.len(), pos);
    let mut child = 2 * pos + 1;
    while child < end {
        let right = child + 1;
        if right < end && !lt(&h[child], &h[right])? {
            child = right;
        }
        h.swap(pos, child);
        pos = child;
        child = 2 * pos + 1;
    }
    sift_down(h, start, pos)
}

fn log2_fuel(n: usize) -> u64 {
    (usize::BITS - n.leading_zeros()) as u64
}

/// The list methods behind `heapq` and `bisect.insort*` (they change the list in place).
pub(crate) fn list_method(rt: &mut dyn BuiltinContext, l: &mut List, name: &str, a: &Args, caller: &mut dyn Caller) -> RtResult<Value> {
    let empty = || Fault::new("R205", "index out of range").with_hint("the heap is empty: check `len(h) > 0` first");
    match name {
        "heapify" => {
            crate::sandbox::charge(l.len() as u64)?;
            let h = l.make_mut();
            for i in (0..h.len() / 2).rev() {
                sift_up(h, i)?;
            }
            Ok(Value::None)
        }
        "heappush" => {
            crate::sandbox::charge(log2_fuel(l.len()))?;
            let h = l.make_mut();
            h.push(a.req(0, "item")?.clone());
            let last = h.len() - 1;
            sift_down(h, 0, last)?;
            Ok(Value::None)
        }
        "heappop" => {
            crate::sandbox::charge(log2_fuel(l.len()))?;
            let h = l.make_mut();
            let last = h.pop().ok_or_else(empty)?;
            if h.is_empty() {
                return Ok(last);
            }
            let top = std::mem::replace(&mut h[0], last);
            sift_up(h, 0)?;
            Ok(top)
        }
        "heapreplace" => {
            crate::sandbox::charge(log2_fuel(l.len()))?;
            if l.is_empty() {
                return Err(empty());
            }
            let h = l.make_mut();
            let top = std::mem::replace(&mut h[0], a.req(0, "item")?.clone());
            sift_up(h, 0)?;
            Ok(top)
        }
        "heappushpop" => {
            crate::sandbox::charge(log2_fuel(l.len()))?;
            let mut item = a.req(0, "item")?.clone();
            if !l.is_empty() && lt(&l.as_slice()[0], &item)? {
                let h = l.make_mut();
                item = std::mem::replace(&mut h[0], item);
                sift_up(h, 0)?;
            }
            Ok(item)
        }
        "insort_left" | "insort_right" => {
            crate::sandbox::charge(log2_fuel(l.len()))?;
            let x = a.req(0, "x")?.clone();
            let (lo, hi) = bounds(a, 1, l.len())?;
            let key = a.opt(3, "key").filter(|k| !k.is_none());
            let k = match key {
                Some(f) => caller.call_in(rt, f, std::slice::from_ref(&x))?,
                None => x.clone(),
            };
            let at = bisect(rt, caller, l.as_slice(), &k, lo, hi, key, name == "insort_right")?;
            l.make_mut().insert(at, x);
            Ok(Value::None)
        }
        _ => Err(Fault::wrong_type(format!("unknown list method {name}"))),
    }
}

/// `dict.most_common(n=None)`: (key, count) pairs, largest count first; ties keep insertion
/// order (Python's `Counter.most_common`).
pub(crate) fn most_common(d: &Dict, n: Option<&Value>) -> RtResult<Value> {
    let mut items: Vec<(Value, Value)> = d.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    let mut err = None;
    items.sort_by(|a, b| {
        b.1.py_cmp(&a.1).unwrap_or_else(|e| {
            err.get_or_insert(e);
            std::cmp::Ordering::Equal
        })
    });
    if let Some(e) = err {
        return Err(e);
    }
    if let Some(n) = n.filter(|v| !v.is_none()) {
        items.truncate(integer(n)?.max(0) as usize);
    }
    Ok(Value::list(items.into_iter().map(|(k, v)| Value::tuple(vec![k, v])).collect()))
}

/// `str.format(*args, **kwargs)`: `{}`, `{0}`, `{name}`, `{x[0]}`-free fields with an optional
/// `!r`/`!s` conversion and a format spec (`{:.2f}`, `{name:>8}`), and `{{`/`}}` escapes.
pub(crate) fn format(template: &str, args: &[Value], kwargs: &super::Keywords) -> RtResult<Value> {
    let bad = |m: &str| Fault::new("R217", format!("str.format: {m}"));
    let mut out = String::new();
    let mut auto = 0usize;
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                out.push('}');
            }
            '}' => return Err(bad("single '}' encountered in format string")),
            '{' => {
                let mut field = String::new();
                let mut depth = 1;
                for c in chars.by_ref() {
                    if c == '{' {
                        depth += 1;
                    } else if c == '}' {
                        depth -= 1;
                        if depth == 0 {
                            break;
                        }
                    }
                    field.push(c);
                }
                if depth != 0 {
                    return Err(bad("expected '}' before end of string"));
                }
                let (head, spec) = match field.find(':') {
                    Some(i) => (&field[..i], &field[i + 1..]),
                    None => (field.as_str(), ""),
                };
                let (key, conv) = match head.find('!') {
                    Some(i) => (&head[..i], Some(&head[i + 1..])),
                    None => (head, None),
                };
                let value = if key.is_empty() {
                    let v = args.get(auto).ok_or_else(|| bad("replacement index out of range"))?;
                    auto += 1;
                    v.clone()
                } else if let Ok(i) = key.parse::<usize>() {
                    args.get(i).cloned().ok_or_else(|| bad("replacement index out of range"))?
                } else {
                    kwargs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone()).ok_or_else(|| Fault::missing_key(format!("str.format: missing argument '{key}'")))?
                };
                let value = match conv {
                    None | Some("s") => value,
                    Some("r") => Value::str(&fmt::repr(&value)),
                    Some(c) => return Err(bad(&format!("unknown conversion specifier {c}"))),
                };
                let text = if spec.is_empty() {
                    fmt::str(&value)
                } else {
                    fmt::format(&value, spec, false).map_err(|e| Fault::new(e.code(), format!("str.format: bad format spec `{spec}` for {}", value.type_name())))?
                };
                out.push_str(&text);
            }
            c => out.push(c),
        }
    }
    crate::sandbox::reserve(out.len())?;
    Ok(Value::str(&out))
}
