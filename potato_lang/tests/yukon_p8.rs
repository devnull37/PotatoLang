//! Native executable parity exercises the public CLI and the linked runtime, not just IR values.
#![cfg(feature = "jit")]
use std::{path::PathBuf, process::Command};
fn scratch(name: &str) -> PathBuf {
    let root=std::env::var_os("TMPDIR").map(PathBuf::from).unwrap_or_else(||PathBuf::from(env!("CARGO_TARGET_TMPDIR")));
    let path=root.join(format!("p8-{name}-{}",std::process::id())); std::fs::create_dir_all(&path).unwrap(); path
}
fn parity(source: &str, name: &str) {
    let dir=scratch(name);let input=dir.join("source.ptl");let binary=dir.join("program");std::fs::write(&input,source).unwrap();
    let potato=env!("CARGO_BIN_EXE_potato");
    let libdir=std::env::current_exe().unwrap().parent().unwrap().to_path_buf();
    let runtime=std::fs::read_dir(libdir).unwrap().flatten().map(|e|e.path()).filter(|p|p.file_name().is_some_and(|n|n.to_string_lossy().starts_with("libpotatolang-")&&n.to_string_lossy().ends_with(".a"))).max_by_key(|p|std::fs::metadata(p).unwrap().modified().unwrap()).unwrap();
    let baked=Command::new("nice").env("PTL_AOT_RUNTIME",runtime).args(["-n","10",potato,"bake"]).arg(&input).args(["--to","exe","--json","--format","detailed","-o"]).arg(&binary).output().unwrap();
    assert!(baked.status.success() || baked.status.code()==Some(1),"{}",String::from_utf8_lossy(&baked.stderr));
    let vm=Command::new("nice").args(["-n","10",potato,"run"]).arg(&input).args(["--tier","vm","--json","--format","detailed"]).output().unwrap();
    let aot=if baked.status.success(){Command::new("nice").args(["-n","10"]).arg(&binary).arg("--json").output().unwrap()}else{baked};
    // Run envelopes differ in timing/tier; stdout/exit/full detailed errors must match.
    fn payload(raw: &[u8]) -> Vec<ptl_rt::Value> {
        let text=std::str::from_utf8(raw).unwrap();
        let value=ptl_rt::builtins::json::loads(text).unwrap_or_else(|e|panic!("{e:?}: {text}"));
        ["exit","stdout","error"].iter().map(|key|value.get_item(&ptl_rt::Value::str(key)).unwrap_or(ptl_rt::Value::None)).collect()
    }
    assert_eq!(vm.status.code(),aot.status.code(),"{source}");
    assert_eq!(payload(&vm.stdout),payload(&aot.stdout),"{source}");
    std::fs::remove_dir_all(dir).unwrap();
}
fn has_read_checks(code:&str)->bool {
    code.lines().any(|line|line.contains("data[")&&(line.contains("index_at(c,")||line.contains("index_positive(c,")))
}
#[test]
fn typed_records_lists_copies_and_inference() {
    parity("type Point(x: int, y: int)\nfn work(n)\n    var xs = [0] * n\n    for i in range(n)\n        let p = Point(i, i * 2)\n        xs[i] = p.x + p.y\n    end\n    let saved = xs\n    xs[0] = 99\n    xs.append(7)\n    let sorted_xs = sorted(xs)\n    print(saved, sorted_xs)\n    return xs[-1]\nend\nprint(work(5))\n", "typed");
}
#[test]
fn checked_faults_replay_effects_once() {
    for (k,tail) in ["9223372036854775807 + n","10 // (n - 1)","[1, 2][n + 8]","1e308 * 10.0"].iter().enumerate() {
        parity(&format!("fn work(n: int)\n    print(\"once\")\n    return {tail}\nend\nprint(work(1))\n"),&format!("fault{k}"));
    }
}

