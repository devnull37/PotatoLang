#![cfg(feature = "jit")]
use potatolang::{
    jit::{lower_checked, Lowered},
    yukon::check_typed_program,
};
use ptl_jit::{ir::Value, refinterp, Jit};

fn lower(src: &str) -> Lowered {
    let checked = check_typed_program(src, "p4.ptl");
    assert!(checked.ok(), "{src}\n{:#?}", checked.diags);
    let lowered = lower_checked(&checked).unwrap();
    assert!(lowered.fallback.is_empty(), "{:#?}", lowered.fallback);
    ptl_jit::verify(&lowered.module).unwrap();
    lowered
}
fn both(src: &str, name: &str, args: &[Value], want: Value) {
    let lowered = lower(src);
    assert!(lowered.hosts.is_empty(), "{:#?}", lowered.hosts);
    let mut jit = Jit::new();
    lowered.constants.configure(&mut jit, &lowered.module);
    let code = jit.compile(&lowered.module).unwrap();
    let got = code.call(name, args).unwrap();
    let reference = refinterp::run(&lowered.module, name, args).0.unwrap();
    assert!(got.same(&reference), "JIT {got:?}, IR {reference:?}");
    assert!(got.same(&want), "{name}: expected {want:?}, got {got:?}");
}
#[test]
fn inferred_functions_recursion_and_forward_calls() {
    both("fn go(n)\n    return fib(n)\nend\nfn fib(n)\n    if n < 2\n        return n\n    end\n    return fib(n - 1) + fib(n - 2)\nend\nprint(go(10))","go",&[Value::I64(10)],Value::I64(55));
    both("fn even(n: int) -> bool\n    if n == 0\n        return True\n    end\n    return odd(n - 1)\nend\nfn odd(n: int) -> bool\n    if n == 0\n        return False\n    end\n    return even(n - 1)\nend","even",&[Value::I64(12)],Value::Bool(true));
}
#[test]
fn python_arithmetic_and_promotion() {
    both(
        "fn f(x: int, y: int) -> tuple[int, int, float]\n    return x // y, x % y, x / y\nend",
        "f",
        &[Value::I64(-7), Value::I64(3)],
        Value::Rec(vec![Value::I64(-3), Value::I64(2), Value::F64(-7.0 / 3.0)]),
    );
    both(
        "fn f(x: int, y: float) -> float\n    return x * y + x / 2\nend",
        "f",
        &[Value::I64(3), Value::F64(2.5)],
        Value::F64(9.0),
    );
    both("fn f(x: int) -> tuple[int, float, int]\n    return x ** 3, x ** -2, (x << 2) ^ (~x & 7)\nend","f",&[Value::I64(2)],Value::Rec(vec![Value::I64(8),Value::F64(0.25),Value::I64(13)]));
    both("fn f(x: float) -> tuple[int, int, int]\n    return round(x), math.floor(x), math.ceil(x)\nend","f",&[Value::F64(2.5)],Value::Rec(vec![Value::I64(2),Value::I64(2),Value::I64(3)]));
    both(
        "fn f(x: int, y: float) -> bool\n    return x == y\nend",
        "f",
        &[Value::I64(9007199254740993), Value::F64(9007199254740992.0)],
        Value::Bool(false),
    );
}
#[test]
fn source_spans_and_faults_match_p3() {
    let src = "fn divide(n: int) -> int\n    return 3 // n\nend";
    let l = lower(src);
    let code = Jit::new().compile(&l.module).unwrap();
    let err = code.call_i64("divide", &[0]).unwrap_err();
    assert_eq!(err.runtime().unwrap().code(), "R201");
    assert_eq!(err.runtime().unwrap().line, 2);
    both(
        "fn f() -> float\n    return inf + 1.0\nend",
        "f",
        &[],
        Value::F64(f64::INFINITY),
    );
    let src = "fn f(x: float) -> float\n    return x * 10.0\nend";
    let l = lower(src);
    let code = Jit::new().compile(&l.module).unwrap();
    assert_eq!(
        code.call_f64("f", &[1e308])
            .unwrap_err()
            .runtime()
            .unwrap()
            .code(),
        "R202"
    );
}
#[test]
fn short_circuit_and_while_continue() {
    both(
        "fn f(n: int) -> bool\n    return n != 0 and 10 // n > 1\nend",
        "f",
        &[Value::I64(0)],
        Value::Bool(false),
    );
    both(
        "fn f(n: int) -> bool\n    return n == 0 or 10 // n > 1\nend",
        "f",
        &[Value::I64(0)],
        Value::Bool(true),
    );
    both(
        "fn f(n: int) -> int\n    return 3 if n == 0 else 10 // n\nend",
        "f",
        &[Value::I64(0)],
        Value::I64(3),
    );
    both("fn f() -> int\n    var n = 0\n    var s = 0\n    while n < 5 and s < 100\n        n += 1\n        if n == 3\n            continue\n        end\n        s += n\n    end\n    return s\nend","f",&[],Value::I64(12));
}
#[test]
fn comparison_chain_single_evaluation_and_lazy_rhs() {
    both("fn f() -> bool\n    var xs = [8, 2, 0]\n    return xs.pop() < xs.pop() < xs.pop() and len(xs) == 0\nend","f",&[],Value::Bool(true));
    both("fn f() -> bool\n    var xs = [8, 2, 4]\n    return xs.pop() < xs.pop() < xs.pop() or len(xs) == 1\nend","f",&[],Value::Bool(true));
    both(
        "fn f() -> bool\n    return 2 < 1 < 1 // 0\nend",
        "f",
        &[],
        Value::Bool(false),
    );
}
#[test]
fn keyword_order_and_defaults_evaluated_per_call() {
    both("fn combine(a: int, b: int = 7) -> int\n    return a * 10 + b\nend\nfn f() -> int\n    var xs = [1, 2]\n    return combine(b=xs.pop(), a=xs.pop()) + combine(3)\nend","f",&[],Value::I64(49));
}
#[test]
fn records_tuples_destructuring_and_field_places() {
    both("type Point(x: float, y: float = 2.0)\nfn f() -> tuple[Point, float]\n    var p = Point(y=4.0, x=3)\n    var q = p\n    q.x += 2.0\n    let a, b = 1.0, 2.0\n    var x, y = a, b\n    x, y = y, x\n    return p, q.x + x + y\nend","f",&[],Value::Rec(vec![Value::Rec(vec![Value::F64(3.0),Value::F64(4.0)]),Value::F64(8.0)]));
}
#[test]
fn lists_value_semantics_places_range_steps_and_snapshot_iteration() {
    both("fn f() -> list[int]\n    var xs = [1, 2, 3]\n    var ys = xs\n    ys[-1] = 9\n    ys.append(xs[0])\n    for i in range(3, 0, -1)\n        ys.append(i)\n    end\n    for x in xs\n        xs.append(x)\n        if x == 2\n            continue\n        end\n    end\n    return ys\nend","f",&[],Value::List(vec![1,2,9,1,3,2,1].into_iter().map(Value::I64).collect()));
    both("fn f() -> list[list[int]]\n    var xs = [[0] * 2] * 2\n    xs[1][0] = 8\n    xs[0].append(xs[1].pop())\n    return xs\nend","f",&[],Value::List(vec![Value::List(vec![Value::I64(0),Value::I64(0),Value::I64(0)]),Value::List(vec![Value::I64(8)])]));
}
#[test]
fn indexed_assignment_and_augassign_evaluation_order() {
    // Assignment evaluates RHS before its index; augmented assignment does the reverse.
    both("fn f() -> list[int]\n    var values = [10, 20]\n    var indexes = [1, 0]\n    values[indexes.pop()] = indexes.pop()\n    return values\nend","f",&[],Value::List(vec![Value::I64(10),Value::I64(0)]));
    both("fn f() -> list[int]\n    var values = [10, 20]\n    var indexes = [1, 0]\n    values[indexes.pop()] += indexes.pop()\n    return values\nend","f",&[],Value::List(vec![Value::I64(11),Value::I64(20)]));
}
#[test]
fn optionals_narrow_and_inject_at_typed_calls_and_returns() {
    both("fn f(x: int | None) -> int\n    if x is None\n        return 7\n    end\n    return x + 1\nend","f",&[Value::Opt(None)],Value::I64(7));
    both("fn f(x: int | None) -> int\n    if x is not None\n        return x + 1\n    else\n        return 0\n    end\nend","f",&[Value::Opt(Some(Box::new(Value::I64(2))))],Value::I64(3));
    both("fn f(x: int | None) -> int | None\n    if x is None\n        return None\n    end\n    return x + 1\nend\nfn go() -> int | None\n    return f(2)\nend","go",&[],Value::Opt(Some(Box::new(Value::I64(3)))));
}
#[test]
fn boundary_stubs_check_types_and_convert_values_once() {
    let l=lower("type P(x: float, y: int)\nfn f(p: P, xs: list[int], n: int | None) -> float\n    if n is None\n        return p.x + len(xs)\n    end\n    return p.x + n\nend");
    let p = ptl_rt::Value::Record(
        ptl_rt::Record::new(
            ptl_rt::RecordType::new("P", &["x", "y"]),
            vec![ptl_rt::Value::Int(2), ptl_rt::Value::Int(3)],
        )
        .unwrap(),
    );
    let e = l.entry("f").unwrap();
    let args = e
        .prepare(
            &l.module,
            &[
                p,
                ptl_rt::Value::list(vec![ptl_rt::Value::Int(5)]),
                ptl_rt::Value::None,
            ],
        )
        .unwrap();
    let code = Jit::new().compile(&l.module).unwrap();
    assert_eq!(code.call("f", args.values()).unwrap(), Value::F64(3.0));
    let err = e
        .prepare(
            &l.module,
            &[
                ptl_rt::Value::Int(0),
                ptl_rt::Value::list(vec![]),
                ptl_rt::Value::None,
            ],
        )
        .unwrap_err();
    assert!(err.reason.contains("R206") && err.reason.contains("p") && err.reason.contains("P"));
    assert_eq!(err.at.line, 2);
}
#[test]
fn boundaries_opaque_handles_and_result_ownership() {
    let l = lower("fn identity(s: str) -> str\n    return s\nend");
    let mut jit = Jit::new();
    l.constants.configure(&mut jit, &l.module);
    let code = jit.compile(&l.module).unwrap();
    let args = l
        .entry("identity")
        .unwrap()
        .prepare(&l.module, &[ptl_rt::Value::str("hello")])
        .unwrap();
    let value = code.call("identity", args.values()).unwrap();
    drop(args);
    let decoded =
        unsafe { potatolang::jit::boundary::take_result(&l.module, l.module.funcs[0].ret, value) };
    assert!(decoded.py_eq(&ptl_rt::Value::str("hello")));
    let l = lower("fn f() -> str\n    return \"constant\"\nend");
    let mut jit = Jit::new();
    l.constants.configure(&mut jit, &l.module);
    let code = jit.compile(&l.module).unwrap();
    let v = code.call("f", &[]).unwrap();
    let decoded =
        unsafe { potatolang::jit::boundary::take_result(&l.module, l.module.funcs[0].ret, v) };
    assert!(decoded.py_eq(&ptl_rt::Value::str("constant")));
}
#[test]
fn dynamic_fallback_propagates_and_keeps_unrelated_native_ids_valid() {
    let src="fn dynamic(x)\n    return str(x)\nend\nfn caller() -> int\n    return len(dynamic(1))\nend\nfn good(x: int) -> int\n    return x + 1\nend\nfn use_good() -> int\n    return good(3)\nend\nprint(dynamic(1), dynamic(\"x\"))";
    let c = check_typed_program(src, "p4.ptl");
    assert!(c.ok(), "{:#?}", c.diags);
    let l = lower_checked(&c).unwrap();
    assert_eq!(l.coverage(), (2, 4));
    assert_eq!(l.fallback.len(), 2);
    assert!(l.hosts.is_empty());
    let code = Jit::new().compile(&l.module).unwrap();
    assert_eq!(code.call_i64("use_good", &[]).unwrap(), 4);
}
#[test]
fn unsupported_callee_body_propagates_through_mutual_recursion() {
    let src="fn a(n: int) -> int\n    if n == 0\n        return 0\n    end\n    return b(n - 1)\nend\nfn b(n: int) -> int\n    assert n >= 0\n    return a(n)\nend\nfn c() -> int\n    return a(2)\nend\nfn unrelated() -> int\n    return 42\nend";
    let c = check_typed_program(src, "p4.ptl");
    assert!(c.ok(), "{:#?}", c.diags);
    let l = lower_checked(&c).unwrap();
    assert_eq!(l.coverage(), (1, 4));
    assert_eq!(
        Jit::new()
            .compile(&l.module)
            .unwrap()
            .call_i64("unrelated", &[])
            .unwrap(),
        42
    );
}
#[test]
fn runtime_imports_have_concrete_signatures_and_semantic_names() {
    let l = lower("fn f(s: str) -> int\n    return len(s.strip())\nend");
    assert_eq!(l.hosts.len(), 2);
    assert!(l.hosts.iter().any(|h| h.operation == "str.strip"));
    assert!(l.hosts.iter().any(|h| h.operation == "len"));
    for host in &l.module.hosts {
        assert!(host.name.starts_with("ptl_rt::"));
    }
}
#[test]
fn typed_perf_function_coverage() {
    let src = include_str!("yukon_p4/perf.ptl");
    let l = lower(src);
    let (native, total) = l.coverage();
    eprintln!("P4 typed perf: {native}/{total} functions lowered");
    assert!(total >= 16);
    assert!(native * 100 >= total * 90);
    let code = Jit::new().compile(&l.module).unwrap();
    assert_eq!(code.call_i64("fib", &[20]).unwrap(), 6765);
    assert_eq!(code.call_i64("loop3m", &[3_000_000]).unwrap(), 315);
}
#[test]
fn twenty_thousand_lines_lowering_acceptance() {
    let mut src = String::from("fn compile_big(n: int) -> int\n    var x = n\n");
    for _ in 0..19_996 {
        src.push_str("    x += 1\n");
    }
    src.push_str("    return x\nend\n");
    assert_eq!(src.lines().count(), 20_000);
    let c = check_typed_program(&src, "big.ptl");
    assert!(c.ok(), "{:#?}", c.diags);
    let mut runs = Vec::new();
    for _ in 0..7 {
        let t = std::time::Instant::now();
        let l = lower_checked(&c).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.;
        assert!(l.fallback.is_empty());
        runs.push(ms);
    }
    runs.sort_by(f64::total_cmp);
    eprintln!(
        "P4 20k-line lowering (including IR verification): best {:.3} ms, median {:.3} ms",
        runs[0], runs[3]
    );
    assert!(runs[0].is_finite()); // The pinned, standalone p4_measure run owns the 20 ms gate.
}
#[test]
fn generated_yukon_programs_match_r3_reference() {
    use potatolang::interp::yukon::{Interpreter, Options};
    use ptl_rt::builtins::host::MemoryHost;
    let mut seed = 0x594b4f4eu64;
    let mut src = String::new();
    let mut calls = Vec::new();
    for k in 0..256 {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let a = (seed >> 32) as i64 % 201 - 100;
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
        let b = ((seed >> 32) % 17 + 1) as i64;
        let op = ["//", "%", "+", "-", "*", "^", "&", "|"][k % 8];
        src.push_str(&format!("fn g{k}(a, b)\n    var x = a {op} b\n    for j in range(7)\n        if j == 3\n            continue\n        end\n        x += j\n    end\n    return x if a < b and b > 0 else x + 1\nend\n"));
        calls.push((format!("g{k}"), a, b));
    }
    for (name, a, b) in &calls {
        src.push_str(&format!("print({name}({a}, {b}))\n"));
    }
    let l = lower(&src);
    let code = Jit::new().compile(&l.module).unwrap();
    let mut native = String::new();
    for (name, a, b) in calls {
        native.push_str(&format!("{}\n", code.call_i64(&name, &[a, b]).unwrap()));
    }
    let mut interp = Interpreter::new(MemoryHost::default(), Options::default());
    interp.run(&src, "p4.ptl").unwrap();
    assert_eq!(native, interp.runtime.host.output);
}
#[test]
fn tensor_entry_guards_and_strided_descriptor_reads() {
    let src="fn f(x: tensor[f64, (B, 2)], y: tensor[f64, (B, 2)]) -> float\n    return x[0, 1] + y[1, 0]\nend";
    // This is a P4 unit test of an already typed HIR. F8 presently assigns tensor type
    // to scalar tensor indexing and emits a T300 before F9 refines the expression.
    // Construct the correct scalar return type explicitly until that dependency is fixed.
    let mut checked = check_typed_program(src, "p4.ptl");
    assert!(checked
        .diags
        .iter()
        .filter(|d| d.is_error())
        .all(|d| d.code == "T300"));
    for (binding, ty) in checked
        .hir
        .resolution
        .bindings
        .iter()
        .zip(&mut checked.hir.bindings)
    {
        if binding.name == "f" {
            if let potatolang::yukon::hir::Ty::Function(f) = ty {
                f.returns = potatolang::yukon::hir::Ty::Float;
            }
        }
    }
    let l = potatolang::jit::lower_hir(&checked.hir).unwrap();
    assert!(l.fallback.is_empty(), "{:#?}", l.fallback);
    let code = Jit::new().compile(&l.module).unwrap();
    let entry = l.entry("f").unwrap();
    let x = ptl_tensor::Tensor::from_vec(vec![1.0f64, 2.0, 3.0, 4.0], &[2, 2])
        .unwrap()
        .transpose(0, 1)
        .unwrap();
    let value = ptl_rt::Value::Tensor(ptl_rt::Tensor::new(x));
    let args = entry
        .prepare(&l.module, &[value.clone(), value.clone()])
        .unwrap();
    assert_eq!(code.call("f", args.values()).unwrap(), Value::F64(5.0));
    let y = ptl_rt::Value::Tensor(ptl_rt::Tensor::new(
        ptl_tensor::Tensor::from_vec(vec![0.0f64; 6], &[3, 2]).unwrap(),
    ));
    assert!(entry
        .prepare(&l.module, &[value, y])
        .unwrap_err()
        .reason
        .contains("X400"));
    let bad = ptl_rt::Value::Tensor(ptl_rt::Tensor::new(
        ptl_tensor::Tensor::from_vec(vec![0.0f32; 4], &[2, 2]).unwrap(),
    ));
    assert!(entry
        .prepare(&l.module, &[bad.clone(), bad])
        .unwrap_err()
        .reason
        .contains("X403"));
}
#[test]
fn none_fields_are_distinct_from_empty_tuples() {
    both(
        "type P(x: None)\nfn f() -> P\n    return P(None)\nend",
        "f",
        &[],
        Value::Rec(vec![Value::Rec(vec![])]),
    );
    both(
        "fn f() -> bool\n    return None is None\nend",
        "f",
        &[],
        Value::Bool(true),
    );
}
#[test]
fn builtin_aliases_and_immutable_globals() {
    both("let base = 7\nfn f(x: int) -> int\n    let twice = double\n    return twice(x) + base\nend\nfn double(x: int) -> int\n    return x * 2\nend","f",&[Value::I64(3)],Value::I64(13));
}
#[test]
fn shape_descriptors_products_paths_and_fresh_call_bindings() {
    use potatolang::yukon::shapes::{self, solver::Dimension as D};
    let src = "type Pair(a: tensor[f64, (B, 2)], b: tensor[f64, (B, 2)])\nfn f(p: Pair, x: tensor[f64, (N,)]) -> tensor[f64, (N,)]\n    return x\nend";
    let mut checked = check_typed_program(src, "p4.ptl");
    assert!(checked.ok(), "{:#?}", checked.diags);
    let scope = checked.hir.shapes.entry_guards[0].scope;
    // F9 supplies product descriptors for dependent layouts. Exercise one alongside record paths.
    let g = checked
        .hir
        .shapes
        .entry_guards
        .iter_mut()
        .find(|g| g.path.is_empty())
        .unwrap();
    g.expected.dims = Some(vec![D::Product(vec![D::Fixed(2), D::Symbol("K".into())])]);
    let l = potatolang::jit::lower_hir(&checked.hir).unwrap();
    assert!(l.fallback.is_empty());
    let entry = l.entry("f").unwrap();
    assert_eq!(entry.shape_guards.len(), 3);
    let tensor = |shape: &[usize]| {
        ptl_rt::Value::Tensor(ptl_rt::Tensor::new(
            ptl_tensor::Tensor::from_vec(vec![0.0f64; shape.iter().product()], shape).unwrap(),
        ))
    };
    let pair = |n, m| {
        ptl_rt::Value::Record(
            ptl_rt::Record::new(
                ptl_rt::RecordType::new("Pair", &["a", "b"]),
                vec![tensor(&[n, 2]), tensor(&[m, 2])],
            )
            .unwrap(),
        )
    };
    for (args, good) in [
        (vec![pair(2, 2), tensor(&[6])], true),
        (vec![pair(3, 3), tensor(&[8])], true),
        (vec![pair(2, 3), tensor(&[6])], false),
        (vec![pair(2, 2), tensor(&[5])], false),
    ] {
        assert_eq!(
            shapes::validate_entry(&checked.hir, scope, &args).is_ok(),
            good
        );
        assert_eq!(entry.prepare(&l.module, &args).is_ok(), good);
    }
}
#[test]
fn optional_guard_flow_merges_and_short_circuits() {
    both("fn f(x: int | None) -> int\n    if x is not None and x > 2\n        return x + 1\n    elif x is None\n        return 7\n    end\n    return x + 2\nend", "f", &[Value::Opt(None)], Value::I64(7));
    both(
        "fn f(x: int | None) -> int\n    return x + 1 if x is not None else 7\nend",
        "f",
        &[Value::Opt(Some(Box::new(Value::I64(2))))],
        Value::I64(3),
    );
    both("fn f(var x: int | None) -> int\n    if x is not None\n        x = None\n    end\n    if x is None\n        return 7\n    end\n    return x + 1\nend", "f", &[Value::Opt(Some(Box::new(Value::I64(2))))], Value::I64(7));
}
#[test]
fn rc_bearing_comparison_chain_has_definite_assignment() {
    both("fn f() -> bool\n    let a = [1, 2]\n    let b = [1, 2]\n    let c = [1, 3]\n    return a == b == c\nend", "f", &[], Value::Bool(false));
}
#[test]
fn resolved_module_names_respect_local_shadowing() {
    both(
        "type M(pi: float)\nfn f() -> float\n    let math = M(7.0)\n    return math.pi\nend",
        "f",
        &[],
        Value::F64(7.0),
    );
}
#[test]
fn dynamic_power_result_is_not_assumed_integer_from_its_operands() {
    let c = check_typed_program("fn f(x: int, n: int) -> int\n    return x ** n\nend\nfn g(x: int) -> int\n    return f(x, 2)\nend\nfn good(x: int) -> int\n    return x * 2\nend", "p4.ptl");
    assert!(c.ok(), "{:#?}", c.diags);
    let l = lower_checked(&c).unwrap();
    assert_eq!(l.coverage(), (1, 3));
    assert!(l
        .fallback
        .iter()
        .any(|f| f.name == "f" && f.error.reason.contains("dynamic arithmetic result")));
    assert!(l
        .fallback
        .iter()
        .any(|f| f.name == "g" && f.error.reason.contains("callee f")));
    assert_eq!(
        Jit::new()
            .compile(&l.module)
            .unwrap()
            .call_i64("good", &[3])
            .unwrap(),
        6
    );
}
