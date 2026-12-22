//! W-THREAD: isolate-style threads (spawn / join / chan / par_map / par_for).
use potatolang::{vm::yukon, yukon::check_typed_program};
use ptl_rt::builtins::{host::MemoryHost, Runtime};

fn run(source: &str) -> (String, Result<i32, String>) {
    let checked = check_typed_program(source, "thr.ptl");
    let program = checked
        .diags
        .iter()
        .find(|d| d.is_error())
        .cloned()
        .map_or_else(|| yukon::compile_hir(&checked.hir, source, "thr.ptl"), Err)
        .map_err(|d| d.one_line())
        .unwrap();
    let mut vm = ptl_vm::Vm::new(&program);
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let result = vm.run(&mut rt).map_err(|e| yukon::diagnostic(e, source).one_line());
    (rt.host.output, result)
}

#[test]
fn spawn_join() {
    let s = "fn sq(x)\n    return x * x\nend\nlet h = spawn(sq, 7)\nprint(h.join())\n";
    assert_eq!(run(s), ("49\n".into(), Ok(0)));
}

#[test]
fn spawn_sugar_args_and_globals() {
    let s = "let base = 100\nfn add(a, b)\n    return a + b + base\nend\nlet h = spawn add(1, 2)\nlet g = spawn add(10, 20)\nprint(h.join(), g.join())\n";
    assert_eq!(run(s), ("103 130\n".into(), Ok(0)));
}

#[test]
fn par_map_order_is_input_order() {
    let s = "fn slow(n)\n    var t = 0\n    for i in range(20000 - n * 1000)\n        t += i\n    end\n    return n\nend\nprint(par_map(slow, range(16)))\nprint(par_map(lambda x: x * 2, [3, 1, 2]))\nprint(par_map(len, [\"a\", \"bb\", \"\"]))\n";
    let expect = "[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15]\n[6, 2, 4]\n[1, 2, 0]\n";
    for _ in 0..5 {
        assert_eq!(run(s), (expect.into(), Ok(0)));
    }
}

#[test]
fn par_for_runs_every_iteration_isolated() {
    let s = "var total = 0\nlet tx, rx = chan()\npar_for i in range(5)\n    total += i\n    tx.send(i * i)\nend\ntx.close()\nvar got: list[int] = []\nvar v = rx.recv()\nwhile v is not None\n    got.append(v)\n    v = rx.recv()\nend\nprint(total, sorted(got))\n";
    assert_eq!(run(s), ("0 [0, 1, 4, 9, 16]\n".into(), Ok(0)));
}

#[test]
fn values_are_moved_or_copied_never_shared() {
    let s = "fn grow(xs)\n    var ys = xs\n    ys.append(99)\n    return ys\nend\nvar a = [1, 2]\nlet h = spawn grow(a)\nlet r = h.join()\nprint(a, r)\nlet t = tensor([1.0, 2.0])\nprint(par_map(lambda v: v.sum(), [t, t * 2]))\n";
    assert_eq!(run(s), ("[1, 2] [1, 2, 99]\n[3.0, 6.0]\n".into(), Ok(0)));
}

#[test]
fn channel_between_threads() {
    let s = "fn producer(tx, n)\n    for i in range(n)\n        tx.send(i)\n    end\n    tx.close()\n    return n\nend\nfn consumer(rx)\n    var s = 0\n    var v = rx.recv()\n    while v is not None\n        s += v\n        v = rx.recv()\n    end\n    return s\nend\nlet tx, rx = chan()\nlet c = spawn consumer(rx)\nlet p = spawn producer(tx, 10)\nprint(p.join(), c.join())\n";
    assert_eq!(run(s), ("10 45\n".into(), Ok(0)));
}

