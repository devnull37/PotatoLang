//! CPython 3.13 differential coverage, driven by the independent Python fixture generator.
use ptl_rt::builtins::{self, CallResult, Runtime, host::MemoryHost, json};
use ptl_rt::{Dict, Func, FuncKind, RtResult, Value};
use std::collections::BTreeMap;
use std::process::Command;
fn field<'a>(d: &'a Dict, k: &str) -> &'a Value {
    d.index(&Value::str(k)).unwrap()
}
fn txt(v: &Value) -> &str {
    if let Value::Str(s) = v {
        s.as_str()
    } else {
        panic!("expected str: {v:?}")
    }
}
fn decode(v: &Value) -> Value {
    match v {
        Value::List(l) => Value::list(l.iter().map(decode).collect()),
        Value::Dict(d) => {
            for (marker, kind) in [("$tuple", 0), ("$set", 1), ("$func", 2), ("$range", 3)] {
                if let Some(x) = d.get(&Value::str(marker)).unwrap() {
                    return match kind {
                        0 => Value::tuple(x.iter().unwrap().map(|v| decode(&v)).collect()),
                        1 => Value::Set(
                            ptl_rt::Set::from_values(x.iter().unwrap().map(|v| decode(&v)))
                                .unwrap(),
                        ),
                        2 => Value::Func(Func::new(FuncKind::Builtin(0), txt(x), vec![])),
                        _ => {
                            let xs = x.iter().unwrap().collect::<Vec<_>>();
                            let int = |i: usize| {
                                if let Value::Int(n) = xs[i] {
                                    n
                                } else {
                                    panic!()
                                }
                            };
                            Value::Range(ptl_rt::Range::new(int(0), int(1), int(2)).unwrap())
                        }
                    };
                }
            }
            Value::Dict(Dict::from_pairs(d.iter().map(|(k, v)| (decode(k), decode(v)))).unwrap())
        }
        _ => v.clone(),
    }
}
#[test]
fn every_python_name_twenty_cases() {
    let script = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/r2_cases.py");
    let out = Command::new(std::env::var("R2_PYTHON").unwrap_or("python3".into()))
        .arg(script)
        .env("PYTHONHASHSEED", "0")
        .output()
        .expect("CPython is required for R2 acceptance");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let mut counts = BTreeMap::<String, usize>::new();
    let mut failures = Vec::new();
    for line in String::from_utf8(out.stdout).unwrap().lines() {
        let Value::Dict(d) = json::loads(line).unwrap() else {
            panic!()
        };
        let name = txt(field(&d, "name"));
        let receiver = txt(field(&d, "receiver"));
        let args = field(&d, "args")
            .iter()
            .unwrap()
            .map(|v| decode(&v))
            .collect::<Vec<_>>();
        let Value::Dict(kw) = field(&d, "kwargs") else {
            panic!()
        };
        let kwargs = kw
            .iter()
            .map(|(k, v)| (txt(k).to_owned(), decode(v)))
            .collect::<Vec<_>>();
        let mut runtime = Runtime::new(MemoryHost::new(txt(field(&d, "input"))), 0);
        let mut caller = |f: &Value, args: &[Value]| -> RtResult<Value> {
            let Value::Func(f) = f else {
                return Err(ptl_rt::Fault::wrong_type("not callable"));
            };
            let name = f.name().as_str();
            match name {
                "identity" => Ok(args[0].clone()),
                "negative" => ptl_rt::num::Number::from_value(&args[0])
                    .unwrap()
                    .neg()
                    .map(|n| n.into_value())
                    .map_err(|e| e.into_fault("callback", true)),
                "even" => Ok(Value::Bool(matches!(args[0],Value::Int(n) if n%2==0))),
                "add" => ptl_rt::num::Number::from_value(&args[0])
                    .unwrap()
                    .add(ptl_rt::num::Number::from_value(&args[1]).unwrap())
                    .map(|n| n.into_value())
                    .map_err(|e| e.into_fault("callback", true)),
                _ => match Runtime::new(MemoryHost::default(), 0).call(name, args, &[])? {
                    CallResult::Value(v) => Ok(v),
                    _ => panic!(),
                },
            }
        };
        let mut target = decode(field(&d, "target"));
        if let Some(seed) = d.get(&Value::str("seed")).unwrap() {
            let Value::Int(seed) = seed else { panic!() };
            runtime.rng.seed(*seed as u64);
        }
        let result = if name == "random.shuffle" {
            runtime.call_mut(name, &mut target, &args, &kwargs)
        } else if receiver.is_empty() {
            runtime.call_with(name, &args, &kwargs, &mut caller)
        } else {
            runtime
                .method_with(&mut target, name, &args, &kwargs, &mut caller)
                .map(CallResult::Value)
        };
        let key = if receiver.is_empty() {
            name.to_owned()
        } else {
            format!("{receiver}.{name}")
        };
        *counts.entry(key.clone()).or_default() += 1;
        let expected_fault = txt(field(&d, "fault"));
        let actual = match result {
            Ok(CallResult::Value(v)) => format!(
                "{}|{}|{}",
                ptl_rt::fmt::repr(&v),
                ptl_rt::fmt::repr(&target),
                runtime.host.output
            ),
            Ok(CallResult::Exit(n)) => format!("exit:{n}"),
            Err(e) => format!("fault:{}", e.code),
        };
        let expected = if !expected_fault.is_empty() {
            format!("fault:{expected_fault}")
        } else {
            txt(field(&d, "expected")).to_owned()
        };
        if actual != expected {
            failures.push(format!(
                "{key}: {line}\nexpected {expected}\nactual   {actual}"
            ));
        }
    }
    let extras = [
        "read_all",
        "read_lines",
        "read_file",
        "write_file",
        "parse_int",
        "parse_float",
        "fail",
        "clear",
        "draw potato",
        "potato",
        "potato_fact",
        "spud",
        "math.pi",
        "math.inf",
    ];
    for b in builtins::BUILTINS
        .iter()
        .filter(|b| b.owner == "R2" && !extras.contains(&b.name))
    {
        let key = if b.receiver.is_empty() {
            b.name.to_owned()
        } else {
            format!("{}.{}", b.receiver, b.name)
        };
        assert!(
            counts.get(&key).copied().unwrap_or(0) >= 20,
            "insufficient differential coverage for {key}"
        );
    }
    eprintln!(
        "R2: {} CPython cases across {} Python-named entries",
        counts.values().sum::<usize>(),
        counts.len()
    );
    assert!(
        failures.is_empty(),
        "{} mismatches:\n{}",
        failures.len(),
        failures
            .into_iter()
            .take(25)
            .collect::<Vec<_>>()
            .join("\n\n")
    );
}
