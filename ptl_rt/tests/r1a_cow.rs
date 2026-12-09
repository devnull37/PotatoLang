//! R1a property tests: copy-on-write. 10k random op sequences per container kind run against a
//! naive model. Snapshots (`clone`, the Yukon copy) are taken at random points; a write to the
//! live value must never change a snapshot.

use ptl_rt::list::slice_indices;
use ptl_rt::{Dict, List, Record, RecordType, Set, Str, Value};

const SEQUENCES: usize = 10_000;
const OPS: usize = 24;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn range(&mut self, lo: i64, hi: i64) -> i64 {
        lo + self.below((hi - lo + 1) as u64) as i64
    }
    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
}

/// A hashable key; small ranges so that keys collide and `1 == 1.0 == True` happens.
fn key(r: &mut Rng) -> Value {
    match r.below(7) {
        0 | 1 => Value::Int(r.range(-5, 12)),
        2 => Value::Float(r.range(-3, 6) as f64 * 0.5),
        3 => Value::Bool(r.chance(50)),
        4 => Value::str(["a", "b", "ab", "é", ""][r.below(5) as usize]),
        5 => Value::tuple(vec![Value::Int(r.range(0, 2)), Value::str("x")]),
        _ => Value::None,
    }
}

// ---------------------------------------------------------------------------------------------
// list (with nested lists, so deep writes are covered)

#[derive(Clone, Debug, PartialEq)]
enum M {
    I(i64),
    L(Vec<i64>),
}

fn to_model(l: &List) -> Vec<M> {
    l.iter()
        .map(|v| match v {
            Value::Int(i) => M::I(*i),
            Value::List(inner) => M::L(inner.iter().map(|x| if let Value::Int(i) = x { *i } else { panic!() }).collect()),
            _ => panic!("unexpected item"),
        })
        .collect()
}

fn from_m(m: &M) -> Value {
    match m {
        M::I(i) => Value::Int(*i),
        M::L(v) => Value::list(v.iter().map(|&i| Value::Int(i)).collect()),
    }
}

#[test]
fn list_cow_matches_model() {
    let mut r = Rng(1);
    for _ in 0..SEQUENCES {
        let mut live = List::new();
        let mut model: Vec<M> = Vec::new();
        let mut snaps: Vec<(List, Vec<M>)> = Vec::new();
        for _ in 0..OPS {
            if r.chance(30) {
                snaps.push((live.clone(), model.clone()));
            }
            let n = model.len() as i64;
            match r.below(12) {
                0 | 1 => {
                    let m = if r.chance(70) { M::I(r.range(-9, 9)) } else { M::L(vec![r.range(0, 9)]) };
                    live.append(from_m(&m));
                    model.push(m);
                }
                2 if n > 0 => {
                    let i = r.range(-n, n - 1);
                    let got = live.pop(Some(i)).unwrap();
                    let j = if i < 0 { i + n } else { i } as usize;
                    assert!(got.py_eq(&from_m(&model.remove(j))));
                }
                3 => {
                    let i = r.range(-n - 2, n + 2);
                    let v = r.range(-9, 9);
                    live.insert(i, Value::Int(v));
                    let j = if i < 0 { (i + n).max(0) } else { i.min(n) } as usize;
                    model.insert(j, M::I(v));
                }
                4 if n > 0 => {
                    let i = r.range(-n, n - 1);
                    let v = r.range(-9, 9);
                    live.set(i, Value::Int(v)).unwrap();
                    model[if i < 0 { i + n } else { i } as usize] = M::I(v);
                }
                5 => {
                    // Deep write: xs[j].append(v) on a nested list.
                    if let Some(j) = model.iter().position(|m| matches!(m, M::L(_))) {
                        let v = r.range(0, 9);
                        if let Value::List(inner) = &mut live.make_mut()[j] {
                            inner.append(Value::Int(v));
                        }
                        if let M::L(inner) = &mut model[j] {
                            inner.push(v);
                        }
                    }
                }
                6 => {
                    let (a, b) = (r.range(-n - 1, n + 1), r.range(-n - 1, n + 1));
                    let step = [1, 1, 2, -1, -2][r.below(5) as usize];
                    let ix = slice_indices(model.len(), Some(a), Some(b), Some(step)).unwrap();
                    let idx: Vec<usize> = ix.iter().collect();
                    live.del_slice(Some(a), Some(b), Some(step)).unwrap();
                    let mut k = 0;
                    model.retain(|_| {
                        k += 1;
                        !idx.contains(&(k - 1))
                    });
                }
                7 => {
                    let (a, b) = (r.range(-n - 1, n + 1), r.range(-n - 1, n + 1));
                    let items: Vec<i64> = (0..r.below(3)).map(|_| r.range(-9, 9)).collect();
                    live.set_slice(Some(a), Some(b), None, items.iter().map(|&i| Value::Int(i)).collect()).unwrap();
                    let ix = slice_indices(model.len(), Some(a), Some(b), None).unwrap();
                    let s = ix.start as usize;
                    model.splice(s..s + ix.count, items.into_iter().map(M::I));
                }
                8 => {
                    live.reverse();
                    model.reverse();
                }
                9 if model.iter().all(|m| matches!(m, M::I(_))) => {
                    let rev = r.chance(50);
                    live.sort(rev).unwrap();
                    model.sort_by_key(|m| if let M::I(i) = m { *i } else { 0 });
                    if rev {
                        model.reverse();
                    }
                }
                10 => {
                    let other = snaps.last().map(|s| s.0.clone()).unwrap_or_default();
                    let other_model = to_model(&other);
                    live.extend(other.iter().cloned());
                    model.extend(other_model);
                }
                11 if r.chance(10) => {
                    live.clear();
                    model.clear();
                }
                _ => {}
            }
            assert_eq!(to_model(&live), model);
        }
        for (s, m) in &snaps {
            assert_eq!(&to_model(s), m, "a write changed a copy");
        }
    }
}

