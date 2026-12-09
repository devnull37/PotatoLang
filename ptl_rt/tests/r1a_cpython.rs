//! R1a differential tests against CPython (`python3`, 3.12+ for the constant `hash(None)`):
//! - `hash(x)` for ints, floats, bools, None, tuples and ranges;
//! - set iteration order after random sequences of set operations.
//! Skipped (with a message) when `python3` is not installed.

use std::fmt::Write as _;
use std::process::Command;

use ptl_rt::value::Range;
use ptl_rt::{Dict, Set, Value};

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
}

fn python(script: &str) -> Option<String> {
    use std::io::Write;
    use std::process::Stdio;
    let child = Command::new("python3").arg("-").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return None,
        Err(e) => panic!("cannot start python3: {e}"),
    };
    let mut stdin = child.stdin.take().unwrap();
    let text = script.to_owned();
    let writer = std::thread::spawn(move || stdin.write_all(text.as_bytes()).unwrap());
    let out = child.wait_with_output().unwrap();
    writer.join().unwrap();
    assert!(out.status.success(), "python3 failed: {}", String::from_utf8_lossy(&out.stderr));
    Some(String::from_utf8(out.stdout).unwrap())
}

/// Python source for a value, and the same text as Python's `repr` prints it.
fn src(v: &Value) -> String {
    match v {
        Value::None => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Int(i) => i.to_string(),
        Value::Float(f) if f.is_infinite() => if *f > 0.0 { "inf" } else { "-inf" }.into(),
        Value::Float(f) if f.fract() == 0.0 && f.abs() < 1e15 => format!("{f:.1}"),
        Value::Float(f) => format!("{f:?}"),
        Value::Tuple(t) if t.len() == 1 => format!("({},)", src(&t.as_slice()[0])),
        Value::Tuple(t) => format!("({})", t.iter().map(src).collect::<Vec<_>>().join(", ")),
        Value::Range(r) => format!("range({}, {}, {})", r.start(), r.stop(), r.step()),
        _ => unreachable!(),
    }
}

fn set_repr(s: &Set) -> String {
    if s.is_empty() {
        return "set()".into();
    }
    format!("{{{}}}", s.iter().map(src).collect::<Vec<_>>().join(", "))
}

fn key(r: &mut Rng) -> Value {
    match r.below(10) {
        0..=2 => Value::Int(r.range(-10, 40)),
        3 => Value::Int(r.range(-20, 20) * 8),
        4 => Value::Int(r.range(-1000, 1000) * 1024),
        5 => Value::Int(r.next() as i64),
        6 => Value::Float(r.range(-20, 20) as f64 + 0.5),
        7 => Value::Float(r.range(-5, 30) as f64),
        8 => Value::tuple(vec![Value::Int(r.range(0, 4)), Value::Int(r.range(-2, 2))]),
        _ => [Value::Bool(true), Value::Bool(false), Value::None][r.below(3) as usize].clone(),
    }
}