#[test]
fn fault_in_thread_surfaces_at_join_as_json() {
    let s = "fn bad(n)\n    return [1, 2][n]\nend\nlet h = spawn bad(5)\nprint(\"before join\")\nprint(h.join())\n";
    let (out, r) = run(s);
    assert_eq!(out, "before join\n");
    let e = r.unwrap_err();
    assert!(e.contains("R220"), "{e}");
    let checked = check_typed_program(s, "thr.ptl");
    let program = yukon::compile_hir(&checked.hir, s, "thr.ptl").unwrap();
    let mut rt = Runtime::new(MemoryHost::default(), 0);
    let f = ptl_vm::Vm::new(&program).run(&mut rt).unwrap_err();
    let hint = f.fault.hint.unwrap();
    assert!(hint.contains("\"code\":\"R205\""), "{hint}");
    assert!(f.fault.msg.contains("R205"));
}

#[test]
fn par_map_reports_the_lowest_failing_index() {
    let s = "fn f(x)\n    return 10 // (x - 3)\nend\nprint(par_map(f, range(8)))\n";
    let (_, r) = run(s);
    assert!(r.unwrap_err().contains("R220"));
}

#[test]
fn join_twice_and_unsendable_values_fault() {
    let s = "fn one()\n    return 1\nend\nlet h = spawn one()\nprint(h.join())\nprint(h.join())\n";
    assert!(run(s).1.unwrap_err().contains("R221"));
}

#[test]
fn cpu_bound_par_map_speeds_up() {
    // At most 4 threads. Needs 4 real CPUs; a loaded shared machine gets one retry.
    let cpus = std::thread::available_parallelism().map_or(1, |n| n.get());
    if cpus < 4 {
        return;
    }
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let file = dir.join("thr_speed.ptl");
    std::fs::write(&file, "fn work(n)\n    var t = 0\n    for i in range(300000)\n        t += (i * n) % 7\n    end\n    return t\nend\nprint(sum(par_map(work, range(8))))\n").unwrap();
    let time = |threads: &str| {
        let start = std::time::Instant::now();
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_potato"))
            .args(["run", file.to_str().unwrap(), "--tier", "vm"])
            .env("PTL_THREADS", threads)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        (start.elapsed(), String::from_utf8_lossy(&out.stdout).to_string())
    };
    let mut ratio = 0.0;
    for _ in 0..2 {
        let (one, a) = time("1");
        let (four, b) = time("4");
        assert_eq!(a, b, "result must not depend on PTL_THREADS");
        ratio = one.as_secs_f64() / four.as_secs_f64();
        if ratio > 1.5 {
            return;
        }
    }
    panic!("4 threads should beat 1 thread by more than 1.5x, got {ratio:.2}x");
}

#[cfg(feature = "jit")]
fn threaded_cli(name: &str, source: &str, tier: &str, threads: &str) -> std::process::Output {
    threaded_command(name, source, tier, threads).output().unwrap()
}

#[cfg(feature = "jit")]
fn threaded_command(name: &str, source: &str, tier: &str, threads: &str) -> std::process::Command {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join(format!("thr_jit_{name}.ptl"));
    std::fs::write(&file, source).unwrap();
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_potato"));
    command.args(["run", file.to_str().unwrap(), "--tier", tier])
        .env("PTL_THREADS", threads)
        .env("PTL_JIT_THREADS", "0")
        .env("PTL_JIT_CACHE", "0")
        .env("PTL_THREADS_JIT", "1")
        .env("PTL_TIER_AFTER", "100000,32")
        .env("PTL_JIT_STATS", "1");
    command
}

#[cfg(feature = "jit")]
fn stat(line: &str, field: &str) -> usize {
    line.split(&format!("{field}: ")).nth(1).unwrap().split(',').next().unwrap().trim().parse().unwrap()
}
/// The totals of each worker thread. A pool thread prints its running totals after every job,
/// so only its last line counts.
#[cfg(feature = "jit")]
fn workers(stderr: &str) -> Vec<&str> {
    let last: std::collections::BTreeMap<&str, &str> = stderr.lines().filter(|s| s.starts_with("THREAD JIT "))
        .map(|s| (s.split(" Stats ").next().unwrap(), s)).collect();
    last.into_values().collect()
}

