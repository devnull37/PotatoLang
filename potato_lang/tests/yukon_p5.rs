#![cfg(feature="jit")]
use potatolang::{jit::tier::Tiered, yukon, vm::yukon as compiler};
use ptl_rt::{
    builtins::{Runtime, host::MemoryHost},
    Value,
};
use ptl_vm::{Outcome, Vm};
#[allow(dead_code)]
#[path = "diag/json.rs"] mod json;

#[test]
fn public_race_runs_all_four_tiers() {
    let dir = std::env::temp_dir().join(format!("p5-race-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("hello.ptl");
    std::fs::write(&path, "print(\"hello\")\n").unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_potato"))
        .arg("race").arg(&path).arg("--json").output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
    let d = json::parse(std::str::from_utf8(&out.stdout).unwrap()).unwrap();
    assert_eq!(d.get("schema").unwrap().as_str(), Some("ptl.race/2"));
    let json::Json::Arr(rows) = d.get("results").unwrap() else { panic!("missing race rows"); };
    assert_eq!(rows.len(), 4);
    for row in rows {
        assert_eq!(row.get("available").unwrap(), &json::Json::Bool(true));
        assert_eq!(row.get("same_output").unwrap(), &json::Json::Bool(true));
        assert!(matches!(row.get("samples_ms"), Some(json::Json::Arr(xs)) if xs.len() == 7));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

fn run(src: &str, native: bool)
    ->
        (Result<i32, potatolang::error::Diag>, String,
        potatolang::jit::tier::Stats) {
    let c = yukon::check_typed_program(src, "p5.ptl");
    assert!(c.ok(),"{:?}",c.diags);
    let p = compiler::compile_hir(&c.hir, src, "p5.ptl").unwrap();
    let mut vm = Vm::new(&p);
    let tier = Tiered::new(&p, &c.hir);
    let stats = tier.stats.clone();
    if native { vm.native = Some(Box::new(tier)); }
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let r = vm.run(&mut rt).map_err(|e| compiler::diagnostic(e, src));
    let s = stats.borrow().clone();
    (r, rt.host.output, s)
}
#[test]
fn inferred_fib_tiers_up_during_the_first_call() {
    let s =
        "fn fib(n)\n    if n < 2\n        return n\n    end\n    return fib(n - 1) + fib(n - 2)\nend\nprint(fib(20))\n";
    let (r, out, stats) = run(s, true);
    assert!(r.is_ok());
    assert_eq!(out,"6765\n");
    assert_eq!(stats.cold_compiles,1);
    assert_eq!(stats.speed_compiles,1);
    assert_eq!(stats.native_calls,1);
}
#[test]
fn the_thousandth_call_triggers_speed_compilation() {
    let source = "fn add(x: int) -> int\n    return x + 1\nend\n";
    let checked = yukon::check_typed_program(source, "p5.ptl");
    assert!(checked.ok());
    let p = compiler::compile_hir(&checked.hir, source, "p5.ptl").unwrap();
    let id = p.functions.iter().position(|f| f.name == "fn add").unwrap() as u32;
    let mut vm = Vm::new(&p);
    let tier = Tiered::new(&p, &checked.hir);
    let stats = tier.stats.clone();
    vm.native = Some(Box::new(tier));
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    for _ in 0..999 {
        assert!(matches!(vm.call_entry(id, &[Value::Int(41)], &mut rt), Ok(Outcome::Value(Value::Int(42)))));
    }
    assert_eq!(stats.borrow().cold_compiles, 1);
    assert_eq!(stats.borrow().speed_compiles, 0);
    assert!(vm.call_entry(id, &[Value::Int(41)], &mut rt).is_ok());
    assert_eq!(stats.borrow().speed_compiles, 1);
    assert_eq!(stats.borrow().native_calls, 1000);
}
#[test]
fn lazy_unused_functions_and_default_keywords() {
    let s =
        "fn unused(x: int) -> int\n    return x * 8\nend\nfn add(x, y=2)\n    return x + y\nend\nprint(add(40))\nprint(add(y=3, x=39))\n";
    let (r, out, stats) = run(s, true);
    assert!(r.is_ok());
    assert_eq!(out,"42\n42\n");
    assert_eq!(stats.cold_compiles,1);
    assert_eq!(stats.native_calls,2);
}
#[test]
fn hello_does_not_compile() {
    let (r, out, s) = run("print(\"hello\")\n", true);
    assert!(r.is_ok());
    assert_eq!(out,"hello\n");
    assert_eq!(s.cold_compiles,0);
}
#[test]
fn permissive_floats_and_custom_depth_limits_use_the_vm() {
    for (source, permissive, max_depth) in [
        ("fn f(x: float) -> float\n    return x * x\nend\nprint(f(1e308))\n", true, 1000),
        ("fn f(n: int) -> int\n    if n == 0\n        return 0\n    end\n    return f(n - 1)\nend\nprint(f(20))\n", false, 5),
    ] {
        let checked = yukon::check_typed_program(source, "p5.ptl");
        assert!(checked.ok(), "{:?}", checked.diags);
        let p = compiler::compile_hir(&checked.hir, source, "p5.ptl").unwrap();
        let mut reference = Vm::new(&p);
        reference.allow_nonfinite = permissive;
        reference.max_depth = max_depth;
        let mut a = Runtime::new(MemoryHost::default(), 0);
        let wanted = reference.run(&mut a).map_err(|e| compiler::diagnostic(e, source));
        let mut vm = Vm::new(&p);
        vm.allow_nonfinite = permissive;
        vm.max_depth = max_depth;
        let mut tier = Tiered::new(&p, &checked.hir);
        tier.allow_nonfinite = permissive;
        let stats = tier.stats.clone();
        vm.native = Some(Box::new(tier));
        let mut b = Runtime::new(MemoryHost::default(), 0);
        assert_eq!(vm.run(&mut b).map_err(|e| compiler::diagnostic(e, source)), wanted);
        assert_eq!(b.host.output, a.host.output);
        assert_eq!(stats.borrow().native_calls, 0);
    }
}
#[test]
fn loop_threshold_and_continue() {
    let s =
        "fn loop(n)\n    var total = 0\n    for i in range(n)\n        if i % 2 == 0\n            continue\n        end\n        total += i\n    end\n    return total\nend\nprint(loop(12000))\nprint(loop(9))\n";
    let (r, out, stats) = run(s, true);
    assert!(r.is_ok());
    assert_eq!(out,"36000000\n16\n");
    assert_eq!(stats.speed_compiles,1);
}
#[test]
fn dynamic_and_unsupported_functions_fall_back() {
    let s =
        "fn echo(x)\n    return x\nend\nfn squares(xs)\n    return [x * x for x in xs]\nend\nprint(echo(3))\nprint(echo(\"s\"))\nprint(squares([1, 2, 3]))\n";
    let (r, out, stats) = run(s, true);
    assert!(r.is_ok());
    assert_eq!(out,"3\ns\n[1, 4, 9]\n");
    assert_eq!(stats.native_calls,1); // P6 lowers typed list comprehensions.
    assert!(!stats.fallback.is_empty());
}
#[test]
fn list_unpacking_falls_back_without_disabling_unrelated_native_functions() {
    let source = "fn split(s: str) -> int\n    let a, b = s.split()\n    return int(a) + int(b)\nend\nfn fast(x: int) -> int\n    return x + 1\nend\nprint(split(\"20 22\"))\nprint(fast(41))\n";
    let a = run(source, true);
    let b = run(source, false);
    assert_eq!((a.0, a.1), (b.0, b.1));
    assert_eq!(a.2.native_calls, 1);
    assert!(a.2.fallback.iter().any(|f| f.contains("list destructuring")));
}
#[test]
fn permissive_numeric_annotations_preserve_observable_integer_values() {
    for source in [
        "fn f(x: float) -> str\n    return str(x)\nend\nprint(f(3))\nprint(f(3.0))\n",
        "fn f(x: int) -> float\n    return x\nend\nprint(f(3))\n",
        "fn f(x: bool) -> float\n    if x\n        return 1\n    end\n    return 2.0\nend\nprint(f(True))\n",
        "fn f() -> list[float]\n    return [1, 2.0]\nend\nprint(f())\n",
        "fn f(xs: list[float]) -> list[float]\n    return xs\nend\nprint(f([1, 2.0]))\n",
        "fn f(x: bool) -> float\n    return 1 if x else 2.0\nend\nprint(f(True))\n",
        "fn f() -> str\n    var x: float = 1\n    let first = str(x)\n    x = 2.0\n    return first + str(x)\nend\nprint(f())\n",
        "fn inner(x: float) -> str\n    return str(x)\nend\nfn outer(x: int) -> str\n    return inner(x)\nend\nprint(outer(3))\nprint(inner(3.0))\n",
        "type P(x: float)\nfn f() -> P\n    return P(3)\nend\nprint(f())\n",
        "type P(x: float = 3)\nfn f() -> P\n    return P()\nend\nprint(f())\n",
        "fn f(x: int, y: float) -> bool\n    return x == y\nend\nprint(f(9007199254740993, 9007199254740992.0))\n",
        "fn f(x: int, y: float) -> float\n    return min(x, y)\nend\nprint(f(1, 2.0))\n",
        "fn f(xs: list[float]) -> float\n    return sum(xs)\nend\nprint(f([]))\nprint(f([1.0]))\n",
        "fn f(x: float = 3) -> str\n    return str(x)\nend\nfn g() -> str\n    return f()\nend\nprint(g())\n",
    ] {
        let a = run(source, true);
        let b = run(source, false);
        assert_eq!((a.0, a.1), (b.0, b.1), "{source}");
    }
}
#[test]
fn native_handles_and_lists_keep_value_semantics() {
    let s =
        "fn text(s: str) -> str\n    return s.upper() + str(7)\nend\nfn bump(var xs: list[int]) -> list[int]\n    xs[0] += 1\n    xs.append(9)\n    return xs\nend\nlet xs = [1, 2]\nprint(text(\"spud\"))\nprint(bump(xs))\nprint(xs)\n";
    let a = run(s, true);
    let b = run(s, false);
    assert_eq!((a.0,a.1),(b.0,b.1));
    assert_eq!(a.2.native_calls,2);
}
#[test]
fn faults_retain_exact_vm_diagnostics_and_effects_happen_once() {
    for s in
        ["fn fail(x: int) -> int\n    print(\"before\")\n    return 7 // x\nend\nprint(fail(0))\n",
                "fn inner(x: int) -> int\n    return x + 1\nend\nfn outer(x: int) -> int\n    print(random.random())\n    return inner(x)\nend\nprint(outer(9223372036854775807))\n",
                "fn bad(xs: list[int]) -> int\n    return xs[3]\nend\nprint(bad([1]))\n",
                "fn bad(s: str) -> int\n    print(\"before\")\n    return int(s)\nend\nprint(bad(\"x\"))\n",
                "fn bad(var xs: list[int]) -> int\n    xs.append(9)\n    let n = len(xs)\n    print(n)\n    let x = xs.pop()\n    return x // (n - 2)\nend\nprint(bad([1]))\n",
                "fn bad(x: int) -> int\n    let y = abs(x)\n    print(y)\n    return y // 0\nend\nprint(bad(-7))\n"]
        {
        let a = run(s, true);
        let b = run(s, false);
        assert!(a.0.is_err());
        assert_eq!(a.0,b.0,"{s}");
        assert_eq!(a.1,b.1,"{s}");
        assert_eq!(a.2.native_calls,1);
    }
}
#[test]
fn shared_runtime_rng_and_exit() {
    let s =
        "fn sample() -> float\n    return random.random()\nend\nfn stop()\n    print(sample())\n    exit(7)\nend\nprint(sample())\nstop()\nprint(\"unreachable\")\n";
    let a = run(s, true);
    let b = run(s, false);
    assert_eq!((a.0,a.1),(b.0,b.1));
}
#[test]
fn tensor_entry_contracts_are_fresh_per_call() {
    let src =
        "fn item(x: tensor[f32, (N)], y: tensor[f32, (N)]) -> tensor[f32, (N)]\n    return x\nend\n";
    let c = yukon::check_typed_program(src, "p5.ptl");
    assert!(c.ok(),"{:?}",c.diags);
    let p = compiler::compile_hir(&c.hir, src, "p5.ptl").unwrap();
    let id =
        p.functions.iter().position(|f| f.name == "fn item").unwrap() as u32;
    let mut vm = Vm::new(&p);
    vm.native = Some(Box::new(Tiered::new(&p, &c.hir)));
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    for n in [2, 3] {
        let v =
            Value::Tensor(ptl_rt::Tensor::new(ptl_tensor::Tensor::zeros(&[n])));
        assert!(matches!(vm.call_entry(id,&[v.clone(),v],&mut
        rt),Ok(Outcome::Value(Value::Tensor(t))) if t.raw().shape() == &[n]));
    }
    let a =
        Value::Tensor(ptl_rt::Tensor::new(ptl_tensor::Tensor::zeros(&[2])));
    let b =
        Value::Tensor(ptl_rt::Tensor::new(ptl_tensor::Tensor::zeros(&[3])));
    assert_eq!(vm.call_entry(id,&[a,b],&mut
    rt).unwrap_err().fault.code,"X400");
}

#[test]
fn direct_native_calls_execute_the_callee_shape_guards() {
    let src = "fn pair(x: tensor[f32, (N)], y: tensor[f32, (N)]) -> tensor[f32, (N)]\n    return x\nend\nfn outer(x: tensor[f32, (_)], y: tensor[f32, (_)]) -> tensor[f32, (_)]\n    return pair(x, y)\nend\n";
    let c = yukon::check_typed_program(src, "p5.ptl");
    assert!(c.ok(), "{:?}", c.diags);
    let p = compiler::compile_hir(&c.hir, src, "p5.ptl").unwrap();
    let id = p.functions.iter().position(|f| f.name == "fn outer").unwrap() as u32;
    let mut vm = Vm::new(&p);
    let tier = Tiered::new(&p, &c.hir);
    let stats = tier.stats.clone();
    vm.native = Some(Box::new(tier));
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let tensor = |n| Value::Tensor(ptl_rt::Tensor::new(ptl_tensor::Tensor::zeros(&[n])));
    assert!(vm.call_entry(id, &[tensor(2), tensor(2)], &mut rt).is_ok());
    let fault = vm.call_entry(id, &[tensor(2), tensor(3)], &mut rt).unwrap_err();
    assert_eq!(fault.fault.code, "X400");
    assert_eq!(fault.stack[0].symbol, "fn pair");
    assert_eq!(fault.stack[1].symbol, "fn outer");
    assert_eq!(stats.borrow().native_calls, 2);
}

#[test]
fn top_level_native_loop_faults_keep_the_module_environment() {
    let source="fn unrelated(x: int) -> int\n    return x + 1\nend\nvar i = 0\nvar total = 0\nwhile i < 2\n    print(i)\n    total += 7 // i\n    i += 1\nend\n";
    let checked=yukon::check_typed_program(source,"p5.ptl");
    assert!(checked.ok());
    let mut rt=Runtime::new(MemoryHost::default(),0);
    let native=potatolang::jit::tier::run(&checked.hir,source,"p5.ptl",&mut rt,false);
    let reference=run(source,false);
    assert_eq!(native,reference.0);
    assert_eq!(rt.host.output,reference.1);
}

#[test]
fn imported_functions_do_not_match_native_entries_by_name() {
    let dir=std::env::temp_dir().join(format!("p5-import-{}",std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("helper.ptl"),"fn same(x: int) -> int\n    return x + 2\nend\n").unwrap();
    let source="import helper\nfn same(x: int) -> int\n    return x + 1\nend\nprint(helper.same(40))\nprint(same(40))\n";
    let file=dir.join("main.ptl").to_string_lossy().into_owned();
    let checked=yukon::check_typed_program(source,&file);
    assert!(checked.ok(),"{:?}",checked.diags);
    let mut rt=Runtime::new(MemoryHost::default(),0);
    potatolang::jit::tier::run(&checked.hir,source,&file,&mut rt,false).unwrap();
    assert_eq!(rt.host.output,"42\n41\n");
    std::fs::remove_dir_all(dir).unwrap();
}
