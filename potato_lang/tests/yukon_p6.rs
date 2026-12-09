use std::{process::{Command, Stdio}, time::{Duration, Instant}};

// Poll and kill the child: the regression must fail promptly, not hang CI.
fn bounded_file(source: &std::path::Path, tier: &str, seconds: u64) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_potato"));
    cmd.arg("run").arg(source).stdout(Stdio::piped()).stderr(Stdio::piped());
    if tier != "default" { cmd.args(["--tier", tier]); }
    let mut child = cmd.spawn().unwrap();
    let start = Instant::now();
    loop {
        if child.try_wait().unwrap().is_some() { break; }
        if start.elapsed() > Duration::from_secs(seconds) {
            child.kill().unwrap();
            let _ = child.wait();
            panic!("{tier} exceeded {seconds}s on {}", source.display());
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn list_growth_is_linear_in_all_enabled_tiers() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../bench/speed/p5/lists.ptl");
    let wanted = "15000206337 150000 0 100002 1000 20813 87299\n";
    for tier in ["default", "vm"] {
        assert_eq!(bounded_file(&file, tier, 12), wanted);
    }
    #[cfg(feature="jit")]
    assert_eq!(bounded_file(&file, "jit", 12), wanted);
}

#[cfg(feature="jit")]
fn run(source: &str, native: bool) -> (Result<i32, potatolang::error::Diag>, String, potatolang::jit::tier::Stats) {
    let checked = potatolang::yukon::check_typed_program(source, "p6.ptl");
    assert!(checked.ok(), "{:?}", checked.diags);
    let program = potatolang::vm::yukon::compile_hir(&checked.hir, source, "p6.ptl").unwrap();
    let mut vm = ptl_vm::Vm::new(&program);
    let tier = potatolang::jit::tier::Tiered::new(&program, &checked.hir);
    let stats = tier.stats.clone();
    if native { vm.native = Some(Box::new(tier)); }
    let mut runtime = ptl_rt::builtins::Runtime::new(ptl_rt::builtins::host::MemoryHost::default(), 0);
    let result = vm.run(&mut runtime).map_err(|e| potatolang::vm::yukon::diagnostic(e, source));
    let stats = stats.borrow().clone();
    (result, runtime.host.output, stats)
}

#[cfg(feature="jit")]
#[test]
fn active_nested_ranges_transfer_once_without_repeating_effects() {
    let source = "fn work(n: int) -> int\n    var total = 0\n    print(\"prefix\")\n    for i in range(3)\n        for j in range(n, 0, -2)\n            if j % 3 == 0\n                continue\n            end\n            total += i + j\n        end\n    end\n    print(\"suffix\")\n    return total\nend\nprint(work(24000))\n";
    let actual = run(source, true);
    let reference = run(source, false);
    assert_eq!((&actual.0, &actual.1), (&reference.0, &reference.1));
    assert_eq!(actual.2.speed_compiles, 1);
    assert_eq!(actual.2.osr_transfers, 1, "{:?}", actual.2);
}

#[cfg(feature="jit")]
#[test]
fn while_osr_transfers_live_lists_and_preserves_fault_replay() {
    for source in [
        "fn work(n: int) -> int\n    var xs = [3, 5]\n    var total = 0\n    var k = 0\n    while k < n\n        xs[0] = k\n        total += xs[0]\n        k += 1\n    end\n    return total + xs[1]\nend\nprint(work(12000))\n",
        "fn work(n: int) -> int\n    var k = 0\n    while k < n\n        k += 1\n    end\n    print(\"once\")\n    return n // 0\nend\nprint(work(12000))\n",
        "fn work(n: int) -> int\n    let xs = sorted([i for i in range(5)], reverse=True)\n    var k = 0\n    while k < n\n        k += 1\n    end\n    print(f\"{xs!r} {str(n)}\")\n    return n // 0\nend\nprint(work(12000))\n",
    ] {
        let actual = run(source, true);
        let reference = run(source, false);
        assert_eq!((&actual.0, &actual.1), (&reference.0, &reference.1), "{source}");
        assert_eq!(actual.2.osr_transfers, 1, "{:?}", actual.2);
    }
}

#[cfg(feature="jit")]
#[test]
fn mixed_comparisons_keep_large_integers_exact_in_native_code() {
    let source = "fn same(x: int, y: float) -> bool\n    return x == y\nend\nfn mix(x: int, y: float) -> float\n    return (x * 2 + y) / 3\nend\nprint(same(9007199254740993, 9007199254740992.0))\nprint(same(9223372036854775807, 9223372036854775808.0))\nprint(mix(3, 1.5))\n";
    let actual = run(source, true);
    let reference = run(source, false);
    assert_eq!((&actual.0, &actual.1), (&reference.0, &reference.1));
    assert_eq!(actual.2.native_calls, 3, "{:?}", actual.2);
}

#[cfg(feature="jit")]
#[test]
fn native_formats_membership_and_comprehensions_match_bytecode() {
    let source = "fn work(n: int) -> str\n    let xs = [i * i for i in range(n) if i % 2 == 0]\n    let text = f\"{n=:04d} {'é'!a} {3.125:.2f}\"\n    return text + str(16 in xs) + str(17 not in xs)\nend\nprint(work(8))\n";
    let actual = run(source, true);
    let reference = run(source, false);
    assert_eq!((&actual.0, &actual.1), (&reference.0, &reference.1));
    assert_eq!(actual.2.native_calls, 1, "{:?}", actual.2);
    let source = "fn work() -> str\n    var s = 'a'\n    let saved = s\n    s += f\"{3}\"\n    s *= 2\n    print(saved, s)\n    return s\nend\nprint(work())\n";
    let actual = run(source, true);
    let reference = run(source, false);
    assert_eq!((&actual.0, &actual.1), (&reference.0, &reference.1));
    assert_eq!(actual.2.native_calls, 1, "{:?}", actual.2);
}

#[cfg(feature="jit")]
#[test]
fn list_methods_preserve_copies_arguments_and_fault_locals() {
    for source in [
        "fn work() -> list[int]\n    var xs = [1, 2]\n    let saved = xs\n    xs.append(len(xs))\n    print(saved)\n    return xs\nend\nprint(work())\n",
        "fn work() -> int\n    var xs = [1, 2]\n    let saved = xs\n    xs.reverse()\n    print(saved, xs)\n    return xs.pop(8)\nend\nprint(work())\n",
        "var xs = [1, 2]\nxs.extend(xs)\nprint(xs)\n",
        "fn work(x: Any) -> list[int]\n    var xs: list[int] = [1, 2]\n    xs.append(x)\n    return xs\nend\nprint(work('bad'))\n",
        "fn work() -> list[float]\n    return [x for x in [1, 2.5]]\nend\nprint(work())\n",
        "fn work() -> str\n    return f\"{min(1, 2.5)}\"\nend\nprint(work())\n",
    ] {
        let actual = run(source, true);
        let reference = run(source, false);
        assert_eq!((&actual.0, &actual.1), (&reference.0, &reference.1), "{source}");
    }
}

#[test]
fn annotated_list_growth_validates_only_new_elements() {
    // Launch through the same bounded harness, including the VM-only build.
    let source = "fn work(n: int) -> int\n    var xs: list[int] = []\n    for i in range(n)\n        xs.append(i)\n    end\n    for i in range(n)\n        xs[i] = i + 1\n    end\n    return len(xs) + xs[-1]\nend\nprint(work(300000))\n";
    let scratch = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(scratch).unwrap();
    let path = scratch.join(format!("p6-growth-{}.ptl", std::process::id()));
    std::fs::write(&path, source).unwrap();
    assert_eq!(bounded_file(&path, "vm", 12), "600000\n");
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature="jit")]
#[test]
fn native_indexed_writes_release_dead_list_snapshots() {
    let source = "fn work(n: int) -> int\n    var xs = [0] * n\n    var k = 0\n    while k < 10000\n        let t = xs[k]\n        xs[k] = xs[len(xs) - 1 - k] + 1\n        xs[len(xs) - 1 - k] = t\n        k += 1\n    end\n    return len(xs) + xs[0] + xs[-1]\nend\nprint(work(1000000))\n";
    let scratch = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(scratch).unwrap();
    let path = scratch.join(format!("p6-native-swap-{}.ptl", std::process::id()));
    std::fs::write(&path, source).unwrap();
    assert_eq!(bounded_file(&path, "jit", 8), "1000001\n");
    std::fs::remove_file(path).unwrap();
}

#[cfg(feature="jit")]
#[test]
fn monomorphic_integer_float_annotations_keep_integer_storage_native() {
    for source in [
        "fn work(x: float) -> str\n    return str(x)\nend\nprint(work(3))\n",
        "fn work(x: int) -> float\n    return x\nend\nprint(work(3))\n",
        "fn work(x: float) -> float\n    return x * 2\nend\nprint(work(3))\n",
    ] {
        let actual = run(source, true);
        let reference = run(source, false);
        assert_eq!((&actual.0, &actual.1), (&reference.0, &reference.1), "{source}");
        assert_eq!(actual.2.native_calls, 1, "{:?}", actual.2);
    }
}