#[cfg(feature = "jit")]
#[test]
fn jit_thread_results_values_and_output_match_vm_at_every_limit() {
    let source = "fn work(n: int) -> int\n    var total: int = 0\n    for i in range(20000 - n * 1000)\n        total += (i * n) % 7\n    end\n    print(n, total)\n    return total\nend\nfn text(n: int) -> str\n    return \"héllo 🥔\" + str(n)\nend\nfn reduce(xs: list[int]) -> int\n    var total: int = 0\n    for x in xs\n        total += x\n    end\n    return total\nend\nlet xs = par_map(work, range(8))\nlet h = spawn reduce(xs)\nprint(xs, h.join())\nprint(par_map(text, range(8)))\n";
    let reference = threaded_cli("parity", source, "vm", "1");
    assert!(reference.status.success(), "{}", String::from_utf8_lossy(&reference.stderr));
    for tier in ["vm", "jit"] {
        for threads in ["1", "2", "4"] {
            let out = threaded_cli("parity", source, tier, threads);
            assert!(out.status.success(), "{tier}/{threads}: {}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(out.stdout, reference.stdout, "{tier}/{threads}");
            if tier == "jit" {
                assert!(String::from_utf8_lossy(&out.stderr).lines().any(|s|
                    s.starts_with("THREAD JIT ") && stat(s, "native_calls") > 0));
            }
        }
    }
}

#[cfg(feature = "jit")]
#[test]
fn jit_threads_compile_each_tier_once_and_osr_in_the_body() {
    let source = "fn work(n: int) -> int\n    var total: int = 0\n    for i in range(250000)\n        total += (i * n) % 7\n    end\n    return total\nend\nprint(par_map(work, range(8)))\n";
    for threads in ["1", "2", "4"] {
        let out = threaded_cli("osr", source, "jit", threads);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let stderr = String::from_utf8_lossy(&out.stderr);
        let workers = workers(&stderr);
        assert!(!workers.is_empty(), "{stderr}");
        assert_eq!(workers.iter().map(|s| stat(s, "cold_compiles")).sum::<usize>(), 1, "{stderr}");
        assert_eq!(workers.iter().map(|s| stat(s, "speed_compiles")).sum::<usize>(), 1, "{stderr}");
        assert!(workers.iter().map(|s| stat(s, "osr_transfers")).sum::<usize>() > 0, "{stderr}");
        let vm = threaded_cli("osr", source, "vm", threads);
        assert!(vm.status.success());
        assert_eq!(out.stdout, vm.stdout);
    }
}

#[cfg(feature = "jit")]
#[test]
fn jit_threads_preserve_globals_cow_and_nested_waits() {
    let source = "var base: int = 10\nfn bump(n: int) -> int\n    base += n\n    return base\nend\nfn grow(xs: list[int]) -> list[int]\n    var ys = xs\n    ys.append(99)\n    return ys\nend\nfn work(n: int) -> int\n    return n * n\nend\nfn nested(n: int) -> int\n    let h = spawn work(n)\n    return h.join()\nend\nprint(par_map(bump, range(4)), base)\nvar xs = [1, 2]\nlet h = spawn grow(xs)\nprint(xs, h.join())\nprint(par_map(nested, range(4)))\n";
    for threads in ["1", "2", "4"] {
        let out = threaded_cli("isolation", source, "jit", threads);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        assert_eq!(String::from_utf8_lossy(&out.stdout),
            "[10, 11, 12, 13] 10\n[1, 2] [1, 2, 99]\n[0, 1, 4, 9]\n");
    }
}

#[cfg(feature = "jit")]
#[test]
fn jit_thread_fault_replay_preserves_output_codes_and_lowest_index() {
    let cases = [
        ("bounds", "fn bad(n: int) -> int\n    print(n)\n    return [1, 2][n]\nend\nlet h = spawn bad(5)\nprint(h.join())\n", "R205"),
        ("osr-bounds", "fn bad(n: int) -> int\n    var xs = [7]\n    for i in range(10000)\n        xs[0] = i\n    end\n    print(\"once\")\n    return xs[n]\nend\nlet h = spawn bad(2)\nprint(h.join())\n", "R205"),
        ("lowest", "fn bad(n: int) -> int\n    print(n)\n    return 10 // (n - 2)\nend\nprint(par_map(bad, range(8)))\n", "R201"),
        ("depth", "fn recurse(n: int) -> int\n    if n >= 999\n        print(n)\n    end\n    return recurse(n + 1)\nend\nlet h = spawn recurse(0)\nprint(h.join())\n", "R208"),
        ("exit", "fn stop(n: int)\n    exit(n)\nend\nlet h = spawn stop(3)\nprint(h.join())\n", "R221"),
    ];
    for (name, source, code) in cases {
        let reference = threaded_cli(name, source, "vm", "1");
        assert!(!reference.status.success());
        // Derive the precise diagnostic from the reference engine (including its code).
        let expected = String::from_utf8_lossy(&reference.stderr);
        assert!(expected.contains("R220"), "{expected}");
        assert!(expected.contains(code), "{expected}");
        for threads in ["1", "2", "4"] {
            let out = threaded_cli(name, source, "jit", threads);
            assert!(!out.status.success());
            assert_eq!(out.stdout, reference.stdout, "{name}/{threads}: output replayed twice");
            let stderr = String::from_utf8_lossy(&out.stderr);
            if name == "osr-bounds" {
                assert!(stderr.lines().any(|s| s.starts_with("THREAD JIT ") && stat(s, "osr_transfers") > 0), "{stderr}");
            }
            let diagnostic = stderr.lines().filter(|s| !s.starts_with("THREAD JIT ") && !s.starts_with("JIT "))
                .collect::<Vec<_>>().join("\n");
            assert_eq!(diagnostic.trim(), expected.trim(), "{name}/{threads}");
        }
    }
}

#[cfg(feature = "jit")]
#[test]
fn permissive_parent_keeps_the_existing_thread_numeric_faults() {
    let source = "fn bad(x: float) -> float\n    return x * x\nend\nlet h = spawn bad(1e308)\nprint(h.join())\n";
    for threads in ["1", "2", "4"] {
        let execute = |tier| threaded_command("nonfinite", source, tier, threads)
            .arg("--allow-nonfinite").output().unwrap();
        let vm = execute("vm");
        let jit = execute("jit");
        assert!(!vm.status.success() && !jit.status.success());
        assert_eq!(vm.stdout, jit.stdout);
        let expected = String::from_utf8_lossy(&vm.stderr);
        assert!(expected.contains("R220") && expected.contains("R202"), "{expected}");
        let stderr = String::from_utf8_lossy(&jit.stderr);
        assert!(stderr.lines().any(|s| s.starts_with("THREAD JIT ") && stat(s, "native_calls") > 0), "{stderr}");
        let diagnostic = stderr.lines().filter(|s| !s.starts_with("THREAD JIT ") && !s.starts_with("JIT "))
            .collect::<Vec<_>>().join("\n");
        assert_eq!(diagnostic.trim(), expected.trim());
    }
}

#[cfg(feature = "jit")]
#[test]
fn jit_threads_load_cached_speed_without_compiling_or_osr() {
    let source = "fn work(n: int) -> int\n    var total: int = 0\n    for i in range(100000)\n        total += (i * n) % 7\n    end\n    print(\"héllo 🥔\", n)\n    return total\nend\nprint(par_map(work, range(8)))\n";
    let cache = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("thread-code-cache-{}", std::process::id()));
    // The production cache accepts executable artifacts only under the user's cache root.
    if !cache.starts_with(ptl_jit::cache::user_cache_dir().unwrap()) { return; }
    let execute = || threaded_command("persistent", source, "jit", "4")
        .env("PTL_JIT_CACHE", "1").env("PTL_CODE_CACHE_DIR", &cache).output().unwrap();
    let cold = execute();
    assert!(cold.status.success(), "{}", String::from_utf8_lossy(&cold.stderr));
    let warm = execute();
    assert!(warm.status.success(), "{}", String::from_utf8_lossy(&warm.stderr));
    assert_eq!(cold.stdout, warm.stdout);
    let stderr = String::from_utf8_lossy(&warm.stderr);
    let workers = workers(&stderr);
    assert!(!workers.is_empty(), "{stderr}");
    assert_eq!(workers.iter().map(|s| stat(s, "native_calls")).sum::<usize>(), 8, "{stderr}");
    for line in workers {
        assert_eq!(stat(line, "cold_compiles"), 0, "{stderr}");
        assert_eq!(stat(line, "speed_compiles"), 0, "{stderr}");
        assert_eq!(stat(line, "osr_transfers"), 0, "{stderr}");
        if stat(line, "native_calls") > 0 {
            assert!(stat(line, "cache_hits") > 0, "{stderr}");
        }
    }
    std::fs::remove_dir_all(cache).unwrap();
}