#[test]
fn hashes_match_cpython() {
    let mut r = Rng(11);
    let mut vals: Vec<Value> = vec![
        Value::Int(i64::MIN),
        Value::Int(i64::MAX),
        Value::Int(-1),
        Value::Int((1 << 61) - 1),
        Value::Int(1 << 61),
        Value::Float(f64::INFINITY),
        Value::Float(f64::NEG_INFINITY),
        Value::Float(-0.0),
        Value::Float(5e-324),
        Value::Float(1.7976931348623157e308),
        Value::Float(-1.0),
        Value::None,
        Value::Bool(true),
        Value::tuple(vec![]),
        Value::tuple(vec![Value::tuple(vec![Value::Int(1)]), Value::None]),
    ];
    for _ in 0..3000 {
        let v = match r.below(4) {
            0 => Value::Int(r.next() as i64),
            1 => {
                let f = f64::from_bits(r.next());
                if f.is_nan() { Value::Float(0.25) } else { Value::Float(f) }
            }
            2 => Value::Float((r.next() as i64 >> r.below(64)) as f64 / (1u64 << r.below(60)) as f64),
            _ => Value::tuple((0..r.below(4)).map(|_| key(&mut r)).collect()),
        };
        vals.push(v);
    }
    for _ in 0..300 {
        let (a, b, c) = (r.range(-50, 50), r.range(-50, 50), [1, 2, 3, -1, -7][r.below(5) as usize]);
        vals.push(Value::Range(Range::new(a, b, c).unwrap()));
    }
    // Floats travel as bit patterns so no text round trip is involved.
    let mut script = String::from("import struct\ninf = float('inf')\ndef f(h): return struct.unpack('<d', bytes.fromhex(h))[0]\n");
    let lit = |v: &Value| -> String {
        fn go(v: &Value) -> String {
            match v {
                Value::Float(x) => format!("f('{}')", x.to_bits().to_le_bytes().iter().map(|b| format!("{b:02x}")).collect::<String>()),
                Value::Tuple(t) if t.len() == 1 => format!("({},)", go(&t.as_slice()[0])),
                Value::Tuple(t) => format!("({})", t.iter().map(go).collect::<Vec<_>>().join(", ")),
                other => src(other),
            }
        }
        go(v)
    };
    for v in &vals {
        writeln!(script, "print(hash({}))", lit(v)).unwrap();
    }
    let Some(out) = python(&script) else {
        eprintln!("python3 not found: skipped");
        return;
    };
    for (v, line) in vals.iter().zip(out.lines()) {
        assert_eq!(v.py_hash().unwrap().to_string(), line, "hash of {}", src(v));
    }
    assert_eq!(out.lines().count(), vals.len());
    eprintln!("compared {} hashes with CPython", vals.len());
}