// ---------------------------------------------------------------------------------------------
// dict

fn dict_model_eq(d: &Dict, m: &[(Value, i64)]) {
    let got: Vec<(&Value, &Value)> = d.iter().collect();
    assert_eq!(got.len(), m.len());
    for ((k, v), (mk, mv)) in got.iter().zip(m) {
        assert!(k.py_eq(mk) && k.tag() == mk.tag(), "key {k:?} vs {mk:?}");
        assert!(v.py_eq(&Value::Int(*mv)));
    }
    assert_eq!(d.len(), m.len());
}

#[test]
fn dict_cow_matches_model() {
    let mut r = Rng(2);
    for _ in 0..SEQUENCES {
        let mut live = Dict::new();
        let mut model: Vec<(Value, i64)> = Vec::new();
        let mut snaps: Vec<(Dict, Vec<(Value, i64)>)> = Vec::new();
        for _ in 0..OPS * 2 {
            if r.chance(25) {
                snaps.push((live.clone(), model.clone()));
            }
            let k = key(&mut r);
            let v = r.range(0, 99);
            let pos = model.iter().position(|(mk, _)| mk.py_eq(&k));
            match r.below(8) {
                0..=2 => {
                    live.insert(k.clone(), Value::Int(v)).unwrap();
                    match pos {
                        Some(p) => model[p].1 = v,
                        None => model.push((k, v)),
                    }
                }
                3 | 4 => {
                    let got = live.remove(&k).unwrap();
                    assert_eq!(got.is_some(), pos.is_some());
                    if let Some(p) = pos {
                        model.remove(p);
                    }
                }
                5 => {
                    let got = live.setdefault(k.clone(), Value::Int(v)).unwrap();
                    match pos {
                        Some(p) => assert!(got.py_eq(&Value::Int(model[p].1))),
                        None => model.push((k, v)),
                    }
                }
                6 => {
                    let got = live.get(&k).unwrap().cloned();
                    assert_eq!(got.is_some(), pos.is_some());
                    if !model.is_empty() && r.chance(30) {
                        let (pk, _) = live.popitem().unwrap();
                        let (mk, _) = model.pop().unwrap();
                        assert!(pk.py_eq(&mk));
                    }
                }
                _ => {
                    if let Some((other, om)) = snaps.first().cloned() {
                        live.update(&other);
                        for (ok, ov) in om {
                            match model.iter().position(|(mk, _)| mk.py_eq(&ok)) {
                                Some(p) => model[p].1 = ov,
                                None => model.push((ok, ov)),
                            }
                        }
                    }
                }
            }
            dict_model_eq(&live, &model);
        }
        for (s, m) in &snaps {
            dict_model_eq(s, m);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// set (membership here; iteration order is checked against CPython in r1a_cpython.rs)

fn set_model_eq(s: &Set, m: &[Value]) {
    assert_eq!(s.len(), m.len());
    for v in m {
        assert!(s.contains(v).unwrap(), "{v:?} missing from {s:?}");
    }
    let items: Vec<&Value> = s.iter().collect();
    assert_eq!(items.len(), m.len());
}

fn model_has(m: &[Value], v: &Value) -> bool {
    m.iter().any(|x| x.py_eq(v))
}

#[test]
fn set_cow_matches_model() {
    let mut r = Rng(3);
    for _ in 0..SEQUENCES {
        let mut live = Set::new();
        let mut model: Vec<Value> = Vec::new();
        let mut snaps: Vec<(Set, Vec<Value>)> = Vec::new();
        for _ in 0..OPS * 2 {
            if r.chance(25) {
                snaps.push((live.clone(), model.clone()));
            }
            let k = key(&mut r);
            let other = snaps.get(r.below(snaps.len() as u64 + 1) as usize).cloned();
            match r.below(10) {
                0..=3 => {
                    let added = live.add(k.clone()).unwrap();
                    assert_eq!(added, !model_has(&model, &k));
                    if added {
                        model.push(k);
                    }
                }
                4 | 5 => {
                    let had = live.discard(&k).unwrap();
                    assert_eq!(had, model_has(&model, &k));
                    model.retain(|x| !x.py_eq(&k));
                }
                6 if !model.is_empty() => {
                    let got = live.pop().unwrap();
                    assert!(model_has(&model, &got));
                    model.retain(|x| !x.py_eq(&got));
                }
                7 => {
                    if let Some((o, om)) = other {
                        match r.below(4) {
                            0 => {
                                live.update(&o);
                                for v in om {
                                    if !model_has(&model, &v) {
                                        model.push(v);
                                    }
                                }
                            }
                            1 => {
                                live.intersection_update(&o);
                                model.retain(|x| model_has(&om, x));
                            }
                            2 => {
                                live.difference_update(&o);
                                model.retain(|x| !model_has(&om, x));
                            }
                            _ => {
                                live.symmetric_difference_update(&o);
                                let mut next: Vec<Value> = model.iter().filter(|x| !model_has(&om, x)).cloned().collect();
                                next.extend(om.iter().filter(|x| !model_has(&model, x)).cloned());
                                model = next;
                            }
                        }
                    }
                }
                8 => {
                    if let Some((o, om)) = other {
                        let u = live.union(&o);
                        let i = live.intersection(&o);
                        let d = live.difference(&o);
                        let x = live.symmetric_difference(&o);
                        let mu: Vec<Value> = model.iter().cloned().chain(om.iter().filter(|v| !model_has(&model, v)).cloned()).collect();
                        set_model_eq(&u, &mu);
                        set_model_eq(&i, &model.iter().filter(|v| model_has(&om, v)).cloned().collect::<Vec<_>>());
                        set_model_eq(&d, &model.iter().filter(|v| !model_has(&om, v)).cloned().collect::<Vec<_>>());
                        assert_eq!(x.len(), mu.len() - i.len());
                        assert_eq!(live.is_subset(&u), true);
                    }
                }
                _ => {
                    let c = live.py_copy();
                    assert!(c == live);
                    live = c;
                }
            }
            set_model_eq(&live, &model);
        }
        for (s, m) in &snaps {
            set_model_eq(s, m);
        }
    }
}

// ---------------------------------------------------------------------------------------------
// str and records

#[test]
fn str_ropes_match_model() {
    let mut r = Rng(4);
    let pieces = ["a", "bc", "é", "€uro", "🥔", "xyz0123456789", ""];
    for _ in 0..SEQUENCES {
        let mut live = Str::empty();
        let mut model = String::new();
        let mut snaps: Vec<(Str, String)> = Vec::new();
        for _ in 0..OPS * 2 {
            if r.chance(20) {
                snaps.push((live.clone(), model.clone()));
            }
            let p = if r.chance(10) { "long chunk ".repeat(8) } else { pieces[r.below(pieces.len() as u64) as usize].to_string() };
            if r.chance(15) && !snaps.is_empty() && live.len() < 600 {
                // Concatenate a rope with a rope.
                let (s, m) = snaps[r.below(snaps.len() as u64) as usize].clone();
                live = Str::concat(&s, &live);
                model = m + &model;
            } else {
                live = Str::concat(&live, &Str::new(&p));
                model.push_str(&p);
            }
            let chars: Vec<char> = model.chars().collect();
            assert_eq!(live.len(), chars.len());
            if !chars.is_empty() && r.chance(30) {
                let i = r.range(-(chars.len() as i64), chars.len() as i64 - 1);
                let j = if i < 0 { i + chars.len() as i64 } else { i } as usize;
                assert_eq!(live.get(i).unwrap().as_str(), chars[j].to_string());
            }
            if r.chance(20) {
                let n = chars.len() as i64;
                let (a, b, st) = (r.range(-n - 1, n + 1), r.range(-n - 1, n + 1), [1, 2, -1, -3][r.below(4) as usize]);
                let ix = slice_indices(chars.len(), Some(a), Some(b), Some(st)).unwrap();
                let want: String = ix.iter().map(|k| chars[k]).collect();
                assert_eq!(live.slice(Some(a), Some(b), Some(st)).unwrap().as_str(), want);
            }
        }
        assert_eq!(live.as_str(), model);
        assert_eq!(live.py_hash(), Str::new(&model).py_hash());
        assert!(live == Str::new(&model));
        for (s, m) in &snaps {
            assert_eq!(s.as_str(), m);
        }
    }
}

#[test]
fn record_writes_copy() {
    let ty = RecordType::new("Point", &["x", "y"]);
    let mut p = Record::new(ty.clone(), vec![Value::Float(1.0), Value::list(vec![Value::Int(1)])]).unwrap();
    let snap = p.clone();
    p.set("x", Value::Float(2.0)).unwrap();
    if let Value::List(_) = p.get("y").unwrap() {
        let mut y = p.get("y").unwrap().clone();
        if let Value::List(l) = &mut y {
            l.append(Value::Int(2));
        }
        p.set("y", y).unwrap();
    }
    assert!(snap.get("x").unwrap().py_eq(&Value::Float(1.0)));
    assert_eq!(snap.get("y").unwrap().len().unwrap(), 1);
    assert_eq!(p.get("y").unwrap().len().unwrap(), 2);
    assert_eq!(p.get("z").unwrap_err().code, "R206");
    let q = Record::new(ty.clone(), vec![Value::Int(2), Value::list(vec![Value::Int(1), Value::Int(2)])]).unwrap();
    assert!(Value::Record(p.clone()).py_eq(&Value::Record(q)));
    // Unhashable field -> unhashable record; hashable record hashes like the field tuple.
    assert_eq!(Value::Record(p).py_hash().unwrap_err().code, "R206");
    let h = Record::new(ty, vec![Value::Int(1), Value::Int(2)]).unwrap();
    assert_eq!(Value::Record(h).py_hash().unwrap(), Value::tuple(vec![Value::Int(1), Value::Int(2)]).py_hash().unwrap());
}

#[test]
fn iteration_sees_a_snapshot() {
    let mut xs = Value::list(vec![Value::Int(1), Value::Int(2)]);
    let it = xs.iter().unwrap();
    if let Value::List(l) = &mut xs {
        l.append(Value::Int(3));
    }
    assert_eq!(it.count(), 2);
    let mut d = Dict::new();
    for i in 0..5 {
        d.insert(Value::Int(i), Value::Int(i)).unwrap();
    }
    let keys = Value::Dict(d.clone()).iter().unwrap();
    d.remove(&Value::Int(0)).unwrap();
    assert_eq!(keys.count(), 5);
    assert_eq!(d.items_iter().count(), 4);
}