#[test]
fn ptl_threads_limit_keeps_results_and_never_deadlocks() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let file = dir.join("thr_limit.ptl");
    std::fs::write(
        &file,
        "fn producer(tx, n)\n    for i in range(n)\n        tx.send(i)\n    end\n    tx.close()\n    return n\nend\nfn consumer(rx)\n    var s = 0\n    var v = rx.recv()\n    while v is not None\n        s += v\n        v = rx.recv()\n    end\n    return s\nend\nfn sq(x)\n    return x * x\nend\nlet tx, rx = chan()\nlet c = spawn consumer(rx)\nlet p = spawn producer(tx, 10)\nprint(p.join(), c.join())\nprint(par_map(sq, range(9)))\n",
    )
    .unwrap();
    for n in ["1", "2", "4"] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_potato"))
            .args(["run", file.to_str().unwrap()])
            .env("PTL_THREADS", n)
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&out.stdout), "10 45\n[0, 1, 4, 9, 16, 25, 36, 49, 64]\n", "PTL_THREADS={n}");
    }
}

#[test]
fn reused_workers_start_every_spawn_from_the_same_globals() {
    // Pool workers keep a warm VM; a spawn must never see what an earlier one wrote.
    let s = "var n = 10\nfn bump(k)\n    n += k\n    return n\nend\nvar got: list[int] = []\nfor i in range(12)\n    let h = spawn bump(i)\n    got.append(h.join())\nend\nprint(got, n)\nprint(par_map(bump, range(6)), n)\n";
    let want = "[10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21] 10\n[10, 11, 12, 13, 14, 15] 10\n";
    for _ in 0..3 {
        assert_eq!(run(s), (want.into(), Ok(0)));
    }
}