#[test]
fn deferred_faults_survive_discarded_values_and_effect_boundaries() {
    for (k,source) in [
        "fn f(n: int) -> int\n    var x = n + 1\n    x = 0\n    return x\nend\nprint(f(9223372036854775807))\n",
        "fn f(x: float) -> int\n    let unused = x * 10.0\n    return 0\nend\nprint(f(1e308))\n",
        "fn f(x: float) -> int\n    var unused = x * 10.0\n    unused = 0.0\n    return 0\nend\nprint(f(1e308))\n",
        "fn f(x: float) -> float\n    let bad = x * 10.0\n    return 1.0 / bad\nend\nprint(f(1e308))\n",
        "fn sink(x: float) -> int\n    print(\"must not print\")\n    return 0\nend\nfn f(x: float) -> int\n    let bad = x * 10.0\n    return sink(bad)\nend\nprint(f(1e308))\n",
        "fn f(n: int) -> int\n    var x = 9223372036854775807\n    for i in range(n)\n        x += 1\n        print(\"must not print\")\n    end\n    return x\nend\nprint(f(2))\n",
        "fn ignore(x: float) -> int\n    return 0\nend\nfn f(x: float) -> int\n    return ignore(x * 10.0)\nend\nprint(f(1e308))\n",
        "fn f(n: int) -> int\n    var x = 9223372036854775807\n    while x > 0\n        x *= n\n    end\n    return x\nend\nprint(f(2))\n",
        "fn f(x: float) -> float\n    while x > 0.0\n        x *= 10.0\n    end\n    return x\nend\nprint(f(1e308))\n",
        "fn f(x: float) -> int\n    if x * 10.0 > 0.0\n        return 0\n    else\n        return 0\n    end\nend\nprint(f(1e308))\n",
        "fn f(x: float) -> int\n    for i in range(3)\n        let flag = x * 10.0 > 0.0\n        if flag\n            pass\n        end\n    end\n    return 0\nend\nprint(f(1e308))\n",
        "fn f(x: float) -> float\n    return x * 10.0\nend\nlet unused = f(1e308)\nprint(\"must not print\")\n",
        "fn f(x: float) -> int\n    var y = x\n    for i in range(3)\n        y *= 10.0\n        y = 0.0\n    end\n    return 0\nend\nprint(f(1e308))\n",
    ].iter().enumerate() { parity(source,&format!("deferred{k}")); }
}

#[test]
fn borrowed_parameters_and_moves_preserve_aliases() {
    parity("fn read(xs, n: int) -> int\n    if n == 0\n        return xs[0]\n    end\n    return read(xs, n - 1)\nend\nfn change(xs)\n    xs[0] = 9\n    return xs\nend\nfn work()\n    let xs = [1, 2]\n    let saved = xs\n    let changed = change(xs)\n    print(read(xs, 3), saved, changed)\n    return saved\nend\nprint(work())\n", "borrow-move");
}

#[test]
fn affine_reductions_preserve_last_iteration_and_checked_edges() {
    for n in [0,1,4,100] {
        parity(&format!("type Point(x: int, y: int)\nfn work(n: int) -> int\n    var total = 5\n    for i in range(n)\n        let before = total\n        let p = Point(i, 2 * i - 3)\n        total += p.x + p.y\n    end\n    if n > 0\n        print(i, before, p.x, p.y)\n    end\n    return total\nend\nprint(work({n}))\n"),&format!("affine{n}"));
    }
    parity("fn work(n: int) -> int\n    var s = 0\n    for i in range(n)\n        s += i * 9223372036854775807\n    end\n    return s\nend\nprint(work(3))\n", "affine-overflow");
    parity("fn fib(n: int) -> int\n    var a = 0\n    var b = 1\n    for i in range(n)\n        let next = a + b\n        a = b\n        b = next\n    end\n    return a\nend\nprint(fib(20), fib(90))\n", "affine-carried-fib");
    parity("fn work(n: int) -> int\n    var s = 0\n    var value = 1\n    for i in range(n)\n        s += value\n        value += 1\n    end\n    return s\nend\nprint(work(10))\n", "affine-carried-value");
}