/// One random program over sets `s0..s3`; every step prints `s<i>` in both languages.
#[test]
fn set_order_matches_cpython() {
    let seed = std::env::var("R1A_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(12);
    let mut r = Rng(seed);
    let mut script = String::from("inf = float('inf')\n");
    let mut want = String::new();
    for prog in 0..300 {
        let mut sets: Vec<Set> = vec![Set::new(), Set::new(), Set::new(), Set::new()];
        script.push_str("s0, s1, s2, s3 = set(), set(), set(), set()\n");
        let steps = 10 + r.below(40);
        for _ in 0..steps {
            let i = r.below(4) as usize;
            let j = r.below(4) as usize;
            let k = r.below(4) as usize;
            let op = r.below(17);
            let line = match op {
                0..=4 => {
                    let n = { let big = r.below(4) == 0; 1 + r.below(if big { 60 } else { 6 }) };
                    let mut s = String::new();
                    for _ in 0..n {
                        let v = key(&mut r);
                        write!(s, "s{i}.add({}); ", src(&v)).unwrap();
                        sets[i].add(v).unwrap();
                    }
                    s
                }
                5 | 6 => {
                    let n = 1 + r.below(8);
                    let mut s = String::new();
                    for _ in 0..n {
                        // Discard something that is likely present.
                        let v = if sets[i].is_empty() || r.below(3) == 0 {
                            key(&mut r)
                        } else {
                            let items: Vec<Value> = sets[i].iter().cloned().collect();
                            items[r.below(items.len() as u64) as usize].clone()
                        };
                        write!(s, "s{i}.discard({}); ", src(&v)).unwrap();
                        sets[i].discard(&v).unwrap();
                    }
                    s
                }
                7 => {
                    let items: Vec<Value> = (0..r.below(20)).map(|_| key(&mut r)).collect();
                    let l = items.iter().map(src).collect::<Vec<_>>().join(", ");
                    if r.below(2) == 0 && !l.is_empty() {
                        // A display of constants.
                        sets[i] = Set::from_literal(items, true).unwrap();
                        format!("s{i} = {{{l}}}")
                    } else if r.below(2) == 0 && !l.is_empty() {
                        // A display of non-constants: items come from a list at run time.
                        let n = items.len();
                        sets[i] = Set::from_literal(items, false).unwrap();
                        let names = (0..n).map(|q| format!("t[{q}]")).collect::<Vec<_>>().join(", ");
                        format!("t = [{l}]; s{i} = {{{names}}}")
                    } else {
                        sets[i] = Set::from_values(items).unwrap();
                        format!("s{i} = set([{l}])")
                    }
                }
                8 => {
                    let mut d = Dict::new();
                    let mut l = Vec::new();
                    for _ in 0..r.below(20) {
                        let v = key(&mut r);
                        l.push(format!("{}: 0", src(&v)));
                        d.insert(v, Value::Int(0)).unwrap();
                    }
                    sets[i] = Set::from_dict_keys(&d);
                    format!("s{i} = set({{{}}})", l.join(", "))
                }
                9 => {
                    sets[i] = sets[j].union(&sets[k]);
                    format!("s{i} = s{j} | s{k}")
                }
                10 => {
                    sets[i] = sets[j].intersection(&sets[k]);
                    format!("s{i} = s{j} & s{k}")
                }
                11 => {
                    sets[i] = sets[j].difference(&sets[k]);
                    format!("s{i} = s{j} - s{k}")
                }
                12 => {
                    sets[i] = sets[j].symmetric_difference(&sets[k]);
                    format!("s{i} = s{j} ^ s{k}")
                }
                13 => {
                    let o = sets[j].clone();
                    match r.below(4) {
                        0 => {
                            sets[i].update(&o);
                            format!("s{i} |= s{j}")
                        }
                        1 => {
                            sets[i].intersection_update(&o);
                            format!("s{i} &= s{j}")
                        }
                        2 => {
                            sets[i].difference_update(&o);
                            format!("s{i} -= s{j}")
                        }
                        _ => {
                            sets[i].symmetric_difference_update(&o);
                            format!("s{i} ^= s{j}")
                        }
                    }
                }
                14 => {
                    sets[i] = sets[j].py_copy();
                    format!("s{i} = s{j}.copy()")
                }
                15 => {
                    let items: Vec<Value> = (0..r.below(12)).map(|_| key(&mut r)).collect();
                    let l = items.iter().map(src).collect::<Vec<_>>().join(", ");
                    let m = r.below(4);
                    let res = match m {
                        0 => sets[j].union_iter(items),
                        1 => sets[j].intersection_iter(items),
                        2 => sets[j].difference_iter(items),
                        _ => sets[j].symmetric_difference_iter(items),
                    };
                    sets[i] = res.unwrap();
                    let name = ["union", "intersection", "difference", "symmetric_difference"][m as usize];
                    format!("s{i} = s{j}.{name}([{l}])")
                }
                _ => {
                    if sets[i].is_empty() {
                        sets[i].clear();
                        format!("s{i}.clear()")
                    } else {
                        let v = sets[i].pop().unwrap();
                        writeln!(want, "{}", src(&v)).unwrap();
                        format!("print(repr(s{i}.pop()))")
                    }
                }
            };
            script.push_str(&line);
            script.push('\n');
            writeln!(script, "print(s{i})").unwrap();
            writeln!(want, "{}", set_repr(&sets[i])).unwrap();
        }
        writeln!(script, "print('end {prog}')").unwrap();
        writeln!(want, "end {prog}").unwrap();
    }
    let Some(got) = python(&script) else {
        eprintln!("python3 not found: skipped");
        return;
    };
    for (n, (py, rt)) in got.lines().zip(want.lines()).enumerate() {
        if py != rt {
            let path = std::env::temp_dir().join("r1a_set_order.py");
            std::fs::write(&path, &script).unwrap();
            panic!("output line {}: python {py}\n                 ptl_rt {rt}\nscript: {}", n + 1, path.display());
        }
    }
    assert_eq!(got.lines().count(), want.lines().count());
    eprintln!("compared {} lines of set output with CPython", want.lines().count());
}