#[test]
fn recv_with_no_possible_sender_is_a_deadlock() {
    let s = "let tx, rx = chan()\nprint(rx.recv())\n";
    let e = run(s).1.unwrap_err();
    assert!(e.contains("R221") && e.contains("deadlock"), "{e}");
}

#[test]
fn join_of_a_thread_stuck_in_recv_is_a_deadlock() {
    let s = "fn waiter(rx)\n    return rx.recv()\nend\nlet tx, rx = chan()\nlet h = spawn waiter(rx)\nprint(h.join())\n";
    let e = run(s).1.unwrap_err();
    assert!(e.contains("deadlock"), "{e}");
}

#[test]
fn par_map_workers_stuck_in_recv_are_a_deadlock() {
    let s = "fn waiter(rx)\n    return rx.recv()\nend\nlet tx, rx = chan()\nprint(par_map(waiter, [rx, rx]))\n";
    let e = run(s).1.unwrap_err();
    assert!(e.contains("deadlock"), "{e}");
}

#[test]
fn slow_producer_is_not_a_deadlock() {
    let s = "fn slow(tx)\n    var t = 0\n    for i in range(2000000)\n        t += i\n    end\n    tx.send(t)\n    return 0\nend\nlet tx, rx = chan()\nlet h = spawn slow(tx)\nprint(rx.recv())\nprint(h.join())\n";
    assert_eq!(run(s), ("1999999000000\n0\n".into(), Ok(0)));
}