#[test]
fn guarded_ranges_keep_large_negative_and_changed_values_checked() {
    for n in [-3,0,2,1000000001,i64::MAX] {
        parity(&format!("fn f(n: int) -> int\n    return n * 7 + 2\nend\nprint(f({n}))\n"),&format!("guard{n}"));
    }
    parity("fn f(n: int) -> int\n    var xs = [1, 2]\n    for i in range(n)\n        xs = [9, 8, 7, 6, 5]\n    end\n    return xs[4]\nend\nprint(f(0))\n", "guard-empty-list");
    parity("fn f(n: int) -> int\n    var total = 0\n    for i in range(3)\n        total = n\n    end\n    return total * 7\nend\nprint(f(9223372036854775807))\n", "guard-loop-exit");
}
#[test]
fn dynamic_functions_and_tensor_kernels_use_runtime() {
    parity("fn work(x: Any)\n    return str(x) + \"!\"\nend\nprint(work(3), work(\"hello\"))\nprint({\"x\": [1, 2]})\n", "dynamic");
    parity("fn f() -> list[str]\n    return [\"hi\", \"hi\", \"bye\"]\nend\nprint(f(), [[1, 2], [3]])\n", "opaque-lists");
    parity("let t = time.perf_counter()\nprint(time.time() > 0.0, time.perf_counter() >= t)\n", "clocks");
    parity("print(random.randint(1, 100))\nvar xs = [1, 2, 3, 4]\nlet saved = xs\nrandom.shuffle(xs)\nprint(saved, xs, random.sample(xs, 2))\n", "shuffle");
    parity("fn work(n: int) -> float\n    let x = ones((n, n), dtype=f64)\n    let y = x @ x\n    return sum(y)\nend\nprint(work(3))\n", "tensor");
}
#[test]
fn negative_ranges_continue_and_changed_index_keep_checks() {
    parity("fn work(n: int) -> int\n    var total = 0\n    for i in range(n, -1, -2)\n        if i % 3 == 0\n            continue\n        end\n        total += i\n    end\n    return total\nend\nprint(work(10))\n", "ranges");
    parity("fn work() -> int\n    let xs = [1, 2]\n    var k = 0\n    for i in range(len(xs))\n        k += 5\n        print(xs[k])\n    end\n    return 0\nend\nprint(work())\n", "bounds");
}

#[test]
fn scalar_edges_optionals_and_binary_strings_match_vm() {
    parity("fn f(x: int, y: float) -> bool\n    return x == y\nend\nprint(f(9007199254740993, 9007199254740992.0))\nfn quotient(a: int, b: int) -> float\n    return a / b\nend\nprint(quotient(9007199254740993, 3))\nfn text() -> str\n    return \"a\\x00é\"\nend\nprint(text(), len(text()))\n", "edges");
    parity("fn f(n: int) -> int | None\n    if n < 0\n        return None\n    end\n    return n\nend\nprint(f(-1), f(3))\n", "optional");
    parity("fn f(x: float) -> float\n    return x // inf\nend\nprint(f(-1.0), f(1.0))\n", "infinite");
    parity("fn f(n: int) -> int\n    return -9223372036854775808 % n\nend\nprint(f(-1))\n", "mod-min");
}
#[test]
fn nested_layouts_and_mutating_methods_preserve_value_semantics() {
    parity("type Inner(flag: bool, number: int)\ntype Outer(flag: bool, inner: Inner)\nfn f() -> int\n    let xs = [Outer(True, Inner(False, 7)), Outer(False, Inner(True, 8))]\n    return xs[0].inner.number + xs[1].inner.number\nend\nprint(f())\n", "nested-layout");
    // Equal total size can still hide different nested C field offsets.
    parity("type Inner(number: int, flag: bool)\ntype Outer(inner: Inner, a: bool, b: bool, c: bool, d: bool, e: bool, f: bool, g: bool, h: bool)\nfn f() -> bool\n    let xs = [Outer(Inner(7, False), True, False, True, False, True, False, True, False)]\n    return xs[0].a and not xs[0].h\nend\nprint(f())\n", "nested-offsets");
    parity("type Node(value: int, children: list[Node])\nlet leaf = Node(7, [])\nprint(leaf.value, [leaf][0].value)\n", "recursive-record");
    parity("fn f() -> list[int]\n    var xs = [1, 2, 3]\n    let saved = xs\n    xs.reverse()\n    print(saved)\n    return xs\nend\nprint(f())\n", "reverse");
}

#[test]
fn lifted_module_preserves_logical_call_depth() {
    for n in [998,999,1000] {
        parity(&format!("fn dive(n: int) -> int\n    if n == 0\n        return 0\n    end\n    return dive(n - 1)\nend\nprint(dive({n}))\n"),&format!("depth{n}"));
    }
}

#[test]
fn proven_range_reads_omit_checks_and_unknown_reads_keep_them() {
    let safe="fn total(xs: list[int]) -> int\n    var s = 0\n    for i in range(0, len(xs), 1)\n        s += xs[i]\n    end\n    return s\nend\nprint(total([1, 2, 3]))\n";
    let c=potatolang::backends::c::emit(safe,"proof.ptl").unwrap();
    assert!(!has_read_checks(&c.code),"{}",c.code);
    parity(safe,"proof");
    let unknown="fn read(xs: list[int], i: int) -> int\n    return xs[i]\nend\nprint(read([3], 8))\n";
    let c=potatolang::backends::c::emit(unknown,"unknown.ptl").unwrap();
    assert!(has_read_checks(&c.code));
    parity(unknown,"unknown");
}

#[test]
fn empty_loops_and_conditional_bindings_retain_runtime_guards() {
    parity("fn f(n: int) -> int\n    for i in range(n)\n        let x = i\n    end\n    return i\nend\nprint(f(0))\n", "empty-loop");
    parity("fn f(flag: bool) -> int\n    if flag\n        var x = 3\n    end\n    return x\nend\nprint(f(False))\n", "conditional");
    parity("fn f(flag: bool) -> int\n    if flag\n        return 3\n    end\nend\nprint(f(False))\n", "fallthrough");
}

#[test]
fn reassigned_aliases_lengths_and_starts_keep_bounds_checks() {
    let tails=[
        "for i in range(0, len(xs), 1)\n        var k = i\n        k = 9\n        print(xs[k])\n    end",
        "var n = len(xs)\n    n = 9\n    for i in range(0, n, 1)\n        print(xs[i])\n    end",
        "var start = 0\n    start = -1\n    for i in range(start, len(xs), 1)\n        print(xs[i])\n    end",
        "var start = 0\n    for round in range(2)\n        for i in range(start, len(xs), 1)\n            print(xs[i])\n        end\n        start = -1\n    end",
        "var start = 0\n    var rounds = 0\n    while rounds < 2\n        for i in range(start, len(xs), 1)\n            print(xs[i])\n        end\n        start = -1\n        rounds += 1\n    end",
        "let saved = xs\n    xs = []\n    for i in range(0, len(saved), 1)\n        print(xs[i])\n    end",
    ];
    for(k,tail)in tails.iter().enumerate(){
        let source=format!("fn f() -> int\n    var xs = [1, 2]\n    {tail}\n    return 0\nend\nprint(f())\n");
        let c=potatolang::backends::c::emit(&source,"alias.ptl").unwrap();
        assert!(c.native.iter().any(|name|name=="f"));
        assert!(has_read_checks(&c.code));
        parity(&source,&format!("alias{k}"));
    }
}

// ---- P8c: stack arrays, lazy finite checks, unchecked returns, accumulators, depth-bounded recursion ----

#[test]
fn p8c_fixed_arrays_use_plain_storage_and_keep_semantics() {
    let source="fn f(n: int) -> float\n    var x = [1.0, 2.0, 3.0]\n    var v = [0.0] * 3\n    for k in range(n)\n        for i in range(3)\n            v[i] = v[i] + x[i] * 0.5\n            x[i] = x[i] + v[i]\n        end\n    end\n    return x[0] + x[1] + x[2] + len(v)\nend\nprint(f(4))\n";
    let c=potatolang::backends::c::emit(source,"arrays.ptl").unwrap();
    assert!(c.native.iter().any(|name|name=="f"));
    assert!(c.code.contains("[3]={0};"),"promoted arrays should be plain C arrays");
    parity(source,"p8c-arrays");
    // Escaping, aliased, grown or passed arrays must keep list semantics.
    for (k,src) in [
        "fn f() -> int\n    var xs = [1, 2, 3]\n    let ys = xs\n    xs[0] = 9\n    return ys[0] + xs[0]\nend\nprint(f())\n",
        "fn g(xs: list[int]) -> int\n    return xs[0]\nend\nfn f() -> int\n    var xs = [1, 2, 3]\n    xs[0] = 5\n    return g(xs)\nend\nprint(f())\n",
        "fn f() -> int\n    var xs = [1, 2, 3]\n    xs.append(4)\n    return len(xs)\nend\nprint(f())\n",
        "fn f(i: int) -> int\n    var xs = [1, 2, 3]\n    return xs[i]\nend\nprint(f(7))\n",
        "fn f(i: int) -> int\n    var xs = [1, 2, 3]\n    return xs[i]\nend\nprint(f(-1))\n",
        "fn f(i: int) -> int\n    var xs = [1, 2, 3]\n    xs[i] = 4\n    return xs[0]\nend\nprint(f(3))\n",
    ].iter().enumerate() { parity(src,&format!("p8c-array-escape{k}")); }
}

#[test]
fn p8c_lazy_float_checks_never_lose_a_fault() {
    for (k,source) in [
        // lazy local, dead value, branch-conditional read, call in the window, discarded call result
        "fn f(a: float) -> float\n    let dx = a * 1e308 * 10.0\n    let y = 5.0\n    return y\nend\nprint(f(2.0))\n",
        "fn f(a: float) -> int\n    let dx = a * 1e308 * 10.0\n    if dx > 1.0\n        print(\"big\")\n    end\n    return 1\nend\nprint(f(2.0))\n",
        "fn f(a: float) -> float\n    let dx = a * 1e308 * 10.0\n    print(\"x\")\n    let z = dx + 1.0\n    return z\nend\nprint(f(2.0))\n",
        "fn f(a: float, c: bool) -> float\n    let dx = a * 1e308 * 10.0\n    var r = 1.0\n    if c\n        r = dx\n    end\n    return 2.0\nend\nprint(f(2.0, False))\n",
        "fn g(a: float) -> float\n    return a * 1e154 * 1e154 * 1e154\nend\nfn f(a: float) -> float\n    g(a)\n    return 1.0\nend\nprint(f(2.0))\n",
        "fn g(a: float) -> float\n    return a * 1e154 * 1e154 * 1e154\nend\nfn f(a: float) -> float\n    return 1.0 / g(a)\nend\nprint(f(2.0))\n",
        // lazily updated array elements: stores are unchecked, effects and exits scan them
        "fn f(a: float) -> float\n    var v = [1.0, 2.0, 3.0]\n    for i in range(3)\n        v[i] = v[i] + a * 1e308 * 10.0\n    end\n    print(\"x\")\n    return v[1]\nend\nprint(f(2.0))\n",
        "fn f(a: float) -> float\n    var v = [1.0, 2.0]\n    v[0] = a * 1e308 * 10.0\n    v[0] = 1.0\n    return v[0]\nend\nprint(f(2.0))\n",
        "fn f(a: float) -> float\n    var v = [1.0, 2.0, 3.0]\n    for i in range(3)\n        v[i] = v[i] * a * 1e200\n    end\n    var c = 0\n    for i in range(3)\n        if v[i] > 1.0\n            c += 1\n        end\n    end\n    return c + 0.5\nend\nprint(f(1e150))\nprint(f(1.0))\n",
        // loop accumulators: overflow on the last iteration, overwrite, break, continue
        "fn f(n: int) -> int\n    var k = 0\n    var zr = 2.0\n    while k < n\n        zr = zr * zr * zr\n        k += 1\n    end\n    return k\nend\nprint(f(3))\nprint(f(12))\n",
        "fn f(a: float) -> float\n    var s = 0.0\n    for i in range(4)\n        s = s + a * 1e308 * 10.0\n        s = 0.0\n    end\n    return s\nend\nprint(f(2.0))\n",
        "fn f(n: int) -> float\n    var s = 0.0\n    var p = 1.0\n    for i in range(n)\n        s = s + 1.0\n        p = p * 1e100\n        if i == 4\n            continue\n        end\n    end\n    return s\nend\nprint(f(3))\nprint(f(5))\n",
        "fn f(n: int, a: float) -> int\n    var k = 0\n    var zr = 0.5\n    var zi = 0.25\n    while k < n\n        let nr = zr * zr - zi * zi + a\n        zi = 2.0 * zr * zi + a\n        zr = nr * 1e100\n        k += 1\n        if k == 3\n            break\n        end\n    end\n    return k\nend\nprint(f(2, 1.0))\nprint(f(10, 1.0))\n",
        // nonnegative guarded comparison: NaN/Inf must still fault when the comparison fails
        "fn f(x: float) -> int\n    var k = 0\n    while k < 5 and x * x + x * x <= 4.0\n        k += 1\n    end\n    return k\nend\nprint(f(1.0))\nprint(f(1e200))\n",
    ].iter().enumerate() { parity(source,&format!("p8c-lazy{k}")); }
}

#[test]
fn p8c_bounded_recursion_keeps_the_logical_depth_limit() {
    let tree="fn check(tree, i: int) -> int\n    if i >= len(tree)\n        return 0\n    end\n    return tree[i] + check(tree, i * 2 + 1) + check(tree, i * 2 + 2)\nend\n";
    let c=potatolang::backends::c::emit(&format!("{tree}print(check([1] * 100, 0))\n"),"tree.ptl").unwrap();
    assert!(c.code.contains("fn0d("),"the doubling-index recursion should have a counter-free copy");
    for (k,body) in [
        "print(check([1] * 100, 0))\nprint(check([1] * 100, 7))\nprint(check([], 0))\n",
        "print(check([1] * 100, -1))\n",
        "print(check([9223372036854775807, 1, 1], 0))\n",
        "print(check([1] * 100000, 0))\n",
        // near the logical depth limit: the guarded copy must decide
        "fn deep(n: int, t: list[int]) -> int\n    if n == 0\n        return check(t, 0)\n    end\n    return deep(n - 1, t)\nend\nprint(deep(940, [1] * 100))\nprint(deep(960, [1] * 100))\nprint(deep(985, [1] * 100))\nprint(deep(995, [1] * 100))\n",
    ].iter().enumerate() { parity(&format!("{tree}{body}"),&format!("p8c-depth{k}")); }
    // The counter-shaped recursion is opt-in and must also agree with the VM.
    parity("fn fib(n: int) -> int\n    if n < 2\n        return n\n    end\n    return fib(n - 1) + fib(n - 2)\nend\nprint(fib(20))\nprint(fib(-5))\n","p8c-fib");
}

#[test]
fn p8c_in_range_clones_and_unchecked_returns_match_the_vm() {
    let a="fn a(i: int, j: int) -> float\n    let n = i + j\n    return 1.0 / (n * (n + 1) // 2 + i + 1)\nend\n";
    for (k,body) in [
        "fn h(u: list[float]) -> float\n    var s = 0.0\n    for i in range(len(u))\n        for j in range(len(u))\n            s += a(i, j) * u[j]\n        end\n    end\n    return s\nend\nprint(h([1.0, 2.0, 3.0]))\nprint(h([1e308, 1e308, 3.0]))\n",
        "print(a(3, 4))\nprint(a(-2, 1))\nprint(a(1000000001, 5))\nprint(a(4611686018427387904, 1))\n",
        "fn g(x: float) -> float\n    return x * 1e200\nend\nprint(g(1e100) / 1e300)\nprint(g(1e200))\n",
    ].iter().enumerate() { parity(&format!("{a}{body}"),&format!("p8c-clone{k}")); }
}

/// The fair benchmark set reads its size from stdin; the same sources with small literal sizes
/// must bake natively and match the VM (the runtime-input path itself is exercised by bench/native/run.py).
#[test]
fn p8c_fair_fixtures_bake_and_match_the_vm_at_small_sizes() {
    let dir=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bench/native/fair");
    for (task,sizes) in [("fib",&["12"][..]),("loop3m",&["1000"]),("points",&["500"]),("nbody",&["30"]),("spectral-norm",&["12"]),("mandelbrot",&["12"]),("binary-trees",&["4","3"]),("list-sort",&["300"])] {
        let mut source=std::fs::read_to_string(dir.join(format!("{task}.ptl"))).unwrap();
        for size in sizes { assert!(source.contains("int(input())"),"{task}"); source=source.replacen("int(input())",size,1); }
        assert!(!source.contains("input()"),"{task}");
        parity(&source,&format!("p8c-fair-{task}"));
    }
}

#[test]
fn p8c_lazy_float_checks_survive_pure_calls_between_definition_and_use() {
    let a="fn a(i: int, j: int) -> float\n    let n = i + j\n    return 1.0 / (n * (n + 1) // 2 + i + 1)\nend\nfn big(i: int) -> int\n    return i * 4611686018427387904\nend\n";
    for (k,body) in [
        // The accumulator overflows to infinity while a pure call runs inside the loop body.
        "fn h(u: list[float], t: bool) -> float\n    var s = 0.0\n    for j in range(len(u))\n        if t\n            s += a(j, 1) * u[j]\n        else\n            s += a(1, j) * u[j]\n        end\n    end\n    return s\nend\nprint(h([1.7e308, 1.7e308, 1.0], False))\n",
        "fn h(u: list[float], t: bool) -> float\n    var s = 0.0\n    for j in range(len(u))\n        if t\n            s += a(j, 1) * u[j]\n        else\n            s += a(1, j) * u[j]\n        end\n    end\n    return s\nend\nprint(h([1.0, 2.0, 3.0], True), h([1.0, 2.0, 3.0], False))\n",
        // A pure callee faults on integer overflow while a float fault is pending: the VM reports the first fault.
        "fn h(x: float, n: int) -> float\n    var s = x\n    for j in range(n)\n        s += big(j) * 1.0 + s * 1e308\n    end\n    return s\nend\nprint(h(1e300, 3))\n",
        "fn h(u: list[float]) -> float\n    var s = 0.0\n    for j in range(len(u))\n        let snap = s\n        s = snap + a(j, 2) * u[j]\n    end\n    return s\nend\nprint(h([1e308, 1e308, 1e308]))\nprint(h([1.0, 2.0]))\n",
    ].iter().enumerate() { parity(&format!("{a}{body}"),&format!("p8c-lazycall{k}")); }
}
